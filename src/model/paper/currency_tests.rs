//! Paper converts nothing: an account books only prices in its own money.

use degenview_market_core::DataSource;

use super::engine::PaperTradingEngine;
use super::*;
use crate::clock::now_ms;

fn engine_with(currency: PaperCurrency) -> (PaperTradingEngine, u64) {
    let mut engine = PaperTradingEngine::new(PaperTradingSnapshot::default());
    let id = engine
        .create_account("Test", currency, 10_000_000.0, Default::default())
        .unwrap();
    (engine, id)
}

fn instrument(source: DataSource, symbol: &str) -> PaperInstrument {
    PaperInstrument::chart(symbol, symbol, source)
}

fn quote(instrument: &PaperInstrument, last: f64) -> PaperQuote {
    PaperQuote {
        instrument_key: instrument.key.clone(),
        bid: None,
        ask: None,
        last: Some(last),
        timestamp: now_ms(),
        is_market_open: true,
    }
}

fn buy(account_id: u64, instrument: PaperInstrument, kind: PaperOrderType) -> PaperOrderRequest {
    PaperOrderRequest {
        account_id,
        instrument,
        side: PaperOrderSide::Buy,
        kind,
        quantity: 1.0,
        limit_price: (kind == PaperOrderType::Limit).then_some(100.0),
        stop_price: None,
        time_in_force: PaperTimeInForce::GoodTilCanceled,
        take_profit: None,
        stop_loss: None,
    }
}

fn refusal(quote: &str, account: PaperCurrency) -> PaperTradingError {
    PaperTradingError::CurrencyMismatch {
        quote: quote.to_owned(),
        account,
    }
}

#[test]
fn a_dollar_account_refuses_euro_and_yen_markets_and_records_nothing() {
    let (mut engine, id) = engine_with(PaperCurrency::Usd);
    for (market, quote_asset) in [
        (instrument(DataSource::Coinbase, "BTC-EUR"), "EUR"),
        (instrument(DataSource::Bitvavo, "BTC-EUR"), "EUR"),
        (instrument(DataSource::Binance, "BTCEUR"), "EUR"),
        (instrument(DataSource::Oanda, "USD_JPY"), "JPY"),
        (instrument(DataSource::Binance, "BTCTRY"), "TRY"),
    ] {
        engine.process(quote(&market, 55_197.0)).unwrap();
        for kind in [PaperOrderType::Market, PaperOrderType::Limit] {
            assert_eq!(
                engine.submit(buy(id, market.clone(), kind)),
                Err(refusal(quote_asset, PaperCurrency::Usd)),
                "{}",
                market.key
            );
        }
    }
    assert!(engine.snapshot().orders.is_empty());
    assert!(engine.snapshot().positions.is_empty());
    assert_eq!(engine.metrics(id).position_margin, 0.0);
}

#[test]
fn an_account_in_the_markets_money_books_the_price_as_it_is() {
    for (currency, source, symbol) in [
        (PaperCurrency::Eur, DataSource::Coinbase, "BTC-EUR"),
        (PaperCurrency::Jpy, DataSource::Oanda, "USD_JPY"),
        (PaperCurrency::Vnd, DataSource::Vci, "FPT"),
        (PaperCurrency::Usd, DataSource::Binance, "BTCUSDT"),
        (PaperCurrency::Usd, DataSource::Binance, "BTCFDUSD"),
        (PaperCurrency::Usdt, DataSource::Alpaca, "AAPL"),
        (PaperCurrency::Usdc, DataSource::Okx, "BTC-USDT"),
    ] {
        let (mut engine, id) = engine_with(currency);
        let market = instrument(source, symbol);
        engine.process(quote(&market, 150.0)).unwrap();
        engine
            .submit(buy(id, market, PaperOrderType::Market))
            .unwrap_or_else(|error| panic!("{symbol} in {currency:?}: {error:?}"));
        assert_eq!(engine.metrics(id).position_margin, 150.0, "{symbol}");
    }
}

#[test]
fn a_euro_account_refuses_a_dollar_market() {
    let (mut engine, id) = engine_with(PaperCurrency::Eur);
    let market = instrument(DataSource::Binance, "BTCUSDT");
    assert_eq!(
        engine.submit(buy(id, market, PaperOrderType::Limit)),
        Err(refusal("USDT", PaperCurrency::Eur))
    );
}

#[test]
fn a_dollar_account_refuses_a_vietcap_share_and_names_the_dong_account() {
    let (mut engine, id) = engine_with(PaperCurrency::Usd);
    let market = instrument(DataSource::Vci, "FPT");
    assert_eq!(market.money_currency(), "VND");
    engine.process(quote(&market, 47_700.0)).unwrap();
    assert_eq!(
        engine.submit(buy(id, market, PaperOrderType::Market)),
        Err(refusal("VND", PaperCurrency::Usd))
    );
    assert_eq!(
        refusal("VND", PaperCurrency::Usd).message(),
        "This market is priced in VND and the paper account is in USD. Use a VND paper account to trade it."
    );
    assert!(engine.snapshot().orders.is_empty());
}

