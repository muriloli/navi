//! Text to speech with Piper, a neural voice that runs locally (free, offline). Sentences are
//! synthesized on one thread and played on another, so the next one is ready while the
//! current one plays. Files live in `%APPDATA%\Ilha\piper`.

use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};
use tauri::ipc::Channel;
use tauri::{AppHandle, Emitter};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Media::Audio::{PlaySoundW, SND_FILENAME, SND_FLAGS, SND_NODEFAULT, SND_SYNC};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const VOICE: &str = "pt_BR-faber-medium";
const BIN_URL: &str = "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip";
// v1.0.0: newer retrained voices use a config format this Piper build can't read.
const VOICE_URL: &str = "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/pt/pt_BR/faber/medium/pt_BR-faber-medium.onnx";

/// Bumped by `tts_stop`; queued sentences from an older generation are dropped.
static GENERATION: AtomicU64 = AtomicU64::new(0);
static PENDING: AtomicUsize = AtomicUsize::new(0);
static NEXT_FILE: AtomicU64 = AtomicU64::new(0);
static INSTALLING: AtomicBool = AtomicBool::new(false);
static QUEUE: OnceLock<Mutex<Sender<(u64, String, f32)>>> = OnceLock::new();

fn dir() -> PathBuf {
    crate::settings::data_dir().join("piper")
}

fn exe() -> PathBuf {
    dir().join(r"piper\piper.exe")
}

fn model() -> PathBuf {
    dir().join(format!("{VOICE}.onnx"))
}

fn finished(app: &AppHandle) {
    if PENDING.fetch_sub(1, Ordering::Relaxed) == 1 {
        let _ = app.emit("voice://speaking", false);
    }
}

fn synthesize(text: &str, rate: f32) -> Option<PathBuf> {
    let path = std::env::temp_dir().join(format!("navi-fala-{}.wav", NEXT_FILE.fetch_add(1, Ordering::Relaxed)));
    let length_scale = format!("{:.2}", 1.0 / rate.clamp(0.5, 2.0));
    let mut child = Command::new(exe())
        .args(["-m", &model().to_string_lossy(), "-f", &path.to_string_lossy(), "--length_scale", &length_scale])
        .current_dir(dir().join("piper"))
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // Piper speaks one line per utterance.
    let line = text.replace(['\r', '\n'], " ");
    child.stdin.take()?.write_all(format!("{line}\n").as_bytes()).ok()?;
    child.wait().ok()?.success().then_some(path)
}

pub fn start(app: &AppHandle) {
    let (text_tx, text_rx) = channel::<(u64, String, f32)>();
    let (wav_tx, wav_rx) = channel::<(u64, Option<PathBuf>)>();
    let _ = QUEUE.set(Mutex::new(text_tx));

    std::thread::spawn(move || {
        for (generation, text, rate) in text_rx {
            let wav = (generation == GENERATION.load(Ordering::Relaxed)).then(|| synthesize(&text, rate)).flatten();
            let _ = wav_tx.send((generation, wav));
        }
    });
    let app = app.clone();
    std::thread::spawn(move || {
        for (generation, wav) in wav_rx {
            if let Some(path) = wav {
                if generation == GENERATION.load(Ordering::Relaxed) {
                    let file = HSTRING::from(path.as_os_str());
                    unsafe {
                        let _ = PlaySoundW(&file, None, SND_FILENAME | SND_SYNC | SND_NODEFAULT);
                    }
                }
                let _ = std::fs::remove_file(path);
            }
            finished(&app);
        }
    });
}

#[tauri::command]
pub fn tts_ready() -> bool {
    exe().exists() && model().exists()
}

#[tauri::command]
pub fn tts_speak(app: AppHandle, text: String, rate: f32) {
    let Some(queue) = QUEUE.get() else { return };
    if PENDING.fetch_add(1, Ordering::Relaxed) == 0 {
        let _ = app.emit("voice://speaking", true);
    }
    if queue.lock().unwrap().send((GENERATION.load(Ordering::Relaxed), text, rate)).is_err() {
        finished(&app);
    }
}

#[tauri::command]
pub fn tts_stop() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
    unsafe {
        let _ = PlaySoundW(PCWSTR::null(), None, SND_FLAGS(0));
    }
}

/// Downloads Piper and the voice. `on_progress` gets 0–100.
#[tauri::command]
pub async fn tts_install(on_progress: Channel<u32>) -> Result<(), String> {
    if INSTALLING.swap(true, Ordering::Relaxed) {
        return Err("O download já está em andamento.".into());
    }
    let result = async {
        std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
        if !exe().exists() {
            let zip = dir().join("piper.zip");
            crate::voice::download(BIN_URL, &zip, &on_progress, (0, 25)).await?;
            crate::pc::powershell(
                "Expand-Archive -LiteralPath $env:ILHA_ZIP -DestinationPath $env:ILHA_DEST -Force",
                &[("ILHA_ZIP", &zip.to_string_lossy()), ("ILHA_DEST", &dir().to_string_lossy())],
            )?;
            let _ = std::fs::remove_file(&zip);
        }
        if !model().exists() {
            let config = dir().join(format!("{VOICE}.onnx.json"));
            crate::voice::download(&format!("{VOICE_URL}.json"), &config, &on_progress, (25, 1)).await?;
            crate::voice::download(VOICE_URL, &model(), &on_progress, (26, 74)).await?;
        }
        let _ = on_progress.send(100);
        Ok(())
    }
    .await;
    INSTALLING.store(false, Ordering::Relaxed);
    result
}
