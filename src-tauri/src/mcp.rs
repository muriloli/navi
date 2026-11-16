//! Minimal MCP client over stdio (JSON-RPC, one message per line). Servers come from
//! `settings.mcpServers` in the same shape Claude Desktop uses:
//! `{ "nome": { "command": "npx", "args": [...], "env": {...} } }`.
//! Their tools are exposed to the model as `mcp__<server>__<tool>`; every call is confirmed.

use crate::ai::provider::ToolSpec;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::Mutex;
use std::time::Duration;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const PROTOCOL_VERSION: &str = "2025-06-18";
const START_TIMEOUT: Duration = Duration::from_secs(45);
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_OUTPUT: usize = 8000;

struct Server {
    config: Value,
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    next_id: u64,
    tools: Vec<(String, String, Value)>,
}

impl Drop for Server {
    fn drop(&mut self) {
        // cmd only wraps the real server process, so kill the whole tree.
        let _ = Command::new("taskkill").args(["/PID", &self.child.id().to_string(), "/T", "/F"]).creation_flags(CREATE_NO_WINDOW).status();
    }
}

impl Server {
    fn spawn(config: &Value) -> Result<Server, String> {
        let command = config["command"].as_str().ok_or("command ausente")?;
        let args: Vec<&str> = config["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        // Through cmd so npx/uvx (.cmd shims) resolve like they do in a terminal.
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(command).args(&args).creation_flags(CREATE_NO_WINDOW);
        for (k, v) in config["env"].as_object().into_iter().flatten() {
            if let Some(v) = v.as_str() {
                cmd.env(k, v);
            }
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| e.to_string())?;
        let stdin = child.stdin.take().ok_or("stdin indisponível")?;
        let stdout = child.stdout.take().ok_or("stdout indisponível")?;
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut server = Server { config: config.clone(), child, stdin, lines, next_id: 1, tools: Vec::new() };
        server.request(
            "initialize",
            json!({ "protocolVersion": PROTOCOL_VERSION, "capabilities": {}, "clientInfo": { "name": "ilha", "version": env!("CARGO_PKG_VERSION") } }),
            START_TIMEOUT,
        )?;
        server.send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;
        let listed = server.request("tools/list", json!({}), START_TIMEOUT)?;
        server.tools = listed["tools"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                Some((t["name"].as_str()?.to_owned(), t["description"].as_str().unwrap_or_default().to_owned(), t["inputSchema"].clone()))
            })
            .collect();
        Ok(server)
    }

    fn send(&mut self, message: &Value) -> Result<(), String> {
        writeln!(self.stdin, "{message}").and_then(|_| self.stdin.flush()).map_err(|e| e.to_string())
    }

    fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))?;
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            let line = self.lines.recv_timeout(left).map_err(|_| format!("sem resposta para {method}"))?;
            let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
            // Notifications and server-initiated requests are ignored; only our reply matters.
            if message["id"].as_u64() != Some(id) || message.get("method").is_some() {
                continue;
            }
            if let Some(error) = message.get("error") {
                return Err(error["message"].as_str().unwrap_or("erro do servidor MCP").to_owned());
            }
            return Ok(message["result"].clone());
        }
    }
}

static SERVERS: Mutex<Option<HashMap<String, Server>>> = Mutex::new(None);
/// Last start error per server, so a broken config isn't retried on every message.
static FAILED: Mutex<Option<HashMap<String, (Value, String)>>> = Mutex::new(None);

fn sanitize(text: &str) -> String {
    text.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect()
}

fn tool_name(server: &str, tool: &str) -> String {
    let name = format!("mcp__{}__{}", sanitize(server), sanitize(tool));
    name.chars().take(64).collect()
}

