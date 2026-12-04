//! Reading the CSV a Flex Web Service statement arrives as.
//!
//! The statement is header-driven: the column names come from the section's own header row, so
//! both IBKR's readable names (`Cost Basis Price`) and its XML-style ones (`costBasisPrice`) read
//! the same, and a column the query does not ask for is simply absent instead of wrong. A row that
//! cannot carry a chart line is kept aside with its reason rather than guessed at.

use crate::csv::parse_records;
use crate::option::{Contract, OptionRight, SoldOption, closed_options, match_sales, parse_occ};
use crate::statement::{
    AssetCategory, NAV_SECTIONS, Nav, POSITIONS_SECTION, ParsedPositions, Position, SkipReason,
    Skipped, Trade, TradeSide, normalize,
};
use degenview_market_core::calendar::{days_from_civil, parse_iso8601};
use degenview_market_core::market::session;
use std::collections::HashMap;

/// The section whose rows are the account's fills, compared the way every name here is
/// ([`normalize`]), so `Trades` and `trades` are one name.
const TRADES: &str = "trades";

/// The row types a sectioned statement marks each of its rows with, besides `Header` and `Data`:
/// lines that summarise rows already read, and the file's own ends.
const MARKERS: [&str; 4] = ["Total", "SubTotal", "BOF", "EOF"];

/// The parts of the New York clock a fill's row is stamped with (`095643`).
const SECOND_MS: i64 = 1_000;
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 86_400_000;

/// The names of the columns this reader knows, in every spelling IBKR writes. The one-table shape
/// writes no section name, so its first row is told apart by being made of these names rather than
/// of values: no data row holds three of them.
const COLUMN_NAMES: [&str; 44] = [
    "accountid",
    "clientaccountid",
    "accountalias",
    "assetcategory",
    "assetclass",
    "symbol",
    "description",
    "conid",
    "currency",
    "currencyprimary",
    "fxratetobase",
    "listingexchange",
    "multiplier",
    "reportdate",
    "position",
    "quantity",
    "markprice",
    "positionvalue",
    "openprice",
    "costbasisprice",
    "costbasismoney",
    "levelofdetail",
    "side",
    "tradeid",
    "tradedate",
    "tradetime",
    "tradeprice",
    "datetime",
    "opendatetime",
    "buysell",
    "price",
    "strike",
    "expiry",
    "putcall",
    "underlyingsymbol",
    // The net asset value section's own columns: the figure the account was worth, and the parts of
    // it the section splits out.
    "total",
    "nav",
    "netassetvalue",
    "cash",
    "stock",
    "stocks",
    "options",
    "bonds",
    "funds",
];

