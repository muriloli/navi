//! Spotify Web API with the user's own developer app: PKCE sign-in (no secret), the refresh
//! token in the Credential Manager. Playback control needs Premium. Also LRCLIB for synced
//! lyrics and Last.fm for similar artists, since Spotify dropped recommendations and genres.

use reqwest::Method;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::net::TcpListener;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use sysinfo::{Pid, ProcessesToUpdate, System};
use tauri::{AppHandle, Emitter};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

use crate::ai::tools::{arg, opt, Level, Tool};
use crate::google::block_on;
use crate::oauth::{challenge, random_token, wait_for_code};
use crate::{obsidian, secrets, settings};

const AUTH_URL: &str = "https://accounts.spotify.com/authorize";
const TOKEN_URL: &str = "https://accounts.spotify.com/api/token";
const API: &str = "https://api.spotify.com/v1";
// Must match the redirect URI registered in the user's Spotify app.
const REDIRECT_PORT: u16 = 8888;
const SCOPES: &str = "user-read-playback-state user-modify-playback-state user-read-currently-playing \
user-library-read user-library-modify user-top-read user-read-recently-played user-follow-read \
playlist-read-private playlist-read-collaborative playlist-modify-private playlist-modify-public";
const REFRESH: &str = "spotify_refresh";
pub const LASTFM_KEY: &str = "lastfm_api_key";
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(180);
const LIBRARY_TTL: Duration = Duration::from_secs(3600);
const CONTEXT_POLL: Duration = Duration::from_secs(3);
const CONTEXT_COOLDOWN: Duration = Duration::from_secs(2 * 3600);
const TASTE_NOTE: &str = "Música/Gosto musical";
const MAX_LISTED: usize = 60;

static TOKEN: Mutex<Option<(String, Instant)>> = Mutex::new(None);
static LIKED: Mutex<Option<(Vec<Track>, Instant)>> = Mutex::new(None);

#[derive(Clone)]
struct Track {
    uri: String,
    name: String,
    artists: String,
    added: String,
}

impl Track {
    fn from(item: &Value) -> Option<Self> {
        let t = item.get("track").filter(|t| t.is_object()).unwrap_or(item);
        Some(Track {
            uri: t["uri"].as_str()?.to_owned(),
            name: t["name"].as_str().unwrap_or("").to_owned(),
            artists: t["artists"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join(", "),
            added: item["added_at"].as_str().unwrap_or("").get(..7).unwrap_or("").to_owned(),
        })
    }

    fn line(&self) -> String {
        let added = if self.added.is_empty() { String::new() } else { format!(" · curtida {}", self.added) };
        format!("{} — {}{added} [{}]", self.artists, self.name, self.uri)
    }
}

fn client_id() -> Result<String, String> {
    settings::get_str(&settings::read(), "spotifyClientId")
        .map(str::to_owned)
        .ok_or_else(|| "Configure o Client ID do Spotify nas Configurações".into())
}

async fn post_token(form: &[(&str, &str)]) -> Result<Value, String> {
    let response = reqwest::Client::new().post(TOKEN_URL).form(form).send().await.map_err(|e| e.to_string())?;
    let status = response.status();
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("Spotify: {}", body["error_description"].as_str().or(body["error"].as_str()).unwrap_or("falha no token")));
    }
    Ok(body)
}

fn keep_token(body: &Value) -> Result<String, String> {
    let token = body["access_token"].as_str().ok_or("Spotify não devolveu o token de acesso")?.to_owned();
    // PKCE refresh tokens rotate: the new one replaces the old.
    if let Some(refresh) = body["refresh_token"].as_str() {
        secrets::set_secret(REFRESH.into(), refresh.to_owned())?;
    }
    let ttl = body["expires_in"].as_u64().unwrap_or(3600).saturating_sub(60);
    *TOKEN.lock().unwrap() = Some((token.clone(), Instant::now() + Duration::from_secs(ttl)));
    Ok(token)
}

async fn access_token() -> Result<String, String> {
    if let Some((token, until)) = TOKEN.lock().unwrap().as_ref() {
        if Instant::now() < *until {
            return Ok(token.clone());
        }
    }
    let refresh = secrets::get(REFRESH).ok_or("Spotify não está conectado; conecte nas Configurações")?;
    let id = client_id()?;
    keep_token(&post_token(&[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &id)]).await?)
}

