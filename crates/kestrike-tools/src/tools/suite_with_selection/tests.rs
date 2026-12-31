//! Unit cases of the tool's parts that a case through the built tool does not reach alone.
//!
//! Two opens go through a descriptor's entry: [`read_of`], which opens a work file for reading
//! through the descriptor the tool made it with, and the runner's entry's [`appended`], which opens
//! the file its look holds. Each open names its descriptor in the calling thread's own table,
//! `/proc/thread-self/fd`, and holds the opened file to the device and inode of the descriptor. The
//! cases hold both, the order of the entry's open, its judgment of the file it looked at and where
//! it reads that file's last line as ended. The
//! others hold where the entry's line goes where the entry has no copy of its standard error, ahead
//! of its try of the replacement and behind it, and that neither the tool nor the entry writes its
//! line where the setting of a signal that such a write can raise failed; what the wait does with a
//! signal that the kernel
//! refuses and with a command that stops under a trace; which caller the tool and its entry run for, and
//! which parent of the work directory the tool
//! takes; a copy of a work file that lost bytes; and the reader of the markers: its bound on a
//! line, as the line's bytes stand and as they read once decoded, where it cuts a line, that a
//! marker the tool carries is one the judge's reader leaves as it stands, and that a marker which
//! cannot be written, and a section's line that cannot be read, are faults.

use std::ffi::{CString, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use super::linux::{
    End, Markers, READS, Spool, carried, end_of, ended, ended_by, parent_by, parent_refusal,
    pieces, read_of, run_tool, section, send,
};
use super::runner::{
    appended, appended_within, caller_refusal_by, ends_line, entered, home_refusal, leaf_refusal,
};
use crate::paths::tests::Scratch;
use crate::process::tests::sole_waiter;
use crate::process_support::{
    POLL, Pinned, answering, argument_answered, call_answered, continued, no_killable_wait,
    polls_refused, raw, value, waiting_polls_refused,
};
use crate::restart::not_run;
use crate::selector;
use crate::tla_check::second_open;
use crate::verify_receipts::{on_procfs, open_at};

/// The count of the descriptors under which [`apart`] has the leader hold the decoy: more than the
/// descriptors that a case's thread holds open at once.
const DECOYS: usize = 8;

/// Runs `work` on a thread with a descriptor table of its own and returns what it returns. The
/// thread group's leader holds the file `decoy` open under [`DECOYS`] numbers, and in the thread's
/// table those numbers are free and every lower number is taken, so each descriptor that `work`
/// opens, up to that count at once, takes a number under which the leader holds the decoy. `work`
/// gets those numbers.
///
/// The calling thread shares its table with the leader and opens the decoy there. The new thread
/// takes a copy of that table with `unshare(CLONE_FILES)`, fills each free number below the highest
/// of the decoy's in its copy with the null device, and closes the decoy's numbers in its copy
/// alone.
///
/// # Safety
///
/// A descriptor is a number of one table, and `work` runs with a table that is a copy of its
/// caller's. A value that owns a descriptor closes its number in the table of the thread that
/// drops it. The caller keeps three things of `work`:
///
/// - It returns no value that owns a descriptor. A number that `work` opened names the decoy in
///   the caller's table while the caller holds the decoy there, and behind that whatever file next
///   takes the number in the test process: an owner that `work` returned would close that file.
/// - It leaves no value that owns a descriptor in a place that outlives the thread, for the same
///   reason.
/// - It captures no value that owns a descriptor which its caller opened: dropped in the thread,
///   such a value closes the thread's copy and leaves the caller's number open.
unsafe fn apart<T: Send + 'static>(
    decoy: &Path,
    work: impl FnOnce(&[i32]) -> T + Send + 'static,
) -> T {
    let held: Vec<File> = (0..DECOYS)
        .map(|_| File::open(decoy).expect("the decoy opens"))
        .collect();
    let numbers: Vec<i32> = held.iter().map(AsRawFd::as_raw_fd).collect();
    let top = numbers.iter().copied().max().expect("a decoy is held");
    let returned = std::thread::spawn(move || {
        // SAFETY: `unshare` takes one flag word, and `CLONE_FILES` gives the calling thread a copy
        // of the descriptor table.
        let unshared = unsafe { libc::unshare(libc::CLONE_FILES) };
        assert_eq!(unshared, 0, "{}", std::io::Error::last_os_error());
        let mut filled = Vec::new();
        loop {
            let null = File::open("/dev/null").expect("the null device opens");
            if null.as_raw_fd() > top {
                break;
            }
            filled.push(null);
        }
        for &number in &numbers {
            // SAFETY: `close` takes a descriptor's number. The table is this thread's own since the
            // `unshare`, no value of this thread owns the number, and the leader's descriptor of
            // the same number stays open.
            let closed = unsafe { libc::close(number) };
            assert_eq!(closed, 0, "{}", std::io::Error::last_os_error());
        }
        let returned = work(&numbers);
        drop(filled);
        returned
    })
    .join()
    .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    drop(held);
    returned
}

/// The text of the file that [`read_of`] opens for the work file `path` that `made` holds open.
fn read_through(made: &File, path: &Path) -> String {
    let mut text = String::new();
    read_of(made, path)
        .expect("the work file opens for reading")
        .read_to_string(&mut text)
        .expect("the opened file is read");
    text
}

/// A thread with a descriptor table of its own reads its work file and appends to its stream's file,
/// where the thread group's leader holds another file under the same descriptor numbers. The thread
/// makes a work file, whose descriptor takes a number under which the leader holds the decoy, as
/// the case reads from the leader's entry of that number, and writes a line to it. [`read_of`] then
/// reads that line, and a line written to the file that [`appended`] opens stands in the stream's
/// file: the decoy holds its bytes and no other. An open through `/proc/self/fd`, the leader's
/// table, reads the decoy's bytes in the first and appends to the decoy in the second.
#[test]
fn a_thread_with_its_own_descriptor_table_reads_and_appends_to_its_own_files() {
    let scratch = Scratch::new("suite-unshared");
    let [decoy, work, errors] =
        ["decoy", "work.txt", "stream.err"].map(|name| scratch.0.join(name));
    let other = "the bytes of another file\n";
    fs::write(&decoy, other).unwrap();
    fs::write(&errors, "").unwrap();
    let (written, line) = ("a line of the work file\n", "a line of a test program\n");
    let (leader_s, stream) = (decoy.clone(), errors.clone());
    let on_thread = move |numbers: &[i32]| {
        let mut made = File::options()
            .write(true)
            .create_new(true)
            .open(&work)
            .expect("the work file is made");
        let number = made.as_raw_fd();
        assert!(numbers.contains(&number), "{number} is none of {numbers:?}");
        let under_the_number = fs::read_link(format!("/proc/self/fd/{number}"))
            .expect("the leader holds a descriptor of the number");
        assert_eq!(under_the_number, leader_s);
        made.write_all(written.as_bytes()).unwrap();
        let read = read_through(&made, &work);
        appended(&stream)
            .expect("the stream's file opens for appending")
            .write_all(line.as_bytes())
            .unwrap();
        read
    };
    // SAFETY: `on_thread` captures paths and texts and no value that owns a descriptor, and it returns
    // a text. The work file, the file that `read_of` opens and the file that `appended` opens are
    // opened in the thread and dropped there, ahead of its return, and it leaves none of them in
    // a place that outlives the thread.
    let read = unsafe { apart(&decoy, on_thread) };
    assert_eq!(read, written);
    assert_eq!(fs::read_to_string(&errors).unwrap(), line);
    assert_eq!(fs::read_to_string(&decoy).unwrap(), other);
}

/// The file that the entry opens for appending holds `O_APPEND` and no `O_NONBLOCK` among its
/// status flags, which a program inherits on its standard error and can read with `F_GETFL`. The
/// entry makes that open with `O_NONBLOCK`, so that the open itself waits for no reader whatever
/// stands at the entry it opens, and takes the flag off the opened file. The entry takes a
/// regular file alone, and the case reads the status flags of the file that it returns for one.
/// An open that keeps the flag hands a program a standard error with a status flag that the
/// program did not ask for.
#[test]
fn the_file_the_entry_opens_for_appending_holds_no_nonblocking_flag() {
    let scratch = Scratch::new("suite-appended-flags");
    let errors = scratch.0.join("stream.err");
    fs::write(&errors, "").unwrap();
    let opened = appended(&errors).expect("the stream's file opens for appending");
    // SAFETY: `fcntl` with `F_GETFL` takes the descriptor by value, and `opened` keeps it open.
    let flags = unsafe { libc::fcntl(opened.as_raw_fd(), libc::F_GETFL) };
    assert!(flags >= 0, "{}", io::Error::last_os_error());
    assert_eq!(
        flags & (libc::O_APPEND | libc::O_NONBLOCK),
        libc::O_APPEND,
        "{flags:#o}"
    );
}

/// A work file is read through the descriptor it was made with, whatever stands at its name by
/// then. The case makes a work file as the tool makes one, under a name that holds no entry, and
/// writes a line to it. [`read_of`] reads that line where the file has been moved to another name and
/// another regular file stands at its own, where a link to another file stands there, and where no
/// entry stands there; each read starts at the file's first byte. An open by the name reads the
/// other file's bytes in the first two and finds no file in the third.
#[test]
fn a_work_file_is_read_through_its_descriptor_whatever_stands_at_its_name() {
    let scratch = Scratch::new("suite-read-of");
    let [work, moved, other] =
        ["work.txt", "moved.txt", "other.txt"].map(|name| scratch.0.join(name));
    let written = "a line of the work file\n";
    let mut made = File::options()
        .write(true)
        .create_new(true)
        .open(&work)
        .expect("the work file is made");
    made.write_all(written.as_bytes()).unwrap();
    fs::write(&other, "the bytes of another file\n").unwrap();
    assert_eq!(read_through(&made, &work), written);
    fs::rename(&work, &moved).unwrap();
    fs::copy(&other, &work).unwrap();
    assert_eq!(
        read_through(&made, &work),
        written,
        "another file at the name"
    );
    fs::remove_file(&work).unwrap();
    symlink(&other, &work).unwrap();
    assert_eq!(read_through(&made, &work), written, "a link at the name");
    fs::remove_file(&work).unwrap();
    assert_eq!(read_through(&made, &work), written, "no entry at the name");
}

/// The entry opens its file for appending through an entry of a directory that it has held to a
/// process file system, and opens nothing under another directory. The case looks at a stream's
/// file as the entry does and gives [`appended_within`] a plain directory in the place of the
/// descriptors' directory, with a FIFO under the look's number whose read end the case holds. The
/// open is refused for the directory, and no writer has opened the FIFO: its read end reports no
/// hang-up, which it reports once a writer has opened and closed it. An open that reaches for the
/// numbered entry ahead of the check of its directory opens the FIFO for writing. Under a
/// directory that the case passes for a procfs, the look at the numbered entry finds another file
/// than the one the entry holds, and the open is refused there, again with no writer on the FIFO:
/// an open that compares only behind its open for data has opened the FIFO by then.
#[test]
fn the_entry_s_open_for_appending_takes_no_entry_of_a_directory_that_is_no_procfs() {
    let scratch = Scratch::new("suite-appended-within");
    let [stream, numbers] = ["stream.err", "fd"].map(|name| scratch.0.join(name));
    fs::write(&stream, "").unwrap();
    fs::create_dir(&numbers).unwrap();
    let named = |path: &Path| CString::new(path.as_os_str().as_bytes()).expect("no NUL byte");
    let checked = open_at(None, &named(&stream), libc::O_PATH).expect("the look opens");
    let found = checked.metadata().expect("the look gives its status");
    let fifo = numbers.join(checked.as_raw_fd().to_string());
    let mode = rustix::fs::Mode::from_raw_mode(0o600);
    rustix::fs::mkfifoat(rustix::fs::CWD, &fifo, mode).expect("the FIFO is made");
    let reader = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&fifo)
        .expect("the FIFO's read end opens");
    let refused = appended_within(&numbers, on_procfs, &checked, &found)
        .expect_err("a plain directory holds no descriptor's entry");
    assert_eq!(
        refused.to_string(),
        format!(
            "{} is no directory of a procfs, which its open for appending needs",
            numbers.display()
        )
    );
    let unopened = |what: &str| {
        let mut polled = libc::pollfd {
            fd: reader.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
        let ready = unsafe { libc::poll(&raw mut polled, 1, 0) };
        assert_eq!((ready, polled.revents), (0, 0), "{what}");
    };
    unopened("a writer opened the FIFO under a directory that is no procfs");
    let another = appended_within(&numbers, |_| Ok(true), &checked, &found)
        .expect_err("the entry of the look's number names another file");
    assert_eq!(another.to_string(), "its second open reached another file");
    unopened("a writer opened the FIFO ahead of the look at the entry");
}

/// The entry takes a regular file of its own user with one name, and each refusal rests on one
/// thing of the file. No fixture puts a file of another user under a directory that the case's
/// user alone can write, so the rows hold the judgment that [`appended`] asks of the file it
/// looked at: a row that differs from the admitted one in the owner alone is refused as a file of
/// another user, root's among them, and so is each row that differs in its kind or in its count
/// of names alone. The rows of [`home_refusal`] hold the same of the file's directory, by its owner
/// and by the two bits of its mode that let another user write it.
#[test]
fn the_entry_takes_a_regular_file_of_its_own_user_with_one_name_and_no_other() {
    let foreign = Some("its directory is another user's");
    let shared = Some("its directory can be written by its group or by other users");
    assert_eq!(home_refusal(7, 0o040_700, 7), None);
    assert_eq!(home_refusal(65534, 0o040_700, 65534), None);
    assert_eq!(home_refusal(8, 0o040_700, 7), foreign);
    assert_eq!(home_refusal(0, 0o040_700, 7), foreign);
    assert_eq!(home_refusal(65534, 0o040_700, 7), foreign);
    assert_eq!(home_refusal(7, 0o040_720, 7), shared);
    assert_eq!(home_refusal(7, 0o041_702, 7), shared);
    assert_eq!(leaf_refusal(true, 7, 1, 7), None);
    assert_eq!(leaf_refusal(true, 65534, 1, 65534), None);
    let another = Some("it is a file of another user");
    assert_eq!(leaf_refusal(true, 8, 1, 7), another);
    assert_eq!(leaf_refusal(true, 0, 1, 7), another);
    assert_eq!(leaf_refusal(true, 65534, 1, 7), another);
    assert_eq!(leaf_refusal(false, 7, 1, 7), Some("it is no regular file"));
    assert_eq!(
        leaf_refusal(true, 7, 2, 7),
        Some("it has more than one name")
    );
    assert_eq!(leaf_refusal(true, 7, 0, 7), Some("it has no name"));
}

