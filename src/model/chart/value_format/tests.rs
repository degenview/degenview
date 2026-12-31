use super::*;
use crate::store::scripts::registry::LibraryRegistry;
use degenview_pine::compiler;
use degenview_pine::syntax::token::Limits;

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

/// What TradingView writes on a pane's scale: `0.00%`, `125 K`, and `precision` ignored for a
/// volume (2026-12-04).
#[test]
fn a_scale_label_follows_the_declared_format() {
    let tick = |format, precision, value, step| {
        ValueFormat::declared(format, precision, PriceFormat::AUTO).tick(value, step)
    };
    assert_eq!(tick(Some("percent"), None, 0.0, 10.0), "0.00%");
    assert_eq!(tick(Some("percent"), Some(0), -10.0, 10.0), "-10%");
    assert_eq!(tick(Some("volume"), Some(4), 125_000.0, 25_000.0), "125K");
    assert_eq!(tick(Some("volume"), None, f64::NAN, 1.0), NO_VALUE);
    assert_eq!(tick(None, Some(3), 40.0, 20.0), "40.000");
    assert_eq!(
        tick(None, None, 40.0, 20.0),
        PriceFormat::AUTO.format_tick(40.0, 20.0)
    );
}
