//! Statistics computed from the price sequence between the two anchors of an info line
//! (point1 to point2): annualised return, max drawdown, Sharpe ratio, Calmar ratio and
//! volatility.
//!
//! The price sequence uses the anchor prices as its first and last points and the close prices
//! of the K-lines between them as the intermediate path.
//!
//! All five are `Option<f64>`: `None` when the sequence is too short or a denominator is zero.
//! Annualisation uses 365 calendar days. The Sharpe risk-free rate defaults to 0 and is supplied
//! by the caller.

use degenview_market_core::Kline;

/// The five statistics an info line can show for the price sequence between its two anchors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartStats {
    /// Annualised return, CAGR on a 365-day basis.
    pub annualized_return: Option<f64>,
    /// Max drawdown: peak-to-trough decline as a fraction of the running peak (0.10 = 10%).
    pub max_drawdown: Option<f64>,
    /// Sharpe ratio: (annualised return - risk-free rate) / annualised volatility.
    pub sharpe: Option<f64>,
    /// Calmar ratio: annualised return / max drawdown.
    pub calmar: Option<f64>,
    /// Annualised volatility: standard deviation of close-to-close daily returns annualised on a
    /// 365-day basis.
    pub volatility: Option<f64>,
}

impl ChartStats {
    /// Compute all five statistics from the anchor prices and times and the close prices of the
    /// K-lines between them, ordered oldest first.
    ///
    /// `risk_free_rate` is an annualised rate stored as a decimal (0.05 = 5%), default 0.
    pub fn compute_between(
        start_price: f64,
        end_price: f64,
        start_time: i64,
        end_time: i64,
        intermediate_closes: &[f64],
        risk_free_rate: f64,
    ) -> Self {
        // Build a synthetic K-line sequence: anchor price at both ends, intermediate closes in
        // between. open == high == low == close for each point so close-to-close returns are the
        // price deltas.
        let mut candles: Vec<Kline> = Vec::with_capacity(intermediate_closes.len() + 2);
        candles.push(Kline {
            open_time: start_time,
            close_time: end_time,
            open: start_price,
            high: start_price,
            low: start_price,
            close: start_price,
            volume: 0.0,
        });
        for (index, &close) in intermediate_closes.iter().enumerate() {
            candles.push(Kline {
                open_time: start_time
                    + ((index + 1) as i64)
                        * ((end_time - start_time).max(1) / (intermediate_closes.len() as i64 + 1)),
                close_time: start_time
                    + ((index + 1) as i64 + 1)
                        * ((end_time - start_time).max(1) / (intermediate_closes.len() as i64 + 1)),
                open: close,
                high: close,
                low: close,
                close,
                volume: 0.0,
            });
        }
        candles.push(Kline {
            open_time: end_time,
            close_time: end_time,
            open: end_price,
            high: end_price,
            low: end_price,
            close: end_price,
            volume: 0.0,
        });

        if candles.len() < 2 {
            return Self {
                annualized_return: None,
                max_drawdown: None,
                sharpe: None,
                calmar: None,
                volatility: None,
            };
        }

        let annualized_return = annualized_return(start_price, end_price, start_time, end_time);
        let max_drawdown = max_drawdown(&candles);
        let volatility = volatility(&candles);
        let sharpe = sharpe(&candles, annualized_return, risk_free_rate);
        let calmar = calmar(annualized_return, max_drawdown);

        Self {
            annualized_return,
            max_drawdown,
            sharpe,
            calmar,
            volatility,
        }
    }
}

/// Annualised return: `(end / start) ^ (365 / days) - 1`, days from open-time span.
fn annualized_return(start: f64, end: f64, start_time: i64, end_time: i64) -> Option<f64> {
    if start <= 0.0 || end <= 0.0 {
        return None;
    }
    let ms_span = end_time - start_time;
    if ms_span <= 0 {
        return None;
    }
    let days = ms_span as f64 / (1000.0 * 3600.0 * 24.0);
    if days <= 0.0 {
        return None;
    }
    let total = end / start;
    Some(total.powf(365.0 / days) - 1.0)
}

/// Max drawdown: peak-to-trough decline as a fraction of the running peak.
fn max_drawdown(candles: &[Kline]) -> Option<f64> {
    let mut peak: Option<f64> = None;
    let mut max_dd: Option<f64> = Some(0.0);
    for c in candles {
        let price = c.close;
        match peak {
            None => peak = Some(price),
            Some(p) if price > p => peak = Some(price),
            Some(p) => {
                let dd = (p - price) / p;
                max_dd = Some(max_dd.unwrap_or(0.0).max(dd));
            }
        }
    }
    max_dd
}

