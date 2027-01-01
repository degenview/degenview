//! A Pine script applied to a chart. A chart holds several, in order, each with its own inputs and
//! visibility, so the same script can run twice with different settings. A port of
//! `ChartScriptInstance`; the source is stored with the instance (as `PineAlertSubscription` does),
//! so a restored chart needs no script store to run it.

use super::strategy_properties::StrategyProperties;
use crate::model::pine::bundled;
use crate::model::pine::script::SavedScript;
use degenview_pine::compiler::program::InputValue;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// An input value as persisted (the engine's `InputValue` carries no serde of its own).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "camelCase")]
pub enum StoredInput {
    Int(i64),
    Float(f64),
    Bool(bool),
    String(String),
    Color(u32),
    Source(String),
}

impl From<&InputValue> for StoredInput {
    fn from(value: &InputValue) -> Self {
        match value {
            InputValue::Int(v) => Self::Int(*v),
            InputValue::Float(v) => Self::Float(*v),
            InputValue::Bool(v) => Self::Bool(*v),
            InputValue::String(v) => Self::String(v.clone()),
            InputValue::Color(v) => Self::Color(*v),
            InputValue::Source(v) => Self::Source(v.clone()),
        }
    }
}

impl From<StoredInput> for InputValue {
    fn from(value: StoredInput) -> Self {
        match value {
            StoredInput::Int(v) => Self::Int(v),
            StoredInput::Float(v) => Self::Float(v),
            StoredInput::Bool(v) => Self::Bool(v),
            StoredInput::String(v) => Self::String(v),
            StoredInput::Color(v) => Self::Color(v),
            StoredInput::Source(v) => Self::Source(v),
        }
    }
}

fn visible_by_default() -> bool {
    true
}

/// Where an overlay script's visuals sit against the chart's own candles.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualOrder {
    /// As the script declares it (`behind_chart`).
    #[default]
    Script,
    /// In front of the candles, whatever the script declares.
    Front,
    /// Behind the candles, whatever the script declares.
    Behind,
}

