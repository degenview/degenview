//! Settings ▸ AI Assistant: which provider and model the Pine Studio's assistant uses, and the
//! API key for it, set up in that order: pick the provider, enter its key, then pick one of the
//! models the provider lists for that key. The key goes to the Keychain through the shared
//! `AiKeyStore`; provider, model and server are the local `ai.prefs` setting, which the host saves
//! when this page asks. Every rule (what may be saved, what the badge says, when the list is asked
//! for) is a plain method tested against in-memory stores and a scripted provider.
//!
//! Doji alone can also answer through the user's own Claude Code; the card at the top turns that on
//! and checks that it is installed and signed in.

use crate::i18n::{tr, tr_n};
use crate::service::doji::claude::{self, Status as ClaudeStatus};
use crate::service::keychain::ai_keys::{self, AiKeyStore};
use crate::service::llm::models::{self, ModelList};
use crate::service::llm::prefs::AiPrefs;
use crate::service::llm::report::ErrorReport;
use crate::service::llm::{HttpProvider, LlmError, LlmProvider, ProviderKind, validate_base_url};
use crate::service::work_queue::{self, Pending};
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
use std::sync::Arc;

/// The model pull-down and its menu.
const MODEL_WIDTH: f32 = 340.0;

/// What the page asks the host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum AiAction {
    SavePrefs(AiPrefs),
    /// Doji acts without asking (`true`), or asks first (`false`). Sealed with the MCP settings, so
    /// the page sends it to the MCP host, not to the saved assistant preferences.
    SetDojiAlwaysAllow(bool),
    /// Forget every saved assistant conversation.
    ClearHistory,
}

pub struct AiSettingsInput<'a> {
    pub prefs: &'a AiPrefs,
    /// Doji does what it was granted without asking about deletes and saved scripts.
    pub doji_always_allow: bool,
    /// `None` where Claude Code cannot be run.
    pub doji: Option<DojiEngine>,
}

/// Where Doji's answers come from, for the Claude Code card.
#[derive(Clone, Debug, PartialEq)]
pub struct DojiEngine {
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
    /// The models last asked for, and of which provider.
    listing: Option<Listing>,
    connect: Connect,
    /// What is typed in the model menu's filter.
    model_filter: String,
    /// The last press of the Claude Code check button.
    claude_check: ConnectionTest<(), ClaudeStatus>,
    autosave: Autosave,
}

/// What a model list is asked of: the provider, and the server for a compatible one.
#[derive(Clone, Debug, PartialEq)]
pub struct ListRequest {
    kind: ProviderKind,
    base_url: String,
}

impl ListRequest {
    /// The provider to ask, with the saved or environment key. Reading the saved key may prompt, so
    /// this runs on the worker.
    pub fn provider(
        &self,
        store: &AiKeyStore,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Box<dyn LlmProvider>, LlmError> {
        let key = ai_keys::key_with(store, self.kind, env);
        let provider = HttpProvider::new(self.kind, &self.base_url, key)?;
        Ok(Box::new(provider))
    }
}

/// How the page reaches a provider; a test puts its own in.
#[derive(Clone)]
struct Connect(Arc<ConnectFn>);

type ConnectFn = dyn Fn(&ListRequest) -> Result<Box<dyn LlmProvider>, LlmError> + Send + Sync;

impl Default for Connect {
    fn default() -> Self {
        #[cfg(not(test))]
        let connect = |request: &ListRequest| {
            request.provider(AiKeyStore::shared(), &|name| std::env::var(name).ok())
        };
        // A page drawn by a test never calls a provider, whatever keys the machine has.
        #[cfg(test)]
        let connect = |_: &ListRequest| Err(LlmError::Config("no network in tests".to_owned()));
        Self(Arc::new(connect))
    }
}

struct Listing {
    of: ListRequest,
    list: ModelList,
    pending: Option<Pending<Result<Vec<String>, ErrorReport>>>,
}

/// Whether a request to `kind` has what it needs to be signed.
fn key_ready(store: &AiKeyStore, kind: ProviderKind) -> bool {
    !kind.needs_key() || store.is_configured(kind) || kind.env_key_present()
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
        // Another key may see other models.
        if !self.key_input.trim().is_empty() {
            self.listing = None;
        }
        self.key_input.clear();
        self.draft.set_model(kind, &self.draft.model(kind));
        Some(AiAction::SavePrefs(self.draft.clone()))
    }

