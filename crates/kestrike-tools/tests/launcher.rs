//! The tests run `scripts/tool.sh` against stand-ins for rustup, Cargo and the built binary. Each case
//! copies the launcher into a scratch tree whose top level holds `.github/workflows/agent-checks.yml`,
//! and starts the copy with `bash` by its absolute path. The first directory on `PATH` holds a stand-in
//! `rustup`, and a `git` and a `cargo` that each log a decoy line. The `rustup` stand-in prints its
//! `show`, `toolchain list` and `which` answers from files under `answers/`, writes a line to standard
//! error, and logs each call with its working directory, its rustup and Cargo homes and its rustup
//! variables. The `cargo` that `which` names stands beside a `rustc`, and each of the two writes a line
//! to each stream, logs its arguments and directory and records its environment; `rustc` fails where
//! its answer file says so, and `cargo` writes a binary that logs and prints its build's number, then
//! prints its arguments. The stand-ins log each argument in brackets,
//! so a merged, split or extra argument changes the logged line, and the scratch tree's path holds a space.
//! Each case checks the complete call log. A decoy's line, a missing resolution, a skipped build or an
//! earlier build's binary causes a log mismatch. A successful call's standard error must equal the
//! binary's line, and its standard output must start with the binary's marker. The pass-through, link and
//! `CDPATH` rows compare standard output in full.
//!
//! The `cargo` stand-in uses its last argument as the target directory. `build-noop` makes it skip the
//! write; `build-keeps` makes it preserve an existing binary.
//!
//! The cases start the first `bash` on `PATH`, so a run under another release puts that release's
//! directory first there.
//!
//! A case runs each launcher call through [`finish`], which panics at a limit. Where it finds the
//! call's leader unreaped there, it first tries a signal to the call's process group and a kill of the
//! leader it holds, and waits for that leader with no limit. Nine cases start stand-ins of their own
//! through [`finish_within`], the loop of [`finish`]: one holds that the limit's group signal finds an
//! ended leader unreaped, one that the leader makes the one open of a pidfd in the helper's call, and
//! that the helper kills and waits through its handle and sends nothing where a look through it finds
//! no child, one that the helper's end of its socket pair keeps a free standard slot until the handle
//! is checked, two that a link and a FIFO at the name of the sleeper's id change nothing for two
//! stand-ins, one that a call that hangs still ends in the limit's kill and panic, one that a leader
//! that no group signal reaches ends in the helper's own kill of it, one that a member of the call's
//! group that the signal function spares outlives the call, and one that a call whose leader ends ahead
//! of a late writer returns the leader's status and every byte.
//!
//! [`kept`] is the part of a test process's environment that a case of another module hands a launcher
//! of the checkout that it starts under a cleared environment. Its case starts the launcher's copy with
//! [`CARGO_OF_EACH_VALUE`] in the place of the `cargo` stand-in and reads no call log: it checks each
//! call's exit, the stand-in's record of the builds it made and the inode of the binary's name behind
//! each call.

#![cfg(target_os = "linux")]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::UnixStream;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

const HOST: &str = "stand-in-host";
const PIN: &str = "1.99.0";
const PATH_TAIL: &str = "/usr/bin:/bin";
const WRAPPER: &str = "/usr/bin/env";
/// The bytes a pin's value holds: 0x21 and 0x23 to 0x7E. The double quote, 0x22, ends the value.
const GRAPHIC: &str = "!#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~";
/// A launcher call on stand-ins takes well under a second; a call that reaches this bound has hung.
const LIMIT: Duration = Duration::from_secs(60);
/// Bash may set these variables in the environment it passes to the binary.
const SHELL_SET: [&str; 4] = ["PWD", "OLDPWD", "SHLVL", "_"];
const CLEARED: [&str; 15] = [
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CARGO_ENCODED_RUSTDOCFLAGS",
    "RUSTDOC",
    "KESTRIKE_MEASURE_INSTALL_RUN",
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_PROFILE_DEV_OPT_LEVEL",
    "CARGO_BUILD_TARGET",
    "CARGO_BUILD_RUSTC",
    "CARGO_BUILD_jobs",
    "CARGO_TARGET_DIR",
    "CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUSTFLAGS",
];

const CHECKED: [&str; 17] = [
    "RUSTUP_HOME",
    "CARGO_HOME",
    "RUSTUP_TOOLCHAIN",
    "RUSTUP_AUTO_INSTALL",
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "RUSTDOCFLAGS",
    "CARGO_ENCODED_RUSTDOCFLAGS",
    "RUSTDOC",
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_BUILD_DIR",
    "KESTRIKE_MEASURE_INSTALL_RUN",
    "CARGO_PROFILE_DEV_OPT_LEVEL",
    "CARGO_BUILD_TARGET",
    "CARGO_TARGET_DIR",
];

const LISTED: [&str; 15] = [
    "PATH",
    "HOME",
    "CARGO_HOME",
    "RUSTUP_HOME",
    "CARGO_BUILD_JOBS",
    "TMPDIR",
    "LANG",
    "LC_ALL",
    "LC_COLLATE",
    "LC_CTYPE",
    "LC_MESSAGES",
    "LC_MONETARY",
    "LC_NUMERIC",
    "LC_TIME",
    "TERM",
];

/// The entries Cargo reads for a build's incremental setting where no configuration file names one:
/// `CARGO_INCREMENTAL`, and `CI` and `TF_BUILD`, either of which turns the setting off where the first
/// is unset.
const INCREMENTAL: [&str; 3] = ["CARGO_INCREMENTAL", "CI", "TF_BUILD"];

/// The entries of `environment` that a case hands a launcher of the checkout that it starts under a
/// cleared environment: each entry under a name of `names` or of [`INCREMENTAL`]. A case passes the
/// test process's environment. Cargo keeps one build of the tools binary with the incremental setting
/// on and one with it off, and links the binary's name under `target/tools` to the build of the call in
/// hand. The launcher's build reads only [`LISTED`] entries, so a cleared launcher and an inheriting
/// one resolve one setting and select one build. The launcher passes its caller's [`INCREMENTAL`]
/// entries to the tools binary, so builds the binary starts use the test process's incremental setting.
pub(crate) fn kept(
    names: &[&str],
    environment: impl IntoIterator<Item = (OsString, OsString)>,
) -> Vec<(OsString, OsString)> {
    environment
        .into_iter()
        .filter(|(name, _)| {
            INCREMENTAL
                .iter()
                .chain(names)
                .any(|listed| name == *listed)
        })
        .collect()
}

const RUSTUP: &str = r#"#!/bin/sh
root='@ROOT@'
env > "$root/rustup.$1.env"
args=
for arg; do args="$args[$arg]"; done
printf 'rustup %s|%s|RUSTUP_HOME=%s|CARGO_HOME=%s|RUSTUP_TOOLCHAIN=%s|RUSTUP_AUTO_INSTALL=%s\n' "$args" \
  "$(pwd -P)" "${RUSTUP_HOME-unset}" "${CARGO_HOME-unset}" "${RUSTUP_TOOLCHAIN-unset}" \
  "${RUSTUP_AUTO_INSTALL-unset}" >> "$root/log"
echo 'info: the stand-in rustup on standard error' >&2
case $#$args in
'1[show]') [ ! -e "$root/answers/read-stdin" ] || cat > "$root/rustup.stdin"; cat "$root/answers/show" ;;
'2[toolchain][list]') [ ! -e "$root/answers/list-fails" ] && cat "$root/answers/list" ;;
'4[which][--toolchain]'*'][cargo]') [ ! -e "$root/answers/which-fails" ] && cat "$root/answers/cargo" ;;
*) exit 3 ;;
esac
"#;

const CARGO: &str = r#"#!/bin/sh
root='@ROOT@'
build=$(( $(cat "$root/builds") + 1 ))
echo "$build" > "$root/builds"
args=
for arg; do args="$args[$arg]"; done
printf 'cargo %s|%s\n' "$args" "$(pwd -P)" >> "$root/log"
env > "$root/cargo.env"
cat "/proc/$PPID/cmdline" > "$root/cargo.argv"
cat "/proc/$PPID/environ" > "$root/cargo.start"
for fd in /proc/$$/fd/*; do echo "${fd##*/} $(readlink "$fd")"; done > "$root/cargo.fds"
echo 'stand-in cargo: compiling'
echo 'warning: the stand-in cargo on standard error' >&2
if [ -e "$root/answers/build-fails" ]; then
  echo 'error: the stand-in build fails' >&2
  exit 101
fi
[ ! -e "$root/answers/build-noop" ] || exit 0
for arg; do target=$arg; done
binary="$target/@HOST@/debug/kestrike-tools"
[ ! -e "$root/answers/build-keeps" ] || [ ! -e "$binary" ] || exit 0
mkdir -p "${binary%/*}"
cat > "$binary.new" <<EOF
#!/bin/sh
echo "binary $build" >> '$root/log'
pwd -P > '$root/binary.dir'
env > '$root/binary.env'
cat /proc/\$\$/environ > '$root/binary.start'
cat > '$root/binary.stdin'
echo "marker $build"
printf '%s\n' "\$@"
echo 'the binary on standard error' >&2
exit 7
EOF
chmod 755 "$binary.new" && mv -f "$binary.new" "$binary"
"#;

/// A `cargo` that keeps one build for each label of the entries of [`INCREMENTAL`] it is started under
/// and links the binary's name to the build of the call in hand. The label is the value of
/// `CARGO_INCREMENTAL`, and where that is unset it is `unset` with `-ci` behind it for each of `CI` and
/// `TF_BUILD` that is set. The stand-in keeps a build for each label, at least as many as Cargo keeps
/// for its two settings. It appends the label to `made` for each build it makes. A build's binary
/// exits 7.
const CARGO_OF_EACH_VALUE: &str = r#"#!/bin/sh
root='@ROOT@'
for arg; do target=$arg; done
debug="$target/@HOST@/debug"
label=${CARGO_INCREMENTAL-unset${CI+-ci}${TF_BUILD+-ci}}
build="$debug/deps/kestrike_tools-$label"
mkdir -p "$debug/deps"
if [ ! -e "$build" ]; then
  printf '#!/bin/sh\nexit 7\n' > "$build" && chmod 755 "$build"
  echo "$label" >> "$root/made"
fi
[ "$debug/kestrike-tools" -ef "$build" ] || ln -f "$build" "$debug/kestrike-tools"
"#;

const RUSTC: &str = r#"#!/bin/sh
root='@ROOT@'
args=
for arg; do args="$args[$arg]"; done
printf 'rustc %s|%s\n' "$args" "$(pwd -P)" >> "$root/log"
env > "$root/rustc.env"
echo 'rustc 1.99.0 (stand-in)'
echo 'warning: the stand-in rustc on standard error' >&2
if [ -e "$root/answers/rustc-fails" ]; then
  echo 'error: the stand-in rustc fails' >&2
  exit 1
fi
"#;

const DECOY: &str = r#"#!/bin/sh
echo "decoy $0 $*" >> '@ROOT@/log'
exit 3
"#;

use rustix::fs::{CWD, FileType, Mode, OFlags, fcntl_getfl, fcntl_setfl, mknodat};
use rustix::process::{PidfdFlags, getpgrp, getpid, pidfd_open, setpgid};

use crate::chaos_receipt_replay::collected;
use crate::pre_push_checks::push::{self, waited};
use crate::process_support::{
    Pinned, Stat, answering, closed, continued, failure, hearing, leg_of, report,
};
use crate::stand_in::executable as script;

/// The absolute path of `bash` on the test process's own `PATH`, resolved against the test process's
/// directory. Cases start it from any working directory with any `PATH` for the launcher.
fn bash() -> &'static Path {
    static BASH: OnceLock<PathBuf> = OnceLock::new();
    BASH.get_or_init(|| {
        let path = std::env::var_os("PATH").unwrap_or_else(|| OsString::from(PATH_TAIL));
        let found = std::env::split_paths(&path)
            .map(|directory| directory.join("bash"))
            .find(|candidate| {
                fs::metadata(candidate)
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            })
            .expect("bash is on PATH");
        std::path::absolute(found).expect("bash's path is made absolute")
    })
}

fn kill_group(group: u32) {
    let _ = Command::new("kill")
        .args(["-KILL", "--", &format!("-{group}")])
        .stderr(Stdio::null())
        .status();
}

/// Runs `command` in a process group of its own with `stdin` on its standard input and both streams
/// captured. The pass of its loop that has no completed result of the call and finds [`LIMIT`] past,
/// on a clock that starts behind the call's start, looks at the leader. Where that look finds no
/// unreaped leader, `finish` panics. Otherwise it tries a `SIGKILL` of the whole group and one of the
/// leader it holds, waits for that leader with no limit of its own, and panics if that wait returns. A
/// group signal that is not sent, or that misses a leader that has left its group, leaves the members
/// it did not reach running; the helper tries its own kill of the leader it holds either way.
///
/// `finish` signals the leader and waits for it through a descriptor that the leader opened on itself
/// ahead of its program and handed over ([`handing_itself`]), and it opens no process by a number. The
/// record of that descriptor named the leader's id when the helper checked it ([`Pinned::handed`]),
/// and a pidfd names one process for good, whatever becomes of that process's number. The helper's
/// group signal still goes by the group's number, which is the leader's, and only behind a look
/// through the handle that finds the leader unreaped: an ended process that no wait has taken keeps
/// its number, so at that look the number names no group but the call's. The look shows nothing of
/// that group's members: it also passes a leader that has left its group. Ahead of the limit no call
/// of the helper reaps an ended leader until the writer and both readers have ended, and a process
/// that keeps one of the three running holds the call to its limit. What the helper does at the limit
/// it does also while one of the three still runs.
///
/// Other waits than the helper's can take the leader. Where `SIGCHLD` is ignored or carries
/// `SA_NOCLDWAIT`, the kernel reaps an ended leader itself. A wait of another thread can take its
/// status as well: a wait for any child, or a wait by a number that a case saved, recorded or read,
/// for the leader's group or for the leader itself. The test executable holds the cases of every
/// module and keeps none of them from such a wait: `pre_push_checks::push::group_alive` waits so
/// for a group, and takes an ended leader's status once the kernel has given a saved number to
/// the leader's group, and `reaped` of `pre_push_checks::row_unit` waits so for one process. Where
/// the look at the limit finds the leader reaped, `finish` sends no signal and its panic names the
/// leader. The look narrows the limit that those waits set and does not close it: a wait that
/// takes the leader between the look and the group signal frees the number once no process holds
/// it as the number of its group or of its session, and the number can then name another group to
/// that signal.
///
/// The call is one that the test process does not trace: to the helper's poll a traced child's stop
/// reads as its end, and `finish` would return that stop as the call's status.
fn finish(command: Command, stdin: &[u8]) -> Output {
    finish_within(command, stdin, LIMIT, kill_group)
}

/// One `waitid` call for the end of the child of `handle` (`WEXITED`), through the handle's pidfd
/// and not by the child's number. `options` adds `WNOWAIT` for a look that takes nothing and
/// `WNOHANG` for a call that does not block; without `WNOHANG` the call waits for a report. It
/// returns the report's code and status, or `None` where `WNOHANG` finds none. `__WNOTHREAD` holds
/// the call to a process whose parent is the calling thread, or that the calling thread traces. A
/// thread is the parent of each child that it started. It is also the parent of a process that one
/// of its children made with `CLONE_PARENT`, and of a process that the kernel gave it: a child of
/// a thread of the test process that has ended, or an orphan that the test process adopted as a
/// subreaper. A call that a signal's handler interrupts is made again, as the standard child's
/// wait is.
///
/// # Errors
///
/// The error of `waitid`. It is `ECHILD` where the handle names no such process: one whose parent
/// is another thread or another process and that the calling thread does not trace, or one that
/// the kernel or another wait has reaped.
fn through(handle: &Pinned, options: libc::c_int) -> io::Result<Option<(i32, i32)>> {
    let pidfd = libc::id_t::try_from(handle.as_fd().as_raw_fd()).expect("a descriptor is positive");
    let options = libc::WEXITED | libc::__WNOTHREAD | options;
    loop {
        // SAFETY: all-zero bytes are a valid `siginfo_t`, and `waitid` writes into `info` alone,
        // which outlives the call. `si_pid` and `si_status` read integers of that storage: the
        // fields that a report fills, or the zeroes, which stand as the process id while the child
        // has nothing to report under `WNOHANG`.
        let (found, pid, code, status) = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let found = libc::waitid(libc::P_PIDFD, pidfd, &mut info, options);
            (found, info.si_pid(), info.si_code, info.si_status())
        };
        if found == 0 {
            return Ok((pid != 0).then_some((code, status)));
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Returns `handle` once a look through it has answered. The look shows that the calling thread
/// can wait for the process of the handle: the thread is its parent or traces it, and no wait has
/// taken it. It is no check of identity: whose the handle is rests on where the caller got it, and
/// [`finish_within`] gets it from the leader itself. A pidfd names one process for that process's
/// life, so the handle names the same one for every later call. `past` opens the panic.
///
/// # Panics
///
/// The look fails. The handle is released first, so that its drop signals no process, and nothing
/// is sent by the number: `ECHILD` panics with the number of the leader, which was reaped outside
/// the helper, and another error with its own words. `ECHILD` shows that reap only on the thread
/// that started the child. On another thread, which is neither the child's parent nor its tracer,
/// the look finds no child while the child runs on, and the panic's words then say more than the
/// look shows.
fn held(handle: Pinned, past: &str) -> Pinned {
    let Err(error) = through(&handle, libc::WNOWAIT | libc::WNOHANG) else {
        return handle;
    };
    let leader = handle.pid;
    handle.released();
    if error.raw_os_error() != Some(libc::ECHILD) {
        panic!("{past}the look at the leader {leader}: {error}");
    }
    panic!("{past}the leader {leader} was reaped outside the helper, which sends no signal");
}

/// The status that `waitpid` gives for the `waitid` report `(code, status)`: an exit's code, a
/// signal's number, with the bit of a dump where one was written, or the stop of a traced child,
/// whose status the report gives whole, with the bits of a trace event above its signal.
fn status((code, status): (i32, i32)) -> ExitStatus {
    ExitStatus::from_raw(match code {
        libc::CLD_EXITED => (status & 0xff) << 8,
        libc::CLD_KILLED => status,
        libc::CLD_DUMPED => status | 0x80,
        _ => (status << 8) | 0x7f,
    })
}

/// The control bytes of a message with `COUNT` descriptors: a header and, right behind it, where
/// `CMSG_DATA` has them, the descriptors' numbers.
#[repr(C)]
struct Rights<const COUNT: usize> {
    header: libc::cmsghdr,
    numbers: [RawFd; COUNT],
}

impl<const COUNT: usize> Rights<COUNT> {
    /// The bytes of the header and the numbers, without the padding that can follow them.
    // SAFETY: `CMSG_LEN` computes a length and reads no memory.
    const LENGTH: usize =
        unsafe { libc::CMSG_LEN(size_of::<[RawFd; COUNT]>() as libc::c_uint) } as usize;

    /// `numbers` behind a header of zeroes.
    fn new(numbers: [RawFd; COUNT]) -> Self {
        // SAFETY: `cmsghdr` holds integers alone, so all-zero bytes are a value of it.
        let header = unsafe { std::mem::zeroed() };
        Self { header, numbers }
    }
}

/// Gives `call` a message of one byte with `rights` as its control bytes. Returns the count of bytes
/// that `call` returns, and the length of the control bytes and the flags that it leaves in the
/// message. The message and what it points to stand in place until `call` returns.
///
/// # Errors
///
/// The system's last error where `call` returns -1, as `sendmsg` and `recvmsg` do.
fn carried<const COUNT: usize>(
    rights: &mut Rights<COUNT>,
    call: impl FnOnce(*mut libc::msghdr) -> libc::ssize_t,
) -> io::Result<(libc::ssize_t, usize, libc::c_int)> {
    let mut byte = 0_u8;
    let mut part = libc::iovec {
        iov_base: (&raw mut byte).cast(),
        iov_len: 1,
    };
    // SAFETY: `msghdr` holds integers and raw pointers, so all-zero bytes are a value of it.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &raw mut part;
    message.msg_iovlen = 1;
    message.msg_control = (&raw mut *rights).cast();
    message.msg_controllen = Rights::<COUNT>::LENGTH as _;
    match call(&raw mut message) {
        -1 => Err(io::Error::last_os_error()),
        count => Ok((count, message.msg_controllen as usize, message.msg_flags)),
    }
}

/// Sends one byte over `socket` with the descriptors `numbers` beside it.
///
/// # Errors
///
/// The error of `sendmsg`, and `EIO` where it sends another count than the one byte.
fn sent<const COUNT: usize>(socket: &UnixStream, numbers: [RawFd; COUNT]) -> io::Result<()> {
    let mut rights = Rights::new(numbers);
    rights.header.cmsg_level = libc::SOL_SOCKET;
    rights.header.cmsg_type = libc::SCM_RIGHTS;
    rights.header.cmsg_len = Rights::<COUNT>::LENGTH as _;
    let (count, ..) = carried(&mut rights, |message| {
        // SAFETY: `sendmsg` reads the message and what it points to, which `carried` keeps in place
        // through the call.
        unsafe { libc::sendmsg(socket.as_raw_fd(), message, libc::MSG_NOSIGNAL) }
    })?;
    match count {
        1 => Ok(()),
        _ => Err(io::Error::from_raw_os_error(libc::EIO)),
    }
}

/// Makes the child that `command` starts open a pidfd on itself ahead of its program and send it
/// over a socket pair, and returns the end from which [`received`] takes it. The child names itself
/// by its own number, which no other process can have while the child runs. `command` keeps the
/// child's end until it is dropped. Where the open or the send fails, the child ends with no exec and
/// the spawn returns that error. Where a signal ends the child ahead of its exec, the spawn returns
/// the child, and the message may be absent.
fn handing_itself(command: &mut Command) -> UnixStream {
    let (end, socket) = UnixStream::pair().expect("the helper makes its socket pair");
    let send = move || {
        let handle = pidfd_open(getpid(), PidfdFlags::empty())?;
        sent(&socket, [handle.as_raw_fd()])
    };
    // SAFETY: between fork and exec the child runs `send`, which makes four calls. `getpid` and
    // `pidfd_open` are each one system call that touches no state of the C library. `sendmsg`, and
    // `close` at the handle's drop, stand on POSIX's list of async-signal-safe functions. The message
    // stands on the stack and an error is the call's number alone, so `send` allocates nothing, and
    // it takes no lock.
    unsafe {
        command.pre_exec(send);
    }
    end
}

/// Takes the one descriptor that the message in `end` carries. It waits for no message: a child sends
/// ahead of its exec, so the message stands in `end` once the spawn has returned, or none comes. The
/// descriptor closes on exec. The control bytes have room for one descriptor: of a message that
/// carries more, the kernel gives the first, closes the others and sets `MSG_CTRUNC`. A refusal closes
/// the descriptor that came.
///
/// # Errors
///
/// `UnexpectedEof` where no message stands in `end` and the child's end is closed, as for a child that
/// a signal ended ahead of its send. `WouldBlock` where another process still holds the child's end, as
/// a child that another thread forks does until its exec. `InvalidData` for a message that carries more
/// than one descriptor or gives none: the kernel drops a descriptor where this process can open no
/// further one.
fn received(end: &UnixStream) -> io::Result<OwnedFd> {
    let mut rights = Rights::new([-1]);
    let flags = libc::MSG_DONTWAIT | libc::MSG_CMSG_CLOEXEC;
    let (count, length, left) = carried(&mut rights, |message| {
        // SAFETY: `recvmsg` writes into the message and into what it points to, which `carried` keeps
        // in place through the call.
        unsafe { libc::recvmsg(end.as_raw_fd(), message, flags) }
    })?;
    let Rights { header, numbers } = rights;
    let one = Rights::<1>::LENGTH;
    let came = length == one
        && header.cmsg_len == one as _
        && (header.cmsg_level, header.cmsg_type) == (libc::SOL_SOCKET, libc::SCM_RIGHTS);
    // SAFETY: the kernel wrote this header and the one number behind it, by the length that it
    // returned. It opened that descriptor for this process at the receive, so the value owns it alone.
    let handle = came.then(|| unsafe { OwnedFd::from_raw_fd(numbers[0]) });
    match handle {
        _ if count == 0 => Err(io::ErrorKind::UnexpectedEof.into()),
        Some(handle) if left & libc::MSG_CTRUNC == 0 => Ok(handle),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the message carries no descriptor, or more than one",
        )),
    }
}

/// A receipt takes the descriptor of a message that carries one. It refuses a message that carries
/// none, and one that carries two, whose descriptors it leaves closed. Each message carries the write
/// ends of pipes, and the case closes its own copies ahead of the receipt, so a pipe's read end meets
/// the end of the file only once no copy stands. What the case writes through the descriptor that it
/// took comes out of that row's pipe. The receipt leaves its end of the pair to its caller, so the row
/// closes that end, as [`finish_within`] does behind its check of the handle, and then finds the end's
/// slot free. The rows run in a process of the case's own: no other thread takes the slot there, or
/// forks a child that holds a copy of an end.
#[test]
fn a_receipt_takes_one_descriptor_and_closes_each_that_it_refuses() {
    fn row<const COUNT: usize>() {
        let (near, far) = UnixStream::pair().expect("the case makes its pair");
        let pipes = [(); COUNT].map(|()| io::pipe().expect("the case makes its pipe"));
        sent(&far, pipes.each_ref().map(|(_, sink)| sink.as_raw_fd())).expect("the message goes");
        let pipes = pipes.map(|(pipe, _)| pipe);
        let taken = received(&near).map(|handle| File::from(handle).write_all(b"taken").is_ok());
        let (said, through): (_, &[u8]) = match COUNT {
            1 => (Ok(true), b"taken"),
            _ => (Err(io::ErrorKind::InvalidData), b""),
        };
        assert_eq!(taken.map_err(|error| error.kind()), said, "{COUNT} carried");
        for mut pipe in pipes {
            fcntl_setfl(&pipe, OFlags::NONBLOCK).expect("the read end takes its flag");
            let mut bytes = Vec::new();
            assert!(
                pipe.read_to_end(&mut bytes).is_ok(),
                "{COUNT} carried: a write end stands open behind the receipt"
            );
            assert_eq!(bytes, through, "{COUNT} carried");
        }
        let slot = near.as_raw_fd();
        drop(near);
        assert!(
            closed(slot),
            "{COUNT} carried: the receipt's end stands open at the slot {slot}"
        );
    }
    let name = "a_receipt_takes_one_descriptor_and_closes_each_that_it_refuses";
    if leg_of(module_path!(), name, &["rows"]).is_none() {
        return;
    }
    row::<0>();
    row::<1>();
    row::<2>();
}

/// Where the process's standard input is closed, the helper's end of its socket pair takes the slot 0.
/// It keeps that slot until the handle is checked: [`Pinned::handed`] refuses an open of `/proc` that
/// returns 0. The end closes ahead of the limit, whose signal function finds the slot free.
#[test]
fn the_helper_s_end_keeps_the_slot_of_a_closed_standard_input_until_the_handle_is_checked() {
    let name =
        "the_helper_s_end_keeps_the_slot_of_a_closed_standard_input_until_the_handle_is_checked";
    if leg_of(module_path!(), name, &["closed"]).is_none() {
        return;
    }
    // SAFETY: no value of this process owns the descriptor 0.
    let shut = unsafe { libc::close(0) };
    assert_eq!(shut, 0, "premise: standard input closes");
    let mut command = Command::new("sleep");
    command.arg("5");
    let mut free = None;
    let ended = catch_unwind(AssertUnwindSafe(|| {
        finish_within(command, b"", Duration::ZERO, |_| free = Some(closed(0)))
    }));
    let ended = ended.map_err(|payload| payload.downcast_ref::<String>().cloned());
    assert_eq!(
        free,
        Some(true),
        "whether the limit's signal finds the slot 0 free; the call: {ended:?}"
    );
}

