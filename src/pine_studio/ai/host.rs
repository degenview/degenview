//! Connects the assistant to the Pine Studio: builds a request from the open script, applies an
//! accepted proposal to the editor, and follows the open script around. The state and the rules
//! about replies live in `ai`; the words sent to the model in `ai::prompt`.

use super::agent::AgentSetup;
use super::claude;
use super::history::History;
use super::panel::{PanelAction, Setup};
use super::prompt::{self, IMPLEMENT_MESSAGE, MAX_SOURCE_CHARS, Mode};
use super::review::Review;
use super::review_view::{self, ReviewAction};
use super::tools::ToolBox;
use super::{Notice, auto_apply_check};
use crate::host::doji::claude_problem;
use crate::i18n::{tr, tr_n};
use crate::pine_studio::drawer;
use crate::pine_studio::{PineStudio, PineStudioAction, editor};
use crate::service::doji::claude::Status as ClaudeStatus;
use crate::service::keychain::ai_keys::{self, AiKeyStore};
use crate::service::llm::models::ModelList;
use crate::service::llm::prefs::{AiMissing, AiPrefs};
use crate::service::llm::{ChatRequest, HttpProvider, LlmProvider, ProviderKind};
use crate::service::notify::Notify;
use crate::store::scripts::registry::LibraryRegistry;
use crate::ui::doji::{claude_models, problem_text};
use degenview_pine::compiler;
use degenview_pine::syntax::token::{Diagnostic, Limits};
use eframe::egui;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Room for a whole script and for a reasoning model's thinking, which counts against the limit.
const MAX_REPLY_TOKENS: u32 = 16_000;
/// How often the saved provider and model are read again while the panel is open, so a change
/// made in Settings shows without reopening it.
const PREFS_REFRESH: Duration = Duration::from_millis(1500);

pub(in crate::pine_studio) fn diagnostics_of(script: &str) -> Vec<Diagnostic> {
    compiler::compile(script, Limits::default(), &LibraryRegistry).diagnostics
}

fn key_available(kind: ProviderKind) -> bool {
    AiKeyStore::shared().is_configured(kind) || kind.env_key_present()
}

impl PineStudio {
    /// Once a frame: a different open script starts a new conversation, and whatever the model has
    /// written since the last frame is taken in.
    pub(in crate::pine_studio) fn ai_begin_frame(&mut self, ctx: &egui::Context) {
        let open_id = self.open.as_ref().map(|open| open.id.clone());
        if self.ai.script_id != open_id {
            self.ai.reset(open_id);
            self.ai_restore_history();
        }
        self.ai.poll_models();
        if let Some(finished) = self.ai.poll() {
            let before = self.ai.turns.len();
            self.ai.finish(finished, &diagnostics_of);
            if self.ai.turns.len() != before {
                self.ai_persist_history();
            }
            if self.ai.auto_requested && self.ai.proposal.is_some() {
                self.ai_auto_apply(ctx);
            }
        }
        let stale = self
            .ai
            .prefs_loaded_at
            .is_none_or(|at| at.elapsed() > PREFS_REFRESH);
        if self.prefs.ai_open && stale {
            self.ai_reload_prefs();
        }
    }

    fn ai_reload_prefs(&mut self) {
        if let Ok(store) = self.shared.lock() {
            self.ai.prefs = AiPrefs::load(&store);
        }
        self.ai.prefs_loaded_at = Some(Instant::now());
    }

    /// What is known of Claude Code, where it is offered at all.
    fn ai_claude_status(&self) -> Option<ClaudeStatus> {
        let status = (self.ai.claude.as_ref()?.status)();
        (status != ClaudeStatus::Unavailable).then_some(status)
    }

    /// The status of Claude Code, if it is what answers.
    fn ai_uses_claude(&self) -> Option<ClaudeStatus> {
        self.ai_claude_status()
            .filter(|_| self.ai.prefs.claude_code)
    }