    pub fn remove_key(&mut self, store: &AiKeyStore) {
        store.remove(self.kind());
        self.listing = None;
        self.key_input.clear();
        self.status = Some(StatusMessage::ok(tr!("Key removed.")));
    }

    /// What to ask for the draft's models, or `None` while the key or the server is missing.
    pub fn list_request(&self, store: &AiKeyStore) -> Option<ListRequest> {
        let kind = self.kind();
        let base_url = self.draft.base_url(kind);
        let server = kind != ProviderKind::Compatible || validate_base_url(base_url).is_ok();
        (server && key_ready(store, kind)).then(|| ListRequest {
            kind,
            base_url: base_url.to_owned(),
        })
    }

    /// Where the list for the draft stands.
    pub fn models(&self, store: &AiKeyStore) -> ModelList {
        let request = self.list_request(store);
        self.listing
            .as_ref()
            .filter(|listing| Some(&listing.of) == request.as_ref())
            .map(|listing| listing.list.clone())
            .unwrap_or_default()
    }

    /// Asks for the list on a worker, unless it was already asked of this provider; `poll_models`
    /// picks up the answer. The worker is one that may wait on the user, since building the
    /// provider may read the Keychain. Listing spends no tokens.
    pub fn load_models(&mut self, store: &AiKeyStore, repaint: Option<&egui::Context>) {
        let Some(request) = self.list_request(store) else {
            return;
        };
        if self.listing.as_ref().is_some_and(|l| l.of == request) {
            return;
        }
        let (connect, asked) = (self.connect.clone(), request.clone());
        let pending = work_queue::SNAPSHOTS.start(repaint.map(Into::into), move || {
            (connect.0)(&asked)
                .and_then(|provider| provider.list_models())
                .map(|ids| models::usable_chat_models(asked.kind, &ids))
                .map_err(|error| error.report())
        });
        self.listing = Some(Listing {
            of: request,
            list: ModelList::Loading,
            pending: Some(pending),
        });
    }

    pub fn poll_models(&mut self) {
        let Some(listing) = &mut self.listing else {
            return;
        };
        let Some(pending) = &mut listing.pending else {
            return;
        };
        let answer = pending.poll_or(|| {
            Err(ErrorReport::message(tr!(
                "The model list stopped unexpectedly."
            )))
        });
        if let Some(answer) = answer {
            listing.list = match answer {
                Ok(ids) => ModelList::Ready(ids),
                Err(report) => ModelList::Failed(report),
            };
            listing.pending = None;
        }
    }

    /// Drops the list, so it is asked for again.
    pub fn forget_models(&mut self) {
        self.listing = None;
    }

