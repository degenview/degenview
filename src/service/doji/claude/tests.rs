use super::*;
use std::os::unix::fs::PermissionsExt;

/// A stand-in for `claude`: a script that reads one line of input, then prints `lines`.
fn fake(name: &str, lines: &[&str]) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("doji-claude-test-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("claude");
    let mut script = String::from("#!/bin/sh\nread first\n");
    for line in lines {
        script.push_str(&format!("printf '%s\\n' '{line}'\n"));
    }
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    (path, dir)
}

fn start(path: PathBuf, dir: PathBuf) -> Chat {
    Chat::start(&Start {
        path,
        mcp_url: "http://127.0.0.1:1/mcp".to_owned(),
        token: "t".to_owned(),
        system_prompt: "p".to_owned(),
        model: String::new(),
        dir,
    })
    .unwrap()
}

const INIT: &str = r#"{"type":"system","subtype":"init","model":"m","mcp_servers":[{"name":"doji","status":"connected"}]}"#;

fn run(chat: &mut Chat) -> (Result<Ended, ModelError>, Vec<Progress>) {
    let mut seen = Vec::new();
    let result = chat.turn("hello", &AtomicBool::new(false), &mut |piece| {
        seen.push(piece)
    });
    (result, seen)
}

#[test]
fn a_turn_streams_its_text_and_ends_with_the_result() {
    let delta = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}"#;
    let done = r#"{"type":"result","subtype":"success","is_error":false,"result":"Hi there"}"#;
    let (path, dir) = fake("text", &[INIT, delta, done]);
    let mut chat = start(path, dir);
    let (result, seen) = run(&mut chat);
    assert_eq!(result.unwrap().text, "Hi there");
    assert_eq!(seen, [Progress::Text("Hi".to_owned())]);
}

#[test]
fn a_tool_call_closes_what_was_said_before_it() {
    let said = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Looking"}}}"#;
    let start_call = r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","id":"t1","name":"mcp__doji__degenview_list_charts"}}}"#;
    let finished = r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"[]","is_error":false}]}}"#;
    let done = r#"{"type":"result","subtype":"success","is_error":false,"result":"Done"}"#;
    let (path, dir) = fake("tool", &[INIT, said, start_call, finished, done]);
    let mut chat = start(path, dir);
    let (result, seen) = run(&mut chat);
    assert_eq!(result.unwrap().text, "Done");
    assert_eq!(seen[1], Progress::Said("Looking".to_owned()));
    assert!(matches!(&seen[2], Progress::ToolStarted { id, name, .. }
        if id == "t1" && name == "degenview_list_charts"));
    assert!(matches!(&seen[3], Progress::ToolDone { id, ok: true, .. } if id == "t1"));
}

#[test]
fn a_process_that_never_reached_the_tools_is_an_error() {
    let init = r#"{"type":"system","subtype":"init","model":"m","mcp_servers":[{"name":"doji","status":"failed"}]}"#;
    let (path, dir) = fake("nomcp", &[init]);
    let mut chat = start(path, dir);
    let (result, _) = run(&mut chat);
    let Err(ModelError::Failed(message)) = result else {
        panic!("{result:?}");
    };
    assert!(
        message.contains("could not reach Doji's tools"),
        "{message}"
    );
}

#[test]
fn a_process_that_ends_early_says_so() {
    let (path, dir) = fake("early", &[]);
    let mut chat = start(path, dir);
    let (result, _) = run(&mut chat);
    assert!(matches!(result, Err(ModelError::Failed(_))), "{result:?}");
}

#[test]
fn an_error_result_is_the_models_words() {
    let done = r#"{"type":"result","subtype":"error","is_error":true,"result":"Credit balance is too low"}"#;
    let (path, dir) = fake("error", &[INIT, done]);
    let mut chat = start(path, dir);
    let (result, _) = run(&mut chat);
    assert_eq!(
        result,
        Err(ModelError::Failed("Credit balance is too low".to_owned()))
    );
}

#[test]
fn stopping_kills_the_process() {
    let dir = std::env::temp_dir().join(format!("doji-claude-test-stop-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("claude");
    std::fs::write(&path, "#!/bin/sh\nread first\nsleep 30\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut chat = start(path, dir);
    let cancel = AtomicBool::new(true);
    let result = chat.turn("hello", &cancel, &mut |_| {});
    assert_eq!(result, Err(ModelError::Cancelled));
    assert!(!chat.alive());
}

#[test]
fn stopping_is_heard_while_the_process_is_not_reading() {
    let dir = std::env::temp_dir().join(format!("doji-claude-test-deaf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("claude");
    std::fs::write(&path, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut chat = start(path, dir);
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        flag.store(true, Ordering::Relaxed);
    });
    let began = Instant::now();
    // More than a pipe holds.
    let result = chat.turn(&"x".repeat(1_000_000), &cancel, &mut |_| {});
    assert_eq!(result, Err(ModelError::Cancelled));
    assert!(began.elapsed() < Duration::from_secs(5));
    assert!(!chat.alive());
}

#[test]
#[ignore = "runs the installed Claude Code"]
fn live_probe_finds_the_installed_claude() {
    let status = probe();
    println!("{status:?}");
    assert!(matches!(status, Status::Ready { .. }), "{status:?}");
}
