//! The Report tab's strategy figures: the net profit large, the figures that judge a strategy under
//! it, the rest quieter, and the equity curve with its scale and a readout under the pointer.

use super::plot::{self, Plot};
use super::tab_chrome::{self as chrome, SECTION, panel};
use crate::i18n::tr;
use crate::ui::accessibility;
use crate::ui::pine::metric_help::{INFO_WIDTH, Metric};
use crate::ui::pine::report::{self, PineReportFormat};
use crate::ui::{kit, theme};
use degenview_pine::strategy::StrategyReport;
use eframe::egui::{Color32, Galley, Rect, Role, Sense, Ui, pos2, vec2};
use std::sync::Arc;

/// The narrowest a figure's column gets before the grid takes fewer columns: a name, and its info
/// icon. A card whose names or values are wider takes fewer still.
const MIN_COLUMN: f32 = 100.0;
const COLUMN_GAP: f32 = 12.0;
const ROW_GAP: f32 = 10.0;
/// The gap between a figure's name and its value, and above an aside that goes under its value.
const LABEL_GAP: f32 = 3.0;
/// The gap between a figure's value and the aside beside it.
const NOTE_GAP: f32 = 6.0;
/// The space between the headline, the key figures and the quiet ones.
pub(super) const BLOCK_GAP: f32 = 14.0;
const EQUITY_HEIGHT: f32 = 96.0;
/// The most points of the equity curve drawn; more bars are sampled evenly.
const EQUITY_POINTS: usize = 400;

/// How loud a row of figures is.
#[derive(Clone, Copy)]
pub(super) enum Emphasis {
    /// The figures that judge a strategy.
    Key,
    /// Figures to look up rather than read first.
    Quiet,
}

/// One figure: its name, its value in `color`, and an optional aside.
pub(super) struct Figure {
    pub metric: Metric,
    pub value: String,
    pub color: Color32,
    pub note: Option<String>,
}

impl Figure {
    pub(super) fn new(metric: Metric, value: String, color: Color32) -> Self {
        Self {
            metric,
            value,
            color,
            note: None,
        }
    }

    fn note(mut self, note: String) -> Self {
        self.note = Some(note);
        self
    }

    /// What a screen reader says: the name, the value and the aside.
    fn spoken(&self) -> String {
        match &self.note {
            Some(note) => tr!(
                "{label}: {value}, {note}",
                label = self.metric.label(),
                value = self.value,
                note = note
            ),
            None => tr!(
                "{label}: {value}",
                label = self.metric.label(),
                value = self.value
            ),
        }
    }
}

/// The figures card, the risk and equity cards under it, and the simulation of the trades. `covered` says
/// which bars the strategy ran over.
pub(super) fn strategy(ui: &mut Ui, report: &StrategyReport, covered: Option<&str>) {
    if let Some(notice) = report::synthetic_fill_notice(report.chart) {
        chrome::banner(ui, &notice);
    }
    chrome::caption(ui, tr!("Figures"));
    panel(ui, |ui| {
        headline(ui, report);
        ui.add_space(BLOCK_GAP);
        let key = key_figures(report);
        let quiet = quiet_figures(report);
        let costs = cost_figures(report);
        let columns = card_columns(ui, &[(&key, Emphasis::Key), (&quiet, Emphasis::Quiet)]);
        grid(ui, "strategy-key", &key, columns, Emphasis::Key);
        ui.add_space(BLOCK_GAP);
        chrome::rule(ui);
        ui.add_space(BLOCK_GAP);
        grid(ui, "strategy-quiet", &quiet, columns, Emphasis::Quiet);
        ui.add_space(ROW_GAP);
        grid(
            ui,
            "strategy-costs",
            &costs,
            // Two columns to the key figures' four, one where a cost does not fit half the card.
            card_columns(ui, &[(&costs, Emphasis::Quiet)]),
            Emphasis::Quiet,
        );
    });
    if let Some(covered) = covered {
        chrome::footnote(ui, covered);
    }
    ui.add_space(SECTION);
    risk_card(ui, report);
    if report.equity.len() > 1 {
        ui.add_space(SECTION);
        chrome::caption(ui, tr!("Equity"));
        panel(ui, |ui| equity_chart(ui, report));
    }
    if !report.trades.is_empty() {
        ui.add_space(SECTION);
        super::simulation::simulation_card(ui, report);
    }
}

