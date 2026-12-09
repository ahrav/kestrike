//! The cases exercise `kestrike-tools <top> chaos-validate-contract` and its Git child where
//! memory runs out, where SIGCHLD is ignored and where a link's target has two spellings under
//! the locale's codec. Each case holds the standard output, the
//! standard error and the exit status of `chaos/tools/validate_contract.py` at the commit
//! `7592e8ab22ec6810fe3fce64e2ad1d23224842c1` under
//! Python 3.9.25, started as `python3 -I -B` in a directory with the ledger and the project file
//! of `chaos_contract_streams`, under `LC_ALL=C.UTF-8` or the locale the case names.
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

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use kestrike_tools::tools::chaos_validate_contract::NAME;

use crate::pre_push_checks::push::{alive, executable, fresh, process_id};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const LEDGER: &str = include_str!("../chaos_contract_streams/ledger.json");
const PROJECT: &str = include_str!("../chaos_contract_streams/project.yaml");

/// The address space limit of the cases that run out of memory, in bytes.
const SPACE: libc::rlim_t = 512 << 20;

/// The locale archive the C library maps on a host that holds one.
const ARCHIVE: &str = "/usr/lib/locale/locale-archive";

/// The size in bytes of the locale archive of the host the rows of [`SIZED`] were recorded on.
const RECORDED_ARCHIVE: u64 = 223_542_144;

struct SizedRow {
    name: &'static str,
    /// The value of `LC_ALL` the script and the tool start under.
    locale: &'static str,
    /// The address space limit in kibibytes, the unit of the shell's `ulimit -v`.
    limit: libc::rlim_t,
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
///
/// Rows with the `band-` prefix bracket the size at which the script's result changes under
/// their limit. Under 524,288 KiB and `C.UTF-8` the script held 142,213,120 bytes and refused
/// 142,278,656; under 262,144 KiB and `C` it held 120,127,488 bytes and refused 120,193,024.
/// Each row stands 1 MiB or more from the nearer of those sizes.
const SIZED: [SizedRow; 11] = [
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
    SizedRow {
        name: "band-held",
        locale: "C.UTF-8",
        limit: 524_288,
        size: 141_033_472,
        archive: Some(RECORDED_ARCHIVE),
        exhausted: false,
    },
    SizedRow {
        name: "band-refused-low",
        locale: "C.UTF-8",
        limit: 524_288,
        size: 143_130_624,
        archive: Some(RECORDED_ARCHIVE),
        exhausted: true,
    },
    SizedRow {
        name: "band-refused-high",
        locale: "C.UTF-8",
        limit: 524_288,
        size: 144_179_200,
        archive: Some(RECORDED_ARCHIVE),
        exhausted: true,
    },
    SizedRow {
        name: "band-held-c",
        locale: "C",
        limit: 262_144,
        size: 119_013_376,
        archive: None,
        exhausted: false,
    },
    SizedRow {
        name: "band-refused-low-c",
        locale: "C",
        limit: 262_144,
        size: 121_634_816,
        archive: None,
        exhausted: true,
    },
    SizedRow {
        name: "band-refused-high-c",
        locale: "C",
        limit: 262_144,
        size: 122_683_392,
        archive: None,
        exhausted: true,
    },
];

/// The script's line for an uncaught `MemoryError`, exit 2.
const EXHAUSTED: &str =
    "validate_contract: the check itself failed and decided nothing: MemoryError: \n";

/// A full object id that names no commit.
const ABSENT: &str = "0123456789abcdef0123456789abcdef01234567";

/// The cases treat a tool still running after 60 seconds as hung.
const LIMIT: Duration = Duration::from_secs(60);

/// The scratch directory of one case. The drop removes it.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let scratch = Self(fresh(scratch_root(), "chaos-contract-child-"));
        fs::write(scratch.0.join("ledger.json"), LEDGER).expect("the ledger is written");
        fs::write(scratch.0.join("project.yaml"), PROJECT).expect("the project file is written");
        scratch
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            removed.expect("the scratch directory is removed");
        }
    }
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

