//! The sheets that make and manage portfolios: "New Portfolio" (a name and a base
//! currency) and "Manage Portfolios" (rename, reorder, duplicate, delete). Pure views over
//! plain values; the host owns the ledger and applies the actions.

mod create;
mod manage;

pub use create::{CreateOutcome, CreateState, show_create};
pub use manage::{ManageAction, ManageInput, ManageRow, ManageState, show_manage};
