//! The economic calendar: a docked panel listing one week's releases day by day, as TradingView's
//! Calendar panel does. A header, the week and the filters, then the rows. It reads what it is
//! handed and returns what it was asked to change.

use crate::i18n::{datetime, tr, tr_c};
use crate::model::chart::moment_format;
use crate::model::timezone::effective_offset_secs;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::date_picker;
use crate::ui::kit::{self, MenuRow};
use crate::ui::theme;
use degenview_calendar::week::{self, Filters};
use degenview_calendar::{Country, EconomicEvent, Sector};
use degenview_market_core::calendar::{civil_from_days, days_from_civil};
use eframe::egui::{self, Align, Id, Layout, Rect, Sense, Ui, Vec2, vec2};

const TOOLBAR_HEIGHT: f32 = 44.0;
const WEEK_HEIGHT: f32 = 36.0;
const MARGIN: f32 = 16.0;
/// The column of a row's time, flag and importance.
const TIME_WIDTH: f32 = 46.0;
const BUTTON: f32 = 26.0;

/// What the panel keeps between frames; not saved.
pub struct PanelState {
    /// The Monday of the week listed, in days from 1970.
    pub monday: i64,
    /// A day to bring into view once its releases are listed.
    pub reveal: Option<i64>,
    /// The day at the top of the list, which a change of filters keeps in place.
    top: Option<i64>,
}

impl PanelState {
    /// The week of `day`, scrolled to it.
    pub fn at(day: i64) -> Self {
        Self {
            monday: week::monday_of(day),
            reveal: Some(day),
            top: None,
        }
    }
}

/// What the panel lists.
pub struct Input<'a> {
    pub releases: &'a [EconomicEvent],
    /// Whether an answer for this week has come.
    pub answered: bool,
    pub failed: bool,
    pub countries: &'a [Country],
    pub filters: &'a Filters,
    /// The moment the charts stand at: a replay has no figure for what came out later.
    pub now_ms: i64,
    /// The Monday of the week [`Self::releases`] were asked for.
    pub monday: i64,
    /// The tab the panel is in: popovers of two windows must not share an id.
    pub tab: u64,
}

/// What the panel asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Close,
    SetFilters(Filters),
}

pub fn show(ui: &mut Ui, state: &mut PanelState, input: &Input) -> Option<Action> {
    let mut action = None;
    // The content fills the panel however short it is.
    ui.set_min_height(ui.available_height());
    header(ui, &mut action);
    kit::panel_divider(ui);
    week_bar(ui, state, input, &mut action);
    kit::panel_divider(ui);
    // Another week was just picked: the releases at hand are still the last one's.
    if state.monday != input.monday {
        ui.ctx().request_repaint();
        return action;
    }
    let days = week::days(
        input.releases,
        state.monday,
        input.filters,
        effective_offset_secs,
    );
    if days.is_empty() {
        empty(ui, input, state.monday);
        return action;
    }
    let today = week::local_day(input.now_ms, effective_offset_secs);
    let time_width = time_width(ui);
    egui::ScrollArea::vertical()
        .id_salt(("economic-calendar", state.monday))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let reveal = state.reveal.take();
            let mut listed = days.iter().peekable();
            // Every day of the week has its heading, as TradingView's panel does.
            for day in state.monday..state.monday + 7 {
                let heading = day_heading(ui, day, day == today);
                if reveal == Some(day) {
                    ui.scroll_to_rect(heading, Some(Align::TOP));
                }
                // The clip reaches a little past the list, and a scroll stops a little short.
                let slack = heading.height() / 2.0;
                if heading.top() <= ui.clip_rect().top() + slack || day == state.monday {
                    state.top = Some(day);
                }
                match listed.next_if(|(of, _)| *of == day) {
                    Some((_, releases)) => {
                        for release in releases {
                            row(ui, release, input.now_ms, time_width);
                            kit::divider(ui);
                        }
                    }
                    None => no_events(ui),
                }
            }
        });
    // The rows above the day at the top change with the filters: the day stays.
    if matches!(action, Some(Action::SetFilters(_))) {
        state.reveal = state.top;
    }
    action
}

fn header(ui: &mut Ui, action: &mut Option<Action>) {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(width, TOOLBAR_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(MARGIN);
            ui.label(kit::text(
                tr!("Economic calendar"),
                kit::size::HEADLINE,
                kit::SEMIBOLD,
                theme::text_primary(),
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                let close = icons::button(
                    ui,
                    Icon::Xmark,
                    BUTTON,
                    theme::text_secondary(),
                    tr!("Close economic calendar"),
                );
                if close.clicked() {
                    *action = Some(Action::Close);
                }
            });
        },
    );
}

