//! Read-only WhatsApp through `whatsapp/reader.js` (whatsapp-web.js driving the installed
//! Chrome/Edge headless). It runs only when asked, so nothing stays open in the background;
//! the linked-device session lives in `%APPDATA%\Ilha\whatsapp`.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use tauri::ipc::Channel;

use crate::ai::tools::{opt, Level, Tool};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_BODY: usize = 400;
const MAX_OUTPUT: usize = 40_000;
const BROWSERS: &[&str] = &[
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
    r"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
];

// ponytail: reads the bridge from the source tree, so it only works in dev; bundle `whatsapp/` as a Tauri resource for the installer.
fn bridge() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(r"..\whatsapp")
}

fn command(args: &[&str]) -> Result<Command, String> {
    let dir = bridge();
    if !dir.join("node_modules").exists() {
        return Err(format!("Falta instalar o leitor do WhatsApp: rode `npm install` em {}", dir.display()));
    }
    let browser = BROWSERS.iter().find(|b| std::path::Path::new(b).exists()).ok_or("Não achei o Chrome nem o Edge instalados")?;
    let mut cmd = Command::new("node");
    cmd.arg("reader.js")
        .args(args)
        .current_dir(&dir)
        .env("NAVI_WA_DATA", crate::settings::data_dir().join("whatsapp"))
        .env("NAVI_BROWSER", browser)
        .env("PUPPETEER_SKIP_DOWNLOAD", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    Ok(cmd)
}

/// Links the WhatsApp account by pairing code: `on_code` gets the code to type on the phone
/// (Aparelhos conectados → Conectar com número de telefone). Resolves once linked.
#[tauri::command(async)]
pub fn whatsapp_pair(phone: String, on_code: Channel<String>) -> Result<(), String> {
    let mut child = command(&["pair", &phone])?.spawn().map_err(|e| format!("Node não encontrado: {e}"))?;
    let stdout = child.stdout.take().ok_or("sem saída do leitor")?;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if let Some(code) = line.strip_prefix("CODE ") {
            let _ = on_code.send(code.trim().to_owned());
        } else if line.trim() == "READY" {
            let _ = child.wait();
            return Ok(());
        }
    }
    let _ = child.wait();
    Err("O WhatsApp não foi conectado (código expirou ou não foi digitado a tempo)".into())
}

fn one_line(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= MAX_BODY { flat } else { flat.chars().take(MAX_BODY).collect::<String>() + "…" }
}

fn format_day(chats: &Value, filter: Option<&str>) -> String {
    let filter = filter.map(str::to_lowercase);
    let mut out = String::new();
    for chat in chats.as_array().into_iter().flatten() {
        let name = chat["chat"].as_str().unwrap_or("?");
        if filter.as_ref().is_some_and(|f| !name.to_lowercase().contains(f.as_str())) {
            continue;
        }
        out += &format!("\n=== {name}{} ===\n", if chat["group"].as_bool() == Some(true) { " (grupo)" } else { "" });
        for m in chat["messages"].as_array().into_iter().flatten() {
            out += &format!("[{}] {}: {}\n", m["time"].as_str().unwrap_or(""), m["from"].as_str().unwrap_or(""), one_line(m["body"].as_str().unwrap_or("")));
        }
        if out.len() > MAX_OUTPUT {
            out.truncate(out.floor_char_boundary(MAX_OUTPUT));
            out += "\n[…cortado; filtre por conversa com chat]\n";
            break;
        }
    }
    out
}

fn day(input: &Value) -> Result<String, String> {
    let date = opt(input, "date").map(str::to_owned).unwrap_or_else(crate::worklog::today);
    let output = command(&["day", &date])?.output().map_err(|e| format!("Node não encontrado: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stdout.contains("NEEDS_PAIRING") {
        return Err("O WhatsApp não está conectado; conecte em Configurações → WhatsApp".into());
    }
    let json = stdout.lines().rev().find(|l| l.starts_with('[')).ok_or("O leitor do WhatsApp não respondeu (tempo esgotado ou WhatsApp Web mudou)")?;
    let chats: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let text = format_day(&chats, opt(input, "chat"));
    Ok(if text.is_empty() { format!("Nenhuma mensagem no WhatsApp em {date}.") } else { format!("WhatsApp em {date} (EU = o usuário):{text}") })
}

pub const TOOLS: &[Tool] = &[Tool {
    name: "whatsapp_day",
    description: "Lê as mensagens do WhatsApp do usuário de um dia, agrupadas por conversa (somente leitura; leva ~30–60 s). Use para resumir conversas e, nos apontamentos, achar trabalho combinado ou feito que não aparece nas sessões nem nos commits.",
    schema: || json!({
        "type": "object",
        "properties": {
            "date": { "type": "string", "description": "AAAA-MM-DD; padrão hoje" },
            "chat": { "type": "string", "description": "Parte do nome da conversa, para ler só ela" },
        },
        "additionalProperties": false,
    }),
    level: |_| Level::Safe,
    describe: |i| format!("Lendo o WhatsApp de {}", i["date"].as_str().unwrap_or("hoje")),
    run: day,
}];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_and_filters_chats() {
        let chats = json!([
            {"chat": "Botuverá TI", "group": true, "messages": [{"time": "09:10", "from": "Ana", "body": "o robô\nparou"}]},
            {"chat": "Mãe", "group": false, "messages": [{"time": "12:00", "from": "EU", "body": "oi"}]},
        ]);
        assert_eq!(format_day(&chats, Some("botuv")), "\n=== Botuverá TI (grupo) ===\n[09:10] Ana: o robô parou\n");
        assert!(format_day(&chats, None).contains("[12:00] EU: oi"));
    }
}
