//! Settings ▸ AI Assistant: which provider and model the Pine Studio's assistant uses, and the
//! API key for it. The key goes to the Keychain through the shared `AiKeyStore`; provider, model
//! and server are the local `ai.prefs` setting, which the host saves when this page asks. Every
//! rule (what may be saved, what the badge says, what a test reports) is a plain method tested
//! against in-memory stores and a scripted provider.
//!
//! Doji alone can also answer through the user's own Claude Code; the card at the top turns that on
//! and checks that it is installed and signed in.

use crate::i18n::{tr, tr_n};
use crate::model::doji::Source;
use crate::service::doji::claude::{self, Status as ClaudeStatus};
use crate::service::keychain::ai_keys::{self, AiKeyStore};
use crate::service::llm::prefs::AiPrefs;
use crate::service::llm::report::ErrorReport;
use crate::service::llm::{HttpProvider, LlmError, LlmProvider, ProviderKind, validate_base_url};
use crate::service::work_queue;
use crate::ui::icons::Icon;
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{Autosave, destructive_button, field, open_button};
use crate::ui::kit::{
    Tone,
    error_notice::{self, ErrorEvent, ErrorNotice},
};
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::connection_test::ConnectionTest;
use crate::ui::settings::window::{card, section, status_message};
use crate::ui::{kit, theme};
use eframe::egui::{self, vec2};

/// What the page asks the host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum AiAction {
    SavePrefs(AiPrefs),
    /// Doji acts without asking (`true`), or asks first (`false`). Sealed with the MCP settings, so
    /// the page sends it to the MCP host, not to the saved assistant preferences.
    SetDojiAlwaysAllow(bool),
    /// Where Doji's answers come from. Like the switch above it is not one of the saved assistant
    /// preferences: it goes to the running assistant, which keeps it.
    SetDojiSource(Source),
    /// Forget every saved assistant conversation.
    ClearHistory,
}

pub struct AiSettingsInput<'a> {
    pub prefs: &'a AiPrefs,
    /// Doji does what it was granted without asking about deletes, saved scripts and paper orders.
    pub doji_always_allow: bool,
    /// `None` where Claude Code cannot be run.
    pub doji: Option<DojiEngine>,
}

/// Where Doji's answers come from, for the Claude Code card.
#[derive(Clone, Debug, PartialEq)]
pub struct DojiEngine {
    /// Doji answers through Claude Code, not with an API key.
    pub uses_claude: bool,
    pub status: ClaudeStatus,
    /// A request is running, so the source cannot change now.
    pub busy: bool,
}

#[derive(Default)]
pub struct AiSettingsState {
    loaded: bool,
    /// The saved prefs the draft was last read from. When they change under it (the assistant panel
    /// picked another model), the draft is read again, or Save here would put the old one back.
    seen: AiPrefs,
    /// The provider, model and server being edited; saved as they are typed (`autosave`).
    pub draft: AiPrefs,
    pub key_input: String,
    /// What saving or removing last said.
    pub status: Option<StatusMessage>,
    /// A test of what the Test button would send.
    test: ConnectionTest<TestRequest, Result<usize, ErrorReport>>,
    /// The last press of the Claude Code check button.
    claude_check: ConnectionTest<(), ClaudeStatus>,
    autosave: Autosave,
}

/// What the Test button needs to build its provider, taken from the page so the saved key can be
/// read on the worker.
#[derive(Clone, PartialEq)]
pub struct TestRequest {
    kind: ProviderKind,
    base_url: String,
    typed: String,
}

impl TestRequest {
    /// The provider the Test button talks to: the typed key if there is one, else the saved or
    /// environment key. Reading the saved key may prompt, so this runs on the worker.
    pub fn provider(
        &self,
        store: &AiKeyStore,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Box<dyn LlmProvider>, LlmError> {
        let key = if self.typed.is_empty() {
            ai_keys::key_with(store, self.kind, env)
        } else {
            Some(self.typed.clone())
        };
        let provider = HttpProvider::new(self.kind, &self.base_url, key)?;
        Ok(Box::new(provider))
    }
}

impl AiSettingsState {
    /// Fills the draft from the saved prefs, and again whenever they change elsewhere.
    pub fn load(&mut self, prefs: &AiPrefs) {
        if !self.loaded || self.seen != *prefs {
            self.loaded = true;
            self.seen = prefs.clone();
            self.draft = prefs.clone();
        }
    }

    pub fn kind(&self) -> ProviderKind {
        self.draft.provider
    }

    pub fn select(&mut self, kind: ProviderKind) {
        if self.draft.provider != kind {
            self.draft.provider = kind;
            self.key_input.clear();
            self.status = None;
        }
    }

