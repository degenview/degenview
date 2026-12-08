use super::sheet::Step;
use super::*;
use crate::model::custom::Draft;
use crate::ui::render_tests::{Screen, gallery_dir};
use crate::ui::settings::window::{SettingsSection, WINDOW_SIZE, page_shell};
use crate::ui::theme::AppTheme;
use degenview_data::decode::Format;
use degenview_data::detect::detect;
use degenview_data::mapping::{Mapping, ValueColumns};
use degenview_data_core::{DataKind, SymbolCode};

const CSV: &str = "Date,Open,High,Low,Close,Volume\n\
    2024-03-04,61200.5,62950,60800,62400,1200\n\
    2024-03-05,62400,69000,59005,63800,2900\n\
    2024-03-06,63800,67600,62800,66100,1700\n";

fn row(name: &str, state: ConnectionState, detail: Option<&str>, rejected: u64) -> SourceRow {
    let code = SymbolCode::parse("MY_FUND").unwrap();
    SourceRow {
        source: SourceDefinition {
            id: name.to_owned(),
            name: name.to_owned(),
            enabled: state != ConnectionState::Disabled,
            connector: Connector::File {
                path: format!("/Users/someone/Documents/research/exports/{name}"),
                format: Format::Ndjson,
                watch: true,
            },
            mapping: Mapping::new("t", ValueColumns::Ticks { price: "p".into() }),
            aliases: Default::default(),
        },
        series: vec![SymbolDefinition::new(code, name, DataKind::Candles)],
        status: SourceStatus {
            state,
            last_success_ms: Some(1_000_000),
            detail: detail.map(str::to_owned),
            ..SourceStatus::default()
        },
        rejected,
        observations: 12_480,
        covers: Some((1_600_000_000_000, 1_709_700_000_000)),
    }
}

fn rows() -> Vec<SourceRow> {
    vec![
        row("fund-nav.csv", ConnectionState::Connected, None, 0),
        row("sentiment.ndjson", ConnectionState::Connected, None, 3),
        row(
            "a-very-long-file-name-from-a-research-notebook-final-v2.csv",
            ConnectionState::ConfigurationInvalid,
            Some("row 1: Date is missing"),
            0,
        ),
    ]
}

fn sheet(step: Step) -> Sheet {
    let found = detect(CSV.as_bytes(), true).unwrap();
    let mut sheet = Sheet::default();
    sheet.step = step;
    sheet.path = "/Users/someone/fund.csv".to_owned();
    sheet.draft = Some(Draft::new(&sheet.path, found, Default::default()));
    sheet
}

/// Draws the page until it settles and returns what it asked for and the last frame.
fn draw(screen: &mut Screen, state: &mut State, input: &Input) -> (Vec<Action>, egui::FullOutput) {
    let mut actions = Vec::new();
    let mut last = None;
    for _ in 0..4 {
        last = Some(screen.run(Vec::new(), |ui| {
            ui.painter()
                .rect_filled(ui.max_rect(), 0.0, crate::ui::theme::background());
            let mut page = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect()));
            page_shell(
                &mut page,
                SettingsSection::DataSources,
                "Chart your own data. Each series is a symbol like CUSTOM:NAME.",
                |ui| body(ui, state, input, &mut actions),
            );
        }));
    }
    (actions, last.expect("a frame"))
}

fn views() -> Vec<(&'static str, State, Input)> {
    let input = |rows| Input {
        rows,
        now_ms: 1_200_000,
    };
    let state = |sheet| State {
        sheet,
        ..State::default()
    };
    vec![
        ("empty", state(None), input(Vec::new())),
        ("list", state(None), input(rows())),
        ("file", state(Some(sheet(Step::File))), input(Vec::new())),
        (
            "columns",
            state(Some(sheet(Step::Columns))),
            input(Vec::new()),
        ),
        (
            "series",
            state(Some(sheet(Step::Series))),
            input(Vec::new()),
        ),
    ]
}

#[test]
fn every_view_draws_without_asking_for_anything() {
    for (name, mut state, input) in views() {
        let mut screen = Screen::new(egui::vec2(616.0, 600.0));
        let (actions, output) = draw(&mut screen, &mut state, &input);
        assert_eq!(actions, [], "{name}");
        assert!(!Screen::words(&output).is_empty(), "{name}");
    }
}

/// Pictures for a person to look at. Run by hand:
/// `DEGENVIEW_GALLERY_DIR=… cargo test --lib data_sources -- --ignored`.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_data_sources_page() {
    if gallery_dir().is_none() {
        return;
    }
    let _theme = crate::ui::theme::RestoreDefaultTheme;
    let page = egui::vec2(WINDOW_SIZE.x - 224.0, WINDOW_SIZE.y);
    for (theme_name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
        for (name, mut state, input) in views() {
            let mut screen = Screen::new(page);
            egui_extras::install_image_loaders(&screen.ctx);
            crate::ui::theme::apply(&screen.ctx, app_theme);
            let (_, output) = draw(&mut screen, &mut state, &input);
            screen.save(&format!("data-sources-{name}-{theme_name}"), output);
        }
    }
}
