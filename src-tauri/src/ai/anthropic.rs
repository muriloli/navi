//! Claude via the Messages API over raw HTTP + SSE (there is no official Rust SDK).

use super::provider::{Provider, Stop, ToolCall, ToolOutput, ToolSpec, Turn};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::sync::LazyLock;

const API_URL: &str = "https://api.anthropic.com/v1/messages";
const API_VERSION: &str = "2026-10-21";
const MAX_TOKENS: u32 = 64000;

/// One client for the whole app: its connection pool keeps the TLS session to the API alive
/// between messages, instead of a new handshake for every one.
static HTTP: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

pub struct Anthropic {
    http: reqwest::Client,
    key: String,
    model: String,
    effort: String,
}

impl Anthropic {
    pub fn new(key: String, model: String, effort: String) -> Self {
        Self { http: HTTP.clone(), key, model, effort }
    }

    fn body(&self, system: &str, tools: &[ToolSpec], history: &[Value]) -> Value {
        let tools: Vec<Value> = tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.input_schema,
                    "eager_input_streaming": true,
                })
            })
            .collect();
        json!({
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "stream": true,
            "system": system,
            "tools": tools,
            "messages": history,
            "output_config": { "effort": self.effort },
            "cache_control": { "type": "ephemeral" },
            "fallbacks": "default",
        })
    }
}

fn http_error(status: reqwest::StatusCode, body: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
        .unwrap_or_else(|| body.chars().take(200).collect());
    match status.as_u16() {
        401 => "Chave de API inválida. Confira em Configurações → IA.".into(),
        403 => format!("Sem permissão para usar a API: {detail}"),
        429 => "Limite de uso da API atingido. Tente de novo em instantes.".into(),
        500..=599 => "A API da Anthropic está instável agora. Tente de novo em instantes.".into(),
        _ => format!("Erro da API ({status}): {detail}"),
    }
}

/// After a mid-output fallback, blocks the declined model produced before the last `fallback`
/// marker can't be echoed back, except text.
fn drop_declined_partial(blocks: Vec<Value>) -> Vec<Value> {
    let Some(boundary) = blocks.iter().rposition(|b| b["type"] == "fallback") else { return blocks };
    blocks
        .into_iter()
        .enumerate()
        .filter(|(i, b)| *i >= boundary || b["type"] == "text")
        .map(|(_, b)| b)
        .collect()
}

#[derive(Default)]
struct Assembler {
    blocks: Vec<Value>,
    tool_json: HashMap<usize, String>,
    invalid: HashMap<String, String>,
    stop: Option<String>,
    /// Token counts of the turn: input and cache figures from `message_start`, output from `message_delta`.
    usage: serde_json::Map<String, Value>,
}

/// Appends the turn's token usage to `%APPDATA%\Ilha\usage.log` (JSON Lines), so cache hits can
/// be checked: `cache_read_input_tokens` stays at zero when something is invalidating the prefix.
fn log_usage(model: &str, usage: &serde_json::Map<String, Value>) {
    if usage.is_empty() {
        return;
    }
    let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let entry = json!({
        "time": super::local_timestamp(),
        "model": model,
        "input_tokens": count("input_tokens"),
        "cache_read_input_tokens": count("cache_read_input_tokens"),
        "cache_creation_input_tokens": count("cache_creation_input_tokens"),
        "output_tokens": count("output_tokens"),
    });
    let path = crate::settings::data_dir().join("usage.log");
    let written = std::fs::create_dir_all(crate::settings::data_dir())
        .and_then(|_| std::fs::OpenOptions::new().create(true).append(true).open(&path))
        .and_then(|mut f| writeln!(f, "{entry}"));
    if let Err(e) = written {
        eprintln!("[ilha] failed to write {}: {e}", path.display());
    }
}

fn append(block: &mut Value, field: &str, piece: &str) {
    let current = block[field].as_str().unwrap_or_default().to_owned();
    block[field] = Value::String(current + piece);
}

