//! The island lives in a fixed-size transparent window that never resizes, so the
//! spring animations are never clipped. The window ignores the mouse by default;
//! a 60 Hz cursor hit-test against the pill's rect (reported by the frontend)
//! turns mouse input on only while the cursor is over the pill.

use serde::Deserialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowRect,
};

const HIT_SLOP: f64 = 4.0;

#[derive(Clone, Copy, Deserialize)]
pub struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Rect {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x - HIT_SLOP
            && x <= self.x + self.width + HIT_SLOP
            && y >= self.y - HIT_SLOP
            && y <= self.y + self.height + HIT_SLOP
    }
}

static ISLAND_RECT: Mutex<Rect> = Mutex::new(Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 });

#[tauri::command]
pub fn set_island_rect(rect: Rect) {
    *ISLAND_RECT.lock().unwrap() = rect;
}

/// Pins the window to the top-center of the primary monitor; returns its origin and scale.
fn place(window: &WebviewWindow) -> Option<(PhysicalPosition<i32>, f64)> {
    let monitor = window.primary_monitor().ok()??;
    let size = window.outer_size().ok()?;
    let origin = PhysicalPosition::new(
        monitor.position().x + (monitor.size().width as i32 - size.width as i32) / 2,
        monitor.position().y,
    );
    if window.outer_position().ok()? != origin {
        window.set_position(origin).ok()?;
    }
    Some((origin, monitor.scale_factor()))
}

/// True when the foreground window covers the whole primary monitor (games, video, F11).
fn is_foreground_fullscreen() -> bool {
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return false;
        }
        let mut class = [0u16; 32];
        let len = GetClassNameW(hwnd, &mut class) as usize;
        let class = String::from_utf16_lossy(&class[..len]);
        if class == "Progman" || class == "WorkerW" {
            return false;
        }
        let primary = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) != primary {
            return false;
        }
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        let mut rect = RECT::default();
        GetMonitorInfoW(primary, &mut info).as_bool()
            && GetWindowRect(hwnd, &mut rect).is_ok()
            && rect == info.rcMonitor
    }
}

pub fn start(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else { return };
    let _ = window.set_ignore_cursor_events(true);

    std::thread::spawn(move || {
        let mut placement = place(&window);
        let mut hovering = false;
        let mut fullscreen = false;

        for tick in 0u64.. {
            std::thread::sleep(Duration::from_millis(16));

            if tick % 60 == 0 {
                placement = place(&window).or(placement);
                let now_fullscreen = is_foreground_fullscreen();
                if now_fullscreen != fullscreen {
                    fullscreen = now_fullscreen;
                    let _ = window.emit("island://fullscreen", fullscreen);
                }
            }

            let Some((origin, scale)) = placement else { continue };
            let mut cursor = POINT::default();
            if unsafe { GetCursorPos(&mut cursor) }.is_err() {
                continue;
            }
            let x = (cursor.x - origin.x) as f64 / scale;
            let y = (cursor.y - origin.y) as f64 / scale;
            let inside = !fullscreen && ISLAND_RECT.lock().unwrap().contains(x, y);

            if inside != hovering {
                hovering = inside;
                let _ = window.set_ignore_cursor_events(!inside);
                let _ = window.emit("island://hover", inside);
            }
        }
    });
}
