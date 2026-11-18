//! Dock: a Navi window along the bottom of the primary monitor with the pinned apps and the open
//! windows, standing in for the Windows taskbar while it is on. Which windows count as apps
//! follows the taskbar's own rules: visible, not cloaked, not owned and not a tool window unless
//! the window asks to be on the taskbar. The space under the dock is reserved as an app bar, so
//! maximized windows stop above it as they did above the taskbar.
//!
//! Desktop apps set their AppUserModelID on the process, out of reach of other processes, so a
//! pin is matched to windows by its shortcut target instead: the same exe, or an exe in the
//! target's folder (launchers and updaters such as Squirrel's start the real exe from there).

use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use windows::core::{GUID, HSTRING, PCWSTR};
use windows::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, POINT, RECT, SIZE};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP, VK_MENU};
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreFromParsingName, GPS_DEFAULT, PROPERTYKEY};
use windows::Win32::UI::Shell::{
    IShellItem, IShellItemImageFactory, SHAppBarMessage, SHCreateItemFromParsingName, ABE_BOTTOM,
    ABM_GETSTATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABM_SETPOS, ABM_SETSTATE, ABS_ALWAYSONTOP, ABS_AUTOHIDE, APPBARDATA,
    SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, FindWindowW, GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindow, GetWindowLongW,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, GWL_EXSTYLE,
    GWL_STYLE, GW_OWNER, SW_HIDE, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL, WM_APP, WS_CHILD, WS_EX_APPWINDOW, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW,
};

const LABEL: &str = "dock";
/// Room above the magnified icons for the name label, in logical pixels.
const LABEL_ROOM: f64 = 40.0;
/// Space under each icon for the running dot, in logical pixels.
const DOT_ROOM: f64 = 10.0;
const ICON_PX: i32 = 128;

const PKEY_APP_ID: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };
const PKEY_LINK_TARGET: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25), pid: 2 };

static ENABLED: AtomicBool = AtomicBool::new(false);
/// Last foreground window that is not Navi's, since clicking the dock makes the dock foreground.
static LAST_ACTIVE: AtomicIsize = AtomicIsize::new(0);
/// Area of the window (logical px) that takes clicks; the rest lets them through.
static HIT: Mutex<(f64, f64, f64, f64)> = Mutex::new((0.0, 0.0, 0.0, 0.0));
static ICONS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
/// Window height and the strip kept free of maximized windows (0 = none), in logical pixels.
static GEOMETRY: Mutex<(f64, f64)> = Mutex::new((150.0, 74.0));

/// Sizes from the dock settings; must match the layout in Dock.tsx.
fn geometry(settings: &serde_json::Value) -> (f64, f64) {
    let num = |key: &str, default: f64| settings[key].as_f64().unwrap_or(default);
    let icon = num("dockIconSize", 48.0);
    let zoom = if settings["dockMagnify"].as_bool().unwrap_or(true) { num("dockZoom", 1.6) } else { 1.0 };
    let bar = icon + num("dockPadding", 8.0) + DOT_ROOM;
    let reserved = bar + num("dockMargin", 6.0);
    let height = reserved + icon * (zoom - 1.0) + LABEL_ROOM;
    (height, if settings["dockReserve"].as_bool().unwrap_or(true) { reserved } else { 0.0 })
}

#[derive(Serialize, Clone, PartialEq)]
pub struct AppWindow {
    hwnd: isize,
    title: String,
    exe: String,
    /// AppUserModelID of packaged apps (Store apps, Notepad, Claude); empty for desktop apps.
    app: String,
    /// Shell parsing names to take the icon from, best first.
    icon: Vec<String>,
}

#[derive(Serialize, Clone, PartialEq)]
pub struct Snapshot {
    windows: Vec<AppWindow>,
    active: isize,
}

#[derive(Serialize)]
pub struct Pinned {
    name: String,
    path: String,
    app: String,
    target: String,
    /// The target's folder, when windows of any exe in it belong to this pin.
    folder: String,
}

fn wide_text(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())])
}

fn class_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) } as usize;
    String::from_utf16_lossy(&buf[..len])
}

