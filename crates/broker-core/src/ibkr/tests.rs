//! Tests for reading a Flex statement's Open Positions section.

use super::flex;
use crate::option::{OptionRight, parse_occ, sold_by_market};
use crate::statement::{AssetCategory, SkipReason, TradeSide};
use degenview_market_core::calendar::{days_from_civil, parse_iso8601};
use degenview_market_core::market::session;

/// A statement as IBKR's CSV delivery writes it: a `BOF`/`EOF` pair around sections of `Header`
/// and `Data` rows, each row led by its section name.
const STATEMENT: &str = "\
BOF,BOF
Open Positions,Header,Account ID,Asset Category,Symbol,Description,Conid,Listing Exchange,Currency,Report Date,Position,Mark Price,Position Value,Cost Basis Price,Cost Basis Money
Open Positions,Data,U1234567,STK,TSLA,Tesla Motors,76792991,NASDAQ,USD,2026-11-30,100,250.5,25050,210.25,21025
Open Positions,Data,U1234567,OPT,AAPL  260116C00200000,Apple call,720000001,NASDAQ,USD,2026-11-30,2,5.5,1100,4,800
Open Positions,Data,U1234567,STK,NVDA,NVIDIA,4815747,NASDAQ,USD,2026-11-30,0,180,0,175,0
EOF,EOF
";

#[test]
fn a_stock_position_is_read_with_what_the_line_needs() {
    let parsed = flex::parse(STATEMENT);
    assert_eq!(parsed.positions.len(), 1, "{parsed:#?}");
    let position = &parsed.positions[0];
    assert_eq!(position.account, "U1234567");
    assert_eq!(position.symbol, "TSLA");
    assert_eq!(position.description, "Tesla Motors");
    assert_eq!(position.conid, Some(76_792_991));
    assert_eq!(position.category, AssetCategory::Stock);
    assert_eq!(position.listing_exchange, "NASDAQ");
    assert_eq!(position.currency, "USD");
    assert_eq!(position.quantity, 100.0);
    assert_eq!(position.cost_basis_price, 210.25);
    assert_eq!(position.cost_basis_money, Some(21_025.0));
    assert_eq!(position.report_date, parse_iso8601("2026-11-30T00:00:00Z"));
}

#[test]
fn rows_that_cannot_be_charted_are_kept_with_their_reason() {
    let parsed = flex::parse(STATEMENT);
    assert_eq!(parsed.skipped.len(), 2, "{parsed:#?}");
    assert_eq!(parsed.skipped[0].reason, SkipReason::NotAChartable);
    assert_eq!(parsed.skipped[0].symbol, "AAPL  260116C00200000");
    assert_eq!(
        parsed.skipped[0].category,
        AssetCategory::Other("OPT".to_owned())
    );
    assert_eq!(parsed.skipped[1].reason, SkipReason::NoQuantity);
    assert_eq!(parsed.skipped[1].symbol, "NVDA");
    assert_eq!(parsed.unreadable, 0);
}

#[test]
fn a_gain_is_the_mark_against_the_cost_basis() {
    let parsed = flex::parse(STATEMENT);
    let position = &parsed.positions[0];
    let gain = position.unrealized().expect("the statement marks it");
    assert!((gain - (250.5 - 210.25) * 100.0).abs() < 1e-9);
}

#[test]
fn a_short_gains_when_the_mark_falls() {
    let csv = "Open Positions,Header,Symbol,Asset Category,Position,Cost Basis Price,Mark Price,Report Date
Open Positions,Data,TSLA,STK,-100,300,250,2026-11-30";
    let parsed = flex::parse(csv);
    let position = &parsed.positions[0];
    assert_eq!(position.quantity, -100.0);
    assert_eq!(position.unrealized(), Some(5_000.0));
}

#[test]
fn a_row_without_a_mark_has_no_gain_to_show() {
    let csv = "Open Positions,Header,Symbol,Asset Category,Position,Cost Basis Price
Open Positions,Data,AAPL,STK,10,190";
    let position = &flex::parse(csv).positions[0];
    assert_eq!(position.mark_price, None);
    assert_eq!(position.unrealized(), None);
}

/// The same columns under IBKR's XML-style names, which some queries deliver.
#[test]
fn an_xml_shaped_header_reads_the_same() {
    let csv = "\
Open Positions,Header,accountId,assetCategory,symbol,description,conid,listingExchange,currency,reportDate,position,markPrice,positionValue,costBasisPrice,costBasisMoney
Open Positions,Data,U1,STK,MSFT,Microsoft,272093,NASDAQ,USD,20261130,10,420,4200,390,3900";
    let parsed = flex::parse(csv);
    assert_eq!(parsed.positions.len(), 1, "{parsed:#?}");
    let position = &parsed.positions[0];
    assert_eq!(position.symbol, "MSFT");
    assert_eq!(position.conid, Some(272_093));
    assert_eq!(position.quantity, 10.0);
    assert_eq!(position.cost_basis_price, 390.0);
    assert_eq!(position.mark_price, Some(420.0));
    assert_eq!(position.report_date, parse_iso8601("2026-11-30T00:00:00Z"));
}

#[test]
fn both_date_shapes_read_as_midnight_utc() {
    let header =
        "Open Positions,Header,Symbol,Asset Category,Position,Cost Basis Price,Report Date\n";
    let dashed = flex::parse(&format!(
        "{header}Open Positions,Data,AAPL,STK,1,190,2026-11-30\n"
    ));
    let digits = flex::parse(&format!(
        "{header}Open Positions,Data,AAPL,STK,1,190,20261130\n"
    ));
    let expected = parse_iso8601("2026-11-30T00:00:00Z");
    assert_eq!(dashed.positions[0].report_date, expected);
    assert_eq!(digits.positions[0].report_date, expected);
}

#[test]
fn a_report_date_it_cannot_read_is_no_date() {
    let csv = "Open Positions,Header,Symbol,Asset Category,Position,Cost Basis Price,Report Date
Open Positions,Data,AAPL,STK,1,190,30/11/2026";
    let parsed = flex::parse(csv);
    assert_eq!(parsed.positions[0].report_date, None);
}

/// Sections arrive one after another, and a query can ask for several: only the positions section
/// makes positions, whichever way round they come.
#[test]
fn another_sections_rows_are_not_positions() {
    let csv = "\
Trades,Header,Symbol,Asset Category,Position
Trades,Data,TSLA,STK,5
Open Positions,Header,Symbol,Asset Category,Position,Cost Basis Price
Open Positions,Data,AAPL,STK,1,190
Trades,Data,TSLA,STK,9";
    let parsed = flex::parse(csv);
    assert_eq!(parsed.positions.len(), 1, "{parsed:#?}");
    assert_eq!(parsed.positions[0].symbol, "AAPL");
    assert!(parsed.skipped.is_empty());
    assert_eq!(parsed.unreadable, 0);
    // A section is named once, where it first appeared.
    assert_eq!(
        parsed.sections,
        vec!["Trades".to_owned(), "Open Positions".to_owned()]
    );
}

