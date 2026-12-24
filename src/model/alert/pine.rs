//! Pine alert definitions and the rules for creating them.
//!
//! Independent alerts run a frozen script, inputs, dependencies and market configuration.
//! A chart and a saved script can supply the original settings and remain as provenance.

use crate::i18n::tr;
use crate::model::chart::synthetic::Construction;
use crate::model::pine::instance::StoredInput;
use crate::model::pine::script::ScriptLanguage;
pub use degenview_alert_core::{PineAlertFrequency, PineAlertSelector};
use degenview_market_core::InstrumentId;
use degenview_pine::Diagnostic;
use degenview_pine::builtins::alert::frequency::AlertFrequency;
use degenview_pine::compiler::LibraryResolver;
use degenview_pine::compiler::program::InputValue;
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Where a subscription stands.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PineAlertState {
    #[default]
    Active,
    /// Switched off by the user.
    Paused,
    /// The chart no longer has the indicator, with the source, it was armed on. Silent until
    /// the user re-arms it on the script as the chart has it then.
    ScriptChanged,
    /// A legacy alert's saved script no longer exists.
    ScriptDeleted,
    /// A one-time alert has already fired.
    Triggered,
    /// The configured end time has passed.
    Expired,
}

/// Why an armed subscription's script cannot run, so its alert cannot fire. Found by running the
/// script, and a fact about this build of the app and the data it was run on rather than about the
/// subscription: never stored.
#[derive(Clone, Debug, PartialEq)]
pub enum ScriptFailure {
    /// The source does not compile.
    Compile(Diagnostic),
    /// The script stopped with a runtime error, on history or on a live bar.
    Runtime(Diagnostic),
}

impl ScriptFailure {
    pub fn diagnostic(&self) -> &Diagnostic {
        match self {
            Self::Compile(diagnostic) | Self::Runtime(diagnostic) => diagnostic,
        }
    }
}

/// One chart on one tab. Chart ids start over in every tab, so only the pair names a chart.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ChartKey {
    pub workspace_id: u64,
    pub chart_id: u64,
}

/// A stored `symbol_key`, spelled as the market's key is now (`InstrumentId::current_key`).
fn symbol_key_now<'de, D: Deserializer<'de>>(deserializer: D) -> Result<String, D::Error> {
    let key = String::deserialize(deserializer)?;
    Ok(InstrumentId::current_key(&key).unwrap_or(key))
}

/// Settings that distinguish an independent alert from a legacy, chart-bound row.
/// Its executable source and input overrides live in the enclosing subscription.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PineAlertSnapshot {
    #[serde(default)]
    pub language: ScriptLanguage,
    pub selector: PineAlertSelector,
    /// The condition's title as declared in the frozen script, for display.
    pub condition_title: Option<String>,
    pub frequency: PineAlertFrequency,
    /// The settings that affect synthetic series, if the market uses one.
    pub construction: Option<Construction>,
    /// The transitive set of imports, keyed by their Pine import path.
    pub libraries: BTreeMap<String, String>,
    pub name: String,
    pub desktop: bool,
    pub sound: bool,
    /// An override of a named condition's message.
    pub message: Option<String>,
    /// Updated when the definition is explicitly edited.
    pub revision: u64,
    pub expires_at_ms: Option<i64>,
}

impl Default for PineAlertSnapshot {
    fn default() -> Self {
        Self {
            language: ScriptLanguage::Pine,
            selector: PineAlertSelector::default(),
            condition_title: None,
            frequency: PineAlertFrequency::default(),
            construction: None,
            libraries: BTreeMap::new(),
            name: String::new(),
            desktop: true,
            sound: true,
            message: None,
            revision: 0,
            expires_at_ms: None,
        }
    }
}

