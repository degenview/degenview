//! Settings ▸ iCloud Sync: the switch, what is happening, what needs a decision, what syncs.
//!
//! A view over `SyncHost`: it reads a `SyncView` and sends `SyncAction`s, and never talks to
//! iCloud or the store itself. Anything that moves data between Apple Accounts or discards a
//! copy of this Mac's data is a button the user presses, with the consequence written next to it.

use crate::host::sync::{SyncAction, SyncHost, SyncNotice, SyncPrompt, SyncView};
use crate::i18n::{tr, tr_n};
use crate::store::sync::ConflictSummary;
use crate::sync::engine::account::AccountChoice;
use crate::sync::engine::core::{PauseReason, Phase};
use crate::sync::engine::initial::{Counts, JoinMode, JoinSummary};
use crate::sync::transport::ErrorKind;
use crate::ui::icons::Icon;
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{
    Tone,
    dialog::{self, Dialog},
    time_text::relative_time,
};
use crate::ui::settings::window::{card, row, section, status_message};
use crate::ui::{kit, settings::card, theme};
use eframe::egui;

/// The status line and its colour. Transient trouble is calm; only problems the user can act on
/// are red.
pub fn phase_label(phase: Phase) -> (String, Tone) {
    let (text, tone) = match phase {
        Phase::Off => (tr!("Off"), Tone::Neutral),
        Phase::CheckingAccount => (tr!("Checking iCloud…"), Tone::Neutral),
        Phase::NeedsSetup => (tr!("Waiting for your OK"), Tone::Warning),
        Phase::AwaitingJoin => (tr!("Choose how to combine data"), Tone::Warning),
        Phase::Ready => (tr!("Ready"), Tone::Neutral),
        Phase::Syncing => (tr!("Syncing…"), Tone::Neutral),
        Phase::UpToDate => (tr!("Up to date"), Tone::Good),
        Phase::WaitingForNetwork => (tr!("Waiting for the network"), Tone::Neutral),
        Phase::WaitingForAccount => (tr!("Sign in to iCloud to sync"), Tone::Warning),
        Phase::Paused(PauseReason::AccountChanged) => {
            (tr!("Paused: a different Apple Account"), Tone::Warning)
        }
        Phase::Paused(PauseReason::RemoteDataDeleted) => {
            (tr!("Paused: iCloud data was removed"), Tone::Warning)
        }
        Phase::NeedsAttention => (tr!("Needs your attention"), Tone::Warning),
        Phase::Error(kind) => return (error_label(kind).to_owned(), Tone::Bad),
    };
    (text.to_owned(), tone)
}

fn error_label(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Quota => tr!("iCloud storage is full"),
        ErrorKind::Permission => tr!("DegenView is not allowed to use iCloud"),
        ErrorKind::AccountUnavailable => tr!("iCloud is unavailable"),
        ErrorKind::Storage => tr!("This Mac could not save sync data"),
        _ => tr!("Something went wrong syncing"),
    }
}

/// "3 watchlists, 2 layouts, 1 script", leaving out what is zero.
pub fn counts_text(counts: &Counts) -> String {
    let parts = [
        (
            counts.watchlists,
            tr_n!(counts.watchlists, "{count} watchlist", "{count} watchlists"),
        ),
        (
            counts.layouts,
            tr_n!(counts.layouts, "{count} layout", "{count} layouts"),
        ),
        (
            counts.templates,
            tr_n!(counts.templates, "{count} template", "{count} templates"),
        ),
        (
            counts.scripts,
            tr_n!(counts.scripts, "{count} script", "{count} scripts"),
        ),
        (
            counts.alerts,
            tr_n!(counts.alerts, "{count} alert", "{count} alerts"),
        ),
        (
            counts.portfolios,
            tr_n!(counts.portfolios, "{count} portfolio", "{count} portfolios"),
        ),
        (
            counts.paper_accounts,
            tr_n!(
                counts.paper_accounts,
                "{count} paper account",
                "{count} paper accounts"
            ),
        ),
    ];
    let listed: Vec<String> = parts
        .into_iter()
        .filter(|(n, _)| *n > 0)
        .map(|(_, text)| text)
        .collect();
    if listed.is_empty() {
        tr!("nothing yet").to_owned()
    } else {
        crate::i18n::join_list(&listed)
    }
}

/// The open conflicts of one kind, so a Mac that collided many times shows one line, not many.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConflictGroup {
    pub kind: String,
    pub count: usize,
    pub newest_ms: i64,
}

/// Groups by kind, the most recent first.
pub fn conflict_groups(conflicts: &[ConflictSummary]) -> Vec<ConflictGroup> {
    let mut groups: Vec<ConflictGroup> = Vec::new();
    for conflict in conflicts {
        match groups.iter_mut().find(|group| group.kind == conflict.kind) {
            Some(group) => {
                group.count += 1;
                group.newest_ms = group.newest_ms.max(conflict.created_ms);
            }
            None => groups.push(ConflictGroup {
                kind: conflict.kind.clone(),
                count: 1,
                newest_ms: conflict.created_ms,
            }),
        }
    }
    groups.sort_by_key(|group| std::cmp::Reverse(group.newest_ms));
    groups
}