    pub fn is_testing(&self) -> bool {
        self.test.is_running()
    }

    /// Why the draft is not saved, if it is not.
    pub fn problem(&self) -> Option<String> {
        let kind = self.kind();
        if kind == ProviderKind::Compatible {
            if self.draft.compatible_base_url.trim().is_empty() {
                return Some(tr!("Enter the server's base URL.").to_owned());
            }
            if let Err(message) = validate_base_url(&self.draft.compatible_base_url) {
                return Some(message);
            }
            if self.draft.model(kind).is_empty() {
                return Some(tr!("Enter the model name your server expects.").to_owned());
            }
        }
        None
    }

    pub fn badge(&self, store: &AiKeyStore) -> (&'static str, Tone) {
        let kind = self.kind();
        if store.is_configured(kind) {
            (tr!("API key saved"), Tone::Good)
        } else if kind.env_key_present() {
            (tr!("Key from environment"), Tone::Good)
        } else if kind.needs_key() {
            (tr!("No API key"), Tone::Neutral)
        } else {
            (tr!("No key needed for a local server"), Tone::Neutral)
        }
    }

    pub fn field_title(&self, store: &AiKeyStore) -> &'static str {
        if store.is_configured(self.kind()) {
            tr!("Replace API Key")
        } else {
            tr!("API Key")
        }
    }

    pub fn field_hint(&self, store: &AiKeyStore) -> &'static str {
        if store.is_configured(self.kind()) {
            crate::platform::credential_saved_hint()
        } else {
            crate::platform::credential_stored_hint()
        }
    }

    pub fn can_save(&self) -> bool {
        self.problem().is_none()
    }

    /// Saves a typed key to the Keychain and returns the prefs for the host to store. Runs by
    /// itself when typing stops (`autosave`). A key the
    /// Keychain refused is still usable until the app quits, and the message says so.
    pub fn save(&mut self, store: &AiKeyStore) -> Option<AiAction> {
        if let Some(problem) = self.problem() {
            self.status = Some(StatusMessage::error(problem));
            return None;
        }
        let kind = self.kind();
        // Saving the provider and model says nothing; only a key has a result worth showing.
        if !self.key_input.trim().is_empty() {
            self.status = Some(match store.save(kind, &self.key_input) {
                Ok(()) => StatusMessage::saved_securely(),
                Err(error) => StatusMessage::error(tr!(
                    "The key could not be saved for later ({error}). It works until you quit DegenView.",
                    error = error.0
                )),
            });
        }
        self.key_input.clear();
        self.draft.set_model(kind, &self.draft.model(kind));
        Some(AiAction::SavePrefs(self.draft.clone()))
    }

    pub fn remove_key(&mut self, store: &AiKeyStore) {
        store.remove(self.kind());
        self.test.forget();
        self.key_input.clear();
        self.status = Some(StatusMessage::ok(tr!("Key removed.")));
    }

    /// What the Test button tests: the provider and server of the draft, and the typed key.
    pub fn test_request(&self) -> TestRequest {
        let kind = self.kind();
        TestRequest {
            kind,
            base_url: self.draft.base_url(kind).to_owned(),
            typed: self.key_input.trim().to_owned(),
        }
    }

    /// Builds the provider and lists its models on a worker; `poll_test` picks up the answer.
    /// Listing spends no tokens, so it is a free check that the key and the address work. The
    /// worker is one that may wait on the user, since building the provider may read the Keychain.
    pub fn start_test(
        &mut self,
        repaint: Option<&egui::Context>,
        provider: impl FnOnce() -> Result<Box<dyn LlmProvider>, LlmError> + Send + 'static,
    ) {
        self.status = None;
        let tested = self.test_request();
        self.test.start(tested, || {
            work_queue::SNAPSHOTS.start(repaint.map(Into::into), move || {
                provider()
                    .and_then(|provider| provider.list_models())
                    .map(|models| models.len())
                    .map_err(|error| error.report())
            })
        });
    }

    pub fn poll_test(&mut self) {
        let current = self.test_request();
        self.test.follow(&current, |outcome| match outcome {
            Some(Ok(count)) => StatusMessage::ok(tr_n!(
                count,
                "Connection successful. {count} model available.",
                "Connection successful. {count} models available."
            )),
            Some(Err(report)) => StatusMessage::failure(report),
            None => StatusMessage::failure(ErrorReport::message(tr!(
                "The connection test stopped unexpectedly."
            ))),
        });
    }

    pub fn is_checking_claude(&self) -> bool {
        self.claude_check.is_running()
    }

    /// Looks for Claude Code again on a worker; `poll_claude_check` picks up the answer.
    pub fn check_claude(
        &mut self,
        repaint: Option<&egui::Context>,
        look: impl FnOnce() -> ClaudeStatus + Send + 'static,
    ) {
        self.claude_check.start((), || {
            work_queue::SNAPSHOTS.start(repaint.map(Into::into), look)
        });
    }

    pub fn poll_claude_check(&mut self) {
        self.claude_check.follow(&(), |outcome| match outcome {
            Some(status) => claude_report(&status),
            None => StatusMessage::error(tr!("The check stopped unexpectedly.")),
        });
    }

    /// What the check said, unless Claude Code has since changed: the line never contradicts the
    /// badge above it.
    pub fn claude_answer(&self, status: &ClaudeStatus) -> Option<&StatusMessage> {
        self.claude_check
            .answer(&())
            .filter(|said| **said == claude_report(status))
    }

    /// What the page reports: what the test of this input said, and what saving did.
    pub fn statuses(&self) -> impl Iterator<Item = StatusMessage> {
        let tested = self.test.answer(&self.test_request()).cloned();
        [tested, self.status.clone()].into_iter().flatten()
    }

    /// Puts away what the page reports, as closing its failure card does.
    pub fn dismiss_statuses(&mut self) {
        self.test.forget();
        self.status = None;
    }
}

