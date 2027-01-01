//! The flyout menus the drawing tools are filed in: which groups each lists, and which menu a tool
//! is in. The tool strip has a tile per menu and the saved options remember a tool for each, so
//! both go by [`ToolMenu`] in place of a list of their own.

use super::tool::{Tool, ToolGroup};

/// One flyout menu of drawing tools. Every tool of [`Tool::GROUPED`] is in exactly one.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolMenu {
    /// Lines, channels and pitchforks.
    Lines,
    /// The Fibonacci and Gann tools.
    Fib,
    /// Chart patterns, Elliott waves and cycles.
    Patterns,
    /// Forecasting, volume and measurement.
    Forecast,
    /// Brushes, arrows and shapes.
    Shapes,
    /// Text and notes.
    Notes,
}

impl ToolMenu {
    /// Every menu, in the order of the strip's tiles.
    pub const ALL: [Self; 6] = [
        Self::Lines,
        Self::Fib,
        Self::Patterns,
        Self::Forecast,
        Self::Shapes,
        Self::Notes,
    ];

    /// The groups the menu lists, in order.
    pub const fn groups(self) -> &'static [ToolGroup] {
        match self {
            Self::Lines => &ToolGroup::LINE_MENU,
            Self::Fib => &ToolGroup::FIB_MENU,
            Self::Patterns => &ToolGroup::PATTERN_MENU,
            Self::Forecast => &ToolGroup::FORECAST_MENU,
            Self::Shapes => &ToolGroup::MENU,
            Self::Notes => &ToolGroup::NOTE_MENU,
        }
    }

    /// The tools the menu lists, in order.
    pub fn tools(self) -> impl Iterator<Item = Tool> {
        self.groups()
            .iter()
            .flat_map(|group| Tool::in_group(*group))
    }

    pub fn contains(self, tool: Tool) -> bool {
        self.groups().contains(&tool.spec().group)
    }

    /// The menu `tool` is in; `None` for the crosshair and the ruler, which have none.
    pub fn of(tool: Tool) -> Option<Self> {
        Self::ALL.into_iter().find(|menu| menu.contains(tool))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_with_a_menu_row_is_in_one_menu_and_the_others_in_none() {
        let listed: Vec<Tool> = ToolMenu::ALL
            .into_iter()
            .flat_map(ToolMenu::tools)
            .collect();
        assert_eq!(listed.len(), Tool::GROUPED.len());
        for tool in Tool::GROUPED {
            assert_eq!(
                listed.iter().filter(|other| **other == tool).count(),
                1,
                "{tool:?}"
            );
            let menu = ToolMenu::of(tool).expect("a menu");
            assert!(menu.tools().any(|other| other == tool), "{tool:?}");
        }
        for tool in [Tool::Cursor, Tool::Ruler] {
            assert_eq!(ToolMenu::of(tool), None, "{tool:?}");
        }
    }
}
