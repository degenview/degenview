//! A program for tests to start in place of a real one, whose behaviour the test writes as a shell
//! script.
//!
//! A test must not start a file it has just written. Tests run side by side, and a process another
//! test starts at that moment holds a copy of every file open in this one until it runs its own
//! program. Linux refuses to start a file that anyone holds open for writing ("Text file busy"). So
//! the program is a file of the repository, which nobody writes, and it only reads the script.

use std::path::{Path, PathBuf};

/// Writes `script` into `dir` and returns the program that runs it, which must be started with `dir`
/// as its working directory. The script sees the program's arguments, input and environment.
pub fn running(script: &str, dir: &Path) -> PathBuf {
    std::fs::write(dir.join("test-script.sh"), script).unwrap();
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src/service/test_program/run-script.sh")
}

/// What another test's new process does for a moment, made to last: the script is still open for
/// writing when the program starts.
#[test]
fn it_starts_while_its_script_is_open_for_writing() {
    let dir = std::env::temp_dir().join(format!("test-program-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let program = running("printf '%s' \"$1\"\n", &dir);
    let writing = std::fs::File::options()
        .append(true)
        .open(dir.join("test-script.sh"))
        .unwrap();
    let output = std::process::Command::new(program)
        .arg("an argument")
        .current_dir(&dir)
        .output()
        .unwrap();
    drop(writing);
    assert_eq!(output.stdout, b"an argument");
    let _ = std::fs::remove_dir_all(dir);
}
