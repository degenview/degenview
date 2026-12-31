//! Strategy model: settings, trades and the backtest report, ported from `PineStrategySettings`,
//! `PineOpenTrade`, `PineTrade` and `PineStrategyReport`.

pub mod broker;
pub mod builtins;
pub mod monte_carlo;
mod performance;
pub mod risk;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuantityType {
    Fixed,
    Cash,
    PercentOfEquity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommissionType {
    Percent,
    CashPerOrder,
    CashPerContract,
}

/// The `strategy()` declaration arguments the broker emulator honours.
#[derive(Clone, Debug, PartialEq)]
pub struct StrategySettings {
    pub initial_capital: f64,
    pub quantity_type: QuantityType,
    pub quantity_value: f64,
    pub commission_type: CommissionType,
    pub commission_value: f64,
    /// Adverse slippage, in ticks, on market and stop fills.
    pub slippage: usize,
    pub pyramiding: usize,
    /// `close_entries_rule="ANY"`: a close or exit takes its own entry's trades. By default
    /// (FIFO) it takes the oldest ones, whichever entry it names.
    pub close_any_entry: bool,
    /// The share of a position's value an account must hold for it, in percent; 0 asks for none.
    pub margin_long: f64,
    pub margin_short: f64,
    pub currency: Option<String>,
    pub process_orders_on_close: bool,
    pub calc_on_every_tick: bool,
    /// The yearly risk-free rate the Sharpe and Sortino ratios are measured against, in percent.
    pub risk_free_rate: f64,
}

impl Default for StrategySettings {
    fn default() -> Self {
        Self {
            initial_capital: 1_000_000.0,
            quantity_type: QuantityType::Fixed,
            quantity_value: 1.0,
            commission_type: CommissionType::Percent,
            commission_value: 0.0,
            slippage: 0,
            pyramiding: 1,
            close_any_entry: false,
            margin_long: 100.0,
            margin_short: 100.0,
            currency: None,
            process_orders_on_close: false,
            calc_on_every_tick: false,
            risk_free_rate: 2.0,
        }
    }
}

impl StrategySettings {
    /// The currency the results are in: the strategy's own, else the symbol's.
    pub fn account_currency<'a>(&'a self, symbol_currency: &'a str) -> &'a str {
        self.currency
            .as_deref()
            .map(|code| code.strip_prefix("currency.").unwrap_or(code))
            .filter(|code| !code.is_empty() && *code != "NONE")
            .unwrap_or(symbol_currency)
    }