pub fn conflict_title(kind: &str, count: usize) -> String {
    match kind {
        "paper" => tr_n!(
            count,
            "{count} paper trading account",
            "{count} paper trading accounts"
        ),
        "layout" => tr_n!(count, "{count} layout", "{count} layouts"),
        "script" => tr_n!(count, "{count} Pine script", "{count} Pine scripts"),
        "ledger" => tr_n!(
            count,
            "{count} portfolio transaction",
            "{count} portfolio transactions"
        ),
        _ => tr_n!(count, "{count} item", "{count} items"),
    }
}

/// What happened to the data and what the user can do about it.
pub fn conflict_detail(kind: &str) -> &'static str {
    match kind {
        "paper" => {
            tr!(
                "Changed on two Macs at once. The other version is kept as a paused copy with \u{201c}conflict from\u{201d} in its name. Use the \u{2026} menu \u{25b8} Delete Account on the copy you don't need."
            )
        }
        "layout" => {
            tr!(
                "Changed on two Macs at once. The other version is kept as a layout with \u{201c}conflict from\u{201d} in its name. Delete the one you don't need."
            )
        }
        "script" => {
            tr!(
                "Changed on two Macs at once. The other version is kept as a script with \u{201c}conflict from\u{201d} in its name. Delete the one you don't need in the Pine Studio."
            )
        }
        "ledger" => {
            tr!(
                "These would have left a portfolio with more sold than bought, so they wait until the missing transactions arrive."
            )
        }
        _ => tr!("Changed on two Macs at once. Both versions were kept."),
    }
}

pub fn body(ui: &mut egui::Ui, sync: &SyncHost, now_ms: i64) {
    let view = sync.view();
    show(ui, sync, &view, now_ms);
}

fn show(ui: &mut egui::Ui, sync: &SyncHost, view: &SyncView, now_ms: i64) {
    if !setup(ui, sync, view, now_ms) {
        return;
    }
    attention(ui, sync, view);
    conflicts(ui, sync, view, now_ms);
    categories(ui, sync, view);
    ui.add_space(14.0);
    small(ui, not_synced());
    ui.add_space(8.0);
    small(ui, privacy());
    delete_section(ui, sync, view);
}

/// Everything it takes to turn sync on, as one piece the Setup Assistant draws too: why it is not
/// available, or the notice of a finished deletion, the decisions waiting for an answer (the
/// account to use, how to join the data already in iCloud), the switch, and once on, its status.
/// Returns whether sync is on, which is when the rest of the page has anything to show.
pub(in crate::ui) fn setup(
    ui: &mut egui::Ui,
    sync: &SyncHost,
    view: &SyncView,
    now_ms: i64,
) -> bool {
    if let Some(reason) = &view.unavailable {
        kit::notice_card(
            ui,
            Icon::TriangleFill,
            kit::ORANGE,
            tr!("iCloud Sync isn't available"),
            Some(reason),
            None,
        );
        return false;
    }
    notice(ui, sync, view);
    prompts(ui, sync, view);
    section(ui, tr!("iCloud Sync"), None, |ui| {
        card::card(
            ui,
            Icon::Cycle,
            tr!("Sync DegenView data with iCloud"),
            Some(tr!(
                "Keeps your watchlists, layouts, drawings, templates, scripts, portfolios and paper-trading accounts the same on every Mac signed in to your Apple Account. Everything also stays on this Mac."
            )),
            |ui| {
                let mut on = view.enabled;
                if card::switch(ui, &mut on) {
                    sync.act(if on {
                        SyncAction::Enable
                    } else {
                        SyncAction::Disable
                    });
                }
            },
        );
    });
    if !view.enabled {
        ui.add_space(10.0);
        small(
            ui,
            tr!("Turning sync off keeps all your data here and removes nothing from iCloud."),
        );
        return false;
    }
    status(ui, sync, view, now_ms);
    true
}

/// A finished thing worth a line, until the user dismisses it. Shown even when sync is off, which
/// is where the page lands after iCloud's data was deleted.
fn notice(ui: &mut egui::Ui, sync: &SyncHost, view: &SyncView) {
    let Some(SyncNotice::CloudDeleted) = view.notice else {
        return;
    };
    kit::notice_card(
        ui,
        Icon::CheckCircleFill,
        kit::GREEN,
        tr!("DegenView's data was deleted from iCloud"),
        Some(tr!(
            "Sync is off. Everything on this Mac is still here, and your other Macs will ask what to do with their copies."
        )),
        None,
    );
    ui.add_space(8.0);
    if kit::push_button(ui, None, tr!("OK"), true).clicked() {
        sync.act(SyncAction::DismissNotice);
    }
    ui.add_space(14.0);
}

/// The word the user types to confirm deleting everything in iCloud.
pub const DELETE_WORD: &str = "delete";

/// Whether what was typed confirms the deletion.
pub fn delete_confirmed(typed: &str) -> bool {
    typed.trim().eq_ignore_ascii_case(DELETE_WORD)
}

