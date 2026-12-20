use super::*;

fn events(fixture: &str) -> Vec<Event> {
    let mut parser = Parser::new();
    fixture.lines().flat_map(|line| parser.line(line)).collect()
}

const TEXT: &str = include_str!("../../tests/fixtures/text_turn.jsonl");
const TOOL: &str = include_str!("../../tests/fixtures/tool_turn.jsonl");
const ERRORS: &str = include_str!("../../tests/fixtures/tool_error_turn.jsonl");

#[test]
fn a_recorded_text_turn_streams_its_words_and_ends() {
    let all = events(TEXT);
    assert!(matches!(
        &all[0],
        Event::Started { model, .. } if model.starts_with("claude-")
    ));
    let streamed: String = all
        .iter()
        .filter_map(|e| match e {
            Event::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(streamed, "Hi there friend");
    let Some(Event::Done { text, is_error, .. }) = all.last() else {
        panic!("no end");
    };
    assert_eq!(text, "Hi there friend");
    assert!(!is_error);
    // Our own message echoed back is not an event.
    assert_eq!(
        all.iter().filter(|e| matches!(e, Event::Text(_))).count(),
        3
    );
}

#[test]
fn a_tool_turn_reports_the_call_once_and_its_answer() {
    let all = events(TOOL);
    let started: Vec<_> = all
        .iter()
        .filter(|e| matches!(e, Event::ToolStarted { .. }))
        .collect();
    assert_eq!(started.len(), 1, "the closing message must not repeat it");
    assert_eq!(
        started[0],
        &Event::ToolStarted {
            id: "toolu_01".to_owned(),
            name: "degenview_list_charts".to_owned()
        }
    );
    let done = all
        .iter()
        .find_map(|e| match e {
            Event::ToolDone {
                id,
                content,
                is_error,
            } => Some((id, content, is_error)),
            _ => None,
        })
        .unwrap();
    assert_eq!(done.0, "toolu_01");
    assert!(done.1.contains("BTCUSDT"));
    assert!(!done.2);
    assert!(matches!(
        &all[0],
        Event::Started {
            mcp_connected: true,
            ..
        }
    ));
}

#[test]
fn the_order_is_text_then_call_then_answer_then_text() {
    let kinds: Vec<&str> = events(TOOL)
        .iter()
        .map(|e| match e {
            Event::Started { .. } => "started",
            Event::Text(_) => "text",
            Event::ToolStarted { .. } => "call",
            Event::ToolDone { .. } => "answer",
            Event::Done { .. } => "done",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["started", "text", "call", "answer", "text", "done"]);
}

#[test]
fn a_call_only_the_closing_message_shows_is_still_reported() {
    let line = r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"t9","name":"mcp__doji__degenview_get_quotes","input":{}}]}}"#;
    let mut parser = Parser::new();
    assert_eq!(
        parser.line(line),
        vec![Event::ToolStarted {
            id: "t9".to_owned(),
            name: "degenview_get_quotes".to_owned()
        }]
    );
    assert!(parser.line(line).is_empty());
}

#[test]
fn errors_retries_and_limits_are_events() {
    let all = events(ERRORS);
    assert!(all.contains(&Event::ToolDone {
        id: "toolu_02".to_owned(),
        content: "PERMISSION_DENIED: turn on drawings.write".to_owned(),
        is_error: true
    }));
    assert!(all.contains(&Event::Retrying {
        attempt: 2,
        message: "overloaded".to_owned()
    }));
    assert!(all.contains(&Event::LimitReached {
        resets_at: Some(1_797_518_400)
    }));
    assert!(matches!(
        all.last(),
        Some(Event::Done { is_error: true, .. })
    ));
}

#[test]
fn an_allowed_rate_limit_is_not_an_event() {
    let line = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed"}}"#;
    assert!(Parser::new().line(line).is_empty());
}

#[test]
fn a_sub_agent_stream_is_not_ours() {
    let line = r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"x"}},"parent_tool_use_id":"toolu_77"}"#;
    assert!(Parser::new().line(line).is_empty());
}

#[test]
fn noise_and_unknown_events_are_ignored() {
    let mut parser = Parser::new();
    for line in [
        "",
        "   ",
        "not json at all",
        "{\"type\":\"something_new\"}",
        "{\"type\":\"system\",\"subtype\":\"hook_started\"}",
        "{\"no_type\":1}",
        "[1,2,3]",
    ] {
        assert!(parser.line(line).is_empty(), "{line}");
    }
}

