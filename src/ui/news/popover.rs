//! What a chart's news marker says: the newest story about the market, and the way to the rest, as
//! TradingView's "Latest updates" popover does.

use super::byline;
use crate::i18n::tr;
use crate::ui::{kit, theme};
use degenview_market_core::news::Article;
use eframe::egui::{self, Sense, Ui};

/// How wide the popover is.
pub const WIDTH: f32 = 260.0;
/// Its inner margin.
pub const PADDING: i8 = 12;
/// The lines the headline gets.
const HEADLINE_ROWS: usize = 4;

/// What the popover asked for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    /// The story, read in the panel.
    Open,
    /// The panel's list.
    SeeAll,
}

pub fn body(ui: &mut Ui, article: &Article, now_ms: i64) -> Option<Action> {
    let mut action = None;
    ui.label(kit::text(
        tr!("Latest updates"),
        kit::size::HEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
    ));
    ui.add_space(8.0);
    ui.add(
        egui::Label::new(kit::text(
            byline(article, now_ms),
            kit::size::SUBHEADLINE,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .truncate(),
    );
    ui.add_space(4.0);
    let headline = kit::galley_rows(
        ui,
        &article.headline,
        kit::size::BODY,
        kit::MEDIUM,
        theme::text_primary(),
        ui.available_width(),
        HEADLINE_ROWS,
    );
    let (rect, response) = ui.allocate_exact_size(headline.size(), Sense::click());
    let response = crate::ui::accessibility::label(response, article.headline.as_str())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter()
        .galley(rect.min, headline, theme::text_primary());
    if response.clicked() {
        action = Some(Action::Open);
    }
    ui.add_space(10.0);
    let width = ui.available_width();
    if kit::neutral_button(ui, tr!("See all news"), false, true, false, width).clicked() {
        action = Some(Action::SeeAll);
    }
    action
}