/// [`finish`] with `limit` in the place of [`LIMIT`] and `signal` in the place of [`kill_group`]: at
/// the limit `signal` takes the group's number, which is the child's id.
///
/// The child opens the helper's handle on itself ahead of its program ([`handing_itself`]). Behind
/// the spawn the helper takes that handle from the socket, [`Pinned::handed`] checks it against the
/// child's id, the helper closes its end of the socket, and [`held`] looks through the handle: no call
/// of the helper opens a process by its number. Where the child cannot open or send its handle, its
/// program does not start and the helper panics with the spawn's error. Where a signal ends the child
/// ahead of its send, or the check refuses the handle, as it refuses that of a child reaped by then,
/// the helper panics with the child's number and the error, and it waits for nothing from the child in
/// either case. There, and where that first look fails, the helper sends nothing and leaves the call's
/// processes to end by themselves. A pass of the loop polls the child, through the handle, only once
/// the writer and both readers have ended, and the loop ends at the poll that reaps the child. Until
/// then no call of the helper reaps it, and a poll that fails panics with its error: it finds no child
/// where the leader was reaped outside the helper. The pass reads the clock behind its poll, so a call
/// that has ended and is drained by the first pass at or behind the limit returns; the clock starts
/// behind the first look and the start of the three threads. A panic of the helper between its first
/// look and a release of the handle, as of a thread that does not start, of a failed poll or of a
/// signal function that panics, drops the handle armed: the drop tries a `SIGKILL` through the handle
/// and does not wait, so the entry of an unreaped leader stays with the test process until a wait
/// takes it; where the poll found the leader reaped, the send reaches no process. The helper's own
/// panics at the limit and its joins behind the loop come behind a release. At the limit [`held`]
/// looks first, and panics with the limit and the leader's number where the leader was reaped; where
/// that look fails with another error, it releases the handle and the helper leaves the call running.
/// Behind a look that finds the leader unreaped, whether it still runs or has ended, the helper calls
/// `signal`, sends the leader `SIGKILL` through the handle, also where `signal` reached nobody, and
/// waits for the leader through the handle with no limit of its own. It drops what the send and the
/// wait return. A leader that outlives the send holds the helper in that wait. If the wait returns,
/// with the leader's end or with an error, the helper panics with the same words and sends nothing
/// further. Behind that wait, and behind the poll that ends the loop, the helper releases the handle,
/// whose drop then sends nothing. The child is one that the test process does not trace: to the poll,
/// a traced child's stop reads as its end.
fn finish_within(
    mut command: Command,
    stdin: &[u8],
    limit: Duration,
    signal: impl FnOnce(u32),
) -> Output {
    let end = handing_itself(&mut command);
    let child = command
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the call starts");
    // The command holds the child's end of the socket pair. Behind its drop an empty pair ends the
    // receipt in one of two ways: with the end of the file where the child ended ahead of its send,
    // or with `WouldBlock` where a child that another thread forked still holds that end.
    drop(command);
    let group = child.id();
    // Where this process's standard input is closed, the end can stand at 0, and the check refuses an
    // open of `/proc` that returns 0. So the end keeps its slot until the check has returned.
    let handle = received(&end).and_then(|handle| Pinned::handed(group, handle));
    drop(end);
    let handle =
        handle.unwrap_or_else(|error| panic!("the leader {group} hands over no handle: {error}"));
    let handle = held(handle, "");
    // The standard child waits and kills by its number, so the helper keeps the handle and the
    // three pipes, and no standard child stands behind this line.
    let Child {
        stdin: input,
        stdout,
        stderr,
        ..
    } = child;
    let mut input = input.expect("standard input is a pipe");
    let bytes = stdin.to_vec();
    let writer = thread::spawn(move || {
        let _ = input.write_all(&bytes);
    });
    let drain = |mut stream: Box<dyn Read + Send>| {
        thread::spawn(move || {
            let mut bytes = Vec::new();
            stream.read_to_end(&mut bytes).expect("the stream reads");
            bytes
        })
    };
    let stdout = drain(Box::new(stdout.expect("a pipe")));
    let stderr = drain(Box::new(stderr.expect("a pipe")));
    let begun = Instant::now();
    let report = loop {
        // The poll reaps an ended child, and a reaped leader's number can name another group at the
        // limit, so no pass polls while the writer or a reader runs.
        let drained = writer.is_finished() && stdout.is_finished() && stderr.is_finished();
        if drained
            && let Some(report) = through(&handle, libc::WNOHANG).expect("the call is polled")
        {
            break report;
        }
        if begun.elapsed() >= limit {
            let past = format!("the call ran past {limit:?}");
            let handle = held(handle, &format!("{past}; "));
            signal(group);
            let _ = handle.signal(libc::SIGKILL);
            let _ = through(&handle, 0);
            handle.released();
            panic!("{past}");
        }
        thread::sleep(Duration::from_millis(5));
    };
    handle.released();
    writer.join().expect("the writer ends");
    Output {
        status: status(report),
        stdout: stdout.join().expect("standard output is drained"),
        stderr: stderr.join().expect("standard error is drained"),
    }
}

/// The limit that six cases give [`finish_within`]: the case of an ended leader, the case of the
/// helper's handle, the two cases of an entry at a stand-in's name, the case of a call that hangs
/// and the case of a member that the signal function spares. Each row of theirs that runs to it waits
/// for it once, and a stand-in's own steps, a shell's start and its writes, end well inside it.
const SHORT: Duration = Duration::from_secs(3);

/// The budget of [`waited`]'s poll, within which [`settled`] reads a leader that is about to end: a
/// stand-in's leader, whose steps take milliseconds, or one that `SIGKILL` was sent to. It is a
/// budget and no cutoff: the poll checks it only behind a try that failed and pauses for 50
/// milliseconds at most ahead of the next, so its last try can come one pause behind the budget's
/// end, and that try decides.
const PROMPT: Duration = push::LIMIT;

/// More bytes than a pipe takes while nobody reads it: a pipe holds sixteen pages, a mebibyte
/// where a page is 64 KiB.
const FULL: usize = 2 << 20;

/// The entry of a stand-in's environment that names its case's tree. [`Pinned::carrying`] takes a
/// process as the case's own by it.
const TOKEN: &str = "LAUNCHER_CASE_TREE";

/// A leader that ends while a process outside its group holds a stream of the call open. Job
/// control (`set -m`) makes the sleeper a job in a process group of its own. The job keeps the
/// leader's standard input, and a row puts in the place of `@REST@` the redirections that take from
/// the job each output stream it is not to hold. The leader writes the sleeper's id to the
/// descriptor whose number is `$1`, the write end that [`handing`] gives it, and ends with status 0:
/// the write opens no name. The sleeper starts with that descriptor closed, so it holds no end of
/// the pipe while it sleeps. A sleeper that no case ends runs for a minute.
const LEAVER: &str = r#"set -m; eval "sleep 60 @REST@ $1>&- &"; echo "$!" >&"$1""#;

/// [`LEAVER`] with job control off, so that the sleeper stays in the leader's group, with
/// `/dev/null` on its standard input. The leader also writes its own id, which is its group's
/// number, to its standard output before it ends.
const STAYER: &str = r#"eval "sleep 60 @REST@ $1>&- &"; echo "$!" >&"$1"; echo "$$""#;

/// What one `waitid` call reads of the process of an id where the calling thread is that process's
/// parent or traces it: a child that the thread started, or another process that [`through`]
/// lists. The call neither blocks nor takes the process's status, so a later wait reads what it
/// would have read without the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leader {
    /// No terminal report stands for the child: it runs, or it stands stopped, under a tracer or
    /// not.
    Running,
    /// The child has ended with this `si_code` and `si_status`, and no wait has taken them. Until one
    /// does, the child keeps its number, and so does the group it leads.
    Unreaped(i32, i32),
    /// The calling thread is the parent of no process of the id and traces none. For a child that
    /// this thread started, the kernel or a wait took its status, and the kernel may give the
    /// number to another process or group. The id of a process whose parent is another thread, and
    /// that this thread does not trace, reads the same.
    Reaped,
}

/// Reads the child `id` as [`Leader`] states. `__WNOTHREAD` holds the read to the processes whose
/// parent is the calling thread or that it traces, which [`through`] lists: a number that the
/// kernel has given to a process outside them reads [`Leader::Reaped`], and a number that it has
/// given to another of them reads as that process. Only a report of an exit, a kill or a dump
/// reads [`Leader::Unreaped`]: the report of a stop, which a tracer gets of its child, reads
/// [`Leader::Running`].
///
/// # Panics
///
/// `waitid` fails for another reason than a missing child.
fn leader(id: u32) -> Leader {
    match report(id, libc::WEXITED | libc::WNOWAIT | libc::__WNOTHREAD) {
        Ok(Some((code @ (libc::CLD_EXITED | libc::CLD_KILLED | libc::CLD_DUMPED), status))) => {
            Leader::Unreaped(code, status)
        }
        Ok(_) => Leader::Running,
        Err(error) if error.raw_os_error() == Some(libc::ECHILD) => Leader::Reaped,
        Err(error) => panic!("the child {id} is read: {error}"),
    }
}

/// Reads the child `id` until a read finds that it no longer runs or the budget of [`PROMPT`] is
/// used up, and gives the last read.
fn settled(id: u32) -> Leader {
    let mut read = Leader::Running;
    waited(|| {
        read = leader(id);
        read != Leader::Running
    });
    read
}

/// Gives `command` the number of the descriptor `end` as its next argument and holds `end` open
/// across its exec. `command` keeps `end` until it is dropped.
fn inheriting(command: &mut Command, end: impl AsRawFd + Send + Sync + 'static) {
    command.arg(end.as_raw_fd().to_string());
    // SAFETY: between fork and exec the child reads the number of `end`, a pipe's end or the number
    // itself, and makes the one `fcntl` call, which is async-signal-safe. The closure allocates
    // nothing and takes no lock.
    unsafe {
        command.pre_exec(
            move || match libc::fcntl(end.as_raw_fd(), libc::F_SETFD, 0) {
                -1 => Err(io::Error::last_os_error()),
                _ => Ok(()),
            },
        );
    }
}

/// The read end of a pipe over which a stand-in hands its case one process id, and the bytes that
/// reads have taken from it.
struct Ids {
    pipe: io::PipeReader,
    taken: Vec<u8>,
}

impl Ids {
    /// Makes the pipe and returns it with its write end. A read waits for nothing: where the pipe
    /// holds no byte it fails or finds the pipe's end.
    fn new() -> (Self, io::PipeWriter) {
        let (pipe, sink) = io::pipe().expect("the case makes its pipe");
        fcntl_setfl(&pipe, OFlags::NONBLOCK).expect("the read end takes its flag");
        let taken = Vec::new();
        (Self { pipe, taken }, sink)
    }

    /// The process id that was written to the pipe with a line feed behind it. The line feed ends
    /// the line, so an id that is read with it is whole, and a read that meets a part of the line
    /// keeps that part for the next. An empty pipe whose write end is open ends a read with
    /// `WouldBlock`, which fails nothing by itself.
    ///
    /// # Errors
    ///
    /// The read fails otherwise, or the bytes that this read and the ones ahead of it took are no such
    /// line.
    fn read(&mut self) -> io::Result<libc::pid_t> {
        let read = match self.pipe.read_to_end(&mut self.taken) {
            Err(error) if error.kind() != io::ErrorKind::WouldBlock => return Err(error),
            read => read,
        };
        std::str::from_utf8(&self.taken)
            .ok()
            .and_then(|id| id.strip_suffix('\n'))
            .and_then(|id| id.parse().ok())
            .ok_or_else(|| {
                let taken = &self.taken;
                let what = format!("the pipe gave {taken:?}, which is no process id: {read:?}");
                io::Error::new(io::ErrorKind::InvalidData, what)
            })
    }
}

/// Makes the pipe over which a stand-in that `command` starts hands its case one process id. The
/// write end is the next argument of `command`, by [`inheriting`].
fn handing(command: &mut Command) -> Ids {
    let (ids, sink) = Ids::new();
    inheriting(command, sink);
    ids
}

/// Pins the process whose id a stand-in of `tree` wrote to the pipe of `ids`, as [`Ids::read`] gives
/// it, once that process's environment names the tree under [`TOKEN`].
///
/// # Errors
///
/// The errors of [`Ids::read`], or [`Pinned::carrying`] refuses the process.
fn published(tree: &Tree, ids: &mut Ids) -> io::Result<Pinned> {
    Pinned::carrying(ids.read()?, TOKEN, tree.root.as_os_str())
}

/// A shell may write an id and its line feed apart, and a poll can fall between two writes. A
/// reader that drops what it took ahead of the line's end reads no id here, or another.
#[test]
fn an_id_that_comes_in_parts_is_read_whole() {
    let (mut ids, mut sink) = Ids::new();
    let flags = fcntl_getfl(&ids.pipe).expect("the read end has its flags");
    assert!(
        flags.contains(OFlags::NONBLOCK),
        "a read of the empty pipe would wait for this thread, which holds the write end: {flags:?}"
    );
    for part in ["", "12", "34"] {
        sink.write_all(part.as_bytes())
            .expect("the pipe takes the part");
        assert!(ids.read().is_err(), "{part:?}: a line with no end is no id");
    }
    sink.write_all(b"\n").expect("the pipe takes the line feed");
    assert_eq!(ids.read().ok(), Some(1234));
}

/// A read that fails gives its own error and no id, also where the bytes that were taken ahead of it are
/// a whole line. The pipe's write end stands in the place of its read end here, so the read fails with
/// `EBADF`. In the case above the last read meets an empty pipe, and it gives the id.
#[test]
fn a_read_of_the_pipe_that_fails_gives_its_error_and_no_id() {
    let (mut ids, sink) = Ids::new();
    (ids.pipe, ids.taken) = (OwnedFd::from(sink).into(), b"1234\n".to_vec());
    let read = ids.read().map_err(|error| error.raw_os_error());
    assert_eq!(read, Err(Some(libc::EBADF)));
}

/// The signals that were sent to the process `pid` as a whole and that it has not acted on, a bit
/// for each: the set that `/proc` shows as `ShdPnd`. A `SIGKILL` stands in it from its send, also
/// behind the end of the process, until a wait takes that process's status.
///
/// # Errors
///
/// The record of the process does not read or holds no such set.
fn pending(pid: libc::pid_t) -> io::Result<u64> {
    let status = fs::read_to_string(format!("/proc/{pid}/status"))?;
    status
        .lines()
        .find_map(|line| line.strip_prefix("ShdPnd:"))
        .and_then(|set| u64::from_str_radix(set.trim(), 16).ok())
        .ok_or_else(|| {
            let what = format!("the process {pid} shows no set of pending signals");
            io::Error::new(io::ErrorKind::InvalidData, what)
        })
}

/// Ends `process` by `SIGKILL` through its pin and polls until it has ended, within the budget of
/// [`waited`]. The parent of an orphan is the nearest subreaper above it, and cases of other
/// modules make the test process one: [`collected`] then takes the ended orphan's status through the
/// pin, which names that process alone, so that no entry of it is left. Where another process is
/// the parent, the entry stands until that parent's own wait. `adopted` says which of the two the
/// caller read.
///
/// # Panics
///
/// The send fails, no process takes the signal, the poll's last read still finds the process
/// running, or the status is taken where `adopted` is false or left where it is true.
fn killed(process: &Pinned, adopted: bool) {
    let took = process.signal(libc::SIGKILL);
    assert!(
        took.expect("the process is signalled"),
        "the process {} stands ahead of its SIGKILL",
        process.pid
    );
    assert!(
        waited(|| process.ended()),
        "the process {} runs on behind its SIGKILL",
        process.pid
    );
    assert_eq!(
        collected(process),
        adopted,
        "the test process takes the status of the process {} where it is its parent",
        process.pid
    );
}

/// The limit's group signal finds an ended leader unreaped. The leader of [`LEAVER`] ends at once
/// while its sleeper, outside the leader's group, holds open the stream that one of the helper's
/// three threads waits on, so that thread runs to the limit: the writer, on a pipe that is full and
/// that nobody reads, or the reader of one output stream. A helper that leaves its loop while that
/// thread runs returns from the call once the sleeper has ended, and the row fails on that return.
/// The signal function reads the leader ahead of the signal, once the leader has ended. A leader
/// that a pass of the loop has reaped reads [`Leader::Reaped`]: its number no longer names the
/// call's group, so the function sends no signal then. A leader that still runs at the limit is
/// unreaped under any order of the loop: the function reads it within the budget of [`PROMPT`], the
/// row passes where a read finds it ended, and a last read that still finds it running fails the
/// row. The read asks, by the leader's number, for a process whose parent is the calling thread or
/// that it traces. An unreaped leader keeps the number, so the read is the leader's own; a reaped
/// leader's number reads `Reaped` unless the kernel has given it to another such process since.
#[test]
fn an_ended_leader_is_unreaped_when_the_limit_signals_its_group() {
    let full = vec![b'x'; FULL];
    ended_leaders(
        &Tree::new(workflow_text("\n").as_bytes()),
        &[
            ("the writer runs", ">/dev/null 2>&1", &full),
            ("the reader of standard output runs", "2>/dev/null", b""),
            ("the reader of standard error runs", ">/dev/null", b""),
        ],
    );
}

/// Makes `rows` of the case above over `tree`, each with the thread that runs to the limit, the
/// redirections of the sleeper and the bytes of the call's standard input.
fn ended_leaders(tree: &Tree, rows: &[(&str, &str, &[u8])]) {
    for &(runs, rest, stdin) in rows {
        let mut command = Command::new(bash());
        command
            .args(["-c", &LEAVER.replace("@REST@", rest), "bash"])
            .current_dir(tree.at("caller"))
            .env_clear()
            .env("PATH", PATH_TAIL)
            .env(TOKEN, &tree.root);
        let mut ids = handing(&mut command);
        let mut seen = None;
        let ended = catch_unwind(AssertUnwindSafe(|| {
            finish_within(command, stdin, SHORT, |group| {
                let read = settled(group);
                seen = Some((group, read));
                if read != Leader::Reaped {
                    kill_group(group);
                }
            })
        }));
        // The pin stands ahead of the assertions, and its drop ends the sleeper where one fails.
        let sleeper = published(tree, &mut ids);
        let payload = match ended {
            Err(payload) => payload,
            Ok(output) => {
                panic!("{runs}: the call ended with no panic: {output:?}; the sleeper: {sleeper:?}")
            }
        };
        let sleeper =
            sleeper.unwrap_or_else(|error| panic!("{runs}: the sleeper is not pinned: {error}"));
        assert_eq!(
            payload.downcast_ref::<String>().map(String::as_str),
            Some(format!("the call ran past {SHORT:?}").as_str()),
            "{runs}"
        );
        let (group, read) =
            seen.unwrap_or_else(|| panic!("{runs}: the limit calls the signal function"));
        assert_eq!(
            read,
            Leader::Unreaped(libc::CLD_EXITED, 0),
            "{runs}: the leader {group} at the group signal"
        );
        let stat = Stat::read(sleeper.pid)
            .unwrap_or_else(|error| panic!("{runs}: the sleeper's record: {error}"))
            .unwrap_or_else(|| panic!("{runs}: the sleeper has no record"));
        assert_ne!(
            i64::from(stat.group),
            i64::from(group),
            "{runs}: the sleeper left the leader's group"
        );
        assert!(
            !sleeper.ended(),
            "{runs}: the group signal leaves the sleeper running"
        );
        assert_eq!(
            leader(group),
            Leader::Reaped,
            "{runs}: the helper waits for the ended leader {group} ahead of its panic"
        );
        killed(
            &sleeper,
            i64::from(stat.parent) == i64::from(std::process::id()),
        );
    }
}

/// The environment variable that names the row of the case below that a run of the test executable
/// makes in a process of its own.
const ROW: &str = "KESTRIKE_LAUNCHER_HANDLE_ROW";

/// Installs on the calling thread a filter that reports each call of number `call`, and returns
/// the count of the calls it has met. `answer` gives the response for a call's index. The
/// listener answers a call only behind its count of it, so a count that is read behind a call's
/// return holds that call. The listener answers for 30 seconds behind the installation: a call
/// that it no longer answers fails and is not counted, so each row makes a call of its own behind
/// the helper's return, whose count shows that the listener still answered. The filter covers the
/// calling thread and each thread and process that the thread starts behind the installation.
fn counting(
    call: libc::c_long,
    answer: impl Fn(usize) -> libc::seccomp_notif_resp + Send + 'static,
) -> Arc<AtomicUsize> {
    let met = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&met);
    drop(answering(call, move |index| {
        count.store(index + 1, Ordering::SeqCst);
        answer(index)
    }));
    met
}

/// The rows of the case below, each with the name that a run of its own carries under [`ROW`].
const ROWS: [(&str, fn()); 6] = [
    ("the leader's handle", the_leader_opens_the_handle),
    ("kills", kills_through_the_handle),
    ("waits", waits_through_the_handle),
    ("waits by the handle", waits_name_the_handle),
    ("first look", || a_first_look_that_fails(libc::ECHILD)),
    ("first look, another error", || {
        a_first_look_that_fails(libc::EPERM)
    }),
];

/// The leader makes the one open of a pidfd in a call of [`finish_within`], which kills and waits
/// through its handle and sends nothing where a look through it fails. Each row reads the calls of
/// one number through a filter on the helper's thread. A thread's filters take one listener, so the
/// case makes each row in a run of the test executable of its own and requires that the run passes:
/// there the filter meets the calls of that row alone, the helper's and the row's own behind them.
#[test]
fn the_helper_kills_and_waits_through_its_handle_and_sends_nothing_where_a_look_finds_no_child() {
    let Some(row) = std::env::var_os(ROW) else {
        let name = stringify!(
            the_helper_kills_and_waits_through_its_handle_and_sends_nothing_where_a_look_finds_no_child
        );
        let executable = std::env::current_exe().expect("the test executable has a path");
        for (row, _) in ROWS {
            let mut again = Command::new(&executable);
            again
                .args(["--exact", &crate::case_id(module_path!(), name)])
                .args(["--nocapture", "--test-threads=1"])
                .env(ROW, row);
            let output = finish(again, b"");
            let passed =
                String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed;");
            assert!(output.status.success() && passed, "{row}: {output:?}");
        }
        return;
    };
    let made = ROWS.iter().find(|(name, _)| row.to_str() == Some(*name));
    let (_, run) = made.unwrap_or_else(|| panic!("{row:?} names no row of the case"));
    run();
}

