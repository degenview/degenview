//! A currency pair's days. Yahoo's daily row for a pair is none of the app's: it holds London's
//! day, midnight to midnight, where a pair's trading day runs from 17:00 New York, and its close is
//! about its own open (see [`FALSE_CLOSES_FROM`]). So the days are made from Yahoo's hours, which
//! nest in the trading day and reach back two years. Older days are Yahoo's rows, and so is one
//! whose hours are mostly missing ([`FEWEST_HOURS`]).
//!
//! An open chart asks for all its days every few seconds, and two years of hours are a megabyte.
//! So the finished days are kept ([`Kept`]) and the next request is for the hours of the newest.

use super::Yahoo;
use super::daily::flatten_priceless;
use super::klines::{DAY_MS, close_ms, earliest_start_ms, lead_ms};
use crate::error::ProviderError;
use degenview_market_core::lock::lock;
use degenview_market_core::market::bucket::Grid;
use degenview_market_core::market::contract::ContractKind;
use degenview_market_core::market::session::forex;
use degenview_market_core::{DataSource, Kline, Timeframe};
use std::collections::HashMap;
use std::ops::{Range, RangeInclusive};

/// How long kept days are shown before all of them are asked for again.
const KEEP_MS: i64 = 12 * 3_600_000;

/// How many calendar days before today's are asked for again with it: Yahoo may still correct the
/// hours of the last few. Friday's are asked for until the week opens on Sunday evening.
const UNSETTLED_DAYS: i64 = 3;

/// A settled day with fewer hours than this is Yahoo's row instead, where there is one. A day has 24
/// (22 to 24 in Yahoo's answers). With hours taken out of 4,872 whole days (measured 2027-01-01), the
/// row came nearer to TradingView's candle once more than eight were missing.
const FEWEST_HOURS: usize = 16;

/// The date, 4 August 2010, from which Yahoo's rows close about where they open, whatever the day
/// did: 97 % of them within a tenth of the day's range, in all 28 pairs, and one in ten, by chance,
/// before it (measured 2027-01-01 on the pairs' whole history). The two are seldom equal: outside
/// 2022 to 2025 at most three rows in twenty close at their very open.
const FALSE_CLOSES_FROM: i64 = 14_825;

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
    /// The days of the pair `symbol`, oldest first, from the one that holds `asked.start` to the
    /// last that opens before `until`.
    pub(super) fn pair_days(
        &self,
        symbol: &str,
        grid: Grid,
        asked: Range<i64>,
        until: i64,
        now: i64,
    ) -> Result<Vec<Kline>, ProviderError> {
        let first = asked.start.div_euclid(DAY_MS);
        let today = grid.trading_day(now);
        let last = today.min((until - 1).div_euclid(DAY_MS));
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
        // The rows of the whole range, where some of its days are rows: one request brings them
        // all, and those of the later days stand in for missing hours.
        let mut rows = None;
        let mut held = match kept {
            Some(kept) => kept,
            None => {
                let mut days = Vec::new();
                if first < hourly {
                    days = self.rows_of(symbol, grid, first..=last, now)?;
                    rows = Some(days.clone());
                    days.retain(|day| date(day) < hourly);
                }
                Kept {
                    dates: first..=first.max(hourly) - 1,
                    days,
                    asked_at: now,
                }
            }
        };
        let settled = today - UNSETTLED_DAYS;
        let missing = held.dates.end() + 1;
        if missing <= last {
            let (mut days, holed) = self.days_of_hours(symbol, grid, missing..=last, now)?;
            let holed: Vec<i64> = holed.into_iter().filter(|day| *day <= settled).collect();
            if let (Some(from), Some(to)) = (holed.first(), holed.last()) {
                let rows = match rows {
                    Some(rows) => rows,
                    None => self.rows_of(symbol, grid, *from..=*to, now)?,
                };
                for row in rows.into_iter().filter(|row| holed.contains(&date(row))) {
                    days.retain(|day| date(day) != date(&row));
                    days.push(row);
                }
                days.sort_by_key(|day| day.open_time);
            }
            held.days.extend(days);
        }
        let mut days = held.days.clone();
        days.retain(|day| (first..=last).contains(&date(day)));
        // A range that ended earlier is one of the past: it says nothing of the newest days.
        if last == today {
            // No further than the answer: days it lacks may only be late.
            let through = held.days.last().map(|day| date(day).min(settled));
            if let Some(through) = through.filter(|through| through >= held.dates.start()) {
                held.dates = *held.dates.start()..=through;
                held.days.retain(|day| date(day) <= through);
                lock(&self.pair_days).insert(symbol.to_owned(), held);
            }
        }
        Ok(days)
    }

    /// The days of `dates` made from Yahoo's hours, and the trading days with too few hours or none.
    fn days_of_hours(
        &self,
        symbol: &str,
        grid: Grid,
        dates: RangeInclusive<i64>,
        now: i64,
    ) -> Result<(Vec<Kline>, Vec<i64>), ProviderError> {
        let hour = Timeframe::HOUR_1;
        let opens = forex::day_open_ms(*dates.start());
        let ends = forex::day_open_ms(dates.end() + 1).min(now);
        let (hours, _) = self.fetch_window(symbol, hour, grid, opens..ends, ends, now)?;
        let mut hours = grid.retain_traded(hours, hour);
        flatten_priceless(symbol, &mut hours);
        hours.sort_by_key(|hour| hour.open_time);
        hours.dedup_by_key(|hour| hour.open_time);
        let mut count: HashMap<i64, usize> = HashMap::new();
        for hour in &hours {
            *count.entry(grid.trading_day(hour.open_time)).or_default() += 1;
        }
        let mut days = grid.fold(&hours, Timeframe::DAY_1, false);
        for day in &mut days {
            // As every daily bar from Yahoo is written, at its date.
            day.open_time = grid.dated_ms(day.open_time);
            day.close_time = close_ms(Timeframe::DAY_1, grid, day.open_time);
        }
        let holed = dates
            .filter(|day| forex::is_trading_day(*day))
            .filter(|day| count.get(day).is_none_or(|hours| *hours < FEWEST_HOURS))
            .collect();
        Ok((days, holed))
    }

    /// The days of `dates` as Yahoo's rows have them, without one whose close cannot be told yet.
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
        flatten_priceless(symbol, &mut rows);
        rows.sort_by_key(|row| row.open_time);
        rows.dedup_by_key(|row| row.open_time);
        close_at_the_next_open(&mut rows);
        rows.retain(|row| dates.contains(&date(row)));
        Ok(rows)
    }
}

