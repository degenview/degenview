//! The Pine indicators that ship inside the app (`indicators/*.pine`). Unlike the demo scripts
//! they are never copied into the user's library: they are always available, offered by the
//! add-indicator picker and the chart's "+" menu, and applied to a chart as a Pine instance whose
//! script id is [`script_id`]. Every one is original work from the published definition of the
//! study, under the app's own license.

use crate::i18n::{Marked, tr_noop};
use crate::model::indicators::catalog::Family;

/// One bundled indicator: its catalog text and its Pine source.
#[derive(Debug, PartialEq)]
pub struct BundledIndicator {
    /// Stable, used for favorites and the instance's script id. Never reuse or rename one.
    pub id: &'static str,
    pub name: Marked,
    pub family: Family,
    pub summary: Marked,
    pub description: Marked,
    /// Other names a search matches.
    pub aliases: &'static [&'static str],
    /// On the price pane (`true`) or in a pane of its own.
    pub overlay: bool,
    pub author: &'static str,
    pub license: &'static str,
    pub source: &'static str,
}

/// The indicator that draws one symbol in a pane of its own, and the name of its symbol input.
pub const SYMBOL_PANE: &str = "symbol-pane";
pub const SYMBOL_PANE_INPUT: &str = "sym";

/// The prefix of a bundled indicator's script id on a chart.
pub const SCRIPT_ID_PREFIX: &str = "builtin:";

/// The script id a chart instance of `indicator` carries.
pub fn script_id(indicator: &BundledIndicator) -> String {
    format!("{SCRIPT_ID_PREFIX}{}", indicator.id)
}

pub fn find(id: &str) -> Option<&'static BundledIndicator> {
    ALL.iter().find(|indicator| indicator.id == id)
}

macro_rules! indicator {
    (
        $id:literal, $name:expr, $family:ident, $overlay:literal,
        $summary:expr, $description:expr, [$($alias:literal),* $(,)?]
    ) => {
        BundledIndicator {
            id: $id,
            name: $name,
            family: Family::$family,
            summary: $summary,
            description: $description,
            aliases: &[$($alias),*],
            overlay: $overlay,
            author: "DegenView",
            license: "GPL-3.0-only",
            source: include_str!(concat!($id, ".pine")),
        }
    };
}

