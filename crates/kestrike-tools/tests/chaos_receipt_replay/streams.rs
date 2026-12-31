use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use super::{COPY, Run, Tree, defaulted, finished, started, waited};

fn refused_runs(tree: &Tree, count: usize) {
    named_runs(tree, count, 3);
}

fn refusals(count: usize) -> String {
    named_refusals(count, 3)
}

fn named_runs(tree: &Tree, count: usize, digits: usize) {
    for at in 0..count {
        tree.write(
            &format!("chaos/runs/r{at:0digits$}/run.json"),
            "{\"system_build\": \"x\"}\n",
        );
    }
}

fn named_refusals(count: usize, digits: usize) -> String {
    (0..count)
        .map(|at| {
            format!(
                "chaos-receipt-replay: chaos/runs/r{at:0digits$}/run.json has system_build 'x', not \
                 64 lowercase hexadecimal digits\n"
            )
        })
        .collect()
}

fn page() -> usize {
    // SAFETY: `sysconf` takes one integer and reads no memory of the caller.
    usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).expect("a page size")
}

fn pipe_of(wanted: usize) -> (OwnedFd, OwnedFd, usize) {
    pipe_with(wanted, 0)
}

/// A new pipe and the capacity that the kernel gave it, which is less than `wanted` where the user's
/// quota of pipe pages (`/proc/sys/fs/pipe-user-pages-soft`) is spent.
fn pipe_with(wanted: usize, flags: libc::c_int) -> (OwnedFd, OwnedFd, usize) {
    let mut fds = [0; 2];
    // SAFETY: `pipe2` writes two new descriptors into the two slots of `fds`.
    assert_eq!(
        unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | flags) },
        0
    );
    // SAFETY: `pipe2` gives the caller exclusive ownership of both descriptors, which `from_raw_fd`
    // transfers to the two `OwnedFd` values.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    let wanted = libc::c_ulong::try_from(wanted).expect("the size fits a word");
    let unused: libc::c_ulong = 0;
    // SAFETY: `fcntl` with `F_SETPIPE_SZ` takes the pipe's descriptor and a size, and with
    // `F_GETPIPE_SZ` the descriptor alone. A C library reads one word behind either command.
    let capacity = unsafe {
        libc::fcntl(write.as_raw_fd(), libc::F_SETPIPE_SZ, wanted);
        libc::fcntl(write.as_raw_fd(), libc::F_GETPIPE_SZ, unused)
    };
    let capacity = usize::try_from(capacity).expect("the pipe's capacity reads");
    (read, write, capacity)
}

fn fill(write: &OwnedFd, count: usize) {
    File::from(write.try_clone().expect("the write end is duplicated"))
        .write_all(&vec![b'.'; count])
        .expect("the pipe takes the filler");
}

fn queued(read: &OwnedFd) -> usize {
    let mut count: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes the count of queued bytes into `count`, a live integer.
    assert_eq!(
        unsafe { libc::ioctl(read.as_raw_fd(), libc::FIONREAD, &mut count) },
        0
    );
    usize::try_from(count).expect("a count of bytes")
}

fn catches(pid: u32, signal: libc::c_int) -> bool {
    fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|status| {
            let mask = status
                .lines()
                .find_map(|line| line.strip_prefix("SigCgt:"))?;
            u64::from_str_radix(mask.trim(), 16).ok()
        })
        .is_some_and(|mask| mask >> (signal - 1) & 1 == 1)
}

/// `reopened` returns true when at least two descriptor links for `pid` have the same target as
/// `/proc/{pid}/fd/{stream}`.
pub(crate) fn reopened(pid: u32, stream: u32) -> bool {
    let Ok(pipe) = fs::read_link(format!("/proc/{pid}/fd/{stream}")) else {
        return false;
    };
    fs::read_dir(format!("/proc/{pid}/fd")).is_ok_and(|entries| {
        entries
            .flatten()
            .filter(|entry| fs::read_link(entry.path()).is_ok_and(|link| link == pipe))
            .count()
            >= 2
    })
}

