//! The cases exercise `kestrike-tools <top> chaos-validate-contract` and its Git child where
//! memory runs out, where SIGCHLD is ignored and where a link's target has two spellings under
//! the locale's codec. Each case holds the standard output, the
//! standard error and the exit status of `chaos/tools/validate_contract.py` at the commit
//! `7592e8ab22ec6810fe3fce64e2ad1d23224842c1` under
//! Python 3.9.25, started as `python3 -I -B` in a directory with the ledger and the project file
//! of `chaos_contract_streams`, under `LC_ALL=C.UTF-8` or the locale the case names.
//!
//! Each row of `contract_child_rows.json` holds a tree, a command line of the validator, a
//! locale, an address space limit in kibibytes and a `start`, with the standard output, the
//! standard error and the exit status of the script on them, recorded as the file's `command`
//! says. A tree's entry marked `streams` is the file of that name under `chaos_contract_streams`
//! with the SHA-256 the entry names; the entry `bin/git` holds the stand-in `git`. Names,
//! arguments, the stand-in and outputs are the hexadecimal digits of their bytes. [`built`] makes
//! a row's tree, [`command`] its command line and [`expected`] its three results.
//!
//! The script collects its Git child's output as `subprocess.run` does: one `bytes` object for
//! each read of up to 32,768 bytes, held in a list while the child runs, then the wait for the
//! child, then one joined copy of each stream. For a stream of `n` bytes, the chunks hold `n`
//! payload bytes before the join; the chunks and the joined copy together hold `2n` payload
//! bytes, excluding object and list overhead. Each row of [`SIZED`] holds the script's result
//! for one size of output under one address space limit. The interpreter sets its character-type
//! locale at its start, and the C library maps the host's locale archive for `C.UTF-8` where the
//! archive holds it; a row whose `archive` is `Some` holds a result that rests on that mapping
//! and is eligible where the host's archive has that size, as the rows of `limits` are.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt as _;
use std::path::{Component, Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::chaos_validate_contract::NAME;

use super::contract_host::{member, text, unhex};
use super::support::{COMMIT, PYTHON};
use crate::paths::tests::Scratch;
use crate::pre_push_checks::push::{alive, executable, process_id};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const LEDGER: &str = include_str!("../chaos_contract_streams/ledger.json");
const PROJECT: &str = include_str!("../chaos_contract_streams/project.yaml");
const RECORDED: &str = include_str!("contract_child_rows.json");

/// The ids of the rows of `contract_child_rows.json`, in the file's order.
const IDS: [&str; 7] = [
    "limit-292000-held",
    "limit-292000-refused",
    "limit-380000-held",
    "limit-380000-refused",
    "limit-480000-held",
    "limit-480000-refused",
    "flood-unopened",
];

/// A row with this `start` ran the script with the signal dispositions it inherited from the
/// recorder.
const PLAIN: &str = "plain";

/// A row with this `start` ran the script with SIGCHLD ignored and under the filter of
/// [`unopened`].
const UNOPENED: &str = "sigchld-ignored-pidfd-open-enosys";

/// The address space limit of the cases that run out of memory, in bytes.
const SPACE: u64 = 512 << 20;

/// The locale archive the C library maps on a host that holds one.
const ARCHIVE: &str = "/usr/lib/locale/locale-archive";

/// The size in bytes of the locale archive of the host the rows of [`SIZED`] were recorded on.
const RECORDED_ARCHIVE: u64 = 223_542_144;

struct SizedRow {
    name: &'static str,
    /// The value of `LC_ALL` the script and the tool start under.
    locale: &'static str,
    /// The address space limit in kibibytes, the unit of the shell's `ulimit -v`.
    limit: u64,
    /// The bytes the stand-in of [`sized`] writes to standard output.
    size: u64,
    /// The size of the recorder's locale archive where the result rests on its mapping.
    archive: Option<u64>,
    /// Whether the script ends with [`EXHAUSTED`]; otherwise it ends with [`unresolved`].
    exhausted: bool,
}

/// The script's results for the stand-in of [`sized`], each with exit 2 and an empty standard
/// output. Two copies of the third row's 640 MiB payload require 1,280 MiB, exceeding its
/// 1,024 MiB limit regardless of the host's locale archive size. The rows whose names end in
/// `-c` were recorded under `LC_ALL=C`, where the recorder's interpreter mapped 26,136 kB at
/// the Git start against 244,780 kB under `C.UTF-8`.
const SIZED: [SizedRow; 5] = [
    SizedRow {
        name: "join-refused",
        locale: "C.UTF-8",
        limit: 442_368,
        size: 117_440_512,
        archive: Some(RECORDED_ARCHIVE),
        exhausted: true,
    },
    SizedRow {
        name: "join-held",
        locale: "C.UTF-8",
        limit: 425_984,
        size: 83_886_080,
        archive: Some(RECORDED_ARCHIVE),
        exhausted: false,
    },
    SizedRow {
        name: "join-refused-under-any-archive",
        locale: "C.UTF-8",
        limit: 1_048_576,
        size: 671_088_640,
        archive: None,
        exhausted: true,
    },
    SizedRow {
        name: "join-refused-c",
        locale: "C",
        limit: 237_568,
        size: 117_440_512,
        archive: None,
        exhausted: true,
    },
    SizedRow {
        name: "join-held-c",
        locale: "C",
        limit: 212_992,
        size: 83_886_080,
        archive: None,
        exhausted: false,
    },
];

/// The script's line for an uncaught `MemoryError`, exit 2.
const EXHAUSTED: &str =
    "validate_contract: the check itself failed and decided nothing: MemoryError: \n";

/// A full object id that names no commit.
const ABSENT: &str = "0123456789abcdef0123456789abcdef01234567";

/// The cases treat a tool still running after 60 seconds as hung.
const LIMIT: Duration = Duration::from_secs(60);

/// The scratch directory of one case. The checked helper makes it and gives its path up, so the
/// drop is its one removal.
struct Tree(PathBuf);

impl Tree {
    fn path(&self) -> &Path {
        &self.0
    }

    /// `made` takes the path of a directory the checked helper makes under the scratch root.
    fn made() -> Self {
        Self(Scratch::within(scratch_root(), "chaos-contract-child").released())
    }

    fn new() -> Self {
        let scratch = Self::made();
        fs::write(scratch.path().join("ledger.json"), LEDGER).expect("the ledger is written");
        fs::write(scratch.path().join("project.yaml"), PROJECT)
            .expect("the project file is written");
        scratch
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(self.path());
        if !std::thread::panicking() {
            removed.expect("the scratch directory is removed");
        }
    }
}

/// `recorded` reads `contract_child_rows.json`, whose members are each named once, and gives its
/// rows. It panics unless the file names [`COMMIT`] and [`PYTHON`], its rows' ids are [`IDS`] in
/// their order and each row's `start` is [`PLAIN`] or [`UNOPENED`].
fn recorded() -> Vec<Object> {
    let recorded = match json::parse_unique(RECORDED) {
        Ok(Value::Object(recorded)) => recorded,
        other => panic!("the recorded file is no object with each member named once: {other:?}"),
    };
    assert_eq!(text(member(&recorded, "commit")), COMMIT);
    assert_eq!(text(member(&recorded, "python")), PYTHON);
    let rows: Vec<Object> = list(member(&recorded, "rows"))
        .iter()
        .map(|row| match row {
            Value::Object(row) => row.clone(),
            other => panic!("{other:?} is no row"),
        })
        .collect();
    let ids: Vec<&str> = rows.iter().map(|row| text(member(row, "id"))).collect();
    assert_eq!(ids, IDS);
    for row in &rows {
        let start = text(member(row, "start"));
        assert!([PLAIN, UNOPENED].contains(&start), "{start} is no start");
    }
    rows
}

fn list(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no list"),
    }
}

