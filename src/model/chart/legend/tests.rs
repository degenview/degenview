use super::*;
use crate::model::IndicatorConfig;
use crate::pine::compiler;
use crate::pine::syntax::token::Limits;
use crate::store::scripts::registry::LibraryRegistry;

fn schema(source: &str) -> InputSchema {
    compiler::compile(source, Limits::default(), &LibraryRegistry).input_schema
}

fn candle(close: f64, volume: f64) -> Kline {
    Kline {
        open_time: 0,
        close_time: 59_999,
        open: 100.0,
        high: 110.0,
        low: 90.0,
        close,
        volume,
    }
}

#[test]
fn inputs_are_listed_as_declared_but_bools_and_colors_only_when_asked() {
    let schema = schema(
        r#"//@version=6
indicator("T")
length = input.int(14, "Length")
source = input.source(close, "Source")
filled = input.bool(true, "Filled")
tint = input.color(color.red, "Tint")
shown = input.bool(true, "Shown", display = display.status_line)
quiet = input.int(3, "Quiet", display = display.none)
note = input.string("", "Note")
plot(close)
"#,
    );
    assert_eq!(inputs_text(&schema, &HashMap::new()), "14 close true");
    let stored = HashMap::from([("length".to_owned(), InputValue::Int(9))]);
    assert_eq!(inputs_text(&schema, &stored), "9 close true");
}

#[test]
fn a_declared_format_wins_over_the_inherited_one() {
    let inherited = PriceFormat::AUTO;
    let text =
        |format, precision, value| ValueFormat::declared(format, precision, inherited).text(value);
    assert_eq!(text(None, Some(4), Some(-1.5)), "-1.5000");
    assert_eq!(text(Some("volume"), None, Some(5_600_000.0)), "5.6M");
    assert_eq!(text(Some("percent"), None, Some(12.345)), "12.35%");
    assert_eq!(text(None, None, Some(-0.25)), inherited.format(-0.25));
    assert_eq!(text(None, None, None), NO_VALUE);
    assert_eq!(text(None, Some(2), Some(f64::NAN)), NO_VALUE);
}

#[test]
fn the_format_a_compiled_declaration_holds_is_understood() {
    let written = |format: &str, value: f64| {
        let source = format!("//@version=6\nindicator(\"T\", format = {format})\nplot(close)\n");
        let declared = compiler::compile(&source, Limits::default(), &LibraryRegistry).declaration;
        let format = declared.format.as_deref();
        ValueFormat::declared(format, declared.precision, PriceFormat::AUTO).text(Some(value))
    };
    assert_eq!(written("format.percent", 12.345), "12.35%");
    assert_eq!(written("format.volume", 5_600_000.0), "5.6M");
}

#[test]
fn a_built_in_reads_the_bar_it_is_asked_for() {
    let config = IndicatorConfig {
        show_ema: true,
        show_volume: true,
        ema_period: 9,
        ..IndicatorConfig::default()
    };
    let series = IndicatorSeries {
        ema: vec![None, Some(101.5)],
        ..IndicatorSeries::default()
    };
    let price = PriceFormat::AUTO;
    let ema = |index| built_in_row(BuiltIn::Ema, &config, &series, index, None, price);
    assert_eq!(ema(Some(1)).inputs, "9 close");
    assert_eq!(ema(Some(1)).values[0].text, price.format(101.5));
    assert_eq!(ema(Some(0)).values[0].text, NO_VALUE);

    let bar = candle(95.0, 1_500.0);
    let volume = built_in_row(
        BuiltIn::Volume,
        &config,
        &series,
        Some(1),
        Some((&bar, false)),
        price,
    );
    assert_eq!(
        volume.values,
        [Value {
            text: "1.5K".to_owned(),
            ink: Ink::Down
        }]
    );
}

#[test]
fn a_hidden_built_in_keeps_its_row_without_values() {
    let mut config = IndicatorConfig {
        show_ema: true,
        ..IndicatorConfig::default()
    };
    BuiltIn::Ema.toggle_visible(&mut config);
    let row = built_in_row(
        BuiltIn::Ema,
        &config,
        &IndicatorSeries::default(),
        Some(0),
        None,
        PriceFormat::AUTO,
    );
    assert!(!row.visible && row.values.is_empty());
}

#[test]
fn a_scripts_values_follow_the_bar_and_a_hidden_plot_is_left_out() {
    use crate::pine::outputs::{DISPLAY_ALL, DISPLAY_PANE, PlotOutput, PlotStyle};
    let plot = |id, values: Vec<Option<f64>>, display| PlotOutput {
        id,
        title: None,
        values,
        color: 0xff00_00ff,
        line_width: 1,
        style: PlotStyle::Line,
        colors: Vec::new(),
        display,
        hist_base: 0.0,
        offset: 0,
        force_overlay: false,
    };
    let output = VisualOutput {
        plots: vec![
            plot(0, vec![Some(1.0), Some(2.0)], DISPLAY_ALL),
            plot(1, vec![Some(3.0), Some(4.0)], DISPLAY_PANE),
        ],
        ..VisualOutput::default()
    };
    let at = |index| script_values(&output, 2, index, ValueFormat::Fixed(0));
    assert_eq!(at(0).len(), 1);
    assert_eq!(at(0)[0].text, "1");
    assert_eq!(at(1)[0].text, "2");
}