/// `sleeps_and_wakes` samples the tool's state and its count of voluntary context switches twice,
/// 40 ms apart, and holds where both samples read the state `S` and the count grew between them. A
/// tool in its 20 ms poll loop can produce that pattern, which `/proc/{pid}/stat` and
/// `/proc/{pid}/status` expose even when ptrace access is restricted.
pub(crate) fn sleeps_and_wakes(pid: u32) -> bool {
    let sample = || {
        let id = libc::pid_t::try_from(pid).ok()?;
        let state = crate::process_support::Stat::read(id).ok()??.state;
        let status = fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let switches = status
            .lines()
            .find_map(|line| line.strip_prefix("voluntary_ctxt_switches:"))?;
        Some((state, switches.trim().parse::<u64>().ok()?))
    };
    let first = sample();
    std::thread::sleep(std::time::Duration::from_millis(40));
    matches!(
        (first, sample()),
        (Some((b'S', before)), Some((b'S', after))) if after > before
    )
}

/// `POLLS` identifies the system calls libc can use while blocked in `poll`.
#[cfg(target_arch = "x86_64")]
const POLLS: Option<&[libc::c_long]> = Some(&[libc::SYS_poll, libc::SYS_ppoll]);
#[cfg(target_arch = "aarch64")]
const POLLS: Option<&[libc::c_long]> = Some(&[libc::SYS_ppoll]);
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const POLLS: Option<&[libc::c_long]> = None;

/// `polling` reads `/proc/<pid>/syscall` and returns whether the process is in one of `polls` with a
/// count of one descriptor.
///
/// # Errors
///
/// `polling` returns the read's error: `PermissionDenied` where the host's ptrace setting refuses it.
pub(crate) fn polling(pid: u32, polls: &[libc::c_long]) -> std::io::Result<bool> {
    let call = fs::read_to_string(format!("/proc/{pid}/syscall"))?;
    let mut words = call.split_whitespace();
    let number = words.next().and_then(|number| number.parse().ok());
    Ok(
        number.is_some_and(|number: libc::c_long| polls.contains(&number))
            && words.nth(1) == Some("0x1"),
    )
}

/// The descriptor on which a tool sleeps while the pipe that a caller gave it is full, and the call it
/// sleeps in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asleep {
    /// `write` on the descriptor that the caller gave it, which no signal record ends.
    InWrite,
    /// `poll` on that descriptor.
    OnGiven,
    /// `poll` on another descriptor of the same pipe that holds `O_NONBLOCK`, where the given one
    /// holds none.
    OnSecond,
}

/// `asleep` reads where the first thread of the process `pid` sleeps on the pipe that its descriptor
/// `given` names: its system call from `/proc/<pid>/syscall`, the descriptor of a `poll` from its
/// memory, and the pipe and the status flags of the two descriptors from `/proc/<pid>`. It returns
/// `None` for a thread that runs or sleeps elsewhere.
///
/// # Errors
///
/// The read of the system call fails: `PermissionDenied` where the host's ptrace setting refuses it.
pub(crate) fn asleep(pid: u32, given: libc::c_int) -> std::io::Result<Option<Asleep>> {
    let call = fs::read_to_string(format!("/proc/{pid}/syscall"))?;
    let mut words = call.split_whitespace();
    let number = words
        .next()
        .and_then(|number| number.parse::<libc::c_long>().ok());
    let mut word = || u64::from_str_radix(words.next()?.strip_prefix("0x")?, 16).ok();
    let (Some(number), Some(first), Some(second)) = (number, word(), word()) else {
        return Ok(None);
    };
    if number == libc::SYS_write {
        return Ok((libc::c_int::try_from(first) == Ok(given)).then_some(Asleep::InWrite));
    }
    if second != 1 || !POLLS.is_some_and(|polls| polls.contains(&number)) {
        return Ok(None);
    }
    let polled = || {
        let mut descriptor = [0; size_of::<libc::c_int>()];
        let memory = File::open(format!("/proc/{pid}/mem")).ok()?;
        memory.read_exact_at(&mut descriptor, first).ok()?;
        Some(libc::c_int::from_ne_bytes(descriptor))
    };
    let pipe = |descriptor| fs::read_link(format!("/proc/{pid}/fd/{descriptor}")).ok();
    let waits = |descriptor| {
        let info = fs::read_to_string(format!("/proc/{pid}/fdinfo/{descriptor}")).ok()?;
        let flags = info.lines().find_map(|line| line.strip_prefix("flags:"))?;
        let flags = libc::c_int::from_str_radix(flags.trim(), 8).ok()?;
        Some(flags & libc::O_NONBLOCK == 0)
    };
    Ok(polled().and_then(|polled| {
        if polled == given {
            return Some(Asleep::OnGiven);
        }
        let same = pipe(polled).is_some() && pipe(polled) == pipe(given);
        let second = (waits(polled), waits(given)) == (Some(false), Some(true));
        (same && second).then_some(Asleep::OnSecond)
    }))
}

