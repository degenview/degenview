//! The sheet an available update opens: what is new and fixed between this build and the release on
//! offer, then Update or Cancel. Installing starts here and nowhere else. A build that cannot
//! install the release itself gets the same list and a way to its page instead.
//!
//! Both the tab strip's mark and Settings ▸ About open it (`UpdateHost::review`) and call
//! `show_review` every frame; only the window the host names draws it.

use crate::build_info::VERSION;
use crate::host::update::{Phase, UpdateHost, UpdateView};
use crate::i18n::{self, datetime, tr, tr_c, tr_n};
use crate::model::changelog::{Change, Group, ReleaseNotes};
use crate::ui::kit::{self, REGULAR, SEMIBOLD, disclosure, sheet, size};
use crate::ui::theme;
use eframe::egui::{
    self, Color32, FontId, Id, Key, Margin, Stroke, TextFormat, Ui,
    collapsing_header::CollapsingState, text::LayoutJob,
};

mod art;
#[cfg(test)]
mod tests;

/// How wide the sheet is when the window has room. The versions' rows and the changes' lines read
/// better wide; a window too narrow for it gets the sheet at its width less the margins.
const WIDTH: f32 = 640.0;
/// The narrowest the sheet gets, whatever the window.
const MIN_WIDTH: f32 = 440.0;
/// The notes scroll beyond what the window leaves them, and never grow past `MAX_LIST`.
const MAX_LIST: f32 = 400.0;
/// The least the notes keep when the window is too short for everything else, so a list is never
/// squeezed to nothing. The smallest windows the app opens still hold the whole sheet at this.
const MIN_LIST: f32 = 96.0;
/// Clear space kept between the sheet and the top and bottom of its window.
const EDGE_MARGIN: f32 = 16.0;
/// Between the list and the link and note under it, and between the two lists.
const GROUP_GAP: f32 = 16.0;
/// The picture's card starts this far left of its box so it lines up with the list under it.
const PICTURE_LEAD: f32 = 16.0;
/// Above the header picture.
const TOP_SPACE: f32 = 24.0;
/// Between the header and the list.
const HEADER_GAP: f32 = 20.0;
/// Between the note about a manual download and the link under it.
const NOTE_GAP: f32 = 10.0;
/// Under the link, before the footer.
const BOTTOM_SPACE: f32 = 22.0;
/// Between a list's title and its first change.
const TITLE_GAP: f32 = 8.0;
/// Between two changes of a list.
const ENTRY_GAP: f32 = 7.0;
/// Between a bullet and its text.
const BULLET_GAP: f32 = 9.0;
/// Between the line over the notes and the notes.
const TOOLBAR_GAP: f32 = 8.0;
/// Under what a version holds, before the line that ends it.
const BODY_BOTTOM: f32 = 14.0;
/// From how many versions on the list keeps one height whichever are open, so the row under the
/// pointer does not move when it is clicked.
const FIXED_FROM: usize = 4;
/// From how many versions on a way to open or close them all is offered.
const ALL_FROM: usize = 2;
/// The size of a change written in code.
const CODE_TEXT: f32 = size::BODY - 1.0;
/// How far the sheet's height without its list may drift between frames before the next one is laid
/// out again.
const CHROME_TOLERANCE: f32 = 0.5;
/// The size of the notes' titles, the footnotes, the note and the link under the list.
const DETAIL_TEXT: f32 = size::SUBHEADLINE + 1.0;

/// How the person answered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Update,
    ViewRelease,
    Cancel,
}

/// Draws the sheet when `host` names this window for it, and carries out the answer: Update
/// installs, View Release opens the page, either one and Cancel close the sheet.
///
/// Update installs the release the sheet showed, not whichever one is on offer by the time it is
/// pressed: a check that replaced the offer in between leaves the sheet open on the new one. A new
/// offer drawn for the first time in the frame of a press is not answered either: the person has
/// not seen it yet (`UpdateHost::note_shown`). Cancel always counts.
pub fn show_review(ctx: &egui::Context, host: &UpdateHost, view: &UpdateView) {
    if !host.review_open_in(ctx.viewport_id()) {
        return;
    }
    let Phase::Available { version, url, .. } = &view.phase else {
        return;
    };
    let seen = host.note_shown(version);
    let Some(outcome) = show(ctx, view, VERSION) else {
        return;
    };
    if !seen && outcome != Outcome::Cancel {
        return;
    }
    match outcome {
        Outcome::Update => {
            if !host.install(ctx, version) {
                return;
            }
        }
        Outcome::ViewRelease => ctx.open_url(egui::OpenUrl::new_tab(url)),
        Outcome::Cancel => {}
    }
    host.close_review();
}

