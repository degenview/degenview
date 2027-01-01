//! The sidebar's modals: the name prompt, the delete confirmation and the import sheet.

use super::{WatchlistAction, WatchlistSidebarInput, WatchlistSidebarState};

use crate::i18n::tr;
use crate::model::watchlist::text::ImportReport;
use crate::model::watchlist::{EntryId, Watchlist, WatchlistInstrument};
use crate::service::work_queue::Pending;
use crate::ui::icons::Icon;
use crate::ui::kit::sheet;
use crate::ui::kit::{self, Confirm, ConfirmOutcome};
use crate::ui::theme;
use eframe::egui::{self, Align, Id, Layout, RichText};

/// The sidebar's dialogs, of which one can be open.
pub(super) enum Dialog {
    Name(Prompt),
    ConfirmDelete,
    Import(ImportSheet),
}

/// What a name is asked for.
#[derive(Clone, Debug)]
pub(super) enum PromptKind {
    NewList,
    RenameList(EntryId),
    CopyList(EntryId),
    NewSection(EntryId),
    RenameSection { list: EntryId, section: EntryId },
    NewListWith(Box<WatchlistInstrument>),
}

impl PromptKind {
    pub(super) fn title(&self) -> &'static str {
        match self {
            Self::NewList | Self::NewListWith(_) => tr!("New Watchlist"),
            Self::RenameList(_) => tr!("Rename Watchlist"),
            Self::CopyList(_) => tr!("Make a Copy"),
            Self::NewSection(_) => tr!("New Section"),
            Self::RenameSection { .. } => tr!("Rename Section"),
        }
    }

    pub(super) fn message(&self) -> String {
        match self {
            Self::NewList => tr!("Name the new watchlist.").to_owned(),
            Self::NewListWith(item) => {
                tr!(
                    "Name the new watchlist. {name} will be added to it.",
                    name = item.shown_name()
                )
            }
            Self::RenameList(_) => tr!("Enter a new name.").to_owned(),
            Self::CopyList(_) => tr!("Name the copy.").to_owned(),
            Self::NewSection(_) => tr!("Sections group symbols under a heading.").to_owned(),
            Self::RenameSection { .. } => tr!("Enter a new name.").to_owned(),
        }
    }

    pub(super) fn confirm(&self) -> &'static str {
        match self {
            Self::NewList | Self::NewListWith(_) => tr!("Create"),
            Self::RenameList(_) | Self::RenameSection { .. } => tr!("Rename"),
            Self::CopyList(_) => tr!("Copy"),
            Self::NewSection(_) => tr!("Create"),
        }
    }
}

/// The sheet that asks for a name.
pub(super) struct Prompt {
    pub kind: PromptKind,
    pub text: String,
}

impl Prompt {
    /// The sheet's answer, with its name as it was typed.
    fn action(&self) -> WatchlistAction {
        let name = self.text.trim().to_owned();
        match &self.kind {
            PromptKind::NewList => WatchlistAction::CreateList { name, with: None },
            PromptKind::NewListWith(item) => WatchlistAction::CreateList {
                name,
                with: Some((**item).clone()),
            },
            PromptKind::RenameList(id) => WatchlistAction::RenameList { id: *id, name },
            PromptKind::CopyList(id) => WatchlistAction::DuplicateList { id: *id, name },
            PromptKind::NewSection(list) => WatchlistAction::AddSection {
                list: *list,
                title: name,
            },
            PromptKind::RenameSection { list, section } => WatchlistAction::RenameSection {
                list: *list,
                section: *section,
                title: name,
            },
        }
    }
}

/// The sheet that reads symbols from text.
#[derive(Default)]
pub(super) struct ImportSheet {
    pub text: String,
    /// The file being chosen and read.
    pub picker: Option<Pending<Result<Option<String>, String>>>,
    pub error: Option<String>,
}

impl ImportSheet {
    pub(super) fn read(&mut self, job: Pending<Result<Option<String>, String>>) {
        self.picker = Some(job);
    }

    /// Takes the chosen file's text once it is read.
    pub(super) fn poll(&mut self) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        match picker.poll() {
            Some(Ok(Some(text))) => self.text = text,
            Some(Ok(None)) | None => {}
            Some(Err(error)) => self.error = Some(error),
        }
        if !picker.is_pending() {
            self.picker = None;
        }
    }
}