/// Whether the delete action is offered at all, and whether it can run right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteOffer {
    /// Nothing to delete from here: sync is off, not set up yet, or paused for another reason.
    Hidden,
    /// Offered, but iCloud cannot be reached, so the button waits.
    Waiting(&'static str),
    Ready,
}

pub fn delete_offer(view: &SyncView) -> DeleteOffer {
    if !view.enabled || view.prompt.is_some() {
        return DeleteOffer::Hidden;
    }
    match view.phase {
        Phase::Ready
        | Phase::Syncing
        | Phase::UpToDate
        | Phase::NeedsAttention
        | Phase::Error(_) => DeleteOffer::Ready,
        Phase::WaitingForNetwork => DeleteOffer::Waiting(tr!("Connect to the internet to delete.")),
        Phase::WaitingForAccount => DeleteOffer::Waiting(tr!("Sign in to iCloud to delete.")),
        Phase::Off
        | Phase::CheckingAccount
        | Phase::NeedsSetup
        | Phase::AwaitingJoin
        | Phase::Paused(_) => DeleteOffer::Hidden,
    }
}

/// A separate, red-edged card at the foot of the page. Deleting iCloud data is a different thing
/// from turning sync off, and the card says so before anything is asked.
fn not_synced() -> &'static str {
    tr!(
        "Never synced: market data caches, portfolio value history (rebuilt on each Mac), \
         webhook endpoints and their secrets, API keys, MCP access, and which windows and tabs are open. \
         Alerts you sync arrive switched off on your other Macs, so each one notifies from one Mac only."
    )
}

fn privacy() -> &'static str {
    tr!(
        "Your data is stored in your private iCloud storage for DegenView, tied to \
         your Apple Account. Pine scripts are synced as written, so remove any secrets you pasted into them."
    )
}

fn delete_section(ui: &mut egui::Ui, sync: &SyncHost, view: &SyncView) {
    let offer = delete_offer(view);
    if offer == DeleteOffer::Hidden && !view.deleting {
        return;
    }
    let dialog_id = egui::Id::unique("icloud-delete-dialog");
    let mut open: bool = ui.data(|data| data.get_temp(dialog_id)).unwrap_or(false);
    ui.add_space(22.0);
    section(ui, tr!("Delete iCloud data"), None, |ui| {
        let tint = kit::RED;
        egui::Frame::new()
            .fill(theme::with_alpha(tint, 0.06))
            .stroke(egui::Stroke::new(1.0, theme::with_alpha(tint, 0.24)))
            .corner_radius(10.0)
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    let (badge, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(30.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(badge, 8.0, theme::with_alpha(tint, 0.14));
                    crate::ui::icons::paint(
                        ui.painter(),
                        egui::Rect::from_center_size(badge.center(), egui::Vec2::splat(14.0)),
                        Icon::Trash,
                        tint,
                    );
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 150.0).max(140.0));
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(kit::text(
                            tr!("Delete iCloud Data"),
                            12.0,
                            kit::SEMIBOLD,
                            theme::text_primary(),
                        ));
                        ui.add(
                            egui::Label::new(kit::text(
                                tr!("Removes everything DegenView stored in your iCloud and turns sync off. Your data on this Mac is kept."),
                                10.5,
                                kit::REGULAR,
                                theme::text_secondary(),
                            ))
                            .wrap(),
                        );
                        if let DeleteOffer::Waiting(why) = offer {
                            ui.label(kit::text(why, 10.5, kit::REGULAR, theme::text_tertiary()));
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if view.deleting {
                            ui.label(kit::text(
                                tr!("Deleting…"),
                                kit::size::BODY,
                                kit::REGULAR,
                                theme::text_secondary(),
                            ));
                            ui.add(LoadingIndicator::new().size(14.0));
                        } else if offer == DeleteOffer::Ready {
                            let label = if view.delete_error.is_some() {
                                tr!("Try Again…")
                            } else {
                                tr!("Delete…")
                            };
                            if kit::destructive_button(ui, label).clicked() {
                                open = true;
                            }
                        } else {
                            ui.add_enabled_ui(false, |ui| {
                                kit::destructive_button(ui, tr!("Delete…"));
                            });
                        }
                    });
                });
            });
        if let Some(error) = &view.delete_error
            && !view.deleting
        {
            ui.add_space(8.0);
            status_message(
                ui,
                &tr!("{error} Nothing was deleted.", error = error),
                true,
            );
        }
    });

    if open && !view.deleting {
        match delete_dialog(ui.ctx()) {
            Some(DialogOutcome::Delete) => {
                sync.act(SyncAction::DeleteCloudData);
                open = false;
            }
            Some(DialogOutcome::Cancel) => open = false,
            None => {}
        }
    } else {
        open = false;
    }
    ui.data_mut(|data| data.insert_temp(dialog_id, open));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DialogOutcome {
    Delete,
    Cancel,
}

