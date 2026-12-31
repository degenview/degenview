//! The indicators of one value per bar on prediction markets, over lines the providers served on
//! 2026-12-31.

use super::canvas_tests::Harness;
use super::*;
use crate::model::BuiltIn;
use crate::model::chart::canvas::ChartCanvas;

/// Kalshi, "Fed funds rate after Jan 2027 meeting?", "Above 0.50%", by day: a jump to near certain.
const ABOVE_HALF_A_PERCENT: [(i64, f64); 40] = [
    (1778040000, 0.86),
    (1778126400, 0.97),
    (1778212800, 0.97),
    (1778299200, 0.97),
    (1778385600, 0.97),
    (1778472000, 0.97),
    (1778558400, 0.97),
    (1778644800, 0.97),
    (1778731200, 0.97),
    (1778817600, 0.97),
    (1778904000, 0.97),
    (1778990400, 0.97),
    (1779076800, 0.99),
    (1779163200, 0.99),
    (1779249600, 0.99),
    (1779336000, 0.99),
    (1779422400, 0.99),
    (1779508800, 0.97),
    (1779595200, 0.98),
    (1779681600, 0.68),
    (1779768000, 0.68),
    (1779854400, 0.68),
    (1779940800, 0.68),
    (1780027200, 0.68),
    (1780113600, 0.68),
    (1780200000, 0.68),
    (1780286400, 0.68),
    (1780372800, 0.68),
    (1780459200, 0.8),
    (1780545600, 0.8),
    (1780718400, 0.8),
    (1780891200, 0.8),
    (1781496000, 0.8),
    (1781582400, 0.8),
    (1781841600, 0.8),
    (1781928000, 0.98),
    (1782014400, 0.98),
    (1782100800, 0.81),
    (1782187200, 0.81),
    (1782273600, 0.99),
];

/// Polymarket, "Fed Decision in January?", "No change", by day; its last point is stamped when it was asked.
const NO_CHANGE: [(i64, f64); 40] = [
    (1795219200, 0.445),
    (1795305600, 0.485),
    (1795392000, 0.455),
    (1795478400, 0.435),
    (1795564800, 0.445),
    (1795651200, 0.445),
    (1795737600, 0.425),
    (1795824000, 0.425),
    (1795910400, 0.425),
    (1795996800, 0.415),
    (1796083200, 0.425),
    (1796169600, 0.385),
    (1796256000, 0.345),
    (1796342400, 0.365),
    (1796428800, 0.425),
    (1796515200, 0.405),
    (1796601600, 0.405),
    (1796688000, 0.415),
    (1796774400, 0.435),
    (1796860800, 0.305),
    (1796947200, 0.335),
    (1797033600, 0.235),
    (1797120000, 0.235),
    (1797206400, 0.205),
    (1797292800, 0.185),
    (1797379200, 0.195),
    (1797465600, 0.205),
    (1797552000, 0.165),
    (1797638400, 0.155),
    (1797724800, 0.145),
    (1797811200, 0.135),
    (1797897600, 0.14),
    (1797984000, 0.15),
    (1798070400, 0.115),
    (1798156800, 0.105),
    (1798329600, 0.1),
    (1798416000, 0.085),
    (1798502400, 0.105),
    (1798588800, 0.115),
    (1798742001, 0.085),
];

/// The same event's "25 bps increase", which leads it.
const INCREASE: [(i64, f64); 40] = [
    (1795219200, 0.515),
    (1795305600, 0.475),
    (1795392000, 0.515),
    (1795478400, 0.545),
    (1795564800, 0.525),
    (1795651200, 0.535),
    (1795737600, 0.535),
    (1795824000, 0.535),
    (1795910400, 0.535),
    (1795996800, 0.535),
    (1796083200, 0.535),
    (1796169600, 0.575),
    (1796256000, 0.615),
    (1796342400, 0.595),
    (1796428800, 0.545),
    (1796515200, 0.535),
    (1796601600, 0.535),
    (1796688000, 0.535),
    (1796774400, 0.515),
    (1796860800, 0.675),
    (1796947200, 0.645),
    (1797033600, 0.745),
    (1797120000, 0.745),
    (1797206400, 0.775),
    (1797292800, 0.785),
    (1797379200, 0.785),
    (1797465600, 0.785),
    (1797552000, 0.825),
    (1797638400, 0.825),
    (1797724800, 0.825),
    (1797811200, 0.845),
    (1797897600, 0.855),
    (1797984000, 0.85),
    (1798070400, 0.875),
    (1798156800, 0.885),
    (1798329600, 0.895),
    (1798416000, 0.895),
    (1798502400, 0.885),
    (1798588800, 0.875),
    (1798742001, 0.905),
];

fn line(points: &[(i64, f64)]) -> Vec<Kline> {
    points
        .iter()
        .map(|(seconds, price)| Kline {
            open_time: seconds * 1000,
            close_time: seconds * 1000,
            open: *price,
            high: *price,
            low: *price,
            close: *price,
            volume: 0.0,
        })
        .collect()
}

fn chart(source: DataSource, points: &[(i64, f64)]) -> Harness {
    let mut harness = Harness::new(ChartCanvas::default());
    harness.source = source;
    harness.card.set_timeframe(Timeframe::DAY_1);
    harness.candles = line(points);
    harness
}

/// Two deviations over a jump to 99% is 116%: the bands may leave the plot, but the axis stays
/// where the probability put it.
#[test]
fn bands_past_certain_do_not_stretch_the_scale() {
    let mut harness = chart(DataSource::Kalshi, &ABOVE_HALF_A_PERCENT);
    harness.draw();
    let alone = harness.card.probe.expect("a frame was drawn");
    BuiltIn::Bollinger.set_applied(&mut harness.indicators, true);
    BuiltIn::Ema.set_applied(&mut harness.indicators, true);
    let (drawn, _) = harness.draw();
    assert!(drawn.texts.iter().any(|(_, text, _)| text == "EMA"));
    let with = harness.card.probe.expect("a frame was drawn");
    assert_eq!((with.minimum, with.maximum), (alone.minimum, alone.maximum));

    let series = IndicatorSeries::compute(&harness.candles, &harness.indicators);
    let highest = series.bollinger.expect("on").upper.into_iter().flatten();
    assert!(highest.fold(0.0, f64::max) > 1.0, "or this tests nothing");
}

/// On a chart of several choices the average is of the choice the price tag and the values line
/// read, not of the one that leads now.
#[test]
fn an_average_follows_the_choice_the_chart_is_priced_by() {
    let mut harness = chart(DataSource::Polymarket, &NO_CHANGE);
    let choice = |label: &str, points: &[(i64, f64)]| SeriesLine {
        label: label.to_owned(),
        color: Color32::GOLD,
        candles: line(points),
    };
    harness.card.set_series(vec![
        choice("No change", &NO_CHANGE),
        choice("25 bps increase", &INCREASE),
    ]);
    BuiltIn::Ema.set_applied(&mut harness.indicators, true);
    let (drawn, _) = harness.draw();
    let texts: Vec<String> = drawn.texts.into_iter().map(|(_, text, _)| text).collect();
    let written = |harness: &Harness, points: &[(i64, f64)]| {
        let average = crate::model::ema(&line(points), harness.indicators.ema_period);
        let last = average.last().copied().flatten().expect("a warm average");
        harness.card.price_format().format(last)
    };
    assert!(texts.contains(&written(&harness, &NO_CHANGE)), "{texts:?}");
    assert!(!texts.contains(&written(&harness, &INCREASE)), "{texts:?}");
}
