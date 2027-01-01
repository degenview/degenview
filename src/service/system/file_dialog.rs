//! Open and save panels: `osascript` on macOS (no extra crate, and the system's own panels), and
//! `rfd` elsewhere: the common dialogs on Windows, and on Linux the XDG file chooser portal, which
//! inside a Flatpak is the only way to reach a file outside the sandbox. Every call blocks until
//! the user answers, so run them on a worker thread. A cancelled panel is `None`, not an error.

use crate::i18n::tr;
use std::path::PathBuf;
#[cfg(not(any(target_os = "linux", windows)))]
use std::process::Command;

/// Why no file was chosen, read or written, in words for the person who asked for it.
#[derive(Debug, thiserror::Error)]
pub enum FileDialogError {
    /// `osascript` could not be started.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[error("{}", tr!("Could not open the file dialog: {error}", error = error))]
    Open {
        #[source]
        error: std::io::Error,
    },
    /// The panel ended with something other than a choice or a cancel.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[error("{}", tr!("The file dialog failed: {message}", message = message))]
    Failed {
        /// What `osascript` said.
        message: String,
    },
    #[error("{}", tr!("Could not read {path}: {error}", path = path.display(), error = error))]
    Read {
        path: PathBuf,
        #[source]
        error: std::io::Error,
    },
    #[error("{}", tr!(
        "{path} is {size} KB, which is too large to be what was asked for (the limit is {limit} KB).",
        path = path.display(),
        size = bytes / 1024,
        limit = limit / 1024
    ))]
    TooLarge {
        path: PathBuf,
        bytes: u64,
        limit: usize,
    },
    #[error("{}", tr!("Could not write {path}: {error}", path = path.display(), error = error))]
    Write {
        path: PathBuf,
        #[source]
        error: std::io::Error,
    },
}

#[cfg(any(not(any(target_os = "linux", windows)), test))]
/// A string as an AppleScript literal.
pub fn applescript_string(text: &str) -> String {
    let mut quoted = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' | '\r' => quoted.push(' '),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(any(not(any(target_os = "linux", windows)), test))]
/// "choose file" restricted to uniform type identifiers; any file where none are given.
pub fn open_script(prompt: &str, type_identifiers: &[&str]) -> String {
    let types: Vec<String> = type_identifiers
        .iter()
        .map(|identifier| applescript_string(identifier))
        .collect();
    let of_type = if types.is_empty() {
        String::new()
    } else {
        format!(" of type {{{}}}", types.join(", "))
    };
    format!(
        "POSIX path of (choose file with prompt {}{of_type})",
        applescript_string(prompt)
    )
}

#[cfg(any(not(any(target_os = "linux", windows)), test))]
/// "choose file name": the user types where to save and what to call it.
pub fn save_script(prompt: &str, default_name: &str) -> String {
    format!(
        "POSIX path of (choose file name with prompt {} default name {})",
        applescript_string(prompt),
        applescript_string(default_name)
    )
}

#[cfg(any(not(any(target_os = "linux", windows)), test))]
/// "choose folder": the user picks where a set of files goes.
pub fn folder_script(prompt: &str) -> String {
    format!(
        "POSIX path of (choose folder with prompt {})",
        applescript_string(prompt)
    )
}

#[cfg(any(not(any(target_os = "linux", windows)), test))]
/// What the script printed, as a path; empty output (a cancel) is None.
pub fn parse_path(output: &str) -> Option<PathBuf> {
    let trimmed = output.trim_end_matches(['\n', '\r']);
    (!trimmed.is_empty()).then(|| PathBuf::from(trimmed))
}

/// File name extensions the `rfd` open panels offer, without the dot. The AppleScript panels ask
/// for the matching uniform type identifiers instead.
#[cfg(any(target_os = "linux", windows, test))]
const CSV_EXTENSIONS: [&str; 3] = ["csv", "txt", "text"];
#[cfg(any(target_os = "linux", windows, test))]
const IMAGE_EXTENSIONS: [&str; 3] = ["png", "jpg", "jpeg"];
#[cfg(any(target_os = "linux", windows, test))]
const JSON_EXTENSIONS: [&str; 1] = ["json"];
/// What a data source reads. Both kinds of panel take extensions: several of these have no uniform
/// type identifier of their own.
const DATA_EXTENSIONS: [&str; 7] = ["csv", "tsv", "txt", "json", "ndjson", "jsonl", "parquet"];

#[cfg(any(target_os = "linux", windows))]
mod panel {
    use std::path::PathBuf;

    /// `rfd` reports a cancelled dialog and one that could not open (no portal, no `zenity`) the
    /// same way, as `None`; both read as "the user chose nothing".
    pub fn open(title: &str, filter: &str, extensions: &[&str]) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title(title)
            .add_filter(filter, extensions)
            .pick_file()
    }

    pub fn any(title: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title(title).pick_file()
    }

    pub fn folder(title: &str) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title(title).pick_folder()
    }

    pub fn save(title: &str, default_name: &str) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .set_title(title)
            .set_file_name(default_name)
            .save_file()
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn run(script: &str) -> Result<Option<PathBuf>, FileDialogError> {
    let output = Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|error| FileDialogError::Open { error })?;
    if output.status.success() {
        return Ok(parse_path(&String::from_utf8_lossy(&output.stdout)));
    }
    let message = String::from_utf8_lossy(&output.stderr);
    // -128 is "User canceled".
    if message.contains("-128") {
        Ok(None)
    } else {
        Err(FileDialogError::Failed {
            message: message.trim().to_owned(),
        })
    }
}