fn words(value: &Value) -> String {
    String::from_utf8(unhex(text(value))).expect("a recorded text is UTF-8")
}

/// `built` makes the row's tree in a new scratch directory, each entry created exclusively at
/// its name below the directory. An entry marked `streams` gets the ledger or the project file of
/// `chaos_contract_streams`, whose SHA-256 must be the one the entry names; every other entry
/// gets its `hex` at the mode 755 it names.
fn built(row: &Object) -> Tree {
    let scratch = Tree::made();
    for entry in list(member(row, "tree")) {
        let Value::Object(entry) = entry else {
            panic!("{entry:?} is no entry of a tree");
        };
        let name = words(member(entry, "file"));
        let plain = Path::new(&name)
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        assert!(
            plain && !name.is_empty(),
            "{name} names an entry below the tree"
        );
        let path = scratch.path().join(&name);
        let parent = path.parent().expect("an entry has a parent");
        fs::create_dir_all(parent).expect("the entry's directory is made");
        if let Some(fixture) = entry.get("streams") {
            let held = match text(fixture) {
                "ledger.json" => LEDGER,
                "project.yaml" => PROJECT,
                other => panic!("{other} is no file of chaos_contract_streams the rows name"),
            };
            let digest = text(member(entry, "sha256"));
            assert_eq!(
                hexdigest(held.as_bytes()),
                digest,
                "{name}: the recorder's file"
            );
            let mut file = File::create_new(&path).expect("the entry is made");
            file.write_all(held.as_bytes())
                .expect("the entry is written");
        } else {
            assert_eq!(
                text(member(entry, "mode")),
                "755",
                "{name}: the entry's mode"
            );
            assert!(!path.exists(), "{name} names one entry");
            executable(&path, &words(member(entry, "hex")));
        }
    }
    scratch
}

