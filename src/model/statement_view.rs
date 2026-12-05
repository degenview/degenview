//! A view over a statement section: which rows to read, which columns to draw, and how each
//! column reads its cell. The built-in Broker tables are the first views; a later editor writes
//! more of them.
//!
//! Pure: no words for a person and no drawing. The app supplies the titles and formats the values.

use crate::model::statement_columns::column_key;
use degenview_broker_core::{Cell, Section};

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
    Count(ColumnRef),
    Price {
        value: ColumnRef,
        currency: ColumnRef,
    },
    Money {
        value: ValueExpr,
        currency: ColumnRef,
    },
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
            Self::Text(_) => None,
            Self::Count(column) => number(section, row, *column),
            Self::Price { value, .. } => number(section, row, *value),
            Self::Money { value, .. } => value.eval(section, row),
        }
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
}

impl RowFilter {
    fn matches(self, section: &Section, row: usize) -> bool {
        match self {
            Self::All => true,
            Self::SharesHeld => {
                let category = text(section, row, ASSET_CLASS);
                let summary = text(section, row, LEVEL_OF_DETAIL);
                let has_summary = (0..section.rows.len())
                    .any(|row| text(section, row, LEVEL_OF_DETAIL).eq_ignore_ascii_case("SUMMARY"));
                category.eq_ignore_ascii_case("STK")
                    && !text(section, row, SYMBOL).trim().is_empty()
                    && (!has_summary || summary.eq_ignore_ascii_case("SUMMARY"))
                    && number(section, row, QUANTITY).is_some_and(|quantity| quantity != 0.0)
                    && number(section, row, COST_BASIS_PRICE).is_some_and(|price| price > 0.0)
            }
        }
    }
}

/// One statement table: its section, the rows it reads and its columns.
#[derive(Clone, Debug, PartialEq)]
pub struct StatementView {
    pub section: String,
    pub filter: RowFilter,
    pub columns: Vec<ViewColumn>,
}

impl StatementView {
    /// The row indices of `section` this view reads, in the delivery's order.
    pub fn rows(&self, section: &Section) -> Vec<usize> {
        (0..section.rows.len())
            .filter(|row| self.filter.matches(section, *row))
            .collect()
    }
}

pub const ASSET_CLASS: ColumnRef = ColumnRef::Any(&["AssetClass", "AssetCategory"]);
pub const SYMBOL: ColumnRef = ColumnRef::One("Symbol");
pub const QUANTITY: ColumnRef = ColumnRef::Any(&["Quantity", "Position"]);
pub const COST_BASIS_PRICE: ColumnRef = ColumnRef::One("CostBasisPrice");
pub const MARK_PRICE: ColumnRef = ColumnRef::One("MarkPrice");
pub const CURRENCY: ColumnRef = ColumnRef::Any(&["CurrencyPrimary", "Currency"]);
pub const LEVEL_OF_DETAIL: ColumnRef = ColumnRef::One("LevelOfDetail");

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
