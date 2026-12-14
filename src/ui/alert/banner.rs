//! The in-app alert banner: a capsule at the top of the window when an alert fires, gone
//! after six seconds or on ✕. One slot, so a newer alert replaces an older one rather than
//! stacking.
//!
//! The state is shared (`SharedAlertBanner`) and every workspace window paints it: egui keeps an
//! area in the viewport that drew it, and the app's own root viewport is never on screen.

use crate::i18n::tr;
use crate::model::alert::notification::banners_enabled;
use crate::model::alert::{AlertNotificationSettings, AlertTriggerEvent};
use crate::ui::icons::{self, Icon};
use crate::ui::{kit, theme};
use degenview_market_core::lock::lock;
use eframe::egui::{self, Align2, Color32, Id, Vec2};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long a banner stays up on its own.
pub const AUTO_DISMISS_MS: i64 = 6_000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Banner {
    pub id: u64,
    pub text: String,
    pub shown_at_ms: i64,
}

impl Banner {
    fn expired(&self, now_ms: i64) -> bool {
        now_ms - self.shown_at_ms >= AUTO_DISMISS_MS
    }
}

#[derive(Default)]
pub struct AlertBannerState {
    price: Option<Banner>,
}

/// The one banner slot, shared by the app and every window that paints it.
#[derive(Clone, Default)]
pub struct SharedAlertBanner(Arc<Mutex<AlertBannerState>>);

impl SharedAlertBanner {
    /// Shows a price alert unless banners are switched off. Returns whether it was shown.
    pub fn show_price(
        &self,
        event: &AlertTriggerEvent,
        settings: &AlertNotificationSettings,
        now_ms: i64,
    ) -> bool {
        lock(&self.0).show_price(event, settings, now_ms)
    }

    /// Shows a script alert's name and first message line.
    pub fn show_script(&self, id: u64, name: &str, message: &str, at: i64) {
        lock(&self.0).show_script(id, name, message, at);
    }

    pub fn is_empty(&self) -> bool {
        lock(&self.0).is_empty()
    }

    /// Paints the banner into the window `ctx` belongs to, if one is up.
    pub fn show(&self, ctx: &egui::Context, now_ms: i64) {
        show(ctx, &mut lock(&self.0), now_ms);
    }
}

/// "BTC reached $70,000.00".
pub fn price_banner_text(event: &AlertTriggerEvent) -> String {
    tr!(
        "{symbol} reached {price}",
        symbol = event.asset.symbol,
        price = event.format_price(event.target)
    )
}

impl AlertBannerState {
    #[cfg(test)]
    pub fn price(&self) -> Option<&Banner> {
        self.price.as_ref()
    }

    pub fn is_empty(&self) -> bool {
        self.price.is_none()
    }

    /// Shows a price alert unless banners are switched off. Returns whether it was shown.
    pub fn show_price(
        &mut self,
        event: &AlertTriggerEvent,
        settings: &AlertNotificationSettings,
        now_ms: i64,
    ) -> bool {
        if !banners_enabled(settings) {
            return false;
        }
        self.price = Some(Banner {
            id: event.id,
            text: price_banner_text(event),
            shown_at_ms: now_ms,
        });
        true
    }

    pub fn show_script(&mut self, id: u64, name: &str, message: &str, at: i64) {
        let detail = message.lines().next().unwrap_or_default();
        let text = if detail.is_empty() {
            name.to_owned()
        } else {
            format!("{name} · {detail}")
        };
        self.price = Some(Banner {
            id,
            text: text.chars().take(120).collect(),
            shown_at_ms: at,
        });
    }

    pub fn dismiss_price(&mut self) {
        self.price = None;
    }

    /// Drops banners that have been up long enough.
    pub fn expire(&mut self, now_ms: i64) {
        if self
            .price
            .as_ref()
            .is_some_and(|banner| banner.expired(now_ms))
        {
            self.price = None;
        }
    }

    /// Milliseconds until the banner expires, for scheduling a repaint.
    pub fn next_expiry_in(&self, now_ms: i64) -> Option<i64> {
        self.price
            .as_ref()
            .map(|banner| (banner.shown_at_ms + AUTO_DISMISS_MS - now_ms).max(0))
    }
}

/// Paints the banner if one is up, centred at the top, and expires an old one.
pub fn show(ctx: &egui::Context, state: &mut AlertBannerState, now_ms: i64) {
    state.expire(now_ms);
    if state.is_empty() {
        return;
    }
    let mut dismiss_price = false;
    egui::Area::new(Id::unique("alert-banners"))
        .order(egui::Order::Foreground)
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 8.0))
        .show(ctx, |ui| {
            if let Some(banner) = state.price.as_ref() {
                dismiss_price = capsule(ui, banner);
            }
        });
    if dismiss_price {
        state.dismiss_price();
    }
    if let Some(ms) = state.next_expiry_in(now_ms) {
        ctx.request_repaint_after(Duration::from_millis(ms.max(50) as u64));
    }
}

