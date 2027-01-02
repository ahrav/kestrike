//! The two runs of the tools binary (`measure-tape tape`, `measure-judge samples`) under the command's limit. Both run from one sealed image of the binary, and the image's digest is the run's `tools_sha256`. A separate thread reads each run's output, so the command's thread reads its clock and kills the tool while a read of the pipe stays blocked. The module also sets the two signal dispositions that the runs' error paths rest on: `SIGXFSZ` ignored and `SIGCHLD` at its default. [`Pinned`] holds the judge's copy of the targets file, a second sealed memory file whose digest, read back through the sealed descriptor, is the run's `targets_sha256`.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, PipeReader, PipeWriter, Read, Seek, SeekFrom, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TrySendError};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::inputs::Inputs;
use super::tape::Tape;

pub(crate) const TAPE: &str = "cell-tape";
pub(crate) const MEASURES: &str = "cell-measures";
pub(crate) const POLL: Duration = Duration::from_millis(5);
/// A `Child`'s `Watched::wait` makes at most `REAPS` exit checks, one `POLL` apart.
const REAPS: u32 = 2_000;
const BLOCK: usize = 1 << 16;
pub(crate) const MEASURES_BYTES: u64 = 1 << 16;

pub(crate) type Clock<'c> = (&'c mut dyn FnMut() -> Option<u64>, u64);

/// The most bytes of a tools binary that the image holds.
pub(crate) const IMAGE_BYTES: u64 = 1 << 30;
const SEALS: libc::c_int =
    libc::F_SEAL_WRITE | libc::F_SEAL_GROW | libc::F_SEAL_SHRINK | libc::F_SEAL_SEAL;

/// `File` indicates that the tools path failed validation: pinning requires a regular file with an execute bit, ELF magic, and owner and mode satisfying [`supplied`]. `Image` identifies the sealed-copy step that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unpinned {
    File,
    Image(String),
}

/// `Tools` holds a copy of the tools binary in an anonymous memory file whose seals refuse every write, growth and shrinking through any descriptor, with the digest read back through the sealed descriptor. A child starts from that descriptor's `/proc/self/fd` path, so every child runs the bytes the digest names while the `Tools` lives. `source` stays open on the operator's file for `unchanged`.
pub(crate) struct Tools {
    image: File,
    source: File,
    sha256: String,
}

/// `limits_as_errors` sets this process to ignore `SIGXFSZ`, so a write that meets the process's file size limit returns `EFBIG` to its caller and the kernel ends no process for it. Every child inherits the disposition, the two tools among them.
pub(crate) fn limits_as_errors() -> Result<(), String> {
    // SAFETY: `SIG_IGN` installs no handler, so the call runs no code of this process in a signal's context; it changes the disposition of `SIGXFSZ` alone. The standard library has no call that sets a disposition.
    match unsafe { libc::signal(libc::SIGXFSZ, libc::SIG_IGN) } {
        libc::SIG_ERR => Err(format!(
            "SIGXFSZ stays as it was: {:?}",
            io::Error::last_os_error().kind()
        )),
        _ => Ok(()),
    }
}

/// `children_awaited` sets the disposition of `SIGCHLD` to its default. Under an inherited `SIG_IGN` the kernel reaps a child at its exit, so the child's number can pass to another process ahead of a kill by that number. Under the default a child of this process keeps its number from its exit until this process waits for it.
pub(crate) fn children_awaited() -> Result<(), String> {
    // SAFETY: `SIG_DFL` installs no handler, so the call runs no code of this process in a signal's context; it changes the disposition of `SIGCHLD` alone. The standard library has no call that sets a disposition.
    match unsafe { libc::signal(libc::SIGCHLD, libc::SIG_DFL) } {
        libc::SIG_ERR => Err(format!(
            "SIGCHLD stays as it was: {:?}",
            io::Error::last_os_error().kind()
        )),
        _ => Ok(()),
    }
}

/// `Printed` writes directly to descriptor 1, so `flush` returns `Ok(())`. `Printed::write` propagates kernel errors, including `EBADF` when descriptor 1 is open read-only. In a harness, where descriptor 1 carries libtest's writes alone, the bytes go to libtest's capture and the write returns their count.
pub(crate) struct Printed;

/// Capture receives text with invalid UTF-8 replaced by `U+FFFD`. When `said::kept` returns `true`, callers report the original byte count.
fn harnessed(bytes: &[u8]) -> bool {
    super::said::kept(format_args!("{}", String::from_utf8_lossy(bytes)))
}

impl Write for Printed {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if harnessed(bytes) {
            return Ok(bytes.len());
        }
        // SAFETY: `bytes` is readable for `bytes.len()` bytes through the call, and `write` reads that range alone.
        let written =
            unsafe { libc::write(libc::STDOUT_FILENO, bytes.as_ptr().cast(), bytes.len()) };
        usize::try_from(written).map_err(|_| io::Error::last_os_error())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `window` returns a deadline in microseconds from one clock reading. It returns `None` if the reading is unavailable, converting `limit_s` to microseconds overflows, or adding that duration to the reading overflows.
pub(crate) fn window(clock: &mut dyn FnMut() -> Option<u64>, limit_s: u64) -> Option<u64> {
    clock()?.checked_add(limit_s.checked_mul(1_000_000)?)
}

/// Each uncaptured write calls [`written_within`] on descriptor 1. Any event on the first poll, including a hangup or descriptor error, sends the call directly to the write attempt. If the first poll reports zero events, the call starts its own [`window`] of `limit_s` seconds. An unavailable window or a later post-poll clock reading of `None` or at or beyond the deadline causes the call to return `TimedOut` before writing. A write that starts within the window can block past the deadline.
pub(crate) struct PrintedWithin<'c> {
    pub(crate) clock: &'c mut dyn FnMut() -> Option<u64>,
    pub(crate) limit_s: u64,
}

