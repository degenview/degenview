//! An asset's daily candles for the portfolio value history, and why they could not be had.
//!
//! The rebuild in [`super::history`] needs to know more than whether a request worked: a venue that
//! was busy is asked again later, one that does not list the market is not, and a range that failed
//! but answered with the newest candles leaves history that begins late.

use crate::model::portfolio::PortfolioAsset;
use crate::model::portfolio::gaps::HistoryGap;
use crate::model::portfolio::history::{DAY_MS, LOOKBACK_MS};
use crate::model::{DataSource, Kline, Timeframe};
use crate::service::market::error::{ErrorKind, ProviderError};

/// The most daily bars one request asks for; Binance caps a page at 1000.
pub(super) const MAX_BARS: u32 = 1_000;

/// The symbol a data source understands: the key minus its `source:` prefix.
pub fn market_symbol(asset: &PortfolioAsset) -> String {
    asset
        .key
        .split_once(':')
        .map(|(_, symbol)| symbol)
        .filter(|symbol| !symbol.is_empty())
        .unwrap_or(&asset.symbol)
        .to_owned()
}

/// Whole days spanned, plus slack for a partial first and current day.
pub(crate) fn days(span_ms: i64) -> u32 {
    (span_ms.max(0) as f64 / DAY_MS as f64).ceil() as u32 + 2
}

/// How an asset's daily candles are asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum DailyAsk {
    /// The span of time itself.
    Range,
    /// The newest `n`.
    Newest(u32),
}

/// A span of more than `MAX_BARS` days is asked for as a time range where the source's venue
/// pages back; otherwise the newest `MAX_BARS` are all there is, and the rebuild sees where they
/// begin.
pub(super) fn daily_ask(source: DataSource, wanted: u32) -> DailyAsk {
    if wanted <= MAX_BARS {
        DailyAsk::Newest(wanted)
    } else if crate::service::pages_back(source, Timeframe::DAY_1) {
        DailyAsk::Range
    } else {
        DailyAsk::Newest(MAX_BARS)
    }
}

/// An asset's daily candles, ascending.
#[derive(Clone, Debug, PartialEq)]
pub struct Daily {
    pub bars: Vec<Kline>,
    /// Set when `bars` are the newest candles only, because the request for the whole range
    /// failed: the gap to report if they begin after the first day needed.
    pub shortened: Option<HistoryGap>,
}

impl Daily {
    pub fn whole(bars: Vec<Kline>) -> Self {
        Self {
            bars,
            shortened: None,
        }
    }
}

/// Why a failed request left an asset without candles: whether asking again may help, and what
/// the person can do. The kinds are the provider's own (`ErrorKind`); a failure that may not come
/// again, by [`ProviderError::is_transient`] or because the work stopped, is a venue that could
/// not be reached.
pub(super) fn gap_of(error: &ProviderError) -> HistoryGap {
    match &error.kind {
        ErrorKind::MissingKey => HistoryGap::NoKey,
        ErrorKind::Unauthorized | ErrorKind::NotInPlan => HistoryGap::Denied,
        ErrorKind::Blocked => HistoryGap::Blocked,
        ErrorKind::UnknownSymbol
        | ErrorKind::NoData
        | ErrorKind::NoOlderData
        | ErrorKind::NotOnFeed { .. }
        | ErrorKind::Unsupported { .. }
        | ErrorKind::NoTimeRange => HistoryGap::NotListed,
        ErrorKind::Interrupted => HistoryGap::Unreachable,
        _ if error.is_transient() => HistoryGap::Unreachable,
        _ => HistoryGap::Refused,
    }
}

