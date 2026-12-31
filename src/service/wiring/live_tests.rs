//! What only the exchanges can say, through the app's own wiring (the real network, proxy and
//! cache): the venues serve their candles, find their markets and name an unknown one. Each is
//! `#[ignore]`d; run them with
//! `cargo test -p degenview --lib service::wiring::live_tests -- --ignored --nocapture`.

use super::venues;
use crate::service::discovery::rank::settle;
use crate::service::{fetch_candles, fetch_klines};
use degenview_market::error::{ErrorKind, ProviderError};
use degenview_market::ports::dxlink::DxLink;
use degenview_market::venue::candles::{CandleRequest, CandleSource, TAIL_LIMIT};
use degenview_market::venue::search::{SearchResult, SymbolSearch};
use degenview_market_core::{DataSource, Kline, Timeframe, VenueSymbol};

fn symbol(source: DataSource, text: &str) -> VenueSymbol {
    VenueSymbol::new(source, text)
}

/// What the app shows for `query` on `venue`.
fn search(venue: &dyn SymbolSearch, query: &str) -> Result<Vec<SearchResult>, ProviderError> {
    Ok(settle(venue.search_tickers(query)?))
}

/// Bitvavo makes no candle before a minute's first trade, so its newest one can lag the clock
/// by a few quiet minutes.
const BITVAVO_QUIET_MS: i64 = 5 * 60_000;

/// An index's days begin before 1970: an older page asked "from 0" reaches them (`^GSPC` from
/// 1927-12-30, a day Yahoo serves).
#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_an_index_before_1970() {
    let market = symbol(DataSource::Yahoo, "^GSPC");
    let end = 0;
    let page = fetch_candles(&CandleRequest::between(
        &market,
        Timeframe::DAY_1,
        0,
        end,
        20_000,
    ))
    .expect("page");
    assert!(!page.is_empty());
    assert!(page.iter().all(|candle| candle.open_time < end));
    let first = page[0].open_time;
    println!("first day {first}, {} days before 1970", page.len());
    // 1928-01-01: the first day is the 1927-12-30 one, and no other index history is older.
    assert!(first < -1_325_000_000_000, "{first}");
}

/// The start of history is 1900 for every Yahoo market, so a listing newer than that (a share, a
/// future, a pair) must answer its own first day, not an error.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_the_start_of_history_of_any_market() {
    for (text, timeframe) in [
        ("AAPL", Timeframe::DAY_1),
        ("RDDT", Timeframe::DAY_1),
        ("^VIX", Timeframe::DAY_1),
        ("GC=F", Timeframe::DAY_1),
        ("EURUSD=X", Timeframe::DAY_1),
        ("AAPL", Timeframe::MINUTE_30),
    ] {
        let market = symbol(DataSource::Yahoo, text);
        let end = degenview_market_core::calendar::days_from_civil(2026, 12, 1) * 86_400_000;
        let page = fetch_candles(&CandleRequest::between(&market, timeframe, 0, end, 20_000))
            .unwrap_or_else(|error| panic!("{text} {timeframe}: {error:?}"));
        assert!(!page.is_empty(), "{text} {timeframe}");
        println!(
            "{text} {timeframe}: {} bars from {}",
            page.len(),
            page[0].open_time
        );
    }
}

#[test]
#[ignore = "needs the network"]
fn live_okx_serves_candles_pairs_and_a_chart_of_every_native() {
    let okx = &venues().okx;
    let hits = search(okx, "btc-usdt").expect("search");
    assert_eq!(hits[0].symbol, "BTC-USDT");
    assert_eq!(hits[0].quote.as_deref(), Some("USDT"));
    for native in DataSource::Okx.natives() {
        let candles = okx
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Okx, "BTC-USDT"),
                *native,
                350,
            ))
            .expect("candles");
        // Months and quarters reach back only to the market's listing.
        if *native >= Timeframe::MONTH_1 {
            assert!(candles.len() > 30, "{native}");
        } else {
            assert_eq!(candles.len(), 350, "{native}");
        }
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{native}"
        );
    }
    // A 22-minute chart of 500 candles is eleven thousand one-minute ones: 37 pages.
    let folded = okx
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Okx, "BTC-USDT"),
            Timeframe::parse("22m").unwrap(),
            500,
        ))
        .expect("folded candles");
    assert_eq!(folded.len(), 500);
    let error = okx
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Okx, "NOPE-USDT"),
            Timeframe::HOUR_1,
            5,
        ))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);
}

#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_stock_candles_search_and_prices_through_its_cookie_and_crumb() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let yahoo = &venues().yahoo;
    let hits = search(yahoo, "apple").expect("search");
    println!(
        "{:?}",
        search(yahoo, "nvda")
            .expect("nvda")
            .iter()
            .map(|hit| (hit.symbol.clone(), hit.full_symbol.clone()))
            .collect::<Vec<_>>()
    );
    assert!(hits.iter().any(|hit| hit.full_symbol == "AAPL"), "{hits:?}");
    for native in DataSource::Yahoo.natives() {
        let candles = yahoo
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Yahoo, "AAPL"),
                *native,
                200,
            ))
            .expect("candles");
        println!(
            "{native}: {} bars, first {} last {}",
            candles.len(),
            candles.first().map_or(0, |bar| bar.open_time),
            candles.last().map_or(0, |bar| bar.open_time)
        );
        assert!(!candles.is_empty(), "{native}");
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{native}"
        );
    }
    let hour = fetch_klines(DataSource::Yahoo, "AAPL", Timeframe::HOUR_1, 100).expect("1h");
    println!(
        "1h folded: {} bars, first {}",
        hour.len(),
        hour[0].open_time
    );
    let quotes = yahoo
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::Yahoo, "AAPL")],
        )
        .expect("quotes");
    println!("{:?}", quotes.outcome.quotes);
    assert!(quotes.outcome.quotes.contains_key("AAPL"));
    let nvda = yahoo
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::Yahoo, "NVDA")],
        )
        .expect("nvda");
    println!("NVDA {:?}", nvda.outcome.quotes);
    let unknown = yahoo
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Yahoo, "ZZZZNOTASYMBOL"),
            Timeframe::DAY_1,
            10,
        ))
        .unwrap_err();
    assert_eq!(unknown.kind, ErrorKind::UnknownSymbol);
}

/// A future's and a currency pair's hours are Yahoo's own: on the whole hour, from as far back as
/// two years (its half hours reach 59 days), and the same prices and volume as two half hours.
/// A grain's and a share's stay folded from half hours.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_hours_of_futures_and_pairs_natively() {
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 86_400_000;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64;
    for text in ["NQ=F", "ES=F", "GC=F", "CL=F", "EURUSD=X", "GBPJPY=X"] {
        let hours = fetch_klines(DataSource::Yahoo, text, Timeframe::HOUR_1, 5_000)
            .unwrap_or_else(|error| panic!("{text} 1h: {error:?}"));
        let first = hours[0].open_time;
        println!(
            "{text} 1h: {} bars, {} days back",
            hours.len(),
            (now - first) / DAY
        );
        assert!(hours.iter().all(|bar| bar.open_time % HOUR == 0), "{text}");
        assert!(
            now - first > 100 * DAY,
            "{text}: only {} days",
            (now - first) / DAY
        );
        let fours = fetch_klines(DataSource::Yahoo, text, Timeframe::HOUR_4, 1_500)
            .unwrap_or_else(|error| panic!("{text} 4h: {error:?}"));
        println!(
            "{text} 4h: {} bars, {} days back",
            fours.len(),
            (now - fours[0].open_time) / DAY
        );
        assert!(now - fours[0].open_time > 100 * DAY, "{text} 4h");
        // The same hour from the half hours that make it, a few sessions back.
        let halves = fetch_klines(DataSource::Yahoo, text, Timeframe::MINUTE_30, 1_500)
            .unwrap_or_else(|error| panic!("{text} 30m: {error:?}"));
        let mut compared = 0;
        let mut off: std::collections::BTreeMap<i64, (usize, usize)> = Default::default();
        for hour in hours.iter().rev().skip(30).take(600) {
            let parts: Vec<&Kline> = halves
                .iter()
                .filter(|bar| {
                    bar.open_time >= hour.open_time && bar.open_time < hour.open_time + HOUR
                })
                .collect();
            if parts.len() != 2 {
                continue;
            }
            compared += 1;
            let volume: f64 = parts.iter().map(|bar| bar.volume).sum();
            let high = parts.iter().map(|bar| bar.high).fold(f64::MIN, f64::max);
            let low = parts.iter().map(|bar| bar.low).fold(f64::MAX, f64::min);
            assert!(
                (hour.high - high).abs() < 1e-9 && (hour.low - low).abs() < 1e-9,
                "{text} {}: prices differ",
                hour.open_time
            );
            let slot = off.entry((hour.open_time / HOUR) % 24).or_default();
            slot.0 += 1;
            if (hour.volume - volume).abs() > 0.005 * volume.max(1.0) {
                slot.1 += 1;
            }
        }
        println!("{text}: {compared} hours compared; (UTC hour: compared, volume differs) {off:?}");
        assert!(compared > 20, "{text}");
        // Yahoo's hour after a future's daily break says 0 volume; the half hours' are put back.
        assert!(
            off.values().all(|(_, differ)| *differ == 0),
            "{text}: {off:?}"
        );
    }
    for text in ["NQ=F", "EURUSD=X"] {
        let fours = fetch_klines(DataSource::Yahoo, text, Timeframe::HOUR_4, 5_000);
        match fours {
            Ok(bars) => println!(
                "{text} 4h x5000: {} bars, {} days back",
                bars.len(),
                (now - bars[0].open_time) / DAY
            ),
            Err(error) => println!("{text} 4h x5000: {error:?}"),
        }
    }
    for text in ["ZC=F", "^GSPC", "RY.TO"] {
        let hours = fetch_klines(DataSource::Yahoo, text, Timeframe::HOUR_1, 5_000).expect("1h");
        println!(
            "{text} 1h folded: {} bars, {} days back",
            hours.len(),
            (now - hours[0].open_time) / DAY
        );
        assert!(now - hours[0].open_time < 62 * DAY, "{text}");
    }
}

/// A share's hours are Yahoo's own on the regular session (measured 2026-12-14): cut from 09:30 as
/// the session grid cuts them, two years deep, equal in price to the half hours that make each
/// (a half day's last hour too, which Yahoo stamps at the close), and in volume, but for the
/// hours from 18:30 UTC where Yahoo's 1h volume is under its own 30m bars'.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_hours_of_shares_natively() {
    use degenview_market_core::market::bucket::Grid;
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 86_400_000;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_millis() as i64;
    let grid = Grid::UsEquities;
    for text in ["AAPL", "SPY", "BRK-B", "GLDM", "TSLA"] {
        let hours = fetch_klines(DataSource::Yahoo, text, Timeframe::HOUR_1, 5_000)
            .unwrap_or_else(|error| panic!("{text} 1h: {error:?}"));
        let first = hours[0].open_time;
        println!(
            "{text} 1h: {} bars, {} days back",
            hours.len(),
            (now - first) / DAY
        );
        assert!(
            now - first > 400 * DAY,
            "{text}: {} days",
            (now - first) / DAY
        );
        for bar in &hours {
            assert_eq!(
                grid.bucket_start_ms(Timeframe::HOUR_1, bar.open_time),
                bar.open_time
            );
            assert!(
                grid.is_traded(Timeframe::HOUR_1, bar.open_time),
                "{text} {}",
                bar.open_time
            );
        }
        let fours = fetch_klines(DataSource::Yahoo, text, Timeframe::HOUR_4, 1_500)
            .unwrap_or_else(|error| panic!("{text} 4h: {error:?}"));
        println!(
            "{text} 4h: {} bars, {} days back",
            fours.len(),
            (now - fours[0].open_time) / DAY
        );
        assert!(now - fours[0].open_time > 400 * DAY, "{text} 4h");
        for bar in &fours {
            assert_eq!(
                grid.bucket_start_ms(Timeframe::HOUR_4, bar.open_time),
                bar.open_time
            );
        }
        // The same hours from the half hours that make them, over the half hours' own reach.
        let halves = fetch_klines(DataSource::Yahoo, text, Timeframe::MINUTE_30, 1_500)
            .unwrap_or_else(|error| panic!("{text} 30m: {error:?}"));
        let (mut compared, mut short) = (0, 0);
        for hour in hours
            .iter()
            .filter(|hour| hour.open_time > halves[0].open_time + DAY)
        {
            // A half day's last hour in the half hours' reach is made from them, so equal too.
            let parts: Vec<&Kline> = halves
                .iter()
                .filter(|bar| {
                    bar.open_time >= hour.open_time && bar.open_time < hour.open_time + HOUR
                })
                .collect();
            if parts.is_empty() {
                continue;
            }
            compared += 1;
            let high = parts.iter().map(|bar| bar.high).fold(f64::MIN, f64::max);
            let low = parts.iter().map(|bar| bar.low).fold(f64::MAX, f64::min);
            assert!(
                (hour.open - parts[0].open).abs() < 1e-9
                    && (hour.high - high).abs() < 1e-9
                    && (hour.low - low).abs() < 1e-9
                    && (hour.close - parts.last().unwrap().close).abs() < 1e-9,
                "{text} {}: prices differ",
                hour.open_time
            );
            let volume: f64 = parts
                .iter()
                .filter(|bar| grid.is_traded(Timeframe::MINUTE_30, bar.open_time))
                .map(|bar| bar.volume)
                .sum();
            // Never above the half hours' volume, though often under it: Yahoo's 1h and 30m
            // disagree for the same trades, and neither adds up to its day (`AAPL` 2026-11-04,
            // measured 2026-12-25: the hours 82 % of it, the half hours 147 %). An hour with no
            // volume is put back.
            assert!(
                hour.volume > 0.0 || volume == 0.0,
                "{text} {}: no volume, {volume} in 30m bars",
                hour.open_time
            );
            assert!(
                hour.volume <= volume + 1.0,
                "{text} {}: volume {} above {volume}",
                hour.open_time,
                hour.volume
            );
            if hour.volume + 1.0 < volume {
                println!(
                    "{text} {}: hour volume {} of {volume} in 30m bars",
                    hour.open_time, hour.volume
                );
                short += 1;
            }
        }
        println!("{text}: {compared} hours compared, {short} short of volume");
        assert!(compared > 200, "{text}");
        // 2h and 4h of the hours are what the half hours fold to, a half day included (27
        // November 2026 is in reach until 25 January): its last candle ends at the 13:00 close.
        for length in [Timeframe::parse("2h").unwrap(), Timeframe::HOUR_4] {
            let longer = fetch_klines(DataSource::Yahoo, text, length, 1_500)
                .unwrap_or_else(|error| panic!("{text} {length}: {error:?}"));
            let folded = grid.fold(&halves, length, true);
            let mut matched = 0;
            for bar in longer
                .iter()
                .filter(|bar| bar.open_time > halves[0].open_time + 2 * DAY)
            {
                let Some(other) = folded.iter().find(|other| other.open_time == bar.open_time)
                else {
                    panic!("{text} {length}: no fold at {}", bar.open_time);
                };
                assert_eq!(bar.close_time, other.close_time, "{text} {length}");
                assert!(
                    (bar.open - other.open).abs() < 1e-9
                        && (bar.high - other.high).abs() < 1e-9
                        && (bar.low - other.low).abs() < 1e-9
                        && (bar.close - other.close).abs() < 1e-9,
                    "{text} {length} {}: {bar:?} against {other:?}",
                    bar.open_time
                );
                matched += 1;
            }
            assert!(matched > 50, "{text} {length}");
        }
        // Half days too old for the half hours (2025-11-28, 2025-12-24, 2025-07-03): the session's
        // last hour opens at 12:30 and ends at the 13:00 close, and no bar is stamped 13:00.
        for (month, date) in [(7, 3), (11, 28), (12, 24)] {
            let day = degenview_market_core::calendar::days_from_civil(2025, month, date);
            let at = |hour: i64, minute: i64| {
                degenview_market_core::market::session::local_instant(
                    day,
                    (hour * 60 + minute) * 60_000,
                )
            };
            let last = hours
                .iter()
                .find(|bar| bar.open_time == at(12, 30))
                .unwrap_or_else(|| panic!("{text} 2025-{month}-{date}: no 12:30 hour"));
            assert_eq!(last.close_time + 1, at(13, 0), "{text}");
            assert!(hours.iter().all(|bar| bar.open_time != at(13, 0)), "{text}");
        }
    }
    // The other listings and the extended hours still fold from half hours: 59 days.
    for text in ["RY.TO", "^GSPC"] {
        let hours = fetch_klines(DataSource::Yahoo, text, Timeframe::HOUR_4, 5_000).expect("4h");
        assert!(now - hours[0].open_time < 62 * DAY, "{text}");
    }
}

#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_toronto_listings() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let yahoo = &venues().yahoo;
    for (query, wanted) in [("RY.TO", "RY.TO"), ("VDY", "VDY.TO"), ("Fortis", "FTS.TO")] {
        let hits = search(yahoo, query).expect("search");
        assert!(hits.iter().any(|hit| hit.full_symbol == wanted), "{hits:?}");
    }
    let listing = crate::service::stock_listing(DataSource::Yahoo, "ENB.TO")
        .expect("search")
        .expect("listed");
    assert_eq!(listing.exchange.as_deref(), Some("TSX"), "{listing:?}");
    for native in DataSource::Yahoo.natives() {
        let candles = fetch_klines(DataSource::Yahoo, "RY.TO", *native, 200).expect("candles");
        assert!(!candles.is_empty(), "{native}");
    }
    let hours = fetch_klines(DataSource::Yahoo, "RY.TO", Timeframe::HOUR_1, 100).expect("1h");
    for bar in &hours[hours.len() - 8..] {
        println!("1h {} close {}", bar.open_time, bar.close);
    }
    let requests: Vec<_> = ["RY.TO", "DLR-U.TO"]
        .iter()
        .map(|text| QuoteRequest::plain(DataSource::Yahoo, text))
        .collect();
    let quotes = yahoo.fetch_quotes(Market::Spot, &requests).expect("quotes");
    println!("{:?}", quotes.outcome.quotes);
    assert_eq!(quotes.outcome.quotes.len(), 2);
}

