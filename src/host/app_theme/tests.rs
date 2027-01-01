use super::*;
use crate::host::testing::{asked, rest, two_windows};
use crate::model::app_theme::{CustomTheme, SLOTS_KEY};
use crate::ui::theme::RestoreDefaultTheme;

const NORD: AppThemeRef = AppThemeRef::BuiltIn(AppBuiltIn::Nord);

fn loaded(store: &Store) -> AppThemeHost {
    AppThemeHost::new(store.load_app_themes())
}

fn worn(color: AppColor) -> egui::Color32 {
    theme::color(color)
}

fn built_in(theme: AppBuiltIn, color: AppColor) -> egui::Color32 {
    let color = theme.color(color);
    egui::Color32::from_rgb(color.r, color.g, color.b)
}

#[test]
fn a_picked_theme_is_worn_at_once_and_after_a_restart() {
    let _theme = RestoreDefaultTheme;
    let store = Store::open_in_memory().expect("open");
    let ctx = egui::Context::default();
    let host = loaded(&store);
    theme::install(&ctx, AppTheme::Dark);
    host.attach(&ctx);
    host.select(NORD);
    assert_eq!(
        worn(AppColor::Background),
        built_in(AppBuiltIn::Nord, AppColor::Background)
    );
    assert_eq!(
        ctx.style_of(egui::Theme::Dark).visuals.panel_fill,
        worn(AppColor::Background)
    );
    host.flush(&store);

    let again = loaded(&store);
    assert_eq!(again.view().dark, NORD);
    assert_eq!(again.view().mode, AppTheme::Dark);
}

#[test]
fn a_light_theme_switches_the_appearance_and_leaves_the_dark_slot() {
    let _theme = RestoreDefaultTheme;
    let host = AppThemeHost::default();
    host.select(NORD);
    host.select(AppThemeRef::BuiltIn(AppBuiltIn::SolarizedLight));
    let view = host.view();
    assert_eq!(view.mode, AppTheme::Light);
    assert_eq!(view.dark, NORD);
    assert_eq!(view.light, AppThemeRef::BuiltIn(AppBuiltIn::SolarizedLight));
}

#[test]
fn a_change_from_elsewhere_is_counted_and_this_macs_own_are_not() {
    let _theme = RestoreDefaultTheme;
    let store = Store::open_in_memory().expect("open");
    let host = loaded(&store);
    let id = host.create("Night", NORD).expect("made");
    host.flush(&store);
    host.reload(&store);
    assert_eq!(host.view().arrivals.get(&id), None);

    let other = loaded(&store);
    other.rename(id, "Dusk").expect("renamed");
    other.flush(&store);
    host.reload(&store);
    assert_eq!(host.view().arrivals.get(&id), Some(&1));
}

#[test]
fn saving_waits_for_the_last_change() {
    let _theme = RestoreDefaultTheme;
    let store = Store::open_in_memory().expect("open");
    let host = loaded(&store);
    let id = host.create("Mine", NORD).expect("made");
    host.set_color(id, AppColor::Up, Rgba::hex(0x00FF00))
        .expect("set");
    host.tick(&store, Instant::now());
    assert!(store.load_app_themes().book.saved().is_empty());
    host.tick(&store, Instant::now() + SAVE_DELAY);
    let saved = store.load_app_themes();
    assert_eq!(saved.book.saved().len(), 1);
    assert!(saved.slots.dark == Some(AppThemeRef::Custom(id)));
}

#[test]
fn a_save_that_failed_is_tried_again_after_the_same_pause() {
    let _theme = RestoreDefaultTheme;
    let store = Store::open_in_memory().expect("open");
    let host = loaded(&store);
    host.create("Mine", NORD).expect("made");
    store
        .raw_connection()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON app_theme BEGIN SELECT RAISE(ABORT, 'full'); END",
        )
        .unwrap();
    let failed_at = Instant::now() + SAVE_DELAY;
    host.tick(&store, failed_at);
    assert!(host.view().notice.is_some());
    store
        .raw_connection()
        .execute_batch("DROP TRIGGER refuse")
        .unwrap();
    host.tick(&store, failed_at + SAVE_DELAY / 2);
    assert!(store.load_app_themes().book.saved().is_empty(), "too soon");
    host.tick(&store, failed_at + SAVE_DELAY);
    assert_eq!(store.load_app_themes().book.saved().len(), 1);
    assert_eq!(host.view().notice, None);
}

#[test]
fn deleting_the_worn_theme_wears_the_built_in() {
    let _theme = RestoreDefaultTheme;
    let store = Store::open_in_memory().expect("open");
    let host = loaded(&store);
    let id = host.create("Mine", NORD).expect("made");
    host.flush(&store);
    host.delete(id).expect("deleted");
    assert_eq!(host.view().dark, AppThemeRef::BuiltIn(AppBuiltIn::Dark));
    assert_eq!(
        worn(AppColor::Background),
        built_in(AppBuiltIn::Dark, AppColor::Background)
    );
    host.flush(&store);
    assert!(
        !store
            .setting::<serde_json::Value>(SLOTS_KEY)
            .expect("saved")
            .as_object()
            .expect("an object")
            .contains_key("dark")
    );
}

