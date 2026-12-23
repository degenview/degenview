//! The shared Pine alert editor for charts, Pine Studio and the Alerts window.

use crate::clock::now_ms;
use crate::i18n::{tr, tr_n};
use crate::model::alert::message::{self, AlertMessageContext};
use crate::model::alert::pine::{
    ChartKey, PineAlertFrequency, PineAlertSelector, PineAlertSnapshot, PineAlertState,
    PineAlertSubscription,
};
use crate::model::chart::{session_choice, synthetic::Construction};
use crate::model::pine::instance::PineInstance;
use crate::model::pine::script::{LocalScript, ScriptLanguage, ScriptType};
use crate::model::watchlist::new_id;
use crate::model::webhook::WebhookEndpoint;
use crate::service::work_queue::{self, Pending};
use crate::store::SharedStore;
use crate::store::scripts::{ScriptStore, hash_source, registry::LibraryRegistry};
use crate::ui::chart::symbol_picker::{self, ScriptPick, SymbolPicker};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::{theme, webhook::picker};
use degenview_market_core::{DataSource, InstrumentId, Timeframe};
use degenview_pine::builtins::alert::call::{AlertCallSite, AlertCapabilities};
use degenview_pine::compiler::{
    self,
    program::{InputDefinition, InputSchema, InputValue},
};
use degenview_pine::inputs::values::{self, InputEdit, InputValues};
use degenview_pine::syntax::token::{DiagnosticSeverity, Limits};
use eframe::egui::{self, Id, Ui};

const WIDTH: f32 = 480.0;
/// With the script's inputs beside the rest of the form.
const WIDE: f32 = 900.0;
/// The narrowest sheet that still has two columns of a usable width.
const MIN_WIDE: f32 = 760.0;
/// The room between the two columns.
const COLUMN_GAP: f32 = 32.0;
const GAP: f32 = 18.0;
/// The space `sheet::footer_split` leaves between the footer's items.
const FOOTER_GAP: f32 = 12.0;

#[derive(Clone, Debug, PartialEq)]
pub struct PineAlertMarket {
    pub symbol_key: String,
    pub timeframe: String,
    pub construction: Option<Construction>,
}

impl Default for PineAlertMarket {
    fn default() -> Self {
        Self {
            symbol_key: String::new(),
            timeframe: Timeframe::HOUR_1.interval().to_owned(),
            construction: None,
        }
    }
}

pub struct PineAlertEditorState {
    store: SharedStore,
    draft: PineAlertSubscription,
    creating: bool,
    legacy: bool,
    frozen_dependencies: bool,
    save_error: Option<String>,
    snapshot: PineAlertSnapshot,
    construction: Option<Construction>,
    selected: Option<PineAlertSelector>,
    values: InputValues,
    schema: InputSchema,
    capabilities: AlertCapabilities,
    frequency: PineAlertFrequency,
    message: Option<String>,
    expires_in_days: Option<u16>,
    compile: Option<Pending<Result<ScriptDescription, String>>>,
    language: ScriptLanguage,
    needs_compile: bool,
    update_requested: bool,
    updating: bool,
    current_script_error: Option<String>,
    update_error: Option<String>,
    /// The updated script has no alert to fire: the sheet says so in its footer.
    update_lacks_alerts: bool,
    library: Option<Vec<LocalScript>>,
    library_load: Option<Pending<Result<Vec<LocalScript>, String>>>,
    library_error: Option<String>,
    choosing_script: bool,
    custom_timeframe: Option<String>,
    market_picker: SymbolPicker,
    sends_to_webhooks: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PineAlertEditorOutcome {
    Save(Box<PineAlertSubscription>),
    Cancel,
    OpenWebhookSettings,
    OpenMarketSettings(DataSource),
}

struct ScriptDescription {
    source: String,
    name: String,
    language: ScriptLanguage,
    libraries: std::collections::BTreeMap<String, String>,
    schema: InputSchema,
    capabilities: AlertCapabilities,
}

impl PineAlertEditorState {
    pub fn from_chart(
        store: SharedStore,
        origin: ChartKey,
        instance: &PineInstance,
        market: PineAlertMarket,
    ) -> Self {
        let mut state = Self::from_script(
            store,
            instance.script_id.clone(),
            instance.name.clone(),
            instance.language,
            instance.source.to_string(),
            instance.inputs.clone(),
            Some(market),
        );
        state.draft.workspace_id = Some(origin.workspace_id);
        state.draft.chart_id = origin.chart_id;
        state.draft.instance_id = Some(instance.id);
        state
    }

    pub fn from_script(
        store: SharedStore,
        script_id: Option<String>,
        script_name: String,
        language: ScriptLanguage,
        source: String,
        inputs: std::collections::HashMap<String, crate::model::pine::instance::StoredInput>,
        market: Option<PineAlertMarket>,
    ) -> Self {
        let market = market.unwrap_or_default();
        let draft = PineAlertSubscription {
            id: new_id(),
            workspace_id: None,
            chart_id: 0,
            instance_id: None,
            script_id,
            script_name,
            source_hash: hash_source(&source),
            source,
            inputs,
            symbol_key: market.symbol_key,
            timeframe: market.timeframe,
            note: String::new(),
            state: PineAlertState::Active,
            created_at_ms: now_ms(),
            webhook_endpoint_ids: Vec::new(),
            snapshot: Some(PineAlertSnapshot {
                language,
                construction: market.construction,
                ..PineAlertSnapshot::default()
            }),
        };
        Self::new(store, draft, true)
    }

    pub fn from_library(store: SharedStore, market: Option<PineAlertMarket>) -> Self {
        let mut state = Self::from_script(
            store,
            None,
            String::new(),
            ScriptLanguage::Pine,
            String::new(),
            Default::default(),
            market,
        );
        state.choosing_script = true;
        state
    }

    pub fn for_edit(store: SharedStore, subscription: &PineAlertSubscription) -> Self {
        Self::new(store, subscription.clone(), false)
    }

    pub fn for_duplicate(store: SharedStore, subscription: &PineAlertSubscription) -> Self {
        let mut duplicate = subscription.clone();
        duplicate.id = new_id();
        duplicate.created_at_ms = now_ms();
        duplicate.state = PineAlertState::Active;
        if let Some(snapshot) = &mut duplicate.snapshot {
            snapshot.revision = 0;
            if snapshot.expires_at_ms.is_some_and(|time| time <= now_ms()) {
                snapshot.expires_at_ms = None;
            }
        }
        let mut state = Self::new(store, duplicate, true);
        state.frozen_dependencies = subscription.snapshot.is_some();
        state.selected = subscription
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.selector);
        state
    }

    fn new(store: SharedStore, draft: PineAlertSubscription, creating: bool) -> Self {
        let legacy = draft.snapshot.is_none();
        let mut snapshot = draft.snapshot.clone().unwrap_or_default();
        if legacy {
            snapshot.selector = PineAlertSelector::LegacyAll;
        }
        let selected = (!creating).then_some(snapshot.selector);
        let values = draft.input_values();
        let sends_to_webhooks = !draft.webhook_endpoint_ids.is_empty();
        let needs_compile = !draft.source.is_empty();
        let language = draft
            .snapshot
            .as_ref()
            .map_or(ScriptLanguage::Pine, |snapshot| snapshot.language);
        Self {
            custom_timeframe: None,
            language,
            market_picker: SymbolPicker::new(store.clone()),
            store,
            draft,
            creating,
            legacy,
            frozen_dependencies: !creating && !legacy,
            save_error: None,
            construction: snapshot.construction,
            selected,
            values,
            schema: InputSchema::default(),
            capabilities: AlertCapabilities::default(),
            frequency: snapshot.frequency,
            message: snapshot.message.clone(),
            expires_in_days: None,
            snapshot,
            compile: None,
            needs_compile,
            update_requested: false,
            updating: false,
            current_script_error: None,
            update_error: None,
            update_lacks_alerts: false,
            library: None,
            library_load: None,
            library_error: None,
            choosing_script: false,
            sends_to_webhooks,
        }
    }

    /// Preview a newer saved source and its linked libraries. The alert is only updated on Save.
    pub fn use_latest_script(&mut self) {
        self.update_requested = true;
    }

