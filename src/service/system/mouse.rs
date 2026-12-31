//! How big a browser takes one line of the mouse wheel to be, which depends on the system and, on
//! Windows, on two settings the windowing library does not apply.

/// The browser pixels of one line, as a wheel event that counts in lines reports it. On macOS a
/// slow notch is a tenth of a line and arrives as 4 pixels. On Linux a notch is one line, past
/// the 100 pixels at which a zoom step is already full. On Windows a notch is one line too, and
/// the "lines to scroll at a time" setting says how far it goes.
pub fn wheel_line_pixels() -> f32 {
    #[cfg(target_os = "macos")]
    {
        40.0
    }
    #[cfg(windows)]
    {
        windows_line_pixels(platform::wheel_scroll_lines())
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        100.0
    }
}

/// The same for a sideways wheel or touchpad swipe. Windows has a setting of its own for it, the
/// "characters to scroll at a time", which Chromium reads in place of the lines.
pub fn wheel_char_pixels() -> f32 {
    #[cfg(windows)]
    {
        windows_line_pixels(platform::wheel_scroll_chars())
    }
    #[cfg(not(windows))]
    {
        wheel_line_pixels()
    }
}

/// Chromium on Windows, measured: 100 pixels for the default three lines, in proportion for other
/// settings (none for 0), and one page, 120 pixels, for "one screen at a time".
#[cfg(any(windows, test))]
fn windows_line_pixels(lines: u32) -> f32 {
    if lines == u32::MAX {
        120.0
    } else {
        lines as f32 * 100.0 / 3.0
    }
}

#[cfg(windows)]
mod platform {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETWHEELSCROLLCHARS, SPI_GETWHEELSCROLLLINES, SystemParametersInfoW,
    };

    /// The setting now, so a change takes effect without a restart. The default if it cannot be
    /// read.
    pub fn wheel_scroll_lines() -> u32 {
        setting(SPI_GETWHEELSCROLLLINES)
    }

    pub fn wheel_scroll_chars() -> u32 {
        setting(SPI_GETWHEELSCROLLCHARS)
    }

    fn setting(action: u32) -> u32 {
        let mut value = 3u32;
        // SAFETY: for both actions the pointer is to a UINT the call writes, which `value` is.
        let read = unsafe { SystemParametersInfoW(action, 0, (&raw mut value).cast(), 0) };
        if read == 0 { 3 } else { value }
    }
}

#[cfg(test)]
mod tests {
    use super::windows_line_pixels;

    /// What Edge reported for a notch at each setting.
    #[test]
    fn a_windows_notch_follows_the_lines_setting() {
        for (lines, pixels) in [
            (0, 0.0),
            (1, 33.333),
            (3, 100.0),
            (6, 200.0),
            (100, 3333.333),
            (u32::MAX, 120.0),
        ] {
            let got = windows_line_pixels(lines);
            assert!((got - pixels).abs() < 0.01, "{lines}: {got}");
        }
    }
}
