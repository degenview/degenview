use eframe::egui;

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NativeCommand {
    NewTab,
    /// File ▸ New Script, for the focused Pine Studio.
    NewScript,
    OpenSettings,
    /// DegenView ▸ Check for Updates….
    CheckForUpdates,
    /// View ▸ Pine Studio.
    OpenPineStudio,
    /// View ▸ Portfolio.
    OpenPortfolio,
    /// View ▸ Doji: shows or hides the assistant.
    ToggleDoji,
    /// File ▸ Import from TradingView….
    ImportTradingView,
    /// Help ▸ Setup Assistant….
    OpenSetupAssistant,
    /// Help ▸ DegenView Documentation.
    OpenDocs,
    /// Help ▸ DegenView on GitHub.
    OpenGitHub,
    /// Help ▸ Buy Me a Coffee.
    OpenCoffee,
    SaveCurrentLayout,
    /// File ▸ Close Tab: the tab in front, or the whole window in front if it holds no tabs.
    CloseTab,
    /// Window ▸ Move Tab to New Window, for the window in front.
    MoveTabToNewWindow,
    /// Window ▸ Merge All Windows, into the window in front.
    MergeAllWindows,
    SelectNextTab,
    SelectPreviousTab,
    /// ⌘Q, the Dock's Quit or a logout, held back while the app asks about unsaved scripts.
    Quit,
    /// Edit ▸ Cut, Copy, Paste, Go to Definition and Rename Symbol…: for the Pine Studio's
    /// code editor, whenever it has the keyboard.
    EditCut,
    EditCopy,
    EditPaste,
    GoToDefinition,
    RenameSymbol,
}

/// What the Edit menu can do right now. Everything is off unless a Pine Studio editor has the
/// keyboard; an item that is off is grey, and AppKit then leaves its key to the window, so ⌘C in
/// a chart or a text field elsewhere behaves exactly as it did before the menu existed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EditMenu {
    pub cut: bool,
    pub copy: bool,
    pub paste: bool,
    pub go_to_definition: bool,
    pub rename: bool,
}

impl EditMenu {
    fn bits(self) -> u8 {
        u8::from(self.cut)
            | u8::from(self.copy) << 1
            | u8::from(self.paste) << 2
            | u8::from(self.go_to_definition) << 3
            | u8::from(self.rename) << 4
    }

    #[cfg(any(target_os = "macos", test))]
    fn from_bits(bits: u8) -> Self {
        Self {
            cut: bits & 1 != 0,
            copy: bits & 2 != 0,
            paste: bits & 4 != 0,
            go_to_definition: bits & 8 != 0,
            rename: bits & 16 != 0,
        }
    }
}

static EDIT_MENU: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Tells the Edit menu what is available; the app does it every frame.
pub fn set_edit_menu(menu: EditMenu) {
    EDIT_MENU.store(menu.bits(), std::sync::atomic::Ordering::Release);
}

static NEW_SCRIPT_ENABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Tells File ▸ New Script whether it may run: the app says so every frame, on only while a Pine
/// Studio has focus and no sheet is up. Kept apart from [`EditMenu`], which the editor rewrites.
pub fn set_new_script_enabled(enabled: bool) {
    NEW_SCRIPT_ENABLED.store(enabled, std::sync::atomic::Ordering::Release);
}

#[cfg(target_os = "macos")]
fn new_script_enabled() -> bool {
    NEW_SCRIPT_ENABLED.load(std::sync::atomic::Ordering::Acquire)
}

#[cfg(target_os = "macos")]
fn edit_menu() -> EditMenu {
    EditMenu::from_bits(EDIT_MENU.load(std::sync::atomic::Ordering::Acquire))
}

/// What the menu bar says, in the language in use. Items are found by the action they send, never
/// by their title, so a title can change with the language; the table is kept apart from AppKit so
/// a test can read it.
#[cfg(any(target_os = "macos", test))]
mod menu_titles {
    use crate::i18n::{tr, tr_c};

    /// The product name, which is not translated.
    const APP_NAME: &str = "DegenView";

    /// Tags of the top-level menus (the items of the menu bar), so a menu is found without its title.
    pub const FILE: isize = 9001;
    pub const EDIT: isize = 9002;
    pub const VIEW: isize = 9003;
    pub const WINDOW: isize = 9004;
    pub const HELP: isize = 9005;