    pub fn set_save_error(&mut self, error: String) {
        self.save_error = Some(error);
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if self.choosing_script
            && self.library.is_none()
            && self.library_load.is_none()
            && self.library_error.is_none()
        {
            self.library_load = Some(work_queue::SCRIPTS.start(Some(ctx.into()), || {
                let mut store = ScriptStore::default_location()
                    .ok_or_else(|| tr!("The scripts folder isn't available.").to_owned())?;
                let mut scripts = store.all_scripts().map_err(|error| error.to_string())?;
                scripts.retain(|script| script.script_type != ScriptType::Library);
                scripts.sort_by_key(|script| script.name.to_lowercase());
                Ok(scripts)
            }));
        }
        if let Some(result) = self.library_load.as_mut().and_then(|pending| {
            pending.poll_or(|| Err(tr!("The scripts folder isn't available.").to_owned()))
        }) {
            self.library_load = None;
            match result {
                Ok(library) => self.library = Some(library),
                Err(error) => self.library_error = Some(error),
            }
        }
        if std::mem::take(&mut self.needs_compile) {
            let source = self.draft.source.clone();
            let name = self.draft.script_name.clone();
            let language = self.language;
            let frozen = self.frozen_dependencies.then(|| self.snapshot.clone());
            self.compile = Some(work_queue::SCRIPTS.start(Some(ctx.into()), move || {
                describe(source, name, language, frozen.as_ref())
            }));
        }
        if let Some(result) = self.compile.as_mut().and_then(|pending| {
            pending.poll_or(|| Err(tr!("The script could not be compiled.").to_owned()))
        }) {
            self.compile = None;
            if self.updating {
                self.updating = false;
                match result {
                    Ok(description)
                        if description.capabilities.has_alert_calls
                            || !description.capabilities.conditions.is_empty()
                            || self.selected == Some(PineAlertSelector::LegacyAll)
                                && description
                                    .capabilities
                                    .supports(PineAlertSelector::LegacyAll) =>
                    {
                        self.accept(description, true);
                    }
                    Ok(_) => self.update_lacks_alerts = true,
                    Err(error) => self.update_error = Some(error),
                }
            } else {
                match result {
                    Ok(description) => self.accept(description, false),
                    Err(error) => self.current_script_error = Some(error),
                }
            }
        }
        if self.compile.is_none() && std::mem::take(&mut self.update_requested) {
            let Some(script_id) = self.draft.script_id.clone() else {
                self.update_error = Some(tr!("The saved script is unavailable.").to_owned());
                return;
            };
            self.update_error = None;
            self.update_lacks_alerts = false;
            self.updating = true;
            self.compile = Some(work_queue::SCRIPTS.start(Some(ctx.into()), move || {
                let script = ScriptStore::default_location()
                    .and_then(|mut store| store.script(&script_id).ok().flatten())
                    .ok_or_else(|| tr!("The saved script is unavailable.").to_owned())?;
                describe(script.source, script.name, script.language, None)
            }));
        }
    }

    fn accept(&mut self, description: ScriptDescription, updating: bool) {
        if updating && let Some(PineAlertSelector::Condition(site)) = self.selected {
            self.selected = remap_condition(
                &self.capabilities.conditions,
                &description.capabilities.conditions,
                site,
            );
        }
        self.draft.source_hash = hash_source(&description.source);
        self.draft.source = description.source;
        self.draft.script_name = description.name;
        self.language = description.language;
        self.snapshot.language = description.language;
        self.snapshot.libraries = description.libraries;
        self.schema = description.schema;
        self.capabilities = description.capabilities;
        self.current_script_error = None;
        if self.creating || self.legacy || updating {
            self.values = values::prune_values(&self.values, &self.schema);
        }
        if self.selected.is_none() && self.creating && !updating {
            self.selected = match (
                self.capabilities.has_alert_calls,
                self.capabilities.conditions.as_slice(),
            ) {
                (true, []) => Some(PineAlertSelector::AnyAlertCall),
                (false, [site]) => Some(PineAlertSelector::Condition(site.site)),
                _ => None,
            };
        }
    }

    fn choose_script(&mut self, index: usize) {
        let Some(script) = self.library.as_ref().and_then(|scripts| scripts.get(index)) else {
            return;
        };
        self.draft.script_id = Some(script.id.clone());
        self.draft.script_name = script.name.clone();
        self.language = script.language;
        self.draft.source.clone_from(&script.source);
        self.selected = None;
        self.capabilities = AlertCapabilities::default();
        self.schema = InputSchema::default();
        self.values.clear();
        self.message = None;
        self.current_script_error = None;
        self.needs_compile = true;
    }

    fn market(
        &self,
    ) -> Option<(
        InstrumentId,
        degenview_market_core::market::session::SessionMode,
    )> {
        let (key, session) = session_choice::split(&self.draft.symbol_key);
        let (slug, symbol) = key.split_once(':')?;
        let source = DataSource::from_watchlist_slug(slug)?;
        (!symbol.is_empty()).then(|| (InstrumentId::new(source, symbol), session))
    }

    /// Whether the script, once checked, has nothing an alert can fire on: no `alert()` call, no
    /// `alertcondition()` and no legacy "all alerts" to keep. The footer says so in red and the
    /// form leaves out the condition.
    fn lacks_alerts(&self) -> bool {
        self.update_lacks_alerts
            || !self.needs_compile
                && self.compile.is_none()
                && self.current_script_error.is_none()
                && !self.draft.source.is_empty()
                && !self.capabilities.has_alert_calls
                && self.capabilities.conditions.is_empty()
                && !(self.selected == Some(PineAlertSelector::LegacyAll)
                    && self.capabilities.supports(PineAlertSelector::LegacyAll))
    }

    fn selector_is_valid(&self) -> bool {
        self.selected
            .is_some_and(|selector| self.capabilities.supports(selector))
    }

    fn frequency(&self) -> PineAlertFrequency {
        if matches!(self.selected, Some(PineAlertSelector::Condition(_)))
            || self.language == ScriptLanguage::Mql5
        {
            self.frequency
        } else {
            PineAlertFrequency::All
        }
    }

    fn can_save(&self) -> bool {
        self.compile.is_none()
            && !self.needs_compile
            && self.current_script_error.is_none()
            && self.selector_is_valid()
            && self.market().is_some_and(|(market, session)| {
                market.source.takes_indicators()
                    && Timeframe::parse(&self.draft.timeframe)
                        .is_ok_and(|timeframe| serves_timeframe(&market, session, timeframe))
            })
    }

    fn subscriptions_repeat(&self) -> bool {
        let subscriptions =
            degenview_market_core::lock::lock(&self.store).pine_subscriptions_cached();
        let timeframe = Timeframe::parse(&self.draft.timeframe).expect("validated timeframe");
        let symbol_key = self.symbol_key_for(timeframe);
        subscriptions.iter().any(|alert| {
            alert.id != self.draft.id
                && alert.is_active()
                && alert.symbol_key == symbol_key
                && Timeframe::parse(&alert.timeframe).ok() == Some(timeframe)
                && alert.source_hash == self.draft.source_hash
                && alert.snapshot.as_ref().is_some_and(|snapshot| {
                    Some(snapshot.selector) == self.selected
                        && snapshot.language == self.language
                        && snapshot.construction == self.snapshot.construction
                        && snapshot.libraries == self.snapshot.libraries
                        && (!(matches!(self.selected, Some(PineAlertSelector::Condition(_)))
                            || self.language == ScriptLanguage::Mql5)
                            || snapshot.frequency == self.frequency())
                })
                && alert.input_values() == self.values
        })
    }

    fn symbol_key_for(&self, timeframe: Timeframe) -> String {
        let (market, session) = self.market().expect("validated market");
        let shown = market
            .source
            .session_shown(&market.symbol, timeframe, session);
        session_choice::encode(&market.key(), shown)
    }

    fn save(&self) -> PineAlertEditorOutcome {
        let selector = self.selected.expect("validated selector");
        let condition = matches!(selector, PineAlertSelector::Condition(_));
        let mut alert = self.draft.clone();
        let timeframe = Timeframe::parse(&alert.timeframe).expect("validated timeframe");
        alert.timeframe = timeframe.interval();
        alert.symbol_key = self.symbol_key_for(timeframe);
        alert.note = alert.note.trim().to_owned();
        alert.inputs = self
            .values
            .iter()
            .map(|(key, value)| (key.clone(), value.into()))
            .collect();
        if !self.sends_to_webhooks {
            alert.webhook_endpoint_ids.clear();
        }
        alert.snapshot = Some(PineAlertSnapshot {
            language: self.language,
            selector,
            condition_title: self
                .capabilities
                .conditions
                .iter()
                .find(|site| selector == PineAlertSelector::Condition(site.site))
                .and_then(condition_title)
                .map(str::to_owned),
            frequency: self.frequency(),
            message: if condition {
                self.message.clone()
            } else {
                None
            },
            name: self.snapshot.name.trim().to_owned(),
            expires_at_ms: self
                .expires_in_days
                .map_or(self.snapshot.expires_at_ms, |days| {
                    Some(now_ms().saturating_add(i64::from(days) * 86_400_000))
                }),
            ..self.snapshot.clone()
        });
        PineAlertEditorOutcome::Save(Box::new(alert))
    }
}

fn describe(
    source: String,
    name: String,
    language: ScriptLanguage,
    frozen: Option<&PineAlertSnapshot>,
) -> Result<ScriptDescription, String> {
    match language {
        ScriptLanguage::Pine => {
            let program = match frozen {
                Some(snapshot) => compiler::compile(&source, Limits::default(), snapshot),
                None => compiler::compile(&source, Limits::default(), &LibraryRegistry),
            };
            if let Some(error) = program
                .diagnostics
                .iter()
                .find(|notice| notice.severity == DiagnosticSeverity::Error)
            {
                return Err(error.to_string());
            }
            let capabilities = program.alert_capabilities();
            Ok(ScriptDescription {
                source,
                name,
                language,
                libraries: program.alert_libraries(),
                schema: program.input_schema,
                capabilities,
            })
        }
        ScriptLanguage::Mql5 => {
            let libraries = match frozen {
                Some(snapshot) => snapshot.libraries.clone(),
                None => saved_mql_libraries(),
            };
            let (diagnostics, metadata) =
                crate::host::mql::compile::compile_with_files(&source, &libraries);
            if let Some(error) = diagnostics
                .iter()
                .find(|notice| notice.severity == DiagnosticSeverity::Error)
            {
                return Err(error.to_string());
            }
            let mut capabilities = AlertCapabilities::default();
            capabilities.has_alert_calls = crate::host::mql::compile::has_alert_call(&source);
            Ok(ScriptDescription {
                source,
                name,
                language,
                libraries,
                schema: crate::host::mql::inputs::schema(&metadata),
                capabilities,
            })
        }
    }
}

