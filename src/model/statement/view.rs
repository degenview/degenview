//! A view over a statement section: which rows to read, which columns to draw, and how each
//! column reads its cell. The built-in Broker tables are the first views; a later editor writes
//! more of them.
//!
//! Pure: no words for a person and no drawing. The app supplies the titles and formats the values.

use crate::model::statement::columns::column_key;
use degenview_broker_core::ibkr::flex;
use degenview_broker_core::{Cell, Section, TradeSide};

/// One column of a view: what its header says and how its cell is read.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewColumn {
    pub title: String,
    pub spec: CellSpec,
}

/// How one cell of a view is read from a section's row.
#[derive(Clone, Debug, PartialEq)]
pub enum CellSpec {
    Text(ColumnRef),
    /// A signed size: a position's shares, where a short is negative.
    Count(ColumnRef),
    /// An unsigned size: a fill's shares, where the side already carries the sign.
    Size(ColumnRef),
    Price {
        value: ColumnRef,
        currency: ColumnRef,
    },
    Money {
        value: ValueExpr,
        currency: ColumnRef,
    },
    /// The moment of a fill: `DateTime`, or `OpenDateTime` for a closed lot, in the statement's
    /// New York time.
    Moment,
    /// The side of a fill: `Buy/Sell`, or the quantity's sign when the statement leaves the side
    /// out; a closed lot is read as the fill that opened it.
    Side,
    /// An option's contract, named from its symbol.
    Contract,
    /// A bond's price, quoted as a percentage of its face value.
    Percent(ColumnRef),
}

impl CellSpec {
    /// The cell's text for a text column; `None` for a column that is not text.
    pub fn text<'a>(&self, section: &'a Section, row: usize) -> Option<&'a str> {
        match self {
            Self::Text(column) => Some(text(section, row, *column)),
            _ => None,
        }
    }

    /// The cell's number, or `None` when the row does not carry one. A price and a sum of money
    /// read their value; a count reads its column; a text column has no number.
    pub fn number(&self, section: &Section, row: usize) -> Option<f64> {
        match self {
            Self::Text(_) | Self::Moment | Self::Side | Self::Contract => None,
            Self::Count(column) => number(section, row, *column),
            Self::Size(column) => number(section, row, *column).map(f64::abs),
            Self::Price { value, .. } | Self::Percent(value) => number(section, row, *value),
            Self::Money { value, .. } => value.eval(section, row),
        }
    }

    /// The symbol an option's contract is read from, for a [`Self::Contract`] column.
    pub fn contract<'a>(&self, section: &'a Section, row: usize) -> Option<&'a str> {
        matches!(self, Self::Contract).then(|| text(section, row, SYMBOL))
    }

    /// The fill's moment for a [`Self::Moment`] column, in UTC milliseconds.
    pub fn moment(&self, section: &Section, row: usize) -> Option<i64> {
        matches!(self, Self::Moment)
            .then(|| trade_moment(section, row))
            .flatten()
    }

    /// The fill's side for a [`Self::Side`] column.
    pub fn side(&self, section: &Section, row: usize) -> Option<TradeSide> {
        matches!(self, Self::Side)
            .then(|| trade_side(section, row))
            .flatten()
    }

    /// The currency a price or a sum of money is written in, or `""` for the other kinds.
    pub fn currency<'a>(&self, section: &'a Section, row: usize) -> &'a str {
        match self {
            Self::Price { currency, .. } | Self::Money { currency, .. } => {
                text(section, row, *currency)
            }
            _ => "",
        }
    }
}

/// A value a column computes from a row: a column's number, or a difference or product of two.
#[derive(Clone, Debug, PartialEq)]
pub enum ValueExpr {
    Column(ColumnRef),
    Sub(Box<ValueExpr>, Box<ValueExpr>),
    Mul(Box<ValueExpr>, Box<ValueExpr>),
}

