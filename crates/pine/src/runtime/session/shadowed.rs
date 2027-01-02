//! The script's variables that are named like a builtin one (`low = 5.0`).
//!
//! Histories are keyed by name, and a bar series' is read by more than the script's `[]`: `ta.tr`
//! takes `close`, `ta.vwap` the prices and `time`, a drawing placed by time looks up `time`, and a
//! library's `low[1]` is the chart's. So the plain name is the builtin's there, and the script's
//! variable of that name is recorded beside it.
//!
//! Only a global needs this: `syntax::rename` gives a local or a parameter a name of its own.

use std::borrow::Cow;

/// Starts the history key of a variable named like a builtin. No name a script can write has a `:`.
const OWN: &str = "own:";

/// The script's globals that are named like a builtin variable. Empty for most scripts.
#[derive(Clone)]
pub(crate) struct ShadowedBuiltins(Vec<String>);

impl ShadowedBuiltins {
    pub fn new(names: Vec<String>) -> Self {
        Self(names)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }

    /// Leaves out the names `keep` refuses: each is the builtin's again.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        self.0.retain(|name| keep(name));
    }

    pub fn contains(&self, name: &str) -> bool {
        self.0.iter().any(|shadowed| shadowed == name)
    }

    /// The key in `RuntimeState::histories` of the script's variable `name`.
    pub fn history_key<'n>(&self, name: &'n str) -> Cow<'n, str> {
        if self.contains(name) {
            Cow::Owned(format!("{OWN}{name}"))
        } else {
            Cow::Borrowed(name)
        }
    }
}

/// The variable the history `key` is of: the reverse of [`ShadowedBuiltins::history_key`].
pub(crate) fn variable_of(key: &str) -> &str {
    key.strip_prefix(OWN).unwrap_or(key)
}