/// The sheet for the update `view` offers, over a build at `installed`; none when no update is on
/// offer. The answer comes back once: a press of a button, Escape or a click outside for Cancel.
///
/// The primary button takes the keyboard focus when the sheet opens, so Return or Space confirms
/// it like any focused button. Nothing reads Return itself: the key that pressed the button which
/// opened the sheet would otherwise confirm it in the same frame.
pub fn show(ctx: &egui::Context, view: &UpdateView, installed: &str) -> Option<Outcome> {
    let Phase::Available {
        version,
        url,
        installable,
        note,
        notes,
    } = &view.phase
    else {
        return None;
    };
    let id = Id::unique("update-review");
    let primary_id = id.with("primary");
    let ring = kit::focus::start_on(ctx, id, Some(primary_id));
    let mut outcome = None;
    let list_height = list_height(ctx.content_rect().height(), remembered_chrome(ctx, id));
    let width = sheet_width(ctx.content_rect().width());
    let ((), outside) = sheet::show_dismissable(ctx, id, width, |ui| {
        ui.add_space(TOP_SPACE);
        sheet::inset(ui, |ui| {
            sheet::header_picture(
                ui,
                art::SIZE,
                PICTURE_LEAD,
                &tr!("Update to DegenView {version}", version = version),
                &tr!("You have {installed}.", installed = installed),
                art::paint,
            );
        });
        ui.add_space(HEADER_GAP);
        let shown_list = notes_list(ui, id, ring, version, notes.as_deref(), list_height);
        ui.add_space(GROUP_GAP);
        sheet::inset(ui, |ui| {
            if !installable && let Some(note) = note {
                ui.add(
                    egui::Label::new(kit::text(
                        note,
                        DETAIL_TEXT,
                        REGULAR,
                        theme::text_secondary(),
                    ))
                    .wrap(),
                );
                ui.add_space(NOTE_GAP);
            }
            release_notes_link(ui, url);
            ui.add_space(BOTTOM_SPACE);
        });
        sheet::footer(ui, |ui| {
            let label = if *installable {
                tr!("Update")
            } else {
                tr!("View Release")
            };
            if kit::sheet_button_focusable(ui, primary_id, ring, label, true, true).clicked() {
                outcome = Some(if *installable {
                    Outcome::Update
                } else {
                    Outcome::ViewRelease
                });
            }
            if kit::sheet_button_focusable(ui, id.with("cancel"), ring, tr!("Cancel"), false, true)
                .clicked()
            {
                outcome = Some(Outcome::Cancel);
            }
        });
        remember_chrome(ui, id, ui.min_rect().height() - shown_list);
    });
    if outcome.is_none() && (outside || ctx.input(|input| input.key_pressed(Key::Escape))) {
        outcome = Some(Outcome::Cancel);
    }
    outcome
}

/// The sheet's width in a window `window` points wide: `WIDTH`, or what the margins leave.
fn sheet_width(window: f32) -> f32 {
    (window - 2.0 * EDGE_MARGIN).clamp(MIN_WIDTH, WIDTH)
}

/// How tall the notes may be in a window `window` points high, when everything else in the sheet
/// takes `chrome`: what is left between the margins, never more than `MAX_LIST` and, when even
/// that is too little, `MIN_LIST` all the same.
fn list_height(window: f32, chrome: f32) -> f32 {
    (window - chrome - 2.0 * EDGE_MARGIN).clamp(MIN_LIST, MAX_LIST)
}

/// The height of the sheet without its notes, as the previous frame laid it out (the header, the
/// note under the list, the link, the footer). The first frame of a sheet is a sizing pass nobody
/// sees, so it may assume the list is free to grow.
fn remembered_chrome(ctx: &egui::Context, id: Id) -> f32 {
    ctx.data(|data| data.get_temp(id.with("chrome")))
        .unwrap_or(0.0)
}

fn remember_chrome(ui: &Ui, id: Id, chrome: f32) {
    let ctx = ui.ctx();
    let before = remembered_chrome(ctx, id);
    ctx.data_mut(|data| data.insert_temp(id.with("chrome"), chrome));
    if (chrome - before).abs() > CHROME_TOLERANCE {
        ctx.request_repaint();
    }
}