impl Write for PrintedWithin<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if harnessed(bytes) {
            return Ok(bytes.len());
        }
        written_within(libc::STDOUT_FILENO, bytes, self.clock, self.limit_s)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// `written_within` attempts one write of up to `PIPE_BUF` bytes after a poll of `out` reports any event, including a hangup or descriptor error. A first-poll event leads directly to the attempt. If the first poll reports zero events, one [`window`] of `limit_s` seconds covers all later polls. `written_within` checks `clock` after each later poll, even one reporting an event, and returns `TimedOut` before writing if `clock` returns `None` or reaches or passes the deadline. `written_within` propagates `poll` errors other than `EINTR`. Another writer can consume pipe capacity between the poll and the write, so a write to a blocking `out` can wait past the deadline.
pub(crate) fn written_within(
    out: libc::c_int,
    bytes: &[u8],
    clock: &mut dyn FnMut() -> Option<u64>,
    limit_s: u64,
) -> io::Result<usize> {
    let most = &bytes[..bytes.len().min(libc::PIPE_BUF)];
    if !polled(out, libc::POLLOUT, Duration::ZERO)? {
        let limit_us = window(clock, limit_s).ok_or(io::ErrorKind::TimedOut)?;
        loop {
            let ready = polled(out, libc::POLLOUT, POLL)?;
            if !clock().is_some_and(|now| now < limit_us) {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if ready {
                break;
            }
        }
    }
    // SAFETY: `most` is readable for `most.len()` bytes through the call, and `write` reads that range alone.
    let written = unsafe { libc::write(out, most.as_ptr().cast(), most.len()) };
    usize::try_from(written).map_err(|_| io::Error::last_os_error())
}

/// `memory_file` asks `create` for a memory file that admits seals and carries the execute right. A kernel that does not know `MFD_EXEC` refuses the flag with `EINVAL` and gives every memory file that right, so `create` is called once more without the flag; any other refusal is returned as it is.
pub(crate) fn memory_file(
    mut create: impl FnMut(libc::c_uint) -> io::Result<File>,
) -> io::Result<File> {
    let flags = libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING;
    match create(flags | libc::MFD_EXEC) {
        Err(error) if error.raw_os_error() == Some(libc::EINVAL) => create(flags),
        created => created,
    }
}

/// `anonymous` is the kernel's `memfd_create` under the image's name.
pub(crate) fn anonymous(flags: libc::c_uint) -> io::Result<File> {
    // SAFETY: The name is a NUL-terminated literal, and the call reads no other memory of this process.
    let descriptor = unsafe { libc::memfd_create(c"cell-tools".as_ptr(), flags) };
    if descriptor < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `descriptor` is open, and this function is the only owner of it.
    Ok(File::from(unsafe { OwnedFd::from_raw_fd(descriptor) }))
}

/// `sealed` adds the image's seals to `image` and reads them back: `Ok` means the kernel reports every one of them set.
///
/// Each `fcntl` call passes a third argument of the width of `unsigned long`, which musl's
/// wrapper reads from its variable arguments for every command.
fn sealed(image: &File) -> io::Result<()> {
    let (added, unused) = (
        libc::c_ulong::from(SEALS.cast_unsigned()),
        0 as libc::c_ulong,
    );
    // SAFETY: `image` holds its descriptor open across both calls, and `fcntl` with these commands reads and writes no memory of this process.
    let seals = unsafe {
        match libc::fcntl(image.as_raw_fd(), libc::F_ADD_SEALS, added) {
            0 => libc::fcntl(image.as_raw_fd(), libc::F_GET_SEALS, unused),
            refused => refused,
        }
    };
    match seals {
        seals if seals < 0 => Err(io::Error::last_os_error()),
        seals if seals & SEALS == SEALS => Ok(()),
        _ => Err(io::ErrorKind::PermissionDenied.into()),
    }
}

pub(crate) fn supplied(owner: u32, mode: u32, caller: u32) -> bool {
    (owner == 0 || owner == caller) && mode & 0o022 == 0
}

/// `imaged` uses one metadata snapshot to check `source`. It requires a regular file with an execute bit and an owner and mode that satisfy [`supplied`] for the effective UID. Failed eligibility checks return `Unpinned::File`. On success, `imaged` returns a sealed, executable ELF-magic copy of at most `IMAGE_BYTES` bytes in a memory file from `create`, plus the digest of the sealed bytes. A failed ELF magic check returns `Unpinned::File`.
pub(crate) fn imaged(
    mut source: &File,
    create: impl FnMut(libc::c_uint) -> io::Result<File>,
) -> Result<(File, String), Unpinned> {
    let refused = |what: String| Unpinned::Image(format!("the tools image: {what}"));
    let step =
        |name: &'static str| move |error: io::Error| refused(format!("{name}: {:?}", error.kind()));
    let above = || refused(format!("the binary is above {IMAGE_BYTES} bytes"));
    let status = source.metadata().map_err(step("copy"))?;
    // SAFETY: The `geteuid` contract permits an unconditional call.
    let caller = unsafe { libc::geteuid() };
    let executable = status.is_file() && status.mode() & 0o111 != 0;
    if !(executable && supplied(status.uid(), status.mode(), caller)) {
        return Err(Unpinned::File);
    }
    if status.len() > IMAGE_BYTES {
        return Err(above());
    }
    let mut image = memory_file(create).map_err(step("memfd_create"))?;
    source.seek(SeekFrom::Start(0)).map_err(step("copy"))?;
    let copied = io::copy(&mut source.take(IMAGE_BYTES + 1), &mut image).map_err(step("copy"))?;
    if copied > IMAGE_BYTES {
        return Err(above());
    }
    sealed(&image).map_err(step("seal"))?;
    let meta = image.metadata().map_err(step("read"))?;
    if meta.len() != copied || meta.mode() & 0o111 == 0 {
        return Err(refused("its size or its execute right".to_owned()));
    }
    let mut magic = [0u8; 4];
    if image.read_exact_at(&mut magic, 0).is_err() || &magic != b"\x7fELF" {
        return Err(Unpinned::File);
    }
    let sha256 = sha256_at(&image, meta.len()).map_err(step("read"))?;
    Ok((image, sha256))
}

impl Tools {
    /// The open descriptor fixes the source of the pinned image even if `path` is replaced during copying.
    pub(crate) fn pinned(path: &Path) -> Result<Self, Unpinned> {
        let source = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
            .map_err(|_| Unpinned::File)?;
        let (image, sha256) = imaged(&source, anonymous)?;
        Ok(Self {
            image,
            source,
            sha256,
        })
    }

    pub(crate) fn sha256(&self) -> &str {
        &self.sha256
    }

    /// The sealed image: the one descriptor of this process that names it.
    #[cfg(test)]
    pub(crate) fn image(&self) -> &File {
        &self.image
    }

    fn path(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.image.as_raw_fd()))
    }

    /// Reads the operator's file again through the descriptor the image was copied from, under `clock`. A file whose length is not the image's is refused with no byte of it read. The hash then reads at most the image's length plus one byte, with a clock reading ahead of each block. `Err` names one of three ends: the file changed and stayed changed since the copy, a read of it failed, or the clock reached the limit.
    pub(crate) fn unchanged(&self, (clock, limit_us): Clock<'_>) -> Result<(), String> {
        let changed = || "the tools binary changed behind its digest".to_owned();
        let unread =
            |error: io::Error| format!("the tools binary: its recheck: {:?}", error.kind());
        let pinned = self.image.metadata().map_err(unread)?.len();
        if self.source.metadata().map_err(unread)?.len() != pinned {
            return Err(changed());
        }
        let mut source = &self.source;
        source.seek(SeekFrom::Start(0)).map_err(unread)?;
        let mut timely = || clock().is_some_and(|now| now < limit_us);
        match sha256_within(source, pinned, &mut timely).map_err(unread)? {
            Hashed::Whole(now) if now == self.sha256 => Ok(()),
            Hashed::Whole(_) | Hashed::Longer => Err(changed()),
            Hashed::Late => Err("the tools binary: its recheck reached the limit".to_owned()),
        }
    }
}

