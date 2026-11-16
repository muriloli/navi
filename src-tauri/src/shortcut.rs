use serde_json::Value;
use std::sync::Mutex;
use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Emitter, Manager, Wry};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

const DEFAULT_SHORTCUT: &str = "Alt+Shift+Space";
const DEFAULT_CHAT_SHORTCUT: &str = "Alt+Shift+KeyC";

static CHAT: Mutex<Option<Shortcut>> = Mutex::new(None);
/// Combos another program already holds, shown as a warning in the settings window.
static CONFLICTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[tauri::command]
pub fn shortcut_conflicts() -> Vec<String> {
    CONFLICTS.lock().unwrap().clone()
}

pub fn plugin() -> TauriPlugin<Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, shortcut, event| {
            if event.state != ShortcutState::Pressed {
                return;
            }
            if CHAT.lock().unwrap().as_ref() == Some(shortcut) {
                // The island needs keyboard focus for the chat input.
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.set_focus();
                }
                let _ = app.emit("island://chat", ());
            } else {
                let _ = app.emit("island://toggle", ());
            }
        })
        .build()
}

fn combo<'a>(settings: &'a Value, key: &str, default: &'a str) -> &'a str {
    crate::settings::get_str(settings, key).unwrap_or(default)
}

pub fn apply(app: &AppHandle, settings: &Value) {
    let shortcuts = app.global_shortcut();
    let _ = shortcuts.unregister_all();
    let mut conflicts = Vec::new();
    for combo in [combo(settings, "shortcut", DEFAULT_SHORTCUT), combo(settings, "chatShortcut", DEFAULT_CHAT_SHORTCUT)] {
        if let Err(e) = shortcuts.register(combo) {
            eprintln!("[ilha] failed to register shortcut {combo}: {e}");
            conflicts.push(combo.to_owned());
        }
    }
    *CONFLICTS.lock().unwrap() = conflicts;
    *CHAT.lock().unwrap() = combo(settings, "chatShortcut", DEFAULT_CHAT_SHORTCUT).parse().ok();
}