/// The week listed, which opens a month to pick another from, and the filters.
fn week_bar(ui: &mut Ui, state: &mut PanelState, input: &Input, action: &mut Option<Action>) {
    let width = ui.available_width();
    ui.allocate_ui_with_layout(
        vec2(width, WEEK_HEIGHT),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.add_space(MARGIN - 6.0);
            week_button(ui, state, input.now_ms, input.tab);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(12.0);
                filter_button(ui, input, action);
            });
        },
    );
}

fn short_date(day: i64) -> String {
    let (year, month, day) = civil_from_days(day);
    datetime::month_day(year, month, day)
}

fn week_button(ui: &mut Ui, state: &mut PanelState, now_ms: i64, tab: u64) {
    let range = tr!(
        "{from} – {to}",
        from = short_date(state.monday),
        to = short_date(state.monday + 6)
    );
    let response = kit::push_button(ui, Some(Icon::Calendar), &range, true);
    let id = Id::unique(("calendar-week", tab));
    let today = week::local_day(now_ms, effective_offset_secs);
    let picked =
        date_picker::show_week_popover(ui, id, &response, date_of(state.monday), date_of(today));
    if let Some(day) = picked {
        let day = days_from_civil(day.year, day.month, day.day);
        *state = PanelState::at(day);
    }
}

fn date_of(day: i64) -> date_picker::Day {
    let (year, month, day) = civil_from_days(day);
    date_picker::Day { year, month, day }
}

fn sector_label(sector: Sector) -> &'static str {
    match sector {
        Sector::Gdp => tr_c!("economic category", "GDP"),
        Sector::Jobs => tr_c!("economic category", "Jobs"),
        Sector::Prices => tr_c!("economic category", "Prices"),
        Sector::Money => tr_c!("economic category", "Money"),
        Sector::Trade => tr_c!("economic category", "Trade"),
        Sector::Government => tr_c!("economic category", "Government"),
        Sector::Business => tr_c!("economic category", "Business"),
        Sector::Consumer => tr_c!("economic category", "Consumer"),
        Sector::Housing => tr_c!("economic category", "Housing"),
        Sector::Market => tr_c!("economic category", "Markets"),
        Sector::Holidays => tr_c!("economic category", "Holidays"),
    }
}

fn filter_button(ui: &mut Ui, input: &Input, action: &mut Option<Action>) {
    let filters = input.filters;
    let changed = *filters != Filters::default();
    let color = if changed {
        theme::text_primary()
    } else {
        theme::text_secondary()
    };
    let button = icons::button(ui, Icon::Filter, BUTTON, color, tr!("Filters"));
    if changed {
        let dot = button.rect.right_top() + vec2(-5.0, 5.0);
        ui.painter().circle_filled(dot, 2.5, theme::text_primary());
    }
    let high = tr!("Only high importance");
    let categories = tr!("Categories");
    let countries = tr!("Countries");
    let reset = tr!("Reset");
    // Room for the submenus' chevrons beside their labels.
    let widths = [
        high.to_owned(),
        format!("{categories}    "),
        format!("{countries}    "),
    ];
    let width = kit::menu_width_for(ui, &widths, 0.0);
    let mut wanted = None;
    // Open until a click outside: a filter is rarely the only one wanted.
    let popup = kit::menu_popup(&button)
        .align(egui::RectAlign::BOTTOM_END)
        .gap(4.0)
        .width(width);
    kit::show_popup(&button, popup, |ui| {
        ui.set_width(width - kit::MENU_FRAME_MARGIN);
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if kit::menu_row(
            ui,
            MenuRow {
                checked: filters.high_only,
                ..MenuRow::new(high)
            },
        )
        .clicked()
        {
            let mut next = filters.clone();
            next.high_only = !next.high_only;
            wanted = Some(next);
        }
        submenu(ui, categories, |ui| {
            categories_menu(ui, filters, &mut wanted)
        });
        submenu(ui, countries, |ui| {
            countries_menu(ui, input.countries, filters, &mut wanted)
        });
        kit::menu_separator(ui);
        if kit::menu_row(
            ui,
            MenuRow {
                enabled: changed,
                ..MenuRow::new(reset)
            },
        )
        .clicked()
        {
            wanted = Some(Filters::default());
        }
    });
    if let Some(filters) = wanted {
        *action = Some(Action::SetFilters(filters));
    }
}

