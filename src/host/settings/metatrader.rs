//! Settings ▸ MetaTrader 5: the connection to the terminal, and asking it how it is.

use crate::model::metatrader::Settings;
use crate::service::work_queue::{self, Pending};
use crate::store::Store;
use crate::ui::settings::metatrader::{MetaTraderAction, MetaTraderInput};
use eframe::egui;
use std::time::{Duration, Instant};

/// When the terminal was asked, and the answer still to come.
type TerminalCheck = (Instant, Pending<()>);

#[derive(Default)]
pub(super) struct MetaTraderPage {
    /// The last question to the terminal about how it is, while its page is open.
    check: Option<TerminalCheck>,
}

impl MetaTraderPage {
    /// While the page is open the terminal is asked again every few seconds, off the interface's
    /// thread, so that one that has just started is found.
    pub(super) fn refresh(&mut self, ctx: &egui::Context, page_open: bool) {
        let bridge = crate::service::metatrader::bridge();
        if !page_open || !bridge.settings().enabled {
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        if check_is_due(self.check.as_mut(), Duration::from_secs(3)) {
            let asked = bridge.clone();
            let check = work_queue::start_for(
                degenview_market_core::DataSource::MetaTrader,
                None,
                move || {
                    asked.check();
                },
            );
            self.check = Some((Instant::now(), check));
        }
    }

    pub(super) fn input(&self) -> MetaTraderInput {
        let bridge = crate::service::metatrader::bridge();
        MetaTraderInput {
            settings: bridge.settings(),
            status: bridge.status(),
        }
    }

    pub(super) fn apply(&mut self, action: MetaTraderAction, store: &Store) {
        match action {
            MetaTraderAction::Save(settings) => self.save(settings, store),
        }
    }

    fn save(&mut self, settings: Settings, store: &Store) {
        // Applied even when the save fails, like the time zone.
        let _ = store.set_metatrader(&settings);
        crate::service::metatrader::bridge().configure(settings);
        self.check = None;
    }
}

/// Whether to ask the terminal again. Never while the last question waits: a terminal downloading
/// history answers nothing for minutes, and the questions would queue up ahead of the charts.
fn check_is_due(last: Option<&mut TerminalCheck>, every: Duration) -> bool {
    last.is_none_or(|(at, check)| {
        check.poll();
        !check.is_pending() && at.elapsed() >= every
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_terminal_is_not_asked_again_while_a_question_waits() {
        assert!(check_is_due(None, Duration::ZERO));
        let (answer, receiver) = std::sync::mpsc::channel();
        let mut last = (Instant::now(), Pending::from_receiver(receiver));
        assert!(!check_is_due(Some(&mut last), Duration::ZERO));
        answer.send(()).unwrap();
        assert!(check_is_due(Some(&mut last), Duration::ZERO));
    }
}
