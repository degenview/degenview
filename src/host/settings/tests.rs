use super::*;
use crate::model::webhook::{WebhookEndpoint, WebhookHttpMethod};
use crate::service::work_queue::{JOB_DEADLINE, wait_until};
use crate::ui::settings::snapshots::{SnapshotsAction, SnapshotsState};
use crate::ui::webhook::settings::{WebhookSettingsAction, WebhookSettingsState, WebhookTestState};
use std::sync::mpsc;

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
    let mut page = WebhooksPage::default();
    let mut state = WebhookSettingsState::default();
    page.apply(
        WebhookSettingsAction::Test {
            endpoint: Box::new(endpoint),
            message: "{}".into(),
        },
        &store,
        &mut state,
        0,
    );
    assert_eq!(page.tests.len(), 1, "the request is in flight, not awaited");

    let ctx = egui::Context::default();
    wait_until("the webhook test never ended", || {
        page.collect_test_results(&ctx, &mut state);
        page.tests.is_empty()
    });
    assert!(matches!(
        state.test_state(7),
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
    let mut page = WebhooksPage::default();
    let mut state = WebhookSettingsState::default();
    let test = |page: &mut WebhooksPage, state: &mut WebhookSettingsState| {
        let action = WebhookSettingsAction::Test {
            endpoint: Box::new(endpoint.clone()),
            message: "{}".into(),
        };
        page.apply(action, &store, state, 0);
    };
    let save = |page: &mut WebhooksPage, state: &mut WebhookSettingsState| {
        let edited = crate::ui::webhook::editor::WebhookEditorResult {
            id: Some(endpoint.id),
            name: "Hook".into(),
            description: String::new(),
            url: "https://example.com/new".into(),
            method: WebhookHttpMethod::Post,
            headers: Vec::new(),
            secret: String::new(),
            is_enabled: true,
        };
        page.apply(WebhookSettingsAction::Save(edited), &store, state, 1);
    };

    // In flight.
    test(&mut page, &mut state);
    save(&mut page, &mut state);
    assert!(page.tests.is_empty());

    // Finished.
    test(&mut page, &mut state);
    let ctx = egui::Context::default();
    wait_until("the webhook test never ended", || {
        page.collect_test_results(&ctx, &mut state);
        page.tests.is_empty()
    });
    assert_ne!(state.test_state(endpoint.id), WebhookTestState::NotTested);
    save(&mut page, &mut state);
    assert_eq!(state.test_state(endpoint.id), WebhookTestState::NotTested);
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
    let mut page = WebhooksPage::default();
    page.secrets
        .set_secret(endpoint.id, "secret")
        .expect("secret");
    let deleted = page.apply(
        WebhookSettingsAction::Delete(endpoint.id),
        &store,
        &mut WebhookSettingsState::default(),
        1_000,
    );
    assert_eq!(deleted, None);
    assert!(page.secrets.has_secret(endpoint.id));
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

/// What was changed in Settings is applied with the store locked, and every change on the
/// Snapshots page is saved from there: saving must use that lock, not wait for it (which never ends).
#[test]
fn a_snapshot_setting_changed_in_settings_is_saved_without_locking_the_store_twice() {
    use crate::model::chart::snapshot::{SELF_HOSTED, SnapshotPrefs, SnapshotScale};
    let shared: crate::store::SharedStore = Arc::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("a store"),
    ));
    let snapshots = crate::host::snapshot::SnapshotHost::load(shared.clone());
    let page = SnapshotsPage::new(snapshots.clone());
    let (done, finished) = mpsc::channel();
    let worker_store = shared.clone();
    std::thread::spawn(move || {
        let store = worker_store.lock().expect("the store");
        let mut state = SnapshotsState::default();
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
            page.apply(action, &store, &mut state);
        }
        let _ = done.send(state.status.take());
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

/// The hosts and the values that the app hands the window, over `store`.
fn surroundings(store: &SharedStore) -> (SettingsServices, SettingsSnapshot) {
    use std::sync::Mutex;
    let paper = crate::host::paper::PaperHost::load(store.clone());
    let exchange = degenview_brokers::coinbase::fake::CoinbaseExchange::start();
    let brokers = crate::host::broker::BrokerHost::new(
        Arc::new(degenview_brokers::MemorySecretStore::new()),
        Arc::new(crate::host::broker::store_journal(store.clone())),
        Some(store.clone()),
        crate::host::broker::test_support::env(&exchange),
        crate::host::broker::test_support::runtime,
    );
    let services = SettingsServices {
        updates: UpdateHost::new(),
        sync: SyncHost::new(
            store.clone(),
            None,
            None,
            std::env::temp_dir().join("degenview-settings-window-test"),
            Arc::new(|| {}),
        ),
        trading_hub: TradingHub::new(brokers, Arc::new(Mutex::new(paper)), Some(store.clone())),
    };
    let snapshot = SettingsSnapshot {
        notifications: Default::default(),
        health: Default::default(),
        webhook_uses: Default::default(),
        mcp: McpView {
            status: crate::mcp::state::McpStatus::Disabled,
            settings: Default::default(),
            clients: Vec::new(),
            global: crate::model::mcp::PermissionSet::read_only(),
            fresh_token: None,
            load_error: None,
            can_reset: false,
            notice: None,
            activity: Default::default(),
            activity_unreadable: 0,
            tls_fingerprint: None,
        },
        doji: None,
        now_ms: 10_000,
    };
    (services, snapshot)
}

fn shared_store() -> SharedStore {
    Arc::new(std::sync::Mutex::new(
        Store::open_in_memory().expect("a store"),
    ))
}

/// MCP requests run, and the alert service reports, on the main window's frames: with the pointer
/// still, these two pages would keep showing what was true when it last moved.
#[test]
fn the_notifications_and_mcp_pages_draw_again_with_no_input() {
    use crate::ui::render_tests::Screen;

    let store = shared_store();
    let (services, snapshot) = surroundings(&store);
    for section in [SettingsSection::Notifications, SettingsSection::Mcp] {
        let mut host = SettingsHost::default();
        host.open_page(SettingsPage::Section(section));
        let mut screen = Screen::new(egui::vec2(880.0, 600.0));
        let mut delay = Duration::ZERO;
        // A context repaints its first frames at once whatever is asked.
        for _ in 0..10 {
            let output = screen.run(Vec::new(), |ui| {
                host.show(
                    &ui.ctx().clone(),
                    &store,
                    &services,
                    &snapshot,
                    |_, _, _| Vec::new(),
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

/// A page may call a service that takes the store itself, which would never end if the window held
/// it while drawing. What the page asks for is then applied to what is stored by that time.
#[test]
fn every_page_draws_with_the_store_free_and_its_changes_reach_it_after() {
    let store = shared_store();
    let (services, snapshot) = surroundings(&store);
    let ctx = egui::Context::default();
    let endpoint = WebhookEndpoint::new("Hook", "https://example.com/hook", 0);
    let mut host = SettingsHost::default();
    for section in SettingsSection::ALL {
        host.open_page(SettingsPage::Section(section));
        let asked = host.show(&ctx, &store, &services, &snapshot, |_, _, _| {
            let store = store.try_lock().expect("the store is free while drawing");
            store
                .replace_webhook_endpoints(std::slice::from_ref(&endpoint))
                .expect("saved meanwhile");
            vec![
                SettingsAction::OpenLoginItems,
                SettingsAction::Webhook(WebhookSettingsAction::Delete(endpoint.id)),
            ]
        });
        assert_eq!(
            asked,
            [
                SettingsHostAction::OpenLoginItems,
                SettingsHostAction::EndpointDeleted(endpoint.id)
            ],
            "{section:?}: in the order they were asked for"
        );
        assert_eq!(lock(&store).webhook_endpoints(), []);
    }
}

#[test]
fn a_closed_window_draws_nothing() {
    let store = shared_store();
    let (services, snapshot) = surroundings(&store);
    let asked = SettingsHost::default().show(
        &egui::Context::default(),
        &store,
        &services,
        &snapshot,
        |_, _, _| unreachable!("the window is closed"),
    );
    assert_eq!(asked, []);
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