fn saved_mql_libraries() -> std::collections::BTreeMap<String, String> {
    let mut libraries = std::collections::BTreeMap::new();
    let Some(mut store) = ScriptStore::default_location() else {
        return libraries;
    };
    let Ok(scripts) = store.all_scripts() else {
        return libraries;
    };
    for script in scripts {
        if script.language == ScriptLanguage::Mql5 && script.script_type == ScriptType::Library {
            let file = format!(
                "{}.{}",
                script.name,
                script.language.extension_for(script.script_type)
            );
            libraries.insert(file, script.source);
        }
    }
    libraries
}

fn condition_title(site: &AlertCallSite) -> Option<&str> {
    site.title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
}

fn remap_condition(
    old: &[AlertCallSite],
    new: &[AlertCallSite],
    site: usize,
) -> Option<PineAlertSelector> {
    let title = condition_title(old.iter().find(|condition| condition.site == site)?)?;
    if old
        .iter()
        .filter(|condition| condition_title(condition) == Some(title))
        .count()
        != 1
    {
        return None;
    }
    let mut matching = new
        .iter()
        .filter(|condition| condition_title(condition) == Some(title));
    let replacement = matching.next()?;
    matching
        .next()
        .is_none()
        .then_some(PineAlertSelector::Condition(replacement.site))
}

fn serves_timeframe(
    market: &InstrumentId,
    session: degenview_market_core::market::session::SessionMode,
    timeframe: Timeframe,
) -> bool {
    match market.source {
        DataSource::CoinGecko
        | DataSource::CryptoCap
        | DataSource::Custom
        | DataSource::Formula => market.source.serves(timeframe),
        _ => market
            .venue_symbol()
            .in_session(session)
            .for_timeframe(timeframe)
            .plan(timeframe)
            .is_some(),
    }
}

/// The window the editor opens in: its title, and the size it asks for. Wide enough for the
/// script's inputs beside the form when it has some.
pub fn window_title(state: &PineAlertEditorState) -> &'static str {
    if state.creating {
        tr!("Create Script Alert")
    } else {
        tr!("Edit Script Alert")
    }
}

pub fn window_size(state: &PineAlertEditorState) -> [f32; 2] {
    if state.schema.inputs.iter().any(is_listed) {
        [WIDE, 720.0]
    } else {
        [symbol_picker::MIN_HOST_SIZE[0].max(WIDTH), 700.0]
    }
}

/// The smallest the window may be made: the market picker is a sheet over it and needs its room.
pub const MIN_WINDOW: [f32; 2] = symbol_picker::MIN_HOST_SIZE;

/// The editor as a sheet over the window it is drawn in (Pine Studio).
pub fn show_sheet(
    ctx: &egui::Context,
    state: &mut PineAlertEditorState,
    endpoints: &[WebhookEndpoint],
) -> Option<PineAlertEditorOutcome> {
    state.poll(ctx);
    let market_was_open = state.market_picker.is_open();
    let has_inputs = state.schema.inputs.iter().any(is_listed);
    let room = ctx.content_rect().width() - 24.0;
    let side_by_side = has_inputs && room >= MIN_WIDE;
    let width = if side_by_side { WIDE } else { WIDTH }.min(room).max(280.0);
    let max_height = (ctx.content_rect().height() - 216.0).clamp(120.0, 760.0);
    let title = window_title(state);
    let submit = submit_label(state);
    let mut outcome = None;
    let (_, escaped) = sheet::show_escapable(
        ctx,
        sheet::window_id(ctx, Id::unique("pine-alert-editor")),
        width,
        |ui| {
            ui.add_space(24.0);
            sheet::inset(ui, |ui| {
                // No badge: the title leads, as in the webhook sheet.
                sheet::header_with(ui, title, "", |_| {});
            });
            ui.add_space(GAP);
            let can_save = state.can_save();
            let ring = kit::focus::start_on(ctx, ui.scope_id().with("pine-focus"), None);
            scrolled(
                ui,
                state,
                endpoints,
                &mut outcome,
                ring,
                side_by_side,
                Some(max_height),
            );
            footer(ui, state, &mut outcome, submit, can_save);
        },
    );
    if market_was_open || state.market_picker.is_open() {
        show_market_picker(ctx, state).or(outcome)
    } else if escaped {
        Some(PineAlertEditorOutcome::Cancel)
    } else {
        outcome
    }
}

/// The editor drawn over a window of its own (see `window_size`): the form under the title, the
/// buttons pinned at the bottom.
pub fn show_window(
    ui: &mut Ui,
    state: &mut PineAlertEditorState,
    endpoints: &[WebhookEndpoint],
) -> Option<PineAlertEditorOutcome> {
    let ctx = ui.ctx().clone();
    state.poll(&ctx);
    let market_was_open = state.market_picker.is_open();
    let has_inputs = state.schema.inputs.iter().any(is_listed);
    let side_by_side = has_inputs && ui.available_width() >= MIN_WIDE;
    let id = sheet::window_id(&ctx, Id::unique("pine-alert-editor"));
    // All of this as the press found it: drawing the window closes what Esc closes.
    let popover = kit::popover::is_open(&ctx);
    let typing = kit::focus::was_typing(&ctx, id);
    let title = window_title(state);
    let submit = submit_label(state);
    let can_save = state.can_save();
    let ring = kit::focus::start_on(&ctx, id.with("pine-focus"), None);
    let mut outcome = None;
    let chrome = egui::Frame::new().fill(theme::chrome());
    egui::Panel::bottom(id.with("footer"))
        .frame(chrome)
        .show_separator_line(false)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            footer(ui, state, &mut outcome, submit, can_save);
        });
    egui::CentralPanel::default().frame(chrome).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(24.0);
        sheet::inset(ui, |ui| {
            sheet::header_with(ui, title, "", |_| {});
        });
        ui.add_space(GAP);
        scrolled(ui, state, endpoints, &mut outcome, ring, side_by_side, None);
    });
    kit::focus::note_typing(&ctx, id);
    let picker_open = market_was_open || state.market_picker.is_open();
    let escaped = !picker_open
        && !popover
        && !typing
        && !egui::Popup::is_any_open(&ctx)
        && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if picker_open {
        show_market_picker(&ctx, state).or(outcome)
    } else if escaped {
        Some(PineAlertEditorOutcome::Cancel)
    } else {
        outcome
    }
}

fn submit_label(state: &PineAlertEditorState) -> &'static str {
    if state.creating {
        tr!("Create")
    } else {
        tr!("Save")
    }
}

/// The form, and the script's inputs, in a scroll area under faded edges: at most `max_height`
/// tall, or the room there is.
fn scrolled(
    ui: &mut Ui,
    state: &mut PineAlertEditorState,
    endpoints: &[WebhookEndpoint],
    outcome: &mut Option<PineAlertEditorOutcome>,
    ring: bool,
    side_by_side: bool,
    max_height: Option<f32>,
) {
    kit::scroll::keep_bars_visible(ui);
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("pine-alert-fields", state.draft.id))
        .auto_shrink([false, max_height.is_some()]);
    if let Some(max_height) = max_height {
        area = area.max_height(max_height);
    }
    let area = area.show(ui, |ui| {
        fields(ui, state, endpoints, outcome, ring, side_by_side);
    });
    kit::scroll::fade_edges(
        ui.painter(),
        area.inner_rect,
        // What the form is on: the sheet, or the window of its own.
        if max_height.is_some() {
            theme::floating()
        } else {
            theme::chrome()
        },
        kit::scroll::Beyond::of(
            area.state.clamped_offset().y,
            area.content_size.y,
            area.inner_rect.height(),
        ),
    );
}

fn fields(
    ui: &mut Ui,
    state: &mut PineAlertEditorState,
    endpoints: &[WebhookEndpoint],
    outcome: &mut Option<PineAlertEditorOutcome>,
    ring: bool,
    side_by_side: bool,
) {
    let has_inputs = state.schema.inputs.iter().any(is_listed);
    sheet::inset(ui, |ui| {
        ui.add_space(2.0);
        if state.choosing_script {
            script_picker(ui, state);
        }
        if side_by_side {
            let column = (ui.available_width() - COLUMN_GAP) / 2.0;
            // The card of inputs takes the form's height from the frame before.
            let height_id = ui
                .scope_id()
                .with(("pine-alert-form-height", state.draft.id));
            let fill = ui.data(|data| data.get_temp::<f32>(height_id));
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = COLUMN_GAP;
                let left = ui.allocate_ui_with_layout(
                    egui::vec2(column, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(column);
                        form(ui, state, endpoints, outcome, ring);
                    },
                );
                let height = left.response.rect.height();
                if fill.is_none_or(|before| (before - height).abs() > 0.5) {
                    ui.data_mut(|data| data.insert_temp(height_id, height));
                    ui.ctx().request_repaint();
                }
                ui.allocate_ui_with_layout(
                    egui::vec2(column, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(column);
                        inputs_panel(ui, state, fill);
                    },
                );
            });
        } else {
            form(ui, state, endpoints, outcome, ring);
            if has_inputs {
                ui.add_space(GAP);
                inputs_panel(ui, state, None);
                ui.add_space(GAP);
            }
        }
        ui.add_space(10.0);
        label(
            ui,
            tr!("This alert keeps running if you close or change the chart."),
        );
        if let Some(error) = state.save_error.as_deref() {
            ui.add_space(GAP);
            note(ui, kit::RED, error);
        }
        ui.add_space(18.0);
    });
}