fn string_prop(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let value = store.GetValue(key).ok()?;
        let text = PropVariantToStringAlloc(&value).ok()?;
        let out = text.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(text.0 as _));
        out.filter(|s| !s.is_empty())
    }
}

/// Exe path and, for packaged apps, AppUserModelID of a process.
fn process_info(pid: u32) -> Option<(String, String)> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let exe = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len)
            .ok()
            .map(|_| String::from_utf16_lossy(&buf[..len as usize]));
        let mut id = [0u16; 256];
        let mut id_len = id.len() as u32;
        let app = if GetApplicationUserModelId(process, &mut id_len, windows::core::PWSTR(id.as_mut_ptr())).is_ok() {
            wide_text(&id)
        } else {
            String::new()
        };
        let _ = CloseHandle(process);
        Some((exe?, app))
    }
}

fn is_app_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
        if cloaked != 0 {
            return false;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_APPWINDOW.0 == 0 {
            let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.0.is_null());
            if style & WS_CHILD.0 != 0 || owned || ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0 {
                return false;
            }
        }
        // Edge tabs shown on Alt+Tab, not windows of their own.
        class_of(hwnd) != "Windows.Internal.Shell.TabProxyWindow"
    }
}

fn describe(hwnd: HWND, own_pid: u32) -> Option<AppWindow> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == own_pid {
        return None;
    }
    // Windows of processes we cannot open are the system's own.
    let (exe, app) = process_info(pid)?;
    let mut title = [0u16; 256];
    unsafe { GetWindowTextW(hwnd, &mut title) };
    let title = wide_text(&title);
    if title.is_empty() {
        return None;
    }
    let mut icon = Vec::new();
    if !app.is_empty() {
        icon.push(format!(r"shell:AppsFolder\{app}"));
    }
    icon.push(exe.clone());
    Some(AppWindow { hwnd: hwnd.0 as isize, title, exe, app, icon })
}

fn snapshot() -> Snapshot {
    unsafe extern "system" fn collect(hwnd: HWND, list: LPARAM) -> BOOL {
        let list = &mut *(list.0 as *mut Vec<HWND>);
        list.push(hwnd);
        true.into()
    }
    let mut handles: Vec<HWND> = Vec::new();
    unsafe {
        let _ = EnumWindows(Some(collect), LPARAM(&mut handles as *mut _ as isize));
    }
    let own_pid = unsafe { GetCurrentProcessId() };
    let windows = handles.into_iter().filter(|h| is_app_window(*h)).filter_map(|h| describe(h, own_pid)).collect();
    Snapshot { windows, active: LAST_ACTIVE.load(Ordering::Relaxed) }
}

#[tauri::command(async)]
pub fn dock_windows() -> Snapshot {
    crate::com_init();
    snapshot()
}

/// Apps pinned to the Windows taskbar, in the order they were pinned.
#[tauri::command(async)]
pub fn dock_pinned() -> Vec<Pinned> {
    crate::com_init();
    let dir = PathBuf::from(std::env::var("APPDATA").unwrap_or_default())
        .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
    // ponytail: creation order; the taskbar's own order is in the Taskband\Favorites blob, read it if order matters.
    let mut links: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")))
        .map(|p| (std::fs::metadata(&p).and_then(|m| m.created()).ok(), p))
        .collect();
    links.sort();
    let windows_dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase();
    links
        .into_iter()
        .map(|(_, path)| {
            let store = unsafe { SHGetPropertyStoreFromParsingName::<_, _, IPropertyStore>(&HSTRING::from(path.as_os_str()), None, GPS_DEFAULT) }.ok();
            let prop = |key| store.as_ref().and_then(|s| string_prop(s, key)).unwrap_or_default();
            let target = prop(&PKEY_LINK_TARGET);
            // Programs in the Windows folder share it, so there only the exe itself counts.
            let folder = PathBuf::from(&target)
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
                .filter(|f| !f.is_empty() && !f.to_lowercase().starts_with(&windows_dir))
                .unwrap_or_default();
            Pinned {
                name: path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                path: path.to_string_lossy().into_owned(),
                app: prop(&PKEY_APP_ID),
                target,
                folder,
            }
        })
        .collect()
}

