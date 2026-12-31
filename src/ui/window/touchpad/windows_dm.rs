//! DirectManipulation, one viewport a window.
//!
//! Every window of this thread is subclassed. A window that egui paints gets a DirectManipulation
//! viewport; `WM_PAINT` is also how the two are told apart, since eframe runs a viewport's pass
//! while its window handles that message. A touchpad contact arrives as `DM_POINTERHITTEST` and
//! is handed to the viewport, which from then on is asked for what moved once a frame, right
//! before the pass that uses it. The frames keep coming until the coasting ends.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::DirectManipulation::{
    DIRECTMANIPULATION_CONFIGURATION, DIRECTMANIPULATION_CONFIGURATION_INTERACTION,
    DIRECTMANIPULATION_CONFIGURATION_RAILS_X, DIRECTMANIPULATION_CONFIGURATION_RAILS_Y,
    DIRECTMANIPULATION_CONFIGURATION_SCALING, DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_INERTIA,
    DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_X, DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_Y,
    DIRECTMANIPULATION_INERTIA, DIRECTMANIPULATION_READY, DIRECTMANIPULATION_RUNNING,
    DIRECTMANIPULATION_STATUS, DIRECTMANIPULATION_VIEWPORT_OPTIONS_MANUALUPDATE,
    DirectManipulationManager, IDirectManipulationContent, IDirectManipulationFrameInfoProvider,
    IDirectManipulationManager, IDirectManipulationUpdateManager, IDirectManipulationViewport,
    IDirectManipulationViewportEventHandler, IDirectManipulationViewportEventHandler_Impl,
};
use windows::Win32::Graphics::Gdi::InvalidateRect;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Input::Pointer::GetPointerType;
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    DM_POINTERHITTEST, GetClientRect, POINTER_INPUT_TYPE, PT_TOUCHPAD, WM_NCDESTROY, WM_PAINT,
};
use windows_core::{Ref, implement};

use super::gesture::{Gesture, Status};
use crate::native_bridge;

/// Tells this subclass from any other of the same window.
const SUBCLASS_ID: usize = 0x444d_5450;
/// How long a contact that has not moved anything is still asked about.
const CONTACT_PATIENCE: Duration = Duration::from_secs(5);

thread_local! {
    /// The windows egui has painted, by handle value. `None` where DirectManipulation could not
    /// be set up: the window keeps its wheel messages.
    static WINDOWS: RefCell<HashMap<isize, Option<Rc<Window>>>> = RefCell::default();
    /// The window handling `WM_PAINT`, 0 outside of it.
    static PAINTING: Cell<isize> = const { Cell::new(0) };
}

pub fn install(ctx: &egui::Context) {
    ctx.add_plugin(Touchpad::default());
}

#[derive(Default)]
struct Touchpad {
    subclassed: Vec<isize>,
}

impl egui::Plugin for Touchpad {
    fn debug_name(&self) -> &'static str {
        "touchpad"
    }

    fn on_begin_pass(&mut self, _ui: &mut egui::Ui) {
        let windows = native_bridge::windows_of_this_thread();
        self.subclassed.retain(|window| windows.contains(window));
        for window in windows {
            if !self.subclassed.contains(&window) {
                // SAFETY: the window is one of this thread's, and the procedure is a function of
                // this program that lives as long as it does.
                let done = unsafe {
                    SetWindowSubclass(handle(window), Some(procedure), SUBCLASS_ID, 0).as_bool()
                };
                if done {
                    self.subclassed.push(window);
                }
            }
        }
    }

    fn input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let painting = PAINTING.get();
        if painting == 0 {
            return;
        }
        let Some(window) = window_of(painting) else {
            return;
        };
        let pixels_per_point =
            input.viewport().native_pixels_per_point.unwrap_or(1.0) * ctx.zoom_factor();
        // What is held: the frame's last change, else what the frame before ended with.
        let modifiers = input
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                egui::Event::ModifiersChanged(now) => Some(*now),
                _ => None,
            })
            .unwrap_or_else(|| ctx.input_for(input.viewport_id, |last| last.modifiers));
        let events = window
            .shared
            .gesture
            .borrow_mut()
            .take(pixels_per_point, modifiers);
        input.events.extend(events);
    }
}

fn handle(window: isize) -> HWND {
    HWND(window as *mut _)
}

