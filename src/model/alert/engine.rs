//! Price-alert evaluation: a state machine over `AlertPersistenceSnapshot`, free of
//! storage, threads and clocks (callers pass `now_ms`) so every rule is testable.
//!
//! An alert fires when the price *crosses* its target, not when it merely sits past it:
//! an above/below (or percent) alert waits for its own side, while a crossing alert fires
//! whichever way the price goes through the level. After firing, an every-time alert
//! re-arms: an above/below alert once the price has gone back across, while a crossing alert
//! is ready again on the next quote whatever the price, so a rebound through the level fires
//! at once. A once alert is spent. A quote is judged
//! once per alert (by fingerprint), so a poll that returns the same candle twice is not
//! two chances to fire.

use crate::model::alert::AlertCondition;
use crate::model::alert::{
    AlertAsset, AlertCommandRejection, AlertDeliveryRecord, AlertEventOrigin, AlertFrequency,
    AlertId, AlertNotificationSettings, AlertPersistenceSnapshot, AlertPrecondition,
    AlertRejectReason, AlertRuntimeCommand, AlertRuntimeCommandPayload, AlertRuntimeHealth,
    AlertState, AlertTriggerEvent, MarketQuote, PriceAlert, PriceUnit,
};
use crate::model::watchlist::new_id;
use crate::model::watchlist::quote::maximum_price_age_secs;
use degenview_market_core::DataSource;
use degenview_market_core::market::quote::OwnReading;
use std::collections::{BTreeSet, HashMap, HashSet};

/// The most processed command ids remembered, to ignore a replay.
const PROCESSED_COMMAND_LIMIT: usize = 1_000;
/// The most rejected commands remembered, so a sender can still learn why one did nothing.
const REJECTED_COMMAND_LIMIT: usize = 200;

pub struct AlertEngine {
    snapshot: AlertPersistenceSnapshot,
    /// Active alerts by asset key.
    index: HashMap<String, BTreeSet<AlertId>>,
    /// Alerts that stay defined here but are not evaluated on this Mac (synced from another Mac
    /// and not switched on here), so one alert never notifies from two Macs.
    muted: HashSet<AlertId>,
}

impl AlertEngine {
    pub fn new(snapshot: Option<AlertPersistenceSnapshot>) -> Self {
        let mut engine = Self {
            snapshot: snapshot.unwrap_or_default(),
            index: HashMap::new(),
            muted: HashSet::new(),
        };
        engine.rebuild_index();
        engine
    }

    pub fn snapshot(&self) -> &AlertPersistenceSnapshot {
        &self.snapshot
    }

    /// Every store write bumps the revision, so a reader can tell it is looking at news.
    fn touch(&mut self) {
        self.snapshot.revision = self.snapshot.revision.wrapping_add(1);
    }

    /// Whether this Mac judges the alert against quotes.
    pub fn evaluates(&self, alert: &PriceAlert) -> bool {
        alert.state == AlertState::Active && !self.muted.contains(&alert.id)
    }

    /// Sets the alerts this Mac must not evaluate. An alert that was muted and no longer is
    /// starts afresh: its next quote only says which side the price is on, so switching an alert
    /// on can never fire from a stale comparison. Returns whether anything changed.
    pub fn set_muted(&mut self, muted: HashSet<AlertId>) -> bool {
        if muted == self.muted {
            return false;
        }
        for alert in &mut self.snapshot.alerts {
            if self.muted.contains(&alert.id) && !muted.contains(&alert.id) {
                alert.previous_value = None;
                alert.previous_at_ms = None;
                alert.previous_own.clear();
                alert.last_fingerprint = None;
            }
        }
        self.muted = muted;
        self.rebuild_index();
        self.touch();
        true
    }

    fn rebuild_index(&mut self) {
        self.index.clear();
        for alert in &self.snapshot.alerts {
            if alert.state == AlertState::Active && !self.muted.contains(&alert.id) {
                self.index
                    .entry(alert.asset.key())
                    .or_default()
                    .insert(alert.id);
            }
        }
    }

    pub fn replace_health(&mut self, health: AlertRuntimeHealth) {
        self.snapshot.health = health;
        self.touch();
    }

    pub fn mark_delivery(&mut self, event_id: u64, record: AlertDeliveryRecord) {
        if let Some(event) = self
            .snapshot
            .history
            .iter_mut()
            .find(|event| event.id == event_id)
        {
            event.delivery = record;
            self.touch();
        }
    }

    // MARK: Commands

    /// Applies a UI request exactly once; a command id seen before is ignored.
    pub fn apply(&mut self, command: &AlertRuntimeCommand, now_ms: i64) {
        if self.snapshot.processed_command_ids.contains(&command.id) {
            return;
        }
        if let Some(reason) = self.broken_precondition(command) {
            // Nothing is applied, but the command is consumed and the reason is kept so the
            // sender (the MCP server) can report a conflict instead of guessing from a snapshot.
            let rejected = &mut self.snapshot.rejected_commands;
            rejected.push(AlertCommandRejection {
                command_id: command.id,
                reason,
            });
            if rejected.len() > REJECTED_COMMAND_LIMIT {
                let excess = rejected.len() - REJECTED_COMMAND_LIMIT;
                rejected.drain(..excess);
            }
        } else {
            self.apply_payload(&command.payload, now_ms);
        }
        let ids = &mut self.snapshot.processed_command_ids;
        ids.push(command.id);
        if ids.len() > PROCESSED_COMMAND_LIMIT {
            let excess = ids.len() - PROCESSED_COMMAND_LIMIT;
            ids.drain(..excess);
        }
        self.touch();
    }

    fn apply_payload(&mut self, payload: &AlertRuntimeCommandPayload, now_ms: i64) {
        match payload {
            AlertRuntimeCommandPayload::Save { alert, baseline } => {
                self.save_alert((**alert).clone(), *baseline, now_ms);
            }
            AlertRuntimeCommandPayload::SetState {
                id,
                state,
                baseline,
            } => self.set_state(*id, *state, *baseline, now_ms),
            AlertRuntimeCommandPayload::Delete(id) => self.delete(*id),
            AlertRuntimeCommandPayload::ClearHistory => self.clear_history(),
            AlertRuntimeCommandPayload::UpdateSettings(settings) => {
                self.update_settings(settings.clone());
            }
            AlertRuntimeCommandPayload::RequestNotificationAuthorization => {}
        }
    }

