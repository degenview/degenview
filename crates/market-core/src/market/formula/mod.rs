//! Formula markets, as TradingView's spread charts: `BINANCE:BTCUSDT/BINANCE:ETHUSDT`,
//! `(BTC/ETH)-TOTAL2`, `1/OANDA:EUR_USD`. A formula is arithmetic (`+ - * / ^`, parentheses,
//! numbers) over up to [`MAX_SYMBOLS`] markets, and is itself a market of
//! [`DataSource::Formula`], whose id is the formula's canonical text.
//!
//! Pure: reading and writing the text (`parse`), and making candles out of the legs' (`bars`).
//! Fetching them is the formula venue's (`degenview_market::formula`).
//!
//! **Operators and symbols that hold them.** Exchanges write `-` and `/` inside their own ids
//! (`COINBASE:BTC-USD`, `KRAKEN:BTC/USD`, `YAHOO:BRK-B`, `COINGECKO:wrapped-bitcoin`), so after a
//! venue prefix the venue's naming decides whether such a character belongs to the symbol. A space
//! before it always makes it an operator, and [`Formula::canonical`] writes one where the text
//! would otherwise be read back differently. A symbol the venue's naming does not read whole, as
//! any of a MetaTrader broker's with an operator in it, stands in single quotes, venue included, as
//! on TradingView: `'MT5:BRENT-FEB27'-'MT5:BRENT-MAR27'`.

mod bars;
mod hours;
mod parse;
#[cfg(test)]
mod tests;

pub use bars::Plan;
pub(super) use parse::QUOTE;
pub use parse::{detect, parse};

use crate::{DataSource, InstrumentId};

/// The most different markets one formula names, TradingView's limit.
pub const MAX_SYMBOLS: usize = 10;
/// The longest formula, as typed and as filed.
pub const MAX_BYTES: usize = 600;

/// Why a text is not a formula. The words for a person are the app's.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FormulaError {
    /// Not arithmetic from byte `at` on: a missing symbol or parenthesis, a leading minus.
    Syntax { at: usize },
    /// A `PREFIX:` no provider here serves.
    UnknownVenue(String),
    /// A prediction market or gauge, which has a line and no candles.
    NoCandles(DataSource),
    /// A formula inside a formula (`FORMULA:`).
    Nested,
    /// Numbers only.
    NoSymbol,
    /// More than [`MAX_SYMBOLS`] different markets.
    TooManySymbols,
    /// The text, or the canonical one it would be filed under, is over [`MAX_BYTES`].
    TooLong,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

impl Op {
    fn symbol(self) -> char {
        match self {
            Self::Add => '+',
            Self::Sub => '-',
            Self::Mul => '*',
            Self::Div => '/',
            Self::Pow => '^',
        }
    }

    fn precedence(self) -> u8 {
        match self {
            Self::Add | Self::Sub => 1,
            Self::Mul | Self::Div => 2,
            Self::Pow => 3,
        }
    }

    fn apply(self, left: f64, right: f64) -> f64 {
        match self {
            Self::Add => without_noise(left + right, left, right),
            Self::Sub => without_noise(left - right, left, right),
            Self::Mul => left * right,
            Self::Div => left / right,
            Self::Pow => left.powf(right),
        }
    }
}

/// `sum` of `left` and `right` without what binary floating point adds to it (`80000.1 - 35720.4`
/// is `44279.700000000004`): rounded at the 15th significant digit of the larger operand, the last
/// an `f64` holds. A small difference of two large prices carries their noise, so its own digits
/// cannot tell it apart.
fn without_noise(sum: f64, left: f64, right: f64) -> f64 {
    let largest = left.abs().max(right.abs());
    if !largest.is_normal() {
        return sum;
    }
    let places = 14 - largest.log10().floor() as i32;
    // `10^places` is exact up to 22, so the division gives the `f64` nearest the decimal.
    if !(0..=22).contains(&places) {
        return sum;
    }
    let scale = 10f64.powi(places);
    (sum * scale).round() / scale
}

#[derive(Clone, Debug, PartialEq)]
enum Node {
    /// An index into [`Formula::legs`].
    Symbol(usize),
    Number(f64),
    Binary(Op, Box<Node>, Box<Node>),
}

