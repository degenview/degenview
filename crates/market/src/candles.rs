//! Candle clean-up shared by every provider, so one market looks the same whichever source serves
//! it. Bucket boundaries, folds and gap filling are `degenview_market_core::market::bucket`.

use crate::error::ProviderError;
use degenview_market_core::VenueSymbol;
use degenview_market_core::market::bucket::FoldPlan;
use degenview_market_core::{Kline, Listing, Timeframe};

/// [`plan`] for one known market, on the hours it keeps ([`VenueSymbol::plan`]).
pub(crate) fn market_plan(
    symbol: &VenueSymbol,
    timeframe: Timeframe,
) -> Result<FoldPlan, ProviderError> {
    symbol
        .plan(timeframe)
        .ok_or_else(|| ProviderError::unsupported(symbol.listing(), timeframe))
}

/// How a source's market makes `timeframe` from the candles it has, or the error that it cannot.
pub(crate) fn plan(
    listing: impl Into<Listing>,
    timeframe: Timeframe,
) -> Result<FoldPlan, ProviderError> {
    let listing = listing.into();
    listing
        .plan(timeframe)
        .ok_or_else(|| ProviderError::unsupported(listing, timeframe))
}

/// What every provider's candles pass through: ascending by open time, one candle per open time
/// (the later one wins), no non-finite prices, and a range that holds its own open and close.
/// Zero and negative prices stay: a prediction market's price reaches 0. Every open time stays:
/// one before 1970 is real (an index's daily history begins in 1927), and so is 0, where January
/// 1970's month, quarter and year open. A row with no time is its parser's to drop.
pub fn normalize(mut candles: Vec<Kline>) -> Vec<Kline> {
    candles.retain(|candle| {
        [candle.open, candle.high, candle.low, candle.close]
            .iter()
            .all(|price| price.is_finite())
    });
    // A stable sort keeps the later duplicate last, and `dedup_by` keeps the earlier of a pair, so
    // walk back to keep the later one.
    candles.sort_by_key(|candle| candle.open_time);
    candles.reverse();
    candles.dedup_by_key(|candle| candle.open_time);
    candles.reverse();
    for candle in &mut candles {
        candle.high = candle.high.max(candle.open).max(candle.close);
        candle.low = candle.low.min(candle.open).min(candle.close);
        if !candle.volume.is_finite() {
            candle.volume = 0.0;
        }
    }
    candles
}

