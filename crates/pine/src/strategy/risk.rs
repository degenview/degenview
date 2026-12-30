//! What a run's equity did from day to day: its yearly growth, how much it varied, and what the good
//! days made for every unit the bad ones lost. Unlike `performance`, whose ratios count closed trades
//! as TradingView does, these see an open position's ups and downs.

const DAY_MS: i64 = 86_400_000;
const YEAR_MS: f64 = 365.0 * DAY_MS as f64;
/// The fewest days a run must span to be stated by the year, and the fewest daily returns that say
/// how much they vary: a week's luck, annualised, is a wild number.
const MIN_DAYS: usize = 30;

/// Risk and return over the whole run. A figure is `None` where the run is too short to say, or
/// where it would divide by nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RiskFigures {
    /// The mean return above the risk-free rate over its downside deviation, as TradingView
    /// measures it (see `performance`).
    pub sortino_ratio: Option<f64>,
    /// The compound growth of the equity in a year (0.1 = 10%).
    pub annual_return: Option<f64>,
    /// The deviation of the daily returns in a year (0.1 = 10%).
    pub annual_volatility: Option<f64>,
    /// The sum of the daily returns above zero over the sum of those below it.
    pub omega_ratio: Option<f64>,
    /// The run is too short for some of these: that is why they are missing.
    pub too_short: bool,
}

/// The daily returns up to a day, kept as sums so that a bar costs the same however long the run is.
#[derive(Clone, Copy, Debug, Default)]
struct Returns {
    count: usize,
    mean: f64,
    /// The sum of the squared distances from the mean.
    spread: f64,
    gains: f64,
    losses: f64,
}

impl Returns {
    fn include(&mut self, value: f64) {
        self.count += 1;
        let distance = value - self.mean;
        self.mean += distance / self.count as f64;
        self.spread += distance * (value - self.mean);
        self.gains += value.max(0.0);
        self.losses += (-value).max(0.0);
    }
}

/// Follows the equity bar by bar. A day is a UTC one, as in `performance`; a bar's equity is that of
/// the day it ends on, the day's that of its last bar, and the first is measured from the initial
/// capital. A day on which no bar ends gives no return, and a bar longer than a day gives one.
#[derive(Clone, Copy, Debug)]
pub(super) struct DailyEquity {
    initial: f64,
    /// The time of the first bar, and when the newest one ends.
    span: Option<(i64, i64)>,
    /// The day of the newest bar.
    day: i64,
    equity: f64,
    /// The equity the day of the newest bar began with.
    day_start: f64,
    /// The days before it.
    ended: Returns,
}

impl DailyEquity {
    pub(super) fn starting_at(initial: f64) -> Self {
        Self {
            initial,
            span: None,
            day: 0,
            equity: initial,
            day_start: initial,
            ended: Returns::default(),
        }
    }

    /// Takes the equity at the end of the bar of `time`, which ends at `end` (exclusive). A bar
    /// still forming ends where the market has got to: the time ahead of it is no part of the run.
    pub(super) fn include(&mut self, time: i64, end: i64, equity: f64) {
        let day = (end - 1).max(time).div_euclid(DAY_MS);
        match &mut self.span {
            Some((_, last)) => *last = end,
            None => {
                self.span = Some((time, end));
                self.day = day;
            }
        }
        if day != self.day {
            self.ended = self.returns();
            self.day_start = self.equity;
            self.day = day;
        }
        self.equity = equity;
    }

    /// The daily returns, that of the newest bar's day among them.
    fn returns(&self) -> Returns {
        let mut returns = self.ended;
        if self.span.is_some() {
            // An account with nothing left has no return, and then neither has the run.
            returns.include(if self.day_start > 0.0 {
                self.equity / self.day_start - 1.0
            } else {
                f64::NAN
            });
        }
        returns
    }