fn submenu(ui: &mut Ui, label: &str, content: impl FnOnce(&mut Ui)) {
    kit::menu_submenu(ui, MenuRow::new(label), 0.0, content);
}

fn categories_menu(ui: &mut Ui, filters: &Filters, wanted: &mut Option<Filters>) {
    let all = tr!("All categories");
    let mut labels = vec![all];
    labels.extend(Sector::ALL.map(sector_label));
    kit::menu_fit(ui, &labels);
    if kit::menu_row(
        ui,
        MenuRow {
            checked: filters.sectors.is_empty(),
            ..MenuRow::new(all)
        },
    )
    .clicked()
    {
        let mut next = filters.clone();
        next.sectors.clear();
        *wanted = Some(next);
    }
    kit::menu_separator(ui);
    for sector in Sector::ALL {
        let checked = filters.sectors.contains(&sector);
        if kit::menu_row(
            ui,
            MenuRow {
                checked,
                ..MenuRow::new(sector_label(sector))
            },
        )
        .clicked()
        {
            let mut next = filters.clone();
            if !next.sectors.remove(&sector) {
                next.sectors.insert(sector);
            }
            *wanted = Some(next);
        }
    }
}

fn countries_menu(
    ui: &mut Ui,
    countries: &[Country],
    filters: &Filters,
    wanted: &mut Option<Filters>,
) {
    let top = tr!("Top 20 economies");
    let mut named: Vec<(&str, &Country)> = countries
        .iter()
        .map(|country| (super::countries::name(country), country))
        .collect();
    named.sort_by_cached_key(|(name, _)| super::countries::sort_key(name));
    let mut labels = vec![top];
    labels.extend(named.iter().map(|(name, _)| *name));
    kit::menu_fit(ui, &labels);
    if kit::menu_row(
        ui,
        MenuRow {
            checked: filters.top_economies,
            ..MenuRow::new(top)
        },
    )
    .clicked()
    {
        let mut next = filters.clone();
        next.top_economies = !next.top_economies;
        *wanted = Some(next);
    }
    if countries.is_empty() {
        return;
    }
    kit::menu_separator(ui);
    egui::ScrollArea::vertical()
        .max_height(kit::MENU_MAX_HEIGHT)
        .show(ui, |ui| {
            for (name, country) in &named {
                let checked = filters.countries.contains(&country.code);
                if kit::menu_row(
                    ui,
                    MenuRow {
                        checked,
                        ..MenuRow::new(name)
                    },
                )
                .clicked()
                {
                    let mut next = filters.clone();
                    if !next.countries.remove(&country.code) {
                        next.countries.insert(country.code.clone());
                    }
                    *wanted = Some(next);
                }
            }
        });
}

/// The day's name over its releases, today's with a bar at its side; returns where it was drawn.
fn day_heading(ui: &mut Ui, day: i64, today: bool) -> Rect {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, theme::quaternary(0.35));
    if today {
        let bar = Rect::from_min_size(rect.min, vec2(3.0, rect.height()));
        ui.painter().rect_filled(bar, 0.0, theme::text_primary());
    }
    let name = datetime::weekday_month_day(civil_from_days(day), false);
    let galley = kit::galley(
        ui,
        &name,
        kit::size::SUBHEADLINE,
        kit::SEMIBOLD,
        theme::text_primary(),
        rect.width() - 2.0 * MARGIN,
    );
    ui.painter().galley(
        egui::pos2(
            rect.left() + MARGIN,
            rect.center().y - galley.size().y / 2.0,
        ),
        galley,
        egui::Color32::PLACEHOLDER,
    );
    rect
}

/// The clock time of a release in the chart's zone, empty where only its date is known.
fn time_of(release: &EconomicEvent) -> String {
    if !release.exact_time {
        return String::new();
    }
    let offset_ms = effective_offset_secs(release.at_ms).saturating_mul(1_000);
    let seconds = (release.at_ms + offset_ms)
        .div_euclid(1_000)
        .rem_euclid(86_400) as u32;
    moment_format::active().time_text(seconds / 3_600, seconds % 3_600 / 60, None)
}

/// What stands under the heading of a day with nothing listed.
fn no_events(ui: &mut Ui) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(MARGIN as i8, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(kit::text(
                tr!("No events"),
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_secondary(),
            ));
        });
}