/// Holds the process `pid`, whose descriptor `given` names a full pipe that nobody reads, to its wait
/// for room: a `poll` on a second open of that pipe, which a pipe that another writer fills behind the
/// `poll` does not hold in a `write`. A host that refuses the look at the process leaves it unmade, as
/// [`crate::restart::not_run`] then says.
pub(crate) fn waits_on_a_second_open(pid: u32, given: libc::c_int) {
    if let Err(reason) = watchable(pid) {
        crate::restart::not_run(&format!("the look at the tool's system call: {reason}"));
        return;
    }
    let mut seen = Ok(None);
    let held = waited(|| {
        seen = asleep(pid, given);
        matches!(seen, Ok(Some(Asleep::OnSecond)))
    });
    assert!(
        held,
        "the tool polls a second open of its pipe that does not block: {seen:?}"
    );
}

/// `watchable` returns an error reason when `POLLS` is `None` or `polling` returns `PermissionDenied`.
/// For every other `polling` result, including other read errors, `watchable` returns the target's
/// poll calls.
pub(crate) fn watchable(pid: u32) -> Result<&'static [libc::c_long], String> {
    let polls = POLLS.ok_or("this target has no list of poll calls")?;
    match polling(pid, polls) {
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => Err(format!(
            "the host refuses the read of /proc/{pid}/syscall: {error}"
        )),
        _ => Ok(polls),
    }
}

pub(crate) fn status_flags(end: &impl AsRawFd) -> libc::c_int {
    // SAFETY: `fcntl` with `F_GETFL` takes the descriptor by value.
    unsafe { libc::fcntl(end.as_raw_fd(), libc::F_GETFL) }
}

#[test]
fn a_sigterm_while_an_output_stream_is_full_exits_143() {
    for stream in ["stdout", "stderr"] {
        let tree = Tree::new(COPY);
        let mut command = tree.command();
        defaulted(&mut command, &[libc::SIGTERM]);
        let (read, write, capacity) = pipe_of(page());
        fill(&write, capacity);
        let kept = write.try_clone().expect("the write end is duplicated");
        let flags = status_flags(&kept);
        if stream == "stdout" {
            refused_runs(&tree, 1);
            command.stdout(Stdio::from(write));
        } else {
            command
                .env("TMPDIR", tree.tmp.join("missing"))
                .stderr(Stdio::from(write));
        }
        let child = started(&mut command);
        drop(command);
        assert!(
            waited(|| catches(child.id(), libc::SIGTERM)),
            "{stream}: the tool installs its handlers"
        );
        if stream == "stdout" {
            assert!(
                waited(|| tree.marked(".where").exists() && tree.left().is_empty()),
                "the replay ends ahead of the tool's lines"
            );
        }
        assert!(
            waited(|| reopened(child.id(), if stream == "stdout" { 1 } else { 2 })),
            "{stream}: the tool opens its full pipe again, as it does for the write of its text"
        );
        let probe = child.pinned();
        match watchable(child.id()) {
            Ok(polls) => assert!(
                waited(|| polling(child.id(), polls).expect("the tool's system call reads")),
                "{stream}: the tool polls one descriptor, as its wait for room in the pipe does"
            ),
            Err(reason) => {
                eprintln!("{stream}: the look at the tool's system call is passed over: {reason}");
                assert!(
                    waited(|| sleeps_and_wakes(child.id())),
                    "{stream}: the tool sleeps and wakes, as its wait for room in the pipe does"
                );
            }
        }
        assert!(!probe.ended(), "{stream}: the tool waits on its full pipe");
        assert_eq!(
            status_flags(&kept),
            flags,
            "{stream}: the pipe the tool waits on keeps its file status flags"
        );
        assert_eq!(
            queued(&read),
            capacity,
            "{stream}: the full pipe takes no byte"
        );
        crate::pre_push_checks::push::signal(child.id(), libc::SIGTERM);
        let run = finished(child);
        assert_eq!(run.code, Some(143), "{stream}: {run:?}");
        assert!(tree.left().is_empty(), "{:?}", tree.left());
        drop(read);
    }
}

