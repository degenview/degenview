//! The size of a text field. egui 0.37 gives every `TextEdit` the least height of a control
//! (`interact_size.y`) and a button's padding, which makes fields taller than the wells they are
//! drawn in and leaves their text at the top. Here a field is as tall as its text and margin.

use eframe::egui::theme::{DefaultStyle, StyleProvider};
use eframe::egui::widget_style::{StyleArgs, TextEditStyle};
use eframe::egui::{self, Margin, Vec2};

/// The space around a framed field's text, unless the field sets its own.
const PADDING: Margin = Margin::symmetric(4, 2);

struct CompactTextEdit;

impl StyleProvider<TextEditStyle> for CompactTextEdit {
    fn style(&mut self, args: &StyleArgs<'_>) -> TextEditStyle {
        let mut field: TextEditStyle = DefaultStyle.style(args);
        field.atom_layout.min_size = Vec2::ZERO;
        // egui's margin is its padding less what the stroke and expansion take: swap the padding.
        let theirs: Margin = args.style.spacing.button_padding.into();
        field.atom_layout.frame.inner_margin =
            field.atom_layout.frame.inner_margin + PADDING - theirs;
        field
    }
}

pub(super) fn install(ctx: &egui::Context) {
    ctx.replace_widget_theme::<TextEditStyle>(CompactTextEdit);
}

#[cfg(test)]
mod tests {
    use eframe::egui::{self, FontId};

    #[test]
    fn a_text_field_is_as_tall_as_its_text_and_margin() {
        let ctx = egui::Context::default();
        crate::ui::theme::install_offscreen(&ctx);
        let mut heights = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut text = String::from("0.125");
            let font = FontId::proportional(13.0);
            let line = ui.fonts_mut(|fonts| fonts.row_height(&font));
            let framed = ui.add(egui::TextEdit::singleline(&mut text).font(font.clone()));
            let bare = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .font(font)
                    .frame(egui::Frame::NONE),
            );
            heights = Some((line, framed.rect.height(), bare.rect.height()));
        });
        output.textures_delta.clear();
        let (line, framed, bare) = heights.expect("drawn");
        assert!((framed - (line + 4.0)).abs() < 1.0, "{framed} {line}");
        assert!((bare - line).abs() < 1.0, "{bare} {line}");
    }
}