/// The option chain, and one of its contracts as a market: candles, a price and search.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_lists_an_option_chain_and_charts_one_of_its_contracts() {
    use crate::service::option_chain;
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let chain = option_chain(DataSource::Yahoo, "AAPL", None).expect("chain");
    println!(
        "price {:?}, {} dates, nearest {:?}, {} calls, {} puts",
        chain.underlying_price,
        chain.expiries.len(),
        chain.expiry,
        chain.calls.len(),
        chain.puts.len()
    );
    assert!(chain.expiries.len() > 3 && !chain.calls.is_empty() && !chain.puts.is_empty());
    let later =
        option_chain(DataSource::Yahoo, "AAPL", Some(chain.expiries[3])).expect("a later date");
    assert_eq!(later.expiry, Some(chain.expiries[3]));
    assert!(!later.calls.is_empty());
    let busiest = later
        .calls
        .iter()
        .max_by_key(|quote| quote.volume.unwrap_or(0))
        .expect("a call");
    println!("{busiest:?}");
    let yahoo = &venues().yahoo;
    for timeframe in [Timeframe::DAY_1, Timeframe::MINUTE_5] {
        let candles = yahoo
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Yahoo, &busiest.symbol),
                timeframe,
                50,
            ))
            .expect("candles");
        println!(
            "{timeframe}: {} bars, last {:?}",
            candles.len(),
            candles.last()
        );
        assert!(!candles.is_empty(), "{timeframe}");
    }
    let quotes = yahoo
        .fetch_quotes(
            Market::Spot,
            &[QuoteRequest::plain(DataSource::Yahoo, &busiest.symbol)],
        )
        .expect("quotes");
    println!(
        "{:?} rejected {:?}",
        quotes.outcome.quotes, quotes.outcome.rejected
    );
    assert!(quotes.outcome.quotes.contains_key(busiest.symbol.as_str()));
    let hits = search(yahoo, &busiest.symbol).expect("search");
    assert_eq!(hits[0].full_symbol, busiest.symbol, "{hits:?}");
    let none = option_chain(DataSource::Yahoo, "ZZZZNOTASYMBOL", None);
    println!("unknown: {none:?}");
}

/// A candle that opens a request is the one a longer request holds, volume included. `SPY`, an
/// NYSE share and a thinly traded one lose it where `AAPL` does not.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_first_candle_of_a_window_is_whole() {
    let yahoo = &venues().yahoo;
    let natives = [
        Timeframe::MINUTE_1,
        Timeframe::MINUTE_5,
        Timeframe::MINUTE_15,
        Timeframe::MINUTE_30,
    ];
    for ticker in ["AAPL", "SPY", "BRK-B", "VALU"] {
        let market = symbol(DataSource::Yahoo, ticker);
        for timeframe in natives {
            let wide = yahoo
                .fetch_candles(&CandleRequest::latest(&market, timeframe, 900))
                .expect("wide window");
            // One mid way, and the newest one after a night.
            let middle = wide.len() / 2;
            let open = (1..wide.len() - 1)
                .rev()
                .find(|&at| wide[at].open_time - wide[at - 1].open_time > 3_600_000)
                .expect("a night");
            for at in [middle, open] {
                let want = &wide[at];
                let got = yahoo
                    .fetch_candles(&CandleRequest::between(
                        &market,
                        timeframe,
                        want.open_time,
                        want.open_time + 5 * timeframe.nominal_ms(),
                        5,
                    ))
                    .expect("narrow window");
                println!(
                    "{ticker} {timeframe} wide {want:?}\nnarrow {:?}",
                    got.first()
                );
                assert_eq!(got.first(), Some(want), "{ticker} {timeframe}");
            }
        }
    }
    // Yahoo appends `^VIX`'s latest closing value to a range that ends mid session.
    let vix = symbol(DataSource::Yahoo, "^VIX");
    let five = Timeframe::MINUTE_5;
    let wide = yahoo
        .fetch_candles(&CandleRequest::latest(&vix, five, 300))
        .expect("wide window");
    let at = wide.len() - 40;
    let ranged = yahoo
        .fetch_candles(&CandleRequest::between(
            &vix,
            five,
            wide[at - 5].open_time,
            wide[at].open_time + five.nominal_ms(),
            10,
        ))
        .expect("range that ends mid session");
    assert_eq!(ranged.last(), Some(&wide[at]));
    // Every count asked for is had, past the first window.
    let counted = yahoo
        .fetch_candles(&CandleRequest::latest(&vix, Timeframe::MINUTE_1, 2_326))
        .expect("^VIX minutes");
    assert_eq!(counted.len(), 2_326);
    // Also past the holidays Yahoo sends rows for, which no candle takes.
    for (timeframe, count) in [(five, 3_000), (Timeframe::DAY_1, 500)] {
        let counted = yahoo
            .fetch_candles(&CandleRequest::latest(&vix, timeframe, count))
            .expect("^VIX candles");
        assert_eq!(counted.len(), count, "{timeframe}");
    }
    let aapl = symbol(DataSource::Yahoo, "AAPL");
    // Longer than Yahoo answers at once, so windows meet inside it.
    let weeks = yahoo
        .fetch_candles(&CandleRequest::latest(&aapl, Timeframe::MINUTE_1, 6_000))
        .expect("several windows");
    let empty: Vec<i64> = weeks[..weeks.len() - 1]
        .iter()
        .filter(|candle| candle.volume == 0.0 && candle.high != candle.low)
        .map(|candle| candle.open_time)
        .collect();
    println!(
        "{} one minute candles, without volume: {empty:?}",
        weeks.len()
    );
    // Yahoo itself sends a moving minute with no volume now and then (`AAPL` 2026-12-18 19:15
    // UTC, in every request that covers it). Windows that lost theirs would leave far more.
    assert!(empty.len() <= weeks.len() / 1_000, "{empty:?}");
}

/// Writes Yahoo's candles of `DEGENVIEW_DUMP_SYMBOL` (default AAPL) in each timeframe of
/// `DEGENVIEW_DUMP_TIMEFRAMES` (comma separated) as JSON to `DEGENVIEW_DUMP_FILE`, to be compared
/// with another chart's bars.
#[test]
#[ignore = "needs the network and DEGENVIEW_DUMP_FILE"]
fn live_yahoo_dumps_candles_for_a_comparison() {
    let Ok(path) = std::env::var("DEGENVIEW_DUMP_FILE") else {
        return;
    };
    let ticker = std::env::var("DEGENVIEW_DUMP_SYMBOL").unwrap_or_else(|_| "AAPL".into());
    let list = std::env::var("DEGENVIEW_DUMP_TIMEFRAMES").unwrap_or_else(|_| "15m".into());
    let mut out = serde_json::Map::new();
    for text in list.split(',') {
        let timeframe = Timeframe::parse(text.trim()).expect("timeframe");
        let bars = fetch_klines(DataSource::Yahoo, &ticker, timeframe, 300);
        let rows: Vec<_> = match bars {
            Ok(bars) => bars
                .iter()
                .map(|bar| {
                    serde_json::json!([
                        bar.open_time / 1000,
                        bar.open,
                        bar.high,
                        bar.low,
                        bar.close,
                        bar.volume
                    ])
                })
                .collect(),
            Err(error) => vec![serde_json::json!(format!("{error:?}"))],
        };
        out.insert(timeframe.to_string(), rows.into());
    }
    std::fs::write(path, serde_json::Value::Object(out).to_string()).expect("write");
}

/// Prints raw Yahoo chart answers for `DEGENVIEW_RAW_URLS` (space separated), to see their meta and
/// errors.
#[test]
#[ignore = "needs the network and DEGENVIEW_RAW_URLS"]
fn live_yahoo_prints_raw_answers() {
    let Ok(urls) = std::env::var("DEGENVIEW_RAW_URLS") else {
        return;
    };
    for url in urls.split_whitespace() {
        let raw = crate::service::net::http::get_raw(
            url,
            &[(
                "User-Agent",
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/122.0.0.0 Safari/537.36",
            )],
            1 << 20,
        );
        match raw {
            Ok(raw) => println!(
                "RAW {} {} {}",
                url,
                raw.status,
                &raw.body[raw.body.len().saturating_sub(1500)..]
            ),
            Err(error) => println!("RAW {url} ERR {error}"),
        }
    }
}

/// Eight requests that all need a handshake at once, on a venue that has none: every one answers.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_handles_concurrent_first_requests() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let context = super::context();
    let yahoo = std::sync::Arc::new(degenview_market::venues::Venues::new(&context));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let venues = std::sync::Arc::clone(&yahoo);
            std::thread::spawn(move || {
                venues
                    .yahoo
                    .fetch_quotes(
                        Market::Spot,
                        &[QuoteRequest::plain(DataSource::Yahoo, "AAPL")],
                    )
                    .map(|fetched| fetched.outcome.quotes.len())
            })
        })
        .collect();
    let answers: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    println!("CONCURRENT {answers:?}");
    assert!(
        answers.iter().all(|answer| matches!(answer, Ok(1))),
        "{answers:?}"
    );
}

/// How fast Yahoo's chart and quote endpoints may be asked: `DEGENVIEW_BURST` requests of each, as
/// quickly as one thread can, and what came back.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_burst_of_requests() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let n: usize = std::env::var("DEGENVIEW_BURST")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(30);
    let yahoo = &venues().yahoo;
    let started = std::time::Instant::now();
    let mut chart = Vec::new();
    for i in 0..n {
        let timeframe = [Timeframe::MINUTE_5, Timeframe::DAY_1][i % 2];
        let result = yahoo.fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Yahoo, "MSFT"),
            timeframe,
            100,
        ));
        chart.push(
            result
                .map(|bars| bars.len())
                .map_err(|error| format!("{:?}", error.kind)),
        );
    }
    println!("BURST charts {} in {:?}: {:?}", n, started.elapsed(), chart);
    let tickers = [
        "AAPL", "MSFT", "NVDA", "TSLA", "AMZN", "GOOGL", "META", "AMD", "NFLX", "INTC",
    ];
    let requests: Vec<_> = tickers
        .iter()
        .map(|t| QuoteRequest::plain(DataSource::Yahoo, t))
        .collect();
    let started = std::time::Instant::now();
    let mut quotes = Vec::new();
    for _ in 0..n {
        let result = yahoo.fetch_quotes(Market::Spot, &requests);
        quotes.push(
            result
                .map(|f| f.outcome.quotes.len())
                .map_err(|error| format!("{:?}", error.kind)),
        );
    }
    println!(
        "BURST quotes {} in {:?}: {:?}",
        n,
        started.elapsed(),
        quotes
    );
}

/// What a busy session asks of Yahoo, at the pace the app does: a watchlist round (50 symbols is
/// one request) every 5 seconds and a chart refresh every 5 seconds, for `DEGENVIEW_SOAK_SECS`.
/// Prints each failure; nothing but successes is the pass.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_soak_at_the_apps_own_pace() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let secs: u64 = std::env::var("DEGENVIEW_SOAK_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(120);
    let yahoo = &venues().yahoo;
    let tickers = [
        "AAPL", "MSFT", "NVDA", "TSLA", "AMZN", "GOOGL", "META", "AMD", "NFLX", "INTC", "SPY",
        "QQQ",
    ];
    let requests: Vec<_> = tickers
        .iter()
        .map(|t| QuoteRequest::plain(DataSource::Yahoo, t))
        .collect();
    let started = std::time::Instant::now();
    let (mut ok, mut failed) = (0, Vec::new());
    let mut round = 0usize;
    while started.elapsed().as_secs() < secs {
        let quotes = yahoo
            .fetch_quotes(Market::Spot, &requests)
            .map(|f| f.outcome.quotes.len());
        let ticker = tickers[round % tickers.len()];
        let chart = yahoo.fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Yahoo, ticker),
            Timeframe::MINUTE_1,
            4,
        ));
        for (what, result) in [
            (
                "quotes",
                quotes.map(|_| ()).map_err(|e| format!("{:?}", e.kind)),
            ),
            (
                "chart",
                chart.map(|_| ()).map_err(|e| format!("{:?}", e.kind)),
            ),
        ] {
            match result {
                Ok(()) => ok += 1,
                Err(error) => failed.push(format!(
                    "{}s {what} {ticker}: {error}",
                    started.elapsed().as_secs()
                )),
            }
        }
        round += 1;
        std::thread::sleep(std::time::Duration::from_secs(5));
    }
    println!("SOAK {secs}s: {ok} ok, {} failed {failed:?}", failed.len());
    assert!(failed.is_empty(), "{failed:?}");
}

/// Short tickers are the ones a search may not put among its first hits.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_names_short_tickers() {
    for ticker in ["T", "F", "A", "GE", "X", "C", "V", "BRK-B", "SPY"] {
        println!(
            "LISTING {ticker}: {:?}",
            venues().yahoo.stock_listing(ticker)
        );
    }
}

/// The newest bars of a timeframe as a chart asks for them.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_newest_bars() {
    let tf =
        Timeframe::parse(&std::env::var("DEGENVIEW_TF").unwrap_or_else(|_| "1m".into())).unwrap();
    let bars = fetch_klines(DataSource::Yahoo, "AAPL", tf, 500).expect("bars");
    println!("BARS {} total", bars.len());
    for bar in bars.iter().rev().take(14).rev() {
        println!(
            "BAR {} o{} h{} l{} c{} v{}",
            bar.open_time / 1000,
            bar.open,
            bar.high,
            bar.low,
            bar.close,
            bar.volume
        );
    }
}

/// A heavy session: a 50 stock watchlist (one request) and eight charts of mixed timeframes, all
/// refreshed every 5 seconds for `DEGENVIEW_SOAK_SECS`, with the charts asked in parallel as the
/// app's workers do.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_heavy_session() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let secs: u64 = std::env::var("DEGENVIEW_SOAK_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(120);
    let tickers = [
        "AAPL", "MSFT", "NVDA", "TSLA", "AMZN", "GOOGL", "META", "AMD", "NFLX", "INTC", "SPY",
        "QQQ", "BA", "DIS", "KO", "PEP", "WMT", "COST", "JPM", "BAC", "V", "MA", "XOM", "CVX",
        "PFE", "MRK", "ABBV", "T", "VZ", "CSCO", "ORCL", "CRM", "ADBE", "QCOM", "TXN", "IBM",
        "UBER", "SHOP", "PYPL", "SQ", "COIN", "MSTR", "PLTR", "SNOW", "F", "GM", "GE", "NKE",
        "SBUX", "MCD",
    ];
    let requests: Vec<_> = tickers
        .iter()
        .map(|t| QuoteRequest::plain(DataSource::Yahoo, t))
        .collect();
    let charts = [
        ("AAPL", "1m"),
        ("MSFT", "5m"),
        ("NVDA", "15m"),
        ("TSLA", "1h"),
        ("AMD", "1D"),
        ("SPY", "3m"),
        ("QQQ", "22m"),
        ("META", "2h"),
    ];
    let started = std::time::Instant::now();
    let (mut ok, mut failed) = (0usize, Vec::new());
    while started.elapsed().as_secs() < secs {
        let round = std::time::Instant::now();
        let mut results: Vec<(String, Result<usize, String>)> = Vec::new();
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            handles.push(scope.spawn(|| {
                (
                    "quotes 50".to_owned(),
                    venues()
                        .yahoo
                        .fetch_quotes(Market::Spot, &requests)
                        .map(|f| f.outcome.quotes.len())
                        .map_err(|e| format!("{:?}", e.kind)),
                )
            }));
            for (ticker, tf) in charts {
                handles.push(scope.spawn(move || {
                    let timeframe = Timeframe::parse(tf).unwrap();
                    let bars = fetch_klines(DataSource::Yahoo, ticker, timeframe, 300);
                    (
                        format!("{ticker} {tf}"),
                        bars.map(|b| b.len()).map_err(|e| format!("{:?}", e.kind)),
                    )
                }));
            }
            for handle in handles {
                results.push(handle.join().unwrap());
            }
        });
        for (what, result) in results {
            match result {
                Ok(n) if n > 0 => ok += 1,
                Ok(_) => failed.push(format!("{}s {what}: empty", started.elapsed().as_secs())),
                Err(error) => {
                    failed.push(format!("{}s {what}: {error}", started.elapsed().as_secs()))
                }
            }
        }
        let spent = round.elapsed();
        if spent < std::time::Duration::from_secs(5) {
            std::thread::sleep(std::time::Duration::from_secs(5) - spent);
        }
    }
    println!("HEAVY {secs}s: {ok} ok, {} failed {failed:?}", failed.len());
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
#[ignore = "needs the network"]
fn live_bybit_serves_its_inverse_perpetuals_beside_the_linear_ones() {
    use crate::service::live::LiveFeed;
    use crate::service::notify::Notify;
    use degenview_market::venue::Venue;
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::Listing;
    use degenview_market_core::exchange::Market;
    use degenview_market_core::market::quote::VolumeKind;

    let bybit = &venues().bybit;
    let hits = search(bybit, "BTCUSD.P").expect("search");
    assert_eq!(hits[0].full_symbol, "BTCUSD.P", "{hits:?}");

    // More than one page back, so the older ones are asked of the inverse category too.
    let inverse = symbol(DataSource::Bybit, "BTCUSD.P");
    let candles = bybit
        .fetch_candles(&CandleRequest::latest(&inverse, Timeframe::HOUR_1, 2_500))
        .expect("candles");
    assert_eq!(candles.len(), 2_500);
    assert!(
        candles
            .windows(2)
            .all(|pair| pair[0].open_time < pair[1].open_time)
    );

    let quotes = bybit
        .fetch_quotes(
            Market::Perpetual,
            &[
                QuoteRequest::plain(DataSource::Bybit, "BTCUSD.P"),
                QuoteRequest::plain(DataSource::Bybit, "BTCUSDT.P"),
            ],
        )
        .expect("quotes")
        .outcome
        .quotes;
    for name in ["BTCUSD.P", "BTCUSDT.P"] {
        let quote = &quotes[name];
        assert_eq!(quote.volume_kind, Some(VolumeKind::QuoteCurrency), "{name}");
        // Dollars, not coins: Bitcoin's day on either contract is far over a million of them.
        assert!(quote.volume_24h.unwrap() > 1_000_000.0, "{name}: {quote:?}");
    }

    // One feed over both sockets.
    let feed = LiveFeed::connect(
        bybit.candle_stream().expect("a candle stream"),
        Listing::BYBIT_PERPETUAL,
        vec![inverse, symbol(DataSource::Bybit, "BTCUSDT.P")],
        Timeframe::MINUTE_1,
        Notify::new(|| {}),
    )
    .expect("one-minute candles");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let mut seen = std::collections::BTreeSet::new();
    while seen.len() < 2 {
        seen.extend(feed.inbox.drain().into_iter().map(|(name, _)| name));
        assert!(
            std::time::Instant::now() < deadline,
            "only {seen:?} in 60 s"
        );
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

#[test]
#[ignore = "needs the network"]
fn live_bybit_serves_candles_pairs_and_every_native() {
    let hits = search(&venues().bybit, "btc-usdt").expect("search");
    assert_eq!(hits[0].symbol, "BTCUSDT");
    assert_eq!(hits[0].quote.as_deref(), Some("USDT"));
    for native in DataSource::Bybit.natives() {
        // More than one page of the shortest bars, so paging is exercised.
        let wanted = if *native == Timeframe::MINUTE_1 {
            1_500
        } else {
            350
        };
        let candles = venues()
            .bybit
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Bybit, "BTCUSDT"),
                *native,
                wanted,
            ))
            .expect("candles");
        // Weeks and months reach back only to the market's listing.
        if *native >= Timeframe::WEEK_1 {
            assert!(candles.len() > 30, "{native}");
        } else {
            assert_eq!(candles.len(), wanted, "{native}");
        }
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{native}"
        );
    }
    // A 22-minute chart of 500 candles is eleven thousand one-minute ones: 12 pages.
    let folded = venues()
        .bybit
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Bybit, "BTCUSDT"),
            Timeframe::parse("22m").unwrap(),
            500,
        ))
        .expect("folded candles");
    assert_eq!(folded.len(), 500);
    let error = venues()
        .bybit
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Bybit, "NOPEUSDT"),
            Timeframe::HOUR_1,
            5,
        ))
        .unwrap_err();
    assert_eq!(
        error,
        ProviderError::refused(DataSource::Bybit, "Not supported symbols")
    );
}

