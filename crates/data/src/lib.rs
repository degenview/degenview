//! A user's data on its way to becoming a series.
//!
//! - [`decode`] splits bytes of a format into records, a chunk at a time.
//! - [`mapping`] says which parts of a record are which, and turns one into an observation.
//! - [`time`] reads timestamps.
//! - [`ingest`] reads a source's bytes into batches for its series.
//! - [`detect`] proposes a format and a mapping from a sample.
//! - [`metatrader`] says what a MetaTrader 5 terminal's symbols, bars and clock mean.
//! - [`source`] is what a host keeps about where data comes from.
//!
//! Nothing here reads a file or a socket, and nothing in a record, a mapping or a source is ever
//! run: a mapping only names things. docs/custom-data.md.

#[cfg(feature = "parquet")]
pub mod columnar;
pub mod csv;
pub mod database;
pub mod decode;
pub mod detect;
pub mod ingest;
pub mod mapping;
pub mod metatrader;
pub mod push;
pub mod rest;
pub mod source;
pub mod stream;
pub mod time;
