//! `degenview_create_pine_script` over a real loopback socket: a new file in the library, never an
//! overwrite.

use super::{Harness, call, error_code, sha};
use crate::model::mcp::Permission;
use serde_json::json;

const WRITE: &[Permission] = &[
    Permission::PineScriptsCreate,
    Permission::PineScriptsWrite,
    Permission::PineScriptsRead,
    Permission::PineScriptsList,
];

const STRATEGY: &str = "//@version=6\nstrategy(\"Cross\", overlay=true)\nif ta.crossover(close, ta.sma(close, 9))\n    strategy.entry(\"L\", strategy.long)\n";

fn list(url: &str) -> Vec<serde_json::Value> {
    let listed = call(url, "tok", "degenview_list_pine_scripts", json!({}));
    assert_eq!(listed["isError"], json!(false), "{listed}");
    listed["structuredContent"]["scripts"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn a_script_starts_from_a_template_when_there_is_no_source() {
    let harness = Harness::start(&[("c1", "tok", WRITE)]);
    let url = harness.url();
    let made = call(
        &url,
        "tok",
        "degenview_create_pine_script",
        json!({"name": "My levels"}),
    );
    assert_eq!(made["isError"], json!(false), "{made}");
    let result = &made["structuredContent"];
    assert_eq!(result["action"], "create");
    assert_eq!(result["status"], "created");
    assert_eq!(result["previous_revision"], "");
    assert_eq!(result["has_draft"], json!(false));
    // The template compiles, and the revision is the one the next edit must quote.
    assert_eq!(result["compile"]["success"], json!(true), "{made}");
    let id = result["script_id"].as_str().unwrap();
    let read = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id}),
    );
    let source = read["structuredContent"]["source"].as_str().unwrap();
    assert!(source.contains("indicator(\"My levels\""), "{source}");
    assert_eq!(result["revision"], sha(source));
    let scripts = list(&url);
    assert_eq!(scripts.len(), 1);
    assert_eq!(scripts[0]["script_type"], "indicator");
}

#[test]
fn the_kind_picks_the_template_and_a_declaration_wins_over_it() {
    let harness = Harness::start(&[("c1", "tok", WRITE)]);
    let url = harness.url();
    let lib = call(
        &url,
        "tok",
        "degenview_create_pine_script",
        json!({"name": "Helpers", "kind": "library"}),
    );
    assert_eq!(lib["isError"], json!(false), "{lib}");
    // A source that declares a strategy is one, whatever `kind` says.
    let strategy = call(
        &url,
        "tok",
        "degenview_create_pine_script",
        json!({"name": "Cross", "kind": "indicator", "source": STRATEGY}),
    );
    assert_eq!(strategy["isError"], json!(false), "{strategy}");
    assert_eq!(strategy["structuredContent"]["revision"], sha(STRATEGY));
    let mut kinds: Vec<(String, String)> = list(&url)
        .iter()
        .map(|s| {
            (
                s["name"].as_str().unwrap().to_owned(),
                s["script_type"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    kinds.sort();
    assert_eq!(
        kinds,
        [
            ("Cross".to_owned(), "strategy".to_owned()),
            ("Helpers".to_owned(), "library".to_owned())
        ]
    );
}

#[test]
fn a_name_in_use_is_a_conflict_and_the_script_is_left_alone() {
    let harness = Harness::start(&[("c1", "tok", WRITE)]);
    let url = harness.url();
    let first = call(
        &url,
        "tok",
        "degenview_create_pine_script",
        json!({"name": "Same", "source": STRATEGY}),
    );
    assert_eq!(first["isError"], json!(false), "{first}");
    let again = call(
        &url,
        "tok",
        "degenview_create_pine_script",
        json!({"name": "same", "source": "//@version=6\nindicator(\"x\")\nplot(close)\n"}),
    );
    assert_eq!(error_code(&again), "CONFLICT", "{again}");
    let id = first["structuredContent"]["script_id"].as_str().unwrap();
    let read = call(
        &url,
        "tok",
        "degenview_get_pine_script",
        json!({"script_id": id}),
    );
    assert_eq!(read["structuredContent"]["source"], STRATEGY);
    assert_eq!(list(&url).len(), 1);
}

#[test]
fn a_script_with_errors_is_saved_and_its_problems_are_reported() {
    let harness = Harness::start(&[("c1", "tok", WRITE)]);
    let url = harness.url();
    let broken = "//@version=6\nindicator(\"E\")\nplot(\n";
    let made = call(
        &url,
        "tok",
        "degenview_create_pine_script",
        json!({"name": "Broken", "source": broken}),
    );
    assert_eq!(made["isError"], json!(false), "{made}");
    assert_eq!(
        made["structuredContent"]["compile"]["success"],
        json!(false)
    );
    // And the next edit quotes the revision it returned.
    let id = made["structuredContent"]["script_id"].as_str().unwrap();
    let fixed = call(
        &url,
        "tok",
        "degenview_update_pine_script",
        json!({
            "script_id": id,
            "source": "//@version=6\nindicator(\"E\")\nplot(close)\n",
            "expected_revision": made["structuredContent"]["revision"],
        }),
    );
    assert_eq!(fixed["isError"], json!(false), "{fixed}");
}

#[test]
fn an_empty_name_and_control_characters_are_refused() {
    let harness = Harness::start(&[("c1", "tok", WRITE)]);
    let url = harness.url();
    for arguments in [
        json!({"name": "   "}),
        json!({"name": "ok", "source": "plot(\u{0007})"}),
    ] {
        let refused = call(&url, "tok", "degenview_create_pine_script", arguments);
        assert_eq!(error_code(&refused), "INVALID_ARGUMENT", "{refused}");
    }
    // A kind that is not one is refused before the tool runs.
    let unknown = call(
        &url,
        "tok",
        "degenview_create_pine_script",
        json!({"name": "ok", "kind": "widget"}),
    );
    assert_eq!(unknown["isError"], json!(true), "{unknown}");
    assert!(list(&url).is_empty());
}

#[test]
fn a_grant_to_edit_drafts_does_not_make_new_scripts() {
    let harness = Harness::start(&[(
        "c1",
        "tok",
        &[
            Permission::PineScriptsWrite,
            Permission::PineScriptsRead,
            Permission::PineScriptsList,
        ],
    )]);
    let url = harness.url();
    let denied = call(
        &url,
        "tok",
        "degenview_create_pine_script",
        json!({"name": "Nope"}),
    );
    assert_eq!(error_code(&denied), "PERMISSION_DENIED", "{denied}");
    assert!(list(&url).is_empty());
}
