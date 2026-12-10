//! A start by a raw `execve`, whose environment block holds the given entries as they are: a name
//! twice, which the standard library's `Command` holds once, and an entry that opens with `=` and
//! holds no second `=`, as `=NAMELESS`, which the standard library's reading of its own block
//! skips. That reading takes `=NAMELESS=1` as the variable `=NAMELESS` with the value `1`.

use std::ffi::{CString, OsStr, OsString};
use std::io;
use std::os::raw::c_char;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

struct Block {
    _strings: Vec<CString>,
    addresses: Vec<*const c_char>,
}

// SAFETY: each address points into the heap buffer of a `CString` that `_strings` owns. That buffer
// keeps its place when the block moves to another thread, and every use of an address is a read.
unsafe impl Send for Block {}
// SAFETY: threads sharing a `Block` only read its pointer array and the buffers it owns.
unsafe impl Sync for Block {}

impl Block {
    fn new(strings: Vec<CString>) -> Self {
        let mut addresses: Vec<*const c_char> = strings.iter().map(|text| text.as_ptr()).collect();
        addresses.push(std::ptr::null());
        Self {
            _strings: strings,
            addresses,
        }
    }

    fn as_ptr(&self) -> *const *const c_char {
        self.addresses.as_ptr()
    }
}

fn c_string(bytes: &[u8]) -> CString {
    CString::new(bytes).expect("the text holds no NUL")
}

/// `raw` prepares `program` to start in `dir` with `args` behind its own path as `argv[0]` and with one
/// environment entry `name=value` for each pair of `environ`, in order. The returned command's hook
/// calls `execve` itself, so the standard library installs no environment of its own.
pub fn raw(
    program: &Path,
    args: &[&OsStr],
    environ: &[(OsString, OsString)],
    dir: &Path,
) -> Command {
    let path = c_string(program.as_os_str().as_bytes());
    let argv = Block::new(
        std::iter::once(program.as_os_str())
            .chain(args.iter().copied())
            .map(|arg| c_string(arg.as_bytes()))
            .collect(),
    );
    let envp = Block::new(
        environ
            .iter()
            .map(|(name, value)| {
                let mut entry = name.as_bytes().to_vec();
                entry.push(b'=');
                entry.extend_from_slice(value.as_bytes());
                c_string(&entry)
            })
            .collect(),
    );
    let mut command = Command::new(program);
    command.current_dir(dir);
    // SAFETY: the hook calls `execve` and reads `errno`, both async-signal-safe, on a path and two
    // null-terminated arrays built before the fork, which the closure owns.
    unsafe {
        command.pre_exec(move || {
            libc::execve(path.as_ptr(), argv.as_ptr(), envp.as_ptr());
            Err(io::Error::last_os_error())
        });
    }
    command
}