    /// What the panel shows about the provider, and why a request cannot be made yet.
    pub(in crate::pine_studio) fn ai_setup(&self) -> Setup {
        let prefs = &self.ai.prefs;
        let kind = prefs.provider;
        let model = prefs.model(kind);
        let problem = prefs.problem(&key_available).map(|problem| match problem {
            AiMissing::Key => tr!(
                "Add your {provider} API key to start",
                provider = kind.title()
            ),
            AiMissing::Server => tr!("Enter your server's address to start").to_owned(),
            AiMissing::Model => tr!("Choose a model to start").to_owned(),
        });
        // What a request would send, so it is never a surprise.
        let context = self
            .open
            .as_ref()
            .map(|open| {
                let lines = open.editor.source.lines().count();
                format!(
                    "{} · {} · {}",
                    open.name,
                    tr_n!(lines, "{count} line", "{count} lines"),
                    drawer::problems_summary(&open.editor.diagnostics)
                )
            })
            .unwrap_or_default();
        let offered = self.ai_claude_status().is_some();
        let claude = self.ai_uses_claude();
        let (provider, model, problem) = match &claude {
            Some(status) => (
                tr!("Claude Code").to_owned(),
                claude_model_name(&self.ai.prefs.claude_model),
                claude_problem(status).map(|problem| problem_text(&problem)),
            ),
            None => (kind.title().to_owned(), model, problem),
        };
        Setup {
            claude: claude.is_some(),
            claude_offered: offered,
            checking: claude == Some(ClaudeStatus::Checking),
            provider,
            model,
            problem,
            context,
            providers: ProviderKind::ALL
                .into_iter()
                .map(|kind| (kind, !kind.needs_key() || key_available(kind)))
                .collect(),
            current: kind,
        }
    }

    /// Shows or hides the Doji panel, for the app's shortcut.
    pub fn toggle_ai_panel(&mut self) {
        self.ai_toggle_panel();
    }

    pub(in crate::pine_studio) fn ai_toggle_panel(&mut self) {
        self.prefs.ai_open = !self.prefs.ai_open;
        if self.prefs.ai_open {
            self.ai_reload_prefs();
            self.ai.focus_input = true;
        }
    }

    pub(in crate::pine_studio) fn ai_action(&mut self, action: PanelAction, ctx: &egui::Context) {
        match action {
            PanelAction::Send => self.ai_send(ctx),
            PanelAction::Stop => self.ai.stop(&diagnostics_of),
            PanelAction::Accept => self.ai_accept(ctx),
            PanelAction::Discard => {
                self.ai.proposal = None;
                self.ai.review = None;
            }
            PanelAction::Review => self.ai_open_review(ctx),
            PanelAction::Clear => {
                self.ai.clear();
                self.ai_persist_history();
            }
            PanelAction::DismissNotice => self.ai.notice = None,
            PanelAction::Retry => {
                if let Some(text) = self.ai.rewind_last() {
                    self.ai.input = text;
                    self.ai_persist_history();
                    self.ai_send(ctx);
                }
            }
            PanelAction::EditLast => {
                if let Some(text) = self.ai.rewind_last() {
                    self.ai.input = text;
                    self.ai.focus_input = true;
                    self.ai_persist_history();
                }
            }
            PanelAction::LoadModels => self.ai_load_models(ctx),
            PanelAction::SetModel(model) => {
                // For the list the menu showed, whatever has been switched to since.
                let claude = self.ai_uses_claude().is_some();
                let kind = self.ai.prefs.provider;
                self.ai_change_prefs(|prefs| {
                    if claude {
                        prefs.claude_model = model;
                    } else {
                        prefs.set_model(kind, &model);
                    }
                });
            }
            PanelAction::UseClaude => {
                self.ai.model_filter.clear();
                self.ai_change_prefs(|prefs| prefs.claude_code = true);
            }
            PanelAction::SetProvider(kind) => {
                self.ai.model_filter.clear();
                self.ai_change_prefs(|prefs| {
                    prefs.claude_code = false;
                    prefs.provider = kind;
                });
                self.ai_load_models(ctx);
            }
            PanelAction::SetAuto(on) => {
                // The request in flight was sent under the old setting and keeps it.
                if !self.ai.is_running() {
                    self.ai_change_prefs(|prefs| prefs.auto_apply = on);
                }
            }
            PanelAction::SetMode(mode) => {
                self.ai.set_mode(mode);
            }
            PanelAction::ApprovePlan => {
                // The plan is in the conversation, so the next request carries it.
                if self.ai.plan.take().is_some() && self.ai.set_mode(Mode::Edit) {
                    self.ai.input = IMPLEMENT_MESSAGE.to_owned();
                    self.ai_send(ctx);
                }
            }
            PanelAction::RevisePlan => {
                if self.ai.plan.take().is_some() {
                    "Revise the plan: ".clone_into(&mut self.ai.input);
                    self.ai.focus_input = true;
                }
            }
            PanelAction::DiscardPlan => self.ai.plan = None,
            PanelAction::Implement => {
                if self.ai.can_implement() && self.ai.set_mode(Mode::Edit) {
                    self.ai.input = IMPLEMENT_MESSAGE.to_owned();
                    self.ai_send(ctx);
                }
            }
            PanelAction::OpenSettings => self.actions.push(PineStudioAction::OpenAiSettings),
            PanelAction::Close => self.prefs.ai_open = false,
        }
    }

