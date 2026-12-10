//! What the app offers before a market is chosen, put together from every venue: the hits of a
//! search in the order a person wants them, what the assets are called, the artwork and names of
//! the biggest coins, and the recent closes a sparkline or the picker's chart draws. The venues
//! list their markets; deciding which comes first, and what a ticker stands for where no venue
//! says, is the app's, so nothing here is below them.

pub mod by_name;
pub mod coin_index;
pub mod names;
pub mod rank;
pub mod trend;

#[cfg(test)]
mod tests;
