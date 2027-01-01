//! Which symbols the provider is asked for, and what a script is told when it has nothing.

use super::*;
use crate::runtime::request::errors::unserved_symbol_message;

#[test]
fn an_unserved_symbol_says_how_to_name_it() {
    let bare = unserved_symbol_message("ETH");
    assert!(bare.starts_with("No data is available for symbol 'ETH'."));
    assert!(bare.contains("Binance"));
    assert!(bare.contains("\"BINANCE:ETHUSDT\""));
    let prefixed = unserved_symbol_message("KRAKEN:ETHUSD");
    assert!(prefixed.contains("source before the colon"));
    assert!(!prefixed.contains("without a source"));
}

/// The error of a script that reads ETHUSDT from `provider`, which has nothing for it.
fn unserved_error(provider: TestProvider) -> String {
    let program = compiler::compile(
        "//@version=6\nindicator(\"T\")\nx = request.security(\"ETHUSDT\", \"1\", close)\nplot(x)",
        Limits::default(),
        &NoLibraries,
    );
    let mut session = Session::new(
        program,
        HashMap::new(),
        Limits::default(),
        None,
        SymbolInfo::default(),
        Some(Box::new(provider)),
        None,
    );
    let result = session.execute(
        BarEvent {
            candle: bar(0, 1.0),
            phase: BarPhase::Historical,
        },
        true,
        None,
    );
    format!("{:?}", result.expect_err("nothing to read"))
}

#[test]
fn a_symbol_its_provider_refused_says_why_and_not_how_to_name_it() {
    let refused = unserved_error(TestProvider {
        refused: Some("Binance is limiting requests from this computer".to_owned()),
        ..TestProvider::default()
    });
    assert!(
        refused.contains(
            "No data was loaded for symbol 'ETHUSDT': Binance is limiting requests from this computer"
        ),
        "{refused}"
    );
    assert!(!refused.contains("give the full pair"), "{refused}");
    let unknown = unserved_error(TestProvider::default());
    assert!(
        unknown.contains("No data is available for symbol 'ETHUSDT'"),
        "{unknown}"
    );
}

#[test]
fn a_foreign_symbol_is_served_from_the_provider() {
    let mut provider = TestProvider::default();
    provider.candles.insert(
        SecurityKey {
            symbol: "ETHUSDT".to_owned(),
            interval: 60.0,
            depth: SeriesDepth::Chart,
        },
        vec![bar(0, 100.0), bar(60_000, 110.0), bar(120_000, 120.0)],
    );
    let chart = [bar(0, 1.0), bar(60_000, 2.0), bar(120_000, 3.0)];
    let output = run(
        "//@version=6\nindicator(\"T\")\nx = request.security(\"ETHUSDT\", \"1\", close)\nplot(x)",
        provider,
        &chart,
    );
    assert_eq!(output.plots.len(), 1);
    assert_eq!(output.plots[0].values.last(), Some(&Some(120.0)));
}

/// The engine hands the provider the symbol as the script wrote it, and the host reads it with
/// the market's one resolver (`market::venue::resolve`): the crypto market caps are asked for by
/// their exchange or bare, like any market.
#[test]
fn a_crypto_market_cap_is_served_from_the_provider_by_its_exchange_or_bare() {
    for symbol in ["CRYPTOCAP:TOTAL2", "TOTAL2"] {
        let mut provider = TestProvider::default();
        provider.candles.insert(
            SecurityKey {
                symbol: symbol.to_owned(),
                interval: 86_400.0,
                depth: SeriesDepth::Chart,
            },
            (0..3)
                .map(|day| bar(day * 86_400_000, 900.0 + day as f64))
                .collect(),
        );
        let chart: Vec<Kline> = (0..3).map(|day| bar(day * 86_400_000, 1.0)).collect();
        let output = run(
            &format!(
                "//@version=6\nindicator(\"T\")\nx = request.security(\"{symbol}\", \"D\", close)\nplot(x)"
            ),
            provider,
            &chart,
        );
        assert_eq!(output.plots.len(), 1, "{symbol}");
        // The chart closes 1: what is plotted is the market cap's, a day behind or not.
        let plotted: Vec<f64> = output.plots[0].values.iter().flatten().copied().collect();
        assert!(!plotted.is_empty(), "{symbol}");
        assert!(plotted.iter().all(|value| (900.0..903.0).contains(value)));
    }
}
