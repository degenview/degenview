//! Settings ▸ Network: the proxy and the DNS server, and what their workers answer.

use super::dns_check::DnsChecker;
use crate::i18n::tr;
use crate::service::net::dns::DohConfig;
use crate::service::net::proxy::{self, ApplyReport, ProxyConfig, Status};
use crate::service::notify::Notify;
use crate::store::Store;
use crate::store::frame_cache::ChangeCached;
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::network::{NetworkAction, NetworkInput, NetworkState};
use eframe::egui;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct NetworkPage {
    /// The saved settings, read again only after a write.
    saved_proxy: ChangeCached<ProxyConfig>,
    saved_doh: ChangeCached<DohConfig>,
    proxy: Arc<ProxyConfig>,
    doh: Arc<DohConfig>,
    /// The try of the DNS server the page shows.
    dns_check: DnsChecker,
}

impl NetworkPage {
    pub(super) fn refresh(&mut self, store: &Store, state: &mut NetworkState) {
        self.proxy = self
            .saved_proxy
            .get(store.change_stamp(), || ProxyConfig::load(store));
        self.doh = self
            .saved_doh
            .get(store.change_stamp(), || DohConfig::load(store));
        self.dns_check.collect();
        // What the proxy worker has to say waits here while the window is closed.
        if let Some(report) = proxy::take_report() {
            state.status = Some(match report {
                ApplyReport::PasswordSaved => StatusMessage::saved_securely(),
                ApplyReport::PasswordNotKept(error) => StatusMessage::error(tr!(
                    "The password could not be saved for later ({error}). It works until you quit DegenView.",
                    error = error.0
                )),
            });
        }
    }

    /// `status` is the proxy now in force.
    pub(super) fn input<'a>(&'a self, status: &'a Status) -> NetworkInput<'a> {
        NetworkInput {
            config: &self.proxy,
            doh: &self.doh,
            status,
            dns_check: self.dns_check.shown(),
        }
    }

    /// Saves a setting and puts it in force: the proxy on its worker, which applies it whether or
    /// not this window stays open. A failure to save is said on the page.
    pub(super) fn apply(
        &mut self,
        action: NetworkAction,
        store: &Store,
        ctx: &egui::Context,
        state: &mut NetworkState,
    ) {
        let saved = match action {
            NetworkAction::SaveProxy { config, password } => config.save(store).map(|()| {
                let done = Notify::from(ctx);
                proxy::submit(config, password, Arc::new(move || done.notify()));
            }),
            NetworkAction::SaveDns(config) => config
                .save(store)
                .map(|()| crate::service::net::apply_doh(config)),
            NetworkAction::CheckDns(config) => {
                self.dns_check.start(config, ctx);
                return;
            }
        };
        state.status = saved.err().map(|error| {
            StatusMessage::error(tr!("Could not save the settings: {error}", error = error))
        });
    }
}
