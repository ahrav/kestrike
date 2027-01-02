//! Safe wrappers over the Linux system calls the standard library does not
//! expose. Every `unsafe` block of the crate is in this module. Each wrapper
//! passes only NUL-terminated names and buffers that outlive its call, and
//! takes sole ownership of each descriptor the kernel returns, so every
//! descriptor it accepts closes exactly once. A child's process descriptor
//! comes from [`kept_threads::descriptor`], which owns the value
//! `pidfd_open` returns only once `/proc` shows it as a process descriptor
//! of that child; a value that module refuses is neither owned nor closed.
//!
//! The wrappers take each answer as the kernel's own: a call that returns
//! its success value has had its effect. A filter or a tracer that answers
//! a call with success and leaves out its effect is outside this premise,
//! and no check of the value's width or sign detects it.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::time::Duration;

pub(crate) const TERM_SIGNAL: i32 = libc::SIGTERM;
pub(crate) const LIMIT_MAX: u64 = (1 << 63) - 2;
pub(crate) const CPU_HARD_MAX: u64 = u64::MAX / 1_000_000_000;

/// Writes every dirty page and inode of the filesystem holding `file` to
/// its device and waits for the writes to complete. On Linux 5.8 and
/// later, `syncfs` reports filesystem writeback errors recorded since the
/// previous `syncfs` call on the same open file description, or since
/// open on the first call.
pub(crate) fn sync_filesystem(file: &File) -> io::Result<()> {
    // SAFETY: file owns its open descriptor for the call's duration.
    result(|| unsafe { libc::syncfs(file.as_raw_fd()) })
}

pub(crate) fn free_space(file: &File) -> io::Result<(u64, u64, std::num::NonZeroU64)> {
    let mut value = MaybeUninit::<libc::statvfs>::zeroed();
    // SAFETY: value holds writable statvfs storage and file owns its descriptor.
    result(|| unsafe { libc::fstatvfs(file.as_raw_fd(), value.as_mut_ptr()) })?;
    // SAFETY: fstatvfs initialized value on success.
    let value = unsafe { value.assume_init() };
    available_space(value.f_bavail, value.f_favail, value.f_frsize)
}

fn available_space(
    blocks: u64,
    inodes: u64,
    size: u64,
) -> io::Result<(u64, u64, std::num::NonZeroU64)> {
    let fragment = std::num::NonZeroU64::new(size).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "filesystem fragment size is zero",
        )
    })?;
    Ok((blocks.saturating_mul(fragment.get()), inodes, fragment))
}

pub(crate) fn dispatch_limits(cpu: u64, output: u64) -> io::Result<()> {
    if cpu == 0 || output == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "resource budget is zero",
        ));
    }
    for (resource, label, requested, margin, maximum) in [
        (libc::RLIMIT_CPU, "cpu", cpu, 1, CPU_HARD_MAX),
        (libc::RLIMIT_FSIZE, "output", output, 0, LIMIT_MAX),
    ] {
        let bound = hard_limit(resource as u64)?.min(maximum);
        if requested
            .checked_add(margin)
            .is_none_or(|value| value > bound)
        {
            let largest = bound.saturating_sub(margin);
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{label} exceeds largest installable limit {largest}"),
            ));
        }
    }
    Ok(())
}

/// The resolution of every confined open: the name resolves beneath the
/// directory handle, follows no symlink or procfs magic link, and crosses
/// no mount point.
const CONFINED: u64 = libc::RESOLVE_BENEATH
    | libc::RESOLVE_NO_SYMLINKS
    | libc::RESOLVE_NO_MAGICLINKS
    | libc::RESOLVE_NO_XDEV;

/// Clearing `errno` prevents `result` from attributing a stale error to `made`.
fn fresh<T>(made: impl FnOnce() -> T) -> T {
    // SAFETY: `__errno_location` returns the address of the calling
    // thread's `errno`, which lives as long as the thread.
    unsafe { *libc::__errno_location() = 0 };
    made()
}

/// `errno()` returns `Some` only for values in the kernel error-number
/// range (1 through 4095).
fn errno() -> Option<libc::c_int> {
    io::Error::last_os_error()
        .raw_os_error()
        .filter(|errno| (1..=4095).contains(errno))
}

/// `failure` reads the calling thread's `errno` for a `code` of -1. A caller
/// that passes the result of an `int` wrapper makes that call through
/// [`fresh`], and keeps `errno` as the call left it until `failure` runs.
fn failure(code: libc::c_long) -> io::Error {
    if code == -1
        && let Some(errno) = errno()
    {
        return io::Error::from_raw_os_error(errno);
    }
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("a system call returned {code}, which is no result and no error"),
    )
}

fn result(made: impl FnOnce() -> libc::c_int) -> io::Result<()> {
    match fresh(made) {
        0 => Ok(()),
        -1 => Err(io::Error::from_raw_os_error(errno().unwrap_or(libc::EIO))),
        _ => Err(io::Error::from_raw_os_error(libc::EIO)),
    }
}

/// # Safety
///
/// The caller must supply a new, exclusively owned descriptor when `fd`
/// is positive, or when `fd` is 0 and `vacant` is true. `vacant` is the
/// result of [`zero_closed`] read ahead of the call that returned `fd`.
unsafe fn owned(fd: libc::c_long, vacant: bool) -> io::Result<File> {
    if fd < 0 {
        return Err(failure(fd));
    }
    let fd =
        libc::c_int::try_from(fd).map_err(|_| io::Error::from_raw_os_error(libc::EOVERFLOW))?;
    if fd == 0 && !vacant {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "an open returned 0, which is refused as a descriptor number",
        ));
    }
    let words = [Word::from(fd), Word::from(libc::F_GETFD), 0, 0, 0, 0];
    // SAFETY: `fcntl` takes the number and `F_GETFD` by value.
    let flags = unsafe { raw(libc::SYS_fcntl, words) };
    if flags < 0 {
        let error = failure(flags);
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("an open returned {fd}, which names no open descriptor: {error}"),
        ));
    }
    // SAFETY: the caller's contract.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// A close-on-exec duplicate of descriptor `number`, numbered 3 or above.
///
/// # Errors
///
/// The `fcntl` error of the duplication. `InvalidData` for a result in
/// `0..=libc::STDERR_FILENO` and for a result whose flags `F_GETFD`
/// fails to read; the reported number's ownership stays unchanged.
fn duplicated(number: libc::c_int) -> io::Result<File> {
    let words = [
        Word::from(number),
        Word::from(libc::F_DUPFD_CLOEXEC),
        3,
        0,
        0,
        0,
    ];
    // SAFETY: `fcntl` takes the number, `F_DUPFD_CLOEXEC` and the least
    // number of the duplicate by value.
    let moved = unsafe { raw(libc::SYS_fcntl, words) };
    if moved < 0 {
        return Err(failure(moved));
    }
    let refused = |reason: String| io::Error::new(io::ErrorKind::InvalidData, reason);
    let moved = libc::c_int::try_from(moved).map_err(io::Error::other)?;
    if moved <= libc::STDERR_FILENO {
        return Err(refused(format!(
            "a duplication above standard error returned {moved}, which is refused"
        )));
    }
    let words = [Word::from(moved), Word::from(libc::F_GETFD), 0, 0, 0, 0];
    // SAFETY: `fcntl` takes the number and `F_GETFD` by value.
    let flags = unsafe { raw(libc::SYS_fcntl, words) };
    if flags < 0 {
        let error = failure(flags);
        return Err(refused(format!(
            "a duplication returned {moved}, which names no open descriptor: {error}"
        )));
    }
    // SAFETY: `F_DUPFD_CLOEXEC` returned `moved`, an open descriptor above
    // standard error that nothing else owns.
    Ok(unsafe { File::from_raw_fd(moved) })
}

/// # Errors
///
/// `identified` returns `InvalidData` when the file-type bits in
/// `status.st_mode` are zero.
fn identified(status: &libc::stat) -> io::Result<(u64, u64)> {
    if status.st_mode & libc::S_IFMT == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a status query returned success and no file type",
        ));
    }
    Ok((status.st_dev, status.st_ino))
}

fn zero_closed() -> io::Result<bool> {
    let words = [0, Word::from(libc::F_GETFD), 0, 0, 0, 0];
    // SAFETY: `fcntl` takes the number and `F_GETFD` by value.
    let flags = unsafe { raw(libc::SYS_fcntl, words) };
    if flags >= 0 {
        return Ok(false);
    }
    match failure(flags) {
        error if error.raw_os_error() == Some(libc::EBADF) => Ok(true),
        error => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the read of descriptor 0 as open or closed failed: {error}"),
        )),
    }
}

/// Opens `name` beneath `dir` under the confined resolution, with
/// `O_CLOEXEC` added to `flags`.
pub(crate) fn open_beneath(
    dir: &File,
    name: &CStr,
    flags: libc::c_int,
    mode: libc::mode_t,
) -> io::Result<File> {
    openat2(Some(dir), name, flags, mode, CONFINED)
}

/// Sets extended attribute `name` of `file` to `value` when one is given,
/// then returns the attribute's bytes, or `None` when `file` has no such
/// attribute.
#[cfg(test)]
pub(crate) fn xattr(file: &File, name: &CStr, value: Option<&[u8]>) -> io::Result<Option<Vec<u8>>> {
    if let Some(value) = value {
        // SAFETY: `name` and `value` outlive the call, which reads `value.len()` bytes.
        result(|| unsafe {
            libc::fsetxattr(
                file.as_raw_fd(),
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
            )
        })?;
    }
    let mut bytes = [0_u8; 256];
    // SAFETY: `bytes` is writable for its whole length during the call.
    let read = unsafe {
        libc::fgetxattr(
            file.as_raw_fd(),
            name.as_ptr(),
            bytes.as_mut_ptr().cast(),
            bytes.len(),
        )
    };
    match usize::try_from(read) {
        Ok(read) => Ok(Some(bytes[..read].to_vec())),
        Err(_) => match io::Error::last_os_error() {
            error if error.raw_os_error() == Some(libc::ENODATA) => Ok(None),
            error => Err(error),
        },
    }
}

/// Opens the directory at `path`, resolved from the working directory when
/// relative, with no symlink or procfs magic link followed in any
/// component, so a symlink anywhere in `path` fails with `ELOOP`; the open
/// is read-only with `O_DIRECTORY` and `O_CLOEXEC`.
pub(crate) fn open_dir_nofollow(path: &CStr) -> io::Result<File> {
    open_nofollow(path, libc::O_RDONLY | libc::O_DIRECTORY)
}

pub(crate) fn open_nofollow(path: &CStr, flags: libc::c_int) -> io::Result<File> {
    let resolve = libc::RESOLVE_NO_SYMLINKS | libc::RESOLVE_NO_MAGICLINKS;
    openat2(None, path, flags, 0, resolve)
}

type Word = libc::c_long;

// Casting `usize` to `Word` preserves every address bit.
const _: () = assert!(size_of::<usize>() == size_of::<Word>());

/// # Safety
///
/// The caller must supply each argument in the form `number` requires: a
/// descriptor the caller holds open across the call, a descriptor number
/// the call only queries, a value such as `AT_FDCWD`, 0 for a null pointer
/// that `number` reads as absent, or an address. Each address the kernel
/// reads or writes through, whether a word or an integer stored in memory
/// the call reads, is a pointer's `expose_provenance`, cast to `Word` for a
/// word. For each address, the caller must permit every read and write the
/// call performs through the original pointer. That memory, and each range
/// the kernel reaches through an address stored in it, stays valid for
/// every access the call starts, including accesses after `raw` returns.
/// Each byte the call writes, a partial write on an error included, leaves
/// each live Rust value valid for its type. Where such a write changes a
/// value that a safety invariant covers, such as a length that unsafe code
/// trusts, the invariant holds again before any code relies on it.
/// `number` names a call that either ends the process or returns at most
/// once, to its caller on the calling thread. A handler, callback or later
/// kernel action that the call registers must be safe at each time it runs.
/// The call's effect must leave each descriptor, mapping and thread that
/// Rust code owns as that code expects, and each resource that Rust code
/// borrows as its owner and the borrow expect.
unsafe fn raw(number: libc::c_long, words: [Word; 6]) -> libc::c_long {
    let [first, second, third, fourth, fifth, sixth] = words;
    // SAFETY: the caller's contract covers the words the call uses, and
    // the kernel ignores each word past the call's own arguments.
    unsafe { libc::syscall(number, first, second, third, fourth, fifth, sixth) }
}

fn openat2(
    dir: Option<&File>,
    name: &CStr,
    flags: libc::c_int,
    mode: libc::mode_t,
    resolve: u64,
) -> io::Result<File> {
    // SAFETY: `open_how` is plain integers, for which all zeros is valid.
    let mut how: libc::open_how = unsafe { MaybeUninit::zeroed().assume_init() };
    how.flags = u64::from((flags | libc::O_CLOEXEC).cast_unsigned());
    how.mode = u64::from(mode);
    how.resolve = resolve;
    let vacant = zero_closed()?;
    // SAFETY: the first word identifies the starting directory for relative
    // paths: the descriptor of `dir`, which the borrow keeps open across
    // the call, or `AT_FDCWD` where `dir` is `None`. The
    // kernel has read-only access to the NUL-terminated path
    // `name` through the second word and to the `open_how` value `how`
    // through the third; the fourth word gives `how`'s size in bytes. Both
    // values outlive the call.
    let fd = unsafe {
        raw(
            libc::SYS_openat2,
            [
                Word::from(dir.map_or(libc::AT_FDCWD, AsRawFd::as_raw_fd)),
                name.as_ptr().expose_provenance() as Word,
                (&raw const how).expose_provenance() as Word,
                Word::try_from(size_of::<libc::open_how>()).map_err(io::Error::other)?,
                0,
                0,
            ],
        )
    };
    // SAFETY: a nonnegative return is the new descriptor of this open.
    unsafe { owned(fd, vacant) }
}

/// Whether `dir` carries a default POSIX ACL, which entries created in it
/// would inherit. A filesystem without extended attributes carries none.
pub(crate) fn has_default_acl(dir: &File) -> io::Result<bool> {
    // SAFETY: the name is static and a zero size requests only the attribute's length.
    let size = unsafe {
        libc::fgetxattr(
            dir.as_raw_fd(),
            c"system.posix_acl_default".as_ptr(),
            std::ptr::null_mut(),
            0,
        )
    };
    if size >= 0 {
        return Ok(true);
    }
    let error = failure(libc::c_long::try_from(size).unwrap_or(libc::c_long::MIN));
    match error.raw_os_error() {
        Some(libc::ENODATA | libc::EOPNOTSUPP) => Ok(false),
        _ => Err(error),
    }
}

/// Removes the default POSIX ACL of `dir`, so entries created in it take
/// only their mode bits. A directory without one, or on a filesystem
/// without extended attributes, is left as it is.
pub(crate) fn clear_default_acl(dir: &File) -> io::Result<()> {
    // SAFETY: the directory descriptor and static attribute name outlive the call.
    let removed = result(|| unsafe {
        libc::fremovexattr(dir.as_raw_fd(), c"system.posix_acl_default".as_ptr())
    });
    match removed {
        Err(error) if matches!(error.raw_os_error(), Some(libc::ENODATA | libc::EOPNOTSUPP)) => {
            Ok(())
        }
        removed => removed,
    }
}

/// Opens the parent directory of the directory `dir` refers to.
pub(crate) fn open_parent(dir: &File) -> io::Result<File> {
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC;
    let vacant = zero_closed()?;
    // SAFETY: the name is a NUL-terminated literal.
    let fd = fresh(|| unsafe { libc::openat(dir.as_raw_fd(), c"..".as_ptr(), flags) });
    // SAFETY: a nonnegative return is the new descriptor of this open.
    unsafe { owned(fd.into(), vacant) }
}

/// Creates directory `name` in `dir` with `mode`.
pub(crate) fn mkdir(dir: &File, name: &CStr, mode: libc::mode_t) -> io::Result<()> {
    // SAFETY: `name` outlives the call.
    result(|| unsafe { libc::mkdirat(dir.as_raw_fd(), name.as_ptr(), mode) })
}

/// Unlinks the non-directory entry `name` of `dir`.
pub(crate) fn unlink(dir: &File, name: &CStr) -> io::Result<()> {
    // SAFETY: `name` outlives the call.
    result(|| unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), 0) })
}

pub(crate) fn rmdir(dir: &File, name: &CStr) -> io::Result<()> {
    // SAFETY: `name` outlives the call.
    result(|| unsafe { libc::unlinkat(dir.as_raw_fd(), name.as_ptr(), libc::AT_REMOVEDIR) })
}

/// `identity` returns the device and inode for `name` in `dir`. If `name`
/// is a symlink, the pair identifies the link itself.
pub(crate) fn identity(dir: &File, name: &CStr) -> io::Result<(u64, u64)> {
    identified(&status(&named(dir, name)?)?)
}

/// `present` returns the device and inode for `name` in `dir`, as
/// [`identity`] does, or `None` when the open of `name` fails with
/// `ENOENT`. A failed status query of the opened entry is an error,
/// `ENOENT` included.
pub(crate) fn present(dir: &File, name: &CStr) -> io::Result<Option<(u64, u64)>> {
    let entry = match named(dir, name) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        entry => entry?,
    };
    identified(&status(&entry)?).map(Some)
}

pub(crate) fn regular(dir: &File, name: &CStr) -> io::Result<bool> {
    let status = status(&named(dir, name)?)?;
    identified(&status)?;
    Ok(status.st_mode & libc::S_IFMT == libc::S_IFREG)
}

fn named(dir: &File, name: &CStr) -> io::Result<File> {
    open_beneath(dir, name, libc::O_PATH | libc::O_NOFOLLOW, 0)
}

fn status(entry: &File) -> io::Result<libc::stat> {
    // SAFETY: `stat` is plain integers, for which all zeros is valid.
    let mut status: libc::stat = unsafe { MaybeUninit::zeroed().assume_init() };
    // SAFETY: `status` provides writable storage for one `libc::stat`.
    result(|| unsafe { libc::fstat(entry.as_raw_fd(), &raw mut status) })?;
    Ok(status)
}

pub(crate) fn nonblocking(pipe: &impl AsRawFd) -> io::Result<()> {
    // SAFETY: the descriptor reference remains borrowed throughout both calls.
    let flags = fresh(|| unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_GETFL) });
    if flags < 0 {
        return Err(failure(flags.into()));
    }
    // SAFETY: F_SETFL takes integer flags and touches no memory.
    result(|| unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK) })
}

pub(crate) fn stdout_takes_writes() -> io::Result<()> {
    // SAFETY: F_GETFL takes the descriptor number and touches no memory.
    let flags = unsafe { libc::fcntl(libc::STDOUT_FILENO, libc::F_GETFL) };
    if flags < 0 {
        return Err(failure(flags.into()));
    }
    if flags & libc::O_ACCMODE == libc::O_RDONLY {
        return Err(io::Error::from_raw_os_error(libc::EBADF));
    }
    Ok(())
}

/// `file` as a descriptor above standard error: `file` itself when its
/// number is one, and otherwise a close-on-exec duplicate of it numbered 3
/// or above, with `file` closed. A child's setup of its standard streams
/// writes descriptors 0 to 2 alone, so a descriptor this call returns
/// keeps its file in a child that inherits it.
///
/// # Errors
///
/// `above_stdio` returns `InvalidData` for duplication results in
/// `0..=libc::STDERR_FILENO` and leaves ownership of the reported
/// descriptor unchanged.
pub(crate) fn above_stdio(file: File) -> io::Result<File> {
    if file.as_raw_fd() > libc::STDERR_FILENO {
        return Ok(file);
    }
    duplicated(file.as_raw_fd())
}

/// Sets up `command` so the process it starts holds `file`'s descriptor at
/// the number this process holds it at: the child clears the
/// descriptor's close-on-exec flag before its `exec`. This process's own
/// descriptor keeps the flag, so a child of another command closes its
/// copy at its `exec`. `command` keeps `file` open while it lives.
/// If the process that called `pass` calls `command.exec()`, the hook
/// returns `EINVAL` before clearing `FD_CLOEXEC`, as it does for a
/// `file` numbered 0 to 2, where the child holds a standard stream.
/// The hook serves a start outside the armed spawn forms and returns a
/// failed `fcntl` to the standard library. A command for an armed spawn
/// form carries its files in a [`Passed`].
pub(crate) fn pass(command: &mut Command, file: std::sync::Arc<File>) {
    let caller = std::process::id();
    // SAFETY: the hook runs in the forked child before exec, where only
    // async-signal-safe calls are sound. It calls `fcntl` with F_SETFD,
    // which takes integers and touches no memory, and the `io::Error` it
    // returns stores its error number inline. The closure owns a
    // reference to `file`, so the descriptor is open in this process when
    // the child is forked and in the child when the hook runs.
    // `getpid` is async-signal-safe.
    unsafe {
        command.pre_exec(move || {
            if libc::getpid().cast_unsigned() == caller || standard(file.as_raw_fd()) {
                return Err(io::Error::from_raw_os_error(libc::EINVAL));
            }
            result(|| libc::fcntl(file.as_raw_fd(), libc::F_SETFD, 0))
        });
    }
}

fn standard(number: libc::c_int) -> bool {
    (0..=libc::STDERR_FILENO).contains(&number)
}

/// Renames `from` in `from_dir` to `to` in `to_dir`. With `noreplace`, an
/// existing `to` fails the rename with `EEXIST` and stays as it was.
pub(crate) fn rename(
    from_dir: &File,
    from: &CStr,
    to_dir: &File,
    to: &CStr,
    noreplace: bool,
) -> io::Result<()> {
    let flags = if noreplace { libc::RENAME_NOREPLACE } else { 0 };
    // SAFETY: both names outlive the call.
    result(|| unsafe {
        libc::renameat2(
            from_dir.as_raw_fd(),
            from.as_ptr(),
            to_dir.as_raw_fd(),
            to.as_ptr(),
            flags,
        )
    })
}

/// `first` and `second` swap places atomically within `dir`.
pub(crate) fn exchange(dir: &File, first: &CStr, second: &CStr) -> io::Result<()> {
    // SAFETY: both names outlive the call.
    result(|| unsafe {
        libc::renameat2(
            dir.as_raw_fd(),
            first.as_ptr(),
            dir.as_raw_fd(),
            second.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    })
}

/// Closes `file`, reporting the error that `close` returns.
pub(crate) fn close(file: File) -> io::Result<()> {
    // SAFETY: `into_raw_fd` gives up ownership, so this is the one close.
    result(|| unsafe { libc::close(file.into_raw_fd()) })
}

/// The process's effective user ID.
pub(crate) fn euid() -> u32 {
    // SAFETY: `geteuid` takes no arguments and cannot fail.
    unsafe { libc::geteuid() }
}

/// The host's machine name as `uname` reports it, such as `x86_64`.
pub(crate) fn machine() -> io::Result<String> {
    let mut name = MaybeUninit::<libc::utsname>::zeroed();
    // SAFETY: `name` is a writable `utsname` that outlives the call.
    result(|| unsafe { libc::uname(name.as_mut_ptr()) })?;
    // SAFETY: a zeroed `utsname` is a valid value, and `uname` filled it.
    let name = unsafe { name.assume_init() };
    let machine = name.machine.map(|byte| byte.to_ne_bytes()[0]);
    let machine = CStr::from_bytes_until_nul(&machine)
        .map_err(|_| io::Error::from_raw_os_error(libc::EOVERFLOW))?;
    Ok(machine.to_string_lossy().into_owned())
}

/// The ID of the mount `file` lies on, as `/proc/self/mountinfo` numbers it.
pub(crate) fn mount_id(file: &File) -> io::Result<u64> {
    let mut status = MaybeUninit::<libc::statx>::zeroed();
    // SAFETY: the empty name with `AT_EMPTY_PATH` queries `file` itself, and
    // `status` is a writable `statx` that outlives the call.
    result(|| unsafe {
        libc::statx(
            file.as_raw_fd(),
            c"".as_ptr(),
            libc::AT_EMPTY_PATH,
            libc::STATX_MNT_ID,
            status.as_mut_ptr(),
        )
    })?;
    // SAFETY: a zeroed `statx` is a valid value, and `statx` filled it.
    let status = unsafe { status.assume_init() };
    if status.stx_mask & libc::STATX_MNT_ID == 0 {
        return Err(io::Error::from_raw_os_error(libc::ENOSYS));
    }
    Ok(status.stx_mnt_id)
}

/// Reads the next entries of the directory `dir` refers to into `buffer`
/// as kernel `linux_dirent64` records, returning the bytes filled; 0 at
/// the end. Successive calls on one descriptor continue the listing. If
/// `buffer.len()` exceeds `c_int::MAX`, `entries` returns an error before
/// it writes `buffer` or reads.
pub(crate) fn entries(dir: &File, buffer: &mut [u8]) -> io::Result<usize> {
    let length = match crate::step::overlong_listing() {
        true => OVERLONG,
        false => buffer.len(),
    };
    let count = read_count(length)?;
    // A reply that names a count and writes nothing then fails the
    // framing check on zeroed bytes.
    buffer.fill(0);
    // SAFETY: the kernel reads the descriptor, which `dir` keeps open for
    // the call, and writes at most the third word's count of bytes through
    // the second, the address of `buffer`, which is writable for that length
    // during the call. The count is `buffer.len()`: `read_count` returns an
    // error for `OVERLONG`, the one other length this function gives it.
    let filled = unsafe {
        raw(
            libc::SYS_getdents64,
            [
                Word::from(dir.as_raw_fd()),
                buffer.as_mut_ptr().expose_provenance() as Word,
                count,
                0,
                0,
                0,
            ],
        )
    };
    let filled = usize::try_from(filled).map_err(|_| failure(filled))?;
    if filled > buffer.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "a listing returned {filled} bytes for a buffer of {}",
                buffer.len()
            ),
        ));
    }
    if !framed(&buffer[..filled]) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a listing returned {filled} bytes that are no directory records"),
        ));
    }
    Ok(filled)
}

/// A test script uses `OVERLONG` to exercise `read_count`'s error path.
const OVERLONG: usize = libc::c_int::MAX as usize + 1;

/// The count word of a `getdents64` read into `length` bytes. Linux keeps
/// its remaining count in a signed `int`, so when `length` exceeds
/// `c_int::MAX`, `read_count` returns an error.
fn read_count(length: usize) -> io::Result<Word> {
    libc::c_int::try_from(length)
        .map(Word::from)
        .map_err(io::Error::other)
}

fn framed(records: &[u8]) -> bool {
    let mut rest = records;
    while !rest.is_empty() {
        let (Some(&low), Some(&high)) = (rest.get(16), rest.get(17)) else {
            return false;
        };
        let length = usize::from(u16::from_ne_bytes([low, high]));
        let Some(record) = rest.get(19..length) else {
            return false;
        };
        match record.iter().position(|&byte| byte == 0) {
            Some(end) if end > 0 && !record[..end].contains(&b'/') => {}
            _ => return false,
        }
        rest = &rest[length..];
    }
    true
}

/// Each entry name of the `linux_dirent64` records in `records`, the bytes
/// one [`entries`] call filled.
pub(crate) fn names(records: &[u8]) -> impl Iterator<Item = &[u8]> {
    typed(records).map(|(name, _)| name)
}

