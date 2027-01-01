//! The lines of the confirmation shown before an order that costs real money is sent. They state
//! what the order is and, where the venue has said so, what it will cost: the venue's own figures
//! from its preview, labelled as estimates, never the sheet's guess.

use super::draft::{DraftCheck, PreviewResult, TradeDraft};
use super::model::{MarketRules, OrderClass, VenueKind};
use crate::i18n::{tr, tr_c};
use crate::model::broker::ticket::{display, price_at};
use crate::trading::position::{side_word, terms_text};
use degenview_brokers::{Decimal, PositionEffect, PositionPreview};

/// Whether an order must be reviewed before it is sent. One that costs real money is: a market
/// order always, whatever the settings say, and a resting one (limit, stop) when the user asked to
/// confirm those too. On margin every order is, whatever the settings say, and on a test network too:
/// what is practised there should be the steps that real money takes.
pub fn needs_review(
    kind: VenueKind,
    class: OrderClass,
    confirm_resting: bool,
    on_margin: bool,
) -> bool {
    match kind {
        VenueKind::Simulated => false,
        VenueKind::Test => on_margin,
        VenueKind::Live => on_margin || class == OrderClass::Market || confirm_resting,
    }
}

/// `(label, value)` rows, in the order a person checks an order.
pub fn lines(
    draft: &TradeDraft,
    rules: &MarketRules,
    account: Option<&str>,
    check: &DraftCheck,
    preview: Option<&PreviewResult>,
) -> Vec<(String, String)> {
    let estimate = &check.estimate;
    let mut rows = Vec::new();
    if let Some(account) = account {
        rows.push((tr!("Account").to_owned(), account.to_owned()));
    }
    rows.extend([
        (tr!("Market").to_owned(), rules.name.clone()),
        (tr!("Side").to_owned(), draft.side_label().to_owned()),
        (tr!("Type").to_owned(), draft.class.label().to_owned()),
    ]);
    let size = draft.size_text.trim();
    if draft.spend_in_quote {
        rows.push((
            tr!("Spend").to_owned(),
            format!("{size} {}", rules.quote_asset),
        ));
    } else {
        rows.push((
            tr!("Size").to_owned(),
            format!("{size} {}", rules.base_asset),
        ));
    }
    let price = |text: &str| {
        degenview_brokers::model::ticket::parse_decimal(text)
            .ok()
            .flatten()
            .map_or_else(
                || text.trim().to_owned(),
                |value| {
                    format!(
                        "{} {}",
                        price_at(value, rules.price_precision),
                        rules.price_unit
                    )
                },
            )
    };
    if draft.uses_stop_price() {
        rows.push((tr!("Stop price").to_owned(), price(&draft.stop_text)));
    }
    if draft.uses_limit_price() {
        let label = if draft.class == OrderClass::StopLimit {
            tr!("Limit price")
        } else {
            tr!("Price")
        };
        rows.push((label.to_owned(), price(&draft.price_text)));
    }
    if draft.post_only {
        rows.push((
            tr!("Post only").to_owned(),
            tr!("Rests; never takes").to_owned(),
        ));
    }
    if check.reduce_only {
        rows.push(reduce_only_row());
    }
    let position = preview.and_then(|preview| preview.position.as_ref());
    if let Some(position) = position {
        rows.extend(position_rows(position, &rules.base_asset));
    }
    // On margin nothing is paid for the order's value, so there is no total.
    let total = preview
        .and_then(|p| p.total)
        .or(estimate.notional)
        .filter(|_| position.is_none());
    if let Some(total) = total {
        let label = if preview.and_then(|p| p.total).is_some() {
            tr!("Total (venue's estimate)")
        } else {
            tr!("Total (estimate)")
        };
        rows.push((
            label.to_owned(),
            format!("≈ {} {}", display(total), rules.quote_asset),
        ));
    }
    if let Some(fee) = preview.and_then(|p| p.fee).or(estimate.fee) {
        rows.push((
            tr!("Fee (estimate)").to_owned(),
            format!("≈ {} {}", display(fee), rules.quote_asset),
        ));
    }
    if let Some(preview) = preview {
        for warning in &preview.warnings {
            rows.push((tr_c!("warning row", "Note").to_owned(), warning.clone()));
        }
    }
    rows
}

pub fn reduce_only_row() -> (String, String) {
    (
        tr!("Reduce only").to_owned(),
        tr!("Can only make the position smaller").to_owned(),
    )
}

/// What an order does to a position, in words.
pub fn effect_text(effect: PositionEffect) -> &'static str {
    match effect {
        PositionEffect::Opens => tr!("Opens a position"),
        PositionEffect::Increases => tr!("Adds to the position"),
        PositionEffect::Reduces => tr!("Reduces the position"),
        PositionEffect::Closes => tr!("Closes the position"),
        PositionEffect::Flips => tr!("Closes the position and opens one the other way"),
    }
}

