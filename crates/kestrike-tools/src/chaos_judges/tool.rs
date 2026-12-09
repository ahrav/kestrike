//! The judge tool catches SIGXFSZ before judging one row with the supplied family on the process's
//! own standard output and standard error. It wraps the usage for the terminal on standard output
//! where `COLUMNS` names no width, as the script's argument reader does.

use std::cell::Cell;
use std::ffi::{CStr, CString, OsString};
use std::io;
use std::os::fd::{AsFd as _, AsRawFd as _, BorrowedFd};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;

use crate::chaos_contract::locale;
use crate::stream::{Unbuffered, catch_file_size_signal, emit};
use crate::tools::chaos_validate_contract::{
    Prepared, arm_on, arm_reported, closed_at_start, disarm, prepare_removing, settle,
};

use super::core::interpreter::{self, Point};
use super::core::judge::{Stage, judge_armed};
use super::core::{Family, INVALID, Start};

/// `columns_on` asks the terminal on `descriptor` for its window size and gives its columns, or
/// `None` where the descriptor is no terminal.
fn columns_on(descriptor: BorrowedFd<'_>) -> Option<u16> {
    let mut size = libc::winsize {
        ws_row: 0,
        ws_col: 0,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: `descriptor` is open, and `TIOCGWINSZ` writes one `winsize` through the pointer,
    // which names `size` for the length of the call.
    let answered = unsafe { libc::ioctl(descriptor.as_raw_fd(), libc::TIOCGWINSZ, &raw mut size) };
    (answered == 0).then_some(size.ws_col)
}

/// A standard stream the process started without, which the script's interpreter holds as `None`:
/// each write fails with `EBADF`.
struct Closed;

impl io::Write for Closed {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(libc::EBADF))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn alone() -> bool {
    std::fs::read_to_string("/proc/self/status")
        .is_ok_and(|status| status.lines().any(|line| line == "Threads:\t1"))
}

/// `localized` sets the process's character-type locale as the script's interpreter does at its
/// start: from the environment, and from the first of `C.UTF-8`, `C.utf8` and `UTF-8` the C
/// library accepts where the environment selects the `C` locale and `LC_ALL` is unset or empty.
/// The C library maps the host's locale archive for a locale it finds there, as it does for the
/// interpreter. The mapping counts toward the judge's address space limit. `localized` sets the
/// locale only in a process that [`alone`] finds with one thread, which the judge tool's process
/// is at its start; in a process with more threads it returns at once.
///
/// `localized` returns `false` if `alone()` returns `false`. Otherwise it returns `true` if it
/// tries a fallback target or if the first nonempty value among `LC_ALL`, `LC_CTYPE` and `LANG`
/// names a locale other than `C` or `POSIX`. The C library tries to map the host's locale
/// archive whole to look such a name up.
fn localized() -> bool {
    if !alone() {
        return false;
    }
    let named = ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(std::env::var_os)
        .find(|value| !value.is_empty());
    let plain = named.is_none_or(|name| name == "C" || name == "POSIX");
    // SAFETY: `setlocale` reads a NUL-terminated string and the environment and changes the
    // process's locale. `alone` found one thread, the caller's, so no other thread reads the
    // locale or the environment during the calls below.
    unsafe { libc::setlocale(libc::LC_CTYPE, c"".as_ptr()) };
    // SAFETY: a null name asks `setlocale` for the current locale's name, which it returns as
    // a NUL-terminated string, or null.
    let current = unsafe { libc::setlocale(libc::LC_CTYPE, std::ptr::null()) };
    // SAFETY: a non-null `current` is a NUL-terminated string that lives until the next call
    // of `setlocale`, which occurs after the comparison.
    let legacy = !current.is_null() && unsafe { CStr::from_ptr(current) } == c"C";
    let overridden = std::env::var_os("LC_ALL").is_some_and(|value| !value.is_empty());
    if !legacy || overridden {
        return !plain;
    }
    for target in [c"C.UTF-8", c"C.utf8", c"UTF-8"] {
        // SAFETY: `target` is a NUL-terminated string, read on the process's one thread.
        if !unsafe { libc::setlocale(libc::LC_CTYPE, target.as_ptr()) }.is_null() {
            break;
        }
    }
    true
}

/// `arm` applies `stage` to the binary's allocator. For [`Stage::Fault`] it leaks the line and
/// installs it, through `arm_reported` with the leaked `cannot` where the stage carries one.
/// For [`Stage::Receipt`] it leaks the line and the receipt's name and keeps the
/// prepared record in `prepared`; a name that `CString::new` refuses or a directory that cannot
/// be duplicated installs the line alone. [`Stage::Created`] installs the kept record and
/// [`Stage::Settled`] ends its removal, each without allocating.
fn arm(stage: Stage<'_>, prepared: &Cell<Option<Prepared>>) {
    match stage {
        Stage::Fault {
            line,
            exit,
            cannot: Some(cannot),
            ..
        } => {
            let line = Box::leak(line.into_boxed_str());
            arm_reported(line, exit, Box::leak(cannot.into_boxed_str()));
        }
        Stage::Fault {
            descriptor,
            line,
            exit,
            cannot: None,
        } => arm_on(descriptor, Box::leak(line.into_boxed_str()), exit),
        Stage::Receipt {
            descriptor,
            line,
            exit,
            folder,
            name,
        } => {
            let line: &'static str = Box::leak(line.into_boxed_str());
            let record = CString::new(name.as_bytes()).ok().and_then(|name| {
                let name: &'static CStr = Box::leak(name.into_boxed_c_str());
                prepare_removing(descriptor, line, exit, folder, name).ok()
            });
            if record.is_none() {
                arm_on(descriptor, line, exit);
            }
            prepared.set(record);
        }
        Stage::Created => {
            if let Some(record) = prepared.take() {
                record.commit();
            }
        }
        Stage::Settled => settle(),
    }
}

/// The last line of the traceback the script's interpreter prints for a `MemoryError` that
/// ends its start.
const UNSTARTED: &str = "Traceback (most recent call last):\nMemoryError\n";

/// The room, in kibibytes, at which the recorder's interpreter ended its start in the `site`
/// module with [`SITE`] under a mapped locale archive: limits of 227,750 to 228,249 KiB with
/// the recorder's archive, measured in steps of 250 KiB on each of the six scripts.
const SITE_ROOM: std::ops::Range<u64> = 9_001..9_501;

/// The standard error of the recorder's interpreter in [`SITE_ROOM`], with the frame lines of
/// its two tracebacks taken out.
const SITE: &str = "Error processing line 1 of \
    /usr/lib/python3.9/site-packages/ruamel.yaml-0.16.6-py3.9-nspkg.pth:\n\n\
    Fatal Python error: init_import_site: Failed to import the site module\n\
    Python runtime state: initialized\n\
    Traceback (most recent call last):\n\
    OSError: [Errno 12] Cannot allocate memory: '/usr/lib64/python3.9/importlib'\n\n\
    During handling of the above exception, another exception occurred:\n\n\
    Traceback (most recent call last):\n\
    MemoryError\n";

/// The line the script writes where a `MemoryError` ends the load of the modules beside it.
const UNLOADED: &str = "cannot load the judge: MemoryError: \n";

/// `limit` gives the soft address space limit of the process in kibibytes, and `None` for a
/// process without one and where `getrlimit` fails.
fn limit() -> Option<u64> {
    let mut held = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which names `held` for the
    // length of the call.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_AS, &raw mut held) };
    (read == 0 && held.rlim_cur != libc::RLIM_INFINITY).then_some(held.rlim_cur / 1024)
}

/// The C library looks a locale up in its archive while `LOCPATH` is unset or empty, so
/// `archive` gives `None` under a nonempty `LOCPATH`.
fn archive() -> Option<u64> {
    if std::env::var_os("LOCPATH").is_some_and(|path| !path.is_empty()) {
        return None;
    }
    let held = std::fs::metadata(interpreter::ARCHIVE).ok()?;
    Some(held.len())
}

/// `Installed` calls `interpreter::clear` on drop.
struct Installed;

impl Drop for Installed {
    fn drop(&mut self) {
        interpreter::clear();
    }
}

/// `run` judges the row `args` name with `family`, under the receipt command word `tool`, and returns
/// the judgement's exit. Where SIGXFSZ cannot be caught, `run` writes one line on standard error and
/// returns 2, or 120 where that line fails. Where the process started without descriptor 2, the
/// judgement writes its lines for standard error to [`Closed`]. The judgement writes standard
/// output through [`Unbuffered`], so a write that descriptor 1 refuses reaches the judgement as
/// the script's `os.write` raises it.
///
/// After selecting the standard-error writer, `run` sets the process's codec to the codec of
/// the locale the environment names
/// ([`locale::of_environment`]), with which the evidence decodes its listed names. For a
/// codeset with [`locale::Unknown::startup`], `run` writes that text on standard error and
/// returns the interpreter's exit, 1, even if the write fails. Under another codeset the
/// validator holds no codec for, the process's codec stays UTF-8.
///
/// In a process under an address space limit, `run` installs the family's footprint with the
/// room of the limit ([`interpreter::install`]). Where the limit refuses the interpreter's
/// start, `run` writes `MemoryError` on standard error and returns 1; where it refuses the load
/// of the script's modules, `run` writes `cannot load the judge: MemoryError: ` there and
/// returns 2. Both precede the read of the arguments, as in the script.
///
/// `run` arms the binary's allocator before calling `judge_armed` and disarms it when
/// `judge_armed` returns. An allocation
/// the system refuses outside the judges' fallible reservations ends the process with the
/// script's result for a `MemoryError` raised at that stage: the start line and exit 2 while the
/// arguments are read; the last line of the interpreter's traceback, `MemoryError`, on
/// descriptor 2 and exit 1 while the judge's sources are hashed at the start, the receipt's
/// directory is opened or the digest pass reads; the verdict line
/// `<row>: invalid: judge fault: MemoryError: ` with the family's scope sentence on descriptor 1
/// and exit 2 from the ledger's read to the family's decision, or with `--receipt`
/// `<row>: cannot report the verdict: MemoryError` on descriptor 2 and exit 2 there; and
/// `<row>: cannot report the verdict: MemoryError` on descriptor 2 and exit 2 behind the digest
/// pass. If allocation fails after the judge creates the receipt but before it reports the
/// verdict, the allocator removes the receipt.
pub fn run(tool: &str, top: &Path, args: &[OsString], family: &mut dyn Family) -> u8 {
    let (mut closed, mut stderr) = (Closed, io::stderr().lock());
    let err: &mut dyn io::Write = match closed_at_start(2) {
        true => &mut closed,
        false => &mut stderr,
    };
    match locale::of_environment() {
        Ok(Some(codec)) => locale::set(codec),
        Ok(None) => {}
        Err(unknown) => {
            if let Some(lines) = unknown.startup() {
                let _ = err.write(lines.as_bytes());
                return locale::Unknown::EXIT;
            }
        }
    }
    if let Err(error) = catch_file_size_signal() {
        let line = format!("{tool}: SIGXFSZ cannot be caught: {error}\n");
        return emit(io::stderr().as_fd(), &line).map_or(120, |()| INVALID.exit());
    }
    let asked = localized();
    let prepared = Cell::new(None);
    let arming = |stage: Stage<'_>| arm(stage, &prepared);
    let _installed = Installed;
    if let Some(limit) = limit() {
        arming(Stage::Fault {
            descriptor: libc::STDERR_FILENO,
            line: UNSTARTED.to_owned(),
            exit: 1,
            cannot: None,
        });
        let archive = asked.then(archive).flatten();
        let room = interpreter::room(limit, archive);
        interpreter::install(family.footprint(), room);
        let refusals = [
            (Point::Start, UNSTARTED, 1),
            (Point::Load, UNLOADED, INVALID.exit()),
        ];
        for (point, line, exit) in refusals {
            if interpreter::refused(point) {
                let line = match point {
                    Point::Start if room != limit && SITE_ROOM.contains(&room) => SITE,
                    _ => line,
                };
                let written = err.write_all(line.as_bytes()).and_then(|()| err.flush());
                disarm();
                let unflushed =
                    written.is_err_and(|error| error.raw_os_error() != Some(libc::EBADF));
                return if exit == 1 && unflushed { 120 } else { exit };
            }
        }
    }
    arming(Stage::Fault {
        descriptor: libc::STDERR_FILENO,
        line: format!("start the judge as {tool} <row-id> --evidence DIR [--receipt FILE]\n"),
        exit: INVALID.exit(),
        cannot: None,
    });
    let start = Start { top, tool };
    let stdout = io::stdout();
    let terminal = columns_on(stdout.as_fd());
    let mut out = Unbuffered(stdout.as_fd());
    let exit = judge_armed(&start, args, family, &mut out, err, terminal, &arming);
    disarm();
    exit
}

#[cfg(test)]
#[path = "tool_tests.rs"]
mod tests;
