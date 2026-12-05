//! IBKR's statements: the CSV the Flex Web Service delivers, read into this crate's own types.
//!
//! Read-only. Nothing here places, changes or cancels an order, and nothing asks IBKR anything: the
//! app fetches the file and hands it to [`flex::parse`].

pub mod flex;

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod tests;
