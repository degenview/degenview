use crate::error::{ErrorKind, ProviderError};
use crate::ports::fakes::Rig;
use crate::venue::candles::CandleRequest;
use crate::venue::quotes::QuoteRequest;
use crate::venues::Venues;
use degenview_market_core::exchange::Market;
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};

const DAY: i64 = 86_400_000;

fn bar(day: i64, close: f64) -> Kline {
    Kline {
        open_time: day * DAY,
        close_time: day * DAY + DAY - 1,
        open: close,
        high: close,
        low: close,
        close,
        volume: 1.0,
    }
}

fn ratio() -> VenueSymbol {
    VenueSymbol::new(DataSource::Formula, "BTCUSDT/ETHUSDT")
}

fn rig() -> Rig {
    let rig = Rig::new();
    rig.legs.answer(
        "BINANCE:BTCUSDT",
        Ok(vec![bar(1, 10.0), bar(2, 20.0), bar(3, 40.0)]),
    );
    rig.legs.answer(
        "BINANCE:ETHUSDT",
        Ok(vec![bar(1, 5.0), bar(2, 5.0), bar(3, 8.0)]),
    );
    rig
}

#[test]
fn candles_are_made_from_the_legs_and_cut_to_the_count() {
    let rig = rig();
    let venues = Venues::new(&rig.context());
    let symbol = ratio();
    let candles = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 2))
        .unwrap();
    assert_eq!(
        candles.iter().map(|c| c.close).collect::<Vec<_>>(),
        [4.0, 5.0]
    );
    let mut asked = rig.legs.asked();
    asked.sort();
    assert_eq!(asked, ["BINANCE:BTCUSDT 1d 2", "BINANCE:ETHUSDT 1d 2"]);
}

#[test]
fn a_legs_failure_is_the_formulas() {
    let rig = rig();
    rig.legs.answer(
        "BINANCE:ETHUSDT",
        Err(ProviderError::new(
            DataSource::Binance,
            ErrorKind::RateLimited,
        )),
    );
    let venues = Venues::new(&rig.context());
    let symbol = ratio();
    let error = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 3))
        .unwrap_err();
    assert!(error.is_rate_limited());
}

#[test]
fn a_leg_with_no_time_range_has_nothing_older() {
    let rig = rig();
    rig.legs.answer(
        "BINANCE:ETHUSDT",
        Err(ProviderError::new(
            DataSource::Binance,
            ErrorKind::NoTimeRange,
        )),
    );
    let venues = Venues::new(&rig.context());
    let symbol = ratio();
    let candles = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::between(
            &symbol,
            Timeframe::DAY_1,
            0,
            DAY,
            3,
        ))
        .unwrap();
    assert!(candles.is_empty());
}

#[test]
fn a_price_is_the_newest_day_against_the_one_before() {
    let rig = rig();
    let venues = Venues::new(&rig.context());
    let requests = [
        QuoteRequest::plain(DataSource::Formula, "BTCUSDT/ETHUSDT"),
        QuoteRequest::plain(DataSource::Formula, "BTCUSDT*2"),
        QuoteRequest::plain(DataSource::Formula, "not+a+(formula"),
    ];
    let outcome = venues
        .venue(DataSource::Formula)
        .quotes()
        .unwrap()
        .fetch_quotes(Market::Spot, &requests)
        .unwrap()
        .outcome;
    let ratio = outcome.quotes["BINANCE:BTCUSDT/BINANCE:ETHUSDT"];
    assert_eq!((ratio.price, ratio.previous_day_price), (5.0, Some(4.0)));
    assert_eq!(outcome.quotes["BINANCE:BTCUSDT*2"].price, 80.0);
    assert_eq!(outcome.rejected.len(), 1);
    // Bitcoin, in both, is asked once.
    assert_eq!(rig.legs.asked().len(), 2);
}

#[test]
fn a_market_still_trading_is_paged_back_to_where_a_shut_one_ended() {
    let rig = Rig::new();
    // The share's last day is the third; the coin has traded for five since.
    rig.legs.answer(
        "YAHOO:AAPL",
        Ok((1..=3).map(|day| bar(day, 100.0)).collect()),
    );
    rig.legs.answer(
        "BINANCE:BTCUSDT",
        Ok((1..=8).map(|day| bar(day, 10.0)).collect()),
    );
    let venues = Venues::new(&rig.context());
    let symbol = VenueSymbol::new(DataSource::Formula, "YAHOO:AAPL/BTCUSDT");
    let candles = venues
        .venue(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 3))
        .unwrap();
    assert_eq!(
        candles
            .iter()
            .map(|c| c.open_time / DAY)
            .collect::<Vec<_>>(),
        [1, 2, 3]
    );
    assert_eq!(rig.legs.asked().len(), 3);
}