/// The row of the handle's maker. The filter reports each open of a pidfd in the helper's call. There
/// is one, and the process that it names made it: the leader, whose id the call's output holds. So
/// neither the helper's thread nor a thread that it starts opens the leader by its number. The row
/// shows who made each open, and not which descriptor the helper then uses. Where another process
/// than the named one makes an open, the listener lets it run only behind the report that the leader
/// ended by itself with status 7, which reaps it: at such an open the leader's number is free. Without
/// that report the listener refuses the open, and the row fails by the missing premise. The helper
/// returns the leader's own status, so no other wait has taken it. Behind the helper's return the row
/// opens a pidfd on its own process, and the listener must report that open too: a listener that had
/// ended by then could have missed an open of the helper's.
fn the_leader_opens_the_handle() {
    let own = std::process::id();
    let (tell, told) = std::sync::mpsc::channel();
    drop(hearing(
        libc::SYS_pidfd_open,
        move |_, [named, _], thread| {
            let named = u32::try_from(named).expect("a process id fits 32 bits");
            let mut end = Ok(None);
            if ![thread, own].contains(&named) {
                waited(|| {
                    end = report(named, libc::WEXITED);
                    !matches!(end, Ok(None))
                });
                if !matches!(end, Ok(Some((libc::CLD_EXITED, 7)))) {
                    let _ = tell.send(Err(format!(
                        "the process {named} ends by itself with status 7 and is reaped ahead of its open by the thread {thread}: {end:?}"
                    )));
                    return failure(libc::EPERM);
                }
            }
            let _ = tell.send(Ok((named, thread)));
            continued()
        },
    ));
    let mut command = Command::new(bash());
    command.args(["-c", r#"echo "$$"; exit 7"#]).env_clear();
    let ended = catch_unwind(AssertUnwindSafe(|| {
        finish_within(command, b"", LIMIT, |group| {
            panic!("the limit of {LIMIT:?} signals the group {group}")
        })
    }));
    let last = pidfd_open(getpid(), PidfdFlags::empty()).map(drop);
    // SAFETY: `gettid` has no precondition.
    let thread = u32::try_from(unsafe { libc::gettid() }).expect("a thread's id is positive");
    let ended = ended.map_err(|payload| payload.downcast_ref::<String>().cloned());
    let mut opens = told
        .try_iter()
        .collect::<Result<Vec<_>, String>>()
        .unwrap_or_else(|missing| panic!("premise: {missing}; the call: {ended:?}"));
    assert_eq!(
        (last, opens.pop()),
        (Ok(()), Some((own, thread))),
        "the row's own open behind the helper's return, and the last open that the listener reports"
    );
    assert!(
        opens.iter().all(|(named, thread)| named == thread),
        "each process opens a pidfd on itself alone; the process that each open names, and the thread that made it: {opens:?}; the call: {ended:?}"
    );
    let output = ended.expect("the call returns");
    let leader = text(&output.stdout).trim_end().parse();
    let leader: u32 = leader.expect("the leader writes its id");
    assert_eq!(
        (opens, output.status.code()),
        (vec![(leader, leader)], Some(7)),
        "the opens of the helper's call, each with the process that it names and the thread that made it, and the status of the leader {leader}"
    );
}

/// The row of the `kill` calls. At its limit the helper sends nothing by the number of a leader
/// that another wait has taken: it calls no signal function, its panic names the limit and that
/// leader, and its thread makes no `kill` call. The panic comes no sooner than the limit, on the
/// row's clock, which starts ahead of the call. The leader of [`LEAVER`] reads its standard input
/// to the end, which the helper's writer gives it behind the helper's first look, writes its own
/// id and ends, while its sleeper holds the call's standard output open, so the call runs to
/// [`SHORT`]. Another thread reads the id, pins the leader, which the helper holds unreaped, and
/// waits until the pin shows that the leader has ended. It then makes the wait of a case that
/// saved a group's number: [`push::group_alive`] takes the ended leader's status and reads its
/// group as gone, since the sleeper leads a group of its own. The row holds the end of that wait
/// under [`SHORT`] on a clock that starts ahead of the call, so a host too slow for it fails the
/// row on that premise.
///
/// The filter refuses each `kill` call that it reports, so that such a call reaches no process
/// that has since got the number. The other thread starts ahead of the installation, the signal
/// function records its call and starts no `kill` program, and the stand-in's shell and its
/// `sleep` make no `kill` call. Behind the helper's return the row makes one such call of its
/// own, which the count must show. The process also makes itself the reaper of its orphans, so it
/// takes the status of the sleeper that it ends and leaves no entry of it to the process above.
///
/// A second call holds the other branch of the limit, under the same filter: its leader still
/// runs at a limit of zero. The limit calls the signal function, the helper kills the leader
/// through its handle and waits for it, so the panic keeps its standing words, the filter meets
/// no `kill` call, and behind the panic the calling thread has no such child. The leader ends by
/// itself after five seconds, so a helper whose kill the filter refuses still returns inside the
/// outer run's limit and fails the row by its count.
fn kills_through_the_handle() {
    push::subreaper();
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let leaver = LEAVER.replace("@REST@", "2>/dev/null $2>&-");
    let mut command = Command::new(bash());
    command
        .args([
            "-c",
            &format!(r#"{leaver}; read -r; echo "$$" >&"$2""#),
            "bash",
        ])
        .current_dir(tree.at("caller"))
        .env_clear()
        .env("PATH", PATH_TAIL)
        .env(TOKEN, &tree.root);
    let (mut sleeper, mut leader) = (handing(&mut command), handing(&mut command));
    let begun = Instant::now();
    let mut signalled = None;
    let (ended, took, planted, met) = thread::scope(|scope| {
        let other = scope.spawn(|| {
            let mut read = None;
            waited(|| {
                read = leader.read().ok();
                read.is_some()
            });
            let leader = read?;
            let pin = Pinned::unreaped(u32::try_from(leader).ok()?);
            let gone = waited(|| pin.ended()) && !push::group_alive(leader);
            pin.released();
            Some((leader, gone, begun.elapsed()))
        });
        let met = counting(libc::SYS_kill, |_| failure(libc::EPERM));
        let ended = catch_unwind(AssertUnwindSafe(|| {
            finish_within(command, b"", SHORT, |group| signalled = Some(group))
        }));
        (ended, begun.elapsed(), other.join().ok().flatten(), met)
    });
    let own = libc::pid_t::try_from(std::process::id()).expect("a process id fits pid_t");
    // The `kill` calls that the filter has met behind the first `from`, whether it refuses one of
    // the row's own, and its count behind that one.
    let calls = |from: usize| {
        let count = || met.load(Ordering::SeqCst) - from;
        (count(), !push::alive(own), count())
    };
    let taken = calls(0);
    let mut hang = Command::new(bash());
    hang.args(["-c", "exec sleep 5"])
        .env_clear()
        .env("PATH", PATH_TAIL);
    let mut reached = None;
    let hung = catch_unwind(AssertUnwindSafe(|| {
        finish_within(hang, b"", Duration::ZERO, |group| reached = Some(group))
    }));
    let unreaped = calls(taken.2);
    // The pin stands ahead of the assertions, and its drop ends the sleeper where one fails.
    let sleeper = published(&tree, &mut sleeper);
    let payload = match ended {
        Err(payload) => payload,
        Ok(output) => panic!("the call ended with no panic: {output:?}; the sleeper: {sleeper:?}"),
    };
    let (leader, gone, at) = planted.expect("premise: the other thread reads and pins the leader");
    assert!(
        gone && at < SHORT,
        "premise: the wait reads the group of the ended leader {leader} as gone ({gone}), {at:?} behind the call's start and ahead of the limit of {SHORT:?}"
    );
    // The premises stand ahead of this pin's check: a host too slow for the stand-in to write the
    // sleeper's id inside the limit fails by a premise's name.
    let sleeper = sleeper.unwrap_or_else(|error| panic!("the sleeper is not pinned: {error}"));
    assert_eq!(
        signalled, None,
        "the limit calls no signal function for the leader {leader}, which another wait took"
    );
    let tail = format!("the leader {leader} was reaped outside the helper, which sends no signal");
    assert_eq!(
        payload.downcast_ref::<String>().map(String::as_str),
        Some(format!("the call ran past {SHORT:?}; {tail}").as_str())
    );
    assert!(
        took >= SHORT,
        "the helper's panic for the leader {leader} comes {took:?} behind the call's start, at its limit of {SHORT:?} and no sooner"
    );
    assert_eq!(
        taken,
        (0, true, 1),
        "the `kill` calls that the filter met in the helper's call, whether it refuses one of the case's own, and the calls it has then met"
    );
    let hung = hung
        .err()
        .and_then(|payload| payload.downcast_ref::<String>().cloned());
    assert_eq!(
        (hung.as_deref(), unreaped, reached.map(self::leader)),
        (
            Some(format!("the call ran past {:?}", Duration::ZERO).as_str()),
            (0, true, 1),
            Some(Leader::Reaped)
        ),
        "the panic of a call whose leader runs at the limit, the `kill` calls of that call with one of the row's own behind them, and the leader behind the panic"
    );
    killed(&sleeper, true);
}

/// The row of the waits. Over a call that runs shell builtins alone, the helper's thread and the
/// call's shell make no `wait4` call, the call by which the standard child polls and waits: the
/// helper's waits go through its handle by `waitid`. The filter lets each `wait4` call run. A
/// second call holds the limit's wait under the same count: its leader still runs at a limit of
/// zero, the helper kills it through the handle and waits for it, and up to the panic the filter
/// has met no `wait4` call, while the calling thread then has no such child. Behind both calls
/// the row runs a shell by the standard library, under a cleared environment, whose wait the
/// count must show.
fn waits_through_the_handle() {
    let met = counting(libc::SYS_wait4, |_| continued());
    let mut command = Command::new(bash());
    command
        .args(["-c", "echo early; exit 7"])
        .env_clear()
        .env("PATH", PATH_TAIL);
    let output = finish_within(command, b"", LIMIT, |group| {
        panic!("the limit of {LIMIT:?} signals the group {group}")
    });
    let made = met.load(Ordering::SeqCst);
    let mut hang = Command::new(bash());
    hang.args(["-c", "exec sleep 5"])
        .env_clear()
        .env("PATH", PATH_TAIL);
    let mut reached = None;
    let hung = catch_unwind(AssertUnwindSafe(|| {
        finish_within(hang, b"", Duration::ZERO, |group| reached = Some(group))
    }));
    let at_the_limit = met.load(Ordering::SeqCst);
    let ran = Command::new(bash())
        .args(["-c", ":"])
        .env_clear()
        .env("PATH", PATH_TAIL)
        .stdin(Stdio::null())
        .status();
    assert_eq!(
        (
            output.status.code(),
            made,
            ran.is_ok_and(|status| status.success()),
            met.load(Ordering::SeqCst) > made
        ),
        (Some(7), 0, true, true),
        "the call's exit code, the `wait4` calls of the helper's call, and whether a shell of the row's own ran and its wait was counted"
    );
    let hung = hung
        .err()
        .and_then(|payload| payload.downcast_ref::<String>().cloned());
    assert_eq!(
        (hung.as_deref(), at_the_limit, reached.map(leader)),
        (
            Some(format!("the call ran past {:?}", Duration::ZERO).as_str()),
            0,
            Some(Leader::Reaped)
        ),
        "the panic of a call whose leader runs at the limit, the `wait4` calls that the filter had met at that panic, and the leader behind it"
    );
}

/// Marks the open file of the descriptor `number`, and returns whether an earlier call had marked it
/// or `None` where the file takes no mark. The mark is the process that the file would send its signals
/// for input and output to, here the test process. A duplicate of the descriptor shows the mark, and
/// another open of the same process does not, also where it got the number of a descriptor that was
/// closed. The file is not set to send such signals, so the mark changes nothing for the helper.
fn marked(number: u64) -> Option<bool> {
    let number = libc::c_int::try_from(number).ok()?;
    let own = libc::c_int::try_from(std::process::id()).ok()?;
    // SAFETY: both calls take their arguments by value.
    let (found, set) = unsafe {
        (
            libc::fcntl(number, libc::F_GETOWN, 0),
            libc::fcntl(number, libc::F_SETOWN, own),
        )
    };
    (set == 0).then_some(found == own)
}

/// The row of the waits' names. Each `waitid` call of the helper names its process by a pidfd,
/// the helper's handle, and none names the leader by its number: the look and the poll of a call
/// that returns, and the two looks and the wait of a call whose leader still runs at a limit of
/// zero. A wait by the number has the same answer as one through the handle while the number is
/// the leader's, and so has a wait through a pidfd that is opened by the number right ahead of it,
/// so the row reads how each call names its process and, by [`marked`], through which open file:
/// every wait of one call of the helper goes through the file of its first look. The filter reports
/// each `waitid` call of the helper's thread and of each thread and process that the thread starts,
/// and the listener takes the call's first two arguments, the kind of the id and the id, and the
/// thread that made it from the kernel's notice of that call, and lets the call run. Behind both
/// calls the row reads the second leader by its number, with [`leader`], and the listener must read
/// that one call as a call of the row's thread by a process's number.
fn waits_name_the_handle() {
    let handle = u64::from(libc::P_PIDFD);
    let (tell, told) = std::sync::mpsc::channel();
    drop(hearing(libc::SYS_waitid, move |_, [kind, id], thread| {
        let met = (kind == handle).then(|| marked(id)).flatten();
        let _ = tell.send((kind, met, thread));
        continued()
    }));
    let heard = || told.try_iter().collect::<Vec<_>>();
    let mut command = Command::new(bash());
    command
        .args(["-c", "echo early; exit 7"])
        .env_clear()
        .env("PATH", PATH_TAIL);
    let output = finish_within(command, b"", LIMIT, |group| {
        panic!("the limit of {LIMIT:?} signals the group {group}")
    });
    let returned = heard();
    let mut hang = Command::new(bash());
    hang.args(["-c", "exec sleep 5"])
        .env_clear()
        .env("PATH", PATH_TAIL);
    let mut reached = None;
    let hung = catch_unwind(AssertUnwindSafe(|| {
        finish_within(hang, b"", Duration::ZERO, |group| reached = Some(group))
    }));
    let calls = [
        ("returns", returned),
        ("has its leader running at the limit", heard()),
    ];
    let behind = reached.map(leader);
    let own = heard();
    // SAFETY: `gettid` has no precondition.
    let thread = u32::try_from(unsafe { libc::gettid() }).expect("a thread's id is positive");
    let hung = hung
        .err()
        .and_then(|payload| payload.downcast_ref::<String>().cloned());
    assert_eq!(
        (output.status.code(), hung.as_deref(), behind),
        (
            Some(7),
            Some(format!("the call ran past {:?}", Duration::ZERO).as_str()),
            Some(Leader::Reaped)
        ),
        "premise: the first call's exit code, the panic of the call whose leader runs at the limit, and that leader behind the panic"
    );
    for (call, waits) in calls {
        let mut each = waits.iter().enumerate();
        assert!(
            waits.len() > 1 && each.all(|(at, wait)| *wait == (handle, Some(at > 0), thread)),
            "in the helper's call that {call}, the thread {thread} makes each `waitid` call by the kind {handle}, a pidfd, and all through the open file of the first; each call's kind, whether an earlier one named its open file, and its thread: {waits:?}"
        );
    }
    assert_eq!(
        own,
        [(u64::from(libc::P_PID), None, thread)],
        "the kind of the row's own read of a leader by its number, with the row's thread"
    );
}

/// Ends the process of `pin` by `SIGKILL` through the pin and takes its status. Nothing goes
/// through the pin until a look through it has answered for a process whose parent is the calling
/// thread or that the thread traces, as [`held`] looks for the helper: a helper under test can
/// have taken the process that the row pinned. Returns the signals that stood sent to the process
/// behind the look and ahead of the kill, as [`pending`] reads them, and the report of its end.
///
/// # Errors
///
/// The look's error, which is `ECHILD` for a process that the look does not answer for: the pin
/// is then released, so its drop sends nothing. Behind the look, the error of the read, of the
/// send or of the wait; no wait follows a send that fails.
fn ended_behind_a_look(pin: Pinned) -> io::Result<(u64, Option<(i32, i32)>)> {
    if let Err(error) = through(&pin, libc::WNOWAIT | libc::WNOHANG) {
        pin.released();
        return Err(error);
    }
    let sent = pending(pin.pid);
    let report = pin.signal(libc::SIGKILL).and_then(|_| through(&pin, 0));
    pin.released();
    Ok((sent?, report?))
}

/// The rows of the first look. The filter holds the first `waitid` call of the helper's thread,
/// which is the helper's look right behind the receipt of its handle, the pidfd that the leader
/// opened on itself, and behind its check by [`Pinned::handed`], until the leader has written
/// its id, and pins the leader there: while the helper's thread stands in that look the leader is
/// unreaped, so the number that it wrote names it. The filter then interrupts that call, answers
/// the helper's second try with `errno`, and lets each later call run. The helper makes the
/// interrupted look again, releases the handle and panics, and it sends the leader nothing. For
/// "no such child" the panic holds the words of a leader that was reaped outside the helper, with
/// nothing ahead of them; for another error it names the look and the error. The leader writes
/// its id, closes its output streams and sleeps, so a helper that makes no first look polls it
/// behind that write and meets the same answers there, and a helper that signals the leader at
/// the refused look signals one that the row has pinned. Behind the panic no signal stands sent
/// to the leader, and the leader runs until the row ends it through its pin:
/// [`ended_behind_a_look`] reads both, and it sends nothing to a process that is no child of the
/// row's thread, which the row holds by its own process.
///
/// The rows hold no marker file: the leader writes its id to a pipe that the row made ahead of the
/// spawn, whose write end it inherits under that end's number, and the filter reads it there. The
/// leader closes that descriptor ahead of its `exec`, so the filter's read meets the pipe's end
/// once the leader has become the sleeper, whether it wrote its id or not.
fn a_first_look_that_fails(errno: libc::c_int) {
    let (ids, sink) = io::pipe().expect("the row makes its pipe");
    let (inherited, mut sink) = (sink.as_raw_fd(), Some(sink));
    let (hand, pinned) = std::sync::mpsc::channel();
    drop(answering(libc::SYS_waitid, move |index| match index {
        0 => {
            // The helper's thread stands in its first look, so the leader is unreaped and the
            // number that it wrote names it: the pin that is opened here is the leader's.
            drop(sink.take());
            let mut id = String::new();
            let _ = io::BufRead::read_line(&mut io::BufReader::new(&ids), &mut id);
            let pin = id.strip_suffix('\n').and_then(|id| id.parse().ok());
            let _ = hand.send(pin.map(Pinned::unreaped));
            failure(libc::EINTR)
        }
        1 => failure(errno),
        _ => continued(),
    }));
    let mut command = Command::new(bash());
    command
        .args([
            "-c",
            r#"echo "$$" >&"$1"; eval "exec $1>&-"; exec sleep 30 > /dev/null 2>&1"#,
            "bash",
        ])
        .env_clear()
        .env("PATH", PATH_TAIL);
    inheriting(&mut command, inherited);
    let ended = catch_unwind(AssertUnwindSafe(|| {
        finish_within(command, b"", LIMIT, |group| {
            panic!("the limit of {LIMIT:?} signals the group {group}")
        })
    }));
    let pin = pinned.try_recv().ok().flatten();
    let pin = pin.expect("premise: the leader writes its id, and the listener pins it there");
    let id = pin.pid;
    let taken = ended_behind_a_look(pin).map_err(|error| error.to_string());
    let said = ended
        .err()
        .and_then(|payload| payload.downcast_ref::<String>().cloned());
    let tail = match errno {
        libc::ECHILD => {
            format!("the leader {id} was reaped outside the helper, which sends no signal")
        }
        _ => format!(
            "the look at the leader {id}: {}",
            io::Error::from_raw_os_error(errno)
        ),
    };
    assert_eq!(said.as_deref(), Some(tail.as_str()));
    assert_eq!(
        taken,
        Ok((0, Some((libc::CLD_KILLED, libc::SIGKILL)))),
        "the signals that stand sent to the leader {id} behind the helper's panic, and the report of its end by the row's own signal"
    );
    assert_eq!(
        ended_behind_a_look(Pinned::unreaped(std::process::id()))
            .map_err(|error| error.raw_os_error()),
        Err(Some(libc::ECHILD)),
        "the row's kill reaches no process that is no child of its thread: the row's own process"
    );
}

/// A call that hangs ends in the limit's kill and panic: a call that holds its output streams, and
/// a call that has closed them. With the streams closed the helper's three threads have ended, so
/// each pass polls the child, and the limit ends that call as it ends the first. The signal function
/// reads the leader as running, signals its group and reads the leader again until a read finds it
/// ended, within the budget of [`PROMPT`], and a last read that still finds it running fails the
/// row: the status names `SIGKILL`, so the signal ended the leader and its own minute did not.
/// Behind the panic the calling thread has no such child: a wait of the helper took the status of
/// the leader.
///
/// The case reads the time of the signal function's call on a clock of its own, which starts ahead
/// of the call's spawn; the helper's clock starts behind the spawn and the start of its three
/// threads. The time read is the helper's wait with the call's start added to it. It is no shorter
/// than the limit for a helper that waits its limit out, and a helper that signals early by less
/// than the call's start passes. The case holds the time under the limit and [`PROMPT`] together,
/// so a call that takes [`PROMPT`] to start fails its row on a correct helper.
#[test]
fn a_call_that_hangs_ends_in_the_limit_s_kill_and_panic() {
    let rows = [
        ("open streams", "exec sleep 60"),
        ("closed streams", "exec sleep 60 > /dev/null 2>&1"),
    ];
    for (row, hang) in rows {
        let mut command = Command::new(bash());
        command
            .args(["-c", hang])
            .env_clear()
            .env("PATH", PATH_TAIL);
        let mut seen = None;
        let begun = Instant::now();
        let ended = catch_unwind(AssertUnwindSafe(|| {
            finish_within(command, b"", SHORT, |group| {
                let at = begun.elapsed();
                let before = leader(group);
                let led = libc::pid_t::try_from(group)
                    .ok()
                    .and_then(|id| Stat::read(id).ok().flatten())
                    .map(|stat| stat.group);
                if before != Leader::Reaped {
                    kill_group(group);
                }
                seen = Some((group, at, led, before, settled(group)));
            })
        }));
        let payload = match ended {
            Err(payload) => payload,
            Ok(output) => panic!("{row}: the call ended with no panic: {output:?}"),
        };
        assert_eq!(
            payload.downcast_ref::<String>().map(String::as_str),
            Some(format!("the call ran past {SHORT:?}").as_str()),
            "{row}"
        );
        let (group, at, led, before, after) =
            seen.unwrap_or_else(|| panic!("{row}: the limit calls the signal function"));
        assert_eq!(
            led,
            Some(libc::pid_t::try_from(group).expect("a process id fits pid_t")),
            "{row}: the group of the leader {group} at the limit"
        );
        assert_eq!(
            (before, after),
            (
                Leader::Running,
                Leader::Unreaped(libc::CLD_KILLED, libc::SIGKILL)
            ),
            "{row}: the leader {group} ahead of the group signal and behind it"
        );
        assert_eq!(
            leader(group),
            Leader::Reaped,
            "{row}: the helper waits for the leader {group} ahead of its panic"
        );
        assert!(
            SHORT <= at && at < SHORT + PROMPT,
            "{row}: the limit of {SHORT:?} calls the signal function {at:?} behind the call's start"
        );
    }
}

/// A leader that no group signal reaches ends in the helper's own kill of it: a call whose signal
/// function sends nothing, and a call whose leader has left its group. In the second row the leader
/// has moved into the test process's group ahead of its exec, so the signal to the group of its
/// number reaches nobody and the test process's group lives on. In both rows the leader still runs
/// behind the signal function, and the helper's kill of the leader it holds ends the call. The
/// leader starts with `SIGTERM` ignored, so that a kill of the helper by `SIGTERM` in the place of
/// `SIGKILL` leaves it running for its minute. The panic comes well inside that minute, and
/// behind it the calling thread has no such child, so a wait of the helper took the status of the
/// leader. The limit is zero, so no row waits for it: the helper reaches it in its first pass,
/// behind a spawn that returns once the leader has made its `setpgid` calls and its exec. The
/// case of a call that hangs holds the limit's time.
#[test]
fn a_leader_that_no_group_signal_reaches_ends_in_the_helper_s_kill_and_panic() {
    let home = getpgrp();
    let limit = Duration::ZERO;
    let rows = [
        ("a signal that is not sent", false, false),
        ("a leader that has left its group", true, true),
    ];
    for (row, sends, leaves) in rows {
        let mut command = Command::new(bash());
        command
            .args(["-c", "exec sleep 60"])
            .env_clear()
            .env("PATH", PATH_TAIL);
        // SAFETY: between fork and exec the child makes the one `signal` call, which is
        // async-signal-safe. It ignores `SIGTERM`, and an ignored signal stays ignored across an exec.
        unsafe {
            command.pre_exec(|| match libc::signal(libc::SIGTERM, libc::SIG_IGN) {
                libc::SIG_ERR => Err(io::Error::last_os_error()),
                _ => Ok(()),
            });
        }
        if leaves {
            // SAFETY: between fork and exec the child makes the one `setpgid` call, which is
            // async-signal-safe. It runs behind the `setpgid` that makes the child a group's leader.
            unsafe {
                command.pre_exec(move || Ok(setpgid(None, Some(home))?));
            }
        }
        let mut seen = None;
        let begun = Instant::now();
        let ended = catch_unwind(AssertUnwindSafe(|| {
            finish_within(command, b"", limit, |group| {
                let before = leader(group);
                let led = libc::pid_t::try_from(group)
                    .ok()
                    .and_then(|id| Stat::read(id).ok().flatten())
                    .map(|stat| stat.group);
                let after = (sends && before != Leader::Reaped).then(|| {
                    kill_group(group);
                    leader(group)
                });
                seen = Some((group, led, before, after));
            })
        }));
        let took = begun.elapsed();
        let payload = match ended {
            Err(payload) => payload,
            Ok(output) => panic!("{row}: the call ended with no panic: {output:?}"),
        };
        assert_eq!(
            payload.downcast_ref::<String>().map(String::as_str),
            Some(format!("the call ran past {limit:?}").as_str()),
            "{row}"
        );
        let (group, led, before, after) =
            seen.unwrap_or_else(|| panic!("{row}: the limit calls the signal function"));
        let own = libc::pid_t::try_from(group).expect("a process id fits pid_t");
        assert_eq!(
            led,
            Some(if leaves {
                home.as_raw_nonzero().get()
            } else {
                own
            }),
            "{row}: the group of the leader {group} at the limit"
        );
        assert_eq!(
            (before, after),
            (Leader::Running, sends.then_some(Leader::Running)),
            "{row}: the leader {group} at the limit, and behind the group signal where the row sends one"
        );
        assert_eq!(
            leader(group),
            Leader::Reaped,
            "{row}: the helper waits for the leader {group} ahead of its panic"
        );
        assert!(
            took < Duration::from_secs(30),
            "{row}: the panic comes {took:?} behind the call's start, inside the leader's minute"
        );
    }
}

/// [`finish_within`] signals a group by its number through the signal function alone: a member of
/// the call's group that the function spares outlives the call. The sleeper of [`STAYER`] stays in
/// the group of a leader that ends at once. In the first row the sleeper holds the call's standard
/// error open, so the call runs to its limit, where the signal function sends nothing: the helper's
/// kill and its wait take the ended leader, and behind the panic the sleeper runs on in the group of
/// the leader's number. In the second row the sleeper holds no stream, so the call returns the
/// leader's status and its output inside the standing limit, and the sleeper runs on behind the
/// return. A helper that sends a group signal of its own, at the limit or behind a return, ends the
/// sleeper. Its row fails where it pins the sleeper, since the pin takes a process that runs, or,
/// where the sleeper has not yet ended by the signal, where it reads the signal as sent to the
/// sleeper: nothing else sends the sleeper one. In both rows a wait of the helper has taken the
/// leader: behind the call the calling thread has no child of the leader's number, which the
/// sleeper's group keeps from every other process while the sleeper runs.
#[test]
fn a_member_that_the_signal_function_spares_outlives_the_call() {
    spared_members(
        &Tree::new(workflow_text("\n").as_bytes()),
        &[
            ("the limit", ">/dev/null", SHORT, true),
            ("a return", ">/dev/null 2>&1", LIMIT, false),
        ],
    );
}

/// Makes `rows` of the case above over `tree`, each with the redirections of the sleeper, the limit
/// of the call and whether the sleeper holds the call to that limit.
fn spared_members(tree: &Tree, rows: &[(&str, &str, Duration, bool)]) {
    for &(row, rest, limit, held) in rows {
        let mut command = Command::new(bash());
        command
            .args(["-c", &STAYER.replace("@REST@", rest), "bash"])
            .current_dir(tree.at("caller"))
            .env_clear()
            .env("PATH", PATH_TAIL)
            .env(TOKEN, &tree.root);
        let mut ids = handing(&mut command);
        let mut spared = None;
        let ended = catch_unwind(AssertUnwindSafe(|| {
            finish_within(command, b"", limit, |group| spared = Some(group))
        }));
        // The pin stands ahead of the assertions, and its drop ends the sleeper where one fails.
        let sleeper = published(tree, &mut ids);
        let group: u32 = match ended {
            Err(payload) if held => {
                assert_eq!(
                    payload.downcast_ref::<String>().map(String::as_str),
                    Some(format!("the call ran past {limit:?}").as_str()),
                    "{row}"
                );
                spared.unwrap_or_else(|| panic!("{row}: the limit calls the signal function"))
            }
            Ok(output) if !held => {
                assert_eq!(
                    (output.status.code(), text(&output.stderr)),
                    (Some(0), ""),
                    "{row}"
                );
                let id = text(&output.stdout).trim_end();
                id.parse()
                    .unwrap_or_else(|_| panic!("{row}: the leader writes its id: {id:?}"))
            }
            ended => {
                let ended = ended.map_err(|payload| payload.downcast_ref::<String>().cloned());
                panic!("{row}: the call ended otherwise: {ended:?}; the sleeper: {sleeper:?}")
            }
        };
        let sleeper = sleeper.unwrap_or_else(|error| {
            panic!("{row}: the sleeper does not outlive the call of the group {group}: {error}")
        });
        let stat = Stat::read(sleeper.pid)
            .unwrap_or_else(|error| panic!("{row}: the sleeper's record: {error}"))
            .unwrap_or_else(|| panic!("{row}: the sleeper has no record"));
        assert_eq!(
            i64::from(stat.group),
            i64::from(group),
            "{row}: the sleeper stays in the leader's group"
        );
        let sent = pending(sleeper.pid)
            .unwrap_or_else(|error| panic!("{row}: the sleeper's pending signals: {error}"));
        assert_eq!(
            (sent, sleeper.ended()),
            (0, false),
            "{row}: the signals sent to the sleeper of the group {group}, and whether it has ended"
        );
        assert_eq!(
            leader(group),
            Leader::Reaped,
            "{row}: a wait of the helper took the leader {group}, whose number the sleeper's group holds"
        );
        killed(
            &sleeper,
            i64::from(stat.parent) == i64::from(std::process::id()),
        );
    }
}

/// Makes a row of [`LEAVER`]'s case and one of [`STAYER`]'s over a tree where `place` has put an
/// entry at the name `sleeper`, which a stand-in that published the sleeper's id by name would
/// open. The rows hold what they hold with no entry there, and the entry stands behind them as it
/// was put.
fn beside_an_entry(place: impl Fn(&Path)) {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let at = tree.at("sleeper");
    place(&at);
    let stand = || {
        let entry = fs::symlink_metadata(&at).expect("the entry stands");
        (entry.ino(), entry.mode(), entry.mtime(), entry.mtime_nsec())
    };
    let before = stand();
    ended_leaders(
        &tree,
        &[("the reader of standard output runs", "2>/dev/null", b"")],
    );
    spared_members(&tree, &[("a return", ">/dev/null 2>&1", LIMIT, false)]);
    assert_eq!(
        stand(),
        before,
        "the entry's inode, its mode and its last write"
    );
}

/// A shell's write by name goes through a link to a device, under `noclobber` as well, so a case
/// that waits for an id at the name reads none. The device keeps no mark of a write: a stand-in
/// that hands its id over the pipe and writes it through the link as well passes here, and fails
/// beside the FIFO.
#[test]
fn a_link_to_a_device_at_a_stand_in_s_name_takes_no_process_id() {
    beside_an_entry(|at| symlink("/dev/null", at).expect("the link is made"));
}

/// A shell's write by name blocks in the open of a FIFO that nobody reads, whether the stand-in
/// hands its id over the pipe as well or not.
#[test]
fn a_fifo_at_a_stand_in_s_name_blocks_no_stand_in() {
    beside_an_entry(|at| {
        mknodat(CWD, at, FileType::Fifo, Mode::from_raw_mode(0o600), 0).expect("the FIFO is made");
    });
}

/// A call whose leader ends while a process of its group still writes returns the leader's status
/// and every byte of both streams, and the limit sends no signal: the helper polls the child once the
/// late writer has closed the streams. The call returns, so no row waits for its limit: the first
/// row's is [`LIMIT`], and the second row's is the longest `Duration`, which no instant can be moved
/// ahead by. A leader that a signal ends returns that signal as its status, and no exit code. A
/// traced child's stop at an exec, where its tracer has set `PTRACE_O_TRACEEXEC`, keeps the
/// event's bits: for that report the helper builds the word that `waitpid` gives for it,
/// `(SIGTRAP | PTRACE_EVENT_EXEC << 8) << 8 | 0x7f`. For the report of a dump the helper builds
/// the signal's number in the word's low seven bits with the bit of the dump, `0x80`, above them.
#[test]
fn a_call_returns_its_leader_s_status_and_a_late_writer_s_bytes() {
    for limit in [LIMIT, Duration::MAX] {
        let mut command = Command::new(bash());
        command
            .args([
                "-c",
                "echo early; (sleep 0.2; echo late; echo aside >&2) & exit 7",
            ])
            .env_clear()
            .env("PATH", PATH_TAIL);
        let output = finish_within(command, b"", limit, |group| {
            panic!("the limit of {limit:?} signals the group {group}")
        });
        assert_eq!(
            (
                output.status.code(),
                text(&output.stdout),
                text(&output.stderr)
            ),
            (Some(7), "early\nlate\n", "aside\n"),
            "{limit:?}"
        );
    }
    let mut command = Command::new(bash());
    command
        .args(["-c", "kill -KILL $$"])
        .env_clear()
        .env("PATH", PATH_TAIL);
    let output = finish_within(command, b"", LIMIT, |group| {
        panic!("the limit of {LIMIT:?} signals the group {group}")
    });
    assert_eq!(
        (output.status.signal(), output.status.code()),
        (Some(libc::SIGKILL), None),
        "the status of a leader that `SIGKILL` ends"
    );
    let stop = libc::SIGTRAP | (libc::PTRACE_EVENT_EXEC << 8);
    assert_eq!(
        status((libc::CLD_TRAPPED, stop)).into_raw(),
        0x0004_057f,
        "the status of a traced child's stop at an exec"
    );
    assert_eq!(
        status((libc::CLD_DUMPED, libc::SIGSEGV)).into_raw(),
        0x8b,
        "the status of a leader that `SIGSEGV`, signal 11, ends with a dump"
    );
}

/// [`leader`] reads no process but one whose parent is the calling thread or that the thread
/// traces: the thread that started a child reads it as running, and to another thread of the test
/// process, which neither started the child nor traces it, the child's number reads as no child's.
/// [`held`] looks through a handle on the child in the same way: on another thread the look finds
/// no child, so `held` releases the handle and panics, and the released handle's drop sends the
/// running child no signal. The case reads the signals sent to the child with [`pending`], from
/// the child's record in the process file system, by the child's number. A `held` that drops its
/// handle armed, the wrong form that this row is to fail, ends the child, and a wait of another
/// case can then take it and free its number, so the thread that started the child keeps a pin of
/// its own across that read. [`ended_behind_a_look`] looks through that pin, reads the signals,
/// ends the child and takes its status: the child then stood unreaped at the read, and the record
/// was its own.
#[test]
fn a_leader_is_read_by_the_thread_that_started_it_alone() {
    let child = Command::new(bash())
        .args(["-c", "exec sleep 60"])
        .env_clear()
        .env("PATH", PATH_TAIL)
        .stdin(Stdio::null())
        .spawn()
        .expect("the sleeper starts");
    let id = child.id();
    let own = leader(id);
    let other = thread::scope(|scope| scope.spawn(|| leader(id)).join());
    let (handle, kept) = (Pinned::child(&child), Pinned::child(&child));
    // The standard child kills and waits by its number, so the case keeps its two pins alone.
    drop(child);
    let refused = thread::scope(|scope| scope.spawn(|| held(handle, "").released()).join());
    let (sent, taken) = match ended_behind_a_look(kept) {
        Ok((sent, taken)) => (Ok(sent), Ok(taken)),
        Err(error) => (Err(error.to_string()), Err(error.to_string())),
    };
    assert_eq!(
        (own, other.expect("the other thread reads")),
        (Leader::Running, Leader::Reaped)
    );
    assert_eq!(
        taken,
        Ok(Some((libc::CLD_KILLED, libc::SIGKILL))),
        "premise: the case's wait through its own pin takes the child {id} behind the read of the child's record"
    );
    let said = refused
        .err()
        .and_then(|payload| payload.downcast_ref::<String>().cloned());
    let tail = format!("the leader {id} was reaped outside the helper, which sends no signal");
    assert_eq!(
        (said.as_deref(), sent.map_err(|error| error.to_string())),
        (Some(tail.as_str()), Ok(0)),
        "the panic of the other thread's look, and the signals that stand sent to the child {id}"
    );
}

/// [`pending`] reads a `SIGKILL` that was sent to a child from its send on: the set of a child that
/// runs is empty, and the set of a child that has ended by the signal holds it while no wait has
/// taken the child.
#[test]
fn a_kill_sent_to_a_child_stands_pending_until_a_wait_takes_the_child() {
    let mut child = Command::new(bash())
        .args(["-c", "exec sleep 60"])
        .env_clear()
        .env("PATH", PATH_TAIL)
        .stdin(Stdio::null())
        .spawn()
        .expect("the sleeper starts");
    let pid = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
    let read = || pending(pid).map_err(|error| error.to_string());
    let before = read();
    child.kill().expect("the sleeper is killed");
    let ended = settled(child.id());
    let behind = read();
    child.wait().expect("the sleeper is reaped");
    assert_eq!(
        (before, ended, behind),
        (
            Ok(0),
            Leader::Unreaped(libc::CLD_KILLED, libc::SIGKILL),
            Ok(1 << (libc::SIGKILL - 1))
        )
    );
}

/// A child that the test process traces stops at its exec, and `waitid` reports that stop with the
/// code `CLD_TRAPPED`. [`leader`] reads such a child as running, and as ended once `SIGKILL` has
/// ended it. The child starts in a process group of its own: a signal that a terminal sends to the
/// test's group would stop a traced child ahead of its exec, where the spawn still waits for it.
#[test]
fn a_leader_stopped_under_a_tracer_reads_as_running() {
    let mut command = Command::new(bash());
    command
        .args(["-c", ":"])
        .stdin(Stdio::null())
        .process_group(0);
    // SAFETY: between fork and exec the child calls `try_trace_me` alone, whose calls are
    // async-signal-safe.
    unsafe {
        command.pre_exec(crate::restart::try_trace_me);
    }
    let mut child = command.spawn().expect("the traced child starts");
    let id = child.id();
    let look = || report(id, libc::WEXITED | libc::WNOWAIT).expect("the child is looked at");
    let trapped = waited(|| look().is_some_and(|(code, _)| code == libc::CLD_TRAPPED));
    let stopped = leader(id);
    let own = libc::pid_t::try_from(id).expect("a process id fits pid_t");
    let led = Stat::read(own).ok().flatten().map(|stat| stat.group);
    child.kill().expect("the traced child is killed");
    let ended = settled(id);
    child.wait().expect("the traced child is reaped");
    assert!(trapped, "the traced child stops at its exec");
    assert_eq!(
        led,
        Some(own),
        "the traced child leads no group of its own, so a signal to the test's group can reach it"
    );
    assert_eq!(
        (stopped, ended),
        (
            Leader::Running,
            Leader::Unreaped(libc::CLD_KILLED, libc::SIGKILL)
        )
    );
}

fn workflow_text(end: &str) -> String {
    [
        "name: checks",
        "env:",
        &format!("  STABLE: \"{PIN}\""),
        "jobs:",
        "  run: rustup toolchain install \"$STABLE\"",
        "",
    ]
    .join(end)
}

/// A scratch tree with the launcher's copy under `top/`, the stand-ins, their answers under `answers/`,
/// the call log and a caller's directory. It is removed on drop.
struct Tree {
    root: PathBuf,
}

impl Tree {
    fn new(workflow: &[u8]) -> Self {
        Self::under(crate::scratch_support::scratch_root(), workflow)
    }

    /// `under` is [`Tree::new`] with the tree's directory under `scratch`. It passes `scratch` to
    /// the test support's `judged` ahead of its first directory and makes the tree under the
    /// resolved path that call returns: under a directory that another account can write, that
    /// account could put its own scripts at the stand-ins' paths, which the launcher's calls then
    /// start.
    fn under(scratch: &Path, workflow: &[u8]) -> Self {
        let env = fs::metadata(WRAPPER).expect("the cases need /usr/bin/env");
        assert!(
            env.is_file() && env.permissions().mode() & 0o111 != 0,
            "/usr/bin/env is executable"
        );
        let scratch = crate::scratch_support::judged(scratch);
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = loop {
            let at = NEXT.fetch_add(1, Ordering::Relaxed);
            let root = scratch.join(format!("launcher {} {at}", std::process::id()));
            match DirBuilder::new().mode(0o700).create(&root) {
                Ok(()) => break root,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{}: {error}", root.display()),
            }
        };
        let text = root
            .to_str()
            .expect("the scratch path reads as UTF-8")
            .to_owned();
        assert!(!text.contains('\''), "the scratch path holds no quote");
        assert!(
            !text.contains(['"', '$', '`', '\\']),
            "the scratch path holds no byte that double quotes of a startup file read"
        );
        assert!(
            !text.contains('='),
            "the scratch path holds no `=`, which gives the rustc path the empty wrappers"
        );
        let tree = Self { root };
        for directory in [
            "top/scripts",
            "top/.github/workflows",
            "top/crates/kestrike-tools/src",
            "bin",
            "decoy",
            "toolchain/bin",
            "answers",
            "caller",
        ] {
            fs::create_dir_all(tree.at(directory)).expect("the directory is made");
        }
        let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
        fs::copy(launcher, tree.launcher()).expect("the launcher is copied");
        fs::write(tree.workflow(), workflow).expect("the workflow is written");
        fs::write(tree.at("top/Cargo.lock"), "# the lock file\n")
            .expect("the lock file is written");
        fs::write(
            tree.at("top/crates/kestrike-tools/src/main.rs"),
            "fn main() {}\n",
        )
        .expect("the source is written");
        fs::write(tree.at("builds"), "0\n").expect("the build count is written");
        fs::write(tree.at("log"), "").expect("the log is written");
        tree.answer(
            "show",
            Some(&format!("Default host: {HOST}\nrustup home:  {text}\n")),
        );
        tree.answer(
            "list",
            Some(&format!("nightly-{HOST}\n{PIN}-{HOST} (default)\n")),
        );
        tree.answer("cargo", Some(&format!("{text}/toolchain/bin/cargo\n")));
        script(&tree.at("bin/rustup"), &tree.fill(RUSTUP));
        for decoy in ["bin/git", "bin/cargo", "decoy/rustup"] {
            script(&tree.at(decoy), &tree.fill(DECOY));
        }
        script(&tree.at("toolchain/bin/cargo"), &tree.fill(CARGO));
        script(&tree.at("toolchain/bin/rustc"), &tree.fill(RUSTC));
        tree
    }

    fn fill(&self, template: &str) -> String {
        let root = self.root.to_str().expect("the scratch path reads as UTF-8");
        template.replace("@ROOT@", root).replace("@HOST@", HOST)
    }

    fn at(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    fn top(&self) -> String {
        self.at("top").display().to_string()
    }

    fn launcher(&self) -> PathBuf {
        self.at("top/scripts/tool.sh")
    }

    fn workflow(&self) -> PathBuf {
        self.at("top/.github/workflows/agent-checks.yml")
    }

    /// Cargo's cache of rustc's answers under the build directory.
    fn cache(&self) -> PathBuf {
        self.at("top/target/tools/.rustc_info.json")
    }

    fn binary(&self) -> PathBuf {
        self.at(&format!("top/target/tools/{HOST}/debug/kestrike-tools"))
    }

    /// Writes the answer file `name`, or removes it for `None`.
    fn answer(&self, name: &str, text: Option<&str>) {
        let path = self.at(&format!("answers/{name}"));
        match text {
            Some(text) => fs::write(&path, text).expect("the answer is written"),
            None => fs::remove_file(&path).expect("the answer is removed"),
        }
    }

    fn default_path(&self) -> String {
        format!("{}:{PATH_TAIL}", self.at("bin").display())
    }

    /// A `PATH` of the stand-ins' directory alone.
    fn isolated_path(&self) -> String {
        self.at("bin").display().to_string()
    }

    /// Starts `bash <launcher> <args>` in `caller` with an environment of `PATH` and `env` alone.
    fn start(
        &self,
        launcher: &Path,
        caller: &Path,
        path: &str,
        env: &[(&str, &str)],
        args: &[&str],
    ) -> Output {
        self.start_with_input(launcher, caller, path, env, args, b"")
    }

    fn start_with_input(
        &self,
        launcher: &Path,
        caller: &Path,
        path: &str,
        env: &[(&str, &str)],
        args: &[&str],
        stdin: &[u8],
    ) -> Output {
        let mut command = Command::new(bash());
        command
            .arg(launcher)
            .args(args)
            .current_dir(caller)
            .env_clear()
            .env("PATH", path)
            .envs(env.iter().copied());
        finish(command, stdin)
    }

    fn call(&self, args: &[&str]) -> Output {
        self.start(
            &self.launcher(),
            &self.at("caller"),
            &self.default_path(),
            &[],
            args,
        )
    }

    /// Returns the lines logged since the last read and empties the log.
    fn take_log(&self) -> Vec<String> {
        let text = fs::read_to_string(self.at("log")).expect("the log reads");
        fs::write(self.at("log"), "").expect("the log is emptied");
        text.lines().map(str::to_owned).collect()
    }

    fn environment(&self, name: &str) -> BTreeMap<String, String> {
        let text = fs::read_to_string(self.at(name)).expect("the environment record reads");
        text.lines()
            .map(|line| {
                let (name, value) = line.split_once('=').expect("each line is NAME=VALUE");
                (name.to_owned(), value.to_owned())
            })
            .filter(|(name, _)| !SHELL_SET.contains(&name.as_str()))
            .collect()
    }

    /// The log of a call that resolves `pin`, builds once and starts build `build`'s binary, with the
    /// rustup homes `homes` as rustup sees them.
    fn resolved(&self, pin: &str, homes: (&str, &str), build: u32) -> Vec<String> {
        let top = self.top();
        let (rustup_home, cargo_home) = homes;
        let rustup = |call: &str| {
            format!(
                "rustup {call}|{top}|RUSTUP_HOME={rustup_home}|CARGO_HOME={cargo_home}|\
                 RUSTUP_TOOLCHAIN=unset|RUSTUP_AUTO_INSTALL=0"
            )
        };
        vec![
            rustup("[show]"),
            rustup("[toolchain][list]"),
            rustup(&format!("[which][--toolchain][{pin}][cargo]")),
            format!("rustc [-vV]|{top}"),
            format!(
                "cargo [build][--locked][--quiet][--package][kestrike-tools][--bin][kestrike-tools][--target]\
                 [{HOST}][--target-dir][{top}/target/tools]|{top}"
            ),
            format!("binary {build}"),
        ]
    }

    /// The log of a call refused after its first `calls` entries of [`Tree::resolved`].
    fn resolved_until(&self, calls: usize) -> Vec<String> {
        let mut log = self.resolved(PIN, ("unset", "unset"), 0);
        log.truncate(calls);
        log
    }

    /// Builds the binary of build 1 through a successful call, so a later refusal has an old binary to
    /// leave unstarted.
    fn with_old_binary(self) -> Self {
        let output = self.call(&["first"]);
        ran("the old binary's build", &output, 1);
        assert_eq!(self.take_log(), self.resolved(PIN, ("unset", "unset"), 1));
        self
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A tree whose root resolves, through a link, to a directory under one that takes its group's
/// writes is refused ahead of its first directory: the panic opens with the words of the shared
/// judgment and names that directory, and the root holds no entry and keeps the modification time
/// the case gave it. Once the owner alone can write the same directory, the tree is made in the
/// resolved root. The link's own directory is private, so both rows hold only where the root is
/// resolved ahead of its judgment.
#[test]
fn a_tree_under_an_ancestor_that_a_group_can_write_is_refused_ahead_of_its_first_directory() {
    let own = crate::scratch_support::Own::new();
    let shared = own.directory("shared", 0o770);
    let root = own.directory("shared/root", 0o700);
    let link = own.0.join("link");
    symlink(&root, &link).expect("the link is made");
    let workflow = workflow_text("\n");
    let made = || Tree::under(&link, workflow.as_bytes());
    let said = crate::scratch_support::refused_with_nothing_made(&root, made);
    assert!(
        said.starts_with("another user owns or can write") && said.contains(&format!("{shared:?}")),
        "the refusal names {shared:?}: {said}"
    );
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o700))
        .expect("the ancestor's mode is set");
    let tree = made();
    assert_eq!(tree.root.parent(), Some(root.as_path()));
    let entries = fs::read_dir(&root).expect("the root lists").count();
    assert_eq!(entries, 1, "the tree stands in the root");
}

fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).expect("the stream reads as UTF-8")
}

/// Asserts that build `build`'s binary ran, and that standard error holds its line alone: the
/// preparation and the stand-ins it starts add nothing to either stream.
fn ran(row: &str, output: &Output, build: u32) {
    assert_eq!(output.status.code(), Some(7), "{row}: {output:?}");
    assert_eq!(
        text(&output.stderr),
        "the binary on standard error\n",
        "{row}"
    );
    let marker = format!("marker {build}\n");
    assert!(
        text(&output.stdout).starts_with(&marker),
        "{row}: {output:?}"
    );
}

/// Asserts that a call exited 127 with `stderr` as its whole standard error and an empty standard
/// output.
fn refused(row: &str, output: &Output, stderr: &str) {
    assert_eq!(output.status.code(), Some(127), "{row}: {output:?}");
    assert_eq!(text(&output.stderr), stderr, "{row}");
    assert!(output.stdout.is_empty(), "{row}: {output:?}");
}

/// Asserts that a call exited 127 with the one launcher line `line` and started neither rustup, Cargo
/// nor a binary.
fn refused_early(tree: &Tree, row: &str, output: &Output, line: &str) {
    refused(row, output, &format!("tool.sh: {line}\n"));
    assert_eq!(tree.take_log(), Vec::<String>::new(), "{row}");
}

fn built_with(tree: &Tree, caller: &[(&str, &str)], rustc: &str, wrapper: &str) {
    built_with_pin(tree, PIN, caller, rustc, wrapper);
}

fn built_with_pin(tree: &Tree, pin: &str, caller: &[(&str, &str)], rustc: &str, wrapper: &str) {
    let pinned = format!("{pin}-{HOST}");
    let mut expected: BTreeMap<String, String> = caller
        .iter()
        .filter(|(name, _)| LISTED.contains(name))
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    expected.insert("PATH".to_owned(), tree.default_path());
    for (name, value) in [
        ("RUSTUP_TOOLCHAIN", pinned.as_str()),
        ("RUSTUP_AUTO_INSTALL", "0"),
        ("RUSTC", rustc),
        ("RUSTC_WRAPPER", wrapper),
        ("RUSTC_WORKSPACE_WRAPPER", wrapper),
        ("CARGO_BUILD_BUILD_DIR", "target/tools"),
    ] {
        expected.insert(name.to_owned(), value.to_owned());
    }
    assert_eq!(tree.environment("cargo.env"), expected);
    assert_eq!(tree.environment("rustc.env"), expected);
}

fn records(tree: &Tree, row: &str, name: &str) -> Vec<String> {
    let path = tree.at(name);
    let bytes =
        fs::read(&path).unwrap_or_else(|error| panic!("{row}: {}: {error}", path.display()));
    bytes
        .split_inclusive(|&byte| byte == 0)
        .map(|field| {
            let (end, field) = field.split_last().expect("a field holds its end");
            assert_eq!(*end, 0, "{row}: {name} ends each field in a NUL byte");
            String::from_utf8(field.to_vec())
                .unwrap_or_else(|_| panic!("{row}: {name}: {}", String::from_utf8_lossy(field)))
        })
        .collect()
}

fn started_clean(tree: &Tree, row: &str, caller: &[(&str, &str)], fresh: Option<&str>) {
    let fields = |name: &str| records(tree, row, name);
    let launcher = tree.launcher().display().to_string();
    let mut words = vec![
        "/bin/bash",
        "--noprofile",
        "--norc",
        "--",
        launcher.as_str(),
        "--build",
    ];
    let argv = fields("cargo.argv");
    let saved = argv
        .get(words.len())
        .map(String::as_str)
        .unwrap_or_default();
    assert!(
        saved.parse::<u32>().is_ok_and(|number| number >= 10) && !saved.starts_with('0'),
        "{row}: the word behind --build is a descriptor number: {argv:?}"
    );
    words.push(saved);
    words.extend(fresh);
    assert_eq!(argv, words, "{row}");
    let path = tree.default_path();
    let entries: Vec<String> = LISTED
        .iter()
        .filter_map(|&name| {
            let value = match name {
                "PATH" => Some(path.as_str()),
                _ => caller
                    .iter()
                    .find(|(given, _)| *given == name)
                    .map(|&(_, value)| value),
            };
            value.map(|value| format!("{name}={value}"))
        })
        .collect();
    assert_eq!(fields("cargo.start"), entries, "{row}");
}

/// What a reader of the workflow's pin makes of a text.
pub(crate) enum Pin {
    Read,
    NoneSingle,
    /// `NotInstalled` carries the pin of a failed lookup in rustup's toolchain list.
    NotInstalled(&'static str),
}

/// The texts of the launcher's line rule, each with its name and what a reader of the pin makes of it. A line ends at
/// `\n`, `\r\n` or a lone
/// `\r`; a pin is `STABLE: "VALUE"` after spaces or tabs alone, with text after the closing quote allowed.
/// An empty value, a value with a space, a value without its closing quote on the line, no pin line and
/// two pin lines each give no single pin.
pub(crate) fn pin_rows() -> Vec<(&'static str, String, Pin)> {
    let lf = workflow_text("\n");
    let quoted = format!("\"{PIN}\"");
    vec![
        ("line feed", lf.clone(), Pin::Read),
        (
            "carriage return and line feed",
            workflow_text("\r\n"),
            Pin::Read,
        ),
        ("lone carriage return", workflow_text("\r"), Pin::Read),
        ("tab indent", lf.replace("  STABLE", "\tSTABLE"), Pin::Read),
        ("no indent", lf.replace("  STABLE", "STABLE"), Pin::Read),
        (
            "first line",
            format!("  STABLE: {quoted}\nname: checks\n"),
            Pin::Read,
        ),
        (
            "trailing space",
            lf.replace(&quoted, &format!("{quoted} ")),
            Pin::Read,
        ),
        (
            "trailing comment",
            lf.replace(&quoted, &format!("{quoted} # pinned \"x\"")),
            Pin::Read,
        ),
        (
            "an unclosed value on the line before",
            lf.replace("env:\n", "env:\n  STABLE: \"x\n"),
            Pin::Read,
        ),
        (
            "text before the key",
            lf.replace("  STABLE", "  x STABLE"),
            Pin::NoneSingle,
        ),
        (
            "a quote before the key",
            lf.replace("  STABLE", "  a: \"b\" STABLE"),
            Pin::NoneSingle,
        ),
        ("empty value", lf.replace(&quoted, "\"\""), Pin::NoneSingle),
        (
            "value with a space",
            lf.replace(&quoted, "\"1.99 .0\""),
            Pin::NoneSingle,
        ),
        (
            "value across lines",
            lf.replace(&quoted, "\"1.99\n.0\""),
            Pin::NoneSingle,
        ),
        (
            "no closing quote at the end",
            format!("name: x\n  STABLE: \"{PIN}"),
            Pin::NoneSingle,
        ),
        (
            "NUL in the key",
            lf.replace("STABLE", "STA\0BLE"),
            Pin::NoneSingle,
        ),
        ("no pin", lf.replace("STABLE", "UNSTABLE"), Pin::NoneSingle),
        (
            "two pins",
            lf.replace("env:\n", &format!("env:\n  STABLE: {quoted}\n")),
            Pin::NoneSingle,
        ),
        (
            "NUL in the value",
            lf.replace(&quoted, "\"1.99\0.0\""),
            Pin::NoneSingle,
        ),
        (
            "value with a tab",
            lf.replace(&quoted, "\"1.99\t.0\""),
            Pin::NoneSingle,
        ),
        (
            "value with a vertical tab",
            lf.replace(&quoted, "\"1.99\u{b}.0\""),
            Pin::NoneSingle,
        ),
        (
            "value with a form feed",
            lf.replace(&quoted, "\"1.99\u{c}.0\""),
            Pin::NoneSingle,
        ),
        (
            "a control byte in the value",
            lf.replace(&quoted, "\"1.99\u{2}.0\u{7f}\""),
            Pin::NoneSingle,
        ),
        (
            "bytes above ASCII in the value",
            lf.replace(&quoted, "\"1.99\u{a0}.0\u{2003}\""),
            Pin::NoneSingle,
        ),
        (
            "the byte 0x02 in the value",
            lf.replace(&quoted, "\"1.99\u{2}.0\""),
            Pin::NoneSingle,
        ),
        (
            "the byte 0x1f ahead of the value",
            lf.replace(&quoted, "\"\u{1f}1.99.0\""),
            Pin::NoneSingle,
        ),
        (
            "the byte 0x7f behind the value",
            lf.replace(&quoted, "\"1.99.0\u{7f}\""),
            Pin::NoneSingle,
        ),
        (
            "U+00A0 in the value",
            lf.replace(&quoted, "\"1.99\u{a0}.0\""),
            Pin::NoneSingle,
        ),
        (
            "U+2003 in the value",
            lf.replace(&quoted, "\"1.99\u{2003}.0\""),
            Pin::NoneSingle,
        ),
        (
            "U+2003 alone",
            lf.replace(&quoted, "\"\u{2003}\""),
            Pin::NoneSingle,
        ),
        (
            "a letter above ASCII in the value",
            lf.replace(&quoted, "\"1.99.0-\u{e9}\""),
            Pin::NoneSingle,
        ),
        (
            "an empty value on the line before",
            lf.replace("env:\n", "env:\n  STABLE: \"\"\n"),
            Pin::Read,
        ),
        (
            "an unclosed value before a lone carriage return",
            lf.replace("env:\n", "env:\n  STABLE: \"x\r"),
            Pin::Read,
        ),
        (
            "a glob value",
            lf.replace(&quoted, "\"*\""),
            Pin::NotInstalled("*"),
        ),
        (
            "the first and the last ASCII graphic byte",
            lf.replace(&quoted, "\"!~\""),
            Pin::NotInstalled("!~"),
        ),
        (
            "each byte a pin's value holds",
            lf.replace(&quoted, &format!("\"{GRAPHIC}\"")),
            Pin::NotInstalled(GRAPHIC),
        ),
        (
            "the closing quote at the end",
            format!("name: x\n  STABLE: {quoted}"),
            Pin::Read,
        ),
        ("an empty file", String::new(), Pin::NoneSingle),
    ]
}

/// The launcher makes of each text of [`pin_rows`] what the row says.
#[test]
fn the_pin_is_read_by_the_line_rule() {
    let lf = workflow_text("\n");
    for (row, workflow, pin) in pin_rows() {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        fs::write(tree.workflow(), &workflow).expect("the row's workflow is written");
        let output = tree.call(&["scan-weakened-tests"]);
        match pin {
            Pin::Read => {
                ran(row, &output, 2);
                assert_eq!(
                    tree.take_log(),
                    tree.resolved(PIN, ("unset", "unset"), 2),
                    "{row}"
                );
            }
            Pin::NoneSingle => {
                let line = format!(
                    "{} pins no single STABLE toolchain",
                    tree.workflow().display()
                );
                refused_early(&tree, row, &output, &line);
            }
            Pin::NotInstalled(read) => {
                let line = format!(
                    "tool.sh: the pinned toolchain {read}-{HOST} is not installed; install it with: \
                     rustup toolchain install {read}\n"
                );
                refused(row, &output, &line);
                assert_eq!(tree.take_log(), tree.resolved_until(2), "{row}");
            }
        }
    }

    let tree = Tree::new(lf.as_bytes()).with_old_binary();
    fs::write(tree.workflow(), lf.replace("STABLE", "UNSTABLE")).expect("the workflow is written");
    fs::remove_file(tree.at("bin/rustup")).expect("the stand-in is removed");
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.isolated_path(),
        &[],
        &["scan-weakened-tests"],
    );
    let line = format!(
        "{} pins no single STABLE toolchain",
        tree.workflow().display()
    );
    refused_early(&tree, "no pin and no rustup", &output, &line);
}

fn rustup_ran_under(tree: &Tree, row: &str, locale: &str) {
    for call in ["show", "toolchain", "which"] {
        let environment = tree.environment(&format!("rustup.{call}.env"));
        assert_eq!(
            environment.get("LC_ALL").map(String::as_str),
            Some(locale),
            "{row}: rustup {call}"
        );
    }
}

#[derive(Debug, PartialEq)]
enum Taken {
    Builds,
    Refused,
    Other(Option<i32>, String),
}

/// For each pin, the verdict of the chaos digests' projection and the launcher's verdict under
/// `LC_ALL=C` and under `LC_ALL=C.UTF-8` agree: `Taken::Builds` where the projection hashes the pin's
/// line and `Taken::Refused` where it refuses the workflow.
#[test]
fn a_pin_the_chaos_digests_hash_is_the_launcher_s_pin_under_each_locale() {
    use kestrike_tools::chaos_contract::projection::Input;
    use kestrike_tools::python::hexdigest;

    let locales = [("C", "2"), ("C.UTF-8", "1")];
    for (locale, letters) in locales {
        let mut command = Command::new(bash());
        command
            .args(["-c", r#"letter=$'\xc3\xa9'; printf '%s' "${#letter}""#])
            .env_clear()
            .env("LC_ALL", locale);
        let output = finish(command, b"");
        assert_eq!(output.status.code(), Some(0), "{locale}: {output:?}");
        assert_eq!(text(&output.stderr), "", "{locale}: bash takes the locale");
        assert_eq!(
            text(&output.stdout),
            letters,
            "{locale}: a letter of two bytes"
        );
    }
    let rows: [(&str, &[u8], bool, bool); 10] = [
        ("a plain pin", PIN.as_bytes(), false, true),
        (
            "a pin of each byte a pin's value holds",
            GRAPHIC.as_bytes(),
            false,
            true,
        ),
        (
            "a pin with U+2003",
            "1.99\u{2003}.0".as_bytes(),
            false,
            false,
        ),
        (
            "a pin with a byte that is no UTF-8",
            b"1.99\xff.0",
            false,
            false,
        ),
        ("a pin with a tab", b"1.99\t.0", false, false),
        ("a pin with a DEL byte", b"1.99\x7f.0", false, false),
        ("a pin with a space", b"1.99 .0", false, false),
        ("a pin with the byte 0x1f", b"1.99\x1f.0", false, false),
        ("a pin with the byte 0x80", b"1.99\x80.0", false, false),
        (
            "a pin with U+212A under nocasematch",
            "1.99\u{212a}.0".as_bytes(),
            true,
            false,
        ),
    ];
    let (mut taken, mut expected) = (Vec::new(), Vec::new());
    for (row, pin, folds, accepts) in rows {
        let workflow = [
            &b"name: checks\nenv:\n  STABLE: \""[..],
            pin,
            b"\"\njobs:\n",
        ]
        .concat();
        let hashed = match Input::Pin.sha256(&workflow) {
            Ok(digest) => {
                let line = [&b"  STABLE: \""[..], pin, b"\"\n"].concat();
                let digest: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
                assert_eq!(digest, hexdigest(&line), "{row}");
                true
            }
            Err(refusal) => {
                assert!(refusal.reason().contains("no single STABLE"), "{row}");
                false
            }
        };
        assert_eq!(hashed, accepts, "{row}: the projection's verdict");
        for (locale, _) in locales {
            let case = format!("{row} under {locale}");
            let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
            fs::write(tree.workflow(), &workflow).expect("the row's workflow is written");
            if accepts {
                tree.answer("list", Some(&format!("{}-{HOST} (default)\n", text(pin))));
            }
            let file = tree.at("startup.sh").display().to_string();
            let mark = tree.at("folds");
            let mut caller = vec![("LC_ALL", locale)];
            if folds {
                let startup = format!(
                    "shopt -s nocasematch\n[[ a == A ]] && : > '{}'\n",
                    mark.display()
                );
                fs::write(&file, startup).expect("the startup file is written");
                caller.push(("BASH_ENV", file.as_str()));
            }
            let output = tree.start(
                &tree.launcher(),
                &tree.at("caller"),
                &tree.default_path(),
                &caller,
                &["scan-weakened-tests"],
            );
            assert_eq!(mark.exists(), folds, "{case}: the startup file ran");
            let line = format!(
                "{} pins no single STABLE toolchain",
                tree.workflow().display()
            );
            let made = match output.status.code() {
                Some(7) => {
                    ran(&case, &output, 2);
                    assert_eq!(
                        tree.take_log(),
                        tree.resolved(text(pin), ("unset", "unset"), 2),
                        "{case}"
                    );
                    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
                    built_with_pin(&tree, text(pin), &caller, &rustc, WRAPPER);
                    rustup_ran_under(&tree, &case, locale);
                    Taken::Builds
                }
                Some(127) if output.stderr == format!("tool.sh: {line}\n").as_bytes() => {
                    refused_early(&tree, &case, &output, &line);
                    Taken::Refused
                }
                code => Taken::Other(code, String::from_utf8_lossy(&output.stderr).into_owned()),
            };
            taken.push((case.clone(), made));
            expected.push((
                case,
                if hashed {
                    Taken::Builds
                } else {
                    Taken::Refused
                },
            ));
        }
    }
    assert_eq!(taken, expected);
}

/// The pin verdict is independent of the caller shell's tested `LC_ALL` attributes and `nocasematch`
/// setting.
#[test]
fn an_attribute_of_lc_all_changes_no_outcome_of_the_pin_test() {
    let states: [(&str, &str, &str, bool); 4] = [
        ("a readonly LC_ALL", "readonly LC_ALL", "rx", false),
        ("an integer LC_ALL", "declare -i LC_ALL", "ix", false),
        (
            "a lowercase LC_ALL with nocasematch",
            "declare -l LC_ALL; shopt -s nocasematch",
            "xl",
            true,
        ),
        (
            "a readonly LC_ALL with nocasematch",
            "readonly LC_ALL; shopt -s nocasematch",
            "rx",
            true,
        ),
    ];
    let pins: [(&str, &str, bool); 3] = [
        ("the plain pin", PIN, true),
        ("a pin of each byte a pin's value holds", GRAPHIC, true),
        ("a pin with U+212A", "1.99\u{212a}.0", false),
    ];
    for (state, commands, attributes, folds) in states {
        for locale in ["C", "C.UTF-8"] {
            for (row, pin, builds) in pins {
                let case = format!("{row} under {state} and {locale}");
                let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
                fs::write(tree.workflow(), workflow_text("\n").replace(PIN, pin))
                    .expect("the row's workflow is written");
                if builds {
                    tree.answer("list", Some(&format!("{pin}-{HOST} (default)\n")));
                }
                let file = tree.at("startup.sh").display().to_string();
                let mark = tree.at("state");
                let startup = format!(
                    "{commands}\ndeclare -p LC_ALL >> '{mark}'\n[[ a == A ]] && echo folds >> '{mark}'\n",
                    mark = mark.display()
                );
                fs::write(&file, startup).expect("the startup file is written");
                let caller = [("LC_ALL", locale), ("BASH_ENV", file.as_str())];
                let output = tree.start(
                    &tree.launcher(),
                    &tree.at("caller"),
                    &tree.default_path(),
                    &caller,
                    &["scan-weakened-tests"],
                );
                let mut recorded = format!("declare -{attributes} LC_ALL=\"{locale}\"\n");
                if folds {
                    recorded.push_str("folds\n");
                }
                assert_eq!(
                    fs::read_to_string(&mark).expect("the startup file's record reads"),
                    recorded,
                    "{case}"
                );
                if builds {
                    ran(&case, &output, 2);
                    assert_eq!(
                        tree.take_log(),
                        tree.resolved(pin, ("unset", "unset"), 2),
                        "{case}"
                    );
                    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
                    built_with_pin(&tree, pin, &caller, &rustc, WRAPPER);
                    rustup_ran_under(&tree, &case, locale);
                } else {
                    let line = format!(
                        "{} pins no single STABLE toolchain",
                        tree.workflow().display()
                    );
                    refused_early(&tree, &case, &output, &line);
                }
            }
        }
    }
}

#[test]
fn a_pin_test_that_cannot_start_or_fails_refuses_the_pin() {
    const PROGRAMS: &str = "/usr/bin/env -i LC_ALL=C /usr/bin/grep";
    assert!(!Path::new("/nonexistent").exists());
    let rows: [(&str, &str); 5] = [
        ("no env", "/nonexistent/env -i LC_ALL=C /usr/bin/grep"),
        (
            "an env that is not executable",
            "/dev/null -i LC_ALL=C /usr/bin/grep",
        ),
        ("no grep", "/usr/bin/env -i LC_ALL=C /nonexistent/grep"),
        (
            "a grep that is not executable",
            "/usr/bin/env -i LC_ALL=C /dev/null",
        ),
        (
            "a grep that exits 2 on an unknown option",
            "/usr/bin/env -i LC_ALL=C /usr/bin/grep --no-such-option",
        ),
    ];
    for (row, programs) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        patch(&tree, row, PROGRAMS, programs, 1);
        let output = tree.call(&["scan-weakened-tests"]);
        let line = format!(
            "{} pins no single STABLE toolchain",
            tree.workflow().display()
        );
        refused_early(&tree, row, &output, &line);
    }
}

/// The launcher follows workflow symlinks and checks the target type before opening the file, so it
/// rejects a FIFO before an open can block. The launcher reports `cannot read` if opening or reading a
/// regular file fails.
#[test]
fn the_workflow_file_must_be_a_regular_file() {
    type Make = fn(&Tree);
    let rows: [(&str, Make); 4] = [
        ("absent", |_| {}),
        ("a directory", |tree| {
            fs::create_dir(tree.workflow()).expect("the directory is made")
        }),
        ("a link to a device", |tree| {
            symlink("/dev/null", tree.workflow()).expect("the link is made");
        }),
        ("a FIFO", |tree| {
            let made = Command::new("mkfifo")
                .arg(tree.workflow())
                .status()
                .expect("mkfifo starts");
            assert!(made.success(), "the FIFO is made");
        }),
    ];
    for (row, make) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        fs::remove_file(tree.workflow()).expect("the workflow is removed");
        make(&tree);
        let output = tree.call(&["scan-weakened-tests"]);
        let line = format!("{} is not a regular file", tree.workflow().display());
        refused_early(&tree, row, &output, &line);
    }

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::set_permissions(tree.workflow(), fs::Permissions::from_mode(0o000))
        .expect("the mode is set");
    match File::open(tree.workflow()) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let output = tree.call(&["scan-weakened-tests"]);
            let line = format!("cannot read {}", tree.workflow().display());
            refused_early(&tree, "unreadable", &output, &line);
        }
        Err(error) => panic!("the mode 000 file: {error}"),
        Ok(_) => {
            eprintln!("the mode 000 row needs an account without CAP_DAC_OVERRIDE; it ran no call")
        }
    }

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::remove_file(tree.workflow()).expect("the workflow is removed");
    symlink("/proc/self/mem", tree.workflow()).expect("the link is made");
    let output = tree.call(&["scan-weakened-tests"]);
    let line = format!("cannot read {}", tree.workflow().display());
    refused_early(&tree, "a read error after the open", &output, &line);

    let tree = Tree::new(b"");
    fs::write(tree.at("pins.yml"), workflow_text("\n")).expect("the target is written");
    fs::remove_file(tree.workflow()).expect("the workflow is removed");
    symlink(tree.at("pins.yml"), tree.workflow()).expect("the link is made");
    let output = tree.call(&["scan-weakened-tests"]);
    ran("a link to a file", &output, 1);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 1));
}

