//! The user's own Claude Code as a way to reach a model: found on this Mac, checked, and run as a
//! child process for the length of one chat.
//!
//! Doji starts the `claude` the user installed and signed in. It never reads, copies or stores
//! that sign-in: `claude auth status` is read for how it would answer (`loggedIn`, `authMethod`,
//! `apiProvider`, `subscriptionType`), and what is sent to Anthropic is sent by Claude Code itself, under the user's own
//! subscription. A chat goes there and nowhere else ([`route`]). Claude Code's own
//! tools are switched off ([`degenview_doji::claude::Launch::args`]); the tools it uses are
//! Doji's, over a private loopback address ([`crate::mcp::tool_proxy`]).

mod route;

use degenview_doji::agent::{Ended, ModelError, Progress};
use degenview_doji::claude::{
    self as stream, AuthStatus, Event, Launch, Parser, TOKEN_ENV, parse_auth_status, parse_version,
    version_is_supported,
};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a look at the installation stays good.
const PROBE_LIFETIME: Duration = Duration::from_secs(30);
/// How long `claude --version`, `claude auth status` and the search of the login shell may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(12);
/// How long a tool may run before Claude Code gives up on it. It covers the user's answer to a
/// question Doji asked (the app waits up to two minutes for it, a few times over).
const TOOL_TIMEOUT_MS: &str = "600000";
/// How often a turn looks at its cancel flag.
const POLL: Duration = Duration::from_millis(100);
/// How much of the process's own complaints is kept to explain a failure.
const STDERR_KEPT: usize = 4096;

/// What is known of Claude Code on this Mac.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Status {
    /// Not looked at yet.
    Checking,
    /// This build cannot run it (a sandbox, or a system it was not written for).
    Unavailable,
    /// No `claude` was found.
    Missing,
    /// It is older than the flags Doji uses need.
    TooOld((u32, u32, u32)),
    /// It is installed but not signed in.
    SignedOut,
    /// It is not set up to answer straight through a personal Claude subscription: a cloud
    /// provider, a gateway, an API key, or an organisation's account.
    OtherRoute,
    Ready {
        path: PathBuf,
        version: (u32, u32, u32),
    },
}

struct Probe {
    status: Status,
    at: Option<Instant>,
    running: bool,
}

static PROBE: Mutex<Probe> = Mutex::new(Probe {
    status: Status::Checking,
    at: None,
    running: false,
});

/// What is known now. A look at the installation runs the program, so it runs on a thread of its
/// own and this answers with the last result (or [`Status::Checking`] the first time).
pub fn status() -> Status {
    // Known without looking, so it is never offered first and taken back a moment later.
    if !offered() {
        return Status::Unavailable;
    }
    let Ok(mut probe) = PROBE.lock() else {
        return Status::Checking;
    };
    let stale = probe.at.is_none_or(|at| at.elapsed() > PROBE_LIFETIME);
    if stale && !probe.running {
        probe.running = true;
        let spawned = std::thread::Builder::new()
            .name("doji-claude-probe".into())
            .spawn(|| {
                let found = self::probe();
                if let Ok(mut probe) = PROBE.lock() {
                    probe.status = found;
                    probe.at = Some(Instant::now());
                    probe.running = false;
                }
            });
        if spawned.is_err() {
            probe.running = false;
        }
    }
    probe.status.clone()
}

/// Looks again now, whatever is remembered, and keeps the answer for [`status`]. Waits for the
/// programs it runs.
pub fn refresh() -> Status {
    let found = probe();
    if let Ok(mut known) = PROBE.lock() {
        known.status = found.clone();
        known.at = Some(Instant::now());
    }
    found
}

/// Whether this build can run Claude Code at all: a sandbox cannot reach the user's, and it was not
/// written for Windows.
fn offered() -> bool {
    !(crate::service::system::sandbox::is_flatpak() || cfg!(windows))
}

/// Looks at the installation, waiting for the programs it runs.
pub fn probe() -> Status {
    if !offered() {
        return Status::Unavailable;
    }
    let Some(path) = find() else {
        return Status::Missing;
    };
    let Some(version) = output(&path, &["--version"]).and_then(|text| parse_version(&text)) else {
        return Status::Missing;
    };
    if !version_is_supported(version) {
        return Status::TooOld(version);
    }
    if route::managed_settings_reroute() {
        return Status::OtherRoute;
    }
    // Asked as a chat is started: without the user's settings files (`--restricted`) and without
    // the variables that would point it elsewhere.
    let asked = output(&path, &["--restricted", "auth", "status"]);
    match asked.and_then(|text| parse_auth_status(&text)) {
        Some(AuthStatus {
            logged_in: true,
            subscription: true,
        }) => Status::Ready { path, version },
        Some(AuthStatus {
            logged_in: true, ..
        }) => Status::OtherRoute,
        _ => Status::SignedOut,
    }
}

