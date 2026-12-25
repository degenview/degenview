//! The arrays of a run. A handle names either elements of its own or a window onto another array
//! (`array.slice`), which holds none: reading, writing and resizing a window works on its parent.
//!
//! The rules are TradingView's, measured 2026-12-02 (`docs/agent-guides/pine.md`). A window covers
//! fixed positions of its parent, so what is inserted into or removed from the parent itself slides
//! under it. What goes in or out through the window moves its end, and the end of every window it
//! looks through. Where the parent no longer reaches that end, writing through the window brings
//! the end back to it, while reading leaves it where it was.
//!
//! TradingView refuses to nest slices past [`MAX_SLICE_DEPTH`], so a chain of windows is short.

use crate::runtime::rewind::Table;
use crate::runtime::value::RuntimeValue;

/// The most windows a slice may look through, itself included. A script that slices its slice bar
/// after bar stops at the twelfth, also when each was made on a bar of its own.
pub const MAX_SLICE_DEPTH: usize = 11;

/// What an array handle holds.
#[derive(Clone, Debug, PartialEq)]
pub enum Array {
    Own(Vec<RuntimeValue>),
    Window(Window),
}

/// `len` positions of the array `parent` from `from` on. A parent that has shrunk since may no
/// longer reach that far: the window then shows what is left, and shows more again once the parent
/// grows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub parent: usize,
    pub from: usize,
    pub len: usize,
    /// Taken after a `var` had claimed its array in the same execution: it comes apart from the
    /// array when the bar confirms (`builtins::array::detach_slices`). Settled when that
    /// execution ends, and kept by a slice that survives the tick.
    pub parted: bool,
}

impl Window {
    /// The elements it shows of a parent holding `parent_len`.
    fn visible(&self, parent_len: usize) -> usize {
        self.len.min(parent_len.saturating_sub(self.from))
    }
}

/// Where an array's elements are: `len` of them from `start` in the elements `root` owns. `start`
/// may lie past their end when `len` is 0.
#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub root: usize,
    pub start: usize,
    pub len: usize,
}

impl Span {
    /// The span's elements among its root's.
    pub fn of<'a>(&self, root: &'a [RuntimeValue]) -> &'a [RuntimeValue] {
        let start = self.start.min(root.len());
        &root[start..start + self.len]
    }
}

/// How the end of a window follows elements taken out through it. The two differ only where the
/// window reaches past its parent's end, and TradingView tells them apart there. `End` is a rule
/// of the window it was asked of alone: those it looks through see an element removed.
#[derive(Clone, Copy, Debug)]
pub enum Removal {
    /// `array.pop` and `array.shift`: the stored end moves by what was taken.
    End,
    /// `array.remove` and `array.clear`: the end is first brought back to the parent's size.
    Index,
}

/// A position asked of an array that does not reach it, `size` being what it holds.
#[derive(Debug, PartialEq)]
pub struct OutOfBounds {
    pub index: usize,
    pub size: usize,
}

impl Array {
    /// The values it keeps itself, which a window has none of.
    pub fn own(&self) -> &[RuntimeValue] {
        match self {
            Self::Own(items) => items,
            Self::Window(_) => &[],
        }
    }
}

/// The windows an array looks through, outermost last, and the array that owns the elements.
struct Chain {
    windows: Vec<Link>,
    root: usize,
}

struct Link {
    id: usize,
    window: Window,
    /// The elements its parent shows.
    parent_size: usize,
}

impl Chain {
    /// Where position `at` of the array is among the root's elements.
    fn in_root(&self, at: usize) -> usize {
        self.windows
            .iter()
            .fold(at, |at, link| at + link.window.from)
    }
}

/// A handle that names no array answers `None`, or holds nothing.
impl Table<Array> {
    pub fn span(&self, mut id: usize) -> Option<Span> {
        // `len` is what the windows passed so far allow, `start` where they begin.
        let (mut start, mut len) = (0, usize::MAX);
        loop {
            match self.get(&id)? {
                Array::Own(items) => {
                    return Some(Span {
                        root: id,
                        start,
                        len: len.min(items.len().saturating_sub(start)),
                    });
                }
                Array::Window(window) => {
                    len = len.min(window.len.saturating_sub(start));
                    start += window.from;
                    id = window.parent;
                }
            }
        }
    }

    /// The elements of the array, its own or those it is a window onto.
    pub fn items(&self, id: usize) -> Option<&[RuntimeValue]> {
        // Most arrays own their elements, found in one lookup.
        if let Array::Own(items) = self.get(&id)? {
            return Some(items);
        }
        let span = self.span(id)?;
        Some(span.of(self.get(&span.root)?.own()))
    }

    /// The array whose elements `sort` and `reverse` reorder for `id`. On TradingView a slice of
    /// a slice, however deep, takes them to the outermost slice, whose whole range they reorder.
    pub fn reordered(&self, mut id: usize) -> usize {
        while let Some(Array::Window(window)) = self.get(&id)
            && matches!(self.get(&window.parent), Some(Array::Window(_)))
        {
            id = window.parent;
        }
        id
    }

