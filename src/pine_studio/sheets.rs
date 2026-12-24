//! The modal sheets: New Script, Rename, the delete confirmation and the error alert. Ported from
//! `ScriptNameSheet` and the `PineStudioView` dialogs.

use super::{PineStudio, PineStudioAction, Sheet, library::unsaved};
use crate::i18n::tr;
use crate::model::pine::script::{ScriptId, ScriptLanguage, ScriptType};
use crate::ui::alert::pine_editor::{self, PineAlertEditorOutcome, PineAlertEditorState};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::sheet;
use crate::ui::kit::{self, Confirm, ConfirmOutcome};
use crate::ui::theme;
use degenview_market_core::DataSource;
use eframe::egui::{self, Key};

/// Every Pine Studio sheet is this wide, as the layout sheets are.
const SHEET_WIDTH: f32 = 420.0;

impl PineStudio {
    pub(super) fn sheets_ui(&mut self, ctx: &egui::Context) {
        if self.error.is_some() {
            self.error_alert(ctx);
        } else if let Some(prompt) = self.exit_prompt.clone() {
            if let Some(choice) = unsaved::show(ctx, &prompt) {
                self.resolve_exit(&prompt, choice);
            }
        } else if self.ai.review.is_some() {
            self.ai_review_sheet(ctx);
        } else if let Some(sheet) = self.sheet.take() {
            self.sheet = match sheet {
                Sheet::New {
                    name,
                    language,
                    script_type,
                    error,
                    needs_focus,
                } => self.new_script_sheet(ctx, name, language, script_type, error, needs_focus),
                Sheet::Rename {
                    id,
                    name,
                    error,
                    needs_focus,
                } => self.rename_sheet(ctx, id, name, error, needs_focus),
                Sheet::ConfirmDelete { id, name } => self.delete_sheet(ctx, id, name),
                Sheet::Alert(sheet) => self.alert_sheet(ctx, sheet),
            };
        }
    }

    fn error_alert(&mut self, ctx: &egui::Context) {
        let message = self.error.clone().unwrap_or_default();
        let mut dismiss = false;
        sheet::show(
            ctx,
            egui::Id::unique("pine-studio-alert"),
            SHEET_WIDTH,
            |ui| {
                ui.add_space(24.0);
                sheet::inset(ui, |ui| {
                    sheet::header(ui, Icon::TriangleFill, "Pine Studio", &message, kit::ORANGE);
                    ui.add_space(22.0);
                });
                sheet::footer(ui, |ui| {
                    dismiss = kit::sheet_button(ui, tr!("OK"), true, true).clicked();
                });
            },
        );
        if dismiss || ctx.input(|i| i.key_pressed(Key::Enter) || i.key_pressed(Key::Escape)) {
            self.error = None;
        }
    }

    fn new_script_sheet(
        &mut self,
        ctx: &egui::Context,
        mut name: String,
        mut language: ScriptLanguage,
        mut script_type: ScriptType,
        error: Option<String>,
        mut needs_focus: bool,
    ) -> Option<Sheet> {
        // A failed create explains itself until the name is edited.
        let entered = name.clone();
        let problem = self.name_problem(&name, None).or_else(|| error.clone());
        let note = self.name_note(&name, None);
        let can_create = name_is_usable(&name, problem.as_deref());
        let language_cell = std::cell::Cell::new(language);
        let type_cell = std::cell::Cell::new(script_type);
        let event = name_sheet(
            ctx,
            &NameSheet {
                salt: "new",
                icon: Icon::AngleBrackets,
                title: tr!("New Script"),
                subtitle: tr!("Create a script file in your library."),
                action: tr!("Create"),
                language: Some(&language_cell),
                script_type: Some((&language_cell, &type_cell)),
            },
            &mut name,
            &mut needs_focus,
            NameLine::of(problem.as_deref(), note.as_deref()),
            can_create,
        );
        language = language_cell.get();
        script_type = type_cell.get();
        match event {
            NameEvent::Cancel => None,
            NameEvent::Submit => match self.create_script_with_type(&name, language, script_type) {
                Ok(()) => None,
                Err(message) => Some(Sheet::New {
                    name,
                    language,
                    script_type,
                    error: Some(message),
                    needs_focus: true,
                }),
            },
            NameEvent::Editing => Some(Sheet::New {
                error: error.filter(|_| name == entered),
                name,
                language,
                script_type,
                needs_focus,
            }),
        }
    }

