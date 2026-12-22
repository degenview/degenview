use super::*;

const NOW: i64 = 10_000_000_000;

fn binance_spot() -> ExchangeMarket {
    ExchangeMarket::TAKER_FLOW[0]
}

fn bybit_perp() -> ExchangeMarket {
    ExchangeMarket::TAKER_FLOW[3]
}

fn trade(venue: ExchangeMarket, taker: Taker, notional: f64, age_ms: i64) -> Trade {
    Trade {
        venue,
        notional,
        taker,
        time_ms: NOW - age_ms,
    }
}

fn flow(trades: &[Trade]) -> Flow {
    let mut flow = Flow::default();
    let mut trades = trades.to_vec();
    trades.sort_by_key(|trade| trade.time_ms);
    for trade in trades {
        flow.push(trade, NOW);
    }
    flow
}

#[test]
fn net_is_what_takers_bought_minus_what_they_sold() {
    let volumes = Volumes {
        buy: 700.0,
        sell: 200.0,
    };
    assert_eq!(volumes.net(), 500.0);
    assert_eq!(volumes.total(), 900.0);
}

#[test]
fn each_venue_adds_up_its_own_spans() {
    let flow = flow(&[
        trade(binance_spot(), Taker::Buy, 1_000.0, 10_000),
        trade(binance_spot(), Taker::Sell, 400.0, 120_000),
        trade(binance_spot(), Taker::Buy, 50.0, 1_800_000),
        trade(bybit_perp(), Taker::Sell, 900.0, 5_000),
    ]);
    let snapshot = flow.snapshot(NOW);
    let (_, spot) = snapshot.venues[0];
    assert_eq!(
        spot.minute,
        Volumes {
            buy: 1_000.0,
            sell: 0.0
        }
    );
    assert_eq!(
        spot.five_minutes,
        Volumes {
            buy: 1_000.0,
            sell: 400.0
        }
    );
    assert_eq!(
        spot.hour,
        Volumes {
            buy: 1_050.0,
            sell: 400.0
        }
    );
    let (_, perp) = snapshot.venues[3];
    assert_eq!(
        perp.hour,
        Volumes {
            buy: 0.0,
            sell: 900.0
        }
    );
    assert_eq!(
        snapshot.all.hour,
        Volumes {
            buy: 1_050.0,
            sell: 1_300.0
        }
    );
    assert_eq!(snapshot.all.minute.net(), 100.0);
    assert!(snapshot.has_trades);
}

#[test]
fn the_half_hour_is_a_bar_of_net_flow_a_minute_with_the_newest_last() {
    let flow = flow(&[
        trade(binance_spot(), Taker::Buy, 300.0, 10_000),
        trade(bybit_perp(), Taker::Sell, 100.0, 20_000),
        trade(binance_spot(), Taker::Sell, 700.0, 90_000),
        trade(binance_spot(), Taker::Buy, 5.0, 29 * 60_000 + 30_000),
        trade(binance_spot(), Taker::Buy, 9.0, 31 * 60_000),
    ]);
    let minutes = flow.snapshot(NOW).minutes;
    assert_eq!(
        minutes[MINUTES - 1],
        Volumes {
            buy: 300.0,
            sell: 100.0
        }
    );
    assert_eq!(
        minutes[MINUTES - 2],
        Volumes {
            buy: 0.0,
            sell: 700.0
        }
    );
    assert_eq!(minutes[0].buy, 5.0, "the oldest minute still shown");
    let shown: f64 = minutes.iter().map(|minute| minute.total()).sum();
    assert_eq!(
        shown,
        300.0 + 100.0 + 700.0 + 5.0,
        "a trade past the half hour is only in the hour"
    );
}

#[test]
fn spans_roll_off_with_time_and_old_seconds_are_dropped_on_the_next_trade() {
    let mut flow = flow(&[trade(binance_spot(), Taker::Buy, 100.0, 30_000)]);
    assert_eq!(flow.snapshot(NOW).all.minute.buy, 100.0);
    assert_eq!(flow.snapshot(NOW + 40_000).all.minute.buy, 0.0);
    assert!(!flow.snapshot(NOW + HOUR_MS).has_trades);
    flow.push(trade(binance_spot(), Taker::Sell, 1.0, 0), NOW + HOUR_MS);
    assert_eq!(flow.venues[0].len(), 1);
}