#[test]
#[ignore = "needs the network"]
fn live_bitget_serves_candles_pairs_and_every_native_of_both_markets() {
    let hits = search(&venues().bitget, "btc-usdt").expect("search");
    assert_eq!(hits[0].symbol, "BTCUSDT");
    assert!(hits.iter().any(|hit| hit.symbol == "BTCUSDT.P"));
    for market in ["BTCUSDT", "BTCUSDT.P"] {
        let fetch = |timeframe, wanted| {
            venues()
                .bitget
                .fetch_candles(&CandleRequest::latest(
                    &symbol(DataSource::Bitget, market),
                    timeframe,
                    wanted,
                ))
                .unwrap_or_else(|error| panic!("{market} {timeframe}: {error:?}"))
        };
        for native in DataSource::Bitget.natives() {
            // More than one page, so the history endpoint and its cursor are exercised.
            let candles = fetch(*native, 500);
            // Weeks and months reach back only to the market's listing.
            if *native >= Timeframe::WEEK_1 {
                assert!(candles.len() > 60, "{market} {native}: {}", candles.len());
            } else {
                assert_eq!(candles.len(), 500, "{market} {native}");
            }
            assert!(
                candles.windows(2).all(|pair| {
                    pair[0].open_time < pair[1].open_time
                        && (*native >= Timeframe::MONTH_1
                            || pair[1].open_time - pair[0].open_time == native.nominal_ms())
                }),
                "{market} {native} has a gap or a repeat"
            );
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("after 1970")
                .as_millis() as i64;
            let newest = candles.last().expect("candles");
            assert!(newest.close_time >= now - 5_000, "{market} {native} lags");
        }
        assert_eq!(fetch(Timeframe::parse("22m").unwrap(), 500).len(), 500);
    }
    let error = venues()
        .bitget
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Bitget, "NOPEUSDT"),
            Timeframe::HOUR_1,
            5,
        ))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);
}

#[test]
#[ignore = "needs the network"]
fn live_bingx_serves_candles_pairs_and_every_native_of_both_markets() {
    let hits = search(&venues().bingx, "btc-usdt").expect("search");
    assert_eq!(hits[0].symbol, "BTCUSDT");
    assert!(hits.iter().any(|hit| hit.symbol == "BTCUSDT.P"));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("after 1970")
        .as_millis() as i64;
    for market in ["BTCUSDT", "BTCUSDT.P"] {
        let fetch = |timeframe, wanted| {
            venues()
                .bingx
                .fetch_candles(&CandleRequest::latest(
                    &symbol(DataSource::BingX, market),
                    timeframe,
                    wanted,
                ))
                .unwrap_or_else(|error| panic!("{market} {timeframe}: {error:?}"))
        };
        for native in DataSource::BingX.natives() {
            // Asks past one page so the cursor is exercised; spot 8h reaches back only ~1,080 bars.
            let candles = fetch(*native, 1_500);
            assert!(
                candles.len() > 1_000,
                "{market} {native}: {}",
                candles.len()
            );
            assert!(
                candles.windows(2).all(|pair| {
                    pair[0].open_time < pair[1].open_time
                        && pair[1].open_time - pair[0].open_time == native.nominal_ms()
                }),
                "{market} {native} has a gap or a repeat"
            );
            let newest = candles.last().expect("candles");
            assert!(newest.close_time >= now - 5_000, "{market} {native} lags");
        }
        // Folded lengths: days, weeks and months are cut at UTC in both markets.
        for (timeframe, least) in [
            (Timeframe::parse("22m").unwrap(), 500),
            (Timeframe::HOUR_6, 500),
            (Timeframe::DAY_1, 300),
            (Timeframe::WEEK_1, 52),
            (Timeframe::MONTH_1, 12),
        ] {
            let candles = fetch(timeframe, 500);
            assert!(
                candles.len() >= least,
                "{market} {timeframe}: {}",
                candles.len()
            );
            assert!(
                candles
                    .windows(2)
                    .all(|pair| pair[0].open_time < pair[1].open_time),
                "{market} {timeframe}"
            );
        }
        let days = fetch(Timeframe::DAY_1, 5);
        assert!(
            days.iter().all(|day| day.open_time % 86_400_000 == 0),
            "{market}: days open at UTC midnight"
        );
    }
    for name in ["NOPEUSDT", "NOPEUSDT.P"] {
        let error = venues()
            .bingx
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::BingX, name),
                Timeframe::HOUR_1,
                5,
            ))
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::UnknownSymbol, "{name}");
    }
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    for (market, names) in [
        (Market::Spot, ["BTCUSDT", "NOPEUSDT"]),
        (Market::Perpetual, ["BTCUSDT.P", "NOPEUSDT.P"]),
    ] {
        let requests: Vec<_> = names
            .iter()
            .map(|name| QuoteRequest::plain(DataSource::BingX, name))
            .collect();
        let outcome = venues()
            .bingx
            .fetch_quotes(market, &requests)
            .expect("quotes")
            .outcome;
        let btc = &outcome.quotes[names[0]];
        assert!(btc.price > 0.0 && btc.previous_day_price.is_some_and(|price| price > 0.0));
        assert!(btc.volume_24h.is_some_and(|volume| volume > 0.0));
        assert!(
            outcome.rejected.iter().any(|name| name == names[1]),
            "{:?}",
            outcome.rejected
        );
    }
}

#[test]
#[ignore = "needs the network"]
fn live_mexc_serves_candles_pairs_and_every_native() {
    let mexc = &venues().mexc;
    let hits = search(mexc, "btc-usdt").expect("search");
    assert_eq!(hits[0].symbol, "BTCUSDT");
    assert_eq!(hits[0].quote.as_deref(), Some("USDT"));
    for native in DataSource::Mexc.natives() {
        // More than one page of the shortest bars, so paging is exercised.
        let wanted = if *native == Timeframe::MINUTE_1 {
            1_200
        } else {
            350
        };
        let candles = mexc
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Mexc, "BTCUSDT"),
                *native,
                wanted,
            ))
            .expect("candles");
        // Weeks and months reach back only as far as the grid does.
        if *native >= Timeframe::WEEK_1 {
            assert!(candles.len() > 30, "{native}");
        } else {
            assert_eq!(candles.len(), wanted, "{native}");
        }
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{native}"
        );
    }
    // A 22-minute chart of 500 candles is eleven thousand one-minute ones: 22 pages.
    let folded = mexc
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Mexc, "BTCUSDT"),
            Timeframe::parse("22m").unwrap(),
            500,
        ))
        .expect("folded candles");
    assert_eq!(folded.len(), 500);
    // Daily history is on the grid all the way: no candle cut at UTC+8 midnight remains.
    let mut days = mexc
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Mexc, "BTCUSDT"),
            Timeframe::DAY_1,
            500,
        ))
        .expect("days");
    loop {
        let end = days[0].open_time;
        let page = mexc
            .fetch_candles(&CandleRequest::between(
                &symbol(DataSource::Mexc, "BTCUSDT"),
                Timeframe::DAY_1,
                0,
                end,
                1_000,
            ))
            .expect("an older page");
        if page.is_empty() {
            break;
        }
        days.splice(0..0, page);
    }
    assert!(days.len() > 2_500, "{}", days.len());
    assert!(days.iter().all(|day| day.open_time % 86_400_000 == 0));
    let error = mexc
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Mexc, "NOPEUSDT"),
            Timeframe::HOUR_1,
            5,
        ))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);
}

#[test]
#[ignore = "needs the network"]
fn live_bitvavo_serves_candles_pairs_and_every_native() {
    let bitvavo = &venues().bitvavo;
    let hits = search(bitvavo, "btc-eur").expect("search");
    assert_eq!(hits[0].symbol, "BTC-EUR");
    assert_eq!(hits[0].quote.as_deref(), Some("EUR"));
    let now = crate::clock::now_ms();
    for native in DataSource::Bitvavo.natives() {
        // More than one page of the shortest bars, so paging is exercised.
        let wanted = if *native == Timeframe::MINUTE_1 {
            2_000
        } else {
            350
        };
        let candles = bitvavo
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Bitvavo, "BTC-EUR"),
                *native,
                wanted,
            ))
            .expect("candles");
        // Days, weeks and months reach back only to the market's listing in 2019.
        if *native >= Timeframe::DAY_1 {
            assert!(candles.len() > 80, "{native}");
        } else {
            assert_eq!(candles.len(), wanted, "{native}");
        }
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{native}"
        );
        // The newest is the forming one, or the last one that traded.
        let last = candles.last().expect("a candle");
        assert!(
            last.close_time >= now - BITVAVO_QUIET_MS,
            "{native}: {last:?}"
        );
    }
    // All of a market's history: the paging ends at its first day.
    let days = bitvavo
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Bitvavo, "BTC-EUR"),
            Timeframe::DAY_1,
            5_000,
        ))
        .expect("every day");
    assert!(days.len() > 2_500, "{}", days.len());
    let older = bitvavo
        .fetch_candles(&CandleRequest::between(
            &symbol(DataSource::Bitvavo, "BTC-EUR"),
            Timeframe::DAY_1,
            0,
            days[0].open_time,
            100,
        ))
        .expect("before the first day");
    assert!(older.is_empty(), "{older:?}");
    let error = bitvavo
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Bitvavo, "NOPE-EUR"),
            Timeframe::HOUR_1,
            5,
        ))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);
}

/// Pages that hold fewer rows than asked, with years behind them: `ETH-EUR`'s minutes and the
/// hours of a market that trades a fraction of them.
#[test]
#[ignore = "needs the network"]
fn live_bitvavo_pages_past_its_short_pages() {
    let bitvavo = &venues().bitvavo;
    for (market, timeframe, wanted) in [
        ("ETH-EUR", Timeframe::MINUTE_1, 12_000),
        ("QKC-EUR", Timeframe::HOUR_1, 200),
        ("QKC-EUR", Timeframe::HOUR_1, 3_000),
    ] {
        let candles = bitvavo
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Bitvavo, market),
                timeframe,
                wanted,
            ))
            .expect("candles");
        assert_eq!(candles.len(), wanted, "{market} {timeframe}");
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{market} {timeframe}"
        );
    }
}

/// Alpaca ends a page well short of its limit, with a token for the rest. Needs paper keys in
/// `DEGENVIEW_ALPACA_KEY_ID` and `DEGENVIEW_ALPACA_SECRET_KEY`.
#[test]
#[ignore = "needs the network and Alpaca keys"]
fn live_alpaca_follows_its_page_tokens() {
    if std::env::var_os(crate::service::keychain::api_keys::ALPACA_KEY_ID_ENV).is_none() {
        eprintln!("no Alpaca keys in the environment: nothing checked");
        return;
    }
    // An hour folds from half hours: both counts take many pages.
    for (timeframe, wanted) in [
        (Timeframe::parse("30m").unwrap(), 2_000),
        (Timeframe::HOUR_1, 500),
    ] {
        let candles = venues()
            .alpaca
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Alpaca, "AAPL"),
                timeframe,
                wanted,
            ))
            .expect("candles");
        assert_eq!(candles.len(), wanted, "{timeframe}");
    }
}

/// The unpublished endpoints behind Robinhood's apps: its market list, every native length with
/// the forming candle, an unknown market and the watchlist's prices with their day-old ones.
#[test]
#[ignore = "needs the network"]
fn live_robinhood_serves_candles_pairs_and_prices() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market::venue::search::NamedAssets;
    use degenview_market_core::exchange::Market;
    let robinhood = &venues().robinhood;
    let source = DataSource::Robinhood;
    let hits = search(robinhood, "btcusd").expect("search");
    assert_eq!(hits[0].symbol, "BTC-USD");
    let names = robinhood.fetch_asset_names();
    assert!(names.contains(&("BTC".to_owned(), "Bitcoin".to_owned())));
    let btc = symbol(source, "BTC-USD");
    for native in source.natives() {
        let candles = robinhood
            .fetch_candles(&CandleRequest::latest(&btc, *native, 1_000))
            .expect("candles");
        assert_eq!(candles.len(), 1_000, "{native}");
        let newest = candles.last().unwrap();
        // The forming candle is there.
        assert!(
            newest.close_time >= crate::clock::now_ms() - 60_000,
            "{native}: {newest:?}"
        );
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{native}"
        );
        let tail = robinhood
            .fetch_candles(&CandleRequest::latest(&btc, *native, TAIL_LIMIT as usize))
            .expect("a tail");
        assert_eq!(tail.len(), TAIL_LIMIT as usize, "{native}");
        println!("{native:>4} {newest:?}");
    }
    // History paged back window by window, far past what the app's own spans hold.
    const DAY_MS: i64 = 86_400_000;
    for (native, days_ago) in [
        ("1m", 20),
        ("5m", 300),
        ("30m", 250),
        ("1h", 250),
        ("1D", 2_000),
    ] {
        let native = Timeframe::parse(native).unwrap();
        let end = crate::clock::now_ms() - days_ago * DAY_MS;
        let older = robinhood
            .fetch_candles(&CandleRequest::between(&btc, native, 0, end, 1_200))
            .expect("older candles");
        assert!(older.len() > 500, "{native}: {} candles", older.len());
        assert!(older.last().unwrap().open_time < end, "{native}");
        assert!(
            older
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{native}"
        );
        println!("{native:>4} {} older from {:?}", older.len(), older[0]);
    }
    let unknown = robinhood
        .fetch_candles(&CandleRequest::latest(
            &symbol(source, "NOPE-USD"),
            Timeframe::HOUR_1,
            10,
        ))
        .unwrap_err();
    assert_eq!(unknown.kind, ErrorKind::UnknownSymbol);
    let quotes = robinhood
        .fetch_quotes(
            Market::Spot,
            &["BTC-USD", "NOPE-USD", "ETH-USD"].map(|market| QuoteRequest::plain(source, market)),
        )
        .expect("quotes")
        .outcome
        .quotes;
    assert_eq!(quotes.len(), 2);
    for market in ["BTC-USD", "ETH-USD"] {
        let quote = &quotes[market];
        assert!(quote.price > 0.0, "{market}");
        assert!(quote.previous_day_price.is_some(), "{market}");
        println!("{market} {quote:?}");
    }
}

/// Search, every native length with its pages, history back to the listing, an unknown market and
/// the watchlist's prices.
#[test]
#[ignore = "needs the network"]
fn live_kucoin_serves_candles_pairs_history_and_prices() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market::venue::search::NamedAssets;
    use degenview_market_core::exchange::Market;
    let kucoin = &venues().kucoin;
    let source = DataSource::KuCoin;
    let hits = search(kucoin, "btc-usdt").expect("search");
    assert_eq!(hits[0].symbol, "BTC-USDT");
    let names = kucoin.fetch_asset_names();
    assert!(names.contains(&("BTC".to_owned(), "Bitcoin".to_owned())));
    let btc = symbol(source, "BTC-USDT");
    for native in source.natives() {
        let candles = kucoin
            .fetch_candles(&CandleRequest::latest(&btc, *native, 1_600))
            .expect("candles");
        // Months reach back only to the market's listing; the rest need a second page.
        let wanted = if *native >= Timeframe::MONTH_1 {
            90
        } else {
            1_600
        };
        assert!(candles.len() >= wanted, "{native}: {}", candles.len());
        let newest = candles.last().unwrap();
        assert!(
            newest.close_time >= crate::clock::now_ms() - 60_000,
            "{native}"
        );
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{native}"
        );
        println!("{native:>4} {} candles", candles.len());
    }
    // Paging back past the listing stops, with everything there is.
    let days = kucoin
        .fetch_candles(&CandleRequest::between(
            &btc,
            Timeframe::DAY_1,
            0,
            crate::clock::now_ms(),
            10_000,
        ))
        .expect("all days");
    assert!(days.len() > 3_000 && days.len() < 10_000, "{}", days.len());
    let unknown = kucoin
        .fetch_candles(&CandleRequest::latest(
            &symbol(source, "NOPE-USDT"),
            Timeframe::HOUR_1,
            10,
        ))
        .unwrap_err();
    assert_eq!(unknown.kind, ErrorKind::UnknownSymbol);
    let quotes = kucoin
        .fetch_quotes(
            Market::Spot,
            &["BTC-USDT", "ETH-BTC"].map(|market| QuoteRequest::plain(source, market)),
        )
        .expect("quotes")
        .outcome
        .quotes;
    for market in ["BTC-USDT", "ETH-BTC"] {
        let quote = &quotes[market];
        assert!(quote.price > 0.0, "{market}");
        assert!(quote.previous_day_price.is_some(), "{market}");
        println!("{market} {quote:?}");
    }
}

/// The forming bar arrives on the socket at every native length, and a thin market's quiet does
/// not end it.
#[test]
#[ignore = "needs the network"]
fn live_kucoin_streams_the_forming_candle_of_every_native_length() {
    use crate::service::live::LiveFeed;
    use crate::service::notify::Notify;
    use degenview_market::venue::Venue;
    use degenview_market_core::Listing;
    use std::time::{Duration, Instant};

    let stream = venues().kucoin.candle_stream().expect("a candle stream");
    let listing = Listing::spot(DataSource::KuCoin);
    let feeds: Vec<_> = DataSource::KuCoin
        .natives()
        .iter()
        .map(|base| {
            let symbols = ["BTC-USDT", "ETH-USDT"]
                .map(|text| symbol(DataSource::KuCoin, text))
                .to_vec();
            let feed = LiveFeed::connect(stream, listing, symbols, *base, Notify::new(|| {}));
            (*base, feed.expect("a feed"))
        })
        .collect();
    let mut waiting: Vec<_> = feeds.iter().collect();
    let deadline = Instant::now() + Duration::from_secs(60);
    while !waiting.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(500));
        waiting.retain(|(base, feed)| {
            let updates = feed.inbox.drain();
            for (symbol, kline) in &updates {
                let now = crate::clock::now_ms();
                assert!(
                    kline.close_time >= now - 5_000,
                    "{base} {symbol}: {kline:?}"
                );
                assert!(kline.low <= kline.high, "{base} {symbol}: {kline:?}");
                println!("{base:>4} {symbol} close {}", kline.close);
            }
            updates.is_empty()
        });
    }
    let silent: Vec<_> = waiting.iter().map(|(base, _)| base.to_string()).collect();
    assert!(silent.is_empty(), "no candle for {silent:?}");
}

