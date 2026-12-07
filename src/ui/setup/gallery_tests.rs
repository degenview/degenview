//! Pictures of the Setup Assistant for a person to look at, run by hand:
//! `DEGENVIEW_GALLERY_DIR=<dir> cargo test -p degenview --lib gallery_of_the_setup_assistant -- --ignored`.

use super::tests::{
    ALL, Fixture, SMALLEST, WINDOW, contents, done_steps, every_page, plan_at, view,
};
use super::*;
use crate::model::setup::{Occasion, Page, StepKey};
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme::{self, AppTheme};

/// How many frames a picture is given: the sheet's sizing pass, the images, the slide and the fade.
const FRAMES: usize = 12;

#[test]
#[ignore = "writes pictures; run by hand"]
fn gallery_of_the_setup_assistant() {
    if gallery_dir().is_none() {
        return;
    }
    let _theme = theme::RestoreDefaultTheme;
    let few = [StepKey::Alpaca, StepKey::Oanda, StepKey::Tiingo];
    let mut pictures: Vec<(String, Plan, StepSet, bool)> = Vec::new();
    for (name, plan, done) in every_page() {
        pictures.push((name, plan, done, false));
    }
    pictures.push((
        "welcome-opened-looking".to_owned(),
        plan_at(Occasion::Opened, &ALL, Page::Welcome),
        StepSet::new(),
        true,
    ));
    pictures.push((
        "finish-short".to_owned(),
        plan_at(Occasion::New, &few, Page::Finish),
        done_steps(&[StepKey::Alpaca]),
        false,
    ));
    // `DEGENVIEW_GALLERY_ONLY=welcome-first,step-tiingo` draws just the pictures with these names (all
    // of them take a long while); `DEGENVIEW_GALLERY_THEMES=dark` and `..._SIZES=620x420` narrow it.
    let only: Vec<String> = std::env::var("DEGENVIEW_GALLERY_ONLY")
        .map(|names| names.split(',').map(str::to_owned).collect())
        .unwrap_or_default();
    let themes = std::env::var("DEGENVIEW_GALLERY_THEMES").unwrap_or_default();
    let only_size = std::env::var("DEGENVIEW_GALLERY_SIZES").unwrap_or_default();
    for (theme_name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        if !themes.is_empty() && !themes.contains(theme_name) {
            continue;
        }
        for (name, plan, done, looking) in &pictures {
            if !only.is_empty() && !only.contains(name) {
                continue;
            }
            let sizes: &[(&str, _)] = if matches!(
                name.as_str(),
                "welcome-first"
                    | "step-alpaca-set-up"
                    | "step-tiingo"
                    | "step-tradingview"
                    | "finish-partly"
                    | "welcome-opened-looking"
            ) {
                &[("1200x800", WINDOW), ("620x420", SMALLEST)]
            } else {
                &[("1200x800", WINDOW)]
            };
            for (size_name, size) in sizes {
                if !only_size.is_empty() && !only_size.contains(size_name) {
                    continue;
                }
                let fixture = Fixture::new();
                let found = contents();
                let setup = view(&fixture, plan, done, Some(&found), *looking);
                let mut forms = KeyForms::default();
                let mut screen = Screen::new(*size);
                egui_extras::install_image_loaders(&screen.ctx);
                theme::apply(&screen.ctx, app_theme);
                let mut last = None;
                for _ in 0..FRAMES {
                    last = Some(screen.run(Vec::new(), |ui| {
                        ui.painter()
                            .rect_filled(ui.max_rect(), 0.0, theme::background());
                        show(ui.ctx(), &setup, &mut forms);
                    }));
                }
                screen.save(
                    &format!("setup-{name}-{size_name}-{theme_name}"),
                    last.expect("a frame"),
                );
            }
        }
    }
}
