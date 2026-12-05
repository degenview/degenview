//! A company's financials: an overview, its three statements by period, its ratios, its results
//! releases, its dividends and its filings.

mod dividends;
mod earnings;
mod filings;
mod grid;
mod overview;
#[cfg(test)]
mod tests;

use crate::i18n::tr;
use crate::ui::fundamentals::{labels, message};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, TabItem, size};
use crate::ui::theme;
use degenview_fundamentals::{
    CompanyFacts, CompanyFilings, Day, Industry, MetricId, PeriodKind, Slot, Snapshot, Statement,
    StatementTable,
};
use eframe::egui::{Align, Id, Layout, Ui};
use std::sync::Arc;

/// The most periods a statement is shown with.
const MAX_COLUMNS: usize = 20;
/// The narrowest the window may be: the row of pages fits it in every language.
pub const MIN_WIDTH: f32 = 860.0;
const KINDS: [PeriodKind; 4] = [
    PeriodKind::Quarter,
    PeriodKind::HalfYear,
    PeriodKind::Year,
    PeriodKind::TrailingTwelveMonths,
];
const STATEMENTS: [Statement; 3] = [
    Statement::Income,
    Statement::BalanceSheet,
    Statement::CashFlow,
];

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Page {
    #[default]
    Overview,
    Statements,
    Statistics,
    Earnings,
    Dividends,
    Filings,
}

impl Page {
    const ALL: [Self; 6] = [
        Self::Overview,
        Self::Statements,
        Self::Statistics,
        Self::Earnings,
        Self::Dividends,
        Self::Filings,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Overview => tr!("Overview"),
            Self::Statements => tr!("Statements"),
            Self::Statistics => tr!("Statistics"),
            Self::Earnings => tr!("Earnings"),
            Self::Dividends => tr!("Dividends"),
            Self::Filings => tr!("Filings"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Overview => Icon::ChartLine,
            Self::Statements => Icon::SplitColumns,
            Self::Statistics => Icon::Gauge,
            Self::Earnings => Icon::BarChart,
            Self::Dividends => Icon::Banknote,
            Self::Filings => Icon::DocText,
        }
    }
}

/// Where in the window to be: a page, and for the statements which one.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Place {
    pub page: Page,
    /// Which statement the Statements page shows.
    pub statement: usize,
}

impl Place {
    pub fn page(page: Page) -> Self {
        Self { page, statement: 0 }
    }

    /// The Statements page at one of the three statements.
    pub fn statement(statement: usize) -> Self {
        Self {
            page: Page::Statements,
            statement,
        }
    }
}

/// What the view is given each frame.
#[derive(Clone, Copy)]
pub struct Input<'a> {
    pub symbol: &'a str,
    pub snapshot: &'a Snapshot,
    /// The last price and its currency, when there is one.
    pub price: Option<(f64, &'a str)>,
    /// The date in New York.
    pub today: Day,
}

/// What the tables were built from.
#[derive(PartialEq)]
struct Built {
    facts: usize,
    statement: Statement,
    industry: Industry,
}

/// What the view remembers between frames.
#[derive(Default)]
pub struct FinancialsState {
    pub page: Page,
    /// Which statement the Statements page shows.
    pub statement: usize,
    kind: Option<PeriodKind>,
    /// The row the chart draws.
    chosen: Option<MetricId>,
    /// Rows whose parts are folded away.
    folded: Vec<MetricId>,
    built: Option<(Built, Vec<(PeriodKind, StatementTable)>)>,
    /// The table starts at its newest periods once.
    scroll_to_newest: bool,
}

impl FinancialsState {
    /// Turns to `place`.
    pub fn go(&mut self, place: Place) {
        self.page = place.page;
        self.statement = place.statement;
        self.chosen = None;
        self.scroll_to_newest = true;
    }

    /// Forgets what belongs to the company that was shown.
    pub fn reset(&mut self) {
        self.chosen = None;
        self.folded.clear();
        self.built = None;
        self.scroll_to_newest = true;
    }

    /// The tables of a statement, one per kind of period that has figures. Built when the facts
    /// or the statement change, not each frame.
    fn tables(
        &mut self,
        facts: &Arc<CompanyFacts>,
        statement: Statement,
        industry: Industry,
    ) -> &[(PeriodKind, StatementTable)] {
        let key = Built {
            facts: Arc::as_ptr(facts) as usize,
            statement,
            industry,
        };
        if self.built.as_ref().is_none_or(|(built, _)| *built != key) {
            let rows = statement.rows(industry);
            let tables = KINDS
                .into_iter()
                .map(|kind| (kind, facts.table(rows, kind, MAX_COLUMNS)))
                .filter(|(_, table)| !table.is_empty())
                .collect();
            self.built = Some((key, tables));
            self.scroll_to_newest = true;
        }
        self.built.as_ref().map_or(&[], |(_, tables)| tables)
    }
}

