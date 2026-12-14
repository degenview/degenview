use serde::{Deserialize, Serialize};

/// The theme chosen in Settings ▸ Appearance.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub enum AppTheme {
    System,
    Light,
    #[default]
    Dark,
}