/// `command` is the validator's command on the row's arguments in the row's tree at `scratch`,
/// under the row's locale, with the tree's `bin` ahead of `/usr/bin` and `/bin` on its search
/// path.
fn command(scratch: &Tree, row: &Object) -> Command {
    let path = format!("{}:/usr/bin:/bin", scratch.path().join("bin").display());
    let args: Vec<String> = list(member(row, "args")).iter().map(words).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut command = tool(scratch.path(), &path, &args);
    command.env("LC_ALL", text(member(row, "locale")));
    command
}

/// The row holds its address space limit in kibibytes; `space` gives it in bytes, the unit of
/// `setrlimit64`.
fn space(row: &Object) -> u64 {
    let Value::Integer(limit) = member(row, "limit") else {
        panic!("a row's limit is an integer");
    };
    let limit: u64 = limit.to_string().parse().expect("a limit in kibibytes");
    limit.checked_mul(1024).expect("a limit in bytes")
}

fn expected(row: &Object) -> (String, String, Option<i32>) {
    let Value::Integer(exit) = member(row, "exit") else {
        panic!("a row's exit is an integer");
    };
    let exit: i32 = exit.to_string().parse().expect("an exit status");
    (
        words(member(row, "stdout")),
        words(member(row, "stderr")),
        Some(exit),
    )
}