/// Thin to at most `count` points by uniform stride, always keeping the newest one.
pub(crate) fn downsample(candles: &[Kline], count: usize) -> Vec<Kline> {
    if count == 0 || candles.len() <= count {
        return candles.to_vec();
    }
    if count == 1 {
        return candles.last().cloned().into_iter().collect();
    }
    let stride = (candles.len() - 1) as f64 / (count - 1) as f64;
    (0..count)
        .map(|i| {
            let index = (i as f64 * stride).round() as usize;
            candles[index.min(candles.len() - 1)].clone()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::venue::candles::CandleRequest;
    use crate::venues::Venues;
    use degenview_market_core::{DataSource, VenueSymbol};

    const DAY_MS: i64 = 86_400_000;

    fn day(year: i64, month: i64, date: i64) -> i64 {
        degenview_market_core::calendar::days_from_civil(year, month, date) * DAY_MS
    }

    fn daily(start: i64, count: usize) -> Vec<Kline> {
        (0..count)
            .map(|index| {
                let open_time = start + index as i64 * DAY_MS;
                let price = 100.0 + index as f64;
                Kline {
                    open_time,
                    close_time: open_time + DAY_MS - 1,
                    open: price,
                    high: price + 5.0,
                    low: price - 5.0,
                    close: price + 1.0,
                    volume: 2.0,
                }
            })
            .collect()
    }

    #[test]
    fn thinning_keeps_the_newest_point_and_spaces_the_rest() {
        let series = daily(day(2024, 1, 1), 11);
        let opens = |kept: Vec<Kline>| kept.iter().map(|c| c.open_time).collect::<Vec<_>>();
        let at = |index: i64| day(2024, 1, 1) + index * DAY_MS;
        assert_eq!(
            opens(downsample(&series, 6)),
            [at(0), at(2), at(4), at(6), at(8), at(10)]
        );
        // Two points are the first and the newest; one is the newest alone.
        assert_eq!(opens(downsample(&series, 2)), [at(0), at(10)]);
        assert_eq!(opens(downsample(&series, 1)), [at(10)]);
        // A series that fits, and a count of none, are left as they are.
        assert_eq!(downsample(&series, 11), series);
        assert_eq!(downsample(&series, 50), series);
        assert_eq!(downsample(&series, 0), series);
        assert!(downsample(&[], 5).is_empty());
    }

    #[test]
    fn normalizing_sorts_dedupes_and_repairs() {
        let mut a = daily(day(2024, 1, 1), 3);
        a.reverse();
        a.push(Kline {
            open: 500.0,
            ..a[0].clone()
        });
        a[1].high = f64::NAN;
        let mut broken = a[2].clone();
        broken.open_time = day(2024, 2, 1);
        broken.high = 1.0;
        a.push(broken);
        let out = normalize(a);
        // The NaN candle is gone; the duplicate of the newest keeps the later copy.
        let opens: Vec<i64> = out.iter().map(|c| c.open_time).collect();
        assert_eq!(opens, [day(2024, 1, 1), day(2024, 1, 3), day(2024, 2, 1)]);
        assert_eq!(out[1].open, 500.0);
        // The range holds the open and close.
        let repaired = &out[2];
        assert!(repaired.high >= repaired.open && repaired.high >= repaired.close);
    }

    #[test]
    fn normalizing_keeps_times_before_1970_and_the_epoch() {
        // Monthly opens: January 1970's is time 0.
        let opens = [
            day(1927, 12, 1),
            day(1969, 12, 1),
            day(1970, 1, 1),
            day(1970, 2, 1),
        ];
        let months = opens.iter().flat_map(|&at| daily(at, 1)).collect();
        let kept: Vec<i64> = normalize(months).iter().map(|c| c.open_time).collect();
        assert_eq!(kept, opens);
    }

    /// Lengths a user may pick, short to long, odd ones among them.
    const TABLE: [&str; 15] = [
        "1m", "2m", "3m", "5m", "7m", "22m", "30m", "1h", "3h", "24h", "1D", "3D", "1W", "1M", "1Y",
    ];

    #[test]
    fn a_candle_sources_planner_agrees_with_what_it_serves() {
        for source in [
            DataSource::Binance,
            DataSource::Coinbase,
            DataSource::Okx,
            DataSource::Kraken,
            DataSource::Bybit,
            DataSource::Gate,
            DataSource::Mexc,
            DataSource::Bitvavo,
            DataSource::Alpaca,
            DataSource::Yahoo,
            DataSource::Vci,
            DataSource::Moex,
            DataSource::Oanda,
            DataSource::DexScreener,
        ] {
            for text in TABLE {
                let timeframe = Timeframe::parse(text).unwrap();
                match plan(source, timeframe) {
                    Ok(plan) => assert!(source.serves(timeframe), "{source:?} {text}: {plan:?}"),
                    Err(error) => {
                        assert!(!source.serves(timeframe), "{source:?} {text}");
                        assert_eq!(error, ProviderError::unsupported(source, timeframe));
                    }
                }
            }
        }
    }

    #[test]
    fn coingecko_refuses_what_it_does_not_serve_before_any_request() {
        for text in TABLE {
            let timeframe = Timeframe::parse(text).unwrap();
            if DataSource::CoinGecko.serves(timeframe) {
                continue;
            }
            let rig = Rig::new();
            let error = Venues::new(&rig.context())
                .venue(DataSource::CoinGecko)
                .candles()
                .fetch(&CandleRequest::latest(
                    &VenueSymbol::new(DataSource::CoinGecko, "bitcoin"),
                    timeframe,
                    10,
                ))
                .unwrap_err();
            assert!(rig.http.urls().is_empty(), "{text}: no request is made");
            assert!(error.is_unsupported_interval(), "{text}: {error:?}");
        }
    }
}