// MARK: Views

fn key_page(kind: ProviderKind) -> Option<(&'static str, &'static str)> {
    kind.key_page().map(|url| (tr!("Get API Key"), url))
}

/// The whole page: the badge, setting up the provider and its key, what is sent where, and the
/// saved conversations.
pub fn body(
    ui: &mut egui::Ui,
    state: &mut AiSettingsState,
    input: &AiSettingsInput,
    actions: &mut Vec<AiAction>,
) {
    // `setup` loads too; the badge above it needs the draft first.
    state.load(input.prefs);
    // With Claude Code answering, the card below is the first word on whether Doji is ready.
    let doji = input.doji.as_ref().is_some_and(|doji| doji.uses_claude);
    let pine = input.doji.is_some() && input.prefs.claude_code;
    if !doji {
        summary(ui, state);
        ui.add_space(18.0);
    }
    if let Some(engine) = &input.doji {
        claude_section(ui, state, input, engine, actions);
        ui.add_space(18.0);
    }
    setup(ui, state, input, actions);
    permissions(ui, input, actions);
    // The card above says where a script goes when Claude Code answers for the Pine assistant.
    if !pine {
        privacy_notice(ui, state);
    }
    conversations(ui, actions);
}

/// The page's first line while an API key answers: whether it is ready, and which model it asks.
fn summary(ui: &mut egui::Ui, state: &AiSettingsState) {
    let (text, tone) = state.badge(AiKeyStore::shared());
    let kind = state.kind();
    let model = state.draft.model(kind);
    let line = if model.is_empty() {
        kind.title().to_owned()
    } else {
        format!("{} \u{00B7} {}", kind.title(), model)
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        kit::status_badge(ui, text, tone);
        ui.add(
            egui::Label::new(kit::text(
                line,
                kit::size::SUBHEADLINE + 1.0,
                kit::REGULAR,
                theme::text_secondary(),
            ))
            .truncate()
            .selectable(false),
        );
    });
}

const CLAUDE_SETUP_PAGE: &str = "https://code.claude.com/docs/en/setup";

fn claude_badge(status: &ClaudeStatus) -> (&'static str, Tone) {
    match status {
        ClaudeStatus::Ready { .. } => (tr!("Signed in"), Tone::Good),
        ClaudeStatus::SignedOut => (tr!("Not signed in"), Tone::Warning),
        ClaudeStatus::Missing => (tr!("Not installed"), Tone::Warning),
        ClaudeStatus::TooOld(_) => (tr!("Needs an update"), Tone::Warning),
        ClaudeStatus::Checking => (tr!("Checking\u{2026}"), Tone::Neutral),
        ClaudeStatus::Unavailable => (tr!("Not available"), Tone::Neutral),
    }
}

/// What the check button says about what it found.
fn claude_report(status: &ClaudeStatus) -> StatusMessage {
    let number = |(major, minor, patch): &(u32, u32, u32)| format!("{major}.{minor}.{patch}");
    match status {
        ClaudeStatus::Ready { path, version } => StatusMessage::ok(tr!(
            "Claude Code {version} is installed and signed in ({path}).",
            version = number(version),
            path = path.display()
        )),
        ClaudeStatus::SignedOut => StatusMessage::error(tr!(
            "Claude Code is installed but not signed in. Run `claude auth login` in Terminal, then check again."
        )),
        ClaudeStatus::Missing => StatusMessage::error(tr!(
            "Claude Code was not found. Install it, run `claude auth login`, then check again."
        )),
        ClaudeStatus::TooOld(version) => StatusMessage::error(tr!(
            "Claude Code {version} is too old. Run `claude update`, then check again.",
            version = number(version)
        )),
        ClaudeStatus::Checking | ClaudeStatus::Unavailable => {
            StatusMessage::error(tr!("Claude Code cannot be run here."))
        }
    }
}

