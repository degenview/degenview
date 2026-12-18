//! File ▸ Convert to v6: what the converter changed is shown for review, then applied as one undo
//! step.

use eframe::egui::{self, Key, ScrollArea};

use super::sheets::SHEET_WIDTH;
use super::{PineStudio, Sheet, editor};
use crate::i18n::tr;
use crate::store::scripts::registry::LibraryRegistry;
use crate::ui::icons::Icon;
use crate::ui::kit::{self, sheet};
use crate::ui::theme;
use degenview_pine::language::convert::{Concern, Conversion, Refusal, convert};

#[cfg(test)]
mod gallery;

pub(crate) struct ConvertSheet {
    /// The text the conversion was made from; typing since voids it.
    base: String,
    conversion: Conversion,
}

fn text(concern: Concern) -> &'static str {
    match concern {
        Concern::TransparencyDropped => tr!(
            "transp was removed. Give the colour its transparency with color.new() to keep the plot faded."
        ),
        Concern::DuplicateDropped => tr!("An argument given twice was reduced to the first."),
        Concern::WhenNotMoved => {
            tr!("when could not be moved. Put the call in an if of its own.")
        }
        Concern::ArgumentsNowConditional => tr!(
            "The order's arguments are now worked out only when the condition holds. Keep ta.* results in variables above the if."
        ),
        Concern::DefaultMargin => tr!(
            "v6 asks for a margin of 100% where none is named: entries beyond the funds are refused and margin calls close positions. margin_long = 0 and margin_short = 0 keep the v5 results."
        ),
        Concern::ExitLevels => tr!(
            "With both a price and a distance in ticks, v5 used the price. v6 uses the one reached first."
        ),
        Concern::Period => tr!("v6 writes timeframe.period with its number: 1D, 1W, 1M."),
        Concern::ColorShade => tr!("v6 draws this colour in another shade."),
        Concern::LabelText => tr!("A label's text is white by default in v6, not black."),
        Concern::LoopEnd => tr!(
            "v6 reads the loop's end again on every pass, and the loop changes it. Keep it in a variable before the loop."
        ),
        Concern::LazyOperand => tr!(
            "v6 runs this call only when the left side of and/or asks for it. Assign it to a variable first to keep the v5 results."
        ),
    }
}

impl PineStudio {
    /// Converts the open script and puts the result up for review.
    pub(super) fn begin_conversion(&mut self) {
        let Some(open) = self.open.as_ref() else {
            return;
        };
        let base = open.editor.source.clone();
        match convert(&base, &LibraryRegistry) {
            Ok(conversion) => {
                self.sheet = Some(Sheet::Convert(Box::new(ConvertSheet { base, conversion })));
            }
            Err(Refusal::NotV5) => {
                self.error = Some(tr!("Only a Pine Script v5 script can be converted.").to_owned());
            }
            Err(Refusal::DoesNotCompile) => {
                self.error = Some(
                    tr!("Only a script that compiles can be converted. Fix its errors first.")
                        .to_owned(),
                );
            }
        }
    }

    pub(super) fn convert_sheet(
        &mut self,
        ctx: &egui::Context,
        state: Box<ConvertSheet>,
    ) -> Option<Sheet> {
        let (mut apply, mut cancel) = (false, false);
        sheet::show(
            ctx,
            egui::Id::unique("pine-studio-convert"),
            SHEET_WIDTH,
            |ui| {
                ui.add_space(24.0);
                sheet::inset(ui, |ui| {
                    sheet::header(
                        ui,
                        Icon::DocText,
                        tr!("Convert to Pine Script v6"),
                        tr!(
                            "The new script may not behave exactly as the old one. Compare their results."
                        ),
                        theme::text_secondary(),
                    );
                    ui.add_space(12.0);
                    review(ui, &state.conversion);
                    ui.add_space(16.0);
                });
                sheet::footer(ui, |ui| {
                    apply = kit::sheet_button(ui, tr!("Convert"), true, true).clicked();
                    cancel = kit::sheet_button(ui, tr!("Cancel"), false, true).clicked();
                });
            },
        );
        if cancel || ctx.input(|input| input.key_pressed(Key::Escape)) {
            return None;
        }
        if !apply {
            return Some(Sheet::Convert(state));
        }
        let open = self.open.as_mut()?;
        if open.editor.source != state.base {
            self.error = Some(tr!("The script changed since. Convert it again.").to_owned());
            return None;
        }
        editor::apply_script(ctx, &mut open.editor, &state.conversion.source);
        open.editor.request_compile();
        None
    }
}

/// What is left to look at: what v6 still refuses, then what may behave differently.
fn review(ui: &mut egui::Ui, conversion: &Conversion) {
    if conversion.errors.is_empty() && conversion.notes.is_empty() {
        return;
    }
    ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mut row = |line: usize, message: &str, color| {
            ui.label(
                egui::RichText::new(tr!("Line {line}", line = line))
                    .small()
                    .color(theme::text_tertiary()),
            );
            ui.add(egui::Label::new(egui::RichText::new(message).color(color)).wrap());
            ui.add_space(8.0);
        };
        for error in &conversion.errors {
            row(error.range.start.line, &error.message, kit::ORANGE);
        }
        for note in &conversion.notes {
            row(note.line, text(note.concern), theme::text_secondary());
        }
    });
}
