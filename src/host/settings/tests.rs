use super::*;
use crate::model::webhook::WebhookHttpMethod;
use crate::service::work_queue::{JOB_DEADLINE, wait_until};
use crate::ui::webhook::settings::WebhookTestState;

#[test]
fn a_test_runs_off_the_ui_thread_and_its_result_lands_later() {
    let store = Store::open_in_memory().unwrap();
    let endpoint = WebhookEndpoint {
        id: 7,
        name: "Broken".into(),
        description: String::new(),
        url: "not a url".into(),
        method: WebhookHttpMethod::Post,
        headers: Vec::new(),
        is_enabled: true,
        created_at_ms: 0,
        updated_at_ms: 0,
    };
    let mut host = SettingsHost::default();
    let mut out = Vec::new();
    host.apply_webhook(
        WebhookSettingsAction::Test {
            endpoint: Box::new(endpoint.clone()),
            message: "{}".into(),
        },
        &store,
        std::slice::from_ref(&endpoint),
        0,
        &mut out,
    );
    assert_eq!(host.tests.len(), 1, "the request is in flight, not awaited");

    let ctx = egui::Context::default();
    wait_until("the webhook test never ended", || {
        host.collect_test_results(&ctx);
        host.tests.is_empty()
    });
    assert!(matches!(
        host.state.webhooks.test_state(7),
        WebhookTestState::Failed { .. }
    ));
}

#[test]
fn saving_an_endpoint_drops_what_was_tested_before() {
    let store = Store::open_in_memory().unwrap();
    let endpoint = WebhookEndpoint::new("Hook", "not a url", 0);
    store
        .replace_webhook_endpoints(std::slice::from_ref(&endpoint))
        .unwrap();
    let mut host = SettingsHost::default();
    let test = |host: &mut SettingsHost| {
        host.apply_webhook(
            WebhookSettingsAction::Test {
                endpoint: Box::new(endpoint.clone()),
                message: "{}".into(),
            },
            &store,
            std::slice::from_ref(&endpoint),
            0,
            &mut Vec::new(),
        );
    };
    let save = |host: &mut SettingsHost| {
        host.save(
            crate::ui::webhook::editor::WebhookEditorResult {
                id: Some(endpoint.id),
                name: "Hook".into(),
                description: String::new(),
                url: "https://example.com/new".into(),
                method: WebhookHttpMethod::Post,
                headers: Vec::new(),
                secret: String::new(),
                is_enabled: true,
            },
            &store,
            std::slice::from_ref(&endpoint),
            1,
        );
    };

    // In flight.
    test(&mut host);
    save(&mut host);
    assert!(host.tests.is_empty());

    // Finished.
    test(&mut host);
    let ctx = egui::Context::default();
    wait_until("the webhook test never ended", || {
        host.collect_test_results(&ctx);
        host.tests.is_empty()
    });
    assert_ne!(
        host.state.webhooks.test_state(endpoint.id),
        WebhookTestState::NotTested
    );
    save(&mut host);
    assert_eq!(
        host.state.webhooks.test_state(endpoint.id),
        WebhookTestState::NotTested
    );
}

#[test]
fn failed_delete_keeps_the_secret_and_reference_action() {
    let path = std::env::temp_dir().join(format!(
        "degenview-webhook-delete-{}.sqlite",
        crate::model::watchlist::new_id()
    ));
    let store = Store::open(&path).expect("open");
    let endpoint = WebhookEndpoint::new("Test", "https://example.com/hook", 1_000);
    store
        .replace_webhook_endpoints(std::slice::from_ref(&endpoint))
        .expect("seed");
    rusqlite::Connection::open(&path)
        .expect("second connection")
        .execute_batch(
            "CREATE TRIGGER reject_webhook_delete BEFORE DELETE ON webhook_endpoint
         BEGIN SELECT RAISE(ABORT, 'delete failed'); END;",
        )
        .expect("trigger");
    let mut host = SettingsHost::default();
    host.secrets
        .set_secret(endpoint.id, "secret")
        .expect("secret");
    let mut actions = Vec::new();
    host.apply_webhook(
        WebhookSettingsAction::Delete(endpoint.id),
        &store,
        std::slice::from_ref(&endpoint),
        1_000,
        &mut actions,
    );
    assert!(actions.is_empty());
    assert!(host.secrets.has_secret(endpoint.id));
    assert_eq!(store.webhook_endpoints(), vec![endpoint]);
    drop(store);
    let _ = std::fs::remove_file(path);
}