/// The lines about a position: what there is, what the order does to it, and on what terms. What
/// the venue did not say is a dash, never a figure of ours.
pub fn position_rows(position: &PositionPreview, base_asset: &str) -> Vec<(String, String)> {
    let money = |value: Option<Decimal>| {
        value.map_or_else(
            || "—".to_owned(),
            |value| format!("≈ {} {}", display(value), position.settle_asset),
        )
    };
    let now = position.before.map_or_else(
        || tr!("None").to_owned(),
        |(side, size)| format!("{} {} {base_asset}", side_word(side), display(size)),
    );
    let mut rows = vec![
        (tr!("Position now").to_owned(), now),
        (
            tr!("This order").to_owned(),
            effect_text(position.effect).to_owned(),
        ),
        (tr!("Order value").to_owned(), money(position.notional)),
        (tr!("Leverage").to_owned(), terms_text(position.terms)),
    ];
    if !matches!(
        position.effect,
        PositionEffect::Reduces | PositionEffect::Closes
    ) {
        rows.push((tr!("Margin needed").to_owned(), money(position.margin)));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::broker::ticket::PriceStep;
    use crate::trading::draft::Estimate;
    use crate::trading::model::TicketCaps;
    use degenview_brokers::{Decimal, MarginMode, MarginTerms, Side};

    fn rules() -> MarketRules {
        MarketRules {
            name: "BTC-USD".to_owned(),
            base_asset: "BTC".to_owned(),
            quote_asset: "USD".to_owned(),
            price_unit: "USD".to_owned(),
            price_step: PriceStep::fixed("0.01".parse().unwrap()),
            price_precision: "0.01".parse().unwrap(),
            size_increment: "0.00000001".parse().unwrap(),
            min_size: "0.00000001".parse().unwrap(),
            min_notional: Decimal::ZERO,
            caps: TicketCaps {
                order_classes: vec![OrderClass::Limit],
                time_in_force: Vec::new(),
                stop_limit_time_in_force: Vec::new(),
                post_only: true,
                reduce_only: false,
                margin: false,
                brackets: false,
                quote_sized_market: true,
                shorting: false,
                edit_in_place: false,
            },
        }
    }

    #[test]
    fn an_order_on_margin_says_what_it_does_to_the_position_and_no_total() {
        let mut draft = TradeDraft::new(Side::Sell);
        draft.size_text = "0.5".to_owned();
        let mut position = PositionPreview {
            before: Some((
                degenview_brokers::PositionSide::Long,
                "0.3".parse().unwrap(),
            )),
            effect: PositionEffect::Flips,
            notional: Some("45000".parse().unwrap()),
            terms: Some(MarginTerms {
                leverage: 20,
                mode: MarginMode::Cross,
            }),
            margin: None,
            settle_asset: "USDC".to_owned(),
        };
        let said = |draft: &TradeDraft, reduce_only, position: &PositionPreview| {
            let check = DraftCheck {
                reduce_only,
                ..DraftCheck::default()
            };
            let preview = PreviewResult {
                accepted: true,
                position: Some(position.clone()),
                ..PreviewResult::default()
            };
            lines(draft, &rules(), None, &check, Some(&preview))
        };
        let rows = said(&draft, false, &position);
        let get = |rows: &[(String, String)], label: &str| {
            rows.iter()
                .find(|(l, _)| l == label)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(get(&rows, "Position now").as_deref(), Some("LONG 0.3 BTC"));
        assert!(get(&rows, "This order").unwrap().contains("other way"));
        assert_eq!(get(&rows, "Leverage").as_deref(), Some("20× · Cross"));
        // The venue did not say: a dash, not a guess.
        assert_eq!(get(&rows, "Margin needed").as_deref(), Some("—"));
        assert!(!rows.iter().any(|(label, _)| label.starts_with("Total")));
        assert_eq!(get(&rows, "Reduce only"), None);

        position.effect = PositionEffect::Reduces;
        let rows = said(&draft, true, &position);
        assert!(get(&rows, "Reduce only").is_some());
        assert_eq!(get(&rows, "Margin needed"), None, "closing needs none");
    }

    #[test]
    fn a_price_has_the_markets_precision_and_grouped_thousands() {
        let inc: Decimal = "0.01".parse().unwrap();
        assert_eq!(price_at("90000".parse().unwrap(), inc), "90,000.00");
        assert_eq!(price_at("90000.5".parse().unwrap(), inc), "90,000.50");
        assert_eq!(price_at("0.12345".parse().unwrap(), inc), "0.12345");
        assert_eq!(price_at("7".parse().unwrap(), "1".parse().unwrap()), "7");
    }

    #[test]
    fn the_confirmation_states_the_order_and_the_venues_own_figures() {
        let mut draft = TradeDraft::new(Side::Buy);
        draft.size_text = "0.001".to_owned();
        draft.price_text = "90000".to_owned();
        draft.post_only = true;
        let estimate = DraftCheck {
            estimate: Estimate {
                notional: Some("90".parse().unwrap()),
                fee: Some("0.4".parse().unwrap()),
                ..Estimate::default()
            },
            ..DraftCheck::default()
        };
        let preview = PreviewResult {
            accepted: true,
            total: Some("90.54".parse().unwrap()),
            fee: Some("0.54".parse().unwrap()),
            warnings: vec!["Large order".to_owned()],
            ..PreviewResult::default()
        };
        let rows = lines(
            &draft,
            &rules(),
            Some("Default portfolio"),
            &estimate,
            Some(&preview),
        );
        let get = |label: &str| {
            rows.iter()
                .find(|(l, _)| l == label)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("Account"), Some("Default portfolio"));
        assert_eq!(
            rows[0].0, "Account",
            "the account is the first thing checked"
        );
        assert_eq!(get("Market"), Some("BTC-USD"));
        assert_eq!(get("Side"), Some("Buy"));
        assert_eq!(get("Type"), Some("Limit"));
        assert_eq!(get("Size"), Some("0.001 BTC"));
        assert_eq!(get("Price"), Some("90,000.00 USD"));
        assert_eq!(get("Post only"), Some("Rests; never takes"));
        assert_eq!(
            get("Total (venue's estimate)"),
            Some("≈ 90.54 USD"),
            "the venue's, not ours"
        );
        assert_eq!(get("Fee (estimate)"), Some("≈ 0.54 USD"));
        assert_eq!(get("Note"), Some("Large order"));
        // Without a preview the sheet's own figures are labelled as such.
        let rows = lines(&draft, &rules(), None, &estimate, None);
        assert!(
            rows.iter()
                .any(|(l, v)| l == "Total (estimate)" && v == "≈ 90 USD")
        );
    }

    #[test]
    fn a_market_order_always_asks_and_a_resting_one_asks_when_told_to_and_only_for_real_money() {
        use VenueKind::{Live, Simulated, Test};
        assert!(!needs_review(Live, OrderClass::Limit, false, false));
        assert!(needs_review(Live, OrderClass::Limit, true, false));
        assert!(
            needs_review(Live, OrderClass::Market, false, false),
            "whatever the settings say"
        );
        for harmless in [Simulated, Test] {
            assert!(
                !needs_review(harmless, OrderClass::Market, true, false),
                "{harmless:?} costs nothing"
            );
        }
    }

    #[test]
    fn on_margin_every_order_asks_whatever_the_settings_say_and_on_a_test_network_too() {
        for class in [OrderClass::Limit, OrderClass::Market] {
            for confirm_resting in [false, true] {
                for kind in [VenueKind::Live, VenueKind::Test] {
                    assert!(needs_review(kind, class, confirm_resting, true), "{kind:?}");
                }
                let paper = VenueKind::Simulated;
                assert!(!needs_review(paper, class, confirm_resting, true));
            }
        }
    }

    #[test]
    fn spending_an_amount_says_spend_not_size() {
        let mut draft = TradeDraft::new(Side::Buy);
        draft.class = OrderClass::Market;
        draft.spend_in_quote = true;
        draft.size_text = "100".to_owned();
        let rows = lines(&draft, &rules(), None, &DraftCheck::default(), None);
        assert!(rows.iter().any(|(l, v)| l == "Spend" && v == "100 USD"));
        assert!(!rows.iter().any(|(l, _)| l == "Size"));
    }

    #[test]
    fn the_labels_follow_the_language_and_the_values_do_not() {
        use crate::i18n::{Locale, with_locale};
        let mut draft = TradeDraft::new(Side::Buy);
        draft.size_text = "0.001".to_owned();
        draft.price_text = "90000".to_owned();
        let rows = |locale| {
            with_locale(locale, || {
                lines(&draft, &rules(), Some("Main"), &DraftCheck::default(), None)
            })
        };
        let english = rows(Locale::ENGLISH);
        let pseudo = rows(Locale::PSEUDO);
        assert_eq!(english.len(), pseudo.len());
        for (plain, shown) in english.iter().zip(&pseudo) {
            assert_ne!(plain.0, shown.0, "{} is a label", plain.0);
        }
        assert_eq!(english[0].1, "Main");
        assert_eq!(pseudo[0].1, "Main", "the account's name is the user's");
        assert_eq!(english[1].1, pseudo[1].1, "the market is provider data");
    }
}
