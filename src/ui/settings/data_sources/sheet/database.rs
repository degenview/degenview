//! The first step for a database: where it is and what to ask it.

use super::request::multiline;
use super::{Sheet, advanced_toggle, found, note, pick, text_field};
use crate::i18n::tr;
use crate::model::custom::{DatabaseForm, EngineKind, Form};
use crate::ui::icons::Icon;
use crate::ui::kit;
use crate::ui::settings::data_sources::Action;
use crate::ui::settings::window::{card, row, status_message};
use degenview_data::database::is_local;
use eframe::egui;

pub(super) fn step(ui: &mut egui::Ui, open: &mut Sheet, actions: &mut Vec<Action>) {
    note(
        ui,
        tr!("A query of your own, asked again and again. DegenView only ever reads."),
    );
    let editing = open
        .from
        .as_ref()
        .is_some_and(|from| from.editing.is_some());
    if open.from.is_some() && !editing {
        note(
            ui,
            tr!("The columns and symbols come from the saved setup."),
        );
    }
    let Some(Form::Database(form)) = &mut open.form else {
        return;
    };
    card(ui, |ui| {
        row(ui, tr!("Database"), |ui| {
            let engines = EngineKind::ALL.map(|engine| {
                let name = match engine {
                    EngineKind::Sqlite => "SQLite",
                    EngineKind::Postgres => "PostgreSQL",
                };
                (engine, name.to_owned())
            });
            if let Some(engine) = pick(ui, &engines, &form.engine) {
                form.engine = engine;
            }
        });
        match form.engine {
            EngineKind::Sqlite => file(ui, form, open.looking, actions),
            EngineKind::Postgres => server(ui, form, editing),
        }
    });
    multiline(
        ui,
        "data-source-query",
        tr!("Query"),
        "SELECT time, price FROM trades\nWHERE time >= {since_iso}\nORDER BY time",
        &mut form.query,
    );
    note(
        ui,
        &tr!(
            "With {placeholder} only what is new is asked for. Order the rows oldest first.",
            placeholder = "{since} {since_ms} {since_iso}"
        ),
    );
    let typed = !form.query.trim().is_empty();
    ui.horizontal(|ui| {
        if kit::push_button(ui, None, tr!("Test query"), !open.looking && typed).clicked() {
            actions.push(Action::TestRequest);
        }
        if !editing
            && kit::push_button(ui, None, tr!("Use a saved setup…"), !open.looking).clicked()
        {
            actions.push(Action::ChooseSetup);
        }
        if open.looking {
            ui.add(kit::loading::LoadingIndicator::new().size(14.0));
        }
    });
    if let Some(problem) = &open.problem {
        status_message(ui, problem, true);
    }
    if advanced_toggle(ui, &mut open.advanced)
        && let Some(Form::Database(form)) = &mut open.form
    {
        card(ui, |ui| advanced(ui, form));
    }
    if open.tested()
        && let Some(draft) = &open.draft
    {
        found(ui, draft);
    }
}

fn file(ui: &mut egui::Ui, form: &mut DatabaseForm, looking: bool, actions: &mut Vec<Action>) {
    text_field(
        ui,
        "data-source-database-path",
        tr!("Database file"),
        None,
        "/Users/…/prices.db",
        &mut form.path,
    );
    if kit::push_button(ui, Some(Icon::Folder), tr!("Choose file…"), !looking).clicked() {
        actions.push(Action::ChooseDatabase);
    }
}

fn server(ui: &mut egui::Ui, form: &mut DatabaseForm, editing: bool) {
    // Two to a row, so that the query below is in sight.
    ui.columns(2, |columns| {
        text_field(
            &mut columns[0],
            "data-source-host",
            tr!("Server"),
            None,
            "db.example.com",
            &mut form.host,
        );
        text_field(
            &mut columns[1],
            "data-source-port",
            tr!("Port"),
            None,
            "5432",
            &mut form.port,
        );
    });
    ui.columns(2, |columns| {
        text_field(
            &mut columns[0],
            "data-source-database",
            tr!("Database name"),
            None,
            "",
            &mut form.database,
        );
        text_field(
            &mut columns[1],
            "data-source-user",
            tr!("User name"),
            Some(tr!("Best one that may only read.")),
            "",
            &mut form.user,
        );
    });
    row(ui, tr!("Sign in with a password"), |ui| {
        kit::switch(ui, &mut form.signs_in, tr!("Sign in with a password"));
    });
    if form.signs_in {
        let server = form.host.trim();
        let mut hint = if server.is_empty() {
            tr!("Kept in the system's password storage.").to_owned()
        } else {
            tr!(
                "Kept in the system's password storage and sent only to {server}.",
                server = server
            )
        };
        if editing {
            hint.push(' ');
            hint.push_str(tr!("Leave empty to keep the stored one."));
        }
        ui.scope(|ui| {
            kit::field(
                ui,
                "data-source-password",
                tr!("Password"),
                Some(&hint),
                "",
                &mut form.password.0,
                true,
            )
        });
    }
    let host = form.host.trim();
    if !host.is_empty() && !is_local(host) {
        let title = tr!("Allow an unencrypted connection");
        row(ui, title, |ui| {
            kit::switch(ui, &mut form.allow_plain, title);
        });
        if form.allow_plain {
            note(
                ui,
                tr!(
                    "Anyone between this computer and the server can read what is sent, keys included."
                ),
            );
        }
    }
}

fn advanced(ui: &mut egui::Ui, form: &mut DatabaseForm) {
    text_field(
        ui,
        "data-source-poll",
        tr!("Check every (seconds)"),
        None,
        "60",
        &mut form.every_secs,
    );
    text_field(
        ui,
        "data-source-from",
        tr!("First read starts at"),
        Some(&tr!(
            "A date, used for {placeholder} until there is data.",
            placeholder = "{since}"
        )),
        "2024-01-01",
        &mut form.from,
    );
}
