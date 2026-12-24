use super::*;
use crate::ui::render_tests::Screen;
use eframe::egui::{Event, Key, Modifiers, Pos2, Rect};

/// Scripts egui lays out with more glyphs than characters, and two it does not.
const SAMPLES: [&str; 8] = [
    "السعر اليوم",
    "שלום עולם",
    "आज मूल्य",
    "பொருள் கோடு",
    "দাম কোথায়",
    "ಬೆಲೆ ಕೋ",
    "price today",
    "今天价格",
];

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    crate::ui::theme::install_offscreen(&ctx);
    ctx
}

fn frame(ctx: &egui::Context, events: Vec<Event>, add: impl FnMut(&mut Ui)) {
    let input = egui::RawInput {
        events,
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(500.0, 400.0))),
        ..Default::default()
    };
    ctx.run_ui(input, add).textures_delta.clear();
}

fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

/// The crash this module is for: the end of the line, then Option+Delete or Option+Backspace.
#[test]
fn deleting_a_word_at_the_end_of_any_script_does_not_panic() {
    for sample in SAMPLES {
        for (multiline, width) in [(false, 400.0), (true, 400.0), (true, 40.0)] {
            let ctx = context();
            let mut text = sample.to_owned();
            let mut draw = |events| {
                frame(&ctx, events, |ui| {
                    let field = if multiline {
                        TextEdit::multiline(&mut text)
                    } else {
                        TextEdit::singleline(&mut text)
                    };
                    let id = Id::unique("field");
                    ui.add(field.id(id).desired_width(width)).request_focus();
                });
            };
            draw(Vec::new());
            for delete in [Key::Delete, Key::Backspace] {
                draw(vec![key(Key::ArrowDown, Modifiers::COMMAND)]);
                draw(vec![key(Key::End, Modifiers::NONE)]);
                draw(vec![key(delete, Modifiers::ALT)]);
            }
            assert!(sample.starts_with(&text), "{sample:?} became {text:?}");
        }
    }
}

#[test]
fn every_row_has_one_glyph_for_each_of_its_characters() {
    let ctx = context();
    frame(&ctx, Vec::new(), |_| {});
    for sample in SAMPLES {
        for width in [40.0, 400.0] {
            let text = format!("{sample}\n\n{sample}");
            let job = LayoutJob::simple(text.clone(), Default::default(), Color32::WHITE, width);
            let galley = one_glyph_per_char(&ctx, ctx.fonts_mut(|fonts| fonts.layout_job(job)));
            let glyphs: usize = galley.rows.iter().map(|row| row.row.glyphs.len()).sum();
            assert_eq!(
                glyphs,
                text.chars().filter(|c| *c != '\n').count(),
                "{text:?}"
            );
        }
    }
}

fn laid_out(ctx: &egui::Context, job: LayoutJob) -> Arc<Galley> {
    one_glyph_per_char(ctx, ctx.fonts_mut(|fonts| fonts.layout_job(job)))
}

/// The part of `text` each row stands for: egui counts a row's glyphs as its characters.
fn row_texts(galley: &Galley, text: &str) -> Vec<String> {
    let mut chars = text.chars();
    let rows = galley.rows.iter();
    rows.map(|row| chars.by_ref().take(row.row.glyphs.len()).collect())
        .collect()
}

/// A wrapped row that takes the next row's characters puts typing in the wrong place.
#[test]
fn a_wrapped_row_keeps_its_own_words() {
    let ctx = context();
    frame(&ctx, Vec::new(), |_| {});
    for words in ["பொருள் கோடு ", "দাম কোথায় ", "शलम हिन्दी ", "price today "]
    {
        let text = words.repeat(4);
        let job = LayoutJob::simple(text.clone(), Default::default(), Color32::WHITE, 90.0);
        let galley = laid_out(&ctx, job);
        assert!(galley.rows.len() > 2, "{words:?} did not wrap");
        let rows = row_texts(&galley, &text);
        for row in &rows {
            assert!(row.ends_with(' '), "{words:?} has the row {row:?}");
        }
        assert_eq!(rows.concat(), text, "{words:?}");
    }
}

