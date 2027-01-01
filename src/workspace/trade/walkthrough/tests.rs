//! The scenarios, one test each, so that a failure says what does not work. After every step both
//! are looked at: what the interface shows, and what the exchange holds.

use std::time::Duration;

use degenview_brokers::hyperliquid::fake::{
    ACCOUNT, API_WALLET, API_WALLET_KEY, FakeOrder, FakePosition, MARKET,
};
use degenview_brokers::hyperliquid::{FIELD_ACCOUNT, PERP_ID};
use degenview_brokers::{Credentials, Decimal, RuntimeConfig, SecretStore as _};
use eframe::egui::vec2;
use serde_json::json;

use super::test_support::{
    ADDRESS_FIELD, KEY_FIELD, NEVER, ORDER_QUESTION, PERPS, PERPS_TESTNET, Page, REAL_MONEY, SPOT,
    SPOT_TESTNET, TAB, Walk, d,
};
use crate::host::broker::{PROFILE, test_support};
use crate::model::broker::prefs::BrokerPrefs;
use crate::model::broker::ticket::NoticeText;

/// Nothing is read again by itself: what changes at the exchange unannounced stays unknown here
/// until an order asks.
fn only_when_told(config: RuntimeConfig) -> RuntimeConfig {
    let mut config = test_support::runtime(config);
    config.positions_every = NEVER;
    config.safety_poll = NEVER;
    config
}

// ---- 1. Connecting --------------------------------------------------------------------------------

#[test]
fn connecting_takes_an_api_wallet_refuses_a_main_key_and_keeps_no_key_on_screen() {
    // Tall enough for the whole list of places to trade.
    let mut walk = Walk::start_with("BTC", vec2(TAB.x, 4000.0), test_support::runtime);
    walk.see("Choose where to trade");
    walk.press_beside(PERPS, "Connect");
    walk.until("the Brokers page", |walk| walk.app.page == Page::Settings);

    walk.press(&format!("{PERPS}, collapsed"));
    walk.see(ADDRESS_FIELD);
    assert!(!walk.is_pressable("Connect"), "there is nothing to check");

    // The key of the very account that was entered.
    walk.type_into(ADDRESS_FIELD, API_WALLET);
    walk.type_secretly_into(KEY_FIELD, API_WALLET_KEY);
    walk.press("Connect");
    walk.see("That is a wallet's own private key");
    walk.see("It was not kept");
    walk.assert_no_key();

    // The key of another account's own wallet, which only the exchange can tell.
    let role = (200, json!({"role": "user"}));
    walk.exchange
        .rest
        .with_state(|state| state.answers.insert("userRole".to_owned(), role));
    walk.type_into(ADDRESS_FIELD, ACCOUNT);
    walk.press("Connect");
    walk.until("the exchange to be asked about both addresses", |walk| {
        walk.exchange.rest.count("userRole") == 2 && walk.is_pressable("Connect")
    });
    walk.see("That is a wallet's own private key");
    let kept = |walk: &Walk| walk.secrets.is_configured(PERP_ID, PROFILE);
    assert!(!kept(&walk), "a refused key is not saved");
    walk.exchange
        .rest
        .with_state(|state| state.answers.remove("userRole"));

    walk.press("Connect");
    walk.see("Connected");
    walk.until("the key to be saved", kept);
    walk.see_value("Place and cancel orders", "Allowed");
    walk.see_value("Move funds", "Not allowed");
    walk.see("Can place orders");
    assert!(!walk.shows("View only") && !walk.shows("only reads"));
    // On margin every order asks: no switch says that one may not.
    walk.see("Every order, a change of leverage and Cancel all always ask.");
    assert!(!walk.shows("Ask before sending a limit"));
    assert!(!walk.has_text(KEY_FIELD), "the form is gone");
    walk.assert_no_key();

    // Disconnecting takes the key off this computer, and the form that comes back is empty.
    walk.press("Disconnect");
    walk.see(&format!("Disconnect {PERPS}?"));
    walk.press_on_top("Disconnect");
    walk.see(KEY_FIELD);
    walk.see("shown once when the API wallet is created");
    assert!(!walk.is_pressable("Connect"), "both fields are empty");
    walk.until("the key to be gone", |walk| !kept(walk));
    assert!(
        walk.exchange
            .rest
            .with_state(|state| state.actions.is_empty()),
        "connecting signs nothing"
    );
}

/// Saved with half of what the venue asks for: an address and no key. It says what is missing and takes
/// it.
#[test]
fn a_saved_connection_without_a_key_asks_for_it() {
    let mut walk = Walk::start("BTC");
    let half = Credentials::new().with(FIELD_ACCOUNT, ACCOUNT);
    walk.secrets.save(PERP_ID, PROFILE, &half).expect("saved");
    walk.app.hub.brokers().connect_saved(PERP_ID);
    walk.app.page = Page::Settings;
    walk.see("Enter the API wallet's private key.");
    walk.see("Needs attention");
    walk.type_into(ADDRESS_FIELD, ACCOUNT);
    walk.type_secretly_into(KEY_FIELD, API_WALLET_KEY);
    walk.press("Connect");
    walk.see("Connected");
    walk.assert_no_key();
    walk.app.page = Page::Tab;
    walk.can_press("New order");
}

// ---- 2. Spot --------------------------------------------------------------------------------------

