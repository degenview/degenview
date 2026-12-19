use super::*;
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
            let galley = one_glyph_per_char(ctx.fonts_mut(|fonts| fonts.layout_job(job)));
            let glyphs: usize = galley.rows.iter().map(|row| row.row.glyphs.len()).sum();
            assert_eq!(
                glyphs,
                text.chars().filter(|c| *c != '\n').count(),
                "{text:?}"
            );
        }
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
                && !name.ends_with("kit/text_edit.rs")
                && !name.ends_with("kit\\text_edit.rs")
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
