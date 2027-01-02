use super::*;

fn context(price: Option<f64>) -> ChartContext {
    ChartContext {
        chart_id: 3,
        symbol: "BTCUSD".to_owned(),
        title: "BTCUSD".to_owned(),
        source: DataSource::Binance,
        time_ms: Some(1_700_000_000_000),
        price,
        target: Target::Background,
    }
}

/// The entry of `command`, in the menu or in one of its submenus.
fn find_nested<'a>(entries: &'a [Entry], command: &Command) -> Option<&'a Item> {
    find(entries, command).or_else(|| {
        items(entries)
            .into_iter()
            .find_map(|item| find_nested(&item.children, command))
    })
}

fn items(entries: &[Entry]) -> Vec<&Item> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Item(item) => Some(item),
            Entry::Separator | Entry::Heading(_) => None,
        })
        .collect()
}

fn find<'a>(entries: &'a [Entry], command: &Command) -> Option<&'a Item> {
    items(entries)
        .into_iter()
        .find(|item| item.command.as_ref() == Some(command))
}

fn labels(entries: &[Entry]) -> Vec<String> {
    items(entries)
        .into_iter()
        .map(|item| item.label.clone())
        .collect()
}

fn facts() -> Facts {
    Facts {
        last_price: Some(118_000.0),
        tick: 0.01,
        quantity: "0.5".to_owned(),
        drawings: 17,
        indicators: 5,
        clipboard: true,
        ..Facts::default()
    }
}

#[test]
fn orders_follow_the_side_of_the_market_the_price_is_on() {
    let above = suggest_orders(118_150.99, 118_000.0, 0.01).unwrap();
    assert_eq!(
        above,
        [
            QuickOrder {
                side: PaperOrderSide::Sell,
                kind: PaperOrderType::Limit
            },
            QuickOrder {
                side: PaperOrderSide::Buy,
                kind: PaperOrderType::Stop
            },
        ]
    );
    let below = suggest_orders(117_000.0, 118_000.0, 0.01).unwrap();
    assert_eq!(
        below,
        [
            QuickOrder {
                side: PaperOrderSide::Buy,
                kind: PaperOrderType::Limit
            },
            QuickOrder {
                side: PaperOrderSide::Sell,
                kind: PaperOrderType::Stop
            },
        ]
    );
}

#[test]
fn no_pending_order_is_suggested_at_the_market() {
    assert_eq!(suggest_orders(100.0, 100.0, 0.01), None);
    assert_eq!(suggest_orders(100.004, 100.0, 0.01), None);
    assert!(suggest_orders(100.02, 100.0, 0.01).is_some());
    assert_eq!(suggest_orders(f64::NAN, 100.0, 0.01), None);
    assert_eq!(suggest_orders(100.0, f64::INFINITY, 0.01), None);
    // With no known tick only an exact tie is "at the market".
    assert!(suggest_orders(100.000_1, 100.0, 0.0).is_some());
}

#[test]
fn an_alert_goes_the_way_the_price_must_travel() {
    assert_eq!(alert_side(110.0, Some(100.0)), Some(AlertSide::Above));
    assert_eq!(alert_side(90.0, Some(100.0)), Some(AlertSide::Below));
    assert_eq!(alert_side(100.0, Some(100.0)), None);
    assert_eq!(alert_side(100.0, None), None);
    assert_eq!(alert_side(f64::NAN, Some(1.0)), None);
}

#[test]
fn counts_read_singular_and_plural() {
    assert_eq!(remove_drawings_label(1), "Remove 1 drawing");
    assert_eq!(remove_drawings_label(17), "Remove 17 drawings");
    assert_eq!(remove_drawings_label(0), "Remove drawings");
    assert_eq!(remove_indicators_label(1), "Remove 1 indicator");
    assert_eq!(remove_indicators_label(5), "Remove 5 indicators");
}

#[test]
fn the_background_menu_carries_the_clicked_price_and_symbol() {
    let menu = menu(&context(Some(118_150.99)), &facts());
    let labels = labels(&menu);
    assert_eq!(labels[0], "Reset chart view");
    assert_eq!(
        find(&menu, &Command::ResetChartView).unwrap().hint,
        Some(Hint::ResetView)
    );
    assert_eq!(labels[1], "Go to date…");
    assert_eq!(labels[2], "Copy price 118,151");
    assert_eq!(labels[3], "Paste");
    assert_eq!(labels[4], "Add alert on BTCUSD at 118,151…");
    assert_eq!(labels[5], "Sell 0.5 BTCUSD @ 118,151 limit");
    assert_eq!(labels[6], "Buy 0.5 BTCUSD @ 118,151 stop");
    assert_eq!(labels[7], "Add order on BTCUSD at 118,151…");
    assert_eq!(labels[8], "Lock vertical cursor line by time");
    assert!(labels.contains(&"Remove 17 drawings".to_owned()));
    assert!(labels.contains(&"Remove 5 indicators".to_owned()));
    assert_eq!(labels.last().unwrap(), "Settings…");
}