/// `limited` starts `command` under an address space limit of `space` bytes.
fn limited(mut command: Command, space: libc::rlim_t) -> Child {
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `setrlimit` with
    // a stack-local `rlimit`; on failure, it returns `io::Error::last_os_error()`.
    unsafe {
        command.pre_exec(move || {
            let limit = libc::rlimit {
                rlim_cur: space,
                rlim_max: space,
            };
            if libc::setrlimit(libc::RLIMIT_AS, &limit) != 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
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
    let scratch = Scratch::new();
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).expect("the stand-in's directory is made");
    let flood = "#!/bin/sh\necho $$ > \"$0.new\" && mv \"$0.new\" \"$0.pid\"\ntrap '' PIPE\nyes\n\
                 sleep 90\n";
    executable(&bin.join("git"), flood);
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let args = ["ledger.json", "--root", ".", "--project", "project.yaml"];
    let mut command = tool(&scratch.0, &path, &args);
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
    let scratch = Scratch::new();
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).expect("the stand-in's directory is made");
    let flood = "#!/bin/sh\necho $$ > \"$0.new\" && mv \"$0.new\" \"$0.pid\"\ntrap '' PIPE\nyes\n\
                 sleep 90\n";
    executable(&bin.join("git"), flood);
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let args = ["ledger.json", "--root", ".", "--project", "project.yaml"];
    let mut command = tool(&scratch.0, &path, &args);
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
/// tool. Under the same conditions the script's `subprocess.run` kills the flooding stand-in
/// by its process id at the `MemoryError`, and the stand-in is gone when the script has ended.
#[test]
fn a_flooding_git_child_is_killed_where_sigchld_is_ignored_and_no_descriptor_opens() {
    let scratch = Scratch::new();
    let bin = scratch.0.join("bin");
    fs::create_dir(&bin).expect("the stand-in's directory is made");
    let flood = "#!/bin/sh\necho $$ > \"$0.new\" && mv \"$0.new\" \"$0.pid\"\ntrap '' PIPE\nyes\n\
                 sleep 90\n";
    executable(&bin.join("git"), flood);
    let path = format!("{}:/usr/bin:/bin", bin.display());
    let args = ["ledger.json", "--root", ".", "--project", "project.yaml"];
    let mut command = tool(&scratch.0, &path, &args);
    command.args(["--freeze-commit", ABSENT]);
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
    let run = finished(limited(command, SPACE), "flood-unopened");
    assert_eq!(run, (String::new(), EXHAUSTED.to_owned(), Some(2)));
    let stand_in = process_id(&bin.join("git.pid"));
    assert!(!alive(stand_in), "the Git child {stand_in} is gone");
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
        let scratch = Scratch::new();
        let bin = scratch.0.join("bin");
        fs::create_dir(&bin).expect("the stand-in's directory is made");
        executable(&bin.join("git"), &sized(row.size));
        let path = format!("{}:/usr/bin:/bin", bin.display());
        let args = ["ledger.json", "--root", ".", "--project", "project.yaml"];
        let mut command = tool(&scratch.0, &path, &args);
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
    assert_eq!(listed, 5);
    assert!(ran == 0 || ran == listed);
    println!("{ran} of {listed} rows ran: the others rest on a locale archive of another size");
}

#[test]
fn a_git_output_is_refused_at_the_join_and_held_below_it_where_no_archive_decides() {
    assert_eq!(replayed(false), (6, 6));
}

/// The sparse ledger matches the address space limit, so buffering it alongside the script's
/// existing allocations would exceed the limit.
#[test]
fn a_ledger_past_the_address_space_limit_ends_with_the_memory_error_line() {
    let scratch = Scratch::new();
    let ledger = File::create(scratch.0.join("big.json")).expect("the ledger is made");
    ledger.set_len(SPACE).expect("the ledger is sized");
    let command = tool(&scratch.0, "/usr/bin:/bin", &["big.json"]);
    let run = finished(limited(command, SPACE), "big-ledger");
    assert_eq!(run, (String::new(), EXHAUSTED.to_owned(), Some(2)));
}

/// Where SIGCHLD is ignored, the wait for the Git child fails with `ECHILD` and the script's
/// `subprocess` reads the child's exit as 0. Git's `rev-parse` of [`ABSENT`] fails with empty
/// output, so the script reports only that [`ABSENT`] is no commit of this repository.
#[test]
fn a_git_child_s_exit_reads_as_0_where_sigchld_is_ignored() {
    let scratch = Scratch::new();
    let args = ["ledger.json", "--root", ".", "--project", "project.yaml"];
    let mut command = tool(&scratch.0, "/usr/bin:/bin", &args);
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
    let scratch = Scratch::new();
    let top = fs::canonicalize(&scratch.0).expect("the scratch resolves");
    let chaos = scratch.0.join("chaos");
    fs::create_dir(&chaos).expect("the contract's directory is made");
    let target = OsStr::from_bytes(b"rec\x8f\xa2\xb7");
    fs::create_dir(chaos.join(target)).expect("the link's target is made");
    symlink(target, chaos.join("receipts")).expect("the link is made");
    let args = ["ledger.json", "--root", ".", "--receipts", "chaos/receipts"];
    let mut command = tool(&scratch.0, "/usr/bin:/bin", &args);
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