pub(crate) fn typed(records: &[u8]) -> impl Iterator<Item = (&[u8], u8)> {
    // A record holds an 8-byte inode, an 8-byte offset, a 2-byte length, a
    // type byte, then the NUL-terminated name, padded to its length.
    let mut rest = records;
    std::iter::from_fn(move || {
        let length = usize::from(u16::from_ne_bytes([*rest.get(16)?, *rest.get(17)?]));
        let kind = *rest.get(18)?;
        let record = rest.get(19..length)?;
        rest = &rest[length..];
        Some((&record[..record.iter().position(|&byte| byte == 0)?], kind))
    })
}

/// The interruption signals, SIGINT and SIGTERM, as a signal set.
fn interruptions() -> io::Result<libc::sigset_t> {
    let mut set = MaybeUninit::<libc::sigset_t>::zeroed();
    // SAFETY: `set` is a writable `sigset_t` that outlives each call, and
    // `sigemptyset` initializes it before `sigaddset` reads it.
    unsafe {
        result(|| libc::sigemptyset(set.as_mut_ptr()))?;
        result(|| libc::sigaddset(set.as_mut_ptr(), libc::SIGINT))?;
        result(|| libc::sigaddset(set.as_mut_ptr(), libc::SIGTERM))?;
        Ok(set.assume_init())
    }
}

/// Blocks SIGINT and SIGTERM in the calling thread, which threads it starts
/// later inherit, so each stays pending until [`interruption`] takes it. A
/// process-directed signal stays pending only while every thread blocks
/// it, so the process's first thread calls this before it starts another.
/// A spawned child inherits the mask; [`spawn_contained`] clears the worker's mask.
/// SIGCHLD uses its default disposition so exited children remain waitable.
pub(crate) fn block_interruptions() -> io::Result<()> {
    child_exits()?;
    mask(libc::SIG_BLOCK, &interruptions()?)
}

/// Sets the process's SIGCHLD disposition to its default, so an exited
/// child stays waitable; an inherited `SIG_IGN` would discard its status.
pub(crate) fn child_exits() -> io::Result<()> {
    let mut action = MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: the writable action outlives both calls; SIG_DFL uses zero
    // flags and an empty mask. SIGCHLD's default preserves waitable exits.
    unsafe {
        result(|| libc::sigemptyset(&raw mut (*action.as_mut_ptr()).sa_mask))?;
        (*action.as_mut_ptr()).sa_sigaction = libc::SIG_DFL;
        result(|| libc::sigaction(libc::SIGCHLD, action.as_ptr(), std::ptr::null_mut()))?;
    }
    Ok(())
}

/// Applies `how` with `set` to the calling thread's signal mask.
fn mask(how: libc::c_int, set: &libc::sigset_t) -> io::Result<()> {
    // SAFETY: `set` outlives the call, and no old mask is requested.
    let code = unsafe { libc::pthread_sigmask(how, set, std::ptr::null_mut()) };
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code))
    }
}

/// Takes one pending SIGINT or SIGTERM, waiting up to `timeout` for one to
/// arrive; `None` when none did. The signals must be blocked, as
/// [`block_interruptions`] blocks them.
pub(crate) fn interruption(timeout: Duration) -> io::Result<Option<i32>> {
    let set = interruptions()?;
    let timeout = libc::timespec {
        tv_sec: libc::time_t::try_from(timeout.as_secs()).unwrap_or(libc::time_t::MAX),
        tv_nsec: libc::c_long::from(timeout.subsec_nanos().cast_signed()),
    };
    // SAFETY: `set` and `timeout` outlive the call, and no signal
    // information is requested.
    let taken = fresh(|| unsafe {
        libc::sigtimedwait(&raw const set, std::ptr::null_mut(), &raw const timeout)
    });
    if taken >= 0 {
        return Ok(Some(taken));
    }
    let error = failure(taken.into());
    match error.raw_os_error() {
        Some(libc::EAGAIN | libc::EINTR) => Ok(None),
        _ => Err(error),
    }
}

/// Makes the calling process the reaper of its orphaned descendants, so a
/// descendant whose parent exits becomes its child when this process is its nearest
/// subreaper ancestor.
pub(crate) fn child_subreaper() -> io::Result<()> {
    let (on, none): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `prctl` with this option takes integers and touches no memory.
    result(|| unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, on, none, none, none) })
}

/// Sets up `command` to start in a new process group of its own, the
/// group whose ID is its process ID, with a umask of 0o077, and
/// to receive SIGKILL when the thread that spawns it exits. The launcher
/// spawns from the process's first thread, whose exit ends the process.
/// A child that reads a nonzero parent ID other than its spawner's
/// exits with [`ORPHANED`] before `exec`: ahead of the hook's calls
/// where its first read shows it, and whether or not they failed where
/// a later read does. A child that reads a parent ID of 0 starts no
/// program: it reports its hook's first failed call, or `ESRCH`.
/// The standard library's own steps (standard streams, process group,
/// the caller's hooks, `exec`) report through the library, which aborts
/// a child whose spawner's descriptors are closed. Before Linux 6.18 a
/// successful request and a matching parent ID do not show that the
/// signal will arrive.
/// A command that holds a working directory of its own is refused.
/// When a child reports a hook failure, [`Reported::Reaped`] requests a
/// reap attempt before `spawn_contained` returns its [`Unstarted`], and
/// [`Reported::Returned`] hands the child back unreaped.
///
/// # Errors
///
/// `spawn_contained` propagates each [`Unstarted`] from `start_contained`.
pub(crate) fn spawn_contained(
    command: Passed,
    directory: &std::path::Path,
    reported: Reported,
) -> Result<Child, Unstarted> {
    let directory = c_path(directory)?;
    let armed_by = std::process::id();
    let start = Start::Spawn { armed_by, reported };
    start_contained(command, Some(directory), Some(0o077), start)
}

/// The spawner prepares the `chdir` argument before `fork` so child setup
/// stays allocation-free.
///
/// # Errors
///
/// `c_path` returns `EINVAL` if `directory` contains a NUL byte.
fn c_path(directory: &std::path::Path) -> io::Result<CString> {
    CString::new(directory.as_os_str().as_encoded_bytes())
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

/// Changes the working directory to `directory`, calling again while
/// `chdir` fails with `EINTR`, [`ENTER_ATTEMPTS`] times at most. The
/// call runs in a forked child, whose spawner waits for its `exec`.
fn enter(directory: &CStr) -> io::Result<()> {
    let mut entered = Ok(());
    for _ in 0..ENTER_ATTEMPTS {
        // SAFETY: `directory` is NUL-terminated and outlives the call.
        entered = result(|| unsafe { libc::chdir(directory.as_ptr()) });
        if !matches!(&entered, Err(error) if error.raw_os_error() == Some(libc::EINTR)) {
            break;
        }
    }
    entered
}

const ENTER_ATTEMPTS: usize = 8;

/// Sets up `command` to start as the leader of a new process group, with
/// the signal mask of the thread that spawns it, and to receive SIGKILL
/// when that thread exits, so the child ends with the process even when
/// a signal reaches the process's group alone. The caller starts `command`
/// by this call, in `directory` where one is given.
/// A child that reads a nonzero parent ID other than its spawner's
/// exits with [`ORPHANED`] before `exec`: ahead of the hook's calls
/// where its first read shows it, and whether or not they failed where
/// a later read does. A child that reads a parent ID of 0 starts no
/// program: it reports its hook's first failed call, or `ESRCH`.
/// The standard library's own steps (standard streams, process group,
/// the caller's hooks, `exec`) report through the library, which aborts
/// a child whose spawner's descriptors are closed. Before Linux 6.18 a
/// successful request and a matching parent ID do not show that the
/// signal will arrive.
/// A command that holds a working directory of its own is refused.
///
/// # Errors
///
/// `spawn_leader` propagates each [`Unstarted`] from [`spawn_armed`].
pub(crate) fn spawn_leader(
    command: Passed,
    directory: Option<&std::path::Path>,
) -> Result<Child, Unstarted> {
    spawn_leader_armed_by(command, directory, std::process::id())
}

fn spawn_leader_armed_by(
    command: Passed,
    directory: Option<&std::path::Path>,
    armed_by: u32,
) -> Result<Child, Unstarted> {
    let directory = directory.map(c_path).transpose()?.map(Entry::Path);
    led(command, directory, armed_by)
}

/// `spawn_leader_held` starts `command` as [`spawn_leader`] does, in the
/// directory that `directory` holds open.
///
/// # Errors
///
/// `spawn_leader_held` returns `InvalidInput` if `command` specifies its
/// own working directory.
pub(crate) fn spawn_leader_held(command: Passed, directory: File) -> Result<Child, Unstarted> {
    if standard(directory.as_raw_fd()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "a spawn form holds its working directory on descriptor {}, a standard stream's \
                 number",
                directory.as_raw_fd()
            ),
        )
        .into());
    }
    let directory = Some(Entry::Held(directory));
    led(command, directory, std::process::id())
}

/// The directory a leader's child enters ahead of its `exec`.
enum Entry {
    Path(CString),
    Held(File),
}

fn led(mut command: Passed, directory: Option<Entry>, armed_by: u32) -> Result<Child, Unstarted> {
    command.command.process_group(0);
    let setup = move || match &directory {
        None => Ok(()),
        Some(Entry::Path(path)) => enter(path),
        Some(Entry::Held(held)) => enter_held(held),
    };
    // SAFETY: in the forked child `setup` calls `chdir` on a string the
    // closure owns, or `fchdir` on a descriptor the closure owns. Each
    // call is async-signal-safe, takes no lock and allocates nothing,
    // and `result` builds its error from `errno`.
    // `parent_id` calls `getppid` alone.
    unsafe {
        spawn_armed(
            command,
            armed_by,
            parent_id,
            setup,
            Spawn::Once,
            Reported::Reaped,
        )
    }
}

/// `enter_held` calls `fchdir` again while it fails with `EINTR`,
/// [`ENTER_ATTEMPTS`] times at most. The call runs in a forked child,
/// whose spawner waits for its `exec`.
fn enter_held(directory: &File) -> io::Result<()> {
    let mut entered = Ok(());
    for _ in 0..ENTER_ATTEMPTS {
        // SAFETY: `directory` keeps the descriptor open while `fchdir`
        // uses its number.
        entered = result(|| unsafe { libc::fchdir(directory.as_raw_fd()) });
        if !matches!(&entered, Err(error) if error.raw_os_error() == Some(libc::EINTR)) {
            break;
        }
    }
    entered
}

/// Whether `status` is the end of a process that SIGINT or SIGTERM
/// killed, the two signals [`block_interruptions`] blocks.
pub(crate) fn interrupted(status: std::process::ExitStatus) -> bool {
    use std::os::unix::process::ExitStatusExt;
    matches!(status.signal(), Some(libc::SIGINT | libc::SIGTERM))
}

/// Sets up `command` for the gate to run in place by `exec`: the gate leads
/// its own process group, with an empty signal mask and a umask of 0o077, and
/// receives SIGKILL when the thread that spawned the gate exits. The hook
/// runs in the gate itself, so where the gate's parent is another process
/// than the one this call reads, `exec` returns `ESRCH` to the gate.
///
/// The gate's spawner requested SIGKILL for the gate at the spawner's
/// death. An `exec` that changes the gate's credentials clears the
/// request: a set-user-ID or set-group-ID program, or one with file
/// capabilities. `exec_gated` reads the parent-death signal before it
/// reads the parent's process ID and starts `command` only where the
/// signal is SIGKILL. The read shows the signal the gate holds. It shows
/// neither which process requested the signal nor that the signal will
/// arrive: the kernel sends it under the exiting parent's credentials
/// and drops it where that parent may not signal the gate, and before
/// Linux 6.18 the request races with the parent's exit. The parent a
/// starting gate reads is its living spawner where the spawner's forked
/// gate made the request and then read the spawner as its parent, as
/// [`before_exec_forked`] does, and the spawner may signal the gate.
///
/// # Errors
///
/// `exec_gated` returns `PermissionDenied` when the reported parent-death
/// signal differs from SIGKILL.
/// `exec_gated` returns only on failure, with the error from
/// `start_contained` or from `Command::exec`.
#[must_use]
pub(crate) fn exec_gated(command: Passed) -> io::Error {
    if let Err(unarmed) = parent_death_kill() {
        return unarmed;
    }
    // SAFETY: getppid takes no pointers and returns this process's parent identity.
    let parent = unsafe { libc::getppid() }.cast_unsigned();
    let start = Start::InPlace { parent };
    match start_contained(command, None, Some(0o077), start) {
        Err(unstarted) => unstarted.error,
        Ok(_) => unreachable!("an exec in place returns only its error"),
    }
}

/// Checks that the calling process holds SIGKILL as its parent-death
/// signal, the signal the kernel sends it when the thread that is its
/// parent exits.
///
/// # Errors
///
/// `PermissionDenied` for a signal other than SIGKILL, which includes the
/// 0 of a process with no request and of a `prctl` that returns success
/// and writes no signal.
fn parent_death_kill() -> io::Result<()> {
    let mut signal: libc::c_int = 0;
    let none: libc::c_ulong = 0;
    // SAFETY: `PR_GET_PDEATHSIG` writes one `c_int` through the pointer to
    // `signal`, which outlives the call.
    result(|| unsafe { libc::prctl(libc::PR_GET_PDEATHSIG, &raw mut signal, none, none, none) })?;
    if signal == libc::SIGKILL {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "the gate's parent-death signal reads {signal} where its spawner requested {}",
            libc::SIGKILL
        ),
    ))
}

/// Starts `command` as [`spawn_contained`] does, with the umask of the
/// calling process.
///
/// # Errors
///
/// `spawn_hardware` propagates spawn errors.
pub(crate) fn spawn_hardware(
    command: Passed,
    directory: &std::path::Path,
) -> Result<Child, Unstarted> {
    let directory = c_path(directory)?;
    let armed_by = std::process::id();
    let start = Start::Spawn {
        armed_by,
        reported: Reported::Reaped,
    };
    start_contained(command, Some(directory), None, start)
}

enum Start {
    /// A spawn from the process `armed_by`, which the forked child
    /// expects as its parent.
    Spawn { armed_by: u32, reported: Reported },
    /// An `exec` in place of the calling process, which expects `parent`
    /// as its parent.
    InPlace { parent: u32 },
}

/// The process that arms `command` also starts it. The hook enters
/// `directory` where one is given, then empties the signal mask and sets
/// `umask` where one is given.
///
/// # Errors
///
/// `start_contained` returns the `sigemptyset` error before it changes
/// `command`.
fn start_contained(
    mut command: Passed,
    directory: Option<CString>,
    umask: Option<libc::mode_t>,
    start: Start,
) -> Result<Child, Unstarted> {
    let mut unblocked = MaybeUninit::<libc::sigset_t>::zeroed();
    // SAFETY: the writable set outlives the call and is initialized by it.
    let unblocked = unsafe {
        result(|| libc::sigemptyset(unblocked.as_mut_ptr()))?;
        unblocked.assume_init()
    };
    command.command.process_group(0);
    let setup = move || {
        if let Some(directory) = &directory {
            enter(directory)?;
        }
        mask(libc::SIG_SETMASK, &unblocked)?;
        if let Some(umask) = umask {
            // SAFETY: `umask` takes a mode by value and always succeeds.
            unsafe { libc::umask(umask) };
        }
        Ok(())
    };
    match start {
        Start::Spawn { armed_by, reported } => {
            // SAFETY: in the forked child `setup` calls `chdir` on a
            // string and `pthread_sigmask` on a signal set the closure
            // owns, and `umask`. Each call is async-signal-safe, takes no
            // lock and allocates nothing, and `result` builds each error
            // from an error number. `parent_id` calls `getppid` alone.
            unsafe { spawn_armed(command, armed_by, parent_id, setup, Spawn::Once, reported) }
        }
        Start::InPlace { parent } => {
            let mut command = command.hooked();
            // SAFETY: the hook runs in the calling process ahead of its
            // `exec`. It calls `prctl`, `chdir`, `pthread_sigmask` on a
            // signal set the closure owns, `umask` and `getppid`, and each
            // `io::Error` stores its error number inline.
            unsafe {
                command.pre_exec(move || before_exec_in_place(parent, &setup));
            }
            Err(command.exec().into())
        }
    }
}

