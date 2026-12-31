//! The Pine editor docked at the right of a chart tab, as on TradingView. The tab owns it: closing
//! the panel only hides it, so what is typed and its undo history stay until the tab goes.

use super::chart::{Chart, displayed_candles};
use super::{ChartWorkspace, WorkspaceAction};
use crate::host::editor_theme::EditorThemeHost;
use crate::model::pine::command::NewScript;
use crate::model::pine::instance::PineInstance;
use crate::model::pine::logs_view::SourceTarget;
use crate::pine_studio::library::prefs::LayoutPrefs;
use crate::pine_studio::run_bars::ChartBars;
use crate::pine_studio::{ChartRun, ExitDecision, ExitReason, PineStudio, PineStudioAction};
use crate::service::watchlist_quotes::{WatchlistQuoteBook, WatchlistQuoteCoordinator};
use crate::store::SharedStore;
use crate::store::watchlist::WatchlistStore;
use crate::ui::{self, PickKind};
use degenview_market_core::{DataSource, Timeframe};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// The panel is at least this wide, and leaves the charts at least `MIN_CHARTS`.
const MIN_WIDTH: f32 = 400.0;
const MIN_CHARTS: f32 = 420.0;
/// The share of the tab it takes before it was ever dragged.
const DEFAULT_SHARE: f32 = 0.4;

/// An open editor panel, as the session saves it.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PersistedEditor {
    pub script_id: Option<String>,
}

#[derive(Default)]
pub(super) struct CodeEditor {
    /// Made on first use.
    studio: Option<Box<PineStudio>>,
    shown: bool,
    themes: Option<EditorThemeHost>,
    /// A restored panel's script, until the editor exists.
    restored: Option<String>,
    /// "Source code" was asked of a script; opened when the panel is next drawn.
    source: Option<SourceTarget>,
}

impl CodeEditor {
    pub(super) fn restored(saved: Option<PersistedEditor>) -> Self {
        Self {
            shown: saved.is_some(),
            restored: saved.and_then(|saved| saved.script_id),
            ..Self::default()
        }
    }

    pub(super) fn persisted(&self) -> Option<PersistedEditor> {
        self.shown.then(|| PersistedEditor {
            script_id: self
                .studio
                .as_ref()
                .and_then(|studio| studio.open_script_id().map(str::to_owned))
                .or_else(|| self.restored.clone()),
        })
    }
}

impl ChartWorkspace {
    /// The app's editor themes, for a docked editor to colour with.
    pub fn set_editor_themes(&mut self, themes: &EditorThemeHost) {
        if self.code_editor.themes.is_none() {
            self.code_editor.themes = Some(themes.clone());
        }
    }

    pub fn code_editor_shown(&self) -> bool {
        self.code_editor.shown
    }

    /// The docked editor, hidden or not, once it has been used.
    pub fn code_editor_mut(&mut self) -> Option<&mut PineStudio> {
        self.code_editor.studio.as_deref_mut()
    }

    /// The docked editor while its panel is up: what the menus act on.
    pub fn shown_code_editor_mut(&mut self) -> Option<&mut PineStudio> {
        if !self.code_editor.shown {
            return None;
        }
        self.code_editor_mut()
    }

    /// Whether a field of the editor has the keyboard, so the chart's shortcuts stay quiet and
    /// ⌘S saves the script.
    pub fn code_editor_has_keyboard(&self) -> bool {
        self.code_editor.shown
            && self
                .code_editor
                .studio
                .as_ref()
                .is_some_and(|studio| studio.dock_has_keyboard())
    }

    pub(super) fn code_editor_has_modal(&self) -> bool {
        self.code_editor.shown
            && self
                .code_editor
                .studio
                .as_ref()
                .is_some_and(|studio| studio.has_modal())
    }

    pub(super) fn toggle_code_editor(&mut self) {
        if self.code_editor.shown {
            self.hide_code_editor();
        } else {
            self.open_code_editor();
        }
    }

    fn hide_code_editor(&mut self) {
        self.code_editor.shown = false;
        if let Some(studio) = self.code_editor_mut() {
            studio.panel_closed();
        }
    }

