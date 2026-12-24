//! Custom app themes and the theme of each appearance across two Macs.

use super::apply::{outbox_len, pair, rows, settle};
use super::core::{Raw, raw};
use crate::host::app_theme::AppThemeHost;
use crate::model::app_theme::{AppBuiltIn, AppColor, AppThemeRef, AppThemeSlots, SLOTS_KEY};
use crate::model::editor_theme::Rgba;
use crate::ui::theme::{AppTheme, RestoreDefaultTheme, THEME_KEY};
use serde_json::json;

fn host(mac: &super::core::Mac) -> AppThemeHost {
    AppThemeHost::new(mac.store.lock().unwrap().load_app_themes())
}

#[test]
fn a_custom_theme_and_its_choice_reach_the_other_mac() {
    let _theme = RestoreDefaultTheme;
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let on_a = host(&a);
    let id = on_a
        .create("Night", AppThemeRef::BuiltIn(AppBuiltIn::Nord))
        .expect("made");
    on_a.set_color(id, AppColor::Up, Rgba::hex(0x00FF00))
        .expect("set");
    on_a.flush(&a.store.lock().unwrap());
    settle(&mut a, &mut b);
    assert_eq!(outbox_len(&a) + outbox_len(&b), 0, "nothing echoes back");

    let view = host(&b).view();
    assert_eq!(view.dark, AppThemeRef::Custom(id));
    assert_eq!(view.mode, AppTheme::Dark);
    assert_eq!(view.customs.len(), 1);
    assert_eq!(view.customs[0].override_count(), 1);

    // A delete travels, and the other Mac wears the built-in.
    on_a.delete(id).expect("deleted");
    on_a.flush(&a.store.lock().unwrap());
    settle(&mut a, &mut b);
    assert!(rows(&b, "app_theme").is_empty());
    assert_eq!(host(&b).view().dark, AppThemeRef::BuiltIn(AppBuiltIn::Dark));
}

#[test]
fn a_choice_that_arrives_before_its_theme_is_kept() {
    let _theme = RestoreDefaultTheme;
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let mut slots = AppThemeSlots::default();
    slots.set(false, AppThemeRef::Custom(2_000));
    {
        let store = a.store.lock().unwrap();
        store.set_setting(SLOTS_KEY, &slots).unwrap();
        store.set_setting(THEME_KEY, &AppTheme::Dark).unwrap();
    }
    settle(&mut a, &mut b);
    let on_b = host(&b);
    assert_eq!(on_b.view().dark, AppThemeRef::BuiltIn(AppBuiltIn::Dark));
    on_b.flush(&b.store.lock().unwrap());

    a.store
        .lock()
        .unwrap()
        .replace_documents(
            "app_theme",
            &[Raw(
                json!({"id": 2000, "name": "Night", "base": "builtin.nord"}),
            )],
        )
        .unwrap();
    settle(&mut a, &mut b);
    on_b.reload(&b.store.lock().unwrap());
    assert_eq!(on_b.view().dark, AppThemeRef::Custom(2_000));
}

#[test]
fn a_record_that_is_not_a_theme_is_kept_not_applied() {
    let (cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    for (name, payload) in [
        ("app_theme.5", json!({"id": 5, "name": "Pretends"})),
        ("app_theme.2000", json!({"id": 2000})),
        ("app_theme.2001", json!({"id": 9, "name": "Mismatch"})),
    ] {
        cloud.put_from_elsewhere(raw(name, &payload, 1, 1, "Z"), "Z");
    }
    settle(&mut a, &mut b);
    assert!(rows(&b, "app_theme").is_empty());
    let kept = b.store.lock().unwrap().inbox().unwrap();
    assert_eq!(
        kept.iter()
            .filter(|record| record.record_name.starts_with("app_theme."))
            .count(),
        3,
        "{kept:?}"
    );
}

#[test]
fn an_unsaved_delete_keeps_a_theme_the_other_mac_changed() {
    let _theme = RestoreDefaultTheme;
    let (_cloud, mut a, mut b) = pair();
    a.core.start();
    b.core.start();
    let on_a = host(&a);
    let nord = AppThemeRef::BuiltIn(AppBuiltIn::Nord);
    let id = on_a.create("Night", nord).unwrap();
    on_a.flush(&a.store.lock().unwrap());
    settle(&mut a, &mut b);

    let on_b = host(&b);
    on_b.delete(id).unwrap();
    on_a.rename(id, "Kept").unwrap();
    on_a.flush(&a.store.lock().unwrap());
    settle(&mut a, &mut b);
    on_b.flush(&b.store.lock().unwrap());
    settle(&mut a, &mut b);

    for mac in [&a, &b] {
        let themes = mac.store.lock().unwrap().load_app_themes();
        let names: Vec<_> = themes.book.saved().iter().map(|t| &t.name).collect();
        assert_eq!(names, ["Kept"]);
    }
}