    pub fn menu(tag: isize) -> Option<&'static str> {
        Some(match tag {
            FILE => tr_c!("menu bar", "File"),
            EDIT => tr_c!("menu bar", "Edit"),
            VIEW => tr_c!("menu bar", "View"),
            WINDOW => tr_c!("menu bar", "Window"),
            HELP => tr_c!("menu bar", "Help"),
            _ => return None,
        })
    }

    /// The title of the item that sends `action` (an Objective-C selector name such as
    /// `openSettings:`), or `None` for an action this app does not title.
    pub fn item(action: &str) -> Option<String> {
        Some(match action {
            // The application menu. winit makes the standard items in English; they are titled
            // again here by their selectors, which stay the system's.
            "openSettings:" => tr!("Settings…").to_string(),
            "checkForUpdates:" => tr!("Check for Updates…").to_string(),
            "hide:" => tr!("Hide {app}", app = APP_NAME),
            "hideOtherApplications:" => tr!("Hide Others").to_string(),
            "unhideAllApplications:" => tr!("Show All").to_string(),
            "terminate:" => tr!("Quit {app}", app = APP_NAME),
            // File.
            "newWindowForTab:" => tr!("New Tab").to_string(),
            "newScript:" => tr!("New Script").to_string(),
            "importTradingView:" => tr!("Import from TradingView…").to_string(),
            "closeTab:" => tr!("Close Tab").to_string(),
            "saveCurrentLayout:" => tr!("Save").to_string(),
            // Edit.
            "editCut:" => tr!("Cut").to_string(),
            "editCopy:" => tr!("Copy").to_string(),
            "editPaste:" => tr!("Paste").to_string(),
            "goToDefinition:" => tr!("Go to Definition").to_string(),
            "renameSymbol:" => tr!("Rename Symbol…").to_string(),
            // View.
            "openPineStudio:" => tr!("Pine Studio").to_string(),
            "openPortfolio:" => tr!("Portfolio").to_string(),
            "toggleDoji:" => tr!("Doji").to_string(),
            "toggleFullScreen:" => full_screen(false),
            // Window.
            "performMiniaturize:" => tr_c!("menu bar", "Minimize").to_string(),
            "moveTabToNewWindow:" => tr!("Move Tab to New Window").to_string(),
            "mergeAllWindows:" => tr!("Merge All Windows").to_string(),
            "selectNextTab:" => tr!("Show Next Tab").to_string(),
            "selectPreviousTab:" => tr!("Show Previous Tab").to_string(),
            // Help.
            "openSetupAssistant:" => tr!("Setup Assistant…").to_string(),
            "openDocs:" => tr!("DegenView Documentation").to_string(),
            "openGitHub:" => tr!("DegenView on GitHub").to_string(),
            "openCoffee:" => tr!("Help supporting this project").to_string(),
            _ => return None,
        })
    }

    /// The title of View's full-screen item, which says what choosing it would do.
    pub fn full_screen(is_full_screen: bool) -> String {
        if is_full_screen {
            tr!("Exit Full Screen").to_string()
        } else {
            tr!("Enter Full Screen").to_string()
        }
    }

    /// The title of the Services submenu of the application menu, which has no action.
    pub fn services() -> &'static str {
        tr!("Services")
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{NativeCommand, menu_titles};
    use block2::RcBlock;
    use eframe::egui;
    use objc2::ffi;
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject, Bool, ProtocolObject, Sel};
    use objc2::sel;
    use objc2_app_kit::{
        NSAccessibility, NSApplication, NSApplicationDelegate, NSEvent, NSEventMask,
        NSEventModifierFlags, NSMenu, NSMenuItem, NSWindow, NSWindowStyleMask,
    };
    use objc2_foundation::{MainThreadMarker, NSString, ns_string};
    use std::cell::RefCell;
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Mutex, OnceLock};

    static COMMANDS: Mutex<Vec<NativeCommand>> = Mutex::new(Vec::new());
    static CONTEXT: OnceLock<egui::Context> = OnceLock::new();
    static INSTALLED: OnceLock<()> = OnceLock::new();
    /// Whether a terminate request is held for the app to answer (see `intercept_quit`).
    static INTERCEPT_QUIT: AtomicBool = AtomicBool::new(false);

    extern "C-unwind" fn new_window_for_tab(
        _delegate: &AnyObject,
        _selector: Sel,
        _sender: Option<&AnyObject>,
    ) {
        if let Ok(mut commands) = COMMANDS.lock() {
            commands.push(NativeCommand::NewTab);
        }
        if let Some(ctx) = CONTEXT.get() {
            ctx.request_repaint();
        }
    }

    /// `NSApplicationTerminateReply`: with the Pine Studio open, the app asks before it goes;
    /// it quits itself once the answer is in. Otherwise AppKit terminates as it always did.
    extern "C-unwind" fn should_terminate(
        _delegate: &AnyObject,
        _selector: Sel,
        _sender: Option<&AnyObject>,
    ) -> usize {
        const TERMINATE_CANCEL: usize = 0;
        const TERMINATE_NOW: usize = 1;
        if !INTERCEPT_QUIT.load(Ordering::Acquire) {
            return TERMINATE_NOW;
        }
        if let Ok(mut commands) = COMMANDS.lock() {
            commands.push(NativeCommand::Quit);
        }
        if let Some(ctx) = CONTEXT.get() {
            ctx.request_repaint();
        }
        TERMINATE_CANCEL
    }

    thread_local! {
        /// The latest press of the primary button, which a window drag starts from. Main thread
        /// only, where AppKit delivers events.
        static LAST_PRESS: RefCell<Option<Retained<NSEvent>>> = const { RefCell::new(None) };
    }

    fn remember_presses() {
        let remember = RcBlock::new(|event: NonNull<NSEvent>| {
            // SAFETY: AppKit hands the monitor a live event; retaining it keeps it so.
            let press = unsafe { Retained::retain(event.as_ptr()) };
            LAST_PRESS.with(|last| *last.borrow_mut() = press);
            // Passed on untouched.
            event.as_ptr()
        });
        // SAFETY: the block returns the event it was given, which is valid to dispatch.
        let monitor = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::LeftMouseDown,
                &remember,
            )
        };
        // Watches for as long as the app runs.
        std::mem::forget(monitor);
    }

    /// Hands AppKit the drag of the window that was pressed, from the press itself. winit's own
    /// `drag_window` passes whatever event came last, and AppKit reads the pointer's place in the
    /// window from it: after an app activation that place is its left edge, and the window jumps
    /// sideways by as far as the pointer was from there. `false` if no press was seen.
    pub fn drag_window() -> bool {
        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        let Some(press) = LAST_PRESS.with(|last| last.borrow().clone()) else {
            return false;
        };
        let Some(window) = press.window(mtm) else {
            return false;
        };
        // Let go before the drag was recognised: there is nothing left to move.
        if NSEvent::pressedMouseButtons() & 1 != 0 {
            window.performWindowDragWithEvent(&press);
        }
        true
    }

    pub fn intercept_quit(on: bool) {
        INTERCEPT_QUIT.store(on, Ordering::Release);
    }

    extern "C-unwind" fn new_script(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::NewScript);
    }

    extern "C-unwind" fn open_settings(
        _delegate: &AnyObject,
        _selector: Sel,
        _sender: Option<&AnyObject>,
    ) {
        if let Ok(mut commands) = COMMANDS.lock() {
            commands.push(NativeCommand::OpenSettings);
        }
        if let Some(ctx) = CONTEXT.get() {
            ctx.request_repaint();
        }
    }

    extern "C-unwind" fn check_for_updates(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::CheckForUpdates);
    }

    extern "C-unwind" fn open_pine_studio(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::OpenPineStudio);
    }

    extern "C-unwind" fn open_portfolio(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::OpenPortfolio);
    }

    extern "C-unwind" fn toggle_doji(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::ToggleDoji);
    }

    extern "C-unwind" fn import_tradingview(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::ImportTradingView);
    }

    extern "C-unwind" fn open_setup_assistant(
        _d: &AnyObject,
        _s: Sel,
        _sender: Option<&AnyObject>,
    ) {
        push(NativeCommand::OpenSetupAssistant);
    }

    extern "C-unwind" fn open_docs(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::OpenDocs);
    }

    extern "C-unwind" fn open_github(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::OpenGitHub);
    }

    extern "C-unwind" fn open_coffee(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::OpenCoffee);
    }

    extern "C-unwind" fn save_current_layout(
        _delegate: &AnyObject,
        _selector: Sel,
        _sender: Option<&AnyObject>,
    ) {
        if let Ok(mut commands) = COMMANDS.lock() {
            commands.push(NativeCommand::SaveCurrentLayout);
        }
        if let Some(ctx) = CONTEXT.get() {
            ctx.request_repaint();
        }
    }

    extern "C-unwind" fn close_tab(
        _delegate: &AnyObject,
        _selector: Sel,
        _sender: Option<&AnyObject>,
    ) {
        push(NativeCommand::CloseTab);
    }

    extern "C-unwind" fn move_tab_to_new_window(
        _delegate: &AnyObject,
        _selector: Sel,
        _sender: Option<&AnyObject>,
    ) {
        push(NativeCommand::MoveTabToNewWindow);
    }

    extern "C-unwind" fn merge_all_windows(
        _delegate: &AnyObject,
        _selector: Sel,
        _sender: Option<&AnyObject>,
    ) {
        push(NativeCommand::MergeAllWindows);
    }

    extern "C-unwind" fn select_next_tab(
        _delegate: &AnyObject,
        _selector: Sel,
        _sender: Option<&AnyObject>,
    ) {
        push(NativeCommand::SelectNextTab);
    }

    extern "C-unwind" fn select_previous_tab(
        _delegate: &AnyObject,
        _selector: Sel,
        _sender: Option<&AnyObject>,
    ) {
        push(NativeCommand::SelectPreviousTab);
    }

    extern "C-unwind" fn edit_cut(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::EditCut);
    }

    extern "C-unwind" fn edit_copy(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::EditCopy);
    }

    extern "C-unwind" fn edit_paste(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::EditPaste);
    }

    extern "C-unwind" fn go_to_definition(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::GoToDefinition);
    }

    extern "C-unwind" fn rename_symbol(_d: &AnyObject, _s: Sel, _sender: Option<&AnyObject>) {
        push(NativeCommand::RenameSymbol);
    }

    /// `validateMenuItem:`: the Edit items follow [`super::EditMenu`]; every other item the
    /// delegate owns is always available.
    extern "C-unwind" fn validate_menu_item(
        _delegate: &AnyObject,
        _selector: Sel,
        item: Option<&AnyObject>,
    ) -> Bool {
        let Some(item) = item else {
            return Bool::YES;
        };
        // SAFETY: `item` is the NSMenuItem AppKit is validating; `action` returns a selector.
        let action: Option<Sel> = unsafe { objc2::msg_send![item, action] };
        let menu = super::edit_menu();
        let enabled = match action {
            Some(action) if action == sel!(editCut:) => menu.cut,
            Some(action) if action == sel!(editCopy:) => menu.copy,
            Some(action) if action == sel!(editPaste:) => menu.paste,
            Some(action) if action == sel!(goToDefinition:) => menu.go_to_definition,
            Some(action) if action == sel!(renameSymbol:) => menu.rename,
            Some(action) if action == sel!(newScript:) => super::new_script_enabled(),
            _ => true,
        };
        Bool::new(enabled)
    }

    /// `menuNeedsUpdate:` of the View menu: names the full-screen item for the window in front.
    /// AppKit leaves a translated title alone, so it would keep saying "Enter" in full screen.
    extern "C-unwind" fn name_full_screen_item(
        _delegate: &AnyObject,
        _selector: Sel,
        menu: Option<&AnyObject>,
    ) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let Some(item) = menu
            .and_then(|menu| menu.downcast_ref::<NSMenu>())
            .and_then(|menu| item_sending(menu, sel!(toggleFullScreen:)))
        else {
            return;
        };
        let is_full_screen = NSApplication::sharedApplication(mtm)
            .keyWindow()
            .is_some_and(|window| window.styleMask().contains(NSWindowStyleMask::FullScreen));
        let title = menu_titles::full_screen(is_full_screen);
        set_title(&item, &NSString::from_str(&title));
    }

    fn push(command: NativeCommand) {
        if let Ok(mut commands) = COMMANDS.lock() {
            commands.push(command);
        }
        if let Some(ctx) = CONTEXT.get() {
            ctx.request_repaint();
        }
    }

    pub fn main_work_area() -> Option<[f32; 4]> {
        let mtm = MainThreadMarker::new()?;
        let primary_height = objc2_app_kit::NSScreen::screens(mtm)
            .iter()
            .next()?
            .frame()
            .size
            .height;
        let frame = objc2_app_kit::NSScreen::mainScreen(mtm)?.visibleFrame();
        Some(super::top_left_frame(
            [
                frame.origin.x,
                frame.origin.y,
                frame.size.width,
                frame.size.height,
            ],
            primary_height,
        ))
    }

    pub fn screen_layout() -> Vec<[i32; 4]> {
        let Some(mtm) = MainThreadMarker::new() else {
            return Vec::new();
        };
        let mut screens: Vec<[i32; 4]> = objc2_app_kit::NSScreen::screens(mtm)
            .iter()
            .map(|screen| {
                let frame = screen.frame();
                [
                    frame.origin.x.round() as i32,
                    frame.origin.y.round() as i32,
                    frame.size.width.round() as i32,
                    frame.size.height.round() as i32,
                ]
            })
            .collect();
        screens.sort_unstable();
        screens
    }

    /// Centres the close/minimise/zoom buttons of every tab window in a title bar `height` points
    /// tall. The buttons sit for AppKit's own 28 pt bar, so under a taller strip they would ride
    /// high. AppKit lays the bar out again on resize and when leaving full screen, so this runs
    /// every frame and writes only what differs. Windows without full-size content (Settings,
    /// Alerts) keep their native title bars untouched.
    pub fn center_traffic_lights(height: f64) {
        use objc2_app_kit::NSWindowButton;
        use objc2_foundation::{NSPoint, NSRect, NSSize};

        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        for window in NSApplication::sharedApplication(mtm).windows().iter() {
            let style = window.styleMask();
            if !style.contains(NSWindowStyleMask::FullSizeContentView)
                || style.contains(NSWindowStyleMask::FullScreen)
            {
                continue;
            }
            // AppKit drags the window from its title-bar band before egui sees the press, which
            // would carry a tab with it. The strip moves the window itself (StartDrag).
            if window.isMovable() {
                window.setMovable(false);
            }
            let (Some(close), Some(minimize), Some(zoom)) = (
                window.standardWindowButton(NSWindowButton::CloseButton),
                window.standardWindowButton(NSWindowButton::MiniaturizeButton),
                window.standardWindowButton(NSWindowButton::ZoomButton),
            ) else {
                continue;
            };
            // button → title bar → the container AppKit pins to the window's top edge.
            // SAFETY: both are plain view-hierarchy reads on the main thread, on views the
            // window owns and that stay alive for this call.
            let container = unsafe { close.superview().and_then(|bar| bar.superview()) };
            let Some(container) = container else {
                continue;
            };
            let top = window.frame().size.height;
            let wanted = NSRect::new(
                NSPoint::new(container.frame().origin.x, top - height),
                NSSize::new(container.frame().size.width, height),
            );
            if container.frame() != wanted {
                container.setFrame(wanted);
            }
            for button in [&close, &minimize, &zoom] {
                let frame = button.frame();
                let y = ((height - frame.size.height) / 2.0).round();
                if (frame.origin.y - y).abs() > 0.5 {
                    button.setFrameOrigin(NSPoint::new(frame.origin.x, y));
                }
            }
        }
    }

    pub fn install(ctx: &egui::Context) {
        let _ = CONTEXT.set(ctx.clone());
        INSTALLED.get_or_init(|| {
            let mtm = MainThreadMarker::new().expect("AppKit setup must run on the main thread");
            let app = NSApplication::sharedApplication(mtm);
            let delegate = app
                .delegate()
                .expect("winit must install its application delegate before app creation");
            let delegate_protocol: &ProtocolObject<dyn NSApplicationDelegate> = &delegate;
            let delegate_object: &AnyObject = delegate_protocol.as_ref();
            install_delegate_actions(delegate_object.class());
            install_menus(&app, mtm, delegate_object);
            // Tabs are drawn by the app (`ui::window::tab_bar`); keep AppKit from adding its own.
            NSWindow::setAllowsAutomaticWindowTabbing(false, mtm);
            remember_presses();
        });
    }

    fn install_delegate_actions(delegate_class: &'static AnyClass) {
        let implementation = unsafe {
            std::mem::transmute::<
                extern "C-unwind" fn(&AnyObject, Sel, Option<&AnyObject>) -> usize,
                objc2::runtime::Imp,
            >(should_terminate)
        };
        let added = unsafe {
            ffi::class_addMethod(
                delegate_class as *const AnyClass as *mut AnyClass,
                sel!(applicationShouldTerminate:),
                implementation,
                c"Q@:@".as_ptr(),
            )
        };
        assert!(
            added.as_bool(),
            "delegate already implements applicationShouldTerminate:"
        );
        install_action(delegate_class, sel!(newWindowForTab:), new_window_for_tab);
        install_action(delegate_class, sel!(newScript:), new_script);
        install_action(delegate_class, sel!(openSettings:), open_settings);
        install_action(delegate_class, sel!(checkForUpdates:), check_for_updates);
        install_action(delegate_class, sel!(openPineStudio:), open_pine_studio);
        install_action(delegate_class, sel!(openPortfolio:), open_portfolio);
        install_action(delegate_class, sel!(toggleDoji:), toggle_doji);
        install_action(
            delegate_class,
            sel!(openSetupAssistant:),
            open_setup_assistant,
        );
        install_action(delegate_class, sel!(openDocs:), open_docs);
        install_action(delegate_class, sel!(importTradingView:), import_tradingview);
        install_action(delegate_class, sel!(openGitHub:), open_github);
        install_action(delegate_class, sel!(openCoffee:), open_coffee);
        // The View menu's `NSMenuDelegate` method.
        install_action(
            delegate_class,
            sel!(menuNeedsUpdate:),
            name_full_screen_item,
        );
        install_action(
            delegate_class,
            sel!(saveCurrentLayout:),
            save_current_layout,
        );
        install_action(delegate_class, sel!(closeTab:), close_tab);
        install_action(
            delegate_class,
            sel!(moveTabToNewWindow:),
            move_tab_to_new_window,
        );
        install_action(delegate_class, sel!(mergeAllWindows:), merge_all_windows);
        install_action(delegate_class, sel!(selectNextTab:), select_next_tab);
        install_action(
            delegate_class,
            sel!(selectPreviousTab:),
            select_previous_tab,
        );
        install_action(delegate_class, sel!(editCut:), edit_cut);
        install_action(delegate_class, sel!(editCopy:), edit_copy);
        install_action(delegate_class, sel!(editPaste:), edit_paste);
        install_action(delegate_class, sel!(goToDefinition:), go_to_definition);
        install_action(delegate_class, sel!(renameSymbol:), rename_symbol);
        let validate = unsafe {
            std::mem::transmute::<
                extern "C-unwind" fn(&AnyObject, Sel, Option<&AnyObject>) -> Bool,
                objc2::runtime::Imp,
            >(validate_menu_item)
        };
        // BOOL is `bool` ("B") on Apple silicon and `signed char` ("c") on Intel.
        #[cfg(target_arch = "aarch64")]
        let signature = c"B@:@";
        #[cfg(not(target_arch = "aarch64"))]
        let signature = c"c@:@";
        let added = unsafe {
            ffi::class_addMethod(
                delegate_class as *const AnyClass as *mut AnyClass,
                sel!(validateMenuItem:),
                validate,
                signature.as_ptr(),
            )
        };
        assert!(
            added.as_bool(),
            "delegate already implements validateMenuItem:"
        );
    }

    fn install_action(
        delegate_class: &'static AnyClass,
        selector: Sel,
        action: extern "C-unwind" fn(&AnyObject, Sel, Option<&AnyObject>),
    ) {
        let implementation = unsafe {
            std::mem::transmute::<
                extern "C-unwind" fn(&AnyObject, Sel, Option<&AnyObject>),
                objc2::runtime::Imp,
            >(action)
        };
        let added = unsafe {
            ffi::class_addMethod(
                delegate_class as *const AnyClass as *mut AnyClass,
                selector,
                implementation,
                c"v@:@".as_ptr(),
            )
        };
        assert!(added.as_bool(), "delegate already implements {selector}");
    }

    pub fn take_commands() -> Vec<NativeCommand> {
        COMMANDS
            .lock()
            .map(|mut commands| std::mem::take(&mut *commands))
            .unwrap_or_default()
    }

    fn install_menus(app: &NSApplication, mtm: MainThreadMarker, delegate: &AnyObject) {
        let menubar = app.mainMenu().unwrap_or_else(|| NSMenu::new(mtm));

        // winit creates the standard application menu. Add Settings there instead of appending
        // another top-level DegenView menu next to it.
        let app_menu =
            if let Some(existing) = menubar.itemAtIndex(0).and_then(|item| item.submenu()) {
                existing
            } else {
                let item = NSMenuItem::new(mtm);
                let menu = NSMenu::initWithTitle(mtm.alloc(), ns_string!("DegenView"));
                item.setSubmenu(Some(&menu));
                menubar.insertItem_atIndex(&item, 0);
                menu
            };
        remove_about_item(&app_menu);
        let settings = if let Some(existing) = item_sending(&app_menu, sel!(openSettings:)) {
            existing.setKeyEquivalent(ns_string!(","));
            existing
        } else {
            let settings = menu_item(mtm, sel!(openSettings:), ns_string!(","));
            app_menu.insertItem_atIndex(&settings, 0);
            settings
        };
        unsafe { settings.setTarget(Some(delegate)) };
        let updates = menu_item(mtm, sel!(checkForUpdates:), ns_string!(""));
        unsafe { updates.setTarget(Some(delegate)) };
        app_menu.insertItem_atIndex(&updates, app_menu.indexOfItem(&settings) + 1);

        let file_menu = submenu(mtm, menu_titles::FILE);
        for (selector, key) in [
            (sel!(newWindowForTab:), ns_string!("t")),
            (sel!(newScript:), ns_string!("n")),
            (sel!(importTradingView:), ns_string!("")),
            (sel!(closeTab:), ns_string!("w")),
            (sel!(saveCurrentLayout:), ns_string!("s")),
        ] {
            let item = menu_item(mtm, selector, key);
            unsafe { item.setTarget(Some(delegate)) };
            file_menu.addItem(&item);
        }
        menubar.addItem(&top_level(mtm, menu_titles::FILE, &file_menu));

        // Edit: the code editor's clipboard and navigation. Items are grey (and their keys left to
        // the window) unless a Pine Studio editor has the keyboard; see `EditMenu`.
        let edit_menu = submenu(mtm, menu_titles::EDIT);
        for (selector, key) in [
            (sel!(editCut:), ns_string!("x")),
            (sel!(editCopy:), ns_string!("c")),
            (sel!(editPaste:), ns_string!("v")),
        ] {
            let item = menu_item(mtm, selector, key);
            unsafe { item.setTarget(Some(delegate)) };
            edit_menu.addItem(&item);
        }
        edit_menu.addItem(&NSMenuItem::separatorItem(mtm));
        // Xcode's chords: F12 and F2 are media keys on a Mac keyboard. The editor answers the
        // F-keys itself.
        for (selector, key) in [
            (sel!(goToDefinition:), ns_string!("j")),
            (sel!(renameSymbol:), ns_string!("e")),
        ] {
            let item = menu_item(mtm, selector, key);
            item.setKeyEquivalentModifierMask(
                NSEventModifierFlags::Control | NSEventModifierFlags::Command,
            );
            unsafe { item.setTarget(Some(delegate)) };
            edit_menu.addItem(&item);
        }
        menubar.addItem(&top_level(mtm, menu_titles::EDIT, &edit_menu));

        // View: the two tabs that are one per app (each opens its tab, or shows the one that is
        // open, as the chart toolbar's buttons do), and full screen.
        let view_menu = submenu(mtm, menu_titles::VIEW);
        for selector in [sel!(openPineStudio:), sel!(openPortfolio:)] {
            let item = menu_item(mtm, selector, ns_string!(""));
            unsafe { item.setTarget(Some(delegate)) };
            view_menu.addItem(&item);
        }
        // The assistant is not a tab: it floats over whichever one is in front. ⌘J.
        let doji = menu_item(mtm, sel!(toggleDoji:), ns_string!("j"));
        unsafe { doji.setTarget(Some(delegate)) };
        view_menu.addItem(&doji);
        view_menu.addItem(&NSMenuItem::separatorItem(mtm));
        // macOS gets ⌃⌘F from this item; winit's menu bar has none. It has no target, so it goes
        // to whichever window is in front.
        let full_screen = menu_item(mtm, sel!(toggleFullScreen:), ns_string!("f"));
        full_screen.setKeyEquivalentModifierMask(
            NSEventModifierFlags::Control | NSEventModifierFlags::Command,
        );
        view_menu.addItem(&full_screen);
        // SAFETY: the app delegate answers `menuNeedsUpdate:` (see `install_delegate_actions`)
        // and lives as long as the app.
        unsafe {
            let _: () = objc2::msg_send![&*view_menu, setDelegate: delegate];
        }
        menubar.addItem(&top_level(mtm, menu_titles::VIEW, &view_menu));

        let window_menu = submenu(mtm, menu_titles::WINDOW);
        window_menu.addItem(&menu_item(mtm, sel!(performMiniaturize:), ns_string!("m")));
        window_menu.addItem(&NSMenuItem::separatorItem(mtm));
        for selector in [
            sel!(moveTabToNewWindow:),
            sel!(mergeAllWindows:),
            sel!(selectNextTab:),
            sel!(selectPreviousTab:),
        ] {
            let item = menu_item(mtm, selector, ns_string!(""));
            unsafe { item.setTarget(Some(delegate)) };
            window_menu.addItem(&item);
        }
        menubar.addItem(&top_level(mtm, menu_titles::WINDOW, &window_menu));
        app.setWindowsMenu(Some(&window_menu));

        // Help: the Setup Assistant, then the user guide, the project's GitHub organisation and the
        // maintainer's Buy Me a Coffee page.
        let help_menu = submenu(mtm, menu_titles::HELP);
        for selector in [
            sel!(openSetupAssistant:),
            sel!(openDocs:),
            sel!(openGitHub:),
            sel!(openCoffee:),
        ] {
            let item = menu_item(mtm, selector, ns_string!(""));
            unsafe { item.setTarget(Some(delegate)) };
            help_menu.addItem(&item);
            if selector == sel!(openSetupAssistant:) {
                help_menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
        }
        menubar.addItem(&top_level(mtm, menu_titles::HELP, &help_menu));
        app.setHelpMenu(Some(&help_menu));
        app.setMainMenu(Some(&menubar));
        retitle(app);
        TITLED_IN.store(crate::i18n::revision(), Ordering::Release);
    }

    /// Titles the menu bar in the language in use: every item by the action it sends, every
    /// top-level menu by its tag. Menus are built once; this runs again when the language changes.
    fn retitle(app: &NSApplication) {
        let Some(menubar) = app.mainMenu() else {
            return;
        };
        let services = app.servicesMenu();
        for top in menubar.itemArray() {
            if let Some(title) = menu_titles::menu(top.tag()) {
                let title = NSString::from_str(title);
                top.setTitle(&title);
                if let Some(menu) = top.submenu() {
                    menu.setTitle(&title);
                }
            }
            let Some(menu) = top.submenu() else {
                continue;
            };
            for item in menu.itemArray() {
                if services.as_ref().is_some_and(|services| {
                    item.submenu()
                        .is_some_and(|sub| Retained::as_ptr(&sub) == Retained::as_ptr(services))
                }) {
                    set_title(&item, &NSString::from_str(menu_titles::services()));
                    continue;
                }
                let title = item
                    .action()
                    .and_then(|action| action.name().to_str().ok().and_then(menu_titles::item));
                if let Some(title) = title {
                    set_title(&item, &NSString::from_str(&title));
                }
            }
        }
    }

    /// The revision of the language the menu bar is titled in.
    static TITLED_IN: AtomicU64 = AtomicU64::new(u64::MAX);

    /// Retitles the menu bar when the language changed since it was last titled. Cheap to call
    /// every frame; AppKit is touched only from the main thread, which the app's `update` is.
    pub fn follow_language() {
        let revision = crate::i18n::revision();
        if TITLED_IN.load(Ordering::Acquire) == revision {
            return;
        }
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        retitle(&NSApplication::sharedApplication(mtm));
        TITLED_IN.store(revision, Ordering::Release);
    }

    /// The item of `menu` that sends `action`.
    fn item_sending(menu: &NSMenu, action: Sel) -> Option<Retained<NSMenuItem>> {
        menu.itemArray()
            .into_iter()
            .find(|item| item.action() == Some(action))
    }

    /// An empty menu for the top-level menu `tag`; `retitle` gives it its title.
    fn submenu(mtm: MainThreadMarker, tag: isize) -> Retained<NSMenu> {
        let title = menu_titles::menu(tag).unwrap_or_default();
        NSMenu::initWithTitle(mtm.alloc(), &NSString::from_str(title))
    }

    /// The menu bar item that holds `menu`, tagged so `retitle` finds it without its title.
    fn top_level(mtm: MainThreadMarker, tag: isize, menu: &NSMenu) -> Retained<NSMenuItem> {
        let item = NSMenuItem::new(mtm);
        item.setTag(tag);
        item.setSubmenu(Some(menu));
        item
    }

    /// Drops winit's "About DegenView": the stock panel has nothing to show, About lives in
    /// Settings. It runs before the menus are titled, so the title is winit's English one.
    fn remove_about_item(menu: &NSMenu) {
        let about = (0..menu.numberOfItems()).find(|index| {
            menu.itemAtIndex(*index)
                .is_some_and(|item| item.title().to_string().starts_with("About"))
        });
        if let Some(index) = about {
            menu.removeItemAtIndex(index);
        }
    }

    /// A menu item that sends `selector`, titled for it in the language in use.
    fn menu_item(mtm: MainThreadMarker, selector: Sel, key: &NSString) -> Retained<NSMenuItem> {
        let title = NSString::from_str(
            selector
                .name()
                .to_str()
                .ok()
                .and_then(menu_titles::item)
                .as_deref()
                .unwrap_or_default(),
        );
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &title, Some(selector), key)
        };
        // VoiceOver names menu items from their title; make it explicit.
        item.setAccessibilityTitle(Some(&title));
        item
    }

    fn set_title(item: &NSMenuItem, title: &NSString) {
        item.setTitle(title);
        item.setAccessibilityTitle(Some(title));
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    use super::NativeCommand;
    use eframe::egui;

    pub fn install(_ctx: &egui::Context) {}

    pub fn follow_language() {}

    pub fn take_commands() -> Vec<NativeCommand> {
        Vec::new()
    }

    pub fn intercept_quit(_on: bool) {}

    pub fn drag_window() -> bool {
        false
    }

    pub fn center_traffic_lights(_height: f64) {}

    pub fn main_work_area() -> Option<[f32; 4]> {
        None
    }

    pub fn screen_layout() -> Vec<[i32; 4]> {
        Vec::new()
    }
}

