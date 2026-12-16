//! The phone layout: one page above two tabs, with Settings laid over both as a sheet.
//!
//! The desktop draws a tab strip at the top of each window and gives every tab a native window of
//! its own. A phone has one surface and a thumb at the bottom, so the same tabs become two fixed
//! pages and the page above them is the whole app. Everything inside a page is the desktop's own
//! code: the chart page is `show_tab` and the watchlist page is the sidebar's list.
//!
//! Settings is a sheet rather than a third page: it is something you open, change and dismiss, and
//! a sheet closes on a tap outside it without a close button to look for. The indicator picker
//! closes the same way.
//!
//! Nothing here is fullscreen: the room the status bar and the gesture bar take is left clear
//! (`crate::safe_area`), so both stay visible and the status bar stays pullable.

use super::DegenViewApp;
use super::tabs::show_tab;
use super::window::WindowEnv;
use crate::i18n::tr;
use crate::ui::icons::{self, Icon};
use crate::ui::{kit, theme};
use eframe::egui;

/// Which page the big area shows.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum PhonePage {
    Watchlist,
    #[default]
    Chart,
}

impl PhonePage {
    /// The pages the tab bar offers. Settings is not one of them: it opens over the page as a
    /// sheet, the way the indicator picker does, and closes on a tap outside it.
    pub(super) const ALL: [Self; 2] = [Self::Watchlist, Self::Chart];

    fn label(self) -> &'static str {
        match self {
            Self::Watchlist => tr!("Watchlist"),
            Self::Chart => tr!("Chart"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Watchlist => Icon::List,
            Self::Chart => Icon::ChartLine,
        }
    }
}