/// The socket takes every candle length up to a day (one it does not know refuses the whole
/// subscribe, so each has to be accepted), and the forming bar arrives on it.
#[test]
#[ignore = "needs the network"]
fn live_bitvavo_streams_the_forming_candle_of_every_streamed_length() {
    use crate::service::live::LiveFeed;
    use crate::service::notify::Notify;
    use degenview_market::venue::Venue;
    use degenview_market_core::Listing;
    use std::time::{Duration, Instant};

    let stream = venues().bitvavo.candle_stream().expect("a candle stream");
    let listing = Listing::spot(DataSource::Bitvavo);
    let streamed: Vec<Timeframe> = DataSource::Bitvavo
        .natives()
        .iter()
        .copied()
        .filter(|native| *native <= Timeframe::DAY_1)
        .collect();
    let feeds: Vec<_> = streamed
        .iter()
        .map(|base| {
            let symbols = ["BTC-EUR", "ETH-EUR"]
                .map(|text| symbol(DataSource::Bitvavo, text))
                .to_vec();
            let feed = LiveFeed::connect(stream, listing, symbols, *base, Notify::new(|| {}));
            (*base, feed.expect("a feed"))
        })
        .collect();
    let mut waiting: Vec<_> = feeds.iter().collect();
    let deadline = Instant::now() + Duration::from_secs(120);
    while !waiting.is_empty() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(500));
        waiting.retain(|(base, feed)| {
            let updates = feed.inbox.drain();
            for (symbol, kline) in &updates {
                let now = crate::clock::now_ms();
                assert!(
                    kline.close_time >= now - BITVAVO_QUIET_MS,
                    "{base} {symbol}: {kline:?}"
                );
                assert!(kline.low <= kline.high, "{base} {symbol}: {kline:?}");
                println!("{base:>4} {symbol} close {}", kline.close);
            }
            updates.is_empty()
        });
    }
    let silent: Vec<_> = waiting.iter().map(|(base, _)| base.to_string()).collect();
    assert!(silent.is_empty(), "no candle for {silent:?}");
    for weekly in [Timeframe::WEEK_1, Timeframe::MONTH_1] {
        let symbols = vec![symbol(DataSource::Bitvavo, "BTC-EUR")];
        assert!(LiveFeed::connect(stream, listing, symbols, weekly, Notify::new(|| {})).is_none());
    }
}

/// Perpetuals of the main dex and of a builder's, a numbered spot pair, search, prices and both
/// sockets. Only the newest few thousand candles of a length are kept, so no length is asked for
/// more than a page.
#[test]
#[ignore = "needs the network"]
fn live_hyperliquid_serves_perpetuals_spot_pairs_search_and_prices() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let hyperliquid = &venues().hyperliquid;
    for query in ["btc", "hype", "s&p 500", "nasdaq", "purr"] {
        let hits = search(hyperliquid, query).expect("search");
        println!(
            "{query}: {:?}",
            hits.iter()
                .take(6)
                .map(|hit| format!("{} {}", hit.symbol, hit.full_symbol))
                .collect::<Vec<_>>()
        );
        assert!(!hits.is_empty(), "{query}");
    }
    let now = crate::clock::now_ms();
    let fetch = |name: &str, timeframe: Timeframe, wanted: usize| {
        hyperliquid.fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Hyperliquid, name),
            timeframe,
            wanted,
        ))
    };
    let ordered = |name: &str, candles: &[Kline]| {
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{name}"
        );
    };
    for native in DataSource::Hyperliquid.natives() {
        let candles = fetch("BTC", *native, 350).expect("candles");
        println!("BTC {native}: {} bars", candles.len());
        assert!(candles.len() > 300, "{native}: {}", candles.len());
        ordered("BTC", &candles);
        let last = candles.last().expect("a candle");
        assert!(last.close_time >= now, "{native}: {last:?}");
    }
    // Weeks and months are folded from days, from Monday and from the first of the month.
    for timeframe in [Timeframe::WEEK_1, Timeframe::MONTH_1] {
        let candles = fetch("BTC", timeframe, 100).expect("folded candles");
        println!("BTC {timeframe}: {} bars", candles.len());
        assert!(candles.len() > 20, "{timeframe}");
        ordered("BTC", &candles);
    }
    for name in ["kPEPE", "xyz:SP500", "xyz:XYZ100", "PURR/USDC", "@107"] {
        let candles = fetch(name, Timeframe::HOUR_1, 200).expect(name);
        println!("{name}: {} bars, last {:?}", candles.len(), candles.last());
        assert!(!candles.is_empty(), "{name}");
        ordered(name, &candles);
    }
    // A refresh's window of a few bars holds all it asks for.
    let tail = fetch("BTC", Timeframe::MINUTE_1, TAIL_LIMIT as usize).expect("a tail");
    assert_eq!(tail.len(), TAIL_LIMIT as usize);
    assert!(tail.last().expect("a candle").close_time >= now, "{tail:?}");
    // A builder's ticker typed with its dex, in any case, is found as listed.
    let builder = search(hyperliquid, "IO:AAPL").expect("search");
    assert!(
        builder.iter().any(|hit| hit.full_symbol == "io:AAPL"),
        "{builder:?}"
    );
    let minutes = fetch("BTC", Timeframe::MINUTE_1, 4_000).expect("minutes");
    let older = hyperliquid
        .fetch_candles(&CandleRequest::between(
            &symbol(DataSource::Hyperliquid, "BTC"),
            Timeframe::HOUR_1,
            0,
            fetch("BTC", Timeframe::HOUR_1, 100).expect("hours")[0].open_time,
            200,
        ))
        .expect("an older page");
    assert!(minutes.len() > 3_000, "{}", minutes.len());
    assert_eq!(older.len(), 200);
    let error = fetch("NOPE", Timeframe::HOUR_1, 5).unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);

    for (market, names) in [
        (Market::Perpetual, ["BTC", "xyz:SP500"]),
        (Market::Spot, ["PURR/USDC", "@107"]),
    ] {
        let requests = names.map(|name| QuoteRequest::plain(DataSource::Hyperliquid, name));
        let quotes = hyperliquid
            .fetch_quotes(market, &requests)
            .expect("quotes")
            .outcome
            .quotes;
        println!("{quotes:?}");
        assert_eq!(quotes.len(), 2, "{market:?}");
    }
}

/// The shared sockets on the real venue: a market Hyperliquid does not list closes the socket it
/// is on; once nobody wants it the hub rebuilds the set and the others' candles flow again, and
/// adding a market to a running feed does not interrupt the candles it already had.
#[test]
#[ignore = "needs the network"]
fn live_hyperliquid_hub_drops_an_unlisted_market_and_rebuilds_without_a_gap() {
    use crate::service::live::LiveFeed;
    use crate::service::notify::Notify;
    use degenview_market::venue::Venue;
    use degenview_market_core::Listing;
    use degenview_market_core::exchange::Market;
    use std::time::{Duration, Instant};

    let stream = venues()
        .hyperliquid
        .candle_stream()
        .expect("a candle stream");
    let listing = Listing::new(DataSource::Hyperliquid, Market::Perpetual);
    let names = |names: &[&str]| -> Vec<VenueSymbol> {
        names
            .iter()
            .map(|name| symbol(DataSource::Hyperliquid, name))
            .collect()
    };
    let hears = |feed: &LiveFeed, market: &str, within: u64| {
        let deadline = Instant::now() + Duration::from_secs(within);
        while Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(250));
            if feed.inbox.drain().iter().any(|(name, _)| name == market) {
                return true;
            }
        }
        false
    };
    let connect = |markets: &[&str]| {
        LiveFeed::connect(
            stream,
            listing,
            names(markets),
            Timeframe::MINUTE_1,
            Notify::new(|| {}),
        )
        .expect("a feed")
    };

    let btc = connect(&["BTC"]);
    assert!(hears(&btc, "BTC", 60), "BTC streams alone");
    // Another reader adds a market: the set is rebuilt for both, BTC's candles keep coming and
    // no gap is reported.
    let eth = connect(&["ETH"]);
    assert!(hears(&eth, "ETH", 60), "ETH streams on the rebuilt set");
    assert!(
        hears(&btc, "BTC", 60),
        "BTC kept streaming across the rebuild"
    );
    assert!(btc.take_gaps().is_empty(), "a rebuild is no gap");
    // A market Hyperliquid does not list closes the socket: nobody hears anything while it is
    // asked for, and BTC is back once it is not.
    let bogus = connect(&["NOTAMARKET"]);
    btc.inbox.drain();
    std::thread::sleep(Duration::from_secs(8));
    let during = btc
        .inbox
        .drain()
        .iter()
        .filter(|(name, _)| name == "BTC")
        .count();
    println!("BTC candles while the unlisted market was asked for: {during}");
    drop(bogus);
    btc.inbox.drain();
    assert!(
        hears(&btc, "BTC", 90),
        "BTC streams again once the unlisted market is dropped"
    );
    assert!(hears(&eth, "ETH", 60));
}

/// The app pointed at the cutting proxy of the two tests below, until dropped: the setting is the
/// whole process's, so left behind it fails every test run after.
struct CuttingProxy;

impl CuttingProxy {
    /// `None`, having said why, when nothing listens where the proxy should.
    fn connect() -> Option<Self> {
        use crate::service::net::proxy::{ProxyConfig, ProxyMode};
        if std::net::TcpStream::connect(("127.0.0.1", 18089)).is_err() {
            println!("skipped: no proxy on 127.0.0.1:18089");
            return None;
        }
        let config = ProxyConfig {
            mode: ProxyMode::Manual,
            host: "127.0.0.1".to_owned(),
            port: Some(18089),
            ..ProxyConfig::default()
        };
        crate::service::net::apply_proxy_for_test(config, None);
        Some(Self)
    }
}

impl Drop for CuttingProxy {
    fn drop(&mut self) {
        crate::service::net::apply_proxy_for_test(Default::default(), None);
    }
}

/// A connection that breaks is a gap for its markets, and the feed hears candles again once it
/// reconnects. Run with a proxy that cuts its tunnels now and then listening on 127.0.0.1:18089
/// (a CONNECT proxy that closes every tunnel each 20 s); the test points the app's proxy at it.
#[test]
#[ignore = "needs the network and a proxy that cuts connections"]
fn live_binance_hub_reports_a_gap_when_the_connection_is_cut_and_recovers() {
    use crate::service::live::LiveFeed;
    use crate::service::notify::Notify;
    use degenview_market::venue::Venue;
    use degenview_market_core::Listing;
    use std::time::{Duration, Instant};

    let Some(_proxy) = CuttingProxy::connect() else {
        return;
    };
    let stream = venues().binance.candle_stream().expect("a candle stream");
    let listing = Listing::spot(DataSource::Binance);
    let markets = ["BTCUSDT", "ETHUSDT"].map(|name| symbol(DataSource::Binance, name));
    let feed = LiveFeed::connect(
        stream,
        listing,
        markets.to_vec(),
        Timeframe::MINUTE_1,
        Notify::new(|| {}),
    )
    .expect("a feed");
    let (mut gaps, mut heard_after_gap) = (0, 0);
    let end = Instant::now() + Duration::from_secs(75);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(250));
        let broken = feed.take_gaps();
        if !broken.is_empty() {
            gaps += 1;
            println!("gap for {broken:?}");
            assert!(broken.contains("btcusdt") && broken.contains("ethusdt"));
        }
        if !feed.inbox.drain().is_empty() && gaps > 0 {
            heard_after_gap += 1;
        }
    }
    println!("{gaps} gaps, {heard_after_gap} reads after the first");
    assert!(gaps >= 2, "the proxy cut the tunnel three times: {gaps}");
    assert!(heard_after_gap > 20, "candles flow after reconnects");
}

/// MEXC carries 30 markets a connection, so 35 are on two. When only one connection is cut,
/// the gap names the markets of that connection (30 or 5) and not all 35, and the others keep
/// their candles. Run with a proxy on 127.0.0.1:18089 that cuts only its newest tunnel every
/// 20 s (`ONE=1`).
#[test]
#[ignore = "needs the network and a proxy that cuts one connection"]
fn live_mexc_hub_gaps_only_the_markets_of_the_cut_connection() {
    use crate::service::live::LiveFeed;
    use crate::service::notify::Notify;
    use degenview_market::venue::Venue;
    use degenview_market_core::Listing;
    use std::time::{Duration, Instant};

    let Some(_proxy) = CuttingProxy::connect() else {
        return;
    };
    let stream = venues().mexc.candle_stream().expect("a candle stream");
    let names: Vec<String> = [
        "BTC", "ETH", "SOL", "XRP", "DOGE", "ADA", "AVAX", "LINK", "DOT", "LTC", "BCH", "TRX",
        "ATOM", "UNI", "ETC", "XLM", "NEAR", "APT", "ARB", "OP", "FIL", "INJ", "SUI", "SEI", "TIA",
        "PEPE", "SHIB", "AAVE", "MKR", "RUNE", "FTM", "ALGO", "EOS", "XMR", "ICP",
    ]
    .iter()
    .map(|coin| format!("{coin}USDT"))
    .collect();
    let symbols: Vec<VenueSymbol> = names
        .iter()
        .map(|name| symbol(DataSource::Mexc, name))
        .collect();
    let feed = LiveFeed::connect(
        stream,
        Listing::spot(DataSource::Mexc),
        symbols,
        Timeframe::MINUTE_1,
        Notify::new(|| {}),
    )
    .expect("a feed");
    let mut sizes = Vec::new();
    let mut heard = std::collections::BTreeSet::new();
    let end = Instant::now() + Duration::from_secs(80);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(250));
        let broken = feed.take_gaps();
        if !broken.is_empty() {
            println!("gap for {} markets", broken.len());
            sizes.push(broken.len());
        }
        heard.extend(feed.inbox.drain().into_iter().map(|(name, _)| name));
    }
    println!("{} markets heard; gap sizes {sizes:?}", heard.len());
    assert!(sizes.len() >= 2, "cut at least twice: {sizes:?}");
    assert!(
        sizes.iter().all(|size| *size == 30 || *size == 5),
        "a gap is one connection's markets, never all 35: {sizes:?}"
    );
    assert!(heard.len() > 20, "candles flow: {}", heard.len());
}

/// Both markets' candle sockets take their subscriptions, and the forming candle arrives.
#[test]
#[ignore = "needs the network"]
fn live_hyperliquid_streams_candles_and_prices() {
    use crate::service::live::LiveFeed;
    use crate::service::notify::Notify;
    use degenview_market::venue::Venue;
    use degenview_market_core::Listing;
    use degenview_market_core::exchange::Market;
    use std::time::{Duration, Instant};

    let hyperliquid = &venues().hyperliquid;
    let stream = hyperliquid.candle_stream().expect("a candle stream");
    for (market, names) in [
        (Market::Perpetual, ["BTC", "xyz:SP500"]),
        (Market::Spot, ["PURR/USDC", "@107"]),
    ] {
        let symbols = names.map(|name| symbol(DataSource::Hyperliquid, name));
        let feed = LiveFeed::connect(
            stream,
            Listing::new(DataSource::Hyperliquid, market),
            symbols.to_vec(),
            Timeframe::MINUTE_1,
            Notify::new(|| {}),
        )
        .expect("a feed");
        // One connection carries both: the busy perpetuals must each arrive over it.
        let wanted = if market == Market::Perpetual { 2 } else { 1 };
        let deadline = Instant::now() + Duration::from_secs(120);
        let mut seen = std::collections::BTreeSet::new();
        while seen.len() < wanted && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(250));
            seen.extend(feed.inbox.drain().into_iter().map(|(name, _)| name));
        }
        println!("{market:?}: {seen:?}");
        assert!(seen.len() >= wanted, "{market:?}: {seen:?}");
    }
    let weekly = LiveFeed::connect(
        stream,
        Listing::new(DataSource::Hyperliquid, Market::Perpetual),
        vec![symbol(DataSource::Hyperliquid, "BTC")],
        Timeframe::WEEK_1,
        Notify::new(|| {}),
    );
    assert!(weekly.is_none(), "weeks are folded, not streamed");
}

#[test]
#[ignore = "needs the network"]
fn live_kraken_serves_candles_pairs_and_every_native() {
    let kraken = &venues().kraken;
    let hits = search(kraken, "xbt/usd").expect("search");
    assert_eq!(hits[0].symbol, "BTC/USD");
    assert_eq!(hits[0].quote.as_deref(), Some("USD"));
    for native in DataSource::Kraken.natives() {
        let candles = kraken
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Kraken, "BTC/USD"),
                *native,
                100,
            ))
            .expect("candles");
        assert_eq!(candles.len(), 100, "{native}");
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{native}"
        );
    }
    // A weekly chart is folded from the 720 days Kraken holds.
    let weekly = kraken
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Kraken, "BTC/USD"),
            Timeframe::WEEK_1,
            500,
        ))
        .expect("weekly");
    assert!((90..=105).contains(&weekly.len()), "{}", weekly.len());
    // The chart's first 500 leave the rest of the 720 for one older page, then nothing.
    let shown = kraken
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Kraken, "BTC/USD"),
            Timeframe::HOUR_1,
            500,
        ))
        .expect("hourly");
    let end = shown[0].open_time;
    let older = kraken
        .fetch_candles(&CandleRequest::between(
            &symbol(DataSource::Kraken, "BTC/USD"),
            Timeframe::HOUR_1,
            0,
            end,
            1_000,
        ))
        .expect("older page");
    assert!((200..=225).contains(&older.len()), "{}", older.len());
    let end = older[0].open_time;
    let none = kraken
        .fetch_candles(&CandleRequest::between(
            &symbol(DataSource::Kraken, "BTC/USD"),
            Timeframe::HOUR_1,
            0,
            end,
            1_000,
        ))
        .expect("second older page");
    assert!(none.is_empty());
    // A tail refresh asks for little.
    let tail = kraken
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Kraken, "BTC/USD"),
            Timeframe::MINUTE_1,
            4,
        ))
        .expect("tail");
    assert_eq!(tail.len(), 4);
    let error = kraken
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Kraken, "NOPE/USD"),
            Timeframe::HOUR_1,
            5,
        ))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);
}

