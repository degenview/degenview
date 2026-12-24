//! Makes a [`FundamentalsResult`] from what the service holds: the same calls the Financials
//! window makes (`CompanyFacts::table`, `latest`, `CorporateActions::dividend_summary`,
//! `CompanyFilings::results`), written out as plain figures. Pure; nothing here asks for data.

use super::{
    BehindOut, ColumnOut, CompanyOut, DividendOut, DividendSummaryOut, DividendsData, EarningsData,
    FilingOut, FilingsData, FundamentalsResult, LatestFigure, OverviewData, ReleaseOut, Request,
    RowOut, Section, SectionOut, SplitOut, StatementData,
};
use crate::mcp::types::{
    DividendCharacter, DividendFrequency, DividendKind, FigureUnit, SectionStatus,
    UnavailableReason,
};
use crate::model::chart::events::new_york;
use crate::model::fundamentals::as_released;
use degenview_fundamentals::{
    CashCharacter, CompanyFacts, CompanyFilings, CorporateActions, Day, Dividend, Error, Frequency,
    Industry, MetricId, MetricUnit, NoCompany, Observation, Part, Payment, Provider, Slot,
    Snapshot, Split, Statement,
};

/// The figures the overview gives, in the order the Financials window shows them.
const OVERVIEW: [MetricId; 9] = [
    MetricId::Revenue,
    MetricId::NetIncome,
    MetricId::EpsDiluted,
    MetricId::BookValuePerShare,
    MetricId::GrossMargin,
    MetricId::NetMargin,
    MetricId::ReturnOnEquity,
    MetricId::ReturnOnAssets,
    MetricId::DebtToEquity,
];

/// A metric's name on the wire: its variant, snake_case (`EpsDiluted` is `eps_diluted`).
pub fn metric_name(metric: MetricId) -> String {
    let mut name = String::new();
    for (index, letter) in format!("{metric:?}").chars().enumerate() {
        if letter.is_uppercase() {
            if index > 0 {
                name.push('_');
            }
            name.extend(letter.to_lowercase());
        } else {
            name.push(letter);
        }
    }
    name
}

fn unit(unit: MetricUnit) -> FigureUnit {
    match unit {
        MetricUnit::Money => FigureUnit::Money,
        MetricUnit::MoneyPerShare => FigureUnit::MoneyPerShare,
        MetricUnit::Shares => FigureUnit::Shares,
        MetricUnit::Percent => FigureUnit::Percent,
        MetricUnit::Times => FigureUnit::Times,
    }
}

/// Whether every dataset the request needs has stopped loading, with data or an error.
pub fn settled(snapshot: &Snapshot, request: &Request) -> bool {
    request.parts().into_iter().all(|part| !match part {
        Part::Actions => snapshot.actions.loading,
        Part::Filings => snapshot.filings.loading,
        Part::Facts => snapshot.facts.loading,
    })
}

/// What one dataset has to say about a section built from it.
struct Need<'a> {
    has_data: bool,
    loading: bool,
    error: Option<&'a Error>,
}

fn need<T>(slot: &Slot<T>) -> Need<'_> {
    Need {
        has_data: slot.data.is_some(),
        loading: slot.loading,
        error: slot.error.as_ref(),
    }
}

fn reason_of(error: &Error) -> UnavailableReason {
    match error {
        Error::MissingCredentials(Provider::Alpaca) => UnavailableReason::AlpacaKeysMissing,
        Error::MissingCredentials(Provider::Sec) => UnavailableReason::Unknown,
        Error::MissingContact => UnavailableReason::SecContactMissing,
        Error::NoCompany(NoCompany::NotListed) => UnavailableReason::NoSecCompany,
        Error::NoCompany(NoCompany::NameMismatch | NoCompany::TickerNotClaimed) => {
            UnavailableReason::SecCompanyMismatch
        }
        Error::Unauthorized(_) | Error::Forbidden(_) => UnavailableReason::NotAuthorized,
        Error::RateLimited { .. } => UnavailableReason::RateLimited,
        Error::Network { .. } => UnavailableReason::Network,
        Error::Status { .. } | Error::Malformed { .. } | Error::Cache(_) => {
            UnavailableReason::ProviderError
        }
    }
}

