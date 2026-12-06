//! What the summary shows, worked out from a snapshot: built when the data, the price, the day or
//! the chosen statement changes, not each frame.

use crate::i18n::tr;
use crate::model::chart::events::new_york;
use crate::model::watchlist::quote::compact_number;
use crate::ui::fundamentals::{date, figures, labels, message};
use crate::ui::kit::series_chart::{Mark, Series};
use crate::ui::theme;
use degenview_fundamentals::{
    CompanyFacts, CompanyFilings, CorporateActions, Day, MetricId, PeriodKind, Snapshot, Statement,
    StatementRow, Unavailable, ValuationId, ValuationInput, valuation,
};

/// The most periods a chart holds in a sidebar.
const PERIODS: usize = 5;

/// A name and its figure, or why there is none.
pub struct Stat {
    pub name: &'static str,
    pub value: Result<String, &'static str>,
}

/// Periods and the series over them.
#[derive(Default)]
pub struct Chart {
    pub labels: Vec<String>,
    pub series: Vec<Series>,
}

pub struct Dividends {
    /// The share of net income paid out, in percent.
    pub payout: Option<f64>,
    pub rows: Vec<Stat>,
}

#[derive(Default)]
pub struct Model {
    /// Said where the figures stop short of the newest report.
    pub behind: Option<String>,
    /// Empty until the company's figures are known.
    pub stats: Vec<Stat>,
    pub earnings: Chart,
    /// `None` until the corporate actions are known; empty rows when there is no dividend.
    pub dividends: Option<Dividends>,
    pub statement: Chart,
}

/// What a model is built from.
#[derive(Clone, Copy)]
pub struct Input<'a> {
    pub snapshot: &'a Snapshot,
    /// The last price and its currency.
    pub price: Option<(f64, &'a str)>,
    /// The date in New York.
    pub today: Day,
}

impl Model {
    pub fn build(input: &Input, statement: Statement, kind: PeriodKind) -> Self {
        let company = input.snapshot.filings.data.as_ref().map(|d| &*d.value);
        let facts = input.snapshot.facts.data.as_ref().map(|d| &*d.value);
        let actions = input.snapshot.actions.data.as_ref().map(|d| &*d.value);
        Self {
            behind: facts
                .zip(company)
                .and_then(|(facts, company)| message::behind(facts, company)),
            stats: company.map_or_else(Vec::new, |company| stats(input, company, facts, actions)),
            earnings: facts.map_or_else(Chart::default, earnings),
            dividends: actions.map(|actions| dividends(input, actions, facts)),
            statement: facts.map_or_else(Chart::default, |facts| {
                statement_chart(facts, statement, kind)
            }),
        }
    }
}

fn reported(value: Option<String>) -> Result<String, &'static str> {
    value.ok_or_else(|| labels::unavailable(Unavailable::NotReported))
}

/// The newest release's date, from the filings alone, then what needs the figures.
fn stats(
    input: &Input,
    company: &CompanyFilings,
    facts: Option<&CompanyFacts>,
    actions: Option<&CorporateActions>,
) -> Vec<Stat> {
    let results = company.results().first().map(|release| Stat {
        // A filing is never called an announcement.
        name: if release.announcement.is_some() {
            tr!("Last earnings report")
        } else {
            tr!("Results filed")
        },
        value: Ok(date(new_york(release.public_ms()).0)),
    });
    let Some(facts) = facts else {
        return results.into_iter().collect();
    };
    let values = valuation(&ValuationInput {
        facts,
        filings: company,
        actions,
        price: input.price,
        today: input.today,
    });
    let valued = |wanted: ValuationId, name: &'static str| {
        let value = values
            .iter()
            .find(|(id, _)| *id == wanted)
            .map(|(_, value)| *value)
            .unwrap_or(Err(Unavailable::NotReported));
        Stat {
            name,
            value: value
                .map(|value| figures::valuation(wanted, value))
                .map_err(|reason| {
                    labels::valuation_reason(wanted, reason, input.snapshot.actions.loading)
                }),
        }
    };
    let latest = |metric: MetricId, name: &'static str| Stat {
        name,
        value: reported(
            facts
                .latest(metric)
                .map(|latest| figures::metric(metric, latest.value())),
        ),
    };
    results
        .into_iter()
        .chain([
            valued(ValuationId::MarketCap, tr!("Market capitalization")),
            valued(ValuationId::DividendYield, tr!("Dividend yield")),
            valued(ValuationId::PriceToEarnings, tr!("Price to earnings")),
            latest(MetricId::EpsBasic, tr!("Basic EPS")),
            latest(MetricId::SharesOutstanding, tr!("Shares outstanding")),
        ])
        .collect()
}