#[test]
#[ignore = "needs the network"]
fn live_gate_serves_candles_pairs_and_every_native() {
    let gate = &venues().gate;
    let hits = search(gate, "btc-usdt").expect("search");
    assert_eq!(hits[0].symbol, "BTC_USDT");
    assert_eq!(hits[0].quote.as_deref(), Some("USDT"));
    for native in DataSource::Gate.natives() {
        // More than one page of the shortest bars, so paging is exercised.
        let wanted = if *native == Timeframe::MINUTE_1 {
            1_500
        } else {
            350
        };
        let candles = gate
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Gate, "BTC_USDT"),
                *native,
                wanted,
            ))
            .expect("candles");
        // Months reach back only to the market's listing.
        if *native == Timeframe::MONTH_1 {
            assert!(candles.len() > 30, "{native}");
        } else {
            assert_eq!(candles.len(), wanted, "{native}");
        }
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{native}"
        );
    }
    // A 22-minute chart wants eleven thousand one-minute candles and Gate.io reaches back to
    // 8,900 of them: about 408 candles (days restart the buckets), none of them a fragment.
    let folded = gate
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Gate, "BTC_USDT"),
            Timeframe::parse("22m").unwrap(),
            500,
        ))
        .expect("folded candles");
    assert!((395..=420).contains(&folded.len()), "{}", folded.len());
    // Paging back from the first 500 reaches the end of what Gate.io holds without an error,
    // and the page after it is empty.
    let hour = gate
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Gate, "BTC_USDT"),
            Timeframe::MINUTE_1,
            500,
        ))
        .expect("minutes");
    let mut end = hour[0].open_time;
    let mut total = hour.len();
    loop {
        let page = gate
            .fetch_candles(&CandleRequest::between(
                &symbol(DataSource::Gate, "BTC_USDT"),
                Timeframe::MINUTE_1,
                0,
                end,
                1_000,
            ))
            .expect("an older page, or an empty one at the end");
        let Some(first) = page.first() else { break };
        total += page.len();
        end = first.open_time;
    }
    assert!((8_800..=8_900).contains(&total), "{total}");
    let error = gate
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Gate, "NOPE_USDT"),
            Timeframe::HOUR_1,
            5,
        ))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);
}

/// Fetches ETH from Binance, Coinbase, OKX, Kraken, Bybit, Bitget, Gate.io, MEXC, Bitvavo, KuCoin and a Uniswap pool and compares their buckets. Run with
/// `cargo test --release --lib live_sources_cut -- --ignored --nocapture`.
#[test]
#[ignore = "needs the network"]
fn live_sources_cut_the_same_buckets() {
    use degenview_market_core::DataSource::{
        Binance, Bitget, Bitvavo, Bybit, Coinbase, DexScreener, Gate, Kraken, KuCoin, Mexc, Okx,
    };
    let pool = "0x88e6a0c2ddd26feeb64f039a2c41296fcb3f5640";
    let odd = ["5m", "22m", "3h", "4h", "6h", "12h", "2D", "3D", "2W", "6M"]
        .map(|text| Timeframe::parse(text).expect("a timeframe"));
    for interval in Timeframe::LEGACY.into_iter().chain(odd) {
        let fetch = |source, symbol: &str| {
            fetch_klines(source, symbol, interval, 500)
                .map_err(|error| format!("{source:?} {interval}: {error:?}"))
        };
        let binance = fetch(Binance, "ETHUSDT").unwrap();
        let coinbase = fetch(Coinbase, "ETH-USD").unwrap();
        let okx = fetch(Okx, "ETH-USDT").unwrap();
        let kraken = fetch(Kraken, "ETH/USD").unwrap();
        let bybit = fetch(Bybit, "ETHUSDT").unwrap();
        let gate = fetch(Gate, "ETH_USDT").unwrap();
        let bitget = fetch(Bitget, "ETHUSDT").unwrap();
        let mexc = fetch(Mexc, "ETHUSDT").unwrap();
        let bitvavo = fetch(Bitvavo, "ETH-EUR").unwrap();
        let kucoin = fetch(KuCoin, "ETH-USDT").unwrap();
        // GeckoTerminal's free quota is small; a refusal skips it rather than failing the rest.
        let dex = fetch(DexScreener, pool)
            .map_err(|error| println!("skipped: {error}"))
            .ok();
        let opens = |bars: &[Kline]| -> std::collections::BTreeSet<i64> {
            bars.iter().map(|bar| bar.open_time).collect()
        };
        let (b, c, o, k, y, g, m, v) = (
            opens(&binance),
            opens(&coinbase),
            opens(&okx),
            opens(&kraken),
            opens(&bybit),
            opens(&gate),
            opens(&mexc),
            opens(&bitvavo),
        );
        let d = dex.as_deref().map(opens);
        let t = opens(&bitget);
        let u = opens(&kucoin);
        // Compare inside the range every source covers.
        let from = [
            b.first(),
            c.first(),
            o.first(),
            k.first(),
            y.first(),
            g.first(),
            m.first(),
            v.first(),
            t.first(),
            u.first(),
            d.as_ref().and_then(|d| d.first()),
        ]
        .into_iter()
        .flatten()
        .max()
        .copied()
        .unwrap();
        // Binance is the reference. A bar it opens after ours were read is not compared.
        let to = *b.last().unwrap();
        let within = |set: &std::collections::BTreeSet<i64>| -> Vec<i64> {
            set.range(from..=to).copied().collect()
        };
        println!(
            "{interval:>3}: binance {:>4} coinbase {:>4} okx {:>4} kraken {:>4} bybit {:>4} gate {:>4} mexc {:>4} bitvavo {:>4} dex {:>4} | shared range {:>4} bars",
            b.len(),
            c.len(),
            o.len(),
            k.len(),
            y.len(),
            g.len(),
            m.len(),
            v.len(),
            d.as_ref().map_or(0, |d| d.len()),
            within(&b).len(),
        );
        let reference = within(&b);
        for (name, set) in [
            ("kucoin", Some(&u)),
            ("coinbase", Some(&c)),
            ("okx", Some(&o)),
            ("kraken", Some(&k)),
            ("bybit", Some(&y)),
            ("gate", Some(&g)),
            ("mexc", Some(&m)),
            ("bitvavo", Some(&v)),
            ("bitget", Some(&t)),
            ("dexscreener", d.as_ref()),
        ] {
            let Some(set) = set else { continue };
            let theirs = within(set);
            let off: Vec<i64> = theirs
                .iter()
                .copied()
                .filter(|time| !b.contains(time))
                .collect();
            assert!(off.is_empty(), "{interval} {name} cuts elsewhere: {off:?}");
            // An exchange has no bar for an outage or a span nobody traded (Coinbase has none
            // for `ETH-USD` 2026-12-19 17:00 UTC), so a few may be missing.
            let missing = reference.len() - theirs.len();
            assert!(
                missing <= 1 + reference.len() / 50,
                "{interval} {name}: {missing} of {} missing",
                reference.len()
            );
        }
    }
}

#[test]
#[ignore = "needs the network and a Fusion key in DEGENVIEW_BITPANDA_API_KEY"]
fn live_bitpanda_lists_charts_and_prices_its_markets() {
    use crate::service::keychain::api_keys::BITPANDA_API_KEY_ENV;
    if std::env::var(BITPANDA_API_KEY_ENV).is_err() {
        return;
    }
    let bitpanda = &venues().bitpanda;
    bitpanda.test_connection().expect("the key works");
    let hits = search(bitpanda, "btc-eur").expect("search");
    assert_eq!(hits[0].symbol, "BTC-EUR");
    let pair = symbol(DataSource::Bitpanda, "BTC-EUR");
    // More days than one request holds, so the page before is read too.
    for (length, count) in [
        ("1m", 100),
        ("10m", 100),
        ("4h", 100),
        ("1D", 2_000),
        ("1W", 50),
    ] {
        let candles = bitpanda
            .fetch_candles(&CandleRequest::latest(
                &pair,
                Timeframe::parse(length).unwrap(),
                count,
            ))
            .expect(length);
        assert!(candles.len() > count / 2, "{length}: {}", candles.len());
        assert!(
            candles.iter().all(|c| c.high >= c.low && c.close > 0.0),
            "{length}"
        );
        assert!(
            candles.windows(2).all(|w| w[0].open_time < w[1].open_time),
            "{length}"
        );
    }
}

#[test]
#[ignore = "needs the network and a Tiingo token in DEGENVIEW_TIINGO_API_KEY"]
fn live_tiingo_draws_forex_from_the_archive_on_the_forex_day() {
    use crate::service::keychain::api_keys::TIINGO_API_KEY_ENV;
    if std::env::var(TIINGO_API_KEY_ENV).is_err() {
        return;
    }
    let tiingo = &venues().tiingo;
    tiingo.test_connection().expect("the token works");
    let hits = search(tiingo, "eur/usd").expect("search");
    assert_eq!(hits[0].symbol, "eurusd");
    let eurusd = symbol(DataSource::Tiingo, "EURUSD");
    // One request: the newest 200 days of half hours, then every length from the archive.
    let days = tiingo
        .fetch_candles(&CandleRequest::latest(&eurusd, Timeframe::DAY_1, 100))
        .expect("days");
    assert_eq!(days.len(), 100);
    for day in &days {
        let ny = day.open_time - 5 * 3_600_000;
        let weekday = (ny.div_euclid(86_400_000) + 3).rem_euclid(7);
        // Opens on the evening before a weekday: Sunday to Thursday in New York.
        assert!(weekday == 6 || weekday < 4, "{day:?}");
    }
    for length in ["30m", "1h", "4h", "1W", "1M"] {
        let candles = tiingo
            .fetch_candles(&CandleRequest::latest(
                &eurusd,
                Timeframe::parse(length).unwrap(),
                20,
            ))
            .expect(length);
        assert!(!candles.is_empty(), "{length}");
        assert!(
            candles.iter().all(|c| c.high >= c.low && c.close > 0.5),
            "{length}"
        );
    }
    // An older page reaches back past the first window.
    let first = days[0].open_time;
    let older = tiingo
        .fetch_candles(&CandleRequest::between(
            &eurusd,
            Timeframe::DAY_1,
            0,
            first,
            150,
        ))
        .expect("older days");
    assert_eq!(older.len(), 150);
    assert!(older.last().unwrap().open_time < first);
}

#[test]
#[ignore = "needs the network, an open forex market and a Tiingo token in DEGENVIEW_TIINGO_API_KEY"]
fn live_tiingo_streams_the_forming_half_hour_of_a_pair() {
    use crate::service::keychain::api_keys::TIINGO_API_KEY_ENV;
    use crate::service::live::LiveFeed;
    use crate::service::notify::Notify;
    use degenview_market::venue::Venue;
    use degenview_market_core::Listing;
    use degenview_market_core::market::session::forex;
    if std::env::var(TIINGO_API_KEY_ENV).is_err() || !forex::is_open(crate::clock::now_ms()) {
        return;
    }
    let stream = venues().tiingo.candle_stream().expect("a candle socket");
    let feed = LiveFeed::connect(
        stream,
        Listing::spot(DataSource::Tiingo),
        vec![symbol(DataSource::Tiingo, "eurusd")],
        Timeframe::MINUTE_30,
        Notify::new(|| {}),
    )
    .expect("a feed");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut updates = Vec::new();
    while updates.is_empty() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(250));
        updates = feed.inbox.drain();
    }
    let (symbol, candle) = updates.pop().expect("a quote within 30 seconds");
    assert_eq!(symbol, "eurusd");
    let now = crate::clock::now_ms();
    assert!(candle.open_time <= now && now - candle.open_time < 30 * 60_000);
    assert!(candle.low <= candle.close && candle.close <= candle.high);
}

/// `^VIX` through the app's own fetch: whatever the day, its hours and half hours open on its two
/// runs (from 03:15 and from 09:30 New York) and nowhere outside them.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_cuts_vix_on_its_own_day() {
    use degenview_market_core::market::session;
    for (timeframe, minutes) in [(Timeframe::MINUTE_30, 30), (Timeframe::HOUR_1, 60)] {
        let candles = fetch_klines(DataSource::Yahoo, "^VIX", timeframe, 200).expect("candles");
        assert!(candles.len() > 60, "{}", candles.len());
        for candle in &candles {
            let day = session::local_day(candle.open_time);
            let into = (candle.open_time - session::midnight_ms(day)) / 60_000;
            let anchor = if into < 570 { 195 } else { 570 };
            assert!((195..975).contains(&into), "{into}");
            assert_eq!((into - anchor) % minutes, 0, "{timeframe} opens at {into}");
            println!(
                "{timeframe} {day} {:02}:{:02} o={:.2} h={:.2} l={:.2} c={:.2}",
                into / 60,
                into % 60,
                candle.open,
                candle.high,
                candle.low,
                candle.close
            );
        }
    }
}

/// `^VIX`'s days load from any start, a weekend's included: Yahoo itself answers a 500 for a window
/// that opens on 2024-03-10, the Sunday US daylight saving time began.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_vix_days() {
    let newest = fetch_klines(DataSource::Yahoo, "^VIX", Timeframe::DAY_1, 500).expect("candles");
    // A few short of 500: Yahoo sends rows on holidays, which the index's grid leaves out.
    assert!(newest.len() > 480, "{}", newest.len());
    // 2024-03-10 10:00 UTC to 2024-03-20.
    let (start, end) = (1_710_064_800_000, 1_710_892_800_000);
    let spring = fetch_candles(&CandleRequest::between(
        &symbol(DataSource::Yahoo, "^VIX"),
        Timeframe::DAY_1,
        start,
        end,
        100,
    ))
    .expect("candles");
    // The Monday after it to the Tuesday of the week after.
    assert_eq!(spring.len(), 7, "{spring:?}");
}

/// Yahoo's quotes are as late as `DataSource::data_delay` declares: a declared delay covers what
/// is measured (a price alert allows that and a minute), and a market declared current is. Run it
/// in New York hours, 09:30 to 14:20 for the grain among them; a failure means Yahoo changed a
/// market's delay.
#[test]
#[ignore = "needs the network and an open US session"]
fn live_yahoo_quotes_are_as_late_as_declared() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let symbols = [
        "^RUT", "^NYA", "^OEX", "^MID", "^VIX", "^GSPC", "^NDX", "^DJI", "AAPL", "ES=F", "GC=F",
        "ZC=F", "USDCHF=X",
    ];
    let requests: Vec<_> = symbols
        .iter()
        .map(|symbol| QuoteRequest::plain(DataSource::Yahoo, symbol))
        .collect();
    let now = crate::clock::now_ms();
    // A shut market's quote is as old as its close, which says nothing about the delay.
    let grid = degenview_market_core::market::bucket::Grid::UsEquities;
    if !grid.is_open(now) || !grid.is_open(now - 30 * 60_000) {
        println!("skipped: New York is shut, or has only just opened");
        return;
    }
    let fetched = venues()
        .yahoo
        .fetch_quotes(Market::Spot, &requests)
        .expect("quotes");
    for symbol in symbols {
        let at = fetched.outcome.quotes[symbol].timestamp_ms.expect("a time");
        let age = (now - at) / 1000;
        let delay = DataSource::Yahoo
            .data_delay(symbol)
            .map_or(0, |delay| delay.as_secs() as i64);
        println!("{symbol:6} age {age:4} s, declared {delay} s");
        assert!(
            (delay - 60..delay + 60).contains(&age),
            "{symbol}: {age} s old"
        );
    }
}

#[test]
#[ignore = "needs the network and an Oanda login in DEGENVIEW_OANDA_ACCOUNT_ID and DEGENVIEW_OANDA_ACCESS_TOKEN"]
fn live_oanda_answers_for_every_market_it_quotes_without_trading_it() {
    use crate::service::keychain::api_keys::{OANDA_ACCESS_TOKEN_ENV, OANDA_ACCOUNT_ID_ENV};
    use degenview_market::venue::Venue;
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    use degenview_market_core::market::oanda::QUOTED_MARKETS;
    if std::env::var(OANDA_ACCOUNT_ID_ENV).is_err()
        || std::env::var(OANDA_ACCESS_TOKEN_ENV).is_err()
    {
        return;
    }
    let oanda = &venues().oanda;
    // The account trades currency pairs only; gold is found beside them.
    let hits = search(oanda, "xauusd").expect("search");
    assert_eq!(hits[0].symbol, "XAU_USD");
    let quotes: &dyn QuoteSource = oanda.quotes().expect("a quote source");
    let mut priced = 0;
    let mut unpriced = Vec::new();
    for market in QUOTED_MARKETS {
        let market_symbol = symbol(DataSource::Oanda, market.name);
        // A name the venue no longer knows answers 400 here: the table has moved with Oanda.
        oanda
            .fetch_candles(&CandleRequest::latest(
                &market_symbol,
                Timeframe::MINUTE_1,
                1,
            ))
            .unwrap_or_else(|error| panic!("{}: {error:?}", market.name));
        // And it has to come back from `/pricing`, or its watchlist row stays blank for good.
        let requests = [QuoteRequest::plain(DataSource::Oanda, market.name)];
        let outcome = quotes
            .fetch_quotes(Market::Spot, &requests)
            .unwrap_or_else(|error| panic!("{}: {error:?}", market.name))
            .outcome;
        if outcome.quotes.contains_key(market.name) {
            priced += 1;
        } else {
            unpriced.push(market.name);
        }
    }
    // A shut market answers with no prices at all, which says nothing of one name.
    if priced == 0 {
        eprintln!("no prices at all: the market is shut");
        return;
    }
    assert!(
        unpriced.is_empty(),
        "{unpriced:?} are quoted but not priced"
    );
}

#[test]
#[ignore = "needs the network"]
fn live_biquote_searches_charts_and_quotes_every_kind_of_market() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let biquote = &venues().biquote;
    for (typed, id) in [
        ("eur/usd", "EURUSD"),
        ("gold", "XAUUSD"),
        ("us500", "US500"),
        ("apple", "AAPL"),
        ("btcusdt", "BTCUSDT"),
    ] {
        let hits = search(biquote, typed).expect(typed);
        assert!(hits.iter().any(|hit| hit.symbol == id), "{typed}: {hits:?}");
        let market = symbol(DataSource::Biquote, id);
        for length in ["1m", "30m", "1h", "4h", "1d", "1W"] {
            let candles = biquote
                .fetch_candles(&CandleRequest::latest(
                    &market,
                    Timeframe::parse(length).unwrap(),
                    100,
                ))
                .expect(length);
            assert!(!candles.is_empty(), "{id} {length}");
            // A traded amount or a tick count: every market draws volume bars.
            assert!(
                candles.iter().any(|candle| candle.volume > 0.0),
                "{id} {length}"
            );
            assert!(
                candles
                    .windows(2)
                    .all(|pair| pair[0].open_time < pair[1].open_time),
                "{id} {length}"
            );
        }
    }
    let asked: Vec<_> = ["EURUSD", "AAPL", "BTCUSDT", "NOSUCHMARKET"]
        .map(|id| QuoteRequest::plain(DataSource::Biquote, id))
        .into();
    let first = biquote.fetch_quotes(Market::Spot, &asked).expect("quotes");
    assert_eq!(first.outcome.quotes.len(), 3);
    assert!(first.outcome.rejected.contains("NOSUCHMARKET"));
    first.background.expect("closes to read").run();
    let second = biquote.fetch_quotes(Market::Spot, &asked).expect("quotes");
    for (id, quote) in &second.outcome.quotes {
        assert!(quote.price > 0.0, "{id}");
        assert!(quote.previous_day_price.is_some(), "{id}");
    }
}