    pub fn open_code_editor(&mut self) {
        self.code_editor.shown = true;
    }

    /// "Source code": the panel, on the script `target` names.
    pub(super) fn open_code_editor_at(&mut self, target: SourceTarget) {
        self.code_editor.source = Some(target);
        self.open_code_editor();
    }

    /// Asks about unsaved typing before `reason` goes ahead, showing the panel the question is
    /// drawn in. False when there is nothing to ask.
    pub fn begin_editor_exit(&mut self, reason: ExitReason) -> bool {
        let asking = self
            .code_editor_mut()
            .is_some_and(|studio| studio.begin_exit(reason));
        if asking {
            self.open_code_editor();
        }
        asking
    }

    pub fn take_editor_exit_decision(&mut self) -> Option<ExitDecision> {
        self.code_editor_mut()?.take_exit_decision()
    }

    /// A tab a version with a Pine Studio tab saved: a chart of the market that tab tried
    /// scripts on, with the editor open beside it.
    pub fn from_studio_tab(
        id: u64,
        watchlist: Arc<Mutex<WatchlistStore>>,
        quote_book: WatchlistQuoteBook,
        quote_coordinator: WatchlistQuoteCoordinator,
        store: SharedStore,
        ctx: &egui::Context,
    ) -> Self {
        let (market, timeframe) = store
            .lock()
            .map(|store| {
                (
                    store.setting::<StudioMarket>("scriptPreview.market"),
                    store.setting::<Timeframe>("scriptPreview.timeRange"),
                )
            })
            .unwrap_or_default();
        let market = market
            .filter(|market| market.source.takes_indicators())
            .unwrap_or_else(|| StudioMarket {
                ticker: "BTCUSDT".to_owned(),
                source: DataSource::Binance,
            });
        let script = LayoutPrefs::load_studio(&store).selected_script_id;
        let mut workspace = Self::empty(
            id,
            timeframe.unwrap_or(Timeframe::DAY_1),
            watchlist,
            quote_book,
            quote_coordinator,
            store,
        );
        workspace.add_chart_with_symbol(&market.ticker, market.source, ctx);
        workspace.set_baseline();
        workspace.code_editor.restored = script;
        workspace.open_code_editor();
        workspace
    }

    fn editor_studio(&mut self) -> &mut PineStudio {
        let id = self.id;
        let editor = &mut self.code_editor;
        editor.studio.get_or_insert_with(|| {
            let themes = editor.themes.clone().unwrap_or_default();
            let mut studio = PineStudio::new(id, self.store.clone(), themes);
            if let Some(script) = editor.restored.take() {
                studio.show_script(&script);
            }
            Box::new(studio)
        })
    }

    /// The panel. Drawn before every other panel, so it runs the full height of the tab.
    pub(super) fn show_code_editor(&mut self, ui: &mut egui::Ui) -> Vec<WorkspaceAction> {
        if !self.code_editor.shown {
            return Vec::new();
        }
        let chart = self.focused_pine_target().map(Into::into);
        self.hand_bars_to_editor();
        let source = self.code_editor.source.take();
        let available = ui.available_width();
        let id = egui::Id::unique(("pine_editor", self.id));
        let focused = self.resolved_focused_id();
        self.editor_studio();
        // Lent apart from the charts, which the editor reads while it is drawn.
        let Some(studio) = self.code_editor.studio.as_deref_mut() else {
            return Vec::new();
        };
        let run = chart_run(&self.charts, focused, studio.open_script_id());
        if let Some(target) = source {
            studio.reveal_source(&target);
        }
        let width = match studio.dock_width() {
            width if width > 0.0 => width,
            _ => available * DEFAULT_SHARE,
        };
        let max = (available - MIN_CHARTS).max(MIN_WIDTH);
        let response = egui::Panel::right(id)
            .resizable(true)
            .default_size(width.clamp(MIN_WIDTH, max))
            .min_size(MIN_WIDTH)
            .max_size(max)
            .frame(egui::Frame::new().fill(ui::theme::chrome()))
            .show(ui, |ui| {
                ui.take_available_width();
                studio.dock_ui(ui, chart, run)
            });
        studio.set_dock_width(response.response.rect.width().round());
        let studio_actions = response.inner;
        let scroll_to = studio.take_chart_scroll();
        if let (Some(time_ms), Some(chart_id)) = (scroll_to, self.resolved_focused_id()) {
            self.scroll_chart_to(chart_id, time_ms);
        }
        let mut actions = Vec::new();
        for action in studio_actions {
            self.apply_editor_action(action, &mut actions);
        }
        if crate::store::scripts::saved::pending() {
            // The root window carries a save to the charts; it only draws when asked.
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
        }
        actions
    }