/// The usable area of the main screen as `[x, y, width, height]` in points with a top-left
/// origin, which is what a window position uses. `None` off macOS.
pub fn main_work_area() -> Option<[f32; 4]> {
    platform::main_work_area()
}

/// The displays as `[x, y, width, height]` in whole points, sorted: which arrangement the windows
/// sit in (`model::tab::window_frames`). Empty off macOS, and off the main thread.
pub fn screen_layout() -> Vec<[i32; 4]> {
    platform::screen_layout()
}

/// AppKit measures from the bottom-left of the primary screen; a window position from the
/// top-left of it.
#[cfg(any(target_os = "macos", test))]
fn top_left_frame(frame: [f64; 4], primary_height: f64) -> [f32; 4] {
    let [x, y, width, height] = frame;
    [
        x as f32,
        (primary_height - (y + height)) as f32,
        width as f32,
        height as f32,
    ]
}

/// Asks Windows 11 to round the corners of the app's windows, as macOS and the Linux corner pass
/// do for theirs; a no-op elsewhere. Runs every frame, since a
/// window is created after the app starts, and touches each window once.
pub fn round_window_corners() {
    #[cfg(windows)]
    round_corners::apply();
}

/// The windows the calling thread owns, as handle values.
#[cfg(windows)]
mod thread_windows {
    use std::ffi::c_void;

