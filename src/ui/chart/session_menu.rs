//! The session button of a stock chart, TradingView's `RTH` / `ETH`, and the menu it opens:
//! Regular, Extended, 24 hours and 23 hours, with the hours each shows.
//!
//! It sits in the corner where the axes meet, beside the price-scale button, and reports the hours
//! picked; the workspace sets them (`ChartWorkspace::set_session`). Only an intraday chart of a
//! market with a choice has it.

use crate::i18n::tr;
use crate::model::chart::session_choice::{hours, label, short};
use crate::ui::{accessibility, kit, theme};
use degenview_market_core::DataSource;
use degenview_market_core::market::session::SessionMode;
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Id, Key, Modifiers, Rect, RectAlign, Sense, Ui, Vec2,
};

const HEIGHT: f32 = 18.0;
const PADDING: f32 = 5.0;
const FONT: f32 = 10.5;

/// The id of a chart's button, which the menu it opens hangs from.
pub fn id(chart_id: u64) -> Id {
    Id::unique(("session-menu", chart_id))
}

fn popup_id(button: Id) -> Id {
    button.with("popup")
}

/// Whether the menu of chart `chart_id` is open.
pub fn is_open(ctx: &egui::Context, chart_id: u64) -> bool {
    egui::Popup::is_id_open(ctx, popup_id(id(chart_id)))
}

/// Closes the open menu on Escape and spends the key, as the price-scale menu does.
pub fn close_on_escape(ctx: &egui::Context, chart_id: u64) {
    if is_open(ctx, chart_id)
        && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
    {
        egui::Popup::close_id(ctx, popup_id(id(chart_id)));
    }
}

/// What the corner keeps for the price-scale button beside this one, margins included.
pub const BESIDE: f32 = 24.0;

/// What a chart's button is about.
#[derive(Clone, Copy)]
pub struct SessionButton {
    /// The hours the chart shows.
    pub shown: SessionMode,
    /// The hours its market and provider offer, in the menu's order.
    pub offered: &'static [SessionMode],
    pub source: DataSource,
}

impl SessionButton {
    fn tooltip(&self) -> String {
        tr!("Trading session: {session}", session = label(self.shown))
    }

    /// What the provider's data outside the regular session is short of.
    fn note(&self) -> Option<&'static str> {
        match self.source {
            DataSource::Yahoo => Some(tr!("Yahoo reports no volume outside regular hours.")),
            DataSource::Alpaca => Some(tr!(
                "On Alpaca's free plan, bars outside regular hours are 15 minutes late."
            )),
            _ => None,
        }
    }
}

/// How wide the button is: its text, which a translation may lengthen.
pub fn width(painter: &egui::Painter, state: &SessionButton) -> f32 {
    let text = painter.layout_no_wrap(
        short(state.shown).to_owned(),
        FontId::proportional(FONT),
        Color32::WHITE,
    );
    (text.size().x + 2.0 * PADDING).ceil()
}

/// The button, centred on `centre`. Returns the hours picked this frame.
pub fn show(
    ui: &mut Ui,
    id: Id,
    centre: egui::Pos2,
    state: &SessionButton,
) -> Option<SessionMode> {
    let rect = Rect::from_center_size(centre, Vec2::new(width(ui.painter(), state), HEIGHT));
    let response = ui
        .interact(rect, id, Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(state.tooltip());
    let response = accessibility::label(response, state.tooltip());
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let fill = if open || response.is_pointer_button_down_on() {
        theme::ink(26)
    } else if response.hovered() {
        theme::ink(14)
    } else {
        Color32::TRANSPARENT
    };
    ui.painter().rect_filled(rect, 5.0, fill);
    // Hours other than the regular ones are set apart by a stronger ink, not by a colour.
    let ink = if state.shown.is_regular() {
        theme::text_secondary()
    } else {
        theme::text_primary()
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        short(state.shown),
        FontId::proportional(FONT),
        ink,
    );

    let mut picked = None;
    if open || response.clicked() {
        let heading = tr!("Session");
        let rows: Vec<(&str, Option<&str>)> = state
            .offered
            .iter()
            .map(|&session| (label(session), Some(hours(session))))
            .collect();
        let width = kit::menu_width_for_rows(ui, &rows, 0.0);
        kit::menu_popup(&response)
            .align(RectAlign::TOP_END)
            .gap(4.0)
            .width(width)
            .show(|ui| {
                kit::menu_scope(ui, 0.0);
                ui.set_width(width - kit::MENU_FRAME_MARGIN);
                kit::menu_heading(ui, heading);
                for &session in state.offered {
                    let row = kit::menu_row(
                        ui,
                        kit::MenuRow {
                            checked: state.shown == session,
                            shortcut: Some(hours(session)),
                            ..kit::MenuRow::new(label(session))
                        },
                    );
                    if row.clicked() {
                        picked = Some(session);
                        ui.close();
                    }
                }
                if let Some(note) = state.note() {
                    kit::menu_separator(ui);
                    note_text(ui, note);
                }
            });
    }
    picked
}

/// A line of small print under the rows, wrapped to the menu's width.
fn note_text(ui: &mut Ui, note: &str) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(kit::HEADING_INSET as i8, 3))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(note)
                        .size(FONT)
                        .color(theme::text_tertiary()),
                )
                .wrap(),
            );
        });
}