/// The confirmation: what goes, what stays, and the word to type, on the shared dialog. Escape, the
/// close button or a click outside cancels; Return confirms only once the word is typed.
fn delete_dialog(ctx: &egui::Context) -> Option<DialogOutcome> {
    let id = egui::Id::unique("icloud-delete-dialog-text");
    let mut typed: String = ctx.data(|data| data.get_temp(id)).unwrap_or_default();
    let mut submitted = false;
    let mut spec = Dialog::new(
        Icon::Trash,
        kit::RED,
        tr!("Delete all DegenView data from iCloud?"),
        tr!("This permanently removes what DegenView synced to your private iCloud storage."),
        tr!("Delete iCloud Data"),
    );
    spec.destructive = true;
    // The field takes the focus first; the button is pressable once the word is typed (as of the
    // previous frame, which a keystroke repaints).
    spec.focus_body = true;
    spec.accept_enabled = delete_confirmed(&typed);
    let shown = dialog::show(ctx, egui::Id::unique("icloud-delete-modal"), &spec, |ui| {
        ui.add_space(16.0);
        egui::Frame::new()
            .fill(kit::primary(0.05))
            .corner_radius(10.0)
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 10.0;
                consequence(
                    ui,
                    Icon::XmarkCircleFill,
                    kit::RED,
                    tr!("Removed from iCloud"),
                    tr!("Watchlists, layouts and drawings, templates, Pine scripts, alerts, portfolios, paper-trading accounts and preferences."),
                );
                consequence(
                    ui,
                    Icon::CheckCircleFill,
                    kit::GREEN,
                    tr!("Kept on this Mac"),
                    tr!("All your data stays here. Sync turns off."),
                );
                consequence(
                    ui,
                    Icon::Layers,
                    theme::text_secondary(),
                    tr!("Your other Macs"),
                    tr!("They keep their own copies and will offer to upload them again."),
                );
            });
        ui.add_space(16.0);
        ui.label(kit::text(
            tr!("Type “{word}” to confirm", word = DELETE_WORD),
            kit::size::CAPTION + 0.5,
            kit::MEDIUM,
            theme::text_secondary(),
        ));
        ui.add_space(6.0);
        let field_id = egui::Id::unique("icloud-delete-field");
        let focused = ui.memory(|memory| memory.has_focus(field_id));
        let field = kit::field_frame(focused)
            .show(ui, |ui| {
                kit::plain_field(
                    ui,
                    field_id,
                    &mut typed,
                    DELETE_WORD,
                    kit::size::BODY,
                    kit::REGULAR,
                    ui.available_width(),
                )
            })
            .inner;
        if !ui.memory(|memory| memory.has_focus(field_id)) && typed.is_empty() {
            field.request_focus();
        }
        submitted = field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
    });
    let outcome = match shown {
        Some(dialog::Outcome::Accepted) if delete_confirmed(&typed) => Some(DialogOutcome::Delete),
        Some(dialog::Outcome::Accepted) => None,
        Some(_) => Some(DialogOutcome::Cancel),
        None if submitted && delete_confirmed(&typed) => Some(DialogOutcome::Delete),
        None => None,
    };
    // Typed text never outlives the dialog, so it always opens empty.
    ctx.data_mut(|data| {
        if outcome.is_some() {
            data.remove::<String>(id);
        } else {
            data.insert_temp(id, typed);
        }
    });
    outcome
}

/// One line of the consequences list: an icon, a bold lead and a sentence.
fn consequence(ui: &mut egui::Ui, icon: Icon, tint: egui::Color32, lead: &str, detail: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        ui.add_space(0.0);
        crate::ui::icons::inline(ui, icon, 14.0, tint);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(kit::text(
                lead,
                kit::size::SUBHEADLINE,
                kit::SEMIBOLD,
                theme::text_primary(),
            ));
            ui.add(
                egui::Label::new(kit::text(
                    detail,
                    kit::size::CAPTION + 0.5,
                    kit::REGULAR,
                    theme::text_secondary(),
                ))
                .wrap(),
            );
        });
    });
}