    /// Why `command` must not be applied to the alerts as they are now, if it must not.
    fn broken_precondition(&self, command: &AlertRuntimeCommand) -> Option<AlertRejectReason> {
        let precondition = command.precondition.as_ref()?;
        let AlertRuntimeCommandPayload::Save { alert, .. } = &command.payload else {
            return None;
        };
        let current = self.snapshot.alerts.iter().find(|a| a.id == alert.id);
        match precondition {
            AlertPrecondition::Create { max_alerts } => {
                if current.is_some() || self.find_identical(alert).is_some() {
                    Some(AlertRejectReason::Duplicate)
                } else if self.snapshot.alerts.len() >= *max_alerts {
                    Some(AlertRejectReason::LimitReached)
                } else {
                    None
                }
            }
            AlertPrecondition::Unchanged(planned) => match current {
                None => Some(AlertRejectReason::Missing),
                Some(current) if !current.same_definition(planned) => {
                    Some(AlertRejectReason::Changed)
                }
                // Another edit may since have made some other alert identical to this result.
                Some(_) if self.find_identical(alert).is_some() => {
                    Some(AlertRejectReason::Duplicate)
                }
                Some(_) => None,
            },
        }
    }

    /// Whether `id` was rejected (not applied), and why. `None` if it was applied or is unknown.
    pub fn rejection(&self, id: u64) -> Option<AlertRejectReason> {
        self.snapshot
            .rejected_commands
            .iter()
            .find(|rejection| rejection.command_id == id)
            .map(|rejection| rejection.reason)
    }

    /// Assets with an active alert, once each, for the quote layer to poll.
    pub fn active_assets(&self) -> Vec<AlertAsset> {
        let mut seen = HashSet::new();
        self.snapshot
            .alerts
            .iter()
            .filter(|alert| self.evaluates(alert))
            .filter(|alert| seen.insert(alert.asset.key()))
            .map(|alert| alert.asset.clone())
            .collect()
    }

    pub fn save_alert(&mut self, mut alert: PriceAlert, baseline: Option<f64>, now_ms: i64) {
        alert.updated_at_ms = now_ms;
        alert.previous_value = baseline;
        alert.previous_at_ms = None;
        alert.previous_own.clear();
        alert.last_fingerprint = None;
        if matches!(alert.condition, AlertCondition::Unsupported { .. }) {
            alert.state = AlertState::Unsupported;
            alert.armed = false;
        } else if let Some(armed) =
            baseline.and_then(|baseline| alert.condition.is_armed_at(baseline))
        {
            alert.armed = armed;
        }
        match self
            .snapshot
            .alerts
            .iter_mut()
            .find(|existing| existing.id == alert.id)
        {
            Some(existing) => *existing = alert,
            None => self.snapshot.alerts.push(alert),
        }
        self.rebuild_index();
        self.touch();
    }

    pub fn set_state(
        &mut self,
        id: AlertId,
        state: AlertState,
        baseline: Option<f64>,
        now_ms: i64,
    ) {
        let Some(alert) = self.snapshot.alerts.iter_mut().find(|alert| alert.id == id) else {
            return;
        };
        alert.state = state;
        alert.updated_at_ms = now_ms;
        if state == AlertState::Active {
            // Resuming judges the price afresh: the next quote must cross from where it is now.
            alert.previous_value = baseline;
            alert.previous_at_ms = None;
            alert.previous_own.clear();
            if let Some(armed) = baseline.and_then(|baseline| alert.condition.is_armed_at(baseline))
            {
                alert.armed = armed;
            }
        }
        self.rebuild_index();
        self.touch();
    }

    pub fn delete(&mut self, id: AlertId) {
        self.snapshot.alerts.retain(|alert| alert.id != id);
        self.rebuild_index();
        self.touch();
    }

    pub fn clear_history(&mut self) {
        self.snapshot.history.clear();
        self.touch();
    }

    pub fn update_settings(&mut self, settings: AlertNotificationSettings) {
        self.snapshot.settings = settings;
        self.touch();
    }

    /// An alert of the same asset, condition, unit and frequency as `candidate`, so a caller
    /// can hand it back instead of adding a duplicate.
    pub fn find_identical(&self, candidate: &PriceAlert) -> Option<&PriceAlert> {
        self.snapshot.alerts.iter().find(|alert| {
            alert.id != candidate.id
                && alert.asset.key() == candidate.asset.key()
                && alert.condition == candidate.condition
                && alert.unit == candidate.unit
                && alert.frequency == candidate.frequency
        })
    }

    // MARK: Evaluation