    /// What one point of the price is worth on one contract in the account's currency. No rate
    /// is applied between currencies, but cents are dollars' hundredths whatever the day.
    pub fn account_point_value(&self, point_value: f64, symbol_currency: &str) -> f64 {
        if symbol_currency == "USX" && self.account_currency(symbol_currency) == "USD" {
            point_value / 100.0
        } else {
            point_value
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenTrade {
    /// Which order opened it: under `close_entries_rule="ANY"` an exit takes this very trade.
    pub number: usize,
    pub entry_id: String,
    /// The `comment` of the order that opened it.
    pub entry_comment: String,
    pub is_long: bool,
    pub quantity: f64,
    pub entry_bar: usize,
    pub entry_time: i64,
    pub entry_price: f64,
    pub entry_commission: f64,
    /// The highest and lowest price the market has reached since the trade opened, from which its
    /// run-up and drawdown follow.
    pub highest_price: f64,
    pub lowest_price: f64,
}

impl OpenTrade {}

impl OpenTrade {
    /// The most the trade has been ahead and the most it has been behind (both as positive amounts
    /// of money, before commission) at the best and the worst price it has seen, at
    /// `point_value` a point.
    pub fn excursions(&self, point_value: f64) -> (f64, f64) {
        excursions(
            self.is_long,
            self.entry_price,
            self.quantity * point_value,
            self.highest_price,
            self.lowest_price,
        )
    }
}

impl Trade {
    /// What the trade's orders said about it: their comments, one per line, empty when neither
    /// gave one. Shown with the trade next to its ids.
    pub fn comments(&self) -> String {
        let mut lines = Vec::new();
        if !self.entry_comment.is_empty() {
            lines.push(format!("Entry: {}", self.entry_comment));
        }
        if !self.exit_comment.is_empty() {
            lines.push(format!("Exit: {}", self.exit_comment));
        }
        lines.join("\n")
    }
}

/// `(run-up, drawdown)` of a trade entered at `entry` that the market has since taken to
/// `highest` and `lowest`, where one point of price is `value` of money to it (its quantity times
/// the point value): how far it could have been in profit and how far in loss.
pub fn excursions(is_long: bool, entry: f64, value: f64, highest: f64, lowest: f64) -> (f64, f64) {
    let (favourable, adverse) = if is_long {
        (highest - entry, entry - lowest)
    } else {
        (entry - lowest, highest - entry)
    };
    (favourable.max(0.0) * value, adverse.max(0.0) * value)
}

/// A round trip closed by the broker emulator. `profit` is net of both commissions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trade {
    pub id: usize,
    pub entry_id: String,
    /// The `comment` of the order that opened it, and of the one that closed it.
    pub entry_comment: String,
    pub exit_comment: String,
    pub exit_id: String,
    pub is_long: bool,
    pub quantity: f64,
    pub entry_bar: usize,
    pub entry_time: i64,
    pub entry_price: f64,
    pub exit_bar: usize,
    pub exit_time: i64,
    pub exit_price: f64,
    pub commission: f64,
    pub profit: f64,
    /// How far the trade was in profit at best and in loss at worst, as positive amounts of money
    /// before commission.
    pub max_runup: f64,
    pub max_drawdown: f64,
}

/// The largest fall from a peak and the largest rise from a trough, each in currency and as a
/// percentage, kept as the equity's points arrive. Both start at the initial capital.
///
/// It is fed two ways: [`Self::include`] takes the points of one curve (what the risk rules are
/// held to), [`Self::include_marked`] TradingView's drawdown and run-up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EquityExtremes {
    peak: f64,
    trough: f64,
    pub max_drawdown: f64,
    pub max_drawdown_percent: f64,
    pub max_runup: f64,
    pub max_runup_percent: f64,
}

impl Default for EquityExtremes {
    /// A curve that has not started: nothing drawn down or run up.
    fn default() -> Self {
        Self::starting_at(0.0)
    }
}

impl EquityExtremes {
    pub fn starting_at(initial_capital: f64) -> Self {
        Self {
            peak: initial_capital,
            trough: initial_capital,
            max_drawdown: 0.0,
            max_drawdown_percent: 0.0,
            max_runup: 0.0,
            max_runup_percent: 0.0,
        }
    }

    /// The highest equity so far (at least the initial capital).
    pub fn peak(&self) -> f64 {
        self.peak
    }

    /// TradingView's figures, measured live: the peak and the trough are the highest and lowest
    /// *realized* equity (initial capital and net profit), never a profit still open, and the fall
    /// and rise from them reach every price the market got to with trades open. The run-up
    /// percentage is of the equity it rose to, the drawdown's of the peak it fell from.
    pub fn include_marked(&mut self, realized: f64, equity: f64) {
        self.peak = self.peak.max(realized);
        self.trough = self.trough.min(realized);
        let drawdown = self.peak - equity;
        let runup = equity - self.trough;
        self.max_drawdown = self.max_drawdown.max(drawdown);
        self.max_runup = self.max_runup.max(runup);
        if self.peak > 0.0 {
            self.max_drawdown_percent = self.max_drawdown_percent.max(drawdown / self.peak * 100.0);
        }
        if equity > 0.0 {
            self.max_runup_percent = self.max_runup_percent.max(runup / equity * 100.0);
        }
    }

    /// Takes the next point of the curve into account.
    pub fn include(&mut self, equity: f64) {
        self.peak = self.peak.max(equity);
        self.trough = self.trough.min(equity);
        let drawdown = self.peak - equity;
        let runup = equity - self.trough;
        self.max_drawdown = self.max_drawdown.max(drawdown);
        self.max_runup = self.max_runup.max(runup);
        if self.peak > 0.0 {
            self.max_drawdown_percent = self.max_drawdown_percent.max(drawdown / self.peak * 100.0);
        }
        if self.trough > 0.0 {
            self.max_runup_percent = self.max_runup_percent.max(runup / self.trough * 100.0);
        }
    }
}

/// Backtest result of a `strategy()` script.
#[derive(Clone, Debug, PartialEq)]
pub struct StrategyReport {
    pub settings: StrategySettings,
    pub trades: Vec<Trade>,
    pub open_trades: Vec<OpenTrade>,
    /// Mark-to-market equity after each bar, parallel to the script's bars.
    pub equity: Vec<f64>,
    /// Unrealized P&L of the open position at the last bar, net of entry commissions.
    pub open_profit: f64,
    /// TradingView's drawdown and run-up (see [`EquityExtremes::include_marked`]).
    pub intrabar: EquityExtremes,
    /// The Sharpe ratio, as TradingView measures it (see `performance`); `None` for a run too
    /// short to say.
    pub sharpe_ratio: Option<f64>,
    /// The Sortino ratio, and what the equity did from day to day.
    pub risk: risk::RiskFigures,
    /// What holding the market would have returned on the initial capital (0.1 = 10%), bought at
    /// the first trade's entry price and held to the last bar, with no costs. `None` without a trade.
    pub buy_and_hold_return: Option<f64>,
    /// The chart the strategy ran on. On a price-based chart its orders filled at that chart's
    /// constructed prices, which are not prices anyone traded at.
    pub chart: degenview_bars::ChartKind,
}

/// The sum of `amounts`, and `0.0` for none: Rust's own sum of no floats is `-0.0`, which reads as
/// "-0.00".
pub(crate) fn total(amounts: impl Iterator<Item = f64>) -> f64 {
    amounts.fold(0.0, |sum, amount| sum + amount)
}

impl StrategyReport {
    /// What the closed trades made. The script's `strategy.netprofit` and `strategy.grossloss`
    /// count the entry commission of an open position too.
    pub fn net_profit(&self) -> f64 {
        total(self.trades.iter().map(|trade| trade.profit))
    }