    fn rename_sheet(
        &mut self,
        ctx: &egui::Context,
        id: ScriptId,
        mut name: String,
        error: Option<String>,
        mut needs_focus: bool,
    ) -> Option<Sheet> {
        let Some(current) = self.script_named(&id).map(|script| script.name.clone()) else {
            // Deleted in the Finder while the sheet was up.
            return None;
        };
        let entered = name.clone();
        let problem = self
            .name_problem(&name, Some(&id))
            .or_else(|| error.clone());
        let note = self.name_note(&name, Some(&id));
        let can_rename = name_is_usable(&name, problem.as_deref());
        let subtitle = tr!(
            "Choose a new name for \u{201c}{name}\u{201d}.",
            name = current
        );
        let event = name_sheet(
            ctx,
            &NameSheet {
                salt: "rename",
                icon: Icon::Pencil,
                title: tr!("Rename Script"),
                subtitle: &subtitle,
                action: tr!("Rename"),
                language: None,
                script_type: None,
            },
            &mut name,
            &mut needs_focus,
            NameLine::of(problem.as_deref(), note.as_deref()),
            can_rename,
        );
        match event {
            NameEvent::Cancel => None,
            NameEvent::Submit => match self.rename_script(&id, &name) {
                Ok(()) => None,
                Err(message) => Some(Sheet::Rename {
                    id,
                    name,
                    error: Some(message),
                    needs_focus: true,
                }),
            },
            NameEvent::Editing => Some(Sheet::Rename {
                error: error.filter(|_| name == entered),
                id,
                name,
                needs_focus,
            }),
        }
    }

    fn alert_sheet(
        &mut self,
        ctx: &egui::Context,
        mut state: Box<PineAlertEditorState>,
    ) -> Option<Sheet> {
        let endpoints = degenview_market_core::lock::lock(&self.shared).webhook_endpoints_cached();
        match pine_editor::show_sheet(ctx, &mut state, &endpoints) {
            Some(PineAlertEditorOutcome::Save(alert)) => {
                self.actions.push(PineStudioAction::SavePineAlert(alert));
                None
            }
            Some(PineAlertEditorOutcome::Cancel) => None,
            Some(PineAlertEditorOutcome::OpenWebhookSettings) => {
                self.actions.push(PineStudioAction::OpenWebhookSettings);
                Some(Sheet::Alert(state))
            }
            Some(PineAlertEditorOutcome::OpenMarketSettings(source)) => {
                self.open_market_settings(source);
                Some(Sheet::Alert(state))
            }
            None => Some(Sheet::Alert(state)),
        }
    }

    /// Asks for Settings on the page where `source`'s keys are set.
    pub(super) fn open_market_settings(&mut self, source: DataSource) {
        let action = match source {
            DataSource::Alpaca => Some(PineStudioAction::OpenAlpacaSettings),
            DataSource::Oanda => Some(PineStudioAction::OpenOandaSettings),
            DataSource::Tiingo => Some(PineStudioAction::OpenTiingoSettings),
            DataSource::Bitpanda => Some(PineStudioAction::OpenBitpandaSettings),
            DataSource::TwelveData => Some(PineStudioAction::OpenTwelveDataSettings),
            _ => None,
        };
        self.actions.extend(action);
    }

    fn delete_sheet(&mut self, ctx: &egui::Context, id: String, name: String) -> Option<Sheet> {
        let title = tr!("Delete \"{name}\"?", name = name);
        let result = kit::confirm(
            ctx,
            egui::Id::unique("pine-studio-delete"),
            &Confirm {
                icon: Icon::Trash,
                title: &title,
                message: tr!("The script file will be moved to the Trash."),
                destructive: tr!("Delete Script"),
            },
        );
        if result == Some(ConfirmOutcome::Confirmed) {
            self.delete_script(&id);
            return None;
        }
        if result == Some(ConfirmOutcome::Cancelled) {
            return None;
        }
        Some(Sheet::ConfirmDelete { id, name })
    }
}

/// What the sheet that asks for a script's name says.
struct NameSheet<'a> {
    /// Tells the sheets apart in egui's memory.
    salt: &'static str,
    icon: Icon,
    title: &'a str,
    subtitle: &'a str,
    /// The button that takes the name.
    action: &'a str,
    /// The language choice for a new script, when creating one.
    language: Option<&'a std::cell::Cell<ScriptLanguage>>,
    /// The MQL5 kind choice for a new script, when creating one.
    script_type: Option<(
        &'a std::cell::Cell<ScriptLanguage>,
        &'a std::cell::Cell<ScriptType>,
    )>,
}

