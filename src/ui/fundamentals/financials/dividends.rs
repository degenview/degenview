//! The security's dividends: the year's total, how often and how they grew, and every one.

use super::{Input, percent, waiting};
use crate::i18n::tr;
use crate::model::chart::events::text;
use crate::ui::fundamentals::{date, dates_width, labels};
use crate::ui::icons::Icon;
use crate::ui::kit::table::{self, col};
use crate::ui::kit::{self, column_chart, size};
use crate::ui::theme;
use eframe::egui::Ui;

const CHART_HEIGHT: f32 = 150.0;
const CHART_YEARS: usize = 12;

fn fact(ui: &mut Ui, name: &str, value: String) {
    ui.vertical(|ui| {
        ui.label(kit::text(
            name,
            size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
        ));
        ui.label(kit::text(value, 17.0, kit::SEMIBOLD, theme::text_primary()));
    });
    ui.add_space(28.0);
}

pub(super) fn show(ui: &mut Ui, input: &Input) {
    let slot = &input.snapshot.actions;
    let Some(actions) = slot.data.as_ref().map(|d| d.value.clone()) else {
        waiting(ui, slot.loading, slot.error.as_ref());
        return;
    };
    if actions.dividends.is_empty() {
        kit::empty_state(
            ui,
            ui.available_rect_before_wrap(),
            Icon::Banknote,
            tr!("No dividends"),
            tr!("Alpaca lists no dividend for this security."),
        );
        return;
    }
    let summary = actions.dividend_summary(input.today);
    ui.horizontal_top(|ui| {
        fact(
            ui,
            tr!("Last 12 months, per share"),
            text::amount(summary.last_year),
        );
        if let Some((price, _)) = input.price.filter(|(price, _)| *price > 0.0) {
            fact(
                ui,
                tr!("Dividend yield"),
                format!("{:.2}%", summary.last_year / price * 100.0),
            );
        }
        if let Some(frequency) = summary.frequency {
            fact(
                ui,
                tr!("Frequency"),
                labels::frequency(frequency).to_owned(),
            );
        }
        if let Some(growth) = summary.growth {
            fact(ui, tr!("Growth, last full year"), percent(growth));
        }
        if let Some(next) = &summary.next {
            fact(ui, tr!("Next ex-dividend date"), date(next.ex_date));
        }
    });
    ui.add_space(12.0);
    let years = &summary.by_year[summary.by_year.len().saturating_sub(CHART_YEARS)..];
    if !years.is_empty() {
        ui.label(kit::text(
            tr!("Regular dividends per share by year"),
            size::HEADLINE,
            kit::SEMIBOLD,
            theme::text_primary(),
        ));
        let columns: Vec<column_chart::Column> = years
            .iter()
            .map(|(year, total)| column_chart::Column {
                label: year.to_string(),
                value: Some(*total),
                text: text::amount(*total),
            })
            .collect();
        column_chart::show(ui, &columns, CHART_HEIGHT, theme::up());
        ui.add_space(10.0);
    }
    let dated = dates_width(ui);
    let kinds = actions
        .dividends
        .iter()
        .map(|dividend| labels::dividend_kind(&dividend.payment));
    let kind = table::texts_width(ui, 140.0, kinds);
    let columns = [
        col(tr!("Ex-dividend date"), dated, 1.0, false),
        col(tr!("Payment date"), dated, 1.0, false),
        col(tr!("Amount"), 110.0, 1.0, true),
        col(tr!("Type"), kind, 2.0, false),
    ];
    let count = actions.dividends.len();
    table::fill(
        ui,
        "financials-dividends",
        &columns,
        count,
        |ui, row, column| {
            // Newest first; the provider's list is oldest first.
            let dividend = &actions.dividends[count - 1 - row];
            let primary = theme::text_primary();
            match column {
                0 => table::text_cell(ui, &date(dividend.ex_date), primary),
                1 => {
                    let paid = dividend.payable_date.map_or_else(|| "—".to_owned(), date);
                    table::text_cell(ui, &paid, primary);
                }
                2 => table::figure(ui, &labels::dividend_amount(&dividend.payment), primary),
                _ => table::text_cell(ui, labels::dividend_kind(&dividend.payment), primary),
            }
        },
    );
}
