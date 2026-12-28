//! The row of scope tabs and the pull-down at its right.

use super::PADDING;
use super::search::{Scope, venue_group};
use crate::i18n::tr;
use crate::model::portfolio::Portfolio;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::time_text::date_text;
use crate::ui::kit::{self, MEDIUM, SEMIBOLD, outline};
use crate::ui::theme;
use degenview_market_core::DataSource;
use eframe::egui::{self, Id, Rect, Sense, Ui, Vec2, pos2, vec2};

/// The height of the tabs' well and of the pull-down beside it.
const CONTROL: f32 = 32.0;
const TAB_TEXT: f32 = 14.0;

/// The tabs, `selected` raised, and the filters at their right, left to right. Returns what was
/// chosen this frame.
pub(super) fn tab_row(
    ui: &mut Ui,
    area: Rect,
    tabs: Vec<Scope>,
    selected: Scope,
    menus: Vec<FilterMenu>,
) -> (Option<Scope>, Option<Filter>) {
    let full_filters: Vec<f32> = menus
        .iter()
        .map(|menu| filter_width(ui, &menu.label))
        .collect();
    let widths: Vec<f32> = tabs
        .iter()
        .map(|tab| {
            kit::galley(
                ui,
                tab.title(),
                TAB_TEXT,
                if *tab == selected { SEMIBOLD } else { MEDIUM },
                theme::text_secondary(),
                f32::INFINITY,
            )
            .size()
            .x
        })
        .collect();
    let fit = fit_tabs(&widths, &full_filters, tab_room(area.width()));

    // A language whose tabs do not fit even in the tightest row is cut where the filters start,
    // never drawn under them.
    let filters_width: f32 = full_filters
        .iter()
        .map(|full| {
            FILTER_GAP + if fit.compact {
                FILTER_COMPACT
            } else {
                *full
            }
        })
        .sum();
    let tabs_right = if menus.is_empty() {
        area.right()
    } else {
        area.right() - PADDING - filters_width
    };
    let painter = ui.painter().with_clip_rect(Rect::from_min_max(
        area.min,
        pos2(tabs_right, area.bottom()),
    ));
    // The tabs sit in one well, the chosen one raised on a pill.
    let all: f32 = widths.iter().map(|label| label + fit.padding).sum();
    let well = Rect::from_min_size(
        pos2(area.left() + PADDING, area.center().y - CONTROL / 2.0),
        vec2(all + 2.0 * outline::INSET, CONTROL),
    );
    outline::paint_track(&painter, well, outline::RADIUS, outline::Wash::Rest);
    let mut scope = None;
    let mut x = well.left() + outline::INSET;
    for tab in tabs {
        let active = tab == selected;
        let label = kit::galley(
            ui,
            tab.title(),
            TAB_TEXT,
            if active { SEMIBOLD } else { MEDIUM },
            if active {
                theme::text_primary()
            } else {
                theme::text_secondary()
            },
            f32::INFINITY,
        );
        let width = label.size().x + fit.padding;
        let rect = Rect::from_min_size(pos2(x, well.top()), vec2(width, well.height()));
        let response = ui
            .interact(
                rect,
                Id::unique(("symbol_picker_tab", tab as u8)),
                Sense::click(),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let response = crate::ui::accessibility::label(response, tab.title());
        let color = if active || response.hovered() {
            theme::text_primary()
        } else {
            theme::text_secondary()
        };
        if active {
            outline::paint_plate(
                &painter,
                rect.shrink2(vec2(0.0, outline::INSET)),
                outline::PLATE_RADIUS,
                false,
            );
        }
        painter.galley(
            pos2(
                rect.center().x - label.size().x / 2.0,
                rect.center().y - label.size().y / 2.0,
            ),
            label,
            color,
        );
        if response.clicked() {
            scope = Some(tab);
        }
        x += width;
    }
    // The filters sit together at the right edge, in the order given.
    let mut chosen = None;
    let mut x = area.right() - PADDING - filters_width;
    for (menu, full) in menus.iter().zip(&full_filters) {
        let width = if fit.compact { FILTER_COMPACT } else { *full };
        let rect = Rect::from_min_size(
            pos2(x, area.center().y - CONTROL / 2.0),
            vec2(width, CONTROL),
        );
        if let Some(filter) = filter_button(ui, rect, menu, fit.compact) {
            chosen = Some(filter);
        }
        x += width + FILTER_GAP;
    }
    (scope, chosen)
}

/// One pull-down at `rect` of the tabs; just its icon when the tabs need the room.
fn filter_button(
    ui: &mut Ui,
    rect: Rect,
    menu: &FilterMenu,
    compact: bool,
) -> Option<Filter> {
    let galley = kit::galley(
        ui,
        &menu.label,
        14.0,
        MEDIUM,
        theme::text_secondary(),
        180.0,
    );
    let response = ui
        .interact(rect, Id::unique(menu.id), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let response = crate::ui::accessibility::label(response, menu.tip);
    let response = if compact {
        response.on_hover_text(&menu.label)
    } else {
        response
    };
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let wash = if open {
        outline::Wash::Open
    } else if response.hovered() {
        outline::Wash::Hover
    } else {
        outline::Wash::Rest
    };
    outline::paint_track(ui.painter(), rect, outline::RADIUS, wash);
    let color = if menu.active {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let mut x = rect.left() + 8.0;
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(x + 8.0, rect.center().y), Vec2::splat(16.0)),
        Icon::Filter,
        color,
    );
    x += 22.0;
    if !compact {
        ui.painter().galley(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            galley.clone(),
            color,
        );
        x += galley.size().x + 6.0;
    } else {
        x += 2.0;
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(pos2(x + 5.0, rect.center().y), Vec2::splat(10.0)),
        Icon::ChevronDown,
        theme::text_secondary(),
    );

    // The chosen row keeps a check at its edge, which the width `fitted_menu_rows` gives a row
    // does not include: an empty hint adds the little room that keeps its label whole.
    let headings = menu.headings();
    let rows: Vec<(&str, Option<&str>)> = menu
        .entries
        .iter()
        .enumerate()
        .map(|(at, (_, label))| {
            // The chosen row's check sits beyond a hint, so an empty one still leaves its room.
            (
                label.as_str(),
                Some(menu.hints.get(at).map_or("", String::as_str)),
            )
        })
        .chain(headings.iter().flatten().map(|heading| (*heading, None)))
        .collect();
    // The categories make the list tall: it scrolls where the window has no room for it.
    let room = (ui.ctx().content_rect().bottom() - rect.bottom() - 24.0).max(120.0);
    let mut chosen = None;
    kit::fitted_menu_rows(ui, &response, egui::RectAlign::BOTTOM_END, &rows, |ui| {
        kit::menu_scope(ui, 0.0);
        egui::ScrollArea::vertical()
            .max_height(room)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                for (at, ((filter, label), heading)) in
                    menu.entries.iter().zip(&headings).enumerate()
                {
                    if let Some(heading) = heading {
                        kit::menu_heading(ui, heading);
                    }
                    let mut row = kit::MenuRow::new(label);
                    row.shortcut = menu.hints.get(at).map(String::as_str);
                    row.reserve_icon = false;
                    row.current = *filter == menu.current;
                    if kit::menu_row(ui, row).clicked() {
                        chosen = Some(*filter);
                        ui.close();
                    }
                }
            });
    });
    chosen
}