#[test]
fn a_row_that_stops_short_of_its_header_is_counted_not_guessed() {
    let csv = "Open Positions,Header,Symbol,Asset Category,Position,Cost Basis Price,Report Date
Open Positions,Data,AAPL,STK,1";
    let parsed = flex::parse(csv);
    assert!(parsed.positions.is_empty());
    assert!(parsed.skipped.is_empty());
    assert_eq!(parsed.unreadable, 1);
}

#[test]
fn a_data_row_before_any_header_is_unreadable() {
    let csv = "Open Positions,Data,AAPL,STK,1,190";
    let parsed = flex::parse(csv);
    assert!(parsed.positions.is_empty());
    assert_eq!(parsed.unreadable, 1);
}

#[test]
fn a_statement_without_a_cost_basis_leaves_the_row_out() {
    let csv = "Open Positions,Header,Symbol,Asset Category,Position,Cost Basis Price
Open Positions,Data,AAPL,STK,10,
Open Positions,Data,MSFT,STK,10,0";
    let parsed = flex::parse(csv);
    assert!(parsed.positions.is_empty());
    assert_eq!(parsed.skipped.len(), 2);
    assert!(
        parsed
            .skipped
            .iter()
            .all(|row| row.reason == SkipReason::NoCostBasis)
    );
}

#[test]
fn a_row_without_a_ticker_leaves_the_row_out() {
    let csv = "Open Positions,Header,Symbol,Asset Category,Position,Cost Basis Price
Open Positions,Data,,STK,10,190";
    let parsed = flex::parse(csv);
    assert!(parsed.positions.is_empty());
    assert_eq!(parsed.skipped.len(), 1);
    assert_eq!(parsed.skipped[0].reason, SkipReason::NoSymbol);
}

#[test]
fn blank_figures_are_no_figure_rather_than_zero() {
    let csv = "Open Positions,Header,Symbol,Asset Category,Position,Cost Basis Price,Cost Basis Money,Mark Price,Conid
Open Positions,Data,AAPL,STK,10,190,--,\"1,234\",";
    let parsed = flex::parse(csv);
    let position = &parsed.positions[0];
    assert_eq!(position.cost_basis_price, 190.0);
    assert_eq!(position.cost_basis_money, None);
    assert_eq!(position.mark_price, Some(1_234.0));
    assert_eq!(position.conid, None);
}

#[test]
fn the_account_sums_the_snapshot_up() {
    let parsed = flex::parse(STATEMENT);
    assert_eq!(parsed.account(), Some("U1234567"));
    let empty = flex::parse("BOF,BOF\nEOF,EOF");
    assert_eq!(empty.account(), None);
}

/// A query that asks for trades instead of positions must be named as such, not shown as an
/// account that holds nothing.
#[test]
fn the_sections_the_statement_carried_are_named() {
    let parsed = flex::parse(STATEMENT);
    assert_eq!(parsed.sections, vec!["Open Positions".to_owned()]);
    let trades_only = flex::parse("Trades,Header,Symbol,Position\nTrades,Data,TSLA,5");
    assert!(trades_only.positions.is_empty());
    assert_eq!(trades_only.sections, vec!["Trades".to_owned()]);
}

/// A statement as the Flex Web Service delivers a query that has one section: no `BOF`/`EOF`, no
/// section name and no `Header`/`Data` marker — the column names are the first row — and its columns
/// under the other of their two spellings, `Quantity` for `Position` and `AssetClass` for
/// `Asset Category`.
const FLAT_STATEMENT: &str = "\
\"ClientAccountID\",\"AccountAlias\",\"CurrencyPrimary\",\"AssetClass\",\"SubCategory\",\"Symbol\",\"Description\",\"Conid\",\"ListingExchange\",\"ReportDate\",\"Quantity\",\"MarkPrice\",\"PositionValue\",\"OpenPrice\",\"CostBasisPrice\",\"CostBasisMoney\",\"Side\",\"LevelOfDetail\"
\"U17754834\",\"\",\"USD\",\"STK\",\"COMMON\",\"BULL\",\"WEBULL CORP\",\"776352706\",\"NASDAQ\",\"20261201\",\"100\",\"4.27\",\"427\",\"11.2606074\",\"11.2606074\",\"1126.06074\",\"Long\",\"SUMMARY\"
\"U17754834\",\"\",\"USD\",\"OPT\",\"C\",\"TSLA  270219C00450000\",\"TSLA 19FEB27 450 C\",\"903740192\",\"CBOE\",\"20261201\",\"-1\",\"25.8521\",\"-2585.21\",\"15.9920174\",\"15.9920174\",\"-1599.20174\",\"Short\",\"SUMMARY\"
";

#[test]
fn a_statement_of_one_section_carries_no_section_names_and_reads_all_the_same() {
    let parsed = flex::parse(FLAT_STATEMENT);
    assert_eq!(parsed.positions.len(), 1, "{parsed:#?}");
    let position = &parsed.positions[0];
    assert_eq!(position.account, "U17754834");
    assert_eq!(position.symbol, "BULL");
    assert_eq!(position.description, "WEBULL CORP");
    assert_eq!(position.conid, Some(776_352_706));
    assert_eq!(position.category, AssetCategory::Stock);
    assert_eq!(position.listing_exchange, "NASDAQ");
    assert_eq!(position.currency, "USD");
    assert_eq!(position.quantity, 100.0);
    assert_eq!(position.cost_basis_price, 11.2606074);
    assert_eq!(position.cost_basis_money, Some(1_126.060_74));
    assert_eq!(position.mark_price, Some(4.27));
    assert_eq!(position.report_date, parse_iso8601("2026-12-01T00:00:00Z"));
    // The option the account is short is not a row without a chart: its own chart is the shares'
    // and it is drawn there, so nothing is left over and nothing is listed beside the table.
    assert!(parsed.skipped.is_empty(), "{parsed:#?}");
    assert_eq!(parsed.unreadable, 0);
    // The section is named from its columns, so a statement holding shares never reads as one
    // without the section they come from.
    assert_eq!(parsed.sections, vec!["Open Positions".to_owned()]);
    assert!(parsed.has_positions_section());
}

/// The flat shape names no section, so a query set up for another one is still named as such from
/// the columns that section alone has.
#[test]
fn a_flat_statement_of_trades_is_named_as_trades() {
    let csv = "\"ClientAccountID\",\"Symbol\",\"Quantity\",\"TradePrice\",\"TradeID\"
\"U1\",\"AAPL\",\"10\",\"100\",\"1\"";
    let parsed = flex::parse(csv);
    assert!(parsed.positions.is_empty());
    assert_eq!(parsed.sections, vec!["Trades".to_owned()]);
    assert!(!parsed.has_positions_section());
    assert_eq!(parsed.unreadable, 0);
}

/// A flat statement asked for too little to chart a row still reads as a positions table: the rows
/// then say what they are missing instead of the statement looking like it carried no positions.
#[test]
fn a_flat_statement_without_a_cost_basis_says_so_row_by_row() {
    let csv = "\"Symbol\",\"AssetClass\",\"Quantity\",\"ReportDate\"
\"AAPL\",\"STK\",\"10\",\"20261130\"";
    let parsed = flex::parse(csv);
    assert!(parsed.positions.is_empty());
    assert_eq!(parsed.skipped.len(), 1);
    assert_eq!(parsed.skipped[0].reason, SkipReason::NoCostBasis);
    assert!(parsed.has_positions_section());
}

