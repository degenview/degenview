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
    /// The model typed for each of the hosted providers with a built-in address, by `kind.key()`.
    pub other_models: std::collections::BTreeMap<String, String>,
    /// Apply a clean change from an Edit request to the editor without asking. Off (Manual) until
    /// the user turns it on. A safety choice about this user's own scripts, so it stays on this Mac
    /// with the rest of `ai.prefs`.
    pub auto_apply: bool,
    /// Doji answers through the user's Claude Code, not through `provider`, in its window and in
    /// Pine Studio alike.
    pub claude_code: bool,
    /// The model picked for that: a Claude Code alias, or empty for its own choice.
    pub claude_model: String,
}

/// What stops a request being made with these preferences, the first thing the user must fix.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AiMissing {
    /// The provider needs an API key and none is saved or in the environment.
    Key,
    /// The compatible provider has no server address.
    Server,
    /// No model is named, and the provider has no suggestion.
    Model,
}

impl AiPrefs {
    pub const KEY: &'static str = "ai.prefs";

    pub fn load(store: &Store) -> Self {
        let mut prefs: Self = store.setting(Self::KEY).unwrap_or_default();
        prefs.forget_saved_suggestions();
        prefs
    }

    /// Settings used to save the suggested model along with the key, as if the user had chosen it.
    /// One that is only the suggestion, past or present, is dropped, so that it follows the current
    /// one and does not keep asking for a model the provider has shut down.
    fn forget_saved_suggestions(&mut self) {
        /// `gpt-5`, suggested until it was shut down on 2026-12-11.
        const RETIRED_OPENAI: &str = "gpt-5";
        if self.openai_model == RETIRED_OPENAI
            || self.openai_model == ProviderKind::OpenAi.default_model()
        {
            self.openai_model.clear();
        }
        if self.anthropic_model == ProviderKind::Anthropic.default_model() {
            self.anthropic_model.clear();
        }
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
            other => self
                .other_models
                .get(other.key())
                .map_or("", String::as_str),
        }
        .trim();
        if typed.is_empty() {
            kind.default_model().to_owned()
        } else {
            typed.to_owned()
        }
    }

    /// Keeps the user's choice of model. The suggested one is not a choice: it is kept as none,
    /// so a later suggestion replaces it.
    pub fn set_model(&mut self, kind: ProviderKind, model: &str) {
        let model = model.trim();
        let model = if model == kind.default_model() {
            String::new()
        } else {
            model.to_owned()
        };
        match kind {
            ProviderKind::OpenAi => self.openai_model = model,
            ProviderKind::Anthropic => self.anthropic_model = model,
            ProviderKind::Compatible => self.compatible_model = model,
            other if model.is_empty() => {
                self.other_models.remove(other.key());
            }
            other => {
                self.other_models.insert(other.key().to_owned(), model);
            }
        }
    }

    /// Why a request cannot be made yet, or `None` when the assistant is ready. `key_available`
    /// says whether a provider has a key (saved or from the environment); it is asked only for a
    /// provider that needs one. The one rule for "AI is set up" that Pine Studio's panel is built on.
    pub fn problem(&self, key_available: &dyn Fn(ProviderKind) -> bool) -> Option<AiMissing> {
        let kind = self.provider;
        if kind.needs_key() && !key_available(kind) {
            Some(AiMissing::Key)
        } else if kind == ProviderKind::Compatible && self.base_url(kind).is_empty() {
            Some(AiMissing::Server)
        } else if self.model(kind).is_empty() {
            Some(AiMissing::Model)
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
    fn a_saved_suggestion_follows_the_current_one_and_a_retired_one_is_left() {
        let store = Store::open_in_memory().unwrap();
        let saved = |openai: &str, anthropic: &str| {
            AiPrefs {
                openai_model: openai.into(),
                anthropic_model: anthropic.into(),
                ..AiPrefs::default()
            }
            .save(&store)
            .unwrap();
            AiPrefs::load(&store)
        };
        let old = saved("gpt-5", ProviderKind::Anthropic.default_model());
        assert_eq!(
            old.model(ProviderKind::OpenAi),
            ProviderKind::OpenAi.default_model()
        );
        assert!(old.openai_model.is_empty() && old.anthropic_model.is_empty());
        let chosen = saved("o4-mini", "my-model");
        assert_eq!(chosen.model(ProviderKind::OpenAi), "o4-mini");
        assert_eq!(chosen.model(ProviderKind::Anthropic), "my-model");

        let mut prefs = AiPrefs::default();
        prefs.set_model(ProviderKind::OpenAi, ProviderKind::OpenAi.default_model());
        assert!(prefs.openai_model.is_empty(), "the suggestion is no choice");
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
        assert_eq!(prefs.problem(&|_| false), Some(AiMissing::Key));
        assert_eq!(prefs.problem(&|_| true), None);
    }

    #[test]
    fn the_compatible_provider_needs_a_server_and_a_model_but_no_key() {
        let mut prefs = AiPrefs {
            provider: ProviderKind::Compatible,
            ..AiPrefs::default()
        };
        assert_eq!(prefs.problem(&|_| false), Some(AiMissing::Server));
        prefs.compatible_base_url = "  ".to_owned();
        assert_eq!(prefs.problem(&|_| false), Some(AiMissing::Server));
        prefs.compatible_base_url = "http://localhost:11434/v1".to_owned();
        assert_eq!(
            prefs.problem(&|_| false),
            Some(AiMissing::Model),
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
            Some(AiMissing::Key),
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

    #[test]
    fn a_hosted_provider_keeps_its_own_model_and_suggests_one() {
        let mut prefs = AiPrefs::default();
        assert_eq!(
            prefs.model(ProviderKind::DeepSeek),
            ProviderKind::DeepSeek.default_model()
        );
        prefs.set_model(ProviderKind::DeepSeek, " deepseek-reasoner ");
        prefs.set_model(ProviderKind::Groq, "llama-x");
        assert_eq!(prefs.model(ProviderKind::DeepSeek), "deepseek-reasoner");
        assert_eq!(prefs.model(ProviderKind::Groq), "llama-x");
        assert_eq!(
            prefs.model(ProviderKind::Mistral),
            ProviderKind::Mistral.default_model()
        );
        // Cleared, it goes back to the suggestion, and the saved setting round-trips.
        prefs.set_model(ProviderKind::Groq, "  ");
        assert_eq!(
            prefs.model(ProviderKind::Groq),
            ProviderKind::Groq.default_model()
        );
        // OpenCode keeps its chosen model in the shared hosted-provider map too.
        prefs.set_model(ProviderKind::OpenCode, "glm-5.3");
        assert_eq!(prefs.model(ProviderKind::OpenCode), "glm-5.3");
        assert_eq!(
            prefs.other_models.get("opencode").map(String::as_str),
            Some("glm-5.3")
        );
        // bf16.ai keeps its chosen model in the shared hosted-provider map too.
        assert_eq!(
            prefs.model(ProviderKind::Bf16),
            ProviderKind::Bf16.default_model()
        );
        prefs.set_model(ProviderKind::Bf16, "zai-org/glm-5.3-uncensored");
        assert_eq!(
            prefs.model(ProviderKind::Bf16),
            "zai-org/glm-5.3-uncensored"
        );
        assert_eq!(
            prefs.other_models.get("bf16").map(String::as_str),
            Some("zai-org/glm-5.3-uncensored")
        );
        prefs.provider = ProviderKind::Bf16;
        let again: AiPrefs = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(again, prefs);
        assert_eq!(again.provider, ProviderKind::Bf16);
        prefs.set_model(ProviderKind::Bf16, ProviderKind::Bf16.default_model());
        assert!(!prefs.other_models.contains_key("bf16"));
        // A setting saved before these providers existed still decodes.
        let old: AiPrefs =
            serde_json::from_str(r#"{"provider":"openAi","openaiModel":"x"}"#).unwrap();
        assert!(old.other_models.is_empty());
        assert_eq!(old.base_url(ProviderKind::DeepSeek), "");
    }

    #[test]
    fn a_hosted_provider_needs_only_its_key() {
        let prefs = AiPrefs {
            provider: ProviderKind::Gemini,
            ..AiPrefs::default()
        };
        assert_eq!(prefs.problem(&|_| false), Some(AiMissing::Key));
        assert_eq!(prefs.problem(&|kind| kind == ProviderKind::Gemini), None);
    }
}