/// A parsed formula: its arithmetic and the different markets it names.
#[derive(Clone, Debug, PartialEq)]
pub struct Formula {
    root: Node,
    legs: Vec<InstrumentId>,
}

impl Formula {
    /// The markets the formula reads, each once, in the order they are first named.
    pub fn legs(&self) -> &[InstrumentId] {
        &self.legs
    }

    /// Whether there is any arithmetic: a lone symbol or number in parentheses is none.
    pub fn is_arithmetic(&self) -> bool {
        matches!(self.root, Node::Binary(..))
    }

    /// The formula's value with `values[i]` for `legs()[i]`. Not finite where it has none (a
    /// division by zero).
    pub fn value(&self, values: &[f64]) -> f64 {
        fn go(node: &Node, values: &[f64]) -> f64 {
            match node {
                Node::Symbol(index) => values.get(*index).copied().unwrap_or(f64::NAN),
                Node::Number(number) => *number,
                Node::Binary(op, left, right) => op.apply(go(left, values), go(right, values)),
            }
        }
        go(&self.root, values)
    }

    /// The one spelling of the formula, which it is filed under: every symbol with its venue,
    /// no spaces unless one is needed to be read back, parentheses only where the order needs
    /// them. `a / b` and `(A/B)` are one market; `A+(B+C)` keeps its order, which floating point
    /// does not let us change.
    pub fn canonical(&self) -> String {
        self.write(&|leg: &InstrumentId| {
            format!("{}:{}", leg.source.watchlist_slug(), leg.canonical_symbol())
        })
    }

    /// The formula as a chart names it, without the venues: `BTCUSDT/ETHUSDT-TOTAL2`.
    pub fn title(&self) -> String {
        self.write(&|leg: &InstrumentId| leg.source.display_symbol(&leg.symbol))
    }

    fn write(&self, name: &dyn Fn(&InstrumentId) -> String) -> String {
        let quoted = |leg: &InstrumentId| {
            if parse::reads_whole(leg) {
                name(leg)
            } else {
                format!("{QUOTE}{}{QUOTE}", name(leg))
            }
        };
        let mut out = String::new();
        self.write_node(&self.root, &quoted, &mut out);
        out
    }

    fn write_node(&self, node: &Node, name: &dyn Fn(&InstrumentId) -> String, out: &mut String) {
        match node {
            Node::Symbol(index) => out.push_str(&name(&self.legs[*index])),
            Node::Number(number) => out.push_str(&number.to_string()),
            Node::Binary(op, left, right) => {
                let wraps = |child: &Node, is_right: bool| match child {
                    Node::Binary(inner, ..) => {
                        let (inner, outer) = (inner.precedence(), op.precedence());
                        // `^` binds to the right, the others to the left: an equal one on the
                        // other side keeps its parentheses.
                        inner < outer || (inner == outer && is_right != (*op == Op::Pow))
                    }
                    _ => false,
                };
                self.write_child(left, wraps(left, false), name, out);
                let before = self
                    .last_leg(left)
                    .filter(|leg| !wraps(left, false) && parse::reads_whole(leg));
                let mut after = String::new();
                self.write_child(right, wraps(right, true), name, &mut after);
                let symbol = op.symbol();
                if before.is_some_and(|leg| parse::absorbs(leg.source, &name(leg), symbol, &after))
                {
                    out.push(' ');
                    out.push(symbol);
                    out.push(' ');
                } else {
                    out.push(symbol);
                }
                out.push_str(&after);
            }
        }
    }

    fn write_child(
        &self,
        node: &Node,
        wrapped: bool,
        name: &dyn Fn(&InstrumentId) -> String,
        out: &mut String,
    ) {
        if wrapped {
            out.push('(');
        }
        self.write_node(node, name, out);
        if wrapped {
            out.push(')');
        }
    }

    /// The market whose name ends the text of `node`, when one does.
    fn last_leg(&self, node: &Node) -> Option<&InstrumentId> {
        match node {
            Node::Symbol(index) => self.legs.get(*index),
            Node::Number(_) => None,
            Node::Binary(_, _, right) => self.last_leg(right),
        }
    }
}