/// The refusal of a caller of the user `user`, who is the kernel's overflow id.
fn overflowed(user: u32) -> String {
    format!(
        "the user {user} that runs the tool is the kernel's overflow id, as which every user with no \
         mapping in its user namespace reads: the tool cannot tell another such user's files from its \
         own"
    )
}

/// A caller is refused where its user is the one id of the kernel's overflow file, and passes where it is
/// another, but for an id of 0, under which every caller is refused. A text that is not one id and a line
/// feed, and a file that cannot be read, tell nothing of the caller, and are a refusal as well.
#[test]
fn a_caller_passes_only_where_it_reads_as_another_user_than_the_overflow_id() {
    let refusal = |user, text: &str| caller_refusal_by(user, || Ok(text.to_owned()));
    assert_eq!(refusal(1000, "65534\n"), None);
    assert_eq!(refusal(0, "65534\n"), None);
    assert_eq!(refusal(100_000, "65534\n"), None);
    assert_eq!(refusal(65534, "7\n"), None);
    assert_eq!(refusal(65534, "65534\n"), Some(overflowed(65534)));
    assert_eq!(refusal(7, "7\n"), Some(overflowed(7)));
    assert_eq!(refusal(0, "0\n"), Some(overflowed(0)));
    let rootlike = "the kernel's overflow id is 0, as which every user with no mapping in the tool's \
                    user namespace reads: the tool cannot tell such a user's directory from root's";
    assert_eq!(refusal(1000, "0\n"), Some(rootlike.to_owned()));
    let unread = "cannot tell whether the user 1000 that runs the tool is the kernel's overflow id: \
                  /proc/sys/kernel/overflowuid";
    for text in [
        "",
        "\n",
        "65534",
        "65534\n7\n",
        "+65534\n",
        "-1\n",
        " 7\n",
        "065534\n",
        "4294967295\n",
    ] {
        let said = format!("{unread} holds {text:?}, which is no user id and a line feed");
        assert_eq!(refusal(1000, text), Some(said));
    }
    let absent = caller_refusal_by(1000, || Err(io::Error::from_raw_os_error(libc::ENOENT)));
    let said = format!("{unread} cannot be read: No such file or directory (os error 2)");
    assert_eq!(absent, Some(said));
}

/// Turns descriptor `number` of this process to the open file `to`. The process runs one case, whose
/// panics libtest captures, so nothing else of it writes to that descriptor.
fn turned(to: BorrowedFd<'_>, number: libc::c_int) {
    // SAFETY: `dup2` takes two descriptor numbers, of which `to` is open for the borrow.
    let turned = unsafe { libc::dup2(to.as_raw_fd(), number) };
    assert_eq!(turned, number, "{}", io::Error::last_os_error());
}

/// Ends a case's steps for a caller that the tool and its entry refuse with `why`, once `ahead` has set
/// what the refusal rests on: the entry's
/// open of `stream`, a file that the case's user owns in a directory that this user alone can write,
/// is refused for the caller, and so is a run of the tool whose `TMPDIR` is that directory, behind one
/// line. The line is read from `said`, to which descriptor 2 is turned. The directory keeps the time of
/// its last change, so the run made no entry there, also none that it removed again. The refusal goes ahead
/// of each look for a file: the entry gives it for a file under a directory that is absent, and so does a
/// run whose `TMPDIR` is that directory.
///
/// The process works in the file's directory by then, which holds no manifest: a tool that goes on
/// past the refusal starts a `cargo` that finds nothing to build, and the case fails.
fn caller_refused(why: &str, stream: &Path, said: &Path, ahead: impl FnOnce()) {
    let sink = File::create(said).expect("the case's file is made");
    let mut written = File::open(said).expect("the case's file opens");
    let home = stream.parent().expect("the file has a directory");
    std::env::set_current_dir(home).expect("the case works in its directory");
    // The kernel stamps a change with the time of its last tick, of 10 ms at most.
    std::thread::sleep(Duration::from_millis(50));
    let changed = || {
        let found = fs::metadata(home).expect("the directory's status");
        (found.mtime(), found.mtime_nsec())
    };
    let earlier = changed();
    ahead();
    let absent = home.join("absent");
    for stream in [stream, &absent.join("stream.err")] {
        let refused = appended(stream).map(drop).map_err(|why| why.to_string());
        assert_eq!(refused, Err(why.to_owned()), "{}", stream.display());
    }
    turned(sink.as_fd(), 2);
    for parent in [home, &absent] {
        let status = run_tool(Path::new("."), &[], Some(parent.as_os_str()));
        let mut line = String::new();
        written
            .read_to_string(&mut line)
            .expect("the case's file is read");
        let expected = format!("suite-with-selection: {why}\n");
        assert_eq!((status, line), (1, expected), "{}", parent.display());
    }
    assert_eq!(changed(), earlier, "the refused run changed its directory");
}

/// Runs `work` on a thread of its own, on which the system call filters that `work` sets stay.
fn filtered(work: impl FnOnce() + Send) {
    std::thread::scope(|scope| {
        if let Err(panic) = scope.spawn(work).join() {
            std::panic::resume_unwind(panic);
        }
    });
}

/// The tool and its entry refuse a caller that is the kernel's overflow id ahead of their owner checks.
/// A filter answers the case's thread with that id for its effective user, while its files keep the
/// owner they have: a tool that asks an owner check first names a directory of another user.
#[test]
fn a_caller_that_reads_as_the_overflow_id_is_refused_ahead_of_each_owner_check() {
    if !alone("a_caller_that_reads_as_the_overflow_id_is_refused_ahead_of_each_owner_check") {
        return;
    }
    let scratch = Scratch::new("suite-overflow-id");
    let [stream, said] = ["stream.err", "said.txt"].map(|name| scratch.0.join(name));
    fs::write(&stream, "").expect("the stream's file is made");
    let text = fs::read_to_string("/proc/sys/kernel/overflowuid").expect("the kernel's file");
    let user = text.trim_end().parse().expect("a user id");
    filtered(|| {
        caller_refused(&overflowed(user), &stream, &said, || {
            answering(libc::SYS_geteuid, move |_| value(i64::from(user)));
        });
    });
}

/// The tool and its entry refuse a caller where the kernel refuses the open of its overflow file, or the
/// look at the file system that the opened file stands on: they
/// read the file themselves, and hand the rule no other text in its place.
#[test]
fn a_caller_is_refused_where_the_kernel_s_overflow_file_cannot_be_read() {
    if !alone("a_caller_is_refused_where_the_kernel_s_overflow_file_cannot_be_read") {
        return;
    }
    let scratch = Scratch::new("suite-overflow-unread");
    let [stream, said] = ["stream.err", "said.txt"].map(|name| scratch.0.join(name));
    fs::write(&stream, "").expect("the stream's file is made");
    // SAFETY: `geteuid` always succeeds.
    let user = unsafe { libc::geteuid() };
    let why = format!(
        "cannot tell whether the user {user} that runs the tool is the kernel's overflow id: \
         /proc/sys/kernel/overflowuid cannot be read: Permission denied (os error 13)"
    );
    for call in [libc::SYS_openat, libc::SYS_fstatfs] {
        filtered(|| {
            caller_refused(&why, &stream, &said, || {
                call_answered(call, libc::EACCES);
            });
        });
    }
}

/// In a user namespace that maps no user the caller reads as the kernel's overflow id, and so does the
/// owner of its files and of every other user's: an owner check passes them all. The tool and its entry
/// refuse to run there. The case makes a stream's file in a directory of mode 0700, which the entry
/// opens for the case's own user, and then restarts the test executable in such a namespace, where the
/// caller and the file's owner read as that one id: an entry that leaves such a caller to its owner
/// checks opens the file. A host that grants the case's user no such namespace leaves the case's body
/// unrun, as [`not_run`] states.
#[test]
fn a_caller_with_no_mapping_in_its_user_namespace_is_refused_by_the_tool_and_by_its_entry() {
    const NAME: &str =
        "a_caller_with_no_mapping_in_its_user_namespace_is_refused_by_the_tool_and_by_its_entry";
    const ROLE: &str = "KESTRIKE_SUITE_UNMAPPED_CALLER";
    const HOME: &str = "KESTRIKE_SUITE_UNMAPPED_HOME";
    let files = |home: &Path| ["stream.err", "said.txt"].map(|name| home.join(name));
    if crate::restart::started_alone(ROLE, &crate::restart::case_id(module_path!(), NAME)).is_some()
    {
        let home = std::env::var_os(HOME).expect("the case names its directory");
        let [stream, said] = files(Path::new(&home));
        // SAFETY: `geteuid` takes no argument and always succeeds.
        let user = unsafe { libc::geteuid() };
        let overflow = fs::read_to_string("/proc/sys/kernel/overflowuid").expect("the file");
        assert_eq!(format!("{user}\n"), overflow, "premise: the caller");
        let owner = fs::metadata(&stream).expect("the file's status").uid();
        assert_eq!(owner, user, "premise: the owner of the caller's file");
        caller_refused(&overflowed(user), &stream, &said, || {});
        return;
    }
    let unmapped = |mut command: Command, taken: bool| {
        // SAFETY: between `fork` and `execve` the child calls `unshare` alone, which takes one flag
        // word and is async-signal-safe, and builds its error from an error number.
        unsafe {
            command.pre_exec(move || match libc::unshare(libc::CLONE_NEWUSER) {
                0 if taken => Ok(()),
                0 => Err(io::Error::from_raw_os_error(libc::ECANCELED)),
                _ => Err(io::Error::last_os_error()),
            })
        };
        command
    };
    let probe = crate::restart::refused_start(unmapped(Command::new("/bin/sh"), false));
    match probe.raw_os_error() {
        Some(libc::ECANCELED) => {}
        // A kernel that is built without user namespaces answers `EINVAL` to that one flag.
        Some(
            libc::EPERM | libc::EACCES | libc::ENOSPC | libc::EUSERS | libc::ENOSYS | libc::EINVAL,
        ) => {
            not_run(&format!(
                "this host grants the case's user no user namespace ({probe})"
            ));
            return;
        }
        _ => panic!("the probe of a user namespace: {probe}"),
    }
    let scratch = Scratch::new("suite-unmapped");
    let [stream, _] = files(&scratch.0);
    fs::write(&stream, "").expect("the stream's file is made");
    appended(&stream).expect("the entry opens the file for the case's own user");
    let executable = std::env::current_exe().expect("the test executable");
    let mut role = unmapped(Command::new(executable), true);
    role.env(HOME, &scratch.0);
    crate::restart::rerun(role, module_path!(), NAME, ROLE);
}

/// An entry that has no copy of its standard error keeps the line of a start that is refused ahead
/// of any try of the replacement, and drops the line of a start that fails behind that try:
/// descriptor 2 is the entry's own until the try and may be the stream's file behind it. The case
/// runs in a process of its own, a second start of the test executable for this one case, since
/// on each refusal the entry sets a handler of SIGXFSZ and ignores SIGPIPE for its whole process, and
/// sets back neither: the process that runs the other cases keeps its settings. There the case runs
/// the entry's steps twice, each on a thread with a descriptor table of its own, whose descriptor
/// 2 it turns to a file of the case's, and gives them the error of a copy that could not be made
/// and a stream's file that stands. The first start names a program of one name of more bytes
/// than a file's name holds, which `exec_last` refuses before it tries a path: the entry returns
/// 126, its line stands in the case's file, and the stream's file holds no byte. An entry that
/// reads descriptor 2 as replaced ahead of that refusal drops the line. The second start names a
/// path with no entry, so the try runs and fails with descriptor 2 turned to the stream's file:
/// the entry returns 126, the case's file holds the first line and no other byte, and the
/// stream's file holds no byte. An entry that does not mark the try writes its line into the
/// stream's file.
#[test]
fn an_entry_with_no_copy_of_its_standard_error_keeps_its_line_ahead_of_its_try_and_drops_it_behind()
{
    if !alone(
        "an_entry_with_no_copy_of_its_standard_error_keeps_its_line_ahead_of_its_try_and_drops_it_behind",
    ) {
        return;
    }
    let scratch = Scratch::new("suite-entry-line");
    let [decoy, said, stream, absent] =
        ["decoy", "said.txt", "stream.err", "no-program"].map(|name| scratch.0.join(name));
    fs::write(&decoy, "").unwrap();
    fs::write(&stream, "").unwrap();
    let start = |program: OsString| {
        let words = [OsString::from(&stream), program];
        let own = said.clone();
        let on_thread = move |_: &[i32]| {
            let sink = File::options()
                .append(true)
                .create(true)
                .open(&own)
                .expect("the case's file opens");
            // SAFETY: `dup2` takes two descriptor numbers. The table is this thread's own, so the
            // call turns this thread's descriptor 2 to the case's file and leaves the leader's as
            // it is.
            let turned = unsafe { libc::dup2(sink.as_raw_fd(), 2) };
            assert_eq!(turned, 2, "{}", io::Error::last_os_error());
            entered(&words, Err(io::Error::other("no copy was made")))
        };
        // SAFETY: `on_thread` captures the entry's words and a path and no value that owns a
        // descriptor, and it returns a status. The case's file is opened in the thread and
        // dropped there; what the entry's steps open they drop ahead of their return, and what
        // they leave under the number 2 is a number of the thread's own table, which ends with
        // the thread.
        unsafe { apart(&decoy, on_thread) }
    };
    let program = "p".repeat(300);
    let line =
        format!("suite-with-selection: cannot start {program}: File name too long (os error 36)\n");
    assert_eq!(start(OsString::from(&program)), 126);
    assert_eq!(fs::read_to_string(&said).unwrap(), line);
    assert_eq!(fs::read_to_string(&stream).unwrap(), "");
    assert_eq!(start(absent.into_os_string()), 126);
    assert_eq!(
        fs::read_to_string(&said).unwrap(),
        line,
        "a line behind the try"
    );
    assert_eq!(
        fs::read_to_string(&stream).unwrap(),
        "",
        "the entry's line stands in the stream's file"
    );
}

