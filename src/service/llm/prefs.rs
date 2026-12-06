//! Which provider and model the assistant uses. Saved as the local `ai.prefs` setting: it names
//! the user's own account and server, so it never syncs. The API keys are not here; they live in
//! the Keychain (`keychain::ai_keys`).

use super::ProviderKind;
use crate::store::Store;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AiPrefs {
    pub provider: ProviderKind,
    pub openai_model: String,
    pub anthropic_model: String,
    pub compatible_model: String,
    /// The server the compatible provider talks to.
    pub compatible_base_url: String,
    /// Apply a clean change from an Edit request to the editor without asking. Off (Manual) until
    /// the user turns it on. A safety choice about this user's own scripts, so it stays on this Mac
    /// with the rest of `ai.prefs`.
    pub auto_apply: bool,
}

/// What stops a request being made with these preferences, the first thing the user must fix.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AiProblem {
    /// The provider needs an API key and none is saved or in the environment.
    NoKey,
    /// The compatible provider has no server address.
    NoServer,
    /// No model is named, and the provider has no suggestion.
    NoModel,
}

impl AiPrefs {
    pub const KEY: &'static str = "ai.prefs";

    pub fn load(store: &Store) -> Self {
        store.setting(Self::KEY).unwrap_or_default()
    }

    pub fn save(&self, store: &Store) -> Result<(), String> {
        store
            .set_setting(Self::KEY, self)
            .map_err(|error| error.to_string())
    }

    /// The model for `kind`: what the user typed, else that provider's suggestion.
    pub fn model(&self, kind: ProviderKind) -> String {
        let typed = match kind {
            ProviderKind::OpenAi => &self.openai_model,
            ProviderKind::Anthropic => &self.anthropic_model,
            ProviderKind::Compatible => &self.compatible_model,
        }
        .trim();
        if typed.is_empty() {
            kind.default_model().to_owned()
        } else {
            typed.to_owned()
        }
    }

    pub fn set_model(&mut self, kind: ProviderKind, model: &str) {
        let model = model.trim().to_owned();
        match kind {
            ProviderKind::OpenAi => self.openai_model = model,
            ProviderKind::Anthropic => self.anthropic_model = model,
            ProviderKind::Compatible => self.compatible_model = model,
        }
    }

    /// Why a request cannot be made yet, or `None` when the assistant is ready. `key_available`
    /// says whether a provider has a key (saved or from the environment); it is asked only for a
    /// provider that needs one. The one rule for "AI is set up", for the Pine Studio panel and the
    /// setup assistant alike.
    pub fn problem(&self, key_available: &dyn Fn(ProviderKind) -> bool) -> Option<AiProblem> {
        let kind = self.provider;
        if kind.needs_key() && !key_available(kind) {
            Some(AiProblem::NoKey)
        } else if kind == ProviderKind::Compatible && self.base_url(kind).is_empty() {
            Some(AiProblem::NoServer)
        } else if self.model(kind).is_empty() {
            Some(AiProblem::NoModel)
        } else {
            None
        }
    }

    /// The base URL to use for `kind`; empty means the provider's own.
    pub fn base_url(&self, kind: ProviderKind) -> &str {
        match kind {
            ProviderKind::Compatible => self.compatible_base_url.trim(),
            _ => "",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_or_partial_setting_decodes_to_defaults() {
        let prefs: AiPrefs = serde_json::from_str("{}").unwrap();
        assert_eq!(prefs, AiPrefs::default());
        let prefs: AiPrefs = serde_json::from_str(r#"{"provider":"anthropic"}"#).unwrap();
        assert_eq!(prefs.provider, ProviderKind::Anthropic);
    }

    #[test]
    fn auto_apply_is_off_unless_it_was_saved_on() {
        assert!(!AiPrefs::default().auto_apply);
        let old: AiPrefs = serde_json::from_str(r#"{"provider":"openAi"}"#).unwrap();
        assert!(!old.auto_apply);
        let on: AiPrefs = serde_json::from_str(r#"{"autoApply":true}"#).unwrap();
        assert!(on.auto_apply);
    }

    #[test]
    fn the_model_falls_back_to_the_providers_suggestion() {
        let mut prefs = AiPrefs::default();
        assert_eq!(
            prefs.model(ProviderKind::Anthropic),
            ProviderKind::Anthropic.default_model()
        );
        prefs.set_model(ProviderKind::Anthropic, "  my-model ");
        assert_eq!(prefs.model(ProviderKind::Anthropic), "my-model");
        assert_eq!(
            prefs.model(ProviderKind::OpenAi),
            ProviderKind::OpenAi.default_model()
        );
        prefs.set_model(ProviderKind::Anthropic, "   ");
        assert_eq!(
            prefs.model(ProviderKind::Anthropic),
            ProviderKind::Anthropic.default_model()
        );
    }

    #[test]
    fn a_provider_that_needs_a_key_is_not_ready_without_one() {
        let prefs = AiPrefs {
            provider: ProviderKind::OpenAi,
            ..AiPrefs::default()
        };
        assert_eq!(prefs.problem(&|_| false), Some(AiProblem::NoKey));
        assert_eq!(prefs.problem(&|_| true), None);
    }

    #[test]
    fn the_compatible_provider_needs_a_server_and_a_model_but_no_key() {
        let mut prefs = AiPrefs {
            provider: ProviderKind::Compatible,
            ..AiPrefs::default()
        };
        assert_eq!(prefs.problem(&|_| false), Some(AiProblem::NoServer));
        prefs.compatible_base_url = "  ".to_owned();
        assert_eq!(prefs.problem(&|_| false), Some(AiProblem::NoServer));
        prefs.compatible_base_url = "http://localhost:11434/v1".to_owned();
        assert_eq!(
            prefs.problem(&|_| false),
            Some(AiProblem::NoModel),
            "it has no suggested model"
        );
        prefs.set_model(ProviderKind::Compatible, "llama3");
        assert_eq!(prefs.problem(&|_| false), None);
    }

    #[test]
    fn a_provider_with_a_suggested_model_is_ready_once_it_has_its_key() {
        let prefs = AiPrefs {
            provider: ProviderKind::Anthropic,
            ..AiPrefs::default()
        };
        assert_eq!(prefs.problem(&|kind| kind == ProviderKind::Anthropic), None);
        assert_eq!(
            prefs.problem(&|kind| kind == ProviderKind::OpenAi),
            Some(AiProblem::NoKey),
            "another provider's key does not count"
        );
    }

    #[test]
    fn only_the_compatible_provider_has_its_own_base_url() {
        let prefs = AiPrefs {
            compatible_base_url: " http://localhost:11434/v1 ".to_owned(),
            ..AiPrefs::default()
        };
        assert_eq!(
            prefs.base_url(ProviderKind::Compatible),
            "http://localhost:11434/v1"
        );
        assert_eq!(prefs.base_url(ProviderKind::OpenAi), "");
    }

    #[test]
    fn prefs_round_trip_through_the_store_and_stay_local() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(AiPrefs::load(&store), AiPrefs::default());
        let mut prefs = AiPrefs {
            provider: ProviderKind::Compatible,
            ..AiPrefs::default()
        };
        prefs.set_model(ProviderKind::Compatible, "llama");
        prefs.auto_apply = true;
        prefs.save(&store).unwrap();
        assert_eq!(AiPrefs::load(&store), prefs);
        assert_eq!(
            crate::sync::record::policy::setting_policy(AiPrefs::KEY),
            crate::sync::record::policy::SettingPolicy::Local
        );
    }
}
