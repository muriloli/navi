//! Tool registry. Every tool declares a permission level per call: safe calls run directly,
//! sensitive ones wait for the user to confirm on the island. Every call is appended to
//! `%APPDATA%\Ilha\actions.log` (JSON Lines), whatever the outcome.

use super::provider::{ToolCall, ToolOutput, ToolSpec};
use super::AiEvent;
use crate::obsidian;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::ipc::Channel;
use tokio::sync::oneshot;

const CONFIRM_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, PartialEq)]
pub enum Level {
    Safe,
    Sensitive,
}

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub schema: fn() -> Value,
    pub level: fn(&Value) -> Level,
    /// Short human description, shown on the island and in confirmations.
    pub describe: fn(&Value) -> String,
    pub run: fn(&Value) -> Result<String, String>,
}

pub fn arg<'a>(input: &'a Value, key: &str) -> Result<&'a str, String> {
    input[key].as_str().ok_or_else(|| format!("Parâmetro obrigatório ausente ou inválido: {key}"))
}

pub fn opt<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input[key].as_str().filter(|s| !s.trim().is_empty())
}

fn write_mode(input: &Value) -> Result<&str, String> {
    match opt(input, "mode").unwrap_or("append") {
        mode @ ("append" | "overwrite") => Ok(mode),
        other => Err(format!("mode inválido: {other} (use append ou overwrite)")),
    }
}

const MEMORY: &[Tool] = &[
    Tool {
        name: "memory_search",
        description: "Busca texto ou #tag nas notas do cofre do Obsidian do usuário (nome do arquivo e conteúdo, sem diferenciar maiúsculas). Retorna caminhos e linhas encontradas. Use antes de responder sobre o usuário, seus projetos ou algo que ele já tenha contado.",
        schema: || json!({
            "type": "object",
            "properties": { "query": { "type": "string", "description": "Texto ou #tag a procurar" } },
            "required": ["query"],
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |i| format!("Buscando \"{}\" na memória", i["query"].as_str().unwrap_or_default()),
        run: |i| obsidian::search(arg(i, "query")?),
    },
    Tool {
        name: "memory_read",
        description: "Lê uma nota do cofre pelo caminho relativo ao cofre (ex.: IA/Memória/Perfil.md). Retorna o conteúdo, os [[links]] que ela faz e as notas que apontam para ela (backlinks).",
        schema: || json!({
            "type": "object",
            "properties": { "path": { "type": "string", "description": "Caminho relativo ao cofre; .md é opcional" } },
            "required": ["path"],
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |i| format!("Lendo {}", i["path"].as_str().unwrap_or_default()),
        run: |i| obsidian::read(arg(i, "path")?),
    },
    Tool {
        name: "memory_list",
        description: "Lista as notas de uma pasta do cofre (padrão: IA/Memória).",
        schema: || json!({
            "type": "object",
            "properties": { "folder": { "type": "string", "description": "Pasta relativa ao cofre" } },
            "additionalProperties": false,
        }),
        level: |_| Level::Safe,
        describe: |i| format!("Listando {}", opt(i, "folder").unwrap_or(obsidian::MEMORY_DIR)),
        run: |i| obsidian::list(opt(i, "folder")),
    },
    Tool {
        name: "memory_write",
        description: "Grava na memória, dentro de IA/Memória/. path é relativo a essa pasta (ex.: Perfil, Projetos/Navi, Diário/2026-11-15). mode append (padrão) acrescenta ao fim da nota ou cria a nota; mode overwrite substitui a nota inteira e pede confirmação ao usuário se ela já existir. Use [[links]] para ligar notas.",
        schema: || json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Caminho relativo a IA/Memória/" },
                "content": { "type": "string", "description": "Markdown a gravar" },
                "mode": { "type": "string", "enum": ["append", "overwrite"] },
            },
            "required": ["path", "content"],
            "additionalProperties": false,
        }),
        level: |i| {
            let path = i["path"].as_str().unwrap_or_default();
            let mode = i["mode"].as_str().unwrap_or("append");
            if obsidian::would_overwrite(path, mode) { Level::Sensitive } else { Level::Safe }
        },
        describe: |i| {
            let path = i["path"].as_str().unwrap_or_default();
            match i["mode"].as_str() {
                Some("overwrite") => format!("Substituir a nota {path}"),
                _ => format!("Anotando em {path}"),
            }
        },
        run: |i| obsidian::write(arg(i, "path")?, arg(i, "content")?, write_mode(i)?),
    },
];

/// Tools grouped by the module that contributes them; the ids match `settings.modules`,
/// so turning a module off in Configurações also hides its tools from the model.
const MODULES: &[(&str, &[Tool])] = &[("memory", MEMORY), ("pc", crate::pc::TOOLS), ("media", crate::media::TOOLS), ("claudeCode", crate::claude_code::TOOLS), ("calendar", crate::google::TOOLS), ("gmail", crate::gmail::TOOLS), ("worklog", crate::worklog::TOOLS), ("rgb", crate::rgb::TOOLS), ("spotify", crate::spotify::TOOLS), ("whatsapp", crate::whatsapp::TOOLS), ("tasks", crate::tasks::TOOLS), ("displayControl", crate::display::TOOLS), ("discordControl", crate::discord::TOOLS)];

/// Tools whose output goes to the user as is and ends the turn, saving the model a call to repeat it.
pub const VERBATIM: &[&str] = &["claude_ask"];

pub fn enabled(module: &str) -> bool {
    crate::settings::read()["modules"][module].as_bool() != Some(false)
}

fn registry() -> impl Iterator<Item = &'static Tool> {
    MODULES.iter().filter(|(id, _)| enabled(id)).flat_map(|(_, tools)| tools.iter())
}

