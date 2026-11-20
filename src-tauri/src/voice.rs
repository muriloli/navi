//! Speech to text with whisper.cpp running locally: free, offline and independent of the
//! Windows speech service. The binary and model are downloaded once to `%APPDATA%\Ilha\whisper`.
//! It runs on the graphics card through Vulkan (any recent AMD, NVIDIA or Intel driver) and
//! falls back to the processor when there is none.
//! Audio comes from the default microphone through waveIn (16 kHz mono PCM).

use futures_util::StreamExt;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tauri::ipc::Channel;
use windows::Win32::Media::Audio::{
    waveInAddBuffer, waveInClose, waveInOpen, waveInPrepareHeader, waveInReset, waveInStart, waveInUnprepareHeader,
    CALLBACK_NULL, HWAVEIN, WAVEFORMATEX, WAVEHDR, WAVE_FORMAT_PCM, WAVE_MAPPER, WHDR_DONE,
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const RATE: u32 = 16_000;
const CHUNK_SAMPLES: usize = 1_600; // 100 ms
const BUFFERS: usize = 4;
/// Speech must be this many times louder than the room noise measured while recording.
const SPEECH_OVER_NOISE: f32 = 3.0;
const MIN_SPEECH_RMS: f32 = 0.006;
/// Short, since a cut-off sentence lands in the input and the next dictation continues it.
const END_SILENCE: Duration = Duration::from_millis(1_200);
const NO_SPEECH: Duration = Duration::from_secs(8);
const MAX_LENGTH: Duration = Duration::from_secs(90);

const BIN_URL: &str = "https://github.com/ggml-org/whisper.cpp/releases/download/b5454/whisper-bin-x64.zip";
/// whisper.cpp ships no Vulkan build for Windows; llama.cpp's backend from the same ggml release
/// loads into it. Keep the two releases in step when updating either.
const GPU_URL: &str = "https://github.com/ggml-org/llama.cpp/releases/download/b11433/llama-b11433-bin-win-vulkan-x64.zip";
const GPU_DLL: &str = "ggml-vulkan.dll";
const MODEL: &str = "ggml-large-v3-turbo-q5_0.bin";
const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin";
/// Models of earlier versions, removed once the current one is in place.
const OLD_MODELS: &[&str] = &["ggml-small.bin"];
/// Words the user says often; whisper spells names right when they appear in the prompt.
const BASE_VOCABULARY: &str = "Navi, Spotify, Claude, Claude Code, Obsidian, Gmail, Google Agenda, PowerShell";

static STOP: AtomicBool = AtomicBool::new(false);
/// True while the microphone is being recorded; the wake listener stays off meanwhile.
pub static RECORDING: AtomicBool = AtomicBool::new(false);
static INSTALLING: AtomicBool = AtomicBool::new(false);

fn dir() -> PathBuf {
    crate::settings::data_dir().join("whisper")
}

fn cli() -> PathBuf {
    dir().join(r"bin\Release\whisper-cli.exe")
}

fn gpu() -> PathBuf {
    dir().join(r"bin\Release").join(GPU_DLL)
}

fn model() -> PathBuf {
    dir().join(MODEL)
}

fn rms(samples: &[i16]) -> f32 {
    let sum: f64 = samples.iter().map(|&s| (s as f64 / 32768.0).powi(2)).sum();
    (sum / samples.len().max(1) as f64).sqrt() as f32
}

/// Records until `voice_stop` is called or, with `auto_stop`, until the speaker pauses
/// (or never starts talking).
fn record(auto_stop: bool) -> Result<Vec<i16>, String> {
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let mut device = HWAVEIN::default();
    if unsafe { waveInOpen(Some(&mut device), WAVE_MAPPER, &format, 0, 0, CALLBACK_NULL) } != 0 {
        return Err("Não consegui abrir o microfone. Confira se ele está conectado e liberado em Privacidade → Microfone.".into());
    }
    let header_size = std::mem::size_of::<WAVEHDR>() as u32;
    let mut buffers = vec![vec![0i16; CHUNK_SAMPLES]; BUFFERS];
    let mut headers: Vec<WAVEHDR> = buffers
        .iter_mut()
        .map(|b| WAVEHDR { lpData: windows::core::PSTR(b.as_mut_ptr() as _), dwBufferLength: (CHUNK_SAMPLES * 2) as u32, ..Default::default() })
        .collect();
    unsafe {
        for h in headers.iter_mut() {
            waveInPrepareHeader(device, h, header_size);
            waveInAddBuffer(device, h, header_size);
        }
        waveInStart(device);
    }

    let started = Instant::now();
    let mut audio = Vec::new();
    let mut last_voice: Option<Instant> = None;
    // Starts high and follows the quietest chunks, so it settles on the room's noise level.
    let mut noise = f32::MAX;
    let mut peak = 0f32;
    loop {
        let mut idle = true;
        for (h, b) in headers.iter_mut().zip(&buffers) {
            if h.dwFlags & WHDR_DONE == 0 {
                continue;
            }
            idle = false;
            let chunk = &b[..h.dwBytesRecorded as usize / 2];
            let level = rms(chunk);
            noise = if level < noise { level } else { noise * 0.995 + level * 0.005 };
            peak = peak.max(level);
            if level > (noise * SPEECH_OVER_NOISE).max(MIN_SPEECH_RMS) {
                last_voice = Some(Instant::now());
            }
            audio.extend_from_slice(chunk);
            h.dwFlags &= !WHDR_DONE;
            unsafe { waveInAddBuffer(device, h, header_size) };
        }
        let paused = match last_voice {
            Some(t) => t.elapsed() > END_SILENCE,
            None => started.elapsed() > NO_SPEECH,
        };
        let done = STOP.load(Ordering::Relaxed) || started.elapsed() > MAX_LENGTH || (auto_stop && paused);
        if done {
            break;
        }
        if idle {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    unsafe {
        waveInReset(device);
        for h in headers.iter_mut() {
            waveInUnprepareHeader(device, h, header_size);
        }
        waveInClose(device);
    }
    eprintln!("[ilha] voice: noise {noise:.4}, peak {peak:.4}, {:.1}s", audio.len() as f32 / RATE as f32);
    Ok(if last_voice.is_some() || !auto_stop { audio } else { Vec::new() })
}

fn wav(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    samples.iter().for_each(|s| out.extend_from_slice(&s.to_le_bytes()));
    out
}

fn transcribe(samples: &[i16]) -> Result<String, String> {
    let path = std::env::temp_dir().join("navi-voz.wav");
    std::fs::write(&path, wav(samples)).map_err(|e| e.to_string())?;
    let threads = std::thread::available_parallelism().map(|n| n.get().min(16)).unwrap_or(4).to_string();
    let output = Command::new(cli())
        .args(["-m", &model().to_string_lossy(), "-f", &path.to_string_lossy(), "-l", "pt", "-nt", "-np", "-t", &threads])
        .args(["--prompt", &prompt(), "-ac", &audio_ctx(samples.len()).to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Não consegui rodar o Whisper: {e}"))?;
    let _ = std::fs::remove_file(&path);
    if !output.status.success() {
        return Err(format!("O Whisper falhou: {}", String::from_utf8_lossy(&output.stderr).lines().last().unwrap_or_default()));
    }
    let text = String::from_utf8_lossy(&output.stdout).split_whitespace().collect::<Vec<_>>().join(" ");
    // Whisper writes this for silence or noise instead of returning nothing.
    Ok(if text.starts_with('[') && text.ends_with(']') { String::new() } else { text })
}

/// Whisper encodes a fixed 30 s window (1500 frames) however short the clip; sizing the window
/// to the recording makes the large model about twice as fast. Below ~640 frames it starts
/// repeating short phrases, hence the floor.
fn audio_ctx(samples: usize) -> usize {
    (samples * 50 / RATE as usize + 128).clamp(640, 1500)
}

fn prompt() -> String {
    let settings = crate::settings::read();
    match crate::settings::get_str(&settings, "voiceVocabulary") {
        Some(extra) => format!("{BASE_VOCABULARY}, {extra}."),
        None => format!("{BASE_VOCABULARY}."),
    }
}

#[tauri::command]
pub fn voice_ready() -> bool {
    cli().exists() && gpu().exists() && model().exists()
}

/// Records one utterance and returns its text. `on_status` reports "transcrevendo" once
/// recording ends, since local transcription takes a second or two.
#[tauri::command(async)]
pub fn voice_listen(on_status: Channel<String>, auto_stop: bool) -> Result<String, String> {
    if !voice_ready() {
        return Err("Baixe o reconhecimento de voz em Configurações → IA → Voz.".into());
    }
    STOP.store(false, Ordering::Relaxed);
    RECORDING.store(true, Ordering::Relaxed);
    let audio = record(auto_stop);
    RECORDING.store(false, Ordering::Relaxed);
    let audio = audio?;
    if audio.is_empty() {
        return Ok(String::new());
    }
    let _ = on_status.send("transcrevendo".into());
    transcribe(&audio)
}

#[tauri::command]
pub fn voice_stop() {
    STOP.store(true, Ordering::Relaxed);
}

pub(crate) async fn download(url: &str, to: &PathBuf, progress: &Channel<u32>, weight: (u32, u32)) -> Result<(), String> {
    let response = reqwest::get(url).await.and_then(|r| r.error_for_status()).map_err(|e| e.to_string())?;
    let total = response.content_length().unwrap_or(0).max(1);
    let part = to.with_extension("part");
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut done = 0u64;
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        file.write_all(&chunk).map_err(|e| e.to_string())?;
        done += chunk.len() as u64;
        let _ = progress.send(weight.0 + (done * weight.1 as u64 / total) as u32);
    }
    drop(file);
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// Downloads whisper.cpp and the model. `on_progress` gets 0–100.
#[tauri::command]
pub async fn voice_install(on_progress: Channel<u32>) -> Result<(), String> {
    if INSTALLING.swap(true, Ordering::Relaxed) {
        return Err("O download já está em andamento.".into());
    }
    let result = async {
        std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
        if !cli().exists() {
            let zip = dir().join("whisper-bin-x64.zip");
            download(BIN_URL, &zip, &on_progress, (0, 3)).await?;
            let dest = dir().join("bin");
            crate::pc::powershell(
                "Expand-Archive -LiteralPath $env:ILHA_ZIP -DestinationPath $env:ILHA_DEST -Force",
                &[("ILHA_ZIP", &zip.to_string_lossy()), ("ILHA_DEST", &dest.to_string_lossy())],
            )?;
            let _ = std::fs::remove_file(&zip);
        }
        if !gpu().exists() {
            let zip = dir().join("vulkan.zip");
            download(GPU_URL, &zip, &on_progress, (3, 5)).await?;
            let unpacked = dir().join("vulkan");
            crate::pc::powershell(
                "Expand-Archive -LiteralPath $env:ILHA_ZIP -DestinationPath $env:ILHA_TMP -Force; \
                 Copy-Item (Join-Path $env:ILHA_TMP $env:ILHA_DLL) $env:ILHA_DEST",
                &[
                    ("ILHA_ZIP", &zip.to_string_lossy()),
                    ("ILHA_TMP", &unpacked.to_string_lossy()),
                    ("ILHA_DLL", GPU_DLL),
                    ("ILHA_DEST", &gpu().to_string_lossy()),
                ],
            )?;
            let _ = std::fs::remove_file(&zip);
            let _ = std::fs::remove_dir_all(&unpacked);
        }
        if !model().exists() {
            download(MODEL_URL, &model(), &on_progress, (8, 92)).await?;
        }
        for old in OLD_MODELS {
            let _ = std::fs::remove_file(dir().join(old));
        }
        let _ = on_progress.send(100);
        Ok(())
    }
    .await;
    INSTALLING.store(false, Ordering::Relaxed);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_matches_data() {
        let bytes = wav(&[0, 1000, -1000]);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 6);
        assert_eq!(bytes.len(), 44 + 6);
    }

    #[test]
    fn audio_ctx_follows_length() {
        assert_eq!(audio_ctx(RATE as usize * 4), 640);
        assert_eq!(audio_ctx(RATE as usize * 20), 1128);
        assert_eq!(audio_ctx(RATE as usize * 90), 1500);
    }

    #[test]
    fn rms_of_full_scale_and_silence() {
        assert_eq!(rms(&[0; 1600]), 0.0);
        assert!((rms(&[16384; 1600]) - 0.5).abs() < 1e-3);
    }
}