/// Starts configured servers, stops removed ones and restarts any whose config changed.
fn sync() {
    let configured = crate::settings::read()["mcpServers"].as_object().cloned().unwrap_or_default();
    let mut guard = SERVERS.lock().unwrap();
    let servers = guard.get_or_insert_with(HashMap::new);
    servers.retain(|name, s| configured.get(name) == Some(&s.config) && s.child.try_wait().ok().flatten().is_none());
    let mut failed = FAILED.lock().unwrap();
    let failed = failed.get_or_insert_with(HashMap::new);
    failed.retain(|name, _| configured.contains_key(name));
    for (name, config) in configured {
        if servers.contains_key(&name) || failed.get(&name).is_some_and(|(c, _)| *c == config) {
            continue;
        }
        match Server::spawn(&config) {
            Ok(server) => {
                failed.remove(&name);
                servers.insert(name, server);
            }
            Err(e) => {
                eprintln!("[ilha] MCP server {name} failed: {e}");
                failed.insert(name, (config, e));
            }
        }
    }
}

pub fn specs() -> Vec<ToolSpec> {
    sync();
    let guard = SERVERS.lock().unwrap();
    guard
        .iter()
        .flatten()
        .flat_map(|(server, s)| {
            s.tools.iter().map(move |(name, description, schema)| ToolSpec {
                name: tool_name(server, name),
                description: format!("[MCP {server}] {description}"),
                input_schema: if schema.is_object() { schema.clone() } else { json!({ "type": "object" }) },
            })
        })
        .collect()
}

fn resolve(name: &str) -> Option<(String, String)> {
    let guard = SERVERS.lock().unwrap();
    guard.iter().flatten().find_map(|(server, s)| {
        s.tools.iter().find(|(tool, _, _)| tool_name(server, tool) == name).map(|(tool, _, _)| (server.clone(), tool.clone()))
    })
}

pub fn describe(name: &str) -> Option<String> {
    resolve(name).map(|(server, tool)| format!("{tool} (MCP {server})"))
}

pub fn call(name: &str, input: &Value) -> Result<String, String> {
    let (server, tool) = resolve(name).ok_or_else(|| format!("Ferramenta MCP {name} não está mais disponível."))?;
    // ponytail: one global lock, so calls to different servers run one at a time; per-server locks if that ever matters.
    let mut guard = SERVERS.lock().unwrap();
    let s = guard.get_or_insert_with(HashMap::new).get_mut(&server).ok_or("Servidor MCP encerrado.")?;
    let result = s.request("tools/call", json!({ "name": tool, "arguments": input }), CALL_TIMEOUT)?;
    let text: Vec<String> = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| c["text"].as_str().map(str::to_owned).unwrap_or_else(|| format!("[{}]", c["type"].as_str().unwrap_or("conteúdo"))))
        .collect();
    let mut text = text.join("\n");
    if text.chars().count() > MAX_OUTPUT {
        text = text.chars().take(MAX_OUTPUT).collect::<String>() + "\n… (cortado)";
    }
    if result["isError"].as_bool() == Some(true) { Err(text) } else { Ok(text) }
}

#[derive(serde::Serialize)]
pub struct Status {
    name: String,
    ok: bool,
    detail: String,
}

/// For the settings window: which servers are up and how many tools each one offers.
#[tauri::command(async)]
pub fn mcp_status() -> Vec<Status> {
    sync();
    let mut list: Vec<Status> = SERVERS
        .lock()
        .unwrap()
        .iter()
        .flatten()
        .map(|(name, s)| Status { name: name.clone(), ok: true, detail: format!("{} ferramentas", s.tools.len()) })
        .collect();
    list.extend(FAILED.lock().unwrap().iter().flatten().map(|(name, (_, e))| Status { name: name.clone(), ok: false, detail: e.clone() }));
    list.sort_by(|a, b| a.name.cmp(&b.name));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_api_safe() {
        assert_eq!(tool_name("my server", "read.file"), "mcp__my_server__read_file");
        assert!(tool_name(&"x".repeat(80), "t").len() <= 64);
    }
}