/// The note the footer keeps to the left of the two buttons: one at a time, the script's own
/// problem first.
fn footer(
    ui: &mut Ui,
    state: &mut PineAlertEditorState,
    outcome: &mut Option<PineAlertEditorOutcome>,
    submit: &str,
    can_save: bool,
) {
    // One note at a time, the script's own problem first.
    let footer_note = if state.lacks_alerts() {
        Some((
            kit::RED,
            tr!("The script has no alert() or alertcondition() calls."),
        ))
    } else if can_save && state.save_error.is_none() && state.subscriptions_repeat() {
        Some((
            kit::ORANGE,
            tr!("An active alert already uses these settings."),
        ))
    } else {
        None
    };
    // What the two buttons and the gaps around them take, so the note keeps to the rest.
    let buttons = kit::sheet_button_width(ui, submit, true)
        + kit::sheet_button_width(ui, tr!("Cancel"), false)
        + 2.0 * FOOTER_GAP;
    sheet::footer_split(
        ui,
        |ui| {
            if let Some((tint, words)) = footer_note {
                let room = (ui.available_width() - buttons).max(0.0);
                ui.allocate_ui_with_layout(
                    egui::vec2(room, kit::SHEET_BUTTON_HEIGHT),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_max_width(room);
                        ui.spacing_mut().item_spacing.x = 8.0;
                        crate::ui::icons::inline(ui, Icon::TriangleFill, 13.0, tint);
                        label(ui, words);
                    },
                );
            }
        },
        |ui| {
            if kit::sheet_button(ui, submit, true, can_save).clicked() {
                state.save_error = None;
                *outcome = Some(state.save());
            }
            if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                *outcome = Some(PineAlertEditorOutcome::Cancel);
            }
        },
    );
}

/// The caption over every control of the form, the same for a picker, a field and a text box.
/// Scoped so its zero line spacing does not reach the controls after it.
fn title(ui: &mut Ui, text: &str) {
    ui.scope(|ui| kit::field_title(ui, text));
}

/// A warning in one line: its triangle, then the words.
fn note(ui: &mut Ui, tint: egui::Color32, text: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        crate::ui::icons::inline(ui, Icon::TriangleFill, 13.0, tint);
        label(ui, text);
    });
}

fn label(ui: &mut Ui, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            text,
            size::CAPTION + 1.0,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

fn script_picker(ui: &mut Ui, state: &mut PineAlertEditorState) {
    title(ui, tr!("Script"));
    let picked = match &state.library {
        Some(scripts) if scripts.is_empty() => {
            label(ui, tr!("Open Pine Studio to create a script first."));
            None
        }
        Some(scripts) => {
            let labels: Vec<_> = std::iter::once(tr!("Choose a script…").to_owned())
                .chain(scripts.iter().map(|script| script.name.clone()))
                .collect();
            let selected = scripts
                .iter()
                .position(|script| Some(&script.id) == state.draft.script_id.as_ref())
                .map_or(0, |index| index + 1);
            kit::menu_picker_field(ui, ui.available_width(), &labels, selected, true)
                .and_then(|index| index.checked_sub(1))
        }
        None => {
            label(
                ui,
                state.library_error.as_deref().unwrap_or(tr!("Loading…")),
            );
            None
        }
    };
    if let Some(index) = picked {
        state.choose_script(index);
        ui.ctx().request_repaint();
    }
    ui.add_space(GAP);
}

fn market_fields(ui: &mut Ui, state: &mut PineAlertEditorState) {
    let market = state.market();
    kit::card_frame(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let width = (ui.available_width() * 0.3).clamp(78., 116.);
            let left = ui.available_width() - width - ui.spacing().item_spacing.x;
            let (rect, response) =
                ui.allocate_exact_size(egui::vec2(left, 58.), egui::Sense::click());
            let (symbol, source) = if let Some((instrument, _)) = &market {
                (
                    instrument
                        .source
                        .display_symbol(&instrument.symbol)
                        .to_string(),
                    instrument
                        .source
                        .name_beside(&instrument.symbol)
                        .to_string(),
                )
            } else {
                (tr!("Choose a market…").to_owned(), tr!("Market").to_owned())
            };
            let response = crate::ui::accessibility::label(response, &symbol)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(format!("{symbol} · {source}"));
            if response.hovered() || response.has_focus() {
                ui.painter()
                    .rect_filled(rect.expand(3.), 7., kit::primary(0.06));
            }
            let mut x = rect.left();
            if left > 147. {
                let badge = egui::Rect::from_center_size(
                    egui::pos2(x + 16., rect.center().y),
                    egui::Vec2::splat(32.),
                );
                if let Some((instrument, _)) = &market {
                    kit::ticker_icon(ui, badge, &instrument.symbol, &symbol, instrument.source);
                    kit::source_badge(ui, badge, instrument.source);
                } else {
                    kit::paint_card_badge(ui, badge, Icon::Globe);
                }
                x += 47.;
            }
            let room = (rect.right() - x - 21.).max(1.);
            let name = kit::galley(
                ui,
                &symbol,
                size::BODY + 1.,
                SEMIBOLD,
                theme::text_primary(),
                room,
            );
            let venue = kit::galley(
                ui,
                &source,
                size::CAPTION + 1.,
                REGULAR,
                theme::text_secondary(),
                room,
            );
            let top = rect.center().y - (name.size().y + venue.size().y + 2.) / 2.;
            let next = top + name.size().y + 2.;
            let arrow = egui::pos2(x + name.size().x + 10., top + name.size().y / 2.);
            ui.painter()
                .galley(egui::pos2(x, top), name, theme::text_primary());
            ui.painter()
                .galley(egui::pos2(x, next), venue, theme::text_secondary());
            crate::ui::icons::paint(
                ui.painter(),
                egui::Rect::from_center_size(arrow, egui::Vec2::splat(13.)),
                Icon::ChevronDown,
                theme::text_secondary(),
            );
            if response.clicked() {
                let current = market
                    .as_ref()
                    .map_or("", |(instrument, _)| instrument.symbol.as_str());
                state.market_picker.open_for_script(
                    current,
                    market.as_ref().map(|(instrument, _)| instrument.source),
                );
                ui.ctx().request_repaint();
            }
            ui.allocate_ui_with_layout(
                egui::vec2(width, 58.),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.add_space(2.);
                    title(ui, tr!("Timeframe"));
                    timeframe_picker(ui, state);
                },
            );
        });
        if let Some((instrument, session)) = &market
            && Timeframe::parse(&state.draft.timeframe).is_ok_and(Timeframe::is_intraday)
        {
            let sessions = instrument.source.session_choices(&instrument.symbol);
            if sessions.len() > 1 {
                let labels: Vec<_> = sessions
                    .iter()
                    .map(|s| crate::model::labels::session_name(*s).to_owned())
                    .collect();
                let selected = sessions
                    .iter()
                    .position(|item| item == session)
                    .unwrap_or(0);
                ui.add_space(12.);
                if let Some(index) = choice(ui, tr!("Session"), &labels, selected) {
                    state.draft.symbol_key =
                        session_choice::encode(&instrument.key(), sessions[index]);
                }
            }
        }
        if let Some(construction) = state.construction {
            let labels = [
                tr!("Standard bars").to_owned(),
                crate::model::labels::chart_type(construction.chart_type()).to_owned(),
            ];
            ui.add_space(12.);
            if let Some(index) = choice(
                ui,
                tr!("Chart type"),
                &labels,
                usize::from(state.snapshot.construction.is_some()),
            ) {
                state.snapshot.construction = (index == 1).then_some(construction);
            }
        }
    });
    if market
        .as_ref()
        .is_some_and(|(instrument, _)| !instrument.source.takes_indicators())
    {
        label(ui, tr!("Script alerts are unavailable for this market."));
    }
    match (Timeframe::parse(&state.draft.timeframe), market) {
        (Err(_), _) => label(ui, tr!("Enter a timeframe such as 15m, 1h or 1D.")),
        (Ok(timeframe), Some((market, session)))
            if market.source.takes_indicators()
                && !serves_timeframe(&market, session, timeframe) =>
        {
            label(
                ui,
                &tr!(
                    "{source} has no {interval} candles",
                    source = market.source.name_beside(&market.symbol),
                    interval = timeframe.label()
                ),
            );
        }
        _ => {}
    }
    ui.add_space(GAP);
}