    /// Judges one quote against every active alert on its asset. `converted_price` and
    /// `unit` carry a quote already converted into an alert's unit; alerts in a different unit
    /// are skipped.
    pub fn process(
        &mut self,
        quote: &MarketQuote,
        converted_price: Option<f64>,
        unit: Option<PriceUnit>,
    ) -> Vec<AlertTriggerEvent> {
        if !quote.is_fresh() {
            return Vec::new();
        }
        let Some(ids) = self.index.get(&quote.asset.key()).cloned() else {
            return Vec::new();
        };
        let mut events = Vec::new();
        for id in ids {
            let Some(position) = self
                .snapshot
                .alerts
                .iter()
                .position(|alert| alert.id == id && self.evaluates(alert))
            else {
                continue;
            };
            let mut alert = self.snapshot.alerts[position].clone();
            if unit.is_some_and(|unit| alert.unit != unit) {
                continue;
            }
            if alert.last_fingerprint.as_deref() == Some(quote.fingerprint.as_str()) {
                continue;
            }
            let current = converted_price.unwrap_or(quote.price);
            let Some(target) = alert.condition.target() else {
                continue;
            };
            // The user's own series can be corrected: a quote no newer than the one judged that
            // says something else restates it. That is a new starting point, not a move. A
            // formula's quote is as new as its markets, so it says which of the user's values
            // it was made from.
            let restated = (quote.asset.source() == DataSource::Custom
                && alert
                    .previous_at_ms
                    .is_some_and(|at| quote.source_timestamp_ms <= at))
                || rewritten(&alert.previous_own, quote);
            match alert.previous_value.filter(|_| !restated) {
                Some(previous) => {
                    // The condition decides what a crossing is; a crossing alert is ready
                    // again as soon as it fires, so either way through counts as a new one.
                    let crossed = alert.condition.crossed(previous, current);
                    let opposite = alert.condition.crossing()
                        || if alert.condition.crosses_above() {
                            current < target
                        } else {
                            current > target
                        };
                    if !alert.armed && opposite {
                        alert.armed = true;
                    }
                    if alert.armed && crossed {
                        let event = AlertTriggerEvent {
                            id: new_id(),
                            alert_id: alert.id,
                            asset: alert.asset.clone(),
                            observed_value: current,
                            target,
                            unit: alert.unit,
                            timestamp_ms: quote.received_at_ms,
                            quote_fingerprint: quote.fingerprint.clone(),
                            origin: AlertEventOrigin::Live,
                            delivery: AlertDeliveryRecord::default(),
                            candle: quote.candle.clone(),
                            sound: alert
                                .sound_choice
                                .filter(|_| self.snapshot.settings.sound_enabled),
                        };
                        self.snapshot.history.push(event.clone());
                        events.push(event);
                        if alert.frequency == AlertFrequency::Once {
                            alert.state = AlertState::Triggered;
                        }
                        // A crossing has no side to wait on, so `armed` is meaningless for it and
                        // must not be recorded as false: a fired every-time crossing is ready
                        // again on the very next quote. An above/below alert does disarm and waits
                        // to go back across.
                        alert.armed = alert.condition.crossing();
                    }
                }
                // The first quote, and a correction, only say which side the price is on.
                None => alert.armed = alert.condition.is_armed_at(current).unwrap_or(false),
            }
            alert.previous_value = Some(current);
            alert.previous_at_ms = Some(quote.source_timestamp_ms);
            alert.previous_own.clone_from(&quote.own);
            alert.last_fingerprint = Some(quote.fingerprint.clone());
            self.snapshot.alerts[position] = alert;
        }
        if !events.is_empty() {
            self.rebuild_index();
        }
        self.touch();
        events
    }
}

