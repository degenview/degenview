//! Form controls: the switch, segmented controls, the stepper and the colour well.

use super::{MEDIUM, galley, hairline, menu_frame, outline, size};
use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use eframe::egui::{
    self, Color32, Galley, Id, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};
use std::sync::Arc;

/// A macOS switch at the small control size; returns whether it was flipped.
pub fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 18.0), Sense::click());
    let response = crate::ui::accessibility::label(response, label);
    if response.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool(response.id, *on);
    paint_switch(ui.painter(), rect, t, false);
    response
}

/// A setting with its name, and its switch at the right edge. A long name wraps and the row grows.
pub fn switch_row(ui: &mut Ui, label: &str, on: &mut bool) -> egui::Response {
    const HEIGHT: f32 = 34.0;
    let width = ui.available_width();
    let words = ui.allocate_ui_with_layout(
        vec2(width - 32.0 - 16.0, HEIGHT),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.set_min_height(HEIGHT);
            ui.add(
                egui::Label::new(super::text(
                    label,
                    size::BODY,
                    super::REGULAR,
                    theme::text_primary(),
                ))
                .wrap(),
            );
        },
    );
    let slot = Rect::from_center_size(
        pos2(
            words.response.rect.left() + width - 16.0,
            words.response.rect.center().y,
        ),
        vec2(32.0, 18.0),
    );
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(slot));
    switch(&mut child, on, label)
}

/// A small segmented control that hugs its labels (`Picker` with `.segmented` style).
pub fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    options: &[(T, &str)],
    selected: &mut T,
) {
    segmented_with(ui, id, options, selected, None);
}

/// `segmented` stretched to `width`, as a `.segmented` picker fills a column.
pub fn segmented_filling<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    options: &[(T, &str)],
    selected: &mut T,
    width: f32,
) {
    segmented_with(ui, id, options, selected, Some(width));
}

fn segmented_with<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    options: &[(T, &str)],
    selected: &mut T,
    fill: Option<f32>,
) {
    let segments: Vec<Segment<T>> = options
        .iter()
        .map(|(value, label)| Segment::new(*value, label))
        .collect();
    if let Some(value) = segments_with(ui, id, &segments, *selected, true, fill) {
        *selected = value;
    }
}

/// One choice of a [`segments`] control.
#[derive(Clone, Copy, Debug)]
pub struct Segment<'a, T> {
    pub value: T,
    pub label: &'a str,
    /// What hovering it says.
    pub tooltip: Option<&'a str>,
    /// A disabled choice is dimmed and cannot be picked.
    pub enabled: bool,
}

impl<'a, T> Segment<'a, T> {
    pub fn new(value: T, label: &'a str) -> Self {
        Self {
            value,
            label,
            tooltip: None,
            enabled: true,
        }
    }

    pub fn tooltip(mut self, tooltip: &'a str) -> Self {
        self.tooltip = Some(tooltip);
        self
    }
}

/// A segmented control with a tooltip on each choice, choices and the whole control that can be
/// disabled, and a focus ring for the keyboard. Returns the choice that was picked this frame.
/// A disabled control still shows its choice, dimmed.
pub fn segments<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    options: &[Segment<'_, T>],
    selected: T,
    enabled: bool,
) -> Option<T> {
    segments_with(ui, id, options, selected, enabled, None)
}

/// [`segments`] stretched to `width`, as a field above it is wide.
pub fn segments_filling<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    options: &[Segment<'_, T>],
    selected: T,
    width: f32,
) -> Option<T> {
    segments_with(ui, id, options, selected, true, Some(width))
}

