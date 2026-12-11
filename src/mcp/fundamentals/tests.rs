use super::build::{build, metric_name, settled};
use super::*;
use crate::mcp::types::{FigureUnit, SectionStatus, UnavailableReason};
use degenview_fundamentals::{
    Cik, CompanyFilings, CorporateActions, Dataset, Day, Dividend, Error, Filing, MetricId,
    NoCompany, Part, Payment, Provider, Slot, Snapshot, Split, testing,
};
use std::sync::Arc;

fn day(text: &str) -> Day {
    text.parse().expect(text)
}

fn slot<T>(value: T) -> Slot<T> {
    Slot {
        data: Some(Dataset {
            value: Arc::new(value),
            fetched_at_ms: 0,
        }),
        loading: false,
        error: None,
    }
}

fn filing(
    form: &str,
    filed: &str,
    accession: &str,
    period: Option<&str>,
    items: &[&str],
) -> Filing {
    Filing {
        accession: accession.into(),
        form: form.into(),
        filed: day(filed),
        period: period.map(day),
        accepted_ms: day(filed).midnight_utc_ms() + 21 * 3_600_000,
        document: "doc.htm".into(),
        description: form.into(),
        items: items.iter().map(|item| (*item).to_owned()).collect(),
    }
}

fn cash(ex: &str, amount: f64) -> Dividend {
    Dividend {
        id: ex.into(),
        ex_date: day(ex),
        record_date: None,
        payable_date: Some(day(ex).plus(3)),
        payment: Payment::Cash {
            amount,
            currency: Some("USD".into()),
            special: false,
            character: Default::default(),
        },
    }
}

/// Revenue and net income for 2022 to 2025 (revenue grows 10% a year), the 10-K and the 8-K of
/// 2024's results, and quarterly dividends.
fn snapshot() -> Snapshot {
    let revenue = [(2022, 100.0), (2023, 110.0), (2024, 121.0), (2025, 133.1)];
    let income = [(2022, 10.0), (2023, 12.0), (2024, 9.0), (2025, 15.0)];
    let facts = testing::annual_facts(&[("Revenues", &revenue), ("NetIncomeLoss", &income)]);
    let filings = CompanyFilings {
        cik: Cik::new(320_193),
        name: "Apple Inc.".into(),
        industry: Some(("3571".into(), "Electronic Computers".into())),
        filings: vec![
            filing("10-K", "2026-02-01", "k2025", Some("2025-12-31"), &[]),
            filing("8-K", "2026-01-30", "8k-2026", None, &["2.02"]),
            filing("10-K", "2025-02-01", "k2024", Some("2024-12-31"), &[]),
            filing("8-K", "2025-01-30", "8k-2025", None, &["2.02"]),
        ],
    };
    let actions = CorporateActions {
        dividends: ["2025-02-10", "2025-05-12", "2025-08-11", "2025-11-10"]
            .map(|ex| cash(ex, 0.26))
            .to_vec(),
        splits: vec![
            Split {
                id: "s1".into(),
                ex_date: day("2020-08-31"),
                record_date: None,
                payable_date: None,
                old_shares: 1.0,
                new_shares: 4.0,
            },
            Split {
                id: "s2".into(),
                ex_date: day("2023-01-03"),
                record_date: Some(day("2023-01-02")),
                payable_date: None,
                old_shares: 10.0,
                new_shares: 1.0,
            },
        ],
    };
    Snapshot {
        actions: slot(actions),
        filings: slot(filings),
        facts: slot(facts),
    }
}

fn request(sections: &[Section]) -> Request {
    Request {
        sections: sections.to_vec(),
        period: Period::Year,
        max_periods: DEFAULT_PERIODS,
    }
}

fn answer(snapshot: &Snapshot, request: &Request) -> FundamentalsResult {
    build(
        "alpaca".into(),
        "AAPL".into(),
        snapshot,
        request,
        day("2026-03-01"),
    )
}

#[test]
fn a_metric_is_named_by_its_variant_in_snake_case() {
    assert_eq!(metric_name(MetricId::EpsDiluted), "eps_diluted");
    assert_eq!(metric_name(MetricId::Revenue), "revenue");
    assert_eq!(
        metric_name(MetricId::FreeCashFlowMargin),
        "free_cash_flow_margin"
    );
    let names: std::collections::HashSet<String> = MetricId::ALL
        .iter()
        .map(|&metric| metric_name(metric))
        .collect();
    assert_eq!(names.len(), MetricId::ALL.len(), "two metrics share a name");
    for name in &names {
        assert!(
            name.chars().all(|c| c.is_ascii_lowercase() || c == '_') && !name.contains("__"),
            "{name}"
        );
    }
}

