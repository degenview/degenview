//! Compact, Swift-style controls for the indicators applied to a chart.

use super::card::ChartCard;
use crate::i18n::{tr, tr_n};
pub use crate::model::BuiltIn;
use crate::model::overlay::{OverlayCommand, OverlayId};
use crate::model::pine::bundled::BundledIndicator;
use crate::model::pine::script::LocalScript;
use crate::model::{EMA_PERIODS, IndicatorConfig};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::popover;
use crate::ui::kit::{self, size};
use crate::ui::theme;
use eframe::egui::{self, Color32, FontId, Galley, Rect, Sense, Ui, Vec2, pos2, vec2};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Kind {
    BuiltIn(BuiltIn),
    Script(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Add(BuiltIn),
    /// Apply a saved script to the chart, after the ones already there.
    AddScript(Arc<LocalScript>),
    /// Apply an indicator bundled with the app to the chart, after the ones already there.
    AddBundled(&'static BundledIndicator),
    ToggleVisible(Kind),
    Remove(BuiltIn),
    /// Take a script off the chart (undoable; the saved script stays).
    RemoveScript(u64),
    EmaPeriod(usize),
    /// Open (or put away) a script's settings popover, pointing at the chip `Rect`.
    ConfigureScript(u64, Rect),
    /// Ask for every point of a script again, by clicks on the chart.
    ResetPoints(u64),
    /// Select an indicator: a script then shows its points on the chart.
    Select(Kind),
    OpenIndicatorSettings,
    /// Open the Pine logs pane on a script.
    OpenPineLogs(u64),
    /// Open (or put away) a compared market's settings popover, pointing at its row `Rect` on
    /// the chart's overlay card.
    ConfigureOverlay(OverlayId, Rect),
    /// Change a compared market.
    Overlay(OverlayCommand),
}

struct Item {
    kind: Kind,
    title: String,
    visible: bool,
    error: bool,
    /// The script is still running and has been for a while, or waits for its inputs.
    busy: bool,
    /// The script waits for its inputs and is not on the chart yet: it can only be taken off.
    pending: bool,
}

/// What a chip says about its script beside the name.
#[derive(Clone, Copy, PartialEq)]
enum Mark {
    /// The last run failed.
    Warning,
    /// A slow run is in progress.
    Busy,
}

impl Mark {
    /// The side of the square the mark is drawn in.
    fn size(self) -> f32 {
        match self {
            Self::Warning => 9.0,
            Self::Busy => 10.0,
        }
    }

    fn paint(self, ui: &Ui, center: egui::Pos2) {
        let rect = Rect::from_center_size(center, Vec2::splat(self.size()));
        match self {
            Self::Warning => icons::paint(ui.painter(), rect, Icon::TriangleFill, kit::ORANGE),
            Self::Busy => LoadingIndicator::new().size(self.size()).paint_at(ui, rect),
        }
    }
}

/// The strip's items, left to right: the chart's scripts newest first, then the built-in
/// indicators in their fixed order. A script added now lands at the left and pushes the oldest
/// chips into the "+N" pill at the right. Built-ins are on/off flags with no record of when they
/// were applied, so they stay behind the scripts rather than jumping to the left when added.
fn items(config: &IndicatorConfig, card: &ChartCard) -> Vec<Item> {
    let now = Instant::now();
    // The newest first, and a script still being added is newer than any on the chart.
    let waiting = card.pending_scripts().iter().rev().map(|pending| Item {
        kind: Kind::Script(pending.id),
        title: pending.name.clone(),
        visible: true,
        error: false,
        busy: true,
        pending: true,
    });
    let scripts = card.pine_instances().iter().rev().map(|instance| Item {
        kind: Kind::Script(instance.id),
        title: instance.name.clone(),
        visible: instance.visible,
        error: card
            .pine_status(instance.id)
            .is_some_and(|status| status.error.is_some()),
        busy: card.pine_busy(instance.id, now),
        pending: false,
    });
    let built_ins = BuiltIn::ALL
        .into_iter()
        .filter(|kind| kind.applied(config))
        .map(|kind| Item {
            kind: Kind::BuiltIn(kind),
            title: kind.chip_title(config),
            visible: !kind.hidden(config),
            error: false,
            busy: false,
            pending: false,
        });
    waiting.chain(scripts).chain(built_ins).collect()
}

/// Which script's settings popover is up, as (chart id, instance id), so its chip keeps its
/// controls showing meanwhile. Instance ids are per chart, so the chart has to be part of it.
fn open_script_popover_id() -> egui::Id {
    egui::Id::new("open-script-popover")
}

pub fn set_open_script_popover(ctx: &egui::Context, script: Option<(u64, u64)>) {
    ctx.data_mut(|data| data.insert_temp(open_script_popover_id(), script));
}

fn open_script_popover(ctx: &egui::Context) -> Option<(u64, u64)> {
    ctx.data(|data| data.get_temp::<Option<(u64, u64)>>(open_script_popover_id()))
        .flatten()
}

pub fn has_items(config: &IndicatorConfig, card: &ChartCard) -> bool {
    !items(config, card).is_empty()
}

// MARK: View

/// The strip shows this many chips before folding the rest into a "+N" pill.
const VISIBLE_CHIP_LIMIT: usize = 3;
/// Capsule height and the padding either side of its content (Swift: `.frame(height: 20)`,
/// `.padding(.horizontal, 8)`).
const CAPSULE_HEIGHT: f32 = 20.0;
const CAPSULE_PADDING: f32 = 8.0;
const CHIP_TEXT_SIZE: f32 = 10.0;
const CHIP_NAME_MAX_WIDTH: f32 = 110.0;
/// A hover control is a 16pt square with a 10pt glyph, 1pt apart.
const CONTROL_SIZE: f32 = 16.0;
const CONTROL_GLYPH: f32 = 10.0;
/// What a hovered chip grows by (its eye, settings and remove controls), held back when
/// deciding how many chips fit so hovering never makes the strip refold.
const CONTROLS_RESERVE: f32 = 4.0 + 2.0 * CONTROL_SIZE + 1.0;
/// The x at a chip's right end: its slot, the glyph in it, the gap before it and the padding after.
const REMOVE_GLYPH: f32 = 8.0;
const REMOVE_PADDING: f32 = 4.0;
/// The overflow pill's chevron: its size, the room it takes after the label, the padding after it.
const PILL_CHEVRON: f32 = 8.0;
const PILL_CHEVRON_ROOM: f32 = SPACING + PILL_CHEVRON;
const PILL_END_PADDING: f32 = 6.0;
const REMOVE_ROOM: f32 = SPACING + CONTROL_SIZE;
/// The overflow list's rows, controls and size.
const LIST_WIDTH: f32 = 256.0;
const LIST_ROW: f32 = 32.0;
const LIST_BUTTON: f32 = 22.0;
const LIST_SCROLLS_FROM: usize = 8;
const LIST_MAX_HEIGHT: f32 = 300.0;
const SPACING: f32 = 4.0;

impl BuiltIn {
    pub(in crate::ui) fn icon(self) -> Icon {
        match self {
            Self::Volume => Icon::BarChart,
            Self::Ema => Icon::ChartUptrend,
            Self::Bollinger => Icon::Bands,
            Self::TrendFlips => Icon::Cycle,
        }
    }
}

impl Item {
    /// An item with a title and nothing else to say.
    #[cfg(test)]
    fn bare(kind: Kind, title: &str, visible: bool) -> Self {
        Self {
            kind,
            title: title.to_owned(),
            visible,
            error: false,
            busy: false,
            pending: false,
        }
    }

    /// The mark beside the name: a failure outranks a run in progress.
    fn mark(&self) -> Option<Mark> {
        if self.error {
            Some(Mark::Warning)
        } else if self.busy {
            Some(Mark::Busy)
        } else {
            None
        }
    }

    /// The room the mark takes after the name, gap included.
    fn mark_room(&self) -> f32 {
        self.mark().map_or(0.0, |mark| SPACING + mark.size())
    }

    fn has_settings(&self) -> bool {
        !self.pending && matches!(self.kind, Kind::Script(_) | Kind::BuiltIn(BuiltIn::Ema))
    }

    fn title_galley(&self, ui: &Ui, visible_color: Color32) -> Arc<Galley> {
        kit::galley(
            ui,
            &self.title,
            CHIP_TEXT_SIZE,
            kit::MEDIUM,
            visible_color,
            CHIP_NAME_MAX_WIDTH,
        )
    }
}

/// `Color.primary.opacity(0.7)` for a showing indicator, secondary for a hidden one.
fn name_color(visible: bool) -> Color32 {
    if visible {
        kit::primary(0.7)
    } else {
        theme::text_secondary()
    }
}

/// The resting width of a chip: its name, its mark if it has one, and the capsule padding.
fn resting_width(ui: &Ui, item: &Item) -> f32 {
    CAPSULE_PADDING
        + item.title_galley(ui, Color32::WHITE).size().x
        + item.mark_room()
        + REMOVE_ROOM
        + REMOVE_PADDING
}

/// Returns a deferred edit so the workspace can mutate the chart after drawing it.
pub fn show(
    ui: &mut Ui,
    card: &ChartCard,
    config: &IndicatorConfig,
    chart_id: u64,
) -> Option<Action> {
    let items = items(config, card);
    let mut action = None;
    ui.spacing_mut().item_spacing.x = SPACING;

    if !items.is_empty() {
        // Two chips can be open at once, the hovered one and one held open by its settings or by
        // the keyboard: room for both is kept whether or not they are, so opening one never
        // refolds the strip or pushes it past its room. A lone chip needs one.
        let open_at_once = items.len().min(2) as f32;
        let budget = ui.available_width() - open_at_once * CONTROLS_RESERVE;
        let inline = items.len().min(VISIBLE_CHIP_LIMIT);
        let pill_width = |label: &str| {
            ui.painter()
                .layout_no_wrap(
                    label.to_owned(),
                    FontId::proportional(CHIP_TEXT_SIZE),
                    Color32::WHITE,
                )
                .size()
                .x
                + CAPSULE_PADDING
                + PILL_CHEVRON_ROOM
                + PILL_END_PADDING
        };
        let widths: Vec<f32> = items.iter().map(|item| resting_width(ui, item)).collect();
        let chips_fit = {
            let chips: f32 =
                widths.iter().take(inline).sum::<f32>() + SPACING * inline.saturating_sub(1) as f32;
            let overflow = items.len() - inline;
            let pill = if overflow > 0 {
                SPACING + pill_width(&format!("+{overflow}"))
            } else {
                0.0
            };
            chips + pill <= budget
        };
        if chips_fit {
            for item in items.iter().take(inline) {
                chip(ui, item, card, config, chart_id, &mut action);
            }
            if items.len() > inline {
                let overflow = &items[inline..];
                let label = format!("+{}", overflow.len());
                let tooltip = tr_n!(
                    overflow.len(),
                    "{count} more indicator",
                    "{count} more indicators"
                );
                let pill = count_pill(ui, None, &label, &tooltip);
                overflow_list(ui, &pill, overflow, card, config, chart_id, &mut action);
            }
        } else {
            let label = items.len().to_string();
            let tooltip = tr_n!(items.len(), "{count} indicator", "{count} indicators");
            let pill = count_pill(ui, Some(Icon::ChartLine), &label, &tooltip);
            overflow_list(ui, &pill, &items, card, config, chart_id, &mut action);
        }
    }

    action
}

/// The "+N" overflow pill, or the count pill with a chart glyph that stands in for every chip
/// when they do not fit. It ends in a chevron that points up while the list is open. The returned
/// response opens the list.
fn count_pill(ui: &mut Ui, icon: Option<Icon>, label: &str, tooltip: &str) -> egui::Response {
    // The folded pill (with a chart glyph) already says what it is and has the least room.
    let chevron = icon.is_none();
    let text = kit::galley(
        ui,
        label,
        CHIP_TEXT_SIZE,
        kit::MEDIUM,
        kit::primary(0.7),
        f32::INFINITY,
    );
    let glyph = if icon.is_some() { 9.0 + SPACING } else { 0.0 };
    let (rect, response) = ui.allocate_exact_size(
        vec2(
            CAPSULE_PADDING
                + glyph
                + text.size().x
                + if chevron {
                    PILL_CHEVRON_ROOM + PILL_END_PADDING
                } else {
                    CAPSULE_PADDING
                },
            CAPSULE_HEIGHT,
        ),
        Sense::click(),
    );
    let open = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(response.id.with("overflow-open")))
        .unwrap_or(false);
    let response = crate::ui::accessibility::label(response, tooltip)
        .on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let fill = if open {
        0.15
    } else if response.hovered() {
        0.10
    } else {
        0.06
    };
    ui.painter()
        .rect_filled(rect, CAPSULE_HEIGHT / 2.0, kit::primary(fill));
    let ink = kit::primary(if open || response.hovered() { 0.9 } else { 0.7 });
    let mut x = rect.left() + CAPSULE_PADDING;
    if let Some(icon) = icon {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(x + 4.5, rect.center().y), Vec2::splat(9.0)),
            icon,
            ink,
        );
        x += glyph;
    }
    ui.painter().galley(
        pos2(x, rect.center().y - text.size().y / 2.0),
        text.clone(),
        ink,
    );
    if chevron {
        icons::paint(
            ui.painter(),
            Rect::from_center_size(
                pos2(
                    x + text.size().x + SPACING + PILL_CHEVRON / 2.0,
                    rect.center().y,
                ),
                Vec2::splat(PILL_CHEVRON),
            ),
            if open {
                Icon::ChevronUp
            } else {
                Icon::ChevronDown
            },
            theme::with_alpha(ink, 0.8),
        );
    }
    response
}