#[test]
fn below_the_market_the_entries_flip() {
    let menu = menu(&context(Some(117_000.0)), &facts());
    let labels = labels(&menu);
    assert_eq!(labels[5], "Buy 0.5 BTCUSD @ 117,000 limit");
    assert_eq!(labels[6], "Sell 0.5 BTCUSD @ 117,000 stop");
}

#[test]
fn quantity_is_never_invented() {
    let mut facts = facts();
    facts.quantity.clear();
    let menu = menu(&context(Some(118_150.0)), &facts);
    assert_eq!(labels(&menu)[5], "Sell BTCUSD @ 118,150 limit");
}

#[test]
fn groups_are_separated_and_never_doubled() {
    let menu = menu(&context(Some(118_150.0)), &facts());
    assert!(!matches!(menu.first(), Some(Entry::Separator)));
    assert!(!matches!(menu.last(), Some(Entry::Separator)));
    assert!(
        menu.windows(2)
            .all(|pair| !matches!(pair, [Entry::Separator, Entry::Separator]))
    );
    // View | clipboard | trading | cursor | utilities | cleanup | settings.
    let separators = menu
        .iter()
        .filter(|entry| matches!(entry, Entry::Separator))
        .count();
    assert_eq!(separators, 6);
}

#[test]
fn unsupported_sources_drop_whole_groups() {
    let mut facts = facts();
    facts.alerts_supported = false;
    facts.paper = PaperAccess::Unsupported;
    let menu = menu(&context(Some(1.0)), &facts);
    let labels = labels(&menu);
    assert!(!labels.iter().any(|l| l.starts_with("Add alert")));
    assert!(
        !labels
            .iter()
            .any(|l| l.contains("limit") || l.starts_with("Add order"))
    );
    assert!(labels.contains(&"Table view".to_owned()));
    assert!(labels.contains(&"Settings…".to_owned()));
}

#[test]
fn a_chart_alone_in_its_tab_can_be_copied_but_not_removed() {
    let alone = menu(&context(Some(1.0)), &facts());
    assert!(find(&alone, &Command::DuplicateChart).is_some());
    assert!(find(&alone, &Command::RemoveChart).is_none());
    let mut facts = facts();
    facts.can_remove = true;
    let beside = menu(&context(Some(1.0)), &facts);
    assert!(find(&beside, &Command::RemoveChart).is_some());
}

#[test]
fn what_a_tab_holds_one_of_is_not_offered_a_copy() {
    let mut facts = facts();
    facts.can_duplicate = false;
    let menu = menu(&context(Some(1.0)), &facts);
    assert!(find(&menu, &Command::DuplicateChart).is_none());
}

#[test]
fn a_missing_price_disables_what_needs_one() {
    let menu = menu(&context(None), &facts());
    for command in [Command::CopyPrice, Command::AddAlert, Command::AddOrder] {
        let item = find(&menu, &command).unwrap();
        assert!(!item.is_enabled(), "{command:?}");
    }
    assert_eq!(
        find(&menu, &Command::CopyPrice).unwrap().label,
        "Copy price"
    );
    // Settings and the panels do not need a price.
    assert!(find(&menu, &Command::OpenSettings).unwrap().is_enabled());
    assert!(find(&menu, &Command::ToggleTable).unwrap().is_enabled());
}

#[test]
fn no_alert_is_offered_at_or_under_zero() {
    for price in [0.0, -56_009.5] {
        let menu = menu(&context(Some(price)), &facts());
        assert_eq!(
            find(&menu, &Command::AddAlert).unwrap().disabled,
            Some("An alert level must be above zero."),
            "{price}"
        );
        assert!(find(&menu, &Command::CopyPrice).unwrap().is_enabled());
    }
}

#[test]
fn a_non_finite_price_is_not_a_price() {
    let menu = menu(&context(Some(f64::NAN)), &facts());
    assert!(!find(&menu, &Command::CopyPrice).unwrap().is_enabled());
}

