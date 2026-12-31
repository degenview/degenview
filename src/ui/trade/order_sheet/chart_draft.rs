//! The order on the sheet as the chart draws it, and what was done to it there.

use degenview_brokers::{Decimal, MarketRef, Side};

use super::state::{SheetState, Stage};
use crate::i18n::tr_c;
use crate::model::broker::ticket;
use crate::model::paper::PaperOrderRole;
use crate::trading::exits::{ExitKind, distance};
use crate::trading::money::money;
use crate::trading::price::snap_price;
use crate::trading::sizing::Basis;
use crate::ui::paper::chart_exits::{DraftAction, DraftExit, DraftLevel, DraftOverlay};
use crate::ui::trade::figures;

/// What the draft was last worked out against.
pub(super) struct Worked {
    pub basis: Basis,
    /// The money the market is counted in.
    pub currency: String,
}

fn number(value: Decimal) -> f64 {
    value.to_string().parse().unwrap_or(0.0)
}

fn kind_of(role: PaperOrderRole) -> Option<ExitKind> {
    match role {
        PaperOrderRole::Entry => None,
        PaperOrderRole::TakeProfit => Some(ExitKind::TakeProfit),
        PaperOrderRole::StopLoss => Some(ExitKind::StopLoss),
    }
}

impl SheetState {
    /// The order being typed, for the chart of `market`. None while the sheet is about another
    /// market, has no price to draw at, its order is already on its way, or
    /// nothing was typed since the last one was placed.
    pub fn chart_draft(&self, market: &MarketRef) -> Option<DraftOverlay> {
        let Worked { basis, currency } = self.worked.as_ref()?;
        if self.market.as_ref() != Some(market) || !matches!(self.stage, Stage::Editing) {
            return None;
        }
        if self.left_over.as_ref() == Some(&self.draft.key()) {
            return None;
        }
        let entry = basis.entry?;
        let units = self.draft.units().filter(|units| *units > Decimal::ZERO);
        let size = |units: Option<Decimal>| {
            units.map_or_else(String::new, |units| ticket::display(units.normalize()))
        };
        let own_price = self.draft.entry_price();
        let at = own_price.map_or_else(
            || tr_c!("order type", "Market").to_owned(),
            |price| figures::price_label(price, Some(basis.price_increment)),
        );
        let levels = self.draft.exits.levels().iter().enumerate();
        let levels = levels.map(|(index, level)| {
            let units = self.draft.exits.units(index, units);
            let exit = |kind| {
                let entry = level.entry(kind);
                let price = entry.price().filter(|_| entry.on)?;
                let amount = units.and_then(|units| {
                    let made = distance(price, kind, basis)?
                        .checked_mul(units)?
                        .checked_mul(basis.facts.point_value)?;
                    let made = if kind == ExitKind::StopLoss {
                        -made
                    } else {
                        made
                    };
                    let text = money(made, currency);
                    Some(if made > Decimal::ZERO {
                        format!("+{text}")
                    } else {
                        text
                    })
                });
                Some(DraftExit {
                    price: number(price),
                    size: size(units),
                    amount,
                })
            };
            DraftLevel {
                take_profit: exit(ExitKind::TakeProfit),
                stop_loss: exit(ExitKind::StopLoss),
            }
        });
        Some(DraftOverlay {
            is_buy: self.draft.side == Side::Buy,
            entry: number(entry),
            movable: own_price.is_some(),
            text: format!("{} @ {at}", size(units)).trim_start().to_owned(),
            levels: levels.collect(),
            open_level: self.level,
            tick: number(basis.price_increment),
        })
    }