    /// `items`, to be written in place.
    pub fn items_mut(&mut self, id: usize) -> Option<&mut [RuntimeValue]> {
        let span = self.span(id)?;
        match self.get_mut(&span.root)? {
            Array::Own(items) => {
                let start = span.start.min(items.len());
                Some(&mut items[start..start + span.len])
            }
            Array::Window(_) => None,
        }
    }

    pub fn size(&self, id: usize) -> usize {
        self.span(id).map_or(0, |span| span.len)
    }

    /// The position after the last one the array is meant to hold: for a window its stored end,
    /// which a shrunk parent may not reach.
    pub fn end(&self, id: usize) -> usize {
        match self.get(&id) {
            Some(Array::Window(window)) => window.len,
            _ => self.size(id),
        }
    }

    /// Whether `id`, or an array it looks through, is a window that begins after its parent ends.
    pub fn starts_past_parent(&self, mut id: usize) -> bool {
        while let Some(Array::Window(window)) = self.get(&id) {
            if window.from > self.size(window.parent) {
                return true;
            }
            id = window.parent;
        }
        false
    }

    /// The parent position and size behind a slice whose stored end lies past a parent that has
    /// shrunk: `array.last` reads there on TradingView, though every other read stops short.
    pub fn overhang(&self, id: usize) -> Option<(usize, usize)> {
        let Some(Array::Window(window)) = self.get(&id) else {
            return None;
        };
        let (end, size) = (window.from + window.len, self.size(window.parent));
        (end > size).then(|| (end - 1, size))
    }

    /// Puts `values` in at `at`. Through a window they go into the array it looks at, and so on
    /// down the chain; each refuses a position it does not reach, the nearest one first, and
    /// nothing is written then.
    pub fn insert_at<V>(&mut self, id: usize, at: usize, values: V) -> Result<(), OutOfBounds>
    where
        V: IntoIterator<Item = RuntimeValue>,
        V::IntoIter: ExactSizeIterator,
    {
        let values = values.into_iter();
        let count = values.len();
        if count == 0 {
            return Ok(());
        }
        let Some(chain) = self.chain(id) else {
            return Ok(());
        };
        let mut position = at;
        for link in &chain.windows {
            position += link.window.from;
            if position > link.parent_size {
                return Err(OutOfBounds {
                    index: position,
                    size: link.parent_size,
                });
            }
        }
        let Some(Array::Own(items)) = self.get_mut(&chain.root) else {
            return Ok(());
        };
        // An array of its own has no link to have checked the position.
        if position > items.len() {
            return Err(OutOfBounds {
                index: position,
                size: items.len(),
            });
        }
        items.splice(position..position, values);
        for link in chain.windows {
            self.set_window_len(link.id, link.window.len.min(link.parent_size) + count);
        }
        Ok(())
    }

    /// Takes the `count` elements from `at` on out, and returns the first. The caller has checked
    /// that the array holds them.
    pub fn remove_at(
        &mut self,
        id: usize,
        at: usize,
        count: usize,
        removal: Removal,
    ) -> Option<RuntimeValue> {
        let chain = self.chain(id)?;
        let at = chain.in_root(at);
        let Array::Own(items) = self.get_mut(&chain.root)? else {
            return None;
        };
        let first = items.drain(at..at + count).next();
        for (above, link) in chain.windows.into_iter().enumerate() {
            let end = match removal {
                Removal::End if above == 0 => link.window.len,
                _ => link.window.len.min(link.parent_size),
            };
            self.set_window_len(link.id, end.saturating_sub(count));
        }
        first
    }

    /// After a write through a window: its end, and that of every window it looks through, comes
    /// back to its parent's size.
    pub fn clamp_ends(&mut self, id: usize) {
        let Some(chain) = self.chain(id) else {
            return;
        };
        for link in chain.windows {
            self.set_window_len(link.id, link.window.len.min(link.parent_size));
        }
    }

    /// The windows `id` looks through, itself included.
    pub fn depth(&self, mut id: usize) -> usize {
        let mut depth = 0;
        while let Some(Array::Window(window)) = self.get(&id) {
            id = window.parent;
            depth += 1;
        }
        depth
    }

    /// `id`'s chain, with each parent's size as it is now. Free for an array of its own.
    fn chain(&self, mut id: usize) -> Option<Chain> {
        let mut windows = Vec::new();
        let size = loop {
            match self.get(&id)? {
                Array::Own(items) => break items.len(),
                Array::Window(window) => {
                    windows.push(Link {
                        id,
                        window: *window,
                        parent_size: 0,
                    });
                    id = window.parent;
                }
            }
        };
        // From the elements out, each window shows a part of what its parent shows.
        windows.iter_mut().rev().fold(size, |parent_size, link| {
            link.parent_size = parent_size;
            link.window.visible(parent_size)
        });
        Some(Chain { windows, root: id })
    }

    /// `array.clear`: a window takes what it shows out of its parent and is left empty.
    pub fn clear_array(&mut self, id: usize) {
        let size = self.size(id);
        if size > 0 {
            self.remove_at(id, 0, size, Removal::Index);
        }
        self.set_window_len(id, 0);
    }

    fn set_window_len(&mut self, id: usize, len: usize) {
        if let Some(Array::Window(window)) = self.get_mut(&id) {
            window.len = len;
        }
    }
}