fn earnings(facts: &CompanyFacts) -> Chart {
    let quarters = facts.series(MetricId::EpsDiluted, PeriodKind::Quarter);
    let recent = &quarters[quarters.len().saturating_sub(PERIODS)..];
    Chart {
        labels: recent
            .iter()
            .map(|q| labels::column(PeriodKind::Quarter, q.fiscal_year, q.fiscal_part))
            .collect(),
        series: vec![Series {
            name: labels::metric(MetricId::EpsDiluted).to_owned(),
            colour: theme::WIN,
            mark: Mark::Dot,
            values: recent.iter().map(|q| Some(q.value())).collect(),
            texts: recent
                .iter()
                .map(|q| figures::metric(MetricId::EpsDiluted, q.value()))
                .collect(),
            own_scale: false,
        }],
    }
}

fn dividends(input: &Input, actions: &CorporateActions, facts: Option<&CompanyFacts>) -> Dividends {
    if actions.dividends.is_empty() {
        return Dividends {
            payout: None,
            rows: Vec::new(),
        };
    }
    let summary = actions.dividend_summary(input.today);
    let mut rows = Vec::new();
    if let Some((price, _)) = input.price.filter(|(price, _)| *price > 0.0) {
        rows.push(Stat {
            name: tr!("Dividend yield"),
            value: Ok(format!("{:.2}%", summary.last_year / price * 100.0)),
        });
    }
    if let Some(last) = &summary.last {
        rows.push(Stat {
            name: tr!("Last dividend amount"),
            value: Ok(labels::dividend_amount(&last.payment)),
        });
        rows.push(Stat {
            name: tr!("Last ex-dividend date"),
            value: Ok(date(last.ex_date)),
        });
        rows.push(Stat {
            name: tr!("Last payment date"),
            value: reported(last.payable_date.map(date)),
        });
    }
    if let Some(next) = &summary.next {
        rows.push(Stat {
            name: tr!("Next ex-dividend date"),
            value: Ok(date(next.ex_date)),
        });
        rows.push(Stat {
            name: tr!("Amount"),
            value: Ok(labels::dividend_amount(&next.payment)),
        });
    }
    Dividends {
        payout: facts
            .and_then(|facts| facts.latest(MetricId::PayoutRatio))
            .map(|latest| latest.value()),
        rows,
    }
}

/// The figures a statement is summed up by, how each is drawn and in what colour.
fn drawn(statement: Statement) -> &'static [(MetricId, Mark, eframe::egui::Color32)] {
    use MetricId as M;
    match statement {
        Statement::Income | Statement::Ratios => &[
            (M::Revenue, Mark::Bar, theme::WIN),
            (M::NetIncome, Mark::Bar, theme::ORANGE),
            (M::NetMargin, Mark::Line, theme::ACCENT),
        ],
        Statement::BalanceSheet => &[
            (M::TotalAssets, Mark::Bar, theme::WIN),
            (M::TotalLiabilities, Mark::Bar, theme::ORANGE),
            (M::LiabilitiesToAssets, Mark::Line, theme::ACCENT),
        ],
        Statement::CashFlow => &[
            (M::OperatingCashFlow, Mark::Line, theme::ACCENT),
            (M::InvestingCashFlow, Mark::Line, theme::WIN),
            (M::FinancingCashFlow, Mark::Line, theme::ORANGE),
        ],
    }
}

fn statement_chart(facts: &CompanyFacts, statement: Statement, kind: PeriodKind) -> Chart {
    let wanted = drawn(statement);
    let rows: Vec<StatementRow> = wanted
        .iter()
        .map(|&(metric, ..)| StatementRow {
            metric,
            part: false,
        })
        .collect();
    let table = facts.table(&rows, kind, PERIODS);
    let series = wanted
        .iter()
        .filter_map(|&(metric, mark, colour)| {
            let row = table.rows.iter().find(|row| row.metric == metric)?;
            let values: Vec<Option<f64>> = row
                .cells
                .iter()
                .map(|cell| cell.as_ref().map(|cell| cell.observation.value()))
                .collect();
            Some(Series {
                name: labels::metric(metric).to_owned(),
                colour,
                mark,
                texts: values
                    .iter()
                    .map(|value| value.map_or_else(String::new, |v| figures::metric(metric, v)))
                    .collect(),
                values,
                // A percentage beside money is read on hover, not off the money's figures.
                own_scale: metric.unit() == degenview_fundamentals::MetricUnit::Percent,
            })
        })
        .collect();
    Chart {
        labels: table
            .columns
            .iter()
            .map(|column| labels::column(kind, column.fiscal_year, column.fiscal_part))
            .collect(),
        series,
    }
}

/// How the figures at a money chart's right edge are written.
pub fn axis(value: f64) -> String {
    let sign = if value < 0.0 { "−" } else { "" };
    format!("{sign}{}", compact_number(value.abs()))
}