/// Keep the current interval in one control. Custom entry replaces the preset picker.
fn timeframe_picker(ui: &mut Ui, state: &mut PineAlertEditorState) {
    let id = ui.make_persistent_id("custom-interval");
    let parsed = Timeframe::parse(&state.draft.timeframe).ok();
    let Some(current) = parsed.filter(|_| state.custom_timeframe.is_none()) else {
        let focused = ui.memory(|m| m.has_focus(id));
        let response = kit::input_frame(focused)
            .show(ui, |ui| {
                ui.set_height(kit::FIELD_HEIGHT);
                ui.horizontal_centered(|ui| {
                    kit::plain_field(
                        ui,
                        id,
                        &mut state.draft.timeframe,
                        "15m",
                        size::BODY,
                        REGULAR,
                        ui.available_width(),
                    )
                })
                .inner
            })
            .inner;
        if kit::focus::left_by_escape(&response) {
            if let Some(previous) = state.custom_timeframe.take() {
                state.draft.timeframe = previous;
            }
        } else if response.lost_focus() && Timeframe::parse(&state.draft.timeframe).is_ok() {
            state.custom_timeframe = None;
        }
        return;
    };
    let mut choices = Timeframe::PRESETS.to_vec();
    let selected = choices
        .iter()
        .position(|item| *item == current)
        .unwrap_or_else(|| {
            choices.push(current);
            choices.len() - 1
        });
    let mut labels: Vec<_> = choices.iter().map(|timeframe| timeframe.label()).collect();
    labels.push(tr!("Custom").to_owned());
    if let Some(index) = kit::menu_picker_field(ui, ui.available_width(), &labels, selected, true) {
        if let Some(timeframe) = choices.get(index) {
            state.draft.timeframe = timeframe.interval().to_owned();
        } else {
            state.custom_timeframe = Some(state.draft.timeframe.clone());
            ui.memory_mut(|m| m.request_focus(id));
        }
    }
}

/// A caption over a pull-down as tall as the fields beside it, as in the webhook sheet.
fn choice(ui: &mut Ui, caption: &str, labels: &[String], selected: usize) -> Option<usize> {
    title(ui, caption);
    kit::menu_picker_field(ui, ui.available_width(), labels, selected, true)
}

fn show_market_picker(
    ctx: &egui::Context,
    state: &mut PineAlertEditorState,
) -> Option<PineAlertEditorOutcome> {
    match state.market_picker.show_for_script(ctx)? {
        ScriptPick::Market(instrument) => {
            let (previous, previous_session) = state.market().unzip();
            let session = if previous
                .as_ref()
                .is_some_and(|previous| previous.is_same_market(&instrument))
            {
                previous_session.unwrap_or_default()
            } else {
                Default::default()
            };
            state.draft.symbol_key = session_choice::encode(&instrument.key(), session);
            ctx.request_repaint();
            None
        }
        ScriptPick::Settings(source) => Some(PineAlertEditorOutcome::OpenMarketSettings(source)),
    }
}

fn signal_fields(ui: &mut Ui, state: &mut PineAlertEditorState) {
    if state.lacks_alerts() {
        // The footer says why there is no condition to pick; only other notes stay here.
        let notes = [
            state
                .capabilities
                .strategy_order_fills_unavailable
                .then(|| tr!("Strategy order fills are unavailable as alert conditions.")),
            state.update_error.as_deref(),
        ];
        if notes.iter().any(Option::is_some) {
            for note in notes.into_iter().flatten() {
                label(ui, note);
            }
            ui.add_space(GAP);
        }
        return;
    }
    if !state.selector_is_valid()
        && state.capabilities.conditions.is_empty()
        && !state.capabilities.has_alert_calls
    {
        title(ui, tr!("Condition"));
    }
    if state.needs_compile || state.compile.is_some() {
        label(ui, tr!("Checking…"));
    } else if let Some(error) = &state.current_script_error {
        label(ui, error);
    } else if state.draft.source.is_empty() {
        label(ui, tr!("Choose a script to see its alert conditions."));
    } else {
        trigger_picker(ui, state);
    }
    if state.capabilities.strategy_order_fills_unavailable {
        label(
            ui,
            tr!("Strategy order fills are unavailable as alert conditions."),
        );
    }
    if let Some(error) = &state.update_error {
        label(ui, error);
    }
    ui.add_space(GAP);
}

fn trigger_picker(ui: &mut Ui, state: &mut PineAlertEditorState) {
    let mut options = vec![(None, tr!("Choose a condition…").to_owned())];
    if (state.legacy || state.selected == Some(PineAlertSelector::LegacyAll))
        && state.capabilities.supports(PineAlertSelector::LegacyAll)
    {
        options.push((
            Some(PineAlertSelector::LegacyAll),
            tr!("All script alerts (legacy)").to_owned(),
        ));
    }
    if state.capabilities.has_alert_calls {
        options.push((
            Some(PineAlertSelector::AnyAlertCall),
            tr!("Any alert() function call").to_owned(),
        ));
    }
    for site in &state.capabilities.conditions {
        let name = condition_title(site);
        let duplicate = state
            .capabilities
            .conditions
            .iter()
            .filter(|condition| condition_title(condition) == name)
            .count()
            > 1;
        let name = name.unwrap_or(tr!("Untitled condition"));
        let label = if duplicate {
            tr!(
                "{name} · line {line}:{column}",
                name = name,
                line = site.range.start.line,
                column = site.range.start.column
            )
        } else {
            name.to_owned()
        };
        options.push((Some(PineAlertSelector::Condition(site.site)), label));
    }
    let labels: Vec<_> = options.iter().map(|(_, label)| label.clone()).collect();
    let selected = options
        .iter()
        .position(|(selector, _)| *selector == state.selected)
        .unwrap_or(0);
    title(ui, tr!("Condition"));
    if let Some(index) = kit::menu_picker_field(ui, ui.available_width(), &labels, selected, true)
        && options[index].0 != state.selected
    {
        state.selected = options[index].0;
        state.message = None;
        state.frequency = PineAlertFrequency::OncePerBarClose;
    }
    match state.selected {
        Some(PineAlertSelector::Condition(site)) => {
            let default = state
                .capabilities
                .conditions
                .iter()
                .find(|condition| condition.site == site)
                .and_then(|item| item.message.clone())
                .unwrap_or_default();
            condition_message(ui, state, site, default);
        }
        Some(PineAlertSelector::AnyAlertCall) if state.language == ScriptLanguage::Mql5 => {}
        Some(PineAlertSelector::AnyAlertCall | PineAlertSelector::LegacyAll) => {
            ui.add_space(8.0);
            label(ui, tr!("The script sets the message and frequency."));
        }
        None => {}
    }
}

fn condition_message(ui: &mut Ui, state: &mut PineAlertEditorState, site: usize, default: String) {
    ui.add_space(GAP);
    title(ui, tr!("Message"));
    let mut text = state.message.clone().unwrap_or_else(|| default.clone());
    let id = ui.make_persistent_id(("message", state.draft.id, site));
    let focused = ui.memory(|m| m.has_focus(id));
    let response = kit::input_frame(focused)
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.add(
                crate::ui::kit::TextEdit::multiline(&mut text)
                    .id(id)
                    .frame(egui::Frame::NONE)
                    .font(egui::FontId::proportional(size::BODY))
                    .desired_width(f32::INFINITY)
                    .desired_rows(2),
            )
        })
        .inner;
    kit::focus::left_by_escape(&response);
    if response.changed() {
        state.message = (text != default).then(|| text.clone());
    }
    let placeholders = message::SUPPORTED_PLACEHOLDERS
        .map(|name| format!("{{{{{name}}}}}"))
        .join(", ");
    response.on_hover_text(tr!(
        "Available placeholders: {placeholders}",
        placeholders = placeholders
    ));
    if text.contains("{{")
        && let Some((market, _)) = state.market()
    {
        let sample = message::render(
            &text,
            &AlertMessageContext {
                ticker: Some(market.canonical_symbol()),
                exchange: Some(market.source.display_name().to_owned()),
                interval: Timeframe::parse(&state.draft.timeframe)
                    .ok()
                    .map(|timeframe| message::trading_view_interval(&timeframe.interval())),
                now_ms: now_ms(),
                ..AlertMessageContext::default()
            },
        );
        ui.add_space(4.0);
        label(ui, &tr!("Preview: {message}", message = sample));
    }
}

fn frequency_row(ui: &mut Ui, state: &mut PineAlertEditorState) {
    let frequencies = [
        (PineAlertFrequency::OnlyOnce, tr!("Only once")),
        (PineAlertFrequency::OncePerBar, tr!("Once per bar")),
        (
            PineAlertFrequency::OncePerBarClose,
            tr!("Once per bar close"),
        ),
        (PineAlertFrequency::All, tr!("Every update")),
    ];
    let labels = frequencies.map(|(_, label)| label.to_owned());
    let selected = frequencies
        .iter()
        .position(|(item, _)| *item == state.frequency)
        .unwrap_or(2);
    if let Some(index) = choice(ui, tr!("Frequency"), &labels, selected) {
        state.frequency = frequencies[index].0;
    }
}

fn details(ui: &mut Ui, state: &mut PineAlertEditorState) {
    let user_frequency = matches!(state.selected, Some(PineAlertSelector::Condition(_)))
        || (state.language == ScriptLanguage::Mql5 && state.capabilities.has_alert_calls);
    if user_frequency {
        ui.columns(2, |columns| {
            frequency_row(&mut columns[0], state);
            expiration(
                &mut columns[1],
                &mut state.snapshot,
                &mut state.expires_in_days,
            );
        });
    } else {
        expiration(ui, &mut state.snapshot, &mut state.expires_in_days);
    }
    ui.add_space(GAP);
    title(ui, tr!("Alert name"));
    let id = ui.make_persistent_id(("alert-name", state.draft.id));
    let focused = ui.memory(|m| m.has_focus(id));
    let name = kit::input_frame(focused)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(kit::FIELD_HEIGHT);
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                crate::ui::icons::inline(ui, Icon::Tag, 14.0, theme::text_secondary());
                let width = ui.available_width();
                kit::plain_field(
                    ui,
                    id,
                    &mut state.snapshot.name,
                    &state.draft.script_name,
                    size::BODY,
                    REGULAR,
                    width,
                )
            })
            .inner
        })
        .inner;
    kit::focus::left_by_escape(&name);
    ui.add_space(GAP);
}