/// Annualised volatility: standard deviation of close-to-close daily returns annualised on a
/// 365-day basis.
fn volatility(candles: &[Kline]) -> Option<f64> {
    let n = candles.len();
    if n < 2 {
        return None;
    }
    let mut rets: Vec<f64> = Vec::with_capacity(n - 1);
    for i in 1..n {
        let prev = candles[i - 1].close;
        let curr = candles[i].close;
        if prev <= 0.0 || curr <= 0.0 {
            continue;
        }
        rets.push(curr / prev - 1.0);
    }
    if rets.is_empty() {
        return None;
    }
    let mean_daily = rets.iter().sum::<f64>() / rets.len() as f64;
    let var_daily =
        rets.iter().map(|r| (r - mean_daily).powi(2)).sum::<f64>() / (rets.len() - 1).max(1) as f64;
    let std_daily = var_daily.sqrt();
    if std_daily == 0.0 {
        return None;
    }
    Some(std_daily * (365.0_f64).sqrt())
}

/// Sharpe ratio from close-to-close daily returns.
fn sharpe(candles: &[Kline], annualized_return: Option<f64>, risk_free_rate: f64) -> Option<f64> {
    let vol = volatility(candles)?;
    let ann_return = annualized_return?;
    if vol == 0.0 {
        return None;
    }
    Some((ann_return - risk_free_rate) / vol)
}

/// Calmar ratio: annualised return / max drawdown.
fn calmar(annualized_return: Option<f64>, max_drawdown: Option<f64>) -> Option<f64> {
    let r = annualized_return?;
    let dd = max_drawdown?;
    if dd == 0.0 {
        return None;
    }
    Some(r / dd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_short_returns_none() {
        // Two anchor points only: annualised return and max drawdown are computable, but
        // volatility/sharpe/calmar need close-to-close returns and are None.
        let stats = ChartStats::compute_between(100.0, 200.0, 0, 365 * 86_400_000, &[], 0.0);
        assert!(stats.annualized_return.is_some());
        assert!(stats.max_drawdown.is_some());
        assert!(stats.sharpe.is_none());
        assert!(stats.calmar.is_none());
        assert!(stats.volatility.is_none());

        // A single point cannot define any statistic: zero time span means no annualised return,
        // no returns for volatility/sharpe, hence no calmar; max drawdown is 0 on a flat point.
        let single = ChartStats::compute_between(100.0, 100.0, 0, 0, &[], 0.0);
        assert!(single.annualized_return.is_none());
        assert_eq!(single.max_drawdown, Some(0.0));
        assert!(single.sharpe.is_none());
        assert!(single.calmar.is_none());
        assert!(single.volatility.is_none());
    }

    #[test]
    fn anchor_prices_are_endpoints() {
        // 100 -> 200 over 365 days, no intermediate: +100% CAGR.
        let stats = ChartStats::compute_between(100.0, 200.0, 0, 365 * 86_400_000, &[], 0.0);
        assert!((stats.annualized_return.unwrap() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn max_drawdown_peak_to_trough() {
        // 100 -> 150 -> 50 -> 120: peak 150, trough 50, DD = 100/150 = 0.6667.
        let stats =
            ChartStats::compute_between(100.0, 120.0, 0, 3 * 86_400_000, &[150.0, 50.0], 0.0);
        let dd = stats.max_drawdown.unwrap();
        assert!((dd - 100.0 / 150.0).abs() < 1e-6);
    }

    #[test]
    fn no_drawdown_is_none_for_calmar() {
        // Monotonically rising: max drawdown 0, Calmar undefined.
        let stats = ChartStats::compute_between(100.0, 120.0, 0, 2 * 86_400_000, &[110.0], 0.0);
        assert_eq!(stats.max_drawdown, Some(0.0));
        assert!(stats.calmar.is_none());
    }

    #[test]
    fn zero_volatility_sharpe_and_volatility_are_none() {
        // Flat line: no volatility, Sharpe and volatility undefined.
        let stats = ChartStats::compute_between(100.0, 100.0, 0, 2 * 86_400_000, &[100.0], 0.0);
        assert!(stats.volatility.is_none());
        assert!(stats.sharpe.is_none());
    }

    #[test]
    fn risk_free_rate_shifts_sharpe() {
        let closes: Vec<f64> = (0..100).map(|i| 100.0 + i as f64).collect();
        let base =
            ChartStats::compute_between(100.0, 199.0, 0, 99 * 86_400_000, &closes[1..], 0.0).sharpe;
        let with_rf =
            ChartStats::compute_between(100.0, 199.0, 0, 99 * 86_400_000, &closes[1..], 0.05)
                .sharpe;
        assert!(base.is_some() && with_rf.is_some());
        assert!(with_rf.unwrap() < base.unwrap());
    }

    #[test]
    fn volatility_is_positive() {
        let stats =
            ChartStats::compute_between(100.0, 110.0, 0, 10 * 86_400_000, &[90.0, 110.0], 0.0);
        assert!(stats.volatility.is_some());
        assert!(stats.volatility.unwrap() > 0.0);
    }
}