/// Doji and the Pine assistant on the user's own Claude subscription: what was found of Claude
/// Code, a switch for each assistant, and the button that looks again.
fn claude_section(
    ui: &mut egui::Ui,
    state: &mut AiSettingsState,
    input: &AiSettingsInput,
    engine: &DojiEngine,
    actions: &mut Vec<AiAction>,
) {
    state.poll_claude_check();
    if state.is_checking_claude() || engine.status == ClaudeStatus::Checking {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
    section(ui, tr!("Claude subscription"), None, |ui| {
        super::card::card_below(
            ui,
            Icon::Sparkles,
            tr!("Use my Claude subscription"),
            Some(tr!(
                "Answer through Claude Code on this computer, signed in to your Claude Pro or Max plan. No API key needed."
            )),
            super::card::CONTROL_RESERVE,
            |ui| {
                let (text, tone) = claude_badge(&engine.status);
                kit::status_badge(ui, text, tone);
            },
            Some(|ui: &mut egui::Ui| {
                super::card::sub_row(ui, tr!("Doji"), None, |ui| {
                    let mut on = engine.uses_claude;
                    if super::card::switch_enabled(ui, &mut on, !engine.busy) {
                        let source = if on { Source::ClaudeCode } else { Source::Api };
                        actions.push(AiAction::SetDojiSource(source));
                    }
                });
                super::card::sub_row(ui, tr!("Pine assistant"), None, |ui| {
                    let mut on = input.prefs.claude_code;
                    if super::card::switch(ui, &mut on) {
                        // Onto what is saved, not the draft: a half-typed server stays unsaved.
                        let mut prefs = input.prefs.clone();
                        prefs.claude_code = on;
                        state.draft.claude_code = on;
                        actions.push(AiAction::SavePrefs(prefs));
                    }
                });
                kit::divider(ui);
                ui.add_space(12.0);
                // As tall as the buttons, so a spinner sits on their middle line.
                let row = vec2(ui.available_width(), kit::SHEET_BUTTON_HEIGHT);
                let layout = egui::Layout::left_to_right(egui::Align::Center);
                ui.allocate_ui_with_layout(row, layout, |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if state.is_checking_claude() {
                        ui.add(LoadingIndicator::new().size(14.0));
                    } else if kit::sheet_button(ui, tr!("Check Claude Code"), false, true).clicked()
                    {
                        state.check_claude(Some(ui.ctx()), claude::refresh);
                    }
                    if engine.status == ClaudeStatus::Missing {
                        open_button(ui, tr!("Get Claude Code"), CLAUDE_SETUP_PAGE);
                    }
                });
                if let Some(said) = state.claude_answer(&engine.status) {
                    ui.add_space(10.0);
                    status_message(ui, &said.text(), said.is_error);
                }
                ui.add_space(12.0);
                ui.add(
                    egui::Label::new(kit::text(
                        tr!(
                            "Your messages, your scripts and what Doji reads go to Anthropic through Claude Code, under your own subscription."
                        ),
                        kit::size::CAPTION + 0.5,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ))
                    .wrap(),
                );
            }),
        );
    });
}

/// What Doji may do without asking: the one switch, and a plain warning while it is off.
fn permissions(ui: &mut egui::Ui, input: &AiSettingsInput, actions: &mut Vec<AiAction>) {
    section(ui, tr!("Permissions"), None, |ui| {
        let mut ask = !input.doji_always_allow;
        super::card::card(
            ui,
            Icon::Shield,
            tr!("Ask before changing things"),
            Some(tr!(
                "Doji asks first before it deletes charts, drawings, alerts or watchlists, saves over a script, or places or changes a paper order. Turn this off to always allow them."
            )),
            |ui| {
                if super::card::switch(ui, &mut ask) {
                    actions.push(AiAction::SetDojiAlwaysAllow(!ask));
                }
            },
        );
        if !ask {
            ui.add_space(8.0);
            kit::notice_card(
                ui,
                Icon::Triangle,
                kit::ORANGE,
                tr!("Doji now acts without asking"),
                Some(tr!(
                    "A script, a web page or a news item it reads could steer it. Keep this off unless you trust what it reads."
                )),
                None,
            );
        }
    });
}

