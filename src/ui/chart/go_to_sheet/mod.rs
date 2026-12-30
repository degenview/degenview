//! The "Go to" sheet: a date (and, on an intraday chart, a time) to scroll to, or a custom
//! range to fit across the plot. Pure view: it returns what was asked and the workspace loads
//! the history and moves the chart. Dates and times are written in the chart's time zone.

use crate::clock::now_ms;
use crate::i18n::tr;
use crate::model::chart::go_to::{GoTo, Moment};
use crate::model::portfolio::editor::{date_text, parse_date_text};
use crate::model::timezone::{effective_offset_secs, moment_local_ms, utc_from_local_ms};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::date_picker::{self, Day, DayMark};
use crate::ui::kit::focus;
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, outline, sheet, size};
use crate::ui::theme;
use degenview_market_core::calendar::days_from_civil;
use eframe::egui::{self, Id, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

/// The column the tabs, the fields, the calendar and the buttons all fill.
const WIDTH: f32 = 308.0;
/// About as high as the sheet gets, on its Custom range tab: what its top is placed by.
const TALLEST: f32 = 520.0;
const TIME_WIDTH: f32 = 96.0;
const FIELD_GAP: f32 = 8.0;
const DAY_MS: i64 = 86_400_000;
/// How far back a custom range starts until the user says otherwise.
const DEFAULT_RANGE_DAYS: i64 = 30;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Tab {
    #[default]
    Date,
    Range,
}

/// One of the three moments the sheet edits.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Row {
    #[default]
    Date,
    From,
    To,
}

/// A moment as typed: `YYYY-MM-DD` and `HH:MM`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Fields {
    day: String,
    time: String,
    /// The instant the text was written from a bar, with that text. A wall-clock time alone
    /// cannot say which one it is in the hour a clock falls back over.
    exact: Option<(String, String, i64)>,
}

/// A bar's open time, as the fields write it and as an instant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BarTime {
    pub local_ms: i64,
    pub epoch_ms: i64,
}

impl Fields {
    /// The fields of a local wall-clock time in epoch milliseconds.
    fn of(local_ms: i64, time: Option<&str>) -> Self {
        let text = date_text(local_ms, 0);
        let (day, clock) = text.split_once(' ').unwrap_or((&text, "00:00"));
        // A bar shorter than a minute opens between two of them.
        let seconds = local_ms.div_euclid(1_000).rem_euclid(60);
        let clock = if seconds == 0 {
            clock.to_owned()
        } else {
            format!("{clock}:{seconds:02}")
        };
        Self {
            exact: None,
            day: day.to_owned(),
            time: time.map_or(clock, str::to_owned),
        }
    }

    /// The typed date, as local milliseconds at its midnight.
    fn midnight(&self) -> Option<i64> {
        if self.day.contains([' ', 'T']) {
            return None;
        }
        parse_date_text(&self.day, 0)
    }

    /// The moment typed: a date alone on a chart of days or longer, else in the chart's zone.
    fn moment(&self, daily: bool) -> Option<Moment> {
        let midnight = self.midnight()?;
        if daily {
            return Some(Moment::Day(midnight.div_euclid(DAY_MS)));
        }
        if let Some((day, time, epoch_ms)) = &self.exact
            && *day == self.day
            && *time == self.time
        {
            return Some(Moment::At(*epoch_ms));
        }
        let time = self.time.trim();
        if time.is_empty() || time.contains([' ', 'T']) {
            return None;
        }
        // `9:30` is as good as `09:30`.
        let time = if time.find(':') == Some(1) {
            format!("0{time}")
        } else {
            time.to_owned()
        };
        let local = parse_date_text(&format!("{} {time}", self.day.trim()), 0)?;
        Some(Moment::At(utc_from_local_ms(local, effective_offset_secs)))
    }
}

/// Owned by the workspace; `show` edits it. What was typed stays for the next opening.
#[derive(Default)]
pub struct GoToSheet {
    tab: Tab,
    date: Fields,
    from: Fields,
    to: Fields,
    /// The moment the calendar picks.
    editing: Row,
    /// The (year, month) the calendar shows.
    shown: (i64, i64),
    /// The chart's bars are days or longer: they are picked by date alone.
    daily: bool,
    /// The newest bar's local time. It may be dated past the wall clock's day: a market's
    /// trading day starts the evening before.
    pub latest_ms: Option<i64>,
}

