use super::*;
use crate::ui::fundamentals::sample::snapshot;
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme::{AppTheme, apply};
use degenview_fundamentals::{CorporateActions, Dataset, Day, Error, Slot, Snapshot};
use std::sync::Arc;

fn day(text: &str) -> Day {
    text.parse().expect(text)
}

fn input(snapshot: &Snapshot) -> Input<'_> {
    Input {
        snapshot,
        price: Some((232.5, "USD")),
        today: day("2026-02-02"),
    }
}

/// Draws the summary in a sidebar's width, tall enough for all of it; returns the last frame and
/// what `events` asked for.
fn draw(
    screen: &mut Screen,
    state: &mut SummaryState,
    snapshot: &Snapshot,
    events: Vec<egui::Event>,
) -> (egui::FullOutput, Option<Asked>) {
    let mut asked = None;
    let mut frame = |screen: &mut Screen, events| {
        screen.run(events, |ui| {
            egui::Frame::new().fill(theme::chrome()).show(ui, |ui| {
                asked = asked.take().or(show(ui, state, &input(snapshot)));
            });
        })
    };
    frame(screen, Vec::new());
    let output = frame(screen, events);
    (output, asked)
}

/// Clicks the words `label` of `output`; returns what that asked for.
fn click(
    screen: &mut Screen,
    state: &mut SummaryState,
    snapshot: &Snapshot,
    output: &egui::FullOutput,
    label: &str,
) -> Option<Asked> {
    let at = output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text) if text.galley.text() == label => {
                Some(text.pos + text.galley.size() / 2.0)
            }
            _ => None,
        })
        .expect("the button");
    let pointer = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    draw(
        screen,
        state,
        snapshot,
        vec![egui::Event::PointerMoved(at), pointer(true)],
    );
    draw(screen, state, snapshot, vec![pointer(false)]).1
}

fn screen() -> Screen {
    Screen::new(vec2(300.0, 900.0))
}

#[test]
fn a_stock_is_summed_up_from_what_the_providers_give() {
    let (output, asked) = draw(
        &mut screen(),
        &mut SummaryState::default(),
        &snapshot(),
        vec![],
    );
    let words = Screen::words(&output);
    for expected in [
        "Key stats",
        "Last earnings report",
        "Market capitalization",
        // No share count was reported, and it says so.
        "Share count unknown",
        "0.45%",
        "Dividends",
        "Last dividend amount",
        "0.26 USD",
        "Nov 10, 2025",
        "Income statement",
        "Total revenue",
        "Net margin",
        "More financials",
    ] {
        assert!(words.iter().any(|word| word == expected), "{expected}");
    }
    assert_eq!(asked, None);
}

#[test]
fn a_stock_without_dividends_says_what_is_known() {
    let mut snapshot = snapshot();
    snapshot.actions.data = Some(Dataset {
        value: Arc::new(CorporateActions::default()),
        fetched_at_ms: 0,
    });
    let (output, _) = draw(
        &mut screen(),
        &mut SummaryState::default(),
        &snapshot,
        vec![],
    );
    let words = Screen::words(&output);
    assert!(
        words
            .iter()
            .any(|w| w == "Alpaca lists no dividend for this security.")
    );
    assert!(!words.iter().any(|w| w == "Last dividend amount"));
}

#[test]
fn a_button_asks_for_its_page_of_the_financials_window() {
    let snapshot = snapshot();
    let mut screen = screen();
    let mut state = SummaryState::default();
    let (output, _) = draw(&mut screen, &mut state, &snapshot, vec![]);
    let asked = click(
        &mut screen,
        &mut state,
        &snapshot,
        &output,
        "More financials",
    );
    assert_eq!(asked, Some(Asked::Financials(Place::statement(0))));
}

#[test]
fn without_an_sec_address_it_offers_to_set_one_up() {
    let mut snapshot = snapshot();
    snapshot.filings = Slot {
        data: None,
        loading: false,
        error: Some(Error::MissingContact),
    };
    snapshot.facts = Slot {
        data: None,
        loading: false,
        error: Some(Error::MissingContact),
    };
    let mut screen = screen();
    let mut state = SummaryState::default();
    let (output, _) = draw(&mut screen, &mut state, &snapshot, vec![]);
    let words = Screen::words(&output);
    // Dividends are Alpaca's and still show; nothing that is the SEC's does.
    assert!(words.iter().any(|word| word == "Last dividend amount"));
    assert!(!words.iter().any(|word| word == "Key stats"));
    assert!(!words.iter().any(|word| word == "More financials"));
    let asked = click(
        &mut screen,
        &mut state,
        &snapshot,
        &output,
        "Set up SEC EDGAR",
    );
    assert_eq!(asked, Some(Asked::SecSettings));
}

#[test]
fn it_says_when_the_figures_stop_short_of_the_newest_report() {
    let mut snapshot = snapshot();
    let mut company = (*snapshot.filings.data.as_ref().expect("company").value).clone();
    let mut report = company.filings[0].clone();
    report.form = "10-Q".into();
    report.filed = day("2026-05-01");
    report.period = Some(day("2026-03-31"));
    company.filings.insert(0, report);
    snapshot.filings.data = Some(Dataset {
        value: Arc::new(company),
        fetched_at_ms: 0,
    });
    let (output, _) = draw(
        &mut screen(),
        &mut SummaryState::default(),
        &snapshot,
        vec![],
    );
    let said =
        "The SEC's figures reach Dec 31, 2025. The 10-Q filed May 1, 2026 is not in them yet.";
    assert!(Screen::words(&output).iter().any(|word| word == said));
}

/// Pictures to look at; written when `DEGENVIEW_GALLERY_DIR` is set.
#[test]
fn the_summary_draws_in_both_themes() {
    let _theme = crate::ui::theme::RestoreDefaultTheme;
    let snapshot = snapshot();
    for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        let mut screen = screen();
        apply(&screen.ctx, app_theme);
        let (output, _) = draw(&mut screen, &mut SummaryState::default(), &snapshot, vec![]);
        if gallery_dir().is_some() {
            screen.save(&format!("summary-{name}"), output);
        }
    }
}

#[test]
fn the_last_release_shows_though_the_figures_could_not_be_loaded() {
    let mut snapshot = snapshot();
    snapshot.facts.data = None;
    snapshot.facts.loading = false;
    snapshot.facts.error = Some(Error::Cache("full".into()));
    let (output, _) = draw(
        &mut screen(),
        &mut SummaryState::default(),
        &snapshot,
        vec![],
    );
    let words = Screen::words(&output);
    for expected in ["Last earnings report", "Jan 29, 2026"] {
        assert!(words.iter().any(|word| word == expected), "{expected}");
    }
    assert!(!words.iter().any(|word| word == "Market capitalization"));
}