/// `tool` is the validator's command in `scratch` with `path` as its search path and both output
/// streams piped.
fn tool(scratch: &Path, path: &str, args: &[&str]) -> Command {
    let mut command = Command::new(BINARY);
    command
        .arg(scratch)
        .arg(NAME)
        .args(args)
        .current_dir(scratch)
        .env_clear()
        .env("LC_ALL", "C.UTF-8")
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

/// `under` registers the forked child's `setrlimit64` call for `RLIMIT_AS`, with both limits in
/// bytes.
pub(super) fn under(command: &mut Command, soft: u64, hard: u64) {
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `setrlimit64` with
    // a stack-local `rlimit64`; on failure, it returns `io::Error::last_os_error()`.
    unsafe {
        command.pre_exec(move || {
            let limit = libc::rlimit64 {
                rlim_cur: soft,
                rlim_max: hard,
            };
            if libc::setrlimit64(libc::RLIMIT_AS, &limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

/// `limited` starts `command` under an address space limit of `space` bytes.
pub(super) fn limited(mut command: Command, space: u64) -> Child {
    under(&mut command, space, space);
    command.spawn().expect("the tool starts")
}

/// `finished` polls `child` for its exit, then reads both pipes to their end. If `try_wait` fails
/// or reports `child` still running at or after [`LIMIT`], `finished` attempts to kill and reap
/// `child`, then panics.
fn finished(mut child: Child, label: &str) -> (String, String, Option<i32>) {
    let begun = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if begun.elapsed() < LIMIT => std::thread::sleep(Duration::from_millis(5)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{label}: the tool has not ended within {LIMIT:?}: {other:?}");
            }
        }
    };
    let (mut out, mut err) = (String::new(), String::new());
    let mut pipe = child.stdout.take().expect("standard output is piped");
    pipe.read_to_string(&mut out)
        .expect("standard output is read");
    let mut pipe = child.stderr.take().expect("standard error is piped");
    pipe.read_to_string(&mut err)
        .expect("standard error is read");
    (out, err, status.code())
}

/// The stand-in `git` publishes its process id, ignores SIGPIPE, floods standard output through
/// `yes` and then sleeps 90 seconds, past [`LIMIT`], so it outlives the closing of its pipes and
/// a tool that waited for its end would run past the limit. Under the frozen
/// script the stand-in is gone when the script has ended: `subprocess.run` kills it and waits for
/// it at the `MemoryError`.
#[test]
fn a_git_child_whose_output_no_buffer_holds_is_killed_and_reaped_at_the_memory_error() {
    let scratch = Tree::new();
    let bin = scratch.path().join("bin");
    fs::create_dir(&bin).expect("the stand-in's directory is made");
    let flood = "#!/bin/sh\necho $$ > \"$0.new\" && mv \"$0.new\" \"$0.pid\"\ntrap '' PIPE\nyes\n\
                 sleep 90\n";
    executable(&bin.join("git"), flood);
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let args = ["ledger.json", "--root", ".", "--project", "project.yaml"];
    let mut command = tool(scratch.path(), &path, &args);
    command.args(["--freeze-commit", ABSENT]);
    let run = finished(limited(command, SPACE), "flood");
    assert_eq!(run, (String::new(), EXHAUSTED.to_owned(), Some(2)));
    let stand_in = process_id(&bin.join("git.pid"));
    assert!(!alive(stand_in), "the Git child {stand_in} is reaped");
}

/// The script's `subprocess.run` kills the flooding stand-in by its process id at the
/// `MemoryError` with SIGCHLD ignored: the status check finds the child running, and the
/// subsequent wait fails with `ECHILD`. The stand-in is gone when the script has ended.
#[test]
fn a_flooding_git_child_is_killed_at_the_memory_error_where_sigchld_is_ignored() {
    let scratch = Tree::new();
    let bin = scratch.path().join("bin");
    fs::create_dir(&bin).expect("the stand-in's directory is made");
    let flood = "#!/bin/sh\necho $$ > \"$0.new\" && mv \"$0.new\" \"$0.pid\"\ntrap '' PIPE\nyes\n\
                 sleep 90\n";
    executable(&bin.join("git"), flood);
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let args = ["ledger.json", "--root", ".", "--project", "project.yaml"];
    let mut command = tool(scratch.path(), &path, &args);
    command.args(["--freeze-commit", ABSENT]);
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `signal`, and an
    // ignored signal stays ignored across `execve`.
    unsafe {
        command.pre_exec(|| {
            if libc::signal(libc::SIGCHLD, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let run = finished(limited(command, SPACE), "flood-ignored");
    assert_eq!(run, (String::new(), EXHAUSTED.to_owned(), Some(2)));
    let stand_in = process_id(&bin.join("git.pid"));
    assert!(!alive(stand_in), "the Git child {stand_in} is gone");
}

/// `unopened` gives the seccomp filter that fails `pidfd_open` with `ENOSYS` and allows every
/// other system call.
fn unopened() -> [libc::sock_filter; 4] {
    let statement = |code: u32, jt: u8, jf: u8, k: u32| libc::sock_filter {
        code: u16::try_from(code).expect("a filter code fits u16"),
        jt,
        jf,
        k,
    };
    let call = u32::try_from(libc::SYS_pidfd_open).expect("a call number fits u32");
    let missing = u32::try_from(libc::ENOSYS).expect("an errno fits u32");
    let number =
        u32::try_from(std::mem::offset_of!(libc::seccomp_data, nr)).expect("an offset fits u32");
    [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, number),
        statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 0, 1, call),
        statement(
            libc::BPF_RET | libc::BPF_K,
            0,
            0,
            libc::SECCOMP_RET_ERRNO | missing,
        ),
        statement(libc::BPF_RET | libc::BPF_K, 0, 0, libc::SECCOMP_RET_ALLOW),
    ]
}

/// With SIGCHLD ignored, the filter of [`unopened`] makes `pidfd_open` return `ENOSYS` in the
/// tool. The row of `contract_child_rows.json` whose `start` is [`UNOPENED`] holds the script's
/// results under the same conditions: its `subprocess.run` kills the flooding stand-in by its
/// process id at the `MemoryError`, and the row's `child` says the stand-in was gone when the
/// script had ended.
#[test]
fn a_flooding_git_child_is_killed_where_sigchld_is_ignored_and_no_descriptor_opens() {
    let rows = recorded();
    let mut unopened_rows = rows
        .iter()
        .filter(|row| text(member(row, "start")) == UNOPENED);
    let row = unopened_rows.next().expect("a row started unopened");
    assert!(unopened_rows.next().is_none(), "one row started unopened");
    assert_eq!(text(member(row, "child")), "gone");
    let scratch = built(row);
    let bin = scratch.path().join("bin");
    let mut command = command(&scratch, row);
    let mut filter = unopened();
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `signal` and
    // `prctl`. `prctl` reads four `c_ulong` words; for `PR_SET_SECCOMP`, `address` holds the
    // address of a `sock_fprog` on the closure's stack that points at `filter`, four
    // initialized statements the closure owns, which the kernel copies during the call.
    unsafe {
        command.pre_exec(move || {
            const ZERO: libc::c_ulong = 0;
            if libc::signal(libc::SIGCHLD, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            if libc::prctl(
                libc::PR_SET_NO_NEW_PRIVS,
                1 as libc::c_ulong,
                ZERO,
                ZERO,
                ZERO,
            ) != 0
            {
                return Err(io::Error::last_os_error());
            }
            let program = libc::sock_fprog {
                len: 4,
                filter: filter.as_mut_ptr(),
            };
            let address = (&raw const program).expose_provenance() as libc::c_ulong;
            let mode = libc::c_ulong::from(libc::SECCOMP_MODE_FILTER);
            if libc::prctl(libc::PR_SET_SECCOMP, mode, address, ZERO, ZERO) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let run = finished(limited(command, space(row)), "flood-unopened");
    assert_eq!(run, expected(row));
    let stand_in = process_id(&bin.join("git.pid"));
    assert!(!alive(stand_in), "the Git child {stand_in} is gone");
}

/// Each recorded output's size stands 9 MiB or more from the size at which the script's result
/// changes under its limit. The interpreter's own address space usage determines that threshold.
#[test]
fn a_git_output_is_held_and_refused_at_each_recorded_limit() {
    let rows = recorded();
    let mut faults = Vec::new();
    let mut refused = BTreeMap::<u64, Vec<bool>>::new();
    for row in &rows {
        if text(member(row, "start")) != PLAIN {
            continue;
        }
        let id = text(member(row, "id"));
        let scratch = built(row);
        let expected = expected(row);
        let run = finished(limited(command(&scratch, row), space(row)), id);
        if run != expected {
            faults.push(format!("{id}: {run:?} for {expected:?}"));
        }
        let at = refused.entry(space(row)).or_default();
        at.push(expected.1 == EXHAUSTED);
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    let limits = [292_000, 380_000, 480_000].map(|limit: u64| limit * 1024);
    let pairs: Vec<_> = refused.into_iter().collect();
    let held_then_refused = |limit| (limit, vec![false, true]);
    assert_eq!(pairs, limits.map(held_then_refused));
}

/// `sized` returns the shell script used as the `git` stand-in: it writes `size` bytes to
/// standard output and a line to standard error and exits 1. It writes one byte, then 32,767
/// bytes by one `write` call, and pauses 0.2 seconds after each of the two before it writes the
/// rest. The pauses give the reader time to consume the first byte and the next 32,767 bytes
/// before the rest arrives. `replayed` compares the tool's streams and exit status with the
/// script's recorded results for each eligible row.
fn sized(size: u64) -> String {
    let rest = size
        .checked_sub(32_768)
        .expect("a size of 32,768 bytes or more");
    format!(
        "#!/bin/sh\nprintf x\nsleep 0.2\ndd if=/dev/zero bs=32767 count=1 2>/dev/null\nsleep 0.2\n\
         head -c {rest} /dev/zero\necho reason >&2\nexit 1\n"
    )
}

/// The script's line for a `git rev-parse` of [`ABSENT`] that exits 1 with `reason` on standard
/// error, exit 2.
fn unresolved() -> String {
    format!("validate_contract: {ABSENT} is no commit of this repository: reason\n")
}

/// `replayed` selects the rows of [`SIZED`] where `row.archive.is_some() == archive`, runs the
/// tool on each eligible one and compares its streams and exit with the script's. It returns the
/// count of the selected rows and of those that ran: a row that names an archive is eligible
/// where the host's archive has that size.
fn replayed(archive: bool) -> (usize, usize) {
    let (mut listed, mut ran) = (0, 0);
    let mut faults = Vec::new();
    for row in SIZED.iter().filter(|row| row.archive.is_some() == archive) {
        listed += 1;
        let eligible = row
            .archive
            .is_none_or(|size| fs::metadata(ARCHIVE).is_ok_and(|held| held.len() == size));
        if !eligible {
            continue;
        }
        ran += 1;
        let scratch = Tree::new();
        let bin = scratch.path().join("bin");
        fs::create_dir(&bin).expect("the stand-in's directory is made");
        executable(&bin.join("git"), &sized(row.size));
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let args = ["ledger.json", "--root", ".", "--project", "project.yaml"];
        let mut command = tool(scratch.path(), &path, &args);
        command.args(["--freeze-commit", ABSENT]);
        command.env("LC_ALL", row.locale);
        let space = row.limit.checked_mul(1024).expect("a limit in bytes");
        let run = finished(limited(command, space), row.name);
        let line = if row.exhausted {
            EXHAUSTED.to_owned()
        } else {
            unresolved()
        };
        let expected = (String::new(), line, Some(2));
        if run != expected {
            faults.push(format!("{}: {run:?} for {expected:?}", row.name));
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
    (listed, ran)
}

#[test]
fn a_git_output_is_refused_at_the_join_and_held_below_it_under_the_recorder_s_locale_archive() {
    let (listed, ran) = replayed(true);
    assert_eq!(listed, 2);
    assert!(ran == 0 || ran == listed);
    println!("{ran} of {listed} rows ran: the others rest on a locale archive of another size");
}

#[test]
fn a_git_output_is_refused_at_the_join_and_held_below_it_where_no_archive_decides() {
    assert_eq!(replayed(false), (3, 3));
}

/// The sparse ledger matches the address space limit, so buffering it alongside the script's
/// existing allocations would exceed the limit.
#[test]
fn a_ledger_past_the_address_space_limit_ends_with_the_memory_error_line() {
    let scratch = Tree::new();
    let ledger = File::create(scratch.path().join("big.json")).expect("the ledger is made");
    ledger.set_len(SPACE).expect("the ledger is sized");
    let command = tool(scratch.path(), "/usr/bin:/bin", &["big.json"]);
    let run = finished(limited(command, SPACE), "big-ledger");
    assert_eq!(run, (String::new(), EXHAUSTED.to_owned(), Some(2)));
}

/// Where SIGCHLD is ignored, the wait for the Git child fails with `ECHILD` and the script's
/// `subprocess` reads the child's exit as 0. Git's `rev-parse` of [`ABSENT`] fails with empty
/// output, so the script reports only that [`ABSENT`] is no commit of this repository.
#[test]
fn a_git_child_s_exit_reads_as_0_where_sigchld_is_ignored() {
    let scratch = Tree::new();
    let args = ["ledger.json", "--root", ".", "--project", "project.yaml"];
    let mut command = tool(scratch.path(), "/usr/bin:/bin", &args);
    command.args(["--freeze-commit", ABSENT]);
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `signal`, and an
    // ignored signal stays ignored across `execve`.
    unsafe {
        command.pre_exec(|| {
            if libc::signal(libc::SIGCHLD, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let run = finished(command.spawn().expect("the tool starts"), "sigchld");
    let line = format!("validate_contract: {ABSENT} is no commit of this repository\n");
    assert_eq!(run, (String::new(), line, Some(2)));
}

/// Python's EUC-JP codec decodes the bytes 8F A2 B7 to U+007E, which it encodes to the byte 7E.
/// The script holds the resolved receipts directory as text, so under `ja_JP.eucjp` it tries to
/// list `rec~` instead of the target `rec\x8f\xa2\xb7`. The lookup fails with
/// `FileNotFoundError`. The script reports up to 200 code points of the exception message and
/// exits with status 2.
#[test]
fn a_receipts_link_is_listed_by_the_bytes_the_codec_encodes_its_decoded_target_to() {
    assert!(
        super::contract_host::installed("ja_JP.eucjp"),
        "the case needs the locale ja_JP.eucjp installed"
    );
    let scratch = Tree::new();
    let top = fs::canonicalize(scratch.path()).expect("the scratch resolves");
    let chaos = scratch.path().join("chaos");
    fs::create_dir(&chaos).expect("the contract's directory is made");
    let target = OsStr::from_bytes(b"rec\x8f\xa2\xb7");
    fs::create_dir(chaos.join(target)).expect("the link's target is made");
    symlink(target, chaos.join("receipts")).expect("the link is made");
    let args = ["ledger.json", "--root", ".", "--receipts", "chaos/receipts"];
    let mut command = tool(scratch.path(), "/usr/bin:/bin", &args);
    command.env("LC_ALL", "ja_JP.eucjp");
    let run = finished(command.spawn().expect("the tool starts"), "spelling");
    let words = format!(
        "[Errno 2] No such file or directory: '{}/chaos/rec~'",
        top.to_str().expect("a UTF-8 path")
    );
    let cut: String = words.chars().take(200).collect();
    let expected = format!(
        "validate_contract: cannot read receipts under chaos/receipts: FileNotFoundError: {cut}\n"
    );
    assert_eq!(run, (String::new(), expected, Some(2)));
}
