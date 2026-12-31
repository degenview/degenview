//! A currency pair's days. Yahoo's daily row for a pair is none of the app's: it holds London's
//! day, midnight to midnight, where a pair's trading day runs from 17:00 New York, and its close is
//! about its own open (measured 2026-12-31, see [`close_at_the_next_open`]). So the days are made
//! from Yahoo's hours, which nest in the trading day and reach back two years, and only older ones
//! are Yahoo's rows.
//!
//! An open chart asks for all its days every few seconds, and two years of hours are a megabyte.
//! So the finished days are kept ([`Kept`]) and the next request is for the hours of the newest.

use super::Yahoo;
use super::klines::{DAY_MS, close_ms, earliest_start_ms, lead_ms};
use crate::error::ProviderError;
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::contract::ContractKind;
use degenview_market_core::market::session::forex;
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::ops::{Range, RangeInclusive};

/// How long kept days are shown before all of them are asked for again.
const KEEP_MS: i64 = 12 * 3_600_000;

/// How many calendar days before today's are asked for again with it: Yahoo may still correct the
/// hours of the last few. Friday's are asked for until the week opens on Sunday evening.
const UNSETTLED_DAYS: i64 = 3;

/// How far past the last day wanted of Yahoo's rows they are asked for: to the next one over a
/// weekend and a holiday.
const NEXT_ROW_DAYS: i64 = 5;

/// The finished days of a pair, oldest first.
#[derive(Clone)]
pub(super) struct Kept {
    /// The dates they stand for, a date of no trading included.
    dates: RangeInclusive<i64>,
    days: Vec<Kline>,
    /// When the oldest of them were asked for.
    asked_at: i64,
}

/// Whether the days of `symbol` are made here.
pub(super) fn is_pair(symbol: &str) -> bool {
    DataSource::Yahoo
        .contract(symbol)
        .is_some_and(|contract| contract.kind == ContractKind::Currency)
}

impl Yahoo {
    /// The newest `limit` days of the pair `symbol`, oldest first, from the one that holds
    /// `asked.start` to the last that opens before `until`.
    pub(super) fn pair_days(
        &self,
        symbol: &str,
        grid: Grid,
        asked: Range<i64>,
        until: i64,
        limit: usize,
        now: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let first = asked.start.div_euclid(DAY_MS);
        let last = grid.trading_day(now).min((until - 1).div_euclid(DAY_MS));
        // A range is asked for from far before the days it is to hold, for a daily row costs
        // little. An hour of each of its days does not, so only as many days are asked for.
        let near = first.max(last - weekdays_span(limit));
        let mut days = self.days_of(symbol, grid, near..=last, now)?;
        if days.len() < limit && near > first {
            days = self.days_of(symbol, grid, first..=last, now)?;
        }
        Ok(days)
    }

    fn days_of(
        &self,
        symbol: &str,
        grid: Grid,
        dates: RangeInclusive<i64>,
        now: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let (first, last) = dates.into_inner();
        if first > last {
            return Ok(Vec::new());
        }
        let kept = lock(&self.pair_days)
            .get(symbol)
            .filter(|kept| *kept.dates.start() <= first)
            .filter(|kept| (0..KEEP_MS).contains(&(now - kept.asked_at)))
            .cloned();
        // The first day all of whose hours Yahoo serves.
        let hourly = grid
            .trading_day(earliest_start_ms(Timeframe::HOUR_1, now) + lead_ms(Timeframe::HOUR_1))
            + 1;
        let mut held = match kept {
            Some(kept) => kept,
            None => Kept {
                dates: first..=first.max(hourly) - 1,
                days: if first < hourly {
                    self.rows_of(symbol, grid, first..=last.min(hourly - 1), now)?
                } else {
                    Vec::new()
                },
                asked_at: now,
            },
        };
        let missing = held.dates.end() + 1;
        if missing <= last {
            held.days
                .extend(self.days_of_hours(symbol, grid, missing..=last, now)?);
        }
        let mut days = held.days.clone();
        days.retain(|day| (first..=last).contains(&day.open_time.div_euclid(DAY_MS)));
        let today = grid.trading_day(now);
        // A range that ended earlier is one of the past: it says nothing of the newest days.
        if last == today {
            // No further than the answer: days it lacks may only be late.
            let newest = held.days.last().map(|day| day.open_time.div_euclid(DAY_MS));
            let through = newest.map(|newest| newest.min(today - UNSETTLED_DAYS));
            if let Some(through) = through.filter(|through| through >= held.dates.start()) {
                held.dates = *held.dates.start()..=through;
                held.days
                    .retain(|day| day.open_time.div_euclid(DAY_MS) <= through);
                lock(&self.pair_days).insert(symbol.to_owned(), held);
            }
        }
        Ok(days)
    }