/// The candles `ask` names, from `fetch`. A time range that fails or answers nothing is followed
/// by a request for the newest `MAX_BARS`, which price the recent days at least: those candles
/// say they are cut short, and the range is asked for again if the failure may pass. A request
/// that fails, or answers nothing, leaves the asset without candles, for the reason it gave.
pub(super) fn fetch_daily(
    ask: &DailyAsk,
    fetch: impl Fn(&DailyAsk) -> Result<Vec<Kline>, ProviderError>,
) -> Result<Daily, HistoryGap> {
    let some = |answer: Result<Vec<Kline>, ProviderError>| match answer {
        Ok(bars) if bars.is_empty() => Err(HistoryGap::NotListed),
        Ok(bars) => Ok(bars),
        Err(error) => Err(gap_of(&error)),
    };
    match some(fetch(ask)) {
        Ok(bars) => Ok(Daily::whole(bars)),
        Err(why) if matches!(ask, DailyAsk::Range) => {
            let bars = some(fetch(&DailyAsk::Newest(MAX_BARS)))?;
            Ok(Daily {
                bars,
                shortened: Some(if why.is_retried() {
                    HistoryGap::CutShort
                } else {
                    HistoryGap::StartsLate
                }),
            })
        }
        Err(why) => Err(why),
    }
}

