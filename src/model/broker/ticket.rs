//! The words and figures of a live broker's order ticket: how a number, a price, a status, a
//! notice and each reason an order cannot go ahead read. The rules themselves (what the typed text
//! means, what is wrong with it, what it would cost) are the crate's `model::ticket`, and each
//! reason it reports is a value; this module says them. Exact: nothing is rounded to read better.

use crate::i18n::{tr, tr_c};
use degenview_brokers::model::edit::{EditBlock, edit_block};
use degenview_brokers::model::reducer::{Notice, NoticeKind, OrderView, OverlayKind};
use degenview_brokers::model::ticket::{TicketField, TicketIssue, TicketProblem};
use degenview_brokers::{
    Capabilities, Decimal, LiveOrder, OrderSize, OrderStatus, OrderType, ProductSpec, Side,
};

/// What a problem with the typed ticket says, next to the field it concerns.
pub fn issue_text(issue: &TicketIssue) -> String {
    match &issue.problem {
        TicketProblem::Missing => match issue.field {
            TicketField::Size => tr!("Enter a size."),
            TicketField::Price => tr!("Enter a price."),
            TicketField::StopPrice => tr!("Enter a stop price."),
            TicketField::LimitPrice => tr!("Enter a limit price."),
            TicketField::TimeInForce => tr!("Enter a time in force."),
            TicketField::Type => tr!("Enter an order type."),
        }
        .to_owned(),
        TicketProblem::NotANumber => tr!("That is not a number.").to_owned(),
        TicketProblem::NoStopReference => {
            tr!("There is no current price to compare the stop with yet.").to_owned()
        }
        TicketProblem::Rule(found) => found.to_string(),
        TicketProblem::Funds(short) if short.estimated => tr!(
            "You have {available} {asset} available; this needs about {needed}.",
            available = display(short.available),
            asset = short.asset,
            needed = display(short.needed),
        ),
        TicketProblem::Funds(short) => tr!(
            "You have {available} {asset} available; this needs {needed}.",
            available = display(short.available),
            asset = short.asset,
            needed = display(short.needed),
        ),
    }
}

/// A figure for people: grouped thousands, no trailing zeros.
pub fn display(value: Decimal) -> String {
    group_thousands(&value.normalize().to_string())
}

/// A price with at least the market's price precision (`90,000.00`, not `90,000`), never fewer
/// digits than the value carries.
pub fn price_at(value: Decimal, increment: Decimal) -> String {
    let mut shown = value;
    let places = increment.normalize().scale();
    if shown.scale() < places {
        shown.rescale(places);
    }
    group_thousands(&shown.to_string())
}

/// [`price_at`] in a market's price step.
pub fn price_display(value: Decimal, spec: &ProductSpec) -> String {
    price_at(value, spec.price_increment)
}

/// Groups the whole part of a plain decimal in thousands, keeping every digit it carries.
fn group_thousands(text: &str) -> String {
    let (sign, rest) = text
        .strip_prefix('-')
        .map_or(("", text), |rest| ("-", rest));
    let (whole, fraction) = rest
        .split_once('.')
        .map_or((rest, None), |(whole, fraction)| (whole, Some(fraction)));
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    match fraction {
        Some(fraction) => format!("{sign}{grouped}.{fraction}"),
        None => format!("{sign}{grouped}"),
    }
}

/// What the user is told when something happens to an order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NoticeText {
    pub title: String,
    pub body: String,
    pub error: bool,
    /// A stable id, so a repeat replaces rather than stacks.
    pub identifier: String,
}