/// What became of the last thing asked.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Progress<'a> {
    #[default]
    Idle,
    /// Older history is on its way.
    Loading,
    /// Why `0` did not move the chart; said for as long as that is still what is asked.
    Failed(GoTo, &'a str),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Answer {
    Go(GoTo),
    /// Stop waiting for history; the sheet stays.
    Stop,
    Close,
}

impl GoToSheet {
    /// Readies the sheet for a chart. The range is what the chart shows, `shown` (its first and
    /// last bar); the date is what was typed before, or today.
    pub fn open(&mut self, daily: bool, shown: Option<(BarTime, BarTime)>) {
        self.daily = daily;
        let now = self.now_ms();
        if self.date.day.is_empty() {
            self.date = Fields::of(now, Some("00:00"));
        }
        if let Some((first, last)) = shown {
            let of = |bar: BarTime| {
                let fields = Fields::of(bar.local_ms, None);
                let exact = Some((fields.day.clone(), fields.time.clone(), bar.epoch_ms));
                Fields { exact, ..fields }
            };
            self.from = of(first);
            self.to = of(last);
        } else if self.from.day.is_empty() {
            self.from = Fields::of(now - DEFAULT_RANGE_DAYS * DAY_MS, Some("00:00"));
            self.to = Fields::of(now, Some("23:59"));
        }
        self.edit(match self.tab {
            Tab::Date => Row::Date,
            Tab::Range => Row::From,
        });
    }

    /// Whether the sheet asks for dates alone.
    pub fn is_daily(&self) -> bool {
        self.daily
    }

    /// The wall clock in the chart's zone, or the newest bar where that is dated later.
    fn now_ms(&self) -> i64 {
        let now = moment_local_ms(now_ms());
        self.latest_ms.map_or(now, |latest| latest.max(now))
    }

    fn fields(&self, row: Row) -> &Fields {
        match row {
            Row::Date => &self.date,
            Row::From => &self.from,
            Row::To => &self.to,
        }
    }

    fn fields_mut(&mut self, row: Row) -> &mut Fields {
        match row {
            Row::Date => &mut self.date,
            Row::From => &mut self.from,
            Row::To => &mut self.to,
        }
    }

    /// Points the calendar at `row` and its month.
    fn edit(&mut self, row: Row) {
        self.editing = row;
        self.follow_typed();
    }

    /// Shows the month of the date being edited, or this one while it is not a date.
    fn follow_typed(&mut self) {
        let local = self
            .fields(self.editing)
            .midnight()
            .unwrap_or_else(|| self.now_ms());
        let (day, ..) = date_picker::fields(local, 0);
        self.shown = (day.year, day.month);
    }

    /// Writes a day picked on the calendar; a range then asks for its end.
    fn pick(&mut self, day: Day) {
        let midnight = date_picker::instant(day, 0, 0, 0);
        let row = self.editing;
        self.fields_mut(row).day = Fields::of(midnight, None).day;
        if row == Row::From {
            self.editing = Row::To;
        }
    }

    /// What the current tab asks for, or why it cannot.
    fn target(&self) -> Result<GoTo, &'static str> {
        let moment = |row| {
            self.fields(row).moment(self.daily).ok_or(if self.daily {
                tr!("Enter the date as YYYY-MM-DD.")
            } else {
                tr!("Enter the date as YYYY-MM-DD and the time as HH:MM.")
            })
        };
        match self.tab {
            Tab::Date => moment(Row::Date).map(GoTo::Date),
            Tab::Range => {
                let (from, to) = (moment(Row::From)?, moment(Row::To)?);
                if from.epoch_ms() > to.epoch_ms() {
                    return Err(tr!("The start of the range is after its end."));
                }
                Ok(GoTo::Range { from, to })
            }
        }
    }
}

/// Draws the sheet and returns what was asked, if anything.
pub fn show(ctx: &egui::Context, state: &mut GoToSheet, progress: Progress) -> Option<Answer> {
    let id = Id::unique("go-to");
    let loading = progress == Progress::Loading;
    let width = WIDTH + 2.0 * f32::from(sheet::INSET);
    // Return with nothing focused. Read before the sheet draws, from what the frame before left:
    // the press that opened the sheet, or one for a dialog over it, is not the sheet's.
    let enter = focus::default_enter(ctx, id, !loading);
    let (mut answer, away) = sheet::show_dismissable_from_top(ctx, id, width, TALLEST, |ui| {
        focus::note_modal(ui, id);
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(20.0);
        let (mut answer, go) = sheet::inset(ui, |ui| {
            ui.set_width(WIDTH);
            let answer = header(ui);
            ui.add_space(14.0);
            let go = ui.add_enabled_ui(!loading, |ui| body(ui, id, state)).inner;
            status(ui, state, progress);
            (answer, go)
        });
        focus::note_typing(ui.ctx(), id);
        ui.add_space(10.0);
        answer = answer.or(footer(ui, state, loading, go || enter));
        answer
    });
    // Esc stops a load first; a click outside puts the sheet away, load and all.
    answer = answer.or(away.map(|away| match away {
        sheet::Dismiss::Escape if loading => Answer::Stop,
        sheet::Dismiss::Escape | sheet::Dismiss::ClickOutside => Answer::Close,
    }));
    answer
}

