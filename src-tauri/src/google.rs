//! Google sign-in (Calendar and Gmail) for up to two accounts. Sign-in is OAuth for installed apps (loopback
//! redirect + PKCE) with the user's own Google Cloud client; refresh tokens live in the
//! Credential Manager, access tokens only in memory.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};

use crate::ai::tools::{arg, opt, Level, Tool};
use crate::{secrets, settings};

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const USERINFO_URL: &str = "https://openidconnect.googleapis.com/v1/userinfo";
const EVENTS_URL: &str = "https://www.googleapis.com/calendar/v3/calendars/primary/events";
const SCOPES: &str = "openid email https://www.googleapis.com/auth/calendar.events https://www.googleapis.com/auth/gmail.readonly";
pub const CLIENT_SECRET: &str = "google_client_secret";
const MAX_ACCOUNTS: usize = 2;
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(180);
const MAX_EVENTS: usize = 50;

static TOKENS: Mutex<Option<HashMap<String, (String, Instant)>>> = Mutex::new(None);

fn refresh_key(email: &str) -> String {
    format!("google_refresh:{email}")
}

fn client() -> Result<(String, String), String> {
    let id = settings::get_str(&settings::read(), "googleClientId")
        .ok_or("Configure o Client ID do Google nas Configurações")?
        .to_owned();
    let secret = secrets::get(CLIENT_SECRET).ok_or("Configure o Client secret do Google nas Configurações")?;
    Ok((id, secret))
}