#[test]
#[ignore = "needs the network"]
fn live_vci_serves_candles_search_and_quotes() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let vci = &venues().vci;
    for (typed, id) in [("fpt", "FPT"), ("vnindex", "VNINDEX")] {
        let hits = search(vci, typed).expect(typed);
        assert!(
            hits.iter().any(|hit| hit.full_symbol == id),
            "{typed}: {hits:?}"
        );
        let market = symbol(DataSource::Vci, id);
        for length in ["1m", "30m", "1h", "4h", "1d", "1W"] {
            let candles = vci
                .fetch_candles(&CandleRequest::latest(
                    &market,
                    Timeframe::parse(length).unwrap(),
                    100,
                ))
                .expect(length);
            assert!(!candles.is_empty(), "{id} {length}");
            assert!(
                candles
                    .windows(2)
                    .all(|pair| pair[0].open_time < pair[1].open_time),
                "{id} {length}"
            );
        }
    }
    // Every index future has candles, and a quote from the contract its name means now.
    let futures: Vec<&str> = degenview_market_core::market::contract::listed_by(DataSource::Vci)
        .map(|future| future.symbol)
        .collect();
    for id in &futures {
        let candles = vci
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Vci, id),
                Timeframe::DAY_1,
                3,
            ))
            .expect(id);
        assert!(!candles.is_empty(), "{id}");
    }
    let asked: Vec<_> = futures
        .iter()
        .map(|id| QuoteRequest::plain(DataSource::Vci, id))
        .collect();
    let fetched = vci.fetch_quotes(Market::Spot, &asked).expect("futures");
    assert_eq!(fetched.outcome.quotes.len(), futures.len(), "{fetched:?}");
    let asked: Vec<_> = ["FPT", "VNINDEX", "NOSUCHMARKET"]
        .map(|id| QuoteRequest::plain(DataSource::Vci, id))
        .into();
    let fetched = vci.fetch_quotes(Market::Spot, &asked).expect("quotes");
    assert_eq!(fetched.outcome.quotes.len(), 2);
    assert!(fetched.outcome.rejected.contains("NOSUCHMARKET"));
    assert!(fetched.outcome.quotes["FPT"].previous_day_price.is_some());
    // A window before the listing answers empty, not an error.
    let market = symbol(DataSource::Vci, "FPT");
    let old = vci
        .fetch_candles(&CandleRequest::between(
            &market,
            Timeframe::DAY_1,
            0,
            946_684_800_000,
            10,
        ))
        .expect("old range");
    assert!(old.is_empty());
}

/// The Moscow Exchange's ISS service is certified by the Russian root (`service::net::trust`), so
/// this goes through the app's transport, which trusts it for that host.
#[test]
#[ignore = "needs the network"]
fn live_moex_serves_candles_search_and_quotes() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let moex = &venues().moex;
    for typed in ["sber", "сбербанк", "gazprom"] {
        let hits = search(moex, typed).expect(typed);
        assert!(!hits.is_empty(), "{typed}");
    }
    let hits = search(moex, "sber").expect("sber");
    assert!(hits.iter().any(|hit| hit.full_symbol == "SBER"), "{hits:?}");
    let etfs = search(moex, "tmos").expect("tmos");
    assert!(
        etfs.iter().any(|hit| hit.full_symbol == "TMOS" && hit.etf),
        "{etfs:?}"
    );
    let market = symbol(DataSource::Moex, "SBER");
    for length in ["1m", "10m", "30m", "1h", "4h", "1d", "1W", "1M", "3M"] {
        let candles = moex
            .fetch_candles(&CandleRequest::latest(
                &market,
                Timeframe::parse(length).unwrap(),
                100,
            ))
            .expect(length);
        assert!(candles.len() >= 50, "{length}: {}", candles.len());
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{length}"
        );
    }
    // Older pages: a cursor three weeks back, in minutes.
    let cursor = crate::clock::now_ms() - 21 * 86_400_000;
    let older = moex
        .fetch_candles(&CandleRequest::between(
            &market,
            Timeframe::MINUTE_1,
            0,
            cursor,
            300,
        ))
        .expect("older minutes");
    assert_eq!(older.len(), 300);
    assert!(older.iter().all(|candle| candle.open_time < cursor));
    // A window before the listing answers empty, not an error.
    let old = moex
        .fetch_candles(&CandleRequest::between(
            &market,
            Timeframe::DAY_1,
            0,
            946_684_800_000,
            10,
        ))
        .expect("old range");
    assert!(old.is_empty());
    let unknown = symbol(DataSource::Moex, "NOSUCHSHARE");
    let error = moex
        .fetch_candles(&CandleRequest::latest(&unknown, Timeframe::HOUR_1, 10))
        .expect_err("unknown");
    assert_eq!(
        error.kind,
        degenview_market::error::ErrorKind::UnknownSymbol
    );
    let asked: Vec<_> = ["SBER", "GAZP", "NOSUCHSHARE"]
        .map(|id| QuoteRequest::plain(DataSource::Moex, id))
        .into();
    let fetched = moex.fetch_quotes(Market::Spot, &asked).expect("quotes");
    assert_eq!(fetched.outcome.quotes.len(), 2);
    assert!(fetched.outcome.rejected.contains("NOSUCHSHARE"));
    assert!(fetched.outcome.quotes["SBER"].previous_day_price.is_some());
    assert!(
        moex.stock_listing("SBER").expect("listing").is_some(),
        "the listing names SBER"
    );
}

#[test]
#[ignore = "needs the network"]
fn live_bitstamp_serves_candles_pairs_quotes_and_every_native() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};

    let bitstamp = &venues().bitstamp;
    let hits = search(bitstamp, "btc/usd").expect("search");
    assert_eq!(hits[0].symbol, "BTCUSD");
    assert_eq!(hits[0].quote.as_deref(), Some("USD"));
    let market = symbol(DataSource::Bitstamp, "BTCUSD");
    let now = crate::clock::now_ms();
    for native in DataSource::Bitstamp.natives() {
        // More than one page, so the cursor is exercised.
        let candles = bitstamp
            .fetch_candles(&CandleRequest::latest(&market, *native, 1_500))
            .unwrap_or_else(|error| panic!("{native}: {error:?}"));
        assert_eq!(candles.len(), 1_500, "{native}");
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[1].open_time - pair[0].open_time == native.nominal_ms()),
            "{native} has a gap or a repeat"
        );
        let newest = candles.last().expect("a candle");
        assert!(newest.close_time >= now, "{native} lacks the forming bar");
    }
    // The first years of the exchange.
    let first = bitstamp
        .fetch_candles(&CandleRequest::between(
            &market,
            Timeframe::DAY_1,
            0,
            1_340_000_000_000,
            1_000,
        ))
        .expect("the oldest days");
    assert!(first.first().expect("a day").open_time < 1_320_000_000_000);
    let quotes = bitstamp
        .fetch_quotes(
            degenview_market_core::exchange::Market::Spot,
            &["BTCUSD", "BTCEUR"].map(|id| QuoteRequest {
                symbol: symbol(DataSource::Bitstamp, id),
                chain: None,
            }),
        )
        .expect("quotes")
        .outcome
        .quotes;
    assert_eq!(quotes.len(), 2);
    assert!(quotes["BTCUSD"].previous_day_price.is_some());
    let error = bitstamp
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Bitstamp, "NOPEUSD"),
            Timeframe::HOUR_1,
            10,
        ))
        .expect_err("unknown market");
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);
}

/// Alpaca's chain, a contract's candles and its quote, on the free indicative feed. Needs keys in
/// the environment.
#[test]
#[ignore = "needs the network and Alpaca keys"]
fn live_alpaca_lists_an_option_chain_and_charts_one_of_its_contracts() {
    use crate::service::option_chain;
    if std::env::var_os(crate::service::keychain::api_keys::ALPACA_KEY_ID_ENV).is_none() {
        eprintln!("no Alpaca keys in the environment: nothing checked");
        return;
    }
    let chain = option_chain(DataSource::Alpaca, "AAPL", None).expect("chain");
    assert!(chain.expiries.len() > 4, "{:?}", chain.expiries);
    let price = chain.underlying_price.expect("a share price");
    let call = chain
        .calls
        .iter()
        .min_by(|a, b| {
            (a.strike - price)
                .abs()
                .total_cmp(&(b.strike - price).abs())
        })
        .expect("a call");
    eprintln!("price {price}, {call:?}");
    for timeframe in [Timeframe::DAY_1, Timeframe::MINUTE_5] {
        let bars = venues()
            .alpaca
            .fetch_candles(&CandleRequest::latest(
                &symbol(DataSource::Alpaca, &call.symbol),
                timeframe,
                50,
            ))
            .expect("candles");
        eprintln!("{timeframe}: {} bars, last {:?}", bars.len(), bars.last());
    }
}

/// Watches the join of the history and the listing for `DEGENVIEW_JOIN_MINUTES` (default 12)
/// minutes: every minute each index is charted at five minutes, and the step from the last closed
/// reading to the listing's newest figure is printed beside the steps of the readings before it.
/// The factors are measured as snapshots meet the history, so after the first few minutes no
/// index steps at the join by more than the market moved. Run with `--nocapture`.
#[test]
#[ignore = "needs the network and takes minutes"]
fn live_crypto_cap_join_steps() {
    use degenview_market_core::market::crypto_cap::CRYPTO_CAPS;
    let source = DataSource::CryptoCap;
    let minutes: u64 = std::env::var("DEGENVIEW_JOIN_MINUTES")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(12);
    for round in 0..minutes {
        let mut line = format!("{round:>2}:");
        for cap in &CRYPTO_CAPS {
            let candles = venues()
                .venue(source)
                .candles()
                .fetch(&CandleRequest::latest(
                    &symbol(source, cap.symbol),
                    Timeframe::MINUTE_5,
                    24,
                ))
                .unwrap_or_else(|error| panic!("{}: {error:?}", cap.symbol));
            let step = |at: usize| {
                let (a, b) = (&candles[at - 1], &candles[at]);
                (b.close / a.close - 1.0) * 100.0
            };
            let last = candles.len() - 1;
            line.push_str(&format!(
                "  {} {:+.3}% (before {:+.3}, {:+.3})",
                cap.symbol,
                step(last),
                step(last - 1),
                step(last - 2)
            ));
        }
        println!("{line}");
        std::thread::sleep(std::time::Duration::from_secs(60));
    }
}

/// Scrolling back on the indices, as a chart does it: page after page of daily and 12-hour candles
/// to the start of the history, each ending where the one before began, with no candle far from
/// its neighbours; and one page of the indices that read coin histories too.
#[test]
#[ignore = "needs the network and takes minutes"]
fn live_crypto_cap_pages_back_to_the_start_of_the_history() {
    let source = DataSource::CryptoCap;
    let fetch = |id: &str, request: CandleRequest<'_>| {
        venues()
            .venue(source)
            .candles()
            .fetch(&request)
            .unwrap_or_else(|error| panic!("{id}: {error:?}"))
    };
    for (id, timeframe, pages) in [
        ("TOTAL2", Timeframe::DAY_1, usize::MAX),
        ("TOTAL2", Timeframe::parse("12h").unwrap(), usize::MAX),
        ("TOTAL2", Timeframe::parse("4h").unwrap(), 3),
        ("USDT.D", Timeframe::DAY_1, 2),
        ("OTHERS.D", Timeframe::DAY_1, 2),
    ] {
        let market = symbol(source, id);
        let mut held = fetch(id, CandleRequest::latest(&market, timeframe, 500));
        for _ in 0..pages {
            let end = held[0].open_time;
            let mut page = fetch(
                id,
                CandleRequest::between(&market, timeframe, 0, end, 1_000),
            );
            if page.is_empty() {
                break;
            }
            assert!(page.iter().all(|candle| candle.open_time < end), "{id}");
            page.append(&mut held);
            held = page;
        }
        println!(
            "{id} {}: {} candles from {}",
            timeframe.label(),
            held.len(),
            degenview_market_core::calendar::iso8601(held[0].open_time)
        );
        let gap = held
            .windows(2)
            .map(|pair| (pair[1].open_time - pair[0].open_time) / timeframe.nominal_ms())
            .max();
        println!("  longest step between candles: {gap:?} candles");
        // A dominance or a cap does not leave its neighbours by half within one candle, from 2019
        // on. The market itself did before.
        for candle in held.iter().filter(|c| c.open_time >= 1_546_300_800_000) {
            let body = candle.open.max(candle.close);
            assert!(
                candle.high < body * 1.5,
                "{id} {}: {candle:?}",
                timeframe.label()
            );
        }
    }
}

/// CoinMarketCap's website data, through the app's own wiring: each index at 5 minutes, 1 hour and
/// 1 day (cut by what the endpoint answers: no key, a second apart), its search and its prices.
/// Run with `--nocapture` to see the newest values.
#[test]
#[ignore = "needs the network"]
fn live_crypto_cap_serves_every_index_at_five_minutes_one_hour_and_one_day() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    use degenview_market_core::market::crypto_cap::CRYPTO_CAPS;
    let crypto_cap = &venues().crypto_cap;
    let source = DataSource::CryptoCap;
    let timeframes = [
        Timeframe::MINUTE_5,
        Timeframe::HOUR_1,
        Timeframe::DAY_1,
        Timeframe::WEEK_1,
    ];
    for timeframe in timeframes {
        let mut newest = Vec::new();
        for cap in &CRYPTO_CAPS {
            let candles = venues()
                .venue(source)
                .candles()
                .fetch(&CandleRequest::latest(
                    &symbol(source, cap.symbol),
                    timeframe,
                    500,
                ))
                .unwrap_or_else(|error| panic!("{} {timeframe}: {error:?}", cap.symbol));
            let last = candles.last().expect("a candle");
            println!(
                "{:<7} {:>3}: {:>4} candles, newest {} close {:.2}",
                cap.symbol,
                timeframe.label(),
                candles.len(),
                last.open_time,
                last.close
            );
            assert!(
                candles
                    .windows(2)
                    .all(|pair| pair[0].open_time < pair[1].open_time),
                "{} {timeframe}",
                cap.symbol
            );
            // A candle is a sample, not a range of its own.
            assert_eq!(last.volume, 0.0);
            newest.push(last.close);
        }
        let [
            total,
            total2,
            total3,
            bitcoin,
            ether,
            tether,
            others,
            others_share,
        ] = newest[..]
        else {
            panic!("eight indices");
        };
        assert!(total3 > others && others > 0.0, "{timeframe}: {newest:?}");
        assert!(
            (3.0..30.0).contains(&others_share),
            "OTHERS.D {others_share}"
        );
        assert!(
            total > total2 && total2 > total3 && total3 > 0.0,
            "{timeframe}: {newest:?}"
        );
        assert!((30.0..80.0).contains(&bitcoin), "BTC.D {bitcoin}");
        assert!((1.0..30.0).contains(&ether), "ETH.D {ether}");
        assert!((1.0..20.0).contains(&tether), "USDT.D {tether}");
    }
    // One minute is finer than any reading.
    let error = venues()
        .venue(source)
        .candles()
        .fetch(&CandleRequest::latest(
            &symbol(source, "TOTAL"),
            Timeframe::MINUTE_1,
            10,
        ))
        .unwrap_err();
    assert!(error.is_unsupported_interval());
    let hits = search(crypto_cap, "total").expect("search");
    assert_eq!(hits[0].full_symbol, "TOTAL");
    let quotes = crypto_cap
        .fetch_quotes(
            Market::Spot,
            &["TOTAL", "BTC.D", "USDT.D", "OTHERS.D"].map(|id| QuoteRequest::plain(source, id)),
        )
        .expect("quotes")
        .outcome
        .quotes;
    println!("quotes: {quotes:?}");
    assert_eq!(quotes.len(), 4);
    assert!(quotes["TOTAL"].previous_day_price.is_some());
    assert!(quotes["USDT.D"].previous_day_price.is_some());
    // TradingView's definition: TOTAL is the market cap of the top 125 coins of the listing
    // (its support article 43000550480), asked for here apart from the venue and summed by hand.
    let raw = crate::service::net::http::get_raw(
        "https://api.coinmarketcap.com/data-api/v3/cryptocurrency/listing?start=1&limit=200&sortBy=market_cap&sortType=desc&convert=USD&cryptoType=all&tagType=all&audited=false",
        &[("Accept", "application/json")],
        1 << 21,
    )
    .expect("the listing");
    let listing: serde_json::Value = serde_json::from_str(&raw.body).expect("json");
    let mut caps: Vec<f64> = listing["data"]["cryptoCurrencyList"]
        .as_array()
        .expect("coins")
        .iter()
        .filter_map(|coin| {
            coin["quotes"]
                .as_array()?
                .iter()
                .find(|quote| quote["name"] == "USD")?["marketCap"]
                .as_f64()
        })
        .filter(|cap| *cap > 0.0)
        .collect();
    caps.sort_by(|a, b| b.total_cmp(a));
    let top_125: f64 = caps.iter().take(125).sum();
    let total = quotes["TOTAL"].price;
    println!("TOTAL {total:.0} against the listing's top 125 {top_125:.0}");
    assert!(
        (total / top_125 - 1.0).abs() < 0.01,
        "TOTAL {total} is not within 1 % of the top 125's {top_125}"
    );
}

/// Polymarket's price history moved from the CLOB (retired, `410 Gone`) to the data API's
/// `/v2/prices-history`: the busiest live market still draws a line at a minute, an hour, a day, a
/// week and a month.
#[test]
#[ignore = "needs the network"]
fn live_polymarket_serves_a_price_line_from_the_data_api() {
    use degenview_market::venue::search::Trending;
    let polymarket = &venues().polymarket;
    let token = polymarket
        .fetch_trending(5)
        .expect("trending")
        .into_iter()
        .map(|hit| hit.full_symbol)
        .next()
        .expect("a live market");
    for timeframe in [
        Timeframe::MINUTE_1,
        Timeframe::HOUR_1,
        Timeframe::DAY_1,
        Timeframe::WEEK_1,
        Timeframe::MONTH_1,
    ] {
        let line = fetch_klines(DataSource::Polymarket, &token, timeframe, 300)
            .unwrap_or_else(|error| panic!("{timeframe} of {token}: {error:?}"));
        // A market under a day old has one daily point: the newest.
        let wanted = if timeframe.nominal_ms() >= Timeframe::DAY_1.nominal_ms() {
            1
        } else {
            2
        };
        assert!(line.len() >= wanted, "{timeframe}: {} points", line.len());
        assert!(
            line.iter().all(|point| (0.0..=1.0).contains(&point.close)),
            "{timeframe}"
        );
    }
}