#[test]
fn the_refusal_names_the_account_that_would_trade_the_market() {
    assert_eq!(
        refusal("EUR", PaperCurrency::Usd).message(),
        "This market is priced in EUR and the paper account is in USD. Use a EUR paper account to trade it."
    );
    assert_eq!(
        refusal("TRY", PaperCurrency::Usd).message(),
        "This market is priced in TRY. There is no TRY paper account, so it cannot be traded."
    );
}

/// What a build that priced every market in dollars left behind: a euro position with a bracket
/// and a resting limit order, in a dollar account.
fn stored_by_an_earlier_build() -> (PaperTradingSnapshot, u64) {
    let (mut engine, id) = engine_with(PaperCurrency::Eur);
    let market = instrument(DataSource::Coinbase, "BTC-EUR");
    engine.process(quote(&market, 55_197.0)).unwrap();
    let mut entry = buy(id, market.clone(), PaperOrderType::Market);
    entry.take_profit = Some(60_000.0);
    entry.stop_loss = Some(50_000.0);
    engine.submit(entry).unwrap();
    engine
        .submit(buy(id, market, PaperOrderType::Limit))
        .unwrap();
    let mut snapshot = engine.snapshot().clone();
    snapshot.accounts[0].base_currency = PaperCurrency::Usd;
    (snapshot, id)
}

#[test]
fn stored_rows_in_another_currency_are_retired_without_profit_or_loss() {
    let (snapshot, id) = stored_by_an_earlier_build();
    let cash = snapshot.accounts[0].cash_balance;
    let fills = snapshot.fills.clone();
    let mut engine = PaperTradingEngine::new(snapshot);
    assert!(engine.has_unbookable(id));

    engine.retire_unbookable(id);

    let after = engine.snapshot();
    assert!(!engine.has_unbookable(id));
    assert!(after.positions.is_empty());
    assert!(after.orders.iter().all(|order| !order.status.is_working()));
    assert!(
        after
            .orders
            .iter()
            .all(|order| order.reserved_margin == 0.0)
    );
    assert_eq!(after.accounts[0].cash_balance, cash);
    assert_eq!(after.fills, fills);
    assert!(after.closed_trades.is_empty());
    assert!(after.integrity_issues().is_empty());
    let retired = |note: &Option<PaperNote>| {
        matches!(
            note,
            Some(PaperNote::OrderRetired { quote, .. } | PaperNote::PositionRetired { quote, .. })
                if quote == "EUR"
        )
    };
    // Take profit, stop loss, resting limit and the position.
    assert_eq!(after.journal.iter().filter(|e| retired(&e.note)).count(), 4);
}

/// An earlier build took a Tokyo share's yen for dollars. What it is priced in is not known, and
/// the journal says that rather than naming an empty currency.
#[test]
fn stored_rows_in_an_unknown_currency_are_retired_with_a_note_that_says_so() {
    let (mut snapshot, id) = stored_by_an_earlier_build();
    let tokyo = instrument(DataSource::Yahoo, "7203.T");
    for order in &mut snapshot.orders {
        order.instrument = tokyo.clone();
    }
    for position in &mut snapshot.positions {
        position.instrument = tokyo.clone();
    }
    let written = snapshot.journal.len();
    let mut engine = PaperTradingEngine::new(snapshot);

    engine.retire_unbookable(id);

    assert!(!engine.has_unbookable(id));
    let retired: Vec<_> = engine
        .snapshot()
        .journal
        .iter()
        .filter(|entry| entry.message.contains("7203.T"))
        .collect();
    assert_eq!(engine.snapshot().journal.len(), written + 4);
    assert_eq!(retired.len(), 4);
    for entry in retired {
        assert!(entry.message.ends_with("is not known"), "{}", entry.message);
        assert_eq!(entry.text(), entry.message);
    }
}

#[test]
fn a_stored_order_in_another_currency_never_fills() {
    let (snapshot, _) = stored_by_an_earlier_build();
    let fills = snapshot.fills.len();
    let mut engine = PaperTradingEngine::new(snapshot);
    let market = instrument(DataSource::Coinbase, "BTC-EUR");

    engine.process(quote(&market, 1.0)).unwrap();

    assert_eq!(engine.snapshot().fills.len(), fills);
}

#[test]
fn a_row_that_still_names_its_currency_is_read_and_the_market_decides() {
    let stored = serde_json::json!({
        "key": "Coinbase:BTC-EUR",
        "symbol": "BTC-EUR",
        "source": DataSource::Coinbase,
        "quote_currency": "usd",
    });
    let instrument: PaperInstrument = serde_json::from_value(stored).unwrap();
    assert_eq!(instrument.money_currency(), "EUR");
    assert!(
        serde_json::to_value(&instrument)
            .unwrap()
            .get("quote_currency")
            .is_none()
    );
}

