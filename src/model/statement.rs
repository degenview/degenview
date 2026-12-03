//! The words for the rows a statement could not turn into a line: what the IBKR tab lists at the side
//! of its table. The types are `degenview-broker-core`'s, which says nothing to a person, so the
//! sentence a reason is shown as is the app's, in the language in use.

use crate::i18n::tr;
use degenview_broker_core::SkipReason;

/// Why a row of the statement is not in the table, in the language in use.
pub fn reason_sentence(reason: SkipReason) -> &'static str {
    match reason {
        SkipReason::NotAChartable => tr!("Only shares and sold options are charted."),
        SkipReason::NoSymbol => tr!("The statement has no ticker for this row."),
        SkipReason::NoCostBasis => tr!("The statement has no cost basis for this row."),
        SkipReason::NoQuantity => tr!("The position is closed."),
        SkipReason::NoContract => tr!("The statement has no strike or expiry for this option."),
    }
}