/// Opens the Spotify sign-in in the browser and keeps the refresh token. Returns the display name.
#[tauri::command(async)]
pub async fn spotify_connect() -> Result<String, String> {
    let id = client_id()?;
    let listener = TcpListener::bind(("127.0.0.1", REDIRECT_PORT)).map_err(|e| format!("A porta {REDIRECT_PORT} está ocupada: {e}"))?;
    let redirect = format!("http://127.0.0.1:{REDIRECT_PORT}/callback");
    let verifier = random_token()?;
    let state = random_token()?;
    let url = reqwest::Url::parse_with_params(AUTH_URL, &[
        ("client_id", id.as_str()),
        ("response_type", "code"),
        ("redirect_uri", &redirect),
        ("scope", SCOPES),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge(&verifier)),
        ("state", &state),
    ])
    .map_err(|e| e.to_string())?;
    crate::pc::shell_open(url.as_str())?;
    let code = tauri::async_runtime::spawn_blocking(move || wait_for_code(listener, &state, "Spotify", SIGN_IN_TIMEOUT))
        .await
        .map_err(|e| e.to_string())??;
    keep_token(&post_token(&[
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("redirect_uri", &redirect),
        ("client_id", &id),
        ("code_verifier", &verifier),
    ])
    .await?)?;
    let me = call(Method::GET, "/me", &[], None).await?;
    Ok(me["display_name"].as_str().or(me["id"].as_str()).unwrap_or("Spotify").to_owned())
}

#[tauri::command]
pub fn spotify_disconnect() -> Result<(), String> {
    TOKEN.lock().unwrap().take();
    LIKED.lock().unwrap().take();
    secrets::delete_secret(REFRESH.into())
}

async fn send(method: Method, path: &str, query: &[(&str, &str)], body: Option<&Value>) -> Result<(u16, Value), String> {
    let token = access_token().await?;
    let url = if path.starts_with("http") { path.to_owned() } else { format!("{API}{path}") };
    let mut request = reqwest::Client::new().request(method, url).bearer_auth(token).query(query);
    request = match body {
        Some(b) => request.json(b),
        None => request.header("Content-Length", "0"),
    };
    let response = request.send().await.map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

fn error(status: u16, body: &Value) -> String {
    let reason = body["error"]["reason"].as_str().unwrap_or("");
    match (status, reason) {
        (401, _) => "Spotify: sessão expirada; conecte de novo nas Configurações".into(),
        (403, "PREMIUM_REQUIRED") => "Spotify: isso exige Premium".into(),
        (404, "NO_ACTIVE_DEVICE") => "Spotify: nenhum dispositivo ativo; abra o Spotify no PC ou no celular".into(),
        _ => format!("Spotify ({status}): {}", body["error"]["message"].as_str().unwrap_or("erro")),
    }
}

async fn call(method: Method, path: &str, query: &[(&str, &str)], body: Option<Value>) -> Result<Value, String> {
    let (status, value) = send(method, path, query, body.as_ref()).await?;
    if status >= 300 {
        return Err(error(status, &value));
    }
    Ok(value)
}

/// Tries each path in order and moves on when the endpoint is gone; Spotify keeps renaming
/// endpoints for development-mode apps (e.g. /tracks → /items).
async fn call_any(method: Method, paths: &[String], query: &[(&str, &str)], body: Option<Value>) -> Result<Value, String> {
    let mut last = String::new();
    for path in paths {
        let (status, value) = send(method.clone(), path, query, body.as_ref()).await?;
        if status < 300 {
            return Ok(value);
        }
        last = error(status, &value);
        if !matches!(status, 403 | 404 | 405 | 410) || value["error"]["reason"].is_string() {
            break;
        }
    }
    Err(last)
}

async fn pages(path: &str, key: Option<&str>) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut next = Some(format!("{API}{path}"));
    while let Some(url) = next.take() {
        let body = call(Method::GET, &url, &[], None).await?;
        let page = key.map(|k| &body[k]).unwrap_or(&body);
        out.extend(page["items"].as_array().cloned().unwrap_or_default());
        next = page["next"].as_str().map(str::to_owned);
    }
    Ok(out)
}

async fn liked() -> Result<Vec<Track>, String> {
    if let Some((tracks, at)) = LIKED.lock().unwrap().as_ref() {
        if at.elapsed() < LIBRARY_TTL {
            return Ok(tracks.clone());
        }
    }
    let tracks: Vec<Track> = pages("/me/tracks?limit=50", None).await?.iter().filter_map(Track::from).collect();
    *LIKED.lock().unwrap() = Some((tracks.clone(), Instant::now()));
    Ok(tracks)
}

