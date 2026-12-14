//! Vietcap (VCI) ids are the tickers HOSE, HNX and UPCOM write, in capitals, and the indices in
//! the mixed case VCI spells them (`HNXIndex`).

use super::SymbolGrammar;

/// The Vietnamese indices VCI charts, spelled as VCI writes them: the headline boards first,
/// then the sector indices. All trade in points rather than dong.
pub const INDICES: [&str; 20] = [
    "VNINDEX",
    "VN30",
    "VN100",
    "HNXIndex",
    "HNX30",
    "HNXUpcomIndex",
    "VNALL",
    "VNMID",
    "VNSML",
    "VNIT",
    "VNFIN",
    "VNREAL",
    "VNMAT",
    "VNCONS",
    "VNHEAL",
    "VNENE",
    "VNCOND",
    "VNDIAMOND",
    "VNXALL",
    "VNX50",
];

/// The headline boards and the names VCI's own lists give them.
pub const HEADLINE_INDICES: [(&str, &str); 6] = [
    ("VNINDEX", "VN-Index"),
    ("VN30", "VN30"),
    ("VN100", "VN100"),
    ("HNXIndex", "HNX-Index"),
    ("HNX30", "HNX30"),
    ("HNXUpcomIndex", "UPCOM Index"),
];

/// Whether `id` names one of the indices.
pub(crate) fn is_index(id: &str) -> bool {
    INDICES
        .iter()
        .any(|index| index.eq_ignore_ascii_case(id.trim()))
}

/// `id` as VCI writes it: upper case, with an index's own spelling kept (`HNXIndex`).
fn canonical(id: &str) -> String {
    let upper = id.trim().to_uppercase();
    INDICES
        .iter()
        .find(|index| index.eq_ignore_ascii_case(&upper))
        .map(|index| (*index).to_owned())
        .unwrap_or(upper)
}

pub struct Grammar;

impl SymbolGrammar for Grammar {
    fn id(&self, symbol: &str) -> String {
        canonical(symbol)
    }

    fn display(&self, symbol: &str) -> String {
        canonical(symbol)
    }
}