#[test]
fn paste_is_disabled_without_a_copy_and_shows_its_shortcut() {
    let mut facts = facts();
    facts.clipboard = false;
    let menu = menu(&context(Some(1.0)), &facts);
    let paste = find(&menu, &Command::Paste).unwrap();
    assert!(!paste.is_enabled());
    assert_eq!(paste.hint, Some(Hint::Paste));
}

#[test]
fn replay_disables_alerts_and_orders_with_a_reason() {
    let mut facts = facts();
    facts.replay = true;
    let menu = menu(&context(Some(118_150.0)), &facts);
    let add_alert = find(&menu, &Command::AddAlert).unwrap();
    assert_eq!(add_alert.disabled, Some(in_replay()));
    let add_order = find(&menu, &Command::AddOrder).unwrap();
    assert_eq!(add_order.disabled, Some(in_replay()));
    // Copying a price and the chart panels still work in replay.
    assert!(find(&menu, &Command::CopyPrice).unwrap().is_enabled());
}

#[test]
fn a_price_at_the_market_greys_the_pending_orders_with_a_reason() {
    let menu = menu(&context(Some(118_000.0)), &facts());
    let pending: Vec<&Item> = items(&menu)
        .into_iter()
        .filter(|item| matches!(item.command, Some(Command::QuickOrder(_))))
        .collect();
    assert_eq!(pending.len(), 2);
    assert!(
        pending
            .iter()
            .all(|item| item.disabled == Some(no_market()))
    );
    // The full ticket is still reachable at the market price.
    assert!(find(&menu, &Command::AddOrder).unwrap().is_enabled());
}

#[test]
fn cleanup_entries_disable_when_there_is_nothing_to_remove() {
    let mut facts = facts();
    facts.drawings = 0;
    facts.indicators = 0;
    let menu = menu(&context(Some(1.0)), &facts);
    let drawings = find(&menu, &Command::RemoveDrawings).unwrap();
    assert!(!drawings.is_enabled());
    assert_eq!(drawings.label, "Remove drawings");
    assert!(find(&menu, &Command::RemoveIndicators).unwrap().destructive);
}

#[test]
fn the_lock_entry_toggles_its_label() {
    let mut facts = facts();
    let unlocked = menu(&context(Some(1.0)), &facts);
    assert!(labels(&unlocked).contains(&"Lock vertical cursor line by time".to_owned()));
    facts.time_locked = true;
    let locked = menu(&context(Some(1.0)), &facts);
    assert!(labels(&locked).contains(&"Unlock vertical cursor line".to_owned()));
}

#[test]
fn panels_show_whether_they_are_open() {
    let mut facts = facts();
    facts.table_open = true;
    let menu = menu(&context(Some(1.0)), &facts);
    assert!(find(&menu, &Command::ToggleTable).unwrap().checked);
    assert!(!find(&menu, &Command::ToggleObjectTree).unwrap().checked);
    assert!(!find(&menu, &Command::ToggleSessionStats).unwrap().checked);
    facts.stats_open = true;
    let menu = super::menu(&context(Some(1.0)), &facts);
    assert!(find(&menu, &Command::ToggleSessionStats).unwrap().checked);
}

fn template(id: u64, name: &str, built_in: bool, current: bool) -> TemplateRow {
    TemplateRow {
        id,
        name: name.to_owned(),
        built_in,
        current,
    }
}

fn submenu_of(facts: &Facts) -> Item {
    let menu = menu(&context(Some(1.0)), facts);
    items(&menu)
        .into_iter()
        .find(|item| item.label == "Chart template")
        .cloned()
        .expect("the template submenu")
}