/// Reads what a Flex statement's CSV holds: the open positions, the fills of its Trades section, and
/// the account's net asset value from its Equity Summary in Base section. IBKR writes that CSV in two
/// shapes: a query with several sections leads every row with its section's name and a `Header`/`Data`
/// marker, and a query with one section writes the column names as a plain first row with the values
/// under them and no section name anywhere. Both read here, so a statement of one section is not taken
/// for a statement of none.
///
/// Sections it does not know are skipped, not read: a `Cash Report` row that arrives between
/// position rows is not a position. The sections the statement did carry are remembered by name,
/// which is how a query that asks for something else is reported as such.
pub fn parse(csv: &str) -> ParsedPositions {
    let mut parsed = ParsedPositions::default();
    // The columns in force, and whether the rows under them are positions: a statement can carry
    // more than one table, and only the positions one is read.
    let mut header: Option<Header> = None;
    let mut reading = Reading::default();
    for record in parse_records(csv) {
        let kind = record.get(1).map_or("", String::as_str);
        if kind.eq_ignore_ascii_case("Header") {
            // `Section,Header,Column,Column,…`: the section names and describes its own rows.
            let name = record.first().map_or("", String::as_str);
            if !name.is_empty() && !parsed.sections.iter().any(|seen| seen == name) {
                parsed.sections.push(name.to_owned());
            }
            header = Some(Header::sectioned(&record, name));
            continue;
        }
        if kind.eq_ignore_ascii_case("Data") {
            let name = record.first().map_or("", String::as_str);
            match &header {
                // A data row before any header: the statement is cut, and its columns unknown.
                None => parsed.unreadable += 1,
                Some(table) if table.covers(Some(name)) => {
                    read(&mut parsed, &mut reading, table, &record)
                }
                Some(_) => {}
            }
            continue;
        }
        if MARKERS
            .iter()
            .any(|marker| kind.eq_ignore_ascii_case(marker))
        {
            continue;
        }
        // No section name and no marker: the one-table shape, whose first row is the column names
        // and whose rows under them are that section's data.
        if is_columns_row(&record) {
            let table = Header::flat(&record);
            if let Some(name) = section_name(&table)
                && !parsed.sections.iter().any(|seen| seen == name)
            {
                parsed.sections.push(name.to_owned());
            }
            header = Some(table);
            continue;
        }
        // A row of the table in force that carries no marker: the one-table shape's data rows.
        if let Some(table) = header
            .as_ref()
            .filter(|table| table.covers(record.first().map(String::as_str)))
        {
            read(&mut parsed, &mut reading, table, &record);
        }
    }
    // A statement asked for lot-level detail lists every lot of a position and then the position's
    // own summary row: the summary is the holding, so the lots it adds up are not listed beside it.
    let summarised = reading.rows.iter().any(Read::is_summary);
    let mut options: Vec<SoldOption> = Vec::new();
    for read in std::mem::take(&mut reading.rows)
        .into_iter()
        .filter(|read| !summarised || read.is_summary())
    {
        match read.holding {
            Holding::Shares(position) => parsed.positions.push(position),
            Holding::Option(option) => options.push(option),
        }
    }
    // The sale that dates a short option is the one that opened the short the account still holds: a
    // buy closes a trade, it does not open one, and a contract sold twice is dated from its second
    // sale, not its first.
    match_sales(&mut options, &reading.options);
    // The positions list only what the account still holds, so the options it has closed are in the
    // fills alone: bands of their own, drawn faded, to where each ended.
    let (closed, unplaced) = closed_options(&reading.options, &options, reading.report_day);
    parsed.trades_skipped += unplaced;
    options.extend(closed);
    parsed.options = options;
    // The fills themselves are kept, not only the bands they make: the page lists what the account
    // bought and sold in the contracts beside the fills it made in the shares.
    parsed.option_fills = std::mem::take(&mut reading.options);
    // What the account was worth, from its own summary: the latest day the section states, for the
    // account the positions are held in.
    parsed.nav = latest_nav(std::mem::take(&mut reading.navs), parsed.account());
    // The Trades section is written grouped by ticker, not in time order: a reader that kept the
    // order it was given would put a May fill where the newest one goes. Sorting them by their
    // moment here gives every reader of the fills, shares and contracts alike, one timeline.
    parsed.trades.sort_by_key(|trade| trade.at_ms);
    parsed.option_fills.sort_by_key(|fill| fill.at_ms);
    parsed.bond_fills.sort_by_key(|fill| fill.at_ms);
    parsed
}

/// What the rows read so far add up to, beside the positions themselves: the account's option fills,
/// which band each one belongs to, and the day the statement was taken.
#[derive(Default)]
struct Reading {
    /// The positions rows, at the level of detail the statement gave them.
    rows: Vec<Read>,
    /// The Trades section's option fills, either side: an option's band is drawn from these, whether
    /// the account still holds it short or has closed it.
    options: Vec<Trade>,
    /// The day the statement was taken, counted from 1 January 1970: the positions rows' report date,
    /// which is what tells an option that expired from one whose close the statement does not hold.
    report_day: Option<i64>,
    /// The net asset value section's rows, one per report date: which of them the page states is
    /// decided once the whole statement is in, since the account they belong to is named by its
    /// positions, which the statement may write after the summary.
    navs: Vec<Nav>,
}

