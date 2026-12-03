//! What a stored statement still reads as, and how a statement's own names are compared.

use super::{ParsedPositions, SkipReason};

/// A statement stored before the option rows were drawn calls a row that has no line `NotAStock`:
/// it still reads, so an upgrade leaves the IBKR tab as it was until the next refresh.
#[test]
fn a_statement_stored_before_sold_options_were_drawn_still_reads() {
    let stored = r#"{
        "positions": [],
        "skipped": [
            {"symbol": "ES", "category": {"Other": "FUT"}, "reason": "NotAStock"}
        ],
        "unreadable": 0,
        "sections": ["Open Positions"],
        "trades": [],
        "trades_skipped": 0
    }"#;
    let parsed: ParsedPositions = serde_json::from_str(stored).expect("a stored statement");
    assert_eq!(parsed.skipped[0].reason, SkipReason::NotAChartable);
    assert!(parsed.options.is_empty(), "{parsed:#?}");
}

/// The section names are compared the way the statement's own columns are, so the two spellings a
/// statement carries name the same section.
#[test]
fn a_section_is_named_however_the_statement_spells_it() {
    for named in ["Open Positions", "openPositions", "OPEN_POSITIONS"] {
        let parsed = ParsedPositions {
            sections: vec![named.to_owned()],
            ..ParsedPositions::default()
        };
        assert!(parsed.has_positions_section(), "{named:?}");
        assert_eq!(parsed.section_names().collect::<Vec<_>>(), [named]);
    }
    let trades = ParsedPositions {
        sections: vec!["Trades".to_owned()],
        ..ParsedPositions::default()
    };
    assert!(!trades.has_positions_section());
}