/// The DirectManipulation viewport of a window egui paints, set up the first time.
fn window_of(window: isize) -> Option<Rc<Window>> {
    if let Some(known) = WINDOWS.with_borrow(|windows| windows.get(&window).cloned()) {
        return known;
    }
    let made = match Window::new(handle(window)) {
        Ok(made) => Some(Rc::new(made)),
        Err(error) => {
            log::warn!("touchpad coasting is off for a window: {error}");
            None
        }
    };
    WINDOWS.with_borrow_mut(|windows| windows.insert(window, made.clone()));
    made
}

/// The viewport of a window that has one already.
fn attached(window: HWND) -> Option<Rc<Window>> {
    WINDOWS.with_borrow(|windows| windows.get(&(window.0 as isize)).cloned().flatten())
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match message {
        DM_POINTERHITTEST => {
            if let Some(attached) = attached(window) {
                attached.contact(wparam);
            }
        }
        WM_PAINT => {
            if let Some(attached) = attached(window) {
                attached.update();
            }
            let before = PAINTING.replace(window.0 as isize);
            // SAFETY: the arguments are the ones this procedure was called with.
            let result = unsafe { DefSubclassProc(window, message, wparam, lparam) };
            PAINTING.set(before);
            // Looked up again: the first frame is what attaches the window.
            if self::attached(window).is_some_and(|attached| attached.busy()) {
                redraw(window);
            }
            return result;
        }
        WM_NCDESTROY => {
            WINDOWS.with_borrow_mut(|windows| windows.remove(&(window.0 as isize)));
            // SAFETY: removes what `on_begin_pass` set, by the same procedure and id.
            let _ = unsafe { RemoveWindowSubclass(window, Some(procedure), SUBCLASS_ID) };
        }
        _ => {}
    }
    // SAFETY: the arguments are the ones this procedure was called with.
    unsafe { DefSubclassProc(window, message, wparam, lparam) }
}

/// Asks for another frame.
fn redraw(window: HWND) {
    // SAFETY: no pointer is passed. A window that is gone is ignored.
    let _ = unsafe { InvalidateRect(Some(window), None, false) };
}

/// What a window and the handler of its viewport both hold.
#[derive(Default)]
struct Shared {
    gesture: RefCell<Gesture>,
    /// The client area in pixels.
    size: Cell<(i32, i32)>,
    /// Until when a contact that has moved nothing is waited for.
    waiting: Cell<Option<Instant>>,
}

struct Window {
    handle: HWND,
    manager: IDirectManipulationManager,
    updates: IDirectManipulationUpdateManager,
    viewport: IDirectManipulationViewport,
    handler: u32,
    shared: Rc<Shared>,
}

impl Window {
    fn new(handle: HWND) -> windows_core::Result<Self> {
        let size = client_size(handle)?;
        let shared = Rc::new(Shared::default());
        shared.size.set(size);
        let configuration = DIRECTMANIPULATION_CONFIGURATION(
            [
                DIRECTMANIPULATION_CONFIGURATION_INTERACTION,
                DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_X,
                DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_Y,
                DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_INERTIA,
                DIRECTMANIPULATION_CONFIGURATION_RAILS_X,
                DIRECTMANIPULATION_CONFIGURATION_RAILS_Y,
                DIRECTMANIPULATION_CONFIGURATION_SCALING,
            ]
            .iter()
            .fold(0, |all, one| all | one.0),
        );
        let events: IDirectManipulationViewportEventHandler = Handler {
            shared: shared.clone(),
        }
        .into();
        // SAFETY: COM calls on this thread, which the windowing library has initialised for COM
        // (it registers the window for drag and drop). Every argument outlives its call.
        unsafe {
            let manager: IDirectManipulationManager =
                CoCreateInstance(&DirectManipulationManager, None, CLSCTX_INPROC_SERVER)?;
            let updates: IDirectManipulationUpdateManager = manager.GetUpdateManager()?;
            let viewport: IDirectManipulationViewport =
                manager.CreateViewport(None::<&IDirectManipulationFrameInfoProvider>, handle)?;
            viewport.ActivateConfiguration(configuration)?;
            viewport.SetViewportOptions(DIRECTMANIPULATION_VIEWPORT_OPTIONS_MANUALUPDATE)?;
            let handler = viewport.AddEventHandler(Some(handle), &events)?;
            viewport.SetViewportRect(&rect(size))?;
            manager.Activate(handle)?;
            viewport.Enable()?;
            updates.Update(None::<&IDirectManipulationFrameInfoProvider>)?;
            Ok(Self {
                handle,
                manager,
                updates,
                viewport,
                handler,
                shared,
            })
        }
    }