    /// Writes one choice made in the panel, where Doji's window and Settings read it too. It goes
    /// on top of what is saved now: they write the same prefs, so the panel's copy may be old.
    fn ai_change_prefs(&mut self, change: impl FnOnce(&mut AiPrefs)) {
        self.ai_reload_prefs();
        change(&mut self.ai.prefs);
        if let Ok(store) = self.shared.lock() {
            let _ = self.ai.prefs.save(&store);
        }
    }

    /// Asks the current provider which models its key can use. Reading the key is where the
    /// Keychain may ask; the user just opened the menu.
    fn ai_load_models(&mut self, ctx: &egui::Context) {
        // Claude Code's models are a fixed list of aliases.
        if self.ai_uses_claude().is_some() {
            return;
        }
        let kind = self.ai.prefs.provider;
        if matches!(
            self.ai.models.get(&kind),
            Some(ModelList::Loading | ModelList::Ready(_))
        ) {
            return;
        }
        let provider = HttpProvider::new(kind, self.ai.prefs.base_url(kind), ai_keys::key(kind));
        match provider {
            Ok(provider) => self
                .ai
                .begin_model_fetch(kind, Box::new(provider), Some(ctx)),
            Err(error) => {
                self.ai
                    .models
                    .insert(kind, ModelList::Failed(error.report()));
            }
        }
    }

    /// Brings back what was said about the open script before. Read from the store each time, so
    /// conversations cleared in Settings stay cleared.
    fn ai_restore_history(&mut self) {
        let Some(id) = self.ai.script_id.clone() else {
            return;
        };
        if let Ok(store) = self.shared.lock() {
            self.ai.turns = History::load(&store).get(&id);
        }
    }

    /// Saves the open script's conversation, and forgets those of scripts that are gone.
    pub(in crate::pine_studio) fn ai_persist_history(&mut self) {
        let Some(id) = self.ai.script_id.clone() else {
            return;
        };
        let turns = self.ai.turns.clone();
        let known: Vec<String> = self
            .scripts
            .iter()
            .map(|script| script.id.clone())
            .collect();
        let now = crate::clock::now_ms();
        if let Ok(store) = self.shared.lock() {
            let mut history = History::load(&store);
            if !known.is_empty() {
                history.retain_scripts(&|script| known.iter().any(|k| k == script));
            }
            history.put(&id, &turns, now);
            let _ = history.save(&store);
        }
    }

    /// A deleted script's conversation goes with it.
    pub(in crate::pine_studio) fn ai_forget_history(&mut self, script_id: &str) {
        if let Ok(store) = self.shared.lock() {
            let mut history = History::load(&store);
            history.remove(script_id);
            let _ = history.save(&store);
        }
    }