/// A statement asked for lot detail lists every lot and then the position's own summary: the
/// summary is the holding, so the lots it adds up are not listed beside it.
#[test]
fn a_lot_is_not_listed_beside_the_summary_that_adds_it_up() {
    let csv = "\"Symbol\",\"AssetClass\",\"Quantity\",\"CostBasisPrice\",\"LevelOfDetail\"
\"AAPL\",\"STK\",\"40\",\"200\",\"LOT\"
\"AAPL\",\"STK\",\"60\",\"200\",\"LOT\"
\"AAPL\",\"STK\",\"100\",\"200\",\"SUMMARY\"";
    let parsed = flex::parse(csv);
    assert_eq!(parsed.positions.len(), 1, "{parsed:#?}");
    assert_eq!(parsed.positions[0].quantity, 100.0);
}

/// Executions as a query at `Execution` level delivers them: no section name, no `Header`/`Data`
/// marker, and — the trap — a symbol, a quantity and a report date, which a positions table has
/// too. Its own price and side are what make it a trades table.
const EXECUTIONS: &str = "\
\"ClientAccountID\",\"CurrencyPrimary\",\"AssetClass\",\"Symbol\",\"Quantity\",\"TradePrice\",\"Buy/Sell\",\"Open/CloseIndicator\",\"DateTime\",\"ReportDate\",\"Conid\",\"CostBasis\"
\"U17754834\",\"USD\",\"STK\",\"HIMS\",\"100\",\"16\",\"BUY\",\"O\",\"20260203;132255\",\"20260203\",\"700000001\",\"16.42\"
\"U17754834\",\"USD\",\"STK\",\"HIMS\",\"-40\",\"18.5\",\"SELL\",\"C\",\"20260203;194500\",\"20260203\",\"700000001\",\"16.42\"
\"U17754834\",\"USD\",\"OPT\",\"AAPL  260116C00200000\",\"1\",\"4.2\",\"BUY\",\"O\",\"20260203;140000\",\"20260203\",\"720000001\",\"4.2\"
\"U17754834\",\"USD\",\"CASH\",\"EUR.USD\",\"1000\",\"1.08\",\"SELL\",\"C\",\"20260203;042900\",\"20260203\",\"\",\"1.08\"
\"U17754834\",\"USD\",\"BOND\",\"US912828XG87\",\"10000\",\"98.5156\",\"BUY\",\"O\",\"20260205;101500\",\"20260205\",\"800000001\",\"98.5156\"
\"U17754834\",\"USD\",\"BOND\",\"US38141GXK75\",\"-5000\",\"101.25\",\"SELL\",\"C\",\"20260204;153000\",\"20260204\",\"800000002\",\"101.25\"
";

#[test]
fn an_executions_table_is_read_as_fills_and_not_as_positions() {
    let parsed = flex::parse(EXECUTIONS);
    assert_eq!(parsed.sections, vec!["Trades".to_owned()]);
    assert!(!parsed.has_positions_section());
    assert!(parsed.positions.is_empty(), "{parsed:#?}");
    // Both fill rows used to be read as positions and thrown away as "the position is closed",
    // which is what made the whole section look empty.
    assert!(parsed.skipped.is_empty(), "{parsed:#?}");
    assert_eq!(parsed.unreadable, 0);
    assert_eq!(parsed.trades.len(), 2, "{parsed:#?}");
}

#[test]
fn a_fill_is_read_with_its_side_its_price_and_the_moment_it_was_made() {
    let parsed = flex::parse(EXECUTIONS);
    let buy = &parsed.trades[0];
    assert_eq!(buy.account, "U17754834");
    assert_eq!(buy.symbol, "HIMS");
    assert_eq!(buy.conid, Some(700_000_001));
    assert_eq!(buy.category, AssetCategory::Stock);
    assert_eq!(buy.currency, "USD");
    assert_eq!(buy.side, TradeSide::Buy);
    assert_eq!(buy.quantity, 100.0);
    // The fill's price, never the lot's cost basis: an arrow sits where the trade happened.
    assert_eq!(buy.price, 16.0);
    // 13:22:55 in New York, which is EST in February.
    assert_eq!(buy.at_ms, parse_iso8601("2026-02-03T18:22:55Z").unwrap());
    let sell = &parsed.trades[1];
    assert_eq!(sell.side, TradeSide::Sell);
    assert_eq!(sell.quantity, 40.0);
    // A fill after the close is still a fill of that day, at 19:45 New York.
    assert_eq!(sell.at_ms, parse_iso8601("2026-02-04T00:45:00Z").unwrap());
}

/// The Trades section is written grouped by ticker rather than in time order — the real statement
/// lists every TL0 fill, then every GRAB one, and so on — so the fills are sorted by their moment
/// here: a chart's arrows and the page's newest-first list both need a timeline.
#[test]
fn the_fills_are_sorted_by_their_moment_whatever_order_the_section_wrote_them_in() {
    let csv = "\"AssetClass\",\"Symbol\",\"Quantity\",\"TradePrice\",\"Buy/Sell\",\"DateTime\"
\"STK\",\"TL0\",\"1\",\"345.5\",\"SELL\",\"20261021;095643\"
\"STK\",\"AAPL\",\"10\",\"100\",\"BUY\",\"20260203;132255\"
\"STK\",\"AAPL\",\"10\",\"120\",\"SELL\",\"20260508;094554\"
\"STK\",\"MSFT\",\"1\",\"408.69\",\"BUY\",\"20260306;153719\"";
    let parsed = flex::parse(csv);
    let moments: Vec<i64> = parsed.trades.iter().map(|trade| trade.at_ms).collect();
    let mut sorted = moments.clone();
    sorted.sort_unstable();
    assert_eq!(moments, sorted, "{parsed:#?}");
    assert_eq!(
        parsed.trades.first().map(|trade| trade.symbol.as_str()),
        Some("AAPL"),
        "{parsed:#?}"
    );
    assert_eq!(
        parsed.trades.last().map(|trade| trade.symbol.as_str()),
        Some("TL0"),
        "{parsed:#?}"
    );
}

/// A fill of a currency, and an option fill that dates no band, are the rows counted and named
/// under the tables. A bond's fill is neither: its price is a percentage of its face value and no
/// share's price, so it has a table of its own.
#[test]
fn a_fill_of_anything_but_a_share_or_a_bond_is_counted_and_not_drawn() {
    let parsed = flex::parse(EXECUTIONS);
    assert_eq!(parsed.trades_skipped, 2, "{parsed:#?}");
    assert!(
        parsed
            .trades
            .iter()
            .all(|trade| trade.category == AssetCategory::Stock)
    );
}

