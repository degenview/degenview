//! The smallest step between two prices of a market, as its exchange allows them in an order.
//!
//! Many exchanges have a bigger step for a higher price: a list of [`Bands`]. The rules of the
//! listings outside the US are [`PriceRules`], which each row of `yahoo_listing` names. A rule is
//! here only where price, exchange and ticker say the step for certain; a listing whose step needs
//! more is [`PriceRules::Unknown`]. Sources and dates: docs/agent-guides/market-data.md.
//!
//! The one step a crypto exchange publishes for a market is in [`price_step`](super::price_step).

/// The price each band begins at and the step inside it, lowest first. A band's width is a whole
/// number of its steps, so the price it ends at is the first of the next.
pub type Bands = &'static [(f64, f64)];

/// A share whose exchange's rule is not known here, and a US one (Regulation NMS, Rule 612).
pub const SHARES: Bands = &[(0.0, 0.0001), (1.0, 0.01)];

/// UMIR 6.1, for every security of the TSX and TSX Venture.
const TORONTO: Bands = &[(0.0, 0.005), (0.5, 0.01)];

/// Everything on the Saudi main and parallel markets but debt, since 29 June 2025.
const SAUDI: Bands = &[
    (0.0, 0.01),
    (25.0, 0.02),
    (50.0, 0.05),
    (100.0, 0.1),
    (250.0, 0.2),
    (500.0, 0.5),
];

/// TWSE Operating Rules, Article 62, and TPEX Business Rules, Article 55 (as of January 2021).
const TAIWAN_SHARES: Bands = &[
    (0.0, 0.01),
    (10.0, 0.05),
    (50.0, 0.1),
    (100.0, 0.5),
    (500.0, 1.0),
    (1000.0, 5.0),
];

/// From [`TAIWAN_AMENDED_MS`]: Article 62 as amended in November 2026; TPEX as the press has it.
const TAIWAN_SHARES_AMENDED: Bands = &[
    (0.0, 0.01),
    (10.0, 0.05),
    (50.0, 0.1),
    (100.0, 0.5),
    (500.0, 1.0),
];

/// 5 July 2027, 00:00 in Taipei.
const TAIWAN_AMENDED_MS: i64 = 1_814_716_800_000;

/// ETFs, ETNs and real estate trusts of both Taiwanese exchanges.
const TAIWAN_FUNDS: Bands = &[(0.0, 0.01), (50.0, 0.05)];

/// The rule an exchange has for the prices of an order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PriceRules {
    /// Not known, or it depends on what the app does not know of a listing.
    Unknown,
    Toronto,
    Saudi,
    Taiwan,
}

impl PriceRules {
    /// The bands of `ticker` (with no suffix) at `at_ms`; `None` where the rule does not say.
    pub fn bands(self, ticker: &str, at_ms: i64) -> Option<Bands> {
        match self {
            Self::Unknown => None,
            Self::Toronto => Some(TORONTO),
            Self::Saudi => Some(SAUDI),
            Self::Taiwan if is_taiwan_fund(ticker) => Some(TAIWAN_FUNDS),
            Self::Taiwan if !is_taiwan_share(ticker) => None,
            Self::Taiwan if at_ms < TAIWAN_AMENDED_MS => Some(TAIWAN_SHARES),
            Self::Taiwan => Some(TAIWAN_SHARES_AMENDED),
        }
    }
}

/// A share (`2330`), a preferred one (`2881A`, `2887Z1`) or a depositary receipt (`910322`). Other
/// long codes are bonds and warrants, which have other steps. As in the exchanges' code rules and
/// their list of every security (<https://isin.twse.com.tw>), both read 2026-12-27.
fn is_taiwan_share(ticker: &str) -> bool {
    let digits = |part: &[u8]| part.iter().all(u8::is_ascii_digit);
    match ticker.as_bytes() {
        [b'9', b'1', rest @ ..] if rest.len() == 4 => digits(rest),
        [b'1'..=b'9', a, b, c, class @ ..] => {
            digits(&[*a, *b, *c])
                && matches!(
                    class,
                    [] | [b'A'..=b'W' | b'a'..=b'w'] | [b'Z' | b'z', b'0'..=b'9']
                )
        }
        _ => false,
    }
}

/// An ETF (`0050`, `00679B`), an ETN (`020000`) or a real estate trust (`01001T`). No rule keeps
/// `00` and `02` for these; every one listed on 2026-12-27 has them, and nothing else does.
fn is_taiwan_fund(ticker: &str) -> bool {
    match ticker.as_bytes() {
        [b'0', b'0', rest @ ..] => (2..=4).contains(&rest.len()),
        [b'0', b'2', rest @ ..] => rest.len() == 4,
        [b'0', b'1', _, _, _, b'T' | b't'] => true,
        _ => false,
    }
}