/// `Pinned` keeps a sealed copy of the bytes it is given readable through [`Pinned::path`] for its lifetime. Its SHA-256 digest covers the bytes read back from that copy.
pub(crate) struct Pinned {
    copy: File,
    sha256: String,
}

impl Pinned {
    pub(crate) fn of(bytes: &[u8]) -> io::Result<Self> {
        Self::written(memory_file(anonymous)?, bytes)
    }

    /// `copy` must admit seals. `written` writes at `copy`'s current offset, or at its end in append mode. Appending to a nonempty `copy` makes its length exceed `bytes.len()`, so [`Pinned::sealed_as`] returns `InvalidData`.
    pub(crate) fn written(mut copy: File, bytes: &[u8]) -> io::Result<Self> {
        copy.write_all(bytes)?;
        Self::sealed_as(copy, bytes)
    }

    /// `sealed_as` seals `copy` and returns `InvalidData` before reading its contents if its length differs from `bytes.len()`. For equal lengths, it hashes the sealed copy at explicit offsets from 0 to its checked length, whatever offset another handle of the open file sets. A SHA-256 mismatch returns `InvalidData`; on success, `Pinned` keeps the sealed copy and its checked digest.
    pub(crate) fn sealed_as(copy: File, bytes: &[u8]) -> io::Result<Self> {
        sealed(&copy)?;
        let length = copy.metadata()?.len();
        if u64::try_from(bytes.len()).ok() != Some(length) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let sha256 = sha256_at(&copy, length)?;
        if sha256 != sha256_of(bytes) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self { copy, sha256 })
    }

    pub(crate) fn moved(text: String) -> io::Result<Self> {
        let copy = memory_file(anonymous)?;
        Self::moved_into(copy, text.into_bytes(), PIECE, &mut |_, _| ())
    }

    /// Writing the suffix at its original offset preserves byte order while `bytes` releases each copied suffix. After each `shrink_to_fit`, `moved` receives `copy` and the actual remaining capacity. Success guarantees that the sealed copy matches the input length and SHA-256.
    pub(crate) fn moved_into(
        copy: File,
        mut bytes: Vec<u8>,
        piece: usize,
        moved: &mut dyn FnMut(&File, usize),
    ) -> io::Result<Self> {
        let (length, digest) = (bytes.len() as u64, sha256_of(&bytes));
        while !bytes.is_empty() {
            let at = bytes.len().saturating_sub(piece.max(1));
            copy.write_all_at(&bytes[at..], at as u64)?;
            bytes.truncate(at);
            bytes.shrink_to_fit();
            moved(&copy, bytes.capacity());
        }
        drop(bytes);
        sealed(&copy)?;
        let sha256 = sha256_at(&copy, length)?;
        if copy.metadata()?.len() != length || sha256 != digest {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Self { copy, sha256 })
    }

    pub(crate) fn mapped(&self) -> io::Result<Mapped> {
        let length = usize::try_from(self.copy.metadata()?.len())
            .map_err(|_| io::Error::from(io::ErrorKind::FileTooLarge))?;
        if length == 0 {
            let start = std::ptr::null();
            return Ok(Mapped { start, length });
        }
        let (protection, flags) = (libc::PROT_READ, libc::MAP_PRIVATE);
        let descriptor = self.copy.as_raw_fd();
        // SAFETY: `self.copy` keeps `descriptor` open during `mmap`, and the null address lets the kernel choose the mapping address.
        let start = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                protection,
                flags,
                descriptor,
                0,
            )
        };
        if start == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        let start = start.cast_const().cast();
        Ok(Mapped { start, length })
    }

    /// The copy's path under this process's number in `/proc`, which a child of this process opens after its `execve` closed the descriptor.
    pub(crate) fn path(&self) -> PathBuf {
        let (process, descriptor) = (std::process::id(), self.copy.as_raw_fd());
        PathBuf::from(format!("/proc/{process}/fd/{descriptor}"))
    }

    pub(crate) fn sha256(&self) -> &str {
        &self.sha256
    }
}

