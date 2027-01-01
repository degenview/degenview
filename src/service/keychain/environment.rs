//! The environment variables that stand in for a secret nobody saved: a convenience for developers
//! and for people who start the app from a script.

/// Looks a variable up by name: the process's environment, or what a test says it holds.
pub type Env<'a> = dyn Fn(&str) -> Option<String> + 'a;

pub fn process_env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// A secret as typed or exported, without the blanks around it; nothing but blanks is none.
pub(crate) fn non_blank(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}
