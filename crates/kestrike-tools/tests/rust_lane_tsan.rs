//! Cases of the ThreadSanitizer step of `scripts/rust-lane.sh`: the listing and its filters, the
//! sanitized run and its reports, the control that must race, the records the step clears and
//! writes, and its refusals ahead of a build. Each row has a [`Lane`] of its own and a run
//! directory inside that `Lane`'s scratch directory, where [`tsan_lane`] writes a copy of the
//! script, the stand-ins and the texts they print, and starts the copy in `root` with the
//! evidence directory and the summary inside the run directory.

#![cfg(target_os = "linux")]

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::io;
use std::marker::PhantomData;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use kestrike_tools::json::Value;
use kestrike_tools::shell;
use kestrike_tools::text::{self, Text};
use regex::Regex;

use crate::fis_support::rows::text as string;
use crate::host_stop_controller::listing_top;
use crate::pre_push_checks::push::{Run, fresh, top, which};
use crate::readiness_access::scans::{owned, pairs as stale, text_at};
use crate::restart::{executable, shell_word};
use crate::rust_lane::{Lane, led_by};
use crate::rust_lane_hosts::{AARCH64_CPUINFO, lane_copy, native_pins, new_dir, new_file, uname};
use crate::suite_with_selection::{committed, member, texts};

/// Each lane measures this limit from a monotonic clock reading taken before the lane starts.
const LIMIT: Duration = Duration::from_secs(120);

const SCRIPT: &str = "scripts/rust-lane.sh";

static STATUS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^( *Running)( .*\n)").expect("the status pattern compiles"));

static VERBOSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^( *Running) unittests src/lib\.rs \((.*)\)\n")
        .expect("the verbose pattern compiles")
});

const TSAN_CONTROL: &str =
    "storage::gate::tests::negative_control_a_relaxed_take_races_the_guarded_counter";
const TSAN_POSITIVE: &str =
    "storage::gate::tests::contending_takers_and_waiters_never_overlap_and_see_each_other";

const TSAN_RESULT: &str = "test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 6100 filtered out; finished in 9.10s\n";

/// A test of `storage` that `storage_unit` builds, and the result line of that executable's run.
const TSAN_MOVED: &str = "storage::hit_tests::a_lost_volume_refuses_a_ready_fills_publication";
const TSAN_MOVED_RESULT: &str = "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.20s\n";

/// Cargo's status line ahead of `storage_unit`'s section in a listing and in a run.
const STORAGE_UNIT: &str =
    "     Running src/storage_unit.rs (/target/tsan/debug/deps/storage_unit-0000000000000004)\n";

const CELL_UNIT: &str =
    "     Running src/cell_unit.rs (/target/tsan/debug/deps/cell_unit-0000000000000005)\n";

const TSAN_TREES: [&str; 3] = [
    "storage::device::spdk::hardware_tests::batch::rows_tests::a_row_reads_its_units",
    "storage::device::spdk::hardware_tests::cell::state_tests::a_state_keeps_its_record",
    "storage::device::spdk::hardware_tests::gated::owner_tests::a_tenure_opens_fresh",
];
const TSAN_TREES_RESULT: &str = "test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 6.30s\n";

const TSAN_FILTERS: [&str; 7] = [
    "storage::",
    "storage::device::spdk::hardware_tests::batch::",
    "storage::device::spdk::hardware_tests::cell::",
    "storage::device::spdk::hardware_tests::gated::",
    "index::",
    "net::client::route",
    "native::hosted::",
];

/// The creation stack of the racing thread, which names the gate's contention workload.
const TSAN_CREATED: &str = concat!(
    "  Thread T3 (tid=4246, running) created by main thread at:\n",
    "    #1 std::thread::scoped::Scope::spawn::<kestrike::storage::gate::tests::contend<\u{2026}>::{closure#0}::{closure#0}> ",
    "scoped.rs:179\n",
);

const TSAN_RACE_SUMMARY: &str = "SUMMARY: ThreadSanitizer: data race /src/crates/kestrike/src/storage/gate.rs:355:34 in {closure#0}<\u{2026}WeakGate\u{2026}>\n";

const NO_CREDIT: &str = "- this step credits no obligation record;";

/// The record files the step clears at its start, each `<name>.txt` in the evidence directory.
const TSAN_RECORDS: [&str; 11] = [
    "pins",
    "pkg-config",
    "replay",
    "build",
    "build-cell",
    "list",
    "run",
    "exit",
    "control",
    "controls",
    "failure",
];

fn tsan_list() -> String {
    format!(
        "     Running unittests src/lib.rs (/target/tsan/debug/deps/kestrike-0000000000000003)\n\
         storage::gate::tests::gate_is_exclusive_and_reopens_on_release: test\n{TSAN_POSITIVE}: test\n{TSAN_CONTROL}: test\n\
         index::bucket::tests::a_bucket_holds_its_chains: test\n\
         net::client::route_tests::a_route_reaches_its_peer: test\n\
         native::hosted::runtime_tests::four_callers_complete_their_gets: test\n\n6 tests, 0 benchmarks\n\
         {CELL_UNIT}{}: test\n\n3 tests, 0 benchmarks\n\
         {STORAGE_UNIT}{TSAN_MOVED}: test\n\n1 test, 0 benchmarks\n",
        TSAN_TREES.join(": test\n")
    )
}

/// One passing line for each filter, the positive gate test's among them.
fn tsan_passed() -> String {
    format!(
        "test {TSAN_POSITIVE} ... ok\ntest index::bucket::tests::a_bucket_holds_its_chains ... ok\n\
         test net::client::route_tests::a_route_reaches_its_peer ... ok\n\
         test native::hosted::runtime_tests::four_callers_complete_their_gets ... ok\n"
    )
}

/// The section of `storage_unit` in a run that passed its one test.
fn moved_passed() -> String {
    format!("{STORAGE_UNIT}\nrunning 1 test\ntest {TSAN_MOVED} ... ok\n\n{TSAN_MOVED_RESULT}\n")
}

fn trees_passed(left: &[&str]) -> String {
    let lines: String = TSAN_TREES
        .iter()
        .map(|test| {
            let word = if left.contains(test) { "ignored" } else { "ok" };
            format!("test {test} ... {word}\n")
        })
        .collect();
    let result = TSAN_TREES_RESULT.replace(
        "3 passed; 0 failed; 0 ignored",
        &format!(
            "{} passed; 0 failed; {} ignored",
            3 - left.len(),
            left.len()
        ),
    );
    format!("{CELL_UNIT}\nrunning 3 tests\n{lines}\n{result}\n")
}

fn tsan_race_frames() -> String {
    [
        "WARNING: ThreadSanitizer: data race (pid=4243)\n  Read of size 8 at 0xffff953eb0e0 by thread T3:\n",
        "    #0 {closure#0}<kestrike::storage::gate::WeakGate<core::sync::atomic::Atomic<u32>, true>> ",
        "/src/crates/kestrike/src/storage/gate.rs:355:34 (kestrike+0x40715b0)\n",
        "    #1 std::sys::backtrace::__rust_begin_short_backtrace::<kestrike::storage::gate::tests::contend<\u{2026}>::{closure#0}> ",
        "backtrace.rs:166:18\n",
        TSAN_CREATED,
    ]
    .concat()
}

/// `Report::texts` gives one text for each report file of the control's process.
#[derive(Clone, Copy)]
enum Report {
    /// A data race summarized in `storage/gate.rs` with a frame of the workload.
    Race,
    OtherFrame,
    OtherKind,
    NoWorkload,
    /// The race's frames and its summary in two files.
    Split,
}

