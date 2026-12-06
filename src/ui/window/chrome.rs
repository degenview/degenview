//! The window frame around the tab strip. A tab window has no native title bar: the strip is the
//! title bar, as in Firefox. macOS keeps its traffic lights, drawn by AppKit over the strip's left
//! end (`leading_inset` keeps tabs clear of them). Windows and Linux have no decorations; the
//! strip draws minimize / maximize / close at its right end (`trailing_inset`), and the app draws
//! the resize borders too ([`handle_resize_edges`]): neither system leaves an undecorated window
//! a native one. On Windows `winit` makes the client area cover the whole window, but for one row
//! at the top.

use crate::i18n::{tr, tr_c};
use crate::native_bridge;
use crate::ui::theme;
use eframe::egui::{
    self, Color32, CursorIcon, Id, Pos2, Rect, Sense, Stroke, Ui, Vec2, ViewportBuilder, pos2,
    vec2, viewport::ResizeDirection,
};

/// Room the native traffic lights take at the strip's left end (macOS).
const TRAFFIC_LIGHTS_WIDTH: f32 = 78.0;
const CONTROL_WIDTH: f32 = 46.0;
const CONTROL_COUNT: f32 = 3.0;
/// Width of the band along a window edge that starts a resize.
pub const RESIZE_MARGIN: f32 = 5.0;

/// A click on one of the drawn window buttons.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Minimize,
    ToggleMaximize,
    Close,
}

/// The window's application id (Wayland `app_id`, X11 class): what a Linux launcher or taskbar
/// matches to the `.desktop` file, and so to its icon. Permanent; see `docs/flatpak.md`.
pub const APP_ID: &str = "es.nico.degenview";

/// The app icon with its corners rounded, for the window systems that draw an icon as it is.
#[cfg(not(target_os = "macos"))]
pub fn app_icon() -> std::sync::Arc<egui::IconData> {
    use std::sync::{Arc, OnceLock};
    static ICON: OnceLock<Arc<egui::IconData>> = OnceLock::new();
    Arc::clone(ICON.get_or_init(|| {
        let bytes = include_bytes!("../../../assets/brand/DegenView-512-rounded.png");
        Arc::new(eframe::icon_data::from_png_bytes(bytes).expect("the bundled icon decodes"))
    }))
}

/// Gives a window the app id and icon the first (hidden) viewport has, so a taskbar or Alt+Tab
/// shows the app's icon for every window, not only the one eframe made. macOS windows share the
/// Dock's icon, so they are left alone.
pub fn branded(builder: ViewportBuilder) -> ViewportBuilder {
    #[cfg(target_os = "macos")]
    {
        builder
    }
    #[cfg(not(target_os = "macos"))]
    {
        builder.with_app_id(APP_ID).with_icon(app_icon())
    }
}

/// Whether tab windows round their own corners (`window_corners`): on Linux, where they have no
/// native frame to do it, and the system composites, so a transparent window can show what is behind
/// its corners. A Wayland session always composites; on X11 a compositor must own the screen's
/// `_NET_WM_CM_S<n>` selection, or the corners would come out black. Decided once, at startup: a
/// compositor started later is not noticed. macOS rounds its windows itself, and Windows is not
/// done yet.
pub fn rounded_corners() -> bool {
    #[cfg(target_os = "linux")]
    {
        static ROUNDED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ROUNDED.get_or_init(|| {
            std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty())
                || x11_compositing()
        })
    }
    #[cfg(not(target_os = "linux"))]
    {
        false
    }
}

/// Whether the X server has a compositing manager, which says so by owning `_NET_WM_CM_S<screen>`
/// (EWMH). Any trouble reaching the server counts as no.
#[cfg(target_os = "linux")]
fn x11_compositing() -> bool {
    use x11rb::protocol::xproto::ConnectionExt;
    let Ok((connection, screen)) = x11rb::connect(None) else {
        return false;
    };
    let owner = connection
        .intern_atom(false, format!("_NET_WM_CM_S{screen}").as_bytes())
        .ok()
        .and_then(|cookie| cookie.reply().ok())
        .and_then(|atom| connection.get_selection_owner(atom.atom).ok())
        .and_then(|cookie| cookie.reply().ok());
    owner.is_some_and(|reply| reply.owner != x11rb::NONE)
}

