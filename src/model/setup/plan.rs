use super::step::{StepKey, StepSet};
use super::{Occasion, Seen};

/// A screen of the assistant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Page {
    Welcome,
    Step(StepKey),
    Finish,
}

/// The pages of one run of the assistant and where the person is on them.
///
/// The pages are fixed when the assistant opens; what is done is looked at again whenever the
/// person moves forward, because a key saved on one page can make another unnecessary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Plan {
    occasion: Occasion,
    pages: Vec<Page>,
    at: usize,
}

/// The plan for the moment the app starts, or `None` when there is nothing to ask.
///
/// A step is worth opening for when it is available, has not been shown and is not already set
/// up (a key can come from an environment variable, so "unseen" alone would nag). Steps that are
/// set up but unseen are still listed once something else opens the assistant, so the person sees
/// the whole picture.
pub fn on_launch(seen: &Seen, available: &[StepKey], done: &StepSet) -> Option<Plan> {
    let available: Vec<StepKey> = StepKey::ORDER
        .into_iter()
        .filter(|step| available.contains(step))
        .collect();
    let unseen: Vec<StepKey> = available
        .iter()
        .copied()
        .filter(|step| !seen.contains(*step))
        .collect();
    if unseen.iter().all(|step| is_done(*step, done)) {
        return None;
    }
    if seen.knows_none() {
        Some(Plan::new(Occasion::First, available))
    } else {
        Some(Plan::new(Occasion::New, unseen))
    }
}

/// The plan for an assistant opened by hand: every available step.
pub fn opened(available: &[StepKey]) -> Plan {
    let steps = StepKey::ORDER
        .into_iter()
        .filter(|step| available.contains(step))
        .collect();
    Plan::new(Occasion::Opened, steps)
}

/// Whether a step needs no page. An action is never done.
fn is_done(step: StepKey, done: &StepSet) -> bool {
    !step.is_action() && done.contains(&step)
}

impl Plan {
    /// The pages for `steps`, in the order given: a welcome, the steps and a finish. A single new
    /// step has no frame around it; it is one question, not a tour.
    pub fn new(occasion: Occasion, steps: Vec<StepKey>) -> Self {
        let pages = if occasion == Occasion::New && steps.len() == 1 {
            vec![Page::Step(steps[0])]
        } else {
            std::iter::once(Page::Welcome)
                .chain(steps.into_iter().map(Page::Step))
                .chain(std::iter::once(Page::Finish))
                .collect()
        };
        Self {
            occasion,
            pages,
            at: 0,
        }
    }

    pub fn occasion(&self) -> Occasion {
        self.occasion
    }

    pub fn page(&self) -> Page {
        self.pages[self.at]
    }

    /// The steps of the plan, in order.
    pub fn steps(&self) -> impl Iterator<Item = StepKey> + '_ {
        self.pages.iter().filter_map(|page| match page {
            Page::Step(step) => Some(*step),
            _ => None,
        })
    }

    pub fn current_step(&self) -> Option<StepKey> {
        match self.page() {
            Page::Step(step) => Some(step),
            _ => None,
        }
    }

    /// Where `step` is among the steps, counting from 0.
    pub fn index_of(&self, step: StepKey) -> Option<usize> {
        self.steps().position(|candidate| candidate == step)
    }

    pub fn has_welcome(&self) -> bool {
        self.pages.first() == Some(&Page::Welcome)
    }

    /// A plan of one step and nothing around it: no progress, no Back.
    pub fn is_single_step(&self) -> bool {
        self.pages.len() == 1
    }

    pub fn is_first_page(&self) -> bool {
        self.at == 0
    }

    pub fn is_last_page(&self) -> bool {
        self.at + 1 == self.pages.len()
    }

    /// "Step 3 of 7": the number of the current step, from 1, and how many steps there are. Not
    /// on the welcome and finish pages.
    pub fn position(&self) -> Option<(usize, usize)> {
        let step = self.current_step()?;
        Some((self.index_of(step)? + 1, self.steps().count()))
    }

    /// Moves to the next page that still has something to do: a step that is not done, or the
    /// finish. Returns `false` when there is none, which means the assistant is over.
    pub fn advance(&mut self, done: &StepSet) -> bool {
        let next = (self.at + 1..self.pages.len()).find(|&index| match self.pages[index] {
            Page::Step(step) => !is_done(step, done),
            Page::Welcome | Page::Finish => true,
        });
        match next {
            Some(index) => {
                self.at = index;
                true
            }
            None => false,
        }
    }

    /// One page back, whatever is done: Back returns to what the person just saw. Returns `false`
    /// on the first page.
    pub fn back(&mut self) -> bool {
        if self.at == 0 {
            return false;
        }
        self.at -= 1;
        true
    }

    /// Jumps to the page of `step`, for a step picked from the list. Nothing happens when the plan
    /// has no such step.
    pub fn show(&mut self, step: StepKey) {
        if let Some(index) = self.pages.iter().position(|page| *page == Page::Step(step)) {
            self.at = index;
        }
    }
}