    /// Sends the message in the box with the open script. Nothing in the editor changes.
    fn ai_send(&mut self, ctx: &egui::Context) {
        let Some(open) = self.open.as_ref() else {
            return;
        };
        let typed = self.ai.input.trim().to_owned();
        if typed.is_empty() || self.ai.is_running() {
            return;
        }
        let source = open.editor.source.clone();
        if source.chars().count() > MAX_SOURCE_CHARS {
            self.ai.notice = Some(Notice::error(tr!(
                "This script is too long to send to Doji."
            )));
            return;
        }
        self.ai_reload_prefs();
        let kind = self.ai.prefs.provider;
        let answered_by = match self.ai_uses_claude() {
            Some(ClaudeStatus::Ready { path, .. }) => AnsweredBy::Claude(path),
            Some(status) => {
                if let Some(problem) = claude_problem(&status) {
                    self.ai.notice = Some(Notice::error(problem_text(&problem)));
                }
                return;
            }
            // Reading the key is where the Keychain may ask; the user just pressed Send.
            None => {
                match HttpProvider::new(kind, self.ai.prefs.base_url(kind), ai_keys::key(kind)) {
                    Ok(provider) => AnsweredBy::Api(Box::new(match &self.ai.script_id {
                        // The history kept per script is the conversation.
                        Some(script) => provider.in_conversation(script),
                        None => provider,
                    })),
                    Err(error) => {
                        self.ai.notice = Some(Notice::failure(error.report()));
                        return;
                    }
                }
            }
        };
        // Compiled now, not read from the editor, which may still be waiting out its typing pause.
        let diagnostics = diagnostics_of(&source);
        let mode = self.ai.mode;
        // The assistant works on a copy of what is in the editor now; the editor itself is not
        // touched until the user applies a proposal.
        let feed = self
            .run_bars()
            .and_then(|bars| bars.feed(crate::clock::now_ms()));
        let tools = ToolBox::new(mode, &source, diagnostics_of).with_bars(feed);
        let messages = prompt::build_messages(&self.ai.turns, &source, &typed, &diagnostics);
        let system = prompt::agent_system_prompt(mode);
        let done = Notify::from(ctx);
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || done.notify());
        match answered_by {
            AnsweredBy::Claude(path) => {
                let Some(link) = self.ai.claude.clone() else {
                    return;
                };
                let request = claude::Request {
                    link,
                    path,
                    model: self.ai.prefs.claude_model.clone(),
                    system,
                    messages,
                    tools,
                };
                self.ai.start_claude(request, typed, source, mode, wake);
            }
            AnsweredBy::Api(provider) => {
                let request = ChatRequest {
                    model: self.ai.prefs.model(kind),
                    system,
                    messages,
                    max_tokens: MAX_REPLY_TOKENS,
                    tools: tools.specs(),
                };
                let setup = AgentSetup {
                    tools,
                    // A server that refuses tools is asked again with the whole-script prompt.
                    fallback_system: prompt::system_prompt(mode),
                };
                self.ai
                    .start_agent(provider, request, Some(setup), typed, source, mode, wake);
            }
        }
    }

    /// Opens the review sheet over the waiting proposal. The editor and the composer let go of the
    /// keyboard first, or the sheet's keys (J, K, space) would be typed into them.
    pub(in crate::pine_studio) fn ai_open_review(&mut self, ctx: &egui::Context) {
        if self.ai.mode != Mode::Edit {
            return;
        }
        let Some(proposal) = self.ai.proposal.as_ref() else {
            return;
        };
        self.ai.review = Some(Review::open(
            &proposal.base,
            &proposal.script,
            proposal.changes.hunks(),
            proposal.errors,
            proposal.warnings,
        ));
        if let Some(open) = self.open.as_ref() {
            open.editor.surrender_focus(ctx);
        }
        ctx.memory_mut(|memory| memory.surrender_focus(egui::Id::unique("ai-input")));
    }

    /// Draws the review sheet and acts on what it reported this frame.
    pub(in crate::pine_studio) fn ai_review_sheet(&mut self, ctx: &egui::Context) {
        let (Some(review), Some(proposal)) = (self.ai.review.as_ref(), self.ai.proposal.as_ref())
        else {
            self.ai.review = None;
            return;
        };
        let mut actions = review_view::show(ctx, review, proposal);
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            actions.push(ReviewAction::Close);
        }
        if let Some(review) = self.ai.review.as_mut() {
            review.scroll_to_current = false;
        }
        for action in actions {
            self.ai_review_action(action, ctx);
        }
    }

    pub(in crate::pine_studio) fn ai_review_action(
        &mut self,
        action: ReviewAction,
        ctx: &egui::Context,
    ) {
        let (Some(review), Some(proposal)) = (self.ai.review.as_mut(), self.ai.proposal.as_ref())
        else {
            return;
        };
        match action {
            ReviewAction::Select(change) => review.select(change),
            ReviewAction::Step(forward) => review.step(forward),
            ReviewAction::Toggle(change) => {
                review.toggle(change);
                Self::recount(review, proposal);
            }
            ReviewAction::SetAll(accepted) => {
                review.set_all(accepted);
                Self::recount(review, proposal);
            }
            ReviewAction::Expand(key) => {
                review.expanded.insert(key);
                review.refresh_rows(&proposal.base, &proposal.script, proposal.changes.hunks());
            }
            ReviewAction::Close => self.ai.review = None,
            ReviewAction::DiscardAll => {
                self.ai.review = None;
                self.ai.proposal = None;
            }
            ReviewAction::Apply => self.ai_apply_review(ctx),
        }
    }

    /// What the selection would compile to, for the sheet's footer.
    fn recount(review: &mut Review, proposal: &super::Proposal) {
        let merged = review.merged(&proposal.base, proposal.changes.hunks());
        let diagnostics = diagnostics_of(&merged);
        review.errors = diagnostics
            .iter()
            .filter(|d| d.severity == degenview_pine::syntax::token::DiagnosticSeverity::Error)
            .count();
        review.warnings = diagnostics.len() - review.errors;
    }

    /// Applies only the accepted changes, as one undo step, unless the editor has moved on from the
    /// script the model was shown.
    fn ai_apply_review(&mut self, ctx: &egui::Context) {
        if self.ai.mode != Mode::Edit {
            return;
        }
        let (Some(review), Some(proposal), Some(open)) = (
            self.ai.review.as_ref(),
            self.ai.proposal.as_ref(),
            self.open.as_mut(),
        ) else {
            return;
        };
        let (selected, total) = (review.selected(), review.accepted.len());
        if selected == 0 {
            return;
        }
        if open.editor.source != proposal.base {
            self.ai.review = None;
            self.ai.proposal = None;
            self.ai.notice = Some(Notice::error(tr!(
                "The script changed while Doji was writing. Ask again to base the change on the current text."
            )));
            return;
        }
        let merged = review.merged(&proposal.base, proposal.changes.hunks());
        editor::apply_script(ctx, &mut open.editor, &merged);
        open.editor.request_compile();
        self.ai.review = None;
        self.ai.proposal = None;
        self.ai.notice = Some(Notice::info(if selected == total {
            tr!("Applied all changes. Undo brings the old script back.").to_owned()
        } else {
            tr_n!(
                total,
                "Applied {selected} of {count} change. Undo brings the old script back.",
                "Applied {selected} of {count} changes. Undo brings the old script back.",
                selected = selected
            )
        }));
    }

    /// Puts the proposed script in the editor as one undo step, unless the editor has moved on
    /// from the script the model was shown.
    fn ai_accept(&mut self, ctx: &egui::Context) {
        self.apply_proposal(ctx, Applied::Manual);
    }

    /// Auto: applies the proposal that just arrived if it is clean, as Apply all would. Otherwise it
    /// waits for the user like any proposal, with the reason on its card.
    fn ai_auto_apply(&mut self, ctx: &egui::Context) {
        let (Some(proposal), Some(open)) = (self.ai.proposal.as_mut(), self.open.as_ref()) else {
            return;
        };
        match auto_apply_check(proposal, &open.editor.source) {
            Ok(()) => self.apply_proposal(ctx, Applied::Auto),
            Err(reason) => {
                let held = tr!("Not applied automatically: {reason}", reason = reason);
                proposal.note = Some(match proposal.note.take() {
                    Some(note) => format!("{note} {held}"),
                    None => held,
                });
            }
        }
    }

    /// The one place a proposal reaches the editor, for the Apply button and for Auto.
    fn apply_proposal(&mut self, ctx: &egui::Context, how: Applied) {
        // A proposal only exists after an Edit request, and the mode cannot change while one waits;
        // this guard makes "Ask never changes the script" true even if that ever slips.
        if self.ai.mode != Mode::Edit {
            return;
        }
        let (Some(proposal), Some(open)) = (self.ai.proposal.as_ref(), self.open.as_mut()) else {
            return;
        };
        if open.editor.source != proposal.base {
            self.ai.proposal = None;
            self.ai.notice = Some(Notice::error(tr!(
                "The script changed while Doji was writing. Ask again to base the change on the current text."
            )));
            return;
        }
        let (changes, added, removed) = (
            proposal.changes.hunks().len(),
            proposal.changes.lines_added(),
            proposal.changes.lines_removed(),
        );
        editor::apply_script(ctx, &mut open.editor, &proposal.script);
        open.editor.request_compile();
        self.ai.proposal = None;
        self.ai.review = None;
        self.ai.notice = Some(Notice::info(match how {
            Applied::Manual => tr!("Applied. Undo brings the old script back.").to_owned(),
            Applied::Auto => tr_n!(
                changes,
                "Applied automatically · {count} change (+{added} −{removed}). Undo brings the old script back.",
                "Applied automatically · {count} changes (+{added} −{removed}). Undo brings the old script back.",
                added = added,
                removed = removed
            ),
        }));
    }
}

/// Who a request goes to.
enum AnsweredBy {
    Api(Box<dyn LlmProvider>),
    /// The `claude` found signed in.
    Claude(std::path::PathBuf),
}

/// The name of the model picked for Claude Code, as its menu words it.
fn claude_model_name(alias: &str) -> String {
    claude_models()
        .into_iter()
        .find(|(known, _)| *known == alias)
        .map_or_else(|| alias.to_owned(), |(_, name)| name.to_owned())
}

/// Who applied a proposal.
#[derive(Clone, Copy)]
enum Applied {
    Manual,
    Auto,
}
