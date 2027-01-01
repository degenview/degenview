//! The debug console: what was typed and what it came to.

use degenview_pine::debug::Watched;

/// The most lines it keeps.
const LIMIT: usize = 200;

/// One line of the debug console.
#[derive(Clone, Debug, PartialEq)]
pub struct ConsoleLine {
    /// Tells it from the lines before it and the ones a full console has dropped.
    id: u64,
    pub input: String,
    /// `None` while the script is asked, and for good when the session ends before it answers.
    pub result: Option<Watched>,
}

#[derive(Default)]
pub struct Console {
    lines: Vec<ConsoleLine>,
    next_id: u64,
}

impl Console {
    pub fn lines(&self) -> &[ConsoleLine] {
        &self.lines
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Adds a line that waits for its answer, and returns its id.
    pub fn ask(&mut self, input: &str) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.lines.push(ConsoleLine {
            id,
            input: input.to_owned(),
            result: None,
        });
        if self.lines.len() > LIMIT {
            self.lines.remove(0);
        }
        id
    }

    /// The answer to the line `id`, if the console still has it.
    pub fn answer(&mut self, id: u64, result: Watched) {
        if let Some(line) = self.lines.iter_mut().find(|line| line.id == id) {
            line.result = Some(result);
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }
}
