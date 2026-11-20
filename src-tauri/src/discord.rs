//! Discord voice controls through the desktop client's local RPC pipe: who is in the current
//! call, each person's volume and mute (local to this user), and the user's own mic and deafen.
//!
//! Discord only opens RPC to a registered application, and for an unapproved one only to its
//! owner and listed testers. So the user registers their own app: the Client ID lives in the
//! settings (`discordClientId`), the Client Secret and one refresh token per Discord account in
//! the Credential Manager. Whichever account is logged in to the desktop client is the one used,
//! so switching accounts in Discord switches them here without authorizing again.
//!
//! One thread owns the pipe. Reads and writes on a synchronous pipe handle block each other,
//! so instead of a reader thread it polls for pending bytes between commands.

use crate::google::block_on;
use crate::secrets;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::PeekNamedPipe;

const SECRET: &str = "discord_client_secret";
/// Prefix of each account's refresh token; bare, it is the single token kept before multiple accounts.
const REFRESH: &str = "discord_refresh_token";
const TOKEN_URL: &str = "https://discord.com/api/oauth2/token";
/// Must be listed under OAuth2 → Redirects in the Discord application; nothing is ever opened there.
const REDIRECT_URI: &str = "http://localhost";
const SCOPES: [&str; 3] = ["rpc", "rpc.voice.read", "rpc.voice.write"];

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

const POLL: Duration = Duration::from_millis(100);
const RETRY: Duration = Duration::from_secs(5);

#[derive(Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    id: String,
    name: String,
    /// Discord CDN URL, `None` for the default avatar.
    avatar: Option<String>,
    /// 0–200, as in Discord's own per-user slider.
    volume: u32,
    /// Muted for this user only.
    mute: bool,
    speaking: bool,
    /// They muted or deafened themselves (or the server did).
    self_mute: bool,
    self_deaf: bool,
}

/// An account that authorized the app, listed in `%APPDATA%\Ilha\discord-accounts.json`.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Account {
    id: String,
    name: String,
}

#[derive(Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    /// `setup` (Client ID or secret missing), `closed` (Discord is not running), `login`
    /// (needs the user's authorization), `authorizing` (waiting on Discord's prompt) or `ready`.
    status: &'static str,
    error: String,
    user: String,
    user_id: String,
    accounts: Vec<Account>,
    /// Name of the voice channel the user is in; `None` outside a call.
    channel: Option<String>,
    members: Vec<Member>,
    mute: bool,
    deaf: bool,
}