/// What to do about a reason. Written here rather than taken from the error, whose text can carry
/// what a provider said.
fn advice(reason: UnavailableReason) -> &'static str {
    match reason {
        UnavailableReason::AlpacaKeysMissing => {
            "Connect Alpaca in DegenView Settings > Market Data > Alpaca (a sign-in, or API keys)."
        }
        UnavailableReason::SecContactMissing => {
            "Save an email address under DegenView Settings > Market Data > SEC EDGAR: the SEC requires one."
        }
        UnavailableReason::NoSecCompany => {
            "The SEC lists no company for this ticker (a fund share class, or a foreign or delisted security)."
        }
        UnavailableReason::SecCompanyMismatch => {
            "The SEC files this ticker under a company that does not match the stock's name (a renamed company, or a ticker passed on), so nothing is shown rather than another company's data."
        }
        UnavailableReason::NotAuthorized => {
            "The provider did not accept the saved keys, or the plan does not include this data."
        }
        UnavailableReason::RateLimited => "The provider is limiting requests; ask again shortly.",
        UnavailableReason::Network => "The provider could not be reached; ask again shortly.",
        UnavailableReason::ProviderError => {
            "The provider's answer could not be used; ask again later."
        }
        UnavailableReason::Unknown => "Nothing was loaded.",
    }
}

struct Judged {
    status: SectionStatus,
    reason: Option<UnavailableReason>,
    note: Option<String>,
}

/// Where a section stands, given the dataset it is made of and the ones it cannot be read
/// without (`support`: the filings name the company, whose industry decides a statement's rows).
fn judge(primary: Need<'_>, support: &[Need<'_>]) -> Judged {
    let missing_input = support.iter().any(|need| !need.has_data && need.loading);
    if primary.has_data && !missing_input {
        // A failed refresh keeps the older data: say so beside it.
        let reason = primary.error.map(reason_of);
        return Judged {
            status: SectionStatus::Ready,
            note: reason.map(|reason| {
                format!(
                    "Showing the last download; refreshing failed. {}",
                    advice(reason)
                )
            }),
            reason,
        };
    }
    if primary.loading || missing_input {
        return Judged {
            status: SectionStatus::Loading,
            reason: None,
            note: Some("Still loading: ask again shortly.".into()),
        };
    }
    let reason = primary
        .error
        .or_else(|| support.iter().find_map(|need| need.error))
        .map_or(UnavailableReason::Unknown, reason_of);
    Judged {
        status: SectionStatus::Unavailable,
        reason: Some(reason),
        note: Some(advice(reason).into()),
    }
}

/// A section from its judgement and, once ready, its figures.
fn section<T>(judged: Judged, data: impl FnOnce() -> Option<T>) -> SectionOut<T> {
    let ready = judged.status == SectionStatus::Ready;
    let data = if ready { data() } else { None };
    let note = match (&judged.note, ready, &data) {
        (None, true, None) => Some("Nothing was reported for these periods.".to_owned()),
        _ => judged.note,
    };
    SectionOut {
        status: judged.status,
        reason: judged.reason,
        note,
        data,
    }
}

/// A figure without the noise of floating-point arithmetic (a quarter derived as a year less nine
/// months comes out as `2.1000000000000005`): rounded to nine decimals. Whole-unit money, far
/// beyond where nine decimals mean anything, is left as it is.
pub(super) fn tidy(value: f64) -> f64 {
    const SCALE: f64 = 1e9;
    if value.is_finite() && value.abs() < 1e6 {
        (value * SCALE).round() / SCALE
    } else {
        value
    }
}

fn day(day: Day) -> String {
    day.to_string()
}

fn latest_figure(metric: MetricId, observation: &Observation) -> LatestFigure {
    LatestFigure {
        metric: metric_name(metric),
        unit: unit(metric.unit()),
        value: tidy(observation.value()),
        period_end: day(observation.end),
        fiscal_year: observation.fiscal_year,
        fiscal_part: observation.fiscal_part,
        filed: day(observation.latest.filed),
        form: observation.latest.form.clone(),
        derived: observation.derived,
    }
}

fn overview(facts: &CompanyFacts) -> Option<OverviewData> {
    let figures: Vec<LatestFigure> = OVERVIEW
        .iter()
        .filter_map(|&metric| Some(latest_figure(metric, &facts.latest(metric)?)))
        .collect();
    (!figures.is_empty()).then_some(OverviewData { figures })
}

