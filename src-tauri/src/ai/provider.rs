//! What the chat loop needs from an LLM provider. Messages stay in the provider's own wire
//! format (`Value`) so provider-specific blocks (thinking signatures, fallback markers) are
//! sent back exactly as received.

use serde_json::Value;
use std::future::Future;

pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// `Err` holds the raw text when the model produced input that isn't valid JSON.
    pub input: Result<Value, String>,
}

pub struct ToolOutput {
    pub id: String,
    pub content: String,
    pub is_error: bool,
}

#[derive(PartialEq, Debug)]
pub enum Stop {
    Done,
    ToolUse,
    MaxTokens,
    Refusal,
}

pub struct Turn {
    /// The assistant message, ready to append to the history.
    pub message: Value,
    pub calls: Vec<ToolCall>,
    pub stop: Stop,
}

pub trait Provider {
    fn user_message(&self, text: &str) -> Value;
    fn tool_results(&self, results: Vec<ToolOutput>) -> Value;
    fn assistant_message(&self, text: &str) -> Value;
    /// Streams one assistant turn, calling `on_text` for each text fragment.
    fn turn(
        &self,
        system: &str,
        tools: &[ToolSpec],
        history: &[Value],
        on_text: &(dyn Fn(&str) + Send + Sync),
    ) -> impl Future<Output = Result<Turn, String>> + Send;
}