/// The versions the update brings, a card of folded groups that scrolls past `height`; or a calm line
/// when the notes could not be had. Returns the height the scrolling part took, which the sheet
/// leaves out of what it remembers of its other parts.
///
/// While there is more above or below the visible part its edge fades into the card and the bar
/// stays in view, so a list never looks finished where it is only cut.
fn notes_list(
    ui: &mut Ui,
    id: Id,
    ring: bool,
    offered: &str,
    notes: Option<&ReleaseNotes>,
    height: f32,
) -> f32 {
    let Some(notes) = notes.filter(|notes| !notes.groups.is_empty()) else {
        sheet::inset(ui, |ui| {
            ui.add(
                egui::Label::new(kit::text(
                    tr!("The release notes could not be loaded."),
                    size::BODY,
                    REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
        });
        return 0.0;
    };
    let notes_id = id.with(("notes", offered));
    let locale = i18n::current();
    let fixed_height = notes.groups.len() >= FIXED_FROM;
    sheet::inset(ui, |ui| {
        toolbar(ui, notes_id, notes);
        let card = egui::Frame::new()
            .fill(theme::card_fill(false))
            .stroke(Stroke::new(1.0, theme::card_border(false)))
            .corner_radius(kit::CARD_RADIUS)
            .inner_margin(Margin::same(1))
            .show(ui, |ui| {
                kit::scroll::keep_bars_visible(ui);
                let output = egui::ScrollArea::vertical()
                    .id_salt("update-review-notes")
                    .max_height(height)
                    .auto_shrink([false, !fixed_height])
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    )
                    .show(ui, |ui| groups(ui, notes_id, ring, notes, locale));
                let beyond = kit::scroll::Beyond::of(
                    output.state.clamped_offset().y,
                    output.content_size.y,
                    output.inner_rect.height(),
                );
                // What the card is on: the sheet under the card's faint fill.
                let ground = theme::floating().blend(theme::card_fill(false));
                kit::scroll::fade_edges(
                    ui.painter(),
                    output.inner_rect.shrink2(egui::vec2(6.0, 0.0)),
                    ground,
                    beyond,
                );
                output.inner_rect.height()
            });
        card.inner
    })
}

/// How many versions there are, and a way to open or close them all.
fn toolbar(ui: &mut Ui, notes_id: Id, notes: &ReleaseNotes) {
    let count = notes.groups.len();
    if count < ALL_FROM {
        return;
    }
    let all_open = notes
        .groups
        .iter()
        .all(|group| group_state(ui.ctx(), notes_id, group, false).is_open());
    ui.horizontal(|ui| {
        ui.label(kit::text(
            tr_n!(count, "{count} new version", "{count} new versions"),
            DETAIL_TEXT,
            REGULAR,
            theme::text_secondary(),
        ));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if all_open {
                tr!("Collapse all")
            } else {
                tr!("Expand all")
            };
            let response = ui
                .add(
                    egui::Label::new(
                        kit::text(label, DETAIL_TEXT, REGULAR, theme::text_secondary()).underline(),
                    )
                    .sense(egui::Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                for group in &notes.groups {
                    let mut state = group_state(ui.ctx(), notes_id, group, false);
                    state.set_open(!all_open);
                    state.store(ui.ctx());
                }
            }
        });
    });
    ui.add_space(TOOLBAR_GAP);
}

/// The id of the state of `version`'s group in the notes of the update to `offered`.
#[cfg(test)]
fn state_id(offered: &str, version: &str) -> Id {
    Id::unique("update-review")
        .with(("notes", offered))
        .with(version.to_owned())
}

/// The id of `version`'s row, which keyboard focus can be put on.
#[cfg(test)]
fn row_id(offered: &str, version: &str) -> Id {
    Id::unique("update-review")
        .with(("notes", offered))
        .with(("row", version.to_owned()))
}

/// Whether a version of the update is shown open. The newest starts open, the rest closed.
fn group_state(ctx: &egui::Context, notes_id: Id, group: &Group, newest: bool) -> CollapsingState {
    CollapsingState::load_with_default_open(ctx, notes_id.with(&group.version), newest)
}

/// The versions one under another, each a row that opens onto its changes, a hairline between.
fn groups(ui: &mut Ui, notes_id: Id, ring: bool, notes: &ReleaseNotes, locale: i18n::Locale) {
    ui.spacing_mut().item_spacing.y = 0.0;
    for (at, group) in notes.groups.iter().enumerate() {
        if at > 0 {
            let (line, _) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
            ui.painter()
                .rect_filled(line, 0.0, theme::card_border(false));
        }
        let mut state = group_state(ui.ctx(), notes_id, group, at == 0);
        let response = disclosure::row(
            ui,
            notes_id.with(("row", &group.version)),
            state.is_open(),
            &group.version,
            &group.date.map_or_else(String::new, |(year, month, day)| {
                datetime::date(year, month, day)
            }),
            &counts(group),
            ring,
        );
        if response.clicked() {
            state.toggle(ui);
        }
        state.show_body_unindented(ui, |ui| group_body(ui, group, locale));
    }
    if notes.older_omitted {
        let (line, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
        ui.painter()
            .rect_filled(line, 0.0, theme::card_border(false));
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(disclosure::BODY_INDENT);
            ui.add(
                egui::Label::new(kit::text(
                    tr!("Older versions are not listed here."),
                    DETAIL_TEXT,
                    REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
        });
        ui.add_space(12.0);
    }
}

/// What a closed version still says about itself: how many new and fixed changes it holds.
fn counts(group: &Group) -> Vec<String> {
    let mut counts = Vec::new();
    if !group.new.is_empty() {
        counts.push(tr_n!(group.new.len(), "{count} new", "{count} new"));
    }
    if !group.fixed.is_empty() {
        counts.push(tr_n!(group.fixed.len(), "{count} fixed", "{count} fixed"));
    }
    counts
}

/// What a version changed: New, then Fixed, each only when it has entries; a calm line when it had
/// nothing a person would notice.
fn group_body(ui: &mut Ui, group: &Group, locale: i18n::Locale) {
    egui::Frame::new()
        .inner_margin(Margin {
            left: disclosure::BODY_INDENT as i8,
            right: 16,
            top: 2,
            bottom: BODY_BOTTOM as i8,
        })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            if group.new.is_empty() && group.fixed.is_empty() {
                ui.add(
                    egui::Label::new(kit::text(
                        tr!("No changes you would notice."),
                        size::BODY,
                        REGULAR,
                        theme::text_secondary(),
                    ))
                    .wrap(),
                );
                return;
            }
            let lists = [
                (tr_c!("release notes heading", "New"), &group.new),
                (tr_c!("release notes heading", "Fixed"), &group.fixed),
            ];
            for (index, (title, entries)) in lists
                .into_iter()
                .filter(|(_, entries)| !entries.is_empty())
                .enumerate()
            {
                if index > 0 {
                    ui.add_space(GROUP_GAP);
                }
                ui.label(kit::text(
                    title,
                    DETAIL_TEXT,
                    SEMIBOLD,
                    theme::text_secondary(),
                ));
                ui.add_space(TITLE_GAP);
                for (at, entry) in entries.iter().enumerate() {
                    if at > 0 {
                        ui.add_space(ENTRY_GAP);
                    }
                    bullet(ui, entry, locale);
                }
            }
        });
}

/// One change: a bullet, and its text wrapped to the width left beside it so a long line hangs
/// under its first word. What is between backticks is set in code.
fn bullet(ui: &mut Ui, change: &Change, locale: i18n::Locale) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = BULLET_GAP;
        ui.label(kit::text(
            "\u{2022}",
            size::BODY,
            REGULAR,
            theme::text_secondary(),
        ));
        ui.add(
            egui::Label::new(with_code(
                change.text(locale),
                size::BODY,
                theme::text_primary(),
            ))
            .wrap(),
        );
    });
}

