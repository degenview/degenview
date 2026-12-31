//! The Pine editor docked at the right of a chart tab, as on TradingView. The tab owns it: closing
//! the panel only hides it, so what is typed and its undo history stay until the tab goes.

use super::chart::displayed_candles;
use super::{ChartWorkspace, WorkspaceAction};
use crate::host::editor_theme::EditorThemeHost;
use crate::model::pine::command::NewScript;
use crate::model::pine::logs_view::SourceTarget;
use crate::pine_studio::run_bars::ChartBars;
use crate::pine_studio::{ExitDecision, ExitReason, OpenScript, PineStudio, PineStudioAction};
use crate::ui::{self, PickKind};
use eframe::egui;
use serde::{Deserialize, Serialize};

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

    /// Closes the panel and hands over its script, for the Pine Studio tab to take.
    pub fn move_code_editor_out(&mut self) -> Option<OpenScript> {
        self.hide_code_editor();
        self.code_editor_mut()?.take_open()
    }

    fn editor_studio(&mut self) -> &mut PineStudio {
        let id = self.id;
        let editor = &mut self.code_editor;
        editor.studio.get_or_insert_with(|| {
            let themes = editor.themes.clone().unwrap_or_default();
            let mut studio = PineStudio::docked(id, self.store.clone(), themes);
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
        let studio = self.editor_studio();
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
                studio.dock_ui(ui, chart)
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
        let cut = self.replay.cut_ms();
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
        let candles = displayed_candles(&chart.candles, cut);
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
        actions.push(match action {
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
            PineStudioAction::OpenInTab { new_window } => {
                WorkspaceAction::MovePineEditor { new_window }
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
