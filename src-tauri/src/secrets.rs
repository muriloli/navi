//! API keys and tokens live in the Windows Credential Manager, never on disk or in the webview.
//! The frontend can store, check and delete a secret, but there is no command to read one back.

use keyring::Entry;

const SERVICE: &str = "Ilha";

pub const ANTHROPIC_KEY: &str = "anthropic_api_key";

fn entry(name: &str) -> Result<Entry, String> {
    Entry::new(SERVICE, name).map_err(|e| e.to_string())
}

pub fn get(name: &str) -> Option<String> {
    entry(name).ok()?.get_password().ok()
}

#[tauri::command]
pub fn set_secret(name: String, value: String) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("valor vazio".into());
    }
    entry(&name)?.set_password(value).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn has_secret(name: String) -> bool {
    get(&name).is_some()
}

#[tauri::command]
pub fn delete_secret(name: String) -> Result<(), String> {
    match entry(&name)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
