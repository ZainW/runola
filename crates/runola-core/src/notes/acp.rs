//! [`Pipe`], a program spoken to in JSON lines, and Cursor's agent spoken to through one over the Agent Client Protocol (`agent acp`), the way Mrow does:
//! JSON-RPC, one message per line on its standard input and output. One process per write-up,
//! in an empty folder, in Cursor's ask mode so it runs nothing, with every permission it asks
//! for declined.
//!
//! Models are offered as plain ids, with the effort a separate setting
//! (`parameterizedModelPicker`).

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::jobs::Cancel;

/// A model setting's choices, and the session's settings to find the rest in.
pub(crate) struct Session {
    conn: Conn,
    id: String,
    options: Vec<Value>,
}

struct Conn {
    pipe: Pipe,
    next: i64,
}

/// A program spoken to in JSON, one message per line each way, with the end of what it writes
/// to standard error kept for messages. Killed when dropped.
pub(crate) struct Pipe {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Value>,
    errors: Arc<Mutex<String>>,
    /// Who it is, for messages: "Cursor’s agent".
    name: &'static str,
}

/// Why talking to the agent failed.
pub(crate) enum AcpError {
    /// It said so, or stopped: its words, and whatever it wrote to standard error.
    Said(String),
    TimedOut,
    Cancelled,
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Pipe {
    pub(crate) fn open(mut command: Command, name: &'static str) -> Result<Pipe, AcpError> {
        let mut child = command
            .env("NO_COLOR", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| AcpError::Said(format!("couldn’t start {name}: {e}")))?;
        let stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let mut stderr = child.stderr.take().expect("piped");
        let errors = Arc::new(Mutex::new(String::new()));
        let kept = errors.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                let mut said = kept.lock().unwrap();
                said.push_str(&String::from_utf8_lossy(&buffer[..n]));
                if said.len() > 4000 {
                    let mut cut = said.len() - 2000;
                    while !said.is_char_boundary(cut) {
                        cut += 1;
                    }
                    said.drain(..cut);
                }
            }
        });
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).split(b'\n') {
                let Ok(line) = line else { break };
                if let Ok(message) = serde_json::from_slice::<Value>(&line)
                    && tx.send(message).is_err()
                {
                    break;
                }
            }
        });
        Ok(Pipe { child, stdin, lines, errors, name })
    }

    pub(crate) fn write(&mut self, message: &Value) -> Result<(), AcpError> {
        let mut line = message.to_string();
        line.push('\n');
        self.stdin.write_all(line.as_bytes()).and_then(|()| self.stdin.flush()).map_err(|_| self.stopped())
    }

    fn stopped(&self) -> AcpError {
        let said = self.errors.lock().unwrap();
        let tail: String = said.trim().chars().rev().take(400).collect::<Vec<_>>().into_iter().rev().collect();
        let name = self.name;
        AcpError::Said(if tail.is_empty() { format!("{name} stopped") } else { format!("{name} stopped: {tail}") })
    }

    /// The next message, waiting until `until` at most.
    pub(crate) fn next(&mut self, until: Instant, cancel: &Cancel) -> Result<Value, AcpError> {
        loop {
            if cancel.is_cancelled() {
                return Err(AcpError::Cancelled);
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(AcpError::TimedOut);
            }
            match self.lines.recv_timeout(left.min(Duration::from_millis(100))) {
                Ok(message) => return Ok(message),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(self.stopped()),
            }
        }
    }
}

impl Conn {
    fn open(program: &Path, cwd: &Path) -> Result<Conn, AcpError> {
        let mut command = Command::new(program);
        command.arg("acp").current_dir(cwd);
        Ok(Conn { pipe: Pipe::open(command, "Cursor’s agent")?, next: 0 })
    }

    fn write(&mut self, message: &Value) -> Result<(), AcpError> {
        self.pipe.write(message)
    }

    /// Sends a request and waits for its reply, answering the agent's own requests meanwhile
    /// and handing its session updates to `update`.
    fn call(
        &mut self,
        method: &str,
        params: Value,
        until: Instant,
        cancel: &Cancel,
        update: &mut dyn FnMut(&Value),
    ) -> Result<Value, AcpError> {
        self.next += 1;
        let id = self.next;
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))?;
        loop {
            let message = self.pipe.next(until, cancel)?;
            match (message.get("id"), message.get("method").and_then(Value::as_str)) {
                (Some(got), None) if got.as_i64() == Some(id) => {
                    return match message.get("error") {
                        Some(error) => Err(AcpError::Said(
                            error
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("Cursor’s agent returned an error")
                                .into(),
                        )),
                        None => Ok(message.get("result").cloned().unwrap_or(json!({}))),
                    };
                }
                (Some(asked), Some(method)) => {
                    let asked = asked.clone();
                    self.answer(asked, method, message.get("params"))?;
                }
                (None, Some("session/update")) => {
                    if let Some(u) = message.get("params").and_then(|p| p.get("update")) {
                        update(u);
                    }
                }
                _ => {}
            }
        }
    }

    /// Declines whatever the agent asks for: notes need no tools.
    fn answer(&mut self, id: Value, method: &str, params: Option<&Value>) -> Result<(), AcpError> {
        if method != "session/request_permission" {
            return self.write(&json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("Runola doesn’t offer {method}")}}));
        }
        let options = params.and_then(|p| p.get("options")).and_then(Value::as_array).cloned().unwrap_or_default();
        let reject = options
            .iter()
            .find(|o| o.get("kind").and_then(Value::as_str).is_some_and(|k| k.starts_with("reject")))
            .and_then(|o| o.get("optionId").cloned());
        let outcome = match reject {
            Some(option) => json!({"outcome": "selected", "optionId": option}),
            None => json!({"outcome": "cancelled"}),
        };
        self.write(&json!({"jsonrpc": "2.0", "id": id, "result": {"outcome": outcome}}))
    }
}

