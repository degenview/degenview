//! The Fibonacci and Gann tools' pages of the properties dialog: the switches of their Style page and
//! the Levels page, where every list of levels is edited the same way (switch, ratio, colour, look,
//! reorder, remove) and a level is added or the tool's own set restored.
//!
//! Every control here is one the drawing honours: a tool shows exactly the controls its
//! [`Features`](crate::model::fib::Features) list.

use super::rows::{Page, color_well, toggle_row};
use super::{DrawingProperties, Icon, Id, Ui, card, number_field, picker_row};
use crate::i18n::tr;
use crate::model::Tool;
use crate::model::chart::kind::LineDash;
use crate::model::drawings::style::{
    DrawingStyle, HorizontalAlign, MAX_LEVEL_RATIO, VerticalAlign,
};
use crate::model::fib;
use crate::model::fib::Caption;
use crate::model::fib::style::{FibLevel, FibStyle, LevelSet};
use crate::ui::{icons, kit, theme};
use eframe::egui::{self, Align, Layout};

/// The widest a ratio field is: room for `-100.000`.
const RATIO_WIDTH: f32 = 52.0;
/// The font sizes a label may have.
const FONT_SIZES: std::ops::RangeInclusive<f64> = 8.0..=72.0;
/// The width a level's caption (`8x1`, `1.5x0`) is given.
const CAPTION_WIDTH: f32 = 38.0;

/// What a level's row asks for besides editing the level in place.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RowAction {
    Up,
    Down,
    Remove,
}

/// The tool's features, or none for a tool that is not a Fibonacci or Gann one.
fn features(tool: Tool) -> Option<crate::model::fib::Features> {
    crate::model::fib::features_of(tool)
}

impl DrawingProperties {
    /// The style's Fibonacci part, as the drawing is drawn: its own, or the tool's defaults.
    fn fib_style_of(&self, style: &DrawingStyle) -> FibStyle {
        style
            .fib
            .or_else(|| FibStyle::for_tool(self.tool))
            .unwrap_or_default()
    }

