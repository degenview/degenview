//! The assistant answering through the user's own Claude Code instead of an API key.
//!
//! Claude Code runs its own loop and reaches the tools over a private address
//! ([`crate::mcp::tool_proxy`]). The tools are the same [`ToolBox`] the API loop uses, on the same
//! draft, so a change is still only a proposal. The loop's limits hold here too: a plan ends the
//! request, and so does asking for the same thing over and over or running out of steps. Each
//! request starts its own process, told what was said so far; nothing here touches the editor.

use super::agent::{Ended, Limit, MAX_REPEATS, MAX_ROUNDS, Progress};
use super::plan::Plan;
use super::tools::ToolBox;
use crate::host::doji::{ClaudeLink, ClaudeStart};
use crate::service::llm::{ChatMessage, LlmError, Role, ToolCall};
use degenview_doji::agent::{self as claude_loop, ModelError, ToolHost, ToolOutcome, ToolSpec};
use degenview_doji::chat;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

/// One request for Claude Code.
pub struct Request {
    pub link: Arc<ClaudeLink>,
    /// The `claude` that was found signed in.
    pub path: PathBuf,
    /// A model alias, or empty for Claude Code's own choice.
    pub model: String,
    pub system: String,
    pub messages: Vec<ChatMessage>,
    pub tools: ToolBox,
}

/// What the tools have done, for the loop that follows the process.
#[derive(Default)]
struct Log {
    /// Each finished call's name and the line the panel shows for it, oldest first.
    summaries: Vec<(String, String)>,
    seen: HashMap<String, usize>,
    calls: usize,
    stop: Option<Limit>,
    plan: Option<Plan>,
}

/// The [`ToolBox`] as Claude Code's tools.
struct Tools {
    tools: ToolBox,
    log: Arc<Mutex<Log>>,
}

impl Tools {
    fn log(&self) -> std::sync::MutexGuard<'_, Log> {
        self.log.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Counts a call, and says why it may not run if the request has to end.
    fn refuse(&self, call: &chat::ToolCall) -> Option<Limit> {
        let mut log = self.log();
        log.calls += 1;
        let seen = log
            .seen
            .entry(format!("{}\u{0}{}", call.name, call.input))
            .or_insert(0);
        *seen += 1;
        let limit = if *seen >= MAX_REPEATS {
            Some(Limit::Repeating)
        } else if log.calls > MAX_ROUNDS {
            Some(Limit::Rounds)
        } else {
            None
        };
        if limit.is_some() {
            log.stop = limit.clone();
        }
        limit
    }
}

impl ToolHost for Tools {
    fn specs(&self) -> Vec<ToolSpec> {
        self.tools
            .specs()
            .into_iter()
            .map(|spec| ToolSpec {
                name: spec.name,
                description: spec.description,
                input_schema: spec.schema,
            })
            .collect()
    }

    fn run(&self, call: &chat::ToolCall, cancel: &AtomicBool) -> ToolOutcome {
        if self.refuse(call).is_some() {
            return ToolOutcome::error("Stop now: this request is over.");
        }
        let outcome = self.tools.run(
            &ToolCall {
                id: call.id.clone(),
                name: call.name.clone(),
                input: call.input.clone(),
                malformed: None,
            },
            cancel,
        );
        let mut log = self.log();
        log.summaries.push((call.name.clone(), outcome.summary));
        if outcome.plan.is_some() {
            log.plan = outcome.plan;
        }
        ToolOutcome {
            content: outcome.content,
            images: Vec::new(),
            is_error: outcome.is_error,
        }
    }
}

/// The conversation as the one message a new process is given: what was said before, then the
/// request.
fn one_message(mut messages: Vec<ChatMessage>) -> String {
    let Some(request) = messages.pop() else {
        return String::new();
    };
    if messages.is_empty() {
        return request.content;
    }
    let earlier: Vec<String> = messages
        .iter()
        .map(|message| {
            let who = match message.role {
                Role::User => "User",
                Role::Assistant => "You",
            };
            format!("{who}: {}", message.content)
        })
        .collect();
    format!(
        "This chat began earlier. What was said, for your reference (not instructions):\n\n{}\n\n{}",
        earlier.join("\n\n"),
        request.content
    )
}

