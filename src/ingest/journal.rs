//! What became of each source's requests since the app started: for `/v1/diagnostics` and for the
//! source's card in Settings, so that data that was refused does not just go missing.

use degenview_data::push::ApiError;
use degenview_market_core::lock::lock;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

/// The refusals remembered for each source.
const REMEMBERED: usize = 50;
const MESSAGE_CHARS: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub struct Refusal {
    pub at_ms: i64,
    pub code: &'static str,
    /// For a developer: what was wrong, with the first faulty observation where one was.
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tally {
    pub accepted: u64,
    pub refused: u64,
    pub observations: u64,
    pub last_request_ms: Option<i64>,
    /// Oldest first.
    pub recent: VecDeque<Refusal>,
}

impl Tally {
    pub fn counts(&self) -> Value {
        json!({
            "accepted": self.accepted,
            "refused": self.refused,
            "observations": self.observations,
        })
    }

    pub fn report(&self) -> Value {
        let recent: Vec<Value> = self
            .recent
            .iter()
            .map(|refusal| {
                json!({ "at": refusal.at_ms, "code": refusal.code, "message": refusal.message })
            })
            .collect();
        json!({ "requests": self.counts(), "recent_refusals": recent })
    }
}

#[derive(Default)]
pub struct Journal(Mutex<HashMap<String, Tally>>);

impl Journal {
    pub fn accepted(&self, source: &str, observations: u64) {
        let mut tallies = lock(&self.0);
        let tally = tallies.entry(source.to_owned()).or_default();
        tally.accepted += 1;
        tally.observations += observations;
        tally.last_request_ms = Some(crate::clock::now_ms());
    }

    pub fn refused(&self, source: &str, error: &ApiError) {
        let mut message = error.message.clone();
        if let Some((index, detail)) = error.details.first() {
            message = format!("{message} (observation {index}: {detail})");
        }
        let at_ms = crate::clock::now_ms();
        let mut tallies = lock(&self.0);
        let tally = tallies.entry(source.to_owned()).or_default();
        tally.refused += 1;
        tally.last_request_ms = Some(at_ms);
        if tally.recent.len() == REMEMBERED {
            tally.recent.pop_front();
        }
        tally.recent.push_back(Refusal {
            at_ms,
            code: error.code,
            message: message.chars().take(MESSAGE_CHARS).collect(),
        });
    }

    pub fn tally(&self, source: &str) -> Tally {
        lock(&self.0).get(source).cloned().unwrap_or_default()
    }
}
