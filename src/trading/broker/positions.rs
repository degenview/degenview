//! A broker's open positions: closing and protecting them, and the leverage of its markets.

use degenview_brokers::model::ticket::{TicketDraft, TicketKind};
use degenview_brokers::{
    AccountId, Decimal, LeverageChange, MarginMode, MarginTerms, MarketMargin, MarketRef, Position,
    PositionSide, ProductId, TriggerRole,
};

use super::backend::{BrokerBackend, Market, ask_preview, check_ticket, not_read_text, send_order};
use crate::model::broker::ticket::{self as rules, PriceStep};
use crate::trading::draft::{DraftCheck, DraftField, DraftIssue, PreviewResult, SubmitResult};
use crate::trading::model::Binding;
use crate::trading::position::{
    LeverageTerms, LeverageView, PositionAction, PositionDraft, PositionFacts, PositionVenue,
};
use crate::trading::task::Task;

/// The order a draft means: always on the other side, and always one that only reduces.
fn ticket_of(draft: &PositionDraft) -> TicketDraft {
    let side = if draft.long {
        PositionSide::Long
    } else {
        PositionSide::Short
    };
    let mut ticket = TicketDraft::new(side.closing_side());
    ticket.kind = match draft.action {
        PositionAction::CloseAtMarket => TicketKind::Market,
        PositionAction::CloseAtLimit => TicketKind::Limit,
        PositionAction::StopLoss => TicketKind::Protection(TriggerRole::StopLoss),
        PositionAction::TakeProfit => TicketKind::Protection(TriggerRole::TakeProfit),
    };
    ticket.reduce_only = Some(true);
    ticket.size_text = draft.size_text.clone();
    if draft.action.is_protection() {
        ticket.stop_text = draft.price_text.clone();
    } else {
        ticket.price_text = draft.price_text.clone();
    }
    ticket
}

fn missing(draft: &PositionDraft) -> Vec<DraftField> {
    let mut missing = Vec::new();
    if draft.size_text.trim().is_empty() {
        missing.push(DraftField::Size);
    }
    if draft.action.needs_price() && draft.price_text.trim().is_empty() {
        missing.push(if draft.action.is_protection() {
            DraftField::StopPrice
        } else {
            DraftField::Price
        });
    }
    missing
}

fn view_of(margin: &MarketMargin) -> LeverageView {
    LeverageView {
        now: LeverageTerms {
            leverage: margin.terms.leverage,
            isolated: margin.terms.mode == MarginMode::Isolated,
        },
        max: margin.max_leverage,
        allows_cross: margin.modes.contains(&MarginMode::Cross),
        allows_isolated: margin.modes.contains(&MarginMode::Isolated),
    }
}

fn terms_of(terms: LeverageTerms) -> MarginTerms {
    MarginTerms {
        leverage: terms.leverage,
        mode: if terms.isolated {
            MarginMode::Isolated
        } else {
            MarginMode::Cross
        },
    }
}

impl BrokerBackend {
    fn position_now(&self, product: &str, long: bool) -> Option<(Position, Market)> {
        let snapshot = self.snapshot()?;
        let side = if long {
            PositionSide::Long
        } else {
            PositionSide::Short
        };
        let position = snapshot
            .positions
            .iter()
            .find(|p| p.product.as_str() == product && p.side == side)?
            .clone();
        let market = self.market_for(&position.product)?;
        Some((position, market))
    }
}

impl PositionVenue for BrokerBackend {
    fn position(&self, product: &str, long: bool) -> Option<PositionFacts> {
        let (position, market) = self.position_now(product, long)?;
        let spec = &market.spec;
        Some(PositionFacts {
            market: rules::market_name(&position.product, Some(spec)),
            base_asset: spec.base.clone(),
            quote_asset: spec.quote.clone(),
            size: position.size,
            entry: rules::worked_out_price_display(position.entry_price, spec),
            mark: position.mark_price,
            price_step: PriceStep::of(spec),
            price_precision: spec.price_increment,
            size_increment: spec.base_increment,
        })
    }

    fn held(&self, market: &MarketRef) -> Vec<(bool, Decimal)> {
        let Some((snapshot, product)) = self.snapshot().zip(self.product(market)) else {
            return Vec::new();
        };
        let of_market = |position: &&Position| position.product == product;
        let positions = snapshot.positions.iter().filter(of_market);
        positions
            .map(|position| (position.side == PositionSide::Long, position.size))
            .collect()
    }

