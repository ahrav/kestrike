//! Unit cases of the tool's parts that a case through the built tool does not reach alone.
//!
//! Two opens go through a descriptor's entry: [`read_of`], which opens a work file for reading
//! through the descriptor the tool made it with, and the runner's entry's [`appended`], which opens
//! the file its look holds. Each open names its descriptor in the calling thread's own table,
//! `/proc/thread-self/fd`, and holds the opened file to the device and inode of the descriptor. The
//! cases hold both, the order of the entry's open, its judgment of the file it looked at and where
//! it reads that file's last line as ended. The
//! others hold where the entry's line goes where the entry has no copy of its standard error, ahead
//! of its try of the replacement and behind it, and that neither the entry nor a run writes a line
//! where the signal setting that line stands behind was refused; what the wait does with a signal that the kernel
//! refuses and with a command that stops under a trace; which parent of the work directory the tool
//! takes; a copy of a work file that lost bytes; and the reader of the markers: its bound on a
//! line, as the line's bytes stand and as they read once decoded, where it cuts a line, and that a
//! marker the tool carries is one the judge's reader leaves as it stands.

use std::ffi::{CString, OsString};
use std::fs::{self, File};
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rustix::fs::{MemfdFlags, memfd_create};

use super::linux::{
    End, Markers, ended, ended_by, parent_by, parent_refusal, pieces, read_of, run_tool, section,
    send, status_of,
};
use super::runner::{
    OVERFLOW, appended, appended_by, appended_within, caller_refusal, ends_line, entered,
    home_refusal, leaf_refusal,
};
use crate::paths::tests::Scratch;
use crate::process::tests::sole_waiter;
use crate::selector;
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
/// of names alone.
#[test]
fn the_entry_takes_a_regular_file_of_its_own_user_with_one_name_and_no_other() {
    assert_eq!(leaf_refusal(true, 7, 1, 7), None);
    let another = Some("it is a file of another user");
    assert_eq!(leaf_refusal(true, 8, 1, 7), another);
    assert_eq!(leaf_refusal(true, 0, 1, 7), another);
    assert_eq!(leaf_refusal(false, 7, 1, 7), Some("it is no regular file"));
    assert_eq!(
        leaf_refusal(true, 7, 2, 7),
        Some("it has more than one name")
    );
    assert_eq!(leaf_refusal(true, 7, 0, 7), Some("it has no name"));
}

/// The tool takes a caller only where the kernel's overflow file holds one id and a line feed and the
/// caller's user has another id. The row of the caller's own id is refused by the name of that id. Each
/// text that gives no id, and a file that does not stand, leaves open whether the caller is that user,
/// and is refused as that. A rule that reads such a text as no overflow id takes the caller there.
#[test]
fn a_caller_is_taken_only_beside_an_overflow_id_that_is_not_its_own() {
    let scratch = Scratch::new("suite-overflow-rows");
    let file = scratch.0.join("overflowuid");
    let given = |text: &str| {
        fs::write(&file, text).unwrap();
        caller_refusal(7, &file)
    };
    assert_eq!(given("8\n"), None);
    let own = given("7\n").expect("the caller's own id is refused");
    assert!(
        own.starts_with("the user id 7 is the kernel's overflow id, "),
        "{own}"
    );
    let open = "it cannot be told whether the user id 7 is the kernel's overflow id: ";
    for text in [
        "",
        "8",
        "8\n9\n",
        "+8\n",
        "-8\n",
        "8 \n",
        "nobody\n",
        "4294967296\n",
    ] {
        let refusal = given(text).unwrap_or_else(|| panic!("{text:?} passes the caller"));
        assert_eq!(
            refusal,
            format!("{open}{} holds no user id", file.display()),
            "{text:?}"
        );
    }
    fs::remove_file(&file).unwrap();
    let absent = caller_refusal(7, &file).expect("an unread id is refused");
    let lead = format!("{open}{} cannot be read: ", file.display());
    assert!(absent.starts_with(&lead), "{absent}");
}

/// The tool's run and its entry refuse a caller whose user is the overflow id ahead of their owner
/// checks, each of which that caller's own files pass. The case gives both a file with its own user's id
/// as the kernel's overflow file. The entry's open of a file that it takes beside another overflow id
/// is refused by the name of the id. The run ends 1 behind one line of that name and makes nothing in
/// its work directory's parent. That parent is one which the check behind the refusal refuses, so a
/// run that asks the overflow id nowhere ends there, behind another line. The case runs in a process
/// of its own, whose standard error it turns to a file.
#[test]
fn the_run_and_the_entry_refuse_a_caller_that_is_the_overflow_id_ahead_of_their_owner_checks() {
    let name =
        "the_run_and_the_entry_refuse_a_caller_that_is_the_overflow_id_ahead_of_their_owner_checks";
    if elsewhere(name, "KESTRIKE_SUITE_OVERFLOW_CALLER") {
        return;
    }
    let scratch = Scratch::new("suite-overflow-caller");
    let [home, parent, own, other, said] =
        ["home", "parent", "own", "other", "said.txt"].map(|name| scratch.0.join(name));
    // SAFETY: `geteuid` takes no argument, touches no memory of the caller and always succeeds.
    let user = unsafe { libc::geteuid() };
    fs::write(&own, format!("{user}\n")).unwrap();
    fs::write(&other, format!("{}\n", user ^ 1)).unwrap();
    for (made, mode) in [(&home, 0o700), (&parent, 0o777)] {
        fs::create_dir(made).unwrap();
        fs::set_permissions(made, fs::Permissions::from_mode(mode)).unwrap();
    }
    let errors = home.join("stream.err");
    fs::write(&errors, "").unwrap();
    appended_by(&errors, &other).expect("the entry takes the file beside another overflow id");
    let named = format!("the user id {user} is the kernel's overflow id, ");
    let refused = appended_by(&errors, &own).expect_err("the entry refuses the caller");
    assert!(refused.to_string().starts_with(&named), "{refused}");
    let sink = File::create(&said).expect("the case's file is made");
    // SAFETY: `dup2` takes two descriptor numbers: descriptor 2 of this process, which runs this case
    // alone, names the case's file from here on.
    let turned = unsafe { libc::dup2(sink.as_raw_fd(), 2) };
    assert_eq!(turned, 2, "{}", io::Error::last_os_error());
    let code = run_tool(&scratch.0, &[], Some(parent.as_os_str()), &own);
    let line = fs::read_to_string(&said).unwrap();
    assert_eq!(code, 1, "{line}");
    assert!(
        line.starts_with(&format!("suite-with-selection: {named}")) && line.lines().count() == 1,
        "{line}"
    );
    assert_eq!(
        fs::read_dir(&parent).unwrap().count(),
        0,
        "the run made an entry"
    );
}

