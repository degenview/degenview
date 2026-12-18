//! The assistant built into the app calling the tools over its in-process pipe. The harness's stub
//! app answers as the real one does, and every check between the pipe and the stub (permission,
//! the question for the user, the activity log) is the code the HTTP clients go through.

use super::{ALL, Harness};
use crate::mcp::inapp::SessionError;
use crate::model::mcp::{InAppMode, Permission, PermissionSet, default_in_app_permissions};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

static NOT_CANCELLED: AtomicBool = AtomicBool::new(false);

fn object(value: Value) -> Option<rmcp::model::JsonObject> {
    value.as_object().cloned()
}

fn harness() -> Harness {
    let harness = Harness::start(&[("c1", "tok", ALL)]);
    harness
        .shared
        .set_in_app(crate::model::mcp::default_in_app_permissions());
    harness
}

/// The question the stub app has open, once the call has asked it.
fn first_question(harness: &Harness) -> u64 {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(view) = harness.confirmations().pending(Instant::now()).first() {
            return view.id;
        }
        assert!(Instant::now() < until, "a question opens");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn error_text(outcome: &crate::mcp::inapp::Outcome) -> &str {
    assert!(outcome.is_error, "{outcome:?}");
    &outcome.text
}

#[test]
fn the_list_holds_every_tool_and_says_which_the_session_may_call() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Act);
    let tools = session.tools().expect("tools");
    let granted = |name: &str| {
        tools
            .iter()
            .find(|tool| tool.name == name)
            .unwrap_or_else(|| panic!("{name} is listed"))
            .granted
    };
    assert!(granted("degenview_list_workspaces"));
    assert!(granted("degenview_add_indicator"));
    // Off until the user turns it on: the portfolio, paper trading and the user's own data.
    assert!(!granted("degenview_list_portfolios"));
    assert!(!granted("degenview_place_paper_order"));
    assert!(!granted("degenview_list_data_sources"));
    // Every tool says whether it only looks, so a client can show what Ask means.
    let list = tools
        .iter()
        .find(|tool| tool.name == "degenview_list_workspaces")
        .unwrap();
    assert!(list.read_only);
    assert!(list.input_schema.is_object());
    assert!(!list.description.is_empty());
}

#[test]
fn an_ask_session_looks_and_cannot_change_anything() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Ask);
    let tools = session.tools().unwrap();
    assert!(
        tools
            .iter()
            .filter(|tool| tool.granted)
            .all(|tool| tool.read_only),
        "Ask grants only what looks"
    );

    let listed = session
        .call("degenview_list_workspaces", None, &NOT_CANCELLED)
        .unwrap();
    assert!(!listed.is_error, "{listed:?}");

    let change = session
        .call(
            "degenview_add_indicator",
            object(json!({"workspace_id": "1", "chart_id": "2", "indicator": "ema"})),
            &NOT_CANCELLED,
        )
        .unwrap();
    assert!(
        error_text(&change).contains("PERMISSION_DENIED"),
        "{change:?}"
    );
    assert!(error_text(&change).contains("Act mode"));
    assert!(harness.indicators.lock().unwrap().is_empty());
}

#[test]
fn switching_to_act_lets_the_next_call_change_things() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Ask);
    let arguments = object(json!({
        "workspace_id": "1", "chart_id": "2", "indicator": "ema", "inputs": {"period": 50}
    }));
    let refused = session
        .call("degenview_add_indicator", arguments.clone(), &NOT_CANCELLED)
        .unwrap();
    assert!(refused.is_error);

    session.set_mode(InAppMode::Act);
    let done = session
        .call("degenview_add_indicator", arguments, &NOT_CANCELLED)
        .unwrap();
    assert!(!done.is_error, "{done:?}");
    assert_eq!(
        harness.indicators.lock().unwrap().as_slice(),
        [(1, 2, "ema".to_owned(), Some(50))]
    );
}

#[test]
fn what_the_settings_leave_off_is_refused_in_act_too() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Act);
    for tool in [
        "degenview_list_portfolios",
        "degenview_list_paper_accounts",
        "degenview_list_data_sources",
    ] {
        let outcome = session.call(tool, None, &NOT_CANCELLED).unwrap();
        assert!(
            error_text(&outcome).contains("PERMISSION_DENIED"),
            "{tool}: {outcome:?}"
        );
        assert!(
            !error_text(&outcome).contains("Settings"),
            "there is no control to send the user to: {outcome:?}"
        );
    }
    // Turning one on in the settings reaches the open session on its next call.
    let mut allowed = default_in_app_permissions();
    allowed.set(Permission::PortfolioRead, true);
    harness.shared.set_in_app(allowed);
    let outcome = session
        .call("degenview_list_portfolios", None, &NOT_CANCELLED)
        .unwrap();
    assert!(
        !error_text_or_ok(&outcome).contains("PERMISSION_DENIED"),
        "{outcome:?}"
    );
}