/// Whether this process is a second start of the test executable for the case `name` alone, as its
/// arguments show. In the first start it makes that second one and waits for its pass. A case that changes
/// signal settings, or the descriptor 2, of its whole process runs in a process of its own; a filter that
/// refuses a setting stays on the thread. So does a case of a wait that can have no end: the thread that
/// waits ends with that process.
fn alone(name: &str) -> bool {
    const ROLE: &str = "KESTRIKE_SUITE_ALONE";
    let id = crate::restart::case_id(module_path!(), name);
    let second = crate::restart::started_alone(ROLE, &id).is_some();
    if !second {
        let executable = Command::new(std::env::current_exe().expect("the test executable"));
        crate::restart::rerun(executable, module_path!(), name, ROLE);
    }
    second
}

/// Has the kernel refuse the calling thread each setting of `signal`, and holds that it takes the
/// setting of the other of the two signals that the tool sets ahead of a line, SIGXFSZ and SIGPIPE.
fn refused_setting(signal: libc::c_int) {
    crate::process_support::argument_answered(
        libc::SYS_rt_sigaction,
        0,
        signal.cast_unsigned(),
        libc::EPERM,
    )
    .expect("premise: the kernel takes the filter");
    let caught = crate::stream::catch_file_size_signal().is_ok();
    // SAFETY: `signal` sets the disposition of SIGPIPE to ignore, which runs no handler.
    let ignored = unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) } != libc::SIG_ERR;
    assert_eq!(
        (caught, ignored),
        (signal != libc::SIGXFSZ, signal != libc::SIGPIPE),
        "premise: the kernel refuses the setting of {signal} alone"
    );
}

/// A run whose catch of SIGXFSZ the kernel refuses returns 1 and writes no line. Under that signal's
/// default action a write past the file size limit that moves no byte ends the process by the signal,
/// with no status. The case's standard error is a regular file under no limit, which would take the
/// line, so a run that writes one leaves its bytes there. Its `TMPDIR` resolves to nothing, so a run that
/// goes on behind the refused catch ends at that refusal, behind a line, and starts no command.
#[test]
fn a_run_that_cannot_catch_sigxfsz_returns_1_and_writes_no_line() {
    if !alone("a_run_that_cannot_catch_sigxfsz_returns_1_and_writes_no_line") {
        return;
    }
    let scratch = Scratch::new("suite-uncaught");
    let said = scratch.0.join("said.txt");
    let sink = File::create(&said).expect("the case's file is made");
    turned(sink.as_fd(), 2);
    std::env::set_current_dir(&scratch.0).expect("the case works in its directory");
    refused_setting(libc::SIGXFSZ);
    let absent = scratch.0.join("absent");
    let status = run_tool(Path::new("."), &[], Some(absent.as_os_str()));
    let said = fs::read_to_string(&said).expect("the case's file is read");
    assert_eq!((status, said.as_str()), (1, ""));
}

/// An entry whose catch of SIGXFSZ the kernel refuses returns the status of its refusal and writes no
/// line. The entry is given no words, so its line is the usage line and its status 2, and its copy of
/// its standard error is a regular file under no size limit, which would take the line. An entry
/// that drops the result of that setting leaves the line's bytes there.
#[test]
fn an_entry_that_cannot_catch_sigxfsz_returns_its_status_and_writes_no_line() {
    if !alone("an_entry_that_cannot_catch_sigxfsz_returns_its_status_and_writes_no_line") {
        return;
    }
    let scratch = Scratch::new("suite-entry-uncaught");
    let said = scratch.0.join("said.txt");
    let sink = File::create(&said).expect("the case's file is made");
    refused_setting(libc::SIGXFSZ);
    let status = entered(&[], Ok(sink));
    let said = fs::read_to_string(&said).expect("the case's file is read");
    assert_eq!((status, said.as_str()), (2, ""));
}

/// An entry whose ignore of SIGPIPE the kernel refuses returns the status of its refusal and writes no
/// line: under that signal's default action a write to a pipe with no reader ends the entry by the
/// signal, with no status. The entry is given no words, and its copy of its standard error is a pipe
/// whose reader stands, which would take the usage line. An entry that drops the result of that
/// setting leaves the line's bytes in the pipe.
#[test]
fn an_entry_that_cannot_ignore_sigpipe_returns_its_status_and_writes_no_line() {
    if !alone("an_entry_that_cannot_ignore_sigpipe_returns_its_status_and_writes_no_line") {
        return;
    }
    let (mut reader, writer) = io::pipe().expect("a pipe is made");
    refused_setting(libc::SIGPIPE);
    // The entry closes the pipe's one write end as it returns, so the read below ends.
    let status = entered(&[], Ok(File::from(OwnedFd::from(writer))));
    let mut said = String::new();
    reader.read_to_string(&mut said).expect("the pipe is read");
    assert_eq!((status, said.as_str()), (2, ""));
}

/// The one line that a run writes on its way to a refusal waits for no reader of a full pipe, also
/// where a `poll` would report room that another writer took by the write. The case answers each `poll`
/// of its thread with a report of room, the answer that such a race leaves the tool with, and gives the
/// process a full pipe that nobody reads as its standard error, on a descriptor that blocks. A run
/// whose `TMPDIR` resolves to nothing has its line to write: it returns 1, asks for no `poll`, and the pipe
/// holds the bytes that filled it alone. A run that writes on the descriptor it was given sleeps in that
/// write.
///
/// The pipe is the process's standard output as well, and a stop signal is recorded ahead of the run. A run
/// that makes no second open in either state sleeps in its write.
#[test]
fn a_run_s_one_line_waits_for_no_reader_of_a_pipe_that_filled_behind_the_poll() {
    if !alone("a_run_s_one_line_waits_for_no_reader_of_a_pipe_that_filled_behind_the_poll") {
        return;
    }
    let (mut reader, writer) = io::pipe().expect("a pipe is made");
    let held = filled(&writer);
    let (polls, ahead) = polls_counted();
    let ended = one_line(&writer, ahead).0;
    assert_eq!((ended, polls.load(Ordering::Relaxed)), (Ok(1), 0));
    let mut left = vec![0; held + 1];
    let read = reader.read(&mut left).expect("the pipe is read");
    assert!(left[..read] == vec![b'.'; held], "{read} of {held} bytes");
}

/// The same run writes its line where the pipe's last page has room for it, with no `poll`, although a stop
/// signal is recorded and each slot of the pipe is in use. A run that drops its line for the recorded signal,
/// or for the slot, leaves the pipe as it was.
#[test]
fn a_run_s_one_line_stands_behind_the_last_byte_of_a_pipe_whose_page_has_room() {
    if !alone("a_run_s_one_line_stands_behind_the_last_byte_of_a_pipe_whose_page_has_room") {
        return;
    }
    let (mut reader, mut writer) = io::pipe().expect("a pipe is made");
    // SAFETY: `fcntl` with `F_SETPIPE_SZ` takes the open descriptor of `writer` and an integer.
    let size = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETPIPE_SZ, 1) };
    assert!(size > 0, "{}", io::Error::last_os_error());
    writer.write_all(b".").expect("the pipe takes a byte");
    let (polls, ahead) = polls_counted();
    let (ended, line) = one_line(&writer, ahead);
    assert_eq!((ended, polls.load(Ordering::Relaxed)), (Ok(1), 0));
    let mut left = vec![0; libc::PIPE_BUF];
    let read = reader.read(&mut left).expect("the pipe is read");
    let left = String::from_utf8_lossy(&left[..read]);
    assert_eq!(left, format!(".{line}"));
}

/// The same run drops its line where it has no second open of a full pipe and its `poll` is refused: with
/// no word on the pipe's room, a write on the descriptor it was given would sleep there. The kernel refuses
/// each second open and each `poll` of the run's thread.
#[test]
fn a_run_with_no_second_open_drops_its_one_line_where_the_poll_is_refused() {
    if !alone("a_run_with_no_second_open_drops_its_one_line_where_the_poll_is_refused") {
        return;
    }
    let (mut reader, writer) = io::pipe().expect("a pipe is made");
    let held = filled(&writer);
    let (ended, _) = one_line(&writer, || {
        second_opens_refused();
        polls_refused().expect("premise: the kernel refuses each poll");
    });
    assert_eq!(ended, Ok(1));
    let mut left = vec![0; held + 1];
    let read = reader.read(&mut left).expect("the pipe is read");
    assert!(left[..read] == vec![b'.'; held], "{read} of {held} bytes");
}

/// The same run asks for room ahead of each piece of its line, and with no wait. The pipe has one page, which
/// the first piece takes, and the second piece finds none: the run drops it. The kernel refuses each second
/// open, and each `poll` that states a wait. A run that waits for room ahead of its second piece writes behind
/// that refusal and sleeps in the write.
#[test]
fn a_run_with_no_second_open_drops_the_rest_of_a_line_whose_first_piece_filled_the_pipe() {
    if no_killable_wait()
        || !alone(
            "a_run_with_no_second_open_drops_the_rest_of_a_line_whose_first_piece_filled_the_pipe",
        )
    {
        return;
    }
    let (mut reader, writer) = io::pipe().expect("a pipe is made");
    // SAFETY: `fcntl` with `F_SETPIPE_SZ` takes the open descriptor of `writer` and an integer.
    let size = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETPIPE_SZ, 1) };
    assert!(size > 0, "{}", io::Error::last_os_error());
    let long = PathBuf::from(format!("/{}", "x".repeat(libc::PIPE_BUF)));
    let (count, counted) = mpsc::channel();
    let why = "File name too long (os error 36)";
    let (ended, line) = one_line_on(&writer, long, why, move || {
        second_opens_refused();
        let _ = count.send(waiting_polls_refused());
    });
    assert_eq!(ended, Ok(1));
    let waited = counted.recv().expect("the run's thread counts its polls");
    assert_eq!(waited.load(Ordering::Relaxed), 0, "a look states a wait");
    let mut left = vec![0; 2 * libc::PIPE_BUF];
    let read = reader.read(&mut left).expect("the pipe is read");
    assert!(line.len() > read, "premise: the line has a second piece");
    let first = &line.as_bytes()[..libc::PIPE_BUF];
    assert!(&left[..read] == first, "{read} bytes");
}

/// Has the kernel refuse the calling thread each second open of a pipe, and holds that standard error has none.
fn second_opens_refused() {
    let flags = libc::O_WRONLY | libc::O_NONBLOCK | libc::O_CLOEXEC;
    argument_answered(libc::SYS_openat, 2, flags.cast_unsigned(), libc::EMFILE)
        .expect("premise: the kernel refuses each second open");
    let second = second_open(io::stderr().as_fd());
    assert!(
        second.is_none(),
        "premise: standard error has a second open"
    );
}

/// Fills the pipe of `writer` through an open of its own and returns the count of its bytes.
fn filled(writer: &io::PipeWriter) -> usize {
    let mut filler = File::options()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(format!("/proc/self/fd/{}", writer.as_raw_fd()))
        .expect("the pipe opens a second time");
    let mut held = 0;
    while let Ok(count) = filler.write(&[b'.'; libc::PIPE_BUF]) {
        held += count;
    }
    held
}

/// A count of the `poll` calls of a thread that has run the returned step, each of which reports room.
fn polls_counted() -> (Arc<AtomicUsize>, impl FnOnce() + Send) {
    let polled = Arc::new(AtomicUsize::new(0));
    let polls = Arc::clone(&polled);
    let step = move || {
        answering(POLL, move |_| {
            polls.fetch_add(1, Ordering::Relaxed);
            value(1)
        });
    };
    (polled, step)
}

/// [`one_line_on`] a parent that is absent.
fn one_line(
    writer: &io::PipeWriter,
    ahead: impl FnOnce() + Send + 'static,
) -> (Result<u8, RecvTimeoutError>, String) {
    let absent = Scratch::new("suite-no-reader").0.join("absent");
    let why = "No such file or directory (os error 2)";
    one_line_on(writer, absent, why, ahead)
}

/// Runs the tool with the `TMPDIR` `parent`, which does not resolve for the reason `why`, a stop signal recorded
/// and the pipe of `writer` as
/// the process's two streams, on a thread of its own behind `ahead`. It returns the status, or an error for a
/// run that has not ended in 20 seconds, and the one line that such a run has to write.
fn one_line_on(
    writer: &io::PipeWriter,
    parent: PathBuf,
    why: &str,
    ahead: impl FnOnce() + Send + 'static,
) -> (Result<u8, RecvTimeoutError>, String) {
    turned(writer.as_fd(), 2);
    let own = io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .expect("standard output is duplicated");
    turned(writer.as_fd(), 1);
    crate::process::INTERRUPT.record(libc::SIGTERM);
    let line = format!(
        "suite-with-selection: the work directory's parent {} cannot be resolved: {why}\n",
        parent.display()
    );
    let (done, ended) = mpsc::channel();
    std::thread::spawn(move || {
        ahead();
        let _ = done.send(run_tool(Path::new("."), &[], Some(parent.as_os_str())));
    });
    let ended = ended.recv_timeout(Duration::from_secs(20));
    turned(own.as_fd(), 1);
    (ended, line)
}