#[test]
fn a_syllable_stays_within_its_own_glyphs() {
    let ctx = context();
    frame(&ctx, Vec::new(), |_| {});
    let width = |text: &str| {
        let job = LayoutJob::simple(text.to_owned(), Default::default(), Color32::WHITE, 400.0);
        laid_out(&ctx, job)
    };
    for syllable in ["கோ", "কো"] {
        let one = width(syllable).rows[0].row.size.x;
        let two = width(&syllable.repeat(2));
        let second = two.rows[0].row.glyphs[2].pos.x;
        assert!((second - one).abs() < 1.0, "{syllable}: {second} for {one}");
    }
}

/// The text after a click at the start of `row` of a field `width` wide, then typing `X`.
fn typed_at_start_of_row(text: &str, width: f32, row: usize) -> String {
    let ctx = context();
    let mut text = text.to_owned();
    let mut at = None;
    let draw = |events, text: &mut String, at: &mut Option<Pos2>| {
        frame(&ctx, events, |ui| {
            // No margin, so that the rows wrap at `width` itself.
            let field = TextEdit::multiline(text).id(Id::unique("field"));
            let field = field.margin(egui::Margin::ZERO);
            let out = field.desired_width(width).show(ui);
            let line = &out.galley.rows[row];
            let y = line.pos.y + line.row.size.y / 2.0;
            *at = Some(out.galley_pos + Vec2::new(0.5, y));
        });
    };
    draw(Vec::new(), &mut text, &mut at);
    let pos = at.expect("drawn");
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let events = vec![Event::PointerMoved(pos), button(true), button(false)];
    draw(events, &mut text, &mut at);
    draw(vec![Event::Text("X".to_owned())], &mut text, &mut at);
    text
}

/// How wide `text` is as a field draws it. Widths differ with the system's fonts, so a test that
/// needs a row to break somewhere asks.
fn drawn_width(text: &str) -> f32 {
    let ctx = context();
    frame(&ctx, Vec::new(), |_| {});
    let font = egui::TextStyle::Body.resolve(&ctx.global_style());
    let job = LayoutJob::simple(text.to_owned(), font, Color32::WHITE, f32::INFINITY);
    laid_out(&ctx, job).rows[0].row.size.x
}

/// One word's extra glyphs must not move the cursor in another script's words.
#[test]
fn typing_lands_where_clicked_beside_another_script() {
    // Just too narrow for the second word, which starts the second row.
    let width = drawn_width("கோ PRICE") - 1.0;
    assert_eq!(
        typed_at_start_of_row("கோ PRICE שלום", width, 1),
        "கோ XPRICE שלום"
    );
}

/// Syllables that begin alike can make different numbers of glyphs.
#[test]
fn typing_lands_between_two_syllables_on_separate_rows() {
    // Just wide enough for the first syllable.
    let width = drawn_width("கோ") + 1.0;
    assert_eq!(typed_at_start_of_row("கோகெ", width, 1), "கோXகெ");
}

/// A variation selector by itself makes no glyph at all, beside words that make too many.
#[test]
fn a_character_without_a_glyph_still_has_a_place() {
    let ctx = context();
    frame(&ctx, Vec::new(), |_| {});
    let text = "\u{fe0f} பொகோ";
    let job = LayoutJob::simple(text.to_owned(), Default::default(), Color32::WHITE, 400.0);
    assert_eq!(row_texts(&laid_out(&ctx, job), text), [text]);
}

/// A single-line field keeps a newline as a character rather than breaking the row at it.
#[test]
fn a_newline_in_a_single_line_is_a_character() {
    let ctx = context();
    frame(&ctx, Vec::new(), |_| {});
    for text in ["ab\ncd", "आज\nमूल्य"] {
        let job = LayoutJob::simple_singleline(text.to_owned(), Default::default(), Color32::WHITE);
        let galley = laid_out(&ctx, job);
        assert_eq!(row_texts(&galley, text), [text]);
    }
}

/// The repair must not change what a field looks like, so the plain layout is egui's own.
#[test]
fn a_field_is_laid_out_as_egui_lays_it_out() {
    for (multiline, password, color) in [
        (false, false, None),
        (true, false, Some(Color32::RED)),
        (false, true, None),
    ] {
        let ctx = context();
        let mut text = String::from("price today 0.125 and some more words to wrap");
        let mut jobs = Vec::new();
        for ours in [false, true] {
            frame(&ctx, Vec::new(), |ui| {
                // The settings cards lay their controls out right to left.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    let job = if ours {
                        let mut field = if multiline {
                            TextEdit::multiline(&mut text)
                        } else {
                            TextEdit::singleline(&mut text)
                        };
                        if let Some(color) = color {
                            field = field.text_color(color);
                        }
                        let field = field.password(password).desired_width(100.0);
                        field.show(ui).galley.job.clone()
                    } else {
                        let mut field = if multiline {
                            egui::TextEdit::multiline(&mut text)
                        } else {
                            egui::TextEdit::singleline(&mut text)
                        };
                        if let Some(color) = color {
                            field = field.text_color(color);
                        }
                        let field = field.password(password).desired_width(100.0);
                        field.show(ui).galley.job.clone()
                    };
                    jobs.push(job);
                });
            });
        }
        assert_eq!(
            *jobs[0], *jobs[1],
            "multiline={multiline} password={password}"
        );
    }
}

