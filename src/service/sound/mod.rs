//! Short system sounds for events the user should hear, played through what the platform already
//! has: no audio crate, no output stream held open.
//!
//! [`SystemSounder::play`] and [`SystemSounder::play_alert`] return at once; the sound is started
//! off the calling thread (or asynchronously by the system), so a frame never waits on an audio
//! device. Alert sounds go through one player thread ([`queue`]) and never overlap. A platform with no way to play one, or a sound that fails to start, is silent: a missing
//! chime is never an error the user has to read.

mod queue;

use crate::model::alert::{AlertSound, AlertSoundChoice};
use std::sync::OnceLock;

/// The WAV each choice plays. See `assets/sounds/README.md` for where they come from.
///
/// Only where a sound can be started: the platform modules of macOS, Windows and Linux read
/// them, and the silent one every other target (Android included) has does not, so without
/// the `cfg` they are dead code there — and a warning fails the Android build.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
const CHIME_WAV: &[u8] = include_bytes!("../../../assets/sounds/chime.wav");
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
const BELL_WAV: &[u8] = include_bytes!("../../../assets/sounds/bell.wav");
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
const TICK_WAV: &[u8] = include_bytes!("../../../assets/sounds/tick.wav");

/// How long one alert repeat waits after the player finishes before the next starts.
#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
const REPEAT_GAP: std::time::Duration = std::time::Duration::from_millis(180);

#[cfg(any(target_os = "macos", windows, target_os = "linux"))]
fn alert_sound_bytes(sound: AlertSound) -> &'static [u8] {
    match sound {
        AlertSound::Chime => CHIME_WAV,
        AlertSound::Bell => BELL_WAV,
        AlertSound::Tick => TICK_WAV,
    }
}

/// What happened, which decides the sound.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sound {
    /// A paper order was filled.
    OrderFilled,
}

/// Plays sounds. A trait so the code deciding when to play can be tested without an audio device.
pub trait Sounder: Send + Sync {
    fn play(&self, sound: Sound);

    /// Plays a price alert's chosen sound `repeat.count()` times, one after another. An alert
    /// with sound off never gets here.
    fn play_alert(&self, choice: AlertSoundChoice);
}

/// The platform's own sound facility.
pub struct SystemSounder;

impl Sounder for SystemSounder {
    fn play(&self, sound: Sound) {
        platform::play(sound);
    }

    fn play_alert(&self, choice: AlertSoundChoice) {
        alert_queue().enqueue(queue::Request {
            sound: choice.sound,
            count: choice.repeat.count(),
        });
    }
}

/// The one line the alert sounds wait in, started by the first of them.
fn alert_queue() -> &'static queue::Queue {
    static QUEUE: OnceLock<queue::Queue> = OnceLock::new();
    QUEUE.get_or_init(|| {
        queue::Queue::start(|request| platform::play_alert(request.sound, request.count))
    })
}

/// A temporary copy of a WAV for the players that take a path (`afplay`, `pw-play`, `paplay`,
/// `aplay`). Removed when dropped, after the player has read it.
#[cfg(any(target_os = "macos", target_os = "linux"))]
struct TempWav(std::path::PathBuf);

#[cfg(any(target_os = "macos", target_os = "linux"))]
impl TempWav {
    /// How many names to try before giving up: a file already at one means another process's copy
    /// is there, so the next name is used instead of writing over it.
    const ATTEMPTS: u32 = 64;

    fn write(bytes: &[u8]) -> Option<Self> {
        use std::io::Write;
        use std::sync::atomic::{AtomicU64, Ordering};
        static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
        for _ in 0..Self::ATTEMPTS {
            let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("degenview-alert-{}-{seq}.wav", std::process::id()));
            // Created, never opened over: `create_new` fails on an existing name, so a file (or a
            // symbolic link) left at the path by someone else is never written through.
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    file.write_all(bytes).ok()?;
                    return Some(Self(path));
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return None,
            }
        }
        None
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
impl Drop for TempWav {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use super::Sound;
    use objc2_foundation::ns_string;