    /// Puts a list on the page as if the provider had sent it.
    #[cfg(test)]
    pub fn answer_models(&mut self, store: &AiKeyStore, list: ModelList) {
        self.listing = self.list_request(store).map(|of| Listing {
            of,
            list,
            pending: None,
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
    let claude = uses_claude(input);
    if let Some(engine) = &input.doji {
        claude_section(ui, state, input, engine, actions);
        ui.add_space(18.0);
    }
    // With Claude Code answering, the card above says whether Doji is ready. The line comes after
    // it, so the card's switch stays where it was pressed.
    if !claude {
        summary(ui, state);
        ui.add_space(18.0);
    }
    setup(ui, state, input, actions);
    permissions(ui, input, actions);
    // The card above says where things go when Claude Code answers.
    if !claude {
        privacy_notice(ui, state);
    }
    conversations(ui, actions);
}

/// The line above the provider and key while an API key answers: whether it is ready, and which model it asks.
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
        ClaudeStatus::OtherRoute => (tr!("Not your subscription"), Tone::Warning),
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
        ClaudeStatus::OtherRoute => StatusMessage::error(tr!(
            "Doji needs Claude Code to answer straight through a personal Claude Pro or Max plan. Team and Enterprise accounts, cloud providers, gateways and API keys are not used. Sign in with `claude auth login`, remove any such setup, then check again."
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

/// Whether Claude Code answers, where it can be run at all.
fn uses_claude(input: &AiSettingsInput) -> bool {
    input.prefs.claude_code
        && input
            .doji
            .as_ref()
            .is_some_and(|engine| engine.status != ClaudeStatus::Unavailable)
}

/// Doji on the user's own Claude subscription: the switch, what was found of Claude Code, and the
/// button that looks again.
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
    let mut switched = None;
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
                // Right to left: the switch at the edge, what was found beside it.
                let mut on = input.prefs.claude_code;
                if super::card::switch_enabled(ui, &mut on, !engine.busy) {
                    switched = Some(on);
                }
                let (text, tone) = claude_badge(&engine.status);
                kit::status_badge(ui, text, tone);
            },
            Some(|ui: &mut egui::Ui| {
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
    if let Some(on) = switched {
        // Onto what is saved, not the draft: a half-typed server stays unsaved.
        let mut prefs = input.prefs.clone();
        prefs.claude_code = on;
        state.draft.claude_code = on;
        actions.push(AiAction::SavePrefs(prefs));
    }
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
                "Doji asks first before it deletes charts, drawings, alerts or watchlists, or saves over a script. Turn this off to always allow them."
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

/// What it takes to use the assistant, in order: the provider, its key, then a model the provider
/// lists for that key. Saved as it is typed or picked.
fn setup(
    ui: &mut egui::Ui,
    state: &mut AiSettingsState,
    input: &AiSettingsInput,
    actions: &mut Vec<AiAction>,
) {
    let store = AiKeyStore::shared();
    state.load(input.prefs);
    state.poll_models();
    provider_section(ui, state, provider_note(input));
    ui.add_space(18.0);
    access_section(ui, state, store);
    ui.add_space(18.0);
    model_section(ui, state, store);
    if state.autosave.due(ui.ctx()) {
        if state.can_save() {
            if let Some(action) = state.save(store) {
                actions.push(action);
            }
        } else {
            state.autosave.cancel();
        }
    }
    // Not while something is being typed: half a server address is not one to call.
    if !state.autosave.is_pending() {
        state.load_models(store, Some(ui.ctx()));
    }
}

/// That the provider and key below are not in use, while Claude Code answers.
fn provider_note(input: &AiSettingsInput) -> Option<&'static str> {
    uses_claude(input).then(|| tr!("Not needed while Doji uses your Claude subscription."))
}

/// Which provider answers.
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
        });
    });
}

/// The server's address for a compatible provider, the key, and the buttons under it.
fn access_section(ui: &mut egui::Ui, state: &mut AiSettingsState, store: &'static AiKeyStore) {
    let (title, hint) = (state.field_title(store), state.field_hint(store));
    section(ui, tr!("API access"), None, |ui| {
        card(ui, |ui| {
            if state.kind() == ProviderKind::Compatible {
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
                // What stops it being saved, said where it is typed.
                if let Some(problem) = state.problem()
                    && !state.draft.compatible_base_url.trim().is_empty()
                {
                    status_message(ui, &problem, true);
                }
                kit::divider(ui);
            }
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
            let configured = store.is_configured(state.kind());
            let page = key_page(state.kind());
            if page.is_some() || configured {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    if let Some((label, url)) = page {
                        open_button(ui, label, url);
                    }
                    if configured && destructive_button(ui, tr!("Remove Key")).clicked() {
                        state.remove_key(store);
                    }
                });
            }
        });
        if let Some(status) = &state.status {
            ui.add_space(8.0);
            status_message(ui, &status.text(), status.is_error);
        }
    });
}