/// Ascending daily candles covering `start_ms` (and the days just before it) through now: the time
/// range where the source's venue pages back and the span is long, else the newest candles (see
/// [`daily_ask`] and [`fetch_daily`]).
pub(crate) fn daily_candles(
    asset: &PortfolioAsset,
    start_ms: i64,
    now_ms: i64,
) -> Result<Daily, HistoryGap> {
    let first = start_ms - LOOKBACK_MS;
    let wanted = days(now_ms - first);
    let symbol = crate::model::VenueSymbol::new(asset.source, &market_symbol(asset));
    let mut daily = fetch_daily(&daily_ask(asset.source, wanted), |ask| match *ask {
        DailyAsk::Range => crate::service::fetch_candles(
            &crate::service::market::venue::candles::CandleRequest::between(
                &symbol,
                Timeframe::DAY_1,
                first - DAY_MS,
                now_ms + DAY_MS,
                wanted as usize,
            ),
        ),
        DailyAsk::Newest(limit) => crate::service::fetch_candles(
            &crate::service::market::venue::candles::CandleRequest::latest(
                &symbol,
                Timeframe::DAY_1,
                limit as usize,
            ),
        ),
    })?;
    daily.bars.sort_by_key(|bar| bar.open_time);
    Ok(daily)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::market::ports::http;
    use std::cell::RefCell;

    fn flat(first: i64, last: i64) -> Vec<Kline> {
        (first..=last)
            .map(|day| Kline {
                open_time: day * DAY_MS,
                close_time: (day + 1) * DAY_MS - 1,
                open: 100.0,
                high: 100.0,
                low: 100.0,
                close: 100.0,
                volume: 1.0,
            })
            .collect()
    }

    fn error(kind: ErrorKind) -> ProviderError {
        ProviderError::new(DataSource::Binance, kind)
    }

    /// Every ask `fetch_daily` makes of `answer`, in order, and what it came to.
    fn daily(
        ask: DailyAsk,
        answer: impl Fn(&DailyAsk) -> Result<Vec<Kline>, ProviderError>,
    ) -> (Vec<DailyAsk>, Result<Daily, HistoryGap>) {
        let asked = RefCell::new(Vec::new());
        let result = fetch_daily(&ask, |ask| {
            asked.borrow_mut().push(*ask);
            answer(ask)
        });
        (asked.into_inner(), result)
    }

    #[test]
    fn a_long_span_is_a_time_range_only_where_the_venue_pages_back() {
        assert_eq!(
            daily_ask(DataSource::Binance, MAX_BARS + 1),
            DailyAsk::Range
        );
        for source in [
            DataSource::CoinGecko,
            DataSource::Polymarket,
            DataSource::DexScreener,
        ] {
            assert_eq!(
                daily_ask(source, MAX_BARS + 1),
                DailyAsk::Newest(MAX_BARS),
                "{source:?}: asked for what it has, not for a range it refuses"
            );
        }
        for source in DataSource::ALL {
            assert_eq!(daily_ask(source, 30), DailyAsk::Newest(30), "{source:?}");
            assert_eq!(
                daily_ask(source, MAX_BARS),
                DailyAsk::Newest(MAX_BARS),
                "{source:?}"
            );
        }
    }

    #[test]
    fn a_failure_is_the_gap_its_kind_says() {
        let transport = |status| ErrorKind::Transport(http::Error::Status(status));
        let cases = [
            (ErrorKind::RateLimited, HistoryGap::Unreachable),
            (transport(503), HistoryGap::Unreachable),
            (
                ErrorKind::Transport(http::Error::Network("reset".into())),
                HistoryGap::Unreachable,
            ),
            (ErrorKind::Interrupted, HistoryGap::Unreachable),
            (ErrorKind::MissingKey, HistoryGap::NoKey),
            (ErrorKind::Unauthorized, HistoryGap::Denied),
            (ErrorKind::NotInPlan, HistoryGap::Denied),
            (ErrorKind::Blocked, HistoryGap::Blocked),
            (ErrorKind::UnknownSymbol, HistoryGap::NotListed),
            (ErrorKind::NoData, HistoryGap::NotListed),
            (ErrorKind::NoOlderData, HistoryGap::NotListed),
            (
                ErrorKind::NotOnFeed {
                    symbol: "AAPL".into(),
                    feed: "iex".into(),
                },
                HistoryGap::NotListed,
            ),
            (ErrorKind::NoTimeRange, HistoryGap::NotListed),
            (transport(400), HistoryGap::Refused),
            (ErrorKind::Malformed("html".into()), HistoryGap::Refused),
            (ErrorKind::Refused(None), HistoryGap::Refused),
            (ErrorKind::Unisolated, HistoryGap::Refused),
        ];
        for (kind, gap) in cases {
            assert_eq!(gap_of(&error(kind.clone())), gap, "{kind:?}");
        }
    }

    #[test]
    fn a_failed_request_for_the_newest_leaves_the_asset_without_candles_for_its_reason() {
        let (asked, result) = daily(DailyAsk::Newest(30), |_| {
            Err(error(ErrorKind::UnknownSymbol))
        });
        assert_eq!(
            asked,
            [DailyAsk::Newest(30)],
            "nothing else to fall back on"
        );
        assert_eq!(result, Err(HistoryGap::NotListed));
        let (_, result) = daily(DailyAsk::Newest(30), |_| Ok(Vec::new()));
        assert_eq!(
            result,
            Err(HistoryGap::NotListed),
            "no candles is no listing"
        );
    }

    #[test]
    fn a_range_that_fails_for_a_passing_reason_falls_back_to_candles_cut_short_and_asked_again() {
        let (asked, result) = daily(DailyAsk::Range, |ask| match ask {
            DailyAsk::Range => Err(error(ErrorKind::RateLimited)),
            DailyAsk::Newest(_) => Ok(flat(1, 3)),
        });
        assert_eq!(asked, [DailyAsk::Range, DailyAsk::Newest(MAX_BARS)]);
        let daily = result.unwrap();
        assert_eq!(daily.bars, flat(1, 3));
        assert_eq!(daily.shortened, Some(HistoryGap::CutShort));
        assert!(HistoryGap::CutShort.is_retried());
    }

    #[test]
    fn a_range_that_answers_nothing_falls_back_to_candles_that_start_late_for_good() {
        let (asked, result) = daily(DailyAsk::Range, |ask| match ask {
            DailyAsk::Range => Ok(Vec::new()),
            DailyAsk::Newest(_) => Ok(flat(1, 3)),
        });
        assert_eq!(asked, [DailyAsk::Range, DailyAsk::Newest(MAX_BARS)]);
        let daily = result.unwrap();
        assert_eq!(daily.bars, flat(1, 3));
        assert_eq!(daily.shortened, Some(HistoryGap::StartsLate));
    }

    #[test]
    fn a_range_and_its_fallback_that_both_fail_give_the_fallbacks_reason() {
        let (asked, result) = daily(DailyAsk::Range, |ask| match ask {
            DailyAsk::Range => Err(error(ErrorKind::RateLimited)),
            DailyAsk::Newest(_) => Err(error(ErrorKind::UnknownSymbol)),
        });
        assert_eq!(asked, [DailyAsk::Range, DailyAsk::Newest(MAX_BARS)]);
        assert_eq!(result, Err(HistoryGap::NotListed));
    }

    #[test]
    fn a_range_that_answers_is_whole_and_asked_once() {
        let (asked, result) = daily(DailyAsk::Range, |_| Ok(flat(1, 5)));
        assert_eq!(asked, [DailyAsk::Range]);
        assert_eq!(result, Ok(Daily::whole(flat(1, 5))));
    }
}
