//! The cases of `worked` over the real host: the admission of the measure it is handed, and the end of a run at
//! its first condition. Each case runs alone in a process of its own, and no `Call` that a case hands to
//! `worked` names a path that opens: each of its paths lies below a regular file of the case's scratch directory.

use std::fs::{self, File};
use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use super::super::super::share::{Load, Metric};
use super::super::super::start::Owner;
use super::super::admitted::{Admitted, Swept};
use super::super::call::Call;
use super::worked;
use crate::measure::workload::Workload;
use crate::paths::tests::Scratch;

const SPAN: u64 = 64 << 30;

/// The opening of the one line `kestrike-measure` prints on standard error where it enters nothing.
const OPENING: &str = "kestrike-measure: give one subcommand of ";

/// That line whole, as the program prints it: the opening, the cell's twelve subcommands and, behind them, the
/// two readers' words. The cases state the line and read no source for it.
const LINE: &str = "kestrike-measure: give one subcommand of measure, merge, owner, start, stop, fill, check, \
                    kinds-measure, kinds-owner, kinds-start, kinds-stop, kinds-prepare, siblings, siblings-acts";

/// The end of [`LINE`] that the cell's own line lacks: the two readers' words.
const READERS: &str = ", siblings, siblings-acts";

/// The status `kestrike-measure` ends its line with.
const LISTED: &str = "2";

/// The name in the stand-in's directory under which it writes the words of a start that is no `--help` alone.
const OTHER: &str = "other-words";

/// How long the process that runs one case alone may take, its start included. The admission's own ten seconds
/// hold the measure's `--help`; this limit holds what stands around them, so a stall ahead of the first answer
/// fails the case.
const OUTER: Duration = Duration::from_secs(120);

/// The processors of a call that ends ahead of its first condition, where nothing reads them.
const UNREAD_CPUS: &str = "0-1";

/// The text of a stand-in for the measure. Started with `--help` as its one argument it runs `ahead`, lines of
/// shell, writes `line` on standard error and exits `status`. It answers no other start: it writes the words
/// of one into [`OTHER`] beside itself and exits 64.
fn answers(ahead: &str, line: &str, status: &str) -> String {
    format!(
        "#!/bin/sh\nif [ \"$#\" != 1 ] || [ \"$1\" != --help ]; then\n    echo \"$*\" >> \"${{0%/*}}/{OTHER}\"\n    \
         exit 64\nfi\n{ahead}echo '{line}' >&2\nexit {status}\n"
    )
}

/// Standard error of this process, turned onto a file. The drop turns the descriptor back onto the stream it
/// named ahead of the turn, where the run between the two unwinds as well.
struct Turned(OwnedFd);

impl Turned {
    fn onto(file: &File) -> Self {
        let own = io::stderr().as_fd().try_clone_to_owned();
        let own = own.expect("a second descriptor of standard error");
        assert_eq!(
            placed(file),
            libc::STDERR_FILENO,
            "standard error is turned"
        );
        Self(own)
    }
}

impl Drop for Turned {
    /// A turn back that fails panics, except on an unwind, where a second panic would end the process.
    fn drop(&mut self) {
        let back = placed(&self.0);
        if !std::thread::panicking() {
            assert_eq!(back, libc::STDERR_FILENO, "standard error is turned back");
        }
    }
}

/// What `dup2` answers for `to` placed at the number of standard error.
fn placed(to: &dyn AsRawFd) -> libc::c_int {
    // SAFETY: `dup2` takes two descriptors that this process holds open and touches no memory.
    unsafe { libc::dup2(to.as_raw_fd(), libc::STDERR_FILENO) }
}

/// What `run` returns and what this process wrote on its standard error while `run` ran: the descriptor stands
/// on the file `into` for that time, and [`Turned`] turns it back. The case runs alone in its process, so no
/// other thread writes there.
fn heard<T>(into: &Path, run: impl FnOnce() -> T) -> (T, String) {
    let file = File::create(into).expect("a file for standard error");
    let turned = Turned::onto(&file);
    let ended = run();
    drop(turned);
    let said = fs::read_to_string(into).expect("what the run wrote on standard error");
    (ended, said)
}

/// A processor that `measure-raw condition` admits for `--cpus`, as `--raw-cpus` takes it. The condition reads
/// its processors ahead of its drives and admits one that this process may run on, that is online, and whose
/// number lies below the count of processors online and below 1024, the most that fio takes.
///
/// # Panics
///
/// `admitted_cpu` panics where the host has no such processor, and the message names the two lists it read.
fn admitted_cpu() -> String {
    let read = |path: &str| {
        let text = fs::read_to_string(path);
        text.unwrap_or_else(|error| panic!("{path}: {error}"))
    };
    let listed = |list: &str| crate::tools::measure_raw::processors(list.trim());
    let status = read("/proc/self/status");
    let mut lines = status.lines();
    let allowed = lines.find_map(|line| line.strip_prefix("Cpus_allowed_list:"));
    let allowed = allowed.and_then(listed);
    let allowed = allowed.expect("the processors the process may run on");
    let online = listed(&read("/sys/devices/system/cpu/online")).expect("the processors online");
    let most = online.len().min(1024);
    let below = |cpu: &u32| usize::try_from(*cpu).is_ok_and(|cpu| cpu < most);
    let admitted = allowed
        .iter()
        .find(|cpu| online.contains(cpu) && below(cpu));
    let Some(cpu) = admitted else {
        panic!(
            "premise: the host has no processor that `measure-raw condition` admits: the process may run on \
             {allowed:?}, {online:?} are online, and the condition takes a number below {most}"
        )
    };
    cpu.to_string()
}