/// A bond's fills are kept apart from the shares' — the page lists them in a table of their own,
/// since a bond's price is a percentage of its face value — and are sorted by their moment like the
/// shares' fills, whatever order the section wrote them in.
#[test]
fn a_bond_fill_is_read_into_a_list_of_its_own() {
    let parsed = flex::parse(EXECUTIONS);
    assert_eq!(parsed.bond_fills.len(), 2, "{parsed:#?}");
    // The older fill first, though the section wrote the newer one first.
    let sold = &parsed.bond_fills[0];
    assert_eq!(sold.symbol, "US38141GXK75");
    assert_eq!(sold.category, AssetCategory::Other("BOND".to_owned()));
    assert_eq!(sold.side, TradeSide::Sell);
    assert_eq!(sold.quantity, 5_000.0);
    assert_eq!(sold.price, 101.25);
    assert_eq!(sold.currency, "USD");
    let bought = &parsed.bond_fills[1];
    assert_eq!(bought.symbol, "US912828XG87");
    assert_eq!(bought.side, TradeSide::Buy);
    assert_eq!(bought.quantity, 10_000.0);
    assert_eq!(bought.price, 98.5156);
    assert_eq!(bought.conid, Some(800_000_001));
}

/// A statement asked for lot detail reports each closed lot: the side that closed it, and the price
/// and moment the lot was opened. Read as the fill it was, not as the exit.
#[test]
fn a_closed_lot_is_read_as_the_fill_that_opened_it() {
    let csv = "\"ClientAccountID\",\"AssetClass\",\"Symbol\",\"Quantity\",\"TradePrice\",\"Buy/Sell\",\"LevelOfDetail\",\"OpenDateTime\",\"DateTime\"
\"U17754834\",\"STK\",\"HIMS\",\"-100\",\"16.0019\",\"SELL\",\"CLOSED_LOT\",\"20260210;142000\",\"20260305;104609\"";
    let parsed = flex::parse(csv);
    assert_eq!(parsed.trades.len(), 1, "{parsed:#?}");
    let lot = &parsed.trades[0];
    assert_eq!(lot.side, TradeSide::Buy);
    assert_eq!(lot.quantity, 100.0);
    assert_eq!(lot.price, 16.0019);
    // The entry, not the exit the row also names.
    assert_eq!(lot.at_ms, parse_iso8601("2026-02-10T19:20:00Z").unwrap());
}

/// The New York clock of a fill is read with the offset in force that day: the same wall-clock hour
/// is an hour earlier in UTC in summer than in winter.
#[test]
fn a_fill_is_placed_by_new_york_time_through_the_clock_changes() {
    let csv = |at: &str| {
        format!(
            "\"AssetClass\",\"Symbol\",\"Quantity\",\"TradePrice\",\"Buy/Sell\",\"DateTime\"\n\
             \"STK\",\"AAPL\",\"1\",\"100\",\"BUY\",\"{at}\""
        )
    };
    let winter = flex::parse(&csv("20260115;132255"));
    assert_eq!(
        winter.trades[0].at_ms,
        parse_iso8601("2026-01-15T18:22:55Z").unwrap()
    );
    let summer = flex::parse(&csv("20260715;132255"));
    assert_eq!(
        summer.trades[0].at_ms,
        parse_iso8601("2026-07-15T17:22:55Z").unwrap()
    );
}

#[test]
fn a_fill_the_statement_dates_without_an_hour_goes_at_the_open() {
    let csv = "\"AssetClass\",\"Symbol\",\"Quantity\",\"TradePrice\",\"Buy/Sell\",\"TradeDate\"
\"STK\",\"AAPL\",\"1\",\"100\",\"BUY\",\"2026-07-15\"";
    let parsed = flex::parse(csv);
    assert_eq!(parsed.trades.len(), 1, "{parsed:#?}");
    // 09:30 in New York, which is 13:30 UTC in July.
    assert_eq!(
        parsed.trades[0].at_ms,
        parse_iso8601("2026-07-15T13:30:00Z").unwrap()
    );
}

#[test]
fn a_fill_without_a_price_or_a_moment_is_counted_rather_than_placed() {
    let csv = "\"AssetClass\",\"Symbol\",\"Quantity\",\"TradePrice\",\"Buy/Sell\",\"DateTime\"
\"STK\",\"AAPL\",\"1\",\"\",\"BUY\",\"20260715;132255\"
\"STK\",\"MSFT\",\"1\",\"400\",\"BUY\",\"\"
\"STK\",\"NVDA\",\"0\",\"180\",\"BUY\",\"20260715;132255\"";
    let parsed = flex::parse(csv);
    assert!(parsed.trades.is_empty(), "{parsed:#?}");
    assert_eq!(parsed.trades_skipped, 3);
}

/// What a chart is handed: the statement's fills of its own market, in the order they were made,
/// matched the way a position is (a share class IBKR spaces is the chart's dotted one).
#[test]
fn the_fills_of_a_market_are_gathered_for_its_chart() {
    let csv = "\"AssetClass\",\"Symbol\",\"Quantity\",\"TradePrice\",\"Buy/Sell\",\"DateTime\"
\"STK\",\"BRK B\",\"1\",\"400\",\"BUY\",\"20260715;132255\"
\"STK\",\"AAPL\",\"2\",\"100\",\"BUY\",\"20260715;132300\"
\"STK\",\"BRK B\",\"1\",\"410\",\"SELL\",\"20260715;140000\"";
    let parsed = flex::parse(csv);
    let by_market = crate::statement::trades_by_market(&parsed.trades);
    let berkshire = by_market
        .get(&crate::statement::market_key("BRK.B"))
        .expect("the class is matched on its letters");
    assert_eq!(berkshire.len(), 2, "{by_market:#?}");
    assert_eq!(berkshire[1].price, 410.0);
    assert_eq!(
        by_market
            .get(&crate::statement::market_key("AAPL"))
            .expect("AAPL's fills")
            .len(),
        1
    );
}

/// A contract's symbol carries its own parts: the underlying's ticker padded with spaces to six
/// characters, the expiry, the right and the strike. IBKR writes it with the padding in one
/// statement and without it in another, and both read.
#[test]
fn an_option_symbol_says_which_underlying_and_where_the_contract_sits() {
    let apple = parse_occ("AAPL  260116C00200000").expect("an Apple call");
    assert_eq!(apple.underlying, "AAPL");
    assert_eq!(apple.expiry_day, days_from_civil(2026, 1, 16));
    assert_eq!(apple.right, OptionRight::Call);
    assert_eq!(apple.strike, 200.0);

    let berkshire = parse_occ("BRK B 261218P00400000").expect("a class B put");
    assert_eq!(
        berkshire.underlying, "BRK B",
        "a share class keeps its space"
    );
    assert_eq!(berkshire.right, OptionRight::Put);
    assert_eq!(berkshire.strike, 400.0);

    let unpadded = parse_occ("SPY240621C00525000").expect("a symbol IBKR wrote unpadded");
    assert_eq!(unpadded.underlying, "SPY");
    assert_eq!(unpadded.expiry_day, days_from_civil(2024, 6, 21));
    assert_eq!(unpadded.strike, 525.0);
}

#[test]
fn a_name_that_is_not_a_contract_has_no_place_on_a_chart() {
    assert_eq!(parse_occ("TSLA"), None, "no expiry and no strike");
    assert_eq!(parse_occ("AAPL  260116X00200000"), None, "not a right");
    assert_eq!(parse_occ("AAPL  261316C00200000"), None, "no such month");
    assert_eq!(parse_occ("      260116C00200000"), None, "no underlying");
    assert_eq!(parse_occ(""), None);
}