fn fold(
    ui: &mut Ui,
    id: Id,
    caption: &str,
    notes: &[String],
    ring: bool,
    body: impl FnOnce(&mut Ui),
) {
    let mut open =
        egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, false);
    if kit::disclosure::row(
        ui,
        id.with("toggle"),
        open.is_open(),
        caption,
        "",
        notes,
        ring,
    )
    .clicked()
    {
        open.toggle(ui);
    }
    open.show_body_unindented(ui, |ui| {
        egui::Frame::new()
            .inner_margin(egui::Margin {
                left: 14,
                right: 14,
                top: 2,
                bottom: 12,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                body(ui);
            });
    });
}

fn is_listed(input: &InputDefinition) -> bool {
    // A colour only paints the script's plots; it cannot change when an alert fires, so the sheet
    // neither lists it nor counts it. It keeps its value and the script still runs with it.
    !matches!(input.default_value, InputValue::Color(_))
}

/// Everything but the script's inputs: the market, the signal, how and when it is delivered.
fn form(
    ui: &mut Ui,
    state: &mut PineAlertEditorState,
    endpoints: &[WebhookEndpoint],
    outcome: &mut Option<PineAlertEditorOutcome>,
    ring: bool,
) {
    market_fields(ui, state);
    signal_fields(ui, state);
    details(ui, state);
    delivery(ui, state, endpoints, outcome, ring);
}

/// The script's own settings in a card of their own, its top level with the market card beside
/// it, and "Reset to Defaults" under the card. `fill` is the height of the column beside it, when
/// there is one: the card and the button then run its whole height and the inputs scroll inside
/// the card when they are more than fit. Alone in the sheet, the card is as tall as its inputs and
/// the sheet scrolls.
fn inputs_panel(ui: &mut Ui, state: &mut PineAlertEditorState, fill: Option<f32>) {
    ui.scope(|ui| inputs_card(ui, state, fill));
}

/// [`inputs_panel`] in a scope of its own, so its spacing stays with it.
fn inputs_card(ui: &mut Ui, state: &mut PineAlertEditorState, fill: Option<f32>) {
    // What the card and the button take besides the list: the card's hairline above and below,
    // its caption, the line under the caption, the space after the last row and the button with
    // the gap over it.
    const CHROME: f32 =
        2.0 + INPUTS_HEADER + 1.0 + INPUTS_BOTTOM + RESET_GAP + kit::SHEET_BUTTON_HEIGHT;
    ui.spacing_mut().item_spacing.y = 0.0;
    kit::card_frame(false).inner_margin(0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        let header = egui::vec2(ui.available_width(), INPUTS_HEADER);
        ui.allocate_ui_with_layout(
            header,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_size(header);
                ui.add_space(INPUTS_INSET);
                ui.label(kit::text(
                    tr!("Script inputs"),
                    size::SUBHEADLINE + 1.0,
                    kit::MEDIUM,
                    theme::text_primary(),
                ));
            },
        );
        kit::divider(ui);
        match fill {
            Some(height) => {
                let list = (height - CHROME).max(INPUTS_ROW * 3.0);
                // Whether the list overflowed the frame before: its bar then takes the room the
                // rows keep at the right, so the controls stay level with the card's other edge.
                let overflow_id = ui
                    .scope_id()
                    .with(("pine-alert-inputs-overflow", state.draft.id));
                let overflows = ui.data(|data| data.get_temp::<bool>(overflow_id)) == Some(true);
                let bars = &mut ui.spacing_mut().scroll;
                bars.bar_inner_margin = 4.0;
                bars.bar_outer_margin = INPUTS_INSET - 4.0 - bars.bar_width;
                let area = egui::ScrollArea::vertical()
                    .id_salt(("pine-alert-inputs", state.draft.id))
                    .min_scrolled_height(list)
                    .max_height(list)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let right = if overflows { 0.0 } else { INPUTS_INSET };
                        input_rows(ui, state, right);
                    });
                let overflowing = area.content_size.y > area.inner_rect.height() + 0.5;
                if overflowing != overflows {
                    ui.data_mut(|data| data.insert_temp(overflow_id, overflowing));
                    ui.ctx().request_repaint();
                }
                kit::scroll::fade_edges(
                    ui.painter(),
                    area.inner_rect,
                    theme::card_fill(false),
                    kit::scroll::Beyond::of(
                        area.state.clamped_offset().y,
                        area.content_size.y,
                        area.inner_rect.height(),
                    ),
                );
            }
            None => input_rows(ui, state, INPUTS_INSET),
        }
        ui.add_space(INPUTS_BOTTOM);
    });
    ui.add_space(RESET_GAP);
    let modified = state
        .schema
        .inputs
        .iter()
        .filter(|input| is_listed(input))
        .any(|input| state.values.contains_key(&input.id));
    if kit::sheet_button(ui, tr!("Reset to Defaults"), false, modified).clicked() {
        values::apply_edit(&mut state.values, &state.schema, InputEdit::Reset);
    }
}

/// The inset of the inputs card's words and controls from its edges.
const INPUTS_INSET: f32 = 14.0;
/// The inputs card's caption strip, one row of the list, and the space under the last row.
const INPUTS_HEADER: f32 = 40.0;
const INPUTS_ROW: f32 = 36.0;
const INPUTS_BOTTOM: f32 = 6.0;
/// The space between the inputs card and the button under it.
const RESET_GAP: f32 = 12.0;
/// The info icon after the title of an input with a tooltip, and the space before it.
const INFO_SIZE: f32 = 13.0;
const INFO_GAP: f32 = 5.0;

/// The listed inputs as a settings list: each group under its caption, one row per input, and
/// the inputs that share an `inline` on one row, as the script lays them out. `right` is the room
/// kept at the right of the controls.
fn input_rows(ui: &mut Ui, state: &mut PineAlertEditorState, right: f32) {
    let mut edits = Vec::new();
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: INPUTS_INSET as i8,
            right: right as i8,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            for section in crate::pine_studio::inputs::sections(&state.schema.inputs, is_listed) {
                match section.title {
                    Some(group) => {
                        ui.add_space(14.0);
                        ui.label(kit::text(
                            group,
                            size::CAPTION + 1.0,
                            kit::MEDIUM,
                            theme::text_secondary(),
                        ));
                        ui.add_space(2.0);
                    }
                    None => ui.add_space(2.0),
                }
                for (index, row) in section.rows.into_iter().enumerate() {
                    if index > 0 {
                        kit::divider(ui);
                    }
                    input_row(ui, &state.schema, &state.values, row, &mut edits);
                }
            }
        });
    for (id, value) in edits {
        values::apply_edit(&mut state.values, &state.schema, InputEdit::Set(id, value));
    }
}

/// The least room the first input's title keeps beside its row's controls. A row whose controls
/// leave it less goes under the title instead.
const TITLE_MIN: f32 = 96.0;

/// One row of the list: the first input's title at the left, every control at the right in the
/// order the script declares them, each after its own title when it is not the first. A row
/// whose controls do not fit beside the title (a script's `inline` can hold five of them) puts
/// the title on a line of its own and lets the controls wrap under it, so nothing leaves the card.
/// An input the script greys out (its `active`) shows its value but cannot be changed.
fn input_row(
    ui: &mut Ui,
    schema: &InputSchema,
    values: &InputValues,
    row: Vec<&InputDefinition>,
    edits: &mut Vec<(String, InputValue)>,
) {
    let first = row[0];
    let hint_room = first.tooltip.as_ref().map_or(0.0, |_| INFO_SIZE + INFO_GAP);
    // What each control (with its title) took as the last frame drew them: a row cannot know it
    // before it has drawn them, and it does not change with the room they have.
    let measured_id = ui.scope_id().with(("pine-input-row-widths", &first.id));
    let measured = ui.data(|data| data.get_temp::<Vec<f32>>(measured_id));
    let stacked = measured.as_ref().is_some_and(|widths| {
        widths.iter().sum::<f32>() + TITLE_MIN + hint_room + 12.0 > ui.available_width()
    });
    let mut widths = vec![0.0; row.len()];
    if stacked {
        let line = egui::vec2(ui.available_width(), INPUTS_ROW);
        ui.allocate_ui_with_layout(
            line,
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_min_size(line);
                row_title(ui, schema, values, first, ui.available_width());
            },
        );
        // The controls in lines of as many as fit.
        let room = ui.available_width();
        let mut lines: Vec<Vec<usize>> = vec![Vec::new()];
        let mut used = 0.0;
        for (index, width) in measured.iter().flatten().enumerate() {
            if used > 0.0 && used + width > room {
                lines.push(Vec::new());
                used = 0.0;
            }
            lines.last_mut().expect("a line").push(index);
            used += width;
        }
        for line in lines {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for index in line {
                    widths[index] = row_control(ui, schema, values, row[index], index, true, edits);
                }
            });
            ui.add_space(6.0);
        }
        ui.add_space(4.0);
    } else {
        let size = egui::vec2(ui.available_width(), INPUTS_ROW);
        ui.allocate_ui_with_layout(
            size,
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.set_min_size(size);
                ui.spacing_mut().item_spacing.x = 8.0;
                for (index, &input) in row.iter().enumerate().rev() {
                    widths[index] = row_control(ui, schema, values, input, index, false, edits);
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    row_title(ui, schema, values, first, ui.available_width());
                });
            },
        );
    }
    if measured.is_none_or(|before| {
        before.len() != widths.len() || before.iter().zip(&widths).any(|(a, b)| (a - b).abs() > 0.5)
    }) {
        ui.data_mut(|data| data.insert_temp(measured_id, widths));
        ui.ctx().request_repaint();
    }
}

