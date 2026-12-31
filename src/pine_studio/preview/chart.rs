//! The chart area: the preview chart itself, its empty and loading messages, and the stale and
//! error banners over it.

use super::header::HEADER_PADDING;
use super::{PreviewState, REFRESH_INTERVAL};
use crate::i18n::tr;
use crate::model::IndicatorConfig;
use crate::model::chart::price_scale::PriceScaleMode;
use crate::model::pine::script::ScriptType;
use crate::pine_studio::commands::Cmd;
use crate::pine_studio::workspace::PreviewInput;
use crate::service::keychain::api_keys::alpaca_known_missing;
use crate::service::provider_message;
use crate::ui::icons::{self, Icon};
use crate::ui::{DrawingFrame, ReplayChartFrame, theme};
use degenview_market_core::DataSource;
use degenview_market_core::market::feed::SETTLED_POLL;
use degenview_market_core::market::session::SessionMode;
use eframe::egui::{
    self, Align, CursorIcon, FontId, Id, Layout, Rect, RichText, Sense, Stroke, Ui, Vec2, pos2,
    vec2,
};
use std::cell::RefCell;

/// The preview chart's id among charts: no workspace chart has it, so nothing it does is mistaken
/// for theirs.
pub(super) const CHART_ID: u64 = u64::MAX;

pub fn chart(
    ui: &mut Ui,
    preview: &mut PreviewState,
    input: &PreviewInput,
    cmds: &RefCell<Vec<Cmd>>,
) {
    let area = ui.max_rect();
    ui.painter().rect_filled(area, 0.0, theme::background());
    preview.follow_default_look();
    preview.source_changed(input);
    preview.maybe_apply(input);

    if input.script_type == ScriptType::Library {
        message(
            ui,
            area,
            Icon::Books,
            tr!("Nothing to chart"),
            tr!("Libraries export functions — they don't draw on a chart."),
            None,
            cmds,
        );
        return;
    }
    // Before anything has looked for a login the fetch goes ahead: its worker looks, and its failure
    // brings the message.
    if preview.market.source == DataSource::Alpaca && alpaca_known_missing() {
        // Keys that come later are fetched with at once.
        preview.fetched_for = None;
        preview.error = None;
        message(
            ui,
            area,
            Icon::Key,
            tr!("Alpaca isn't set up"),
            tr!("Stock candles come from Alpaca. Add your keys in Settings to test on stocks."),
            Some((tr!("Open Settings"), Cmd::OpenAlpacaSettings)),
            cmds,
        );
        return;
    }

    let ctx = ui.ctx().clone();
    if preview.want_fetch() {
        preview.fetch(&ctx);
    } else if preview.inbox.is_none()
        && preview.last_fetch.is_some_and(|at| {
            // A failed fetch is retried as soon as in an open market.
            let settled = preview.error.is_none()
                && preview.market.source.bars_are_settled(
                    preview.market.ticker.as_str(),
                    SessionMode::Regular,
                    crate::clock::now_ms(),
                );
            at.elapsed()
                >= if settled {
                    SETTLED_POLL
                } else {
                    // The preview has no socket.
                    preview
                        .market
                        .source
                        .request_sources(&preview.market.ticker)
                        .into_iter()
                        .filter_map(|source| source.metered_poll(None))
                        .reduce(|total, next| total + next)
                        .unwrap_or(REFRESH_INTERVAL)
                }
        })
    {
        // Quiet refresh: the candles stay up while the new ones load.
        preview.fetched_for = None;
        preview.fetch(&ctx);
        preview.loading = false;
    }
    preview.request_older(&ctx);
    ctx.request_repaint_after(REFRESH_INTERVAL);

    let inner = area.shrink(6.0);
    let mut chart_ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    chart_ui.set_clip_rect(inner.intersect(ui.clip_rect()));
    let drawings: Vec<crate::model::Drawing> = Vec::new();
    let mut frame = DrawingFrame::new(&drawings, crate::model::Tool::default(), None, 1);
    let mut replay = ReplayChartFrame {
        selecting: preview.picking_bar || preview.picking_range,
        active: false,
        picked_ms: None,
        picked_range: None,
    };
    let candles = std::mem::take(&mut preview.candles);
    let symbol = preview.market.ticker.clone();
    let source = preview.market.source;
    // Only the first fetch of a market or timeframe is a wait: a refresh is quiet.
    let waited = preview
        .last_fetch
        .filter(|_| preview.loading && candles.is_empty())
        .map(|at| at.elapsed());
    preview.card.set_timeframe(preview.timeframe);
    let error = preview.error.clone();
    let crosshair = preview.crosshair.take();
    // The header lies over the plot's top, as on a workspace's chart.
    let header_rect = preview.header_rect(chart_ui.max_rect());
    preview
        .card
        .set_top_inset(header_rect.height() + HEADER_PADDING);
    let mut pointer = preview.card.body(
        &mut chart_ui,
        &symbol,
        &candles,
        waited,
        if candles.is_empty() {
            error.as_ref()
        } else {
            None
        },
        PriceScaleMode::Regular,
        source,
        &IndicatorConfig::default(),
        crosshair.as_ref(),
        CHART_ID,
        &mut frame,
        &mut replay,
    );
    // The chart's own crosshair, as a chart workspace keeps one for each of its charts.
    preview.crosshair = pointer
        .crosshair(CHART_ID)
        .or_else(|| pointer.held_crosshair(crosshair, CHART_ID));
    preview.card.run_script_commands();
    preview.header(&mut chart_ui, header_rect, &candles);
    preview.candles = candles;
    if let Some(action) = pointer.overlay_action.take() {
        preview.legend_action(action);
    }
    preview.show_settings(&ctx);
    if preview.picking_bar {
        if let Some(picked) = replay.picked_ms {
            preview.picked_bar = Some(picked);
            preview.cancel_bar_pick();
        } else if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            preview.cancel_bar_pick();
        }
    }

    if preview.picking_range {
        if let Some(range) = replay.picked_range {
            preview.picked_range = Some(range);
            preview.cancel_range_pick();
            ctx.request_repaint();
        } else if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            preview.cancel_range_pick();
        }
    }

    // The stale banner, over the top of the chart.
    if preview.stale {
        let under = preview.card.readouts_bottom().max(header_rect.bottom());
        let rect = stale_banner(ui, area, under);
        let response = ui.interact(rect, Id::unique("preview-stale"), Sense::click());
        if response.clicked() {
            cmds.borrow_mut().push(Cmd::SetDrawerTab(
                crate::pine_studio::library::prefs::DrawerTab::Problems,
            ));
        }
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tr!("Show problems"));
    }
    // Refresh failures with candles on screen: a retry banner at the bottom.
    if let Some(error) = error.filter(|_| !preview.candles.is_empty())
        && error_banner(ui, area, &provider_message::message(&error))
    {
        preview.fetched_for = None;
    }
}