#[test]
fn spot_buys_rests_cancels_and_sells_and_shows_balances_and_fees() {
    let mut walk = Walk::connected(SPOT, MARKET);
    let review = |walk: &mut Walk, side: &str| {
        walk.press(&format!("{side} UBTC"));
        walk.see("Place live order?");
        assert_eq!(walk.value_of("Side").as_deref(), Some(side));
        assert_eq!(walk.value_of("Size").as_deref(), Some("0.001 UBTC"));
        walk.place();
        walk.see("Order placed.");
    };

    walk.draft("Buy", "Market", "0.001", None);
    walk.see("Trading fee (0.07%)");
    review(&mut walk, "Buy");
    let bought = walk.orders().remove(0);
    assert_eq!((bought.buy, bought.filled), (true, d("0.001")));
    // The exchange takes its fee out of what was bought.
    assert_eq!(walk.wallet("UBTC"), d("0.5009993"));
    walk.press("Balances");
    walk.see_row("UBTC", &["0.5009993"]);
    let dollars = walk.wallet("USDC");
    assert_eq!(dollars, d("9909.999"));
    walk.see_row("USDC", &["9909.999"]);

    // A limit order far from the price waits, and holds its money.
    walk.draft("Buy", "Limit", "0.001", Some("80000"));
    review(&mut walk, "Buy");
    assert_eq!(walk.waiting().len(), 1);
    walk.see_row("USDC", &["9829.999", "80", "9909.999"]);
    walk.press("Orders");
    walk.see_row("UBTC/USDC", &["BUY", "Limit", "80000", "0 / 0.001", "Open"]);
    // Hyperliquid changes no order in place: the pencil is greyed out, and says so.
    walk.point_at("UBTC/USDC", "Edit price or size");
    walk.see(
        "does not support editing this market's orders. Cancel the order and place a new one.",
    );
    walk.press_beside("UBTC/USDC", "Cancel order");
    walk.until("the cancel at the exchange", |walk| {
        walk.waiting().is_empty()
    });
    assert_eq!(walk.orders()[1].status, "canceled");
    walk.see("0 working");

    walk.draft("Sell", "Market", "0.001", None);
    review(&mut walk, "Sell");
    assert_eq!(walk.wallet("UBTC"), d("0.4999993"));
    let dollars = walk.wallet("USDC");
    assert_eq!(dollars, d("9909.999") + d("89.999") - d("0.0629993"));
    walk.press("Balances");
    walk.see_row("USDC", &[&dollars.normalize().to_string()]);
    // Both trades with their fees, in USDC: the buy's was taken in UBTC.
    walk.press("Fills");
    walk.see_row("UBTC/USDC", &["BUY", "90001", "0.001", "0.0630007"]);
    walk.see_row("UBTC/USDC", &["SELL", "89999", "0.001", "0.0629993"]);
}

/// Hyperliquid numbers most of its spot markets. The top of the order sheet calls them by their
/// asset, with that asset's logo or initials.
#[test]
fn a_numbered_market_is_called_by_its_asset() {
    let mut walk = Walk::connected(SPOT, MARKET);
    for (symbol, asset, number) in [(MARKET, "UBTC", "14"), ("@107", "HYPE", "10")] {
        walk.look_at(symbol);
        walk.see(&format!("{asset} / USDC"));
        walk.see(&format!("Buy {asset}"));
        assert!(walk.has_text(asset), "{symbol}");
        assert!(!walk.has_text(number), "initials made of the number");
        assert_eq!(
            walk.words_with(symbol),
            [""; 0],
            "it says nothing to a reader"
        );
    }
}

#[test]
fn the_spot_test_network_trades_the_one_market_it_matches() {
    let mut walk = Walk::connected(SPOT_TESTNET, MARKET);
    walk.see("Can't trade this market here");
    walk.look_at("PURR/USDC");
    walk.draft("Sell", "Market", "200", None);
    // No question here: it is not real money and nothing is borrowed.
    walk.press("Sell PURR");
    walk.see("Order placed.");
    let sold = walk.orders();
    assert_eq!((sold.len(), sold[0].filled), (1, d("200")));
    walk.press("Balances");
    walk.see_row("PURR", &["4800"]);
    assert_eq!(walk.wallet("PURR"), d("4800"));
}

// ---- 3. Opening a position ------------------------------------------------------------------------

#[test]
fn a_market_order_opens_a_long_after_a_question_that_says_what_it_does() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.see("No open positions");
    walk.see("0.015% / 0.045%");
    walk.draft("Buy", "Market", "0.002", None);
    walk.see("Trading fee (0.045%)");
    walk.see_value("This order", "Opens a position");
    walk.see_figure("Margin needed", "9");
    assert!(walk.has_text("20× · Cross"), "the leverage in force");
    walk.press("Buy BTC");
    walk.see(ORDER_QUESTION);
    walk.see(REAL_MONEY);
    walk.see("LIVE · HYPERLIQUID PERPS");
    for (label, value) in [
        ("Market", "BTC"),
        ("Side", "Buy"),
        ("Type", "Market"),
        ("Size", "0.002 BTC"),
        ("Position now", "None"),
        ("This order", "Opens a position"),
        ("Leverage", "20× · Cross"),
        ("Margin needed", "≈ 9 USDC"),
    ] {
        assert_eq!(walk.value_of(label).as_deref(), Some(value), "{label}");
    }
    walk.see_figure("Order value", "180.002");
    assert!(walk.orders().is_empty(), "asking sends nothing");

    // Back, and nothing was sent; then for real.
    walk.press("Back");
    walk.see_no_more(ORDER_QUESTION);
    assert!(walk.orders().is_empty());
    walk.press("Buy BTC");
    walk.place();
    walk.see("Order placed.");
    assert_eq!(walk.held("BTC"), d("0.002"));
    assert!(!walk.orders()[0].reduce_only);
    walk.see_row("BTC", &["LONG", "0.002", "90001", "90000", "20× · Cross"]);
    // What the exchange lets go of: a tenth of the position's 180 stays.
    walk.see("9,981.92 USDC");
}

/// Whatever was chosen for resting orders once, on margin every order asks.
#[test]
fn a_saved_wish_not_to_be_asked_does_not_hold_on_margin() {
    let mut walk = Walk::connected(PERPS, "BTC");
    let prefs = BrokerPrefs {
        confirm_resting_orders: false,
        ..BrokerPrefs::default()
    };
    walk.prefers(PERP_ID, prefs);
    walk.draft("Buy", "Limit", "0.002", Some("80000"));
    walk.press("Buy BTC");
    walk.see(ORDER_QUESTION);
    assert!(walk.orders().is_empty());
    walk.place();
}