/// What a table's rows are, as far as this reader is concerned: positions are listed, fills are
/// drawn as arrows, the account's net asset value is stated, and every other section is left alone.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Table {
    Positions,
    Trades,
    Nav,
    #[default]
    Other,
}

/// The columns in force, and whether the rows under them are positions or fills.
struct Header {
    columns: HashMap<String, usize>,
    /// Where a row's fields start: after the section name and its marker in a sectioned statement,
    /// at the row's first field in the one-table shape.
    skip: usize,
    /// How many columns the table has, so a row that stops short of them is a cut statement.
    width: usize,
    /// The section these columns came from, as a sectioned statement writes it; `None` in the
    /// one-table shape, which names no section at all.
    section: Option<String>,
    /// What the rows are.
    table: Table,
}

impl Header {
    /// A sectioned statement's header row: its section name and `Header` marker, then the columns.
    fn sectioned(record: &[String], section: &str) -> Self {
        let mut header = Self::of(record, 2);
        header.section = Some(section.to_owned());
        header.table = match normalize(section).as_str() {
            POSITIONS_SECTION => Table::Positions,
            TRADES => Table::Trades,
            name if NAV_SECTIONS.contains(&name) => Table::Nav,
            _ => Table::Other,
        };
        header
    }

    /// The one-table shape's first row: the column names themselves, which are all there is to say
    /// which section they belong to.
    ///
    /// The net asset value table is asked about first: its `Total` is a column no positions or
    /// trades table has, and it lists no symbol where both of those do. A Trades table is asked
    /// about before positions, since it carries the symbol and the quantity a position does and is
    /// told apart by its own price and trade columns.
    fn flat(record: &[String]) -> Self {
        let mut header = Self::of(record, 0);
        header.table = if header.has_nav_columns() {
            Table::Nav
        } else if header.has_trade_columns() {
            Table::Trades
        } else if header.has_position_columns() {
            Table::Positions
        } else {
            Table::Other
        };
        header
    }

    fn of(record: &[String], skip: usize) -> Self {
        let names = record.get(skip..).unwrap_or_default();
        let columns = names
            .iter()
            .enumerate()
            .map(|(index, name)| (normalize(name), index))
            .collect();
        Self {
            columns,
            skip,
            width: names.len(),
            section: None,
            table: Table::Other,
        }
    }

    /// Whether a row led by `name` is one of this table's: another section's rows can arrive among
    /// these — a statement keeps each section's rows together only by convention — and they are not
    /// positions however much they look like them.
    fn covers(&self, name: Option<&str>) -> bool {
        match (&self.section, name) {
            (Some(section), Some(name)) => normalize(section) == normalize(name),
            (None, _) => true,
            (Some(_), None) => false,
        }
    }

    /// Where the column `key` is, under any of the names IBKR writes it as: a sectioned statement
    /// calls a holding `Position` where the one-table shape calls it `Quantity`, the asset class
    /// `Asset Category` where it says `AssetClass`, the currency `Currency` where it says
    /// `CurrencyPrimary`, the account `Account ID` where it says `ClientAccountID`, the fill price
    /// `TradePrice` where a trade table says `Price`, the side `Buy/Sell` where it says `Side`, what
    /// the account was worth `Total` where it says `NetAssetValue`, and the shares' share of it
    /// `Stock` where it says `Stocks`.
    fn index(&self, key: &str) -> Option<usize> {
        let names: &[&str] = match key {
            "position" => &["position", "quantity"],
            "assetcategory" => &["assetcategory", "assetclass"],
            "currency" => &["currency", "currencyprimary"],
            "accountid" => &["accountid", "clientaccountid"],
            "price" => &["tradeprice", "price"],
            "buysell" => &["buysell", "side"],
            "nav" => &["total", "netassetvalue", "nav"],
            "stock" => &["stock", "stocks"],
            other => return self.columns.get(other).copied(),
        };
        names
            .iter()
            .find_map(|name| self.columns.get(*name).copied())
    }