/// Whether child `pid` has exited, without reaping it, so its process ID
/// and its process group's ID stay reserved until it is reaped.
pub(crate) fn exited(pid: u32) -> io::Result<bool> {
    let pid = libc::id_t::from(pid);
    let mut info = MaybeUninit::<libc::siginfo_t>::zeroed();
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` is a writable `siginfo_t` that outlives the call.
    match result(|| unsafe { libc::waitid(libc::P_PID, pid, info.as_mut_ptr(), flags) }) {
        Err(error) if error.kind() == io::ErrorKind::Interrupted => return Ok(false),
        probed => probed?,
    }
    // SAFETY: a zeroed `siginfo_t` is a valid value, `waitid` filled it, and
    // with `WNOHANG` a child that has not changed state leaves `si_pid` 0.
    Ok(unsafe { info.assume_init().si_pid() } != 0)
}

/// Sends SIGKILL to every process of process group `group`; `false` when
/// the group holds no process.
pub(crate) fn kill_group(group: u32) -> io::Result<bool> {
    signal_group(group, libc::SIGKILL)
}

/// Whether process group `group` holds a process, a zombie included.
pub(crate) fn group_alive(group: u32) -> io::Result<bool> {
    signal_group(group, 0)
}

fn signal_group(group: u32, signal: i32) -> io::Result<bool> {
    let group = group_id(group)?;
    // SAFETY: `kill` takes integers and touches no memory.
    match result(|| unsafe { libc::kill(-group, signal) }) {
        Ok(()) => Ok(true),
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => Ok(false),
        Err(error) => Err(error),
    }
}

/// `group` as a process group ID; `EINVAL` for 0 and 1, whose negations
/// `kill` and `waitpid` read as the caller's group and every process.
fn group_id(group: u32) -> io::Result<libc::pid_t> {
    libc::pid_t::try_from(group)
        .ok()
        .filter(|group| *group > 1)
        .ok_or_else(|| io::Error::from_raw_os_error(libc::EINVAL))
}

/// Reaps one exited child of process group `group`; `false` when none is
/// ready or none is left.
#[cfg(test)]
pub(crate) fn reap_group(group: u32) -> io::Result<bool> {
    let group = group_id(group)?;
    let mut status = 0;
    // SAFETY: `status` is a writable integer that outlives the call.
    let reaped = fresh(|| unsafe { libc::waitpid(-group, &raw mut status, libc::WNOHANG) });
    if reaped >= 0 {
        return Ok(reaped > 0);
    }
    let error = failure(reaped.into());
    match error.raw_os_error() {
        Some(libc::ECHILD) => Ok(false),
        _ => Err(error),
    }
}

/// `group_members` returns the process IDs that `/proc` lists in process
/// group `group`, apart from `leader`. The caller holds `leader`
/// unreaped, so `group` names the leader's group during the listing.
///
/// # Errors
///
/// `group_members` propagates [`group_id`] errors, `/proc` open and
/// listing errors and `getpgid` errors other than `ESRCH`. It returns
/// `InvalidData` if the listing omits the calling process.
pub(crate) fn group_members(group: u32, leader: u32) -> io::Result<Vec<u32>> {
    let group = group_id(group)?;
    kept_threads::descriptor::check_proc()?;
    let proc = open_dir_nofollow(c"/proc")?;
    let own = std::process::id();
    let (mut members, mut listed) = (Vec::new(), false);
    let mut buffer = vec![0; 32 << 10];
    loop {
        let filled = entries(&proc, &mut buffer)?;
        if filled == 0 {
            break;
        }
        for name in names(&buffer[..filled]) {
            let Some(process) = numbered(name) else {
                continue;
            };
            listed |= process == own;
            let grouped = match group_of(process) {
                Err(error) if error.kind() == io::ErrorKind::PermissionDenied => None,
                grouped => grouped?,
            };
            if process != leader && grouped == Some(group) {
                members.push(process);
            }
        }
    }
    if !listed {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a listing of `/proc` omits the calling process",
        ));
    }
    Ok(members)
}

fn numbered(name: &[u8]) -> Option<u32> {
    let digits = name.iter().all(u8::is_ascii_digit);
    std::str::from_utf8(name)
        .ok()?
        .parse()
        .ok()
        .filter(|_| digits)
}

/// `group_of` returns the process group of `process`, or `None` if
/// `process` exceeds `pid_t::MAX` or `getpgid` reports `ESRCH`.
fn group_of(process: u32) -> io::Result<Option<libc::pid_t>> {
    let Ok(process) = libc::pid_t::try_from(process) else {
        return Ok(None);
    };
    // SAFETY: `getpgid` takes its argument by value.
    let group = fresh(|| unsafe { libc::getpgid(process) });
    if group >= 0 {
        return Ok(Some(group));
    }
    match failure(group.into()) {
        error if error.raw_os_error() == Some(libc::ESRCH) => Ok(None),
        error => Err(error),
    }
}

/// `reap_member` reaps `member` if [`exited`] shows it as an ended child
/// of this process and `getpgid` places it in `group`. An unreaped
/// child keeps its process ID, so the three calls name one process.
/// `reap_member` returns `false` for a running member and for a member
/// whose parent is another process.
///
/// # Errors
///
/// `reap_member` propagates [`group_id`] errors, [`exited`] errors
/// other than `ECHILD` and `getpgid` errors other than `ESRCH`. It
/// propagates all `waitpid` errors.
pub(crate) fn reap_member(group: u32, member: u32) -> io::Result<bool> {
    let group = group_id(group)?;
    match exited(member) {
        Ok(true) => {}
        Ok(false) => return Ok(false),
        Err(error) if no_child(&error) => return Ok(false),
        Err(error) => return Err(error),
    }
    if group_of(member)? != Some(group) {
        return Ok(false);
    }
    let mut status = 0;
    // SAFETY: `status` is a writable integer that outlives the call.
    // `group_of` returned a group for `member`, so `member` fits `pid_t`.
    let reaped =
        fresh(|| unsafe { libc::waitpid(member.cast_signed(), &raw mut status, libc::WNOHANG) });
    if reaped >= 0 {
        return Ok(reaped > 0);
    }
    Err(failure(reaped.into()))
}

/// `Refused` preserves the descriptor-open error and records the cleanup
/// outcome. `reaped` is true when `try_wait()` returns an exit status or
/// reports `ECHILD`; either result ends cleanup.
#[derive(Debug)]
pub(crate) struct Refused {
    pub(crate) error: io::Error,
    pub(crate) reaped: bool,
}

/// Reaps each gate of `gates` that has ended, without waiting, and drops
/// its handle. A gate that still runs stays in `gates`, as does one whose
/// wait fails with another error than `ECHILD`.
pub(crate) fn reap_ended(gates: &mut Vec<std::process::Child>) {
    gates.retain_mut(|gate| match gate.try_wait() {
        Ok(Some(_)) => false,
        Ok(None) => true,
        Err(error) => error.raw_os_error() != Some(libc::ECHILD),
    });
}

/// A child identity held by the kernel until descriptor-targeted reap.
#[derive(Debug)]
pub(crate) struct Process(File);

impl Process {
    /// Opens a process descriptor for `child`, which the caller has not
    /// waited for, through [`kept_threads::descriptor::Proc::of_child`]
    /// beneath the `/proc` root that `proc` holds: the
    /// value `pidfd_open` returns is owned once `/proc` shows it as a
    /// process descriptor of `child`, a wait through it finds a process
    /// this process may wait on, and that process names this one as its
    /// parent.
    ///
    /// # Errors
    ///
    /// The `pidfd_open` error unchanged, the one error of this call that
    /// carries an OS error code; `InvalidData` for a value
    /// of 0 and for a record that names another process or parent; the
    /// kind of the `waitid` error for a refused wait through the value;
    /// and the kind of the read's error for an unread record. A value that
    /// fails a check stays open and unowned.
    pub(crate) fn open(
        proc: &kept_threads::descriptor::Proc,
        child: &std::process::Child,
    ) -> io::Result<Self> {
        proc.of_child(child.id())
            .map(|descriptor| Self(descriptor.into()))
    }

    /// Opens a process descriptor for the gate `child` as [`Process::open`]
    /// does. Where the open fails, cleanup closes the gate's standard
    /// input and attempts to send SIGKILL through `child`. Cleanup polls
    /// at `poll` intervals for up to `bound` ([`reaped_within`]) even if
    /// `child.kill()` fails. The caller holds SIGCHLD at its default
    /// disposition ([`child_exits`]), so the unreaped gate's PID names it
    /// at the signal.
    ///
    /// # Errors
    ///
    /// `Refused.error` preserves the [`Process::open`] error. If
    /// `Refused.reaped` is false, the caller retains `child` for
    /// [`reap_ended`].
    pub(crate) fn open_or_reap(
        proc: &kept_threads::descriptor::Proc,
        child: &mut std::process::Child,
        bound: Duration,
        poll: Duration,
    ) -> Result<Self, Refused> {
        let error = match Self::open(proc, child) {
            Ok(process) => return Ok(process),
            Err(error) => error,
        };
        drop(child.stdin.take());
        let _ = child.kill();
        let reaped = reaped_within(child, bound, poll);
        Err(Refused { error, reaped })
    }

    pub(crate) fn reap(&self) -> io::Result<Option<std::process::ExitStatus>> {
        let mut info = MaybeUninit::<libc::siginfo_t>::zeroed();
        // SAFETY: the writable siginfo and borrowed descriptor outlive waitid.
        result(|| unsafe {
            libc::waitid(
                libc::P_PIDFD,
                self.0.as_raw_fd().cast_unsigned(),
                info.as_mut_ptr(),
                libc::WEXITED | libc::WNOHANG,
            )
        })?;
        // SAFETY: zeroed siginfo_t is valid; waitid initializes child fields or leaves zero si_pid.
        let info = unsafe { info.assume_init() };
        // SAFETY: WEXITED reports the child-status union.
        if unsafe { info.si_pid() } == 0 {
            return Ok(None);
        }
        // SAFETY: WEXITED reports the child-status union.
        let status = unsafe { info.si_status() };
        child_status(info.si_code, status).map(Some)
    }
}

fn child_status(code: i32, status: i32) -> io::Result<std::process::ExitStatus> {
    use std::os::unix::process::ExitStatusExt;
    let raw = match code {
        libc::CLD_EXITED => status << 8,
        libc::CLD_KILLED => status,
        libc::CLD_DUMPED => status | 0x80,
        _ => return Err(io::Error::other("unexpected pidfd wait status")),
    };
    Ok(std::process::ExitStatus::from_raw(raw))
}

thread_local! {
    static SIGNALS_ACTIVE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Blocked interruption signals read on the owning thread's descriptor.
/// Drop preserves the owning thread's blocked interruption mask.
pub(crate) struct Signals {
    file: File,
    thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

impl Signals {
    pub(crate) fn open() -> io::Result<Self> {
        if SIGNALS_ACTIVE.get() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "thread already owns custody signals",
            ));
        }
        child_exits()?;
        let vacant = zero_closed()?;
        let set = interruptions()?;
        let mut previous = MaybeUninit::<libc::sigset_t>::zeroed();
        // SAFETY: both signal sets outlive the call, which fills previous.
        let code = unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &set, previous.as_mut_ptr()) };
        if code != 0 {
            return Err(io::Error::from_raw_os_error(code));
        }
        // SAFETY: zeroed sigset_t is valid; pthread_sigmask supplies the previous bits.
        let previous = unsafe { previous.assume_init() };
        // SAFETY: set outlives signalfd, which returns a new descriptor.
        let descriptor =
            fresh(|| unsafe { libc::signalfd(-1, &set, libc::SFD_CLOEXEC | libc::SFD_NONBLOCK) });
        // SAFETY: a successful signalfd returns a fresh descriptor.
        let file = match unsafe { owned(descriptor.into(), vacant) } {
            Ok(file) => file,
            Err(error) => {
                mask(libc::SIG_SETMASK, &previous)?;
                return Err(error);
            }
        };
        SIGNALS_ACTIVE.set(true);
        Ok(Self {
            file,
            thread: std::marker::PhantomData,
        })
    }

    pub(crate) fn take(&self) -> io::Result<Option<i32>> {
        use std::io::Read;
        let mut bytes = [0; size_of::<libc::signalfd_siginfo>()];
        loop {
            match (&self.file).read(&mut bytes) {
                Ok(count) if count == bytes.len() => {
                    return Ok(Some(
                        u32::from_ne_bytes(bytes[..4].try_into().expect("four signal bytes"))
                            .cast_signed(),
                    ));
                }
                Ok(_) => return Err(io::Error::other("short signal descriptor read")),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        SIGNALS_ACTIVE.set(false);
    }
}

/// Descriptor references outlive each poll through the set's borrow lifetime.
pub(crate) struct PollSet<'a> {
    descriptors: Vec<libc::pollfd>,
    borrowed: std::marker::PhantomData<&'a File>,
}

impl<'a> PollSet<'a> {
    pub(crate) fn new(signals: &'a Signals) -> Self {
        Self {
            descriptors: vec![libc::pollfd {
                fd: signals.file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            }],
            borrowed: std::marker::PhantomData,
        }
    }

    pub(crate) fn add(&mut self, process: Option<&'a Process>, events: &'a File) {
        if let Some(process) = process {
            self.descriptors.push(libc::pollfd {
                fd: process.0.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
        }
        self.descriptors.push(libc::pollfd {
            fd: events.as_raw_fd(),
            events: libc::POLLPRI | libc::POLLERR,
            revents: 0,
        });
    }

    pub(crate) fn poll(&mut self, timeout: Duration) -> io::Result<()> {
        let millis = timeout.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32;
        // SAFETY: the vector stays writable and its descriptors stay borrowed during poll.
        let ready = fresh(|| unsafe {
            libc::poll(
                self.descriptors.as_mut_ptr(),
                self.descriptors.len() as libc::nfds_t,
                millis,
            )
        });
        if ready < 0 {
            Err(failure(ready.into()))
        } else {
            Ok(())
        }
    }
}

pub(crate) fn descriptor_limit(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::EMFILE)
}

pub(crate) fn no_child(error: &io::Error) -> bool {
    error.raw_os_error() == Some(libc::ECHILD)
}

pub(crate) const KILL_SIGNAL: u64 = libc::SIGKILL as u64;
pub(crate) const STOP_SIGNALS: &[u64] = &[TERM_SIGNAL as u64, libc::SIGINT as u64];
pub(crate) const CPU_SIGNAL: i32 = libc::SIGXCPU;
pub(crate) const OUTPUT_SIGNAL: i32 = libc::SIGXFSZ;

fn output_signal() -> io::Result<libc::sigset_t> {
    let mut set = MaybeUninit::<libc::sigset_t>::zeroed();
    // SAFETY: `set` is a writable `sigset_t` that outlives each call, and
    // `sigemptyset` initializes it before `sigaddset` reads it.
    unsafe {
        result(|| libc::sigemptyset(set.as_mut_ptr()))?;
        result(|| libc::sigaddset(set.as_mut_ptr(), OUTPUT_SIGNAL))?;
        Ok(set.assume_init())
    }
}

pub(crate) struct OutputSignalHeld {
    previous: libc::sigset_t,
    thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

pub(crate) fn hold_output_signal() -> io::Result<OutputSignalHeld> {
    let set = output_signal()?;
    let mut previous = MaybeUninit::<libc::sigset_t>::zeroed();
    // SAFETY: both signal sets outlive the call, which fills previous.
    let code = unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &set, previous.as_mut_ptr()) };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code));
    }
    Ok(OutputSignalHeld {
        // SAFETY: zeroed sigset_t is valid; pthread_sigmask supplies the previous bits.
        previous: unsafe { previous.assume_init() },
        thread: std::marker::PhantomData,
    })
}

#[cfg(test)]
pub(crate) fn output_signal_blocked() -> io::Result<bool> {
    let mut current = MaybeUninit::<libc::sigset_t>::zeroed();
    // SAFETY: a null new set preserves the thread's mask. On success,
    // `pthread_sigmask` writes the mask to `current`, which stays valid
    // throughout the call.
    let code =
        unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), current.as_mut_ptr()) };
    if code != 0 {
        return Err(io::Error::from_raw_os_error(code));
    }
    // SAFETY: the successful call above initialized `current`, which stays
    // valid throughout `sigismember`.
    Ok(unsafe { libc::sigismember(current.as_ptr(), OUTPUT_SIGNAL) } == 1)
}

impl Drop for OutputSignalHeld {
    fn drop(&mut self) {
        if let Ok(set) = output_signal() {
            let now = libc::timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            // SAFETY: `set` and `now` outlive the call, and `sigtimedwait`
            // accepts a null `siginfo_t` pointer.
            unsafe { libc::sigtimedwait(&raw const set, std::ptr::null_mut(), &raw const now) };
        }
        let _ = mask(libc::SIG_SETMASK, &self.previous);
    }
}

pub(crate) fn cpu_limit() -> io::Result<u64> {
    hard_limit(libc::RLIMIT_CPU as u64)
}

pub(crate) fn file_limit() -> io::Result<u64> {
    hard_limit(libc::RLIMIT_FSIZE as u64)
}

/// Lowers the soft descriptor limit to `soft` open descriptors, keeping the
/// hard limit.
#[cfg(test)]
pub(crate) fn restrict_descriptor_limit(soft: u64) -> io::Result<()> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: limit is writable storage for one rlimit that outlives the call.
    result(|| unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) })?;
    limit.rlim_cur = soft;
    // SAFETY: limit is initialized storage for one rlimit that outlives the call.
    result(|| unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) })
}

#[cfg(test)]
pub(crate) fn restrict_file_limit(soft: u64, hard: u64) -> io::Result<()> {
    restrict_limit(libc::RLIMIT_FSIZE as u64, soft, hard)
}

#[cfg(test)]
pub(crate) fn restrict_process_limit(soft: u64, hard: u64) -> io::Result<()> {
    restrict_limit(libc::RLIMIT_NPROC as u64, soft, hard)
}

#[cfg(test)]
fn restrict_limit(resource: u64, soft: u64, hard: u64) -> io::Result<()> {
    let resource = resource
        .try_into()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid limit resource"))?;
    let limit = libc::rlimit {
        rlim_cur: soft,
        rlim_max: hard,
    };
    // SAFETY: limit is initialized storage for one rlimit that outlives the call.
    result(|| unsafe { libc::setrlimit(resource, &limit) })
}

pub(crate) fn controller_file_limit() -> io::Result<u64> {
    let mut limit = limits(libc::RLIMIT_FSIZE as u64)?;
    if limit.rlim_cur > limit.rlim_max {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    if limit.rlim_cur < limit.rlim_max {
        limit.rlim_cur = limit.rlim_max;
        crate::step::call(crate::step::Step::Limits, || {
            // SAFETY: limit is initialized storage for one rlimit that outlives the call.
            result(|| unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) })
        })?;
    }
    Ok(limit.rlim_max)
}

fn hard_limit(resource: u64) -> io::Result<u64> {
    Ok(limits(resource)?.rlim_max)
}

const UNWRITTEN: libc::rlimit = libc::rlimit {
    rlim_cur: libc::RLIM_INFINITY,
    rlim_max: 0,
};

/// # Errors
///
/// `limits` returns `InvalidInput` for a `resource` outside the C
/// library's resource type, and `EIO` when the query returns 0 and its
/// output equals [`UNWRITTEN`].
fn limits(resource: u64) -> io::Result<libc::rlimit> {
    let queried = resource
        .try_into()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid limit resource"))?;
    crate::step::call(crate::step::Step::Limits, || {
        let mut limit = UNWRITTEN;
        // SAFETY: limit is writable storage for one rlimit that outlives the call.
        result(|| unsafe { libc::getrlimit(queried, &mut limit) })?;
        (limit.rlim_cur, limit.rlim_max) =
            crate::step::limit(resource, (limit.rlim_cur, limit.rlim_max));
        overwritten(limit)
    })
}

fn overwritten(limit: libc::rlimit) -> io::Result<libc::rlimit> {
    if (limit.rlim_cur, limit.rlim_max) == (UNWRITTEN.rlim_cur, UNWRITTEN.rlim_max) {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    Ok(limit)
}

pub(crate) fn searchable(path: &std::path::Path) -> io::Result<()> {
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))?;
    // SAFETY: the NUL-terminated path outlives the effective-credential access query.
    result(|| unsafe {
        libc::faccessat(libc::AT_FDCWD, path.as_ptr(), libc::X_OK, libc::AT_EACCESS)
    })
}

/// Sets up `command` to start in `directory` with a file size limit of
/// `file_bytes`, a CPU limit of `cpu_seconds` whose hard limit is one
/// second above it, and to receive SIGKILL when the thread that spawns it
/// exits.
/// A child that reads a nonzero parent ID other than its spawner's
/// exits with [`ORPHANED`] before `exec`: ahead of the hook's calls
/// where its first read shows it, and whether or not they failed where
/// a later read does. A child that reads a parent ID of 0 starts no
/// program: it reports its hook's first failed call, or `ESRCH`.
/// The standard library's own steps (standard streams, process group,
/// the caller's hooks, `exec`) report through the library, which aborts
/// a child whose spawner's descriptors are closed. Before Linux 6.18 a
/// successful request and a matching parent ID do not show that the
/// signal will arrive.
/// A command that holds a working directory of its own is refused.
/// The spawn is step [`crate::step::Step::Spawn`], which runs again while
/// it fails with `EINTR`.
///
/// # Errors
///
/// `spawn_gate` returns `InvalidInput` before modifying `command` for a
/// `cpu_seconds` of [`CPU_HARD_MAX`] or more, since the hard limit is
/// `cpu_seconds + 1`, and for a `file_bytes` above [`LIMIT_MAX`]. It returns
/// the spawn error if spawning fails.
pub(crate) fn spawn_gate(
    command: Passed,
    directory: &std::path::Path,
    file_bytes: u64,
    cpu_seconds: u64,
) -> Result<Child, Unstarted> {
    spawn_gate_armed_by(
        command,
        directory,
        file_bytes,
        cpu_seconds,
        std::process::id(),
    )
}

fn spawn_gate_armed_by(
    command: Passed,
    directory: &std::path::Path,
    file_bytes: u64,
    cpu_seconds: u64,
    armed_by: u32,
) -> Result<Child, Unstarted> {
    let cpu_hard = cpu_seconds
        .checked_add(1)
        .filter(|hard| *hard <= CPU_HARD_MAX && file_bytes <= LIMIT_MAX)
        .ok_or(io::ErrorKind::InvalidInput)
        .map_err(io::Error::from)?;
    let directory = c_path(directory)?;
    let setup = move || {
        enter(&directory)?;
        let limit = libc::rlimit {
            rlim_cur: file_bytes,
            rlim_max: file_bytes,
        };
        // SAFETY: `setrlimit` reads `limit`, which lives on this stack
        // through the call.
        result(|| unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) })?;
        let cpu = libc::rlimit {
            rlim_cur: cpu_seconds,
            rlim_max: cpu_hard,
        };
        // SAFETY: `setrlimit` reads `cpu`, which lives on this stack
        // through the call.
        result(|| unsafe { libc::setrlimit(libc::RLIMIT_CPU, &cpu) })
    };
    // SAFETY: in the forked child `setup` calls `chdir` on a string the
    // closure owns and `setrlimit` twice on a limit of its own stack.
    // Each call is async-signal-safe, takes no lock and allocates
    // nothing, and `result` builds each error from `errno`. `parent_id`
    // calls `getppid` alone.
    unsafe {
        spawn_armed(
            command,
            armed_by,
            parent_id,
            setup,
            Spawn::Step,
            Reported::Reaped,
        )
    }
}

pub(crate) fn clear_parent_death() -> io::Result<()> {
    let none: libc::c_ulong = 0;
    // SAFETY: this prctl option takes integer arguments and clears kernel process state.
    result(|| unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, none, none, none, none) })
}

pub(crate) fn terminate_child(child: &mut std::process::Child) -> io::Result<bool> {
    if exited(child.id())? {
        return Ok(false);
    }
    let pid = libc::pid_t::try_from(child.id()).map_err(|_| io::ErrorKind::InvalidInput)?;
    // SAFETY: kill takes integer arguments.
    match result(|| unsafe { libc::kill(pid, libc::SIGTERM) }) {
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => Ok(false),
        result => result.map(|()| true),
    }
}

/// Before `exec`, a forked child exits with `ORPHANED` if the parent PID
/// it reads is nonzero and differs from the PID of the process that
/// armed and spawned its command. A child that reads a parent PID of 0,
/// a parent outside its PID namespace, starts no program either: it
/// reports its hook's first failed call through the status pipe, or
/// `ESRCH` where each call succeeded, which the case
/// `a_forked_child_that_reads_parent_0_reports_esrch_to_its_spawner`
/// holds. A program that ran can exit with the same status. The
/// process that adopts the orphan reaps it and discards the status.
const ORPHANED: libc::c_int = 127;

/// Before `exec`, a forked child exits with `HOOK_FAILED` once it has
/// written the error number of a failed hook call to its spawner's status
/// pipe. A program that ran can exit with the same status.
const HOOK_FAILED: libc::c_int = 126;

/// `status_pipe` returns one spawn's pipe ends in `(read, write)` order. A
/// successful `exec` closes both descriptors in the child. Both are
/// numbered above standard error, because a child sets up its standard
/// streams at descriptors 0 to 2 before its hook runs.
fn status_pipe() -> io::Result<(File, File)> {
    let mut ends: [libc::c_int; 2] = [-1; 2];
    // SAFETY: `pipe2` writes two descriptor numbers to `ends`, which
    // outlives the call.
    result(|| unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) })?;
    let [reader, writer] = ends.map(|end| {
        if end < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a pipe's creation returned success and wrote no descriptor",
            ));
        }
        // SAFETY: `pipe2` succeeded and wrote `end`, a new descriptor
        // that this value alone owns.
        above_stdio(unsafe { File::from_raw_fd(end) })
    });
    Ok((reader?, writer?))
}

/// `hook_error` reads the status pipe without waiting. `None` is a pipe
/// that holds no byte, at its end or with a write end still open. It
/// stands for a hook that ended with no report only behind the return
/// of `Command::spawn`. One whole `libc::c_int` above zero is the error
/// number a forked child's hook wrote.
///
/// # Errors
///
/// `hook_error` returns `InvalidData` for a report cut inside an error
/// number, for a read count above the bytes asked for and for a number
/// of zero or below, and the error of a failed read.
fn hook_error(mut status: File) -> io::Result<Option<io::Error>> {
    use std::io::Read;
    let mut code = [0; size_of::<libc::c_int>()];
    let mut held = 0;
    while held < code.len() {
        match status.read(&mut code[held..]) {
            Ok(0) => break,
            Ok(count) if count > code.len() - held => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "a status read returned {count} bytes for {} asked",
                        code.len() - held
                    ),
                ));
            }
            Ok(count) => held += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            Err(error) => return Err(error),
        }
    }
    if held == 0 {
        return Ok(None);
    }
    if held < code.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "a child's status report ends after {held} of {} bytes",
                code.len()
            ),
        ));
    }
    let number = libc::c_int::from_ne_bytes(code);
    if number <= 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a child's status report holds {number}, which is no error number"),
        ));
    }
    Ok(Some(io::Error::from_raw_os_error(number)))
}

/// Starts `command` by `Command::spawn`, called as `mode` states, with
/// [`before_exec_forked`] as its hook. In the forked child the hook
/// clears the close-on-exec flag of each file `command` carries and then
/// runs `setup`. The hook reports a failed call through the status pipe:
/// the child writes the error number and ends by `_exit`, and
/// `spawn_armed` reads the pipe once `spawn` returns.
///
/// The read takes the bytes the pipe holds and waits for no writer: by
/// the return of `spawn` the child's hook has ended, so an empty pipe
/// is a child with no report, whether or not another forked process
/// holds a copy of the write end.
///
/// # Safety
///
/// `setup` and `parent` run in the forked child of a process with other
/// threads. Each must make only async-signal-safe calls that take no
/// lock and allocate nothing, and `setup` must build each error from an
/// error number.
///
/// # Errors
///
/// `spawn_armed` returns `InvalidInput`, ahead of the pipe, for a command
/// that holds a working directory of its own: a spawn form's argument is
/// the one source of the directory.
/// `spawn_armed` returns pipe creation or `spawn` errors with no child.
/// For a child whose hook call failed, and for a pipe read that fails or
/// ends inside an error number, it returns that error once [`ended`] has
/// run, with the child where [`ended`] left it unreaped.
unsafe fn spawn_armed(
    command: Passed,
    armed_by: u32,
    parent: fn() -> libc::pid_t,
    setup: impl Fn() -> io::Result<()> + Send + Sync + 'static,
    mode: Spawn,
    reported: Reported,
) -> Result<Child, Unstarted> {
    if let Ok(mut kept) = UNREAPED.try_lock() {
        reap_ended(&mut kept);
    }
    let Passed { mut command, files } = command;
    if command.get_current_dir().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "a command for a spawn form holds a working directory of its own",
        )
        .into());
    }
    if let Some(low) = files.iter().find(|file| standard(file.as_raw_fd())) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "a command for a spawn form carries descriptor {}, a standard stream's number",
                low.as_raw_fd()
            ),
        )
        .into());
    }
    let (status, report) = status_pipe()?;
    let number = report.as_raw_fd();
    let setup = move || {
        for file in &files {
            // SAFETY: F_SETFD takes integers and touches no memory. The
            // closure owns `file`, so its descriptor is open in the
            // forked child.
            result(|| unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFD, 0) })?;
        }
        setup()
    };
    // SAFETY: the hook runs in the forked child before exec. The
    // caller's contract covers `parent` and its `setup`, and the closure
    // above adds `fcntl` on descriptors it owns. `report` stays open
    // until the last `spawn` returns, so `number` names the pipe's write
    // end in each child `spawn` forks.
    unsafe {
        command.pre_exec(move || {
            before_exec_forked(armed_by, number, parent, &setup);
            Ok(())
        });
    }
    let spawned = match mode {
        Spawn::Once => command.spawn(),
        Spawn::Step => crate::step::call(crate::step::Step::Spawn, || command.spawn()),
    };
    drop(report);
    let child = spawned?;
    let (error, whole) = match hook_error(status) {
        Ok(None) => return Ok(child),
        Ok(Some(error)) => (error, true),
        Err(error) => (error, false),
    };
    let unreaped = ended(child, whole && reported == Reported::Reaped);
    Err(Unstarted { error, unreaped })
}

/// The time a failed spawn's cleanup polls for its killed child's exit.
const REAP_BOUND: Duration = Duration::from_secs(5);
const REAP_POLL: Duration = Duration::from_millis(1);

/// `Reported` selects how [`spawn_armed`] handles a child that reports a
/// hook failure. The child ends before its `exec`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reported {
    /// `spawn_armed` polls for the child's exit for at most
    /// [`REAP_BOUND`], for a holder that waits on the child alone.
    Reaped,
    /// `spawn_armed` returns the child unreaped, for a holder that
    /// drains the child's process group. A hook that the command
    /// registered before the arming hook can fork a member of the group,
    /// and the unreaped child reserves the group's ID.
    Returned,
}

/// Closes `child`'s standard input, so a gate that waits for its go byte
/// reads the end of its input, and tries to send SIGKILL to `child`'s
/// process group and to `child` while the unreaped `child` reserves the
/// group's ID. Neither signal's result is kept.
///
/// A `reported` child wrote its hook's failure and ends ahead of its
/// `exec`: `ended` polls for its exit for at most [`REAP_BOUND`] and
/// returns it only when that reap neither succeeded nor failed with
/// `ECHILD`. A child with no whole report may have run its program, so
/// `ended` returns it unreaped: the leader's reap is the last hold on
/// the group's ID, and the holder's own cleanup decides when to give it
/// up.
fn ended(mut child: Child, reported: bool) -> Option<Child> {
    drop(child.stdin.take());
    let _ = kill_group(child.id());
    let _ = child.kill();
    if reported && reaped(&mut child) {
        return None;
    }
    Some(child)
}

/// Whether a poll of at most [`REAP_BOUND`] reaped `child` or found it
/// no child of this process.
fn reaped(child: &mut Child) -> bool {
    reaped_within(child, REAP_BOUND, REAP_POLL)
}

/// Whether [`reap_within`] reaped `child` or found it no child of this
/// process, which `ECHILD` reports.
pub(crate) fn reaped_within(child: &mut Child, bound: Duration, poll: Duration) -> bool {
    match reap_within(child, bound, poll) {
        Ok(status) => status.is_some(),
        Err(waited) => waited.raw_os_error() == Some(libc::ECHILD),
    }
}

pub(crate) fn close_streams(child: &mut Child) {
    drop((child.stdin.take(), child.stdout.take(), child.stderr.take()));
}

/// Keeps `child` for the reap a later [`spawn_armed`] call makes.
/// `retain` releases this process's pipe endpoints before storing
/// `child` for reaping.
pub(crate) fn retain(mut child: Child) {
    close_streams(&mut child);
    UNREAPED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(child);
}

/// Sleeps for `duration` on the monotonic clock in one call, which
/// returns early when a signal interrupts it.
///
/// # Errors
///
/// `pause` returns the error of a refused `clock_nanosleep`.
pub(crate) fn pause(duration: Duration) -> io::Result<()> {
    let request = libc::timespec {
        tv_sec: libc::time_t::try_from(duration.as_secs()).unwrap_or(libc::time_t::MAX),
        tv_nsec: libc::c_long::from(duration.subsec_nanos()),
    };
    // SAFETY: `clock_nanosleep` reads `request`, which outlives the call,
    // and a null remainder asks for none.
    let code = unsafe {
        libc::clock_nanosleep(
            libc::CLOCK_MONOTONIC,
            0,
            &raw const request,
            std::ptr::null_mut(),
        )
    };
    match code {
        0 | libc::EINTR => Ok(()),
        code => Err(io::Error::from_raw_os_error(code)),
    }
}

/// Polls `child` until `try_wait` returns its status or an error, or
/// until a poll that began with `bound` spent finds it running. The
/// clock is read ahead of each poll, so a `bound` of zero still reaps a
/// child that has ended, and a child that ends inside `bound` is reaped
/// by the poll behind it. Each [`pause`] asks for `min(poll, remaining)`.
/// A poll whose `try_wait` fails with `EINTR` reads as a running child.
///
/// # Errors
///
/// `reap_within` returns each other `try_wait` error.
/// `reap_within` polls once more if `pause` fails. If the child is
/// still running, `reap_within` returns a custom error with the kind of
/// the `pause` error and a `raw_os_error()` value of `None`, so `ECHILD`
/// comes from `try_wait` alone.
pub(crate) fn reap_within(
    child: &mut Child,
    bound: Duration,
    poll: Duration,
) -> io::Result<Option<std::process::ExitStatus>> {
    let begun = std::time::Instant::now();
    loop {
        let spent = begun.elapsed() >= bound;
        if let Some(status) = polled(child)? {
            return Ok(Some(status));
        }
        if spent {
            return Ok(None);
        }
        let left = bound.saturating_sub(begun.elapsed());
        if left.is_zero() {
            continue;
        }
        let Err(refusal) = pause(poll.min(left)) else {
            continue;
        };
        return match polled(child)? {
            Some(status) => Ok(Some(status)),
            None => Err(io::Error::new(
                refusal.kind(),
                format!("a reap's pause was refused: {refusal}"),
            )),
        };
    }
}

/// `polled` treats `EINTR` as a running child.
pub(crate) fn polled(child: &mut Child) -> io::Result<Option<std::process::ExitStatus>> {
    match child.try_wait() {
        Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(None),
        polled => polled,
    }
}

/// How [`spawn_armed`] calls `Command::spawn`.
#[derive(Clone, Copy)]
enum Spawn {
    Once,
    /// As step [`crate::step::Step::Spawn`], which calls again while the
    /// spawn fails with `EINTR`.
    Step,
}

/// A command and the files the process it starts holds across its
/// `exec`, each at the number this process holds it at. An armed spawn
/// form clears each file's close-on-exec flag in the forked child, behind
/// the parent-death request, so a refused `fcntl` reports through the
/// status pipe. This process's descriptors keep the flag. The value
/// keeps each file open while it lives.
pub(crate) struct Passed {
    command: Command,
    files: Vec<std::sync::Arc<File>>,
}

impl Passed {
    pub(crate) fn new(program: impl AsRef<std::ffi::OsStr>) -> Self {
        Self {
            command: Command::new(program),
            files: Vec::new(),
        }
    }

    /// Adds `file` to those the started process keeps across its `exec`.
    /// A start refuses a `file` numbered 0 to 2, where its child holds a
    /// standard stream: an armed spawn form with `InvalidInput` ahead of
    /// its fork, and the [`pass`] hook with `EINVAL`.
    pub(crate) fn carry(&mut self, file: std::sync::Arc<File>) {
        self.files.push(file);
    }

    /// The command for a start outside the armed spawn forms, with one
    /// [`pass`] hook for each carried file.
    pub(crate) fn hooked(self) -> Command {
        let Self { mut command, files } = self;
        for file in files {
            pass(&mut command, file);
        }
        command
    }

    /// Starts the [`Passed::hooked`] command by `Command::spawn`. This
    /// method stands ahead of `Command::spawn`, so a spawn of a `Passed`
    /// outside the armed forms keeps its files.
    pub(crate) fn spawn(self) -> io::Result<Child> {
        self.hooked().spawn()
    }

    pub(crate) fn get_envs(&self) -> std::process::CommandEnvs<'_> {
        self.command.get_envs()
    }

    pub(crate) fn get_program(&self) -> &std::ffi::OsStr {
        self.command.get_program()
    }
}

impl Passed {
    pub(crate) fn arg(&mut self, arg: impl AsRef<std::ffi::OsStr>) -> &mut Self {
        self.command.arg(arg);
        self
    }

    pub(crate) fn args<S: AsRef<std::ffi::OsStr>>(
        &mut self,
        args: impl IntoIterator<Item = S>,
    ) -> &mut Self {
        self.command.args(args);
        self
    }

    pub(crate) fn arg0(&mut self, arg: impl AsRef<std::ffi::OsStr>) -> &mut Self {
        self.command.arg0(arg);
        self
    }

    pub(crate) fn envs<K: AsRef<std::ffi::OsStr>, V: AsRef<std::ffi::OsStr>>(
        &mut self,
        vars: impl IntoIterator<Item = (K, V)>,
    ) -> &mut Self {
        self.command.envs(vars);
        self
    }

    pub(crate) fn env(
        &mut self,
        key: impl AsRef<std::ffi::OsStr>,
        value: impl AsRef<std::ffi::OsStr>,
    ) -> &mut Self {
        self.command.env(key, value);
        self
    }

    pub(crate) fn env_remove(&mut self, key: impl AsRef<std::ffi::OsStr>) -> &mut Self {
        self.command.env_remove(key);
        self
    }

    pub(crate) fn env_clear(&mut self) -> &mut Self {
        self.command.env_clear();
        self
    }

    pub(crate) fn stdin(&mut self, stream: impl Into<std::process::Stdio>) -> &mut Self {
        self.command.stdin(stream);
        self
    }

    pub(crate) fn stdout(&mut self, stream: impl Into<std::process::Stdio>) -> &mut Self {
        self.command.stdout(stream);
        self
    }

    pub(crate) fn stderr(&mut self, stream: impl Into<std::process::Stdio>) -> &mut Self {
        self.command.stderr(stream);
        self
    }
}

/// Why a spawn form returned no child to supervise.
#[derive(Debug)]
pub(crate) struct Unstarted {
    /// The error of the failed call: one ahead of the spawn, the spawn,
    /// a hook call the child reported, or the status read.
    pub(crate) error: io::Error,
    /// The spawned child where [`ended`] left it unreaped: a child that
    /// may have run its program, or one whose reap stayed unconfirmed.
    /// [`ended`] tried to send SIGKILL to it and to its group and kept
    /// neither result, so it may still run. The holder owns its reap and
    /// the cleanup of its group. `None` is a spawn that made no child, or
    /// a child that reported its hook's failure and was reaped.
    pub(crate) unreaped: Option<Child>,
}

impl From<io::Error> for Unstarted {
    fn from(error: io::Error) -> Self {
        Self {
            error,
            unreaped: None,
        }
    }
}

impl Unstarted {
    /// Polls for an unreaped child's exit for at most [`REAP_BOUND`],
    /// [`retain`]s a child still unreaped then, and returns the error.
    /// `retained` releases this process's pipe endpoints before the
    /// poll, so a child blocked on a full pipe can end within it.
    pub(crate) fn retained(self) -> io::Error {
        if let Some(mut child) = self.unreaped {
            close_streams(&mut child);
            if !reaped(&mut child) {
                retain(child);
            }
        }
        self.error
    }
}

/// The children [`retain`] keeps. Each [`spawn_armed`] call reaps those
/// that have ended.
static UNREAPED: std::sync::Mutex<Vec<Child>> = std::sync::Mutex::new(Vec::new());

fn parent_id() -> libc::pid_t {
    // SAFETY: getppid takes no pointers and returns the current parent identity.
    unsafe { libc::getppid() }
}

/// What the parent PID a forked child reads shows of its parent.
#[derive(Debug, PartialEq, Eq)]
enum Parent {
    /// The process that armed and spawned the command.
    Spawner,
    /// A process outside the child's PID namespace, alive or gone, which
    /// reads as 0.
    Outside,
    /// Another process of the child's PID namespace.
    Adopter,
}

fn parent_read(observed: libc::pid_t, armed_by: u32) -> Parent {
    match observed {
        0 => Parent::Outside,
        observed if observed.cast_unsigned() == armed_by => Parent::Spawner,
        _ => Parent::Adopter,
    }
}

/// Asks the kernel to send the calling process SIGKILL when the thread
/// that is its parent exits, and runs `setup` if `prctl` succeeds.
///
/// # Errors
///
/// The error of the first failed call: `prctl`, then `setup`.
fn arm(setup: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let none: libc::c_ulong = 0;
    // SAFETY: this prctl option takes integer arguments and touches kernel process state.
    result(|| unsafe {
        libc::prctl(
            libc::PR_SET_PDEATHSIG,
            libc::SIGKILL as libc::c_ulong,
            none,
            none,
            none,
        )
    })?;
    setup()
}

/// `before_exec_in_place` [`arm`]s the process and compares `getppid()`
/// with `parent`.
///
/// # Errors
///
/// `before_exec_in_place` returns the error of [`arm`], or `ESRCH` when
/// `arm` succeeded and `getppid()` differs from `parent`.
fn before_exec_in_place(parent: u32, setup: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    let ready = arm(setup);
    // SAFETY: getppid takes no pointers and returns the current parent identity.
    if unsafe { libc::getppid() }.cast_unsigned() == parent {
        return ready;
    }
    ready.and(Err(io::Error::from_raw_os_error(libc::ESRCH)))
}

/// `before_exec_forked` requests the parent-death signal and then reads
/// the child's parent PID through `parent` twice: ahead of `setup` and
/// behind it. A nonzero PID other than `armed_by`, the process that armed
/// and spawned the command, ends the child with [`ORPHANED`] at either
/// read: at the first with none of `setup`'s calls made, at the second
/// whether `setup` succeeded or failed.
/// A PID of 0 is a parent outside the child's PID namespace: the child
/// reports the error of `arm`, or `ESRCH` when `arm` succeeded. The case
/// `a_forked_child_that_reads_parent_0_reports_esrch_to_its_spawner`
/// drives this comparison with a PID of 0. When `arm` failed under
/// `armed_by`, the child writes the error number to `report`, the write
/// end of the spawner's status pipe, and exits with [`HOOK_FAILED`], as
/// it does for the report of a PID of 0. Otherwise
/// `before_exec_forked` returns and the child goes on to its `exec`.
///
/// The child inherits the status pipe's read end at `fork`.
///
/// # Safety
///
/// The caller is a forked child ahead of its `exec`, and `report` names
/// the write end of its spawner's status pipe. `parent` and `setup` make
/// only async-signal-safe calls.
unsafe fn before_exec_forked(
    armed_by: u32,
    report: libc::c_int,
    parent: fn() -> libc::pid_t,
    setup: impl FnOnce() -> io::Result<()>,
) {
    let ready = arm(|| match parent_read(parent(), armed_by) {
        Parent::Spawner => setup(),
        Parent::Outside => setup().and(Err(io::Error::from_raw_os_error(libc::ESRCH))),
        // SAFETY: as at the exit below. The request for the signal
        // stands, and the child's parent is already an adopter, so
        // the child makes none of `setup`'s calls.
        Parent::Adopter => unsafe { libc::_exit(ORPHANED) },
    });
    let ready = match parent_read(parent(), armed_by) {
        Parent::Spawner => ready,
        Parent::Outside => ready.and(Err(io::Error::from_raw_os_error(libc::ESRCH))),
        // SAFETY: the calling process is a forked child of the process
        // that armed the command, and its parent PID differs from
        // `armed_by`. `_exit` terminates the child directly in the
        // kernel, bypassing the parent image's destructors and exit
        // handlers, and closes the child's descriptors.
        Parent::Adopter => unsafe { libc::_exit(ORPHANED) },
    };
    let Err(error) = ready else {
        return;
    };
    let code = error
        .raw_os_error()
        .filter(|code| *code > 0)
        .unwrap_or(libc::EINVAL)
        .to_ne_bytes();
    // SAFETY: `write` reads the bytes of `code`, which outlives the call,
    // and `_exit` terminates this forked child directly in the kernel,
    // bypassing the parent image's destructors and exit handlers.
    unsafe {
        libc::write(report, code.as_ptr().cast(), code.len());
        libc::_exit(HOOK_FAILED)
    }
}

/// Checks that the descriptor lies on the unified cgroup filesystem.
pub(crate) fn cgroup_v2(file: &File) -> io::Result<bool> {
    let mut status = MaybeUninit::<libc::statfs>::zeroed();
    // SAFETY: status is writable and the descriptor stays borrowed during fstatfs.
    result(|| unsafe { libc::fstatfs(file.as_raw_fd(), status.as_mut_ptr()) })?;
    // SAFETY: fstatfs filled status.
    Ok(unsafe { status.assume_init() }.f_type == libc::CGROUP2_SUPER_MAGIC)
}

/// Makes FIFO `name` in `dir`. Tests make FIFOs in-process, since a child
/// process would hold the test's descriptors, and with them its locks,
/// from its fork until its exec.
#[cfg(test)]
pub(crate) fn mkfifo(dir: &File, name: &CStr) -> io::Result<()> {
    // SAFETY: `name` outlives the call.
    result(|| unsafe { libc::mkfifoat(dir.as_raw_fd(), name.as_ptr(), 0o600) })
}

/// Gives the calling thread its own working directory and umask, and sets
/// the umask to `mask`, so a test changes neither for other threads.
#[cfg(test)]
pub(crate) fn private_fs(mask: libc::mode_t) -> io::Result<()> {
    // SAFETY: `unshare` takes a flag and touches no memory of ours.
    result(|| unsafe { libc::unshare(libc::CLONE_FS) })?;
    // SAFETY: `umask` takes a mode and cannot fail.
    unsafe { libc::umask(mask) };
    Ok(())
}

#[cfg(test)]
pub(crate) fn interrupt(signal: i32) -> io::Result<()> {
    // SAFETY: raise sends the integer signal to the calling thread.
    result(|| unsafe { libc::raise(signal) })
}

/// The calling thread's kernel thread ID, for [`interrupt_thread`].
#[cfg(test)]
pub(crate) fn this_thread() -> libc::pid_t {
    // SAFETY: `gettid` takes no arguments and cannot fail.
    unsafe { libc::gettid() }
}

/// Sends `signal` to the thread of this process whose kernel thread ID is
/// `thread`, as [`this_thread`] returned it. `tgkill` returns `ESRCH` when
/// `thread` names no thread of this process. If another thread in this
/// process acquires the ID, `tgkill` targets that thread.
#[cfg(test)]
pub(crate) fn interrupt_thread(thread: libc::pid_t, signal: i32) -> io::Result<()> {
    // SAFETY: `tgkill` takes integers and touches no memory of ours.
    result(|| unsafe {
        let words = [libc::getpid(), thread, signal].map(Word::from);
        let sent = raw(libc::SYS_tgkill, [words[0], words[1], words[2], 0, 0, 0]);
        i32::try_from(sent).unwrap_or(-1)
    })
}

pub(crate) const CRASH_SIGNALS: &[u64] = &[
    libc::SIGILL as u64,
    libc::SIGTRAP as u64,
    libc::SIGABRT as u64,
    libc::SIGBUS as u64,
    libc::SIGFPE as u64,
    libc::SIGSEGV as u64,
    libc::SIGSYS as u64,
];

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn terminating_an_exited_child_keeps_its_identity_reserved_until_reap() {
        let _processes = crate::store::fixture::processes();
        let mut child = std::process::Command::new("/bin/true").spawn().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !super::exited(child.id()).unwrap() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(!super::terminate_child(&mut child).unwrap());
        assert!(super::exited(child.id()).unwrap());
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn zero_fragment_size_refuses_the_filesystem_space_query() {
        assert!(super::available_space(4, 3, 0).is_err());
        let (bytes, inodes, fragment) = super::available_space(4, 3, 4096).unwrap();
        assert_eq!((bytes, inodes, fragment.get()), (16384, 3, 4096));
    }

    use std::io;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    use kept_threads::child::{self, ExactChild, Launch, Outcome};

    use crate::store::fixture::processes;

    const ABOVE_EVERY_PID: u32 = u32::MAX;
    const CHILD_DEADLINE: Duration = Duration::from_secs(60);
    /// The longest the watch thread of the held-pipe case waits for the
    /// spawn's return.
    const RETURN_BOUND: Duration = Duration::from_secs(10);

    fn quiet(program: &str) -> Command {
        let mut command = Command::new(program);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    fn exits_7() -> super::Passed {
        let mut command = quiet("/bin/sh");
        command.args(["-c", "exit 7"]);
        hooked(command)
    }

    fn missing() -> super::Passed {
        hooked(quiet("/nonexistent/program"))
    }

    pub(crate) fn hooked(command: Command) -> super::Passed {
        super::Passed {
            command,
            files: Vec::new(),
        }
    }

    fn ended(mut child: Child) -> std::process::Output {
        let deadline = Instant::now() + CHILD_DEADLINE;
        while child.try_wait().expect("the child is polled").is_none() {
            if Instant::now() >= deadline {
                let (killed, reaped) = (child.kill(), child.wait());
                panic!(
                    "child {} outlived its deadline: kill {killed:?}, reap {reaped:?}",
                    child.id()
                );
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        child
            .wait_with_output()
            .expect("the child's output is read")
    }

    fn code(spawned: Result<Child, super::Unstarted>) -> Option<i32> {
        let child = spawned.expect("the hook returns no error to its parent");
        ended(child).status.code()
    }

    #[test]
    fn gate_installs_the_cpu_soft_and_hard_limits() {
        let _processes = processes();
        let case = crate::store::fixture::Case::new();
        let mut command = quiet("/bin/sh");
        command
            .args(["-c", "ulimit -t; ulimit -H -t"])
            .stdout(Stdio::piped());
        let child = super::spawn_gate(hooked(command), &case.root, 1 << 20, 5).unwrap();
        let output = ended(child);
        assert!(output.status.success());
        assert_eq!(output.stdout, b"5\n6\n");
    }

    #[test]
    fn each_spawn_form_runs_its_program_under_its_living_parent() {
        let _processes = processes();
        let root = Path::new("/");
        let codes = [
            code(super::spawn_contained(
                exits_7(),
                root,
                super::Reported::Reaped,
            )),
            code(super::spawn_leader(exits_7(), None)),
            code(super::spawn_hardware(exits_7(), root)),
            code(super::spawn_gate(exits_7(), root, 1 << 20, 5)),
        ];
        assert_eq!(codes, [Some(7); 4]);
    }

    #[test]
    fn an_interrupted_gate_spawn_runs_again() {
        use crate::step::{self, Outcome, Script, Step};
        let _processes = processes();
        step::install(Some(Script {
            nth: Some((Step::Spawn, 0, Outcome::Errno(libc::EINTR))),
            ..Script::default()
        }));
        let spawned = super::spawn_gate(exits_7(), Path::new("/"), 1 << 20, 5);
        let reached = step::install(None).unwrap().reached;
        assert_eq!(code(spawned), Some(7));
        assert_eq!(reached, [Step::Spawn, Step::Spawn]);
    }

    #[test]
    fn the_gate_runs_its_program_in_place_under_its_living_parent() {
        const ID: &str = "sys::tests::the_gate_runs_its_program_in_place_under_its_living_parent";
        let _processes = processes();
        assert_eq!(std::thread::current().name(), Some(ID));
        if crate::store::fixture::is_child_alone(ID) {
            child::report(&child::entered(ID));
            parent_death_kills();
            let mut program = super::Passed::new("/bin/sh");
            program.args(["-c", "echo gate $$; exit 7"]);
            panic!("{}", super::exec_gated(program));
        }
        let gate = ExactChild::spawn(ID, &[]).unwrap();
        let (entered, ran) = (child::entered(ID), format!("gate {}", gate.id()));
        let outcome = gate.finish(Instant::now() + CHILD_DEADLINE);
        assert!(
            matches!(
                &outcome,
                Outcome::Failed { status, stdout, .. }
                    if status.code() == Some(7)
                        && stdout.iter().any(|line| line.contains(&entered))
                        && stdout.contains(&ran)
            ),
            "{outcome:?}"
        );
    }

    #[test]
    fn a_contained_child_that_reads_another_parent_exits_before_its_exec() {
        let _processes = processes();
        let spawned = super::start_contained(
            exits_7(),
            None,
            Some(0o077),
            super::Start::Spawn {
                armed_by: ABOVE_EVERY_PID,
                reported: super::Reported::Reaped,
            },
        );
        assert_eq!(code(spawned), Some(127));
    }

    #[test]
    fn a_led_child_that_reads_another_parent_exits_before_its_exec() {
        let _processes = processes();
        let spawned = super::spawn_leader_armed_by(exits_7(), None, ABOVE_EVERY_PID);
        assert_eq!(code(spawned), Some(127));
    }

    #[test]
    fn a_gated_child_that_reads_another_parent_exits_before_its_exec() {
        let _processes = processes();
        let root = Path::new("/");
        let spawned = super::spawn_gate_armed_by(exits_7(), root, 1 << 20, 5, ABOVE_EVERY_PID);
        assert_eq!(code(spawned), Some(127));
    }

    #[test]
    fn a_command_run_in_place_returns_esrch_to_a_caller_that_reads_another_parent() {
        const ID: &str = "sys::tests::a_command_run_in_place_returns_esrch_to_a_caller_that_reads_another_parent";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let refused = super::start_contained(
            super::Passed::new("/bin/true"),
            None,
            Some(0o077),
            super::Start::InPlace {
                parent: ABOVE_EVERY_PID,
            },
        )
        .unwrap_err()
        .error;
        assert_eq!(refused.raw_os_error(), Some(libc::ESRCH));
    }

    #[test]
    fn a_failed_setup_comes_ahead_of_esrch_in_the_arming_process() {
        const ID: &str = "sys::tests::a_failed_setup_comes_ahead_of_esrch_in_the_arming_process";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let mut entered = false;
        let failed = super::before_exec_in_place(ABOVE_EVERY_PID, || {
            entered = true;
            Err(io::Error::from_raw_os_error(libc::EPERM))
        })
        .unwrap_err();
        assert!(entered);
        assert_eq!(failed.raw_os_error(), Some(libc::EPERM));
    }

    /// A seccomp filter on this thread answers system call `call` with
    /// `verdict` and allows every other call.
    fn answers(call: libc::c_long, verdict: u32) {
        let statement = |code: u32, jt: u8, k: u32| libc::sock_filter {
            code: u16::try_from(code).unwrap(),
            jt,
            jf: 0,
            k,
        };
        let call = u32::try_from(call).unwrap();
        let filter = [
            statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0),
            statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 1, call),
            statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW),
            statement(libc::BPF_RET, 0, verdict),
        ];
        install(filter);
    }

    /// The descriptor checks use these flags to open `/proc`.
    const PROC_ROOT_FLAGS: libc::c_int =
        libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

    /// A seccomp filter on this thread fails each `openat` whose flags are
    /// [`PROC_ROOT_FLAGS`] with `EACCES` and allows every other call. The
    /// flags are the low word of the call's third argument, at offset 32
    /// of the filter's data on a little-endian target.
    pub(crate) fn proc_root_open_is_refused() {
        let statement = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
            code: u16::try_from(code).unwrap(),
            jt,
            jf,
            k,
        };
        let (load, equal) = (
            libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
        );
        let refused = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EACCES).unwrap();
        let filter = [
            statement(load, 0, 0, 0),
            statement(equal, 0, 3, u32::try_from(libc::SYS_openat).unwrap()),
            statement(load, 0, 0, 32),
            statement(equal, 0, 1, u32::try_from(PROC_ROOT_FLAGS).unwrap()),
            statement(libc::BPF_RET, 0, 0, refused),
            statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
        ];
        install(filter);
    }

    /// A seccomp filter on this thread fails each `getdents64` of
    /// descriptor `number` with `ENOENT` and allows every other call. The
    /// number is the low word of the call's first argument, at offset 16
    /// of the filter's data on a little-endian target.
    pub(crate) fn listing_is_refused_as_absent(number: libc::c_int) {
        let statement = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
            code: u16::try_from(code).unwrap(),
            jt,
            jf,
            k,
        };
        let (load, equal) = (
            libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
        );
        let refused = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::ENOENT).unwrap();
        let filter = [
            statement(load, 0, 0, 0),
            statement(equal, 0, 3, u32::try_from(libc::SYS_getdents64).unwrap()),
            statement(load, 0, 0, 16),
            statement(equal, 0, 1, u32::try_from(number).unwrap()),
            statement(libc::BPF_RET, 0, 0, refused),
            statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
        ];
        install(filter);
    }

    fn install<const N: usize>(mut filter: [libc::sock_filter; N]) {
        assert_eq!(
            installed(&mut filter, 0),
            0,
            "{}",
            io::Error::last_os_error()
        );
    }

    /// Installs `filter` on this thread with `flags` and returns the
    /// result of `seccomp`.
    fn installed(filter: &mut [libc::sock_filter], flags: libc::c_long) -> libc::c_long {
        let program = libc::sock_fprog {
            len: u16::try_from(filter.len()).unwrap(),
            filter: filter.as_mut_ptr(),
        };
        let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
        // SAFETY: `PR_SET_NO_NEW_PRIVS` takes its arguments by value.
        let unprivileged =
            unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };
        assert_eq!(unprivileged, 0, "{}", io::Error::last_os_error());
        let mode: libc::c_long = libc::SECCOMP_SET_MODE_FILTER.into();
        // SAFETY: `seccomp` reads `program` and the statements of `filter`,
        // which both live through the call.
        unsafe {
            let program = (&raw const program) as usize as super::Word;
            super::raw(libc::SYS_seccomp, [mode, flags, program, 0, 0, 0])
        }
    }

    /// A seccomp filter on this thread reports each system call `call` to
    /// a listener. A thread started ahead of the filter gives each
    /// report's data to `act` and then has the kernel run the call.
    pub(crate) fn reported(
        call: libc::c_long,
        mut act: impl FnMut(&libc::seccomp_data) + Send + 'static,
    ) {
        answered(call, move |data| {
            act(data);
            None
        });
    }

    /// As in [`reported`], the listener passes each report's data to a
    /// callback, `answer`. A value that `answer` returns is the call's
    /// result in the kernel's place, and `None` has the kernel run the
    /// call.
    pub(crate) fn answered(
        call: libc::c_long,
        answer: impl FnMut(&libc::seccomp_data) -> Option<i64> + Send + 'static,
    ) {
        answered_each(&[call], answer);
    }

    /// The system calls through which the C library's `poll` enters the
    /// kernel: `ppoll`, and on x86-64 `poll` as well. A filter that answers
    /// [`super::PollSet::poll`] names each of them.
    #[cfg(target_arch = "x86_64")]
    pub(crate) const POLLS: &[libc::c_long] = &[libc::SYS_ppoll, libc::SYS_poll];
    #[cfg(not(target_arch = "x86_64"))]
    pub(crate) const POLLS: &[libc::c_long] = &[libc::SYS_ppoll];

    /// The kernel admits one listener among a thread's filters, so one
    /// filter reports every system call of `calls` to `answer`. The
    /// listener serves until the filter's last task exits. `calls` leaves
    /// out `futex`, by which the caller hands the listener over. Returns
    /// the listener's descriptor number.
    pub(crate) fn answered_each(
        calls: &[libc::c_long],
        mut answer: impl FnMut(&libc::seccomp_data) -> Option<i64> + Send + 'static,
    ) -> libc::c_int {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let (given, taken) = std::sync::mpsc::channel::<OwnedFd>();
        // The C library's `fork` holds the allocator's locks through its
        // `clone`. The listener's own allocations end ahead of this
        // barrier, so it can answer that call where `answer` allocates
        // nothing.
        let serving = std::sync::Arc::new(std::sync::Barrier::new(2));
        let served = std::sync::Arc::clone(&serving);
        std::thread::spawn(move || {
            let Ok(listener) = taken.recv() else {
                return;
            };
            serving.wait();
            loop {
                // On Linux 6.1 a receive waits on once no task holds the
                // filter. The poll reports that end on every kernel.
                let mut ready = libc::pollfd {
                    fd: listener.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: `ready` is writable storage for one `pollfd`.
                let polled = unsafe { libc::poll(&raw mut ready, 1, -1) };
                if polled < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                if ready.revents & libc::POLLIN == 0 {
                    return;
                }
                // SAFETY: every field of `seccomp_notif` admits an
                // all-zero bit pattern.
                let mut notice: libc::seccomp_notif = unsafe { std::mem::zeroed() };
                let receive = libc::SECCOMP_IOCTL_NOTIF_RECV;
                // SAFETY: `notice` is writable storage for one
                // `seccomp_notif`.
                if unsafe { libc::ioctl(listener.as_raw_fd(), receive, &raw mut notice) } != 0 {
                    continue;
                }
                let value = answer(&notice.data);
                let mut response = libc::seccomp_notif_resp {
                    id: notice.id,
                    val: value.unwrap_or(0),
                    error: 0,
                    flags: match value {
                        Some(_) => 0,
                        None => libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE as u32,
                    },
                };
                let send = libc::SECCOMP_IOCTL_NOTIF_SEND;
                // The send fails where a kill ended the reported call first.
                // SAFETY: `response` lives through the call, which reads it.
                unsafe { libc::ioctl(listener.as_raw_fd(), send, &raw mut response) };
            }
        });
        let statement = |code: u32, jt: u8, k: u32| libc::sock_filter {
            code: u16::try_from(code).unwrap(),
            jt,
            jf: 0,
            k,
        };
        let mut filter = vec![statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0)];
        for (at, call) in calls.iter().enumerate() {
            filter.push(statement(
                libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
                u8::try_from(calls.len() - at).unwrap(),
                u32::try_from(*call).unwrap(),
            ));
        }
        filter.push(statement(libc::BPF_RET, 0, libc::SECCOMP_RET_ALLOW));
        filter.push(statement(libc::BPF_RET, 0, libc::SECCOMP_RET_USER_NOTIF));
        let flags = libc::c_long::try_from(libc::SECCOMP_FILTER_FLAG_NEW_LISTENER).unwrap();
        let listener = libc::c_int::try_from(installed(&mut filter, flags)).unwrap_or(-1);
        assert!(
            listener > libc::STDERR_FILENO,
            "premise: the installation returns a listener: {}",
            io::Error::last_os_error()
        );
        // SAFETY: `seccomp` returned `listener`, a new descriptor that
        // this value alone owns.
        let listener = unsafe { OwnedFd::from_raw_fd(listener) };
        let number = listener.as_raw_fd();
        given.send(listener).expect("premise: the thread waits");
        served.wait();
        number
    }

    fn enters(id: &str) -> bool {
        crate::store::fixture::enters_alone(id, CHILD_DEADLINE)
    }

    fn terminated(child: u32) -> io::Result<()> {
        super::exited(child)?;
        // SAFETY: `kill` takes its arguments by value.
        super::result(|| unsafe { libc::kill(child.cast_signed(), libc::SIGTERM) })
    }

    fn zero_closed() -> bool {
        // SAFETY: `F_GETFD` takes the number by value.
        unsafe { libc::fcntl(0, libc::F_GETFD) < 0 }
    }

    fn close_zero() -> libc::c_int {
        // SAFETY: the case runs alone in its process and is the one user
        // of descriptor 0 there.
        unsafe { libc::close(0) }
    }

    /// The peak resident set size of this process, in KiB.
    pub(crate) fn peak_resident() -> i64 {
        // SAFETY: `rusage` is plain integers, for which all zeros is valid.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: `usage` is writable storage for one `rusage`.
        let code = unsafe { libc::getrusage(libc::RUSAGE_SELF, &raw mut usage) };
        assert_eq!(code, 0, "premise: the process reads its resource usage");
        usage.ru_maxrss
    }

    /// Each subsequent `pidfd_open` on this thread returns 0 because the
    /// filter's error action carries error number 0.
    fn pidfd_open_returns_zero() {
        answers(libc::SYS_pidfd_open, libc::SECCOMP_RET_ERRNO);
    }

    #[test]
    fn an_open_answered_with_zero_is_refused_and_leaves_descriptor_zero_open() {
        use std::os::unix::fs::MetadataExt;
        const ID: &str =
            "sys::tests::an_open_answered_with_zero_is_refused_and_leaves_descriptor_zero_open";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let zero = || std::fs::metadata("/proc/self/fd/0").map(|file| (file.dev(), file.ino()));
        let before = zero().expect("premise: descriptor 0 is open");
        answers(libc::SYS_openat2, libc::SECCOMP_RET_ERRNO);
        let refused = super::open_dir_nofollow(c"/").map(std::mem::forget);
        let after = zero().ok();
        let refused = refused.expect_err("an `openat2` that returns 0 is owned");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        assert_eq!(
            after,
            Some(before),
            "the refused open closed or replaced descriptor 0"
        );
    }

    #[test]
    fn an_open_owns_the_descriptor_zero_that_the_kernel_opens() {
        use std::os::fd::AsRawFd;
        const ID: &str = "sys::tests::an_open_owns_the_descriptor_zero_that_the_kernel_opens";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let closed = zero_closed;
        let shut = close_zero();
        assert!(shut == 0 && closed(), "premise: descriptor 0 is closed");
        let opened = super::open_dir_nofollow(c"/");
        let number = opened.as_ref().map(|file| file.as_raw_fd()).ok();
        drop(opened);
        assert_eq!(
            (number, closed()),
            (Some(0), true),
            "the number the open owned, and descriptor 0 closed by its drop"
        );
        let above = std::fs::File::open("/").expect("premise: the root opens");
        let above = super::above_stdio(above).expect("premise: the root moves above 2");
        assert!(closed(), "premise: descriptor 0 is closed");
        let opened = super::open_parent(&above);
        let number = opened.as_ref().map(|file| file.as_raw_fd()).ok();
        drop(opened);
        assert_eq!(
            (number, closed()),
            (Some(0), true),
            "the number the parent's open owned, and descriptor 0 closed by its drop"
        );
        let opened = super::Signals::open();
        let number = opened.as_ref().map(|signals| signals.file.as_raw_fd()).ok();
        drop(opened);
        assert_eq!(
            (number, closed()),
            (Some(0), true),
            "the number the signal descriptor owned, and descriptor 0 closed by its drop"
        );
    }

    /// Runs `open` on a thread with descriptor 0 initially open. The
    /// listener closes descriptor 0 before the kernel executes each
    /// `call`. Returns the descriptor number and whether dropping
    /// `open`'s result closed descriptor 0.
    fn zero_closing_at(
        call: libc::c_long,
        open: impl FnOnce() -> io::Result<libc::c_int>,
    ) -> (Option<libc::c_int>, bool) {
        assert!(!zero_closed(), "premise: descriptor 0 is open");
        reported(call, |_| {
            // SAFETY: the case runs alone in its process and is the one
            // user of descriptor 0 there.
            unsafe { libc::close(0) };
        });
        let number = open().ok();
        (number, zero_closed())
    }

    #[test]
    fn an_open_refuses_a_zero_behind_a_descriptor_zero_that_closes_during_the_call() {
        use std::os::fd::AsRawFd;
        const ID: &str = "sys::tests::\
            an_open_refuses_a_zero_behind_a_descriptor_zero_that_closes_during_the_call";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let owned = zero_closing_at(libc::SYS_openat2, || {
            super::open_dir_nofollow(c"/").map(|file| file.as_raw_fd())
        });
        assert_eq!(
            owned,
            (None, false),
            "the number owned, and whether descriptor 0 reads closed behind the refusal"
        );
    }

    #[test]
    fn a_parent_s_open_refuses_a_zero_behind_a_descriptor_zero_that_closes_during_the_call() {
        use std::os::fd::AsRawFd;
        const ID: &str = "sys::tests::\
            a_parent_s_open_refuses_a_zero_behind_a_descriptor_zero_that_closes_during_the_call";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let below = super::open_dir_nofollow(c"/").expect("premise: the root opens");
        let owned = zero_closing_at(libc::SYS_openat, || {
            super::open_parent(&below).map(|file| file.as_raw_fd())
        });
        assert_eq!(
            owned,
            (None, false),
            "the number owned, and whether descriptor 0 reads closed behind the refusal"
        );
    }

    #[test]
    fn a_signal_descriptor_refuses_a_zero_behind_a_descriptor_zero_that_closes_during_the_call() {
        use std::os::fd::AsRawFd;
        const ID: &str = "sys::tests::\
            a_signal_descriptor_refuses_a_zero_behind_a_descriptor_zero_that_closes_during_the_call";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let owned = zero_closing_at(libc::SYS_signalfd4, || {
            super::Signals::open().map(|signals| signals.file.as_raw_fd())
        });
        assert_eq!(
            owned,
            (None, false),
            "the number owned, and whether descriptor 0 reads closed behind the refusal"
        );
    }

    #[test]
    fn a_marker_inherited_by_a_run_of_other_arguments_runs_no_body_that_closes_descriptor_zero() {
        const CASE: &str = "sys::tests::an_open_owns_the_descriptor_zero_that_the_kernel_opens";
        let _processes = processes();
        let exe = std::env::current_exe().expect("the test executable has a path");
        let output = Command::new(exe)
            .args([CASE, "--test-threads=1", "--nocapture"])
            .env("EXACT_CHILD", CASE)
            .stdin(Stdio::null())
            .output()
            .expect("premise: the test executable starts");
        let refused = String::from_utf8_lossy(&output.stderr).contains(&format!(
            "the marker names {CASE} in a process that runs other cases"
        ));
        assert!(
            !output.status.success() && refused,
            "the case's body ran in the process that inherited its marker: {output:?}"
        );
    }

    #[test]
    fn a_marker_inherited_by_a_run_of_other_arguments_runs_no_gate_and_no_orphan_body() {
        let _processes = processes();
        let exe = std::env::current_exe().expect("the test executable has a path");
        for case in [
            "sys::tests::the_gate_runs_its_program_in_place_under_its_living_parent",
            "sys::tests::an_orphan_whose_setup_fails_exits_and_a_living_parent_reads_the_error",
        ] {
            let output = Command::new(&exe)
                .args([case, "--test-threads=1", "--nocapture"])
                .env("EXACT_CHILD", case)
                .stdin(Stdio::null())
                .output()
                .expect("premise: the test executable starts");
            let refused = String::from_utf8_lossy(&output.stderr).contains(&format!(
                "the marker names {case} in a process that runs other cases"
            ));
            assert!(
                !output.status.success() && refused,
                "the case's body ran in the process that inherited its marker: {output:?}"
            );
        }
    }

    #[test]
    fn a_number_that_names_no_descriptor_is_refused_ahead_of_its_adoption() {
        use std::os::fd::AsRawFd;
        const ID: &str =
            "sys::tests::a_number_that_names_no_descriptor_is_refused_ahead_of_its_adoption";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let held = std::fs::File::open("/dev/null").expect("premise: a file opens");
        // SAFETY: `F_DUPFD_CLOEXEC` takes the descriptor and the least
        // number by value.
        let dead = unsafe { libc::fcntl(held.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 1000) };
        assert!(
            dead >= 1000,
            "premise: the file is duplicated at a high number"
        );
        // SAFETY: `dead` is the descriptor the duplication just returned,
        // which this case alone holds.
        let shut = unsafe { libc::close(dead) };
        assert_eq!(shut, 0, "premise: the duplicate closes");
        // SAFETY: The test closed `dead` before calling `owned`, and it
        // forgets a value that adopts the number.
        let refused = match unsafe { super::owned(libc::c_long::from(dead), false) } {
            Ok(adopted) => {
                std::mem::forget(adopted);
                panic!("the number {dead}, which names no descriptor, is adopted");
            }
            Err(refused) => refused,
        };
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        let told = format!("returned {dead}, which names no open descriptor");
        assert!(refused.to_string().contains(&told), "{refused}");
    }

    /// A process descriptor opens for a running child and reads it as
    /// unended. Where a filter answers `pidfd_open` with 0, the number of
    /// the process's standard input, the open fails with `InvalidData` and
    /// descriptor 0 stays the open file it was.
    #[test]
    fn a_process_descriptor_is_owned_only_once_it_names_the_child() {
        use std::os::unix::fs::MetadataExt;
        const ID: &str = "sys::tests::a_process_descriptor_is_owned_only_once_it_names_the_child";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let zero = || std::fs::metadata("/proc/self/fd/0").map(|file| (file.dev(), file.ino()));
        let before = zero().expect("premise: descriptor 0 is open");
        let mut held = quiet("/bin/sleep").arg("60").spawn().unwrap();
        let proc =
            kept_threads::descriptor::check_proc().expect("premise: `/proc` numbers the case");
        let process = super::Process::open(&proc, &held).expect("the kernel's own answer is owned");
        assert!(process.reap().unwrap().is_none(), "the child runs");
        pidfd_open_returns_zero();
        let refused = super::Process::open(&proc, &held).map(drop);
        let after = zero().ok();
        held.kill().unwrap();
        held.wait().unwrap();
        let refused = refused.expect_err("a `pidfd_open` that returns 0 is owned");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        assert_eq!(
            after,
            Some(before),
            "the refused open closed or replaced descriptor 0"
        );
    }

    /// During panic unwinding, `Held::drop` attempts to terminate and reap
    /// the child. The second field bounds the drop's polls.
    struct Held(Child, Duration);

    impl Drop for Held {
        fn drop(&mut self) {
            let begun = Instant::now();
            let mut killed = None;
            let left = loop {
                match self.0.try_wait() {
                    Ok(None) => {
                        killed.get_or_insert_with(|| self.0.kill());
                        if begun.elapsed() >= self.1 {
                            break Ok(None);
                        }
                        std::thread::yield_now();
                    }
                    left => break left,
                }
            };
            if matches!(left, Ok(None)) && !std::thread::panicking() {
                panic!("child {} outlived its kill: {killed:?}", self.0.id());
            }
        }
    }

    /// While the child runs, `reap` returns `Ok(None)`. When `reap` returns
    /// `Ok(Some(status))`, it consumes the child's exit status, so
    /// `child.try_wait()` then fails with `ECHILD`. The 5-second deadline
    /// starts after `spawn` returns. Each poll checks the exit before the
    /// deadline, and on expiry the case kills and reaps the child and fails.
    #[test]
    fn a_process_descriptor_reaps_the_child_it_names() {
        let _processes = processes();
        let mut child = Held(quiet("/bin/true").spawn().unwrap(), Duration::from_secs(5));
        let begun = Instant::now();
        let proc =
            kept_threads::descriptor::check_proc().expect("premise: `/proc` numbers the case");
        let process = super::Process::open(&proc, &child.0)
            .unwrap_or_else(|refused| panic!("the descriptor answered {refused:?}"));
        let status = loop {
            match process.reap() {
                Ok(Some(status)) => break status,
                Ok(None) if begun.elapsed() < Duration::from_secs(5) => std::thread::yield_now(),
                unended => panic!("the descriptor answered {unended:?}"),
            }
        };
        assert!(status.success(), "{status:?}");
        let again = child.0.try_wait().map_err(|error| error.raw_os_error());
        assert_eq!(
            again,
            Err(Some(libc::ECHILD)),
            "the wait through the descriptor reaped the child"
        );
    }

    /// The filter refuses each guard's `kill` call, so its child runs past
    /// the guard's bound.
    #[test]
    fn a_guard_whose_child_outlives_its_kill_reports_the_child_at_its_bound() {
        const ID: &str =
            "sys::tests::a_guard_whose_child_outlives_its_kill_reports_the_child_at_its_bound";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        drop(Held(quiet("/bin/true").spawn().unwrap(), Duration::MAX));
        let bounds = [Duration::ZERO, Duration::from_millis(200)];
        let children = bounds.map(|_| quiet("/bin/sleep").arg("120").spawn().unwrap());
        answers(
            libc::SYS_kill,
            libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap(),
        );
        for (child, bound) in children.into_iter().zip(bounds) {
            let id = child.id();
            let pid = libc::pid_t::try_from(id).unwrap();
            let held = Held(child, bound);
            let begun = Instant::now();
            let report = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || drop(held)));
            let waited = begun.elapsed();
            if let Ok(ended) = super::exited(id) {
                if !ended {
                    let thread = libc::c_long::from(pid);
                    // SAFETY: `tgkill` takes a thread group, a thread and a
                    // signal by value. `exited` just read `id` as a running
                    // child of this process, so `pid` names it.
                    let sent = unsafe {
                        let kill = super::Word::from(libc::SIGKILL);
                        super::raw(libc::SYS_tgkill, [thread, thread, kill, 0, 0, 0])
                    };
                    assert_eq!(sent, 0, "{}", io::Error::last_os_error());
                }
                let begun = Instant::now();
                loop {
                    let mut status = 0;
                    // SAFETY: `status` is a writable integer that outlives
                    // the call.
                    let reaped = unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) };
                    if reaped == pid {
                        break;
                    }
                    assert_eq!(reaped, 0, "{}", io::Error::last_os_error());
                    assert!(
                        begun.elapsed() < Duration::from_secs(20),
                        "the killed child stays unreaped"
                    );
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            let report = report.expect_err("a guard dropped over a running child reports nothing");
            let report = report
                .downcast_ref::<String>()
                .expect("the guard's report is a formatted message");
            assert!(
                report.starts_with(&format!("child {id} outlived its kill: Some(Err("))
                    && report.contains("PermissionDenied"),
                "{report}"
            );
            assert!(
                waited >= bound && waited < Duration::from_secs(4),
                "the guard polled for {waited:?} against a bound of {bound:?}"
            );
        }
    }

    #[test]
    fn a_checked_root_opens_the_gate_where_a_second_open_of_proc_is_refused() {
        const ID: &str =
            "sys::tests::a_checked_root_opens_the_gate_where_a_second_open_of_proc_is_refused";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let mut gate = quiet("/bin/sleep")
            .arg("60")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let proc =
            kept_threads::descriptor::check_proc().expect("premise: `/proc` numbers the case");
        proc_root_open_is_refused();
        let again = kept_threads::descriptor::of_child(gate.id()).map(drop);
        let bound = Duration::from_secs(20);
        let opened =
            super::Process::open_or_reap(&proc, &mut gate, bound, Duration::from_millis(1));
        let running = opened.as_ref().map(|process| process.reap());
        gate.kill().unwrap();
        gate.wait().unwrap();
        let again = again.expect_err("premise: the filter refuses a second open of `/proc`");
        assert!(
            again
                .to_string()
                .starts_with("check `/proc`: open `/proc`: "),
            "{again}"
        );
        assert!(
            matches!(running, Ok(Ok(None))),
            "the gate opens beneath the checked root and runs: {running:?}"
        );
    }

    /// A gate whose process descriptor does not open is ended and reaped
    /// before the open's error returns: its standard input is closed and
    /// no child of this process stands at its PID.
    #[test]
    fn a_gate_whose_descriptor_is_refused_is_reaped() {
        const ID: &str = "sys::tests::a_gate_whose_descriptor_is_refused_is_reaped";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let mut gate = quiet("/bin/sleep")
            .arg("60")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = gate.id();
        assert!(!super::exited(pid).unwrap(), "premise: the gate runs");
        let proc =
            kept_threads::descriptor::check_proc().expect("premise: `/proc` numbers the case");
        pidfd_open_returns_zero();
        let bound = Duration::from_secs(20);
        let refused =
            super::Process::open_or_reap(&proc, &mut gate, bound, Duration::from_millis(1));
        let refused = refused.expect_err("a `pidfd_open` that returns 0 is owned");
        assert_eq!(
            refused.error.kind(),
            io::ErrorKind::InvalidData,
            "{refused:?}"
        );
        assert!(refused.reaped, "a killed gate is reported as unreaped");
        assert!(gate.stdin.is_none(), "the gate's standard input stays open");
        let waited = super::exited(pid).expect_err("the gate is still a child of this process");
        assert_eq!(waited.raw_os_error(), Some(libc::ECHILD), "{waited}");
    }

    /// The filter refuses the cleanup's `kill` call, so the gate keeps
    /// running.
    #[test]
    fn a_gate_that_outlives_its_kill_is_left_at_the_bound_and_reaped_later() {
        const ID: &str =
            "sys::tests::a_gate_that_outlives_its_kill_is_left_at_the_bound_and_reaped_later";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let mut gate = quiet("/bin/sleep")
            .arg("120")
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = gate.id();
        let proc =
            kept_threads::descriptor::check_proc().expect("premise: `/proc` numbers the case");
        pidfd_open_returns_zero();
        answers(
            libc::SYS_kill,
            libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).unwrap(),
        );
        let bound = Duration::from_millis(200);
        let begun = Instant::now();
        let refused =
            super::Process::open_or_reap(&proc, &mut gate, bound, Duration::from_millis(1));
        let waited = begun.elapsed();
        let refused = refused.expect_err("a `pidfd_open` that returns 0 is owned");
        assert_eq!(
            refused.error.kind(),
            io::ErrorKind::InvalidData,
            "{refused:?}"
        );
        assert!(!refused.reaped, "a gate that runs on is reported as reaped");
        assert!(
            waited >= bound && waited < Duration::from_secs(20),
            "the cleanup waited {waited:?} against a bound of {bound:?}"
        );
        assert!(gate.stdin.is_none(), "the gate's standard input stays open");
        assert!(!super::exited(pid).unwrap(), "premise: the gate runs on");

        let mut kept = vec![gate];
        super::reap_ended(&mut kept);
        assert_eq!(kept.len(), 1, "a running gate leaves the kept gates");
        let thread = libc::c_long::from(libc::pid_t::try_from(pid).unwrap());
        // SAFETY: `tgkill` takes a thread group, a thread and a signal by
        // value. The gate is unreaped, so `pid` names it.
        let sent = unsafe {
            let kill = super::Word::from(libc::SIGKILL);
            super::raw(libc::SYS_tgkill, [thread, thread, kill, 0, 0, 0])
        };
        assert_eq!(sent, 0, "{}", io::Error::last_os_error());
        let until = Instant::now() + Duration::from_secs(20);
        while !kept.is_empty() {
            assert!(Instant::now() < until, "the ended gate stays kept");
            std::thread::sleep(Duration::from_millis(1));
            super::reap_ended(&mut kept);
        }
        let waited = super::exited(pid).expect_err("the gate is still a child of this process");
        assert_eq!(waited.raw_os_error(), Some(libc::ECHILD), "{waited}");
    }

    /// `pass` preserves the moved descriptor's number in the selected child.
    /// The isolated child runs this case alone, so its next open takes each
    /// closed stream's number.
    #[test]
    fn a_descriptor_at_a_standard_stream_s_number_moves_above_them_and_passes_to_a_child() {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::MetadataExt;
        const ID: &str = "sys::tests::\
            a_descriptor_at_a_standard_stream_s_number_moves_above_them_and_passes_to_a_child";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let file = |file: &std::fs::File| {
            let status = file.metadata().unwrap();
            format!("{}:{}", status.dev(), status.ino())
        };
        for stream in [libc::STDERR_FILENO, libc::STDIN_FILENO] {
            // SAFETY: The isolated test child has finished using `stream`
            // for standard I/O.
            assert_eq!(unsafe { libc::close(stream) }, 0);
            let low = std::fs::File::open("/bin/true").unwrap();
            let premise = "premise: the open took the stream's number";
            assert_eq!(low.as_raw_fd(), stream, "{premise}");
            let opened = file(&low);
            let moved = super::above_stdio(low).unwrap();
            assert!(moved.as_raw_fd() > libc::STDERR_FILENO, "stream {stream}");
            assert_eq!(file(&moved), opened, "the moved descriptor's file");
            // SAFETY: F_GETFD takes integers and touches no memory.
            let low = unsafe { libc::fcntl(stream, libc::F_GETFD) };
            assert_eq!(low, -1, "stream {stream}: the low number stays open");
            let kept = super::above_stdio(moved).unwrap();
            let (number, moved) = (kept.as_raw_fd(), std::sync::Arc::new(kept));
            let held = || {
                let mut command = Command::new("stat");
                command
                    .args(["-L", "-c", "%d:%i"])
                    .arg(format!("/proc/self/fd/{number}"))
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());
                command
            };
            let mut passed = held();
            super::pass(&mut passed, std::sync::Arc::clone(&moved));
            let passed = passed.output().unwrap();
            assert!(passed.status.success(), "stream {stream}: {passed:?}");
            let inherited = String::from_utf8(passed.stdout).unwrap();
            assert_eq!(inherited.trim_end(), opened, "stream {stream}");
            let unpassed = held().output().unwrap();
            let unpassed = String::from_utf8(unpassed.stdout).unwrap();
            assert_ne!(unpassed.trim_end(), opened, "stream {stream}: unpassed");
            // SAFETY: F_GETFD takes integers and touches no memory.
            let flags = unsafe { libc::fcntl(number, libc::F_GETFD) };
            assert_eq!(flags, libc::FD_CLOEXEC, "this process's flag");
        }
    }

    #[test]
    fn a_duplication_answered_with_a_standard_stream_s_number_is_refused() {
        use std::os::fd::AsRawFd;
        const ID: &str =
            "sys::tests::a_duplication_answered_with_a_standard_stream_s_number_is_refused";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        // SAFETY: The isolated test child has finished using standard
        // input.
        assert_eq!(unsafe { libc::close(libc::STDIN_FILENO) }, 0);
        let low = std::fs::File::open("/bin/true").unwrap();
        let premise = "premise: the open took the stream's number";
        assert_eq!(low.as_raw_fd(), libc::STDIN_FILENO, "{premise}");
        answers(libc::SYS_fcntl, libc::SECCOMP_RET_ERRNO);
        let refused = super::above_stdio(low).map(std::mem::forget);
        let refused = refused.expect_err("a duplication that returns 0 is owned");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    }

    #[test]
    fn a_raw_open_succeeds_with_one_free_descriptor_number() {
        use std::os::fd::AsRawFd;
        const ID: &str = "sys::tests::a_raw_open_succeeds_with_one_free_descriptor_number";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        assert!(!zero_closed(), "premise: descriptor 0 is open");
        let free = std::fs::File::open("/dev/null")
            .expect("premise: a file opens")
            .as_raw_fd();
        super::restrict_descriptor_limit(u64::try_from(free).unwrap() + 1)
            .expect("premise: the soft descriptor limit lowers");
        let opened = super::open_dir_nofollow(c"/").map(|file| file.as_raw_fd());
        assert_eq!(
            opened.map_err(|error| error.raw_os_error()),
            Ok(free),
            "the open's result with one free number below the limit"
        );
    }

    #[test]
    fn a_raw_open_closes_no_descriptor() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};
        const ID: &str = "sys::tests::a_raw_open_closes_no_descriptor";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        assert!(!zero_closed(), "premise: descriptor 0 is open");
        let closes = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&closes);
        reported(libc::SYS_close, move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let opened = super::open_dir_nofollow(c"/").map(std::mem::forget);
        assert!(opened.is_ok(), "premise: the root opens: {opened:?}");
        assert_eq!(
            closes.load(Ordering::SeqCst),
            0,
            "a raw open closed a descriptor, which releases the process's record locks on \
             that descriptor's file"
        );
    }

    #[test]
    fn an_identity_answered_with_success_and_no_status_is_refused() {
        const ID: &str = "sys::tests::an_identity_answered_with_success_and_no_status_is_refused";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let root = super::open_dir_nofollow(c"/").expect("premise: the root opens");
        for call in [libc::SYS_fstat, libc::SYS_newfstatat] {
            answers(call, libc::SECCOMP_RET_ERRNO);
        }
        let refused = super::identity(&root, c"etc")
            .expect_err("a status that the call did not write is read as an identity");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    }

    #[test]
    fn a_listing_answered_with_more_bytes_than_its_buffer_is_refused() {
        const ID: &str =
            "sys::tests::a_listing_answered_with_more_bytes_than_its_buffer_is_refused";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let root = super::open_dir_nofollow(c"/").expect("premise: the root opens");
        answered(libc::SYS_getdents64, |_| Some(4097));
        let mut buffer = [0; 4096];
        let refused = super::entries(&root, &mut buffer)
            .expect_err("a count past the buffer's length is returned");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    }

    #[test]
    fn a_read_count_carries_lengths_through_the_largest_int_and_refuses_longer_ones() {
        let largest = usize::try_from(libc::c_int::MAX).unwrap();
        assert_eq!(super::read_count(4096).unwrap(), 4096);
        assert_eq!(
            super::read_count(largest).unwrap(),
            libc::c_long::from(libc::c_int::MAX)
        );
        for length in [largest + 1, 1 << 32] {
            assert!(super::read_count(length).is_err(), "{length}");
        }
    }

    #[test]
    fn a_listing_passes_its_buffer_s_length_as_its_count() {
        const ID: &str = "sys::tests::a_listing_passes_its_buffer_s_length_as_its_count";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let root = super::open_dir_nofollow(c"/").expect("premise: the root opens");
        let (given, taken) = std::sync::mpsc::channel();
        answered(libc::SYS_getdents64, move |data| {
            let _ = given.send(data.args[2]);
            Some(0)
        });
        let mut buffer = [0; 4096];
        let filled = super::entries(&root, &mut buffer).expect("the listener answers 0");
        assert_eq!(
            (filled, taken.try_recv()),
            (0, Ok(4096)),
            "the count word of a 4096-byte buffer"
        );
        for length in [8192_u64, 32768] {
            let mut buffer = vec![0; usize::try_from(length).unwrap()];
            let filled = super::entries(&root, &mut buffer).expect("the listener answers 0");
            assert_eq!(
                (filled, taken.try_recv()),
                (0, Ok(length)),
                "the count word of a {length}-byte buffer"
            );
        }
    }

    #[test]
    fn a_listing_whose_length_exceeds_the_largest_int_is_refused_ahead_of_its_write_and_call() {
        use crate::step::{self, Script};
        const ID: &str = "sys::tests::\
            a_listing_whose_length_exceeds_the_largest_int_is_refused_ahead_of_its_write_and_call";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let root = super::open_dir_nofollow(c"/").expect("premise: the root opens");
        let (given, taken) = std::sync::mpsc::channel();
        answered(libc::SYS_getdents64, move |data| {
            let _ = given.send(data.args[2]);
            Some(0)
        });
        let mut buffer = [0xA5_u8; 4096];
        let listed = super::entries(&root, &mut buffer).ok();
        let zeroed = buffer.iter().all(|byte| *byte == 0);
        assert_eq!(
            (listed, taken.try_recv(), zeroed),
            (Some(0), Ok(4096), true),
            "premise: an unscripted listing zeroes its buffer and reaches the listener"
        );
        buffer.fill(0xA5);
        step::install(Some(Script {
            overlong_listing: true,
            ..Script::default()
        }));
        let refused = super::entries(&root, &mut buffer);
        step::install(None);
        let refused = refused.expect_err("a length past the largest int is listed");
        assert_eq!(refused.kind(), io::ErrorKind::Other, "{refused}");
        assert_eq!(
            taken.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty),
            "the refused listing called `getdents64`"
        );
        assert!(
            buffer.iter().all(|byte| *byte == 0xA5),
            "the refused listing wrote its buffer"
        );
    }

    /// Sets this thread's `errno`, as an earlier failed call leaves it.
    fn stale(errno: libc::c_int) {
        // SAFETY: the location is this thread's own `errno`.
        unsafe { *libc::__errno_location() = errno };
    }

    #[test]
    fn an_open_reads_a_failed_probe_of_descriptor_zero_as_no_error_of_its_path() {
        const ID: &str =
            "sys::tests::an_open_reads_a_failed_probe_of_descriptor_zero_as_no_error_of_its_path";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let absent = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::ENOENT).unwrap();
        answers(libc::SYS_fcntl, absent);
        let refused = super::open_dir_nofollow(c"/")
            .map(drop)
            .expect_err("premise: the probe of descriptor 0 fails");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    }

    #[test]
    fn a_probe_of_descriptor_zero_answered_below_minus_one_reads_no_stale_errno() {
        const ID: &str =
            "sys::tests::a_probe_of_descriptor_zero_answered_below_minus_one_reads_no_stale_errno";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        assert!(!zero_closed(), "premise: descriptor 0 is open");
        let probe = u64::try_from(libc::F_GETFD).unwrap();
        answered(libc::SYS_fcntl, move |data| {
            (data.args[0] == 0 && data.args[1] == probe).then_some(-4096)
        });
        stale(libc::EBADF);
        let refused = super::open_dir_nofollow(c"/")
            .map(drop)
            .expect_err("an earlier call's EBADF reads descriptor 0 as closed");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    }

    #[test]
    fn a_listing_answered_below_minus_one_is_refused_with_no_read_of_errno() {
        const ID: &str =
            "sys::tests::a_listing_answered_below_minus_one_is_refused_with_no_read_of_errno";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let root = super::open_dir_nofollow(c"/").expect("premise: the root opens");
        answered(libc::SYS_getdents64, |_| Some(-4096));
        let mut buffer = [0; 4096];
        stale(libc::ENOENT);
        let refused = super::entries(&root, &mut buffer)
            .expect_err("premise: the listing is answered with -4096");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    }

    #[test]
    fn an_open_answered_below_minus_one_is_refused_with_no_read_of_errno() {
        const ID: &str =
            "sys::tests::an_open_answered_below_minus_one_is_refused_with_no_read_of_errno";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        answered(libc::SYS_openat2, |_| Some(-4096));
        stale(libc::ENOENT);
        let refused = super::open_dir_nofollow(c"/")
            .map(drop)
            .expect_err("premise: the open is answered with -4096");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    }

    #[test]
    fn a_listing_answered_with_bytes_that_are_no_records_is_refused() {
        const ID: &str = "sys::tests::a_listing_answered_with_bytes_that_are_no_records_is_refused";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let root = super::open_dir_nofollow(c"/").expect("premise: the root opens");
        answered(libc::SYS_getdents64, |_| Some(64));
        let mut buffer = [0; 4096];
        let refused = super::entries(&root, &mut buffer)
            .expect_err("a count of bytes that hold no record is returned");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    }

    #[test]
    fn a_listing_reply_that_writes_nothing_is_refused_on_a_buffer_an_earlier_call_filled() {
        const ID: &str = "sys::tests::\
            a_listing_reply_that_writes_nothing_is_refused_on_a_buffer_an_earlier_call_filled";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let root = super::open_dir_nofollow(c"/").expect("premise: the root opens");
        let mut buffer = [0; 4096];
        let first = super::entries(&root, &mut buffer).expect("premise: the root lists");
        assert!(first > 0, "premise: the first call fills records");
        let count = i64::try_from(first).unwrap();
        answered(libc::SYS_getdents64, move |_| Some(count));
        let refused = super::entries(&root, &mut buffer)
            .expect_err("the records of the earlier call are returned again");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    }

    #[test]
    fn a_limit_query_answered_with_no_status_keeps_an_os_code() {
        const ID: &str = "sys::tests::a_limit_query_answered_with_no_status_keeps_an_os_code";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        answered(libc::SYS_prlimit64, |_| Some(5));
        let failed = super::dispatch_limits(1, 1).expect_err("premise: the query fails");
        assert!(
            failed.raw_os_error().is_some() && failed.kind() != io::ErrorKind::InvalidInput,
            "a failed limit query reads as a refused budget: {failed:?}"
        );
    }

    #[test]
    fn a_limit_query_answered_with_success_and_no_limits_is_refused() {
        const ID: &str = "sys::tests::a_limit_query_answered_with_success_and_no_limits_is_refused";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        answered(libc::SYS_prlimit64, |_| Some(0));
        let code = |error: io::Error| error.raw_os_error();
        let read = (
            super::dispatch_limits(1, 1).map_err(code),
            super::cpu_limit().map_err(code),
            super::file_limit().map_err(code),
            super::controller_file_limit().map_err(code),
        );
        let unwritten = Err(Some(libc::EIO));
        assert_eq!(
            read,
            (Err(Some(libc::EIO)), unwritten, unwritten, unwritten),
            "a budget of one second and one byte, the hard CPU and file limits and the \
             controller's file limit, where each query returns 0 and writes no limit"
        );
    }

    #[test]
    fn a_limit_pair_is_refused_where_it_is_the_pair_the_query_s_storage_held() {
        let hard = |soft, hard| {
            let pair = libc::rlimit {
                rlim_cur: soft,
                rlim_max: hard,
            };
            super::overwritten(pair)
                .map(|pair| pair.rlim_max)
                .map_err(|error| error.raw_os_error())
        };
        let unlimited = libc::RLIM_INFINITY;
        assert_eq!(
            (
                hard(0, 0),
                hard(1, 2),
                hard(unlimited, unlimited),
                hard(11, 10),
                hard(super::UNWRITTEN.rlim_cur, super::UNWRITTEN.rlim_max),
            ),
            (Ok(0), Ok(2), Ok(unlimited), Ok(10), Err(Some(libc::EIO))),
            "the hard limit of a pair of zeros, of an ordered pair, of an unlimited pair, of a \
             soft limit one above the hard one, and of the pair a query's storage holds ahead \
             of the call"
        );
    }

    #[test]
    fn a_soft_limit_above_the_hard_one_is_refused_for_the_controller_s_file_size_alone() {
        const ID: &str = "sys::tests::\
            a_soft_limit_above_the_hard_one_is_refused_for_the_controller_s_file_size_alone";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let setters = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let set = std::sync::Arc::clone(&setters);
        answered(libc::SYS_prlimit64, move |data| {
            (data.args[2] != 0).then(|| {
                set.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                0
            })
        });
        crate::step::install(Some(crate::step::Script {
            limits: vec![
                (libc::RLIMIT_CPU as u64, (11, 10)),
                (libc::RLIMIT_FSIZE as u64, (33, 32)),
            ],
            ..crate::step::Script::default()
        }));
        let code = |error: io::Error| error.raw_os_error();
        let read = (
            super::dispatch_limits(1, 1).map_err(code),
            super::cpu_limit().map_err(code),
            super::file_limit().map_err(code),
            super::controller_file_limit().map_err(code),
            setters.load(std::sync::atomic::Ordering::SeqCst),
        );
        crate::step::install(None);
        assert_eq!(
            read,
            (Ok(()), Ok(10), Ok(32), Err(Some(libc::EIO)), 0),
            "a budget of one second and one byte, the hard CPU and file limits, the \
             controller's file limit and the count of calls that set a limit, where each \
             query's pair is replaced by a soft limit of 11 above a hard CPU limit of 10 and \
             a soft limit of 33 above a hard file limit of 32"
        );
    }

    /// `limits` returns the scripted soft and hard limits for a resource
    /// the script lists and the measured pair for any other resource. It
    /// checks the scripted pair as it checks a query's output: a scripted
    /// pair equal to `UNWRITTEN` fails with `EIO`.
    #[test]
    fn a_scripted_pair_replaces_both_limits_ahead_of_the_check_of_the_query_s_output() {
        let pair = |resource: u64| {
            let limit = super::limits(resource).map_err(|error| error.raw_os_error());
            limit.map(|limit| (limit.rlim_cur, limit.rlim_max))
        };
        let (cpu, files, open) = (
            libc::RLIMIT_CPU as u64,
            libc::RLIMIT_FSIZE as u64,
            libc::RLIMIT_NOFILE as u64,
        );
        let measured = (pair(files), pair(open));
        let (Ok((soft, hard)), Ok(unscripted)) = measured else {
            panic!("premise: the file size and descriptor limits are measured: {measured:?}");
        };
        assert!(
            soft != 5 && hard != 32,
            "premise: the measured file size limits differ from the scripted ones"
        );
        crate::step::install(Some(crate::step::Script {
            limits: vec![
                (files, (5, 32)),
                (cpu, (super::UNWRITTEN.rlim_cur, super::UNWRITTEN.rlim_max)),
            ],
            ..crate::step::Script::default()
        }));
        let read = (pair(files), pair(cpu), pair(open));
        crate::step::install(None);
        assert_eq!(
            read,
            (Ok((5, 32)), Err(Some(libc::EIO)), Ok(unscripted)),
            "the file size limits scripted as 5 and 32, the CPU limits scripted as the pair \
             a query's storage holds ahead of the call, and the descriptor limits the \
             script leaves out"
        );
    }

    #[test]
    fn a_wrapper_answered_below_minus_one_is_refused_with_no_read_of_errno() {
        const ID: &str =
            "sys::tests::a_wrapper_answered_below_minus_one_is_refused_with_no_read_of_errno";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let signals = super::Signals::open().expect("premise: the signal descriptor opens");
        let root = super::open_dir_nofollow(c"/").expect("premise: the root opens");
        let calls = [
            libc::SYS_fgetxattr,
            libc::SYS_fcntl,
            libc::SYS_rt_sigtimedwait,
            libc::SYS_wait4,
        ];
        let calls = [calls.as_slice(), POLLS].concat();
        let flags = u64::try_from(libc::F_GETFL).unwrap();
        answered_each(&calls, move |data| {
            let other = i64::from(data.nr) == libc::SYS_fcntl && data.args[1] != flags;
            (!other).then_some(-4096)
        });
        let kind = |error: io::Error| error.kind();
        let group = std::process::id();
        stale(libc::ENODATA);
        let acl = super::has_default_acl(&root).map_err(kind);
        stale(libc::EBADF);
        let status = super::nonblocking(&root).map_err(kind);
        stale(libc::EAGAIN);
        let signal = super::interruption(Duration::ZERO).map_err(kind);
        stale(libc::ECHILD);
        let reaped = super::reap_group(group).map_err(kind);
        stale(libc::EINTR);
        let polled = super::PollSet::new(&signals)
            .poll(Duration::ZERO)
            .map_err(kind);
        let refused = io::ErrorKind::InvalidData;
        assert_eq!(
            (acl, status, signal, reaped, polled),
            (
                Err(refused),
                Err(refused),
                Err(refused),
                Err(refused),
                Err(refused)
            ),
            "`has_default_acl`, `nonblocking`, `interruption`, `reap_group` and \
             `PollSet::poll`, each answered with -4096 while errno holds an error the \
             wrapper reads as an answer"
        );
    }

    #[test]
    fn a_wrapper_answered_with_a_value_an_int_holds_as_minus_one_reads_no_earlier_errno() {
        const ID: &str = "sys::tests::a_wrapper_answered_with_a_value_an_int_holds_as_minus_one_reads_no_earlier_errno";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let signals = super::Signals::open().expect("premise: the signal descriptor opens");
        let root = super::open_dir_nofollow(c"/").expect("premise: the root opens");
        let calls = [
            libc::SYS_fcntl,
            libc::SYS_rt_sigtimedwait,
            libc::SYS_wait4,
            libc::SYS_kill,
            libc::SYS_waitid,
        ];
        let calls = [calls.as_slice(), POLLS].concat();
        let flags = u64::try_from(libc::F_GETFL).unwrap();
        answered_each(&calls, move |data| {
            let other = i64::from(data.nr) == libc::SYS_fcntl && data.args[1] != flags;
            (!other).then_some(0xFFFF_FFFF)
        });
        let told = |error: io::Error| (error.kind(), error.raw_os_error());
        let own = std::process::id();
        stale(libc::EBADF);
        let status = super::nonblocking(&root).map_err(told);
        stale(libc::EAGAIN);
        let signal = super::interruption(Duration::ZERO).map_err(told);
        stale(libc::ECHILD);
        let reaped = super::reap_group(own).map_err(told);
        stale(libc::EINTR);
        let polled = super::PollSet::new(&signals)
            .poll(Duration::ZERO)
            .map_err(told);
        stale(libc::ESRCH);
        let alive = super::group_alive(own).map_err(told);
        stale(libc::ECHILD);
        let exited = super::exited(own).map_err(told);
        let refused = (io::ErrorKind::InvalidData, None);
        let unread = told(io::Error::from_raw_os_error(libc::EIO));
        assert_eq!(
            (status, signal, reaped, polled, alive, exited),
            (
                Err(refused),
                Err(refused),
                Err(refused),
                Err(refused),
                Err(unread),
                Err(unread)
            ),
            "`nonblocking`, `interruption`, `reap_group`, `PollSet::poll`, `group_alive` and \
             `exited`, each answered with 4294967295 while errno holds an error its caller \
             reads as an answer"
        );
    }

    #[test]
    fn a_parent_open_answered_with_a_value_an_int_holds_as_minus_one_reads_no_earlier_errno() {
        const ID: &str = "sys::tests::a_parent_open_answered_with_a_value_an_int_holds_as_minus_one_reads_no_earlier_errno";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let root = super::open_dir_nofollow(c"/").expect("premise: the root opens");
        assert!(!zero_closed(), "premise: descriptor 0 is open");
        answered(libc::SYS_openat, |_| Some(0xFFFF_FFFF));
        let told = |error: io::Error| (error.kind(), error.raw_os_error());
        stale(libc::EINTR);
        let held = super::open_parent(&root).map(drop).map_err(told);
        // SAFETY: The isolated test child has finished using standard
        // input.
        let shut = unsafe { libc::close(0) };
        assert!(shut == 0 && zero_closed(), "premise: descriptor 0 closes");
        let vacant = super::open_parent(&root).map(drop).map_err(told);
        let refused = Err((io::ErrorKind::InvalidData, None));
        assert_eq!(
            (held, vacant),
            (refused, refused),
            "`open_parent` answered with 4294967295: while descriptor 0 is open and errno \
             holds EINTR, and while descriptor 0 is closed, whose probe leaves EBADF"
        );
    }

    #[test]
    fn a_status_code_reads_as_an_os_error_only_beside_an_errno_its_call_wrote() {
        let code = |code, written: libc::c_int| {
            stale(libc::ENOENT);
            let made = || {
                if written != 0 {
                    stale(written);
                }
                code
            };
            super::result(made).map_err(|error| error.raw_os_error())
        };
        let unread = Err(Some(libc::EIO));
        assert_eq!(
            [
                code(0, 0),
                code(0, libc::ESRCH),
                code(-1, libc::ESRCH),
                code(-1, 1),
                code(-1, 4095),
                code(-1, 0),
                code(-1, 4096),
                code(5, libc::ESRCH),
                code(-2, libc::ESRCH)
            ],
            [
                Ok(()),
                Ok(()),
                Err(Some(libc::ESRCH)),
                Err(Some(1)),
                Err(Some(4095)),
                unread,
                unread,
                unread,
                unread
            ],
            "by the rows (code, the errno its call wrote, or 0 for none), each made while \
             errno holds ENOENT: (0, 0), (0, ESRCH), (-1, ESRCH), (-1, 1), (-1, 4095), \
             (-1, 0), (-1, 4096), (5, ESRCH) and (-2, ESRCH)"
        );
    }

    #[test]
    fn a_duplication_answered_with_a_closed_number_is_refused() {
        use std::os::fd::AsRawFd;
        const ID: &str = "sys::tests::a_duplication_answered_with_a_closed_number_is_refused";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let held = std::fs::File::open("/dev/null").expect("premise: a file opens");
        // SAFETY: `F_DUPFD_CLOEXEC` takes the descriptor and the least
        // number by value.
        let dead = unsafe { libc::fcntl(held.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 1000) };
        // SAFETY: `dead` is the descriptor the duplication just returned,
        // which this case alone holds.
        let shut = unsafe { libc::close(dead) };
        assert!(dead >= 1000 && shut == 0, "premise: a closed number");
        // SAFETY: The isolated test child has finished using standard
        // input.
        assert_eq!(unsafe { libc::close(libc::STDIN_FILENO) }, 0);
        let low = std::fs::File::open("/bin/true").unwrap();
        let premise = "premise: the open took the stream's number";
        assert_eq!(low.as_raw_fd(), libc::STDIN_FILENO, "{premise}");
        let duplication = u64::try_from(libc::F_DUPFD_CLOEXEC).unwrap();
        answered(libc::SYS_fcntl, move |data| {
            (data.args[1] == duplication).then_some(dead.into())
        });
        let refused = super::above_stdio(low).map(std::mem::forget);
        let refused = refused.expect_err("a duplication that returns a closed number is owned");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        let told = format!("returned {dead}, which names no open descriptor");
        assert!(refused.to_string().contains(&told), "{refused}");
    }

    /// An `exec` in place of the process that called `pass` fails with
    /// `EINVAL` from the hook, ahead of the program's lookup, and leaves
    /// that process's descriptor close-on-exec.
    #[test]
    fn a_passed_descriptor_refuses_an_exec_in_place_and_keeps_its_flag() {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        const ID: &str =
            "sys::tests::a_passed_descriptor_refuses_an_exec_in_place_and_keeps_its_flag";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let file = std::sync::Arc::new(std::fs::File::open("/bin/true").unwrap());
        let number = file.as_raw_fd();
        // SAFETY: F_GETFD takes integers and touches no memory.
        let flags = || unsafe { libc::fcntl(number, libc::F_GETFD) };
        assert_eq!(flags(), libc::FD_CLOEXEC, "premise: the open sets the flag");
        let mut command = Command::new("/absent/program");
        super::pass(&mut command, std::sync::Arc::clone(&file));
        let refused = command.exec();
        assert_eq!(refused.raw_os_error(), Some(libc::EINVAL), "{refused}");
        assert_eq!(flags(), libc::FD_CLOEXEC, "this process's flag");
        let mut spawned = Command::new(format!("/proc/self/fd/{number}"));
        super::pass(&mut spawned, file);
        let ran = spawned.status().unwrap();
        assert!(ran.success(), "a spawn of a passed command: {ran}");
    }

    #[test]
    fn a_gate_whose_exec_fails_reads_the_error() {
        const ID: &str = "sys::tests::a_gate_whose_exec_fails_reads_the_error";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        parent_death_kills();
        let failed = super::exec_gated(super::Passed::new("/nonexistent/program"));
        assert_eq!(failed.kind(), io::ErrorKind::NotFound);
    }

    /// The kernel sends SIGKILL to the calling process when its parent
    /// thread exits.
    fn parent_death_kills() {
        let none: libc::c_ulong = 0;
        // SAFETY: this `prctl` option takes its arguments by value.
        let requested = unsafe {
            libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGKILL as libc::c_ulong,
                none,
                none,
                none,
            )
        };
        assert_eq!(requested, 0, "premise: {}", io::Error::last_os_error());
    }

    #[test]
    fn a_gate_whose_parent_death_signal_is_cleared_starts_no_program() {
        const ID: &str =
            "sys::tests::a_gate_whose_parent_death_signal_is_cleared_starts_no_program";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        parent_death_kills();
        super::clear_parent_death().expect("premise: the request clears");
        let refused = super::exec_gated(super::Passed::new("/bin/true"));
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied, "{refused}");
        let told = "parent-death signal reads 0";
        assert!(refused.to_string().contains(told), "{refused}");
    }

    /// The listener returns `EPERM` on the first `PR_GET_PDEATHSIG` call.
    /// On the second, it reports success and leaves the output unchanged.
    #[test]
    fn a_gate_whose_parent_death_signal_stays_unread_starts_no_program() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        const ID: &str =
            "sys::tests::a_gate_whose_parent_death_signal_stays_unread_starts_no_program";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        parent_death_kills();
        let reads = std::sync::Arc::new(AtomicUsize::new(0));
        let read = std::sync::Arc::clone(&reads);
        answered(libc::SYS_prctl, move |data| {
            (data.args[0] == libc::PR_GET_PDEATHSIG as u64).then(|| {
                match read.fetch_add(1, Ordering::SeqCst) {
                    0 => -i64::from(libc::EPERM),
                    _ => 0,
                }
            })
        });
        let failed = super::exec_gated(super::Passed::new("/bin/true"));
        assert_eq!(failed.raw_os_error(), Some(libc::EPERM), "{failed}");
        let unwritten = super::exec_gated(super::Passed::new("/bin/true"));
        assert_eq!(
            unwritten.kind(),
            io::ErrorKind::PermissionDenied,
            "{unwritten}"
        );
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn an_orphan_whose_setup_fails_exits_and_a_living_parent_reads_the_error() {
        const ID: &str =
            "sys::tests::an_orphan_whose_setup_fails_exits_and_a_living_parent_reads_the_error";
        let _processes = processes();
        let child = crate::store::fixture::is_child_alone(ID);
        if crate::sys::euid() == 0 {
            return;
        }
        assert_eq!(std::thread::current().name(), Some(ID));
        if !child {
            let lowered = ["-c", "ulimit -f 1 && exec \"$0\" \"$@\""];
            let outcome =
                ExactChild::spawn_under_through(Launch::spawn, "/bin/sh", &lowered, ID, &[])
                    .unwrap()
                    .finish(Instant::now() + CHILD_DEADLINE);
            assert!(child::credited(ID, &outcome), "{outcome:?}");
            return;
        }
        child::report(&child::entered(ID));
        let root = Path::new("/");
        let orphan = super::spawn_gate_armed_by(exits_7(), root, 1 << 20, 5, ABOVE_EVERY_PID);
        assert_eq!(code(orphan), Some(127));
        let refused = super::spawn_gate_armed_by(exits_7(), root, 1 << 20, 5, std::process::id())
            .unwrap_err()
            .error;
        assert_eq!(refused.raw_os_error(), Some(libc::EPERM));
    }

    /// The listener's answer to a call that sets the file size limit:
    /// `EPERM`.
    fn file_limit_refusal(data: &libc::seccomp_data) -> Option<i64> {
        (data.args[1] == libc::RLIMIT_FSIZE as u64 && data.args[2] != 0)
            .then_some(-i64::from(libc::EPERM))
    }

    fn any_child(flags: libc::c_int) -> Result<(libc::pid_t, libc::c_int), Option<i32>> {
        waited(-1, flags)
    }

    fn waited(
        child: libc::pid_t,
        flags: libc::c_int,
    ) -> Result<(libc::pid_t, libc::c_int), Option<i32>> {
        let mut status = 0;
        // SAFETY: `waitpid` writes the status through the pointer to
        // `status`, which outlives the call.
        match unsafe { libc::waitpid(child, &raw mut status, flags) } {
            -1 => Err(io::Error::last_os_error().raw_os_error()),
            child => Ok((child, status)),
        }
    }

    pub(crate) fn retained() -> Vec<u32> {
        let kept = super::UNREAPED.lock().unwrap();
        kept.iter().map(Child::id).collect()
    }

    fn handed_back(refused: &super::Unstarted) -> &Child {
        let child = refused.unreaped.as_ref();
        let child = child.expect("a child that may have run is handed back");
        let unreaped = super::exited(child.id());
        assert!(
            unreaped.is_ok(),
            "the handed-back child {} is reaped: {unreaped:?}",
            child.id()
        );
        child
    }

    fn counting_forks() -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let forks = std::sync::Arc::new(AtomicUsize::new(0));
        let counted = std::sync::Arc::clone(&forks);
        answered_each(&[libc::SYS_clone, libc::SYS_clone3], move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            None
        });
        forks
    }

    /// The caller keeps `note` open through the spawn.
    pub(crate) fn forks_a_group_member(command: &mut Command, note: libc::c_int) {
        use std::os::unix::process::CommandExt;
        // SAFETY: the hook runs in the forked child, which holds one
        // thread. The hook requires an empty fork-handler list when it
        // calls `fork`. The caller keeps `note` open through the spawn,
        // so `note` names that pipe in the child.
        unsafe {
            command.pre_exec(move || match libc::fork() {
                -1 => Err(io::Error::last_os_error()),
                0 => {
                    let above = super::Word::from(libc::STDERR_FILENO) + 1;
                    super::raw(libc::SYS_close_range, [above, u32::MAX.into(), 0, 0, 0, 0]);
                    libc::alarm(40);
                    loop {
                        libc::pause();
                    }
                }
                _ => {
                    let group = libc::getpid().to_ne_bytes();
                    libc::write(note, group.as_ptr().cast(), group.len());
                    Ok(())
                }
            });
        }
    }

    fn writer() -> Command {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "while echo full; do :; done"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        command
    }

    #[test]
    fn a_child_whose_limit_is_refused_returns_the_error_to_its_living_spawner_and_is_reaped() {
        const ID: &str = "sys::tests::\
            a_child_whose_limit_is_refused_returns_the_error_to_its_living_spawner_and_is_reaped";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        answered(libc::SYS_prlimit64, file_limit_refusal);
        let root = Path::new("/");
        let refused = super::spawn_gate_armed_by(exits_7(), root, 1 << 20, 5, std::process::id())
            .unwrap_err()
            .error;
        assert_eq!(refused.raw_os_error(), Some(libc::EPERM), "{refused}");
        assert_eq!(
            any_child(libc::WNOHANG),
            Err(Some(libc::ECHILD)),
            "the spawner's children behind the refused spawn"
        );
    }

    /// The listener closes the spawner's descriptors above standard
    /// error, except its own, before it refuses the selected child call,
    /// as the spawner's exit closes them ahead of the child's change of
    /// parent.
    /// The parent fork callback reaps the child and keeps the spawning
    /// thread alive, so the child's parent stays the spawner and its
    /// parent-death signal stays unsent.
    fn ended_behind_closed_descriptors(
        call: libc::c_long,
        refusal: fn(&libc::seccomp_data) -> Option<i64>,
        spawn: fn() -> Result<Child, super::Unstarted>,
    ) -> std::process::ExitStatus {
        use std::os::unix::process::ExitStatusExt;
        use std::sync::atomic::{AtomicI32, Ordering};
        static LISTENER: AtomicI32 = AtomicI32::new(-1);
        static CLOSED: AtomicI32 = AtomicI32::new(0);
        static REAPED: AtomicI32 = AtomicI32::new(0);
        static STATUS: AtomicI32 = AtomicI32::new(0);
        extern "C" fn keep_spawner() {
            let (reaped, status) = match any_child(0) {
                Ok(ended) => ended,
                // A failed fork also calls this callback. With no child,
                // the listener leaves the descriptors open and spawn can
                // return the fork error.
                Err(Some(libc::ECHILD)) => return,
                Err(_) => (-1, 0),
            };
            STATUS.store(status, Ordering::SeqCst);
            REAPED.store(reaped, Ordering::SeqCst);
            loop {
                // SAFETY: `pause` takes no arguments.
                unsafe { libc::pause() };
            }
        }
        let spawner = std::thread::spawn(move || {
            // The child can report while `fork` still holds C library
            // locks. The parent callback runs with the allocator's and the
            // streams' locks released. glibc 2.36 and later, and Amazon
            // Linux 2023's 2.34, release the lock on the fork handlers
            // around the callback as well. A glibc that holds it there
            // keeps this process from its exit, and the case fails at the
            // deadline of the process that started it.
            // An inherited `SIG_IGN` would discard the child's status and
            // end the callback's wait with the error of a failed fork.
            super::child_exits().unwrap();
            // SAFETY: the callback lives for this isolated process, which
            // forks only the child this case tests and has no other waiter.
            let registered = unsafe { libc::pthread_atfork(None, Some(keep_spawner), None) };
            assert_eq!(registered, 0, "premise: registering the parent callback");
            let listener = answered_each(&[call], move |data| {
                let refusal = refusal(data)?;
                let listener = super::Word::from(LISTENER.load(Ordering::SeqCst));
                let mut closed = 1;
                for (first, last) in [(3, listener - 1), (listener + 1, u32::MAX.into())] {
                    // SAFETY: `close_range` takes its arguments by value.
                    // The spawner shares the listener's descriptor table.
                    // Its callback never returns to the spawn that owns
                    // the closed descriptors after the fork succeeds.
                    let failed = first <= last
                        && unsafe { super::raw(libc::SYS_close_range, [first, last, 0, 0, 0, 0]) }
                            != 0;
                    if failed {
                        closed = -1;
                    }
                }
                CLOSED.store(closed, Ordering::SeqCst);
                Some(refusal)
            });
            LISTENER.store(listener, Ordering::SeqCst);
            spawn()
                .map(|child| child.id())
                .map_err(|unstarted| unstarted.error.to_string())
        });
        let deadline = Instant::now() + CHILD_DEADLINE;
        while REAPED.load(Ordering::SeqCst) == 0
            && !spawner.is_finished()
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            !spawner.is_finished(),
            "premise: the callback keeps the spawning thread: the spawn returned {:?}",
            spawner.join()
        );
        let closed = CLOSED.load(Ordering::SeqCst);
        assert_eq!(closed, 1, "premise: both ranges of descriptors close");
        let reaped = REAPED.load(Ordering::SeqCst);
        assert!(reaped > 0, "premise: the wait returns the child: {reaped}");
        std::process::ExitStatus::from_raw(STATUS.load(Ordering::SeqCst))
    }

    #[test]
    fn a_child_whose_limit_is_refused_behind_its_spawner_s_closed_descriptors_exits_126() {
        const ID: &str = "sys::tests::\
            a_child_whose_limit_is_refused_behind_its_spawner_s_closed_descriptors_exits_126";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let ended =
            ended_behind_closed_descriptors(libc::SYS_prlimit64, file_limit_refusal, || {
                let root = Path::new("/");
                super::spawn_gate_armed_by(exits_7(), root, 1 << 20, 5, std::process::id())
            });
        assert_eq!(ended.code(), Some(126), "the child ended with {ended}");
    }

    fn flag_refusal(data: &libc::seccomp_data) -> Option<i64> {
        (data.args[1] == libc::F_SETFD as u64 && data.args[2] == 0)
            .then_some(-i64::from(libc::EPERM))
    }

    fn carrying_null() -> super::Passed {
        let mut command = exits_7();
        command.carry(std::sync::Arc::new(File::open("/dev/null").unwrap()));
        command
    }

    #[test]
    fn a_child_whose_carried_file_is_refused_returns_the_error_to_its_living_spawner() {
        const ID: &str = "sys::tests::\
            a_child_whose_carried_file_is_refused_returns_the_error_to_its_living_spawner";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        answered(libc::SYS_fcntl, flag_refusal);
        let refused = super::spawn_leader(carrying_null(), None).unwrap_err();
        assert_eq!(
            refused.error.raw_os_error(),
            Some(libc::EPERM),
            "{refused:?}"
        );
        assert!(refused.unreaped.is_none(), "{refused:?}");
        assert_eq!(
            any_child(libc::WNOHANG),
            Err(Some(libc::ECHILD)),
            "the spawner's children behind the refused spawn"
        );
    }

    #[test]
    fn a_child_whose_carried_file_is_refused_behind_its_spawner_s_closed_descriptors_exits_126() {
        const ID: &str = "sys::tests::\
            a_child_whose_carried_file_is_refused_behind_its_spawner_s_closed_descriptors_exits_126";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let ended = ended_behind_closed_descriptors(libc::SYS_fcntl, flag_refusal, || {
            super::spawn_leader(carrying_null(), None)
        });
        assert_eq!(ended.code(), Some(126), "the child ended with {ended}");
    }

    #[test]
    fn a_carried_file_reaches_the_child_and_keeps_this_process_s_flag() {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::MetadataExt;
        let _processes = processes();
        let file = std::sync::Arc::new(File::open("/bin/true").unwrap());
        let number = file.as_raw_fd();
        let opened = file.metadata().unwrap();
        let opened = format!("{}:{}", opened.dev(), opened.ino());
        let holds = || {
            let mut command = quiet("/bin/sh");
            command.arg("-c").arg(format!(
                "test \"$(stat -L -c %d:%i /proc/self/fd/{number})\" = {opened}"
            ));
            hooked(command)
        };
        let root = Path::new("/");
        assert_eq!(code(super::spawn_leader(holds(), None)), Some(1));
        assert_eq!(
            code(super::spawn_contained(
                holds(),
                root,
                super::Reported::Reaped
            )),
            Some(1)
        );
        let mut led = holds();
        led.carry(std::sync::Arc::clone(&file));
        assert_eq!(code(super::spawn_leader(led, None)), Some(0));
        let mut contained = holds();
        contained.carry(std::sync::Arc::clone(&file));
        assert_eq!(
            code(super::spawn_contained(
                contained,
                root,
                super::Reported::Reaped
            )),
            Some(0)
        );
        assert_eq!(code(holds().spawn().map_err(Into::into)), Some(1));
        let mut hooked = holds();
        hooked.carry(std::sync::Arc::clone(&file));
        assert_eq!(code(hooked.spawn().map_err(Into::into)), Some(0));
        // SAFETY: F_GETFD takes integers and touches no memory.
        let flags = unsafe { libc::fcntl(number, libc::F_GETFD) };
        assert_eq!(flags, libc::FD_CLOEXEC, "this process's flag");
    }

    #[test]
    fn a_spawn_whose_status_read_fails_kills_and_reaps_its_child() {
        const ID: &str = "sys::tests::a_spawn_whose_status_read_fails_kills_and_reaps_its_child";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let width = u64::try_from(size_of::<libc::c_int>()).unwrap();
        let answer = std::sync::Arc::new(std::sync::atomic::AtomicI64::new(0));
        let given = std::sync::Arc::clone(&answer);
        answered(libc::SYS_read, move |data| {
            (data.args[2] == width).then(|| given.load(std::sync::atomic::Ordering::SeqCst))
        });
        let unread = (Some(libc::EIO), "");
        let unsigned = (None, "holds 0, which is no error number");
        let overlong = (None, "returned 8 bytes for 4 asked");
        for (count, (code, told)) in [
            (-i64::from(libc::EIO), unread),
            (4, unsigned),
            (8, overlong),
        ] {
            answer.store(count, std::sync::atomic::Ordering::SeqCst);
            let mut sleeper = quiet("/bin/sleep");
            sleeper.arg("600");
            let began = Instant::now();
            let refused = super::spawn_leader(hooked(sleeper), None).unwrap_err();
            handed_back(&refused);
            let refused = refused.retained();
            assert_eq!(refused.raw_os_error(), code, "{count}: {refused}");
            if code.is_none() {
                assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{count}");
            }
            assert!(refused.to_string().contains(told), "{count}: {refused}");
            assert_eq!(
                any_child(libc::WNOHANG),
                Err(Some(libc::ECHILD)),
                "the spawner's children behind a status read answered with {count}"
            );
            assert!(began.elapsed() < CHILD_DEADLINE, "{:?}", began.elapsed());
        }
    }

    #[test]
    fn a_forked_child_that_reads_parent_0_reports_esrch_to_its_spawner() {
        let _processes = processes();
        let own = std::process::id();
        assert_eq!(super::parent_read(0, own), super::Parent::Outside);
        assert_eq!(super::parent_read(1, own), super::Parent::Adopter);
        assert_eq!(
            super::parent_read(own.cast_signed(), own),
            super::Parent::Spawner
        );
        let spawn = |parent: fn() -> libc::pid_t, setup: fn() -> io::Result<()>| {
            // SAFETY: each `parent` and `setup` of this case returns a
            // constant or calls `getppid` alone.
            unsafe {
                super::spawn_armed(
                    exits_7(),
                    own,
                    parent,
                    setup,
                    super::Spawn::Once,
                    super::Reported::Reaped,
                )
            }
        };
        let outside = spawn(|| 0, || Ok(())).unwrap_err();
        assert_eq!(
            outside.error.raw_os_error(),
            Some(libc::ESRCH),
            "{outside:?}"
        );
        assert!(outside.unreaped.is_none(), "{outside:?}");
        let failed = spawn(|| 0, || Err(io::Error::from_raw_os_error(libc::EPERM))).unwrap_err();
        assert_eq!(failed.error.raw_os_error(), Some(libc::EPERM), "{failed:?}");
        let unnumbered: [fn() -> io::Result<()>; 3] = [
            || Err(io::Error::from_raw_os_error(0)),
            || Err(io::Error::from_raw_os_error(-libc::EPERM)),
            || Err(io::ErrorKind::PermissionDenied.into()),
        ];
        for setup in unnumbered {
            let substituted = spawn(super::parent_id, setup).unwrap_err();
            assert_eq!(
                substituted.error.raw_os_error(),
                Some(libc::EINVAL),
                "a hook error with no error number above zero: {substituted:?}"
            );
            assert!(substituted.unreaped.is_none(), "{substituted:?}");
        }
        assert_eq!(code(spawn(|| 1, || Ok(()))), Some(127));
        assert_eq!(code(spawn(super::parent_id, || Ok(()))), Some(7));
    }

    #[test]
    fn a_forked_child_whose_first_parent_read_is_0_starts_no_program() {
        use std::sync::atomic::{AtomicU32, Ordering};
        static READS: AtomicU32 = AtomicU32::new(0);
        fn outside_then_spawner() -> libc::pid_t {
            match READS.fetch_add(1, Ordering::SeqCst) {
                0 => 0,
                _ => super::parent_id(),
            }
        }
        let _processes = processes();
        let own = std::process::id();
        let spawn = |setup: fn() -> io::Result<()>| {
            // SAFETY: `outside_then_spawner` adds to an atomic and calls
            // `getppid`, and each `setup` of this case returns a constant.
            let spawned = unsafe {
                super::spawn_armed(
                    exits_7(),
                    own,
                    outside_then_spawner,
                    setup,
                    super::Spawn::Once,
                    super::Reported::Reaped,
                )
            };
            match spawned {
                Ok(child) => Err(ended(child).status.code()),
                Err(refused) => Ok((refused.error.raw_os_error(), refused.unreaped.is_none())),
            }
        };
        assert_eq!(
            spawn(|| Ok(())),
            Ok((Some(libc::ESRCH), true)),
            "a child that reads a parent of 0 and then its spawner runs its program"
        );
        assert_eq!(
            spawn(|| Err(io::Error::from_raw_os_error(libc::EPERM))),
            Ok((Some(libc::EPERM), true)),
            "the child's failed setup call comes ahead of ESRCH"
        );
        assert_eq!(
            READS.load(Ordering::SeqCst),
            0,
            "premise: each child counts its own reads from 0"
        );
    }

    #[test]
    fn an_orphan_whose_change_of_directory_fails_exits_before_its_exec() {
        let _processes = processes();
        let absent = Path::new("/nonexistent/directory");
        let contained = super::start_contained(
            exits_7(),
            Some(super::c_path(absent).unwrap()),
            Some(0o077),
            super::Start::Spawn {
                armed_by: ABOVE_EVERY_PID,
                reported: super::Reported::Reaped,
            },
        );
        let led = super::spawn_leader_armed_by(exits_7(), Some(absent), ABOVE_EVERY_PID);
        let gated = super::spawn_gate_armed_by(exits_7(), absent, 1 << 20, 5, ABOVE_EVERY_PID);
        assert_eq!([code(contained), code(led), code(gated)], [Some(127); 3]);
    }

    #[test]
    fn a_failed_change_of_directory_reaches_a_living_spawner_and_a_child_starts_in_its_directory() {
        let _processes = processes();
        let absent = Path::new("/nonexistent/directory");
        let refused = [
            super::spawn_contained(exits_7(), absent, super::Reported::Reaped).map(drop),
            super::spawn_leader(exits_7(), Some(absent)).map(drop),
            super::spawn_hardware(exits_7(), absent).map(drop),
            super::spawn_gate(exits_7(), absent, 1 << 20, 5).map(drop),
        ]
        .map(|spawned| {
            let refused = spawned.unwrap_err();
            (refused.error.raw_os_error(), refused.unreaped.is_none())
        });
        assert_eq!(refused, [(Some(libc::ENOENT), true); 4]);
        let invalid = super::spawn_leader(exits_7(), Some(Path::new("/a\0b"))).unwrap_err();
        assert_eq!(invalid.error.raw_os_error(), Some(libc::EINVAL));
        let mut printing = Command::new("/bin/pwd");
        printing
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let entered = super::spawn_leader(hooked(printing), Some(Path::new("/proc"))).unwrap();
        assert_eq!(ended(entered).stdout, b"/proc\n");
    }

    #[test]
    fn a_leader_started_in_a_held_directory_enters_it_whatever_its_path_names() {
        let _processes = processes();
        let case = crate::store::fixture::Case::new();
        let (made, aside) = (case.root.join("made"), case.root.join("aside"));
        std::fs::create_dir(&made).unwrap();
        let held = std::fs::File::open(&made).unwrap();
        std::fs::rename(&made, &aside).unwrap();
        std::fs::create_dir(&made).unwrap();
        let printing = || {
            let mut printing = Command::new("/bin/pwd");
            printing
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            hooked(printing)
        };
        let entered = super::spawn_leader_held(printing(), held).unwrap();
        let printed = String::from_utf8(ended(entered).stdout).unwrap();
        let aside = std::fs::canonicalize(&aside).unwrap();
        assert_eq!(Path::new(printed.trim_end_matches('\n')), aside);
        std::fs::write(aside.join("file"), b"").unwrap();
        let file = std::fs::File::open(aside.join("file")).unwrap();
        let refused = super::spawn_leader_held(printing(), file).unwrap_err();
        assert_eq!(refused.error.raw_os_error(), Some(libc::ENOTDIR));
        assert!(refused.unreaped.is_none());
        let mut preset = printing();
        preset.command.current_dir("/proc");
        let held = std::fs::File::open(&aside).unwrap();
        let refused = super::spawn_leader_held(preset, held).unwrap_err();
        assert_eq!(refused.error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn a_spawn_whose_status_read_fails_ends_the_helper_in_its_child_s_group() {
        use std::os::unix::process::ExitStatusExt;
        const ID: &str =
            "sys::tests::a_spawn_whose_status_read_fails_ends_the_helper_in_its_child_s_group";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        super::child_exits().unwrap();
        super::child_subreaper().unwrap();
        let case = crate::store::fixture::Case::new();
        let noted = case.root.join("pids");
        let width = u64::try_from(size_of::<libc::c_int>()).unwrap();
        let seen = noted.clone();
        let deadline = Instant::now() + CHILD_DEADLINE;
        answered(libc::SYS_read, move |data| {
            if data.args[2] != width {
                return None;
            }
            let waits = !seen.exists() && Instant::now() < deadline;
            Some(-i64::from(if waits { libc::EINTR } else { libc::EIO }))
        });
        let mut leader = quiet("/bin/sh");
        // The leader ends as `sleep`, which waits on no child. In the shell's
        // `wait` it can reap the killed helper before its own kill ends it.
        leader
            .args([
                "-c",
                "/bin/sh -c 'echo $PPID $$ > \"$1.part\" && mv \"$1.part\" \"$1\"
                    exec sleep 600' sh \"$1\" &
                exec sleep 600",
                "sh",
            ])
            .arg(&noted);
        let refused = super::spawn_leader(hooked(leader), None).unwrap_err();
        assert_eq!(refused.error.raw_os_error(), Some(libc::EIO), "{refused:?}");
        handed_back(&refused);
        let mut leader = refused.unreaped.expect("the child is handed back");
        let pids = std::fs::read_to_string(&noted).expect("premise: the leader notes its helper");
        let mut pids = pids.split_whitespace().map(|pid| pid.parse().unwrap());
        let (group, helper): (u32, u32) = (pids.next().unwrap(), pids.next().unwrap());
        assert_eq!(leader.id(), group, "premise: the leader leads its group");
        assert_eq!(leader.wait().unwrap().signal(), Some(libc::SIGKILL));
        // The helper's parent is gone, so this process, a subreaper,
        // adopts the helper, allowing `any_child(0)` to reap it and report
        // its termination signal.
        terminated(helper).expect("premise: this process holds the unreaped helper");
        let mut adopted = Vec::new();
        while let Ok(ended) = any_child(0) {
            adopted.push(ended);
        }
        assert!(
            adopted.contains(&(helper.cast_signed(), libc::SIGKILL)),
            "the helper's end: {adopted:?}"
        );
        assert!(!super::group_alive(group).unwrap(), "the leader's group");
        assert_eq!(any_child(libc::WNOHANG), Err(Some(libc::ECHILD)));
    }

    #[test]
    fn a_child_that_outlives_its_kill_is_handed_back_and_reaped_by_a_later_spawn() {
        use std::sync::atomic::{AtomicBool, Ordering};
        const ID: &str = "sys::tests::\
            a_child_that_outlives_its_kill_is_handed_back_and_reaped_by_a_later_spawn";
        static FAULTY: AtomicBool = AtomicBool::new(true);
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        // The test starts a thread before installing the filter so the
        // thread can call `kill` outside the filter.
        let (hand, handed) = std::sync::mpsc::channel::<libc::pid_t>();
        let cleaner = std::thread::spawn(move || {
            let child = handed.recv().unwrap();
            // SAFETY: `kill` takes its arguments by value.
            unsafe { libc::kill(child, libc::SIGKILL) }
        });
        let width = u64::try_from(size_of::<libc::c_int>()).unwrap();
        answered_each(&[libc::SYS_read, libc::SYS_kill], move |data| {
            if !FAULTY.load(Ordering::SeqCst) {
                return None;
            }
            if libc::c_long::from(data.nr) == libc::SYS_kill {
                return Some(-i64::from(libc::EPERM));
            }
            (data.args[2] == width).then_some(-i64::from(libc::EIO))
        });
        let mut sleeper = quiet("/bin/sleep");
        sleeper.arg("600");
        let refused = super::spawn_leader(hooked(sleeper), None).unwrap_err();
        assert_eq!(refused.error.raw_os_error(), Some(libc::EIO), "{refused:?}");
        let child = handed_back(&refused).id();
        let began = Instant::now();
        let error = refused.retained();
        let waited = began.elapsed();
        assert!(
            waited >= Duration::from_secs(5) && waited < Duration::from_secs(20),
            "{waited:?}"
        );
        assert_eq!(error.raw_os_error(), Some(libc::EIO), "{error}");
        assert_eq!(super::UNREAPED.lock().unwrap().len(), 1);
        FAULTY.store(false, Ordering::SeqCst);
        hand.send(child.cast_signed()).unwrap();
        assert_eq!(cleaner.join().unwrap(), 0, "premise: the case's kill");
        let deadline = Instant::now() + CHILD_DEADLINE;
        loop {
            assert_eq!(code(super::spawn_leader(exits_7(), None)), Some(7));
            if super::UNREAPED.lock().unwrap().is_empty() {
                break;
            }
            assert!(Instant::now() < deadline, "a later spawn reaps the child");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(any_child(libc::WNOHANG), Err(Some(libc::ECHILD)));
    }

    /// A hook registered ahead of the arming hook forks a holder: a
    /// process that keeps the child's copy of both ends of the status
    /// pipe, closes every higher descriptor, the library's report pipe
    /// among them, and reads the case's release pipe to its end. The
    /// status pipe takes the two lowest free descriptor numbers of this
    /// process, which runs the case alone, and the release pipe, made
    /// ahead of the placeholders that find those numbers, takes lower ones.
    /// The holder is a child of the spawned shell until that shell ends,
    /// and a shell reaps each child whose end it is signalled. The hook
    /// closes its copy of the release pipe's write end ahead of its fork,
    /// so this process holds the one write end and the holder lives until
    /// that end closes. The watch thread closes it behind the case's own
    /// reap of the shell, whose end hands the holder to this process, a
    /// subreaper, and the holder then exits with a status of its own.
    /// Where this process is gone the kernel closes that end, so the holder
    /// ends by itself. The case sets SIGCHLD to its default action, so the
    /// holder keeps its ID from its fork to this case's wait.
    #[test]
    fn a_spawn_returns_while_another_forked_process_holds_its_status_pipe_s_write_end() {
        use std::io::Read;
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        const ID: &str = "sys::tests::\
            a_spawn_returns_while_another_forked_process_holds_its_status_pipe_s_write_end";
        /// The holder's exit status at the end of the release pipe.
        const RELEASED: libc::c_int = 23;
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        super::child_exits().unwrap();
        super::child_subreaper().unwrap();
        let (mut noted, note) = std::io::pipe().unwrap();
        let (release, released) = std::io::pipe().unwrap();
        let [reads, writes] = [release.as_raw_fd(), released.as_raw_fd()];
        let (returned, returns) = std::sync::mpsc::channel::<()>();
        let lowest = [(); 2].map(|()| File::open("/dev/null").unwrap());
        let [status, report] = lowest.each_ref().map(AsRawFd::as_raw_fd);
        let watch = std::thread::spawn(move || {
            let mut holder = [0; size_of::<libc::pid_t>()];
            noted.read_exact(&mut holder).unwrap();
            let holder = libc::pid_t::from_ne_bytes(holder);
            let prompt = returns.recv_timeout(RETURN_BOUND).is_ok();
            let ends = [status, report]
                .map(|end| std::fs::read_link(format!("/proc/{holder}/fd/{end}")).ok());
            // Behind a prompt return the release waits for the case's reap
            // of the shell. A spawn that waits for the holder's end returns
            // only at this release, which then comes at the bound above.
            if prompt {
                let _ = returns.recv();
            }
            drop(released);
            (prompt, ends, holder)
        });
        let number = note.as_raw_fd();
        let mut command = exits_7();
        // SAFETY: the hook runs in the forked child, which holds one
        // thread, and this process runs the case alone and registers no
        // fork handler, so its `fork` runs no code of another thread.
        // `note` and `release` outlive the spawn and the watch thread
        // holds `released` until the hook has written, so `number`, `reads`
        // and `writes` name their descriptors in the child, and `report` is
        // a number the child holds open. The holder calls `close_range`,
        // `read` and `_exit` and reads `errno`, each safe in a forked child.
        unsafe {
            command.command.pre_exec(move || {
                libc::close(writes);
                match libc::fork() {
                    -1 => Err(io::Error::last_os_error()),
                    0 => {
                        let above = super::Word::from(report) + 1;
                        super::raw(libc::SYS_close_range, [above, u32::MAX.into(), 0, 0, 0, 0]);
                        let mut byte = 0_u8;
                        loop {
                            match libc::read(reads, (&raw mut byte).cast(), 1) {
                                0 => libc::_exit(RELEASED),
                                -1 if io::Error::last_os_error().raw_os_error()
                                    != Some(libc::EINTR) =>
                                {
                                    libc::_exit(libc::EXIT_FAILURE)
                                }
                                _ => {}
                            }
                        }
                    }
                    holder => {
                        let holder = holder.to_ne_bytes();
                        libc::write(number, holder.as_ptr().cast(), holder.len());
                        Ok(())
                    }
                }
            });
        }
        drop(lowest);
        let spawned = super::spawn_leader(command, None);
        let _ = returned.send(());
        let ended = code(spawned);
        let _ = returned.send(());
        let (prompt, [read_end, write_end], holder) = watch.join().unwrap();
        let pipe = write_end.expect("premise: the holder's descriptor");
        assert!(pipe.to_string_lossy().starts_with("pipe:"), "{pipe:?}");
        assert_eq!(read_end, Some(pipe), "premise: both ends of one pipe");
        assert!(prompt, "the spawn returns while the holder lives");
        assert_eq!(ended, Some(7));
        assert_eq!(
            waited(holder, 0),
            Ok((holder, RELEASED << 8)),
            "the holder, a child of this process since the shell's end, keeps \
             its ID until this wait and ends at its release"
        );
        assert_eq!(any_child(libc::WNOHANG), Err(Some(libc::ECHILD)));
    }

    #[test]
    fn a_handed_back_child_s_input_is_closed_so_a_child_at_its_input_ends_unkilled() {
        const ID: &str = "sys::tests::\
            a_handed_back_child_s_input_is_closed_so_a_child_at_its_input_ends_unkilled";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let width = u64::try_from(size_of::<libc::c_int>()).unwrap();
        answered_each(&[libc::SYS_read, libc::SYS_kill], move |data| {
            if libc::c_long::from(data.nr) == libc::SYS_kill {
                return Some(-i64::from(libc::EPERM));
            }
            (data.args[2] == width).then_some(-i64::from(libc::EIO))
        });
        let mut reader = Command::new("/bin/cat");
        reader
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let refused = super::spawn_leader(hooked(reader), None).unwrap_err();
        assert_eq!(refused.error.raw_os_error(), Some(libc::EIO), "{refused:?}");
        let handed = handed_back(&refused);
        assert!(handed.stdin.is_none(), "the handed-back child's input");
        let began = Instant::now();
        let error = refused.retained();
        assert_eq!(error.raw_os_error(), Some(libc::EIO), "{error}");
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "{:?}",
            began.elapsed()
        );
        assert!(super::UNREAPED.lock().unwrap().is_empty());
        assert_eq!(any_child(libc::WNOHANG), Err(Some(libc::ECHILD)));
    }

    #[test]
    fn a_handed_back_child_s_unread_output_is_closed_so_a_child_at_a_full_pipe_ends_unkilled() {
        const ID: &str = "sys::tests::\
            a_handed_back_child_s_unread_output_is_closed_so_a_child_at_a_full_pipe_ends_unkilled";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let width = u64::try_from(size_of::<libc::c_int>()).unwrap();
        answered_each(&[libc::SYS_read, libc::SYS_kill], move |data| {
            if libc::c_long::from(data.nr) == libc::SYS_kill {
                return Some(-i64::from(libc::EPERM));
            }
            (data.args[2] == width).then_some(-i64::from(libc::EIO))
        });
        let refused = super::spawn_leader(hooked(writer()), None).unwrap_err();
        assert_eq!(refused.error.raw_os_error(), Some(libc::EIO), "{refused:?}");
        let handed = handed_back(&refused);
        assert!(
            handed.stdout.is_some(),
            "premise: the child's output is piped"
        );
        let began = Instant::now();
        let error = refused.retained();
        assert_eq!(error.raw_os_error(), Some(libc::EIO), "{error}");
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "the child at its full pipe outlives the poll: {:?}",
            began.elapsed()
        );
        assert!(super::UNREAPED.lock().unwrap().is_empty());
        assert_eq!(any_child(libc::WNOHANG), Err(Some(libc::ECHILD)));
    }

    #[test]
    fn a_retained_child_s_streams_are_closed_so_a_child_at_a_full_pipe_ends_for_a_later_spawn() {
        const ID: &str = "sys::tests::\
            a_retained_child_s_streams_are_closed_so_a_child_at_a_full_pipe_ends_for_a_later_spawn";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let child = writer().spawn().unwrap();
        let pid = child.id();
        super::retain(child);
        assert_eq!(retained(), [pid], "premise: the child is kept");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !retained().is_empty() {
            assert!(
                Instant::now() < deadline,
                "the retained child {pid} still runs at its full pipe"
            );
            assert_eq!(code(super::spawn_leader(exits_7(), None)), Some(7));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(any_child(libc::WNOHANG), Err(Some(libc::ECHILD)));
    }

    #[test]
    fn an_orphan_under_an_adopter_exits_ahead_of_its_setup() {
        use std::io::Read;
        use std::os::fd::AsRawFd;
        use std::sync::atomic::{AtomicI32, Ordering};
        static NOTE: AtomicI32 = AtomicI32::new(-1);
        fn noting() -> io::Result<()> {
            // SAFETY: `write` reads one byte of a static string.
            unsafe { libc::write(NOTE.load(Ordering::SeqCst), c"x".as_ptr().cast(), 1) };
            Ok(())
        }
        let _processes = processes();
        let (mut noted, note) = std::io::pipe().unwrap();
        NOTE.store(note.as_raw_fd(), Ordering::SeqCst);
        let spawn = |armed_by| {
            // SAFETY: `noting` calls `write` alone, and `parent_id`
            // calls `getppid` alone.
            unsafe {
                super::spawn_armed(
                    exits_7(),
                    armed_by,
                    super::parent_id,
                    noting,
                    super::Spawn::Once,
                    super::Reported::Reaped,
                )
            }
        };
        assert_eq!(code(spawn(ABOVE_EVERY_PID)), Some(127));
        assert_eq!(code(spawn(std::process::id())), Some(7));
        drop(note);
        let mut entries = Vec::new();
        noted.read_to_end(&mut entries).unwrap();
        assert_eq!(entries, b"x", "the setups entered");
    }

    #[test]
    fn a_command_with_a_working_directory_of_its_own_is_refused_ahead_of_its_fork() {
        const ID: &str = "sys::tests::\
            a_command_with_a_working_directory_of_its_own_is_refused_ahead_of_its_fork";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let preset = |directory: &str| {
            let mut command = exits_7();
            command.command.current_dir(directory);
            command
        };
        let (root, relative) = (Path::new("/"), Path::new("sys"));
        let forks = counting_forks();
        let refused = [
            super::spawn_contained(
                preset("/nonexistent/directory"),
                root,
                super::Reported::Reaped,
            )
            .map(drop),
            super::spawn_leader(preset("/nonexistent/directory"), None).map(drop),
            super::spawn_hardware(preset("/nonexistent/directory"), root).map(drop),
            super::spawn_gate(preset("/nonexistent/directory"), root, 1 << 20, 5).map(drop),
            super::spawn_leader(preset("/proc"), Some(relative)).map(drop),
        ]
        .map(|spawned| {
            let refused = spawned.unwrap_err();
            (refused.error.kind(), refused.unreaped.is_none())
        });
        assert_eq!(refused, [(io::ErrorKind::InvalidInput, true); 5]);
        let forked = forks.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(forked, 0, "the refusals fork no child");
        assert_eq!(code(super::spawn_leader(exits_7(), None)), Some(7));
        let forked = forks.load(std::sync::atomic::Ordering::SeqCst);
        assert!(forked > 0, "premise: a spawn's fork is counted");
    }

    #[test]
    fn a_reap_ends_at_its_bound_behind_an_interrupted_pause_and_returns_a_refused_one() {
        use std::os::unix::process::ExitStatusExt;
        use std::sync::atomic::{AtomicI64, Ordering};
        const ID: &str = "sys::tests::\
            a_reap_ends_at_its_bound_behind_an_interrupted_pause_and_returns_a_refused_one";
        static ANSWER: AtomicI64 = AtomicI64::new(0);
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let mut ended = Command::new("/bin/true").spawn().unwrap();
        let deadline = Instant::now() + CHILD_DEADLINE;
        while !super::exited(ended.id()).unwrap() {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let poll = Duration::from_millis(10);
        let reaped = super::reap_within(&mut ended, Duration::ZERO, poll).unwrap();
        assert!(reaped.is_some_and(|status| status.success()), "{reaped:?}");
        let sleeper = || quiet("/bin/sleep").arg("600").spawn().unwrap();
        let (mut sleeper, mut ending) = (sleeper(), sleeper());
        let bound = Duration::from_millis(300);
        // An answer above zero is the ID of a child: the listener ends
        // that child and holds the pause for `bound` so the final poll
        // observes the exit after the deadline.
        answered(libc::SYS_clock_nanosleep, move |_| {
            let answer = ANSWER.load(Ordering::SeqCst);
            let Ok(child) = u32::try_from(answer) else {
                return Some(answer);
            };
            // SAFETY: `kill` takes its arguments by value.
            unsafe { libc::kill(child.cast_signed(), libc::SIGKILL) };
            while !super::exited(child).unwrap_or(true) {
                std::thread::yield_now();
            }
            std::thread::sleep(bound);
            Some(0)
        });
        ANSWER.store(-i64::from(libc::EINTR), Ordering::SeqCst);
        let began = Instant::now();
        let running = super::reap_within(&mut sleeper, bound, poll);
        let waited = began.elapsed();
        assert!(matches!(running, Ok(None)), "{running:?}");
        assert!(waited >= bound && waited < CHILD_DEADLINE / 2, "{waited:?}");
        ANSWER.store(-i64::from(libc::EPERM), Ordering::SeqCst);
        let began = Instant::now();
        let refused = super::reap_within(&mut sleeper, CHILD_DEADLINE / 2, poll).unwrap_err();
        let waited = began.elapsed();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied, "{refused}");
        assert_eq!(refused.raw_os_error(), None, "{refused}");
        assert!(waited < CHILD_DEADLINE / 2, "{waited:?}");
        ANSWER.store(-i64::from(libc::ECHILD), Ordering::SeqCst);
        assert!(
            !super::reaped_within(&mut sleeper, bound, poll),
            "a pause refused with ECHILD reads as a reaped child"
        );
        ANSWER.store(ending.id().into(), Ordering::SeqCst);
        let reaped = super::reap_within(&mut ending, bound, bound).unwrap();
        assert_eq!(
            reaped.and_then(|status| status.signal()),
            Some(libc::SIGKILL),
            "a child that ends inside the last pause is reaped by the poll behind the bound"
        );
        sleeper.kill().unwrap();
        sleeper.wait().unwrap();
    }

    #[test]
    fn a_reap_whose_wait_is_interrupted_polls_on_to_the_child_s_exit_or_its_bound() {
        use std::sync::atomic::{AtomicI64, Ordering};
        const ID: &str = "sys::tests::\
            a_reap_whose_wait_is_interrupted_polls_on_to_the_child_s_exit_or_its_bound";
        static INTERRUPTED: AtomicI64 = AtomicI64::new(0);
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        answered(libc::SYS_wait4, |_| {
            INTERRUPTED
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |left| {
                    (left > 0).then(|| left - 1)
                })
                .ok()
                .map(|_| -i64::from(libc::EINTR))
        });
        let mut ended = quiet("/bin/true").spawn().unwrap();
        let deadline = Instant::now() + CHILD_DEADLINE;
        while !super::exited(ended.id()).unwrap() {
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let poll = Duration::from_millis(10);
        INTERRUPTED.store(3, Ordering::SeqCst);
        assert!(
            super::reaped_within(&mut ended, Duration::from_secs(5), poll),
            "a child that ended stays unreaped behind three interrupted waits"
        );
        assert_eq!(
            INTERRUPTED.load(Ordering::SeqCst),
            0,
            "premise: three waits met EINTR"
        );
        let mut sleeper = quiet("/bin/sleep");
        sleeper.arg("600");
        let mut sleeper = sleeper.spawn().unwrap();
        let bound = Duration::from_millis(300);
        INTERRUPTED.store(i64::MAX, Ordering::SeqCst);
        let began = Instant::now();
        let running = super::reap_within(&mut sleeper, bound, poll);
        let waited = began.elapsed();
        INTERRUPTED.store(0, Ordering::SeqCst);
        assert!(matches!(running, Ok(None)), "{running:?}");
        assert!(
            waited >= bound && waited < bound + Duration::from_millis(250),
            "{waited:?}"
        );
        sleeper.kill().unwrap();
        sleeper.wait().unwrap();
    }

    #[test]
    fn an_interrupted_change_of_directory_runs_again_in_the_gate_s_hook() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        const ID: &str =
            "sys::tests::an_interrupted_change_of_directory_runs_again_in_the_gate_s_hook";
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        answered(libc::SYS_chdir, |_| {
            (CALLS.fetch_add(1, Ordering::SeqCst) == 0).then_some(-i64::from(libc::EINTR))
        });
        let mut printing = quiet("/bin/pwd");
        printing.stdout(Stdio::piped());
        let gated = super::spawn_gate(hooked(printing), Path::new("/proc"), 1 << 20, 5);
        let printed = ended(gated.expect("the hook returns no error to its parent"));
        assert_eq!(printed.stdout, b"/proc\n", "the gate's directory");
        assert_eq!(
            CALLS.load(Ordering::SeqCst),
            2,
            "premise: one call met EINTR, and the hook called again"
        );
    }

    #[test]
    fn a_status_pipe_s_ends_close_at_an_exec_and_a_report_is_read_whole() {
        use std::io::Write;
        use std::os::fd::AsRawFd;
        let (status, mut report) = super::status_pipe().unwrap();
        for end in [&status, &report] {
            // SAFETY: `F_GETFD` takes the number by value.
            let flags = unsafe { libc::fcntl(end.as_raw_fd(), libc::F_GETFD) };
            assert_eq!(flags & libc::FD_CLOEXEC, libc::FD_CLOEXEC);
            assert!(end.as_raw_fd() > libc::STDERR_FILENO);
        }
        report.write_all(&libc::EPERM.to_ne_bytes()).unwrap();
        drop(report);
        let whole = super::hook_error(status).unwrap();
        assert_eq!(
            whole.map(|error| error.raw_os_error()),
            Some(Some(libc::EPERM))
        );
        let (status, report) = super::status_pipe().unwrap();
        // SAFETY: `F_GETFL` takes the number by value.
        let flags = unsafe { libc::fcntl(status.as_raw_fd(), libc::F_GETFL) };
        assert_eq!(flags & libc::O_NONBLOCK, libc::O_NONBLOCK, "the read end");
        assert!(super::hook_error(status).unwrap().is_none());
        drop(report);
        let (status, report) = super::status_pipe().unwrap();
        drop(report);
        assert!(super::hook_error(status).unwrap().is_none());
        let (status, mut report) = super::status_pipe().unwrap();
        report.write_all(&[1, 0]).unwrap();
        drop(report);
        let cut = super::hook_error(status).unwrap_err();
        assert_eq!(cut.kind(), io::ErrorKind::InvalidData, "{cut}");
        for number in [0, -libc::EPERM, libc::c_int::MIN] {
            let (status, mut report) = super::status_pipe().unwrap();
            report.write_all(&number.to_ne_bytes()).unwrap();
            drop(report);
            let unsigned = super::hook_error(status).unwrap_err();
            assert_eq!(unsigned.kind(), io::ErrorKind::InvalidData, "{number}");
            let told = format!("holds {number}, which is no error number");
            assert!(unsigned.to_string().contains(&told), "{unsigned}");
        }
    }

    #[test]
    fn a_file_at_a_standard_stream_s_number_is_refused_by_each_start() {
        use std::os::fd::AsRawFd;
        const ID: &str =
            "sys::tests::a_file_at_a_standard_stream_s_number_is_refused_by_each_start";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let forks = counting_forks();
        assert_eq!(close_zero(), 0);
        let held = File::open("/").unwrap();
        assert_eq!(held.as_raw_fd(), 0, "premise: the open takes number 0");
        let refused = super::spawn_leader_held(exits_7(), held).unwrap_err();
        assert_eq!(
            refused.error.kind(),
            io::ErrorKind::InvalidInput,
            "{refused:?}"
        );
        assert!(refused.unreaped.is_none(), "{refused:?}");
        let file = std::sync::Arc::new(File::open("/dev/null").unwrap());
        assert_eq!(file.as_raw_fd(), 0, "premise: the open takes number 0");
        let carrying = || {
            let mut command = exits_7();
            command.carry(std::sync::Arc::clone(&file));
            command
        };
        let refused = super::spawn_leader(carrying(), None).unwrap_err();
        assert_eq!(refused.error.kind(), io::ErrorKind::InvalidInput);
        assert!(refused.unreaped.is_none(), "{refused:?}");
        let forked = forks.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(forked, 0, "the refusal forks no child");
        let refused = carrying().spawn().unwrap_err();
        assert_eq!(refused.raw_os_error(), Some(libc::EINVAL), "{refused}");
    }

    #[test]
    fn a_group_listing_that_omits_the_caller_or_fails_the_check_of_proc_is_refused() {
        const ID: &str = "sys::tests::\
            a_group_listing_that_omits_the_caller_or_fails_the_check_of_proc_is_refused";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        // SAFETY: `getpgid` takes its argument by value.
        let own = unsafe { libc::getpgid(0) }.cast_unsigned();
        let listed = super::group_members(own, 0).unwrap();
        assert!(listed.contains(&std::process::id()), "{listed:?}");
        answered(libc::SYS_getdents64, |_| Some(0));
        let refused = super::group_members(own, 0).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
        proc_root_open_is_refused();
        let refused = super::group_members(own, 0).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::PermissionDenied, "{refused}");
    }

    #[test]
    fn a_group_reading_answered_with_a_value_an_int_holds_as_minus_one_reads_no_earlier_errno() {
        const ID: &str = "sys::tests::\
            a_group_reading_answered_with_a_value_an_int_holds_as_minus_one_reads_no_earlier_errno";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let own = std::process::id();
        let read = super::group_of(own).expect("premise: `getpgid` reads this process");
        assert!(read.is_some(), "premise: this process has a group");
        answered(libc::SYS_getpgid, |_| Some(0xFFFF_FFFF));
        stale(libc::ESRCH);
        let forged = super::group_of(own).map_err(|error| (error.kind(), error.raw_os_error()));
        assert_eq!(
            forged,
            Err((io::ErrorKind::InvalidData, None)),
            "`group_of` answered with 4294967295 while errno holds ESRCH, which it reads as a \
             process that is gone"
        );
    }

    #[test]
    fn an_interrupted_exit_probe_reads_as_a_running_child_and_the_stop_sends_its_signal() {
        use std::os::unix::process::ExitStatusExt;
        const ID: &str = "sys::tests::\
            an_interrupted_exit_probe_reads_as_a_running_child_and_the_stop_sends_its_signal";
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let mut child = quiet("/bin/sleep").arg("30").spawn().unwrap();
        answered(libc::SYS_waitid, |_| Some(-i64::from(libc::EINTR)));
        let probed = super::exited(child.id());
        let sent = super::terminate_child(&mut child);
        assert_eq!(
            child.wait().unwrap().signal(),
            Some(libc::SIGTERM),
            "{sent:?}"
        );
        assert!(matches!((probed, sent), (Ok(false), Ok(true))));
    }

    #[test]
    fn a_number_that_names_no_unreaped_child_of_this_process_takes_no_signal() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        const ID: &str =
            "sys::tests::a_number_that_names_no_unreaped_child_of_this_process_takes_no_signal";
        static KILLS: AtomicUsize = AtomicUsize::new(0);
        let _processes = processes();
        if !enters(ID) {
            return;
        }
        let mut child = quiet("/bin/true").spawn().unwrap();
        child.wait().unwrap();
        answered(libc::SYS_kill, |_| {
            KILLS.fetch_add(1, Ordering::SeqCst);
            Some(0)
        });
        let refused = terminated(child.id()).unwrap_err();
        assert_eq!(refused.raw_os_error(), Some(libc::ECHILD), "{refused}");
        assert_eq!(
            KILLS.load(Ordering::SeqCst),
            0,
            "a released number takes a signal"
        );
    }

    #[test]
    fn a_failed_spawn_returns_its_error_and_each_form_consumes_its_command() {
        struct Converts<T>(std::marker::PhantomData<T>);
        trait Unconverted {
            fn takes_a_command(&self) -> bool {
                false
            }
        }
        impl<T> Unconverted for Converts<T> {}
        impl<T: From<Command>> Converts<T> {
            #[expect(dead_code, reason = "resolved only for a type that converts")]
            fn takes_a_command(&self) -> bool {
                true
            }
        }
        trait Undereferenced {
            fn lends_a_command(&self) -> bool {
                false
            }
        }
        impl<T> Undereferenced for Converts<T> {}
        impl<T: std::ops::Deref<Target = Command>> Converts<T> {
            #[expect(dead_code, reason = "resolved only for a type that dereferences")]
            fn lends_a_command(&self) -> bool {
                true
            }
        }
        let _processes = processes();
        let passed = Converts::<super::Passed>(std::marker::PhantomData);
        assert!(
            !passed.takes_a_command(),
            "a `Command`, which can hold a hook, converts to a `Passed`"
        );
        assert!(
            !passed.lends_a_command(),
            "a `Passed` dereferences to its `Command`, whose `spawn` drops the carried files"
        );
        type Started = Result<Child, super::Unstarted>;
        let _: fn(super::Passed, &Path, super::Reported) -> Started = super::spawn_contained;
        let _: fn(super::Passed, Option<&Path>) -> Started = super::spawn_leader;
        let _: fn(super::Passed, File) -> Started = super::spawn_leader_held;
        let _: fn(super::Passed, &Path) -> Started = super::spawn_hardware;
        let _: fn(super::Passed, &Path, u64, u64) -> Started = super::spawn_gate;
        let _: fn(super::Passed) -> io::Error = super::exec_gated;
        let root = Path::new("/");
        let kinds = [
            super::spawn_contained(missing(), root, super::Reported::Reaped).map(drop),
            super::spawn_leader(missing(), None).map(drop),
            super::spawn_hardware(missing(), root).map(drop),
            super::spawn_gate(missing(), root, 1 << 20, 5).map(drop),
        ]
        .map(|spawned| spawned.unwrap_err().error.kind());
        assert_eq!(kinds, [io::ErrorKind::NotFound; 4]);
    }

    #[test]
    fn limits_past_their_bounds_are_refused_before_the_launch() {
        let _processes = processes();
        let absent = Path::new("/nonexistent/directory");
        let kind = |file_bytes, cpu_seconds| {
            super::spawn_gate(exits_7(), absent, file_bytes, cpu_seconds)
                .unwrap_err()
                .error
                .kind()
        };
        let (refused, launched) = (io::ErrorKind::InvalidInput, io::ErrorKind::NotFound);
        assert_eq!(kind(1 << 20, u64::MAX), refused);
        assert_eq!(kind(1 << 20, super::CPU_HARD_MAX), refused);
        assert_eq!(kind(1 << 20, super::CPU_HARD_MAX - 1), launched);
        assert_eq!(kind(super::LIMIT_MAX + 1, 5), refused);
        assert_eq!(kind(super::LIMIT_MAX, 5), launched);
    }

    use std::fs::File;

    use super::{entries, group_id, names};

    #[test]
    fn signals_keep_the_mask_and_queued_interruptions_after_drop() {
        const ID: &str = "sys::tests::signals_keep_the_mask_and_queued_interruptions_after_drop";
        let _processes = crate::store::fixture::processes();
        if !enters(ID) {
            return;
        }
        assert_eq!(
            super::before_exec_in_place(ABOVE_EVERY_PID, || Ok(()))
                .unwrap_err()
                .raw_os_error(),
            Some(libc::ESRCH)
        );
        fn current() -> libc::sigset_t {
            let mut set = std::mem::MaybeUninit::zeroed();
            // SAFETY: a null input queries the mask into the writable output set.
            assert_eq!(
                unsafe { libc::pthread_sigmask(0, std::ptr::null(), set.as_mut_ptr()) },
                0
            );
            // SAFETY: zeroed sigset_t is valid; pthread_sigmask supplies the current bits.
            unsafe { set.assume_init() }
        }
        fn blocked(set: &libc::sigset_t, signal: i32) -> bool {
            // SAFETY: the initialized set outlives the signal-membership query.
            unsafe { libc::sigismember(set, signal) == 1 }
        }
        let before = current();
        let mut previous_limit = std::mem::MaybeUninit::<libc::rlimit>::zeroed();
        // SAFETY: getrlimit initializes the writable output structure.
        assert_eq!(
            unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, previous_limit.as_mut_ptr()) },
            0
        );
        // SAFETY: getrlimit initialized the output structure.
        let previous_limit = unsafe { previous_limit.assume_init() };
        let no_files = libc::rlimit {
            rlim_cur: 0,
            rlim_max: previous_limit.rlim_max,
        };
        // SAFETY: the initialized limit remains borrowed through setrlimit.
        assert_eq!(
            unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &no_files) },
            0
        );
        let failed = super::Signals::open();
        // SAFETY: the saved limit remains borrowed through setrlimit.
        assert_eq!(
            unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &previous_limit) },
            0
        );
        assert!(matches!(failed, Err(error) if error.raw_os_error() == Some(libc::EMFILE)));
        for signal in [libc::SIGINT, libc::SIGTERM] {
            assert_eq!(blocked(&current(), signal), blocked(&before, signal));
        }
        let signals = super::Signals::open().unwrap();
        assert!(matches!(super::Signals::open(), Err(error)
            if error.kind() == std::io::ErrorKind::AlreadyExists));
        for signal in [libc::SIGINT, libc::SIGTERM] {
            assert!(blocked(&current(), signal));
            super::interrupt(signal).unwrap();
        }
        drop(signals);
        super::interrupt(libc::SIGTERM).unwrap();
        for signal in [libc::SIGINT, libc::SIGTERM] {
            assert!(blocked(&current(), signal));
        }
        let next = super::Signals::open().unwrap();
        let mut queued = [next.take().unwrap().unwrap(), next.take().unwrap().unwrap()];
        queued.sort();
        assert_eq!(queued, [libc::SIGINT, libc::SIGTERM]);
        assert_eq!(next.take().unwrap(), None);
        drop(next);
    }

    #[test]
    fn pidfd_status_preserves_exit_signal_and_core_dump_fields() {
        use std::os::unix::process::ExitStatusExt;
        let exited = super::child_status(libc::CLD_EXITED, 125).unwrap();
        assert_eq!(exited.code(), Some(125));
        assert_eq!(exited.signal(), None);
        let killed = super::child_status(libc::CLD_KILLED, libc::SIGKILL).unwrap();
        assert_eq!(killed.signal(), Some(libc::SIGKILL));
        assert!(!killed.core_dumped());
        let dumped = super::child_status(libc::CLD_DUMPED, libc::SIGSEGV).unwrap();
        assert_eq!(dumped.signal(), Some(libc::SIGSEGV));
        assert!(dumped.core_dumped());
        assert!(super::child_status(libc::CLD_STOPPED, libc::SIGSTOP).is_err());
    }

    /// Group IDs 0 and 1, which `kill` and `waitpid` read as the caller's
    /// group and every process once negated, and IDs past `pid_t` are
    /// refused before any call.
    #[test]
    fn group_ids_below_two_are_refused() {
        for refused in [0, 1, u32::MAX] {
            let error = group_id(refused).expect_err("the ID is refused");
            assert_eq!(error.raw_os_error(), Some(libc::EINVAL), "{refused}");
        }
        assert_eq!(group_id(2).expect("the ID is admitted"), 2);
    }

    /// One `linux_dirent64` record holding `name`, padded to `length`.
    fn record(name: &[u8], length: u16) -> Vec<u8> {
        let mut record = vec![0; 19];
        record[16..18].copy_from_slice(&length.to_ne_bytes());
        record.extend_from_slice(name);
        record.resize(usize::from(length), 0);
        record
    }

    /// Padded records decode in order; a record whose length is too small
    /// or runs past the buffer, or whose name has no NUL, ends the names
    /// instead of reading outside its record.
    #[test]
    fn records_decode_and_a_malformed_record_ends_the_names() {
        let mut buffer = record(b"a\0", 24);
        buffer.extend(record(b"bcd\0", 32));
        assert_eq!(names(&buffer).collect::<Vec<_>>(), [&b"a"[..], b"bcd"]);
        let mut zero = record(b"a\0", 24);
        zero[16..18].copy_from_slice(&0u16.to_ne_bytes());
        for malformed in [
            zero,
            record(b"a\0", 18),
            record(b"a\0", 24)[..20].to_vec(),
            record(b"abcde", 24),
        ] {
            assert_eq!(names(&malformed).count(), 0, "{malformed:?}");
        }
    }

    /// The listing call reports the kernel's error: a regular file is no
    /// directory.
    #[test]
    fn a_listing_of_a_regular_file_fails_with_enotdir() {
        let file = File::open(std::env::current_exe().expect("the test has a path"))
            .expect("the test executable opens");
        let error = entries(&file, &mut [0; 256]).expect_err("a file lists no entries");
        assert_eq!(error.raw_os_error(), Some(libc::ENOTDIR));
    }
}

#[cfg(test)]
mod controller_limit_tests {
    use super::*;
    #[test]
    fn a_controller_raises_its_soft_file_limit_before_a_bounded_write() {
        const CHILD: &str = "CAMPAIGN_CONTROLLER_FILE_LIMIT_TEST";
        if std::env::var_os(CHILD).is_some() {
            let limit = libc::rlimit {
                rlim_cur: 4096,
                rlim_max: 65536,
            };
            // SAFETY: limit is initialized storage for one rlimit that outlives the call.
            assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &limit) }, 0);
            assert_eq!(controller_file_limit().unwrap(), 65536);
            let case = crate::store::fixture::Case::new();
            let store = crate::store::Store::open(&case.state).unwrap();
            store
                .create_once(
                    store.root(),
                    &crate::store::Name::new("copy").unwrap(),
                    &vec![b'x'; 32768],
                )
                .unwrap();
            return;
        }
        let _processes = crate::store::fixture::processes();
        use std::os::unix::process::CommandExt;
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "sys::controller_limit_tests::a_controller_raises_its_soft_file_limit_before_a_bounded_write"])
            .process_group(0).env(CHILD, "1").output().unwrap();
        assert!(
            output.status.success(),
            "{:?}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
