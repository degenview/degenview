//! What the pickers remember between uses, and the little a picker may ask of whoever keeps it. The
//! store implements the traits here, so a picker never holds the database: it can read and write
//! its own lists and nothing else.

pub mod indicator;
pub mod market;
pub mod timeframe;
