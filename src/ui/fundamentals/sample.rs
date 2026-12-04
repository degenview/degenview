//! A sample company for the tests of the views that show one: nine years of income figures, a
//! results release, its annual report and a year of quarterly dividends.

use degenview_fundamentals::{
    Cik, CompanyFilings, CorporateActions, Dataset, Day, Dividend, Filing, Payment, Slot, Snapshot,
    testing,
};
use std::sync::Arc;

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

fn day(text: &str) -> Day {
    text.parse().expect(text)
}

pub(crate) fn snapshot() -> Snapshot {
    let years: Vec<i32> = (2017..=2025).collect();
    let grow = |from: f64, by: f64| -> Vec<(i32, f64)> {
        years
            .iter()
            .enumerate()
            .map(|(i, &y)| (y, (from + by * i as f64) * 1e9))
            .collect()
    };
    let concepts = [
        ("Revenues", grow(229.0, 22.0)),
        ("CostOfRevenue", grow(141.0, 9.0)),
        ("OperatingExpenses", grow(26.0, 4.0)),
        ("ResearchAndDevelopmentExpense", grow(11.0, 2.5)),
        ("OperatingIncomeLoss", grow(61.0, 7.0)),
        ("NetIncomeLoss", grow(-12.0, 13.0)),
    ];
    let concepts: Vec<(&str, &[(i32, f64)])> = concepts
        .iter()
        .map(|(tag, values)| (*tag, values.as_slice()))
        .collect();
    let filing = |form: &str, filed: &str, accepted: &str, items: &[&str]| Filing {
        accession: format!("{form}-{filed}"),
        form: form.into(),
        filed: day(filed),
        period: day("2025-12-31").into(),
        accepted_ms: day(accepted).midnight_utc_ms() + 21 * 3_600_000,
        document: "doc.htm".into(),
        description: form.into(),
        items: items.iter().map(|item| (*item).to_owned()).collect(),
    };
    let mut release = filing("8-K", "2026-01-29", "2026-01-29", &["2.02"]);
    release.period = None;
    let dividends = ["2025-02-10", "2025-05-12", "2025-08-11", "2025-11-10"]
        .map(|ex| Dividend {
            id: ex.into(),
            ex_date: day(ex),
            record_date: None,
            payable_date: Some(day(ex).plus(3)),
            payment: Payment::Cash {
                amount: 0.26,
                currency: Some("USD".into()),
                special: false,
                character: Default::default(),
            },
        })
        .to_vec();
    Snapshot {
        actions: slot(CorporateActions {
            dividends,
            splits: Vec::new(),
        }),
        filings: slot(CompanyFilings {
            cik: Cik::new(320_193),
            name: "Apple Inc.".into(),
            industry: Some(("3571".into(), "Electronic Computers".into())),
            filings: vec![filing("10-K", "2026-01-30", "2026-01-30", &[]), release],
        }),
        facts: slot(testing::annual_facts(&concepts)),
    }
}