/// The first input of a row: its title, truncated to `room` beside its info icon.
fn row_title(
    ui: &mut Ui,
    schema: &InputSchema,
    values: &InputValues,
    first: &InputDefinition,
    room: f32,
) {
    ui.add_enabled_ui(schema.is_active(first, values), |ui| {
        ui.spacing_mut().item_spacing.x = INFO_GAP;
        let hint = first.tooltip.as_deref();
        // The title gives way to the controls, keeping a gap and its info icon.
        let room = room - 12.0 - hint.map_or(0.0, |_| INFO_SIZE + INFO_GAP);
        let words = ui
            .scope(|ui| {
                ui.set_max_width(room.max(0.0));
                ui.add(
                    egui::Label::new(kit::text(
                        first.label(),
                        size::BODY,
                        REGULAR,
                        theme::text_primary(),
                    ))
                    .truncate(),
                )
            })
            .inner;
        if let Some(hint) = hint {
            let info =
                crate::ui::icons::inline(ui, Icon::InfoCircle, INFO_SIZE, theme::text_secondary());
            for part in [words, info] {
                part.on_hover_text(hint).on_disabled_hover_text(hint);
            }
        }
    });
}

/// One control of a row, with the title of its input when it is not the row's first, before it
/// (`title_first`) or after it. Returns the room both took, with the space after them.
fn row_control(
    ui: &mut Ui,
    schema: &InputSchema,
    values: &InputValues,
    input: &InputDefinition,
    index: usize,
    title_first: bool,
    edits: &mut Vec<(String, InputValue)>,
) -> f32 {
    let current = values.get(&input.id).unwrap_or(&input.default_value);
    let title = input.label();
    let gap = ui.spacing().item_spacing.x;
    let mut width = 0.0;
    ui.add_enabled_ui(schema.is_active(input, values), |ui| {
        let caption = |ui: &mut Ui| {
            if index > 0 && !title.is_empty() {
                let words = ui.label(kit::text(
                    title,
                    size::BODY,
                    REGULAR,
                    theme::text_secondary(),
                ));
                words.rect.width() + gap
            } else {
                0.0
            }
        };
        if title_first {
            width += caption(ui);
        }
        // The control keeps its own spacing: a number's field and stepper sit close.
        let drawn = ui.scope(|ui| crate::pine_studio::inputs::control(ui, input, title, current));
        width += drawn.response.rect.width() + gap;
        if let Some(value) = drawn.inner {
            edits.push((input.id.clone(), value));
        }
        if !title_first {
            width += caption(ui);
        }
    });
    width
}

fn delivery(
    ui: &mut Ui,
    state: &mut PineAlertEditorState,
    endpoints: &[WebhookEndpoint],
    outcome: &mut Option<PineAlertEditorOutcome>,
    ring: bool,
) {
    let id = sheet::window_id(
        ui.ctx(),
        Id::unique("pine-alert-options").with(state.draft.id),
    );
    kit::card_frame(false).inner_margin(0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mut summary = Vec::new();
        if state.snapshot.desktop {
            summary.push(tr!("Desktop notifications"));
            if state.snapshot.sound {
                summary.push(tr!("Sound"));
            }
        }
        if state.sends_to_webhooks {
            summary.push(tr!("Webhooks"));
        }
        if summary.is_empty() {
            summary.push(tr!("Off"));
        }
        fold(
            ui,
            id.with("delivery"),
            tr!("Notifications"),
            &[summary.join(" · ")],
            ring,
            |ui| {
                kit::switch_row(
                    ui,
                    tr!("Desktop notifications"),
                    &mut state.snapshot.desktop,
                );
                // The sound belongs to the desktop notification, so it sits under it, indented.
                ui.add_enabled_ui(state.snapshot.desktop, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 16,
                            ..Default::default()
                        })
                        .show(ui, |ui| {
                            kit::switch_row(ui, tr!("Play sound"), &mut state.snapshot.sound);
                        });
                });
                ui.add_space(4.0);
                kit::divider(ui);
                ui.add_space(4.0);
                if picker::endpoint_options(
                    ui,
                    id.with("endpoints"),
                    &mut state.sends_to_webhooks,
                    &mut state.draft.webhook_endpoint_ids,
                    endpoints,
                ) {
                    *outcome = Some(PineAlertEditorOutcome::OpenWebhookSettings);
                }
            },
        );
    });
}