/// Straight-alpha RGBA of a 32-bit bitmap (the shell hands out premultiplied BGRA).
fn bitmap_rgba(bitmap: HBITMAP) -> Option<(u32, u32, Vec<u8>)> {
    unsafe {
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, ..Default::default() },
            ..Default::default()
        };
        let dc = GetDC(HWND::default());
        GetDIBits(dc, bitmap, 0, 0, None, &mut info, DIB_RGB_COLORS);
        let (w, h) = (info.bmiHeader.biWidth, info.bmiHeader.biHeight.abs());
        info.bmiHeader.biHeight = -h;
        info.bmiHeader.biBitCount = 32;
        info.bmiHeader.biCompression = 0;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(dc, bitmap, 0, h as u32, Some(pixels.as_mut_ptr() as _), &mut info, DIB_RGB_COLORS);
        ReleaseDC(HWND::default(), dc);
        if lines == 0 {
            return None;
        }
        for px in pixels.chunks_exact_mut(4) {
            let a = px[3] as u32;
            let (b, g, r) = (px[0] as u32, px[1] as u32, px[2] as u32);
            let straight = |c: u32| if a == 0 { 0 } else { (c * 255 / a).min(255) as u8 };
            px[0] = straight(r);
            px[1] = straight(g);
            px[2] = straight(b);
        }
        Some((w as u32, h as u32, pixels))
    }
}

fn icon_png(source: &str) -> Option<String> {
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(&HSTRING::from(source), None) }.ok()?;
    let factory: IShellItemImageFactory = windows::core::Interface::cast(&item).ok()?;
    let bitmap = unsafe { factory.GetImage(SIZE { cx: ICON_PX, cy: ICON_PX }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK) }.ok()?;
    let rgba = bitmap_rgba(bitmap);
    unsafe {
        let _ = DeleteObject(bitmap);
    }
    let (w, h, pixels) = rgba?;
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header().ok()?.write_image_data(&pixels).ok()?;
    use base64::Engine;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out)))
}

/// Icon of the first source the shell can draw, as a data URL; cached by the first source.
#[tauri::command(async)]
pub fn dock_icon(sources: Vec<String>) -> Option<String> {
    let key = sources.first()?.to_lowercase();
    if let Some(hit) = ICONS.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        return Some(hit.clone());
    }
    crate::com_init();
    let png = sources.iter().find_map(|s| icon_png(s))?;
    ICONS.lock().unwrap().get_or_insert_with(HashMap::new).insert(key, png.clone());
    Some(png)
}

/// Brings the window forward, or minimizes it when it already is the active one.
#[tauri::command]
pub fn dock_focus(hwnd: isize) {
    let target = HWND(hwnd as _);
    unsafe {
        if LAST_ACTIVE.load(Ordering::Relaxed) == hwnd && !IsIconic(target).as_bool() {
            let _ = ShowWindow(target, SW_MINIMIZE);
            LAST_ACTIVE.store(0, Ordering::Relaxed);
            return;
        }
        if IsIconic(target).as_bool() {
            let _ = ShowWindow(target, SW_RESTORE);
        }
        if !SetForegroundWindow(target).as_bool() {
            // Windows only lets the process that got the last input take the foreground; an Alt
            // tap counts as input.
            keybd_event(VK_MENU.0 as u8, 0, Default::default(), 0);
            keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
            let _ = SetForegroundWindow(target);
        }
    }
    LAST_ACTIVE.store(hwnd, Ordering::Relaxed);
}

#[tauri::command]
pub fn dock_launch(path: String) -> Result<(), String> {
    crate::pc::shell_open(&path).map(|_| ())
}

#[tauri::command]
pub fn dock_rect(x: f64, y: f64, w: f64, h: f64) {
    *HIT.lock().unwrap() = (x, y, w, h);
}