/// Asks for a CSV or text file to read.
pub fn choose_csv(prompt: &str) -> Result<Option<PathBuf>, FileDialogError> {
    #[cfg(any(target_os = "linux", windows))]
    {
        Ok(panel::open(prompt, "CSV or text", &CSV_EXTENSIONS))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        run(&open_script(
            prompt,
            &["public.comma-separated-values-text", "public.plain-text"],
        ))
    }
}

/// Asks for a file of data to read.
pub fn choose_data(prompt: &str) -> Result<Option<PathBuf>, FileDialogError> {
    #[cfg(any(target_os = "linux", windows))]
    {
        Ok(panel::open(prompt, "Data", &DATA_EXTENSIONS))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        run(&open_script(prompt, &DATA_EXTENSIONS))
    }
}

/// Asks for a database file, which may be named anything.
pub fn choose_database(prompt: &str) -> Result<Option<PathBuf>, FileDialogError> {
    #[cfg(any(target_os = "linux", windows))]
    {
        Ok(panel::any(prompt))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        run(&open_script(prompt, &[]))
    }
}

/// Asks for a JSON file to read.
pub fn choose_json(prompt: &str) -> Result<Option<PathBuf>, FileDialogError> {
    #[cfg(any(target_os = "linux", windows))]
    {
        Ok(panel::open(prompt, "JSON", &JSON_EXTENSIONS))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        run(&open_script(prompt, &["public.json"]))
    }
}

/// Asks for any one file: the user attaches it to a message and it is read only if it is text.
pub fn choose_any(prompt: &str) -> Result<Option<PathBuf>, FileDialogError> {
    #[cfg(any(target_os = "linux", windows))]
    {
        Ok(panel::any(prompt))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        run(&open_script(prompt, &[]))
    }
}

/// Asks for a PNG or JPEG picture to read.
pub fn choose_image(prompt: &str) -> Result<Option<PathBuf>, FileDialogError> {
    #[cfg(any(target_os = "linux", windows))]
    {
        Ok(panel::open(prompt, "Pictures", &IMAGE_EXTENSIONS))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        run(&open_script(prompt, &["public.png", "public.jpeg"]))
    }
}

/// Asks where to save a file.
pub fn choose_save_path(
    prompt: &str,
    default_name: &str,
) -> Result<Option<PathBuf>, FileDialogError> {
    #[cfg(any(target_os = "linux", windows))]
    {
        Ok(panel::save(prompt, default_name))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        run(&save_script(prompt, default_name))
    }
}

/// Asks for a folder to write several files into.
pub fn choose_folder(prompt: &str) -> Result<Option<PathBuf>, FileDialogError> {
    #[cfg(any(target_os = "linux", windows))]
    {
        Ok(panel::folder(prompt))
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        run(&folder_script(prompt))
    }
}

/// Reads a chosen file as UTF-8 text.
pub fn read_text(path: &std::path::Path) -> Result<String, FileDialogError> {
    std::fs::read_to_string(path).map_err(|error| FileDialogError::Read {
        path: path.to_path_buf(),
        error,
    })
}

/// Reads a chosen file as UTF-8 text, refusing one longer than `limit` bytes without reading it.
pub fn read_text_up_to(path: &std::path::Path, limit: usize) -> Result<String, FileDialogError> {
    let length = std::fs::metadata(path)
        .map_err(|error| FileDialogError::Read {
            path: path.to_path_buf(),
            error,
        })?
        .len();
    if length > limit as u64 {
        return Err(FileDialogError::TooLarge {
            path: path.to_path_buf(),
            bytes: length,
            limit,
        });
    }
    read_text(path)
}

