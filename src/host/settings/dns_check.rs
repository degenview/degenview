//! Tries the DNS-over-HTTPS server the Network page shows, off the frame.

use crate::service::net::dns::{self, DnsError, DohConfig};
use crate::service::work_queue::{self, Pending};
use crate::ui::settings::network::DnsCheck;
use eframe::egui;
use std::time::Duration;

#[derive(Default)]
pub(super) struct DnsChecker {
    shown: Option<DnsCheck>,
    pending: Option<Pending<Result<Duration, DnsError>>>,
}

impl DnsChecker {
    /// Asks the server of `config`; a check still running is forgotten.
    pub(super) fn start(&mut self, config: DohConfig, ctx: &egui::Context) {
        let asked = config.clone();
        self.pending = Some(work_queue::start(Some(ctx.into()), move || {
            dns::probe(&asked)
        }));
        self.shown = Some(DnsCheck {
            config,
            outcome: None,
        });
    }

    /// Takes the answer of a check that has finished.
    pub(super) fn collect(&mut self) {
        if let Some(pending) = &mut self.pending
            && let Some(answer) = pending.poll_or(|| Err(DnsError::Malformed))
        {
            self.pending = None;
            if let Some(shown) = &mut self.shown {
                shown.outcome = Some(answer);
            }
        }
    }

    /// The latest check, with its answer once there is one.
    pub(super) fn shown(&self) -> Option<&DnsCheck> {
        self.shown.as_ref()
    }
}
