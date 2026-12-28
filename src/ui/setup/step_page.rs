//! A step's page: the logo and name of what it sets up, what it costs, why it is asked, what it
//! gives, how to get the key, and then the Settings page's own form, so a key typed here is the key
//! Settings shows. The how-to comes first so the person reads where the key comes from before
//! being asked for it; Settings keeps its form first.
//! The TradingView step is the import's welcome instead: its moving picture is the page's header,
//! and this draws the rest. It shows no counts: nothing of TradingView's data is read before the
//! person chooses to import.

use super::{SetupAction, SetupView, words};
use crate::i18n::{tr, tr_c};
use crate::model::setup::StepKey;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, REGULAR, SEMIBOLD, Tone, size};
use crate::ui::settings::forms::{FormAction, KeyForms};
use crate::ui::settings::window::{card, section};
use crate::ui::settings::{api_keys, art, sec_edgar, sync};
use crate::ui::theme;
use eframe::egui::{self, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, vec2};

/// The Settings picture's card starts this far left of its box so it lines up with the body's left
/// edge.
const PICTURE_LEAD: f32 = 16.0;
/// A provider's logo tile, the mark in it, and the tile's corners.
const TILE: f32 = 56.0;
const TILE_MARK: f32 = 30.0;
const TILE_RADIUS: f32 = 14.0;
/// Between the header and the chips, the chips and the reason, the reason and what follows.
const AFTER_HEADER: f32 = 14.0;
const AFTER_CHIPS: f32 = 14.0;
/// A Settings `section` ends with 18 points of its own, which is what lies between it and the
/// next block, so the reason takes the same before the first one and nothing is added after it.
const AFTER_REASON: f32 = 18.0;
/// Between two chips, and between two rows of them.
const CHIP_GAP: f32 = 6.0;
const BENEFIT_ICON: f32 = 14.0;
const BENEFIT_GAP: f32 = 10.0;
/// The icon of a kind the import brings over, the gap after it, and between two kinds.
const KIND_ICON: f32 = 18.0;
const KIND_ICON_GAP: f32 = 12.0;
const KIND_GAP: f32 = 12.0;

/// The page of a step that is a setting. `done` is whether it is set up now.
pub fn show(
    ui: &mut Ui,
    step: StepKey,
    view: &SetupView,
    forms: &mut KeyForms,
    actions: &mut Vec<SetupAction>,
) {
    ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
    let done = view.done.contains(&step);
    if let Some(mark) = words::mark(step) {
        kit::sheet::header_picture(
            ui,
            Vec2::splat(TILE),
            0.0,
            words::title(step),
            words::subtitle(step),
            |ui, rect| logo_tile(ui, rect, mark),
        );
    } else if let Some(page) = words::section(step) {
        kit::sheet::header_picture(
            ui,
            art::SIZE,
            PICTURE_LEAD,
            words::title(step),
            words::subtitle(step),
            |ui, rect| art::paint(ui, rect, page),
        );
    }
    ui.add_space(AFTER_HEADER);
    chips(ui, step, done);
    ui.add_space(AFTER_CHIPS);
    ui.add(
        egui::Label::new(kit::text(
            words::why(step),
            size::BODY,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
    ui.add_space(AFTER_REASON);
    benefits(ui, step);
    if let Some(page) = words::key_page(step) {
        api_keys::how_to(ui, page);
    }
    form(ui, step, view, forms, actions);
}

/// A provider's logo: its line mark, large, bare, in a rounded square with a faint fill and a
/// hairline. The mark keeps the neutral text colour like every icon; the tile is the only frame.
fn logo_tile(ui: &Ui, rect: Rect, mark: Icon) {
    let painter = ui.painter();
    painter.rect_filled(rect, TILE_RADIUS, theme::card_fill(false));
    painter.rect_stroke(
        rect,
        TILE_RADIUS,
        Stroke::new(1.0, theme::card_border(false)),
        StrokeKind::Inside,
    );
    icons::paint(
        painter,
        Rect::from_center_size(rect.center(), Vec2::splat(TILE_MARK)),
        mark,
        theme::text_primary(),
    );
}

/// What it costs, as neutral chips, and a green "Set up" once it is.
fn chips(ui: &mut Ui, step: StepKey, done: bool) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(CHIP_GAP, CHIP_GAP);
        for chip in words::chips(step) {
            kit::status_badge(ui, chip, Tone::Neutral);
        }
        if done {
            kit::status_badge(ui, tr_c!("setup status", "Set up"), Tone::Good);
        }
    });
}