    /// Whether these columns are the account's net asset value: the total it was worth, and no
    /// symbol. A positions and a trades table both list a symbol and neither carries a total, so a
    /// row of `Total`, `Cash` and `Stock` is the summary and not a holding.
    fn has_nav_columns(&self) -> bool {
        self.index("nav").is_some() && self.index("symbol").is_none()
    }

    /// Whether these columns are a holding's: a symbol and how much of it is held, plus one of the
    /// columns only a positions table has — a statement can ask for too few of them to chart a row,
    /// and then every row says why instead of the whole section going unrecognised.
    fn has_position_columns(&self) -> bool {
        let held = ["symbol", "position"]
            .iter()
            .all(|key| self.index(key).is_some());
        held && ["reportdate", "costbasisprice", "markprice", "positionvalue"]
            .iter()
            .any(|key| self.index(key).is_some())
    }

    /// Whether these columns are a fill's: a market and the price it traded at, plus one of the
    /// columns only a trades table has. A trades table also names a quantity and a report date,
    /// which is why it is asked about before [`Self::has_position_columns`].
    fn has_trade_columns(&self) -> bool {
        ["symbol", "price"]
            .iter()
            .all(|key| self.index(key).is_some())
            && [
                "tradeid",
                "buysell",
                "datetime",
                "tradedate",
                "levelofdetail",
            ]
            .iter()
            .any(|key| self.index(key).is_some())
    }
}

/// Whether a record is a row of column names rather than a row of values: a statement of one
/// section writes no section name, so its column names are told apart by being names this reader
/// knows — three of them at least, which is the least a position is read from, and more than a row
/// of values ever holds.
fn is_columns_row(record: &[String]) -> bool {
    record
        .iter()
        .filter(|cell| COLUMN_NAMES.contains(&normalize(cell).as_str()))
        .count()
        >= 3
}

/// What a table of the one-table shape is, since it writes no section name: its columns are all
/// there is to name it by, and only the sections this app knows are named.
fn section_name(header: &Header) -> Option<&'static str> {
    match header.table {
        Table::Positions => Some("Open Positions"),
        Table::Trades => Some("Trades"),
        Table::Nav => Some("Equity Summary in Base"),
        Table::Other => None,
    }
}

/// One row read as a position, with the level of detail the statement gave it.
struct Read {
    /// `SUMMARY` for a holding, `LOT` for one of the lots it is made of, `""` when the statement
    /// does not say.
    level: String,
    holding: Holding,
}

/// What a positions row turned out to be: a holding of shares, or an option the account sold.
enum Holding {
    Shares(Position),
    Option(SoldOption),
}

impl Read {
    fn is_summary(&self) -> bool {
        self.level.eq_ignore_ascii_case("SUMMARY")
    }
}

/// Reads one data row of the table in force: a position into the list, a fill into the arrows, an
/// option's fill into what a band of it is drawn from, and a row of any other section left alone.
fn read(parsed: &mut ParsedPositions, reading: &mut Reading, header: &Header, record: &[String]) {
    if record.len() < header.skip + header.width {
        // A row that stops short of the header that describes it: the statement is cut.
        parsed.unreadable += 1;
        return;
    }
    match header.table {
        Table::Positions => {
            // The day the account's holdings were read at, which is what a closed option's expiry is
            // judged against. Read before the row is judged: a row that is no holding still dates
            // the statement.
            reading.report_day = reading
                .report_day
                .or_else(|| date(field(header, record, "reportdate")).map(|at| at / DAY_MS));
            match position(header, record) {
                Ok(read) => reading.rows.push(read),
                Err(skipped) => parsed.skipped.push(skipped),
            }
        }
        Table::Trades => {
            let Some(trade) = trade(header, record) else {
                parsed.trades_skipped += 1;
                return;
            };
            if trade.category.is_option() {
                // An option's fill is not an arrow at a premium on a chart of the shares: what it
                // dates or closes is the band its strike is drawn with. `closed_options` reads the
                // fills into bands once the whole statement is in, and counts the ones that make
                // neither.
                reading.options.push(trade);
            } else if trade.category.is_stock() {
                parsed.trades.push(trade);
            } else if trade.category.is_bond() {
                // A bond has no chart to draw an arrow on, and its price is a percentage of its face
                // value rather than a share's price: the page lists its fills in a table of their
                // own, so a bond fill is neither drawn nor counted as one that has no line.
                parsed.bond_fills.push(trade);
            } else {
                parsed.trades_skipped += 1;
            }
        }
        Table::Nav => {
            if let Some(nav) = net_asset_value(header, record) {
                reading.navs.push(nav);
            }
        }
        Table::Other => {}
    }
}