/// The room [`segments`] takes for `options`, whichever one is chosen.
pub fn segments_width<T>(ui: &Ui, options: &[Segment<'_, T>]) -> f32 {
    track_width(&segment_widths(ui, options, None))
}

fn segment_labels<T: Copy + PartialEq>(
    ui: &Ui,
    options: &[Segment<'_, T>],
    selected: T,
) -> Vec<Arc<Galley>> {
    options
        .iter()
        .map(|option| {
            let weight = if option.value == selected {
                outline::SELECTED_WEIGHT
            } else {
                MEDIUM
            };
            segment_label(ui, option.label, weight)
        })
        .collect()
}

fn segment_label(ui: &Ui, label: &str, weight: f32) -> Arc<Galley> {
    galley(
        ui,
        label,
        size::SUBHEADLINE + 1.0,
        weight,
        theme::text_primary(),
        f32::INFINITY,
    )
}

/// The width of each segment: every label measured as the chosen (bold) one, so the control does
/// not change width as the choice moves; or an equal share of `fill`.
fn segment_widths<T>(ui: &Ui, options: &[Segment<'_, T>], fill: Option<f32>) -> Vec<f32> {
    match fill {
        Some(total) => {
            let share = (total - 2.0 * outline::INSET) / options.len().max(1) as f32;
            vec![share; options.len()]
        }
        None => options
            .iter()
            .map(|option| {
                segment_label(ui, option.label, outline::SELECTED_WEIGHT)
                    .size()
                    .x
                    + 24.0
            })
            .collect(),
    }
}

/// The whole control: its segments and the inset around them.
fn track_width(widths: &[f32]) -> f32 {
    widths.iter().sum::<f32>() + 2.0 * outline::INSET
}

fn segments_with<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    options: &[Segment<'_, T>],
    selected: T,
    enabled: bool,
    fill: Option<f32>,
) -> Option<T> {
    let labels = segment_labels(ui, options, selected);
    let widths = segment_widths(ui, options, fill);
    let (track, _) =
        ui.allocate_exact_size(vec2(track_width(&widths), outline::HEIGHT), Sense::hover());
    outline::paint_track(ui.painter(), track, outline::RADIUS, outline::Wash::Rest);
    let plate_height = outline::HEIGHT - 2.0 * outline::INSET;
    let mut picked = None;
    let mut x = track.left() + outline::INSET;
    for (index, (option, galley)) in options.iter().zip(labels).enumerate() {
        let usable = enabled && option.enabled;
        let segment = outline::plate_rect(x, track.top(), widths[index], plate_height);
        let response = ui.interact(
            segment,
            id.with(index),
            if usable {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let mut response = crate::ui::accessibility::label(response, option.label);
        if let Some(tooltip) = option.tooltip {
            response = response.on_hover_text(tooltip);
        }
        if usable {
            response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        }
        let fade = if usable { 1.0 } else { 0.45 };
        if option.value == selected {
            outline::paint_plate(ui.painter(), segment, outline::PLATE_RADIUS, !enabled);
        } else if index > 0 && options[index - 1].value != selected {
            outline::paint_divider(ui.painter(), segment.left() - 0.5, segment);
        }
        if usable && response.has_focus() {
            ui.painter().rect_stroke(
                segment,
                outline::PLATE_RADIUS,
                Stroke::new(1.5, theme::text_secondary()),
                StrokeKind::Inside,
            );
        }
        ui.painter().galley(
            segment.center() - galley.size() / 2.0,
            galley,
            theme::text_primary().gamma_multiply(fade),
        );
        if usable && response.clicked() {
            picked = Some(option.value);
        }
        x += widths[index];
    }
    picked
}

/// A switch painted into `rect` with the knob `progress` (0 off, 1 on) of the way across: an
/// inset well that fills with the accent colour, and a white knob that casts a faint shadow.
/// `dimmed` fades it for a disabled control.
pub fn paint_switch(painter: &egui::Painter, rect: Rect, progress: f32, dimmed: bool) {
    let fade = if dimmed { 0.45 } else { 1.0 };
    let radius = rect.height() / 2.0;
    painter.rect_filled(rect, radius, theme::well_fill().gamma_multiply(fade));
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, hairline().gamma_multiply(fade)),
        StrokeKind::Inside,
    );
    if progress > 0.0 {
        let on = fade * progress;
        painter.rect_filled(rect, radius, theme::text_secondary().gamma_multiply(on));
        // The top edge catches a little light, so the track is not one flat colour.
        painter.hline(
            (rect.left() + radius)..=(rect.right() - radius),
            rect.top() + 1.0,
            Stroke::new(1.0, Color32::from_white_alpha(70).gamma_multiply(on)),
        );
    }
    let knob = radius - 2.0;
    let x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), progress);
    painter.circle_filled(
        pos2(x, rect.center().y + 1.0),
        knob,
        Color32::from_black_alpha(60).gamma_multiply(fade),
    );
    painter.circle_filled(
        pos2(x, rect.center().y),
        knob,
        Color32::WHITE.gamma_multiply(fade),
    );
}

/// Which chevron of a [`stepper`] was clicked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StepDirection {
    Up,
    Down,
}