/// `SettingsHost::new` fills the rest of its fields from `Self::default()`, which builds a throwaway
/// `EditorThemeHost`. That must not change what the editors draw: at launch it replaced the saved
/// theme with Automatic before the first frame.
#[test]
fn building_the_host_leaves_the_editors_theme_alone() {
    use crate::host::editor_theme::EditorThemeHost;
    use crate::model::editor_theme::{BuiltInTheme, EditorPrefs, ThemeSelection};
    use crate::service::editor_theme::fonts::FontCatalog;
    use crate::ui::editor_appearance::{RestorePublished, current, of_built_in};
    let _published = RestorePublished;
    let store = Store::open_in_memory().expect("a store");
    store
        .set_editor_prefs(&EditorPrefs {
            selected: ThemeSelection::BuiltIn(BuiltInTheme::Dracula),
            ..EditorPrefs::default()
        })
        .unwrap();
    let themes = EditorThemeHost::new(
        store.load_editor_themes(),
        FontCatalog::with_entries(Vec::new()),
    );
    assert!(Arc::ptr_eq(&current(), &of_built_in(BuiltInTheme::Dracula)));
    let _host = SettingsHost::new(
        Default::default(),
        Default::default(),
        themes,
        Default::default(),
        Default::default(),
    );
    assert!(
        Arc::ptr_eq(&current(), &of_built_in(BuiltInTheme::Dracula)),
        "SettingsHost::new replaced the saved editor theme"
    );
}

/// The Settings window draws with the store locked, and every change on the Snapshots page
/// is saved from there: saving must use that lock, not wait for it (which never ends).
#[test]
fn a_snapshot_setting_changed_in_settings_is_saved_without_locking_the_store_twice() {
    use crate::model::chart::snapshot::{SELF_HOSTED, SnapshotPrefs, SnapshotScale};
    let shared: crate::store::SharedStore = Arc::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("a store"),
    ));
    let snapshots = crate::host::snapshot::SnapshotHost::load(shared.clone());
    let mut host = SettingsHost::new(
        Default::default(),
        snapshots.clone(),
        Default::default(),
        Default::default(),
        Default::default(),
    );
    let (done, finished) = mpsc::channel();
    let worker_store = shared.clone();
    std::thread::spawn(move || {
        let store = worker_store.lock().expect("the store");
        for action in [
            SnapshotsAction::IncludeTrading(true),
            SnapshotsAction::Scale(SnapshotScale::X1),
            SnapshotsAction::SetProvider(Some(SELF_HOSTED)),
            SnapshotsAction::Save {
                provider: SELF_HOSTED,
                fields: std::collections::BTreeMap::from([(
                    "host".to_owned(),
                    "https://snap.example.com/up".to_owned(),
                )]),
                secrets: Default::default(),
            },
            SnapshotsAction::ForgetConsent,
        ] {
            host.apply_snapshots(action, &store);
        }
        let _ = done.send(host.state.snapshots.status.take());
    });
    let status = finished
        .recv_timeout(JOB_DEADLINE)
        .expect("the settings did not wait on a lock they already hold");
    assert!(status.is_none_or(|status| !status.is_error));
    let prefs = snapshots.prefs();
    assert!(prefs.include_trading);
    assert_eq!(prefs.scale, SnapshotScale::X1);
    assert_eq!(prefs.provider.as_deref(), Some(SELF_HOSTED));
    assert_eq!(
        prefs
            .settings_of(SELF_HOSTED)
            .get("host")
            .map(String::as_str),
        Some("https://snap.example.com/up")
    );
    // It reached the database too, not only the host's memory.
    let saved: SnapshotPrefs = shared
        .lock()
        .unwrap()
        .setting(SnapshotPrefs::KEY)
        .expect("a saved setting");
    assert_eq!(saved, prefs);
}

