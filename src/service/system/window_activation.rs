//! A click on a Windows notification starts the program again (its URL protocol is all that still
//! works once the sender has quit). This finds the window of the program already running and brings
//! it forward, so the click opens no second copy.

use crate::service::alert::macos_notifications::FROM_NOTIFICATION;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic,
    IsWindowVisible, SW_RESTORE, SetForegroundWindow, ShowWindow,
};

/// Whether this start came from a notification and a running copy took it. With none running the
/// start goes on as any other.
pub fn answered_by_running_app() -> bool {
    if !std::env::args().any(|argument| argument == FROM_NOTIFICATION) {
        return false;
    }
    let Some(window) = running_window() else {
        return false;
    };
    // SAFETY: a window handle may be passed to these even after its window is gone.
    unsafe {
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
    true
}

struct Search {
    program: PathBuf,
    found: Option<HWND>,
}

/// The front-most main window of another process running this program.
fn running_window() -> Option<HWND> {
    let mut search = Search {
        program: std::env::current_exe().ok()?,
        found: None,
    };
    // SAFETY: `visit` gets the pointer back only during this call, while `search` lives.
    unsafe { EnumWindows(Some(visit), (&raw mut search) as LPARAM) };
    search.found
}

/// Returns 0 to end the enumeration, which goes from the front window back.
unsafe extern "system" fn visit(window: HWND, search: LPARAM) -> i32 {
    // SAFETY: the pointer `running_window` passed, which nothing else uses meanwhile.
    let search = unsafe { &mut *(search as *mut Search) };
    let mut process = 0;
    // SAFETY: the handle is the one being enumerated and `process` outlives the call.
    let is_main = unsafe {
        GetWindowThreadProcessId(window, &mut process);
        IsWindowVisible(window) != 0
            && GetWindow(window, GW_OWNER).is_null()
            && GetWindowTextLengthW(window) > 0
    };
    if is_main
        && process != std::process::id()
        && program_of(process).is_some_and(|program| same_file(&program, &search.program))
    {
        search.found = Some(window);
        return 0;
    }
    1
}

fn program_of(process: u32) -> Option<PathBuf> {
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: the handle is checked before use and closed once; `length` is the buffer's size.
    let read = unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process);
        if handle.is_null() {
            return None;
        }
        let read = QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut length);
        CloseHandle(handle);
        read
    };
    (read != 0).then(|| PathBuf::from(String::from_utf16_lossy(&buffer[..length as usize])))
}

/// Windows paths differ only in letter case for the same file.
fn same_file(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
}
