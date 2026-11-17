//! The island lives in a fixed-size transparent window that never resizes, so the
//! spring animations are never clipped. The window ignores the mouse by default;
//! a 60 Hz cursor hit-test against the pill's rect (reported by the frontend)
//! turns mouse input on only while the cursor is over the pill.

use serde::Deserialize;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewWindow};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC, GetDIBits,
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, ReleaseDC, SelectObject, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HDC, MONITORINFO, MONITOR_DEFAULTTONULL,
    MONITOR_DEFAULTTOPRIMARY, SRCCOPY, SetStretchBltMode, StretchBlt, HALFTONE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowRect, SetWindowDisplayAffinity,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

/// Margin around the pill that still counts as hovering it. Above the pill the margin reaches
/// the top edge of the screen, the easiest place to throw the cursor at.
const HIT_SLOP_X: f64 = 10.0;
const HIT_SLOP_BOTTOM: f64 = 8.0;
/// Backdrop samples are taken this far left/right of the pill, past its glow and shadow.
const SAMPLE_GAP: f64 = 48.0;
const SAMPLE_WIDTH: f64 = 24.0;
/// Hysteresis so the pill doesn't flicker on mid-grey backgrounds.
const DARK_ENTER: f32 = 0.2;
const DARK_EXIT: f32 = 0.3;
/// Must match `GLASS_MARGIN` in Island.tsx: extra backdrop the refraction pulls in from past the edge.
const GLASS_MARGIN: f64 = 16.0;

#[derive(Clone, Copy, Deserialize)]
pub struct Rect {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

impl Rect {
    fn contains(&self, x: f64, y: f64) -> bool {
        // A hidden island reports an empty rect.
        self.width > 0.0
            && x >= self.x - HIT_SLOP_X
            && x <= self.x + self.width + HIT_SLOP_X
            // The window sits at the top of the monitor: below zero is another monitor.
            && y >= 0.0
            && y <= self.y + self.height + HIT_SLOP_BOTTOM
    }
}

static ISLAND_RECT: Mutex<Rect> = Mutex::new(Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 });

static BACKDROP_DARK: AtomicBool = AtomicBool::new(false);
/// How the island presents itself, as an index into `PRESENCE`. Kept so the frontend can ask
/// on load: the first `island://presence` event can fire before the webview is listening.
static PRESENCE_NOW: AtomicU8 = AtomicU8::new(SHOWN);
const SHOWN: u8 = 0;
/// Resting as a thin bar over a fullscreen window (`showInFullscreen` on).
const SLIM: u8 = 1;
/// Out of sight: a fullscreen window without `showInFullscreen`, or an app listed in `hideInApps`.
const HIDDEN: u8 = 2;
const PRESENCE: [&str; 3] = ["shown", "slim", "hidden"];
/// Mirrors the `adaptiveColor` setting: the backdrop is only sampled while something uses it.
static ADAPTIVE_COLOR: AtomicBool = AtomicBool::new(true);
/// Mirrors the `showInFullscreen` setting: when on, a fullscreen window does not hide the island.
static SHOW_IN_FULLSCREEN: AtomicBool = AtomicBool::new(false);

/// Keeps the loop in step with the settings it reads: `adaptiveColor` (on unless set to false)
/// and `showInFullscreen` (off unless set to true).
pub fn apply(settings: &serde_json::Value) {
    ADAPTIVE_COLOR.store(settings["adaptiveColor"].as_bool() != Some(false), Ordering::Relaxed);
    SHOW_IN_FULLSCREEN.store(settings["showInFullscreen"].as_bool() == Some(true), Ordering::Relaxed);
}

#[tauri::command]
pub fn set_island_rect(rect: Rect) {
    *ISLAND_RECT.lock().unwrap() = rect;
}

#[tauri::command]
pub fn is_backdrop_dark() -> bool {
    BACKDROP_DARK.load(Ordering::Relaxed)
}

#[tauri::command]
pub fn island_presence() -> &'static str {
    PRESENCE[PRESENCE_NOW.load(Ordering::Relaxed) as usize]
}

/// Liquid Glass: hides the island from screen capture, so its own backdrop grab sees only what is
/// behind it (side effect: it also disappears from screenshots and screen sharing).
#[tauri::command]
pub fn island_glass(window: WebviewWindow, on: bool) -> Result<(), String> {
    let hwnd = window.hwnd().map_err(|e| e.to_string())?;
    unsafe { SetWindowDisplayAffinity(HWND(hwnd.0), if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE }) }.map_err(|e| e.to_string())
}

