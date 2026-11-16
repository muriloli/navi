//! Claude Code orchestration. The island only routes prompts: the session that receives one
//! does the thinking, so nothing about the project is loaded into the island's context.
//! Sessions are read from `~/.claude/projects/<project>/<session>.jsonl`, which covers the
//! CLI, VS Code and the desktop app alike.

use crate::ai::tools::{arg, Level, Tool};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_SESSIONS: usize = 15;
const ACTIVE_WINDOW: Duration = Duration::from_secs(20);
const DEFAULT_PERMISSION_MODE: &str = "acceptEdits";
const PERMISSION_MODES: &[&str] = &["default", "acceptEdits", "plan", "bypassPermissions"];

static APP: OnceLock<AppHandle> = OnceLock::new();
/// Sessions with a prompt from the island still running, so the same one isn't sent twice.
static RUNNING: Mutex<Option<HashSet<String>>> = Mutex::new(None);

pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
}

#[derive(Serialize, Clone)]
pub struct Session {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub state: String,
    pub idle_secs: u64,
}

pub(crate) fn projects_dir() -> Option<PathBuf> {
    std::env::var("USERPROFILE").ok().map(|home| PathBuf::from(home).join(r".claude\projects"))
}

fn running() -> HashSet<String> {
    RUNNING.lock().unwrap().get_or_insert_with(HashSet::new).clone()
}

fn set_running(id: &str, on: bool) {
    let mut guard = RUNNING.lock().unwrap();
    let set = guard.get_or_insert_with(HashSet::new);
    if on { set.insert(id.to_owned()) } else { set.remove(id) };
}

pub(crate) fn one_line(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max { flat } else { flat.chars().take(max).collect::<String>() + "…" }
}

/// Reads one session file. Lines are filtered by substring before parsing, since files get large.
fn parse_session(path: &Path, idle: Duration, busy: &HashSet<String>) -> Option<Session> {
    let id = path.file_stem()?.to_string_lossy().into_owned();
    let content = std::fs::read_to_string(path).ok()?;
    let (mut title, mut last_prompt, mut cwd, mut stop) = (None, None, None, None);
    for line in content.lines() {
        let custom = line.contains("\"type\":\"custom-title\"");
        let prompt = line.contains("\"type\":\"last-prompt\"");
        let assistant = line.contains("\"type\":\"assistant\"");
        if !(custom || prompt || assistant || cwd.is_none()) {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if cwd.is_none() {
            cwd = v["cwd"].as_str().map(str::to_owned);
        }
        if custom {
            title = v["customTitle"].as_str().map(str::to_owned);
        } else if prompt {
            last_prompt = v["lastPrompt"].as_str().map(str::to_owned);
        } else if assistant && v["isSidechain"].as_bool() != Some(true) {
            stop = v["message"]["stop_reason"].as_str().map(str::to_owned);
        }
    }
    let cwd = cwd?;
    let state = if busy.contains(&id) {
        "executando um prompt enviado pela ilha"
    } else if idle < ACTIVE_WINDOW {
        "trabalhando agora"
    } else {
        match stop.as_deref() {
            Some("end_turn") => "terminou; aguardando você",
            Some("tool_use") => "parada no meio (pedindo permissão ou interrompida)",
            Some("max_tokens") => "resposta cortada",
            _ => "ociosa",
        }
    };
    let title = title.or_else(|| last_prompt.map(|p| one_line(&p, 60))).unwrap_or_else(|| "(sem título)".into());
    Some(Session { id, title, cwd, state: state.into(), idle_secs: idle.as_secs() })
}

pub fn sessions() -> Vec<Session> {
    let Some(root) = projects_dir() else { return Vec::new() };
    let mut files: Vec<(PathBuf, SystemTime)> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|project| std::fs::read_dir(project.path()).into_iter().flatten().flatten())
        .filter(|f| f.path().extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|f| Some((f.path(), f.metadata().ok()?.modified().ok()?)))
        .collect();
    files.sort_by(|a, b| b.1.cmp(&a.1));
    let busy = running();
    let now = SystemTime::now();
    files
        .iter()
        .filter_map(|(path, modified)| parse_session(path, now.duration_since(*modified).unwrap_or_default(), &busy))
        .take(MAX_SESSIONS)
        .collect()
}

fn find(id: &str) -> Result<Session, String> {
    sessions()
        .into_iter()
        .find(|s| s.id == id || s.id.starts_with(id))
        .ok_or_else(|| format!("Sessão {id} não encontrada entre as recentes. Use claude_sessions para ver os ids."))
}