fn taskbars() -> Vec<HWND> {
    let mut found = Vec::new();
    unsafe {
        if let Ok(primary) = FindWindowW(&HSTRING::from("Shell_TrayWnd"), PCWSTR::null()) {
            found.push(primary);
        }
        let mut after = HWND::default();
        while let Ok(next) = FindWindowExW(HWND::default(), after, &HSTRING::from("Shell_SecondaryTrayWnd"), PCWSTR::null()) {
            if next.0.is_null() {
                break;
            }
            found.push(next);
            after = next;
        }
    }
    found
}

fn appbar(hwnd: HWND) -> APPBARDATA {
    APPBARDATA { cbSize: std::mem::size_of::<APPBARDATA>() as u32, hWnd: hwnd, ..Default::default() }
}

/// Holds whether the taskbar was already auto-hiding before the dock, to put it back as it was,
/// also after a crash.
fn journal() -> PathBuf {
    crate::settings::data_dir().join("dock-taskbar.json")
}

/// Explorer shows the taskbar again on its own (restart, display change), so this runs often.
fn hide_taskbar() {
    let bars = taskbars();
    let Some(primary) = bars.first() else { return };
    let mut data = appbar(*primary);
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) } as u32;
    if !journal().exists() {
        let _ = std::fs::write(journal(), if state & ABS_AUTOHIDE != 0 { "true" } else { "false" });
    }
    // Setting the state makes explorer show the taskbar for a moment, so only when it changes.
    if state & ABS_AUTOHIDE == 0 {
        data.lParam = LPARAM(ABS_AUTOHIDE as isize);
        unsafe { SHAppBarMessage(ABM_SETSTATE, &mut data) };
    }
    for bar in bars {
        unsafe {
            if IsWindowVisible(bar).as_bool() {
                let _ = ShowWindow(bar, SW_HIDE);
            }
        }
    }
}

pub fn restore_taskbar() {
    let Ok(was_autohide) = std::fs::read_to_string(journal()) else { return };
    let bars = taskbars();
    if let Some(primary) = bars.first() {
        let mut data = appbar(*primary);
        data.lParam = LPARAM(if was_autohide.trim() == "true" { ABS_AUTOHIDE } else { ABS_ALWAYSONTOP } as isize);
        unsafe { SHAppBarMessage(ABM_SETSTATE, &mut data) };
    }
    for bar in bars {
        unsafe {
            let _ = ShowWindow(bar, SW_SHOWNORMAL);
        }
    }
    let _ = std::fs::remove_file(journal());
}

/// Reserves (or frees) the strip under the dock so maximized windows stop above it.
fn reserve(window: &WebviewWindow, on: bool) {
    let Ok(hwnd) = window.hwnd() else { return };
    let hwnd = HWND(hwnd.0 as _);
    let mut data = appbar(hwnd);
    let reserved = GEOMETRY.lock().unwrap().1;
    unsafe {
        if !on || reserved == 0.0 {
            SHAppBarMessage(ABM_REMOVE, &mut data);
            return;
        }
        let Some(monitor) = window.primary_monitor().ok().flatten() else { return };
        let (pos, size) = (monitor.position(), monitor.size());
        data.uCallbackMessage = WM_APP + 0x0D0C;
        SHAppBarMessage(ABM_NEW, &mut data);
        data.uEdge = ABE_BOTTOM;
        data.rc = RECT {
            left: pos.x,
            right: pos.x + size.width as i32,
            top: pos.y + size.height as i32 - (reserved * monitor.scale_factor()) as i32,
            bottom: pos.y + size.height as i32,
        };
        SHAppBarMessage(ABM_QUERYPOS, &mut data);
        SHAppBarMessage(ABM_SETPOS, &mut data);
    }
}

/// Windows pushes windows out of the reserved strip, the dock's own included, so this also runs
/// on every tick to put it back on the bottom edge.
fn place(window: &WebviewWindow) {
    let Some(monitor) = window.primary_monitor().ok().flatten() else { return };
    let (pos, size) = (monitor.position(), monitor.size());
    let height = (GEOMETRY.lock().unwrap().0 * monitor.scale_factor()) as u32;
    let origin = PhysicalPosition::new(pos.x, pos.y + (size.height - height) as i32);
    if window.outer_size().ok() != Some(PhysicalSize::new(size.width, height)) {
        let _ = window.set_size(PhysicalSize::new(size.width, height));
    }
    if window.outer_position().ok() != Some(origin) {
        let _ = window.set_position(origin);
    }
}