async fn set_liked(id: &str, like: bool) -> Result<(), String> {
    let uri = format!("spotify:track:{id}");
    let method = if like { Method::PUT } else { Method::DELETE };
    if call_any(method.clone(), &["/me/library".into()], &[("uris", &uri)], None).await.is_err() {
        call(method, "/me/tracks", &[("ids", id)], None).await?;
    }
    LIKED.lock().unwrap().take();
    Ok(())
}

async fn is_liked(id: &str) -> Result<bool, String> {
    let uri = format!("spotify:track:{id}");
    let body = match call(Method::GET, "/me/library/contains", &[("uris", &uri)], None).await {
        Ok(body) => body,
        Err(_) => call(Method::GET, "/me/tracks/contains", &[("ids", id)], None).await?,
    };
    Ok(body[0].as_bool().unwrap_or(false))
}

/// Plays on the active device, or on the first available one when none is active.
async fn play(body: Value) -> Result<(), String> {
    let (status, value) = send(Method::PUT, "/me/player/play", &[], Some(&body)).await?;
    if status < 300 {
        return Ok(());
    }
    if status != 404 {
        return Err(error(status, &value));
    }
    let devices = call(Method::GET, "/me/player/devices", &[], None).await?;
    let device = devices["devices"][0]["id"].as_str().ok_or("Spotify: nenhum dispositivo disponível; abra o Spotify no PC ou no celular")?;
    call(Method::PUT, "/me/player/play", &[("device_id", device)], Some(body)).await.map(|_| ())
}

fn play_body(uris: &[&str]) -> Value {
    match uris {
        [one] if !one.starts_with("spotify:track:") && !one.starts_with("spotify:episode:") => json!({ "context_uri": one }),
        _ => json!({ "uris": uris }),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NowPlaying {
    id: String,
    name: String,
    liked: bool,
    next: Option<String>,
    queue: Vec<Upcoming>,
}

#[derive(Serialize)]
pub struct Upcoming {
    title: String,
    artist: String,
    /// Album cover around 300 px.
    image: Option<String>,
}

const QUEUE_SHOWN: usize = 10;

/// The current Spotify track, whether it is liked and what comes next.
#[tauri::command(async)]
pub async fn spotify_now() -> Result<Option<NowPlaying>, String> {
    let current = call(Method::GET, "/me/player/currently-playing", &[], None).await?;
    let Some(id) = current["item"]["id"].as_str() else { return Ok(None) };
    let liked = is_liked(id).await.unwrap_or(false);
    let queue = call(Method::GET, "/me/player/queue", &[], None).await.unwrap_or(Value::Null);
    let next = queue["queue"].get(0).and_then(Track::from).map(|t| format!("{} — {}", t.name, t.artists));
    let name = current["item"]["name"].as_str().unwrap_or("").to_owned();
    let queue = queue["queue"]
        .as_array()
        .into_iter()
        .flatten()
        .take(QUEUE_SHOWN)
        .filter_map(|item| {
            let track = Track::from(item)?;
            let images = item["album"]["images"].as_array().or(item["images"].as_array());
            let image = images.and_then(|i| i.get(1).or(i.first())).and_then(|i| i["url"].as_str()).map(str::to_owned);
            Some(Upcoming { title: track.name, artist: track.artists, image })
        })
        .collect();
    Ok(Some(NowPlaying { id: id.to_owned(), name, liked, next, queue }))
}

#[tauri::command(async)]
pub async fn spotify_like(id: String, like: bool) -> Result<(), String> {
    set_liked(&id, like).await
}

#[derive(Serialize)]
pub struct Device {
    id: String,
    name: String,
    kind: String,
    active: bool,
}

#[tauri::command(async)]
pub async fn spotify_devices() -> Result<Vec<Device>, String> {
    let body = call(Method::GET, "/me/player/devices", &[], None).await?;
    Ok(body["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            Some(Device {
                id: d["id"].as_str()?.to_owned(),
                name: d["name"].as_str().unwrap_or("").to_owned(),
                kind: d["type"].as_str().unwrap_or("").to_owned(),
                active: d["is_active"].as_bool().unwrap_or(false),
            })
        })
        .collect())
}