/// Rounds the corners of the tab window being drawn, when it should be: last in the frame, over
/// everything, and not while maximized or fullscreen.
pub fn paint_rounded_corners(ctx: &egui::Context) {
    let (maximized, fullscreen) = ctx.input(|input| {
        let viewport = input.viewport();
        (
            viewport.maximized == Some(true),
            viewport.fullscreen == Some(true),
        )
    });
    if super::corners::corners_wanted(rounded_corners(), maximized, fullscreen) {
        super::corners::erase(ctx, super::corners::WINDOW_CORNER_RADIUS);
    }
}

/// Turns a tab window's viewport into one without a native title bar.
pub fn apply(builder: ViewportBuilder) -> ViewportBuilder {
    if cfg!(target_os = "macos") {
        // The content runs under a transparent title bar; the traffic lights stay.
        builder
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
    } else {
        branded(builder)
            .with_decorations(false)
            // See through to the desktop at the rounded corners (`window_corners`).
            .with_transparent(rounded_corners())
    }
}

/// Shows a deferred viewport, its window created hidden.
///
/// The desktop must not see a window before its first frame: the OS paints an unpainted window
/// white, which is the flash a launch (or any window opening) shows. eframe applies `Visible`
/// only after the frame that sent it is painted, so the window appears already drawn.
pub fn show_viewport(
    ctx: &egui::Context,
    id: egui::ViewportId,
    builder: ViewportBuilder,
    ui: impl Fn(&mut Ui, egui::ViewportClass) + Send + Sync + 'static,
) {
    // The mark is shared by every window, so it is kept per viewport (`shown`); and a window that
    // was closed and opened again keeps its id, so a mark left by its last life is dropped when
    // nothing lives under that id any more.
    if !ctx.input(|input| input.raw.viewports.contains_key(&id)) {
        ctx.data_mut(|data| data.remove::<()>(shown(id)));
    }
    ctx.show_viewport_deferred(id, builder.with_visible(false), move |content, class| {
        reveal(content.ctx());
        ui(content, class);
    });
}

/// Asks for the window to be shown if this is its first pass.
fn reveal(ctx: &egui::Context) {
    let mark = shown(ctx.viewport_id());
    if ctx.data(|data| data.get_temp::<()>(mark)).is_none() {
        ctx.data_mut(|data| data.insert_temp(mark, ()));
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
    }
}

/// The mark saying a window has shown itself.
fn shown(viewport: egui::ViewportId) -> Id {
    Id::unique(("window_revealed", viewport))
}

/// Moves the root out of sight before eframe shows it for the first time.
///
/// eframe shows the root once, after its first painted frame, and `App::ui` hides it on the pass
/// after that. On Windows that one pass is enough to see: the window is made at (0, 0), 78×102 —
/// the builder's 1×1 at (-10000, -10000) is not what it comes up with — so the screen's corner
/// flashes. The `Visible` command arrives after the show; moving the window does not.
pub fn park_root_at_creation() {
    #[cfg(windows)]
    platform::park_root();
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, TRUE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOZORDER,
        SetWindowPos,
    };
    use windows_sys::core::BOOL;

    /// Parks every top-level window this process has at the moment: at this point in the start that
    /// is only the root and winit's event target, which has no screen presence. Off every monitor
    /// (Windows keeps it at -8000) and hidden, so the show eframe makes lands where nothing shows.
    pub fn park_root() {
        unsafe extern "system" fn park(window: HWND, _: LPARAM) -> BOOL {
            let mut process = 0;
            // SAFETY: the call only writes the id through the pointer it is given.
            unsafe { GetWindowThreadProcessId(window, &mut process) };
            if process == std::process::id() {
                // SAFETY: a window this process owns, moved off the desktop and hidden.
                unsafe {
                    SetWindowPos(
                        window,
                        std::ptr::null_mut(),
                        -10_000,
                        -10_000,
                        1,
                        1,
                        SWP_NOACTIVATE | SWP_NOZORDER | SWP_HIDEWINDOW,
                    );
                }
            }
            TRUE
        }

        // SAFETY: the callback lives for the call and reaches nothing but the window it is given.
        unsafe { EnumWindows(Some(park), 0) };
    }
}