fn expiration(ui: &mut Ui, snapshot: &mut PineAlertSnapshot, days: &mut Option<u16>) {
    let mut options = vec![
        tr!("No expiration").to_owned(),
        tr_n!(1, "In {count} day", "In {count} days"),
        tr_n!(7, "In {count} day", "In {count} days"),
        tr_n!(30, "In {count} day", "In {count} days"),
    ];
    if let Some(time) = snapshot.expires_at_ms {
        options.push(message::timestamp(time));
    }
    let selections = [None, Some(1), Some(7), Some(30)];
    let selected = if days.is_none() && snapshot.expires_at_ms.is_some() {
        4
    } else {
        selections
            .iter()
            .position(|option| option == days)
            .unwrap_or(0)
    };
    if let Some(index) = choice(ui, tr!("Expiration"), &options, selected)
        && let Some(selection) = selections.get(index)
    {
        snapshot.expires_at_ms = None;
        *days = *selection;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    fn store() -> SharedStore {
        Arc::new(Mutex::new(crate::store::Store::open_in_memory().unwrap()))
    }

    fn source(body: &str) -> String {
        format!("//@version=6\nindicator(\"Signals\")\n{body}\nplot(close)\n")
    }

    fn describe_body(body: &str) -> ScriptDescription {
        describe(
            source(body),
            "Signals".to_owned(),
            ScriptLanguage::Pine,
            None,
        )
        .unwrap()
    }

    fn editor(body: &str) -> PineAlertEditorState {
        let description = describe_body(body);
        let mut state = PineAlertEditorState::from_script(
            store(),
            None,
            description.name.clone(),
            description.language,
            description.source.clone(),
            Default::default(),
            Some(PineAlertMarket {
                symbol_key: "BINANCE:BTCUSDT".to_owned(),
                timeframe: "60m".to_owned(),
                construction: Some(Construction::HeikinAshi),
            }),
        );
        state.needs_compile = false;
        state.accept(description, false);
        state
    }

    fn save(state: &PineAlertEditorState) -> PineAlertSubscription {
        assert!(state.can_save());
        let PineAlertEditorOutcome::Save(alert) = state.save() else {
            unreachable!("a validated draft saves");
        };
        *alert
    }

    #[test]
    fn a_single_named_condition_is_ready_and_persists_its_title() {
        let mut state = editor("alertcondition(close > open, \"Rise\", \"{{ticker}} rose\")");
        state.message = Some("{{ticker}} starts rising".into());
        state.snapshot.desktop = false;
        let alert = save(&state);
        let snapshot = alert.snapshot.unwrap();
        assert_eq!(alert.timeframe, "1h");
        assert_eq!(alert.workspace_id, None);
        assert_eq!(snapshot.selector, state.selected.unwrap());
        assert_eq!(snapshot.condition_title.as_deref(), Some("Rise"));
        assert_eq!(snapshot.frequency, PineAlertFrequency::OncePerBarClose);
        assert_eq!(
            snapshot.message.as_deref(),
            Some("{{ticker}} starts rising")
        );
        assert_eq!(snapshot.construction, Some(Construction::HeikinAshi));
        assert!(!snapshot.desktop);
    }

    #[test]
    fn a_mixed_script_requires_a_choice_and_dynamic_calls_use_the_scripts_settings() {
        let mut state = editor("alertcondition(close > open, \"Rise\", \"rise\")\nalert(\"tick\")");
        assert_eq!(state.selected, None);
        assert!(!state.can_save());
        state.selected = Some(PineAlertSelector::AnyAlertCall);
        state.message = Some("This draft was edited as a named condition".into());
        let snapshot = save(&state).snapshot.unwrap();
        assert_eq!(snapshot.selector, PineAlertSelector::AnyAlertCall);
        assert_eq!(snapshot.condition_title, None);
        assert_eq!(snapshot.message, None);
    }

    #[test]
    fn updating_remaps_a_unique_title_and_never_chooses_between_duplicates() {
        let mut state = editor("alertcondition(close > open, \"Rise\", \"rise\")");
        let original = save(&state);
        state.creating = false;
        state.draft = original.clone();
        state.accept(
            describe_body("// inserted line\nalertcondition(close > open, \"Rise\", \"updated\")"),
            true,
        );
        let updated = save(&state);
        assert_eq!(updated.id, original.id);
        assert_eq!(updated.created_at_ms, original.created_at_ms);
        assert_ne!(updated.source_hash, original.source_hash);
        let before = original.snapshot.unwrap();
        let after = updated.snapshot.unwrap();
        assert_ne!(before.selector, after.selector);
        assert_eq!(before.condition_title, after.condition_title);
        state.accept(describe_body("alertcondition(close > open, \"Rise\", \"first\")\nalertcondition(close < open, \"Rise\", \"second\")"), true);
        assert_eq!(state.selected, None);
        assert!(!state.can_save());
    }

    /// A script with a few inputs: one of them greyed out by a switch.
    const FEW_INPUTS: &str = r#"len = input.int(20, "Length", minval = 1)
src = input.source(close, "Source")
trigger = input.string("Cross", "Trigger", options = ["Cross", "Touch", "Close beyond"])
useBand = input.bool(false, "Band filter")
band = input.float(1.5, "Band width", step = 0.1, active = useBand)
alertcondition(close > open, "Rise", "Price moved up")"#;

    /// More inputs than fit: groups, inline rows of controls with no title of their own, colours
    /// the sheet leaves out and switches greying out what depends on them.
    const MANY_INPUTS: &str = r#"ma1 = input.bool(true, "MA 1", inline = "ma1", group = "Moving Averages")
len1 = input.int(20, "", inline = "ma1", group = "Moving Averages", active = ma1)
src1 = input.source(close, "", inline = "ma1", group = "Moving Averages", active = ma1)
ma2 = input.bool(false, "MA 2", inline = "ma2", group = "Moving Averages")
len2 = input.int(50, "", inline = "ma2", group = "Moving Averages", active = ma2)
src2 = input.source(close, "", inline = "ma2", group = "Moving Averages", active = ma2)
kind = input.string("EMA", "Type", options = ["SMA", "EMA", "WMA"], group = "Moving Averages")
paint = input.color(color.red, "Colour", group = "Moving Averages")
anchor = input.string("Session", "Anchor period", options = ["Session", "Week", "Month"], group = "Anchor")
width = input.float(1.5, "Band width", step = 0.1, group = "Anchor")
tf = input.timeframe("", "Timeframe", group = "Anchor")
useVol = input.bool(false, "Volume filter", group = "Filters")
volLen = input.int(14, "Volume length", group = "Filters", active = useVol)
sess = input.session("0930-1600", "Session", group = "Filters")
tag = input.string("", "Label", group = "Filters")
alertcondition(close > open, "Rise", "Price moved up")"#;

    #[test]
    #[ignore = "renders sample sheets for visual inspection"]
    fn gallery_of_the_script_alert_sheets() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::AppTheme;
        if gallery_dir().is_none() {
            return;
        }
        for (name, theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            for (case, source) in [
                (
                    "named",
                    r#"alertcondition(close > open, "Rise", "{{ticker}} rose")"#,
                ),
                ("dynamic", r#"alert("tick")"#),
                ("delivery", r#"alert("tick")"#),
                ("repeat", r#"alert("tick")"#),
                ("inputs", FEW_INPUTS),
                ("inputs-many", MANY_INPUTS),
                (
                    "compact",
                    r#"alertcondition(close > open, "Rise", "Price moved up")"#,
                ),
                ("compact-inputs", FEW_INPUTS),
                ("no-alert", "plot(close)"),
            ] {
                let mut state = editor(source);
                if case == "repeat" {
                    // A copy of an alert that is already running says so in the footer.
                    let PineAlertEditorOutcome::Save(saved) = state.save() else {
                        panic!("the sheet saves");
                    };
                    degenview_market_core::lock::lock(&state.store)
                        .insert_pine_alert(&saved)
                        .unwrap();
                    state.draft.id = saved.id.wrapping_add(1);
                }
                if case != "named" && case != "dynamic" && case != "delivery" && case != "repeat" {
                    state.construction = None;
                    state.snapshot.construction = None;
                }
                let mut screen = Screen::new(if case == "compact" {
                    egui::vec2(410., 510.)
                } else if case == "compact-inputs" {
                    egui::vec2(560., 1300.)
                } else if case.starts_with("inputs") {
                    egui::vec2(1000., 820.)
                } else {
                    egui::vec2(640.0, 820.0)
                });
                egui_extras::install_image_loaders(&screen.ctx);
                crate::ui::theme::apply(&screen.ctx, theme);
                if case.starts_with("inputs") {
                    let id = sheet::window_id(
                        &screen.ctx,
                        Id::unique("pine-alert-options").with(state.draft.id),
                    )
                    .with("inputs");
                    egui::collapsing_header::CollapsingState::load_with_default_open(
                        &screen.ctx,
                        id,
                        true,
                    )
                    .store(&screen.ctx);
                }
                if case == "delivery" {
                    let id = sheet::window_id(
                        &screen.ctx,
                        Id::unique("pine-alert-options").with(state.draft.id),
                    )
                    .with("delivery");
                    egui::collapsing_header::CollapsingState::load_with_default_open(
                        &screen.ctx,
                        id,
                        true,
                    )
                    .store(&screen.ctx);
                }
                let mut last = None;
                for _ in 0..9 {
                    crate::ui::theme::sync(&screen.ctx);
                    last = Some(screen.run(Vec::new(), |ui| {
                        let _ = show_window(ui, &mut state, &[]);
                    }));
                }
                screen.save(&format!("script-alert-{case}-{name}"), last.unwrap());
            }
        }
    }

    /// An `inline` row of a toggle, a timeframe, a length and a pull-down is wider than a narrow
    /// card: its controls wrap under the title, and nothing leaves the card's edges.
    /// The market picker opens as a sheet inside the editor's window: no size the window can
    /// be made to, or opens at, may be smaller than the picker.
    #[test]
    fn the_editor_window_always_holds_the_market_picker() {
        let picker = symbol_picker::MIN_HOST_SIZE;
        for state in [
            editor("alertcondition(close > open, \"Rise\")"),
            editor(MANY_INPUTS),
        ] {
            let [width, height] = window_size(&state);
            assert!(
                width >= picker[0] && height >= picker[1],
                "{width}x{height}"
            );
        }
        assert!(MIN_WINDOW[0] >= picker[0] && MIN_WINDOW[1] >= picker[1]);
    }

    #[test]
    fn mql_alert_compiles_and_saves_its_language() {
        let source = r#"#property indicator_chart_window
int OnCalculate(const int rates_total, const int prev_calculated, const datetime &time[], const double &open[], const double &high[], const double &low[], const double &close[], const long &tick_volume[], const long &volume[], const int &spread[])
{
    Alert("signal");
    return rates_total;
}
"#;
        let description =
            describe(source.into(), "Signals".into(), ScriptLanguage::Mql5, None).unwrap();
        assert!(description.capabilities.has_alert_calls);
        assert!(description.capabilities.conditions.is_empty());
        let mut state = PineAlertEditorState::from_script(
            store(),
            Some("mql-script".into()),
            "Signals".into(),
            ScriptLanguage::Mql5,
            source.into(),
            Default::default(),
            Some(PineAlertMarket {
                symbol_key: "BINANCE:BTCUSDT".to_owned(),
                timeframe: "60m".to_owned(),
                construction: Some(Construction::HeikinAshi),
            }),
        );
        state.needs_compile = false;
        state.accept(description, false);
        assert_eq!(state.selected, Some(PineAlertSelector::AnyAlertCall));
        assert!(state.can_save());
        let alert = save(&state);
        let snapshot = alert.snapshot.as_ref().unwrap();
        assert_eq!(snapshot.language, ScriptLanguage::Mql5);
        assert_eq!(snapshot.selector, PineAlertSelector::AnyAlertCall);
        assert_eq!(snapshot.frequency, PineAlertFrequency::OncePerBarClose);
    }

    #[test]
    fn a_row_of_many_controls_stays_inside_a_narrow_card() {
        use crate::ui::render_tests::Screen;
        let mut state = editor(
            r#"on = input.bool(true, "MTF MA 1", inline = "h1", group = "Other timeframes")
tf = input.timeframe("60", "", inline = "h1", group = "Other timeframes")
len = input.int(100, "", minval = 1, inline = "h1", group = "Other timeframes")
kind = input.string("Same as main", "", options = ["Same as main", "SMA", "EMA", "HMA"], inline = "h1", group = "Other timeframes")
alertcondition(close > open, "Rise", "up")"#,
        );
        let mut screen = Screen::new(egui::vec2(700.0, 400.0));
        crate::ui::theme::apply(&screen.ctx, crate::ui::theme::AppTheme::Dark);
        for card in [300.0_f32, 420.0, 640.0] {
            let seen = std::cell::Cell::new(egui::Rect::NOTHING);
            for frame in 0..4 {
                screen.run(Vec::new(), |ui| {
                    let left = ui.cursor().left();
                    let drawn = ui.allocate_ui(egui::vec2(card, 0.0), |ui| {
                        ui.set_width(card);
                        input_rows(ui, &mut state, INPUTS_INSET);
                    });
                    seen.set(egui::Rect::from_min_max(
                        egui::pos2(left, drawn.response.rect.top()),
                        egui::pos2(left + card, drawn.response.rect.bottom()),
                    ));
                    // The first frame has not measured the controls yet.
                    assert!(
                        frame < 3
                            || drawn.response.rect.left() >= left - 0.5
                                && drawn.response.rect.right() <= left + card + 0.5,
                        "{card}: {:?} leaves {:?}",
                        drawn.response.rect,
                        seen.get()
                    );
                });
            }
        }
    }
}
