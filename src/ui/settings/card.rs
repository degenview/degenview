//! The building blocks of Swift's settings pages: a titled section, a `SettingsCardRow` (icon
//! badge, title and hint on the left, the control anchored right) and the macOS switch.

use crate::service::llm::report::ErrorReport;
use crate::ui::icons::{self, Icon};
use crate::ui::theme;
use eframe::egui::{self, Align, CursorIcon, Layout, Role, Sense, Ui, Vec2, vec2};
use std::borrow::Cow;
use std::sync::Arc;

/// Width kept for a card's control when its text wraps.
pub const CONTROL_RESERVE: f32 = 130.0;
/// The least room the words of a card may be left beside its control: below it the control moves
/// under them.
const MIN_TEXT_ROOM: f32 = 120.0;
/// The height of the row a stacked card's control sits in.
const STACKED_CONTROL_HEIGHT: f32 = 28.0;

/// A section heading: `.title3` semibold with an optional `.subheadline` secondary line.
pub fn section_title(ui: &mut Ui, title: &str, subtitle: Option<&str>) {
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.label(crate::ui::kit::text(
        title,
        15.0,
        crate::ui::kit::SEMIBOLD,
        theme::text_primary(),
    ));
    if let Some(subtitle) = subtitle {
        ui.label(crate::ui::kit::text(
            subtitle,
            11.5,
            crate::ui::kit::REGULAR,
            theme::text_secondary(),
        ));
    }
    ui.add_space(8.0);
}

/// One setting as a card: the control sits on the right at its natural size. Returns what
/// `control` returns.
pub fn card<R>(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    hint: Option<&str>,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    card_reserving(ui, icon, title, hint, CONTROL_RESERVE, control)
}

/// [`card`] for a control wider than the usual one: `reserve` points are kept for it, and the
/// hint wraps within what is left.
pub fn card_reserving<R>(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    hint: Option<&str>,
    reserve: f32,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    card_below(ui, icon, title, hint, reserve, control, None::<fn(&mut Ui)>)
}

/// [`card_reserving`] with rows of its own under the text and the control, in the same card:
/// settings that only matter while the control is on. `below` draws them across the card's full
/// width, each under a [`crate::ui::kit::divider`]; it is `None` when there is nothing to show,
/// and the card is then the one [`card_reserving`] draws.
pub fn card_below<R>(
    ui: &mut Ui,
    icon: Icon,
    title: &str,
    hint: Option<&str>,
    reserve: f32,
    control: impl FnOnce(&mut Ui) -> R,
    below: Option<impl FnOnce(&mut Ui)>,
) -> R {
    let mut result = None;
    framed(ui, false, |inner, inner_width| {
        // The text and the control side by side, unless that leaves the text too little room: then the
        // control goes under it, so a wide control never runs over the words beside it.
        let text_room = inner_width - 30.0 - 14.0 * 2.0 - reserve;
        let stacked = text_room < MIN_TEXT_ROOM;
        // Run in one of two places, whichever the card is laid out in.
        let mut control = Some(control);
        // At least the badge's height, so a card with no hint centres its title on it.
        let row = vec2(inner_width, 30.0);
        inner.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let (badge, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
            crate::ui::kit::paint_card_badge(ui, badge, icon);
            ui.vertical(|ui| {
                // The hint wraps within what the control leaves: a card's width never grows.
                ui.set_max_width(if stacked {
                    inner_width - 30.0 - 14.0
                } else {
                    text_room
                });
                ui.spacing_mut().item_spacing.y = 3.0;
                if hint.is_none() {
                    // A lone title centres on the badge beside it.
                    ui.add_space(7.0);
                }
                ui.label(crate::ui::kit::text(
                    title,
                    12.0,
                    crate::ui::kit::SEMIBOLD,
                    theme::text_primary(),
                ));
                if let Some(hint) = hint {
                    ui.add(hint_label(hint));
                }
            });
            if !stacked {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    result = control.take().map(|control| control(ui));
                });
            }
        });
        if stacked {
            inner.add_space(10.0);
            // A fixed row: a bare right-to-left layout claims all the height that is left.
            inner.allocate_ui_with_layout(
                vec2(inner_width, STACKED_CONTROL_HEIGHT),
                Layout::right_to_left(Align::Center),
                |ui| {
                    result = control.take().map(|control| control(ui));
                },
            );
        }
        if let Some(below) = below {
            inner.add_space(12.0);
            inner.spacing_mut().item_spacing.y = 0.0;
            below(inner);
        }
    });
    result.expect("the control ran")
}