impl ValueExpr {
    pub fn eval(&self, section: &Section, row: usize) -> Option<f64> {
        match self {
            Self::Column(column) => number(section, row, *column),
            Self::Sub(left, right) => Some(left.eval(section, row)? - right.eval(section, row)?),
            Self::Mul(left, right) => Some(left.eval(section, row)? * right.eval(section, row)?),
        }
    }
}

/// The names a column is found by. IBKR writes a field under more than one name (`Quantity` and
/// `Position`), and the lookup ignores case, spaces and punctuation, so `CostBasisPrice` finds
/// `Cost Basis Price` too.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ColumnRef {
    One(&'static str),
    Any(&'static [&'static str]),
}

impl ColumnRef {
    pub const fn one(name: &'static str) -> Self {
        Self::One(name)
    }

    fn index(self, section: &Section) -> Option<usize> {
        section.columns.iter().position(|column| {
            let key = column_key(column);
            match self {
                Self::One(name) => column_key(name) == key,
                Self::Any(names) => names.iter().any(|name| column_key(name) == key),
            }
        })
    }
}

/// Which rows of a section a view reads.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RowFilter {
    #[default]
    All,
    /// The shares the account holds: a stock with a symbol, a non-zero quantity and a cost basis
    /// above nothing. It is what the Positions table has always listed.
    SharesHeld,
    /// The shares the account traded: a stock fill with a symbol, a price, a size and a moment.
    /// Option, bond and currency fills are the tables of their own.
    StockFills,
    /// The option contracts the account traded.
    OptionFills,
    /// The bonds the account traded.
    BondFills,
}

impl RowFilter {
    fn matches(self, section: &Section, row: usize, has_summary: bool) -> bool {
        match self {
            Self::All => true,
            Self::StockFills => fill(section, row, "STK"),
            Self::OptionFills => fill(section, row, "OPT"),
            Self::BondFills => fill(section, row, "BOND"),
            Self::SharesHeld => {
                let category = text(section, row, ASSET_CLASS);
                let summary = text(section, row, LEVEL_OF_DETAIL);
                category.eq_ignore_ascii_case("STK")
                    && !text(section, row, SYMBOL).trim().is_empty()
                    && (!has_summary || summary.eq_ignore_ascii_case("SUMMARY"))
                    && number(section, row, QUANTITY).is_some_and(|quantity| quantity != 0.0)
                    && number(section, row, COST_BASIS_PRICE).is_some_and(|price| price > 0.0)
            }
        }
    }
}

/// How a view orders the rows it reads.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Sort {
    #[default]
    None,
    /// The statement writes its Trades section grouped by ticker, not by time: the fills table
    /// reads newest first.
    NewestFirst,
}

/// One statement table: its section, the rows it reads, their order and its columns.
#[derive(Clone, Debug, PartialEq)]
pub struct StatementView {
    pub section: String,
    pub filter: RowFilter,
    pub sort: Sort,
    pub columns: Vec<ViewColumn>,
}

impl StatementView {
    /// The row indices of `section` this view reads, filtered and ordered.
    pub fn rows(&self, section: &Section) -> Vec<usize> {
        let has_summary = (0..section.rows.len())
            .any(|row| text(section, row, LEVEL_OF_DETAIL).eq_ignore_ascii_case("SUMMARY"));
        let mut rows: Vec<usize> = (0..section.rows.len())
            .filter(|row| self.filter.matches(section, *row, has_summary))
            .collect();
        if self.sort == Sort::NewestFirst {
            rows.sort_by_key(|row| {
                std::cmp::Reverse(trade_moment(section, *row).unwrap_or(i64::MIN))
            });
        }
        rows
    }
}