fn error_text_or_ok(outcome: &crate::mcp::inapp::Outcome) -> &str {
    &outcome.text
}

#[test]
fn the_maximum_permissions_of_other_programs_do_not_limit_the_assistant() {
    let harness = harness();
    // The cap that holds every credential handed to another program: reads only.
    harness.shared.replace(
        harness.shared.clients(),
        PermissionSet::of([Permission::ChartsRead]),
    );
    let session = harness.in_app(InAppMode::Act);
    let outcome = session
        .call(
            "degenview_add_indicator",
            object(json!({"workspace_id": "1", "chart_id": "2", "indicator": "ema"})),
            &NOT_CANCELLED,
        )
        .unwrap();
    assert!(!outcome.is_error, "{outcome:?}");
}

#[test]
fn a_session_has_permissions_only_while_it_is_open() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Act);
    let id = session.id().to_owned();
    assert!(harness.shared.allows(&id, Permission::ChartsRead));
    drop(session);
    assert!(!harness.shared.allows(&id, Permission::ChartsRead));
    assert!(harness.shared.in_app_sessions().is_empty());
}

#[test]
fn an_id_that_was_never_issued_is_not_a_session() {
    let harness = harness();
    for forged in ["in-app:doji:1", "in-app:doji:", "in-app:doji:999"] {
        assert!(
            harness.shared.effective(forged).is_empty(),
            "{forged} has nothing"
        );
        assert!(!harness.shared.accepts_origin(
            forged,
            &crate::mcp::state::Origin {
                peer: crate::model::mcp::Peer::from_ip("127.0.0.1".parse().unwrap()),
                remote: false,
            }
        ));
    }
}

#[test]
fn a_bearer_token_cannot_be_made_to_claim_the_in_app_identity() {
    // Over HTTP the identity comes from the credential the token matched. A credential row whose
    // id starts like a session still authenticates as that row and gets what the row grants: the
    // in-app list is never consulted for it, so the id buys nothing.
    let harness = Harness::start(&[("in-app:doji:7", "tok", &[Permission::ChartsRead])]);
    harness.shared.set_in_app(PermissionSet::everything());
    let identity = harness.shared.authenticate("tok").expect("authenticates");
    assert_eq!(identity.id, "in-app:doji:7");
    // The row is not an open session, so it has no permissions at all, not even its own grant.
    assert!(
        harness.shared.effective("in-app:doji:7").is_empty(),
        "an HTTP credential named like a session gets nothing"
    );
}

#[test]
fn removing_a_chart_asks_even_when_the_setting_is_off() {
    let harness = harness();
    harness.require_confirmation(false);
    let session = harness.in_app(InAppMode::Act);
    let removed = std::thread::scope(|scope| {
        let call = scope.spawn(|| {
            session.call(
                "degenview_remove_chart",
                object(json!({"workspace_id": "1", "chart_id": "2"})),
                &NOT_CANCELLED,
            )
        });
        // The user sees one question and says yes.
        let question = first_question(&harness);
        assert!(
            harness.draw_calls().is_empty(),
            "nothing ran before the yes"
        );
        harness.confirmations().approve(Instant::now(), question);
        call.join().unwrap().unwrap()
    });
    assert!(!removed.is_error, "{removed:?}");
    assert_eq!(
        harness.draw_calls(),
        ["remove_chart"],
        "it ran once, after the yes"
    );
}

#[test]
fn always_allow_runs_the_call_without_a_question_and_turning_it_off_asks_again() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Act);
    harness.shared.set_in_app_always_allow(true);
    let removed = session
        .call(
            "degenview_remove_chart",
            object(json!({"workspace_id": "1", "chart_id": "2"})),
            &NOT_CANCELLED,
        )
        .unwrap();
    assert!(!removed.is_error, "{removed:?}");
    assert_eq!(harness.draw_calls(), ["remove_chart"]);
    assert!(
        harness.confirmations().pending(Instant::now()).is_empty(),
        "nothing was asked"
    );
    // Back to asking: the next call opens a question and changes nothing until it is answered.
    harness.shared.set_in_app_always_allow(false);
    let asked = std::thread::scope(|scope| {
        let call = scope.spawn(|| {
            session.call(
                "degenview_remove_chart",
                object(json!({"workspace_id": "1", "chart_id": "3"})),
                &NOT_CANCELLED,
            )
        });
        let question = first_question(&harness);
        harness.confirmations().deny(Instant::now(), question);
        call.join().unwrap().unwrap()
    });
    assert!(
        error_text(&asked).contains("CONFIRMATION_DENIED"),
        "{asked:?}"
    );
    assert_eq!(harness.draw_calls(), ["remove_chart"], "only the first ran");
}