#[test]
fn each_dataset_is_asked_for_once() {
    let parts = request(&[
        Section::Overview,
        Section::Income,
        Section::Earnings,
        Section::Dividends,
        Section::Filings,
    ])
    .parts();
    assert_eq!(parts, [Part::Filings, Part::Facts, Part::Actions]);
    assert_eq!(request(&[Section::Dividends]).parts(), [Part::Actions]);
}

#[test]
fn a_request_is_settled_when_the_datasets_it_needs_stopped_loading() {
    let mut snapshot = snapshot();
    snapshot.facts.loading = true;
    assert!(!settled(&snapshot, &request(&[Section::Income])));
    // Dividends do not wait for the SEC.
    assert!(settled(&snapshot, &request(&[Section::Dividends])));
    snapshot.facts.loading = false;
    assert!(settled(&snapshot, &request(&[Section::Income])));
}

#[test]
fn a_statement_has_its_periods_oldest_first_with_growth_aligned_to_them() {
    let mut asked = request(&[Section::Income]);
    asked.max_periods = 3;
    let result = answer(&snapshot(), &asked);
    let income = result.income.expect("income asked for");
    assert_eq!(income.status, SectionStatus::Ready);
    let table = income.data.expect("figures");
    let years: Vec<i32> = table
        .columns
        .iter()
        .map(|column| column.fiscal_year)
        .collect();
    assert_eq!(years, [2023, 2024, 2025]);
    assert_eq!(table.columns[2].period_end.as_deref(), Some("2025-12-31"));
    let revenue = table
        .rows
        .iter()
        .find(|row| row.metric == "revenue")
        .expect("revenue");
    assert_eq!(revenue.unit, FigureUnit::Money);
    assert_eq!(revenue.values, [Some(110.0), Some(121.0), Some(133.1)]);
    let growth: Vec<f64> = revenue.growth.iter().map(|g| g.expect("growth")).collect();
    assert!(growth.iter().all(|g| (g - 0.1).abs() < 1e-9), "{growth:?}");
    // What the company never reported is not a row, not a row of zeros.
    assert!(table.rows.iter().all(|row| row.metric != "ebitda"));
    // Other sections are absent, not empty.
    assert!(result.overview.is_none() && result.dividends.is_none());
}

#[test]
fn a_figure_not_reported_in_a_period_is_null_and_never_zero() {
    let mut snapshot = snapshot();
    // Net income was reported for 2025 only.
    snapshot.facts = slot(testing::annual_facts(&[
        ("Revenues", &[(2024, 121.0), (2025, 133.1)]),
        ("NetIncomeLoss", &[(2025, 15.0)]),
    ]));
    let result = answer(&snapshot, &request(&[Section::Income]));
    let table = result.income.unwrap().data.unwrap();
    let income = table
        .rows
        .iter()
        .find(|row| row.metric == "net_income")
        .expect("row");
    assert_eq!(income.values, [None, Some(15.0)]);
    assert_eq!(income.growth, [None, None]);
}

#[test]
fn the_overview_is_the_latest_figures_with_where_they_came_from() {
    let result = answer(&snapshot(), &request(&[Section::Overview]));
    let overview = result.overview.unwrap().data.unwrap();
    let revenue = overview
        .figures
        .iter()
        .find(|f| f.metric == "revenue")
        .expect("revenue");
    assert_eq!(revenue.value, 133.1);
    assert_eq!(revenue.period_end, "2025-12-31");
    assert_eq!(revenue.fiscal_year, 2025);
    assert_eq!(revenue.form, "10-K");
    assert_eq!(revenue.filed, "2026-02-01");
    assert!(!revenue.derived);
    let company = result.company.expect("company");
    assert_eq!(
        (company.name.as_str(), company.cik.as_str()),
        ("Apple Inc.", "0000320193")
    );
    assert_eq!(company.industry_code.as_deref(), Some("3571"));
    assert_eq!(result.currency.as_deref(), Some("USD"));
    assert_eq!(result.pending, 0);
}

