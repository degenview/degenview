use super::*;

use StepKey::*;

fn all() -> Vec<StepKey> {
    StepKey::ORDER.to_vec()
}

fn set(steps: &[StepKey]) -> StepSet {
    steps.iter().copied().collect()
}

fn seen(steps: &[StepKey]) -> Seen {
    Seen::default().with(steps.iter().copied())
}

#[test]
fn keys_are_stable() {
    // Saved on people's computers: changing one makes its step look new again.
    let golden = [
        "alpaca",
        "oanda",
        "tiingo",
        "dxfeed",
        "coinmarketcap",
        "metatrader",
        "metatrader-trading",
        "sec-edgar",
        "icloud-sync",
        "tradingview",
    ];
    let keys: Vec<&str> = StepKey::ORDER.iter().map(|step| step.key()).collect();
    assert_eq!(keys, golden);
}

#[test]
fn a_retired_key_is_unknown_and_never_counts_as_seen() {
    // The AI Assistant, Bitpanda and Twelve Data steps were removed before release, but `setup.seen` lists
    // written by development builds still hold their keys. They must stay unreadable, and no step
    // may reuse them.
    for retired in ["ai", "bitpanda", "twelvedata"] {
        assert_eq!(StepKey::parse(retired), None);
        assert!(StepKey::ORDER.iter().all(|step| step.key() != retired));
    }
    let old: Seen = serde_json::from_str(r#"["ai","bitpanda","twelvedata"]"#).unwrap();
    assert!(
        old.knows_none(),
        "a retired name does not count as a step seen"
    );
    for step in StepKey::ORDER {
        assert!(!old.contains(step));
    }
    let kept = old.with([Oanda]);
    assert_eq!(
        serde_json::to_string(&kept).unwrap(),
        r#"["ai","bitpanda","oanda","twelvedata"]"#
    );
}

#[test]
fn parse_reads_every_key_back_and_nothing_else() {
    for step in StepKey::ORDER {
        assert_eq!(StepKey::parse(step.key()), Some(step));
    }
    assert_eq!(StepKey::parse("future-step"), None);
    assert_eq!(StepKey::parse(""), None);
    assert_eq!(StepKey::parse("Alpaca"), None);
}

#[test]
fn tradingview_is_last_and_the_only_action() {
    assert_eq!(StepKey::ORDER.last(), Some(&TradingView));
    let actions: Vec<_> = StepKey::ORDER
        .into_iter()
        .filter(|s| s.is_action())
        .collect();
    assert_eq!(actions, [TradingView]);
}

#[test]
fn order_has_no_repeats() {
    assert_eq!(set(&StepKey::ORDER).len(), StepKey::ORDER.len());
}

#[test]
fn seen_keeps_names_it_does_not_know() {
    let future: Seen = serde_json::from_str(r#"["future-step"]"#).unwrap();
    let kept = future.with([Oanda]);
    assert!(kept.contains(Oanda));
    let text = serde_json::to_string(&kept).unwrap();
    assert_eq!(text, r#"["future-step","oanda"]"#);
    let back: Seen = serde_json::from_str(&text).unwrap();
    assert_eq!(back, kept);
}

#[test]
fn only_names_this_build_knows_count_as_seen() {
    let future: Seen = serde_json::from_str(r#"["future-step"]"#).unwrap();
    assert!(future.knows_none());
    assert!(Seen::default().knows_none());
    assert!(!seen(&[Oanda]).knows_none());
    let mixed: Seen = serde_json::from_str(r#"["future-step","oanda"]"#).unwrap();
    assert!(!mixed.knows_none());
}

#[test]
fn seen_with_is_a_union() {
    let both = seen(&[Alpaca]).with([Oanda, Alpaca]);
    assert!(both.contains(Alpaca) && both.contains(Oanda));
    assert!(!both.contains(Tiingo));
}

#[test]
fn first_launch_opens_with_every_step() {
    let plan = on_launch(&Seen::default(), &all(), &StepSet::new()).unwrap();
    assert_eq!(plan.occasion(), Occasion::First);
    assert_eq!(plan.steps().collect::<Vec<_>>(), all());
    assert_eq!(plan.page(), Page::Welcome);
}

#[test]
fn first_launch_with_everything_set_up_opens_nothing() {
    let done = set(&StepKey::ORDER[..StepKey::ORDER.len() - 1]);
    // TradingView is an action and never done, so it alone still opens the assistant.
    let plan = on_launch(&Seen::default(), &all(), &done).unwrap();
    assert_eq!(plan.occasion(), Occasion::First);
    let without_tv = &all()[..6];
    assert!(on_launch(&Seen::default(), without_tv, &done).is_none());
}

#[test]
fn everything_seen_opens_nothing() {
    assert!(on_launch(&seen(&StepKey::ORDER), &all(), &StepSet::new()).is_none());
}

#[test]
fn one_new_step_opens_alone() {
    let known = seen(&StepKey::ORDER[..StepKey::ORDER.len() - 1]);
    let plan = on_launch(&known, &all(), &StepSet::new()).unwrap();
    assert_eq!(plan.occasion(), Occasion::New);
    assert_eq!(plan.steps().collect::<Vec<_>>(), [TradingView]);
    assert!(plan.is_single_step());
}

#[test]
fn a_new_step_that_is_already_done_opens_nothing() {
    let known = seen(&[Alpaca, Oanda, CoinMarketCap, SecEdgar, TradingView]);
    let available = [Alpaca, Oanda, CoinMarketCap, SecEdgar, Tiingo, TradingView];
    assert!(on_launch(&known, &available, &set(&[Tiingo])).is_none());
}

#[test]
fn two_new_steps_open_together_even_when_one_is_done() {
    let known = seen(&[Alpaca, Oanda, CoinMarketCap, SecEdgar, TradingView]);
    let available = [
        Alpaca,
        Oanda,
        CoinMarketCap,
        SecEdgar,
        Tiingo,
        Sync,
        TradingView,
    ];
    let plan = on_launch(&known, &available, &set(&[Tiingo])).unwrap();
    assert_eq!(plan.occasion(), Occasion::New);
    assert_eq!(plan.steps().collect::<Vec<_>>(), [Tiingo, Sync]);
    assert_eq!(plan.page(), Page::Welcome);
    assert!(!plan.is_single_step());
}

#[test]
fn a_computer_that_only_knows_future_steps_is_new_to_all_of_these() {
    let future: Seen = serde_json::from_str(r#"["future-step"]"#).unwrap();
    let plan = on_launch(&future, &all(), &StepSet::new()).unwrap();
    assert_eq!(plan.occasion(), Occasion::First);
}

#[test]
fn unavailable_steps_are_left_out() {
    let plan = on_launch(&Seen::default(), &[Sync, Alpaca], &StepSet::new()).unwrap();
    assert_eq!(plan.steps().collect::<Vec<_>>(), [Alpaca, Sync]);
}

#[test]
fn opened_lists_every_available_step_in_order() {
    let plan = opened(&[Sync, Tiingo]);
    assert_eq!(plan.occasion(), Occasion::Opened);
    assert_eq!(plan.steps().collect::<Vec<_>>(), [Tiingo, Sync]);
    assert_eq!(plan.page(), Page::Welcome);
}

#[test]
fn advance_skips_done_steps() {
    let mut plan = opened(&all());
    let done = set(&[Alpaca, Tiingo, DxFeed, CoinMarketCap, MetaTrader]);
    assert!(plan.advance(&done));
    assert_eq!(plan.page(), Page::Step(Oanda));
    assert!(plan.advance(&done));
    assert_eq!(plan.page(), Page::Step(MetaTraderTrading));
    assert!(plan.advance(&done));
    assert_eq!(plan.page(), Page::Step(SecEdgar));
}

#[test]
fn an_action_step_is_never_skipped() {
    let mut plan = opened(&[TradingView]);
    let done = set(&[TradingView]);
    assert!(plan.advance(&done));
    assert_eq!(plan.page(), Page::Step(TradingView));
}

#[test]
fn the_last_step_leads_to_finish_and_then_to_the_end() {
    let mut plan = opened(&[Tiingo]);
    assert!(plan.advance(&StepSet::new()));
    assert_eq!(plan.page(), Page::Step(Tiingo));
    assert!(plan.advance(&StepSet::new()));
    assert_eq!(plan.page(), Page::Finish);
    assert!(!plan.advance(&StepSet::new()));
    assert_eq!(plan.page(), Page::Finish);
}

#[test]
fn everything_done_goes_from_welcome_to_finish() {
    let mut plan = opened(&[Alpaca, Tiingo]);
    assert!(plan.advance(&set(&[Alpaca, Tiingo])));
    assert_eq!(plan.page(), Page::Finish);
}

#[test]
fn a_step_done_while_walking_is_skipped_later() {
    let mut plan = opened(&[Alpaca, Oanda]);
    assert!(plan.advance(&StepSet::new()));
    assert_eq!(plan.page(), Page::Step(Alpaca));
    assert!(plan.advance(&set(&[Alpaca, Oanda])));
    assert_eq!(plan.page(), Page::Finish);
}

#[test]
fn back_never_skips() {
    let mut plan = opened(&all());
    let done = set(&[Alpaca, Oanda]);
    plan.advance(&done);
    assert_eq!(plan.page(), Page::Step(Tiingo));
    assert!(plan.back());
    assert_eq!(plan.page(), Page::Step(Oanda));
    assert!(plan.back());
    assert!(plan.back());
    assert_eq!(plan.page(), Page::Welcome);
    assert!(plan.is_first_page());
    assert!(!plan.back());
}

#[test]
fn show_jumps_to_a_step() {
    let mut plan = opened(&all());
    plan.show(Sync);
    assert_eq!(plan.page(), Page::Step(Sync));
    assert_eq!(plan.current_step(), Some(Sync));
    let mut small = opened(&[Tiingo]);
    small.show(Sync);
    assert_eq!(small.page(), Page::Welcome);
}

#[test]
fn position_counts_steps_only() {
    let mut plan = opened(&all());
    assert_eq!(plan.position(), None);
    plan.show(Tiingo);
    assert_eq!(plan.position(), Some((3, StepKey::ORDER.len())));
    assert_eq!(plan.index_of(Tiingo), Some(2));
    assert_eq!(plan.index_of(Sync), Some(8));
    while plan.advance(&StepSet::new()) {}
    assert_eq!(plan.page(), Page::Finish);
    assert_eq!(plan.position(), None);
}

#[test]
fn a_single_new_step_has_no_frame() {
    let mut plan = Plan::new(Occasion::New, vec![Sync]);
    assert_ne!(plan.page(), Page::Welcome);
    assert!(plan.is_single_step());
    assert_eq!(plan.page(), Page::Step(Sync));
    assert!(plan.is_first_page());
    assert_eq!(plan.position(), Some((1, 1)));
    assert!(!plan.advance(&StepSet::new()));
    assert!(!plan.back());
    assert_eq!(plan.page(), Page::Step(Sync));
}

#[test]
fn a_single_step_on_first_launch_keeps_its_frame() {
    let plan = Plan::new(Occasion::First, vec![Sync]);
    assert_eq!(plan.page(), Page::Welcome);
    assert!(!plan.is_single_step());
}

#[test]
fn an_opened_plan_without_steps_is_welcome_then_finish() {
    let mut plan = opened(&[]);
    assert_eq!(plan.steps().count(), 0);
    assert_eq!(plan.page(), Page::Welcome);
    assert!(plan.advance(&StepSet::new()));
    assert_eq!(plan.page(), Page::Finish);
    assert!(!plan.advance(&StepSet::new()));
    assert!(plan.back());
    assert_eq!(plan.page(), Page::Welcome);
}