/// Turns the dock on or off from the `dock` setting. Builds the window off the calling thread:
/// building one inside a sync command can deadlock on Windows.
pub fn apply(app: &AppHandle, settings: &serde_json::Value) {
    let on = settings["dock"].as_bool().unwrap_or(false);
    let geometry = geometry(settings);
    let resized = std::mem::replace(&mut *GEOMETRY.lock().unwrap(), geometry) != geometry;
    if ENABLED.swap(on, Ordering::Relaxed) == on && !(on && resized) && (on || !journal().exists()) {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        if !on {
            if let Some(window) = app.get_webview_window(LABEL) {
                reserve(&window, false);
                let _ = window.destroy();
            }
            restore_taskbar();
            return;
        }
        let window = match app.get_webview_window(LABEL) {
            Some(window) => window,
            None => match WebviewWindowBuilder::new(&app, LABEL, WebviewUrl::App("index.html#dock".into()))
                .title("Navi Dock")
                .transparent(true)
                .decorations(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .shadow(false)
                .focused(false)
                .visible(false)
                .build()
            {
                Ok(window) => window,
                Err(e) => {
                    eprintln!("[ilha] dock: {e}");
                    return;
                }
            },
        };
        let _ = window.set_ignore_cursor_events(true);
        hide_taskbar();
        reserve(&window, true);
        place(&window);
        let _ = window.show();
    });
}

pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        crate::com_init();
        let mut last = Snapshot { windows: Vec::new(), active: 0 };
        let mut hovering = false;
        let mut hidden = false;
        for tick in 0u64.. {
            std::thread::sleep(Duration::from_millis(16));
            let Some(window) = app.get_webview_window(LABEL).filter(|_| ENABLED.load(Ordering::Relaxed)) else { continue };

            if tick % 15 == 0 {
                let foreground = unsafe { GetForegroundWindow() };
                let mut pid = 0u32;
                unsafe { GetWindowThreadProcessId(foreground, Some(&mut pid)) };
                if pid != unsafe { GetCurrentProcessId() } && !foreground.0.is_null() {
                    LAST_ACTIVE.store(foreground.0 as isize, Ordering::Relaxed);
                }
                let now = snapshot();
                if now != last {
                    let _ = window.emit("dock://windows", &now);
                    last = now;
                }
                let fullscreen = crate::island::is_foreground_fullscreen();
                if fullscreen != hidden {
                    hidden = fullscreen;
                    let _ = if hidden { window.hide() } else { window.show() };
                }
                if !hidden {
                    hide_taskbar();
                    place(&window);
                }
            }

            let (Ok(origin), Ok(scale)) = (window.outer_position(), window.scale_factor()) else { continue };
            let mut cursor = POINT::default();
            if unsafe { GetCursorPos(&mut cursor) }.is_err() {
                continue;
            }
            let x = (cursor.x - origin.x) as f64 / scale;
            let y = (cursor.y - origin.y) as f64 / scale;
            let (hx, hy, hw, hh) = *HIT.lock().unwrap();
            let inside = !hidden && x >= hx && x <= hx + hw && y >= hy && y <= hy + hh;
            if inside != hovering {
                hovering = inside;
                let _ = window.set_ignore_cursor_events(!inside);
                let _ = window.emit("dock://hover", inside);
            }
        }
    });
}


#[cfg(test)]
mod tests {
    use super::*;

    /// Reads this PC's windows and pins: `cargo test --lib dock -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live() {
        crate::com_init();
        for w in snapshot().windows {
            eprintln!("{} | {} | {}", w.title, w.exe, w.app);
        }
        for p in dock_pinned() {
            eprintln!("pin {} | app {} | target {} | folder {}", p.name, p.app, p.target, p.folder);
        }
    }

    #[test]
    fn draws_an_exe_icon() {
        crate::com_init();
        let png = icon_png(r"C:\Windows\explorer.exe").expect("icon");
        assert!(png.starts_with("data:image/png;base64,") && png.len() > 1000);
    }
}