/// Strip room kept free on the left. Fullscreen windows have no traffic lights.
pub const fn leading_inset(fullscreen: bool) -> f32 {
    if cfg!(target_os = "macos") && !fullscreen {
        TRAFFIC_LIGHTS_WIDTH
    } else {
        0.0
    }
}

/// Strip room kept free on the right, for the drawn window buttons.
pub const fn trailing_inset() -> f32 {
    if cfg!(target_os = "macos") {
        0.0
    } else {
        CONTROL_WIDTH * CONTROL_COUNT
    }
}

/// Whether this window draws its own resize borders: every window [`apply`] leaves without
/// decorations. macOS keeps its native frame.
pub const fn resizes_itself() -> bool {
    cfg!(not(target_os = "macos"))
}

/// Makes `rect` work as the window's title bar: a drag moves the window and a double-click
/// maximizes or restores it. Call it before the widgets inside are added, so they take the
/// pointer where they are.
pub fn title_bar(ui: &Ui, rect: Rect, id: Id) {
    let response = ui.interact(rect, id, Sense::click_and_drag());
    if response.drag_started_by(egui::PointerButton::Primary) {
        start_window_drag(ui.ctx(), ui.ctx().viewport_id());
    }
    if response.double_clicked() {
        let maximized = ui.input(|input| input.viewport().maximized == Some(true));
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
    }
}

/// Hands the drag of `viewport`'s window to the window system, with the pointer's button held.
/// Every such drag goes through here.
pub fn start_window_drag(ctx: &egui::Context, viewport: egui::ViewportId) {
    // macOS drags from the press itself, and the release still reaches the app.
    if native_bridge::drag_window() {
        return;
    }
    let at = ctx.input_for(viewport, |input| input.pointer.latest_pos());
    ctx.plugin_or_default::<HandedDrags>()
        .lock()
        .released
        .insert(viewport, at.unwrap_or_default());
    ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::StartDrag);
    ctx.request_repaint_of(viewport);
}

/// Windows whose drag the window system took, with where the pointer was. Wayland and X11 keep
/// the release for themselves, and egui, still seeing the button down, would take the next press
/// for the same one and ignore that drag. So the release is told to it in the next frame.
#[derive(Default)]
struct HandedDrags {
    released: egui::ViewportIdMap<Pos2>,
}

impl egui::Plugin for HandedDrags {
    fn debug_name(&self) -> &'static str {
        "HandedDrags"
    }

    fn input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        let Some(pos) = self.released.remove(&input.viewport_id) else {
            return;
        };
        // First: it happened before anything else the frame heard of. A release that does
        // arrive later is of a button already up, which egui ignores.
        input.events.insert(
            0,
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            },
        );
    }
}

/// What a button over a [`title_bar`] senses. It claims drags it has no use for: egui hands a
/// drag on a click-only widget to the one under it, which would move the window.
pub fn title_bar_button() -> Sense {
    Sense::click_and_drag()
}

/// Draws the window buttons in `strip` (the whole strip) and reports a click.
pub fn window_controls(ui: &mut Ui, strip: Rect, maximized: bool) -> Option<Control> {
    if trailing_inset() == 0.0 {
        return None;
    }
    let mut clicked = None;
    let painter = ui.painter().clone();
    let controls = [
        (
            Control::Minimize,
            "minimize",
            tr_c!("window button", "Minimize"),
        ),
        (
            Control::ToggleMaximize,
            "maximize",
            if maximized {
                tr!("Restore")
            } else {
                tr!("Maximize")
            },
        ),
        (Control::Close, "close", tr!("Close")),
    ];
    for (index, (control, key, name)) in controls.into_iter().enumerate() {
        let left = strip.right() - CONTROL_WIDTH * (CONTROL_COUNT - index as f32);
        let rect = Rect::from_min_size(
            pos2(left, strip.top()),
            vec2(CONTROL_WIDTH, strip.height() - 1.0),
        );
        let response = ui.interact(
            rect,
            Id::unique(("window-control", key)),
            title_bar_button(),
        );
        let response = crate::ui::accessibility::label(response, name).on_hover_text(name);
        let danger = control == Control::Close;
        if response.hovered() {
            painter.rect_filled(
                rect,
                0.0,
                if danger {
                    Color32::from_rgb(196, 43, 28)
                } else {
                    theme::ink(18)
                },
            );
        }
        let color = if danger && response.hovered() {
            Color32::WHITE
        } else {
            theme::text_primary()
        };
        paint_glyph(&painter, rect.center(), control, maximized, color);
        if response.clicked() {
            clicked = Some(control);
        }
    }
    clicked
}