/// The screen behind the pill plus `GLASS_MARGIN` on every side, at half resolution:
/// `[width u32 LE][height u32 LE]` then RGBA pixels.
#[tauri::command(async)]
pub fn island_backdrop(window: WebviewWindow) -> Result<tauri::ipc::Response, String> {
    let rect = *ISLAND_RECT.lock().unwrap();
    if rect.width == 0.0 {
        return Err("hidden".into());
    }
    let origin = window.outer_position().map_err(|e| e.to_string())?;
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    let px = |v: f64| (v * scale).round() as i32;
    let (left, top) = (origin.x + px(rect.x - GLASS_MARGIN), origin.y + px(rect.y - GLASS_MARGIN));
    let (w, h) = (px(rect.width + 2.0 * GLASS_MARGIN), px(rect.height + 2.0 * GLASS_MARGIN));
    let (dw, dh) = ((w / 2).max(1), (h / 2).max(1));
    unsafe {
        let screen = GetDC(HWND::default());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, dw, dh);
        let old = SelectObject(mem, bmp);
        SetStretchBltMode(mem, HALFTONE);
        let copied = StretchBlt(mem, 0, 0, dw, dh, screen, left, top, w, h, SRCCOPY).as_bool();
        SelectObject(mem, old);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: dw,
                biHeight: -dh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut out = Vec::with_capacity(8 + (dw * dh * 4) as usize);
        out.extend_from_slice(&(dw as u32).to_le_bytes());
        out.extend_from_slice(&(dh as u32).to_le_bytes());
        out.resize(8 + (dw * dh * 4) as usize, 0);
        let lines = GetDIBits(mem, bmp, 0, dh as u32, Some(out[8..].as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(HWND::default(), screen);
        if !copied || lines == 0 {
            return Err("capture failed".into());
        }
        for p in out[8..].chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        Ok(tauri::ipc::Response::new(out))
    }
}

/// Mean luminance (0..1) of a screen region, in physical pixels.
fn mean_luma(screen: HDC, r: RECT) -> Option<f32> {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    unsafe {
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp);
        let copied = BitBlt(mem, 0, 0, w, h, screen, r.left, r.top, SRCCOPY).is_ok();
        SelectObject(mem, old);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(mem, bmp, 0, h as u32, Some(px.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        if !copied || lines == 0 {
            return None;
        }
        let sum: f32 = px
            .chunks_exact(4)
            .map(|p| 0.0722 * p[0] as f32 + 0.7152 * p[1] as f32 + 0.2126 * p[2] as f32)
            .sum();
        Some(sum / (w * h) as f32 / 255.0)
    }
}

/// Luminance of the screen on both sides of the pill (outside it, so the island itself is never sampled).
fn backdrop_luma(origin: PhysicalPosition<i32>, scale: f64) -> Option<f32> {
    let rect = *ISLAND_RECT.lock().unwrap();
    if rect.width == 0.0 {
        return None;
    }
    let to_px = |x: f64, y: f64| (origin.x + (x * scale) as i32, origin.y + (y * scale) as i32);
    let strip = |x: f64| {
        let (left, top) = to_px(x, rect.y);
        let (right, bottom) = to_px(x + SAMPLE_WIDTH, rect.y + rect.height.min(40.0));
        RECT { left, top, right, bottom }
    };
    let strips = [strip(rect.x - SAMPLE_GAP - SAMPLE_WIDTH), strip(rect.x + rect.width + SAMPLE_GAP)];
    unsafe {
        let screen = GetDC(HWND::default());
        let lumas: Vec<f32> = strips.iter().filter_map(|r| mean_luma(screen, *r)).collect();
        ReleaseDC(HWND::default(), screen);
        (!lumas.is_empty()).then(|| lumas.iter().sum::<f32>() / lumas.len() as f32)
    }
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
pub(crate) fn is_foreground_fullscreen() -> bool {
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

/// Setting `hideInApps`: process names (without `.exe`) that hide the island while focused.
fn hidden_by_app(sys: &mut sysinfo::System) -> bool {
    let Some(current) = crate::spotify::foreground_app(sys) else { return false };
    crate::settings::read()["hideInApps"]
        .as_array()
        .is_some_and(|apps| apps.iter().filter_map(|a| a.as_str()).any(|a| a.to_lowercase().trim_end_matches(".exe") == current))
}

pub fn start(app: &AppHandle) {
    let Some(window) = app.get_webview_window("main") else { return };
    let _ = window.set_ignore_cursor_events(true);

    std::thread::spawn(move || {
        let mut placement = place(&window);
        let mut hovering = false;
        let mut presence = SHOWN;
        let mut sys = sysinfo::System::new();

        for tick in 0u64.. {
            std::thread::sleep(Duration::from_millis(16));

            if tick % 60 == 0 {
                placement = place(&window).or(placement);
                // ponytail: re-reads settings.json every second; cache it on save if that ever shows up in a profile.
                let now = if hidden_by_app(&mut sys) {
                    HIDDEN
                } else if !is_foreground_fullscreen() {
                    SHOWN
                } else if SHOW_IN_FULLSCREEN.load(Ordering::Relaxed) {
                    SLIM
                } else {
                    HIDDEN
                };
                if now != presence {
                    presence = now;
                    PRESENCE_NOW.store(presence, Ordering::Relaxed);
                    let _ = window.emit("island://presence", PRESENCE[presence as usize]);
                }
            }
            let hidden = presence == HIDDEN;

            let Some((origin, scale)) = placement else { continue };

            if tick % 30 == 0 && !hidden && ADAPTIVE_COLOR.load(Ordering::Relaxed) {
                if let Some(luma) = backdrop_luma(origin, scale) {
                    let was = BACKDROP_DARK.load(Ordering::Relaxed);
                    let dark = if was { luma < DARK_EXIT } else { luma < DARK_ENTER };
                    if dark != was {
                        BACKDROP_DARK.store(dark, Ordering::Relaxed);
                        let _ = window.emit("island://backdrop", dark);
                    }
                }
            }
            let mut cursor = POINT::default();
            if unsafe { GetCursorPos(&mut cursor) }.is_err() {
                continue;
            }
            let x = (cursor.x - origin.x) as f64 / scale;
            let y = (cursor.y - origin.y) as f64 / scale;
            let inside = !hidden && ISLAND_RECT.lock().unwrap().contains(x, y);

            if inside != hovering {
                hovering = inside;
                let _ = window.set_ignore_cursor_events(!inside);
                let _ = window.emit("island://hover", inside);
            }
        }
    });
}