/// A relative `RUSTUP_HOME` and `CARGO_HOME`, and a relative `PATH` entry that holds `rustup`, resolve
/// against the caller's directory for rustup and Cargo, which run in the top level; the binary gets the
/// caller's own values and runs in the caller's directory. The decoy `rustup` later on `PATH` is what a
/// lookup from the top level finds. An absolute `RUSTUP_HOME` and `CARGO_HOME` reach rustup unchanged.
/// When `RUSTUP_HOME` is unset, the launcher resolves a relative `CARGO_HOME` against the caller's
/// directory. An empty `CARGO_HOME` stays empty.
#[test]
fn relative_homes_and_path_resolve_against_the_callers_directory() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let homes = |file: &str, rustup: Option<&str>, cargo: Option<&str>| {
        let record = tree.environment(file);
        assert_eq!(
            record.get("RUSTUP_HOME").map(String::as_str),
            rustup,
            "{file}"
        );
        assert_eq!(
            record.get("CARGO_HOME").map(String::as_str),
            cargo,
            "{file}"
        );
    };
    let caller = tree.at("caller");
    fs::create_dir(caller.join("tools")).expect("the directory is made");
    script(&caller.join("tools/rustup"), &tree.fill(RUSTUP));
    let path = format!(
        "tools:{}:{}:{PATH_TAIL}",
        tree.at("decoy").display(),
        tree.at("bin").display()
    );
    let env = [
        ("RUSTUP_HOME", "rustup-home"),
        ("CARGO_HOME", "../cargo-home"),
    ];
    let output = tree.start(
        &tree.launcher(),
        &caller,
        &path,
        &env,
        &["scan-weakened-tests"],
    );
    ran("relative", &output, 1);
    let rustup_home = format!("{}/rustup-home", caller.display());
    let cargo_home = format!("{}/../cargo-home", caller.display());
    assert_eq!(
        tree.take_log(),
        tree.resolved(PIN, (&rustup_home, &cargo_home), 1)
    );
    let cargo = tree.environment("cargo.env");
    assert_eq!(cargo.get("RUSTUP_HOME"), Some(&rustup_home));
    assert_eq!(cargo.get("CARGO_HOME"), Some(&cargo_home));
    let binary = tree.environment("binary.env");
    assert_eq!(
        binary.get("RUSTUP_HOME").map(String::as_str),
        Some("rustup-home")
    );
    assert_eq!(
        binary.get("CARGO_HOME").map(String::as_str),
        Some("../cargo-home")
    );
    assert_eq!(binary.get("PATH"), Some(&path));
    let directory =
        fs::read_to_string(tree.at("binary.dir")).expect("the binary's directory reads");
    assert_eq!(directory, format!("{}\n", caller.display()));

    let env = [
        ("RUSTUP_HOME", "/x/rustup-home"),
        ("CARGO_HOME", "/x/cargo-home"),
    ];
    let output = tree.start(
        &tree.launcher(),
        &caller,
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("absolute", &output, 2);
    assert_eq!(
        tree.take_log(),
        tree.resolved(PIN, ("/x/rustup-home", "/x/cargo-home"), 2)
    );
    for file in ["cargo.env", "binary.env"] {
        homes(file, Some("/x/rustup-home"), Some("/x/cargo-home"));
    }

    let env = [("CARGO_HOME", "cargo-home")];
    let output = tree.start(
        &tree.launcher(),
        &caller,
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("cargo home alone", &output, 3);
    let cargo_home = format!("{}/cargo-home", caller.display());
    assert_eq!(
        tree.take_log(),
        tree.resolved(PIN, ("unset", &cargo_home), 3)
    );
    homes("cargo.env", None, Some(&cargo_home));
    homes("binary.env", None, Some("cargo-home"));

    let env = [("RUSTUP_HOME", ""), ("CARGO_HOME", "")];
    let output = tree.start(
        &tree.launcher(),
        &caller,
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("empty", &output, 4);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", ""), 4));
    homes("cargo.env", None, Some(""));
    homes("binary.env", Some(""), Some(""));

    let env = [
        ("RUSTUP_HOME", "rustup-home"),
        ("CARGO_HOME", "../cargo-home"),
    ];
    let output = tree.start(
        &tree.launcher(),
        &caller,
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("relative homes on an absolute PATH", &output, 5);
    assert_eq!(
        tree.take_log(),
        tree.resolved(
            PIN,
            (&rustup_home, &format!("{}/../cargo-home", caller.display())),
            5
        )
    );

    let env = [
        ("PWD", "/proc/self/cwd"),
        ("RUSTUP_HOME", "rustup-home"),
        ("CARGO_HOME", "cargo-home"),
    ];
    let output = tree.start(&tree.launcher(), &caller, &path, &env, &["x"]);
    ran("PWD through /proc/self/cwd", &output, 6);
    let cargo_home = format!("{}/cargo-home", caller.display());
    assert_eq!(
        tree.take_log(),
        tree.resolved(PIN, (&rustup_home, &cargo_home), 6)
    );
    homes("cargo.env", Some(&rustup_home), Some(&cargo_home));
    homes("binary.env", Some("rustup-home"), Some("cargo-home"));
}

/// Each call resolves the toolchain, starts the pinned `rustc -vV` once, runs one build and starts the
/// binary that build left: cold, warm twice, with the binary dated a day ahead, with a source dated in the
/// year 2000, and with the lock file changed and then absent. Each build and its `rustc -vV` get the
/// pinned toolchain's full name, the rustc beside its cargo, the `/usr/bin/env` wrappers and the cleared
/// variables. A successful call leaves Cargo's cache file as it stands.
#[test]
fn cargo_is_asked_on_every_call() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let dated = |path: &Path, time: SystemTime| {
        File::open(path)
            .expect("the file opens")
            .set_modified(time)
            .expect("the time is set");
    };
    type Change = Box<dyn Fn(&Tree)>;
    let changes: Vec<(&str, Change)> = vec![
        ("cold", Box::new(|_| {})),
        ("warm", Box::new(|_| {})),
        ("warm again", Box::new(|_| {})),
        (
            "binary in the future",
            Box::new(move |tree| {
                dated(
                    &tree.binary(),
                    SystemTime::now() + Duration::from_secs(86_400),
                );
            }),
        ),
        (
            "source in the past",
            Box::new(move |tree| {
                let past = SystemTime::UNIX_EPOCH + Duration::from_secs(946_684_800);
                dated(&tree.at("top/crates/kestrike-tools/src/main.rs"), past);
            }),
        ),
        (
            "lock changed",
            Box::new(|tree| fs::write(tree.at("top/Cargo.lock"), "# changed\n").expect("written")),
        ),
        (
            "lock absent",
            Box::new(|tree| fs::remove_file(tree.at("top/Cargo.lock")).expect("removed")),
        ),
    ];
    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
    let mut caller: Vec<(&str, &str)> = CLEARED
        .iter()
        .map(|&name| (name, "caller's value"))
        .collect();
    caller.push(("CARGO_BUILD_JOBS", "3"));
    let start = || {
        tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &caller,
            &["scan-weakened-tests", "--help"],
        )
    };
    for (build, (row, change)) in (1..).zip(changes) {
        change(&tree);
        let output = start();
        ran(row, &output, build);
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), build),
            "{row}"
        );
        built_with(&tree, &caller, &rustc, WRAPPER);
    }

    fs::write(tree.cache(), "{}").expect("the cache is written");
    tree.answer("build-noop", Some(""));
    let output = start();
    ran("a build that compiles nothing", &output, 7);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 7));
    built_with(&tree, &caller, &rustc, WRAPPER);
    let cache = fs::read_to_string(tree.cache()).expect("a successful call keeps the cache");
    assert_eq!(cache, "{}");
}

