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
use crate::model::pine::script::{LocalScript, ScriptType};
use crate::model::watchlist::new_id;
use crate::model::webhook::WebhookEndpoint;
use crate::pine::builtins::alert::call::{AlertCallSite, AlertCapabilities};
use crate::pine::compiler::{self, program::InputSchema};
use crate::pine::inputs::values::{self, InputEdit, InputValues};
use crate::pine::syntax::token::{DiagnosticSeverity, Limits};
use crate::service::work_queue::{self, Pending};
use crate::store::SharedStore;
use crate::store::scripts::{ScriptStore, hash_source, registry::LibraryRegistry};
use crate::ui::chart::symbol_picker::{self, SymbolPicker, supports_script_alert_market};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::{theme, webhook::picker};
use degenview_market_core::{DataSource, InstrumentId, Timeframe};
use eframe::egui::{self, Id, Ui};

const WIDTH: f32 = 490.0;
const GAP: f32 = 16.0;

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
    needs_compile: bool,
    update_requested: bool,
    updating: bool,
    current_script_error: Option<String>,
    update_error: Option<String>,
    library: Option<Vec<LocalScript>>,
    library_load: Option<Pending<Result<Vec<LocalScript>, String>>>,
    library_error: Option<String>,
    choosing_script: bool,
    market_picker: SymbolPicker,
    sends_to_webhooks: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PineAlertEditorOutcome {
    Save(PineAlertSubscription),
    Cancel,
    OpenWebhookSettings,
    OpenMarketSettings(DataSource),
}

