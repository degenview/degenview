//! The console's Logs tab: what the script in the editor wrote on the focused chart, next to the
//! code that wrote it, or the messages of a debugging session while there is one.
//!
//! It is the chart workspace's pane (`ui::pine::logs_view`, without its title), so its filters and
//! rows are the same. "Source code" lands in the editor, and "Scroll to bar" and the range of bars
//! are the chart's next to it.

use crate::i18n::tr;
use crate::model::pine::logs_view::{LogsPrefs, SourceTarget};
use crate::pine_studio::commands::Cmd;
use crate::pine_studio::{ChartRun, PineStudio, PineStudioAction};
use crate::store::SharedStore;
use crate::ui::pine::logs_view::{self as view, Feed, LogsAction, LogsState, ScriptEntry};
use degenview_pine::logs::{LogEvent, LogHistory};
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

/// The tab's content. What the rows ask for is pushed to `cmds`, with the message itself where one
/// was clicked: the run's messages are the chart's, and only lent for this frame.
pub(in crate::pine_studio) fn tab(
    ui: &mut Ui,
    run: Option<&ChartRun<'_>>,
    debug: &crate::pine_studio::debug::DebugPanel,
    state: &mut LogsState,
    name: &str,
    cmds: &RefCell<Vec<Cmd>>,
) {
    // While there is a debugging session its messages are shown: the script's own `log.*()` calls,
    // and the logpoints. The pane is the same; only what feeds it changes.
    let debugging = debug.has_logs();
    let instance = run.map_or(0, |run| run.instance);
    let scripts = vec![ScriptEntry {
        id: instance,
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
        let logging = run.map(|run| run.logging);
        match run.and_then(|run| run.logs.as_ref()) {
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
    let history: &LogHistory = feed.history;
    let logged = |sequence: u64| -> Option<Box<LogEvent>> {
        history
            .buffer()
            .iter()
            .find(|event| event.sequence == sequence)
            .cloned()
            .map(Box::new)
    };
    for action in view::show(ui, state, &scripts, Some(feed)) {
        let cmd = match action {
            LogsAction::Source(sequence) => logged(sequence).map(Cmd::LogSource),
            LogsAction::ScrollToBar(sequence) => {
                logged(sequence).map(|event| Cmd::LogScroll(event.bar_time_ms))
            }
            action => Some(Cmd::Logs(action)),
        };
        cmds.borrow_mut().extend(cmd);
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

    /// Once a frame, before the panes draw: tells the tab whether the chart waits for a drag and
    /// takes the bars the drag marked.
    pub(in crate::pine_studio) fn sync_logs_range(&mut self) {
        self.logs.view.picking = self.is_picking_range();
        let calendar = self.run_bars().map(|bars| bars.calendar());
        self.logs.view.calendar = calendar;
        if let Some((from_ms, to_ms)) = self.take_picked_range() {
            self.logs.view.set_range(from_ms, to_ms);
        }
    }

    /// The bars the Logs tab is filtered to, as the chart marks them.
    pub(in crate::pine_studio) fn filtered_range(&self) -> Option<(i64, i64)> {
        let range = self.logs.view.filter.range?;
        Some((range.from_ms, range.to_ms))
    }

    /// What the tab's toolbar asked for, on the messages of `instance` (none where the script is
    /// not on the chart).
    pub(in crate::pine_studio) fn apply_logs_action(&mut self, action: LogsAction) {
        let instance = self.chart_instance;
        match action {
            LogsAction::PickRange => self.begin_range_pick(),
            LogsAction::CancelPick => self.cancel_range_pick(),
            LogsAction::Clear if self.debug.has_logs() => self.debug.logs.clear(),
            LogsAction::Clear => {
                if let Some(instance) = instance {
                    self.actions.push(PineStudioAction::ClearLogs { instance });
                }
            }
            LogsAction::SetLogging(_, enabled) => {
                if let Some(instance) = instance {
                    self.actions
                        .push(PineStudioAction::SetLogging { instance, enabled });
                }
            }
            // `tab` turns these into commands that carry the message.
            LogsAction::Close
            | LogsAction::Select(_)
            | LogsAction::Source(_)
            | LogsAction::ScrollToBar(_) => {}
        }
    }

    /// "Source code" of a message.
    pub(in crate::pine_studio) fn reveal_logged(&mut self, event: &LogEvent) {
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
}

#[cfg(test)]
mod tests;
