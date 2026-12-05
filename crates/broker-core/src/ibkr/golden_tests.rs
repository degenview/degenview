//! Golden tests for the reader as it stands before the statement becomes a generic report.
//!
//! They are deliberately about the *whole* answer rather than one field: a query that carries every
//! section this app reads, plus sections and columns it does not, must keep producing exactly the
//! positions, fills, options, value and section names it produces today. The generic report will be
//! added beside this behaviour, so these tests are the guard that the switch changes no user's
//! statement.

use super::flex;
use crate::statement::{AssetCategory, SkipReason, TradeSide};
use degenview_market_core::calendar::parse_iso8601;

/// A statement shaped like a real Activity Flex Query: the three sections the page reads, two
/// sections it does not (`Cash Transactions`, `Dividends`), and columns within the known sections
/// that the reader ignores. The values are invented; the shape is IBKR's.
const GOLDEN: &str = "\
BOF,BOF
Open Positions,Header,Account ID,Asset Category,Symbol,Description,Conid,Listing Exchange,Currency,Report Date,Position,Mark Price,Position Value,Cost Basis Price,Cost Basis Money,Level Of Detail
Open Positions,Data,U777,STK,AAPL,Apple Inc,265598,NASDAQ,USD,2026-12-04,100,190.5,19050,171.25,17125,SUMMARY
Open Positions,Data,U777,OPT,AAPL  270115C00200000,Apple call,720000001,NASDAQ,USD,2026-12-04,-2,6.2,-1240,5.1,-1020,SUMMARY
Open Positions,Data,U777,STK,MSFT,Microsoft,272093,NASDAQ,USD,2026-12-04,0,420,0,400,0,SUMMARY
Open Positions,Data,U777,CASH,EUR.USD,Euro,0,NASDAQ,USD,2026-12-04,1000,1.08,1080,1.07,1070,SUMMARY
Trades,Header,Account ID,Asset Category,Symbol,Description,Conid,Currency,Quantity,Trade Price,Buy/Sell,Level Of Detail,Date Time,Report Date
Trades,Data,U777,STK,AAPL,Apple Inc,265598,USD,100,171.25,BUY,EXECUTION,2026-06-01;100000,2026-06-01
Trades,Data,U777,STK,AAPL,Apple Inc,265598,USD,-40,195.5,SELL,EXECUTION,2026-11-20;150000,2026-11-20
Trades,Data,U777,OPT,AAPL  270115C00200000,Apple call,720000001,USD,-2,6.4,SELL,EXECUTION,2026-10-10;110000,2026-10-10
Trades,Data,U777,BOND,US912828XG87,Treasury,800000001,USD,10000,98.5156,BUY,EXECUTION,2026-09-15;101500,2026-09-15
Trades,Data,U777,CASH,EUR.USD,Euro,0,USD,1000,1.08,SELL,EXECUTION,2026-09-16;042900,2026-09-16
Equity Summary in Base,Header,ClientAccountID,CurrencyPrimary,ReportDate,Cash,Stock,Options,Bonds,Total
Equity Summary in Base,Data,U777,EUR,2026-12-01,1000,50000,-1240,0,49760
Equity Summary in Base,Data,U777,EUR,2026-12-04,1100,50000,-1240,0,49860
Cash Transactions,Header,ClientAccountID,CurrencyPrimary,ReportDate,Type,Amount,Symbol
Cash Transactions,Data,U777,EUR,2026-12-02,Dividends,12.34,AAPL
Cash Transactions,Data,U777,EUR,2026-12-03,Fees,-1.5,
Dividends,Header,ClientAccountID,CurrencyPrimary,ReportDate,Symbol,GrossAmount,NetAmount
Dividends,Data,U777,USD,2026-12-02,AAPL,15,12.34
EOF,EOF
";

/// Every section the query carried is named, including the two the reader has no table for. This is
/// what lets a later capability panel say what a query holds without guessing.
#[test]
fn the_sections_the_statement_carried_are_all_named() {
    let parsed = flex::parse(GOLDEN);
    assert_eq!(
        parsed.sections,
        vec![
            "Open Positions".to_owned(),
            "Trades".to_owned(),
            "Equity Summary in Base".to_owned(),
            "Cash Transactions".to_owned(),
            "Dividends".to_owned(),
        ],
        "{parsed:#?}"
    );
    assert_eq!(parsed.account(), Some("U777"));
    assert_eq!(parsed.unreadable, 0, "{parsed:#?}");
}