#[test]
fn a_release_shows_the_figures_its_own_report_stated() {
    let result = answer(&snapshot(), &request(&[Section::Earnings]));
    let releases = result.earnings.unwrap().data.unwrap().releases;
    assert_eq!(releases.len(), 2);
    let newest = &releases[0];
    assert_eq!(newest.period_end.as_deref(), Some("2025-12-31"));
    assert_eq!(newest.annual, Some(true));
    assert!(newest.announced);
    assert_eq!(newest.public, "2026-01-30");
    assert_eq!(newest.form.as_deref(), Some("10-K"));
    assert_eq!(newest.revenue, Some(133.1));
    // The facts have no diluted EPS: a dash, not zero.
    assert_eq!(newest.eps_diluted, None);
    assert!(newest.url.as_deref().unwrap().contains("/320193/"));
}

#[test]
fn dividends_come_newest_first_with_the_regular_one_summed_up() {
    let mut asked = request(&[Section::Dividends]);
    asked.max_periods = 3;
    let result = answer(&snapshot(), &asked);
    let data = result.dividends.unwrap().data.unwrap();
    let ex: Vec<&str> = data.dividends.iter().map(|d| d.ex_date.as_str()).collect();
    assert_eq!(ex, ["2025-11-10", "2025-08-11", "2025-05-12"]);
    assert_eq!(data.dividends[0].kind, DividendKind::Cash);
    assert_eq!(data.dividends[0].amount, Some(0.26));
    assert_eq!(data.summary.frequency, Some(DividendFrequency::Quarterly));
    // Today is 2026-03-01: the February 2025 dividend is more than a year old.
    assert!((data.summary.paid_last_year - 0.78).abs() < 1e-9);
    assert_eq!(data.splits.len(), 2);
    assert!(data.splits[0].reverse && !data.splits[1].reverse);
    assert_eq!(data.splits[0].ex_date, "2023-01-03");
    // Company data was not asked for.
    assert!(result.overview.is_none());
}

#[test]
fn filings_are_listed_newest_first_with_a_link() {
    let mut asked = request(&[Section::Filings]);
    asked.max_periods = 2;
    let result = answer(&snapshot(), &asked);
    let filings = result.filings.unwrap().data.unwrap().filings;
    assert_eq!(filings.len(), 2);
    assert_eq!(filings[0].form, "10-K");
    assert_eq!(filings[1].items, ["2.02"]);
    assert!(
        filings[0]
            .url
            .starts_with("https://www.sec.gov/Archives/edgar/data/320193/")
    );
}

#[test]
fn a_section_still_loading_says_so_and_is_counted() {
    let mut snapshot = snapshot();
    snapshot.facts = Slot {
        data: None,
        loading: true,
        error: None,
    };
    let result = answer(
        &snapshot,
        &request(&[Section::Overview, Section::Dividends]),
    );
    let overview = result.overview.unwrap();
    assert_eq!(overview.status, SectionStatus::Loading);
    assert!(overview.data.is_none() && overview.reason.is_none());
    assert_eq!(result.dividends.unwrap().status, SectionStatus::Ready);
    assert_eq!(result.pending, 1);
}

#[test]
fn a_section_that_cannot_be_had_says_why_in_words_the_client_can_act_on() {
    for (error, reason) in [
        (Error::MissingContact, UnavailableReason::SecContactMissing),
        (
            Error::MissingCredentials(Provider::Alpaca),
            UnavailableReason::AlpacaKeysMissing,
        ),
        (
            Error::Unauthorized(Provider::Alpaca),
            UnavailableReason::NotAuthorized,
        ),
        (
            Error::NoCompany(NoCompany::NotListed),
            UnavailableReason::NoSecCompany,
        ),
        (
            Error::NoCompany(NoCompany::NameMismatch),
            UnavailableReason::SecCompanyMismatch,
        ),
        (
            Error::NoCompany(NoCompany::TickerNotClaimed),
            UnavailableReason::SecCompanyMismatch,
        ),
        (
            Error::Network {
                provider: Provider::Sec,
                detail: "secret detail".into(),
            },
            UnavailableReason::Network,
        ),
    ] {
        let snapshot = Snapshot {
            facts: Slot {
                data: None,
                loading: false,
                error: Some(error),
            },
            ..Snapshot::default()
        };
        let result = answer(&snapshot, &request(&[Section::Income]));
        let income = result.income.unwrap();
        assert_eq!(income.status, SectionStatus::Unavailable);
        assert_eq!(income.reason, Some(reason));
        let note = income.note.expect("a note");
        assert!(!note.contains("secret detail"), "{note}");
        assert_eq!(result.pending, 0);
    }
}