const PIECE: usize = 1 << 26;

/// `start` addresses `length` readable bytes that [`Pinned::mapped`] mapped from a sealed copy, and is null where `length` is 0.
pub(crate) struct Mapped {
    start: *const u8,
    length: usize,
}

impl std::ops::Deref for Mapped {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        if self.length == 0 {
            return &[];
        }
        // SAFETY: `start` addresses a mapping of `length` readable bytes that stands until this value drops, and the mapped file is sealed against writes, growth and shrinking, so the bytes stay initialized and unchanged.
        unsafe { std::slice::from_raw_parts(self.start, self.length) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        if self.length > 0 {
            // SAFETY: the range is the mapping this value owns, and a borrow of its bytes ends before the drop.
            unsafe { libc::munmap(self.start.cast_mut().cast(), self.length) };
        }
    }
}

pub(crate) fn hex(digest: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(digest.len() * 2);
    for &byte in digest {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    text
}

/// What `sha256_within` read: the digest of a whole file, a file that holds more than the bound, or a clock that refused a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Hashed {
    Whole(String),
    Longer,
    Late,
}

/// `sha256_within` hashes `file` from its position to its end. It asks `timely` ahead of each block and returns `Late` at the first refusal. It reads at most `bound` bytes and one more, and returns `Longer` where that last byte exists.
pub(crate) fn sha256_within(
    mut file: &File,
    bound: u64,
    timely: &mut dyn FnMut() -> bool,
) -> io::Result<Hashed> {
    let (mut hasher, mut block, mut left) = (Sha256::new(), vec![0; BLOCK], bound);
    loop {
        if !timely() {
            return Ok(Hashed::Late);
        }
        let most = usize::try_from(left.saturating_add(1)).map_or(BLOCK, |most| most.min(BLOCK));
        let read = match file.read(&mut block[..most]) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            read => read?,
        };
        match read as u64 {
            0 => return Ok(Hashed::Whole(hex(&hasher.finalize()))),
            read if read > left => return Ok(Hashed::Longer),
            read => left -= read,
        }
        hasher.update(&block[..read]);
    }
}

/// `sha256_through` is the digest of `file` from its position to its end, with no bound and no clock.
pub(crate) fn sha256_through(file: &File) -> io::Result<String> {
    match sha256_within(file, u64::MAX, &mut || true)? {
        Hashed::Whole(digest) => Ok(digest),
        Hashed::Longer | Hashed::Late => Err(io::ErrorKind::FileTooLarge.into()),
    }
}

/// `sha256_at` hashes the first `length` bytes of `file` at explicit offsets starting at 0 and keeps the file offset that its handles share. A premature end of the file returns `UnexpectedEof`. When `length` is 0, `sha256_at` probes a read at offset 0: a read error propagates, and a successful probe yields the empty input's digest.
fn sha256_at(file: &File, length: u64) -> io::Result<String> {
    sha256_read_at(|block, at| file.read_at(block, at), length)
}

/// `sha256_read_at` implements [`sha256_at`] using `read` as a positional reader. It retries `Interrupted` even when `length` is 0. Before `length`, a zero-byte read yields `UnexpectedEof`; after a positive short read, hashing resumes at the next unread byte.
pub(crate) fn sha256_read_at(
    mut read: impl FnMut(&mut [u8], u64) -> io::Result<usize>,
    length: u64,
) -> io::Result<String> {
    let (mut hasher, mut block, mut at) = (Sha256::new(), vec![0; BLOCK], 0);
    loop {
        let most = usize::try_from(length - at).map_or(BLOCK, |left| left.min(BLOCK));
        let taken = match read(&mut block[..most.max(1)], at) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Ok(0) if at < length => return Err(io::ErrorKind::UnexpectedEof.into()),
            taken => taken?.min(most),
        };
        hasher.update(&block[..taken]);
        at += taken as u64;
        if at >= length {
            return Ok(hex(&hasher.finalize()));
        }
    }
}

pub(crate) fn built() -> io::Result<String> {
    sha256_through(&File::open("/proc/self/exe")?)
}

pub(crate) fn sha256_of(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

/// `Quiet` means the turn moved no byte and did not see the pipe's end. `Staged` means the stage received the entire block. `Over` means the block exceeded the remaining byte budget. `Ended` means every writer has closed the pipe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Output {
    Quiet,
    Staged,
    Over,
    Ended,
}