    pub type Hwnd = *mut c_void;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumThreadWindows(
            thread: u32,
            callback: unsafe extern "system" fn(Hwnd, isize) -> i32,
            data: isize,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    pub fn all() -> Vec<isize> {
        let mut windows: Vec<isize> = Vec::new();
        let data = &raw mut windows as isize;
        // SAFETY: `data` points at a local that outlives the synchronous enumeration, and only the
        // callback touches it while it runs.
        unsafe { EnumThreadWindows(GetCurrentThreadId(), collect, data) };
        windows
    }

    unsafe extern "system" fn collect(window: Hwnd, data: isize) -> i32 {
        // SAFETY: `data` is the `Vec<isize>` `all` passed, alive and unaliased during the
        // enumeration.
        unsafe { (*(data as *mut Vec<isize>)).push(window as isize) };
        1
    }
}

#[cfg(windows)]
mod round_corners {
    use super::thread_windows::{self, Hwnd};
    use std::cell::RefCell;
    use std::collections::HashSet;
    use std::ffi::c_void;

    /// `DWMWA_WINDOW_CORNER_PREFERENCE`.
    const WINDOW_CORNER_PREFERENCE: u32 = 33;
    /// `DWMWCP_ROUND`: round, whatever the window's style.
    const ROUND: u32 = 2;

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            window: Hwnd,
            attribute: u32,
            value: *const c_void,
            size: u32,
        ) -> i32;
    }

    thread_local! {
        /// The windows (as handle values) already asked to round, whether or not the system
        /// could: a failure on Windows 10 would only repeat.
        static HANDLED: RefCell<HashSet<isize>> = RefCell::new(HashSet::new());
    }

    /// Rounds every window this thread owns that has not been handled yet.
    pub fn apply() {
        let windows = thread_windows::all();
        HANDLED.with_borrow_mut(|handled| {
            // A closed window's handle value can be reused by a later window.
            handled.retain(|window| windows.contains(window));
            for window in windows {
                // `insert` is false for a window seen before.
                if handled.insert(window) {
                    let round = ROUND;
                    // SAFETY: `window` is a live window of this thread, and the attribute is set
                    // from a pointer to a local of the stated size. The result is not used:
                    // Windows 10 refuses the attribute and stays square.
                    unsafe {
                        DwmSetWindowAttribute(
                            window as Hwnd,
                            WINDOW_CORNER_PREFERENCE,
                            (&raw const round).cast(),
                            size_of::<u32>() as u32,
                        );
                    }
                }
            }
        });
    }
}

