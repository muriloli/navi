//! Now-playing via Windows SMTC (works with Spotify and any player that reports to
//! the system media overlay). Event-driven: SMTC change events wake a watcher thread
//! that emits `media://state` only when something actually changed.

use serde::Serialize;
use std::sync::{mpsc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use windows::core::RuntimeType;
use windows::Foundation::{DateTime, TimeSpan, TypedEventHandler};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Storage::Streams::{DataReader, InputStreamOptions};

const MAX_ART_BYTES: u32 = 8 * 1024 * 1024;

#[derive(Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MediaState {
    title: String,
    artist: String,
    album: String,
    app: String,
    pub(crate) is_playing: bool,
    position_ms: u64,
    duration_ms: u64,
    /// Unix ms at which `position_ms` was sampled; the UI extrapolates from here.
    updated_at_ms: u64,
    art_id: u64,
}

static ART: Mutex<Vec<u8>> = Mutex::new(Vec::new());
static STATE: Mutex<Option<MediaState>> = Mutex::new(None);

#[tauri::command]
pub fn media_art() -> tauri::ipc::Response {
    tauri::ipc::Response::new(ART.lock().unwrap().clone())
}

#[derive(PartialEq)]
enum Change {
    Properties,
    Other,
}

fn notify<S: RuntimeType + 'static, A: RuntimeType + 'static>(
    tx: &mpsc::Sender<Change>,
    kind: fn() -> Change,
) -> TypedEventHandler<S, A> {
    let tx = tx.clone();
    TypedEventHandler::new(move |_, _| {
        let _ = tx.send(kind());
        Ok(())
    })
}

fn timespan_ms(t: TimeSpan) -> u64 {
    (t.Duration.max(0) / 10_000) as u64
}

fn datetime_unix_ms(t: DateTime) -> u64 {
    const UNIX_EPOCH_100NS: i64 = 116_444_736_000_000_000;
    ((t.UniversalTime - UNIX_EPOCH_100NS).max(0) / 10_000) as u64
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn app_name(session: &Session) -> String {
    let aumid = session.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
    let name = aumid.rsplit(['\\', '!']).next().unwrap_or(&aumid);
    name.trim_end_matches(".exe").to_string()
}

fn read_art(session: &Session) -> windows::core::Result<Vec<u8>> {
    let props = session.TryGetMediaPropertiesAsync()?.get()?;
    let stream = props.Thumbnail()?.OpenReadAsync()?.get()?;
    let size = (stream.Size()? as u32).min(MAX_ART_BYTES);
    let reader = DataReader::CreateDataReader(&stream)?;
    reader.SetInputStreamOptions(InputStreamOptions::ReadAhead)?;
    let loaded = reader.LoadAsync(size)?.get()?;
    let mut bytes = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

fn read_state(session: &Session, art_id: u64) -> windows::core::Result<MediaState> {
    let props = session.TryGetMediaPropertiesAsync()?.get()?;
    let playback = session.GetPlaybackInfo()?;
    let timeline = session.GetTimelineProperties()?;
    let updated = datetime_unix_ms(timeline.LastUpdatedTime()?);
    Ok(MediaState {
        title: props.Title()?.to_string(),
        artist: props.Artist()?.to_string(),
        album: props.AlbumTitle()?.to_string(),
        app: app_name(session),
        is_playing: playback.PlaybackStatus()? == PlaybackStatus::Playing,
        position_ms: timespan_ms(timeline.Position()?),
        duration_ms: timespan_ms(timeline.EndTime()?),
        updated_at_ms: if updated == 0 { now_ms() } else { updated },
        art_id,
    })
}

fn watch(app: &AppHandle) -> windows::core::Result<()> {
    let manager = SessionManager::RequestAsync()?.get()?;
    let (tx, rx) = mpsc::channel::<Change>();
    manager.CurrentSessionChanged(&notify(&tx, || Change::Properties))?;
    manager.SessionsChanged(&notify(&tx, || Change::Other))?;

    let mut bound_app = String::new();
    let mut unbind: Option<Box<dyn Fn()>> = None;
    let mut art_id = 0u64;
    let mut change = Change::Properties;

    loop {
        let session = manager.GetCurrentSession().ok();
        let current_app = session.as_ref().map(app_name).unwrap_or_default();

        if current_app != bound_app {
            if let Some(f) = unbind.take() {
                f();
            }
            if let Some(s) = &session {
                let props = s.MediaPropertiesChanged(&notify(&tx, || Change::Properties))?;
                let playback = s.PlaybackInfoChanged(&notify(&tx, || Change::Other))?;
                let timeline = s.TimelinePropertiesChanged(&notify(&tx, || Change::Other))?;
                let s = s.clone();
                unbind = Some(Box::new(move || {
                    let _ = s.RemoveMediaPropertiesChanged(props);
                    let _ = s.RemovePlaybackInfoChanged(playback);
                    let _ = s.RemoveTimelinePropertiesChanged(timeline);
                }));
            }
            bound_app = current_app;
            change = Change::Properties;
        }

        // Players often update the thumbnail a moment after the title, so the art is
        // re-read on every properties event and only bumped when the bytes differ.
        if let (Some(s), Change::Properties) = (&session, &change) {
            // A null thumbnail surfaces as an error; treat it as "no art" so the previous cover is cleared.
            let bytes = read_art(s).unwrap_or_default();
            let mut art = ART.lock().unwrap();
            if *art != bytes {
                *art = bytes;
                art_id += 1;
            }
        }

        let state = session.as_ref().and_then(|s| read_state(s, art_id).ok());
        let mut last = STATE.lock().unwrap();
        if state != *last {
            let _ = app.emit("media://state", &state);
            *last = state;
        }
        drop(last);

        change = rx.recv_timeout(Duration::from_secs(2)).unwrap_or(Change::Other);
        std::thread::sleep(Duration::from_millis(40));
        while let Ok(next) = rx.try_recv() {
            if next == Change::Properties {
                change = Change::Properties;
            }
        }
    }
}

pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        crate::com_init();
        if let Err(e) = watch(&app) {
            eprintln!("[ilha] media watcher stopped: {e}");
        }
    });
}