pub fn notice_text(notice: &Notice, broker: &str, spec: Option<&ProductSpec>) -> NoticeText {
    let order: &LiveOrder = &notice.order;
    let side = match order.side {
        Side::Buy => tr_c!("side", "Buy"),
        Side::Sell => tr_c!("side", "Sell"),
    };
    let base = spec.map_or("", |s| s.base.as_str());
    let size = match order.size {
        Some(OrderSize::Base(size)) => format!("{} {base}", display(size)).trim().to_owned(),
        Some(OrderSize::Quote(amount)) => format!(
            "{} {}",
            display(amount),
            spec.map_or("", |s| s.quote.as_str())
        )
        .trim()
        .to_owned(),
        None => String::new(),
    };
    let market = &order.product;
    let what = match order.average_price.or(order.limit_price) {
        Some(price) => tr!(
            "{side} {size} {market} at {price} on {broker}",
            side = side,
            size = size,
            market = market,
            price = display(price),
            broker = broker,
        ),
        None => tr!(
            "{side} {size} {market} on {broker}",
            side = side,
            size = size,
            market = market,
            broker = broker,
        ),
    }
    .replace("  ", " ");
    let (title, error) = match notice.kind {
        NoticeKind::Accepted => (tr!("Order placed"), false),
        NoticeKind::PartiallyFilled => (tr!("Order partly filled"), false),
        NoticeKind::Filled => (tr!("Order filled"), false),
        NoticeKind::Cancelled => (tr!("Order cancelled"), false),
        NoticeKind::Rejected => (tr!("Order rejected"), true),
        NoticeKind::Expired => (tr!("Order expired"), false),
        NoticeKind::NotPlaced => (tr!("Order not placed"), true),
    };
    let body = match (&order.reason, notice.kind) {
        (Some(reason), NoticeKind::Rejected | NoticeKind::Cancelled) => {
            tr!("{what}. {reason}", what = what, reason = reason)
        }
        (_, NoticeKind::PartiallyFilled) => {
            tr!(
                "{what}: {filled} filled.",
                what = what,
                filled = display(order.filled_size)
            )
        }
        (_, NoticeKind::NotPlaced) => tr!(
            "{what}. The broker has no record of it, so nothing was placed.",
            what = what
        ),
        _ => what,
    };
    NoticeText {
        title: title.to_owned(),
        body,
        error,
        identifier: format!(
            "broker-{}-{:?}-{}",
            order.id,
            notice.kind,
            if notice.kind == NoticeKind::PartiallyFilled {
                order.filled_size.normalize().to_string()
            } else {
                String::new()
            }
        ),
    }
}

/// How an order's status reads.
pub fn status_label(status: OrderStatus) -> (&'static str, StatusTone) {
    match status {
        OrderStatus::Pending => (tr!("Pending"), StatusTone::Neutral),
        OrderStatus::Open => (tr_c!("order status", "Open"), StatusTone::Good),
        OrderStatus::CancelQueued => (tr!("Cancelling"), StatusTone::Warning),
        OrderStatus::EditQueued => (tr!("Updating"), StatusTone::Warning),
        OrderStatus::Filled => (tr!("Filled"), StatusTone::Good),
        OrderStatus::Cancelled => (tr!("Cancelled"), StatusTone::Neutral),
        OrderStatus::Expired => (tr!("Expired"), StatusTone::Neutral),
        OrderStatus::Failed => (tr!("Rejected"), StatusTone::Bad),
        OrderStatus::Unknown => (tr!("Unknown"), StatusTone::Warning),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StatusTone {
    Good,
    Warning,
    Bad,
    Neutral,
}

/// What the broker was already asked to do with an order and has not confirmed: until then nothing
/// else can be asked.
pub fn request_in_progress(view: &OrderView) -> Option<&'static str> {
    let cancelling = tr!("A cancel is in progress for this order.");
    let changing = tr!("A change is in progress for this order.");
    match (view.overlay.map(|overlay| overlay.kind), view.order.status) {
        (Some(OverlayKind::CancelRequested), _) | (None, OrderStatus::CancelQueued) => {
            Some(cancelling)
        }
        (Some(OverlayKind::EditRequested { .. }), _) | (None, OrderStatus::EditQueued) => {
            Some(changing)
        }
        _ => None,
    }
}

/// Why an order cannot be edited, or `None` when it can. The rule is the crate's
/// (`model::edit::edit_block`); these are the words.
pub fn edit_blocker(
    order: &LiveOrder,
    caps: Option<&Capabilities>,
    cancelling: bool,
) -> Option<&'static str> {
    edit_block(order, caps, cancelling).map(|block| match block {
        EditBlock::NotOpen => tr!("Only open orders can be edited."),
        EditBlock::Cancelling => tr!("A cancel is in progress for this order."),
        EditBlock::TypeNotEditable => tr!("This type of order cannot be edited."),
        EditBlock::SizedByAmount => tr!("Orders sized by an amount to spend cannot be edited."),
        EditBlock::NotSupported => {
            tr!(
                "This broker does not support editing this market's orders. Cancel the order and place a new one."
            )
        }
        EditBlock::RulesNotRead => tr!("The market's rules have not been read yet."),
    })
}