#[tauri::command(async)]
pub async fn spotify_transfer(id: String) -> Result<(), String> {
    call(Method::PUT, "/me/player", &[], Some(json!({ "device_ids": [id], "play": true }))).await.map(|_| ())
}

#[tauri::command(async)]
pub async fn spotify_play(uri: String) -> Result<(), String> {
    play(play_body(&[&uri])).await
}

/// Jumps ahead in the queue; the API has no "play queue item n", but skipping keeps the queue intact.
#[tauri::command(async)]
pub async fn spotify_skip(count: u32) -> Result<(), String> {
    for _ in 0..count.min(QUEUE_SHOWN as u32) {
        call(Method::POST, "/me/player/next", &[], None).await?;
    }
    Ok(())
}

/// Plays a track known only by title and artist (one that already played this session).
#[tauri::command(async)]
pub async fn spotify_play_track(title: String, artist: String) -> Result<(), String> {
    let query = format!("track:{title} artist:{artist}");
    let body = call(Method::GET, "/search", &[("q", &query), ("type", "track"), ("limit", "1")], None).await?;
    let uri = body["tracks"]["items"][0]["uri"].as_str().ok_or("Spotify: música não encontrada")?;
    play(play_body(&[uri])).await
}

/// Synced lyrics from LRCLIB (`[mm:ss.xx] line` per line), or plain lyrics when there is no timing.
#[tauri::command(async)]
pub async fn lyrics(title: String, artist: String, album: String, duration_ms: u64) -> Result<Option<String>, String> {
    let duration = (duration_ms / 1000).to_string();
    let response = reqwest::Client::new()
        .get("https://lrclib.net/api/get")
        .header("User-Agent", "Navi")
        .query(&[("track_name", title.as_str()), ("artist_name", &artist), ("album_name", &album), ("duration", &duration)])
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if response.status().as_u16() == 404 {
        return Ok(None);
    }
    let body: Value = response.json().await.map_err(|e| e.to_string())?;
    Ok(body["syncedLyrics"].as_str().or(body["plainLyrics"].as_str()).map(str::to_owned))
}

/// Liked tracks added more than a year ago that are not in any top list or the recent plays.
async fn forgotten(limit: usize) -> Result<Vec<Track>, String> {
    let mut known = HashSet::new();
    for range in ["short_term", "medium_term", "long_term"] {
        let top = call(Method::GET, "/me/top/tracks", &[("time_range", range), ("limit", "50")], None).await?;
        known.extend(top["items"].as_array().into_iter().flatten().filter_map(|t| t["uri"].as_str().map(str::to_owned)));
    }
    let recent = call(Method::GET, "/me/player/recently-played", &[("limit", "50")], None).await?;
    known.extend(recent["items"].as_array().into_iter().flatten().filter_map(|i| i["track"]["uri"].as_str().map(str::to_owned)));
    let year_ago = year_ago();
    let mut old: Vec<Track> = liked().await?.into_iter().filter(|t| t.added.as_str() < year_ago.as_str() && !known.contains(&t.uri)).collect();
    shuffle(&mut old);
    old.truncate(limit);
    Ok(old)
}

fn year_ago() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}", t.wYear - 1, t.wMonth)
}

fn shuffle<T>(items: &mut [T]) {
    for i in (1..items.len()).rev() {
        let mut bytes = [0u8; 4];
        let _ = getrandom::getrandom(&mut bytes);
        items.swap(i, u32::from_le_bytes(bytes) as usize % (i + 1));
    }
}

async fn similar(artist: &str) -> Result<String, String> {
    let key = secrets::get(LASTFM_KEY).ok_or("Configure a chave da API do Last.fm nas Configurações (grátis em last.fm/api)")?;
    let body: Value = reqwest::Client::new()
        .get("https://ws.audioscrobbler.com/2.0/")
        .query(&[("method", "artist.getsimilar"), ("artist", artist), ("api_key", &key), ("format", "json"), ("limit", "25"), ("autocorrect", "1")])
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;
    if let Some(message) = body["message"].as_str() {
        return Err(format!("Last.fm: {message}"));
    }
    let known: HashSet<String> = liked().await?.iter().flat_map(|t| t.artists.split(", ").map(str::to_lowercase).collect::<Vec<_>>()).collect();
    let lines: Vec<String> = body["similarartists"]["artist"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| a["name"].as_str())
        .map(|name| if known.contains(&name.to_lowercase()) { format!("{name} (já tem curtidas)") } else { format!("{name} (novo)") })
        .collect();
    Ok(if lines.is_empty() { format!("O Last.fm não conhece artistas parecidos com {artist}.") } else { lines.join("\n") })
}

