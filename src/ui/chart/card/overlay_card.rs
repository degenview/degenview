//! The card of compared markets that shows under the OHLC box while the pointer is on the chart:
//! one row per market (colour, name, the value at the crosshair), and on a hovered row the market's
//! eye, settings and remove. It replaces the chips the markets used to have next to the ticker.
//!
//! The card is shown while the crosshair is, and stays while the pointer is on the card itself
//! (which takes the pointer from the plot, so the crosshair goes) or while a market's settings
//! popover is up. For that it remembers, per chart, the bar and the place it was last drawn at.
//!
//! Nothing here edits a chart: every control answers with a [`CardAction`].

use super::overlays::{LineState, OverlayFrame, OverlayLine};
use super::{ChartCard, READOUT_MARGIN, READOUT_PAD, READOUT_ROW_GAP, View, truncated};
use crate::i18n::tr;
use crate::model::overlay::feed::OverlayStatus;
use crate::model::overlay::{Move, OverlayCommand, OverlayId, OverlayScale, ScaleChoice};
use crate::ui::chart::indicator_action::Action;
use crate::ui::icons::{self, Icon};
use crate::ui::{chart::settings::overlay_popover, kit, theme};
use eframe::egui::{
    self, Align2, Color32, Context, FontId, Id, Painter, Pos2, Rect, Sense, Stroke, StrokeKind, Ui,
    Vec2, vec2,
};

/// The space between two control buttons. A button is as tall as a row, so the card is as tall as
/// the OHLC box above it when it holds one market.
const CONTROL_GAP: f32 = 2.0;
/// The card's rows are at most this many characters of a market's name.
const NAME_CHARS: usize = 18;

/// What the card remembers between frames of one chart.
#[derive(Clone, Copy)]
struct Memo {
    /// The pass the crosshair last drew the card in (`Context::cumulative_pass_nr`).
    pass: u64,
    /// The bar the crosshair was on, among the bars in view.
    index: usize,
    /// Where the card's top sits: under the OHLC box.
    top: f32,
    /// The card as last drawn, to know when the pointer is on it.
    rect: Option<Rect>,
    /// The row whose menu is open. The menu covers the row, so neither the pointer nor the
    /// crosshair is left to keep the card up, and a card not drawn takes its menu with it.
    menu: Option<OverlayId>,
}

fn memo_id(chart_id: u64) -> Id {
    Id::unique(("overlay-card", chart_id))
}

/// The crosshair is on `index`: the card shows there, `top` under the readout above it.
pub(super) fn remember(ctx: &Context, chart_id: u64, index: usize, top: f32) {
    let last = ctx.data(|data| data.get_temp::<Memo>(memo_id(chart_id)));
    // Read before taking the data lock: the context's own lock is not reentrant.
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|data| {
        data.insert_temp(
            memo_id(chart_id),
            Memo {
                pass,
                index,
                top,
                rect: last.and_then(|memo| memo.rect),
                menu: last.and_then(|memo| memo.menu),
            },
        );
    });
}

/// Where the card was last drawn on `chart_id`, for the tests that put the pointer around it.
#[cfg(test)]
pub(super) fn card_rect(ctx: &Context, chart_id: u64) -> Option<Rect> {
    ctx.data(|data| data.get_temp::<Memo>(memo_id(chart_id)))
        .and_then(|memo| memo.rect)
}

/// What a control of the card asks for.
pub(super) type CardAction = Action;

/// What the card reports after a frame.
#[derive(Default)]
pub(super) struct CardResult {
    pub action: Option<CardAction>,
    /// The pointer is on the card, so the plot under it sees none.
    pub on_card: bool,
    /// Where the card ends, while it is up.
    pub bottom: Option<f32>,
}

/// What a row's buttons report.
#[derive(Default)]
struct RowControls {
    action: Option<CardAction>,
    /// The pointer is on one of the buttons.
    hovered: bool,
}

struct Row<'a> {
    line: &'a OverlayLine<'a>,
    name: String,
    value: String,
    /// Not drawn: hidden by the user, or cannot be on this chart.
    dim: bool,
}