struct ScriptDescription {
    source: String,
    name: String,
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
        Self {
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
            let frozen = self.frozen_dependencies.then(|| self.snapshot.clone());
            self.compile = Some(work_queue::SCRIPTS.start(Some(ctx.into()), move || {
                describe(source, name, frozen.as_ref())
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
                    Ok(_) => {
                        self.update_error = Some(
                            tr!("The script has no alert() or alertcondition() calls.").to_owned(),
                        )
                    }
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
            self.updating = true;
            self.compile = Some(work_queue::SCRIPTS.start(Some(ctx.into()), move || {
                let script = ScriptStore::default_location()
                    .and_then(|mut store| store.script(&script_id).ok().flatten())
                    .ok_or_else(|| tr!("The saved script is unavailable.").to_owned())?;
                describe(script.source, script.name, None)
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

    fn selector_is_valid(&self) -> bool {
        self.selected
            .is_some_and(|selector| self.capabilities.supports(selector))
    }

    fn frequency(&self) -> PineAlertFrequency {
        if matches!(self.selected, Some(PineAlertSelector::Condition(_))) {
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
                supports_script_alert_market(market.source)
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
                        && snapshot.construction == self.snapshot.construction
                        && snapshot.libraries == self.snapshot.libraries
                        && (!matches!(self.selected, Some(PineAlertSelector::Condition(_)))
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
        PineAlertEditorOutcome::Save(alert)
    }
}

fn describe(
    source: String,
    name: String,
    frozen: Option<&PineAlertSnapshot>,
) -> Result<ScriptDescription, String> {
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
        libraries: program.alert_libraries(),
        schema: program.input_schema,
        capabilities,
    })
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

pub fn show(
    ctx: &egui::Context,
    state: &mut PineAlertEditorState,
    endpoints: &[WebhookEndpoint],
) -> Option<PineAlertEditorOutcome> {
    state.poll(ctx);
    let market_was_open = state.market_picker.is_open();
    let width = WIDTH.min(ctx.content_rect().width() - 24.0).max(280.0);
    let max_height = (ctx.content_rect().height() - 160.0).max(200.0);
    let title = if state.creating {
        tr!("Create Script Alert")
    } else {
        tr!("Edit Script Alert")
    };
    let submit = if state.creating {
        tr!("Create")
    } else {
        tr!("Save")
    };
    let mut outcome = None;
    let (_, escaped) = sheet::show_escapable(
        ctx,
        sheet::window_id(ctx, Id::unique("pine-alert-editor")),
        width,
        |ui| {
            ui.add_space(20.0);
            sheet::inset(ui, |ui| {
                sheet::header(
                    ui,
                    Icon::AngleBrackets,
                    title,
                    &state.draft.script_name,
                    theme::text_primary(),
                );
            });
            ui.add_space(GAP);
            egui::ScrollArea::vertical()
                .id_salt("pine-alert-fields")
                .max_height(max_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    sheet::inset(ui, |ui| {
                        if state.choosing_script {
                            script_picker(ui, state);
                        }
                        market_fields(ui, state);
                        signal_fields(ui, state);
                        input_fields(ui, state);
                        notifications(ui, state, endpoints, &mut outcome);
                        ui.add_space(GAP);
                        label(
                            ui,
                            tr!("This alert keeps running if you close or change the chart."),
                        );
                        ui.add_space(GAP);
                    });
                });
            let can_save = state.can_save();
            let notice = state.save_error.as_deref().or_else(|| {
                (can_save && state.subscriptions_repeat())
                    .then(|| tr!("An active alert already uses these settings."))
            });
            if let Some(notice) = notice {
                sheet::inset(ui, |ui| {
                    ui.separator();
                    ui.add_space(8.0);
                    label(ui, notice);
                    ui.add_space(8.0);
                });
            }
            sheet::footer(ui, |ui| {
                if kit::sheet_button(ui, submit, true, can_save).clicked() {
                    state.save_error = None;
                    outcome = Some(state.save());
                }
                if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                    outcome = Some(PineAlertEditorOutcome::Cancel);
                }
            });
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

fn title(ui: &mut Ui, text: &str) {
    ui.label(kit::text(
        text,
        size::SUBHEADLINE + 1.0,
        SEMIBOLD,
        theme::text_primary(),
    ));
    ui.add_space(6.0);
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
            kit::menu_picker(ui, ui.available_width(), &labels, selected, true)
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
    title(ui, tr!("Market"));
    let market = state.market();
    let description = market.as_ref().map(|(instrument, _)| {
        format!(
            "{} · {}",
            instrument.source.display_symbol(&instrument.symbol),
            instrument.source.name_beside(&instrument.symbol)
        )
    });
    let market_label = description.as_deref().unwrap_or(tr!("Choose a market…"));
    let button = egui::Button::new(kit::text(
        market_label,
        size::BODY,
        REGULAR,
        theme::text_primary(),
    ))
    .truncate();
    if ui.add(button).on_hover_text(market_label).clicked() {
        let current = market
            .as_ref()
            .map_or("", |(instrument, _)| instrument.symbol.as_str());
        let source = market.as_ref().map(|(instrument, _)| instrument.source);
        state.market_picker.open_for_alert(current, source);
        ui.ctx().request_repaint();
    }
    if market
        .as_ref()
        .is_some_and(|(instrument, _)| !supports_script_alert_market(instrument.source))
    {
        label(ui, tr!("Script alerts are unavailable for this market."));
    }
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 6.0);
        label(ui, tr!("Timeframe"));
        let field =
            ui.add(egui::TextEdit::singleline(&mut state.draft.timeframe).desired_width(70.0));
        kit::focus::left_by_escape(&field);
        let labels: Vec<_> = Timeframe::PRESETS
            .iter()
            .map(|timeframe| timeframe.label())
            .collect();
        let selected = Timeframe::parse(&state.draft.timeframe)
            .ok()
            .and_then(|timeframe| {
                Timeframe::PRESETS
                    .iter()
                    .position(|item| *item == timeframe)
            });
        let mut labels = labels;
        labels.push(tr!("Presets").to_owned());
        if let Some(index) =
            kit::menu_picker_fitted(ui, 0.0, &labels, selected.unwrap_or(labels.len() - 1), true)
            && let Some(timeframe) = Timeframe::PRESETS.get(index)
        {
            state.draft.timeframe = timeframe.interval().to_owned();
        }
        if let Some((instrument, session)) = &market
            && Timeframe::parse(&state.draft.timeframe).is_ok_and(Timeframe::is_intraday)
        {
            let sessions = instrument.source.session_choices(&instrument.symbol);
            if sessions.len() > 1 {
                let labels: Vec<_> = sessions
                    .iter()
                    .map(|session| session_choice::label(*session).to_owned())
                    .collect();
                let selected = sessions
                    .iter()
                    .position(|item| item == session)
                    .unwrap_or(0);
                if let Some(index) = kit::menu_picker_fitted(ui, 0.0, &labels, selected, true) {
                    state.draft.symbol_key =
                        session_choice::encode(&instrument.key(), sessions[index]);
                }
            }
        }
        if let Some(construction) = state.construction {
            let labels = [
                tr!("Standard bars").to_owned(),
                construction.chart_type().label().to_owned(),
            ];
            let selected = usize::from(state.snapshot.construction.is_some());
            if let Some(index) = kit::menu_picker_fitted(ui, 0.0, &labels, selected, true) {
                state.snapshot.construction = (index == 1).then_some(construction);
            }
        }
    });
    match (Timeframe::parse(&state.draft.timeframe), market) {
        (Err(_), _) => label(ui, tr!("Enter a timeframe such as 15m, 1h or 1D.")),
        (Ok(timeframe), Some((market, session)))
            if supports_script_alert_market(market.source)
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

fn show_market_picker(
    ctx: &egui::Context,
    state: &mut PineAlertEditorState,
) -> Option<PineAlertEditorOutcome> {
    if state.market_picker.wants_own_series() {
        state
            .market_picker
            .set_own_series(symbol_picker::search::own_series());
    }
    match state.market_picker.show(
        ctx,
        &symbol_picker::Env {
            on_tab: &[],
            quote: None,
            replacing: None,
            overlaid: &[],
            can_overlay: false,
            cards_on_tab: &[],
            in_list: &[],
        },
    ) {
        Some(symbol_picker::Output::Replace(result) | symbol_picker::Output::Add(result)) => {
            let (previous, previous_session) = state.market().unzip();
            let instrument = InstrumentId::new(result.source, result.full_symbol);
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
        Some(symbol_picker::Output::OpenAlpacaSettings) => Some(
            PineAlertEditorOutcome::OpenMarketSettings(DataSource::Alpaca),
        ),
        Some(symbol_picker::Output::OpenOandaSettings) => Some(
            PineAlertEditorOutcome::OpenMarketSettings(DataSource::Oanda),
        ),
        Some(symbol_picker::Output::OpenTiingoSettings) => Some(
            PineAlertEditorOutcome::OpenMarketSettings(DataSource::Tiingo),
        ),
        _ => None,
    }
}

fn signal_fields(ui: &mut Ui, state: &mut PineAlertEditorState) {
    title(ui, tr!("Condition"));
    if state.needs_compile || state.compile.is_some() {
        label(ui, tr!("Checking…"));
    } else if let Some(error) = &state.current_script_error {
        label(ui, error);
    } else if state.draft.source.is_empty() {
        label(ui, tr!("Choose a script to see its alert conditions."));
    } else if !state.capabilities.has_alert_calls
        && state.capabilities.conditions.is_empty()
        && !(state.selected == Some(PineAlertSelector::LegacyAll)
            && state.capabilities.supports(PineAlertSelector::LegacyAll))
    {
        label(
            ui,
            tr!("The script has no alert() or alertcondition() calls."),
        );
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
    if let Some(index) = kit::menu_picker(ui, ui.available_width(), &labels, selected, true)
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
            condition_message(ui, state, default);
        }
        Some(PineAlertSelector::AnyAlertCall | PineAlertSelector::LegacyAll) => {
            ui.add_space(6.0);
            label(ui, tr!("The script sets the message and frequency."));
        }
        None => {}
    }
}

fn condition_message(ui: &mut Ui, state: &mut PineAlertEditorState, default: String) {
    let frequencies = [
        (PineAlertFrequency::OnlyOnce, tr!("Only once")),
        (PineAlertFrequency::OncePerBar, tr!("Once per bar")),
        (
            PineAlertFrequency::OncePerBarClose,
            tr!("Once per bar close"),
        ),
        (PineAlertFrequency::All, tr!("Every update")),
    ];
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        label(ui, tr!("Frequency"));
        let labels = frequencies.map(|(_, label)| label.to_owned());
        let selected = frequencies
            .iter()
            .position(|(item, _)| *item == state.frequency)
            .unwrap_or(2);
        if let Some(index) = kit::menu_picker_fitted(ui, 0.0, &labels, selected, true) {
            state.frequency = frequencies[index].0;
        }
    });
    ui.add_space(8.0);
    label(ui, tr!("Message"));
    ui.add_space(4.0);
    let mut text = state.message.clone().unwrap_or_else(|| default.clone());
    let response = ui.add(
        egui::TextEdit::multiline(&mut text)
            .desired_width(f32::INFINITY)
            .desired_rows(2),
    );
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

fn input_fields(ui: &mut Ui, state: &mut PineAlertEditorState) {
    if state.schema.inputs.is_empty() {
        return;
    }
    egui::CollapsingHeader::new(tr!("Script inputs")).show(ui, |ui| {
        for edit in
            crate::pine_studio::inputs::cards(ui, &state.schema, &state.values, true, |_| true)
        {
            values::apply_edit(&mut state.values, &state.schema, edit);
        }
        if kit::sheet_button(
            ui,
            tr!("Reset to Defaults"),
            false,
            !state.values.is_empty(),
        )
        .clicked()
        {
            values::apply_edit(&mut state.values, &state.schema, InputEdit::Reset);
        }
    });
    ui.add_space(GAP);
}

fn notifications(
    ui: &mut Ui,
    state: &mut PineAlertEditorState,
    endpoints: &[WebhookEndpoint],
    outcome: &mut Option<PineAlertEditorOutcome>,
) {
    title(ui, tr!("Notifications"));
    ui.horizontal(|ui| {
        ui.checkbox(&mut state.snapshot.desktop, tr!("Desktop notifications"));
        ui.add_enabled_ui(state.snapshot.desktop, |ui| {
            ui.checkbox(&mut state.snapshot.sound, tr!("Play sound"));
        });
    });
    ui.add_space(8.0);
    if picker::send_section(
        ui,
        Id::unique("pine-alert-endpoints"),
        &mut state.sends_to_webhooks,
        &mut state.draft.webhook_endpoint_ids,
        endpoints,
        None,
    ) {
        *outcome = Some(PineAlertEditorOutcome::OpenWebhookSettings);
    }
    ui.add_space(GAP);
    label(ui, tr!("Alert name"));
    ui.add_space(4.0);
    let response = ui.add(
        egui::TextEdit::singleline(&mut state.snapshot.name)
            .hint_text(&state.draft.script_name)
            .desired_width(f32::INFINITY),
    );
    kit::focus::left_by_escape(&response);
    ui.add_space(8.0);
    expiration(ui, &mut state.snapshot, &mut state.expires_in_days);
}

fn expiration(ui: &mut Ui, snapshot: &mut PineAlertSnapshot, days: &mut Option<u16>) {
    ui.horizontal(|ui| {
        label(ui, tr!("Expiration"));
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
        if let Some(index) = kit::menu_picker_fitted(ui, 0.0, &options, selected, true)
            && let Some(selection) = selections.get(index)
        {
            snapshot.expires_at_ms = None;
            *days = *selection;
        }
    });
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
        describe(source(body), "Signals".to_owned(), None).unwrap()
    }

    fn editor(body: &str) -> PineAlertEditorState {
        let description = describe_body(body);
        let mut state = PineAlertEditorState::from_script(
            store(),
            None,
            description.name.clone(),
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
        alert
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
            ] {
                let mut state = editor(source);
                let mut screen = Screen::new(egui::vec2(640.0, 900.0));
                crate::ui::theme::apply(&screen.ctx, theme);
                let mut last = None;
                for _ in 0..4 {
                    crate::ui::theme::sync(&screen.ctx);
                    last = Some(screen.run(Vec::new(), |ui| {
                        let _ = show(ui.ctx(), &mut state, &[]);
                    }));
                }
                screen.save(&format!("script-alert-{case}-{name}"), last.unwrap());
            }
        }
    }
}
