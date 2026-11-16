use serde::Serialize;
use std::sync::{LazyLock, Mutex};
use tauri::AppHandle;
use tauri_plugin_autostart::ManagerExt;
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitor, GetMonitorBrightness, GetNumberOfPhysicalMonitorsFromHMONITOR,
    GetPhysicalMonitorsFromHMONITOR, SetMonitorBrightness, PHYSICAL_MONITOR,
};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

// Kept alive across calls so CPU usage is a delta between refreshes.
static SYSTEM: LazyLock<Mutex<sysinfo::System>> = LazyLock::new(|| Mutex::new(sysinfo::System::new()));

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemStats {
    cpu_percent: f32,
    mem_used_mb: u64,
    mem_total_mb: u64,
}

#[tauri::command(async)]
pub fn get_system_stats() -> SystemStats {
    let mut sys = SYSTEM.lock().unwrap_or_else(|p| p.into_inner());
    sys.refresh_cpu_usage();
    sys.refresh_memory();
    SystemStats {
        cpu_percent: sys.global_cpu_usage(),
        mem_used_mb: sys.used_memory() / 1024 / 1024,
        mem_total_mb: sys.total_memory() / 1024 / 1024,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatteryInfo {
    has_battery: bool,
    percent: u32,
    is_charging: bool,
}

#[tauri::command]
pub fn get_battery() -> Result<BatteryInfo, String> {
    let mut sps = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut sps) }.map_err(|e| e.to_string())?;
    Ok(BatteryInfo {
        // BatteryFlag 128 = no system battery.
        has_battery: sps.BatteryFlag & 128 == 0,
        percent: if sps.BatteryLifePercent == 255 { 0 } else { sps.BatteryLifePercent as u32 },
        // BATTERY_FLAG_CHARGING, not ACLineStatus: plugged-in laptops with charge caps aren't charging.
        is_charging: sps.BatteryFlag & 0x08 != 0,
    })
}

/// Runs `f` with the primary display's first physical monitor (DDC/CI), then releases every handle.
fn with_ddc_monitor<T>(f: impl FnOnce(&PHYSICAL_MONITOR) -> Result<T, String>) -> Result<T, String> {
    unsafe {
        let hmonitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut count = 0u32;
        GetNumberOfPhysicalMonitorsFromHMONITOR(hmonitor, &mut count).map_err(|e| e.to_string())?;
        if count == 0 {
            return Err("No physical monitors".into());
        }
        let mut monitors = vec![PHYSICAL_MONITOR::default(); count as usize];
        GetPhysicalMonitorsFromHMONITOR(hmonitor, &mut monitors).map_err(|e| e.to_string())?;
        let result = f(&monitors[0]);
        for m in &monitors {
            let _ = DestroyPhysicalMonitor(m.hPhysicalMonitor);
        }
        result
    }
}

fn ddc_range(m: &PHYSICAL_MONITOR) -> Result<(u32, u32, u32), String> {
    let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
    if unsafe { GetMonitorBrightness(m.hPhysicalMonitor, &mut min, &mut cur, &mut max) } == 0 || max <= min {
        return Err("DDC/CI brightness not supported".into());
    }
    Ok((min, cur, max))
}

/// Brightness 0-100, or None when neither WMI (laptop panel) nor DDC/CI (external monitor) works.
#[tauri::command(async)]
pub fn get_brightness() -> Option<u32> {
    crate::com_init();
    for device in brightness::blocking::brightness_devices().flatten() {
        if let Ok(level) = brightness::blocking::Brightness::get(&device) {
            return Some(level.min(100));
        }
    }
    with_ddc_monitor(|m| ddc_range(m).map(|(min, cur, max)| (cur.saturating_sub(min)) * 100 / (max - min))).ok()
}

#[tauri::command(async)]
pub fn set_brightness(level: u32) -> Result<(), String> {
    crate::com_init();
    let level = level.min(100);
    for device in brightness::blocking::brightness_devices().flatten() {
        if brightness::blocking::Brightness::set(&device, level).is_ok() {
            return Ok(());
        }
    }
    with_ddc_monitor(|m| {
        let (min, _, max) = ddc_range(m)?;
        if unsafe { SetMonitorBrightness(m.hPhysicalMonitor, min + level * (max - min) / 100) } == 0 {
            return Err("Failed to set brightness".into());
        }
        Ok(())
    })
}

#[tauri::command]
pub fn get_autostart(app: AppHandle) -> Result<bool, String> {
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command]
pub fn set_autostart(app: AppHandle, enabled: bool) -> Result<(), String> {
    let autolaunch = app.autolaunch();
    if enabled { autolaunch.enable() } else { autolaunch.disable() }.map_err(|e| e.to_string())
}
