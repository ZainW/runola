//! Claude, through your own Claude Code, the way Mdow drives it: the part of Anthropic's Agent
//! SDK that a one-shot write-up needs. One `claude` process in stream-json mode, one JSON message
//! per line each way. Runola sends the SDK's `initialize` (which lists the models), `set_model`,
//! then the material, and reads the turn's `result`. Claude Code signs in as it always does;
//! nothing touches its credentials.
//!
//! The session is hermetic, which also keeps it quick: no tools, no MCP servers, none of your
//! settings files, and Runola's instructions in place of Claude Code's own. Any permission it
//! asks for is declined.

use std::path::Path;
use std::process::Command;
use std::time::Instant;

use serde_json::{Value, json};

use super::acp::{AcpError, Pipe};
use crate::jobs::Cancel;

const NAME: &str = "Claude Code";

/// One Claude Code process, initialized.
pub(crate) struct Session {
    pipe: Pipe,
    next: u64,
    /// The models `initialize` listed.
    pub models: Vec<Value>,
}

impl Session {
    /// Starts Claude Code in `cwd` with `system` as its instructions.
    pub(crate) fn open(
        program: &Path,
        cwd: &Path,
        system: &str,
        until: Instant,
        cancel: &Cancel,
    ) -> Result<Session, AcpError> {
        let mut command = Command::new(program);
        command
            .args(["--output-format", "stream-json", "--input-format", "stream-json", "--verbose"])
            .args(["--permission-prompt-tool", "stdio", "--permission-mode", "default"])
            .args(["--tools", "", "--setting-sources=", "--strict-mcp-config"])
            .args(["--mcp-config", r#"{"mcpServers":{}}"#])
            .arg("--no-session-persistence")
            .args(["--system-prompt", system])
            .current_dir(cwd)
            // Set when Runola itself runs inside Claude Code; the child would think it's nested.
            .env_remove("CLAUDECODE")
            .env("CLAUDE_AGENT_SDK_CLIENT_APP", "Runola");
        let mut session = Session { pipe: Pipe::open(command, NAME)?, next: 0, models: Vec::new() };
        let reply = session.control(json!({"subtype": "initialize", "hooks": null}), until, cancel)?;
        session.models = reply.get("models").and_then(Value::as_array).cloned().unwrap_or_default();
        Ok(session)
    }

    /// Sends a control request and waits for its reply.
    fn control(&mut self, request: Value, until: Instant, cancel: &Cancel) -> Result<Value, AcpError> {
        self.next += 1;
        let id = format!("runola_{}", self.next);
        self.pipe.write(&json!({"type": "control_request", "request_id": id, "request": request}))?;
        loop {
            let message = self.pipe.next(until, cancel)?;
            match message.get("type").and_then(Value::as_str) {
                Some("control_response") => {
                    let response = message.get("response").cloned().unwrap_or_default();
                    if response.get("request_id").and_then(Value::as_str) != Some(id.as_str()) {
                        continue;
                    }
                    return match response.get("subtype").and_then(Value::as_str) {
                        Some("error") => Err(AcpError::Said(
                            response.get("error").and_then(Value::as_str).unwrap_or("Claude Code refused").into(),
                        )),
                        _ => Ok(response.get("response").cloned().unwrap_or(json!({}))),
                    };
                }
                Some("control_request") => self.decline(&message)?,
                _ => {}
            }
        }
    }

    pub(crate) fn set_model(&mut self, model: &str, until: Instant, cancel: &Cancel) -> Result<(), AcpError> {
        self.control(json!({"subtype": "set_model", "model": model}), until, cancel).map(drop)
    }

    /// Sends `text` and waits for the turn's result: the answer's text.
    pub(crate) fn prompt(&mut self, text: &str, until: Instant, cancel: &Cancel) -> Result<String, AcpError> {
        self.pipe.write(&json!({
            "type": "user",
            "message": {"role": "user", "content": text},
            "parent_tool_use_id": null,
            "session_id": "",
        }))?;
        // The finished messages' text, should the result not carry it.
        let mut said = String::new();
        loop {
            let message = self.pipe.next(until, cancel)?;
            let s = |k: &str| message.get(k).and_then(Value::as_str).unwrap_or("");
            match s("type") {
                "control_request" => self.decline(&message)?,
                "assistant" => {
                    let blocks = message.pointer("/message/content").and_then(Value::as_array);
                    for block in blocks.into_iter().flatten() {
                        if block.get("type").and_then(Value::as_str) == Some("text")
                            && let Some(text) = block.get("text").and_then(Value::as_str)
                        {
                            said.push_str(text);
                        }
                    }
                }
                "result" => {
                    if message.get("is_error").and_then(Value::as_bool).unwrap_or(false)
                        || s("subtype").starts_with("error")
                    {
                        let errors: Vec<&str> = message
                            .get("errors")
                            .and_then(Value::as_array)
                            .map(|a| a.iter().filter_map(Value::as_str).collect())
                            .unwrap_or_default();
                        let why = if !s("result").is_empty() {
                            s("result").to_string()
                        } else if !errors.is_empty() {
                            errors.join(" ")
                        } else {
                            "Claude Code stopped with an error".to_string()
                        };
                        return Err(AcpError::Said(why));
                    }
                    let result = s("result");
                    return Ok(if result.is_empty() { said } else { result.to_string() });
                }
                _ => {}
            }
        }
    }

    /// Declines a `can_use_tool`, and answers anything else it asks with an error.
    fn decline(&mut self, message: &Value) -> Result<(), AcpError> {
        let id = message.get("request_id").and_then(Value::as_str).unwrap_or("").to_string();
        let subtype = message.pointer("/request/subtype").and_then(Value::as_str).unwrap_or("");
        let response = if subtype == "can_use_tool" {
            json!({"subtype": "success", "request_id": id, "response": {"behavior": "deny", "message": "Runola only asks for text: no tools."}})
        } else {
            json!({"subtype": "error", "request_id": id, "error": format!("Runola doesn’t handle {subtype}")})
        };
        self.pipe.write(&json!({"type": "control_response", "response": response}))
    }
}

/// The models `initialize` listed, as (id, name, about).
pub(crate) fn models(listed: &[Value]) -> Vec<(String, String, String)> {
    listed
        .iter()
        .filter_map(|m| {
            let id = m.get("value")?.as_str()?.to_string();
            let name = m.get("displayName").and_then(Value::as_str).unwrap_or(&id).to_string();
            let about = m.get("description").and_then(Value::as_str).unwrap_or_default().to_string();
            Some((id, name, about))
        })
        .collect()
}