pub const ASSET_CLASS: ColumnRef = ColumnRef::Any(&["AssetClass", "AssetCategory"]);
pub const SYMBOL: ColumnRef = ColumnRef::One("Symbol");
pub const QUANTITY: ColumnRef = ColumnRef::Any(&["Quantity", "Position"]);
pub const COST_BASIS_PRICE: ColumnRef = ColumnRef::One("CostBasisPrice");
pub const MARK_PRICE: ColumnRef = ColumnRef::One("MarkPrice");
pub const CURRENCY: ColumnRef = ColumnRef::Any(&["CurrencyPrimary", "Currency"]);
pub const LEVEL_OF_DETAIL: ColumnRef = ColumnRef::One("LevelOfDetail");
pub const TRADE_PRICE: ColumnRef = ColumnRef::One("TradePrice");
pub const BUY_SELL: ColumnRef = ColumnRef::Any(&["Buy/Sell", "Side"]);
pub const DATETIME: ColumnRef = ColumnRef::One("DateTime");
pub const OPEN_DATETIME: ColumnRef = ColumnRef::One("OpenDateTime");
pub const TRADE_DATE: ColumnRef = ColumnRef::One("TradeDate");
pub const TRADE_TIME: ColumnRef = ColumnRef::One("TradeTime");

/// Whether a row is a fill of `category` that the tables can place: a market, a price, a size, a
/// moment and a side.
fn fill(section: &Section, row: usize, category: &str) -> bool {
    text(section, row, ASSET_CLASS).eq_ignore_ascii_case(category)
        && !text(section, row, SYMBOL).trim().is_empty()
        && number(section, row, TRADE_PRICE).is_some_and(|price| price > 0.0)
        && number(section, row, QUANTITY).is_some_and(|quantity| quantity != 0.0)
        && trade_moment(section, row).is_some()
        && trade_side(section, row).is_some()
}

/// The moment a fill's row names, in UTC milliseconds: `DateTime`, or `OpenDateTime` for a closed
/// lot. A statement that writes a date and a time in columns of their own reads the same.
fn trade_moment(section: &Section, row: usize) -> Option<i64> {
    if text(section, row, LEVEL_OF_DETAIL).eq_ignore_ascii_case("CLOSED_LOT") {
        return flex::parse_instant(text(section, row, OPEN_DATETIME));
    }
    let datetime = text(section, row, DATETIME);
    if !datetime.is_empty() {
        return flex::parse_instant(datetime);
    }
    let date = text(section, row, TRADE_DATE);
    (!date.is_empty())
        .then(|| flex::parse_instant(&format!("{date};{}", text(section, row, TRADE_TIME))))
        .flatten()
}

/// The side of a fill: `Buy/Sell`, or the quantity's sign when the statement leaves the side out.
/// A closed lot names the side that closed it, so it reads as the fill that opened it.
fn trade_side(section: &Section, row: usize) -> Option<TradeSide> {
    let quantity = number(section, row, QUANTITY)?;
    let side = match text(section, row, BUY_SELL) {
        text if text.eq_ignore_ascii_case("BUY") => TradeSide::Buy,
        text if text.eq_ignore_ascii_case("SELL") => TradeSide::Sell,
        _ if quantity < 0.0 => TradeSide::Sell,
        _ => TradeSide::Buy,
    };
    if text(section, row, LEVEL_OF_DETAIL).eq_ignore_ascii_case("CLOSED_LOT") {
        return Some(match side {
            TradeSide::Buy => TradeSide::Sell,
            TradeSide::Sell => TradeSide::Buy,
        });
    }
    Some(side)
}

/// The number in `column`'s cell: empty, `-` and `--` are the statement saying it has none, and
/// thousands separators and spaces are dropped the way the typed reader drops them.
fn number(section: &Section, row: usize, column: ColumnRef) -> Option<f64> {
    let text = text(section, row, column).trim();
    if text.is_empty() || text == "-" || text == "--" {
        return None;
    }
    text.chars()
        .filter(|character| !matches!(character, ',' | ' '))
        .collect::<String>()
        .parse()
        .ok()
}