/// How an [`icon_button`] is drawn: its icon and the icon's size, the colour at rest, and whether
/// it is destructive.
struct Look {
    icon: Icon,
    glyph: f32,
    tint: Color32,
    danger: bool,
}

/// A small round icon button: `glyph` points of `icon` in `tint`, with a wash behind it under the
/// pointer (red for a `danger` button). `slot` is the hit area.
fn icon_button(ui: &mut Ui, slot: Rect, id: egui::Id, look: Look, label: &str) -> egui::Response {
    let Look {
        icon,
        glyph,
        tint,
        danger,
    } = look;
    let response = ui
        .interact(slot, id, Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::accessibility::label(response, label).on_hover_text(label);
    let hovered = response.hovered();
    if hovered {
        let wash = if danger {
            kit::RED.gamma_multiply(0.18)
        } else {
            kit::primary(0.12)
        };
        ui.painter()
            .circle_filled(slot.center(), slot.width().min(slot.height()) / 2.0, wash);
    }
    let ink = match (danger, hovered) {
        (true, true) => kit::RED,
        (_, true) => kit::primary(0.95),
        _ => tint,
    };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(slot.center(), Vec2::splat(glyph)),
        icon,
        ink,
    );
    response
}

/// What removes `item` from the chart.
fn remove_action(item: &Item) -> Action {
    match item.kind {
        Kind::BuiltIn(kind) => Action::Remove(kind),
        Kind::Script(id) => Action::RemoveScript(id),
    }
}

