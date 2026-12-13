//! The calls a script makes to show a value, read from its source before anything runs: what the
//! Screener lists as columns and alert filters while no scan has yet, and what it names a run's
//! output by afterwards. A call's `site` is the number runtime output is keyed by
//! (`PlotOutput::id`, `MarkerOutput::id`, `AlertEvent::site`).
//!
//! Calls inside a function's body are not listed: a function's calls run under a prefix of the
//! call that reached them, so one source call is many sites at run time.

use std::collections::HashMap;

use crate::pine::builtins::alert::call::argument;
use crate::pine::outputs::DISPLAY_ALL;
use crate::pine::runtime::value::RuntimeValue;
use crate::pine::syntax::ast::{Argument, Expression, Literal, Statement};
use crate::pine::syntax::traversal::for_each_call_site;

/// What a call shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputKind {
    /// `plot()`: a series.
    Plot,
    /// `plotshape()` or `plotchar()`: a condition drawn as a mark.
    Marker,
    /// `plotarrow()`: a series drawn as arrows.
    Arrow,
    /// `alertcondition()`.
    Condition,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutputSite {
    pub site: usize,
    pub kind: OutputKind,
    /// The `title`, when it is a plain string literal.
    pub title: Option<String>,
    /// The `display` mask, when the script's constants fold to one. `None` is "not known before it
    /// runs", which is shown everywhere like the default.
    pub display: Option<u32>,
    /// The call's place in the source.
    pub offset: usize,
}

impl OutputSite {
    /// The mask the call shows with: the declared one, else everywhere.
    pub fn display_mask(&self) -> u32 {
        self.display.unwrap_or(DISPLAY_ALL)
    }
}

pub(in crate::pine) fn collect(
    statements: &[Statement],
    environment: &HashMap<String, RuntimeValue>,
) -> Vec<OutputSite> {
    let mut sites = Vec::new();
    for statement in statements
        .iter()
        .filter(|statement| !matches!(statement, Statement::Function { .. }))
    {
        for_each_call_site(std::slice::from_ref(statement), &mut |call| {
            if call.method {
                return;
            }
            let kind = match call.name {
                "plot" => OutputKind::Plot,
                "plotshape" | "plotchar" => OutputKind::Marker,
                "plotarrow" => OutputKind::Arrow,
                "alertcondition" => OutputKind::Condition,
                _ => return,
            };
            let title = match argument("title", 1, call.arguments) {
                Some(Argument {
                    value: Expression::Literal(Literal::String(text), _),
                    ..
                }) => Some(text.trim().to_owned()).filter(|text| !text.is_empty()),
                _ => None,
            };
            let display = if kind == OutputKind::Condition {
                None
            } else {
                display_mask(call.arguments, environment)
            };
            sites.push(OutputSite {
                site: call.site,
                kind,
                title,
                display,
                offset: call.range.start.offset,
            });
        });
    }
    sites.sort_by_key(|site| site.offset);
    sites
}

/// The `display` argument, by name: a later position is one no script writes.
fn display_mask(
    arguments: &[Argument],
    environment: &HashMap<String, RuntimeValue>,
) -> Option<u32> {
    let argument = arguments
        .iter()
        .find(|argument| argument.name.as_deref() == Some("display"))?;
    match super::constant_value(&argument.value, environment)? {
        RuntimeValue::Int(mask) => Some(mask as u32),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pine::Limits;
    use crate::pine::compiler::{self, NoLibraries};
    use crate::pine::outputs::{DISPLAY_PANE, DISPLAY_SCREENER};
    use crate::pine::runtime::session::Session;
    use degenview_market_core::Kline;

    fn sites_of(source: &str) -> Vec<OutputSite> {
        compiler::compile(source, Limits::default(), &NoLibraries).output_sites
    }

    #[test]
    fn lists_plots_markers_and_conditions_in_source_order() {
        let sites = sites_of(
            "//@version=6\nindicator(\"t\")\n\
             a = plot(close, \"Close\")\n\
             plotshape(close > open, \"Up\")\n\
             plotarrow(close - open)\n\
             alertcondition(close > open, \"Rising\", \"msg\")\n\
             alert(\"not a condition\")\n",
        );
        let found: Vec<_> = sites
            .iter()
            .map(|site| (site.kind, site.title.as_deref()))
            .collect();
        assert_eq!(
            found,
            vec![
                (OutputKind::Plot, Some("Close")),
                (OutputKind::Marker, Some("Up")),
                (OutputKind::Arrow, None),
                (OutputKind::Condition, Some("Rising")),
            ]
        );
    }

    #[test]
    fn display_folds_through_constants() {
        let sites = sites_of(
            "//@version=6\nindicator(\"t\")\n\
             plot(close, display = display.none)\n\
             plot(close, display = display.all - display.pine_screener)\n\
             plot(close, display = display.pane + display.pine_screener)\n\
             plot(close)\n",
        );
        let masks: Vec<_> = sites.iter().map(|site| site.display).collect();
        assert_eq!(
            masks,
            vec![
                Some(0),
                Some(DISPLAY_ALL & !DISPLAY_SCREENER),
                Some(DISPLAY_PANE | DISPLAY_SCREENER),
                None,
            ]
        );
    }

    #[test]
    fn a_functions_own_calls_are_not_listed() {
        let sites = sites_of(
            "//@version=6\nindicator(\"t\")\nf(x) =>\n    plot(x, \"inside\")\n    x\nplot(f(close), \"outside\")\n",
        );
        assert_eq!(sites.len(), 1);
        assert_eq!(sites[0].title.as_deref(), Some("outside"));
    }

    fn bars(count: usize) -> Vec<Kline> {
        (0..count)
            .map(|index| {
                let price = 10.0 + index as f64;
                Kline {
                    open_time: index as i64 * 86_400_000,
                    open: price,
                    high: price + 1.0,
                    low: price - 1.0,
                    close: price + 0.5,
                    volume: 1.0,
                    close_time: (index as i64 + 1) * 86_400_000 - 1,
                }
            })
            .collect()
    }

    /// The numbers runtime output is keyed by are the ones read here.
    #[test]
    fn sites_are_the_ids_a_run_reports() {
        let source = "//@version=6\nindicator(\"t\")\n\
             plot(close, \"A\")\n\
             plotshape(close > open, \"B\")\n\
             plotarrow(close - open, \"C\")\n\
             alertcondition(close > 0, \"D\", \"fires\")\n";
        let program = compiler::compile(source, Limits::default(), &NoLibraries);
        let sites = program.output_sites.clone();
        assert_eq!(sites.len(), 4);
        let bars = bars(5);
        let mut session = Session::new(
            program,
            Default::default(),
            Limits::default(),
            None,
            compiler::program::SymbolInfo::default(),
            None,
            None,
        );
        session.load_history(&bars, None, None).expect("runs");
        let output = session.output();
        let by_kind = |kind| sites.iter().find(|site| site.kind == kind).unwrap().site;
        assert_eq!(output.plots[0].id, by_kind(OutputKind::Plot));
        assert_eq!(output.markers[0].id, by_kind(OutputKind::Marker));
        assert_eq!(output.arrows[0].id, by_kind(OutputKind::Arrow));
        assert_eq!(
            output.alerts.last().unwrap().site,
            by_kind(OutputKind::Condition)
        );
    }
}
