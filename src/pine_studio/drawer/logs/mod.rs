//! The Logs tab of the Pine Studio's drawer, under the preview chart: what the script in the
//! editor wrote on the preview chart, next to the code that wrote it.
//!
//! It is the chart workspace's pane (`ui::pine::logs_view`, without its title) over the preview's
//! run, so its filters and rows are the same. "Source code" lands in the editor, and "Scroll to
//! bar" moves the preview chart, which only holds the candles it fetched.
//!
//! The editor docked beside a chart has the tab too, for a debugging session's messages; "Scroll
//! to bar" and the range of bars are the chart's next to it.

use crate::i18n::tr;
use crate::model::pine::logs_view::{LogsPrefs, SourceTarget};
use crate::pine_studio::PineStudio;
use crate::pine_studio::commands::Cmd;
use crate::store::SharedStore;
use crate::ui::pine::logs_view::{self as view, Feed, LogsAction, LogsState, ScriptEntry};
use crate::ui::{PREVIEW_INSTANCE, Scrolled};
use degenview_pine::logs::LogHistory;
use eframe::egui::Ui;
use std::cell::RefCell;

const PREFS_KEY: &str = "pineLogs.prefs";

/// What the tab keeps between frames.
pub(in crate::pine_studio) struct LogsPane {
    pub(in crate::pine_studio) view: LogsState,
    prefs_saved: LogsPrefs,
}

impl LogsPane {
    pub(in crate::pine_studio) fn load(shared: &SharedStore) -> Self {
        let prefs = shared
            .lock()
            .ok()
            .and_then(|store| store.setting::<LogsPrefs>(PREFS_KEY))
            .unwrap_or_default();
        let mut view = LogsState::default();
        view.embedded = true;
        view.filter.levels = prefs.levels;
        view.filter.options = prefs.search;
        Self {
            view,
            prefs_saved: prefs,
        }
    }
}

/// The tab's content: the pane over the preview's run of the script being edited.
pub(in crate::pine_studio) fn tab(
    ui: &mut Ui,
    preview: Option<&crate::pine_studio::workspace::PreviewState>,
    debug: &crate::pine_studio::debug::DebugPanel,
    state: &mut LogsState,
    name: &str,
    cmds: &RefCell<Vec<Cmd>>,
) {
    // While there is a debugging session its messages are shown: the script's own `log.*()` calls,
    // and the logpoints. The pane is the same; only what feeds it changes.
    let debugging = debug.has_logs();
    let scripts = vec![ScriptEntry {
        id: PREVIEW_INSTANCE,
        label: if debugging {
            tr!("{name} (debugger)", name = name)
        } else {
            name.to_owned()
        },
    }];
    state.select_valid(&scripts);
    let nothing = LogHistory::default();
    let feed = if debugging {
        Feed {
            epoch: debug.log_epoch,
            history: &debug.logs,
            logging: None,
        }
    } else {
        let logging = preview.map(crate::pine_studio::workspace::PreviewState::logging);
        match preview.and_then(|preview| preview.logs()) {
            Some(logs) => Feed {
                epoch: logs.epoch,
                history: logs.history,
                logging,
            },
            None => Feed {
                epoch: 0,
                history: &nothing,
                logging,
            },
        }
    };
    for action in view::show(ui, state, &scripts, Some(feed)) {
        cmds.borrow_mut().push(Cmd::Logs(action));
    }
}

impl PineStudio {
    pub(in crate::pine_studio) fn save_logs_prefs(&mut self) {
        let prefs = self.logs.view.prefs();
        if prefs != self.logs.prefs_saved {
            self.logs.prefs_saved = prefs;
            if let Ok(store) = self.shared.lock() {
                let _ = store.set_setting(PREFS_KEY, &prefs);
            }
        }
    }

    /// Once a frame, before the panes draw: tells the tab whether the chart waits for a drag, takes
    /// the bars the drag marked, and hands the chart the band to show.
    pub(in crate::pine_studio) fn sync_logs_range(&mut self) {
        self.logs.view.picking = self.is_picking_range();
        let calendar = self.run_bars().map(|bars| bars.calendar());
        self.logs.view.calendar = calendar;
        if let Some((from_ms, to_ms)) = self.take_picked_range() {
            self.logs.view.set_range(from_ms, to_ms);
        }
        if self.dock.is_none() {
            // The tab asks the docked editor for its band (`logs_band`).
            let band = self.filtered_range();
            self.preview.set_logs_range(band);
        }
    }

    /// The bars the Logs tab is filtered to, as the chart marks them.
    pub(in crate::pine_studio) fn filtered_range(&self) -> Option<(i64, i64)> {
        let range = self.logs.view.filter.range?;
        Some((range.from_ms, range.to_ms))
    }

    pub(in crate::pine_studio) fn apply_logs_action(&mut self, action: LogsAction) {
        match action {
            LogsAction::Close | LogsAction::Select(_) => {}
            LogsAction::PickRange => self.begin_range_pick(),
            LogsAction::CancelPick => self.cancel_range_pick(),
            LogsAction::Clear if self.debug.has_logs() => self.debug.logs.clear(),
            LogsAction::Clear => self.preview.clear_logs(),
            LogsAction::SetLogging(_, enabled) => self.preview.set_logging(enabled),
            LogsAction::Source(sequence) => {
                let Some(event) = self.logged(sequence) else {
                    return;
                };
                let offset = event.range.start.offset;
                match (&event.library, self.open.as_mut()) {
                    // The call is in the script on screen: the caret goes there, nothing reopens.
                    (None, Some(open)) => open.editor.reveal_offset(offset),
                    (Some(path), _) => self.reveal_source(&SourceTarget {
                        script_id: None,
                        library: path
                            .split('/')
                            .filter(|part| !part.is_empty())
                            .nth(1)
                            .map(str::to_owned),
                        offset,
                        ran_source: None,
                    }),
                    (None, None) => {}
                }
            }
            LogsAction::ScrollToBar(sequence) => {
                let Some(event) = self.logged(sequence) else {
                    return;
                };
                if let Some(dock) = self.dock.as_mut() {
                    dock.scroll_chart_to(event.bar_time_ms);
                    return;
                }
                match self.preview.scroll_to_time(event.bar_time_ms) {
                    Scrolled::Done => {}
                    Scrolled::BeforeHistory => {
                        self.error = Some(
                            tr!("That bar is older than the candles the preview chart has loaded.")
                                .to_owned(),
                        )
                    }
                    Scrolled::NoBars => {
                        self.error = Some(tr!("The preview chart has no bars yet.").to_owned())
                    }
                }
            }
        }
    }

    fn logged(&self, sequence: u64) -> Option<degenview_pine::logs::LogEvent> {
        if self.debug.has_logs() {
            return self
                .debug
                .logs
                .buffer()
                .iter()
                .find(|event| event.sequence == sequence)
                .cloned();
        }
        self.preview
            .logs()?
            .history
            .buffer()
            .iter()
            .find(|event| event.sequence == sequence)
            .cloned()
    }
}

#[cfg(test)]
mod tests;