/// The second click of a double click, and any more, lands where the first was. It must not press
/// the button that sends.
#[test]
fn a_double_click_never_answers_the_question_it_opens() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.draft("Buy", "Market", "0.002", None);
    walk.answer_too_fast("Buy BTC", "Place order");
    assert!(walk.orders().is_empty(), "an order went out");
    walk.place();
    walk.press("Positions");
    walk.see_row("BTC", &["LONG", "0.002"]);

    walk.press_beside("BTC", "Leverage and margin mode");
    walk.type_leverage("5");
    walk.answer_too_fast("Review change", "Change leverage");
    assert_eq!(walk.exchange.rest.count("updateLeverage"), 0);
    walk.press("Change leverage");
    walk.see_row("BTC", &["LONG", "5× · Cross"]);

    walk.press_beside("BTC", "Stop loss or take profit");
    walk.type_into("Trigger price", "85000");
    walk.answer_too_fast("Review order", "Place order");
    assert_eq!(walk.orders().len(), 1);
    walk.place();

    walk.press_beside("BTC", "Close position");
    walk.see("Closes the position");
    walk.answer_too_fast("Review order", "Place order");
    assert_eq!(walk.held("BTC"), d("0.002"));
    walk.place();
    walk.see("No open positions");
}

// ---- 4. Leverage ----------------------------------------------------------------------------------

#[test]
fn leverage_and_margin_mode_change_only_after_a_question_and_an_order_is_held_to_them() {
    let mut walk = Walk::connected(PERPS, "BTC");
    let in_force = |walk: &Walk, coin: &str| {
        walk.exchange
            .rest
            .with_state(|state| state.leverage_of(coin))
    };
    let changes = |walk: &Walk| walk.exchange.rest.count("updateLeverage");
    assert_eq!(in_force(&walk, "BTC"), (true, 20));

    walk.press("Change…");
    walk.see("At most 40×");
    walk.assert_still("Review change");
    assert!(!walk.is_pressable("Review change"), "nothing is changed");
    walk.type_leverage("41");
    walk.see("a whole number from 1 to 40");
    assert!(!walk.is_pressable("Review change"));
    walk.type_leverage("5");
    walk.press("Isolated");
    walk.press("Review change");
    walk.see("Change the leverage?");
    assert_eq!(
        walk.value_of("In force now").as_deref(),
        Some("20× · Cross")
    );
    assert_eq!(
        walk.value_of("Afterwards").as_deref(),
        Some("5× · Isolated")
    );
    assert_eq!(changes(&walk), 0, "asking changes nothing");
    walk.press("Change leverage");
    walk.see("Leverage in BTC is now 5× · Isolated.");
    assert_eq!(in_force(&walk, "BTC"), (false, 5));
    assert_eq!(changes(&walk), 1);

    // An order is worked out with it: 180 of value at 5×.
    walk.open_position("Buy", "0.002", "BTC");
    walk.see_row("BTC", &["LONG", "5× · Isolated"]);
    // And from the position's own row.
    walk.press_beside("BTC", "Leverage and margin mode");
    walk.type_leverage("3");
    walk.press("Review change");
    walk.press("Change leverage");
    walk.see_row("BTC", &["LONG", "3× · Isolated"]);
    assert_eq!(in_force(&walk, "BTC"), (false, 3));

    // Changed on the exchange's own site while the question is open: the order is not sent.
    walk.draft("Buy", "Market", "0.001", None);
    walk.press("Buy BTC");
    walk.see(ORDER_QUESTION);
    assert_eq!(walk.value_of("Leverage").as_deref(), Some("3× · Isolated"));
    walk.elsewhere("leverage BTC cross 10");
    walk.press("Place order");
    walk.see("The leverage changed since you checked this order");
    walk.see("Nothing was sent.");
    assert_eq!(walk.orders().len(), 1);
    assert_eq!(walk.held("BTC"), d("0.002"));
}

/// A read that failed is not a change that failed: the sheet says which it was and reads again.
#[test]
fn a_leverage_that_could_not_be_read_can_be_read_again() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.can_press("Change…");
    walk.exchange.rest.with_state(|state| {
        let refused = (400, json!(null));
        state.answers.insert("activeAssetData".to_owned(), refused)
    });
    walk.press("Change…");
    walk.see("Leverage not read");
    assert!(!walk.shows("Leverage not changed"), "nothing was to change");
    assert!(!walk.is_pressable("Review change"));
    walk.exchange
        .rest
        .with_state(|state| state.answers.remove("activeAssetData"));
    walk.press("Try again");
    walk.see("At most 40×");
    assert!(!walk.shows("Leverage not read"));
}

#[test]
fn a_market_with_isolated_margin_only_offers_no_cross() {
    let mut walk = Walk::connected(PERPS, "SOL");
    walk.press("Change…");
    walk.see("This market allows isolated margin only.");
    walk.see("At most 10×");
    assert!(!walk.has_button("Cross"));
    assert!(!walk.has_button("Isolated"));
    walk.type_leverage("2");
    walk.press("Review change");
    walk.press("Change leverage");
    walk.see("Leverage in SOL is now 2× · Isolated.");
    let in_force = walk
        .exchange
        .rest
        .with_state(|state| state.leverage_of("SOL"));
    assert_eq!(in_force, (false, 2));
}

// ---- 5. Closing -----------------------------------------------------------------------------------

#[test]
fn a_position_is_closed_in_part_and_then_in_full_by_orders_that_only_reduce() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    let close = |walk: &mut Walk, part: Option<&str>, effect: &str| {
        walk.press_beside("BTC", "Close position");
        walk.assert_still("Review order");
        if let Some(part) = part {
            walk.press(part);
        }
        walk.see(effect);
        walk.press("Review order");
        let title = "Close this position?";
        walk.see(title);
        let said = |label| walk.value_in_dialog(title, label);
        assert_eq!(said("This order").as_deref(), Some(effect));
        assert_eq!(
            said("Reduce only").as_deref(),
            Some("Can only make the position smaller")
        );
        assert_eq!(said("Margin needed"), None, "closing needs none");
        walk.place();
        assert!(walk.orders().last().expect("sent").reduce_only);
    };
    close(&mut walk, Some("50%"), "Reduces the position");
    assert_eq!(walk.held("BTC"), d("0.001"));
    walk.see_row("BTC", &["LONG", "0.001"]);

    close(&mut walk, None, "Closes the position");
    assert_eq!(walk.held("BTC"), Decimal::ZERO);
    walk.see("No open positions");
    assert_eq!(walk.orders().len(), 3);
}