impl Report {
    fn texts(self) -> Vec<String> {
        match self {
            Self::Race => vec![format!(
                "==================\n{}{TSAN_RACE_SUMMARY}==================\n",
                tsan_race_frames()
            )],
            Self::OtherFrame => vec![[
                "WARNING: ThreadSanitizer: data race (pid=4243)\n  Write of size 8 at 0x7b0400000010 by thread T2:\n",
                "    #0 std::sync::poison::mutex::Mutex::lock /rust/library/std/src/sync/poison/mutex.rs:400:9\n",
                TSAN_CREATED,
                "SUMMARY: ThreadSanitizer: data race /rust/library/std/src/sync/poison/mutex.rs:400:9 in Mutex::lock\n",
            ]
            .concat()],
            Self::OtherKind => vec![[
                "WARNING: ThreadSanitizer: lock-order-inversion (potential deadlock) (pid=4243)\n",
                "    #0 {closure#0} /src/crates/kestrike/src/storage/gate.rs:355:34\n",
                TSAN_CREATED,
                "SUMMARY: ThreadSanitizer: lock-order-inversion (potential deadlock) /src/crates/kestrike/src/storage/gate.rs:355:34 ",
                "in {closure#0}<\u{2026}WeakGate\u{2026}>\n",
            ]
            .concat()],
            Self::NoWorkload => vec![
                tsan_race_frames()
                    .replace("storage::gate::tests::contend", "storage::gate::tests::other")
                    + TSAN_RACE_SUMMARY,
            ],
            Self::Split => vec![
                tsan_race_frames(),
                format!("WARNING: ThreadSanitizer: data race (pid=4244)\n{TSAN_RACE_SUMMARY}"),
            ],
        }
    }
}

/// The phase whose deadline the copy of the script sets to one second.
#[derive(Clone, Copy, PartialEq)]
enum Cut {
    Build,
    BuildCell,
    /// The listing, which builds `storage_unit` under the build's deadline.
    List,
    Run,
    Control,
}

impl Cut {
    fn minutes(self) -> &'static str {
        match self {
            Self::Build | Self::List => "TSAN_BUILD_MINUTES",
            Self::BuildCell => "TSAN_BUILD_CELL_MINUTES",
            Self::Run => "TSAN_RUN_MINUTES",
            Self::Control => "TSAN_CONTROL_MINUTES",
        }
    }
}

#[derive(PartialEq)]
enum Symbolizer {
    Usable,
    /// Its `--version` exits 1.
    Broken,
    /// Lookup of `llvm-symbolizer` on the lane's `PATH` fails.
    Absent,
}

enum ReportTo {
    File,
    Stderr,
}

/// The inputs of one run of the step. `listing` and `run` replace the default listing and run
/// text; a run text names the stand-in test executable by `@EXE@`. `stale` maps paths under the
/// evidence directory to texts written there ahead of the lane. `report` is what the control's
/// process writes, and `None` writes nothing. `relative` passes `EVIDENCE` as
/// `../<evidence_name>`, and `linked` reaches the run directory through a link beside it. `early`
/// has the stand-in Cargo print the run text before it touches `ready` in a cut run.
struct Tsan {
    machine: &'static str,
    symbolizer: Symbolizer,
    listing: Option<String>,
    list_exit: i32,
    run: Option<String>,
    run_exit: i32,
    run_report: bool,
    report: Option<Report>,
    report_to: ReportTo,
    control_exit: i32,
    cut: Option<Cut>,
    stale: Vec<(String, String)>,
    relative: bool,
    linked: bool,
    evidence_name: &'static str,
    early: bool,
}

impl Default for Tsan {
    fn default() -> Self {
        Self {
            machine: "aarch64",
            symbolizer: Symbolizer::Usable,
            listing: None,
            list_exit: 0,
            run: None,
            run_exit: 0,
            run_report: false,
            report: Some(Report::Race),
            report_to: ReportTo::File,
            control_exit: 66,
            cut: None,
            stale: Vec::new(),
            relative: false,
            linked: false,
            evidence_name: "evidence",
            early: false,
        }
    }
}

/// The outcome of one run: the lane's exit and streams, the run directory as the lane was given
/// it, its evidence directory, and the texts of the stand-in Cargo's and test executable's call
/// logs, each empty where its stand-in made no call. `lane` borrows the [`Lane`] whose drop removes
/// the directories these paths name.
struct Ran<'a> {
    step: Run,
    run_dir: PathBuf,
    evidence: PathBuf,
    calls: String,
    executions: String,
    lane: PhantomData<&'a Lane>,
}

impl Ran<'_> {
    fn output(&self) -> String {
        format!("{}{}", self.step.stdout, self.step.stderr)
    }

    fn evidence(&self, name: &str) -> String {
        text_at(&self.evidence.join(name))
    }

    fn summary(&self) -> String {
        text_at(&self.run_dir.join("summary.md"))
    }
}

fn quoted(text: &str) -> String {
    shell::join(&[Text::from(text)]).to_string()
}

fn utf8(path: &Path) -> &str {
    path.to_str()
        .unwrap_or_else(|| panic!("{} is not UTF-8", path.display()))
}