#[test]
fn a_trade_out_of_order_lands_in_its_own_second() {
    let mut flow = Flow::default();
    flow.push(trade(binance_spot(), Taker::Buy, 10.0, 1_000), NOW);
    flow.push(trade(binance_spot(), Taker::Sell, 20.0, 5_000), NOW);
    flow.push(trade(binance_spot(), Taker::Buy, 30.0, 5_100), NOW);
    let seconds: Vec<i64> = flow.venues[0].iter().map(|bucket| bucket.second).collect();
    assert!(seconds.windows(2).all(|pair| pair[0] < pair[1]));
    assert_eq!(
        flow.snapshot(NOW).all.minute,
        Volumes {
            buy: 40.0,
            sell: 20.0
        }
    );
}

#[test]
fn memory_stays_one_total_per_second_however_many_trades() {
    let mut flow = Flow::default();
    for index in 0..5_000 {
        flow.push(
            trade(binance_spot(), Taker::Buy, 1.0, 1_000 + index % 900),
            NOW,
        );
    }
    assert!(flow.venues[0].len() <= 2);
    assert_eq!(flow.snapshot(NOW).all.hour.buy, 5_000.0);
}

#[test]
fn a_trade_already_older_than_an_hour_is_not_added() {
    let mut flow = Flow::default();
    flow.push(trade(binance_spot(), Taker::Buy, 1.0, HOUR_MS + 1_000), NOW);
    assert_eq!(flow.snapshot(NOW), Snapshot::default());
    let before = flow.revision();
    flow.push(trade(binance_spot(), Taker::Buy, 1.0, 0), NOW);
    assert_eq!(flow.revision(), before + 1);
    assert!(flow.snapshot(NOW).has_trades);
}

#[test]
fn a_crypto_markets_asset_is_its_base_and_nothing_else_has_one() {
    use crate::DataSource;
    assert_eq!(
        asset_of(DataSource::Binance, "BTCUSDT").as_deref(),
        Some("BTC")
    );
    assert_eq!(
        asset_of(DataSource::Coinbase, "eth-usd").as_deref(),
        Some("ETH")
    );
    assert_eq!(
        asset_of(DataSource::Kraken, "XBT/USD").as_deref(),
        Some("BTC")
    );
    assert_eq!(
        asset_of(DataSource::Kraken, "XDG/USD").as_deref(),
        Some("DOGE")
    );
    assert_eq!(
        asset_of(DataSource::Okx, "SOL-USDT").as_deref(),
        Some("SOL")
    );
    assert_eq!(asset_of(DataSource::Alpaca, "AAPL"), None);
    assert_eq!(asset_of(DataSource::Polymarket, "will-it-rain"), None);
    assert_eq!(
        asset_of(DataSource::Binance, "BTC USDT; DROP"),
        Some("BTC".to_owned())
    );
    assert_eq!(asset_of(DataSource::Binance, ""), None);
}

#[test]
fn an_asset_kraken_lists_under_a_name_of_its_own_has_the_flow_of_its_coin() {
    use crate::DataSource;
    // Kraken's `NANO` is Nano, `XNOUSDT` on Binance; its `LUNA` is Luna Classic, whose `LUNAUSDT`
    // elsewhere is the new Terra.
    assert_eq!(
        asset_of(DataSource::Kraken, "NANO/USD").as_deref(),
        Some("XNO")
    );
    assert_eq!(
        asset_of(DataSource::Kraken, "LUNA/EUR").as_deref(),
        Some("LUNC")
    );
    for (source, symbol, coin) in [
        (DataSource::Binance, "LUNAUSDT", "LUNA"),
        (DataSource::Binance, "LUNA2USDT.P", "LUNA"),
        (DataSource::Binance, "1000LUNCUSDT.P", "LUNC"),
        (DataSource::Bybit, "SHIB1000USDT.P", "SHIB"),
        (DataSource::Bitvavo, "LUNA-EUR", "LUNC"),
        (DataSource::Bitvavo, "LUNA2-EUR", "LUNA"),
        (DataSource::Kraken, "LUNA2/USD", "LUNA"),
        (DataSource::Gate, "NANO_USDT", "XNO"),
    ] {
        assert_eq!(asset_of(source, symbol).as_deref(), Some(coin), "{symbol}");
    }
}

