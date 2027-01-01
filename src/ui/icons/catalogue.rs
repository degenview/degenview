//! Every icon with its drawing. An entry of `icons!` is all there is to adding one: it makes the
//! variant of [`Icon`] and gives it its parts, so neither can exist without the other.
//!
//! Coordinates are on a 16×16 grid, x to the right and y down. An icon that can be listed as
//! [`Part`]s is; what must be worked out is a function in [`shapes`](super::shapes).
//! rustfmt leaves the table as it is written.

use super::part::{
    Part::{self, *},
    Step::*,
};
use super::pen::At;
use super::shapes::*;

macro_rules! icons {
    ($($(#[$doc:meta])* $name:ident = $parts:expr,)*) => {
        /// The glyph set the app draws.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Icon {
            $($(#[$doc])* $name,)*
        }

        /// What each icon is made of, in the order of its variants.
        static DRAWINGS: &[&[Part]] = &[$($parts),*];

        #[cfg(test)]
        pub(super) const ALL: &[Icon] = &[$(Icon::$name),*];
    };
}

impl Icon {
    pub(super) fn parts(self) -> &'static [Part] {
        DRAWINGS[self as usize]
    }
}

/// A bell without its clapper.
const BELL: &[At] = &[
    (3.5, 11.5),
    (4.5, 10.0),
    (4.5, 7.0),
    (5.5, 4.5),
    (8.0, 3.5),
    (10.5, 4.5),
    (11.5, 7.0),
    (11.5, 10.0),
    (12.5, 11.5),
];

/// The two lids of an eye.
const EYE: &[At] = &[
    (1.5, 8.0),
    (4.0, 5.0),
    (8.0, 3.8),
    (12.0, 5.0),
    (14.5, 8.0),
    (12.0, 11.0),
    (8.0, 12.2),
    (4.0, 11.0),
    (1.5, 8.0),
];

/// A folder's back with its tab, as one outline.
const FOLDER: &[At] = &[
    (2.0, 13.0),
    (2.0, 3.0),
    (6.2, 3.0),
    (7.8, 4.8),
    (14.0, 4.8),
    (14.0, 13.0),
    (2.0, 13.0),
];

const BOLT: &[At] = &[
    (9.2, 1.4),
    (3.6, 9.0),
    (7.4, 9.0),
    (6.6, 14.6),
    (12.4, 6.8),
    (8.6, 6.8),
];

/// [`Icon::Undo`], and mirrored [`Icon::Redo`].
const UNDO: &[Part] = &[
    Line(&[(5.6, 2.8), (2.6, 5.8), (5.6, 8.8)]),
    Path(&[To((2.8, 5.8)), Around((8.4, 9.4), 4.6, -125.0, 70.0)]),
];

/// [`Icon::Restart`], and mirrored [`Icon::ResetView`].
const RESTART: &[Part] = &[
    Arc((8.0, 8.0), 5.4, 30.0, 330.0),
    Line(&[(13.5, 1.9), (13.2, 5.0), (10.0, 4.7)]),
];

icons! {
    // Signs.

    Plus = &[
        Line(&[(8.0, 3.0), (8.0, 13.0)]),
        Line(&[(3.0, 8.0), (13.0, 8.0)]),
    ],
    /// A plus in a ring: compare or add a symbol.
    PlusCircle = &[
        Ring((8.0, 8.0), 6.4),
        Line(&[(8.0, 5.0), (8.0, 11.0)]),
        Line(&[(5.0, 8.0), (11.0, 8.0)]),
    ],
    Minus = &[Line(&[(3.0, 8.0), (13.0, 8.0)])],
    Check = &[Line(&[(3.0, 8.5), (6.5, 12.0), (13.0, 4.5)])],
    CheckCircle = &[
        Ring((8.0, 8.0), 6.6),
        Line(&[(5.0, 8.2), (7.2, 10.4), (11.2, 5.8)]),
    ],
    CheckCircleFill = &[
        Dot((8.0, 8.0), 7.0),
        Cut(1.6, &[Line(&[(4.8, 8.2), (7.1, 10.5), (11.3, 5.8)])]),
    ],
    CheckmarkSeal = &[
        Draw(seal),
        Line(&[(5.2, 8.2), (7.2, 10.2), (10.9, 5.9)]),
    ],
    Xmark = &[
        Line(&[(3.5, 3.5), (12.5, 12.5)]),
        Line(&[(12.5, 3.5), (3.5, 12.5)]),
    ],
    XmarkCircleFill = &[
        Dot((8.0, 8.0), 7.0),
        Cut(1.5, &[Segment((5.6, 5.6), (10.4, 10.4)), Segment((10.4, 5.6), (5.6, 10.4))]),
    ],
    XmarkOctagonFill = &[
        Draw(octagon),
        Cut(1.6, &[Segment((5.5, 5.5), (10.5, 10.5)), Segment((10.5, 5.5), (5.5, 10.5))]),
    ],
    InfoCircle = &[
        Dot((8.0, 8.0), 7.0),
        Cut(1.6, &[Segment((8.0, 7.2), (8.0, 11.6)), Dot((8.0, 4.9), 0.95)]),
    ],
    Triangle = &[Closed(&[(8.0, 2.0), (14.5, 13.5), (1.5, 13.5)])],
    TriangleFill = &[
        Fill(&[(8.0, 1.6), (14.8, 13.8), (1.2, 13.8)]),
        Cut(1.5, &[Segment((8.0, 6.0), (8.0, 9.6)), Dot((8.0, 11.6), 0.85)]),
    ],
    /// A hexagon outline, a stop sign: the Stop order type.
    StopSign = &[Draw(|pen| hexagon(pen, 6.4))],
    Circle = &[Ring((8.0, 8.0), 6.6)],
    CircleDashed = &[Draw(dashed_circle)],
    OneCircle = &[
        Ring((8.0, 8.0), 6.6),
        Line(&[(6.4, 5.6), (8.4, 4.4), (8.4, 11.6)]),
    ],
    Diamond = &[Closed(&[(8.0, 1.5), (14.5, 8.0), (8.0, 14.5), (1.5, 8.0)])],
    /// A ring around a dot: where a take-profit sits.
    Target = &[
        Ring((8.0, 8.0), 6.2),
        Ring((8.0, 8.0), 3.0),
        Dot((8.0, 8.0), 0.9),
    ],
    /// A shield outline: a stop loss protects the position.
    Shield = &[
        Closed(&[
            (8.0, 1.8), (13.2, 3.6), (13.0, 8.2), (11.4, 11.4), (8.0, 14.2), (4.6, 11.4),
            (3.0, 8.2), (2.8, 3.6),
        ]),
    ],
    Star = &[Draw(|pen| pen.closed(five_pointed(pen, 6.6, 3.0)))],
    StarFill = &[Draw(|pen| pen.fill(&five_pointed(pen, 6.9, 3.2)))],
    Ellipsis = &[
        Dot((3.0, 8.0), 1.35),
        Dot((8.0, 8.0), 1.35),
        Dot((13.0, 8.0), 1.35),
    ],
    Percent = &[
        Line(&[(12.8, 3.0), (3.2, 13.0)]),
        Ring((4.6, 4.6), 2.0),
        Ring((11.4, 11.4), 2.0),
    ],
    Hash = &[
        Line(&[(6.0, 2.5), (4.5, 13.5)]),
        Line(&[(11.5, 2.5), (10.0, 13.5)]),
        Line(&[(2.5, 5.8), (13.5, 5.8)]),
        Line(&[(2.0, 10.2), (13.0, 10.2)]),
    ],

    // Arrows and chevrons.

    ChevronDown = &[Line(&[(3.5, 6.0), (8.0, 10.5), (12.5, 6.0)])],
    ChevronUp = &[Line(&[(3.5, 10.0), (8.0, 5.5), (12.5, 10.0)])],
    ChevronRight = &[Line(&[(6.0, 3.5), (10.5, 8.0), (6.0, 12.5)])],
    ChevronLeft = &[Line(&[(10.0, 3.5), (5.5, 8.0), (10.0, 12.5)])],
    /// Two chevrons pointing right: to the newest bar.
    ChevronsRight = &[
        Line(&[(2.5, 3.5), (7.0, 8.0), (2.5, 12.5)]),
        Line(&[(8.0, 3.5), (12.5, 8.0), (8.0, 12.5)]),
    ],
    ChevronUpDown = &[
        Line(&[(4.5, 6.2), (8.0, 2.8), (11.5, 6.2)]),
        Line(&[(4.5, 9.8), (8.0, 13.2), (11.5, 9.8)]),
    ],
    ArrowUpRight = &[
        Line(&[(4.0, 12.0), (12.0, 4.0)]),
        Line(&[(6.0, 4.0), (12.0, 4.0), (12.0, 10.0)]),
    ],
    ArrowDownRight = &[
        Line(&[(4.0, 4.0), (12.0, 12.0)]),
        Line(&[(12.0, 6.0), (12.0, 12.0), (6.0, 12.0)]),
    ],
    ArrowUp = &[
        Line(&[(8.0, 13.5), (8.0, 2.8)]),
        Line(&[(3.8, 7.0), (8.0, 2.8), (12.2, 7.0)]),
    ],
    ArrowDown = &[
        Line(&[(8.0, 2.5), (8.0, 13.2)]),
        Line(&[(3.8, 9.0), (8.0, 13.2), (12.2, 9.0)]),
    ],
    ArrowLeftRight = &[
        Line(&[(2.0, 5.2), (13.5, 5.2)]),
        Line(&[(10.6, 2.4), (13.5, 5.2), (10.6, 8.0)]),
        Line(&[(14.0, 10.8), (2.5, 10.8)]),
        Line(&[(5.4, 8.0), (2.5, 10.8), (5.4, 13.6)]),
    ],
    ArrowUpDown = &[
        // The same two arrows turned: a price goes up and down through a level.
        Line(&[(5.2, 2.0), (5.2, 13.5)]),
        Line(&[(2.4, 10.6), (5.2, 13.5), (8.0, 10.6)]),
        Line(&[(10.8, 14.0), (10.8, 2.5)]),
        Line(&[(8.0, 5.4), (10.8, 2.5), (13.6, 5.4)]),
    ],
    ArrowUpRightSquare = &[
        Line(&[(7.0, 2.5), (3.0, 2.5), (3.0, 13.0), (13.5, 13.0), (13.5, 9.0)]),
        Line(&[(7.5, 8.5), (14.0, 2.0)]),
        Line(&[(9.5, 2.0), (14.0, 2.0), (14.0, 6.5)]),
    ],
    ArrowDownRightCircle = &[
        Ring((8.0, 8.0), 6.9),
        Line(&[(5.3, 5.3), (10.6, 10.6)]),
        Line(&[(10.7, 6.4), (10.7, 10.7), (6.4, 10.7)]),
    ],
    /// The return key's bent arrow: down, then left.
    Return = &[
        Line(&[(12.5, 3.0), (12.5, 9.0), (3.5, 9.0)]),
        Line(&[(6.5, 6.0), (3.5, 9.0), (6.5, 12.0)]),
    ],
    /// The shift key's outline: an arrow pointing up with a short stem.
    Shift = &[
        Closed(&[
            (8.0, 2.4), (13.4, 8.2), (10.0, 8.2), (10.0, 13.4), (6.0, 13.4), (6.0, 8.2), (2.6, 8.2),
        ]),
    ],
    Exchange = &[
        Line(&[(2.0, 5.0), (13.3, 5.0), (10.6, 2.4)]),
        Line(&[(13.3, 5.0), (10.6, 7.6)]),
        Line(&[(14.0, 11.0), (2.7, 11.0), (5.4, 8.4)]),
        Line(&[(2.7, 11.0), (5.4, 13.6)]),
    ],
    Repeat = &[
        Line(&[(2.5, 9.0), (2.5, 5.0), (13.0, 5.0)]),
        Line(&[(10.8, 2.8), (13.0, 5.0), (10.8, 7.2)]),
        Line(&[(13.5, 7.0), (13.5, 11.0), (3.0, 11.0)]),
        Line(&[(5.2, 8.8), (3.0, 11.0), (5.2, 13.2)]),
    ],
    Cycle = &[
        Draw(half_turns),
        Line(&[(12.6, 2.6), (13.8, 5.8), (10.4, 6.0)]),
        Line(&[(3.4, 13.4), (2.2, 10.2), (5.6, 10.0)]),
    ],
    Undo = UNDO,
    /// Undo's mirror image.
    Redo = &[Mirrored(UNDO)],
    /// A circular arrow turning back: Restart's mirror image.
    ResetView = &[Mirrored(RESTART)],
    Download = &[
        Line(&[(8.0, 2.5), (8.0, 10.0)]),
        Line(&[(4.8, 7.0), (8.0, 10.2), (11.2, 7.0)]),
        Line(&[(2.5, 11.0), (2.5, 13.5), (13.5, 13.5), (13.5, 11.0)]),
    ],
    ShareUp = &[
        Line(&[(5.6, 6.0), (3.0, 6.0), (3.0, 14.2), (13.0, 14.2), (13.0, 6.0), (10.4, 6.0)]),
        Line(&[(8.0, 1.6), (8.0, 10.0)]),
        Line(&[(5.4, 4.2), (8.0, 1.6), (10.6, 4.2)]),
    ],
    /// An arrow into a vertical bar: bring that bar into view.
    ScrollToBar = &[
        Line(&[(13.2, 2.6), (13.2, 13.4)]),
        Line(&[(2.0, 8.0), (10.4, 8.0)]),
        Line(&[(7.4, 5.0), (10.4, 8.0), (7.4, 11.0)]),
    ],

    // Commands and objects.

    Magnifier = &[
        Ring((7.0, 7.0), 4.4),
        Line(&[(10.3, 10.3), (13.6, 13.6)]),
    ],
    /// A thin lens with a short handle toward the bottom right, a plus centred in it.
    ZoomIn = &[
        Ring((6.6, 6.6), 4.6),
        Line(&[(10.1, 10.1), (13.8, 13.8)]),
        Line(&[(4.6, 6.6), (8.6, 6.6)]),
        Line(&[(6.6, 4.6), (6.6, 8.6)]),
    ],
    ZoomOut = &[
        Ring((6.6, 6.6), 4.6),
        Line(&[(10.1, 10.1), (13.8, 13.8)]),
        Line(&[(4.6, 6.6), (8.6, 6.6)]),
    ],
    Maximize = &[
        // Four corners pointing out.
        Line(&[(2.5, 6.0), (2.5, 2.5), (6.0, 2.5)]),
        Line(&[(10.0, 2.5), (13.5, 2.5), (13.5, 6.0)]),
        Line(&[(13.5, 10.0), (13.5, 13.5), (10.0, 13.5)]),
        Line(&[(6.0, 13.5), (2.5, 13.5), (2.5, 10.0)]),
    ],
    Restore = &[
        // The same corners pointing in.
        Line(&[(2.0, 5.5), (5.5, 5.5), (5.5, 2.0)]),
        Line(&[(10.5, 2.0), (10.5, 5.5), (14.0, 5.5)]),
        Line(&[(14.0, 10.5), (10.5, 10.5), (10.5, 14.0)]),
        Line(&[(5.5, 14.0), (5.5, 10.5), (2.0, 10.5)]),
    ],
    Eye = &[
        Line(EYE),
        Ring((8.0, 8.0), 2.0),
    ],
    EyeSlash = &[
        Line(EYE),
        Ring((8.0, 8.0), 2.0),
        Line(&[(3.0, 13.5), (13.0, 2.5)]),
    ],
    /// A thumbtack: keeps a panel where it is.
    Pin = &[
        Closed(&[(5.6, 2.2), (10.4, 2.2), (10.4, 6.4), (12.2, 8.4), (3.8, 8.4), (5.6, 6.4)]),
        Line(&[(8.0, 8.4), (8.0, 13.8)]),
    ],
    Sliders = &[
        Line(&[(2.0, 3.5), (14.0, 3.5)]),
        Dot((10.0, 3.5), 1.9),
        Line(&[(2.0, 8.0), (14.0, 8.0)]),
        Dot((5.5, 8.0), 1.9),
        Line(&[(2.0, 12.5), (14.0, 12.5)]),
        Dot((9.5, 12.5), 1.9),
    ],
    Filter = &[
        Line(&[
            (2.5, 3.5), (13.5, 3.5), (9.4, 8.2), (9.4, 12.8), (6.6, 11.4), (6.6, 8.2), (2.5, 3.5),
        ]),
    ],
    /// A hexagon with a hub: the toolbar's chart settings.
    Gear = &[
        Draw(|pen| hexagon(pen, 6.6)),
        Ring((8.0, 8.0), 2.3),
    ],
    Switch = &[
        Frame((1.5, 4.5), (14.5, 11.5), 3.5),
        Dot((11.0, 8.0), 2.0),
    ],
    Key = &[
        Ring((5.0, 10.5), 3.0),
        Line(&[(7.2, 8.3), (13.5, 2.0)]),
        Line(&[(11.5, 4.0), (13.5, 6.0)]),
    ],
    LockFill = &[
        Block((3.0, 7.2), (13.0, 14.2), 1.6),
        Arc((8.0, 7.2), 3.2, 180.0, 360.0),
        Line(&[(4.8, 7.2), (4.8, 6.6)]),
    ],
    LockOpen = &[
        Frame((3.0, 7.4), (13.0, 14.0), 1.6),
        Path(&[Around((8.0, 6.6), 3.2, 180.0, 360.0), To((11.2, 3.4))]),
    ],
    Link = &[
        Line(&[(6.8, 9.2), (9.2, 6.8)]),
        Line(&[(7.4, 4.6), (8.2, 3.8), (11.4, 3.8), (12.4, 4.8), (12.4, 7.0), (11.6, 7.8)]),
        Line(&[(8.6, 11.4), (7.8, 12.2), (4.6, 12.2), (3.6, 11.2), (3.6, 9.0), (4.4, 8.2)]),
    ],
    /// Two links of a chain on the diagonal, locked into each other.
    ChainLinked = &[
        Draw(|pen| chain_link(pen, (5.3, 10.7))),
        Draw(|pen| chain_link(pen, (10.7, 5.3))),
    ],
    CopyDoc = &[
        Frame((5.5, 5.5), (13.5, 14.0), 1.5),
        Line(&[(3.0, 10.5), (2.5, 10.5), (2.5, 2.5), (10.0, 2.5), (10.0, 3.5)]),
    ],
    Clipboard = &[
        Frame((3.5, 3.5), (12.5, 14.5), 1.5),
        Frame((6.0, 1.8), (10.0, 4.6), 1.0),
        Line(&[(6.0, 8.0), (10.0, 8.0)]),
        Line(&[(6.0, 10.5), (10.0, 10.5)]),
    ],
    /// Cut: two rings, and blades crossing above them.
    Scissors = &[
        Ring((4.5, 11.8), 2.2),
        Ring((11.5, 11.8), 2.2),
        Line(&[(5.9, 10.2), (12.0, 2.0)]),
        Line(&[(10.1, 10.2), (4.0, 2.0)]),
    ],
    Pencil = &[
        Closed(&[(10.6, 2.4), (13.6, 5.4), (5.6, 13.4), (2.2, 13.8), (2.6, 10.4)]),
        Line(&[(9.0, 4.0), (12.0, 7.0)]),
    ],
    Paintbrush = &[
        Closed(&[(13.8, 1.8), (14.4, 2.4), (8.4, 9.6), (6.6, 8.0)]),
        Fill(&[
            (6.0, 8.6), (7.8, 10.2), (7.0, 12.6), (4.2, 14.2), (1.6, 14.4), (2.6, 12.6),
            (3.4, 10.0),
        ]),
    ],
    Palette = &[
        Ring((8.0, 8.0), 6.4),
        Dot((5.2, 6.2), 0.9),
        Dot((8.0, 4.8), 0.9),
        Dot((10.8, 6.4), 0.9),
    ],
    Trash = &[
        Line(&[(2.0, 4.0), (14.0, 4.0)]),
        Line(&[(6.0, 4.0), (6.0, 2.2), (10.0, 2.2), (10.0, 4.0)]),
        Line(&[(3.6, 4.0), (4.5, 14.0), (11.5, 14.0), (12.4, 4.0)]),
        Line(&[(6.6, 6.8), (6.8, 11.4)]),
        Line(&[(9.4, 6.8), (9.2, 11.4)]),
    ],
    /// A paperclip: attach a file.
    Paperclip = &[
        Line(&[
            (14.3, 7.4), (8.2, 13.5), (6.9, 14.4), (5.3, 14.7), (3.8, 14.4), (2.5, 13.5),
            (1.6, 12.2), (1.3, 10.7), (1.6, 9.1), (2.5, 7.8), (8.6, 1.7), (9.5, 1.1), (10.5, 0.9),
            (11.5, 1.1), (12.4, 1.7), (13.0, 2.6), (13.2, 3.6), (13.0, 4.6), (12.4, 5.5),
            (6.3, 11.6), (5.7, 12.0), (5.0, 12.0), (4.4, 11.6), (4.0, 11.0), (4.0, 10.3),
            (4.4, 9.7), (10.0, 4.1),
        ]),
    ],
    /// A camera: the body with its viewfinder bump, and the lens.
    Camera = &[
        Line(&[(4.8, 4.6), (6.0, 2.8), (10.0, 2.8), (11.2, 4.6)]),
        Frame((1.5, 4.6), (14.5, 13.2), 2.2),
        Ring((8.0, 8.9), 2.5),
    ],
    Tag = &[
        Closed(&[(2.4, 2.4), (8.4, 2.4), (14.0, 8.0), (8.0, 14.0), (2.4, 8.4)]),
        Dot((5.4, 5.4), 1.1),
    ],
    /// A folder: a group of drawings in the Object tree.
    Folder = &[Line(FOLDER)],
    /// A folder with a plus: group the selected drawings.
    FolderPlus = &[
        Line(FOLDER),
        Line(&[(8.0, 6.8), (8.0, 11.0)]),
        Line(&[(5.9, 8.9), (10.1, 8.9)]),
    ],
    Books = &[
        Frame((2.0, 2.5), (5.0, 13.5), 0.8),
        Frame((6.0, 2.5), (9.0, 13.5), 0.8),
        Line(&[(10.3, 3.5), (13.2, 2.8), (14.6, 12.3), (11.5, 13.0), (10.3, 3.5)]),
    ],
    DocText = &[
        Closed(&[(3.0, 1.8), (9.6, 1.8), (13.0, 5.2), (13.0, 14.2), (3.0, 14.2)]),
        Line(&[(9.4, 1.8), (9.4, 5.4), (13.0, 5.4)]),
        Line(&[(5.4, 8.0), (10.6, 8.0)]),
        Line(&[(5.4, 10.2), (10.6, 10.2)]),
        Line(&[(5.4, 12.2), (10.6, 12.2)]),
    ],
    /// News: a folded paper.
    Newspaper = &[
        Frame((1.8, 2.8), (12.0, 13.2), 1.6),
        Line(&[(12.0, 5.8), (14.2, 5.8), (14.2, 11.8), (12.0, 13.2)]),
        Line(&[(4.3, 5.8), (9.5, 5.8)]),
        Line(&[(4.3, 8.3), (9.5, 8.3)]),
        Line(&[(4.3, 10.8), (7.3, 10.8)]),
    ],
    TextFormat = &[
        Line(&[(2.5, 13.0), (6.5, 3.0), (10.5, 13.0)]),
        Line(&[(4.0, 9.5), (9.0, 9.5)]),
        Line(&[(11.0, 13.0), (14.0, 13.0)]),
    ],
    List = &[
        Dot((3.0, 4.0), 0.9),
        Line(&[(6.0, 4.0), (14.0, 4.0)]),
        Dot((3.0, 8.0), 0.9),
        Line(&[(6.0, 8.0), (14.0, 8.0)]),
        Dot((3.0, 12.0), 0.9),
        Line(&[(6.0, 12.0), (14.0, 12.0)]),
    ],
    /// `</>`: the source of something.
    Code = &[
        Line(&[(5.6, 3.8), (1.8, 8.0), (5.6, 12.2)]),
        Line(&[(10.4, 3.8), (14.2, 8.0), (10.4, 12.2)]),
        Line(&[(9.2, 2.8), (6.8, 13.2)]),
    ],
    /// `{}`: open the code.
    Braces = &[
        Line(&[
            (6.4, 2.6), (4.8, 3.4), (4.8, 6.6), (3.0, 8.0), (4.8, 9.4), (4.8, 12.6), (6.4, 13.4),
        ]),
        Line(&[
            (9.6, 2.6), (11.2, 3.4), (11.2, 6.6), (13.0, 8.0), (11.2, 9.4), (11.2, 12.6),
            (9.6, 13.4),
        ]),
    ],
    AngleBrackets = &[
        Line(&[(6.0, 4.0), (2.2, 8.0), (6.0, 12.0)]),
        Line(&[(10.0, 4.0), (13.8, 8.0), (10.0, 12.0)]),
    ],
    Briefcase = &[
        Frame((1.5, 5.0), (14.5, 13.5), 1.8),
        Line(&[(5.3, 5.0), (5.3, 2.7), (10.7, 2.7), (10.7, 5.0)]),
        Line(&[(1.8, 8.3), (6.7, 9.4), (9.3, 9.4), (14.2, 8.3)]),
    ],
    SpeakerWave = &[
        Fill(&[(1.8, 6.0), (4.6, 6.0), (8.0, 2.8), (8.0, 13.2), (4.6, 10.0), (1.8, 10.0)]),
        Arc((8.4, 8.0), 2.6, -50.0, 50.0),
        Arc((8.4, 8.0), 5.0, -50.0, 50.0),
    ],
    /// A globe: the network.
    Globe = &[
        Ring((8.0, 8.0), 6.4),
        Line(&[(1.6, 8.0), (14.4, 8.0)]),
        Line(&[(2.4, 5.2), (13.6, 5.2)]),
        Line(&[(2.4, 10.8), (13.6, 10.8)]),
        Draw(meridian),
    ],
    /// A processor die with its pins, and a core inside it.
    GraphicsCard = &[
        Closed(&[(3.6, 3.6), (12.4, 3.6), (12.4, 12.4), (3.6, 12.4)]),
        Ring((8.0, 8.0), 1.9),
        Line(&[(6.2, 1.2), (6.2, 3.6)]),
        Line(&[(6.2, 12.4), (6.2, 14.8)]),
        Line(&[(1.2, 6.2), (3.6, 6.2)]),
        Line(&[(12.4, 6.2), (14.8, 6.2)]),
        Line(&[(9.8, 1.2), (9.8, 3.6)]),
        Line(&[(9.8, 12.4), (9.8, 14.8)]),
        Line(&[(1.2, 9.8), (3.6, 9.8)]),
        Line(&[(12.4, 9.8), (14.8, 9.8)]),
    ],
    Bolt = &[Closed(BOLT)],
    BoltSlash = &[
        Closed(BOLT),
        Line(&[(2.0, 2.0), (14.0, 14.0)]),
    ],
    Flame = &[
        Closed(&[
            (8.4, 1.6), (10.9, 4.6), (12.6, 8.2), (12.3, 11.4), (10.4, 13.8), (8.0, 14.5),
            (5.6, 13.8), (3.8, 11.6), (3.6, 8.6), (5.0, 6.0), (6.3, 8.2), (7.0, 4.6),
        ]),
    ],
    Sparkles = &[
        Draw(|pen| sparkle(pen, (6.5, 9.5), 5.6)),
        Draw(|pen| sparkle(pen, (12.6, 3.6), 2.8)),
        Draw(|pen| sparkle(pen, (12.8, 12.6), 1.9)),
    ],
    /// Doji, the assistant: a doji candle, a wick through a small body.
    Doji = &[
        Line(&[(8.0, 1.4), (8.0, 5.2)]),
        Line(&[(8.0, 10.8), (8.0, 14.6)]),
        Closed(&[(4.2, 5.2), (11.8, 5.2), (11.8, 10.8), (4.2, 10.8)]),
        Dot((6.4, 8.0), 0.75),
        Dot((9.6, 8.0), 0.75),
    ],
    PersonCircle = &[
        Ring((8.0, 8.0), 6.9),
        Ring((8.0, 6.4), 2.3),
        Arc((8.0, 14.6), 4.6, 222.0, 318.0),
    ],
    SunMaxFill = &[
        Dot((8.0, 8.0), 3.1),
        Draw(sun_rays),
    ],
    MoonFill = &[Draw(moon)],
    CloudSun = &[
        Ring((5.6, 5.4), 2.2),
        Line(&[(5.6, 5.4 - 3.3), (5.6, 5.4 - 4.4)]),
        Line(&[(5.6 - 3.3, 5.4), (5.6 - 4.4, 5.4)]),
        Line(&[(5.6 - 0.7 * 3.3, 5.4 - 0.7 * 3.3), (5.6 - 0.7 * 4.4, 5.4 - 0.7 * 4.4)]),
        Line(&[(5.6 + 0.7 * 3.3, 5.4 - 0.7 * 3.3), (5.6 + 0.7 * 4.4, 5.4 - 0.7 * 4.4)]),
        ClosedPath(&[
            Around((12.3, 11.4), 2.2, 90.0, -70.0),
            Around((9.4, 9.9), 3.0, -25.0, -175.0),
            Around((5.4, 11.7), 1.9, -120.0, -270.0),
        ]),
    ],
    SportsCourt = &[
        Frame((1.5, 3.5), (14.5, 12.5), 1.2),
        Line(&[(8.0, 3.5), (8.0, 12.5)]),
        Ring((8.0, 8.0), 2.0),
    ],
    BuildingColumns = &[
        Closed(&[(1.8, 5.6), (8.0, 2.0), (14.2, 5.6)]),
        Line(&[(4.0, 7.2), (4.0, 11.6)]),
        Line(&[(8.0, 7.2), (8.0, 11.6)]),
        Line(&[(12.0, 7.2), (12.0, 11.6)]),
        Line(&[(1.8, 13.6), (14.2, 13.6)]),
    ],
    Banknote = &[
        Frame((1.2, 3.5), (14.8, 12.5), 1.5),
        Ring((8.0, 8.0), 2.5),
        Line(&[(3.0, 6.0), (4.0, 6.0)]),
        Line(&[(12.0, 10.0), (13.0, 10.0)]),
    ],
    BitcoinCircle = &[
        Ring((8.0, 8.0), 6.9),
        Stroked(1.15, &[
            Path(&[
                To((6.3, 8.0)),
                To((6.3, 4.7)),
                To((8.9, 4.7)),
                Around((8.9, 6.35), 1.65, -90.0, 90.0),
                To((6.3, 8.0)),
                To((9.3, 8.0)),
                Around((9.3, 9.65), 1.65, -90.0, 90.0),
                To((6.3, 11.3)),
                To((6.3, 8.0)),
            ]),
            Segment((7.2, 3.6), (7.2, 4.7)),
            Segment((7.2, 11.3), (7.2, 12.4)),
            Segment((8.7, 3.6), (8.7, 4.7)),
            Segment((8.7, 11.3), (8.7, 12.4)),
        ]),
    ],
    /// A frame with a small mark and a line at its foot: the signature on an image.
    Branding = &[
        Frame((1.6, 2.8), (14.4, 13.2), 2.0),
        Dot((4.9, 10.1), 1.15),
        Line(&[(7.6, 10.1), (11.4, 10.1)]),
    ],

    // Time and alerts.

    Bell = &[
        Closed(BELL),
        Line(&[(6.5, 13.3), (9.5, 13.3)]),
    ],
    BellBadge = &[
        Closed(BELL),
        Line(&[(6.5, 13.3), (9.5, 13.3)]),
        Draw(bell_badge),
    ],
    /// A bell with a plus at its shoulder: create an alert.
    BellPlus = &[
        // The bell shifted left to leave the top right corner to the plus.
        Closed(&[
            (2.0, 11.8), (3.0, 10.3), (3.0, 7.3), (4.0, 4.8), (6.5, 3.8), (9.0, 4.8), (10.0, 7.3),
            (10.0, 10.3), (11.0, 11.8),
        ]),
        Line(&[(5.0, 13.6), (8.0, 13.6)]),
        Line(&[(10.4, 3.6), (14.8, 3.6)]),
        Line(&[(12.6, 1.4), (12.6, 5.8)]),
    ],
    BellFill = &[
        Fill(BELL),
        Line(&[(6.5, 13.3), (9.5, 13.3)]),
    ],
    BellSlash = &[
        Closed(BELL),
        Line(&[(6.5, 13.3), (9.5, 13.3)]),
        Line(&[(2.0, 2.0), (14.0, 14.0)]),
    ],
    Clock = &[
        Ring((8.0, 8.0), 6.2),
        Line(&[(8.0, 4.5), (8.0, 8.0), (10.5, 9.5)]),
    ],
    ClockArrow = &[
        Arc((8.5, 8.0), 5.9, 200.0, 515.0),
        Line(&[(1.3, 4.6), (3.0, 6.0), (4.8, 4.5)]),
        Line(&[(8.5, 4.8), (8.5, 8.0), (10.7, 9.4)]),
    ],
    ClockBadge = &[
        Arc((7.0, 8.5), 5.6, 300.0, 600.0),
        Line(&[(7.0, 5.6), (7.0, 8.5), (9.0, 9.6)]),
        Line(&[(13.6, 2.0), (13.6, 6.0)]),
        Dot((13.6, 8.4), 0.9),
    ],
    Calendar = &[
        Frame((2.0, 3.5), (14.0, 14.0), 2.0),
        Line(&[(2.0, 6.8), (14.0, 6.8)]),
        Line(&[(5.2, 2.0), (5.2, 4.8)]),
        Line(&[(10.8, 2.0), (10.8, 4.8)]),
    ],

    // Playback and the debugger.

    PauseFill = &[
        Block((3.8, 2.5), (6.6, 13.5), 0.9),
        Block((9.4, 2.5), (12.2, 13.5), 0.9),
    ],
    PlayFill = &[Fill(&[(4.2, 2.2), (13.6, 8.0), (4.2, 13.8)])],
    PauseCircle = &[
        Ring((8.0, 8.0), 6.6),
        Line(&[(6.4, 5.4), (6.4, 10.6)]),
        Line(&[(9.6, 5.4), (9.6, 10.6)]),
    ],
    PlayCircle = &[
        Ring((8.0, 8.0), 6.6),
        Fill(&[(6.5, 5.2), (11.2, 8.0), (6.5, 10.8)]),
    ],
    /// Two triangles pointing back: the toolbar's Replay.
    Rewind = &[
        Closed(&[(8.0, 3.4), (8.0, 12.6), (1.8, 8.0)]),
        Closed(&[(14.2, 3.4), (14.2, 12.6), (8.0, 8.0)]),
    ],
    StepInto = &[
        Line(&[(8.0, 2.2), (8.0, 9.2)]),
        Line(&[(4.8, 6.2), (8.0, 9.4), (11.2, 6.2)]),
        Dot((8.0, 13.0), 1.55),
    ],
    StepOver = &[
        // An arc across the top to the far side, over a dot it does not stop at.
        Arc((8.0, 9.0), 5.6, 180.0, 360.0),
        Line(&[(11.8, 9.0), (13.6, 10.9), (15.4, 9.0)]),
        Dot((8.0, 13.0), 1.55),
    ],
    StepOut = &[
        Line(&[(8.0, 9.4), (8.0, 2.4)]),
        Line(&[(4.8, 5.6), (8.0, 2.4), (11.2, 5.6)]),
        Dot((8.0, 13.0), 1.55),
    ],
    StepBar = &[
        Line(&[(2.0, 8.0), (9.4, 8.0)]),
        Line(&[(6.6, 4.9), (9.7, 8.0), (6.6, 11.1)]),
        Block((11.8, 3.0), (13.6, 13.0), 0.9),
    ],
    StopFill = &[Block((3.4, 3.4), (12.6, 12.6), 1.6)],
    Restart = RESTART,
    Bug = &[
        // The classic: a round body with a head, six legs and two feelers.
        Ring((8.0, 9.4), 3.3),
        Line(&[(8.0, 6.2), (8.0, 12.7)]),
        Ring((8.0, 5.0), 1.5),
        Line(&[(6.6, 3.6), (5.2, 2.2)]),
        Line(&[(9.4, 3.6), (10.8, 2.2)]),
        Draw(bug_legs),
    ],

    // Windows and panes.

    RectLeft = &[
        Tint((1.5, 2.5), (8.0, 13.5)),
        Frame((1.5, 2.5), (14.5, 13.5), 2.5),
    ],
    RectTop = &[
        Tint((1.5, 2.5), (14.5, 8.0)),
        Frame((1.5, 2.5), (14.5, 13.5), 2.5),
    ],
    RectBottom = &[
        Tint((1.5, 8.0), (14.5, 13.5)),
        Frame((1.5, 2.5), (14.5, 13.5), 2.5),
    ],
    RectFill = &[Block((2.0, 3.5), (14.0, 12.5), 1.8)],
    RectDashed = &[
        Line(&[(2.0, 3.5), (5.6, 3.5)]),
        Line(&[(7.0, 3.5), (9.0, 3.5)]),
        Line(&[(10.4, 3.5), (14.0, 3.5)]),
        Line(&[(2.0, 12.5), (5.6, 12.5)]),
        Line(&[(7.0, 12.5), (9.0, 12.5)]),
        Line(&[(10.4, 12.5), (14.0, 12.5)]),
        Line(&[(2.0, 5.2), (2.0, 10.8)]),
        Line(&[(14.0, 5.2), (14.0, 10.8)]),
    ],
    /// Four corner brackets: an area to select.
    SelectArea = &[
        Line(&[(6.0, 3.0), (2.0, 3.0), (2.0, 7.0)]),
        Line(&[(10.0, 3.0), (14.0, 3.0), (14.0, 7.0)]),
        Line(&[(6.0, 13.0), (2.0, 13.0), (2.0, 9.0)]),
        Line(&[(10.0, 13.0), (14.0, 13.0), (14.0, 9.0)]),
    ],
    MacWindow = &[
        Frame((1.5, 2.5), (14.5, 13.5), 2.0),
        Line(&[(1.8, 5.6), (14.2, 5.6)]),
        Dot((3.6, 4.05), 0.55),
        Dot((5.4, 4.05), 0.55),
        Dot((7.2, 4.05), 0.55),
    ],
    /// A window with a panel along its right edge: a sidebar.
    SidebarRight = &[
        Frame((1.5, 2.5), (14.5, 13.5), 2.0),
        Line(&[(10.2, 2.8), (10.2, 13.2)]),
    ],
    SplitColumns = &[
        Frame((1.5, 3.0), (14.5, 13.0), 1.6),
        Line(&[(5.9, 3.2), (5.9, 12.8)]),
        Line(&[(10.1, 3.2), (10.1, 12.8)]),
    ],
    Layers = &[
        // Top: closed rounded diamond.
        Arc((8.0, 4.24), 0.528, -116.565, -63.435),
        Line(&[(8.236, 3.168), (13.656, 5.877)]),
        Arc((13.419, 6.35), 0.528, -63.435, 63.435),
        Line(&[(13.656, 6.823), (8.236, 9.532)]),
        Arc((8.0, 9.06), 0.528, 63.435, 116.565),
        Line(&[(7.764, 9.532), (2.464, 6.823)]),
        Arc((2.701, 6.35), 0.528, 116.565, 243.435),
        Line(&[(2.464, 5.877), (7.764, 3.168)]),
        // Back: open rounded diamond.
        Arc((2.06, 9.65), 0.66, 115.0, 180.0),
        Line(&[(1.783, 10.25), (7.459, 12.831)]),
        Arc((8.004, 11.63), 1.32, 65.6, 114.4),
        Line(&[(8.547, 12.831), (14.217, 10.25)]),
        Arc((13.94, 9.65), 0.66, 0.0, 65.0),
    ],
    /// Three squares and a plus: drawing templates.
    Templates = &[
        Frame((2.0, 2.0), (6.5, 6.5), 1.2),
        Frame((9.5, 2.0), (14.0, 6.5), 1.2),
        Frame((2.0, 9.5), (6.5, 14.0), 1.2),
        Line(&[(11.75, 9.0), (11.75, 14.5)]),
        Line(&[(9.0, 11.75), (14.5, 11.75)]),
    ],
    BringForward = &[
        Frame((1.8, 1.8), (9.8, 9.8), 1.2),
        Block((6.2, 6.2), (14.2, 14.2), 1.2),
    ],
    SendBackward = &[
        Block((1.8, 1.8), (9.8, 9.8), 1.2),
        Frame((6.2, 6.2), (14.2, 14.2), 1.2),
    ],

    // Charts and indicators.

    ChartLine = &[
        Line(&[(2.0, 2.0), (2.0, 14.0), (14.0, 14.0)]),
        Line(&[(4.5, 10.5), (7.0, 7.0), (9.5, 9.0), (13.0, 4.0)]),
    ],
    ChartLineFlat = &[
        Line(&[(2.0, 2.0), (2.0, 14.0), (14.0, 14.0)]),
        Line(&[(4.5, 9.0), (13.0, 9.0)]),
    ],
    ChartUptrend = &[
        Line(&[(2.0, 2.0), (2.0, 14.0), (14.0, 14.0)]),
        Line(&[(4.5, 11.0), (8.0, 7.5), (10.0, 9.5), (13.5, 5.0)]),
        Line(&[(11.0, 4.8), (13.5, 5.0), (13.3, 7.5)]),
    ],
    BarChart = &[
        Block((3.0, 8.0), (5.4, 13.5), 0.8),
        Block((7.0, 3.5), (9.4, 13.5), 0.8),
        Block((11.0, 6.0), (13.4, 13.5), 0.8),
    ],
    Waveform = &[
        Line(&[
            (1.0, 8.0), (4.0, 8.0), (6.0, 3.0), (8.0, 13.0), (10.0, 6.0), (11.5, 8.0), (15.0, 8.0),
        ]),
    ],
    /// Two lines on one chart: comparing markets.
    Compare = &[
        Line(&[(1.5, 11.5), (5.0, 6.5), (8.5, 9.0), (14.5, 3.5)]),
        Line(&[(1.5, 4.5), (5.0, 9.5), (8.5, 5.5), (14.5, 12.5)]),
    ],
    Bands = &[
        Line(&[(1.5, 5.0), (5.0, 3.0), (8.0, 5.0), (11.0, 3.0), (14.5, 5.0)]),
        Line(&[(1.5, 11.0), (5.0, 13.0), (8.0, 11.0), (11.0, 13.0), (14.5, 11.0)]),
        Line(&[(1.5, 8.0), (5.0, 8.0), (8.0, 8.0), (11.0, 8.0), (14.5, 8.0)]),
    ],
    /// A zig-zag line: what a chart's indicators draw.
    Indicators = &[Line(&[(1.5, 11.5), (5.0, 5.0), (8.2, 9.8), (11.0, 4.2), (14.5, 8.5)])],
    PieChart = &[
        Arc((7.6, 8.3), 5.6, -64.0, 296.0),
        Line(&[(8.0, 8.0), (8.0, 2.6)]),
        Line(&[(8.0, 8.0), (13.3, 8.0)]),
    ],
    Gauge = &[Draw(|pen| gauge(pen, 270.0))],
    GaugeHigh = &[Draw(|pen| gauge(pen, 315.0))],
    /// Tiles of different sizes: a heatmap.
    Heatmap = &[
        Frame((1.8, 2.4), (8.6, 13.6), 1.4),
        Frame((10.0, 2.4), (14.2, 7.4), 1.4),
        Frame((10.0, 8.8), (14.2, 13.6), 1.4),
    ],
    /// A price axis: its line, and three ticks of different lengths running in from it.
    PriceScale = &[
        Line(&[(12.0, 2.0), (12.0, 14.0)]),
        Line(&[(12.0, 3.6), (6.4, 3.6)]),
        Line(&[(12.0, 8.0), (3.6, 8.0)]),
        Line(&[(12.0, 12.4), (7.6, 12.4)]),
    ],

    // Marks of companies and data providers.

    /// Bitpanda's stand-in mark: a lowercase b.
    BitpandaMark = &[
        Line(&[(4.4, 2.2), (4.4, 13.6)]),
        Closed(&[
            (4.4, 7.6), (7.0, 6.2), (9.8, 6.2), (12.2, 8.4), (12.2, 11.4), (9.8, 13.6), (4.4, 13.6),
        ]),
    ],
    /// Interactive Brokers' stand-in mark: the letters I and B.
    IbkrMark = &[
        Line(&[(3.2, 2.6), (3.2, 13.4)]),
        Line(&[
            (6.8, 13.4), (6.8, 2.6), (10.4, 2.6), (12.2, 4.2), (12.2, 6.0), (10.4, 7.6), (6.8, 7.6),
        ]),
        Line(&[(10.6, 7.6), (12.8, 9.4), (12.8, 11.6), (10.8, 13.4), (6.8, 13.4)]),
    ],
    /// Twelve Data's stand-in mark: a 1 and a 2.
    TwelveDataMark = &[
        Line(&[(2.2, 5.8), (4.4, 4.0), (4.4, 12.0)]),
        Line(&[
            (7.4, 5.6), (8.6, 4.2), (11.2, 4.2), (12.6, 5.6), (12.6, 7.4), (7.4, 12.0),
            (12.6, 12.0),
        ]),
    ],
    DxFeedMark = &[
        // Four corner arrows, the lower left one turned in.
        Line(&[(1.8, 6.5), (1.8, 2.5), (6.4, 2.5)]),
        Line(&[(1.8, 2.5), (6.4, 6.5)]),
        Line(&[(14.2, 6.5), (14.2, 2.5), (9.6, 2.5)]),
        Line(&[(14.2, 2.5), (9.6, 6.5)]),
        Line(&[(14.2, 9.5), (14.2, 13.5), (9.6, 13.5)]),
        Line(&[(14.2, 13.5), (9.6, 9.5)]),
        Line(&[(1.8, 9.5), (6.4, 9.5), (6.4, 13.5)]),
        Line(&[(6.4, 9.5), (1.8, 13.5)]),
    ],
    /// Tiingo's mark: two leaning bars crossing into a heart-like check.
    TiingoMark = &[
        // The two leaning bars of `assets/source_logos/tiingo.svg` as one outline, with the edge
        // where the long bar lies over the short one. Drawn each whole, their lower edges sit
        // closer than a stroke and fill in.
        Closed(&[(1.6, 6.6), (5.2, 3.0), (8.0, 5.8), (10.8, 3.0), (14.4, 6.6), (8.0, 13.0)]),
        Line(&[(8.0, 5.8), (11.6, 9.4)]),
    ],
    /// Alpaca's mark: a llama in profile, its muzzle to the left, two ears, the neck running to the
    /// foot.
    AlpacaMark = &[
        Line(&[
            (6.4, 14.4), (6.4, 9.6), (3.5, 9.3), (2.6, 8.2), (2.9, 6.7), (6.0, 4.9), (6.3, 1.6),
            (8.4, 4.0), (10.2, 1.6), (11.3, 4.9), (12.3, 7.0), (12.3, 14.4),
        ]),
        Dot((7.6, 7.0), 0.9),
    ],
    /// OANDA's mark, a check of three leaning bars: a short one and a long one meeting at the foot,
    /// and a second stroke of the tick beside them.
    OandaMark = &[
        Line(&[(2.0, 6.4), (6.2, 13.4), (10.8, 3.4)]),
        Line(&[(11.8, 8.2), (14.4, 2.6)]),
    ],
    /// CoinMarketCap's mark: a ring open at the lower right, and inside it a wave of two peaks
    /// whose last stroke drops to a valley and rises up and out through the opening.
    CoinMarketCapMark = &[
        Arc((8.0, 8.0), 6.4, 54.0, 340.0),
        Line(&[(3.8, 11.4), (5.9, 5.5), (7.8, 9.5), (9.9, 5.5), (11.3, 9.9), (14.6, 7.4)]),
    ],
    /// SEC EDGAR's mark, our own and not the SEC's seal: a building with a roof, three
    /// columns and a step, inside a ring. Public filings, kept in a public building.
    SecEdgarMark = &[
        Ring((8.0, 8.0), 6.6),
        Line(&[(4.6, 6.6), (8.0, 4.1), (11.4, 6.6)]),
        Line(&[(5.9, 8.0), (5.9, 10.8)]),
        Line(&[(8.0, 8.0), (8.0, 10.8)]),
        Line(&[(10.1, 8.0), (10.1, 10.8)]),
        Line(&[(4.6, 11.9), (11.4, 11.9)]),
    ],
    /// The X (formerly Twitter) mark.
    XLogo = &[
        // A heavy stroke down to the right, a light one up to the right.
        Fill(&[(2.2, 2.4), (5.4, 2.4), (13.8, 13.6), (10.6, 13.6)]),
        Line(&[(13.2, 2.4), (2.8, 13.6)]),
    ],

    // Cursors.

    /// The Cross cursor: a thin plus with the pointer's own gap at its centre.
    CursorCross = &[
        Line(&[(8.0, 1.8), (8.0, 6.0)]),
        Line(&[(8.0, 10.0), (8.0, 14.2)]),
        Line(&[(1.8, 8.0), (6.0, 8.0)]),
        Line(&[(10.0, 8.0), (14.2, 8.0)]),
    ],
    /// The Dot cursor: one small solid dot.
    CursorDot = &[Dot((8.0, 8.0), 2.6)],
    /// The Arrow cursor: the classic pointer, outlined.
    CursorArrow = &[
        Closed(&[
            (3.6, 2.0), (3.6, 13.0), (6.4, 10.2), (8.6, 14.4), (10.6, 13.5), (8.5, 9.4),
            (12.4, 9.4),
        ]),
    ],
    /// The Demonstration cursor: a ring around a dot, the spot a presenter points with.
    CursorDemonstration = &[
        Ring((8.0, 8.0), 6.0),
        Dot((8.0, 8.0), 2.0),
    ],
    /// The Eraser cursor: a slanted block with its lower half struck solid, over a baseline.
    CursorEraser = &[
        Closed(&[(2.4, 9.4), (8.6, 3.2), (13.2, 7.8), (7.0, 14.0), (5.6, 14.0), (2.4, 10.8)]),
        Line(&[(5.4, 6.6), (10.0, 11.2)]),
        Fill(&[(5.4, 6.6), (10.0, 11.2), (7.0, 14.0), (2.4, 9.4)]),
        Line(&[(8.4, 14.2), (14.4, 14.2)]),
    ],

    // Drawing tools: lines, channels and pitchforks.

    LineDiagonal = &[Line(&[(2.5, 13.5), (13.5, 2.5)])],
    LineTrend = &[
        Line(&[(2.8, 13.2), (13.2, 2.8)]),
        Dot((2.8, 13.2), 1.5),
        Dot((13.2, 2.8), 1.5),
    ],
    LineRay = &[
        Line(&[(3.4, 12.6), (13.6, 2.4)]),
        Line(&[(9.4, 2.4), (13.6, 2.4), (13.6, 6.6)]),
        Dot((2.8, 13.2), 1.5),
    ],
    LineInfo = &[
        Line(&[(2.4, 13.6), (9.6, 6.4)]),
        Dot((2.4, 13.6), 1.3),
        Dot((9.6, 6.4), 1.3),
        Frame((7.4, 1.8), (14.6, 6.6), 1.2),
        Line(&[(9.0, 3.4), (13.0, 3.4)]),
        Line(&[(9.0, 5.0), (12.0, 5.0)]),
    ],
    LineExtended = &[
        Line(&[(1.6, 14.4), (14.4, 1.6)]),
        Line(&[(1.6, 10.4), (1.6, 14.4), (5.6, 14.4)]),
        Line(&[(10.4, 1.6), (14.4, 1.6), (14.4, 5.6)]),
        Dot((6.0, 10.0), 1.3),
        Dot((10.0, 6.0), 1.3),
    ],
    LineAngle = &[
        Line(&[(2.6, 13.4), (13.4, 4.6)]),
        Line(&[(2.6, 13.4), (13.6, 13.4)]),
        Arc((2.6, 13.4), 6.4, -39.0, 0.0),
        Dot((2.6, 13.4), 1.3),
    ],
    LineHorizontal = &[
        Line(&[(1.4, 8.0), (14.6, 8.0)]),
        Dot((8.0, 8.0), 1.6),
    ],
    LineHorizontalRay = &[
        Line(&[(3.0, 8.0), (14.6, 8.0)]),
        Line(&[(11.4, 5.4), (14.6, 8.0), (11.4, 10.6)]),
        Dot((2.8, 8.0), 1.6),
    ],
    LineVertical = &[
        Line(&[(8.0, 1.4), (8.0, 14.6)]),
        Dot((8.0, 8.0), 1.6),
    ],
    LineCross = &[
        Line(&[(1.4, 8.0), (14.6, 8.0)]),
        Line(&[(8.0, 1.4), (8.0, 14.6)]),
        Dot((8.0, 8.0), 1.6),
    ],
    ChannelParallel = &[
        Line(&[(1.8, 9.2), (14.2, 3.0)]),
        Line(&[(1.8, 14.0), (14.2, 7.8)]),
        Dot((1.8, 9.2), 1.2),
        Dot((14.2, 7.8), 1.2),
    ],
    ChannelRegression = &[
        Line(&[(1.8, 11.4), (14.2, 4.6)]),
        Line(&[(1.8, 7.8), (14.2, 1.4)]),
        Line(&[(1.8, 14.8), (14.2, 8.2)]),
        Dot((4.6, 11.6), 0.9),
        Dot((7.8, 6.6), 0.9),
        Dot((11.2, 6.4), 0.9),
    ],
    ChannelFlat = &[
        Line(&[(1.8, 3.4), (14.2, 3.4)]),
        Line(&[(1.8, 13.4), (14.2, 6.0)]),
        Dot((1.8, 13.4), 1.2),
        Dot((14.2, 3.4), 1.2),
    ],
    ChannelDisjoint = &[
        Line(&[(1.4, 8.6), (9.4, 3.8)]),
        Line(&[(6.6, 13.8), (14.6, 9.0)]),
        Dot((1.4, 8.6), 1.2),
        Dot((14.6, 9.0), 1.2),
    ],
    ForkAndrews = &[
        // Three prongs from a base, the median starting at the first pivot.
        Line(&[(2.0, 8.0), (14.4, 8.0)]),
        Line(&[(7.0, 2.6), (14.4, 2.6)]),
        Line(&[(7.0, 13.4), (14.4, 13.4)]),
        Line(&[(7.0, 2.6), (7.0, 13.4)]),
        Dot((2.0, 8.0), 1.4),
    ],
    ForkSchiff = &[
        // The median starts level with the first pivot's time, halfway down to the second.
        Line(&[(2.0, 9.4), (14.4, 9.4)]),
        Line(&[(7.0, 4.0), (14.4, 4.0)]),
        Line(&[(7.0, 14.8), (14.4, 14.8)]),
        Line(&[(7.0, 4.0), (7.0, 14.8)]),
        Dashed((2.0, 9.4), (2.0, 2.8), 1.6, 1.4),
        Ring((2.0, 2.8), 1.4),
    ],
    ForkModifiedSchiff = &[
        // The median starts halfway between the first two pivots in time as well.
        Line(&[(4.6, 9.4), (14.4, 9.4)]),
        Line(&[(7.6, 4.0), (14.4, 4.0)]),
        Line(&[(7.6, 14.8), (14.4, 14.8)]),
        Line(&[(7.6, 4.0), (7.6, 14.8)]),
        Dashed((4.6, 9.4), (2.0, 2.8), 1.6, 1.4),
        Ring((2.0, 2.8), 1.4),
    ],
    ForkInside = &[
        // The prongs start on the base and the median runs on to the third pivot.
        Line(&[(2.0, 2.6), (13.0, 2.6)]),
        Line(&[(2.0, 13.4), (13.0, 13.4)]),
        Line(&[(2.0, 2.6), (2.0, 13.4)]),
        Line(&[(2.0, 8.0), (12.0, 8.0)]),
        Dot((12.0, 8.0), 1.6),
    ],

    // Drawing tools: Fibonacci and Gann.

    FibRetracement = &[
        // Four levels crossed by the swing they are measured from.
        Faint(&[
            Line(&[(2.5, 3.2), (13.5, 3.2)]),
            Line(&[(2.5, 6.4), (13.5, 6.4)]),
            Line(&[(2.5, 9.6), (13.5, 9.6)]),
            Line(&[(2.5, 12.8), (13.5, 12.8)]),
        ]),
        Line(&[(3.4, 12.8), (12.6, 3.2)]),
        Dot((3.4, 12.8), 1.5),
        Dot((12.6, 3.2), 1.5),
    ],
    FibExtension = &[
        // A swing and its pullback, with the levels projected from the pullback's end.
        Faint(&[
            Line(&[(8.5, 3.0), (14.0, 3.0)]),
            Line(&[(8.5, 6.0), (14.0, 6.0)]),
            Line(&[(8.5, 9.4), (14.0, 9.4)]),
        ]),
        Line(&[(2.4, 13.0), (6.0, 5.0), (8.5, 9.4)]),
        Dot((2.4, 13.0), 1.4),
        Dot((6.0, 5.0), 1.4),
        Dot((8.5, 9.4), 1.4),
    ],
    FibChannel = &[
        // Three parallel lines, the middle one drawn from its two anchors.
        Faint(&[
            Line(&[(2.4, 12.2 - 3.4), (13.6, 5.6 - 3.4)]),
            Line(&[(2.4, 12.2 + 3.4), (13.6, 5.6 + 3.4)]),
        ]),
        Line(&[(3.4, 11.6), (12.6, 6.2)]),
        Dot((3.4, 11.6), 1.4),
        Dot((12.6, 6.2), 1.4),
    ],
    FibTimeZone = &[
        // Vertical lines further apart as they go: 0, 1, 2, 3, 5, 8.
        Faint(&[
            Line(&[(5.0, 2.4), (5.0, 13.6)]),
            Line(&[(6.6, 2.4), (6.6, 13.6)]),
            Line(&[(8.2, 2.4), (8.2, 13.6)]),
            Line(&[(10.6, 2.4), (10.6, 13.6)]),
            Line(&[(14.0, 2.4), (14.0, 13.6)]),
        ]),
        Line(&[(2.8, 2.4), (2.8, 13.6)]),
        Dot((2.8, 13.0), 1.4),
        Dot((5.0, 13.0), 1.4),
    ],
    FibSpeedFan = &[
        // Rays from one corner through ratios of the box they fill.
        Faint(&[
            Line(&[(2.6, 13.4), (13.6, 3.0)]),
            Line(&[(2.6, 13.4), (13.6, 6.2)]),
            Line(&[(2.6, 13.4), (13.6, 9.4)]),
            Line(&[(2.6, 13.4), (6.2, 2.6)]),
            Line(&[(2.6, 13.4), (9.4, 2.6)]),
        ]),
        Line(&[(2.6, 13.4), (13.6, 13.4)]),
        Line(&[(2.6, 13.4), (13.6, 2.6)]),
        Dot((2.6, 13.4), 1.4),
    ],
    FibTrendTime = &[
        // A swing, then vertical lines at ratios of its length.
        Faint(&[
            Line(&[(8.6, 2.4), (8.6, 13.6)]),
            Line(&[(11.0, 2.4), (11.0, 13.6)]),
            Line(&[(14.0, 2.4), (14.0, 13.6)]),
        ]),
        Line(&[(2.4, 12.6), (6.0, 5.2)]),
        Dot((2.4, 12.6), 1.4),
        Dot((6.0, 5.2), 1.4),
    ],
    FibCircles = &[
        // Rings about the middle of a diagonal, which passes through them.
        Faint(&[Ring((8.0, 8.0), 6.4), Ring((8.0, 8.0), 4.2)]),
        Ring((8.0, 8.0), 2.0),
        Line(&[(3.4, 12.6), (12.6, 3.4)]),
        Dot((3.4, 12.6), 1.3),
        Dot((12.6, 3.4), 1.3),
    ],
    FibSpiral = &[Draw(golden_spiral)],
    FibSpeedArcs = &[
        // Arcs about the far end of a trend line, facing its start.
        Faint(&[Arc((13.2, 13.2), 4.0, 180.0, 270.0), Arc((13.2, 13.2), 7.0, 180.0, 270.0)]),
        Arc((13.2, 13.2), 10.0, 180.0, 270.0),
        Line(&[(3.2, 3.2), (13.2, 13.2)]),
        Dot((3.2, 3.2), 1.3),
        Dot((13.2, 13.2), 1.3),
    ],
    FibWedge = &[
        // Two arms from an apex, and arcs between them.
        Faint(&[Arc((2.8, 13.2), 5.0, -62.0, -8.0), Arc((2.8, 13.2), 8.0, -62.0, -8.0)]),
        Arc((2.8, 13.2), 11.0, -62.0, -8.0),
        Line(&[(2.8, 13.2), (2.8 + 11.0 * 0.469, 13.2 - 11.0 * 0.883)]),
        Line(&[(2.8, 13.2), (2.8 + 11.0 * 0.990, 13.2 - 11.0 * 0.139)]),
        Dot((2.8, 13.2), 1.3),
    ],
    Pitchfan = &[
        // Rays from one pivot through the span between two others.
        Faint(&[
            Line(&[(2.6, 13.0), (13.6, 4.4)]),
            Line(&[(2.6, 13.0), (13.6, 9.6)]),
            Line(&[(2.6, 13.0), (13.6, 12.0)]),
        ]),
        Line(&[(2.6, 13.0), (13.6, 7.0)]),
        Line(&[(11.2, 3.6), (12.6, 11.4)]),
        Dot((2.6, 13.0), 1.4),
        Dot((11.2, 3.6), 1.2),
        Dot((12.6, 11.4), 1.2),
    ],
    GannBox = &[
        // A box divided in both directions, with a corner ray.
        Faint(&[
            Line(&[(2.6, 5.8), (13.4, 5.8)]),
            Line(&[(5.0, 2.6), (5.0, 13.4)]),
            Line(&[(2.6, 8.0), (13.4, 8.0)]),
            Line(&[(7.2, 2.6), (7.2, 13.4)]),
            Line(&[(2.6, 10.2), (13.4, 10.2)]),
            Line(&[(9.4, 2.6), (9.4, 13.4)]),
        ]),
        Closed(&[(2.6, 2.6), (13.4, 2.6), (13.4, 13.4), (2.6, 13.4)]),
        Line(&[(2.6, 13.4), (13.4, 2.6)]),
    ],
    GannSquareFixed = &[
        // A square with its diagonal and an arc about a corner.
        Faint(&[Arc((2.6, 13.4), 7.0, -90.0, 0.0)]),
        Closed(&[(2.6, 2.6), (13.4, 2.6), (13.4, 13.4), (2.6, 13.4)]),
        Line(&[(2.6, 13.4), (13.4, 2.6)]),
        Dot((2.6, 13.4), 1.3),
    ],
    GannSquare = &[
        // A square with its grid, its diagonals and a ray between them.
        Faint(&[
            Line(&[(2.6, 8.0), (13.4, 8.0)]),
            Line(&[(8.0, 2.6), (8.0, 13.4)]),
            Line(&[(2.6, 2.6), (13.4, 13.4)]),
        ]),
        Closed(&[(2.6, 2.6), (13.4, 2.6), (13.4, 13.4), (2.6, 13.4)]),
        Line(&[(2.6, 13.4), (13.4, 2.6)]),
        Line(&[(2.6, 13.4), (13.4, 8.0)]),
    ],
    GannFan = &[
        // Rays from one corner at 1x1 and the angles on either side of it.
        Faint(&[
            Line(&[(2.6, 13.4), (13.6, 3.6)]),
            Line(&[(2.6, 13.4), (13.6, 6.0)]),
            Line(&[(2.6, 13.4), (13.6, 10.6)]),
            Line(&[(2.6, 13.4), (13.6, 12.2)]),
            Line(&[(2.6, 13.4), (9.6, 2.6)]),
            Line(&[(2.6, 13.4), (6.0, 2.6)]),
        ]),
        Line(&[(2.6, 13.4), (13.4, 8.4)]),
        Dot((2.6, 13.4), 1.4),
        Dot((13.4, 8.4), 1.2),
    ],

    // Drawing tools: patterns, waves and cycles.

    PatternXabcd = &[
        Line(&[(1.6, 12.6), (4.8, 2.8), (8.0, 10.4), (11.0, 5.0), (14.4, 12.8)]),
        Dashed((1.6, 12.6), (8.0, 10.4), 1.4, 1.2),
        Dashed((4.8, 2.8), (11.0, 5.0), 1.4, 1.2),
        Dot((1.6, 12.6), 1.2),
        Dot((14.4, 12.8), 1.2),
    ],
    PatternCypher = &[
        Line(&[(1.6, 11.4), (4.6, 4.4), (7.2, 9.4), (11.4, 2.2), (14.4, 10.6)]),
        Dashed((1.6, 11.4), (11.4, 2.2), 1.4, 1.2),
        Dot((1.6, 11.4), 1.2),
        Dot((14.4, 10.6), 1.2),
    ],
    PatternHeadShoulders = &[
        Line(&[
            (1.2, 12.4), (3.6, 6.8), (5.6, 11.2), (8.0, 2.6), (10.4, 11.2), (12.4, 6.8),
            (14.8, 12.4),
        ]),
        Line(&[(1.6, 11.2), (14.4, 11.2)]),
    ],
    PatternAbcd = &[
        Line(&[(2.0, 13.0), (6.0, 3.4), (10.0, 10.8), (14.0, 1.8)]),
        Dashed((2.0, 13.0), (10.0, 10.8), 1.4, 1.2),
        Dot((2.0, 13.0), 1.2),
        Dot((14.0, 1.8), 1.2),
    ],
    PatternTriangle = &[
        Line(&[(1.8, 3.0), (4.4, 12.8), (8.0, 5.4), (10.4, 10.6)]),
        Line(&[(1.8, 3.0), (14.4, 7.6)]),
        Line(&[(4.4, 12.8), (14.4, 8.4)]),
        Dot((1.8, 3.0), 1.2),
        Dot((10.4, 10.6), 1.2),
    ],
    PatternThreeDrives = &[
        Line(&[(1.4, 13.6), (3.8, 8.0), (5.2, 10.4), (8.2, 4.8), (9.6, 7.2), (13.0, 1.8)]),
        Dot((1.4, 13.6), 1.2),
        Dot((13.0, 1.8), 1.2),
    ],
    WaveImpulse = &[
        Line(&[(1.4, 13.6), (4.4, 7.0), (6.2, 10.6), (10.4, 3.6), (11.8, 7.4), (14.6, 2.8)]),
        Letter('1', (2.4, 1.2), 4.2),
        Letter('5', (12.0, 8.6), 4.2),
    ],
    WaveCorrection = &[
        Line(&[(1.6, 3.4), (6.4, 12.4), (9.2, 7.6), (14.4, 13.4)]),
        Letter('A', (1.2, 6.6), 4.2),
        Letter('C', (11.6, 6.0), 4.2),
    ],
    WaveTriangle = &[
        Line(&[(1.4, 12.0), (4.0, 3.2), (6.4, 10.8), (8.8, 5.4), (10.8, 9.6), (13.2, 6.4)]),
        Letter('A', (2.4, 12.4), 3.4),
        Letter('E', (11.8, 10.0), 3.4),
    ],
    WaveDouble = &[
        Line(&[(1.4, 4.0), (5.0, 12.6), (8.6, 7.4), (14.6, 13.2)]),
        Letter('W', (1.2, 7.6), 3.8),
        Letter('Y', (11.6, 6.0), 3.8),
    ],
    WaveTriple = &[
        Line(&[(1.4, 4.2), (4.2, 11.6), (6.4, 6.8), (9.2, 12.6), (11.4, 8.0), (14.4, 13.4)]),
        Letter('W', (1.0, 7.0), 3.6),
        Letter('Z', (12.0, 4.6), 3.6),
    ],
    CycleLines = &[
        Line(&[(2.4, 2.0), (2.4, 14.0)]),
        Line(&[(6.1, 2.0), (6.1, 14.0)]),
        Line(&[(9.8, 2.0), (9.8, 14.0)]),
        Line(&[(13.5, 2.0), (13.5, 14.0)]),
        Dot((2.4, 8.0), 1.3),
        Dot((6.1, 8.0), 1.3),
    ],
    CycleArcs = &[
        Line(&[(1.2, 12.4), (14.8, 12.4)]),
        Arc((4.8, 12.4), 3.2, 180.0, 360.0),
        Arc((11.2, 12.4), 3.2, 180.0, 360.0),
    ],
    CycleSine = &[Draw(sine_wave)],

    // Drawing tools: forecasts, volume and measurements.

    PositionLong = &[
        Frame((2.0, 2.6), (14.0, 13.4), 1.2),
        Line(&[(2.0, 9.6), (14.0, 9.6)]),
        Line(&[(8.0, 7.8), (8.0, 4.2)]),
        Line(&[(6.2, 5.9), (8.0, 4.2), (9.8, 5.9)]),
    ],
    PositionShort = &[
        Frame((2.0, 2.6), (14.0, 13.4), 1.2),
        Line(&[(2.0, 6.4), (14.0, 6.4)]),
        Line(&[(8.0, 8.2), (8.0, 11.8)]),
        Line(&[(6.2, 10.1), (8.0, 11.8), (9.8, 10.1)]),
    ],
    PositionForecast = &[
        Line(&[(2.6, 12.6), (12.6, 4.6)]),
        Line(&[(9.2, 4.2), (13.0, 4.2), (13.0, 8.0)]),
        Dot((2.6, 12.6), 1.4),
        Line(&[(2.6, 14.4), (13.4, 14.4)]),
        Line(&[(13.4, 14.4), (13.4, 11.0)]),
    ],
    BarsPatternTool = &[Draw(bars)],
    GhostFeedTool = &[Draw(ghost_candles)],
    SectorTool = &[
        Line(&[(13.6, 12.6), (2.6, 12.6), (11.6, 3.8)]),
        Arc((2.6, 12.6), 11.0, -45.0, 0.0),
        Dot((2.6, 12.6), 1.3),
    ],
    VwapTool = &[
        Line(&[(2.6, 11.4), (5.0, 9.0), (7.4, 10.0), (10.0, 6.8), (14.2, 5.8)]),
        Line(&[(2.6, 3.0), (2.6, 13.6)]),
        Dot((2.6, 11.4), 1.4),
    ],
    ProfileFixed = &[
        Line(&[(2.4, 2.0), (2.4, 14.0)]),
        Line(&[(14.4, 2.0), (14.4, 14.0)]),
        Draw(profile_rows),
    ],
    ProfileAnchored = &[
        Line(&[(2.4, 2.0), (2.4, 14.0)]),
        Draw(profile_rows),
        Dot((2.4, 2.4), 1.5),
    ],
    RangePrice = &[
        Line(&[(3.0, 3.6), (13.0, 3.6)]),
        Line(&[(3.0, 12.4), (13.0, 12.4)]),
        Line(&[(8.0, 3.6), (8.0, 12.4)]),
        Line(&[(6.2, 5.4), (8.0, 3.6), (9.8, 5.4)]),
        Line(&[(6.2, 10.6), (8.0, 12.4), (9.8, 10.6)]),
    ],
    RangeDate = &[
        Line(&[(3.6, 3.0), (3.6, 13.0)]),
        Line(&[(12.4, 3.0), (12.4, 13.0)]),
        Line(&[(3.6, 8.0), (12.4, 8.0)]),
        Line(&[(5.4, 6.2), (3.6, 8.0), (5.4, 9.8)]),
        Line(&[(10.6, 6.2), (12.4, 8.0), (10.6, 9.8)]),
    ],
    RangeDatePrice = &[
        Frame((2.6, 2.6), (13.4, 13.4), 0.8),
        Line(&[(4.6, 8.0), (11.4, 8.0)]),
        Line(&[(6.2, 6.6), (4.6, 8.0), (6.2, 9.4)]),
        Line(&[(9.8, 6.6), (11.4, 8.0), (9.8, 9.4)]),
        Line(&[(8.0, 4.6), (8.0, 11.4)]),
        Line(&[(6.6, 6.2), (8.0, 4.6), (9.4, 6.2)]),
        Line(&[(6.6, 9.8), (8.0, 11.4), (9.4, 9.8)]),
    ],
    Ruler = &[
        Closed(&[(1.4, 10.6), (10.6, 1.4), (14.6, 5.4), (5.4, 14.6)]),
        Draw(ruler_ticks),
    ],

    // Drawing tools: brushes, arrows and shapes.

    Highlighter = &[
        Closed(&[(9.6, 1.8), (14.2, 6.4), (8.6, 12.0), (4.0, 7.4)]),
        Line(&[(4.0, 7.4), (2.2, 9.2), (2.2, 11.4), (4.4, 11.4), (6.2, 9.6)]),
        Line(&[(2.0, 14.4), (9.5, 14.4)]),
    ],
    ArrowMarkerTool = &[
        Fill(&[
            (2.2, 12.6), (2.9, 11.2), (8.6, 8.6), (7.6, 4.6), (14.0, 2.0), (11.4, 8.4), (7.4, 7.4),
            (4.8, 13.1),
        ]),
    ],
    ArrowTool = &[
        Line(&[(2.4, 13.6), (13.2, 2.8)]),
        Line(&[(7.0, 2.8), (13.2, 2.8), (13.2, 9.0)]),
    ],
    ArrowMarkUp = &[
        Fill(&[
            (8.0, 1.8), (13.6, 8.2), (10.2, 8.2), (10.2, 14.2), (5.8, 14.2), (5.8, 8.2), (2.4, 8.2),
        ]),
    ],
    ArrowMarkDown = &[
        Fill(&[
            (8.0, 14.2), (13.6, 7.8), (10.2, 7.8), (10.2, 1.8), (5.8, 1.8), (5.8, 7.8), (2.4, 7.8),
        ]),
    ],
    ShapeRectangle = &[Frame((2.0, 3.5), (14.0, 12.5), 1.2)],
    ShapeRotatedRect = &[Closed(&[(2.4, 9.6), (9.0, 2.6), (13.6, 6.4), (7.0, 13.4)])],
    ShapePath = &[
        Line(&[(2.4, 12.6), (6.0, 5.2), (10.0, 10.4), (13.6, 3.6)]),
        Dot((2.4, 12.6), 1.3),
        Dot((6.0, 5.2), 1.3),
        Dot((10.0, 10.4), 1.3),
        Dot((13.6, 3.6), 1.3),
    ],
    ShapeCircle = &[Ring((8.0, 8.0), 5.8)],
    ShapeEllipse = &[Draw(wide_ellipse)],
    ShapePolyline = &[Closed(&[(2.6, 11.4), (4.8, 3.8), (10.6, 2.8), (13.6, 9.0), (8.0, 13.4)])],
    ShapeTriangle = &[Closed(&[(8.0, 2.6), (14.0, 13.0), (2.0, 13.0)])],
    ShapeArc = &[Draw(arch)],
    ShapeCurve = &[Draw(bow)],
    ShapeDoubleCurve = &[Draw(double_bow)],

    // Drawing tools: annotations.

    TextTool = &[
        // A capital T.
        Line(&[(2.8, 3.0), (13.2, 3.0)]),
        Line(&[(8.0, 3.0), (8.0, 13.4)]),
        Line(&[(5.8, 13.4), (10.2, 13.4)]),
    ],
    NoteTool = &[
        // A text box with a thin leader down to its dot.
        Frame((1.8, 2.2), (14.2, 9.2), 1.8),
        Line(&[(4.4, 4.9), (11.6, 4.9)]),
        Line(&[(4.4, 6.9), (9.0, 6.9)]),
        Line(&[(8.0, 9.2), (8.0, 12.6)]),
        Dot((8.0, 13.3), 1.3),
    ],
    PriceNoteTool = &[
        // A note over a price level, its leader meeting the level at a dot.
        Frame((1.8, 2.0), (14.2, 7.6), 1.8),
        Line(&[(4.4, 4.8), (8.6, 4.8)]),
        Line(&[(5.5, 7.6), (5.5, 11.8)]),
        Line(&[(1.8, 12.2), (14.2, 12.2)]),
        Dot((5.5, 12.2), 1.3),
    ],
    PinTool = &[
        // A map pin: the head is a circle, the point is where it is pinned.
        ClosedPath(&[Around((8.0, 6.2), 4.4, 140.0, 400.0), To((8.0, 14.6))]),
        Ring((8.0, 6.2), 1.5),
    ],
    TableTool = &[
        Frame((1.8, 2.6), (14.2, 13.4), 1.6),
        Line(&[(1.8, 6.2), (14.2, 6.2)]),
        Line(&[(1.8, 9.8), (14.2, 9.8)]),
        Line(&[(6.0, 2.6), (6.0, 13.4)]),
        Line(&[(10.0, 2.6), (10.0, 13.4)]),
    ],
    CalloutTool = &[
        // A speech box whose tail points at the thing it is about.
        Closed(&[
            (1.8, 2.4), (14.2, 2.4), (14.2, 9.6), (7.6, 9.6), (4.0, 13.6), (4.4, 9.6), (1.8, 9.6),
        ]),
        Line(&[(4.4, 5.0), (11.6, 5.0)]),
        Line(&[(4.4, 7.0), (8.8, 7.0)]),
    ],
    CommentTool = &[
        // A small round bubble with three dots.
        Frame((1.8, 2.4), (14.2, 10.6), 4.0),
        Line(&[(4.6, 10.6), (3.6, 13.6), (7.8, 10.6)]),
        Dot((5.0, 6.5), 0.8),
        Dot((8.0, 6.5), 0.8),
        Dot((11.0, 6.5), 0.8),
    ],
    PriceLabelTool = &[
        // A tag pointing left at the price it names.
        Closed(&[(1.6, 8.0), (4.8, 4.0), (14.4, 4.0), (14.4, 12.0), (4.8, 12.0)]),
        Line(&[(7.2, 8.0), (12.0, 8.0)]),
    ],
    SignpostTool = &[
        // A star in a circle: the marker on the pole.
        Ring((8.0, 8.0), 6.3),
        Draw(|pen| pen.fill(&five_pointed(pen, 3.7, 1.6))),
    ],
    FlagTool = &[
        Line(&[(4.0, 1.8), (4.0, 14.6)]),
        Fill(&[(4.0, 2.2), (13.6, 5.0), (4.0, 8.2)]),
    ],
    ImageTool = &[
        Frame((1.8, 2.8), (14.2, 13.2), 1.8),
        Dot((5.4, 6.4), 1.3),
        Line(&[(2.4, 12.2), (6.2, 8.6), (8.8, 11.0), (10.8, 9.0), (13.6, 12.2)]),
    ],

    // Drawing tools: how they behave.

    Magnet = &[
        // A horseshoe: one thick outline, and its two poles struck solid below a gap so the
        // tips read as the ends that pull.
        ClosedPath(&[
            To((1.4, 14.4)),
            Around((8.0, 7.8), 6.6, 180.0, 360.0),
            To((14.6, 14.4)),
            To((10.4, 14.4)),
            Around((8.0, 7.8), 2.4, 360.0, 180.0),
            To((5.6, 14.4)),
        ]),
        Line(&[(1.4, 9.9), (5.6, 9.9)]),
        Block((1.4, 11.7), (5.6, 14.4), 0.0),
        Line(&[(10.4, 9.9), (14.6, 9.9)]),
        Block((10.4, 11.7), (14.6, 14.4), 0.0),
    ],
    KeepDrawing = &[
        Closed(&[(1.8, 14.2), (2.6, 10.8), (10.8, 2.6), (13.2, 5.0), (5.0, 13.2)]),
        Line(&[(1.8, 14.2), (5.0, 13.2)]),
        Line(&[(12.2, 10.4), (12.2, 14.6)]),
        Line(&[(10.1, 12.5), (14.3, 12.5)]),
    ],
}