/// `piped` sets the reader's non-blocking flag and preserves the writer's flags. After `poll` reports readiness, a read from an empty pipe returns `WouldBlock` while a writer remains open and returns EOF after the last writer closes. A writer can hold the pipe lock across a stalled copy, so `read_apart` isolates the lock wait on the reading thread.
pub(crate) fn piped() -> io::Result<(PipeReader, PipeWriter)> {
    let (pipe, out) = io::pipe()?;
    // SAFETY: `pipe` holds its descriptor open across both calls, and `fcntl` with these commands reads and sets the descriptor's status flags and touches no memory of this process. `PipeReader` has no call that sets them.
    let set = unsafe {
        match libc::fcntl(pipe.as_raw_fd(), libc::F_GETFL) {
            flags if flags < 0 => flags,
            flags => libc::fcntl(pipe.as_raw_fd(), libc::F_SETFL, flags | libc::O_NONBLOCK),
        }
    };
    match set {
        set if set < 0 => Err(io::Error::last_os_error()),
        _ => Ok((pipe, out)),
    }
}

/// `readable` returns `Ok(true)` for any event reported by `poll`, including a pipe hangup, and `Ok(false)` for a `POLL` timeout and for a `poll` that a signal interrupted.
pub(crate) fn readable(pipe: &PipeReader) -> io::Result<bool> {
    polled(pipe.as_raw_fd(), libc::POLLIN, POLL)
}

pub(crate) fn poll_ms(wait: Duration) -> libc::c_int {
    let whole = wait.as_millis();
    let part = u128::from(!wait.subsec_nanos().is_multiple_of(1_000_000));
    libc::c_int::try_from(whole + part).unwrap_or(libc::c_int::MAX)
}

/// `polled` returns `Ok(true)` for any reported event, including a hangup or descriptor error. A timeout of `wait` or `EINTR` yields `Ok(false)`; other `poll` failures propagate.
pub(crate) fn polled(
    descriptor: libc::c_int,
    events: libc::c_short,
    wait: Duration,
) -> io::Result<bool> {
    let mut polled = libc::pollfd {
        fd: descriptor,
        events,
        revents: 0,
    };
    // SAFETY: `&mut polled` provides one writable `pollfd` for the duration of the call, matching `nfds = 1`.
    let ready = unsafe { libc::poll(&mut polled, 1, poll_ms(wait)) };
    match (ready, io::Error::last_os_error()) {
        (-1, error) if error.kind() == io::ErrorKind::Interrupted => Ok(false),
        (-1, error) => Err(error),
        (ready, _) => Ok(ready > 0),
    }
}

/// `drained` moves one block of the child's output from the non-blocking `pipe` to `stage` and subtracts its length from `left`. A block longer than `left` returns `Over` and leaves `stage` unchanged. It makes one `poll` and at most one read and retries neither: a poll with nothing ready, an interrupted poll or read, and a read that finds no byte behind a positive poll each return `Quiet`. The reader of `read_apart` calls it again at once behind a `Quiet`, whether or not the capture's thread took that `Quiet`, and behind a `Staged` only once the capture's thread has taken it, which that thread follows with a clock reading. At the pipe's end it returns `Ended` at once, so its caller reads the clock with no wait behind that end.
pub(crate) fn drained(
    pipe: &mut PipeReader,
    stage: &mut File,
    left: &mut u64,
) -> io::Result<Output> {
    if !readable(pipe)? {
        return Ok(Output::Quiet);
    }
    let mut block = vec![0; BLOCK];
    let idle = |error: &io::Error| {
        let kind = error.kind();
        kind == io::ErrorKind::Interrupted || kind == io::ErrorKind::WouldBlock
    };
    let read = match pipe.read(&mut block) {
        Err(error) if idle(&error) => return Ok(Output::Quiet),
        read => read?,
    };
    match read {
        0 => Ok(Output::Ended),
        read if read as u64 > *left => Ok(Output::Over),
        read => {
            stage.write_all(&block[..read])?;
            *left -= read as u64;
            Ok(Output::Staged)
        }
    }
}

fn over(name: &str, budget: u64) -> String {
    format!("{name}: printed more than {budget} bytes")
}

fn unread(name: &str, error: &io::Error) -> String {
    format!("{name}: its output: {:?}", error.kind())
}

pub(crate) fn until(now: Option<u64>, limit_us: u64) -> Duration {
    now.map_or(Duration::ZERO, |now| {
        Duration::from_micros(limit_us.saturating_sub(now))
    })
}

/// `turn` rules on one turn of the capture, in this order. A wait error is returned first, an `Over` output's budget error second and an output error third; each of the three is returned whether or not the turn is `timely`. A `timely` turn that read the pipe's end and the child's exit ends the capture: it returns the exit code, or an error for a child that a signal ended. Every other `timely` turn requests another one. That includes a `Quiet` or `Staged` turn behind the child's exit, since a process that inherited the pipe may still write, and a turn at the pipe's end that read the child as running. A turn that is not `timely` names what it read at the limit: a child still running, a child that exited while the turn read no end of its output, or a child that exited with its output at its end.
pub(crate) fn turn(
    (name, budget): (&str, u64),
    output: io::Result<Output>,
    waited: io::Result<Option<ExitStatus>>,
    timely: bool,
) -> Result<Option<i32>, String> {
    match (output, waited) {
        (_, Err(error)) => Err(format!("{name}: its wait: {:?}", error.kind())),
        (Ok(Output::Over), _) => Err(over(name, budget)),
        (Err(error), _) => Err(unread(name, &error)),
        (Ok(Output::Ended), Ok(Some(status))) if timely => {
            (status.code().map(Some)).ok_or_else(|| format!("{name}: ended by a signal"))
        }
        (Ok(_), Ok(_)) if timely => Ok(None),
        (Ok(Output::Ended), Ok(Some(_))) => Err(format!("{name}: ended at or past the limit")),
        (Ok(_), Ok(Some(_))) => Err(format!(
            "{name}: exited with the end of its output unread at or past the limit"
        )),
        (Ok(_), Ok(None)) => Err(format!("{name}: unfinished at the limit")),
    }
}

/// After the child's output ends, the capture uses `pause(most)` between exit checks. `wait` returns `Ok(None)` for a
/// child that still runs when its bounded exit checks end.
pub(crate) trait Watched {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>>;