pub fn accounts() -> Vec<String> {
    settings::read()["googleAccounts"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

fn random_token() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::getrandom(&mut bytes).map_err(|e| e.to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn query_param(target: &str, key: &str) -> Option<String> {
    let query = target.split_once('?')?.1;
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (b, _) => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Waits for Google's redirect on the loopback listener and answers the browser tab.
fn wait_for_code(listener: TcpListener, state: &str) -> Result<String, String> {
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let started = Instant::now();
    loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).ok();
                stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]);
                let target = request.split_whitespace().nth(1).unwrap_or("");
                if !target.contains("code=") && !target.contains("error=") {
                    let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n");
                    continue;
                }
                let ok = query_param(target, "state").as_deref() == Some(state) && query_param(target, "code").is_some();
                let page = if ok { "Conta conectada. Pode fechar esta aba e voltar para a Navi." } else { "Não deu certo. Volte para a Navi e tente de novo." };
                let body = format!("<!doctype html><meta charset=utf-8><body style=\"font:16px system-ui;padding:40px\">{page}</body>");
                let _ = stream.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
                if let Some(error) = query_param(target, "error") {
                    return Err(format!("O Google recusou o login: {error}"));
                }
                if !ok {
                    return Err("Resposta do Google inválida (state diferente)".into());
                }
                return Ok(query_param(target, "code").unwrap_or_default());
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                if started.elapsed() > SIGN_IN_TIMEOUT {
                    return Err("O login no Google não foi concluído a tempo".into());
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

async fn post_token(form: &[(&str, &str)]) -> Result<Value, String> {
    let response = reqwest::Client::new().post(TOKEN_URL).form(form).send().await.map_err(|e| e.to_string())?;
    let status = response.status();
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("Google: {}", body["error_description"].as_str().or(body["error"].as_str()).unwrap_or("falha no token")));
    }
    Ok(body)
}

/// Opens the Google sign-in in the browser and stores the account's refresh token. Returns the email.
#[tauri::command(async)]
pub async fn google_connect() -> Result<String, String> {
    if accounts().len() >= MAX_ACCOUNTS {
        return Err(format!("Já há {MAX_ACCOUNTS} contas conectadas"));
    }
    let (client_id, client_secret) = client()?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let redirect = format!("http://127.0.0.1:{}", listener.local_addr().map_err(|e| e.to_string())?.port());
    let verifier = random_token()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = random_token()?;
    let url = reqwest::Url::parse_with_params(AUTH_URL, &[
        ("client_id", client_id.as_str()),
        ("redirect_uri", &redirect),
        ("response_type", "code"),
        ("scope", SCOPES),
        ("access_type", "offline"),
        ("prompt", "consent select_account"),
        ("code_challenge", &challenge),
        ("code_challenge_method", "S256"),
        ("state", &state),
    ])
    .map_err(|e| e.to_string())?;
    crate::pc::shell_open(url.as_str())?;

    let code = tauri::async_runtime::spawn_blocking(move || wait_for_code(listener, &state))
        .await
        .map_err(|e| e.to_string())??;
    let tokens = post_token(&[
        ("code", &code),
        ("client_id", &client_id),
        ("client_secret", &client_secret),
        ("redirect_uri", &redirect),
        ("grant_type", "authorization_code"),
        ("code_verifier", &verifier),
    ])
    .await?;
    let access = tokens["access_token"].as_str().ok_or("Google não devolveu o token de acesso")?;
    let refresh = tokens["refresh_token"].as_str().ok_or("Google não devolveu o refresh token; remova o acesso da Navi na sua conta Google e conecte de novo")?;
    let info: Value = reqwest::Client::new()
        .get(USERINFO_URL)
        .bearer_auth(access)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    let email = info["email"].as_str().ok_or("Não consegui ler o e-mail da conta")?.to_owned();
    secrets::set_secret(refresh_key(&email), refresh.to_owned())?;
    Ok(email)
}

#[tauri::command]
pub fn google_disconnect(email: String) -> Result<(), String> {
    if let Some(cache) = TOKENS.lock().unwrap().as_mut() {
        cache.remove(&email);
    }
    secrets::delete_secret(refresh_key(&email))
}

pub(crate) async fn access_token(email: &str) -> Result<String, String> {
    if let Some((token, until)) = TOKENS.lock().unwrap().as_ref().and_then(|c| c.get(email)) {
        if Instant::now() < *until {
            return Ok(token.clone());
        }
    }
    let refresh = secrets::get(&refresh_key(email)).ok_or_else(|| format!("{email} não está conectada; conecte de novo nas Configurações"))?;
    let (client_id, client_secret) = client()?;
    let body = post_token(&[
        ("refresh_token", &refresh),
        ("client_id", &client_id),
        ("client_secret", &client_secret),
        ("grant_type", "refresh_token"),
    ])
    .await?;
    let token = body["access_token"].as_str().ok_or("Google não devolveu o token de acesso")?.to_owned();
    let ttl = body["expires_in"].as_u64().unwrap_or(3600).saturating_sub(60);
    TOKENS.lock().unwrap().get_or_insert_with(HashMap::new).insert(email.to_owned(), (token.clone(), Instant::now() + Duration::from_secs(ttl)));
    Ok(token)
}

/// (year, month, day) of a Unix day number, proleptic Gregorian (Howard Hinnant's civil_from_days).
pub(crate) fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

fn rfc3339(unix: u64) -> String {
    let (y, m, d) = civil((unix / 86_400) as i64);
    let s = unix % 86_400;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60)
}

pub(crate) fn now_unix() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Local UTC offset as `-04:00`, from the difference between local and UTC clocks.
pub(crate) fn utc_offset() -> String {
    let (local, utc) = unsafe { (GetLocalTime(), GetSystemTime()) };
    let minutes = |t: &windows::Win32::Foundation::SYSTEMTIME| i64::from(t.wDay) * 1440 + i64::from(t.wHour) * 60 + i64::from(t.wMinute);
    let mut diff = minutes(&local) - minutes(&utc);
    // Across a month boundary the day numbers jump by ~28–31 days; fold back into ±14h.
    while diff > 14 * 60 {
        diff -= 1440;
    }
    while diff < -14 * 60 {
        diff += 1440;
    }
    let sign = if diff < 0 { '-' } else { '+' };
    format!("{sign}{:02}:{:02}", diff.abs() / 60, diff.abs() % 60)
}