fn small(ui: &mut egui::Ui, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            text,
            kit::size::CAPTION + 0.5,
            kit::REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

fn status(ui: &mut egui::Ui, sync: &SyncHost, view: &SyncView, now_ms: i64) {
    section(ui, tr!("Status"), None, |ui| {
        card(ui, |ui| {
            let (mut label, tone) = phase_label(view.phase);
            if matches!(view.phase, Phase::Error(_)) && view.schema_not_deployed() {
                label = tr!("iCloud isn't set up for this release yet").to_owned();
            }
            row(ui, tr!("Status"), |ui| {
                kit::status_badge(ui, &label, tone);
            });
            let last = view.last_send_ms.max(view.last_fetch_ms);
            if let Some(last) = last {
                kit::divider(ui);
                row(ui, tr!("Last synced"), |ui| {
                    ui.label(kit::text(
                        relative_time(now_ms, last),
                        kit::size::BODY,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                });
            }
            if view.pending > 0 {
                kit::divider(ui);
                row(ui, tr!("Waiting to upload"), |ui| {
                    ui.label(kit::text(
                        changes_text(view.pending),
                        kit::size::BODY,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                });
            }
            if let Some(name) = &view.device_name {
                kit::divider(ui);
                row(ui, tr!("This Mac"), |ui| {
                    ui.label(kit::text(
                        name,
                        kit::size::BODY,
                        kit::REGULAR,
                        theme::text_secondary(),
                    ));
                });
            }
            if view.environment.as_deref() == Some("Development") {
                kit::divider(ui);
                row(ui, tr!("iCloud environment"), |ui| {
                    kit::status_badge(ui, tr!("Development (test data)"), Tone::Warning);
                });
            }
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if kit::push_button(ui, None, tr!("Sync Now"), true).clicked() {
                sync.act(SyncAction::SyncNow);
            }
        });
        if let Some(error) = &view.last_error
            && matches!(view.phase, Phase::Error(_))
        {
            ui.add_space(8.0);
            if view.schema_not_deployed() {
                small(
                    ui,
                    tr!(
                        "iCloud refused the upload because this release's iCloud database has not been deployed to production yet. Nothing is lost: your changes keep waiting here and upload on their own once it is."
                    ),
                );
            } else {
                small(ui, error);
            }
        }
    });
}

/// Decisions that must not be missed sit at the top of the page.
fn prompts(ui: &mut egui::Ui, sync: &SyncHost, view: &SyncView) {
    let Some(prompt) = &view.prompt else { return };
    match prompt {
        SyncPrompt::ConfirmAccount => {
            kit::notice_card(
                ui,
                Icon::PersonCircle,
                kit::ACCENT,
                tr!("Use the Apple Account signed in on this Mac?"),
                Some(tr!(
                    "Nothing is read from or sent to iCloud until you agree. You will choose how to combine data next."
                )),
                None,
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if kit::push_button(ui, None, tr!("Use This Account"), true).clicked() {
                    sync.act(SyncAction::ConfirmAccount);
                }
                if kit::push_button(ui, None, tr!("Not Now"), true).clicked() {
                    sync.act(SyncAction::Disable);
                }
            });
        }
        SyncPrompt::Join(summary) => join_prompt(ui, sync, summary),
        SyncPrompt::RemoteDataDeleted => {
            kit::notice_card(
                ui,
                Icon::TriangleFill,
                kit::ORANGE,
                tr!("DegenView's data in iCloud was deleted"),
                Some(tr!(
                    "Another Mac deleted it. Everything on this Mac is still here."
                )),
                None,
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if kit::push_button(ui, None, tr!("Upload This Mac's Data Again"), true).clicked() {
                    sync.act(SyncAction::ResolveRemoteDeletion { reupload: true });
                }
                if kit::push_button(ui, None, tr!("Turn Sync Off"), true).clicked() {
                    sync.act(SyncAction::ResolveRemoteDeletion { reupload: false });
                }
            });
        }
        SyncPrompt::AccountChanged => {
            kit::notice_card(
                ui,
                Icon::TriangleFill,
                kit::ORANGE,
                tr!("A different Apple Account is signed in"),
                Some(tr!(
                    "Nothing from this Mac has been sent to it. Choose what to do with your data here."
                )),
                None,
            );
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if kit::push_button(ui, None, tr!("Keep Local Only"), true).clicked() {
                    sync.act(SyncAction::ResolveAccount(AccountChoice::KeepLocalOnly));
                }
                if kit::push_button(ui, None, tr!("Merge Into This Account"), true).clicked() {
                    sync.act(SyncAction::ResolveAccount(
                        AccountChoice::MergeIntoThisAccount,
                    ));
                }
                if kit::push_button(ui, None, tr!("Use This Account's Data"), true).clicked() {
                    sync.act(SyncAction::ResolveAccount(
                        AccountChoice::UseThisAccountsData,
                    ));
                }
            });
            ui.add_space(4.0);
            small(
                ui,
                tr!(
                    "Using the other account's data first saves a copy of this Mac's data that you can restore. Nothing is deleted from either account."
                ),
            );
        }
    }
    ui.add_space(14.0);
}

fn join_prompt(ui: &mut egui::Ui, sync: &SyncHost, summary: &JoinSummary) {
    if summary.cloud_is_empty() {
        kit::notice_card(
            ui,
            Icon::Cycle,
            kit::ACCENT,
            tr!("iCloud has no DegenView data yet"),
            Some(&tr!(
                "This Mac's data ({data}) will be uploaded so your other Macs can have it.",
                data = counts_text(&summary.local)
            )),
            None,
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if kit::push_button(ui, None, tr!("Start Syncing"), true).clicked() {
                sync.act(SyncAction::ChooseJoin(JoinMode::Merge));
            }
            if kit::push_button(ui, None, tr!("Don't Sync"), true).clicked() {
                sync.act(SyncAction::ChooseJoin(JoinMode::KeepLocalOnly));
            }
        });
        return;
    }
    let macs = summary.cloud_devices.len();
    kit::notice_card(
        ui,
        Icon::Cycle,
        kit::ACCENT,
        tr!("iCloud already has DegenView data"),
        Some(&if macs > 0 {
            tr_n!(
                macs,
                "iCloud has {cloud} from {count} Mac. This Mac has {local}.",
                "iCloud has {cloud} from {count} Macs. This Mac has {local}.",
                cloud = counts_text(&summary.cloud),
                local = counts_text(&summary.local)
            )
        } else {
            tr!(
                "iCloud has {cloud}. This Mac has {local}.",
                cloud = counts_text(&summary.cloud),
                local = counts_text(&summary.local)
            )
        }),
        None,
    );
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        if kit::push_button(ui, None, tr!("Merge (Recommended)"), true).clicked() {
            sync.act(SyncAction::ChooseJoin(JoinMode::Merge));
        }
        if kit::push_button(ui, None, tr!("Use iCloud's Data"), true).clicked() {
            sync.act(SyncAction::ChooseJoin(JoinMode::UseCloud));
        }
        if kit::push_button(ui, None, tr!("Don't Sync"), true).clicked() {
            sync.act(SyncAction::ChooseJoin(JoinMode::KeepLocalOnly));
        }
    });
    ui.add_space(4.0);
    small(
        ui,
        tr!(
            "Merge keeps everything from both. Using iCloud's data replaces this Mac's watchlists, layouts and templates after saving a copy you can restore; scripts, alerts, portfolios and paper accounts are always merged."
        ),
    );
}