impl ChartCard {
    /// Draws the card and answers its controls. `plot` is the part of the plot under the header.
    pub(super) fn overlay_card(
        &self,
        ui: &mut Ui,
        chart_id: u64,
        plot: Rect,
        view: &View,
        frame: &OverlayFrame,
    ) -> CardResult {
        if frame.lines.is_empty() {
            return CardResult::default();
        }
        let ctx = ui.ctx().clone();
        let memo = ctx.data(|data| data.get_temp::<Memo>(memo_id(chart_id)));
        let open = overlay_popover::open(&ctx).filter(|(chart, _)| *chart == chart_id);
        let shown = memo.is_some_and(|memo| {
            memo.pass == ctx.cumulative_pass_nr()
                || memo.rect.is_some_and(|rect| ui.rect_contains_pointer(rect))
                || open.is_some()
                || memo.menu.is_some()
        });
        let Some(memo) = memo.filter(|_| shown) else {
            self.forget_card(&ctx, chart_id);
            return CardResult::default();
        };

        let painter = ui.painter().clone();
        let mode = view.scale.mode;
        let format = self.appearance.price_format();
        let rows: Vec<Row> = frame
            .lines
            .iter()
            .map(|line| {
                let dim = line.state != LineState::Drawn
                    && !matches!(
                        line.state,
                        LineState::Waiting | LineState::NoOverlap | LineState::NoBaseline
                    );
                let value = if line.state == LineState::Hidden {
                    "hidden".to_owned()
                } else {
                    line.values
                        .get(memo.index)
                        .copied()
                        .flatten()
                        .map_or_else(|| "—".to_owned(), |value| line.text(value, mode, format))
                };
                Row {
                    line,
                    name: truncated(&line.overlay.name(), NAME_CHARS),
                    value,
                    dim,
                }
            })
            .collect();

        let font = FontId::monospace(10.0);
        let width_of = |text: &str| {
            painter
                .layout_no_wrap(text.to_owned(), font.clone(), Color32::WHITE)
                .size()
                .x
        };
        // A row is as tall as the OHLC box's text, so the card is as tall as that box with one
        // market on it, and a control button is as tall as its row.
        let row_h = painter
            .layout_no_wrap("0".into(), font.clone(), Color32::WHITE)
            .size()
            .y;
        let controls_width = 3.0 * row_h + 2.0 * CONTROL_GAP;
        let pad = READOUT_PAD;
        let stride = row_h + READOUT_ROW_GAP;
        let room = (plot.bottom() - memo.top - 8.0 - 2.0 * pad.y + READOUT_ROW_GAP) / stride;
        let fit = room.floor().max(1.0) as usize;
        let more = rows.len().saturating_sub(fit);
        let shown_rows = if more > 0 {
            fit.saturating_sub(1).max(1)
        } else {
            rows.len()
        };
        let more = rows.len() - shown_rows;
        let name_width = rows
            .iter()
            .take(shown_rows)
            .map(|row| width_of(&row.name))
            .fold(0.0, f32::max);
        let value_width = rows
            .iter()
            .take(shown_rows)
            .map(|row| width_of(&row.value))
            .fold(0.0, f32::max);
        // The room for the controls is only there while the pointer is on the card (or a settings
        // popover is up): at rest the card is as wide as its text. The pointer is on the narrow card
        // before it widens and on the wide one until it leaves, so the width cannot flip-flop.
        let pointer_on_card = memo.rect.is_some_and(|rect| ui.rect_contains_pointer(rect));
        let on_card = pointer_on_card || open.is_some() || memo.menu.is_some();
        let controls_room = if on_card { 8.0 + controls_width } else { 0.0 };
        let lines = shown_rows + usize::from(more > 0);
        let inner = Vec2::new(
            12.0 + name_width + 8.0 + value_width + controls_room,
            lines as f32 * row_h + lines.saturating_sub(1) as f32 * READOUT_ROW_GAP,
        );
        let origin = Pos2::new(plot.left() + READOUT_MARGIN, memo.top + 4.0);
        let card = Rect::from_min_size(origin, inner + pad * 2.0);
        ctx.data_mut(|data| {
            data.insert_temp(
                memo_id(chart_id),
                Memo {
                    rect: Some(card),
                    ..memo
                },
            );
        });

        painter.rect(
            card,
            4.0,
            theme::chrome().gamma_multiply(0.94),
            Stroke::new(1.0, theme::border()),
            StrokeKind::Inside,
        );
        // The card takes the pointer: a press on it must not pan the chart under it.
        let _ = ui.interact(
            card,
            memo_id(chart_id).with("card"),
            Sense::click_and_drag(),
        );

        let mut action = None;
        let mut menu = None;
        let count = self.overlay_list().len();
        let own_scales: Vec<(OverlayId, String)> = self
            .overlay_list()
            .iter()
            .filter_map(|overlay| match overlay.scale {
                OverlayScale::Own(group) if group == overlay.id => {
                    Some((overlay.id, overlay.name()))
                }
                _ => None,
            })
            .collect();
        for (n, row) in rows.iter().take(shown_rows).enumerate() {
            let overlay = row.line.overlay;
            let id = overlay.id;
            let top = origin.y + pad.y + n as f32 * stride;
            let row_rect = Rect::from_min_size(
                Pos2::new(origin.x + 2.0, top - READOUT_ROW_GAP / 2.0),
                vec2(card.width() - 4.0, row_h + READOUT_ROW_GAP),
            );
            let response = ui
                .interact(
                    row_rect,
                    memo_id(chart_id).with(("row", id)),
                    Sense::click(),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            // Its settings or its menu are open: the row stays marked while the pointer is on them.
            let held = open == Some((chart_id, id)) || memo.menu == Some(id);
            let hovered = ui.rect_contains_pointer(row_rect) || held;
            if hovered {
                painter.rect_filled(row_rect, 3.0, theme::ink(if held { 18 } else { 10 }));
            }
            self.paint_row(
                &painter,
                row,
                &font,
                (origin.x + pad.x, top),
                (name_width, row_h),
            );
            let mut on_control = false;
            if hovered {
                let controls =
                    self.row_controls(ui, chart_id, row_rect, overlay.visible, id, row_h);
                action = action.or(controls.action);
                on_control = controls.hovered;
            }
            if response.clicked() && action.is_none() {
                action = Some(Action::ConfigureOverlay(id, row_rect));
            }
            // The row's tooltip stays up while the pointer is anywhere in the row, and egui shows one
            // tooltip per layer, so over a button it would hide the button's own.
            if !on_control {
                response.clone().on_hover_text(self.row_note(row));
            }
            let first = n == 0;
            let last = n + 1 == count;
            let scale = overlay.scale;
            let visible = overlay.visible;
            let others: Vec<_> = own_scales
                .iter()
                .filter(|(other, _)| *other != id)
                .cloned()
                .collect();
            let labels = menu_labels(visible, &others);
            let rows_for_menu: Vec<(&str, Option<&str>)> =
                labels.iter().map(|label| (label.as_str(), None)).collect();
            let mut chosen = None;
            let shown_menu = kit::fitted_context_menu(ui, &response, &rows_for_menu, |ui| {
                chosen = row_menu(ui, id, visible, scale, first, last, &others, row_rect);
            });
            if shown_menu.is_some() {
                menu = Some(id);
            }
            action = action.or(chosen);
        }
        ctx.data_mut(|data| {
            if let Some(memo) = data.get_temp::<Memo>(memo_id(chart_id)) {
                data.insert_temp(memo_id(chart_id), Memo { menu, ..memo });
            }
        });
        if more > 0 {
            let y = origin.y + pad.y + shown_rows as f32 * stride + row_h / 2.0;
            painter.text(
                Pos2::new(origin.x + pad.x, y),
                Align2::LEFT_CENTER,
                tr!("+{count} more", count = more),
                font,
                theme::text_secondary(),
            );
        }
        CardResult {
            action,
            on_card: pointer_on_card,
            bottom: Some(card.bottom()),
        }
    }

    /// The card goes: its place is forgotten so a pointer near it later does not keep it.
    fn forget_card(&self, ctx: &Context, chart_id: u64) {
        if let Some(memo) = ctx.data(|data| data.get_temp::<Memo>(memo_id(chart_id)))
            && memo.rect.is_some()
        {
            ctx.data_mut(|data| data.insert_temp(memo_id(chart_id), Memo { rect: None, ..memo }));
        }
    }

    /// Dot, name and value of one row.
    fn paint_row(
        &self,
        painter: &Painter,
        row: &Row,
        font: &FontId,
        (left, top): (f32, f32),
        (name_width, row_h): (f32, f32),
    ) {
        let mid = top + row_h / 2.0;
        let color = if row.dim {
            theme::text_tertiary()
        } else {
            row.line.color()
        };
        painter.circle_filled(Pos2::new(left + 3.0, mid), 3.0, color);
        painter.text(
            Pos2::new(left + 12.0, mid),
            Align2::LEFT_CENTER,
            &row.name,
            font.clone(),
            if row.dim {
                theme::text_secondary()
            } else {
                theme::text_primary()
            },
        );
        painter.text(
            Pos2::new(left + 12.0 + name_width + 8.0, mid),
            Align2::LEFT_CENTER,
            &row.value,
            font.clone(),
            color,
        );
    }

    /// Eye, settings and remove at the right end of a hovered row.
    fn row_controls(
        &self,
        ui: &mut Ui,
        chart_id: u64,
        row: Rect,
        visible: bool,
        id: OverlayId,
        control: f32,
    ) -> RowControls {
        let mut result = RowControls::default();
        let controls = [
            (
                if visible { Icon::Eye } else { Icon::EyeSlash },
                if visible { tr!("Hide") } else { tr!("Show") },
                Action::Overlay(OverlayCommand::SetVisible(id, !visible)),
            ),
            (
                Icon::Sliders,
                tr!("Settings"),
                Action::ConfigureOverlay(id, row),
            ),
            (
                Icon::Xmark,
                tr!("Remove"),
                Action::Overlay(OverlayCommand::Remove(id)),
            ),
        ];
        let mut x = row.right() - 6.0 - (3.0 * control + 2.0 * CONTROL_GAP);
        for (n, (icon, label, wanted)) in controls.into_iter().enumerate() {
            let rect = Rect::from_min_size(
                Pos2::new(x, row.center().y - control / 2.0),
                Vec2::splat(control),
            );
            x += control + CONTROL_GAP;
            let response = ui.interact(
                rect,
                memo_id(chart_id).with(("control", id, n)),
                Sense::click(),
            );
            let response = crate::ui::accessibility::label(response, label)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(label);
            let fill = if response.is_pointer_button_down_on() {
                theme::ink(26)
            } else if response.hovered() {
                theme::ink(14)
            } else {
                Color32::TRANSPARENT
            };
            let painter = ui.painter();
            painter.rect_filled(rect, 5.0, fill);
            icons::paint(
                painter,
                Rect::from_center_size(rect.center(), Vec2::splat(control * 0.75)),
                icon,
                theme::text_secondary(),
            );
            result.hovered |= response.hovered();
            if response.clicked() {
                result.action = Some(wanted);
            }
        }
        result
    }

    /// What a row's tooltip says: the market, where it comes from and how its data is doing.
    fn row_note(&self, row: &Row) -> String {
        let overlay = row.line.overlay;
        let mut note = tr!(
            "{name} · {source}",
            name = overlay.name(),
            source = overlay
                .instrument
                .source
                .name_beside(&overlay.instrument.symbol)
        );
        let status = match &row.line.state {
            LineState::Waiting => Some(tr!("waiting to load").to_owned()),
            LineState::NoOverlap => Some(tr!("no data in view").to_owned()),
            LineState::NoBaseline => Some(tr!("nothing to start from yet").to_owned()),
            LineState::Blocked(reason) => Some(reason.to_string()),
            LineState::Unsupported => {
                Some(tr!("not available on price-based chart types").to_owned())
            }
            LineState::Hidden | LineState::Drawn => None,
        };
        if let Some(status) = status {
            note = tr!("{note} — {status}", note = note, status = status);
        }
        if let Some(OverlayStatus::Error(message)) =
            self.overlay_feed(overlay.id).map(|feed| &feed.status)
        {
            note = tr!(
                "{note} — could not load: {message}",
                note = note,
                message = message
            );
        }
        note
    }
}

/// Every label a row's menu can show, for measuring it: the menu is as wide as its longest row.
fn menu_labels(visible: bool, others: &[(OverlayId, String)]) -> Vec<String> {
    let mut labels: Vec<String> = [
        if visible { tr!("Hide") } else { tr!("Show") },
        tr!("Settings…"),
        tr!("Move to its own pane"),
        tr!("Chart's scale"),
        tr!("Its own scale"),
        tr!("Bring to front"),
        tr!("Bring forward"),
        tr!("Send backward"),
        tr!("Send to back"),
        tr!("Remove"),
    ]
    .map(str::to_owned)
    .to_vec();
    labels.extend(
        others
            .iter()
            .map(|(_, name)| tr!("Scale of {name}", name = name)),
    );
    labels
}

/// The right-click menu of a row: show or hide, its settings, its scale and place in the drawing
/// order, and remove.
#[allow(clippy::too_many_arguments)]
fn row_menu(
    ui: &mut Ui,
    id: OverlayId,
    visible: bool,
    scale: OverlayScale,
    first: bool,
    last: bool,
    others: &[(OverlayId, String)],
    row: Rect,
) -> Option<CardAction> {
    let mut action = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    let (icon, label) = if visible {
        (Icon::EyeSlash, tr!("Hide"))
    } else {
        (Icon::Eye, tr!("Show"))
    };
    if kit::menu_item(ui, icon, label, true, false) {
        action = Some(Action::Overlay(OverlayCommand::SetVisible(id, !visible)));
        ui.close();
    }
    if kit::menu_item(ui, Icon::Sliders, tr!("Settings…"), true, false) {
        action = Some(Action::ConfigureOverlay(id, row));
        ui.close();
    }
    if kit::menu_item(
        ui,
        Icon::RectBottom,
        tr!("Move to its own pane"),
        true,
        false,
    ) {
        action = Some(Action::OverlayToPane(id));
        ui.close();
    }
    let mut send = |ui: &mut Ui, command: OverlayCommand| {
        action = Some(Action::Overlay(command));
        ui.close();
    };
    kit::menu_separator(ui);
    kit::menu_heading(ui, tr!("Scale"));
    let own = scale == OverlayScale::Own(id);
    let shared = matches!(scale, OverlayScale::Own(group) if group != id);
    if kit::menu_item_marked(
        ui,
        Icon::Check,
        tr!("Chart's scale"),
        scale == OverlayScale::Main,
    ) {
        send(ui, OverlayCommand::SetScale(id, ScaleChoice::Main));
    }
    if kit::menu_item_marked(ui, Icon::Check, tr!("Its own scale"), own) {
        send(ui, OverlayCommand::SetScale(id, ScaleChoice::Own));
    }
    for (other, name) in others {
        let marked = shared && scale == OverlayScale::Own(*other);
        if kit::menu_item_marked(
            ui,
            Icon::Check,
            &tr!("Scale of {name}", name = name),
            marked,
        ) {
            send(
                ui,
                OverlayCommand::SetScale(id, ScaleChoice::SharedWith(*other)),
            );
        }
    }
    kit::menu_separator(ui);
    kit::menu_heading(ui, tr!("Visual order"));
    for (label, to, enabled) in [
        (tr!("Bring to front"), Move::ToFront, !last),
        (tr!("Bring forward"), Move::Forward, !last),
        (tr!("Send backward"), Move::Backward, !first),
        (tr!("Send to back"), Move::ToBack, !first),
    ] {
        if kit::menu_item(ui, Icon::ArrowUp, label, enabled, false) {
            send(ui, OverlayCommand::Move(id, to));
        }
    }
    kit::menu_separator(ui);
    if kit::menu_item(ui, Icon::Trash, tr!("Remove"), true, true) {
        send(ui, OverlayCommand::Remove(id));
    }
    action
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_is_as_wide_as_its_longest_row() {
        let ctx = egui::Context::default();
        crate::ui::theme::install_offscreen(&ctx);
        let width = |others: &[(OverlayId, String)]| {
            let labels = menu_labels(true, others);
            let rows: Vec<(&str, Option<&str>)> =
                labels.iter().map(|l| (l.as_str(), None)).collect();
            let mut width = 0.0;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                width = kit::menu_width_for_rows(ui, &rows, 0.0);
            });
            output.textures_delta.clear();
            width
        };
        let long = [(
            OverlayId(9),
            "A very long decentralised pair name / WETH".to_owned(),
        )];
        assert!(
            menu_labels(true, &long)
                .iter()
                .any(|l| l.starts_with("Scale of A very long"))
        );
        assert!(
            width(&long) > width(&[]) + 40.0,
            "a long row widens the menu"
        );
        assert!(
            width(&[]) < 180.0 + 24.0,
            "and a short one is not padded to a guess"
        );
        assert!(menu_labels(true, &[]).contains(&"Hide".to_owned()));
        assert!(menu_labels(false, &[]).contains(&"Show".to_owned()));
    }
}