/// What the pull-down at the right of the tabs filters by.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Filter {
    /// The markets of one exchange (`None`: every exchange of the tab).
    Venue(Option<DataSource>),
    /// The stocks listed in one country, by its two-letter code (`None`: every country).
    Country(Option<&'static str>),
    /// The cards of one portfolio (`None`: every portfolio).
    Portfolio(Option<u64>),
    /// The contracts that expire on one date, as days since 1970-01-01.
    Expiry(i64),
}

/// The pull-down's choices and how it reads now.
pub(super) struct FilterMenu {
    /// The widget id, apart from any other pull-down beside it.
    pub(super) id: &'static str,
    pub(super) label: String,
    /// Something narrower than "all" is chosen.
    pub(super) active: bool,
    pub(super) tip: &'static str,
    pub(super) entries: Vec<(Filter, String)>,
    /// What each entry adds at its trailing edge, in step with `entries`: none for a menu without.
    pub(super) hints: Vec<String>,
    pub(super) current: Filter,
}

impl FilterMenu {
    /// The cards' portfolios, with `current` chosen; `None` without a portfolio to choose.
    pub(super) fn portfolios(portfolios: &[Portfolio], current: Option<u64>) -> Option<Self> {
        if portfolios.is_empty() {
            return None;
        }
        let mut entries = vec![(Filter::Portfolio(None), tr!("All Portfolios").to_owned())];
        entries.extend(portfolios.iter().map(|portfolio| {
            (
                Filter::Portfolio(Some(portfolio.id)),
                portfolio.name.clone(),
            )
        }));
        let label = entries
            .iter()
            .find(|(filter, _)| *filter == Filter::Portfolio(current))
            .map_or_else(
                || tr!("All Portfolios").to_owned(),
                |(_, name)| name.clone(),
            );
        Some(Self {
            id: "symbol_picker_portfolio",
            label,
            active: current.is_some(),
            tip: tr!("Filter by portfolio"),
            entries,
            hints: Vec::new(),
            current: Filter::Portfolio(current),
        })
    }