enum Msg {
    Connect,
    Disconnect,
    SetUser { user_id: String, volume: Option<u32>, mute: Option<bool> },
    SetSelf { mute: Option<bool>, deaf: Option<bool> },
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static TX: Mutex<Option<Sender<Msg>>> = Mutex::new(None);
static CLIENT_ID: Mutex<String> = Mutex::new(String::new());
static ENABLED: AtomicBool = AtomicBool::new(true);

/// Mirrors the `discordClientId` setting and whether the module is on.
pub fn apply(settings: &Value) {
    *CLIENT_ID.lock().unwrap() = crate::settings::get_str(settings, "discordClientId").unwrap_or_default().to_owned();
    ENABLED.store(settings["modules"]["discord"].as_bool() != Some(false), Ordering::Relaxed);
}

fn update(app: &AppHandle, change: impl FnOnce(&mut State)) {
    let mut guard = STATE.lock().unwrap();
    let state = guard.get_or_insert_with(State::default);
    let before = state.clone();
    change(state);
    if *state != before {
        let _ = app.emit("discord://state", state.clone());
    }
}

fn set_status(app: &AppHandle, status: &'static str, error: &str) {
    update(app, |s| {
        if status != "ready" {
            let accounts = std::mem::take(&mut s.accounts);
            *s = State::default();
            s.accounts = accounts;
        }
        s.status = status;
        s.error = error.to_owned();
    });
}

fn send(msg: Msg) -> Result<(), String> {
    TX.lock().unwrap().as_ref().ok_or("Discord ainda não iniciou")?.send(msg).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn discord_state() -> State {
    STATE.lock().unwrap().clone().unwrap_or_default()
}

#[tauri::command]
pub fn discord_connect() -> Result<(), String> {
    send(Msg::Connect)
}

fn refresh_key(user_id: &str) -> String {
    format!("{REFRESH}:{user_id}")
}

fn accounts_path() -> std::path::PathBuf {
    crate::settings::data_dir().join("discord-accounts.json")
}

fn load_accounts() -> Vec<Account> {
    std::fs::read_to_string(accounts_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn save_accounts(app: &AppHandle, accounts: Vec<Account>) {
    if let Ok(json) = serde_json::to_string_pretty(&accounts) {
        let _ = std::fs::create_dir_all(crate::settings::data_dir());
        let _ = std::fs::write(accounts_path(), json);
    }
    update(app, |s| s.accounts = accounts);
}

/// Forgets an account; if it is the one logged in right now, the session drops back to `login`.
#[tauri::command]
pub fn discord_remove_account(app: AppHandle, id: String) -> Result<(), String> {
    secrets::delete_secret(refresh_key(&id))?;
    save_accounts(&app, load_accounts().into_iter().filter(|a| a.id != id).collect());
    if discord_state().user_id == id {
        send(Msg::Disconnect)?;
    }
    Ok(())
}

#[tauri::command]
pub fn discord_set_user(user_id: String, volume: Option<u32>, mute: Option<bool>) -> Result<(), String> {
    send(Msg::SetUser { user_id, volume: volume.map(|v| v.min(200)), mute })
}

#[tauri::command]
pub fn discord_set_self(mute: Option<bool>, deaf: Option<bool>) -> Result<(), String> {
    send(Msg::SetSelf { mute, deaf })
}

/// The state when the call can be controlled, or why not, in words for the AI.
fn ready() -> Result<State, String> {
    let state = discord_state();
    match state.status {
        "ready" => Ok(state),
        "setup" => Err("O Discord não está configurado na Navi (Configurações → Contas → Discord).".into()),
        "login" | "authorizing" => Err("A Navi ainda não foi autorizada no Discord: falta clicar em Conectar na aba Discord.".into()),
        _ => Err("O Discord não está aberto no PC.".into()),
    }
}

fn call_status() -> Result<String, String> {
    let state = ready()?;
    let Some(channel) = &state.channel else {
        return Ok(format!("Conectado como {}, fora de uma call.", state.user));
    };
    let mut lines = vec![
        format!("Call: {channel}"),
        format!("Você ({}): microfone {}, áudio {}", state.user, if state.mute { "mutado" } else { "ligado" }, if state.deaf { "ensurdecido" } else { "ligado" }),
    ];
    for m in &state.members {
        let mut notes = vec![format!("volume {}%", m.volume)];
        if m.mute {
            notes.push("mutado por você".into());
        }
        if m.self_deaf {
            notes.push("ensurdecido".into());
        } else if m.self_mute {
            notes.push("com o microfone desligado".into());
        }
        lines.push(format!("- {}: {}", m.name, notes.join(", ")));
    }
    if state.members.is_empty() {
        lines.push("Só você na call.".into());
    }
    Ok(lines.join("\n"))
}

/// A person in the call by name: exact (ignoring case) first, then by part of the name.
fn find_member<'a>(members: &'a [Member], name: &str) -> Result<&'a Member, String> {
    let wanted = name.trim().to_lowercase();
    if let Some(m) = members.iter().find(|m| m.name.to_lowercase() == wanted) {
        return Ok(m);
    }
    let partial: Vec<&Member> = members.iter().filter(|m| m.name.to_lowercase().contains(&wanted)).collect();
    let everyone = || members.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", ");
    match partial.as_slice() {
        [m] => Ok(m),
        [] => Err(format!("Ninguém chamado \"{name}\" na call. Estão na call: {}.", everyone())),
        _ => Err(format!("\"{name}\" combina com mais de uma pessoa: {}. Pergunte ao usuário qual.", partial.iter().map(|m| m.name.as_str()).collect::<Vec<_>>().join(", "))),
    }
}

fn set(input: &Value) -> Result<String, String> {
    use crate::ai::tools::arg;
    let state = ready()?;
    if state.channel.is_none() {
        return Err("O usuário não está em uma call agora.".into());
    }
    let who = arg(input, "who")?;
    let mute = input["mute"].as_bool();
    if ["eu", "me", "mim", "meu", "self"].contains(&who.trim().to_lowercase().as_str()) {
        let deaf = input["deaf"].as_bool();
        if mute.is_none() && deaf.is_none() {
            return Err("Para você mesmo, informe mute (microfone) e/ou deaf (ensurdecer).".into());
        }
        discord_set_self(mute, deaf)?;
        let mut done = Vec::new();
        if let Some(m) = mute {
            done.push(if m { "microfone mutado" } else { "microfone ligado" });
        }
        if let Some(d) = deaf {
            done.push(if d { "ensurdecido" } else { "voltou a ouvir" });
        }
        return Ok(format!("Você: {}.", done.join(", ")));
    }
    let member = find_member(&state.members, who)?;
    let volume = input["volume"].as_u64().map(|v| v.min(200) as u32);
    if mute.is_none() && volume.is_none() {
        return Err("Informe mute e/ou volume.".into());
    }
    discord_set_user(member.id.clone(), volume, mute)?;
    let mut done = Vec::new();
    if let Some(m) = mute {
        done.push(if m { "mutado".to_owned() } else { "desmutado".to_owned() });
    }
    if let Some(v) = volume {
        done.push(format!("volume em {v}%"));
    }
    Ok(format!("{}: {} (só para você).", member.name, done.join(", ")))
}

pub const TOOLS: &[crate::ai::tools::Tool] = &[
    crate::ai::tools::Tool {
        name: "discord_call",
        description: "Mostra a call de voz do Discord em que o usuário está: o canal, quem está nela com o volume de cada um e quem está mutado, e o microfone e o áudio do próprio usuário.",
        schema: || json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        level: |_| crate::ai::tools::Level::Safe,
        describe: |_| "Vendo a call do Discord".into(),
        run: |_| call_status(),
    },
    crate::ai::tools::Tool {
        name: "discord_set",
        description: "Na call do Discord: muta ou desmuta uma pessoa e muda o volume dela (0 a 200%, 100 = normal), só para o usuário, como no menu do Discord. Com who \"eu\", muta ou liga o microfone do próprio usuário (mute) e o ensurdece ou não (deaf). who é o nome da pessoa como aparece na call; parte do nome serve. Se o nome for ambíguo, a ferramenta lista as opções.",
        schema: || json!({
            "type": "object",
            "properties": {
                "who": { "type": "string", "description": "Nome de quem está na call, ou eu" },
                "mute": { "type": "boolean", "description": "true muta, false desmuta" },
                "volume": { "type": "integer", "minimum": 0, "maximum": 200, "description": "Volume da pessoa em %" },
                "deaf": { "type": "boolean", "description": "Só com who eu: true ensurdece, false volta a ouvir" },
            },
            "required": ["who"],
            "additionalProperties": false,
        }),
        level: |_| crate::ai::tools::Level::Safe,
        describe: |i| {
            let who = i["who"].as_str().unwrap_or_default();
            match (i["mute"].as_bool(), i["volume"].as_u64()) {
                (Some(true), _) => format!("Discord: mutando {who}"),
                (Some(false), _) => format!("Discord: desmutando {who}"),
                (None, Some(v)) => format!("Discord: volume de {who} em {v}%"),
                _ => format!("Discord: ajustando {who}"),
            }
        },
        run: set,
    },
];

async fn post_token(form: &[(&str, &str)]) -> Result<Value, String> {
    let response = reqwest::Client::new().post(TOKEN_URL).form(form).send().await.map_err(|e| e.to_string())?;
    let status = response.status();
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("Discord: {}", body["error_description"].as_str().or(body["error"].as_str()).unwrap_or("falha no token")));
    }
    Ok(body)
}

