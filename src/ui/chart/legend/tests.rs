use super::*;
use crate::model::BuiltIn;

#[test]
fn a_script_row_tooltip_can_open_with_the_visibility_button_present() {
    let ctx = egui::Context::default();
    theme::install_offscreen(&ctx);
    ctx.memory_mut(|memory| memory.set_everything_is_visible(true));
    let row = Row {
        key: IndicatorKey::Script(1),
        title: "Test indicator".to_owned(),
        full_title: "Test indicator".to_owned(),
        inputs: String::new(),
        values: Vec::new(),
        visible: true,
        pending: false,
        mark: None,
        has_settings: true,
        has_source: true,
        removable: true,
    };
    let look = Look {
        text: Color32::GRAY,
        fill: Color32::BLACK,
        up: Color32::GREEN,
        down: Color32::RED,
    };
    let live = Live {
        selected: Some(row.key),
        interactive: true,
        ..Default::default()
    };
    let place = Rect::from_min_size(pos2(8.0, 40.0), vec2(400.0, ROW_HEIGHT));
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let painter = ui.painter().clone();
        show_row(
            ui,
            &painter,
            1,
            &row,
            place,
            look,
            live,
            &mut Outcome::default(),
        );
    });
    output.textures_delta.clear();
    let row_id = Id::unique(("legend-row", 1_u64, row.key));
    assert!(egui::Tooltip::was_tooltip_open_last_frame(&ctx, row_id));
}

#[test]
fn a_long_name_never_pushes_a_rows_buttons_past_the_plot() {
    let ctx = egui::Context::default();
    theme::install_offscreen(&ctx);
    let area = Rect::from_min_size(Pos2::ZERO, vec2(280.0, 200.0));
    let key = IndicatorKey::BuiltIn(BuiltIn::Ema);
    let look = Look {
        text: Color32::GRAY,
        fill: Color32::BLACK,
        up: Color32::GREEN,
        down: Color32::RED,
    };
    // Under the pointer's pill, and a hidden row at rest with the eye it keeps.
    for (visible, selected) in [(true, true), (false, true), (false, false)] {
        let name = "A very long indicator name ".repeat(4);
        let plan = Plan {
            stacks: vec![Stack {
                pane: None,
                area,
                strip: false,
                rows: vec![Row {
                    key,
                    title: name.clone(),
                    full_title: name,
                    inputs: "20 close".to_owned(),
                    values: Vec::new(),
                    visible,
                    pending: false,
                    mark: None,
                    has_settings: true,
                    has_source: true,
                    removable: true,
                }],
            }],
            collapsed: false,
        };
        let live = Live {
            selected: selected.then_some(key),
            open: None,
            interactive: true,
        };
        let mut covered = Vec::new();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let painter = ui.painter().clone();
            covered = show(ui, &painter, 1, &plan, look, live).covered;
        });
        output.textures_delta.clear();
        assert!(!covered.is_empty());
        assert!(
            covered.iter().all(|rect| rect.right() <= area.right()),
            "visible {visible}, selected {selected}: {covered:?}"
        );
    }
}

#[test]
fn folded_legend_keeps_every_pane_row() {
    let area = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0));
    let plan = Plan {
        stacks: vec![
            Stack {
                pane: None,
                area,
                strip: false,
                rows: vec![],
            },
            Stack {
                pane: Some(1),
                area,
                strip: false,
                rows: vec![],
            },
            Stack {
                pane: Some(2),
                area,
                strip: true,
                rows: vec![],
            },
        ],
        collapsed: true,
    };
    let shown: Vec<_> = shown(&plan).map(|stack| stack.pane).collect();
    assert_eq!(shown, vec![Some(1), Some(2)]);
}

#[test]
fn unfolded_legend_shows_all_stacks() {
    let area = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0));
    let plan = Plan {
        stacks: vec![
            Stack {
                pane: None,
                area,
                strip: false,
                rows: vec![],
            },
            Stack {
                pane: Some(1),
                area,
                strip: false,
                rows: vec![],
            },
            Stack {
                pane: Some(2),
                area,
                strip: true,
                rows: vec![],
            },
        ],
        collapsed: false,
    };
    let shown: Vec<_> = shown(&plan).map(|stack| stack.pane).collect();
    assert_eq!(shown, vec![None, Some(1), Some(2)]);
}