/// One row of the net asset value section, or `None` for a row whose total the statement does not
/// carry: a summary of nothing is not a figure to state, and the section is asked for by name, so a
/// query that leaves the column out says so rather than counting its rows as cut.
fn net_asset_value(header: &Header, record: &[String]) -> Option<Nav> {
    Some(Nav {
        account: field(header, record, "accountid").to_owned(),
        currency: field(header, record, "currency").to_owned(),
        total: number(field(header, record, "nav"))?,
        cash: number(field(header, record, "cash")),
        stocks: number(field(header, record, "stock")),
        options: number(field(header, record, "options")),
        bonds: number(field(header, record, "bonds")),
        report_date: date(field(header, record, "reportdate")),
    })
}

/// The net asset value the page states: the section lists a row per report date, so the latest one
/// wins, and a statement carrying several accounts is read for the one its positions are held in. A
/// row with no report date cannot be the latest of anything, so a dated row beats it.
fn latest_nav(navs: Vec<Nav>, account: Option<&str>) -> Option<Nav> {
    let mut navs = navs;
    if let Some(known) = account.filter(|known| !known.is_empty())
        && navs.iter().any(|nav| nav.account == known)
    {
        navs.retain(|nav| nav.account == known);
    }
    // Ties go to the row written last, which is the statement's own order.
    navs.into_iter().max_by_key(|nav| nav.report_date)
}

/// One position, or the row's reason for not being one.
fn position(header: &Header, record: &[String]) -> Result<Read, Skipped> {
    let symbol = field(header, record, "symbol").to_owned();
    let category = AssetCategory::of(field(header, record, "assetcategory"));
    if symbol.is_empty() {
        return Err(Skipped {
            symbol,
            category,
            reason: SkipReason::NoSymbol,
        });
    }
    let level = field(header, record, "levelofdetail").to_owned();
    if category.is_option() {
        return option(header, record, symbol, category).map(|option| Read {
            level,
            holding: Holding::Option(option),
        });
    }
    if !category.is_stock() {
        return Err(Skipped {
            symbol,
            category,
            reason: SkipReason::NotAChartable,
        });
    }
    // A position of nothing is a lot the statement keeps after it closed.
    let Some(quantity) = number(field(header, record, "position")).filter(|held| *held != 0.0)
    else {
        return Err(Skipped {
            symbol,
            category,
            reason: SkipReason::NoQuantity,
        });
    };
    // A line with no price to draw it at would sit at zero: the statement has no basis for it.
    let Some(cost_basis_price) =
        number(field(header, record, "costbasisprice")).filter(|price| *price > 0.0)
    else {
        return Err(Skipped {
            symbol,
            category,
            reason: SkipReason::NoCostBasis,
        });
    };
    Ok(Read {
        level,
        holding: Holding::Shares(Position {
            account: field(header, record, "accountid").to_owned(),
            conid: field(header, record, "conid").parse().ok(),
            symbol,
            description: field(header, record, "description").to_owned(),
            category,
            listing_exchange: field(header, record, "listingexchange").to_owned(),
            currency: field(header, record, "currency").to_owned(),
            quantity,
            cost_basis_price,
            cost_basis_money: number(field(header, record, "costbasismoney")),
            mark_price: number(field(header, record, "markprice")),
            position_value: number(field(header, record, "positionvalue")),
            report_date: date(field(header, record, "reportdate")),
        }),
    })
}