#[test]
fn what_sync_wrote_survives_the_save_of_an_unsaved_change() {
    let _theme = RestoreDefaultTheme;
    let store = Store::open_in_memory().expect("open");
    let host = loaded(&store);
    let mine = host.create("Mine", NORD).expect("made");
    let gone = host.create("Gone", NORD).expect("made");
    host.flush(&store);

    // Changes here, not saved yet.
    host.set_color(mine, AppColor::Up, Rgba::hex(0x00FF00))
        .expect("set");
    host.delete(gone).expect("deleted");
    // Sync adds a theme and picks one for the light appearance.
    let mut themes = store.load_app_themes().book.saved().to_vec();
    themes.push(CustomTheme {
        id: 5_000,
        name: "Theirs".into(),
        ..themes[0].clone()
    });
    store.replace_app_themes(&themes).expect("written");
    let mut slots = store.load_app_themes().slots;
    let paper = AppThemeRef::BuiltIn(AppBuiltIn::SolarizedLight);
    slots.set(true, paper);
    store.set_app_theme_slots(&slots).expect("written");

    // Saved with or without a reload in between, both Macs' changes are kept.
    host.flush(&store);
    let saved = store.load_app_themes();
    let names: Vec<_> = saved.book.saved().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["Mine", "Theirs"]);
    assert_eq!(saved.book.get(mine).unwrap().override_count(), 1);
    assert_eq!(saved.slots.light, Some(paper));
    assert_eq!(host.view().customs.len(), 2);
}

#[test]
fn a_reload_takes_what_sync_wrote_under_unsaved_changes() {
    let _theme = RestoreDefaultTheme;
    let store = Store::open_in_memory().expect("open");
    let host = loaded(&store);
    let mut slots = AppThemeSlots::default();
    slots.set(false, NORD);
    store.set_app_theme_slots(&slots).expect("written");
    host.reload(&store);
    assert_eq!(host.view().dark, NORD);

    let midnight = AppThemeRef::BuiltIn(AppBuiltIn::Midnight);
    host.select(midnight);
    host.reload(&store);
    assert_eq!(host.view().dark, midnight);
}

#[test]
fn a_placeholder_host_never_undoes_what_is_worn() {
    let _theme = RestoreDefaultTheme;
    let host = AppThemeHost::default();
    host.select(NORD);
    let _placeholder = AppThemeHost::default();
    assert_eq!(
        worn(AppColor::Background),
        built_in(AppBuiltIn::Nord, AppColor::Background)
    );
}

#[test]
fn themes_that_changed_outside_a_window_reach_every_open_one() {
    let _theme = RestoreDefaultTheme;
    let store = Store::open_in_memory().expect("open");
    let ctx = two_windows();
    let host = loaded(&store);
    host.attach(&ctx);
    rest(&ctx, true);

    // As after iCloud Sync.
    host.reload(&store);
    assert_eq!(asked(&ctx), [true, true]);
    rest(&ctx, true);

    host.select(NORD);
    assert_eq!(asked(&ctx), [true, true]);
    rest(&ctx, true);

    // The save a moment later, and nothing after it: a wake that went on would keep every
    // window drawing.
    let due = Instant::now() + SAVE_DELAY;
    host.tick(&store, due);
    assert_eq!(asked(&ctx), [true, true]);
    rest(&ctx, true);
    host.tick(&store, due + SAVE_DELAY);
    assert_eq!(asked(&ctx), [false, false]);
}

#[test]
fn what_cannot_be_done_to_a_theme_is_said_in_these_words() {
    let _theme = RestoreDefaultTheme;
    let store = Store::open_in_memory().expect("open");
    let host = loaded(&store);
    host.create("Mine", NORD).expect("made");
    let taken = host.create(" mine ", NORD).unwrap_err();
    assert_eq!(taken.to_string(), "A theme with that name already exists.");
    let gone = "That theme no longer exists.";
    assert_eq!(host.delete(7).unwrap_err().to_string(), gone);
    assert_eq!(
        host.export(AppThemeRef::Custom(7)).unwrap_err().to_string(),
        gone
    );
    let unsaved = host
        .save_file(AppThemeRef::Custom(7))
        .err()
        .expect("nothing to save");
    assert_eq!(unsaved.to_string(), gone);
    assert_eq!(
        host.import("nope").unwrap_err().to_string(),
        "That file is not valid JSON."
    );

    // A stored theme that cannot be read: no change is taken, and the store's reason is given.
    host.flush(&store);
    store
        .raw_connection()
        .execute("UPDATE app_theme SET payload = '{broken'", [])
        .unwrap();
    let host = loaded(&store);
    let refused = host.create("Another", NORD).unwrap_err().to_string();
    assert!(
        refused.starts_with("A saved theme could not be read (")
            && refused.ends_with("), so changes to themes are not saved."),
        "{refused}"
    );
    assert_eq!(host.view().unwritable, Some(refused));
}