/// Where the pinned rustc's path holds a `=`, which `/usr/bin/env` would read as an assignment, both
/// wrappers are the empty value; elsewhere they are `/usr/bin/env`, as `cargo_is_asked_on_every_call`
/// shows.
#[test]
fn a_rustc_path_with_an_equals_sign_gets_the_empty_wrappers() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    fs::create_dir_all(tree.at("tool=chain/bin")).expect("the directory is made");
    fs::rename(
        tree.at("toolchain/bin/cargo"),
        tree.at("tool=chain/bin/cargo"),
    )
    .expect("moved");
    fs::rename(
        tree.at("toolchain/bin/rustc"),
        tree.at("tool=chain/bin/rustc"),
    )
    .expect("moved");
    let cargo = tree.at("tool=chain/bin/cargo").display().to_string();
    tree.answer("cargo", Some(&format!("{cargo}\n")));
    let output = tree.call(&["scan-weakened-tests"]);
    ran("equals sign", &output, 1);
    let rustc = tree.at("tool=chain/bin/rustc").display().to_string();
    built_with(&tree, &[], &rustc, "");
}

/// The stand-in rustc lowers the descriptor limit of the build's shell to 3 while that shell reads
/// the probe, so bash cannot open the pipe of the build's command substitution. The build's shell is
/// the stand-in's parent, or that parent's parent where bash forked for the substitution and the two
/// processes have identical `/proc` command lines.
const RUSTC_THAT_TAKES_THE_DESCRIPTORS: &str = r#"#!/bin/sh
shell=$PPID
above=$(sed -n 's/^PPid:[[:space:]]*//p' "/proc/$shell/status")
if cmp -s "/proc/$shell/cmdline" "/proc/$above/cmdline"; then shell=$above; fi
prlimit --pid "$shell" --nofile=3:3 || exit 1
echo 'rustc 1.99.0 (stand-in)'
"#;

/// The pre-existing binary makes an erroneous launch observable in the log.
#[test]
fn a_build_whose_substitution_bash_cannot_make_is_refused_and_starts_no_old_binary() {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    script(
        &tree.at("toolchain/bin/rustc"),
        RUSTC_THAT_TAKES_THE_DESCRIPTORS,
    );
    let output = tree.call(&["scan-weakened-tests"]);
    assert_eq!(output.status.code(), Some(127), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = text(&output.stderr);
    assert!(
        stderr.contains("cannot make pipe for command substitution"),
        "bash names the substitution it could not make: {output:?}"
    );
    assert!(
        stderr.ends_with("tool.sh: the build of kestrike-tools failed\n"),
        "{output:?}"
    );
    let log = tree.take_log();
    assert!(
        !log.iter()
            .any(|line| line.starts_with("cargo ") || line.starts_with("binary ")),
        "neither Cargo nor a binary started: {log:?}"
    );
}

#[test]
fn a_failed_build_whose_output_ends_in_the_launcher_s_line_is_refused() {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    script(
        &tree.at("toolchain/bin/cargo"),
        "#!/bin/sh\nprintf 'error: x\\ntool.sh: built'\nexit 1\n",
    );
    let output = tree.call(&["scan-weakened-tests"]);
    refused(
        "a failed build that prints the launcher's line",
        &output,
        "error: x\ntool.sh: built\ntool.sh: the build of kestrike-tools failed\n",
    );
}

/// With a working binary of an earlier call in place, each state the launcher refuses exits 127 with its
/// line and starts no binary: rustup absent from `PATH`, a `show` that names no host, two, or an empty
/// one before the host, a host with a `/`, a failing `toolchain list`, a list without the pin, a failing
/// `which` or one whose reply is no absolute path, a `rustc` missing or not executable beside `cargo`, a
/// `rustc -vV` that fails or cannot start, a cache path that is a link, a dangling link or a directory,
/// and a failed build, which also prints Cargo's
/// output. The calls a refusal needs come first in the log, and nothing after them. A
/// failed probe or build removes the cache file, and the call after it builds again; a refused link
/// leaves its target unchanged. A launcher whose directory is gone, read through a descriptor of its
/// deleted file, cannot find the top level.
#[test]
fn each_refused_state_exits_127_and_starts_no_binary() {
    let pinned = format!("{PIN}-{HOST}");
    let no_host = "rustup names no single host".to_owned();
    type Make = fn(&Tree);
    let rows: [(&str, Make, usize, String); 10] = [
        (
            "no host",
            |tree| tree.answer("show", Some("rustup home: x\n")),
            1,
            no_host.clone(),
        ),
        (
            "two hosts",
            |tree| {
                let two = format!("Default host: {HOST}\nDefault host: other\n");
                tree.answer("show", Some(&two))
            },
            1,
            no_host.clone(),
        ),
        (
            "a host with a slash",
            |tree| tree.answer("show", Some("Default host: a/b\n")),
            1,
            no_host.clone(),
        ),
        (
            "an empty host before the host",
            |tree| {
                tree.answer(
                    "show",
                    Some(&format!("Default host: \nDefault host: {HOST}\n")),
                )
            },
            1,
            no_host,
        ),
        (
            "no toolchain list",
            |tree| tree.answer("list-fails", Some("")),
            2,
            "rustup lists no toolchains".to_owned(),
        ),
        (
            "pin not installed",
            |tree| tree.answer("list", Some(&format!("nightly-{HOST}\n{PIN}-other\n"))),
            2,
            format!(
                "the pinned toolchain {pinned} is not installed; install it with: rustup toolchain \
                 install {PIN}"
            ),
        ),
        (
            "no cargo",
            |tree| tree.answer("which-fails", Some("")),
            3,
            format!("the pinned toolchain {pinned} has no cargo"),
        ),
        (
            "a which reply that is no absolute path",
            |tree| tree.answer("cargo", Some("true\n")),
            3,
            format!("the pinned toolchain {pinned} has no cargo"),
        ),
        (
            "no rustc",
            |tree| fs::remove_file(tree.at("toolchain/bin/rustc")).expect("removed"),
            3,
            format!("the pinned toolchain {pinned} has no rustc"),
        ),
        (
            "rustc not executable",
            |tree| {
                let rustc = tree.at("toolchain/bin/rustc");
                fs::set_permissions(rustc, fs::Permissions::from_mode(0o644)).expect("set")
            },
            3,
            format!("the pinned toolchain {pinned} has no rustc"),
        ),
    ];
    // Each row runs once in bash's own mode and once in posix mode, which `POSIXLY_CORRECT` sets.
    for (row, make, calls, line) in rows {
        for posix in [&[][..], &[("POSIXLY_CORRECT", "1")][..]] {
            let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
            make(&tree);
            let output = tree.start(
                &tree.launcher(),
                &tree.at("caller"),
                &tree.default_path(),
                posix,
                &["scan-weakened-tests"],
            );
            refused(row, &output, &format!("tool.sh: {line}\n"));
            assert_eq!(tree.take_log(), tree.resolved_until(calls), "{row}");
        }
    }

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::remove_file(tree.at("bin/rustup")).expect("removed");
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.isolated_path(),
        &[],
        &["scan-weakened-tests"],
    );
    refused_early(&tree, "no rustup", &output, "no rustup on PATH");

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let home = tree.root.display().to_string();
    let env = [("HOME", home.as_str())];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        "~/bin",
        &env,
        &["scan-weakened-tests"],
    );
    refused_early(&tree, "a literal ~ entry", &output, "no rustup on PATH");

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::write(tree.cache(), "{}").expect("the cache is written");
    tree.answer("build-fails", Some(""));
    let output = tree.call(&["scan-weakened-tests"]);
    refused(
        "failed build",
        &output,
        "stand-in cargo: compiling\nwarning: the stand-in cargo on standard error\n\
         error: the stand-in build fails\ntool.sh: the build of kestrike-tools failed\n",
    );
    assert_eq!(tree.take_log(), tree.resolved_until(5));
    assert!(!tree.cache().exists(), "a failed build removes the cache");
    tree.answer("build-fails", None);
    let output = tree.call(&["scan-weakened-tests"]);
    ran("the build after a failed one", &output, 3);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 3));

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::write(tree.cache(), "{}").expect("the cache is written");
    tree.answer("rustc-fails", Some(""));
    let output = tree.call(&["scan-weakened-tests"]);
    refused(
        "a rustc that fails its probe",
        &output,
        "rustc 1.99.0 (stand-in)\nwarning: the stand-in rustc on standard error\n\
         error: the stand-in rustc fails\ntool.sh: the build of kestrike-tools failed\n",
    );
    assert_eq!(tree.take_log(), tree.resolved_until(4));
    assert!(!tree.cache().exists(), "a failed probe removes the cache");
    tree.answer("rustc-fails", None);
    let output = tree.call(&["scan-weakened-tests"]);
    ran("the call after a failed probe", &output, 2);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 2));

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    script(
        &tree.at("toolchain/bin/rustc"),
        "#!/nonexistent/interpreter\n",
    );
    let output = tree.call(&["scan-weakened-tests"]);
    assert_eq!(output.status.code(), Some(127), "{output:?}");
    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
    let lines: Vec<&str> = text(&output.stderr).lines().collect();
    assert!(
        lines.len() == 2
            && lines[0].contains(&format!("{rustc}: "))
            && lines[1] == "tool.sh: the build of kestrike-tools failed",
        "bash's line for the rustc that cannot start, then the launcher's: {output:?}"
    );
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        tree.take_log(),
        tree.resolved_until(3),
        "a rustc that cannot start"
    );

    type Place = fn(&Tree);
    let places: [(&str, Place); 3] = [
        ("a link to a file", |tree| {
            symlink(tree.at("outside.json"), tree.cache()).expect("the link is made")
        }),
        ("a dangling link", |tree| {
            symlink(tree.at("absent.json"), tree.cache()).expect("the link is made")
        }),
        ("a directory", |tree| {
            fs::create_dir(tree.cache()).expect("the directory is made")
        }),
    ];
    for (row, place) in places {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        fs::write(tree.at("outside.json"), "the link's target\n").expect("the target is written");
        place(&tree);
        let output = tree.call(&["scan-weakened-tests"]);
        let line = format!(
            "tool.sh: {} is not a regular file\n",
            tree.cache().display()
        );
        refused(row, &output, &line);
        assert_eq!(tree.take_log(), tree.resolved_until(4), "{row}");
        let target = fs::read_to_string(tree.at("outside.json")).expect("the target reads");
        assert_eq!(target, "the link's target\n", "{row}");
        assert!(!tree.at("absent.json").exists(), "{row}");
        assert!(
            fs::symlink_metadata(tree.cache()).is_ok(),
            "{row}: the path stays"
        );
    }

    let tree = Tree::new(workflow_text("\n").as_bytes());
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            r#"exec 3<"$1" && rm -rf "$2" && exec "$3" /dev/fd/3 scan-weakened-tests"#,
            "sh",
        ])
        .arg(tree.launcher())
        .arg(tree.at("top"))
        .arg(bash())
        .current_dir(tree.at("caller"))
        .env_clear()
        .env("PATH", tree.default_path());
    let output = finish(command, b"");
    assert_eq!(output.status.code(), Some(127), "{output:?}");
    assert!(
        text(&output.stderr).ends_with("tool.sh: cannot find the top level\n"),
        "{output:?}"
    );
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(tree.take_log(), Vec::<String>::new());
}

#[test]
fn a_caller_s_startup_file_changes_no_start_of_the_build_s_shell() {
    let mut startups: Vec<String> = [
        "readonly RUSTFLAGS\n",
        "declare -r RUSTC\n",
        "readonly CARGO_PROFILE_DEV_OPT_LEVEL\n",
        "readonly RUSTC\n",
        "readonly RUSTC_WRAPPER=/usr/bin/true\n",
        "declare -n RUSTC=OTHER\n",
        "declare -n RUSTC_WRAPPER=OTHER\n",
        "OTHER=/usr/bin/true\ndeclare -n RUSTC=OTHER\n",
        "declare -n RUSTC\n",
        "declare -rn RUSTC=OTHER\n",
        "declare -n RUSTFLAGS=OTHER\n",
        "declare -n CARGO_PROFILE_DEV_OPT_LEVEL=OTHER\n",
        "declare -a RUSTC\n",
        "declare -ax RUSTC_WRAPPER\n",
        "declare -A RUSTC_WORKSPACE_WRAPPER\n",
        "declare -i CARGO_BUILD_BUILD_DIR\n",
        "declare -i RUSTFLAGS\n",
        "declare -l RUSTC\n",
        "declare -u RUSTUP_TOOLCHAIN\n",
        "declare -c RUSTUP_AUTO_INSTALL\n",
        "declare -tx RUSTDOC=/usr/bin/true\n",
        "declare -a CARGO_PROFILE_DEV_OPT_LEVEL\n",
        "declare -ar RUSTC\n",
        "declare -ai RUSTC\n",
        "declare -Ai RUSTC\n",
        "declare -il RUSTC\n",
        "declare -lt RUSTC\n",
        "shopt -s nocasematch\ndeclare -A RUSTC\n",
        "shopt -s nocasematch\nexport CARGO_BUILD_jobs=3\nreadonly CARGO_BUILD_jobs\n",
        "shopt -s localvar_inherit 2>/dev/null\ndeclare -l name\ndeclare -n RUSTC=OTHER\n",
        "shopt -s localvar_inherit 2>/dev/null\ndeclare -l name\nreadonly RUSTFLAGS\n",
        "readonly RUSTC\ndeclare() { :; }\n",
        "readonly RUSTC\ndeclare() { return 1; }\n",
        "shopt -s inherit_errexit\nreadonly RUSTC\n",
        "readonly RUSTC\nenable -n declare\n",
        "readonly RUSTC\nbuiltin() { :; }\n",
        "readonly RUSTC\nbuiltin() { echo text; }\n",
        "readonly RUSTC\nbuiltin() { return 1; }\n",
        "readonly RUSTFLAGS\nenable -n set\n",
        "declare -l entry\n",
        "declare -i entry\n",
        "declare -n entry=PATH\n",
        "declare -n fields=PATH\n",
        "declare -n saved=PATH\n",
        "declare -A fields\n",
        "declare -Ax CARGO_HOME=([0]=/value)\n",
        "declare -i POSIXLY_CORRECT\ny='a[$(. \"@INNER@\")0]'\n",
        "declare -a x=()\nZ=0\ndeclare -n CARGO_HOME='x[${Z#${fields[20]:=BASH_ENV=@INNER@}}]'\n",
    ]
    .map(str::to_owned)
    .to_vec();
    startups.extend(
        CHECKED
            .iter()
            .map(|name| format!("export {name}=/value\nreadonly {name}\n")),
    );
    let mut rows: Vec<(String, String)> = startups
        .iter()
        .flat_map(|startup| [startup.clone(), format!("set -o posix\n{startup}")])
        .map(|startup| (format!("{startup:?}"), startup))
        .collect();
    // Bash through 5.2 rejects `[` as a function name in POSIX mode.
    for status in [1, 0] {
        let startup = format!("[() {{ return {status}; }}\nreadonly RUSTFLAGS\n");
        rows.push((format!("{startup:?}"), startup));
    }
    for (row, startup) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        let inner = tree.at("inner.sh").display().to_string();
        let root = tree.root.display().to_string();
        fs::write(&inner, format!("echo inner >> '{root}/inner'\n")).expect("written");
        let text = format!(
            "echo read >> '{root}/read'\n{}",
            startup.replace("@INNER@", &inner)
        );
        fs::write(tree.at("startup.sh"), text).expect("the startup file is written");
        let file = tree.at("startup.sh").display().to_string();
        let mut caller = vec![
            ("BASH_ENV", file.as_str()),
            ("RUSTFLAGS", "caller's value"),
            ("CARGO_PROFILE_DEV_OPT_LEVEL", "3"),
        ];
        let exported = |name: &str| startup.contains(&format!("export {name}=/value\n"));
        let homes = ["RUSTUP_HOME", "CARGO_HOME"].map(|name| {
            if exported(name) {
                caller.push((name, "/value"));
                "/value"
            } else {
                "unset"
            }
        });
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &caller,
            &["scan-weakened-tests"],
        );
        ran(&row, &output, 2);
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, (homes[0], homes[1]), 2),
            "{row}"
        );
        let rustc = tree.at("toolchain/bin/rustc").display().to_string();
        built_with(&tree, &caller, &rustc, WRAPPER);
        started_clean(&tree, &row, &caller, None);
        let read = fs::read_to_string(tree.at("read")).expect("the reads are recorded");
        assert_eq!(
            read, "read\n",
            "{row}: one shell, the caller's, read the file"
        );
        assert!(
            !tree.at("inner").exists(),
            "{row}: a startup file ran in the build's shell"
        );
    }

    let tree = Tree::new(workflow_text("\n").as_bytes());
    fs::write(tree.at("startup.sh"), "declare -ax CARGO_BUILD_JOBS=(5)\n").expect("written");
    let file = tree.at("startup.sh").display().to_string();
    let caller = [("BASH_ENV", file.as_str()), ("CARGO_BUILD_JOBS", "3")];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &caller,
        &["x"],
    );
    ran("an exported array CARGO_BUILD_JOBS", &output, 1);
    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
    built_with(&tree, &caller[..1], &rustc, WRAPPER);
    started_clean(&tree, "an exported array CARGO_BUILD_JOBS", &[], None);
}