fn statement(
    facts: &CompanyFacts,
    statement: Statement,
    industry: Industry,
    request: &Request,
) -> Option<StatementData> {
    let table = facts.table(
        statement.rows(industry),
        request.period.kind(),
        request.max_periods,
    );
    if table.is_empty() {
        return None;
    }
    let columns = table
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| ColumnOut {
            fiscal_year: column.fiscal_year,
            fiscal_part: column.fiscal_part,
            period_end: table
                .rows
                .iter()
                .find_map(|row| row.cells[index].as_ref())
                .map(|cell| day(cell.observation.end)),
        })
        .collect();
    let rows = table
        .rows
        .iter()
        .map(|row| RowOut {
            metric: metric_name(row.metric),
            unit: unit(row.metric.unit()),
            part: row.part,
            values: row
                .cells
                .iter()
                .map(|cell| cell.as_ref().map(|cell| tidy(cell.observation.value())))
                .collect(),
            growth: row
                .cells
                .iter()
                .map(|cell| cell.as_ref().and_then(|cell| cell.growth.map(tidy)))
                .collect(),
            derived_columns: row
                .cells
                .iter()
                .enumerate()
                .filter(|(_, cell)| cell.as_ref().is_some_and(|cell| cell.observation.derived))
                .map(|(index, _)| index)
                .collect(),
        })
        .collect();
    Some(StatementData { columns, rows })
}

fn earnings(
    company: &CompanyFilings,
    facts: Option<&CompanyFacts>,
    request: &Request,
) -> Option<EarningsData> {
    let by_end = |metric| {
        facts
            .map(|facts| facts.by_period_end(metric))
            .unwrap_or_default()
    };
    let (eps, revenue) = (by_end(MetricId::EpsDiluted), by_end(MetricId::Revenue));
    let releases: Vec<ReleaseOut> = company
        .results()
        .into_iter()
        .take(request.max_periods)
        .map(|release| {
            let period = release.period_end();
            let released = |series: &std::collections::HashMap<Day, Observation>| {
                period
                    .and_then(|end| series.get(&end))
                    .and_then(|observation| as_released(&release, observation))
                    .map(tidy)
            };
            let filing = release.report.as_ref().or(release.announcement.as_ref());
            ReleaseOut {
                period_end: period.map(day),
                annual: release.is_annual(),
                public: day(new_york(release.public_ms()).0),
                announced: release.announcement.is_some(),
                form: release.report.as_ref().map(|report| report.form.clone()),
                eps_diluted: released(&eps),
                revenue: released(&revenue),
                url: filing.map(|filing| filing.document_url(company.cik)),
            }
        })
        .collect();
    (!releases.is_empty()).then_some(EarningsData { releases })
}

fn dividend(dividend: &Dividend) -> DividendOut {
    let (kind, amount, currency, special, character, shares_per_share) = match &dividend.payment {
        Payment::Cash {
            amount,
            currency,
            special,
            character,
        } => (
            DividendKind::Cash,
            Some(tidy(*amount)),
            currency.clone(),
            *special,
            Some(match character {
                CashCharacter::Dividend => DividendCharacter::Dividend,
                CashCharacter::ReturnOfCapital => DividendCharacter::ReturnOfCapital,
                CashCharacter::Interest => DividendCharacter::Interest,
            }),
            None,
        ),
        Payment::Stock { shares_per_share } => (
            DividendKind::Stock,
            None,
            None,
            false,
            None,
            Some(*shares_per_share),
        ),
    };
    DividendOut {
        ex_date: day(dividend.ex_date),
        record_date: dividend.record_date.map(day),
        payable_date: dividend.payable_date.map(day),
        kind,
        amount,
        currency,
        special,
        character,
        shares_per_share,
    }
}

fn split(split: &Split) -> SplitOut {
    SplitOut {
        ex_date: day(split.ex_date),
        record_date: split.record_date.map(day),
        payable_date: split.payable_date.map(day),
        old_shares: split.old_shares,
        new_shares: split.new_shares,
        reverse: split.is_reverse(),
    }
}

fn dividends(actions: &CorporateActions, today: Day, request: &Request) -> DividendsData {
    let summary = actions.dividend_summary(today);
    DividendsData {
        summary: DividendSummaryOut {
            paid_last_year: tidy(summary.last_year),
            frequency: summary.frequency.map(|frequency| match frequency {
                Frequency::Monthly => DividendFrequency::Monthly,
                Frequency::Quarterly => DividendFrequency::Quarterly,
                Frequency::SemiAnnual => DividendFrequency::SemiAnnual,
                Frequency::Annual => DividendFrequency::Annual,
            }),
            growth: summary.growth.map(tidy),
            next: summary.next.as_ref().map(dividend),
        },
        dividends: actions
            .dividends
            .iter()
            .rev()
            .take(request.max_periods)
            .map(dividend)
            .collect(),
        splits: actions
            .splits
            .iter()
            .rev()
            .take(request.max_periods)
            .map(split)
            .collect(),
    }
}