    fn pause(&mut self, most: Duration);

    fn kill(&mut self) -> io::Result<()>;

    fn wait(&mut self) -> io::Result<Option<ExitStatus>>;
}

impl Watched for Child {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        Child::try_wait(self)
    }

    fn pause(&mut self, most: Duration) {
        std::thread::sleep(most);
    }

    fn kill(&mut self) -> io::Result<()> {
        Child::kill(self)
    }

    fn wait(&mut self) -> io::Result<Option<ExitStatus>> {
        exited_within(self, REAPS)
    }
}

/// `exited_within` returns the child's exit status, or `Ok(None)` after `checks` exit checks, one `POLL` apart, each
/// find it running.
pub(crate) fn exited_within(child: &mut Child, checks: u32) -> io::Result<Option<ExitStatus>> {
    for check in 0..checks {
        if check > 0 {
            std::thread::sleep(POLL);
        }
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
    }
    Ok(None)
}

/// `watched` passes `min(POLL, latest left() result)` to `output` and `pause`. Even at zero remaining time, `watched` polls `output` and checks the child before evaluating the deadline. After `Output::Ended`, `pause` spaces further exit checks. On a capture error, `watched` calls `stopped` only if the last `try_wait` returned `Ok(None)`.
pub(crate) fn watched(
    named: (&str, u64),
    child: &mut dyn Watched,
    mut output: impl FnMut(Duration) -> io::Result<Output>,
    mut left: impl FnMut() -> Duration,
) -> Result<i32, String> {
    let mut now = left();
    let (seen, running) = loop {
        let output = output(POLL.min(now));
        let ended = matches!(output, Ok(Output::Ended));
        let waited = child.try_wait();
        let running = matches!(waited, Ok(None));
        now = left();
        if let Some(seen) = turn(named, output, waited, !now.is_zero()).transpose() {
            break (seen, running);
        }
        if ended {
            child.pause(POLL.min(now));
            now = left();
        }
    };
    match seen {
        Err(error) if running => Err(stopped(error, child)),
        seen => seen,
    }
}

pub(crate) type Reading = Box<dyn FnOnce() + Send>;

pub(crate) fn threaded(reading: Reading) -> io::Result<()> {
    std::thread::Builder::new().spawn(reading).map(drop)
}

pub(crate) fn heard(results: &Receiver<io::Result<Output>>, most: Duration) -> io::Result<Output> {
    match results.recv_timeout(most) {
        Ok(output) => output,
        Err(RecvTimeoutError::Timeout) => Ok(Output::Quiet),
        Err(RecvTimeoutError::Disconnected) => Err(io::ErrorKind::BrokenPipe.into()),
    }
}

/// After `start` succeeds, `read_apart` gates the first `read` on `child` returning so `child` can close the pipe writer first. The reader offers `Quiet` without blocking, waits for receipt of `Staged` before reading again, and exits when a send detects receiver disconnection or delivers a terminal result.
pub(crate) fn read_apart<C: Watched>(
    (name, budget): (&str, u64),
    mut read: impl FnMut() -> io::Result<Output> + Send + 'static,
    start: impl FnOnce(Reading) -> io::Result<()>,
    child: impl FnOnce() -> Result<C, String>,
    left: impl FnMut() -> Duration,
) -> Result<i32, String> {
    let (turns, results) = mpsc::sync_channel(0);
    let (launched, launch) = mpsc::channel::<()>();
    let reading = move || {
        let _ = launch.recv();
        loop {
            let output = read();
            let gone = match output {
                Ok(Output::Quiet) => {
                    let quiet = turns.try_send(Ok(Output::Quiet));
                    matches!(quiet, Err(TrySendError::Disconnected(_)))
                }
                output => {
                    let last = !matches!(output, Ok(Output::Staged));
                    turns.send(output).is_err() || last
                }
            };
            if gone {
                break;
            }
        }
    };
    start(Box::new(reading)).map_err(|error| unread(name, &error))?;
    let child = child();
    drop(launched);
    let mut child = child?;
    let mut ended = false;
    let output = |most| {
        if ended {
            return Ok(Output::Ended);
        }
        let output = heard(&results, most);
        ended = matches!(output, Ok(Output::Ended));
        output
    };
    watched((name, budget), &mut child, output, left)
}

/// `stopped` ends a child that the capture's last turn read as running, and returns `error` with what the ending left unknown. Behind a kill that the kernel accepted it waits for the child within the bound of `Watched::wait`, and names a wait that failed and a child that still runs at that bound. Behind a kill that was refused the child may run on, so `stopped` makes no wait that can sleep: it reads the child's state once and names the refusal with that reading.
pub(crate) fn stopped(error: String, child: &mut dyn Watched) -> String {
    let Err(refused) = child.kill() else {
        return match child.wait() {
            Ok(Some(_)) => error,
            Ok(None) => format!("{error}; it still runs behind its kill"),
            Err(lost) => format!("{error}; its wait behind the kill: {:?}", lost.kind()),
        };
    };
    let left = match child.try_wait() {
        Ok(Some(_)) => "it has exited since".to_owned(),
        Ok(None) => "it still runs".to_owned(),
        Err(lost) => format!("its wait: {:?}", lost.kind()),
    };
    format!("{error}; no kill reached it ({:?}): {left}", refused.kind())
}