/// The copy of the markers into the judge's text ends at a recorded stop, ahead of its next piece, and so it
/// does for a file with no byte: the tool starts its first listing behind that copy. A copy that asks for no
/// stop hands the markers over, whatever their size, and the listing starts. The stop is recorded at the first
/// write of a copy of two pieces, whose first piece then stands alone, and ahead of the two later copies.
#[test]
fn a_stop_ends_the_copy_of_the_markers_ahead_of_its_next_piece_and_of_the_listing() {
    if !alone("a_stop_ends_the_copy_of_the_markers_ahead_of_its_next_piece_and_of_the_listing") {
        return;
    }
    let scratch = Scratch::new("suite-carried");
    let [spool, judged] = ["markers.txt", "run.txt"].map(|name| scratch.0.join(name));
    let opened = |held: &str| {
        fs::write(&spool, held).expect("the markers' file is written");
        let file = File::open(&spool).expect("the markers' file opens");
        let marked = false;
        let judged = File::create(&judged).expect("the judge's text is made");
        (Spool { file, marked }, judged)
    };
    let copied = |held: &str| {
        let (mut spool, mut judged) = opened(held);
        carried(&mut spool, &mut judged)
    };
    let stands = || fs::read_to_string(&judged).expect("the judge's text is read");
    copied("\nKilled\n").expect("no stop is recorded");
    assert_eq!(stands(), "\nKilled\n");
    let piece = "\nKilled\n".repeat((1 << 16) / 8);
    let (mut spool, mut judged) = opened(&format!("{piece}\nKilled\n"));
    let copy = aside(move || {
        let _writes = answering(libc::SYS_write, |_| {
            crate::process::INTERRUPT.record(libc::SIGTERM);
            continued()
        });
        carried(&mut spool, &mut judged)
    });
    let ended = returned(&copy, "the copy of two pieces");
    assert!(matches!(ended, Err(End::Stop(libc::SIGTERM))), "{ended:?}");
    assert!(stands() == piece, "{} bytes", stands().len());
    for held in ["\nKilled\n", ""] {
        let ended = copied(held);
        assert!(matches!(ended, Err(End::Stop(libc::SIGTERM))), "{ended:?}");
        assert_eq!(stands(), "");
    }
}

/// A marker that the tool found refuses the run though the markers' file is cut behind the find: the judge's
/// text then holds a line that the judge refuses as a marker. With no marker found, an empty file leaves that
/// text empty. A tool that takes the file alone for what it found hands the judge no marker.
#[test]
fn a_marker_that_the_tool_found_reaches_the_judge_though_its_file_is_cut() {
    let scratch = Scratch::new("suite-cut-markers");
    let [path, text] = ["markers.txt", "run.txt"].map(|name| scratch.0.join(name));
    for (line, found) in [("Killed\n", true), ("no marker\n", false)] {
        let mut spool = Spool {
            file: File::options()
                .read(true)
                .append(true)
                .create(true)
                .open(&path)
                .expect("the markers' file is made"),
            marked: false,
        };
        Markers::within(64, &mut spool)
            .take(line.as_bytes())
            .expect("the line is read");
        spool.file.set_len(0).expect("the file is cut");
        spool
            .file
            .rewind()
            .expect("the file is read from its start");
        let mut judged = File::create(&text).expect("the judge's text is made");
        carried(&mut spool, &mut judged).expect("no stop is recorded");
        let judged = fs::read_to_string(&text).expect("the judge's text is read");
        assert_eq!(judged.lines().any(judged_as_it_stands), found, "{judged:?}");
        assert_eq!(judged.is_empty(), !found, "{judged:?}");
    }
}

/// The entry takes its file's last line as ended at each line break of the judge's reader, whole:
/// the line breaks of one byte, and U+0085, U+2028 and U+2029 in their UTF-8 forms. A byte of such
/// a form alone, a lead byte with a part of its form, and a character that ends in the byte
/// `0x85` and is no line break each leave the line open, as does a byte behind a line break. The
/// entry reads three bytes, which can start inside the character ahead of the line break and are
/// then no UTF-8 text as a whole: the last byte of U+00E9 ahead of U+0085, and the last two bytes
/// of U+4E2D ahead of a line feed, end a line all the same, where a reading of the three bytes as
/// one text finds no line break in them.
///
/// White space that breaks no line leaves the line open, that of one byte, U+001F among it, and that of
/// two and three, where a reading that takes each white space for a line's end ends it. A line break in
/// more bytes than its form has, a line feed in two or three and U+0085 in three, leaves the line open
/// as well: such bytes are no UTF-8 text, and the reader of the markers reads replacement characters
/// there.
#[test]
fn the_entry_reads_a_line_s_end_at_each_whole_line_break_and_at_no_part_of_a_character() {
    let ended: [&[u8]; 12] = [
        b"\n",
        b"a\r",
        b"\x0b",
        b"\x0c",
        b"\x1c",
        b"\x1d",
        b"ab\x1e",
        "\u{85}".as_bytes(),
        "a\u{2028}".as_bytes(),
        "\u{2029}".as_bytes(),
        b"\xa9\xc2\x85",
        b"\xb8\xad\n",
    ];
    for tail in ended {
        assert!(ends_line(tail), "{tail:?}");
    }
    let open: [&[u8]; 18] = [
        b"",
        b"a",
        b"\x85",
        b"a\x85",
        "\u{c5}".as_bytes(),
        "\u{516c}".as_bytes(),
        b"\xe2\x80",
        b"\x80\xa8",
        b"\n.",
        b"a ",
        b"\t",
        b"\x1f",
        "\u{a0}".as_bytes(),
        "\u{2003}".as_bytes(),
        "\u{3000}".as_bytes(),
        b"\xc0\x8a",
        b"\xe0\x80\x8a",
        b"\xe0\x82\x85",
    ];
    for tail in open {
        assert!(!ends_line(tail), "{tail:?}");
    }
}

/// The fault's text of a [`Markers`] call, which is no other end.
fn fault(taken: Result<(), End>) -> String {
    match taken {
        Err(End::Fault(said)) => said,
        other => panic!("{other:?} is no fault"),
    }
}

/// The markers that a [`Markers`] wrote to `spool`, each behind a line feed and ahead of one, as the
/// judge's text is to hold it.
fn found(spool: &[u8]) -> Vec<&str> {
    let text = std::str::from_utf8(spool).expect("a marker is UTF-8 text");
    let lines: Vec<&str> = text.split_terminator('\n').collect();
    assert!(text.is_empty() || text.ends_with('\n'), "{text:?}");
    let marker = |lines: &[&'_ str]| matches!(lines, ["", _]);
    assert!(lines.chunks(2).all(marker), "{text:?}");
    lines.into_iter().skip(1).step_by(2).collect()
}

/// A line of a standard-error file of more bytes than the bound is a fault at the piece that would
/// pass the bound, ahead of the line's end, so the tool holds no more of a line than the bound. With
/// a bound of 8 bytes, two pieces of 4 bytes are taken and a ninth byte is the fault; a piece that
/// holds a whole line and then 9 bytes of the next is the fault too. A line of exactly the bound's
/// bytes is read for a marker, where a line end closes it and where the file's end does. A reader
/// that holds a line whole ahead of any bound takes the ninth byte.
#[test]
fn a_line_of_more_bytes_than_the_bound_is_a_fault_at_the_piece_that_passes_it() {
    let said = "cannot look for a marker: a line of a standard-error file holds more than 8 bytes";
    let mut unread = io::sink();
    let mut open = Markers::within(8, &mut unread);
    open.take(b"1234").unwrap();
    open.take(b"5678").unwrap();
    assert_eq!(fault(open.take(b"9")), said);
    let mut ended = Markers::within(8, &mut unread);
    assert_eq!(fault(ended.take(b"a line\n123456789\n")), said);
    let mut spool = Vec::new();
    let mut whole = Markers::within(10, &mut spool);
    whole.take(b"Terminated\nTermi").unwrap();
    whole.take(b"nated").unwrap();
    whole.close().unwrap();
    assert_eq!(found(&spool), ["Terminated", "Terminated"]);
}

/// The bound counts a line as the judge's reader cuts one: a carriage return and each other line
/// break of one byte end a line, as a line feed does, and so do U+0085, U+2028 and U+2029 in
/// their whole UTF-8 forms. With a bound of 8 bytes, two markers that
/// each end in a carriage return are taken and found, and so are two that a form feed and a file
/// separator end, where a reader that counts between line feeds alone holds 14 bytes as one line
/// and returns the fault. A line of 9 bytes with no break is the fault. Two markers around each
/// of the three longer line breaks are taken and found under 8 bytes, where a reader that counts
/// between line breaks of one byte alone holds them as one line and returns the fault. The byte
/// `0x85` with no lead byte ahead of it ends no line: two markers around it are one line of 13
/// bytes, the fault under 8. Inside a
/// character, as the second byte of U+00C5, that byte ends no line either: a marker's line that holds that
/// character is found whole, where a reader that cuts at the byte finds the line's rest alone.
#[test]
fn the_bound_counts_a_line_up_to_each_line_break_of_the_judge_s_reader() {
    let said = "cannot look for a marker: a line of a standard-error file holds more than 8 bytes";
    for written in [&b"Killed\rKilled\r"[..], b"Killed\x0cKilled\x1c"] {
        let mut spool = Vec::new();
        Markers::within(8, &mut spool).take(written).unwrap();
        assert_eq!(found(&spool), ["Killed", "Killed"], "{written:?}");
    }
    let mut unread = io::sink();
    let mut long = Markers::within(8, &mut unread);
    assert_eq!(fault(long.take(b"Killed\r123456789\r")), said);
    for wide in ["\u{85}", "\u{2028}", "\u{2029}"] {
        let written = format!("Killed{wide}Killed\n");
        let mut spool = Vec::new();
        let mut both = Markers::within(8, &mut spool);
        both.take(written.as_bytes()).unwrap();
        assert_eq!(found(&spool), ["Killed", "Killed"], "{wide:?}");
    }
    let mut lone = Markers::within(8, &mut unread);
    assert_eq!(fault(lone.take(b"Killed\x85Killed\n")), said);
    let inside = "a worker of \u{c5} exited (signal: 9, SIGKILL)\n";
    let mut spool = Vec::new();
    let mut whole = Markers::within(64, &mut spool);
    whole.take(inside.as_bytes()).unwrap();
    assert_eq!(found(&spool), [inside.trim_end()]);
}

/// What two test programs write to one standard-error file is two lines for the bound where the
/// first ends at a line break of more bytes than one. The runner's entry writes no line feed
/// behind such an end, which the case reads from [`ends_line`], so the two outputs meet with no
/// byte between them. The first is a line of 10 bytes and U+0085, U+2028 or U+2029, the second the marker
/// `Terminated` and its line feed, and the bound is 10 bytes: each line is within it, and the
/// two outputs together hold 23 or 24 bytes. The reader takes them as one piece and as two pieces cut
/// at each place, those inside the bytes of the line break among them, and finds the
/// marker each time. A reader that ends a counted line at a line break of one byte alone holds
/// the two outputs as one line and returns the fault. It takes them once more a byte at a time, which
/// cuts a line break of three bytes into three pieces: a reader that holds apart the last bytes of one
/// piece alone, and not those it held apart ahead of it, finds no line break there.
#[test]
fn two_outputs_that_meet_at_a_line_break_of_more_bytes_are_two_lines_for_the_bound() {
    for wide in ["\u{85}", "\u{2028}", "\u{2029}"] {
        let first = format!("a warning.{wide}");
        assert!(
            ends_line(first.as_bytes()),
            "the entry writes a line feed behind the first output"
        );
        let joined = [first.as_bytes(), b"Terminated\n"].concat();
        let mut cuts: Vec<Vec<&[u8]>> = (0..=joined.len())
            .map(|at| vec![&joined[..at], &joined[at..]])
            .collect();
        cuts.push(joined.chunks(1).collect());
        for cut in cuts {
            let mut spool = Vec::new();
            let mut markers = Markers::within(10, &mut spool);
            for piece in &cut {
                markers.take(piece).unwrap();
            }
            markers.close().unwrap();
            assert_eq!(found(&spool), ["Terminated"], "{wide:?} in {cut:?}");
        }
    }
}

/// The last bytes of a piece that open a character of more bytes than one stand apart from the
/// line until the bytes behind them show what they are, and are held to the bound then. With a
/// bound of 8 bytes, a piece of 7 bytes and the first two bytes of U+2028 is taken; where the
/// file ends there, those two are bytes of the line, 9 in all, and the file's end is the fault.
/// Where a piece follows that makes no line break of them, they are bytes of the line as well,
/// and that piece is the fault. Where the next piece holds the line break's last byte, the line
/// of 7 bytes ends ahead of the three, and the marker behind them is found. A lone lead byte at
/// a file's end is a byte of its line: under a bound that holds the line as it reads once
/// decoded, a marker's line that ends in such a byte is no marker.
#[test]
fn bytes_that_open_a_character_at_a_piece_s_end_are_held_to_the_bound_once_they_end_no_line() {
    let said = "cannot look for a marker: a line of a standard-error file holds more than 8 bytes";
    fn opened(spool: &mut dyn Write) -> Markers<'_> {
        let mut markers = Markers::within(8, spool);
        markers.take(b"1234567\xe2\x80").unwrap();
        markers
    }
    let mut unread = io::sink();
    assert_eq!(fault(opened(&mut unread).close()), said);
    assert_eq!(fault(opened(&mut unread).take(b"8")), said);
    let mut spool = Vec::new();
    let mut ended = opened(&mut spool);
    ended.take(b"\xa8Killed").unwrap();
    ended.close().unwrap();
    assert_eq!(found(&spool), ["Killed"]);
    let mut spool = Vec::new();
    let mut lone = Markers::within(16, &mut spool);
    lone.take(b"Killed\xe2").unwrap();
    lone.close().unwrap();
    assert!(spool.is_empty(), "{spool:?}");
}