/// The sections the reader does not know are skipped, not read as holdings: only AAPL is a
/// position, and the five rows of `Cash Transactions` and `Dividends` are not counted as failures.
#[test]
fn the_sections_the_reader_does_not_know_are_skipped_not_read() {
    let parsed = flex::parse(GOLDEN);
    assert_eq!(parsed.positions.len(), 1, "{parsed:#?}");
    assert_eq!(parsed.positions[0].symbol, "AAPL");
    // MSFT is a closed lot and the currency row is not a holding: both keep their reason.
    assert_eq!(parsed.skipped.len(), 2, "{parsed:#?}");
    assert_eq!(parsed.skipped[0].symbol, "MSFT");
    assert_eq!(parsed.skipped[0].reason, SkipReason::NoQuantity);
    assert_eq!(parsed.skipped[1].symbol, "EUR.USD");
    assert_eq!(parsed.skipped[1].reason, SkipReason::NotAChartable);
}

/// The typed projection this app draws today: the shares' fills, the contracts' fills, the bonds'
/// fills, the option the account is short, and what the account was worth on the latest day.
#[test]
fn the_typed_answer_of_a_realistic_statement_is_unchanged() {
    let parsed = flex::parse(GOLDEN);

    // The shares the account bought and sold, oldest first.
    assert_eq!(parsed.trades.len(), 2, "{parsed:#?}");
    assert_eq!(parsed.trades[0].side, TradeSide::Buy);
    assert_eq!(parsed.trades[0].quantity, 100.0);
    assert_eq!(parsed.trades[0].price, 171.25);
    assert_eq!(
        parsed.trades[0].at_ms,
        parse_iso8601("2026-06-01T14:00:00Z").unwrap()
    );
    assert_eq!(parsed.trades[1].side, TradeSide::Sell);
    assert_eq!(parsed.trades[1].quantity, 40.0);
    assert_eq!(parsed.trades[1].price, 195.5);
    assert_eq!(
        parsed.trades[1].at_ms,
        parse_iso8601("2026-11-20T20:00:00Z").unwrap()
    );

    // The bond's fill is listed apart from the shares', and the currency fill is counted.
    assert_eq!(parsed.bond_fills.len(), 1, "{parsed:#?}");
    assert_eq!(parsed.bond_fills[0].symbol, "US912828XG87");
    assert_eq!(parsed.bond_fills[0].price, 98.5156);
    assert_eq!(parsed.trades_skipped, 1, "{parsed:#?}");

    // The contract the account is short: its band, its premium, and the sale that opened it.
    assert_eq!(parsed.options.len(), 1, "{parsed:#?}");
    let option = &parsed.options[0];
    assert_eq!(option.underlying, "AAPL");
    assert_eq!(option.strike, 200.0);
    assert_eq!(option.contracts, 2.0);
    assert_eq!(option.premium, 5.1);
    assert_eq!(
        option.sold_at_ms,
        Some(parse_iso8601("2026-10-10T15:00:00Z").unwrap())
    );
    assert_eq!(parsed.option_fills.len(), 1, "{parsed:#?}");
    assert_eq!(parsed.option_fills[0].price, 6.4);
    assert_eq!(
        parsed.option_fills[0].category,
        AssetCategory::Other("OPT".to_owned())
    );

    // The latest day of the summary, in the account's own currency.
    let nav = parsed.nav.as_ref().expect("the summary is read");
    assert_eq!(nav.account, "U777");
    assert_eq!(nav.currency, "EUR");
    assert_eq!(nav.total, 49_860.0);
    assert_eq!(nav.cash, Some(1_100.0));
    assert_eq!(nav.stocks, Some(50_000.0));
    assert_eq!(nav.options, Some(-1_240.0));
    assert_eq!(nav.bonds, Some(0.0));
    assert_eq!(nav.report_date, parse_iso8601("2026-12-04T00:00:00Z"));

    assert!(parsed.has_positions_section(), "{parsed:#?}");
    assert!(parsed.has_trades_section(), "{parsed:#?}");
    assert!(parsed.has_nav_section(), "{parsed:#?}");
}