fn headings(entries: &[Entry]) -> Vec<&str> {
    entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Heading(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_template_submenu_groups_my_templates_presets_and_actions() {
    let mut facts = facts();
    facts.templates = vec![
        template(1, "Classic", true, false),
        template(2, "Midnight", true, false),
        template(1_001, "Mine", false, false),
    ];
    let submenu = submenu_of(&facts);
    assert_eq!(submenu.command, None);
    assert_eq!(submenu.glyph, Some(Glyph::Template));
    assert_eq!(headings(&submenu.children), ["My templates", "Presets"]);
    assert_eq!(
        labels(&submenu.children),
        [
            "Mine",
            "Classic",
            "Midnight",
            "Save current as template…",
            "Manage templates…",
            "Reset to default"
        ],
        "saved templates come before the presets, then the actions"
    );
    assert!(find(&submenu.children, &Command::ApplyTemplate(1_001)).is_some());
    // Each group is separated, none twice in a row, and none leads or trails.
    assert!(!matches!(submenu.children.first(), Some(Entry::Separator)));
    assert!(!matches!(submenu.children.last(), Some(Entry::Separator)));
    assert!(
        submenu
            .children
            .windows(2)
            .all(|pair| !matches!(pair, [Entry::Separator, Entry::Separator]))
    );
}

#[test]
fn with_nothing_saved_the_submenu_says_so_and_still_offers_the_presets() {
    let mut facts = facts();
    facts.templates = vec![template(1, "Classic", true, false)];
    let submenu = submenu_of(&facts);
    let none = items(&submenu.children)
        .into_iter()
        .find(|item| item.label == "None saved yet")
        .expect("a placeholder");
    assert!(!none.is_enabled());
    assert_eq!(none.command, None, "a placeholder does nothing");
    assert!(find(&submenu.children, &Command::ApplyTemplate(1)).is_some());
    assert!(find(&submenu.children, &Command::SaveTemplate).is_some());
}

#[test]
fn the_submenu_works_with_no_templates_at_all() {
    let submenu = submenu_of(&facts());
    assert_eq!(headings(&submenu.children), ["My templates"]);
    assert!(find(&submenu.children, &Command::SaveTemplate).is_some());
    assert!(find(&submenu.children, &Command::ManageTemplates).is_some());
    assert!(find(&submenu.children, &Command::ResetTemplate).is_some());
}

#[test]
fn the_template_that_matches_the_chart_is_marked_current() {
    let mut facts = facts();
    facts.templates = vec![
        template(1, "Classic", true, true),
        template(1_001, "Mine", false, false),
    ];
    let submenu = submenu_of(&facts);
    let apply = |id| find(&submenu.children, &Command::ApplyTemplate(id)).unwrap();
    assert!(apply(1).current);
    assert!(!apply(1_001).current);
    // Marking it does not disable it: applying the look you have is harmless.
    assert!(apply(1).is_enabled());
}

#[test]
fn axes_get_their_own_menus_not_the_background_one() {
    let mut price = context(Some(10.0));
    price.target = Target::PriceAxis;
    let mut facts = facts();
    facts.scale_mode = PriceScaleMode::Percent;
    let menu_price = menu(&price, &facts);
    assert_eq!(
        labels(&menu_price),
        [
            "Auto (fits data to screen)",
            "Scale price chart only",
            "Invert scale",
            "Regular",
            "Percent",
            "Indexed to 100",
            "Logarithmic",
            "Labels",
            "Lines"
        ]
    );
    let inside: Vec<_> = items(&menu_price)
        .into_iter()
        .flat_map(|item| labels(&item.children))
        .collect();
    assert_eq!(
        inside,
        [
            "Last price label",
            "High and low price labels",
            "Countdown to bar close",
            "Last price line",
            "High and low price lines"
        ]
    );
    // One mode is marked, the active one, and each row sets exactly its own.
    let marked: Vec<_> = PriceScaleMode::ALL
        .into_iter()
        .filter(|mode| {
            find(&menu_price, &Command::SetScaleMode(*mode))
                .unwrap()
                .checked
        })
        .collect();
    assert_eq!(marked, [PriceScaleMode::Percent]);

    let mut time = context(None);
    time.target = Target::TimeAxis;
    assert_eq!(
        labels(&super::menu(&time, &facts)),
        ["Reset chart view", "Go to date…"]
    );
}

#[test]
fn the_price_axis_menu_marks_what_the_range_fits() {
    let mut price = context(None);
    price.target = Target::PriceAxis;
    let checked = |facts: &Facts, command: Command| {
        find(&super::menu(&price, facts), &command)
            .expect("the entry is always offered")
            .checked
    };
    let mut facts = facts();
    assert!(checked(&facts, Command::ToggleAutoScale), "auto by default");
    assert!(!checked(&facts, Command::ToggleScaleChartOnly));

    facts.scale_auto = false;
    facts.canvas.scale_chart_only = true;
    assert!(!checked(&facts, Command::ToggleAutoScale));
    assert!(checked(&facts, Command::ToggleScaleChartOnly));
}

#[test]
fn the_price_axis_menu_marks_the_countdown_and_greys_it_out_where_there_is_none() {
    let mut price = context(None);
    price.target = Target::PriceAxis;
    let countdown = |facts: &Facts| {
        find_nested(&super::menu(&price, facts), &Command::ToggleBarCountdown)
            .expect("the entry is always offered")
            .clone()
    };
    let mut facts = facts();
    let entry = countdown(&facts);
    assert!(entry.checked, "on by default");
    assert_eq!(entry.disabled, None);

    facts.canvas.bar_countdown = false;
    assert!(!countdown(&facts).checked);

    facts.canvas.last_price_label = false;
    assert_eq!(
        countdown(&facts).disabled,
        None,
        "it stands without the price"
    );

    facts.bar_countdown_eligible = false;
    let entry = countdown(&facts);
    assert!(
        entry.disabled.is_some(),
        "a Renko chart has no bars on a clock"
    );
}

#[test]
fn the_price_axis_menu_marks_the_parts_of_the_last_price_that_are_shown() {
    let mut price = context(None);
    price.target = Target::PriceAxis;
    let marked = |facts: &Facts| {
        [Command::ToggleLastPriceLabel, Command::ToggleLastPriceLine].map(|command| {
            find_nested(&super::menu(&price, facts), &command)
                .expect("the entry is always offered")
                .checked
        })
    };
    let mut facts = facts();
    assert_eq!(marked(&facts), [true, true], "both by default");
    facts.canvas.last_price_label = false;
    assert_eq!(marked(&facts), [false, true]);
    facts.canvas.last_price_line = false;
    assert_eq!(marked(&facts), [false, false]);

    let high_low = |facts: &Facts| {
        [Command::ToggleHighLowLabel, Command::ToggleHighLowLine].map(|command| {
            find_nested(&super::menu(&price, facts), &command)
                .expect("the entry is always offered")
                .checked
        })
    };
    assert_eq!(high_low(&facts), [false, false], "off by default");
    facts.canvas.high_low_line = true;
    assert_eq!(high_low(&facts), [false, true]);
}

#[test]
fn a_script_pane_menu_acts_on_its_instance() {
    let mut pane = context(None);
    pane.target = Target::Pane { instance: 4 };
    let mut facts = facts();
    facts.pane = Some(PaneFacts {
        has_points: false,
        name: "RSI".to_owned(),
        visible: true,
        order: VisualOrder::Front,
    });
    let menu = menu(&pane, &facts);
    assert!(find(&menu, &Command::PaneSettings(4)).is_some());
    assert_eq!(
        find(&menu, &Command::PineLogs(4)).unwrap().label,
        "Pine logs"
    );
    assert_eq!(find(&menu, &Command::PaneToggle(4)).unwrap().label, "Hide");
    let remove = find(&menu, &Command::PaneRemove(4)).unwrap();
    assert!(remove.destructive);
    let order = items(&menu)
        .into_iter()
        .find(|item| item.label == "Visual order")
        .unwrap();
    assert!(
        find(&order.children, &Command::PaneOrder(4, VisualOrder::Front))
            .unwrap()
            .checked
    );
    // A pane that has gone offers nothing rather than a dead menu.
    facts.pane = None;
    assert!(super::menu(&pane, &facts).is_empty());
}

#[test]
fn an_alert_line_menu_reflects_its_state() {
    let mut line = context(Some(5.0));
    line.target = Target::Alert { id: 9 };
    let mut facts = facts();
    facts.alert = Some(AlertState::Active);
    let menu_active = menu(&line, &facts);
    assert_eq!(
        find(&menu_active, &Command::ToggleAlert(9)).unwrap().label,
        "Pause alert"
    );
    assert_eq!(
        find(&menu_active, &Command::ToggleAlert(9)).unwrap().glyph,
        Some(Glyph::Pause)
    );
    facts.alert = Some(AlertState::Paused);
    let menu_paused = menu(&line, &facts);
    assert_eq!(
        find(&menu_paused, &Command::ToggleAlert(9)).unwrap().label,
        "Resume alert"
    );
    assert_eq!(
        find(&menu_paused, &Command::ToggleAlert(9)).unwrap().glyph,
        Some(Glyph::Play)
    );
    assert!(
        find(&menu_paused, &Command::DeleteAlert(9))
            .unwrap()
            .destructive
    );
    // A triggered alert can be edited or deleted but neither paused nor resumed.
    facts.alert = Some(AlertState::Triggered);
    let menu_done = menu(&line, &facts);
    assert!(find(&menu_done, &Command::ToggleAlert(9)).is_none());
    assert!(find(&menu_done, &Command::EditAlert(9)).is_some());
}

#[test]
fn a_filled_order_cannot_be_cancelled() {
    let mut pill = context(Some(5.0));
    pill.target = Target::Order { id: 2 };
    let mut facts = facts();
    facts.order = Some(OrderFacts { cancelable: false });
    let menu = menu(&pill, &facts);
    assert!(!find(&menu, &Command::CancelOrder(2)).unwrap().is_enabled());
    facts.order = Some(OrderFacts { cancelable: true });
    assert!(
        find(&super::menu(&pill, &facts), &Command::CancelOrder(2))
            .unwrap()
            .is_enabled()
    );
}

#[test]
fn a_position_menu_closes_that_position() {
    let mut pill = context(Some(5.0));
    pill.target = Target::Position {
        key: "binance:BTCUSD".to_owned(),
    };
    let menu = menu(&pill, &facts());
    assert!(find(&menu, &Command::ClosePosition("binance:BTCUSD".to_owned())).is_some());
}

fn live() -> Live {
    Live {
        chart: Some(("BTCUSD".to_owned(), DataSource::Binance)),
        instances: vec![4],
        built_ins: Vec::new(),
        alerts: vec![9],
        orders: vec![2],
        positions: vec!["k".to_owned()],
    }
}

#[test]
fn the_snapshot_is_valid_while_its_chart_and_target_stand() {
    assert_eq!(check(&context(Some(1.0)), &live()), Ok(()));
    let mut pane = context(None);
    pane.target = Target::Pane { instance: 4 };
    assert_eq!(check(&pane, &live()), Ok(()));
}

#[test]
fn a_closed_chart_fails_safely() {
    let live = Live {
        chart: None,
        ..live()
    };
    assert_eq!(check(&context(Some(1.0)), &live), Err(Stale::ChartClosed));
}

#[test]
fn a_chart_that_switched_market_is_stale() {
    let mut other = live();
    other.chart = Some(("ETHUSD".to_owned(), DataSource::Binance));
    assert_eq!(check(&context(Some(1.0)), &other), Err(Stale::ChartChanged));
    other.chart = Some(("BTCUSD".to_owned(), DataSource::Coinbase));
    assert_eq!(check(&context(Some(1.0)), &other), Err(Stale::ChartChanged));
}

#[test]
fn a_removed_target_is_stale() {
    let mut context = context(None);
    for target in [
        Target::Pane { instance: 5 },
        Target::Alert { id: 1 },
        Target::Order { id: 3 },
        Target::Position {
            key: "gone".to_owned(),
        },
    ] {
        context.target = target;
        assert_eq!(check(&context, &live()), Err(Stale::TargetGone));
    }
}

// ---- Live orders ---------------------------------------------------------------------------------

fn live_facts() -> LiveFacts {
    LiveFacts {
        broker_name: "Acme".to_owned(),
        unavailable: None,
        price_increment: Some("0.01".parse().unwrap()),
        market: true,
        limit: true,
        stop_limit: true,
        constructed: false,
    }
}

fn live_items(entries: &[Entry]) -> Vec<&Item> {
    items(entries)
        .into_iter()
        .filter(|item| matches!(item.command, Some(Command::LiveOrder(_))))
        .collect()
}

#[test]
fn metatrader_context_offers_four_pending_orders_at_the_snapped_price() {
    use crate::model::metatrader::PendingKind;
    use degenview_brokers::Decimal;
    let mut facts = Facts {
        mt5_pending: Some(Ok(Decimal::new(1, 2))),
        ..facts()
    };
    let context = context(Some(90_000.004));
    let entries = menu(&context, &facts);
    let commands: Vec<_> = items(&entries)
        .into_iter()
        .filter_map(|item| match item.command {
            Some(Command::MetaTraderPending { kind, price }) => {
                assert!(item.is_enabled());
                assert_eq!(price, Some(Decimal::from(90_000)));
                Some(kind)
            }
            Some(Command::QuickOrder(_) | Command::AddOrder) => panic!("paper order in MT5 menu"),
            _ => None,
        })
        .collect();
    assert_eq!(commands, PendingKind::ALL);
    facts.mt5_pending = Some(Err("stale"));
    let entries = menu(&context, &facts);
    assert_eq!(
        items(&entries)
            .into_iter()
            .filter(|item| !item.is_enabled()
                && matches!(item.command, Some(Command::MetaTraderPending { .. })))
            .count(),
        4
    );
}

#[test]
#[ignore = "writes a picture for manual review"]
fn gallery_of_metatrader_pending_context_menu() {
    use crate::ui::{chart::context_menu, render_tests::Screen};
    use degenview_brokers::Decimal;
    use eframe::egui;

    let mut chart = context(Some(3530.128));
    chart.symbol = "XAUUSD.a".into();
    chart.title = chart.symbol.clone();
    let facts = Facts {
        mt5_pending: Some(Ok(Decimal::new(1, 3))),
        ..facts()
    };
    let entries = menu(&chart, &facts);
    let mut screen = Screen::new(egui::vec2(560.0, 680.0));
    let mut state = context_menu::MenuState::default();
    let mut show = |ui: &mut egui::Ui| {
        context_menu::show(
            ui.ctx(),
            egui::Id::unique("mt5-pending-gallery"),
            egui::pos2(90.0, 50.0),
            &entries,
            &mut state,
            ui.ctx().content_rect(),
            None,
        );
    };
    for _ in 0..3 {
        screen.run(Vec::new(), &mut show);
    }
    let output = screen.run(Vec::new(), &mut show);
    screen.save("metatrader-pending-context", output);
}

#[test]
fn a_live_venue_offers_live_orders_in_place_of_paper_ones_and_each_opens_the_ticket() {
    let facts = Facts {
        live: Some(live_facts()),
        paper: PaperAccess::Unsupported,
        ..facts()
    };
    let menu = menu(&context(Some(90_000.004)), &facts);
    let live = live_items(&menu);
    assert_eq!(live.len(), 6, "market, limit and stop-limit, each way");
    assert!(
        live.iter().all(|item| item.label.starts_with("Live · ")),
        "{:?}",
        labels(&menu)
    );
    assert!(live.iter().all(|item| item.is_enabled()));
    assert!(
        items(&menu).iter().all(|item| !matches!(
            item.command,
            Some(Command::QuickOrder(_) | Command::AddOrder)
        )),
        "no paper entries beside live ones"
    );
    // The clicked price arrives on the market's price step, as an exact decimal; a market order
    // carries no price.
    let request = |side, kind| {
        live.iter()
            .find_map(|item| match &item.command {
                Some(Command::LiveOrder(r)) if r.side == side && r.kind == kind => Some(r.clone()),
                _ => None,
            })
            .unwrap()
    };
    use degenview_brokers::Side;
    assert_eq!(
        request(
            Side::Buy,
            degenview_brokers::model::ticket::TicketKind::Limit
        )
        .price,
        Some("90000".parse().unwrap())
    );
    assert_eq!(
        request(
            Side::Sell,
            degenview_brokers::model::ticket::TicketKind::Market
        )
        .price,
        None
    );
}

#[test]
fn live_orders_are_greyed_with_the_reason_whenever_one_could_not_be_placed() {
    use crate::model::broker::chart::Unavailable;
    let disabled = |facts: Facts, price: Option<f64>| {
        let menu = menu(&context(price), &facts);
        live_items(&menu)
            .iter()
            .map(|item| item.disabled)
            .collect::<Vec<_>>()
    };
    let base = || Facts {
        live: Some(live_facts()),
        paper: PaperAccess::Unsupported,
        ..facts()
    };

    // Not connected, view-only, market closed...: the reason is the broker layer's sentence.
    let mut unavailable = base();
    unavailable.live.as_mut().unwrap().unavailable = Some(Unavailable::ViewOnly);
    assert!(
        disabled(unavailable, Some(1.0))
            .iter()
            .all(|d| *d == Some(Unavailable::ViewOnly.text()))
    );

    // A replay's prices are history.
    let mut replay = base();
    replay.replay = true;
    assert!(
        disabled(replay, Some(1.0))
            .iter()
            .all(|d| *d == Some(in_replay()))
    );

    // A constructed chart: a price entry has no market price to use, a market order still works.
    let mut constructed = base();
    constructed.live.as_mut().unwrap().constructed = true;
    let reasons = disabled(constructed, Some(1.0));
    assert_eq!(
        reasons.iter().filter(|d| d.is_none()).count(),
        2,
        "only the two market orders"
    );

    // No price under the pointer: price entries are greyed, market orders are not.
    assert_eq!(
        disabled(base(), None)
            .iter()
            .filter(|d| d.is_none())
            .count(),
        2
    );

    // A market that cannot take stop-limit orders greys exactly those.
    let mut limited = base();
    limited.live.as_mut().unwrap().stop_limit = false;
    assert_eq!(
        disabled(limited, Some(1.0))
            .iter()
            .filter(|d| d.is_some())
            .count(),
        2
    );
}

#[test]
fn without_live_facts_the_menu_is_the_paper_menu_it_was() {
    let menu = menu(&context(Some(118_100.0)), &facts());
    assert!(live_items(&menu).is_empty());
    assert!(
        items(&menu)
            .iter()
            .any(|item| matches!(item.command, Some(Command::QuickOrder(_))))
    );
}

#[test]
fn a_legend_rows_menu_offers_what_its_indicator_can_do() {
    use crate::model::{BuiltIn, IndicatorKey};
    let labels = |key, about: IndicatorFacts| {
        let facts = Facts {
            indicator: Some(about),
            ..Facts::default()
        };
        let mut asked = context(None);
        asked.target = Target::Indicator { key };
        menu(&asked, &facts)
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::Item(item) => Some(item.label),
                Entry::Separator | Entry::Heading(_) => None,
            })
            .collect::<Vec<_>>()
    };
    let ema = IndicatorFacts {
        visible: true,
        pending: false,
        has_settings: true,
        ema_period: Some(20),
        order: None,
        has_points: false,
        has_source: false,
    };
    assert_eq!(
        labels(IndicatorKey::BuiltIn(BuiltIn::Ema), ema.clone()),
        ["EMA period", "Hide", "Remove", "Object tree", "Settings…"]
    );
    let script = IndicatorFacts {
        visible: false,
        ema_period: None,
        order: Some(VisualOrder::Script),
        has_points: true,
        has_source: true,
        ..ema.clone()
    };
    assert_eq!(
        labels(IndicatorKey::Script(4), script),
        [
            "Visual order",
            "Source code",
            "Reset points…",
            "Create Alert",
            "Pine logs",
            "Show",
            "Remove",
            "Object tree",
            "Settings…"
        ]
    );
    let waiting = IndicatorFacts {
        pending: true,
        ..ema
    };
    assert_eq!(labels(IndicatorKey::Script(9), waiting), ["Remove"]);
}