fn list() -> Result<String, String> {
    let lines: Vec<String> = sessions()
        .iter()
        .map(|s| format!("- id {} | {} | {} | {} | ociosa há {}s", &s.id[..8.min(s.id.len())], s.title, s.cwd, s.state, s.idle_secs))
        .collect();
    Ok(if lines.is_empty() { "Nenhuma sessão do Claude Code encontrada.".into() } else { lines.join("\n") })
}

#[derive(Serialize, Clone)]
struct Done {
    id: String,
    title: String,
    ok: bool,
    text: String,
}

fn spawn(resume: Option<&str>, cwd: &str, prompt: &str) -> Result<std::process::Child, String> {
    if !Path::new(cwd).is_dir() {
        return Err(format!("A pasta {cwd} não existe."));
    }
    let settings = crate::settings::read();
    let mode = crate::settings::get_str(&settings, "claudeCodePermissionMode")
        .filter(|m| PERMISSION_MODES.contains(m))
        .unwrap_or(DEFAULT_PERMISSION_MODE)
        .to_owned();
    let mut args = vec!["/C".to_owned(), "claude".into(), "-p".into(), "--output-format".into(), "json".into(), "--permission-mode".into(), mode];
    if let Some(id) = resume {
        args.extend(["--resume".into(), id.into()]);
    }
    let mut child = Command::new("cmd")
        .args(&args)
        .current_dir(cwd)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Não consegui iniciar o Claude Code ({e}). Ele está instalado e no PATH?"))?;
    child.stdin.take().ok_or("stdin indisponível")?.write_all(prompt.as_bytes()).map_err(|e| e.to_string())?;
    Ok(child)
}

/// Waits for `claude -p` and returns (ok, reply, session id).
fn collect(child: std::process::Child, key: String) -> (bool, String, String) {
    match child.wait_with_output() {
        Ok(out) => {
            let parsed: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
            let text = parsed["result"].as_str().map(str::to_owned).unwrap_or_else(|| {
                one_line(&format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)), 400)
            });
            let ok = out.status.success() && parsed["is_error"].as_bool() != Some(true);
            (ok, text, parsed["session_id"].as_str().map(str::to_owned).unwrap_or(key))
        }
        Err(e) => (false, e.to_string(), key),
    }
}

/// Starts `claude -p` in the background and returns at once; the reply arrives as `claude://done`.
fn dispatch(resume: Option<&str>, cwd: &str, title: String, prompt: &str) -> Result<String, String> {
    let child = spawn(resume, cwd, prompt)?;
    let key = resume.map(str::to_owned).unwrap_or_else(|| format!("new:{cwd}"));
    set_running(&key, true);
    std::thread::spawn(move || {
        let (ok, text, id) = collect(child, key.clone());
        set_running(&key, false);
        if let Some(app) = APP.get() {
            let _ = app.emit("claude://done", Done { id, title, ok, text });
        }
    });
    Ok("Prompt enviado. A sessão está trabalhando em segundo plano; a ilha avisa quando terminar.".into())
}

/// Sends a prompt to a session and waits for its reply.
pub(crate) fn ask(session: &Session, prompt: &str) -> Result<String, String> {
    if running().contains(&session.id) {
        return Err("Essa sessão ainda está processando o prompt anterior.".into());
    }
    let child = spawn(Some(&session.id), &session.cwd, prompt)?;
    set_running(&session.id, true);
    let (ok, text, _) = collect(child, session.id.clone());
    set_running(&session.id, false);
    if ok { Ok(text) } else { Err(format!("{}: {text}", session.title)) }
}

/// The latest session of the project whose folder ends with `name` (as Claude Code encodes it in
/// `~/.claude/projects`), or else a recent session with `name` in its title.
pub(crate) fn by_name(name: &str) -> Result<Session, String> {
    let wanted: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let newest = projects_dir()
        .and_then(|root| std::fs::read_dir(root).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|p| p.file_name().to_string_lossy().to_lowercase().ends_with(&wanted))
        .flat_map(|p| std::fs::read_dir(p.path()).into_iter().flatten().flatten())
        .filter(|f| f.path().extension().is_some_and(|e| e == "jsonl"))
        .filter_map(|f| Some((f.path(), f.metadata().ok()?.modified().ok()?)))
        .max_by_key(|(_, modified)| *modified);
    if let Some((path, modified)) = newest {
        let idle = SystemTime::now().duration_since(modified).unwrap_or_default();
        if let Some(session) = parse_session(&path, idle, &running()) {
            return Ok(session);
        }
    }
    let lower = name.to_lowercase();
    sessions()
        .into_iter()
        .find(|s| s.title.to_lowercase().contains(&lower))
        .ok_or_else(|| format!("Nenhuma sessão do Claude Code com \"{name}\" na pasta ou no título."))
}

