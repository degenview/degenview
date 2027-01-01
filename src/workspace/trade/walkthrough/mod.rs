//! A person's walk through live trading at Hyperliquid, with no screen and no network: the tab's own
//! order sheet, orders panel and dialogs and the Brokers settings page, clicked and typed into by
//! what they show, against the broker crate's fake exchange.
//!
//! `cargo test --lib walkthrough` runs the scenarios;
//! `DEGENVIEW_GALLERY_DIR=<dir> cargo test --lib walkthrough -- --ignored` writes the pictures.

mod gallery;
mod test_support;
mod tests;