    fn check_position_order(&self, draft: &PositionDraft) -> DraftCheck {
        let missing = missing(draft);
        match self.position_now(&draft.product, draft.long) {
            Some((_, market)) => check_ticket(&ticket_of(draft), missing, &market.context()),
            None => DraftCheck {
                issues: vec![DraftIssue::new(DraftField::Order, not_read_text())],
                missing,
                ..DraftCheck::default()
            },
        }
    }

    fn preview_position_order(
        &self,
        draft: &PositionDraft,
        binding: &Binding,
    ) -> Task<Result<PreviewResult, String>> {
        let Some((_, market)) = self.position_now(&draft.product, draft.long) else {
            return Task::ready(Err(not_read_text().to_owned()));
        };
        match self.runtime_for(binding) {
            Ok(runtime) => ask_preview(&runtime, &ticket_of(draft), &market, binding),
            Err(text) => Task::ready(Err(text)),
        }
    }

    fn submit_position_order(
        &self,
        draft: &PositionDraft,
        binding: &Binding,
    ) -> Task<SubmitResult> {
        let Some((_, market)) = self.position_now(&draft.product, draft.long) else {
            return Task::ready(Err(not_read_text().to_owned()));
        };
        match self.runtime_for(binding) {
            Ok(runtime) => send_order(
                &runtime,
                &ticket_of(draft),
                draft.approved,
                &market,
                binding,
            ),
            Err(text) => Task::ready(Err(text)),
        }
    }

    fn leverage_market(&self, market: &MarketRef) -> Option<(String, String)> {
        let found = self.market_of(market)?;
        found.caps.margin.filter(|margin| margin.leverage)?;
        Some((
            found.spec.id.as_str().to_owned(),
            rules::market_name(&found.spec.id, Some(&found.spec)),
        ))
    }

    fn leverage(&self, product: &str) -> Task<Result<LeverageView, String>> {
        match self.runtime() {
            Ok(runtime) => {
                super::backend::answer(runtime.market_margin(ProductId::new(product)), |margin| {
                    view_of(&margin)
                })
            }
            Err(text) => Task::ready(Err(text)),
        }
    }

    fn set_leverage(
        &self,
        product: &str,
        from: LeverageTerms,
        to: LeverageTerms,
        binding: &Binding,
    ) -> Task<Result<LeverageView, String>> {
        let change = LeverageChange {
            from: terms_of(from),
            to: terms_of(to),
        };
        match self.runtime_for(binding) {
            Ok(runtime) => super::backend::answer(
                runtime.set_leverage(
                    ProductId::new(product),
                    change,
                    AccountId::new(binding.account.as_str()),
                ),
                |margin| view_of(&margin),
            ),
            Err(text) => Task::ready(Err(text)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_brokers::{Approved, Side};

    fn draft(long: bool, action: PositionAction) -> PositionDraft {
        PositionDraft {
            product: "BTC".to_owned(),
            long,
            action,
            size_text: "0.5".to_owned(),
            price_text: "85000".to_owned(),
            approved: Approved::default(),
        }
    }

    /// Whatever is asked of a position, the order is on its other side and can only reduce it.
    #[test]
    fn every_order_on_a_position_only_reduces_it() {
        for action in [
            PositionAction::CloseAtMarket,
            PositionAction::CloseAtLimit,
            PositionAction::StopLoss,
            PositionAction::TakeProfit,
        ] {
            for (long, side) in [(true, Side::Sell), (false, Side::Buy)] {
                let ticket = ticket_of(&draft(long, action));
                assert_eq!(ticket.reduce_only, Some(true), "{action:?}");
                assert_eq!(ticket.side, side, "{action:?}");
                assert!(!ticket.spend_in_quote);
            }
        }
        let stop = ticket_of(&draft(true, PositionAction::StopLoss));
        assert_eq!(
            (stop.stop_text.as_str(), stop.price_text.as_str()),
            ("85000", "")
        );
        let limit = ticket_of(&draft(true, PositionAction::CloseAtLimit));
        assert_eq!(limit.price_text, "85000");
    }

    #[test]
    fn an_empty_field_is_missing_only_where_the_order_needs_it() {
        let mut empty = draft(true, PositionAction::CloseAtMarket);
        empty.price_text.clear();
        assert!(missing(&empty).is_empty());
        empty.action = PositionAction::StopLoss;
        assert_eq!(missing(&empty), [DraftField::StopPrice]);
        empty.size_text = " ".to_owned();
        empty.action = PositionAction::CloseAtLimit;
        assert_eq!(missing(&empty), [DraftField::Size, DraftField::Price]);
    }
}
