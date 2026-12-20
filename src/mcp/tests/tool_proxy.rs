//! The private door Claude Code uses: only with its token, serving exactly the host's tools, and a
//! call that ends early (the client hangs up) cancels what the host was doing.

use super::{call, rpc};
use crate::mcp::tool_proxy::ToolProxy;
use degenview_doji::agent::{ToolHost, ToolOutcome, ToolSpec};
use degenview_doji::chat::ToolCall;
use serde_json::json;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// A host with one tool that echoes its input, and remembers what it was asked.
struct Echo {
    seen: Mutex<Vec<ToolCall>>,
}

impl ToolHost for Echo {
    fn specs(&self) -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "echo".to_owned(),
            description: "Says it back".to_owned(),
            input_schema: json!({"type": "object", "properties": {"text": {"type": "string"}}}),
        }]
    }

    fn run(&self, call: &ToolCall, _cancel: &AtomicBool) -> ToolOutcome {
        self.seen.lock().unwrap().push(call.clone());
        if call.input["text"] == "fail" {
            return ToolOutcome::error("it failed");
        }
        ToolOutcome {
            content: format!("heard {}", call.input["text"].as_str().unwrap_or_default()),
            images: Vec::new(),
            is_error: false,
        }
    }
}

fn start() -> (ToolProxy, Arc<Echo>) {
    let host = Arc::new(Echo {
        seen: Mutex::new(Vec::new()),
    });
    let proxy = ToolProxy::start(host.clone()).expect("the proxy starts");
    (proxy, host)
}

#[test]
fn nothing_is_answered_without_the_token() {
    let (proxy, host) = start();
    let url = proxy.url();
    assert!(url.starts_with("http://127.0.0.1:"), "{url}");
    for token in [None, Some("wrong"), Some("")] {
        let reply = rpc(&url, token, "tools/list", json!({}));
        assert_eq!(reply.status, 401, "{token:?}: {}", reply.body);
    }
    assert!(host.seen.lock().unwrap().is_empty());
}

#[test]
fn it_lists_the_hosts_tools_and_runs_them() {
    let (proxy, host) = start();
    let url = proxy.url();
    let listed = rpc(&url, Some(proxy.token()), "tools/list", json!({}));
    assert_eq!(listed.status, 200, "{}", listed.body);
    let tools = listed.json()["result"]["tools"].as_array().unwrap().clone();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "echo");
    assert_eq!(tools[0]["inputSchema"]["type"], "object");

    let result = call(&url, proxy.token(), "echo", json!({"text": "hi"}));
    assert_eq!(result["isError"], json!(false));
    assert_eq!(result["content"][0]["text"], "heard hi");
    let seen = host.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].name, "echo");
    assert_eq!(seen[0].input, json!({"text": "hi"}));
}

#[test]
fn a_failed_tool_is_an_error_result_the_model_can_read() {
    let (proxy, _host) = start();
    let result = call(&proxy.url(), proxy.token(), "echo", json!({"text": "fail"}));
    assert_eq!(result["isError"], json!(true));
    assert_eq!(result["content"][0]["text"], "it failed");
}

#[test]
fn another_hosts_header_is_refused() {
    let (proxy, _host) = start();
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}});
    let reply = super::post(
        &proxy.url(),
        Some(proxy.token()),
        &[
            ("Host", "evil.example"),
            ("MCP-Protocol-Version", "2025-06-18"),
        ],
        &body.to_string(),
    );
    assert_ne!(reply.status, 200, "{}", reply.body);
}

#[test]
fn each_proxy_has_its_own_port_and_token_and_closing_it_frees_both() {
    let (first, _a) = start();
    let (second, _b) = start();
    assert_ne!(first.url(), second.url());
    assert_ne!(first.token(), second.token());
    // One's token opens nothing on the other.
    let reply = rpc(&second.url(), Some(first.token()), "tools/list", json!({}));
    assert_eq!(reply.status, 401);
    let url = first.url();
    drop(first);
    let reply = rpc(&url, Some("anything"), "tools/list", json!({}));
    assert_eq!(reply.status, 0, "{}", reply.body);
}

/// Against the real, signed-in Claude Code on this Mac: it reaches the proxy with the token from its
/// environment, sees the tool by its prefixed name, and calls it. Run with
/// `cargo test -p degenview --lib mcp::tests::tool_proxy::live -- --ignored --nocapture`.
#[test]
#[ignore = "runs the installed Claude Code, which uses the user's subscription"]
fn live_claude_code_calls_a_tool_through_the_proxy() {
    use crate::service::doji::claude::{self, Chat, Start, Status};
    use degenview_doji::agent::Progress;

    let Status::Ready { path, .. } = claude::probe() else {
        panic!("Claude Code is not installed and signed in");
    };
    let (proxy, host) = start();
    let mut chat = Chat::start(&Start {
        path,
        mcp_url: proxy.url(),
        token: proxy.token().to_owned(),
        system_prompt: "You are a test. Use your tools when asked.".to_owned(),
        model: "haiku".to_owned(),
        dir: claude::scratch_dir().expect("scratch folder"),
    })
    .expect("starts");
    let mut seen = Vec::new();
    let ended = chat
        .turn(
            "Call the echo tool with text \"ping\" and then tell me what it answered.",
            &AtomicBool::new(false),
            &mut |piece| seen.push(piece),
        )
        .expect("a turn");
    println!("{ended:?}\n{seen:#?}");
    assert!(
        seen.iter()
            .any(|p| matches!(p, Progress::ToolStarted { name, .. } if name.contains("echo"))),
        "{seen:?}"
    );
    assert_eq!(host.seen.lock().unwrap()[0].input, json!({"text": "ping"}));
    assert!(
        ended.text.to_lowercase().contains("heard ping"),
        "{ended:?}"
    );
}
