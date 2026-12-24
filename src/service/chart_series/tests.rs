use super::*;
use crate::service::LiveCandles;

const HOUR: i64 = 3_600_000;

fn candle(open_time: i64) -> Kline {
    Kline {
        open_time,
        close_time: open_time + HOUR - 1,
        open: 1.0,
        high: 2.0,
        low: 0.5,
        close: 1.5,
        volume: 1.0,
    }
}

#[test]
fn a_candle_forming_when_a_held_answer_was_given_is_not_kept_as_closed() {
    let market = VenueSymbol::new(DataSource::Binance, "HELDANSWERUSDT");
    let now = crate::clock::now_ms();
    // The provider gave these two hours ago, when the second candle had half an hour to run.
    let first = now - 3 * HOUR - HOUR / 2;
    let answer = vec![candle(first), candle(first + HOUR)];
    fetch(&market, Timeframe::HOUR_1, 2, || {
        Ok(LiveCandles {
            age: Duration::from_secs(2 * 3_600),
            ..answer.into()
        })
    })
    .unwrap();
    let key = store_key(&market, Timeframe::HOUR_1).unwrap();
    assert!(lock(&STORE).vouches_for(&key, first));
    assert!(!lock(&STORE).vouches_for(&key, first + HOUR));
}
