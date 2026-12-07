//! The "Link charts" column of the chart grid menu (`ui::workspace::grid::menu`): what the charts
//! of a workspace share, the market, the timeframe and the parts of horizontal navigation.

use crate::i18n::tr;
use crate::model::ChartSyncSettings;
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, size};
use crate::ui::theme;
use eframe::egui::{self, Id, Rect, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};

const SWITCH: egui::Vec2 = vec2(32.0, 18.0);
const PADDING: f32 = 10.0;
/// Between a switch and its title.
const TITLE_GAP: f32 = 10.0;
/// The room around the "?" that answers the pointer.
const HELP: f32 = 16.0;
/// Between a title and its "?".
const HELP_GAP: f32 = 2.0;

/// One switch of the column.
struct Switch {
    id: &'static str,
    title: &'static str,
    /// What it does, in the tooltip of its "?".
    help: &'static str,
    value: fn(&mut ChartSyncSettings) -> &mut bool,
}

fn switches() -> [Switch; 4] {
    [
        Switch {
            id: "link-symbol",
            title: tr!("Sync symbol"),
            help: tr!("Changing the market of one chart changes the others."),
            value: |sync| &mut sync.symbol,
        },
        Switch {
            id: "link-timeframe",
            title: tr!("Sync timeframe"),
            help: tr!("Off, the timeframe you pick applies to the selected chart only."),
            value: |sync| &mut sync.timeframe,
        },
        Switch {
            id: "link-position",
            title: tr!("Sync horizontal position"),
            help: tr!("Panning one chart moves the others to the same point in time."),
            value: |sync| &mut sync.horizontal_position,
        },
        Switch {
            id: "link-zoom",
            title: tr!("Sync zoom level"),
            help: tr!("Zooming one chart adjusts the others."),
            value: |sync| &mut sync.horizontal_zoom,
        },
    ]
}

/// Width of the column: its longest row. The note about charts that do not follow wraps to it.
pub fn width(ui: &Ui) -> f32 {
    let measure = |text: &str, font: f32, weight| {
        kit::galley(ui, text, font, weight, theme::text_primary(), f32::INFINITY)
            .size()
            .x
    };
    let rows = switches().map(|switch| {
        SWITCH.x + TITLE_GAP + measure(switch.title, size::BODY, MEDIUM) + HELP_GAP + HELP
    });
    let widest = rows.into_iter().fold(
        measure(
            tr!("Vertical scales remain independent."),
            size::SUBHEADLINE,
            REGULAR,
        ),
        f32::max,
    );
    (widest + PADDING * 2.0).ceil()
}

/// Draws the column. Returns the settings when the user changed one.
///
/// `excluded` names the charts that cannot take part (price-based chart types); each is listed
/// with the reason, so a chart that does not follow is never a mystery.
pub fn show(
    ui: &mut Ui,
    current: ChartSyncSettings,
    excluded: &[String],
) -> Option<ChartSyncSettings> {
    let mut next = current;
    let width = width(ui);
    ui.set_width(width);
    ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.add_space(PADDING);
        ui.label(kit::text(
            tr!("Link charts"),
            size::HEADLINE,
            SEMIBOLD,
            theme::text_primary(),
        ));
    });
    ui.add_space(4.0);
    for switch in switches() {
        option(ui, width, &switch, (switch.value)(&mut next));
    }
    kit::menu_separator(ui);
    note(ui, width, tr!("Vertical scales remain independent."));
    if !excluded.is_empty() {
        note(
            ui,
            width,
            &tr!(
                "Time not linked: {charts}. Price-based chart types have no shared time.",
                charts = crate::i18n::join_list(excluded)
            ),
        );
    }
    ui.add_space(4.0);
    (next != current).then_some(next)
}

/// A caption under the options.
fn note(ui: &mut Ui, width: f32, text: &str) {
    let label = kit::paragraph(
        ui,
        text,
        size::SUBHEADLINE,
        REGULAR,
        theme::text_secondary(),
        width - PADDING * 2.0,
    );
    let (rect, _) = ui.allocate_exact_size(vec2(width, label.size().y + 2.0), Sense::hover());
    ui.painter().galley(
        pos2(rect.left() + PADDING, rect.top()),
        label,
        theme::text_secondary(),
    );
}