/// Tadawul through Yahoo (`2222.SR`): measured 2026-12-15, exchange `SAU`, riyals, Sunday to
/// Thursday from 10:00 to 15:00 in Riyadh, a flat zero-volume row stamped at the close.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_saudi_listings() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 86_400_000;
    let yahoo = &venues().yahoo;
    for (query, wanted) in [
        ("2222", "2222.SR"),
        ("aramco", "2222.SR"),
        ("Al Rajhi", "1120.SR"),
    ] {
        let hits = search(yahoo, query).expect("search");
        assert!(
            hits.iter().any(|hit| hit.full_symbol == wanted),
            "{query}: {hits:?}"
        );
    }
    let listing = crate::service::stock_listing(DataSource::Yahoo, "2222.SR")
        .expect("search")
        .expect("listed");
    assert_eq!(listing.exchange.as_deref(), Some("TADAWUL"), "{listing:?}");
    // The Riyadh clock: the day, its weekday counted from Monday, and the time into it.
    let local = |time: i64| time + 3 * HOUR;
    let weekday = |time: i64| (local(time).div_euclid(DAY) + 3).rem_euclid(7);
    for native in DataSource::Yahoo.natives() {
        let candles = fetch_klines(DataSource::Yahoo, "2222.SR", *native, 200).expect("candles");
        assert!(!candles.is_empty(), "{native}");
        assert!(
            candles
                .iter()
                .all(|bar| !matches!(weekday(bar.open_time), 4 | 5)),
            "{native}: a Friday or Saturday bar"
        );
        if native.is_intraday() {
            assert!(
                candles
                    .iter()
                    .all(|bar| (10 * HOUR..15 * HOUR)
                        .contains(&local(bar.open_time).rem_euclid(DAY))),
                "{native}: a bar outside 10:00 to 15:00"
            );
        }
    }
    let days = fetch_klines(DataSource::Yahoo, "2222.SR", Timeframe::DAY_1, 30).expect("1D");
    assert!(
        days.iter()
            .all(|bar| local(bar.open_time).rem_euclid(DAY) == 0),
        "days open at midnight in Riyadh"
    );
    let hours = fetch_klines(DataSource::Yahoo, "2222.SR", Timeframe::HOUR_1, 100).expect("1h");
    assert!(
        hours
            .iter()
            .all(|bar| local(bar.open_time).rem_euclid(HOUR) == 0)
    );
    let weeks = fetch_klines(DataSource::Yahoo, "2222.SR", Timeframe::WEEK_1, 10).expect("1W");
    assert!(
        weeks.iter().all(|bar| weekday(bar.open_time) == 6),
        "weeks open on Sunday"
    );
    // A week is the sum of its days: TradingView's weekly volume of the week of 2026-12-13 is
    // Sunday's, Monday's and Tuesday's.
    let week = weeks.last().expect("a week");
    let sum: f64 = days
        .iter()
        .filter(|bar| bar.open_time >= week.open_time)
        .map(|bar| bar.volume)
        .sum();
    assert_eq!(week.volume, sum);
    let requests: Vec<_> = ["2222.SR", "1120.SR"]
        .iter()
        .map(|text| QuoteRequest::plain(DataSource::Yahoo, text))
        .collect();
    let quotes = yahoo.fetch_quotes(Market::Spot, &requests).expect("quotes");
    println!("{:?}", quotes.outcome.quotes);
    assert_eq!(quotes.outcome.quotes.len(), 2);
}

#[test]
#[ignore = "needs the network"]
fn live_deriv_serves_candles_search_quotes_and_its_candle_stream() {
    use crate::service::live::LiveFeed;
    use crate::service::notify::Notify;
    use degenview_market::venue::Venue;
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::Listing;
    use degenview_market_core::exchange::Market;
    use std::time::{Duration, Instant};

    let deriv = &venues().deriv;
    let hits = search(deriv, "volatility 75").expect("search");
    assert!(hits.iter().any(|hit| hit.full_symbol == "R_75"), "{hits:?}");
    let market = symbol(DataSource::Deriv, "R_75");
    for native in DataSource::Deriv.natives() {
        let candles = deriv
            .fetch_candles(&CandleRequest::latest(&market, *native, 300))
            .unwrap_or_else(|error| panic!("{native}: {error:?}"));
        // A day's history is about a year.
        assert_eq!(candles.len(), 300, "{native}");
        assert!(
            candles
                .windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time),
            "{native}"
        );
        let newest = candles.last().expect("a candle");
        assert!(newest.close_time >= crate::clock::now_ms(), "{native}");
    }
    // Past one answer's 2,000 candles.
    let deep = deriv
        .fetch_candles(&CandleRequest::latest(&market, Timeframe::MINUTE_1, 5_000))
        .expect("deep");
    assert_eq!(deep.len(), 5_000);
    assert!(
        deep.windows(2)
            .all(|pair| pair[1].open_time - pair[0].open_time == 60_000),
        "a gap or a repeat where the pages meet"
    );
    let error = deriv
        .fetch_candles(&CandleRequest::latest(
            &symbol(DataSource::Deriv, "NOPE"),
            Timeframe::HOUR_1,
            5,
        ))
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnknownSymbol);

    let asked: Vec<_> = ["R_75", "BOOM1000", "stpRNG", "NOPE"]
        .map(|id| QuoteRequest::plain(DataSource::Deriv, id))
        .into();
    let batch = deriv.fetch_quotes(Market::Spot, &asked).expect("quotes");
    assert_eq!(batch.outcome.quotes.len(), 3);
    assert!(batch.outcome.quotes["R_75"].previous_day_price.is_some());

    let stream = deriv.candle_stream().expect("a candle stream");
    let feed = LiveFeed::connect(
        stream,
        Listing::spot(DataSource::Deriv),
        vec![market.clone()],
        Timeframe::MINUTE_1,
        Notify::new(|| {}),
    )
    .expect("a feed");
    let mut pushed = 0;
    let deadline = Instant::now() + Duration::from_secs(30);
    while pushed < 3 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(500));
        pushed += feed.inbox.drain().len();
    }
    assert!(pushed >= 3, "{pushed} candles pushed");
}

/// The Bolsa de Valores de Colombia through Yahoo (`ECOPETROL.CL`): measured 2026-12-17, exchange
/// `BVC`, pesos. It trades weekdays from 09:30 to 16:00 New York time, 08:30 to 15:00 in Bogotá
/// while the US is on summer time; days map to their Bogotá date.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_colombian_listings() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 86_400_000;
    let yahoo = &venues().yahoo;
    for (query, wanted) in [
        ("ECOPETROL.CL", "ECOPETROL.CL"),
        ("ecopetrol", "ECOPETROL.CL"),
    ] {
        let hits = search(yahoo, query).expect("search");
        assert!(
            hits.iter().any(|hit| hit.full_symbol == wanted),
            "{query}: {hits:?}"
        );
    }
    let listing = crate::service::stock_listing(DataSource::Yahoo, "ECOPETROL.CL")
        .expect("search")
        .expect("listed");
    assert_eq!(listing.exchange.as_deref(), Some("BVC"), "{listing:?}");
    let local = |time: i64| time - 5 * HOUR;
    let weekday = |time: i64| (local(time).div_euclid(DAY) + 3).rem_euclid(7);
    for native in DataSource::Yahoo.natives() {
        let candles =
            fetch_klines(DataSource::Yahoo, "ECOPETROL.CL", *native, 200).expect("candles");
        assert!(!candles.is_empty(), "{native}");
        assert!(
            candles
                .iter()
                .all(|bar| !matches!(weekday(bar.open_time), 5 | 6)),
            "{native}: a Saturday or Sunday bar"
        );
        if native.is_intraday() {
            assert!(
                candles.iter().all(|bar| {
                    let new_york = bar.open_time
                        + degenview_market_core::market::session::eastern_offset_ms(bar.open_time);
                    (9 * HOUR + HOUR / 2..=16 * HOUR).contains(&new_york.rem_euclid(DAY))
                }),
                "{native}: a bar outside the session"
            );
        }
    }
    let days = fetch_klines(DataSource::Yahoo, "ECOPETROL.CL", Timeframe::DAY_1, 30).expect("1D");
    assert!(
        days.iter()
            .all(|bar| local(bar.open_time).rem_euclid(DAY) == 0),
        "days open at midnight in Bogotá"
    );
    let weeks = fetch_klines(DataSource::Yahoo, "ECOPETROL.CL", Timeframe::WEEK_1, 10).expect("1W");
    assert!(
        weeks.iter().all(|bar| weekday(bar.open_time) == 0),
        "weeks open on Monday"
    );
    let requests = [QuoteRequest::plain(DataSource::Yahoo, "ECOPETROL.CL")];
    let quotes = yahoo.fetch_quotes(Market::Spot, &requests).expect("quotes");
    let quote = quotes
        .outcome
        .quotes
        .get("ECOPETROL.CL")
        .expect("ECOPETROL.CL quote");
    assert!(quote.price > 0.0);
    assert!(quotes.outcome.rejected.is_empty());
}

/// Shares on the European exchanges through Yahoo: measured 2026-12-27, euros and Swiss francs,
/// weekdays from 09:00 to 17:30 Central European time, Brussels' closing auction at 17:35.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_european_shares() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    use degenview_market_core::market::schedule::Clock;
    const MINUTE: i64 = 60_000;
    const DAY: i64 = 86_400_000;
    let yahoo = &venues().yahoo;
    for (query, wanted) in [
        ("asml", "ASML.AS"),
        ("SAP.DE", "SAP.DE"),
        ("lvmh", "MC.PA"),
        ("nestle", "NESN.SW"),
    ] {
        let hits = search(yahoo, query).expect("search");
        assert!(
            hits.iter().any(|hit| hit.full_symbol == wanted && !hit.etf),
            "{query}: {hits:?}"
        );
    }
    let into_day = |time: i64| Clock::CentralEurope.local_ms(time).rem_euclid(DAY);
    let weekday =
        |time: i64| (Clock::CentralEurope.local_ms(time).div_euclid(DAY) + 3).rem_euclid(7);
    let shares = [
        ("ASML.AS", "EURONEXT"),
        ("MC.PA", "EURONEXT"),
        ("ABI.BR", "EURONEXT"),
        ("SAP.DE", "XETR"),
        ("ENI.MI", "MIL"),
        ("SAN.MC", "BME"),
        ("VOE.VI", "VIE"),
        ("NESN.SW", "SIX"),
    ];
    for (text, exchange) in shares {
        let listing = crate::service::stock_listing(DataSource::Yahoo, text)
            .expect("search")
            .expect("listed");
        assert_eq!(listing.exchange.as_deref(), Some(exchange), "{listing:?}");
        // The closing auction is in Yahoo's intraday rows in Brussels, and a last trade in
        // Vienna's now and then.
        let close = if matches!(text, "ABI.BR" | "VOE.VI") {
            17 * 60 + 40
        } else {
            17 * 60 + 30
        };
        for length in [
            Timeframe::MINUTE_1,
            Timeframe::MINUTE_5,
            Timeframe::MINUTE_15,
            Timeframe::MINUTE_30,
            Timeframe::HOUR_1,
        ] {
            let bars = fetch_klines(DataSource::Yahoo, text, length, 300).expect("candles");
            assert!(!bars.is_empty(), "{text} {length}");
            for bar in &bars {
                assert!(
                    weekday(bar.open_time) < 5
                        && (9 * 60 * MINUTE..close * MINUTE).contains(&into_day(bar.open_time))
                        && bar.open_time % length.nominal_ms() == 0,
                    "{text} {length}: {bar:?}"
                );
            }
        }
        let days = fetch_klines(DataSource::Yahoo, text, Timeframe::DAY_1, 30).expect("1D");
        assert!(days.iter().all(|bar| bar.open_time % DAY == 0), "{text}");
        // The day's first hour has its volume, which Yahoo's own hour lacks, and opens where the
        // day does.
        let hours = fetch_klines(DataSource::Yahoo, text, Timeframe::HOUR_1, 60).expect("1h");
        let firsts = hours
            .iter()
            .filter(|bar| into_day(bar.open_time) == 9 * 60 * MINUTE);
        for first in firsts {
            assert!(first.volume > 0.0, "{text}: {first:?}");
            let day = days
                .iter()
                .find(|day| day.open_time == first.open_time.div_euclid(DAY) * DAY)
                .expect("its day");
            // One Xetra day in a month opened half a percent apart.
            assert!(
                (first.open / day.open - 1.0).abs() < 0.01,
                "{text}: {first:?} {day:?}"
            );
        }
    }
    let requests = shares.map(|(text, _)| QuoteRequest::plain(DataSource::Yahoo, text));
    let quotes = yahoo.fetch_quotes(Market::Spot, &requests).expect("quotes");
    println!("{:?}", quotes.outcome.quotes);
    assert_eq!(quotes.outcome.quotes.len(), shares.len());
    // London prices in pence and is not charted.
    assert!(fetch_klines(DataSource::Yahoo, "VOD.L", Timeframe::DAY_1, 5).is_err());
}

/// A European quote is no later than its exchange's declared delay and the minute a price alert
/// allows; it can be earlier, as the longer of Yahoo's two figures is declared. The ages are
/// printed.
#[test]
#[ignore = "needs the network and an open European session"]
fn live_yahoo_european_quotes_are_no_later_than_declared() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    use degenview_market_core::market::schedule::CENTRAL_EUROPE;
    let symbols = [
        "ASML.AS", "MC.PA", "ABI.BR", "SAP.DE", "ENI.MI", "SAN.MC", "EBS.VI", "NESN.SW",
    ];
    let now = crate::clock::now_ms();
    // A shut market's quote is as old as its close.
    if !CENTRAL_EUROPE.is_open(now) || !CENTRAL_EUROPE.is_open(now - 40 * 60_000) {
        println!("skipped: the European exchanges are shut, or have only just opened");
        return;
    }
    let requests = symbols.map(|symbol| QuoteRequest::plain(DataSource::Yahoo, symbol));
    let fetched = venues()
        .yahoo
        .fetch_quotes(Market::Spot, &requests)
        .expect("quotes");
    for symbol in symbols {
        let at = fetched.outcome.quotes[symbol].timestamp_ms.expect("a time");
        let age = (now - at) / 1000;
        let delay = DataSource::Yahoo
            .data_delay(symbol)
            .map_or(0, |delay| delay.as_secs() as i64);
        println!("{symbol:8} age {age:4} s, declared {delay} s");
        assert!(age <= delay + 60, "{symbol}: {age} s old");
    }
}

/// The National Stock Exchange of India: rupees, weekdays 09:15 to 15:30 on India's clock (UTC+5:30),
/// intraday candles cut from the open.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_indian_shares_and_indices() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    const MINUTE: i64 = 60_000;
    const DAY: i64 = 86_400_000;
    const OFFSET: i64 = 330 * MINUTE;
    let yahoo = &venues().yahoo;
    for (query, wanted) in [
        ("reliance", "RELIANCE.NS"),
        ("M&M.NS", "M&M.NS"),
        ("banknifty", "^NSEBANK"),
    ] {
        let hits = search(yahoo, query).expect("search");
        assert!(
            hits.iter().any(|hit| hit.full_symbol == wanted),
            "{query}: {hits:?}"
        );
    }
    let local = |time: i64| time + OFFSET;
    for symbol in ["RELIANCE.NS", "M&M.NS", "^NSEI"] {
        for timeframe in [
            Timeframe::MINUTE_1,
            Timeframe::MINUTE_30,
            Timeframe::HOUR_1,
            Timeframe::HOUR_4,
            Timeframe::DAY_1,
            Timeframe::WEEK_1,
        ] {
            let bars = fetch_klines(DataSource::Yahoo, symbol, timeframe, 100).expect("candles");
            assert!(!bars.is_empty(), "{symbol} {timeframe}");
            assert!(
                bars.windows(2)
                    .all(|pair| pair[0].open_time < pair[1].open_time),
                "{symbol} {timeframe}: opened twice"
            );
            if timeframe.is_intraday() {
                let length = timeframe.nominal_ms();
                assert!(
                    bars.iter().all(|bar| {
                        let into = local(bar.open_time).rem_euclid(DAY) - 555 * MINUTE;
                        (0..375 * MINUTE).contains(&into) && into % length == 0
                    }),
                    "{symbol} {timeframe}: a candle off the grid from 09:15"
                );
            }
        }
    }
    // The opening hour has its volume, which Yahoo's own hourly candle of a share lacks.
    let hours = fetch_klines(DataSource::Yahoo, "RELIANCE.NS", Timeframe::HOUR_1, 30).expect("1h");
    assert!(
        hours
            .iter()
            .filter(|bar| local(bar.open_time).rem_euclid(DAY) == 555 * MINUTE)
            .all(|bar| bar.volume > 0.0),
        "an opening hour with no volume"
    );
    let requests = [
        QuoteRequest::plain(DataSource::Yahoo, "M&M.NS"),
        QuoteRequest::plain(DataSource::Yahoo, "^NSEI"),
    ];
    let quotes = yahoo.fetch_quotes(Market::Spot, &requests).expect("quotes");
    assert_eq!(
        quotes.outcome.quotes.len(),
        2,
        "{:?}",
        quotes.outcome.rejected
    );
}

