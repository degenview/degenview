//! The fundamentals views in every language and the pseudo-locale (40% longer than English), at
//! the smallest sizes they are given: nothing cut short, and nothing that skipped `tr!`.

use crate::i18n::{Locale, with_locale};
use crate::ui::fundamentals::event_popover;
use crate::ui::fundamentals::financials::{self, FinancialsState, Page, Place};
use crate::ui::fundamentals::sample::snapshot;
use crate::ui::fundamentals::summary::{self, SummaryState};
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme;
use degenview_fundamentals::{Day, Snapshot};
use eframe::egui::{self, vec2};

fn today() -> Day {
    "2026-02-02".parse().expect("a date")
}

/// Texts painted past the right edge of what clips them, so cut without an ellipsis.
fn clipped(output: &egui::FullOutput) -> Vec<String> {
    output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) => {
                let right = text.pos.x + text.galley.rect.right();
                let seen = clipped.clip_rect.contains(egui::pos2(
                    text.pos.x + text.galley.rect.left() + 1.0,
                    text.pos.y + 2.0,
                ));
                (seen && right > clipped.clip_rect.right() + 1.0)
                    .then(|| text.galley.text().to_owned())
            }
            _ => None,
        })
        .collect()
}

struct Findings(Vec<String>);

impl Findings {
    fn check(&mut self, place: &str, locale: Locale, output: &egui::FullOutput) {
        let tag = locale.tag();
        for text in Screen::truncated_text(output) {
            self.0.push(format!("{tag} {place}: cut {text:?}"));
        }
        for text in clipped(output) {
            self.0.push(format!("{tag} {place}: clipped {text:?}"));
        }
    }
}

fn draw(screen: &mut Screen, mut body: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    let mut frame = |screen: &mut Screen| {
        screen.run(Vec::new(), |ui| {
            egui::Frame::new()
                .fill(theme::chrome())
                .show(ui, |ui| body(ui));
        })
    };
    for _ in 0..3 {
        frame(screen);
    }
    frame(screen)
}

/// The sidebar's summary at the narrowest a sidebar is.
fn summary_frame(screen: &mut Screen, snapshot: &Snapshot) -> egui::FullOutput {
    let mut state = SummaryState::default();
    let input = summary::Input {
        snapshot,
        price: Some((232.5, "USD")),
        today: today(),
    };
    draw(screen, |ui| {
        summary::show(ui, &mut state, &input);
    })
}

#[test]
fn nothing_is_cut_short_in_any_language_at_the_smallest_sizes() {
    let mut found = Findings(Vec::new());
    let data = snapshot();
    for locale in Locale::all() {
        with_locale(locale, || {
            let mut screen = Screen::new(vec2(274.0, 1600.0));
            let output = summary_frame(&mut screen, &data);
            found.check("sidebar", locale, &output);
            if gallery_dir().is_some() {
                screen.save(&format!("fundamentals-sidebar-{}", locale.tag()), output);
            }

            for page in [
                Page::Overview,
                Page::Statements,
                Page::Statistics,
                Page::Earnings,
                Page::Dividends,
                Page::Filings,
            ] {
                let mut screen = Screen::new(vec2(financials::MIN_WIDTH, 480.0));
                let mut state = FinancialsState::default();
                state.go(Place::page(page));
                let input = financials::Input {
                    symbol: "AAPL",
                    snapshot: &data,
                    price: Some((232.5, "USD")),
                    today: today(),
                };
                let output = draw(&mut screen, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::same(20))
                        .show(ui, |ui| financials::show(ui, &mut state, &input));
                });
                found.check(&format!("{page:?}"), locale, &output);
                if gallery_dir().is_some() {
                    screen.save(&format!("fundamentals-{page:?}-{}", locale.tag()), output);
                }
            }

            let actions = data.actions.data.as_ref().map(|d| &*d.value);
            let company = data.filings.data.as_ref().map(|d| &*d.value);
            let results = company.map_or_else(Vec::new, |company| company.results());
            let known = event_popover::Known {
                symbol: "AAPL",
                actions,
                company,
                results: &results,
            };
            use crate::model::chart::events::{EventKind, EventRef};
            for (kind, day) in [
                (EventKind::Dividend, "2025-11-10"),
                (EventKind::Earnings, "2026-01-29"),
            ] {
                let events = [EventRef {
                    kind,
                    day: day.parse().expect("a date"),
                    public_ms: None,
                    index: 0,
                }];
                let width = event_popover::WIDTH;
                let mut screen = Screen::new(vec2(width, 520.0));
                let output = draw(&mut screen, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin::same(event_popover::PADDING))
                        .show(ui, |ui| {
                            ui.set_width(width - 2.0 * f32::from(event_popover::PADDING));
                            event_popover::body(ui, &known, &events, today(), true);
                        });
                });
                found.check(&format!("popover-{kind:?}"), locale, &output);
                if gallery_dir().is_some() {
                    screen.save(&format!("popover-{kind:?}-{}", locale.tag()), output);
                }
            }

            let mut screen = Screen::new(vec2(560.0, 600.0));
            let mut state = crate::ui::settings::sec_edgar::SecEdgarState::default();
            let output = draw(&mut screen, |ui| {
                crate::ui::settings::sec_edgar::body(ui, &mut state, "");
            });
            found.check("settings", locale, &output);
        });
    }
    assert!(found.0.is_empty(), "{:#?}", found.0);
}