pub fn specs() -> Vec<ToolSpec> {
    let mut specs: Vec<ToolSpec> = registry()
        .map(|t| ToolSpec { name: t.name.into(), description: t.description.into(), input_schema: (t.schema)() })
        .collect();
    if enabled("mcp") {
        specs.extend(crate::mcp::specs());
    }
    specs
}

static PENDING: Mutex<Option<HashMap<u64, oneshot::Sender<bool>>>> = Mutex::new(None);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

pub fn answer(id: u64, allow: bool) {
    if let Some(tx) = PENDING.lock().unwrap().get_or_insert_with(HashMap::new).remove(&id) {
        let _ = tx.send(allow);
    }
}

pub fn clear_pending() {
    PENDING.lock().unwrap().take();
}

async fn confirm(events: &Channel<AiEvent>, title: String, detail: String) -> bool {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = oneshot::channel();
    PENDING.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, tx);
    let _ = events.send(AiEvent::Confirm { id, title, detail });
    let allowed = matches!(tokio::time::timeout(CONFIRM_TIMEOUT, rx).await, Ok(Ok(true)));
    PENDING.lock().unwrap().get_or_insert_with(HashMap::new).remove(&id);
    let _ = events.send(AiEvent::ConfirmResolved { id });
    allowed
}

/// Shortens long strings so the log stays readable (note bodies can be large).
fn for_log(value: &Value) -> Value {
    match value {
        Value::String(s) if s.chars().count() > 300 => Value::String(s.chars().take(300).collect::<String>() + "…"),
        Value::Object(map) => Value::Object(map.iter().map(|(k, v)| (k.clone(), for_log(v))).collect()),
        other => other.clone(),
    }
}

fn log(tool: &str, input: &Value, level: Option<Level>, decision: &str, output: &ToolOutput) {
    let entry = json!({
        "time": super::local_timestamp(),
        "tool": tool,
        "input": for_log(input),
        "level": match level { Some(Level::Safe) => "safe", Some(Level::Sensitive) => "sensitive", None => "unknown" },
        "decision": decision,
        "ok": !output.is_error,
        "result": for_log(&Value::String(output.content.clone())),
    });
    let path = log_path();
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut f| writeln!(f, "{entry}"));
    if let Err(e) = written {
        eprintln!("[ilha] failed to write {}: {e}", path.display());
    }
}

pub fn log_path() -> std::path::PathBuf {
    crate::settings::data_dir().join("actions.log")
}

pub async fn execute(call: ToolCall, events: &Channel<AiEvent>) -> ToolOutput {
    let reply = |content: String, is_error: bool| ToolOutput { id: call.id.clone(), content, is_error };

    let input = match call.input {
        Ok(input) => input,
        Err(raw) => {
            let output = reply(json!({ "INVALID_JSON": raw }).to_string(), true);
            log(&call.name, &Value::String(raw), None, "rejected", &output);
            return output;
        }
    };
    let (name, level, label, run): (&str, Level, String, Box<dyn FnOnce(&Value) -> Result<String, String> + Send>) =
        if let Some(tool) = registry().find(|t| t.name == call.name) {
            (tool.name, (tool.level)(&input), (tool.describe)(&input), Box::new(tool.run))
        } else if let Some(label) = enabled("mcp").then(|| crate::mcp::describe(&call.name)).flatten() {
            // Third-party tools: their side effects are unknown, so every call is confirmed.
            let name = call.name.clone();
            (&call.name, Level::Sensitive, label, Box::new(move |i: &Value| crate::mcp::call(&name, i)))
        } else {
            let output = reply(format!("Ferramenta desconhecida: {}", call.name), true);
            log(&call.name, &input, None, "rejected", &output);
            return output;
        };

    let decision = if level == Level::Sensitive {
        let detail = serde_json::to_string_pretty(&for_log(&input)).unwrap_or_default();
        if !confirm(events, label.clone(), detail).await {
            let output = reply("O usuário não autorizou esta ação.".into(), true);
            log(name, &input, Some(level), "denied", &output);
            return output;
        }
        "allowed"
    } else {
        "auto"
    };

    let _ = events.send(AiEvent::Tool { label });
    let task_input = input.clone();
    let result = tauri::async_runtime::spawn_blocking(move || run(&task_input))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));
    let output = match result {
        Ok(content) => reply(content, false),
        Err(message) => reply(message, true),
    };
    log(name, &input, Some(level), decision, &output);
    output
}