/// The reader finds the markers of the judge's reader however its file is cut into two pieces.
/// Each text is three parts in a row, a part being the marker `Killed`, a line feed, U+0085 or
/// U+2028 in its whole UTF-8 form, one byte of such a form alone, or nothing, and the reader takes
/// the text as two pieces cut at each place. It finds as many markers as the whole text holds
/// lines that are `Killed`, once the text's bytes that are no UTF-8 text read as the replacement
/// character and it is cut at each line break that the crate's `text::is_line_break` names. Those
/// are the lines of the judge's reader where the text is UTF-8 text; that reader refuses any other.
/// A reader that takes a part of a line break's form for a line's end, that misses a line break
/// which two pieces hold between them, or that drops a byte it held apart finds another count.
#[test]
fn the_reader_finds_in_two_pieces_the_markers_of_the_whole_text() {
    let parts: [&[u8]; 10] = [
        b"Killed",
        b"\n",
        "\u{85}".as_bytes(),
        "\u{2028}".as_bytes(),
        b"\x85",
        b"\xc2",
        b"\xe2",
        b"\x80",
        b"\xa8",
        b"",
    ];
    let ends = |code: char| crate::text::is_line_break(u32::from(code));
    for first in parts {
        for second in parts {
            for third in parts {
                let text = [first, second, third].concat();
                let whole = String::from_utf8_lossy(&text);
                let expected = whole.split(ends).filter(|line| *line == "Killed").count();
                for at in 0..=text.len() {
                    let mut spool = Vec::new();
                    let mut markers = Markers::within(selector::READ_BYTES, &mut spool);
                    markers.take(&text[..at]).unwrap();
                    markers.take(&text[at..]).unwrap();
                    markers.close().unwrap();
                    assert_eq!(found(&spool).len(), expected, "{text:?} cut at {at}");
                }
            }
        }
    }
}

/// A line that is no UTF-8 text is held to the bound as it reads once decoded, and the tool counts
/// that length ahead of the decoded copy. With a bound of 8 bytes, a line of four bytes that are
/// each no UTF-8 text reads as four replacement characters, 12 bytes, and is the fault; a line of
/// two such bytes reads as 6 bytes and is taken, and the marker behind it is found. A reader that
/// leaves the decoded line to the bound of the selector's reader, 256 MiB, takes the first line.
/// With a bound of 9 bytes, three such bytes read as 9 and are taken, and one byte of text more is the
/// fault. A line of 1,001 such bytes under a bound of 3,000 reads as 3,003, and the call that finds the
/// fault asks the allocator for fewer bytes than that: a reader that decodes the line and then looks at
/// its length asks for them.
#[test]
fn a_line_that_passes_the_bound_once_decoded_is_a_fault_ahead_of_its_copy() {
    let said = |bound: u64| {
        format!(
            "cannot look for a marker: a line of a standard-error file holds more than {bound} bytes \
             once its bytes that are no UTF-8 text read as the replacement character"
        )
    };
    let mut unread = io::sink();
    let mut longer = Markers::within(8, &mut unread);
    assert_eq!(fault(longer.take(b"\xff\xff\xff\xff\n")), said(8));
    let mut spool = Vec::new();
    let mut within = Markers::within(8, &mut spool);
    within.take(b"\xff\xff\nKilled\n").unwrap();
    assert_eq!(found(&spool), ["Killed"]);
    let mut edge = Markers::within(9, &mut unread);
    edge.take(b"\xff\xff\xff\n")
        .expect("a line of the bound's bytes");
    assert_eq!(fault(edge.take(b"\xff\xff\xffa\n")), said(9));
    let mut long = Markers::within(3000, &mut unread);
    long.take(&[0xff; 1001])
        .expect("the line is within the bound");
    let (closed, bytes) = crate::heap::asked(|| long.close());
    assert_eq!(fault(closed), said(3000));
    assert!(bytes < 3003, "the close asked for {bytes} bytes");
}

/// A marker that its spool has no room for is a fault, also where the marker is short and stands in the
/// buffer until the flush: the spool answers each write as a full disk does, and its flush as a file's.
#[test]
fn a_marker_that_a_full_disk_has_no_room_for_is_a_fault() {
    struct Full;
    impl Write for Full {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::Error::from_raw_os_error(libc::ENOSPC))
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    assert_eq!(
        fault(Markers::within(8, &mut Full).take(b"Killed\n")),
        "cannot write the marker lines: No space left on device (os error 28)"
    );
}

/// The function that writes a stream's standard-error section returns the fault of a line that the
/// reader of the markers cannot take, so the tool ends at it and hands the judge no text that lacks a
/// marker of that line. The case gives [`section`] a file of three bytes that are each no UTF-8 text and
/// no line end, under a bound of 8 bytes: the line is within the bound, and reads as 9 bytes once
/// decoded, which the function finds as it closes the file's last line. The case runs in a process of
/// its own and turns descriptor 1 there to a file, which holds the tool's line on the section and the
/// three bytes behind it: no byte of the section reaches the test executable's standard output. A
/// section that drops the fault returns as if the file held no such line.
#[test]
fn a_section_returns_the_fault_of_a_line_that_passes_the_bound_once_decoded() {
    if !alone("a_section_returns_the_fault_of_a_line_that_passes_the_bound_once_decoded") {
        return;
    }
    let scratch = Scratch::new("suite-section");
    let [errors, printed] = ["tools.err", "printed.txt"].map(|name| scratch.0.join(name));
    fs::write(&errors, b"\xff\xff\xff").unwrap();
    let mut errors = File::open(&errors).expect("the section's file opens");
    let sink = File::create(&printed).expect("the case's file is made");
    let own = io::stdout()
        .as_fd()
        .try_clone_to_owned()
        .expect("standard output is copied");
    let mut spool = Vec::new();
    turned(sink.as_fd(), 1);
    let returned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        section(
            "tools",
            false,
            &mut errors,
            &mut Markers::within(8, &mut spool),
        )
    }));
    turned(own.as_fd(), 1);
    // A panic goes on once libtest's report of it reaches the standard output of the case again.
    let returned = returned.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    assert_eq!(
        fault(returned),
        "cannot look for a marker: a line of a standard-error file holds more than 8 bytes once its \
         bytes that are no UTF-8 text read as the replacement character"
    );
    let line = "suite-with-selection: what the test programs of the stream tools wrote to standard \
                error, apart from the judged text:\n";
    let printed = fs::read(&printed).expect("the case's file is read");
    assert_eq!(printed, [line.as_bytes(), b"\xff\xff\xff"].concat());
}

/// A work file that holds fewer bytes than it held is a fault of the copy that finds it so. A copy
/// hands over what the file holds up to its end as it stands when the copy starts, and a command
/// only appends to a work file, so a file that ends ahead of that end has lost bytes that the judge
/// was to read. The case makes two files of three pieces' bytes. The copy of the first hands every
/// byte over, and a second copy of it, behind a cut of the file to one byte, starts behind the
/// file's end and is the fault. The second file is cut to one byte more than a piece while its
/// copy hands the first piece over: the copy hands that byte over and is the fault, where a copy
/// that takes the early end for the file's end returns with two pieces' bytes less.
#[test]
fn a_work_file_that_ends_ahead_of_the_end_a_copy_found_is_a_fault() {
    const PIECE: usize = 1 << 16;
    const CUT: u64 = (1 << 16) + 1;
    let said = "cannot read the work file: it holds fewer bytes than it held";
    let scratch = Scratch::new("suite-pieces");
    let made = |name: &str| {
        let mut file = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(scratch.0.join(name))
            .expect("the work file is made");
        file.write_all(&vec![b'a'; 3 * PIECE]).unwrap();
        file.rewind().unwrap();
        file
    };
    let mut kept = made("kept.txt");
    let mut handed = 0;
    let copied = pieces(&mut kept, |piece| {
        handed += piece.len();
        Ok(())
    });
    copied.unwrap();
    assert_eq!(handed, 3 * PIECE);
    kept.set_len(1).unwrap();
    assert_eq!(fault(pieces(&mut kept, |_| Ok(()))), said);
    let mut cut = made("cut.txt");
    let shorter = cut
        .try_clone()
        .expect("the work file's descriptor is copied");
    let mut handed = 0;
    let copied = pieces(&mut cut, |piece| {
        if handed == 0 {
            shorter.set_len(CUT).unwrap();
        }
        handed += piece.len();
        Ok(())
    });
    assert_eq!(fault(copied), said);
    assert_eq!(handed, 1 + PIECE);
}

/// [`send`] returns the kernel's answer for a signal the tool sends a command. The case starts a
/// `sleep` and holds it unreaped, as the tool holds a call that runs. A signal number that the
/// kernel knows none of is refused, and `send` returns that error; SIGKILL is taken, and the
/// child's wait then reads its end by that signal. A `send` that drops the kernel's answer
/// returns no error for the first.
///
/// `send` rests on a child that the kernel does not reap by itself, and checks nothing of it.
/// The tool holds that by its refusal of a start; this case calls `send` with no run of the
/// tool, so it holds it through the cases' guard, [`sole_waiter`], ahead of the start of its
/// child: under an ignored SIGCHLD, or one set with `SA_NOCLDWAIT`, the case fails there and
/// sends no signal to an id that may name another process.
#[test]
fn a_send_that_the_kernel_refuses_returns_the_kernel_s_error() {
    const NO_SIGNAL: i32 = 4096;
    sole_waiter();
    let mut child = Command::new("sleep")
        .arg("600")
        .spawn()
        .expect("sleep starts");
    let refused = send(&child, NO_SIGNAL);
    let taken = send(&child, libc::SIGKILL);
    let status = child.wait().expect("the child is waited for");
    assert_eq!(
        refused.map_err(|error| error.raw_os_error()),
        Err(Some(libc::EINVAL))
    );
    taken.expect("the kernel takes SIGKILL for an unreaped child");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}

/// The longest that a case waits for the tool's wait on commands of the case. Such a wait returns some
/// hundredths of a second behind its commands' ends; the bound ends a wait that has no end.
const ENDS: Duration = Duration::from_secs(60);

/// Runs `work` on a thread of its own, and gives what it returns to the receiver.
fn aside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> mpsc::Receiver<T> {
    let (done, returned) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = done.send(work());
    });
    returned
}

/// What the work behind `returned`, which `what` names, returns. The case fails where it has not
/// returned in [`ENDS`], and where it panicked.
fn returned<T>(returned: &mpsc::Receiver<T>, what: &str) -> T {
    returned
        .recv_timeout(ENDS)
        .unwrap_or_else(|error| panic!("{what} did not return in {ENDS:?}: {error}"))
}

/// Waits until `event` holds, looking every 5 ms. The case fails with `what` where it has not in [`ENDS`].
fn until(what: &str, event: impl Fn() -> bool) {
    until_within(ENDS, what, event);
}