fn changes_text(count: usize) -> String {
    tr_n!(count, "{count} change", "{count} changes")
}

fn held_title(count: usize) -> String {
    tr_n!(
        count,
        "{count} item was deleted at once",
        "{count} items were deleted at once"
    )
}

fn too_large_title(count: usize) -> String {
    tr_n!(
        count,
        "{count} item is too large to sync",
        "{count} items are too large to sync"
    )
}

fn too_large_detail(count: usize) -> &'static str {
    if count == 1 {
        tr!(
            "It stays on this Mac. Shortening a very long Pine script or a long trading history usually fixes it."
        )
    } else {
        tr!(
            "They stay on this Mac. Shortening a very long Pine script or a long trading history usually fixes it."
        )
    }
}

fn attention(ui: &mut egui::Ui, sync: &SyncHost, view: &SyncView) {
    if view.held > 0 {
        ui.add_space(10.0);
        kit::notice_card(
            ui,
            Icon::TriangleFill,
            kit::ORANGE,
            &held_title(view.held),
            Some(tr!("Delete them from iCloud and your other Macs too?")),
            None,
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if kit::push_button(ui, None, tr!("Delete Everywhere"), true).clicked() {
                sync.act(SyncAction::ConfirmHeldDeletes);
            }
            if kit::push_button(ui, None, tr!("Keep on Other Macs"), true).clicked() {
                sync.act(SyncAction::KeepHeldDeletes);
            }
        });
    }
    if view.blocked > 0 {
        ui.add_space(10.0);
        kit::notice_card(
            ui,
            Icon::TriangleFill,
            kit::ORANGE,
            &too_large_title(view.blocked),
            Some(too_large_detail(view.blocked)),
            None,
        );
    }
}

fn conflicts(ui: &mut egui::Ui, sync: &SyncHost, view: &SyncView, now_ms: i64) {
    let groups = conflict_groups(&view.conflicts);
    if groups.is_empty() {
        return;
    }
    section(
        ui,
        tr!("Changed on two Macs"),
        Some(tr!(
            "Nothing was lost: both versions were kept. Delete the copies you don't need, then dismiss these."
        )),
        |ui| {
            card(ui, |ui| {
                for (index, group) in groups.iter().enumerate() {
                    if index > 0 {
                        kit::divider(ui);
                    }
                    if conflict_row(ui, group, now_ms) {
                        sync.act(SyncAction::DismissConflicts(Some(group.kind.clone())));
                    }
                }
            });
            if groups.len() > 1 || groups[0].count > 1 {
                ui.add_space(10.0);
                if kit::push_button(ui, None, tr!("Dismiss All"), true).clicked() {
                    sync.act(SyncAction::DismissConflicts(None));
                }
            }
        },
    );
}

fn conflict_row(ui: &mut egui::Ui, group: &ConflictGroup, now_ms: i64) -> bool {
    let mut dismissed = false;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            dismissed = kit::push_button(ui, None, tr!("Dismiss"), true).clicked();
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(kit::text(
                        conflict_title(&group.kind, group.count),
                        kit::size::SUBHEADLINE + 1.0,
                        kit::SEMIBOLD,
                        theme::text_primary(),
                    ));
                    ui.add(
                        egui::Label::new(kit::text(
                            conflict_detail(&group.kind),
                            kit::size::CAPTION + 0.5,
                            kit::REGULAR,
                            theme::text_secondary(),
                        ))
                        .wrap(),
                    );
                    ui.label(kit::text(
                        tr!(
                            "Latest {when}",
                            when = relative_time(now_ms, group.newest_ms)
                        ),
                        kit::size::CAPTION,
                        kit::REGULAR,
                        theme::text_tertiary(),
                    ));
                });
            });
        });
    });
    dismissed
}