/// What the line under the name field says.
enum NameLine<'a> {
    Empty,
    /// What is wrong with the name.
    Problem(&'a str),
    /// What the name will be saved as, when not as typed.
    Note(&'a str),
}

impl<'a> NameLine<'a> {
    fn of(problem: Option<&'a str>, note: Option<&'a str>) -> Self {
        match (problem, note) {
            (Some(problem), _) => Self::Problem(problem),
            (None, Some(note)) => Self::Note(note),
            (None, None) => Self::Empty,
        }
    }
}

enum NameEvent {
    Submit,
    Cancel,
    Editing,
}

/// Whether `name` can be given to a script: something is typed and nothing is wrong with it.
fn name_is_usable(name: &str, problem: Option<&str>) -> bool {
    !name.trim().is_empty()
        && problem.is_none()
        && crate::model::pine::script_name::portable(name).is_ok()
}

/// The name field sheet New Script and Rename share: the field, a line about the name, the action
/// and Cancel. Enter takes the name when `can_submit`, Escape cancels.
fn name_sheet(
    ctx: &egui::Context,
    spec: &NameSheet,
    name: &mut String,
    needs_focus: &mut bool,
    line: NameLine<'_>,
    can_submit: bool,
) -> NameEvent {
    let mut cancel = false;
    let mut submit = false;
    let field_id = egui::Id::unique(("pine-studio-name-field", spec.salt));
    sheet::show(
        ctx,
        egui::Id::unique(("pine-studio-name", spec.salt)),
        SHEET_WIDTH,
        |ui| {
            ui.add_space(24.0);
            sheet::inset(ui, |ui| {
                sheet::header(ui, spec.icon, spec.title, spec.subtitle, theme::accent());
                ui.add_space(20.0);
                let focused = ui.memory(|memory| memory.has_focus(field_id));
                kit::field_frame(focused).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        icons::inline(ui, Icon::AngleBrackets, 13.0, theme::text_secondary());
                        let width = ui.available_width();
                        let response = kit::plain_field(
                            ui,
                            field_id,
                            name,
                            tr!("Script name"),
                            kit::size::BODY,
                            kit::REGULAR,
                            width,
                        );
                        if std::mem::take(needs_focus) {
                            response.request_focus();
                        }
                    });
                });
                if let Some(language) = spec.language {
                    let mut chosen = language.get();
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.label(kit::text(
                            tr!("Language"),
                            kit::size::SUBHEADLINE,
                            kit::REGULAR,
                            theme::text_secondary(),
                        ));
                        ui.add_space(8.0);
                        kit::segmented(
                            ui,
                            egui::Id::unique(("pine-studio-new-language", spec.salt)),
                            &[
                                (ScriptLanguage::Pine, tr!("Pine")),
                                (ScriptLanguage::Mql5, tr!("MQL5")),
                            ],
                            &mut chosen,
                        );
                    });
                    language.set(chosen);
                }
                if let Some((language, script_type)) = spec.script_type
                    && language.get() == ScriptLanguage::Mql5
                {
                    let mut chosen = script_type.get();
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.label(kit::text(
                            tr!("Type"),
                            kit::size::SUBHEADLINE,
                            kit::REGULAR,
                            theme::text_secondary(),
                        ));
                        ui.add_space(8.0);
                        kit::segmented(
                            ui,
                            egui::Id::unique(("pine-studio-new-type", spec.salt)),
                            &[
                                (ScriptType::Indicator, tr!("Indicator")),
                                (ScriptType::Library, tr!("Library")),
                            ],
                            &mut chosen,
                        );
                    });
                    script_type.set(chosen);
                }
                // The line keeps its height with or without a message, so the buttons
                // don't jump as the name becomes valid.
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.set_min_height(16.0);
                    let text = match line {
                        NameLine::Empty => return,
                        NameLine::Problem(problem) => {
                            icons::inline(ui, Icon::TriangleFill, 11.0, kit::ORANGE);
                            problem
                        }
                        NameLine::Note(note) => note,
                    };
                    let label = egui::Label::new(kit::text(
                        text,
                        kit::size::SUBHEADLINE,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                    // A name can be longer than the sheet.
                    ui.add(label.truncate());
                });
                ui.add_space(14.0);
            });
            sheet::footer(ui, |ui| {
                if kit::sheet_button(ui, spec.action, true, can_submit).clicked() {
                    submit = true;
                }
                if kit::sheet_button(ui, tr!("Cancel"), false, true).clicked() {
                    cancel = true;
                }
            });
        },
    );
    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        cancel = true;
    } else if can_submit && ctx.input(|i| i.key_pressed(Key::Enter)) {
        submit = true;
    }
    if cancel {
        NameEvent::Cancel
    } else if submit {
        NameEvent::Submit
    } else {
        NameEvent::Editing
    }
}