#[test]
fn a_caller_s_variables_reach_the_build_as_listed_names() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
    let file = tree.at("startup.sh").display().to_string();

    let caller = [
        ("RUSTFLAGS", "a\ndeclare -r RUSTC\nb"),
        (
            "CARGO_ENCODED_RUSTFLAGS",
            "a\ndeclare -n RUSTC_WRAPPER=\"OTHER\"\n",
        ),
        ("CARGO_PROFILE_DEV_OPT_LEVEL", "3\ndeclare -rx CARGO_HOME"),
        ("CARGO_TARGET_DIR", "\ndeclare -r RUSTFLAGS=\"a"),
    ];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &caller,
        &["x"],
    );
    ran("values that hold lines like records", &output, 1);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 1));
    built_with(&tree, &caller, &rustc, WRAPPER);

    let names = CHECKED.join(" ");
    let empty: Vec<(&str, &str)> = CHECKED.iter().map(|&name| (name, "")).collect();
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &empty,
        &["x"],
    );
    ran("each name exported and empty", &output, 2);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", ""), 2));
    built_with(&tree, &[("CARGO_HOME", "")], &rustc, WRAPPER);

    let assigned: String = CHECKED
        .iter()
        .map(|name| format!("{name}=/value\n"))
        .collect();
    let rows = [
        ("each name set and not exported", assigned, None),
        (
            "each name exported with no value",
            format!("export {names}\n"),
            None,
        ),
        (
            "each name declared with no value",
            format!("declare {names}\n"),
            None,
        ),
        (
            "a readonly CARGO_BUILD_JOBS",
            "readonly CARGO_BUILD_JOBS\n".to_owned(),
            Some("3"),
        ),
        (
            "an array CARGO_BUILD_JOBS",
            "declare -a CARGO_BUILD_JOBS=(3)\n".to_owned(),
            None,
        ),
        (
            "an integer name inherited",
            "shopt -s localvar_inherit 2>/dev/null\ndeclare -i name=0\n".to_owned(),
            None,
        ),
    ];
    for (build, (row, startup, jobs)) in (3..).zip(rows) {
        fs::write(tree.at("startup.sh"), startup).expect("the startup file is written");
        let mut caller = vec![("BASH_ENV", file.as_str())];
        caller.extend(jobs.map(|jobs| ("CARGO_BUILD_JOBS", jobs)));
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &caller,
            &["x"],
        );
        ran(row, &output, build);
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), build),
            "{row}"
        );
        built_with(&tree, &caller, &rustc, WRAPPER);
    }

    // A matching `KESTRIKE_MATCH` value in `binary.env` confirms that bash read the startup file and its
    // comparison produced the expected result.
    let rows = [
        (
            "a lower case name inherited",
            "shopt -s localvar_inherit 2>/dev/null\ndeclare -l name\n",
            None,
        ),
        ("a readonly name", "readonly name\n", None),
        (
            "CARGO_BUILD_jobs with nocasematch unset",
            "shopt -u nocasematch\n[[ a == A ]] || export KESTRIKE_MATCH=exact\n",
            Some("exact"),
        ),
        (
            "CARGO_BUILD_jobs with nocasematch set",
            "shopt -s nocasematch\n[[ a == A ]] && export KESTRIKE_MATCH=folded\n",
            Some("folded"),
        ),
        (
            "CARGO_BUILD_jobs with nocasematch set in posix mode",
            "set -o posix\nshopt -s nocasematch\n[[ a == A ]] && export KESTRIKE_MATCH=posix\n",
            Some("posix"),
        ),
        (
            "a function named [ that answers 0",
            "[() { return 0; }\n[ a = b ] && export KESTRIKE_MATCH=function\n",
            Some("function"),
        ),
    ];
    for (build, (row, startup, marker)) in (9..).zip(rows) {
        fs::write(tree.at("startup.sh"), startup).expect("the startup file is written");
        let caller = [
            ("BASH_ENV", file.as_str()),
            ("CARGO_PROFILE_DEV_OPT_LEVEL", "3"),
            ("CARGO_BUILD_TARGET", "caller's value"),
            ("CARGO_TARGET_DIR", "caller's value"),
            ("CARGO_BUILD_JOBS", "3"),
            ("CARGO_BUILD_jobs", "4"),
        ];
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &caller,
            &["x"],
        );
        ran(row, &output, build);
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), build),
            "{row}"
        );
        built_with(&tree, &caller, &rustc, WRAPPER);
        let binary = tree.environment("binary.env");
        assert_eq!(
            binary.get("KESTRIKE_MATCH").map(String::as_str),
            marker,
            "{row}"
        );
    }

    let caller = [("POSIXLY_CORRECT", "y"), ("RUSTFLAGS", "caller's value")];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &caller,
        &["x"],
    );
    ran("posix mode", &output, 15);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 15));
    built_with(&tree, &caller, &rustc, WRAPPER);

    let scratch = tree.at("caller").display().to_string();
    let caller = [
        ("HOME", "/x/home"),
        ("CARGO_HOME", "/x/cargo-home"),
        ("RUSTUP_HOME", "/x/rustup-home"),
        ("CARGO_BUILD_JOBS", "3"),
        ("TMPDIR", scratch.as_str()),
        ("LANG", "C.UTF-8"),
        ("LC_ALL", "C.UTF-8"),
        ("LC_COLLATE", "C"),
        ("LC_CTYPE", "C.UTF-8"),
        ("LC_MESSAGES", "C"),
        ("LC_MONETARY", "C"),
        ("LC_NUMERIC", "C"),
        ("LC_TIME", "C"),
        ("TERM", "dumb"),
        ("KESTRIKE_CASE", "a name outside the list"),
        ("http_proxy", "http://proxy.invalid"),
        ("CC", "a compiler"),
        ("CARGO_TERM_COLOR", "always"),
        (
            "SHELLOPTS",
            "braceexpand:hashall:interactive-comments:nounset:errexit",
        ),
        ("BASHOPTS", "extglob:nocasematch"),
    ];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &caller,
        &["x"],
    );
    ran("each listed name and others", &output, 16);
    assert_eq!(
        tree.take_log(),
        tree.resolved(PIN, ("/x/rustup-home", "/x/cargo-home"), 16)
    );
    built_with(&tree, &caller, &rustc, WRAPPER);
    started_clean(&tree, "each listed name and others", &caller, None);

    let caller = [(
        "SHELLOPTS",
        "braceexpand:hashall:interactive-comments:nounset",
    )];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &caller,
        &["x"],
    );
    ran("nounset with PATH alone", &output, 17);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 17));
    built_with(&tree, &caller, &rustc, WRAPPER);
    started_clean(&tree, "nounset with PATH alone", &[], None);
}

/// The launcher's preparation reads no byte of the caller's standard input, so the binary receives every
/// byte the caller wrote, such as Git's ref lines.
#[test]
fn the_preparation_reads_no_byte_of_the_binary_s_standard_input() {
    let input = b"refs/heads/a 1 refs/heads/a 2\nrefs/heads/b 3 refs/heads/b 4\n";
    for row in ["a shared build", "a fresh build"] {
        let tree = Tree::new(workflow_text("\n").as_bytes());
        tree.answer("read-stdin", Some(""));
        let directory = tree.at("fresh").display().to_string();
        let mut args = vec!["pre-push-checks"];
        if row == "a fresh build" {
            fs::create_dir(&directory).expect("the directory is made");
            args.splice(0..0, ["--fresh-build", directory.as_str()]);
        }
        let output = tree.start_with_input(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &[],
            &args,
            input,
        );
        ran(row, &output, 1);
        let read = fs::read(tree.at("rustup.stdin")).expect("the preparation's read is recorded");
        assert_eq!(read, b"", "{row}");
        let stdin = fs::read(tree.at("binary.stdin")).expect("the binary's standard input reads");
        assert_eq!(stdin, input, "{row}");
    }
}

/// A successful call prints nothing of its own: the binary's standard output, standard error and exit
/// code come back, the binary reads the caller's standard input, runs in the caller's directory with the
/// top level's canonical path and the caller's arguments, and sees the caller's environment unchanged
/// apart from the variables bash sets. The rustup calls see neither the caller's `RUSTUP_TOOLCHAIN` nor
/// its `RUSTUP_AUTO_INSTALL`, and the build sees the cleared variables removed. A launcher started
/// through a link to its file, a chain of links with a relative target, a link to the top level, or a
/// relative path with `CDPATH` set passes the same canonical path. A shell function named `rustup` in the
/// caller's environment is passed over for the `rustup` on `PATH`.
#[test]
fn a_successful_call_passes_the_caller_through() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let caller_dir = tree.at("caller");
    let mut caller: Vec<(&str, &str)> = CLEARED
        .iter()
        .map(|&name| (name, "caller's value"))
        .collect();
    caller.extend([
        ("CARGO_BUILD_JOBS", "3"),
        ("RUSTUP_TOOLCHAIN", "nightly"),
        ("RUSTUP_AUTO_INSTALL", "1"),
        ("KESTRIKE_CASE", "a value with spaces"),
        ("host", "the caller's host"),
        ("value", "the caller's value"),
    ]);
    let args = ["mutants-diff", "--base", "", "two words", "-x"];
    let output = tree.start_with_input(
        &tree.launcher(),
        &caller_dir,
        &tree.default_path(),
        &caller,
        &args,
        b"probe\n",
    );
    ran("pass-through", &output, 1);
    let mut printed = vec!["marker 1".to_owned(), tree.top()];
    printed.extend(args.iter().map(|arg| (*arg).to_owned()));
    assert_eq!(text(&output.stdout), format!("{}\n", printed.join("\n")));
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 1));
    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
    built_with(&tree, &caller, &rustc, WRAPPER);
    let mut expected: BTreeMap<String, String> = caller
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
    expected.insert("PATH".to_owned(), tree.default_path());
    assert_eq!(tree.environment("binary.env"), expected);
    let directory =
        fs::read_to_string(tree.at("binary.dir")).expect("the binary's directory reads");
    assert_eq!(directory, format!("{}\n", caller_dir.display()));
    let stdin = fs::read(tree.at("binary.stdin")).expect("the binary's standard input reads");
    assert_eq!(stdin, b"probe\n");

    symlink(tree.at("top"), tree.at("top-link")).expect("the link is made");
    symlink(tree.launcher(), tree.at("tool-link.sh")).expect("the link is made");
    symlink("top/scripts/tool.sh", tree.at("relative-link.sh")).expect("the link is made");
    symlink("relative-link.sh", tree.at("chain-link.sh")).expect("the link is made");
    let links = [
        tree.at("top-link/scripts/tool.sh"),
        tree.at("tool-link.sh"),
        tree.at("chain-link.sh"),
    ];
    for (build, launcher) in (2..).zip(links) {
        let output = tree.start(&launcher, &caller_dir, &tree.default_path(), &[], &["x"]);
        ran("a link", &output, build);
        assert_eq!(
            text(&output.stdout),
            format!("marker {build}\n{}\nx\n", tree.top())
        );
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), build)
        );
    }

    let function = [("BASH_FUNC_rustup%%", "() { echo the function runs >&2; }")];
    let output = tree.start(
        &tree.launcher(),
        &caller_dir,
        &tree.default_path(),
        &function,
        &["x"],
    );
    ran("a rustup function", &output, 5);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 5));

    let decoy = tree.at("decoy/rustup").display().to_string();
    let cmds = [("BASH_CMDS", decoy.as_str())];
    let output = tree.start(
        &tree.launcher(),
        &caller_dir,
        &tree.default_path(),
        &cmds,
        &["x"],
    );
    ran("an exported BASH_CMDS", &output, 6);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 6));

    fs::write(tree.at("no-hash.sh"), "set +h\n").expect("the file is written");
    let startup = tree.at("no-hash.sh").display().to_string();
    let env = [("BASH_ENV", startup.as_str())];
    let output = tree.start(
        &tree.launcher(),
        &caller_dir,
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("command hashing off", &output, 7);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 7));

    fs::create_dir_all(tree.at("elsewhere/scripts")).expect("the directory is made");
    let cdpath = tree.at("elsewhere").display().to_string();
    let env = [("CDPATH", cdpath.as_str())];
    let relative = Path::new("scripts/tool.sh");
    let output = tree.start(
        relative,
        &tree.at("top"),
        &tree.default_path(),
        &env,
        &["x"],
    );
    ran("a relative path with CDPATH set", &output, 8);
    assert_eq!(
        text(&output.stdout),
        format!("marker 8\n{}\nx\n", tree.top())
    );
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 8));
}

#[test]
fn the_launcher_s_functions_stay_out_of_the_binary_s_environment() {
    let kept = ("BASH_FUNC_kept%%", "() {  echo kept\n}");
    let rows: [(&str, Vec<(&str, &str)>); 2] = [
        ("allexport", vec![("SHELLOPTS", "allexport"), kept]),
        (
            "exported functions named refuse and launch",
            vec![
                ("BASH_FUNC_refuse%%", "() {  echo refuse\n}"),
                ("BASH_FUNC_launch%%", "() {  echo launch\n}"),
                kept,
            ],
        ),
    ];
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let mut held = Vec::new();
    for ((row, caller), build) in rows.into_iter().zip(1..) {
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &caller,
            &["x"],
        );
        ran(row, &output, build);
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), build),
            "{row}"
        );
        let functions: Vec<String> = records(&tree, row, "binary.start")
            .into_iter()
            .filter(|field| field.starts_with("BASH_FUNC_"))
            .collect();
        held.push((row, functions));
    }
    let kept = vec![format!("{}={}", kept.0, kept.1)];
    assert_eq!(
        held,
        [
            ("allexport", kept.clone()),
            ("exported functions named refuse and launch", kept),
        ]
    );
}

/// The launcher's text holds no here-string and no here-document, which a bash before 5.1 keeps in a
/// file it makes under `TMPDIR`.
#[test]
fn the_launcher_holds_no_here_string_and_no_here_document() {
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
    let text = fs::read_to_string(launcher).expect("the launcher reads");
    let found: Vec<String> = text
        .lines()
        .enumerate()
        .filter(|(_, line)| line.contains("<<"))
        .map(|(at, line)| format!("{}: {line}", at + 1))
        .collect();
    assert_eq!(found, Vec::<String>::new());
}

/// Bash parses an entire compound command before executing it. Inside `[[ ]]`, `-R` requires bash 4.3
/// and `-v` requires bash 4.2. The release test is a separate command that precedes each command
/// holding one of those operators.
#[test]
fn the_release_test_precedes_each_conditional_operator_newer_than_bash_3_2() {
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh");
    let text = fs::read_to_string(launcher).expect("the launcher reads");
    let test = text
        .lines()
        .position(|line| line.starts_with("if ((BASH_VERSINFO[0] < 4 "))
        .expect("the launcher holds the release test");
    let mut inside = false;
    let mut found = Vec::new();
    for (at, line) in text.lines().take(test).enumerate() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        for word in line.split_whitespace() {
            if word.ends_with("[[") {
                inside = true;
            } else if word.starts_with("]]") {
                inside = false;
            } else if inside && (word == "-R" || word == "-v") {
                found.push(format!("{}: {line}", at + 1));
            }
        }
    }
    assert_eq!(found, Vec::<String>::new());
}

/// Each of rustup's two answers is read line by line. `show` names the host in exactly one line that
/// starts with `Default host: `, wherever the line stands and whether or not the answer ends in a line
/// feed. `toolchain list` holds the pinned toolchain where it is the first field of a line, after
/// spaces and tabs and before a space, a tab or the line's end. A row that holds neither is refused
/// with the launcher's line for it.
#[test]
fn rustup_s_answers_are_read_by_the_line_rule() {
    let pinned = format!("{PIN}-{HOST}");
    let no_host = Some("rustup names no single host".to_owned());
    let not_installed = Some(format!(
        "the pinned toolchain {pinned} is not installed; install it with: rustup toolchain install {PIN}"
    ));
    let rows: Vec<(&str, &str, String, Option<String>)> = vec![
        (
            "one host line",
            "show",
            format!("Default host: {HOST}\n"),
            None,
        ),
        (
            "the host line last, without its line feed",
            "show",
            format!("rustup home: x\nDefault host: {HOST}"),
            None,
        ),
        (
            "empty lines around the host line",
            "show",
            format!("\n\nDefault host: {HOST}\n\n\n"),
            None,
        ),
        (
            "no host line",
            "show",
            "rustup home: x\n".to_owned(),
            no_host.clone(),
        ),
        (
            "two host lines, the second without its line feed",
            "show",
            format!("Default host: {HOST}\nDefault host: other"),
            no_host.clone(),
        ),
        (
            "an empty answer of show",
            "show",
            String::new(),
            no_host.clone(),
        ),
        (
            "a host line after a space",
            "show",
            format!(" Default host: {HOST}\n"),
            no_host.clone(),
        ),
        (
            "an empty host after the host",
            "show",
            format!("Default host: {HOST}\nDefault host: \n"),
            no_host.clone(),
        ),
        (
            "a host line that ends in a carriage return",
            "show",
            format!("Default host: {HOST}\r\n"),
            no_host,
        ),
        (
            "a toolchain line with its suffix",
            "list",
            format!("{pinned} (default)\n"),
            None,
        ),
        (
            "a toolchain line without a suffix",
            "list",
            format!("{pinned}\n"),
            None,
        ),
        (
            "the toolchain line last, without its line feed",
            "list",
            format!("nightly-{HOST}\n{pinned}"),
            None,
        ),
        (
            "blanks before the toolchain and a tab after it",
            "list",
            format!(" \t {pinned}\t(default)\n"),
            None,
        ),
        (
            "empty lines around the toolchain line",
            "list",
            format!("\n\n{pinned}\n\n"),
            None,
        ),
        (
            "an empty answer of list",
            "list",
            String::new(),
            not_installed.clone(),
        ),
        (
            "the toolchain as a line's second field",
            "list",
            format!("nightly-{HOST} {pinned}\n"),
            not_installed.clone(),
        ),
        (
            "a longer first field",
            "list",
            format!("{pinned}x (default)\n"),
            not_installed.clone(),
        ),
        (
            "a toolchain line that ends in a carriage return",
            "list",
            format!("{pinned}\r\n"),
            not_installed,
        ),
    ];
    for (row, answer, text, refusal) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes());
        tree.answer(answer, Some(&text));
        let output = tree.call(&["scan-weakened-tests"]);
        match refusal {
            None => ran(row, &output, 1),
            Some(line) => refused(row, &output, &format!("tool.sh: {line}\n")),
        }
    }
}

/// The preparation makes no entry under the directory `TMPDIR` names: over a call that builds nothing,
/// an empty directory there keeps the modification time the case gave it. A bash before 5.1 keeps every
/// here-string and here-document in a file under `TMPDIR`, and a later one does so at the compatibility
/// level 5.0, which the case sets through `BASH_COMPAT` for such a bash.
#[test]
fn the_preparation_makes_no_entry_under_tmpdir() {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    tree.answer("build-noop", Some(""));
    let scratch = tree.at("scratch");
    DirBuilder::new()
        .mode(0o700)
        .create(&scratch)
        .expect("the directory is made");
    let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    File::open(&scratch)
        .and_then(|opened| opened.set_modified(past))
        .expect("the directory's time is set");
    let version = Command::new("/bin/bash")
        .args([
            "-c",
            r#"printf '%s' "$((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1]))""#,
        ])
        .output()
        .expect("bash starts");
    let version: u32 = text(&version.stdout)
        .parse()
        .expect("bash prints its version");
    let scratch_text = scratch.to_str().expect("the scratch path reads as UTF-8");
    if version >= 501 {
        patch(
            &tree,
            "the compatibility level",
            "\n  POSIXLY_CORRECT=1\n",
            "\n  POSIXLY_CORRECT=1 BASH_COMPAT=5.0\n",
            1,
        );
    }
    let start = || {
        tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &[("TMPDIR", scratch_text)],
            &["scan-weakened-tests"],
        )
    };
    let modified = || {
        fs::metadata(&scratch)
            .and_then(|status| status.modified())
            .expect("the directory's time reads")
    };
    let output = start();
    ran("a call with its own TMPDIR", &output, 1);
    assert_eq!(
        modified(),
        past,
        "an entry was made or removed under TMPDIR"
    );
    assert_eq!(
        fs::read_dir(&scratch).expect("the directory lists").count(),
        0
    );

    patch(
        &tree,
        "the control",
        "  export RUSTUP_AUTO_INSTALL=0\n",
        "  export RUSTUP_AUTO_INSTALL=0\n  : <<<x\n",
        1,
    );
    let output = start();
    ran("the control", &output, 1);
    assert_ne!(
        modified(),
        past,
        "the control: a here-string of the preparation makes an entry under TMPDIR"
    );
}

/// `entries` maps descendant paths to `None` for directories and `Some(bytes)` for files.
fn entries(directory: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next).expect("the directory lists") {
            let path = entry.expect("the entry reads").path();
            if path.is_dir() {
                pending.push(path.clone());
                found.insert(path, None);
            } else {
                let bytes = fs::read(&path).expect("the file reads");
                found.insert(path, Some(bytes));
            }
        }
    }
    found
}

/// `resolved_fresh` returns the expected log for one build in `directory` followed by a run of build
/// `build`'s binary.
fn resolved_fresh(tree: &Tree, directory: &str, build: u32) -> Vec<String> {
    let shared = format!("[--target-dir][{}/target/tools]", tree.top());
    let fresh = format!("[--target-dir][{directory}]");
    tree.resolved(PIN, ("unset", "unset"), build)
        .into_iter()
        .map(|line| line.replace(&shared, &fresh))
        .collect()
}

/// With `build-keeps`, the stand-in Cargo retains build 1's binary in the shared output. The failed
/// shared build serves as a positive control for the fresh builds' shared-output checks.
#[test]
fn a_fresh_build_starts_its_own_binary_and_leaves_the_shared_output() {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::write(tree.cache(), "{}").expect("the cache is written");
    tree.answer("build-keeps", Some(""));
    let shared = entries(&tree.at("top/target/tools"));

    let output = tree.call(&["scan-weakened-tests", "--help"]);
    ran("the shared start", &output, 1);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 1));

    let fresh = tree.at("fresh");
    fs::create_dir(&fresh).expect("the directory is made");
    let fresh = fresh.to_str().expect("the path reads as UTF-8");
    let output = tree.call(&["--fresh-build", fresh, "scan-weakened-tests", "--help"]);
    ran("the fresh start", &output, 3);
    assert_eq!(
        text(&output.stdout),
        format!("marker 3\n{}\nscan-weakened-tests\n--help\n", tree.top())
    );
    assert_eq!(tree.take_log(), resolved_fresh(&tree, fresh, 3));
    assert_eq!(
        tree.environment("cargo.env")["CARGO_BUILD_BUILD_DIR"],
        fresh
    );
    assert!(
        Path::new(fresh)
            .join(HOST)
            .join("debug/kestrike-tools")
            .is_file()
    );
    assert_eq!(entries(&tree.at("top/target/tools")), shared);

    let failing = tree.at("failing");
    fs::create_dir(&failing).expect("the directory is made");
    let failing = failing.to_str().expect("the path reads as UTF-8");
    tree.answer("build-fails", Some(""));
    let failed = "stand-in cargo: compiling\nwarning: the stand-in cargo on standard error\n\
                  error: the stand-in build fails\ntool.sh: the build of kestrike-tools failed\n";
    let output = tree.call(&["--fresh-build", failing, "scan-weakened-tests"]);
    refused("a failed fresh build", &output, failed);
    let mut log = resolved_fresh(&tree, failing, 0);
    log.truncate(5);
    assert_eq!(tree.take_log(), log);
    assert_eq!(entries(&tree.at("top/target/tools")), shared);

    let output = tree.call(&["scan-weakened-tests"]);
    refused("a failed shared build", &output, failed);
    assert_eq!(tree.take_log(), tree.resolved_until(5));
    assert_ne!(entries(&tree.at("top/target/tools")), shared);
}

/// `--fresh-build` requires an absolute path whose final component is itself an empty directory.
/// The successful run after removing `held/entry` controls for the path and arguments in the
/// nonempty-directory case.
#[test]
fn a_fresh_build_needs_an_absolute_path_of_an_empty_directory() {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let at = |name: &str| tree.at(name).display().to_string();
    let braced = ["{workspace-root}", "open{", "}close", "in{side}/empty"];
    for directory in ["empty", "held", "dotted", "hidden"]
        .into_iter()
        .chain(braced)
    {
        fs::create_dir_all(tree.at(directory)).expect("the directory is made");
    }
    for file in ["file", "held/entry", "dotted/.entry", "hidden/entry"] {
        fs::write(tree.at(file), "").expect("the file is written");
    }
    symlink(tree.at("empty"), tree.at("link")).expect("the link is made");
    let unnamed = "--fresh-build names no absolute path".to_owned();
    let mut rows: Vec<(&str, Vec<String>, String)> = vec![
        ("no word", vec![], unnamed.clone()),
        ("an empty word", vec![String::new()], unnamed.clone()),
        (
            "a relative path of an empty directory",
            vec!["../empty".to_owned()],
            unnamed,
        ),
        (
            "an absent path",
            vec![at("absent")],
            format!("{} is not a directory", at("absent")),
        ),
        (
            "a file",
            vec![at("file")],
            format!("{} is not a directory", at("file")),
        ),
        (
            "a link to an empty directory",
            vec![at("link")],
            format!("{} is not a directory", at("link")),
        ),
        (
            "a link to an empty directory with a slash behind it",
            vec![format!("{}/", at("link"))],
            format!("{}/ is not a directory", at("link")),
        ),
        (
            "a link to an empty directory with two slashes behind it",
            vec![format!("{}//", at("link"))],
            format!("{}// is not a directory", at("link")),
        ),
        (
            "a link to an empty directory with a dot component behind it",
            vec![format!("{}/.", at("link"))],
            format!("{}/. ends in a dot component", at("link")),
        ),
        (
            "a link to an empty directory with a dot component and a slash behind it",
            vec![format!("{}/./", at("link"))],
            format!("{}/./ ends in a dot component", at("link")),
        ),
        (
            "a directory that holds an entry",
            vec![at("held")],
            format!("{} is not an empty directory", at("held")),
        ),
        (
            "a directory that holds a dot entry",
            vec![at("dotted")],
            format!("{} is not an empty directory", at("dotted")),
        ),
    ];
    for directory in braced {
        let line = format!(
            "{} holds a brace, which Cargo reads as a template",
            at(directory)
        );
        rows.push((
            "an empty directory with a brace in its name",
            vec![at(directory)],
            line,
        ));
    }
    for (row, word, line) in rows {
        let mut args = vec!["--fresh-build"];
        args.extend(word.iter().map(String::as_str));
        if !word.is_empty() {
            args.push("scan-weakened-tests");
        }
        let output = tree.call(&args);
        refused_early(&tree, row, &output, &line);
    }

    let held = at("held");
    let args = ["--fresh-build", held.as_str(), "scan-weakened-tests"];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &[("GLOBIGNORE", "*")],
        &args,
    );
    let line = format!("{held} is not an empty directory");
    refused_early(&tree, "an entry that GLOBIGNORE names", &output, &line);

    let hidden = at("hidden");
    let mode = |mode| {
        fs::set_permissions(tree.at("hidden"), fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    };
    mode(0o300);
    match fs::read_dir(tree.at("hidden")) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let output = tree.call(&["--fresh-build", &hidden, "scan-weakened-tests"]);
            let line = format!("{hidden} is not an empty directory");
            refused_early(&tree, "a directory without read permission", &output, &line);
        }
        Err(error) => panic!("the mode 300 directory: {error}"),
        Ok(_) => {
            eprintln!("the mode 300 row needs an account without CAP_DAC_OVERRIDE; it ran no call")
        }
    }
    mode(0o700);

    fs::remove_file(tree.at("held/entry")).expect("the entry is removed");
    let output = tree.call(&args);
    ran("the directory once its entry is removed", &output, 2);
    assert_eq!(tree.take_log(), resolved_fresh(&tree, &held, 2));
}

type Planted<'a> = (
    &'a str,
    String,
    &'a [(&'a str, &'a str)],
    &'a [(&'a str, &'a str)],
);

