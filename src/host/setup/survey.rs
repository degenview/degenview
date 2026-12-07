//! What the Setup Assistant knows about this computer: which steps exist here and which are set
//! up. Read once on a worker when the assistant starts or is opened by hand (`Survey::look`),
//! because a Keychain question, a folder scan and the database are not for a frame; and read again
//! each frame, from what is already known, while the sheet is open (`done_now`).

use crate::host::sync::{SyncHost, SyncView};
use crate::model::setup::{StepKey, StepSet};
use crate::model::tradingview::library::Contents;
use crate::platform;
use crate::service::fundamentals;
use crate::service::keychain::ai_keys::AiKeyStore;
use crate::service::keychain::api_keys;
use crate::service::llm::ProviderKind;
use crate::service::llm::prefs::AiPrefs;
use crate::service::tradingview;
use crate::store::SharedStore;
use crate::ui::settings::forms::FormInputs;
use degenview_market_core::DataSource;
use degenview_market_core::lock::lock;

/// The steps that are one key of a data source, and the source.
const KEY_STEPS: [(StepKey, DataSource); 4] = [
    (StepKey::Alpaca, DataSource::Alpaca),
    (StepKey::Oanda, DataSource::Oanda),
    (StepKey::Tiingo, DataSource::Tiingo),
    (StepKey::CoinMarketCap, DataSource::CoinMarketCap),
];

/// How this computer stands, as of one look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Survey {
    /// The steps this computer can do at all, in the assistant's order.
    pub available: Vec<StepKey>,
    /// The steps that were set up at the time.
    pub done: StepSet,
    /// The steps whose key or address the environment gives. They stay set up whatever the
    /// Keychain says, so they are kept apart from the ones a person typed in.
    pub from_env: StepSet,
    /// What TradingView's app holds, when there is something to bring over.
    pub tradingview: Option<Contents>,
}

impl Survey {
    /// What can be known before the look is over: the steps this build has, no TradingView data,
    /// nothing set up. The sheet opened by hand shows this much while the look runs.
    pub fn provisional() -> Self {
        Self {
            available: available(platform::has_icloud_sync(), None),
            ..Self::default()
        }
    }

    /// Looks at this computer. Blocks on the Keychain, the folders TradingView keeps its data in and
    /// the store, so it runs on a worker. The store is locked only while it is read.
    pub fn look(store: &SharedStore, sync: &SyncHost) -> Self {
        let tradingview = tradingview::discover()
            .map(|library| library.contents())
            .filter(|found| !found.is_empty());
        let mut done = StepSet::new();
        let mut from_env = StepSet::new();
        for (step, source) in KEY_STEPS {
            let in_environment = api_keys::from_environment(source);
            if in_environment {
                from_env.insert(step);
            }
            let saved =
                api_keys::sample_key(source).is_some_and(|stamp| stamp.configured == Some(true));
            if saved || in_environment {
                done.insert(step);
            }
        }

        let (contact, prefs, sync_enabled) = {
            let store = lock(store);
            (
                store.setting::<String>(fundamentals::CONTACT_KEY),
                AiPrefs::load(&store),
                store.sync_enabled(),
            )
        };
        let contact_in_environment = fundamentals::contact_in_environment();
        if contact_in_environment {
            from_env.insert(StepKey::SecEdgar);
        }
        if contact_in_environment || contact.is_some_and(|contact| !contact.trim().is_empty()) {
            done.insert(StepKey::SecEdgar);
        }

        // Asking about every provider's key fills the cache `done_now` answers from, so a
        // provider picked on the AI page is known by the time it is picked.
        let keys = AiKeyStore::shared();
        for kind in ProviderKind::ALL {
            keys.is_configured(kind);
        }
        if prefs
            .problem(&|kind| keys.is_configured(kind) || kind.env_key_present())
            .is_none()
        {
            done.insert(StepKey::Ai);
        }

        if sync_enabled && sync.view().prompt.is_none() {
            done.insert(StepKey::Sync);
        }
        Self {
            available: available(platform::has_icloud_sync(), tradingview.as_ref()),
            done,
            from_env,
            tradingview,
        }
    }
}