/// MCP requests run, and the alert service reports, on the main window's frames: with the pointer
/// still, these two pages would keep showing what was true when it last moved.
#[test]
fn the_notifications_and_mcp_pages_draw_again_with_no_input() {
    use crate::mcp::state::McpStatus;
    use crate::model::mcp::{McpSettings, PermissionSet};
    use crate::ui::render_tests::Screen;
    use crate::ui::settings::mcp::McpSettingsInput;
    use crate::ui::settings::window::SettingsSection;
    use std::sync::Mutex;

    let shared: crate::store::SharedStore =
        Arc::new(Mutex::new(Store::open_in_memory().expect("a store")));
    let paper = Arc::new(Mutex::new(crate::host::paper::PaperHost::load(
        shared.clone(),
    )));
    let exchange = degenview_brokers::coinbase::fake::CoinbaseExchange::start();
    let brokers = crate::host::broker::BrokerHost::new(
        Arc::new(degenview_brokers::MemorySecretStore::new()),
        Arc::new(crate::host::broker::store_journal(shared.clone())),
        Some(shared.clone()),
        crate::host::broker::test_support::env(&exchange),
        crate::host::broker::test_support::runtime,
    );
    let hub = crate::host::trading::TradingHub::new(brokers, paper, Some(shared.clone()));
    let updates = crate::host::update::UpdateHost::new();
    let sync = crate::host::sync::SyncHost::new(
        shared.clone(),
        None,
        None,
        std::env::temp_dir().join("degenview-settings-redraw-test"),
        Arc::new(|| {}),
    );
    let (status, mcp_settings) = (McpStatus::Disabled, McpSettings::default());
    let global = PermissionSet::read_only();

    for section in [SettingsSection::Notifications, SettingsSection::Mcp] {
        let mut host = SettingsHost::new(
            Default::default(),
            crate::host::snapshot::SnapshotHost::load(shared.clone()),
            Default::default(),
            Default::default(),
            Default::default(),
        );
        host.set_open(true);
        host.state.section = section;
        let store = shared.lock().expect("the store");
        let mut screen = Screen::new(egui::vec2(880.0, 600.0));
        let mut delay = Duration::ZERO;
        // A context repaints its first frames at once whatever is asked.
        for _ in 0..10 {
            let output = screen.run(Vec::new(), |ui| {
                let mcp = McpSettingsInput {
                    status: &status,
                    settings: &mcp_settings,
                    clients: &[],
                    global: &global,
                    fresh_token: None,
                    load_error: None,
                    can_reset: false,
                    notice: None,
                    activity: &[],
                    activity_unreadable: 0,
                    now_ms: 10_000,
                    utc_offset: |_| 0,
                    tls_fingerprint: None,
                };
                host.show(
                    &ui.ctx().clone(),
                    |_, _, _, _| Vec::new(),
                    &store,
                    &Default::default(),
                    &Default::default(),
                    mcp,
                    None,
                    &updates,
                    &sync,
                    &hub,
                    10_000,
                    &|_| 0,
                );
            });
            delay = output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        assert!(
            !delay.is_zero() && delay <= Duration::from_secs(1),
            "{section:?}: {delay:?}"
        );
    }
}

mod shared_forms {
    use super::*;
    use crate::service::fundamentals;
    use crate::service::llm::prefs::AiPrefs;
    use crate::ui::settings::ai::AiAction;
    use crate::ui::settings::forms::FormAction;

    #[test]
    fn a_clone_draws_the_same_forms() {
        let forms = SharedForms::default();
        forms.with(|forms| forms.api_keys.cmc.api_key = "typed".into());
        assert_eq!(
            forms
                .clone()
                .with(|forms| forms.api_keys.cmc.api_key.clone()),
            "typed",
            "what one view typed is there in the other"
        );
    }

    #[test]
    fn the_saved_values_are_read_again_after_a_write() {
        let store = Store::open_in_memory().unwrap();
        let forms = SharedForms::default();
        assert_eq!(forms.inputs(&store).sec_contact, "");
        store
            .set_setting(fundamentals::CONTACT_KEY, &"a@example.com".to_owned())
            .unwrap();
        assert_eq!(forms.inputs(&store).sec_contact, "a@example.com");
    }

    #[test]
    fn saving_the_contact_stores_it_and_clears_a_failure() {
        let store = Store::open_in_memory().unwrap();
        let forms = SharedForms::default();
        forms.apply(&store, FormAction::SetSecContact("a@example.com".into()));
        assert_eq!(forms.inputs(&store).sec_contact, "a@example.com");
        assert_eq!(forms.with(|forms| forms.sec_edgar.status.clone()), None);
        // The address is process-wide once saved: leave none behind for other tests.
        fundamentals::set_contact("");
    }

    #[test]
    fn saved_assistant_prefs_show_at_once_without_waiting_for_the_next_read() {
        let store = Store::open_in_memory().unwrap();
        let forms = SharedForms::default();
        let mut prefs = forms.inputs(&store).ai_prefs;
        prefs.auto_apply = !prefs.auto_apply;
        forms.apply(&store, FormAction::Ai(AiAction::SavePrefs(prefs.clone())));
        assert_eq!(forms.inputs(&store).ai_prefs, prefs);
        assert_eq!(AiPrefs::load(&store), prefs, "and they are stored");
    }

    #[test]
    fn clearing_the_conversations_says_so_on_the_form() {
        let store = Store::open_in_memory().unwrap();
        let forms = SharedForms::default();
        forms.apply(&store, FormAction::Ai(AiAction::ClearHistory));
        let status = forms.with(|forms| forms.ai.status.clone());
        assert_eq!(
            status.as_ref().map(|status| status.text()).as_deref(),
            Some("Saved conversations cleared.")
        );
    }
}

#[test]
fn the_terminal_is_not_asked_again_while_a_question_waits() {
    assert!(check_is_due(None, Duration::ZERO));
    let (answer, receiver) = std::sync::mpsc::channel();
    let mut last = (std::time::Instant::now(), Pending::from_receiver(receiver));
    assert!(!check_is_due(Some(&mut last), Duration::ZERO));
    answer.send(()).unwrap();
    assert!(check_is_due(Some(&mut last), Duration::ZERO));
}