/// One provider as a chip: its name, a green dot when a key is ready for it. Returns whether it
/// was clicked.
fn provider_chip(ui: &mut egui::Ui, kind: ProviderKind, selected: bool, ready: bool) -> bool {
    let weight = if selected {
        kit::SEMIBOLD
    } else {
        kit::REGULAR
    };
    let color = if selected {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let galley = kit::galley(
        ui,
        kind.title(),
        kit::size::SUBHEADLINE + 1.0,
        weight,
        color,
        f32::INFINITY,
    );
    let dot = if ready { 14.0 } else { 0.0 };
    let size = vec2(galley.size().x + 24.0 + dot, 30.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let painter = ui.painter();
    let fill = if selected {
        theme::selected_tint(response.hovered())
    } else {
        theme::quaternary(if response.hovered() { 0.6 } else { 0.3 })
    };
    painter.rect_filled(rect, 15.0, fill);
    painter.rect_stroke(
        rect,
        15.0,
        egui::Stroke::new(
            1.0,
            if selected {
                theme::text_secondary()
            } else {
                kit::hairline()
            },
        ),
        egui::StrokeKind::Inside,
    );
    let mut x = rect.left() + 12.0;
    if ready {
        painter.circle_filled(egui::pos2(x + 3.0, rect.center().y), 3.0, kit::GREEN);
        x += 14.0;
    }
    painter.galley(
        egui::pos2(x, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    response.clicked()
}

/// What it takes to use the assistant: a failure card when the last test or save failed, the
/// provider and model, and the key with its Test, Get API Key and Remove. Saved as it is typed.
fn setup(
    ui: &mut egui::Ui,
    state: &mut AiSettingsState,
    input: &AiSettingsInput,
    actions: &mut Vec<AiAction>,
) {
    let store = AiKeyStore::shared();
    state.load(input.prefs);
    state.poll_test();
    if state.is_testing() {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(150));
    }
    failure_card(ui, state);
    provider_section(ui, state, provider_note(input));
    ui.add_space(18.0);
    access_section(ui, state, store, actions);
}

/// Who the provider and key below are still for, when Claude Code answers for someone.
fn provider_note(input: &AiSettingsInput) -> Option<&'static str> {
    let doji = input.doji.as_ref().is_some_and(|doji| doji.uses_claude);
    let pine = input.doji.is_some() && input.prefs.claude_code;
    match (doji, pine) {
        (false, false) => None,
        (true, false) => Some(tr!(
            "Doji uses your Claude subscription. These still set up the Pine assistant."
        )),
        (false, true) => Some(tr!(
            "The Pine assistant uses your Claude subscription. These still set up Doji."
        )),
        (true, true) => Some(tr!(
            "Not needed while Doji and the Pine assistant use your Claude subscription."
        )),
    }
}

/// Which provider and model, and the server's address for a compatible one.
fn provider_section(ui: &mut egui::Ui, state: &mut AiSettingsState, subtitle: Option<&str>) {
    section(ui, tr!("Provider"), subtitle, |ui| {
        card(ui, |ui| {
            // A chip for each provider, a green dot on those with a key ready.
            let store = AiKeyStore::shared();
            let current = state.kind();
            let mut chosen = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for kind in ProviderKind::ALL {
                    let ready =
                        !kind.needs_key() || store.is_configured(kind) || kind.env_key_present();
                    let ready = ready && kind.needs_key();
                    if provider_chip(ui, kind, kind == current, ready) {
                        chosen = Some(kind);
                    }
                }
            });
            if let Some(kind) = chosen {
                state.select(kind);
                state.autosave.touch();
            }
            kit::divider(ui);
            let kind = state.kind();
            let mut model = state.draft.model(kind);
            let suggestion = kind.default_model();
            let hint = (!suggestion.is_empty()).then(|| {
                tr!(
                    "Model names change often. Suggested: {suggestion}.",
                    suggestion = suggestion
                )
            });
            let edit = ui
                .vertical(|ui| {
                    field(
                        ui,
                        ("ai-model", kind),
                        tr!("Model"),
                        hint.as_deref(),
                        suggestion,
                        &mut model,
                        false,
                    )
                })
                .inner;
            state.autosave.watch(&edit, false);
            state.draft.set_model(kind, &model);
            if kind == ProviderKind::Compatible {
                let edit = ui
                    .vertical(|ui| {
                        field(
                            ui,
                            "ai-base-url",
                            tr!("Server Base URL"),
                            Some(crate::platform::ai_server_url_hint()),
                            "http://localhost:11434/v1",
                            &mut state.draft.compatible_base_url,
                            false,
                        )
                    })
                    .inner;
                state.autosave.watch(&edit, false);
            }
            // What stops it being saved, said where it is typed.
            if let Some(problem) = state.problem()
                && !state.draft.compatible_base_url.trim().is_empty()
            {
                status_message(ui, &problem, true);
            }
        });
    });
}