fn text<'a>(section: &'a Section, row: usize, column: ColumnRef) -> &'a str {
    column
        .index(section)
        .and_then(|index| section.rows.get(row)?.get(index))
        .map_or("", Cell::text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_broker_core::Cell;

    fn positions() -> Section {
        Section {
            name: "Open Positions".to_owned(),
            columns: vec![
                "AssetClass".to_owned(),
                "Symbol".to_owned(),
                "Description".to_owned(),
                "Quantity".to_owned(),
                "CurrencyPrimary".to_owned(),
                "MarkPrice".to_owned(),
                "Cost Basis Price".to_owned(),
            ],
            rows: vec![
                vec![
                    Cell::Text("STK".to_owned()),
                    Cell::Text("AAPL".to_owned()),
                    Cell::Text("Apple Inc".to_owned()),
                    Cell::Text("100".to_owned()),
                    Cell::Text("USD".to_owned()),
                    Cell::Text("190.5".to_owned()),
                    Cell::Text("171.25".to_owned()),
                ],
                vec![
                    Cell::Text("STK".to_owned()),
                    Cell::Text("MSFT".to_owned()),
                    Cell::Text("Microsoft".to_owned()),
                    Cell::Text("0".to_owned()),
                    Cell::Text("USD".to_owned()),
                    Cell::Text("420".to_owned()),
                    Cell::Text("400".to_owned()),
                ],
                vec![
                    Cell::Text("OPT".to_owned()),
                    Cell::Text("AAPL  270115C00200000".to_owned()),
                    Cell::Text("Apple call".to_owned()),
                    Cell::Text("-2".to_owned()),
                    Cell::Text("USD".to_owned()),
                    Cell::Text("6.2".to_owned()),
                    Cell::Text("5.1".to_owned()),
                ],
                vec![
                    Cell::Text("CASH".to_owned()),
                    Cell::Text("EUR.USD".to_owned()),
                    Cell::Text("Euro".to_owned()),
                    Cell::Text("1000".to_owned()),
                    Cell::Text("USD".to_owned()),
                    Cell::Text("1.08".to_owned()),
                    Cell::Text("1.07".to_owned()),
                ],
            ],
        }
    }

    fn view() -> StatementView {
        StatementView {
            section: "Open Positions".to_owned(),
            filter: RowFilter::SharesHeld,
            sort: Sort::None,
            columns: vec![
                ViewColumn {
                    title: "Ticker".to_owned(),
                    spec: CellSpec::Text(ColumnRef::one("Symbol")),
                },
                ViewColumn {
                    title: "Name".to_owned(),
                    spec: CellSpec::Text(ColumnRef::one("Description")),
                },
                ViewColumn {
                    title: "Shares".to_owned(),
                    spec: CellSpec::Count(ColumnRef::Any(&["Quantity", "Position"])),
                },
                ViewColumn {
                    title: "Cost basis".to_owned(),
                    spec: CellSpec::Price {
                        value: ColumnRef::one("CostBasisPrice"),
                        currency: ColumnRef::Any(&["CurrencyPrimary", "Currency"]),
                    },
                },
                ViewColumn {
                    title: "Unrealized".to_owned(),
                    spec: CellSpec::Money {
                        value: ValueExpr::Mul(
                            Box::new(ValueExpr::Sub(
                                Box::new(ValueExpr::Column(ColumnRef::one("MarkPrice"))),
                                Box::new(ValueExpr::Column(ColumnRef::one("CostBasisPrice"))),
                            )),
                            Box::new(ValueExpr::Column(ColumnRef::Any(&["Quantity", "Position"]))),
                        ),
                        currency: ColumnRef::Any(&["CurrencyPrimary", "Currency"]),
                    },
                },
            ],
        }
    }

    #[test]
    fn the_shares_filter_reads_only_held_stocks() {
        let section = positions();
        let rows = view().rows(&section);
        assert_eq!(rows, vec![0]);
    }

    #[test]
    fn the_columns_read_the_delivery_under_its_other_spellings() {
        let section = positions();
        let view = view();
        let row = 0;
        assert_eq!(view.columns[0].spec.text(&section, row), Some("AAPL"));
        assert_eq!(view.columns[1].spec.text(&section, row), Some("Apple Inc"));
        assert_eq!(view.columns[2].spec.number(&section, row), Some(100.0));
        assert_eq!(
            view.columns[3].spec.number(&section, row),
            Some(171.25),
            "Cost Basis Price found for CostBasisPrice"
        );
        assert_eq!(view.columns[3].spec.currency(&section, row), "USD");
        assert_eq!(
            view.columns[4].spec.number(&section, row),
            Some((190.5 - 171.25) * 100.0)
        );
    }

    #[test]
    fn a_lot_is_not_listed_beside_the_summary_that_adds_it_up() {
        let section = Section {
            name: "Open Positions".to_owned(),
            columns: vec![
                "AssetClass".to_owned(),
                "Symbol".to_owned(),
                "Quantity".to_owned(),
                "CostBasisPrice".to_owned(),
                "LevelOfDetail".to_owned(),
            ],
            rows: vec![
                vec![
                    Cell::Text("STK".to_owned()),
                    Cell::Text("AAPL".to_owned()),
                    Cell::Text("40".to_owned()),
                    Cell::Text("200".to_owned()),
                    Cell::Text("LOT".to_owned()),
                ],
                vec![
                    Cell::Text("STK".to_owned()),
                    Cell::Text("AAPL".to_owned()),
                    Cell::Text("60".to_owned()),
                    Cell::Text("200".to_owned()),
                    Cell::Text("LOT".to_owned()),
                ],
                vec![
                    Cell::Text("STK".to_owned()),
                    Cell::Text("AAPL".to_owned()),
                    Cell::Text("100".to_owned()),
                    Cell::Text("200".to_owned()),
                    Cell::Text("SUMMARY".to_owned()),
                ],
            ],
        };
        assert_eq!(view().rows(&section), vec![2]);
    }

    fn trades() -> Section {
        Section {
            name: "Trades".to_owned(),
            columns: vec![
                "AssetClass".to_owned(),
                "Symbol".to_owned(),
                "Quantity".to_owned(),
                "TradePrice".to_owned(),
                "Buy/Sell".to_owned(),
                "DateTime".to_owned(),
                "OpenDateTime".to_owned(),
                "CurrencyPrimary".to_owned(),
                "LevelOfDetail".to_owned(),
            ],
            rows: vec![
                vec![
                    Cell::Text("STK".to_owned()),
                    Cell::Text("AAPL".to_owned()),
                    Cell::Text("10".to_owned()),
                    Cell::Text("100".to_owned()),
                    Cell::Text("BUY".to_owned()),
                    Cell::Text("20260203;132255".to_owned()),
                    Cell::Empty,
                    Cell::Text("USD".to_owned()),
                    Cell::Text("EXECUTION".to_owned()),
                ],
                vec![
                    Cell::Text("STK".to_owned()),
                    Cell::Text("AAPL".to_owned()),
                    Cell::Text("-4".to_owned()),
                    Cell::Text("120".to_owned()),
                    Cell::Text("SELL".to_owned()),
                    Cell::Text("20260508;094554".to_owned()),
                    Cell::Empty,
                    Cell::Text("USD".to_owned()),
                    Cell::Text("EXECUTION".to_owned()),
                ],
                vec![
                    Cell::Text("STK".to_owned()),
                    Cell::Text("MSFT".to_owned()),
                    Cell::Text("1".to_owned()),
                    Cell::Text("400".to_owned()),
                    Cell::Text("BUY".to_owned()),
                    Cell::Text("20260306;153719".to_owned()),
                    Cell::Empty,
                    Cell::Text("USD".to_owned()),
                    Cell::Text("EXECUTION".to_owned()),
                ],
                vec![
                    Cell::Text("OPT".to_owned()),
                    Cell::Text("AAPL  260116C00200000".to_owned()),
                    Cell::Text("1".to_owned()),
                    Cell::Text("4.2".to_owned()),
                    Cell::Text("BUY".to_owned()),
                    Cell::Text("20260203;140000".to_owned()),
                    Cell::Empty,
                    Cell::Text("USD".to_owned()),
                    Cell::Text("EXECUTION".to_owned()),
                ],
                vec![
                    Cell::Text("STK".to_owned()),
                    Cell::Text("HIMS".to_owned()),
                    Cell::Text("-100".to_owned()),
                    Cell::Text("16.0019".to_owned()),
                    Cell::Text("SELL".to_owned()),
                    Cell::Empty,
                    Cell::Text("20260210;142000".to_owned()),
                    Cell::Text("USD".to_owned()),
                    Cell::Text("CLOSED_LOT".to_owned()),
                ],
            ],
        }
    }

    fn trades_view() -> StatementView {
        StatementView {
            section: "Trades".to_owned(),
            filter: RowFilter::StockFills,
            sort: Sort::NewestFirst,
            columns: vec![
                ViewColumn {
                    title: "When".to_owned(),
                    spec: CellSpec::Moment,
                },
                ViewColumn {
                    title: "Ticker".to_owned(),
                    spec: CellSpec::Text(SYMBOL),
                },
                ViewColumn {
                    title: "Side".to_owned(),
                    spec: CellSpec::Side,
                },
                ViewColumn {
                    title: "Shares".to_owned(),
                    spec: CellSpec::Size(QUANTITY),
                },
                ViewColumn {
                    title: "Price".to_owned(),
                    spec: CellSpec::Price {
                        value: TRADE_PRICE,
                        currency: CURRENCY,
                    },
                },
            ],
        }
    }

    #[test]
    fn the_stock_fills_read_newest_first_and_skip_other_assets() {
        let section = trades();
        let view = trades_view();
        let rows = view.rows(&section);
        let tickers: Vec<&str> = rows
            .iter()
            .map(|row| view.columns[1].spec.text(&section, *row).unwrap())
            .collect();
        assert_eq!(tickers, vec!["AAPL", "MSFT", "HIMS", "AAPL"]);
        assert_eq!(
            view.columns[2].spec.side(&section, rows[0]),
            Some(TradeSide::Sell)
        );
        assert_eq!(
            view.columns[2].spec.side(&section, rows[2]),
            Some(TradeSide::Buy)
        );
        assert_eq!(view.columns[3].spec.number(&section, rows[0]), Some(4.0));
        assert_eq!(view.columns[4].spec.number(&section, rows[0]), Some(120.0));
        assert!(view.columns[0].spec.moment(&section, rows[0]).is_some());
    }

    #[test]
    fn a_closed_lot_reads_its_open_moment_and_the_fill_that_opened_it() {
        let section = trades();
        let view = trades_view();
        let rows = view.rows(&section);
        let hims = rows[2];
        assert_eq!(
            view.columns[0].spec.moment(&section, hims),
            flex::parse_instant("20260210;142000")
        );
        assert_eq!(
            view.columns[2].spec.side(&section, hims),
            Some(TradeSide::Buy)
        );
    }

    #[test]
    fn a_stock_row_without_a_moment_is_not_a_fill() {
        let mut section = trades();
        section.rows[0][5] = Cell::Empty;
        assert!(!trades_view().rows(&section).contains(&0));
    }

    #[test]
    fn a_row_without_a_value_has_no_number_to_draw() {
        let section = Section {
            columns: vec!["MarkPrice".to_owned()],
            rows: vec![vec![Cell::Empty]],
            ..positions()
        };
        let view = view();
        assert_eq!(view.columns[4].spec.number(&section, 0), None);
    }

    #[test]
    fn a_column_lookup_ignores_case_and_punctuation() {
        let section = positions();
        assert_eq!(ASSET_CLASS.index(&section), Some(0));
        assert_eq!(COST_BASIS_PRICE.index(&section), Some(6));
        assert_eq!(SYMBOL.index(&section), Some(1));
    }
}