fn paint_glyph(
    painter: &egui::Painter,
    center: Pos2,
    control: Control,
    maximized: bool,
    c: Color32,
) {
    let stroke = Stroke::new(1.0, c);
    let half = 5.0;
    match control {
        Control::Minimize => {
            painter.hline(
                center.x - half..=center.x + half,
                center.y.round() + 0.5,
                stroke,
            );
        }
        Control::ToggleMaximize if maximized => {
            // Two overlapping squares: the front one, and the corner of the one behind it.
            let front = Rect::from_min_size(
                pos2(center.x - half, center.y - half + 2.0),
                Vec2::splat(8.0),
            );
            painter.rect_stroke(front, 0.0, stroke, egui::StrokeKind::Inside);
            let back = [
                pos2(front.left() + 2.0, front.top()),
                pos2(front.left() + 2.0, front.top() - 2.0),
                pos2(front.right() + 2.0, front.top() - 2.0),
                pos2(front.right() + 2.0, front.bottom() - 2.0),
                pos2(front.right(), front.bottom() - 2.0),
            ];
            painter.add(egui::Shape::line(back.to_vec(), stroke));
        }
        Control::ToggleMaximize => {
            let square = Rect::from_center_size(center, Vec2::splat(half * 2.0 - 1.0));
            painter.rect_stroke(square, 0.0, stroke, egui::StrokeKind::Inside);
        }
        Control::Close => {
            let r = half - 0.5;
            painter.line_segment([center + vec2(-r, -r), center + vec2(r, r)], stroke);
            painter.line_segment([center + vec2(-r, r), center + vec2(r, -r)], stroke);
        }
    }
}

/// The resize direction for a pointer at `pos` in a window of `size`, within `margin` of an edge.
/// Corners win over edges.
pub fn edge_at(pos: Pos2, size: Vec2, margin: f32) -> Option<ResizeDirection> {
    if pos.x < 0.0 || pos.y < 0.0 || pos.x > size.x || pos.y > size.y {
        return None;
    }
    let west = pos.x < margin;
    let east = pos.x > size.x - margin;
    let north = pos.y < margin;
    let south = pos.y > size.y - margin;
    match (north, south, west, east) {
        (true, _, true, _) => Some(ResizeDirection::NorthWest),
        (true, _, _, true) => Some(ResizeDirection::NorthEast),
        (_, true, true, _) => Some(ResizeDirection::SouthWest),
        (_, true, _, true) => Some(ResizeDirection::SouthEast),
        (true, ..) => Some(ResizeDirection::North),
        (_, true, ..) => Some(ResizeDirection::South),
        (_, _, true, _) => Some(ResizeDirection::West),
        (_, _, _, true) => Some(ResizeDirection::East),
        _ => None,
    }
}

fn cursor_for(direction: ResizeDirection) -> CursorIcon {
    match direction {
        ResizeDirection::North => CursorIcon::ResizeNorth,
        ResizeDirection::South => CursorIcon::ResizeSouth,
        ResizeDirection::East => CursorIcon::ResizeEast,
        ResizeDirection::West => CursorIcon::ResizeWest,
        ResizeDirection::NorthEast => CursorIcon::ResizeNorthEast,
        ResizeDirection::SouthEast => CursorIcon::ResizeSouthEast,
        ResizeDirection::NorthWest => CursorIcon::ResizeNorthWest,
        ResizeDirection::SouthWest => CursorIcon::ResizeSouthWest,
    }
}

