//! The runner's entry: the tool as the program through which Cargo starts a test program of a stream.
//!
//! A call of a stream that starts test programs carries a runner word that names this binary, so Cargo
//! starts each test program of the call as
//! `kestrike-tools TOP suite-with-selection --test-program-runner FILE PROGRAM [ARGUMENT...]`. The entry
//! opens FILE, the stream's standard-error file, for appending, ends a last line of it that stands
//! open, makes it the program's standard error and
//! replaces itself with the program. The program keeps the process id that Cargo waits for, and it gets
//! its environment, the names in their order and the values, its arguments, its working directory, its
//! standard input and its standard output as Cargo gave them to the entry: the entry sets, removes and
//! reorders no variable. A host's shell in the entry's place hands the program another environment:
//! bash exports its variables in an order of its own and adds `PWD` and `SHLVL`.
//!
//! The entry makes no file. The tool makes FILE before it starts the stream; where FILE is absent at
//! the entry's look, as it is once the tool has removed its directory, the program does not start. The
//! entry takes FILE only under a directory of its own user. It opens FILE's directory, follows no
//! link at the directory's name, and takes the directory only where it is the entry's effective
//! user's and neither its group nor other users can write it. Under that directory's descriptor it
//! follows no link at FILE's name and takes FILE only where it is a regular file of the entry's
//! effective user that has one name: a link, a FIFO, a device, a file of another user and a file that
//! a second name reaches are each refused, and so is a FILE whose spelling ends in a separator, or
//! in a separator and a dot, which names a directory. The entry looks at what stands at the name without opening
//! it for data, and opens for appending the file that the look holds and no other, so it opens no
//! FIFO and waits for no reader. It makes that open through the look's entry under
//! `/proc/thread-self/fd`: it holds that directory to a process file system and looks at the entry
//! ahead of the open for data. These checks
//! hold against an entry that another user or a link put at FILE's name, and against a link or a
//! directory of another user at the name of FILE's directory, as another user can put one there
//! under a sticky parent once the tool has removed its own. They do not hold against a
//! process of the entry's own user that puts another directory or regular file of that user there.
//! They follow the links of the path above FILE's directory, which the tool trusts. And they do not
//! tie FILE to the run that named it: where a directory of the entry's user that passes them stands
//! at the directory's name, with such a file under FILE's last name, the entry appends to that file.
//! The entry takes an owner's id as the kernel reports it in the entry's own user namespace, and it
//! does not read how a file system is mounted: an owner that a user namespace or an ID-mapped mount
//! shows as the entry's effective user passes as that user. Every owner with no mapping in that
//! namespace reads as the one overflow id of the kernel. An entry whose own effective user is that id
//! cannot tell its files from another such user's, so it refuses itself by name, as
//! [`caller_refusal`] states, ahead of its look at FILE's directory, and does so where the id is 0.
//!
//! FILE takes the standard error of every test program of its stream, one program's behind another's.
//! Where FILE holds a byte and its last bytes end no line, being none of the line breaks at which
//! the judge's reader ends a line, a line feed, a carriage return and the three of more bytes than
//! one among them, the entry
//! appends one line feed ahead
//! of the start, so each program's standard error starts at a line's start: the judge's markers
//! are whole lines, and a marker that a program writes first would else stand glued to the open last
//! line of the program before it, where under one command a line of libtest's or of Cargo's stands
//! between the two. The tool's reader of the markers ends a line at the same line breaks, so
//! behind each of them, as behind the entry's line feed, the next program's first line is a line
//! of its own for that reader's bound on a line. The entry reads FILE's last bytes once: a process that an earlier program left running
//! can write to FILE behind that read. The read is an open of its own, through the crate's
//! `verify_receipts::reopened`: a start over a FILE that holds a byte takes one descriptor more
//! than a start over an empty FILE, and where that open is made for file offsets of 32 bits, as
//! on a 32-bit GNU target in the libc crate's default build, it refuses a FILE of 2 GiB
//! or more, as `line_ended` states. Where the line feed cannot be written, the program does not
//! start. The entry writes it with SIGXFSZ blocked in its thread, so a write past the file size
//! limit fails and no signal ends the entry, and changes no disposition of that signal. Where
//! the signal stands blocked as the entry gets it, the entry changes no mask and takes no
//! pending instance. Where it stands unblocked, the entry blocks that one signal for the write,
//! takes the instance that a write past the limit left pending, and unblocks that one signal
//! behind the write; it writes no whole mask. The program so gets the signal's disposition, the
//! mask and a pending instance of the signal as the entry got them.
//!
//! The program is started by one `execve` of its path, or of each candidate path of a bare name, through
//! the crate's `process::exec_last`: a file that the kernel refuses to run is a failed start, and no shell
//! reads it. Where FILE is refused or cannot be opened, its open last line cannot be ended, or the
//! program cannot be started, the entry
//! writes one line to the standard error it was started with, or drops that line where it holds no
//! copy of that stream and the try of the replacement has run, and returns above 0, so Cargo reports the
//! test program as failed and its call ends above 0. The entry ends FILE's open last line once
//! `exec_last` has taken the start: a start that `exec_last` refuses, as for a name that no file
//! can have, adds no byte to FILE, and a start that fails at `execve` itself has ended that line.
//! The entry sets a handler of SIGXFSZ and ignores
//! SIGPIPE ahead of its one line, so that a write to a pipe with no reader, or past the file size
//! limit, fails and the
//! entry still returns its status; a write to a full pipe whose reader stays open waits for that
//! reader. Where one of the two settings fails, the entry writes no line, since under that
//! signal's default action such a write would end it by the signal, with no status: it returns its
//! status alone. A program that starts gets neither setting.