    /// A pointer is about to move something: a touchpad's is taken, any other left to Windows.
    fn contact(&self, wparam: WPARAM) {
        let pointer = (wparam.0 & 0xffff) as u32;
        let mut kind = POINTER_INPUT_TYPE::default();
        // SAFETY: the type is written to a local.
        let taken = unsafe {
            GetPointerType(pointer, &raw mut kind).is_ok()
                && kind == PT_TOUCHPAD
                && self.viewport.SetContact(pointer).is_ok()
        };
        if taken {
            self.shared
                .waiting
                .set(Some(Instant::now() + CONTACT_PATIENCE));
            redraw(self.handle);
        }
    }

    /// Has DirectManipulation report what moved since the last frame.
    fn update(&self) {
        if let Ok(size) = client_size(self.handle)
            && size != self.shared.size.get()
            && self.shared.gesture.borrow().resting()
        {
            self.shared.size.set(size);
            // SAFETY: the rectangle is a local that outlives the call.
            let _ = unsafe { self.viewport.SetViewportRect(&rect(size)) };
        }
        // SAFETY: a COM call on the thread the object was made on. It calls the handler before
        // returning, so nothing of `shared` may be borrowed here.
        let _ = unsafe {
            self.updates
                .Update(None::<&IDirectManipulationFrameInfoProvider>)
        };
    }

    /// Whether another frame has something to do.
    fn busy(&self) -> bool {
        let gesture = self.shared.gesture.borrow();
        !gesture.resting()
            || gesture.pending()
            || self
                .shared
                .waiting
                .get()
                .is_some_and(|until| Instant::now() < until)
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: COM calls on the thread the objects were made on. A window that is being
        // destroyed makes some fail, which leaves nothing to do.
        unsafe {
            let _ = self.viewport.Stop();
            let _ = self.viewport.Disable();
            let _ = self.viewport.RemoveEventHandler(self.handler);
            let _ = self.viewport.Abandon();
            let _ = self.manager.Deactivate(self.handle);
        }
    }
}

fn client_size(window: HWND) -> windows_core::Result<(i32, i32)> {
    let mut rect = RECT::default();
    // SAFETY: the rectangle is written to a local.
    unsafe { GetClientRect(window, &raw mut rect)? };
    // A minimised window has no size, which DirectManipulation does not take.
    Ok((rect.right.max(1), rect.bottom.max(1)))
}

fn rect((width, height): (i32, i32)) -> RECT {
    RECT {
        left: 0,
        top: 0,
        right: width,
        bottom: height,
    }
}

#[implement(IDirectManipulationViewportEventHandler)]
struct Handler {
    shared: Rc<Shared>,
}

impl IDirectManipulationViewportEventHandler_Impl for Handler_Impl {
    fn OnViewportStatusChanged(
        &self,
        viewport: Ref<IDirectManipulationViewport>,
        current: DIRECTMANIPULATION_STATUS,
        previous: DIRECTMANIPULATION_STATUS,
    ) -> windows_core::Result<()> {
        if current == previous {
            return Ok(());
        }
        let status = match current {
            DIRECTMANIPULATION_RUNNING => Status::Touching,
            DIRECTMANIPULATION_INERTIA => Status::Coasting,
            DIRECTMANIPULATION_READY => Status::Rest,
            _ => return Ok(()),
        };
        if status != Status::Rest {
            self.shared.waiting.set(None);
        }
        // Let go of before `ZoomToRect`, which calls back.
        let put_back = self.shared.gesture.borrow_mut().status(status);
        if put_back && let Some(viewport) = viewport.as_ref() {
            let (width, height) = self.shared.size.get();
            // SAFETY: no pointer is passed.
            unsafe { viewport.ZoomToRect(0.0, 0.0, width as f32, height as f32, false)? };
        }
        Ok(())
    }

    fn OnViewportUpdated(
        &self,
        _viewport: Ref<IDirectManipulationViewport>,
    ) -> windows_core::Result<()> {
        Ok(())
    }

    fn OnContentUpdated(
        &self,
        _viewport: Ref<IDirectManipulationViewport>,
        content: Ref<IDirectManipulationContent>,
    ) -> windows_core::Result<()> {
        let Some(content) = content.as_ref() else {
            return Ok(());
        };
        // A 3×2 affine transform: scale, two skews, scale, then the offset.
        let mut transform = [0.0_f32; 6];
        // SAFETY: the matrix is written to a local of the length given.
        unsafe { content.GetContentTransform(&mut transform)? };
        let [scale, _, _, _, x, y] = transform;
        self.shared
            .gesture
            .borrow_mut()
            .content(scale, egui::vec2(x, y));
        Ok(())
    }
}
