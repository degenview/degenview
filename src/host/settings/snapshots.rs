//! Settings ▸ Snapshots: the chart snapshot choices, which every window shares.

use crate::host::snapshot::SnapshotHost;
use crate::model::chart::snapshot::SnapshotPrefs;
use crate::store::Store;
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::snapshots::{SnapshotsAction, SnapshotsInput, SnapshotsState};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct SnapshotsPage {
    host: SnapshotHost,
    prefs: SnapshotPrefs,
    /// When the choices were last read again, for what iCloud Sync applied meanwhile.
    read_at: Option<Instant>,
}

impl SnapshotsPage {
    pub(super) fn new(host: SnapshotHost) -> Self {
        Self {
            host,
            ..Self::default()
        }
    }

    /// Read again every second, like the assistant's: a change another Mac made reaches the page.
    pub(super) fn refresh(&mut self, store: &Store) {
        if self
            .read_at
            .is_none_or(|at| at.elapsed() > Duration::from_secs(1))
        {
            self.host.refresh(Some(store));
            self.read_at = Some(Instant::now());
        }
        self.prefs = self.host.prefs();
    }

    pub(super) fn input(&self) -> SnapshotsInput<'_> {
        SnapshotsInput {
            prefs: &self.prefs,
            secrets: self.host.secrets(),
        }
    }

    /// Applies what the page changed. A failure is said on the page, on the row it is about.
    pub(super) fn apply(&self, action: SnapshotsAction, store: &Store, state: &mut SnapshotsState) {
        let held = Some(store);
        // The row a result is about, if it is about one, and what to say.
        let (row, result): (Option<&'static str>, Result<Option<StatusMessage>, String>) =
            match action {
                SnapshotsAction::SetProvider(provider) => {
                    (None, self.host.set_provider(held, provider).map(|()| None))
                }
                SnapshotsAction::Save {
                    provider,
                    fields,
                    secrets,
                } => {
                    let result = self
                        .host
                        .set_fields(held, provider, &fields)
                        .and_then(|()| {
                            secrets.iter().try_for_each(|(key, value)| {
                                self.host.save_secret(provider, key, value)
                            })
                        });
                    if result.is_ok() {
                        state.saved(provider);
                    }
                    (
                        Some(provider),
                        result.map(|()| {
                            Some(if secrets.is_empty() {
                                StatusMessage::saved()
                            } else {
                                StatusMessage::saved_securely()
                            })
                        }),
                    )
                }
                SnapshotsAction::RemoveSecret { provider, field } => (
                    Some(provider),
                    self.host
                        .remove_secret(provider, field)
                        .map(|()| Some(StatusMessage::removed())),
                ),
                SnapshotsAction::IncludeTrading(include) => (
                    None,
                    self.host.set_include_trading(held, include).map(|()| None),
                ),
                SnapshotsAction::Scale(scale) => {
                    (None, self.host.set_scale(held, scale).map(|()| None))
                }
                SnapshotsAction::ForgetConsent => {
                    (None, self.host.forget_consent(held).map(|()| None))
                }
            };
        let status = match result {
            Ok(status) => status,
            Err(error) => Some(StatusMessage::error(error)),
        };
        match row {
            Some(provider) => {
                state.say_for(provider, status);
                state.status = None;
            }
            None => state.status = status,
        }
    }
}