/// The venues `asset` is followed on, by the name asked for, where `traditional` names the
/// (exchange, listed name) pairs the exchanges list as something other than a coin.
fn followed(
    asset: &super::FlowAsset,
    traditional: &[(crate::exchange::Exchange, &str)],
) -> Vec<String> {
    use crate::exchange::{ExchangeMarket, Market};
    ExchangeMarket::TAKER_FLOW
        .iter()
        .filter_map(|&venue| {
            let listed = asset.listed_on(venue);
            let other = venue.market == Market::Perpetual
                && traditional.contains(&(venue.exchange, listed));
            asset
                .is_on(venue, other)
                .then(|| format!("{:?} {:?} {listed}", venue.exchange, venue.market))
        })
        .collect()
}

#[test]
fn a_stock_and_a_coin_of_one_ticker_do_not_share_a_flow() {
    use super::{AssetKind, FlowAsset, perpetual_of};
    use crate::DataSource;
    use crate::exchange::Exchange;
    // Binance's `CAT` contract is Caterpillar; Simon's Cat is `CAT` or `1000CAT` elsewhere.
    let stocks = [(Exchange::Binance, "CAT")];
    assert_eq!(
        perpetual_of(DataSource::Binance, "CATUSDT.P"),
        Some((Exchange::Binance, "CAT".to_owned()))
    );
    assert_eq!(perpetual_of(DataSource::Binance, "CATUSDT"), None);
    assert_eq!(perpetual_of(DataSource::Kraken, "CAT/USD"), None);
    let caterpillar = FlowAsset::of_chart(DataSource::Binance, "CATUSDT.P", true).unwrap();
    assert_eq!(caterpillar.kind, AssetKind::Traditional);
    assert_eq!(followed(&caterpillar, &stocks), ["Binance Perpetual CAT"]);
    let coin = FlowAsset::of_chart(DataSource::Binance, "1000CATUSDT", false).unwrap();
    assert_eq!(
        coin,
        FlowAsset::of_chart(DataSource::Bybit, "CATUSDT", false).unwrap()
    );
    assert_eq!(
        followed(&coin, &stocks),
        [
            "Binance Spot 1000CAT",
            "Binance Perpetual 1000CAT",
            "Bybit Spot CAT",
            "Bybit Perpetual 1000CAT",
            "Bitvavo Spot CAT"
        ]
    );
    // A coin without a contract under its own name leaves the stock's out.
    let orochi = FlowAsset::of_chart(DataSource::Binance, "ONUSDT.P", false).unwrap();
    let stocks = [(Exchange::Bybit, "ON")];
    assert!(
        !followed(&orochi, &stocks)
            .iter()
            .any(|venue| venue.starts_with("Bybit Perp"))
    );
}

#[test]
fn two_coins_of_one_ticker_do_not_share_a_flow() {
    use super::FlowAsset;
    use crate::DataSource;
    let definitive = FlowAsset::of_chart(DataSource::Bitvavo, "EDGE-EUR", false).unwrap();
    assert_eq!(
        definitive,
        FlowAsset::of_chart(DataSource::Kraken, "EDGE/USD", false).unwrap()
    );
    assert_eq!(followed(&definitive, &[]), ["Bitvavo Spot EDGE"]);
    let edgex = FlowAsset::of_chart(DataSource::Bybit, "EDGEUSDT", false).unwrap();
    assert_eq!(
        followed(&edgex, &[]),
        [
            "Binance Spot EDGE",
            "Binance Perpetual EDGE",
            "Bybit Spot EDGE",
            "Bybit Perpetual EDGE"
        ]
    );
}

