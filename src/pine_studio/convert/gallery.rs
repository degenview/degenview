//! Pictures of the review File ▸ Convert to v6 puts up, and of the script it leaves. Run by hand:
//! `DEGENVIEW_GALLERY_DIR=… cargo test --lib pine_studio::convert::gallery -- --ignored`.

use std::time::Duration;

use eframe::egui;

use crate::pine_studio::debug::studio_tests::Rig;
use crate::pine_studio::*;
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::theme::AppTheme;

const V5: &str = "//@version=5
strategy(\"EMA Cross\", overlay = true)
fast = ta.ema(close, 9)
slow = ta.ema(close, 21)
plot(fast, color = color.red, transp = 40)
plot(slow, color = color.teal)
strategy.entry(\"Long\", strategy.long, when = ta.crossover(fast, slow))
strategy.close(\"Long\", when = ta.crossunder(fast, slow))
";

fn frames(rig: &mut Rig, screen: &mut Screen, count: usize) -> egui::FullOutput {
    let mut last = None;
    for _ in 0..count {
        theme::sync(&screen.ctx);
        let manager = &mut rig.manager;
        last = Some(screen.run(Vec::new(), |ui| {
            manager.ui(ui, None);
        }));
        std::thread::sleep(Duration::from_millis(15));
    }
    last.expect("a frame")
}

#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_conversion_review() {
    if gallery_dir().is_none() {
        return;
    }
    for (name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        let mut rig = Rig::new(&format!("convert-gallery-{name}"));
        let mut screen = Screen::new(egui::vec2(1360.0, 860.0));
        theme::apply(&screen.ctx, app_theme);
        rig.set_source(V5);
        frames(&mut rig, &mut screen, 20);
        rig.manager.cmds.push(Cmd::ConvertToV6);
        let output = frames(&mut rig, &mut screen, 6);
        screen.save(&format!("convert-review-{name}"), output);
        assert!(matches!(rig.manager.sheet, Some(Sheet::Convert(_))));
    }
}
