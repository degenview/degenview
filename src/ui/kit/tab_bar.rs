//! `IconTabBar`: a pill track of segments, each an icon, a title and an optional count.

use super::outline::{self, SELECTED_WEIGHT};
use super::{MEDIUM, SEMIBOLD, digits, galley, primary, size};
use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use eframe::egui::{self, Color32, Id, Rect, Sense, Ui, Vec2, pos2, vec2};

pub struct TabItem<T> {
    pub value: T,
    pub title: &'static str,
    pub icon: Icon,
    pub count: usize,
}

/// `IconTabBar` (compact, filling the width): a pill track of equal segments, each an icon, a
/// title and an optional count, the selected one raised on a darker plate.
pub fn tab_bar<T: Copy + PartialEq>(ui: &mut Ui, id: Id, items: &[TabItem<T>], selected: &mut T) {
    tab_bar_impl(ui, id, items, selected, true);
}

/// The compact bar at 28 pt tall, so it lines up with other 28 pt controls in a header row.
pub fn tab_bar_slim<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    items: &[TabItem<T>],
    selected: &mut T,
) {
    tab_bar_with(ui, id, items, selected, false, Density::Slim);
}

/// The regular `IconTabBar` (14 pt titles, 16 pt of padding) that hugs its titles, as the chart
/// settings sheet draws it; the sheet centres it.
pub fn tab_bar_regular<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    items: &[TabItem<T>],
    selected: &mut T,
) {
    tab_bar_with(ui, id, items, selected, false, Density::Regular);
}

/// A tight `IconTabBar` for a row that must hold many short choices, such as the five alert
/// condition types: 12 pt titles on a 28 pt track with 8 pt of padding.
pub fn tab_bar_tight<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    items: &[TabItem<T>],
    selected: &mut T,
) {
    tab_bar_with(ui, id, items, selected, true, Density::Tight);
}

/// The regular bar, set in the largest size that fits the width the parent offers (regular, then
/// compact, then slim), so a long row of tabs shrinks instead of running past its sheet. Centre it
/// in a sheet with `ui.vertical_centered`.
pub fn tab_bar_fitting<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    items: &[TabItem<T>],
    selected: &mut T,
) {
    let density = fitting_density(ui.available_width(), |density| {
        bar_width(ui, items, density)
    });
    tab_bar_with(ui, id, items, selected, false, density);
}

/// How wide `tab_bar_regular` is for these items whichever one is selected: every title is
/// measured as the selected (heavier) one, so the width does not change with the tab.
pub fn tab_bar_regular_width<T: Copy + PartialEq>(ui: &Ui, items: &[TabItem<T>]) -> f32 {
    bar_width(ui, items, Density::Regular)
}

/// A hugging bar's width at `density`, every title measured as the selected (heavier) one.
fn bar_width<T: Copy + PartialEq>(ui: &Ui, items: &[TabItem<T>], density: Density) -> f32 {
    let widest: f32 = items
        .iter()
        .map(|item| segment_width(ui, item, true, density))
        .sum();
    widest + 2.0 * items.len().saturating_sub(1) as f32 + 6.0
}

/// The largest density whose bar is no wider than `available`; the smallest when none is.
fn fitting_density(available: f32, width_at: impl Fn(Density) -> f32) -> Density {
    [Density::Regular, Density::Compact]
        .into_iter()
        .find(|&density| width_at(density) <= available)
        .unwrap_or(Density::Slim)
}

/// The `IconTabBar` sizes: Swift's `isCompact` flag, plus a tight one for a crowded row.
#[derive(Clone, Copy, PartialEq)]
enum Density {
    /// A 28 pt track, the height of the Paper panel's header controls.
    Slim,
    Compact,
    Regular,
    /// Five short choices in one row: 8 pt of padding, a 4 pt gap and 12 pt titles.
    Tight,
}

impl Density {
    fn font(self) -> f32 {
        match self {
            Self::Slim => 12.0,
            Self::Compact => 12.5,
            Self::Regular => 14.0,
            Self::Tight => 12.0,
        }
    }

    fn glyph(self) -> f32 {
        match self {
            Self::Slim => 11.5,
            Self::Compact => 12.0,
            Self::Regular => 14.0,
            Self::Tight => 11.0,
        }
    }

    fn pad(self) -> f32 {
        match self {
            Self::Slim => 10.0,
            Self::Compact => 11.0,
            Self::Regular => 16.0,
            Self::Tight => 8.0,
        }
    }