#[test]
fn the_server_not_connecting_is_reported_at_start() {
    let line = r#"{"type":"system","subtype":"init","model":"m","mcp_servers":[{"name":"doji","status":"failed"}]}"#;
    assert_eq!(
        Parser::new().line(line),
        vec![Event::Started {
            model: "m".to_owned(),
            mcp_connected: false
        }]
    );
}

fn launch() -> Launch {
    Launch {
        mcp_url: "http://127.0.0.1:5555/mcp".to_owned(),
        model: Some("sonnet".to_owned()),
        system_prompt: "You are Doji.".to_owned(),
    }
}

fn value_after<'a>(args: &'a [String], flag: &str) -> &'a str {
    let at = args.iter().position(|a| a == flag).unwrap();
    &args[at + 1]
}

#[test]
fn the_command_switches_off_every_tool_of_claude_code_and_asks_nothing() {
    let args = launch().args();
    assert_eq!(value_after(&args, "--tools"), "");
    assert_eq!(value_after(&args, "--permission-mode"), "dontAsk");
    assert_eq!(value_after(&args, "--permission-prompts"), "none");
    assert_eq!(value_after(&args, "--allowedTools"), "mcp__doji__*");
    assert_eq!(value_after(&args, "--model"), "sonnet");
    assert_eq!(value_after(&args, "--system-prompt"), "You are Doji.");
    for flag in [
        "--restricted",
        "--strict-mcp-config",
        "--no-session-persistence",
        "--disable-slash-commands",
        "--include-partial-messages",
    ] {
        assert!(args.iter().any(|a| a == flag), "{flag}");
    }
    // Never the flags that would hand it more.
    assert!(!args.iter().any(|a| a.contains("bypass")));
    assert!(!args.iter().any(|a| a == "--dangerously-skip-permissions"));
}

#[test]
fn without_a_model_claude_code_chooses() {
    let mut launch = launch();
    launch.model = None;
    assert!(!launch.args().iter().any(|a| a == "--model"));
}

#[test]
fn the_token_is_a_reference_never_a_value() {
    let launch = launch();
    let config = launch.mcp_config();
    assert!(config.contains("Bearer ${DOJI_MCP_TOKEN}"));
    let value: Value = serde_json::from_str(&config).unwrap();
    assert_eq!(value["mcpServers"]["doji"]["type"], "http");
    assert_eq!(
        value["mcpServers"]["doji"]["url"],
        "http://127.0.0.1:5555/mcp"
    );
}

#[test]
fn a_user_message_is_one_line_of_json() {
    let line = user_line("what is\n\"open\"?");
    assert!(!line.contains('\n'));
    let value: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(value["type"], "user");
    assert_eq!(value["message"]["content"], "what is\n\"open\"?");
}

#[test]
fn the_version_gate() {
    assert_eq!(parse_version("2.1.332 (Claude Code)\n"), Some((2, 1, 332)));
    assert_eq!(parse_version("garbage"), None);
    assert!(version_is_supported((2, 1, 332)));
    // `--permission-prompts` came with 2.1.259.
    assert!(version_is_supported((2, 1, 259)));
    assert!(!version_is_supported((2, 1, 258)));
    assert!(!version_is_supported((1, 9, 999)));
    assert!(version_is_supported((3, 0, 0)));
}

#[test]
fn auth_status_says_whether_the_subscription_answers() {
    let plan = |provider: &str, method: &str, plan: &str| {
        let output = format!(
            r#"{{"loggedIn":true,"authMethod":"{method}","apiProvider":"{provider}","subscriptionType":"{plan}","email":"a@b.c"}}"#
        );
        parse_auth_status(&output).map(|status| (status.logged_in, status.subscription))
    };
    let read = |provider: &str, method: &str| plan(provider, method, "max");
    assert_eq!(plan("firstParty", "claude.ai", "pro"), Some((true, true)));
    // An organisation's account can be sent settings that reroute it.
    for other in ["team", "enterprise", ""] {
        assert_eq!(plan("firstParty", "claude.ai", other), Some((true, false)));
    }
    assert_eq!(read("firstParty", "claude.ai"), Some((true, true)));
    assert_eq!(read("firstParty", "oauth_token"), Some((true, true)));
    assert_eq!(read("firstParty", "api_key"), Some((true, false)));
    assert_eq!(read("bedrock", "third_party"), Some((true, false)));
    // What is not named is not assumed.
    assert_eq!(
        parse_auth_status(r#"{"loggedIn":true}"#),
        Some(AuthStatus {
            logged_in: true,
            subscription: false
        })
    );
    assert_eq!(parse_auth_status("Not logged in"), None);
}
