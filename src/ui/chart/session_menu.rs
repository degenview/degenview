//! The session button of a stock chart, TradingView's `RTH` / `ETH`, and the menu it opens:
//! Regular, Extended, 24 hours and 23 hours. Each row's tooltip says its hours.
//!
//! It sits in the corner where the axes meet, beside the price-scale button, and reports the hours
//! picked; the workspace sets them (`ChartWorkspace::set_session`). Only an intraday chart of a
//! market with a choice has it.

use crate::i18n::tr;
use crate::model::chart::session_choice::hours;
use crate::ui::{accessibility, kit, theme};
use degenview_market_core::DataSource;
use degenview_market_core::market::feed::AlpacaPlan;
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
    /// The hours the menu lists, in its order.
    pub offered: &'static [SessionMode],
    /// Of those, the ones the chart's provider has; picking another moves the chart to Alpaca.
    pub own: &'static [SessionMode],
    pub source: DataSource,
}

impl SessionButton {
    fn tooltip(&self) -> String {
        tr!(
            "Trading session: {session}",
            session = crate::model::labels::session_name(self.shown)
        )
    }

    /// The provider named beside a row that the chart's own cannot show.
    fn moves_to(&self, session: SessionMode) -> Option<&'static str> {
        (!self.own.contains(&session)).then_some("Alpaca")
    }

    /// A row's tooltip: its hours, what choosing it does and what its data is short of.
    fn about(&self, session: SessionMode) -> String {
        let mut lines = vec![tr!("{hours} New York time", hours = hours(session))];
        let source = if self.own.contains(&session) {
            self.source
        } else {
            lines
                .push(tr!("Switches this chart to Alpaca, which needs a free account.").to_owned());
            DataSource::Alpaca
        };
        match source {
            _ if session.is_regular() => {}
            DataSource::Yahoo => {
                lines.push(tr!("Yahoo reports no volume outside regular hours.").to_owned());
            }
            DataSource::Alpaca if !AlpacaPlan::current().is_paid() => lines.push(
                tr!("On Alpaca's free plan, bars outside regular hours are 15 minutes late.")
                    .to_owned(),
            ),
            _ => {}
        }
        // Which venues the night comes from.
        match (source, session) {
            (DataSource::Alpaca, SessionMode::Hours24) => {
                lines.push(tr!("The night is Blue Ocean's, one overnight venue.").to_owned());
                // Blue Ocean is taken as late on every plan; the free plan's line says so above.
                if AlpacaPlan::current().is_paid() {
                    lines.push(
                        tr!("Intraday bars of this session may be 15 minutes late.").to_owned(),
                    );
                }
            }
            (DataSource::Alpaca, SessionMode::Hours23) => {
                lines.push(tr!("The night is the exchanges' own trading.").to_owned());
            }
            _ => {}
        }
        lines.join("\n")
    }
}

/// How wide the button is: its text, which a translation may lengthen.
pub fn width(painter: &egui::Painter, state: &SessionButton) -> f32 {
    let text = painter.layout_no_wrap(
        crate::model::labels::session_button(state.shown).to_owned(),
        FontId::proportional(FONT),
        Color32::WHITE,
    );
    (text.size().x + 2.0 * PADDING).ceil()
}

/// The button, centred on `centre`. Returns the hours picked this frame.
pub fn show(ui: &mut Ui, id: Id, centre: egui::Pos2, state: &SessionButton) -> Option<SessionMode> {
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
        crate::model::labels::session_button(state.shown),
        FontId::proportional(FONT),
        ink,
    );

    let mut picked = None;
    if open || response.clicked() {
        let heading = tr!("Session");
        let rows: Vec<(&str, Option<&str>)> = state
            .offered
            .iter()
            .map(|&session| {
                (
                    crate::model::labels::session_name(session),
                    state.moves_to(session),
                )
            })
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
                            filled: state.shown == session,
                            shortcut: state.moves_to(session),
                            reserve_icon: false,
                            ..kit::MenuRow::new(crate::model::labels::session_name(session))
                        },
                    )
                    .on_hover_text(state.about(session));
                    if row.clicked() {
                        picked = Some(session);
                        ui.close();
                    }
                }
            });
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The open menu of a Yahoo chart in both themes. `DEGENVIEW_GALLERY_DIR=<dir> cargo test
    /// --lib gallery_of_the_session_menu -- --ignored` writes them.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_session_menu() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        use crate::ui::theme::{self, AppTheme};
        use degenview_market_core::market::session::SessionMode::{Extended, Regular};
        if gallery_dir().is_none() {
            return;
        }
        let _restore = theme::RestoreDefaultTheme;
        let state = SessionButton {
            shown: Extended,
            offered: DataSource::Yahoo.session_choices("AAPL"),
            own: &[Regular, Extended],
            source: DataSource::Yahoo,
        };
        let centre = egui::pos2(200.0, 190.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: centre,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        for (suffix, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(egui::vec2(240.0, 210.0));
            theme::apply(&screen.ctx, app_theme);
            let mut last = None;
            for events in [
                vec![egui::Event::PointerMoved(centre)],
                vec![button(true)],
                vec![button(false)],
                vec![egui::Event::PointerGone],
                Vec::new(),
                Vec::new(),
            ] {
                last = Some(screen.run(events, |ui| {
                    show(ui, id(1), centre, &state);
                }));
            }
            screen.save(&format!("session-menu-{suffix}"), last.expect("a frame"));
        }
    }
}
