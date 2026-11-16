//! Windows "Do not disturb" for focus sessions. There is no public API for it (the public
//! FocusSessionManager is a Limited Access Feature), so this uses the shell's internal
//! QuietHoursSettings COM object, the same one the Settings app and Win+N panel call.

use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::{interface, IUnknown, IUnknown_Vtbl, GUID, HRESULT, HSTRING, PCWSTR, PWSTR};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

const CLSID_QUIET_HOURS_SETTINGS: GUID = GUID::from_u128(0xf53321fa_34f8_4b7f_b9a3_361877cb94cf);
const DND_ON: &str = "Microsoft.QuietHoursProfile.PriorityOnly";
const DND_OFF: &str = "Microsoft.QuietHoursProfile.Unrestricted";

#[interface("6bff4732-81ec-4ffb-ae67-b6c1bc29631f")]
unsafe trait IQuietHoursSettings: IUnknown {
    fn get_user_selected_profile(&self, profile: *mut PWSTR) -> HRESULT;
    fn put_user_selected_profile(&self, profile: PCWSTR) -> HRESULT;
}

/// Set when the focus timer turned DND on, so ending the timer only undoes its own change.
static TURNED_ON: AtomicBool = AtomicBool::new(false);

fn settings() -> Result<IQuietHoursSettings, String> {
    crate::com_init();
    unsafe { CoCreateInstance(&CLSID_QUIET_HOURS_SETTINGS, None, CLSCTX_ALL) }.map_err(|e| e.to_string())
}

fn profile() -> Result<String, String> {
    let settings = settings()?;
    let mut raw = PWSTR::null();
    unsafe {
        settings.get_user_selected_profile(&mut raw).ok().map_err(|e| e.to_string())?;
        let value = raw.to_string().map_err(|e| e.to_string());
        CoTaskMemFree(Some(raw.0 as _));
        value
    }
}

fn set_profile(id: &str) -> Result<(), String> {
    let id = HSTRING::from(id);
    unsafe { settings()?.put_user_selected_profile(PCWSTR(id.as_ptr())) }.ok().map_err(|e| e.to_string())
}

#[tauri::command(async)]
pub fn focus_dnd_begin() -> Result<(), String> {
    if profile()? == DND_OFF {
        set_profile(DND_ON)?;
        TURNED_ON.store(true, Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command(async)]
pub fn focus_dnd_end() -> Result<(), String> {
    if TURNED_ON.swap(false, Ordering::Relaxed) {
        set_profile(DND_OFF)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_current_profile() {
        assert!(super::profile().unwrap().starts_with("Microsoft.QuietHoursProfile."));
    }
}
