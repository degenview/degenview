//! The Portfolio tab: overview, holdings, transactions and sheets.

pub mod asset_detail;
pub mod asset_picker;
pub mod blocks;
pub mod cards;
pub mod charts;
#[cfg(test)]
mod click_tests;
pub mod cmc_import;
pub mod empty;
#[cfg(test)]
mod gallery_tests;
pub mod grid;
pub mod history_notice;
pub mod holdings;
pub mod import_preview;
pub mod overview;
pub mod sheets;
#[cfg(test)]
mod state_gallery_tests;
pub mod statistics;
pub mod tab;
pub mod table;
mod text_stack;
pub mod transaction_editor;
pub mod transactions;