/// The one-table shape names no section: its columns are what name it. An extra column the reader
/// does not know is ignored without making the table unreadable.
#[test]
fn the_flat_one_section_shape_is_unchanged() {
    let csv = "\"ClientAccountID\",\"AssetClass\",\"Symbol\",\"Quantity\",\"TradePrice\",\"Buy/Sell\",\"DateTime\",\"Mystery\"
\"U777\",\"STK\",\"AAPL\",\"10\",\"100\",\"BUY\",\"20260105;100000\",\"ignored\"
\"U777\",\"STK\",\"AAPL\",\"-4\",\"120\",\"SELL\",\"20260106;100000\",\"ignored\"";
    let parsed = flex::parse(csv);
    assert_eq!(parsed.sections, vec!["Trades".to_owned()]);
    assert_eq!(parsed.trades.len(), 2, "{parsed:#?}");
    assert_eq!(parsed.trades[0].quantity, 10.0);
    assert_eq!(parsed.trades[1].side, TradeSide::Sell);
    assert_eq!(parsed.unreadable, 0);
}

/// A query set up for a section this app does not read is not a broken statement: it arrives, it is
/// named, and every typed table is empty rather than every row counted as cut.
/// The report carries the sections and columns the typed answer drops: this is what the page's
/// data panel and, later, a view read instead of a new type per section.
#[test]
fn the_report_carries_every_section_and_column_the_typed_answer_drops() {
    let report = flex::parse_report(GOLDEN);
    let names: Vec<&str> = report
        .sections
        .iter()
        .map(|section| section.name.as_str())
        .collect();
    assert_eq!(
        names,
        vec![
            "Open Positions",
            "Trades",
            "Equity Summary in Base",
            "Cash Transactions",
            "Dividends",
        ]
    );

    let positions = report
        .section("Open Positions")
        .expect("the positions section");
    assert_eq!(positions.rows.len(), 4, "{positions:#?}");
    assert_eq!(positions.text(0, "Symbol"), "AAPL");
    assert_eq!(positions.text(1, "Symbol"), "AAPL  270115C00200000");
    assert_eq!(positions.text(2, "Position"), "0");

    // A section this app has no table for keeps its own columns, every row and an empty cell.
    let cash = report
        .section("Cash Transactions")
        .expect("the cash section");
    assert_eq!(
        cash.columns,
        vec![
            "ClientAccountID",
            "CurrencyPrimary",
            "ReportDate",
            "Type",
            "Amount",
            "Symbol",
        ]
    );
    assert_eq!(cash.rows.len(), 2, "{cash:#?}");
    assert_eq!(cash.text(0, "Type"), "Dividends");
    assert_eq!(cash.text(0, "Amount"), "12.34");
    assert_eq!(cash.text(1, "Type"), "Fees");
    assert_eq!(cash.text(1, "Symbol"), "");

    let dividends = report.section("Dividends").expect("the dividends section");
    assert_eq!(dividends.rows.len(), 1, "{dividends:#?}");
    assert_eq!(dividends.text(0, "GrossAmount"), "15");
}

/// The one-table shape becomes one section named by its columns, and a column the reader does not
/// know is carried like every other.
#[test]
fn the_report_reads_a_one_table_statement_by_its_columns() {
    let csv = "\"ClientAccountID\",\"AssetClass\",\"Symbol\",\"Quantity\",\"TradePrice\",\"Buy/Sell\",\"DateTime\",\"Mystery\"
\"U777\",\"STK\",\"AAPL\",\"10\",\"100\",\"BUY\",\"20260105;100000\",\"ignored\"";
    let report = flex::parse_report(csv);
    assert_eq!(report.sections.len(), 1, "{report:#?}");
    let section = &report.sections[0];
    assert_eq!(section.name, "Trades");
    assert_eq!(section.columns.len(), 8);
    assert_eq!(section.columns[7], "Mystery");
    assert_eq!(section.rows.len(), 1);
    assert_eq!(section.text(0, "Symbol"), "AAPL");
    assert_eq!(section.text(0, "Mystery"), "ignored");
}