/// The exchange takes a closing order worth less than 10 only for a whole position. Another order
/// closes the rest while the sheet is open: what was a part is the whole now, and can be sent.
#[test]
fn a_part_that_becomes_the_whole_position_can_be_closed_though_it_is_small() {
    let mut walk = Walk::start("BTC");
    walk.elsewhere("price BTC 48600");
    walk.connect(PERPS);
    walk.open_position("Buy", "0.0005", "BTC");
    walk.trade("Sell", "Limit", "0.0003", Some("49000"), "BTC");
    walk.press_beside("BTC", "Close position");
    walk.type_into("Amount", "0.0002");
    walk.see("Closing a part of a position takes an order worth at least 10 USDC.");
    assert!(!walk.is_pressable("Review order"));

    walk.elsewhere("price BTC 49000");
    assert_eq!(walk.held("BTC"), d("0.0002"));
    walk.see("Closes the position");
    assert!(!walk.shows("Closing a part of a position"));
    walk.press("Review order");
    walk.place();
    assert_eq!(walk.held("BTC"), Decimal::ZERO);
    walk.see("No open positions");
}

/// A position that lost value is worth less than 10, and is closed like any other.
#[test]
fn a_whole_position_worth_less_than_an_order_must_be_is_closed() {
    let mut walk = Walk::start("BTC");
    walk.elsewhere("price BTC 48600");
    walk.connect(PERPS);
    walk.open_position("Buy", "0.00022", "BTC");
    walk.elsewhere("price BTC 40000");
    walk.see_row("BTC", &["LONG", "0.00022", "40000"]);
    walk.press_beside("BTC", "Close position");
    walk.see("Closes the position");
    walk.press("Review order");
    walk.see("Close this position?");
    walk.place();
    assert_eq!(walk.held("BTC"), Decimal::ZERO);
    assert_eq!(walk.orders().len(), 2);
    walk.see("No open positions");
}

/// For a moment the book is too wide for a market order. Nobody touches the sheet, and it can be sent
/// once the moment is over.
#[test]
fn a_close_that_was_refused_for_a_moment_can_be_sent_after_it() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    let level = |price: &str| json!([{"px": price, "sz": "1", "n": 1}]);
    let wide = json!({"coin": "BTC", "time": 1, "levels": [level("70000"), level("110000")]});
    walk.exchange
        .rest
        .with_state(|state| state.answers.insert("l2Book".to_owned(), (200, wide)));
    walk.press_beside("BTC", "Close position");
    walk.see("too far for a market order");
    assert!(!walk.is_pressable("Review order"));
    walk.exchange
        .rest
        .with_state(|state| state.answers.remove("l2Book"));
    walk.press("Review order");
    walk.place();
    walk.see("No open positions");
}

/// A part of the position is closed elsewhere while the order sheet is open, its order checked: what
/// it says of the order, and the question, are about the position there is now.
#[test]
fn an_order_is_checked_again_when_the_position_has_changed() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    walk.draft("Sell", "Market", "0.001", None);
    walk.see_value("This order", "Reduces the position");
    walk.exchange.rest.with_state(|state| {
        let position = state.positions.get_mut("BTC").expect("open");
        position.size = d("0.001");
    });
    walk.see_row("BTC", &["LONG", "0.001"]);
    walk.see_soon("Closes the position");
    walk.press("Sell BTC");
    walk.see(ORDER_QUESTION);
    let now = walk.value_in_dialog(ORDER_QUESTION, "Position now");
    assert_eq!(now.as_deref(), Some("LONG 0.001 BTC"));
    walk.place();
    walk.see("No open positions");
}

/// The average of several orders has more digits than the market's prices: it is written like them, in
/// the table and in the sheet that closes the position alike.
#[test]
fn an_average_entry_is_written_as_the_markets_prices_are() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    walk.exchange.rest.with_state(|state| {
        let position = state.positions.get_mut("BTC").expect("open");
        position.entry = d("90412.3333333");
    });
    walk.see_row("BTC", &["LONG", "0.002", "90412.3"]);
    walk.press_beside("BTC", "Close position");
    walk.until("the entry as in the table", |walk| {
        walk.has_text("BTC LONG 0.002 BTC from 90,412.3")
    });
}

// ---- 6. Stop loss and take profit -----------------------------------------------------------------

/// Protects a position both ways, moves the price to each end in turn, and looks that the one that
/// is reached closes the position and the other one ends.
fn both_protections(side: &str, stop: &str, target: &str, to_stop: &str, to_target: &str) {
    let mut walk = Walk::connected(PERPS, "BTC");
    for (price, fires) in [(to_stop, "sl"), (to_target, "tp")] {
        walk.open_position(side, "0.002", "BTC");
        walk.protect("BTC", "Stop loss", stop);
        walk.protect("BTC", "Take profit", target);
        let waiting = walk.waiting();
        assert_eq!(waiting.len(), 2);
        assert!(waiting.iter().all(|order| order.reduce_only));
        walk.press("Orders");
        let closing = if side == "Buy" { "SELL" } else { "BUY" };
        walk.see_row("BTC", &[closing, stop]);
        walk.see_row("BTC", &[closing, target]);
        // In the order sheet too they are not taken for limit orders at those prices.
        walk.until("both named in the panel and in the sheet", |walk| {
            walk.times("Stop-market") == 2 && walk.times("Take-profit market") == 2
        });
        walk.see("2 working");

        // Near neither of them: both go on waiting.
        walk.elsewhere("price BTC 90500");
        assert_eq!(walk.waiting().len(), 2);
        walk.elsewhere(&format!("price BTC {price}"));
        assert_eq!(walk.held("BTC"), Decimal::ZERO);
        let role = |order: &FakeOrder| order.trigger.as_ref().map(|(_, role)| role.clone());
        for order in waiting {
            let now = walk
                .orders()
                .into_iter()
                .find(|now| now.id == order.id)
                .expect("still listed");
            if role(&order).as_deref() == Some(fires) {
                assert_eq!((now.status.as_str(), now.filled), ("filled", d("0.002")));
            } else {
                assert_ne!(now.status, "open", "it ends with the position");
                assert_eq!(now.filled, Decimal::ZERO);
            }
        }
        walk.see("0 working");
        walk.press("Positions");
        walk.see("No open positions");
        walk.elsewhere("price BTC 90000");
    }
}