    pub fn gross_profit(&self) -> f64 {
        total(self.trades.iter().map(|t| t.profit).filter(|&p| p > 0.0))
    }

    pub fn gross_loss(&self) -> f64 {
        total(self.trades.iter().map(|t| -t.profit).filter(|&l| l > 0.0))
    }

    pub fn win_count(&self) -> usize {
        self.trades.iter().filter(|t| t.profit > 0.0).count()
    }

    pub fn win_rate(&self) -> Option<f64> {
        if self.trades.is_empty() {
            None
        } else {
            Some(self.win_count() as f64 / self.trades.len() as f64)
        }
    }

    pub fn profit_factor(&self) -> Option<f64> {
        if self.gross_loss() > 0.0 {
            Some(self.gross_profit() / self.gross_loss())
        } else {
            None
        }
    }

    /// The average winning trade over the average losing one.
    pub fn payoff_ratio(&self) -> Option<f64> {
        let losers = self.trades.iter().filter(|t| t.profit < 0.0).count();
        let winners = self.win_count();
        (winners > 0 && losers > 0)
            .then(|| (self.gross_profit() / winners as f64) / (self.gross_loss() / losers as f64))
    }

    /// What the account made, the open position included, over its largest drawdown in currency.
    pub fn recovery_factor(&self) -> Option<f64> {
        let (drawdown, _) = self.max_drawdown();
        (drawdown > 0.0).then(|| (self.final_equity() - self.settings.initial_capital) / drawdown)
    }

    /// The yearly growth over the deepest fall from a peak, as a fraction of that peak. Not always
    /// the fall [`Self::max_drawdown`] finds: early on, a small loss of money can be half the account.
    pub fn calmar_ratio(&self) -> Option<f64> {
        let mut peak = self.settings.initial_capital;
        let drawdown = self.equity.iter().fold(0.0_f64, |deepest, &value| {
            peak = peak.max(value);
            deepest.max(if peak > 0.0 {
                (peak - value) / peak
            } else {
                0.0
            })
        });
        (drawdown > 0.0).then_some(self.risk.annual_return? / drawdown)
    }

    pub fn average_trade(&self) -> Option<f64> {
        if self.trades.is_empty() {
            None
        } else {
            Some(self.net_profit() / self.trades.len() as f64)
        }
    }

    pub fn final_equity(&self) -> f64 {
        self.equity
            .last()
            .copied()
            .unwrap_or(self.settings.initial_capital)
    }

    /// The closed trades' net profit as a fraction of the initial capital: TradingView's net
    /// profit percentage, which leaves the open position out as its net profit does.
    pub fn net_profit_fraction(&self) -> f64 {
        if self.settings.initial_capital > 0.0 {
            self.net_profit() / self.settings.initial_capital
        } else {
            0.0
        }
    }

    /// The change of the equity, open position included, as a fraction of the initial capital.
    pub fn return_fraction(&self) -> f64 {
        if self.settings.initial_capital > 0.0 {
            (self.final_equity() - self.settings.initial_capital) / self.settings.initial_capital
        } else {
            0.0
        }
    }

    /// TradingView's maximum drawdown, in currency and as a fraction of the peak it fell from.
    pub fn max_drawdown(&self) -> (f64, f64) {
        (
            self.intrabar.max_drawdown,
            self.intrabar.max_drawdown_percent / 100.0,
        )
    }
}