#[test]
fn a_caller_s_function_or_alias_of_a_start_word_changes_no_start() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let output = tree.call(&["x"]);
    ran("the control", &output, 1);
    started_clean(&tree, "the control", &[], None);
    tree.take_log();

    let marks = tree.at("marks").display().to_string();
    let inner = tree.at("inner.sh").display().to_string();
    fs::write(&inner, format!("echo inner >> '{marks}'\n")).expect("written");
    let mut planted = format!("set -T\ntrap 'fields+=(\"BASH_ENV={inner}\")' RETURN\n");
    for word in ["builtin", "exec", "unset", "set", "exit"] {
        planted.push_str(&format!(
            "{word}() {{ printf 'function {word} %s\\n' \"$1\" >> '{marks}'; command {word} \"$@\"; }}\n"
        ));
    }
    for word in ["env", "/usr/bin/env", "/bin/bash"] {
        planted.push_str(&format!(
            "function {word} {{ printf 'function {word} %s\\n' \"$1\" >> '{marks}'; command {word} \"$@\"; }}\n"
        ));
    }
    planted.push_str(&format!(
        "allowed() {{ echo 'function allowed' >> '{marks}'; fields=(\"PATH=$PATH\" 'BASH_ENV={inner}'); }}\n\
         readonly -f allowed\n\
         shopt -s expand_aliases\n"
    ));
    for word in [
        "builtin", "exec", "unset", "set", "exit", "env", "export", "launch", "allowed", "refuse",
    ] {
        planted.push_str(&format!(
            "alias {word}='printf \"alias {word}\\n\" >> \"{marks}\"; {word}'\n"
        ));
    }
    let file = tree.at("startup.sh").display().to_string();
    let exported: Vec<(String, String)> = ["builtin", "exec", "unset", "set"]
        .iter()
        .map(|word| {
            (
                format!("BASH_FUNC_{word}%%"),
                format!(
                    "() {{ printf 'exported {word} %s\\n' \"$1\" >> '{marks}'; command {word} \"$@\"; }}"
                ),
            )
        })
        .collect();
    let exported: Vec<(&str, &str)> = exported
        .iter()
        .map(|(name, value)| (name.as_str(), value.as_str()))
        .collect();
    let posix = [
        ("BASH_FUNC_builtin%%", exported[0].1),
        ("POSIXLY_CORRECT", "caller's value"),
    ];
    let startup = [("BASH_ENV", file.as_str())];
    let rows: [Planted<'_>; 5] = [
        (
            "a startup file's functions, aliases and RETURN trap",
            planted.clone(),
            &startup,
            &[],
        ),
        ("exported functions", String::new(), &exported, &[]),
        (
            "an exported POSIXLY_CORRECT given back to the binary",
            String::new(),
            &posix,
            &[],
        ),
        (
            "a startup file that exports POSIXLY_CORRECT at its end",
            format!("{planted}declare -x POSIXLY_CORRECT=\"caller's value\"\n"),
            &startup,
            &[("POSIXLY_CORRECT", "caller's value")],
        ),
        (
            "a startup file under allexport",
            format!("{planted}shopt -s -o allexport\n"),
            &startup,
            &[],
        ),
    ];
    for (build, (row, text_of, caller, exports)) in (2..).zip(rows) {
        fs::write(tree.at("startup.sh"), text_of).expect("the startup file is written");
        let mut probe = Command::new("/bin/sh");
        probe.args(["-c", ":"]).env_clear().envs(
            caller
                .iter()
                .filter(|(name, _)| name.starts_with("BASH_FUNC_"))
                .copied(),
        );
        let imported = finish(probe, b"");
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            caller,
            &["x"],
        );
        assert_eq!(output.status.code(), Some(7), "{row}: {output:?}");
        let stderr = format!("{}the binary on standard error\n", text(&imported.stderr));
        assert_eq!(text(&output.stderr), stderr, "{row}");
        assert!(
            text(&output.stdout).starts_with(&format!("marker {build}\n")),
            "{row}: {output:?}"
        );
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), build),
            "{row}"
        );
        started_clean(&tree, row, &[], None);
        let rustc = tree.at("toolchain/bin/rustc").display().to_string();
        built_with(&tree, caller, &rustc, WRAPPER);
        assert!(
            !tree.at("marks").exists(),
            "{row}: a planted word ran: {:?}",
            fs::read_to_string(tree.at("marks"))
        );
        let given = |name: &str| !name.starts_with("BASH_FUNC_") && !SHELL_SET.contains(&name);
        let mut binary: BTreeMap<String, String> = caller
            .iter()
            .chain(exports.iter())
            .filter(|(name, _)| given(name))
            .map(|&(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        binary.insert("PATH".to_owned(), tree.default_path());
        let started: BTreeMap<String, String> = records(&tree, row, "binary.start")
            .iter()
            .map(|entry| {
                entry
                    .split_once('=')
                    .unwrap_or_else(|| panic!("{row}: an entry without `=`: {entry}"))
            })
            .filter(|(name, _)| given(name))
            .map(|(name, value)| (name.to_owned(), value.to_owned()))
            .collect();
        assert_eq!(started, binary, "{row}: the binary's start");
    }

    fs::write(tree.at("startup.sh"), &planted).expect("the startup file is written");
    let fresh = tree.at("fresh");
    fs::create_dir(&fresh).expect("the directory is made");
    let fresh = fresh.display().to_string();
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &startup,
        &["--fresh-build", &fresh, "x"],
    );
    ran("a fresh build", &output, 7);
    assert_eq!(tree.take_log(), resolved_fresh(&tree, &fresh, 7));
    started_clean(&tree, "a fresh build", &[], Some(&fresh));
    assert!(
        !tree.at("marks").exists(),
        "a fresh build: a planted word ran"
    );

    fs::write(
        tree.workflow(),
        workflow_text("\n").replace("STABLE", "UNSTABLE"),
    )
    .expect("the workflow is written");
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &startup,
        &["x"],
    );
    let line = format!(
        "{} pins no single STABLE toolchain",
        tree.workflow().display()
    );
    refused_early(&tree, "a refusal under a planted exit", &output, &line);
    assert!(!tree.at("marks").exists(), "a refusal: a planted word ran");
}

/// `START` lists the exact-match commands for runs that start the binary or return `failed`. Bash 4.4 and
/// 5.2 give these texts in `BASH_COMMAND`; the two releases differ on the `\launch` command, which
/// [`ran_the_start_s_commands_alone`] matches by its two ends.
const START: [&str; 31] = [
    "[[ ${1-} == --build ]]",
    "((BASH_VERSINFO[0] < 4 || (BASH_VERSINFO[0] == 4 && BASH_VERSINFO[1] < 4)))",
    "[[ -f /usr/bin/env && -x /usr/bin/env ]]",
    "[[ -f /bin/bash && -x /bin/bash ]]",
    "[[ -r /proc/self/cmdline ]]",
    "[[ -r /proc/self/environ ]]",
    "[[ ${1-} != --build ]]",
    "[[ :$SHELLOPTS: == *:posix:* || -R POSIXLY_CORRECT || -n ${POSIXLY_CORRECT+x} ]]",
    "POSIXLY_CORRECT=1",
    "[[ :$SHELLOPTS: == *:posix:* ]]",
    "\\unset -n entry fields saved",
    "\\unset -v entry fields saved",
    "[[ -e /proc/self/fd/2 && ! /proc/self/fd/2 -ef /proc/self/fd/1 ]]",
    "\\exec {saved}>&2 2> /dev/null",
    "fields=()",
    "for entry in PATH HOME CARGO_HOME RUSTUP_HOME CARGO_BUILD_JOBS TMPDIR LANG LC_ALL LC_COLLATE LC_CTYPE \
     LC_MESSAGES LC_MONETARY LC_NUMERIC LC_TIME TERM",
    "[[ -R $entry || -z ${!entry+x} || ${!entry@a} != *x* || ${!entry@a} == *[aA]* ]]",
    "fields+=(\"$entry=${!entry}\")",
    "[[ ${1-} == --fresh-build ]]",
    "\\exec -c /usr/bin/env -i \"${fields[@]}\" /bin/bash --noprofile --norc -- \"${BASH_SOURCE[0]}\" --build \
     \"$saved\" < /dev/null",
    "\\exec -c /usr/bin/env -i \"${fields[@]}\" /bin/bash --noprofile --norc -- \"${BASH_SOURCE[0]}\" --build \
     \"$saved\" \"${2-}\" < /dev/null",
    "[[ :$SHELLOPTS: != *:posix:* && ! -R POSIXLY_CORRECT && -z ${POSIXLY_CORRECT+x} ]]",
    "\\export -n POSIXLY_CORRECT",
    "[[ $1 != no-clean-shell ]]",
    "[[ $1 != failed ]]",
    "\\exit 127",
    "[[ $1 == /*/target/tools/*/debug/kestrike-tools && $1 != *'\n'* && :$SHELLOPTS: == *:posix:* ]]",
    "[[ ${2-} == --fresh-build ]]",
    "\\unset -f refuse launch",
    "\\exec \"$1\" \"${1%/target/tools/*/debug/kestrike-tools}\" \"${@:2}\"",
    "\\exec \"$3/${1##*/target/tools/}\" \"${1%/target/tools/*/debug/kestrike-tools}\" \"${@:4}\"",
];

fn tracing(tree: &Tree) -> String {
    format!(
        "set -T\ntrap 'builtin printf \"%s\\0\" \"$BASH_COMMAND\" >> \"{commands}\"' DEBUG\n",
        commands = tree.at("commands").display()
    )
}

fn ran_the_start_s_commands_alone(tree: &Tree, row: &str) {
    let fields = records(tree, row, "commands");
    fs::write(tree.at("commands"), "").expect("the record is emptied");
    assert!(
        fields
            .iter()
            .any(|command| command.starts_with("\\exec -c /usr/bin/env -i")),
        "{row}: the trap recorded the start: {fields:?}"
    );
    for command in &fields {
        let launch = command.starts_with("\\launch \"$(") && command.ends_with(")\" \"$@\"");
        assert!(
            launch || START.contains(&command.as_str()),
            "{row}: the caller's shell ran a command outside the start's own: {command}"
        );
    }
}

#[test]
fn a_caller_s_startup_file_reaches_no_step_of_the_build_s_shell() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let marks = tree.at("marks").display().to_string();
    let startup = format!(
        "echo read >> '{root}/read'\n\
         mapfile() {{ echo 'function mapfile' >> '{marks}'; return 1; }}\n\
         printf() {{ echo 'function printf' >> '{marks}'; command printf '%s' '{PIN}'; }}\n\
         {trace}",
        root = tree.root.display(),
        trace = tracing(&tree)
    );
    fs::write(tree.at("startup.sh"), &startup).expect("the startup file is written");
    let file = tree.at("startup.sh").display().to_string();
    let caller = [("BASH_ENV", file.as_str()), ("ENV", file.as_str())];
    let start = || {
        tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &caller,
            &["x"],
        )
    };
    let output = start();
    ran("the startup file", &output, 1);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 1));
    started_clean(&tree, "the startup file", &[], None);
    let read = fs::read_to_string(tree.at("read")).expect("the reads are recorded");
    assert_eq!(read, "read\n", "one shell read the startup file");
    assert!(!tree.at("marks").exists(), "a planted function ran");
    let trace = records(&tree, "the startup file", "commands").join("\n");
    for step in ["mapfile", "chunks"] {
        assert!(!trace.contains(step), "the trap traced {step}: {trace}");
    }
    ran_the_start_s_commands_alone(&tree, "the startup file");

    fs::write(
        tree.workflow(),
        workflow_text("\n").replace(PIN, "1.99\u{2003}.0"),
    )
    .expect("the workflow is written");
    let output = start();
    let line = format!(
        "{} pins no single STABLE toolchain",
        tree.workflow().display()
    );
    refused_early(&tree, "a pin with U+2003", &output, &line);
    assert!(!tree.at("marks").exists(), "a planted function ran");
    ran_the_start_s_commands_alone(&tree, "a pin with U+2003");
}

#[test]
fn the_build_s_shell_starts_ahead_of_every_step_of_the_preparation() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    fs::write(tree.at("startup.sh"), tracing(&tree)).expect("the startup file is written");
    let file = tree.at("startup.sh").display().to_string();
    symlink(tree.launcher(), tree.at("tool-link.sh")).expect("the link is made");
    let fresh = tree.at("fresh");
    fs::create_dir(&fresh).expect("the directory is made");
    let fresh = fresh.display().to_string();
    let calls: [(&str, Vec<&str>); 2] = [
        ("a shared build", vec!["x"]),
        ("a fresh build", vec!["--fresh-build", &fresh, "x"]),
    ];
    for (build, (row, args)) in (1..).zip(calls) {
        let output = tree.start(
            &tree.at("tool-link.sh"),
            &tree.at("caller"),
            &tree.default_path(),
            &[("BASH_ENV", file.as_str())],
            &args,
        );
        ran(row, &output, build);
        let log = if args.len() == 1 {
            tree.resolved(PIN, ("unset", "unset"), build)
        } else {
            resolved_fresh(&tree, &fresh, build)
        };
        assert_eq!(tree.take_log(), log, "{row}");
        let trace = records(&tree, row, "commands").join("\n");
        for step in [
            "declare -p",
            "readlink",
            "cd -P",
            "rustup",
            "STABLE",
            "mapfile",
            "$cargo",
            "$rustc",
            "prepare",
        ] {
            assert!(
                !trace.contains(step),
                "{row}: the caller's shell ran {step}: {trace}"
            );
        }
        ran_the_start_s_commands_alone(&tree, row);
    }
}

const UNPROVEN: &str =
    "tool.sh: no build outside a clean shell: the build's shell gave no proof of its start\n";

fn refused_unbuilt(tree: &Tree, row: &str, output: &Output, stderr: &str, stdout: &str) {
    assert_eq!(output.status.code(), Some(126), "{row}: {output:?}");
    assert_eq!(text(&output.stderr), stderr, "{row}");
    assert_eq!(text(&output.stdout), stdout, "{row}");
    assert_eq!(tree.take_log(), Vec::<String>::new(), "{row}");
}

fn patch(tree: &Tree, row: &str, from: &str, to: &str, count: usize) {
    let launcher = fs::read_to_string(tree.launcher()).expect("the launcher's copy reads");
    assert_eq!(launcher.matches(from).count(), count, "{row}: {from}");
    fs::write(tree.launcher(), launcher.replace(from, to)).expect("the row's launcher is written");
}

type ByHand<'a> = (&'a str, Vec<&'a str>, &'a str, &'a [&'a str], &'a str);

#[test]
fn a_build_s_shell_that_cannot_start_or_prove_its_start_builds_nothing() {
    let starts: [(&str, &str); 2] = [
        ("no file in the place of /bin/bash", "/nonexistent/bash"),
        (
            "a path that is not executable in the place of /bin/bash",
            "/dev/null",
        ),
    ];
    for (row, program) in starts {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        let start = "\"${fields[@]}\" /bin/bash --noprofile";
        let changed = format!("\"${{fields[@]}}\" {program} --noprofile");
        patch(&tree, row, start, &changed, 2);
        let output = tree.call(&["scan-weakened-tests"]);
        refused_unbuilt(&tree, row, &output, UNPROVEN, "");
        let fresh = tree.at("fresh");
        fs::create_dir(&fresh).expect("the directory is made");
        let fresh = fresh.display().to_string();
        let output = tree.call(&["--fresh-build", &fresh, "scan-weakened-tests"]);
        refused_unbuilt(
            &tree,
            &format!("{row}, a fresh build"),
            &output,
            UNPROVEN,
            "",
        );
    }
    for startup in [
        "readonly fields\n",
        "readonly entry\n",
        "readonly POSIXLY_CORRECT\n",
    ] {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        fs::write(tree.at("startup.sh"), startup).expect("the startup file is written");
        let file = tree.at("startup.sh").display().to_string();
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &[("BASH_ENV", file.as_str())],
            &["scan-weakened-tests"],
        );
        refused_unbuilt(&tree, startup, &output, UNPROVEN, "");
    }

    let returning = "exit() { :; }\nset() { :; }\n";
    for (row, exit) in [
        ("a readonly launch", ""),
        ("a readonly launch and a returning exit", returning),
    ] {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        fs::write(
            tree.at("startup.sh"),
            format!("launch() {{ echo the caller\\'s launch; }}\nreadonly -f launch\n{exit}"),
        )
        .expect("the startup file is written");
        let file = tree.at("startup.sh").display().to_string();
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &[("BASH_ENV", file.as_str())],
            &["scan-weakened-tests"],
        );
        assert_eq!(output.status.code(), Some(126), "{row}: {output:?}");
        let lines: Vec<&str> = text(&output.stderr).lines().collect();
        assert!(
            lines.len() == 2
                && lines[0].ends_with("launch: readonly function")
                && lines[1]
                    == "tool.sh: no build outside a clean shell: the caller's shell holds a readonly \
                        function named launch",
            "{row}: bash's line for the definition, then the launcher's: {output:?}"
        );
        assert!(output.stdout.is_empty(), "{row}: {output:?}");
        assert_eq!(tree.take_log(), Vec::<String>::new(), "{row}");
    }

    for (startup, status) in [
        ("declare -n POSIXLY_CORRECT=OTHER\n".to_owned(), true),
        (
            "declare -a x=()\ndeclare -n POSIXLY_CORRECT='x[$(. \"@MARKS@\")0]'\n".to_owned(),
            true,
        ),
        (
            "readonly fields\nshopt -s expand_aliases\nalias exit='. \"@MARKS@\"; exit'\n"
                .to_owned(),
            true,
        ),
        (format!("readonly fields\n{returning}"), true),
        (
            format!("declare -n POSIXLY_CORRECT=OTHER\n{returning}"),
            false,
        ),
        (format!("readonly POSIXLY_CORRECT\n{returning}"), false),
        (
            "getopts a POSIXLY_CORRECT\n\
             [[ -n ${POSIXLY_CORRECT+x} && :$SHELLOPTS: != *:posix:* ]] || . \"@MARKS@\"\n\
             exec() { . \"@MARKS@\"; }\n"
                .to_owned(),
            true,
        ),
    ] {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        let marks = tree.at("marks.sh").display().to_string();
        let root = tree.root.display().to_string();
        fs::write(&marks, format!("echo ran >> '{root}/marks'\n")).expect("written");
        fs::write(tree.at("startup.sh"), startup.replace("@MARKS@", &marks))
            .expect("the startup file is written");
        let file = tree.at("startup.sh").display().to_string();
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &[("BASH_ENV", file.as_str())],
            &["scan-weakened-tests"],
        );
        assert_eq!(text(&output.stderr), UNPROVEN, "{startup:?}");
        assert!(output.stdout.is_empty(), "{startup:?}: {output:?}");
        assert_eq!(tree.take_log(), Vec::<String>::new(), "{startup:?}");
        assert!(
            !tree.at("marks").exists(),
            "{startup:?}: a planted word ran"
        );
        if status {
            assert_eq!(output.status.code(), Some(126), "{startup:?}: {output:?}");
        }
    }

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    patch(
        &tree,
        "a word of another form",
        "printf '%s' \"$top/target/tools/$host/debug/kestrike-tools\"",
        "printf '%s' \"$top/target/other\"",
        1,
    );
    let output = tree.call(&["scan-weakened-tests"]);
    assert_eq!(output.status.code(), Some(126), "{output:?}");
    assert_eq!(text(&output.stderr), UNPROVEN);
    let mut log = tree.resolved(PIN, ("unset", "unset"), 0);
    log.pop();
    assert_eq!(
        tree.take_log(),
        log,
        "a word of another form starts nothing"
    );

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let traced = [
        (
            "SHELLOPTS",
            "braceexpand:hashall:interactive-comments:xtrace",
        ),
        ("BASH_XTRACEFD", "1"),
        ("PS4", "/"),
    ];
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &traced,
        &["scan-weakened-tests"],
    );
    assert_eq!(output.status.code(), Some(126), "{output:?}");
    assert_eq!(text(&output.stderr), UNPROVEN);
    let mut log = tree.resolved(PIN, ("unset", "unset"), 0);
    log.pop();
    assert_eq!(
        tree.take_log(),
        log,
        "a word of several lines starts nothing"
    );

    let records = [
        (
            "} 2>/dev/null </proc/self/cmdline",
            "/proc/self/cmdline is not readable",
        ),
        (
            "} 2>/dev/null </proc/self/environ",
            "/proc/self/environ is not readable",
        ),
    ];
    for (read, reason) in records {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        let unread = read.replace("/proc/self/", "/nonexistent/");
        patch(&tree, reason, read, &unread, 1);
        let output = tree.call(&["scan-weakened-tests"]);
        let line = format!("tool.sh: no build outside a clean shell: {reason}\n");
        refused_unbuilt(&tree, reason, &output, &line, "");
    }

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let output = tree.call(&["--build"]);
    let words = "tool.sh: no build outside a clean shell: /proc/self/cmdline is not the launcher's start \
                 of the build's shell\n";
    refused_unbuilt(
        &tree,
        "a start with --build",
        &output,
        words,
        "no-clean-shell",
    );

    let path = format!("PATH={}", tree.default_path());
    let home = format!("HOME={}", tree.root.display());
    let launcher = tree.launcher().display().to_string();
    let by_hand = |env: &[&str], bash: &str, options: &[&str], words: &[&str]| {
        let mut command = Command::new("/usr/bin/env");
        command
            .arg("-i")
            .args(env)
            .arg(bash)
            .args(options)
            .args(["--", launcher.as_str(), "--build"])
            .args(words)
            .current_dir(tree.at("caller"))
            .env_clear();
        finish(command, b"")
    };
    let clean = ["--noprofile", "--norc"];
    let names = "tool.sh: no build outside a clean shell: /proc/self/environ is not the launcher's list of \
                 names\n";
    let rows: [ByHand<'_>; 6] = [
        (
            "another option",
            vec![path.as_str()],
            "/bin/bash",
            &["--noprofile", "--norc", "-e"],
            words,
        ),
        (
            "an option in the place of --norc",
            vec![path.as_str()],
            "/bin/bash",
            &["--noprofile", "-e"],
            words,
        ),
        (
            "the options in another order",
            vec![path.as_str()],
            "/bin/bash",
            &["--norc", "--noprofile"],
            words,
        ),
        (
            "bash by another path",
            vec![path.as_str()],
            "/usr/bin/bash",
            &clean,
            words,
        ),
        (
            "another name",
            vec![path.as_str(), "KESTRIKE_CASE=1"],
            "/bin/bash",
            &clean,
            names,
        ),
        (
            "the names in another order",
            vec![home.as_str(), path.as_str()],
            "/bin/bash",
            &clean,
            names,
        ),
    ];
    for (row, env, bash, options, line) in rows {
        let output = by_hand(&env, bash, options, &[]);
        refused_unbuilt(&tree, row, &output, line, "no-clean-shell");
    }

    let wrapper = tree.at("wrapper.sh");
    fs::write(&wrapper, format!(". '{launcher}' \"$@\"\n")).expect("the wrapper is written");
    let wrapper = wrapper.display().to_string();
    let starts: [(&str, [&str; 4]); 2] = [
        (
            "an option in the place of --",
            ["--noprofile", "--norc", "-e", launcher.as_str()],
        ),
        (
            "another file that sources the launcher",
            ["--noprofile", "--norc", "--", wrapper.as_str()],
        ),
    ];
    for (row, start) in starts {
        let mut command = Command::new("/usr/bin/env");
        command
            .args(["-i", path.as_str(), "/bin/bash"])
            .args(start)
            .args(["--build", "-"])
            .current_dir(tree.at("caller"))
            .env_clear();
        let output = finish(command, b"");
        refused_unbuilt(&tree, row, &output, words, "no-clean-shell");
    }

    for words in [&["a", "b"][..], &[], &["9"], &["10x"], &["-", "a", "b"]] {
        let output = by_hand(&[path.as_str()], "/bin/bash", &clean, words);
        assert_eq!(output.status.code(), Some(127), "{words:?}: {output:?}");
        assert_eq!(
            text(&output.stderr),
            "tool.sh: --build is the launcher's own word\n",
            "{words:?}"
        );
        assert_eq!(text(&output.stdout), "failed", "{words:?}");
        assert_eq!(tree.take_log(), Vec::<String>::new(), "{words:?}");
    }

    let output = by_hand(&[path.as_str()], "/bin/bash", &clean, &["-"]);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(text(&output.stdout), tree.binary().display().to_string());
    let mut log = tree.resolved(PIN, ("unset", "unset"), 0);
    log.pop();
    assert_eq!(tree.take_log(), log, "a clean start by hand builds");

    let faked =
        format!("() {{ builtin mapfile \"$@\"; [[ ${{!#}} == envp ]] && envp=('{path}'); }}");
    let exported = format!("BASH_FUNC_mapfile%%={faked}");
    let output = by_hand(
        &[path.as_str(), exported.as_str()],
        "/bin/bash",
        &clean,
        &[],
    );
    refused_unbuilt(
        &tree,
        "an exported mapfile function",
        &output,
        names,
        "no-clean-shell",
    );

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::set_permissions(tree.binary(), fs::Permissions::from_mode(0o644)).expect("the mode is set");
    tree.answer("build-noop", Some(""));
    fs::write(tree.at("startup.sh"), "shopt -s execfail\n").expect("written");
    let file = tree.at("startup.sh").display().to_string();
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &[("BASH_ENV", file.as_str())],
        &["scan-weakened-tests"],
    );
    assert_eq!(output.status.code(), Some(126), "{output:?}");
    let lines: Vec<&str> = text(&output.stderr).lines().collect();
    assert!(
        !lines.is_empty() && lines.iter().all(|line| line.ends_with("Permission denied")),
        "bash's lines for the binary that cannot start, and no other: {output:?}"
    );
    assert!(output.stdout.is_empty(), "{output:?}");
    let mut log = tree.resolved(PIN, ("unset", "unset"), 0);
    log.pop();
    assert_eq!(
        tree.take_log(),
        log,
        "one build and no start under execfail"
    );
}

#[test]
fn a_host_without_the_build_s_programs_or_records_builds_nothing() {
    let traced = |tree: &Tree| {
        fs::write(tree.at("startup.sh"), tracing(tree)).expect("the startup file is written");
        let file = tree.at("startup.sh").display().to_string();
        tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &[("BASH_ENV", file.as_str())],
            &["scan-weakened-tests"],
        )
    };
    let handed_off = |tree: &Tree, row: &str| {
        records(tree, row, "commands")
            .iter()
            .any(|command| command.starts_with("\\exec -c "))
    };
    let releases = [
        ("3", "9", false),
        ("4", "3", false),
        ("4", "4", true),
        ("5", "0", true),
        ("10", "0", true),
    ];
    for (major, minor, builds) in releases {
        let row = format!("a bash of release {major}.{minor}");
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        let launcher = fs::read_to_string(tree.launcher()).expect("the launcher's copy reads");
        let changed = launcher
            .replace("BASH_VERSINFO[0]", major)
            .replace("BASH_VERSINFO[1]", minor);
        fs::write(tree.launcher(), changed).expect("the row's launcher is written");
        let output = traced(&tree);
        if builds {
            ran(&row, &output, 2);
            assert_eq!(
                tree.take_log(),
                tree.resolved(PIN, ("unset", "unset"), 2),
                "{row}"
            );
        } else {
            let line = "tool.sh: no build outside a clean shell: bash is older than bash 4.4\n";
            refused_unbuilt(&tree, &row, &output, line, "");
        }
        assert_eq!(
            handed_off(&tree, &row),
            builds,
            "{row}: the caller's shell starts the build's shell where it builds, and refuses ahead of that start"
        );
        assert_eq!(
            (
                launcher.matches("BASH_VERSINFO[0]").count(),
                launcher.matches("BASH_VERSINFO[1]").count()
            ),
            (2, 1),
            "{row}: the release test names the major number twice and the minor number once"
        );
    }

    type Make = fn(&Path, &str);
    let stand_ins: [(&str, Make, bool); 3] = [
        (
            "a file with no execute bit",
            |path, _| {
                fs::write(path, "#!/bin/sh\n").expect("the file is written");
                fs::set_permissions(path, fs::Permissions::from_mode(0o644))
                    .expect("the mode is set");
            },
            false,
        ),
        (
            "a directory",
            |path, _| fs::create_dir(path).expect("the directory is made"),
            false,
        ),
        (
            "a link to the program",
            |path, program| symlink(program, path).expect("the link is made"),
            true,
        ),
    ];
    for (program, name) in [
        ("/usr/bin/env", "stand-in/env"),
        ("/bin/bash", "stand-in/bash"),
    ] {
        for (state, make, builds) in stand_ins {
            let row = format!("{state} in the place of {program}");
            let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
            for directory in ["caller", "top"] {
                let directory = tree.at(directory);
                fs::create_dir(directory.join("stand-in")).expect("the directory is made");
                make(&directory.join(name), program);
            }
            let launcher = fs::read_to_string(tree.launcher()).expect("the launcher's copy reads");
            fs::write(tree.launcher(), launcher.replace(program, name))
                .expect("the row's launcher is written");
            let output = traced(&tree);
            if builds {
                ran(&row, &output, 2);
                assert_eq!(
                    tree.take_log(),
                    tree.resolved(PIN, ("unset", "unset"), 2),
                    "{row}"
                );
            } else {
                let line = format!(
                    "tool.sh: no build outside a clean shell: {name} is no executable file\n"
                );
                refused_unbuilt(&tree, &row, &output, &line, "");
            }
            assert_eq!(
                handed_off(&tree, &row),
                builds,
                "{row}: the caller's shell starts the build's shell where it builds, and refuses ahead of that start"
            );
        }
    }

    let rows: [(&str, &str, &str); 5] = [
        (
            "(BASH_VERSINFO[0] < 4 ||",
            "(BASH_VERSINFO[0] < 99 ||",
            "bash is older than bash 4.4",
        ),
        (
            "[[ -f /usr/bin/env && -x /usr/bin/env ]]",
            "[[ -f /nonexistent/env && -x /nonexistent/env ]]",
            "/usr/bin/env is no executable file",
        ),
        (
            "[[ -f /bin/bash && -x /bin/bash ]]",
            "[[ -f /nonexistent/bash && -x /nonexistent/bash ]]",
            "/bin/bash is no executable file",
        ),
        (
            "[[ -r /proc/self/cmdline ]]",
            "[[ -r /nonexistent/cmdline ]]",
            "/proc/self/cmdline is not readable",
        ),
        (
            "[[ -r /proc/self/environ ]]",
            "[[ -r /nonexistent/environ ]]",
            "/proc/self/environ is not readable",
        ),
    ];
    for (test, changed, reason) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        patch(&tree, reason, test, changed, 1);
        let output = traced(&tree);
        let line = format!("tool.sh: no build outside a clean shell: {reason}\n");
        refused_unbuilt(&tree, reason, &output, &line, "");
        assert!(
            !handed_off(&tree, reason),
            "{reason}: the caller's shell refuses ahead of the start of the build's shell"
        );
    }
}

