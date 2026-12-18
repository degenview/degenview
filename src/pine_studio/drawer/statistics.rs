//! The Report tab's card of further figures (`pine::strategy::statistics`): the return for the risk
//! taken, what the trades were like, and the long and the short ones side by side.

use super::figures::{BLOCK_GAP, Emphasis, Figure, grid};
use super::tab_chrome::{self as chrome, panel};
use crate::i18n::{tr, tr_n};
use crate::ui::pine::report::{self, PineReportFormat};
use crate::ui::{kit, theme};
use degenview_pine::strategy::StrategyReport;
use degenview_pine::strategy::statistics::{MIN_DAYS, SideStatistics, Statistics};
use eframe::egui::Ui;

/// How many figures a full row has: the shorter rows keep its columns.
const SLOTS: usize = 5;

pub(super) fn statistics_card(ui: &mut Ui, report: &StrategyReport) {
    let found = Statistics::of(report);
    chrome::caption(ui, tr!("Detailed statistics"));
    panel(ui, |ui| {
        grid(ui, "statistics-risk", &risk(&found), SLOTS, Emphasis::Key);
        ui.add_space(BLOCK_GAP);
        chrome::rule(ui);
        ui.add_space(BLOCK_GAP);
        grid(
            ui,
            "statistics-trades",
            &trades(&found),
            SLOTS,
            Emphasis::Quiet,
        );
        for (id, title, side) in [
            ("statistics-long", tr!("Long"), &found.long),
            ("statistics-short", tr!("Short"), &found.short),
        ] {
            ui.add_space(BLOCK_GAP);
            chrome::rule(ui);
            ui.add_space(BLOCK_GAP);
            ui.label(kit::text(
                title,
                kit::size::CAPTION,
                kit::SEMIBOLD,
                theme::text_secondary(),
            ));
            ui.add_space(6.0);
            grid(ui, id, &direction(side), SLOTS, Emphasis::Quiet);
        }
    });
    chrome::footnote(
        ui,
        &tr!(
            "Yearly figures come from the equity at the end of each trading day, with no risk-free return, and need at least {min} of them.",
            min = MIN_DAYS
        ),
    );
}

fn or_dash(value: Option<f64>, written: impl Fn(f64) -> String) -> String {
    value.map_or_else(|| "\u{2014}".to_owned(), written)
}

fn risk(found: &Statistics) -> [Figure; 5] {
    let primary = theme::text_primary();
    let ratio = |label, value| Figure::new(label, or_dash(value, PineReportFormat::ratio), primary);
    [
        Figure::new(
            tr!("Annual return"),
            or_dash(found.annual_return, |value| {
                PineReportFormat::percent(value, true)
            }),
            report::tint(found.annual_return.unwrap_or(0.0), primary),
        ),
        ratio(tr!("Sharpe ratio"), found.sharpe),
        ratio(tr!("Sortino ratio"), found.sortino),
        ratio(tr!("Calmar ratio"), found.calmar),
        Figure::new(
            tr!("Longest drawdown"),
            found.longest_drawdown_days.map_or_else(
                || "\u{2014}".to_owned(),
                |days| tr_n!(days, "{count} day", "{count} days"),
            ),
            primary,
        ),
    ]
}

fn trades(found: &Statistics) -> [Figure; 7] {
    let neutral = theme::text_secondary();
    let plain = |label, value| Figure::new(label, value, neutral);
    let held = plain(
        tr!("Avg bars held"),
        or_dash(found.average_bars, |bars| format!("{bars:.1}")),
    );
    let held_for = found
        .average_held_ms
        .map(|ms| crate::ui::drawing::render::duration((ms / 1_000.0) as i64))
        .filter(|text| !text.is_empty());
    let commission = plain(
        tr!("Commission paid"),
        PineReportFormat::money(found.commission),
    );
    [
        plain(
            tr!("Win/loss ratio"),
            or_dash(found.win_loss_ratio, PineReportFormat::ratio),
        ),
        plain(
            tr!("Largest win"),
            or_dash(found.largest_win, PineReportFormat::money),
        ),
        plain(
            tr!("Largest loss"),
            or_dash(found.largest_loss, PineReportFormat::money),
        ),
        plain(tr!("Wins in a row"), found.wins_in_a_row.to_string()),
        plain(tr!("Losses in a row"), found.losses_in_a_row.to_string()),
        match held_for {
            Some(text) => held.note(text),
            None => held,
        },
        match found.commission_share.filter(|_| found.commission > 0.0) {
            Some(share) => commission.note(tr!(
                "{share} of profit",
                share = PineReportFormat::percent(share, false)
            )),
            None => commission,
        },
    ]
}

fn direction(side: &SideStatistics) -> [Figure; 5] {
    let neutral = theme::text_secondary();
    [
        Figure::new(tr!("Closed trades"), side.trades.to_string(), neutral),
        Figure::new(
            tr!("Net profit"),
            PineReportFormat::signed_money(side.net_profit),
            report::tint(side.net_profit, neutral),
        ),
        Figure::new(
            tr!("Win rate"),
            or_dash(side.win_rate, |rate| PineReportFormat::percent(rate, false)),
            neutral,
        ),
        Figure::new(
            tr!("Profit factor"),
            or_dash(side.profit_factor, PineReportFormat::ratio),
            neutral,
        ),
        Figure::new(
            tr!("Win/loss ratio"),
            or_dash(side.win_loss_ratio, PineReportFormat::ratio),
            neutral,
        ),
    ]
}