/// A field made with `egui::TextEdit` would panic again.
/// The numbered lines of `source` outside its `#[cfg(test)]` modules. Leans on rustfmt: a module
/// ends at the first closing brace indented as its `mod` line is.
fn app_lines(source: &str) -> Vec<(usize, &str)> {
    let mut lines = Vec::new();
    let mut module_end: Option<String> = None;
    let mut test_only = false;
    for (number, line) in source.lines().enumerate() {
        let code = line.trim_start();
        if let Some(end) = &module_end {
            if line == end {
                module_end = None;
            }
        } else if code == "#[cfg(test)]" {
            test_only = true;
        } else {
            let module = code.starts_with("mod ") || code.contains(" mod ");
            if test_only && module && code.ends_with('{') {
                module_end = Some(format!("{}}}", &line[..line.len() - code.len()]));
            } else {
                lines.push((number, line));
            }
            test_only &= code.starts_with("#[");
        }
    }
    lines
}

#[test]
fn no_field_is_made_from_egui_s_text_edit_outside_this_module() {
    fn walk(folder: &std::path::Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).expect("src") {
            let path = entry.expect("entry").path();
            let name = path.to_string_lossy().into_owned();
            if path.is_dir() {
                walk(&path, found);
            } else if name.ends_with(".rs")
                && !name.contains("tests")
                && !name.ends_with("kit/text_edit/mod.rs")
                && !name.ends_with("kit\\text_edit\\mod.rs")
            {
                let source = std::fs::read_to_string(&path).expect("source");
                for (number, line) in app_lines(&source) {
                    // Only the calls that make a field: `TextEdit::load_state` is fine.
                    let makes = [
                        "egui::TextEdit::singleline(",
                        "egui::TextEdit::multiline(",
                        ".text_edit_singleline(",
                        ".text_edit_multiline(",
                    ];
                    let imported = source.contains(" TextEdit,")
                        && !source.contains("kit::TextEdit")
                        && (line.contains(" TextEdit::singleline(")
                            || line.contains(" TextEdit::multiline("));
                    if imported || makes.iter().any(|call| line.contains(call)) {
                        found.push(format!("{name}:{}", number + 1));
                    }
                }
            }
        }
    }
    let mut found = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut found,
    );
    assert_eq!(found, Vec::<String>::new(), "use crate::ui::kit::TextEdit");
}

fn click(at: Pos2, button: egui::PointerButton) -> [Vec<Event>; 2] {
    let press = |pressed| Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    [
        vec![Event::PointerMoved(at), press(true)],
        vec![press(false)],
    ]
}