/// Where the user's `claude` is: the places it installs itself, then wherever a login shell finds it
/// (an app started from the Dock has not read the shell's startup files).
fn find() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut known: Vec<PathBuf> = Vec::new();
    if let Some(home) = &home {
        for dir in [".local/bin", ".claude/local", ".npm-global/bin", ".bun/bin"] {
            known.push(home.join(dir).join("claude"));
        }
    }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
        known.push(Path::new(dir).join("claude"));
    }
    if let Some(found) = known.into_iter().find(|path| path.is_file()) {
        return Some(found);
    }
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.is_empty())?;
    let mut command = Command::new(shell);
    command.args(["-lc", "command -v claude"]);
    let text = run_with_timeout(command, PROBE_TIMEOUT)?;
    let path = PathBuf::from(text.lines().last()?.trim());
    path.is_absolute()
        .then_some(path)
        .filter(|path| path.is_file())
}

fn output(program: &Path, args: &[&str]) -> Option<String> {
    run_with_timeout(claude_command(program, args), PROBE_TIMEOUT)
}

/// A `claude` to run, in the environment every one of ours gets.
fn claude_command<A: AsRef<std::ffi::OsStr>>(program: &Path, args: &[A]) -> Command {
    let mut command = Command::new(program);
    command.args(args).env("PATH", child_path(program));
    for (name, _) in std::env::vars_os() {
        if route::is_withheld(&name.to_string_lossy()) {
            command.env_remove(name);
        }
    }
    command
}

/// Runs `command` and returns what it printed if it ended well within `limit`.
fn run_with_timeout(mut command: Command, limit: Duration) -> Option<String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let until = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let text = reader.join().ok()?;
                return status.success().then_some(text);
            }
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// The `PATH` of a `claude` we start: where it lives (a script installed with npm finds its `node`
/// beside it), the usual places, then ours.
fn child_path(program: &Path) -> std::ffi::OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(dir) = program.parent() {
        dirs.push(dir.to_path_buf());
    }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        dirs.push(PathBuf::from(dir));
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// Everything a chat's process needs.
pub struct Start {
    pub path: PathBuf,
    /// The private MCP address and its token.
    pub mcp_url: String,
    pub token: String,
    /// Doji's instructions, which replace Claude Code's own.
    pub system_prompt: String,
    /// A model alias or name; empty is Claude Code's own choice.
    pub model: String,
    /// The folder it runs in ([`scratch_dir`]).
    pub dir: PathBuf,
}

enum Line {
    Out(String),
    Closed,
}

/// One chat's `claude` process, kept for as long as the chat goes on so a follow-up costs no start.
pub struct Chat {
    child: Child,
    /// Lines for the process, written by a thread of its own: a process that is not reading must
    /// not hold up the turn, which has to hear Stop.
    stdin: Sender<String>,
    lines: Receiver<Line>,
    parser: Parser,
    stderr: Arc<Mutex<String>>,
    /// The process has said it is up (and whether it reached Doji's tools).
    started: bool,
}