#[test]
fn the_status_line_menu_checks_what_is_on() {
    use crate::model::chart::canvas::{ChartCanvas, StatusItem};
    let mut status = ChartCanvas::default();
    status.toggle(StatusItem::Inputs);
    let facts = Facts {
        canvas: status,
        ..Facts::default()
    };
    let mut asked = context(None);
    asked.target = Target::StatusLine;
    let rows: Vec<(String, bool)> = menu(&asked, &facts)
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Item(item) => Some((item.label, item.checked)),
            Entry::Separator | Entry::Heading(_) => None,
        })
        .collect();
    let rows: Vec<(&str, bool)> = rows.iter().map(|(l, c)| (l.as_str(), *c)).collect();
    assert_eq!(
        rows,
        [
            ("Chart values", true),
            ("Bar change values", true),
            ("Indicator titles", true),
            ("Indicator inputs", false),
            ("Indicator values", true),
            ("Settings…", false),
        ]
    );
}

#[test]
fn the_status_line_menu_greys_inputs_while_titles_are_off() {
    use crate::model::chart::canvas::{ChartCanvas, StatusItem};
    let mut status = ChartCanvas::default();
    status.toggle(StatusItem::Titles);
    let facts = Facts {
        canvas: status,
        ..Facts::default()
    };
    let mut asked = context(None);
    asked.target = Target::StatusLine;
    let greyed: Vec<(String, bool)> = menu(&asked, &facts)
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Item(item) if !item.is_enabled() => Some((item.label, item.checked)),
            _ => None,
        })
        .collect();
    // Greyed, and still checked: the choice is kept for when the titles come back.
    assert_eq!(greyed, [("Indicator inputs".to_owned(), true)]);
}