    /// The days of `dates` made from Yahoo's hours.
    fn days_of_hours(
        &self,
        symbol: &str,
        grid: Grid,
        dates: RangeInclusive<i64>,
        now: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let hour = Timeframe::HOUR_1;
        let opens = forex::day_open_ms(*dates.start());
        let ends = forex::day_open_ms(dates.end() + 1).min(now);
        let (mut hours, _) = self.fetch_window(symbol, hour, grid, opens..ends, ends, now)?;
        hours.sort_by_key(|hour| hour.open_time);
        hours.dedup_by_key(|hour| hour.open_time);
        let mut days = grid.fold(&hours, Timeframe::DAY_1, false);
        for day in &mut days {
            // As every daily bar from Yahoo is written, at its date.
            day.open_time = grid.dated_ms(day.open_time);
            day.close_time = close_ms(Timeframe::DAY_1, grid, day.open_time);
        }
        Ok(days)
    }

    /// The days of `dates` as Yahoo's rows have them.
    fn rows_of(
        &self,
        symbol: &str,
        grid: Grid,
        dates: RangeInclusive<i64>,
        now: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let day = Timeframe::DAY_1;
        // A row is stamped at midnight in London, in summer an hour before its date begins.
        let from = (dates.start() - 1).saturating_mul(DAY_MS);
        let to = ((dates.end() + 1 + NEXT_ROW_DAYS) * DAY_MS).min(now);
        let (rows, _) = self.fetch_window(symbol, day, grid, from..to, to, now)?;
        let mut rows = grid.retain_traded(rows, day);
        rows.sort_by_key(|row| row.open_time);
        rows.dedup_by_key(|row| row.open_time);
        close_at_the_next_open(&mut rows);
        rows.retain(|row| dates.contains(&row.open_time.div_euclid(DAY_MS)));
        Ok(rows)
    }
}

/// How many calendar days back `count` weekdays lie at the most.
fn weekdays_span(count: usize) -> i64 {
    (count as i64 * 7 + 4) / 5 + 2
}