/// `logged` reads a call log, which stays absent where its stand-in was never called.
fn logged(path: &Path) -> String {
    match fs::read_to_string(path) {
        Ok(text) => text::newlines(text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// `tsan_system` makes `lane`'s `tsan-system`, with one link for each command name on the
/// support's `PATH` to the first directory entry of that name, leaving out `llvm-symbolizer` so the
/// host's symbolizer stays off the lane's `PATH`. It creates the directory exclusively, so a second
/// call for one `Lane` panics in [`new_dir`].
fn tsan_system(lane: &Lane) -> PathBuf {
    let system = lane.path("tsan-system");
    new_dir(&system);
    let path = led_by(&lane.bin());
    for directory in std::env::split_paths(&path) {
        if !directory.is_dir() {
            continue;
        }
        let entries = fs::read_dir(&directory)
            .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
        for entry in entries {
            let entry = entry.unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
            let name = entry.file_name();
            if name == "llvm-symbolizer" {
                continue;
            }
            match symlink(directory.join(&name), system.join(&name)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => panic!("{}: {error}", system.join(&name).display()),
            }
        }
    }
    system
}

/// `symbolizer_stub` writes `directory/llvm-symbolizer`, whose `--version` reports LLVM 22.1.8
/// where `usable` holds and exits 1 where it does not; every other call exits 1.
fn symbolizer_stub(usable: bool, directory: &Path) {
    let report = if usable {
        "printf 'LLVM (http://llvm.org/):\\n  LLVM version 22.1.8\\n'"
    } else {
        "echo 'stub: unusable' >&2; exit 1"
    };
    let body = format!(
        "#!/usr/bin/env bash\n[ \"$*\" != --version ] || {{ {report}; exit 0; }}\nexit 1\n"
    );
    executable(&directory.join("llvm-symbolizer"), &body);
}

/// The generated Cargo script logs each call with nine environment variables to `calls`, shows the
/// run text that the three `CARGO_TERM_*` values select and exits 101 where quiet and verbose are
/// both `true`. It works in `crates/kestrike`, answers `fuzz --version`, the build, the listing and
/// the selection run, and exits 97 for any other call. In a cut phase it touches `ready` and sleeps
/// 5 seconds.
fn stand_in_cargo(options: &Tsan, run_dir: &Path, calls: &Path, ready: &str) -> String {
    let cut = |phase| u8::from(options.cut == Some(phase));
    format!(
        concat!(
            "#!/usr/bin/env bash\n",
            "echo \"$* | RUSTFLAGS=$RUSTFLAGS | TSAN_OPTIONS=$TSAN_OPTIONS | encoded=${{CARGO_ENCODED_RUSTFLAGS-unset}} | opt=$CARGO_PROFILE_DEV_OPT_LEVEL | debug=${{CARGO_PROFILE_DEV_DEBUG-unset}} | color=${{CARGO_TERM_COLOR-unset}} | quiet=${{CARGO_TERM_QUIET-unset}} | verbose=${{CARGO_TERM_VERBOSE-unset}} | target=$CARGO_TARGET_DIR\" >> {calls}\n",
            "shown=run.txt\n",
            "[ \"${{CARGO_TERM_COLOR-}}\" != always ] || shown=run-colored.txt\n",
            "[ \"${{CARGO_TERM_VERBOSE-}}\" != true ] || shown=run-verbose.txt\n",
            "[ \"${{CARGO_TERM_QUIET-}}\" != true ] || shown=run-quiet.txt\n",
            "[ \"${{CARGO_TERM_QUIET-}}${{CARGO_TERM_VERBOSE-}}\" != truetrue ] || {{ echo 'error: cannot set both `term.verbose` and `term.quiet`' >&2; exit 101; }}\n",
            "mkdir -p crates/kestrike && cd crates/kestrike\n",
            "case \" $* \" in\n",
            "  *\" fuzz --version \"*) echo \"cargo-fuzz $CARGO_FUZZ\"; exit 0 ;;\n",
            "  *\" --test cell_unit --no-run \"*)\n",
            "    [ {build_cell} = 0 ] || {{ touch {ready}; sleep 5; }}\n",
            "    exit 0 ;;\n",
            "  *\" --no-run \"*)\n",
            "    [ {build} = 0 ] || {{ touch {ready}; sleep 5; }}\n",
            "    exit 0 ;;\n",
            "  *\" --list \"*)\n",
            "    [ {listing} = 0 ] || {{ touch {ready}; sleep 5; }}\n",
            "    cat {list}; exit {list_exit} ;;\n",
            "  *\" --skip \"*)\n",
            "    [ {run_report} = 0 ] || printf 'WARNING: ThreadSanitizer: data race\\n' > \"${{TSAN_OPTIONS##*log_path=}}.4242\"\n",
            "{early}",
            "    [ {run} = 0 ] || {{ touch {ready}; sleep 5; }}\n",
            "    cat {run_dir}/\"$shown\"; exit {run_exit} ;;\n",
            "esac\n",
            "echo \"unexpected cargo $*\" >&2; exit 97\n",
        ),
        calls = shell_word(calls),
        build = cut(Cut::Build),
        build_cell = cut(Cut::BuildCell),
        listing = cut(Cut::List),
        ready = ready,
        list = shell_word(&run_dir.join("list.txt")),
        list_exit = options.list_exit,
        run_report = u8::from(options.run_report),
        early = if options.early {
            format!("    cat {}/\"$shown\"\n", shell_word(run_dir))
        } else {
            String::new()
        },
        run = cut(Cut::Run),
        run_dir = shell_word(run_dir),
        run_exit = options.run_exit,
    )
}

/// `tsan_lane` makes a run directory in `lane`'s scratch directory, with a copy of the script in
/// `root` that reads the run's `cpuinfo` and, under a cut, gives that phase `deadline 1`, and
/// starts `bash scripts/rust-lane.sh tsan` in `root`. The stand-in `sleep` holds a one-second
/// deadline until the cut phase has touched `ready`, so the phase writes its reports before that
/// deadline starts. The lane's `PATH` starts with the run's `bin`, followed by the directory from
/// [`tsan_system`], and `HOME` contains a space. The environment sets `CARGO_ENCODED_RUSTFLAGS`
/// and requests colored, quiet and verbose output, and the lane clears or overrides each.
///
/// The stand-in test executable logs its call, writes the texts of `report` to
/// `<log_path>.4243` and on, or to standard error, and exits with `control_exit`. The run text
/// stands in four files: plain, with its `Running` word colored, with the `Running` line dropped,
/// and with that line replaced by the backquoted command line, which holds the control's id.
///
/// # Panics
///
/// `tsan_lane` panics before it writes the row's files if the run directory's spelled path, or for
/// a `relative` row its canonical path, holds a byte outside printable ASCII, a space, a comma, a
/// colon or a percent sign. The lane refuses an evidence path with a space, a comma, a colon or a
/// percent sign, and `printf '%q '` writes a byte outside printable ASCII in a form
/// [`shell::split`] reads otherwise.
fn tsan_lane<'a>(lane: &'a Lane, options: &Tsan) -> Ran<'a> {
    let made = fresh(lane.dir(), "run-");
    let mut checked = vec![made.clone()];
    if options.relative {
        checked.push(
            fs::canonicalize(&made).unwrap_or_else(|error| panic!("{}: {error}", made.display())),
        );
    }
    for path in &checked {
        let spelled = utf8(path);
        assert!(
            spelled
                .bytes()
                .all(|byte| byte.is_ascii_graphic() && !b",:%".contains(&byte)),
            "{spelled}: the TSan rows need a scratch path of printable ASCII with no space, comma, colon or percent sign"
        );
    }
    let run_dir = if options.linked {
        let name = made.file_name().expect("a run directory has a name");
        let link = lane.dir().join(format!("{}-link", name.to_string_lossy()));
        symlink(&made, &link).unwrap_or_else(|error| panic!("{}: {error}", link.display()));
        link
    } else {
        made
    };
    let (root, evidence, bin) = (
        run_dir.join("root"),
        run_dir.join(options.evidence_name),
        run_dir.join("bin"),
    );
    new_dir(&bin);
    native_pins(&run_dir, &bin);
    new_file(&run_dir.join("cpuinfo"), AARCH64_CPUINFO.as_bytes());
    let phase = options
        .cut
        .map(|cut| format!("deadline \"${{{}}}m\"", cut.minutes()));
    let mut swaps = vec![("/proc/cpuinfo", "../cpuinfo")];
    if let Some(phase) = &phase {
        swaps.push((phase, "deadline 1"));
    }
    lane_copy(&root, &swaps);
    let launcher = format!(
        "#!/usr/bin/env bash\nset -eu\ntop=$(CDPATH= cd -P -- \"${{BASH_SOURCE[0]%/*}}/..\" && pwd -P)\nexec {} \"$top\" \"$@\"\n",
        shell_word(Path::new(env!("CARGO_BIN_EXE_kestrike-tools"))),
    );
    new_file(&root.join("scripts/tool.sh"), launcher.as_bytes());
    for (name, text) in &options.stale {
        let path = evidence.join(name);
        let parent = path.parent().expect("a stale file lies in a directory");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(parent)
            .unwrap_or_else(|error| panic!("{}: {error}", parent.display()));
        new_file(&path, text.as_bytes());
    }
    let (calls, executions) = (run_dir.join("cargo-calls"), run_dir.join("exe-calls"));
    let exe = run_dir.join("kestrike-0000000000000003");
    let ready = shell_word(&run_dir.join("ready"));
    let mut lines = vec![
        "#!/usr/bin/env bash".to_owned(),
        format!(
            "echo \"$0 $* | $TSAN_OPTIONS\" >> {}",
            shell_word(&executions)
        ),
    ];
    let texts = options.report.map_or_else(Vec::new, Report::texts);
    for (index, text) in texts.iter().enumerate() {
        let target = match options.report_to {
            ReportTo::File => format!("\"${{TSAN_OPTIONS##*log_path=}}.{}\"", 4243 + index),
            ReportTo::Stderr => "/dev/stderr".to_owned(),
        };
        lines.push(format!("printf '%s' {} > {target}", quoted(text)));
    }
    let control_cut = u8::from(options.cut == Some(Cut::Control));
    lines.push(format!(
        "[ {control_cut} = 0 ] || {{ touch {ready}; sleep 5; }}"
    ));
    lines.push(format!("exit {}", options.control_exit));
    executable(&exe, &(lines.join("\n") + "\n"));
    let head = fs::read(&exe).unwrap_or_else(|error| panic!("{}: {error}", exe.display()));
    assert!(
        head.starts_with(b"#!/usr/bin/env bash\n"),
        "{}",
        exe.display()
    );
    let run = options.run.clone().unwrap_or_else(|| {
        format!(
            "     Running unittests src/lib.rs (@EXE@)\n\nrunning 4 tests\n{}\n{TSAN_RESULT}\n{}{}",
            tsan_passed(),
            trees_passed(&[]),
            moved_passed()
        )
    });
    let listing = options.listing.clone().unwrap_or_else(tsan_list);
    new_file(&run_dir.join("list.txt"), listing.as_bytes());
    let run = run.replace("@EXE@", utf8(&exe));
    let filters: Vec<String> = (TSAN_FILTERS.iter())
        .map(|filter| format!("'{filter}'"))
        .collect();
    let command = format!(
        "${{1}} `${{2}} {} --skip '{TSAN_CONTROL}'`\n",
        filters.join(" ")
    );
    let colored = STATUS.replace_all(&run, "\x1b[1m\x1b[92m${1}\x1b[0m${2}");
    let forms = [
        ("run.txt", run.clone()),
        ("run-colored.txt", colored.into_owned()),
        ("run-quiet.txt", STATUS.replace_all(&run, "").into_owned()),
        (
            "run-verbose.txt",
            VERBOSE.replace_all(&run, command.as_str()).into_owned(),
        ),
    ];
    for (name, text) in forms {
        new_file(&run_dir.join(name), text.as_bytes());
    }
    executable(
        &bin.join("cargo"),
        &stand_in_cargo(options, &run_dir, &calls, &ready),
    );
    uname(&bin, options.machine);
    let sleep = shell_word(&which("sleep"));
    let body = format!(
        "#!/usr/bin/env bash\n[ \"$*\" != 1 ] || for _ in $(seq 600); do [ ! -e {ready} ] || break; {sleep} 0.05; done\nexec {sleep} \"$@\"\n"
    );
    executable(&bin.join("sleep"), &body);
    if options.symbolizer != Symbolizer::Absent {
        symbolizer_stub(options.symbolizer == Symbolizer::Usable, &bin);
    }
    let mut path = OsString::from(&bin);
    path.push(":");
    path.push(tsan_system(lane));
    let named: OsString = if options.relative {
        format!("../{}", options.evidence_name).into()
    } else {
        evidence.clone().into()
    };
    let mut command = lane.lane(&root, Path::new(SCRIPT), &["tsan"]);
    command
        .env_remove("CARGO_PROFILE_DEV_DEBUG")
        .env_remove("CARGO_PROFILE_DEV_OPT_LEVEL")
        .env("PATH", path)
        .env("HOME", run_dir.join("home dir"))
        .env("EVIDENCE", named)
        .env("GITHUB_STEP_SUMMARY", run_dir.join("summary.md"))
        .env("CARGO_ENCODED_RUSTFLAGS", "--cfg ambient")
        .env("CARGO_TERM_COLOR", "always")
        .env("CARGO_TERM_QUIET", "true")
        .env("CARGO_TERM_VERBOSE", "true");
    let step = lane.run_within(command, LIMIT);
    Ran {
        step,
        calls: logged(&calls),
        executions: logged(&executions),
        run_dir,
        evidence,
        lane: PhantomData,
    }
}

fn words(line: &Text) -> Vec<String> {
    shell::split(line)
        .unwrap_or_else(|error| panic!("{line:?}: {error:?}"))
        .iter()
        .map(|word| word.to_str().expect("a replay word is UTF-8").to_owned())
        .collect()
}

fn replay(ran: &Ran) -> Vec<Vec<String>> {
    Text::from(ran.evidence("replay.txt"))
        .splitlines()
        .iter()
        .map(words)
        .collect()
}

#[test]
fn the_tsan_step_runs_the_selection_then_requires_the_control_to_race() {
    let lane = Lane::new();
    let ran = tsan_lane(&lane, &Tsan::default());
    let (calls, executions, evidence) = (&ran.calls, &ran.executions, &ran.evidence);
    assert_eq!(ran.step.code, Some(0), "{}", ran.output());
    let sanitized = "+nightly-2026-07-27 test --locked -Zbuild-std --target aarch64-unknown-linux-gnu -p kestrike";
    let built = format!(
        "{sanitized} --lib --no-run | RUSTFLAGS=-Zsanitizer=thread -C target-feature=+lse |"
    );
    assert!(calls.contains(&built), "{calls}");
    let built_cell = format!(
        "{sanitized} --test cell_unit --no-run | RUSTFLAGS=-Zsanitizer=thread -C target-feature=+lse |"
    );
    assert!(calls.contains(&built_cell), "{calls}");
    let build = format!("{sanitized} --lib --test storage_unit --test cell_unit --");
    let listed = format!("{build} --list | RUSTFLAGS=-Zsanitizer=thread -C target-feature=+lse |");
    assert!(calls.contains(&listed), "{calls}");
    let selected = format!("{build} {} --skip {TSAN_CONTROL} |", TSAN_FILTERS.join(" "));
    assert!(calls.contains(&selected), "{calls}");
    let run_reports = utf8(&evidence.join("tsan-run/report")).to_owned();
    let control_reports = utf8(&evidence.join("tsan-control/report")).to_owned();
    let run_options =
        format!("TSAN_OPTIONS=halt_on_error=0 allocator_may_return_null=1 log_path={run_reports}");
    assert!(calls.contains(&run_options), "{calls}");
    let sanitized =
        format!("{selected} RUSTFLAGS=-Zsanitizer=thread -C target-feature=+lse | {run_options} |");
    assert!(calls.contains(&sanitized), "{calls}");
    let profile = Regex::new(
        r"\| encoded=unset \| opt=1 \| debug=line-tables-only \| color=never \| quiet=false \| verbose=false \| target=([^\n]+-tsan)\n",
    )
    .expect("the profile pattern compiles");
    assert_eq!(profile.find_iter(calls).count(), 4, "{calls}");
    let at = |needle: &str| {
        calls
            .find(needle)
            .unwrap_or_else(|| panic!("{needle}: {calls}"))
    };
    assert!(
        at(&built) < at(&built_cell)
            && at(&built_cell) < at(&listed)
            && at(&listed) < at(&selected),
        "{calls}"
    );
    assert_eq!(ran.evidence("exit.txt"), "0\n");
    let targets: Vec<&str> = profile
        .captures_iter(calls)
        .map(|found| {
            found
                .get(1)
                .expect("the pattern captures the target")
                .as_str()
        })
        .collect();
    let selection_call = calls
        .lines()
        .find(|line| line.starts_with(&selected))
        .unwrap_or_else(|| panic!("a call is the selection: {calls}"));
    let target = profile
        .captures(&format!("{selection_call}\n"))
        .unwrap_or_else(|| panic!("the selection names the lane's target: {calls}"))[1]
        .to_owned();
    assert_eq!(targets, [target.as_str(); 4], "{calls}");
    assert!(
        target.contains(' '),
        "HOME holds a space, so the replay must quote the target directory"
    );
    let spdk = lane.path("pkgconfig");
    let exe = ran.run_dir.join("kestrike-0000000000000003");
    let mut selection = owned(&[
        "env",
        "-u",
        "CARGO_ENCODED_RUSTFLAGS",
        "CARGO_PROFILE_DEV_OPT_LEVEL=1",
        "CARGO_PROFILE_DEV_DEBUG=line-tables-only",
        "CARGO_TERM_COLOR=never",
        "CARGO_TERM_QUIET=false",
        "CARGO_TERM_VERBOSE=false",
    ]);
    selection.push(format!("CARGO_TARGET_DIR={target}"));
    selection.push(format!("SPDK_PKG_CONFIG_PATH={}", utf8(&spdk)));
    selection.push("RUSTFLAGS=-Zsanitizer=thread -C target-feature=+lse".to_owned());
    selection.push(run_options.clone());
    selection.extend(owned(&[
        "cargo",
        "+nightly-2026-07-27",
        "test",
        "--locked",
        "-Zbuild-std",
        "--target",
        "aarch64-unknown-linux-gnu",
        "-p",
        "kestrike",
        "--lib",
        "--test",
        "storage_unit",
        "--test",
        "cell_unit",
        "--",
    ]));
    selection.extend(owned(&TSAN_FILTERS));
    selection.extend(owned(&["--skip", TSAN_CONTROL]));
    let control = vec![
        "env".to_owned(),
        format!(
            "TSAN_OPTIONS=halt_on_error=1 allocator_may_return_null=1 log_path={control_reports}"
        ),
        utf8(&exe).to_owned(),
        "--exact".to_owned(),
        TSAN_CONTROL.to_owned(),
    ];
    assert_eq!(replay(&ran), [selection, control]);
    assert_eq!(executions.matches('\n').count(), 1, "{executions}");
    let alone = Regex::new(&format!(
        r"kestrike-0000000000000003 --exact {} \| halt_on_error=1 allocator_may_return_null=1 log_path={}\n",
        regex::escape(TSAN_CONTROL),
        regex::escape(&control_reports)
    ))
    .expect("the control pattern compiles");
    assert!(alone.is_match(executions), "{executions}");
    assert_eq!(
        ran.evidence("controls.txt"),
        format!("{TSAN_CONTROL}\t66\tfound\n")
    );
    let pins = ran.evidence("pins.txt");
    let flags = "RUSTFLAGS=-Zsanitizer=thread -C target-feature=+lse; TSAN_OPTIONS=halt_on_error=0";
    assert!(pins.contains(flags), "{pins}");
    let symbolizer = format!(
        "- llvm-symbolizer {}; LLVM (http://llvm.org/): LLVM version 22.1.8\n",
        utf8(&ran.run_dir.join("bin/llvm-symbolizer"))
    );
    assert!(pins.contains(&symbolizer), "{pins}");
    let summary = ran.summary();
    let filters = [
        ("storage::", 7, 5),
        ("storage::device::spdk::hardware_tests::batch::", 1, 1),
        ("storage::device::spdk::hardware_tests::cell::", 1, 1),
        ("storage::device::spdk::hardware_tests::gated::", 1, 1),
        ("index::", 1, 1),
        ("net::client::route", 1, 1),
        ("native::hosted::", 1, 1),
    ];
    for (filter, listed, _) in filters {
        let line = format!("- ThreadSanitizer filter {filter} lists {listed} tests by prefix\n");
        assert!(summary.contains(&line), "{summary}");
    }
    for (filter, _, passed) in filters {
        let line = format!("- ThreadSanitizer filter {filter} passed {passed} tests\n");
        assert!(summary.contains(&line), "{summary}");
    }
    let credit = concat!(
        "- this step credits no obligation record; a clean run judges only the schedules that ran ",
        "and is no evidence about reordering on a weakly ordered CPU\n"
    );
    assert!(summary.contains(credit), "{summary}");
    let result = format!(
        "- ThreadSanitizer run: kestrike {}; storage_unit {}; cell_unit {}; no report.\n",
        TSAN_RESULT.trim_end(),
        TSAN_MOVED_RESULT.trim_end(),
        TSAN_TREES_RESULT.trim_end()
    );
    assert!(summary.contains(&result), "{summary}");
    let raced = format!(
        "- ThreadSanitizer control {TSAN_CONTROL} exited 66 and reported its race in storage::gate::tests::contend\n"
    );
    assert!(summary.contains(&raced), "{summary}");
    assert!(!evidence.join("failure.txt").exists());
}

/// The step judges the control and the run's verdict by this invocation's reports and records
/// alone.
#[test]
fn the_tsan_step_clears_earlier_reports_and_records_before_it_runs() {
    let race = Report::Race.texts().concat();
    let lane = Lane::new();
    let options = Tsan {
        stale: stale(&[("tsan-run/report.1", &race), ("failure.txt", "old\n")]),
        ..Tsan::default()
    };
    let ran = tsan_lane(&lane, &options);
    assert_eq!(
        ran.step.code,
        Some(0),
        "a selection report: {}",
        ran.output()
    );
    assert!(!ran.evidence.join("failure.txt").exists());

    let lane = Lane::new();
    let options = Tsan {
        report: None,
        stale: stale(&[("tsan-control/report.1", &race)]),
        ..Tsan::default()
    };
    let ran = tsan_lane(&lane, &options);
    assert_eq!(ran.step.code, Some(1), "a control report: {}", ran.output());
    let failure = ran.evidence("failure.txt");
    assert!(
        failure.contains("exited 66 with its report absent"),
        "{failure}"
    );

    let lane = Lane::new();
    let controls = format!("{TSAN_CONTROL}\t66\tfound\n");
    let options = Tsan {
        list_exit: 101,
        stale: stale(&[("controls.txt", &controls), ("exit.txt", "0\n")]),
        ..Tsan::default()
    };
    let ran = tsan_lane(&lane, &options);
    assert_eq!(
        ran.step.code,
        Some(1),
        "a passing control record: {}",
        ran.output()
    );
    let failure = ran.evidence("failure.txt");
    assert!(failure.contains("list failed"), "{failure}");
    assert!(!ran.evidence.join("controls.txt").exists());
    assert!(!ran.evidence.join("exit.txt").exists());
}

const UNCARRIED: &str = "holds a character TSAN_OPTIONS cannot carry in log_path";

const SELECTION: &str = " --skip ";

const RUN_VERDICT: &str = "- ThreadSanitizer run: ";

const CONTROL_VERDICT: &str = " and reported its race in ";

const AT_LISTING: [&str; 6] = [
    "a failed listing",
    "a cut build",
    "a cut build of cell_unit",
    "a cut listing",
    "an empty filter",
    "a listing without the control",
];

/// The stand-in Cargo runs the tests from the package directory, as Cargo does. A relative
/// `EVIDENCE` still collects the run's reports, and a linked one keeps its spelling. A path that
/// `TSAN_OPTIONS` cannot carry in `log_path` fails the step before the build. The plain and
/// relative rows are controls for the rejected names: each differs from a rejected row in
/// the evidence name alone and reaches both stand-ins.
#[test]
fn the_tsan_step_reads_reports_at_the_evidence_path_cargo_s_test_processes_write() {
    let lane = Lane::new();
    let relative = Tsan {
        relative: true,
        ..Tsan::default()
    };
    let ran = tsan_lane(&lane, &relative);
    assert_eq!(ran.step.code, Some(0), "relative: {}", ran.output());
    assert!(!ran.calls.is_empty() && !ran.executions.is_empty());

    let lane = Lane::new();
    let ran = tsan_lane(&lane, &Tsan::default());
    assert_eq!(ran.step.code, Some(0), "a plain name: {}", ran.output());
    assert!(!ran.calls.is_empty() && !ran.executions.is_empty());

    let lane = Lane::new();
    let options = Tsan {
        relative: true,
        run_report: true,
        ..Tsan::default()
    };
    let ran = tsan_lane(&lane, &options);
    assert_eq!(
        ran.step.code,
        Some(1),
        "relative with a run report: {}",
        ran.output()
    );
    let failure = ran.evidence("failure.txt");
    assert!(
        failure.contains("the sanitized run wrote reports report.4242"),
        "{failure}"
    );
    assert_eq!(ran.executions, "");

    let lane = Lane::new();
    let options = Tsan {
        linked: true,
        ..Tsan::default()
    };
    let ran = tsan_lane(&lane, &options);
    assert_eq!(ran.step.code, Some(0), "linked: {}", ran.output());
    let run = format!("log_path={} |", utf8(&ran.evidence.join("tsan-run/report")));
    assert!(ran.calls.contains(&run), "{}", ran.calls);
    let selected = format!(" --skip {TSAN_CONTROL} | ");
    let selection_call = ran
        .calls
        .lines()
        .find(|line| line.contains(&selected))
        .unwrap_or_else(|| panic!("linked: a call is the selection: {}", ran.calls));
    assert!(
        format!("{selection_call}\n").contains(&run),
        "linked: {selection_call}"
    );
    let control = format!(
        "log_path={}\n",
        utf8(&ran.evidence.join("tsan-control/report"))
    );
    assert!(ran.executions.contains(&control), "{}", ran.executions);

    for (name, evidence_name, relative) in [
        ("a space", "evi dence", false),
        ("a tab", "evi\tdence", false),
        ("a colon", "evi:dence", false),
        ("a percent sign", "evi%dence", false),
        (
            "a comma in a relative path's ancestor",
            "a,b/evidence",
            true,
        ),
    ] {
        let lane = Lane::new();
        let options = Tsan {
            evidence_name,
            relative,
            ..Tsan::default()
        };
        let ran = tsan_lane(&lane, &options);
        assert_eq!(ran.step.code, Some(1), "{name}: {}", ran.output());
        let failure = ran.evidence("failure.txt");
        assert!(failure.contains(UNCARRIED), "{name}: {failure}");
        assert_eq!(
            (ran.calls.as_str(), ran.executions.as_str()),
            ("", ""),
            "{name}"
        );
    }
}

#[test]
fn the_tsan_constants_name_the_gate_workload_and_its_miri_roles() {
    let lane = text_at(&top().join(SCRIPT));
    let constants = ["TSAN_CONTROL", "TSAN_POSITIVE", "TSAN_FRAME"].map(|name| {
        let pattern = Regex::new(&format!(r"(?m)^{name}=([^\s\x1c-\x1f]+)$"))
            .expect("the constant's pattern compiles");
        let value = pattern
            .captures(&lane)
            .unwrap_or_else(|| panic!("the lane script sets {name}"))[1]
            .to_owned();
        (name, value)
    });
    assert_eq!(
        (constants[0].1.as_str(), constants[1].1.as_str()),
        (TSAN_CONTROL, TSAN_POSITIVE)
    );
    let gate = text_at(&top().join("crates/kestrike/src/storage/gate.rs"));
    let word = Regex::new(r"[\pL\pN_]$").expect("the word pattern compiles");
    for (name, value) in &constants {
        assert!(
            value.starts_with("storage::gate::tests::"),
            "{name}: {value}"
        );
        let function = value.rsplit("::").next().expect("a split yields a part");
        let defined = Regex::new(&format!(r"\n    fn {}[<(]", regex::escape(function)))
            .expect("the function's pattern compiles");
        assert!(
            word.is_match(function) && defined.is_match(&gate),
            "{name}: gate.rs defines no fn {function}"
        );
    }
    let miri = member(committed(), "miri").expect("the inventory holds the Miri lane");
    let Some(Value::Array(controls)) = member(miri, "controls") else {
        panic!("the Miri lane holds its controls");
    };
    let tests: Vec<&str> = controls
        .iter()
        .map(|control| string(member(control, "test").expect("a control names its test")))
        .collect();
    assert!(tests.contains(&constants[0].1.as_str()), "{tests:?}");
    let roles = texts(Some(
        member(miri, "tests").expect("the Miri lane holds its tests"),
    ));
    assert!(roles.contains(&constants[1].1), "{roles:?}");
}

/// The step refuses each row's host or symbolizer before either stand-in is called, and leaves
/// `failure.txt` as the evidence directory's one entry. The control row has the same stale files,
/// `aarch64` and `Symbolizer::Usable`, and reaches both stand-ins.
#[test]
fn the_tsan_step_refuses_another_host_or_a_missing_symbolizer_before_building() {
    let mut records: Vec<(String, String)> = TSAN_RECORDS
        .iter()
        .map(|name| (format!("{name}.txt"), "old\n".to_owned()))
        .collect();
    records.extend(stale(&[
        ("tsan-run/report.1", "old\n"),
        ("tsan-control/report.1", "old\n"),
    ]));
    for (machine, symbolizer, message) in [
        (
            "x86_64",
            Symbolizer::Usable,
            "the ThreadSanitizer run needs a native AArch64 host, not x86_64",
        ),
        (
            "arm64",
            Symbolizer::Usable,
            "the ThreadSanitizer run needs a native AArch64 host, not arm64",
        ),
        (
            "aarch64",
            Symbolizer::Absent,
            "llvm-symbolizer is missing from PATH",
        ),
        (
            "aarch64",
            Symbolizer::Broken,
            "llvm-symbolizer --version failed",
        ),
    ] {
        let lane = Lane::new();
        let options = Tsan {
            machine,
            symbolizer,
            stale: records.clone(),
            ..Tsan::default()
        };
        let ran = tsan_lane(&lane, &options);
        assert_eq!(ran.step.code, Some(1), "{message}: {}", ran.step.stderr);
        let failure = ran.evidence("failure.txt");
        assert!(failure.contains(message), "{message}: {failure}");
        let calls = (ran.calls.as_str(), ran.executions.as_str());
        assert_eq!(calls, ("", ""), "{message}");
        let summary = ran.summary();
        assert!(summary.contains(NO_CREDIT), "{summary}");
        assert!(summary.contains(&format!("- red: {message}")), "{summary}");
        assert_eq!(listing_top(&ran.evidence), ["failure.txt"], "{message}");
    }

    let lane = Lane::new();
    let control = Tsan {
        stale: records,
        ..Tsan::default()
    };
    let ran = tsan_lane(&lane, &control);
    assert_eq!(ran.step.code, Some(0), "the control: {}", ran.output());
    assert!(!ran.calls.is_empty() && !ran.executions.is_empty());
}

/// A run whose library section holds `body` and whose `storage_unit` section passed its test.
fn clean(body: &str, exe: &str) -> String {
    library(body, exe) + &moved_passed()
}

fn library(body: &str, exe: &str) -> String {
    section(body, exe) + &trees_passed(&[])
}

fn section(body: &str, exe: &str) -> String {
    format!("     Running unittests src/lib.rs ({exe})\n\nrunning 3 tests\n{body}\n")
}

/// The clean row provides a baseline for the assertion that the control never ran: it differs from
/// the row of a failed listing in the listing's exit alone. A row named `<row> naming the stand-in`
/// gives the run of `<row>` the runnable stand-in executable, so its empty control log shows the
/// step refused that run before starting the control. A row named `<row> printing the stand-in`
/// makes the cut run name the runnable stand-in in its output before its deadline. In each row whose
/// name holds `storage_unit`, the library's section passes every check the step makes of it, so the
/// refusal rests on `storage_unit`'s section alone.
#[test]
fn the_tsan_step_fails_each_unclean_run_before_the_control() {
    let first = Lane::new();
    let ran = tsan_lane(&first, &Tsan::default());
    assert_eq!(ran.step.code, Some(0), "the clean row: {}", ran.output());
    assert!(!ran.executions.is_empty());
    assert!(ran.calls.contains(SELECTION), "{}", ran.calls);
    let summary = ran.summary();
    assert!(
        summary.contains(RUN_VERDICT) && summary.contains(CONTROL_VERDICT),
        "{summary}"
    );

    let absent = utf8(&first.path("absent")).to_owned();
    let (passed, list) = (tsan_passed(), tsan_list());
    let fed = |run: String| Tsan {
        run: Some(clean(&run, &absent)),
        ..Tsan::default()
    };
    let listed = |listing: String| Tsan {
        listing: Some(listing),
        ..Tsan::default()
    };
    let named = |run: String| Tsan {
        run: Some(clean(&run, "@EXE@")),
        ..Tsan::default()
    };
    let ignored = passed.replace(
        "index::bucket::tests::a_bucket_holds_its_chains ... ok",
        "index::bucket::tests::a_bucket_holds_its_chains ... ignored\ntest storage::index::bucket::tests::a_nested_bucket ... ok",
    );
    let failed =
        format!("{passed}test storage::x ... FAILED\n\ntest result: FAILED. 4 passed; 1 failed;");
    let zero = "test result: ok. 0 passed; 0 failed; 0 ignored;".to_owned();
    let no_positive = passed.replace(&format!("test {TSAN_POSITIVE} ... ok\n"), "") + TSAN_RESULT;
    let executed = format!("{passed}test {TSAN_CONTROL} ... ok\n{TSAN_RESULT}");
    let all_ignored = format!("{ignored}{TSAN_RESULT}");
    let unrun_second = clean(&format!("{passed}{TSAN_RESULT}"), "@EXE@")
        + "     Running unittests src/lib.rs (@EXE@)\n";
    let two = clean(&format!("{passed}{TSAN_RESULT}"), "@EXE@")
        + &library(&format!("{passed}{TSAN_RESULT}"), "@EXE@");
    let alone = library(&format!("{passed}{TSAN_RESULT}"), "@EXE@");
    let none_ran = format!(
        "{alone}{STORAGE_UNIT}\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 0.00s\n\n"
    );
    let all_skipped = format!(
        "{alone}{STORAGE_UNIT}\nrunning 1 test\ntest {TSAN_MOVED} ... ignored\n\ntest result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s\n\n"
    );
    let unrun = "reported no passing test result of storage_unit".to_owned();
    let whole = section(&format!("{passed}{TSAN_RESULT}"), "@EXE@");
    let no_cell = format!("{whole}{}", moved_passed());
    let tree_ignored = |at: usize| {
        format!(
            "{whole}{}{}",
            trees_passed(&[TSAN_TREES[at]]),
            moved_passed()
        )
    };
    let unpassed = |at: usize| {
        format!(
            "passed no test that starts with the filter {}",
            TSAN_FILTERS[at]
        )
    };
    let doc_tests = format!(
        "{all_skipped}   Doc-tests kestrike\n\nrunning 2 tests\ntest crates/kestrike/src/lib.rs - (line 12) ... ok\n\
         test crates/kestrike/src/lib.rs - (line 40) ... ok\n\n\
         test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.30s\n\n"
    );
    let twice = format!("{alone}{}{TSAN_MOVED_RESULT}\n", moved_passed());
    let uncut = format!(
        "{alone}{STORAGE_UNIT}\nrunning 1 test\ntest {TSAN_MOVED} ... ok\n\n{TSAN_MOVED_RESULT}"
    );
    let cut_result = format!(
        "{alone}{STORAGE_UNIT}\nrunning 1 test\ntest {TSAN_MOVED} ... ok\n\ntest result: ok. 1 passed; 0 fai"
    );
    let rows = [
        (
            "a failed listing",
            Tsan {
                list_exit: 101,
                ..Tsan::default()
            },
            "list failed".to_owned(),
        ),
        (
            "a cut build",
            Tsan {
                cut: Some(Cut::Build),
                ..Tsan::default()
            },
            "build failed".to_owned(),
        ),
        (
            "a cut build of cell_unit",
            Tsan {
                cut: Some(Cut::BuildCell),
                ..Tsan::default()
            },
            "build-cell failed".to_owned(),
        ),
        (
            "a cut listing",
            Tsan {
                cut: Some(Cut::List),
                ..Tsan::default()
            },
            "list failed".to_owned(),
        ),
        (
            "an empty filter",
            listed(list.replace("index::bucket", "storage::index::bucket")),
            "no listed test starts with the filter index::".to_owned(),
        ),
        (
            "a listing without the control",
            listed(list.replace(&format!("{TSAN_CONTROL}: test\n"), "")),
            "compiled without cfg(kestrike_tsan)".to_owned(),
        ),
        (
            "a report beside exit 0",
            Tsan {
                run_report: true,
                ..Tsan::default()
            },
            "the sanitized run wrote reports report.4242".to_owned(),
        ),
        (
            "a failed test",
            Tsan {
                run_exit: 101,
                ..fed(failed.clone())
            },
            "the sanitized run exited 101".to_owned(),
        ),
        (
            "a failed test naming the stand-in",
            Tsan {
                run_exit: 101,
                ..named(failed)
            },
            "the sanitized run exited 101".to_owned(),
        ),
        (
            "a cut run",
            Tsan {
                cut: Some(Cut::Run),
                ..Tsan::default()
            },
            "the sanitized run reached its".to_owned(),
        ),
        (
            "a cut run after a report",
            Tsan {
                cut: Some(Cut::Run),
                run_report: true,
                ..Tsan::default()
            },
            "deadline after writing reports report.4242; see run.txt and tsan-run/".to_owned(),
        ),
        (
            "a cut run printing the stand-in",
            Tsan {
                cut: Some(Cut::Run),
                early: true,
                ..Tsan::default()
            },
            "the sanitized run reached its".to_owned(),
        ),
        (
            "a cut run after a report printing the stand-in",
            Tsan {
                cut: Some(Cut::Run),
                run_report: true,
                early: true,
                ..Tsan::default()
            },
            "deadline after writing reports report.4242; see run.txt and tsan-run/".to_owned(),
        ),
        (
            "a 0 passed summary",
            fed(zero.clone()),
            "reported no passing test result".to_owned(),
        ),
        (
            "a 0 passed summary naming the stand-in",
            named(zero),
            "reported no passing test result".to_owned(),
        ),
        (
            "no positive gate line",
            fed(no_positive.clone()),
            format!("no passing line for {TSAN_POSITIVE}"),
        ),
        (
            "no positive gate line naming the stand-in",
            named(no_positive),
            format!("no passing line for {TSAN_POSITIVE}"),
        ),
        (
            "a run that executed the control",
            fed(executed.clone()),
            format!("the run executed {TSAN_CONTROL}"),
        ),
        (
            "a run that executed the control naming the stand-in",
            named(executed),
            format!("the run executed {TSAN_CONTROL}"),
        ),
        (
            "a filter whose tests were all ignored",
            fed(all_ignored.clone()),
            "passed no test that starts with the filter index::".to_owned(),
        ),
        (
            "a filter whose tests were all ignored naming the stand-in",
            named(all_ignored),
            "passed no test that starts with the filter index::".to_owned(),
        ),
        (
            "a run without storage_unit's section",
            Tsan {
                run: Some(alone),
                ..Tsan::default()
            },
            unrun.clone(),
        ),
        (
            "a run without cell_unit's section",
            Tsan {
                run: Some(no_cell),
                ..Tsan::default()
            },
            "reported no passing test result of cell_unit".to_owned(),
        ),
        (
            "a run that passed no test of the batch tree",
            Tsan {
                run: Some(tree_ignored(0)),
                ..Tsan::default()
            },
            unpassed(1),
        ),
        (
            "a run that passed no test of the cell tree",
            Tsan {
                run: Some(tree_ignored(1)),
                ..Tsan::default()
            },
            unpassed(2),
        ),
        (
            "a run that passed no test of the gated tree",
            Tsan {
                run: Some(tree_ignored(2)),
                ..Tsan::default()
            },
            unpassed(3),
        ),
        (
            "a storage_unit that ran no test",
            Tsan {
                run: Some(none_ran),
                ..Tsan::default()
            },
            unrun.clone(),
        ),
        (
            "a storage_unit whose tests were all ignored",
            Tsan {
                run: Some(all_skipped),
                ..Tsan::default()
            },
            unrun.clone(),
        ),
        (
            "a storage_unit that passed no test ahead of a passing doc-test section",
            Tsan {
                run: Some(doc_tests),
                ..Tsan::default()
            },
            unrun.clone(),
        ),
        (
            "a storage_unit section with a second result line",
            Tsan {
                run: Some(twice),
                ..Tsan::default()
            },
            "reported several test results in one section of storage_unit, and one is required"
                .to_owned(),
        ),
        (
            "a run that holds a NUL byte",
            Tsan {
                run: Some(format!("{}\0\n", uncut)),
                ..Tsan::default()
            },
            "the run holds a NUL byte".to_owned(),
        ),
        (
            "a storage_unit whose last result line has no line feed behind it",
            Tsan {
                run: Some(uncut.trim_end_matches('\n').to_owned()),
                ..Tsan::default()
            },
            unrun.clone(),
        ),
        (
            "a storage_unit whose result line is cut",
            Tsan {
                run: Some(cut_result),
                ..Tsan::default()
            },
            unrun,
        ),
        (
            "an executable that does not exist",
            fed(format!("{passed}{TSAN_RESULT}")),
            "names no one library-test executable".to_owned(),
        ),
        (
            "a second section of the library that reports no result",
            Tsan {
                run: Some(unrun_second),
                ..Tsan::default()
            },
            "reported no passing test result of kestrike".to_owned(),
        ),
        (
            "two executables",
            Tsan {
                run: Some(two),
                ..Tsan::default()
            },
            "names no one library-test executable".to_owned(),
        ),
    ];
    for (name, options, message) in rows {
        let lane = Lane::new();
        let ran = tsan_lane(&lane, &options);
        assert_eq!(ran.step.code, Some(1), "{name}: {}", ran.output());
        let failure = ran.evidence("failure.txt");
        assert!(failure.contains(&message), "{name}: {failure}");
        assert_eq!(
            ran.executions, "",
            "{name}: the control ran after a refused run"
        );
        let summary = ran.summary();
        assert!(summary.contains(NO_CREDIT), "{name}: {summary}");
        assert!(
            !summary.contains(RUN_VERDICT) && !summary.contains(CONTROL_VERDICT),
            "{name}: {summary}"
        );
        if AT_LISTING.contains(&name) {
            assert!(!ran.calls.contains(SELECTION), "{name}: {}", ran.calls);
        }
        if options.early {
            let exe = ran.run_dir.join("kestrike-0000000000000003");
            let running = format!("Running unittests src/lib.rs ({})\n", utf8(&exe));
            let run = ran.evidence("run.txt");
            assert!(run.contains(&running), "{name}: {run}");
        }
        if options.cut.is_some() {
            assert_eq!(ran.evidence("exit.txt"), "124\n", "{name}");
        }
    }
}

/// The control must exit nonzero inside its deadline and write one report file holding a data
/// race summarized in `storage/gate.rs` and a frame of the gate's contention workload; each row
/// breaks one of those conditions and fails the step.
#[test]
fn the_tsan_step_fails_each_control_without_its_race_report() {
    let rows = [
        (
            "a race report beside exit 0",
            Tsan {
                control_exit: 0,
                ..Tsan::default()
            },
            "0\tfound",
        ),
        (
            "a race report and a cut control",
            Tsan {
                cut: Some(Cut::Control),
                ..Tsan::default()
            },
            "124\tfound",
        ),
        (
            "no report",
            Tsan {
                report: None,
                control_exit: 101,
                ..Tsan::default()
            },
            "101\tabsent",
        ),
        (
            "a race summarized outside gate.rs",
            Tsan {
                report: Some(Report::OtherFrame),
                ..Tsan::default()
            },
            "66\tabsent",
        ),
        (
            "a gate.rs race outside the workload",
            Tsan {
                report: Some(Report::NoWorkload),
                ..Tsan::default()
            },
            "66\tabsent",
        ),
        (
            "the summary and the frame in two files",
            Tsan {
                report: Some(Report::Split),
                ..Tsan::default()
            },
            "66\tabsent",
        ),
        (
            "another report kind in the workload",
            Tsan {
                report: Some(Report::OtherKind),
                ..Tsan::default()
            },
            "66\tabsent",
        ),
        (
            "the race on stderr alone",
            Tsan {
                report_to: ReportTo::Stderr,
                ..Tsan::default()
            },
            "66\tabsent",
        ),
    ];
    for (name, options, record) in rows {
        let lane = Lane::new();
        let ran = tsan_lane(&lane, &options);
        assert_eq!(ran.step.code, Some(1), "{name}: {}", ran.output());
        assert_eq!(
            ran.evidence("controls.txt"),
            format!("{TSAN_CONTROL}\t{record}\n"),
            "{name}"
        );
        let (code, found) = record.split_once('\t').expect("a record holds a tab");
        let failure = ran.evidence("failure.txt");
        let exited = format!("exited {code} with its report {found}");
        assert!(failure.contains(&exited), "{name}: {failure}");
        let summary = ran.summary();
        assert!(summary.contains(NO_CREDIT), "{name}: {summary}");
        assert!(!summary.contains(CONTROL_VERDICT), "{name}: {summary}");
        if matches!(options.report_to, ReportTo::File) {
            let texts = options.report.map_or_else(Vec::new, Report::texts);
            for (index, text) in texts.iter().enumerate() {
                let report = format!("tsan-control/report.{}", 4243 + index);
                assert_eq!(&ran.evidence(&report), text, "{name}: {report}");
            }
        }
        if matches!(options.report_to, ReportTo::Stderr) {
            let race = Report::Race.texts().concat();
            let control = ran.evidence("control.txt");
            assert!(control.contains(&race), "{name}: {control}");
        }
        let replayed = Text::from(ran.evidence("replay.txt")).splitlines();
        let last = replayed.last().expect("the replay holds a line");
        let control = words(last);
        let exe = ran.run_dir.join("kestrike-0000000000000003");
        assert_eq!(
            control[2..],
            [utf8(&exe), "--exact", TSAN_CONTROL],
            "{name}"
        );
        let options = "TSAN_OPTIONS=halt_on_error=1 ";
        assert!(control[1].starts_with(options), "{name}: {control:?}");
        if code == "124" {
            assert_eq!(ran.evidence("exit.txt"), "124\n", "{name}");
        }
    }
}

/// The control writes its race report and exits 125, the code `deadline` returns for a command
/// whose exit it could not read. The step fails with the unread exit named, leaves 125 in
/// `exit.txt` and writes no control verdict.
#[test]
fn the_tsan_step_refuses_a_control_whose_exit_reads_as_the_deadline_s_unread_exit() {
    let lane = Lane::new();
    let options = Tsan {
        control_exit: 125,
        ..Tsan::default()
    };
    let ran = tsan_lane(&lane, &options);
    assert_eq!(ran.step.code, Some(1), "{}", ran.output());
    assert_eq!(
        ran.evidence("controls.txt"),
        format!("{TSAN_CONTROL}\t125\tfound\n")
    );
    let failure = ran.evidence("failure.txt");
    let unread = format!(
        "the exit of the ThreadSanitizer control {TSAN_CONTROL} was not read (125) with its report found"
    );
    assert!(failure.contains(&unread), "{failure}");
    assert_eq!(ran.evidence("exit.txt"), "125\n");
    let summary = ran.summary();
    assert!(summary.contains(NO_CREDIT), "{summary}");
    assert!(!summary.contains(CONTROL_VERDICT), "{summary}");
}

/// The control writes its race report and exits 129, 130, 137 or 143, the codes of SIGHUP,
/// SIGINT, SIGKILL and SIGTERM. The step fails, records the code in `exit.txt` and writes no control verdict.
#[test]
fn the_tsan_step_refuses_a_control_whose_exit_reads_as_a_stop_by_a_signal() {
    for code in [129, 130, 137, 143] {
        let lane = Lane::new();
        let options = Tsan {
            control_exit: code,
            ..Tsan::default()
        };
        let ran = tsan_lane(&lane, &options);
        assert_eq!(ran.step.code, Some(1), "{code}: {}", ran.output());
        assert_eq!(
            ran.evidence("controls.txt"),
            format!("{TSAN_CONTROL}\t{code}\tfound\n")
        );
        let failure = ran.evidence("failure.txt");
        let stopped = format!(
            "the ThreadSanitizer control {TSAN_CONTROL} ended with {code}, a stop by SIGHUP \
             (129), SIGINT (130), SIGKILL (137) or SIGTERM (143), with its report found; a \
             control passes on its own nonzero exit alone"
        );
        assert!(failure.contains(&stopped), "{code}: {failure}");
        assert_eq!(ran.evidence("exit.txt"), format!("{code}\n"));
        let summary = ran.summary();
        assert!(summary.contains(NO_CREDIT), "{code}: {summary}");
        assert!(!summary.contains(CONTROL_VERDICT), "{code}: {summary}");
    }
}
