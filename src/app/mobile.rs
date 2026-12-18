//! The phone layout: the app's own tab strip and the showing tab, in the one surface Android has.
//!
//! This is the desktop's structure, not a phone-only shell: the official `tab_bar` strip is drawn
//! at the top (symbol tabs, Pine Studio tabs, the Settings button) and the focused tab's content
//! fills the rest, exactly as a desktop window does. There are no phone-specific bottom pages.
//! `show_tab` and everything under it are the desktop's own code.
//!
//! Settings is a sheet over the app: no dedicated close button, a tap outside closes it, the way
//! the indicator picker closes.
//!
//! Nothing here is fullscreen: the room the status bar takes is left clear (`crate::safe_area`),
//! so it stays visible and pullable, and the strip's controls never land under it.

use super::DegenViewApp;
use super::tabs::show_tab;
use super::window::WindowEnv;
use crate::i18n::tr;
use crate::ui::{kit, theme};
use eframe::egui;

/// Where the phone's Settings sheet sits, as a share of the screen: a sheet that leaves the
/// top of the chart showing, so it reads as something laid over the page rather than a new one.
const SETTINGS_SHEET_TOP: f32 = 0.06;
/// The gap between the sheet and the screen's edges.
const SHEET_MARGIN: f32 = 8.0;

impl DegenViewApp {
    /// Whether this launch draws the phone layout.
    pub(super) fn is_phone(&self) -> bool {
        self.ui_mode.is_phone()
    }

    /// Nothing to ask egui for: the root viewport is the whole app here, so there is no window per
    /// tab and none for Settings. The desktop's `sync_viewports` and its two siblings would create
    /// exactly those.
    pub(super) fn sync_phone_viewports(&self, _ctx: &egui::Context) {}

