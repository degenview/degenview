//! What the compiled program says of its requests: fixed when the session is built.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::compiler::program::CompiledProgram;
use crate::runtime::security_slice::{self, ExpressionKey, Slices};
use crate::syntax::ast::Expression;
use degenview_market_core::Kline;
use degenview_market_core::market::bucket::Grid;

/// Which of the program's requests need what, read off its statements and its libraries'.
pub(crate) struct RequestPlan {
    /// For each `request.security` expression, the statements that compute the script variables it
    /// reads, run on the requested series before it (`security_slice`).
    pub(super) slices: Slices,
    /// The request expressions that also run on the chart (`security_slice::changing_requests`).
    /// Empty for most scripts.
    pub(super) changing: HashMap<Option<String>, HashSet<ExpressionKey>>,
    /// Whether the series now running logs its confirmed bars (`RunningSeries::bars`) and the chart
    /// when its bars open (`Requests::bar_opens`).
    pub(crate) keeps_bars: bool,
    /// Whether the candles of a series are kept ahead of the run (`RunningSeries::known`): only for
    /// a `request.security` whose `lookahead` is not literally off.
    pub(super) keeps_known: bool,
}

impl RequestPlan {
    /// The plan of `program`, for a chart whose market cuts its buckets on `grid`.
    pub(super) fn of(program: &CompiledProgram, grid: Grid) -> Self {
        Self {
            slices: security_slice::build(&program.statements, &program.imports),
            changing: security_slice::changing_requests(&program.statements, &program.imports),
            // A call a script skips is replayed from the log (`request.security`), and a stock's
            // periods are named by the first bar the series has in them (`timeframe.change`).
            keeps_bars: calls(program, "request.security")
                || calls(program, "request.security_lower_tf")
                || (grid != Grid::Utc && calls(program, "timeframe.change")),
            keeps_known: looks_ahead(program),
        }
    }

    /// `RunningSeries::known` of a chart loaded with `bars` and the `live` one that follows them.
    pub(crate) fn known_ahead(
        &self,
        bars: &[Kline],
        live: Option<&Kline>,
    ) -> Option<Arc<Vec<Kline>>> {
        self.keeps_known
            .then(|| Arc::new(bars.iter().chain(live).cloned().collect()))
    }
}

/// Whether the script, or a library it imports, calls `function` anywhere (in a function body or a
/// block too). Read off the parsed calls, so the way the call is spelled cannot hide it.
fn calls(program: &CompiledProgram, function: &str) -> bool {
    let mut found = false;
    crate::syntax::traversal::for_each_call(&program.statements, &mut |name, _| {
        found |= name == function;
    });
    found
        || program.imports.iter().any(|import| {
            import
                .library
                .as_deref()
                .is_some_and(|library| calls(library, function))
        })
}

/// Whether a `request.security` call, in the script or an imported library, may read its
/// higher-timeframe bar ahead: its `lookahead` is given and is not literally `barmerge.lookahead_off`.
fn looks_ahead(program: &CompiledProgram) -> bool {
    const LOOKAHEAD_POSITION: usize = 4;
    let mut found = false;
    crate::syntax::traversal::for_each_call_with_args(
        &program.statements,
        &mut |name, arguments, _| {
            if name != "request.security" {
                return;
            }
            let mut position = 0;
            let lookahead = arguments.iter().find_map(|argument| {
                let at = position;
                if argument.name.is_none() {
                    position += 1;
                }
                match argument.name.as_deref() {
                    Some("lookahead") => Some(&argument.value),
                    None if at == LOOKAHEAD_POSITION => Some(&argument.value),
                    _ => None,
                }
            });
            found |= lookahead.is_some_and(|value| {
                !matches!(value, Expression::Identifier(name, _) if name == "barmerge.lookahead_off")
            });
        },
    );
    found
        || program
            .imports
            .iter()
            .any(|import| import.library.as_deref().is_some_and(looks_ahead))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler::{self, NoLibraries};
    use crate::syntax::token::Limits;

    fn finds(body: &str) -> bool {
        let source = format!("//@version=6\nindicator(\"T\")\n{body}\n");
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        calls(&program, "request.security")
    }

    fn looks(arguments: &str) -> bool {
        let source = format!(
            "//@version=6\nindicator(\"T\")\nplot(request.security(syminfo.tickerid, \"D\", close{arguments}))\n"
        );
        let program = compiler::compile(&source, Limits::default(), &NoLibraries);
        assert!(program.is_valid(), "{:?}", program.diagnostics);
        looks_ahead(&program)
    }

    #[test]
    fn a_request_looks_ahead_unless_its_lookahead_is_literally_off() {
        assert!(!looks(""));
        assert!(!looks(", lookahead = barmerge.lookahead_off"));
        assert!(!looks(", barmerge.gaps_off, barmerge.lookahead_off"));
        assert!(looks(", lookahead = barmerge.lookahead_on"));
        assert!(looks(", barmerge.gaps_off, barmerge.lookahead_on"));
        assert!(looks(
            ", lookahead = true ? barmerge.lookahead_off : barmerge.lookahead_on"
        ));
    }

    #[test]
    fn a_request_is_found_however_it_is_written_and_wherever_it_sits() {
        let call = "request.security(syminfo.tickerid, \"D\", close)";
        assert!(finds(&format!("plot({call})")));
        assert!(finds(
            "plot(request . security(syminfo.tickerid, \"D\", close))"
        ));
        assert!(finds(&format!("daily() =>\n    {call}\nplot(daily())")));
        assert!(finds(&format!("x = close > open ? {call} : 0.0\nplot(x)")));
        assert!(!finds("plot(close)"));
        assert!(!finds(
            "// request.security is not called here\nplot(close)"
        ));
    }
}
