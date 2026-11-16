//! Mirrors new Windows toast notifications to the island as `notification://added`.
//! Requires notification access (Settings > Privacy > Notifications); Windows usually
//! only grants it to packaged apps, so unpackaged dev builds may never receive any.

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use windows::core::HSTRING;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{UserNotification, UserNotificationChangedEventArgs, UserNotificationChangedKind};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY, SW_SHOWNORMAL};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Notification {
    id: u32,
    app: String,
    title: String,
    body: String,
    aumid: Option<String>,
}

fn extract(notif: &UserNotification) -> Option<Notification> {
    let info = notif.AppInfo().ok();
    let app = info
        .as_ref()
        .and_then(|i| i.DisplayInfo().ok())
        .and_then(|d| d.DisplayName().ok())
        .map(|h| h.to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Windows".into());
    let aumid = info.and_then(|i| i.AppUserModelId().ok()).map(|h| h.to_string()).filter(|s| !s.is_empty());

    let binding = notif.Notification().ok()?.Visual().ok()?.Bindings().ok()?.GetAt(0).ok()?;
    let mut texts = binding.GetTextElements().ok()?.into_iter().filter_map(|t| t.Text().ok()).map(|h| h.to_string());
    let title = texts.next().unwrap_or_default();
    let body = texts.collect::<Vec<_>>().join("\n");
    if title.is_empty() && body.is_empty() {
        return None;
    }
    Some(Notification { id: notif.Id().unwrap_or(0), app, title, body, aumid })
}

fn subscribe(app: &AppHandle) -> windows::core::Result<()> {
    let listener = UserNotificationListener::Current()?;
    let status = listener.RequestAccessAsync()?.get()?;
    if status != UserNotificationListenerAccessStatus::Allowed {
        eprintln!("[ilha] notification access not granted ({status:?})");
        return Ok(());
    }
    let app = app.clone();
    listener.NotificationChanged(&TypedEventHandler::new(
        move |sender: &Option<UserNotificationListener>, args: &Option<UserNotificationChangedEventArgs>| {
            let (Some(listener), Some(args)) = (sender, args) else { return Ok(()) };
            if args.ChangeKind()? != UserNotificationChangedKind::Added {
                return Ok(());
            }
            let id = args.UserNotificationId()?;
            if let Some(n) = listener.GetNotification(id).ok().as_ref().and_then(extract) {
                let _ = app.emit("notification://added", n);
            }
            Ok(())
        },
    ))?;
    Ok(())
}

pub fn start(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        crate::com_init();
        if let Err(e) = subscribe(&app) {
            eprintln!("[ilha] notifications unavailable: {e}");
        }
    });
}

/// Brings the notifying app to the foreground, like clicking it in the Action Center.
#[tauri::command(async)]
pub fn activate_app(aumid: String) -> Result<(), String> {
    if aumid.is_empty() {
        return Err("Empty AUMID".into());
    }
    let target = HSTRING::from(format!("shell:AppsFolder\\{aumid}"));
    let open = HSTRING::from("open");
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        if ShellExecuteW(None, &open, &target, None, None, SW_SHOWNORMAL).0 as isize > 32 {
            return Ok(());
        }
        // Some desktop apps (e.g. WhatsApp) only activate through explorer.exe.
        let result = ShellExecuteW(None, &open, &HSTRING::from("explorer.exe"), &target, None, SW_SHOWNORMAL);
        if result.0 as isize <= 32 {
            return Err(format!("ShellExecute failed ({})", result.0 as isize));
        }
    }
    Ok(())
}