    /// The phone layout, drawn in the root viewport: the app's own tab strip at the top and the
    /// focused tab's content filling the rest — the desktop's structure in the one surface Android
    /// has. The Settings sheet is laid over it while open.
    ///
    /// egui hands the root `Ui` the whole window (`Context::viewport_rect`), including the status
    /// bar. The band the bar covers is painted in the tab strip's own colour, so the bar reads as
    /// the strip's upper margin, and the strip's controls start below the inset where they stay
    /// reachable. The gesture bar at the bottom is filled the same way.
    pub(super) fn ui_phone(&mut self, ui: &mut egui::Ui) {
        let settings_open = self.settings_host.lock().is_ok_and(|host| host.is_open());
        let full = ui.max_rect();
        // The room the system bars take, in points, from the shell. Zero when none is reported,
        // which leaves the layout as it was. All four sides matter: a landscape notch or a folded
        // screen cuts into left/right, not just top/bottom.
        let (left_inset, top_inset, right_inset, bottom_inset) = crate::safe_area::phone_insets();
        let top_inset = top_inset.min(full.height() * 0.25);
        let bottom_inset = bottom_inset.min(full.height() * 0.25);
        let left_inset = left_inset.min(full.width() * 0.25);
        let right_inset = right_inset.min(full.width() * 0.25);

        let strip_top = full.top() + top_inset;
        let content_rect = egui::Rect::from_min_max(
            egui::pos2(full.left() + left_inset, strip_top),
            egui::pos2(full.right() - right_inset, full.bottom() - bottom_inset),
        );

        // The status bar reads as the tab strip's upper margin; the gesture bar and the two side
        // cutouts get the same colour so neither leaves a seam and no control lands under a notch.
        let painter = ui.painter();
        painter.rect_filled(
            egui::Rect::from_min_max(full.min, egui::pos2(full.right(), strip_top)),
            0.0,
            theme::tab_strip(),
        );
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(full.left(), full.bottom() - bottom_inset),
                full.max,
            ),
            0.0,
            theme::chrome(),
        );
        if left_inset > 0.0 {
            painter.rect_filled(
                egui::Rect::from_min_max(
                    full.min,
                    egui::pos2(full.left() + left_inset, full.bottom() - bottom_inset),
                ),
                0.0,
                theme::chrome(),
            );
        }
        if right_inset > 0.0 {
            painter.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(full.right() - right_inset, strip_top),
                    full.max,
                ),
                0.0,
                theme::chrome(),
            );
        }

        let mut app_ui = ui.new_child(egui::UiBuilder::new().max_rect(content_rect));
        self.phone_app(&mut app_ui);

        // The sheet is a real modal: its own layer intercepts taps, so a tap outside closes it and
        // one inside never reaches the app behind. It has no close button, like the indicator
        // picker.
        if settings_open {
            self.phone_settings_sheet(ui.ctx(), full, top_inset, bottom_inset);
        }
    }

    /// The window the phone layout draws. There is one, so this is the focused one or, before
    /// anything has taken focus, the first.
    fn phone_window(&self) -> Option<crate::model::tab::windows::TabWindow> {
        self.tabs
            .windows()
            .focused_window()
            .or_else(|| {
                self.tabs
                    .windows()
                    .snapshot()
                    .first()
                    .map(|(window, _)| window.id)
            })
            .and_then(|id| self.tabs.windows().window(id))
    }

    /// Everything a tab's content needs; the same set a desktop window is handed.
    pub(super) fn window_env(&self) -> WindowEnv {
        WindowEnv {
            tabs: self.tabs.shared().clone(),
            portfolio_host: std::sync::Arc::clone(&self.portfolio),
            card_env: self.card_env.clone(),
            paper_host: std::sync::Arc::clone(&self.paper),
            trading_hub: std::sync::Arc::clone(&self.trading_hub),
            alert_host: std::sync::Arc::clone(self.alerts.host()),
            alert_fx: self.alerts.fx_shared().clone(),
            app_actions: std::sync::Arc::clone(&self.actions),
            session_save_error: self.session.error().clone(),
            updates: self.updates.clone(),
            setup: self.setup.clone(),
            snapshots: self.snapshots.clone(),
            liquidations: self.liquidations.clone(),
            fundamentals: self.fundamentals.clone(),
            taker_flow: self.taker_flow.clone(),
            depth: self.depth.clone(),
            mcp_questions: self.mcp.questions().clone(),
            alert_banner: self.alerts.banner().clone(),
            quote_book: self.quote_book.clone(),
        }
    }

    /// The app itself: the official tab strip at the top, then the focused tab's content filling
    /// the rest — the same two pieces a desktop window draws, in this one surface.
    ///
    /// The strip is the app's own `tab_bar::panel` with the same `TabBar` a window hands over, so the
    /// tabs, their menus and the Settings button behave as they do on a desktop, not a phone-only
    /// copy that would drift.
    fn phone_app(&mut self, ui: &mut egui::Ui) {
        let Some(window) = self.phone_window() else {
            empty_page(ui, tr!("No chart open"));
            return;
        };
        let env = self.window_env();
        self.phone_tab_strip(ui, &env, &window);
        let Some(content) = env.tabs.content(window.active) else {
            empty_page(ui, tr!("No chart open"));
            return;
        };
        let chart_info = self
            .focused_pine_target()
            .map(|target| crate::pine_studio::ChartInfo {
                on: target.on,
                construction: target.construction,
                title: target
                    .instrument
                    .source
                    .display_symbol(&target.instrument.symbol),
                source_name: target
                    .instrument
                    .source
                    .name_beside(&target.instrument.symbol)
                    .to_owned(),
                timeframe: target.timeframe.interval().to_owned(),
                symbol_key: target.symbol_key,
                instances: target.instances,
            });
        ui.push_id(window.active, |ui| {
            show_tab(ui, &env, window.active, &content, chart_info);
        });
    }

    /// The window's own tab strip, drawn at the top of the page.
    ///
    /// It is the same panel a desktop window opens (`tab_bar::panel`), given the same views and the
    /// same update mark, so everything on it — the tabs, each tab's menu, the drag, the Settings
    /// button, the links — behaves as it does on a desktop. What it cannot do here is tear a tab
    /// into a second window: a phone has one surface, so a detach lands back in this strip.
    fn phone_tab_strip(
        &mut self,
        ui: &mut egui::Ui,
        env: &WindowEnv,
        window: &crate::model::tab::windows::TabWindow,
    ) {
        use crate::ui::window::tab_bar::{self, TabBar, TabView, WindowChoice};
        let views: Vec<TabView> = window
            .tabs
            .iter()
            .filter_map(|id| env.tabs.view(*id))
            .collect();
        let others: Vec<WindowChoice> = env
            .tabs
            .windows()
            .snapshot()
            .into_iter()
            .filter(|(other, _)| other.id != window.id)
            .filter_map(|(other, _)| {
                Some(WindowChoice {
                    id: other.id,
                    title: env.tabs.view(other.active)?.title,
                })
            })
            .collect();
        let update = env.updates.view_for(ui.ctx());
        let host_drag = env.tabs.windows().drag_view(window.id);
        let drag = tab_bar::DragView {
            dragging: host_drag.dragging,
            incoming: host_drag.incoming.and_then(|(tab, slot, left)| {
                Some(tab_bar::Incoming {
                    tab: env.tabs.view(tab)?,
                    slot,
                    left,
                })
            }),
        };
        let output = tab_bar::panel()
            .show(ui, |ui| {
                TabBar {
                    window: window.id,
                    tabs: &views,
                    active: window.active,
                    drag,
                    other_windows: &others,
                    quotes: &env.quote_book,
                    style: env.tabs.titles().style(),
                    update: Some(&update),
                }
                .show(ui)
            })
            .inner;
        if !output.events.is_empty() {
            // Same interception as a desktop window: custom titles, link/title styles and the
            // update-mark click must not be lost to the window host on a phone either.
            super::window::apply_tab_bar_events(window.id, ui.ctx(), env, output.events);
            ui.ctx().request_repaint();
        }
        env.tabs.windows().publish_geometry(
            window.id,
            ui.input(|input| input.viewport().outer_rect),
            // The page's own rectangle, not `None`: `publish_geometry` treats a missing inner rect
            // as "this window is gone" and drops the geometry it kept, which a desktop's drag,
            // hit testing and placement all read. There is no native inner rect on a phone — the
            // surface is the window — so the area given to the page stands in for it.
            Some(ui.max_rect()),
            output.strip,
            output.scroll,
            crate::model::tab::saved_window::WindowState::Normal,
        );
    }

    /// The Settings page, laid over the whole app as a sheet: a scrim and the window's own page
    /// body, with no close button — a tap off the sheet closes it, as the indicator picker does.
    ///
    /// The whole thing lives in its own modal layer, in the foreground. That is what makes the
    /// scrim receive taps outside the sheet: an ordinary layer here loses them to the chart's own
    /// hit areas below, so the backdrop never saw the click and the sheet would not close.
    fn phone_settings_sheet(
        &mut self,
        ctx: &egui::Context,
        full: egui::Rect,
        top_inset: f32,
        bottom_inset: f32,
    ) {
        // Below the status bar and above the gesture bar: a sheet whose edges slid under either
        // would put its controls where the system bars are, and neither could be touched.
        let sheet = egui::Rect::from_min_max(
            egui::pos2(
                full.left() + SHEET_MARGIN,
                full.top() + top_inset + full.height() * SETTINGS_SHEET_TOP,
            ),
            egui::pos2(
                full.right() - SHEET_MARGIN,
                full.bottom() - bottom_inset - SHEET_MARGIN,
            ),
        );

        let id = egui::Id::unique("phone-settings-sheet");
        let response = egui::Modal::new(id)
            .area(
                egui::Modal::default_area(id)
                    .fixed_pos(sheet.min)
                    .default_size(sheet.size())
                    .constrain(false),
            )
            .backdrop_color(egui::Color32::from_black_alpha(150))
            .frame(
                egui::Frame::new()
                    .fill(theme::background())
                    .corner_radius(12.0)
                    .stroke(egui::Stroke::new(1.0, theme::separator()))
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ctx, |ui| {
                // `default_size` only seeds the first frame and does not stop the area shrinking
                // to its content (the section picker, here). Force it to the whole sheet so the
                // page body gets the room it was laid out for, as on the fork's old sheet.
                ui.set_min_size(sheet.size());
                self.phone_settings(ui)
            });

        // No close button: a tap on the backdrop, a tap outside the sheet, or Escape closes it.
        if response.should_close()
            && let Ok(mut host) = self.settings_host.lock()
        {
            host.set_open(false);
        }
    }

    /// The settings page: the Settings window's own page body, filling the area it is given.
    fn phone_settings(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let handles = self.settings_handles();
        let Ok(mut host) = handles.host.lock() else {
            return;
        };
        let Ok(store) = handles.store.lock() else {
            return;
        };
        let (notifications, health, alerts) = match handles.alert_host.lock() {
            Ok(alert) => (
                alert.settings().clone(),
                alert.health().clone(),
                alert.snapshot().alerts.clone(),
            ),
            Err(_) => (
                crate::model::alert::AlertNotificationSettings::default(),
                crate::model::alert::AlertRuntimeHealth::default(),
                Vec::new(),
            ),
        };
        let subscriptions = store.pine_subscriptions_cached();
        let reference_count = |id| {
            alerts
                .iter()
                .filter(|alert| alert.webhook_endpoint_ids.contains(&id))
                .count()
                + subscriptions
                    .iter()
                    .filter(|subscription| subscription.webhook_endpoint_ids.contains(&id))
                    .count()
        };
        let now = super::now_ms();
        let mcp = {
            let Ok(mcp) = handles.mcp_host.lock() else {
                return;
            };
            (
                mcp.status(),
                mcp.settings().clone(),
                mcp.clients(),
                mcp.global_permissions(),
                mcp.fresh_token().cloned(),
                mcp.load_error().map(str::to_owned),
                mcp.notice().map(str::to_owned),
                mcp.can_reset(),
                mcp.activity(),
                mcp.activity_unreadable(),
                mcp.tls_fingerprint().map(str::to_owned),
            )
        };
        let mcp_input = crate::ui::settings::mcp::McpSettingsInput {
            status: &mcp.0,
            settings: &mcp.1,
            clients: &mcp.2,
            global: &mcp.3,
            fresh_token: mcp
                .4
                .as_ref()
                .map(|fresh| (fresh.client_name.as_str(), fresh.token.as_str())),
            load_error: mcp.5.as_deref(),
            can_reset: mcp.7,
            notice: mcp.6.as_deref(),
            activity: &mcp.8,
            activity_unreadable: mcp.9,
            tls_fingerprint: mcp.10.as_deref(),
            now_ms: now,
            utc_offset_secs: crate::service::system::timezone::local_utc_offset_secs(now),
        };
        let actions = host.show(
            &ctx,
            |state, forms, input, form_inputs| {
                // The phone has no room for the window's 224-point sidebar, so the page fills the
                // screen and is entered from the page's own list of sections.
                crate::ui::settings::window::show_page(ui, state, forms, input, form_inputs)
            },
            &store,
            &notifications,
            &health,
            mcp_input,
            &handles.updates,
            &handles.sync,
            &handles.trading_hub,
            now,
            &reference_count,
        );
        // The page has drawn; its actions are carried out with the same locks released, since one
        // of them may write through the store.
        drop(store);
        drop(host);
        let Ok(store) = handles.store.lock() else {
            return;
        };
        let env = super::window::SettingsActionEnv {
            mcp_host: &handles.mcp_host,
            pine_host: &handles.pine_host,
            store: &store,
            registration: &handles.registration,
            app_actions: &handles.app_actions,
            alerts: &alerts,
            subscriptions: &subscriptions,
        };
        super::window::apply_settings_host_actions(&env, actions, &ctx, now);
    }
}

/// A page with nothing to show: the words, centred, in the page's own colours.
fn empty_page(ui: &mut egui::Ui, message: &str) {
    ui.centered_and_justified(|ui| {
        ui.add(egui::Label::new(kit::text(
            message,
            kit::size::BODY,
            kit::REGULAR,
            theme::text_secondary(),
        )));
    });
}