/// The option the flat statement is short of: read with what the band on its chart needs, and the
/// premium the statement's own basis of the short carries.
#[test]
fn a_short_option_is_read_with_its_strike_its_expiry_and_its_premium() {
    let parsed = flex::parse(FLAT_STATEMENT);
    assert_eq!(parsed.options.len(), 1, "{parsed:#?}");
    let option = &parsed.options[0];
    assert_eq!(option.underlying, "TSLA");
    assert_eq!(option.symbol, "TSLA  270219C00450000");
    assert_eq!(option.conid, Some(903_740_192));
    assert_eq!(option.right, OptionRight::Call);
    assert_eq!(option.strike, 450.0);
    // 19 February 2027, at the open of its expiry session.
    assert_eq!(
        option.expiry_ms,
        session::at_local(days_from_civil(2027, 2, 19), session::OPEN_MS)
    );
    assert_eq!(option.contracts, 1.0);
    assert_eq!(option.premium, 15.992_017_4);
    assert_eq!(option.currency, "USD");
    assert!((option.breakeven() - 465.992_017_4).abs() < 1e-9);
    assert!((option.premium_collected() - 1_599.201_74).abs() < 1e-9);
    assert_eq!(option.market(), crate::statement::market_key("TSLA"));
    // The statement carries no Trades section: the strike and the band are drawn, no sale is marked.
    assert_eq!(option.sold_at_ms, None);
}

/// The premium band runs from the strike to where the trade breaks even: outwards for a call, in for
/// a put. A statement that names the contract in columns of its own rather than in the symbol reads
/// the same.
#[test]
fn the_band_runs_from_the_strike_to_where_the_trade_breaks_even() {
    let csv = "\"AssetClass\",\"Symbol\",\"Quantity\",\"CostBasisPrice\",\"Strike\",\"Put/Call\",\"Expiry\",\"UnderlyingSymbol\"
\"OPT\",\"SPX 2000\",\"-2\",\"30\",\"5000\",\"P\",\"2027-03-19\",\"SPX\"";
    let parsed = flex::parse(csv);
    assert_eq!(parsed.options.len(), 1, "{parsed:#?}");
    let put = &parsed.options[0];
    assert_eq!(put.underlying, "SPX");
    assert_eq!(put.right, OptionRight::Put);
    assert_eq!(put.strike, 5_000.0);
    assert_eq!(put.contracts, 2.0);
    assert_eq!(put.breakeven(), 4_970.0);
    assert_eq!(
        put.expiry_ms,
        session::at_local(days_from_civil(2027, 3, 19), session::OPEN_MS)
    );
}

/// An option the account holds long has no band: its premium is not a level the shares have to
/// reach. One whose expiry and strike the statement leaves out has no place on a chart either.
#[test]
fn a_long_option_and_one_with_no_contract_are_listed_with_their_reason() {
    let csv = "\"AssetClass\",\"Symbol\",\"Quantity\",\"CostBasisPrice\"
\"OPT\",\"AAPL  260116C00200000\",\"2\",\"4.5\"
\"OPT\",\"TSLA ROCKET\",\"-1\",\"4.5\"
\"OPT\",\"MSFT  260116C00400000\",\"-1\",\"\"";
    let parsed = flex::parse(csv);
    assert!(parsed.options.is_empty(), "{parsed:#?}");
    let reasons: Vec<SkipReason> = parsed.skipped.iter().map(|row| row.reason).collect();
    assert_eq!(
        reasons,
        vec![
            SkipReason::NotAChartable,
            SkipReason::NoContract,
            SkipReason::NoCostBasis
        ]
    );
}

/// A statement of one short call and the fills the account made in it: what joins a sale to the
/// option it opened.
fn sold_statement(fills: &str) -> String {
    format!(
        "Open Positions,Header,Account ID,Asset Category,Symbol,Description,Conid,Currency,Report Date,Position,Cost Basis Price,Multiplier\n\
         Open Positions,Data,U1,OPT,TSLA  270219C00450000,TSLA 19FEB27 450 C,903740192,USD,2026-12-01,-1,15.99,100\n\
         Trades,Header,Account ID,Asset Category,Symbol,Quantity,TradePrice,Buy/Sell,DateTime,Conid\n{fills}"
    )
}

#[test]
fn a_sale_in_the_statement_dates_the_option_it_opened() {
    let parsed = flex::parse(&sold_statement(
        "Trades,Data,U1,OPT,TSLA  270219C00450000,-1,16.4,SELL,20260112;143000,903740192",
    ));
    assert_eq!(parsed.options.len(), 1, "{parsed:#?}");
    // 14:30 in New York, which is EST in January.
    assert_eq!(
        parsed.options[0].sold_at_ms,
        Some(parse_iso8601("2026-01-12T19:30:00Z").unwrap())
    );
    assert!(
        parsed.trades.is_empty(),
        "no arrow at a premium: {parsed:#?}"
    );
    assert_eq!(
        parsed.trades_skipped, 0,
        "the sale is drawn, as the start of the band"
    );
}

/// IBKR pads the ticker in one section and not in another, and leaves the id out of a query asked
/// for fewer columns: the sale still names its contract.
#[test]
fn a_sale_with_no_id_is_matched_on_the_symbol_it_names() {
    let parsed = flex::parse(&sold_statement(
        "Trades,Data,U1,OPT,TSLA270219C00450000,-1,16.4,SELL,20260112;143000,",
    ));
    assert_eq!(
        parsed.options[0].sold_at_ms,
        Some(parse_iso8601("2026-01-12T19:30:00Z").unwrap())
    );
}

/// An account that sold the same contract twice: the earliest sale is when the position was opened,
/// which is the moment the chart marks the shares at.
#[test]
fn the_earliest_sale_of_a_contract_dates_it() {
    let parsed = flex::parse(&sold_statement(
        "Trades,Data,U1,OPT,TSLA  270219C00450000,-1,16.4,SELL,20260211;100000,903740192\n\
         Trades,Data,U1,OPT,TSLA  270219C00450000,-1,18.2,SELL,20260112;143000,903740192",
    ));
    assert_eq!(
        parsed.options[0].sold_at_ms,
        Some(parse_iso8601("2026-01-12T19:30:00Z").unwrap())
    );
}

/// The premium a band starts from is the position's cost basis, not the price the fill was made at:
/// the two differ by the fees, and the basis is what the shares have to earn back.
#[test]
fn the_band_starts_from_the_basis_and_the_sale_marks_its_moment() {
    let parsed = flex::parse(&sold_statement(
        "Trades,Data,U1,OPT,TSLA  270219C00450000,-1,16.4,SELL,20260112;143000,903740192",
    ));
    let option = &parsed.options[0];
    assert_eq!(option.premium, 15.99);
    assert!((option.breakeven() - 465.99).abs() < 1e-9);
    assert!(option.sold_at_ms.is_some(), "the sale is in the statement");
}