#[test]
fn a_market_with_no_tradable_price_takes_no_order_and_records_nothing() {
    let (mut engine, account_id) = engine_with(PaperCurrency::Usd);
    let gauge = instrument(DataSource::CoinMarketCap, "FEAR_GREED");
    let request = buy(account_id, gauge, PaperOrderType::Market);
    assert_eq!(
        engine.submit(request),
        Err(PaperTradingError::UnsupportedSymbol)
    );
    // Nor one of a listing whose currency is not known: yen are no dollars.
    let tokyo = instrument(DataSource::Yahoo, "7203.T");
    assert_eq!(
        engine.submit(buy(account_id, tokyo, PaperOrderType::Market)),
        Err(PaperTradingError::UnsupportedSymbol)
    );
    assert!(engine.snapshot().orders.is_empty());
}

#[test]
fn a_dollar_account_trades_corn_quoted_in_cents() {
    let (mut engine, id) = engine_with(PaperCurrency::Usd);
    let corn = instrument(DataSource::Yahoo, "ZC=F");
    engine.process(quote(&corn, 430.0)).unwrap();
    engine
        .submit(buy(id, corn.clone(), PaperOrderType::Market))
        .unwrap();
    // 5,000 bushels at $4.30.
    assert_eq!(engine.metrics(id).position_margin, 21_500.0);
    engine.process(quote(&corn, 440.0)).unwrap();
    assert_eq!(engine.metrics(id).unrealized_pnl, 500.0);
}

/// What a build that booked every future at one a point left behind: a gold position with a
/// bracket and a resting limit order, beside a share that was right all along.
fn stored_at_one_a_point() -> (PaperTradingSnapshot, u64) {
    let (mut engine, id) = engine_with(PaperCurrency::Usd);
    let mut gold = instrument(DataSource::Yahoo, "GC=F");
    gold.contract_multiplier = 1.0;
    gold.point_value = 1.0;
    let mut engine_snapshot = {
        let share = instrument(DataSource::Yahoo, "AAPL");
        engine.process(quote(&share, 200.0)).unwrap();
        engine
            .submit(buy(id, share, PaperOrderType::Market))
            .unwrap();
        engine.snapshot().clone()
    };
    let (mut old, old_id) = engine_with(PaperCurrency::Usd);
    let stand_in = instrument(DataSource::Binance, "BTCUSDT");
    old.process(quote(&stand_in, 2_000.0)).unwrap();
    let mut entry = buy(old_id, stand_in.clone(), PaperOrderType::Market);
    entry.take_profit = Some(2_100.0);
    entry.stop_loss = Some(1_900.0);
    old.submit(entry).unwrap();
    old.submit(buy(old_id, stand_in, PaperOrderType::Limit))
        .unwrap();
    // The same rows, as gold's: the engine of this build would not book them at one.
    let old = old.snapshot();
    for order in &old.orders {
        let mut order = order.clone();
        order.id += 1_000;
        order.account_id = id;
        order.instrument = gold.clone();
        engine_snapshot.orders.push(order);
    }
    for position in &old.positions {
        let mut position = position.clone();
        position.account_id = id;
        position.instrument = gold.clone();
        engine_snapshot.positions.push(position);
    }
    (engine_snapshot, id)
}

#[test]
fn stored_rows_at_one_a_point_are_retired_without_profit_or_loss() {
    let (snapshot, id) = stored_at_one_a_point();
    let cash = snapshot.accounts[0].cash_balance;
    let fills = snapshot.fills.clone();
    let mut engine = PaperTradingEngine::new(snapshot);
    assert!(engine.has_unbookable(id));

    engine.retire_unbookable(id);

    let after = engine.snapshot();
    assert!(!engine.has_unbookable(id));
    let held: Vec<&str> = after
        .positions
        .iter()
        .map(|position| position.instrument.symbol.as_str())
        .collect();
    assert_eq!(held, ["AAPL"]);
    assert!(after.orders.iter().all(|order| !order.status.is_working()));
    assert_eq!(after.accounts[0].cash_balance, cash);
    assert_eq!(after.fills, fills);
    assert!(after.closed_trades.is_empty());
    let resized = |note: &Option<PaperNote>| {
        matches!(
            note,
            Some(PaperNote::OrderResized { .. } | PaperNote::PositionResized { .. })
        )
    };
    // Take profit, stop loss, resting limit and the position.
    assert_eq!(after.journal.iter().filter(|e| resized(&e.note)).count(), 4);
}

#[test]
fn a_stored_order_at_one_a_point_never_fills() {
    let (snapshot, _) = stored_at_one_a_point();
    let fills = snapshot.fills.len();
    let mut engine = PaperTradingEngine::new(snapshot);
    let gold = instrument(DataSource::Yahoo, "GC=F");

    engine.process(quote(&gold, 50.0)).unwrap();

    assert_eq!(engine.snapshot().fills.len(), fills);
}