impl Chat {
    pub fn start(start: &Start) -> Result<Self, String> {
        let launch = Launch {
            mcp_url: start.mcp_url.clone(),
            model: Some(start.model.clone()).filter(|model| !model.trim().is_empty()),
            system_prompt: start.system_prompt.clone(),
        };
        let mut command = claude_command(&start.path, &launch.args());
        command
            .current_dir(&start.dir)
            .env(TOKEN_ENV, &start.token)
            .env("MCP_TOOL_TIMEOUT", TOOL_TIMEOUT_MS);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("Could not start Claude Code: {error}"))?;
        let (Some(mut input), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            return Err("Could not talk to Claude Code.".to_owned());
        };
        let (stdin, outgoing) = channel::<String>();
        std::thread::Builder::new()
            .name("doji-claude-in".into())
            .spawn(move || {
                // Ends when the chat is dropped, or with the process: killing it closes the pipe.
                for line in outgoing {
                    if writeln!(input, "{line}")
                        .and_then(|()| input.flush())
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .map_err(|error| format!("Could not talk to Claude Code: {error}"))?;
        let (sender, lines) = channel();
        std::thread::Builder::new()
            .name("doji-claude-out".into())
            .spawn(move || {
                for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                    if sender.send(Line::Out(line)).is_err() {
                        break;
                    }
                }
                let _ = sender.send(Line::Closed);
            })
            .map_err(|error| format!("Could not read Claude Code: {error}"))?;
        let kept = Arc::new(Mutex::new(String::new()));
        let sink = kept.clone();
        let _ = std::thread::Builder::new()
            .name("doji-claude-err".into())
            .spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    if let Ok(mut text) = sink.lock() {
                        text.push_str(&line);
                        text.push('\n');
                        let over = text.len().saturating_sub(STDERR_KEPT);
                        if over > 0 {
                            let cut = (over..text.len())
                                .find(|at| text.is_char_boundary(*at))
                                .unwrap_or(text.len());
                            text.drain(..cut);
                        }
                    }
                }
            });
        Ok(Self {
            child,
            stdin,
            lines,
            parser: Parser::new(),
            stderr: kept,
            started: false,
        })
    }

    /// Whether the process is still running.
    #[cfg(test)]
    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Sends one user message and follows the process until its turn ends. A chat that returns an
    /// error is over: the caller drops it and starts another.
    pub fn turn(
        &mut self,
        text: &str,
        cancel: &AtomicBool,
        emit: &mut dyn FnMut(Progress),
    ) -> Result<Ended, ModelError> {
        if self.stdin.send(stream::user_line(text)).is_err() {
            return Err(ModelError::Failed(self.explain("Claude Code stopped.")));
        }
        // What the model has said since its last tool call, and the names of the calls in flight.
        let mut said = String::new();
        let mut names: HashMap<String, String> = HashMap::new();
        loop {
            if cancel.load(Ordering::Relaxed) {
                self.kill();
                return Err(ModelError::Cancelled);
            }
            let line = match self.lines.recv_timeout(POLL) {
                Ok(Line::Out(line)) => line,
                Ok(Line::Closed) | Err(RecvTimeoutError::Disconnected) => {
                    return Err(ModelError::Failed(self.explain("Claude Code stopped.")));
                }
                Err(RecvTimeoutError::Timeout) => continue,
            };
            for event in self.parser.line(&line) {
                match event {
                    Event::Started { mcp_connected, .. } => {
                        self.started = true;
                        if !mcp_connected {
                            self.kill();
                            return Err(ModelError::Failed(
                                self.explain("Claude Code could not reach Doji's tools."),
                            ));
                        }
                    }
                    Event::Text(piece) => {
                        said.push_str(&piece);
                        emit(Progress::Text(piece));
                    }
                    Event::ToolStarted { id, name } => {
                        if !said.trim().is_empty() {
                            emit(Progress::Said(std::mem::take(&mut said)));
                        }
                        said.clear();
                        names.insert(id.clone(), name.clone());
                        emit(Progress::ToolStarted {
                            id,
                            name,
                            input: String::new(),
                        });
                    }
                    Event::ToolDone {
                        id,
                        content,
                        is_error,
                    } => {
                        let name = names.remove(&id).unwrap_or_default();
                        emit(Progress::ToolDone {
                            id,
                            name,
                            ok: !is_error,
                            content,
                            images: 0,
                        });
                    }
                    Event::Retrying { .. } => {}
                    Event::LimitReached { .. } => {
                        return Err(ModelError::Failed(
                            "Your Claude subscription's limit is reached for now.".to_owned(),
                        ));
                    }
                    Event::Done { text, is_error, .. } => {
                        let reply = if text.trim().is_empty() { said } else { text };
                        if is_error {
                            return Err(ModelError::Failed(if reply.trim().is_empty() {
                                self.explain("Claude Code could not answer.")
                            } else {
                                reply
                            }));
                        }
                        return Ok(Ended {
                            text: reply,
                            truncated: false,
                            limit: None,
                        });
                    }
                }
            }
        }
    }

    /// `fallback`, or what the process complained of when it has.
    fn explain(&mut self, fallback: &str) -> String {
        let _ = self.child.try_wait();
        let complaint = self
            .stderr
            .lock()
            .map(|text| text.trim().to_owned())
            .unwrap_or_default();
        if complaint.is_empty() {
            fallback.to_owned()
        } else {
            format!("{fallback} {complaint}")
        }
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.kill();
    }
}

/// The folder Claude Code runs in: empty, ours, so it reads no project and writes nothing into one.
pub fn scratch_dir() -> Option<PathBuf> {
    let dir = crate::paths::cache_dir()?.join("doji-claude");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

// The tests run stand-in `claude` shell scripts; Claude Code is not offered on Windows.
#[cfg(all(test, unix))]
mod tests;