/// Every chip in a popover pointing at `anchor`: a header with the count, then one row per
/// indicator, built-ins before scripts, each with its controls. It stays up while a chip's
/// settings popover is open, so the indicators stay in view as they are configured; a press
/// elsewhere or Esc puts it away.
#[allow(clippy::too_many_arguments)]
fn overflow_list(
    ui: &Ui,
    anchor: &egui::Response,
    items: &[Item],
    card: &ChartCard,
    config: &IndicatorConfig,
    chart_id: u64,
    action: &mut Option<Action>,
) {
    const SIDE: f32 = 6.0;
    let ctx = ui.ctx().clone();
    let open_id = anchor.id.with("overflow-open");
    let mut open = ctx
        .data(|data| data.get_temp::<bool>(open_id))
        .unwrap_or(false);
    if anchor.clicked() {
        open = !open;
    }
    if open {
        let mut wants_the_chart = false;
        let dismissed = popover::show(
            &ctx,
            anchor.id.with("overflow"),
            anchor.rect,
            LIST_WIDTH + 2.0 * SIDE,
            SIDE as i8,
            false,
            |ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                list_header(ui, tr!("Indicators"), items.len());
                let mut picked = None;
                let rows = |ui: &mut Ui, picked: &mut Option<Action>| {
                    let group_of = |item: &Item| match item.kind {
                        Kind::BuiltIn(_) => 0,
                        Kind::Script(_) => 1,
                    };
                    let groups = (0..2)
                        .filter(|group| items.iter().any(|i| group_of(i) == *group))
                        .count();
                    for (heading, wanted) in [(tr!("Built-in"), 0), (tr!("Scripts"), 1)] {
                        let group: Vec<&Item> =
                            items.iter().filter(|i| group_of(i) == wanted).collect();
                        if group.is_empty() {
                            continue;
                        }
                        if groups > 1 {
                            kit::menu_heading(ui, heading);
                        }
                        for item in group {
                            list_row(ui, item, card, config, chart_id, picked);
                        }
                    }
                };
                if items.len() > LIST_SCROLLS_FROM {
                    egui::ScrollArea::vertical()
                        .max_height(LIST_MAX_HEIGHT)
                        .min_scrolled_height(0.0)
                        .auto_shrink([false, true])
                        .show(ui, |ui| rows(ui, &mut picked));
                } else {
                    rows(ui, &mut picked);
                }
                wants_the_chart = matches!(picked, Some(Action::ResetPoints(_)));
                // A chip's settings hang off the whole list, so the list stays in view.
                *action = match picked {
                    Some(Action::ConfigureScript(id, _)) => Some(Action::ConfigureScript(
                        id,
                        ui.min_rect().expand(SIDE + 1.0),
                    )),
                    other => other.or_else(|| action.take()),
                };
            },
        );
        if wants_the_chart
            || (dismissed && open_script_popover(&ctx).is_none_or(|(chart, _)| chart != chart_id))
        {
            open = false;
        }
    }
    ctx.data_mut(|data| data.insert_temp(open_id, open));
}

/// The list's title and how many rows it has.
fn list_header(ui: &mut Ui, title: &str, count: usize) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let title = kit::galley(
        ui,
        title,
        size::CAPTION + 2.0,
        kit::SEMIBOLD,
        theme::text_primary(),
        rect.width() - 60.0,
    );
    let left = rect.left() + 14.0;
    ui.painter().galley(
        pos2(left, rect.center().y - title.size().y / 2.0),
        title.clone(),
        theme::text_primary(),
    );
    let number = kit::galley(
        ui,
        &count.to_string(),
        CHIP_TEXT_SIZE,
        kit::MEDIUM,
        theme::text_secondary(),
        f32::INFINITY,
    );
    let badge = Rect::from_min_size(
        pos2(left + title.size().x + 6.0, rect.center().y - 8.0),
        vec2(number.size().x + 12.0, 16.0),
    );
    ui.painter().rect_filled(badge, 8.0, kit::primary(0.08));
    ui.painter().galley(
        pos2(
            badge.center().x - number.size().x / 2.0,
            badge.center().y - number.size().y / 2.0,
        ),
        number,
        theme::text_secondary(),
    );
}

/// One row of the overflow list: a glyph tile, the name, a warning if the script failed, and the
/// eye, settings and remove controls. Clicking the name does what clicking the chip's does.
fn list_row(
    ui: &mut Ui,
    item: &Item,
    card: &ChartCard,
    config: &IndicatorConfig,
    chart_id: u64,
    action: &mut Option<Action>,
) {
    let id = ui.id().with(("indicator-row", item.kind));
    let (rect, body) = ui.allocate_exact_size(vec2(ui.available_width(), LIST_ROW), Sense::click());
    let dim = if item.visible { 1.0 } else { 0.5 };
    let open = matches!(item.kind, Kind::Script(script) if open_script_popover(ui.ctx()) == Some((chart_id, script)));
    if card.selected_indicator() == Some(item.kind) {
        ui.painter()
            .rect_filled(rect, 7.0, theme::selected_tint(body.hovered()));
    } else if body.hovered() || open {
        ui.painter().rect_filled(rect, 7.0, kit::primary(0.07));
    }

    // Controls, right to left: remove, settings, eye.
    let mut x = rect.right() - 6.0;
    let mut place = |ui: &mut Ui, index: usize, icon: Icon, label: String, danger: bool| {
        let slot = Rect::from_center_size(
            pos2(x - LIST_BUTTON / 2.0, rect.center().y),
            Vec2::splat(LIST_BUTTON),
        );
        x -= LIST_BUTTON + 2.0;
        icon_button(
            ui,
            slot,
            id.with(("control", index)),
            Look {
                icon,
                glyph: 12.0,
                tint: theme::with_alpha(theme::text_secondary(), if danger { 0.7 } else { dim }),
                danger,
            },
            &label,
        )
    };
    if place(
        ui,
        2,
        Icon::Xmark,
        tr!("Remove {title}", title = item.title),
        true,
    )
    .clicked()
    {
        *action = Some(remove_action(item));
    }
    for control in control_buttons(item).into_iter().rev() {
        let response = place(
            ui,
            usize::from(matches!(
                control.action,
                Action::OpenIndicatorSettings | Action::ConfigureScript(..)
            )),
            control.icon,
            (control.describe)(&item.title),
            false,
        );
        if response.clicked() {
            *action = Some(match control.action {
                Action::ConfigureScript(id, _) => Action::ConfigureScript(id, rect),
                other => other,
            });
        }
    }
    let text_right = x - 2.0;

    // The glyph tile and the name.
    let tile = Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), Vec2::splat(22.0));
    ui.painter()
        .rect_filled(tile, 6.0, kit::primary(0.06 * dim.max(0.6)));
    icons::paint(
        ui.painter(),
        Rect::from_center_size(tile.center(), Vec2::splat(12.0)),
        match item.kind {
            Kind::BuiltIn(kind) => kind.icon(),
            Kind::Script(_) => Icon::AngleBrackets,
        },
        theme::with_alpha(theme::text_secondary(), dim.max(0.6)),
    );
    let name_left = tile.right() + 9.0;
    let name = kit::galley(
        ui,
        &item.title,
        size::BODY - 0.5,
        kit::MEDIUM,
        theme::with_alpha(theme::text_primary(), dim),
        (text_right - name_left - item.mark_room()).max(40.0),
    );
    let name_width = name.size().x;
    ui.painter().galley(
        pos2(name_left, rect.center().y - name.size().y / 2.0),
        name,
        theme::text_primary(),
    );
    if let Some(mark) = item.mark() {
        mark.paint(
            ui,
            pos2(
                name_left + name_width + SPACING + mark.size() / 2.0,
                rect.center().y,
            ),
        );
    }

    let body = crate::ui::accessibility::label(body, chip_description(item));
    if let Some(asked) = click_action(item, &body, rect) {
        *action = Some(asked);
    }
    item_context_menu(ui, &body, item, rect, card, config, action);
}

