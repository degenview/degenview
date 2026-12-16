use super::*;
use degenview_fundamentals::{Day, Filing, Reported};

fn filing(accession: &str, accepted_ms: i64) -> Filing {
    Filing {
        accession: accession.into(),
        form: "10-K".into(),
        filed: Day::from_ymd(2025, 2, 1).expect("day"),
        period: Day::from_ymd(2024, 12, 31),
        accepted_ms,
        document: String::new(),
        description: String::new(),
        items: Vec::new(),
    }
}

fn observation(accession: &str, public_ms: i64, value: f64) -> Observation {
    let day = Day::from_ymd(2024, 12, 31).expect("day");
    let reported = Reported {
        value,
        public_ms,
        accession: accession.into(),
        form: "10-K".into(),
        filed: day,
    };
    Observation {
        start: day,
        end: day,
        fiscal_year: 2024,
        fiscal_part: None,
        first: reported.clone(),
        latest: Reported {
            value: value + 1.0,
            ..reported
        },
        derived: false,
        approximate: false,
        concept: None,
    }
}

fn release(report: Option<Filing>) -> ResultsRelease {
    ResultsRelease {
        announcement: None,
        report,
    }
}

#[test]
fn the_report_own_first_figure_is_the_released_one() {
    let release = release(Some(filing("0001-25-1", 1_000)));
    assert_eq!(
        as_released(&release, &observation("0001-25-1", 1_000, 5.0)),
        Some(5.0)
    );
}

#[test]
fn a_figure_stated_before_the_report_counts() {
    let release = release(Some(filing("0001-25-1", 1_000)));
    assert_eq!(
        as_released(&release, &observation("0001-24-9", 900, 5.0)),
        Some(5.0)
    );
}

#[test]
fn a_figure_a_later_filing_filled_in_is_not_released() {
    let release = release(Some(filing("0001-25-1", 1_000)));
    assert_eq!(
        as_released(&release, &observation("0001-25-2", 2_000, 5.0)),
        None
    );
}

#[test]
fn a_release_without_its_report_has_no_released_figure() {
    assert_eq!(
        as_released(&release(None), &observation("0001-25-1", 1_000, 5.0)),
        None
    );
}