    /// The focused chart's bars, for the editor to debug, profile and try the script on: those
    /// its scripts run over, up to where a replay has got to.
    fn hand_bars_to_editor(&mut self) {
        if !self.editor_studio().wants_chart_bars() {
            return;
        }
        let focused = self.resolved_focused_id();
        let shared_timeframe = self.shared_timeframe;
        let Some(studio) = self.code_editor.studio.as_deref_mut() else {
            return;
        };
        let chart = self
            .charts
            .iter()
            .find(|chart| Some(chart.id) == focused && chart.is_market());
        let Some(chart) = chart else {
            studio.set_chart_bars(None, &[]);
            return;
        };
        let card = &chart.chart;
        let replay = self.replay.cut_for(chart, shared_timeframe);
        let candles = displayed_candles(&chart.candles, replay);
        let construction = card.construction(chart.source);
        let first = candles.first();
        card.with_script_bars(
            &chart.symbol,
            chart.source,
            candles,
            |bars, chart_type, session| {
                let bars = ChartBars {
                    ticker: &chart.symbol,
                    source: chart.source,
                    timeframe: chart.timeframe_in(shared_timeframe),
                    chart_type,
                    session,
                    candles: bars,
                    visible_range: card.visible_open_range(bars),
                    theme: card.script_theme(),
                    replay,
                    construction,
                    first,
                };
                studio.set_chart_bars(Some(bars), card.pine_instances());
            },
        );
    }

    /// The panel, while it is on screen.
    fn shown_editor(&self) -> Option<&PineStudio> {
        let studio = self.code_editor.studio.as_deref();
        studio.filter(|_| self.code_editor.shown)
    }

    /// What the panel waits to have picked on the focused chart: a bar to stop at, or the bars
    /// whose log messages to list.
    pub(super) fn code_editor_pick(&self) -> Option<PickKind> {
        self.shown_editor()?.chart_pick()
    }

    /// The bars the panel's Logs tab has the focused chart mark.
    pub(super) fn code_editor_logs_band(&self) -> Option<(i64, i64)> {
        self.shown_editor()?.logs_band()
    }

    pub(super) fn cancel_code_editor_pick(&mut self) {
        if let Some(studio) = self.code_editor_mut() {
            studio.cancel_chart_pick();
        }
    }

    fn apply_editor_action(
        &mut self,
        action: PineStudioAction,
        actions: &mut Vec<WorkspaceAction>,
    ) {
        let focused = self.resolved_focused_id();
        let card = self
            .charts
            .iter_mut()
            .find(|chart| Some(chart.id) == focused)
            .map(|chart| &mut chart.chart);
        actions.push(match action {
            PineStudioAction::ClearLogs { instance } => {
                if let Some(card) = card {
                    card.clear_pine_logs(instance);
                }
                return;
            }
            PineStudioAction::SetLogging { instance, enabled } => {
                if let Some(card) = card {
                    card.set_pine_logging(instance, enabled);
                }
                return;
            }
            PineStudioAction::ShowReport => {
                let script = self
                    .code_editor
                    .studio
                    .as_ref()
                    .and_then(|studio| studio.open_script_id());
                let strategy = card
                    .and_then(|card| instance_of(card.pine_instances(), script))
                    .map(|instance| instance.id);
                self.report.open(strategy);
                return;
            }
            PineStudioAction::AddToChart {
                script_id,
                name,
                source,
            } => {
                if let Some(chart_id) = self.resolved_focused_id() {
                    self.add_script(chart_id, NewScript::new(Some(script_id), &name, &source));
                }
                return;
            }
            PineStudioAction::CloseDock => {
                self.hide_code_editor();
                return;
            }
            PineStudioAction::SavePineAlert(alert) => WorkspaceAction::SavePineAlert(alert),
            PineStudioAction::OpenAlpacaSettings => WorkspaceAction::OpenAlpacaSettings,
            PineStudioAction::OpenOandaSettings => WorkspaceAction::OpenOandaSettings,
            PineStudioAction::OpenTiingoSettings => WorkspaceAction::OpenTiingoSettings,
            PineStudioAction::OpenBitpandaSettings => WorkspaceAction::OpenBitpandaSettings,
            PineStudioAction::OpenTwelveDataSettings => WorkspaceAction::OpenTwelveDataSettings,
            PineStudioAction::OpenWebhookSettings => WorkspaceAction::OpenWebhookSettings,
            PineStudioAction::OpenAiSettings => WorkspaceAction::OpenAiSettings,
            PineStudioAction::OpenEditorThemeSettings => WorkspaceAction::OpenEditorThemeSettings,
        });
    }
}