/// `text` with the spans between backticks in code, as they are written in a change.
fn with_code(text: &str, size: f32, color: Color32) -> LayoutJob {
    let weight = egui::epaint::text::VariationCoords::new([("wght", REGULAR)]);
    let plain = TextFormat {
        font_id: FontId::proportional(size),
        color,
        coords: weight.clone(),
        ..TextFormat::default()
    };
    let code = TextFormat {
        font_id: FontId::monospace(CODE_TEXT),
        background: theme::ink(24),
        coords: weight,
        ..plain.clone()
    };
    let mut job = LayoutJob::default();
    // Backticks that do not pair up are part of the text.
    if text.matches('`').count() % 2 == 1 {
        job.append(text, 0.0, plain);
        return job;
    }
    for (at, piece) in text.split('`').enumerate() {
        if !piece.is_empty() {
            job.append(
                piece,
                0.0,
                if at % 2 == 1 {
                    code.clone()
                } else {
                    plain.clone()
                },
            );
        }
    }
    job
}

/// "Full release notes", gray and underlined like every link in the app. The sheet stays open.
fn release_notes_link(ui: &mut Ui, url: &str) {
    let response = ui
        .add(
            egui::Label::new(
                kit::text(
                    tr!("Full release notes"),
                    DETAIL_TEXT,
                    REGULAR,
                    theme::text_secondary(),
                )
                .underline(),
            )
            .sense(egui::Sense::click()),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(url);
    if response.clicked() {
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}
