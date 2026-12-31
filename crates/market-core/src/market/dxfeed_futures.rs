//! What the futures dxFeed serves are: the price step and contract size of each product. dxLink
//! states neither (its `Profile` has no such field) and an account's instrument list is not to be
//! had with its quote token, so the exchanges' own are written here: every expiry of a product is
//! alike. Without the step a price over 1,000 is written whole (`MNQ` at 28,247.25 as 28,247) and
//! a script's `syminfo.mintick` is guessed from the bars; without the size a point of profit on any
//! contract reads as one dollar.
//!
//! As TradingView's `minmov / pricescale`, `pointvalue` and `currency_code`, read 2026-12-27,
//! except `VX`'s step, which is the exchange's for an outright.

use super::custom::places_of_step;

/// What one product's contracts share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FutureTerms {
    pub tick: f64,
    /// The decimal places its price is written with.
    pub decimals: u8,
    /// What one whole point of the price is worth on a contract, in [`Self::currency`].
    pub multiplier: f64,
    /// What its prices are in; `USX` for US cents.
    pub currency: &'static str,
}

/// The letters of the delivery months, January to December.
const MONTHS: &str = "FGHJKMNQUVXZ";

/// The places of a Treasury quote, which steps in parts of a thirty-second: five keep every step
/// apart, as for Yahoo's.
const TREASURY_DECIMALS: u8 = 5;
const TREASURIES: [&str; 6] = ["ZT", "ZF", "ZN", "TN", "ZB", "UB"];

/// The products priced in US cents: grains, soybean oil and livestock.
const IN_CENTS: [&str; 9] = ["ZC", "ZS", "ZW", "KE", "ZO", "ZL", "LE", "HE", "GF"];

/// A product: its code, its tick and the value of a point.
type Product = (&'static str, f64, f64);

/// The products of each exchange, the exchange as dxFeed's ids end.
const EXCHANGES: &[(&str, &[Product])] = &[
    (
        "XCME",
        &[
            ("ES", 0.25, 50.0),
            ("MES", 0.25, 5.0),
            ("NQ", 0.25, 20.0),
            ("MNQ", 0.25, 2.0),
            ("RTY", 0.1, 50.0),
            ("M2K", 0.1, 5.0),
            ("EMD", 0.1, 100.0),
            ("6A", 0.000_05, 100_000.0),
            ("6B", 0.000_1, 62_500.0),
            ("6C", 0.000_05, 100_000.0),
            ("6E", 0.000_05, 125_000.0),
            ("6J", 0.000_000_5, 12_500_000.0),
            ("6M", 0.000_01, 500_000.0),
            ("6N", 0.000_05, 100_000.0),
            ("6S", 0.000_05, 125_000.0),
            ("M6A", 0.000_1, 10_000.0),
            ("M6B", 0.000_1, 6250.0),
            ("M6E", 0.000_1, 12_500.0),
            ("E7", 0.000_1, 62_500.0),
            ("J7", 0.000_001, 6_250_000.0),
            ("LE", 0.025, 40_000.0),
            ("HE", 0.025, 40_000.0),
            ("GF", 0.025, 50_000.0),
            ("BTC", 5.0, 5.0),
            ("MBT", 5.0, 0.1),
            ("ETH", 0.5, 50.0),
            ("MET", 0.5, 0.1),
            ("SOL", 0.05, 500.0),
            ("MSL", 0.05, 25.0),
            ("XRP", 0.000_5, 50_000.0),
            ("MXP", 0.000_5, 2500.0),
            ("SR3", 0.002_5, 2500.0),
            ("NIY", 5.0, 500.0),
        ],
    ),
    (
        "XCBT",
        &[
            ("YM", 1.0, 5.0),
            ("MYM", 1.0, 0.5),
            ("ZT", 1.0 / 256.0, 2000.0),
            ("ZF", 1.0 / 128.0, 1000.0),
            ("ZN", 1.0 / 64.0, 1000.0),
            ("TN", 1.0 / 64.0, 1000.0),
            ("ZB", 1.0 / 32.0, 1000.0),
            ("UB", 1.0 / 32.0, 1000.0),
            ("ZQ", 0.005, 4167.0),
            ("ZC", 0.25, 5000.0),
            ("ZS", 0.25, 5000.0),
            ("ZW", 0.25, 5000.0),
            ("KE", 0.125, 5000.0),
            ("ZO", 0.25, 5000.0),
            ("ZL", 0.01, 60_000.0),
            ("ZM", 0.1, 100.0),
            ("ZR", 0.005, 2000.0),
        ],
    ),
    (
        "XCEC",
        &[
            ("GC", 0.1, 100.0),
            ("MGC", 0.1, 10.0),
            ("QO", 0.25, 50.0),
            ("1OZ", 0.25, 1.0),
            ("SI", 0.005, 5000.0),
            ("SIL", 0.005, 1000.0),
            ("QI", 0.012_5, 2500.0),
            ("HG", 0.000_5, 25_000.0),
            ("MHG", 0.000_5, 2500.0),
        ],
    ),
    (
        "XNYM",
        &[
            ("CL", 0.01, 1000.0),
            ("MCL", 0.01, 100.0),
            ("BZ", 0.01, 1000.0),
            ("QM", 0.025, 500.0),
            ("NG", 0.001, 10_000.0),
            ("MNG", 0.001, 1000.0),
            ("QG", 0.005, 2500.0),
            ("HO", 0.000_1, 42_000.0),
            ("RB", 0.000_1, 42_000.0),
            ("PL", 0.1, 50.0),
            ("PA", 0.5, 100.0),
        ],
    ),
    ("XCBF", &[("VX", 0.05, 1000.0)]),
];

/// The terms of the future `symbol` names, one expiry (`/MNQH27:XCME`) or the product
/// (`/ES:XCME`); `None` for what is no future and for a product not listed here.
pub fn find(symbol: &str) -> Option<FutureTerms> {
    let id = symbol.trim().to_ascii_uppercase();
    let id = id.strip_prefix('/')?;
    let (code, exchange) = match id.split_once(':') {
        Some((code, exchange)) => (code, Some(exchange)),
        None => (id, None),
    };
    let listed = |product: &str| {
        EXCHANGES
            .iter()
            .filter(|(venue, _)| exchange.is_none_or(|exchange| exchange == *venue))
            .flat_map(|(_, products)| products.iter())
            .find(|(code, ..)| *code == product)
    };
    let &(product, tick, multiplier) = [Some(code), product_of(code)]
        .into_iter()
        .flatten()
        .find_map(listed)?;
    let decimals = if TREASURIES.contains(&product) {
        TREASURY_DECIMALS
    } else {
        places_of_step(tick)?
    };
    let currency = if IN_CENTS.contains(&product) {
        "USX"
    } else if product == "NIY" {
        "JPY"
    } else {
        "USD"
    };
    Some(FutureTerms {
        tick,
        decimals,
        multiplier,
        currency,
    })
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

    #[test]
    fn a_future_has_its_products_size_and_currency() {
        let terms = |symbol: &str| find(symbol).map(|terms| (terms.multiplier, terms.currency));
        assert_eq!(terms("/MNQH27:XCME"), Some((2.0, "USD")));
        assert_eq!(terms("/MGCG27:XCEC"), Some((10.0, "USD")));
        assert_eq!(terms("/ZCH27:XCBT"), Some((5_000.0, "USX")));
        assert_eq!(terms("/NIYH27:XCME"), Some((500.0, "JPY")));
    }
}