impl Session {
    /// Starts the agent in `cwd`, opens a session, and puts it in ask mode.
    pub(crate) fn open(program: &Path, cwd: &Path, until: Instant, cancel: &Cancel) -> Result<Session, AcpError> {
        let mut conn = Conn::open(program, cwd)?;
        let ignore = &mut |_: &Value| {};
        conn.call(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {
                    "fs": {"readTextFile": false, "writeTextFile": false},
                    "terminal": false,
                    "_meta": {"parameterizedModelPicker": true},
                },
                "clientInfo": {"name": "Runola", "version": env!("CARGO_PKG_VERSION")},
            }),
            until,
            cancel,
            ignore,
        )?;
        let reply =
            conn.call("session/new", json!({"cwd": cwd.to_string_lossy(), "mcpServers": []}), until, cancel, ignore)?;
        let id = reply.get("sessionId").and_then(Value::as_str).unwrap_or_default().to_string();
        let options = reply.get("configOptions").and_then(Value::as_array).cloned().unwrap_or_default();
        // Ask mode is the one way known to keep it from running commands its own settings allow.
        conn.call("session/set_mode", json!({"sessionId": id, "modeId": "ask"}), until, cancel, ignore)?;
        Ok(Session { conn, id, options })
    }

    /// The models offered, as (id, name).
    pub(crate) fn models(&self) -> Vec<(String, String)> {
        self.setting("model").map(|o| choices(&o["options"])).unwrap_or_default()
    }

    fn setting(&self, category: &str) -> Option<&Value> {
        self.options.iter().find(|o| {
            o.get("category").and_then(Value::as_str) == Some(category)
                || (category == "model" && o.get("id").and_then(Value::as_str) == Some("model"))
        })
    }

    fn set(&mut self, id: &str, value: &str, until: Instant, cancel: &Cancel) -> Result<(), AcpError> {
        let reply = self.conn.call(
            "session/set_config_option",
            json!({"sessionId": self.id, "configId": id, "value": value}),
            until,
            cancel,
            &mut |_| {},
        )?;
        if let Some(options) = reply.get("configOptions").and_then(Value::as_array) {
            self.options = options.clone();
        }
        Ok(())
    }

    /// Puts the session on `model`, then on `effort` when the model offers it.
    pub(crate) fn choose(
        &mut self,
        model: &str,
        effort: &str,
        until: Instant,
        cancel: &Cancel,
    ) -> Result<(), AcpError> {
        let setting =
            self.setting("model").and_then(|o| o.get("id")).and_then(Value::as_str).unwrap_or("model").to_string();
        self.set(&setting, model, until, cancel)?;
        let thought = self.setting("thought_level").cloned();
        if let Some(thought) = thought
            && let Some(id) = thought.get("id").and_then(Value::as_str)
            && choices(&thought["options"]).iter().any(|(value, _)| value == effort)
        {
            self.set(id, effort, until, cancel)?;
        }
        Ok(())
    }

    /// Sends `text` and gathers the answer.
    pub(crate) fn prompt(&mut self, text: &str, until: Instant, cancel: &Cancel) -> Result<String, AcpError> {
        let mut answer = String::new();
        self.conn.call(
            "session/prompt",
            json!({"sessionId": self.id, "prompt": [{"type": "text", "text": text}]}),
            until,
            cancel,
            &mut |update| {
                if update.get("sessionUpdate").and_then(Value::as_str) == Some("agent_message_chunk")
                    && let Some(text) = update.get("content").and_then(|c| c.get("text")).and_then(Value::as_str)
                {
                    answer.push_str(text);
                }
            },
        )?;
        Ok(answer)
    }
}

/// A select setting's choices as (value, name), with grouped choices flattened.
fn choices(options: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for o in options.as_array().map(Vec::as_slice).unwrap_or_default() {
        if o.get("options").is_some() {
            out.extend(choices(&o["options"]));
        } else if let Some(value) = o.get("value").and_then(Value::as_str) {
            out.push((value.to_string(), o.get("name").and_then(Value::as_str).unwrap_or(value).to_string()));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_choices_are_flattened() {
        let options = json!([
            {"value": "auto", "name": "Auto"},
            {"group": "xAI", "options": [{"value": "grok-4.7", "name": "Grok 4.7"}]},
        ]);
        assert_eq!(
            choices(&options),
            [("auto".to_string(), "Auto".to_string()), ("grok-4.7".to_string(), "Grok 4.7".to_string())]
        );
    }
}
