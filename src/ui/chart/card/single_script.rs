//! One script on a card with no chart tab around it, for the card's own tests.

use super::ChartCard;
use crate::model::pine::instance::PineInstance;
use degenview_pine::compiler::program::VisualOutput;

/// The instance [`ChartCard::set_pine_source`] runs.
pub const INSTANCE: u64 = 0;

impl ChartCard {
    /// Sets (or clears) the one script the card runs; a newer source keeps the instance.
    pub fn set_pine_source(&mut self, source: Option<String>) {
        match source {
            Some(source) => match self.instances.first_mut() {
                Some(instance) if instance.id == INSTANCE => instance.source = source.into(),
                _ => {
                    self.instances = vec![PineInstance::new(INSTANCE, None, "Script", &source)];
                    self.forget_absent_declarations();
                    self.pine.stop_all();
                }
            },
            None => {
                self.instances.clear();
                self.forget_absent_declarations();
                self.pine.stop_all();
            }
        }
    }

    pub fn pine_visual(&self) -> Option<&VisualOutput> {
        self.pine.output(INSTANCE)
    }
}