/// A row that stops short of its header keeps the cells it carried and pads the rest, so a cut
/// statement is still visible in the report rather than shifting its remaining cells left.
#[test]
fn a_short_report_row_is_padded_with_empty_cells() {
    let csv = "Open Positions,Header,Symbol,Position,Cost Basis Price
Open Positions,Data,AAPL,1";
    let report = flex::parse_report(csv);
    let section = &report.sections[0];
    assert_eq!(section.columns.len(), 3);
    assert_eq!(section.rows[0].len(), 3);
    assert_eq!(section.text(0, "Symbol"), "AAPL");
    assert_eq!(section.text(0, "Position"), "1");
    assert!(section.rows[0][2].is_empty());
}

/// A one-table delivery can concatenate several tables. The Transaction Fees table repeats a
/// trade's symbol, quantity and price, but carries a tax description or amount and no side; it must
/// be kept as its own section, not merged into Trades or counted as fills that cannot be placed.
#[test]
fn a_flat_statement_keeps_the_transaction_fees_table_apart_from_trades() {
    let csv = "\
\"Symbol\",\"AssetClass\",\"Quantity\",\"TradePrice\",\"Buy/Sell\",\"DateTime\",\"TradeID\",\"LevelOfDetail\"
\"AAPL\",\"STK\",\"10\",\"100\",\"BUY\",\"20260203;132255\",\"1\",\"EXECUTION\"
\"Symbol\",\"AssetClass\",\"Quantity\",\"TradePrice\",\"TaxDescription\",\"TaxAmount\",\"Date\",\"ReportDate\",\"TradeID\",\"LevelOfDetail\"
\"AAPL\",\"STK\",\"10\",\"100\",\"Sales Tax\",\"1.25\",\"20260203\",\"20260203\",\"2\",\"EXECUTION\"";

    let parsed = flex::parse(csv);
    assert_eq!(parsed.trades.len(), 1, "{parsed:#?}");
    assert_eq!(parsed.trades[0].price, 100.0);
    assert_eq!(parsed.trades_skipped, 0, "{parsed:#?}");
    assert!(
        parsed
            .sections
            .iter()
            .any(|name| name == "Transaction Fees"),
        "{parsed:#?}"
    );

    let report = flex::parse_report(csv);
    let names: Vec<&str> = report
        .sections
        .iter()
        .map(|section| section.name.as_str())
        .collect();
    assert_eq!(names, vec!["Trades", "Transaction Fees"], "{report:#?}");
    let trades = report.section("Trades").expect("the trades table");
    assert_eq!(trades.rows.len(), 1);
    assert!(trades.columns.iter().any(|column| column == "Buy/Sell"));
    assert!(!trades.columns.iter().any(|column| column == "TaxAmount"));

    let fees = report.section("Transaction Fees").expect("the fees table");
    assert_eq!(fees.rows.len(), 1);
    assert!(fees.columns.iter().any(|column| column == "TaxDescription"));
    assert!(fees.columns.iter().any(|column| column == "TaxAmount"));
    assert_eq!(fees.text(0, "TaxAmount"), "1.25");
}

#[test]
fn a_statement_of_only_an_unread_section_reads_as_empty_not_broken() {
    let csv = "\
Cash Transactions,Header,ClientAccountID,CurrencyPrimary,ReportDate,Type,Amount,Symbol
Cash Transactions,Data,U777,EUR,2026-12-02,Dividends,12.34,AAPL";
    let parsed = flex::parse(csv);
    assert_eq!(parsed.sections, vec!["Cash Transactions".to_owned()]);
    assert!(parsed.positions.is_empty(), "{parsed:#?}");
    assert!(parsed.trades.is_empty(), "{parsed:#?}");
    assert!(parsed.options.is_empty(), "{parsed:#?}");
    assert_eq!(parsed.nav, None, "{parsed:#?}");
    assert_eq!(parsed.unreadable, 0, "{parsed:#?}");
    assert!(parsed.skipped.is_empty(), "{parsed:#?}");
    assert!(!parsed.has_positions_section());
    assert!(!parsed.has_trades_section());
    assert!(!parsed.has_nav_section());
}