pub(super) fn modals(
    ctx: &egui::Context,
    state: &mut WatchlistSidebarState,
    input: &WatchlistSidebarInput,
    list: Option<&Watchlist>,
    actions: &mut Vec<WatchlistAction>,
) {
    let done = match &mut state.dialog {
        None => false,
        Some(Dialog::Name(prompt)) => prompt_window(ctx, prompt, actions),
        Some(Dialog::ConfirmDelete) => list.is_none_or(|list| delete_window(ctx, list, actions)),
        Some(Dialog::Import(sheet)) => {
            list.is_some_and(|list| import_window(ctx, sheet, input, list, actions))
        }
    };
    if done {
        state.dialog = None;
    }
    if let Some(notice) = input.error {
        let dismissed = kit::notice(
            ctx,
            Id::unique("watchlist-error"),
            &kit::Notice {
                icon: Icon::Triangle,
                tint: theme::ORANGE,
                title: notice.title,
                message: &notice.message,
            },
        );
        if dismissed {
            actions.push(WatchlistAction::DismissError);
        }
    }
}

const PROMPT_WIDTH: f32 = 400.0;

/// The sheet that asks for a name. Returns whether it is done with.
fn prompt_window(
    ctx: &egui::Context,
    prompt: &mut Prompt,
    actions: &mut Vec<WatchlistAction>,
) -> bool {
    let mut commit = false;
    let mut cancel = false;
    let field_id = Id::unique("watchlist-prompt-name");
    let valid = Watchlist::validated(&prompt.text).is_ok();
    let fresh = ctx.data_mut(|data| data.get_temp::<bool>(field_id).is_none());
    sheet::show(ctx, Id::unique("watchlist-prompt"), PROMPT_WIDTH, |ui| {
        ui.add_space(24.0);
        sheet::inset(ui, |ui| {
            let kind = &prompt.kind;
            let tint = theme::accent();
            sheet::header(ui, Icon::List, kind.title(), &kind.message(), tint);
            ui.add_space(20.0);
            name_field(ui, field_id, &mut prompt.text, fresh);
            ui.add_space(22.0);
        });
        ui.separator();
        sheet::inset(ui, |ui| {
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    commit = kit::sheet_button(ui, prompt.kind.confirm(), true, valid).clicked();
                    cancel = kit::sheet_button(ui, tr!("Cancel"), false, true).clicked();
                });
            });
            ui.add_space(14.0);
        });
    });
    ctx.data_mut(|data| data.insert_temp(field_id, true));
    if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
        cancel = true;
    } else if valid && ctx.input(|input| input.key_pressed(egui::Key::Enter)) {
        commit = true;
    }
    let done = commit || cancel;
    if done {
        ctx.data_mut(|data| data.remove::<bool>(field_id));
    }
    if commit {
        actions.push(prompt.action());
    }
    done
}

/// The box the name is typed in. A `fresh` one takes the keyboard, with the name in it selected so
/// that typing replaces it.
fn name_field(ui: &mut egui::Ui, id: Id, text: &mut String, fresh: bool) {
    let focused = ui.memory(|memory| memory.has_focus(id));
    kit::field_frame(focused).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let width = ui.available_width();
        let (size, weight) = (kit::size::BODY, kit::REGULAR);
        let response = kit::plain_field(ui, id, text, tr!("Name"), size, weight, width);
        // A name is at most `MAX_NAME_CHARS`; a longer paste is cut, not refused.
        if let Some((end, _)) = text
            .char_indices()
            .nth(crate::model::watchlist::MAX_NAME_CHARS)
        {
            text.truncate(end);
        }
        if !fresh {
            return;
        }
        response.request_focus();
        if let Some(mut edit) = egui::TextEdit::load_state(ui.ctx(), id) {
            edit.cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(text.chars().count()),
                )));
            edit.store(ui.ctx(), id);
        }
    });
}

/// Asks before the list goes. Returns whether it is done with.
fn delete_window(
    ctx: &egui::Context,
    list: &Watchlist,
    actions: &mut Vec<WatchlistAction>,
) -> bool {
    let title = tr!("Delete “{name}”?", name = list.name);
    let answer = kit::confirm(
        ctx,
        Id::unique("watchlist-delete"),
        &Confirm {
            icon: Icon::Trash,
            title: &title,
            message: tr!(
                "Its symbols stay in your other watchlists. Charts, drawings and alerts are not affected."
            ),
            destructive: tr!("Delete"),
        },
    );
    if answer == Some(ConfirmOutcome::Confirmed) {
        actions.push(WatchlistAction::DeleteList(list.id));
    }
    answer.is_some()
}

/// Height of the box the symbols are pasted into. Fixed: the sheet is a fixed height, and a box
/// that grew with a long list would push the Import button out of it.
const IMPORT_EDITOR_HEIGHT: f32 = 155.0;