impl Assembler {
    fn event(&mut self, data: &Value, on_text: &(dyn Fn(&str) + Send + Sync)) -> Result<(), String> {
        let index = data["index"].as_u64().unwrap_or(0) as usize;
        match data["type"].as_str().unwrap_or_default() {
            "content_block_start" => {
                if self.blocks.len() <= index {
                    self.blocks.resize(index + 1, Value::Null);
                }
                self.blocks[index] = data["content_block"].clone();
            }
            "content_block_delta" => {
                let delta = &data["delta"];
                let Some(block) = self.blocks.get_mut(index) else { return Ok(()) };
                let str_of = |key: &str| delta[key].as_str().unwrap_or_default();
                match str_of("type") {
                    "text_delta" => {
                        append(block, "text", str_of("text"));
                        on_text(str_of("text"));
                    }
                    "thinking_delta" => append(block, "thinking", str_of("thinking")),
                    "signature_delta" => append(block, "signature", str_of("signature")),
                    "input_json_delta" => self.tool_json.entry(index).or_default().push_str(str_of("partial_json")),
                    _ => {}
                }
            }
            "content_block_stop" => {
                let Some(block) = self.blocks.get_mut(index) else { return Ok(()) };
                if block["type"] == "tool_use" {
                    let raw = self.tool_json.remove(&index).unwrap_or_default();
                    let parsed = if raw.trim().is_empty() { Ok(json!({})) } else { serde_json::from_str::<Value>(&raw) };
                    match parsed {
                        Ok(input) if input.is_object() => block["input"] = input,
                        _ => {
                            // The history needs a valid object; the call itself is answered with an error.
                            block["input"] = json!({});
                            self.invalid.insert(block["id"].as_str().unwrap_or_default().to_owned(), raw);
                        }
                    }
                }
            }
            "message_start" => {
                if let Some(usage) = data["message"]["usage"].as_object() {
                    self.usage.extend(usage.clone());
                }
            }
            "message_delta" => {
                if let Some(usage) = data["usage"].as_object() {
                    self.usage.extend(usage.clone());
                }
                if let Some(reason) = data["delta"]["stop_reason"].as_str() {
                    self.stop = Some(reason.to_owned());
                }
            }
            "error" => {
                let message = data["error"]["message"].as_str().unwrap_or("erro desconhecido");
                return Err(match data["error"]["type"].as_str() {
                    Some("overloaded_error") => "A API da Anthropic está sobrecarregada. Tente de novo em instantes.".into(),
                    _ => format!("Erro da API: {message}"),
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(mut self) -> Turn {
        let blocks: Vec<Value> = std::mem::take(&mut self.blocks).into_iter().filter(|b| !b.is_null()).collect();
        let blocks = drop_declined_partial(blocks);
        let calls = blocks
            .iter()
            .filter(|b| b["type"] == "tool_use")
            .map(|b| {
                let id = b["id"].as_str().unwrap_or_default().to_owned();
                let input = match self.invalid.remove(&id) {
                    Some(raw) => Err(raw),
                    None => Ok(b["input"].clone()),
                };
                ToolCall { id, name: b["name"].as_str().unwrap_or_default().to_owned(), input }
            })
            .collect();
        let stop = match self.stop.as_deref() {
            Some("tool_use") => Stop::ToolUse,
            Some("max_tokens") => Stop::MaxTokens,
            Some("refusal") => Stop::Refusal,
            _ => Stop::Done,
        };
        Turn { message: json!({ "role": "assistant", "content": blocks }), calls, stop }
    }
}

/// Splits complete SSE events off the front of `buffer` and returns their parsed `data` payloads.
fn drain_events(buffer: &mut String) -> Vec<Value> {
    let mut events = Vec::new();
    while let Some(end) = buffer.find("\n\n") {
        let event: String = buffer.drain(..end + 2).collect();
        let data: String = event.lines().filter_map(|l| l.strip_prefix("data:")).map(str::trim_start).collect();
        if let Ok(value) = serde_json::from_str::<Value>(&data) {
            events.push(value);
        }
    }
    events
}

impl Provider for Anthropic {
    fn user_message(&self, text: &str) -> Value {
        json!({ "role": "user", "content": text })
    }

    fn tool_results(&self, results: Vec<ToolOutput>) -> Value {
        let content: Vec<Value> = results
            .into_iter()
            .map(|r| json!({ "type": "tool_result", "tool_use_id": r.id, "content": r.content, "is_error": r.is_error }))
            .collect();
        json!({ "role": "user", "content": content })
    }

    fn assistant_message(&self, text: &str) -> Value {
        json!({ "role": "assistant", "content": text })
    }

    async fn turn(
        &self,
        system: &str,
        tools: &[ToolSpec],
        history: &[Value],
        on_text: &(dyn Fn(&str) + Send + Sync),
    ) -> Result<Turn, String> {
        let response = self
            .http
            .post(API_URL)
            .header("x-api-key", &self.key)
            .header("anthropic-version", API_VERSION)
            .header("anthropic-beta", "server-side-fallback-2026-07-01")
            .json(&self.body(system, tools, history))
            .send()
            .await
            .map_err(|e| format!("Sem conexão com a API: {e}"))?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(http_error(status, &body));
        }

        let mut assembler = Assembler::default();
        let mut buffer = String::new();
        let mut pending = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            pending.extend_from_slice(&chunk.map_err(|e| format!("Conexão interrompida: {e}"))?);
            // A chunk can end in the middle of a UTF-8 character; keep the tail for the next one.
            let valid = match std::str::from_utf8(&pending) {
                Ok(s) => s.len(),
                Err(e) => e.valid_up_to(),
            };
            buffer.push_str(&std::str::from_utf8(&pending[..valid]).unwrap().replace("\r\n", "\n"));
            pending.drain(..valid);
            for data in drain_events(&mut buffer) {
                assembler.event(&data, on_text)?;
            }
        }
        log_usage(&self.model, &assembler.usage);
        Ok(assembler.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(events: &[Value]) -> Turn {
        let mut a = Assembler::default();
        for e in events {
            a.event(e, &|_| {}).unwrap();
        }
        a.finish()
    }

    #[test]
    fn assembles_text_and_tool_calls() {
        let turn = feed(&[
            json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Olá"}}),
            json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"t1","name":"memory_read","input":{}}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"path\":"}}),
            json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"Perfil\"}"}}),
            json!({"type":"content_block_stop","index":1}),
            json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t2","name":"x","input":{}}}),
            json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"a\": \"b"}}),
            json!({"type":"content_block_stop","index":2}),
            json!({"type":"message_delta","delta":{"stop_reason":"tool_use"}}),
        ]);
        assert_eq!(turn.stop, Stop::ToolUse);
        assert_eq!(turn.message["content"][0]["text"], "Olá");
        assert_eq!(turn.calls[0].input.as_ref().unwrap()["path"], "Perfil");
        assert_eq!(turn.calls[1].input.as_ref().unwrap_err(), "{\"a\": \"b");
        assert_eq!(turn.message["content"][2]["input"], json!({}));
    }

    #[test]
    fn drops_declined_partial_before_fallback() {
        let blocks = vec![
            json!({"type":"thinking","thinking":""}),
            json!({"type":"text","text":"parcial"}),
            json!({"type":"tool_use","id":"a"}),
            json!({"type":"fallback"}),
            json!({"type":"thinking","thinking":""}),
            json!({"type":"text","text":"resto"}),
        ];
        let kept: Vec<String> =
            drop_declined_partial(blocks).iter().map(|b| b["type"].as_str().unwrap().to_owned()).collect();
        assert_eq!(kept, ["text", "fallback", "thinking", "text"]);
    }

    #[test]
    fn splits_sse_events() {
        let mut buffer = "event: ping\ndata: {\"type\":\"ping\"}\n\nevent: x\ndata: {\"ty".to_owned();
        let events = drain_events(&mut buffer);
        assert_eq!(events.len(), 1);
        assert_eq!(buffer, "event: x\ndata: {\"ty");
    }
}
