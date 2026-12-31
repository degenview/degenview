use super::*;
use crate::clock::now_ms;
use crate::model::pine::script::ScriptDraft;
use crate::store::Store;
use crate::store::indicator_picker::PickerPlace;
use crate::ui::render_tests::{Clicker, Screen, gallery_dir};
use eframe::egui::{Event, pos2, vec2};
use library::prefs::ConsoleTab;
use std::sync::{Arc, Mutex};

fn manager(tag: &str) -> (PineStudio, PathBuf) {
    let root = std::env::temp_dir().join(format!("degenview-sm-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let shared: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let store = ScriptStore::new(root.join("Scripts"), root.join("ScriptMetadata"));
    (PineStudio::with_script_store(1, shared, Some(store)), root)
}

/// A manager with the example scripts loaded and the first one open and edited.
fn edited(tag: &str) -> (PineStudio, PathBuf, ScriptId) {
    let (mut manager, root) = manager(tag);
    manager.first_load();
    let id = manager.scripts[0].id.clone();
    manager.open_script(&id);
    let open = manager.open.as_mut().unwrap();
    open.editor.source.push_str("// edited\n");
    (manager, root, id)
}

/// Frames of the editor with the script picker up.
fn picker_frames(
    manager: &mut PineStudio,
    screen: &mut Screen,
    events: Vec<Event>,
) -> egui::FullOutput {
    let mut last = None;
    for _ in 0..4 {
        crate::ui::theme::sync(&screen.ctx);
        last = Some(screen.run(events.clone(), |ui| {
            manager.dock_ui(ui, None, None);
        }));
    }
    last.expect("a frame")
}

fn press(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// With `DEGENVIEW_GALLERY_DIR` set, the script picker is written as pictures in both themes: the
/// scripts with the open one badged, a card's menu, the recents, the bundled indicators, a search
/// that finds nothing, and the smallest window.
#[test]
#[ignore = "writes images for a person to look at"]
fn the_picker_gallery() {
    use crate::ui::indicator_picker::Section;
    use crate::ui::theme::{self, AppTheme};
    if gallery_dir().is_none() {
        return;
    }
    let _theme = theme::RestoreDefaultTheme;
    let (mut manager, root) = manager("picker-gallery");
    manager.first_load();
    let first = manager.scripts[2].id.clone();
    let favorite = manager.scripts[0].id.clone();
    manager.with_store(|store| {
        store.set_favorite(&favorite, true)?;
        store.create("Shared Maths", ScriptType::Library, None, false)?;
        Ok(())
    });
    manager.refresh();
    manager.used_script(&favorite);
    manager.open_script(&first);
    manager.used_script(&first);
    for (tag, appearance) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        let mut screen = Screen::new(vec2(1100.0, 760.0));
        theme::apply(&screen.ctx, appearance);
        manager.picker.open(Some(&first));
        let output = picker_frames(&mut manager, &mut screen, Vec::new());
        screen.save(&format!("script-picker-{tag}-scripts"), output);
        // A right-click on the first card.
        let at = pos2(380.0, 210.0);
        picker_frames(&mut manager, &mut screen, vec![Event::PointerMoved(at)]);
        screen.run(
            vec![press(at, egui::PointerButton::Secondary, true)],
            |ui| {
                manager.dock_ui(ui, None, None);
            },
        );
        let output = picker_frames(
            &mut manager,
            &mut screen,
            vec![press(at, egui::PointerButton::Secondary, false)],
        );
        screen.save(&format!("script-picker-{tag}-menu"), output);
        for (name, section) in [("recents", Section::Recents), ("all", Section::Discover)] {
            manager.picker.close();
            manager.picker.open_section(section);
            // The previews of the bundled indicators run on a worker.
            for _ in 0..40 {
                std::thread::sleep(std::time::Duration::from_millis(20));
                picker_frames(&mut manager, &mut screen, Vec::new());
            }
            let output = picker_frames(&mut manager, &mut screen, Vec::new());
            screen.save(&format!("script-picker-{tag}-{name}"), output);
        }
        manager.picker.open(None);
        picker_frames(&mut manager, &mut screen, Vec::new());
        let typed = Event::Text("zzzz".to_owned());
        screen.run(vec![typed], |ui| {
            manager.dock_ui(ui, None, None);
        });
        let output = picker_frames(&mut manager, &mut screen, Vec::new());
        screen.save(&format!("script-picker-{tag}-no-matches"), output);

        let mut small = Screen::new(vec2(620.0, 420.0));
        theme::apply(&small.ctx, appearance);
        manager.picker.open(Some(&first));
        let output = picker_frames(&mut manager, &mut small, Vec::new());
        small.save(&format!("script-picker-{tag}-smallest"), output);
        manager.picker.close();
    }
    // Longer text than English: the pseudo-locale and Russian, large and smallest.
    let russian = crate::i18n::Locale::from_tag("ru").expect("a Russian catalog");
    for (tag, locale) in [("pseudo", crate::i18n::Locale::PSEUDO), ("ru", russian)] {
        crate::i18n::with_locale(locale, || {
            for (name, size) in [
                ("large", vec2(1100.0, 760.0)),
                ("smallest", vec2(620.0, 420.0)),
            ] {
                let mut screen = Screen::new(size);
                theme::apply(&screen.ctx, AppTheme::Dark);
                manager.picker.open(Some(&first));
                let output = picker_frames(&mut manager, &mut screen, Vec::new());
                screen.save(&format!("script-picker-{tag}-{name}"), output);
                manager.picker.close();
            }
        });
    }
    let _ = std::fs::remove_dir_all(root);
}

fn recents(manager: &PineStudio) -> Vec<EntryKey> {
    manager.shared.lock().unwrap().recent_indicators()
}

#[test]
fn a_bundled_indicator_opens_as_a_copy_which_is_opened_again_until_it_is_changed() {
    let (mut manager, root) = manager("bundled-copy");
    manager.first_load();
    let ctx = egui::Context::default();
    let atr = crate::model::pine::bundled::find("atr").unwrap();
    let before = manager.scripts.len();

    manager.run(Cmd::OpenBundled(atr), &ctx);
    assert_eq!(manager.scripts.len(), before + 1);
    let copy = manager.open.as_ref().unwrap().id.clone();
    assert_eq!(recents(&manager), [EntryKey::Script(copy.clone())]);

    manager.close_script();
    manager.run(Cmd::OpenBundled(atr), &ctx);
    assert_eq!(manager.scripts.len(), before + 1, "no second copy");
    assert_eq!(manager.open.as_ref().unwrap().id, copy);

    manager.with_store(|store| store.save(&copy, "indicator(\"mine\")\nplot(close)\n"));
    manager.refresh();
    manager.run(Cmd::OpenBundled(atr), &ctx);
    assert_eq!(
        manager.scripts.len(),
        before + 2,
        "the changed one is theirs"
    );
    assert_ne!(manager.open.as_ref().unwrap().id, copy);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn reopening_the_last_script_at_startup_is_not_a_use() {
    let (mut manager, root) = manager("reopen-no-use");
    manager.first_load();
    let id = manager.scripts[0].id.clone();
    manager.loaded = false;
    manager.prefs.selected_script_id = Some(id.clone());
    manager.first_load();
    assert_eq!(manager.open.as_ref().unwrap().id, id);
    assert!(recents(&manager).is_empty());

    manager.run(Cmd::Select(id.clone()), &egui::Context::default());
    assert_eq!(recents(&manager), [EntryKey::Script(id)]);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn return_in_the_picker_opens_the_script_it_searched_for() {
    let (mut manager, root) = manager("picker-return");
    manager.first_load();
    let wanted = manager
        .scripts
        .iter()
        .find(|script| script.name == "RSI Zones")
        .unwrap()
        .id
        .clone();
    let mut screen = Screen::new(vec2(620.0, 420.0));
    manager.picker.open(None);
    picker_frames(&mut manager, &mut screen, Vec::new());
    screen.run(vec![Event::Text("rsi".to_owned())], |ui| {
        manager.dock_ui(ui, None, None);
    });
    picker_frames(&mut manager, &mut screen, Vec::new());
    screen.run(vec![key_event(egui::Key::Enter, false)], |ui| {
        manager.dock_ui(ui, None, None);
    });
    picker_frames(&mut manager, &mut screen, Vec::new());
    assert!(!manager.picker.is_open());
    assert_eq!(manager.open.as_ref().unwrap().id, wanted);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_script_picker_reopens_on_the_section_it_was_left_on() {
    use crate::ui::indicator_picker::Section;
    let (mut manager, root) = manager("picker-section");
    manager.first_load();
    manager
        .shared
        .lock()
        .unwrap()
        .set_picker_section(PickerPlace::Editor, &Section::Recents)
        .unwrap();
    let mut screen = Screen::new(vec2(1100.0, 760.0));
    manager.picker.open(None);
    let output = picker_frames(&mut manager, &mut screen, Vec::new());
    assert!(
        Screen::words(&output)
            .iter()
            .any(|word| word == Section::Recents.empty_message()),
        "Recents is up, still empty"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_picker_opens_with_the_open_script_in_view() {
    let (mut manager, root) = manager("picker-in-view");
    manager.first_load();
    // The oldest script is listed last: below the fold of the smallest window.
    let oldest = manager
        .scripts
        .iter()
        .min_by_key(|script| script.modified_at_ms)
        .expect("the examples")
        .clone();
    let size = vec2(620.0, 420.0);
    let mut screen = Screen::new(size);
    manager.picker.open(Some(&oldest.id));
    let output = (0..8)
        .map(|_| picker_frames(&mut manager, &mut screen, Vec::new()))
        .last()
        .expect("frames");
    let at = Screen::position_of(&output, &oldest.name);
    assert!(
        at.is_some_and(|at| at.y > 60.0 && at.y < size.y - 60.0),
        "{} is at {at:?}",
        oldest.name
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn new_script_asks_for_a_name_unless_a_sheet_is_already_up() {
    let (mut manager, root) = manager("new-script");
    assert!(manager.can_create_script());
    manager.new_script();
    assert!(matches!(manager.cmds.as_slice(), [Cmd::NewScript]));
    manager.cmds.clear();
    manager.sheet = Some(Sheet::New {
        name: "kept".into(),
        error: None,
        needs_focus: false,
    });
    assert!(!manager.can_create_script());
    manager.new_script();
    assert!(manager.cmds.is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn nothing_asks_while_every_script_is_saved() {
    let (mut manager, root) = manager("clean");
    manager.first_load();
    let id = manager.scripts[0].id.clone();
    manager.open_script(&id);
    assert!(!manager.begin_exit(ExitReason::CloseTab));
    assert!(manager.take_exit_decision().is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn saving_from_the_question_writes_the_script_and_lets_the_close_go() {
    let (mut manager, root, id) = edited("exit-save");
    assert!(manager.begin_exit(ExitReason::CloseTab));
    let prompt = manager.exit_prompt.clone().unwrap();
    assert_eq!(prompt.scripts.len(), 1);
    assert_eq!((prompt.scripts[0].added, prompt.scripts[0].removed), (1, 0));
    manager.resolve_exit(&prompt, UnsavedChoice::Save);
    assert_eq!(
        manager.take_exit_decision(),
        Some(ExitDecision {
            reason: ExitReason::CloseTab,
            proceed: true
        })
    );
    assert!(manager.exit_prompt.is_none());
    assert!(!manager.open.as_ref().unwrap().editor.is_dirty());
    let saved = manager.with_store(|store| store.script(&id)).flatten();
    assert!(saved.unwrap().source.contains("// edited"));
    assert!(!manager.begin_exit(ExitReason::Quit), "nothing left to ask");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn dont_save_puts_the_script_back_and_forgets_its_draft() {
    let (mut manager, root, id) = edited("exit-discard");
    let before = manager
        .open
        .as_ref()
        .unwrap()
        .editor
        .saved_source()
        .to_owned();
    manager.flush_draft();
    assert!(manager.begin_exit(ExitReason::Quit));
    let prompt = manager.exit_prompt.clone().unwrap();
    manager.resolve_exit(&prompt, UnsavedChoice::Discard);
    assert_eq!(manager.take_exit_decision().map(|d| d.proceed), Some(true));
    assert_eq!(manager.open.as_ref().unwrap().editor.source, before);
    assert!(
        manager
            .with_store(|store| store.draft(&id))
            .flatten()
            .is_none()
    );
    assert!(!manager.begin_exit(ExitReason::Quit));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn typing_undone_back_to_the_saved_text_leaves_no_draft() {
    let (mut manager, root, id) = edited("undone-draft");
    let editor = &mut manager.open.as_mut().unwrap().editor;
    editor.note_edit();
    manager.flush_draft();
    assert!(
        manager
            .with_store(|store| store.draft(&id))
            .flatten()
            .is_some()
    );

    let editor = &mut manager.open.as_mut().unwrap().editor;
    editor.source = editor.saved_source().to_owned();
    editor.note_edit();
    manager.flush_draft();
    assert!(
        manager
            .with_store(|store| store.draft(&id))
            .flatten()
            .is_none()
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn cancel_keeps_the_edits_and_the_window() {
    let (mut manager, root, _) = edited("exit-cancel");
    assert!(manager.begin_exit(ExitReason::CloseTab));
    // Asking again while the question is up keeps it, and a quit retitles it.
    assert!(manager.begin_exit(ExitReason::Quit));
    let prompt = manager.exit_prompt.clone().unwrap();
    assert_eq!(prompt.reason, ExitReason::Quit);
    manager.resolve_exit(&prompt, UnsavedChoice::Cancel);
    assert_eq!(
        manager.take_exit_decision(),
        Some(ExitDecision {
            reason: ExitReason::Quit,
            proceed: false
        })
    );
    assert!(manager.open.as_ref().unwrap().editor.is_dirty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_script_edited_earlier_is_asked_about_through_its_draft() {
    let (mut manager, root, first) = edited("exit-drafts");
    // Switching away keeps the edit as a draft (typing leaves one behind after a pause).
    let edited = manager.open.as_ref().unwrap().editor.source.clone();
    let draft = ScriptDraft {
        script_id: first.clone(),
        source: edited,
        modified_at_ms: now_ms(),
        based_on_revision_id: None,
    };
    manager.with_store(|store| store.save_draft(&draft));
    let second = manager.scripts[1].id.clone();
    manager.open_script(&second);
    manager
        .open
        .as_mut()
        .unwrap()
        .editor
        .source
        .push_str("// also\n");
    assert!(manager.begin_exit(ExitReason::Quit));
    let prompt = manager.exit_prompt.clone().unwrap();
    let ids: Vec<&str> = prompt.scripts.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&first.as_str()) && ids.contains(&second.as_str()));
    manager.resolve_exit(&prompt, UnsavedChoice::Save);
    assert_eq!(manager.take_exit_decision().map(|d| d.proceed), Some(true));
    let saved = manager.with_store(|store| store.script(&first)).flatten();
    assert!(saved.unwrap().source.contains("// edited"));
    assert!(manager.unsaved_scripts().is_empty());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn first_load_seeds_examples_once_and_never_for_existing_libraries() {
    let (mut manager, root) = manager("seed");
    manager.first_load();
    assert_eq!(manager.scripts.len(), 9);

    // A fresh settings store over the same folder: scripts exist, so nothing is added.
    let shared: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let store = ScriptStore::new(root.join("Scripts"), root.join("ScriptMetadata"));
    let mut again = PineStudio::with_script_store(2, shared, Some(store));
    again.first_load();
    assert_eq!(again.scripts.len(), 9);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn create_select_rename_delete_flow() {
    let (mut manager, root) = manager("flow");
    manager.first_load();
    manager.create_script("Mine").unwrap();
    let cmds = std::mem::take(&mut manager.cmds);
    assert_eq!(cmds.len(), 1);
    for cmd in cmds {
        manager.run(cmd, &egui::Context::default());
    }
    assert_eq!(manager.open.as_ref().unwrap().name, "Mine");
    assert!(!manager.open.as_ref().unwrap().editor.is_dirty());
    manager
        .open
        .as_mut()
        .unwrap()
        .editor
        .source
        .push_str("\n// edit");
    assert!(manager.open.as_ref().unwrap().editor.is_dirty());
    manager.save_open();
    assert!(!manager.open.as_ref().unwrap().editor.is_dirty());

    assert!(
        manager.create_script("mine").is_err(),
        "case-insensitive conflict"
    );
    assert_eq!(
        manager.name_problem("MINE", None).as_deref(),
        Some("A script with that name already exists.")
    );
    assert_eq!(
        manager.name_problem("  ", None),
        None,
        "empty shows no error until it is submitted"
    );

    let _ = std::fs::remove_dir_all(root);
}

/// A manager with "Mine" open and a second script, "Other", beside it.
fn with_two_named(tag: &str) -> (PineStudio, PathBuf, ScriptId) {
    let (mut manager, root) = manager(tag);
    manager.first_load();
    manager.create_script("Mine").unwrap();
    manager.create_script("Other").unwrap();
    manager.refresh();
    let id = manager
        .scripts
        .iter()
        .find(|script| script.name == "Mine")
        .map(|script| script.id.clone())
        .unwrap();
    manager.cmds.clear();
    manager.open_script(&id);
    (manager, root, id)
}

#[test]
fn renaming_a_script_changes_its_name() {
    let (mut manager, root, id) = with_two_named("rename-valid");
    manager.rename_script(&id, "Renamed").unwrap();
    assert_eq!(manager.open.as_ref().unwrap().name, "Renamed");
    assert!(
        manager
            .script_named(&id)
            .is_some_and(|s| s.name == "Renamed")
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_name_another_script_has_cannot_be_taken_but_the_scripts_own_can() {
    let (mut manager, root, id) = with_two_named("rename-conflict");
    let taken = crate::store::scripts::ScriptStoreError::NameConflict.to_string();
    assert_eq!(manager.name_problem("other", Some(&id)), Some(taken));
    assert!(manager.rename_script(&id, "Other").is_err());
    assert_eq!(manager.open.as_ref().unwrap().name, "Mine");
    // Its own name, even in other letters, is not in the way.
    assert_eq!(manager.name_problem("Mine", Some(&id)), None);
    assert_eq!(manager.name_problem("MINE", Some(&id)), None);
    manager.rename_script(&id, "Mine").unwrap();
    assert_eq!(manager.open.as_ref().unwrap().name, "Mine");
    // A name no file can have is taken as the nearest one that can, and said so first.
    assert_eq!(
        manager.name_note("a/b", Some(&id)).as_deref(),
        Some("Will be saved as “a-b”.")
    );
    assert_eq!(manager.name_note(" plain name ", Some(&id)), None);
    manager.rename_script(&id, "a/b").unwrap();
    assert_eq!(manager.open.as_ref().unwrap().name, "a-b");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_rename_sheet_starts_on_the_current_name_and_enter_takes_the_new_one() {
    let (mut manager, root, id) = with_two_named("rename-sheet");
    manager.run(Cmd::BeginRename(id.clone()), &egui::Context::default());
    assert!(matches!(
        &manager.sheet,
        Some(Sheet::Rename { name, error: None, .. }) if name == "Mine"
    ));
    let ctx = egui::Context::default();
    crate::ui::theme::install_offscreen(&ctx);
    let frame = |manager: &mut PineStudio, events: Vec<Event>| {
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                manager.dock_ui(ui, None, None);
            },
        );
        output.textures_delta.clear();
    };
    frame(&mut manager, Vec::new());
    assert!(
        manager.sheet.is_some(),
        "the sheet stays up until it is answered"
    );
    if let Some(Sheet::Rename { name, .. }) = manager.sheet.as_mut() {
        *name = "Renamed".to_owned();
    }
    let enter = Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut manager, vec![enter]);
    assert!(manager.sheet.is_none());
    assert_eq!(manager.open.as_ref().unwrap().name, "Renamed");
    // Escape puts it away without renaming.
    manager.run(Cmd::BeginRename(id), &ctx);
    let escape = Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    frame(&mut manager, vec![escape]);
    assert!(manager.sheet.is_none());
    assert_eq!(manager.open.as_ref().unwrap().name, "Renamed");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_editor_draws_headlessly_through_selection_and_console_changes() {
    let (mut manager, root) = manager("draw");
    let ctx = egui::Context::default();
    let frame = |manager: &mut PineStudio| {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            manager.dock_ui(ui, None, None);
        });
        output.textures_delta.clear();
    };
    // Empty library and first load (seeds examples), then the untitled script a panel with nothing
    // open starts, then a selected one.
    frame(&mut manager);
    frame(&mut manager);
    assert_eq!(manager.scripts.len(), 10);
    assert!(manager.open.is_some());
    let first = manager.scripts[1].clone();
    manager.cmds.push(Cmd::Select(first.id.clone()));
    frame(&mut manager);
    frame(&mut manager);
    assert_eq!(manager.open_script_id(), Some(first.id.as_str()));
    for tab in [ConsoleTab::Problems, ConsoleTab::Logs, ConsoleTab::Profile] {
        manager.cmds.push(Cmd::SetConsoleTab(tab));
        frame(&mut manager);
        assert!(manager.prefs.console_open);
    }
    manager.cmds.push(Cmd::OpenScriptPicker);
    frame(&mut manager);
    frame(&mut manager);
    assert!(manager.picker.is_open());
    manager.cmds.push(Cmd::ToggleConsole);
    manager.cmds.push(Cmd::NewScript);
    frame(&mut manager);
    frame(&mut manager);
    assert!(!manager.prefs.console_open);
    manager.sheet = None;
    manager.error = Some("boom".into());
    frame(&mut manager);
    let _ = std::fs::remove_dir_all(root);
}

/// One click at `at` in the panel: the pointer arrives, goes down and comes up.
fn click_window(manager: &mut PineStudio, screen: &mut Screen, at: egui::Pos2) {
    let press = |pressed| Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    for events in [
        vec![],
        vec![Event::PointerMoved(at)],
        vec![press(true)],
        vec![press(false)],
        vec![],
    ] {
        crate::ui::theme::sync(&screen.ctx);
        screen.run(events, |ui| {
            manager.dock_ui(ui, None, None);
        });
    }
}

#[test]
fn the_rail_opens_the_assistant_and_the_debugger_beside_the_code() {
    let (mut manager, root, _) = edited("rail-window");
    let mut screen = Screen::new(vec2(700.0, 860.0));
    click_window(&mut manager, &mut screen, pos2(0.0, 0.0));
    let button = |n| rail::button_centre(700.0, crate::ui::kit::bar::HEIGHT, n);

    // Assistant, profiler and debugger are the first three buttons.
    click_window(&mut manager, &mut screen, button(0));
    assert!(manager.prefs.ai_open);
    click_window(&mut manager, &mut screen, button(2));
    assert!(manager.prefs.debug_open);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn choosing_a_theme_in_the_theme_menu_makes_it_the_editors_through_the_host() {
    use crate::model::editor_theme::{BuiltInTheme, ThemeSelection};
    let _published = crate::ui::editor_appearance::RestorePublished;
    let (mut manager, root) = manager("theme-menu-choose");
    let ctx = egui::Context::default();
    assert_eq!(manager.themes.choices().selected, ThemeSelection::Auto);
    manager.run(
        Cmd::SetEditorTheme(ThemeSelection::BuiltIn(BuiltInTheme::Dracula)),
        &ctx,
    );
    assert_eq!(
        manager.themes.choices().selected,
        ThemeSelection::BuiltIn(BuiltInTheme::Dracula)
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn configure_themes_asks_the_app_for_the_editor_theme_page_of_settings() {
    let (mut manager, root) = manager("theme-menu-configure");
    let ctx = egui::Context::default();
    manager.run(Cmd::OpenThemeSettings, &ctx);
    assert_eq!(manager.actions, [PineStudioAction::OpenEditorThemeSettings]);
    let _ = std::fs::remove_dir_all(root);
}

fn key_event(key: egui::Key, command: bool) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers {
            command,
            mac_cmd: command && crate::ui::shortcut::is_mac(),
            ctrl: command && !crate::ui::shortcut::is_mac(),
            ..egui::Modifiers::NONE
        },
    }
}

/// The editor beside a chart, its text all selected so it has the keyboard, and the click and
/// frame helpers for it.
struct EditorWindow {
    manager: PineStudio,
    clicker: Clicker,
    root: PathBuf,
}

impl EditorWindow {
    fn new(tag: &str) -> Self {
        let (manager, root, _) = edited(tag);
        let mut window = Self {
            manager,
            clicker: Clicker::new(vec2(700.0, 760.0)),
            root,
        };
        window.frames(Vec::new());
        window.manager.edit_command(editor::EditAction::SelectAll);
        window.frames(Vec::new());
        window
    }

    /// Clicks the widget a screen reader calls `name`.
    fn click(&mut self, name: &str) {
        let manager = &mut self.manager;
        self.clicker.click(name, &mut |ui: &mut egui::Ui| {
            manager.dock_ui(ui, None, None);
        });
    }

    /// Clicks the row reading `shown` in the menu that is up.
    fn click_row(&mut self, shown: &str) {
        let manager = &mut self.manager;
        self.clicker.click_text(shown, &mut |ui: &mut egui::Ui| {
            manager.dock_ui(ui, None, None);
        });
    }

    fn frames(&mut self, events: Vec<Event>) {
        let manager = &mut self.manager;
        let mut body = |ui: &mut egui::Ui| {
            manager.dock_ui(ui, None, None);
        };
        self.clicker.frame(events, &mut body);
        for _ in 0..2 {
            self.clicker.frame(Vec::new(), &mut body);
        }
    }

    fn popup_up(&self) -> bool {
        self.clicker.popup_open()
    }

    fn focused(&self) -> Option<egui::Id> {
        self.clicker.context().memory(|memory| memory.focused())
    }

    fn editor_id(&self) -> egui::Id {
        self.manager
            .open
            .as_ref()
            .expect("a script is open")
            .editor
            .focus_id()
    }

    fn find_open(&self) -> bool {
        self.manager
            .open
            .as_ref()
            .is_some_and(|open| open.editor.find.open)
    }
}

impl Drop for EditorWindow {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn opening_a_menu_keeps_the_editors_selection_so_cut_and_copy_stay_on() {
    let mut window = EditorWindow::new("menu-keeps-selection");
    let ctx = window.clicker.context();
    let selected = |window: &mut EditorWindow| {
        window
            .manager
            .open
            .as_mut()
            .map(|open| open.editor.menu_state(&ctx).selection)
    };
    assert_eq!(selected(&mut window), Some(true));
    window.click("More");
    window.frames(Vec::new());
    assert!(window.popup_up());
    assert_eq!(
        selected(&mut window),
        Some(true),
        "the click on the header must not collapse the selection"
    );
}

#[test]
fn open_script_from_the_script_menu_leaves_the_keyboard_in_the_pickers_search() {
    let mut window = EditorWindow::new("menu-open-script");
    let before = window.manager.open.as_ref().unwrap().editor.source.clone();
    window.click("Script menu");
    window.click_row("Open Script…");
    window.frames(Vec::new());
    assert!(window.manager.picker.is_open());
    let focused = window.focused();
    assert!(focused.is_some() && focused != Some(window.editor_id()));
    window.frames(vec![Event::Text("zz".to_owned())]);
    assert_eq!(
        window.manager.open.as_ref().unwrap().editor.source,
        before,
        "what is typed goes to the search, not into the code"
    );
}

#[test]
fn find_with_the_more_menu_up_leaves_the_keyboard_in_the_find_field() {
    let mut window = EditorWindow::new("menu-find");
    window.click("More");
    assert_eq!(
        window.focused(),
        Some(window.editor_id()),
        "held for the menu"
    );
    window.frames(vec![key_event(egui::Key::F, true)]);
    window.frames(Vec::new());
    assert!(window.find_open());
    assert_eq!(
        window.focused(),
        Some(egui::Id::unique("script-find-field"))
    );
}

#[test]
fn escape_that_closes_a_menu_or_the_picker_leaves_the_find_bar_open() {
    let mut window = EditorWindow::new("menu-escape");
    window.manager.edit_command(editor::EditAction::Find);
    window.frames(Vec::new());
    assert!(window.find_open());

    window.click("More");
    assert!(window.popup_up());
    window.frames(vec![key_event(egui::Key::Escape, false)]);
    assert!(!window.popup_up(), "the menu closed");
    assert!(window.find_open(), "and the find bar stayed");

    window.manager.picker.open(None);
    window.frames(Vec::new());
    window.frames(vec![key_event(egui::Key::Escape, false)]);
    assert!(!window.manager.picker.is_open(), "the picker closed");
    assert!(window.find_open(), "and the find bar stayed");
}

#[test]
fn escape_with_a_cards_menu_up_closes_only_the_menu() {
    let mut window = EditorWindow::new("card-menu-escape");
    window.clicker = Clicker::new(vec2(1100.0, 760.0));
    window.manager.edit_command(editor::EditAction::Find);
    window.frames(Vec::new());
    window.manager.picker.open(None);
    window.frames(Vec::new());
    // The first card.
    let at = pos2(380.0, 210.0);
    window.frames(vec![Event::PointerMoved(at)]);
    window.frames(vec![press(at, egui::PointerButton::Secondary, true)]);
    window.frames(vec![press(at, egui::PointerButton::Secondary, false)]);
    assert!(window.popup_up(), "the menu is up");

    window.frames(vec![key_event(egui::Key::Escape, false)]);
    assert!(!window.popup_up(), "the menu closed");
    assert!(window.manager.picker.is_open(), "the picker stayed");
    window.frames(vec![key_event(egui::Key::Escape, false)]);
    assert!(!window.manager.picker.is_open(), "then it closed");
    assert!(window.find_open(), "and the find bar stayed");
}

/// With `DEGENVIEW_GALLERY_DIR` set, the header's menus are written as pictures in both themes:
/// the script's, the `…` menu, and its Edit and Theme submenus with a theme of the person's own.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_header_menus() {
    use crate::model::editor_theme::{BuiltInTheme, ThemeSelection, ThemeSource};
    use crate::ui::theme::{self, AppTheme};
    use debug::studio_tests::Rig;
    if gallery_dir().is_none() {
        return;
    }
    let _theme = theme::RestoreDefaultTheme;
    let _published = crate::ui::editor_appearance::RestorePublished;
    for (theme_name, appearance) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        for (name, button, row) in [
            ("script", "Script menu", None),
            ("more", "More", None),
            ("edit", "More", Some("Edit")),
            ("theme", "More", Some("Theme")),
        ] {
            let tag = format!("header-menu-{name}-{theme_name}");
            let mut rig = Rig::new(&tag);
            let source = ThemeSource::BuiltIn(BuiltInTheme::Dracula);
            let long = "A custom theme named as long as a name may be";
            rig.manager.themes.create(long, source).expect("a theme");
            let worn = rig.manager.themes.create("My Dracula", source);
            rig.manager
                .themes
                .select(ThemeSelection::Custom(worn.expect("a theme")));
            let mut clicker = Clicker::new(vec2(640.0, 760.0));
            theme::apply(&clicker.context(), appearance);
            let mut body = |ui: &mut egui::Ui| rig.show(ui);
            for _ in 0..3 {
                clicker.frame(Vec::new(), &mut body);
            }
            clicker.click(button, &mut body);
            if let Some(row) = row {
                clicker.click_text(row, &mut body);
            }
            clicker.save(&tag, &mut body);
        }
    }
}

fn target(
    script_id: Option<&str>,
    library: Option<&str>,
    ran_source: Option<&str>,
) -> crate::model::pine::logs_view::SourceTarget {
    crate::model::pine::logs_view::SourceTarget {
        script_id: script_id.map(str::to_owned),
        library: library.map(str::to_owned),
        offset: 17,
        ran_source: ran_source.map(str::to_owned),
    }
}

#[test]
fn an_unknown_log_function_fails_the_editors_compile_not_just_the_run() {
    let source = "//@version=6\r\nindicator(\"T\")\r\n\r\nlog.hi(\"hiii\")\r\n";
    let mut editor = EditorState::new("id", source, source);
    compile_into(&mut editor);
    assert_eq!(editor.status, CompileStatus::Error);
    let problem = editor
        .diagnostics
        .iter()
        .find(|d| d.code == "PINE3051")
        .expect("log.hi is not a function")
        .clone();
    assert_eq!(
        (problem.range.start.line, problem.range.start.column),
        (4, 1)
    );
    // Revealing it puts the caret on the call, though the editor's text holds the CRs.
    editor.reveal(&problem);
    let index = editor::syntax::compiled_utf16_to_char_index(
        &editor.source,
        editor.pending_jump().expect("a jump"),
    );
    assert!(
        editor
            .source
            .chars()
            .skip(index)
            .collect::<String>()
            .starts_with("log.hi")
    );
}

#[test]
fn a_logged_call_opens_its_script_with_the_caret_on_it() {
    let (mut manager, root) = manager("reveal");
    manager.first_load();
    let script = manager.scripts[1].clone();
    manager.reveal_source(&target(Some(&script.id), None, Some(&script.source)));
    let open = manager.open.as_ref().expect("the script is open");
    assert_eq!(open.id, script.id);
    assert_eq!(open.editor.pending_jump(), Some(17));
    assert!(manager.error.is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_fresh_manager_survives_its_first_load_with_the_script_open_and_selected() {
    // The scripts are on disk from an earlier session; the editor is not up yet when "Source
    // code" is chosen, so the tab opens it and asks before its first frame.
    let (mut seeded, root) = manager("reveal-fresh");
    seeded.first_load();
    let script = seeded.scripts[1].clone();
    let shared: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let store = ScriptStore::new(root.join("Scripts"), root.join("ScriptMetadata"));
    let mut fresh = PineStudio::with_script_store(2, shared, Some(store));
    assert!(!fresh.loaded);
    fresh.reveal_source(&target(Some(&script.id), None, Some(&script.source)));
    let ctx = egui::Context::default();
    crate::ui::theme::install_offscreen(&ctx);
    for _ in 0..2 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            fresh.dock_ui(ui, None, None);
        });
        output.textures_delta.clear();
    }
    assert!(fresh.loaded);
    assert_eq!(
        fresh.open.as_ref().map(|o| o.id.clone()),
        Some(script.id.clone())
    );
    assert!(fresh.error.is_none());
    // The editor took the caret request when it drew.
    assert_eq!(fresh.open.as_ref().unwrap().editor.pending_jump(), None);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_script_already_in_the_editor_keeps_its_unsaved_text_and_history() {
    let (mut manager, root, id) = edited("reveal-open");
    let before = manager.open.as_ref().unwrap().editor.source.clone();
    assert!(before.ends_with("// edited\n"));
    manager.reveal_source(&target(Some(&id), None, None));
    let open = manager.open.as_ref().unwrap();
    assert_eq!(open.editor.source, before);
    assert_eq!(open.editor.pending_jump(), Some(17));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_script_edited_since_the_message_still_opens_with_a_note() {
    let (mut manager, root) = manager("reveal-changed");
    manager.first_load();
    let script = manager.scripts[1].clone();
    manager.reveal_source(&target(Some(&script.id), None, Some("// what ran then\n")));
    assert_eq!(manager.open.as_ref().map(|o| o.id.clone()), Some(script.id));
    assert!(
        manager
            .error
            .as_deref()
            .is_some_and(|note| note.contains("edited"))
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_script_that_is_gone_changes_nothing_and_says_so() {
    let (mut manager, root) = manager("reveal-gone");
    manager.first_load();
    let before = manager.open.as_ref().map(|o| o.id.clone());
    manager.reveal_source(&target(Some("no-such-script"), None, None));
    assert_eq!(manager.open.as_ref().map(|o| o.id.clone()), before);
    assert!(
        manager
            .error
            .as_deref()
            .is_some_and(|note| note.contains("no longer"))
    );
    manager.error = None;
    manager.reveal_source(&target(None, Some("Nope"), None));
    assert!(
        manager
            .error
            .as_deref()
            .is_some_and(|note| note.contains("library “Nope”"))
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_library_call_opens_the_library_by_name() {
    let (mut manager, root) = manager("reveal-library");
    manager.first_load();
    let library = manager
        .with_store(|store| {
            store.create(
                "Dbg",
                ScriptType::Library,
                Some("//@version=6\nlibrary(\"Dbg\")\nexport f(float x) => x\n"),
                false,
            )
        })
        .expect("a library");
    manager.reveal_source(&target(None, Some("Dbg"), None));
    let open = manager.open.as_ref().expect("the library is open");
    assert_eq!(open.id, library.id);
    assert_eq!(open.editor.pending_jump(), Some(17));
    assert!(manager.error.is_none());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn create_alert_opens_for_a_library_script_without_an_applied_chart() {
    let (mut manager, root) = manager("alert");
    manager.first_load();
    let ctx = egui::Context::default();
    let demo = manager
        .scripts
        .iter()
        .find(|script| script.name == "Volume Spike Alert")
        .expect("a demo with alert() calls");
    manager.run(Cmd::CreateAlert(demo.id.clone()), &ctx);
    assert!(matches!(manager.sheet, Some(Sheet::Alert(_))));
    assert!(manager.error.is_none());
    // And it draws.
    for _ in 0..2 {
        let chart = manager.chart.clone();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            manager.dock_ui(ui, chart.clone(), None);
        });
        output.textures_delta.clear();
    }
    assert!(
        matches!(manager.sheet, Some(Sheet::Alert(_))),
        "still open until chosen"
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_outside_edit_reaches_the_open_editor_without_losing_or_duplicating_a_draft() {
    let (mut manager, root) = manager("external");
    manager.create_script("Ext").unwrap();
    for cmd in std::mem::take(&mut manager.cmds) {
        manager.run(cmd, &egui::Context::default());
    }
    let id = manager.open.as_ref().unwrap().id.clone();
    let saved_text = manager.open.as_ref().unwrap().editor.source.clone();
    assert_eq!(manager.open_text(&id).as_deref(), Some(saved_text.as_str()));
    assert_eq!(manager.open_text("other"), None);

    // A draft arrives: the editor shows it, dirty, with the saved text still the baseline.
    let draft = "//@version=6\nindicator(\"Ext\")\nplot(open)\n";
    assert!(manager.adopt_external_text(&id, draft, false));
    let open = manager.open.as_ref().unwrap();
    assert_eq!(open.editor.source, draft);
    assert!(open.editor.is_dirty());
    assert_eq!(open.editor.saved_source(), saved_text);
    assert!(
        !open.editor.has_pending_draft(),
        "the outside writer already stored it"
    );
    assert_eq!(open.editor.status, CompileStatus::Valid);

    // A bad draft shows its problems in the editor.
    assert!(manager.adopt_external_text(&id, "//@version=6\nindicator(\"Ext\")\nplot(\n", false));
    let open = manager.open.as_ref().unwrap();
    assert_eq!(open.editor.status, CompileStatus::Error);
    assert!(!open.editor.diagnostics.is_empty());

    // A save: the text is now the baseline, so the editor is clean and the list is current.
    assert!(manager.adopt_external_text(&id, draft, true));
    let open = manager.open.as_ref().unwrap();
    assert!(!open.editor.is_dirty());
    assert_eq!(open.name, "Ext");

    // A script that is not open is left alone.
    assert!(!manager.adopt_external_text("not-open", draft, true));
    assert_eq!(manager.open.as_ref().unwrap().id, id);
    let _ = std::fs::remove_dir_all(root);
}

/// Every piece of text a frame drew, in drawing order.
fn drawn_texts(output: &egui::FullOutput) -> Vec<String> {
    fn collect(shape: &egui::Shape, found: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(text) => found.push(text.galley.text().to_owned()),
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for clipped in &output.shapes {
        collect(&clipped.shape, &mut found);
    }
    found
}

/// Frames of the rig's editor beside its chart, the pointer left where it is.
fn settle(rig: &mut debug::studio_tests::Rig, screen: &mut Screen) -> egui::FullOutput {
    let mut last = None;
    for _ in 0..4 {
        crate::ui::theme::sync(&screen.ctx);
        last = Some(screen.run(Vec::new(), |ui| rig.show(ui)));
    }
    last.expect("a frame")
}

/// The editor's own words in the pseudo-locale, at its usual and a narrow width, in both themes:
/// the header, every console tab, and the assistant and debugger panels. Each word of the
/// interface is put through `tr!`, so none shows without accents and brackets, and the longer text
/// fits (the frames are also written as pictures when `DEGENVIEW_GALLERY_DIR` is set).
#[test]
fn the_editor_draws_in_the_pseudo_locale() {
    use crate::i18n::{Locale, with_locale};
    use crate::ui::theme::{self, AppTheme};
    use debug::studio_tests::Rig;
    let _theme = theme::RestoreDefaultTheme;
    // The English words that must never be drawn as they are: the header's buttons, the console's
    // tab names and the panels' headings.
    let bare = ["Save", "Add to chart", "Problems", "Logs", "Profile"];
    with_locale(Locale::PSEUDO, || {
        for (theme_name, appearance) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            // (picture, console tab, whether the panels are open, the panel's width)
            let shots: [(&str, Option<ConsoleTab>, bool, f32); 6] = [
                ("problems", Some(ConsoleTab::Problems), false, 640.0),
                ("logs", Some(ConsoleTab::Logs), false, 640.0),
                ("profile", Some(ConsoleTab::Profile), false, 640.0),
                ("panels", Some(ConsoleTab::Problems), true, 640.0),
                ("panels-narrow", Some(ConsoleTab::Problems), true, 420.0),
                ("no-console", None, false, 640.0),
            ];
            for (name, tab, panels, width) in shots {
                let mut rig = Rig::new(&format!("pseudo-{theme_name}-{name}"));
                let mut screen = Screen::new(vec2(width, 760.0));
                theme::apply(&screen.ctx, appearance);
                rig.manager.prefs.console_open = tab.is_some();
                if let Some(tab) = tab {
                    rig.manager.prefs.console_tab = tab;
                }
                if tab == Some(ConsoleTab::Profile) {
                    rig.manager.cmds.push(Cmd::ProfilerToggle);
                }
                rig.manager.prefs.ai_open = panels;
                rig.manager.prefs.debug_open = panels;
                let output = settle(&mut rig, &mut screen);
                let texts = drawn_texts(&output);
                for word in bare {
                    assert!(
                        !texts.iter().any(|text| text == word),
                        "{word:?} was drawn in English ({theme_name}, {name})"
                    );
                }
                assert!(
                    texts.iter().any(|text| text.starts_with('[')),
                    "no bracketed text in the {name} frame"
                );
                if gallery_dir().is_some() {
                    screen.save(&format!("pseudo-{name}-{theme_name}"), output);
                }
            }
        }
    });
}

/// The header's menus in the pseudo-locale: none of their rows is drawn in English.
#[test]
fn the_editor_menus_draw_in_the_pseudo_locale() {
    use crate::i18n::{Locale, tr, tr_c, with_locale};
    use debug::studio_tests::Rig;
    let bare = [
        "Undo",
        "Redo",
        "Cut",
        "Copy",
        "Paste",
        "Select All",
        "Find…",
        "Rename Symbol…",
        "New Script…",
        "Editor Settings…",
        "Strategy Report",
    ];
    with_locale(Locale::PSEUDO, || {
        for (name, button, row) in [
            ("script", tr!("Script menu"), None),
            ("more", tr!("More"), None),
            ("edit", tr!("More"), Some(tr_c!("menu bar", "Edit"))),
            ("theme", tr!("More"), Some(tr!("Theme"))),
        ] {
            let mut rig = Rig::new(&format!("pseudo-menu-{name}"));
            let mut clicker = Clicker::new(vec2(640.0, 760.0));
            let mut body = |ui: &mut egui::Ui| rig.show(ui);
            for _ in 0..3 {
                clicker.frame(Vec::new(), &mut body);
            }
            clicker.click(button, &mut body);
            if let Some(row) = row {
                clicker.click_text(row, &mut body);
            }
            assert!(clicker.popup_open(), "{name}");
            let texts = clicker.words();
            for word in bare {
                assert!(
                    !texts.iter().any(|text| text == word),
                    "{word:?} was drawn in English ({name} menu)"
                );
            }
        }
    });
}

/// The script picker in the pseudo-locale: its own words are put through `tr!` (the picture is
/// written when `DEGENVIEW_GALLERY_DIR` is set).
#[test]
fn the_picker_draws_in_the_pseudo_locale() {
    use crate::i18n::{Locale, with_locale};
    use crate::ui::theme::{self, AppTheme};
    use debug::studio_tests::Rig;
    let _theme = theme::RestoreDefaultTheme;
    with_locale(Locale::PSEUDO, || {
        for (theme_name, appearance) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut rig = Rig::new(&format!("pseudo-picker-{theme_name}"));
            let mut screen = Screen::new(vec2(960.0, 640.0));
            theme::apply(&screen.ctx, appearance);
            rig.manager.picker.open(None);
            let output = settle(&mut rig, &mut screen);
            let texts = drawn_texts(&output);
            assert!(
                !texts
                    .iter()
                    .any(|text| text == "Search" || text == "Favorites"),
                "the picker was drawn in English ({theme_name})"
            );
            if gallery_dir().is_some() {
                screen.save(&format!("pseudo-picker-{theme_name}"), output);
            }
        }
    });
}