/// egui-winit turns a title bar dark once its window exists, and has it redrawn in the same
/// instant. Some systems then draw the caption text in the new colour but leave the bar in the old
/// one until the window is next activated: white text on a light bar when Windows is light and the
/// app is dark. This plugin has the bar drawn again on a later pass, in every window.
#[cfg(windows)]
mod title_bars {
    use super::thread_windows::{self, Hwnd};
    use eframe::egui;
    use std::collections::HashMap;
    use std::ffi::c_void;

    /// `DWMWA_USE_IMMERSIVE_DARK_MODE`.
    const USE_IMMERSIVE_DARK_MODE: u32 = 20;
    const WM_NCACTIVATE: u32 = 0x0086;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> Hwnd;
        fn GetWindowRect(window: Hwnd, rect: *mut [i32; 4]) -> i32;
        fn GetClientRect(window: Hwnd, rect: *mut [i32; 4]) -> i32;
        fn DefWindowProcW(window: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut c_void;
        fn GetProcAddress(
            module: *mut c_void,
            name: *const u8,
        ) -> Option<unsafe extern "system" fn()>;
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmGetWindowAttribute(
            window: Hwnd,
            attribute: u32,
            value: *mut c_void,
            size: u32,
        ) -> i32;
    }

    pub fn install(ctx: &egui::Context) {
        ctx.add_plugin(TitleBars::default());
    }

