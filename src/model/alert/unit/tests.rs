use super::*;
use degenview_market_core::{DataSource, InstrumentId};

fn asset(source: DataSource, symbol: &str) -> AlertAsset {
    AlertAsset::new(InstrumentId::new(source, symbol), "X", "X")
}

fn euro_market() -> AlertAsset {
    asset(DataSource::Coinbase, "BTC-EUR")
}

fn yen_market() -> AlertAsset {
    asset(DataSource::Oanda, "USD_JPY")
}

fn coin_dollar_market() -> AlertAsset {
    asset(DataSource::Binance, "BTCUSDT")
}

fn egyptian_market() -> AlertAsset {
    asset(DataSource::Yahoo, "COMI.CA")
}

fn rates() -> FxRates {
    FxRates::from([
        (AlertCurrency::Eur, 0.8),
        (AlertCurrency::Jpy, 150.0),
        (AlertCurrency::Egp, 40.0),
    ])
}

const IN_DOLLARS: PriceUnit = PriceUnit::Converted(AlertCurrency::Usd);
const IN_EUROS: PriceUnit = PriceUnit::Converted(AlertCurrency::Eur);

#[test]
fn a_currency_pair_is_written_at_the_places_it_is_quoted_in() {
    let pair = asset(DataSource::Tiingo, "eurusd");
    let quote = PriceUnit::Quote;
    assert_eq!(quote.format_price(&pair, 1.081_45), "$1.08145");
    assert_eq!(quote.plain_price_text(&pair, 1.081_45), "1.08145");
    // The yen's own three places, which `152.345 JPY` above already had by its size.
    assert_eq!(quote.format_price(&yen_market(), 152.0), "152.000 JPY");
}

#[test]
fn the_quote_is_written_in_the_markets_currency() {
    let quote = PriceUnit::Quote;
    assert_eq!(quote.format_price(&euro_market(), 55_994.0), "€55,994.00");
    assert_eq!(quote.format_price(&yen_market(), 152.345), "152.345 JPY");
    assert_eq!(
        quote.format_price(&coin_dollar_market(), 67_432.19),
        "$67,432.19"
    );
    assert_eq!(quote.format_price(&euro_market(), -12.5), "-€12.50");
    assert_eq!(quote.code(&euro_market()), "EUR");
    assert_eq!(quote.code(&yen_market()), "JPY");
    assert_eq!(quote.code(&coin_dollar_market()), "USD");
    assert_eq!(quote.glyph(&euro_market()), "€");
    assert_eq!(quote.glyph(&yen_market()), "JPY");
    assert_eq!(quote.glyph(&coin_dollar_market()), "$");
}

#[test]
fn a_conversion_goes_from_the_markets_quote() {
    let rates = rates();
    assert_eq!(
        PriceUnit::Quote.rate(&euro_market(), &FxRates::new()),
        Some(1.0)
    );
    // One euro is 1.25 dollars, and a dollar coin is a dollar.
    assert_eq!(IN_DOLLARS.rate(&euro_market(), &rates), Some(1.25));
    assert_eq!(IN_EUROS.rate(&coin_dollar_market(), &rates), Some(0.8));
    assert_eq!(IN_EUROS.rate(&yen_market(), &rates), Some(0.8 / 150.0));
    assert!(!PriceUnit::Quote.needs_rates());
    assert!(IN_DOLLARS.needs_rates());
    assert_eq!(IN_DOLLARS.rate(&euro_market(), &FxRates::new()), None);
}

#[test]
fn a_quote_without_rates_is_only_watched_as_it_is() {
    let lira = asset(DataSource::Binance, "BTCTRY");
    let bitcoin = asset(DataSource::Binance, "ETHBTC");
    for market in [&lira, &bitcoin] {
        assert_eq!(PriceUnit::choices(market), [PriceUnit::Quote]);
        assert_eq!(IN_EUROS.rate(market, &rates()), None);
        assert_eq!(PriceUnit::of(AlertCurrency::Usd, market), None);
    }
    assert_eq!(PriceUnit::Quote.format_price(&bitcoin, 0.052), "0.052 BTC");
    assert_eq!(PriceUnit::Quote.menu_label(&bitcoin), "BTC");
}

#[test]
fn the_menu_offers_the_quote_first_and_never_twice() {
    use AlertCurrency::{Chf, Egp, Gbp, Jpy, Usd};
    assert_eq!(
        PriceUnit::choices(&euro_market()),
        [
            PriceUnit::Quote,
            PriceUnit::Converted(Usd),
            PriceUnit::Converted(Gbp),
            PriceUnit::Converted(Jpy),
            PriceUnit::Converted(Chf),
            PriceUnit::Converted(Egp),
        ]
    );
    assert_eq!(
        PriceUnit::of(AlertCurrency::Egp, &egyptian_market()),
        Some(PriceUnit::Quote)
    );
    assert_eq!(
        PriceUnit::Converted(AlertCurrency::Egp).rate(&coin_dollar_market(), &rates()),
        Some(40.0)
    );
    assert_eq!(
        PriceUnit::of(AlertCurrency::Eur, &euro_market()),
        Some(PriceUnit::Quote)
    );
    assert_eq!(
        PriceUnit::of(AlertCurrency::Usd, &coin_dollar_market()),
        Some(PriceUnit::Quote)
    );
    assert_eq!(
        PriceUnit::of(AlertCurrency::Usd, &euro_market()),
        Some(IN_DOLLARS)
    );
}

#[test]
fn units_round_trip_through_storage() {
    for unit in [PriceUnit::Quote, IN_EUROS, IN_DOLLARS] {
        let stored = serde_json::to_string(&unit).unwrap();
        assert_eq!(serde_json::from_str::<PriceUnit>(&stored).unwrap(), unit);
    }
}

/// An index's level is points: no sign before it, and no sum to convert.
#[test]
fn an_index_is_stated_in_points() {
    let index = asset(DataSource::Yahoo, "^GSPC");
    assert_eq!(PriceUnit::Quote.format_price(&index, 7_405.9), "7,405.90");
    assert_eq!(PriceUnit::Quote.glyph(&index), "");
    assert_eq!(PriceUnit::choices(&index), [PriceUnit::Quote]);
    assert_eq!(PriceUnit::of(AlertCurrency::Eur, &index), None);
    assert_eq!(PriceUnit::of(AlertCurrency::Usd, &index), None);
    assert_eq!(PriceUnit::Quote.code(&index), "points");
    assert_eq!(PriceUnit::Quote.menu_label(&index), "Points");
    let stock = asset(DataSource::Yahoo, "AAPL");
    assert_eq!(PriceUnit::Quote.format_price(&stock, 190.5), "$190.50");
}

/// A market cap is stated in units, as its chart writes it; the field a price is typed in keeps
/// every digit, so it parses back.
#[test]
fn a_market_cap_is_stated_in_units_and_edited_in_full() {
    let total = asset(DataSource::CryptoCap, "TOTAL");
    assert_eq!(
        PriceUnit::Quote.format_price(&total, 1_736_116_730_239.0),
        "$1.736T"
    );
    assert_eq!(PriceUnit::Quote.format_price(&total, -2.5e11), "-$250.0B");
    assert_eq!(
        PriceUnit::Quote.plain_price_text(&total, 1_736_116_730_239.0),
        "1736116730239.00"
    );
    // A dominance is a percent of the whole, to two places.
    let dominance = asset(DataSource::CryptoCap, "BTC.D");
    assert_eq!(PriceUnit::Quote.format_price(&dominance, 55.481_2), "55.48");
}