/// Runs the sealed image of `tools` with `inputs.top` and `words`, and returns its exit code with its standard output. `inputs.tools` names the operator's file in a refused start and is not opened. When the capture ends in an error and last read the child as running, it sends the child a kill; the limit, an output past `budget` bytes and an output error each end it so. It waits for the child only behind a kill that the kernel accepted, within the bound of `Watched::wait`. `Err` names a refused kill, a failed wait or a child that still runs at that bound, and a child whose kill was refused or that still runs at the bound can outlive the call.
pub(crate) fn tool(
    (inputs, tools): (&Inputs, &Tools),
    words: &[&OsStr],
    (name, budget): (&str, u64),
    (clock, limit_us): Clock<'_>,
) -> Result<(i32, String), String> {
    let run: Clock<'_> = (&mut *clock, limit_us);
    let (code, stage) = captured((inputs, tools), words, (name, budget), run, Held::State)?;
    read_back(&stage, (name, budget), (clock, limit_us)).map(|text| (code, text))
}

pub(crate) fn read_back(
    stage: &File,
    (name, budget): (&str, u64),
    clock: Clock<'_>,
) -> Result<String, String> {
    let mut timely = Timely {
        from: stage.take(budget.saturating_add(1)),
        clock,
        late: false,
    };
    let mut bytes = Vec::new();
    let read = timely.read_to_end(&mut bytes);
    if timely.late {
        return Err(format!("{name}: its read reached the limit"));
    }
    read.map_err(|error| format!("{name}: {:?}", error.kind()))?;
    if bytes.len() as u64 > budget {
        return Err(over(name, budget));
    }
    String::from_utf8(bytes).map_err(|_| format!("{name}: not UTF-8"))
}

/// `cloexec_above_stderr` marks each descriptor above stderr that is open at the call close-on-exec. The threads of this process share its descriptor table and see the mark.
///
/// The sealed image's descriptor is close-on-exec. `execve` opens the file that the image's `/proc/self/fd` path names before it closes the close-on-exec descriptors, and [`Tools::pinned`] admits an image that starts with the ELF magic.
fn cloexec_above_stderr() -> io::Result<()> {
    // SAFETY: the syscall takes only register-width integers and changes
    // the flags of this process's descriptors above stderr.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_close_range,
            3_i64,
            0xffff_ffff_i64,
            libc::CLOSE_RANGE_CLOEXEC as ::core::primitive::i64,
            0_i64,
            0_i64,
            0_i64,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Where [`captured`] holds a tool's standard output until the tool has exited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// A file of the state directory whose name is removed ahead of the tool's start.
    State,
    /// A memory file. The input check starts a tool ahead of the state directory's creation.
    Memory,
}

/// `captured` attempts to spawn the child after reader startup succeeds. On either spawn outcome, `captured` drops the `Command` to close its copy of the stdout pipe writer.
///
/// Under the spawn guard, `captured` propagates a marking error before spawning. On successful exec, the kernel closes inherited descriptors above stderr that still carry the close-on-exec mark.
fn captured(
    (inputs, tools): (&Inputs, &Tools),
    words: &[&OsStr],
    (name, budget): (&str, u64),
    (clock, limit_us): Clock<'_>,
    held: Held,
) -> Result<(i32, File), String> {
    let first = clock();
    if !first.is_some_and(|now| now < limit_us) {
        return Err(format!("{name}: the limit passed ahead of its start"));
    }
    let failed = |error: std::io::Error| format!("{name}: {:?}", error.kind());
    let named = || {
        let staged = inputs.state.join(format!(
            ".{name}.{}.{}.out",
            std::process::id(),
            first.unwrap_or(0)
        ));
        let stage = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&staged)?;
        fs::remove_file(&staged).map(|()| stage)
    };
    let mut stage = match held {
        Held::State => named(),
        Held::Memory => anonymous(libc::MFD_CLOEXEC),
    }
    .map_err(failed)?;
    let mut staging = stage.try_clone().map_err(failed)?;
    let ended = piped().map_err(failed).and_then(|(mut pipe, out)| {
        let mut left = budget;
        let read = move || drained(&mut pipe, &mut staging, &mut left);
        let child = || {
            let mut command = Command::new(tools.path());
            command
                .arg(&inputs.top)
                .args(words)
                .stdin(Stdio::null())
                .stdout(out)
                .stderr(super::said::child_error());
            let mut quiet = super::binding::spawn_quiet();
            let spawned = match cloexec_above_stderr() {
                Ok(()) => super::binding::spawned(&mut quiet, &mut command),
                Err(error) => Err(error),
            };
            drop(quiet);
            drop(command);
            spawned.map_err(|error| format!("{}: {:?}", inputs.tools.display(), error.kind()))
        };
        read_apart((name, budget), read, threaded, child, || {
            until(clock(), limit_us)
        })
    });
    ended.and_then(|code| {
        stage.seek(SeekFrom::Start(0)).map_err(failed)?;
        Ok((code, stage))
    })
}

/// `Timely` reads `from` under a clock. Each read takes a clock reading first; a reading at or past the limit sets `late` and fails that read and every later one.
struct Timely<'c, R> {
    from: R,
    clock: Clock<'c>,
    late: bool,
}

impl<R: Read> Read for Timely<'_, R> {
    fn read(&mut self, block: &mut [u8]) -> io::Result<usize> {
        let (clock, limit_us) = &mut self.clock;
        self.late |= !clock().is_some_and(|now| now < *limit_us);
        match self.late {
            true => Err(io::ErrorKind::TimedOut.into()),
            false => self.from.read(block),
        }
    }
}

/// `parsed` reads the tape from the first `budget` bytes of `stage` in blocks of `BLOCK` bytes, with a clock reading ahead of each block. A reading at or past the limit ends the parse, and `Err` then names the limit ahead of any refusal of the tape's text.
pub(crate) fn parsed(
    stage: &File,
    (rows, budget): ([u64; 3], u64),
    clock: Clock<'_>,
) -> Result<Tape, String> {
    let timely = Timely {
        from: stage.take(budget),
        clock,
        late: false,
    };
    let mut lines = BufReader::with_capacity(BLOCK, timely);
    let tape = Tape::read(&mut lines, rows);
    match lines.get_ref().late {
        true => Err(format!("{TAPE}: its parse reached the limit")),
        false => tape,
    }
}

