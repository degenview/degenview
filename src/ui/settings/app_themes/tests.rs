use super::*;
use crate::store::Store;
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::settings::window::{SIDEBAR_WIDTH, WINDOW_SIZE};
use crate::ui::theme::RestoreDefaultTheme;

/// The page's room in the Settings window: the window less its sidebar.
const CONTENT: Vec2 = Vec2::new(WINDOW_SIZE.x - SIDEBAR_WIDTH, WINDOW_SIZE.y);

const NORD: AppThemeRef = AppThemeRef::BuiltIn(AppBuiltIn::Nord);

struct Rig {
    screen: Screen,
    state: State,
    host: AppThemeHost,
}

impl Rig {
    fn new(size: Vec2) -> Self {
        let screen = Screen::new(size);
        let host = AppThemeHost::default();
        theme::install(&screen.ctx, AppTheme::Dark);
        host.attach(&screen.ctx);
        Self {
            screen,
            state: State::default(),
            host,
        }
    }

    fn settle(&mut self) -> egui::FullOutput {
        let Self {
            screen,
            state,
            host,
        } = self;
        let mut draw = || {
            screen.run(Vec::new(), |ui| {
                page(ui, SettingsSection::Appearance, state, host, |_| {});
            })
        };
        for _ in 0..3 {
            draw();
        }
        draw()
    }
}

#[test]
fn the_tiles_are_system_then_the_built_ins_then_your_own() {
    let _theme = RestoreDefaultTheme;
    let host = AppThemeHost::default();
    let id = host.create("Mine", NORD).expect("made");
    let view = host.view();
    let tiles = tiles(&view);
    assert_eq!(tiles[0].theme, None);
    assert_eq!(tiles.len(), AppBuiltIn::ALL.len() + 2);
    assert_eq!(tiles.last().unwrap().theme, Some(AppThemeRef::Custom(id)));
}

#[test]
fn the_marked_tile_is_system_or_the_theme_of_the_appearance() {
    let _theme = RestoreDefaultTheme;
    let host = AppThemeHost::default();
    host.select(NORD);
    assert_eq!(selected(&host.view()), Some(NORD));
    host.set_mode(AppTheme::Light);
    assert_eq!(
        selected(&host.view()),
        Some(AppThemeRef::BuiltIn(AppBuiltIn::Light))
    );
    host.set_mode(AppTheme::System);
    assert_eq!(selected(&host.view()), None);
}

#[test]
fn duplicate_and_customize_opens_an_editable_copy() {
    let _theme = RestoreDefaultTheme;
    let mut rig = Rig::new(CONTENT);
    apply(Action::Customize(NORD), &mut rig.state, &rig.host);
    let view = rig.host.view();
    assert_eq!(view.customs.len(), 1);
    assert_eq!(view.dark, AppThemeRef::Custom(view.customs[0].id));
    assert_eq!(
        rig.state.editing.as_ref().map(|editing| editing.id),
        Some(view.customs[0].id)
    );
    rig.settle();
}

#[test]
fn a_change_from_another_mac_is_not_something_to_reset() {
    let _theme = RestoreDefaultTheme;
    let store = Store::open_in_memory().unwrap();
    let mut rig = Rig::new(CONTENT);
    apply(Action::Customize(NORD), &mut rig.state, &rig.host);
    let id = rig.state.editing.as_ref().expect("open").id;
    rig.settle();
    rig.host.flush(&store);

    let other = AppThemeHost::new(store.load_app_themes());
    other
        .set_color(id, AppColor::Up, Rgba::hex(0x00FF00))
        .expect("set");
    other.flush(&store);
    rig.host.reload(&store);
    rig.settle();
    let theme = rig.host.theme(id).expect("there");
    let editing = rig.state.editing.as_ref().expect("still open");
    assert!(
        !editing.changed(&theme),
        "Reset Changes would undo the other Mac"
    );
}

#[test]
fn themes_that_cannot_be_written_are_not_opened_for_editing() {
    let _theme = RestoreDefaultTheme;
    let store = Store::open_in_memory().unwrap();
    store
        .raw_connection()
        .execute_batch(
            r#"INSERT INTO app_theme (id, position, payload) VALUES
               ('2000', 0, '{"id":2000,"name":"Mine"}'),
               ('2001', 1, '{"name":7}')"#,
        )
        .expect("planted");
    let mut rig = Rig::new(CONTENT);
    rig.host.reload(&store);
    assert!(rig.host.view().unwritable.is_some());
    apply(Action::Edit(2000), &mut rig.state, &rig.host);
    rig.settle();
    assert!(rig.state.editing.is_none());
}

#[test]
fn a_theme_deleted_while_it_is_open_closes_the_editor() {
    let _theme = RestoreDefaultTheme;
    let mut rig = Rig::new(CONTENT);
    apply(Action::Customize(NORD), &mut rig.state, &rig.host);
    rig.settle();
    let id = rig.host.view().customs[0].id;
    rig.host.delete(id).expect("deleted");
    rig.settle();
    assert!(rig.state.editing.is_none());
}

#[test]
fn editing_under_system_keeps_system_when_the_theme_is_on_screen() {
    let _theme = RestoreDefaultTheme;
    let host = AppThemeHost::default();
    host.set_mode(AppTheme::System);
    host.create("Night", NORD).expect("made");
    // The test context shows dark, which is what the theme is made for.
    assert_eq!(host.view().mode, AppTheme::System);
    host.create("Day", AppThemeRef::BuiltIn(AppBuiltIn::Light))
        .expect("made");
    assert_eq!(host.view().mode, AppTheme::Light);
}

#[test]
#[ignore = "writes images for a person to look at: DEGENVIEW_GALLERY_DIR=… cargo test --lib app_themes::tests::gallery -- --ignored"]
fn gallery() {
    if gallery_dir().is_none() {
        return;
    }
    for base in [
        AppBuiltIn::Dark,
        AppBuiltIn::Light,
        AppBuiltIn::Nord,
        AppBuiltIn::SolarizedLight,
    ] {
        let _theme = RestoreDefaultTheme;
        for (shape, size) in [("window", CONTENT), ("narrow", vec2(360.0, 900.0))] {
            let name = base.id().trim_start_matches("builtin.");
            let mut rig = Rig::new(size);
            rig.host.select(AppThemeRef::BuiltIn(base));
            let overview = rig.settle();
            rig.screen
                .save(&format!("app-themes-{name}-{shape}"), overview);
            rig.host.set_mode(AppTheme::System);
            let system = rig.settle();
            rig.screen
                .save(&format!("app-themes-{name}-{shape}-system"), system);
            apply(
                Action::Customize(AppThemeRef::BuiltIn(base)),
                &mut rig.state,
                &rig.host,
            );
            let editing = rig.settle();
            rig.screen
                .save(&format!("app-themes-{name}-{shape}-editor"), editing);
        }
    }
}