/// The menu must take nothing from around the field: not its selection, not its keyboard, and not
/// the popup it sits in.
#[test]
fn right_click_pastes_into_a_field_in_a_popup() {
    let mut screen = Screen::new(Vec2::new(300.0, 220.0));
    let mut text = "hello".to_owned();
    let popup = Id::unique("popup");
    let field = Id::unique("field");
    egui::Popup::open_id(&screen.ctx, popup);
    let mut returned = false;
    let mut body = |ui: &mut Ui| {
        // As a picker does: the key is read before its field is drawn.
        returned |= ui.input(|input| input.key_pressed(Key::Enter));
        let anchor = ui.label("anchor");
        egui::Popup::menu(&anchor)
            .id(popup)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                TextEdit::singleline(&mut text).id(field).show(ui);
            });
    };
    screen.run(Vec::new(), &mut body);
    screen.run(Vec::new(), &mut body);
    let ctx = screen.ctx.clone();
    let rect = ctx.read_response(field).expect("the field").rect;
    for events in click(rect.center(), egui::PointerButton::Primary) {
        screen.run(events, &mut body);
    }
    screen.run(vec![key(Key::A, Modifiers::COMMAND)], &mut body);
    for events in click(rect.center(), egui::PointerButton::Secondary) {
        screen.run(events, &mut body);
    }
    screen.run(Vec::new(), &mut body);
    // Return is not for what lies under the menu.
    screen.run(vec![key(Key::Enter, Modifiers::NONE)], &mut body);
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(field));
    // Esc is the menu's alone: it goes, the popup and the field's keyboard stay.
    screen.run(vec![key(Key::Escape, Modifiers::NONE)], &mut body);
    let output = screen.run(Vec::new(), &mut body);
    assert!(
        Screen::rect_of(&output, "Paste").is_none(),
        "the menu stayed"
    );
    assert!(egui::Popup::is_id_open(&ctx, popup), "Esc closed the popup");
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(field));
    for events in click(rect.center(), egui::PointerButton::Secondary) {
        screen.run(events, &mut body);
    }
    screen.run(Vec::new(), &mut body);
    let output = screen.run(Vec::new(), &mut body);
    let paste = Screen::rect_of(&output, "Paste")
        .expect("the menu")
        .center();
    screen.save("text-field-menu", output);

    let mut commands = Vec::new();
    for events in click(paste, egui::PointerButton::Primary) {
        let output = screen.run(events, &mut body);
        for window in output.viewport_output.into_values() {
            commands.extend(window.commands);
        }
    }
    assert!(commands.contains(&egui::ViewportCommand::RequestPaste));
    assert!(egui::Popup::is_id_open(&ctx, popup), "the popup closed");
    assert_eq!(ctx.memory(|memory| memory.focused()), Some(field));
    screen.run(vec![Event::Paste("bye".to_owned())], &mut body);
    assert_eq!(text, "bye", "the selection was lost");
    assert!(!returned, "Return reached what lies under the menu");
}

/// A click beside the menu is a click as ever: a field that commits when it is left has done so by
/// the time a button acts on the click.
#[test]
fn a_click_outside_the_menu_leaves_the_field() {
    let mut screen = Screen::new(Vec2::new(300.0, 220.0));
    let mut text = "14".to_owned();
    let field = Id::unique("field");
    let button = Id::unique("apply");
    let (mut left, mut applied_after_leaving) = (false, false);
    let mut body = |ui: &mut Ui| {
        left |= TextEdit::singleline(&mut text)
            .id(field)
            .show(ui)
            .response
            .lost_focus();
        ui.add_space(150.0);
        let apply = ui.button("Apply");
        ui.ctx()
            .data_mut(|data| data.insert_temp(button, apply.rect));
        applied_after_leaving |= apply.clicked() && left;
    };
    screen.run(Vec::new(), &mut body);
    screen.run(Vec::new(), &mut body);
    let ctx = screen.ctx.clone();
    let rect = ctx.read_response(field).expect("the field").rect;
    let apply: egui::Rect = ctx.data(|data| data.get_temp(button)).expect("the button");
    for events in click(rect.center(), egui::PointerButton::Secondary) {
        screen.run(events, &mut body);
    }
    screen.run(Vec::new(), &mut body);
    for events in click(apply.center(), egui::PointerButton::Primary) {
        screen.run(events, &mut body);
    }
    assert!(applied_after_leaving);
}

/// Two windows may draw a field of one id, as with the symbol picker.
#[test]
fn a_menu_stays_in_its_own_window() {
    let mut screen = Screen::new(Vec2::new(300.0, 220.0));
    let mut text = "BTC".to_owned();
    let field = Id::unique("field");
    let other = egui::ViewportId::from_hash_of("other window");
    let mut body = |ui: &mut Ui| {
        TextEdit::singleline(&mut text).id(field).show(ui);
    };
    for _ in 0..2 {
        screen.run(Vec::new(), &mut body);
        screen.run_in(other, Vec::new(), &mut body);
    }
    let rect = screen.ctx.read_response(field).expect("the field").rect;
    for events in click(rect.center(), egui::PointerButton::Secondary) {
        screen.run(events, &mut body);
        screen.run_in(other, Vec::new(), &mut body);
    }
    let here = screen.run(Vec::new(), &mut body);
    let there = screen.run_in(other, Vec::new(), &mut body);
    assert!(Screen::rect_of(&here, "Paste").is_some(), "the menu");
    assert!(
        Screen::rect_of(&there, "Paste").is_none(),
        "in both windows"
    );
}