fn read_after_the_exit(tree: &Tree, read: OwnedFd, write: OwnedFd) -> (Run, String) {
    let kept = write.try_clone().expect("the write end is duplicated");
    let flags = status_flags(&kept);
    let mut command = tree.command();
    command.stdout(Stdio::from(write));
    let child = started(&mut command);
    drop(command);
    let run = finished(child);
    assert_eq!(
        status_flags(&kept),
        flags,
        "the pipe the tool was given keeps its file status flags"
    );
    drop(kept);
    let mut bytes = String::new();
    File::from(read)
        .read_to_string(&mut bytes)
        .expect("the pipe reads");
    (run, bytes)
}

#[test]
fn a_refusal_behind_queued_bytes_fits_a_pipe_of_one_page_whose_reader_waits_for_the_exit() {
    let tree = Tree::new(COPY);
    refused_runs(&tree, 1);
    let (read, write, capacity) = pipe_of(page());
    assert_eq!(capacity, page(), "the pipe holds one page");
    fill(&write, 100);
    let (run, bytes) = read_after_the_exit(&tree, read, write);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{run:?}");
    assert_eq!(refusals(1).len(), 105);
    assert_eq!(bytes, format!("{}{}", ".".repeat(100), refusals(1)));
}

#[test]
fn refusals_behind_queued_bytes_fill_a_pipe_of_two_pages_whose_reader_waits_for_the_exit() {
    let tree = Tree::new(COPY);
    let page = page();
    let (read, write, capacity) = pipe_of(2 * page);
    assert_eq!(capacity, 2 * page, "the pipe holds two pages");
    let line = 102 + 6;
    let count = (2 * page - 100) / line;
    let bytes = count * line;
    assert!(
        bytes > 2 * page - 512 && bytes % page <= page - 100,
        "{bytes} bytes fill both pages behind 100 queued bytes, and slices of 512 bytes stop short"
    );
    named_runs(&tree, count, 6);
    fill(&write, 100);
    let (run, read) = read_after_the_exit(&tree, read, write);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{run:?}");
    assert_eq!(named_refusals(count, 6).len(), bytes);
    assert_eq!(
        read,
        format!("{}{}", ".".repeat(100), named_refusals(count, 6))
    );
}

#[test]
fn refusals_near_a_pipe_s_capacity_fit_it_where_the_reader_waits_for_the_exit() {
    let tree = Tree::new(COPY);
    let (read, write, capacity) = pipe_of(65_536);
    let count = (capacity / 105).min(999);
    assert!(count > 0, "the pipe holds a line: {capacity}");
    refused_runs(&tree, count);
    let (run, bytes) = read_after_the_exit(&tree, read, write);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{run:?}");
    assert_eq!(refusals(count).len(), count * 105);
    assert_eq!(bytes, refusals(count));
}

