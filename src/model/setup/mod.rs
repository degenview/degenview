//! The Setup Assistant's rules: which steps exist, which of them a person has been shown, when
//! the assistant opens by itself and which pages it walks through.
//!
//! A step is one thing that needs a key, an account or a permission before a feature works. The
//! assistant opens on its own when there is a step this person has not been shown and has not
//! already set up. What it knows about the machine (is a key saved, is the account signed in) is
//! passed in; this module reads nothing. See `docs/setup-assistant.md`.
//!
//! Pure: no egui, no I/O, no words. The titles of steps are the view's.

mod plan;
mod seen;
mod step;

pub use plan::{Page, Plan, on_launch, opened};
pub use seen::Seen;
pub use step::{StepKey, StepSet};

/// Why the assistant is open. It decides the headline and which steps are listed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Occasion {
    /// Nobody has seen any step on this computer.
    First,
    /// Steps were added since this person last went through setup.
    New,
    /// Opened by hand, from the Help menu or Settings.
    Opened,
}

#[cfg(test)]
mod tests;