fn categories(ui: &mut egui::Ui, sync: &SyncHost, view: &SyncView) {
    section(
        ui,
        tr!("What syncs"),
        Some(tr!("Turn off anything you want to keep on this Mac only.")),
        |ui| {
            card(ui, |ui| {
                for (index, (category, on)) in view.categories.iter().enumerate() {
                    if index > 0 {
                        kit::divider(ui);
                    }
                    row(ui, category.title(), |ui| {
                        let mut value = *on;
                        if card::switch(ui, &mut value) {
                            sync.act(SyncAction::SetCategory(*category, value));
                        }
                    });
                }
            });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_phase_has_a_calm_label() {
        let phases = [
            Phase::Off,
            Phase::CheckingAccount,
            Phase::NeedsSetup,
            Phase::AwaitingJoin,
            Phase::Ready,
            Phase::Syncing,
            Phase::UpToDate,
            Phase::WaitingForNetwork,
            Phase::WaitingForAccount,
            Phase::Paused(PauseReason::AccountChanged),
            Phase::Paused(PauseReason::RemoteDataDeleted),
            Phase::NeedsAttention,
            Phase::Error(ErrorKind::Quota),
        ];
        for phase in phases {
            let (label, _) = phase_label(phase);
            assert!(!label.is_empty());
        }
        assert_eq!(phase_label(Phase::UpToDate).1, Tone::Good);
        assert_eq!(
            phase_label(Phase::WaitingForNetwork).1,
            Tone::Neutral,
            "being offline is not an error"
        );
        assert_eq!(phase_label(Phase::Error(ErrorKind::Quota)).1, Tone::Bad);
        assert_eq!(
            phase_label(Phase::AwaitingJoin).1,
            Tone::Warning,
            "a decision is waiting"
        );
    }

    #[test]
    fn counts_read_naturally() {
        assert_eq!(counts_text(&Counts::default()), "nothing yet");
        let counts = Counts {
            watchlists: 3,
            layouts: 1,
            scripts: 2,
            ..Default::default()
        };
        assert_eq!(
            counts_text(&counts),
            "3 watchlists, 1 layout, and 2 scripts"
        );
    }

    fn conflict(id: i64, kind: &str, created_ms: i64) -> ConflictSummary {
        ConflictSummary {
            id,
            entity_type: "paperaccount".into(),
            sync_id: id.to_string(),
            kind: kind.into(),
            copy_sync_id: None,
            created_ms,
        }
    }

    #[test]
    fn many_conflicts_of_one_kind_become_one_line_newest_first() {
        let groups = conflict_groups(&[
            conflict(1, "layout", 100),
            conflict(2, "paper", 200),
            conflict(3, "paper", 500),
            conflict(4, "paper", 300),
        ]);
        assert_eq!(
            groups,
            [
                ConflictGroup {
                    kind: "paper".into(),
                    count: 3,
                    newest_ms: 500
                },
                ConflictGroup {
                    kind: "layout".into(),
                    count: 1,
                    newest_ms: 100
                },
            ]
        );
        assert!(conflict_groups(&[]).is_empty());
    }

    #[test]
    fn conflict_lines_read_naturally_and_say_where_the_copy_is() {
        assert_eq!(conflict_title("paper", 1), "1 paper trading account");
        assert_eq!(conflict_title("paper", 7), "7 paper trading accounts");
        assert_eq!(conflict_title("script", 2), "2 Pine scripts");
        assert_eq!(conflict_title("something new", 3), "3 items");
        for kind in ["paper", "layout", "script"] {
            assert!(conflict_detail(kind).contains("conflict from"), "{kind}");
        }
        assert!(conflict_detail("paper").contains("Delete Account"));
        assert!(conflict_detail("something new").contains("Both versions were kept"));
    }

    #[test]
    fn counts_in_the_status_read_in_the_singular_for_one() {
        assert_eq!(changes_text(1), "1 change");
        assert_eq!(changes_text(5572), "5572 changes");
        assert_eq!(held_title(1), "1 item was deleted at once");
        assert_eq!(held_title(6), "6 items were deleted at once");
        assert_eq!(too_large_title(1), "1 item is too large to sync");
        assert_eq!(too_large_title(3), "3 items are too large to sync");
        assert!(too_large_detail(1).starts_with("It stays"));
        assert!(too_large_detail(2).starts_with("They stay"));
    }

    #[test]
    fn deleting_icloud_data_needs_the_word_typed() {
        assert!(!delete_confirmed(""));
        assert!(!delete_confirmed("del"));
        assert!(!delete_confirmed("yes"));
        assert!(delete_confirmed("delete"));
        assert!(delete_confirmed("  Delete "));
    }

    #[test]
    fn the_page_states_what_never_syncs() {
        for word in ["value history", "secrets", "API keys", "MCP"] {
            assert!(not_synced().contains(word), "{word}");
        }
        assert!(privacy().contains("private iCloud storage"));
        assert!(
            !privacy().to_lowercase().contains("end-to-end"),
            "no unverified claim"
        );
    }

    fn ready_view() -> SyncView {
        let mut view = SyncView::initial(None);
        view.enabled = true;
        view.phase = Phase::UpToDate;
        view
    }

    #[test]
    fn deleting_is_offered_only_where_it_means_something() {
        assert_eq!(delete_offer(&ready_view()), DeleteOffer::Ready);
        for phase in [
            Phase::Ready,
            Phase::Syncing,
            Phase::NeedsAttention,
            Phase::Error(ErrorKind::Quota),
        ] {
            let mut view = ready_view();
            view.phase = phase;
            assert_eq!(delete_offer(&view), DeleteOffer::Ready, "{phase:?}");
        }
        for phase in [
            Phase::Off,
            Phase::CheckingAccount,
            Phase::NeedsSetup,
            Phase::AwaitingJoin,
            Phase::Paused(PauseReason::AccountChanged),
            Phase::Paused(PauseReason::RemoteDataDeleted),
        ] {
            let mut view = ready_view();
            view.phase = phase;
            assert_eq!(delete_offer(&view), DeleteOffer::Hidden, "{phase:?}");
        }
        let mut off = ready_view();
        off.enabled = false;
        assert_eq!(delete_offer(&off), DeleteOffer::Hidden);
        let mut asking = ready_view();
        asking.prompt = Some(SyncPrompt::ConfirmAccount);
        assert_eq!(
            delete_offer(&asking),
            DeleteOffer::Hidden,
            "a pending decision comes first"
        );
    }

    #[test]
    fn deleting_waits_with_a_reason_when_icloud_cannot_be_reached() {
        let mut view = ready_view();
        view.phase = Phase::WaitingForNetwork;
        assert!(
            matches!(delete_offer(&view), DeleteOffer::Waiting(why) if why.contains("internet"))
        );
        view.phase = Phase::WaitingForAccount;
        assert!(
            matches!(delete_offer(&view), DeleteOffer::Waiting(why) if why.contains("Sign in"))
        );
    }

    fn draw_view(view: &SyncView) {
        let store = std::sync::Arc::new(std::sync::Mutex::new(
            crate::store::Store::open_in_memory().unwrap(),
        ));
        let host = SyncHost::new(
            store,
            None,
            None,
            std::env::temp_dir().join("degenview-ui-sync-draw"),
            std::sync::Arc::new(|| {}),
        );
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 1400.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| show(ui, &host, view, 0));
        out.textures_delta.clear();
    }

    #[test]
    fn every_state_of_the_delete_card_draws() {
        draw_view(&ready_view());
        let mut deleting = ready_view();
        deleting.deleting = true;
        draw_view(&deleting);
        let mut failed = ready_view();
        failed.delete_error = Some("DegenView couldn't reach iCloud.".into());
        draw_view(&failed);
        let mut offline = ready_view();
        offline.phase = Phase::WaitingForNetwork;
        draw_view(&offline);
        let mut done = ready_view();
        done.enabled = false;
        done.phase = Phase::Off;
        done.notice = Some(SyncNotice::CloudDeleted);
        draw_view(&done);
    }

    #[test]
    fn the_dialog_draws_and_its_typed_text_never_outlives_it() {
        let ctx = egui::Context::default();
        let raw = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 900.0),
            )),
            ..Default::default()
        };
        let mut outcome = None;
        let mut out = ctx.run_ui(raw(), |ui| {
            outcome = delete_dialog(ui.ctx());
        });
        out.textures_delta.clear();
        assert_eq!(outcome, None, "opening it asks for nothing");
    }

    /// A picture of the delete dialog, for a person to look at.
    #[test]
    #[ignore = "writes images for a person to look at"]
    fn gallery_of_the_delete_dialog() {
        use crate::ui::render_tests::{Screen, gallery_dir};
        if gallery_dir().is_none() {
            return;
        }
        let _restore = theme::RestoreDefaultTheme;
        for light in [false, true] {
            let mut screen = Screen::new(egui::vec2(560.0, 520.0));
            screen.ctx.set_theme(if light {
                egui::ThemePreference::Light
            } else {
                egui::ThemePreference::Dark
            });
            let mut last = None;
            for _ in 0..5 {
                last = Some(screen.run(Vec::new(), |ui| {
                    theme::sync(ui.ctx());
                    delete_dialog(ui.ctx());
                }));
            }
            screen.save(
                &format!(
                    "dialog-icloud-delete-{}",
                    if light { "light" } else { "dark" }
                ),
                last.expect("ran"),
            );
        }
    }

    fn draw(host: &SyncHost) {
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(700.0, 1200.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(raw, |ui| body(ui, host, 0));
        out.textures_delta.clear();
    }

    #[test]
    fn the_page_draws_when_icloud_is_unavailable_and_asks_for_nothing() {
        let store = std::sync::Arc::new(std::sync::Mutex::new(
            crate::store::Store::open_in_memory().unwrap(),
        ));
        let host = SyncHost::new(
            store.clone(),
            None,
            None,
            std::env::temp_dir().join("degenview-ui-sync"),
            std::sync::Arc::new(|| {}),
        );
        draw(&host);
        host.tick();
        assert!(!store.lock().unwrap().sync_enabled());
        assert!(host.view().unavailable.is_some());
    }
}