#[test]
fn each_venue_is_asked_for_a_coin_by_the_name_it_lists_it_under() {
    use crate::exchange::ExchangeMarket;
    // Binance spot and perpetual, Bybit spot and perpetual, Bitvavo.
    for (coin, listed) in [
        ("BTC", ["BTC", "BTC", "BTC", "BTC", "BTC"]),
        ("LUNC", ["LUNC", "1000LUNC", "LUNC", "1000LUNC", "LUNA"]),
        ("LUNA", ["LUNA", "LUNA2", "LUNA", "LUNA2", "LUNA2"]),
        ("SHIB", ["SHIB", "1000SHIB", "SHIB", "SHIB1000", "SHIB"]),
        ("CAT", ["1000CAT", "1000CAT", "CAT", "1000CAT", "CAT"]),
    ] {
        let asked = ExchangeMarket::TAKER_FLOW.map(|venue| venue.listed_asset(coin));
        assert_eq!(asked, listed, "{coin}");
    }
}

#[test]
fn a_one_letter_asset_has_flow_however_its_exchange_spells_the_pair() {
    use crate::DataSource;
    for (source, symbol) in [
        (DataSource::Binance, "SUSDT"),
        (DataSource::Bybit, "SUSDT"),
        (DataSource::Bybit, "SUSDC"),
        (DataSource::Mexc, "SUSDT"),
        (DataSource::Gate, "S_USDT"),
        (DataSource::Okx, "S-USDT"),
        (DataSource::Coinbase, "S-USD"),
    ] {
        assert_eq!(
            asset_of(source, symbol).as_deref(),
            Some("S"),
            "{source:?} {symbol}"
        );
    }
    // Two letters and more are unchanged, and so is a wrapped asset that is no pair.
    assert_eq!(
        asset_of(DataSource::Binance, "ENSUSDT").as_deref(),
        Some("ENS")
    );
    assert_eq!(
        asset_of(DataSource::Binance, "WBTC").as_deref(),
        Some("WBTC")
    );
}

fn linked(venues: &[ExchangeMarket], at: i64) -> Flow {
    let mut flow = Flow::default();
    for venue in venues {
        flow.link(*venue, true, at);
    }
    flow
}

#[test]
fn a_span_is_whole_only_for_the_time_the_sockets_were_connected() {
    let mut flow = linked(&ExchangeMarket::TAKER_FLOW, NOW - 30_000);
    flow.push(trade(binance_spot(), Taker::Buy, 100.0, 1_000), NOW);
    let snapshot = flow.snapshot(NOW);
    // Thirty seconds were watched: the minute, the five minutes and the hour are all partial.
    assert_eq!(snapshot.all.observed.minute, 30_000);
    assert!(!snapshot.all.observed.minute_full());
    assert!(!snapshot.all.observed.five_minutes_full());
    assert!(!snapshot.all.observed.hour_full());
    // A minute later the last minute is whole, the longer spans still are not.
    let snapshot = flow.snapshot(NOW + 60_000);
    assert!(snapshot.all.observed.minute_full());
    assert!(!snapshot.all.observed.five_minutes_full());
}

#[test]
fn a_quiet_market_that_was_watched_is_told_from_one_that_was_not() {
    let watched = linked(&ExchangeMarket::TAKER_FLOW, NOW - HOUR_MS).snapshot(NOW);
    assert!(!watched.has_trades);
    assert!(watched.all.observed.hour_full());
    assert!(
        watched
            .minutes_observed
            .iter()
            .all(|ms| full(*ms, VENUES * MINUTE_MS))
    );
    // Nothing was ever connected: not one span is whole, not one bar was observed.
    let unwatched = Flow::default().snapshot(NOW);
    assert!(!unwatched.all.observed.minute_full());
    assert_eq!(unwatched.minutes_observed, [0; MINUTES]);
}