pub(super) fn message(
    ui: &mut Ui,
    area: Rect,
    icon: Icon,
    title: &str,
    detail: &str,
    action: Option<(&str, Cmd)>,
    cmds: &RefCell<Vec<Cmd>>,
) {
    let mut column = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_center_size(
                area.center(),
                vec2(260.0_f32.min(area.width() - 20.0), 200.0),
            ))
            .layout(Layout::top_down(Align::Center)),
    );
    column.spacing_mut().item_spacing.y = 8.0;
    icons::inline(&mut column, icon, 22.0, theme::text_secondary());
    column.label(RichText::new(title).size(15.0).color(theme::text_primary()));
    column.label(
        RichText::new(detail)
            .size(10.0)
            .color(theme::text_secondary()),
    );
    if let Some((label, cmd)) = action
        && column.add(egui::Button::new(label)).clicked()
    {
        cmds.borrow_mut().push(cmd);
    }
}

fn stale_banner(ui: &mut Ui, area: Rect, top: f32) -> Rect {
    let text = tr!("Fix the errors to update the chart — showing the last working version");
    let font = FontId::proportional(10.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font, theme::text_primary());
    let size = vec2(galley.size().x + 20.0 + 18.0, 24.0);
    let rect = Rect::from_center_size(pos2(area.center().x, top + 4.0 + size.y / 2.0), size);
    let painter = ui.painter();
    painter.rect_filled(rect, 12.0, theme::popover());
    painter.rect_stroke(
        rect,
        12.0,
        Stroke::new(1.0, theme::with_alpha(theme::syntax::string(), 0.5)),
        egui::StrokeKind::Inside,
    );
    icons::paint(
        painter,
        Rect::from_center_size(pos2(rect.min.x + 14.0, rect.center().y), Vec2::splat(11.0)),
        Icon::XmarkOctagonFill,
        theme::syntax::string(),
    );
    painter.galley(
        pos2(rect.min.x + 26.0, rect.center().y - galley.size().y / 2.0),
        galley,
        theme::text_primary(),
    );
    rect
}

/// Returns whether Retry was clicked.
fn error_banner(ui: &mut Ui, area: Rect, message: &str) -> bool {
    let font = FontId::proportional(9.0);
    let galley =
        ui.painter()
            .layout_no_wrap(message.to_owned(), font.clone(), theme::text_secondary());
    let retry = ui
        .painter()
        .layout_no_wrap(tr!("Retry").to_owned(), font, theme::SYSTEM_ACCENT);
    let width =
        (galley.size().x + retry.size().x + 8.0 + 8.0 + 16.0 + 14.0).min(area.width() - 16.0);
    let rect = Rect::from_min_size(
        pos2(area.min.x + 8.0, area.max.y - 8.0 - 22.0),
        vec2(width, 22.0),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, theme::popover());
    painter.rect_stroke(
        rect,
        4.0,
        Stroke::new(1.0, theme::border()),
        egui::StrokeKind::Inside,
    );
    icons::paint(
        painter,
        Rect::from_center_size(pos2(rect.min.x + 12.0, rect.center().y), Vec2::splat(11.0)),
        Icon::TriangleFill,
        theme::ORANGE,
    );
    painter.galley(
        pos2(rect.min.x + 24.0, rect.center().y - galley.size().y / 2.0),
        galley.clone(),
        theme::text_secondary(),
    );
    let retry_rect = Rect::from_min_size(
        pos2(rect.min.x + 24.0 + galley.size().x + 8.0, rect.min.y),
        vec2(retry.size().x + 6.0, 22.0),
    );
    painter.galley(
        pos2(retry_rect.min.x, rect.center().y - retry.size().y / 2.0),
        retry,
        theme::SYSTEM_ACCENT,
    );
    ui.interact(retry_rect, Id::unique("preview-retry"), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .clicked()
}