/// [`until`] with `bound` in the place of [`ENDS`].
fn until_within(bound: Duration, what: &str, event: impl Fn() -> bool) {
    let begun = Instant::now();
    while !event() {
        assert!(begun.elapsed() < bound, "{what} in {bound:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether the kernel refuses the request of a command that a case starts to be traced by the thread
/// that starts it, as [`not_run`] then says. A case that needs such a command then judges nothing.
fn untraced() -> bool {
    let refusal = crate::restart::untraceable();
    if let Some(refusal) = &refusal {
        not_run(&format!(
            "this host refuses a command's request to be traced ({refusal})"
        ));
    }
    refusal.is_some()
}

/// A start whose trace request the kernel refuses is told from a start that fails for another cause,
/// and a case of a traced command ends there with its line, or fails there where
/// `KESTRIKE_REQUIRE_BODY` asks for its body. Here a filter answers the request with
/// `EPERM`. A case that hands such a command to [`ended`] reads the fault of a command that cannot be
/// started, and fails for the host's refusal.
#[test]
fn a_refused_trace_request_leaves_a_case_of_a_traced_command_unjudged() {
    const NAME: &str = "a_refused_trace_request_leaves_a_case_of_a_traced_command_unjudged";
    const ROLE: &str = "KESTRIKE_SUITE_REFUSED_TRACE";
    const REQUIRED: &str = "KESTRIKE_REQUIRE_BODY";
    if crate::restart::started_alone(ROLE, &crate::restart::case_id(module_path!(), NAME)).is_none()
    {
        let mut passes = Command::new(std::env::current_exe().expect("the test executable"));
        passes.env_remove(REQUIRED);
        crate::restart::rerun(passes, module_path!(), NAME, ROLE);
        let mut fails = Command::new(std::env::current_exe().expect("the test executable"));
        fails.env(REQUIRED, "1");
        let (.., said) = crate::restart::rerun_failed(fails, module_path!(), NAME, ROLE);
        let why = "not run where KESTRIKE_REQUIRE_BODY requires the case's body: this host refuses a \
                   command's request to be traced (Operation not permitted (os error 1))";
        assert!(said.contains(why), "{said}");
        return;
    }
    call_answered(libc::SYS_ptrace, libc::EPERM);
    let refusal = crate::restart::untraceable().and_then(|refusal| refusal.raw_os_error());
    assert_eq!(refusal, Some(libc::EPERM), "the refused request");
    assert!(untraced());
}

/// A command that stops under a trace is a fault of the wait, and the tool leaves no such command
/// behind. The case's command asks, ahead of its `execve`, to be traced by its parent, so it stops
/// at that `execve` and the kernel reports the stop to the parent's wait: a status that is neither
/// a code nor a signal that ended the command. [`ended`] returns the fault of a wait, and the
/// case's thread then has no child: the tool killed the command and read its end. A wait that
/// takes the stop for the command's end returns no fault.
///
/// The case reads that from the kernel and from no process id: an id that the command reports
/// is one of the command's own namespace, which need not be the test process's. Ahead of
/// `ended` and behind it the case asks, without a wait and without taking a status, for a child
/// of its own thread that has ended. The kernel answers `ECHILD` where the thread has no child,
/// and that answer alone passes: an answer that names no child says that a child stands and has
/// not ended, and an answer that names one says that it ended and stands unreaped, as the
/// command does where the tool kills it and does not wait for it. The question holds for a
/// command that is started on the case's own thread, as `ended` starts its calls on the thread
/// that calls it, and for a thread that starts no other child, which the answer ahead of
/// `ended` holds: it looks at no child that another case's thread started.
///
/// `ended` kills the command by its id, which names it only while the kernel does not reap the
/// process's children by itself. The tool holds that by its refusal of a start; this case calls
/// `ended` with no run of the tool, so it holds it through the cases' guard, [`sole_waiter`],
/// ahead of that call: under an ignored SIGCHLD, or one set with `SA_NOCLDWAIT`, the case fails
/// there and starts no command.
///
/// The stop at the `execve` is a SIGTRAP, and a command that has that signal blocked gets none:
/// the signal stays pending, the command runs to its own end, and the wait reads an end and no
/// fault. A command inherits its mask from the thread that starts it. So the command's hook is
/// the crate's [`try_trace_me`](crate::restart::try_trace_me), which unblocks SIGTRAP in the
/// command alone ahead of its request, and the case holds that: its thread blocks SIGTRAP for
/// the start, as a test runner that was started with the signal blocked hands it to each
/// command, and sets its own mask back behind `ended`. A hook that asks for the trace and
/// unblocks nothing fails the case at the fault it reads.
///
/// The case runs in a process of its own and waits for `ended` no longer than [`ENDS`]: a tool that
/// leaves the command stopped waits for an end that nothing brings.
///
/// With two traced commands, [`ended_by`] reaps both ahead of its return. Beside a command that does not
/// start, the fault is that start's, and the stop is read in the wait behind it. With
/// `listed` false the kernel refuses each open of the thread from the SIGKILL on: the tool reads the
/// command's end with no descriptor of its own.
#[test]
fn a_command_that_stops_under_a_trace_is_a_fault_of_the_wait_and_is_reaped() {
    if untraced()
        || !alone("a_command_that_stops_under_a_trace_is_a_fault_of_the_wait_and_is_reaped")
    {
        return;
    }
    let absent = Command::new("/dev/null/absent");
    let unstarted = "cannot start /dev/null/absent: Not a directory (os error 20)";
    let rows = [
        (None, true, STOPPED),
        (Some(stops_under_a_trace()), true, STOPPED),
        (Some(absent), true, unstarted),
        (None, false, STOPPED),
    ];
    for (beside, listed, said) in rows {
        returned(
            &aside(move || a_traced_command_is_ended(beside, listed, said)),
            &format!("the wait behind {said:?}, threads listed: {listed},"),
        );
    }
}

/// A command that stops at its `execve` under a trace of the thread that starts it. It holds neither of
/// the case's streams: a case that fails leaves it behind, and [`alone`] waits for the end of both.
fn stops_under_a_trace() -> Command {
    let mut call = Command::new("sleep");
    call.arg("30").stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: between `fork` and `execve` the command calls `try_trace_me` alone, whose calls are
    // async-signal-safe.
    unsafe { call.pre_exec(crate::restart::try_trace_me) };
    call
}

/// Blocks SIGTRAP in the calling thread, or unblocks it, as `how` says, and returns whether the signal
/// stood blocked there ahead of the call.
fn trap(how: libc::c_int) -> io::Result<bool> {
    // SAFETY: the zeroed bytes are a valid `sigset_t`, which `sigemptyset` initializes and to
    // which `sigaddset` adds the one signal. `pthread_sigmask` reads that set and writes the
    // calling thread's mask as it stood through its last pointer, which names a live value
    // that `sigismember` then reads.
    let (changed, stood) = unsafe {
        let mut only: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut only);
        libc::sigaddset(&raw mut only, libc::SIGTRAP);
        let mut earlier: libc::sigset_t = std::mem::zeroed();
        let changed = libc::pthread_sigmask(how, &raw const only, &raw mut earlier);
        (
            changed,
            libc::sigismember(&raw const earlier, libc::SIGTRAP) == 1,
        )
    };
    match changed {
        0 => Ok(stood),
        error => Err(io::Error::from_raw_os_error(error)),
    }
}

/// Whether no process or thread of the id `id` is left for this process to wait for.
fn collected(id: libc::pid_t) -> bool {
    let mut status = 0;
    // SAFETY: `waitpid` writes one status through the pointer, which names a live `c_int`, and
    // returns at once under `WNOHANG`.
    let waited = unsafe { libc::waitpid(id, &raw mut status, libc::WNOHANG | libc::__WALL) };
    waited == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
}

fn a_traced_command_is_ended(beside: Option<Command>, listed: bool, said: &str) {
    sole_waiter();
    // The id of a child of this thread that has ended and stands unreaped, 0 where a child of the
    // thread stands and none has ended, or the error of the question, `ECHILD` for no child.
    let ended_child = || {
        // SAFETY: the zeroed bytes are a valid `siginfo_t`, a C structure of integers and
        // pointers.
        let mut found: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let asked = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT | libc::__WNOTHREAD;
        // SAFETY: `waitid` writes at most one `siginfo_t` through the pointer, which names a live
        // one. `WNOWAIT` takes no status from a child, and `__WNOTHREAD` holds the question to
        // the children of this thread.
        match unsafe { libc::waitid(libc::P_ALL, 0, &raw mut found, asked) } {
            // SAFETY: `waitid` returned 0, so `found` holds the child it names, or the zeroed
            // bytes where it names none; its `si_pid` is an integer in either.
            0 => Ok(unsafe { found.si_pid() }),
            _ => Err(io::Error::last_os_error().raw_os_error()),
        }
    };
    assert_eq!(
        ended_child(),
        Err(Some(libc::ECHILD)),
        "the case's thread has a child ahead of its command"
    );
    let mut chains: Vec<_> = std::iter::once(stops_under_a_trace())
        .chain(beside)
        .map(|call| (vec![call], None))
        .collect();
    let sender = |child: &Child, signal| {
        if !listed {
            call_answered(libc::SYS_openat, libc::EMFILE);
        }
        send(child, signal)
    };
    // The command inherits SIGTRAP blocked from this thread, and its hook is to unblock it.
    let stood = trap(libc::SIG_BLOCK).expect("the thread's mask is changed");
    let waited = ended_by(&mut chains, |_| Ok(()), &sender).map(drop);
    if !stood {
        trap(libc::SIG_UNBLOCK).expect("the thread's mask is set back");
    }
    assert_eq!(fault(waited), said);
    assert_eq!(fs::read_dir("/proc/self/task").is_ok(), listed, "premise");
    assert_eq!(
        ended_child(),
        Err(Some(libc::ECHILD)),
        "a command is still a child of the case's thread"
    );
}

/// The fault of a wait that read the stop of [`stops_under_a_trace`]: SIGTRAP in the second byte of the
/// wait status and `0x7f` in the first.
const STOPPED: &str = "cannot wait for sleep: its wait status 0x57f is no end, as of a command that \
                       stopped under a trace";

/// A wait status gives a number where the command has ended, and none where it has not. The rows are
/// raw statuses of the kernel's wait: an exit code in the second byte, a signal's number in the low
/// seven bits, with the flag `0x80` where the command left a core, a stop's signal behind `0x7f`, and
/// the one word of a continuation. A decode that takes each status for an end panics at the stop, or
/// gives a number for it.
#[test]
fn a_wait_status_gives_a_number_only_where_the_command_has_ended() {
    let rows = [
        (0x0000, Some(0)),
        (0x6500, Some(101)),
        (0x0009, Some(137)),
        (0x0086, Some(134)),
        (0x057f, None),
        (0x137f, None),
        (0xffff, None),
    ];
    for (raw, number) in rows {
        assert_eq!(end_of(ExitStatus::from_raw(raw)), number, "{raw:#06x}");
    }
}

/// A traced command can report a stop through its wait status while still alive.
#[test]
fn a_traced_command_that_a_stop_signal_stops_is_killed_and_waited_for() {
    if untraced() || !alone("a_traced_command_that_a_stop_signal_stops_is_killed_and_waited_for") {
        return;
    }
    sole_waiter();
    stop_signals_are_recorded();
    let mut call = Command::new("cat");
    // The pipe's writer stands until the case returns, so the command does not end by itself.
    let (input, _open) = io::pipe().expect("a pipe is made");
    call.stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: between `fork` and `execve` the command calls `try_trace_me` and `trap` alone, whose
    // calls are async-signal-safe.
    unsafe {
        call.pre_exec(|| {
            crate::restart::try_trace_me()?;
            trap(libc::SIG_BLOCK).map(drop)
        })
    };
    let (ask, asked) = mpsc::channel();
    let waited = aside(move || {
        let sender = |child: &Child, signal| {
            ask.send((child.id(), signal)).expect("the case reads");
            send(child, signal)
        };
        let interrupt = |_: &[bool]| {
            // SAFETY: `libc::SIGINT` is a valid signal number for `raise`.
            assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
            Ok(())
        };
        fault(ended_by(&mut [(vec![call], None)], interrupt, &sender).map(drop))
    });
    let said = returned(&waited, "the wait for a command that a stop signal stopped");
    let stop = "its wait status 0x27f is no end, as of a command that stopped under a trace";
    assert_eq!(said, format!("cannot wait for cat: {stop}"));
    let sent: Vec<_> = asked.try_iter().collect();
    let [(id, libc::SIGINT), (again, libc::SIGKILL)] = sent[..] else {
        panic!("the signals of the command: {sent:?}");
    };
    assert_eq!(id, again);
    let id = libc::pid_t::try_from(id).expect("a process id");
    assert!(collected(id), "the command was not waited for");
}

/// A signal that a case's sender was asked for: the id of the call, the signal and the call held by a
/// pidfd, whose drop ends it.
type Asked = (libc::pid_t, i32, Pinned);

/// A sender that refuses SIGKILL with `EPERM`, as the kernel refuses a signal to a process of another
/// user, and sends every other signal. It names each to `ask` first. The call stands unreaped then, since
/// the thread that waits for it runs the sender, so the held process is the call.
fn refusing(ask: mpsc::Sender<Asked>) -> impl Fn(&Child, i32) -> io::Result<()> + Send {
    move |child, signal| {
        let held = Pinned::child(child);
        ask.send((held.pid, signal, held)).expect("the case reads");
        match signal {
            libc::SIGKILL => Err(io::Error::from_raw_os_error(libc::EPERM)),
            signal => send(child, signal),
        }
    }
}

/// Has `call` start with SIGTERM at its default action and unblocked, whatever the test executable
/// inherited: a shell sets no trap for a signal that it was started with as ignored.
fn acts_on_sigterm(call: &mut Command) {
    // SAFETY: between `fork` and `execve` the command calls `signal`, `sigemptyset`, `sigaddset` and
    // `pthread_sigmask` alone, which are async-signal-safe, and builds an error from an error number.
    // The zeroed bytes are a valid `sigset_t`, and a null pointer takes no earlier mask.
    unsafe {
        call.pre_exec(|| {
            if libc::signal(libc::SIGTERM, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            let mut only: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&raw mut only);
            libc::sigaddset(&raw mut only, libc::SIGTERM);
            match libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const only, std::ptr::null_mut()) {
                0 => Ok(()),
                error => Err(io::Error::from_raw_os_error(error)),
            }
        })
    };
}

/// A command that ends by a SIGTERM and holds neither of the case's streams.
fn sleeps_beside() -> Command {
    let mut beside = Command::new("sleep");
    beside.arg("60").stdout(Stdio::null()).stderr(Stdio::null());
    acts_on_sigterm(&mut beside);
    beside
}

/// A host whose kernel refuses the look for a traced command's threads has it said once, and each command
/// is waited for as before. The kernel refuses each `waitid` of the case's thread: behind two runs of a command
/// that the tool looks at more than once, standard error holds one line, and each run returns its command's status.
#[test]
fn a_refused_look_for_a_traced_command_s_threads_is_said_once() {
    if !alone("a_refused_look_for_a_traced_command_s_threads_is_said_once") {
        return;
    }
    sole_waiter();
    let scratch = Scratch::new("suite-refused-look");
    let said = scratch.0.join("said.txt");
    let sink = File::create(&said).expect("the case's file is made");
    turned(sink.as_fd(), 2);
    let run = aside(|| {
        call_answered(libc::SYS_waitid, libc::EPERM);
        [3, 0].map(|status| {
            let mut call = Command::new("sh");
            call.args(["-c", &format!("sleep 0.1; exit {status}")]);
            ended(&mut [(vec![call], None)], |_| Ok(())).ok()
        })
    });
    let statuses = returned(&run, "the tool's wait");
    assert_eq!(statuses, [Some(vec![3]), Some(vec![0])]);
    let line = "suite-with-selection: cannot look for the threads of a traced command: \
                Operation not permitted (os error 1)\n";
    let said = fs::read_to_string(&said).expect("the case's file is read");
    assert_eq!(said, line);
}

/// Ends of processes that are no command of the tool hold back no stop signal. The case's thread has more
/// ended children than one pass takes, twice [`READS`] and one, ahead of a command that runs, and a stop is
/// recorded. At the command's signal the tool has taken [`READS`] of those ends. A tool that takes every end
/// ahead of its look at the stop has taken all of them by then, and sends no signal while others come.
#[test]
fn a_recorded_stop_is_sent_behind_a_bounded_count_of_other_ends() {
    if !alone("a_recorded_stop_is_sent_behind_a_bounded_count_of_other_ends") {
        return;
    }
    sole_waiter();
    crate::process::INTERRUPT.record(libc::SIGTERM);
    let run = aside(|| {
        let others: Vec<u32> = (0..=2 * READS)
            .map(|_| Command::new("true").spawn().expect("a process starts").id())
            .collect();
        let stands = |id: &&u32| {
            let left = libc::WEXITED | libc::WNOWAIT;
            matches!(crate::process_support::report(**id, left), Ok(Some(_)))
        };
        let standing = || others.iter().filter(stands).count();
        until("each process has ended", || standing() == others.len());
        let at_the_signal = AtomicUsize::new(0);
        let sender = |child: &Child, signal| {
            at_the_signal.store(standing(), Ordering::Relaxed);
            send(child, signal)
        };
        let run = ended_by(&mut [(vec![sleeps_beside()], None)], |_| Ok(()), &sender);
        assert!(matches!(run, Err(End::Stop(libc::SIGTERM))), "{run:?}");
        at_the_signal.into_inner()
    });
    assert_eq!(returned(&run, "the tool's wait"), READS + 1);
}

/// A command that stopped under a trace stays the tool's where the kernel refuses to kill it, and the
/// tool goes on with its other commands. The case hands [`ended_by`] a sender that refuses SIGKILL, as
/// the kernel refuses a signal to a process of another user, and sends every other signal. A second
/// command runs beside the stopped one: it gets the fault's SIGTERM and is waited for while the stopped
/// one stands. By then the function has not returned, and standard error holds the one line that names
/// SIGKILL by its number. That line comes behind the other command's SIGTERM: at that send the file holds
/// no byte. The case then ends the stopped command: the function returns the
/// fault of the stop, the command has been waited for, and the sender was asked for no other signal. A
/// tool that lets the command go returns at once and leaves it stopped, with no line, and one that
/// blocks in its wait for the command leaves the second one's end unread.
///
/// With `interrupted`, the case expects a SIGTERM request followed by a SIGINT request for the second
/// command.
#[test]
fn a_traced_command_whose_kill_is_refused_stays_the_tool_s_until_it_has_ended() {
    if untraced()
        || !alone("a_traced_command_whose_kill_is_refused_stays_the_tool_s_until_it_has_ended")
    {
        return;
    }
    sole_waiter();
    stop_signals_are_recorded();
    for interrupted in [false, true] {
        a_refused_kill_is_waited_out(interrupted);
    }
}

fn stop_signals_are_recorded() {
    // A background job can inherit an ignored SIGINT disposition. `install_handlers` preserves that
    // disposition.
    // SAFETY: `SIG_DFL` is a valid disposition for SIGINT, and this process runs one case.
    let earlier = unsafe { libc::signal(libc::SIGINT, libc::SIG_DFL) };
    assert_ne!(earlier, libc::SIG_ERR, "{}", io::Error::last_os_error());
    crate::process::install_handlers().expect("the stop signals are handled");
}

/// When `interrupted` is true, the thread running `sender` receives SIGINT before [`refusing`] handles
/// SIGKILL.
fn a_refused_kill_is_waited_out(interrupted: bool) {
    let scratch = Scratch::new("suite-refused-kill");
    let said = scratch.0.join("said.txt");
    let sink = File::create(&said).expect("the case's file is made");
    turned(sink.as_fd(), 2);
    let (ask, asked) = mpsc::channel();
    let lines = said.clone();
    let waited = aside(move || {
        let refusing = refusing(ask);
        let sender = |child: &Child, signal| {
            if interrupted && signal == libc::SIGKILL {
                // SAFETY: `libc::SIGINT` is a valid signal number for `raise`.
                assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
            }
            if signal == libc::SIGTERM {
                let ahead = fs::read_to_string(&lines).expect("the case's file is read");
                assert_eq!(ahead, "", "a line went ahead of the other command's signal");
            }
            refusing(child, signal)
        };
        let chains = &mut [
            (vec![stops_under_a_trace()], None),
            (vec![sleeps_beside()], None),
        ];
        fault(ended_by(chains, |_| Ok(()), &sender).map(drop))
    });
    let (stopped, signal, stands) = returned(&asked, "the kill of the stopped command");
    assert_eq!(signal, libc::SIGKILL);
    let (other, signal, ends) = returned(&asked, "the fault's signal");
    assert!(
        other != stopped && signal == libc::SIGTERM,
        "{signal} went to {other}, {stopped} stopped"
    );
    // The drop of a held process ends it, so each stands until the tool has read the end.
    let interrupt = interrupted.then(|| returned(&asked, "the recorded stop signal"));
    if let Some((id, signal, _)) = &interrupt {
        assert_eq!((*id, *signal), (other, libc::SIGINT), "{stopped} stopped");
    }
    until("the other command's end was not read", || ends.reaped());
    assert_eq!(
        waited.recv_timeout(Duration::from_millis(500)),
        Err(RecvTimeoutError::Timeout),
        "the tool let a command go that it could not end"
    );
    let line = "suite-with-selection: cannot send signal 9 to sleep: Operation not permitted \
                (os error 1)\n";
    let read = || fs::read_to_string(&said).expect("the case's file is read");
    until("no line names the refused signal", || !read().is_empty());
    assert_eq!(read(), line, "while the command stands");
    assert!(
        stands.signal(libc::SIGKILL).expect("the kill is sent"),
        "the command stands"
    );
    let said = returned(&waited, "the wait for a command that has ended");
    assert_eq!(said, STOPPED);
    assert!(stands.reaped(), "the command was not waited for");
    assert_eq!(read(), line, "behind the command's end");
    let further: Vec<_> = asked
        .try_iter()
        .map(|(id, signal, _)| (id, signal))
        .collect();
    assert_eq!(further, [], "the tool sent a further signal");
}

/// A wait that the kernel refuses behind the SIGKILL of a stopped command is said in one line that names the
/// command, and the fault stays the stop's. From that send on the kernel answers each wait of the tool's
/// thread for a call with `EINVAL`. A tool that drops the refusal ends with no word of a command whose end
/// it has not read.
#[test]
fn a_refused_wait_behind_the_kill_of_a_stopped_command_is_said_with_its_name() {
    if untraced()
        || !alone("a_refused_wait_behind_the_kill_of_a_stopped_command_is_said_with_its_name")
    {
        return;
    }
    sole_waiter();
    let scratch = Scratch::new("suite-refused-wait");
    let said = scratch.0.join("said.txt");
    let sink = File::create(&said).expect("the case's file is made");
    turned(sink.as_fd(), 2);
    let waited = aside(|| {
        let sender = |child: &Child, signal| {
            call_answered(libc::SYS_wait4, libc::EINVAL);
            send(child, signal)
        };
        let chains = &mut [(vec![stops_under_a_trace()], None)];
        fault(ended_by(chains, |_| Ok(()), &sender).map(drop))
    });
    let fault = returned(&waited, "the wait that the kernel refuses");
    assert_eq!(fault, STOPPED);
    assert_eq!(
        fs::read_to_string(&said).expect("the case's file is read"),
        "suite-with-selection: cannot wait for sleep: Invalid argument (os error 22)\n"
    );
}

/// A command that stopped under a trace, whose SIGKILL the kernel takes and which does not end yet, holds
/// no other command from the fault's SIGTERM. The case's sender takes the SIGKILL and sends it at the
/// other command's SIGTERM alone: a tool that waits for the stopped command first asks for no SIGTERM,
/// and waits without end.
#[test]
fn a_stopped_command_that_has_not_ended_yet_holds_no_other_from_its_signal() {
    if untraced()
        || !alone("a_stopped_command_that_has_not_ended_yet_holds_no_other_from_its_signal")
    {
        return;
    }
    sole_waiter();
    let waited = aside(|| {
        let stands = std::cell::Cell::new(None);
        let sender = |child: &Child, signal| {
            if signal == libc::SIGKILL {
                stands.set(Some(Pinned::child(child)));
                return Ok(());
            }
            // The drop of the held process sends it SIGKILL.
            drop(
                stands
                    .take()
                    .expect("the stopped command's signal went ahead"),
            );
            send(child, signal)
        };
        let chains = &mut [
            (vec![stops_under_a_trace()], None),
            (vec![sleeps_beside()], None),
        ];
        fault(ended_by(chains, |_| Ok(()), &sender).map(drop))
    });
    let said = returned(&waited, "the wait beside a command that ends late");
    assert_eq!(said, STOPPED);
}

/// The end of the fault of a look that read the stop of a role by SIGSTOP, whose number differs by
/// architecture.
fn stopped_by_sigstop() -> String {
    format!(
        ": its wait status {:#x} is no end, as of a command that stopped under a trace",
        (libc::SIGSTOP << 8) | 0x7f
    )
}

/// The variable that names the start of [`stops_with_two_threads`].
const THREADS: &str = "KESTRIKE_SUITE_TRACED_THREADS";
/// The variable that names the case's directory to that start.
const AT: &str = "KESTRIKE_SUITE_TRACED_AT";

/// A command that the tool traces in two of its threads holds no other command from its signal, and is
/// waited for whole. The first chain of the case is this test executable in the role of
/// [`stops_with_two_threads`], whose first thread the tool traces, and in the first row the second as
/// well; the second chain is a shell that records a SIGTERM and ends. Once each traced thread reads as
/// traced by the tool's thread and the shell's trap stands, the first thread stops. The tool returns the
/// fault of that stop, the shell has its SIGTERM, and neither thread is left to wait for.
///
/// The kernel keeps the traced second thread, once SIGKILL has ended it, until the tool reads its end,
/// and reports the command's end behind that. A tool that waits for the command alone waits without
/// end, and the shell gets no signal where that wait stands ahead of the fault. The second row is the
/// control: the kernel takes an untraced second thread away by itself. In the third the kernel refuses
/// each open of the tool's thread from the SIGKILL on, as under a full descriptor table: a tool that
/// reads the threads' ids from `/proc` finds none, and waits without end.
#[test]
fn a_command_traced_in_two_threads_holds_no_other_from_its_signal_and_is_waited_for() {
    const NAME: &str =
        "a_command_traced_in_two_threads_holds_no_other_from_its_signal_and_is_waited_for";
    in_the_role_of_threads(NAME);
    if untraced() || !alone(NAME) {
        return;
    }
    sole_waiter();
    for (traced, opens) in [(true, true), (false, true), (true, false)] {
        let scratch = Scratch::new("suite-two-threads");
        let [second, waits, threads, signals, printed] =
            ["second", "waits", "threads", "signals", "printed"].map(|name| scratch.0.join(name));
        if traced {
            fs::write(&second, "").unwrap();
        }
        let executable = std::env::current_exe().expect("the test executable");
        let (role, start) = in_threads(NAME, &scratch.0);
        let mut shell = Command::new("/bin/sh");
        shell
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .args([
                "-c",
                "trap 'echo TERM >> \"$1\"; exit 0' TERM; : > \"$2\"; \
                 while kill -0 \"$PPID\"; do sleep 0.01; done",
                "sh",
            ])
            .args([&signals, &waits]);
        acts_on_sigterm(&mut shell);
        let waited = aside(move || {
            // SAFETY: `gettid` takes no argument and always succeeds.
            let tracer = unsafe { libc::gettid() };
            let sender = |child: &Child, signal| {
                if signal == libc::SIGKILL && !opens {
                    call_answered(libc::SYS_openat, libc::EMFILE);
                }
                send(child, signal)
            };
            let chains = &mut [(vec![role], None), (vec![shell], None)];
            (
                tracer,
                fault(ended_by(chains, |_| Ok(()), &sender).map(drop)),
            )
        });
        let waited = waited.recv_timeout(ENDS);
        let read = |path: &Path| fs::read_to_string(path).unwrap_or_default();
        let printed = read(&printed);
        assert_eq!(
            (waited.as_ref().err(), read(&signals).as_str()),
            (None, "TERM\n"),
            "second thread traced: {traced}, opens taken: {opens}: {printed}"
        );
        let (tracer, said) = waited.expect("the wait returned");
        assert_eq!(
            said,
            format!(
                "cannot wait for {}{}",
                executable.display(),
                stopped_by_sigstop()
            ),
            "{printed}"
        );
        start.expect_taken();
        let threads = read(&threads);
        let ids: Vec<libc::pid_t> = threads
            .split_whitespace()
            .map(|id| id.parse().expect("an id"))
            .collect();
        let [first, second, tracers @ ..] = ids.as_slice() else {
            panic!("the role names its threads: {threads:?}: {printed}");
        };
        let expected = [tracer, if traced { tracer } else { 0 }];
        assert_eq!(tracers, expected, "the tracers of the two threads");
        for thread in [*first, *second] {
            assert!(collected(thread), "{thread} was not waited for");
        }
    }
}

/// A command that ends by itself while the tool traces a thread of it, and not its first, gives its own
/// status. The kernel reports no stop of it and withholds its end until the tool has read the thread's: a
/// tool that reads the threads behind a fault alone waits without end. The command is this test
/// executable: its second thread asks to be traced, and the process then exits with a status that no
/// failed step of it gives.
#[test]
fn a_command_that_is_traced_in_its_second_thread_alone_ends_with_its_own_status() {
    const NAME: &str =
        "a_command_that_is_traced_in_its_second_thread_alone_ends_with_its_own_status";
    let id = crate::restart::case_id(module_path!(), NAME);
    if crate::restart::started_alone(THREADS, &id).is_some() {
        beside(crate::restart::trace_me);
        std::process::exit(7);
    }
    if untraced() || !alone(NAME) {
        return;
    }
    sole_waiter();
    let mut call = Command::new(std::env::current_exe().expect("the test executable"));
    call.args(crate::restart::words(&id))
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let start = crate::restart::Start::of(&mut call, THREADS);
    let waited = aside(move || {
        let chains = &mut [(vec![call], None)];
        ended_by(chains, |_| Ok(()), &send).expect("no fault and no stop")
    });
    let statuses = returned(&waited, "the wait for a command that ended by itself");
    start.expect_taken();
    assert_eq!(statuses, [7]);
}

/// If SIGKILL fails, the tool waits until every thread it traces in the command has ended.
///
/// The role is [`stops_with_two_threads`] with the entry `turns`. The tool must continue waiting for the
/// role's second thread after receiving that thread's stop status. It must wait for a traced thread that
/// starts after its first look at the threads, and must keep waiting where a thread of the command is
/// untraced and the kernel reports nothing of it.
#[test]
fn a_command_that_cannot_be_killed_is_waited_for_until_each_traced_thread_has_ended() {
    const NAME: &str =
        "a_command_that_cannot_be_killed_is_waited_for_until_each_traced_thread_has_ended";
    in_the_role_of_threads(NAME);
    if untraced() || !alone(NAME) {
        return;
    }
    sole_waiter();
    let scratch = Scratch::new("suite-kept-threads");
    let [second, turns, waits, go, threads, last] =
        ["second", "turns", "waits", "go", "threads", "last"].map(|name| scratch.0.join(name));
    fs::write(&second, "").unwrap();
    fs::write(&turns, "").unwrap();
    let (role, start) = in_threads(NAME, &scratch.0);
    let mut shell = Command::new("/bin/sh");
    shell
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args([
            "-c",
            "trap 'sleep 0.2; exit 0' TERM; : > \"$1\"; while kill -0 \"$PPID\"; do sleep 0.01; done",
            "sh",
        ])
        .arg(&waits);
    acts_on_sigterm(&mut shell);
    let (ask, asked) = mpsc::channel();
    let waited = aside(move || {
        let chains = &mut [(vec![role], None), (vec![shell], None)];
        fault(ended_by(chains, |_| Ok(()), &refusing(ask)).map(drop))
    });
    let (role, signal, stands) = returned(&asked, "the kill of the stopped command");
    assert_eq!(signal, libc::SIGKILL);
    let (other, signal, ends) = returned(&asked, "the fault's signal");
    assert_eq!(signal, libc::SIGTERM, "{role} stopped, {other} signalled");
    until("the other command's end was not read", || ends.reaped());
    fs::write(&go, "").unwrap();
    until("the fourth thread did not start", || last.exists());
    assert_eq!(
        waited.recv_timeout(Duration::from_millis(100)),
        Err(RecvTimeoutError::Timeout),
        "the tool let a command go that it could not end"
    );
    assert!(
        stands.signal(libc::SIGKILL).expect("the kill is sent"),
        "the command stands"
    );
    let said = returned(&waited, "the wait for a command that has ended");
    assert!(said.ends_with(&stopped_by_sigstop()), "{said}");
    start.expect_taken();
    let read = |path: &Path| fs::read_to_string(path).expect("the role names its threads");
    let threads = [read(&threads), read(&last)].join(" ");
    let ids: Vec<libc::pid_t> = threads
        .split_whitespace()
        .map(|id| id.parse().expect("an id"))
        .collect();
    let [first, second, first_tracer, second_tracer, last] = ids[..] else {
        panic!("the role names its threads: {threads:?}");
    };
    assert!(first == role && first_tracer == second_tracer && second_tracer != 0);
    for thread in [first, second, last] {
        assert!(collected(thread), "{thread} was not waited for");
    }
    let further: Vec<_> = asked
        .try_iter()
        .map(|(id, signal, _)| (id, signal))
        .collect();
    assert_eq!(further, [], "the tool sent a further signal");
}

/// Runs [`stops_with_two_threads`] and does not return, where this process is the start of the case
/// `name` for that role.
fn in_the_role_of_threads(name: &str) {
    let id = crate::restart::case_id(module_path!(), name);
    if crate::restart::started_alone(THREADS, &id).is_some() {
        let at = std::env::var_os(AT).expect("the case names its directory");
        stops_with_two_threads(Path::new(&at));
    }
}

/// `in_threads` prepares the case `name` to run as [`stops_with_two_threads`] with `at` as its
/// directory. The role writes stdout and stderr to `at/printed`.
fn in_threads(name: &str, at: &Path) -> (Command, crate::restart::Start) {
    let mut role = Command::new(std::env::current_exe().expect("the test executable"));
    let sink = File::create(at.join("printed")).expect("the role's file is made");
    let id = crate::restart::case_id(module_path!(), name);
    role.args(crate::restart::words(&id))
        .env(AT, at)
        .stdout(sink.try_clone().expect("the role's file is shared"))
        .stderr(sink);
    let start = crate::restart::Start::of(&mut role, THREADS);
    // SAFETY: between `fork` and `execve` the role calls `try_trace_me`, `sigfillset` and
    // `pthread_sigmask` alone, which are async-signal-safe, and builds an error from an error
    // number. The zeroed bytes are a valid `sigset_t`, which `sigfillset` writes and
    // `pthread_sigmask` reads; the last argument of `pthread_sigmask` may be null.
    unsafe {
        role.pre_exec(|| {
            crate::restart::try_trace_me()?;
            let mut every: libc::sigset_t = std::mem::zeroed();
            libc::sigfillset(&raw mut every);
            match libc::pthread_sigmask(libc::SIG_BLOCK, &raw const every, std::ptr::null_mut()) {
                0 => Ok(()),
                error => Err(io::Error::from_raw_os_error(error)),
            }
        })
    };
    (role, start)
}

/// The role of a command with two threads, whose first thread the tool traces from its start. A signal
/// that reaches a traced thread stops it, whatever the signal's action, so the role starts with each
/// signal blocked but the two that no mask holds, and runs on until it stops itself. The
/// second thread asks to be traced as well where the directory `at` holds the entry `second`: a thread's
/// parent is its process's, so the tool's thread is the tracer of both. The role writes the ids of the
/// two and the id that `/proc` names as the tracer of each to `threads`, waits for the entry `waits`, and
/// sends its first thread SIGSTOP, once that thread reads as traced: the signal stops a process that
/// nobody traces for good.
///
/// Where `at` holds the entry `turns`, the second thread stops ahead of the first, and a third, which
/// nobody traces, waits for the entry `go`, then starts a fourth that asks to be traced and names it in
/// `last`. That entry appears whole, by a rename.
fn stops_with_two_threads(at: &Path) -> ! {
    let traced = at.join("second").exists();
    let second = beside(move || {
        if traced {
            crate::restart::trace_me();
        }
    });
    let first = libc::pid_t::try_from(std::process::id()).expect("a process id");
    let field = |thread: libc::pid_t, name: &str| {
        let status = fs::read_to_string(format!("/proc/self/task/{thread}/status"))
            .expect("the thread's status is read");
        let named = status.lines().find_map(|line| line.strip_prefix(name));
        named.expect("the status has the field").trim().to_owned()
    };
    let tracer = |thread| field(thread, "TracerPid:");
    assert_ne!(tracer(first), "0", "the first thread is not traced");
    let threads = format!("{first} {second} {} {}", tracer(first), tracer(second));
    fs::write(at.join("threads"), threads).expect("the threads are named");
    until("the shell did not start", || at.join("waits").exists());
    let stop = |thread: libc::pid_t| {
        // SAFETY: `tgkill` takes three integers, the ids of this process and of its thread and a
        // signal's number, and the kernel reads no further word.
        let sent = unsafe {
            raw(
                libc::SYS_tgkill,
                [first, thread, libc::SIGSTOP, 0, 0, 0].map(libc::c_long::from),
            )
        };
        assert_eq!(sent, 0, "{}", io::Error::last_os_error());
    };
    if at.join("turns").exists() {
        let at = at.to_owned();
        std::thread::spawn(move || {
            // The case makes `go` behind three waits of its own, each of at most `ENDS`.
            until_within(4 * ENDS, "no thread was asked for", || {
                at.join("go").exists()
            });
            let last = beside(crate::restart::trace_me).to_string();
            fs::write(at.join("last.part"), last).expect("the thread is named");
            fs::rename(at.join("last.part"), at.join("last")).expect("the name appears");
            std::thread::sleep(2 * ENDS);
        });
        stop(second);
        until("the second thread did not stop", || {
            field(second, "State:").starts_with('t')
        });
    }
    stop(first);
    std::thread::sleep(ENDS);
    panic!("the role ran on behind its stop");
}

/// Starts a thread that runs `work` and then sleeps on, and returns its id once `work` has returned.
fn beside(work: impl FnOnce() + Send + 'static) -> libc::pid_t {
    let (name, named) = mpsc::channel();
    std::thread::spawn(move || {
        work();
        // SAFETY: `gettid` takes no argument and always succeeds.
        let _ = name.send(unsafe { libc::gettid() });
        std::thread::sleep(2 * ENDS);
    });
    returned(&named, "the second thread")
}

/// The work directory's parent is the resolved path of `TMPDIR` only where that path resolves and a
/// lookup of it reaches the directory that a lookup of the spelling reaches. A link to a directory
/// resolves to that directory's own path. A spelling that names no entry is refused with its
/// name, and so is a spelling of a directory that stands where the resolution fails: a `parent`
/// that falls back to the spelling returns it for both. A resolution that returns the path of
/// another directory is refused with both paths, where a `parent` that trusts the resolved text
/// returns that other directory.
#[test]
fn a_parent_that_does_not_resolve_or_resolves_to_another_directory_is_refused() {
    let scratch = Scratch::new("suite-parent");
    let [named, other, link, absent] =
        ["named", "other", "link", "absent"].map(|name| scratch.0.join(name));
    fs::create_dir(&named).unwrap();
    fs::create_dir(&other).unwrap();
    symlink(&named, &link).unwrap();
    let real = |path: &Path| fs::canonicalize(path);
    let parent = |spelled: &Path, resolved: &dyn Fn(&Path) -> io::Result<PathBuf>| {
        parent_by(Some(spelled.as_os_str()), resolved).map(|(parent, _)| parent)
    };
    assert_eq!(parent(&link, &real), Ok(real(&named).unwrap()));
    let unresolved = parent(&absent, &real).unwrap_err();
    let lead = format!(
        "the work directory's parent {} cannot be resolved: ",
        absent.display()
    );
    assert!(unresolved.starts_with(&lead), "{unresolved}");
    assert_eq!(
        parent(&named, &|_| Err(io::Error::other("no resolution"))),
        Err(format!(
            "the work directory's parent {} cannot be resolved: no resolution",
            named.display()
        ))
    );
    assert_eq!(
        parent(&named, &|_| Ok(other.clone())),
        Err(format!(
            "the work directory's parent {} names another directory than {}, the path its links \
             resolve to by their text",
            named.display(),
            other.display()
        ))
    );
}

/// The parent is judged on the status that the lookup of its resolved path read. Here another directory stands
/// at that path once the lookup has read a directory that every user can write: the parent is refused. A
/// judgment that looks the path up again reads the directory that stands there now and takes the parent.
#[test]
fn a_parent_is_judged_on_the_directory_that_its_resolved_lookup_read() {
    let scratch = Scratch::new("suite-parent-judged");
    let [named, private, away] = ["named", "private", "away"].map(|name| scratch.0.join(name));
    fs::create_dir(&named).unwrap();
    fs::create_dir(&private).unwrap();
    fs::set_permissions(&named, fs::Permissions::from_mode(0o777)).unwrap();
    fs::set_permissions(&private, fs::Permissions::from_mode(0o700)).unwrap();
    let real = fs::canonicalize(&named).unwrap();
    let resolved = |path: &Path| fs::canonicalize(path);
    let (parent, found) =
        parent_by(Some(named.as_os_str()), resolved).expect("the parent is found");
    fs::rename(&named, &away).unwrap();
    fs::rename(&private, &named).unwrap();
    // SAFETY: `geteuid` takes no argument and always succeeds.
    let user = unsafe { libc::geteuid() };
    assert_eq!(
        parent_refusal(&parent, &found, user),
        Some(format!(
            "the work directory's parent {} can be written by its group or by other users and is not \
             sticky, so another user can rename the tool's directory there; name another directory in \
             TMPDIR",
            real.display()
        ))
    );
}

/// Whether the judge, which reads the judged text through the selector's reader of an input, reads
/// `line` there as it stands and refuses it as a cancel or timeout marker.
fn judged_as_it_stands(line: &str) -> bool {
    let read = selector::read_bytes("the judged text", line.as_bytes().to_vec())
        .expect("the selector's reader takes the line");
    let marks = match selector::parse_summaries(&read) {
        Err(selector::Error::Refused(refusal)) => refusal
            .reason()
            .to_str()
            .is_some_and(|reason| reason.starts_with("cancel or timeout marker: ")),
        _ => false,
    };
    read.to_str() == Some(line) && marks
}

/// A marker that the tool carries into the judged text is a line that the judge's reader leaves as
/// it stands and that the judge refuses as a marker. The reader's one pass over a line of a
/// standard-error file leaves an escape character that stood ahead of a whole control sequence, and
/// the judge's reader would take that character out with the text behind it: of the first row it
/// would leave `imed out`, which is no marker. Each row is a line of a standard-error file and the
/// marker kept for it, with the replacement character where the pass left an escape character: the
/// kept line is the row's, and the judge reads it as it stands, as a marker. The first row's line
/// with its escape character kept is none the judge reads so. A line that holds a byte which is no
/// UTF-8 text is read with the replacement character in that byte's place, and is a marker with it.
#[test]
fn a_carried_marker_is_a_marker_that_the_judge_s_reader_leaves_as_it_stands() {
    let rows = [
        (
            "##[error]x \u{1b}\u{1b}[m[timed out\n",
            "##[error]x \u{fffd}[timed out",
        ),
        (
            "\u{1b}\u{1b}[0m[1mthe program ended (signal: 9, SIGKILL)\n",
            "\u{fffd}[1mthe program ended (signal: 9, SIGKILL)",
        ),
        (
            "\u{1b}[31m##[error]The operation was canceled.\u{1b}\n",
            "##[error]The operation was canceled.\u{fffd}",
        ),
        ("  Killed \r\n", "Killed"),
    ];
    for (written, kept) in rows {
        let mut spool = Vec::new();
        let mut markers = Markers::within(selector::READ_BYTES, &mut spool);
        markers.take(written.as_bytes()).unwrap();
        assert_eq!(found(&spool), [kept], "{written:?}");
        assert!(judged_as_it_stands(kept), "{written:?}");
    }
    assert!(!judged_as_it_stands("##[error]x \u{1b}[timed out"));
    // A byte sequence that is no UTF-8 text reads as the replacement character, and the line is
    // read for a marker with it: it is no line that the tool passes over.
    let mut spool = Vec::new();
    let mut undecoded = Markers::within(selector::READ_BYTES, &mut spool);
    undecoded
        .take(b"##[error]\xff was canceled\n")
        .expect("a line that is no UTF-8 text is read");
    assert_eq!(found(&spool), ["##[error]\u{fffd} was canceled"]);
    assert!(judged_as_it_stands("##[error]\u{fffd} was canceled"));
}