/// One applied indicator: a quiet name capsule with a small x at its right end that removes it,
/// and an eye and settings control that appear while it is hovered. A full strip stays calm.
fn chip(
    ui: &mut Ui,
    item: &Item,
    card: &ChartCard,
    config: &IndicatorConfig,
    chart_id: u64,
    action: &mut Option<Action>,
) {
    let id = ui.id().with(("indicator-chip", item.kind));
    let hovered = ui
        .ctx()
        .data(|data| data.get_temp::<bool>(id).unwrap_or(false));
    // The settings popup keeps the controls up while the pointer is inside it.
    let popup_open = matches!(item.kind, Kind::Script(script) if open_script_popover(ui.ctx()) == Some((chart_id, script)));
    let selected = card.selected_indicator() == Some(item.kind);
    let opacity = if item.visible { 1.0 } else { 0.55 };

    let name = item.title_galley(ui, name_color(item.visible));
    let buttons = control_buttons(item);
    // Selecting only tints a chip: it never changes a width, so no chip moves from under a click.
    // The keyboard gets the controls by standing on the chip, which a click never does. A chip
    // with none (a script still waiting for its inputs) never makes room for them.
    let keyboard = ui.memory(|memory| memory.focused()).is_some_and(|focus| {
        focus == id.with("name")
            || focus == id.with("remove")
            || (0..buttons.len()).any(|index| focus == id.with(("control", index)))
    });
    let controls = (hovered || popup_open || keyboard) && !buttons.is_empty();
    let controls_width = if controls {
        SPACING + buttons.len() as f32 * CONTROL_SIZE + (buttons.len() - 1) as f32
    } else {
        0.0
    };
    let content = name.size().x + item.mark_room() + controls_width + REMOVE_ROOM;
    let (rect, body) = ui.allocate_exact_size(
        vec2(CAPSULE_PADDING + content + REMOVE_PADDING, CAPSULE_HEIGHT),
        Sense::click(),
    );
    let fill = if hovered || popup_open { 0.10 } else { 0.06 };
    ui.painter()
        .rect_filled(rect, CAPSULE_HEIGHT / 2.0, kit::primary(fill * opacity));
    if selected {
        ui.painter()
            .rect_filled(rect, CAPSULE_HEIGHT / 2.0, theme::selected_tint(hovered));
    }

    // A click selects, a double click opens the settings, on the name or beside it.
    let name_rect = Rect::from_min_size(
        pos2(rect.left() + CAPSULE_PADDING, rect.top()),
        vec2(name.size().x, CAPSULE_HEIGHT),
    );
    let name_response = ui
        .interact(name_rect, id.with("name"), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let name_response = crate::ui::accessibility::label(name_response, chip_description(item));
    let mut x = name_rect.right();
    ui.painter().galley(
        pos2(name_rect.left(), rect.center().y - name.size().y / 2.0),
        name,
        name_color(item.visible),
    );
    // The chip answers the pointer as one, though the name lies over it: left and right alike.
    let clicks = body.union(name_response);
    if let Some(asked) = click_action(item, &clicks, rect) {
        *action = Some(asked);
    }
    if let Some(mark) = item.mark() {
        x += SPACING;
        mark.paint(ui, pos2(x + mark.size() / 2.0, rect.center().y));
        x += mark.size();
    }
    if controls {
        x += SPACING;
        for (index, button) in buttons.iter().enumerate() {
            let slot = Rect::from_min_size(
                pos2(
                    x + index as f32 * (CONTROL_SIZE + 1.0),
                    rect.center().y - CONTROL_SIZE / 2.0,
                ),
                Vec2::splat(CONTROL_SIZE),
            );
            let label = (button.describe)(&item.title);
            let response = icon_button(
                ui,
                slot,
                id.with(("control", index)),
                Look {
                    icon: button.icon,
                    glyph: CONTROL_GLYPH,
                    tint: kit::primary(0.85 * opacity),
                    danger: false,
                },
                &label,
            );
            if response.clicked() {
                *action = Some(match button.action.clone() {
                    // The popover points at the whole chip, not the little button.
                    Action::ConfigureScript(id, _) => Action::ConfigureScript(id, rect),
                    other => other,
                });
            }
        }
    }

    // The x: faint at rest so a strip of chips stays quiet, firmer while the chip is hovered.
    let remove = Rect::from_center_size(
        pos2(
            rect.right() - REMOVE_PADDING - CONTROL_SIZE / 2.0,
            rect.center().y,
        ),
        Vec2::splat(CONTROL_SIZE),
    );
    let strength = if controls { 0.6 } else { 0.32 };
    let label = tr!("Remove {title}", title = item.title);
    if icon_button(
        ui,
        remove,
        id.with("remove"),
        Look {
            icon: Icon::Xmark,
            glyph: REMOVE_GLYPH,
            tint: kit::primary(strength * opacity),
            danger: true,
        },
        &label,
    )
    .clicked()
    {
        *action = Some(remove_action(item));
    }

    let under_pointer = ui
        .ctx()
        .pointer_hover_pos()
        .is_some_and(|pos| rect.contains(pos));
    ui.ctx()
        .data_mut(|data| data.insert_temp(id, under_pointer));
    item_context_menu(ui, &clicks, item, rect, card, config, action);
}

struct Control {
    icon: Icon,
    /// What the control does to the indicator titled so, for its tooltip and screen readers.
    describe: fn(&str) -> String,
    action: Action,
}

/// What a click on a chip or row asks: a double click the settings, where there are any, a
/// single one to select. A script still waiting for its inputs takes neither.
fn click_action(item: &Item, response: &egui::Response, anchor: Rect) -> Option<Action> {
    if item.pending {
        return None;
    }
    if response.double_clicked() && item.has_settings() {
        return Some(match item.kind {
            Kind::Script(script) => Action::ConfigureScript(script, anchor),
            Kind::BuiltIn(_) => Action::OpenIndicatorSettings,
        });
    }
    response.clicked().then_some(Action::Select(item.kind))
}

/// What a chip says to a screen reader: whether its indicator is shown.
fn chip_description(item: &Item) -> String {
    if item.visible {
        tr!("{title}, shown", title = item.title)
    } else {
        tr!("{title}, hidden", title = item.title)
    }
}

/// The eye and, where the indicator has settings, the settings control. Removing is the x.
fn control_buttons(item: &Item) -> Vec<Control> {
    if item.pending {
        return Vec::new();
    }
    let mut buttons = vec![Control {
        icon: if item.visible {
            Icon::Eye
        } else {
            Icon::EyeSlash
        },
        describe: if item.visible {
            |title| tr!("Hide {title}", title = title)
        } else {
            |title| tr!("Show {title}", title = title)
        },
        action: Action::ToggleVisible(item.kind),
    }];
    match item.kind {
        Kind::BuiltIn(BuiltIn::Ema) => buttons.push(Control {
            icon: Icon::Sliders,
            describe: |title| tr!("Settings {title}", title = title),
            action: Action::OpenIndicatorSettings,
        }),
        Kind::Script(id) => buttons.push(Control {
            icon: Icon::Sliders,
            describe: |title| tr!("Settings {title}", title = title),
            action: Action::ConfigureScript(id, Rect::NOTHING),
        }),
        Kind::BuiltIn(_) => {}
    }
    buttons
}

/// A small section label in a menu.
pub(crate) fn menu_heading(ui: &mut Ui, title: &str) {
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(kit::text(
            title,
            size::CAPTION + 0.5,
            kit::SEMIBOLD,
            theme::text_tertiary(),
        ));
    });
    ui.add_space(2.0);
}

