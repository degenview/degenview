//! The pure types of a broker's statement — the positions it lists, the fills it reports, the
//! options the account sold — and the readers that turn a statement into them. IBKR's Flex Web
//! Service delivery is the one reader here so far ([`ibkr::flex`]).
//!
//! No I/O, no drawing, no words for a person and no network: the app fetches the statement and says
//! what a row means in the language in use; this crate only reads it. docs/broker-trading.md.

pub mod csv;
pub mod ibkr;
pub mod option;
pub mod report;
pub mod statement;

pub use option::{OptionRight, SoldOption, closed_options, sold_by_market};
pub use report::{Cell, Report, Section};
pub use statement::{
    AssetCategory, Nav, ParsedPositions, Position, SkipReason, Skipped, Trade, TradeSide,
    cost_basis_for, is_read_section, market_key, trades_by_market,
};