/// Resize borders for a window that has none of its own (Windows, Linux): the cursor over an edge,
/// and a press there hands the resize to the window system. Call it last in each of that window's
/// frames, so the resize cursor wins over one the content set.
pub fn handle_resize_edges(ctx: &egui::Context) {
    if resizes_itself() {
        resize_borders(ctx);
    }
}

fn resize_borders(ctx: &egui::Context) {
    let viewport = ctx.viewport_id();
    ctx.plugin_or_default::<ResizeBorders>()
        .lock()
        .windows
        .insert(viewport);
    let direction = ctx.input(|input| {
        // A drag that wanders to the edge keeps its own cursor.
        if input.pointer.any_down() || locked(input.viewport()) {
            return None;
        }
        resize_at(input.pointer.hover_pos()?, input.content_rect())
    });
    if let Some(direction) = direction {
        ctx.set_cursor_icon(cursor_for(direction));
    }
}

/// Takes a press on a border out of the input before egui routes it, so it reaches no widget.
/// Widgets over the content cannot do that: egui gives a press to what was under the pointer's
/// last place in the frame, among the widgets of the frame before, so a quick move off the border,
/// or the first frame after leaving maximized, would hand it to the content.
#[derive(Default)]
struct ResizeBorders {
    /// The windows that have asked for borders. The others keep their native frame.
    windows: egui::ViewportIdSet,
}

impl egui::Plugin for ResizeBorders {
    fn debug_name(&self) -> &'static str {
        "ResizeBorders"
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let viewport = input.viewport_id;
        if !self.windows.contains(&viewport) || locked(input.viewport()) {
            return;
        }
        let Some(window) = input.screen_rect else {
            return;
        };
        while let Some((index, direction)) =
            input.events.iter().enumerate().find_map(|(index, event)| {
                let pos = primary_button(event, true)?;
                Some((index, resize_at(pos, window)?))
            })
        {
            input.events.remove(index);
            let release = input.events[index..]
                .iter()
                .position(|event| primary_button(event, false).is_some());
            match release {
                // Pressed and let go within one frame: there is nothing left to drag, and the
                // window system must not be put into a resize with no button down.
                Some(release) => {
                    input.events.remove(index + release);
                }
                None => {
                    ctx.send_viewport_cmd_to(
                        viewport,
                        egui::ViewportCommand::BeginResize(direction),
                    );
                    break;
                }
            }
        }
    }
}

/// Where a primary button event of this kind happened.
fn primary_button(event: &egui::Event, down: bool) -> Option<Pos2> {
    match event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            ..
        } if *pressed == down => Some(*pos),
        _ => None,
    }
}

/// A maximized or fullscreen window has no borders to drag.
fn locked(viewport: &egui::ViewportInfo) -> bool {
    viewport.maximized == Some(true) || viewport.fullscreen == Some(true)
}