async fn search(query: &str, kind: &str) -> Result<String, String> {
    let body = call(Method::GET, "/search", &[("q", query), ("type", kind), ("limit", "10")], None).await?;
    let lines: Vec<String> = body[format!("{kind}s")]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|i| i.is_object())
        .map(|i| {
            let by = i["artists"].as_array().map(|a| a.iter().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join(", "));
            let by = by.or_else(|| i["owner"]["display_name"].as_str().map(str::to_owned)).map(|b| format!(" — {b}")).unwrap_or_default();
            format!("{}{by} [{}]", i["name"].as_str().unwrap_or("?"), i["uri"].as_str().unwrap_or(""))
        })
        .collect();
    Ok(if lines.is_empty() { format!("Nada encontrado para \"{query}\".") } else { lines.join("\n") })
}

async fn create_playlist(name: &str, description: &str, uris: &[&str]) -> Result<String, String> {
    let body = json!({ "name": name, "description": description, "public": false });
    let playlist = match call_any(Method::POST, &["/me/playlists".into()], &[], Some(body.clone())).await {
        Ok(p) => p,
        Err(_) => {
            let me = call(Method::GET, "/me", &[], None).await?;
            call(Method::POST, &format!("/users/{}/playlists", me["id"].as_str().unwrap_or("")), &[], Some(body)).await?
        }
    };
    let id = playlist["id"].as_str().ok_or("Spotify não devolveu a playlist criada")?;
    for chunk in uris.chunks(100) {
        call_any(Method::POST, &[format!("/playlists/{id}/items"), format!("/playlists/{id}/tracks")], &[], Some(json!({ "uris": chunk }))).await?;
    }
    Ok(format!("Playlist \"{name}\" criada com {} faixas: {}", uris.len(), playlist["external_urls"]["spotify"].as_str().unwrap_or("")))
}

/// A playlist URI as is, or one of the user's playlists by name.
async fn resolve_playlist(value: &str) -> Result<(String, String), String> {
    if value.starts_with("spotify:") {
        return Ok((value.to_owned(), value.to_owned()));
    }
    let wanted = value.trim().to_lowercase();
    pages("/me/playlists?limit=50", None)
        .await?
        .iter()
        .find(|p| p["name"].as_str().is_some_and(|n| n.trim().to_lowercase() == wanted))
        .and_then(|p| Some((p["uri"].as_str()?.to_owned(), p["name"].as_str()?.to_owned())))
        .ok_or_else(|| format!("Nenhuma playlist sua chamada \"{value}\""))
}

#[derive(Serialize, Clone)]
struct Suggestion {
    app: String,
    uri: String,
    name: String,
}

pub(crate) fn foreground_app(sys: &mut System) -> Option<String> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)) };
    let pid = Pid::from_u32(pid);
    sys.refresh_processes(ProcessesToUpdate::Some(&[pid]), true);
    Some(sys.process(pid)?.name().to_string_lossy().to_lowercase().trim_end_matches(".exe").to_owned())
}

/// Watches the foreground app and suggests its playlist (setting `musicByApp`: app → playlist)
/// when nothing is playing, at most once per app every couple of hours.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut sys = System::new();
        let mut last_app = String::new();
        let mut suggested: HashMap<String, Instant> = HashMap::new();
        loop {
            std::thread::sleep(CONTEXT_POLL);
            let Some(current) = foreground_app(&mut sys) else { continue };
            if current == last_app {
                continue;
            }
            last_app = current.clone();
            let settings = settings::read();
            let Some(target) = settings["musicByApp"].as_object().and_then(|m| {
                m.iter().find(|(k, _)| k.to_lowercase().trim_end_matches(".exe") == current).and_then(|(_, v)| v.as_str())
            }) else {
                continue;
            };
            let playing = crate::media::media_state().is_some_and(|s| s.is_playing);
            let recent = suggested.get(&current).is_some_and(|at| at.elapsed() < CONTEXT_COOLDOWN);
            if playing || recent || !crate::ai::tools::enabled("spotify") || secrets::get(REFRESH).is_none() {
                continue;
            }
            match block_on(resolve_playlist(target)) {
                Ok((uri, name)) => {
                    suggested.insert(current.clone(), Instant::now());
                    let _ = app.emit("spotify://suggest", Suggestion { app: current, uri, name });
                }
                Err(e) => eprintln!("[ilha] musicByApp: {e}"),
            }
        }
    });
}