/// The paste box. It keeps its height and scrolls, whatever the length of the text.
fn import_editor(ui: &mut egui::Ui, text: &mut String) {
    let width = ui.available_width();
    egui::Frame::new()
        .fill(ui.visuals().extreme_bg_color)
        .stroke(ui.visuals().widgets.inactive.bg_stroke)
        .corner_radius(ui.visuals().widgets.inactive.corner_radius)
        .show(ui, |ui| {
            ui.set_width(width - 2.0);
            ui.scope(|ui| {
                kit::scroll::keep_bars_visible(ui);
                egui::ScrollArea::vertical()
                    .id_salt("watchlist-import-text")
                    .min_scrolled_height(IMPORT_EDITOR_HEIGHT)
                    .max_height(IMPORT_EDITOR_HEIGHT)
                    .show(ui, |ui| {
                        ui.add(
                            crate::ui::kit::TextEdit::multiline(text)
                                .char_limit(crate::model::watchlist::text::MAX_IMPORT_BYTES)
                                .font(egui::TextStyle::Monospace)
                                .frame(egui::Frame::NONE)
                                .desired_width(f32::INFINITY)
                                .min_size(egui::vec2(0.0, IMPORT_EDITOR_HEIGHT))
                                .hint_text("BINANCE:BTCUSDT\nCOINBASE:ETH-USD"),
                        );
                    });
            });
        });
}

/// The sheet that reads symbols from text, and then says what it read. Returns whether it is done
/// with.
pub(super) fn import_window(
    ctx: &egui::Context,
    import: &mut ImportSheet,
    input: &WatchlistSidebarInput,
    list: &Watchlist,
    actions: &mut Vec<WatchlistAction>,
) -> bool {
    let mut close = false;
    sheet::show(ctx, Id::unique("watchlist-import"), 460.0, |ui| {
        ui.set_height(380.0);
        ui.add_space(20.0);
        sheet::inset(ui, |ui| {
            sheet::header(
                ui,
                Icon::Download,
                &tr!("Import into {name}", name = list.name),
                tr!("Paste symbols or open a text file."),
                theme::accent(),
            );
            ui.add_space(14.0);
            match input.import_report {
                Some(report) => import_report(ui, report),
                None => import_form(ui, import),
            }
            ui.add_space(14.0);
        });
        ui.separator();
        sheet::inset(ui, |ui| {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                close = if input.import_report.is_some() {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.button(tr!("Done")).clicked()
                    })
                    .inner
                } else {
                    import_buttons(ui, import, list, actions)
                };
            });
            ui.add_space(12.0);
        });
    });
    close || ctx.input(|input| input.key_pressed(egui::Key::Escape))
}

/// What an import did: how many symbols it read, and the lines it did not.
fn import_report(ui: &mut egui::Ui, report: &ImportReport) {
    let weak = ui.visuals().weak_text_color();
    let colour = if report.skipped.is_empty() {
        theme::up()
    } else {
        theme::ORANGE
    };
    ui.label(RichText::new(report.summary()).strong().color(colour));
    if report.skipped.is_empty() {
        return;
    }
    ui.add_space(10.0);
    let heading = RichText::new(tr!("Skipped").to_uppercase());
    ui.label(heading.small().strong().color(weak));
    egui::ScrollArea::vertical()
        .max_height(190.0)
        .show(ui, |ui| {
            for skipped in &report.skipped {
                ui.label(RichText::new(&skipped.text).monospace().small());
                let reason = tr!(
                    "Line {line} · {reason}",
                    line = skipped.line,
                    reason = skipped.reason
                );
                ui.label(RichText::new(reason).small().color(weak));
                ui.add_space(7.0);
            }
        });
}

fn import_form(ui: &mut egui::Ui, import: &mut ImportSheet) {
    let weak = ui.visuals().weak_text_color();
    let help = tr!(
        "One symbol per line as SOURCE:SYMBOL, for example BINANCE:BTCUSDT or COINBASE:ETH-USD. Lines starting with ### become sections. A single comma-separated line from TradingView is read too; markets DegenView has no provider for are skipped."
    );
    ui.label(RichText::new(help).small().color(weak));
    ui.add_space(10.0);
    import_editor(ui, &mut import.text);
    if let Some(error) = &import.error {
        ui.label(RichText::new(error).small().color(theme::down()));
    }
}

/// Open File…, Import and Cancel. Returns whether the sheet was cancelled.
fn import_buttons(
    ui: &mut egui::Ui,
    import: &ImportSheet,
    list: &Watchlist,
    actions: &mut Vec<WatchlistAction>,
) -> bool {
    let open = egui::Button::new(tr!("Open File…"));
    if ui.add_enabled(import.picker.is_none(), open).clicked() {
        actions.push(WatchlistAction::ChooseImportFile);
    }
    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        let submit = egui::Button::new(tr!("Import"));
        let filled = !import.text.trim().is_empty();
        if ui.add_enabled(filled, submit).clicked() {
            actions.push(WatchlistAction::Import {
                list: list.id,
                text: import.text.clone(),
            });
        }
        ui.button(tr!("Cancel")).clicked()
    })
    .inner
}
