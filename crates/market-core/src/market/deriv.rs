//! Deriv's synthetic indices: what each code is called and how finely it is priced, as
//! `active_symbols` listed them on 2026-12-18. The venue's search asks Deriv for the current
//! list; this table names a saved market with no request, and an index Deriv adds later is shown
//! by its code until it is here.

use super::emblem::Mark;

/// One synthetic index.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SyntheticIndex {
    /// What the API takes, in its own case.
    pub code: &'static str,
    /// What Deriv calls it. Market data, so never translated.
    pub name: &'static str,
    /// The decimal places Deriv prices it to.
    pub decimals: u8,
    /// What stands where a logo goes: no company or coin is behind it. A basket is its
    /// currency's flag or its metal.
    pub mark: Mark,
    /// Whether it follows currency hours and shuts at weekends, as only the baskets do
    /// (`trading_times`, 2026-12-18).
    pub shuts_weekends: bool,
}

const fn index(code: &'static str, name: &'static str, decimals: u8, mark: Mark) -> SyntheticIndex {
    SyntheticIndex {
        code,
        name,
        decimals,
        mark,
        shuts_weekends: false,
    }
}

const fn basket(
    code: &'static str,
    name: &'static str,
    decimals: u8,
    mark: Mark,
) -> SyntheticIndex {
    SyntheticIndex {
        shuts_weekends: true,
        ..index(code, name, decimals, mark)
    }
}

pub const SYNTHETIC_INDICES: [SyntheticIndex; 52] = [
    index("R_10", "Volatility 10 Index", 3, Mark::Index("V10")),
    index("R_25", "Volatility 25 Index", 3, Mark::Index("V25")),
    index("R_50", "Volatility 50 Index", 4, Mark::Index("V50")),
    index("R_75", "Volatility 75 Index", 4, Mark::Index("V75")),
    index("R_100", "Volatility 100 Index", 2, Mark::Index("V100")),
    index("1HZ10V", "Volatility 10 (1s) Index", 2, Mark::Index("V10")),
    index("1HZ15V", "Volatility 15 (1s) Index", 3, Mark::Index("V15")),
    index("1HZ25V", "Volatility 25 (1s) Index", 2, Mark::Index("V25")),
    index("1HZ30V", "Volatility 30 (1s) Index", 3, Mark::Index("V30")),
    index("1HZ50V", "Volatility 50 (1s) Index", 2, Mark::Index("V50")),
    index("1HZ75V", "Volatility 75 (1s) Index", 2, Mark::Index("V75")),
    index("1HZ90V", "Volatility 90 (1s) Index", 3, Mark::Index("V90")),
    index(
        "1HZ100V",
        "Volatility 100 (1s) Index",
        2,
        Mark::Index("V100"),
    ),
    index("BOOM50", "Boom 50 Index", 3, Mark::Index("B50")),
    index("BOOM99", "Boom 99 Index", 3, Mark::Index("B99")),
    index("BOOM100", "Boom 100 Index", 3, Mark::Index("B100")),
    index("BOOM150N", "Boom 150 Index", 5, Mark::Index("B150")),
    index("BOOM200", "Boom 200 Index", 3, Mark::Index("B200")),
    index("BOOM300N", "Boom 300 Index", 3, Mark::Index("B300")),
    index("BOOM500", "Boom 500 Index", 3, Mark::Index("B500")),
    index("BOOM600", "Boom 600 Index", 3, Mark::Index("B600")),
    index("BOOM900", "Boom 900 Index", 3, Mark::Index("B900")),
    index("BOOM1000", "Boom 1000 Index", 3, Mark::Index("B1K")),
    index("CRASH50", "Crash 50 Index", 3, Mark::Index("C50")),
    index("CRASH99", "Crash 99 Index", 3, Mark::Index("C99")),
    index("CRASH100", "Crash 100 Index", 3, Mark::Index("C100")),
    index("CRASH150N", "Crash 150 Index", 5, Mark::Index("C150")),
    index("CRASH200", "Crash 200 Index", 3, Mark::Index("C200")),
    index("CRASH300N", "Crash 300 Index", 3, Mark::Index("C300")),
    index("CRASH500", "Crash 500 Index", 3, Mark::Index("C500")),
    index("CRASH600", "Crash 600 Index", 3, Mark::Index("C600")),
    index("CRASH900", "Crash 900 Index", 3, Mark::Index("C900")),
    index("CRASH1000", "Crash 1000 Index", 3, Mark::Index("C1K")),
    index("JD10", "Jump 10 Index", 2, Mark::Index("J10")),
    index("JD25", "Jump 25 Index", 2, Mark::Index("J25")),
    index("JD50", "Jump 50 Index", 2, Mark::Index("J50")),
    index("JD75", "Jump 75 Index", 2, Mark::Index("J75")),
    index("JD100", "Jump 100 Index", 2, Mark::Index("J100")),
    index("RB100", "Range Break 100 Index", 1, Mark::Index("RB1")),
    index("RB200", "Range Break 200 Index", 1, Mark::Index("RB2")),
    index("stpRNG", "Step Index 100", 1, Mark::Index("S1")),
    index("stpRNG2", "Step Index 200", 1, Mark::Index("S2")),
    index("stpRNG3", "Step Index 300", 1, Mark::Index("S3")),
    index("stpRNG4", "Step Index 400", 1, Mark::Index("S4")),
    index("stpRNG5", "Step Index 500", 1, Mark::Index("S5")),
    index("RDBEAR", "Bear Market Index", 4, Mark::Index("BEAR")),
    index("RDBULL", "Bull Market Index", 4, Mark::Index("BULL")),
    basket("WLDAUD", "AUD Basket", 3, Mark::Currency("AUD")),
    basket("WLDEUR", "EUR Basket", 3, Mark::Currency("EUR")),
    basket("WLDGBP", "GBP Basket", 3, Mark::Currency("GBP")),
    basket("WLDUSD", "USD Basket", 3, Mark::Currency("USD")),
    basket("WLDXAU", "Gold Basket", 3, Mark::Metal("Au")),
];