    #[derive(Default)]
    struct TitleBars {
        /// Whether each window's title bar (by handle value) was last drawn dark.
        drawn: HashMap<isize, bool>,
    }

    impl egui::Plugin for TitleBars {
        fn debug_name(&self) -> &'static str {
            "title_bars"
        }

        fn on_begin_pass(&mut self, _ui: &mut egui::Ui) {
            let windows = thread_windows::all();
            self.drawn.retain(|window, _| windows.contains(window));
            for window in windows {
                let handle = window as Hwnd;
                let dark = is_dark(handle);
                // A window starts out light.
                let changed = self.drawn.insert(window, dark).unwrap_or(false) != dark;
                if changed && has_title_bar(handle) {
                    redraw(handle);
                }
            }
        }
    }

    fn is_dark(window: Hwnd) -> bool {
        let mut dark = 0_i32;
        // SAFETY: the attribute is read into a local of the size given. A system that does not know
        // the attribute fails the call and leaves the local at zero.
        unsafe {
            DwmGetWindowAttribute(
                window,
                USE_IMMERSIVE_DARK_MODE,
                (&raw mut dark).cast(),
                size_of::<i32>() as u32,
            );
        }
        dark != 0
    }

    /// A tab window draws its own title bar: its client area is the whole window or, maximized,
    /// short of it by the frame alone (16 pixels at 96 DPI). A title bar adds its caption to that.
    fn has_title_bar(window: Hwnd) -> bool {
        const LEAST_HEIGHT_AT_96_DPI: u32 = 24;
        let (mut outer, mut client) = ([0; 4], [0; 4]);
        // SAFETY: each call writes one `RECT` (four `i32`s) into a local.
        let read = unsafe {
            GetWindowRect(window, &raw mut outer) != 0
                && GetClientRect(window, &raw mut client) != 0
        };
        // A system without it has no dark title bar to redraw either.
        let Some(dpi) = window_dpi(window) else {
            return false;
        };
        let taken = (outer[3] - outer[1]) - (client[3] - client[1]);
        read && taken >= (LEAST_HEIGHT_AT_96_DPI * dpi / 96) as i32
    }

    /// `GetDpiForWindow`, looked up when called: Windows has it from 10 version 1607, and an import
    /// of it keeps the whole program from starting on anything older.
    fn window_dpi(window: Hwnd) -> Option<u32> {
        type GetDpiForWindow = unsafe extern "system" fn(Hwnd) -> u32;
        let user32: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        // SAFETY: both names are NUL-terminated, and `user32` stays loaded as long as the process.
        // The address is that of `GetDpiForWindow`, so it has this signature, and calling it passes
        // no pointer.
        unsafe {
            let function = GetProcAddress(
                GetModuleHandleW(user32.as_ptr()),
                c"GetDpiForWindow".as_ptr().cast(),
            )?;
            let function: GetDpiForWindow = std::mem::transmute(function);
            Some(function(window))
        }
    }

    /// Hands the messages straight to the system's own handling, which draws the title bar: sent to
    /// the window, they would read as losing and regaining focus.
    fn redraw(window: Hwnd) {
        // SAFETY: `window` is a live window of this thread; the messages carry no pointers.
        unsafe {
            let active = GetForegroundWindow() == window;
            DefWindowProcW(window, WM_NCACTIVATE, usize::from(!active), 0);
            DefWindowProcW(window, WM_NCACTIVATE, usize::from(active), 0);
        }
    }
}

