//! The alert runtime's standing with the system: who runs it (this window or the login-item
//! agent), the background service that runs it while the app is closed, and committing a saved
//! price alert to its queue.

use crate::host::alert::runtime::{
    AlertRuntimeLease, GuiRuntimeDecision, agent_is_stale, gui_runtime_decision,
};
use crate::host::alert::status_checks::{InView, StatusChecks};
use crate::host::mcp::alert::SaveAlert;
use crate::model::alert::{
    AlertPrecondition, AlertRuntimeCommand, AlertRuntimeCommandPayload, AlertRuntimeHealth,
    AlertServiceState, PriceAlert,
};
use crate::service::alert::background_service::{BackgroundAlertService, NativeServiceStatus};
use crate::service::alert::macos_notifications::Notifier;
use crate::store::Store;
use degenview_market_core::lock::lock;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

pub(super) struct AlertRuntimeControl {
    lease: Option<AlertRuntimeLease>,
    registration_attempted_at_ms: i64,
    pub(super) service_state: AlertServiceState,
    pub(super) status_checks: StatusChecks,
    /// A status query running off the UI thread; its answer replaces `service_state`.
    pub(super) status_probe: Option<mpsc::Receiver<AlertServiceState>>,
    /// A restart of the login item running off the UI thread; its outcome is a registration.
    pub(super) restart: Option<mpsc::Receiver<NativeServiceStatus>>,
    /// This run has already restarted a stale agent. A second try would loop on an agent that
    /// stays up (the system refused to stop it): Settings ▸ Alerts' Retry is the way from there.
    pub(super) agent_restarted: bool,
}

impl AlertRuntimeControl {
    pub(super) fn new(service_state: AlertServiceState, now_ms: i64) -> Self {
        Self {
            lease: None,
            registration_attempted_at_ms: now_ms,
            service_state,
            status_checks: StatusChecks::new(now_ms),
            status_probe: None,
            restart: None,
            agent_restarted: false,
        }
    }

    pub(super) fn retrying(&mut self, service_state: AlertServiceState, now_ms: i64) {
        self.lease = None;
        self.registration_attempted_at_ms = now_ms;
        self.service_state = service_state;
        self.status_checks.registered(now_ms);
        // A query started before this registration would report the state from before it.
        self.status_probe = None;
    }

    /// Whether the agent that owns the runtime is from another build than `own_build` and has not
    /// been restarted yet. True once per run: it records the request.
    pub(super) fn takes_restart_of_stale_agent(
        &mut self,
        health: &AlertRuntimeHealth,
        now_ms: i64,
        own_build: &str,
    ) -> bool {
        let stale = self.restart.is_none()
            && !self.agent_restarted
            && agent_is_stale(self.service_state, health, now_ms, own_build);
        self.agent_restarted |= stale;
        stale
    }

