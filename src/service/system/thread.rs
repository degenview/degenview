//! The calling thread's scheduling: background work that takes every core lowers its own
//! priority, so the app's window and input threads are served first.

/// Puts the calling thread below normal priority for the rest of its life. Windows only: there
/// the window's thread competes with every busy thread at normal priority, and a job on all cores
/// makes it stutter. Elsewhere it does nothing. A failure is ignored: the work runs either way.
pub fn lower_priority() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        // SAFETY: `GetCurrentThread` returns a pseudo-handle to this thread that needs no closing
        // and is valid for the call.
        unsafe {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use windows_sys::Win32::System::Threading::{
        GetCurrentThread, GetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
    };

    #[test]
    fn a_lowered_thread_runs_below_normal() {
        let priority = std::thread::spawn(|| {
            super::lower_priority();
            // SAFETY: as in `lower_priority`.
            unsafe { GetThreadPriority(GetCurrentThread()) }
        })
        .join()
        .unwrap();
        assert_eq!(priority, THREAD_PRIORITY_BELOW_NORMAL);
    }
}