/// What a chart is handed: the short options of its own market, matched the way a position is (a
/// share class IBKR spaces is the chart's dotted one).
#[test]
fn the_short_options_of_an_underlying_are_gathered_for_its_chart() {
    let csv = "\"AssetClass\",\"Symbol\",\"Quantity\",\"CostBasisPrice\"
\"OPT\",\"BRK B 261218P00400000\",\"-1\",\"9.5\"
\"OPT\",\"AAPL  260116C00200000\",\"-2\",\"4.5\"
\"OPT\",\"AAPL  260116C00210000\",\"-1\",\"3.25\"";
    let parsed = flex::parse(csv);
    let by_market = sold_by_market(&parsed.options);
    let apple = by_market
        .get(&crate::statement::market_key("AAPL"))
        .expect("Apple's options");
    assert_eq!(apple.len(), 2, "{by_market:#?}");
    assert_eq!(apple[1].strike, 210.0);
    assert_eq!(apple[1].contracts, 1.0);
    assert_eq!(
        by_market
            .get(&crate::statement::market_key("BRK.B"))
            .expect("the class is matched on its letters")
            .len(),
        1
    );
}

/// The same contract in a lot-level statement is listed once, from the position's own summary row,
/// and the lots it is made of are not charted beside it.
#[test]
fn a_lot_of_a_short_option_is_not_charted_beside_the_summary_that_adds_it_up() {
    let csv = "\"AssetClass\",\"Symbol\",\"Quantity\",\"CostBasisPrice\",\"LevelOfDetail\"
\"OPT\",\"AAPL  260116C00200000\",\"-1\",\"4.5\",\"LOT\"
\"OPT\",\"AAPL  260116C00200000\",\"-1\",\"3.5\",\"LOT\"
\"OPT\",\"AAPL  260116C00200000\",\"-2\",\"4\",\"SUMMARY\"";
    let parsed = flex::parse(csv);
    assert_eq!(parsed.options.len(), 1, "{parsed:#?}");
    assert_eq!(parsed.options[0].contracts, 2.0);
    assert_eq!(parsed.options[0].premium, 4.0);
}

/// A statement of a holding and the fills the account made: what a closed option is read from, the
/// positions listing only what is still held.
fn closed_statement(fills: &str) -> String {
    format!(
        "Open Positions,Header,Asset Category,Symbol,Position,Cost Basis Price,Currency,Report Date\n\
         Open Positions,Data,STK,TSLA,100,210,USD,2026-12-01\n\
         Trades,Header,Asset Category,Symbol,Quantity,TradePrice,Buy/Sell,DateTime,Currency\n{fills}"
    )
}

/// An option sold and bought back is not in the positions section at all, so its band comes from the
/// two fills that opened and closed it — drawn faded, from where it was sold to where it ended.
#[test]
fn a_closed_option_is_drawn_from_its_sale_to_the_fill_that_closed_it() {
    let parsed = flex::parse(&closed_statement(
        "Trades,Data,OPT,TSLA  261218C00450000,-2,16.4,SELL,20260112;143000,USD\n\
         Trades,Data,OPT,TSLA  261218C00450000,2,3.1,BUY,20260211;100000,USD",
    ));
    assert_eq!(parsed.options.len(), 1, "{parsed:#?}");
    let option = &parsed.options[0];
    assert!(option.is_closed());
    assert_eq!(option.underlying, "TSLA");
    assert_eq!(option.right, OptionRight::Call);
    assert_eq!(option.strike, 450.0);
    assert_eq!(option.contracts, 2.0);
    // What it was sold at: a closed option has no cost basis in the statement.
    assert_eq!(option.premium, 16.4);
    assert_eq!(option.currency, "USD");
    // 14:30 in New York, which is EST in January, and 10:00 the morning it was bought back.
    assert_eq!(
        option.sold_at_ms,
        Some(parse_iso8601("2026-01-12T19:30:00Z").unwrap())
    );
    assert_eq!(
        option.closed_at_ms,
        Some(parse_iso8601("2026-02-11T15:00:00Z").unwrap())
    );
    // The band stops at the close, before the day it would have expired.
    assert_eq!(option.ends_at(), option.closed_at_ms.unwrap());
    // What it cost to be rid of the short, a share, and what that left of the premium: 16.40 sold,
    // 3.10 paid back, over the hundred shares two contracts stand for.
    assert_eq!(option.bought_back, Some(3.1));
    assert_eq!(option.profit(), Some((16.4 - 3.1) * 2.0 * 100.0));
    assert_eq!(parsed.trades_skipped, 0, "both fills are part of the band");
    assert!(parsed.trades.is_empty(), "no arrow at a premium");
}

/// An option left to expire is closed the moment its own day opens, which is what the statement's
/// report date, past that day, says.
#[test]
fn an_option_left_to_expire_is_closed_at_its_expiry() {
    let parsed = flex::parse(&closed_statement(
        "Trades,Data,OPT,AAPL  260116C00200000,-1,4.2,SELL,20251215;100000,USD",
    ));
    assert_eq!(parsed.options.len(), 1, "{parsed:#?}");
    let option = &parsed.options[0];
    assert!(option.is_closed());
    let expiry = session::at_local(days_from_civil(2026, 1, 16), session::OPEN_MS);
    assert_eq!(option.closed_at_ms, Some(expiry));
    assert_eq!(option.ends_at(), expiry);
    // Nothing was paid back for a contract left to lapse: the whole premium is what it made.
    assert_eq!(option.bought_back, Some(0.0));
    assert_eq!(option.profit(), Some(4.2 * 100.0));
    assert_eq!(parsed.trades_skipped, 0);
}

/// A short bought back in part and left to expire with the rest: the contracts bought back are paid
/// for at their fill and the rest at nothing, averaged over the whole short.
#[test]
fn an_option_bought_back_in_part_says_what_the_whole_short_made() {
    let parsed = flex::parse(&closed_statement(
        "Trades,Data,OPT,AAPL  260116C00200000,-4,5,SELL,20251103;100000,USD\n\
         Trades,Data,OPT,AAPL  260116C00200000,1,1,BUY,20251215;100000,USD",
    ));
    assert_eq!(parsed.options.len(), 1, "{parsed:#?}");
    let option = &parsed.options[0];
    assert!(option.is_closed(), "{option:#?}");
    assert_eq!(option.contracts, 4.0);
    // A quarter of the short bought back at 1.00, the other three quarters lapsed: 0.25 a share.
    assert_eq!(option.bought_back, Some(0.25));
    assert_eq!(option.profit(), Some((5.0 - 0.25) * 4.0 * 100.0));
}