/// The market a Pine Studio tab saved as its preview chart's.
#[derive(Deserialize)]
struct StudioMarket {
    ticker: String,
    source: DataSource,
}

/// The chart's instance of the script the editor has open.
fn instance_of<'a>(
    instances: &'a [PineInstance],
    script: Option<&str>,
) -> Option<&'a PineInstance> {
    instances
        .iter()
        .find(|instance| script.is_some() && instance.saved_script_id() == script)
}

/// How the focused chart runs the script the editor has open.
fn chart_run<'a>(
    charts: &'a [Chart],
    focused: Option<u64>,
    script: Option<&str>,
) -> Option<ChartRun<'a>> {
    let card = &charts.iter().find(|chart| Some(chart.id) == focused)?.chart;
    let instance = instance_of(card.pine_instances(), script)?;
    Some(ChartRun {
        instance: instance.id,
        source: &instance.source,
        error: card
            .pine_status(instance.id)
            .and_then(|status| status.error),
        logs: card.pine_logs(instance.id),
        logging: card.pine_logging(instance.id),
        fired_alerts: card
            .pine_status(instance.id)
            .is_some_and(|status| !status.output.alerts.is_empty()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    /// What the app does with a saved Pine Studio tab, over a store holding `settings`.
    fn restored(settings: &[(&str, serde_json::Value)]) -> ChartWorkspace {
        let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
        for (key, value) in settings {
            store.lock().unwrap().set_setting(key, value).unwrap();
        }
        let book = WatchlistQuoteBook::default();
        ChartWorkspace::from_studio_tab(
            7,
            Arc::new(Mutex::new(WatchlistStore::new(store.clone()))),
            book.clone(),
            WatchlistQuoteCoordinator::new(book, Arc::new(|| {})),
            store,
            &egui::Context::default(),
        )
    }

    #[test]
    fn a_saved_pine_studio_tab_comes_back_as_a_chart_tab_with_the_editor_open() {
        let workspace = restored(&[
            (
                "pineStudio.layout",
                serde_json::json!({ "selectedScriptId": "abc" }),
            ),
            (
                "scriptPreview.market",
                serde_json::json!({ "ticker": "ETHUSDT", "source": DataSource::Binance }),
            ),
            (
                "scriptPreview.timeRange",
                serde_json::json!(Timeframe::HOUR_1),
            ),
        ]);
        assert!(workspace.code_editor_shown());
        let script = workspace.code_editor.persisted().expect("shown").script_id;
        assert_eq!(script.as_deref(), Some("abc"), "on its script");
        assert_eq!(workspace.timeframe(), Timeframe::HOUR_1);
        let markets: Vec<&str> = workspace.charts.iter().map(|c| c.symbol.as_str()).collect();
        assert_eq!(markets, ["ETHUSDT"], "on its preview chart's market");

        let fresh = restored(&[]);
        assert!(fresh.code_editor_shown());
        assert_eq!(fresh.timeframe(), Timeframe::DAY_1);
        assert_eq!(fresh.charts[0].symbol, "BTCUSDT");
    }
}