use std::cell::Cell;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::fs::{File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, AsRawFd, FromRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;

use super::NAME;
use crate::ownership::SHARED;
use crate::process::{Environment, exec_last};
use crate::stream::catch_file_size_signal;
use crate::tools::pre_push_checks::overflow_id;
use crate::verify_receipts::{DESCRIPTORS, on_procfs, open_at, open_followed, reopened};

/// The tool's first word that marks the runner's entry. `cargo test` takes no such word, so no word
/// that a caller gives the tool for Cargo reads as it.
pub(super) const ENTRY: &str = "--test-program-runner";

/// The kernel's file of the overflow id: the user id as which a process reads every user that its user
/// namespace does not map.
const OVERFLOW: &CStr = c"/proc/sys/kernel/overflowuid";
/// The most bytes of [`OVERFLOW`] that are read: an id of ten digits, a line feed and one byte more, which
/// makes a longer text no id.
const OVERFLOW_BYTES: u64 = 12;

/// The text of [`OVERFLOW`], from a regular file on a process file system alone. The file system's type
/// shows that the kernel wrote the file, and not which of its settings it holds.
fn overflow_text() -> io::Result<String> {
    let file = open_at(None, OVERFLOW, libc::O_NONBLOCK)?;
    if !file.metadata()?.is_file() || !on_procfs(&file)? {
        return Err(io::Error::other("it is no file of a process file system"));
    }
    let mut text = String::new();
    file.take(OVERFLOW_BYTES).read_to_string(&mut text)?;
    Ok(text)
}

/// Why the tool and its entry run for no caller whose effective user is `user`, or `None` where they do.
/// A caller that is the overflow id is
/// refused: each owner check of the tool and of the entry compares an owner with the caller's user, and
/// passes there the file or the directory of every user with no mapping. Where that id is 0, every caller
/// is refused: the check of the work directory's parent passes root, as which each of those users then
/// reads. The comparison is of numbers, so a caller with a mapping is refused as well where its id is
/// the overflow id's. Where the text cannot be read,
/// or is not one user id in decimal digits with no leading zero and a line feed, nothing tells whether
/// the caller is that id, and it is refused too, on a host that hides `/proc/sys` among them.
pub(super) fn caller_refusal(user: u32) -> Option<String> {
    caller_refusal_by(user, overflow_text)
}

/// [`caller_refusal`] with `read` as what gives the text of [`OVERFLOW`].
pub(super) fn caller_refusal_by(
    user: u32,
    read: impl FnOnce() -> io::Result<String>,
) -> Option<String> {
    let unread = |what: String| {
        Some(format!(
            "cannot tell whether the user {user} that runs the tool is the kernel's overflow id: \
             {} {what}",
            OVERFLOW.to_string_lossy()
        ))
    };
    match read() {
        Err(error) => unread(format!("cannot be read: {error}")),
        Ok(text) => match overflow_id(&text) {
            None => unread(format!(
                "holds {text:?}, which is no user id and a line feed"
            )),
            Some(id) if id == user => Some(format!(
                "the user {user} that runs the tool is the kernel's overflow id, as which every user \
                 with no mapping in its user namespace reads: the tool cannot tell another such \
                 user's files from its own"
            )),
            Some(0) => Some(
                "the kernel's overflow id is 0, as which every user with no mapping in the tool's user \
                 namespace reads: the tool cannot tell such a user's directory from root's"
                    .to_owned(),
            ),
            Some(_) => None,
        },
    }
}

/// Opens `file` for appending, as the module states. It refuses an entry that [`caller_refusal`]
/// refuses, ahead of every open of `file`'s path. It opens the directory of `file` with
/// `O_DIRECTORY` and `O_NOFOLLOW`, so a link at the directory's name is refused as no directory, and
/// takes that directory only where it is the entry's effective user's and neither its group nor
/// other users can write it. Under the directory's descriptor it looks at what stands at the file's
/// own name, with `O_PATH` and `O_NOFOLLOW`: the look follows no link, opens nothing for data and
/// waits for no reader, and it holds a regular file of the entry's effective user with one name. The
/// file `appended` returns is an open of the file that the look holds, made through the look's entry
/// in the calling thread's descriptor table and held to the look's device and inode, as
/// [`appended_within`] states: the directory of those entries is held to a process file system and
/// the entry is looked at ahead of the open for data. `appended` closes the directory of `file` once
/// the look stands, ahead of that open: the look holds the file, and the open for appending then
/// needs no descriptor more than the look, the directory of the entries and one further open.
///
/// A spelling of `file` that ends in a separator, or in a separator and a dot, names a directory,
/// and `appended` refuses it ahead of every open: the directory and the name it looks under are
/// the spelling's without that end, and under them the look would hold a regular file that the
/// spelling does not name.
pub(super) fn appended(file: &Path) -> io::Result<File> {
    let named = |name: &OsStr| {
        CString::new(name.as_bytes()).map_err(|_| io::Error::other("its path holds a NUL byte"))
    };
    let spelled = file.as_os_str().as_bytes();
    if spelled.ends_with(b"/") || spelled.ends_with(b"/.") {
        return Err(io::Error::other("its spelling names a directory"));
    }
    let (Some(home), Some(leaf)) = (file.parent(), file.file_name()) else {
        return Err(io::Error::other("it names no entry of a directory"));
    };
    // A path of one name is an entry of the working directory.
    let home = match home.as_os_str() {
        here if here.is_empty() => OsStr::new("."),
        home => home,
    };
    // SAFETY: `geteuid` takes no argument, touches no memory of the caller and always succeeds.
    let user = unsafe { libc::geteuid() };
    if let Some(why) = caller_refusal(user) {
        return Err(io::Error::other(why));
    }
    let directory = open_at(None, &named(home)?, libc::O_PATH | libc::O_DIRECTORY)?;
    let held = directory.metadata()?;
    if let Some(why) = home_refusal(held.uid(), held.mode(), user) {
        return Err(io::Error::other(why));
    }
    let checked = open_at(Some(&directory), &named(leaf)?, libc::O_PATH)?;
    // The directory has been judged and has given the look, which holds the file from here on.
    drop(directory);
    let found = checked.metadata()?;
    if let Some(why) = leaf_refusal(found.is_file(), found.uid(), found.nlink(), user) {
        return Err(io::Error::other(why));
    }
    appended_within(Path::new(DESCRIPTORS), on_procfs, &checked, &found)
}

/// Why the entry of the effective user `user` takes no file under a directory of the owner `owner` and
/// the mode `mode`, or `None` where it takes one: the directory is that user's, and neither its group nor
/// other users can write it.
pub(super) fn home_refusal(owner: u32, mode: u32, user: u32) -> Option<&'static str> {
    if owner != user {
        Some("its directory is another user's")
    } else if mode & SHARED != 0 {
        Some("its directory can be written by its group or by other users")
    } else {
        None
    }
}

