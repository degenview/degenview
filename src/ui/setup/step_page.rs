//! A step's page: the picture and name of what it sets up, what it costs, why it is asked, what it
//! gives, and then the Settings page's own form, so a key typed here is the key Settings shows.
//! The TradingView step is the import's welcome instead: its moving picture is the page's header,
//! and this draws the rest.

use super::{SetupAction, SetupView, words};
use crate::i18n::{tr, tr_c};
use crate::model::setup::StepKey;
use crate::ui::icons::{self, Icon};
use crate::ui::kit::{self, REGULAR, SEMIBOLD, Tone, size};
use crate::ui::settings::forms::{FormAction, KeyForms};
use crate::ui::settings::window::{card, section};
use crate::ui::settings::{ai, api_keys, art, sec_edgar, sync};
use crate::ui::theme;
use crate::ui::tradingview::welcome;
use eframe::egui::{self, Rect, Sense, Ui, Vec2, vec2};

/// The picture's card starts this far left of its box so it lines up with the body's left edge.
const PICTURE_LEAD: f32 = 16.0;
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
    if let Some(page) = words::section(step) {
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
    form(ui, step, view, forms, actions);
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

/// The Settings page's own form for the step: its pieces, drawn from the same forms.
fn form(
    ui: &mut Ui,
    step: StepKey,
    view: &SetupView,
    forms: &mut KeyForms,
    actions: &mut Vec<SetupAction>,
) {
    if let Some(page) = words::key_page(step) {
        api_keys::credentials(ui, &mut forms.api_keys, page);
        api_keys::how_to(ui, page);
        return;
    }
    match step {
        StepKey::SecEdgar => {
            if let Some(contact) =
                sec_edgar::contact_section(ui, &mut forms.sec_edgar, &view.inputs.sec_contact)
            {
                actions.push(SetupAction::Form(FormAction::SetSecContact(contact)));
            }
        }
        StepKey::Ai => {
            let mut asked = Vec::new();
            ai::setup(
                ui,
                &mut forms.ai,
                &ai::AiSettingsInput {
                    prefs: &view.inputs.ai_prefs,
                },
                &mut asked,
            );
            actions.extend(
                asked
                    .into_iter()
                    .map(|action| SetupAction::Form(FormAction::Ai(action))),
            );
        }
        StepKey::Sync => {
            sync::setup(ui, view.sync, view.sync_view, view.now_ms);
        }
        _ => {}
    }
}

/// The TradingView step's page under its picture: what the import is, what was found, and what it
/// promises. `found` is `None` while the app's data is still being read.
pub fn tradingview(ui: &mut Ui, found: Option<&crate::model::tradingview::library::Contents>) {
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
        if found.is_some() {
            words::why(StepKey::TradingView)
        } else {
            tr!("Reading TradingView\u{2019}s data\u{2026}")
        },
        size::BODY,
        REGULAR,
        theme::text_secondary(),
    );
    ui.add_space(18.0);
    match found {
        Some(found) => welcome::found_cards(ui, found),
        None => welcome::waiting(ui),
    }
    ui.add_space(18.0);
    kit::promises(
        ui,
        &[
            (Icon::Eye, tr!("Preview first")),
            (Icon::Shield, tr!("TradingView unchanged")),
            (Icon::CheckCircle, tr!("Nothing replaced")),
        ],
    );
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