/// An order size as its two readings, at most one of them set: the amount of the base asset, or the
/// amount of the quote asset to spend.
pub fn base_and_spend(size: Option<OrderSize>) -> (Option<Decimal>, Option<Decimal>) {
    match size {
        Some(OrderSize::Base(size)) => (Some(size), None),
        Some(OrderSize::Quote(amount)) => (None, Some(amount)),
        None => (None, None),
    }
}

/// A size as the lists show it, its figure written by `write`: in the base asset, or "25 (spend)"
/// for a market buy sized by an amount to spend.
pub fn amount_text(
    base: Option<Decimal>,
    spend: Option<Decimal>,
    write: fn(Decimal) -> String,
) -> String {
    match (base, spend) {
        (Some(size), _) => write(size),
        (None, Some(amount)) => tr!("{amount} (spend)", amount = write(amount)),
        (None, None) => "—".to_owned(),
    }
}

/// [`amount_text`] of an order.
pub fn size_text(order: &LiveOrder) -> String {
    let (base, spend) = base_and_spend(order.size);
    amount_text(base, spend, display)
}

/// The type column.
pub fn type_label(order: &LiveOrder) -> String {
    match order.order_type {
        OrderType::Market => tr_c!("order type", "Market"),
        OrderType::Limit if order.post_only => tr!("Limit, post-only"),
        OrderType::Limit => tr!("Limit"),
        OrderType::StopLimit => tr!("Stop-limit"),
        OrderType::StopMarket => tr!("Stop-market"),
        OrderType::TakeProfit => tr!("Take-profit"),
        OrderType::TakeProfitMarket => tr!("Take-profit market"),
        OrderType::Other => tr!("Other"),
    }
    .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_brokers::model::validate::{Field, Issue, IssueKind, Shortfall};
    use degenview_brokers::{OrderId, ProductId, Restrictions, Side, TifKind, Tradability};
    use std::str::FromStr;

    fn d(text: &str) -> Decimal {
        Decimal::from_str(text).unwrap()
    }

    const NOW: i64 = 1_800_000_000_000;

    fn spec() -> ProductSpec {
        ProductSpec {
            id: ProductId::new("BTC-USD"),
            base: "BTC".to_owned(),
            quote: "USD".to_owned(),
            display_name: "BTC-USD".to_owned(),
            price_increment: d("0.01"),
            base_increment: d("0.00000001"),
            quote_increment: d("0.01"),
            base_min: d("0.00001"),
            base_max: Some(d("1000")),
            quote_min: d("1"),
            quote_max: None,
            restrictions: Restrictions::default(),
            fetched_ms: NOW,
        }
    }

    fn said(field: TicketField, problem: TicketProblem) -> String {
        issue_text(&TicketIssue { field, problem })
    }

    #[test]
    fn each_problem_with_the_ticket_is_said_next_to_its_field() {
        assert_eq!(
            said(TicketField::Size, TicketProblem::Missing),
            "Enter a size."
        );
        assert_eq!(
            said(TicketField::StopPrice, TicketProblem::Missing),
            "Enter a stop price."
        );
        assert_eq!(
            said(TicketField::LimitPrice, TicketProblem::Missing),
            "Enter a limit price."
        );
        assert_eq!(
            said(TicketField::Price, TicketProblem::NotANumber),
            "That is not a number."
        );
        assert!(
            said(TicketField::StopPrice, TicketProblem::NoStopReference)
                .contains("no current price")
        );
        let off = Issue {
            field: Field::Price,
            kind: IssueKind::OffIncrement {
                increment: d("0.01"),
                nearest_below: d("90000"),
            },
        };
        assert!(said(TicketField::Price, TicketProblem::Rule(off)).contains("90000"));
        let short = Shortfall {
            asset: "USD".to_owned(),
            needed: d("45000"),
            available: d("1000"),
            estimated: false,
        };
        let text = said(TicketField::Size, TicketProblem::Funds(short.clone()));
        assert_eq!(text, "You have 1,000 USD available; this needs 45,000.");
        let guess = Shortfall {
            estimated: true,
            ..short
        };
        assert!(
            said(TicketField::Size, TicketProblem::Funds(guess)).contains("needs about 45,000")
        );
    }

    #[test]
    fn figures_group_thousands_without_inventing_digits() {
        assert_eq!(display(d("1234567.8900")), "1,234,567.89");
        assert_eq!(display(d("-1234")), "-1,234");
        assert_eq!(display(d("0.00000100")), "0.000001");
        assert_eq!(display(d("999")), "999");
        assert_eq!(display(d("1000")), "1,000");
    }

    #[test]
    fn notices_are_plain_sentences_and_a_rejection_carries_the_reason() {
        use degenview_brokers::{LiveOrder, OrderId};
        let order = |status, reason: Option<&str>| LiveOrder {
            id: OrderId::new("o1"),
            client_id: None,
            product: ProductId::new("BTC-USD"),
            side: Side::Buy,
            order_type: OrderType::Limit,
            status,
            tif: None,
            size: Some(OrderSize::Base(d("0.001"))),
            limit_price: Some(d("90000")),
            stop_price: None,
            stop_direction: None,
            post_only: false,
            filled_size: d("0.0004"),
            filled_value: d("0"),
            average_price: None,
            fees: d("0"),
            created_ms: None,
            updated_ms: None,
            reason: reason.map(str::to_owned),
            stop_triggered: false,
        };
        let spec = spec();
        let text = notice_text(
            &Notice {
                kind: NoticeKind::Filled,
                order: order(OrderStatus::Filled, None),
            },
            "Acme",
            Some(&spec),
        );
        assert_eq!(text.title, "Order filled");
        assert_eq!(text.body, "Buy 0.001 BTC BTC-USD at 90,000 on Acme");
        assert!(!text.error);
        let rejected = notice_text(
            &Notice {
                kind: NoticeKind::Rejected,
                order: order(OrderStatus::Failed, Some("Not enough USD")),
            },
            "Acme",
            Some(&spec),
        );
        assert!(rejected.error);
        assert!(rejected.body.ends_with("Not enough USD"));
        let partial = notice_text(
            &Notice {
                kind: NoticeKind::PartiallyFilled,
                order: order(OrderStatus::Open, None),
            },
            "Acme",
            None,
        );
        assert!(partial.body.contains("0.0004 filled"));
        let lost = notice_text(
            &Notice {
                kind: NoticeKind::NotPlaced,
                order: order(OrderStatus::Failed, None),
            },
            "Acme",
            Some(&spec),
        );
        assert!(lost.error, "an order that is not there is bad news");
        assert_eq!(lost.title, "Order not placed");
        assert!(
            lost.body.ends_with("so nothing was placed."),
            "{}",
            lost.body
        );
        // The same event gives the same identifier (a replay replaces), a later partial a new one.
        let again = notice_text(
            &Notice {
                kind: NoticeKind::Filled,
                order: order(OrderStatus::Filled, None),
            },
            "Acme",
            Some(&spec),
        );
        assert_eq!(again.identifier, text.identifier);
        assert_ne!(partial.identifier, text.identifier);
    }

    #[test]
    fn every_status_has_words() {
        for status in [
            OrderStatus::Pending,
            OrderStatus::Open,
            OrderStatus::CancelQueued,
            OrderStatus::EditQueued,
            OrderStatus::Filled,
            OrderStatus::Cancelled,
            OrderStatus::Expired,
            OrderStatus::Failed,
            OrderStatus::Unknown,
        ] {
            assert!(!status_label(status).0.is_empty());
        }
        assert_eq!(status_label(OrderStatus::CancelQueued).0, "Cancelling");
    }

    fn live_order(status: OrderStatus, kind: OrderType, size: Option<OrderSize>) -> LiveOrder {
        LiveOrder {
            id: OrderId::new("o"),
            client_id: None,
            product: ProductId::new("BTC-USD"),
            side: Side::Buy,
            order_type: kind,
            status,
            tif: None,
            size,
            limit_price: Some(d("100")),
            stop_price: None,
            stop_direction: None,
            post_only: false,
            filled_size: d("0"),
            filled_value: d("0"),
            average_price: None,
            fees: d("0"),
            created_ms: Some(0),
            updated_ms: None,
            reason: None,
            stop_triggered: false,
        }
    }

    fn edit_caps(native_edit: bool) -> Capabilities {
        Capabilities {
            tradable: Tradability::Yes,
            order_types: vec![OrderType::Limit],
            tif: vec![TifKind::GoodTilCancelled],
            stop_limit_tif: vec![],
            post_only: false,
            quote_sized_market: false,
            native_edit,
            atomic_replace: false,
            brackets: false,
        }
    }

    #[test]
    fn what_was_already_asked_of_the_broker_is_told_apart() {
        use degenview_brokers::model::reducer::Overlay;
        let asked = |kind: Option<OverlayKind>, status| {
            let size = Some(OrderSize::Base(d("1")));
            request_in_progress(&OrderView {
                order: live_order(status, OrderType::Limit, size),
                overlay: kind.map(|kind| Overlay { kind, since_ms: 0 }),
            })
        };
        let cancel = Some("A cancel is in progress for this order.");
        let change = Some("A change is in progress for this order.");
        let edit = OverlayKind::EditRequested {
            price: None,
            size: None,
        };
        let cancelled = OverlayKind::CancelRequested;
        assert_eq!(asked(None, OrderStatus::Open), None);
        assert_eq!(asked(Some(cancelled), OrderStatus::Open), cancel);
        assert_eq!(asked(None, OrderStatus::CancelQueued), cancel);
        assert_eq!(asked(Some(edit), OrderStatus::Open), change);
        assert_eq!(asked(None, OrderStatus::EditQueued), change);
    }

    #[test]
    fn only_an_open_priced_base_sized_order_with_native_edit_can_be_edited() {
        let open = live_order(
            OrderStatus::Open,
            OrderType::Limit,
            Some(OrderSize::Base(d("1"))),
        );
        assert_eq!(edit_blocker(&open, Some(&edit_caps(true)), false), None);
        assert!(
            edit_blocker(&open, Some(&edit_caps(false)), false)
                .unwrap()
                .contains("Cancel the order and place a new one."),
            "it says what can be done instead"
        );
        assert!(
            edit_blocker(&open, None, false)
                .unwrap()
                .contains("not been read")
        );
        assert!(
            edit_blocker(&open, Some(&edit_caps(true)), true)
                .unwrap()
                .contains("cancel is in progress")
        );
        let queued = live_order(
            OrderStatus::CancelQueued,
            OrderType::Limit,
            Some(OrderSize::Base(d("1"))),
        );
        assert!(
            edit_blocker(&queued, Some(&edit_caps(true)), false)
                .unwrap()
                .contains("Only open")
        );
        let market = live_order(
            OrderStatus::Open,
            OrderType::Other,
            Some(OrderSize::Base(d("1"))),
        );
        assert!(
            edit_blocker(&market, Some(&edit_caps(true)), false)
                .unwrap()
                .contains("type of order")
        );
        let spend = live_order(
            OrderStatus::Open,
            OrderType::Limit,
            Some(OrderSize::Quote(d("10"))),
        );
        assert!(
            edit_blocker(&spend, Some(&edit_caps(true)), false)
                .unwrap()
                .contains("amount to spend")
        );
    }

    #[test]
    fn rows_say_what_they_are() {
        let mut order = live_order(
            OrderStatus::Open,
            OrderType::Limit,
            Some(OrderSize::Base(d("0.5"))),
        );
        order.post_only = true;
        assert_eq!(type_label(&order), "Limit, post-only");
        assert_eq!(size_text(&order), "0.5");
        assert_eq!(
            size_text(&live_order(
                OrderStatus::Open,
                OrderType::Market,
                Some(OrderSize::Quote(d("25")))
            )),
            "25 (spend)"
        );
    }
}
