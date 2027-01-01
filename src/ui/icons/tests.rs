use super::*;
use eframe::egui::{self, pos2};

#[test]
fn filled_icons_have_a_soft_edge() {
    let ctx = egui::Context::default();
    for icon in [Icon::StarFill, Icon::PlayFill, Icon::MoonFill] {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = Rect::from_min_size(pos2(10.0, 10.0), Vec2::splat(14.0));
            paint(ui.painter(), rect, icon, Color32::WHITE);
        });
        output.textures_delta.clear();
        let mesh = output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                Shape::Mesh(mesh) => Some(mesh),
                _ => None,
            })
            .expect("a filled icon is a mesh");
        let solid = mesh.vertices.iter().filter(|v| v.color == Color32::WHITE);
        let faded = mesh
            .vertices
            .iter()
            .filter(|v| v.color == Color32::TRANSPARENT);
        assert!(faded.clone().count() > 2, "{icon:?} has a hard edge");
        // The fade lies outside the solid part, a pixel further on each side.
        let top = |vertices: &mut dyn Iterator<Item = &egui::epaint::Vertex>| {
            vertices.map(|v| v.pos.y).fold(f32::MAX, f32::min)
        };
        assert!(
            top(&mut faded.clone()) < top(&mut solid.clone()),
            "{icon:?}"
        );
        let indices = mesh
            .indices
            .iter()
            .all(|&i| (i as usize) < mesh.vertices.len());
        assert!(indices, "{icon:?} points past its vertices");
    }
}

#[test]
fn every_icon_paints_shapes() {
    use Icon::*;
    let all = [
        Templates,
        Folder,
        FolderPlus,
        ChartLine,
        ChartLineFlat,
        ChartUptrend,
        AlpacaMark,
        OandaMark,
        CoinMarketCapMark,
        SecEdgarMark,
        TiingoMark,
        BitpandaMark,
        IbkrMark,
        TwelveDataMark,
        DxFeedMark,
        RectLeft,
        RectTop,
        RectBottom,
        Star,
        StarFill,
        Plus,
        PlusCircle,
        Magnifier,
        ZoomIn,
        ZoomOut,
        ChevronDown,
        ChevronUp,
        ChevronRight,
        ChevronLeft,
        ChevronsRight,
        Maximize,
        Restore,
        ChevronUpDown,
        Eye,
        EyeSlash,
        AngleBrackets,
        Check,
        CheckCircleFill,
        XmarkOctagonFill,
        Triangle,
        TriangleFill,
        XmarkCircleFill,
        Xmark,
        Sliders,
        Filter,
        CircleDashed,
        Key,
        Books,
        ArrowUpRightSquare,
        CopyDoc,
        Clipboard,
        Scissors,
        Bell,
        BellPlus,
        BellFill,
        Clock,
        Download,
        Switch,
        Calendar,
        Hash,
        TextFormat,
        List,
        Palette,
        BarChart,
        Waveform,
        Compare,
        Cycle,
        Bands,
        Circle,
        BitcoinCircle,
        BuildingColumns,
        Percent,
        Gauge,
        GaugeHigh,
        GraphicsCard,
        Sparkles,
        Doji,
        ClockArrow,
        Flame,
        Newspaper,
        Diamond,
        ArrowDownRightCircle,
        CheckmarkSeal,
        PersonCircle,
        SportsCourt,
        CloudSun,
        ArrowUpRight,
        ArrowDownRight,
        ArrowUp,
        ArrowDown,
        Return,
        Shift,
        Pencil,
        PauseFill,
        PlayFill,
        Ellipsis,
        Repeat,
        OneCircle,
        Trash,
        BellSlash,
        PauseCircle,
        PlayCircle,
        Code,
        ScrollToBar,
        CheckCircle,
        ClockBadge,
        LineDiagonal,
        LineTrend,
        FibRetracement,
        FibExtension,
        FibChannel,
        FibTimeZone,
        FibSpeedFan,
        FibTrendTime,
        FibCircles,
        FibSpiral,
        FibSpeedArcs,
        FibWedge,
        Pitchfan,
        GannBox,
        GannSquareFixed,
        GannSquare,
        GannFan,
        Paintbrush,
        SunMaxFill,
        MoonFill,
        Ruler,
        ArrowLeftRight,
        ArrowUpDown,
        SpeakerWave,
        MacWindow,
        SidebarRight,
        InfoCircle,
        Target,
        Shield,
        StopSign,
        Globe,
        LockFill,
        SplitColumns,
        Heatmap,
        Tag,
        Bolt,
        BoltSlash,
        Link,
        Camera,
        PriceScale,
        XLogo,
        ChainLinked,
        DocText,
        Paperclip,
        ShareUp,
        Minus,
        RectFill,
        RectDashed,
        SelectArea,
        Undo,
        Redo,
        Rewind,
        Gear,
        Highlighter,
        ArrowMarkerTool,
        ArrowTool,
        ArrowMarkUp,
        ArrowMarkDown,
        ShapeRectangle,
        ShapeRotatedRect,
        ShapePath,
        ShapeCircle,
        ShapeEllipse,
        ShapePolyline,
        ShapeTriangle,
        ShapeArc,
        ShapeCurve,
        ShapeDoubleCurve,
        LineRay,
        LineInfo,
        LineExtended,
        LineAngle,
        LineHorizontal,
        LineHorizontalRay,
        LineVertical,
        LineCross,
        ChannelParallel,
        ChannelRegression,
        ChannelFlat,
        ChannelDisjoint,
        ForkAndrews,
        ForkSchiff,
        ForkModifiedSchiff,
        ForkInside,
        PatternXabcd,
        PatternCypher,
        PatternHeadShoulders,
        PatternAbcd,
        PatternTriangle,
        PatternThreeDrives,
        WaveImpulse,
        WaveCorrection,
        WaveTriangle,
        WaveDouble,
        WaveTriple,
        CycleLines,
        CycleArcs,
        CycleSine,
        PositionLong,
        PositionShort,
        PositionForecast,
        BarsPatternTool,
        GhostFeedTool,
        SectorTool,
        VwapTool,
        ProfileFixed,
        ProfileAnchored,
        RangePrice,
        RangeDate,
        RangeDatePrice,
        Magnet,
        KeepDrawing,
        LockOpen,
        BringForward,
        SendBackward,
        TextTool,
        NoteTool,
        PriceNoteTool,
        PinTool,
        TableTool,
        CalloutTool,
        CommentTool,
        PriceLabelTool,
        SignpostTool,
        FlagTool,
        ImageTool,
        StepInto,
        StepOver,
        StepOut,
        StepBar,
        StopFill,
        Restart,
        Bug,
        Indicators,
        Branding,
        ResetView,
        CursorCross,
        CursorDot,
        CursorArrow,
        CursorDemonstration,
        CursorEraser,
    ];
    for icon in all {
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            paint(
                ui.painter(),
                Rect::from_min_size(pos2(0.0, 0.0), Vec2::splat(16.0)),
                icon,
                Color32::WHITE,
            );
        });
        output.textures_delta.clear();
        assert!(!output.shapes.is_empty(), "{icon:?} drew nothing");
    }
}

