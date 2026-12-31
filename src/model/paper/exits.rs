//! The take-profit and stop-loss prices an entry order carries until it fills, in one or more
//! levels, each for a part of the order.

use serde::{Deserialize, Serialize};

use super::ticket::rounded_to_increment;
use super::{PaperOrder, PaperOrderRole};

/// One exit level: a part of the position and where it is closed, at a profit, at a loss or both.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct PaperExitLevel {
    pub quantity: f64,
    #[serde(default)]
    pub take_profit: Option<f64>,
    #[serde(default)]
    pub stop_loss: Option<f64>,
}

impl PaperExitLevel {
    /// The exits of a whole order of `quantity`: one level, or none where neither price is given.
    pub fn whole(quantity: f64, take_profit: Option<f64>, stop_loss: Option<f64>) -> Vec<Self> {
        let level = Self {
            quantity,
            take_profit,
            stop_loss,
        };
        if level.is_empty() {
            Vec::new()
        } else {
            vec![level]
        }
    }

    pub fn is_empty(&self) -> bool {
        self.take_profit.is_none() && self.stop_loss.is_none()
    }

    pub fn price(&self, role: PaperOrderRole) -> Option<f64> {
        match role {
            PaperOrderRole::Entry => None,
            PaperOrderRole::TakeProfit => self.take_profit,
            PaperOrderRole::StopLoss => self.stop_loss,
        }
    }

    pub fn set_price(&mut self, role: PaperOrderRole, price: Option<f64>) {
        match role {
            PaperOrderRole::Entry => {}
            PaperOrderRole::TakeProfit => self.take_profit = price,
            PaperOrderRole::StopLoss => self.stop_loss = price,
        }
    }
}

/// The levels of an order of `from` as they are for one of `to`: each keeps its share, on the
/// quantity increment, and together they never cover more than their share of `to` rounded to it.
/// A level too small to be left with anything goes.
pub fn fit_levels(
    levels: &[PaperExitLevel],
    from: f64,
    to: f64,
    increment: f64,
) -> Vec<PaperExitLevel> {
    if from == to || from <= 0.0 {
        return levels.to_vec();
    }
    // Rounding where each level ends, not each level, keeps their sum right.
    let (mut covered, mut placed) = (0.0, 0.0);
    levels
        .iter()
        .filter_map(|level| {
            covered += level.quantity;
            let end = rounded_to_increment(covered * to / from, increment).min(to);
            let quantity = rounded_to_increment(end - placed, increment);
            placed = end;
            (quantity > 0.0).then_some(PaperExitLevel { quantity, ..*level })
        })
        .collect()
}

/// How much of a position of `size` no working order of `role` closes. `orders` are the ones of
/// the position's account and market.
pub fn unprotected<'a>(
    size: f64,
    role: PaperOrderRole,
    increment: f64,
    orders: impl Iterator<Item = &'a PaperOrder>,
) -> f64 {
    let held: f64 = orders
        .filter(|order| order.role == role && order.status.is_working())
        .map(PaperOrder::remaining_quantity)
        .sum();
    rounded_to_increment((size - held).max(0.0), increment)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(quantity: f64) -> PaperExitLevel {
        PaperExitLevel {
            quantity,
            take_profit: Some(120.0),
            stop_loss: None,
        }
    }

    fn quantities(levels: &[PaperExitLevel]) -> Vec<f64> {
        levels.iter().map(|level| level.quantity).collect()
    }

    #[test]
    fn levels_keep_their_share_and_add_up_when_an_order_changes_size() {
        let thirds = [level(1.0), level(1.0), level(1.0)];
        assert_eq!(
            quantities(&fit_levels(&thirds, 3.0, 10.0, 1.0)),
            [3.0, 4.0, 3.0]
        );
        // One share cannot be split in three: it stays covered once, not three times.
        assert_eq!(quantities(&fit_levels(&thirds, 3.0, 1.0, 1.0)), [1.0]);
        // A part left open stays open.
        assert_eq!(quantities(&fit_levels(&[level(1.0)], 4.0, 2.0, 0.1)), [0.5]);
    }
}