fn resize_at(pos: Pos2, window: Rect) -> Option<ResizeDirection> {
    edge_at(pos - window.min.to_vec2(), window.size(), RESIZE_MARGIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_keeps_clear_of_the_window_buttons() {
        if cfg!(target_os = "macos") {
            assert_eq!(leading_inset(false), TRAFFIC_LIGHTS_WIDTH);
            assert_eq!(leading_inset(true), 0.0);
            assert_eq!(trailing_inset(), 0.0);
        } else {
            assert_eq!(leading_inset(false), 0.0);
            assert_eq!(trailing_inset(), CONTROL_WIDTH * CONTROL_COUNT);
        }
    }

    #[test]
    fn edges_and_corners_start_the_matching_resize() {
        let size = vec2(800.0, 600.0);
        let m = RESIZE_MARGIN;
        assert_eq!(edge_at(pos2(400.0, 300.0), size, m), None);
        assert_eq!(
            edge_at(pos2(400.0, 1.0), size, m),
            Some(ResizeDirection::North)
        );
        assert_eq!(
            edge_at(pos2(400.0, 599.0), size, m),
            Some(ResizeDirection::South)
        );
        assert_eq!(
            edge_at(pos2(1.0, 300.0), size, m),
            Some(ResizeDirection::West)
        );
        assert_eq!(
            edge_at(pos2(799.0, 300.0), size, m),
            Some(ResizeDirection::East)
        );
        assert_eq!(
            edge_at(pos2(1.0, 1.0), size, m),
            Some(ResizeDirection::NorthWest)
        );
        assert_eq!(
            edge_at(pos2(799.0, 1.0), size, m),
            Some(ResizeDirection::NorthEast)
        );
        assert_eq!(
            edge_at(pos2(1.0, 599.0), size, m),
            Some(ResizeDirection::SouthWest)
        );
        assert_eq!(
            edge_at(pos2(799.0, 599.0), size, m),
            Some(ResizeDirection::SouthEast)
        );
    }

    #[test]
    fn a_pointer_outside_the_window_resizes_nothing() {
        let size = vec2(800.0, 600.0);
        assert_eq!(edge_at(pos2(-1.0, 300.0), size, RESIZE_MARGIN), None);
        assert_eq!(edge_at(pos2(400.0, 601.0), size, RESIZE_MARGIN), None);
    }

    const WINDOW: Vec2 = vec2(800.0, 600.0);

    /// What one frame did, with content that fills the window and sets a cursor of its own.
    struct Frame {
        cursor: CursorIcon,
        resize: Vec<ResizeDirection>,
        content_pressed: bool,
        content_clicked: bool,
    }

    /// One frame of a tab window.
    fn frame(ctx: &egui::Context, events: Vec<egui::Event>, maximized: bool) -> Frame {
        frame_of(ctx, egui::ViewportId::ROOT, events, maximized, true)
    }

    fn frame_of(
        ctx: &egui::Context,
        viewport: egui::ViewportId,
        events: Vec<egui::Event>,
        maximized: bool,
        borders: bool,
    ) -> Frame {
        let mut input = egui::RawInput {
            viewport_id: viewport,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
            events,
            ..Default::default()
        };
        input.viewports.entry(viewport).or_default().maximized = Some(maximized);
        let (mut content_pressed, mut content_clicked) = (false, false);
        let mut output = ctx.run_ui(input, |ui| {
            let rect = ui.ctx().content_rect();
            let content = ui.interact(rect, Id::unique("content"), Sense::click_and_drag());
            content_pressed = content.is_pointer_button_down_on();
            content_clicked = content.clicked();
            if content.hovered() || content_pressed {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            }
            if borders {
                resize_borders(ui.ctx());
            }
        });
        output.textures_delta.clear();
        let resize = output.viewport_output[&viewport]
            .commands
            .iter()
            .filter_map(|command| match command {
                egui::ViewportCommand::BeginResize(direction) => Some(*direction),
                _ => None,
            })
            .collect();
        Frame {
            cursor: output.platform_output.cursor_icon,
            resize,
            content_pressed,
            content_clicked,
        }
    }

    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn moved(pos: Pos2) -> egui::Event {
        egui::Event::PointerMoved(pos)
    }

    /// A context that has laid the window out, with the pointer then moved to `pos`.
    fn pointing_at(pos: Pos2, maximized: bool) -> (egui::Context, Frame) {
        let ctx = egui::Context::default();
        for _ in 0..2 {
            frame(&ctx, Vec::new(), maximized);
        }
        frame(&ctx, vec![moved(pos)], maximized);
        let hovering = frame(&ctx, Vec::new(), maximized);
        (ctx, hovering)
    }

    /// Releases at `pos` and says whether the content took that for a click.
    fn clicks_on_release(ctx: &egui::Context, pos: Pos2) -> bool {
        frame(ctx, vec![button(pos, false)], false).content_clicked
    }

    #[test]
    fn a_border_takes_the_cursor_and_the_press_from_the_content_under_it() {
        use ResizeDirection as R;
        for (pos, direction) in [
            (pos2(400.0, 1.0), R::North),
            (pos2(400.0, 598.0), R::South),
            (pos2(1.0, 300.0), R::West),
            (pos2(798.0, 300.0), R::East),
            (pos2(1.0, 1.0), R::NorthWest),
            (pos2(798.0, 1.0), R::NorthEast),
            (pos2(1.0, 598.0), R::SouthWest),
            (pos2(798.0, 598.0), R::SouthEast),
        ] {
            let (ctx, hovering) = pointing_at(pos, false);
            assert_eq!(hovering.cursor, cursor_for(direction), "{pos:?}");
            assert!(hovering.resize.is_empty(), "{pos:?}");

            let pressed = frame(&ctx, vec![button(pos, true)], false);
            assert_eq!(pressed.resize, vec![direction], "{pos:?}");
            assert!(!pressed.content_pressed, "{pos:?}");
            assert!(!clicks_on_release(&ctx, pos), "{pos:?}");
        }
    }

    #[test]
    fn a_press_is_judged_where_it_was_made_not_where_the_pointer_went_after() {
        let (edge, inward) = (pos2(798.0, 10.0), pos2(794.0, 10.0));
        let (ctx, _) = pointing_at(edge, false);
        let pressed = frame(&ctx, vec![button(edge, true), moved(inward)], false);
        assert_eq!(pressed.resize, vec![ResizeDirection::East]);
        assert!(!pressed.content_pressed);
        assert!(!clicks_on_release(&ctx, inward));
    }

    #[test]
    fn a_click_on_a_border_within_one_frame_does_nothing() {
        let pos = pos2(798.0, 10.0);
        let (ctx, _) = pointing_at(pos, false);
        let both = frame(&ctx, vec![button(pos, true), button(pos, false)], false);
        assert!(both.resize.is_empty());
        assert!(!both.content_clicked);
        assert!(!frame(&ctx, Vec::new(), false).content_clicked);
    }

    #[test]
    fn the_first_frame_out_of_maximized_already_has_its_borders() {
        let pos = pos2(798.0, 300.0);
        let (ctx, _) = pointing_at(pos, true);
        let pressed = frame(&ctx, vec![button(pos, true)], false);
        assert_eq!(pressed.resize, vec![ResizeDirection::East]);
        assert!(!clicks_on_release(&ctx, pos));
    }

    #[test]
    fn inside_the_borders_the_content_has_the_pointer() {
        // The innermost point that is not the border's, and one well inside.
        for x in [800.0 - RESIZE_MARGIN, 700.0] {
            let pos = pos2(x, 300.0);
            let (ctx, hovering) = pointing_at(pos, false);
            assert_eq!(hovering.cursor, CursorIcon::Crosshair, "{x}");
            let pressed = frame(&ctx, vec![button(pos, true)], false);
            assert!(pressed.content_pressed, "{x}");
            assert!(pressed.resize.is_empty(), "{x}");
            assert!(clicks_on_release(&ctx, pos), "{x}");
        }
    }

    #[test]
    fn a_drag_that_reaches_the_edge_keeps_its_cursor() {
        let (start, edge) = (pos2(700.0, 300.0), pos2(798.0, 300.0));
        let (ctx, _) = pointing_at(start, false);
        frame(&ctx, vec![button(start, true)], false);
        let dragging = frame(&ctx, vec![moved(edge)], false);
        assert_eq!(dragging.cursor, CursorIcon::Crosshair);
        assert!(dragging.resize.is_empty());
    }

    #[test]
    fn a_maximized_window_has_no_borders() {
        let pos = pos2(798.0, 300.0);
        let (ctx, hovering) = pointing_at(pos, true);
        assert_eq!(hovering.cursor, CursorIcon::Crosshair);
        let pressed = frame(&ctx, vec![button(pos, true)], true);
        assert!(pressed.content_pressed);
        assert!(pressed.resize.is_empty());
    }

    #[test]
    fn a_window_that_did_not_ask_for_borders_keeps_its_presses() {
        let pos = pos2(798.0, 300.0);
        let (ctx, _) = pointing_at(pos, false);
        let settings = egui::ViewportId::from_hash_of("settings");
        for events in [Vec::new(), Vec::new(), vec![moved(pos)]] {
            frame_of(&ctx, settings, events, false, false);
        }
        let pressed = frame_of(&ctx, settings, vec![button(pos, true)], false, false);
        assert!(pressed.content_pressed);
        assert!(pressed.resize.is_empty());
    }

    #[test]
    fn the_borders_are_not_stops_for_the_tab_key() {
        let ctx = egui::Context::default();
        let tab = egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        for _ in 0..6 {
            let input = egui::RawInput {
                events: vec![tab.clone()],
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| resize_borders(ui.ctx()));
            output.textures_delta.clear();
            assert_eq!(ctx.memory(|memory| memory.focused()), None);
        }
    }

    /// One frame of a window whose top band is a title bar; says whether it asked to be moved.
    fn title_frame(ctx: &egui::Context, events: Vec<egui::Event>) -> bool {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let band = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 44.0));
            title_bar(ui, band, Id::unique("title"));
        });
        output.textures_delta.clear();
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::StartDrag)
    }

    /// Wayland and X11 keep the release of a drag they take over, so the app never hears of it.
    #[test]
    fn a_drag_the_window_system_took_does_not_swallow_the_next_one() {
        let ctx = egui::Context::default();
        title_frame(&ctx, Vec::new());
        for from in [pos2(100.0, 20.0), pos2(300.0, 20.0), pos2(500.0, 20.0)] {
            title_frame(&ctx, vec![moved(from)]);
            title_frame(&ctx, vec![button(from, true)]);
            assert!(
                title_frame(&ctx, vec![moved(from + vec2(40.0, 0.0))]),
                "{from:?}"
            );
            // No release: the window system has the pointer now.
            title_frame(&ctx, vec![egui::Event::PointerGone]);
        }
    }

    #[test]
    fn idle_borders_ask_for_no_repaint() {
        let ctx = egui::Context::default();
        for _ in 0..4 {
            frame(&ctx, Vec::new(), false);
        }
        assert!(!ctx.has_requested_repaint());
    }

    #[test]
    fn only_macos_keeps_a_native_frame() {
        assert_eq!(resizes_itself(), !cfg!(target_os = "macos"));
    }

    /// One pass of `viewport`, revealing it if it is its first; says whether it asked to be shown.
    fn reveal_pass(ctx: &egui::Context, viewport: egui::ViewportId) -> bool {
        let mut input = egui::RawInput {
            viewport_id: viewport,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, WINDOW)),
            ..Default::default()
        };
        input.viewports.entry(viewport).or_default();
        let mut output = ctx.run_ui(input, |ui| reveal(ui.ctx()));
        output.textures_delta.clear();
        output.viewport_output[&viewport]
            .commands
            .iter()
            .any(|command| matches!(command, egui::ViewportCommand::Visible(true)))
    }

    /// One pass of the root asking for `viewport`, which is a live window or one long gone.
    fn ask_for(ctx: &egui::Context, viewport: egui::ViewportId, live: bool) {
        let mut input = egui::RawInput::default();
        if live {
            input.viewports.entry(viewport).or_default();
        }
        let mut output = ctx.run_ui(input, |_| {
            show_viewport(ctx, viewport, ViewportBuilder::default(), |_, _| {});
        });
        output.textures_delta.clear();
    }

    #[test]
    fn each_window_shows_itself_once_after_its_first_pass() {
        let ctx = egui::Context::default();
        let settings = egui::ViewportId::from_hash_of("settings");
        let alerts = egui::ViewportId::from_hash_of("alerts");

        assert!(
            reveal_pass(&ctx, settings),
            "the first pass shows the window"
        );
        assert!(!reveal_pass(&ctx, settings), "and no pass after it");
        assert!(
            reveal_pass(&ctx, alerts),
            "another window is not held back by the first one"
        );
    }

    #[test]
    fn a_window_opened_again_is_shown_again() {
        let ctx = egui::Context::default();
        let settings = egui::ViewportId::from_hash_of("settings");
        ask_for(&ctx, settings, false);
        assert!(reveal_pass(&ctx, settings));

        ask_for(&ctx, settings, true);
        assert!(!reveal_pass(&ctx, settings), "a live window stays shown");

        // Closed: nothing lives under that id any more, so the next opening shows itself again.
        ask_for(&ctx, settings, false);
        assert!(reveal_pass(&ctx, settings), "a reopened window appears");
    }
}