/// Keeps the macOS window buttons centred in a title bar `height` points tall (see
/// `platform::center_traffic_lights`); nothing to do elsewhere.
pub fn center_traffic_lights(height: f32) {
    platform::center_traffic_lights(f64::from(height));
}

/// Moves the pressed window with the pointer, where the platform needs more than
/// `ViewportCommand::StartDrag` to do it right (see `platform::drag_window`). `false` leaves the
/// drag to the caller.
pub fn drag_window() -> bool {
    platform::drag_window()
}

pub fn install(ctx: &egui::Context) {
    platform::install(ctx);
    #[cfg(windows)]
    title_bars::install(ctx);
}

/// Titles the menu bar again when the interface language changed. The app calls it every frame.
pub fn follow_language() {
    platform::follow_language();
}

pub fn take_commands() -> Vec<NativeCommand> {
    platform::take_commands()
}

/// While on, a terminate request becomes `NativeCommand::Quit` instead of ending the app, so
/// the app can ask about unsaved scripts first. It ends itself once the answer is in.
pub fn intercept_quit(on: bool) {
    platform::intercept_quit(on);
}

/// The mouse cursor on the whole desktop, in egui points (what `ViewportInfo::outer_rect` uses),
/// or `None` where the platform does not tell (Wayland). A tab being dragged out of
/// its window needs it: the window that follows the cursor moves under it, so a position derived
/// from window-relative pointer events would chase its own tail.
#[cfg(target_os = "macos")]
pub fn global_cursor(_pixels_per_point: f32) -> Option<egui::Pos2> {
    use std::ffi::c_void;

    #[repr(C)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreate(source: *const c_void) -> *mut c_void;
        fn CGEventGetLocation(event: *const c_void) -> CGPoint;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(object: *const c_void);
    }

    // SAFETY: `CGEventCreate(NULL)` returns a +1 event describing the current mouse state (or
    // null); `CGEventGetLocation` reads it in display points with a top-left origin, matching
    // winit's window coordinates; the event is released once.
    unsafe {
        let event = CGEventCreate(std::ptr::null());
        if event.is_null() {
            return None;
        }
        let location = CGEventGetLocation(event);
        CFRelease(event);
        Some(egui::pos2(location.x as f32, location.y as f32))
    }
}

#[cfg(windows)]
pub fn global_cursor(pixels_per_point: f32) -> Option<egui::Pos2> {
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
    }

    let mut point = Point { x: 0, y: 0 };
    // SAFETY: `point` is a valid out pointer for the call.
    let ok = unsafe { GetCursorPos(&mut point) };
    (ok != 0 && pixels_per_point > 0.0).then(|| {
        egui::pos2(
            point.x as f32 / pixels_per_point,
            point.y as f32 / pixels_per_point,
        )
    })
}

#[cfg(target_os = "linux")]
pub fn global_cursor(pixels_per_point: f32) -> Option<egui::Pos2> {
    x11_pointer(pixels_per_point).map(|(position, _)| position)
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
pub fn global_cursor(_pixels_per_point: f32) -> Option<egui::Pos2> {
    None
}

/// Whether the primary mouse button is held right now, according to the OS, or `None` where it
/// cannot say. A window hidden mid-drag loses focus and egui forgets its pressed buttons, which
/// would end the drag early.
#[cfg(target_os = "macos")]
pub fn primary_button_down() -> Option<bool> {
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceButtonState(state_id: i32, button: u32) -> bool;
    }
    const COMBINED_SESSION_STATE: i32 = 0;
    const LEFT_BUTTON: u32 = 0;
    // SAFETY: a plain query of global mouse state with documented constant arguments.
    Some(unsafe { CGEventSourceButtonState(COMBINED_SESSION_STATE, LEFT_BUTTON) })
}

#[cfg(windows)]
pub fn primary_button_down() -> Option<bool> {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetAsyncKeyState(key: i32) -> i16;
    }
    const VK_LBUTTON: i32 = 0x01;
    // SAFETY: a plain query of global key state. The top bit means "down now".
    Some(unsafe { GetAsyncKeyState(VK_LBUTTON) } < 0)
}

#[cfg(target_os = "linux")]
pub fn primary_button_down() -> Option<bool> {
    x11_pointer(1.0).map(|(_, down)| down)
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
pub fn primary_button_down() -> Option<bool> {
    None
}

/// The X server's pointer: root-relative position in egui points, and whether button 1 is down.
/// `None` in a Wayland session (a pointer query would only see XWayland's windows) or when no X
/// server answers. One connection serves every call, since a tab drag asks every frame.
#[cfg(target_os = "linux")]
fn x11_pointer(pixels_per_point: f32) -> Option<(egui::Pos2, bool)> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;
    use x11rb::rust_connection::RustConnection;

    static CONNECTION: std::sync::OnceLock<Option<(RustConnection, u32)>> =
        std::sync::OnceLock::new();
    let (connection, root) = CONNECTION
        .get_or_init(|| {
            if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|display| !display.is_empty()) {
                return None;
            }
            let (connection, screen) = x11rb::connect(None).ok()?;
            let root = connection.setup().roots.get(screen)?.root;
            Some((connection, root))
        })
        .as_ref()?;
    let reply = connection.query_pointer(*root).ok()?.reply().ok()?;
    pointer_from_x11(
        reply.root_x,
        reply.root_y,
        u16::from(reply.mask),
        pixels_per_point,
    )
}

/// X11's `Button1Mask` in a pointer query's key/button state.
#[cfg(target_os = "linux")]
const X11_BUTTON1_MASK: u16 = 1 << 8;

/// A pointer query's root position (pixels) and key/button state as egui points and a button flag.
#[cfg(target_os = "linux")]
fn pointer_from_x11(
    root_x: i16,
    root_y: i16,
    mask: u16,
    pixels_per_point: f32,
) -> Option<(egui::Pos2, bool)> {
    (pixels_per_point > 0.0).then(|| {
        (
            egui::pos2(
                f32::from(root_x) / pixels_per_point,
                f32::from(root_y) / pixels_per_point,
            ),
            mask & X11_BUTTON1_MASK != 0,
        )
    })
}

/// The picture on the system clipboard, as PNG or JPEG bytes: a copied image, or a picture file
/// copied in Finder. `None` when there is none. Image-only clipboards give the windowing layer no
/// paste event (it has no text to report), so this is read when the user asks for the picture.
#[cfg(target_os = "macos")]
pub fn clipboard_picture() -> Option<Vec<u8>> {
    picture_on(&objc2_app_kit::NSPasteboard::generalPasteboard())
}

#[cfg(not(target_os = "macos"))]
pub fn clipboard_picture() -> Option<Vec<u8>> {
    None
}

