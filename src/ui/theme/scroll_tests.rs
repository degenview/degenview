use eframe::egui;

#[test]
fn a_scroll_position_past_the_end_is_the_end_in_the_same_frame() {
    let ctx = egui::Context::default();
    super::install_offscreen(&ctx);
    let frame = |to: Option<f32>| {
        let mut offsets = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut area = egui::ScrollArea::vertical()
                .max_height(100.0)
                .auto_shrink([false, false]);
            if let Some(to) = to {
                area = area.vertical_scroll_offset(to);
            }
            let shown = area.show_rows(ui, 20.0, 40, |ui, rows| {
                for row in rows {
                    ui.label(row.to_string());
                }
            });
            let end = shown.content_size.y - shown.inner_rect.height();
            offsets = Some((shown.state.unclamped_offset().y, end));
        });
        output.textures_delta.clear();
        offsets.expect("drawn")
    };
    // The area learns how long its content is.
    frame(None);
    frame(None);
    let (offset, end) = frame(Some(10_000.0));
    assert!((offset - end).abs() < 1.0, "{offset} {end}");
}
