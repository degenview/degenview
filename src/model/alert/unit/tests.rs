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

fn rates() -> FxRates {
    FxRates::from([(AlertCurrency::Eur, 0.8), (AlertCurrency::Jpy, 150.0)])
}

const IN_DOLLARS: PriceUnit = PriceUnit::Converted(AlertCurrency::Usd);
const IN_EUROS: PriceUnit = PriceUnit::Converted(AlertCurrency::Eur);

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
    // Euros on a euro market are its own price, with or without rates.
    assert_eq!(IN_EUROS.rate(&euro_market(), &FxRates::new()), Some(1.0));
    assert!(!IN_EUROS.needs_rates(&euro_market()));
    assert!(IN_DOLLARS.needs_rates(&euro_market()));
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
    use AlertCurrency::{Chf, Gbp, Jpy, Usd};
    assert_eq!(
        PriceUnit::choices(&euro_market()),
        [
            PriceUnit::Quote,
            PriceUnit::Converted(Usd),
            PriceUnit::Converted(Gbp),
            PriceUnit::Converted(Jpy),
            PriceUnit::Converted(Chf),
        ]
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
fn a_markets_own_currency_is_not_a_conversion() {
    assert_eq!(IN_EUROS.on(&euro_market()), PriceUnit::Quote);
    assert_eq!(IN_DOLLARS.on(&coin_dollar_market()), PriceUnit::Quote);
    assert_eq!(IN_DOLLARS.on(&euro_market()), IN_DOLLARS);
    // A market that cannot be converted keeps what was stored.
    assert_eq!(IN_EUROS.on(&asset(DataSource::Binance, "BTCTRY")), IN_EUROS);
}

#[derive(Deserialize, Serialize)]
struct Row {
    #[serde(flatten)]
    unit: PriceUnit,
}

fn stored(unit: PriceUnit) -> String {
    serde_json::to_string(&Row { unit }).unwrap()
}

fn read(json: &str) -> PriceUnit {
    serde_json::from_str::<Row>(json).unwrap().unit
}

#[test]
fn stored_units_round_trip_and_older_rows_keep_their_meaning() {
    // What earlier builds wrote: "Usd" was the market's own price, whatever its quote.
    assert_eq!(read(r#"{"currency":"Usd"}"#), PriceUnit::Quote);
    assert_eq!(read("{}"), PriceUnit::Quote);
    assert_eq!(read(r#"{"currency":"Eur"}"#), IN_EUROS);
    // Written as before, so an earlier build still reads them.
    assert_eq!(stored(PriceUnit::Quote), r#"{"currency":"Usd"}"#);
    assert_eq!(stored(IN_EUROS), r#"{"currency":"Eur"}"#);
    assert_eq!(
        stored(IN_DOLLARS),
        r#"{"currency":"Usd","converted_dollars":true}"#
    );
    for unit in [PriceUnit::Quote, IN_EUROS, IN_DOLLARS] {
        assert_eq!(read(&stored(unit)), unit);
    }
}

#[test]
fn fingerprint_tags_change_only_where_the_conversion_did() {
    assert_eq!(PriceUnit::Quote.fingerprint_tag(&euro_market()), "USD");
    assert_eq!(IN_EUROS.fingerprint_tag(&coin_dollar_market()), "EUR");
    assert_eq!(IN_DOLLARS.fingerprint_tag(&euro_market()), "USD/EUR");
}