impl LibraryResolver for PineAlertSnapshot {
    fn source_for_library(&self, path: &str) -> Option<String> {
        self.libraries.get(path).cloned()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PineAlertSubscription {
    pub id: u64,
    /// The tab the alert originated from, when it was created on a chart.
    #[serde(default)]
    pub workspace_id: Option<u64>,
    pub chart_id: u64,
    /// The applied indicator that provided the original source and inputs, when available.
    #[serde(default)]
    pub instance_id: Option<u64>,
    #[serde(default)]
    pub script_id: Option<String>,
    pub script_name: String,
    /// The script source the subscription runs. Stored with the row so the runtime host can run it
    /// without a separate script store. Empty for rows saved before sources were persisted.
    #[serde(default)]
    pub source: String,
    /// Input overrides captured from the applied instance when the alert was armed.
    #[serde(default)]
    pub inputs: HashMap<String, StoredInput>,
    /// `"<source>:<ticker>"`, matching the dataset's symbol key.
    #[serde(deserialize_with = "symbol_key_now")]
    pub symbol_key: String,
    pub timeframe: String,
    pub source_hash: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub state: PineAlertState,
    pub created_at_ms: i64,
    /// Webhook endpoints this alert also posts to. Ids, never URLs, so renaming or disabling an
    /// endpoint needs no change here. Alerts saved before webhooks existed have none.
    #[serde(default)]
    pub webhook_endpoint_ids: Vec<u64>,
    /// The execution and delivery settings of an independent alert. Older rows still decode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<PineAlertSnapshot>,
}

impl PineAlertSubscription {
    pub fn is_active(&self) -> bool {
        self.state == PineAlertState::Active
    }

    /// The originating chart, if its tab is known.
    pub fn chart(&self) -> Option<ChartKey> {
        self.workspace_id.map(|workspace_id| ChartKey {
            workspace_id,
            chart_id: self.chart_id,
        })
    }

    pub fn is_on(&self, chart: ChartKey) -> bool {
        self.chart() == Some(chart)
    }

    /// Whether this is the market the subscription was created for.
    pub fn watches(&self, symbol_key: &str, timeframe: &str) -> bool {
        self.symbol_key == symbol_key && self.timeframe == timeframe
    }

    /// What decides which signals this alert receives: the program, its market and the selected
    /// signal with its frequency. A trigger and its once-per-bar claim belong to this identity, so
    /// a rename or a change of message, destinations, sound, expiry or state leaves it unchanged,
    /// while another condition, market, input or program starts a separate execution history.
    /// `None` for a legacy row without a snapshot, which never runs.
    pub fn execution_identity(&self) -> Option<String> {
        let snapshot = self.snapshot.as_ref()?;
        let inputs = self.inputs.iter().collect::<BTreeMap<_, _>>();
        if snapshot.language == ScriptLanguage::Pine {
            // Keep existing Pine execution hashes stable so durable bar claims survive upgrades.
            return Some(
                serde_json::to_string(&(
                    &self.source_hash,
                    &self.symbol_key,
                    &self.timeframe,
                    inputs,
                    snapshot.selector,
                    snapshot.frequency,
                    snapshot.construction,
                    &snapshot.libraries,
                ))
                .expect("serializable Pine configuration"),
            );
        }
        Some(
            serde_json::to_string(&(
                &self.source_hash,
                &self.symbol_key,
                &self.timeframe,
                inputs,
                snapshot.language,
                snapshot.selector,
                snapshot.frequency,
                snapshot.construction,
                &snapshot.libraries,
            ))
            .expect("serializable MQL5 configuration"),
        )
    }

    pub fn input_values(&self) -> HashMap<String, InputValue> {
        self.inputs
            .iter()
            .map(|(id, value)| (id.clone(), value.clone().into()))
            .collect()
    }
}

/// How a call's frequency reads in the UI, rather than its Pine constant.
pub fn frequency_name(frequency: AlertFrequency) -> &'static str {
    match frequency {
        AlertFrequency::All => tr!("Every update"),
        AlertFrequency::OncePerBar => tr!("Once per bar"),
        AlertFrequency::OncePerBarClose => tr!("Once per bar close"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_subscription_a_release_saved_under_a_requoted_pair_watches_the_pairs_chart() {
        let mut stored = subscription();
        stored.symbol_key = "BINANCE:SUSDTUSDT".into();

        let back: PineAlertSubscription =
            serde_json::from_value(serde_json::to_value(&stored).unwrap()).unwrap();

        assert_eq!(back.symbol_key, "BINANCE:SUSDT");
        assert!(back.watches("BINANCE:SUSDT", &back.timeframe));
    }

    fn subscription() -> PineAlertSubscription {
        PineAlertSubscription {
            id: 1,
            workspace_id: Some(7),
            chart_id: 2,
            instance_id: Some(3),
            script_id: None,
            script_name: "RSI".into(),
            source: String::new(),
            inputs: HashMap::new(),
            symbol_key: "BINANCE:BTCUSDT".into(),
            timeframe: "1h".into(),
            source_hash: "abc".into(),
            note: String::new(),
            state: PineAlertState::Active,
            created_at_ms: 0,
            webhook_endpoint_ids: vec![9],
            snapshot: None,
        }
    }

    #[test]
    fn a_subscription_watches_one_market_and_timeframe() {
        let alert = subscription();
        assert!(alert.is_active());
        assert!(alert.watches("BINANCE:BTCUSDT", "1h"));
        assert!(!alert.watches("BINANCE:BTCUSDT", "4h"));
        assert!(!alert.watches("COINBASE:BTC-USD", "1h"));
        let paused = PineAlertSubscription {
            state: PineAlertState::Paused,
            ..alert
        };
        assert!(!paused.is_active());
    }

    #[test]
    fn independent_alerts_round_trip_with_chart_provenance() {
        let mut alert = subscription();
        let chart = alert.chart().unwrap();
        alert.snapshot = Some(PineAlertSnapshot {
            language: ScriptLanguage::Pine,
            selector: PineAlertSelector::Condition(42),
            condition_title: Some("Signal name".into()),
            frequency: PineAlertFrequency::OnlyOnce,
            construction: Some(Construction::LineBreak { lines: 4 }),
            libraries: BTreeMap::from([("test/Mine/1".into(), r#"library("Mine")"#.into())]),
            name: "One signal".into(),
            desktop: false,
            sound: false,
            message: Some("Close: {{close}}".into()),
            revision: 7,
            expires_at_ms: Some(120_000),
        });
        let saved = serde_json::to_string(&alert).unwrap();
        let restored: PineAlertSubscription = serde_json::from_str(&saved).unwrap();
        assert_eq!(restored, alert);
        assert_eq!(restored.chart(), Some(chart));
    }

    #[test]
    fn pine_execution_identity_keeps_its_pre_language_shape() {
        let mut alert = subscription();
        let snapshot = PineAlertSnapshot {
            selector: PineAlertSelector::Condition(42),
            frequency: PineAlertFrequency::OnlyOnce,
            construction: Some(Construction::HeikinAshi),
            libraries: BTreeMap::from([("test/Mine".into(), "library".into())]),
            ..PineAlertSnapshot::default()
        };
        alert.snapshot = Some(snapshot.clone());
        let inputs = alert.inputs.iter().collect::<BTreeMap<_, _>>();
        let expected = serde_json::to_string(&(
            &alert.source_hash,
            &alert.symbol_key,
            &alert.timeframe,
            inputs,
            snapshot.selector,
            snapshot.frequency,
            snapshot.construction,
            &snapshot.libraries,
        ))
        .unwrap();
        assert_eq!(alert.execution_identity(), Some(expected));
        let mut mql = alert.clone();
        mql.snapshot.as_mut().unwrap().language = ScriptLanguage::Mql5;
        assert_ne!(mql.execution_identity(), alert.execution_identity());
    }

    #[test]
    fn old_rows_without_webhooks_still_decode() {
        let json = r#"{"id":1,"chart_id":2,"script_name":"RSI","symbol_key":"BINANCE:BTCUSDT",
            "timeframe":"1h","source_hash":"abc","created_at_ms":5}"#;
        let decoded: PineAlertSubscription = serde_json::from_str(json).unwrap();
        assert!(decoded.webhook_endpoint_ids.is_empty());
        assert_eq!((decoded.workspace_id, decoded.chart()), (None, None));
        assert_eq!(decoded.state, PineAlertState::Active);
        assert_eq!(decoded.note, "");
        assert!(decoded.inputs.is_empty());
        assert_eq!(decoded.snapshot, None);
        let round_trip: PineAlertSubscription =
            serde_json::from_str(&serde_json::to_string(&subscription()).unwrap()).unwrap();
        assert_eq!(round_trip, subscription());
        assert_eq!(
            serde_json::to_string(&PineAlertState::ScriptChanged).unwrap(),
            "\"scriptChanged\""
        );
    }
}