fn filings(company: &CompanyFilings, request: &Request) -> FilingsData {
    FilingsData {
        filings: company
            .filings
            .iter()
            .take(request.max_periods)
            .map(|filing| FilingOut {
                accession: filing.accession.clone(),
                form: filing.form.clone(),
                filed: day(filing.filed),
                period: filing.period.map(day),
                items: filing.items.clone(),
                url: filing.document_url(company.cik),
            })
            .collect(),
    }
}

/// The answer to `request` from what `snapshot` holds. `today` is New York's calendar date.
pub fn build(
    source: String,
    symbol: String,
    snapshot: &Snapshot,
    request: &Request,
    today: Day,
) -> FundamentalsResult {
    let company = snapshot.filings.data.as_ref().map(|data| &*data.value);
    let facts = snapshot.facts.data.as_ref().map(|data| &*data.value);
    let actions = snapshot.actions.data.as_ref().map(|data| &*data.value);
    let industry = company
        .and_then(|company| company.industry.as_ref())
        .map_or(Industry::General, |(code, _)| Industry::from_sic(code));

    let mut result = FundamentalsResult {
        source,
        symbol,
        company: company.map(|company| CompanyOut {
            name: company.name.clone(),
            cik: company.cik.to_string(),
            industry_code: company.industry.as_ref().map(|(code, _)| code.clone()),
            industry: company.industry.as_ref().map(|(_, name)| name.clone()),
        }),
        currency: facts.and_then(|facts| facts.currency.clone()),
        behind: company.zip(facts).and_then(|(company, facts)| {
            let missing = facts.missing_report(company)?;
            Some(BehindOut {
                figures_reach: facts.newest_period().map(day),
                missing_form: missing.form.clone(),
                missing_filed: day(missing.filed),
            })
        }),
        overview: None,
        income: None,
        balance_sheet: None,
        cash_flow: None,
        ratios: None,
        earnings: None,
        dividends: None,
        filings: None,
        pending: 0,
    };

    let figures = || judge(need(&snapshot.facts), &[need(&snapshot.filings)]);
    let statements = |which: Statement| {
        section(figures(), || {
            facts.and_then(|facts| statement(facts, which, industry, request))
        })
    };
    let mut pending = 0;
    let mut count =
        |status: SectionStatus| pending += usize::from(status == SectionStatus::Loading);
    for &asked in &request.sections {
        match asked {
            Section::Overview => {
                let out = section(figures(), || facts.and_then(overview));
                count(out.status);
                result.overview = Some(out);
            }
            Section::Income => {
                let out = statements(Statement::Income);
                count(out.status);
                result.income = Some(out);
            }
            Section::BalanceSheet => {
                let out = statements(Statement::BalanceSheet);
                count(out.status);
                result.balance_sheet = Some(out);
            }
            Section::CashFlow => {
                let out = statements(Statement::CashFlow);
                count(out.status);
                result.cash_flow = Some(out);
            }
            Section::Ratios => {
                let out = statements(Statement::Ratios);
                count(out.status);
                result.ratios = Some(out);
            }
            Section::Earnings => {
                // The releases are the filings' own and can be given without the figures; the
                // figures beside them come from the facts, which may still be on their way.
                let mut out = section(judge(need(&snapshot.filings), &[]), || {
                    company.and_then(|company| earnings(company, facts, request))
                });
                if out.status == SectionStatus::Ready && facts.is_none() {
                    if snapshot.facts.loading {
                        // Nulls here would read as figures the reports did not state.
                        out.status = SectionStatus::Loading;
                        out.note = Some(
                            "The release dates are here; earnings per share and revenue are still loading: ask again."
                                .into(),
                        );
                    } else if let Some(error) = &snapshot.facts.error {
                        let reason = reason_of(error);
                        out.reason = out.reason.or(Some(reason));
                        out.note = Some(format!(
                            "The release dates are here; earnings per share and revenue could not be loaded. {}",
                            advice(reason)
                        ));
                    }
                }
                count(out.status);
                result.earnings = Some(out);
            }
            Section::Dividends => {
                let out = section(judge(need(&snapshot.actions), &[]), || {
                    actions.map(|actions| dividends(actions, today, request))
                });
                count(out.status);
                result.dividends = Some(out);
            }
            Section::Filings => {
                let out = section(judge(need(&snapshot.filings), &[]), || {
                    company.map(|company| filings(company, request))
                });
                count(out.status);
                result.filings = Some(out);
            }
        }
    }
    result.pending = pending;
    result
}