/// Taiwan's shares and the indices of Tokyo, Hong Kong and Taipei through Yahoo: measured
/// 2026-12-27, each on its exchange's clock, with no candle over lunch or after the close.
#[test]
#[ignore = "needs the network"]
fn live_yahoo_serves_taiwanese_shares_and_asian_indices() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 24 * HOUR;
    let yahoo = &venues().yahoo;
    for (text, exchange) in [
        ("2330.TW", "TWSE"),
        ("0050.TW", "TWSE"),
        ("6488.TWO", "TPEX"),
    ] {
        let hits = search(yahoo, text).expect("search");
        assert!(
            hits.iter().any(|hit| hit.full_symbol == text),
            "{text}: {hits:?}"
        );
        let listing = crate::service::stock_listing(DataSource::Yahoo, text)
            .expect("search")
            .expect("listed");
        assert_eq!(listing.exchange.as_deref(), Some(exchange), "{listing:?}");
    }
    let markets = [
        ("2330.TW", 8),
        ("0050.TW", 8),
        ("6488.TWO", 8),
        ("^TWII", 8),
        ("^HSI", 8),
        ("^N225", 9),
    ];
    for (text, offset) in markets {
        let schedule = DataSource::Yahoo.schedule(text).expect("hours");
        for length in [
            Timeframe::MINUTE_1,
            Timeframe::MINUTE_5,
            Timeframe::MINUTE_15,
            Timeframe::MINUTE_30,
            Timeframe::HOUR_1,
        ] {
            let bars = fetch_klines(DataSource::Yahoo, text, length, 300).expect("candles");
            // Half hours, which hours fold from, reach back 59 days: some 200 of Taiwan's hours.
            assert!(bars.len() > 150, "{text} {length}: {}", bars.len());
            for bar in &bars {
                assert_eq!(bar.open_time % length.nominal_ms(), 0, "{text} {length}");
                // An hour that holds an open at half past begins before it.
                assert!(
                    schedule.is_open(bar.open_time) || schedule.is_open(bar.close_time),
                    "{text} {length}: {bar:?}"
                );
            }
        }
        let days = fetch_klines(DataSource::Yahoo, text, Timeframe::DAY_1, 30).expect("1D");
        assert!(
            days.iter()
                .all(|bar| (bar.open_time + offset * HOUR) % DAY == 0),
            "{text}: days open at midnight there"
        );
        // The half hours are of the same trading as the days: most open where the day does.
        let halves = fetch_klines(DataSource::Yahoo, text, Timeframe::MINUTE_30, 200).expect("30m");
        let same = days.iter().filter(|day| {
            halves
                .iter()
                .find(|half| (day.open_time..=day.close_time).contains(&half.open_time))
                .is_some_and(|first| (first.open / day.open - 1.0).abs() < 0.001)
        });
        assert!(same.count() >= 10, "{text}");
    }
    let requests = markets.map(|(text, _)| QuoteRequest::plain(DataSource::Yahoo, text));
    let quotes = yahoo.fetch_quotes(Market::Spot, &requests).expect("quotes");
    println!("{:?}", quotes.outcome.quotes);
    assert_eq!(quotes.outcome.quotes.len(), markets.len());
    // Their intraday rows are not whole.
    for text in ["7203.T", "0700.HK", "005930.KS", "^KS11"] {
        assert!(
            fetch_klines(DataSource::Yahoo, text, Timeframe::DAY_1, 5).is_err(),
            "{text}"
        );
    }
}

/// As `live_yahoo_european_quotes_are_no_later_than_declared`, for each market that trades now.
#[test]
#[ignore = "needs the network and an open session in Taipei, Tokyo or Hong Kong"]
fn live_yahoo_asian_quotes_are_no_later_than_declared() {
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    let now = crate::clock::now_ms();
    // A shut market's quote is as old as its close.
    let symbols: Vec<&str> = ["2330.TW", "0050.TW", "6488.TWO", "^TWII", "^N225", "^HSI"]
        .into_iter()
        .filter(|symbol| {
            let schedule = DataSource::Yahoo.schedule(symbol).expect("hours");
            schedule.is_open(now) && schedule.is_open(now - 40 * 60_000)
        })
        .collect();
    if symbols.is_empty() {
        println!("skipped: the exchanges are shut, or have only just opened");
        return;
    }
    let requests: Vec<_> = symbols
        .iter()
        .map(|symbol| QuoteRequest::plain(DataSource::Yahoo, symbol))
        .collect();
    let fetched = venues()
        .yahoo
        .fetch_quotes(Market::Spot, &requests)
        .expect("quotes");
    for symbol in symbols {
        let at = fetched.outcome.quotes[symbol].timestamp_ms.expect("a time");
        let age = (now - at) / 1000;
        let delay = DataSource::Yahoo
            .data_delay(symbol)
            .map_or(0, |delay| delay.as_secs() as i64);
        println!("{symbol:8} age {age:4} s, declared {delay} s");
        assert!(age <= delay + 60, "{symbol}: {age} s old");
    }
}

/// Twelve Data's own public `demo` key serves AAPL, EUR/USD and BTC/USD only; any other key serves
/// the rest. The app never uses `demo` by itself: it is set here for the run, in the environment.
#[test]
#[ignore = "needs the network and a Twelve Data key in DEGENVIEW_TWELVEDATA_API_KEY"]
fn live_twelve_data_serves_a_share_a_pair_and_a_coin() {
    use crate::service::keychain::api_keys::TWELVEDATA_API_KEY_ENV;
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market_core::exchange::Market;
    if std::env::var(TWELVEDATA_API_KEY_ENV).is_err() {
        return;
    }
    let twelvedata = &venues().twelvedata;
    twelvedata.test_connection().expect("the key works");
    for (text, class) in [("AAPL", "share"), ("EUR/USD", "pair"), ("BTC/USD", "coin")] {
        let market = symbol(DataSource::TwelveData, text);
        for timeframe in [Timeframe::MINUTE_5, Timeframe::HOUR_1, Timeframe::DAY_1] {
            let candles = twelvedata
                .fetch_candles(&CandleRequest::latest(&market, timeframe, 200))
                .expect(text);
            assert!(!candles.is_empty(), "{text} {timeframe}");
            assert!(
                candles
                    .windows(2)
                    .all(|pair| pair[0].open_time < pair[1].open_time),
                "{text} {timeframe}: oldest first"
            );
            assert!(candles.iter().all(|c| c.high >= c.low), "{text}");
            // Only shares state a volume.
            let volume: f64 = candles.iter().map(|c| c.volume).sum();
            assert_eq!(volume > 0.0, class == "share", "{text} {timeframe}");
        }
        // An older page ends before the first candle of the newest one.
        let newest = twelvedata
            .fetch_candles(&CandleRequest::latest(&market, Timeframe::DAY_1, 50))
            .expect("newest");
        let older = twelvedata
            .fetch_candles(&CandleRequest::between(
                &market,
                Timeframe::DAY_1,
                0,
                newest[0].open_time,
                50,
            ))
            .expect("older");
        assert!(
            older.last().unwrap().open_time < newest[0].open_time,
            "{text}"
        );
    }
    let requests = ["AAPL", "EUR/USD", "BTC/USD"]
        .map(|text| QuoteRequest::plain(DataSource::TwelveData, text));
    let quotes = twelvedata
        .fetch_quotes(Market::Spot, &requests)
        .expect("quotes");
    for text in ["AAPL", "EUR/USD", "BTC/USD"] {
        let quote = quotes.outcome.quotes.get(text).expect(text);
        assert!(quote.price > 0.0, "{text}");
    }
    assert!(quotes.outcome.rejected.is_empty());
    // A name the catalog lists is found, with its company.
    let hits = search(twelvedata, "apple").expect("search");
    assert!(hits.iter().any(|hit| hit.full_symbol == "AAPL"));
}

/// What a chart holds after loading the newest window and paging back, as `Chart::request_older`
/// does, until the oldest candle opens before `until_ms` or a page comes empty; with the rounds.
/// `fresh` asks the venue itself for each page, leaving the kept pages out.
fn page_back(
    market: &VenueSymbol,
    timeframe: Timeframe,
    until_ms: i64,
    fresh: bool,
) -> (Vec<Kline>, usize) {
    use degenview_market_core::market::history;
    let mut held = crate::service::fetch_klines_live(market, timeframe, 500)
        .expect("newest window")
        .candles;
    let mut rounds = 0;
    while let Some(end) = history::page_end(&held)
        && end >= until_ms
        && rounds < 200
    {
        let room = history::FULL_CANDLES.saturating_sub(held.len());
        let page = if fresh {
            fetch_candles(&CandleRequest::between(
                market,
                timeframe,
                0,
                end,
                history::PAGE,
            ))
        } else {
            crate::service::chart_series::page(market, timeframe, end, room)
        }
        .expect("older page");
        rounds += 1;
        if history::prepend(&mut held, page) == 0 {
            break;
        }
    }
    (held, rounds)
}

#[test]
#[ignore = "needs the network and an Oanda login in DEGENVIEW_OANDA_ACCOUNT_ID and DEGENVIEW_OANDA_ACCESS_TOKEN"]
fn live_oanda_older_pages_kept_across_a_timeframe_round_trip_equal_a_fresh_fetch() {
    use crate::service::keychain::api_keys::{OANDA_ACCESS_TOKEN_ENV, OANDA_ACCOUNT_ID_ENV};
    use std::time::Instant;
    if std::env::var(OANDA_ACCOUNT_ID_ENV).is_err()
        || std::env::var(OANDA_ACCESS_TOKEN_ENV).is_err()
    {
        eprintln!("skipped: no Oanda login in the environment");
        return;
    }
    // 2017-02-01 00:00 UTC.
    const UNTIL_MS: i64 = 1_485_907_200_000;
    let market = symbol(DataSource::Oanda, "EUR_USD");
    for timeframe in [Timeframe::HOUR_4, Timeframe::DAY_1] {
        crate::service::chart_series::clear_stored();
        let start = Instant::now();
        let (_, rounds_cold) = page_back(&market, timeframe, UNTIL_MS, false);
        let cold = start.elapsed();
        // The user leaves the timeframe and comes back: the chart holds nothing, the store may.
        let start = Instant::now();
        let (again, rounds_warm) = page_back(&market, timeframe, UNTIL_MS, false);
        let warm = start.elapsed();
        let (fresh, rounds_fresh) = page_back(&market, timeframe, UNTIL_MS, true);
        println!(
            "{timeframe}: cold {cold:?} in {rounds_cold} rounds, again {warm:?} in {rounds_warm} \
             rounds, fresh {rounds_fresh} rounds; {} vs {} candles",
            again.len(),
            fresh.len()
        );
        assert!(again.first().is_some_and(|c| c.open_time < UNTIL_MS));
        // Settled candles only: the forming one moves between fetches.
        let settled = |candles: &[Kline], from: i64| -> Vec<Kline> {
            let closed = crate::clock::now_ms() - timeframe.nominal_ms();
            candles
                .iter()
                .filter(|c| c.open_time >= from && c.open_time <= closed)
                .cloned()
                .collect()
        };
        let from = again[0].open_time.max(fresh[0].open_time);
        let (kept, venue) = (settled(&again, from), settled(&fresh, from));
        let first_difference = kept.iter().zip(&venue).find(|(a, b)| {
            a.open_time != b.open_time
                || (a.open, a.high, a.low, a.close) != (b.open, b.high, b.low, b.close)
        });
        assert!(
            kept.len() == venue.len() && first_difference.is_none(),
            "{timeframe}: {} kept vs {} fresh; first difference {first_difference:?}",
            kept.len(),
            venue.len()
        );
        assert!(
            warm <= cold,
            "{timeframe}: again {warm:?} slower than cold {cold:?}"
        );
    }
}

/// dxFeed's public demo, turned on for this test: history of every length, search, quotes and the
/// live socket's first candle.
#[test]
#[ignore = "needs the network: dxFeed's public demo"]
fn live_dxfeed_demo_serves_candles_search_quotes_and_a_live_candle() {
    use degenview_market::venue::Venue;
    use degenview_market::venue::quotes::{QuoteRequest, QuoteSource};
    use degenview_market::venue::streams::CandleStream;
    use degenview_market_core::exchange::Market;

    crate::service::dxfeed::link().configure(crate::model::dxfeed::Settings {
        enabled: true,
        ..Default::default()
    });
    let venue = &venues().dxfeed;
    for timeframe in DataSource::DxFeed.natives() {
        let market = symbol(DataSource::DxFeed, "AAPL");
        let rows = fetch_candles(&CandleRequest::latest(&market, *timeframe, 300))
            .unwrap_or_else(|error| panic!("{timeframe}: {error:?}"));
        println!(
            "AAPL {timeframe}: {} bars, {} .. {}",
            rows.len(),
            rows[0].open_time,
            rows[rows.len() - 1].open_time
        );
        assert!(
            rows.windows(2)
                .all(|pair| pair[0].open_time < pair[1].open_time)
        );
    }
    // An index is asked without a session, which not every one of them has.
    for name in ["SPX", "VIX"] {
        let market = symbol(DataSource::DxFeed, name);
        for timeframe in [Timeframe::MINUTE_5, Timeframe::HOUR_1] {
            let rows = fetch_candles(&CandleRequest::latest(&market, timeframe, 300))
                .unwrap_or_else(|error| panic!("{name} {timeframe}: {error:?}"));
            println!("{name} {timeframe}: {} bars", rows.len());
        }
    }
    for name in ["SPX", "SPY", "BTC/USD:CXDXF"] {
        let market = symbol(DataSource::DxFeed, name);
        let rows = fetch_candles(&CandleRequest::latest(&market, Timeframe::DAY_1, 50)).unwrap();
        println!(
            "{name}: {} days, close {}",
            rows.len(),
            rows[rows.len() - 1].close
        );
    }
    for query in ["apple", "aapl", "spx", "msft", "btc"] {
        let hits = search(venue, query).unwrap();
        println!(
            "{query}: {:?}",
            hits.iter()
                .map(|hit| &hit.symbol)
                .take(5)
                .collect::<Vec<_>>()
        );
    }
    let requests = ["AAPL", "SPY", "SPX"].map(|s| QuoteRequest::plain(DataSource::DxFeed, s));
    let quotes = venue
        .fetch_quotes(Market::Spot, &requests)
        .unwrap()
        .outcome
        .quotes;
    println!("{quotes:?}");
    // The watchlist's trade stream: each market's last trade arrives on subscribing.
    let stream = venue.quote_stream().expect("a ticker socket");
    let (sender, receiver) = std::sync::mpsc::channel();
    let products = ["AAPL", "SPY", "SPX"]
        .map(|name| symbol(DataSource::DxFeed, name))
        .to_vec();
    let _socket = crate::service::watchlist_quotes::quote_stream::QuoteSocket::connect(
        stream, products, sender,
    );
    let mut streamed = std::collections::BTreeMap::new();
    while streamed.len() < 3 {
        let tick = receiver
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("a trade");
        streamed.insert(tick.product_id, tick.quote.price);
    }
    println!("streamed: {streamed:?}");
    assert_eq!(quotes.len(), 3);
    let stream: &dyn CandleStream = venue;
    let sockets = stream
        .open(
            venue.info().id.into(),
            &[symbol(DataSource::DxFeed, "AAPL")],
            Timeframe::DAY_1,
        )
        .unwrap();
    let mut updates = Vec::new();
    let _ = crate::service::dxfeed::link().converse(
        &sockets.sessions[0],
        std::time::Duration::from_secs(8),
        &mut |text| {
            updates.extend((sockets.parse)(
                degenview_market::venue::socket::Frame::Text(text),
            ));
            !updates.is_empty()
        },
    );
    println!("live: {updates:?}");
    assert!(!updates.is_empty());
}

#[test]
#[ignore = "network"]
fn live_open_interest_has_candles_a_price_and_a_search_hit() {
    use degenview_market::venue::candles::CandleRequest;
    use degenview_market::venue::quotes::QuoteRequest;
    let now = crate::clock::now_ms();
    for source in [DataSource::Binance, DataSource::Bybit] {
        let venue = venues().venue(source);
        let symbol = VenueSymbol::new(source, "BTCUSDT.P_OI");
        for length in ["5m", "15m", "1h", "4h", "1D", "1W"] {
            let timeframe = Timeframe::parse(length).unwrap();
            let candles = venue
                .candles()
                .fetch(&CandleRequest::latest(&symbol, timeframe, 500))
                .unwrap_or_else(|error| panic!("{source:?} {length}: {error:?}"));
            let last = candles.last().expect("a candle");
            println!(
                "{source:?} {length}: {} candles, last {} o={} h={} l={} c={} ({} s old)",
                candles.len(),
                last.open_time,
                last.open,
                last.high,
                last.low,
                last.close,
                (now - last.open_time) / 1000
            );
            assert!(candles.iter().all(|c| c.low > 0.0 && c.high >= c.low));
            // The page before the oldest held, as scrolling back asks it.
            let older = venue
                .candles()
                .fetch(&CandleRequest::between(
                    &symbol,
                    timeframe,
                    0,
                    candles[0].open_time,
                    500,
                ))
                .unwrap_or_else(|error| panic!("{source:?} {length} older: {error:?}"));
            println!("  older: {}", older.len());
        }
        let fetched = venue
            .quotes()
            .expect("quotes")
            .fetch_quotes(
                degenview_market_core::exchange::Market::Perpetual,
                &[
                    QuoteRequest {
                        symbol: symbol.clone(),
                        chain: None,
                    },
                    QuoteRequest {
                        symbol: VenueSymbol::new(source, "BTCUSDT.P"),
                        chain: None,
                    },
                ],
            )
            .expect("quotes");
        println!("  quotes: {:?}", fetched.outcome.quotes);
        assert_eq!(fetched.outcome.quotes.len(), 2);
        let age = now
            - fetched.outcome.quotes["BTCUSDT.P_OI"]
                .timestamp_ms
                .expect("a time");
        println!("  open interest is {} s old", age / 1000);
        assert!(age < 11 * 60_000);
        let unknown = VenueSymbol::new(source, "NOPENOPEUSDT.P_OI");
        let refused = venue
            .quotes()
            .expect("quotes")
            .fetch_quotes(
                degenview_market_core::exchange::Market::Perpetual,
                &[QuoteRequest {
                    symbol: unknown,
                    chain: None,
                }],
            )
            .expect("a round");
        assert!(
            refused.outcome.rejected.contains("NOPENOPEUSDT.P_OI"),
            "{refused:?}"
        );
        let found = venue.search().search_tickers("btc_oi").expect("search");
        let names: Vec<_> = found.hits.iter().map(|hit| hit.symbol.as_str()).collect();
        println!("  search: {names:?}");
        assert!(names.contains(&"BTCUSDT.P_OI"));
        // As the picker ranks them, for each way of typing it.
        for query in ["btc_oi", "btcusdt.p_oi", "BTCUSDT.P_OI"] {
            let ranked = search(venue.search(), query).expect(query);
            assert_eq!(ranked[0].symbol, "BTCUSDT.P_OI", "{source:?} {query}");
        }
    }
}

#[test]
#[ignore = "needs the network"]
fn live_every_exchange_publishes_the_price_step_of_its_bitcoin() {
    for (source, text) in [
        (DataSource::Binance, "BTCUSDT"),
        (DataSource::Binance, "BTCUSDT.P"),
        (DataSource::Coinbase, "BTC-USD"),
        (DataSource::Okx, "BTC-USDT"),
        (DataSource::Kraken, "BTC/USD"),
        (DataSource::Bybit, "BTCUSDT"),
        (DataSource::Bybit, "BTCUSDT.P"),
        (DataSource::Bitget, "BTCUSDT"),
        (DataSource::Bitget, "BTCUSDT.P"),
        (DataSource::KuCoin, "BTC-USDT"),
        (DataSource::BingX, "BTCUSDT"),
        (DataSource::BingX, "BTCUSDT.P"),
        (DataSource::Gate, "BTC_USDT"),
        (DataSource::Mexc, "BTCUSDT"),
        (DataSource::Bitvavo, "BTC-EUR"),
        (DataSource::Bitstamp, "BTCUSD"),
        (DataSource::Robinhood, "BTC-USD"),
    ] {
        let steps = venues().venue(source).price_steps().expect("price steps");
        let step = steps.price_step(symbol(source, text).as_str());
        eprintln!("{source:?} {text}: {step:?}");
        assert!(matches!(step, Ok(Some(_))), "{source:?} {text}: {step:?}");
    }
}