/// The flat frame every card shares, `compact` for a slim row. It is begun by hand: whether the
/// pointer is over the card is only known once it is laid out, and that decides its fill and
/// hairline. `body` gets the ui inside the frame and the width left there.
fn framed<R>(ui: &mut Ui, compact: bool, body: impl FnOnce(&mut Ui, f32) -> R) -> R {
    let margin = if compact {
        egui::Margin::symmetric(10, 3)
    } else {
        egui::Margin::symmetric(14, 12)
    };
    let frame = |hovered| crate::ui::kit::card_frame(hovered).inner_margin(margin);
    let width = ui.available_width();
    let mut prepared = frame(false).begin(ui);
    // The margins, and the hairline's one point either side.
    let inner_width = width - margin.sum().x - 2.0;
    prepared.content_ui.set_width(inner_width);
    let result = body(&mut prepared.content_ui, inner_width);
    let reach = if compact { 4.0 } else { 12.0 };
    let hovered = ui.rect_contains_pointer(prepared.content_ui.min_rect().expand(reach));
    prepared.frame = frame(hovered);
    prepared.end(ui);
    result
}

/// A card's hint: small, secondary and wrapping.
fn hint_label(hint: &str) -> egui::Label {
    egui::Label::new(crate::ui::kit::text(
        hint,
        10.5,
        crate::ui::kit::REGULAR,
        theme::text_secondary(),
    ))
    .wrap()
}

/// A card with several controls of its own (the inputs of one `inline` row): the frame and, in the
/// full look, the badge are the card's. `body` gets the width it may fill and wraps within it.
/// The `hint` is written under the controls or, `compact`, shown as a tooltip over an info icon.
pub fn group<R>(
    ui: &mut Ui,
    compact: bool,
    icon: Icon,
    hint: Option<&str>,
    body: impl FnOnce(&mut Ui, f32) -> R,
) -> R {
    framed(ui, compact, |inner, inner_width| {
        if compact {
            let info = hint.map(|hint| (hint, INFO_SIZE + INFO_GAP));
            let room = inner_width - info.map_or(0.0, |(_, taken)| taken);
            inner
                .horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = INFO_GAP;
                    let result = ui.vertical(|ui| body(ui, room)).inner;
                    if let Some((hint, _)) = info {
                        // Level with the first line of controls.
                        ui.vertical(|ui| {
                            ui.add_space((COMPACT_ROW_HEIGHT - INFO_SIZE) / 2.0);
                            info_icon(ui, hint, []);
                        });
                    }
                    result
                })
                .inner
        } else {
            let room = inner_width - BADGE_AND_GAP;
            inner
                .horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    let (badge, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
                    crate::ui::kit::paint_card_badge(ui, badge, icon);
                    ui.vertical(|ui| {
                        ui.set_max_width(room);
                        ui.spacing_mut().item_spacing.y = 3.0;
                        let result = body(ui, room);
                        if let Some(hint) = hint {
                            ui.add(hint_label(hint));
                        }
                        result
                    })
                    .inner
                })
                .inner
        }
    })
}

/// The info icon that marks a compact title with a hint. The hint shows on hovering it and each
/// of the `words` it belongs to.
fn info_icon(ui: &mut Ui, hint: &str, words: impl IntoIterator<Item = egui::Response>) {
    let (rect, info) = ui.allocate_exact_size(Vec2::splat(INFO_SIZE), Sense::hover());
    icons::paint(
        ui.painter(),
        rect,
        Icon::InfoCircle,
        theme::text_secondary(),
    );
    let info = crate::ui::accessibility::label_as(info, Role::Label, hint);
    for part in std::iter::once(info).chain(words) {
        part.on_hover_text(hint).on_disabled_hover_text(hint);
    }
}

/// The height of a [`sub_row`] with no hint, and of its text and control with one.
const SUB_ROW_HEIGHT: f32 = 40.0;
const SUB_ROW_TEXT_HEIGHT: f32 = 30.0;
/// A card's badge and the gap after it: where its words start.
const BADGE_AND_GAP: f32 = 30.0 + 14.0;