/// The net profit as large as the tab gets, its return beside it.
fn headline(ui: &mut Ui, report: &StrategyReport) {
    let net = PineReportFormat::signed_money(report.net_profit());
    let ret = PineReportFormat::percent(report.net_profit_fraction(), true);
    let tint = report::tint(report.net_profit(), theme::text_primary());
    let width = ui.available_width();
    let label = kit::galley(
        ui,
        Metric::NetProfit.label(),
        kit::size::CAPTION,
        kit::REGULAR,
        theme::text_secondary(),
        (width - INFO_WIDTH).max(1.0),
    );
    let value = kit::digits(
        ui,
        &net,
        kit::size::TITLE2 + 3.0,
        kit::SEMIBOLD,
        tint,
        width,
    );
    let ret_galley = kit::digits(
        ui,
        &ret,
        kit::size::SUBHEADLINE,
        kit::MEDIUM,
        report::tint(report.net_profit_fraction(), theme::text_secondary()),
        width,
    );
    let beside = value.size().x + 8.0 + ret_galley.size().x <= width;
    let under = if beside {
        0.0
    } else {
        LABEL_GAP + ret_galley.size().y
    };
    let height = label.size().y + LABEL_GAP + value.size().y + under;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    Metric::NetProfit.info(ui, response.id, rect, label.size());
    // Painted text has no widget of its own, so the screen reader is told what it says.
    accessibility::label_as(
        response,
        Role::Label,
        tr!("Net profit {net}, {ret}", net = net, ret = ret),
    );
    let painter = ui.painter();
    painter.galley(rect.min, label, Color32::PLACEHOLDER);
    let value_top = rect.bottom() - under - value.size().y;
    let value_size = value.size();
    painter.galley(pos2(rect.left(), value_top), value, Color32::PLACEHOLDER);
    let ret_at = if beside {
        // On the value's baseline: both galleys end in about a fifth of their height of descent.
        let bottom = value_top + value_size.y * 0.8 + ret_galley.size().y * 0.2;
        pos2(
            rect.left() + value_size.x + 8.0,
            bottom - ret_galley.size().y,
        )
    } else {
        pos2(rect.left(), rect.bottom() - ret_galley.size().y)
    };
    painter.galley(ret_at, ret_galley, Color32::PLACEHOLDER);
}

/// Win rate, profit factor, drawdown and how many trades: what tells a strategy apart.
fn key_figures(report: &StrategyReport) -> [Figure; 4] {
    let primary = theme::text_primary();
    let dash = || "\u{2014}".to_owned();
    let (drawdown, drawdown_fraction) = report.max_drawdown();
    let win_rate = match report.win_rate() {
        Some(rate) => Figure::new(
            Metric::WinRate,
            PineReportFormat::percent(rate, false),
            primary,
        )
        .note(tr!(
            "{wins} of {total}",
            wins = report.win_count(),
            total = report.trades.len()
        )),
        None => Figure::new(Metric::WinRate, dash(), primary),
    };
    [
        win_rate,
        Figure::new(
            Metric::ProfitFactor,
            report
                .profit_factor()
                .map_or_else(dash, PineReportFormat::ratio),
            primary,
        ),
        Figure::new(
            Metric::MaxDrawdown,
            PineReportFormat::percent(drawdown_fraction, false),
            primary,
        )
        .note(PineReportFormat::money(drawdown)),
        Figure::new(
            Metric::ClosedTrades,
            report.trades.len().to_string(),
            primary,
        ),
    ]
}

/// The average trade, the open position's profit, where the equity ended, and what holding the market
/// would have made instead.
fn quiet_figures(report: &StrategyReport) -> [Figure; 4] {
    let neutral = theme::text_secondary();
    let dash = || "\u{2014}".to_owned();
    let average = report.average_trade();
    let hold = report.buy_and_hold_return;
    let held = Figure::new(
        Metric::BuyAndHold,
        hold.map_or_else(dash, |r| PineReportFormat::percent(r, true)),
        report::tint(hold.unwrap_or(0.0), neutral),
    );
    [
        Figure::new(
            Metric::AverageTrade,
            average.map_or_else(dash, PineReportFormat::signed_money),
            report::tint(average.unwrap_or(0.0), neutral),
        ),
        Figure::new(
            Metric::OpenProfit,
            PineReportFormat::signed_money(report.open_profit),
            report::tint(report.open_profit, neutral),
        ),
        Figure::new(
            Metric::FinalEquity,
            PineReportFormat::money(report.final_equity()),
            neutral,
        ),
        match hold {
            Some(r) => held.note(PineReportFormat::signed_money(
                r * report.settings.initial_capital,
            )),
            None => held,
        },
    ]
}

