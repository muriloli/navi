use serde::Serialize;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

#[derive(Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VolumeInfo {
    level: u32,
    is_muted: bool,
}

fn endpoint() -> Result<IAudioEndpointVolume, String> {
    crate::com_init();
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).map_err(|e| e.to_string())?;
        device.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())
    }
}

fn read(volume: &IAudioEndpointVolume) -> Result<VolumeInfo, String> {
    unsafe {
        Ok(VolumeInfo {
            level: (volume.GetMasterVolumeLevelScalar().map_err(|e| e.to_string())? * 100.0).round() as u32,
            is_muted: volume.GetMute().map_err(|e| e.to_string())?.as_bool(),
        })
    }
}

#[tauri::command(async)]
pub fn get_volume() -> Result<VolumeInfo, String> {
    read(&endpoint()?)
}

#[tauri::command(async)]
pub fn set_volume(level: u32) -> Result<(), String> {
    let level = level.min(100) as f32 / 100.0;
    unsafe { endpoint()?.SetMasterVolumeLevelScalar(level, std::ptr::null()).map_err(|e| e.to_string()) }
}

#[tauri::command(async)]
pub fn toggle_mute() -> Result<bool, String> {
    let volume = endpoint()?;
    let muted = !read(&volume)?.is_muted;
    unsafe { volume.SetMute(muted, std::ptr::null()).map_err(|e| e.to_string())? };
    Ok(muted)
}

/// Emits `volume://changed` whenever the system volume or mute state changes.
// ponytail: 100 ms poll; switch to IAudioEndpointVolumeCallback if it ever shows up in a profile.
pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let mut volume = endpoint().ok();
        let mut last = volume.as_ref().and_then(|v| read(v).ok());
        for tick in 1u64.. {
            std::thread::sleep(Duration::from_millis(100));
            // Re-acquire periodically so a new default output device is picked up.
            if tick % 50 == 0 {
                volume = endpoint().ok();
            }
            let Some(Ok(current)) = volume.as_ref().map(read) else {
                volume = endpoint().ok();
                continue;
            };
            if last != Some(current) {
                if last.is_some() {
                    let _ = app.emit("volume://changed", current);
                }
                last = Some(current);
            }
        }
    });
}