/// A row under a card's text, for [`card_below`]: a hairline across, the words where the card's
/// own start and the control at the right edge under the card's.
pub fn sub_row(ui: &mut Ui, title: &str, hint: Option<&str>, control: impl FnOnce(&mut Ui)) {
    crate::ui::kit::divider(ui);
    let height = match hint {
        Some(_) => {
            ui.add_space(10.0);
            SUB_ROW_TEXT_HEIGHT
        }
        None => SUB_ROW_HEIGHT,
    };
    let row = vec2(ui.available_width(), height);
    ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
        // Under the card's title and hint, not under its badge.
        ui.add_space(BADGE_AND_GAP);
        let title =
            crate::ui::kit::text(title, 11.5, crate::ui::kit::REGULAR, theme::text_primary());
        match hint {
            Some(hint) => {
                ui.vertical(|ui| {
                    ui.set_max_width(row.x - BADGE_AND_GAP - CONTROL_RESERVE);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(title);
                    ui.add(
                        egui::Label::new(crate::ui::kit::text(
                            hint,
                            10.5,
                            crate::ui::kit::REGULAR,
                            theme::text_secondary(),
                        ))
                        .wrap(),
                    );
                });
            }
            None => {
                ui.label(title);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
}

/// The least height of a [`compact`] row: a switch or a field fits it.
const COMPACT_ROW_HEIGHT: f32 = 26.0;
/// The side of the info icon after a compact row's title, and the space before it.
const INFO_SIZE: f32 = 13.0;
const INFO_GAP: f32 = 5.0;

/// [`card`] as one slim row: no icon, and the hint is not written but shown as a tooltip over the
/// title and over the info icon that marks a title with one.
pub fn compact<R>(
    ui: &mut Ui,
    title: &str,
    hint: Option<&str>,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    framed(ui, true, |inner, inner_width| {
        let row = vec2(inner_width, COMPACT_ROW_HEIGHT);
        inner
            .allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let words = vec2(inner_width - CONTROL_RESERVE - 12.0, COMPACT_ROW_HEIGHT);
                ui.allocate_ui_with_layout(words, Layout::left_to_right(Align::Center), |ui| {
                    ui.set_min_width(words.x);
                    ui.spacing_mut().item_spacing.x = INFO_GAP;
                    // The title takes only what it needs, so the icon sits right after it.
                    let room = vec2(words.x - INFO_SIZE - INFO_GAP, COMPACT_ROW_HEIGHT);
                    let label = ui
                        .allocate_ui_with_layout(room, Layout::left_to_right(Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(crate::ui::kit::text(
                                    title,
                                    12.0,
                                    crate::ui::kit::REGULAR,
                                    theme::text_primary(),
                                ))
                                .wrap(),
                            )
                        })
                        .inner;
                    if let Some(hint) = hint {
                        info_icon(ui, hint, [label]);
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), control)
                    .inner
            })
            .inner
    })
}

/// A macOS-style switch: a 36×20 capsule with a sliding knob. Returns whether it was toggled.
pub fn switch(ui: &mut Ui, on: &mut bool) -> bool {
    switch_enabled(ui, on, true)
}