/// One option the account sold, or the row's reason for not being one: an option held long draws no
/// band — its premium is not a level the shares have to reach — and a row whose expiry and strike
/// the statement does not carry has no place on its underlying's chart either.
fn option(
    header: &Header,
    record: &[String],
    symbol: String,
    category: AssetCategory,
) -> Result<SoldOption, Skipped> {
    let skipped = |reason| Skipped {
        symbol: symbol.clone(),
        category: category.clone(),
        reason,
    };
    let Some(quantity) = number(field(header, record, "position")).filter(|held| *held != 0.0)
    else {
        return Err(skipped(SkipReason::NoQuantity));
    };
    if quantity > 0.0 {
        return Err(skipped(SkipReason::NotAChartable));
    }
    let Some(contract) = contract(header, record, &symbol) else {
        return Err(skipped(SkipReason::NoContract));
    };
    // What a share of the short was sold for, fees included: the statement's basis for it, and the
    // distance the shares have to cover for the premium to be earned.
    let Some(premium) = number(field(header, record, "costbasisprice"))
        .map(f64::abs)
        .filter(|premium| *premium > 0.0)
    else {
        return Err(skipped(SkipReason::NoCostBasis));
    };
    Ok(SoldOption {
        underlying: contract.underlying,
        conid: field(header, record, "conid").parse().ok(),
        symbol,
        right: contract.right,
        strike: contract.strike,
        expiry_ms: session::at_local(contract.expiry_day, session::OPEN_MS),
        contracts: quantity.abs(),
        premium,
        currency: field(header, record, "currency").to_owned(),
        sold_at_ms: None,
        // A row of the positions section is an option the account still holds short.
        closed_at_ms: None,
        // Nothing has been paid back for a short the account still holds.
        bought_back: None,
    })
}

/// The contract a row names: the parts its symbol carries, or — for a statement asked for the fields
/// instead — the underlying, the strike, the right and the expiry in columns of their own. `None`
/// when neither says where the option sits on its underlying.
fn contract(header: &Header, record: &[String], symbol: &str) -> Option<Contract> {
    if let Some(contract) = parse_occ(symbol) {
        return Some(contract);
    }
    let underlying = field(header, record, "underlyingsymbol");
    if underlying.is_empty() {
        return None;
    }
    let expiry_day = date(field(header, record, "expiry"))? / DAY_MS;
    Some(Contract {
        underlying: underlying.to_owned(),
        expiry_day,
        right: OptionRight::of(field(header, record, "putcall"))?,
        strike: number(field(header, record, "strike")).filter(|strike| *strike > 0.0)?,
    })
}

/// One fill, or `None` for a row that cannot be placed: one with no price, no size or no moment.
///
/// A statement asked for lot-level detail reports closed lots instead of fills: each row names the
/// side that closed the lot, and its price and moment are the lot's entry, so the side is turned
/// round and the row is read as the buy or the sell it opened.
///
/// Nothing here says which market the fill can be drawn on: a share's is an arrow on its chart, an
/// option's opening sale dates the band its strike is drawn with, and anything else is counted.
fn trade(header: &Header, record: &[String]) -> Option<Trade> {
    let symbol = field(header, record, "symbol").to_owned();
    let category = AssetCategory::of(field(header, record, "assetcategory"));
    if symbol.is_empty() {
        return None;
    }
    // Never the lot's cost basis: an arrow sits at what the fill was made at, fees excluded.
    let price = number(field(header, record, "price")).filter(|price| *price > 0.0)?;
    let quantity = number(field(header, record, "quantity")).filter(|held| *held != 0.0)?;
    let side = match field(header, record, "buysell") {
        text if text.eq_ignore_ascii_case("BUY") => TradeSide::Buy,
        text if text.eq_ignore_ascii_case("SELL") => TradeSide::Sell,
        // A statement that leaves the side out signs the quantity instead.
        _ if quantity < 0.0 => TradeSide::Sell,
        _ => TradeSide::Buy,
    };
    let closed_lot = field(header, record, "levelofdetail").eq_ignore_ascii_case("CLOSED_LOT");
    let (side, at_ms) = if closed_lot {
        let opened = match side {
            TradeSide::Buy => TradeSide::Sell,
            TradeSide::Sell => TradeSide::Buy,
        };
        (opened, instant(field(header, record, "opendatetime"))?)
    } else {
        (side, traded_at(header, record)?)
    };
    Some(Trade {
        account: field(header, record, "accountid").to_owned(),
        conid: field(header, record, "conid").parse().ok(),
        symbol,
        category,
        currency: field(header, record, "currency").to_owned(),
        side,
        quantity: quantity.abs(),
        price,
        at_ms,
    })
}