/// Why the entry of the effective user `user` takes no file of the owner `owner` that has `names`
/// names and is a regular file or none, as `regular` says, or `None` where it takes the file: a
/// regular file of that user with one name.
pub(super) fn leaf_refusal(
    regular: bool,
    owner: u32,
    names: u64,
    user: u32,
) -> Option<&'static str> {
    if !regular {
        return Some("it is no regular file");
    }
    if owner != user {
        return Some("it is a file of another user");
    }
    match names {
        1 => None,
        0 => Some("it has no name"),
        _ => Some("it has more than one name"),
    }
}

/// Opens for appending the file that the look `checked` holds, whose status is `found`, through
/// the look's entry in the directory `descriptors`, in the order of the crate's
/// `verify_receipts::reopened_within`. It opens `descriptors` as a directory, following no link at
/// its name, and holds it to a process file system by `procfs`. Under that directory's descriptor
/// it looks at the entry of the look's number without opening it for data, and holds what the entry
/// names to the device and inode of `found`. Only then it opens the entry for appending, with
/// `O_NONBLOCK`, so the open waits for no reader, and holds the opened file to that device and
/// inode again. It takes `O_NONBLOCK` off the opened file, which is the program's standard error.
/// The open asks for `O_LARGEFILE` by name. The standard library's own opens name no such flag: on
/// Linux they go through the C library's call for file offsets of 64 bits. Whether an
/// open takes a file of 2 GiB or more rests on the file offsets the open is made for, and not on
/// the kernel's width. An open of a 64-bit process takes such a file with the flag or without
/// it, and so does an open that the C library makes for file offsets of 64 bits. An open that a
/// 32-bit process makes through a call for file offsets of 32 bits, which a 64-bit kernel
/// serves as a 32-bit one does, takes it only with the flag among the call's words: without the
/// flag it refuses a file of 2 GiB or more, a write through it moves no byte past the 2 GiB less
/// one that such offsets reach, and a write that starts there fails.
///
/// # Errors
///
/// `descriptors` does not open as a directory, `procfs` answers false or fails, an open or a
/// status read fails, the entry names a file of another device or inode, or the change of the
/// opened file's flags that takes `O_NONBLOCK` off fails.
pub(super) fn appended_within(
    descriptors: &Path,
    procfs: impl Fn(&File) -> io::Result<bool>,
    checked: &File,
    found: &Metadata,
) -> io::Result<File> {
    let needed = |words: String| {
        io::Error::other(format!(
            "{} {words}, which its open for appending needs",
            descriptors.display()
        ))
    };
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(descriptors)
        .map_err(|error| needed(format!("does not open as a directory ({error})")))?;
    match procfs(&directory) {
        Ok(true) => {}
        Ok(false) => return Err(needed("is no directory of a procfs".to_owned())),
        Err(error) => {
            return Err(needed(format!(
                "did not give its filesystem's type ({error})"
            )));
        }
    }
    let number = CString::new(checked.as_raw_fd().to_string()).map_err(io::Error::other)?;
    let same = |opened: &File| {
        let second = opened.metadata()?;
        if (second.dev(), second.ino()) != (found.dev(), found.ino()) {
            return Err(io::Error::other("its second open reached another file"));
        }
        Ok(())
    };
    same(&open_followed(Some(&directory), &number, libc::O_PATH)?)?;
    let flags = libc::O_WRONLY
        | libc::O_APPEND
        | libc::O_NONBLOCK
        | libc::O_NOCTTY
        | libc::O_CLOEXEC
        | libc::O_LARGEFILE;
    // SAFETY: `directory` keeps its descriptor open for the call, `number` is a NUL-terminated
    // string that outlives it, and `openat` reads both by value; the flags hold neither `O_CREAT`
    // nor `O_TMPFILE`, so the call takes no mode.
    let opened = unsafe { libc::openat(directory.as_raw_fd(), number.as_ptr(), flags) };
    if opened < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `opened` is a new open descriptor that this call alone owns.
    let again = unsafe { File::from_raw_fd(opened) };
    same(&again)?;
    // SAFETY: `fcntl` with `F_SETFL` takes the descriptor and one flag word by value, and `again`
    // keeps the descriptor open.
    if unsafe { libc::fcntl(again.as_raw_fd(), libc::F_SETFL, libc::O_APPEND) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(again)
}

/// Whether `tail`, the last bytes of a file or of a part of one, ends a line for the judge's
/// reader: its last one, two
/// or three bytes are the whole UTF-8 form of one character that the crate's
/// `text::is_line_break` names. Those are the line breaks of one byte, a line feed and a carriage
/// return among them, and U+0085, U+2028 and U+2029. A last byte of such a form that no lead byte
/// precedes, as a lone `0x85`, is no character and ends no line. The tool's reader of the
/// markers, which reads the file, reads such a byte as the replacement character. The judge's
/// reader decodes no byte that is no UTF-8 text: it refuses a text that holds one. The entry asks
/// this of its file's last bytes. The tool's reader of the markers asks it of each two or three
/// bytes of the file that could be the form of a longer line break, and takes a line break of
/// one byte from the same `text::is_line_break`, so the two end a line at the same line breaks.
///
/// The tool ends an open last line of a text by another rule, between two streams' texts and between
/// two calls of one file: there a line feed alone ends a line. That text goes to standard output as
/// well, whose reader can end a line at a line feed alone, and the judge reads a carriage return and
/// the line feed behind it as one line break. The entry's file is read for its markers, by the line
/// breaks of the judge's reader, so the entry writes no line feed behind any of them.
pub(super) fn ends_line(tail: &[u8]) -> bool {
    (1..=tail.len().min(3)).any(|bytes| {
        std::str::from_utf8(&tail[tail.len() - bytes..]).is_ok_and(|end| {
            let mut characters = end.chars();
            let last = characters.next();
            characters.next().is_none()
                && last.is_some_and(|last| crate::text::is_line_break(u32::from(last)))
        })
    })
}

/// Ends the last line of the stream's file `errors`, which is open for appending, where that line
/// stands open: where the file holds a byte and its last bytes are none of the line breaks that
/// [`ends_line`] names, the ones at which the judge's reader ends a
/// line, a line feed and a carriage return among them, `line_ended` appends a line feed. It reads
/// the last three bytes, or as many as the file holds, once, at the file's length as it stands at
/// the call, through an open
/// of the file for reading that the crate's `verify_receipts::reopened` makes through the
/// descriptor's entry and holds to the file's device and inode.
///
/// That open is the crate's and stands outside this module, and the read has two limits by it. It
/// keeps its look at the descriptor's entry open through its open for data, so a start over a file
/// that holds a byte takes one descriptor more than a start over an empty file: five beside the
/// entry's three streams, where four serve the empty file. And it names no `O_LARGEFILE`, in a
/// call of the libc crate's `openat`. Where that call is made for file offsets of 32 bits, it
/// refuses a file of 2 GiB or more, so the entry starts no program over such a file there,
/// although its own open for appending asks for the flag. That holds on a 32-bit GNU target
/// whose file offsets are 32 bits wide, in the libc crate's default build. Where that crate is
/// built for 64-bit time on such a target, it links the call to the C library's call for file
/// offsets of 64 bits, which refuses no file for that size.
///
/// The write runs with SIGXFSZ blocked in the calling thread, and `line_ended` changes no
/// disposition. The kernel sends the signal of a write past the soft file size limit to the
/// thread that writes, where it then stands pending: the write fails with `EFBIG` and no signal
/// ends the entry, whatever action the signal has. `line_ended` first reads from the thread's
/// mask whether the signal stands blocked there.
///
/// Where it stands blocked, `line_ended` writes and does nothing else of the signal: it changes
/// no mask, takes no pending instance and sets nothing back, so the thread's signals stand as
/// the entry got them, with the instance of a write past the limit pending beside them.
///
/// Where it stands unblocked, `line_ended` blocks that one signal and writes. Behind a write that
/// failed with `EFBIG`, and behind no other write, it takes one pending instance of the signal
/// with a `sigtimedwait` of no time, and reads the answer. The thread's own pending signals come
/// first there, and the write's signal is one of them. A taken instance ends the take, and so
/// does `EAGAIN`, the answer that none stands pending, as behind a write that the kernel failed
/// with `EFBIG` and raised no signal for. Any other answer is the error that `line_ended`
/// returns, and the signal then stays blocked: the instance that was not taken ends no entry at
/// an unblocking, and the entry starts no program. Behind the write that succeeded, the write
/// that failed for another cause and the take that ended, `line_ended` unblocks that one signal.
/// It writes no whole mask, so every other signal of the thread's mask stays as the entry got
/// it: a whole mask written through the C library would unblock the signals that library keeps
/// for itself, which glibc takes out of a mask it is given.
///
/// It takes no instance behind a write that succeeds, so a program that starts gets the signal's
/// disposition, the mask and a pending instance of the signal as the entry got them.
///
/// # Errors
///
/// The file's status, the open for reading, the read or the write fails, `pthread_sigmask`
/// fails, or the take behind a write that failed with `EFBIG` fails for another cause than that
/// no instance stands pending.
fn line_ended(mut errors: &File) -> io::Result<()> {
    let entry = errors.metadata()?;
    let length = entry.len();
    if length == 0 {
        return Ok(());
    }
    // The longest line break that the judge's reader knows takes three bytes.
    let start = length.saturating_sub(3);
    let mut held = [0; 3];
    let tail = &mut held[..usize::try_from(length - start).unwrap_or(3)];
    reopened(errors, &entry)?.read_exact_at(tail, start)?;
    if ends_line(tail) {
        return Ok(());
    }
    // SAFETY: the zeroed bytes are a valid `sigset_t`, which `sigemptyset` initializes and to
    // which `sigaddset` adds the one signal. Given a null set, `pthread_sigmask` changes no mask,
    // whatever its first word, and writes the calling thread's mask through its last pointer,
    // which names a live value; `sigismember` reads that value once the call has written it.
    let (only, read, ahead) = unsafe {
        let mut only: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut only);
        libc::sigaddset(&raw mut only, libc::SIGXFSZ);
        let mut mask: libc::sigset_t = std::mem::zeroed();
        let read = libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &raw mut mask);
        let ahead = libc::sigismember(&raw const mask, libc::SIGXFSZ) == 1;
        (only, read, ahead)
    };
    if read != 0 {
        return Err(io::Error::from_raw_os_error(read));
    }
    if ahead {
        // The signal stands blocked as the entry got it: the write's signal, where it raises
        // one, stays pending, and nothing of the thread's signals is changed or set back.
        return errors.write_all(b"\n");
    }
    // SAFETY: `pthread_sigmask` reads `only`, the set of the one signal, and takes a null pointer
    // for the mask it changes.
    let blocked =
        unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, &raw const only, std::ptr::null_mut()) };
    if blocked != 0 {
        return Err(io::Error::from_raw_os_error(blocked));
    }
    let written = errors.write_all(b"\n");
    if let Err(failed) = &written
        && failed.raw_os_error() == Some(libc::EFBIG)
    {
        // SAFETY: the zeroed bytes are a valid `timespec`, a time of zero. `sigtimedwait` reads
        // the set of the one signal and that time, so it returns at once, with the number of the
        // instance it took or with -1; a null pointer takes no description of the signal.
        let taken = unsafe {
            let no_time: libc::timespec = std::mem::zeroed();
            libc::sigtimedwait(&raw const only, std::ptr::null_mut(), &raw const no_time)
        };
        if taken == -1 {
            let refused = io::Error::last_os_error();
            if refused.raw_os_error() != Some(libc::EAGAIN) {
                // The signal stays blocked: the instance that was not taken stands pending, and
                // an unblocking would deliver it at the action the entry was started with.
                return Err(io::Error::other(format!(
                    "{failed}, and the pending SIGXFSZ of that write could not be taken: {refused}"
                )));
            }
        }
    }
    // SAFETY: `pthread_sigmask` reads `only`, the set of the one signal, which stood unblocked
    // at the call, and takes a null pointer for the mask it changes.
    let unblocked =
        unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const only, std::ptr::null_mut()) };
    if unblocked != 0 {
        return Err(io::Error::from_raw_os_error(unblocked));
    }
    written
}