/// The macOS stepper: a 16×22 capsule of up/down chevrons. Returns the value after a click,
/// clamped to `range` and moved by `step`.
pub fn stepper(
    ui: &mut Ui,
    id: Id,
    value: i64,
    range: std::ops::RangeInclusive<i64>,
    step: i64,
) -> Option<i64> {
    let delta = match stepper_arrows(ui, id)? {
        StepDirection::Up => step,
        StepDirection::Down => -step,
    };
    Some(
        value
            .saturating_add(delta)
            .clamp(*range.start(), *range.end()),
    )
    .filter(|next| *next != value)
}

/// The size of [`stepper_arrows`]' capsule.
pub const STEPPER_SIZE: egui::Vec2 = vec2(16.0, 22.0);

/// The stepper's capsule alone: reports which chevron was clicked and leaves the arithmetic to
/// the caller, for values that are not whole numbers.
pub fn stepper_arrows(ui: &mut Ui, id: Id) -> Option<StepDirection> {
    use StepDirection as Direction;
    let (rect, _) = ui.allocate_exact_size(STEPPER_SIZE, Sense::hover());
    ui.painter().rect_filled(rect, 5.0, theme::control_fill());
    ui.painter().rect_stroke(
        rect,
        5.0,
        Stroke::new(1.0, theme::separator()),
        StrokeKind::Inside,
    );
    let mut clicked = None;
    for (index, (icon, direction)) in [
        (Icon::ChevronUp, Direction::Up),
        (Icon::ChevronDown, Direction::Down),
    ]
    .into_iter()
    .enumerate()
    {
        let half = Rect::from_min_size(
            pos2(rect.min.x, rect.min.y + index as f32 * 11.0),
            vec2(16.0, 11.0),
        );
        let response = ui.interact(half, id.with(index), Sense::click());
        if response.hovered() {
            ui.painter()
                .rect_filled(half.shrink(1.0), 4.0, theme::ink(18));
        }
        icons::paint(
            ui.painter(),
            Rect::from_center_size(half.center(), Vec2::splat(7.0)),
            icon,
            theme::text_primary(),
        );
        if response.clicked() {
            clicked = Some(direction);
        }
    }
    clicked
}

/// `ColorPicker` as the macOS well: a rounded swatch (over a checkerboard when it is translucent)
/// that opens [`color_picker`](crate::ui::kit::color_picker). `color` and the colour returned when
/// it changed are straight-alpha sRGB.
///
/// The picker stays where it opened: what it edits can reflow the page (a warning appearing above
/// the swatch), and a picker that moved under a held pointer would pick another colour, reflowing
/// the page again.
pub fn color_well(
    ui: &mut Ui,
    size: Vec2,
    name: &str,
    color: [u8; 4],
    alpha: egui::color_picker::Alpha,
) -> Option<[u8; 4]> {
    let [r, g, b, a] = color;
    let shown = Color32::from_rgba_unmultiplied(r, g, b, a);
    well(ui, size, name, color, alpha, |painter, rect| {
        crate::ui::kit::color_picker::paint_swatch(painter, rect, shown, 6.0);
    })
}

/// A [`color_well`] with no colour of its own yet, which follows the price change: the swatch
/// shows both of `up_down`, and the picker starts from the rising one.
pub fn color_well_split(
    ui: &mut Ui,
    size: Vec2,
    name: &str,
    up_down: [Color32; 2],
    alpha: egui::color_picker::Alpha,
) -> Option<[u8; 4]> {
    let start = up_down[0].to_srgba_unmultiplied();
    well(ui, size, name, start, alpha, |painter, rect| {
        crate::ui::kit::color_picker::paint_split_swatch(painter, rect, up_down, 6.0);
    })
}

