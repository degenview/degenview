use crate::host::backup::{Command, Page, View};
use crate::i18n::{tr, tr_n};
use crate::store::backup::Error;
use crate::store::backup::Review;
use crate::ui::{kit, theme};
use eframe::egui;

pub(crate) fn show(ui: &mut egui::Ui, view: &mut View) {
    if ui.input(|input| input.viewport().close_requested()) {
        if matches!(view.page, Page::Working | Page::Failed(Error::Recovery(_))) {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
        } else {
            *view = View::default();
            ui.ctx().request_repaint_of(egui::ViewportId::ROOT);
            return;
        }
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::new()
                .inner_margin(egui::Margin::same(20))
                .show(ui, |ui| {
                    ui.heading(tr!("Portable backup"));
                    ui.add_space(12.0);
                    match &view.page {
                        Page::Start => start(ui, view),
                        Page::Export => export(ui, view),
                        Page::Unlock(path) => unlock(ui, view, path.clone()),
                        Page::Review(review) => {
                            let replace = review_ui(ui, review);
                            if replace {
                                let Page::Review(review) = std::mem::take(&mut view.page) else {
                                    unreachable!()
                                };
                                view.submit(Command::Restore(review));
                            } else {
                                cancel(ui, view);
                            }
                        }
                        Page::Working => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.label(tr!("Working on the backup…"));
                            });
                        }
                        Page::Saved(path) => {
                            ui.label(tr!("Encrypted backup saved."));
                            ui.label(path.display().to_string());
                            cancel(ui, view);
                        }
                        Page::Failed(error) => {
                            ui.colored_label(theme::down(), message(error));
                            if matches!(error, Error::Recovery(_)) {
                                if ui.button(tr!("Restart Now")).clicked() {
                                    view.submit(Command::Restart);
                                }
                            } else {
                                cancel(ui, view);
                            }
                        }
                    }
                });
        });
}

fn start(ui: &mut egui::Ui, view: &mut View) {
    ui.label(tr!("Transfer watchlists, layouts, tabs, drawings, Pine scripts and preferences between desktop installations in one encrypted file."));
    ui.add_space(8.0);
    ui.label(tr!("Restoring replaces this installation’s portable settings and content, including collections that are empty in the backup."));
    ui.add_space(8.0);
    local_data(ui);
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        if ui.button(tr!("Export backup…")).clicked() {
            view.page = Page::Export;
        }
        if ui.button(tr!("Restore backup…")).clicked() {
            view.submit(Command::Choose);
        }
    });
}

fn local_data(ui: &mut egui::Ui) {
    ui.label(tr!("Credentials, broker connections, webhook endpoints, permissions, proxy settings, iCloud Sync state, portfolios, paper accounts, orders, alerts, window positions and caches stay on this computer."));
    ui.label(tr!(
        "Custom data sources and their observations stay on this computer."
    ));
}

fn password(ui: &mut egui::Ui, id: &str, label: &str, value: &mut String) {
    let output = kit::TextEdit::singleline(value)
        .id_salt(id)
        .password(true)
        .char_limit(1024)
        .hint_text(label)
        .show(ui);
    // The default text editor keeps an undo history even when it masks password text.
    let mut state = output.state;
    state.clear_undoer();
    state.store(ui.ctx(), output.response.id);
}

fn export(ui: &mut egui::Ui, view: &mut View) {
    ui.label(tr!("Choose a unique passphrase with at least 16 characters. The passphrase cannot be recovered. Script source and drafts may contain private information."));
    ui.add_space(8.0);
    password(
        ui,
        "export-backup-phrase",
        tr!("Passphrase"),
        &mut view.secret,
    );
    password(
        ui,
        "confirm-backup-phrase",
        tr!("Repeat passphrase"),
        &mut view.repeat,
    );
    let valid = view.secret.chars().count() >= 16
        && !view.secret.trim().is_empty()
        && *view.secret == *view.repeat;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(valid, egui::Button::new(tr!("Choose where to save…")))
            .clicked()
        {
            let passphrase = std::mem::take(&mut view.secret);
            view.submit(Command::Export(passphrase));
        }
        cancel_button(ui, view);
    });
}

fn unlock(ui: &mut egui::Ui, view: &mut View, path: std::path::PathBuf) {
    ui.label(path.display().to_string());
    ui.add_space(8.0);
    password(
        ui,
        "restore-backup-phrase",
        tr!("Passphrase"),
        &mut view.secret,
    );
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                !view.secret.is_empty(),
                egui::Button::new(tr!("Review backup")),
            )
            .clicked()
        {
            let passphrase = std::mem::take(&mut view.secret);
            view.submit(Command::Review(path, passphrase));
        }
        cancel_button(ui, view);
    });
}

