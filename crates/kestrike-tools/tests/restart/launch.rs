//! [`launched`] builds a command that starts its program through this test executable. A start of a
//! test executable by `fork` copies the page tables of all its memory, and the C library holds one
//! lock across that copy, so the starts of every test thread go one behind the other. A command of
//! [`launched`] needs no hook, so the standard library starts it by `posix_spawn`, which copies no
//! page table and takes no such lock.
//!
//! The command's program is `/proc/self/exe`, the file this process runs, which the kernel opens
//! also where a build has replaced it. The entry of this module stands in the executable's
//! `.init_array`, so it runs in the started process ahead of `main`. It does what the hook of a
//! forked start does and gives the process to the program by `execvp`. The process keeps its id,
//! its group, its streams, its working directory and its environment, and `execvp` searches the
//! `PATH` of that environment, as the standard library does behind a hook.
//!
//! Two things differ from a start behind a hook. A program that cannot be run fails no start: the
//! started process writes the reason to standard error and exits [`UNSTARTED`]. And the program
//! starts with the signals 32 and 33 ignored, as `posix_spawn` leaves in each process it starts
//! the signals that the C library keeps for its threads.
//!
//! On a target other than Linux with the GNU C library, which hands a function of `.init_array`
//! the process's arguments, each command starts its program itself and behind a hook.

use std::ffi::OsStr;
use std::process::Command;

/// The exit status of a launch whose program cannot be run, as a shell gives it.
pub(crate) const UNSTARTED: libc::c_int = 127;

/// `launched` is `Command::new(program)` for a start by [`super::bounded`]. The started process
/// gets `SIGKILL` when the thread that started it ends, and it runs nothing where its parent is
/// no longer this process.
pub(crate) fn launched(program: impl AsRef<OsStr>) -> Command {
    built(Some(std::process::id()), None, program.as_ref())
}

/// `launched_under` is `Command::new(program)` with `umask` as the started process's umask. It
/// sets no parent-death signal.
pub(crate) fn launched_under(umask: libc::mode_t, program: impl AsRef<OsStr>) -> Command {
    built(None, Some(umask), program.as_ref())
}

#[cfg(all(target_os = "linux", target_env = "gnu", not(miri)))]
use entry::built;

#[cfg(all(target_os = "linux", target_env = "gnu", not(miri)))]
mod entry {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::process::Command;

    use super::super::bounded::{LAUNCH_WORD, LAUNCHER, UNSET};

    pub(super) fn built(
        parent: Option<u32>,
        umask: Option<libc::mode_t>,
        program: &OsStr,
    ) -> Command {
        let mut command = Command::new(LAUNCHER);
        command
            .arg(OsStr::from_bytes(LAUNCH_WORD.to_bytes()))
            .arg(parent.map_or_else(|| UNSET.to_owned(), |id| id.to_string()))
            .arg(umask.map_or_else(|| UNSET.to_owned(), |umask| format!("{umask:o}")))
            .arg(program);
        command
    }

    type Words = *const *const libc::c_char;

    // SAFETY: the GNU C library calls each function of `.init_array` once, on the main thread,
    // ahead of `main`, with the count of the process's arguments, the arguments and the
    // environment, which `launch` takes in that order and with those types.
    #[used]
    #[unsafe(link_section = ".init_array")]
    static LAUNCH: extern "C" fn(libc::c_int, Words, Words) = launch;

    extern "C" fn launch(count: libc::c_int, words: Words, _environment: Words) {
        // SAFETY: `words` holds `count` pointers to NUL-terminated strings and a null pointer
        // behind them, and `count` is above 4 wherever `launch` reads a word past the first two
        // pointers. The process has one thread, so nothing changes the strings meanwhile.
        unsafe {
            if count < 5 || libc::strcmp(*words.add(1), LAUNCH_WORD.as_ptr()) != 0 {
                return;
            }
            let given = |word: *const libc::c_char| *word.cast::<u8>() != UNSET.as_bytes()[0];
            let (parent, umask, program) = (*words.add(2), *words.add(3), *words.add(4));
            if given(parent) {
                let death = libc::SIGKILL as libc::c_ulong;
                let unused: libc::c_ulong = 0;
                if libc::prctl(libc::PR_SET_PDEATHSIG, death, unused, unused, unused) != 0 {
                    libc::perror(c"PR_SET_PDEATHSIG".as_ptr());
                    libc::_exit(super::UNSTARTED);
                }
                if libc::getppid() != libc::atoi(parent) {
                    libc::_exit(super::UNSTARTED);
                }
            }
            if given(umask) {
                libc::umask(libc::strtoul(umask, std::ptr::null_mut(), 8) as libc::mode_t);
            }
            libc::execvp(program, words.add(4));
            libc::perror(program);
            libc::_exit(super::UNSTARTED);
        }
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu", not(miri))))]
fn built(_parent: Option<u32>, umask: Option<libc::mode_t>, program: &OsStr) -> Command {
    use std::os::unix::process::CommandExt;

    // `super::bounded` puts its own hook for the parent-death signal on this command.
    let mut command = Command::new(program);
    if let Some(umask) = umask {
        // SAFETY: the closure runs in the child before `execve` and calls `umask` alone, which is
        // async-signal-safe and always succeeds.
        unsafe {
            command.pre_exec(move || {
                libc::umask(umask);
                Ok(())
            });
        }
    }
    command
}
