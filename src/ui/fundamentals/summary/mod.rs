//! A stock at a glance, for a narrow panel: its key figures, quarterly earnings per share,
//! dividends and a chart of each statement, as TradingView sums a stock up under its watchlist.
//! What neither provider gives (estimates, the next report's date, float, beta) is left out.

mod model;
#[cfg(test)]
mod tests;

use crate::i18n::tr;
use crate::ui::fundamentals::financials::{Page, Place};
use crate::ui::fundamentals::{labels, message};
use crate::ui::kit::{self, series_chart, size};
use crate::ui::theme;
use degenview_fundamentals::{Error, PeriodKind, Slot, Statement};
use eframe::egui::{self, Align, Id, Layout, Sense, Shape, Stroke, Ui, vec2};
use model::{Model, Stat};

pub use model::Input;

const PAD: f32 = 12.0;
const ROW_HEIGHT: f32 = 22.0;
const EARNINGS_HEIGHT: f32 = 110.0;
const STATEMENT_HEIGHT: f32 = 140.0;
const RING: f32 = 92.0;
const STATEMENTS: [Statement; 3] = [
    Statement::Income,
    Statement::BalanceSheet,
    Statement::CashFlow,
];

/// What a model was built from.
#[derive(Clone, Copy, PartialEq)]
struct Built {
    data: [usize; 3],
    /// What a figure waiting for the splits says depends on it.
    actions_loading: bool,
    price: Option<u64>,
    today: degenview_fundamentals::Day,
    statement: Statement,
    quarterly: bool,
}

/// What the summary remembers between frames.
#[derive(Default)]
pub struct SummaryState {
    /// Which statement is charted, as an index into the three.
    statement: usize,
    quarterly: bool,
    built: Option<(Built, Model)>,
}

fn address<T>(slot: &Slot<T>) -> usize {
    slot.data.as_ref().map_or(0, |data| {
        std::sync::Arc::as_ptr(&data.value).cast::<()>() as usize
    })
}

impl SummaryState {
    fn model(&mut self, input: &Input) -> &Model {
        let snapshot = input.snapshot;
        let statement = STATEMENTS[self.statement.min(STATEMENTS.len() - 1)];
        let kind = if self.quarterly {
            PeriodKind::Quarter
        } else {
            PeriodKind::Year
        };
        let key = Built {
            data: [
                address(&snapshot.actions),
                address(&snapshot.filings),
                address(&snapshot.facts),
            ],
            actions_loading: snapshot.actions.loading,
            price: input.price.map(|(price, _)| price.to_bits()),
            today: input.today,
            statement,
            quarterly: self.quarterly,
        };
        if self.built.as_ref().is_none_or(|(built, _)| *built != key) {
            self.built = Some((key, Model::build(input, statement, kind)));
        }
        &self.built.as_ref().expect("just built").1
    }
}

/// What a button in the summary asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Asked {
    /// The Financials window, at a page.
    Financials(Place),
    /// Settings, where the SEC contact address is entered.
    SecSettings,
}

/// Draws the summary. Returns what a button asked for.
pub fn show(ui: &mut Ui, state: &mut SummaryState, input: &Input) -> Option<Asked> {
    let snapshot = input.snapshot;
    // Without an address the SEC is asked nothing: what comes from it is replaced by how to add
    // one.
    let unset =
        snapshot.filings.data.is_none() && snapshot.filings.error == Some(Error::MissingContact);
    let mut asked = None;
    egui::Frame::new()
        // The detail card above ends with its own padding.
        .inner_margin(egui::Margin {
            top: 0,
            ..egui::Margin::same(PAD as i8)
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // The chooser sits above the model it changes.
            let (statement, quarterly) = (state.statement, state.quarterly);
            let model = state.model(input);
            if unset {
                heading(ui, tr!("Earnings and financials"));
                caption(
                    ui,
                    tr!("Company filings come from the SEC, which asks for your email address first."),
                );
                if more(ui, tr!("Set up SEC EDGAR")) {
                    asked = Some(Asked::SecSettings);
                }
            } else {
                heading(ui, tr!("Key stats"));
            }
            if let Some(behind) = &model.behind {
                caption(ui, behind);
            }
            for stat in &model.stats {
                row(ui, stat);
            }
            // The release date comes from the filings alone; the rest waits for the figures.
            if !unset && (snapshot.filings.data.is_none() || snapshot.facts.data.is_none()) {
                waiting(ui, &snapshot.facts, &snapshot.filings);
            }

            if !model.earnings.labels.is_empty() {
                heading(
                    ui,
                    labels::metric(degenview_fundamentals::MetricId::EpsDiluted),
                );
                series_chart::show(
                    ui,
                    Id::unique("summary-eps"),
                    &model.earnings.labels,
                    &model.earnings.series,
                    EARNINGS_HEIGHT,
                    |value| format!("{value:.2}"),
                );
                if more(ui, tr!("More info")) {
                    asked = Some(Asked::Financials(Place::page(Page::Earnings)));
                }
            }

            heading(ui, tr!("Dividends"));
            match &model.dividends {
                None => slot_message(ui, &snapshot.actions),
                Some(dividends) if dividends.rows.is_empty() => {
                    caption(ui, tr!("Alpaca lists no dividend for this security."));
                }
                Some(dividends) => {
                    if let Some(payout) = dividends.payout {
                        ring(ui, payout);
                    }
                    for stat in &dividends.rows {
                        row(ui, stat);
                    }
                    if more(ui, tr!("More info")) {
                        asked = Some(Asked::Financials(Place::page(Page::Dividends)));
                    }
                }
            }

            if !unset {
                ui.add_space(14.0);
                kit::divider(ui);
                ui.add_space(8.0);
                let (mut chosen, mut period) = (statement, quarterly);
                let names: Vec<String> = STATEMENTS
                    .into_iter()
                    .map(|statement| labels::statement(statement).to_owned())
                    .collect();
                if let Some(index) = kit::menu_picker_fitted(ui, 0.0, &names, chosen, true) {
                    chosen = index;
                }
                ui.add_space(6.0);
                let periods = [
                    (false, labels::period(PeriodKind::Year)),
                    (true, labels::period(PeriodKind::Quarter)),
                ];
                kit::segmented(ui, Id::unique("summary-period"), &periods, &mut period);
                ui.add_space(6.0);
                if model.statement.series.is_empty() {
                    if snapshot.facts.data.is_some() {
                        caption(ui, tr!("No figures to show"));
                    } else {
                        waiting(ui, &snapshot.facts, &snapshot.filings);
                    }
                } else {
                    series_chart::show(
                        ui,
                        Id::unique("summary-statement"),
                        &model.statement.labels,
                        &model.statement.series,
                        STATEMENT_HEIGHT,
                        model::axis,
                    );
                }
                if snapshot.filings.data.is_some() && more(ui, tr!("More financials")) {
                    asked = Some(Asked::Financials(Place::statement(chosen)));
                }
                if (chosen, period) != (statement, quarterly) {
                    state.statement = chosen;
                    state.quarterly = period;
                    ui.ctx().request_repaint();
                }
            }
        });
    asked
}