fn review_ui(ui: &mut egui::Ui, review: &Review) -> bool {
    let offset = crate::service::system::timezone::local_utc_offset_secs(review.created_ms());
    let seconds = review.created_ms().div_euclid(1_000).saturating_add(offset);
    let date = degenview_market_core::calendar::civil_from_days(seconds.div_euclid(86_400));
    let seconds = seconds.rem_euclid(86_400);
    let date = crate::i18n::datetime::date(date.0, date.1, date.2);
    let time = crate::model::chart::moment_format::active().time_text(
        (seconds / 3_600) as u32,
        (seconds % 3_600 / 60) as u32,
        None,
    );
    let created = format!("{date} {time}");
    ui.label(tr!(
        "Created {date} with DegenView {version}",
        date = created,
        version = review.app_version()
    ));
    ui.add_space(8.0);
    let labels = [
        tr!("Watchlists"),
        tr!("Saved layouts"),
        tr!("Open tabs"),
        tr!("Chart templates"),
        tr!("Drawing templates"),
        tr!("Editor themes"),
        tr!("App themes"),
        tr!("Shared drawings"),
        tr!("Chart drawings"),
        tr!("Images"),
        tr!("Pine scripts"),
        tr!("Script drafts"),
        tr!("Script revisions"),
    ];
    let table_width = ui.available_width();
    let spacing = ui.spacing().item_spacing.x;
    let count_width = (table_width * 0.24).floor();
    let label_width = (table_width - 2.0 * count_width - 2.0 * spacing).max(0.0);
    let row = |ui: &mut egui::Ui, values: [&str; 3], heading: bool| {
        ui.horizontal_top(|ui| {
            for (width, text) in [label_width, count_width, count_width]
                .into_iter()
                .zip(values)
            {
                let text = egui::RichText::new(text);
                let text = if heading { text.strong() } else { text };
                ui.allocate_ui_with_layout(
                    egui::vec2(width, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(width);
                        ui.add(egui::Label::new(text).wrap());
                    },
                );
            }
        });
    };
    row(
        ui,
        [
            tr!("Collection"),
            tr!("On this device"),
            tr!("In the backup"),
        ],
        true,
    );
    ui.separator();
    for (label, (local, incoming)) in labels.into_iter().zip(review.counts()) {
        row(
            ui,
            [label, &local.to_string(), &incoming.to_string()],
            false,
        );
    }
    ui.add_space(8.0);
    local_data(ui);
    if review.retargeted_cards > 0 {
        ui.label(tr_n!(
            review.retargeted_cards,
            "{count} portfolio card points at a portfolio that is not on this computer. It will show All Portfolios.",
            "{count} portfolio cards point at portfolios that are not on this computer. They will show All Portfolios."
        ));
    }
    if !review.missing_credentials.is_empty() {
        let names = review
            .missing_credentials
            .iter()
            .map(|source| source.display_name())
            .collect::<Vec<_>>()
            .join(", ");
        ui.label(tr!(
            "Provider credentials are missing for {providers}. Their markets will stay in place.",
            providers = names
        ));
    }
    ui.add_space(8.0);
    ui.label(tr!("DegenView will save an encrypted copy of the current settings before replacing them. Restore that file with the same passphrase to undo this change."));
    ui.label(review.recovery.display().to_string());
    ui.add_space(8.0);
    ui.button(tr!("Replace and restart")).clicked()
}

fn cancel(ui: &mut egui::Ui, view: &mut View) {
    ui.add_space(8.0);
    cancel_button(ui, view);
}

fn cancel_button(ui: &mut egui::Ui, view: &mut View) {
    if ui.button(tr!("Cancel")).clicked() {
        view.cancel();
    }
}

fn message(error: &Error) -> String {
    match error {
        Error::Authentication => tr!("The passphrase is incorrect or the backup is damaged.").into(),
        Error::Version => tr!("This backup was made with an unsupported format version.").into(),
        Error::TooLarge => tr!("The backup exceeds the supported size limits.").into(),
        Error::Format => tr!("This file is not a DegenView backup.").into(),
        Error::Content => tr!("The backup or profile contains incomplete or invalid data.").into(),
        Error::Io(_) | Error::Storage(_) => tr!("DegenView could not read or write the backup or profile. Check the file, permissions and available space.").into(),
        Error::Sync => tr!("Turn off iCloud Sync before restoring.").into(),
        Error::Busy => tr!("DegenView could not get exclusive access to this profile. Close other instances or retry after the background alert service finishes its current check.").into(),
        Error::Alert(id) => tr!("Pine alert {id} depends on a chart or script that would change. Review that alert before restoring.", id = id),
        Error::Changed => tr!("The profile or script library changed during backup. Review it again before continuing.").into(),
        Error::ScriptFiles => tr!("A script name, file or backup destination is unsafe or conflicts with an existing file.").into(),
        Error::Random => tr!("DegenView could not get the randomness needed to encrypt the backup.").into(),
        Error::Recovery(path) => tr!("DegenView must recover this profile before opening it again. The recovery files are in {path}.", path = path.display()),
    }
}

pub(crate) fn paused(ui: &mut egui::Ui) {
    ui.painter().rect_filled(ui.max_rect(), 0.0, kit::window());
    ui.centered_and_justified(|ui| ui.label(tr!("Working on the backup…")));
    if ui.input(|input| input.viewport().close_requested()) {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::CancelClose);
    }
}

#[cfg(test)]
mod tests;