fn benefits(ui: &mut Ui, step: StepKey) {
    section(ui, tr!("What you get"), None, |ui| {
        card(ui, |ui| {
            for benefit in words::benefits(step) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = BENEFIT_GAP;
                    // The icon sits on the first line of the text, whatever it comes to.
                    let line = ui.text_style_height(&egui::TextStyle::Body).max(17.0);
                    let (mark, _) =
                        ui.allocate_exact_size(vec2(BENEFIT_ICON, line), Sense::hover());
                    icons::paint(
                        ui.painter(),
                        Rect::from_center_size(mark.center(), Vec2::splat(BENEFIT_ICON)),
                        Icon::CheckCircle,
                        theme::text_secondary(),
                    );
                    ui.add(
                        egui::Label::new(kit::text(
                            benefit,
                            size::BODY,
                            REGULAR,
                            theme::text_primary(),
                        ))
                        .wrap(),
                    );
                });
            }
        });
    });
}

/// The Settings page's own form for the step: its pieces, drawn from the same forms. The key
/// pages' how-to comes before it (`show`).
fn form(
    ui: &mut Ui,
    step: StepKey,
    view: &SetupView,
    forms: &mut KeyForms,
    actions: &mut Vec<SetupAction>,
) {
    if let Some(page) = words::key_page(step) {
        api_keys::credentials(ui, &mut forms.api_keys, page);
        return;
    }
    match step {
        StepKey::DxFeed => {
            if let Some(save) = crate::ui::settings::dxfeed::body(
                ui,
                &mut forms.dxfeed,
                &view.inputs.dxfeed,
                view.inputs.dxfeed_sign_in,
            ) {
                actions.push(SetupAction::Form(FormAction::SetDxFeed(save)));
            }
        }
        StepKey::MetaTrader => {
            if let Some(enabled) =
                crate::ui::settings::metatrader::enable(ui, view.inputs.metatrader.enabled)
            {
                actions.push(SetupAction::Form(FormAction::SetMetaTrader(enabled)));
            }
            if view.inputs.metatrader.enabled && !cfg!(windows) {
                ui.add_space(12.0);
                if let Some(key) = crate::ui::settings::metatrader::key(ui, &view.inputs.metatrader)
                {
                    actions.push(SetupAction::Form(FormAction::SetMetaTraderKey(key)));
                }
            }
        }
        StepKey::SecEdgar => {
            if let Some(contact) =
                sec_edgar::contact_section(ui, &mut forms.sec_edgar, &view.inputs.sec_contact)
            {
                actions.push(SetupAction::Form(FormAction::SetSecContact(contact)));
            }
        }
        StepKey::Sync => {
            sync::setup(ui, view.sync, view.sync_view, view.now_ms);
        }
        _ => {}
    }
}

/// The TradingView step's page under its picture: what the import is, what comes over, and what it
/// promises. Nothing of TradingView's data has been read yet, so it says what the import covers
/// in general, never what was found: the data is read after the person chooses to import.
pub fn tradingview(ui: &mut Ui) {
    ui.spacing_mut().item_spacing = vec2(8.0, 0.0);
    centered(
        ui,
        tr!("Bring your TradingView setup with you"),
        size::TITLE2 + 4.0,
        SEMIBOLD,
        theme::text_primary(),
    );
    ui.add_space(6.0);
    centered(
        ui,
        words::why(StepKey::TradingView),
        size::BODY,
        REGULAR,
        theme::text_secondary(),
    );
    ui.add_space(18.0);
    card(ui, |ui| {
        let rows = words::import_kinds();
        for (index, (icon, title, detail)) in rows.into_iter().enumerate() {
            if index > 0 {
                ui.add_space(KIND_GAP);
            }
            kind_row(ui, icon, title, detail);
        }
    });
    ui.add_space(14.0);
    centered(
        ui,
        words::import_reads_on_choice(),
        size::CAPTION,
        REGULAR,
        theme::text_tertiary(),
    );
    ui.add_space(14.0);
    kit::promises(
        ui,
        &[
            (Icon::Eye, tr!("Preview first")),
            (Icon::Shield, tr!("TradingView unchanged")),
            (Icon::CheckCircle, tr!("Nothing replaced")),
        ],
    );
}

/// One kind the import brings over: a bare icon, its name and a line on what it holds.
fn kind_row(ui: &mut Ui, icon: Icon, title: &str, detail: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = KIND_ICON_GAP;
        let (mark, _) = ui.allocate_exact_size(vec2(KIND_ICON, KIND_ICON + 2.0), Sense::hover());
        icons::paint(
            ui.painter(),
            Rect::from_center_size(mark.center(), Vec2::splat(KIND_ICON)),
            icon,
            theme::text_secondary(),
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(
                egui::Label::new(kit::text(
                    title,
                    size::BODY,
                    SEMIBOLD,
                    theme::text_primary(),
                ))
                .wrap(),
            );
            ui.add(
                egui::Label::new(kit::text(
                    detail,
                    size::CAPTION,
                    REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
        });
    });
}

/// Wrapped text centred in the page.
pub(super) fn centered(ui: &mut Ui, text: &str, size: f32, weight: f32, color: egui::Color32) {
    ui.vertical_centered(|ui| {
        ui.add(
            egui::Label::new(kit::text(text, size, weight, color))
                .wrap()
                .halign(egui::Align::Center),
        );
    });
}
