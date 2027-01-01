//! Settings ▸ Webhooks: the saved endpoints, their secrets, and the tests in flight.

use crate::model::alert::PriceAlert;
use crate::model::alert::pine::PineAlertSubscription;
use crate::model::webhook::{EndpointId, WebhookDeliveryResult, WebhookEndpoint};
use crate::service::keychain::webhook_secrets::KeychainWebhookSecretStore;
use crate::service::webhook::delivery::{self, Mode, UreqTransport, WebhookSecretStore};
use crate::service::work_queue::{self, Pending};
use crate::store::Store;
use crate::ui::webhook::editor::WebhookEditorResult;
use crate::ui::webhook::settings::{WebhookSettingsAction, WebhookSettingsState};
use eframe::egui;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// How many price and script alerts post to each endpoint, for the delete confirmation.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct WebhookUses(HashMap<EndpointId, usize>);

impl WebhookUses {
    pub fn count(alerts: &[PriceAlert], scripts: &[PineAlertSubscription]) -> Self {
        let mut uses = Self::default();
        for endpoints in alerts
            .iter()
            .map(|alert| &alert.webhook_endpoint_ids)
            .chain(scripts.iter().map(|script| &script.webhook_endpoint_ids))
        {
            // An alert counts once, however often it names the endpoint.
            for endpoint in endpoints.iter().collect::<HashSet<_>>() {
                *uses.0.entry(*endpoint).or_default() += 1;
            }
        }
        uses
    }

    pub fn of(&self, endpoint: EndpointId) -> usize {
        self.0.get(&endpoint).copied().unwrap_or_default()
    }
}

#[derive(Default)]
pub(super) struct WebhooksPage {
    /// The saved endpoints the page shows.
    pub(super) endpoints: Arc<Vec<WebhookEndpoint>>,
    /// Shared with the jobs that run Test, so a slow endpoint never blocks the UI.
    pub(super) secrets: Arc<KeychainWebhookSecretStore>,
    transport: Arc<UreqTransport>,
    /// Tests still in flight, by endpoint; each sends its one result when it finishes.
    pub(super) tests: Vec<(EndpointId, Pending<WebhookDeliveryResult>)>,
}

impl WebhooksPage {
    pub(super) fn refresh(
        &mut self,
        ctx: &egui::Context,
        store: &Store,
        state: &mut WebhookSettingsState,
    ) {
        self.collect_test_results(ctx, state);
        self.endpoints = store.webhook_endpoints_cached();
    }

    /// Records the results of finished tests, and keeps the window repainting while any are
    /// still running so their rows update without the pointer moving.
    pub(super) fn collect_test_results(
        &mut self,
        ctx: &egui::Context,
        state: &mut WebhookSettingsState,
    ) {
        self.tests.retain_mut(|(id, test)| match test.poll() {
            Some(result) => {
                state.set_test_result(&result);
                false
            }
            None if test.is_pending() => true,
            // The job ended without an answer: the row stops saying "Testing…".
            None => {
                state.forget(*id);
                false
            }
        });
        if !self.tests.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    /// Carries out what the page asked. Returns the endpoint that was deleted, if one was: the
    /// alerts that name it are not this window's.
    pub(super) fn apply(
        &mut self,
        action: WebhookSettingsAction,
        store: &Store,
        state: &mut WebhookSettingsState,
        now_ms: i64,
    ) -> Option<EndpointId> {
        match action {
            WebhookSettingsAction::Test { endpoint, message } => {
                // The request can take its full 3 s timeout and reading the secret may prompt, so
                // it runs on the workers that wait on the user; the row shows "Testing…" until
                // `collect_test_results` (which repaints while any is in flight) hands it back.
                let id = endpoint.id;
                let transport = Arc::clone(&self.transport);
                let secrets = Arc::clone(&self.secrets);
                let test = work_queue::SNAPSHOTS.start(None, move || {
                    delivery::deliver(&*transport, &*secrets, &message, &endpoint, Mode::Test)
                });
                self.tests.push((id, test));
            }
            WebhookSettingsAction::Toggle(id) => {
                let mut next = saved(store);
                for endpoint in next.iter_mut().filter(|endpoint| endpoint.id == id) {
                    endpoint.is_enabled = !endpoint.is_enabled;
                }
                match store.replace_webhook_endpoints(&next) {
                    Ok(()) => state.save_succeeded(),
                    Err(error) => state.save_failed(error.to_string()),
                }
            }
            WebhookSettingsAction::Delete(id) => {
                let mut next = saved(store);
                next.retain(|endpoint| endpoint.id != id);
                match store.replace_webhook_endpoints(&next) {
                    Ok(()) => {
                        self.secrets.remove(id);
                        return Some(id);
                    }
                    Err(error) => state.save_failed(error.to_string()),
                }
            }
            WebhookSettingsAction::Save(result) => self.save(result, store, state, now_ms),
        }
        None
    }

    /// Creates (`id == None`) or updates an endpoint, then writes the secret. On a row-write
    /// failure the sheet stays open; on a secret-write failure the row write is rolled back
    /// (Swift parity).
    fn save(
        &mut self,
        result: WebhookEditorResult,
        store: &Store,
        state: &mut WebhookSettingsState,
        now_ms: i64,
    ) {
        let original = saved(store);
        let secret = result.secret.clone();
        let (target, next) = with_edit(&original, result, now_ms);
        if let Err(error) = store.replace_webhook_endpoints(&next) {
            state.save_failed(error.to_string());
            return;
        }
        let secret_written = if secret.is_empty() {
            self.secrets.remove(target);
            Ok(())
        } else {
            self.secrets.set_secret(target, &secret)
        };
        match secret_written {
            Ok(()) => {
                // A test, in flight or finished, was of the endpoint as it was.
                self.tests.retain(|(id, _)| *id != target);
                state.forget(target);
                state.save_succeeded();
            }
            Err(error) => {
                let _ = store.replace_webhook_endpoints(&original);
                state.save_failed(error.0);
            }
        }
    }
}

/// The endpoints as they are now: a change is made to these, never to the list a frame drew.
fn saved(store: &Store) -> Vec<WebhookEndpoint> {
    store.webhook_endpoints_cached().to_vec()
}

/// `endpoints` with what the editor entered, and the id it went to.
fn with_edit(
    endpoints: &[WebhookEndpoint],
    result: WebhookEditorResult,
    now_ms: i64,
) -> (EndpointId, Vec<WebhookEndpoint>) {
    let mut next = endpoints.to_vec();
    match result.id {
        Some(id) => {
            for endpoint in next.iter_mut().filter(|endpoint| endpoint.id == id) {
                endpoint.name = result.name.clone();
                endpoint.description = result.description.clone();
                endpoint.url = result.url.clone();
                endpoint.method = result.method;
                endpoint.headers = result.headers.clone();
                endpoint.is_enabled = result.is_enabled;
                endpoint.updated_at_ms = now_ms;
            }
            (id, next)
        }
        None => {
            let mut endpoint = WebhookEndpoint::new(result.name, result.url, now_ms);
            endpoint.description = result.description;
            endpoint.method = result.method;
            endpoint.headers = result.headers;
            endpoint.is_enabled = result.is_enabled;
            let id = endpoint.id;
            next.push(endpoint);
            (id, next)
        }
    }
}