/// The index whose code `symbol` is, in the case Deriv writes it.
pub fn find(symbol: &str) -> Option<&'static SyntheticIndex> {
    let symbol = symbol.trim();
    SYNTHETIC_INDICES.iter().find(|index| index.code == symbol)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DataSource, InstrumentId, Timeframe};
    use std::collections::HashSet;

    #[test]
    fn every_code_is_listed_once_and_found_only_in_its_own_case() {
        let codes: HashSet<_> = SYNTHETIC_INDICES.iter().map(|index| index.code).collect();
        assert_eq!(codes.len(), SYNTHETIC_INDICES.len());
        assert_eq!(
            find("stpRNG").map(|index| index.name),
            Some("Step Index 100")
        );
        assert_eq!(find("STPRNG"), None);
        assert_eq!(find("r_75"), None);
    }

    #[test]
    fn a_synthetic_index_is_points_under_its_own_code() {
        let source = DataSource::Deriv;
        let id = InstrumentId::new(source, "stpRNG");
        assert_eq!(id.key(), "DERIV:stpRNG");
        assert!(!id.is_same_market(&InstrumentId::new(source, "STPRNG")));
        assert_eq!(source.display_symbol("R_75"), "R_75");
        assert_eq!(source.base_asset("R_75"), "R_75");
        assert_eq!(source.quote_asset("R_75"), None);
        assert!(source.is_index("R_75"));
        assert_eq!(source.syminfo_kind("R_75"), "index");
        assert_eq!(source.written_currency("R_75"), None);
        assert_eq!(source.quoted_decimals("R_75"), Some(4));
        // An index Deriv adds after this table is priced by its size.
        assert_eq!(source.quoted_decimals("R_999"), None);
        assert!(!source.provides_volume("R_75", Timeframe::MINUTE_1));
        assert!(!source.is_stock("R_75"));
    }
}
