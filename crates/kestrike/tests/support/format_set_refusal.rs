//! What the refusal of a word behind `format-set` owes where its line cannot be written, for the case of each
//! program beside the inspector that has the word. A test target includes this file by path, beside
//! `format_set_word.rs` at its crate root, and gives [`ends_2_where_standard_error_takes_no_byte`] the program
//! it built.

use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use crate::format_set_word::{run_limited, working_directory};

/// Starts `program` with the word `format-set` and a second `format-set` behind it, which each program that
/// has the word refuses, on a standard error that cannot take the refusal's line, and holds each run to exit
/// status 2 with nothing on standard output: on a device that takes no byte, where a writer that panics on a
/// failed write ends 101, and on a regular file under a file size limit of zero, where a program that keeps
/// the limit's signal at its default action ends by the signal, with no status. Each limited child sets the
/// limit and that action itself, with the signal unblocked ([`run_limited`]), so what a test runner hands
/// down decides neither run. The premise shows that a shell started the same way, which keeps the default
/// action, ends by the signal at its write to the same file. The file has no name, in a directory of the
/// helper's own ([`working_directory`]) in which every child starts; it stays empty, and the helper removes
/// that directory alone, which fails where a run left an entry in it.
pub fn ends_2_where_standard_error_takes_no_byte(program: &Path) {
    let dir = working_directory();
    let full = OpenOptions::new().write(true).open("/dev/full").unwrap();
    let nameless: File = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .open(&dir)
        .unwrap();
    let at_the_limit = |command: &mut Command| -> Output {
        run_limited(command.stderr(nameless.try_clone().unwrap()), &dir, 0)
    };
    let premise = at_the_limit(Command::new("/bin/sh").args(["-c", "echo line >&2"]));
    assert_eq!(
        premise.status.signal(),
        Some(libc::SIGXFSZ),
        "premise: a write at the limit ends a process by the limit's signal: {premise:?}"
    );
    let refusal = ["format-set", "format-set"];
    let on_a_full_device = Command::new(program)
        .env_clear()
        .current_dir(&dir)
        .args(refusal)
        .stdin(Stdio::null())
        .stderr(full)
        .output()
        .unwrap();
    let limited = at_the_limit(Command::new(program).args(refusal));
    for (output, stream) in [
        (on_a_full_device, "a device that takes no byte"),
        (limited, "a file at the file size limit"),
    ] {
        assert_eq!(
            output.status.code(),
            Some(2),
            "{program:?}, standard error on {stream}: {output:?}"
        );
        assert_eq!(output.stdout, b"", "{program:?}, {stream}");
    }
    assert_eq!(
        nameless.metadata().unwrap().len(),
        0,
        "{program:?}: the file at the limit took no byte"
    );
    fs::remove_dir(&dir).unwrap();
}