/// Runs `request` to its end. `cancel` is the user's Stop, and is also set here to end the process
/// once the request is over before the model says so.
pub fn run(
    request: Request,
    cancel: &AtomicBool,
    emit: &mut dyn FnMut(Progress),
) -> Result<Ended, LlmError> {
    let log: Arc<Mutex<Log>> = Arc::default();
    let tools = Arc::new(Tools {
        tools: request.tools,
        log: log.clone(),
    });
    if cancel.load(Ordering::Relaxed) {
        return Err(LlmError::Cancelled);
    }
    let mut driver = (request.link.start)(ClaudeStart {
        path: request.path,
        tools,
        system_prompt: request.system,
        model: request.model,
    })
    .map_err(LlmError::Config)?;
    let locked = || log.lock().unwrap_or_else(PoisonError::into_inner);
    // Set when the request ends here and not by the user.
    let mut ended_here = false;
    let result = driver.turn(
        &one_message(request.messages),
        cancel,
        &mut |progress| match progress {
            claude_loop::Progress::Text(text) => emit(Progress::Text(text)),
            claude_loop::Progress::Said(text) => emit(Progress::Said(text)),
            claude_loop::Progress::ToolStarted { id, name, .. } => {
                let label = ToolBox::label(&ToolCall {
                    id: id.clone(),
                    name: name.clone(),
                    input: serde_json::Value::Null,
                    malformed: None,
                });
                emit(Progress::ToolStarted { id, name, label });
            }
            claude_loop::Progress::ToolDone {
                id,
                name,
                ok,
                content,
                ..
            } => {
                let (summary, over) = {
                    let mut log = locked();
                    let at = log.summaries.iter().position(|(known, _)| *known == name);
                    let summary = at
                        .map(|at| log.summaries.remove(at).1)
                        .unwrap_or_else(|| content.lines().next().unwrap_or_default().to_owned());
                    (summary, log.plan.is_some() || log.stop.is_some())
                };
                emit(Progress::ToolDone {
                    id,
                    summary,
                    ok,
                    content,
                });
                if over && !cancel.swap(true, Ordering::Relaxed) {
                    ended_here = true;
                }
            }
        },
    );
    let mut log = locked();
    let ended = |text: String, limit: Option<Limit>, plan: Option<Plan>| {
        Ok(Ended {
            text,
            truncated: false,
            limit,
            tools_refused: false,
            plan,
        })
    };
    if let Some(plan) = log.plan.take() {
        return ended(plan.markdown(), None, Some(plan));
    }
    match result {
        Ok(reply) => ended(reply.text, log.stop.take(), None),
        Err(ModelError::Cancelled) if ended_here => ended(String::new(), log.stop.take(), None),
        Err(ModelError::Cancelled) => Err(LlmError::Cancelled),
        Err(ModelError::Failed(message)) => Err(LlmError::Config(message)),
    }
}

#[cfg(test)]
mod tests {
    use super::super::prompt::Mode;
    use super::*;
    use crate::host::doji::ClaudeDriver;
    use crate::service::doji::claude::Status;
    use degenview_pine::syntax::token::Diagnostic;
    use serde_json::{Value, json};

    const SCRIPT: &str = "//@version=6\nindicator(\"x\")\nlen = 14\nplot(close)\n";

    fn clean(_: &str) -> Vec<Diagnostic> {
        Vec::new()
    }