    /// The switches of the Style page that belong to a Fibonacci or Gann tool: its levels' colours
    /// and scale, its labels, and whatever else it alone has.
    pub(super) fn fib_style_cards(
        &mut self,
        ui: &mut Ui,
        page: &mut Page,
        style: &mut DrawingStyle,
    ) {
        let Some(features) = features(self.tool) else {
            return;
        };
        let mut fib = self.fib_style_of(style);
        page.section(ui, tr!("Levels"), None);
        toggle_row(
            ui,
            Icon::Palette,
            tr!("Use one color"),
            tr!("Draw every level in the line color."),
            &mut style.use_one_color,
        );
        if features.trend_line {
            toggle_row(
                ui,
                Icon::LineTrend,
                tr!("Trend line"),
                tr!("The line joining the anchors."),
                &mut fib.trend_line,
            );
        }
        if features.reverse {
            toggle_row(
                ui,
                Icon::ArrowUpRight,
                tr!("Reverse"),
                tr!("Flip the drawing round its anchors."),
                &mut fib.reverse,
            );
        }
        if features.log_levels {
            toggle_row(
                ui,
                Icon::PriceScale,
                tr!("Levels based on log scale"),
                tr!("On a logarithmic chart, space levels by the ratio of the prices."),
                &mut fib.log_levels,
            );
        }
        if features.full_circles {
            toggle_row(
                ui,
                Icon::Circle,
                tr!("Full circles"),
                tr!("Draw each arc as a whole circle."),
                &mut fib.full_circles,
            );
        }
        if features.counterclockwise {
            toggle_row(
                ui,
                Icon::Repeat,
                tr!("Counterclockwise"),
                tr!("Turn the other way round."),
                &mut fib.counterclockwise,
            );
        }
        if !features.second_fill.is_empty() {
            toggle_row(
                ui,
                Icon::RectFill,
                features.second_fill.text(),
                tr!("A second background, behind the other set of levels."),
                &mut fib.second_fill,
            );
        }
        if !features.grid.is_empty() {
            card::card(ui, Icon::Hash, features.grid.text(), None, |ui| {
                color_well(ui, tr!("Grid color"), &mut fib.grid.color);
                card::switch(ui, &mut fib.grid.enabled);
            });
        }
        if features.scale {
            let max = f64::from(crate::model::fib::style::MAX_SCALE);
            if let Some(scale) = card::card(
                ui,
                Icon::Ruler,
                tr!("Price per bar"),
                Some(tr!("Zero takes it from the two anchors.")),
                |ui| {
                    number_field(
                        ui,
                        Id::unique("fib-scale"),
                        f64::from(fib.scale),
                        0.1,
                        0.0..=max,
                        4,
                    )
                },
            ) {
                fib.scale = scale as f32;
            }
        }
        if features.readout {
            toggle_row(
                ui,
                Icon::InfoCircle,
                tr!("Ranges and ratio"),
                tr!("Show the time range, the price range and their ratio."),
                &mut fib.readout,
            );
        }

        if features.labels {
            page.section(ui, tr!("Labels"), None);
            toggle_row(
                ui,
                Icon::Hash,
                tr!("Levels"),
                tr!("Print each level's value."),
                &mut fib.show_labels,
            );
            if features.percent && fib.show_labels {
                toggle_row(
                    ui,
                    Icon::Percent,
                    tr!("Percents"),
                    tr!("Print values as percentages."),
                    &mut fib.as_percent,
                );
            }
            if features.prices {
                toggle_row(
                    ui,
                    Icon::Banknote,
                    tr!("Prices"),
                    tr!("Print each level's price."),
                    &mut fib.show_prices,
                );
            }
            if features.align {
                let horizontal: Vec<(HorizontalAlign, &str)> = HorizontalAlign::ALL
                    .iter()
                    .map(|align| (*align, align.label()))
                    .collect();
                picker_row(
                    ui,
                    Icon::ArrowLeftRight,
                    tr!("Label position"),
                    None,
                    &horizontal,
                    &mut fib.label_h,
                );
                let vertical: Vec<(VerticalAlign, &str)> = VerticalAlign::ALL
                    .iter()
                    .map(|align| (*align, align.label()))
                    .collect();
                picker_row(
                    ui,
                    Icon::ChevronUpDown,
                    tr!("Label placement"),
                    Some(tr!("Bottom puts the text on the line, top under it.")),
                    &vertical,
                    &mut fib.label_v,
                );
            }
            if features.sides {
                for (title, value) in [
                    (tr!("Left labels"), &mut fib.sides.left),
                    (tr!("Right labels"), &mut fib.sides.right),
                    (tr!("Top labels"), &mut fib.sides.top),
                    (tr!("Bottom labels"), &mut fib.sides.bottom),
                ] {
                    toggle_row(ui, Icon::Tag, title, "", value);
                }
            }
            if let Some(size) = card::card(ui, Icon::TextFormat, tr!("Font size"), None, |ui| {
                number_field(
                    ui,
                    Id::unique("fib-font-size"),
                    f64::from(style.text.size),
                    1.0,
                    FONT_SIZES,
                    0,
                )
            }) {
                style.text.size = size as f32;
            }
        }
        style.fib = Some(fib);
    }

    /// The Levels page: each list of the tool, its levels one to a row.
    pub(super) fn fib_levels_page(&mut self, ui: &mut Ui) {
        let Some(features) = features(self.tool) else {
            return;
        };
        let mut style = self.style();
        let before = style;
        let mut fib = self.fib_style_of(&style);
        let mut page = Page::new(true);
        let lists = features.lists;
        let captions = features.captions;
        if !lists[0].is_empty() {
            let list = (lists[0].text(), captions[0]);
            edit_list(ui, &mut page, 0, list, &mut fib.levels, false);
        }
        if !lists[1].is_empty() {
            let list = (lists[1].text(), captions[1]);
            edit_list(ui, &mut page, 1, list, &mut fib.second, false);
        }
        if !lists[2].is_empty() {
            let list = (lists[2].text(), captions[2]);
            edit_list(ui, &mut page, 2, list, &mut fib.third, features.corners);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if kit::push_button(ui, Some(Icon::Undo), tr!("Restore defaults"), true).clicked() {
                fib.restore_levels(self.tool);
            }
        });
        style.fib = Some(fib);
        if style != before {
            self.set_style(style);
        }
    }
}

