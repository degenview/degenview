//! The user's own Claude Code, run as a subprocess: the command to start and the stream it speaks.
//!
//! Doji never reads Claude Code's credentials and never calls Anthropic with them. It starts the
//! `claude` the user installed and signed in, hands it a prompt, and reads what it prints. The tools
//! are ours: Claude Code's own are all switched off and DegenView's are given to it over MCP.
//!
//! This module only builds arguments and parses lines; starting the process is the app's.

use serde_json::{Value, json};

/// The environment variable that carries the MCP token, so it is never on a command line.
pub const TOKEN_ENV: &str = "DOJI_MCP_TOKEN";
/// The name of the MCP server in the configuration, which prefixes its tools (`mcp__doji__…`).
pub const SERVER_NAME: &str = "doji";
/// The oldest `claude` that knows every flag below: `--permission-prompts` is the newest of them.
pub const MIN_VERSION: (u32, u32, u32) = (2, 1, 259);

/// How to start one chat's process.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Launch {
    /// The address of the MCP endpoint, `http://127.0.0.1:<port>/mcp`.
    pub mcp_url: String,
    /// The model alias or name, or `None` for Claude Code's own choice.
    pub model: Option<String>,
    /// What Doji is told: appended to nothing, it replaces Claude Code's coding prompt.
    pub system_prompt: String,
}

impl Launch {
    /// The arguments after `claude`.
    pub fn args(&self) -> Vec<String> {
        let mut args: Vec<String> = [
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
            "--replay-user-messages",
            "--no-session-persistence",
            // None of Claude Code's own tools, no settings, hooks or skills of the user's, only the
            // MCP server named below, and nothing that would ask: a call not allowed is refused.
            "--restricted",
            "--disable-slash-commands",
            "--strict-mcp-config",
            "--permission-mode",
            "dontAsk",
            "--permission-prompts",
            "none",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        args.extend(["--tools".to_owned(), String::new()]);
        args.extend(["--mcp-config".to_owned(), self.mcp_config()]);
        args.extend([
            "--allowedTools".to_owned(),
            format!("mcp__{SERVER_NAME}__*"),
        ]);
        args.extend(["--system-prompt".to_owned(), self.system_prompt.clone()]);
        if let Some(model) = &self.model {
            args.extend(["--model".to_owned(), model.clone()]);
        }
        args
    }

    /// The MCP configuration, as the JSON `--mcp-config` takes. The token is a reference to the
    /// environment, which Claude Code expands.
    pub fn mcp_config(&self) -> String {
        json!({
            "mcpServers": {
                SERVER_NAME: {
                    "type": "http",
                    "url": self.mcp_url,
                    "headers": {"Authorization": format!("Bearer ${{{TOKEN_ENV}}}")},
                }
            }
        })
        .to_string()
    }
}

/// One line for the process's stdin: a user message.
pub fn user_line(text: &str) -> String {
    json!({"type": "user", "message": {"role": "user", "content": text}}).to_string()
}

/// A version such as `2.1.332 (Claude Code)` as numbers.
pub fn parse_version(output: &str) -> Option<(u32, u32, u32)> {
    let word = output.split_whitespace().next()?;
    let mut parts = word.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    Some((major, minor, patch))
}

pub fn version_is_supported(version: (u32, u32, u32)) -> bool {
    version >= MIN_VERSION
}

/// What `claude auth status` says, reduced to what Doji uses. Nothing else in that output (the
/// account's email, organisation or plan) is read or kept.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthStatus {
    pub logged_in: bool,
    /// The chat would be answered under the user's personal Claude subscription (Pro or Max): not
    /// by a cloud provider, not billed to an API key, and not under an organisation's account,
    /// which can be sent settings that reroute it. It does not say at which address; see the app's
    /// `route` module for that.
    pub subscription: bool,
}

pub fn parse_auth_status(output: &str) -> Option<AuthStatus> {
    let value: Value = serde_json::from_str(output.trim()).ok()?;
    let said = |key: &str| value.get(key).and_then(Value::as_str);
    Some(AuthStatus {
        logged_in: value.get("loggedIn")?.as_bool()?,
        // What an answer does not name is not assumed.
        subscription: said("apiProvider") == Some("firstParty")
            && matches!(said("authMethod"), Some("claude.ai" | "oauth_token"))
            && matches!(said("subscriptionType"), Some("pro" | "max")),
    })
}

/// What one line of the process's output means to Doji.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The process is up. `ready_mcp` says whether the `doji` server connected.
    Started { model: String, mcp_connected: bool },
    /// A piece of the reply.
    Text(String),
    /// A tool call began (its arguments are still arriving or complete).
    ToolStarted { id: String, name: String },
    /// A tool call finished, with its text.
    ToolDone {
        id: String,
        content: String,
        is_error: bool,
    },
    /// The turn ended.
    Done {
        /// The reply of the whole turn.
        text: String,
        is_error: bool,
        cost_usd: Option<f64>,
    },
    /// The service asked the process to wait and try again.
    Retrying { attempt: u32, message: String },
    /// A limit of the subscription: when it is lifted, in seconds since the epoch.
    LimitReached { resets_at: Option<i64> },
}