    pub(super) fn figures(&self, sortino_ratio: Option<f64>) -> RiskFigures {
        let mut figures = RiskFigures {
            sortino_ratio,
            ..RiskFigures::default()
        };
        let Some((first, end)) = self.span else {
            return figures;
        };
        let finite = |value: f64| value.is_finite().then_some(value);
        let years = (end - first) as f64 / YEAR_MS;
        let returns = self.returns();
        // Days of bars are not days of run: thirty dates can cover little more than twenty-nine.
        let covered = end - first >= MIN_DAYS as i64 * DAY_MS;
        let counted = returns.count >= MIN_DAYS;
        figures.too_short = !(covered && counted);
        if self.initial <= 0.0 {
            return figures;
        }
        // An account that owes has no rate of growth, though a whole power would give one.
        if covered && self.equity >= 0.0 {
            figures.annual_return = finite((self.equity / self.initial).powf(1.0 / years) - 1.0);
        }
        if counted && returns.mean.is_finite() {
            let count = returns.count as f64;
            let variance = returns.spread / (count - 1.0);
            // As many returns as a year has at this rate: a stock has none on a weekend.
            figures.annual_volatility = finite((variance * count / years).sqrt());
            if returns.losses > 0.0 {
                figures.omega_ratio = finite(returns.gains / returns.losses);
            }
        }
        figures
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The figures of a run whose bars open at `times`, last `step` and end with `equity`.
    fn figures(times: impl IntoIterator<Item = i64>, step: i64, equity: &[f64]) -> RiskFigures {
        let mut daily = DailyEquity::starting_at(1_000.0);
        for (time, &equity) in times.into_iter().zip(equity) {
            daily.include(time, time + step, equity);
        }
        daily.figures(None)
    }

    /// `days` of equity whose returns take turns between `up` and `down`.
    fn alternating(days: usize, up: f64, down: f64) -> Vec<f64> {
        let mut equity = 1_000.0;
        (0..days)
            .map(|day| {
                equity *= 1.0 + if day % 2 == 0 { up } else { down };
                equity
            })
            .collect()
    }

    fn close(got: Option<f64>, wanted: f64) {
        assert!((got.expect("a figure") - wanted).abs() < 1e-9, "{got:?}");
    }

    #[test]
    fn daily_returns_give_volatility_omega_and_yearly_growth() {
        let equity = alternating(40, 0.02, -0.01);
        let figures = figures((0..40).map(|day| day * DAY_MS), DAY_MS, &equity);
        // Forty returns 0.015 from their mean, with the sample's deviation.
        close(
            figures.annual_volatility,
            0.015 * (40.0_f64 / 39.0 * 365.0).sqrt(),
        );
        close(figures.omega_ratio, 2.0);
        close(
            figures.annual_return,
            (1.02_f64 * 0.99).powf(20.0 * 365.0 / 40.0) - 1.0,
        );
    }

    #[test]
    fn the_bars_of_a_day_make_one_return() {
        let days = alternating(40, 0.02, -0.01);
        let daily = figures((0..40).map(|day| day * DAY_MS), DAY_MS, &days);
        // Six bars a day, wild until the last one.
        let hours: Vec<f64> = days
            .iter()
            .flat_map(|&end| [end * 2.0, end * 0.5, end, end * 3.0, end * 0.7, end])
            .collect();
        let step = DAY_MS / 6;
        let intraday = figures((0..240).map(|bar| bar * step), step, &hours);
        close(intraday.annual_volatility, daily.annual_volatility.unwrap());
        close(intraday.omega_ratio, daily.omega_ratio.unwrap());
        close(intraday.annual_return, daily.annual_return.unwrap());
    }

    #[test]
    fn a_market_shut_at_weekends_has_fewer_returns_a_year() {
        let equity = alternating(60, 0.02, -0.01);
        let weekdays = (0..84).filter(|day| day % 7 < 5).map(|day| day * DAY_MS);
        let figures = figures(weekdays, DAY_MS, &equity);
        // Sixty returns between the first Monday and the last Friday, 82 days.
        let a_year = 60.0 / (82.0 / 365.0);
        close(
            figures.annual_volatility,
            0.015 * (60.0_f64 / 59.0 * a_year).sqrt(),
        );
    }

    #[test]
    fn a_short_run_is_not_stated_by_the_year() {
        let equity = alternating(29, 0.02, -0.01);
        let short = figures((0..29).map(|day| day * DAY_MS), DAY_MS, &equity);
        assert_eq!(
            short,
            RiskFigures {
                too_short: true,
                ..RiskFigures::default()
            }
        );
        // Long enough for its growth, with too few returns to say how much they vary.
        let weeks = alternating(20, 0.02, -0.01);
        let step = 7 * DAY_MS;
        let weekly = figures((0..20).map(|week| week * step), step, &weeks);
        assert!(weekly.annual_return.is_some());
        assert_eq!((weekly.annual_volatility, weekly.omega_ratio), (None, None));
        assert!(weekly.too_short);
    }

    /// Six-hour bars from noon of one day to noon of the thirtieth: thirty returns, a run of
    /// twenty-nine days and a bit.
    #[test]
    fn thirty_returns_of_a_shorter_run_still_say_it_is_too_short() {
        let step = DAY_MS / 4;
        let bars = (2..118).map(|bar| bar * step);
        let days = alternating(30, 0.02, -0.01);
        let equity: Vec<f64> = (2..118).map(|bar| days[bar / 4]).collect();
        let figures = figures(bars, step, &equity);
        assert!(figures.annual_volatility.is_some() && figures.omega_ratio.is_some());
        assert_eq!(figures.annual_return, None);
        assert!(figures.too_short);
    }

    #[test]
    fn equity_that_never_moves_has_no_omega() {
        let flat = figures((0..40).map(|day| day * DAY_MS), DAY_MS, &[1_000.0; 40]);
        assert_eq!(flat.annual_volatility, Some(0.0));
        assert_eq!(flat.annual_return, Some(0.0));
        assert_eq!(flat.omega_ratio, None);
    }

    #[test]
    fn an_account_that_lost_everything_has_no_daily_figures() {
        let mut equity = alternating(40, 0.02, -0.01);
        equity[20] = -50.0;
        let ruined = figures((0..40).map(|day| day * DAY_MS), DAY_MS, &equity);
        assert_eq!((ruined.annual_volatility, ruined.omega_ratio), (None, None));
        assert!(!ruined.too_short);
        *equity.last_mut().unwrap() = -10.0;
        let owing = figures((0..40).map(|day| day * DAY_MS), DAY_MS, &equity);
        assert_eq!(owing.annual_return, None);
    }

    /// Half a year and one year are whole powers, which make a number of a negative ratio.
    #[test]
    fn an_account_that_ends_owing_has_no_yearly_growth() {
        for (days, last_bar) in [(183, DAY_MS / 2), (365, DAY_MS)] {
            let mut daily = DailyEquity::starting_at(1_000.0);
            for day in 0..days {
                let step = if day == days - 1 { last_bar } else { DAY_MS };
                let equity = if day == days - 1 { -2_000.0 } else { 1_000.0 };
                daily.include(day * DAY_MS, day * DAY_MS + step, equity);
            }
            assert_eq!(daily.figures(None).annual_return, None, "{days} days");
        }
    }

    #[test]
    fn a_bar_that_runs_over_midnight_counts_for_the_day_it_ends_on() {
        let days = alternating(40, 0.02, -0.01);
        let daily = figures((0..40).map(|day| day * DAY_MS), DAY_MS, &days);
        // A noon bar ends each day where it should; the bar from 23:00 dips before the next one.
        let mut overnight = DailyEquity::starting_at(1_000.0);
        for (day, &equity) in (0..).zip(&days) {
            let noon = day * DAY_MS + DAY_MS / 2;
            overnight.include(noon, noon + DAY_MS / 6, equity);
            if day < 39 {
                let late = (day + 1) * DAY_MS - DAY_MS / 24;
                overnight.include(late, late + DAY_MS / 6, equity * 0.5);
            }
        }
        close(
            overnight.figures(None).omega_ratio,
            daily.omega_ratio.unwrap(),
        );
    }
}
