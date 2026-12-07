//! What a stored statement still reads as, and how a statement's own names are compared.

use super::{ParsedPositions, SkipReason, is_read_section};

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

/// An option stored before closed ones were drawn has no close and no price it was bought back at,
/// and reads as one the account still holds: an upgrade leaves the charted bands as they were until
/// the next refresh, and claims no profit for a trade it knows only one side of.
#[test]
fn a_sold_option_stored_without_a_close_is_open() {
    let stored = r#"{
        "positions": [],
        "skipped": [],
        "unreadable": 0,
        "sections": ["Open Positions"],
        "options": [
            {
                "underlying": "TSLA",
                "symbol": "TSLA  270219C00450000",
                "conid": 903740192,
                "right": "Call",
                "strike": 450.0,
                "expiry_ms": 1803683400000,
                "contracts": 1.0,
                "premium": 15.99,
                "currency": "USD",
                "sold_at_ms": 1768240200000
            }
        ],
        "trades": [],
        "trades_skipped": 0
    }"#;
    let parsed: ParsedPositions = serde_json::from_str(stored).expect("a stored statement");
    assert_eq!(parsed.options.len(), 1, "{parsed:#?}");
    assert!(!parsed.options[0].is_closed());
    assert_eq!(parsed.options[0].ends_at(), parsed.options[0].expiry_ms);
    assert_eq!(parsed.options[0].bought_back, None);
    assert_eq!(
        parsed.options[0].profit(),
        None,
        "nothing made by a trade still running"
    );
}

/// A statement stored before the contracts' fills were listed beside the shares' has none of them,
/// and still reads: an upgrade leaves the IBKR tab as it was until the next refresh, with no empty
/// table under the fills of the shares.
#[test]
fn a_statement_stored_before_the_contracts_fills_were_listed_still_reads() {
    let stored = r#"{
        "positions": [],
        "skipped": [],
        "unreadable": 0,
        "sections": ["Open Positions", "Trades"],
        "trades": [],
        "trades_skipped": 0
    }"#;
    let parsed: ParsedPositions = serde_json::from_str(stored).expect("a stored statement");
    assert!(parsed.option_fills.is_empty(), "{parsed:#?}");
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
    // The fills' own section is named the same way, and is not the positions'.
    assert!(trades.has_trades_section(), "Trades");
    for named in ["Trades", "trades", "TRADES"] {
        let parsed = ParsedPositions {
            sections: vec![named.to_owned()],
            ..ParsedPositions::default()
        };
        assert!(parsed.has_trades_section(), "{named:?}");
        assert!(!parsed.has_positions_section(), "{named:?}");
    }
    assert!(
        !ParsedPositions {
            sections: vec!["Open Positions".to_owned()],
            ..ParsedPositions::default()
        }
        .has_trades_section(),
        "a statement of positions alone never traded"
    );
}

/// A statement stored before the account's value was read carries no `nav`, and still reads: the IBKR
/// page shows the rows it always did, and no figure, until the next refresh.
#[test]
fn a_statement_stored_before_the_accounts_value_was_read_still_reads() {
    let stored = r#"{
        "positions": [],
        "skipped": [],
        "unreadable": 0,
        "sections": ["Open Positions", "Trades"],
        "trades": [],
        "trades_skipped": 0
    }"#;
    let parsed: ParsedPositions = serde_json::from_str(stored).expect("a stored statement");
    assert_eq!(parsed.nav, None);
    assert!(!parsed.has_nav_section(), "{parsed:#?}");
}

/// A statement stored before the bonds were read carries no `bonds` in its summary and no bond
/// fills, and still reads: the page states the value and the parts it knows until the next refresh,
/// and draws no empty table under the fills of the shares.
#[test]
fn a_statement_stored_before_the_bonds_were_read_still_reads() {
    let stored = r#"{
        "positions": [],
        "skipped": [],
        "unreadable": 0,
        "sections": ["Open Positions", "Trades", "Equity Summary in Base"],
        "trades": [],
        "trades_skipped": 0,
        "nav": {
            "account": "U1234567",
            "currency": "EUR",
            "total": 86127.71,
            "cash": 24915.03,
            "stocks": 48205.19,
            "options": -5095.92,
            "report_date": 1796169600000
        }
    }"#;
    let parsed: ParsedPositions = serde_json::from_str(stored).expect("a stored statement");
    let nav = parsed.nav.clone().expect("the summary still reads");
    assert_eq!(nav.total, 86_127.71);
    assert_eq!(nav.bonds, None);
    assert!(parsed.bond_fills.is_empty(), "{parsed:#?}");
}

/// The summary's section is named the way every section is compared, and is neither of the two the
/// page's tables are read from.
/// The sections the page's typed tables read, told apart from the ones a report carries as they
/// are: the data panel names the second kind instead of pretending they are charted.
#[test]
fn the_sections_the_app_reads_are_told_apart_from_the_rest() {
    for named in [
        "Open Positions",
        "trades",
        "Equity Summary in Base",
        "NAV in Base",
        "netAssetValueInBase",
    ] {
        assert!(is_read_section(named), "{named:?}");
    }
    for named in [
        "Cash Transactions",
        "Dividends",
        "",
        "Open Positions Detail",
    ] {
        assert!(!is_read_section(named), "{named:?}");
    }
}

#[test]
fn the_summary_section_is_named_without_case_or_spaces() {
    for named in [
        "Equity Summary in Base",
        "equitySummaryInBase",
        "EQUITY_SUMMARY_IN_BASE",
    ] {
        let parsed = ParsedPositions {
            sections: vec![named.to_owned()],
            ..ParsedPositions::default()
        };
        assert!(parsed.has_nav_section(), "{named:?}");
        assert!(!parsed.has_positions_section(), "{named:?}");
        assert!(!parsed.has_trades_section(), "{named:?}");
    }
}