/// Every bundled indicator: overlays first, then the ones with a pane of their own.
pub static ALL: [BundledIndicator; 24] = [
    indicator!(
        "ichimoku-cloud",
        tr_noop!("Ichimoku Cloud"),
        Trend,
        true,
        tr_noop!("Midline averages and a projected cloud that frames the trend."),
        tr_noop!(
            "Ichimoku Kinko Hyo draws a conversion and a base line and a cloud between two leading spans shifted forward. Price above the cloud is bullish, below is bearish, inside is indecision. The lagging span is the close, drawn back by the same distance."
        ),
        ["ichimoku kinko hyo", "kumo", "tenkan", "kijun"]
    ),
    indicator!(
        "parabolic-sar",
        tr_noop!("Parabolic SAR"),
        Trend,
        true,
        tr_noop!("A trailing stop that accelerates toward price."),
        tr_noop!(
            "Wilder's Parabolic Stop and Reverse puts a dot below the bars while the trend is up and above them while it is down, speeding up as the trend runs. A dot that flips side is a reversal signal."
        ),
        ["psar", "stop and reverse", "sar"]
    ),
    indicator!(
        "donchian-channels",
        tr_noop!("Donchian Channels"),
        Volatility,
        true,
        tr_noop!("The highest high and lowest low of the last N bars."),
        tr_noop!(
            "Draws the highest high and lowest low over a window with their midpoint. A close beyond a band is a breakout, which is the entry rule of the classic turtle system."
        ),
        ["donchian", "turtle", "price channel"]
    ),
    indicator!(
        "keltner-channels",
        tr_noop!("Keltner Channels"),
        Volatility,
        true,
        tr_noop!("An EMA with bands a multiple of the ATR away."),
        tr_noop!(
            "A moving average with bands set by the Average True Range, so the channel follows volatility. Closes outside the channel suggest a strong move; a flat, narrow channel suggests a range."
        ),
        ["keltner", "kc", "atr bands"]
    ),
    indicator!(
        "vwap",
        tr_noop!("VWAP"),
        VolumeFlow,
        true,
        tr_noop!("Volume weighted average price, restarted each day, with bands."),
        tr_noop!(
            "The average price weighted by volume since the start of the day, with bands a multiple of the volume-weighted standard deviation away. Traders use it as the fair price of the session. It needs volume."
        ),
        ["volume weighted average price", "anchored vwap"]
    ),
    indicator!(
        "moving-average-ribbon",
        tr_noop!("Moving Average Ribbon"),
        Trend,
        true,
        tr_noop!("Six moving averages of increasing length."),
        tr_noop!(
            "Six averages (SMA, EMA, WMA or HMA) from a first length in equal steps. A fanned-out ribbon means a strong trend, a tangle means a range, and the order of the lines flips when the trend does."
        ),
        ["ma ribbon", "ema ribbon", "guppy"]
    ),
    indicator!(
        "williams-fractals",
        tr_noop!("Williams Fractals"),
        Structure,
        true,
        tr_noop!("Marks swing highs and lows confirmed by the bars on each side."),
        tr_noop!(
            "A fractal is a bar whose high (or low) is the highest (lowest) of the bars either side of it. Each is confirmed after those bars close, and the mark is placed back on the bar. Fractals are often used as support, resistance and stop levels."
        ),
        ["fractal", "swing high", "swing low", "pivot"]
    ),
    indicator!(
        "linear-regression-bands",
        tr_noop!("Linear Regression Bands"),
        Trend,
        true,
        tr_noop!("The least-squares line of recent closes with deviation bands."),
        tr_noop!(
            "Fits a straight line through the last N closes and draws bands a multiple of the standard deviation above and below it. The slope is the trend and the bands show how stretched price is from it."
        ),
        ["linreg", "regression channel", "least squares"]
    ),
    BundledIndicator {
        id: "slexo-hybrid-svp",
        name: tr_noop!("Hybrid SVP by Slexo"),
        family: Family::VolumeFlow,
        summary: tr_noop!("Daily and weekly volume profiles with point of control and value area."),
        description: tr_noop!(
            "Distributes candle volume across price rows to show daily and weekly profiles, point of control, value area and liquidity levels. Uses chart volume rather than exchange order flow."
        ),
        aliases: &["svp", "session volume profile", "volume profile", "poc"],
        overlay: true,
        author: "Slexo",
        license: "GPL-3.0-only",
        source: include_str!("slexo-hybrid-svp.pine"),
    },
    indicator!(
        "macd",
        tr_noop!("MACD"),
        Momentum,
        false,
        tr_noop!("Moving Average Convergence Divergence with signal and histogram."),
        tr_noop!(
            "The difference between a fast and a slow EMA, a signal line of that difference, and a histogram of the gap. The histogram is darker while momentum is growing. A MACD line crossing its signal is the classic trigger."
        ),
        ["moving average convergence divergence"]
    ),
    indicator!(
        "rsi",
        tr_noop!("RSI"),
        Momentum,
        false,
        tr_noop!("Relative Strength Index, 14 periods, 0 to 100."),
        tr_noop!(
            "Wilder's momentum oscillator: the average gain over the average loss across the last N bars, scaled from 0 to 100. Above the upper level is conventionally overbought and below the lower level oversold."
        ),
        ["relative strength index", "rsi 14"]
    ),
    indicator!(
        "stochastic",
        tr_noop!("Stochastic"),
        Momentum,
        false,
        tr_noop!("Where the close sits inside the recent range, 0 to 100."),
        tr_noop!(
            "Compares the close with the high-low range of the last N bars, smoothed into %K and %D. Above the upper level is overbought and below the lower level is oversold."
        ),
        ["stoch", "stochastic oscillator", "%k", "%d"]
    ),
    indicator!(
        "stochastic-rsi",
        tr_noop!("Stochastic RSI"),
        Momentum,
        false,
        tr_noop!("The Stochastic formula applied to RSI."),
        tr_noop!(
            "Applies the Stochastic to the RSI instead of price. It reaches the ends of its range far more often than RSI itself, so it times turns earlier and gives more false ones."
        ),
        ["stoch rsi", "stochrsi"]
    ),
    indicator!(
        "cci",
        tr_noop!("CCI"),
        Momentum,
        false,
        tr_noop!("Commodity Channel Index: distance from the average price."),
        tr_noop!(
            "Measures how far the typical price is from its moving average in units of the mean deviation. Readings beyond +100 or -100 mark an unusually strong move."
        ),
        ["commodity channel index"]
    ),
    indicator!(
        "williams-r",
        tr_noop!("Williams %R"),
        Momentum,
        false,
        tr_noop!("Distance of the close below the recent high, 0 to -100."),
        tr_noop!(
            "Shows where the close is relative to the highest high of the last N bars. Above -20 is overbought and below -80 is oversold. It is the Stochastic turned upside down."
        ),
        ["williams percent r", "wpr", "%r"]
    ),
    indicator!(
        "adx-dmi",
        tr_noop!("ADX / DMI"),
        Trend,
        false,
        tr_noop!("Trend strength (ADX) with the +DI and -DI direction lines."),
        tr_noop!(
            "ADX measures how strong a trend is, not which way: above about 25 there is a trend. +DI over -DI means the trend is up, the reverse that it is down."
        ),
        [
            "adx",
            "dmi",
            "directional movement index",
            "average directional index"
        ]
    ),
    indicator!(
        "aroon",
        tr_noop!("Aroon"),
        Trend,
        false,
        tr_noop!("How recently the highest high and lowest low happened."),
        tr_noop!(
            "Aroon Up and Aroon Down, each 0 to 100, say how many bars ago the highest high and the lowest low were. A strong Aroon Up with a weak Aroon Down is an uptrend."
        ),
        ["aroon up", "aroon down", "aroon oscillator"]
    ),
    indicator!(
        "atr",
        tr_noop!("ATR"),
        Volatility,
        false,
        tr_noop!("Average True Range: the typical bar size including gaps."),
        tr_noop!(
            "Wilder's Average True Range, in price units or as a percent of the close. It measures volatility, not direction, and is widely used to size stops and positions."
        ),
        ["average true range", "true range"]
    ),
    indicator!(
        "obv",
        tr_noop!("OBV"),
        VolumeFlow,
        false,
        tr_noop!("On-Balance Volume: a running total of signed volume."),
        tr_noop!(
            "Adds the bar's volume on an up close and subtracts it on a down close, with a moving average of the total as its signal. Rising OBV while price is flat suggests accumulation."
        ),
        ["on balance volume"]
    ),
    indicator!(
        "money-flow-index",
        tr_noop!("Money Flow Index"),
        VolumeFlow,
        false,
        tr_noop!("A volume-weighted RSI, 0 to 100."),
        tr_noop!(
            "Like RSI but built from the typical price times volume. Above 80 is overbought and below 20 oversold; a new price extreme that MFI does not confirm is a divergence. It needs volume."
        ),
        ["mfi", "volume rsi"]
    ),
    indicator!(
        "chaikin-money-flow",
        tr_noop!("Chaikin Money Flow"),
        VolumeFlow,
        false,
        tr_noop!("Buying and selling pressure over N bars, -1 to +1."),
        tr_noop!(
            "Weights each bar's volume by where it closed inside its range and sums over N bars. Above zero means closes lean toward the highs (buying pressure). It needs volume."
        ),
        ["cmf", "chaikin"]
    ),
    indicator!(
        "awesome-oscillator",
        tr_noop!("Awesome Oscillator"),
        Momentum,
        false,
        tr_noop!("Fast minus slow average of the bar midpoint."),
        tr_noop!(
            "Bill Williams' histogram: a 5-period average of the midpoint minus a 34-period one. Green bars are rising and red bars falling; crossing zero is a momentum shift."
        ),
        ["ao", "bill williams"]
    ),
    BundledIndicator {
        id: "slexo-cvd-pro",
        name: tr_noop!("CVD PRO v4 by Slexo"),
        family: Family::VolumeFlow,
        summary: tr_noop!(
            "Estimated cumulative volume delta with confidence weighting and daily reset."
        ),
        description: tr_noop!(
            "Estimates directional volume from candle OHLCV, optionally weights it by candle confidence and resets on the chosen daily boundary. Includes moving averages, confirmed divergences and a dashboard. This is an estimate, not exchange-reported buy and sell volume."
        ),
        aliases: &["cvd", "cumulative volume delta"],
        overlay: false,
        author: "Slexo",
        license: "GPL-3.0-only",
        source: include_str!("slexo-cvd-pro.pine"),
    },
    indicator!(
        "symbol-pane",
        tr_noop!("Symbol in a Pane"),
        Structure,
        false,
        tr_noop!("Another market or your own series, below the chart with its own scale."),
        tr_noop!(
            "Draws one symbol in a pane of its own: a market from any source or one of your own data series. A value appears on the bar it was known on and stands until the next one."
        ),
        [
            "compare",
            "spread",
            "custom data",
            "another symbol",
            "own pane"
        ]
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::scripts::registry::LibraryRegistry;
    use degenview_market_core::Kline;
    use degenview_pine::compiler;
    use degenview_pine::compiler::program::{InputValue, SymbolInfo};
    use degenview_pine::syntax::token::{DiagnosticSeverity, Limits};
    use std::collections::HashSet;

    fn bars(count: usize) -> Vec<Kline> {
        (0..count)
            .map(|i| {
                let t = i as f64;
                let base = 100.0 + (t * 0.17).sin() * 9.0 + (t * 0.05).cos() * 6.0 + t * 0.04;
                Kline {
                    open_time: 1_700_000_000_000 + i as i64 * 3_600_000,
                    open: base - 0.4,
                    high: base + 1.8 + (t * 0.3).sin().abs(),
                    low: base - 1.8 - (t * 0.2).cos().abs(),
                    close: base + 0.5,
                    volume: 900.0 + (t * 0.4).sin().abs() * 700.0,
                    close_time: 1_700_000_000_000 + (i as i64 + 1) * 3_600_000 - 1,
                }
            })
            .collect()
    }

    fn symbol() -> SymbolInfo {
        SymbolInfo {
            ticker: "BTCUSDT".into(),
            ticker_id: "BINANCE:BTCUSDT".into(),
            currency: "USD".into(),
            kind: "crypto".into(),
            base_currency: None,
            ..SymbolInfo::default()
        }
    }

    /// The pane and the readings the MCP server hands out (`model::rsi`) are one study: they
    /// agree on every bar, including a market that does not move at all.
    #[test]
    fn the_rsi_pane_and_the_rsi_readings_agree_on_every_bar() {
        let flat = |count: usize, from: usize| -> Vec<Kline> {
            let mut series = bars(count);
            for bar in series.iter_mut().skip(from) {
                bar.open = 100.0;
                bar.high = 100.0;
                bar.low = 100.0;
                bar.close = 100.0;
            }
            series
        };
        let cases = [
            ("moving", bars(120)),
            ("flat throughout", flat(40, 0)),
            ("flat after a move", flat(60, 30)),
            ("too short", bars(10)),
        ];
        let indicator = find("rsi").unwrap();
        for (name, series) in cases {
            let (output, failure) = crate::host::pine::run_script_checked(
                indicator.source,
                &series,
                &symbol(),
                &std::collections::HashMap::new(),
            );
            assert!(failure.is_none(), "{name}");
            let pane = &output
                .plots
                .iter()
                .find(|plot| plot.title.as_deref() == Some("RSI"))
                .expect("an RSI plot")
                .values;
            let readings = crate::model::rsi(&series, 14);
            assert_eq!(pane.len(), readings.len(), "{name}");
            for (bar, (shown, read)) in pane.iter().zip(&readings).enumerate() {
                match (shown, read) {
                    (None, None) => {}
                    (Some(shown), Some(read)) => assert!(
                        (shown - read).abs() < 1e-9,
                        "{name}, bar {bar}: the pane says {shown}, the readings {read}"
                    ),
                    other => panic!("{name}, bar {bar}: {other:?}"),
                }
            }
        }
    }

    #[test]
    fn ids_are_unique_and_script_ids_name_them() {
        let ids: HashSet<&str> = ALL.iter().map(|indicator| indicator.id).collect();
        assert_eq!(ids.len(), ALL.len());
        for indicator in &ALL {
            let script_id = script_id(indicator);
            assert_eq!(
                script_id
                    .strip_prefix(SCRIPT_ID_PREFIX)
                    .and_then(find)
                    .map(|i| i.id),
                Some(indicator.id)
            );
        }
    }

    #[test]
    fn every_indicator_compiles_with_no_diagnostics_at_all() {
        let mut problems = Vec::new();
        for indicator in &ALL {
            let program = compiler::compile(indicator.source, Limits::default(), &LibraryRegistry);
            for diagnostic in &program.diagnostics {
                problems.push(format!(
                    "{}: {:?} {}",
                    indicator.name.msgid(),
                    diagnostic.severity,
                    diagnostic.message
                ));
            }
            // Check the parsed indicator declaration, not text such as force_overlay on drawings.
            if program.declaration.overlay != indicator.overlay {
                problems.push(format!(
                    "{}: overlay flag disagrees with the script",
                    indicator.name.msgid()
                ));
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn the_bundled_obv_starts_on_the_second_bar_and_its_signal_on_the_twenty_second() {
        // `ta.obv` is na on the first bar, as on TradingView, so the 21-bar average of it needs bars 1
        // to 21 and is first real on bar 21.
        let obv = find("obv").expect("the bundled OBV");
        let (output, failure) = crate::host::pine::run_script_checked(
            obv.source,
            &bars(400),
            &symbol(),
            &std::collections::HashMap::new(),
        );
        assert!(failure.is_none(), "{failure:?}");
        let plotted: Vec<_> = output.plots.iter().map(|plot| &plot.values).collect();
        let first_value = |values: &[Option<f64>]| values.iter().position(Option::is_some);
        assert_eq!(plotted.len(), 2, "the line and its signal");
        assert_eq!(plotted[0][0], None);
        assert_eq!(first_value(plotted[0]), Some(1));
        assert_eq!(first_value(plotted[1]), Some(21));
        assert!(plotted[0][1..].iter().all(Option::is_some));
        assert!(plotted[1][21..].iter().all(Option::is_some));
        // A running sum of volume, so its figures are written short, as on TradingView.
        let declared = compiler::compile(obv.source, Limits::default(), &LibraryRegistry);
        assert_eq!(declared.declaration.format.as_deref(), Some("volume"));
    }

    #[test]
    fn bounded_oscillators_stay_inside_their_range() {
        // (indicator id, plot title, lowest, highest)
        let ranges: [(&str, &str, f64, f64); 13] = [
            ("rsi", "RSI", 0.0, 100.0),
            ("stochastic", "%K", 0.0, 100.0),
            ("stochastic", "%D", 0.0, 100.0),
            ("stochastic-rsi", "%K", 0.0, 100.0),
            ("williams-r", "%R", -100.0, 0.0),
            ("money-flow-index", "MFI", 0.0, 100.0),
            ("aroon", "Aroon Up", 0.0, 100.0),
            ("aroon", "Aroon Down", 0.0, 100.0),
            ("chaikin-money-flow", "CMF", -1.0, 1.0),
            ("adx-dmi", "ADX", 0.0, 100.0),
            ("adx-dmi", "+DI", 0.0, 100.0),
            ("adx-dmi", "-DI", 0.0, 100.0),
            ("cci", "CCI", -400.0, 400.0),
        ];
        for (id, title, low, high) in ranges {
            let indicator = find(id).unwrap();
            let (output, _) = crate::host::pine::run_script_checked(
                indicator.source,
                &bars(400),
                &symbol(),
                &std::collections::HashMap::new(),
            );
            let plot = output
                .plots
                .iter()
                .find(|plot| plot.title.as_deref() == Some(title))
                .unwrap_or_else(|| panic!("{id} has no plot {title}"));
            let values: Vec<f64> = plot.values.iter().flatten().copied().collect();
            assert!(
                values.len() > 300,
                "{id} {title}: only {} values",
                values.len()
            );
            for value in &values {
                assert!(
                    (low..=high).contains(value),
                    "{id} {title}: {value} is outside {low}..{high}"
                );
            }
            // A flat line would pass a range check and still be wrong.
            let spread = values.iter().cloned().fold(f64::MIN, f64::max)
                - values.iter().cloned().fold(f64::MAX, f64::min);
            assert!(spread > 1e-6, "{id} {title} is flat");
        }
    }

    #[test]
    fn every_indicator_runs_to_the_end_and_draws_something() {
        let mut problems = Vec::new();
        for indicator in &ALL {
            let (output, failure) = crate::host::pine::run_script_checked(
                indicator.source,
                &bars(300),
                &symbol(),
                &std::collections::HashMap::new(),
            );
            // A profile may draw entirely with drawing objects rather than plot() calls. Count
            // complete drawings, not allocated handles whose coordinates are still missing.
            let drawn = output.plots.len() + output.markers.len() + output.hlines.len();
            let has_drawings = output.boxes.iter().any(|boxed| boxed.is_complete())
                || output.lines.iter().any(|line| line.is_complete())
                || output.labels.iter().any(|label| label.is_complete());
            if drawn == 0 && !has_drawings {
                problems.push(format!("{}: draws nothing", indicator.name.msgid()));
            }
            if let Some(failure) = failure {
                let severity = if failure.severity == DiagnosticSeverity::Error {
                    "error"
                } else {
                    "diagnostic"
                };
                problems.push(format!(
                    "{}: {severity}: {}",
                    indicator.name.msgid(),
                    failure.message
                ));
            }
            // A plot that is all gaps would be a blank pane.
            for plot in &output.plots {
                // This specific EMA is disabled by default; its opt-in behavior is tested below.
                let optional_slow_ema =
                    indicator.id == "slexo-cvd-pro" && plot.title.as_deref() == Some("EMA slow");
                if !plot.values.iter().any(|value| value.is_some())
                    && !indicator.name.msgid().contains("Fractals")
                    && !optional_slow_ema
                {
                    problems.push(format!(
                        "{}: plot {:?} has no values",
                        indicator.name.msgid(),
                        plot.title
                    ));
                }
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }

    #[test]
    fn slexo_cvd_draws_candles_and_enables_its_optional_slow_ema() {
        let cvd = find("slexo-cvd-pro").expect("the bundled CVD");
        let series = bars(300);
        let (output, failure) = crate::host::pine::run_script_checked(
            cvd.source,
            &series,
            &symbol(),
            &std::collections::HashMap::new(),
        );
        assert!(failure.is_none(), "{failure:?}");
        assert_eq!(output.bar_count, series.len());
        assert!(!output.overlay);
        assert!(
            output
                .candles
                .iter()
                .any(|candles| candles.bars.iter().any(Option::is_some))
        );
        assert!(output.tables.iter().any(|table| !table.cells.is_empty()));
        let slow_ema = |output: &degenview_pine::compiler::program::VisualOutput| {
            output
                .plots
                .iter()
                .find(|plot| plot.title.as_deref() == Some("EMA slow"))
                .expect("the optional slow EMA plot")
                .values
                .iter()
                .filter(|value| value.is_some())
                .count()
        };
        assert_eq!(slow_ema(&output), 0, "hidden by default");
        let inputs =
            std::collections::HashMap::from([("showEMA200".to_owned(), InputValue::Bool(true))]);
        let (enabled, failure) =
            crate::host::pine::run_script_checked(cvd.source, &series, &symbol(), &inputs);
        assert!(failure.is_none(), "{failure:?}");
        assert_eq!(enabled.bar_count, series.len());
        assert!(slow_ema(&enabled) > 0, "draws when enabled");
    }

    #[test]
    fn slexo_svp_draws_its_profile_and_levels() {
        let svp = find("slexo-hybrid-svp").expect("the bundled SVP");
        let series = bars(300);
        let (output, failure) = crate::host::pine::run_script_checked(
            svp.source,
            &series,
            &symbol(),
            &std::collections::HashMap::new(),
        );
        assert!(failure.is_none(), "{failure:?}");
        assert_eq!(output.bar_count, series.len());
        assert!(output.overlay);
        assert!(
            output
                .boxes
                .iter()
                .filter(|boxed| boxed.is_complete())
                .count()
                > 1
        );
        assert!(
            output
                .lines
                .iter()
                .filter(|line| line.is_complete())
                .count()
                > 1
        );
    }

    /// `fill()` between two plots or two hlines: each call in a bundled script reaches the output.
    #[test]
    fn every_fill_a_bundled_script_asks_for_is_produced() {
        use degenview_pine::outputs::FillAnchors;

        let mut problems = Vec::new();
        for indicator in &ALL {
            let asked = indicator.source.matches("\nfill(").count();
            let (output, _) = crate::host::pine::run_script_checked(
                indicator.source,
                &bars(300),
                &symbol(),
                &std::collections::HashMap::new(),
            );
            let resolved = output.fills.iter().all(|fill| match fill.anchors {
                FillAnchors::Plots(a, b) => [a, b]
                    .iter()
                    .all(|id| output.plots.iter().any(|plot| plot.id == *id)),
                FillAnchors::Hlines(a, b) => [a, b]
                    .iter()
                    .all(|id| output.hlines.iter().any(|line| line.id == *id)),
            });
            // A band between two levels spans the pane, which takes a `const` colour.
            let bars_only = output
                .fills
                .iter()
                .any(|fill| matches!(fill.anchors, FillAnchors::Hlines(..)) && !fill.constant);
            if bars_only {
                problems.push(format!(
                    "{}: a level fill stops at the bars",
                    indicator.name.msgid()
                ));
            }
            if !resolved {
                problems.push(format!("{}: a fill spans nothing", indicator.name.msgid()));
            }
            if output.fills.len() != asked {
                problems.push(format!(
                    "{}: {} of {asked} fills",
                    indicator.name.msgid(),
                    output.fills.len()
                ));
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
    }
}