/// Whether the user's data in `quote` differs from what was `judged` by anything but a value
/// just published: an import of the past or a correction, which move a formula without any market
/// having moved.
fn rewritten(judged: &[OwnReading], quote: &MarketQuote) -> bool {
    quote.own.iter().any(|now| {
        let Some(before) = judged.iter().find(|before| before.series == now.series) else {
            return false;
        };
        let current_secs = maximum_price_age_secs((&now.series, DataSource::Custom));
        let published = now.known_ms > before.known_ms
            && quote.received_at_ms.saturating_sub(now.known_ms)
                <= current_secs.saturating_mul(1_000);
        before != now && !published
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::alert::AlertCondition;
    use crate::model::alert::AlertCurrency;
    use degenview_market_core::{DataSource, InstrumentId};

    const T0: i64 = 1_700_000_000_000;

    fn asset(symbol: &str) -> AlertAsset {
        AlertAsset::new(
            InstrumentId::new(DataSource::Binance, symbol),
            symbol,
            symbol,
        )
    }

    fn quote(symbol: &str, price: f64, at: i64, fingerprint: &str) -> MarketQuote {
        MarketQuote {
            asset: asset(symbol),
            price,
            unit: PriceUnit::Quote,
            source_timestamp_ms: at,
            received_at_ms: at,
            maximum_age_secs: 60.0,
            fingerprint: fingerprint.to_owned(),
            candle: None,
            own: Vec::new(),
        }
    }

    fn engine_with(condition: AlertCondition, frequency: AlertFrequency) -> (AlertEngine, AlertId) {
        let mut alert = PriceAlert::new(asset("BTCUSDT"), condition, T0);
        alert.frequency = frequency;
        let id = alert.id;
        let mut engine = AlertEngine::new(None);
        engine.save_alert(alert, None, T0);
        (engine, id)
    }

    fn feed(engine: &mut AlertEngine, prices: &[f64]) -> Vec<usize> {
        // Indexes of the quotes that fired.
        prices
            .iter()
            .enumerate()
            .filter_map(|(index, price)| {
                let at = T0 + index as i64 * 1_000;
                let events = engine.process(
                    &quote("BTCUSDT", *price, at, &format!("q{index}")),
                    None,
                    None,
                );
                (!events.is_empty()).then_some(index)
            })
            .collect()
    }

    #[test]
    fn crossing_above_fires_once_and_spends_a_once_alert() {
        let (mut engine, id) = engine_with(
            AlertCondition::CrossesAbove { target: 100.0 },
            AlertFrequency::Once,
        );
        assert_eq!(
            feed(&mut engine, &[90.0, 95.0, 101.0, 102.0, 90.0, 105.0]),
            vec![2]
        );
        let alert = &engine.snapshot().alerts[0];
        assert_eq!(alert.id, id);
        assert_eq!(alert.state, AlertState::Triggered);
        assert!(!alert.armed);
        assert_eq!(engine.snapshot().history.len(), 1);
        let event = &engine.snapshot().history[0];
        assert_eq!((event.observed_value, event.target), (101.0, 100.0));
        assert_eq!(event.origin, AlertEventOrigin::Live);
        assert!(
            engine.active_assets().is_empty(),
            "a spent alert is no longer polled"
        );
    }

    /// The sound a trigger plays is fixed when it fires: the alert's own choice, unless the master
    /// switch is off then. Changing either afterwards does not change the trigger.
    #[test]
    fn a_trigger_records_the_sound_decided_when_it_fired() {
        use crate::model::alert::{AlertSound, AlertSoundChoice, AlertSoundRepeat};
        let bell = AlertSoundChoice {
            sound: AlertSound::Bell,
            repeat: AlertSoundRepeat::Twice,
        };
        let fire = |sound: Option<AlertSoundChoice>, master: bool| {
            let mut alert = PriceAlert::new(
                asset("BTCUSDT"),
                AlertCondition::CrossesAbove { target: 100.0 },
                T0,
            );
            alert.sound_choice = sound;
            let mut engine = AlertEngine::new(None);
            engine.update_settings(AlertNotificationSettings {
                sound_enabled: master,
                ..Default::default()
            });
            engine.save_alert(alert, Some(90.0), T0);
            let events = engine.process(&quote("BTCUSDT", 101.0, T0 + 1_000, "q"), None, None);
            assert_eq!(events.len(), 1);
            (engine, events[0].sound)
        };
        assert_eq!(fire(Some(bell), true).1, Some(bell));
        assert_eq!(
            fire(None, true).1,
            None,
            "an alert with no sound plays none"
        );
        assert_eq!(
            fire(Some(bell), false).1,
            None,
            "the master switch is the master"
        );

        let (mut engine, sound) = fire(Some(bell), true);
        assert_eq!(sound, Some(bell));
        engine.update_settings(AlertNotificationSettings {
            sound_enabled: false,
            ..Default::default()
        });
        assert_eq!(
            engine.snapshot().history[0].sound,
            Some(bell),
            "a switch flipped later does not rewrite what already fired"
        );
    }

    #[test]
    fn the_first_quote_only_establishes_the_side() {
        // Already above the target on the first quote: not a crossing.
        let (mut engine, _) = engine_with(
            AlertCondition::CrossesAbove { target: 100.0 },
            AlertFrequency::Once,
        );
        assert_eq!(feed(&mut engine, &[150.0, 160.0]), Vec::<usize>::new());
        assert!(!engine.snapshot().alerts[0].armed);
        // It re-arms once the price drops back below, then fires on the next cross.
        assert_eq!(feed(&mut engine, &[90.0]), Vec::<usize>::new());
        assert!(engine.snapshot().alerts[0].armed);
    }

    #[test]
    fn crossing_below_mirrors_crossing_above() {
        let (mut engine, _) = engine_with(
            AlertCondition::CrossesBelow { target: 100.0 },
            AlertFrequency::Once,
        );
        assert_eq!(feed(&mut engine, &[110.0, 105.0, 99.0]), vec![2]);
        // Touching the target exactly counts as crossed.
        let (mut engine, _) = engine_with(
            AlertCondition::CrossesBelow { target: 100.0 },
            AlertFrequency::Once,
        );
        assert_eq!(feed(&mut engine, &[110.0, 100.0]), vec![1]);
    }

    #[test]
    fn every_time_rearms_only_after_going_back_across() {
        let (mut engine, _) = engine_with(
            AlertCondition::CrossesAbove { target: 100.0 },
            AlertFrequency::EveryTime,
        );
        let fired = feed(
            &mut engine,
            &[90.0, 101.0, 105.0, 110.0, 95.0, 101.0, 102.0, 99.0, 100.0],
        );
        assert_eq!(
            fired,
            vec![1, 5, 8],
            "fires on each fresh crossing, never while it stays above"
        );
        assert_eq!(engine.snapshot().alerts[0].state, AlertState::Active);
        assert_eq!(engine.snapshot().history.len(), 3);
    }

    #[test]
    fn a_crossing_alert_fires_each_way_through_the_level() {
        let (mut engine, _) = engine_with(
            AlertCondition::Crosses { target: 100.0 },
            AlertFrequency::EveryTime,
        );
        assert_eq!(
            feed(&mut engine, &[90.0, 101.0, 103.0, 99.0, 97.0, 101.0]),
            vec![1, 3, 5],
            "once per straddle, up or down, never twice for one pass"
        );
        assert_eq!(engine.snapshot().alerts[0].state, AlertState::Active);
        assert!(
            engine.snapshot().alerts[0].armed,
            "a fired every-time crossing stays armed: there is no side to wait on"
        );
        assert_eq!(engine.snapshot().history.len(), 3);
    }

    #[test]
    fn a_crossing_alert_is_ready_on_the_next_quote_so_a_rebound_fires_at_once() {
        let (mut engine, _) = engine_with(
            AlertCondition::Crosses { target: 100.0 },
            AlertFrequency::EveryTime,
        );
        // Down through 100, up through it again on the very next quote: both are crossings.
        assert_eq!(feed(&mut engine, &[110.0, 99.0, 100.0]), vec![1, 2]);
        assert_eq!(engine.snapshot().history.len(), 2);
        assert_eq!(engine.snapshot().alerts[0].state, AlertState::Active);
    }

    #[test]
    fn a_crossing_alert_made_above_the_level_fires_on_the_first_drop() {
        // The first quote only says where the price is; the alert is ready from then on.
        let (mut engine, _) = engine_with(
            AlertCondition::Crosses { target: 100.0 },
            AlertFrequency::Once,
        );
        assert_eq!(feed(&mut engine, &[150.0, 160.0, 99.0]), vec![2]);
        assert_eq!(engine.snapshot().alerts[0].state, AlertState::Triggered);
        assert!(
            engine.snapshot().alerts[0].armed,
            "a crossing has no side to wait on, fired or not"
        );
    }

    #[test]
    fn a_crossing_alert_counts_touching_the_level_either_way() {
        for prices in [[90.0, 100.0], [110.0, 100.0]] {
            let (mut engine, _) = engine_with(
                AlertCondition::Crosses { target: 100.0 },
                AlertFrequency::Once,
            );
            assert_eq!(feed(&mut engine, &prices), vec![1], "{prices:?}");
        }
    }

    #[test]
    fn a_crossing_alert_switched_back_on_judges_the_price_afresh() {
        let (mut engine, id) = engine_with(
            AlertCondition::Crosses { target: 100.0 },
            AlertFrequency::Once,
        );
        assert_eq!(feed(&mut engine, &[90.0, 101.0]), vec![1]);
        engine.set_state(id, AlertState::Active, Some(120.0), T0 + 3);
        assert!(engine.snapshot().alerts[0].armed);
        assert_eq!(
            feed(&mut engine, &[99.0]),
            vec![0],
            "a crossing alert need not go back over first"
        );
    }

    #[test]
    fn percent_conditions_fire_at_their_derived_target() {
        let (mut engine, _) =
            engine_with(AlertCondition::rises_by(50.0, 100.0), AlertFrequency::Once);
        assert_eq!(feed(&mut engine, &[100.0, 140.0, 150.0]), vec![2]);
        let (mut engine, _) =
            engine_with(AlertCondition::falls_by(50.0, 100.0), AlertFrequency::Once);
        assert_eq!(feed(&mut engine, &[100.0, 60.0, 50.0]), vec![2]);
    }

    #[test]
    fn stale_quotes_wrong_assets_and_repeated_fingerprints_are_ignored() {
        let (mut engine, _) = engine_with(
            AlertCondition::CrossesAbove { target: 100.0 },
            AlertFrequency::EveryTime,
        );
        engine.process(&quote("BTCUSDT", 90.0, T0, "a"), None, None);

        let mut stale = quote("BTCUSDT", 101.0, T0 + 1_000, "b");
        stale.received_at_ms = T0 + 120_000; // 119 s old against a 60 s window
        assert!(engine.process(&stale, None, None).is_empty());

        assert!(
            engine
                .process(&quote("ETHUSDT", 101.0, T0 + 2_000, "c"), None, None)
                .is_empty()
        );

        let first = engine.process(&quote("BTCUSDT", 101.0, T0 + 3_000, "d"), None, None);
        assert_eq!(first.len(), 1);
        // The very same candle again (a poll that returned it twice) is not a second chance...
        assert!(
            engine
                .process(&quote("BTCUSDT", 101.0, T0 + 3_500, "d"), None, None)
                .is_empty()
        );
        // ...but a dip and a fresh candle across the target is.
        engine.process(&quote("BTCUSDT", 90.0, T0 + 4_000, "e"), None, None);
        let again = engine.process(&quote("BTCUSDT", 101.0, T0 + 5_000, "e2"), None, None);
        assert_eq!(again.len(), 1);
    }

    #[test]
    fn alerts_in_another_currency_wait_for_a_matching_conversion() {
        let mut alert = PriceAlert::new(
            asset("BTCUSDT"),
            AlertCondition::CrossesAbove { target: 100.0 },
            T0,
        );
        alert.unit = PriceUnit::Converted(AlertCurrency::Eur);
        let mut engine = AlertEngine::new(None);
        engine.save_alert(alert, Some(90.0), T0);
        // A USD-converted quote is not for this alert.
        assert!(
            engine
                .process(
                    &quote("BTCUSDT", 105.0, T0, "x"),
                    Some(105.0),
                    Some(PriceUnit::Quote)
                )
                .is_empty()
        );
        // The EUR conversion is, and it is the converted figure that is compared.
        let events = engine.process(
            &quote("BTCUSDT", 500.0, T0 + 1_000, "x2"),
            Some(101.0),
            Some(PriceUnit::Converted(AlertCurrency::Eur)),
        );
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].observed_value, 101.0);
        assert_eq!(events[0].unit, PriceUnit::Converted(AlertCurrency::Eur));
    }

    #[test]
    fn saving_with_a_baseline_arms_by_side_and_resets_history_of_quotes() {
        let mut engine = AlertEngine::new(None);
        let mut alert = PriceAlert::new(
            asset("BTCUSDT"),
            AlertCondition::CrossesAbove { target: 100.0 },
            T0,
        );
        alert.last_fingerprint = Some("old".into());
        alert.armed = true;
        let id = alert.id;
        engine.save_alert(alert.clone(), Some(120.0), T0 + 5);
        let saved = &engine.snapshot().alerts[0];
        assert!(!saved.armed, "already above: has to dip first");
        assert_eq!(saved.previous_value, Some(120.0));
        assert_eq!(saved.last_fingerprint, None);
        assert_eq!(saved.updated_at_ms, T0 + 5);

        // Re-saving the same id replaces rather than duplicates.
        engine.save_alert(alert, Some(80.0), T0 + 9);
        assert_eq!(engine.snapshot().alerts.len(), 1);
        assert_eq!(engine.snapshot().alerts[0].id, id);
        assert!(engine.snapshot().alerts[0].armed);
    }

    #[test]
    fn unsupported_conditions_are_parked() {
        let mut engine = AlertEngine::new(None);
        let alert = PriceAlert::new(
            asset("BTCUSDT"),
            AlertCondition::Unsupported { tag: "x".into() },
            T0,
        );
        engine.save_alert(alert, Some(1.0), T0);
        let saved = &engine.snapshot().alerts[0];
        assert_eq!(saved.state, AlertState::Unsupported);
        assert!(!saved.armed);
        assert!(engine.active_assets().is_empty());
        assert!(
            engine
                .process(&quote("BTCUSDT", 1.0, T0, "f"), None, None)
                .is_empty()
        );
    }

    #[test]
    fn pausing_stops_evaluation_and_resuming_rebaselines() {
        let (mut engine, id) = engine_with(
            AlertCondition::CrossesAbove { target: 100.0 },
            AlertFrequency::Once,
        );
        feed(&mut engine, &[90.0]);
        engine.set_state(id, AlertState::Paused, None, T0 + 1);
        assert!(engine.active_assets().is_empty());
        assert!(
            engine
                .process(&quote("BTCUSDT", 120.0, T0 + 2_000, "p"), None, None)
                .is_empty()
        );
        // Resumed while the price is already above: no instant trigger, wait for a dip.
        engine.set_state(id, AlertState::Active, Some(120.0), T0 + 3);
        assert!(!engine.snapshot().alerts[0].armed);
        assert_eq!(engine.active_assets().len(), 1);
        assert!(
            engine
                .process(&quote("BTCUSDT", 121.0, T0 + 4_000, "p2"), None, None)
                .is_empty()
        );
        engine.set_state(999, AlertState::Active, None, T0);
    }

    #[test]
    fn commands_apply_exactly_once_and_remember_a_bounded_window() {
        let mut engine = AlertEngine::new(None);
        let alert = PriceAlert::new(
            asset("BTCUSDT"),
            AlertCondition::CrossesAbove { target: 1.0 },
            T0,
        );
        let id = alert.id;
        let save = AlertRuntimeCommand::new(
            AlertRuntimeCommandPayload::Save {
                alert: Box::new(alert),
                baseline: None,
            },
            T0,
        );
        engine.apply(&save, T0);
        engine.apply(&save, T0);
        assert_eq!(engine.snapshot().alerts.len(), 1);

        let delete = AlertRuntimeCommand::new(AlertRuntimeCommandPayload::Delete(id), T0);
        engine.apply(&delete, T0);
        assert!(engine.snapshot().alerts.is_empty());
        engine.apply(&delete, T0);

        let settings = AlertNotificationSettings {
            sound_enabled: false,
            ..Default::default()
        };
        engine.apply(
            &AlertRuntimeCommand::new(
                AlertRuntimeCommandPayload::UpdateSettings(settings.clone()),
                T0,
            ),
            T0,
        );
        assert_eq!(engine.snapshot().settings, settings);

        for _ in 0..1_100 {
            engine.apply(
                &AlertRuntimeCommand::new(AlertRuntimeCommandPayload::ClearHistory, T0),
                T0,
            );
        }
        assert_eq!(
            engine.snapshot().processed_command_ids.len(),
            PROCESSED_COMMAND_LIMIT
        );
    }

    fn save_command(
        alert: &PriceAlert,
        precondition: Option<AlertPrecondition>,
    ) -> AlertRuntimeCommand {
        let command = AlertRuntimeCommand::new(
            AlertRuntimeCommandPayload::Save {
                alert: Box::new(alert.clone()),
                baseline: None,
            },
            T0,
        );
        match precondition {
            Some(precondition) => command.with_precondition(precondition),
            None => command,
        }
    }

    fn new_alert(target: f64) -> PriceAlert {
        PriceAlert::new(
            asset("BTCUSDT"),
            AlertCondition::CrossesAbove { target },
            T0,
        )
    }

    #[test]
    fn two_creates_planned_from_the_same_snapshot_make_one_alert() {
        let mut engine = AlertEngine::new(None);
        // Both requests saw no duplicate; each minted its own id.
        let first = save_command(
            &new_alert(5.0),
            Some(AlertPrecondition::Create { max_alerts: 500 }),
        );
        let second = save_command(
            &new_alert(5.0),
            Some(AlertPrecondition::Create { max_alerts: 500 }),
        );
        engine.apply(&first, T0);
        engine.apply(&second, T0);
        assert_eq!(engine.snapshot().alerts.len(), 1);
        assert_eq!(engine.rejection(first.id), None);
        assert_eq!(
            engine.rejection(second.id),
            Some(AlertRejectReason::Duplicate)
        );
        // The rejected command is consumed: a replay does nothing and is not recorded twice.
        engine.apply(&second, T0);
        assert_eq!(engine.snapshot().rejected_commands.len(), 1);
    }

    #[test]
    fn a_burst_of_creates_cannot_pass_the_cap() {
        let mut engine = AlertEngine::new(None);
        let commands: Vec<_> = (1..=5)
            .map(|n| {
                save_command(
                    &new_alert(f64::from(n)),
                    Some(AlertPrecondition::Create { max_alerts: 3 }),
                )
            })
            .collect();
        for command in &commands {
            engine.apply(command, T0);
        }
        assert_eq!(engine.snapshot().alerts.len(), 3);
        assert_eq!(
            engine.rejection(commands[3].id),
            Some(AlertRejectReason::LimitReached)
        );
        assert_eq!(
            engine.rejection(commands[4].id),
            Some(AlertRejectReason::LimitReached)
        );
    }

    #[test]
    fn a_second_edit_planned_from_the_same_alert_is_rejected_not_merged_over_the_first() {
        let mut engine = AlertEngine::new(None);
        let original = new_alert(5.0);
        engine.apply(&save_command(&original, None), T0);
        // Edit one changes the note; edit two (planned from the same alert) the frequency.
        let mut with_note = original.clone();
        with_note.note = "first".into();
        let mut with_frequency = original.clone();
        with_frequency.frequency = AlertFrequency::EveryTime;
        let planned = AlertPrecondition::Unchanged(Box::new(original.clone()));
        let one = save_command(&with_note, Some(planned.clone()));
        let two = save_command(&with_frequency, Some(planned));
        engine.apply(&one, T0);
        engine.apply(&two, T0);
        let stored = &engine.snapshot().alerts[0];
        assert_eq!(stored.note, "first", "the first edit survives");
        assert_eq!(
            stored.frequency,
            AlertFrequency::Once,
            "the stale full object did not land"
        );
        assert_eq!(engine.rejection(two.id), Some(AlertRejectReason::Changed));
    }

    #[test]
    fn an_edit_planned_before_a_delete_cannot_bring_the_alert_back() {
        let mut engine = AlertEngine::new(None);
        let original = new_alert(5.0);
        engine.apply(&save_command(&original, None), T0);
        let mut edited = original.clone();
        edited.note = "late".into();
        let edit = save_command(
            &edited,
            Some(AlertPrecondition::Unchanged(Box::new(original.clone()))),
        );
        engine.apply(
            &AlertRuntimeCommand::new(AlertRuntimeCommandPayload::Delete(original.id), T0),
            T0,
        );
        engine.apply(&edit, T0);
        assert!(engine.snapshot().alerts.is_empty());
        assert_eq!(engine.rejection(edit.id), Some(AlertRejectReason::Missing));
    }

    #[test]
    fn a_delete_after_an_edit_still_deletes_and_runtime_movement_does_not_reject_an_edit() {
        let mut engine = AlertEngine::new(None);
        let original = new_alert(5.0);
        engine.apply(&save_command(&original, None), T0);
        // The runtime moves its own fields (previous price, armed) between plan and apply.
        let mut moved = engine.snapshot().alerts[0].clone();
        moved.previous_value = Some(4.0);
        moved.armed = false;
        moved.updated_at_ms += 99;
        engine.save_alert(moved, Some(4.0), T0 + 99);
        let mut edited = original.clone();
        edited.note = "ok".into();
        let edit = save_command(
            &edited,
            Some(AlertPrecondition::Unchanged(Box::new(original.clone()))),
        );
        engine.apply(&edit, T0 + 100);
        assert_eq!(engine.snapshot().alerts[0].note, "ok");
        assert_eq!(engine.rejection(edit.id), None);
        engine.apply(
            &AlertRuntimeCommand::new(AlertRuntimeCommandPayload::Delete(original.id), T0),
            T0,
        );
        assert!(engine.snapshot().alerts.is_empty());
    }

    #[test]
    fn an_edit_that_would_duplicate_another_alert_is_rejected() {
        let mut engine = AlertEngine::new(None);
        let a = new_alert(5.0);
        let b = new_alert(6.0);
        engine.apply(&save_command(&a, None), T0);
        engine.apply(&save_command(&b, None), T0);
        // b is edited to a's target; meanwhile it is still as planned.
        let mut edited = b.clone();
        edited.condition = AlertCondition::CrossesAbove { target: 5.0 };
        let edit = save_command(
            &edited,
            Some(AlertPrecondition::Unchanged(Box::new(b.clone()))),
        );
        engine.apply(&edit, T0);
        assert_eq!(
            engine.rejection(edit.id),
            Some(AlertRejectReason::Duplicate)
        );
    }

    #[test]
    fn a_command_with_no_precondition_applies_as_before_and_old_rows_still_decode() {
        let mut engine = AlertEngine::new(None);
        let alert = new_alert(5.0);
        engine.apply(&save_command(&alert, None), T0);
        assert_eq!(engine.snapshot().alerts.len(), 1);
        // A queued row written before `precondition` existed carried `expected_revision`.
        let command = save_command(&alert, None);
        let mut json = serde_json::to_value(&command).unwrap();
        let object = json.as_object_mut().unwrap();
        object.remove("precondition");
        object.insert("expected_revision".into(), serde_json::Value::Null);
        let decoded: AlertRuntimeCommand = serde_json::from_value(json).unwrap();
        assert_eq!(decoded.precondition, None);
    }

    #[test]
    fn every_write_bumps_the_revision() {
        let mut engine = AlertEngine::new(None);
        assert_eq!(engine.snapshot().revision, 0);
        engine.update_settings(AlertNotificationSettings::default());
        engine.clear_history();
        assert_eq!(engine.snapshot().revision, 2);
    }

    #[test]
    fn identical_alerts_are_detected_but_not_against_themselves() {
        let mut engine = AlertEngine::new(None);
        let alert = PriceAlert::new(
            asset("BTCUSDT"),
            AlertCondition::CrossesAbove { target: 100.0 },
            T0,
        );
        engine.save_alert(alert.clone(), None, T0);
        assert!(!engine.find_identical(&alert).is_some());
        let twin = PriceAlert::new(
            asset("BTCUSDT"),
            AlertCondition::CrossesAbove { target: 100.0 },
            T0,
        );
        assert!(engine.find_identical(&twin).is_some());
        let different = PriceAlert::new(
            asset("BTCUSDT"),
            AlertCondition::CrossesAbove { target: 101.0 },
            T0,
        );
        assert!(!engine.find_identical(&different).is_some());
    }

    #[test]
    fn delivery_and_health_updates_land_on_the_right_rows() {
        let (mut engine, _) = engine_with(
            AlertCondition::CrossesAbove { target: 100.0 },
            AlertFrequency::Once,
        );
        feed(&mut engine, &[90.0, 101.0]);
        let event_id = engine.snapshot().history[0].id;
        let delivered = AlertDeliveryRecord {
            state: crate::model::alert::AlertDeliveryState::Delivered,
            attempt_count: 1,
            ..Default::default()
        };
        engine.mark_delivery(event_id, delivered.clone());
        engine.mark_delivery(424_242, AlertDeliveryRecord::default());
        assert_eq!(engine.snapshot().history[0].delivery, delivered);
        let health = AlertRuntimeHealth {
            heartbeat_ms: Some(5),
            ..Default::default()
        };
        engine.replace_health(health.clone());
        assert_eq!(engine.snapshot().health, health);
    }

    #[test]
    fn an_engine_resumes_from_a_loaded_snapshot() {
        let (mut engine, _) = engine_with(
            AlertCondition::CrossesAbove { target: 100.0 },
            AlertFrequency::Once,
        );
        feed(&mut engine, &[90.0]);
        let saved = engine.snapshot().clone();
        let mut resumed = AlertEngine::new(Some(saved));
        assert_eq!(resumed.active_assets().len(), 1);
        let events = resumed.process(&quote("BTCUSDT", 101.0, T0 + 9_000, "r"), None, None);
        assert_eq!(events.len(), 1, "previous_value survived the restart");
    }

    // MARK: Muted on this Mac

    #[test]
    fn a_muted_alert_is_defined_but_never_evaluated_or_polled() {
        let (mut engine, id) = engine_with(
            AlertCondition::CrossesAbove { target: 100.0 },
            AlertFrequency::Once,
        );
        assert!(engine.set_muted([id].into()));
        assert_eq!(
            feed(&mut engine, &[90.0, 101.0, 90.0, 101.0]),
            Vec::<usize>::new()
        );
        assert!(
            engine.active_assets().is_empty(),
            "a muted alert is not polled"
        );
        assert_eq!(engine.snapshot().alerts.len(), 1, "it is still defined");
        assert_eq!(engine.snapshot().alerts[0].state, AlertState::Active);
        assert!(engine.snapshot().history.is_empty());
    }

    #[test]
    fn switching_a_muted_alert_on_starts_afresh_and_cannot_fire_from_a_stale_comparison() {
        let (mut engine, id) = engine_with(
            AlertCondition::CrossesAbove { target: 100.0 },
            AlertFrequency::Once,
        );
        // It saw 90 before being muted, then the market moved far while muted.
        assert_eq!(feed(&mut engine, &[90.0]), Vec::<usize>::new());
        engine.set_muted([id].into());
        assert!(engine.set_muted(HashSet::new()));
        assert_eq!(engine.snapshot().alerts[0].previous_value, None);
        // The first quote after switching on is already above the target: not a crossing.
        let events = engine.process(&quote("BTCUSDT", 150.0, T0 + 9_000, "fresh-1"), None, None);
        assert!(events.is_empty());
        assert_eq!(engine.active_assets().len(), 1);
    }

    #[test]
    fn muting_other_alerts_leaves_this_one_running() {
        let (mut engine, id) = engine_with(
            AlertCondition::CrossesAbove { target: 100.0 },
            AlertFrequency::Once,
        );
        assert!(
            !engine.set_muted(HashSet::new()),
            "no change reports no change"
        );
        engine.set_muted([id + 1].into());
        assert_eq!(feed(&mut engine, &[90.0, 101.0]), vec![1]);
    }

    #[test]
    fn setting_the_same_mute_set_does_not_touch_the_revision() {
        let (mut engine, id) = engine_with(
            AlertCondition::CrossesAbove { target: 100.0 },
            AlertFrequency::Once,
        );
        engine.set_muted([id].into());
        let revision = engine.snapshot().revision;
        assert!(!engine.set_muted([id].into()));
        assert_eq!(engine.snapshot().revision, revision);
    }

    /// A value of the user's own series, of the time `at_secs` after the start, read at `T0 + 100 s`.
    fn value(engine: &mut AlertEngine, at_secs: i64, price: f64) -> usize {
        let at = T0 + at_secs * 1_000;
        let mut quote = quote("NETFLOW", price, at, &format!("{at}:{price}"));
        quote.asset = own_series();
        quote.received_at_ms = T0 + 100_000;
        quote.maximum_age_secs = 1_000.0;
        engine.process(&quote, None, None).len()
    }

    fn own_series() -> AlertAsset {
        AlertAsset::new(
            InstrumentId::new(DataSource::Custom, "NETFLOW"),
            "NETFLOW",
            "NETFLOW",
        )
    }

    #[test]
    fn a_correction_is_a_new_start_and_fires_nothing() {
        let condition = AlertCondition::CrossesAbove { target: 100.0 };
        let mut engine = AlertEngine::new(None);
        engine.save_alert(PriceAlert::new(own_series(), condition, T0), None, T0);
        assert_eq!(value(&mut engine, 1, 90.0), 0);
        // The same value, restated above the level.
        assert_eq!(value(&mut engine, 1, 110.0), 0);
        // The next one did not cross anything in the corrected series.
        assert_eq!(value(&mut engine, 2, 112.0), 0);
        // Restated below, then a real crossing.
        assert_eq!(value(&mut engine, 2, 80.0), 0);
        assert_eq!(value(&mut engine, 3, 101.0), 1);
    }

    #[test]
    fn taking_newer_values_away_fires_nothing() {
        let condition = AlertCondition::CrossesBelow { target: -5.0 };
        let mut engine = AlertEngine::new(None);
        engine.save_alert(PriceAlert::new(own_series(), condition, T0), None, T0);
        assert_eq!(value(&mut engine, 5, 0.0), 0);
        // The newest rows are gone from the series: an older one is the newest now.
        assert_eq!(value(&mut engine, 4, -9.0), 0);
        assert_eq!(value(&mut engine, 6, -1.0), 0);
        assert_eq!(value(&mut engine, 7, -6.0), 1);
    }

    /// A price of a formula made with the series `FORMULA_LEG`, whose newest value became known
    /// `known_secs` ago; quotes are `at` seconds after [`T0`].
    fn formula_value(
        engine: &mut AlertEngine,
        at: i64,
        price: f64,
        known_secs: i64,
        value: f64,
    ) -> usize {
        let now = T0 + at * 1_000;
        let own = OwnReading {
            series: "FORMULA_LEG".to_owned(),
            known_ms: known_secs * 1_000 + T0,
            value,
        };
        let quote = MarketQuote {
            asset: formula_asset(),
            price,
            unit: PriceUnit::Quote,
            source_timestamp_ms: now,
            received_at_ms: now,
            maximum_age_secs: 60.0,
            fingerprint: format!("{now}:{price}"),
            candle: None,
            own: vec![own],
        };
        engine.process(&quote, None, None).len()
    }

    fn formula_asset() -> AlertAsset {
        let symbol = "CUSTOM:FORMULA_LEG*BINANCE:BTCUSDT";
        AlertAsset::new(
            InstrumentId::new(DataSource::Formula, symbol),
            symbol,
            symbol,
        )
    }

    #[test]
    fn importing_or_correcting_the_data_in_a_formula_fires_nothing() {
        let condition = AlertCondition::CrossesAbove { target: 100.0 };
        let mut alert = PriceAlert::new(formula_asset(), condition, T0);
        alert.frequency = AlertFrequency::EveryTime;
        let mut engine = AlertEngine::new(None);
        engine.save_alert(alert, None, T0);
        let long_ago = -86_400;
        assert_eq!(formula_value(&mut engine, 0, 90.0, long_ago, 1.0), 0);
        // The market moves, the data does not: a cross.
        assert_eq!(formula_value(&mut engine, 10, 110.0, long_ago, 1.0), 1);
        assert_eq!(formula_value(&mut engine, 20, 90.0, long_ago, 1.0), 0);
        // The same value corrected, then newer ones that were published long ago.
        assert_eq!(formula_value(&mut engine, 30, 120.0, long_ago, 2.0), 0);
        assert_eq!(formula_value(&mut engine, 40, 90.0, long_ago, 1.0), 0);
        assert_eq!(
            formula_value(&mut engine, 50, 130.0, long_ago + 3_600, 3.0),
            0
        );
        assert_eq!(
            formula_value(&mut engine, 60, 90.0, long_ago + 3_600, 3.0),
            0
        );
        // A value published just now is news.
        assert_eq!(formula_value(&mut engine, 70, 140.0, 69, 4.0), 1);
    }
}