/// The box of a colour well, painted by `swatch`, and its picker starting at `color`.
fn well(
    ui: &mut Ui,
    size: Vec2,
    name: &str,
    color: [u8; 4],
    alpha: egui::color_picker::Alpha,
    swatch: impl FnOnce(&egui::Painter, Rect),
) -> Option<[u8; 4]> {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = crate::ui::accessibility::label(response, name)
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    swatch(ui.painter(), rect);
    if response.hovered() {
        ui.painter().rect_stroke(
            rect,
            6.0,
            Stroke::new(1.0, theme::ink(60)),
            StrokeKind::Inside,
        );
    }
    let mut picked = None;
    let anchor_id = response.id.with("picker-anchor");
    let popup_id = egui::Popup::default_response_id(&response);
    let anchor = if egui::Popup::is_id_open(ui.ctx(), popup_id) {
        ui.data_mut(|data| *data.get_temp_mut_or(anchor_id, rect))
    } else {
        // Until it opens the anchor is wherever the swatch is now.
        ui.data_mut(|data| data.insert_temp(anchor_id, rect));
        rect
    };
    // A panel of controls, not a menu: only a click outside it ends it.
    let popup = egui::Popup::from_toggle_button_response(&response)
        .anchor(anchor)
        .frame(menu_frame().inner_margin(egui::Margin::same(12)))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    crate::ui::kit::show_popup(&response, popup, |ui| {
        let mut value = color;
        if crate::ui::kit::color_picker::show(ui, &mut value, alpha) {
            picked = Some(value);
        }
    });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::kit::focus::testing::key;
    use crate::ui::render_tests::Clicker;
    use eframe::egui::{Event, Key, Modifiers, color_picker::Alpha};

    /// Draws one colour well that keeps what is picked in `color`.
    fn well(color: &mut [u8; 4]) -> impl FnMut(&mut Ui) + '_ {
        |ui| {
            if let Some(picked) =
                color_well(ui, vec2(44.0, 24.0), "Line color", *color, Alpha::OnlyBlend)
            {
                *color = picked;
            }
        }
    }

    fn select_all_and_type(typed: &str) -> Vec<Event> {
        vec![key(Key::A, Modifiers::COMMAND), Event::Text(typed.into())]
    }

    #[test]
    fn the_colour_wells_panel_stays_open_while_it_is_used() {
        let mut screen = Clicker::new(vec2(600.0, 600.0));
        let mut color = [255; 4];
        screen.frame(Vec::new(), &mut well(&mut color));
        screen.click("Line color", &mut well(&mut color));
        assert!(screen.popup_open(), "the swatch opens the picker");

        for name in [
            "Color #FF3B30",
            "Color #34C759",
            "Hex color",
            "Opacity percent",
        ] {
            screen.click(name, &mut well(&mut color));
            assert!(screen.popup_open(), "a click on {name} closed the picker");
        }
        assert_eq!(color, [52, 199, 89, 255]);

        screen.click_at(pos2(590.0, 590.0), &mut well(&mut color));
        assert!(!screen.popup_open(), "a click outside closes the picker");
    }

    #[test]
    fn opacity_taken_to_nothing_and_back_keeps_the_colour() {
        let mut screen = Clicker::new(vec2(600.0, 600.0));
        let mut color = [10, 200, 90, 255];
        screen.frame(Vec::new(), &mut well(&mut color));
        screen.click("Line color", &mut well(&mut color));
        let slider = screen.rect_of("Opacity");
        screen.click_at(
            pos2(slider.left(), slider.center().y),
            &mut well(&mut color),
        );
        screen.click_at(
            pos2(slider.right() - 0.01, slider.center().y),
            &mut well(&mut color),
        );
        assert_eq!(color, [10, 200, 90, 255]);
    }

    /// A theme editor's page: a warning appears above the swatch while the colour is bright.
    fn warning_page(color: &mut [u8; 4]) -> impl FnMut(&mut Ui) + '_ {
        |ui| {
            if color[0] > 127 {
                ui.add_space(80.0);
            }
            if let Some(picked) =
                color_well(ui, vec2(44.0, 24.0), "Line color", *color, Alpha::Opaque)
            {
                *color = picked;
            }
        }
    }

    #[test]
    fn a_page_that_reflows_as_the_colour_changes_does_not_move_the_picker() {
        let mut screen = Clicker::new(vec2(600.0, 700.0));
        let mut color = [10, 20, 30, 255];
        screen.frame(Vec::new(), &mut warning_page(&mut color));
        screen.click("Line color", &mut warning_page(&mut color));
        let square = screen.rect_of("Saturation and brightness");
        let at = square.lerp_inside(vec2(0.1, 0.1));
        let press = Event::PointerButton {
            pos: at,
            button: eframe::egui::PointerButton::Primary,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        screen.frame(
            vec![Event::PointerMoved(at), press],
            &mut warning_page(&mut color),
        );
        screen.frame(Vec::new(), &mut warning_page(&mut color));
        let held = color;
        assert!(held[0] > 127, "bright enough to show the warning: {held:?}");
        for frame in 0..6 {
            screen.frame(Vec::new(), &mut warning_page(&mut color));
            assert_eq!(
                color, held,
                "frame {frame}: the colour moved under a still pointer"
            );
            assert_eq!(screen.rect_of("Saturation and brightness"), square);
        }
    }

    #[test]
    fn the_picker_opens_at_the_swatch_wherever_it_has_moved_since() {
        let mut screen = Clicker::new(vec2(600.0, 700.0));
        let mut color = [200, 20, 30, 255];
        screen.frame(Vec::new(), &mut warning_page(&mut color));
        screen.click("Line color", &mut warning_page(&mut color));
        let first = screen.rect_of("Saturation and brightness");
        screen.click_at(pos2(590.0, 690.0), &mut warning_page(&mut color));
        assert!(!screen.popup_open());

        // Now dark: the warning is gone and the swatch sits higher.
        color = [20, 20, 30, 255];
        screen.frame(Vec::new(), &mut warning_page(&mut color));
        screen.click("Line color", &mut warning_page(&mut color));
        let second = screen.rect_of("Saturation and brightness");
        assert!(second.top() < first.top(), "{first:?} {second:?}");
    }

    #[test]
    fn what_is_typed_as_opacity_is_clamped_and_never_costs_the_colour() {
        let mut screen = Clicker::new(vec2(600.0, 600.0));
        let mut color = [10, 200, 90, 255];
        screen.frame(Vec::new(), &mut well(&mut color));
        screen.click("Line color", &mut well(&mut color));
        for (typed, opacity) in [
            ("0", 0),
            ("150", 255),
            ("-5", 0),
            ("abc", 0),
            ("50%", 128),
            ("", 128),
            ("100", 255),
        ] {
            screen.click("Opacity percent", &mut well(&mut color));
            screen.frame(select_all_and_type(typed), &mut well(&mut color));
            screen.frame(
                vec![key(Key::Enter, Modifiers::NONE)],
                &mut well(&mut color),
            );
            screen.frame(Vec::new(), &mut well(&mut color));
            assert_eq!(color, [10, 200, 90, opacity], "typed {typed:?}");
        }
    }

    #[test]
    fn a_colour_typed_in_the_well_is_kept_by_a_click_outside() {
        let mut screen = Clicker::new(vec2(600.0, 600.0));
        let mut color = [255; 4];
        screen.frame(Vec::new(), &mut well(&mut color));
        screen.click("Line color", &mut well(&mut color));
        screen.click("Hex color", &mut well(&mut color));
        screen.frame(select_all_and_type("#112233"), &mut well(&mut color));
        screen.click_at(pos2(590.0, 590.0), &mut well(&mut color));
        assert!(!screen.popup_open());
        assert_eq!(color, [0x11, 0x22, 0x33, 255]);
    }

    #[test]
    fn a_colour_typed_in_the_well_is_kept_by_a_click_on_the_swatch() {
        let mut screen = Clicker::new(vec2(600.0, 600.0));
        let mut color = [255; 4];
        screen.frame(Vec::new(), &mut well(&mut color));
        for (field, typed) in [("Hex color", "#112233"), ("Opacity percent", "50")] {
            screen.click("Line color", &mut well(&mut color));
            screen.click(field, &mut well(&mut color));
            screen.frame(select_all_and_type(typed), &mut well(&mut color));
            screen.click("Line color", &mut well(&mut color));
            assert!(!screen.popup_open(), "the swatch closes the picker");
        }
        assert_eq!(color, [0x11, 0x22, 0x33, 128]);
    }

    #[test]
    fn escape_closes_the_wells_panel_and_stops_there() {
        let mut screen = Clicker::new(vec2(600.0, 600.0));
        let mut color = [255; 4];
        let mut left_over = false;
        let mut body = |ui: &mut Ui| {
            well(&mut color)(ui);
            left_over |= ui.input(|input| input.key_pressed(Key::Escape));
        };
        screen.frame(Vec::new(), &mut body);
        screen.click("Line color", &mut body);
        screen.frame(vec![key(Key::Escape, Modifiers::NONE)], &mut body);
        screen.frame(Vec::new(), &mut body);
        assert!(!screen.popup_open());
        assert!(!left_over, "what lies under the panel saw Esc too");
    }
}