impl VisualOrder {
    /// Whether the visuals go behind the chart for a script that declares `behind_chart`.
    pub fn behind(self, declared_behind: bool) -> bool {
        match self {
            Self::Script => declared_behind,
            Self::Front => false,
            Self::Behind => true,
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct PineInstance {
    /// Unique within its chart; alerts and rows refer to an instance by it.
    pub id: u64,
    /// The saved script it came from, when it came from one.
    #[serde(default)]
    pub script_id: Option<String>,
    /// The script's name at the time it was added.
    pub name: String,
    /// Shared by every copy of the instance: undo steps and saved states must not each hold their
    /// own, however much their settings differ.
    pub source: Arc<str>,
    /// The user's input overrides by input id; an input with no entry runs at its default.
    #[serde(default)]
    pub inputs: HashMap<String, StoredInput>,
    /// A strategy's backtest properties as the person set them: what replaces its declared
    /// capital, order size, commission and the rest, and its bar magnifier. Empty runs it as the
    /// script declares it.
    #[serde(default, skip_serializing_if = "StrategyProperties::is_default")]
    pub properties: StrategyProperties,
    #[serde(default = "visible_by_default")]
    pub visible: bool,
    /// The user's style choices (`kind.id.attribute` → value) for the script's outputs; an output
    /// with no entry is drawn as the script has it.
    #[serde(default)]
    pub style_overrides: HashMap<String, String>,
    /// Where the script's visuals sit against the chart's candles.
    #[serde(default)]
    pub visual_order: VisualOrder,
    /// How the script's pane is laid out. Stored inline, as the instance's own fields.
    #[serde(flatten)]
    pub pane: PaneLayout,
}

/// How a script's pane sits on its chart: folded or not, how high, and how far its scale is
/// stretched. This is layout, not what is
/// on the chart: the script runs either way, and undo of a script change leaves it as it is.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct PaneLayout {
    /// The pane is folded to its title strip.
    #[serde(default, rename = "pane_collapsed")]
    pub collapsed: bool,
    /// The height the user dragged the pane to, as a fraction of the chart's height; with none the
    /// pane has its part of the default split.
    #[serde(default, rename = "pane_share")]
    pub share: Option<f32>,
    /// The pane's axis drag's stretch of the range its script fits, about its centre; with none
    /// the pane has that range.
    #[serde(default, rename = "pane_zoom", skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f64>,
}

impl PineInstance {
    pub fn new(id: u64, script_id: Option<String>, name: &str, source: &str) -> Self {
        Self {
            id,
            script_id,
            name: name.to_owned(),
            source: source.into(),
            inputs: HashMap::new(),
            properties: StrategyProperties::default(),
            visible: true,
            style_overrides: HashMap::new(),
            visual_order: VisualOrder::Script,
            pane: PaneLayout::default(),
        }
    }

    /// What is on the chart: the instance without how its pane is laid out, which is no edit of
    /// the layout.
    pub fn without_pane_layout(&self) -> Self {
        Self {
            pane: PaneLayout::default(),
            ..self.clone()
        }
    }

    /// Takes the saved source and name of the script this instance came from, keeping the user's
    /// inputs, style and layout. Returns whether anything changed; another script's save, never.
    pub fn take_saved(&mut self, saved: &SavedScript) -> bool {
        if self.script_id.as_deref() != Some(saved.id.as_str())
            || (self.source.as_ref() == saved.source && self.name == saved.name)
        {
            return false;
        }
        self.source = saved.source.as_str().into();
        self.name.clone_from(&saved.name);
        true
    }

    /// Takes the source the app ships now, for a bundled indicator: like a saved script's, its
    /// text is not the chart's. Returns whether it changed.
    pub fn take_bundled(&mut self) -> bool {
        let Some(shipped) = self
            .script_id
            .as_deref()
            .and_then(|id| id.strip_prefix(bundled::SCRIPT_ID_PREFIX))
            .and_then(bundled::find)
        else {
            return false;
        };
        if self.source.as_ref() == shipped.source {
            return false;
        }
        self.source = shipped.source.into();
        true
    }

    /// The overrides in the engine's own type.
    pub fn input_values(&self) -> HashMap<String, InputValue> {
        self.inputs
            .iter()
            .map(|(id, value)| (id.clone(), value.clone().into()))
            .collect()
    }

    /// The saved script of the user's this instance came from, whose source the editor can open:
    /// none for a bundled indicator, or a script put on the chart without being saved.
    pub fn saved_script_id(&self) -> Option<&str> {
        self.script_id
            .as_deref()
            .filter(|id| !id.starts_with(bundled::SCRIPT_ID_PREFIX))
    }

    pub fn set_input_values(&mut self, values: &HashMap<String, InputValue>) {
        self.inputs = values
            .iter()
            .map(|(id, value)| (id.clone(), value.into()))
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_instance_round_trips_with_its_inputs_and_defaults_missing_fields() {
        let mut instance = PineInstance::new(3, Some("abc".into()), "RSI", "plot(close)");
        let mut values = HashMap::new();
        values.insert("length".to_owned(), InputValue::Int(21));
        values.insert("tint".to_owned(), InputValue::Color(0x11_22_33_ff));
        instance.set_input_values(&values);
        instance.visible = false;
        let json = serde_json::to_string(&instance).unwrap();
        let back: PineInstance = serde_json::from_str(&json).unwrap();
        assert_eq!(back, instance);
        assert_eq!(back.input_values(), values);

        // A row written without optional fields still decodes: visible, no overrides.
        let minimal: PineInstance =
            serde_json::from_str(r#"{"id":1,"name":"x","source":"plot(close)"}"#).unwrap();
        assert!(minimal.visible && minimal.inputs.is_empty() && minimal.script_id.is_none());
        assert!(minimal.style_overrides.is_empty());

        instance
            .style_overrides
            .insert("plot.0.visible".into(), "false".into());
        let json = serde_json::to_string(&instance).unwrap();
        assert_eq!(
            serde_json::from_str::<PineInstance>(&json).unwrap(),
            instance
        );
    }

    #[test]
    fn a_strategys_properties_are_kept_and_an_old_instance_has_none() {
        use crate::model::pine::strategy_properties::SettingOverrides;
        let minimal: PineInstance =
            serde_json::from_str(r#"{"id":1,"name":"x","source":"plot(close)"}"#).unwrap();
        assert!(minimal.properties.is_default());
        let mut instance = PineInstance::new(1, None, "x", "plot(close)");
        assert!(
            serde_json::to_value(&instance)
                .unwrap()
                .get("properties")
                .is_none(),
            "nothing written for a strategy run as declared"
        );
        instance.properties.overrides = SettingOverrides {
            initial_capital: Some(2_500.0),
            pyramiding: Some(2),
            ..SettingOverrides::default()
        };
        instance.properties.magnifier.enabled = true;
        let back: PineInstance =
            serde_json::from_str(&serde_json::to_string(&instance).unwrap()).unwrap();
        assert_eq!(back, instance);
    }

    #[test]
    fn visual_order_defaults_to_the_script_and_overrides_it_either_way() {
        let minimal: PineInstance =
            serde_json::from_str(r#"{"id":1,"name":"x","source":"plot(close)"}"#).unwrap();
        assert_eq!(minimal.visual_order, VisualOrder::Script);
        assert!(VisualOrder::Script.behind(true));
        assert!(!VisualOrder::Script.behind(false));
        assert!(!VisualOrder::Front.behind(true));
        assert!(VisualOrder::Behind.behind(false));
        let mut instance = PineInstance::new(1, None, "x", "plot(close)");
        instance.visual_order = VisualOrder::Behind;
        let back: PineInstance =
            serde_json::from_str(&serde_json::to_string(&instance).unwrap()).unwrap();
        assert_eq!(back.visual_order, VisualOrder::Behind);
    }

    #[test]
    fn the_pane_layout_is_stored_as_the_instances_own_fields() {
        let stored: PineInstance = serde_json::from_str(
            r#"{"id":1,"name":"x","source":"plot(close)","pane_collapsed":true}"#,
        )
        .unwrap();
        assert_eq!(
            stored.pane,
            PaneLayout {
                collapsed: true,
                share: None,
                zoom: None,
            }
        );
        let minimal: PineInstance =
            serde_json::from_str(r#"{"id":1,"name":"x","source":"plot(close)"}"#).unwrap();
        assert_eq!(minimal.pane, PaneLayout::default());

        let mut instance = PineInstance::new(1, None, "x", "plot(close)");
        instance.pane.share = Some(0.25);
        let json: serde_json::Value = serde_json::to_value(&instance).unwrap();
        assert_eq!(json["pane_collapsed"], false);
        assert_eq!(json["pane_share"], 0.25);
        assert!(json.get("pane").is_none(), "no nested object: {json}");
        assert_eq!(
            serde_json::from_value::<PineInstance>(json).unwrap(),
            instance
        );
    }

    #[test]
    fn a_bundled_indicator_takes_the_apps_source_and_keeps_the_users_settings() {
        let obv = bundled::find("obv").expect("bundled");
        let mut instance = PineInstance::new(1, Some(bundled::script_id(obv)), "OBV", "old");
        instance.set_input_values(&HashMap::from([(
            "signalLength".to_owned(),
            InputValue::Int(5),
        )]));
        instance
            .style_overrides
            .insert("plot.0.color".into(), "ff0000ff".into());
        let mut expected = instance.clone();
        expected.source = obv.source.into();

        assert!(instance.take_bundled());
        assert_eq!(instance, expected);
        assert!(!instance.take_bundled(), "nothing left to change");

        // A saved script, an unsaved one and an indicator this build lacks keep their text.
        for script_id in [Some("mine".to_owned()), None, Some("builtin:gone".into())] {
            let mut other = PineInstance::new(2, script_id, "S", "old");
            assert!(!other.take_bundled());
            assert_eq!(other.source.as_ref(), "old");
        }
    }

    #[test]
    fn only_a_saved_script_has_source_to_open() {
        let from = |script_id: Option<String>| PineInstance::new(1, script_id, "S", "src");
        let rsi = bundled::find("rsi").expect("bundled");
        assert_eq!(from(Some(bundled::script_id(rsi))).saved_script_id(), None);
        assert_eq!(from(None).saved_script_id(), None);
        assert_eq!(from(Some("mine".into())).saved_script_id(), Some("mine"));
    }
}