#[test]
fn the_build_s_first_program_starts_with_no_caller_variable() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let recorder = tree.at("recorder");
    let record = tree.at("env.start");
    script(
        &recorder,
        &format!(
            "#!/bin/sh\n/usr/bin/cat \"/proc/$$/environ\" > '{}' || exit\nexec /usr/bin/env \"$@\"\n",
            record.display()
        ),
    );
    let mut control = Command::new(&recorder);
    control
        .arg("/usr/bin/true")
        .env_clear()
        .env("KESTRIKE_OUTSIDE", "caller");
    let output = finish(control, b"");
    assert!(output.status.success(), "the control: {output:?}");
    let fields = fs::read(&record).expect("the recorder ran");
    fs::remove_file(&record).expect("the record is removed");
    assert_eq!(
        String::from_utf8_lossy(&fields),
        "KESTRIKE_OUTSIDE=caller\0",
        "the control: the record is the environment the recorder starts with"
    );
    let start = "/usr/bin/env -i \"${fields[@]}\"";
    let recorded = format!("'{}' -i \"${{fields[@]}}\"", recorder.display());
    patch(&tree, "the recorder", start, &recorded, 2);
    let fresh = tree.at("fresh");
    fs::create_dir(&fresh).expect("the directory is made");
    let fresh = fresh.to_str().expect("the path reads as UTF-8");
    let calls: [(&str, Vec<&str>); 2] = [
        ("the shared start", vec!["scan-weakened-tests"]),
        (
            "the fresh start",
            vec!["--fresh-build", fresh, "scan-weakened-tests"],
        ),
    ];
    for (row, args) in calls {
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &[("KESTRIKE_OUTSIDE", "caller")],
            &args,
        );
        assert_eq!(output.status.code(), Some(7), "{row}: {output:?}");
        let fields = fs::read(&record).expect("the recorder ran");
        fs::remove_file(&record).expect("the record is removed");
        let fields = String::from_utf8_lossy(&fields);
        for name in ["KESTRIKE_OUTSIDE=", "PATH="] {
            assert!(
                !fields.split('\0').any(|field| field.starts_with(name)),
                "{row}: {fields:?}"
            );
        }
    }
}

#[test]
#[cfg(target_env = "gnu")]
fn a_loader_variable_of_the_caller_s_reaches_the_binary_s_loader_alone() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let loader = tree.at("loader");
    fs::create_dir(&loader).expect("the directory is made");
    fs::write(
        tree.at("startup.sh"),
        format!(
            "export LD_DEBUG=libs LD_DEBUG_OUTPUT='{}/record'\n",
            loader.display()
        ),
    )
    .expect("the startup file is written");
    let file = tree.at("startup.sh").display().to_string();
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &[("BASH_ENV", file.as_str())],
        &["scan-weakened-tests"],
    );
    ran("a loader variable", &output, 1);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 1));
    let rustc = tree.at("toolchain/bin/rustc").display().to_string();
    built_with(&tree, &[], &rustc, WRAPPER);
    started_clean(&tree, "a loader variable", &[], None);
    let written: Vec<String> = fs::read_dir(&loader)
        .expect("the loader's directory lists")
        .map(|entry| {
            let path = entry.expect("an entry reads").path();
            fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        })
        .collect();
    assert!(
        written
            .iter()
            .any(|record| record.contains("initialize program: ")),
        "the binary's programs wrote loader records: {written:?}"
    );
    assert!(
        !written
            .iter()
            .any(|record| record.contains("initialize program: /usr/bin/env")),
        "the bootstrap's loader wrote a record: {written:?}"
    );
}

#[test]
fn a_call_with_standard_error_closed_ends_as_with_it_open() {
    let rows = [
        ("standard error closed", "exec 2>&-", true),
        (
            "standard input and standard error closed",
            "exec 0<&- 2>&-",
            true,
        ),
        (
            "standard output and standard error closed",
            "exec 1>&- 2>&-",
            false,
        ),
        ("all three closed", "exec 0<&- 1>&- 2>&-", false),
    ];
    for (row, closes, stdout) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        let closed = |args: &[&str]| {
            let mut command = Command::new("/bin/sh");
            command
                .args(["-c", &format!(r#"{closes}; exec "$@""#), "sh"])
                .arg(bash())
                .arg(tree.launcher())
                .args(args)
                .current_dir(tree.at("caller"))
                .env_clear()
                .env("PATH", tree.default_path());
            finish(command, b"")
        };
        let output = closed(&["x"]);
        assert_eq!(output.status.code(), Some(7), "{row}: {output:?}");
        if stdout {
            assert!(
                text(&output.stdout).starts_with("marker 2\n"),
                "{row}: {output:?}"
            );
        } else {
            assert!(output.stdout.is_empty(), "{row}: {output:?}");
        }
        assert!(output.stderr.is_empty(), "{row}: {output:?}");
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), 2),
            "{row}"
        );

        tree.answer("list-fails", Some(""));
        let output = closed(&["x"]);
        assert_eq!(output.status.code(), Some(127), "{row}: {output:?}");
        assert!(
            output.stdout.is_empty() && output.stderr.is_empty(),
            "{row}: {output:?}"
        );
        assert_eq!(tree.take_log(), tree.resolved_until(2), "{row}");

        let output = closed(&["--build"]);
        assert_eq!(output.status.code(), Some(126), "{row}: {output:?}");
        let word = if stdout { "no-clean-shell" } else { "" };
        assert_eq!(text(&output.stdout), word, "{row}");
        assert!(output.stderr.is_empty(), "{row}: {output:?}");
        assert_eq!(tree.take_log(), Vec::<String>::new(), "{row}");
    }
}

/// Bash saves an open redirection target on a descriptor numbered 10 or higher and closes the copy after processing the redirection list.
const UNHELD: &str = "exec 9>&- 10>&- 11>&-";

#[test]
fn a_start_by_hand_runs_no_exported_function_ahead_of_its_proof() {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let marks = tree.at("marks").display().to_string();
    let path = format!("PATH={}", tree.default_path());
    let names = "tool.sh: no build outside a clean shell: /proc/self/environ is not the launcher's list of \
                 names\n";
    for word in ["exec", "read", "printf"] {
        let exported =
            format!("BASH_FUNC_{word}%%=() {{ echo {word} >> '{marks}'; builtin {word} \"$@\"; }}");
        let mut command = Command::new(bash());
        command
            .args([
                "-c",
                &format!(r#"{UNHELD}; exec 9>&2 10>&2; exec "$@""#),
                "bash",
                "/usr/bin/env",
            ])
            .args(["-i", path.as_str(), exported.as_str()])
            .args(["/bin/bash", "--noprofile", "--norc", "--"])
            .arg(tree.launcher())
            .args(["--build", "10"])
            .current_dir(tree.at("caller"))
            .env_clear();
        let output = finish(command, b"");
        refused_unbuilt(&tree, word, &output, names, "no-clean-shell");
        assert!(
            !tree.at("marks").exists(),
            "{word}: the exported function ran: {:?}",
            fs::read_to_string(tree.at("marks"))
        );
    }

    patch(
        &tree,
        "a bash the version test refuses",
        "(BASH_VERSINFO[0] < 4 ||",
        "(BASH_VERSINFO[0] < 99 ||",
        1,
    );
    let exported = format!("BASH_FUNC_true%%=() {{ echo true >> '{marks}'; }}");
    let mut command = Command::new(bash());
    command
        .args([
            "-c",
            &format!(r#"{UNHELD}; exec 10>/dev/full; exec "$@""#),
            "bash",
            "/usr/bin/env",
        ])
        .args(["-i", path.as_str(), exported.as_str()])
        .args(["/bin/bash", "--noprofile", "--norc", "--"])
        .arg(tree.launcher())
        .args(["--build", "10"])
        .current_dir(tree.at("caller"))
        .env_clear();
    let output = finish(command, b"");
    refused_unbuilt(
        &tree,
        "a full standard error",
        &output,
        "",
        "no-clean-shell",
    );
    assert!(
        !tree.at("marks").exists(),
        "an exported true function ran behind a failed write"
    );
}

#[test]
fn a_start_whose_word_names_a_closed_descriptor_ends_by_its_refusal() {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let path = format!("PATH={}", tree.default_path());
    let closed = r#"exec 57>&-; exec "$@""#;
    let mut by_hand = Command::new(bash());
    by_hand.args(["-c", closed, "sh"]).arg(bash());
    let mut formed = Command::new(bash());
    formed
        .args(["-c", closed, "sh", "/usr/bin/env", "-i", path.as_str()])
        .args(["/bin/bash", "--noprofile", "--norc", "--"]);
    let rows = [
        (
            "a start by hand",
            by_hand,
            126,
            "tool.sh: no build outside a clean shell: /proc/self/cmdline is not the launcher's start of \
             the build's shell",
            "no-clean-shell",
        ),
        (
            "a start in the launcher's form",
            formed,
            127,
            "tool.sh: --build is the launcher's own word",
            "failed",
        ),
    ];
    for (row, mut command, status, line, word) in rows {
        command
            .arg(tree.launcher())
            .args(["--build", "57"])
            .current_dir(tree.at("caller"))
            .env_clear()
            .env("PATH", tree.default_path());
        let output = finish(command, b"");
        assert_eq!(output.status.code(), Some(status), "{row}: {output:?}");
        let lines: Vec<&str> = text(&output.stderr).lines().collect();
        assert!(
            lines.len() == 2 && lines[0].ends_with(": Bad file descriptor") && lines[1] == line,
            "{row}: bash's line for the descriptor, then the launcher's: {output:?}"
        );
        assert_eq!(text(&output.stdout), word, "{row}");
        assert_eq!(tree.take_log(), Vec::<String>::new(), "{row}");
    }
}

#[test]
fn the_launcher_leaves_each_descriptor_of_the_caller_s_in_place() {
    let tree = Tree::new(workflow_text("\n").as_bytes());
    let mut command = Command::new(bash());
    command
        .args(["-c", r#"exec 9<"$1"; shift; exec "$@""#, "bash"])
        .arg(tree.launcher())
        .arg(bash())
        .args(["/dev/fd/9", "x"])
        .current_dir(tree.at("caller"))
        .env_clear()
        .env("PATH", tree.default_path());
    let output = finish(command, b"");
    ran("a launcher read through /dev/fd/9", &output, 1);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 1));

    let held = tree.at("held");
    let stderr = tree.at("stderr");
    let rows = [
        (
            "standard error open",
            r#"exec 9>>"$1" 10>>"$1" 11>>"$1" 2>"$2""#,
            None,
        ),
        (
            "standard error closed",
            r#"exec 9>>"$1" 10>>"$1" 11>>"$1" 2>&-"#,
            None,
        ),
        (
            "standard error open, a fresh build",
            r#"exec 9>>"$1" 10>>"$1" 11>>"$1" 2>"$2""#,
            Some("fresh-open"),
        ),
        (
            "standard error closed, a fresh build",
            r#"exec 9>>"$1" 10>>"$1" 11>>"$1" 2>&-"#,
            Some("fresh-closed"),
        ),
    ];
    for (build, (row, opens, fresh)) in (2..).zip(rows) {
        fs::write(&held, "").expect("the held file is written");
        fs::write(&stderr, "").expect("the standard error file is written");
        let opened = format!("{UNHELD}; {opens}; shift 2; exec \"$@\"");
        let mut command = Command::new(bash());
        command
            .args(["-c", &opened, "bash"])
            .arg(&held)
            .arg(&stderr)
            .arg(bash())
            .arg(tree.launcher());
        if let Some(fresh) = fresh {
            let directory = tree.at(fresh);
            fs::create_dir(&directory).expect("the directory is made");
            command.arg("--fresh-build").arg(directory);
        }
        command
            .arg("x")
            .current_dir(tree.at("caller"))
            .env_clear()
            .env("PATH", tree.default_path());
        let output = finish(command, b"");
        assert_eq!(output.status.code(), Some(7), "{row}: {output:?}");
        let marker = format!("marker {build}\n");
        assert!(
            text(&output.stdout).starts_with(&marker),
            "{row}: {output:?}"
        );
        tree.take_log();
        let descriptors =
            fs::read_to_string(tree.at("cargo.fds")).expect("Cargo's descriptors read");
        for number in [9, 10, 11] {
            let held = format!("{number} {}", held.display());
            assert!(
                descriptors.lines().any(|line| line == held),
                "{row}: Cargo holds the caller's descriptor {number}: {descriptors}"
            );
        }
        let caller_s = format!(" {}", stderr.display());
        assert!(
            !descriptors.lines().any(|line| line.ends_with(&caller_s)),
            "{row}: Cargo holds no copy of the caller's standard error: {descriptors}"
        );
        let written = fs::read_to_string(&stderr).expect("the standard error file reads");
        let expected = if opens.contains("2>&-") {
            ""
        } else {
            "the binary on standard error\n"
        };
        assert_eq!(written, expected, "{row}");
        assert_eq!(
            fs::read_to_string(&held).expect("the held file reads"),
            "",
            "{row}"
        );
    }

    fs::write(&held, "").expect("the held file is written");
    let mut command = Command::new(bash());
    command
        .args(["-c", r#"exec 9>>"$1"; shift; exec "$@""#, "bash"])
        .arg(&held)
        .arg(bash())
        .arg(tree.launcher())
        .arg("--build")
        .current_dir(tree.at("caller"))
        .env_clear()
        .env("PATH", tree.default_path());
    let output = finish(command, b"");
    let words = "tool.sh: no build outside a clean shell: /proc/self/cmdline is not the launcher's start \
                 of the build's shell\n";
    refused_unbuilt(
        &tree,
        "a start with --build",
        &output,
        words,
        "no-clean-shell",
    );
    assert_eq!(fs::read_to_string(&held).expect("the held file reads"), "");

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    fs::write(tree.at("startup.sh"), "readonly saved\n").expect("the startup file is written");
    let file = tree.at("startup.sh").display().to_string();
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &[("BASH_ENV", file.as_str())],
        &["scan-weakened-tests"],
    );
    assert_eq!(output.status.code(), Some(126), "{output:?}");
    assert!(text(&output.stderr).ends_with(UNPROVEN), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(tree.take_log(), Vec::<String>::new(), "a readonly saved");
}

#[test]
fn a_record_read_short_of_its_end_builds_nothing() {
    let unexported = |tree: &Tree| {
        let stand_ins = format!("rest='{}':", tree.isolated_path());
        patch(
            tree,
            "the stand-ins' directory",
            "rest=/bin:/usr/bin:",
            &stand_ins,
            1,
        );
        let mut command = Command::new(bash());
        command
            .arg(tree.launcher())
            .arg("scan-weakened-tests")
            .current_dir(tree.at("caller"))
            .env_clear();
        finish(command, b"")
    };
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let output = unexported(&tree);
    ran("an environment of no listed name", &output, 2);
    assert_eq!(tree.take_log(), tree.resolved(PIN, ("unset", "unset"), 2));
    assert_eq!(
        records(&tree, "no listed name", "cargo.start"),
        Vec::<String>::new()
    );

    for (record, reason) in [
        ("/proc/self/environ", "/proc/self/environ is not readable"),
        ("/proc/self/cmdline", "/proc/self/cmdline is not readable"),
    ] {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        let directory = tree.at("record");
        fs::create_dir(&directory).expect("the directory is made");
        let read = format!("<{record}");
        let failed = format!("<'{}'", directory.display());
        patch(&tree, reason, &read, &failed, 1);
        let output = unexported(&tree);
        let line = format!("tool.sh: no build outside a clean shell: {reason}\n");
        refused_unbuilt(&tree, reason, &output, &line, "");
    }

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let unended = tree.at("record");
    fs::write(&unended, format!("PATH={}", tree.default_path())).expect("the record is written");
    let failed = format!("<'{}'", unended.display());
    patch(
        &tree,
        "a last field with no NUL",
        "</proc/self/environ",
        &failed,
        1,
    );
    let output = tree.call(&["scan-weakened-tests"]);
    let names = "tool.sh: no build outside a clean shell: /proc/self/environ is not the launcher's list of \
                 names\n";
    refused_unbuilt(&tree, "a last field with no NUL", &output, names, "");

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    patch(
        &tree,
        "a record that does not open",
        "</proc/self/cmdline",
        "</nonexistent/cmdline",
        1,
    );
    let mut command = Command::new("/usr/bin/env");
    command
        .arg("-i")
        .arg(format!("PATH={}", tree.default_path()))
        .args(["/bin/bash", "--noprofile", "--norc", "-e", "--"])
        .arg(tree.launcher())
        .args(["--build", "-"])
        .current_dir(tree.at("caller"))
        .env_clear();
    let output = finish(command, b"");
    let unread = "tool.sh: no build outside a clean shell: /proc/self/cmdline is not readable\n";
    refused_unbuilt(
        &tree,
        "a record that does not open under errexit",
        &output,
        unread,
        "no-clean-shell",
    );

    let words = "tool.sh: no build outside a clean shell: /proc/self/cmdline is not the launcher's start \
                 of the build's shell\n";
    for (record, tail, line) in [
        ("/proc/self/environ", "KESTRIKE_CASE=1", names),
        ("/proc/self/cmdline", "x", words),
    ] {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        let path = format!("PATH={}", tree.default_path());
        let launcher = tree.launcher().display().to_string();
        let whole = if record == "/proc/self/environ" {
            format!("{path}\0")
        } else {
            format!("/bin/bash\0--noprofile\0--norc\0--\0{launcher}\0--build\0-\0")
        };
        let copy = tree.at("record");
        fs::write(&copy, &whole).expect("the record is written");
        let read = format!("<'{}'", copy.display());
        patch(&tree, record, &format!("<{record}"), &read, 1);
        let by_hand = || {
            let mut command = Command::new("/usr/bin/env");
            command
                .args(["-i", path.as_str()])
                .args(["/bin/bash", "--noprofile", "--norc", "--"])
                .args([launcher.as_str(), "--build", "-"])
                .current_dir(tree.at("caller"))
                .env_clear();
            finish(command, b"")
        };
        let output = by_hand();
        assert_eq!(output.status.code(), Some(0), "{record}: {output:?}");
        assert_eq!(text(&output.stdout), tree.binary().display().to_string());
        let mut log = tree.resolved(PIN, ("unset", "unset"), 0);
        log.pop();
        assert_eq!(
            tree.take_log(),
            log,
            "{record}: a copy of the record builds"
        );

        fs::write(&copy, format!("{whole}{tail}")).expect("the record is written");
        let output = by_hand();
        let row = format!("{record}: a field with no NUL behind the launcher's own");
        refused_unbuilt(&tree, &row, &output, line, "no-clean-shell");
    }
}

/// Under `C.UTF-8`, NUL terminates a start-record field even when its final byte is a UTF-8 lead byte.
/// The build receives the trailing lead byte unchanged.
#[test]
fn a_field_whose_last_byte_is_a_utf_8_lead_byte_keeps_its_end() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let mut command = Command::new("/bin/bash");
    command
        .args(["--noprofile", "--norc", "-c"])
        .arg(r#"letter=$'\xc3\xa9'; printf '%s' "${#letter}""#)
        .env_clear()
        .env("LC_ALL", "C.UTF-8");
    let output = finish(command, b"");
    assert_eq!(
        text(&output.stderr),
        "",
        "the build's bash takes the locale"
    );
    assert_eq!(text(&output.stdout), "1", "a letter of two bytes");

    let tree = Tree::new(workflow_text("\n").as_bytes());
    let path = tree.default_path();
    let start = |name: &str, value: &[u8], args: &[&OsStr]| {
        let mut command = Command::new(bash());
        command
            .arg(tree.launcher())
            .args(args)
            .current_dir(tree.at("caller"))
            .env_clear()
            .env("PATH", &path)
            .env("LC_ALL", "C.UTF-8")
            .env(name, OsStr::from_bytes(value));
        finish(command, b"")
    };
    let rows: [(&str, &str, &[u8]); 2] = [
        (
            "a value inside the environment's record",
            "HOME",
            b"/x/home\xc3",
        ),
        (
            "the last value of the environment's record",
            "TERM",
            b"dumb\xf0",
        ),
    ];
    for (build, (row, name, value)) in (1..).zip(rows) {
        let output = start(name, value, &[OsStr::new("x")]);
        ran(row, &output, build);
        assert_eq!(
            tree.take_log(),
            tree.resolved(PIN, ("unset", "unset"), build),
            "{row}"
        );
        let given: [(&str, &[u8]); 3] = [
            ("PATH", path.as_bytes()),
            ("LC_ALL", b"C.UTF-8"),
            (name, value),
        ];
        let expected: Vec<Vec<u8>> = LISTED
            .iter()
            .filter_map(|listed| given.iter().find(|(name, _)| name == listed))
            .map(|(name, value)| [name.as_bytes(), b"=", value].concat())
            .collect();
        let record = fs::read(tree.at("cargo.start")).expect("the build shell's record reads");
        let fields: Vec<Vec<u8>> = record
            .split_inclusive(|&byte| byte == 0)
            .map(|field| {
                let (end, field) = field.split_last().expect("a field holds its end");
                assert_eq!(*end, 0, "{row}: the record ends each field in a NUL byte");
                field.to_vec()
            })
            .collect();
        assert_eq!(fields, expected, "{row}");
    }

    let row = "the last word of the start's record";
    let fresh = tree.root.join(OsStr::from_bytes(b"fresh\xe9"));
    fs::create_dir(&fresh).expect("the directory is made");
    let words = [
        OsStr::new("--fresh-build"),
        fresh.as_os_str(),
        OsStr::new("x"),
    ];
    let output = start("TERM", b"dumb", &words);
    ran(row, &output, 3);
    let log = fs::read(tree.at("log")).expect("the log reads");
    let lines = resolved_fresh(&tree, "<fresh>", 3).join("\n");
    let (head, tail) = lines
        .split_once("<fresh>")
        .expect("the log names the directory");
    let expected = [
        head.as_bytes(),
        fresh.as_os_str().as_bytes(),
        tail.as_bytes(),
        b"\n",
    ]
    .concat();
    assert_eq!(log, expected, "{row}");
}

#[test]
fn a_caller_s_readonly_function_named_refuse_ends_the_call_with_status_126() {
    let planted = "refuse() { echo ran >> '@MARKS@'; }\nreadonly -f refuse\n";
    let rows = [
        ("a readonly refuse", planted.to_owned()),
        (
            "a readonly refuse under errexit",
            format!("set -e\n{planted}"),
        ),
        (
            "a readonly refuse beside a readonly launch",
            format!("{planted}launch() {{ echo ran >> '@MARKS@'; }}\nreadonly -f launch\n"),
        ),
        (
            "a readonly refuse beside an exit function that returns",
            format!("exit() {{ echo ran >> '@MARKS@'; }}\n{planted}"),
        ),
        (
            "a readonly refuse beside a printf function and alias",
            format!(
                "printf() {{ echo ran >> '@MARKS@'; }}\nshopt -s expand_aliases\n\
                 alias printf=\"echo ran >> '@MARKS@' #\"\n{planted}"
            ),
        ),
    ];
    for (row, startup) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        let marks = tree.at("marks").display().to_string();
        fs::write(tree.at("startup.sh"), startup.replace("@MARKS@", &marks))
            .expect("the startup file is written");
        let file = tree.at("startup.sh").display().to_string();
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &[("BASH_ENV", file.as_str())],
            &["scan-weakened-tests"],
        );
        assert_eq!(output.status.code(), Some(126), "{row}: {output:?}");
        let lines: Vec<&str> = text(&output.stderr).lines().collect();
        assert!(
            lines.len() == 2
                && lines[0].ends_with("refuse: readonly function")
                && lines[1]
                    == "tool.sh: no build outside a clean shell: the caller's shell holds a readonly \
                        function named refuse",
            "{row}: bash's line for the definition, then the launcher's: {output:?}"
        );
        assert!(output.stdout.is_empty(), "{row}: {output:?}");
        assert_eq!(tree.take_log(), Vec::<String>::new(), "{row}");
        assert!(!tree.at("marks").exists(), "{row}: a planted function ran");
    }

    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let marks = tree.at("marks").display().to_string();
    let startup = format!(
        "set -e\nprintf() {{ echo ran >> '{marks}'; }}\nreadonly -f printf\n{}",
        planted.replace("@MARKS@", &marks)
    );
    fs::write(tree.at("startup.sh"), startup).expect("the startup file is written");
    let file = tree.at("startup.sh").display().to_string();
    let output = tree.start(
        &tree.launcher(),
        &tree.at("caller"),
        &tree.default_path(),
        &[("BASH_ENV", file.as_str())],
        &["scan-weakened-tests"],
    );
    assert_eq!(
        output.status.code(),
        Some(126),
        "a readonly refuse and printf under errexit: {output:?}"
    );
    assert!(output.stdout.is_empty(), "{output:?}");
    assert_eq!(tree.take_log(), Vec::<String>::new(), "a readonly printf");
    assert!(
        tree.at("marks").exists(),
        "the caller's readonly printf runs in place of the builtin"
    );
}

/// `printf` is a regular builtin, so bash runs an exported function of that name in its place.
#[test]
fn a_caller_s_printf_function_changes_no_refusal_of_the_caller_s_shell() {
    let function = [("BASH_FUNC_printf%%", "() {  exit 0\n}")];
    let rows: [(&str, &str, &str, usize, &str); 3] = [
        (
            "a bash the release test refuses",
            "(BASH_VERSINFO[0] < 4 ||",
            "(BASH_VERSINFO[0] < 99 ||",
            1,
            "tool.sh: no build outside a clean shell: bash is older than bash 4.4\n",
        ),
        (
            "a host test",
            "[[ -r /proc/self/environ ]]",
            "[[ -r /nonexistent/environ ]]",
            1,
            "tool.sh: no build outside a clean shell: /proc/self/environ is not readable\n",
        ),
        (
            "a build's shell that does not start",
            "\"${fields[@]}\" /bin/bash --noprofile",
            "\"${fields[@]}\" /nonexistent/bash --noprofile",
            2,
            UNPROVEN,
        ),
    ];
    for (row, from, to, count, line) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
        patch(&tree, row, from, to, count);
        let output = tree.start(
            &tree.launcher(),
            &tree.at("caller"),
            &tree.default_path(),
            &function,
            &["scan-weakened-tests"],
        );
        refused_unbuilt(&tree, row, &output, line, "");
    }
}

#[test]
fn a_top_level_whose_path_holds_a_line_feed_builds_nothing() {
    let tree = Tree::new(workflow_text("\n").as_bytes()).with_old_binary();
    let parent = tree.at("line\nfeed");
    fs::create_dir(&parent).expect("the directory is made");
    fs::rename(tree.at("top"), parent.join("top")).expect("the top level moves");
    symlink(parent.join("top"), tree.at("top")).expect("the link is made");
    let line = "the top level's path holds a line feed";
    let output = tree.call(&["scan-weakened-tests"]);
    refused_early(&tree, "a shared build", &output, line);
    let fresh = tree.at("fresh");
    fs::create_dir(&fresh).expect("the directory is made");
    let fresh = fresh.display().to_string();
    let output = tree.call(&["--fresh-build", &fresh, "scan-weakened-tests"]);
    refused_early(&tree, "a fresh build", &output, line);
}

/// The launchers of one suite keep one build of the stand-in [`CARGO_OF_EACH_VALUE`]. Each row is a
/// suite's entries of [`INCREMENTAL`] and the stand-in's label of them: `CARGO_INCREMENTAL` at `0`, at
/// `1` and empty, none of the three, and `CI` or `TF_BUILD` alone. A case that inherits hands its
/// launcher the suite's whole environment, and a case that clears hands it [`kept`]'s part: the suite's
/// `PATH` and the row's entries, and none of the suite's other entries. Over three rounds of the two
/// calls the stand-in makes the one build of the row's label, and the binary's name keeps the inode the
/// first call gave it.
#[test]
fn a_cleared_launcher_and_an_inheriting_one_keep_one_build_and_one_inode_of_the_binary_s_name() {
    let rows: [(&[(&str, &str)], &str); 6] = [
        (&[("CARGO_INCREMENTAL", "0")], "unset"),
        (&[("CARGO_INCREMENTAL", "1")], "unset"),
        (&[("CARGO_INCREMENTAL", "")], "unset"),
        (&[], "unset"),
        (&[("CI", "true")], "unset"),
        (&[("TF_BUILD", "True")], "unset"),
    ];
    let entry = |name: &str, value: &str| (OsString::from(name), OsString::from(value));
    for (held, label) in rows {
        let tree = Tree::new(workflow_text("\n").as_bytes());
        script(
            &tree.at("toolchain/bin/cargo"),
            &tree.fill(CARGO_OF_EACH_VALUE),
        );
        let path = entry("PATH", &tree.default_path());
        let mut suite = vec![
            path.clone(),
            entry("SUITE", "held"),
            entry("CARGO_INCREMENTALS", "1"),
            entry("path", "/nonexistent"),
        ];
        suite.extend(held.iter().map(|(name, value)| entry(name, value)));
        let cleared = kept(&["PATH"], suite.clone());
        let mut inodes = Vec::new();
        for round in 0..3 {
            for environment in [&suite, &cleared] {
                let mut command = Command::new(bash());
                command
                    .arg(tree.launcher())
                    .arg("tool")
                    .current_dir(tree.at("caller"))
                    .env_clear()
                    .envs(environment.iter().map(|(name, value)| (name, value)));
                let output = finish(command, b"");
                assert_eq!(
                    output.status.code(),
                    Some(7),
                    "{held:?}, round {round}: {output:?}"
                );
                let name = fs::metadata(tree.binary()).expect("the binary's name stands");
                inodes.push(name.ino());
            }
        }
        let made = fs::read_to_string(tree.at("made")).expect("the record of the builds reads");
        assert_eq!(
            (made, &inodes[..]),
            (format!("{label}\n"), &[inodes[0]; 6][..]),
            "{held:?}"
        );
        let mut expected = vec![path];
        expected.extend(held.iter().map(|(name, value)| entry(name, value)));
        assert_eq!(cleared, expected, "{held:?}");
    }
}