    fn gap(self) -> f32 {
        match self {
            Self::Slim | Self::Compact => 5.0,
            Self::Regular => 7.0,
            Self::Tight => 4.0,
        }
    }

    fn height(self) -> f32 {
        match self {
            Self::Slim => 22.0,
            Self::Compact => 28.0,
            Self::Regular => 34.0,
            Self::Tight => 28.0,
        }
    }
}

/// Widths for a bar that fills `available`: equal segments, like Swift's `fillsWidth`, unless
/// one would be too narrow for its title, in which case every segment keeps its natural width
/// and shares what is left equally, so no title is ever cut.
fn fill_widths(natural: &[f32], available: f32) -> Vec<f32> {
    let count = natural.len().max(1) as f32;
    let equal = available / count;
    if natural.iter().all(|width| *width <= equal) {
        return vec![equal; natural.len()];
    }
    let spare = (available - natural.iter().sum::<f32>()).max(0.0) / count;
    natural.iter().map(|width| width + spare).collect()
}

/// [`fill_widths`] for a row that may not run out of its well at all: when even the natural
/// widths do not fit, they are shrunk proportionally (a title then ellipsizes). Only the tight
/// bar asks for this; the other filling bars keep their historical widths.
///
/// `floor` is the least a segment can be and still hold its own chrome (padding, glyph and gap):
/// a segment taken below it would paint its title into its neighbour, so the shortfall is shared
/// by the slack above that floor instead of being taken evenly across the row.
fn fill_widths_tight(natural: &[f32], available: f32, floor: f32) -> Vec<f32> {
    let available = available.max(0.0);
    let floor = floor.max(0.0);
    let wanted: Vec<f32> = natural.iter().map(|width| width.max(floor)).collect();
    let mut widths = fill_widths(&wanted, available);
    let total: f32 = widths.iter().sum();
    if total > available {
        let reserved = floor * widths.len() as f32;
        if reserved < available {
            let room = available - reserved;
            let slack: f32 = widths.iter().map(|width| (width - floor).max(0.0)).sum();
            if slack > 0.0 {
                for width in &mut widths {
                    *width = floor + (*width - floor).max(0.0) * room / slack;
                }
            } else {
                widths.fill(floor);
            }
        } else if reserved > 0.0 {
            // The well cannot hold even the chrome: keep the segments inside it anyway.
            let scale = available / reserved;
            widths.fill(floor * scale);
        } else {
            widths.fill(0.0);
        }
        // Take the rounding of the share off the last segment, so the sum is never over.
        let total: f32 = widths.iter().sum();
        if let Some(last) = widths.last_mut() {
            *last = (*last - (total - available)).max(0.0);
        }
    }
    widths
}

/// How wide a hugging segment is: padding, glyph, title and count capsule.
fn segment_width<T: Copy + PartialEq>(
    ui: &Ui,
    item: &TabItem<T>,
    active: bool,
    density: Density,
) -> f32 {
    let weight = if active { SELECTED_WEIGHT } else { MEDIUM };
    let title = galley(
        ui,
        item.title,
        density.font(),
        weight,
        Color32::WHITE,
        f32::INFINITY,
    );
    let count = (item.count > 0).then(|| {
        let text = item.count.to_string();
        digits(
            ui,
            &text,
            size::CAPTION + 0.5,
            SEMIBOLD,
            Color32::WHITE,
            f32::INFINITY,
        )
    });
    let count_width = count.map_or(0.0, |count| 5.0 + count.size().x + 12.0);
    density.pad() + density.glyph() + density.gap() + title.size().x + count_width + density.pad()
}

fn tab_bar_impl<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    items: &[TabItem<T>],
    selected: &mut T,
    fills: bool,
) {
    tab_bar_with(ui, id, items, selected, fills, Density::Compact);
}