    /// Takes the answer of a finished status query, if there is one.
    pub(super) fn poll_service_status(&mut self) {
        let Some(receiver) = &self.status_probe else {
            return;
        };
        match receiver.try_recv() {
            Ok(state) => {
                self.service_state = state;
                self.status_checks.answered(state);
                self.status_probe = None;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.status_checks.unanswered();
                self.status_probe = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }
}

/// Who runs the alert runtime this frame, as [`AlertRegistration::decide`] found it.
pub(super) struct RuntimeTurn {
    pub(super) decision: GuiRuntimeDecision,
    /// This app holds the runtime lease.
    pub(super) owns_lease: bool,
    pub(super) service_state: AlertServiceState,
}

/// The notifier, the background alert service and the runtime's control state, which a saved
/// price alert and Settings ▸ Alerts' Retry both reach. Cheap to clone; the Settings and Alerts
/// windows each hold one.
///
/// Lock order: the runtime control before the background service when both are held (`decide`,
/// `retry`); `commit` takes them one after the other, never together.
#[derive(Clone)]
pub(in crate::app) struct AlertRegistration {
    notifier: Arc<dyn Notifier>,
    background_service: Arc<Mutex<BackgroundAlertService>>,
    pub(super) runtime_control: Arc<Mutex<AlertRuntimeControl>>,
}

impl AlertRegistration {
    pub(super) fn new(
        notifier: Arc<dyn Notifier>,
        background_service: BackgroundAlertService,
        runtime_control: AlertRuntimeControl,
    ) -> Self {
        Self {
            notifier,
            background_service: Arc::new(Mutex::new(background_service)),
            runtime_control: Arc::new(Mutex::new(runtime_control)),
        }
    }

    pub(super) fn notifier(&self) -> &Arc<dyn Notifier> {
        &self.notifier
    }

    /// Queues a saved price alert for the runtime and makes sure notifications and the background
    /// service are ready for it. Shared by the chart windows' sheet and the Alerts window's Edit.
    pub(in crate::app) fn commit(
        &self,
        store: &Store,
        alert: Box<PriceAlert>,
        baseline: Option<f64>,
        now: i64,
    ) {
        // The sheets have always ignored a failed save; the side effects below are skipped though.
        let _ = self.commit_checked(store, alert, baseline, None, now);
    }

    /// [`Self::commit`] for a caller that must know whether the alert reached the queue: the MCP
    /// server. Returns the id of the queued save command. A save that could not be queued is an
    /// error and has no side effects: no notification authorization is requested and no service
    /// is registered for an alert that does not exist. `precondition` is checked by the runtime.
    pub(in crate::app) fn commit_checked(
        &self,
        store: &Store,
        alert: Box<PriceAlert>,
        baseline: Option<f64>,
        precondition: Option<AlertPrecondition>,
        now: i64,
    ) -> rusqlite::Result<u64> {
        let mut save =
            AlertRuntimeCommand::new(AlertRuntimeCommandPayload::Save { alert, baseline }, now);
        save.precondition = precondition;
        store.enqueue_alert_command(&save)?;
        self.enable_monitoring(store, now);
        Ok(save.id)
    }

    pub(in crate::app) fn enable_monitoring(&self, store: &Store, now: i64) {
        // Best effort from here: the alert itself is safely queued.
        let _ = store.enqueue_alert_command(&AlertRuntimeCommand::new(
            AlertRuntimeCommandPayload::RequestNotificationAuthorization,
            now,
        ));
        let notifier = Arc::clone(&self.notifier);
        std::thread::spawn(move || {
            let _ = notifier.request_authorization();
        });
        let service_state = self
            .background_service
            .lock()
            .map(|mut service| service.ensure_registered())
            .unwrap_or(AlertServiceState::Failed);
        if let Ok(mut control) = self.runtime_control.lock() {
            control.retrying(service_state, now);
        }
    }

    /// Settings ▸ Alerts' Retry: registers the background service again.
    pub(in crate::app) fn retry(&self, now: i64) {
        if let Ok(mut control) = self.runtime_control.lock() {
            control.lease = None;
            if let Ok(mut service) = self.background_service.lock() {
                let state = service.retry_registration();
                control.retrying(state, now);
            }
        }
    }

    /// Settings ▸ Alerts' Login Items: opens them in System Settings and watches for what the
    /// user switches there.
    pub(in crate::app) fn open_login_items(&self) {
        BackgroundAlertService::open_login_items();
        lock(&self.runtime_control).status_checks.sent_to_settings();
    }

    /// Takes what the user has in front of them this frame, which says when to ask the system for
    /// the service's status again.
    pub(super) fn look(&self, now: i64, in_view: InView) {
        lock(&self.runtime_control).status_checks.look(now, in_view);
    }

    /// Who runs the alert runtime this frame: takes a finished service status query's answer,
    /// starts the next query when one is due, and takes or gives up the runtime lease.
    pub(super) fn decide(&self, health: &AlertRuntimeHealth, now: i64) -> RuntimeTurn {
        self.decide_for_build(health, now, crate::build_info::BUILD_ID)
    }

    pub(super) fn decide_for_build(
        &self,
        health: &AlertRuntimeHealth,
        now: i64,
        own_build: &str,
    ) -> RuntimeTurn {
        let mut control = lock(&self.runtime_control);
        self.poll_restart(&mut control, now);
        control.poll_service_status();
        if control.status_probe.is_none() && control.status_checks.due(now) {
            match self.background_service.lock() {
                Ok(service) => {
                    let probe = service.status_probe();
                    let (sender, receiver) = mpsc::channel();
                    // Not the shared work queue: a slow system service must not hold up
                    // provider requests, nor they it.
                    std::thread::spawn(move || {
                        let _ = sender.send(probe());
                    });
                    control.status_probe = Some(receiver);
                }
                Err(_) => control.service_state = AlertServiceState::Failed,
            }
            control.status_checks.asked(now);
        }
        let decision = gui_runtime_decision(
            control.service_state,
            health,
            now,
            control.registration_attempted_at_ms,
        );
        if decision == GuiRuntimeDecision::Agent
            && control.takes_restart_of_stale_agent(health, now, own_build)
        {
            self.restart_agent(&mut control);
        }
        if decision != GuiRuntimeDecision::Foreground {
            control.lease = None;
        } else if control.lease.is_none()
            && let Some(directory) = crate::paths::data_dir()
        {
            control.lease = AlertRuntimeLease::try_acquire(&directory).ok().flatten();
        }
        RuntimeTurn {
            decision,
            owns_lease: control.lease.is_some(),
            service_state: control.service_state,
        }
    }

    /// Stops the login item that an update left running from the replaced bundle and registers it
    /// again from this one. The system call blocks, so it runs on its own thread; `poll_restart`
    /// takes the outcome. The lease goes at once so the new agent can take over.
    fn restart_agent(&self, control: &mut AlertRuntimeControl) {
        let restart = lock(&self.background_service).restart_task();
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = sender.send(restart());
        });
        control.restart = Some(receiver);
        control.lease = None;
    }

    /// Takes the outcome of a finished restart as a registration, which also gives the new agent
    /// its start-up grace before this app runs the alerts itself.
    fn poll_restart(&self, control: &mut AlertRuntimeControl, now: i64) {
        let Some(receiver) = &control.restart else {
            return;
        };
        match receiver.try_recv() {
            Ok(status) => {
                let state = lock(&self.background_service).record_registration(status);
                control.restart = None;
                control.retrying(state, now);
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                control.status_checks.unanswered();
                control.restart = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    pub(super) fn service_state(&self) -> AlertServiceState {
        lock(&self.runtime_control).service_state
    }
}

/// The MCP server's alert commands save a new alert the way the sheet does.
impl SaveAlert for AlertRegistration {
    fn save_checked(
        &self,
        store: &Store,
        alert: Box<PriceAlert>,
        baseline: Option<f64>,
        precondition: Option<AlertPrecondition>,
        now: i64,
    ) -> rusqlite::Result<u64> {
        self.commit_checked(store, alert, baseline, precondition, now)
    }
}