/// The magnet at the sizes it is used, next to its neighbours, in both tints. Run by hand
/// with `DEGENVIEW_GALLERY_DIR` set.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_magnet() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    let mut screen = Screen::new(egui::vec2(360.0, 150.0));
    let muted = Color32::from_gray(150);
    let accent = crate::ui::kit::ACCENT;
    let mut last = None;
    for _ in 0..3 {
        last = Some(screen.run(Vec::new(), |ui| {
            let painter = ui.painter();
            let mut x = 12.0;
            for (size, tint) in [(16.0, muted), (18.0, muted), (18.0, accent), (24.0, accent)] {
                let rect = Rect::from_min_size(pos2(x, 12.0), Vec2::splat(size));
                paint(painter, rect, Icon::Magnet, tint);
                x += size + 14.0;
            }
            for (k, icon) in [Icon::Magnet, Icon::KeepDrawing, Icon::LockOpen]
                .into_iter()
                .enumerate()
            {
                let rect =
                    Rect::from_min_size(pos2(12.0 + k as f32 * 76.0, 56.0), Vec2::splat(64.0));
                paint(painter, rect, icon, accent);
            }
        }));
    }
    screen.save("magnet", last.expect("a frame"));
}

/// The data provider marks of the Settings sidebar, at its size and large, beside two
/// sidebar neighbours, on a dark and a light ground.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_provider_marks() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    let icons = [
        Icon::AngleBrackets,
        Icon::GraphicsCard,
        Icon::AlpacaMark,
        Icon::OandaMark,
        Icon::TiingoMark,
        Icon::BitpandaMark,
        Icon::IbkrMark,
        Icon::TwelveDataMark,
        Icon::DxFeedMark,
        Icon::CoinMarketCapMark,
        Icon::SecEdgarMark,
        Icon::ArrowLeftRight,
        Icon::ArrowUpDown,
    ];
    let mut screen = Screen::new(egui::vec2(12.0 + icons.len() as f32 * 86.0, 220.0));
    let mut last = None;
    for _ in 0..3 {
        last = Some(screen.run(Vec::new(), |ui| {
            let painter = ui.painter();
            for (row, (ground, ink)) in [
                (Color32::from_gray(24), Color32::from_gray(190)),
                (Color32::from_gray(245), Color32::from_gray(70)),
            ]
            .into_iter()
            .enumerate()
            {
                let top = row as f32 * 110.0;
                painter.rect_filled(
                    Rect::from_min_size(
                        pos2(0.0, top),
                        egui::vec2(12.0 + icons.len() as f32 * 86.0, 110.0),
                    ),
                    0.0,
                    ground,
                );
                for (k, icon) in icons.into_iter().enumerate() {
                    let x = 12.0 + k as f32 * 86.0;
                    paint(
                        painter,
                        Rect::from_min_size(pos2(x, top + 12.0), Vec2::splat(16.0)),
                        icon,
                        ink,
                    );
                    paint(
                        painter,
                        Rect::from_min_size(pos2(x, top + 36.0), Vec2::splat(64.0)),
                        icon,
                        ink,
                    );
                }
            }
        }));
    }
    screen.save("provider-marks", last.expect("a frame"));
}

