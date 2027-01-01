//! The sections of chips: a heading with its icon over rows of timeframes, each with its star
//! and, while customizing, a mark that removes it or brings it back.

use super::grid::{COLUMNS, title};
use super::state::State;
use super::{Body, CHIP_GAP, TimeframePick, chip_menu};
use crate::model::labels;
use crate::model::picker::timeframe::TimeframeEdit;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{
    ChipMark, HEADING_INSET, SEMIBOLD, StarredChip, galley, size, tile_chip_starred,
};
use crate::ui::theme;
use degenview_market_core::{Section, Timeframe};
use eframe::egui::{Rect, Sense, Ui, Vec2, pos2, vec2};

const HEADING_HEIGHT: f32 = 26.0;
const HEADING_ICON: f32 = 13.0;

fn icon(section: Section) -> Icon {
    match section {
        Section::Seconds => Icon::ClockBadge,
        Section::Minutes => Icon::Clock,
        Section::Hours => Icon::Layers,
        Section::DaysAndUp => Icon::Calendar,
    }
}

/// A heading over a group: its bare icon, then its title in quiet type.
/// `inset` is how far in from the left edge of `ui` it starts.
pub(super) fn heading(ui: &mut Ui, icon: Icon, text: &str, inset: f32) {
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEADING_HEIGHT), Sense::hover());
    let left = rect.left() + inset;
    let middle = rect.center().y;
    icons::paint(
        ui.painter(),
        Rect::from_center_size(
            pos2(left + HEADING_ICON / 2.0, middle),
            Vec2::splat(HEADING_ICON),
        ),
        icon,
        theme::text_secondary(),
    );
    let label = galley(
        ui,
        text,
        size::SUBHEADLINE,
        SEMIBOLD,
        theme::text_secondary(),
        rect.right() - left - HEADING_ICON - 7.0 - inset,
    );
    ui.painter().galley(
        pos2(left + HEADING_ICON + 7.0, middle - label.size().y / 2.0),
        label,
        theme::text_secondary(),
    );
}

impl Body<'_> {
    /// The sections, each a heading over its rows of chips.
    pub(super) fn chips(
        &self,
        ui: &mut Ui,
        state: &mut State,
        highlighted: Option<Timeframe>,
    ) -> Option<TimeframePick> {
        let mut pick = None;
        // Each chip that still has its menu open puts it back.
        let menu_at = state.menu.take();
        for (section, timeframes) in self.grid.sections() {
            heading(ui, icon(*section), title(*section), HEADING_INSET);
            for row in timeframes.chunks(COLUMNS) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = CHIP_GAP;
                    ui.add_space(HEADING_INSET);
                    for &timeframe in row {
                        let favorite = self.input.favorites.contains(&timeframe);
                        // A removed preset is here only while customizing, to be brought back.
                        let removed = !favorite && self.input.hidden.contains(&timeframe);
                        let mark = state.customize.then_some(if removed {
                            ChipMark::Add
                        } else {
                            ChipMark::Remove
                        });
                        let StarredChip { chip, star, mark } = tile_chip_starred(
                            ui,
                            self.chip,
                            &timeframe.label(),
                            timeframe == self.input.current,
                            highlighted == Some(timeframe),
                            favorite,
                            mark,
                        );
                        let response = chip.on_hover_text(labels::timeframe_description(timeframe));
                        if response.clicked() {
                            pick = Some(TimeframePick::Chart(timeframe));
                        }
                        if star.clicked() {
                            pick = Some(TimeframePick::Edit(TimeframeEdit::ToggleFavorite(
                                timeframe,
                            )));
                        }
                        if mark.is_some_and(|mark| mark.clicked()) {
                            pick = Some(TimeframePick::Edit(if removed {
                                TimeframeEdit::Keep(timeframe)
                            } else {
                                TimeframeEdit::Remove(timeframe)
                            }));
                        }
                        if !removed {
                            let mut at = menu_at
                                .filter(|(opened_on, _)| *opened_on == timeframe)
                                .map(|(_, at)| at);
                            if let Some(edit) =
                                chip_menu::menu(ui, &response, timeframe, favorite, &mut at)
                            {
                                pick = Some(TimeframePick::Edit(edit));
                            }
                            if let Some(at) = at {
                                state.menu = Some((timeframe, at));
                            }
                        }
                    }
                });
                ui.add_space(CHIP_GAP);
            }
        }
        pick
    }
}
