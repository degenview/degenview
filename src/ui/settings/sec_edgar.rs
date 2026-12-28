//! Settings ▸ Market Data ▸ SEC EDGAR: the contact address the SEC requires of automated requests. It is the
//! user's own, saved as typed, and sent to sec.gov only. Without one nothing is asked of the SEC.

use crate::i18n::tr;
use crate::ui::kit::{Autosave, Tone, field};
use crate::ui::settings::card::StatusMessage;
use crate::ui::settings::window::{card, section, status_message};
use crate::ui::{kit, theme};
use eframe::egui;

#[derive(Default)]
pub struct SecEdgarState {
    loaded: bool,
    /// The saved address the draft was last read from; read again when it changes under it.
    seen: String,
    draft: String,
    autosave: Autosave,
    /// Why the last save failed, if it did.
    pub status: Option<StatusMessage>,
}

impl SecEdgarState {
    fn load(&mut self, saved: &str) {
        if !self.loaded || self.seen != saved {
            self.loaded = true;
            saved.clone_into(&mut self.seen);
            saved.clone_into(&mut self.draft);
        }
    }

    /// Why the draft is not saved, if it is not. An empty field removes the address.
    pub fn problem(&self) -> Option<&'static str> {
        let draft = self.draft.trim();
        (!draft.is_empty() && !degenview_fundamentals::is_contact(draft))
            .then(|| tr!("Enter an email address, such as name@example.com."))
    }

    /// The address to save, or `None` while the draft cannot be saved.
    pub fn save(&mut self) -> Option<String> {
        if self.problem().is_some() {
            return None;
        }
        let draft = self.draft.trim().to_owned();
        draft.clone_into(&mut self.seen);
        Some(draft)
    }
}

/// Whether an address is saved.
pub fn badge(saved: &str) -> (&'static str, Tone) {
    if saved.is_empty() {
        (tr!("Not configured"), Tone::Neutral)
    } else {
        (tr!("Address saved"), Tone::Good)
    }
}

pub fn body(ui: &mut egui::Ui, state: &mut SecEdgarState, saved: &str) -> Option<String> {
    let contact = contact_section(ui, state, saved);
    about_line(ui);
    contact
}

/// The contact address field, with why it is not saved or what saving said under it. Returns the
/// address to save once typing has paused (empty to remove it).
pub(in crate::ui) fn contact_section(
    ui: &mut egui::Ui,
    state: &mut SecEdgarState,
    saved: &str,
) -> Option<String> {
    state.load(saved);
    section(ui, tr!("Your contact address"), None, |ui| {
        card(ui, |ui| {
            let edit = ui
                .vertical(|ui| {
                    field(
                        ui,
                        "sec-contact",
                        tr!("Email"),
                        Some(tr!(
                            "DegenView sends this to sec.gov with each request, and nowhere else."
                        )),
                        "name@example.com",
                        &mut state.draft,
                        false,
                    )
                })
                .inner;
            state.autosave.watch(&edit, false);
        });
    });
    ui.add_space(12.0);
    if let Some(problem) = state.problem() {
        status_message(ui, problem, true);
        ui.add_space(8.0);
    } else if let Some(status) = &state.status {
        status_message(ui, &status.text(), status.is_error);
        ui.add_space(8.0);
    }
    if state.autosave.due(ui.ctx()) {
        return state.save();
    }
    None
}

/// Where earnings dates and filings come from, and that no account is needed.
pub(in crate::ui) fn about_line(ui: &mut egui::Ui) {
    ui.add(
        egui::Label::new(kit::text(
            tr!(
                "Earnings dates and company filings come from the SEC's public EDGAR system. No account or key is needed, and the SEC doesn't check the address, so a made-up one works too."
            ),
            kit::size::CALLOUT,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_address_or_nothing_is_saved() {
        let mut state = SecEdgarState::default();
        state.load("");
        state.draft = "jane".into();
        assert!(state.problem().is_some());
        assert_eq!(state.save(), None);
        state.draft = " jane@example.com ".into();
        assert_eq!(state.save().as_deref(), Some("jane@example.com"));
        state.draft.clear();
        assert_eq!(state.save().as_deref(), Some(""));
    }

    #[test]
    fn a_change_saved_elsewhere_reaches_the_field() {
        let mut state = SecEdgarState::default();
        state.load("a@example.com");
        state.draft = "typing".into();
        state.load("a@example.com");
        assert_eq!(state.draft, "typing", "typing is not overwritten");
        state.load("b@example.com");
        assert_eq!(state.draft, "b@example.com");
    }
}

#[cfg(test)]
mod gallery {
    use super::*;
    use crate::ui::render_tests::{Screen, gallery_dir};
    use crate::ui::settings::window::{SIDEBAR_WIDTH, SettingsSection, WINDOW_SIZE, page_shell};
    use crate::ui::theme::{AppTheme, apply};

    /// The page in both themes; with `DEGENVIEW_GALLERY_DIR` set it is written out to look at.
    #[test]
    fn the_page_draws_in_both_themes() {
        let _theme = crate::ui::theme::RestoreDefaultTheme;
        for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(WINDOW_SIZE - egui::Vec2::new(SIDEBAR_WIDTH, 0.0));
            apply(&screen.ctx, app_theme);
            let mut state = SecEdgarState::default();
            let mut draw = |screen: &mut Screen| {
                screen.run(Vec::new(), |ui| {
                    let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
                    page_shell(
                        &mut page,
                        SettingsSection::MarketData,
                        "Load earnings dates and company filings from the SEC.",
                        |ui| {
                            assert_eq!(body(ui, &mut state, "name@example.com"), None);
                        },
                    );
                })
            };
            let mut last = draw(&mut screen);
            for _ in 0..2 {
                last = draw(&mut screen);
            }
            assert!(Screen::truncated_text(&last).is_empty());
            if gallery_dir().is_some() {
                screen.save(&format!("settings-sec-{name}"), last);
            }
        }
    }
}