#[test]
fn a_stop_loss_and_a_take_profit_close_a_long_and_the_other_one_ends() {
    both_protections("Buy", "85000", "95000", "84900", "95100");
}

#[test]
fn a_stop_loss_and_a_take_profit_close_a_short_and_the_other_one_ends() {
    both_protections("Sell", "95000", "85000", "95100", "84900");
}

/// The position's own row says what waits for it at the exchange, and that a stop placed for less than
/// the position holds now does not cover the rest.
#[test]
fn a_position_says_which_stop_waits_for_it_and_whether_that_covers_it() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    // Neither a stop loss nor a take profit.
    walk.until("two times none", |walk| walk.times("None") == 2);
    walk.protect("BTC", "Stop loss", "85000");
    walk.see_row("BTC", &["LONG", "0.002", "85000", "None"]);

    walk.trade("Buy", "Market", "0.002", None, "BTC");
    assert_eq!(walk.held("BTC"), d("0.004"));
    walk.see("85,000.0, covers 50%");

    // The stop ends: the row does not go on showing it.
    walk.press("Orders");
    walk.press_beside("BTC", "Cancel order");
    walk.until("the stop to end", |walk| walk.waiting().is_empty());
    walk.press("Positions");
    walk.see_no_more("covers 50%");
    walk.until("two times none again", |walk| walk.times("None") == 2);
    walk.protect("BTC", "Take profit", "95000");
    walk.see_row("BTC", &["LONG", "0.004", "None", "95000"]);
}

/// An account with one balance for spot and perpetuals, and little in it: 14.29 USDC, twice leveraged
/// with margin of the position's own.
#[test]
fn a_small_position_in_an_account_with_one_balance_is_opened_protected_and_closed() {
    let mut walk = Walk::start("BTC");
    walk.elsewhere("unified 14.29");
    walk.elsewhere("price BTC 48600");
    walk.connect(PERPS);
    walk.see("14.29 USDC");
    walk.press("Change…");
    walk.type_leverage("2");
    walk.press("Isolated");
    walk.press("Review change");
    walk.press("Change leverage");
    walk.see("Leverage in BTC is now 2× · Isolated.");

    walk.draft("Buy", "Market", "0.00025", None);
    walk.see_figure("Margin needed", "6.075");
    walk.press("Buy BTC");
    walk.see(ORDER_QUESTION);
    assert_eq!(walk.value_of("Leverage").as_deref(), Some("2× · Isolated"));
    walk.place();
    assert_eq!(walk.held("BTC"), d("0.00025"));
    walk.press("Positions");
    walk.see_row("BTC", &["LONG", "0.00025", "2× · Isolated"]);
    // The margin of the position is held, and nothing says that there is no money.
    walk.see("8.21 USDC");
    walk.protect("BTC", "Stop loss", "43000");
    walk.protect("BTC", "Take profit", "53000");
    walk.see_row("BTC", &["LONG", "43000", "53000"]);

    // Half of it is worth 6: the exchange takes that only for a whole position.
    walk.press_beside("BTC", "Close position");
    walk.press("50%");
    walk.see("Closing a part of a position takes an order worth at least 10 USDC.");
    assert!(!walk.is_pressable("Review order"));
    walk.press("100%");
    walk.see("Closes the position");
    walk.press("Review order");
    walk.place();
    walk.see("No open positions");
    walk.see("14.28 USDC");
    assert!(walk.waiting().is_empty(), "the stops end with the position");
}

// ---- 7. A limit order beside a stop ---------------------------------------------------------------

#[test]
fn a_closing_limit_order_beside_a_stop_never_opens_a_position_the_other_way() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    walk.protect("BTC", "Stop loss", "85000");

    let warning = "the order opens one the other way";
    walk.draft("Sell", "Limit", "0.002", Some("95000"));
    walk.see_value("This order", "Closes the position");
    assert!(!walk.shows(warning), "Reduce only is on by itself");
    walk.press("Reduce only");
    walk.see(warning);
    walk.press("Reduce only");
    walk.see_no_more(warning);
    walk.press("Sell BTC");
    walk.see(ORDER_QUESTION);
    assert_eq!(
        walk.value_of("Reduce only").as_deref(),
        Some("Can only make the position smaller")
    );
    walk.place();
    let limit = walk.orders().pop().expect("sent");
    assert!(limit.reduce_only && !limit.buy && limit.trigger.is_none());

    walk.elsewhere("price BTC 84900");
    walk.see("No open positions");
    assert!(walk.waiting().is_empty(), "the limit order ended too");
    // Where the limit order would have sold.
    walk.elsewhere("price BTC 96000");
    walk.wait_for(Duration::from_millis(500));
    assert_eq!(walk.held("BTC"), Decimal::ZERO);
    assert!(walk.shows("No open positions"));
    walk.press("Orders");
    walk.see("0 working");
}

// ---- 8. Filled in part ----------------------------------------------------------------------------

#[test]
fn a_resting_order_shows_what_of_it_is_filled_and_the_rest_is_cancelled() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.trade("Buy", "Limit", "0.002", Some("80000"), "BTC");
    walk.press("Orders");
    walk.see_row("BTC", &["BUY", "80000", "0 / 0.002", "Open"]);
    walk.elsewhere("fill last 0.0005");
    walk.see_row("BTC", &["BUY", "80000", "0.0005 / 0.002", "Open"]);
    walk.press("Positions");
    walk.see_row("BTC", &["LONG", "0.0005", "80000"]);

    walk.press("Orders");
    walk.press_beside("BTC", "Cancel order");
    walk.see("0 working");
    let order = walk.orders().remove(0);
    assert_eq!(
        (order.status.as_str(), order.filled),
        ("canceled", d("0.0005"))
    );
    walk.press("History");
    walk.see_row("BTC", &["BUY", "0.0005 / 0.002", "Cancelled"]);
    walk.press("Positions");
    walk.see_row("BTC", &["LONG", "0.0005"]);
    assert_eq!(walk.held("BTC"), d("0.0005"));
}

