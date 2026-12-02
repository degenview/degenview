use super::*;

/// What a plot `height` points tall labels between `top` and `bottom`, bold ones starred.
fn labels(top: f64, bottom: f64, height: f32, decimals: Option<u32>, logarithmic: bool) -> String {
    let y = move |price: f64| -> f32 {
        let (high, low) = (top.max(bottom), top.min(bottom));
        // The plot spans `height - 1` points from the top price to the bottom one.
        let span = f64::from(height - 1.0);
        if logarithmic {
            (span * (high.ln() - price.ln()) / (high.ln() - low.ln())) as f32
        } else {
            (span * (high - price) / (high - low)) as f32
        }
    };
    marks(&PriceAxis {
        top,
        bottom,
        height,
        min_gap: min_gap(12.0),
        decimals,
        logarithmic,
        y: &y,
    })
    .iter()
    .map(|mark| format!("{}{}", number(mark.value), if mark.bold { "*" } else { "" }))
    .collect::<Vec<_>>()
    .join(" ")
}

/// A price without the float's noise, as short as it can be written.
fn number(value: f64) -> String {
    let text = format!("{value:.9}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" || text.is_empty() {
        "0".to_owned()
    } else {
        text.to_owned()
    }
}

#[test]
fn the_gap_between_two_labels_is_two_and_a_half_font_sizes() {
    assert_eq!(min_gap(12.0), 30.0);
    assert_eq!(min_gap(11.0), 28.0);
}

/// The prices TradingView labelled on a 560 point plot, each range read back from the chart
/// (2026-12-02): the first and last price of the plot, then the labels with the bold ones starred.
const TRADINGVIEW: &[(f64, f64, &str)] = &[
    (
        1.0002182453077262,
        -0.00017459624618072767,
        "1* 0.9 0.8 0.7 0.6 0.5* 0.4 0.3 0.2 0.1 0*",
    ),
    (
        0.010002182453077262,
        -0.0000017459624618072376,
        "0.01* 0.009 0.008 0.007 0.006 0.005* 0.004 0.003 0.002 0.001 0*",
    ),
    (
        100.50010912265387,
        99.99991270187692,
        "100.5* 100.45 100.4 100.35 100.3 100.25 100.2 100.15 100.1 100.05 100*",
    ),
    (
        70010.9122653863,
        19991.270187690963,
        "68000 64000 60000 56000 52000 48000 44000 40000 36000 32000 28000 24000 20000",
    ),
    (
        1000218.2450894808,
        -173.59607158447034,
        "1000000* 900000 800000 700000 600000 500000* 400000 300000 200000 100000 0*",
    ),
    (
        352.1105979921432,
        349.36952160628545,
        "352 351.8 351.6 351.4 351.2 351 350.8 350.6 350.4 350.2 350* 349.8 349.6 349.4",
    ),
    (
        7.901003928415541,
        3.2991968572675683,
        "7.5 7 6.5 6 5.5 5* 4.5 4 3.5",
    ),
    (
        7.001527717154083,
        -0.001222173723265052,
        "7 6.5 6 5.5 5* 4.5 4 3.5 3 2.5 2 1.5 1 0.5 0*",
    ),
    (
        12.003710170231344,
        -5.002968136185072,
        "12 11 10* 9 8 7 6 5* 4 3 2 1 0* -1 -2 -3 -4 -5*",
    ),
    (
        13.000218245307726,
        11.99982540375382,
        "13* 12.9 12.8 12.7 12.6 12.5* 12.4 12.3 12.2 12.1 12*",
    ),
];

/// Binance BTCUSDT, quoted to two decimals, on a plot 321 points high, read back the same way
/// (2026-12-02): the first and last price of the plot, then the labels.
const TRADINGVIEW_BTC: &[(f64, f64, &str)] = &[
    (
        13014.873007398368,
        -26011.898405918695,
        "12000 8000 4000 0* -4000 -8000 -12000 -16000 -20000 -24000",
    ),
    (
        112051.86484631227,
        -24041.491877049808,
        "100000 80000 60000 40000 20000 0* -20000",
    ),
    (
        12006.483105789033,
        -5005.1864846312255,
        "12000 10000 8000 6000 4000 2000 0* -2000 -4000",
    ),
    (
        40.02669514148426,
        -30.021356113187398,
        "40 30 20 10 0* -10 -20 -30",
    ),
    (
        1.0007627183281218,
        -1.0006101746624971,
        "1 0.8 0.6 0.4 0.2 0* -0.2 -0.4 -0.6 -0.8 -1",
    ),
    (
        0.30030508733124855,
        -0.5002440698649988,
        "0.3 0.2 0.1 0* -0.1 -0.2 -0.3 -0.4 -0.5*",
    ),
    (
        900438.56303867,
        -250350.85043093585,
        "800000 600000 400000 200000 0 -200000",
    ),
];

#[test]
fn a_scale_through_zero_is_labelled_and_bolded_as_tradingview_does() {
    let mut wrong = Vec::new();
    for (top, bottom, expected) in TRADINGVIEW_BTC {
        let got = labels(*top, *bottom, 321.0, None, false);
        if got != *expected {
            wrong.push(format!(
                "{top} to {bottom}\n  ours {got}\n  tv   {expected}"
            ));
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

#[test]
fn the_labels_and_the_bold_ones_are_those_tradingview_draws() {
    for (top, bottom, expected) in TRADINGVIEW {
        assert_eq!(
            labels(*top, *bottom, 560.0, None, false),
            *expected,
            "{top} to {bottom}"
        );
    }
}

#[test]
fn the_decimal_ladder_has_no_quarters() {
    // 4.6 over 560 points at 30 points a label: 0.25 would fit, and TradingView goes to 0.5.
    assert!(!labels(7.9, 3.3, 560.0, None, false).contains(".25"));
}

#[test]
fn a_fixed_number_of_decimals_is_the_finest_step() {
    // Two decimals: no step under 0.01, however small the range.
    let text = labels(100.002, 100.0, 560.0, Some(2), false);
    assert!(text.split(' ').count() <= 2, "{text}");
}

#[test]
fn a_short_plot_has_few_labels_and_none_bold() {
    // An indicator pane 98 points tall holds two or three, and the round ones need seven.
    let text = labels(205.0, -5.0, 98.0, None, false);
    assert!(
        text.split(' ').count() <= 3 && !text.contains('*'),
        "{text}"
    );
}

#[test]
fn a_percentage_scale_makes_the_whole_percents_bold() {
    let text = labels(2.6, -2.1, 560.0, Some(2), false);
    assert_eq!(text, "2.5 2* 1.5 1* 0.5 0* -0.5 -1* -1.5 -2*", "{text}");
}

#[test]
fn a_logarithmic_scale_crowds_its_labels_toward_the_low_prices() {
    let text = labels(100_000.0, 1.0, 560.0, None, true);
    let prices: Vec<f64> = text
        .split(' ')
        .map(|label| label.trim_end_matches('*').parse().unwrap())
        .collect();
    assert!(prices.len() >= 10, "{text}");
    let gaps: Vec<f64> = prices.windows(2).map(|pair| pair[0] - pair[1]).collect();
    assert!(gaps.windows(2).all(|pair| pair[0] >= pair[1]), "{text}");
}

#[test]
fn a_degenerate_scale_has_no_labels() {
    assert!(labels(5.0, 5.0, 560.0, None, false).is_empty());
    assert!(labels(f64::NAN, 5.0, 560.0, None, false).is_empty());
    assert!(labels(5.0, 1.0, 0.0, None, false).is_empty());
}

#[test]
fn bold_is_as_uneven_as_tradingviews_when_a_step_is_wide() {
    // TradingView reads the round labels on a grid made from the step itself, so on a wide step it
    // rounds: only the roundest labels are bold, and not every multiple of 10,000.
    let text = labels(112_000.0, 34_000.0, 985.0, None, false);
    assert!(
        text.contains("100000*") && text.contains("50000*"),
        "{text}"
    );
    assert!(!text.contains("97500*"), "{text}");
}