/// The zoom icons at the sizes they are used, beside the ruler and magnifier they sit with, on
/// a dark and a light ground. Run by hand with `DEGENVIEW_GALLERY_DIR` set.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_zoom_icons() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    let mut screen = Screen::new(egui::vec2(420.0, 220.0));
    let mut last = None;
    for _ in 0..3 {
        last = Some(screen.run(Vec::new(), |ui| {
            let painter = ui.painter();
            for (row, (ground, ink)) in [
                (Color32::from_gray(24), Color32::from_gray(210)),
                (Color32::from_gray(245), Color32::from_gray(40)),
            ]
            .into_iter()
            .enumerate()
            {
                let top = row as f32 * 110.0;
                painter.rect_filled(
                    Rect::from_min_size(pos2(0.0, top), egui::vec2(420.0, 110.0)),
                    0.0,
                    ground,
                );
                let mut x = 12.0;
                for (size, icon) in [
                    (18.0, Icon::Ruler),
                    (18.0, Icon::ZoomIn),
                    (18.0, Icon::ZoomOut),
                    (18.0, Icon::Magnifier),
                    (24.0, Icon::ZoomIn),
                    (24.0, Icon::ZoomOut),
                ] {
                    let rect = Rect::from_min_size(pos2(x, top + 12.0), Vec2::splat(size));
                    paint(painter, rect, icon, ink);
                    x += size + 16.0;
                }
                for (k, icon) in [Icon::ZoomIn, Icon::ZoomOut].into_iter().enumerate() {
                    let rect = Rect::from_min_size(
                        pos2(12.0 + k as f32 * 76.0, top + 40.0),
                        Vec2::splat(64.0),
                    );
                    paint(painter, rect, icon, ink);
                }
            }
        }));
    }
    screen.save("zoom-icons", last.expect("a frame"));
}

/// The clipboard icons of the editor menu, small as used and large to judge the drawing.
#[test]
#[ignore = "writes images for a person to look at"]
fn gallery_of_the_clipboard_icons() {
    use crate::ui::render_tests::{Screen, gallery_dir};
    if gallery_dir().is_none() {
        return;
    }
    let mut screen = Screen::new(egui::vec2(260.0, 120.0));
    let muted = Color32::from_gray(190);
    let mut last = None;
    for _ in 0..3 {
        last = Some(screen.run(Vec::new(), |ui| {
            let painter = ui.painter();
            for (k, icon) in [Icon::Scissors, Icon::CopyDoc, Icon::Clipboard]
                .into_iter()
                .enumerate()
            {
                let x = 12.0 + k as f32 * 80.0;
                paint(
                    painter,
                    Rect::from_min_size(pos2(x, 12.0), Vec2::splat(12.0)),
                    icon,
                    muted,
                );
                paint(
                    painter,
                    Rect::from_min_size(pos2(x, 36.0), Vec2::splat(64.0)),
                    icon,
                    muted,
                );
            }
        }));
    }
    screen.save("clipboard-icons", last.expect("a frame"));
}
