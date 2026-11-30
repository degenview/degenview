//! The outputs that keep a value per bar. A script only appends to those series while it runs (a
//! shift or `show_last` is applied to the copy handed out), so their lengths are enough to take a
//! run back; the rest of the output is copied. A series missing from a list below would be copied
//! with the rest: slower, never wrong.

use std::fmt::Debug;

use crate::pine::outputs::{
    ArrowOutput, CandleOutput, ColorOutput, FillOutput, MarkerOutput, PlotOutput,
};
use crate::pine::runtime::fast_hash::FastMap;

pub(super) trait PerBar: Clone + Debug {
    /// A copy of all but the per-bar series, and how long each of those is.
    fn mark(&mut self) -> (Self, Vec<usize>);

    /// Puts back what `mark` copied and cuts the series to their lengths then.
    fn restore(&mut self, marked: (Self, Vec<usize>));
}

macro_rules! per_bar {
    ($output:ty: $($series:ident),+) => {
        impl PerBar for $output {
            fn mark(&mut self) -> (Self, Vec<usize>) {
                let lengths = vec![$(self.$series.len()),+];
                // Out of the way of the clone, which then costs the same however long they are.
                let held = ($(std::mem::take(&mut self.$series),)+);
                let rest = self.clone();
                ($(self.$series,)+) = held;
                (rest, lengths)
            }

            fn restore(&mut self, (mut rest, lengths): (Self, Vec<usize>)) {
                let mut lengths = lengths.into_iter();
                $(
                    self.$series.truncate(lengths.next().unwrap_or_default());
                    rest.$series = std::mem::take(&mut self.$series);
                )+
                *self = rest;
            }
        }
    };
}

per_bar!(PlotOutput: values, colors);
per_bar!(MarkerOutput: values, prices, colors, texts, text_colors);
per_bar!(ArrowOutput: values, up_colors, down_colors);
per_bar!(ColorOutput: colors);
per_bar!(FillOutput: colors, gradients);
per_bar!(CandleOutput: bars);

/// What a checkpoint keeps of the outputs of one kind, by call site.
pub(super) type Marked<T> = FastMap<usize, (T, Vec<usize>)>;

pub(super) fn mark_all<T: PerBar>(outputs: &mut FastMap<usize, T>) -> Marked<T> {
    outputs
        .iter_mut()
        .map(|(site, output)| (*site, output.mark()))
        .collect()
}

/// Puts the outputs back as `mark_all` found them; one made since is dropped.
pub(super) fn restore_all<T: PerBar>(outputs: &mut FastMap<usize, T>, mut marked: Marked<T>) {
    outputs.retain(|site, output| {
        marked
            .remove(site)
            .map(|mark| output.restore(mark))
            .is_some()
    });
}