/// A contract sold, bought back, sold again and bought back: two trades, two bands, each counted in
/// its own contract and saying what it made — never one band of two contracts at the two trades'
/// averaged prices, which is what claiming two contracts of a trade of one looked like. The numbers
/// are a statement's own: TSLA 17JUL26 520 C, 15.65 sold and 9.25 bought back, then 14.75 and 6.75.
#[test]
fn a_contract_sold_twice_is_two_trades_and_two_bands() {
    let parsed = flex::parse(&closed_statement(
        "Trades,Data,OPT,TSLA  260717C00520000,1,15.65,SELL,20260511;143127,USD\n\
         Trades,Data,OPT,TSLA  260717C00520000,1,9.25,BUY,20260512;124153,USD\n\
         Trades,Data,OPT,TSLA  260717C00520000,1,14.75,SELL,20260513;103348,USD\n\
         Trades,Data,OPT,TSLA  260717C00520000,1,6.75,BUY,20260518;093815,USD",
    ));
    assert_eq!(parsed.options.len(), 2, "{parsed:#?}");
    let [first, second] = &parsed.options[..] else {
        panic!("two trades: {parsed:#?}");
    };
    for (trade, (premium, bought_back, profit)) in [
        (first, (15.65, 9.25, 640.0)),
        (second, (14.75, 6.75, 800.0)),
    ] {
        // One contract in each, not two in one band.
        assert_eq!(trade.contracts, 1.0, "{trade:#?}");
        assert_eq!(trade.premium, premium);
        assert_eq!(trade.bought_back, Some(bought_back));
        assert!(
            (trade.profit().unwrap() - profit).abs() < 1e-9,
            "{trade:#?}"
        );
        assert!(trade.is_closed(), "{trade:#?}");
    }
    // Each band starts at its own sale, so a chart marks the shares at both.
    assert_eq!(
        first.sold_at_ms,
        Some(parse_iso8601("2026-05-11T18:31:27Z").unwrap())
    );
    assert_eq!(
        second.sold_at_ms,
        Some(parse_iso8601("2026-05-13T14:33:48Z").unwrap())
    );
    assert_eq!(parsed.trades_skipped, 0, "every fill is part of a band");
}

/// The fills of the contracts are kept, not only the bands they make: both sides of a trade, in the
/// order they happened, and the ones no band is drawn from as well — the page lists them all beside
/// the fills of the shares, so what it lists and what it counts are the same fills.
#[test]
fn the_fills_of_the_contracts_are_kept_beside_the_bands_they_make() {
    let parsed = flex::parse(&closed_statement(
        // Written grouped by contract and newest first, as a statement writes them.
        "Trades,Data,OPT,TSLA  261218C00450000,1,0.5,BUY,20260301;100000,USD\n\
         Trades,Data,OPT,TSLA  261218C00450000,2,3.1,BUY,20260211;100000,USD\n\
         Trades,Data,OPT,TSLA  261218C00450000,-2,16.4,SELL,20260112;143000,USD\n\
         Trades,Data,STK,TSLA,10,250,BUY,20260210;100000,USD",
    ));
    let at: Vec<i64> = parsed.option_fills.iter().map(|fill| fill.at_ms).collect();
    assert_eq!(at.len(), 3, "{parsed:#?}");
    assert!(at.windows(2).all(|pair| pair[0] <= pair[1]), "{at:?}");
    assert_eq!(parsed.option_fills[0].side, TradeSide::Sell);
    assert_eq!(parsed.option_fills[0].price, 16.4);
    // The buy of a contract the account was flat in makes no band, and is listed all the same.
    assert_eq!(parsed.trades_skipped, 1, "{parsed:#?}");
    // The shares' fills are the other list, and neither holds the other's.
    assert_eq!(parsed.trades.len(), 1);
    assert!(
        parsed
            .option_fills
            .iter()
            .all(|fill| fill.category != AssetCategory::Stock)
    );
}

/// A contract sold twice where the second trade is still open: the positions section's row draws the
/// short standing now, dated from the sale that opened it, and the trade that closed draws a band of
/// its own beside it.
#[test]
fn a_closed_trade_of_a_contract_still_held_draws_beside_the_position() {
    let parsed = flex::parse(&sold_statement(
        "Trades,Data,U1,OPT,TSLA  270219C00450000,-1,16.4,SELL,20260112;143000,903740192\n\
         Trades,Data,U1,OPT,TSLA  270219C00450000,1,6.1,BUY,20260211;100000,903740192\n\
         Trades,Data,U1,OPT,TSLA  270219C00450000,-1,18.2,SELL,20260303;100000,903740192",
    ));
    assert_eq!(parsed.options.len(), 2, "{parsed:#?}");
    let held = &parsed.options[0];
    // The position's own row: still open, dated from the sale that opened the short standing now.
    assert_eq!(held.closed_at_ms, None);
    assert_eq!(
        held.sold_at_ms,
        Some(parse_iso8601("2026-03-03T15:00:00Z").unwrap())
    );
    assert_eq!(held.premium, 15.99, "the position's cost basis");
    let closed = &parsed.options[1];
    assert!(closed.is_closed(), "{closed:#?}");
    assert_eq!(closed.contracts, 1.0);
    assert_eq!(closed.premium, 16.4);
    assert_eq!(closed.profit(), Some((16.4 - 6.1) * 100.0));
}

#[test]
fn a_short_option_still_running_with_no_close_yet_is_counted() {
    let parsed = flex::parse(&closed_statement(
        "Trades,Data,OPT,AAPL  270116C00200000,-1,4.2,SELL,20251215;100000,USD",
    ));
    assert!(parsed.options.is_empty(), "{parsed:#?}");
    assert_eq!(parsed.trades_skipped, 1);
}

/// A buy of an option the account still holds short is part of the band its position draws — not a
/// second, closed one beside it.
#[test]
fn a_closing_fill_of_an_option_still_held_short_is_not_a_second_band() {
    let parsed = flex::parse(&sold_statement(
        "Trades,Data,U1,OPT,TSLA  270219C00450000,-3,16.4,SELL,20260112;143000,903740192\n\
         Trades,Data,U1,OPT,TSLA  270219C00450000,2,3.1,BUY,20260211;100000,903740192",
    ));
    assert_eq!(parsed.options.len(), 1, "{parsed:#?}");
    assert_eq!(parsed.options[0].closed_at_ms, None);
    assert_eq!(
        parsed.options[0].sold_at_ms,
        Some(parse_iso8601("2026-01-12T19:30:00Z").unwrap())
    );
    assert_eq!(parsed.trades_skipped, 1, "the buy makes no band");
}

/// An option name with no expiry and no strike has no place on its underlying's chart, closed or not.
#[test]
fn an_option_fill_that_names_no_contract_is_counted() {
    let parsed = flex::parse(&closed_statement(
        "Trades,Data,OPT,TSLA ROCKET,-1,4.2,SELL,20251215;100000,USD",
    ));
    assert!(parsed.options.is_empty(), "{parsed:#?}");
    assert_eq!(parsed.trades_skipped, 1);
}

// MARK: The account's value

/// The Equity Summary in Base section's columns as IBKR writes them: the account, its base currency,
/// the day, the parts the value splits into — most of which this app does not read — and `Total` at
/// the end.
const NAV_COLUMNS: [&str; 17] = [
    "ClientAccountID",
    "AccountAlias",
    "Model",
    "CurrencyPrimary",
    "ReportDate",
    "Cash",
    "CashLong",
    "CashShort",
    "Stock",
    "StockLong",
    "StockShort",
    "Options",
    "OptionsLong",
    "OptionsShort",
    "Bonds",
    "Funds",
    "Total",
];

/// A row of that table: the figures a row of the real statement carries, in the same order.
fn nav_row(account: &str, day: &str, total: &str) -> String {
    [
        account, "", "", "EUR", day, "24915.03", "24915.03", "0", "48205.19", "48205.19", "0",
        "-5095.92", "0", "-5095.92", "0", "0", total,
    ]
    .iter()
    .map(|cell| format!("\"{cell}\""))
    .collect::<Vec<_>>()
    .join(",")
}