/// The date a daily bar stands for, in days since the epoch.
fn date(day: &Kline) -> i64 {
    day.open_time.div_euclid(DAY_MS)
}

/// Gives each of Yahoo's `rows` with a false close ([`FALSE_CLOSES_FROM`]) the price the next row
/// opens at, which is the same moment, midnight in London, and drops a last one that has no next.
///
/// Over a weekend that is Monday's open: where it lies outside Friday's range the close is the high
/// or the low, and where it lies inside, the gap over the weekend is gone from the chart.
fn close_at_the_next_open(rows: &mut Vec<Kline>) {
    for i in 1..rows.len() {
        let next = rows[i].open;
        let row = &mut rows[i - 1];
        if date(row) >= FALSE_CLOSES_FROM {
            row.close = next.max(row.low).min(row.high);
        }
    }
    rows.pop_if(|last| date(last) >= FALSE_CLOSES_FROM);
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

    /// What Yahoo answered on 31 December 2026, in rows of stamp, open, high, low and close:
    /// `GBPCHF=X` around the end of its reach, both clock changes of 2026, its hole of 4 May, the
    /// turn of the year, and days of 2005, 2008 and 2012; `USDJPY=X` around its hole of 2 February.
    const CAPTURED: &str = include_str!("testdata/pair_days.json");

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
            let path = request.url.split('?').next().expect("path");
            let symbol = path.rsplit('/').next().expect("symbol").replace("%3D", "=");
            let rows: Vec<&Value> = self.rows[&symbol][&interval]
                .as_array()
                .expect("rows")
                .iter()
                .filter(|row| period.contains(&row[0].as_i64().expect("stamp")))
                .collect();
            let column = |i: usize| rows.iter().map(|row| row[i].clone()).collect::<Vec<_>>();
            let body = json!({"chart": {"error": null, "result": [{
                "meta": {"symbol": symbol, "currency": &symbol[3..6], "exchangeName": "CCY",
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
        yahoo_with(now_s, captured())
    }

    fn captured() -> Value {
        serde_json::from_str(CAPTURED).expect("captured rows")
    }

    fn yahoo_with(now_s: i64, rows: Value) -> (Yahoo, Rig, Arc<Host>) {
        let rig = Rig::new();
        rig.clock
            .advance(Duration::from_millis((now_s * 1_000 - Rig::NOON) as u64));
        let host = Arc::new(Host {
            rows,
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
        between_of(yahoo, &pair(), dates)
    }

    fn between_of(yahoo: &Yahoo, pair: &VenueSymbol, dates: Range<i64>) -> Vec<Kline> {
        let request = CandleRequest::between(
            pair,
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

    /// Yahoo's row of `date`, as it came.
    fn row(date: i64) -> [f64; 4] {
        let rows = captured();
        let rows = rows["GBPCHF=X"]["1d"].as_array().expect("rows").clone();
        let row = rows
            .iter()
            .find(|row| (row[0].as_i64().expect("stamp") + 7_200) / 86_400 == date)
            .expect("row");
        [1, 2, 3, 4].map(|i| row[i].as_f64().expect("price"))
    }

    /// Until August 2010 Yahoo's rows had closes of their own, which stay, also on a Friday that
    /// closed nearer to its open than to Monday's (5 September 2008, a gap of 80 % of its range).
    #[test]
    fn a_row_with_a_close_of_its_own_keeps_it() {
        let (yahoo, _, _) = yahoo_at(NOW);
        for (from, count) in [(date(2005, 3, 7), 5), (date(2008, 9, 4), 3)] {
            let days = between(&yahoo, from..from + 5);
            assert_eq!(days.len(), count);
            for day in &days {
                let close = row(super::date(day))[3];
                assert!((close - day.close).abs() < 1e-4, "{day:?}");
            }
        }
    }

    /// Friday 4 May 2012 closes at its own open in Yahoo's row, and the week after it opened over
    /// Friday's high: Friday closes at the nearest price it had.
    #[test]
    fn a_friday_before_a_gap_closes_within_its_own_range() {
        let (yahoo, _, _) = yahoo_at(NOW);
        let friday = date(2012, 5, 4);
        let days = between(&yahoo, friday..friday + 4);
        let [open, high, _, close] = row(friday);
        assert_eq!(open, close);
        assert_eq!(dates(&days), [friday, friday + 3]);
        assert!(days[1].open > days[0].high);
        assert_eq!(days[0].close, days[0].high);
        assert!((days[0].high - high).abs() < 1e-4);
    }

    /// Yahoo has 3 hours of USDJPY's 2 February 2026, so its row stands in; and 18 of every pair's
    /// 4 May, which make a day as near to TradingView's as the row does.
    #[test]
    fn a_day_with_few_hours_is_yahoos_row() {
        let (yahoo, _, host) = yahoo_at(NOW);
        let dollar = VenueSymbol::new(DataSource::Yahoo, "USDJPY=X");
        let days = between_of(&yahoo, &dollar, date(2026, 1, 30)..date(2026, 2, 4));
        let expected = [date(2026, 1, 30), date(2026, 2, 2), date(2026, 2, 3)];
        assert_eq!(dates(&days), expected);
        // The row's open, high and low, and the open of the row of the 3rd.
        assert_eq!(prices(&days[1]), [155.135, 155.685, 154.569, 155.503]);
        let intervals: Vec<String> = host.asked().into_iter().map(|ask| ask.0).collect();
        assert_eq!(intervals, ["1h", "1d"]);

        let days = between(&yahoo, date(2026, 5, 4)..date(2026, 5, 6));
        assert_eq!(days.len(), 2);
        let intervals: Vec<String> = host.asked().into_iter().map(|ask| ask.0).collect();
        assert_eq!(intervals, ["1h"]);
    }

    /// A row or an hour of a price and nothing else has no low of 0.
    #[test]
    fn a_price_alone_is_no_low_of_zero() {
        let mut rows = captured();
        for (interval, stamp) in [("1h", 1_798_639_200), ("1d", 1_220_486_400)] {
            let rows = rows["GBPCHF=X"][interval].as_array_mut().expect("rows");
            let near = |row: &&mut Value| row[0].as_i64().expect("stamp") >= stamp;
            let row = rows.iter_mut().find(near).expect("row");
            for i in [1, 2, 3] {
                row[i] = json!(0.0);
            }
        }
        let (yahoo, _, _) = yahoo_with(NOW, rows);
        for from in [date(2008, 9, 4), date(2026, 12, 28)] {
            let days = between(&yahoo, from..from + 5);
            assert!(days.len() >= 3);
            assert!(days.iter().all(|day| day.low > 1.0), "{days:?}");
        }
    }

    /// A chart of weeks or months loads with one request for the rows of all its days and one for
    /// the hours of the last two years, and a poll is one request for the hours of the last days.
    #[test]
    fn weeks_and_months_load_with_two_requests_and_poll_with_one() {
        for timeframe in [Timeframe::DAY_1, Timeframe::WEEK_1, Timeframe::MONTH_1] {
            let (yahoo, rig, host) = yahoo_at(NOW);
            let pair = pair();
            let request = CandleRequest::latest(&pair, timeframe, 500);
            yahoo.fetch_candles(&request).expect("load");
            let intervals: Vec<String> = host.asked().into_iter().map(|ask| ask.0).collect();
            assert_eq!(intervals, ["1d", "1h"], "{timeframe:?}");
            rig.clock.advance(Duration::from_secs(5));
            yahoo.fetch_candles(&request).expect("poll");
            let asked = host.asked();
            assert_eq!(asked.len(), 1, "{timeframe:?}");
            assert_eq!(asked[0].0, "1h");
            assert!(asked[0].1.end - asked[0].1.start <= 9 * 86_400);
        }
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