/// Height of the tab bar, not counting the room kept clear for the system's own bar.
const TAB_BAR_HEIGHT: f32 = 52.0;
/// Where the phone's own Settings sheet sits, as a share of the screen: a sheet that leaves the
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

    /// The phone layout, drawn in the root viewport: the page, the two tabs under it, and the
    /// Settings sheet over both while it is open.
    ///
    /// The status bar sits over the top of this. egui hands the root `Ui` the whole window
    /// (`Context::viewport_rect`), not the safe part of it, so the app does paint under the status
    /// bar — and that is what a phone app should do, so the bar's translucent background reads as
    /// part of the app rather than as a seam. What must not happen is the *strip's own controls*
    /// landing up there: they would be unreachable under the bar. So the strip is placed below the
    /// top inset, and the room the bar covers is painted in the strip's own colour, which makes the
    /// bar look like the strip's upper margin.
    pub(super) fn ui_phone(&mut self, ui: &mut egui::Ui) {
        let settings_open = self.settings_host.lock().is_ok_and(|host| host.is_open());
        let full = ui.max_rect();
        // How far the status bar reaches down over this window, and how far the gesture bar
        // reaches up. Both come from Android (`crate::safe_area`), and both are zero on a phone
        // that reports none, which leaves the layout as it was.
        let (top_inset, bottom_inset) = crate::safe_area::phone_insets();
        let top_inset = top_inset.min(full.height() * 0.25);
        let bottom_inset = bottom_inset.min(full.height() * 0.25);

        let strip_top = full.top() + top_inset;
        let bar_height = TAB_BAR_HEIGHT;
        let bar = egui::Rect::from_min_max(
            egui::pos2(full.left(), full.bottom() - bottom_inset - bar_height),
            egui::pos2(full.right(), full.bottom() - bottom_inset),
        );

        // The strip's colour under the status bar: the bar reads as the strip's upper margin.
        let status_band = egui::Rect::from_min_max(full.min, egui::pos2(full.right(), strip_top));
        // The gesture bar's room, in the bar's colour too.
        let gesture_band = egui::Rect::from_min_max(
            egui::pos2(full.left(), bar.bottom()),
            egui::pos2(full.right(), full.bottom()),
        );
        let painter = ui.painter();
        painter.rect_filled(status_band, 0.0, theme::chrome());
        painter.rect_filled(gesture_band, 0.0, theme::chrome());
        painter.rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(full.left(), strip_top),
                egui::pos2(full.right(), bar.top()),
            ),
            0.0,
            theme::background(),
        );

        // While the sheet is open it owns every tap. This is registered before the page and the tab
        // bar, so egui hands it the press first: a scrim that is only painted is not in the way,
        // and a tap meant for the page behind would reach that page and change it.
        let backdrop = settings_open.then(|| {
            ui.interact(
                full,
                egui::Id::unique("phone-settings-backdrop"),
                egui::Sense::click(),
            )
        });

        let mut page_ui = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_max(
            egui::pos2(full.left(), strip_top),
            egui::pos2(full.right(), bar.top()),
        )));
        match self.phone_page {
            PhonePage::Watchlist => self.phone_watchlist(&mut page_ui),
            PhonePage::Chart => self.phone_chart(&mut page_ui),
        }
        let mut bar_ui = ui.new_child(egui::UiBuilder::new().max_rect(bar));
        self.phone_tabs(&mut bar_ui);

        if settings_open {
            self.phone_settings_sheet(ui, full, top_inset);
            // The sheet is drawn last, over the scrim, and holds the taps that land on it; one that
            // misses closes it, the way the indicator picker closes.
            if let Some(backdrop) = backdrop
                && backdrop.clicked()
            {
                let at = ui.input(|input| input.pointer.interact_pos());
                let inside = at.is_some_and(|at| self.sheet_rect.contains(at));
                if !inside && let Ok(mut host) = self.settings_host.lock() {
                    host.set_open(false);
                }
            }
        } else {
            self.sheet_rect = egui::Rect::NOTHING;
        }
    }

    /// The two tabs. A tap picks the page; the bar keeps its height whatever the page.
    fn phone_tabs(&mut self, ui: &mut egui::Ui) {
        // The room the bar was given, less the strip kept clear for the system's own bar.
        let area = ui.max_rect();
        let bar = egui::Rect::from_min_size(area.min, egui::vec2(area.width(), TAB_BAR_HEIGHT));
        let child = ui.new_child(egui::UiBuilder::new().max_rect(bar));
        let width = bar.width() / PhonePage::ALL.len() as f32;
        for (index, page) in PhonePage::ALL.into_iter().enumerate() {
            let cell = egui::Rect::from_min_size(
                egui::pos2(bar.left() + index as f32 * width, bar.top()),
                egui::vec2(width, bar.height()),
            );
            let selected = self.phone_page == page;
            let response = child
                .interact(
                    cell,
                    egui::Id::unique(("phone-tab", index)),
                    egui::Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let response =
                crate::ui::accessibility::label_as(response, egui::Role::RadioButton, page.label());
            if response.clicked() {
                self.phone_page = page;
            }
            paint_tab(
                child.painter(),
                cell,
                page,
                selected,
                response.hovered() || response.is_pointer_button_down_on(),
            );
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

    /// The chart page: the tab's strip along the top, exactly as a desktop window draws it, and
    /// the tab's content under it.
    ///
    /// The strip is the official `tab_bar::panel` with the same `TabBar` a window hands over, so
    /// the tabs, their reorder, their menus and the Settings button on it are the app's own — not a
    /// phone-only copy that would drift. On a phone a tap picks a tab, which is what the same hit
    /// test does with a finger.
    fn phone_chart(&mut self, ui: &mut egui::Ui) {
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
        let events = output.events;
        if !events.is_empty() {
            env.tabs.windows().apply(window.id, events);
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

    /// The watchlist page: the sidebar's own list, filling the page instead of docking to an edge.
    fn phone_watchlist(&mut self, ui: &mut egui::Ui) {
        let Some(window) = self.phone_window() else {
            empty_page(ui, tr!("No watchlist open"));
            return;
        };
        let env = self.window_env();
        let Some(content) = env.tabs.content(window.active) else {
            empty_page(ui, tr!("No watchlist open"));
            return;
        };
        let Ok(mut content) = content.lock() else {
            return;
        };
        // The list lives on a chart tab, where its quotes and its "open in a new tab" request are.
        let super::tabs::TabContent::Chart(workspace) = &mut *content else {
            drop(content);
            empty_page(ui, tr!("Open a chart to see its watchlist"));
            return;
        };
        let ctx = ui.ctx().clone();
        workspace.show_watchlist_page(ui, &ctx);
    }

    /// The Settings page, laid over the whole app as a sheet: the window's own page body, a
    /// scrim under it, and no close button — a tap off the sheet closes it, as the indicator
    /// picker closes. The tab bar stays visible under the scrim, dimmed rather than covered.
    fn phone_settings_sheet(&mut self, ui: &mut egui::Ui, full: egui::Rect, top_inset: f32) {
        // Below the status bar: a sheet whose top edge slid under it would have its first row of
        // controls where the bar is, and neither could be touched.
        let sheet = egui::Rect::from_min_max(
            egui::pos2(
                full.left() + SHEET_MARGIN,
                full.top() + top_inset + full.height() * SETTINGS_SHEET_TOP,
            ),
            egui::pos2(full.right() - SHEET_MARGIN, full.bottom() - SHEET_MARGIN),
        );
        self.sheet_rect = sheet;
        let painter = ui.painter();
        painter.rect_filled(full, 0.0, egui::Color32::from_black_alpha(150));
        painter.rect_filled(sheet, 12.0, theme::background());
        painter.rect_stroke(
            sheet,
            12.0,
            egui::Stroke::new(1.0, theme::separator()),
            egui::StrokeKind::Inside,
        );

        // The page draws against the whole screen and then places itself; it is given the sheet's
        // rect here so its own background and scroll area land inside the rounded corner.
        let mut sheet_ui = ui.new_child(egui::UiBuilder::new().max_rect(sheet));
        self.phone_settings(&mut sheet_ui);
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

/// One tab: its icon over its name, tinted by whether it is the page showing.
fn paint_tab(
    painter: &egui::Painter,
    cell: egui::Rect,
    page: PhonePage,
    selected: bool,
    hovered: bool,
) {
    if selected || hovered {
        let fill = if selected {
            theme::selected_tint(false)
        } else {
            kit::primary(0.05)
        };
        painter.rect_filled(cell.shrink2(egui::vec2(6.0, 6.0)), 10.0, fill);
    }
    let tint = if selected {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(cell.center().x, cell.top() + 20.0),
        egui::vec2(18.0, 18.0),
    );
    icons::paint(painter, icon_rect, page.icon(), tint);
    painter.text(
        egui::pos2(cell.center().x, cell.top() + 38.0),
        egui::Align2::CENTER_CENTER,
        page.label(),
        egui::FontId::proportional(kit::size::CAPTION),
        tint,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_two_tabs_are_the_two_pages() {
        assert_eq!(PhonePage::ALL, [PhonePage::Watchlist, PhonePage::Chart]);
        assert_eq!(PhonePage::default(), PhonePage::Chart);
    }

    #[test]
    fn every_page_has_a_label() {
        for page in PhonePage::ALL {
            assert!(!page.label().is_empty());
        }
    }
}