#[cfg(target_os = "macos")]
fn picture_on(board: &objc2_app_kit::NSPasteboard) -> Option<Vec<u8>> {
    use objc2_foundation::NSString;
    for kind in ["public.png", "public.jpeg"] {
        if let Some(data) = board.dataForType(&NSString::from_str(kind)) {
            return Some(data.to_vec());
        }
    }
    let url = board.stringForType(&NSString::from_str("public.file-url"))?;
    let path = file_url_path(&url.to_string())?;
    crate::service::annotation::ingest::read_file(&path).ok()
}

/// The path a `file://` URL names, with its percent escapes undone. `None` for any other URL.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn file_url_path(url: &str) -> Option<std::path::PathBuf> {
    let rest = url.strip_prefix("file://")?;
    // `file:///Users/me/a.png` has an empty host; `file://localhost/...` is the same place.
    let path = rest.strip_prefix("localhost").unwrap_or(rest);
    if !path.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut input = path.bytes();
    while let Some(byte) = input.next() {
        if byte == b'%' {
            let high = input.next()?;
            let low = input.next()?;
            let hex = |digit: u8| (digit as char).to_digit(16);
            bytes.push((hex(high)? * 16 + hex(low)?) as u8);
        } else {
            bytes.push(byte);
        }
    }
    String::from_utf8(bytes).ok().map(std::path::PathBuf::from)
}

#[cfg(test)]
mod edit_menu_tests {
    use super::*;

    #[test]
    fn the_menu_survives_its_trip_through_an_atomic() {
        for bits in 0..32u8 {
            assert_eq!(EditMenu::from_bits(bits).bits(), bits);
        }
    }
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    #[test]
    fn a_file_url_names_its_path_and_nothing_else_does() {
        assert_eq!(
            file_url_path("file:///Users/me/My%20Pictures/a%C3%A9.png"),
            Some(std::path::PathBuf::from("/Users/me/My Pictures/aé.png"))
        );
        assert_eq!(
            file_url_path("file://localhost/tmp/x.png"),
            Some(std::path::PathBuf::from("/tmp/x.png"))
        );
        assert_eq!(file_url_path("https://example.com/a.png"), None);
        assert_eq!(file_url_path("file://example.com/a.png"), None);
        assert_eq!(file_url_path("file:///bad%2"), None);
        assert_eq!(file_url_path("file:///bad%zz"), None);
    }

    /// A pasteboard of the test's own: the user's clipboard is not touched.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_picture_on_a_pasteboard_is_read_back_and_other_things_are_not() {
        use objc2_app_kit::NSPasteboard;
        use objc2_foundation::{NSData, NSString};
        let board = NSPasteboard::pasteboardWithUniqueName();
        let png = b"\x89PNG\r\n\x1a\nnot really a picture, only its signature";
        board.clearContents();
        assert!(picture_on(&board).is_none(), "an empty pasteboard has none");
        board.setString_forType(
            &NSString::from_str("just text"),
            &NSString::from_str("public.utf8-plain-text"),
        );
        assert!(picture_on(&board).is_none(), "text is not a picture");
        board.setData_forType(
            Some(&NSData::with_bytes(png)),
            &NSString::from_str("public.png"),
        );
        assert_eq!(picture_on(&board).as_deref(), Some(&png[..]));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod x11_pointer_tests {
    use super::*;

    #[test]
    fn a_pointer_query_becomes_points_and_a_button_flag() {
        assert_eq!(
            pointer_from_x11(300, -40, X11_BUTTON1_MASK | 1, 2.0),
            Some((egui::pos2(150.0, -20.0), true))
        );
        // Other buttons and modifiers are not button 1.
        assert_eq!(
            pointer_from_x11(10, 10, (1 << 9) | 1, 1.0),
            Some((egui::pos2(10.0, 10.0), false))
        );
        assert_eq!(pointer_from_x11(10, 10, 0, 0.0), None);
    }
}

#[cfg(test)]
mod screen_tests {
    use super::*;

    #[test]
    fn appkit_frames_flip_to_a_top_left_origin() {
        // The primary screen, 982 tall, with a 38 pt menu bar: visible from y = 0 up to 944.
        assert_eq!(
            top_left_frame([0.0, 0.0, 1512.0, 944.0], 982.0),
            [0.0, 38.0, 1512.0, 944.0]
        );
        // A screen above the primary is at a negative y, and one below it past the primary's.
        assert_eq!(
            top_left_frame([1512.0, 982.0, 1080.0, 1920.0], 982.0),
            [1512.0, -1920.0, 1080.0, 1920.0]
        );
        assert_eq!(
            top_left_frame([0.0, -1080.0, 1920.0, 1080.0], 982.0),
            [0.0, 982.0, 1920.0, 1080.0]
        );
    }
}

#[cfg(test)]
mod menu_title_tests {
    use super::menu_titles;
    use crate::i18n::{Locale, with_locale};

    /// Every action the menus send, as `install_menus` builds them.
    const ACTIONS: [&str; 29] = [
        "openSettings:",
        "checkForUpdates:",
        "hide:",
        "hideOtherApplications:",
        "unhideAllApplications:",
        "terminate:",
        "newWindowForTab:",
        "newScript:",
        "closeTab:",
        "saveCurrentLayout:",
        "editCut:",
        "editCopy:",
        "editPaste:",
        "goToDefinition:",
        "renameSymbol:",
        "openPineStudio:",
        "openPortfolio:",
        "toggleDoji:",
        "toggleFullScreen:",
        "importTradingView:",
        "performMiniaturize:",
        "moveTabToNewWindow:",
        "mergeAllWindows:",
        "selectNextTab:",
        "selectPreviousTab:",
        "openSetupAssistant:",
        "openDocs:",
        "openGitHub:",
        "openCoffee:",
    ];

    #[test]
    fn every_menu_action_has_an_english_title() {
        assert_eq!(
            menu_titles::item("openSettings:").as_deref(),
            Some("Settings…")
        );
        assert_eq!(
            menu_titles::item("terminate:").as_deref(),
            Some("Quit DegenView")
        );
        assert_eq!(
            menu_titles::item("hide:").as_deref(),
            Some("Hide DegenView")
        );
        for action in ACTIONS {
            let title = menu_titles::item(action).unwrap_or_default();
            assert!(!title.is_empty(), "{action} has no title");
        }
        assert_eq!(menu_titles::full_screen(false), "Enter Full Screen");
        assert_eq!(menu_titles::full_screen(true), "Exit Full Screen");
        assert_eq!(menu_titles::item("noSuchAction:"), None);
        for tag in [
            menu_titles::FILE,
            menu_titles::EDIT,
            menu_titles::VIEW,
            menu_titles::WINDOW,
            menu_titles::HELP,
        ] {
            assert!(menu_titles::menu(tag).is_some());
        }
    }

    #[test]
    fn every_title_goes_through_the_language_in_use() {
        with_locale(Locale::PSEUDO, || {
            for action in ACTIONS {
                let title = menu_titles::item(action).unwrap_or_default();
                assert!(
                    title.starts_with('[') && title.ends_with(']'),
                    "{action}: {title}"
                );
            }
            assert!(
                menu_titles::menu(menu_titles::FILE)
                    .unwrap()
                    .starts_with('[')
            );
            assert!(menu_titles::services().starts_with('['));
            assert!(menu_titles::full_screen(true).starts_with('['));
        });
    }

    #[test]
    fn the_product_name_is_a_value_and_stays_unchanged() {
        with_locale(Locale::PSEUDO, || {
            let title = menu_titles::item("terminate:").unwrap_or_default();
            assert!(title.contains("DegenView"), "{title}");
        });
    }
}