fn nav_header() -> String {
    NAV_COLUMNS
        .iter()
        .map(|name| format!("\"{name}\""))
        .collect::<Vec<_>>()
        .join(",")
}

/// The positions table IBKR writes after the summary, which is what makes the shape of the sample
/// statement: a table of its own, led by its own column names.
const POSITIONS: &str = "\"ClientAccountID\",\"AssetClass\",\"Symbol\",\"CurrencyPrimary\",\
\"ReportDate\",\"Position\",\"MarkPrice\",\"PositionValue\",\"CostBasisPrice\",\"CostBasisMoney\"";

fn positions_row(account: &str) -> String {
    format!(
        "\"{account}\",\"STK\",\"NVDA\",\"USD\",\"20261202\",\"10\",\"180\",\"1800\",\"175\",\"1750\""
    )
}

/// The summary in the one-table shape: column names as its first row, a row per report date, and the
/// positions table after it. The latest day is what the page states, and the positions are still read
/// beside it — the summary is not mistaken for a holding, nor the holdings for the summary.
#[test]
fn the_latest_day_of_the_summary_is_what_the_account_was_worth() {
    let csv = [
        nav_header(),
        nav_row("U17754834", "20251202", "2070.5"),
        nav_row("U17754834", "20261202", "86127.71"),
        POSITIONS.to_owned(),
        positions_row("U17754834"),
    ]
    .join("\n");
    let parsed = flex::parse(&csv);
    let nav = parsed.nav.clone().expect("the summary is read");
    assert_eq!(nav.account, "U17754834");
    assert_eq!(nav.currency, "EUR");
    assert_eq!(nav.total, 86_127.71);
    assert_eq!(nav.cash, Some(24_915.03));
    assert_eq!(nav.stocks, Some(48_205.19));
    assert_eq!(nav.options, Some(-5_095.92));
    // The Bonds column is a part of its own, and a statement that splits it out is read, zero or
    // not, the way the parts beside it are.
    assert_eq!(nav.bonds, Some(0.0));
    assert_eq!(nav.report_date, parse_iso8601("2026-12-02T00:00:00Z"));
    assert_eq!(parsed.positions.len(), 1, "{parsed:#?}");
    assert_eq!(parsed.positions[0].symbol, "NVDA");
    assert!(parsed.has_nav_section(), "{parsed:#?}");
    assert!(parsed.has_positions_section(), "{parsed:#?}");
    assert_eq!(parsed.unreadable, 0);
}

/// A statement of an account that holds bonds states their value beside the shares' and the
/// contracts': read the way the parts around it are, so the page names it instead of leaving the
/// holdings out of the parts it states.
#[test]
fn the_summarys_bonds_are_read_beside_its_other_parts() {
    let csv = "\
\"ClientAccountID\",\"CurrencyPrimary\",\"ReportDate\",\"Cash\",\"Stock\",\"Options\",\"Bonds\",\"Total\"
\"U17754834\",\"EUR\",\"20261202\",\"1000.5\",\"40000\",\"-2500\",\"4071.71\",\"42572.21\"";
    let parsed = flex::parse(csv);
    let nav = parsed.nav.clone().expect("the summary is read");
    assert_eq!(nav.bonds, Some(4_071.71), "{parsed:#?}");
    assert_eq!(nav.options, Some(-2_500.0));
    assert_eq!(nav.total, 42_572.21);
}

/// A statement with several sections names the summary's own, and its rows are read from it.
#[test]
fn a_named_summary_section_is_read() {
    let csv = "\
Equity Summary in Base,Header,ClientAccountID,CurrencyPrimary,ReportDate,Cash,Stock,Options,Total
Equity Summary in Base,Data,U1234567,EUR,20261202,24915.03,48205.19,-5095.92,86127.71
Trades,Header,Asset Category,Symbol,Quantity,TradePrice,Buy/Sell,DateTime,Currency
Trades,Data,STK,TSLA,10,210.5,BUY,20261202;100000,USD";
    let parsed = flex::parse(csv);
    let nav = parsed.nav.clone().expect("the summary is read");
    assert_eq!(nav.total, 86_127.71);
    assert_eq!(nav.report_date, parse_iso8601("2026-12-02T00:00:00Z"));
    assert_eq!(parsed.trades.len(), 1, "{parsed:#?}");
    assert_eq!(parsed.sections[0], "Equity Summary in Base");
}

/// IBKR writes the section under another name in its XML-style deliveries, and calls the figures by
/// their XML names: the same summary, read the same.
#[test]
fn the_summary_reads_under_its_other_names() {
    for section in ["NAV in Base", "NetAssetValueInBase"] {
        let csv = format!(
            "{section},Header,ClientAccountID,CurrencyPrimary,ReportDate,Stocks,NetAssetValue\n\
             {section},Data,U1234567,USD,20261202,1000,1250.5"
        );
        let parsed = flex::parse(&csv);
        let Some(nav) = parsed.nav.clone() else {
            panic!("{section} is read: {parsed:#?}");
        };
        assert_eq!(nav.total, 1_250.5, "{section}");
        assert_eq!(nav.stocks, Some(1_000.0), "{section}");
        assert_eq!(nav.cash, None, "{section}");
        assert!(parsed.has_nav_section(), "{section}");
    }
}

/// A statement of several accounts states the value of the one its positions are held in.
#[test]
fn the_summary_of_the_account_that_holds_the_positions_is_the_one_stated() {
    let csv = [
        nav_header(),
        nav_row("U11111111", "20261202", "900000"),
        nav_row("U22222222", "20261202", "86127.71"),
        POSITIONS.to_owned(),
        positions_row("U22222222"),
    ]
    .join("\n");
    let parsed = flex::parse(&csv);
    let nav = parsed.nav.clone().expect("the summary is read");
    assert_eq!(nav.account, "U22222222");
    assert_eq!(nav.total, 86_127.71);
}

/// A row whose total the statement left out is no value to state, and the day before it stands: an
/// empty cell is the statement saying it has nothing, not a zero to show.
#[test]
fn a_row_without_a_total_is_not_a_value() {
    let csv = [
        nav_header(),
        nav_row("U17754834", "20251202", "2070.5"),
        nav_row("U17754834", "20261202", ""),
    ]
    .join("\n");
    let parsed = flex::parse(&csv);
    let nav = parsed.nav.clone().expect("the dated row stands");
    assert_eq!(nav.total, 2_070.5);
    assert_eq!(nav.report_date, parse_iso8601("2025-12-02T00:00:00Z"));
}

/// A query that does not ask for the summary says so: nothing to state, and the section named as
/// missing rather than left to look like an account worth nothing.
#[test]
fn a_statement_without_the_summary_says_so() {
    let csv = format!("{POSITIONS}\n{}", positions_row("U17754834"));
    let parsed = flex::parse(&csv);
    assert_eq!(parsed.nav, None, "{parsed:#?}");
    assert!(!parsed.has_nav_section(), "{parsed:#?}");
    assert_eq!(parsed.positions.len(), 1, "{parsed:#?}");
}
