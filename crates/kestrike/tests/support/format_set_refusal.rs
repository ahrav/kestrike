//! What the refusal of a word behind `format-set` owes where its line cannot be written, for the case of each
//! program beside the inspector that has the word. A test target includes this file by path and gives
//! [`ends_2_where_standard_error_takes_no_byte`] the program it built.

use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};

/// Starts `program` with the word `format-set` and a second `format-set` behind it, which each program that
/// has the word refuses, on a standard error that cannot take the refusal's line, and holds each run to exit
/// status 2 with nothing on standard output: on a device that takes no byte, where a writer that panics on a
/// failed write ends 101, and on a regular file at the process's file size limit, where a program that keeps
/// the limit's signal at its default disposition ends by the signal, with no status. A shell sets that limit
/// to zero and becomes the program. The premise shows that under the same limit a write to the same file ends
/// a process that keeps the default disposition, as the shell itself does: a case whose own process ignored
/// the signal would hand that to its children, and a refusal that never took the signal as an error would
/// pass there. The file has no name, in the directory for temporary files, so no run leaves an entry, and it
/// stays empty.
pub fn ends_2_where_standard_error_takes_no_byte(program: &Path) {
    let full = OpenOptions::new().write(true).open("/dev/full").unwrap();
    let nameless: File = OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_TMPFILE)
        .open(std::env::temp_dir())
        .unwrap();
    let at_the_limit = |script: &str, words: &[&OsStr]| -> Output {
        Command::new("/bin/sh")
            .env_clear()
            .args(["-c", script, "sh"])
            .args(words)
            .stdin(Stdio::null())
            .stderr(nameless.try_clone().unwrap())
            .output()
            .unwrap()
    };
    let premise = at_the_limit("ulimit -f 0; echo line >&2", &[]);
    assert_eq!(
        premise.status.signal(),
        Some(libc::SIGXFSZ),
        "premise: a write at the limit ends a process by the limit's signal: {premise:?}"
    );
    let word: &OsStr = "format-set".as_ref();
    let refusal: [&OsStr; 3] = [program.as_os_str(), word, word];
    let on_a_full_device = Command::new(program)
        .env_clear()
        .args(&refusal[1..])
        .stdin(Stdio::null())
        .stderr(full)
        .output()
        .unwrap();
    let limited = at_the_limit("ulimit -f 0; exec \"$@\"", &refusal);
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
}