pub fn switch_enabled(ui: &mut Ui, on: &mut bool, enabled: bool) -> bool {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(vec2(36.0, 20.0), sense);
    let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.12);
    crate::ui::kit::paint_switch(ui.painter(), rect, t, !enabled);
    let clicked = enabled && response.on_hover_cursor(CursorIcon::PointingHand).clicked();
    if clicked {
        *on = !*on;
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A description is not written on a compact row, and shows over its icon, greyed out or not.
    #[test]
    fn a_compact_rows_description_shows_over_its_icon() {
        const HINT: &str = "Bars in the average";
        for enabled in [true, false] {
            let ctx = egui::Context::default();
            crate::ui::theme::install_offscreen(&ctx);
            let mut icon = None;
            let mut written = Vec::new();
            for frame in 0..8 {
                // Moved there once: a tooltip waits for the pointer to come to rest.
                let events = icon
                    .filter(|_| frame == 1)
                    .map(egui::Event::PointerMoved)
                    .into_iter()
                    .collect();
                let raw = egui::RawInput {
                    time: Some(f64::from(frame)),
                    events,
                    ..Default::default()
                };
                let mut title = egui::Rect::NOTHING;
                let mut output = ctx.run_ui(raw, |ui| {
                    ui.add_enabled_ui(enabled, |ui| {
                        let top = ui.cursor().min;
                        compact(ui, "Length", Some(HINT), |_| {});
                        title = egui::Rect::from_min_size(top, vec2(10.0, ui.min_rect().height()));
                    });
                });
                output.textures_delta.clear();
                written = output
                    .shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        egui::Shape::Text(text) => Some((text.galley.text().to_owned(), text.pos)),
                        _ => None,
                    })
                    .collect();
                if icon.is_none() {
                    let (_, at) = written
                        .iter()
                        .find(|(words, _)| words == "Length")
                        .expect("the title");
                    // The icon follows the title, on the row's middle line.
                    let width = ctx.fonts_mut(|fonts| {
                        fonts
                            .layout_no_wrap(
                                "Length".to_owned(),
                                egui::FontId::proportional(12.0),
                                egui::Color32::WHITE,
                            )
                            .size()
                            .x
                    });
                    icon = Some(egui::pos2(
                        at.x + width + INFO_GAP + INFO_SIZE / 2.0,
                        title.center().y,
                    ));
                    assert!(!written.iter().any(|(words, _)| words == HINT));
                }
            }
            assert!(
                written.iter().any(|(words, _)| words == HINT),
                "enabled {enabled}: {written:?}"
            );
        }
    }

    #[test]
    fn a_card_runs_its_control_and_the_switch_toggles() {
        let ctx = egui::Context::default();
        let mut on = false;
        let mut ran = false;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            section_title(ui, "Indicators", Some("Add context."));
            card(
                ui,
                Icon::Hash,
                "Volume",
                Some("Turnover per candle."),
                |ui| {
                    ran = true;
                    switch(ui, &mut on);
                },
            );
        });
        output.textures_delta.clear();
        assert!(ran && !on, "drawn, and not toggled without a click");
    }

    /// Runs one card of `card_width` points whose control is `control_width` wide and reserves
    /// `reserve`, and says where the control and the whole card ended up.
    fn laid_out(card_width: f32, control_width: f32, reserve: f32) -> (egui::Rect, egui::Rect) {
        let ctx = egui::Context::default();
        crate::ui::theme::install_offscreen(&ctx);
        let mut control = egui::Rect::NOTHING;
        let mut whole = egui::Rect::NOTHING;
        for _ in 0..2 {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        vec2(card_width, 600.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    card_reserving(
                        ui,
                        Icon::Hash,
                        "Font",
                        Some("Built in: JetBrains Mono. Or any monospaced font installed on this Mac."),
                        reserve,
                        |ui| {
                            control = ui.allocate_exact_size(vec2(control_width, 24.0), Sense::hover()).0;
                        },
                    );
                    whole = ui.min_rect();
                },
            );
            output.textures_delta.clear();
        }
        (control, whole)
    }

    #[test]
    fn a_control_beside_the_words_leaves_them_their_room() {
        let (control, whole) = laid_out(600.0, 190.0, 224.0);
        assert!(control.right() <= whole.right(), "{control:?} {whole:?}");
        // The words are to the left of it: the badge is 30 points and the words start after it.
        assert!(control.left() > 30.0 + 14.0 + 120.0, "{control:?}");
        assert!(whole.height() < 90.0, "one row: {whole:?}");
    }

    #[test]
    fn a_control_too_wide_to_sit_beside_the_words_goes_under_them() {
        // Room for the badge and 120 points of words, but not a 220-point control as well.
        let (control, whole) = laid_out(300.0, 190.0, 224.0);
        assert!(
            control.right() <= whole.right(),
            "inside the card: {control:?} {whole:?}"
        );
        assert!(control.left() >= 0.0);
        assert!(
            control.top() > 50.0,
            "under the words, not over them: {control:?}"
        );
        // ...and the card is no taller than its two rows, instead of claiming the screen.
        assert!(whole.height() < 150.0, "{whole:?}");
        // The narrowest Settings page (a 520-point window less its 200-point sidebar).
        let (control, whole) = laid_out(272.0, 130.0, 164.0);
        assert!(
            control.right() <= whole.right() && whole.height() < 150.0,
            "{control:?} {whole:?}"
        );
    }

    /// A language chosen after a key was saved reaches the line that said so; words written at the
    /// event stay as they were.
    #[test]
    fn a_saved_line_is_written_in_the_language_of_the_moment_it_is_drawn() {
        use crate::i18n::{Locale, with_locale};
        let saved = StatusMessage::saved_securely();
        let said = StatusMessage::ok("Keys removed.");
        let english = saved.text().into_owned();
        assert_eq!(english, crate::platform::saved_securely());

        with_locale(Locale::PSEUDO, || {
            assert_ne!(saved.text(), english, "kept the language it was saved in");
            assert!(saved.text().starts_with('['), "not put through tr!");
            assert_eq!(said.text(), "Keys removed.");
        });
        assert_eq!(saved.text(), english);
        assert!(!saved.is_error);
    }

    #[test]
    fn statuses_are_equal_when_they_read_the_same() {
        assert_eq!(
            StatusMessage::saved_securely(),
            StatusMessage::ok(crate::platform::saved_securely())
        );
        assert_ne!(StatusMessage::ok("a"), StatusMessage::error("a"));
        assert_ne!(StatusMessage::ok("a"), StatusMessage::ok("b"));
    }
}