fn plus(price: f64, pane: Option<PaneLevel>) -> ChartContext {
    ChartContext {
        target: Target::PriceAdd { pane },
        ..context(Some(price))
    }
}

#[test]
fn the_plus_button_offers_the_alert_the_orders_and_the_line() {
    let menu = menu(&plus(117_000.0, None), &facts());
    assert_eq!(
        labels(&menu),
        [
            "Add alert on BTCUSD at 117,000…",
            "Buy 0.5 BTCUSD @ 117,000 limit",
            "Sell 0.5 BTCUSD @ 117,000 stop",
            "Add order on BTCUSD at 117,000…",
            "Draw horizontal line at 117,000",
        ]
    );
    let hints: Vec<_> = items(&menu).iter().map(|item| item.hint).collect();
    assert_eq!(
        hints,
        [
            Some(Hint::AddAlert),
            Some(Hint::BuyLimit),
            None,
            Some(Hint::AddOrder),
            Some(Hint::HorizontalLine),
        ]
    );
}

#[test]
fn a_panes_plus_button_offers_only_the_line_at_the_panes_value() {
    let level = PaneLevel {
        instance: 7,
        label: "52.00".to_owned(),
    };
    let menu = menu(&plus(52.0, Some(level)), &facts());
    assert_eq!(labels(&menu), ["Draw horizontal line at 52.00"]);
}