/// One run of `worked` over the real host.
struct Ended {
    /// What `worked` returned.
    run: Result<Result<u8, String>, String>,
    /// What the process wrote on its standard error meanwhile, where `measure-raw condition` names its refusal.
    said: String,
    /// The drive that the call named.
    drive: String,
}

/// `worked` over the real host, for a measure of the text `image` and a call whose `--raw-cpus` is `raw_cpus`.
/// The first condition of a run discards the
/// drive that its call names whole and fills it, so the call names no path that can be opened: the drive, the
/// `fio` and each other path of the call lie below `no-directory`, a regular file of the case's scratch
/// directory, and an open below a regular file fails on every host.
///
/// # Panics
///
/// `ended` panics where the stand-in of [`answers`] was started with other words than `--help` alone.
fn ended(image: String, raw_cpus: &str) -> Ended {
    let scratch = Scratch::new("measure-host-run-measure");
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sizes = fs::read(top.join("verification/measurement/targets/workload-nvme.json"));
    let sizes = sizes.expect("the sealed workload");
    let file = scratch.0.join("no-directory");
    fs::write(&file, "").expect("a regular file");
    let below = |name: &str| file.join(name);
    let text = |name: &str| below(name).to_str().expect("a path in UTF-8").to_owned();
    let drive = Owner {
        device: text("drive"),
        serial: "A".to_owned(),
        cpus: vec![0, 1],
    };
    let call = Call {
        drives: vec![drive],
        ceilings: vec![below("ceiling")],
        kind: "nvme".to_owned(),
        metric: Metric::Hit,
        load: Load::Half,
        pairs: 2,
        burst_s: 20,
        raw_cpus: raw_cpus.to_owned(),
        fio: text("fio"),
        measure: below("measure"),
        commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
        wc_manifest: below("wc-manifest"),
        shape: below("shape"),
        dir: below("dir"),
    };
    let swept = Swept {
        bytes: b"{}".to_vec(),
        per_s: 6_825_550_000.0,
        in_flight: 64,
        shape: (32, 2),
        queues: vec![(0, 0), (1, 1)],
        ahead_s: 50,
        span: SPAN,
        drive_bytes: SPAN + 4096,
        boot: "b".to_owned(),
        condition: "fresh".to_owned(),
    };
    let dir = scratch.0.join("run");
    let admitted = Admitted {
        dir: dir.clone(),
        kind: Workload::read(&sizes).expect("a workload"),
        sizes,
        image: image.into_bytes(),
        swept: vec![swept],
        least: 0,
        pointed: false,
        pages: 9,
        read_ops: 64,
        environ: Vec::new(),
    };
    let (run, said) = heard(&scratch.0.join("standard-error"), || {
        worked(&call, admitted, &top)
    });
    let other = fs::read_to_string(dir.join(OTHER)).map_err(|error| error.kind());
    assert_eq!(
        other,
        Err(io::ErrorKind::NotFound),
        "the measure was started with other words than --help alone"
    );
    let drive = text("drive");
    Ended { run, said, drive }
}

/// The run of `ended` went past the admission of its measure and ended at its first condition, where the drive
/// of its call does not open: `measure-raw condition` names the drive and the regular file above it on
/// standard error and exits 1, and `worked` gives that status. A condition that opened its drive says
/// another line, so a run that got past the open fails here.
fn ended_where_the_drive_does_not_open(ended: Ended, row: &str) {
    let refused = ended.run.expect(row).expect_err("no drive opens");
    assert_eq!(
        refused, "the condition condition ended with status 1",
        "{row}"
    );
    let drive = ended.drive;
    let why =
        format!("measure-raw condition: {drive:?} does not open: Not a directory (os error 20)\n");
    assert_eq!(ended.said, why, "{row}");
}

/// Whether this process is the child that runs the case `name` alone. A process that is not starts that child
/// from this executable with the words of `restart::words`, libtest's capture of the case's output and a start
/// of its own, under `restart::bounded`
/// with [`OUTER`], and holds it to one passed case and to the start's token. `worked` sets the
/// process's signal handlers and [`heard`] turns its standard error, so each case runs in a process that
/// `restart::started_alone` admitted: one that claimed the start made for it and runs that case alone.
///
/// # Panics
///
/// `alone` panics in the starting process unless the child ends within [`OUTER`], succeeds, passes its one case
/// and takes the start's token.
fn alone(name: &str) -> bool {
    const START: &str = "KESTRIKE_MEASURE_HOST_RUN_CASE";
    let test = crate::restart::case_id(module_path!(), name);
    if crate::restart::started_alone(START, &test).is_some() {
        return true;
    }
    let mut run = Command::new(std::env::current_exe().expect("the test executable"));
    run.args(crate::restart::words(&test));
    run.env_remove("RUST_TEST_NOCAPTURE");
    let start = crate::restart::Start::of(&mut run, START);
    let run = crate::restart::bounded(run, OUTER);
    let printed = crate::restart::decoded(&run.stdout);
    let report = crate::restart::reported(&test, &printed, &crate::restart::decoded(&run.stderr));
    assert!(run.status.success(), "the child's case passes:\n{report}");
    let one = printed.contains("test result: ok. 1 passed; 0 failed;");
    assert!(one, "the child ran its one case:\n{report}");
    start.expect_taken();
    false
}