    fn name(sound: Sound) -> &'static objc2_foundation::NSString {
        match sound {
            Sound::OrderFilled => ns_string!("Glass"),
        }
    }

    pub fn play(sound: Sound) {
        // `NSSound` keeps a named sound cached; playing starts it and returns.
        std::thread::spawn(move || {
            if let Some(sound) = objc2_app_kit::NSSound::soundNamed(name(sound)) {
                // A sound still playing from the last fill restarts rather than being ignored.
                sound.stop();
                sound.play();
            }
        });
    }

    /// Plays `count` repeats and returns when the last ends: it runs on the alert sounds' own
    /// thread (`queue`), so waiting here holds up only the next alert sound.
    pub fn play_alert(sound: super::AlertSound, count: u8) {
        let Some(temp) = super::TempWav::write(super::alert_sound_bytes(sound)) else {
            return;
        };
        // `afplay` decodes any WAV and is on every Mac; nothing has to be installed.
        for i in 0..count {
            if let Ok(mut child) = std::process::Command::new("afplay").arg(&temp.0).spawn() {
                let _ = child.wait();
            }
            if i + 1 < count {
                std::thread::sleep(super::REPEAT_GAP);
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::Sound;

    /// A name from the user's Sound control panel, so it follows their scheme.
    fn alias(sound: Sound) -> &'static str {
        match sound {
            Sound::OrderFilled => "SystemNotification",
        }
    }

    pub fn play(sound: Sound) {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
        let alias: Vec<u16> = alias(sound).encode_utf16().chain(Some(0)).collect();
        // SAFETY: `alias` is a NUL-terminated UTF-16 string that outlives the call (SND_ASYNC
        // copies an alias before returning); no module handle is needed for an alias.
        unsafe {
            PlaySoundW(
                alias.as_ptr(),
                std::ptr::null_mut(),
                SND_ALIAS | SND_ASYNC | SND_NODEFAULT,
            );
        }
    }

    /// Plays `count` repeats and returns when the last ends: it runs on the alert sounds' own
    /// thread (`queue`), so the frame never waits and two alert sounds never stop each other.
    pub fn play_alert(sound: super::AlertSound, count: u8) {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_MEMORY, SND_NODEFAULT, SND_SYNC};
        let bytes = super::alert_sound_bytes(sound);
        for i in 0..count {
            // SAFETY: `bytes` is `'static` WAV data in memory and outlives the synchronous call.
            unsafe {
                PlaySoundW(
                    bytes.as_ptr().cast(),
                    std::ptr::null_mut(),
                    SND_MEMORY | SND_SYNC | SND_NODEFAULT,
                );
            }
            if i + 1 < count {
                std::thread::sleep(super::REPEAT_GAP);
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::Sound;
    use std::path::Path;
    use std::process::{Command, Stdio};

    /// An id from the freedesktop sound theme.
    fn theme_id(sound: Sound) -> &'static str {
        match sound {
            Sound::OrderFilled => "message",
        }
    }

    /// Asks `canberra-gtk-play` (present on most desktops) and stays silent where it is not, as in
    /// a Flatpak sandbox without it.
    pub fn play(sound: Sound) {
        std::thread::spawn(move || {
            let child = Command::new("canberra-gtk-play")
                .args(["-i", theme_id(sound)])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            if let Ok(mut child) = child {
                // Reaped here so the finished player does not linger as a zombie.
                let _ = child.wait();
            }
        });
    }

    pub(super) fn run_player(program: &str, args: &[&str], path: &Path) -> bool {
        let Ok(mut child) = Command::new(program)
            .args(args)
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        // Started is not played: a player installed in a sandbox that cannot reach the sound
        // server exits with a failure, and the next player has to get its turn.
        child.wait().is_ok_and(|status| status.success())
    }

    /// PipeWire's, PulseAudio's and ALSA's players, tried in that order.
    const PLAYERS: [(&str, &[&str]); 3] = [
        ("pw-play", &["--volume", "1.0"]),
        ("paplay", &["--volume=65536"]),
        ("aplay", &["-q"]),
    ];

    /// The first player that actually plays `path`, found once per alert so a repeat does not try
    /// the players again.
    fn working_player(path: &Path) -> Option<&'static (&'static str, &'static [&'static str])> {
        PLAYERS
            .iter()
            .find(|(program, args)| run_player(program, args, path))
    }

    /// The sound, with a desktop that may have none of the players or one that cannot reach the
    /// sound server: the alert then stays silent, like the fill sound above.
    ///
    /// Plays `count` repeats and returns when the last ends: it runs on the alert sounds' own
    /// thread (`queue`), so waiting here holds up only the next alert sound.
    pub fn play_alert(sound: super::AlertSound, count: u8) {
        let Some(temp) = super::TempWav::write(super::alert_sound_bytes(sound)) else {
            return;
        };
        // Finding the player plays the first repeat, so the rest follow from the one that worked.
        let Some((program, args)) = working_player(&temp.0) else {
            return;
        };
        for _ in 1..count {
            std::thread::sleep(super::REPEAT_GAP);
            let _ = run_player(program, args, &temp.0);
        }
    }
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
mod platform {
    use super::Sound;

    pub fn play(_: Sound) {}

    pub fn play_alert(_: super::AlertSound, _: u8) {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::alert::AlertSoundRepeat;

    /// The unsigned little-endian field a RIFF header keeps at `at`.
    #[cfg(any(target_os = "macos", windows, target_os = "linux"))]
    fn le(bytes: &[u8], at: usize, width: usize) -> u32 {
        bytes[at..at + width]
            .iter()
            .enumerate()
            .fold(0, |value, (index, byte)| {
                value | u32::from(*byte) << (8 * index)
            })
    }

    #[cfg(any(target_os = "macos", windows, target_os = "linux"))]
    #[test]
    fn the_alert_sounds_are_mono_16_bit_wav_at_22_khz() {
        for sound in AlertSound::ALL {
            let bytes = alert_sound_bytes(sound);
            assert!(bytes.len() > 44, "{sound:?} wav has no samples");
            assert_eq!(&bytes[..4], b"RIFF", "{sound:?} misses the RIFF header");
            assert_eq!(&bytes[8..12], b"WAVE", "{sound:?} misses the WAVE header");
            assert_eq!(le(bytes, 20, 2), 1, "{sound:?} is not PCM");
            assert_eq!(le(bytes, 22, 2), 1, "{sound:?} is not mono");
            assert_eq!(le(bytes, 24, 4), 22_050, "{sound:?} is not 22 050 Hz");
            assert_eq!(le(bytes, 32, 2), 2, "{sound:?} has the wrong block align");
            assert_eq!(le(bytes, 34, 2), 16, "{sound:?} is not 16-bit");
            assert_eq!(&bytes[36..40], b"data", "{sound:?} has no data chunk");
            let data = le(bytes, 40, 4) as usize;
            assert_eq!(
                data + 44,
                bytes.len(),
                "{sound:?} data chunk does not hold the file"
            );
            assert!(data > 0, "{sound:?} is silent");
        }
    }

    /// Started is not played: a player that exits with a failure leaves the next one its turn.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_failing_player_is_not_a_success() {
        let path = std::path::Path::new("/dev/null");
        assert!(!platform::run_player("sh", &["-c", "exit 1"], path));
        assert!(platform::run_player("sh", &["-c", "exit 0"], path));
        assert!(!platform::run_player("degenview-no-such-player", &[], path));
    }

    #[test]
    fn a_repeat_choice_asks_for_that_many_plays() {
        assert_eq!(AlertSoundRepeat::Once.count(), 1);
        assert_eq!(AlertSoundRepeat::Twice.count(), 2);
        assert_eq!(AlertSoundRepeat::ThreeTimes.count(), 3);
        assert_eq!(AlertSoundRepeat::FiveTimes.count(), 5);
    }
}