/// One list of levels: a heading, a row for each level, and the button that adds another.
fn edit_list<const N: usize>(
    ui: &mut Ui,
    page: &mut Page,
    list: usize,
    (title, caption): (&str, Caption),
    levels: &mut LevelSet<N>,
    corners: bool,
) {
    page.titled_section(ui, title, None);
    let count = levels.len();
    let mut action: Option<(usize, RowAction)> = None;
    for (index, level) in levels.as_mut_slice().iter_mut().enumerate() {
        let row = Row {
            id: (list, index),
            position: (index, count),
            caption,
            corners,
        };
        if let Some(asked) = level_row(ui, row, level) {
            action = Some((index, asked));
        }
    }
    match action {
        Some((index, RowAction::Remove)) => levels.remove(index),
        Some((index, RowAction::Up)) => levels.shift(index, -1),
        Some((index, RowAction::Down)) => levels.shift(index, 1),
        None => {}
    }
    ui.horizontal(|ui| {
        let add = kit::push_button(ui, Some(Icon::Plus), tr!("Add level"), !levels.is_full());
        if add.clicked() && !levels.is_full() {
            levels.push(levels.next_level());
        }
    });
}

/// Where a level's row is and what it shows beside the ratio.
#[derive(Clone, Copy)]
struct Row {
    id: (usize, usize),
    /// Its place in its list, and the list's length.
    position: (usize, usize),
    caption: Caption,
    /// An arc: which corner it is about is a choice of its own.
    corners: bool,
}

/// One level on one row: shown or not, its ratio, its colour, its look and where it is in the list.
fn level_row(ui: &mut Ui, row: Row, level: &mut FibLevel) -> Option<RowAction> {
    let mut action = None;
    let id = Id::unique(("fib-level", row.id.0, row.id.1));
    kit::card_frame(false)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                card::switch(ui, &mut level.enabled);
                let name = match row.caption {
                    Caption::None => None,
                    Caption::Angle => Some(fib::gann::angle_label(level.ratio)),
                    Caption::Arc => Some(fib::gann::arc_label(level)),
                };
                if let Some(name) = name {
                    ui.add_sized(
                        [CAPTION_WIDTH, 22.0],
                        egui::Label::new(kit::text(
                            name,
                            11.5,
                            kit::SEMIBOLD,
                            theme::text_secondary(),
                        )),
                    );
                }
                let max = f64::from(MAX_LEVEL_RATIO);
                if let Some(ratio) = number_field_row(ui, id, level.ratio, max) {
                    level.ratio = ratio;
                }
                color_well(ui, tr!("Level color"), &mut level.color);
                if let Some(asked) = look_chip(ui, id, level, row.position) {
                    action = Some(asked);
                }
                if row.corners {
                    let label = if level.alt { tr!("Far") } else { tr!("Near") };
                    if kit::value_chip(ui, label, level.alt)
                        .on_hover_text(tr!("The corner the arc is centred on"))
                        .clicked()
                    {
                        level.alt = !level.alt;
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let color = theme::text_secondary();
                    if icons::button(ui, Icon::Trash, 22.0, color, tr!("Remove level")).clicked() {
                        action = Some(RowAction::Remove);
                    }
                });
            });
        });
    action
}

fn number_field_row(ui: &mut Ui, id: Id, ratio: f32, max: f64) -> Option<f32> {
    crate::ui::chart::settings::style::number_field_sized(
        ui,
        id.with("ratio"),
        f64::from(ratio),
        0.05,
        -max..=max,
        3,
        RATIO_WIDTH,
    )
    .map(|value| value as f32)
}