/// Gives each of Yahoo's `rows` that needs one the close it had: the price the next row opens at,
/// which is the same moment, midnight in London.
///
/// Nearly every row since 2011 ends about where it opens, whatever the day did (measured 2026-12-31
/// on twelve pairs from September 2024: half of them end over 45 % of the day's range away from
/// TradingView's close, which the next row's open misses by 8 %). Those before 2009 have a close of
/// their own, and the two years between are mixed, so a row is judged by which of the two its close
/// is nearer to.
/// Over a weekend the next open may lie outside the day: the close is then the high or the low.
fn close_at_the_next_open(rows: &mut [Kline]) {
    for i in 1..rows.len() {
        let next = rows[i].open;
        let row = &mut rows[i - 1];
        if (row.close - row.open).abs() < (row.close - next).abs() {
            row.close = next.max(row.low).min(row.high);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::fakes::Rig;
    use crate::ports::http::{Answer, Error, Http, Request};
    use crate::venue::candles::{CandleRequest, CandleSource};
    use degenview_market_core::VenueSymbol;
    use degenview_market_core::calendar::days_from_civil;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    /// What Yahoo answered for `GBPCHF=X` on 31 December 2026, in rows of stamp, open, high, low
    /// and close: hours around the end of its reach, both clock changes of 2026 and the turn of
    /// the year, and days around the same moments and in 2005.
    const CAPTURED: &str = include_str!("testdata/gbpchf.json");

    /// Yahoo with the captured rows: a request is answered those of the period it names, and
    /// refused where hours are asked for from further back than Yahoo serves them.
    struct Host {
        rows: Value,
        now_s: i64,
        asked: Mutex<Vec<(String, Range<i64>)>>,
        refuses: Mutex<bool>,
    }

    impl Host {
        fn asked(&self) -> Vec<(String, Range<i64>)> {
            std::mem::take(&mut *lock(&self.asked))
        }
    }

    impl Http for Host {
        fn get(&self, _: &Request<'_>) -> Result<String, Error> {
            Err(Error::Status(404))
        }

        fn get_bytes(&self, _: &Request<'_>) -> Result<Vec<u8>, Error> {
            Err(Error::Status(404))
        }

        fn post_json(&self, _: &Request<'_>, _: &str) -> Result<Answer, Error> {
            Err(Error::Status(404))
        }

        fn get_raw(&self, request: &Request<'_>) -> Result<Answer, Error> {
            let named = |name: &str| {
                let rest = request.url.split(name).nth(1).expect(name);
                rest.split('&').next().expect(name).to_owned()
            };
            let interval = named("interval=");
            let stamp = |name: &str| named(name).parse::<i64>().expect("stamp");
            let period = stamp("period1=")..stamp("period2=");
            lock(&self.asked).push((interval.clone(), period.clone()));
            if *lock(&self.refuses) {
                return Err(Error::Network("down".into()));
            }
            assert!(interval != "1h" || period.start >= self.now_s - 730 * 86_400);
            let rows: Vec<&Value> = self.rows[&interval]
                .as_array()
                .expect("rows")
                .iter()
                .filter(|row| period.contains(&row[0].as_i64().expect("stamp")))
                .collect();
            let column = |i: usize| rows.iter().map(|row| row[i].clone()).collect::<Vec<_>>();
            let body = json!({"chart": {"error": null, "result": [{
                "meta": {"symbol": "GBPCHF=X", "currency": "CHF", "exchangeName": "CCY",
                    "instrumentType": "CURRENCY"},
                "timestamp": column(0),
                "indicators": {"quote": [{"open": column(1), "high": column(2),
                    "low": column(3), "close": column(4), "volume": vec![0; rows.len()]}]},
            }]}});
            Ok(Answer {
                status: 200,
                body: body.to_string(),
                set_cookies: Vec::new(),
            })
        }
    }

    /// Yahoo at `now_s`, its clock and the host behind it.
    fn yahoo_at(now_s: i64) -> (Yahoo, Rig, Arc<Host>) {
        let rig = Rig::new();
        rig.clock
            .advance(Duration::from_millis((now_s * 1_000 - Rig::NOON) as u64));
        let host = Arc::new(Host {
            rows: serde_json::from_str(CAPTURED).expect("captured rows"),
            now_s,
            asked: Mutex::default(),
            refuses: Mutex::default(),
        });
        let mut context = rig.context();
        context.http = host.clone();
        (Yahoo::new(&context), rig, host)
    }

    fn pair() -> VenueSymbol {
        VenueSymbol::new(DataSource::Yahoo, "GBPCHF=X")
    }

    fn date(year: i64, month: i64, day: i64) -> i64 {
        days_from_civil(year, month, day)
    }

    fn dates(days: &[Kline]) -> Vec<i64> {
        days.iter().map(|day| day.open_time / DAY_MS).collect()
    }

    fn prices(day: &Kline) -> [f64; 4] {
        [day.open, day.high, day.low, day.close]
    }

    /// 13:00 UTC on 31 December 2026, when the rows were captured.
    const NOW: i64 = 1_798_722_000;

    fn between(yahoo: &Yahoo, dates: Range<i64>) -> Vec<Kline> {
        let pair = pair();
        let request = CandleRequest::between(
            &pair,
            Timeframe::DAY_1,
            dates.start * DAY_MS,
            dates.end * DAY_MS,
            500,
        );
        yahoo.fetch_candles(&request).expect("days")
    }

    /// The day Yahoo's own row got wrong: from 17:00 New York on the 29th to 17:00 on the 30th,
    /// where its row of the 30th has a high of 1.10489 and closes at 1.10470. TradingView
    /// (`FX_IDC:GBPCHF`) has a high of 1.106 and a close of 1.10228.
    #[test]
    fn a_day_is_made_of_the_hours_from_five_in_the_evening_in_new_york() {
        let (yahoo, _, host) = yahoo_at(NOW);
        let days = between(&yahoo, date(2026, 12, 28)..date(2027, 1, 1));
        assert_eq!(
            dates(&days),
            (date(2026, 12, 28)..=date(2026, 12, 31)).collect::<Vec<_>>()
        );
        assert_eq!(prices(&days[2]), [1.10484, 1.106, 1.10175, 1.10244]);
        assert_eq!(days[2].close_time, days[3].open_time - 1);
        let asked = host.asked();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].0, "1h");
    }

    /// New York changes its clocks on 8 March and 1 November 2026, London on 29 March and 25
    /// October: every week around them has its five days of 24 hours, with no Sunday and no gap.
    #[test]
    fn the_weeks_around_a_clock_change_have_five_days() {
        for (from, to) in [
            (date(2026, 3, 2), date(2026, 3, 14)),
            (date(2026, 10, 26), date(2026, 11, 7)),
        ] {
            let (yahoo, _, _) = yahoo_at(NOW);
            let days = between(&yahoo, from..to);
            let weekdays: Vec<i64> = (from..to)
                .filter(|day| forex::is_trading_day(*day))
                .collect();
            assert_eq!(dates(&days), weekdays);
        }
    }

    /// Friday's day has just ended, and Yahoo ends its hours with one more print at 17:00: it is no
    /// day of its own, and Friday's hours are asked for again, for Yahoo may still correct them.
    #[test]
    fn a_weekend_shows_fridays_day_and_still_asks_for_it() {
        // Friday 18 December, 17:30 New York.
        let (yahoo, _, host) = yahoo_at(1_797_633_000);
        let pair = pair();
        let request = CandleRequest::latest(&pair, Timeframe::DAY_1, 2);
        for _ in 0..2 {
            let days = yahoo.fetch_candles(&request).expect("days");
            assert_eq!(dates(&days), [date(2026, 12, 17), date(2026, 12, 18)]);
            // What a request holds before the first bar wanted is not used.
            let friday = forex::day_open_ms(date(2026, 12, 18)) - lead_ms(Timeframe::HOUR_1);
            assert!(host.asked().iter().any(|ask| ask.1.start * 1_000 <= friday));
        }
    }

    /// On Sunday evening the week's first candle is Monday's, and it goes on forming under the
    /// same date past midnight.
    #[test]
    fn sunday_evening_opens_mondays_day() {
        // Sunday 27 December, 21:00 New York, and Monday 03:00.
        for now in [1_798_423_200, 1_798_444_800] {
            let (yahoo, _, _) = yahoo_at(now);
            let days = yahoo
                .fetch_candles(&CandleRequest::latest(&pair(), Timeframe::DAY_1, 2))
                .expect("days");
            assert_eq!(dates(&days), [date(2026, 12, 25), date(2026, 12, 28)]);
        }
    }

    /// Where the hours end, two years back, the rows take over: every trading day is there once,
    /// and each row closes where the next day opens, not at its own open.
    #[test]
    fn older_days_are_yahoos_rows_and_close_where_the_next_one_opens() {
        let (yahoo, _, host) = yahoo_at(NOW);
        let hourly = Grid::Forex.trading_day(NOW * 1_000 - 716 * DAY_MS) + 1;
        let (from, to) = (hourly - 12, hourly + 5);
        let days = between(&yahoo, from..to);
        let expected: Vec<i64> = (from..to)
            .filter(|day| forex::is_trading_day(*day))
            .collect();
        assert_eq!(dates(&days), expected);
        let mut intervals: Vec<String> = host.asked().into_iter().map(|ask| ask.0).collect();
        // The last hour before the weekend is a flat one, which is asked about once more.
        intervals.dedup();
        assert_eq!(intervals, ["1d", "1h"]);
        for pair in days.windows(2) {
            let (day, next) = (&pair[0], &pair[1]);
            let gap = (next.open - day.close).abs();
            assert!(gap <= 0.4 * (day.high - day.low), "{day:?} {next:?}");
        }
    }

    /// In 2005 Yahoo's rows had closes of their own, which stay.
    #[test]
    fn a_row_with_a_close_of_its_own_keeps_it() {
        let (yahoo, _, _) = yahoo_at(NOW);
        let days = between(&yahoo, date(2005, 3, 7)..date(2005, 3, 12));
        let rows: Value = serde_json::from_str(CAPTURED).expect("rows");
        for day in &days {
            let row = rows["1d"]
                .as_array()
                .expect("rows")
                .iter()
                .find(|row| {
                    (row[0].as_i64().expect("stamp") + 7_200) / 86_400 == day.open_time / DAY_MS
                })
                .expect("row");
            assert!(
                (row[4].as_f64().expect("close") - day.close).abs() < 1e-4,
                "{day:?}"
            );
        }
        assert_eq!(days.len(), 5);
    }

    /// An open chart asks for all its days again and again: the finished ones are kept, one small
    /// request brings the rest, and the answer is the one a first request gives.
    #[test]
    fn a_chart_that_asks_again_is_answered_with_the_hours_of_the_last_days() {
        let from = date(2026, 12, 7);
        let ask = |yahoo: &Yahoo| between(yahoo, from..date(2027, 1, 1));
        let (yahoo, rig, host) = yahoo_at(NOW - 26 * 3_600);
        ask(&yahoo);
        host.asked();
        // An hour later, and the next afternoon, when what was kept has run out.
        for (later, whole) in [(1, false), (25, true)] {
            rig.clock.advance(Duration::from_secs(later * 3_600));
            let now = NOW - 26 * 3_600 + rig_hours(&rig) * 3_600;
            let got = ask(&yahoo);
            let asked = host.asked();
            assert_eq!(asked.len(), 1);
            let days_asked = (asked[0].1.end - asked[0].1.start) / 86_400;
            assert_eq!(days_asked > 20, whole, "{days_asked} days");
            assert!(whole || days_asked <= 9, "{days_asked} days");
            assert_eq!(got, ask(&yahoo_at(now).0));
        }
        // A request that fails says so and costs none of what is kept.
        *lock(&host.refuses) = true;
        let pair = pair();
        let request = CandleRequest::latest(&pair, Timeframe::DAY_1, 5);
        assert!(yahoo.fetch_candles(&request).is_err());
        *lock(&host.refuses) = false;
        assert_eq!(yahoo.fetch_candles(&request).expect("days").len(), 5);
    }

    /// Hours since the first moment of the test above.
    fn rig_hours(rig: &Rig) -> i64 {
        use crate::ports::clock::Clock;
        (rig.clock.now_ms() / 1_000 - (NOW - 26 * 3_600)) / 3_600
    }

    #[test]
    fn a_week_is_made_of_its_five_days() {
        let (yahoo, _, _) = yahoo_at(NOW);
        let days = between(&yahoo, date(2026, 12, 14)..date(2026, 12, 19));
        let weeks = yahoo
            .fetch_candles(&CandleRequest::latest(&pair(), Timeframe::WEEK_1, 3))
            .expect("weeks");
        let week = &weeks[0];
        assert_eq!(week.open, days[0].open);
        assert_eq!(week.close, days[4].close);
        assert_eq!(
            week.high,
            days.iter().map(|day| day.high).fold(0.0, f64::max)
        );
    }
}