/// With the switch on, the cross in the order sheet asks as the one in the panel does, whether the
/// panel is open or not.
#[test]
fn the_cross_in_the_order_sheet_asks_when_the_user_wants_to_be_asked() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    walk.protect("BTC", "Stop loss", "85000");
    walk.app.page = Page::Settings;
    walk.press("Ask before cancelling a single order");
    walk.app.page = Page::Tab;
    for is_panel_open in [true, false] {
        if !is_panel_open {
            walk.press("Close the trading panel");
        }
        walk.press_beside("0.002 @ 85,000", "Cancel this order");
        walk.see("Cancel this order?");
        assert_eq!(walk.waiting().len(), 1, "asking cancels nothing");
        walk.press("Keep");
        walk.see_no_more("Cancel this order?");
        assert_eq!(walk.waiting().len(), 1);
    }
    walk.press_beside("0.002 @ 85,000", "Cancel this order");
    walk.press("Cancel 1 order");
    walk.until("the cancel at the exchange", |walk| {
        walk.waiting().is_empty()
    });
    walk.see_no_more("0.002 @ 85,000");
}

// ---- 9. Lost on the way ---------------------------------------------------------------------------

/// An order whose answer is lost, and which the exchange cannot find by its id for now.
fn lose_the_answer(walk: &mut Walk, kind: &str, price: Option<&str>) {
    walk.exchange
        .rest
        .with_state(|state| state.miss_client_lookup = true);
    walk.elsewhere("lose answer");
    walk.draft("Buy", kind, "0.002", price);
    walk.press("Buy BTC");
    walk.press("Place order");
    walk.see("It may or may not have been placed.");
    walk.press("Orders");
}

fn find_it(walk: &mut Walk) {
    walk.exchange
        .rest
        .with_state(|state| state.miss_client_lookup = false);
}

#[test]
fn an_order_whose_answer_is_lost_is_unconfirmed_then_found_and_never_doubled() {
    let mut walk = Walk::connected(PERPS, "BTC");
    lose_the_answer(&mut walk, "Market", None);
    walk.see_row("BTC", &["BUY", "Market", "Unconfirmed"]);
    walk.wait_for(Duration::from_millis(500));
    assert!(walk.shows("Unconfirmed"));
    assert_eq!(walk.orders().len(), 1);

    find_it(&mut walk);
    walk.see_no_more("Unconfirmed");
    walk.see_row("BTC", &["BUY", "Market", "Filled"]);
    assert_eq!(walk.rows("BTC").len(), 1, "one order, one row");
    assert_eq!(walk.orders().len(), 1, "exactly one order");
    assert_eq!(walk.exchange.rest.count("order"), 1, "sent exactly once");
    assert!(walk.app.said.iter().all(|said| !said.error));
    walk.press("Positions");
    walk.see_row("BTC", &["LONG", "0.002"]);
    assert_eq!(walk.held("BTC"), d("0.002"));
}

/// One that rests is listed among the open orders before it is looked up: it is live, and is not
/// shown a second time as unconfirmed.
#[test]
fn an_order_whose_answer_is_lost_and_that_is_listed_is_one_row() {
    let mut walk = Walk::connected(PERPS, "BTC");
    lose_the_answer(&mut walk, "Limit", Some("80000"));
    walk.see_row("BTC", &["BUY", "80000", "0 / 0.002", "Open"]);
    assert_eq!(walk.rows("BTC").len(), 1, "one order, one row");
    walk.see("1 working");
    find_it(&mut walk);
    walk.wait_for(Duration::from_millis(500));
    assert_eq!(walk.rows("BTC").len(), 1);
    assert_eq!(walk.orders().len(), 1);
    assert_eq!(walk.exchange.rest.count("order"), 1);
}

#[test]
fn an_order_that_never_arrived_is_said_to_be_not_placed_only_after_its_end() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.elsewhere("lose request");
    walk.draft("Buy", "Limit", "0.002", Some("80000"));
    walk.press("Buy BTC");
    walk.press("Place order");
    walk.see("It may or may not have been placed.");
    walk.press("Orders");
    walk.see_row("BTC", &["BUY", "80000", "Unconfirmed"]);
    walk.wait_for(Duration::from_secs(1));
    let is_end = |said: &&NoticeText| said.title == "Order not placed" && said.error;
    let told = |walk: &Walk| walk.app.said.iter().filter(is_end).count();
    assert_eq!(told(&walk), 0, "it could still arrive");
    assert!(walk.shows("Unconfirmed"));

    // The order lives a minute; the exchange's clock and this one's go past that and a margin.
    walk.clock.advance(5 * 60_000);
    walk.see("nothing was placed");
    walk.see_no_row("BTC");
    walk.see("0 working");
    walk.wait_for(Duration::from_millis(500));
    assert_eq!(told(&walk), 1);
    assert!(walk.orders().is_empty(), "nothing is at the exchange");
    assert_eq!(walk.held("BTC"), Decimal::ZERO);
}

/// Nothing looks an unconfirmed order up by itself, past the one time right after it was lost.
fn looked_up_by_hand(config: RuntimeConfig) -> RuntimeConfig {
    let mut config = test_support::runtime(config);
    config.reconcile_every = NEVER;
    config
}

/// "Check" only looks. An order that never arrived was approved for the price and the position of
/// another moment: it is sent again only as a new one, with its question.
#[test]
fn checking_a_lost_order_never_sends_it_again() {
    let mut walk = Walk::connected_with(PERPS, "BTC", looked_up_by_hand);
    walk.elsewhere("lose request");
    walk.draft("Buy", "Market", "0.002", None);
    walk.press("Buy BTC");
    walk.press("Place order");
    walk.see("It may or may not have been placed.");
    walk.press("Orders");
    walk.see_row("BTC", &["BUY", "Unconfirmed"]);
    let sent = |walk: &Walk| walk.exchange.rest.with_state(|state| state.actions.len());
    let before = sent(&walk);

    walk.press("Check");
    walk.see("The broker does not list the order yet.");
    walk.see("Nothing was sent again.");
    walk.see_row("BTC", &["BUY", "Unconfirmed"]);
    assert_eq!(sent(&walk), before);

    // The market moves on, and the order's time ends.
    walk.elsewhere("price BTC 97000");
    walk.clock.advance(5 * 60_000);
    // Until the connection has read the exchange's time after the jump, the answer is "not yet".
    let ended = "it can no longer arrive: it was not placed.";
    for _ in 0..30 {
        if walk.shows(ended) {
            break;
        }
        if walk.is_pressable("Check") {
            walk.press("Check");
        }
        walk.wait_for(Duration::from_secs(1));
    }
    walk.see(ended);
    walk.see_no_row("BTC");
    walk.wait_for(Duration::from_secs(1));
    assert_eq!(sent(&walk), before, "it was sent again");
    assert!(walk.orders().is_empty());
    assert_eq!(walk.held("BTC"), Decimal::ZERO);

    // Wanted still, it is a new order at the price of now, and asks.
    walk.draft("Buy", "Market", "0.002", None);
    walk.press("Buy BTC");
    walk.see(ORDER_QUESTION);
    walk.see_figure("Order value", "194.002");
    walk.place();
    assert_eq!(walk.orders().len(), 1);
}