fn send_prompt(input: &Value) -> Result<String, String> {
    let session = find(arg(input, "session_id")?)?;
    if running().contains(&session.id) {
        return Err("Essa sessão ainda está processando o prompt anterior.".into());
    }
    dispatch(Some(&session.id), &session.cwd, session.title, arg(input, "prompt")?)
}

fn new_session(input: &Value) -> Result<String, String> {
    let cwd = arg(input, "cwd")?;
    let name = Path::new(cwd).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| cwd.into());
    dispatch(None, cwd, format!("Nova sessão em {name}"), arg(input, "prompt")?)
}

fn session_label(input: &Value) -> String {
    let id = input["session_id"].as_str().unwrap_or_default();
    find(id).map(|s| s.title).unwrap_or_else(|_| id.to_owned())
}

#[tauri::command(async)]
pub fn claude_sessions() -> Vec<Session> {
    sessions()
}

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "claude_sessions",
        description: "Lista as sessões recentes do Claude Code (CLI, VS Code e app desktop): id, título, pasta do projeto e estado (trabalhando, aguardando o usuário, parada). Use para descobrir para qual sessão mandar um pedido.",
        schema: || json!({ "type": "object", "properties": {}, "additionalProperties": false }),
        level: |_| Level::Safe,
        describe: |_| "Vendo as sessões do Claude Code".into(),
        run: |_| list(),
    },
    Tool {
        name: "claude_send_prompt",
        description: "Envia um prompt para uma sessão existente do Claude Code, que continua a conversa e faz o trabalho no projeto em segundo plano. Você não precisa entender o projeto: escreva um pedido claro e completo com o que o usuário quer, e a sessão cuida do resto. Pede confirmação. A resposta chega depois como aviso na ilha.",
        schema: || json!({
            "type": "object",
            "properties": {
                "session_id": { "type": "string", "description": "id (ou os 8 primeiros caracteres) vindo de claude_sessions" },
                "prompt": { "type": "string", "description": "O pedido para a sessão" },
            },
            "required": ["session_id", "prompt"],
            "additionalProperties": false,
        }),
        level: |_| Level::Sensitive,
        describe: |i| format!("Enviar prompt para \"{}\"", session_label(i)),
        run: send_prompt,
    },
    Tool {
        name: "claude_ask",
        description: "Pergunta algo a uma sessão existente do Claude Code e espera a resposta, que é mostrada ao usuário exatamente como veio: você não vê nem reescreve. Use quando outra sessão é quem sabe responder (dados do projeto dela, chamados, consultas do MCP dela). Escreva o pedido como o usuário falou. Pede confirmação.",
        schema: || json!({
            "type": "object",
            "properties": {
                "session_id": { "type": "string", "description": "id (ou os 8 primeiros caracteres) vindo de claude_sessions" },
                "prompt": { "type": "string" },
            },
            "required": ["session_id", "prompt"],
            "additionalProperties": false,
        }),
        level: |_| Level::Sensitive,
        describe: |i| format!("Perguntar a \"{}\"", session_label(i)),
        run: |i| ask(&find(arg(i, "session_id")?)?, arg(i, "prompt")?),
    },
    Tool {
        name: "claude_new_session",
        description: "Abre uma nova sessão do Claude Code numa pasta de projeto e envia o primeiro prompt. Pede confirmação.",
        schema: || json!({
            "type": "object",
            "properties": {
                "cwd": { "type": "string", "description": "Caminho absoluto da pasta do projeto" },
                "prompt": { "type": "string" },
            },
            "required": ["cwd", "prompt"],
            "additionalProperties": false,
        }),
        level: |_| Level::Sensitive,
        describe: |i| format!("Nova sessão do Claude Code em {}", i["cwd"].as_str().unwrap_or_default()),
        run: new_session,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_title_and_state() {
        let dir = std::env::temp_dir().join("ilha-cc-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("abc12345-0000.jsonl");
        std::fs::write(
            &path,
            [
                r#"{"type":"user","cwd":"C:\\proj","message":{"role":"user","content":"oi"}}"#,
                r#"{"type":"last-prompt","lastPrompt":"arruma o bug do login"}"#,
                r#"{"type":"assistant","message":{"stop_reason":"end_turn"}}"#,
            ]
            .join("\n"),
        )
        .unwrap();
        let s = parse_session(&path, Duration::from_secs(300), &HashSet::new()).unwrap();
        assert_eq!(s.title, "arruma o bug do login");
        assert_eq!(s.cwd, r"C:\proj");
        assert_eq!(s.state, "terminou; aguardando você");
        let busy: HashSet<String> = [s.id.clone()].into();
        assert!(parse_session(&path, Duration::from_secs(300), &busy).unwrap().state.contains("ilha"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