/// Runs the entry over the words behind [`ENTRY`]: FILE, PROGRAM and the program's arguments. It
/// returns only where the program did not start: 2 where the words name no file and program, 1 where
/// FILE is refused, cannot be
/// opened for appending or holds an open last line that cannot be ended, and 126 where the program
/// cannot be started, a program that is not found
/// among them. Ahead of its return it writes one line on the standard error that the entry was started
/// with; [`entered`] states the two cases in which it drops that line.
pub(super) fn run(words: &[OsString]) -> u8 {
    // The entry's own standard error, held apart: where the replacement fails, descriptor 2 may by
    // then be FILE. The copy closes on the replacement, so the program does not inherit it.
    entered(
        words,
        io::stderr().as_fd().try_clone_to_owned().map(File::from),
    )
}

/// [`run`] with `inherited`, the copy of the entry's standard error that [`run`] holds apart, or the
/// error of making it. Where the copy could not be made, the entry's line goes to descriptor 2 while
/// that is still the entry's own: for a refusal ahead of the try of the replacement, a start that
/// [`exec_last`] refuses among them. Behind that try descriptor 2 may be FILE, and the line is
/// dropped. Each refusal sets a handler of SIGXFSZ and ignores SIGPIPE for the whole
/// process, ahead of its line, and sets back neither as it returns. Where one of the two settings
/// fails, the line is dropped as well, and the status stands.
pub(super) fn entered(words: &[OsString], inherited: io::Result<File>) -> u8 {
    // The line is written only behind both settings, a handler of SIGXFSZ and SIGPIPE ignored: the
    // standard library sets SIGPIPE to its default ahead of the replacement. Behind them a write of
    // the line that would raise its signal, to a pipe with no reader or past the file size limit,
    // fails, and the entry returns its status. Where a setting failed, its signal can stand
    // unblocked at its default action, under which such a write ends the entry by that signal,
    // with no status. The entry sets back neither setting that took.
    let replaced = Cell::new(false);
    let say = |line: String| {
        if catch_file_size_signal().is_err() {
            return;
        }
        // SAFETY: `signal` sets the disposition of SIGPIPE to ignore, which runs no handler.
        if unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) } == libc::SIG_ERR {
            return;
        }
        let _ = match inherited.as_ref() {
            Ok(mut stream) => stream.write_all(line.as_bytes()),
            Err(_) if replaced.get() => Ok(()),
            Err(_) => io::stderr().write_all(line.as_bytes()),
        };
    };
    let [file, program, arguments @ ..] = words else {
        say(format!(
            "{NAME}: usage: {NAME} {ENTRY} FILE PROGRAM [ARGUMENT...]\n"
        ));
        return 2;
    };
    let shown = Path::new(program).display();
    let errors = match appended(Path::new(file)) {
        Ok(errors) => errors,
        Err(error) => {
            say(format!(
                "{NAME}: cannot open {} for the standard error of {shown}: {error}\n",
                Path::new(file).display()
            ));
            return 1;
        }
    };
    let mut start = Command::new(program);
    start.args(arguments);
    // FILE's open last line is ended once `exec_last` has taken the start, so a start that it
    // refuses adds no byte to FILE. The try of the replacement makes FILE descriptor 2, so only a
    // start that reaches it marks the descriptor as replaced.
    let error = match exec_last(&mut start, Environment::Inherited) {
        Ok(()) => {
            if let Err(error) = line_ended(&errors) {
                say(format!(
                    "{NAME}: cannot open {} for the standard error of {shown}: its last line \
                     cannot be ended: {error}\n",
                    Path::new(file).display()
                ));
                return 1;
            }
            start.stderr(errors);
            replaced.set(true);
            start.exec()
        }
        Err(error) => error,
    };
    say(format!("{NAME}: cannot start {shown}: {error}\n"));
    126
}