/// One capsule; returns whether its close button was clicked.
fn capsule(ui: &mut egui::Ui, banner: &Banner) -> bool {
    let mut dismissed = false;
    egui::Frame::new()
        .fill(theme::pick(
            Color32::from_rgb(31, 36, 40),
            Color32::from_rgb(250, 250, 251),
        ))
        .stroke(egui::Stroke::new(1.0, kit::primary(0.1)))
        .corner_radius(999.0)
        .shadow(egui::Shadow {
            offset: [0, 3],
            blur: 12,
            spread: 0,
            color: Color32::from_black_alpha(100),
        })
        .inner_margin(egui::Margin::symmetric(14, 9))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                icons::inline(ui, Icon::BellFill, 14.0, kit::ORANGE);
                ui.label(kit::text(
                    &banner.text,
                    kit::size::BODY,
                    kit::REGULAR,
                    theme::text_primary(),
                ));
                if icons::button(
                    ui,
                    Icon::Xmark,
                    18.0,
                    theme::text_secondary(),
                    tr!("Dismiss"),
                )
                .clicked()
                {
                    dismissed = true;
                }
            });
        });
    dismissed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::alert::{AlertAsset, AlertDeliveryRecord, AlertEventOrigin, PriceUnit};
    use degenview_market_core::{DataSource, InstrumentId};

    fn event(id: u64) -> AlertTriggerEvent {
        AlertTriggerEvent {
            id,
            alert_id: 1,
            asset: AlertAsset::new(
                InstrumentId::new(DataSource::Binance, "BTCUSDT"),
                "BTC",
                "Bitcoin",
            ),
            observed_value: 70_050.0,
            target: 70_000.0,
            unit: PriceUnit::Quote,
            timestamp_ms: 0,
            quote_fingerprint: "f".into(),
            origin: AlertEventOrigin::Live,
            delivery: AlertDeliveryRecord::default(),
            sound: None,
            candle: None,
        }
    }

    #[test]
    fn a_price_banner_names_the_level_that_was_reached() {
        assert_eq!(price_banner_text(&event(1)), "BTC reached $70,000.00");
        let mut state = AlertBannerState::default();
        assert!(state.show_price(&event(1), &AlertNotificationSettings::default(), 100));
        assert_eq!(state.price().unwrap().text, "BTC reached $70,000.00");
        assert_eq!(state.price().unwrap().id, 1);
    }

    #[test]
    fn banners_leave_after_six_seconds() {
        let mut state = AlertBannerState::default();
        state.show_price(&event(1), &AlertNotificationSettings::default(), 1_000);
        state.expire(6_999);
        assert!(state.price().is_some());
        state.expire(7_000);
        assert!(state.price().is_none());
        assert!(state.is_empty());
    }

    #[test]
    fn a_newer_alert_replaces_the_banner_and_restarts_the_clock() {
        let settings = AlertNotificationSettings::default();
        let mut state = AlertBannerState::default();
        state.show_price(&event(1), &settings, 0);
        state.show_price(&event(2), &settings, 5_000);
        state.expire(6_500);
        assert_eq!(
            state.price().unwrap().id,
            2,
            "the first one's deadline does not dismiss the second"
        );
        state.expire(11_000);
        assert!(state.price().is_none());
    }

    #[test]
    fn switched_off_banners_never_show() {
        let off = AlertNotificationSettings {
            in_app_banners_enabled: false,
            ..Default::default()
        };
        let master = AlertNotificationSettings {
            delivery_enabled: false,
            ..Default::default()
        };
        let mut state = AlertBannerState::default();
        for settings in [&off, &master] {
            assert!(!state.show_price(&event(1), settings, 0));
        }
        assert!(state.is_empty());
        // macOS notifications being off does not hide the in-app banner.
        let no_macos = AlertNotificationSettings {
            macos_notifications_enabled: false,
            ..Default::default()
        };
        assert!(state.show_price(&event(1), &no_macos, 0));
    }

    #[test]
    fn a_shared_banner_is_painted_by_every_window() {
        // Each window is its own egui viewport, with its own context here; a banner drawn only
        // into the app's root viewport (hidden) is never seen.
        let banner = SharedAlertBanner::default();
        let windows: Vec<egui::Context> = (0..2).map(|_| egui::Context::default()).collect();
        let painted = |ctx: &egui::Context, now: i64| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                banner.show(ui.ctx(), now);
            });
            output.textures_delta.clear();
            !output.shapes.is_empty()
        };
        assert!(windows.iter().all(|ctx| !painted(ctx, 1_000)));
        assert!(banner.show_price(&event(1), &AlertNotificationSettings::default(), 1_000));
        assert!(
            windows.iter().all(|ctx| painted(ctx, 1_500)),
            "every window paints the one banner"
        );
        assert!(
            windows
                .iter()
                .all(|ctx| !painted(ctx, 1_000 + AUTO_DISMISS_MS)),
            "and every window drops it when it expires"
        );
        assert!(banner.is_empty());
    }

    #[test]
    fn the_next_expiry_drives_the_repaint() {
        let settings = AlertNotificationSettings::default();
        let mut state = AlertBannerState::default();
        assert_eq!(state.next_expiry_in(0), None);
        state.show_price(&event(1), &settings, 1_000);
        assert_eq!(state.next_expiry_in(2_000), Some(5_000));
        assert_eq!(state.next_expiry_in(6_500), Some(500));
        assert_eq!(state.next_expiry_in(9_500), Some(0), "never negative");
    }
}