/// The chip that shows a level's thickness and opens the menu where it, its line style and its
/// place in the list are set.
fn look_chip(
    ui: &mut Ui,
    id: Id,
    level: &mut FibLevel,
    (position, count): (usize, usize),
) -> Option<RowAction> {
    let width = level.width;
    let text = match level.dash {
        LineDash::Solid => tr!("{width}px", width = width),
        LineDash::Dashed => tr!("{width}px dashed", width = width),
        LineDash::Dotted => tr!("{width}px dotted", width = width),
    };
    let mut action = None;
    let chip = kit::value_chip(ui, &text, false);
    kit::show_popup(&chip, kit::menu_popup(&chip), |ui| {
        kit::menu_scope(ui, 0.0);
        kit::menu_fit_rows(
            ui,
            &[
                (tr!("Thickness"), None),
                (tr!("Line style"), None),
                (tr!("Dashed"), None),
                (tr!("Dotted"), None),
                (tr!("Move down"), None),
            ],
        );
        kit::menu_heading(ui, tr!("Thickness"));
        ui.horizontal(|ui| {
            ui.add_space(14.0);
            let max = f64::from(crate::model::drawings::style::MAX_STROKE_WIDTH);
            if let Some(width) = number_field(
                ui,
                id.with("width"),
                f64::from(level.width),
                1.0,
                1.0..=max,
                0,
            ) {
                level.width = width as f32;
            }
        });
        kit::menu_separator(ui);
        kit::menu_heading(ui, tr!("Line style"));
        for dash in LineDash::ALL {
            if kit::menu_item_marked(
                ui,
                Icon::Check,
                crate::model::labels::line_dash(dash),
                level.dash == dash,
            ) {
                level.dash = dash;
            }
        }
        kit::menu_separator(ui);
        if kit::menu_item(ui, Icon::ChevronUp, tr!("Move up"), position > 0, false) {
            action = Some(RowAction::Up);
            ui.close();
        }
        if kit::menu_item(
            ui,
            Icon::ChevronDown,
            tr!("Move down"),
            position + 1 < count,
            false,
        ) {
            action = Some(RowAction::Down);
            ui.close();
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::kit::focus::testing::key;
    use crate::ui::render_tests::Clicker;
    use eframe::egui::{Event, Key, Modifiers, Ui, pos2, vec2};

    /// Draws one level's chip that edits `level`.
    fn chip(level: &mut FibLevel) -> impl FnMut(&mut Ui) + '_ {
        |ui| {
            look_chip(ui, Id::unique("level"), level, (0, 2));
        }
    }

    #[test]
    fn a_levels_look_menu_stays_open_while_it_is_used() {
        let mut screen = Clicker::new(vec2(600.0, 600.0));
        let mut level = FibLevel {
            width: 7.0,
            ..FibLevel::default()
        };
        screen.frame(Vec::new(), &mut chip(&mut level));
        screen.click_at(pos2(20.0, 10.0), &mut chip(&mut level));
        assert!(screen.popup_open(), "the chip opens its menu");

        screen.click("7", &mut chip(&mut level));
        assert!(screen.popup_open(), "the thickness field closed the menu");
        let typed = vec![key(Key::A, Modifiers::COMMAND), Event::Text("3".into())];
        screen.frame(typed, &mut chip(&mut level));
        screen.click_text(
            crate::model::labels::line_dash(LineDash::Dotted),
            &mut chip(&mut level),
        );
        assert!(screen.popup_open(), "choosing a line style closed the menu");

        screen.click_at(pos2(590.0, 590.0), &mut chip(&mut level));
        assert!(!screen.popup_open(), "a click outside closes the menu");
        assert_eq!((level.width, level.dash), (3.0, LineDash::Dotted));
    }

    #[test]
    fn a_thickness_typed_is_kept_by_a_click_on_the_chip() {
        let mut screen = Clicker::new(vec2(600.0, 600.0));
        let mut level = FibLevel {
            width: 7.0,
            ..FibLevel::default()
        };
        screen.frame(Vec::new(), &mut chip(&mut level));
        screen.click_at(pos2(20.0, 10.0), &mut chip(&mut level));
        screen.click("7", &mut chip(&mut level));
        let typed = vec![key(Key::A, Modifiers::COMMAND), Event::Text("3".into())];
        screen.frame(typed, &mut chip(&mut level));
        screen.click_at(pos2(20.0, 10.0), &mut chip(&mut level));
        assert!(!screen.popup_open(), "the chip closes its menu");
        assert_eq!(level.width, 3.0);
    }
}