#[test]
fn the_error_of_the_filings_a_figure_waits_on_is_the_reason() {
    let snapshot = Snapshot {
        filings: Slot {
            data: None,
            loading: false,
            error: Some(Error::MissingContact),
        },
        ..Snapshot::default()
    };
    let result = answer(&snapshot, &request(&[Section::Overview]));
    assert_eq!(
        result.overview.unwrap().reason,
        Some(UnavailableReason::SecContactMissing)
    );
}

#[test]
fn older_data_is_kept_beside_the_error_of_a_failed_refresh() {
    let mut snapshot = snapshot();
    snapshot.actions.error = Some(Error::RateLimited {
        provider: Provider::Alpaca,
        retry_after: None,
    });
    let dividends = answer(&snapshot, &request(&[Section::Dividends]))
        .dividends
        .unwrap();
    assert_eq!(dividends.status, SectionStatus::Ready);
    assert_eq!(dividends.reason, Some(UnavailableReason::RateLimited));
    assert!(dividends.data.is_some() && dividends.note.is_some());
}

#[test]
fn a_company_whose_facts_stop_short_of_its_newest_report_is_marked_behind() {
    let mut snapshot = snapshot();
    snapshot.facts = slot(testing::annual_facts(&[("Revenues", &[(2023, 110.0)])]));
    let result = answer(&snapshot, &request(&[Section::Overview]));
    let behind = result.behind.expect("behind");
    assert_eq!(behind.figures_reach.as_deref(), Some("2023-12-31"));
    assert_eq!(behind.missing_form, "10-K");
}

#[test]
fn nothing_reported_for_the_periods_is_ready_with_a_note_not_an_error() {
    let mut snapshot = snapshot();
    snapshot.facts = slot(testing::annual_facts(&[("Revenues", &[(2025, 133.1)])]));
    let result = answer(&snapshot, &request(&[Section::BalanceSheet]));
    let balance = result.balance_sheet.unwrap();
    assert_eq!(balance.status, SectionStatus::Ready);
    assert!(balance.data.is_none());
    assert!(balance.note.is_some());
}

#[test]
fn the_result_names_only_the_sections_asked_for() {
    let result = answer(&snapshot(), &request(&[Section::Filings]));
    let json = serde_json::to_value(&result).unwrap();
    let keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert!(keys.contains(&"filings") && !keys.contains(&"income") && !keys.contains(&"overview"));
}

#[test]
fn earnings_whose_figures_are_still_loading_are_loading_with_the_dates_kept() {
    let mut snapshot = snapshot();
    snapshot.facts = Slot {
        data: None,
        loading: true,
        error: None,
    };
    let result = answer(&snapshot, &request(&[Section::Earnings]));
    let earnings = result.earnings.unwrap();
    // A client following `pending` must not stop while the figures are on their way.
    assert_eq!(earnings.status, SectionStatus::Loading);
    assert_eq!(result.pending, 1);
    assert!(earnings.note.unwrap().contains("still loading"));
    let releases = earnings.data.unwrap().releases;
    assert!(!releases.is_empty());
    assert!(
        releases
            .iter()
            .all(|release| release.revenue.is_none() && release.eps_diluted.is_none())
    );
}

#[test]
fn earnings_whose_figures_failed_keep_the_dates_and_say_why() {
    let mut snapshot = snapshot();
    snapshot.facts = Slot {
        data: None,
        loading: false,
        error: Some(Error::MissingContact),
    };
    let result = answer(&snapshot, &request(&[Section::Earnings]));
    let earnings = result.earnings.unwrap();
    assert_eq!(earnings.status, SectionStatus::Ready);
    assert_eq!(earnings.reason, Some(UnavailableReason::SecContactMissing));
    assert!(earnings.note.unwrap().contains("SEC EDGAR"));
    assert_eq!(result.pending, 0);
}

#[test]
fn floating_point_noise_is_rounded_off_the_figures() {
    use super::build::tidy;
    assert_eq!(tidy(2.100_000_000_000_000_5), 2.1);
    assert_eq!(tidy(4.639_999_999_999_999), 4.64);
    assert_eq!(tidy(0.206_521_739_130_434_84), 0.206_521_739);
    // Whole-unit money and what is not a number are left alone.
    assert_eq!(tidy(478_834_000_000.0), 478_834_000_000.0);
    assert!(tidy(f64::NAN).is_nan());
    assert_eq!(tidy(-0.000_000_000_4), 0.0);
}