fn tab_bar_with<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    items: &[TabItem<T>],
    selected: &mut T,
    fills: bool,
    density: Density,
) {
    let height = density.height();
    let widths: Vec<f32> = items
        .iter()
        .map(|item| segment_width(ui, item, item.value == *selected, density))
        .collect();
    let track_width = if fills {
        ui.available_width()
    } else {
        widths.iter().sum::<f32>() + 2.0 * (items.len() - 1) as f32 + 6.0
    };
    let (track, _) = ui.allocate_exact_size(vec2(track_width, height + 6.0), Sense::hover());
    outline::paint_track(ui.painter(), track, outline::RADIUS, outline::Wash::Rest);
    let segment_widths = if fills {
        let room = track.width() - 6.0 - 2.0 * (items.len() - 1) as f32;
        if density == Density::Tight {
            fill_widths_tight(
                &widths,
                room,
                density.pad() + density.glyph() + density.gap(),
            )
        } else {
            fill_widths(&widths, room)
        }
    } else {
        widths.clone()
    };
    let mut left = track.left() + 3.0;
    for (index, item) in items.iter().enumerate() {
        let width = segment_widths[index];
        let segment = Rect::from_min_size(pos2(left, track.top() + 3.0), vec2(width, height));
        left += width + 2.0;
        let response = ui
            .interact(segment, id.with(index), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let response = crate::ui::accessibility::label(response, item.title);
        let active = item.value == *selected;
        let painter = ui.painter();
        if active {
            outline::paint_plate(painter, segment, outline::PLATE_RADIUS, false);
        } else if response.hovered() {
            painter.rect_filled(segment, outline::PLATE_RADIUS, primary(0.05));
        }
        let title_color = if active {
            theme::text_primary()
        } else {
            theme::text_secondary()
        };
        let title = galley(
            ui,
            item.title,
            density.font(),
            if active { SELECTED_WEIGHT } else { MEDIUM },
            title_color,
            // The segment's room less its padding, glyph and gap; the count capsule is measured
            // into the segment, so it never squeezes the title of a hugging bar.
            (width - 2.0 * density.pad() - density.glyph() - density.gap()).max(24.0),
        );
        let count = (item.count > 0).then(|| {
            digits(
                ui,
                &item.count.to_string(),
                size::CAPTION + 0.5,
                SEMIBOLD,
                if active {
                    theme::text_primary()
                } else {
                    theme::text_secondary()
                },
                f32::INFINITY,
            )
        });
        let count_width = count
            .as_ref()
            .map_or(0.0, |count| 5.0 + count.size().x + 12.0);
        let glyph = density.glyph();
        let content = glyph + density.gap() + title.size().x + count_width;
        let mut x = segment.center().x - content / 2.0;
        let y = segment.center().y;
        icons::paint(
            painter,
            Rect::from_min_size(pos2(x, y - glyph / 2.0), Vec2::splat(glyph)),
            item.icon,
            if active {
                theme::text_primary()
            } else {
                theme::text_secondary()
            },
        );
        x += glyph + density.gap();
        let title_width = title.size().x;
        painter.galley(pos2(x, y - title.size().y / 2.0), title, title_color);
        x += title_width + 5.0;
        if let Some(count) = count {
            let capsule = Rect::from_min_size(
                pos2(x, y - (count.size().y + 2.0) / 2.0),
                vec2(count.size().x + 12.0, count.size().y + 2.0),
            );
            painter.rect_filled(
                capsule,
                capsule.height() / 2.0,
                theme::with_alpha(
                    if active {
                        theme::text_primary()
                    } else {
                        theme::text_secondary()
                    },
                    0.15,
                ),
            );
            painter.galley(
                pos2(capsule.left() + 6.0, y - count.size().y / 2.0),
                count,
                Color32::WHITE,
            );
        }
        if response.clicked() {
            *selected = item.value;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bar_takes_the_largest_size_that_fits() {
        let width = |density: Density| match density {
            Density::Regular => 800.0,
            Density::Compact => 700.0,
            _ => 600.0,
        };
        assert!(fitting_density(900.0, width) == Density::Regular);
        assert!(fitting_density(750.0, width) == Density::Compact);
        assert!(fitting_density(650.0, width) == Density::Slim);
        assert!(fitting_density(100.0, width) == Density::Slim);
    }

    #[test]
    fn seven_tabs_fit_a_760_wide_sheet_with_its_margins() {
        let titles = [
            "Indicators",
            "Scripts",
            "Status line",
            "Compare",
            "Appearance",
            "Canvas",
            "Events",
        ];
        let items: Vec<TabItem<usize>> = titles
            .iter()
            .enumerate()
            .map(|(value, title)| TabItem {
                value,
                title,
                icon: Icon::Waveform,
                count: 0,
            })
            .collect();
        let available = 760.0 - 2.0 * 24.0;
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let density = fitting_density(available, |density| bar_width(ui, &items, density));
            assert!(bar_width(ui, &items, density) <= available);
            assert!(
                bar_width(ui, &items, Density::Regular) > available,
                "regular already fits: is the check live?"
            );
        });
        output.textures_delta.clear();
    }

    #[test]
    fn a_filling_bar_is_equal_unless_a_title_would_be_cut() {
        assert_eq!(
            fill_widths(&[60.0, 70.0, 80.0], 300.0),
            [100.0, 100.0, 100.0]
        );
        // 300 / 3 = 100, but the middle title needs 120: natural widths plus an even share.
        let widths = fill_widths(&[60.0, 120.0, 80.0], 300.0);
        for (found, wanted) in widths.iter().zip([73.333, 133.333, 93.333]) {
            assert!((found - wanted).abs() < 0.01);
        }
        assert!((widths.iter().sum::<f32>() - 300.0).abs() < 1e-3);
        // Too little room for anyone: natural widths, the overflow is the caller's. Only the
        // tight bar shrinks (see below); the other bars keep their historical widths.
        assert_eq!(fill_widths(&[60.0, 120.0], 100.0), [60.0, 120.0]);
    }

    #[test]
    fn only_the_tight_bar_shrinks_into_its_well() {
        // The same row that overflows above is scaled down here, never past `available`.
        let widths = fill_widths_tight(&[60.0, 120.0], 100.0, 0.0);
        assert!((widths.iter().sum::<f32>() - 100.0).abs() < 1e-3);
        assert!((widths[0] - 33.333).abs() < 0.01 && (widths[1] - 66.666).abs() < 0.01);
        assert!(widths.iter().sum::<f32>() <= 100.0 + 1e-3);
        // Where the natural widths fit, both agree exactly.
        for natural in [[60.0, 70.0, 80.0], [60.0, 120.0, 80.0]] {
            assert_eq!(
                fill_widths_tight(&natural, 300.0, 0.0),
                fill_widths(&natural, 300.0)
            );
        }
        assert!(fill_widths_tight(&[], 100.0, 0.0).is_empty());
        assert!(
            fill_widths_tight(&[10.0], 0.0, 0.0)
                .iter()
                .all(|w| *w <= 0.0)
        );
    }

    #[test]
    fn a_tight_segment_never_shrinks_past_its_own_chrome() {
        let floor = Density::Tight.pad() + Density::Tight.glyph() + Density::Tight.gap();
        // A short segment keeps its chrome and the long one gives up the room, instead of both
        // being scaled under the floor (which would paint the title into its neighbour).
        let widths = fill_widths_tight(&[10.0, 300.0], 100.0, floor);
        assert!((widths[0] - floor).abs() < 0.01, "{widths:?}");
        assert!((widths[1] - (100.0 - floor)).abs() < 0.01, "{widths:?}");
        assert!((widths.iter().sum::<f32>() - 100.0).abs() < 1e-3);
        // A well too narrow for the chrome still stays inside it.
        let widths = fill_widths_tight(&[10.0, 10.0], 20.0, floor);
        assert!(widths.iter().sum::<f32>() <= 20.0 + 1e-3, "{widths:?}");
    }

    #[test]
    fn the_five_alert_types_fit_one_tight_row() {
        use crate::ui::render_tests::Screen;
        // The sheet's inner width: the modal is 480 wide, with 24 pt of inset on each side, and
        // the track keeps 3 pt at each end and 2 pt between segments.
        let available = 480.0 - 2.0 * 24.0 - 6.0 - 2.0 * 4.0;
        let mut widths = Vec::new();
        let mut screen = Screen::new(egui::vec2(560.0, 200.0));
        screen.run(Vec::new(), |ui| {
            let items: Vec<TabItem<u8>> = ["Crossing", "Above", "Below", "Rises", "Falls"]
                .into_iter()
                .enumerate()
                .map(|(index, title)| TabItem {
                    value: index as u8,
                    title,
                    icon: Icon::Circle,
                    count: 0,
                })
                .collect();
            widths = items
                .iter()
                .map(|item| segment_width(ui, item, false, Density::Tight))
                .collect();
        });
        assert_eq!(widths.len(), 5);
        let floor = Density::Tight.pad() + Density::Tight.glyph() + Density::Tight.gap();
        let found = fill_widths_tight(&widths, available, floor);
        assert!(
            found.iter().sum::<f32>() <= available + 1e-3,
            "{found:?} overflows {available}"
        );
        // English titles are short enough that each keeps its natural width plus a share.
        for (segment, natural) in found.iter().zip(&widths) {
            assert!(*segment >= *natural, "{found:?} squeezes {widths:?}");
        }
    }
}