/// The steps a computer has: iCloud Sync only where there is any, the TradingView import only when
/// the app's data holds something to bring over. Everything else is on every computer.
fn available(icloud_sync: bool, tradingview: Option<&Contents>) -> Vec<StepKey> {
    StepKey::ORDER
        .into_iter()
        .filter(|step| match step {
            StepKey::Sync => icloud_sync,
            StepKey::TradingView => tradingview.is_some_and(|found| !found.is_empty()),
            _ => true,
        })
        .collect()
}

/// What is set up now, answered from what the app already knows: atomics, the frame's own reads and
/// the host's view. Nothing here may wait on the Keychain, the database or the network, so a key
/// saved on the page being shown turns its step green on the next frame.
///
/// A key the app has not been asked about yet counts as not saved; the look has asked, and a key
/// saved or used since is known. `sync_enabled` is the store's answer, which the caller keeps
/// until the database changes.
pub fn done_now(
    from_env: &StepSet,
    inputs: &FormInputs,
    sync_enabled: bool,
    sync: &SyncView,
) -> StepSet {
    let mut done = StepSet::new();
    for (step, source) in KEY_STEPS {
        let saved = api_keys::key_stamp(source).is_some_and(|stamp| stamp.configured == Some(true));
        if saved || from_env.contains(&step) {
            done.insert(step);
        }
    }
    if !inputs.sec_contact.trim().is_empty() || from_env.contains(&StepKey::SecEdgar) {
        done.insert(StepKey::SecEdgar);
    }
    let keys = AiKeyStore::shared();
    if inputs
        .ai_prefs
        .problem(&|kind| keys.known_saved(kind).unwrap_or(false) || kind.env_key_present())
        .is_none()
    {
        done.insert(StepKey::Ai);
    }
    // A switch that is on but waits for the person to agree to the account is not done yet.
    if sync_enabled && sync.prompt.is_none() {
        done.insert(StepKey::Sync);
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::sync::SyncPrompt;
    use crate::store::Store;
    use std::sync::{Arc, Mutex};

    fn found() -> Contents {
        Contents {
            layouts: vec!["Main".into()],
            ..Contents::default()
        }
    }

    fn view(prompt: Option<SyncPrompt>) -> SyncView {
        let mut view = SyncView::initial(None);
        view.prompt = prompt;
        view
    }

    /// Prefs that are ready without any key: a server of the user's own, and its model.
    fn ready_ai() -> AiPrefs {
        let mut prefs = AiPrefs {
            provider: ProviderKind::Compatible,
            compatible_base_url: "http://localhost:11434/v1".to_owned(),
            ..AiPrefs::default()
        };
        prefs.set_model(ProviderKind::Compatible, "llama3");
        prefs
    }

    fn inputs(sec_contact: &str, ai_prefs: AiPrefs) -> FormInputs {
        FormInputs {
            ai_prefs,
            sec_contact: sec_contact.to_owned(),
        }
    }

    #[test]
    fn sync_is_a_step_only_where_there_is_sync_and_the_import_only_with_something_to_bring() {
        let everything = StepKey::ORDER.to_vec();
        assert_eq!(available(true, Some(&found())), everything);

        let no_sync = available(false, Some(&found()));
        assert!(!no_sync.contains(&StepKey::Sync));
        assert!(no_sync.contains(&StepKey::TradingView));

        let nothing_found = available(true, None);
        assert!(!nothing_found.contains(&StepKey::TradingView));
        assert!(nothing_found.contains(&StepKey::Sync));
        // Counts without a name are not something to bring over.
        let nameless = Contents {
            drawings: 3,
            ..Contents::default()
        };
        assert!(!available(true, Some(&nameless)).contains(&StepKey::TradingView));

        let order = available(true, Some(&found()));
        assert_eq!(
            order.last(),
            Some(&StepKey::TradingView),
            "the import is last"
        );
    }

    #[test]
    fn what_a_build_can_know_before_the_look_has_no_import_and_nothing_set_up() {
        let provisional = Survey::provisional();
        assert!(provisional.done.is_empty() && provisional.tradingview.is_none());
        assert!(!provisional.available.contains(&StepKey::TradingView));
        assert!(provisional.available.contains(&StepKey::Alpaca));
        assert_eq!(
            provisional.available.contains(&StepKey::Sync),
            platform::has_icloud_sync()
        );
    }

    #[test]
    fn a_contact_address_sets_up_sec_whether_typed_or_from_the_environment() {
        let none = StepSet::new();
        let ai = AiPrefs::default();
        let off = view(None);
        assert!(
            !done_now(&none, &inputs("", ai.clone()), false, &off).contains(&StepKey::SecEdgar)
        );
        assert!(
            !done_now(&none, &inputs("  ", ai.clone()), false, &off).contains(&StepKey::SecEdgar),
            "blanks are no address"
        );
        assert!(
            done_now(&none, &inputs("me@example.com", ai.clone()), false, &off)
                .contains(&StepKey::SecEdgar)
        );
        let env: StepSet = [StepKey::SecEdgar].into();
        assert!(done_now(&env, &inputs("", ai), false, &off).contains(&StepKey::SecEdgar));
    }

    #[test]
    fn the_environment_alone_sets_up_a_key() {
        let env: StepSet = [StepKey::Alpaca, StepKey::Oanda].into();
        let done = done_now(&env, &inputs("", AiPrefs::default()), false, &view(None));
        assert!(done.contains(&StepKey::Alpaca) && done.contains(&StepKey::Oanda));
        assert!(
            !done.contains(&StepKey::Tiingo),
            "not named by the environment"
        );
    }

    #[test]
    fn ai_is_set_up_when_the_assistant_could_make_a_request() {
        let none = StepSet::new();
        let off = view(None);
        assert!(
            done_now(&none, &inputs("", ready_ai()), false, &off).contains(&StepKey::Ai),
            "a server of one's own needs no key"
        );
        let mut no_server = ready_ai();
        no_server.compatible_base_url.clear();
        assert!(!done_now(&none, &inputs("", no_server), false, &off).contains(&StepKey::Ai));
    }

    #[test]
    fn sync_is_set_up_once_it_is_on_and_nothing_waits_for_an_answer() {
        let none = StepSet::new();
        let ai = AiPrefs::default();
        let done = |enabled, prompt| {
            done_now(&none, &inputs("", ai.clone()), enabled, &view(prompt))
                .contains(&StepKey::Sync)
        };
        assert!(!done(false, None));
        assert!(done(true, None));
        assert!(
            !done(true, Some(SyncPrompt::ConfirmAccount)),
            "the account was not agreed to"
        );
        assert!(!done(false, Some(SyncPrompt::ConfirmAccount)));
    }

    #[test]
    fn the_import_is_never_set_up() {
        let all: StepSet = StepKey::ORDER.into_iter().collect();
        let done = done_now(
            &all,
            &inputs("me@example.com", ready_ai()),
            true,
            &view(None),
        );
        assert!(!done.contains(&StepKey::TradingView));
    }

    #[test]
    fn a_look_reads_the_address_and_the_switch_from_the_store() {
        let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().expect("a store")));
        let sync = SyncHost::new(
            store.clone(),
            None,
            None,
            std::env::temp_dir().join("degenview-host-setup-survey"),
            Arc::new(|| {}),
        );
        let before = Survey::look(&store, &sync);
        assert!(!before.done.contains(&StepKey::SecEdgar));
        assert!(!before.done.contains(&StepKey::Sync));
        assert!(!before.available.is_empty());

        lock(&store)
            .set_setting(fundamentals::CONTACT_KEY, &"me@example.com")
            .expect("saved");
        let after = Survey::look(&store, &sync);
        assert!(after.done.contains(&StepKey::SecEdgar));
        assert!(
            !after.from_env.contains(&StepKey::SecEdgar),
            "typed in, not from the environment"
        );
    }
}
