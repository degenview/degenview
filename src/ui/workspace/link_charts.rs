//! The "Link charts" popover: what the charts of a workspace share, the market, the timeframe and
//! the parts of horizontal navigation. The toolbar owns the button; this draws what opens from it.

use crate::i18n::tr;
use crate::model::ChartSyncSettings;
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, size};
use crate::ui::theme;
use eframe::egui::{self, Id, Rect, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2};

/// Width of the popover's content.
pub const WIDTH: f32 = 288.0;
const SWITCH: egui::Vec2 = vec2(32.0, 18.0);
const PADDING: f32 = 10.0;

/// What the toolbar button says, for its tooltip and its accessibility name.
pub fn summary(settings: ChartSyncSettings) -> &'static str {
    if !settings.timeframe {
        return tr!("Link charts: separate timeframes");
    }
    match (
        settings.symbol,
        settings.horizontal_position,
        settings.horizontal_zoom,
    ) {
        (false, false, false) => tr!("Link charts"),
        (false, true, false) => tr!("Link charts: position"),
        (false, false, true) => tr!("Link charts: zoom"),
        (false, true, true) => tr!("Link charts: position and zoom"),
        (true, false, false) => tr!("Link charts: symbol"),
        (true, true, false) => tr!("Link charts: symbol and position"),
        (true, false, true) => tr!("Link charts: symbol and zoom"),
        (true, true, true) => tr!("Link charts: symbol, position and zoom"),
    }
}

/// Draws the popover's content. Returns the settings when the user changed one.
///
/// `excluded` names the charts that cannot take part (price-based chart types); each is listed
/// with the reason, so a chart that does not follow is never a mystery.
pub fn show(
    ui: &mut Ui,
    current: ChartSyncSettings,
    excluded: &[String],
) -> Option<ChartSyncSettings> {
    let mut next = current;
    ui.set_width(WIDTH);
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
    option(
        ui,
        "link-symbol",
        tr!("Sync symbol"),
        tr!("Changing the market of one chart changes the others."),
        &mut next.symbol,
    );
    option(
        ui,
        "link-timeframe",
        tr!("Sync timeframe"),
        tr!("Off, the timeframe you pick applies to the selected chart only."),
        &mut next.timeframe,
    );
    option(
        ui,
        "link-position",
        tr!("Sync horizontal position"),
        tr!("Panning one chart moves the others to the same point in time."),
        &mut next.horizontal_position,
    );
    option(
        ui,
        "link-zoom",
        tr!("Sync zoom level"),
        tr!("Zooming one chart adjusts the others."),
        &mut next.horizontal_zoom,
    );
    kit::menu_separator(ui);
    note(ui, tr!("Vertical scales remain independent."));
    if !excluded.is_empty() {
        note(
            ui,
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
fn note(ui: &mut Ui, text: &str) {
    let label = kit::paragraph(
        ui,
        text,
        size::SUBHEADLINE,
        REGULAR,
        theme::text_secondary(),
        WIDTH - PADDING * 2.0,
    );
    let (rect, _) = ui.allocate_exact_size(vec2(WIDTH, label.size().y + 2.0), Sense::hover());
    ui.painter().galley(
        pos2(rect.left() + PADDING, rect.top()),
        label,
        theme::text_secondary(),
    );
}

/// One switch with its title and what it does. The whole row is the control, so it can be
/// clicked anywhere and reached with the keyboard.
fn option(ui: &mut Ui, id: &'static str, title: &str, detail: &str, on: &mut bool) {
    let text_left = PADDING + SWITCH.x + 10.0;
    let text_width = WIDTH - text_left - PADDING;
    let title_galley = kit::galley(
        ui,
        title,
        size::BODY,
        MEDIUM,
        theme::text_primary(),
        text_width,
    );
    let detail_galley = kit::paragraph(
        ui,
        detail,
        size::SUBHEADLINE,
        REGULAR,
        theme::text_secondary(),
        text_width,
    );
    let height = 8.0 + title_galley.size().y + 2.0 + detail_galley.size().y + 8.0;
    let (rect, response) = ui.allocate_exact_size(vec2(WIDTH, height), Sense::click());
    let (name, state) = (title.to_owned(), *on);
    response.widget_info(move || WidgetInfo::selected(Role::CheckBox, true, state, name.clone()));
    if response.clicked() {
        *on = !*on;
    }
    let row = rect.shrink2(vec2(4.0, 0.0));
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(row, 6.0, kit::primary(0.06));
    }
    if response.has_focus() {
        painter.rect_stroke(
            row,
            6.0,
            Stroke::new(2.0, theme::text_secondary()),
            StrokeKind::Inside,
        );
    }
    let progress = ui.ctx().animate_bool(Id::unique(id), *on);
    let top = rect.top() + 8.0;
    let switch = Rect::from_min_size(
        pos2(
            rect.left() + PADDING,
            top + (title_galley.size().y - SWITCH.y) / 2.0,
        ),
        SWITCH,
    );
    paint_switch(ui, switch, progress);
    let title_height = title_galley.size().y;
    let painter = ui.painter();
    painter.galley(
        pos2(rect.left() + text_left, top),
        title_galley,
        theme::text_primary(),
    );
    painter.galley(
        pos2(rect.left() + text_left, top + title_height + 2.0),
        detail_galley,
        theme::text_secondary(),
    );
}

/// The switch of [`kit::switch`], painted for a row that handles the click itself.
fn paint_switch(ui: &Ui, rect: Rect, progress: f32) {
    kit::paint_switch(ui.painter(), rect, progress, false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_descriptions_wrap_instead_of_being_cut_off() {
        let ctx = egui::Context::default();
        let mut heights = Vec::new();
        for excluded in [Vec::new(), vec!["BTCUSDT (Renko)".to_owned()]] {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let before = ui.cursor().top();
                assert_eq!(show(ui, ChartSyncSettings::default(), &excluded), None);
                heights.push(ui.cursor().top() - before);
                // The text that used to end in an ellipsis shows every line.
                let galley = kit::paragraph(
                    ui,
                    "Panning one chart moves the others to the same point in time.",
                    size::SUBHEADLINE,
                    REGULAR,
                    theme::text_secondary(),
                    WIDTH - PADDING - SWITCH.x - 10.0 - PADDING,
                );
                assert!(galley.rows.len() > 1, "it takes more than one line");
                assert!(!galley.elided);
            });
            output.textures_delta.clear();
        }
        assert!(heights[1] > heights[0], "a note makes the popover taller");
    }
}