fn month() -> String {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!("{:04}-{:02}", t.wYear, t.wMonth)
}

/// Appends this month's top artists and tracks to the taste note, flagging artists the note
/// doesn't mention yet. The caller decides when (once a month).
#[tauri::command(async)]
pub async fn spotify_taste_update() -> Result<String, String> {
    let vault = obsidian::vault()?;
    let note = std::fs::read_to_string(vault.join(obsidian::MEMORY_DIR).join(format!("{TASTE_NOTE}.md"))).unwrap_or_default().to_lowercase();
    let artists = call(Method::GET, "/me/top/artists", &[("time_range", "short_term"), ("limit", "20")], None).await?;
    let tracks = call(Method::GET, "/me/top/tracks", &[("time_range", "short_term"), ("limit", "10")], None).await?;
    let names: Vec<&str> = artists["items"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect();
    let fresh: Vec<String> = names.iter().filter(|n| !note.contains(&n.to_lowercase())).map(|n| format!("[[{n}]]")).collect();
    let songs: Vec<String> = tracks["items"].as_array().into_iter().flatten().filter_map(Track::from).map(|t| format!("{} — {}", t.name, t.artists)).collect();
    let mut section = format!("\n## Atualização {}\n- **Top artistas (último mês):** {}\n- **Top músicas:** {}\n", month(), names.join(", "), songs.join("; "));
    if !fresh.is_empty() {
        section.push_str(&format!("- **Novos (não estavam na nota):** {}\n", fresh.join(", ")));
    }
    obsidian::write(TASTE_NOTE, &section, "append")
}

fn uris(input: &Value) -> Vec<&str> {
    input["uris"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

fn listed(tracks: impl Iterator<Item = Track>) -> String {
    let lines: Vec<String> = tracks.take(MAX_LISTED).map(|t| t.line()).collect();
    if lines.is_empty() { "Nenhuma faixa.".into() } else { lines.join("\n") }
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "spotify_search",
        description: "Busca no Spotify. type: track (padrão), artist, album ou playlist. Devolve nomes e URIs para spotify_play/spotify_queue.",
        schema: || json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Texto de busca; aceita filtros como artist:Tim Maia" },
                "type": { "type": "string", "enum": ["track", "artist", "album", "playlist"] },
            },
            "required": ["query"],
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |i| format!("Buscando \"{}\" no Spotify", i["query"].as_str().unwrap_or_default()),
        run: |i| block_on(search(arg(i, "query")?, opt(i, "type").unwrap_or("track"))),
    },
    Tool {
        name: "spotify_play",
        description: "Toca agora no Spotify do usuário. uris: lista de faixas (spotify:track:…) para tocar em sequência, ou uma única URI de playlist, álbum ou artista. Substitui o que está tocando.",
        schema: || json!({
            "type": "object",
            "properties": { "uris": { "type": "array", "items": { "type": "string" } } },
            "required": ["uris"],
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |_| "Tocando no Spotify".into(),
        run: |i| {
            let list = uris(i);
            if list.is_empty() {
                return Err("uris vazio".into());
            }
            block_on(play(play_body(&list)))?;
            Ok("Tocando.".into())
        },
    },
    Tool {
        name: "spotify_queue",
        description: "Adiciona faixas (spotify:track:…) ao fim da fila do Spotify, sem interromper a música atual.",
        schema: || json!({
            "type": "object",
            "properties": { "uris": { "type": "array", "items": { "type": "string" } } },
            "required": ["uris"],
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |i| format!("Adicionando {} faixa(s) à fila", i["uris"].as_array().map_or(0, Vec::len)),
        run: |i| block_on(async {
            for uri in uris(i) {
                call(Method::POST, "/me/player/queue", &[("uri", uri)], None).await?;
            }
            Ok("Na fila.".into())
        }),
    },
    Tool {
        name: "spotify_liked_tracks",
        description: "Lê as músicas curtidas do usuário (quase 2 mil). Filtre por artists (nomes exatos, ex.: os artistas de um gênero da nota Música/Gosto musical) e/ou text (trecho do nome ou artista). Sem filtro, devolve uma amostra aleatória. Até 60 linhas com URI e mês em que curtiu. Use para montar filas e playlists a partir do acervo dele.",
        schema: || json!({
            "type": "object",
            "properties": {
                "artists": { "type": "array", "items": { "type": "string" } },
                "text": { "type": "string" },
            },
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |_| "Lendo suas curtidas".into(),
        run: |i| {
            let artists: HashSet<String> = i["artists"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_lowercase).collect();
            let text = opt(i, "text").map(str::to_lowercase);
            let mut tracks: Vec<Track> = block_on(liked())?
                .into_iter()
                .filter(|t| artists.is_empty() || t.artists.split(", ").any(|a| artists.contains(&a.to_lowercase())))
                .filter(|t| text.as_ref().is_none_or(|q| format!("{} {}", t.name, t.artists).to_lowercase().contains(q)))
                .collect();
            shuffle(&mut tracks);
            Ok(listed(tracks.into_iter()))
        },
    },
    Tool {
        name: "spotify_rediscover",
        description: "Músicas que o usuário curtiu há mais de um ano e não aparecem nos tops nem nas tocadas recentes: \"lembra dessa?\". Devolve uma amostra aleatória com URIs.",
        schema: || json!({
            "type": "object",
            "properties": { "limit": { "type": "integer", "description": "Padrão 10, até 60" } },
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |_| "Procurando curtidas esquecidas".into(),
        run: |i| Ok(listed(block_on(forgotten(i["limit"].as_u64().unwrap_or(10).min(MAX_LISTED as u64) as usize))?.into_iter())),
    },
    Tool {
        name: "spotify_similar_artists",
        description: "Artistas parecidos com um artista, pelo Last.fm, marcando quais o usuário já curte e quais são novos para ele. Use para recomendar; depois busque faixas com spotify_search.",
        schema: || json!({
            "type": "object",
            "properties": { "artist": { "type": "string" } },
            "required": ["artist"],
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |i| format!("Artistas parecidos com {}", i["artist"].as_str().unwrap_or("?")),
        run: |i| block_on(similar(arg(i, "artist")?)),
    },
    Tool {
        name: "spotify_create_playlist",
        description: "Cria uma playlist privada na conta do usuário com as faixas dadas (URIs spotify:track:…), na ordem.",
        schema: || json!({
            "type": "object",
            "properties": {
                "name": { "type": "string" },
                "description": { "type": "string" },
                "uris": { "type": "array", "items": { "type": "string" } },
            },
            "required": ["name", "uris"],
            "additionalProperties": false,
        }),
        level: |_| Level::Sensitive,
        describe: |i| format!("Criar a playlist \"{}\" com {} faixas", i["name"].as_str().unwrap_or("?"), i["uris"].as_array().map_or(0, Vec::len)),
        run: |i| block_on(create_playlist(arg(i, "name")?, opt(i, "description").unwrap_or("Criada pela Navi"), &uris(i))),
    },
    Tool {
        name: "spotify_like",
        description: "Curte (like=true) ou descurte a música que está tocando no Spotify.",
        schema: || json!({
            "type": "object",
            "properties": { "like": { "type": "boolean" } },
            "required": ["like"],
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |i| if i["like"].as_bool() == Some(false) { "Descurtindo a música".into() } else { "Curtindo a música".into() },
        run: |i| block_on(async {
            let now = spotify_now().await?.ok_or("Nada tocando no Spotify")?;
            set_liked(&now.id, i["like"].as_bool().unwrap_or(true)).await?;
            Ok("Feito.".into())
        }),
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_body_picks_context_or_tracks() {
        assert_eq!(play_body(&["spotify:playlist:x"]), json!({ "context_uri": "spotify:playlist:x" }));
        assert_eq!(play_body(&["spotify:track:a"]), json!({ "uris": ["spotify:track:a"] }));
        assert_eq!(play_body(&["spotify:track:a", "spotify:track:b"]), json!({ "uris": ["spotify:track:a", "spotify:track:b"] }));
    }

    #[test]
    fn track_from_saved_item() {
        let item = json!({ "added_at": "2023-05-01T00:00:00Z", "track": { "uri": "spotify:track:a", "name": "Plush", "artists": [{ "name": "STP" }] } });
        assert_eq!(Track::from(&item).unwrap().line(), "STP — Plush · curtida 2023-05 [spotify:track:a]");
    }
}