pub(crate) fn taped(
    run: (&Inputs, &Tools),
    workload: (&str, &str),
    rows: ([u64; 3], u64),
    clock: Clock<'_>,
) -> Result<Tape, String> {
    taped_held(run, workload, rows, clock, Held::State)
}

/// [`taped`] for the input check, which runs ahead of the state directory's creation: the tool's output is held in a memory file, and every check of the tape is [`taped`]'s.
pub(crate) fn taped_ahead(
    run: (&Inputs, &Tools),
    workload: (&str, &str),
    rows: ([u64; 3], u64),
    clock: Clock<'_>,
) -> Result<Tape, String> {
    taped_held(run, workload, rows, clock, Held::Memory)
}

fn taped_held(
    (inputs, tools): (&Inputs, &Tools),
    (kind, workload_sha256): (&str, &str),
    (rows, budget): ([u64; 3], u64),
    (clock, limit_us): Clock<'_>,
    held: Held,
) -> Result<Tape, String> {
    let tool = match inputs.composed {
        true => "measure-composed",
        false => "measure-tape",
    };
    let seed = inputs.seed.to_string();
    let words: [&OsStr; 6] = [
        tool.as_ref(),
        "tape".as_ref(),
        "--workload".as_ref(),
        inputs.workload.as_os_str(),
        "--seed".as_ref(),
        seed.as_ref(),
    ];
    let capture: Clock<'_> = (&mut *clock, limit_us);
    let (code, stage) = captured((inputs, tools), &words, (TAPE, budget), capture, held)?;
    if code != 0 {
        return Err(format!("{tool} exited {code}"));
    }
    let tape = parsed(&stage, (rows, budget), (clock, limit_us))?;
    let header = &tape.header();
    if header.workload_sha256 != workload_sha256
        || header.kind != kind
        || header.seed != inputs.seed
    {
        return Err(format!(
            "the tape is of another workload, kind or seed: {header:?}"
        ));
    }
    Ok(tape)
}

/// `measure` returns the name from a judge line matching `MEASURE {"target": "<kind>.<name>", "value": N, "low": N, "high": N}` with the spacing and key order shown. The numbers must share a decimal precision and satisfy `low <= value <= high`.
fn measure<'l>(line: &'l str, kind: &str) -> Option<&'l str> {
    let rest = line.strip_prefix("MEASURE {\"target\": \"")?;
    let (target, rest) = rest.split_once("\", \"value\": ")?;
    let (value, rest) = rest.split_once(", \"low\": ")?;
    let (low, rest) = rest.split_once(", \"high\": ")?;
    let high = rest.strip_suffix('}')?;
    let name = target.strip_prefix(kind)?.strip_prefix('.')?;
    let word = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    if name.is_empty() || !name.bytes().all(word) {
        return None;
    }
    let (value, low, high) = (decimal(value)?, decimal(low)?, decimal(high)?);
    let one_form = value.1 == low.1 && low.1 == high.1;
    (one_form && low.0 <= value.0 && value.0 <= high.0).then_some(name)
}

/// `decimal` accepts 0, 3, or 6 fractional digits and returns `(scaled, precision)`, where `scaled` is the input value multiplied by `10^precision`.
fn decimal(text: &str) -> Option<(u128, usize)> {
    let (whole, fraction) = match text.split_once('.') {
        Some((whole, fraction)) if matches!(fraction.len(), 3 | 6) => (whole, fraction),
        Some(_) => return None,
        None => (text, ""),
    };
    let digits = |part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
    let plain = !whole.is_empty() && (whole == "0" || !whole.starts_with('0'));
    if !plain || !digits(whole) || !digits(fraction) {
        return None;
    }
    let scaled = format!("{whole}{fraction}").parse().ok()?;
    Some((scaled, fraction.len()))
}

/// `relayed` returns an empty vector for empty output. Otherwise, it returns the judge's lines in order, preserving their text, if each line ends with a line feed and parses as a measure of `kind` with a unique name. Any violation yields `Err`.
pub(crate) fn relayed(text: &str, kind: &str) -> Result<Vec<String>, String> {
    let mut names = HashSet::new();
    let Some(body) = text.strip_suffix('\n').or(text.is_empty().then_some("")) else {
        return Err("measure-judge printed a last line with no line feed".to_owned());
    };
    let lines = || body.split('\n').filter(|_| !text.is_empty());
    for line in lines() {
        let name = measure(line, kind).ok_or_else(|| format!("measure-judge printed {line:?}"))?;
        if !names.insert(name) {
            return Err(format!("measure-judge printed {name} twice"));
        }
    }
    Ok(lines().map(str::to_owned).collect())
}

pub(crate) fn judged(
    (inputs, tools): (&Inputs, &Tools),
    kind: &str,
    samples: &Path,
    clock: Clock<'_>,
) -> Result<Vec<String>, String> {
    let mut words: Vec<&OsStr> = vec![
        "measure-judge".as_ref(),
        "samples".as_ref(),
        "--workload".as_ref(),
        inputs.workload.as_os_str(),
        "--samples".as_ref(),
        samples.as_os_str(),
    ];
    if let Some(targets) = &inputs.targets {
        words.extend(["--targets".as_ref(), targets.as_os_str()]);
    }
    let (code, text) = tool((inputs, tools), &words, (MEASURES, MEASURES_BYTES), clock)?;
    if code != 0 {
        return Err(format!("measure-judge exited {code}"));
    }
    relayed(&text, kind)
}
