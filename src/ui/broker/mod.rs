//! Live trading screens: the orders panel, the LIVE badge and the chart's order lines.

pub mod account_report;
pub mod badge;
pub mod chart_trading;
#[cfg(test)]
mod futures_gallery;
pub mod panel;
#[cfg(test)]
mod panel_gallery;
mod positions;
pub mod protection;
pub(in crate::ui) mod trade_history;
