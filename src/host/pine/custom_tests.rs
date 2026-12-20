//! A file of the user's, from first look to a script reading it: detection, the catalog, the
//! supervisor, the venue and `request.security`.

use super::*;
use crate::service::custom::catalog;
use crate::service::custom::import::sample;
use crate::service::custom::tests::{Scratch, wait_for};
use crate::service::custom::{Supervisor, add_for_test};
use crate::store::Store;
use degenview_data::detect::detect;
use degenview_data::source::{Connector, SourceDefinition};
use degenview_data_core::{DataKind, SymbolCode, SymbolDefinition};
use degenview_market::venue::candles::CandleRequest;
use degenview_market_core::{DataSource, Timeframe, VenueSymbol};

const CSV: &str = "Date,Open,High,Low,Close,Volume\n\
    2024-03-04,10,12,9,11,100\n\
    2024-03-05,11,13,10,12,100\n\
    2024-03-06,12,15,11,14,100\n\
    2024-03-07,14,16,13,15,100\n";

fn last_value(script: &str, bars: &[Kline], ticker_id: &str) -> f64 {
    let symbol = SymbolInfo {
        ticker_id: ticker_id.into(),
        ..SymbolInfo::default()
    };
    let (output, failure) = run_script_checked(script, bars, &symbol, &HashMap::new());
    assert_eq!(failure, None);
    output.plots[0].values.last().copied().flatten().unwrap()
}

#[test]
fn a_csv_file_becomes_a_symbol_a_chart_and_a_script_read() {
    let file = Scratch::new(CSV);
    let (bytes, complete) = sample(file.path(), 64 * 1024).unwrap();
    let found = detect(&bytes, complete).unwrap();
    assert_eq!(found.resolution, Some(Timeframe::DAY_1));

    let code = SymbolCode::parse("E2E_FUND").unwrap();
    let mut series = SymbolDefinition::new(code, "", DataKind::Candles);
    series.resolution = found.resolution;
    series.has_volume = true;
    let source = SourceDefinition {
        id: "e2e".to_owned(),
        name: "Fund".to_owned(),
        enabled: true,
        connector: Connector::File {
            path: file.path().to_string_lossy().into_owned(),
            format: found.format,
            watch: false,
        },
        mapping: found.mapping.unwrap(),
        aliases: Default::default(),
    };
    let store = Store::open_in_memory().unwrap();
    let changed = catalog::save(&store, source, vec![series]).unwrap();
    // Not `activate`, which would replace the series every other test of this process shares.
    changed.series.iter().cloned().for_each(add_for_test);
    let supervisor = Supervisor::default();
    supervisor.apply(&changed.sources, &changed.series);
    supervisor.read_now("e2e");
    wait_for(|| supervisor.standing("e2e").last_import.is_some());

    let symbol = VenueSymbol::new(DataSource::Custom, "E2E_FUND");
    let bars = crate::service::for_source(DataSource::Custom)
        .candles()
        .fetch(&CandleRequest::latest(&symbol, Timeframe::DAY_1, 100))
        .unwrap();
    assert_eq!(bars.len(), 4);

    // A script on the series' own chart.
    let average = "//@version=6\nindicator(\"t\")\nplot(ta.sma(close, 2))";
    assert_eq!(last_value(average, &bars, "CUSTOM:E2E_FUND"), 14.5);

    // A script on another market reading it.
    let others: Vec<Kline> = bars
        .iter()
        .map(|bar| Kline {
            open: 1.0,
            high: 1.0,
            low: 1.0,
            close: 1.0,
            ..bar.clone()
        })
        .collect();
    let read = "//@version=6\nindicator(\"t\")\n\
                plot(request.security(\"CUSTOM:E2E_FUND\", \"D\", close) + close)";
    assert_eq!(last_value(read, &others, "BINANCE:TEST"), 16.0);

    // And a formula made with it, read through the same venue.
    let doubled = VenueSymbol::new(DataSource::Formula, "CUSTOM:E2E_FUND*2");
    let made = crate::service::for_source(DataSource::Formula)
        .candles()
        .fetch(&CandleRequest::latest(&doubled, Timeframe::DAY_1, 100))
        .unwrap();
    assert_eq!(made.len(), 4);
    assert_eq!(made[3].close, 30.0);
    let read = "//@version=6\nindicator(\"t\")\n\
                plot(request.security(\"CUSTOM:E2E_FUND*2\", \"D\", close) + close)";
    assert_eq!(last_value(read, &others, "BINANCE:TEST"), 31.0);
}