/// One switch with its title and a "?" saying what it does. The whole row is the control, so it can
/// be clicked anywhere and reached with the keyboard; only the "?" leaves the switch alone.
fn option(ui: &mut Ui, width: f32, switch: &Switch, on: &mut bool) {
    let title = kit::galley(
        ui,
        switch.title,
        size::BODY,
        MEDIUM,
        theme::text_primary(),
        f32::INFINITY,
    );
    let height = 8.0 + title.size().y + 8.0;
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let (name, state) = (switch.title, *on);
    response.widget_info(move || WidgetInfo::selected(Role::CheckBox, true, state, name));
    // A screen reader hears what the tooltip shows.
    ui.ctx()
        .accesskit_node_builder(response.id, |node| node.set_description(switch.help));
    if response.clicked() {
        *on = !*on;
    }
    let row = rect.shrink2(vec2(4.0, 0.0));
    if response.contains_pointer() {
        ui.painter().rect_filled(row, 6.0, kit::primary(0.06));
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            row,
            6.0,
            Stroke::new(2.0, theme::text_secondary()),
            StrokeKind::Inside,
        );
    }
    let progress = ui.ctx().animate_bool(Id::unique(switch.id), *on);
    let top = rect.top() + 8.0;
    let track = Rect::from_min_size(
        pos2(
            rect.left() + PADDING,
            top + (title.size().y - SWITCH.y) / 2.0,
        ),
        SWITCH,
    );
    paint_switch(ui, track, progress);
    let text_left = rect.left() + PADDING + SWITCH.x + TITLE_GAP;
    let help = Rect::from_center_size(
        pos2(
            text_left + title.size().x + HELP_GAP + HELP / 2.0,
            rect.center().y,
        ),
        vec2(HELP, HELP),
    );
    ui.painter()
        .galley(pos2(text_left, top), title, theme::text_primary());
    // Takes the click without a Tab stop of its own: the row is the control.
    let mark = ui.interact(help, response.id.with("help"), Sense::CLICK);
    let color = if mark.hovered() {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let question = kit::galley(ui, "?", size::SUBHEADLINE, SEMIBOLD, color, HELP);
    ui.painter()
        .galley(help.center() - question.size() / 2.0, question, color);
    mark.on_hover_text(switch.help);
}

/// The switch of [`kit::switch`], painted for a row that handles the click itself.
fn paint_switch(ui: &Ui, rect: Rect, progress: f32) {
    kit::paint_switch(ui.painter(), rect, progress, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What was drawn, as text and where.
    fn frame(
        ctx: &egui::Context,
        time: f64,
        events: Vec<egui::Event>,
        excluded: &[String],
    ) -> (Option<ChartSyncSettings>, Vec<(String, egui::Pos2)>, f32) {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 500.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        let (mut picked, mut height) = (None, 0.0);
        let mut output = ctx.run_ui(raw, |ui| {
            ui.vertical(|ui| {
                let before = ui.cursor().top();
                picked = show(ui, ChartSyncSettings::default(), excluded);
                height = ui.cursor().top() - before;
            });
        });
        output.textures_delta.clear();
        let words = output
            .shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Text(text) => Some((
                    text.galley.text().to_owned(),
                    text.pos + text.galley.size() / 2.0,
                )),
                _ => None,
            })
            .collect();
        (picked, words, height)
    }

    #[test]
    fn what_a_switch_does_is_in_the_tooltip_of_its_question_mark() {
        let ctx = egui::Context::default();
        let help = "Zooming one chart adjusts the others.";
        let (_, words, _) = frame(&ctx, 0.0, Vec::new(), &[]);
        assert!(!words.iter().any(|(text, _)| text == help), "{words:?}");
        let marks: Vec<egui::Pos2> = words
            .iter()
            .filter(|(text, _)| text == "?")
            .map(|&(_, at)| at)
            .collect();
        assert_eq!(marks.len(), switches().len());
        let mark = marks[marks.len() - 1];

        frame(&ctx, 0.1, vec![egui::Event::PointerMoved(mark)], &[]);
        let shown = (2..40).any(|step| {
            let (_, words, _) = frame(&ctx, f64::from(step) * 0.1, Vec::new(), &[]);
            words.iter().any(|(text, _)| text == help)
        });
        assert!(shown, "the tooltip appears");

        // Asking what a switch does is not flipping it.
        let button = |pressed| egui::Event::PointerButton {
            pos: mark,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        assert_eq!(frame(&ctx, 5.0, vec![button(true)], &[]).0, None);
        assert_eq!(frame(&ctx, 5.1, vec![button(false)], &[]).0, None);
    }

    #[test]
    fn the_note_about_unlinked_charts_makes_the_column_taller() {
        let ctx = egui::Context::default();
        let (_, _, plain) = frame(&ctx, 0.0, Vec::new(), &[]);
        let excluded = ["BTCUSDT (Renko)".to_owned()];
        let (_, _, noted) = frame(&ctx, 0.1, Vec::new(), &excluded);
        assert!(noted > plain);
    }
}