    /// The dates an option chain expires on, with `current` chosen; `None` before they are known.
    pub(super) fn expiries(expiries: &[i64], current: Option<i64>, now_ms: i64) -> Option<Self> {
        let current = current?;
        if expiries.is_empty() {
            return None;
        }
        let name = |day: i64| date_text(day * 86_400_000);
        Some(Self {
            id: "symbol_picker_expiry",
            label: name(current),
            active: false,
            tip: tr!("Expiry date"),
            entries: expiries
                .iter()
                .map(|&day| (Filter::Expiry(day), name(day)))
                .collect(),
            hints: expiries
                .iter()
                .map(|&day| super::options::rows::time_left(day, now_ms))
                .collect(),
            current: Filter::Expiry(current),
        })
    }

    /// The `venues` of a tab with `chosen` picked; `None` for a tab that has none.
    pub(super) fn venues(venues: &[DataSource], chosen: Option<DataSource>) -> Option<Self> {
        if venues.is_empty() {
            return None;
        }
        let mut entries = vec![(Filter::Venue(None), tr!("All venues").to_owned())];
        entries.extend(
            venues
                .iter()
                .map(|venue| (Filter::Venue(Some(*venue)), venue.display_name().to_owned())),
        );
        Some(Self {
            id: "symbol_picker_venue",
            label: chosen
                .map_or(tr!("All venues"), |venue| venue.display_name())
                .to_owned(),
            active: chosen.is_some(),
            tip: tr!("Filter by exchange"),
            entries,
            hints: Vec::new(),
            current: Filter::Venue(chosen),
        })
    }

