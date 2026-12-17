//! One headless run of a strategy over a series of bars.

use crate::store::scripts::registry::LibraryRegistry;
use degenview_market_core::{Kline, Timeframe};
use degenview_pine::compiler::program::{CompiledProgram, InputValue, SymbolInfo};
use degenview_pine::compiler::{self};
use degenview_pine::runtime::session::{RunError, Session};
use degenview_pine::runtime::support::SecurityDataProvider;
use degenview_pine::strategy::magnifier::Magnifier;
use degenview_pine::strategy::{CommissionType, QuantityType, StrategyReport, StrategySettings};
use degenview_pine::syntax::token::{
    Diagnostic, DiagnosticCategory, DiagnosticSeverity, Limits, SourceRange,
};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

/// Settings that replace what the script's `strategy()` call declares; `None` keeps the script's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingOverrides {
    pub initial_capital: Option<f64>,
    pub quantity: Option<(QuantityType, f64)>,
    /// Commission as a percentage of the order's value; it also makes the commission a percentage.
    pub commission_percent: Option<f64>,
    pub slippage_ticks: Option<usize>,
    pub pyramiding: Option<usize>,
    pub process_orders_on_close: Option<bool>,
}

impl SettingOverrides {
    fn apply(&self, settings: &mut StrategySettings) {
        if let Some(capital) = self.initial_capital {
            settings.initial_capital = capital;
        }
        if let Some((kind, value)) = self.quantity {
            settings.quantity_type = kind;
            settings.quantity_value = value;
        }
        if let Some(percent) = self.commission_percent {
            settings.commission_type = CommissionType::Percent;
            settings.commission_value = percent;
        }
        if let Some(ticks) = self.slippage_ticks {
            settings.slippage = ticks;
        }
        if let Some(pyramiding) = self.pyramiding {
            settings.pyramiding = pyramiding;
        }
        if let Some(on_close) = self.process_orders_on_close {
            settings.process_orders_on_close = on_close;
        }
    }
}

fn failure(code: &str, category: DiagnosticCategory, message: &str) -> Diagnostic {
    Diagnostic::error(code, category, message, SourceRange::ZERO)
}

/// Compiles `source`, which must be a valid `strategy()` script.
pub fn compile_strategy(source: &str) -> Result<CompiledProgram, Diagnostic> {
    let program = compiler::compile(source, Limits::default(), &LibraryRegistry);
    if let Some(error) = program
        .diagnostics
        .iter()
        .find(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
    {
        return Err(error.clone());
    }
    if program.declaration.strategy.is_none() {
        return Err(failure(
            "BACKTEST001",
            DiagnosticCategory::Semantic,
            "This script is not a strategy",
        ));
    }
    Ok(program)
}

/// A finished run: the strategy's report, and what its prices were counted in.
pub struct Run {
    pub report: StrategyReport,
    /// What one point of the price is worth on one contract, in the account's currency.
    pub point_value: f64,
    /// The market's tick (`syminfo.mintick`): its own where known, else read off the bars. A
    /// fill's slippage is this many times the slippage ticks.
    pub mintick: f64,
}

/// Runs `program` over `bars` and returns its report. The program is cloned, so the same compiled
/// script serves every run; `overrides` patch the clone's declared settings before the broker is
/// built from them. The job runs [`run_stopping`]; tests read a whole run through this.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn run_one(
    program: &CompiledProgram,
    inputs: HashMap<String, InputValue>,
    symbol: SymbolInfo,
    timeframe: Timeframe,
    bars: &[Kline],
    overrides: &SettingOverrides,
    security: Option<Box<dyn SecurityDataProvider>>,
    cancel: Arc<AtomicBool>,
) -> Result<Run, Diagnostic> {
    run_stopping(
        program, inputs, symbol, timeframe, bars, overrides, security, cancel, None, None,
    )
    .map(|(run, _)| run)
}

/// [`run_one`], ended early when `stop_drawdown` is given and the equity falls by more than that
/// fraction from its peak, or to zero (see [`super::early_stop`]). Also returns how many of `bars`
/// ran: all of them unless the run stopped. With `magnifier`, orders fill inside each bar along
/// the lower-timeframe candles it holds for that bar.
#[allow(clippy::too_many_arguments)]
pub fn run_stopping(
    program: &CompiledProgram,
    inputs: HashMap<String, InputValue>,
    symbol: SymbolInfo,
    timeframe: Timeframe,
    bars: &[Kline],
    overrides: &SettingOverrides,
    security: Option<Box<dyn SecurityDataProvider>>,
    cancel: Arc<AtomicBool>,
    stop_drawdown: Option<f64>,
    magnifier: Option<Arc<Magnifier>>,
) -> Result<(Run, usize), Diagnostic> {
    let mut program = program.clone();
    let settings = program.declaration.strategy.as_mut().ok_or_else(|| {
        failure(
            "BACKTEST001",
            DiagnosticCategory::Semantic,
            "This script is not a strategy",
        )
    })?;
    overrides.apply(settings);
    let point_value = settings.account_point_value(symbol.point_value, &symbol.currency);
    let initial_capital = settings.initial_capital;
    let mut session = Session::new(
        program,
        inputs,
        Limits::default(),
        None,
        symbol,
        security,
        None,
    );
    session.set_cancellation(cancel);
    session.configured_timeframe = Some(timeframe);
    session.magnifier = magnifier;
    if let Some(fraction) = stop_drawdown {
        session.set_history_stop(super::early_stop::drawdown_stop(initial_capital, fraction));
    }
    let ran = match session.load_history(bars, None, None) {
        Ok(states) => states.len(),
        Err(RunError::Script(diagnostic)) => return Err(diagnostic),
        Err(RunError::Rejection) => {
            return Err(failure(
                "BACKTEST002",
                DiagnosticCategory::Runtime,
                "The bars were refused: they are not in time order",
            ));
        }
    };
    let report = session.output().strategy.ok_or_else(|| {
        failure(
            "BACKTEST003",
            DiagnosticCategory::Runtime,
            "The run produced no strategy report",
        )
    })?;
    Ok((
        Run {
            report,
            point_value,
            mintick: session.mintick,
        },
        ran,
    ))
}
