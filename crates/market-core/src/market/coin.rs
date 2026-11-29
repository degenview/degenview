//! A coin of a market-cap ranking.

use serde::{Deserialize, Serialize};

/// One coin of the ranking, as the stored ranking keeps it: what it is called and what it looks
/// like, by the id and ticker a venue knows it by.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Coin {
    pub id: String,
    pub symbol: String,
    pub name: String,
    pub image: String,
}