/// [`heard`] turns standard error back where its run unwinds. The run panics with the file that the descriptor
/// names meanwhile, which is the file of the turn, and behind the unwind the descriptor names the file it
/// named ahead of the turn. A turn that comes back on a returning run alone leaves the descriptor on the file
/// of the turn.
#[test]
fn standard_error_is_turned_back_where_the_run_between_the_turns_unwinds() {
    const NAME: &str = "standard_error_is_turned_back_where_the_run_between_the_turns_unwinds";
    if !alone(NAME) {
        return;
    }
    let scratch = Scratch::new("measure-host-run-turned");
    let into = scratch.0.join("standard-error");
    let named = || fs::read_link("/proc/self/fd/2").expect("the file of standard error");
    let ahead = named();
    let unwound = std::panic::catch_unwind(|| heard(&into, || std::panic::panic_any(named())));
    let meanwhile = unwound.map(|_| ()).expect_err("the run unwinds");
    assert_eq!(meanwhile.downcast_ref(), Some(&into), "the turn");
    assert_eq!(named(), ahead, "behind the unwind");
}

/// The admission starts the measure with `--help` alone and lets the run go on where the measure ends within
/// ten seconds, at the status of the program's line, with a line on standard error that has the program's
/// opening and names `measure` and `kinds-measure`. Each other answer is refused ahead of the first condition,
/// so no condition says a line: the cell's own line and the program's at status 0, the cell's line at status
/// 1, the cell's line on standard output, another program's line, the two words behind another opening, each
/// of the two lines where it comes late, and the opening with `measure` alone and with `kinds-measure` alone.
#[test]
fn a_measure_that_does_not_list_its_subcommands_is_refused_ahead_of_the_first_condition() {
    const NAME: &str =
        "a_measure_that_does_not_list_its_subcommands_is_refused_ahead_of_the_first_condition";
    if !alone(NAME) {
        return;
    }
    let cell = LINE.strip_suffix(READERS).expect("the readers' words");
    let late = "head -c 70000 /dev/zero >&2\nsleep 15\n";
    for (image, why) in [
        (answers("", cell, "0"), "exit status: 0"),
        (answers("", LINE, "0"), "exit status: 0"),
        (answers("", cell, "1"), "exit status: 1"),
        (
            answers("", cell, LISTED).replace(" >&2", ""),
            "exit status: 2 and \"\"",
        ),
        (answers("", "another program", LISTED), "another program"),
        (
            answers("", "another program of measure, kinds-measure", LISTED),
            "another program of measure, kinds-measure",
        ),
        (answers(late, cell, LISTED), "--help ran past 10 s"),
        (answers(late, LINE, LISTED), "--help ran past 10 s"),
        (
            answers("", &format!("{OPENING}measure"), LISTED),
            "subcommand of measure\\n\"",
        ),
        (
            answers("", &format!("{OPENING}kinds-measure"), LISTED),
            "subcommand of kinds-measure\\n\"",
        ),
    ] {
        let ended = ended(image, UNREAD_CPUS);
        let refused = ended.run.expect_err(why);
        assert!(refused.contains(why), "{why}: {refused}");
        assert_eq!(ended.said, "", "{why}: no condition ran");
    }
}

/// The admission asks the line for the program's opening and for the words `measure` and `kinds-measure`, and
/// for no other word. So the run goes past a measure that answers the line the program prints, past one that
/// answers the cell's own line, which names neither reader's word, and past one whose line names the two words
/// alone. Each run ends at its first condition, where the drive does not open. The condition reads the call's
/// processors ahead of its drive, so these rows name one that it admits, [`admitted_cpu`], and fail by that
/// premise on a host that has none.
#[test]
fn a_measure_whose_line_names_measure_and_kinds_measure_passes_the_admission_of_the_measure() {
    const NAME: &str =
        "a_measure_whose_line_names_measure_and_kinds_measure_passes_the_admission_of_the_measure";
    if !alone(NAME) {
        return;
    }
    let cell = LINE.strip_suffix(READERS).expect("the readers' words");
    let two = format!("{OPENING}measure, kinds-measure");
    let cpu = admitted_cpu();
    for (line, row) in [
        (LINE, "the line the program prints"),
        (cell, "the cell's own line"),
        (two.as_str(), "the two words alone"),
    ] {
        ended_where_the_drive_does_not_open(ended(answers("", line, LISTED), &cpu), row);
    }
}
