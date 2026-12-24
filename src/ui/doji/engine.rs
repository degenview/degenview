//! The engine under the chat's title: who answers, and the menu that changes it.

use crate::host::doji::DojiHost;
use crate::i18n::tr;
use crate::model::doji::Source;
use crate::ui::icons::{self, Icon};
use crate::ui::{kit, theme};
use eframe::egui::{self, Color32, Sense, Ui, vec2};

/// The room the chevron takes after the words.
const CHEVRON: f32 = 14.0;

/// The rows of the model menu: Claude Code's alias for it and its name.
pub(crate) fn claude_models() -> [(&'static str, &'static str); 4] {
    [
        ("", tr!("Default model")),
        ("sonnet", tr!("Sonnet")),
        ("opus", tr!("Opus")),
        ("haiku", tr!("Haiku")),
    ]
}

/// Who answers, in words: the provider and model of Settings ▸ AI, or Claude Code and the model
/// picked for it (nothing after it while Claude Code chooses).
fn label(host: &DojiHost) -> String {
    if host.source() != Source::ClaudeCode {
        return host.engine_label();
    }
    let alias = host.claude_model();
    match claude_models()
        .into_iter()
        .find(|(known, _)| !known.is_empty() && *known == alias)
    {
        Some((_, name)) => format!("{} \u{00B7} {}", tr!("Claude Code"), name),
        None if alias.is_empty() => tr!("Claude Code").to_owned(),
        None => format!("{} \u{00B7} {}", tr!("Claude Code"), alias),
    }
}

/// The engine as a line under the title, and a menu: a chevron follows it, it lights up under the
/// pointer, and it opens the source (where Claude Code can be chosen), then Claude Code's models,
/// or with an API key the way to Settings, where its model is picked. True when the user asked for
/// Settings.
pub(super) fn picker(ui: &mut Ui, host: &mut DojiHost) -> bool {
    let words = label(host);
    if words.is_empty() {
        return false;
    }
    let live = !host.is_running();
    let galley = kit::galley(
        ui,
        &words,
        kit::size::CAPTION,
        kit::REGULAR,
        Color32::PLACEHOLDER,
        f32::INFINITY,
    );
    let width = (galley.size().x + CHEVRON).min(ui.available_width());
    let sense = if live { Sense::click() } else { Sense::hover() };
    // Laid out as the text alone, so the header centres what is read; the pill and the place to
    // click reach past it.
    let (rect, _) = ui.allocate_exact_size(vec2(width, galley.size().y), Sense::hover());
    let pill = rect.expand2(vec2(6.0, 3.0));
    let response = ui.interact(pill, ui.scope_id().with("doji-engine"), sense);
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    let lit = live && (response.hovered() || open);
    if lit {
        // The pill reaches past the text so the text keeps the title's left edge.
        ui.painter().rect_filled(pill, 6.0, theme::ink(10));
    }
    let color = if lit {
        theme::text_secondary()
    } else {
        theme::text_tertiary()
    };
    let text_at = egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    ui.painter()
        .with_clip_rect(rect)
        .galley(text_at, galley.clone(), color);
    icons::paint(
        ui.painter(),
        egui::Rect::from_center_size(
            egui::pos2(
                (rect.left() + galley.size().x + 8.0).min(rect.right() - 4.0),
                rect.center().y + 0.5,
            ),
            vec2(9.0, 9.0),
        ),
        Icon::ChevronDown,
        color,
    );
    if !live {
        return false;
    }
    let response = response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(tr!("Where Doji's answers come from"));
    let claude_offered = host.has_claude();
    let sources = [
        (Source::Api, tr!("API key")),
        (Source::ClaudeCode, tr!("Claude Code")),
    ];
    let current = host.source();
    let claude = current == Source::ClaudeCode;
    let alias = host.claude_model();
    let settings = tr!("Change model in Settings\u{2026}");
    let mut rows: Vec<&str> = Vec::new();
    if claude_offered {
        rows.extend(sources.iter().map(|(_, label)| *label));
    }
    if claude {
        rows.extend(claude_models().iter().map(|(_, label)| *label));
    } else {
        rows.push(settings);
    }
    kit::fitted_menu(ui, &response, egui::RectAlign::BOTTOM_START, &rows, |ui| {
        if claude_offered {
            kit::menu_heading(ui, tr!("Answers from"));
            for (source, name) in sources {
                if kit::menu_item_marked(ui, Icon::Check, name, source == current) {
                    host.set_source(source);
                    ui.close();
                }
            }
        }
        if claude {
            kit::menu_separator(ui);
            kit::menu_heading(ui, tr!("Model"));
            for (known, name) in claude_models() {
                if kit::menu_item_marked(ui, Icon::Check, name, known == alias) {
                    host.set_claude_model(known);
                    ui.close();
                }
            }
            return false;
        }
        if claude_offered {
            kit::menu_separator(ui);
        }
        let open = kit::menu_item_marked(ui, Icon::Check, settings, false);
        if open {
            ui.close();
        }
        open
    })
    .unwrap_or(false)
}