/// Writes `text` to `path`.
pub fn write_text(path: &std::path::Path, text: &str) -> Result<(), FileDialogError> {
    std::fs::write(path, text).map_err(|error| FileDialogError::Write {
        path: path.to_path_buf(),
        error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_are_quoted_for_applescript() {
        assert_eq!(applescript_string("Import"), "\"Import\"");
        assert_eq!(applescript_string("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(applescript_string("a\\b"), "\"a\\\\b\"");
        assert_eq!(applescript_string("two\nlines"), "\"two lines\"");
    }

    #[test]
    fn the_folder_panel_asks_for_a_folder() {
        assert_eq!(
            folder_script("Export"),
            "POSIX path of (choose folder with prompt \"Export\")"
        );
    }

    #[test]
    fn the_picture_panel_asks_for_png_and_jpeg_only() {
        let script = open_script("Choose a picture", &["public.png", "public.jpeg"]);
        assert!(script.contains("\"public.png\", \"public.jpeg\""));
        assert!(!script.contains("text"));
    }

    #[test]
    fn the_scripts_ask_for_the_right_panels() {
        assert_eq!(
            open_script("Choose a CSV", &["public.plain-text"]),
            "POSIX path of (choose file with prompt \"Choose a CSV\" of type {\"public.plain-text\"})"
        );
        assert_eq!(
            save_script("Export", "degenview-portfolio-transactions.csv"),
            "POSIX path of (choose file name with prompt \"Export\" default name \"degenview-portfolio-transactions.csv\")"
        );
    }

    #[test]
    fn the_extension_filters_are_bare_lowercase_names() {
        for extension in CSV_EXTENSIONS.iter().chain(&IMAGE_EXTENSIONS) {
            assert!(!extension.starts_with('.') && !extension.starts_with('*'));
            assert_eq!(*extension, extension.to_lowercase());
        }
        assert!(CSV_EXTENSIONS.contains(&"csv"));
        assert!(IMAGE_EXTENSIONS.contains(&"png") && IMAGE_EXTENSIONS.contains(&"jpg"));
    }

    #[test]
    fn paths_come_back_without_the_trailing_newline() {
        assert_eq!(
            parse_path("/Users/me/a b.csv\n"),
            Some(PathBuf::from("/Users/me/a b.csv"))
        );
        assert_eq!(parse_path("\n"), None);
        assert_eq!(parse_path(""), None);
    }

    #[test]
    fn a_file_over_the_limit_is_refused_unread() {
        let path =
            std::env::temp_dir().join(format!("degenview-limit-{}.json", std::process::id()));
        write_text(&path, &"x".repeat(2048)).unwrap();
        assert!(read_text_up_to(&path, 4096).is_ok());
        assert_eq!(
            read_text_up_to(&path, 1024).unwrap_err().to_string(),
            format!(
                "{} is 2 KB, which is too large to be what was asked for (the limit is 1 KB).",
                path.display()
            )
        );
        let _ = std::fs::remove_file(&path);
        let system = std::fs::metadata(&path).unwrap_err();
        assert_eq!(
            read_text_up_to(&path, 4096).unwrap_err().to_string(),
            format!("Could not read {}: {system}", path.display())
        );
    }

    #[test]
    fn the_json_panel_asks_for_json_only() {
        assert!(open_script("Import", &["public.json"]).contains("{\"public.json\"}"));
        assert_eq!(JSON_EXTENSIONS, ["json"]);
    }

    #[test]
    fn text_round_trips_through_a_file() {
        let path =
            std::env::temp_dir().join(format!("degenview-dialog-{}.csv", std::process::id()));
        write_text(&path, "a,b\n1,2\n").unwrap();
        assert_eq!(read_text(&path).unwrap(), "a,b\n1,2\n");
        let _ = std::fs::remove_file(&path);
        let system = std::fs::read(&path).unwrap_err();
        assert_eq!(
            read_text(&path).unwrap_err().to_string(),
            format!("Could not read {}: {system}", path.display())
        );
        let nowhere = path.join("below.csv");
        let system = std::fs::write(&nowhere, "x").unwrap_err();
        assert_eq!(
            write_text(&nowhere, "x").unwrap_err().to_string(),
            format!("Could not write {}: {system}", nowhere.display())
        );
    }

    /// `osascript` reports on stderr: a script it cannot run is an error in its own words, and
    /// "User canceled" (-128) is no error at all.
    #[cfg(target_os = "macos")]
    #[test]
    fn what_osascript_refuses_is_reported_and_a_cancel_is_not() {
        assert_eq!(run("error number -128").unwrap(), None);
        let error = run("error \"no panel\" number 7").unwrap_err().to_string();
        assert!(
            error.starts_with("The file dialog failed: ") && error.ends_with("no panel (7)"),
            "{error}"
        );
    }
}