    /// The countries stocks are listed in, `codes`, with `current` chosen; `None` without one to
    /// choose. Named in the app's language and listed by name.
    pub(super) fn countries(
        codes: &[&'static str],
        current: Option<&'static str>,
    ) -> Option<Self> {
        if codes.is_empty() {
            return None;
        }
        let mut named: Vec<(&'static str, String)> = codes
            .iter()
            .map(|&code| {
                let name = crate::ui::calendar::countries::name_of(code)
                    .map_or_else(|| code.to_owned(), str::to_owned);
                (code, name)
            })
            .collect();
        named.sort_by_cached_key(|(_, name)| crate::ui::calendar::countries::sort_key(name));
        let mut entries = vec![(Filter::Country(None), tr!("All countries").to_owned())];
        entries.extend(
            named
                .into_iter()
                .map(|(code, name)| (Filter::Country(Some(code)), name)),
        );
        let label = entries
            .iter()
            .find(|(filter, _)| *filter == Filter::Country(current))
            .map_or_else(
                || tr!("All countries").to_owned(),
                |(_, name)| name.clone(),
            );
        Some(Self {
            id: "symbol_picker_country",
            label,
            active: current.is_some(),
            tip: tr!("Filter by country"),
            entries,
            hints: Vec::new(),
            current: Filter::Country(current),
        })
    }

    /// For each entry, the category heading above it: where the venues' category changes, and
    /// only when there is more than one to tell apart.
    pub(super) fn headings(&self) -> Vec<Option<&'static str>> {
        let groups: Vec<Option<&'static str>> = self
            .entries
            .iter()
            .map(|(filter, _)| match filter {
                Filter::Venue(venue) => venue.map(venue_group),
                Filter::Country(_) | Filter::Portfolio(_) | Filter::Expiry(_) => None,
            })
            .collect();
        let mut named = groups.iter().flatten();
        let first = named.next();
        if named.all(|group| Some(group) == first) {
            return vec![None; groups.len()];
        }
        let mut previous = None;
        groups
            .into_iter()
            .map(|group| {
                let heading = group.filter(|group| previous != Some(*group));
                previous = group.or(previous);
                heading
            })
            .collect()
    }
}

/// The room the pull-down takes when it is reduced to its icon and chevron.
pub(super) const FILTER_COMPACT: f32 = 48.0;
/// The gap between the tabs and the pull-down.
pub(super) const FILTER_GAP: f32 = 8.0;
/// Space a tab adds around its label, from roomy to tight.
pub(super) const TAB_PADDINGS: [f32; 4] = [28.0, 20.0, 12.0, 8.0];

/// How wide the pull-down is with `label` written out: the icon, the label and the chevron, with
/// as much room after the chevron as before the icon.
pub(super) fn filter_width_of(label: f32) -> f32 {
    8.0 + 16.0 + 6.0 + label + 6.0 + 10.0 + 8.0
}

pub(super) fn filter_width(ui: &Ui, label: &str) -> f32 {
    filter_width_of(
        kit::galley(ui, label, 14.0, MEDIUM, theme::text_secondary(), 180.0)
            .size()
            .x,
    )
}

/// The room the tabs and the pull-down share in a row `width` wide: inside the sheet's padding
/// and the tabs' well.
pub(super) fn tab_room(width: f32) -> f32 {
    width - 2.0 * PADDING - 2.0 * outline::INSET
}

/// How the tab row spends its room.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct TabFit {
    /// Space each tab adds around its label.
    pub(super) padding: f32,
    /// The pull-down shows only its icon.
    pub(super) compact: bool,
}

/// Fits tabs with labels `labels` wide and a pull-down `filter` wide (`None`: there is none)
/// into `room`: first roomy tabs, then tighter tabs, then the pull-down reduced to its icon.
pub(super) fn fit_tabs(labels: &[f32], filters: &[f32], room: f32) -> TabFit {
    let attempts = [
        (TAB_PADDINGS[0], false),
        (TAB_PADDINGS[1], false),
        (TAB_PADDINGS[1], true),
        (TAB_PADDINGS[2], true),
        (TAB_PADDINGS[3], true),
    ];
    for (padding, compact) in attempts {
        let tabs: f32 = labels.iter().map(|label| label + padding).sum();
        let filter: f32 = filters
            .iter()
            .map(|full| FILTER_GAP + if compact { FILTER_COMPACT } else { *full })
            .sum();
        if tabs + filter <= room {
            return TabFit { padding, compact };
        }
    }
    TabFit {
        padding: TAB_PADDINGS[3],
        compact: true,
    }
}
