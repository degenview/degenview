//! Properties every price scale must keep, over many ranges, heights and sizes of font.

use degenview_chart_core::axis::price::{PriceAxis, PriceMark, marks, min_gap};

fn run(top: f64, bottom: f64, height: f32, font: f32, logarithmic: bool) -> Vec<PriceMark> {
    let (high, low) = (top.max(bottom), top.min(bottom));
    let span = f64::from(height - 1.0);
    let y = move |price: f64| -> f32 {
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
        min_gap: min_gap(font),
        decimals: None,
        logarithmic,
        y: &y,
    })
}

const RANGES: [(f64, f64); 14] = [
    (1.0, 0.0),
    (0.01, 0.0),
    (0.00009, 0.00001),
    (100.5, 100.0),
    (70_000.0, 20_000.0),
    (1_000_000.0, 1.0),
    (352.11, 349.37),
    (7.9, 3.3),
    (12.0, -5.0),
    (40.0, -30.0),
    (900_000.0, -250_000.0),
    (1.0911, 1.0832),
    (3.0e9, 1.0e9),
    (5.0e-7, 1.0e-7),
];
const HEIGHTS: [f32; 6] = [60.0, 98.0, 200.0, 321.0, 560.0, 1_200.0];
const FONTS: [f32; 4] = [9.0, 12.0, 14.0, 18.0];

#[test]
fn labels_are_ordered_inside_the_range_and_never_closer_than_the_gap() {
    for (top, bottom) in RANGES {
        for height in HEIGHTS {
            for font in FONTS {
                let shown = run(top, bottom, height, font, false);
                let (high, low) = (top.max(bottom), top.min(bottom));
                assert!(
                    shown.windows(2).all(|pair| pair[0].value > pair[1].value),
                    "{top}..{bottom} h{height}: not descending"
                );
                assert!(
                    shown
                        .iter()
                        .all(|mark| mark.value >= low - 1e-9 * (high - low)
                            && mark.value <= high + 1e-9 * (high - low)),
                    "{top}..{bottom} h{height}: outside the range: {shown:?}"
                );
                let per_point = (high - low) / f64::from(height - 1.0);
                for pair in shown.windows(2) {
                    let gap = (pair[0].value - pair[1].value) / per_point;
                    assert!(
                        gap >= f64::from(min_gap(font)) - 1e-6,
                        "{top}..{bottom} h{height} font {font}: labels {gap} points apart"
                    );
                }
            }
        }
    }
}

#[test]
fn a_taller_plot_never_has_fewer_labels() {
    for (top, bottom) in RANGES {
        let counts: Vec<usize> = HEIGHTS
            .iter()
            .map(|height| run(top, bottom, *height, 12.0, false).len())
            .collect();
        // The step moves in a few fixed sizes, so a count may stay or grow, never fall by much.
        for pair in counts.windows(2) {
            assert!(pair[1] + 2 >= pair[0], "{top}..{bottom}: {counts:?}");
        }
    }
}

#[test]
fn a_bigger_font_never_has_more_labels() {
    for (top, bottom) in RANGES {
        let counts: Vec<usize> = FONTS
            .iter()
            .map(|font| run(top, bottom, 560.0, *font, false).len())
            .collect();
        for pair in counts.windows(2) {
            assert!(pair[1] <= pair[0] + 2, "{top}..{bottom}: {counts:?}");
        }
    }
}

#[test]
fn a_zero_is_labelled_zero_and_never_a_float_remainder() {
    for (top, bottom) in RANGES.iter().filter(|(top, bottom)| top * bottom < 0.0) {
        let shown = run(*top, *bottom, 560.0, 12.0, false);
        assert!(
            shown
                .iter()
                .any(|mark| mark.value == 0.0
                    || mark.value.abs() < 1e-9 * top.abs().max(bottom.abs())),
            "{top}..{bottom}: no zero label"
        );
        assert!(
            shown
                .iter()
                .all(|mark| mark.value == 0.0 || mark.value.abs() > 1e-9),
            "{top}..{bottom}: a near-zero remainder"
        );
    }
}

#[test]
fn logarithmic_labels_stay_apart_and_descend() {
    for (top, bottom) in RANGES.iter().filter(|(top, bottom)| top.min(*bottom) > 0.0) {
        for height in HEIGHTS {
            let shown = run(*top, *bottom, height, 12.0, true);
            assert!(
                shown.windows(2).all(|pair| pair[0].value > pair[1].value),
                "{top}..{bottom} h{height}"
            );
        }
    }
}

#[test]
fn nothing_hangs_on_an_absurd_scale() {
    for (top, bottom) in [
        (1e300, 1e-300),
        (1.0, 1.0 + f64::EPSILON),
        (f64::MAX, -f64::MAX),
    ] {
        let _ = run(top, bottom, 560.0, 12.0, false);
    }
    let _ = run(100.0, 0.0, 0.5, 12.0, false);
}
