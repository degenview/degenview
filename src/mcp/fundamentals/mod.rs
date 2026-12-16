//! `degenview_get_fundamentals`: a company's figures as the Financials window shows them, for a
//! client to read. The figures are the app's own cache of SEC EDGAR and Alpaca data
//! (`host::fundamentals`); this is what a client asks for ([`Request`]) and what it gets back,
//! and [`build`] makes one from the other. Free of egui and HTTP. Needs no app thread: the tool
//! asks the shared service and waits on its own thread (`tools`).

pub mod build;
pub mod tools;

use crate::mcp::types::{
    DividendCharacter, DividendFrequency, DividendKind, FigureUnit, SectionStatus,
    UnavailableReason,
};
use degenview_fundamentals::{Part, PeriodKind};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The most periods or items a section returns, which is the Financials window's own limit.
pub const MAX_PERIODS: usize = 20;
/// What a section returns when the client does not say.
pub const DEFAULT_PERIODS: usize = 8;

/// A part of the Financials window a client can ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    /// The latest figures: revenue, earnings, margins, returns, debt.
    Overview,
    /// The income statement by period.
    Income,
    /// The balance sheet by period.
    BalanceSheet,
    /// The cash flow statement by period.
    CashFlow,
    /// Ratios by period: margins, returns, liquidity, debt.
    Ratios,
    /// Results releases: when each became public, with its earnings per share and revenue.
    Earnings,
    /// Dividends and splits, with the dividend summed up.
    Dividends,
    /// The newest SEC filings.
    Filings,
}

impl Section {
    /// Which datasets the section is made from. Figures need the SEC's company, which the
    /// filings name, so they ask for both as the Financials window does.
    pub fn parts(self) -> &'static [Part] {
        match self {
            Self::Overview
            | Self::Income
            | Self::BalanceSheet
            | Self::CashFlow
            | Self::Ratios
            | Self::Earnings => &[Part::Filings, Part::Facts],
            Self::Dividends => &[Part::Actions],
            Self::Filings => &[Part::Filings],
        }
    }
}

/// How long the periods a statement's columns are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Period {
    Quarter,
    Year,
    /// The twelve months ending with each quarter.
    TrailingTwelveMonths,
}

impl Period {
    pub fn kind(self) -> PeriodKind {
        match self {
            Self::Quarter => PeriodKind::Quarter,
            Self::Year => PeriodKind::Year,
            Self::TrailingTwelveMonths => PeriodKind::TrailingTwelveMonths,
        }
    }
}

/// What a client asked, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    /// Each at most once, in the order asked.
    pub sections: Vec<Section>,
    pub period: Period,
    pub max_periods: usize,
}

impl Request {
    /// The datasets to ask the service for, each once.
    pub fn parts(&self) -> Vec<Part> {
        let mut parts = Vec::new();
        for part in self.sections.iter().flat_map(|section| section.parts()) {
            if !parts.contains(part) {
                parts.push(*part);
            }
        }
        parts
    }
}

/// One section of the answer: its figures, or why there are none.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SectionOut<T> {
    pub status: SectionStatus,
    /// Why there is nothing to show, for `unavailable`; also set when `data` is older data and
    /// the last refresh failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<UnavailableReason>,
    /// What to do about it, or what to know about the figures.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Present when `ready`; also for `earnings` still `loading`, where it holds the release dates
    /// and the figures beside them are null only until they arrive.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<T>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct CompanyOut {
    /// Its name as the SEC writes it.
    pub name: String,
    /// The SEC's ten-digit company key.
    pub cik: String,
    /// The Standard Industrial Classification code, and its name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub industry_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub industry: Option<String>,
}

/// Facts that stop short of the newest filing.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct BehindOut {
    /// The last period the figures reach, `YYYY-MM-DD`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub figures_reach: Option<String>,
    /// The newest report not in them: its form and filing day.
    pub missing_form: String,
    pub missing_filed: String,
}

