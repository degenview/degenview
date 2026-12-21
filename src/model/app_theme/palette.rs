use super::AppColor;
use crate::model::editor_theme::Rgba;

/// Every colour of an app theme.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppPalette([Rgba; AppColor::COUNT]);

impl AppPalette {
    pub fn from_fn(color: impl FnMut(AppColor) -> Rgba) -> Self {
        Self(AppColor::ALL.map(color))
    }

    pub fn get(&self, key: AppColor) -> Rgba {
        self.0[key.index()]
    }

    /// Lays a theme's own colour over its base.
    #[allow(dead_code)]
    pub fn set(&mut self, key: AppColor, color: Rgba) {
        self.0[key.index()] = color;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_colour_has_its_own_place_and_key() {
        let mut keys: Vec<_> = AppColor::ALL.iter().map(|key| key.key()).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), AppColor::COUNT);
        for (index, key) in AppColor::ALL.into_iter().enumerate() {
            assert_eq!(key.index(), index);
        }
    }
}