/// The costs the orders were charged.
fn cost_figures(report: &StrategyReport) -> [Figure; 2] {
    let neutral = theme::text_secondary();
    [
        Figure::new(
            Metric::Commission,
            report::commission_text(&report.settings),
            neutral,
        ),
        Figure::new(
            Metric::Slippage,
            report::slippage_text(&report.settings),
            neutral,
        ),
    ]
}

/// The result against the risk taken for it: ratios to compare strategies by, then what they are made
/// of. The card says so when the run is too short for the yearly ones.
fn risk_card(ui: &mut Ui, report: &StrategyReport) {
    let primary = theme::text_primary();
    let secondary = theme::text_secondary();
    let dash = || "\u{2014}".to_owned();
    let ratio = |metric, value: Option<f64>, color| {
        let value = value.map_or_else(dash, PineReportFormat::ratio);
        Figure::new(metric, value, color)
    };
    let percent = |metric, value: Option<f64>, signed| {
        let value = value.map_or_else(dash, |v| PineReportFormat::percent(v, signed));
        Figure::new(metric, value, secondary)
    };
    let risk = &report.risk;
    let ratios = [
        ratio(Metric::Sharpe, report.sharpe_ratio, primary),
        ratio(Metric::Sortino, risk.sortino_ratio, primary),
        ratio(Metric::Calmar, report.calmar_ratio(), primary),
        ratio(Metric::Omega, risk.omega_ratio, primary),
    ];
    let parts = [
        percent(Metric::AnnualReturn, risk.annual_return, true),
        percent(Metric::AnnualVolatility, risk.annual_volatility, false),
        ratio(Metric::RecoveryFactor, report.recovery_factor(), secondary),
        ratio(Metric::Payoff, report.payoff_ratio(), secondary),
    ];
    chrome::caption(ui, tr!("Risk and return"));
    panel(ui, |ui| {
        let columns = card_columns(ui, &[(&ratios, Emphasis::Key), (&parts, Emphasis::Quiet)]);
        grid(ui, "strategy-ratios", &ratios, columns, Emphasis::Key);
        ui.add_space(BLOCK_GAP);
        grid(ui, "strategy-risk", &parts, columns, Emphasis::Quiet);
    });
    if risk.too_short {
        chrome::footnote(
            ui,
            tr!(
                "CAGR and Calmar need a run of 30 days, Omega and annual volatility 30 daily returns."
            ),
        );
    }
}

/// How many columns `count` figures take in `width`, none narrower than `narrowest`: as many as
/// fit, evened out over the rows they need (four take four, two or one: never three over one).
fn grid_columns(width: f32, count: usize, narrowest: f32) -> usize {
    let fit = (((width + COLUMN_GAP) / (narrowest + COLUMN_GAP)).floor() as usize).max(1);
    if fit >= count {
        return count.max(1);
    }
    let rows = count.div_ceil(fit);
    count.div_ceil(rows)
}

/// The columns the grids of one card share, so that they line up: those the longest of them would
/// take, each wide enough for every name, value and aside of the card in full.
pub(super) fn card_columns(ui: &Ui, grids: &[(&[Figure], Emphasis)]) -> usize {
    let mut slots = 0;
    let mut narrowest = MIN_COLUMN;
    for &(figures, emphasis) in grids {
        slots = slots.max(figures.len());
        for figure in figures {
            let set = figure.set(ui, emphasis, f32::INFINITY);
            narrowest = narrowest.max(set.width());
        }
    }
    grid_columns(ui.available_width(), slots, narrowest)
}

/// A figure's words, set for a column.
struct Set {
    label: Arc<Galley>,
    value: Arc<Galley>,
    note: Option<Arc<Galley>>,
}

impl Set {
    /// The room the widest of them takes.
    fn width(&self) -> f32 {
        let note = self.note.as_ref().map_or(0.0, |note| note.size().x);
        let label = self.label.size().x + INFO_WIDTH;
        label.max(self.value.size().x).max(note)
    }

    /// Whether the aside, if there is one, fits after the value in `column`.
    fn beside(&self, column: f32) -> bool {
        self.note
            .as_ref()
            .is_some_and(|note| self.value.size().x + NOTE_GAP + note.size().x <= column)
    }

    fn height(&self, column: f32) -> f32 {
        let under = match &self.note {
            Some(note) if !self.beside(column) => LABEL_GAP + note.size().y,
            _ => 0.0,
        };
        self.label.size().y + LABEL_GAP + self.value.size().y + under
    }
}

