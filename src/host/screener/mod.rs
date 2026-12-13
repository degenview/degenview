//! The Pine Screener's work: loading its script, running it over a list of markets, and reading a
//! row from what each run drew. The tab ([`crate::ui::screener`]) shows what this hands over.

pub mod extract;
pub mod scan;
pub mod script;