fn header(ui: &mut Ui) -> Option<Answer> {
    let mut answer = None;
    ui.horizontal(|ui| {
        ui.label(kit::text(
            tr!("Go to"),
            size::TITLE2,
            SEMIBOLD,
            theme::text_primary(),
        ));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if icons::button(ui, Icon::Xmark, 22.0, theme::text_secondary(), tr!("Close")).clicked()
            {
                answer = Some(Answer::Close);
            }
        });
    });
    answer
}

/// The tabs, the fields and the calendar. Returns whether Return in a field or a double-clicked
/// day asked to go.
fn body(ui: &mut Ui, id: Id, state: &mut GoToSheet) -> bool {
    let mut tab = state.tab;
    kit::segmented_filling(
        ui,
        id.with("tab"),
        &[(Tab::Date, tr!("Date")), (Tab::Range, tr!("Custom range"))],
        &mut tab,
        WIDTH,
    );
    if tab != state.tab {
        state.tab = tab;
        state.edit(match tab {
            Tab::Date => Row::Date,
            Tab::Range => Row::From,
        });
    }
    ui.add_space(12.0);

    let mut go = false;
    match state.tab {
        Tab::Date => go |= moment_row(ui, id, state, Row::Date),
        Tab::Range => {
            for (row, label) in [(Row::From, tr!("From")), (Row::To, tr!("To"))] {
                ui.label(kit::text(
                    label,
                    size::CAPTION,
                    REGULAR,
                    theme::text_secondary(),
                ));
                ui.add_space(4.0);
                go |= moment_row(ui, id, state, row);
                ui.add_space(8.0);
            }
        }
    }
    ui.add_space(10.0);

    let number = |day: Day| days_from_civil(day.year, day.month, day.day);
    let day_of = |row| {
        let local = state.fields(row).midnight()?;
        Some(number(date_picker::fields(local, 0).0))
    };
    let (first, last) = match state.tab {
        Tab::Date => (day_of(Row::Date), day_of(Row::Date)),
        Tab::Range => (day_of(Row::From), day_of(Row::To)),
    };
    let today = date_picker::fields(state.now_ms(), 0).0;
    // The two ends where they make a range worth banding.
    let range = first.zip(last).filter(|(first, last)| first < last);
    let mark = |day| {
        let day = number(day);
        match range {
            Some((first, _)) if day == first => DayMark::Start,
            Some((_, last)) if day == last => DayMark::End,
            _ if Some(day) == first || Some(day) == last => DayMark::Selected,
            _ if day > number(today) => DayMark::Off,
            Some((first, last)) if first < day && day < last => DayMark::Within,
            _ => DayMark::Open,
        }
    };
    let mut shown = state.shown;
    let picked = date_picker::month_view(ui, id.with("calendar"), &mut shown, WIDTH, mark, today);
    state.shown = shown;
    if let Some(day) = picked {
        state.pick(day);
        go |= state.tab == Tab::Date
            && ui.input(|input| {
                input
                    .pointer
                    .button_double_clicked(egui::PointerButton::Primary)
            });
    }
    go
}

/// The date and time fields of one moment. Returns whether Return was pressed in one.
fn moment_row(ui: &mut Ui, id: Id, state: &mut GoToSheet, row: Row) -> bool {
    let daily = state.daily;
    let date_width = if daily {
        WIDTH
    } else {
        WIDTH - TIME_WIDTH - FIELD_GAP
    };
    // The calendar's target is marked only where there is a choice of them.
    let marked = row != Row::Date && state.editing == row;
    let mut submitted = false;
    let mut focus = false;
    let mut typed = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = FIELD_GAP;
        let fields = state.fields_mut(row);
        let wrong = fields.midnight().is_none();
        let date = field(
            ui,
            id.with((row as u8, "date")),
            &mut fields.day,
            "YYYY-MM-DD",
            date_width,
            Icon::Calendar,
            (marked, wrong),
        );
        focus |= date.has_focus() || date.gained_focus();
        typed |= date.changed();
        submitted |= entered(ui, &date);
        if !daily {
            let wrong = !wrong && fields.moment(false).is_none();
            let time = field(
                ui,
                id.with((row as u8, "time")),
                &mut fields.time,
                "HH:MM",
                TIME_WIDTH,
                Icon::Clock,
                (false, wrong),
            );
            focus |= time.has_focus() || time.gained_focus();
            submitted |= entered(ui, &time);
        }
    });
    if focus && state.editing != row {
        state.edit(row);
    }
    if typed {
        state.follow_typed();
    }
    submitted
}