/// Trades an authorization code or a refresh token for an access token, keeping the new refresh token under `key`.
fn token(client_id: &str, grant: (&str, &str), key: &str) -> Result<String, String> {
    let secret = secrets::get(SECRET).ok_or("Configure o Client Secret do Discord nas Configurações")?;
    let mut form = vec![("client_id", client_id), ("client_secret", secret.as_str()), grant];
    if grant.0 == "code" {
        form.extend([("grant_type", "authorization_code"), ("redirect_uri", REDIRECT_URI)]);
    } else {
        form.push(("grant_type", "refresh_token"));
    }
    let body = block_on(post_token(&form))?;
    if let Some(refresh) = body["refresh_token"].as_str() {
        secrets::set_secret(key.to_owned(), refresh.to_owned())?;
    }
    body["access_token"].as_str().map(str::to_owned).ok_or_else(|| "Discord não devolveu o token de acesso".into())
}

fn open_pipe() -> Option<File> {
    (0..10).find_map(|n| OpenOptions::new().read(true).write(true).open(format!(r"\\.\pipe\discord-ipc-{n}")).ok())
}

fn pending(pipe: &File) -> std::io::Result<u32> {
    let mut available = 0u32;
    unsafe { PeekNamedPipe(HANDLE(pipe.as_raw_handle()), None, 0, None, Some(&mut available), None) }
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::BrokenPipe))?;
    Ok(available)
}

