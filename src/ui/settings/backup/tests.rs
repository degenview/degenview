use super::*;
use crate::host::backup::{Page, View};
use crate::store::backup::{self, Passphrase};
use crate::store::{SharedStore, Store};
use crate::ui::render_tests::Screen;
use std::sync::{Arc, Mutex};

fn review() -> View {
    let source = tempfile::tempdir().unwrap();
    let target = tempfile::tempdir().unwrap();
    let file = source.path().join("Sample.dgvbackup");
    std::fs::write(
        &file,
        include_bytes!("../../../store/backup/envelope/fixtures/empty-v1.dgvbackup"),
    )
    .unwrap();
    let store: SharedStore = Arc::new(Mutex::new(Store::open_in_memory().unwrap()));
    let review = backup::review(
        target.path(),
        &store,
        file,
        Passphrase::new("固定 v1 passphrase".into()),
    )
    .unwrap();
    let mut view = View::default();
    view.open = true;
    view.page = Page::Review(Box::new(review));
    view
}

#[test]
fn the_review_has_comparison_and_confirmation_in_the_pseudo_locale() {
    crate::i18n::with_locale(crate::i18n::Locale::PSEUDO, || {
        let mut view = review();
        let mut screen = Screen::new(egui::vec2(380.0, 620.0));
        let output = screen.run(Vec::new(), |ui| show(ui, &mut view));
        assert!(Screen::truncated_text(&output).is_empty());
        assert!(
            Screen::words(&output)
                .iter()
                .any(|text| text == tr!("On this device"))
        );
    });
}

#[test]
#[ignore = "renders the portable backup window for the user guide"]
fn portable_backup_gallery() {
    let mut view = review();
    let mut screen = Screen::new(egui::vec2(570.0, 620.0));
    screen.run(Vec::new(), |ui| show(ui, &mut view));
    let frame = screen.run(Vec::new(), |ui| show(ui, &mut view));
    screen.save("portable-backup-review", frame);
    view.page = Page::Start;
    let frame = screen.run(Vec::new(), |ui| show(ui, &mut view));
    screen.save("portable-backup", frame);
}