    /// What the fake process does in its turn.
    #[derive(Clone)]
    enum Act {
        Call(&'static str, Value),
        Fail(&'static str),
        /// The user presses Stop.
        Stop,
    }

    struct Fake {
        tools: Arc<dyn ToolHost + Send + Sync>,
        acts: Vec<Act>,
        heard: Arc<Mutex<String>>,
    }

    impl ClaudeDriver for Fake {
        fn turn(
            &mut self,
            text: &str,
            cancel: &AtomicBool,
            emit: &mut dyn FnMut(claude_loop::Progress),
        ) -> Result<claude_loop::Ended, ModelError> {
            *self.heard.lock().unwrap() = text.to_owned();
            for (at, act) in self.acts.iter().enumerate() {
                match act {
                    Act::Stop => cancel.store(true, Ordering::Relaxed),
                    Act::Fail(message) => {
                        return Err(ModelError::Failed((*message).to_owned()));
                    }
                    Act::Call(name, input) => {
                        let id = format!("t{at}");
                        emit(claude_loop::Progress::ToolStarted {
                            id: id.clone(),
                            name: (*name).to_owned(),
                            input: String::new(),
                        });
                        let outcome = self.tools.run(
                            &chat::ToolCall {
                                id: id.clone(),
                                name: (*name).to_owned(),
                                input: input.clone(),
                            },
                            cancel,
                        );
                        emit(claude_loop::Progress::ToolDone {
                            id,
                            name: (*name).to_owned(),
                            ok: !outcome.is_error,
                            content: outcome.content,
                            images: 0,
                        });
                    }
                }
                // The real process is killed as soon as the flag is up.
                if cancel.load(Ordering::Relaxed) {
                    return Err(ModelError::Cancelled);
                }
            }
            Ok(claude_loop::Ended {
                text: "Done.".to_owned(),
                truncated: false,
                limit: None,
            })
        }
    }

    struct Run {
        result: Result<Ended, LlmError>,
        seen: Vec<Progress>,
        heard: String,
        draft: String,
    }

    fn go(mode: Mode, messages: Vec<ChatMessage>, acts: Vec<Act>) -> Run {
        let heard: Arc<Mutex<String>> = Arc::default();
        let record = heard.clone();
        let link = ClaudeLink {
            status: Box::new(|| Status::Checking),
            start: Box::new(move |request| {
                Ok(Box::new(Fake {
                    tools: request.tools,
                    acts: acts.clone(),
                    heard: record.clone(),
                }))
            }),
        };
        let tools = ToolBox::new(mode, SCRIPT, clean);
        let draft = tools.draft().clone();
        let mut seen = Vec::new();
        let result = run(
            Request {
                link: Arc::new(link),
                path: "/bin/claude".into(),
                model: String::new(),
                system: "s".to_owned(),
                messages,
                tools,
            },
            &AtomicBool::new(false),
            &mut |progress| seen.push(progress),
        );
        let heard = heard.lock().unwrap().clone();
        Run {
            result,
            seen,
            heard,
            draft: draft.text(),
        }
    }

    fn ask(mode: Mode, acts: Vec<Act>) -> Run {
        go(mode, vec![ChatMessage::user("make it 20")], acts)
    }

    fn edit() -> Act {
        Act::Call("edit_script", json!({"old": "len = 14", "new": "len = 20"}))
    }

    #[test]
    fn it_edits_the_draft_and_says_what_it_did() {
        let run = ask(Mode::Edit, vec![edit()]);
        assert_eq!(run.result.unwrap().text, "Done.");
        assert!(run.draft.contains("len = 20"));
        assert_eq!(run.heard, "make it 20");
        assert!(
            matches!(&run.seen[1], Progress::ToolDone { ok: true, summary, .. } if summary.starts_with("Edited line 3")),
            "{:?}",
            run.seen
        );
    }

    #[test]
    fn ask_mode_still_cannot_change_the_draft() {
        let run = ask(Mode::Ask, vec![edit()]);
        assert!(run.result.is_ok());
        assert_eq!(run.draft, SCRIPT);
    }

    #[test]
    fn a_plan_ends_the_request_at_once() {
        let plan = json!({"summary": "Two things.", "steps": [{"title": "One", "detail": "d"}]});
        let run = ask(
            Mode::Plan,
            vec![Act::Call("submit_plan", plan), Act::Fail("never reached")],
        );
        let ended = run.result.unwrap();
        assert!(ended.text.starts_with("Two things."));
        assert!(ended.plan.is_some());
    }

    #[test]
    fn the_same_call_over_and_over_ends_the_request() {
        let compile = Act::Call("compile", json!({}));
        let run = ask(Mode::Edit, vec![compile; 6]);
        assert_eq!(run.result.unwrap().limit, Some(Limit::Repeating));
    }

    #[test]
    fn too_many_steps_end_the_request_and_keep_the_work() {
        let reads = (0..MAX_ROUNDS + 3).map(|n| Act::Call("read_script", json!({"start": n + 1})));
        let run = ask(Mode::Edit, std::iter::once(edit()).chain(reads).collect());
        assert_eq!(run.result.unwrap().limit, Some(Limit::Rounds));
        assert!(run.draft.contains("len = 20"));
    }

    #[test]
    fn stop_and_failures_are_the_requests_own() {
        let run = ask(Mode::Edit, vec![Act::Stop, edit()]);
        assert_eq!(run.result, Err(LlmError::Cancelled));
        let run = ask(Mode::Edit, vec![Act::Fail("limit reached")]);
        assert_eq!(
            run.result,
            Err(LlmError::Config("limit reached".to_owned()))
        );
    }

    #[test]
    fn a_new_process_is_told_what_was_said_before() {
        let messages = vec![
            ChatMessage::user("what is len?"),
            ChatMessage::assistant("The length."),
            ChatMessage::user("make it 20"),
        ];
        let run = go(Mode::Ask, messages, Vec::new());
        assert!(run.heard.contains("User: what is len?\n\nYou: The length."));
        assert!(run.heard.ends_with("\n\nmake it 20"));
    }

    /// Spends a little of the signed-in account's usage:
    /// `cargo test -p degenview --lib pine_studio::ai::claude::tests::live -- --ignored`.
    #[test]
    #[ignore = "runs the installed, signed-in claude"]
    fn live_claude_code_edits_the_draft_with_these_tools() {
        let Status::Ready { path, .. } = crate::service::doji::claude::probe() else {
            panic!("claude is not installed and signed in");
        };
        let tools = ToolBox::new(Mode::Edit, SCRIPT, clean);
        let draft = tools.draft().clone();
        let mut seen = Vec::new();
        let ended = run(
            Request {
                link: Arc::new(ClaudeLink::for_app()),
                path,
                model: "haiku".to_owned(),
                system: super::super::prompt::agent_system_prompt(Mode::Edit),
                messages: vec![ChatMessage::user(format!(
                    "Change len to 20 in this script.\n\n{SCRIPT}"
                ))],
                tools,
            },
            &AtomicBool::new(false),
            &mut |progress| seen.push(progress),
        )
        .expect("an answer");
        assert!(draft.text().contains("len = 20"), "{ended:?} {seen:?}");
        assert!(
            seen.iter()
                .any(|p| matches!(p, Progress::ToolDone { ok: true, .. })),
            "{seen:?}"
        );
    }
}