/// The answer to a cancel comes when its question is long closed, and with the panel closed as well.
#[test]
fn a_cancel_that_came_too_late_says_so_with_the_panel_closed() {
    let mut walk = Walk::connected_with(PERPS, "BTC", only_when_told);
    let prefs = BrokerPrefs {
        confirm_single_cancel: true,
        ..BrokerPrefs::default()
    };
    walk.prefers(PERP_ID, prefs);
    walk.trade("Buy", "Limit", "0.002", Some("80000"), "BTC");
    // What the order set off is read; nothing is, after that.
    walk.wait_for(Duration::from_secs(2));
    walk.press("Close the trading panel");
    walk.press_beside("0.002 @ 80,000", "Cancel this order");
    walk.see("Cancel this order?");
    walk.exchange.rest.with_state(|state| {
        state.orders[0].filled = state.orders[0].size;
        "filled".clone_into(&mut state.orders[0].status);
    });
    walk.press("Cancel 1 order");
    walk.see("One order had already filled.");
    assert_eq!(walk.orders()[0].status, "filled");
}

// ---- 10. A connection that drops, a position that is gone -------------------------------------------

#[test]
fn orders_pause_while_the_stream_is_down_and_what_happened_meanwhile_is_read() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    walk.draft("Buy", "Market", "0.001", None);
    walk.see_value("This order", "Adds to the position");
    walk.press("Buy BTC");
    walk.see(ORDER_QUESTION);

    walk.exchange.stream.refuse_subscriptions(true);
    walk.elsewhere("drop");
    walk.see("Orders are paused until it is back.");
    walk.see("Reconnecting (");
    assert!(!walk.shows(ORDER_QUESTION), "nothing to approve now");
    // Said beside the reason why, not only when it is over.
    assert!(walk.shows("The check of this order is out of date. Nothing was sent."));
    assert!(!walk.has_button("Buy BTC") && !walk.is_pressable("New order"));
    walk.elsewhere("close BTC");
    assert_eq!(walk.held("BTC"), Decimal::ZERO);

    walk.exchange.stream.refuse_subscriptions(false);
    walk.see_no_more("Orders are paused until it is back.");
    walk.see("The check of this order is out of date. Nothing was sent.");
    walk.see("No open positions");
    assert!(!walk.shows(ORDER_QUESTION), "the question is not back");
    assert_eq!(
        walk.orders().len(),
        2,
        "the one that opened it and the one made elsewhere"
    );
    // And it trades again, from what is typed already.
    walk.see_value("This order", "Opens a position");
    walk.press("Buy BTC");
    walk.see(ORDER_QUESTION);
    walk.place();
    walk.see_row("BTC", &["LONG", "0.001"]);
    assert_eq!(walk.held("BTC"), d("0.001"));
}

/// Opens each question there is, one after the other, and has `lose_connection` happen while it is
/// open. None may be left, and each says that nothing was sent.
fn questions_end_with_the_connection(lose_connection: fn(&mut Walk)) {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    let sent = |walk: &Walk| walk.exchange.rest.with_state(|state| state.actions.len());
    let before = sent(&walk);
    let out_of_date = "The check of this order is out of date. Nothing was sent.";

    walk.draft("Buy", "Market", "0.001", None);
    walk.press("Buy BTC");
    walk.see(ORDER_QUESTION);
    lose_connection(&mut walk);
    walk.see_soon(out_of_date);
    assert!(!walk.shows(ORDER_QUESTION));
    walk.can_press("Buy BTC");

    walk.press_beside("BTC", "Close position");
    walk.press("Review order");
    walk.see("Close this position?");
    lose_connection(&mut walk);
    walk.see("Order not placed");
    walk.see_soon(out_of_date);
    assert!(!walk.shows("Close this position?"));
    walk.can_press("Review order");
    walk.press("Cancel");

    walk.press_beside("BTC", "Leverage and margin mode");
    walk.type_leverage("5");
    walk.press("Review change");
    walk.see("Change the leverage?");
    lose_connection(&mut walk);
    walk.see_soon("The connection changed. Nothing was sent.");
    assert!(!walk.shows("Change the leverage?"));

    // The form itself outlives it, and reads again what is in force.
    walk.until("the row's buttons", |walk| {
        walk.is_pressable("Leverage and margin mode")
    });
    walk.press_beside("BTC", "Leverage and margin mode");
    walk.type_leverage("7");
    lose_connection(&mut walk);
    walk.elsewhere("leverage BTC isolated 3");
    walk.can_press("Review change");
    assert!(walk.has_text("7"), "what was typed stays");
    walk.press("Cancel");
    assert_eq!(sent(&walk), before, "nothing was sent through all of it");
}

#[test]
fn an_open_question_ends_when_the_connection_drops_before_the_users_eyes() {
    questions_end_with_the_connection(|walk| {
        walk.exchange.stream.refuse_subscriptions(true);
        walk.elsewhere("drop");
        walk.see("Reconnecting (");
        walk.exchange.stream.refuse_subscriptions(false);
        walk.see_no_more("Reconnecting (");
    });
}