/// A caller in a user namespace that maps no id reads its own files as the overflow id's, and every
/// other such user's as well, and the entry refuses it by name. The case starts itself again in such a
/// namespace and opens there a file that is its own by every check of the entry: a regular file with
/// one name in a directory of mode 0700, whose owner and the caller both read as the overflow id. The
/// control is the same open outside the namespace, which takes the file. An entry that compares the
/// two ids alone takes the file in both. Where the host grants its user no such namespace, the case
/// ends with a line that says so.
#[test]
fn the_entry_refuses_its_own_file_to_a_caller_in_a_namespace_that_maps_no_user() {
    const ROLE: &str = "KESTRIKE_SUITE_UNMAPPED_CALLER";
    let scratch = Scratch::new("suite-unmapped-caller");
    let home = scratch.0.join("home");
    fs::create_dir(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    let errors = home.join("stream.err");
    fs::write(&errors, "").unwrap();
    if crate::restart::started_again(ROLE).is_some() {
        // SAFETY: `geteuid` takes no argument, touches no memory of the caller and always succeeds.
        let user = unsafe { libc::geteuid() };
        let owner = fs::metadata(&errors).unwrap().uid();
        let overflow = fs::read_to_string(OVERFLOW).unwrap();
        assert_eq!(
            (user, format!("{user}\n")),
            (owner, overflow),
            "premise: no id is mapped"
        );
        let refused = appended(&errors).expect_err("the entry takes the file");
        let named = format!("the user id {user} is the kernel's overflow id, ");
        assert!(refused.to_string().starts_with(&named), "{refused}");
        return;
    }
    appended(&errors).expect("the entry takes the file outside the namespace");
    let unmapped = |program: std::ffi::OsString| {
        let mut command = Command::new(program);
        // SAFETY: between `fork` and `execve` the hook makes one system call, which takes a flag word.
        unsafe {
            command.pre_exec(|| match libc::unshare(libc::CLONE_NEWUSER) {
                0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            })
        };
        command
    };
    if let Err(error) = unmapped("true".into()).status() {
        println!("not run: the host grants its user no user namespace: {error}");
        return;
    }
    crate::restart::rerun(
        unmapped(std::env::current_exe().expect("the test executable").into()),
        module_path!(),
        "the_entry_refuses_its_own_file_to_a_caller_in_a_namespace_that_maps_no_user",
        ROLE,
    );
}

/// An entry that has no copy of its standard error keeps the line of a start that is refused ahead
/// of any try of the replacement, and drops the line of a start that fails behind that try:
/// descriptor 2 is the entry's own until the try and may be the stream's file behind it. The case
/// runs in a process of its own, a second start of the test executable for this one case, since
/// each refusal sets a handler of SIGXFSZ and ignores SIGPIPE for its whole
/// process, and sets back neither: the process that runs the other cases keeps its settings. There the case runs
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
    const ROLE: &str = "KESTRIKE_SUITE_ENTRY_LINE";
    if elsewhere(
        "an_entry_with_no_copy_of_its_standard_error_keeps_its_line_ahead_of_its_try_and_drops_it_behind",
        ROLE,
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

/// What `start` returns on a thread on which the kernel refuses each setting of the signal `signal`,
/// and the setting of no other signal.
fn with_a_setting_refused(signal: i32, start: impl FnOnce() -> u8 + Send) -> u8 {
    std::thread::scope(|scope| {
        let started = scope.spawn(|| {
            crate::process_support::setting_refused(signal);
            start()
        });
        started
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// A run that cannot catch SIGXFSZ ends 1 and writes no line: under the signal's default action a
/// write past the file size limit would end the tool by the signal, with no status. The case runs in
/// a process of its own, whose standard error it turns to a file that takes every byte, and calls the
/// tool's run there with a work directory's parent that does not stand, so a run that goes on behind
/// the refused catch ends at its next refusal, behind a line. The write that the case looks for is
/// the tool's function's, made inside the test executable. A run that writes the error of the catch
/// leaves its line in the file.
#[test]
fn a_run_that_cannot_catch_sigxfsz_ends_1_and_writes_no_line() {
    const ROLE: &str = "KESTRIKE_SUITE_UNCAUGHT_RUN";
    if elsewhere(
        "a_run_that_cannot_catch_sigxfsz_ends_1_and_writes_no_line",
        ROLE,
    ) {
        return;
    }
    let scratch = Scratch::new("suite-uncaught-run");
    let [said, absent] = ["said.txt", "absent"].map(|name| scratch.0.join(name));
    let sink = File::create(&said).expect("the case's file is made");
    // SAFETY: `dup2` takes two descriptor numbers: descriptor 2 of this process, which runs this case
    // alone, names the case's file from here on.
    let turned = unsafe { libc::dup2(sink.as_raw_fd(), 2) };
    assert_eq!(turned, 2, "{}", io::Error::last_os_error());
    let code = with_a_setting_refused(libc::SIGXFSZ, || {
        run_tool(
            &scratch.0,
            &[],
            Some(absent.as_os_str()),
            Path::new(OVERFLOW),
        )
    });
    assert_eq!((code, fs::read_to_string(&said).unwrap().as_str()), (1, ""));
}

/// An entry that cannot catch SIGXFSZ returns its status and writes no line. The case gives the entry
/// no words, whose line is its usage and whose status is 2, and a file that takes every byte as the
/// copy of its standard error. It runs in a process of its own, since the entry changes the settings
/// of its whole process. An entry that drops the result of the catch leaves its line in the file.
#[test]
fn an_entry_that_cannot_catch_sigxfsz_returns_its_status_and_writes_no_line() {
    const ROLE: &str = "KESTRIKE_SUITE_UNCAUGHT_ENTRY";
    if elsewhere(
        "an_entry_that_cannot_catch_sigxfsz_returns_its_status_and_writes_no_line",
        ROLE,
    ) {
        return;
    }
    let scratch = Scratch::new("suite-uncaught-entry");
    let said = scratch.0.join("said.txt");
    let sink = File::create(&said).expect("the case's file is made");
    let code = with_a_setting_refused(libc::SIGXFSZ, || entered(&[], Ok(sink)));
    assert_eq!((code, fs::read_to_string(&said).unwrap().as_str()), (2, ""));
}

/// An entry that cannot ignore SIGPIPE returns its status and writes no line, as one that cannot
/// catch SIGXFSZ. The copy of its standard error is a pipe that the case reads, so a written line is
/// one the case finds. An entry that drops the result of the setting leaves its line in the pipe.
#[test]
fn an_entry_that_cannot_ignore_sigpipe_returns_its_status_and_writes_no_line() {
    const ROLE: &str = "KESTRIKE_SUITE_UNIGNORED_ENTRY";
    if elsewhere(
        "an_entry_that_cannot_ignore_sigpipe_returns_its_status_and_writes_no_line",
        ROLE,
    ) {
        return;
    }
    let (mut reader, writer) = io::pipe().expect("a pipe is made");
    let sink = File::from(OwnedFd::from(writer));
    let code = with_a_setting_refused(libc::SIGPIPE, || entered(&[], Ok(sink)));
    let mut said = String::new();
    reader
        .read_to_string(&mut said)
        .expect("the entry's standard error is read to its end");
    assert_eq!((code, said.as_str()), (2, ""));
}

/// The entry takes its file's last line as ended at each line break of the judge's reader, whole:
/// the line breaks of one byte, and U+0085, U+2028 and U+2029 in their UTF-8 forms. A byte of such
/// a form alone, a lead byte with a part of its form, and a character that ends in the byte
/// `0x85` and is no line break each leave the line open, as does a byte behind a line break. The
/// entry reads three bytes, which can start inside the character ahead of the line break and are
/// then no UTF-8 text as a whole: the last byte of U+00E9 ahead of U+0085, and the last two bytes
/// of U+4E2D ahead of a line feed, end a line all the same, where a reading of the three bytes as
/// one text finds no line break in them.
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
    let open: [&[u8]; 9] = [
        b"",
        b"a",
        b"\x85",
        b"a\x85",
        "\u{c5}".as_bytes(),
        "\u{516c}".as_bytes(),
        b"\xe2\x80",
        b"\x80\xa8",
        b"\n.",
    ];
    for tail in open {
        assert!(!ends_line(tail), "{tail:?}");
    }
}

/// A [`Markers`] whose spool is a file in memory, which the case reads back.
struct Spooled {
    markers: Markers,
    spool: File,
}

impl Spooled {
    /// No marker yet, with `bound` as the most bytes of a line.
    fn within(bound: u64) -> Self {
        let spool = memfd_create("suite-markers", MemfdFlags::CLOEXEC).expect("the spool is made");
        let spool = File::from(spool);
        let sink = spool.try_clone().expect("the spool's descriptor is copied");
        Self {
            markers: Markers::within(bound, sink),
            spool,
        }
    }

    fn take(&mut self, piece: &[u8]) -> Result<(), End> {
        self.markers.take(piece)
    }

    fn close(&mut self) -> Result<(), End> {
        self.markers.close()
    }

    /// The markers that the spool holds, each written as a line feed, the marker and a line feed. No
    /// marker holds a line feed, so two of them stand between two markers and nowhere else.
    fn found(&mut self) -> Vec<String> {
        self.markers.spooled().expect("the spool takes the markers");
        let length = self.spool.metadata().expect("the spool has a length").len();
        let mut held = vec![0; usize::try_from(length).expect("the spool's length")];
        self.spool
            .read_exact_at(&mut held, 0)
            .expect("the spool is read");
        let held = String::from_utf8(held).expect("the spool is UTF-8 text");
        if held.is_empty() {
            return Vec::new();
        }
        held.strip_prefix('\n')
            .and_then(|held| held.strip_suffix('\n'))
            .expect("a line feed on each side of a marker")
            .split("\n\n")
            .map(str::to_owned)
            .collect()
    }
}

/// The fault's text of a [`Markers`] call, which is no other end.
fn fault(taken: Result<(), End>) -> String {
    match taken {
        Err(End::Fault(said)) => said,
        other => panic!("{other:?} is no fault"),
    }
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
    let mut open = Spooled::within(8);
    open.take(b"1234").unwrap();
    open.take(b"5678").unwrap();
    assert_eq!(fault(open.take(b"9")), said);
    let mut ended = Spooled::within(8);
    assert_eq!(fault(ended.take(b"a line\n123456789\n")), said);
    let mut whole = Spooled::within(10);
    whole.take(b"Terminated\nTermi").unwrap();
    whole.take(b"nated").unwrap();
    whole.close().unwrap();
    assert_eq!(whole.found(), ["Terminated", "Terminated"]);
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
        let mut returned = Spooled::within(8);
        returned.take(written).unwrap();
        assert_eq!(returned.found(), ["Killed", "Killed"], "{written:?}");
    }
    let mut long = Spooled::within(8);
    assert_eq!(fault(long.take(b"Killed\r123456789\r")), said);
    for wide in ["\u{85}", "\u{2028}", "\u{2029}"] {
        let written = format!("Killed{wide}Killed\n");
        let mut both = Spooled::within(8);
        both.take(written.as_bytes()).unwrap();
        assert_eq!(both.found(), ["Killed", "Killed"], "{wide:?}");
    }
    assert_eq!(fault(Spooled::within(8).take(b"Killed\x85Killed\n")), said);
    let inside = "a worker of \u{c5} exited (signal: 9, SIGKILL)\n";
    let mut whole = Spooled::within(64);
    whole.take(inside.as_bytes()).unwrap();
    assert_eq!(whole.found(), [inside.trim_end()]);
}

/// What two test programs write to one standard-error file is two lines for the bound where the
/// first ends at a line break of more bytes than one. The runner's entry writes no line feed
/// behind such an end, which the case reads from [`ends_line`], so the two outputs meet with no
/// byte between them. The first is a line of 10 bytes and U+2028, the second the marker
/// `Terminated` and its line feed, and the bound is 10 bytes: each line is within it, and the
/// two outputs together hold 24 bytes. The reader takes them as one piece and as two pieces cut
/// at each place, those inside the three bytes of the line break among them, and finds the
/// marker each time. A reader that ends a counted line at a line break of one byte alone holds
/// the two outputs as one line and returns the fault.
#[test]
fn two_outputs_that_meet_at_a_line_break_of_more_bytes_are_two_lines_for_the_bound() {
    let (first, second) = ("a warning.\u{2028}", "Terminated\n");
    assert!(
        ends_line(first.as_bytes()),
        "the entry writes a line feed behind the first output"
    );
    let joined = [first.as_bytes(), second.as_bytes()].concat();
    for at in 0..=joined.len() {
        let mut markers = Spooled::within(10);
        markers.take(&joined[..at]).unwrap();
        markers.take(&joined[at..]).unwrap();
        markers.close().unwrap();
        assert_eq!(markers.found(), ["Terminated"], "two pieces cut at {at}");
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
    let opened = || {
        let mut markers = Spooled::within(8);
        markers.take(b"1234567\xe2\x80").unwrap();
        markers
    };
    assert_eq!(fault(opened().close()), said);
    assert_eq!(fault(opened().take(b"8")), said);
    let mut ended = opened();
    ended.take(b"\xa8Killed").unwrap();
    ended.close().unwrap();
    assert_eq!(ended.found(), ["Killed"]);
    let mut lone = Spooled::within(16);
    lone.take(b"Killed\xe2").unwrap();
    lone.close().unwrap();
    assert!(lone.found().is_empty(), "{:?}", lone.found());
}

/// The reader finds the markers of the judge's reader however its file is cut into two pieces.
/// Each text is three parts in a row, a part being the marker `Killed`, a line feed, U+0085 or
/// U+2028 in its whole UTF-8 form, one byte of such a form alone, or nothing, and the reader takes
/// the text as two pieces cut at each place. It finds as many markers as the whole text holds
/// lines that are `Killed`, once the text's bytes that are no UTF-8 text read as the replacement
/// character and it is cut at each line break that the crate's `text::is_line_break` names,
/// which are the lines of the judge's reader. A reader that takes a part of a line break's form
/// for a line's end, that misses a line break which two pieces hold between them, or that drops
/// a byte it held apart finds another count.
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
                    let mut markers = Spooled::within(selector::READ_BYTES);
                    markers.take(&text[..at]).unwrap();
                    markers.take(&text[at..]).unwrap();
                    markers.close().unwrap();
                    assert_eq!(markers.found().len(), expected, "{text:?} cut at {at}");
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
#[test]
fn a_line_that_passes_the_bound_once_decoded_is_a_fault_ahead_of_its_copy() {
    let said = "cannot look for a marker: a line of a standard-error file holds more than 8 bytes \
                once its bytes that are no UTF-8 text read as the replacement character";
    assert_eq!(fault(Spooled::within(8).take(b"\xff\xff\xff\xff\n")), said);
    let mut within = Spooled::within(8);
    within.take(b"\xff\xff\nKilled\n").unwrap();
    assert_eq!(within.found(), ["Killed"]);
}

/// The bound holds at its edge, and the length of a line as it reads once decoded is counted ahead of
/// the decoded copy. A line of 4,096 bytes that are each no UTF-8 text reads as 12,288 bytes. A bound of
/// that length takes the line, and a bound of one byte less is the fault, for which the reader asks the
/// allocator for less than the line's own length. A reader that makes the copy and then reads its length
/// returns the same fault and asks for the copy's bytes.
#[test]
fn a_decoded_length_is_held_to_the_bound_at_its_edge_with_no_copy_made() {
    let line = vec![0xff; 4096];
    let held = |bound| {
        let mut spooled = Spooled::within(bound);
        spooled.take(&line).unwrap();
        crate::heap::asked(|| spooled.close())
    };
    held(12_288)
        .0
        .expect("a decoded length equal to the bound is taken");
    let (closed, asked) = held(12_287);
    assert!(fault(closed).contains("more than 12287 bytes once"));
    assert!(asked < line.len(), "the reader asked for {asked} bytes");
}

/// A section whose line passes the bound once it is decoded ends the tool's copy of the section with
/// the fault, whose words name the bound that the reader of the markers has. The section is a file of
/// four bytes that are each no UTF-8 text, 12 bytes as replacement characters, under a bound of 8. The
/// case runs in a process of its own, since [`section`] writes the file's bytes to the standard output
/// of its process. A section that drops the reader's fault returns with none.
#[test]
fn a_section_with_a_line_that_passes_the_bound_once_decoded_is_the_fault() {
    const ROLE: &str = "KESTRIKE_SUITE_SECTION";
    if elsewhere(
        "a_section_with_a_line_that_passes_the_bound_once_decoded_is_the_fault",
        ROLE,
    ) {
        return;
    }
    let scratch = Scratch::new("suite-section");
    let path = scratch.0.join("stream.err");
    fs::write(&path, b"\xff\xff\xff\xff").unwrap();
    let mut errors = File::open(&path).expect("the section's file opens");
    let mut spooled = Spooled::within(8);
    assert_eq!(
        fault(section("library", &mut errors, &mut spooled.markers)),
        "cannot look for a marker: a line of a standard-error file holds more than 8 bytes once its \
         bytes that are no UTF-8 text read as the replacement character"
    );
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

/// The decode of a wait status gives a command's code, or 128 plus the number of the signal that ended
/// it, and no number for a status that is no end: the raw status of a stop by SIGTRAP and the one of a
/// continued process, as Linux encodes them. A decode that takes each status for an end panics at the
/// stop or gives it a number.
#[test]
fn a_wait_status_that_is_no_end_decodes_to_no_status() {
    let rows = [
        (3 << 8, Some(3)),
        (libc::SIGKILL, Some(128 + 9)),
        (0x057f, None),
        (0xffff, None),
    ];
    for (raw, expected) in rows {
        assert_eq!(status_of(ExitStatus::from_raw(raw)), expected, "{raw:#x}");
    }
}

/// The error number with which [`traced`] reports a refused request for a trace. No `fork` and no
/// `execve` fails with it, so a start that fails so failed at the request.
const UNTRACED: i32 = libc::ENOTRECOVERABLE;

/// `program` with `arguments` as a command that asks, ahead of its `execve`, to be traced by its parent,
/// with SIGTRAP unblocked in it: it stops at that `execve` and the kernel reports the stop to the
/// parent's wait.
fn traced(program: &str, arguments: &[&str]) -> Command {
    let mut call = Command::new(program);
    call.args(arguments);
    // SAFETY: between `fork` and `execve` the command calls `try_trace_me` alone, whose calls are
    // async-signal-safe, and builds an error from a number.
    unsafe {
        call.pre_exec(|| {
            crate::restart::try_trace_me().map_err(|_| io::Error::from_raw_os_error(UNTRACED))
        })
    };
    call
}

/// Whether the host refused the command its request for a trace, by the fault `said` of its start, in
/// which case this prints why the caller's case runs no further.
fn refused_a_trace(said: &str) -> bool {
    let refused =
        said.starts_with("cannot start ") && said.ends_with(&format!("(os error {UNTRACED})"));
    if refused {
        println!("not run: the host refuses a request for a trace");
    }
    refused
}

/// The id of a child of this thread, or of a thread that it traces, that has ended and stands
/// unreaped, 0 where one stands and none has ended, or the error of the question: `ECHILD` where the
/// thread has no child and traces no thread. It waits for nothing, takes no status, and looks at no
/// child that another thread started.
fn ended_child() -> Result<libc::pid_t, Option<i32>> {
    // SAFETY: the zeroed bytes are a valid `siginfo_t`, a C structure of integers and pointers.
    let mut found: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let asked = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT | libc::__WNOTHREAD | libc::__WALL;
    // SAFETY: `waitid` writes at most one `siginfo_t` through the pointer, which names a live one.
    // `WNOWAIT` takes no status from a child, and `__WNOTHREAD` holds the question to this thread.
    match unsafe { libc::waitid(libc::P_ALL, 0, &raw mut found, asked) } {
        // SAFETY: `waitid` returned 0, so `found` holds the child it names, or the zeroed bytes where
        // it names none; its `si_pid` is an integer in either.
        0 => Ok(unsafe { found.si_pid() }),
        _ => Err(io::Error::last_os_error().raw_os_error()),
    }
}

/// Starts the case `name` of this file again in a process of its own under `role`, and returns whether
/// this process is the one that starts it. The started process is admitted only where its arguments
/// run that one case on one thread, so a case that changes a setting of its whole process changes none
/// of another case's. The start is bounded, and a case that fails there fails here.
fn elsewhere(name: &str, role: &str) -> bool {
    let test = crate::restart::case_id(module_path!(), name);
    if crate::restart::started_alone(role, &test).is_some() {
        return false;
    }
    crate::restart::rerun(
        Command::new(std::env::current_exe().expect("the test executable")),
        module_path!(),
        name,
        role,
    );
    true
}

/// A start whose command is refused its request for a trace is told from a start that fails for
/// another cause, so a case of a traced command ends on such a host with a line and no failure. The
/// case refuses `ptrace` on its own thread, which the command inherits. A hook that hands on the
/// refusal's own number, `EPERM`, gives a fault that reads as any other start's.
#[test]
fn a_refused_request_for_a_trace_is_told_from_another_failed_start() {
    sole_waiter();
    let absent = ended(&mut [(vec![traced("/no-such-program", &[])], None)], |_| {
        Ok(())
    });
    assert!(!refused_a_trace(&fault(absent.map(drop))));
    let refused = std::thread::spawn(|| {
        crate::process_support::call_answered(libc::SYS_ptrace, libc::EPERM);
        fault(ended(&mut [(vec![traced("sleep", &["30"])], None)], |_| Ok(())).map(drop))
    });
    let said = refused.join().expect("the filtered thread ends");
    assert!(refused_a_trace(&said), "{said}");
}

/// A command that stops under a trace is a fault of the wait, and the tool leaves no such command
/// behind. The case's command asks, ahead of its `execve`, to be traced by its parent, so it stops
/// at that `execve` and the kernel reports the stop to the parent's wait: a status that is neither
/// a code nor a signal that ended the command. [`ended`] returns the fault of a wait, and the
/// case's thread then has no child: the tool killed the command and read its end. A wait that
/// takes the stop for the command's end panics where it reads the status.
///
/// The case reads that from the kernel and from no process id: an id that the command reports
/// is one of the command's own namespace, which need not be the test process's. Ahead of
/// `ended` and behind it the case asks, by [`ended_child`], for a child of its own thread.
/// The kernel answers `ECHILD` where the thread has no child,
/// and that answer alone passes: an answer that names no child says that a child stands and has
/// not ended, and an answer that names one says that it ended and stands unreaped, as the
/// command does where the tool kills it and does not wait for it. The question holds for a
/// command that is started on the case's own thread, as `ended` starts its calls on the thread
/// that calls it, and for a thread that starts no other child, which the answer ahead of
/// `ended` holds.
///
/// `ended` kills the command by its id, which names it only while the kernel does not reap the
/// process's children by itself. The tool holds that by its refusal of a start; this case calls
/// `ended` with no run of the tool, so it holds it through the cases' guard, [`sole_waiter`],
/// ahead of that call: under an ignored SIGCHLD, or one set with `SA_NOCLDWAIT`, the case fails
/// there and starts no command.
///
/// The stop at the `execve` is a SIGTRAP, and a command that has that signal blocked gets none:
/// the signal stays pending, the command runs to its own end, and the wait reads an end and no
/// fault. A command inherits its mask from the thread that starts it. So the command's hook, of
/// [`traced`], unblocks SIGTRAP in the
/// command alone ahead of its request, and the case holds that: its thread blocks SIGTRAP for
/// the start, as a test runner that was started with the signal blocked hands it to each
/// command. A hook that asks for the trace and
/// unblocks nothing fails the case at the fault it reads. The case runs in a process of its own, whose
/// start is bounded.
#[test]
fn a_command_that_stops_under_a_trace_is_a_fault_of_the_wait_and_is_reaped() {
    let name = "a_command_that_stops_under_a_trace_is_a_fault_of_the_wait_and_is_reaped";
    if elsewhere(name, "KESTRIKE_SUITE_TRACED") {
        return;
    }
    sole_waiter();
    assert_eq!(
        ended_child(),
        Err(Some(libc::ECHILD)),
        "the case's thread has a child ahead of its command"
    );
    // SAFETY: the zeroed bytes are a valid `sigset_t`, which `sigemptyset` initializes and to which
    // `sigaddset` adds the one signal. `pthread_sigmask` reads that set and takes a null pointer for
    // the mask it changes. This thread's process runs this case alone.
    let blocked = unsafe {
        let mut only: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&raw mut only);
        libc::sigaddset(&raw mut only, libc::SIGTRAP);
        libc::pthread_sigmask(libc::SIG_BLOCK, &raw const only, std::ptr::null_mut())
    };
    assert_eq!(blocked, 0, "the thread's mask is changed");
    let call = traced("sleep", &["30"]);
    let said = fault(ended(&mut [(vec![call], None)], |_| Ok(())).map(drop));
    if refused_a_trace(&said) {
        return;
    }
    assert!(
        said.starts_with("cannot wait for sleep: its wait status ")
            && said.ends_with("read its end"),
        "{said}"
    );
    assert_eq!(
        ended_child(),
        Err(Some(libc::ECHILD)),
        "the command is still a child of the case's thread"
    );
}

/// The time in which a case reads the next step of a wait on a thread of its own. It ends a case whose
/// wait has no end, on a host however loaded.
const STEP: Duration = Duration::from_secs(20);

/// A command whose kill the kernel refuses stays the tool's until it has ended, and the refusal is
/// said. The case's command stops under a trace, and [`ended_by`] runs it with a sender that refuses
/// the kill. Standard error then holds one line, of a refused signal 9, and the call has not returned.
/// The case ends the command itself, by the id that the sender was given, which names the command
/// still, since nothing has read its end. The call then returns the fault, and the thread that made it
/// has no child. A tool that gives the command up at the refusal returns at once, with no line and with
/// the command unwaited.
#[test]
fn a_traced_command_whose_kill_is_refused_is_kept_until_it_has_ended() {
    let name = "a_traced_command_whose_kill_is_refused_is_kept_until_it_has_ended";
    if elsewhere(name, "KESTRIKE_SUITE_REFUSED_KILL") {
        return;
    }
    sole_waiter();
    let scratch = Scratch::new("suite-refused-kill");
    let said = scratch.0.join("said.txt");
    let sink = File::create(&said).expect("the case's file is made");
    // SAFETY: `dup2` takes two descriptor numbers: descriptor 2 of this process, which runs this case
    // alone, names the case's file from here on.
    let turned = unsafe { libc::dup2(sink.as_raw_fd(), 2) };
    assert_eq!(turned, 2, "{}", io::Error::last_os_error());
    let (sent, kills) = mpsc::channel();
    let (done, returned) = mpsc::channel();
    std::thread::spawn(move || {
        let refuse = |child: &Child, signal: i32| {
            let _ = sent.send((child.id(), signal));
            Err(io::Error::from_raw_os_error(libc::EPERM))
        };
        let chain = (vec![traced("sleep", &["30"])], None);
        let waited = ended_by(&mut [chain], |_| Ok(()), refuse);
        let _ = done.send((waited.map(drop), ended_child()));
    });
    let line = "suite-with-selection: cannot send signal 9 to sleep: Operation not permitted (os \
                error 1)\n";
    let end = Instant::now() + STEP;
    let early = loop {
        if let Ok(early) = returned.recv_timeout(Duration::from_millis(20)) {
            break Some(early);
        }
        let held = fs::read_to_string(&said).unwrap();
        if held == line {
            break returned.recv_timeout(Duration::from_millis(200)).ok();
        }
        assert!(
            Instant::now() < end,
            "no line of the refused kill: {held:?}"
        );
    };
    if let Some((waited, left)) = early {
        let fault = fault(waited);
        if refused_a_trace(&fault) {
            return;
        }
        panic!("the tool gave the command up: {fault}; its thread's children read {left:?}");
    }
    let (id, signal) = kills.recv_timeout(STEP).expect("the sender was asked");
    assert_eq!(signal, libc::SIGKILL);
    let id = libc::pid_t::try_from(id).expect("a process id");
    // SAFETY: `kill` takes two integers. The id names the command: it has not ended, since no other
    // signal went to it and it stands stopped, and no wait has read its end.
    assert_eq!(unsafe { libc::kill(id, libc::SIGKILL) }, 0);
    let (waited, left) = returned
        .recv_timeout(STEP)
        .expect("the command's end is read");
    let fault = fault(waited);
    assert!(
        fault.starts_with("cannot wait for sleep: its wait status ")
            && fault.ends_with("could not kill it, and waited for its end"),
        "{fault}"
    );
    assert_eq!(
        left,
        Err(Some(libc::ECHILD)),
        "the command was not waited for"
    );
    assert_eq!(fs::read_to_string(&said).unwrap(), line);
    assert!(
        kills.try_recv().is_err(),
        "a second signal went to the command"
    );
}

/// The variable that names the start of [`stop_traced`]'s process.
const STOPPED: &str = "KESTRIKE_SUITE_TWO_TRACED";

/// The program of a command that stops under its parent's trace with a second thread, which its parent
/// traces as well where `both` says so. It runs in a start of the test executable of its own and does
/// not return. Its first thread, which waits for the case's, asks for its trace in the handler of a
/// signal that this thread sends it, and this thread asks for its own. Once `place` holds a file
/// `ready`, the program writes to the file `traced` there, as one line, the id of each of the two
/// threads and the id of its tracer, as `/proc` gives it, and then stops its first thread by a signal,
/// which the kernel reports to the tracer. Where a request is refused, the line is `refused`, and the
/// program ends.
fn stop_traced(place: &Path, both: bool) -> ! {
    /// What the first thread's request gave: 0, or the error's number.
    static ASKED: AtomicI32 = AtomicI32::new(i32::MIN);
    extern "C" fn ask(_signal: libc::c_int) {
        let none = std::ptr::null_mut::<libc::c_void>();
        // SAFETY: the kernel uses none of the three words behind `PTRACE_TRACEME`.
        let asked = unsafe { libc::ptrace(libc::PTRACE_TRACEME, 0, none, none) };
        // SAFETY: the C library gives each thread an error number of its own, which is read here.
        let number = unsafe { *libc::__errno_location() };
        ASKED.store(if asked == 0 { 0 } else { number }, Ordering::SeqCst);
    }
    let first = libc::pid_t::try_from(std::process::id()).expect("a process id");
    // SAFETY: the handler makes one system call, reads the error number and stores to an atomic, each
    // async-signal-safe. `tgkill` takes three integers and names this process's own first thread.
    let sent = unsafe {
        libc::signal(
            libc::SIGUSR1,
            ask as extern "C" fn(libc::c_int) as libc::sighandler_t,
        );
        libc::syscall(libc::SYS_tgkill, first, first, libc::SIGUSR1)
    };
    assert_eq!(sent, 0, "{}", io::Error::last_os_error());
    while ASKED.load(Ordering::SeqCst) == i32::MIN {
        std::thread::sleep(Duration::from_millis(1));
    }
    let asked =
        ASKED.load(Ordering::SeqCst) == 0 && (!both || crate::restart::try_trace_me().is_ok());
    // SAFETY: `gettid` takes no argument and always succeeds.
    let second = unsafe { libc::gettid() };
    let tracer = |thread: libc::pid_t| {
        let status = fs::read_to_string(format!("/proc/self/task/{thread}/status")).unwrap();
        let tracer = status
            .lines()
            .find_map(|line| line.strip_prefix("TracerPid:"));
        tracer.expect("the status names a tracer").trim().to_owned()
    };
    let line = if asked {
        format!("{first} {} {second} {}", tracer(first), tracer(second))
    } else {
        "refused".to_owned()
    };
    while !place.join("ready").exists() {
        std::thread::sleep(Duration::from_millis(1));
    }
    fs::write(place.join("traced.made"), line).unwrap();
    fs::rename(place.join("traced.made"), place.join("traced")).unwrap();
    if asked {
        // SAFETY: `tgkill` takes three integers and names this process's own first thread.
        unsafe { libc::syscall(libc::SYS_tgkill, first, first, libc::SIGUSR2) };
        std::thread::sleep(STEP);
    }
    std::process::exit(0);
}

/// A command that stops under a trace with a second thread that the tool traces holds no other command
/// back: the kernel reports the killed command's end only once the tool has waited for that thread as
/// well, and a wait for the command alone has no end. The first of the case's two chains is such a
/// command, [`stop_traced`]'s process, and the second a shell that makes a file when it gets SIGTERM.
/// [`ended`] runs both on a thread of its own. It returns the fault inside the case's bound, the shell
/// has got SIGTERM, and the thread has no child and traces no thread, so each of the command's two
/// threads was waited for. The command's own line shows both threads traced by the case's thread. In
/// the control, ahead of it, the second thread has no tracer. A tool that waits for the command alone,
/// with a wait that blocks, returns in the control and in the case neither returns nor sends SIGTERM.
#[test]
fn a_killed_traced_command_of_two_threads_is_collected_and_holds_no_other_command_back() {
    let name =
        "a_killed_traced_command_of_two_threads_is_collected_and_holds_no_other_command_back";
    const BOTH: &str = "KESTRIKE_SUITE_TWO_TRACED_BOTH";
    const PLACE: &str = "KESTRIKE_SUITE_TWO_TRACED_PLACE";
    if crate::restart::started_again(STOPPED).is_some() {
        let place = std::env::var_os(PLACE).expect("the case names the place");
        // A thread of its own stands apart from the process's first thread, whatever libtest runs a
        // case on.
        let both = std::env::var_os(BOTH).is_some();
        let _ = std::thread::spawn(move || stop_traced(Path::new(&place), both)).join();
        return;
    }
    if elsewhere(name, "KESTRIKE_SUITE_TWO_TRACED_CASE") {
        return;
    }
    sole_waiter();
    for both in [false, true] {
        let scratch = Scratch::new("suite-two-traced");
        let place = scratch.0.clone();
        let mut stops = Command::new(std::env::current_exe().expect("the test executable"));
        let test = crate::restart::case_id(module_path!(), name);
        stops
            .args(crate::restart::words(&test))
            .env(PLACE, &place)
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if both {
            stops.env(BOTH, "1");
        }
        let start = crate::restart::Start::of(&mut stops, STOPPED);
        let mut sibling = Command::new("sh");
        // The shell ends by itself behind the case's bound.
        let script = "trap ': > \"$0/term\"; exit 0' TERM; : > \"$0/ready\"; i=0; \
                      while [ $i -lt 800 ]; do sleep 0.05; i=$((i + 1)); done";
        sibling.args(["-c", script]).arg(&place);
        let (done, returned) = mpsc::channel();
        std::thread::spawn(move || {
            // SAFETY: `gettid` takes no argument and always succeeds.
            let own = unsafe { libc::gettid() };
            let waited = ended(
                &mut [(vec![stops], None), (vec![sibling], None)],
                |_| Ok(()),
            );
            let _ = done.send((waited.map(drop), ended_child(), own));
        });
        let answer = returned.recv_timeout(STEP);
        let termed = place.join("term").exists();
        let line = fs::read_to_string(place.join("traced")).unwrap_or_default();
        if line == "refused" {
            println!("not run: the host refuses a request for a trace");
            return;
        }
        let (waited, left, own) = answer.unwrap_or_else(|_| {
            panic!(
                "both {both}: the wait did not end in {} seconds; the other command got SIGTERM: \
                 {termed}; the threads and their tracers: {line}",
                STEP.as_secs()
            )
        });
        let said = fault(waited);
        assert!(
            said.contains(" is no end, as of a command that stopped"),
            "{said}"
        );
        assert!(
            said.ends_with("the tool killed it and read its end"),
            "{said}"
        );
        assert!(termed, "both {both}: the other command got no SIGTERM");
        let tracers: Vec<&str> = line.split(' ').skip(1).step_by(2).collect();
        let (own, none) = (own.to_string(), "0".to_owned());
        assert_eq!(tracers, [&own, if both { &own } else { &none }], "{line}");
        assert_eq!(left, Err(Some(libc::ECHILD)), "both {both}: {line}");
        start.expect_taken();
    }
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
    let parent = |tmpdir: &Path, resolved: &dyn Fn(&Path) -> io::Result<PathBuf>| {
        parent_by(Some(tmpdir.as_os_str()), resolved).map(|(path, _)| path)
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

/// The parent is judged on the status that the lookup of its resolved path read, and no later lookup
/// of the path enters the judgment. The case's directory is one that the tool refuses, since every user
/// can write it and it is not sticky, when [`parent_by`] looks it up, and one that the tool takes by
/// the time of the judgment: the judgment refuses it. The control is the status of a lookup behind the
/// change, which the judgment takes. A judgment that looks the path up again takes the parent in both.
#[test]
fn a_parent_is_judged_on_the_status_that_its_resolved_lookup_read() {
    let scratch = Scratch::new("suite-parent-status");
    let parent = scratch.0.join("parent");
    fs::create_dir(&parent).unwrap();
    // SAFETY: `geteuid` takes no argument, touches no memory of the caller and always succeeds.
    let user = unsafe { libc::geteuid() };
    let looked_up = |mode| {
        fs::set_permissions(&parent, fs::Permissions::from_mode(mode)).unwrap();
        parent_by(Some(parent.as_os_str()), |named| fs::canonicalize(named)).unwrap()
    };
    let (shared, private) = (looked_up(0o777), looked_up(0o700));
    let refusal = parent_refusal(&shared.0, &shared.1, user).expect("the first lookup is judged");
    assert!(refusal.contains("is not sticky"), "{refusal}");
    assert_eq!(parent_refusal(&private.0, &private.1, user), None);
}

/// The entry takes a file's directory as one of its own user that neither its group nor other users can
/// write, and each refusal rests on one thing of the directory: a row that differs from the admitted
/// one in the owner alone is refused as another user's, root's among them, and a row whose group or
/// whose other users can write it is refused as that. A sticky bit changes no row.
#[test]
fn the_entry_takes_a_directory_of_its_own_user_that_no_other_can_write_and_no_other() {
    let directory = libc::S_IFDIR;
    for mode in [0o700, 0o755, 0o500, 0o1700] {
        assert_eq!(home_refusal(7, directory | mode, 7), None, "{mode:o}");
    }
    let another = Some("its directory is another user's");
    assert_eq!(home_refusal(8, directory | 0o700, 7), another);
    assert_eq!(home_refusal(0, directory | 0o700, 7), another);
    for mode in [0o720, 0o702, 0o1777] {
        assert_eq!(
            home_refusal(7, directory | mode, 7),
            Some("its directory can be written by its group or by other users"),
            "{mode:o}"
        );
    }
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
        let mut markers = Spooled::within(selector::READ_BYTES);
        markers.take(written.as_bytes()).unwrap();
        assert_eq!(markers.found(), [kept], "{written:?}");
        assert!(judged_as_it_stands(kept), "{written:?}");
    }
    assert!(!judged_as_it_stands("##[error]x \u{1b}[timed out"));
    // A byte sequence that is no UTF-8 text reads as the replacement character, and the line is
    // read for a marker with it: it is no line that the tool passes over.
    let mut undecoded = Spooled::within(selector::READ_BYTES);
    undecoded
        .take(b"##[error]\xff was canceled\n")
        .expect("a line that is no UTF-8 text is read");
    assert_eq!(undecoded.found(), ["##[error]\u{fffd} was canceled"]);
    assert!(judged_as_it_stands("##[error]\u{fffd} was canceled"));
}
