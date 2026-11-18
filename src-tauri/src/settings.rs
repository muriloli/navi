use serde_json::Value;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter};

// The full schema lives in the frontend (src/settings.ts); Rust only reads the keys it needs.
pub(crate) fn data_dir() -> PathBuf {
    let app_data = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(app_data).join("Ilha")
}

fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}

pub(crate) fn get_str<'a>(settings: &'a Value, key: &str) -> Option<&'a str> {
    settings.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

pub fn read() -> Value {
    let path = settings_path();
    let Ok(content) = std::fs::read_to_string(&path) else {
        return Value::Object(Default::default());
    };
    serde_json::from_str(&content).unwrap_or_else(|e| {
        eprintln!("[ilha] settings.json is invalid ({e}); kept as .corrupt");
        let _ = std::fs::rename(&path, path.with_extension("json.corrupt"));
        Value::Object(Default::default())
    })
}

#[tauri::command]
pub fn load_settings() -> Value {
    read()
}

#[tauri::command]
pub fn save_settings(app: AppHandle, settings: Value) -> Result<(), String> {
    let path = settings_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })?;

    crate::shortcut::apply(&app, &settings);
    crate::wake::apply(&app, &settings);
    crate::island::apply(&settings);
    crate::display::apply(&settings);
    crate::discord::apply(&settings);
    crate::dock::apply(&app, &settings);
    let _ = app.emit("settings://changed", &settings);
    Ok(())
}