/// The width of the times' column: a 12-hour clock writes longer ones.
fn time_width(ui: &Ui) -> f32 {
    [0, 10, 22]
        .map(|hour| moment_format::active().time_text(hour, 30, None))
        .iter()
        .map(|time| {
            kit::galley(
                ui,
                time,
                kit::size::SUBHEADLINE,
                kit::REGULAR,
                theme::text_secondary(),
                f32::INFINITY,
            )
            .size()
            .x
            .ceil()
        })
        .fold(TIME_WIDTH, f32::max)
}

fn row(ui: &mut Ui, release: &EconomicEvent, now_ms: i64, time_width: f32) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(MARGIN as i8, 8))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(time_width);
                    ui.label(kit::text(
                        time_of(release),
                        kit::size::SUBHEADLINE,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        super::flag(ui, &release.country);
                        super::importance_bars(ui, release.importance);
                    });
                });
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(kit::text(
                            release.name.as_str(),
                            kit::size::CALLOUT,
                            kit::MEDIUM,
                            theme::text_primary(),
                        ))
                        .wrap(),
                    );
                    super::figures(ui, release, now_ms);
                });
            });
        });
}

/// What stands where the rows would: loading, a failure, or a week with nothing to list.
fn empty(ui: &mut Ui, input: &Input, monday: i64) {
    let area = ui.available_rect_before_wrap();
    if !input.answered {
        kit::loading::message(ui, area, tr!("Loading the economic calendar…"));
        return;
    }
    // The days either side of the week come with it, and are not the week's.
    let none = !input.releases.iter().any(|release| {
        (monday..monday + 7).contains(&week::day_of(release, effective_offset_secs))
    });
    let text = if none && input.failed {
        tr!("The economic calendar could not be loaded.")
    } else if none {
        tr!("No releases for this week. The calendar reaches about 90 days back and ahead.")
    } else {
        tr!("No releases match the filters this week.")
    };
    egui::Frame::new()
        .inner_margin(egui::Margin::same(MARGIN as i8))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(kit::text(
                    text,
                    kit::size::CALLOUT,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Monday 2026-12-21, in days from 1970.
    const MONDAY: i64 = 20_808;

    /// Thirty releases on each of `days`, at noon UTC.
    fn releases_on(days: &[i64]) -> Vec<EconomicEvent> {
        days.iter()
            .flat_map(|&day| std::iter::repeat_n(day, 30))
            .map(|day| EconomicEvent {
                at_ms: day * 86_400_000 + 43_200_000,
                country: "us".into(),
                name: "CPI".into(),
                actual: None,
                forecast: None,
                prior: None,
                unit: Default::default(),
                digits: 1,
                exact_time: true,
                importance: Default::default(),
                sector: None,
            })
            .collect()
    }

    /// Draws the panel for a few frames with the releases of the week from `monday`.
    fn draw(state: &mut PanelState, releases: &[EconomicEvent], monday: i64) {
        let filters = Filters::default();
        let input = Input {
            releases,
            answered: true,
            failed: false,
            countries: &[],
            filters: &filters,
            now_ms: MONDAY * 86_400_000,
            monday,
            tab: 1,
        };
        let ctx = egui::Context::default();
        crate::ui::theme::install_offscreen(&ctx);
        for frame in 0..6 {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Default::default(), vec2(340.0, 600.0))),
                time: Some(f64::from(frame)),
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                show(ui, state, &input);
            });
            output.textures_delta.clear();
        }
    }

    #[test]
    fn the_day_asked_for_is_the_one_a_change_of_filters_keeps() {
        let mut state = PanelState::at(MONDAY + 1);
        draw(&mut state, &releases_on(&[MONDAY, MONDAY + 1]), MONDAY);
        assert_eq!(state.top, Some(MONDAY + 1));
    }

    /// The frame a week is picked in still has the last week's releases, which reach into the
    /// next Monday: listing them would scroll to a day that is about to move.
    #[test]
    fn a_picked_day_waits_for_its_own_week() {
        let thursday = MONDAY + 10;
        let mut state = PanelState::at(thursday);
        draw(&mut state, &releases_on(&[MONDAY + 1, MONDAY + 7]), MONDAY);
        assert_eq!(state.reveal, Some(thursday));
        draw(
            &mut state,
            &releases_on(&[MONDAY + 7, thursday]),
            MONDAY + 7,
        );
        assert_eq!(state.top, Some(thursday));
    }
}