fn write_frame(pipe: &mut File, op: u32, payload: &Value) -> std::io::Result<()> {
    let body = payload.to_string().into_bytes();
    let mut frame = Vec::with_capacity(8 + body.len());
    frame.extend_from_slice(&op.to_le_bytes());
    frame.extend_from_slice(&(body.len() as u32).to_le_bytes());
    frame.extend_from_slice(&body);
    pipe.write_all(&frame)
}

fn read_frame(pipe: &mut File) -> std::io::Result<(u32, Value)> {
    let mut header = [0u8; 8];
    pipe.read_exact(&mut header)?;
    let op = u32::from_le_bytes(header[..4].try_into().unwrap());
    let len = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    let mut body = vec![0u8; len];
    pipe.read_exact(&mut body)?;
    Ok((op, serde_json::from_slice(&body).unwrap_or(Value::Null)))
}

fn member(data: &Value) -> Option<Member> {
    let user = &data["user"];
    let name = data["nick"].as_str().filter(|n| !n.is_empty()).or(user["global_name"].as_str()).or(user["username"].as_str())?;
    let voice = &data["voice_state"];
    let id = user["id"].as_str()?;
    Some(Member {
        id: id.to_owned(),
        avatar: user["avatar"].as_str().map(|hash| format!("https://cdn.discordapp.com/avatars/{id}/{hash}.png?size=64")),
        name: name.to_owned(),
        volume: data["volume"].as_f64().unwrap_or(100.0).round().clamp(0.0, 200.0) as u32,
        mute: data["mute"].as_bool().unwrap_or(false),
        speaking: false,
        self_mute: voice["self_mute"].as_bool().unwrap_or(false) || voice["mute"].as_bool().unwrap_or(false),
        self_deaf: voice["self_deaf"].as_bool().unwrap_or(false) || voice["deaf"].as_bool().unwrap_or(false),
    })
}

struct Session<'a> {
    app: &'a AppHandle,
    pipe: File,
    client_id: String,
    /// The user's own id, kept out of the member list: nobody sets their own volume.
    me: String,
    /// Credential holding the refresh token of the account logged in to the client.
    token_key: String,
    channel_id: Option<String>,
    nonce: u64,
}