pub fn show(ui: &mut Ui, state: &mut FinancialsState, input: &Input) {
    let snapshot = input.snapshot;
    let company = snapshot.filings.data.as_ref().map(|d| d.value.clone());
    header(ui, input, company.as_deref());
    ui.add_space(10.0);
    let items: Vec<TabItem<Page>> = Page::ALL
        .into_iter()
        .map(|page| TabItem {
            value: page,
            title: page.title(),
            icon: page.icon(),
            count: 0,
        })
        .collect();
    let before = state.page;
    kit::tab_bar(ui, Id::unique("financials-pages"), &items, &mut state.page);
    if before != state.page {
        state.chosen = None;
    }
    ui.add_space(12.0);

    // Dividends are the security's own: they need no company.
    if state.page == Page::Dividends {
        dividends::show(ui, input);
        return;
    }
    let Some(company) = company else {
        waiting(
            ui,
            snapshot.filings.loading,
            snapshot.filings.error.as_ref(),
        );
        return;
    };
    if state.page == Page::Filings {
        filings::show(ui, &company);
        return;
    }
    let facts = snapshot.facts.data.as_ref().map(|d| d.value.clone());
    // Releases are the filings' own: without the figures their dates and documents still show.
    if state.page == Page::Earnings {
        if facts.is_none() {
            caption(ui, &waiting_words(&snapshot.facts));
            ui.add_space(8.0);
        }
        earnings::show(ui, &company, facts.as_deref());
        return;
    }
    let Some(facts) = facts else {
        waiting(ui, snapshot.facts.loading, snapshot.facts.error.as_ref());
        return;
    };
    let industry = company
        .industry
        .as_ref()
        .map_or_else(Industry::default, |(code, _)| Industry::from_sic(code));
    match state.page {
        Page::Overview => overview::show(ui, input, &company, &facts, industry),
        Page::Statistics => statement(ui, state, &facts, Statement::Ratios, industry),
        _ => {
            let options: Vec<(usize, &str)> = STATEMENTS
                .into_iter()
                .enumerate()
                .map(|(index, statement)| (index, labels::statement(statement)))
                .collect();
            let shown = state.statement.min(STATEMENTS.len() - 1);
            let mut chosen = shown;
            kit::segmented(
                ui,
                Id::unique("financials-statement"),
                &options,
                &mut chosen,
            );
            if chosen != shown {
                state.statement = chosen;
                state.chosen = None;
            }
            ui.add_space(8.0);
            self::statement(ui, state, &facts, STATEMENTS[chosen], industry);
        }
    }
}

/// A statement's period picker, chart and grid.
fn statement(
    ui: &mut Ui,
    state: &mut FinancialsState,
    facts: &Arc<CompanyFacts>,
    statement: Statement,
    industry: Industry,
) {
    let wanted = state.kind;
    let offered: Vec<PeriodKind> = state
        .tables(facts, statement, industry)
        .iter()
        .map(|(kind, _)| *kind)
        .collect();
    let Some(first) = offered.first().copied() else {
        kit::empty_state(
            ui,
            ui.available_rect_before_wrap(),
            Icon::DocText,
            tr!("No figures to show"),
            tr!("The company's filings hold none of this statement's figures."),
        );
        return;
    };
    let mut kind = wanted
        .filter(|kind| offered.contains(kind))
        .unwrap_or(first);
    let options: Vec<(PeriodKind, &str)> = offered
        .iter()
        .map(|&kind| (kind, labels::period(kind)))
        .collect();
    ui.horizontal(|ui| {
        kit::segmented(ui, Id::unique("financials-period"), &options, &mut kind);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let (Some(currency), false) = (&facts.currency, statement == Statement::Ratios) {
                caption(ui, &tr!("Figures in {currency}", currency = currency));
            }
        });
    });
    if wanted != Some(kind) {
        state.kind = Some(kind);
        state.scroll_to_newest = true;
    }
    let FinancialsState {
        built,
        chosen,
        folded,
        scroll_to_newest,
        ..
    } = state;
    let Some(table) = built
        .as_ref()
        .and_then(|(_, tables)| tables.iter().find(|(k, _)| *k == kind))
        .map(|(_, table)| table)
    else {
        return;
    };
    ui.add_space(8.0);
    grid::chart(ui, table, kind, *chosen);
    ui.add_space(8.0);
    grid::grid(ui, table, kind, chosen, folded, scroll_to_newest);
}

/// What a table that shows without `slot` says about it.
fn waiting_words<T>(slot: &Slot<T>) -> String {
    match &slot.error {
        Some(error) if !slot.loading => message::error(error),
        _ => tr!("Loading filings…").to_owned(),
    }
}

fn caption(ui: &mut Ui, words: &str) {
    ui.label(kit::text(
        words,
        size::SUBHEADLINE,
        kit::REGULAR,
        theme::text_secondary(),
    ));
}

fn header(ui: &mut Ui, input: &Input, company: Option<&CompanyFilings>) {
    let symbol = input.symbol;
    let name = company.map_or(symbol, |company| company.name.as_str());
    ui.label(kit::text(name, 20.0, kit::SEMIBOLD, theme::text_primary()));
    let industry = company
        .and_then(|c| c.industry.as_ref())
        .map(|(_, name)| name);
    let line = match industry {
        Some(industry) => tr!(
            "{symbol} · {industry}",
            symbol = symbol,
            industry = industry
        ),
        None => symbol.to_owned(),
    };
    caption(ui, &line);
    let reported = input.snapshot.facts.data.as_ref().zip(company);
    if let Some(behind) =
        reported.and_then(|(facts, company)| message::behind(&facts.value, company))
    {
        caption(ui, &behind);
    }
    // A failed refresh leaves the older figures on show, and says so.
    let facts = &input.snapshot.facts;
    if let (true, Some(error)) = (facts.data.is_some(), &facts.error) {
        caption(ui, &message::error(error));
    }
}

fn waiting(ui: &mut Ui, loading: bool, error: Option<&degenview_fundamentals::Error>) {
    match error {
        Some(error) if !loading => kit::empty_state(
            ui,
            ui.available_rect_before_wrap(),
            Icon::DocText,
            tr!("Financials unavailable"),
            &message::error(error),
        ),
        _ => kit::loading::message(ui, ui.available_rect_before_wrap(), tr!("Loading filings…")),
    }
}

fn percent(fraction: f64) -> String {
    format!("{:+.1}%", fraction * 100.0).replace('-', "−")
}