    /// Changes the order as it was changed on the chart.
    pub fn apply_chart(&mut self, action: DraftAction) {
        let Some(Worked { basis, .. }) = self.worked.as_ref() else {
            return;
        };
        let basis = *basis;
        let snapped = |price: f64| {
            let price = Decimal::try_from(price).ok()?;
            Some(snap_price(price, basis.price_increment)).filter(|price| *price > Decimal::ZERO)
        };
        self.notice = None;
        match action {
            DraftAction::Entry(price) => {
                let Some(price) = snapped(price) else {
                    return;
                };
                let text = price.normalize().to_string();
                if self.draft.uses_limit_price() {
                    self.draft.price_text = text;
                } else if self.draft.uses_stop_price() {
                    self.draft.stop_text = text;
                }
            }
            DraftAction::Exit { level, role, price } => {
                let units = self.draft.exits.units(level, self.draft.units());
                let Some(kind) = kind_of(role) else { return };
                let Some(exits) = self.draft.exits.level_mut(level) else {
                    return;
                };
                let entry = exits.entry_mut(kind);
                match price.and_then(snapped) {
                    Some(price) => {
                        entry.on = true;
                        entry.set_price(price, kind, &basis, units);
                        self.level = level;
                    }
                    None => entry.on = false,
                }
            }
            DraftAction::AddExit { level, role } => {
                let units = self.draft.exits.units(level, self.draft.units());
                let Some(kind) = kind_of(role) else { return };
                if let Some(exits) = self.draft.exits.level_mut(level) {
                    exits.entry_mut(kind).turn_on(kind, &basis, units);
                    self.level = level;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trading::exits::ExitMode;
    use crate::trading::model::OrderClass;
    use crate::trading::sizing::SizingFacts;

    fn d(text: &str) -> Decimal {
        text.parse().unwrap()
    }

    fn sheet(side: Side, class: OrderClass) -> SheetState {
        let mut state = SheetState::default();
        state.start(side, Some(class), None);
        state.draft.size_text = "0.5".to_owned();
        state.draft.price_text = "100".to_owned();
        state.market = Some(market("BTC"));
        state.worked = Some(Worked {
            basis: Basis {
                facts: SizingFacts {
                    balance: d("1000"),
                    leverage: Decimal::ONE,
                    point_value: Decimal::ONE,
                },
                side,
                entry: Some(d("100")),
                price_increment: d("0.5"),
                size_increment: d("0.1"),
            },
            currency: "USD".to_owned(),
        });
        state
    }

    fn market(symbol: &str) -> MarketRef {
        MarketRef {
            source: "binance".to_owned(),
            symbol: symbol.to_owned(),
        }
    }

    #[test]
    fn an_exit_dragged_on_the_chart_is_typed_the_way_the_sheet_types_it() {
        let mut state = sheet(Side::Sell, OrderClass::Limit);
        let entry = &mut state.draft.exits.level_mut(0).unwrap().take_profit;
        entry.mode = ExitMode::Amount;
        state.apply_chart(DraftAction::Exit {
            level: 0,
            role: PaperOrderRole::TakeProfit,
            price: Some(89.9),
        });
        let entry = &state.draft.exits.levels()[0].take_profit;
        assert!(entry.on);
        assert_eq!(
            (entry.price_text.as_str(), entry.typed.as_str()),
            ("90", "5")
        );
        let draft = state.chart_draft(&market("BTC")).expect("a draft to draw");
        assert_eq!((draft.text.as_str(), draft.movable), ("0.5 @ 100.0", true));
        let exit = draft.levels[0].take_profit.as_ref().unwrap();
        assert_eq!((exit.price, exit.amount.as_deref()), (90.0, Some("+$5.00")));

        state.apply_chart(DraftAction::Exit {
            level: 0,
            role: PaperOrderRole::TakeProfit,
            price: None,
        });
        let draft = state.chart_draft(&market("BTC")).unwrap();
        assert_eq!(draft.levels[0].take_profit, None);
    }

    #[test]
    fn the_draft_is_only_drawn_on_its_own_market_and_a_market_order_has_no_price_to_drag() {
        let mut state = sheet(Side::Buy, OrderClass::Market);
        assert_eq!(state.chart_draft(&market("ETH")), None);
        assert!(!state.chart_draft(&market("BTC")).unwrap().movable);
        state.worked = None;
        assert_eq!(state.chart_draft(&market("BTC")), None);
    }

    #[test]
    fn dragging_the_orders_line_types_its_price() {
        let mut state = sheet(Side::Buy, OrderClass::Limit);
        state.apply_chart(DraftAction::Entry(95.3));
        assert_eq!(state.draft.price_text, "95.5");
        let mut state = sheet(Side::Buy, OrderClass::Stop);
        state.apply_chart(DraftAction::Entry(105.1));
        assert_eq!(state.draft.stop_text, "105");
    }
}