/// The model to ask: one the provider lists for the key, or a typed name it does not list.
fn model_section(ui: &mut egui::Ui, state: &mut AiSettingsState, store: &AiKeyStore) {
    section(ui, tr!("Model"), None, |ui| {
        card(ui, |ui| {
            let kind = state.kind();
            let ready = state.list_request(store).is_some();
            let list = state.models(store);
            let model = state.draft.model(kind);
            let mut event = None;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let current = (!model.is_empty()).then_some(model.as_str());
                let trigger = kit::picker_trigger(
                    ui,
                    MODEL_WIDTH,
                    kit::FIELD_HEIGHT,
                    current,
                    tr!("Choose a model"),
                    ready,
                );
                let popup = kit::menu_popup(&trigger).width(MODEL_WIDTH);
                kit::show_popup(&trigger, popup, |ui| {
                    kit::menu_scope(ui, MODEL_WIDTH);
                    ui.set_max_width(MODEL_WIDTH);
                    let filter = &mut state.model_filter;
                    event = kit::model_menu(ui, &list, &model, filter, MODEL_WIDTH);
                });
                if matches!(list, ModelList::Ready(_))
                    && kit::sheet_button(ui, tr!("Refresh"), false, true).clicked()
                {
                    state.forget_models();
                }
            });
            ui.add_space(8.0);
            let note = |ui: &mut egui::Ui, words: &str| {
                let words = kit::text(
                    words,
                    kit::size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_secondary(),
                );
                ui.add(egui::Label::new(words).wrap());
            };
            match &list {
                ModelList::Ready(ids) => note(
                    ui,
                    &tr_n!(
                        ids.len(),
                        "{count} model available.",
                        "{count} models available."
                    ),
                ),
                ModelList::Failed(report) => {
                    let notice = ErrorNotice::new("ai-models", report)
                        .detail_lines(4)
                        .retry(tr!("Try again"));
                    if error_notice::show(ui, &notice) == Some(ErrorEvent::Retry) {
                        state.forget_models();
                    }
                }
                ModelList::Loading => {
                    ui.horizontal(|ui| {
                        ui.add(LoadingIndicator::new().size(12.0));
                        note(ui, tr!("Loading models\u{2026}"));
                    });
                }
                ModelList::Unloaded if ready => {}
                ModelList::Unloaded if kind == ProviderKind::Compatible => {
                    note(
                        ui,
                        tr!("Enter the server's base URL above to see its models."),
                    );
                }
                ModelList::Unloaded => {
                    note(
                        ui,
                        tr!("Enter your API key above to see the models you can use."),
                    );
                }
            }
            match event {
                Some(kit::ModelMenuEvent::Pick(picked)) => {
                    state.draft.set_model(kind, &picked);
                    state.autosave.touch();
                }
                Some(kit::ModelMenuEvent::Retry) => state.forget_models(),
                None => {}
            }
        });
    });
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
            "When you ask Doji for a change, the open script and your message are sent to {provider} with your key. DegenView has no server in between, and you pay {provider} for the usage.",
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

    /// Asks for the list and waits for it, with `provider` answering.
    fn list(
        state: &mut AiSettingsState,
        store: &AiKeyStore,
        provider: impl Fn() -> MockProvider + Send + Sync + 'static,
    ) -> ModelList {
        state.connect = Connect(Arc::new(move |_| Ok(Box::new(provider()))));
        state.load_models(store, None);
        wait_until("the list never arrived", || {
            state.poll_models();
            state.models(store) != ModelList::Loading
        });
        state.models(store)
    }

    fn keyed() -> AiKeyStore {
        let store = store();
        store.save(ProviderKind::OpenAi, "sk-test").unwrap();
        store
    }

    fn listing(ids: &'static [&'static str]) -> impl Fn() -> MockProvider {
        move || {
            let mut provider = MockProvider::replying(vec![]);
            provider.models = Ok(ids.iter().map(|id| (*id).to_owned()).collect());
            provider
        }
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
        // The suggestion was not chosen, so none is kept and a later one replaces it.
        assert_eq!(prefs.openai_model, "");
        assert_eq!(
            prefs.model(ProviderKind::OpenAi),
            ProviderKind::OpenAi.default_model()
        );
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
    fn the_compatible_provider_needs_a_safe_url_and_takes_a_model_later() {
        let store = store();
        let mut state = state();
        state.select(ProviderKind::Compatible);
        assert!(!state.can_save());
        assert!(state.save(&store).is_none());
        assert!(state.status.as_ref().unwrap().is_error);

        state.draft.compatible_base_url = "http://example.com/v1".to_owned();
        assert!(state.problem().unwrap().contains("https://"));

        state.draft.compatible_base_url = "http://localhost:11434/v1".to_owned();
        assert_eq!(state.problem(), None);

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
    fn no_list_is_asked_for_until_there_is_a_key() {
        let store = store();
        let mut state = state();
        // A key in the environment would do; the rest of the test is about having none.
        if ProviderKind::OpenAi.env_key_present() {
            return;
        }
        assert_eq!(state.list_request(&store), None);
        state.load_models(&store, None);
        assert_eq!(state.models(&store), ModelList::Unloaded);
        state.key_input = "sk-test".to_owned();
        state.save(&store);
        assert!(state.list_request(&store).is_some());
    }

    #[test]
    fn the_list_offers_the_chat_models_the_key_may_use() {
        let store = keyed();
        let mut state = state();
        let found = list(&mut state, &store, listing(&["o3", "whisper-1", "gpt-5"]));
        assert_eq!(
            found,
            ModelList::Ready(vec!["gpt-5".to_owned(), "o3".to_owned()])
        );
    }

    #[test]
    fn a_refused_list_says_why_and_can_be_asked_again() {
        let store = keyed();
        let mut state = state();
        let found = list(&mut state, &store, || {
            let mut provider = MockProvider::replying(vec![]);
            provider.models = Err(LlmError::auth("bad key"));
            provider
        });
        assert!(matches!(found, ModelList::Failed(report) if report.detail.contains("bad key")));
        state.forget_models();
        assert_eq!(state.models(&store), ModelList::Unloaded);
        assert!(matches!(
            list(&mut state, &store, listing(&["gpt-5"])),
            ModelList::Ready(_)
        ));
    }

    #[test]
    fn a_new_or_removed_key_drops_the_list_it_was_not_asked_with() {
        let store = keyed();
        let mut state = state();
        list(&mut state, &store, listing(&["gpt-5"]));
        state.key_input = "sk-other".to_owned();
        state.save(&store);
        assert_eq!(state.models(&store), ModelList::Unloaded);
        list(&mut state, &store, listing(&["gpt-5"]));
        state.remove_key(&store);
        assert_eq!(state.models(&store), ModelList::Unloaded);
    }

    #[test]
    fn the_list_is_asked_with_the_saved_key_or_the_one_in_the_environment() {
        let store = store();
        let request = ListRequest {
            kind: ProviderKind::OpenAi,
            base_url: String::new(),
        };
        assert!(request.provider(&store, &|_| None).is_err());
        assert!(
            request
                .provider(&store, &|_| Some("sk-env".to_owned()))
                .is_ok()
        );
        store.save(ProviderKind::OpenAi, "sk-test").unwrap();
        assert!(request.provider(&store, &|_| None).is_ok());
    }

    #[test]
    fn a_list_belongs_to_the_provider_it_was_asked_of() {
        let store = keyed();
        store.save(ProviderKind::Anthropic, "sk-ant").unwrap();
        let mut state = state();
        list(&mut state, &store, listing(&["gpt-5"]));
        state.select(ProviderKind::Anthropic);
        assert_eq!(state.models(&store), ModelList::Unloaded);
    }

    #[test]
    fn a_compatible_server_is_asked_once_it_has_a_safe_address() {
        let store = store();
        let mut state = state();
        state.select(ProviderKind::Compatible);
        assert_eq!(state.list_request(&store), None);
        state.draft.compatible_base_url = "http://example.com/v1".to_owned();
        assert_eq!(state.list_request(&store), None);
        state.draft.compatible_base_url = "http://localhost:11434/v1".to_owned();
        assert!(state.list_request(&store).is_some());
        // The address is saved before a model is picked, so there is one to pick from.
        assert!(state.can_save());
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

    /// Draws the page and clicks the Claude card's switch.
    fn flip_claude(input: &AiSettingsInput) -> Vec<AiAction> {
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
        // The switch sits at the card's right edge, on the title's own line.
        let title = clicker.rects_of("Use my Claude subscription")[0];
        let y = title.center().y + 8.0;
        clicker.click_at(egui::pos2(right.get() - 33.0, y), &mut draw);
        actions
    }

    /// The whole flow through the page: the list arrives, the menu opens, a pick is saved. With
    /// `DEGENVIEW_GALLERY_DIR` set, the page and the open menu are written out to look at.
    #[test]
    fn a_model_picked_from_the_providers_list_is_saved() {
        use crate::ui::render_tests::Clicker;
        use crate::ui::theme::AppTheme;
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        // A server of the user's own needs no key, so nothing shared between tests is touched.
        let prefs = AiPrefs {
            provider: ProviderKind::Compatible,
            compatible_base_url: "http://localhost:11434/v1".to_owned(),
            ..AiPrefs::default()
        };
        let input = AiSettingsInput {
            prefs: &prefs,
            doji_always_allow: false,
            doji: None,
        };
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut state = AiSettingsState {
                connect: Connect(Arc::new(|_| {
                    Ok(Box::new(listing(&["llama3.2", "mistral", "qwen2.5"])()))
                })),
                ..AiSettingsState::default()
            };
            let mut actions = Vec::new();
            let mut clicker = Clicker::new(vec2(760.0, 1100.0));
            crate::ui::theme::apply(&clicker.context(), app_theme);
            let mut draw = |ui: &mut egui::Ui| body(ui, &mut state, &input, &mut actions);
            wait_until("the list never showed", || {
                clicker.frame(Vec::new(), &mut draw);
                clicker.words().iter().any(|w| w == "3 models available.")
            });
            clicker.save(&format!("settings-ai-models-{name}"), &mut draw);
            clicker.click_text("Choose a model", &mut draw);
            clicker.save(&format!("settings-ai-models-menu-{name}"), &mut draw);
            clicker.click_text("mistral", &mut draw);
            for _ in 0..3 {
                clicker.frame(Vec::new(), &mut draw);
            }
            assert!(!clicker.popup_open(), "a pick closes the menu");
            assert!(
                matches!(&actions[..], [AiAction::SavePrefs(saved)] if saved.compatible_model == "mistral"),
                "{actions:?}"
            );
        }
    }

    /// Turning the subscription off brings in the API key's status line; the switch must not move.
    #[test]
    fn the_claude_card_stays_put_when_its_switch_is_pressed() {
        use crate::ui::render_tests::Clicker;
        let at = |claude_code| {
            let prefs = AiPrefs {
                claude_code,
                ..AiPrefs::default()
            };
            let input = AiSettingsInput {
                prefs: &prefs,
                doji_always_allow: false,
                doji: Some(DojiEngine {
                    status: ready(),
                    busy: false,
                }),
            };
            let mut state = AiSettingsState::default();
            let mut actions = Vec::new();
            let mut clicker = Clicker::new(vec2(700.0, 900.0));
            let mut draw = |ui: &mut egui::Ui| body(ui, &mut state, &input, &mut actions);
            for _ in 0..3 {
                clicker.frame(Vec::new(), &mut draw);
            }
            clicker.rects_of("Use my Claude subscription")[0]
        };
        assert_eq!(at(true), at(false));
    }

    #[test]
    fn one_switch_turns_the_claude_subscription_on_and_off() {
        for on in [false, true] {
            let prefs = AiPrefs {
                claude_code: on,
                ..AiPrefs::default()
            };
            let input = AiSettingsInput {
                prefs: &prefs,
                doji_always_allow: false,
                doji: Some(DojiEngine {
                    status: ready(),
                    busy: false,
                }),
            };
            let saved = AiPrefs {
                claude_code: !on,
                ..prefs.clone()
            };
            assert_eq!(flip_claude(&input), [AiAction::SavePrefs(saved)]);
        }
    }
}