fn packets_after_the_exit(tree: &Tree, read: OwnedFd, write: OwnedFd) -> (Run, Vec<Vec<u8>>) {
    let kept = write.try_clone().expect("the write end is duplicated");
    let flags = status_flags(&kept);
    let mut command = tree.command();
    command.stdout(Stdio::from(write));
    let child = started(&mut command);
    drop(command);
    let run = finished(child);
    assert_eq!(
        status_flags(&kept),
        flags,
        "the pipe the tool was given keeps its file status flags"
    );
    drop(kept);
    let mut reader = File::from(read);
    let mut buffer = vec![0; 4 * page()];
    let mut packets = Vec::new();
    loop {
        let count = reader.read(&mut buffer).expect("the pipe reads");
        if count == 0 {
            break;
        }
        packets.push(buffer[..count].to_vec());
    }
    (run, packets)
}

#[test]
fn a_packet_mode_pipe_takes_the_tool_s_text_in_packets_of_a_page_where_the_reader_waits() {
    let tree = Tree::new(COPY);
    let page = page();
    let (read, write, capacity) = pipe_with(4 * page, libc::O_DIRECT);
    let full = capacity / page - 1;
    assert!(full > 0, "the pipe holds two packets: {capacity}");
    let line = 102 + 6;
    let count = (full * page + page / 2) / line;
    let mut lengths = vec![page; full];
    lengths.push(count * line - full * page);
    named_runs(&tree, count, 6);
    let (run, packets) = packets_after_the_exit(&tree, read, write);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{run:?}");
    assert_eq!(
        packets.iter().map(Vec::len).collect::<Vec<_>>(),
        lengths,
        "the kernel cuts one write into packets of a page"
    );
    assert_eq!(packets.concat(), named_refusals(count, 6).into_bytes());
}

#[test]
fn a_pipe_set_to_packet_mode_behind_queued_bytes_takes_a_refusal_into_its_one_page() {
    let tree = Tree::new(COPY);
    refused_runs(&tree, 1);
    let (read, write, capacity) = pipe_of(page());
    assert_eq!(capacity, page(), "the pipe holds one page");
    fill(&write, 100);
    // SAFETY: `fcntl` with `F_GETFL` takes the pipe's descriptor alone, and with `F_SETFL` the
    // descriptor and an integer.
    let set = unsafe {
        let flags = libc::fcntl(write.as_raw_fd(), libc::F_GETFL);
        libc::fcntl(write.as_raw_fd(), libc::F_SETFL, flags | libc::O_DIRECT)
    };
    assert_eq!(set, 0, "the write end is set to packet mode");
    let (run, packets) = packets_after_the_exit(&tree, read, write);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{run:?}");
    assert_eq!(
        packets.concat(),
        format!("{}{}", ".".repeat(100), refusals(1)).into_bytes()
    );
}

fn limited(command: &mut Command, bytes: u64) {
    defaulted(command, &[libc::SIGXFSZ]);
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `setrlimit64` with a limit
    // on the closure's stack.
    unsafe {
        command.pre_exec(move || {
            let limit = libc::rlimit64 {
                rlim_cur: bytes,
                rlim_max: bytes,
            };
            if libc::setrlimit64(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[test]
fn a_file_size_limit_refuses_the_copy_and_ends_a_full_output_file_with_exit_1() {
    let tree = Tree::new(COPY);
    tree.write("chaos/large", &"x".repeat(8192));
    let mut command = tree.command();
    limited(&mut command, 4096);
    let run = finished(started(&mut command));
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{run:?}");
    assert!(
        run.stdout.starts_with(
            "chaos-receipt-replay: cannot read chaos/project.yaml, chaos/ledger.json or chaos/: "
        ) && run.stdout.ends_with(": File too large (os error 27)\n")
            && run.stdout.lines().count() == 1,
        "{}",
        run.stdout
    );
    for limit in [None, Some(4096)] {
        let tree = Tree::new(COPY);
        refused_runs(&tree, 100);
        let out = tree.marked(".out");
        let mut command = tree.command();
        command.stdout(File::create(&out).expect("the output file is made"));
        if let Some(bytes) = limit {
            limited(&mut command, bytes);
        }
        let run = finished(started(&mut command));
        assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{limit:?}");
        let written = fs::metadata(&out).expect("the output file stands").len();
        match limit {
            Some(bytes) => assert_eq!(written, bytes, "the file stops at the limit"),
            None => assert!(written > 4096, "the refusals pass one page: {written}"),
        }
    }
}
