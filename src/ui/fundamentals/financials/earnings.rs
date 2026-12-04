//! Results releases: when each period's figures became public, and what they were.

use crate::i18n::tr;
use crate::model::chart::events::new_york;
use crate::ui::fundamentals::{date, dates_width, figures, labels, link};
use crate::ui::kit::table::{self, col};
use crate::ui::kit::{self, column_chart, size};
use crate::ui::theme;
use degenview_fundamentals::{
    CompanyFacts, CompanyFilings, Day, MetricId, Observation, PeriodKind, ResultsRelease,
};
use eframe::egui::Ui;
use std::collections::HashMap;

const CHART_HEIGHT: f32 = 150.0;
const CHART_QUARTERS: usize = 12;

/// Without `facts` the releases are listed with no figures.
pub(super) fn show(ui: &mut Ui, company: &CompanyFilings, facts: Option<&CompanyFacts>) {
    let releases = company.results();
    let by_end = |metric| facts.map(|facts| facts.by_period_end(metric));
    let eps = by_end(MetricId::EpsDiluted).unwrap_or_default();
    let revenue = by_end(MetricId::Revenue).unwrap_or_default();

    let quarters = facts.map(|facts| facts.series(MetricId::EpsDiluted, PeriodKind::Quarter));
    let quarters = quarters.as_deref().unwrap_or_default();
    let recent = &quarters[quarters.len().saturating_sub(CHART_QUARTERS)..];
    if !recent.is_empty() {
        ui.label(kit::text(
            labels::metric(MetricId::EpsDiluted),
            size::HEADLINE,
            kit::SEMIBOLD,
            theme::text_primary(),
        ));
        let columns: Vec<column_chart::Column> = recent
            .iter()
            .map(|quarter| column_chart::Column {
                label: labels::column(
                    PeriodKind::Quarter,
                    quarter.fiscal_year,
                    quarter.fiscal_part,
                ),
                value: Some(quarter.value()),
                text: figures::metric(MetricId::EpsDiluted, quarter.value()),
            })
            .collect();
        column_chart::show(ui, &columns, CHART_HEIGHT, theme::UP);
        ui.add_space(10.0);
    }

    let dated = dates_width(ui);
    let released = table::texts_width(ui, 100.0, [tr!("Announcement"), tr!("Filing only")]);
    let columns = [
        col(tr!("Reported"), dated, 1.0, false),
        col(tr!("Period ending"), dated, 1.0, false),
        col(labels::metric(MetricId::EpsDiluted), 90.0, 1.0, true),
        col(labels::metric(MetricId::Revenue), 100.0, 1.0, true),
        col(tr!("Released as"), released, 1.0, false),
        col("", 70.0, 0.0, false),
    ];
    table::fill(
        ui,
        "financials-earnings",
        &columns,
        releases.len(),
        |ui, row, column| {
            let release = &releases[row];
            let period = release.period_end();
            let value = |series: &HashMap<Day, Observation>, metric: MetricId| {
                period
                    .and_then(|end| series.get(&end))
                    .and_then(|observation| as_released(release, observation))
                    .map_or_else(|| "—".to_owned(), |value| figures::metric(metric, value))
            };
            let primary = theme::text_primary();
            let secondary = theme::text_secondary();
            match column {
                0 => table::text_cell(ui, &date(new_york(release.public_ms()).0), primary),
                1 => {
                    let period = period.map_or_else(|| "—".to_owned(), date);
                    table::text_cell(ui, &period, secondary);
                }
                2 => table::figure(ui, &value(&eps, MetricId::EpsDiluted), primary),
                3 => table::figure(ui, &value(&revenue, MetricId::Revenue), primary),
                // A filing is never called an announcement.
                4 if release.announcement.is_some() => {
                    table::text_cell(ui, tr!("Announcement"), secondary);
                }
                4 => table::text_cell(ui, tr!("Filing only"), secondary),
                _ => {
                    if let Some(filing) = release.report.as_ref().or(release.announcement.as_ref())
                    {
                        link(ui, &filing.form, &filing.document_url(company.cik));
                    }
                }
            }
        },
    );
}

/// The period's figure as the release's own report stated it, which is what the row names and
/// links. A restatement in a later filing is not what was released, and neither is a figure the
/// report left out and a later one filled in.
fn as_released(release: &ResultsRelease, observation: &Observation) -> Option<f64> {
    let report = release.report.as_ref()?;
    let first = &observation.first;
    (first.accession == report.accession || first.public_ms <= report.accepted_ms)
        .then_some(first.value)
}