/// The latest value of one metric.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LatestFigure {
    /// The metric's name, snake_case (`revenue`, `eps_diluted`, `net_margin`).
    pub metric: String,
    pub unit: FigureUnit,
    /// In the reporting currency (`currency`), a percent for `percent`, shares for `shares`.
    pub value: f64,
    pub period_end: String,
    pub fiscal_year: i32,
    /// Set when the figure covers the twelve months ending with that quarter (1 to 4) rather than
    /// a fiscal year; it is never one quarter's figure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fiscal_part: Option<u8>,
    /// The day of the filing that stated it, and its form.
    pub filed: String,
    pub form: String,
    /// Worked out from other figures rather than stated.
    pub derived: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct OverviewData {
    /// Twelve months or a year, never one quarter; a figure the company stopped reporting is left out.
    pub figures: Vec<LatestFigure>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ColumnOut {
    /// The calendar year the fiscal year ends in.
    pub fiscal_year: i32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fiscal_part: Option<u8>,
    /// The last day of the period, `YYYY-MM-DD`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_end: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct RowOut {
    pub metric: String,
    pub unit: FigureUnit,
    /// A part of the row above it rather than a line of its own.
    pub part: bool,
    /// One per column; null where nothing was reported.
    pub values: Vec<Option<f64>>,
    /// The change from the same period a year before, as a fraction (0.1 is +10%); null where there is none.
    pub growth: Vec<Option<f64>>,
    /// Indexes of columns whose figure was worked out from others rather than stated.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub derived_columns: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StatementData {
    /// Oldest first.
    pub columns: Vec<ColumnOut>,
    pub rows: Vec<RowOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ReleaseOut {
    /// The last day of the period reported, once the report says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period_end: Option<String>,
    /// Whether it was a year's report rather than an interim one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annual: Option<bool>,
    /// The day results became public: the announcement, else the report.
    pub public: String,
    /// True when an 8-K announced them; false when only the periodic report is known, which is
    /// never called an announcement.
    pub announced: bool,
    /// The report's form (`10-K`, `10-Q`) once filed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub form: Option<String>,
    /// Diluted earnings per share as that report first stated it; null if it did not.
    pub eps_diluted: Option<f64>,
    /// Revenue as that report first stated it; null if it did not.
    pub revenue: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct EarningsData {
    /// Newest first.
    pub releases: Vec<ReleaseOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DividendOut {
    pub ex_date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payable_date: Option<String>,
    pub kind: DividendKind,
    /// Per share, as paid then (not restated for later splits). Cash only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub amount: Option<f64>,
    /// The provider names none for most.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// A special dividend. Cash only.
    pub special: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub character: Option<DividendCharacter>,
    /// New shares per share held. Stock only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shares_per_share: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SplitOut {
    pub ex_date: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record_date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub payable_date: Option<String>,
    /// `new_shares` for every `old_shares`.
    pub old_shares: f64,
    pub new_shares: f64,
    pub reverse: bool,
}

/// Regular cash dividends summed up, restated for later splits so years compare.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DividendSummaryOut {
    /// Paid per share in the 365 days to today.
    pub paid_last_year: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequency: Option<DividendFrequency>,
    /// Growth of the yearly total, as a fraction.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub growth: Option<f64>,
    /// The next announced dividend, if one is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<DividendOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DividendsData {
    pub summary: DividendSummaryOut,
    /// Newest first.
    pub dividends: Vec<DividendOut>,
    /// Newest first.
    pub splits: Vec<SplitOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FilingOut {
    pub accession: String,
    /// As filed: `10-K`, `8-K`, `10-Q/A`.
    pub form: String,
    pub filed: String,
    /// The period it reports on, if it names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub period: Option<String>,
    /// The items of an 8-K (`2.02`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<String>,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FilingsData {
    /// Newest first.
    pub filings: Vec<FilingOut>,
}

/// What `degenview_get_fundamentals` returns. A section is present only when asked for.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FundamentalsResult {
    /// The market's source, as `degenview_search_symbols` names it.
    pub source: String,
    pub symbol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub company: Option<CompanyOut>,
    /// What the statements' money figures are in, as the company reports.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub currency: Option<String>,
    /// Set when the figures stop short of the company's newest report.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub behind: Option<BehindOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overview: Option<SectionOut<OverviewData>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub income: Option<SectionOut<StatementData>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance_sheet: Option<SectionOut<StatementData>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cash_flow: Option<SectionOut<StatementData>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ratios: Option<SectionOut<StatementData>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub earnings: Option<SectionOut<EarningsData>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dividends: Option<SectionOut<DividendsData>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filings: Option<SectionOut<FilingsData>>,
    /// How many requested sections are still loading: ask again for them.
    pub pending: usize,
}

#[cfg(test)]
mod tests;