/// How the prices of a market are apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PriceStep {
    /// By the same at any price.
    Even(f64),
    /// By more at a higher price.
    Banded(Bands),
}

impl PriceStep {
    /// One step at any price; `None` for what is no step.
    pub fn even(step: f64) -> Option<Self> {
        (step.is_finite() && step > 0.0).then_some(Self::Even(step))
    }

    /// How far `steps` lead from `price`, down where they are negative. A move over the edge of a
    /// band goes on in the next one's steps, so a valid price lands on a valid one either way; one
    /// between two stays as far between them, and as many steps back lead to it again.
    pub fn distance(self, price: f64, mut steps: f64) -> f64 {
        let bands = match self {
            Self::Even(step) => return steps * step,
            Self::Banded(bands) => bands,
        };
        let up = steps > 0.0;
        let mut reached = price;
        loop {
            // On an edge, the band is the one the move goes into.
            let at = bands
                .iter()
                .rposition(|(from, _)| {
                    if up {
                        *from <= reached
                    } else {
                        *from < reached
                    }
                })
                .unwrap_or(0);
            let step = bands[at].1;
            let edge = if up {
                bands.get(at + 1).map(|(from, _)| *from)
            } else {
                (at > 0).then(|| bands[at].0)
            };
            match edge {
                Some(edge) if (edge - reached).abs() < steps.abs() * step => {
                    steps -= (edge - reached) / step;
                    reached = edge;
                }
                _ => return reached - price + steps * step,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DataSource;

    /// 27 December 2026.
    const NOW: i64 = 1_798_329_600_000;

    fn moved(symbol: &str, at_ms: i64, price: f64, steps: f64) -> f64 {
        let step = DataSource::Yahoo.price_step(symbol, at_ms).expect(symbol);
        price + step.distance(price, steps)
    }

    /// Checks one press down and one up from each price: `(down, price, up)`.
    fn check(symbol: &str, at_ms: i64, cases: &[(f64, f64, f64)]) {
        for &(down, price, up) in cases {
            for (steps, expected) in [(-1.0, down), (1.0, up)] {
                let to = moved(symbol, at_ms, price, steps);
                assert!(
                    (to - expected).abs() < 1e-9,
                    "{symbol} {price} by {steps}: {to}, not {expected}"
                );
            }
        }
    }

    #[test]
    fn a_band_ends_on_a_price_of_its_own_step() {
        for bands in [
            SHARES,
            TORONTO,
            SAUDI,
            TAIWAN_SHARES,
            TAIWAN_SHARES_AMENDED,
            TAIWAN_FUNDS,
        ] {
            assert_eq!(bands[0].0, 0.0);
            for pair in bands.windows(2) {
                let steps = (pair[1].0 - pair[0].0) / pair[0].1;
                assert!(steps > 0.5, "{bands:?}");
                assert!((steps - steps.round()).abs() < 1e-6, "{bands:?}");
                // The next band's prices are counted from zero as well.
                let start = pair[1].0 / pair[1].1;
                assert!((start - start.round()).abs() < 1e-6, "{bands:?}");
            }
        }
    }

    #[test]
    fn toronto_has_half_cents_below_half_a_dollar() {
        for symbol in ["RY.TO", "XIU.TO", "DLR-U.TO", "DEF.V"] {
            check(
                symbol,
                NOW,
                &[
                    (0.075, 0.08, 0.085),
                    (0.49, 0.495, 0.5),
                    (0.495, 0.5, 0.51),
                    (0.5, 0.51, 0.52),
                    (0.99, 1.0, 1.01),
                    (262.38, 262.39, 262.4),
                ],
            );
        }
    }

    #[test]
    fn the_saudi_step_grows_at_five_prices() {
        // Aramco and an ETF: one rule for both.
        for symbol in ["2222.SR", "9400.SR"] {
            check(
                symbol,
                NOW,
                &[
                    (9.99, 10.0, 10.01),
                    (24.98, 24.99, 25.0),
                    (24.99, 25.0, 25.02),
                    (49.96, 49.98, 50.0),
                    (49.98, 50.0, 50.05),
                    (99.9, 99.95, 100.0),
                    (99.95, 100.0, 100.1),
                    (249.8, 249.9, 250.0),
                    (249.9, 250.0, 250.2),
                    (499.6, 499.8, 500.0),
                    (499.8, 500.0, 500.5),
                ],
            );
        }
    }

    #[test]
    fn the_taiwanese_step_of_a_share_grows_at_five_prices() {
        for symbol in [
            "2330.TW",
            "6488.TWO",
            "2881A.TW",
            "2887Z1.TW",
            "9105.TW",
            "910861.TW",
        ] {
            check(
                symbol,
                NOW,
                &[
                    (9.98, 9.99, 10.0),
                    (9.99, 10.0, 10.05),
                    (49.9, 49.95, 50.0),
                    (49.95, 50.0, 50.1),
                    (99.8, 99.9, 100.0),
                    (99.9, 100.0, 100.5),
                    (499.0, 499.5, 500.0),
                    (499.5, 500.0, 501.0),
                    (998.0, 999.0, 1000.0),
                    (999.0, 1000.0, 1005.0),
                    (2115.0, 2120.0, 2125.0),
                ],
            );
        }
    }

    #[test]
    fn a_taiwanese_share_above_a_thousand_moves_by_one_from_july_2027() {
        let day = crate::calendar::days_from_civil(2027, 7, 5) * 86_400_000;
        assert_eq!(TAIWAN_AMENDED_MS, day - 8 * 3_600_000);
        for symbol in ["2330.TW", "6488.TWO"] {
            check(symbol, TAIWAN_AMENDED_MS - 1, &[(999.0, 1000.0, 1005.0)]);
            check(
                symbol,
                TAIWAN_AMENDED_MS,
                &[
                    (499.5, 500.0, 501.0),
                    (999.0, 1000.0, 1001.0),
                    (2119.0, 2120.0, 2121.0),
                ],
            );
        }
    }

    #[test]
    fn a_taiwanese_fund_has_two_bands() {
        for symbol in [
            "0050.TW",
            "00679B.TWO",
            "00625k.TW",
            "020000.TW",
            "01001T.TW",
        ] {
            for at_ms in [NOW, TAIWAN_AMENDED_MS] {
                check(
                    symbol,
                    at_ms,
                    &[
                        (9.99, 10.0, 10.01),
                        (49.98, 49.99, 50.0),
                        (49.99, 50.0, 50.05),
                        (89.2, 89.25, 89.3),
                        (999.95, 1000.0, 1000.05),
                    ],
                );
            }
        }
    }

    #[test]
    fn a_taiwanese_code_that_may_be_no_share_has_no_rule() {
        // Convertible bonds, warrants, a subscription right, an asset-backed security.
        for ticker in [
            "23301", "233012", "700019", "01113S", "030001", "03001P", "2330X", "233", "A330",
        ] {
            assert_eq!(PriceRules::Taiwan.bands(ticker, NOW), None, "{ticker}");
        }
    }

    #[test]
    fn a_listing_whose_rule_is_not_known_moves_as_a_us_share() {
        for symbol in [
            "AAPL",
            "SAP.DE",
            "ASML.AS",
            "ENI.MI",
            "NESN.SW",
            "ECOPETROL.CL",
            "RELIANCE.NS",
        ] {
            assert_eq!(
                DataSource::Yahoo.price_step(symbol, NOW),
                Some(PriceStep::Banded(SHARES)),
                "{symbol}"
            );
            check(
                symbol,
                NOW,
                &[
                    (0.4199, 0.42, 0.4201),
                    (0.9999, 1.0, 1.01),
                    (337.75, 337.76, 337.77),
                ],
            );
        }
        for (source, symbol) in [(DataSource::Vci, "VCB"), (DataSource::Moex, "SBER")] {
            assert_eq!(
                source.price_step(symbol, NOW),
                Some(PriceStep::Banded(SHARES)),
                "{symbol}"
            );
        }
    }

    #[test]
    fn a_held_key_crosses_bands_and_comes_back() {
        // 9.98, 9.99, 10, 10.05.
        assert!((moved("2330.TW", NOW, 9.98, 3.0) - 10.05).abs() < 1e-9);
        // Over a whole band: 9.99 to 10, 800 steps to 50, one more.
        assert!((moved("2330.TW", NOW, 9.99, 802.0) - 50.1).abs() < 1e-9);
        assert!((moved("2330.TW", NOW, 50.1, -802.0) - 9.99).abs() < 1e-9);
        // A line drawn between two prices keeps its place between them.
        let up = moved("2330.TW", NOW, 9.997, 1.0);
        assert!((up - 10.035).abs() < 1e-9, "{up}");
        assert!((moved("2330.TW", NOW, up, -1.0) - 9.997).abs() < 1e-9);
    }

    #[test]
    fn what_is_no_step_is_none() {
        for step in [0.0, -0.5, f64::NAN, f64::INFINITY] {
            assert_eq!(PriceStep::even(step), None, "{step}");
        }
        assert_eq!(PriceStep::Even(0.25).distance(4.0, -3.0), -0.75);
        // Below zero, where a line can be drawn, the lowest band goes on.
        let below = PriceStep::Banded(TORONTO).distance(0.005, -2.0);
        assert!((below + 0.01).abs() < 1e-9, "{below}");
    }
}