/// The moment a fill's row names: IBKR's `DateTime` (`20261021;095643`) in an executions query, or
/// a date and a time in columns of their own.
fn traded_at(header: &Header, record: &[String]) -> Option<i64> {
    let datetime = field(header, record, "datetime");
    if !datetime.is_empty() {
        return instant(datetime);
    }
    let (date, clock) = (
        field(header, record, "tradedate"),
        field(header, record, "tradetime"),
    );
    instant(&format!("{date};{clock}"))
}

/// The instant a statement date names, in New York time: `20261021;095643`, or a bare `20261021`
/// at the session's open — which is what a lot the statement dates only has to go on. `None` for
/// text this app cannot read.
fn instant(text: &str) -> Option<i64> {
    let (date, clock) = match text.split_once(';') {
        Some((date, clock)) => (date, Some(clock)),
        None => (text, None),
    };
    // A statement may write the date with its dashes (`2026-10-21`) or without (`20261021`).
    let date: String = date.trim().chars().filter(|c| c.is_ascii_digit()).collect();
    if date.len() != 8 {
        return None;
    }
    let day = days_from_civil(
        date[..4].parse().ok()?,
        date[4..6].parse().ok()?,
        date[6..].parse().ok()?,
    );
    let clock = clock.map(str::trim).unwrap_or_default();
    let ms_of_day = if clock.len() == 6 {
        let part = |from: usize| clock[from..from + 2].parse::<i64>().ok();
        part(0)? * HOUR_MS + part(2)? * MINUTE_MS + part(4)? * SECOND_MS
    } else {
        session::OPEN_MS
    };
    Some(session::at_local(day, ms_of_day))
}

/// The text of `key`'s column, or `""` when the statement does not carry that column at all: an
/// absent column reads as empty, never as another column's value.
fn field<'a>(header: &Header, record: &'a [String], key: &str) -> &'a str {
    header
        .index(key)
        .and_then(|index| record.get(header.skip + index))
        .map_or("", |text| text.trim())
}

/// A statement number. Empty, `-` and `--` are the statement saying it has none; thousands
/// separators and spaces (which a quoted cell can carry) are dropped.
fn number(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() || text == "-" || text == "--" {
        return None;
    }
    let cleaned: String = text
        .chars()
        .filter(|character| !matches!(character, ',' | ' '))
        .collect();
    cleaned.parse().ok()
}

/// A statement date, as IBKR writes it: `2026-11-30` or `20261130`, either way midnight UTC. A
/// report date this app cannot read is no date, never the current day: a stale snapshot must not
/// look fresh.
fn date(text: &str) -> Option<i64> {
    let text = text.trim();
    let iso = if text.len() == 8 && text.chars().all(|character| character.is_ascii_digit()) {
        format!("{}-{}-{}T00:00:00Z", &text[..4], &text[4..6], &text[6..])
    } else if text.len() == 10 && text.as_bytes()[4] == b'-' {
        format!("{text}T00:00:00Z")
    } else {
        return None;
    };
    parse_iso8601(&iso)
}