#[test]
fn an_outage_leaves_a_hole_in_the_minutes_it_covered() {
    let mut flow = linked(&ExchangeMarket::TAKER_FLOW, NOW - 10 * 60_000);
    // Every socket drops for the minute that ended 5 minutes ago, and comes back.
    for venue in ExchangeMarket::TAKER_FLOW {
        flow.link(venue, false, NOW - 6 * 60_000);
        flow.link(venue, true, NOW - 5 * 60_000);
    }
    let snapshot = flow.snapshot(NOW);
    let slot = |ago: usize| snapshot.minutes_observed[MINUTES - 1 - ago];
    assert_eq!(slot(0), VENUES * MINUTE_MS);
    assert_eq!(slot(4), VENUES * MINUTE_MS);
    assert_eq!(slot(5), 0, "the minute with the outage was not observed");
    assert_eq!(slot(6), VENUES * MINUTE_MS);
    // Four minutes plus the hour's worth around the hole: the five minutes ends the outage.
    assert!(snapshot.all.observed.five_minutes_full());
    assert_eq!(snapshot.all.observed.hour, 9 * 60_000);
}

#[test]
fn a_minute_one_venue_missed_is_partial_and_not_empty() {
    let mut flow = linked(&ExchangeMarket::TAKER_FLOW[..3], NOW - HOUR_MS);
    flow.link(ExchangeMarket::TAKER_FLOW[3], true, NOW - 30_000);
    let snapshot = flow.snapshot(NOW);
    let last = snapshot.minutes_observed[MINUTES - 1];
    assert_eq!(last, 3 * MINUTE_MS + 30_000);
    assert!(last > 0 && !full(last, VENUES * MINUTE_MS));
    let before = snapshot.minutes_observed[MINUTES - 2];
    assert_eq!(before, 3 * MINUTE_MS, "the fourth had not connected yet");
}

#[test]
fn one_venue_that_is_down_makes_the_totals_partial_and_the_others_whole() {
    let mut flow = linked(&ExchangeMarket::TAKER_FLOW, NOW - HOUR_MS);
    flow.link(bybit_perp(), false, NOW - 20_000);
    let snapshot = flow.snapshot(NOW);
    assert!(snapshot.venues[0].1.observed.minute_full());
    assert!(!snapshot.venues[3].1.observed.minute_full());
    assert_eq!(snapshot.venues[3].1.observed.minute, 40_000);
    assert!(
        !snapshot.all.observed.minute_full(),
        "the least observed rules"
    );
}

#[test]
fn a_reconnect_without_a_drop_in_between_closes_the_old_link() {
    let mut flow = Flow::default();
    flow.link(binance_spot(), true, NOW - 50_000);
    flow.link(binance_spot(), true, NOW - 20_000);
    let observed = flow.snapshot(NOW).venues[0].1.observed;
    assert_eq!(observed.minute, 50_000, "never counted twice");
}

#[test]
fn a_venue_that_does_not_list_the_asset_is_not_waited_for() {
    let mut flow = linked(&ExchangeMarket::TAKER_FLOW[..4], NOW - HOUR_MS);
    let missing = ExchangeMarket::TAKER_FLOW[4];
    // Connected and not yet answered: the totals miss it.
    let waiting = flow.snapshot(NOW);
    assert!(!waiting.all.observed.hour_full());
    assert_eq!(waiting.whole_minute_ms(), VENUES * MINUTE_MS);
    flow.unlisted(missing);
    let snapshot = flow.snapshot(NOW);
    assert_eq!(snapshot.unlisted, [missing]);
    assert!(snapshot.all.observed.hour_full());
    assert_eq!(snapshot.whole_minute_ms(), (VENUES - 1) * MINUTE_MS);
    assert!(
        snapshot
            .minutes_observed
            .iter()
            .all(|ms| full(*ms, snapshot.whole_minute_ms()))
    );
    // Listed after all: it is waited for again.
    flow.link(missing, true, NOW);
    assert!(flow.snapshot(NOW).unlisted.is_empty());
}
