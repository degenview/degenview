//! What the pointer holds over the charts: one drawing tool, the Zoom In mode, or nothing but the
//! cursor the user chose. The tool strip and the favorites bar light their buttons by it.

use crate::model::drawings::favorites::Favorite;
use crate::model::{CursorMode, Tool};

#[derive(Clone, Copy, Debug)]
pub struct Hand {
    /// The armed drawing tool; `Tool::Cursor` with none.
    pub tool: Tool,
    /// The Zoom In mode is on: a drag on a plot selects the rectangle to zoom to.
    pub zoom_armed: bool,
    /// The cursor the user chose, which waits while a tool or Zoom In holds the pointer.
    pub cursor: CursorMode,
}

impl Hand {
    /// Whether the pointer rests on the cursor: no drawing tool and not Zoom In in hand.
    pub fn is_at_rest(self) -> bool {
        self.tool == Tool::Cursor && !self.zoom_armed
    }

    /// Whether `item` is what the pointer holds: the armed tool, or the cursor in force.
    pub fn holds(self, item: Favorite) -> bool {
        match item {
            Favorite::Tool(tool) => self.tool == tool,
            Favorite::Cursor(mode) => self.is_at_rest() && self.cursor == mode,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_is_held_while_it_is_in_force_and_no_tool_or_zoom_holds_the_pointer() {
        const MIXED: [Favorite; 3] = [
            Favorite::Cursor(CursorMode::Dot),
            Favorite::Tool(Tool::Brush),
            Favorite::Cursor(CursorMode::Eraser),
        ];
        let held = |cursor, active_tool, zoom_armed| {
            let hand = Hand {
                tool: active_tool,
                zoom_armed,
                cursor,
            };
            MIXED.map(|item| hand.holds(item))
        };
        assert_eq!(
            held(CursorMode::Dot, Tool::Cursor, false),
            [true, false, false]
        );
        assert_eq!(
            held(CursorMode::Eraser, Tool::Cursor, false),
            [false, false, true]
        );
        assert_eq!(held(CursorMode::Cross, Tool::Cursor, false), [false; 3]);
        // With a tool in hand no cursor is.
        assert_eq!(
            held(CursorMode::Cross, Tool::Brush, false),
            [false, true, false]
        );
        assert_eq!(held(CursorMode::Dot, Tool::Cursor, true), [false; 3]);
    }
}
