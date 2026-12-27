//! The price steps of the futures dxFeed serves. dxLink states no tick (its `Profile` has none) and
//! an account's instrument list is not to be had with its quote token, so the exchanges' own are
//! written here, by product: every expiry of a product steps alike. Without them a price over 1,000
//! is written whole (`MNQ` at 28,247.25 as 28,247) and a script's `syminfo.mintick` is guessed
//! from the bars.
//!
//! As TradingView's `minmov / pricescale`, read 2026-12-27; `SIL` and `MHG` as their full-size
//! contracts.

use super::custom::places_of_step;

/// The step of one product's prices.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FutureStep {
    pub tick: f64,
    /// The decimal places its price is written with.
    pub decimals: u8,
}

/// The letters of the delivery months, January to December.
const MONTHS: &str = "FGHJKMNQUVXZ";

/// The places of a Treasury quote, which steps in parts of a thirty-second: five keep every step
/// apart, as for Yahoo's.
const TREASURY_DECIMALS: u8 = 5;
const TREASURIES: [&str; 6] = ["ZT", "ZF", "ZN", "TN", "ZB", "UB"];

/// `(exchange, tick, products)`, the exchange as dxFeed's ids end.
const STEPS: &[(&str, f64, &[&str])] = &[
    ("XCME", 0.25, &["ES", "MES", "NQ", "MNQ"]),
    ("XCME", 0.1, &["RTY", "M2K", "EMD"]),
    ("XCME", 0.000_05, &["6A", "6C", "6E", "6N", "6S"]),
    ("XCME", 0.000_1, &["6B", "M6A", "M6B", "M6E", "E7"]),
    ("XCME", 0.000_000_5, &["6J"]),
    ("XCME", 0.000_001, &["J7"]),
    ("XCME", 0.000_01, &["6M"]),
    ("XCME", 0.025, &["LE", "HE", "GF"]),
    ("XCME", 5.0, &["BTC", "MBT", "NIY"]),
    ("XCME", 0.5, &["ETH", "MET"]),
    ("XCME", 0.05, &["SOL", "MSL"]),
    ("XCME", 0.000_5, &["XRP", "MXP"]),
    ("XCME", 0.002_5, &["SR3"]),
    ("XCBT", 1.0, &["YM", "MYM"]),
    ("XCBT", 1.0 / 256.0, &["ZT"]),
    ("XCBT", 1.0 / 128.0, &["ZF"]),
    ("XCBT", 1.0 / 64.0, &["ZN", "TN"]),
    ("XCBT", 1.0 / 32.0, &["ZB", "UB"]),
    ("XCBT", 0.005, &["ZQ", "ZR"]),
    ("XCBT", 0.25, &["ZC", "ZS", "ZW", "ZO"]),
    ("XCBT", 0.125, &["KE"]),
    ("XCBT", 0.01, &["ZL"]),
    ("XCBT", 0.1, &["ZM"]),
    ("XCEC", 0.1, &["GC", "MGC"]),
    ("XCEC", 0.25, &["QO", "1OZ"]),
    ("XCEC", 0.005, &["SI", "SIL"]),
    ("XCEC", 0.012_5, &["QI"]),
    ("XCEC", 0.000_5, &["HG", "MHG"]),
    ("XNYM", 0.01, &["CL", "MCL", "BZ"]),
    ("XNYM", 0.025, &["QM"]),
    ("XNYM", 0.001, &["NG", "MNG"]),
    ("XNYM", 0.005, &["QG"]),
    ("XNYM", 0.000_1, &["HO", "RB"]),
    ("XNYM", 0.1, &["PL"]),
    ("XNYM", 0.5, &["PA"]),
    ("XCBF", 0.05, &["VX"]),
];

/// The step of the future `symbol` names, one expiry (`/MNQH27:XCME`) or the product
/// (`/ES:XCME`); `None` for what is no future and for a product not listed here.
pub fn find(symbol: &str) -> Option<FutureStep> {
    let id = symbol.trim().to_ascii_uppercase();
    let id = id.strip_prefix('/')?;
    let (code, exchange) = match id.split_once(':') {
        Some((code, exchange)) => (code, Some(exchange)),
        None => (id, None),
    };
    let listed = |product: &str| {
        STEPS.iter().find(|(venue, _, products)| {
            exchange.is_none_or(|exchange| exchange == *venue) && products.contains(&product)
        })
    };
    let (product, &(_, tick, _)) = [Some(code), product_of(code)]
        .into_iter()
        .flatten()
        .find_map(|product| Some((product, listed(product)?)))?;
    let decimals = if TREASURIES.contains(&product) {
        TREASURY_DECIMALS
    } else {
        places_of_step(tick)?
    };
    Some(FutureStep { tick, decimals })
}

/// The product of an expiry's code: `MNQ` of `MNQH27`, or of `MNQH7`.
fn product_of(code: &str) -> Option<&str> {
    let month_and_product = code.trim_end_matches(|c: char| c.is_ascii_digit());
    let year_digits = code.len() - month_and_product.len();
    let product = month_and_product.strip_suffix(|c| MONTHS.contains(c))?;
    matches!(year_digits, 1 | 2).then_some(product)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_future_has_its_products_step_whatever_the_expiry() {
        let step = |symbol: &str| find(symbol).map(|step| (step.tick, step.decimals));
        for id in ["/MNQH27:XCME", "/mnqz7:xcme", "/MNQ:XCME", "/MNQ"] {
            assert_eq!(step(id), Some((0.25, 2)), "{id}");
        }
        assert_eq!(step("/MGCG27:XCEC"), Some((0.1, 1)));
        assert_eq!(step("/M2KH27:XCME"), Some((0.1, 1)));
        assert_eq!(step("/E7H27:XCME"), Some((0.000_1, 4)));
        assert_eq!(step("/6JH27:XCME"), Some((0.000_000_5, 7)));
        assert_eq!(step("/ZNH27:XCBT"), Some((1.0 / 64.0, 5)));
        // Another exchange's product of the same letters is not this one.
        assert_eq!(step("/GCG27:XEUR"), None);
        // No future, an unlisted product, and no year after the month.
        for id in [
            "MNQ",
            "AAPL",
            "/ABCH27:XCME",
            "/MNQH:XCME",
            "/MNQH2027:XCME",
        ] {
            assert_eq!(step(id), None, "{id}");
        }
    }
}