/// The window is hidden, or the tab in the background: no frame ever sees that the connection was
/// lost.
#[test]
fn an_open_question_ends_with_a_connection_that_dropped_unseen() {
    questions_end_with_the_connection(|walk| walk.drop_unseen(PERP_ID));
}

#[test]
fn an_order_on_a_position_that_was_closed_elsewhere_is_not_sent_and_says_so() {
    let mut walk = Walk::connected_with(PERPS, "BTC", only_when_told);
    walk.open_position("Buy", "0.002", "BTC");
    // What the order set off is read; nothing is, after that.
    walk.wait_for(Duration::from_secs(2));
    let gone = |walk: &Walk| {
        walk.exchange
            .rest
            .with_state(|state| state.positions.remove("BTC"))
            .expect("it was open")
    };
    let back = |walk: &Walk, position: FakePosition| {
        walk.exchange
            .rest
            .with_state(|state| state.positions.insert("BTC".to_owned(), position));
    };
    let actions = |walk: &Walk| walk.exchange.rest.with_state(|state| state.actions.len());
    let sent = actions(&walk);

    // From the position's own sheet.
    walk.press_beside("BTC", "Close position");
    walk.see("Closes the position");
    walk.press("Review order");
    walk.see("Close this position?");
    let position = gone(&walk);
    walk.press("Place order");
    walk.see("Order not placed");
    walk.see("There is no open position to reduce. Nothing was sent.");
    assert_eq!(actions(&walk), sent);
    back(&walk, position);
    walk.press("Cancel");
    walk.see_no_more("Order not placed");

    // From the order sheet, where Reduce only is on by itself. Turned off it is refused for an order
    // that trades at once and closes the position, and taken for one that may be meant for later.
    walk.draft("Sell", "Market", "0.002", None);
    walk.press("Reduce only");
    walk.see("so it has to be reduce only");
    assert!(!walk.is_pressable("Sell BTC"));
    // Turning it on again is the way out.
    walk.press("Reduce only");
    walk.see_no_more("so it has to be reduce only");
    walk.can_press("Sell BTC");
    let changed = "The position changed since you checked this order";
    for (only_reduces, words) in [
        (
            true,
            "There is no open position to reduce. Nothing was sent.",
        ),
        (false, changed),
    ] {
        if only_reduces {
            walk.draft("Sell", "Market", "0.002", None);
        } else {
            walk.draft("Sell", "Limit", "0.002", Some("95000"));
            walk.press("Reduce only");
        }
        walk.see_value("This order", "Closes the position");
        walk.press("Sell BTC");
        walk.see(ORDER_QUESTION);
        let said = walk.value_in_dialog(ORDER_QUESTION, "Reduce only");
        assert_eq!(said.is_some(), only_reduces);
        let position = gone(&walk);
        walk.press("Place order");
        walk.see(words);
        walk.see("Nothing was sent.");
        assert_eq!(actions(&walk), sent, "nothing reached the exchange");
        assert_eq!(walk.held("BTC"), Decimal::ZERO, "and nothing was opened");
        back(&walk, position);
    }
}

/// The exchange refuses the closing order because the position was closed in the same moment. The
/// sheet goes away with the position; why its order was not placed must not go with it.
#[test]
fn why_a_closing_order_was_refused_is_said_though_the_position_is_gone() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    walk.press_beside("BTC", "Close position");
    walk.see("Closes the position");
    walk.press("Review order");
    walk.see("Close this position?");
    walk.exchange
        .rest
        .with_state(|state| state.close_before_next_order = true);
    walk.press("Place order");
    walk.see("That position is closed.");
    walk.see("No open positions");
    assert!(
        walk.shows("Reduce only order would increase position"),
        "the refusal is lost"
    );
    assert_eq!(walk.orders().len(), 1, "only the one that opened it");
}

// ---- 11. Liquidation ------------------------------------------------------------------------------

#[test]
fn a_liquidation_is_told_once_with_its_whole_size() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    // The exchange trades it in two halves.
    walk.elsewhere("liquidate BTC");
    walk.see("Position liquidated");
    walk.see("No open positions");
    walk.wait_for(Duration::from_secs(1));
    let told: Vec<_> = walk
        .app
        .said
        .iter()
        .filter(|said| said.title == "Position liquidated")
        .collect();
    assert_eq!(told.len(), 1, "one notice for one liquidation");
    assert!(told[0].error);
    assert!(told[0].body.contains("0.002 BTC"), "{}", told[0].body);
    assert_eq!(walk.held("BTC"), Decimal::ZERO);
}

/// It cancels the orders beside the position, and says so for each. What the user must see is that
/// the position is gone.
#[test]
fn a_liquidation_is_not_covered_by_the_orders_it_cancels() {
    let mut walk = Walk::connected(PERPS, "BTC");
    walk.open_position("Buy", "0.002", "BTC");
    walk.protect("BTC", "Stop loss", "85000");
    walk.protect("BTC", "Take profit", "95000");
    let before = walk.app.said.len();
    walk.elsewhere("liquidate BTC");
    walk.until("the news of all three", |walk| {
        let news = &walk.app.said[before..];
        let titled = |title: &str| news.iter().filter(|said| said.title == title).count();
        titled("Position liquidated") == 1 && titled("Order cancelled") == 2
    });
    walk.wait_for(Duration::from_millis(300));
    assert!(walk.shows("Position liquidated: Sell 0.002 BTC"));
    assert!(walk.waiting().is_empty());
}

// ---- 12. The test network ----------------------------------------------------------------------------

/// Everything above is about the real network's venue. The test network's is the same with play money,
/// and says so wherever the other one says that the money is real.
#[test]
fn the_perpetuals_of_the_test_network_say_that_the_money_is_not_real() {
    let mut walk = Walk::connected(PERPS_TESTNET, "BTC");
    walk.see("TEST · HYPERLIQUID PERPS TESTNET");
    walk.draft("Buy", "Market", "0.002", None);
    walk.press("Buy BTC");
    // On margin it asks as with real money.
    walk.see("Place this order?");
    walk.see("This sends an order to Hyperliquid Perps Testnet. No real money is used.");
    walk.place();
    assert_eq!(walk.held("BTC"), d("0.002"));
    walk.press("Positions");
    walk.see_row("BTC", &["LONG", "0.002"]);
}