fn heading(ui: &mut Ui, words: &str) {
    ui.add_space(14.0);
    kit::divider(ui);
    ui.add_space(8.0);
    ui.label(kit::text(
        words,
        size::HEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
    ));
    ui.add_space(4.0);
}

fn caption(ui: &mut Ui, words: &str) {
    ui.add(
        egui::Label::new(kit::text(
            words,
            size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

/// A name at the left and its figure at the right; a figure that cannot be given says why,
/// dimmed.
fn row(ui: &mut Ui, stat: &Stat) {
    ui.allocate_ui_with_layout(
        vec2(ui.available_width(), ROW_HEIGHT),
        Layout::right_to_left(Align::Center),
        |ui| {
            let (words, colour) = match &stat.value {
                Ok(words) => (words.as_str(), theme::text_primary()),
                Err(reason) => (*reason, theme::text_tertiary()),
            };
            ui.label(kit::text(words, size::CALLOUT, kit::MEDIUM, colour));
            // The name gets what the figure leaves, on a second line where it is long.
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                ui.add(
                    egui::Label::new(kit::text(
                        stat.name,
                        size::CALLOUT,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ))
                    .wrap(),
                );
            });
        },
    );
}

/// A centred button under a section.
fn more(ui: &mut Ui, label: &str) -> bool {
    ui.add_space(8.0);
    ui.vertical_centered(|ui| kit::sheet_button(ui, label, false, true).clicked())
        .inner
}

fn waiting<A, B>(ui: &mut Ui, facts: &Slot<A>, filings: &Slot<B>) {
    match filings.error.as_ref().or(facts.error.as_ref()) {
        Some(error) if !(facts.loading || filings.loading) => caption(ui, &message::error(error)),
        _ => caption(ui, tr!("Loading filings…")),
    }
}

fn slot_message<T>(ui: &mut Ui, slot: &Slot<T>) {
    match &slot.error {
        Some(error) if !slot.loading => caption(ui, &message::error(error)),
        _ => caption(ui, tr!("Loading…")),
    }
}

/// The share of earnings paid out as a ring, with the figure in it. Outside 0 to 100 there is no
/// share of a whole to draw, only the figure.
fn ring(ui: &mut Ui, payout: f64) {
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(RING, RING), Sense::hover());
        let (centre, radius) = (rect.center(), RING / 2.0 - 7.0);
        let painter = ui.painter();
        painter.circle_stroke(centre, radius, Stroke::new(11.0, theme::ink(18)));
        if (0.0..=100.0).contains(&payout) && payout > 0.0 {
            let sweep = (payout / 100.0) as f32 * std::f32::consts::TAU;
            let steps = (sweep * 24.0).ceil().max(2.0) as usize;
            let points = (0..=steps)
                .map(|step| {
                    let angle = -std::f32::consts::FRAC_PI_2 + sweep * step as f32 / steps as f32;
                    centre + radius * vec2(angle.cos(), angle.sin())
                })
                .collect();
            painter.add(Shape::line(points, Stroke::new(11.0, theme::WIN)));
        }
        painter.text(
            centre,
            egui::Align2::CENTER_CENTER,
            format!("{payout:.1}%").replace('-', "−"),
            egui::FontId::proportional(size::HEADLINE),
            theme::text_primary(),
        );
        caption(ui, tr!("Payout ratio (TTM)"));
    });
    ui.add_space(6.0);
}
