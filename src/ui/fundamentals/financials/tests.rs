use super::*;
use crate::ui::fundamentals::sample::snapshot;
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme::{AppTheme, apply};
use eframe::egui::{self, vec2};

fn day(text: &str) -> Day {
    text.parse().expect(text)
}

fn draw(screen: &mut Screen, state: &mut FinancialsState) -> egui::FullOutput {
    draw_of(screen, state, &snapshot())
}

fn draw_of(
    screen: &mut Screen,
    state: &mut FinancialsState,
    snapshot: &degenview_fundamentals::Snapshot,
) -> egui::FullOutput {
    let input = Input {
        symbol: "AAPL",
        snapshot,
        price: Some((232.5, "USD")),
        today: day("2026-02-02"),
    };
    let mut frame = |screen: &mut Screen| {
        screen.run(Vec::new(), |ui| {
            egui::Frame::new()
                .fill(theme::chrome())
                .inner_margin(egui::Margin::same(20))
                .show(ui, |ui| show(ui, state, &input));
        })
    };
    for _ in 0..3 {
        frame(screen);
    }
    frame(screen)
}

fn words(page: Page) -> (Vec<String>, egui::FullOutput) {
    let mut screen = Screen::new(vec2(920.0, 700.0));
    let mut state = FinancialsState {
        page,
        ..FinancialsState::default()
    };
    let output = draw(&mut screen, &mut state);
    (Screen::words(&output), output)
}

fn assert_says(page: Page, expected: &[&str]) {
    let (words, _) = words(page);
    for word in expected {
        assert!(words.iter().any(|found| found == word), "{page:?}: {word}");
    }
}

#[test]
fn a_statement_shows_the_company_its_metrics_and_only_reported_periods() {
    let (found, output) = words(Page::Statements);
    let has = |text: &str| found.iter().any(|word| word == text);
    // The year is written twice: under the chart, then over the table.
    let on_screen: Vec<bool> = output
        .shapes
        .iter()
        .filter_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == "2025" => Some(
                clipped
                    .clip_rect
                    .contains(text.pos + text.galley.size() / 2.0),
            ),
            _ => None,
        })
        .collect();
    assert_eq!(
        on_screen,
        [true, true],
        "the newest year's column is on screen"
    );
    for word in [
        "Apple Inc.",
        "AAPL · Electronic Computers",
        "Total revenue",
        "Gross profit",
        "Net income",
        "Figures in USD",
        "Annual",
    ] {
        assert!(has(word), "{word}");
    }
    assert!(!has("Quarterly"), "only annual figures were reported");
    assert!(!has("Income taxes"), "no figures, no row");
}

#[test]
fn the_overview_values_what_it_can_and_says_why_not_for_the_rest() {
    assert_says(
        Page::Overview,
        &[
            "Valuation",
            "Market capitalization",
            // No share count was reported.
            "Share count unknown",
            "Dividend yield",
            "0.45%",
            "Announced",
            "Jan 29, 2026",
        ],
    );
}

#[test]
fn earnings_and_dividends_list_what_happened() {
    assert_says(
        Page::Earnings,
        &["Jan 29, 2026", "Announcement", "Reported", "10-K"],
    );
    assert_says(
        Page::Dividends,
        &["1.04", "Quarterly", "Cash dividend", "Nov 10, 2025"],
    );
    assert_says(Page::Statistics, &["Gross margin", "Net margin"]);
}

/// Pictures to look at; written when `DEGENVIEW_GALLERY_DIR` is set.
#[test]
fn the_pages_draw_in_both_themes() {
    let _theme = crate::ui::theme::RestoreDefaultTheme;
    for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        for page in Page::ALL {
            let mut screen = Screen::new(vec2(920.0, 700.0));
            apply(&screen.ctx, app_theme);
            let mut state = FinancialsState {
                page,
                ..FinancialsState::default()
            };
            let output = draw(&mut screen, &mut state);
            if gallery_dir().is_some() {
                screen.save(&format!("financials-{page:?}-{name}"), output);
            }
        }
    }
}

#[test]
fn a_filing_description_that_only_names_the_form_is_not_repeated() {
    use super::filings::description;
    assert_eq!(description("10-Q", "10-Q"), None);
    assert_eq!(description("FORM 8-K", "8-K"), None);
    assert_eq!(description("Form 10-K ", "10-K"), None);
    assert_eq!(description("", "8-K"), None);
    assert_eq!(description("ANNUAL REPORT", "10-K"), Some("ANNUAL REPORT"));
    assert_eq!(description("FORMER AUDITOR", "8-K"), Some("FORMER AUDITOR"));
}

#[test]
fn earnings_releases_show_though_the_figures_could_not_be_loaded() {
    let mut snapshot = snapshot();
    snapshot.facts.data = None;
    snapshot.facts.loading = false;
    snapshot.facts.error = Some(degenview_fundamentals::Error::Cache("full".into()));
    let mut screen = Screen::new(vec2(920.0, 700.0));
    let mut state = FinancialsState {
        page: Page::Earnings,
        ..FinancialsState::default()
    };
    let words = Screen::words(&draw_of(&mut screen, &mut state, &snapshot));
    for expected in [
        "Jan 29, 2026",
        "Announcement",
        "10-K",
        "Could not use the local cache: full",
    ] {
        assert!(words.iter().any(|word| word == expected), "{expected}");
    }
}

#[test]
fn figures_waiting_for_the_corporate_actions_say_so() {
    use crate::ui::fundamentals::labels::valuation_reason;
    use degenview_fundamentals::{Unavailable, ValuationId};
    let waiting = |id, loading| valuation_reason(id, Unavailable::ActionsUnknown, loading);
    assert_eq!(waiting(ValuationId::MarketCap, false), "Splits not loaded");
    assert_eq!(waiting(ValuationId::MarketCap, true), "Loading…");
    // The sample reports no share count, so only the yield gets as far as the actions.
    for (loading, reason) in [(true, "Loading…"), (false, "Dividends not loaded")] {
        let mut snapshot = snapshot();
        snapshot.actions.data = None;
        snapshot.actions.loading = loading;
        let mut screen = Screen::new(vec2(920.0, 700.0));
        let mut state = FinancialsState::default();
        let words = Screen::words(&draw_of(&mut screen, &mut state, &snapshot));
        assert!(
            words.iter().any(|word| word == reason),
            "{reason}: {words:?}"
        );
    }
}