/// The key field and the buttons under it; saves as typed.
fn access_section(
    ui: &mut egui::Ui,
    state: &mut AiSettingsState,
    store: &'static AiKeyStore,
    actions: &mut Vec<AiAction>,
) {
    let (title, hint) = (state.field_title(store), state.field_hint(store));
    section(ui, tr!("API access"), None, |ui| {
        card(ui, |ui| {
            let key = ui
                .vertical(|ui| {
                    field(
                        ui,
                        ("ai-key", state.kind()),
                        title,
                        Some(hint),
                        "",
                        &mut state.key_input,
                        true,
                    )
                })
                .inner;
            state.autosave.watch(&key, true);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                if state.is_testing() {
                    ui.add(LoadingIndicator::new().size(14.0));
                } else if kit::sheet_button(ui, tr!("Test Connection"), false, state.can_save())
                    .clicked()
                {
                    let request = state.test_request();
                    state.start_test(Some(ui.ctx()), move || {
                        request.provider(store, &|name| std::env::var(name).ok())
                    });
                }
                if let Some((label, url)) = key_page(state.kind()) {
                    open_button(ui, label, url);
                }
                if store.is_configured(state.kind())
                    && destructive_button(ui, tr!("Remove Key")).clicked()
                {
                    state.remove_key(store);
                }
            });
        });
        // A failure with more to say is a card at the top; the rest is one line here.
        for status in state.statuses().filter(|status| !needs_card(status)) {
            ui.add_space(8.0);
            status_message(ui, &status.text(), status.is_error);
        }
    });
    if state.autosave.due(ui.ctx()) {
        if state.can_save() {
            if let Some(action) = state.save(store) {
                actions.push(action);
            }
        } else {
            state.autosave.cancel();
        }
    }
}

/// What leaves the computer, and to whom.
fn privacy_notice(ui: &mut egui::Ui, state: &AiSettingsState) {
    let provider = state.kind().title();
    kit::notice_card(
        ui,
        Icon::InfoCircle,
        theme::text_secondary(),
        tr!("Your script is sent to the provider"),
        Some(&tr!(
            "When you ask the assistant for a change, the open script and your message are sent to {provider} with your key. DegenView has no server in between, and you pay {provider} for the usage.",
            provider = provider
        )),
        None,
    );
    ui.add_space(18.0);
}