impl Session<'_> {
    fn command(&mut self, cmd: &str, args: Value) -> std::io::Result<()> {
        self.nonce += 1;
        write_frame(&mut self.pipe, OP_FRAME, &json!({ "cmd": cmd, "args": args, "nonce": self.nonce.to_string() }))
    }

    fn subscription(&mut self, cmd: &str, evt: &str, args: Value) -> std::io::Result<()> {
        self.nonce += 1;
        write_frame(&mut self.pipe, OP_FRAME, &json!({ "cmd": cmd, "evt": evt, "args": args, "nonce": self.nonce.to_string() }))
    }

    fn authenticate(&mut self, grant: (&str, &str)) -> std::io::Result<()> {
        match token(&self.client_id.clone(), grant, &self.token_key.clone()) {
            Ok(access) => self.command("AUTHENTICATE", json!({ "access_token": access })),
            Err(e) => {
                let _ = secrets::delete_secret(self.token_key.clone());
                set_status(self.app, "login", &e);
                Ok(())
            }
        }
    }

    /// Follows the user into a call (or out of one): member list and per-channel events.
    fn set_channel(&mut self, channel: &Value) -> std::io::Result<()> {
        const EVENTS: [&str; 5] = ["VOICE_STATE_CREATE", "VOICE_STATE_UPDATE", "VOICE_STATE_DELETE", "SPEAKING_START", "SPEAKING_STOP"];
        let id = channel["id"].as_str().map(str::to_owned);
        if id != self.channel_id {
            if let Some(old) = self.channel_id.take() {
                for evt in EVENTS {
                    self.subscription("UNSUBSCRIBE", evt, json!({ "channel_id": old }))?;
                }
            }
            if let Some(new) = &id {
                for evt in EVENTS {
                    self.subscription("SUBSCRIBE", evt, json!({ "channel_id": new }))?;
                }
            }
            self.channel_id = id.clone();
        }
        let me = self.me.clone();
        update(self.app, |s| {
            s.channel = id.map(|_| channel["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("Chamada").to_owned());
            s.members = channel["voice_states"].as_array().into_iter().flatten().filter_map(member).filter(|m| m.id != me).collect();
        });
        Ok(())
    }

    fn frame(&mut self, v: &Value) -> std::io::Result<()> {
        let cmd = v["cmd"].as_str().unwrap_or_default();
        let evt = v["evt"].as_str().unwrap_or_default();
        let data = &v["data"];
        if evt == "ERROR" {
            let message = data["message"].as_str().unwrap_or("erro");
            match cmd {
                "AUTHORIZE" => set_status(self.app, "login", &format!("Autorização recusada: {message}")),
                "AUTHENTICATE" => {
                    let _ = secrets::delete_secret(self.token_key.clone());
                    set_status(self.app, "login", &format!("O Discord não aceitou o login: {message}"));
                }
                _ => eprintln!("[ilha] discord {cmd}: {message}"),
            }
            return Ok(());
        }
        match (cmd, evt) {
            ("DISPATCH", "READY") => {
                self.me = data["user"]["id"].as_str().unwrap_or_default().to_owned();
                self.token_key = refresh_key(&self.me);
                // The token saved before multiple accounts belongs to whoever was logged in then;
                // if that is not this account, Discord rejects it and the user authorizes again.
                match secrets::get(&self.token_key).or_else(|| secrets::get(REFRESH)) {
                    Some(refresh) => self.authenticate(("refresh_token", &refresh))?,
                    None => set_status(self.app, "login", ""),
                }
            }
            ("AUTHORIZE", _) => {
                if let Some(code) = data["code"].as_str() {
                    self.authenticate(("code", code))?;
                }
            }
            ("AUTHENTICATE", _) => {
                self.me = data["user"]["id"].as_str().unwrap_or_default().to_owned();
                let user = data["user"]["global_name"].as_str().or(data["user"]["username"].as_str()).unwrap_or_default().to_owned();
                let _ = secrets::delete_secret(REFRESH.into());
                let mut accounts: Vec<Account> = load_accounts().into_iter().filter(|a| a.id != self.me).collect();
                accounts.push(Account { id: self.me.clone(), name: user.clone() });
                save_accounts(self.app, accounts);
                let me = self.me.clone();
                update(self.app, |s| {
                    s.status = "ready";
                    s.error.clear();
                    s.user = user;
                    s.user_id = me;
                });
                self.subscription("SUBSCRIBE", "VOICE_CHANNEL_SELECT", json!({}))?;
                self.subscription("SUBSCRIBE", "VOICE_SETTINGS_UPDATE", json!({}))?;
                self.command("GET_SELECTED_VOICE_CHANNEL", json!({}))?;
                self.command("GET_VOICE_SETTINGS", json!({}))?;
            }
            ("GET_SELECTED_VOICE_CHANNEL", _) => self.set_channel(data)?,
            ("DISPATCH", "VOICE_CHANNEL_SELECT") => {
                if data["channel_id"].is_null() {
                    self.set_channel(&Value::Null)?;
                } else {
                    self.command("GET_SELECTED_VOICE_CHANNEL", json!({}))?;
                }
            }
            ("DISPATCH", "VOICE_STATE_CREATE" | "VOICE_STATE_UPDATE") => {
                if let Some(mut next) = member(data).filter(|m| m.id != self.me) {
                    update(self.app, |s| match s.members.iter_mut().find(|m| m.id == next.id) {
                        Some(current) => {
                            next.speaking = current.speaking;
                            *current = next;
                        }
                        None => s.members.push(next),
                    });
                }
            }
            ("DISPATCH", "VOICE_STATE_DELETE") => {
                let id = data["user"]["id"].as_str().unwrap_or_default();
                update(self.app, |s| s.members.retain(|m| m.id != id));
            }
            ("DISPATCH", "SPEAKING_START" | "SPEAKING_STOP") => {
                let id = data["user_id"].as_str().unwrap_or_default();
                update(self.app, |s| {
                    if let Some(m) = s.members.iter_mut().find(|m| m.id == id) {
                        m.speaking = evt == "SPEAKING_START";
                    }
                });
            }
            ("GET_VOICE_SETTINGS" | "SET_VOICE_SETTINGS", _) | ("DISPATCH", "VOICE_SETTINGS_UPDATE") => update(self.app, |s| {
                s.mute = data["mute"].as_bool().unwrap_or(s.mute);
                s.deaf = data["deaf"].as_bool().unwrap_or(s.deaf);
            }),
            ("SET_USER_VOICE_SETTINGS", _) => {
                let id = data["user_id"].as_str().unwrap_or_default();
                update(self.app, |s| {
                    if let Some(m) = s.members.iter_mut().find(|m| m.id == id) {
                        m.volume = data["volume"].as_f64().map_or(m.volume, |v| v.round().clamp(0.0, 200.0) as u32);
                        m.mute = data["mute"].as_bool().unwrap_or(m.mute);
                    }
                });
            }
            _ => {}
        }
        Ok(())
    }

    /// Returns `false` when the session should end.
    fn message(&mut self, msg: Msg) -> std::io::Result<bool> {
        let ready = discord_state().status == "ready";
        match msg {
            Msg::Connect if !ready => {
                set_status(self.app, "authorizing", "");
                let client_id = self.client_id.clone();
                self.command("AUTHORIZE", json!({ "client_id": client_id, "scopes": SCOPES, "response_type": "code" }))?;
            }
            Msg::Disconnect => return Ok(false),
            Msg::SetUser { user_id, volume, mute } if ready => {
                let mut args = json!({ "user_id": user_id });
                if let Some(volume) = volume {
                    args["volume"] = json!(volume);
                }
                if let Some(mute) = mute {
                    args["mute"] = json!(mute);
                }
                self.command("SET_USER_VOICE_SETTINGS", args)?;
            }
            Msg::SetSelf { mute, deaf } if ready => {
                let mut args = json!({});
                if let Some(mute) = mute {
                    args["mute"] = json!(mute);
                }
                if let Some(deaf) = deaf {
                    args["deaf"] = json!(deaf);
                }
                self.command("SET_VOICE_SETTINGS", args)?;
            }
            _ => {}
        }
        Ok(true)
    }

    fn run(&mut self, rx: &Receiver<Msg>) -> std::io::Result<()> {
        let client_id = self.client_id.clone();
        write_frame(&mut self.pipe, OP_HANDSHAKE, &json!({ "v": 1, "client_id": client_id }))?;
        loop {
            if !ENABLED.load(Ordering::Relaxed) || *CLIENT_ID.lock().unwrap() != self.client_id {
                return Ok(());
            }
            while pending(&self.pipe)? >= 8 {
                match read_frame(&mut self.pipe)? {
                    (OP_FRAME, v) => self.frame(&v)?,
                    (OP_PING, v) => write_frame(&mut self.pipe, OP_PONG, &v)?,
                    (OP_CLOSE, v) => {
                        return Err(std::io::Error::other(v["message"].as_str().unwrap_or("o Discord fechou a conexão").to_owned()));
                    }
                    _ => {}
                }
            }
            match rx.recv_timeout(POLL) {
                Ok(msg) => {
                    if !self.message(msg)? {
                        return Ok(());
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }
}

/// Sleeps between attempts while still swallowing commands that cannot be served.
fn idle(rx: &Receiver<Msg>, wait: Duration) {
    let until = std::time::Instant::now() + wait;
    while let Some(left) = until.checked_duration_since(std::time::Instant::now()) {
        if rx.recv_timeout(left).is_err() {
            break;
        }
    }
}

pub fn start(app: &AppHandle) {
    let app = app.clone();
    let (tx, rx) = channel();
    *TX.lock().unwrap() = Some(tx);
    update(&app, |s| s.accounts = load_accounts());
    std::thread::spawn(move || loop {
        let client_id = CLIENT_ID.lock().unwrap().clone();
        if !ENABLED.load(Ordering::Relaxed) || client_id.is_empty() || secrets::get(SECRET).is_none() {
            set_status(&app, "setup", "");
            idle(&rx, RETRY);
            continue;
        }
        let Some(pipe) = open_pipe() else {
            set_status(&app, "closed", "");
            idle(&rx, RETRY);
            continue;
        };
        let mut session = Session { app: &app, pipe, client_id, me: String::new(), token_key: REFRESH.into(), channel_id: None, nonce: 0 };
        match session.run(&rx) {
            // Disconnected by the user or reconfigured: start over right away.
            Ok(()) => continue,
            // Discord said why it closed the pipe (an invalid Client ID, for one).
            Err(e) if e.kind() == std::io::ErrorKind::Other => set_status(&app, "closed", &e.to_string()),
            Err(_) => set_status(&app, "closed", ""),
        }
        idle(&rx, RETRY);
    });
}
