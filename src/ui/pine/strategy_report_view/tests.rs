use super::*;
use crate::i18n::{Locale, with_locale};
use crate::pine_studio::drawer::fixtures::strategy;
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme::{self, AppTheme, RestoreDefaultTheme};
use eframe::egui::vec2;

fn entry(id: u64, label: &str) -> ScriptEntry {
    ScriptEntry {
        id,
        label: label.to_owned(),
    }
}

fn shown(visual: &VisualOutput, current: bool) -> Shown<'_> {
    Shown::Report {
        visual,
        coverage: None,
        daily: None,
        current,
    }
}

fn output(trades: usize) -> VisualOutput {
    VisualOutput {
        strategy: Some(strategy(trades)),
        ..Default::default()
    }
}

#[test]
fn the_choice_of_strategy_is_offered_only_when_there_is_another_to_go_to() {
    let one = [entry(1, "Cross")];
    let two = [entry(1, "Cross"), entry(2, "Cross #2")];
    let header = |strategies, selected| Header {
        market: "BTCUSDT · 1D",
        strategies,
        selected,
        has_settings: true,
    };
    assert!(!offers_choice(&header(&one, Some(1))));
    assert!(offers_choice(&header(&two, Some(2))));
    // The strategy shown is gone, or has stopped being one: the one left can be picked.
    assert!(offers_choice(&header(&one, Some(9))));
    assert!(!offers_choice(&header(&[], Some(9))));
}

/// The panel at the heights a person can leave it at, in each of its states: the header and body
/// stay inside it, and every word went through `tr!`.
#[test]
fn the_panel_fits_its_room_in_every_language() {
    const DATA: &[&str] = &["BTCUSDT", "Cross", "Division by zero"];
    let strategies = [entry(1, "Cross"), entry(2, "Cross #2")];
    let header = Header {
        market: "BTCUSDT · 1D",
        strategies: &strategies,
        selected: Some(1),
        has_settings: true,
    };
    let report = output(24);
    for (locale, pseudo) in [(Locale::ENGLISH, false), (Locale::PSEUDO, true)] {
        with_locale(locale, || {
            for size in [vec2(420.0, 160.0), vec2(1_200.0, 300.0)] {
                let bodies = [
                    shown(&report, true),
                    shown(&report, false),
                    Shown::NoBars,
                    Shown::Running,
                    Shown::Failed("Division by zero"),
                    Shown::Hidden,
                    Shown::NotStrategy,
                    Shown::Removed,
                ];
                for body in bodies {
                    let mut screen = Screen::new(size);
                    let mut last = None;
                    for _ in 0..4 {
                        last = Some(screen.run(Vec::new(), |ui| {
                            let room = ui.max_rect();
                            show(ui, &header, body);
                            let used = ui.min_rect();
                            assert!(
                                used.height() <= room.height() + 1.0
                                    && used.width() <= room.width() + 1.0,
                                "at {size:?} used {:?} of {:?}",
                                used.size(),
                                room.size()
                            );
                        }));
                    }
                    if pseudo {
                        let loose = crate::ui::trade::pseudo_text::untranslated(
                            last.as_ref().expect("a frame"),
                            DATA,
                        );
                        assert!(loose.is_empty(), "text that skipped tr!: {loose:?}");
                    }
                }
            }
        });
    }
}

/// The panel in both themes, wide and narrow, with a strategy, with two to choose from, while it
/// runs and while it is hidden.
#[test]
#[ignore = "writes pictures"]
fn gallery_of_the_strategy_report_panel() {
    if gallery_dir().is_none() {
        return;
    }
    let _restore = RestoreDefaultTheme;
    let one = [entry(1, "Cross")];
    let two = [entry(1, "Cross"), entry(2, "Cross #2")];
    let report = output(24);
    let cases: [(&str, &[ScriptEntry], Shown); 6] = [
        ("one", &one, shown(&report, true)),
        ("two", &two, shown(&report, true)),
        ("replaced", &one, shown(&report, false)),
        (
            "failed",
            &one,
            Shown::Failed(
                "Cannot call 'ta.ema' with argument 'length'='-1': it must be above zero.",
            ),
        ),
        ("running", &one, Shown::Running),
        ("hidden", &one, Shown::Hidden),
    ];
    for (theme_name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        for (state, strategies, body) in cases {
            for (size_name, size) in [
                ("wide", vec2(1_400.0, 300.0)),
                ("narrow", vec2(480.0, 420.0)),
            ] {
                let header = Header {
                    market: "BTCUSDT · 1D",
                    strategies,
                    selected: Some(1),
                    has_settings: true,
                };
                let mut screen = Screen::new(size);
                theme::apply(&screen.ctx, app_theme);
                let mut last = None;
                for _ in 0..4 {
                    last = Some(screen.run(Vec::new(), |ui| {
                        ui.painter()
                            .rect_filled(ui.max_rect(), 0.0, theme::background());
                        show(ui, &header, body);
                    }));
                }
                screen.save(
                    &format!("strategy-report-panel-{state}-{size_name}-{theme_name}"),
                    last.expect("a frame"),
                );
            }
        }
    }
}