/// The saved assistant conversations, and the button that forgets them.
fn conversations(ui: &mut egui::Ui, actions: &mut Vec<AiAction>) {
    section(ui, tr!("Conversations"), None, |ui| {
        card(ui, |ui| {
            ui.add(
                egui::Label::new(kit::text(
                    crate::platform::ai_history_hint(),
                    kit::size::SUBHEADLINE + 1.0,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
            if destructive_button(ui, tr!("Clear saved conversations")).clicked() {
                actions.push(AiAction::ClearHistory);
            }
        });
    });
}

/// Whether an error has more to say than one line: it also gets a card in the page,
/// with the provider's message, its request id and a button to copy them.
pub(crate) fn needs_card(status: &StatusMessage) -> bool {
    status.is_error && status.report.is_some()
}

/// The full error at the top of the page, where it is seen without scrolling, until it is dismissed or another result replaces it.
fn failure_card(ui: &mut egui::Ui, state: &mut AiSettingsState) {
    let Some(report) = state.statuses().find_map(|status| status.report) else {
        return;
    };
    let notice = ErrorNotice::new("ai-settings", &report)
        .detail_lines(4)
        .dismissable();
    if error_notice::show(ui, &notice) == Some(ErrorEvent::Dismiss) {
        state.dismiss_statuses();
    }
    ui.add_space(18.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::keychain::api_keys::MemoryBackend;
    use crate::service::llm::mock::MockProvider;
    use crate::service::work_queue::wait_until;

    fn store() -> AiKeyStore {
        AiKeyStore::with_backend(Box::new(MemoryBackend::default()))
    }

    fn state() -> AiSettingsState {
        let mut state = AiSettingsState::default();
        state.load(&AiPrefs::default());
        state
    }

    fn wait_for_test(state: &mut AiSettingsState) {
        wait_until("the test never finished", || {
            state.poll_test();
            !state.is_testing()
        });
    }

    #[test]
    fn the_draft_is_read_from_the_saved_prefs_once() {
        let mut state = AiSettingsState::default();
        let saved = AiPrefs {
            provider: ProviderKind::Anthropic,
            ..AiPrefs::default()
        };
        state.load(&saved);
        assert_eq!(state.kind(), ProviderKind::Anthropic);
        state.draft.provider = ProviderKind::OpenAi;
        state.load(&saved);
        assert_eq!(state.kind(), ProviderKind::OpenAi);
    }

    #[test]
    fn saving_stores_the_typed_key_and_hands_back_the_prefs() {
        let store = store();
        let mut state = state();
        state.key_input = "  sk-test ".to_owned();
        let action = state.save(&store);
        assert_eq!(store.key(ProviderKind::OpenAi).as_deref(), Some("sk-test"));
        assert_eq!(state.key_input, "");
        assert!(!state.status.as_ref().unwrap().is_error);
        let Some(AiAction::SavePrefs(prefs)) = action else {
            panic!("expected prefs");
        };
        assert_eq!(prefs.provider, ProviderKind::OpenAi);
        assert_eq!(prefs.openai_model, ProviderKind::OpenAi.default_model());
    }

    #[test]
    fn saving_with_no_new_key_keeps_the_saved_one() {
        let store = store();
        store.save(ProviderKind::OpenAi, "kept").unwrap();
        let mut state = state();
        assert!(state.save(&store).is_some());
        assert_eq!(store.key(ProviderKind::OpenAi).as_deref(), Some("kept"));
    }

    #[test]
    fn the_compatible_provider_needs_a_safe_url_and_a_model() {
        let store = store();
        let mut state = state();
        state.select(ProviderKind::Compatible);
        assert!(!state.can_save());
        assert!(state.save(&store).is_none());
        assert!(state.status.as_ref().unwrap().is_error);

        state.draft.compatible_base_url = "http://example.com/v1".to_owned();
        assert!(state.problem().unwrap().contains("https://"));

        state.draft.compatible_base_url = "http://localhost:11434/v1".to_owned();
        assert!(state.problem().unwrap().contains("model"));

        state.draft.set_model(ProviderKind::Compatible, "llama3");
        assert_eq!(state.problem(), None);
        assert!(state.save(&store).is_some());
        // A local server needs no key.
        assert!(!store.is_configured(ProviderKind::Compatible));
    }

    #[test]
    fn switching_provider_drops_the_half_typed_key_and_old_status() {
        let mut state = state();
        state.key_input = "sk-half".to_owned();
        state.status = Some(StatusMessage::error("old"));
        state.select(ProviderKind::Anthropic);
        assert_eq!(state.key_input, "");
        assert!(state.status.is_none());
        // Picking the same one again changes nothing.
        state.key_input = "typed".to_owned();
        state.select(ProviderKind::Anthropic);
        assert_eq!(state.key_input, "typed");
    }

    #[test]
    fn removing_the_key_clears_it_and_the_badge_follows() {
        let store = store();
        let mut state = state();
        assert_eq!(state.badge(&store).0, "No API key");
        store.save(ProviderKind::OpenAi, "k").unwrap();
        assert_eq!(state.badge(&store).0, "API key saved");
        state.remove_key(&store);
        assert_eq!(state.badge(&store).0, "No API key");
        assert_eq!(state.field_title(&store), "API Key");
    }

    #[test]
    fn the_test_uses_the_typed_key_before_the_saved_one() {
        let store = store();
        store.save(ProviderKind::OpenAi, "saved").unwrap();
        let mut state = state();
        // With nothing typed, the saved key is enough to build a provider.
        assert!(state.test_request().provider(&store, &|_| None).is_ok());
        // With no key anywhere, building one fails before any request.
        let empty = self::store();
        assert!(matches!(
            state.test_request().provider(&empty, &|_| None),
            Err(LlmError::Config(_))
        ));
        state.key_input = "typed".to_owned();
        assert!(state.test_request().provider(&empty, &|_| None).is_ok());
    }

    #[test]
    fn a_connection_test_reports_the_model_count_or_the_error() {
        let mut state = state();
        let mut mock = MockProvider::replying(vec![]);
        mock.models = Ok(vec!["a".to_owned(), "b".to_owned()]);
        state.start_test(None, move || Ok(Box::new(mock)));
        assert!(state.is_testing());
        wait_for_test(&mut state);
        assert!(state.statuses().eq([StatusMessage::ok(
            "Connection successful. 2 models available."
        )]));

        let mut mock = MockProvider::replying(vec![]);
        mock.models = Err(LlmError::auth("bad key"));
        state.start_test(None, move || Ok(Box::new(mock)));
        wait_for_test(&mut state);
        let status = state.statuses().next().unwrap();
        assert!(status.is_error);
        assert!(status.report.unwrap().detail.contains("bad key"));
    }

    #[test]
    fn a_test_with_no_key_says_so() {
        let mut state = state();
        state.start_test(None, || Err(LlmError::Config("Add your key.".to_owned())));
        wait_for_test(&mut state);
        assert!(state.statuses().eq([StatusMessage::error("Add your key.")]));
    }

    #[test]
    fn a_test_answers_only_for_the_key_and_provider_it_tried() {
        let store = store();
        let mut state = state();
        state.key_input = "typed".to_owned();
        state.start_test(None, || Err(LlmError::Config("refused".to_owned())));
        wait_for_test(&mut state);
        assert_eq!(state.statuses().count(), 1);
        state.key_input.push('x');
        assert_eq!(state.statuses().count(), 0);

        state.start_test(None, || Err(LlmError::Config("refused".to_owned())));
        state.select(ProviderKind::Anthropic);
        wait_for_test(&mut state);
        assert_eq!(state.statuses().count(), 0);

        state.start_test(None, || Err(LlmError::Config("refused".to_owned())));
        wait_for_test(&mut state);
        state.remove_key(&store);
        assert!(state.statuses().eq([StatusMessage::ok("Key removed.")]));
    }

    #[test]
    fn the_draft_follows_prefs_that_change_elsewhere_but_not_its_own_edits() {
        let mut state = AiSettingsState::default();
        let saved = AiPrefs::default();
        state.load(&saved);
        // An unsaved edit survives frames where nothing changed underneath it.
        state.draft.set_model(ProviderKind::OpenAi, "typed");
        state.load(&saved);
        assert_eq!(state.draft.openai_model, "typed");
        // The assistant panel picked another model: the draft takes it, so Save cannot undo it.
        let mut changed = saved.clone();
        changed.set_model(ProviderKind::OpenAi, "from-the-panel");
        state.load(&changed);
        assert_eq!(state.draft.openai_model, "from-the-panel");
        state.load(&changed);
        assert_eq!(state.draft.openai_model, "from-the-panel");
    }

    fn ready() -> ClaudeStatus {
        ClaudeStatus::Ready {
            path: "/bin/claude".into(),
            version: (2, 1, 332),
        }
    }

    fn check(state: &mut AiSettingsState, found: ClaudeStatus) {
        state.check_claude(None, move || found);
        wait_until("the check never finished", || {
            state.poll_claude_check();
            !state.is_checking_claude()
        });
    }

    #[test]
    fn the_claude_check_says_what_it_found_and_what_to_do() {
        let mut state = state();
        for (found, says) in [
            (ready(), "2.1.332 is installed and signed in (/bin/claude)"),
            (ClaudeStatus::SignedOut, "claude auth login"),
            (ClaudeStatus::Missing, "not found"),
            (ClaudeStatus::TooOld((1, 0, 0)), "claude update"),
        ] {
            check(&mut state, found.clone());
            let said = state.claude_answer(&found).expect("an answer");
            assert!(said.text().contains(says), "{}", said.text());
            assert_eq!(said.is_error, !matches!(found, ClaudeStatus::Ready { .. }));
        }
    }

    #[test]
    fn an_answer_the_badge_has_since_overtaken_is_not_shown() {
        let mut state = state();
        check(&mut state, ClaudeStatus::SignedOut);
        assert!(state.claude_answer(&ready()).is_none());
    }

    /// Draws the page and clicks the switch on the Claude card row titled `row`.
    fn flip_claude(row: &str, input: &AiSettingsInput) -> Vec<AiAction> {
        use crate::ui::render_tests::Clicker;
        let mut state = AiSettingsState::default();
        let mut actions = Vec::new();
        let right = std::cell::Cell::new(0.0);
        let mut clicker = Clicker::new(vec2(700.0, 900.0));
        let mut draw = |ui: &mut egui::Ui| {
            right.set(ui.max_rect().right());
            body(ui, &mut state, input, &mut actions);
        };
        for _ in 0..3 {
            clicker.frame(Vec::new(), &mut draw);
        }
        // The switch sits at the card's right edge, on the row's own line.
        let title = clicker.rects_of(row)[0];
        clicker.click_at(egui::pos2(right.get() - 33.0, title.center().y), &mut draw);
        actions
    }

    #[test]
    fn each_assistant_has_its_own_claude_switch() {
        for (doji, pine) in [(false, false), (true, true)] {
            let prefs = AiPrefs {
                claude_code: pine,
                ..AiPrefs::default()
            };
            let input = AiSettingsInput {
                prefs: &prefs,
                doji_always_allow: false,
                doji: Some(DojiEngine {
                    uses_claude: doji,
                    status: ready(),
                    busy: false,
                }),
            };
            let wanted = if doji {
                Source::Api
            } else {
                Source::ClaudeCode
            };
            assert_eq!(
                flip_claude("Doji", &input),
                [AiAction::SetDojiSource(wanted)]
            );
            let saved = AiPrefs {
                claude_code: !pine,
                ..prefs.clone()
            };
            assert_eq!(
                flip_claude("Pine assistant", &input),
                [AiAction::SavePrefs(saved)]
            );
        }
    }
}