/// What a status line says. Words a person's action produced are written once (`Said`). A line that
/// always says the same thing in the language in use is kept as how to write it (`Written`) and
/// written when it is drawn, so a language chosen after the save reaches it: a `String` made at the
/// save would keep the language of that moment.
#[derive(Clone)]
pub enum Words {
    Said(String),
    Written(Arc<dyn Fn() -> String + Send + Sync>),
}

impl Words {
    /// The words as they read now.
    fn now(&self) -> Cow<'_, str> {
        match self {
            Self::Said(text) => Cow::Borrowed(text),
            Self::Written(write) => Cow::Owned(write()),
        }
    }
}

impl From<String> for Words {
    fn from(text: String) -> Self {
        Self::Said(text)
    }
}

impl From<&str> for Words {
    fn from(text: &str) -> Self {
        Self::Said(text.to_owned())
    }
}

/// Two are equal when they read the same now, however they were made.
impl PartialEq for Words {
    fn eq(&self, other: &Self) -> bool {
        self.now() == other.now()
    }
}

impl std::fmt::Debug for Words {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.now())
    }
}

/// A status line's words and whether they report a failure.
#[derive(Clone, Debug, PartialEq)]
pub struct StatusMessage {
    /// What the status says; for a provider's failure, its headline.
    words: Words,
    pub is_error: bool,
    /// A provider's failure with more to say than its headline (detail, request id).
    pub report: Option<ErrorReport>,
}

impl StatusMessage {
    pub(crate) fn ok(text: impl Into<Words>) -> Self {
        Self {
            words: text.into(),
            is_error: false,
            report: None,
        }
    }

    pub(crate) fn error(text: impl Into<Words>) -> Self {
        Self {
            words: text.into(),
            is_error: true,
            report: None,
        }
    }

    /// "Saved securely in Keychain." in the words of the language in use when it is drawn.
    pub(crate) fn saved_securely() -> Self {
        Self::ok(Words::Written(Arc::new(|| {
            crate::platform::saved_securely().to_owned()
        })))
    }

    /// "Saved", in the language in use when it is drawn.
    pub(crate) fn saved() -> Self {
        Self::ok(Words::Written(Arc::new(|| {
            crate::i18n::tr!("Saved").to_owned()
        })))
    }

    /// "Removed", in the language in use when it is drawn.
    pub(crate) fn removed() -> Self {
        Self::ok(Words::Written(Arc::new(|| {
            crate::i18n::tr!("Removed").to_owned()
        })))
    }

    /// A provider's failure: the headline is the text, the rest is kept for a card.
    pub(crate) fn failure(report: ErrorReport) -> Self {
        Self {
            words: report.headline.clone().into(),
            is_error: true,
            report: report.has_more().then_some(report),
        }
    }

    /// What the status says now.
    pub fn text(&self) -> Cow<'_, str> {
        self.words.now()
    }
}