#[test]
fn a_question_of_the_assistant_names_the_assistant() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Act);
    std::thread::scope(|scope| {
        let call = scope.spawn(|| {
            session.call(
                "degenview_remove_chart",
                object(json!({"workspace_id": "1", "chart_id": "2"})),
                &NOT_CANCELLED,
            )
        });
        let question = first_question(&harness);
        let views = harness.confirmations().pending(Instant::now());
        assert_eq!(views[0].client_name, "Doji");
        harness.confirmations().deny(Instant::now(), question);
        call.join().unwrap().unwrap();
    });
}

#[test]
fn a_no_is_the_answer_and_the_call_does_not_run() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Act);
    let outcome = std::thread::scope(|scope| {
        let call = scope.spawn(|| {
            session.call(
                "degenview_remove_chart",
                object(json!({"workspace_id": "1", "chart_id": "2"})),
                &NOT_CANCELLED,
            )
        });
        let question = first_question(&harness);
        harness.confirmations().deny(Instant::now(), question);
        call.join().unwrap().unwrap()
    });
    assert!(
        error_text(&outcome).contains("CONFIRMATION_DENIED"),
        "{outcome:?}"
    );
    assert!(harness.draw_calls().is_empty());
}

#[test]
fn stopping_a_call_takes_its_question_back() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Act);
    let cancel = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        let call = scope.spawn(|| {
            session.call(
                "degenview_remove_chart",
                object(json!({"workspace_id": "1", "chart_id": "2"})),
                &cancel,
            )
        });
        first_question(&harness);
        cancel.store(true, Ordering::Release);
        call.join().unwrap()
    });
    assert_eq!(result, Err(SessionError::Cancelled));
    assert!(harness.confirmations().pending(Instant::now()).is_empty());
    assert!(harness.draw_calls().is_empty());
}

#[test]
fn stopping_the_users_mcp_server_does_not_end_the_assistants_calls() {
    let mut harness = harness();
    let session = harness.in_app(InAppMode::Act);
    harness.stop_server();
    harness.shared.bump_generation();
    let outcome = session
        .call("degenview_list_workspaces", None, &NOT_CANCELLED)
        .unwrap();
    assert!(!outcome.is_error, "{outcome:?}");
}

#[test]
fn a_question_survives_the_server_being_restarted() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Act);
    let outcome = std::thread::scope(|scope| {
        let call = scope.spawn(|| {
            session.call(
                "degenview_remove_chart",
                object(json!({"workspace_id": "1", "chart_id": "2"})),
                &NOT_CANCELLED,
            )
        });
        let question = first_question(&harness);
        // The user turns their MCP server off and on while the question is open.
        harness.shared.bump_generation();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            harness.confirmations().pending(Instant::now()).len(),
            1,
            "the question is still there"
        );
        harness.confirmations().approve(Instant::now(), question);
        call.join().unwrap().unwrap()
    });
    assert!(!outcome.is_error, "{outcome:?}");
}

#[test]
fn a_cancelled_call_ends_at_once() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Act);
    // The stub app takes nothing, so the call would wait for ever.
    harness.pause_app(true);
    let cancel = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        let call = scope.spawn(|| session.call("degenview_list_workspaces", None, &cancel));
        std::thread::sleep(Duration::from_millis(150));
        cancel.store(true, Ordering::Release);
        call.join().unwrap()
    });
    assert_eq!(result, Err(SessionError::Cancelled));
    harness.pause_app(false);
}

#[test]
fn every_call_is_in_the_activity_log_under_the_assistants_own_name() {
    let harness = harness();
    let session = harness.in_app(InAppMode::Act);
    session
        .call("degenview_list_workspaces", None, &NOT_CANCELLED)
        .unwrap();
    let rows = harness.shared.audit().take(crate::clock::now_ms(), true);
    assert!(
        rows.iter()
            .any(|row| row.tool == "degenview_list_workspaces"
                && row
                    .client_id
                    .starts_with(crate::model::mcp::IN_APP_ID_PREFIX)),
        "{rows:?}"
    );
}