pub(crate) fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    tauri::async_runtime::block_on(future)
}

fn when(time: &Value) -> String {
    time["dateTime"]
        .as_str()
        .map(|t| t.get(..16).unwrap_or(t).replace('T', " "))
        .or_else(|| time["date"].as_str().map(|d| format!("{d} (dia todo)")))
        .unwrap_or_default()
}

async fn fetch_events(email: &str, from: &str, to: &str) -> Result<Vec<Value>, String> {
    let token = access_token(email).await?;
    let response = reqwest::Client::new()
        .get(EVENTS_URL)
        .bearer_auth(token)
        .query(&[("timeMin", from), ("timeMax", to), ("singleEvents", "true"), ("orderBy", "startTime"), ("maxResults", "50")])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = response.status();
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("{email}: {}", body["error"]["message"].as_str().unwrap_or("erro no Google Agenda")));
    }
    Ok(body["items"].as_array().cloned().unwrap_or_default())
}

async fn list_events(email: &str, from: &str, to: &str) -> Result<Vec<(String, String)>, String> {
    Ok(fetch_events(email, from, to)
        .await?
        .iter()
        .map(|e| {
            let start = when(&e["start"]);
            let end = e["end"]["dateTime"].as_str().and_then(|t| t.get(11..16)).map(|t| format!("–{t}")).unwrap_or_default();
            let place = e["location"].as_str().map(|l| format!(" @ {l}")).unwrap_or_default();
            let title = e["summary"].as_str().unwrap_or("(sem título)");
            (start.clone(), format!("{start}{end} · {title}{place} [{email}]"))
        })
        .collect())
}

#[derive(serde::Serialize)]
pub struct Upcoming {
    title: String,
    start: String,
    end: String,
    location: Option<String>,
    account: String,
}

/// Timed events of every connected account from now to 24 h ahead, for the island.
/// All-day events are left out: they have no moment to warn about.
#[tauri::command(async)]
pub async fn calendar_upcoming() -> Result<Vec<Upcoming>, String> {
    let now = now_unix();
    let (from, to) = (rfc3339(now), rfc3339(now + 86_400));
    let mut out = Vec::new();
    for email in accounts() {
        for e in fetch_events(&email, &from, &to).await? {
            let (Some(start), Some(end)) = (e["start"]["dateTime"].as_str(), e["end"]["dateTime"].as_str()) else { continue };
            out.push(Upcoming {
                title: e["summary"].as_str().unwrap_or("(sem título)").to_owned(),
                start: start.to_owned(),
                end: end.to_owned(),
                location: e["location"].as_str().map(str::to_owned),
                account: email.clone(),
            });
        }
    }
    Ok(out)
}