fn entered(ui: &Ui, response: &egui::Response) -> bool {
    response.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter))
}

/// A field with its icon at the right. `marked` lightens its hairline, `wrong` reddens it.
fn field(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    hint: &str,
    width: f32,
    icon: Icon,
    (marked, wrong): (bool, bool),
) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(vec2(width, outline::TALL_HEIGHT), Sense::hover());
    let focused = ui.memory(|memory| memory.has_focus(id));
    let frame = kit::field_frame(false);
    let stroke = if wrong {
        Stroke::new(1.5, theme::down())
    } else if focused || marked {
        Stroke::new(1.5, theme::text_secondary())
    } else {
        Stroke::new(1.0, frame.stroke.color)
    };
    ui.painter().rect_filled(rect, outline::RADIUS, frame.fill);
    ui.painter()
        .rect_stroke(rect, outline::RADIUS, stroke, StrokeKind::Inside);
    icons::paint(
        ui.painter(),
        egui::Rect::from_center_size(pos2(rect.right() - 14.0, rect.center().y), vec2(12.0, 12.0)),
        icon,
        theme::text_secondary(),
    );
    let inner = egui::Rect::from_min_max(
        pos2(rect.left() + 8.0, rect.top()),
        pos2(rect.right() - 24.0, rect.bottom()),
    );
    // A child of its own: the row's cursor stays at the end of the field, not of the text in it.
    let mut content = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    kit::plain_field(
        &mut content,
        id,
        text,
        hint,
        size::BODY,
        REGULAR,
        inner.width(),
    )
}

/// The line under the calendar: why the sheet cannot go, or that it is on its way.
fn status(ui: &mut Ui, state: &GoToSheet, progress: Progress) {
    let problem = match (progress, state.target()) {
        (Progress::Loading, _) => None,
        (_, Err(message)) => Some(message),
        (Progress::Failed(asked, message), Ok(target)) if asked == target => Some(message),
        (_, Ok(_)) => None,
    };
    if let Some(message) = problem {
        ui.add_space(10.0);
        ui.add(egui::Label::new(kit::text(message, size::CAPTION, REGULAR, theme::down())).wrap());
    }
    if progress == Progress::Loading {
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add(
                LoadingIndicator::new()
                    .size(14.0)
                    .color(theme::text_secondary()),
            );
            ui.label(kit::text(
                tr!("Loading older history…"),
                size::CAPTION,
                REGULAR,
                theme::text_secondary(),
            ));
        });
    }
}

/// "Today" at the leading edge, the two answers at the trailing one. `go` is that Return or a
/// double-clicked day asked already.
fn footer(ui: &mut Ui, state: &mut GoToSheet, loading: bool, go: bool) -> Option<Answer> {
    let target = state.target();
    let mut answer = None;
    sheet::footer_split(
        ui,
        |ui| {
            // As tall as the buttons, so that the link stands on their line.
            ui.set_height(28.0);
            ui.add_enabled_ui(!loading, |ui| {
                let link = egui::Label::new(
                    kit::text(tr!("Today"), size::BODY, REGULAR, theme::text_secondary())
                        .underline(),
                )
                .sense(Sense::click());
                if ui
                    .add(link)
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked()
                {
                    let midnight =
                        date_picker::instant(date_picker::fields(state.now_ms(), 0).0, 0, 0, 0);
                    let row = state.editing;
                    state.fields_mut(row).day = Fields::of(midnight, None).day;
                    state.follow_typed();
                }
            });
        },
        |ui| {
            let ready = target.is_ok() && !loading;
            if (kit::sheet_button(ui, tr!("Go to"), true, ready).clicked() || (go && ready))
                && let Ok(target) = target
            {
                answer = Some(Answer::Go(target));
            }
            if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                answer = Some(if loading { Answer::Stop } else { Answer::Close });
            }
        },
    );
    answer
}

#[cfg(test)]
mod tests;