fn ema_menu(ui: &mut Ui, config: &IndicatorConfig, action: &mut Option<Action>) {
    ui.spacing_mut().item_spacing.y = 0.0;
    menu_heading(ui, tr!("EMA period"));
    for period in EMA_PERIODS {
        if kit::menu_item_marked(
            ui,
            Icon::Check,
            &period.to_string(),
            config.ema_period == period,
        ) {
            *action = Some(Action::EmaPeriod(period));
            ui.close();
        }
    }
}

/// The right-click menu of a chip or list row.
fn item_context_menu(
    _ui: &Ui,
    body: &egui::Response,
    item: &Item,
    chip: Rect,
    card: &ChartCard,
    config: &IndicatorConfig,
    action: &mut Option<Action>,
) {
    body.context_menu(|ui| item_menu(ui, item, chip, card, config, action));
}

fn item_menu(
    ui: &mut Ui,
    item: &Item,
    chip: Rect,
    card: &ChartCard,
    config: &IndicatorConfig,
    action: &mut Option<Action>,
) {
    ui.spacing_mut().item_spacing.y = 0.0;
    if item.pending {
        kit::menu_fit_rows(ui, &[(tr!("Remove"), None)]);
        if kit::menu_item(ui, Icon::Trash, tr!("Remove"), true, true) {
            *action = Some(remove_action(item));
            ui.close();
        }
        return;
    }
    let resettable = matches!(item.kind, Kind::Script(id) if card.has_point_inputs(id));
    let (icon, label) = if item.visible {
        (Icon::EyeSlash, tr!("Hide"))
    } else {
        (Icon::Eye, tr!("Show"))
    };
    let mut rows = vec![(label, None)];
    if matches!(item.kind, Kind::Script(_)) {
        rows.push((tr!("Settings…"), None));
        rows.extend(resettable.then(|| (tr!("Reset points…"), None)));
        rows.push((tr!("Pine logs"), None));
    }
    rows.push((tr!("Remove"), None));
    let periods = EMA_PERIODS.map(|period| period.to_string());
    if item.kind == Kind::BuiltIn(BuiltIn::Ema) {
        // Not the heading: it is smaller and starts further left than any row.
        rows.extend(periods.iter().map(|period| (period.as_str(), None)));
    }
    kit::menu_fit_rows(ui, &rows);
    if kit::menu_item(ui, icon, label, true, false) {
        *action = Some(Action::ToggleVisible(item.kind));
        ui.close();
    }
    match item.kind {
        Kind::BuiltIn(BuiltIn::Ema) => {
            kit::menu_separator(ui);
            ema_menu(ui, config, action);
        }
        Kind::Script(id) => {
            if kit::menu_item(ui, Icon::Sliders, tr!("Settings…"), true, false) {
                *action = Some(Action::ConfigureScript(id, chip));
                ui.close();
            }
            if resettable && kit::menu_item(ui, Icon::Target, tr!("Reset points…"), true, false) {
                *action = Some(Action::ResetPoints(id));
                ui.close();
            }
            if kit::menu_item(ui, Icon::DocText, tr!("Pine logs"), true, false) {
                *action = Some(Action::OpenPineLogs(id));
                ui.close();
            }
        }
        Kind::BuiltIn(_) => {}
    }
    kit::menu_separator(ui);
    if kit::menu_item(ui, Icon::Trash, tr!("Remove"), true, true) {
        *action = Some(remove_action(item));
        ui.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use degenview_market_core::DataSource;

    #[test]
    fn built_in_visibility_keeps_the_applied_chip() {
        let mut config = IndicatorConfig {
            show_ema: true,
            ..IndicatorConfig::default()
        };
        BuiltIn::Ema.toggle_visible(&mut config);
        assert!(BuiltIn::Ema.applied(&config));
        assert!(!config.drawn().show_ema);
        BuiltIn::Ema.toggle_visible(&mut config);
        assert!(config.drawn().show_ema);
    }

    #[test]
    fn strip_contains_hidden_built_ins_and_applied_scripts() {
        let config = IndicatorConfig {
            show_ema: true,
            hide_ema: true,
            ..IndicatorConfig::default()
        };
        let mut card = ChartCard::default();
        let script_id = card.add_pine_instance(None, "My script", "plot(close)");
        let items = items(&config, &card);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].kind, Kind::Script(script_id));
        assert_eq!(items[1].title, "EMA 20");
        assert!(!items[1].visible);
    }

    #[test]
    fn the_newest_script_is_leftmost_and_the_oldest_folds_first() {
        let config = IndicatorConfig {
            show_ema: true,
            ..IndicatorConfig::default()
        };
        let mut card = ChartCard::default();
        let scripts: Vec<u64> = (1..=4)
            .map(|n| card.add_pine_instance(None, &format!("Script {n}"), "plot(close)"))
            .collect();
        let kinds: Vec<_> = items(&config, &card).iter().map(|item| item.kind).collect();
        assert_eq!(
            kinds,
            vec![
                Kind::Script(scripts[3]),
                Kind::Script(scripts[2]),
                Kind::Script(scripts[1]),
                Kind::Script(scripts[0]),
                Kind::BuiltIn(BuiltIn::Ema),
            ]
        );
        // Only the first VISIBLE_CHIP_LIMIT are drawn; the rest, the oldest, are in the pill.
        assert_eq!(kinds[VISIBLE_CHIP_LIMIT..].len(), 2);
    }

    #[test]
    fn older_indicator_configs_default_to_visible() {
        let json = r#"{"show_volume":false,"show_rsi":false,"show_ema":true,"ema_period":50,"show_bollinger":false,"show_trend_flips":false}"#;
        let config: IndicatorConfig = serde_json::from_str(json).unwrap();
        assert!(config.drawn().show_ema);
        assert!(!config.hide_ema);
    }

    /// Draws the strip in a row `width` wide and returns how wide it came out.
    fn drawn_width(config: &IndicatorConfig, card: &ChartCard, width: f32) -> f32 {
        let ctx = egui::Context::default();
        let mut used = 0.0;
        for _ in 0..2 {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.allocate_ui_with_layout(
                    vec2(width, 28.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        let start = ui.cursor().left();
                        show(ui, card, config, 0);
                        used = ui.min_rect().right() - start;
                    },
                );
            });
            output.textures_delta.clear();
        }
        used
    }

    #[test]
    fn the_strip_draws_empty_full_folded_and_squeezed_and_never_overflows_its_row() {
        let empty = IndicatorConfig::default();
        let full = IndicatorConfig {
            show_volume: true,
            show_ema: true,
            show_bollinger: true,
            show_trend_flips: true,
            hide_bollinger: true,
            ..IndicatorConfig::default()
        };
        let mut card = ChartCard::default();
        card.add_pine_instance(None, "A very long script name indeed", "plot(close)");
        for (config, width) in [
            (&empty, 200.0),
            (&full, 520.0),
            (&full, 260.0),
            (&full, 120.0),
            (&full, 64.0),
        ] {
            let used = drawn_width(config, &card, width);
            assert!(used <= width + 0.5, "{used} overflows a {width} row");
        }
    }

    #[test]
    fn the_x_removes_a_built_in_or_a_script_and_every_chip_has_one() {
        let item = |kind| Item::bare(kind, "x", true);
        assert_eq!(
            remove_action(&item(Kind::BuiltIn(BuiltIn::Bollinger))),
            Action::Remove(BuiltIn::Bollinger)
        );
        assert_eq!(
            remove_action(&item(Kind::Script(7))),
            Action::RemoveScript(7)
        );
        // The x is part of a chip's resting width, so the strip's fit maths leaves room for it.
        let ctx = egui::Context::default();
        let mut width = 0.0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            width = resting_width(ui, &item(Kind::Script(1)));
            let name = item(Kind::Script(1))
                .title_galley(ui, Color32::WHITE)
                .size()
                .x;
            assert!(width >= name + CAPSULE_PADDING + REMOVE_ROOM);
        });
        output.textures_delta.clear();
        assert!(width > 0.0);
    }

    #[test]
    fn clicking_the_count_pill_opens_a_list_with_every_indicator_and_its_controls() {
        use crate::ui::render_tests::Screen;
        let config = IndicatorConfig {
            show_volume: true,
            show_ema: true,
            show_bollinger: true,
            show_trend_flips: true,
            ..IndicatorConfig::default()
        };
        let mut card = ChartCard::default();
        card.add_pine_instance(Some("a".into()), "Squeeze Momentum", "plot(close)");
        let mut screen = Screen::new(egui::vec2(560.0, 420.0));
        let mut picked = None;
        let mut frame = |screen: &mut Screen, events: Vec<egui::Event>| {
            screen.run(events, |ui| {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    if let Some(action) = show(ui, &card, &config, 1) {
                        picked = Some(action);
                    }
                });
            })
        };
        let last = frame(&mut screen, Vec::new());
        let pill = text_pos(&last, "+2").expect("two chips fold into a pill");
        let click = |pressed| egui::Event::PointerButton {
            pos: pill,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut screen, vec![egui::Event::PointerMoved(pill)]);
        frame(&mut screen, vec![click(true)]);
        frame(&mut screen, vec![click(false)]);
        let mut last = frame(&mut screen, Vec::new());
        for _ in 0..3 {
            last = frame(&mut screen, Vec::new());
        }
        for wanted in ["Indicators", "BB", "Trend Flips", "Squeeze Momentum"] {
            assert!(text_pos(&last, wanted).is_some(), "the list shows {wanted}");
        }
        assert_eq!(picked, None, "opening the list changes nothing");
    }

    #[test]
    fn a_right_click_on_the_name_opens_the_menu_with_the_ema_periods() {
        use crate::ui::render_tests::Screen;
        let card = ChartCard::default();
        let config = IndicatorConfig {
            show_ema: true,
            ..IndicatorConfig::default()
        };
        let mut screen = Screen::new(egui::vec2(420.0, 380.0));
        let frame = |screen: &mut Screen, events: Vec<egui::Event>| {
            screen.run(events, |ui| {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    show(ui, &card, &config, 1);
                });
            })
        };
        let last = frame(&mut screen, Vec::new());
        let name = text_pos(&last, "EMA 20").expect("the chip");
        frame(&mut screen, vec![egui::Event::PointerMoved(name)]);
        for pressed in [true, false] {
            let press = egui::Event::PointerButton {
                pos: name,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(&mut screen, vec![press]);
        }
        let mut last = frame(&mut screen, Vec::new());
        for _ in 0..4 {
            last = frame(&mut screen, Vec::new());
        }
        let words = Screen::words(&last);
        for wanted in ["Hide", "EMA period", "200", "Remove"] {
            assert!(words.iter().any(|word| word == wanted), "{words:?}");
        }
        assert_eq!(Screen::truncated_text(&last), Vec::<String>::new());
        screen.save("ema-menu", last);
    }

    #[test]
    fn a_hovered_chip_beside_a_selected_one_stays_within_the_strips_room() {
        use crate::ui::render_tests::Screen;
        let config = IndicatorConfig::default();
        for width in (120..420).step_by(4) {
            let width = width as f32;
            let mut card = ChartCard::default();
            let first = card.add_pine_instance(None, "Squeeze Momentum", "plot(close)");
            card.add_pine_instance(None, "Trend", "plot(close)");
            card.set_selected_indicator(Some(Kind::Script(first)));
            let mut screen = Screen::new(egui::vec2(width, 120.0));
            // One frame: what it drew, and how far the strip's right edge is past its room.
            let frame = |screen: &mut Screen, events: Vec<egui::Event>| {
                let mut past = 0.0;
                let output = screen.run(events, |ui| {
                    let room = ui.max_rect().right();
                    let strip = ui.horizontal(|ui| {
                        show(ui, &card, &config, 1);
                    });
                    past = strip.response.rect.right() - room;
                });
                (output, past)
            };
            frame(&mut screen, Vec::new());
            let (last, _) = frame(&mut screen, Vec::new());
            let Some(other) = text_pos(&last, "Trend") else {
                continue;
            };
            frame(&mut screen, vec![egui::Event::PointerMoved(other)]);
            let mut past = 0.0;
            for _ in 0..20 {
                past = frame(&mut screen, Vec::new()).1;
            }
            assert!(past <= 0.5, "{width}: {past} past its room");
        }
    }

    #[test]
    fn a_double_click_on_another_chip_than_the_selected_one_opens_its_settings() {
        use crate::ui::render_tests::Screen;
        // All along the name: a chip that slid left would put its eye under the right end.
        for across in (-32..=32).step_by(8) {
            let mut card = ChartCard::default();
            // The newest chip stands leftmost: the selection is to the left of the chip clicked.
            let clicked = card.add_pine_instance(None, "Trend Follower", "plot(close)");
            let selected = card.add_pine_instance(None, "Squeeze Momentum", "plot(close)");
            card.set_selected_indicator(Some(Kind::Script(selected)));
            let config = IndicatorConfig::default();
            let mut screen = Screen::new(egui::vec2(700.0, 120.0));
            // Each frame here is a tenth of a second: room for those between the two clicks.
            screen
                .ctx
                .options_mut(|options| options.input_options.max_double_click_delay = 1.0);
            let mut asked = Vec::new();
            let mut frame = |screen: &mut Screen, card: &mut ChartCard, events| {
                let mut now = None;
                let output = screen.run(events, |ui| {
                    ui.horizontal(|ui| {
                        now = show(ui, card, &config, 1);
                    });
                });
                // As the workspace does with a selection.
                if let Some(Action::Select(kind)) = &now {
                    card.set_selected_indicator(Some(*kind));
                }
                asked.extend(now);
                output
            };
            let name =
                |output: &egui::FullOutput| text_pos(output, "Trend Follower").expect("the chip");
            frame(&mut screen, &mut card, Vec::new());
            let rest = name(&frame(&mut screen, &mut card, Vec::new()));
            // Onto the chip, then to the spot once it has opened.
            let moved = vec![egui::Event::PointerMoved(rest)];
            frame(&mut screen, &mut card, moved);
            frame(&mut screen, &mut card, Vec::new());
            let at =
                name(&frame(&mut screen, &mut card, Vec::new())) + egui::vec2(across as f32, 0.0);
            let moved = vec![egui::Event::PointerMoved(at)];
            frame(&mut screen, &mut card, moved);
            for _ in 0..2 {
                for pressed in [true, false] {
                    let press = egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    };
                    frame(&mut screen, &mut card, vec![press]);
                }
                // A person's second click comes frames later, on whatever stands there by then.
                for _ in 0..2 {
                    frame(&mut screen, &mut card, Vec::new());
                }
            }
            assert_eq!(asked.len(), 2, "{across}: {asked:?}");
            assert_eq!(asked[0], Action::Select(Kind::Script(clicked)), "{across}");
            assert!(
                matches!(asked[1], Action::ConfigureScript(id, _) if id == clicked),
                "{across}: {asked:?}"
            );
        }
    }

    #[test]
    fn selecting_moves_no_chip_and_the_keyboard_opens_one_by_standing_on_it() {
        use crate::ui::render_tests::Screen;
        let mut card = ChartCard::default();
        // The newest chip stands leftmost: what opens it moves the older one.
        card.add_pine_instance(None, "Trend Follower", "plot(close)");
        let first = card.add_pine_instance(None, "Squeeze Momentum", "plot(close)");
        let config = IndicatorConfig::default();
        let mut screen = Screen::new(egui::vec2(700.0, 120.0));
        let frame = |screen: &mut Screen, card: &ChartCard, events: Vec<egui::Event>| {
            screen.run(events, |ui| {
                ui.horizontal(|ui| {
                    show(ui, card, &config, 1);
                });
            })
        };
        let second = |output: &egui::FullOutput| text_pos(output, "Trend Follower").expect("chip");
        frame(&mut screen, &card, Vec::new());
        let rest = second(&frame(&mut screen, &card, Vec::new()));
        card.set_selected_indicator(Some(Kind::Script(first)));
        frame(&mut screen, &card, Vec::new());
        assert_eq!(second(&frame(&mut screen, &card, Vec::new())), rest);

        let tab = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let opened = (0..4).any(|_| {
            frame(&mut screen, &card, vec![tab.clone()]);
            second(&frame(&mut screen, &card, Vec::new())).x > rest.x
        });
        assert!(opened, "Tab onto the first chip shows its controls");
    }

    #[test]
    fn a_chip_under_the_keyboard_and_one_under_the_pointer_both_fit() {
        use crate::ui::render_tests::Screen;
        let config = IndicatorConfig::default();
        for width in (120..420).step_by(4) {
            let width = width as f32;
            let mut card = ChartCard::default();
            card.add_pine_instance(None, "Trend", "plot(close)");
            card.add_pine_instance(None, "Squeeze Momentum", "plot(close)");
            let mut screen = Screen::new(egui::vec2(width, 120.0));
            let frame = |screen: &mut Screen, events: Vec<egui::Event>| {
                let mut past = 0.0;
                let output = screen.run(events, |ui| {
                    let room = ui.max_rect().right();
                    let strip = ui.horizontal(|ui| {
                        show(ui, &card, &config, 1);
                    });
                    past = strip.response.rect.right() - room;
                });
                (output, past)
            };
            frame(&mut screen, Vec::new());
            let (last, _) = frame(&mut screen, Vec::new());
            let Some(other) = text_pos(&last, "Trend") else {
                continue;
            };
            // Tab onto the leftmost chip's name, then the pointer onto the other chip.
            let tab = egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            for _ in 0..2 {
                frame(&mut screen, vec![tab.clone()]);
                frame(&mut screen, Vec::new());
            }
            let other = text_pos(&frame(&mut screen, Vec::new()).0, "Trend").unwrap_or(other);
            frame(&mut screen, vec![egui::Event::PointerMoved(other)]);
            let mut past = 0.0;
            for _ in 0..20 {
                past = frame(&mut screen, Vec::new()).1;
            }
            assert!(past <= 0.5, "{width}: {past} past its room");
        }
    }

    #[test]
    fn selecting_a_chip_never_folds_the_strip() {
        use crate::ui::render_tests::Screen;
        let config = IndicatorConfig::default();
        let name = "Squeeze Momentum";
        let shown = |width: f32, selected: bool| {
            let mut card = ChartCard::default();
            let id = card.add_pine_instance(None, name, "plot(close)");
            card.set_selected_indicator(selected.then_some(Kind::Script(id)));
            let mut screen = Screen::new(egui::vec2(width, 120.0));
            let frame = |screen: &mut Screen| {
                screen.run(Vec::new(), |ui| {
                    ui.horizontal(|ui| {
                        show(ui, &card, &config, 1);
                    });
                })
            };
            frame(&mut screen);
            text_pos(&frame(&mut screen), name).is_some()
        };
        for width in (80..400).step_by(4) {
            let width = width as f32;
            assert_eq!(shown(width, false), shown(width, true), "{width}");
        }
    }

    #[test]
    fn a_click_on_a_name_selects_and_a_double_click_opens_the_settings() {
        use crate::ui::render_tests::Screen;
        let mut card = ChartCard::default();
        let id = card.add_pine_instance(None, "Squeeze Momentum", "plot(close)");
        let config = IndicatorConfig::default();
        let mut screen = Screen::new(egui::vec2(560.0, 120.0));
        let mut asked = Vec::new();
        let mut frame = |screen: &mut Screen, events: Vec<egui::Event>| {
            screen.run(events, |ui| {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    asked.extend(show(ui, &card, &config, 1));
                });
            })
        };
        let last = frame(&mut screen, Vec::new());
        let name = text_pos(&last, "Squeeze Momentum").expect("the chip");
        let press = |pressed| egui::Event::PointerButton {
            pos: name,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut screen, vec![egui::Event::PointerMoved(name)]);
        frame(&mut screen, Vec::new());
        for _ in 0..2 {
            frame(&mut screen, vec![press(true)]);
            frame(&mut screen, vec![press(false)]);
        }
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert_eq!(asked[0], Action::Select(Kind::Script(id)));
        assert!(
            matches!(asked[1], Action::ConfigureScript(script, _) if script == id),
            "{asked:?}"
        );
    }

    #[test]
    fn a_waiting_scripts_chip_stays_put_under_the_pointer_and_its_x_removes_it() {
        use crate::ui::chart::card::{PendingScript, SetupView};
        use crate::ui::render_tests::Screen;
        let mut card = ChartCard::default();
        card.set_setup_view(SetupView {
            pending: vec![PendingScript {
                id: 7,
                name: "Waiting".into(),
                overlay: true,
            }],
            pick: None,
            press_spent: false,
        });
        let config = IndicatorConfig::default();
        let mut screen = Screen::new(egui::vec2(560.0, 120.0));
        let asked = std::cell::RefCell::new(Vec::new());
        let frame = |screen: &mut Screen, events: Vec<egui::Event>| {
            screen.run(events, |ui| {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    asked.borrow_mut().extend(show(ui, &card, &config, 1));
                });
            })
        };
        let last = frame(&mut screen, Vec::new());
        let name = text_pos(&last, "Waiting").expect("the chip");
        frame(&mut screen, vec![egui::Event::PointerMoved(name)]);
        let mut hovered = frame(&mut screen, Vec::new());
        for _ in 0..3 {
            hovered = frame(&mut screen, Vec::new());
        }
        assert_eq!(
            text_pos(&hovered, "Waiting"),
            Some(name),
            "it does not move"
        );

        // The x sits at the chip's right end, past the name and its loading mark: clicking
        // along the chip, nothing happens before it.
        for step in 1..120 {
            let at = name + egui::vec2(step as f32, 0.0);
            frame(&mut screen, vec![egui::Event::PointerMoved(at)]);
            for pressed in [true, false] {
                frame(
                    &mut screen,
                    vec![egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    }],
                );
            }
            if !asked.borrow().is_empty() {
                break;
            }
        }
        assert_eq!(*asked.borrow(), [Action::RemoveScript(7)]);
    }

    #[test]
    fn a_failure_outranks_a_run_in_progress_and_each_takes_room() {
        let mut item = Item::bare(Kind::Script(1), "Script", true);
        assert_eq!(item.mark_room(), 0.0);
        item.busy = true;
        assert!(item.mark() == Some(Mark::Busy));
        assert_eq!(item.mark_room(), SPACING + 10.0);
        item.error = true;
        assert!(item.mark() == Some(Mark::Warning));
        assert_eq!(item.mark_room(), SPACING + 9.0);
    }

    #[test]
    fn chip_titles_and_controls_follow_the_indicator() {
        let item = |kind, visible| Item::bare(kind, "x", visible);
        assert_eq!(
            control_buttons(&item(Kind::BuiltIn(BuiltIn::Bollinger), true)).len(),
            1
        );
        assert_eq!(
            control_buttons(&item(Kind::BuiltIn(BuiltIn::Ema), true)).len(),
            2
        );
        assert_eq!(control_buttons(&item(Kind::Script(1), true)).len(), 2);
        assert_eq!(
            control_buttons(&item(Kind::Script(1), false))[0].action,
            Action::ToggleVisible(Kind::Script(1))
        );
        assert!(item(Kind::Script(1), true).has_settings());
        assert!(!item(Kind::BuiltIn(BuiltIn::Bollinger), true).has_settings());
    }

    fn text_pos(output: &egui::FullOutput, wanted: &str) -> Option<egui::Pos2> {
        fn walk(shape: &egui::Shape, wanted: &str) -> Option<egui::Pos2> {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == wanted => {
                    Some(text.pos + text.galley.size() / 2.0)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| walk(shape, wanted)),
                _ => None,
            }
        }
        output
            .shapes
            .iter()
            .find_map(|clipped| walk(&clipped.shape, wanted))
    }

    /// The strip at rest, with a chip hovered, and with the overflow list open, as pictures. Run by
    /// hand with `DEGENVIEW_GALLERY_DIR` set.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_strip() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        if gallery_dir().is_none() {
            return;
        }
        let config = IndicatorConfig {
            show_volume: true,
            show_ema: true,
            show_bollinger: true,
            show_trend_flips: true,
            hide_bollinger: true,
            ..IndicatorConfig::default()
        };
        let mut card = ChartCard::default();
        card.add_pine_instance(Some("a".into()), "Squeeze Momentum", "plot(close)");
        card.add_pine_instance(Some("b".into()), "Liquidity Sweeps Pro", "plot(close)");
        let mut screen = Screen::new(egui::vec2(560.0, 420.0));
        let frame = |screen: &mut Screen, events: Vec<egui::Event>| {
            screen.run(events, |ui| {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    show(ui, &card, &config, 1);
                });
            })
        };
        let mut last = frame(&mut screen, Vec::new());
        for _ in 0..3 {
            last = frame(&mut screen, Vec::new());
        }
        screen.save("strip-rest", last);

        let mut last = frame(&mut screen, Vec::new());
        let first = text_pos(&last, "Vol").expect("first chip");
        last = frame(&mut screen, vec![egui::Event::PointerMoved(first)]);
        for _ in 0..3 {
            last = frame(&mut screen, Vec::new());
        }
        screen.save("strip-hover", last);

        let mut last = frame(
            &mut screen,
            vec![egui::Event::PointerMoved(egui::pos2(500.0, 300.0))],
        );
        let pill = text_pos(&last, "+4").expect("overflow pill");
        let click = |pressed| egui::Event::PointerButton {
            pos: pill,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&mut screen, vec![egui::Event::PointerMoved(pill)]);
        frame(&mut screen, vec![click(true)]);
        frame(&mut screen, vec![click(false)]);
        for _ in 0..4 {
            last = frame(&mut screen, Vec::new());
        }
        screen.save("strip-overflow", last);
    }

    fn card_comparing(symbols: &[&str]) -> ChartCard {
        use crate::model::overlay::OverlayList;
        use crate::model::overlay::feed::{OverlayFeed, OverlayStatus};
        let main = degenview_market_core::InstrumentId::new(DataSource::Binance, "BTCUSDT");
        let mut list = OverlayList::new();
        for symbol in symbols {
            list.add(
                &main,
                degenview_market_core::InstrumentId::new(DataSource::Binance, *symbol),
                None,
            );
        }
        let feeds = (0..list.len())
            .map(|_| OverlayFeed::empty(OverlayStatus::Ready))
            .collect();
        let mut card = ChartCard::default();
        card.set_overlays(list, feeds, 1, DataSource::Binance, "BTCUSDT");
        card
    }

    #[test]
    fn compared_markets_are_not_chips() {
        // They are rows of the chart's overlay card (with the eye, settings and remove), so the
        // strip lists only the indicators and scripts however many markets are compared.
        let config = IndicatorConfig {
            show_ema: true,
            ..IndicatorConfig::default()
        };
        let symbols: Vec<String> = (0..60).map(|n| format!("S{n}USDT")).collect();
        let refs: Vec<&str> = symbols.iter().map(String::as_str).collect();
        let mut card = card_comparing(&refs);
        let script = card.add_pine_instance(None, "My script", "plot(close)");
        let kinds: Vec<_> = items(&config, &card).iter().map(|item| item.kind).collect();
        assert_eq!(
            kinds,
            vec![Kind::Script(script), Kind::BuiltIn(BuiltIn::Ema)]
        );
        for width in [600.0, 140.0, 64.0] {
            let used = drawn_width(&config, &card, width);
            assert!(used <= width + 0.5, "{used} overflows a {width} row");
        }
    }
}