pub(crate) fn account_for(input: &Value) -> Result<String, String> {
    let all = accounts();
    match opt(input, "account") {
        Some(a) => all.into_iter().find(|e| e.eq_ignore_ascii_case(a)).ok_or_else(|| format!("Conta {a} não está conectada")),
        None => all.into_iter().next().ok_or_else(|| "Nenhuma conta Google conectada; conecte nas Configurações".into()),
    }
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "calendar_events",
        description: "Lista os eventos do Google Agenda do usuário (agenda principal de cada conta conectada) num intervalo. Sem from/to, mostra de agora até 7 dias. Use account para olhar só uma conta.",
        schema: || json!({
            "type": "object",
            "properties": {
                "from": { "type": "string", "description": "Início, RFC 3339 com fuso (ex.: 2026-11-17T00:00:00-04:00)" },
                "to": { "type": "string", "description": "Fim, RFC 3339 com fuso" },
                "account": { "type": "string", "description": "E-mail da conta; omita para todas" },
            },
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |_| "Consultando a agenda".into(),
        run: |input| {
            let now = now_unix();
            let from = opt(input, "from").map(str::to_owned).unwrap_or_else(|| rfc3339(now));
            let to = opt(input, "to").map(str::to_owned).unwrap_or_else(|| rfc3339(now + 7 * 86_400));
            let targets = match opt(input, "account") {
                Some(_) => vec![account_for(input)?],
                None => accounts(),
            };
            if targets.is_empty() {
                return Err("Nenhuma conta Google conectada; conecte nas Configurações".into());
            }
            let mut events = Vec::new();
            for email in &targets {
                events.extend(block_on(list_events(email, &from, &to))?);
            }
            events.sort();
            events.truncate(MAX_EVENTS);
            Ok(if events.is_empty() {
                format!("Nenhum evento entre {from} e {to}.")
            } else {
                events.into_iter().map(|(_, line)| line).collect::<Vec<_>>().join("\n")
            })
        },
    },
    Tool {
        name: "calendar_create_event",
        description: "Cria um evento no Google Agenda (agenda principal). Horários em RFC 3339 com o fuso do usuário. Sem account, usa a primeira conta conectada. Não convida ninguém.",
        schema: || json!({
            "type": "object",
            "properties": {
                "title": { "type": "string" },
                "start": { "type": "string", "description": "RFC 3339 com fuso, ex.: 2026-11-17T15:00:00-04:00" },
                "end": { "type": "string", "description": "RFC 3339 com fuso" },
                "account": { "type": "string", "description": "E-mail da conta" },
                "description": { "type": "string" },
                "location": { "type": "string" },
            },
            "required": ["title", "start", "end"],
            "additionalProperties": false,
        }),
        level: |_| Level::Sensitive,
        describe: |i| format!(
            "Criar evento \"{}\" em {}{}",
            i["title"].as_str().unwrap_or("?"),
            i["start"].as_str().map(|t| t.get(..16).unwrap_or(t).replace('T', " ")).unwrap_or_default(),
            i["account"].as_str().map(|a| format!(" ({a})")).unwrap_or_default(),
        ),
        run: |input| {
            let email = account_for(input)?;
            let mut event = json!({
                "summary": arg(input, "title")?,
                "start": { "dateTime": arg(input, "start")? },
                "end": { "dateTime": arg(input, "end")? },
            });
            for key in ["description", "location"] {
                if let Some(v) = opt(input, key) {
                    event[key] = json!(v);
                }
            }
            block_on(async {
                let token = access_token(&email).await?;
                let response = reqwest::Client::new().post(EVENTS_URL).bearer_auth(token).json(&event).send().await.map_err(|e| e.to_string())?;
                let status = response.status();
                let body: Value = response.json().await.map_err(|e| e.to_string())?;
                if !status.is_success() {
                    return Err(format!("Google Agenda: {}", body["error"]["message"].as_str().unwrap_or("não criou o evento")));
                }
                Ok(format!("Evento criado em {email}: {}", body["htmlLink"].as_str().unwrap_or("")))
            })
        },
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_773), (2026, 11, 16));
        assert_eq!(civil(19_782), (2024, 2, 29));
    }

    #[test]
    fn rfc3339_from_unix() {
        assert_eq!(rfc3339(1_794_830_400), "2026-11-16T12:00:00Z");
    }

    #[test]
    fn redirect_query_parsing() {
        let target = "/?state=abc&code=4%2F0Ab_x&scope=email+openid";
        assert_eq!(query_param(target, "code").as_deref(), Some("4/0Ab_x"));
        assert_eq!(query_param(target, "scope").as_deref(), Some("email openid"));
        assert_eq!(query_param(target, "missing"), None);
    }

    #[test]
    fn offset_is_well_formed() {
        let o = utc_offset();
        assert!(o.len() == 6 && (o.starts_with('+') || o.starts_with('-')), "{o}");
    }
}