impl Figure {
    fn set(&self, ui: &Ui, emphasis: Emphasis, column: f32) -> Set {
        let (value_size, value_weight, label_color) = match emphasis {
            Emphasis::Key => (kit::size::BODY, kit::MEDIUM, theme::text_secondary()),
            Emphasis::Quiet => (kit::size::SUBHEADLINE, kit::REGULAR, theme::text_tertiary()),
        };
        Set {
            label: kit::galley(
                ui,
                self.metric.label(),
                kit::size::CAPTION,
                kit::REGULAR,
                label_color,
                (column - INFO_WIDTH).max(1.0),
            ),
            value: kit::digits(
                ui,
                &self.value,
                value_size,
                value_weight,
                self.color,
                column,
            ),
            note: self.note.as_deref().map(|note| {
                kit::digits(
                    ui,
                    note,
                    kit::size::CAPTION,
                    kit::REGULAR,
                    theme::text_tertiary(),
                    column,
                )
            }),
        }
    }
}

/// Figures in a grid of `columns` equal columns, each its name over its value, left-aligned, and its
/// aside after the value or, where that does not fit, under it. A shorter row under a longer one
/// keeps its columns ([`card_columns`]).
pub(super) fn grid(
    ui: &mut Ui,
    id_salt: &str,
    figures: &[Figure],
    columns: usize,
    emphasis: Emphasis,
) {
    let width = ui.available_width();
    let column = (width - COLUMN_GAP * (columns - 1) as f32) / columns as f32;
    for (row, cells) in figures.chunks(columns).enumerate() {
        if row > 0 {
            ui.add_space(ROW_GAP);
        }
        let sets: Vec<_> = cells
            .iter()
            .map(|figure| figure.set(ui, emphasis, column))
            .collect();
        let height = sets
            .iter()
            .map(|set| set.height(column))
            .fold(0.0, f32::max);
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        for (index, figure) in cells.iter().enumerate() {
            let left = rect.left() + index as f32 * (column + COLUMN_GAP);
            let area = Rect::from_min_size(pos2(left, rect.top()), vec2(column, rect.height()));
            // Named by its grid and its place in it: the grids of one card share their parent, so a
            // position alone would give a quiet row's first figure the id of the key row's. Never by
            // the label, which is words in the language in use.
            let response = ui.interact(
                area,
                ui.scope_id().with(("figure", id_salt, row, index)),
                Sense::hover(),
            );
            figure
                .metric
                .info(ui, response.id, area, sets[index].label.size());
            accessibility::label_as(response, Role::Label, figure.spoken());
        }
        let painter = ui.painter();
        for (index, set) in sets.into_iter().enumerate() {
            let left = rect.left() + index as f32 * (column + COLUMN_GAP);
            let value_top = rect.top() + set.label.size().y + LABEL_GAP;
            let value_size = set.value.size();
            let beside = set.beside(column);
            painter.galley(pos2(left, rect.top()), set.label, Color32::PLACEHOLDER);
            painter.galley(pos2(left, value_top), set.value, Color32::PLACEHOLDER);
            if let Some(note) = set.note {
                let at = if beside {
                    let bottom = value_top + value_size.y * 0.8 + note.size().y * 0.2;
                    pos2(left + value_size.x + NOTE_GAP, bottom - note.size().y)
                } else {
                    pos2(left, value_top + value_size.y + LABEL_GAP)
                };
                painter.galley(at, note, Color32::PLACEHOLDER);
            }
        }
    }
}

/// The equity after each bar against the initial capital; the pointer reads the bar and its equity.
fn equity_chart(ui: &mut Ui, report: &StrategyReport) {
    let values = report::downsample(&report.equity, EQUITY_POINTS);
    let capital = report.settings.initial_capital;
    let (low, high) = values
        .iter()
        .fold((capital, capital), |(low, high), &value| {
            (low.min(value), high.max(value))
        });
    let (plot, hovered) = Plot::show(ui, EQUITY_HEIGHT, values.len(), low, high, capital);
    let end = values.last().copied().unwrap_or(capital);
    let tone = plot::tone(end, capital);
    plot.line(values.iter().copied(), tone);
    if let Some(step) = hovered {
        let value = values[step];
        let bar = report::sampled_index(report.equity.len(), EQUITY_POINTS, step);
        let mut reading = PineReportFormat::money(value);
        if capital > 0.0 {
            reading.push_str(&format!(
                "  {}",
                PineReportFormat::percent((value - capital) / capital, true)
            ));
        }
        plot.readout(
            step,
            &[(value, tone)],
            &[tr!("Bar {bar}", bar = bar), reading],
        );
    }
}
