use super::*;
use degenview_data_core::DataKind;

fn symbol(name: &str) -> TerminalSymbol {
    TerminalSymbol {
        name: name.to_owned(),
        description: format!("{name} description"),
        path: format!("Forex\\{name}"),
        digits: 5,
        tick_size: 0.00001,
        currency: "USD".into(),
        in_market_watch: true,
    }
}

fn form(picked: &[&str]) -> MetaTraderForm {
    MetaTraderForm {
        picked: picked.iter().map(|name| (*name).to_owned()).collect(),
        ..MetaTraderForm::default()
    }
}

fn build(
    form: &MetaTraderForm,
    detected: &[ServerClock],
) -> Result<(SourceDefinition, Vec<SymbolDefinition>), MetaTraderProblem> {
    let symbols = ["EURUSD.r", "EURUSD_r", "XAUUSD", "###"].map(symbol);
    form.build("mt5-1", &symbols, detected, &BTreeMap::new())
}

fn settings(source: &SourceDefinition) -> &MetaTraderSettings {
    match &source.connector {
        Connector::MetaTrader { terminal } => terminal,
        other => panic!("{other:?}"),
    }
}

#[test]
fn what_is_picked_is_read_under_the_brokers_names() {
    let (source, series) = build(
        &form(&["XAUUSD", "EURUSD.r"]),
        &[ServerClock::EUROPE, ServerClock::UTC],
    )
    .unwrap();
    assert_eq!(source.name, "MetaTrader 5");
    assert_eq!(source.aliases["EURUSD.r"].as_str(), "MT5_EURUSD_R");
    assert_eq!(series.len(), 2);
    assert_eq!(series[0].name, "EURUSD.r description");
    assert_eq!(settings(&source).clock, ServerClock::EUROPE);
    assert_eq!(settings(&source).history_bars, None);

    // Edited again, the form is what made it.
    let again = MetaTraderForm::of(settings(&source), &source.aliases);
    assert_eq!(again.picked, form(&["XAUUSD", "EURUSD.r"]).picked);
    assert_eq!(again.clock, ClockChoice::Europe);
}

#[test]
fn a_series_already_held_is_kept_as_it_is() {
    let mut kept = SymbolDefinition::new(code_for("GONE").unwrap(), "mt5-1", DataKind::Candles);
    kept.name = "My gold".into();
    let held = BTreeMap::from([("GONE".to_owned(), kept.clone())]);
    let mut chosen = form(&["GONE"]);
    chosen.clock = ClockChoice::Utc;
    let (_, series) = chosen.build("mt5-1", &[], &[], &held).unwrap();
    assert_eq!(series, [kept]);
}

#[test]
fn the_clock_is_detected_chosen_or_typed() {
    let mut chosen = form(&["XAUUSD"]);
    assert_eq!(build(&chosen, &[]), Err(MetaTraderProblem::NoClock));
    chosen.clock = ClockChoice::Other;
    chosen.offset = "noon".into();
    assert_eq!(build(&chosen, &[]), Err(MetaTraderProblem::BadClock));
    chosen.offset = " +5.5 ".into();
    let (source, _) = build(&chosen, &[]).unwrap();
    let typed = ServerClock::parse("+5.5").unwrap();
    assert_eq!(settings(&source).clock, typed);
    let again = MetaTraderForm::of(settings(&source), &source.aliases);
    assert_eq!(
        (again.clock, again.offset.as_str()),
        (ClockChoice::Other, "+5.5")
    );
}

#[test]
fn what_cannot_be_a_source_says_why() {
    let utc = [ServerClock::UTC];
    assert_eq!(build(&form(&[]), &utc), Err(MetaTraderProblem::NoSymbols));
    assert_eq!(
        build(&form(&["###"]), &utc),
        Err(MetaTraderProblem::Name("###".into()))
    );
    assert_eq!(
        build(&form(&["EURUSD.r", "EURUSD_r"]), &utc),
        Err(MetaTraderProblem::Twice(
            "EURUSD.r".into(),
            "EURUSD_r".into()
        ))
    );
    let mut chosen = form(&["XAUUSD"]);
    for wrong in ["0", "many"] {
        chosen.history = wrong.into();
        assert_eq!(build(&chosen, &utc), Err(MetaTraderProblem::History));
    }
    chosen.history = "5000".into();
    let (source, _) = build(&chosen, &utc).unwrap();
    assert_eq!(settings(&source).history_bars, Some(5_000));
}

#[test]
fn a_push_source_holding_a_picked_series_is_replaced() {
    let source = |id: &str, connector| SourceDefinition {
        id: id.to_owned(),
        name: id.to_owned(),
        enabled: true,
        connector,
        mapping: Mapping::unused(),
        aliases: BTreeMap::new(),
    };
    let bridge = source(
        "bridge",
        Connector::Push {
            token_sha256: String::new(),
            register: true,
            delete: false,
        },
    );
    let (terminal, _) = build(&form(&["XAUUSD"]), &[ServerClock::UTC]).unwrap();
    let series = |names: &[&str]| -> Vec<SymbolDefinition> {
        names
            .iter()
            .map(|name| SymbolDefinition::new(code_for(name).unwrap(), "s", DataKind::Candles))
            .collect()
    };
    let (sent, read) = (series(&["XAUUSD", "US30"]), series(&["XAUUSD"]));
    let found = replaced(
        &form(&["XAUUSD"]).codes(),
        [(&bridge, &sent[..]), (&terminal, &read[..])],
    );
    assert_eq!(
        found,
        [Replaced {
            id: "bridge".into(),
            name: "bridge".into(),
            left_behind: 1,
        }]
    );
    assert!(replaced(&form(&["EURUSD"]).codes(), [(&bridge, &sent[..])]).is_empty());
}