/// Reads the lines of one process, keeping what must be remembered between them.
#[derive(Debug, Default)]
pub struct Parser {
    /// The tool calls whose start was reported, so the closing `assistant` message does not repeat it.
    started: Vec<String>,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    /// The events of one line. A line that is not JSON, or an event Doji does not use, gives none.
    pub fn line(&mut self, line: &str) -> Vec<Event> {
        let line = line.trim();
        if line.is_empty() {
            return Vec::new();
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        match value.get("type").and_then(Value::as_str) {
            Some("system") => self.system(&value),
            Some("stream_event") => self.stream(&value),
            Some("assistant") => self.assistant(&value),
            Some("user") => self.user(&value),
            Some("result") => self.result(&value),
            Some("rate_limit_event") => Self::rate_limit(&value),
            _ => Vec::new(),
        }
    }

    fn system(&mut self, value: &Value) -> Vec<Event> {
        match value.get("subtype").and_then(Value::as_str) {
            Some("init") => {
                let connected = value
                    .get("mcp_servers")
                    .and_then(Value::as_array)
                    .is_some_and(|servers| {
                        servers.iter().any(|s| {
                            s.get("name").and_then(Value::as_str) == Some(SERVER_NAME)
                                && s.get("status").and_then(Value::as_str) == Some("connected")
                        })
                    });
                vec![Event::Started {
                    model: str_of(value, "model"),
                    mcp_connected: connected,
                }]
            }
            Some("api_retry") => vec![Event::Retrying {
                attempt: value
                    .get("attempt")
                    .and_then(Value::as_u64)
                    .and_then(|n| u32::try_from(n).ok())
                    .unwrap_or(1),
                message: ["error", "message"]
                    .iter()
                    .find_map(|k| value.get(*k).and_then(Value::as_str))
                    .unwrap_or_default()
                    .to_owned(),
            }],
            _ => Vec::new(),
        }
    }

    fn stream(&mut self, value: &Value) -> Vec<Event> {
        let Some(event) = value.get("event") else {
            return Vec::new();
        };
        // A sub-agent's stream is not Doji's.
        if !value.get("parent_tool_use_id").is_none_or(Value::is_null) {
            return Vec::new();
        }
        match event.get("type").and_then(Value::as_str) {
            Some("content_block_delta") => {
                let delta = &event["delta"];
                if delta.get("type").and_then(Value::as_str) == Some("text_delta") {
                    let text = str_of(delta, "text");
                    if !text.is_empty() {
                        return vec![Event::Text(text)];
                    }
                }
                Vec::new()
            }
            Some("content_block_start") => {
                let block = &event["content_block"];
                if block.get("type").and_then(Value::as_str) == Some("tool_use") {
                    return self.tool_started(block);
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    fn tool_started(&mut self, block: &Value) -> Vec<Event> {
        let id = str_of(block, "id");
        if id.is_empty() || self.started.contains(&id) {
            return Vec::new();
        }
        self.started.push(id.clone());
        vec![Event::ToolStarted {
            id,
            name: unprefixed(&str_of(block, "name")),
        }]
    }

    /// The complete message. Its text was already streamed; its tool calls may not have been (a
    /// process that does not stream partial messages), so a call not seen yet is reported here.
    fn assistant(&mut self, value: &Value) -> Vec<Event> {
        if !value.get("parent_tool_use_id").is_none_or(Value::is_null) {
            return Vec::new();
        }
        let Some(blocks) = value["message"]["content"].as_array() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for block in blocks {
            if block.get("type").and_then(Value::as_str) == Some("tool_use") {
                out.extend(self.tool_started(block));
            }
        }
        out
    }

    fn user(&mut self, value: &Value) -> Vec<Event> {
        // Our own message echoed back (`--replay-user-messages`) is not an event.
        if value.get("isReplay").and_then(Value::as_bool) == Some(true) {
            return Vec::new();
        }
        let Some(blocks) = value["message"]["content"].as_array() else {
            return Vec::new();
        };
        blocks
            .iter()
            .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
            .map(|b| Event::ToolDone {
                id: str_of(b, "tool_use_id"),
                content: tool_result_text(&b["content"]),
                is_error: b.get("is_error").and_then(Value::as_bool).unwrap_or(false),
            })
            .collect()
    }

    fn result(&mut self, value: &Value) -> Vec<Event> {
        self.started.clear();
        vec![Event::Done {
            text: str_of(value, "result"),
            is_error: value
                .get("is_error")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || value.get("subtype").and_then(Value::as_str) != Some("success"),
            cost_usd: value.get("total_cost_usd").and_then(Value::as_f64),
        }]
    }

    fn rate_limit(value: &Value) -> Vec<Event> {
        let info = &value["rate_limit_info"];
        match info.get("status").and_then(Value::as_str) {
            Some("rejected") => vec![Event::LimitReached {
                resets_at: info.get("resetsAt").and_then(Value::as_i64),
            }],
            _ => Vec::new(),
        }
    }
}

fn str_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// `mcp__doji__degenview_list_charts` as `degenview_list_charts`.
fn unprefixed(name: &str) -> String {
    name.strip_prefix(&format!("mcp__{SERVER_NAME}__"))
        .unwrap_or(name)
        .to_owned()
}

/// A tool result's content: a string, or a list of blocks of which the text ones are kept.
fn tool_result_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests;