#[tauri::command]
pub fn media_state() -> Option<MediaState> {
    STATE.lock().unwrap().clone()
}

fn current_session() -> Result<Session, String> {
    crate::com_init();
    SessionManager::RequestAsync()
        .and_then(|op| op.get())
        .and_then(|m| m.GetCurrentSession())
        .map_err(|e| format!("No active media session: {e}"))
}

#[tauri::command(async)]
pub fn media_play_pause() -> Result<(), String> {
    current_session()?.TryTogglePlayPauseAsync().and_then(|op| op.get()).map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn media_next() -> Result<(), String> {
    current_session()?.TrySkipNextAsync().and_then(|op| op.get()).map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn media_previous() -> Result<(), String> {
    current_session()?.TrySkipPreviousAsync().and_then(|op| op.get()).map(|_| ()).map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn media_seek(position_ms: u64) -> Result<(), String> {
    let ticks = i64::try_from(position_ms).ok().and_then(|ms| ms.checked_mul(10_000)).ok_or("Position too large")?;
    current_session()?
        .TryChangePlaybackPositionAsync(ticks)
        .and_then(|op| op.get())
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub const TOOLS: &[crate::ai::tools::Tool] = &[
    crate::ai::tools::Tool {
        name: "media_now_playing",
        description: "Diz o que está tocando agora (Spotify, navegador ou qualquer player do controle de mídia do Windows).",
        schema: || serde_json::json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        level: |_| crate::ai::tools::Level::Safe,
        describe: |_| "Vendo o que está tocando".into(),
        run: |_| Ok(match media_state() {
            Some(s) => format!("{} — {} ({}), {}", s.title, s.artist, s.app, if s.is_playing { "tocando" } else { "pausado" }),
            None => "Nada tocando.".into(),
        }),
    },
    crate::ai::tools::Tool {
        name: "media_control",
        description: "Controla a música: play_pause, next ou previous.",
        schema: || serde_json::json!({
            "type": "object",
            "properties": { "action": { "type": "string", "enum": ["play_pause", "next", "previous"] } },
            "required": ["action"],
            "additionalProperties": false,
        }),
        level: |_| crate::ai::tools::Level::Safe,
        describe: |i| match i["action"].as_str() {
            Some("next") => "Próxima música".into(),
            Some("previous") => "Música anterior".into(),
            _ => "Play/pause".into(),
        },
        run: |i| {
            match crate::ai::tools::arg(i, "action")? {
                "play_pause" => media_play_pause(),
                "next" => media_next(),
                "previous" => media_previous(),
                other => Err(format!("Ação desconhecida: {other}")),
            }?;
            Ok("Feito.".into())
        },
    },
];
