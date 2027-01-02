//! The driver's parts that run without a device: the gate, the judge runs' inputs, the capture samples' publication and the run's end from both arms, over the simulated rig and a stand-in for the tools.

use std::cell::Cell;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::super::cell::binding::{
    BOOT, Binder, Check, Host, INSTANCE, Manifest, OwnerLock, Record, Recorded, Resolved, Unbound,
};
use super::super::cell::inputs::{CLASSES, Inputs, Workload};
use super::super::cell::measure::{
    Admitted, Device, Kind, Left, Reads, Standing, Steps, Untenured, admit, approved, clock_us,
    sealing_inputs,
};
use super::super::cell::ops::{Op, Outcome};
use super::super::cell::owner::{Cpus, Opened, cpus_of};
use super::super::cell::phases::{Plan, Ran, five_phases};
use super::super::cell::record::{Binding, Ended, Provenance, Released};
use super::super::cell::samples::{FILE_LIMIT, Samples};
use super::super::cell::sim::Sim;
use super::super::cell::tape::Tape;
use super::super::cell::timed::Sample;
use super::super::cell::tools::{Pinned, Tools, sha256_of};
use super::admission::Io2;
use super::cell_form::planned_in_flight;
use super::measure::{
    Admission, AdmittedDir, Arms, CAPTURE_SAMPLES, CPU_GRAIN_US, End, HELD_BY_A_RUN,
    IDENTITY_ELSEWHERE, Judging, Metered, TARGETS_BYTES, Unsynced, admitted_held, class_admitted,
    colliding_input, counted, entered, finished_sealed, gate, identified, phased, probing,
    published_as, published_capture, published_sealed, relayed, reread, resealed, resealed_by,
    reserved, reserved_input, retired_earlier, saturated, sealed, serial_named, shed_capture,
    stale, standing_of, stepped, targets_read,
};
use super::relay::{CAPTURED, Driven, Owed, Phased, SUFFIX, Saturated, Windowed, amended, copies};
use super::tenure::{Captured, Counted, identity};
use super::tenure_tests::{
    Dir, Entry, FIRST_US, Restored, STEP_US, TAPE, clocked, entries, hooked, plan, played,
};
use crate::storage::CpuSet;
use crate::storage::owner_fixture::TestPlatform;

const TARGETS: &str = r#"{"kind": "made", "targets": [
 {"id": "made.hit-latency-p50", "value": 0.3},
 {"id": "made.hit-latency-p99", "value": 1.2},
 {"id": "made.hit-throughput", "value": 9},
 {"id": "made.fill-latency-p99", "value": 4.5},
 {"id": "made.fill-throughput", "value": 7},
 {"id": "made.hit-latency-p50-capture", "value": 0.4},
 {"id": "made.hit-latency-p99-capture", "value": 1.3},
 {"id": "made.hit-throughput-capture", "value": 8}
]}"#;

const NONE_LINES: [&str; 2] = [
    r#"MEASURE {"target": "made.hit-throughput", "value": 9437184, "low": 0, "high": 20971520}"#,
    r#"MEASURE {"target": "made.origin-load", "value": 1, "low": 1, "high": 1}"#,
];

pub(super) const CAPTURE_LINES: [&str; 6] = [
    r#"MEASURE {"target": "made.hit-latency-p50", "value": 0.347, "low": 0.340, "high": 0.351}"#,
    r#"MEASURE {"target": "made.hit-latency-p90", "value": 0.420, "low": 0.410, "high": 0.430}"#,
    r#"MEASURE {"target": "made.hit-latency-p99", "value": 1.250, "low": 1.100, "high": 1.400}"#,
    r#"MEASURE {"target": "made.hit-latency-large-p99", "value": 2.500, "low": 2.500, "high": 2.500}"#,
    r#"MEASURE {"target": "made.hit-throughput", "value": 8388608, "low": 0, "high": 9437184}"#,
    r#"MEASURE {"target": "made.first-recovered-hit", "value": 3.000000, "low": 3.000000, "high": 3.000000}"#,
];

fn unset(_: &str) -> Option<std::ffi::OsString> {
    None
}

/// The premise of each case that goes through `aliased_input` or `probing`. Those read the listing of the cell's device directory on the host that runs the case, and where that directory stands and cannot be listed they refuse by the state's variable, whatever the case put in its own directories. So where the directory stands and this case's user cannot list it, as the driver lists it, through one descriptor opened with no link followed, the case fails here, with the directory's name and the kind of the listing's error. A directory that does not stand has no entry to compare and holds the premise.
fn device_dir_listed() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let dir = super::super::cell::device::DEVICE_DIR;
    let absent = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(dir);
    let listed = opened.and_then(|held| {
        let through = Path::new("/proc/thread-self/fd").join(held.as_raw_fd().to_string());
        for entry in std::fs::read_dir(through)? {
            let read = entry?.metadata();
            if read.as_ref().is_err_and(|error| !absent(error)) {
                return read.map(drop);
            }
        }
        Ok(())
    });
    let unlisted = listed.err().filter(|error| !absent(error));
    assert_eq!(
        unlisted.map(|error| error.kind()),
        None,
        "premise: the cell's device directory {dir} stands on this host and this case's user cannot list it"
    );
}

/// The five ids the arm "none" of a run of the kind `made` owes, in the order of that arm's measures, which is the order of their rows in [`TARGETS`].
pub(super) const OWED_NONE: [&str; 5] = [
    "made.hit-latency-p50",
    "made.hit-latency-p99",
    "made.hit-throughput",
    "made.fill-latency-p99",
    "made.fill-throughput",
];

/// The three ids the capture arm of a run of the kind `made` owes, which are the ids its lines are relayed under.
pub(super) const OWED_CAPTURE: [&str; 3] = [
    "made.hit-latency-p50-capture",
    "made.hit-latency-p99-capture",
    "made.hit-throughput-capture",
];

/// One arm's member of a record's `arms`: printed where `withheld` is `None`, with the ids it relayed and the ids it owes, null where `owed` is `None`.
pub(super) fn arm_stated(withheld: Option<&str>, targets: &[&str], owed: Option<&[&str]>) -> Value {
    json!({"printed": withheld.is_none(), "withheld": withheld, "targets": targets, "owed": owed})
}

/// The inputs of a case, read by the cell's reader from the words a run is given. This module is laid over the start commit's cell, whose `Inputs` holds fewer members than a later one: the reader names no member, so a member that a later cell adds changes no line here.
pub(super) fn inputs(state: &Path, targets: bool) -> Inputs {
    inputs_admitting(state, targets, None)
}

/// [`inputs`] of a run whose caller admitted the volume by `serial`, or named no serial.
pub(super) fn inputs_admitting(state: &Path, targets: bool, serial: Option<&str>) -> Inputs {
    let under = |name: &str| state.join(name).into_os_string();
    let class = if targets { "candidate" } else { "baseline" };
    let words = [
        ("RUN", Some("made-run-1".into())),
        ("CYCLE", Some("1".into())),
        ("DEVICE", Some("/dev/nvme1n1".into())),
        ("BYTES", Some((1u64 << 30).to_string().into())),
        ("STATE", Some(state.into())),
        ("LIMIT_S", Some("600".into())),
        ("WC_MANIFEST", Some(under("wc-manifest"))),
        ("WORKLOAD", Some(under("workload.json"))),
        ("SEED", Some("6".into())),
        ("COMMIT", Some("0".repeat(40).into())),
        ("TOOLS", Some("/bin/sh".into())),
        ("TOP", Some(under("top"))),
        ("CLASS", Some(class.into())),
        ("TARGETS", targets.then(|| under("targets.json"))),
        ("ADMITTED_SERIAL", serial.map(Into::into)),
    ];
    let read = Inputs::read(&|name: &str| -> Option<std::ffi::OsString> {
        let short = name.strip_prefix("KESTRIKE_CELL_")?;
        let (_, word) = words.iter().find(|(word, _)| *word == short)?;
        word.clone()
    });
    read.unwrap_or_else(|refused| {
        panic!("premise: the cell's reader takes the case's words: {refused}")
    })
}

pub(super) fn quoted(path: &Path) -> String {
    format!("'{}'", path.to_str().unwrap().replace('\'', r"'\''"))
}

/// Copying `/bin/sh` gives the runner an executable it owns for [`Tools::pinned`]'s ownership check.
pub(super) fn shell_in(dir: &Path) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let shell = dir.join("sh");
    std::fs::copy("/bin/sh", &shell).unwrap();
    std::fs::set_permissions(&shell, std::fs::Permissions::from_mode(0o755)).unwrap();
    shell
}

/// `shell_pinned` returns `Ok` with a pinned scratch-directory copy of `/bin/sh` on success and panics on failure.
///
/// # Panics
///
/// `shell_pinned` panics if [`shell_in`] cannot copy `/bin/sh` or set the copy's mode, or if [`Tools::pinned`]
/// refuses the copy.
pub(super) fn shell_pinned() -> Result<Tools, String> {
    let dir = Dir::new();
    let pinned = Tools::pinned(&shell_in(dir.path()));
    Ok(pinned
        .unwrap_or_else(|refused| panic!("premise: the case's own shell is pinned: {refused:?}")))
}

/// The stand-in at `inputs.top` appends one line of arguments per run to `words`, the supplied targets file to `seen`, and the supplied samples digest to `judged`. Each run appends the digest at the capture samples path to `stood`, or `absent` if the path is missing. If the supplied digest matches the capture samples digest at setup or at judgment, the stand-in prints `capture` and exits with `status`. Otherwise, the stand-in prints the `none` arm's lines.
pub(super) fn stand_in(inputs: &Inputs, capture: &[&str], status: i32) {
    let state = &inputs.state;
    let named = |name: &str| quoted(&state.join(name));
    let (words, seen, judged) = (named("words"), named("seen"), named("judged"));
    let lines =
        |lines: &[&str]| -> String { lines.iter().map(|line| format!("{line}\n")).collect() };
    std::fs::write(state.join("none.out"), lines(&NONE_LINES)).unwrap();
    std::fs::write(state.join("capture.out"), lines(capture)).unwrap();
    let (none, captured) = (named("none.out"), named("capture.out"));
    let (stood, capture_file) = (named("stood"), named(CAPTURE_SAMPLES));
    let published = std::fs::read(state.join(CAPTURE_SAMPLES));
    let digest = published.map_or("unpublished".to_owned(), |bytes| sha256_of(&bytes));
    let script = format!(
        "#!/bin/sh\necho \"$*\" >> {words}\nsamples=; targets=\n\
         while [ $# -gt 1 ]; do\n  case \"$1\" in --samples) samples=\"$2\";; --targets) targets=\"$2\";; esac\n  shift\ndone\n\
         if [ -n \"$targets\" ]; then cat \"$targets\" >> {seen}; echo >> {seen}; fi\n\
         digest=$(sha256sum < \"$samples\" | cut -d' ' -f1)\necho \"$digest\" >> {judged}\n\
         stood=absent\nif [ -f {capture_file} ]; then stood=$(sha256sum < {capture_file} | cut -d' ' -f1); fi\necho \"$stood\" >> {stood}\n\
         case \"$digest\" in\n  {digest}|\"$stood\") cat {captured}; exit {status};;\n  *) cat {none};;\nesac\n"
    );
    std::fs::write(&inputs.top, script).unwrap();
}

fn provenance() -> Provenance {
    Provenance {
        executable_sha256: Some("e".repeat(64)),
        tools_sha256: Some("f".repeat(64)),
        workload_sha256: Tape::parse(TAPE).unwrap().header().workload_sha256.clone(),
        wc_manifest_sha256: Some("c".repeat(64)),
        samples_sha256: None,
        targets_sha256: Some("b".repeat(64)),
        load_start: Some("0.10 0.20 0.30".to_owned()),
        load_end: Some("0.40 0.50 0.60".to_owned()),
        limit_reached: false,
        teardown: None,
        unstopped: false,
        io: None,
        shape: None,
        cpus: cpus_of(Ok(CpuSet::from_cpus(&[0, 1, 2]).unwrap()), Ok(5)).unwrap(),
        install_run: 1 << 20,
        generator: json!({
            "pattern_bytes": 1 << 26, "pattern_us": 100_000, "hit_bytes": 4096,
            "compared_bytes": 4160, "span_us": 1_000_000, "share_ppm": 6,
        }),
        hugepages: None,
    }
}

/// The five phases over `sim` in `dir` on a clock that gains [`STEP_US`] at each reading behind `now`, whole and uncut.
fn five_over(sim: &mut Sim<'_>, dir: &Path, now: &Cell<u64>) -> Ran {
    let (plan, tape) = (plan(), Tape::parse(TAPE).unwrap());
    let ran = five_phases(sim, dir, &plan, &tape, || {
        now.set(now.get() + STEP_US);
        Some(now.get())
    });
    assert!(ran.cut.is_none() && ran.samples.whole(), "{:?}", ran.cut);
    ran
}

/// The arm "none": the five phases over a simulated rig of its own in `dir`.
fn five(dir: &Dir) -> Ran {
    let plan = plan();
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    five_over(&mut sim, dir.path(), &Cell::new(FIRST_US))
}

/// A run's two arms over the simulated rig, with both samples files published in `state` under one owner lock as a run publishes them: each with a sealed copy of its bytes, which its judge reads.
pub(super) struct Run {
    pub(super) state: Dir,
    pub(super) none: Ran,
    pub(super) capture: Captured,
    sealing: OwnerLock,
    /// The sealed copies of the arm "none"'s samples and of the capture samples.
    copies: (Option<Pinned>, std::cell::OnceCell<Option<Pinned>>),
    tools: Result<Tools, String>,
    /// Whether the run's end states the arm "none"'s closed spans, counted from its samples, as a run's driver hands them over: set for a run made with samples of its own ([`Run::sampled`]).
    spanned: bool,
}

impl Run {
    /// `abandon_us` abandons the capture tenure's pass at that reading.
    pub(super) fn new(abandon_us: Option<u64>) -> Self {
        Self::made(abandon_us, None)
    }

    /// [`new`](Self::new) with `samples` as the arm "none"'s samples in the place of the simulated rig's. The run publishes and seals that text, and its end states under `spans` and `saturation` what `phased` and `saturated` count from it, as the driver of a run hands them to its end.
    pub(super) fn sampled(abandon_us: Option<u64>, samples: Samples) -> Self {
        Self::made(abandon_us, Some(samples))
    }

    fn made(abandon_us: Option<u64>, samples: Option<Samples>) -> Self {
        let (state, device) = (Dir::new(), Dir::new());
        let hook = |storage: &crate::storage::Storage<TestPlatform>| {
            super::cell_form::membership(storage).unwrap().abandon();
        };
        let (capture, _) = match abandon_us {
            Some(at_us) => hooked(&plan(), &device, at_us, hook),
            None => played(&plan(), &device),
        };
        let mut none = five(&device);
        let spanned = samples.is_some();
        if let Some(samples) = samples {
            none.samples = samples;
        }
        let sealing =
            OwnerLock::acquire(state.path()).expect("the owner lock of the state directory");
        let samples = super::super::cell::record::SAMPLES;
        let stored = published_sealed(Some(&sealing), samples, none.samples.text(), &Pinned::of);
        Self {
            state,
            none,
            capture,
            sealing,
            copies: (stored, std::cell::OnceCell::new()),
            tools: shell_pinned(),
            spanned,
        }
    }

    /// The run's end over `inputs`, with the capture arm where `capture` is set.
    pub(super) fn ended(&self, inputs: &Inputs, ran: Result<&Ran, String>, capture: bool) -> Ended {
        self.ended_shaped(inputs, ran, capture, None)
    }

    /// [`ended`](Self::ended) for a run whose input check laid `shape` as the shape record it was given.
    fn ended_shaped(
        &self,
        inputs: &Inputs,
        ran: Result<&Ran, String>,
        capture: bool,
        shape: Option<Value>,
    ) -> Ended {
        // A run's driver counts the closed spans from the samples of a tenure that ran, and hands its end none for one that did not.
        let counted = (ran.as_ref().ok()).filter(|_| self.spanned);
        let spans = counted.map_or(Vec::new(), |ran| phased(&ran.samples));
        let saturation = counted.and_then(|ran| saturated(&ran.samples, &spans, |_, _| None));
        let end = End {
            inputs,
            kind: "made",
            tools: &self.tools,
            sealing: Some(&self.sealing),
            samples: self.copies.0.as_ref(),
            limit_us: clock_us().unwrap() + 600_000_000,
            rate: 3,
            restart_span_s: 120,
            saturation,
            spans: &spans,
            seal: &Pinned::of,
        };
        let released = Ok("ok".to_owned());
        // The record states a targets digest for a run that was given a targets file, and null for one that was given none.
        let provenance = Provenance {
            targets_sha256: inputs.targets.as_ref().map(|_| "b".repeat(64)),
            shape,
            ..provenance()
        };
        let (ended, judging, install_run) = end.none_judged(ran, released, provenance);
        let arm = capture.then(|| (&self.capture, self.captured()));
        end.capture_amended(ended, judging.as_ref(), arm, install_run)
    }

    /// The fixture publishes `CAPTURE_SAMPLES` after the `none` verdict and before the `capture` judge runs.
    fn captured(&self) -> Option<&Pinned> {
        let text = self.capture.samples.text();
        let published = || published_capture(Some(&self.sealing), text, &Pinned::of);
        self.copies.1.get_or_init(published).as_ref()
    }

    fn words(&self) -> Vec<String> {
        let words = std::fs::read_to_string(self.state.path().join("words"));
        words.map_or(Vec::new(), |words| {
            words.lines().map(str::to_owned).collect()
        })
    }

    /// The digest of the samples file each judge run was handed, a run a line.
    fn judged(&self) -> Vec<String> {
        let judged = std::fs::read_to_string(self.state.path().join("judged"));
        judged.map_or(Vec::new(), |judged| {
            judged.lines().map(str::to_owned).collect()
        })
    }

    /// The digests of the two sealed copies, the arm "none"'s first.
    fn digests(&self) -> (Option<&str>, Option<&str>) {
        let capture = self.copies.1.get().and_then(Option::as_ref);
        let none = self.copies.0.as_ref();
        (none.map(Pinned::sha256), capture.map(Pinned::sha256))
    }

    /// The judge's words ahead of its targets for the samples copy `copy`.
    fn handed(&self, inputs: &Inputs, copy: Option<&Pinned>) -> String {
        let samples = copy.expect("a sealed copy").path();
        let (workload, samples) = (inputs.workload.display(), samples.display());
        format!("measure-judge samples --workload {workload} --samples {samples}")
    }
}

/// The fixture publishes `CAPTURE_SAMPLES` between the `none` and `capture` judge runs. The `capture` judge observes the sealed copy's SHA-256 digest.
#[test]
fn the_fixture_publishes_the_capture_samples_behind_the_arm_none_s_verdict() {
    let run = Run::new(None);
    let named = run.state.path().join(CAPTURE_SAMPLES);
    assert!(!named.exists(), "premise: no capture samples at the start");
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!(ended.exit, 0, "{}", ended.record);
    let stood = std::fs::read_to_string(run.state.path().join("stood")).unwrap();
    let stood: Vec<&str> = stood.lines().collect();
    let copy = run.digests().1.expect("the capture samples' copy");
    assert_eq!(stood, ["absent", copy], "at the two judge runs");
    let published = std::fs::read(&named).expect("the published capture samples");
    assert_eq!(sha256_of(&published), copy);
}

fn membered(lines: &[&str]) -> Vec<String> {
    let member = ", \"members\": {\"warm_install_run\": 1048576}}";
    let membered = |line: &&str| format!("{}{member}", line.strip_suffix('}').unwrap());
    lines.iter().map(membered).collect()
}

const RENAMED: [&str; 3] = [
    r#"MEASURE {"target": "made.hit-latency-p50-capture", "value": 0.347, "low": 0.340, "high": 0.351}"#,
    r#"MEASURE {"target": "made.hit-latency-p99-capture", "value": 1.250, "low": 1.100, "high": 1.400}"#,
    r#"MEASURE {"target": "made.hit-throughput-capture", "value": 8388608, "low": 0, "high": 9437184}"#,
];

/// One run prints both arms from one tape and one seed: the arm "none"'s lines as the judge printed them, then the capture samples' three measures under their `-capture` names, every line with the member. Each judge run of a run with a targets file reads its own copy, and `RECORD` holds the capture arm's member beside the cell's.
#[test]
fn a_run_whose_pass_held_both_spans_prints_both_arms_and_judges_each_on_its_targets_copy() {
    let run = Run::new(None);
    assert!(run.capture.stands() && run.digests().1.is_none());
    let header = |text: &str| text.lines().next().unwrap().to_owned();
    let (none, capture) = (run.none.samples.text(), run.capture.samples.text());
    assert_eq!(header(none), header(capture), "one tape, one seed, one run");
    let inputs = inputs(run.state.path(), true);
    std::fs::write(inputs.targets.as_ref().unwrap(), TARGETS).unwrap();
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);

    let mut lines = membered(&NONE_LINES);
    lines.extend(membered(&RENAMED));
    assert_eq!((ended.exit, &ended.measures), (0, &lines));
    let record = &ended.record;
    assert_eq!(
        (&record["measures"], &record["exit"]),
        (&json!(5), &json!(0))
    );
    assert_eq!(
        record["samples_sha256"],
        sha256_of(none.as_bytes()).as_str()
    );
    let arm = &record["capture"];
    assert_eq!(
        arm["samples_sha256"],
        sha256_of(capture.as_bytes()).as_str()
    );
    assert_eq!((&arm["cut"], &arm["judge"]), (&Value::Null, &Value::Null));
    assert_eq!(arm["open"]["open"], "cold");
    let spans = arm["spans"].as_array().unwrap();
    let phases: Vec<&Value> = spans.iter().map(|span| &span["phase"]).collect();
    assert_eq!(phases, ["steady", "saturation"]);
    // The steady span counts from the clock's first reading behind the pass's start, one step of the made clock behind its opening reading, and the record states that step in flight for no word.
    let stated = |span: &Value, member: &str| span[member].as_u64().unwrap();
    for (span, ahead_us) in spans.iter().zip([STEP_US, 0]) {
        assert_eq!(
            (
                stated(span, "in_flight_us") + ahead_us,
                &span["released_us"]
            ),
            (stated(span, "length_us"), &json!(0)),
            "{span}"
        );
    }
    let encode_us = run.capture.encode_us;
    assert!(encode_us.is_some(), "the poll that encoded the cut");
    let pass = json!({
        "units": run.capture.units, "pace_us": run.capture.pace_us,
        "encode_us": encode_us, "intact": true, "ended": null,
    });
    assert_eq!(arm["pass"], pass);
    let working =
        json!({"in_flight_share_percent": 95, "pace_gap_s": 30, "requests_per_second": 3});
    assert_eq!(arm["working"], working);
    // With a targets file each arm owes the ids of the rows in its sealed copy, as the file spells them, and the arm "none" relayed its judge's two lines.
    let none = arm_stated(
        None,
        &["made.hit-throughput", "made.origin-load"],
        Some(&OWED_NONE),
    );
    let capture = arm_stated(None, &OWED_CAPTURE, Some(&OWED_CAPTURE));
    assert_eq!(record["arms"], json!({"none": none, "capture": capture}));

    let words = run.words();
    let [first, second] = words.as_slice() else {
        panic!("{words:?}");
    };
    let handed = |copy: Option<&Pinned>| format!("{} --targets ", run.handed(&inputs, copy));
    let (first, second) = (
        first.strip_prefix(&handed(run.copies.0.as_ref())),
        second.strip_prefix(&handed(run.captured())),
    );
    let (first, second) = first.zip(second).unwrap_or_else(|| panic!("{words:?}"));
    assert!(
        first != second && first.starts_with("/proc/"),
        "a sealed copy for each judge run"
    );
    let split = copies(TARGETS.as_bytes()).unwrap();
    let seen = std::fs::read(run.state.path().join("seen")).unwrap();
    let read = [
        split.none.as_slice(),
        b"\n",
        split.capture.as_slice(),
        b"\n",
    ]
    .concat();
    assert_eq!(String::from_utf8(seen), String::from_utf8(read));
}

/// The judge of the arm "none" prints no line of a row that the capture arm owes. The stand-in here prints one line for each row of the targets copy it is handed, as a judge that prints a line a row does, and the run's targets file holds the five rows of the arm "none" and the three of the capture arm. The arm "none"'s judge is handed that arm's copy alone, so the run relays its five ids and none that the capture arm owes; the capture arm's three lines follow under the suffix, printed past that arm's own gates; and the record states for each arm the ids it relayed as the ids it owes.
#[test]
fn the_arm_none_s_judge_prints_no_line_of_a_row_that_the_capture_arm_owes() {
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), true);
    std::fs::write(inputs.targets.as_ref().unwrap(), TARGETS).unwrap();
    let script = concat!(
        "#!/bin/sh\ntargets=\n",
        "while [ $# -gt 1 ]; do\n  case \"$1\" in --targets) targets=\"$2\";; esac\n  shift\ndone\n",
        "grep -o '\"id\": *\"[^\"]*\"' \"$targets\" | sed 's/^\"id\": *\"//; s/\"$//' | while read -r id; do\n",
        "  printf 'MEASURE {\"target\": \"%s\", \"value\": 1, \"low\": 1, \"high\": 1}\\n' \"$id\"\n",
        "done\n",
    );
    std::fs::write(&inputs.top, script).unwrap();
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!(ended.exit, 0, "{}", ended.record);
    let target = |line: &String| {
        let rest = line.strip_prefix("MEASURE {\"target\": \"")?;
        rest.split_once('"').map(|(id, _)| id.to_owned())
    };
    let printed: Vec<String> = ended.measures.iter().filter_map(target).collect();
    let owed: Vec<&str> = OWED_NONE.into_iter().chain(OWED_CAPTURE).collect();
    assert_eq!(
        printed, owed,
        "the arm none's five lines, then the capture's"
    );
    let capture_s = |id: &String| OWED_CAPTURE.contains(&id.as_str());
    assert!(!printed[..5].iter().any(capture_s), "{printed:?}");
    let none = arm_stated(None, &OWED_NONE, Some(&OWED_NONE));
    let capture = arm_stated(None, &OWED_CAPTURE, Some(&OWED_CAPTURE));
    let arms = json!({"none": none, "capture": capture});
    assert_eq!(ended.record["arms"], arms);
}

/// The relay of the judge hands a span's samples file to the judge with its caller's inputs and returns its caller's measures under its caller's suffix: with the capture arm's inputs, names and suffix, the three lines the run relays, and with another caller's names and suffix, that caller's line. A suffix with a byte that no target's name holds is refused ahead of the judge's run.
#[test]
fn the_relay_of_the_judge_returns_its_caller_s_measures_under_its_caller_s_suffix() {
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), true);
    std::fs::write(inputs.targets.as_ref().unwrap(), TARGETS).unwrap();
    assert!(run.captured().is_some(), "premise: the capture samples");
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let judging = Judging::of(&inputs).unwrap();
    let sealed = judging.capture_by(&Pinned::of).unwrap();
    let tools = run.tools.as_ref().unwrap();
    let samples = run.state.path().join(CAPTURE_SAMPLES);
    let limit_us = clock_us().unwrap() + 600_000_000;
    let mut now = clock_us;
    let capture = (&sealed.inputs, tools);
    let relayed_capture = relayed(
        capture,
        "made",
        &samples,
        (&mut now, limit_us),
        (&CAPTURED, SUFFIX),
    );
    assert_eq!(relayed_capture, Ok(RENAMED.map(str::to_owned).to_vec()));
    let journal = (&["hit-latency-p90"][..], "-journal");
    let relayed_journal = relayed(capture, "made", &samples, (&mut now, limit_us), journal);
    let line = r#"MEASURE {"target": "made.hit-latency-p90-journal", "value": 0.420, "low": 0.410, "high": 0.430}"#;
    assert_eq!(relayed_journal, Ok(vec![line.to_owned()]));
    assert_eq!(run.words().len(), 2, "one judge run a call");
    for suffix in ["-jour\"nal", "-journal\n", "-Journal", " "] {
        let refused = relayed(
            capture,
            "made",
            &samples,
            (&mut now, limit_us),
            (&CAPTURED, suffix),
        );
        let no_part = format!("the suffix {suffix:?} is no part of a target's name");
        assert_eq!(refused, Err(no_part));
    }
    assert_eq!(run.words().len(), 2, "no judge run on a refused suffix");
}

/// A targets file that holds the case's eight rows and two rows of another case's endings gives each judge run the same copy, and the run the same lines, as the file of the eight rows.
#[test]
fn rows_of_another_case_in_the_targets_file_change_neither_copy_nor_line() {
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), true);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let journal = ",\n {\"id\": \"made.hit-latency-p50-journal\", \"value\": 1},\n {\"id\": \"made.hit-latency-p50-journal-capture\", \"value\": 2}\n]}";
    let ten = TARGETS.replace("\n]}", journal);
    assert!(ten.contains("-journal-capture") && ten.len() > TARGETS.len());
    let ended = |targets: &str| {
        std::fs::write(inputs.targets.as_ref().unwrap(), targets).unwrap();
        let _ = std::fs::remove_file(run.state.path().join("seen"));
        let ended = run.ended(&inputs, Ok(&run.none), true);
        let seen = std::fs::read(run.state.path().join("seen")).unwrap();
        (ended.exit, ended.measures, String::from_utf8(seen).unwrap())
    };
    let eight = ended(TARGETS);
    assert_eq!((eight.0, eight.1.len()), (0, 5));
    assert!(!eight.2.contains("journal") && eight.2.contains("made.fill-throughput"));
    assert_eq!(ended(&ten), eight);
}

/// Each judge reads the sealed copy of its samples and not the file at their name. With both named files replaced between their publication and the judges' runs, each judge run is handed the sealed bytes: the run prints each arm's lines from them, and `RECORD` states for each arm the digest of the bytes its judge was handed. The named files stay as they stand.
#[test]
fn each_judge_reads_the_sealed_bytes_whose_digest_the_record_states() {
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    assert!(run.captured().is_some(), "premise: the capture samples");
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let digests = (
        sha256_of(run.none.samples.text().as_bytes()),
        sha256_of(run.capture.samples.text().as_bytes()),
    );
    let replaced = "another writer's\n";
    let named = ["cell-samples", CAPTURE_SAMPLES].map(|name| run.state.path().join(name));
    for named in &named {
        assert!(
            named.is_file(),
            "premise: {} was published",
            named.display()
        );
        std::fs::write(named, replaced).unwrap();
    }
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let mut lines = membered(&NONE_LINES);
    lines.extend(membered(&RENAMED));
    assert_eq!(
        (ended.exit, &ended.measures),
        (0, &lines),
        "{}",
        ended.record
    );
    let handed = [digests.0.clone(), digests.1.clone()];
    assert_eq!(run.judged(), handed, "the bytes each judge was handed");
    assert_eq!(ended.record["samples_sha256"], digests.0.as_str());
    assert_eq!(
        ended.record["capture"]["samples_sha256"],
        digests.1.as_str()
    );
    assert!(digests.0 != digests.1 && !handed.contains(&sha256_of(replaced.as_bytes())));
    for named in &named {
        assert_eq!(std::fs::read_to_string(named).unwrap(), replaced);
    }
}

/// A run with no targets file hands neither judge run one, and relays the capture samples' three measures of the lines the judge prints with none.
#[test]
fn a_run_with_no_targets_file_judges_both_samples_files_with_none() {
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!((ended.exit, ended.measures.len()), (0, 5));
    assert_eq!(ended.measures[2..], membered(&RENAMED)[..]);
    let handed = |copy: Option<&Pinned>| run.handed(&inputs, copy);
    assert_eq!(
        run.words(),
        [handed(run.copies.0.as_ref()), handed(run.captured())]
    );
    assert!(!run.state.path().join("seen").exists());
}

/// Writes a stand-in for the tools at `inputs.top` that prints as the judge does: a line of `lines` for each measure where it is handed no targets file, and where it is handed one, the lines of the measures whose row that file holds.
fn judge_by_rows(inputs: &Inputs, lines: &[&str]) {
    let held = inputs.state.join("judge.out");
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(&held, text).unwrap();
    let held = quoted(&held);
    let script = r#"#!/bin/sh
q='"'
targets=
while [ $# -gt 1 ]; do
  case "$1" in --targets) targets="$2";; esac
  shift
done
rows=
if [ -n "$targets" ]; then rows=$(cat "$targets"); fi
while IFS= read -r line; do
  id=${line#*${q}target${q}: ${q}}
  id=${id%%${q}*}
  case "$targets:$rows" in
    :*|*"$q$id$q"*) printf '%s\n' "$line";;
  esac
done < JUDGE_OUT
"#;
    std::fs::write(&inputs.top, script.replace("JUDGE_OUT", &held)).unwrap();
}

/// A run with a targets file states null for `first_recovered_hit` and `refill_time`: the arm "none"'s copy of that file holds the rows of its five measures and no row of either of these, also where the file itself holds a row of each, so its judge prints no line of them. A run with no targets file, whose judge printed the two lines, states the value of each.
#[test]
fn a_run_with_a_targets_file_states_null_for_both_recovery_figures_and_one_with_none_both() {
    let run = Run::new(None);
    let lines = [
        NONE_LINES[0],
        r#"MEASURE {"target": "made.first-recovered-hit", "value": 60.250000, "low": 60.250000, "high": 60.250000}"#,
        r#"MEASURE {"target": "made.refill-time", "value": 412.500000, "low": 412.500000, "high": 412.500000}"#,
    ];
    let figures = |ended: &Ended| {
        let record = &ended.record;
        (
            record.get("first_recovered_hit").cloned(),
            record.get("refill_time").cloned(),
        )
    };

    let candidate = inputs(run.state.path(), true);
    let recovery = ",\n {\"id\": \"made.first-recovered-hit\", \"value\": 90},\n {\"id\": \"made.refill-time\", \"value\": 600}\n]}";
    let ten = TARGETS.replace("\n]}", recovery);
    assert!(ten.contains("made.refill-time") && candidate.class == "candidate");
    std::fs::write(candidate.targets.as_ref().unwrap(), &ten).unwrap();
    judge_by_rows(&candidate, &lines);
    let ended = run.ended(&candidate, Ok(&run.none), false);
    assert_eq!(
        (ended.exit, &ended.measures),
        (0, &membered(&lines[..1])),
        "the line of the one measure among the lines whose row the copy holds"
    );
    assert_eq!(
        figures(&ended),
        (Some(Value::Null), Some(Value::Null)),
        "each member stated, as null"
    );

    let baseline = inputs(run.state.path(), false);
    assert!(baseline.targets.is_none());
    judge_by_rows(&baseline, &lines);
    let ended = run.ended(&baseline, Ok(&run.none), false);
    assert_eq!((ended.exit, &ended.measures), (0, &membered(&lines)));
    assert_eq!(figures(&ended), (Some(json!(60.25)), Some(json!(412.5))));
}

/// A copy of an arm's rows is held to the judge's bound of a targets file, 1 MiB, ahead of its seal: a copy of that length is sealed, and one a byte longer is refused with no seal asked for. The lengths are this case's own and not the module's constant. A targets file gives two copies, and each is sealed in its turn and once: the arm "none"'s with the judge inputs, and the capture arm's where that arm's inputs are asked for. Each arm's inputs then name a sealed copy that holds that arm's rows, and not the file the copies were split from.
#[test]
fn a_targets_copy_above_the_judge_s_bound_is_refused_ahead_of_its_seal() {
    const JUDGE_BYTES: usize = 1 << 20;
    let seals = Cell::new(0);
    let seal = |bytes: &[u8]| {
        seals.set(seals.get() + 1);
        Pinned::of(bytes)
    };
    let exact = sealed(&vec![b' '; JUDGE_BYTES], &seal);
    assert!(
        exact.is_ok() && seals.get() == 1,
        "a copy of the bound's length"
    );
    let over = sealed(&vec![b' '; JUDGE_BYTES + 1], &seal).err();
    let above = format!("the targets file: a copy of its rows above {JUDGE_BYTES} bytes");
    assert_eq!((over, seals.get()), (Some(above), 1), "a byte above it");

    let state = Dir::new();
    let inputs = inputs(state.path(), true);
    std::fs::write(inputs.targets.as_ref().unwrap(), TARGETS).unwrap();
    seals.set(0);
    let judging = Judging::sealed_by(&inputs, &seal).unwrap();
    assert_eq!(seals.get(), 1, "the arm none's copy alone");
    let capture = judging.capture_by(&seal).unwrap();
    assert_eq!(
        seals.get(),
        2,
        "the capture arm's copy, where it is asked for"
    );
    let split = copies(TARGETS.as_bytes()).unwrap();
    let source = inputs.targets.as_ref().unwrap();
    for (arm, rows) in [
        (&judging.none, &split.none),
        (&capture.inputs, &split.capture),
    ] {
        let copy = arm.targets.as_ref().expect("the arm's targets copy");
        assert!(
            copy != source,
            "a sealed copy, and not the file it was split from"
        );
        assert_eq!(std::fs::read(copy).unwrap(), *rows, "the arm's own rows");
    }
    assert!(split.none != split.capture && split.none != TARGETS.as_bytes());
}

/// A capture arm that does not stand, or whose samples have no sealed copy, has no targets copy made or sealed for it, and the arm "none"'s half of a run's end makes and seals that arm's copy alone: one seal for each such run, of the arm "none"'s rows, where a run whose capture arm stands seals two. By its source the arm "none"'s half writes no row of the capture arm.
#[test]
fn a_capture_arm_that_does_not_stand_has_no_targets_copy_made_or_sealed() {
    let seals = std::cell::RefCell::new(Vec::new());
    let seal = |bytes: &[u8]| {
        seals.borrow_mut().push(bytes.to_vec());
        Pinned::of(bytes)
    };
    let split = copies(TARGETS.as_bytes()).unwrap();
    let ended = |run: &Run, capture: bool| {
        let inputs = inputs(run.state.path(), true);
        std::fs::write(inputs.targets.as_ref().unwrap(), TARGETS).unwrap();
        stand_in(&inputs, &CAPTURE_LINES, 0);
        seals.borrow_mut().clear();
        let end = End {
            inputs: &inputs,
            kind: "made",
            tools: &run.tools,
            sealing: Some(&run.sealing),
            samples: run.copies.0.as_ref(),
            limit_us: clock_us().unwrap() + 600_000_000,
            rate: 3,
            restart_span_s: 120,
            saturation: None,
            spans: &[],
            seal: &seal,
        };
        let arm = capture.then(|| (&run.capture, run.captured()));
        let ended = end.judged(Ok(&run.none), arm, Ok("ok".to_owned()), provenance());
        assert_eq!(ended.exit, 0, "{}", ended.record);
        seals.borrow().clone()
    };
    let alone = vec![split.none.clone()];
    let early = Run::new(Some(FIRST_US + 600_000));
    assert!(!early.capture.stands(), "premise: a pass that ended early");
    assert_eq!(
        ended(&early, true),
        alone,
        "a capture arm that does not stand"
    );
    let mut unpublished = Run::new(None);
    unpublished.copies.1 = std::cell::OnceCell::from(None);
    assert!(unpublished.capture.stands());
    assert_eq!(
        ended(&unpublished, true),
        alone,
        "no sealed copy of the samples"
    );
    let whole = Run::new(None);
    assert_eq!(ended(&whole, false), alone, "a run with no capture arm");
    assert_eq!(
        ended(&whole, true),
        [split.none, split.capture],
        "an arm that stands"
    );

    let source = include_str!("measure.rs");
    let half = source
        .split("    pub(crate) fn sealed_by(")
        .nth(1)
        .expect("the arm none's half");
    let half = half.split("\n    }\n").next().unwrap();
    assert!(half.contains("copy_of(&bytes, Copied::None)"), "{half}");
    assert!(
        !half.contains("Copied::Capture") && !half.contains("copies("),
        "{half}"
    );
}

/// A pass that ended early stands the capture arm down: the run prints every line of the arm "none" and no line of the capture arm, the capture samples are not judged, and `RECORD` states the spans and what ended the pass.
#[test]
fn a_pass_that_ended_early_prints_the_arm_none_alone_and_records_why() {
    let run = Run::new(Some(FIRST_US + 600_000));
    assert!(!run.capture.stands() && run.digests().1.is_none());
    let inputs = inputs(run.state.path(), true);
    std::fs::write(inputs.targets.as_ref().unwrap(), TARGETS).unwrap();
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert!(run.digests().1.is_some(), "premise: the samples' copy");
    assert_eq!((ended.exit, &ended.measures), (0, &membered(&NONE_LINES)));
    assert_eq!(run.words().len(), 1, "the arm none's judge run alone");
    let arm = &ended.record["capture"];
    assert_eq!(arm["cut"], "capture-unit 0: Abandoned");
    // The capture arm does not stand, so the run sealed no copy of its rows and states no id it owes.
    let withheld = arm_stated(Some("cut"), &[], None);
    assert_eq!(ended.record["arms"]["capture"], withheld);
    assert_eq!(ended.record["arms"]["none"]["printed"], true);
    assert_eq!(
        (&arm["pass"]["intact"], &arm["judge"]),
        (&json!(false), &Value::Null)
    );
    let spans = arm["spans"].as_array().unwrap();
    let flown = |span: &Value| span["in_flight_us"].as_u64().unwrap();
    let length = spans[0]["length_us"].as_u64().unwrap();
    assert!(
        flown(&spans[0]) * 100 < length * 95 && flown(&spans[1]) == 0,
        "{spans:?}"
    );
    assert_eq!(ended.record["measures"], 2);
}

/// A tenure that ran whole with no cut, whose pass read released for a microsecond of one span or stood in flight a microsecond under the share of the other, stands the capture arm down by the share rule alone: the run prints the arm "none" and runs one judge, and `RECORD` states the spans with no cut.
#[test]
fn a_span_under_its_share_or_released_prints_the_arm_none_alone_with_no_cut() {
    let mut run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let whole = run.capture.spans.clone();
    let share = (whole[1].length_us * 95).div_ceil(100);
    let mut released = whole.clone();
    released[0].flight.released_us = 1;
    let mut under = whole.clone();
    under[1].flight.in_flight_us = share - 1;
    for (spans, why) in [(released, "released"), (under, "under the share")] {
        run.capture.spans = spans;
        assert!(run.capture.cut.is_none() && !run.capture.stands(), "{why}");
        let _ = std::fs::remove_file(run.state.path().join("words"));
        let ended = run.ended(&inputs, Ok(&run.none), true);
        assert_eq!(
            (ended.exit, &ended.measures),
            (0, &membered(&NONE_LINES)),
            "{why}"
        );
        assert_eq!(
            run.words().len(),
            1,
            "{why}: the arm none's judge run alone"
        );
        let arm = &ended.record["capture"];
        assert_eq!((&arm["cut"], &arm["judge"]), (&Value::Null, &Value::Null));
        let withheld = arm_stated(Some("share"), &[], Some(&OWED_CAPTURE));
        assert_eq!(ended.record["arms"]["capture"], withheld, "{why}");
        let stated = &arm["spans"];
        let figures = (
            stated[0]["released_us"].as_u64(),
            stated[1]["in_flight_us"].as_u64(),
        );
        let spans = &run.capture.spans;
        let held = (
            Some(spans[0].flight.released_us),
            Some(spans[1].flight.in_flight_us),
        );
        assert_eq!(figures, held, "{why}");
    }
    run.capture.spans = whole;
    assert!(run.capture.stands());
}

/// The five phases run behind the capture tenure on the device it left as they run on a device of their own: the first open is cold behind the phases' own zeroing, no phase is cut, and each row's operation, key and outcome is the row of a run with no capture tenure ahead of it.
#[test]
fn the_five_phases_run_unchanged_behind_the_capture_tenure_on_one_device() {
    let (plan, dir) = (plan(), Dir::new());
    let arena = plan.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &plan.shape);
    let now = Cell::new(FIRST_US);
    let capture = clocked(&mut sim, &plan, dir.path(), &now);
    assert!(capture.stands(), "{:?}", capture.cut);
    let behind = five_over(&mut sim, dir.path(), &now);
    assert_eq!(behind.opens[0].open, Opened::Cold);
    let rows = |text: &str| -> Vec<Vec<Value>> {
        let rows = text.lines().skip(1).filter_map(|line| {
            let row: Value = serde_json::from_str(line).unwrap();
            let row = row.as_array()?;
            Some(vec![row[3].clone(), row[4].clone(), row[6].clone()])
        });
        rows.collect()
    };
    let alone = five(&Dir::new());
    let (played, alone) = (rows(behind.samples.text()), rows(alone.samples.text()));
    assert!(!alone.is_empty() && played == alone);

    let first = capture.open.as_ref().and_then(|open| open.session);
    let last = behind.opens.iter().filter_map(|open| open.session).max();
    assert!(
        first.is_some() && first < last,
        "premise: each open took a later session"
    );
    let mut arms = Arms {
        capture,
        none: behind,
        saturation: None,
        spans: Vec::new(),
    };
    assert_eq!(arms.last_session(), last);
    arms.none.opens.clear();
    assert_eq!(
        arms.last_session(),
        first,
        "the capture tenure's open counts"
    );
    arms.capture.open = None;
    assert_eq!(arms.last_session(), None);
}

/// The record states the plan's count of gets in flight, which each whole run of the five phases carries, and a null member where the run's end is handed no run of them. The count is the plan's setting and shows no get that ran. The start commit's cell states it in neither the run nor the record: over it the form answers none, and no record has the member.
#[test]
fn the_record_states_the_plan_s_count_of_gets_in_flight() {
    let start_form = include_str!("cell_form.rs") == include_str!("cell_form.start.rs");
    let planned = |count: u32| (!start_form).then_some(count);
    let run = Run::new(None);
    let mut wide = plan();
    assert_eq!(wide.shape.concurrency, 2);
    assert_eq!(planned_in_flight(&run.none), planned(2));
    wide.shape.concurrency = 3;
    let arena = wide.shape.arena(TestPlatform::heap(4096));
    let mut sim = Sim::shaped(&arena, &wide.shape);
    let (dir, now, tape) = (Dir::new(), Cell::new(FIRST_US), Tape::parse(TAPE).unwrap());
    let ran = five_phases(&mut sim, dir.path(), &wide, &tape, || {
        now.set(now.get() + STEP_US);
        Some(now.get())
    });
    assert!(ran.cut.is_none() && ran.samples.whole(), "{:?}", ran.cut);
    assert_eq!(planned_in_flight(&ran), planned(3));
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let stated = |ran: Result<&Ran, String>| {
        let record = run.ended(&inputs, ran, false).record;
        record.get("concurrency").cloned()
    };
    assert_eq!(stated(Ok(&ran)), planned(3).map(Value::from));
    assert_eq!(stated(Ok(&run.none)), planned(2).map(Value::from));
    let unrun = stated(Err("no tenure".to_owned()));
    assert_eq!(unrun, (!start_form).then_some(Value::Null));
}

/// A whole capture samples file is published and its text freed ahead of the capture samples' judge run, which a run reaches behind the arm "none"'s verdict, and the tenure stands behind that as it stood; a samples file with a phase open is not published and keeps its text.
#[test]
fn a_whole_capture_samples_file_is_published_and_its_text_freed() {
    let (state, device) = (Dir::new(), Dir::new());
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let named = state.path().join(CAPTURE_SAMPLES);
    let (mut whole, _) = played(&plan(), &device);
    let text = whole.samples.text().to_owned();
    assert!(whole.stands() && !text.is_empty());
    let copy = shed_capture(Some(&lock), &mut whole, &Pinned::of);
    let digest = copy.as_ref().map(|copy| copy.sha256().to_owned());
    assert_eq!(digest, Some(sha256_of(text.as_bytes())));
    assert_eq!(std::fs::read_to_string(&named).unwrap(), text);
    let sealed = copy.map(|copy| std::fs::read_to_string(copy.path()).unwrap());
    assert_eq!(
        sealed,
        Some(text),
        "the sealed copy holds the published bytes"
    );
    assert!(whole.stands() && whole.samples.text_capacity() == 0);

    std::fs::remove_file(&named).unwrap();
    let limited = Plan {
        limit_us: FIRST_US + 600_000,
        ..plan()
    };
    let (mut open, _) = played(&limited, &device);
    let text = open.samples.text().to_owned();
    assert!(!open.samples.whole() && !text.is_empty());
    let unshed = shed_capture(Some(&lock), &mut open, &Pinned::of);
    assert!(unshed.is_none(), "a samples file with a phase open");
    assert!(open.samples.text() == text && !named.exists());
}

/// An input at or below the capture samples' name in the state directory is reserved: as given, under the suffix `.tmp`, through a link to it, through a link to the state directory, where the entry at the name is itself a link that leads out of the state directory, to a file or to a directory with the input below it, and where the input's path leads through a link whose own target passes that entry, though the path as given and the file it leads to both stand outside the state directory. A path of links with no end is held as reserved. A path at another name, or at that name in another directory, is not.
#[test]
fn an_input_at_the_capture_samples_name_in_the_state_directory_is_reserved() {
    let (state, other) = (Dir::new(), Dir::new());
    let named = state.path().join(CAPTURE_SAMPLES);
    std::fs::write(&named, "an input\n").unwrap();
    let link = other.path().join("targets.json");
    std::os::unix::fs::symlink(&named, &link).unwrap();
    let through = other.path().join("state");
    std::os::unix::fs::symlink(state.path(), &through).unwrap();
    let held = [
        named.clone(),
        state.path().join(format!("{CAPTURE_SAMPLES}.tmp")),
        through.join(format!("{CAPTURE_SAMPLES}.tmp")),
        named.join("below"),
        link,
        through.join(CAPTURE_SAMPLES),
    ];
    for path in &held {
        assert!(reserved(state.path(), path), "{path:?}");
        assert!(reserved(&through, path), "through a link: {path:?}");
    }
    let free = [
        state.path().join("cell-samples"),
        state.path().join("targets.json"),
        state.path().join("inputs").join(CAPTURE_SAMPLES),
        other.path().join(CAPTURE_SAMPLES),
        state.path().to_owned(),
    ];
    for path in &free {
        assert!(!reserved(state.path(), path), "{path:?}");
    }

    let (outward, elsewhere) = (Dir::new(), Dir::new());
    let file = elsewhere.path().join("workload.json");
    std::fs::write(&file, "{}\n").unwrap();
    let at_name = outward.path().join(CAPTURE_SAMPLES);
    std::os::unix::fs::symlink(&file, &at_name).unwrap();
    assert!(reserved(outward.path(), &at_name), "a link at the name");
    assert!(!reserved(outward.path(), &file), "the link's target");
    std::fs::remove_file(&at_name).unwrap();
    std::os::unix::fs::symlink(elsewhere.path(), &at_name).unwrap();
    let below = at_name.join("workload.json");
    assert!(reserved(outward.path(), &below), "below a link at the name");

    let (inward, aside) = (Dir::new(), Dir::new());
    let staging = inward.path().join(format!("{CAPTURE_SAMPLES}.tmp"));
    std::os::unix::fs::symlink(elsewhere.path(), &staging).unwrap();
    let alias = aside.path().join("alias");
    std::os::unix::fs::symlink(&staging, &alias).unwrap();
    let through = alias.join("workload.json");
    assert_eq!(
        std::fs::canonicalize(&through).unwrap(),
        file.canonicalize().unwrap()
    );
    assert!(
        reserved(inward.path(), &through),
        "through a link whose target passes the staging name"
    );
    assert!(
        !reserved(outward.path(), &through),
        "another state directory"
    );
    let round = aside.path().join("round");
    std::os::unix::fs::symlink(&round, &round).unwrap();
    assert!(
        reserved(inward.path(), &round.join("below")),
        "a path of links with no end"
    );
}

/// Each of the six input variables is refused by its own name where its path stands at the capture samples' name, the targets path as the variable gives it and not as the checked inputs name its sealed copy; a run whose inputs stand elsewhere is not refused.
#[test]
fn each_input_variable_at_the_capture_samples_name_is_refused_by_its_name() {
    let state = Dir::new();
    let at = state.path().join(CAPTURE_SAMPLES);
    let free = inputs(state.path(), true);
    assert_eq!(reserved_input(&unset, &free), None);
    type Set = fn(&mut Inputs, std::path::PathBuf);
    let rows: [(&str, Set); 5] = [
        ("KESTRIKE_CELL_WC_MANIFEST", |inputs, at| {
            inputs.wc_manifest = at
        }),
        ("KESTRIKE_CELL_WORKLOAD", |inputs, at| inputs.workload = at),
        ("KESTRIKE_CELL_TOOLS", |inputs, at| inputs.tools = at),
        ("KESTRIKE_CELL_TOP", |inputs, at| inputs.top = at),
        ("KESTRIKE_CELL_SHAPE", |inputs, at| inputs.shape = Some(at)),
    ];
    for (name, set) in rows {
        let mut given = inputs(state.path(), true);
        set(&mut given, at.clone());
        assert_eq!(reserved_input(&unset, &given), Some(name));
    }
    let targets =
        |name: &str| (name == "KESTRIKE_CELL_TARGETS").then(|| at.clone().into_os_string());
    assert_eq!(
        reserved_input(&targets, &free),
        Some("KESTRIKE_CELL_TARGETS")
    );
    let sealed = Inputs {
        targets: Some(at.clone()),
        ..inputs(state.path(), true)
    };
    assert_eq!(
        reserved_input(&unset, &sealed),
        None,
        "the targets path is the variable's"
    );

    let lock = OwnerLock::acquire(state.path()).unwrap();
    let elsewhere = Dir::new();
    let mut given = inputs(elsewhere.path(), true);
    given.workload = at.clone();
    assert_eq!(reserved_input(&unset, &given), None, "another state path");
    given.state = super::super::cell::binding::held_state(&lock).join(".");
    let held = reserved_input(&unset, &given);
    assert_eq!(held, Some("KESTRIKE_CELL_WORKLOAD"), "the held directory");
}

/// A run holds its inputs against the admitted directory by the cell's own check of the names its run writes there, through the owner lock's descriptor. An input at the cell's samples name in the directory the lock holds is refused by its variable's name, where the state is given by the lock's descriptor and the input by the directory's name; the targets path is the variable's and not the sealed copy's; and inputs at other names of that directory are free. With the locked directory parked under another name and another directory at its own, an input at the samples name of the parked directory is refused and one at that name of the other directory is free.
#[test]
fn an_input_at_a_name_the_cell_s_run_writes_in_the_held_directory_is_refused() {
    use super::super::cell::record::{RECORD, SAMPLES};
    let state = Dir::new();
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let held = super::super::cell::binding::held_state(&lock).join(".");
    let free = Inputs {
        state: held,
        ..inputs(state.path(), true)
    };
    assert_eq!(colliding_input(&unset, &free), None);
    // An input file at the record's name, the samples' or the soak store's is refused by its variable's name, and the check leaves its bytes as they stand.
    for name in [RECORD, SAMPLES, crate::soak::STORE_DIR] {
        let at = state.path().join(name);
        std::fs::write(&at, "an input's bytes\n").unwrap();
        let given = Inputs {
            workload: at.clone(),
            ..free.clone()
        };
        let refused = colliding_input(&unset, &given);
        assert_eq!(refused, Some("KESTRIKE_CELL_WORKLOAD"), "{name}");
        let bytes = std::fs::read_to_string(&at).unwrap();
        assert_eq!(bytes, "an input's bytes\n", "{name}");
        std::fs::remove_file(&at).unwrap();
    }
    let at = state.path().join(SAMPLES);
    let given = Inputs {
        workload: at.clone(),
        ..free.clone()
    };
    assert_eq!(
        colliding_input(&unset, &given),
        Some("KESTRIKE_CELL_WORKLOAD")
    );
    let targets =
        |name: &str| (name == "KESTRIKE_CELL_TARGETS").then(|| at.clone().into_os_string());
    assert_eq!(
        colliding_input(&targets, &free),
        Some("KESTRIKE_CELL_TARGETS")
    );
    let sealed = Inputs {
        targets: Some(at.clone()),
        ..free.clone()
    };
    assert_eq!(
        colliding_input(&unset, &sealed),
        None,
        "the targets path is the variable's"
    );

    let (other, park) = (Dir::new(), Dir::new());
    let moved = park.path().join("held");
    let pair = Restored::of(state.path(), other.path(), &moved);
    pair.swap();
    let parked = Inputs {
        workload: moved.join(SAMPLES),
        ..free.clone()
    };
    assert_eq!(
        colliding_input(&unset, &parked),
        Some("KESTRIKE_CELL_WORKLOAD"),
        "the directory the lock holds, under another name"
    );
    assert_eq!(
        colliding_input(&unset, &given),
        None,
        "another directory at the state's name"
    );
}

/// The hold of the inputs by their paths names the state's variable where the state directory cannot be resolved and the input's own where the input's lookup fails, since it holds what it cannot read as taken. A state path with no directory at it refuses by the state's variable, whatever the inputs are. An input whose path leads through a link to itself cannot be looked up: each of the six inputs given so is refused by its own variable, with the state directory resolved and every other input clear of it.
#[test]
fn the_hold_by_path_names_the_state_it_cannot_resolve_and_the_input_it_cannot_look_up() {
    let (state, outside) = (Dir::new(), Dir::new());
    let own = |name: &str| {
        let path = outside.path().join(name);
        std::fs::write(&path, format!("the operator's {name}\n")).unwrap();
        path
    };
    let given = Inputs {
        state: state.path().to_owned(),
        wc_manifest: own("wc-manifest"),
        workload: own("workload.json"),
        tools: own("tools"),
        top: own("top"),
        shape: Some(own("shape")),
        ..inputs(state.path(), false)
    };
    let targets = own("targets.json");
    let stated = |targets: &Path| {
        let targets = targets.to_owned().into_os_string();
        move |name: &str| (name == "KESTRIKE_CELL_TARGETS").then(|| targets.clone())
    };
    assert_eq!(colliding_input(&stated(&targets), &given), None, "premise");

    let unresolved = Inputs {
        state: outside.path().join("no-directory"),
        ..given.clone()
    };
    let refused = colliding_input(&stated(&targets), &unresolved);
    assert_eq!(refused, Some("KESTRIKE_CELL_STATE"), "no state directory");

    let looped = outside.path().join("looped");
    std::os::unix::fs::symlink(&looped, &looped).unwrap();
    let unread = looped.join("below");
    let rows: [(&str, Inputs, &Path); 6] = [
        (
            "KESTRIKE_CELL_WC_MANIFEST",
            Inputs {
                wc_manifest: unread.clone(),
                ..given.clone()
            },
            &targets,
        ),
        (
            "KESTRIKE_CELL_WORKLOAD",
            Inputs {
                workload: unread.clone(),
                ..given.clone()
            },
            &targets,
        ),
        (
            "KESTRIKE_CELL_TOOLS",
            Inputs {
                tools: unread.clone(),
                ..given.clone()
            },
            &targets,
        ),
        (
            "KESTRIKE_CELL_TOP",
            Inputs {
                top: unread.clone(),
                ..given.clone()
            },
            &targets,
        ),
        ("KESTRIKE_CELL_TARGETS", given.clone(), &unread),
        (
            "KESTRIKE_CELL_SHAPE",
            Inputs {
                shape: Some(unread.clone()),
                ..given.clone()
            },
            &targets,
        ),
    ];
    for (variable, inputs, targets) in rows {
        let refused = colliding_input(&stated(targets), &inputs);
        assert_eq!(refused, Some(variable), "a lookup that fails");
    }
}

/// The checks of an input by its path compare spellings, and the retirement acts on the directory's entries. So ahead of the retirement each input is held by its device and inode numbers against the entries at the names the run retires or stages in the admitted directory: the record's, the samples' and the capture samples', each also with the suffix of its staging file. An input that is a hard link of the entry at such a name, which both checks by path pass since it is spelled outside the state directory, is refused by its variable's name, each of the six variables by its own, and the entry stays as it stands. The two reads of an input's level are told apart by a link: an input that is a link to the entry at such a name is refused by the read that follows it, and an input whose own entry, a link, also stands at the name by the read that does not. An input that is another file is admitted, with an earlier run's file at each of those names and with none, and so is an input with nothing at its path. A name that cannot be read refuses the run by the state's variable.
#[test]
fn an_input_that_is_the_entry_at_a_name_the_run_retires_or_stages_is_refused_by_its_variable() {
    use super::super::cell::record::{RECORD, SAMPLES};
    use super::measure::aliased_input;
    device_dir_listed();
    let (state, outside) = (Dir::new(), Dir::new());
    let own = |name: &str| {
        let path = outside.path().join(name);
        std::fs::write(&path, format!("the operator's {name}\n")).unwrap();
        path
    };
    let given = Inputs {
        state: state.path().to_owned(),
        wc_manifest: own("wc-manifest"),
        workload: own("workload.json"),
        tools: own("tools"),
        top: own("top"),
        shape: Some(own("shape")),
        ..inputs(state.path(), false)
    };
    let targets = own("targets.json");
    let var =
        |name: &str| (name == "KESTRIKE_CELL_TARGETS").then(|| targets.clone().into_os_string());
    let by_path = || reserved_input(&var, &given).or_else(|| colliding_input(&var, &given));
    let held = state.path();
    assert_eq!(
        aliased_input(&var, &given, held),
        None,
        "an empty directory"
    );
    let rows: [(&str, &Path); 6] = [
        ("KESTRIKE_CELL_WC_MANIFEST", &given.wc_manifest),
        ("KESTRIKE_CELL_WORKLOAD", &given.workload),
        ("KESTRIKE_CELL_TOOLS", &given.tools),
        ("KESTRIKE_CELL_TOP", &given.top),
        ("KESTRIKE_CELL_TARGETS", &targets),
        ("KESTRIKE_CELL_SHAPE", given.shape.as_deref().unwrap()),
    ];
    let names = [RECORD, SAMPLES, CAPTURE_SAMPLES];
    let staged = names.map(|name| format!("{name}.tmp"));
    let mut refusals = 0;
    for (at, name) in names
        .into_iter()
        .chain(staged.iter().map(String::as_str))
        .enumerate()
    {
        let entry = held.join(name);
        std::fs::write(&entry, "an earlier run's\n").unwrap();
        assert_eq!(
            aliased_input(&var, &given, held),
            None,
            "another file: {name}"
        );
        std::fs::remove_file(&entry).unwrap();
        let (variable, input) = rows[at];
        std::fs::hard_link(input, &entry).unwrap();
        let before = entries(held);
        assert_eq!(by_path(), None, "premise: both checks by path pass: {name}");
        assert_eq!(aliased_input(&var, &given, held), Some(variable), "{name}");
        assert_eq!(entries(held), before, "the entry stays: {name}");
        std::fs::remove_file(&entry).unwrap();
        refusals += 1;
    }
    assert_eq!(refusals, 6, "each name, and each variable by its own");

    // A hard link has the entry's numbers by either read of its level. A link tells the two apart: an input that is a link to the record has the record's numbers only where the link is followed, and an input whose own entry, a link, also stands at the record's name has them only where it is not.
    let record = held.join(RECORD);
    std::fs::write(&record, "an earlier run's\n").unwrap();
    let followed = outside.path().join("followed");
    std::os::unix::fs::symlink(&record, &followed).unwrap();
    let through = Inputs {
        workload: followed,
        ..given.clone()
    };
    let refused = Some("KESTRIKE_CELL_WORKLOAD");
    assert_eq!(aliased_input(&var, &through, held), refused, "followed");
    std::fs::remove_file(&record).unwrap();
    assert_eq!(aliased_input(&var, &through, held), None, "to nothing");
    let link = outside.path().join("link");
    std::os::unix::fs::symlink(&given.wc_manifest, &link).unwrap();
    std::fs::hard_link(&link, &record).unwrap();
    let itself = Inputs {
        workload: link,
        ..given.clone()
    };
    assert_eq!(aliased_input(&var, &itself, held), refused, "not followed");
    std::fs::remove_file(&record).unwrap();
    assert_eq!(aliased_input(&var, &itself, held), None, "the link alone");

    let missing = Inputs {
        workload: outside.path().join("no-file"),
        ..given.clone()
    };
    std::fs::write(held.join(RECORD), "an earlier run's\n").unwrap();
    assert_eq!(
        aliased_input(&var, &missing, held),
        None,
        "nothing at the path"
    );
    let unread = outside.path().join("workload.json").join("below-a-file");
    assert_eq!(
        aliased_input(&var, &given, &unread),
        Some("KESTRIKE_CELL_STATE"),
        "a name that cannot be read"
    );
}

/// `asked_within` calls `ask` at least once. It sleeps for 1 ms before each retry and returns the latest answer when `transient` is false or elapsed time reaches `bound`.
pub(super) fn asked_within<T>(
    bound: std::time::Duration,
    ask: impl FnMut() -> T,
    transient: impl Fn(&T) -> bool,
) -> T {
    let asked = std::time::Instant::now();
    let pause = || std::thread::sleep(std::time::Duration::from_millis(1));
    asked_within_by(bound, ask, transient, || asked.elapsed(), pause)
}

/// `asked_within_by` calls `ask` at least once and returns the answer at once when `transient` is false. For each transient answer it calls `elapsed` once and returns that answer if the reading reaches `bound`; otherwise it calls `pause` once before it asks again.
fn asked_within_by<T>(
    bound: std::time::Duration,
    mut ask: impl FnMut() -> T,
    transient: impl Fn(&T) -> bool,
    mut elapsed: impl FnMut() -> std::time::Duration,
    mut pause: impl FnMut(),
) -> T {
    loop {
        let answer = ask();
        if !transient(&answer) || elapsed() >= bound {
            return answer;
        }
        pause();
    }
}

/// [`asked_within`] under a bound of ten seconds: the bound waits out a child process that another case of this test process started and that keeps its inherited copy of a released lock's descriptor until its `exec` ([`LOCK_BUSY`]).
pub(super) fn once_free<T>(ask: impl FnMut() -> T, transient: impl Fn(&T) -> bool) -> T {
    asked_within(std::time::Duration::from_secs(10), ask, transient)
}

fn would_block<T>(taken: &std::io::Result<T>) -> bool {
    taken
        .as_ref()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::WouldBlock)
}

/// The 10 ms clock steps make call counts independent of scheduling. With the real clock, each retry requires at least 1 ms of sleep, so `asked_within` calls `ask` at most four times for a 3 ms bound. A scheduling delay can exhaust the bound before the first retry.
#[test]
fn a_transient_answer_is_asked_again_behind_a_pause_until_another_answer_or_the_bound() {
    use std::time::{Duration, Instant};
    let (asks, pauses, readings) = (Cell::new(0u32), Cell::new(0u32), Cell::new(0u32));
    let nth = || {
        asks.set(asks.get() + 1);
        asks.get()
    };
    let pause = || pauses.set(pauses.get() + 1);
    let stepped = || {
        readings.set(readings.get() + 1);
        Duration::from_millis(10) * readings.get()
    };
    let counted = || (asks.take(), pauses.take(), readings.take());
    let far = Duration::from_secs(10);

    let third = asked_within_by(far, nth, |ask| *ask < 3, stepped, pause);
    assert_eq!((third, counted()), (3, (3, 2, 2)), "the first other answer");
    let first = asked_within_by(far, nth, |_| false, stepped, pause);
    assert_eq!((first, counted()), (1, (1, 0, 0)), "not transient");
    let last = asked_within_by(Duration::from_millis(35), nth, |_| true, stepped, pause);
    assert_eq!(
        (last, counted()),
        (4, (4, 3, 4)),
        "a reading past the bound"
    );
    let last = asked_within_by(Duration::from_millis(30), nth, |_| true, stepped, pause);
    assert_eq!((last, counted()), (3, (3, 2, 3)), "a reading at the bound");
    let last = asked_within_by(Duration::ZERO, nth, |_| true, || Duration::ZERO, pause);
    assert_eq!((last, counted()), (1, (1, 0, 0)), "the bound has passed");

    assert_eq!(asked_within(far, nth, |_| false), 1);
    assert_eq!(asks.take(), 1, "an answer that is not transient");
    assert_eq!(asked_within(Duration::ZERO, nth, |_| true), 1);
    assert_eq!(asks.take(), 1, "one ask where the bound has passed");
    let bound = Duration::from_millis(3);
    let began = Instant::now();
    let last = asked_within(bound, nth, |_| true);
    let took = began.elapsed();
    assert_eq!(last, asks.take(), "the answer of the last ask");
    assert!(took >= bound, "{took:?}");
    assert!((1..=4).contains(&last), "{last} asks in {took:?}");
}

/// `acquired_once_free` retries only `WouldBlock`. A lock attempt beneath a regular file produces a different error, which `acquired_once_free` returns on the first attempt.
#[test]
fn an_owner_lock_s_error_of_another_kind_than_would_block_is_not_asked_again() {
    let dir = Dir::new();
    let file = dir.path().join("a-file");
    std::fs::write(&file, "").unwrap();
    let attempts = Cell::new(0u32);
    let refused = acquired_attempting(&file, || attempts.set(attempts.get() + 1)).map(drop);
    let kind = refused.map_err(|error| error.kind());
    assert!(kind.is_err(), "premise: no lock below a regular file");
    assert_ne!(kind, Err(std::io::ErrorKind::WouldBlock));
    assert_eq!(attempts.get(), 1, "the first attempt's error is returned");
}

/// `once_free` with `lock_busy` retries an admission while another descriptor holds the owner lock, and asks once when the refusal is `GUARDED_ELSEWHERE`.
#[test]
fn an_admission_is_asked_again_for_a_held_owner_lock_and_once_for_a_final_refusal() {
    use super::measure::GUARDED_ELSEWHERE;
    let (state, other, apart) = (Dir::new(), Dir::new(), Dir::new());
    let given = inputs(state.path(), false);
    let (base, user) = (given.base(), owner(state.path()));
    let probe = |_: &OwnerLock| Ok(probed(&given));
    let asks = Cell::new(0u32);
    let holder = OwnerLock::acquire(state.path()).expect("another holder's owner lock");
    let holder = Cell::new(Some(holder));
    let admission = || {
        asks.set(asks.get() + 1);
        let entry = admitted_held(&base, user, probe).map(drop);
        drop(holder.take());
        entry
    };
    let entry = once_free(admission, lock_busy);
    assert_eq!(entry, Ok(()), "admitted once the holder has ended");
    assert!(asks.take() >= 2, "asked again behind the held lock");

    let free = inputs(apart.path(), false).base();
    let elsewhere = || {
        asks.set(asks.get() + 1);
        let guard = AdmittedDir::at(other.path()).expect("a guard on another directory");
        guard.admitting(&free, user, probe).map(drop)
    };
    let refused = once_free(elsewhere, lock_busy);
    assert_eq!(refused, Err(GUARDED_ELSEWHERE.to_owned()));
    assert_eq!(asks.take(), 1, "a final refusal is asked once");
}

/// The cell returns `LOCK_BUSY` when another descriptor holds the state directory's owner lock. Tests retry admission because a child process can retain an inherited lock descriptor until `exec` after the parent closes its copy.
pub(super) const LOCK_BUSY: &str = "KESTRIKE_CELL_STATE: the owner lock: WouldBlock";

/// Whether `entry` is a refusal with the exact words of [`LOCK_BUSY`]: it holds for those words alone, and for no other refusal and no admission.
pub(super) fn lock_busy<T>(entry: &Result<T, String>) -> bool {
    entry.as_ref().is_err_and(|held| held == LOCK_BUSY)
}

/// The admission retry contract depends on the cell's exact `LOCK_BUSY` diagnostic: other errors that mention the owner lock end the retry loop.
#[test]
fn the_owner_lock_s_refusal_is_asked_again_only_where_another_descriptor_holds_the_lock() {
    use super::measure::{CLAIM_UNREAD, GUARDED_ELSEWHERE};
    let (state, other, apart) = (Dir::new(), Dir::new(), Dir::new());
    let given = inputs(state.path(), false);
    let (base, user) = (given.base(), owner(state.path()));
    let probes = Cell::new(0u32);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&given))
    };
    let holder = OwnerLock::acquire(state.path()).expect("another holder's owner lock");
    let held = admitted_held(&base, user, probe).map(drop);
    drop(holder);
    assert_eq!(held, Err(LOCK_BUSY.to_owned()), "the cell's words");
    assert!(lock_busy(&held));
    let free = inputs(apart.path(), false).base();
    let elsewhere = AdmittedDir::at(other.path()).expect("a guard on another directory");
    let guarded = elsewhere.admitting(&free, user, probe).map(drop);
    assert_eq!(guarded, Err(GUARDED_ELSEWHERE.to_owned()));
    assert!(!lock_busy(&guarded), "{GUARDED_ELSEWHERE}");
    assert_eq!(probes.get(), 0, "premise: no probe was reached");
    let finals = [
        IDENTITY_ELSEWHERE.to_owned(),
        format!("{CLAIM_UNREAD}: NotADirectory"),
        LOCK_BUSY.replace("WouldBlock", "PermissionDenied"),
        format!("{LOCK_BUSY}; {IDENTITY_ELSEWHERE}"),
    ];
    for last in finals {
        assert!(last.contains("the owner lock"), "premise: {last}");
        assert!(!lock_busy(&Err::<(), _>(last.clone())), "{last}");
    }
    assert!(!lock_busy(&Ok::<_, String>(())));
}

/// The input checks retry admission on `LOCK_BUSY` for up to ten seconds because a child process can retain an inherited owner-lock descriptor until `exec`.
fn probing_once_free(
    given: &Inputs,
    refused: &Cell<Option<&'static str>>,
    device: impl Fn(&OwnerLock) -> Result<Device, String> + Copy,
) -> Result<Admission, String> {
    device_dir_listed();
    let admission = || {
        let probe = probing(&unset, given, refused, device);
        admitted_held(&given.base(), owner(&given.state), probe)
    };
    once_free(admission, lock_busy)
}

/// An external hard link can pass path checks while sharing a device and inode with the claim mark, the identity record or another entry that `aliased_input` compares, each also at its `.tmp` name. Under the owner lock, `probing` uses `aliased_input` to identify the input variable and reject admission before the device read, with a hard link at the claim mark's name as with one at the owner file's, preserving the entry and the input's bytes.
#[test]
fn an_input_that_is_the_claim_mark_s_entry_by_device_and_inode_is_refused_inside_the_probe() {
    use super::super::cell::binding::HANDOFF;
    use super::super::cell::record::IDENTITY;
    use super::super::cell::state::{OWNER, SCOPE};
    use super::measure::aliased_input;
    device_dir_listed();
    let (state, clear, outside) = (Dir::new(), Dir::new(), Dir::new());
    let input = outside.path().join("workload.json");
    std::fs::write(&input, "an operator's input\n").unwrap();
    let free = inputs(state.path(), false);
    let given = Inputs {
        workload: input.clone(),
        ..free.clone()
    };
    let by_path = || reserved_input(&unset, &given).or_else(|| colliding_input(&unset, &given));
    let held = state.path();
    let read = Cell::new(0u32);
    let device = |_: &OwnerLock| {
        read.set(read.get() + 1);
        Ok(probed(&free))
    };

    let unreserved = Inputs {
        state: clear.path().to_owned(),
        ..given.clone()
    };
    let refused = Cell::new(None);
    let probe = probing(&unset, &unreserved, &refused, device);
    let entry = admitted_held(&unreserved.base(), owner(clear.path()), probe);
    assert!(entry.is_ok(), "{:?}", entry.err());
    assert_eq!(
        (refused.get(), read.get()),
        (None, 1),
        "an unreserved input"
    );
    drop(entry);

    let mark = format!("{IDENTITY}.tmp");
    let mappings = crate::bind::MAPPINGS_NAME;
    let staged = format!("{mappings}.tmp");
    let added = ["cell-unstopped", OWNER, SCOPE, HANDOFF, "cell-discard"];
    let added_staging = added.map(|name| format!("{name}.tmp"));
    let first = [IDENTITY, mark.as_str(), mappings, staged.as_str()];
    let rows = (first.into_iter().chain(added)).chain(added_staging.iter().map(String::as_str));
    let mut refusals = 0;
    for name in rows {
        let entry = held.join(name);
        std::fs::write(&entry, "a cut claim's\n").unwrap();
        assert_eq!(aliased_input(&unset, &given, held), None, "a file: {name}");
        std::fs::remove_file(&entry).unwrap();
        std::fs::hard_link(&input, &entry).unwrap();
        assert_eq!(by_path(), None, "premise: both checks by path pass: {name}");
        assert_eq!(
            aliased_input(&unset, &given, held),
            Some("KESTRIKE_CELL_WORKLOAD"),
            "{name}"
        );
        std::fs::remove_file(&entry).unwrap();
        refusals += 1;
    }
    assert_eq!(refusals, 14, "each name and its staging name");

    let names = |all: &[Entry]| -> Vec<PathBuf> {
        all.iter()
            .map(|(name, ..)| name.clone())
            .filter(|name| !name.to_string_lossy().contains("lock"))
            .collect()
    };
    for name in [mark.as_str(), OWNER] {
        let marked = held.join(name);
        std::fs::hard_link(&input, &marked).unwrap();
        let before = entries(held);
        let refused = Cell::new(None);
        let entry = probing_once_free(&given, &refused, device);
        assert!(entry.is_err(), "refused at the probe: {name}");
        assert_eq!(refused.get(), Some("KESTRIKE_CELL_WORKLOAD"), "{name}");
        assert_eq!(read.get(), 1, "the device is not read again: {name}");
        for kept in [&marked, &input] {
            let bytes = std::fs::read_to_string(kept).unwrap();
            assert_eq!(bytes, "an operator's input\n", "{}", kept.display());
        }
        let after = entries(held);
        assert_eq!(names(&after), names(&before), "no entry changed: {name}");
        std::fs::remove_file(&marked).unwrap();
    }

    let source = include_str!("measure.rs");
    let wrapped = source.split("\npub(super) fn probing<").nth(1);
    let wrapped = wrapped.expect("the probe").split("\n}\n").next().unwrap();
    let steps = [
        "let by_numbers = || aliased_input(var, inputs, &binding::held_state(lock));",
        "match held_input(var, inputs, lock).or_else(by_numbers) {",
        "None => probe(lock),",
    ];
    for step in steps {
        assert_eq!(wrapped.matches(step).count(), 1, "{step}");
    }
    let places = steps.map(|step| wrapped.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
    assert_eq!(wrapped.matches("probe(lock)").count(), 1, "one read");
}

/// The cell's release clears a handoff directory that an earlier run left by unlinking its three entries. An input that shares a device and inode with one of them is refused by its variable, also where the checks by path pass it; another file at each name and a regular file at the directory's name refuse nothing. The three names are held to the cell's own list by the cell's source.
#[test]
fn an_input_that_is_an_entry_of_the_handoff_directory_by_device_and_inode_is_refused() {
    use super::super::cell::binding::HANDOFF;
    use super::measure::aliased_input;
    device_dir_listed();
    let source = include_str!("../cell/binding.rs");
    let listed =
        "const HANDOFF_ENTRIES: [&CStr; 3] = [c\"mappings\", c\"mappings.tmp\", c\"bind.lock\"];";
    assert_eq!(
        source.matches(listed).count(),
        1,
        "the cell's three entries"
    );
    let (state, outside) = (Dir::new(), Dir::new());
    let input = outside.path().join("workload.json");
    std::fs::write(&input, "an operator's input\n").unwrap();
    let given = Inputs {
        workload: input.clone(),
        ..inputs(state.path(), false)
    };
    let by_path = || reserved_input(&unset, &given).or_else(|| colliding_input(&unset, &given));
    let held = state.path();
    let handed = held.join(HANDOFF);
    std::fs::create_dir(&handed).unwrap();
    assert_eq!(aliased_input(&unset, &given, held), None, "no entry");
    for name in ["mappings", "mappings.tmp", "bind.lock"] {
        let entry = handed.join(name);
        std::fs::write(&entry, "an earlier release's\n").unwrap();
        assert_eq!(aliased_input(&unset, &given, held), None, "a file: {name}");
        std::fs::remove_file(&entry).unwrap();
        std::fs::hard_link(&input, &entry).unwrap();
        assert_eq!(by_path(), None, "premise: both checks by path pass: {name}");
        assert_eq!(
            aliased_input(&unset, &given, held),
            Some("KESTRIKE_CELL_WORKLOAD"),
            "{name}"
        );
        let kept = std::fs::read_to_string(&input).unwrap();
        assert_eq!(kept, "an operator's input\n", "the input stays: {name}");
        std::fs::remove_file(&entry).unwrap();
    }
    std::fs::remove_dir(&handed).unwrap();
    std::fs::write(&handed, "no directory\n").unwrap();
    assert_eq!(
        aliased_input(&unset, &given, held),
        None,
        "a regular file at the directory's name"
    );
}

/// An input below a reserved directory is refused by that directory's numbers. The store's cleanup unlinks the records of the soak store and of its kept and removed forms, and the release clears a handoff directory, so a workload file inside one of them, at its first level or deeper, is refused by its variable: by the directory's name, and through a link to the state directory, which is another spelling of the same levels. The comparison holds from both sides: below a directory beside the store, whose name the cell does not reserve, and below any other directory of the state directory, the same file is admitted. Inside the admission's probe the input in the store is refused with the device unread and every entry of the store as it stood, and the input below the other directory is admitted with one read of the device.
#[test]
fn an_input_below_a_reserved_directory_is_refused_by_the_directory_s_numbers_ahead_of_the_probe() {
    use super::super::cell::binding::HANDOFF;
    use super::measure::aliased_input;
    use std::os::unix::fs::{PermissionsExt, symlink};
    device_dir_listed();
    let (state, outside) = (Dir::new(), Dir::new());
    let held = state.path();
    let store = crate::soak::STORE_DIR;
    let private = |dir: &Path| {
        std::fs::create_dir(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    let record = |dir: &Path, name: &str| {
        let path = dir.join(name);
        std::fs::write(&path, "a workload\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        path
    };
    let free = inputs(held, false);
    let at = |workload: PathBuf| Inputs {
        workload,
        ..free.clone()
    };
    let alias = outside.path().join("alias");
    symlink(held, &alias).unwrap();
    let forms = ["", ".kept", ".removed", ".tmp"].map(|form| format!("{store}{form}"));
    let reserved = forms.iter().map(String::as_str).chain([HANDOFF]);
    let mut refusals = 0;
    for name in reserved {
        let dir = held.join(name);
        private(&dir);
        private(&dir.join("shard-1"));
        record(&dir, "watermark");
        record(&dir.join("shard-1"), "record");
        for below in ["watermark", "shard-1/record"] {
            for spelled in [held, alias.as_path()] {
                let given = at(spelled.join(name).join(below));
                let refused = aliased_input(&unset, &given, held);
                assert_eq!(refused, Some("KESTRIKE_CELL_WORKLOAD"), "{name}/{below}");
                refusals += 1;
            }
        }
    }
    assert_eq!(refusals, 20, "each directory, both levels, both spellings");
    for name in [format!("{store}-notes"), "plain".to_owned()] {
        let dir = held.join(&name);
        private(&dir);
        let beside = at(record(&dir, "watermark"));
        assert_eq!(aliased_input(&unset, &beside, held), None, "{name}");
    }

    let read = Cell::new(0u32);
    let device = |_: &OwnerLock| {
        read.set(read.get() + 1);
        Ok(probed(&free))
    };
    let stored = entries(&held.join(store));
    let given = at(alias.join(store).join("watermark"));
    let refused = Cell::new(None);
    let entry = probing_once_free(&given, &refused, device);
    assert!(entry.is_err(), "the admission is refused at its probe");
    assert_eq!(refused.get(), Some("KESTRIKE_CELL_WORKLOAD"));
    assert_eq!(read.get(), 0, "the device is not read");
    assert!(entries(&held.join(store)) == stored, "the store's entries");
    drop(entry);
    let given = at(held.join("plain").join("watermark"));
    let refused = Cell::new(None);
    let entry = probing_once_free(&given, &refused, device);
    assert!(entry.is_ok(), "{:?}", entry.err());
    assert_eq!((refused.get(), read.get()), (None, 1), "not reserved");
}

/// An input reached through a link at a staging name is refused by the link's numbers. The retirement and the publication unlink and rename over the entry at a staging name, so an input whose path leads through a link there is refused by its variable, though the input's own numbers are no reserved entry's: the same file by a path that leads through no reserved entry is admitted. A link outside the state directory that leads through the staging link is refused as well.
#[test]
fn an_input_reached_through_a_link_at_a_staging_name_is_refused_by_the_link_s_numbers() {
    use super::super::cell::record::{RECORD, SAMPLES};
    use super::measure::aliased_input;
    use std::os::unix::fs::symlink;
    device_dir_listed();
    let (state, outside) = (Dir::new(), Dir::new());
    let held = state.path();
    let real = outside.path().join("real");
    std::fs::create_dir(&real).unwrap();
    std::fs::write(real.join("workload.json"), "an operator's input\n").unwrap();
    let free = inputs(held, false);
    let at = |workload: PathBuf| Inputs {
        workload,
        ..free.clone()
    };
    let direct = at(real.join("workload.json"));
    let way = outside.path().join("way");
    let mut refusals = 0;
    for name in [RECORD, SAMPLES, CAPTURE_SAMPLES] {
        let staging = held.join(format!("{name}.tmp"));
        symlink(&real, &staging).unwrap();
        let through = staging.join("workload.json");
        symlink(&through, &way).unwrap();
        for path in [through, way.clone()] {
            let refused = aliased_input(&unset, &at(path), held);
            assert_eq!(refused, Some("KESTRIKE_CELL_WORKLOAD"), "{name}");
            refusals += 1;
        }
        assert_eq!(aliased_input(&unset, &direct, held), None, "{name}");
        std::fs::remove_file(&staging).unwrap();
        std::fs::remove_file(&way).unwrap();
    }
    assert_eq!(refusals, 6, "each staging name, by both paths");
    let kept = std::fs::read_to_string(real.join("workload.json")).unwrap();
    assert_eq!(kept, "an operator's input\n");
}

/// An input given through a second name of a link that is a reserved entry is refused inside the probe. A link at the capture samples' staging name leads to a directory that holds the workload file, and the publication of the capture samples unlinks the entry at that name as its staging file. A hard link of the link itself, outside the state directory, is a second name of that entry, as a name that the directory folds onto the staging name is. Both checks by path pass an input given through it, since no level of its path is spelled in the state directory, and the level of the link has the numbers of the reserved entry: the run is refused by the input's variable with the device unread, and the link stands at both names. An input through a link that is no reserved entry is admitted with one read of the device.
#[test]
fn an_input_through_a_second_name_of_a_link_at_a_staging_name_is_refused_inside_the_probe() {
    use super::measure::aliased_input;
    use std::os::unix::fs::{MetadataExt, symlink};
    device_dir_listed();
    let (state, outside) = (Dir::new(), Dir::new());
    let held = state.path();
    let real = outside.path().join("real");
    std::fs::create_dir(&real).unwrap();
    std::fs::write(real.join("workload.json"), "an operator's input\n").unwrap();
    let staging = held.join(format!("{CAPTURE_SAMPLES}.tmp"));
    symlink(&real, &staging).unwrap();
    let (second, plain) = (outside.path().join("second"), outside.path().join("plain"));
    std::fs::hard_link(&staging, &second).unwrap();
    symlink(&real, &plain).unwrap();
    let entry = |path: &Path| {
        let entry = std::fs::symlink_metadata(path).unwrap();
        (entry.dev(), entry.ino(), entry.is_symlink())
    };
    assert_eq!(entry(&second), entry(&staging), "premise: one entry");
    assert!(entry(&second).2, "premise: the entry is the link itself");
    assert!(entry(&plain) != entry(&staging), "premise: another link");
    let free = inputs(held, false);
    let through = |link: &Path| Inputs {
        workload: link.join("workload.json"),
        ..free.clone()
    };
    let given = through(&second);
    let by_path = reserved_input(&unset, &given).or_else(|| colliding_input(&unset, &given));
    assert_eq!(by_path, None, "premise: both checks by path pass");
    let refused = aliased_input(&unset, &given, held);
    assert_eq!(refused, Some("KESTRIKE_CELL_WORKLOAD"), "the link's level");

    let read = Cell::new(0u32);
    let device = |_: &OwnerLock| {
        read.set(read.get() + 1);
        Ok(probed(&free))
    };
    let refused = Cell::new(None);
    let admission = probing_once_free(&given, &refused, device);
    assert!(admission.is_err(), "the admission is refused at its probe");
    assert_eq!(refused.get(), Some("KESTRIKE_CELL_WORKLOAD"));
    assert_eq!(read.get(), 0, "the device is not read");
    assert_eq!(entry(&staging), entry(&second), "the link stands");
    assert_eq!(std::fs::read_link(&staging).unwrap(), real);
    drop(admission);
    let given = through(&plain);
    let refused = Cell::new(None);
    let admission = probing_once_free(&given, &refused, device);
    assert!(admission.is_ok(), "{:?}", admission.err());
    assert_eq!((refused.get(), read.get()), (None, 1), "another link");
}

/// An input that is an entry of the cell's device directory is refused by its variable. That directory holds the authorization of each device's warm open, which the zeroing retires for the run's device, so every entry of its listing is reserved: the authorization file given as an input, and a hard link of it outside the directory. An input that is another file is admitted, and so is every input where no device directory stands. A device directory that cannot be listed refuses the run by the state's variable. The run's own check names the cell's device directory.
#[test]
fn an_input_that_is_an_entry_of_the_device_directory_is_refused() {
    use super::super::cell::owner::entry;
    use super::measure::aliased_beside;
    let (state, device, outside) = (Dir::new(), Dir::new(), Dir::new());
    let held = state.path();
    let authorization = device.path().join(entry("vol0abc"));
    std::fs::write(&authorization, "an authorization\n").unwrap();
    let linked = outside.path().join("linked.json");
    std::fs::hard_link(&authorization, &linked).unwrap();
    let other = outside.path().join("other.json");
    std::fs::write(&other, "an operator's input\n").unwrap();
    let free = inputs(held, false);
    let beside = |workload: &Path, device: &Path| {
        let given = Inputs {
            workload: workload.to_owned(),
            ..free.clone()
        };
        aliased_beside(&unset, &given, held, device)
    };
    let refused = Some("KESTRIKE_CELL_WORKLOAD");
    assert_eq!(beside(&authorization, device.path()), refused, "the file");
    assert_eq!(beside(&linked, device.path()), refused, "a hard link of it");
    assert_eq!(beside(&other, device.path()), None, "another file");
    let absent = outside.path().join("no-directory");
    assert_eq!(beside(&linked, &absent), None, "no device directory");
    assert_eq!(
        beside(&other, &other),
        Some("KESTRIKE_CELL_STATE"),
        "a device directory that cannot be listed"
    );
    let kept = std::fs::read_to_string(&authorization).unwrap();
    assert_eq!(kept, "an authorization\n", "the file stays");
    let source = include_str!("measure.rs");
    let own = source.split("\npub(super) fn aliased_input(").nth(1);
    let own = own.expect("the run's check").split("\n}\n").next().unwrap();
    for step in [
        "let device = Path::new(super::super::cell::device::DEVICE_DIR);",
        "aliased_beside(var, inputs, held, device)",
    ] {
        assert_eq!(own.matches(step).count(), 1, "{step}");
    }
}

/// Canonicalization follows the text of a removed directory's descriptor link outside the state directory, but kernel lookup of `/proc/self/fd/<fd>/..` reaches the state directory. `aliased_beside` uses kernel lookup to check the workload path and its ancestors and treats the staging symlink itself as reserved.
#[test]
fn an_input_below_a_link_whose_text_leads_elsewhere_is_held_by_the_entry_the_lookup_reaches() {
    use super::super::cell::binding::HANDOFF;
    use super::super::cell::record::RECORD;
    use super::measure::aliased_beside;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, symlink};
    let (state, outside) = (Dir::new(), Dir::new());
    let held = state.path();
    std::fs::write(held.join(RECORD), "an earlier run's\n").unwrap();
    let deeper = Path::new(HANDOFF).join("deeper");
    std::fs::create_dir_all(held.join(&deeper)).unwrap();
    std::fs::write(held.join(&deeper).join("workload.json"), "a workload\n").unwrap();
    std::fs::write(held.join("plain"), "an operator's input\n").unwrap();
    let staging = format!("{RECORD}.tmp");
    symlink(held.join("plain"), held.join(&staging)).unwrap();

    let gone = held.join("gone");
    std::fs::create_dir(&gone).unwrap();
    let opened = std::fs::File::open(&gone).unwrap();
    std::fs::remove_dir(&gone).unwrap();
    let link = Path::new("/proc/self/fd").join(opened.as_raw_fd().to_string());
    let text = std::fs::read_link(&link).unwrap();
    let decoy = outside.path().join("decoy");
    std::fs::create_dir(&decoy).unwrap();
    symlink(&decoy, &text).unwrap();
    let above = link.join("..");
    let numbers = |path: &Path| {
        let entry = std::fs::metadata(path).unwrap();
        (entry.dev(), entry.ino())
    };
    assert_eq!(
        std::fs::canonicalize(&above).unwrap(),
        std::fs::canonicalize(outside.path()).unwrap(),
        "premise: the text of the link {} leads outside the state directory",
        text.display()
    );
    assert_eq!(
        numbers(&above),
        numbers(held),
        "premise: the kernel's lookup reaches the state directory"
    );

    let free = inputs(held, false);
    let absent = outside.path().join("no-directory");
    let beside = |below: &Path| {
        let given = Inputs {
            workload: above.join(below),
            ..free.clone()
        };
        aliased_beside(&unset, &given, held, &absent)
    };
    let refused = Some("KESTRIKE_CELL_WORKLOAD");
    assert_eq!(beside(Path::new(RECORD)), refused, "the record");
    let below = deeper.join("workload.json");
    assert_eq!(beside(&below), refused, "below the handoff directory");
    assert_eq!(beside(Path::new(&staging)), refused, "a staging link");
    assert_eq!(beside(Path::new("plain")), None, "a file beside them");
}

/// `reserved_numbers_by` reserves each soak-store marker and its `.tmp` form by device and inode even when the state directory listing is empty. On a case-folding filesystem, `aliased_beside` returns `Some("KESTRIKE_CELL_WORKLOAD")` when the workload path resolves to a staging entry under different capitalization.
#[test]
fn the_store_s_markers_and_their_staging_names_are_looked_up_by_name() {
    use super::measure::{aliased_beside, reserved_numbers_by};
    use std::os::unix::fs::MetadataExt;
    let markers = ["soak-store.retiring", "soak-store.keeping"];
    let source = include_str!("../cell/owner.rs");
    for (constant, name) in ["RETIRING", "KEEPING"].into_iter().zip(markers) {
        let spelled = format!("pub(super) const {constant}: &str = \"{name}\";");
        assert_eq!(source.matches(&spelled).count(), 1, "{spelled}");
    }
    let (state, outside) = (Dir::new(), Dir::new());
    let held = state.path();
    let absent = outside.path().join("no-directory");
    let unlisted = |dir: &Path| std::fs::read_dir(if dir == held { outside.path() } else { dir });
    let staged = markers.map(|name| format!("{name}.tmp"));
    for name in markers.into_iter().chain(staged.iter().map(String::as_str)) {
        let entry = held.join(name);
        std::fs::write(&entry, "7 11\n").unwrap();
        let found = std::fs::symlink_metadata(&entry).unwrap();
        let numbers = reserved_numbers_by(held, &absent, &unlisted).unwrap();
        assert_eq!(
            Vec::from_iter(numbers),
            [(found.dev(), found.ino())],
            "{name}"
        );
        std::fs::remove_file(&entry).unwrap();
    }
    let numbers = reserved_numbers_by(held, &absent, &unlisted).unwrap();
    assert!(numbers.is_empty(), "no entry gives no numbers");

    std::fs::write(held.join("a"), "").unwrap();
    let folds = std::fs::symlink_metadata(held.join("A")).is_ok();
    std::fs::remove_file(held.join("a")).unwrap();
    if folds {
        let input = held.join("SOAK-STORE.retiring.tmp");
        std::fs::write(&input, "an operator's input\n").unwrap();
        let given = Inputs {
            workload: input,
            ..inputs(held, false)
        };
        let refused = aliased_beside(&unset, &given, held, &absent);
        assert_eq!(refused, Some("KESTRIKE_CELL_WORKLOAD"), "another case");
    }
}

/// A workload path can pass both `reserved_input` and `colliding_input` while naming the same file as a store record. Before probing the device, admission rejects a workload whose (device, inode) pair matches a record in the soak store's live, `.kept`, or `.removed` directory. Each store name contributes records only when the entry itself is a directory.
#[test]
fn an_input_that_is_a_hard_link_of_a_record_of_the_store_is_refused_ahead_of_the_probe() {
    use super::measure::aliased_beside;
    use std::os::unix::fs::{PermissionsExt, symlink};
    let (state, outside) = (Dir::new(), Dir::new());
    let held = state.path();
    let store = crate::soak::STORE_DIR;
    let input = outside.path().join("workload.json");
    std::fs::write(&input, "an operator's input\n").unwrap();
    let other = held.parent().unwrap().join("other.json");
    std::fs::write(&other, "another input\n").unwrap();
    let free = inputs(held, false);
    let at = |workload: &Path| Inputs {
        workload: workload.to_owned(),
        ..free.clone()
    };
    let absent = outside.path().join("no-directory");
    let beside = |workload: &Path| aliased_beside(&unset, &at(workload), held, &absent);
    let refused = Some("KESTRIKE_CELL_WORKLOAD");
    let private = |dir: &Path| {
        std::fs::create_dir(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    assert_eq!(beside(&input), None, "no store");
    let forms = ["", ".kept", ".removed"].map(|form| held.join(format!("{store}{form}")));
    for dir in &forms {
        private(dir);
        std::fs::write(dir.join("watermark"), "a record\n").unwrap();
        assert_eq!(beside(&input), None, "another record: {}", dir.display());
        let record = dir.join("shard-1");
        std::fs::hard_link(&input, &record).unwrap();
        let given = at(&input);
        let by_path = reserved_input(&unset, &given).or_else(|| colliding_input(&unset, &given));
        assert_eq!(by_path, None, "premise: both checks by path pass");
        assert_eq!(beside(&input), refused, "a record: {}", dir.display());
        assert_eq!(beside(&other), None, "other numbers: {}", dir.display());
        std::fs::remove_file(&record).unwrap();
    }

    let [live, kept, removed] = &forms;
    let elsewhere = outside.path().join("elsewhere");
    private(&elsewhere);
    std::fs::hard_link(&input, elsewhere.join("shard-1")).unwrap();
    for dir in [kept, removed] {
        std::fs::remove_dir_all(dir).unwrap();
    }
    std::fs::write(kept, "no directory\n").unwrap();
    symlink(&elsewhere, removed).unwrap();
    assert_eq!(beside(&input), None, "a file and a link at a store's name");
    for entry in [kept, removed] {
        std::fs::remove_file(entry).unwrap();
    }

    std::fs::hard_link(&input, live.join("shard-1")).unwrap();
    let stored = entries(live);
    let read = Cell::new(0u32);
    let device = |_: &OwnerLock| {
        read.set(read.get() + 1);
        Ok(probed(&free))
    };
    let named = Cell::new(None);
    let entry = probing_once_free(&at(&input), &named, device);
    assert!(entry.is_err(), "the admission is refused at its probe");
    assert_eq!((named.get(), read.get()), (refused, 0), "the device unread");
    assert!(entries(live) == stored, "the store keeps its records");
    drop(entry);
    let named = Cell::new(None);
    let entry = probing_once_free(&at(&other), &named, device);
    assert!(entry.is_ok(), "{:?}", entry.err());
    assert_eq!((named.get(), read.get()), (None, 1), "other numbers");
}

#[test]
fn the_names_compared_by_device_and_inode_are_the_cell_s_reserved_names_but_three() {
    use super::super::cell::binding::HANDOFF;
    use super::super::cell::record::{IDENTITY, RECORD, SAMPLES};
    use super::super::cell::state::{OWNER, SCOPE};
    use super::super::cell::tools::{MEASURES, TAPE as TOOL_TAPE};
    use super::measure::aliased_input;
    device_dir_listed();
    let source = include_str!("../cell/measure.rs");
    let mut owned = source.split("fn owned(state: &Path, entry: &Path) -> bool {\n");
    let owned = owned.nth(1).expect("the cell's reserved names");
    let listed = owned.split("let own = [").nth(1).expect("the list");
    let listed = listed.split("];").next().unwrap();
    let mark = source.split("const UNSTOPPED: &str = \"").nth(1);
    let mark = mark.expect("the mark's name").split('"').next().unwrap();
    let spelled = [
        ("super::record::RECORD", RECORD),
        ("super::record::SAMPLES", SAMPLES),
        ("super::record::IDENTITY", IDENTITY),
        ("MEASURES", MEASURES),
        ("TAPE", TOOL_TAPE),
        ("UNSTOPPED", mark),
        ("state::OWNER", OWNER),
        ("state::SCOPE", SCOPE),
        ("binding::HANDOFF", HANDOFF),
        ("binding::DISCARD", "cell-discard"),
    ];
    let named = |item: &'static str| match item.strip_prefix('"') {
        Some(quoted) => quoted.strip_suffix('"').expect(item),
        None => match spelled.iter().find(|(spelling, _)| *spelling == item) {
            Some((_, name)) => *name,
            None => panic!("the cell reserves a name this case cannot spell: {item}"),
        },
    };
    let items = listed.split(',').map(str::trim);
    let reserved: Vec<&str> = items.filter(|item| !item.is_empty()).map(named).collect();
    let left_out = [MEASURES, TOOL_TAPE, "bind.lock"];
    for name in [RECORD, "mappings"].into_iter().chain(left_out) {
        assert!(reserved.contains(&name), "{name}: {reserved:?}");
    }

    let (state, outside) = (Dir::new(), Dir::new());
    let input = outside.path().join("workload.json");
    std::fs::write(&input, "an operator's input\n").unwrap();
    let given = Inputs {
        workload: input.clone(),
        ..inputs(state.path(), false)
    };
    let held = state.path();
    assert_eq!(aliased_input(&unset, &given, held), None, "no entry");
    let linked = |name: &str| {
        let entry = held.join(name);
        std::fs::hard_link(&input, &entry).unwrap();
        let refused = aliased_input(&unset, &given, held);
        std::fs::remove_file(&entry).unwrap();
        refused
    };
    for name in reserved {
        let refused = match left_out.contains(&name) {
            true => None,
            false => Some("KESTRIKE_CELL_WORKLOAD"),
        };
        assert_eq!(linked(name), refused, "{name}");
        assert_eq!(linked(&format!("{name}.tmp")), refused, "{name}.tmp");
    }
}

/// For `Unsynced::Elsewhere`, `retired_input` returns `None` even on a path or device-and-inode match, so the `identity-unsynced` cut ends the run.
#[test]
fn the_input_checks_behind_the_admission_leave_a_run_cut_as_identity_unsynced_to_its_cut() {
    use super::super::cell::record::SAMPLES;
    use super::measure::{held_input, retired_input};
    device_dir_listed();
    let (state, outside) = (Dir::new(), Dir::new());
    let input = outside.path().join("workload.json");
    std::fs::write(&input, "an operator's input\n").unwrap();
    let free = inputs(state.path(), false);
    let at_name = Inputs {
        workload: state.path().join(CAPTURE_SAMPLES),
        ..free.clone()
    };
    let linked = Inputs {
        workload: input.clone(),
        ..free.clone()
    };
    let entry = state.path().join(SAMPLES);
    std::fs::hard_link(&input, &entry).unwrap();
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let before = entries(state.path());
    assert_eq!(
        held_input(&unset, &linked, &lock),
        None,
        "premise: the link passes the check by path"
    );
    let lefts = || {
        [
            Unsynced::Nothing,
            Unsynced::Own("the directory's sync".to_owned()),
            Unsynced::Elsewhere("the cell's reason".to_owned()),
        ]
    };
    for (given, how) in [(&at_name, "by path"), (&linked, "by device and inode")] {
        let refused = Some("KESTRIKE_CELL_WORKLOAD");
        let [nothing, own, elsewhere] =
            lefts().map(|left| retired_input(&unset, given, &lock, &left));
        assert_eq!((nothing, own), (refused, refused), "{how}");
        assert_eq!(elsewhere, None, "{how}: the cut stays the run's end");
    }
    for left in lefts() {
        let free = retired_input(&unset, &free, &lock, &left);
        assert_eq!(free, None, "{left:?}");
    }
    assert_eq!(entries(state.path()), before, "every entry as it stood");
    let kept = std::fs::read_to_string(&entry).unwrap();
    assert_eq!(kept, "an operator's input\n", "the link");
}

/// An admitted run removes the capture samples an earlier run left, and leaves an entry at the name that is no regular file where it stands, refusing the run by the name.
#[test]
fn an_earlier_run_s_capture_samples_are_removed_and_another_entry_at_the_name_refuses() {
    let (state, elsewhere) = (Dir::new(), Dir::new());
    let named = state.path().join(CAPTURE_SAMPLES);
    assert_eq!(stale(state.path()), Ok(()), "no entry");
    std::fs::write(&named, "an earlier run's\n").unwrap();
    assert_eq!(stale(state.path()), Ok(()));
    assert!(!named.exists());
    let refused = Err(format!("{CAPTURE_SAMPLES}: no regular file"));
    let file = elsewhere.path().join("workload.json");
    std::fs::write(&file, "{}\n").unwrap();
    std::os::unix::fs::symlink(&file, &named).unwrap();
    assert_eq!(stale(state.path()), refused);
    assert!(named.is_symlink() && file.exists(), "the link stays");
    std::fs::remove_file(&named).unwrap();
    std::fs::create_dir(&named).unwrap();
    assert_eq!(stale(state.path()), refused);
    assert!(named.is_dir());
}

/// The retirement of an earlier run's files takes the capture samples only behind the cell's own retirement, and refuses an entry at their name that is no regular file ahead of every removal. An earlier run's record, samples and capture samples all go. Where the cell refuses its retirement, for an entry at its samples' name that is no regular file, the capture samples stay with the record. Where a directory stands at the capture samples' name, the run is refused by that name with the record and the samples in place. An identity record that the admission left unsynced refuses the run behind a retirement that removed all three, and stands ahead of the retirement's own refusal where there is one.
#[test]
fn an_earlier_run_s_capture_samples_go_only_behind_the_cell_s_retirement() {
    use super::super::cell::record::{RECORD, SAMPLES};
    const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    let names = [RECORD, SAMPLES, CAPTURE_SAMPLES];
    let left = |state: &Dir| names.map(|name| state.path().join(name).exists());
    let earlier = |state: &Dir| {
        for name in names {
            std::fs::write(state.path().join(name), "an earlier run's\n").unwrap();
        }
    };
    let retired = |state: &Dir, unsynced: Option<&str>| {
        let unsynced = unsynced.map_or(Unsynced::Nothing, |why| Unsynced::Own(why.to_owned()));
        retired_earlier(state.path(), BOOT, unsynced, Standing::Stale).1
    };
    let refused = |why: String| Err((why, Standing::Stale));

    let state = Dir::new();
    earlier(&state);
    assert_eq!(retired(&state, None), Ok(()));
    assert_eq!(left(&state), [false; 3]);

    earlier(&state);
    let unsynced = retired(&state, Some("the directory's sync"));
    assert_eq!(
        unsynced,
        refused("identity-unsynced: the directory's sync".to_owned())
    );
    assert_eq!(left(&state), [false; 3], "the retirement ran whole");

    let state = Dir::new();
    earlier(&state);
    std::fs::remove_file(state.path().join(SAMPLES)).unwrap();
    std::fs::create_dir(state.path().join(SAMPLES)).unwrap();
    let no_file = format!("{SAMPLES}: no regular file");
    assert_eq!(retired(&state, None), refused(no_file.clone()));
    assert_eq!(
        left(&state),
        [true; 3],
        "a retirement the cell refused takes no capture samples"
    );
    let both = format!("identity-unsynced: the directory's sync; {no_file}");
    assert_eq!(retired(&state, Some("the directory's sync")), refused(both));
    assert_eq!(left(&state), [true; 3]);

    let state = Dir::new();
    earlier(&state);
    std::fs::remove_file(state.path().join(CAPTURE_SAMPLES)).unwrap();
    std::fs::create_dir(state.path().join(CAPTURE_SAMPLES)).unwrap();
    let capture = format!("{CAPTURE_SAMPLES}: no regular file");
    assert_eq!(retired(&state, None), refused(capture));
    assert_eq!(
        left(&state),
        [true; 3],
        "a refused capture entry leaves the record and the samples"
    );
}

/// The run's final seal leaves an entry at the record's name that the retirement refused. A link or a directory at that name refuses the retirement of an earlier run's files with nothing removed; the run then ends through its final seal, under the owner lock, and the seal writes nothing and removes nothing: the entry stays, the file a link leads to keeps its bytes, and the printed record states the end as unsynced. A regular earlier record is replaced by the run's record, as before.
#[test]
fn the_final_seal_leaves_an_entry_at_the_record_s_name_that_the_retirement_refused() {
    use super::super::cell::record::RECORD;
    const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    let failed = Ended {
        exit: 1,
        measures: Vec::new(),
        record: json!({"cut": format!("{RECORD}: no regular file"), "exit": 1}),
    };
    let sealed = |state: &Dir| {
        let lock = OwnerLock::acquire(state.path()).unwrap();
        let sealed_in = sealing_inputs(&inputs(state.path(), false), Some(&lock));
        let before = entries(state.path());
        let mut out = Vec::new();
        let exit = finished_sealed(&sealed_in, failed.clone(), true, &mut out, || ());
        let kept = entries(state.path()) == before;
        (exit, String::from_utf8(out).unwrap(), kept)
    };
    for kind in ["a link", "a directory"] {
        let (state, elsewhere) = (Dir::new(), Dir::new());
        let (named, target) = (state.path().join(RECORD), elsewhere.path().join("kept"));
        std::fs::write(&target, "another writer's\n").unwrap();
        match kind {
            "a link" => std::os::unix::fs::symlink(&target, &named).unwrap(),
            _ => std::fs::create_dir(&named).unwrap(),
        }
        let (whole, refused) =
            retired_earlier(state.path(), BOOT, Unsynced::Nothing, Standing::None);
        let no_file = format!("{RECORD}: no regular file");
        assert_eq!(refused, Err((no_file, Standing::None)), "{kind}");
        assert!(!whole, "{kind}: a sweep that was refused");
        let (exit, printed, kept) = sealed(&state);
        assert!(kept, "{kind}: the entry and every other stay");
        assert_eq!(exit, 1, "{kind}");
        assert!(printed.contains("\"unsynced\":\"WouldBlock\""), "{printed}");
        let bytes = std::fs::read_to_string(&target).unwrap();
        assert_eq!(bytes, "another writer's\n", "{kind}");
    }

    let state = Dir::new();
    let named = state.path().join(RECORD);
    std::fs::write(&named, "an earlier run's\n").unwrap();
    let (exit, printed, kept) = sealed(&state);
    // The run's end states the member of a delivered output beside what it was handed.
    let mut sealed_record = failed.record.clone();
    sealed_record["undelivered"] = Value::Null;
    let line = format!("{sealed_record}\n");
    assert_eq!(std::fs::read_to_string(&named).unwrap(), line);
    assert!(
        !kept && exit == 1 && !printed.contains("unsynced"),
        "{printed}"
    );
}

/// The reservation holds what it cannot read as taken: an input below a directory this user cannot search is reserved, where the same name below a directory it can search is free. The case returns at once for a user that searches every directory.
#[test]
fn an_input_below_a_level_that_cannot_be_read_is_held_as_reserved() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if std::fs::metadata("/proc/self").unwrap().uid() == 0 {
        return;
    }
    let (state, elsewhere) = (Dir::new(), Dir::new());
    let (open, sealed) = (
        elsewhere.path().join("open"),
        elsewhere.path().join("sealed"),
    );
    for dir in [&open, &sealed] {
        std::fs::create_dir(dir).unwrap();
    }
    let mode = |mode: u32| std::fs::set_permissions(&sealed, PermissionsExt::from_mode(mode));
    mode(0o000).unwrap();
    let unread = std::fs::read_link(sealed.join("input")).map_err(|error| error.kind());
    let held = reserved(state.path(), &sealed.join("input"));
    let free = reserved(state.path(), &open.join("input"));
    mode(0o700).unwrap();
    assert_eq!(unread, Err(std::io::ErrorKind::PermissionDenied), "premise");
    assert!(held, "a level that cannot be read");
    assert!(!free, "the same name below a directory that can");
}

/// The targets file is read to the bound of the cell's input files and as a regular file alone: a file of the bound's length is read whole, one byte more is refused, and a directory and a pipe with no writer are refused with no wait.
#[test]
fn the_targets_file_is_read_bounded_and_as_a_regular_file() {
    let dir = Dir::new();
    let (whole, long) = (dir.path().join("whole"), dir.path().join("long"));
    let bound = usize::try_from(TARGETS_BYTES).unwrap();
    std::fs::write(&whole, vec![b' '; bound]).unwrap();
    std::fs::write(&long, vec![b' '; bound + 1]).unwrap();
    assert_eq!(
        targets_read(&whole).map(|bytes| bytes.len()).ok(),
        Some(bound)
    );
    let refused = Some(std::io::ErrorKind::InvalidData);
    assert_eq!(targets_read(&long).err().map(|error| error.kind()), refused);
    assert_eq!(
        targets_read(dir.path()).err().map(|error| error.kind()),
        refused
    );
    let pipe = dir.path().join("pipe");
    let name = std::ffi::CString::new(pipe.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `mkfifo` reads the NUL-terminated path `name` and keeps no pointer.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "premise: a pipe");
    assert_eq!(targets_read(&pipe).err().map(|error| error.kind()), refused);
    let unread = Inputs {
        targets: Some(pipe),
        ..inputs(dir.path(), false)
    };
    let reason = Judging::of(&unread).err();
    assert_eq!(reason.as_deref(), Some("the targets file: InvalidData"));
}

/// The run's preflight holds its targets file to the workload's kind, ahead of the gate and the bind. A targets file whose root states another kind is refused with both kinds named, with rows and with none, where the arm "none"'s judge would refuse its copy only behind the retirement, the bind and both arms; a file of the workload's kind passes, and so does a run with no targets file. The preflight touches no entry of the state directory: an earlier run's record, samples and capture samples stand as they stood. By the driver's source the preflight stands once, its refusal goes out under the targets' variable, and it stands ahead of the gate, the admission and the retirement.
#[test]
fn a_targets_file_of_another_kind_than_the_workload_s_is_refused_at_the_preflight() {
    use super::super::cell::record::{RECORD, SAMPLES};
    let (state, given) = (Dir::new(), Dir::new());
    let candidate = Inputs {
        targets: Some(given.path().join("targets.json")),
        ..inputs(state.path(), true)
    };
    let targets = candidate.targets.clone().unwrap();
    for name in [RECORD, SAMPLES, CAPTURE_SAMPLES] {
        std::fs::write(state.path().join(name), "an earlier run's\n").unwrap();
    }
    let before = entries(state.path());
    let held = |inputs: &Inputs, kind: &str| {
        let preflight = Judging::of(inputs).and_then(|judging| judging.of_kind(kind));
        preflight.map(|_| ())
    };
    std::fs::write(&targets, TARGETS).unwrap();
    assert_eq!(held(&candidate, "made"), Ok(()), "the workload's kind");
    let refused = held(&candidate, "io2").expect_err("another kind");
    assert_eq!(
        refused,
        "the targets file: its kind \"made\" is not the workload's kind \"io2\""
    );
    std::fs::write(&targets, r#"{"kind": "ebs", "targets": []}"#).unwrap();
    assert!(held(&candidate, "io2").is_err(), "another kind with no row");
    assert_eq!(held(&candidate, "ebs"), Ok(()), "its own kind with no row");
    assert_eq!(entries(state.path()), before, "no entry is retired");
    let plain = inputs(state.path(), false);
    assert_eq!(held(&plain, "io2"), Ok(()), "no targets file");

    let source = include_str!("measure.rs");
    let driver = source.split("\nfn measured(").nth(1).expect("the driver");
    let driver = driver.split("\n}\n").next().unwrap();
    let preflight = "let preflight = Judging::of(&inputs).and_then(|judging| judging.of_kind(&workload.kind));\n    if let Err(reason) = preflight {\n        return usage(&format!(\"KESTRIKE_CELL_TARGETS: {reason}\"));\n    }";
    assert_eq!(driver.matches(preflight).count(), 1, "the preflight");
    assert_eq!(driver.matches("Judging::of(").count(), 1);
    let at = |text: &str| driver.find(text).expect("a step of the driver");
    let steps = [
        at(preflight),
        at("let binder = match gate("),
        at("= entered_with("),
        at("= retired_earlier("),
        at("bind(&device, "),
    ];
    assert!(steps.is_sorted(), "{steps:?}");
}

/// [`resealed`], asked again for up to ten seconds while it takes no lock. A child process that another case of this test process starts holds a copy of each of the process's descriptors until its `exec`, the descriptor of an owner lock this case released among them, and the lock reads as held until then.
fn resealed_once_free(state: &Path, admitted: &AdmittedDir) -> Option<OwnerLock> {
    resealed_free(state, admitted, true)
}

/// [`resealed_once_free`] for a run that retired an earlier run's files at its admission, or one whose retirement was refused, by `retired`. The three names are pinned at this call, and not at an admission as the driver pins them: a case that holds the pin against a later write calls [`resealed_pinned`] with a pin of its own.
fn resealed_free(state: &Path, admitted: &AdmittedDir, retired: bool) -> Option<OwnerLock> {
    let outputs = pinned_now(admitted);
    resealed_pinned(state, admitted, (retired, outputs.as_ref()))
}

fn resealed_pinned(
    state: &Path,
    admitted: &AdmittedDir,
    (retired, outputs): (bool, Option<&super::measure::Outputs>),
) -> Option<OwnerLock> {
    once_free(
        || resealed(state, admitted, (retired, outputs)),
        Option::is_none,
    )
}

pub(in crate::storage::device::spdk::hardware_tests) fn acquired_once_free(
    held: &Path,
) -> std::io::Result<OwnerLock> {
    acquired_attempting(held, || ())
}

fn acquired_attempting(held: &Path, mut attempt: impl FnMut()) -> std::io::Result<OwnerLock> {
    let acquire = || {
        attempt();
        OwnerLock::acquire(held)
    };
    once_free(acquire, would_block)
}

/// The first tuple element distinguishes skipped acquisition (`None`) from acquisition failure (`Some(Err(kind))`); the second holds the lock [`resealed_by`] returns. The helper retries `WouldBlock` while less than ten seconds have elapsed since the first attempt.
fn resealed_behind(
    state: &Path,
    admitted: &AdmittedDir,
    pinned: (bool, Option<&super::measure::Outputs>),
) -> (Option<Result<(), std::io::ErrorKind>>, Option<OwnerLock>) {
    let ended = Cell::new(None);
    let acquire = |held: &Path| {
        let lock = acquired_once_free(held);
        let ended_as = lock.as_ref().map(|_| ()).map_err(std::io::Error::kind);
        ended.set(Some(ended_as));
        lock
    };
    let handed = resealed_by(state, admitted, pinned, acquire);
    (ended.take(), handed)
}

/// A `None` result means the reseal checks refused the reseal under the owner lock. Skipped or failed acquisition triggers the assertion.
fn resealed_taken(
    state: &Path,
    admitted: &AdmittedDir,
    pinned: (bool, Option<&super::measure::Outputs>),
) -> Option<OwnerLock> {
    let (ended, handed) = resealed_behind(state, admitted, pinned);
    assert_eq!(ended, Some(Ok(())), "premise: the owner lock was taken");
    handed
}

fn pinned_now(admitted: &AdmittedDir) -> Option<super::measure::Outputs> {
    let lock = acquired_once_free(&admitted.held()).ok()?;
    super::measure::Outputs::under(&lock).ok()
}

pub(in crate::storage::device::spdk::hardware_tests) fn lifecycle_once_free(
    dir: &Path,
) -> std::io::Result<std::fs::File> {
    use super::super::cell::commands::lifecycle;
    once_free(|| lifecycle(dir), would_block)
}

/// Behind a tenure that released its lock, the run takes the owner lock again through the open descriptor of the directory it was admitted in, and keeps it only where the state directory's name still leads to that directory: another private directory at the name, which a lock by the name would take, gets no lock taken and no entry made in it, and the run is handed no lock. A directory made at the name behind the removal of the admitted one is refused the same way: the open directory keeps the admitted one's numbers from passing to it.
#[test]
fn the_sealing_lock_is_taken_again_only_in_the_admitted_directory() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let state = Dir::new();
    let private = |path: &Path| {
        std::fs::create_dir(path).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    let admitted = AdmittedDir::at(state.path()).unwrap();
    assert!(admitted.identity().is_some());
    let again = resealed_once_free(state.path(), &admitted);
    assert_eq!(again.as_ref().and_then(identity), admitted.identity());
    drop(again);
    let absent = pinned_now(&admitted);
    let pinned = (true, absent.as_ref());
    assert!(absent.is_some(), "premise: the pin of a clean directory");

    // The admitted directory is parked at a name of a directory this case made, which no other entry can hold, with another private directory put at its name. The pair's drop takes both moves back, on an unwind as on a return.
    let (park, second) = (Dir::new(), Dir::new());
    let moved = park.path().join("held");
    let pair = Restored::of(state.path(), second.path(), &moved);
    pair.swap();
    let refused = resealed_taken(state.path(), &admitted, pinned).is_none();
    let made = std::fs::read_dir(state.path()).unwrap().count();
    let plain = OwnerLock::acquire(state.path()).ok();
    let other = plain.as_ref().and_then(identity);
    drop(plain);
    let refused_locked = resealed_taken(state.path(), &admitted, pinned).is_none();
    drop(pair);
    assert!(
        other.is_some() && other != admitted.identity(),
        "premise: the plain lock takes the other directory"
    );
    assert!(
        refused && refused_locked,
        "another directory at the admitted name"
    );
    assert_eq!(made, 0, "no lock file is made in the other directory");
    assert!(
        resealed_once_free(state.path(), &admitted).is_some(),
        "the admitted directory, back at its name"
    );

    std::fs::remove_dir_all(state.path()).unwrap();
    private(state.path());
    let made_again = std::fs::symlink_metadata(state.path()).unwrap();
    let numbers = Some((made_again.dev(), made_again.ino()));
    assert!(
        admitted.identity().is_some() && numbers != admitted.identity(),
        "the admitted directory keeps its numbers while it is held open"
    );
    let (ended, handed) = resealed_behind(state.path(), &admitted, pinned);
    assert!(handed.is_none(), "a directory made again at the name");
    assert_eq!(
        ended,
        Some(Err(std::io::ErrorKind::NotFound)),
        "the removed directory takes no lock file, and no holder refused the lock"
    );
    assert_eq!(std::fs::read_dir(state.path()).unwrap().count(), 0);
}

/// If `state.path()` names a replacement directory during acquisition, `OwnerLock::acquire(held)` creates `bind.lock` in the admitted directory, the replacement directory stays empty, and `resealed_by` returns `None`.
#[test]
fn a_directory_put_at_the_state_s_name_inside_the_seal_gets_no_lock_and_no_lock_file() {
    let state = Dir::new();
    let admitted = AdmittedDir::at(state.path()).unwrap();
    assert!(admitted.identity().is_some(), "premise: the numbers");
    let absent = pinned_now(&admitted);
    assert!(absent.is_some(), "premise: the pin of a clean directory");
    let (park, second) = (Dir::new(), Dir::new());
    let moved = park.path().join("held");
    let pair = Restored::of(state.path(), second.path(), &moved);
    let taken = Cell::new(None);
    let swapped = |held: &Path| {
        pair.swap();
        let lock = acquired_once_free(held);
        taken.set(lock.as_ref().ok().map(identity));
        lock
    };
    let sealed = resealed_by(state.path(), &admitted, (true, absent.as_ref()), swapped);
    let refused = sealed.is_none();
    drop(sealed);
    let other = entries(state.path());
    let parked: Vec<PathBuf> = (entries(&moved).into_iter().map(|entry| entry.0)).collect();
    drop(pair);
    assert_eq!(other, Vec::new(), "no lock file in the other directory");
    assert_eq!(
        taken.take(),
        Some(admitted.identity()),
        "the lock is taken, and in the admitted directory"
    );
    assert!(refused, "the name leads to another directory");
    assert_eq!(parked, [PathBuf::from("bind.lock")], "the lock file");
    assert!(
        resealed_once_free(state.path(), &admitted).is_some(),
        "the admitted directory, back at its name"
    );
}

/// `Swept` holds the state the driver needs to finish the run after releasing the admission lock.
struct Swept {
    guard: AdmittedDir,
    line: String,
    claim: super::measure::Claim,
    outputs: Option<super::measure::Outputs>,
    retired: bool,
    cut: String,
}

/// A directory at `CAPTURE_SAMPLES` causes retirement to fail before any removal. `swept_refused` snapshots the resulting outputs while it still holds the admission lock.
fn swept_refused(state: &Path, inputs: &Inputs) -> Swept {
    use super::super::cell::binding::held_state;
    use super::super::cell::record::{RECORD, SAMPLES, identity as stated};
    for name in [RECORD, SAMPLES] {
        std::fs::write(state.join(name), "an earlier run's\n").unwrap();
    }
    std::fs::create_dir(state.join(CAPTURE_SAMPLES)).unwrap();
    let (base, user) = (inputs.base(), owner(state));
    let entry = entered(&base, user, |_| Ok(probed(inputs)));
    let (guard, Admission { device, lock, left }) = entry.expect("the admission");
    let line = stated(&base, &device.serial, &device.namespace);
    let claim = left.claim(&lock).expect("the claim is read");
    let standing = standing_of(device.step);
    let (retired, earlier) = retired_earlier(&held_state(&lock), &device.boot, left, standing);
    let outputs = super::measure::Outputs::under(&lock).ok();
    drop(lock);
    let (cut, _) = earlier.expect_err("the directory refuses the sweep");
    Swept {
        guard,
        line,
        claim,
        outputs,
        retired,
        cut,
    }
}

fn sealed_behind(inputs: &Inputs, swept: &Swept, custody: Option<&OwnerLock>) -> (bool, i32) {
    use super::measure::{publishing_as, untouched};
    let pinned = untouched(custody, swept.outputs.as_ref());
    let publishing = publishing_as(pinned, swept.retired, &swept.line, &swept.claim);
    let ended = Ended {
        exit: 1,
        measures: Vec::new(),
        record: json!({"cut": swept.cut, "exit": 1}),
    };
    let sealed_in = sealing_inputs(inputs, custody);
    let mut out = Vec::new();
    let exit = finished_sealed(&sealed_in, ended, publishing.is_some(), &mut out, || ());
    (publishing.is_some(), exit)
}

/// A sweep refused at a directory under the capture samples' name leaves the earlier record in place. The run retains its directory guard while a writer publishes another record under the owner lock. The run's reseal returns no lock, and its final seal leaves the writer's record with its inode and bytes.
#[test]
fn a_record_published_in_the_lock_gap_behind_a_refused_sweep_keeps_its_inode_and_bytes() {
    use super::super::cell::record::RECORD;
    use super::measure::{publishing_as, untouched};
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let swept = swept_refused(state.path(), &inputs);
    assert!(!swept.retired, "premise: the sweep was refused");
    assert_eq!(swept.cut, format!("{CAPTURE_SAMPLES}: no regular file"));
    let earlier = entries(state.path());
    let writer = acquired_once_free(state.path()).expect("the writer's owner lock");
    let written = published_as(Some(&writer), RECORD, "another writer's record\n");
    drop(writer);
    assert!(written.is_some(), "premise: the writer's record");
    let before = entries(state.path());
    assert!(before != earlier, "premise: another entry at the name");

    let pinned = (swept.retired, swept.outputs.as_ref());
    let (taken, custody) = resealed_behind(state.path(), &swept.guard, pinned);
    let (published, exit) = sealed_behind(&inputs, &swept, custody.as_ref());
    let sealed = custody.is_some();
    drop(custody);
    assert_eq!(
        entries(state.path()),
        before,
        "the writer's record keeps its inode and bytes"
    );
    assert_eq!(taken, Some(Ok(())), "premise: the owner lock was taken");
    assert!(!sealed && !published, "no lock to seal or publish under");
    assert_eq!(exit, 1);

    let lock = resealed_free(state.path(), &swept.guard, false).expect("a lock in custody");
    let passes = publishing_as(Some(&lock), swept.retired, &swept.line, &swept.claim);
    assert!(passes.is_some(), "premise: the claim and the line pass");
    assert!(untouched(Some(&lock), swept.outputs.as_ref()).is_none());
    let (published, exit) = sealed_behind(&inputs, &swept, Some(&lock));
    drop(lock);
    assert_eq!((published, exit), (false, 1), "in custody");
    assert_eq!(entries(state.path()), before, "in custody: every entry");
}

#[test]
fn an_earlier_record_that_stood_unchanged_behind_a_refused_sweep_is_replaced_by_the_run_s_record() {
    use super::super::cell::record::{RECORD, SAMPLES};
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let swept = swept_refused(state.path(), &inputs);
    assert!(!swept.retired, "premise: the sweep was refused");
    let named = state.path().join(RECORD);
    let earlier = std::fs::read(&named).ok();
    assert_eq!(earlier.as_deref(), Some(b"an earlier run's\n".as_slice()));
    // The intervening lock holder leaves all three output entries unchanged.
    drop(acquired_once_free(state.path()).expect("the other command's owner lock"));

    let pinned = (swept.retired, swept.outputs.as_ref());
    let custody = resealed_pinned(state.path(), &swept.guard, pinned);
    let (published, exit) = sealed_behind(&inputs, &swept, custody.as_ref());
    let sealed = custody.is_some();
    drop(custody);
    assert!(sealed && published, "the lock to seal and publish under");
    assert_eq!(exit, 1);
    let record = std::fs::read_to_string(&named).unwrap();
    let record: Value = serde_json::from_str(&record).expect("the run's record");
    assert_eq!(record["cut"], json!(swept.cut), "the run's record");
    let samples = std::fs::read(state.path().join(SAMPLES)).unwrap();
    assert_eq!(samples, b"an earlier run's\n", "the earlier samples stay");
}

#[test]
fn an_entry_that_changed_at_a_pinned_name_and_an_unread_pin_give_no_lock() {
    use super::super::cell::record::{RECORD, SAMPLES};
    use super::measure::{Outputs, untouched};
    let state = Dir::new();
    let admitted = AdmittedDir::at(state.path()).unwrap();
    let sealed =
        |outputs: Option<&Outputs>| resealed_taken(state.path(), &admitted, (false, outputs));
    for name in [RECORD, SAMPLES, CAPTURE_SAMPLES] {
        let named = state.path().join(name);
        let absent = pinned_now(&admitted);
        let lock = sealed(absent.as_ref()).expect("premise: the name still absent");
        assert!(untouched(Some(&lock), absent.as_ref()).is_some(), "{name}");
        assert!(untouched(Some(&lock), None).is_none(), "{name}: unread");
        drop(lock);
        std::fs::write(&named, "another writer's\n").unwrap();
        let before = entries(state.path());
        assert!(sealed(absent.as_ref()).is_none(), "{name}: an entry since");
        assert!(sealed(None).is_none(), "{name}: an unread pin");
        assert_eq!(entries(state.path()), before, "{name}");

        let stood = pinned_now(&admitted);
        drop(sealed(stood.as_ref()).expect("premise: the entry still pinned"));
        let other = state.path().join("another");
        std::fs::write(&other, "another writer's\n").unwrap();
        std::fs::rename(&other, &named).unwrap();
        assert!(sealed(stood.as_ref()).is_none(), "{name}: another entry");
        let lock = resealed_free(state.path(), &admitted, false).expect("a lock in custody");
        for (what, pin) in [("another entry", &stood), ("an entry since", &absent)] {
            let refused = untouched(Some(&lock), pin.as_ref()).is_none();
            assert!(refused, "{name}: in custody: {what}");
        }
        drop(lock);
        std::fs::remove_file(&named).unwrap();
    }

    let file = state.path().join("a-file");
    std::fs::write(&file, "no directory\n").unwrap();
    assert!(Outputs::read(&file).is_err(), "names below a file");
    assert!(Outputs::read(state.path()).is_ok(), "premise: a directory");
}

/// A link or open descriptor keeps `entry` bound to the same file. `open_on` skips failed metadata lookups but counts a matching descriptor even if the descriptor closes after lookup.
fn open_on(entry: (u64, u64)) -> usize {
    use std::os::unix::fs::MetadataExt;
    let open = std::fs::read_dir("/proc/self/fd").expect("the process's descriptors");
    open.filter_map(|open| std::fs::metadata(open.ok()?.path()).ok())
        .filter(|open| (open.dev(), open.ino()) == entry)
        .count()
}

/// `Outputs` holds one descriptor per pinned entry. The descriptor keeps the inode allocated after unlink, so a replacement at the same path has a different device/inode pair and fails the seal check.
#[test]
fn a_pin_keeps_its_entry_open_and_a_file_made_at_the_removed_name_gives_no_lock() {
    use super::super::cell::record::{RECORD, SAMPLES};
    use super::measure::Outputs;
    use std::os::unix::fs::MetadataExt;
    let state = Dir::new();
    let admitted = AdmittedDir::at(state.path()).unwrap();
    let sealed =
        |outputs: Option<&Outputs>| resealed_taken(state.path(), &admitted, (false, outputs));
    for name in [RECORD, SAMPLES, CAPTURE_SAMPLES] {
        let named = state.path().join(name);
        let made = || {
            std::fs::write(&named, "an earlier run's\n").unwrap();
            let entry = std::fs::symlink_metadata(&named).unwrap();
            (entry.dev(), entry.ino())
        };
        let first = made();
        assert_eq!(open_on(first), 0, "{name}: premise: none ahead of the pin");
        let stood = pinned_now(&admitted);
        assert_eq!(open_on(first), 1, "{name}: the pin's descriptor");
        drop(sealed(stood.as_ref()).expect("premise: the entry still pinned"));
        std::fs::remove_file(&named).unwrap();
        assert_eq!(open_on(first), 1, "{name}: behind the entry's removal");
        let second = made();
        assert_ne!(second, first, "{name}: the numbers stay the pinned entry's");
        let refused = sealed(stood.as_ref()).is_none();
        assert!(refused, "{name}: a file made at the removed name");
        drop(stood);
        std::fs::remove_file(&named).unwrap();
    }
}

#[test]
fn the_driver_pins_its_three_names_behind_the_retirement_and_holds_each_final_lock_to_them() {
    let source = include_str!("measure.rs");
    let driver = source.split("\nfn measured(").nth(1).expect("the driver");
    let driver = driver.split("\n}\n").next().unwrap();
    let pin = "let outputs = Outputs::under(&lock);";
    let consumed = ".and_then(|()| timely(&mut now, limit_us, &device, lock))";
    let reseal = "resealed(&inputs.state, &admitted, (retired, outputs.as_ref()))";
    let held = "let pinned = untouched(sealing.as_ref(), outputs.as_ref());\n    let publishing = publishing_as(pinned, retired, &line, &claim);";
    for text in [pin, consumed, reseal, held] {
        assert_eq!(driver.matches(text).count(), 1, "{text}");
    }
    for call in [
        "Outputs::under(",
        "resealed(",
        "untouched(",
        "publishing_as(",
    ] {
        assert_eq!(driver.matches(call).count(), 1, "{call}");
    }
    let at = |text: &str| driver.find(text).expect("counted above");
    let steps = [
        at("= retired_earlier(&held, "),
        at(pin),
        at(consumed),
        at(reseal),
        at(held),
        at("published_sealed("),
        at("shed_capture("),
        at("finished_sealed("),
    ];
    assert!(steps.is_sorted(), "{steps:?}");

    let seal = source.split("\npub(super) fn resealed_by(").nth(1);
    let seal = seal
        .expect("the seal's lock")
        .split("\n}\n")
        .next()
        .unwrap();
    let given = "let unchanged = outputs.is_some_and(|outputs| outputs.stands(&lock));\n    (here && unchanged && (!retired || unwritten(&lock))).then_some(lock)";
    assert_eq!(seal.matches(given).count(), 1, "the seal's lock");
    assert_eq!(seal.matches(".then_some(lock)").count(), 1);
}

#[test]
fn a_start_between_the_tenure_s_close_and_the_release_is_refused_as_busy() {
    use super::super::cell::commands::lifecycle;
    use super::measure::{released_in, unwound};
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let (base, user) = (inputs.base(), owner(state.path()));
    let entry = entered(&base, user, |_| Ok(probed(&inputs)));
    let (guard, Admission { device, lock, .. }) = entry.expect("the run's entry");
    let (binding, _) = Record::sample().standing(Check::Current).unwrap();
    let (own, _) = Record::sample()
        .swapped("vol0fedcba9876543210", "0000:00:1e.0")
        .standing(Check::Current)
        .unwrap();
    let reused = Device {
        serial: "vol0own".to_owned(),
        step: Binding::Reuse,
        bound: Some(own.clone()),
        ..probed(&inputs)
    };
    // At tenure close, the guard still holds the lifecycle lock through release and hand-back.
    drop(lock);
    let adopted = Cell::new(0u32);
    let start = |cycle: fn(&Path) -> std::io::Result<std::fs::File>| {
        let cycle = cycle(state.path()).map_err(|error| error.kind())?;
        let lock = acquired_once_free(state.path()).map_err(|error| error.kind())?;
        adopted.set(adopted.get() + 1);
        Ok::<_, std::io::ErrorKind>((cycle, lock))
    };
    let binder = Releasing {
        state: state.path().to_owned(),
        asked: Cell::new(0),
        asks: Default::default(),
    };
    let held = (&binder as &dyn Steps, &guard);
    let asked = Err("the binder's release was asked".to_owned());
    let busy = Err(std::io::ErrorKind::WouldBlock);

    let ahead = start(lifecycle).map(drop);
    let released = released_in(&device.serial, Some(&binding), held, u64::MAX);
    let between = start(lifecycle).map(drop);
    let handed = unwound(&reused, Standing::Unrestored, held, u64::MAX);
    let under = (adopted.get(), binder.asked.get());
    guard.cycle_freed();
    let behind = start(lifecycle_once_free).map(drop);
    assert_eq!(ahead, busy, "between the tenure's close and the release");
    assert_eq!(between, busy, "ahead of the hand-back");
    assert_eq!(under, (0, 2), "both ran with no binding adopted");
    let release = (device.serial.clone(), Some(binding));
    let hand_back = ("vol0own".to_owned(), Some(own));
    assert!(release.0 != hand_back.0 && release.1 != hand_back.1);
    let asks = binder.asks.borrow();
    assert_eq!(*asks, [release, hand_back], "each with its own binding");
    assert_eq!((released, handed), (asked.clone(), asked));
    assert_eq!(behind, Ok(()), "behind the release and the hand-back");
    assert_eq!(adopted.get(), 1);
}

#[test]
fn a_run_is_refused_as_busy_where_another_command_holds_the_lifecycle_lock_first() {
    use super::super::cell::commands::lifecycle;
    use super::measure::BUSY;
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let (base, user) = (inputs.base(), owner(state.path()));
    let probes = Cell::new(0);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&inputs))
    };
    let taken = || {
        lifecycle(state.path())
            .map(drop)
            .map_err(|error| error.kind())
    };
    let busy = Err(std::io::ErrorKind::WouldBlock);
    let refusal = format!("KESTRIKE_CELL_STATE: {BUSY}");

    let other = lifecycle(state.path()).expect("another command's lifecycle lock");
    let before = entries(state.path());
    let refused = entered(&base, user, probe).map(|_| ());
    assert_eq!(refused, Err(refusal.clone()));
    assert_eq!(probes.get(), 0, "no owner lock taken and no device read");
    assert_eq!(entries(state.path()), before, "no owner lock file is made");
    drop(other);

    // A parallel case that forks while the refused entry's descriptors are open can keep a copy of the guard or of the lifecycle lock until its child's `exec`: the entry is asked again for either refusal, inside ten seconds.
    let held = |entry: &Result<(AdmittedDir, Admission), String>| {
        entry
            .as_ref()
            .is_err_and(|held| *held == refusal || held.as_str() == HELD_BY_A_RUN)
    };
    let entry = once_free(|| entered(&base, user, probe), held);
    let (guard, Admission { lock, .. }) = entry.expect("behind the other command's end");
    assert_eq!(probes.get(), 1, "premise: the admission calls its probe");
    assert_eq!(taken(), busy, "under the admission's owner lock");
    drop(lock);
    assert_eq!(taken(), busy, "with no owner lock held");
    guard.cycle_freed();
    let freed = lifecycle_once_free(state.path()).map(drop);
    assert!(freed.is_ok(), "freed with the guard still held");
}

/// The entry's refusal of a directory that the state rule refuses, asked again while the guard reads as held. The entry takes its guard ahead of the rule, and a parallel case that forks while an earlier entry's guard is open can keep a copy of that guard until its child's `exec`: the entry then answers [`HELD_BY_A_RUN`] ahead of the rule's refusal. Every other answer is returned at once and as it is, so a caller's comparison with the rule's own words accepts no other refusal.
fn refused_once_free(ask: impl FnMut() -> Result<(), String>) -> Result<(), String> {
    let held = |entry: &Result<(), String>| {
        (entry.as_ref()).is_err_and(|held| held.as_str() == HELD_BY_A_RUN)
    };
    once_free(ask, held)
}

/// The entry holds the guarded directory to the cell's rule of a state directory ahead of the lifecycle lock, whose acquisition makes the lock file. A directory of mode 0755, which the rule refuses, and one that the rule's owner does not own are each refused by the state's variable with the rule's own words, with no probe called, and hold no entry behind the refusal: no lifecycle lock file and no owner lock file. The same directory at mode 0700 is admitted, and the lifecycle lock file then stands in it. Each refused entry is asked again while a copy of an earlier entry's guard reads as held ([`refused_once_free`]), and is held to the rule's own words all the same.
#[test]
fn a_directory_that_the_state_rule_refuses_is_refused_ahead_of_the_lifecycle_lock_and_gains_no_entry()
 {
    use super::super::cell::measure::state_rule;
    use std::os::unix::fs::PermissionsExt;
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let (base, user) = (inputs.base(), owner(state.path()));
    let probes = Cell::new(0);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&inputs))
    };
    let mode = |mode| {
        let open = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(state.path(), open).unwrap();
    };
    let lifecycle = state.path().join("cell-lifecycle.lock");

    mode(0o755);
    let rule = state_rule(state.path(), user).expect_err("premise: the rule refuses mode 0755");
    let before = entries(state.path());
    let refused = refused_once_free(|| entered(&base, user, probe).map(|_| ()));
    assert_eq!(refused, Err(format!("KESTRIKE_CELL_STATE: {rule}")));
    assert_eq!(probes.get(), 0, "no owner lock taken and no device read");
    assert_eq!(entries(state.path()), before, "no lock file is made");
    assert!(!lifecycle.exists(), "no lifecycle lock file");

    mode(0o700);
    let other = user.wrapping_add(1);
    let rule = state_rule(state.path(), other).expect_err("premise: the rule refuses the owner");
    let refused = refused_once_free(|| entered(&base, other, probe).map(|_| ()));
    assert_eq!(refused, Err(format!("KESTRIKE_CELL_STATE: {rule}")));
    assert_eq!(probes.get(), 0, "no owner lock taken and no device read");
    assert_eq!(entries(state.path()), before, "no lock file is made");

    // A parallel case that forks while the refused entries' guard is open can keep a copy of it until its child's `exec`: the entry is asked again for that refusal, inside ten seconds.
    let held = |entry: &Result<(AdmittedDir, Admission), String>| {
        (entry.as_ref()).is_err_and(|held| held.as_str() == HELD_BY_A_RUN)
    };
    let entry = once_free(|| entered(&base, user, probe), held);
    let (_guard, Admission { lock, .. }) = entry.expect("a directory the rule admits");
    assert_eq!(probes.get(), 1, "the admission calls its probe");
    assert!(
        lifecycle.exists(),
        "the lifecycle lock file of an admitted run"
    );
    drop(lock);
}

/// A refused directory's entry holds against a guard that another holder keeps for a moment. The holder here is a second open of the directory with the guard's own lock on it, which stands as a forked child's inherited copy of a released guard stands until its `exec`. One ask of the entry under that lock reads the guard's refusal ahead of the rule's, and the entry asked again through [`refused_once_free`] reads the rule's own words once the holder lets go, with no probe called.
#[test]
fn a_refused_directory_s_entry_is_asked_again_behind_a_guard_that_another_holder_keeps_for_a_moment()
 {
    use super::super::cell::measure::state_rule;
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let (base, user) = (inputs.base(), owner(state.path()));
    let probes = Cell::new(0);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&inputs))
    };
    let other = user.wrapping_add(1);
    let rule = state_rule(state.path(), other).expect_err("premise: the rule refuses the owner");

    let holder = std::fs::File::open(state.path()).expect("the directory opens");
    holder
        .try_lock()
        .expect("the holder takes the guard's lock");
    let at_once = entered(&base, other, probe).map(|_| ());
    assert_eq!(at_once, Err(HELD_BY_A_RUN.to_owned()), "one ask under it");
    let released = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        drop(holder);
    });
    let refused = refused_once_free(|| entered(&base, other, probe).map(|_| ()));
    released.join().expect("the holder lets go");
    assert_eq!(refused, Err(format!("KESTRIKE_CELL_STATE: {rule}")));
    assert_eq!(probes.get(), 0, "no owner lock taken and no device read");
}

/// A symlink retarget can invalidate `Overlap::Apart`. `entered_beside` therefore rechecks the directory opened by the guard and refuses `KESTRIKE_CELL_STATE` on overlap before creating the lifecycle lock file or calling the probe.
#[test]
fn a_guarded_directory_that_overlaps_the_device_directory_is_refused_ahead_of_the_lifecycle_lock() {
    use super::super::cell::owner::{Overlap, overlap};
    use super::measure::entered_beside;
    let refusal = |device: &Path| {
        let device = device.display();
        Err(format!(
            "KESTRIKE_CELL_STATE: the directory the run holds: a directory apart from the device directory {device}: none at, inside or holding it"
        ))
    };
    let probes = Cell::new(0);

    let state = Dir::new();
    let own = inputs(state.path(), false);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&own))
    };
    let before = entries(state.path());
    let user = owner(state.path());
    let refused = entered_beside(&own.base(), user, state.path(), |_| None, probe).map(|_| ());
    assert_eq!(
        refused,
        refusal(state.path()),
        "the device directory itself"
    );
    assert_eq!(entries(state.path()), before, "no lock file is made");

    let (first, second, links) = (Dir::new(), Dir::new(), Dir::new());
    let via = links.path().join("via");
    let led = |to: &Dir| {
        let _ = std::fs::remove_file(&via);
        std::os::unix::fs::symlink(to.path().parent().unwrap(), &via).unwrap();
    };
    led(&first);
    let (given, device) = (inputs(&via.join("state"), false), second.path());
    let apart = overlap(&given.state, device);
    assert_eq!(apart, Overlap::Apart, "premise: the path as given");
    led(&second);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&given))
    };
    let before = entries(device);
    let user = owner(&given.state);
    let refused = entered_beside(&given.base(), user, device, |_| None, probe).map(|_| ());
    assert_eq!(
        refused,
        refusal(device),
        "a path led to the device directory"
    );
    assert_eq!(entries(device), before, "no lock file is made");
    assert_eq!(probes.get(), 0, "no owner lock taken and no device read");
}

#[test]
fn a_guarded_directory_beside_the_device_directory_is_admitted() {
    use super::measure::entered_beside;
    use std::os::unix::fs::DirBuilderExt;
    let state = Dir::new();
    let device = state.path().with_file_name("device");
    let private = std::fs::DirBuilder::new().mode(0o700).create(&device);
    private.expect("a directory beside the state directory");
    let inputs = inputs(state.path(), false);
    let (base, user) = (inputs.base(), owner(state.path()));
    let probes = Cell::new(0);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&inputs))
    };
    let entry = entered_beside(&base, user, &device, |_| None, probe);
    let (_guard, Admission { lock, .. }) = entry.expect("a directory beside the device's");
    assert_eq!(probes.get(), 1, "the admission calls its probe");
    let lifecycle = state.path().join("cell-lifecycle.lock");
    assert!(lifecycle.exists(), "the lifecycle lock file");
    drop(lock);
}

/// Under its guard and ahead of every lock, a run compares its inputs with the entry at the owner lock's name in the guarded directory (`locked_input`). An input that is a second name of a lock file that stands is refused by its variable with no probe called and every entry of the directory as it stood: no lifecycle lock file is made, and the lock file keeps its mode. In a candidate's executor the owner lock's acquisition sets the mode of a lock file it opened to 0600 where that file is a regular file of the expected owner with one link; in the baseline's executor, over the start form of the cell, the acquisition sets no mode on a lock file that stands. Inputs beside the entry are admitted, and so are all where no entry stands at the name.
#[test]
fn an_input_that_is_a_second_name_of_the_owner_lock_s_file_is_refused_ahead_of_every_lock() {
    use super::measure::{entered_beside, locked_input};
    use std::os::unix::fs::PermissionsExt;
    let (state, outside) = (Dir::new(), Dir::new());
    let given = inputs(state.path(), false);
    let user = owner(state.path());
    let device = outside.path().join("no-device-directory");
    let held = state.path();
    assert_eq!(locked_input(&unset, &given, held), None, "no lock file");
    let lock_file = held.join("bind.lock");
    std::fs::write(&lock_file, "").unwrap();
    std::fs::set_permissions(&lock_file, PermissionsExt::from_mode(0o644)).unwrap();
    assert_eq!(locked_input(&unset, &given, held), None, "beside it");
    let second = outside.path().join("workload.json");
    std::fs::hard_link(&lock_file, &second).expect("premise: one file system");
    let linked = Inputs {
        workload: second,
        ..given.clone()
    };
    let by_its_variable = Some("KESTRIKE_CELL_WORKLOAD");
    assert_eq!(locked_input(&unset, &linked, held), by_its_variable);

    let probes = Cell::new(0);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&linked))
    };
    let before = entries(held);
    let unlocked = |held: &Path| locked_input(&unset, &linked, held);
    let entry = entered_beside(&linked.base(), user, &device, unlocked, probe);
    let refused = entry.map(|_| ());
    assert_eq!(refused, Err("KESTRIKE_CELL_WORKLOAD".to_owned()));
    assert_eq!(probes.get(), 0, "no owner lock taken and no device read");
    assert_eq!(
        entries(held),
        before,
        "each entry as it stood, its mode too"
    );

    // A lock file of one name beside the inputs is no input's entry, and the run is admitted.
    let other = Dir::new();
    let beside = inputs(other.path(), false);
    let user = owner(other.path());
    std::fs::write(other.path().join("bind.lock"), "").unwrap();
    let unlocked = |held: &Path| locked_input(&unset, &beside, held);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&beside))
    };
    let entry = entered_beside(&beside.base(), user, &device, unlocked, probe);
    let (_guard, Admission { lock, .. }) = entry.expect("inputs beside the lock file");
    assert_eq!(probes.get(), 1, "the admission calls its probe");
    drop(lock);
}

#[test]
fn the_driver_holds_the_lifecycle_lock_from_ahead_of_its_admission_to_its_release_or_hand_back() {
    let source = include_str!("measure.rs");
    let entry = "let guard = AdmittedDir::at(&base.state)?;\n    // The rule of mode and owner comes ahead of the lifecycle lock, whose acquisition makes the lock file: a directory the rule refuses gains no entry.\n    state_rule(&guard.held().join(\".\"), owner)\n        .map_err(|why| format!(\"KESTRIKE_CELL_STATE: {why}\"))?;\n    held_apart(&guard, device)?;\n    if let Some(name) = unlocked(&guard.held()) {\n        return Err(name.to_owned());\n    }\n    guard.alone()?.admitting(base, owner, probe)\n}";
    assert_eq!(source.matches(entry).count(), 1, "ahead of the admission");
    let through = "let cycle = lifecycle(&self.held()).map_err(";
    assert_eq!(source.matches(through).count(), 1, "the guarded directory");
    assert_eq!(source.matches(".alone()").count(), 1);

    let driver = source.split("\nfn measured(").nth(1).expect("the driver");
    let driver = driver.split("\n}\n").next().unwrap();
    let freed =
        "Err((why, standing)) => unbound(why, standing),\n    };\n    admitted.cycle_freed();";
    assert_eq!(driver.matches(freed).count(), 1, "behind both arms");
    assert_eq!(driver.matches("cycle_freed(").count(), 1);
    let at = |text: &str| driver.find(text).expect("a step of the driver");
    let steps = [
        at("= entered_with("),
        at("bind(&device, "),
        at("tenured("),
        at("released_in(&device.serial, "),
        at("=> unbound(why, standing),"),
        at("admitted.cycle_freed();"),
        at("resealed(&inputs.state, "),
    ];
    assert!(steps.is_sorted(), "{steps:?}");
}

/// Under the lock taken again, the seal is refused where another run wrote in the admitted directory while this run held no owner lock. A run that retired an earlier run's files has published under none of their names, so an entry at the record's, the samples' or the capture samples' name, or a mappings record, is another's. For each of the four the lock is not handed over, the entry stays as it stands, and the lock is free behind the refusal: a reseal of a run whose retirement was refused, with the three names pinned behind the other's write as the case's helper pins them at its call, is held to the entries as pinned and not to the names' absence, and takes the lock at once. In the driver such a run's pin is the one of its admission, so an entry written since refuses its seal as well, which the cases of the pin hold. The clean directory seals as before.
#[test]
fn the_seal_is_refused_where_another_run_s_files_stand_under_the_lock_taken_again() {
    use super::super::cell::binding::mappings_path;
    use super::super::cell::record::{RECORD, SAMPLES};
    let state = Dir::new();
    let admitted = AdmittedDir::at(state.path()).unwrap();
    let numbers = admitted.identity();
    let clean = resealed_once_free(state.path(), &admitted);
    assert_eq!(clean.as_ref().and_then(identity), numbers, "clean");
    assert!(numbers.is_some(), "premise: the directory's numbers");
    drop(clean);
    let absent = pinned_now(&admitted);
    assert!(absent.is_some(), "premise: the pin of a clean directory");
    let named = [RECORD, SAMPLES, CAPTURE_SAMPLES].map(|name| state.path().join(name));
    let written = named.into_iter().chain([mappings_path(state.path())]);
    let mut refusals = 0;
    for entry in written {
        std::fs::write(&entry, "another run's\n").unwrap();
        let before = entries(state.path());
        let refused = resealed_taken(state.path(), &admitted, (true, absent.as_ref())).is_none();
        let unretired = resealed_free(state.path(), &admitted, false);
        assert!(refused, "{}", entry.display());
        assert!(unretired.is_some(), "unretired: {}", entry.display());
        drop(unretired);
        assert_eq!(entries(state.path()), before, "{}", entry.display());
        std::fs::remove_file(&entry).unwrap();
        refusals += 1;
    }
    assert_eq!(refusals, 4, "each of the four entries");
    let again = resealed_once_free(state.path(), &admitted);
    assert!(again.is_some(), "the directory, clean again");
}

/// One run of this entry holds a state directory at a time, and a run the guard refuses takes no owner lock. The first run enters: its guard is taken ahead of its admission and stays to its end, and behind the admission it holds no owner lock, as a run does between two of its steps. A second run that enters the same directory is refused by the state variable's name with its probe never called, and the probe runs under the owner lock: the second run never held it, so the first run's next attempt at the lock takes it. Behind the first run's end the directory admits a run again.
#[test]
fn a_second_run_is_refused_by_the_guard_with_no_owner_lock_taken() {
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let (base, user) = (inputs.base(), owner(state.path()));
    let probes = Cell::new(0);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&inputs))
    };
    // An attempt that another case's child process holds off for a moment, by its copy of a descriptor this case released, is made again.
    let free = |entry: &Result<(AdmittedDir, Admission), String>| match entry {
        Err(held) => {
            held != HELD_BY_A_RUN && held != LOCK_BUSY && !held.ends_with(super::measure::BUSY)
        }
        Ok(_) => true,
    };
    let first = entered(&base, user, probe);
    let (guard, Admission { lock, .. }) = first.expect("the first run");
    assert_eq!(probes.get(), 1, "premise: the admission calls its probe");
    drop(lock);
    let second = entered(&base, user, probe).map(|_| ());
    assert_eq!(second, Err(HELD_BY_A_RUN.to_owned()));
    assert_eq!(probes.get(), 1, "the second run never held the owner lock");
    let next = acquired_once_free(state.path());
    assert!(next.is_ok(), "the first run's next attempt at the lock");
    drop((next, guard));
    let again = once_free(|| entered(&base, user, probe), |entry| !free(entry));
    assert!(again.is_ok(), "behind the first run's end");
}

/// The guard rejects a competing run before owner-lock acquisition. The guard holder's successful admission confirms that acquisition creates `bind.lock`.
#[test]
fn a_run_the_guard_refuses_on_a_fresh_directory_makes_no_owner_lock_file() {
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let (base, user) = (inputs.base(), owner(state.path()));
    let probes = Cell::new(0);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&inputs))
    };
    let lock_file = state.path().join("bind.lock");
    let made = || lock_file.symlink_metadata().is_ok();
    let guard = AdmittedDir::at(state.path()).expect("the run's guard alone");
    let empty = entries(state.path()).is_empty();
    assert!(empty, "premise: the guard makes no entry");

    let second = entered(&base, user, probe).map(|_| ());
    let taken = (made(), probes.get());
    assert_eq!(taken, (false, 0), "no owner lock file is made: {second:?}");
    assert_eq!(second, Err(HELD_BY_A_RUN.to_owned()));
    let empty = entries(state.path()).is_empty();
    assert!(empty, "the refused run made no entry");

    let admitted = guard.admitting(&base, user, probe);
    let refusal = admitted.as_ref().err();
    assert!(
        refusal.is_none(),
        "premise: the guard's own run: {refusal:?}"
    );
    let taken = (made(), probes.get());
    assert_eq!(
        taken,
        (true, 1),
        "premise: an admission makes the lock file"
    );
}

/// The admission takes its owner lock through the directory the run's guard was taken on, and holds the state path to that directory inside the admission's probe. An admission under a guard that was taken on another directory than the one the state path names is refused with its probe never called: the device is not read, the directory the path names stays as it stood, with no lock file made in it, and the guard's directory holds no identity record and no entry but the lock file that the acquisition through the guard made. So a run of another cycle, which a claim of the refused run would keep out, is admitted under the guard of the state directory itself, with the guard and the lock on one directory by their numbers.
#[test]
fn the_admission_s_lock_is_held_to_the_directory_the_guard_was_taken_on() {
    use super::super::cell::record::IDENTITY;
    use super::measure::GUARDED_ELSEWHERE;
    let (state, other) = (Dir::new(), Dir::new());
    let inputs = inputs(state.path(), false);
    let (base, user) = (inputs.base(), owner(state.path()));
    let probes = Cell::new(0u32);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&inputs))
    };
    let elsewhere = AdmittedDir::at(other.path()).expect("a guard on another directory");
    let refused = elsewhere.admitting(&base, user, probe);
    assert_eq!(refused.map(|_| ()), Err(GUARDED_ELSEWHERE.to_owned()));
    assert_eq!(probes.get(), 0, "the probe is not called");
    assert_eq!(
        std::fs::read_dir(state.path()).unwrap().count(),
        0,
        "the directory the state path names gains no entry"
    );
    assert!(
        !other.path().join(IDENTITY).exists(),
        "no identity is claimed in the lock's directory"
    );
    let left = entries(other.path());
    let left: Vec<_> = left.iter().map(|(name, ..)| name.as_path()).collect();
    assert_eq!(left, [Path::new("bind.lock")], "the lock file alone");

    // The refused admission released its owner lock, and each try of the admission below takes the run's guard anew. A child process that another case of this test process starts holds a copy of each of the process's descriptors until its `exec`, the released lock's and an earlier try's guard's among them, and each reads as held until then. So the guard is asked again while its refusal reads that another run holds the directory, and the admission while its refusal is `LOCK_BUSY`, both inside ten seconds; a refusal of the guard with other words fails the case at once.
    let later = Inputs {
        cycle: inputs.cycle + 1,
        ..inputs.clone()
    };
    let later = later.base();
    let guarded = || guarded_once_free(state.path()).admitting(&later, user, probe);
    let entry = once_free(guarded, lock_busy);
    let (guard, admitted) =
        entry.expect("a run of another cycle enters under its directory's guard");
    assert_eq!(probes.get(), 1, "the admitted run's probe");
    assert!(guard.identity().is_some());
    assert_eq!(identity(&admitted.lock), guard.identity());
}

/// A state path that is led to another directory between the run's check of its inputs against the owner lock's file and its admission leaves that other directory as it stood. The state path goes through a link above the state directory. Under the guard, the input check reads the guarded directory, which holds no lock file, and passes; the link is then pointed at a second directory, whose state directory holds a regular file of one link at the owner lock's name, with the mode 0755 and the bytes of an operator's file. The admission takes its owner lock through the guarded directory and holds the state path to the guard inside its probe: the run is refused with the device unread, the file in the second directory keeps its mode, its bytes and its numbers, and that directory gains no entry. An admission that took its lock by the path's name would open that file as the owner lock's and, in a candidate's executor, set its mode to 0600 ahead of the refusal.
#[test]
fn a_state_path_led_elsewhere_behind_the_input_check_leaves_the_other_directory_s_lock_file_as_it_stood()
 {
    use super::measure::{GUARDED_ELSEWHERE, entered_beside, locked_input};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
    let (root, outside) = (Dir::new(), Dir::new());
    let private = |path: &Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    let (first, second) = (root.path().join("first"), root.path().join("second"));
    private(&first.join("state"));
    private(&second.join("state"));
    let above = root.path().join("above");
    symlink(&first, &above).unwrap();
    let standing = second.join("state").join("bind.lock");
    std::fs::write(&standing, "an operator's file\n").unwrap();
    std::fs::set_permissions(&standing, std::fs::Permissions::from_mode(0o755)).unwrap();
    let given = inputs(&above.join("state"), false);
    let user = owner(&first.join("state"));
    let device = outside.path().join("no-device-directory");
    let stood = |path: &Path| {
        let entry = std::fs::symlink_metadata(path).unwrap();
        let numbers = (entry.dev(), entry.ino(), entry.nlink());
        (numbers, entry.mode() & 0o7777, std::fs::read(path).unwrap())
    };
    let before = stood(&standing);
    assert_eq!(
        (before.0.2, before.1),
        (1, 0o755),
        "premise: one link, 0755"
    );
    let owned = std::fs::symlink_metadata(&standing).unwrap().uid();
    assert_eq!(owned, user, "premise: the run's user owns it");
    let listed = entries(&second.join("state"));

    let probes = Cell::new(0u32);
    let probe = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&given))
    };
    let led = Cell::new(false);
    // The run's own check of its inputs, and behind it the change of the path: ahead of the lifecycle lock and of the owner lock's open.
    let unlocked = |held: &Path| {
        let refused = locked_input(&unset, &given, held);
        std::fs::remove_file(&above).unwrap();
        symlink(&second, &above).unwrap();
        led.set(true);
        refused
    };
    let entry = entered_beside(&given.base(), user, &device, unlocked, probe);
    assert!(
        led.get(),
        "premise: the input check passed and the path was led"
    );
    assert_eq!(entry.map(|_| ()), Err(GUARDED_ELSEWHERE.to_owned()));
    assert_eq!(probes.get(), 0, "no device is read and no identity claimed");
    assert_eq!(
        stood(&standing),
        before,
        "the other directory's file keeps its mode, its bytes and its numbers"
    );
    assert_eq!(
        entries(&second.join("state")),
        listed,
        "the other directory gains no entry"
    );
    let made = entries(&first.join("state"));
    let made: Vec<_> = made.iter().map(|(name, ..)| name.as_path()).collect();
    let own = [Path::new("bind.lock"), Path::new("cell-lifecycle.lock")];
    assert_eq!(made, own, "the guarded directory's two lock files alone");
}

/// The hold inside the admission's probe also keeps an input that stands in a directory the state path is led to behind the run's earlier check of its inputs and ahead of its entry. The state path goes through a link above the state directory, and the workload stands at the claim mark's name of another directory, so the earlier check, which reads the inputs against the directory the path leads to then, passes. The link is then pointed at that other directory's parent, so the run's guard and its owner lock are both taken on the directory that holds the input, where the cell's admission would remove the entry at the mark's name as a stale mark. The run is refused by the input's variable with the device unread; the input is the entry it was, by its device and inode numbers, its one link and its bytes, and no identity is claimed there.
#[test]
fn an_input_in_the_directory_the_state_path_is_led_to_ahead_of_the_entry_stays_the_entry_it_was() {
    use super::super::cell::record::IDENTITY;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
    device_dir_listed();
    let root = Dir::new();
    let private = |path: &Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    let (first, second) = (root.path().join("first"), root.path().join("second"));
    private(&first.join("state"));
    private(&second.join("state"));
    let above = root.path().join("above");
    symlink(&first, &above).unwrap();
    let mark = second.join("state").join("cell-identity.tmp");
    std::fs::write(&mark, "an operator's input\n").unwrap();
    let given = Inputs {
        workload: mark.clone(),
        ..inputs(&above.join("state"), false)
    };
    let user = owner(&first.join("state"));
    let earlier = reserved_input(&unset, &given).or_else(|| colliding_input(&unset, &given));
    assert_eq!(earlier, None, "premise: the earlier check passes");
    let numbers = |path: &Path| {
        let entry = std::fs::symlink_metadata(path).unwrap();
        (entry.dev(), entry.ino(), entry.nlink())
    };
    let before = numbers(&mark);
    assert_eq!(before.2, 1, "premise: an input of one link");

    std::fs::remove_file(&above).unwrap();
    symlink(&second, &above).unwrap();
    assert_eq!(owner(&given.state), user, "the directory the path leads to");
    let (refused, read) = (Cell::new(None), Cell::new(0u32));
    let device = |_: &OwnerLock| {
        read.set(read.get() + 1);
        Ok(probed(&given))
    };
    let probe = probing(&unset, &given, &refused, device);
    let entry = entered(&given.base(), user, probe);
    assert!(entry.is_err(), "the run is refused at its probe");
    assert_eq!(refused.get(), Some("KESTRIKE_CELL_WORKLOAD"));
    assert_eq!(read.get(), 0, "the device is not read");
    assert_eq!(numbers(&mark), before, "the input is the entry it was");
    let kept = std::fs::read_to_string(&mark).unwrap();
    assert_eq!(kept, "an operator's input\n", "the input's bytes");
    assert!(
        !second.join("state").join(IDENTITY).exists(),
        "no identity is claimed"
    );
}

/// The serial of the volume that [`node_shown`] shows, and another volume's.
pub(super) const SHOWN: &str = "vol0123456789abcdef0";
const ANOTHER: &str = "vol0123456789abcdef1";

/// The refusal of the volume that [`node_shown`] shows where the caller admitted another.
const UNADMITTED: &str = "KESTRIKE_CELL_DEVICE: the volume's serial reads \"vol0123456789abcdef0\", and KESTRIKE_CELL_ADMITTED_SERIAL names another";

/// The words of a caller on the volume's serial, each with what a run's probe of the volume [`SHOWN`] then gives: another volume's serial refuses it, as a part of its own from the front does and its own with capital letters, its own whole serial admits it, and a caller that names none has nothing compared and the volume admitted.
pub(super) const ADMITTED_SERIALS: [(Option<&str>, Result<(), &str>); 5] = [
    (Some(ANOTHER), Err(UNADMITTED)),
    (Some("vol0123456789abcdef"), Err(UNADMITTED)),
    (Some("vol0123456789ABCDEF0"), Err(UNADMITTED)),
    (Some(SHOWN), Ok(())),
    (None, Ok(())),
];

/// Makes `host` show an EBS volume of the serial [`SHOWN`] on its kernel node `nvme1n1`, the device that [`inputs`] names, as the cell's probe reads one.
pub(super) fn node_shown(host: &Host) {
    let written = |path: PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let function = host.sys().join("bus/pci/devices/0000:00:1f.0");
    written(function.join("vendor"), "0x1d0f\n");
    written(function.join("device"), "0x8061\n");
    let class = host.sys().join("class/nvme/nvme1");
    written(class.join("serial"), &format!("{SHOWN}\n"));
    written(class.join("model"), "Amazon Elastic Block Store\n");
    std::os::unix::fs::symlink(&function, class.join("device")).unwrap();
    let namespace = class.join("nvme1n1");
    written(namespace.join("nsid"), "1\n");
    written(namespace.join("size"), "134217728\n");
    written(namespace.join("queue/logical_block_size"), "512\n");
    let node = host.sys().join("block/nvme1n1/device/serial");
    written(node, &format!("{SHOWN}\n"));
}

/// The entry of the measure case holds the volume at the device's name to the serial its caller admitted, inside the admission's probe: another serial refuses the run by the device's variable, with the two lock files as the state directory's only entries, so ahead of the identity record and of the bind. The volume's own serial and an unset variable admit it: the admission answers the volume's serial, writes the identity record as the one further entry and leaves nothing of it unsynced.
#[test]
fn the_measure_entry_refuses_a_volume_of_another_serial_and_admits_one_where_none_is_named() {
    use super::super::cell::record::IDENTITY;
    use super::measure::{entered_with, unmarked};
    use super::tenure_tests::names;
    use std::ffi::OsString;
    device_dir_listed();
    for (serial, admits) in ADMITTED_SERIALS {
        let (root, state) = (Dir::new(), Dir::new());
        let host = Host::rooted(root.path(), INSTANCE, BOOT);
        node_shown(&host);
        let steps = Io2::over(Binder::new(host, state.path().to_owned()));
        let inputs = inputs_admitting(state.path(), false, serial);
        let var = |name: &str| -> Option<OsString> {
            (serial.filter(|_| name == "KESTRIKE_CELL_ADMITTED_SERIAL")).map(Into::into)
        };
        let (user, held) = (owner(state.path()), Cell::new(None));
        let admitted = serial_named(&var).unwrap();
        let entry = || {
            let read = unmarked(Reads::host(&steps), |lock| {
                super::cell_form::device(admitted.as_deref(), &inputs, &steps, lock)
            });
            let probe = probing(&var, &inputs, &held, read);
            entered_with(&var, &inputs, user, probe)
                .map(|(_, admission)| (admission.device.serial, admission.left))
        };
        let entry = once_free(entry, lock_busy);
        let wanted = admits.map(|()| (SHOWN.to_owned(), Unsynced::Nothing));
        assert_eq!(entry, wanted.map_err(str::to_owned), "{serial:?}");
        assert_eq!(held.get(), None, "premise: no input is refused");
        let mut left = vec!["bind.lock", "cell-lifecycle.lock"];
        if admits.is_ok() {
            left.insert(1, IDENTITY);
        }
        assert_eq!(names(state.path()), left, "{serial:?}");
    }
}

/// A volume that is bound in this boot has no node of its own, so the probe reads its serial in the state directory's mappings record and answers the reuse of the binding. The words of [`ADMITTED_SERIALS`] are held to that serial as they are to a node's, with every entry of the state directory as it stood, the record among them. The start commit's form compares the serial for both ways of the probe in one place.
#[test]
fn a_volume_bound_in_this_boot_is_held_to_the_admitted_serial_by_its_record() {
    let (root, state) = (Dir::new(), Dir::new());
    let record = Record::sample();
    let (instance, boot) = record.pair();
    let host = Host::rooted(root.path(), instance, boot);
    let (bound, _) = record.standing(Check::Current).unwrap();
    let pci = host.sys().join("bus/pci");
    let (function, driver) = (pci.join("devices"), pci.join("drivers/vfio-pci"));
    let function = function.join(bound.bdf());
    for dir in [&host.sys().join("block"), &function, &driver] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::os::unix::fs::symlink(&driver, function.join("driver")).unwrap();
    record.write(state.path());
    let steps = Io2::over(Binder::new(host, state.path().to_owned()));
    let inputs = inputs(state.path(), false);
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let before = entries(state.path());
    for (serial, admits) in ADMITTED_SERIALS {
        let device = super::cell_form::device(serial, &inputs, &steps, &lock);
        let answer = (device.map(|device| (device.step, device.serial)))
            .map_err(|why| format!("KESTRIKE_CELL_DEVICE: {why}"));
        let reused = admits.map(|()| (Binding::Reuse, SHOWN.to_owned()));
        assert_eq!(answer, reused.map_err(str::to_owned), "{serial:?}");
        assert_eq!(entries(state.path()), before, "{serial:?}");
    }
}

/// The admitted serial has one source over either cell, the entry's one read of the variable: the probe of a run whose inputs were read with another word of the caller goes by the serial it is handed. This tree's cell keeps the variable in the inputs as well, and the start commit's cell keeps it nowhere, so a form that read the inputs or the variable again would answer otherwise here than the other form.
#[test]
fn the_probe_goes_by_the_serial_it_is_handed_and_by_no_other_word_of_the_caller() {
    let (root, state) = (Dir::new(), Dir::new());
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    node_shown(&host);
    let steps = Io2::over(Binder::new(host, state.path().to_owned()));
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let refusal = UNADMITTED.strip_prefix("KESTRIKE_CELL_DEVICE: ").unwrap();
    for (read, handed, admits) in [
        (Some(ANOTHER), Some(SHOWN), true),
        (Some(ANOTHER), None, true),
        (Some(SHOWN), Some(ANOTHER), false),
        (None, Some(ANOTHER), false),
    ] {
        let inputs = inputs_admitting(state.path(), false, read);
        let device = super::cell_form::device(handed, &inputs, &steps, &lock);
        let answer = device.map(|device| device.serial);
        let expected = admits.then(|| SHOWN.to_owned()).ok_or(refusal.to_owned());
        assert_eq!(answer, expected, "inputs {read:?}, handed {handed:?}");
    }
}

/// Both entries read the admitted serial once, by its variable, ahead of the cell's input check and so of the state directory, its locks and the probe. A value of another form is refused there by the variable's name in the words of this tree's cell, an empty value and a serial with a space ahead of it or behind it among them, and an unset variable names no serial. A serial of the form is handed on letter for letter, each in its own case, since the probe compares it whole with the volume's. This tree's input check asks for the variable again, so each entry serves it the one value that it read, its absence included, and the check and the probe go by one serial whatever the caller would answer a second time. Each driver ends its run on a refusal of the form, the measure case by its usage text and the characterization by its admission's error: over the start commit's cell nothing else refuses the value, so a driver that went on with no serial would hold its volume to no word of the caller's and could write one that the caller did not admit. Each driver is private to its own file, so the place of its read, what it does with a refusal and what it serves the input check are held by the statements of its body.
#[test]
fn the_admitted_serial_is_read_once_ahead_of_the_input_check_and_held_to_its_form() {
    use super::tenure_tests::function_text;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use syn::spanned::Spanned;
    let named = |value: Option<OsString>| {
        let asked = Cell::new(0);
        let read = serial_named(&|name: &str| {
            assert_eq!(name, "KESTRIKE_CELL_ADMITTED_SERIAL");
            asked.set(asked.get() + 1);
            value.clone()
        });
        assert_eq!(asked.get(), 1, "{value:?}");
        read
    };
    assert_eq!(named(None), Ok(None));
    let longest = "vV".repeat(10);
    assert_eq!(named(Some((&longest).into())), Ok(Some(longest.clone())));
    for value in [
        "",
        &format!("{longest}v"),
        "vol 0",
        " vol0",
        "vol0 ",
        "vol=0",
        "vol\u{e9}",
    ] {
        let rule = "1 to 20 printable ASCII characters with no space and no =";
        let refusal = format!("KESTRIKE_CELL_ADMITTED_SERIAL: {value}: {rule}");
        assert_eq!(named(Some(value.into())), Err(refusal));
    }
    let unread = "KESTRIKE_CELL_ADMITTED_SERIAL: vol\u{fffd}: a value in UTF-8";
    let bytes = OsString::from_vec(b"vol\xff".to_vec());
    assert_eq!(named(Some(bytes)), Err(unread.to_owned()));
    let caller = |name: &str| {
        assert_eq!(name, "KESTRIKE_CELL_RUN", "the caller is not asked again");
        Some(OsString::from("made-run-1"))
    };
    for read in [Some(longest.as_str()), None] {
        let var = super::measure::serial_reader(&caller, read);
        let served = var("KESTRIKE_CELL_ADMITTED_SERIAL");
        assert_eq!(served, read.map(OsString::from), "the one value read");
        assert_eq!(var("KESTRIKE_CELL_RUN"), Some("made-run-1".into()));
    }
    let ended = "let serial = match serial_named(var) {\n        Ok(serial) => serial,\n        Err(reason) => return usage(&reason),\n    };";
    let rebound = "let var = &serial_reader(var, serial.as_deref());";
    for (source, name, stated) in [
        (include_str!("measure.rs"), "measured", ended),
        (
            include_str!("characterize.rs"),
            "admission",
            "let serial = serial_named(var)?;",
        ),
    ] {
        let driver = function_text(source, name);
        let parsed: syn::ItemFn = syn::parse_str(driver).expect(name);
        let statements: Vec<&str> = (parsed.block.stmts.iter())
            .map(|statement| &driver[statement.span().byte_range()])
            .collect();
        let holding = |text: &str| -> Vec<usize> {
            let held = (statements.iter().enumerate()).filter(|(_, held)| held.contains(text));
            held.map(|(at, _)| at).collect()
        };
        let read = holding("serial_named(");
        assert_eq!(read.len(), 1, "{name}");
        assert_eq!(statements[read[0]], stated, "{name}");
        assert_eq!(statements[read[0] + 1], rebound, "{name}");
        let checked = holding("checked(var)");
        assert!(
            checked.first() > Some(&(read[0] + 1)),
            "{name}: {checked:?}"
        );
    }
}

/// Each entry's own note names the admitted serial's variable and says what an unset one does: the executor of the start commit prints that commit's usage text, which names no such variable, and behind it this note alone. The notes are the module's own constants, so they are read in its source.
#[test]
fn the_note_of_each_entry_names_the_admitted_serial_s_variable() {
    for source in [include_str!("measure.rs"), include_str!("characterize.rs")] {
        let (_, note) = source.split_once("\nconst NOTE: &str = \"\\\n").unwrap();
        let (note, _) = note.split_once("\";\n").unwrap();
        let named = note
            .split_once("\nKESTRIKE_CELL_ADMITTED_SERIAL holds")
            .unwrap();
        assert!(named.1.contains(" Unset, it compares nothing"), "{note}");
    }
}

/// A device as the admission's probe reads one that fits `inputs` and is to be bound.
fn probed(inputs: &Inputs) -> Device {
    Device {
        serial: "vol0abc".to_owned(),
        namespace: "nvme1n1".to_owned(),
        size: inputs.bytes + 4096,
        step: Binding::Bind,
        bound: None,
        resolved: None,
        boot: BOOT.to_owned(),
    }
}

/// `owner` checks the fixture's `dir` against `state_rule` with the calling process's UID so a refusal reports the rule's diagnostic before the test exercises admission.
fn owner(dir: &Path) -> u32 {
    use super::super::cell::measure::state_rule;
    use std::os::unix::fs::MetadataExt;
    let own = std::fs::metadata("/proc/self").unwrap().uid();
    let admitted = state_rule(dir, own);
    let dir = dir.display();
    assert_eq!(admitted, Ok(()), "premise: the cell's rule admits {dir}");
    own
}

/// Makes `dir` state another run than the one of `inputs` and hold an earlier run's record, samples and capture samples, and returns that run's identity line.
fn of_another_run(dir: &Path, inputs: &Inputs) -> String {
    use super::super::cell::record::{IDENTITY, RECORD, SAMPLES, identity as stated};
    let elsewhere = Inputs {
        run: "another-run-1".to_owned(),
        ..inputs.clone()
    };
    let device = probed(inputs);
    let another = stated(&elsewhere.base(), &device.serial, &device.namespace);
    let _ = std::fs::remove_file(dir.join(IDENTITY));
    std::fs::write(dir.join(IDENTITY), &another).unwrap();
    for name in [RECORD, SAMPLES, CAPTURE_SAMPLES] {
        std::fs::write(dir.join(name), "an earlier run's\n").unwrap();
    }
    another
}

/// The admission is held to the directory its owner lock holds. A run admitted in a state directory passes the hold there. Behind the admission that directory is parked, where it now states another run and holds an earlier run's files, and another private directory that states this run stands at its name. The read through the lock finds the other run's record and the run is refused, where a read by the name would have passed, and every entry of both directories stays as it stood.
#[test]
fn an_admission_is_refused_where_the_directory_its_lock_holds_states_another_run() {
    use super::super::cell::record::{IDENTITY, identity as stated};
    let (state, other, park) = (Dir::new(), Dir::new(), Dir::new());
    let inputs = inputs(state.path(), false);
    let (base, user) = (inputs.base(), owner(state.path()));
    let admitted = admit(&base, user, |_| Ok(probed(&inputs)));
    let Admitted { device, lock, left } = admitted.expect("the admission");
    let line = stated(&base, &device.serial, &device.namespace);
    assert_eq!(left, None);
    assert_eq!(identified(&lock, &line), Ok(()), "the admitted directory");

    let another = of_another_run(state.path(), &inputs);
    std::fs::write(other.path().join(IDENTITY), &line).unwrap();
    let moved = park.path().join("held");
    let pair = Restored::of(state.path(), other.path(), &moved);
    pair.swap();
    let before = (entries(&moved), entries(state.path()));
    let by_name = std::fs::read(state.path().join(IDENTITY)).unwrap();
    let refused = identified(&lock, &line);
    let after = (entries(&moved), entries(state.path()));
    drop(pair);
    assert!(another != line, "premise: two runs");
    assert_eq!(
        by_name,
        line.as_bytes(),
        "premise: the name leads to a directory that states this run"
    );
    assert_eq!(refused, Err(IDENTITY_ELSEWHERE.to_owned()));
    assert_eq!(after, before, "every entry of both directories");
    assert!(before.0.len() >= 5 && !before.1.is_empty());
}

/// The window the hold closes, through the cell's own admission: the admission's probe, which runs behind the lock's acquisition and ahead of the identity's read, parks the state directory and puts another private directory at its name. The directory the lock holds states another run and holds an earlier run's files. An admission that reads and claims the identity by the directory's name admits the run in the directory now at the name, and the hold then reads the other run's record through the lock and refuses: the start commit's cell admits so, and each cell does for a base that carries a launch, whose admission goes by the name its start holds. Over this tree's cell a base with no launch is refused by the admission itself, which reads through the lock. In each the run is refused, and the directory the lock holds, where the retirement would act, keeps every entry and byte.
#[test]
fn a_state_directory_replaced_inside_the_admission_is_refused_with_the_locked_one_as_it_stood() {
    use super::super::cell::inputs::{Base, Launch};
    for launched in [false, true] {
        let (state, other, park) = (Dir::new(), Dir::new(), Dir::new());
        let inputs = inputs(state.path(), false);
        let user = owner(state.path());
        let numbers = AdmittedDir::at(state.path()).unwrap().identity().unwrap();
        let launch = launched.then(|| Launch {
            id: "0".repeat(32),
            state: numbers,
        });
        let base = Base {
            launch,
            ..inputs.base()
        };
        of_another_run(state.path(), &inputs);
        let moved = park.path().join("held");
        let pair = Restored::of(state.path(), other.path(), &moved);
        let mut before = None;
        let admitted = admitted_held(&base, user, |_| {
            before = Some(entries(state.path()));
            pair.swap();
            Ok(probed(&inputs))
        });
        let after = entries(&moved);
        let refusal = admitted.map(|_| ()).expect_err("a refusal");
        drop(pair);
        let cell = "the state directory is of another run, cycle, size or device";
        match launched {
            true => assert_eq!(refusal, IDENTITY_ELSEWHERE, "the hold alone refuses"),
            false => assert!(
                refusal == IDENTITY_ELSEWHERE || refusal.ends_with(cell),
                "{refusal}"
            ),
        }
        assert_eq!(Some(after), before, "the directory the lock holds");
    }
}

/// An admission that the cell returns with the identity left unsynced, where the directory its lock holds states no identity record of the run, ends the run with exit 1 and a `RECORD` whose cut opens `identity-unsynced` with the admission's own reason, followed by the refusal of the directory's record. The run retires nothing, so an earlier run's record, samples and capture samples stand as they stood; it binds nothing, asks no release, and publishes nothing under its final lock, since that directory does not state the run. A directory at the claim mark's name makes the cell's claim fail here. The start commit's cell reads no claim mark and claims the identity, so over it the case ends behind that premise.
#[test]
fn an_unsynced_admission_with_no_identity_record_of_the_run_ends_with_exit_1_and_retires_nothing() {
    use super::super::cell::binding::held_state;
    use super::super::cell::record::{IDENTITY, RECORD, SAMPLES, identity as stated};
    use super::measure::{publishing_as, unwound};
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let (base, user) = (inputs.base(), owner(state.path()));
    for name in [RECORD, SAMPLES, CAPTURE_SAMPLES] {
        std::fs::write(state.path().join(name), "an earlier run's\n").unwrap();
    }
    std::fs::create_dir(state.path().join("cell-identity.tmp")).unwrap();
    let before = entries(state.path());
    let kept = || {
        let mut kept = entries(state.path());
        kept.retain(|(name, ..)| {
            name != Path::new("bind.lock") && name != Path::new("cell-lifecycle.lock")
        });
        kept
    };

    let entry = entered(&base, user, |_| Ok(probed(&inputs)));
    let (guard, Admission { device, lock, left }) =
        entry.expect("an unsynced admission reaches the run's end");
    let line = stated(&base, &device.serial, &device.namespace);
    let marks = include_str!("../cell/measure.rs")
        .matches("const CLAIM_MARK: &str = ")
        .count();
    if marks == 0 {
        assert_eq!(
            left,
            Unsynced::Nothing,
            "a cell that reads no claim mark leaves nothing unsynced"
        );
        let claimed = std::fs::read(state.path().join(IDENTITY)).ok();
        assert_eq!(
            claimed.as_deref(),
            Some(line.as_bytes()),
            "a cell that reads no claim mark claims the identity, and the case ends here"
        );
        return;
    }
    let reason = format!("cell-identity.tmp is no regular file; {IDENTITY_ELSEWHERE}");
    assert_eq!(left, Unsynced::Elsewhere(reason.clone()));

    let claim = left.claim(&lock).expect("the claim is read");
    let standing = standing_of(device.step);
    let (retired, earlier) = retired_earlier(&held_state(&lock), &device.boot, left, standing);
    let cut = format!("identity-unsynced: {reason}");
    assert_eq!(earlier, Err((cut.clone(), Standing::None)));
    assert!(!retired, "no sweep ran");
    assert_eq!(kept(), before, "the retirement removes nothing");
    drop(lock);
    let binder = Releasing {
        state: state.path().to_owned(),
        asked: Cell::new(0),
        asks: Default::default(),
    };
    let held = (&binder as &dyn Steps, &guard);
    let released = unwound(&device, Standing::None, held, u64::MAX);
    assert_eq!(released, Err("no bind stood".to_owned()));
    assert_eq!(binder.asked.get(), 0, "no release is asked");

    let custody = resealed_free(state.path(), &guard, retired);
    assert!(custody.is_some(), "premise: the lock is taken again");
    let publishing = publishing_as(custody.as_ref(), retired, &line, &claim);
    assert!(publishing.is_none(), "no lock to publish under");
    let tools = shell_pinned();
    let end = End {
        inputs: &inputs,
        kind: "made",
        tools: &tools,
        sealing: custody.as_ref(),
        samples: None,
        limit_us: clock_us().unwrap() + 600_000_000,
        rate: 3,
        restart_span_s: 120,
        saturation: None,
        spans: &[],
        seal: &Pinned::of,
    };
    let ended = end.judged(Err(cut.clone()), None, released, provenance());
    let sealed_in = sealing_inputs(&inputs, custody.as_ref());
    let mut out = Vec::new();
    let exit = finished_sealed(&sealed_in, ended, publishing.is_some(), &mut out, || ());
    drop(custody);
    let printed = String::from_utf8(out).unwrap();
    let record = printed.strip_prefix("\nRECORD ").expect("the record alone");
    let record: Value = serde_json::from_str(record).unwrap();
    assert_eq!(exit, 1);
    assert_eq!((&record["exit"], &record["cut"]), (&json!(1), &json!(cut)));
    assert_eq!(kept(), before, "every entry as it stood");
}

/// A failed identity read under the admission lock fixes the `identity-unsynced` cut even if later reads match the run's identity. The driver retains the reused binding and preserves the earlier run's `RECORD`, `SAMPLES`, and `CAPTURE_SAMPLES`.
#[test]
fn a_failed_identity_read_at_the_admission_keeps_the_run_from_publishing_and_releasing_to_its_end()
{
    use super::super::cell::binding::held_state;
    use super::super::cell::record::{IDENTITY, RECORD, SAMPLES, identity as stated};
    use super::measure::{Claim, admitted_held_by, publishing_as, unwound};
    use std::os::unix::fs::MetadataExt;
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let (base, user) = (inputs.base(), owner(state.path()));
    let (binding, _) = Record::sample().standing(Check::Current).unwrap();
    let reused = Device {
        step: Binding::Reuse,
        bound: Some(binding),
        ..probed(&inputs)
    };
    let line = stated(&base, &reused.serial, &reused.namespace);
    let named = state.path().join(IDENTITY);
    std::fs::write(&named, &line).unwrap();
    for name in [RECORD, SAMPLES, CAPTURE_SAMPLES] {
        std::fs::write(state.path().join(name), "an earlier run's\n").unwrap();
    }
    std::fs::create_dir(state.path().join("cell-identity.tmp")).unwrap();
    let before = entries(state.path());
    let kept = || {
        let mut kept = entries(state.path());
        kept.retain(|(name, ..)| name != Path::new("bind.lock"));
        kept
    };
    let inode = || std::fs::symlink_metadata(&named).unwrap().ino();
    let stood = inode();

    let guard = AdmittedDir::at(state.path()).expect("the run's guard");
    let reads = Cell::new(0u32);
    let failed = |_: &OwnerLock, _: &str| {
        reads.set(reads.get() + 1);
        Err(IDENTITY_ELSEWHERE.to_owned())
    };
    let marks = include_str!("../cell/measure.rs")
        .matches("const CLAIM_MARK: &str = ")
        .count();
    let admission = admitted_held_by(&base, user, |_| Ok(reused), failed);
    if marks == 0 {
        assert_eq!(
            admission.err(),
            Some(IDENTITY_ELSEWHERE.to_owned()),
            "a cell that reads no claim mark leaves nothing unsynced, and the case ends here"
        );
        return;
    }
    let Admission { device, lock, left } =
        admission.expect("a cell that reads the claim mark returns the admission");
    let reason = format!("cell-identity.tmp is no regular file; {IDENTITY_ELSEWHERE}");
    assert_eq!(left, Unsynced::Elsewhere(reason.clone()));
    assert_eq!(reads.get(), 1, "one read of the record at the admission");
    assert_eq!(identified(&lock, &line), Ok(()), "premise: a later read");
    assert_eq!(inode(), stood, "premise: the entry that stood");

    let pinned = Claim::under(&lock).expect("premise: the claim is read");
    let claim = left.claim(&lock).expect("the claim is read");
    let standing = standing_of(device.step);
    assert_eq!(standing, Standing::Unrestored, "premise: the step's own");
    let (retired, earlier) = retired_earlier(&held_state(&lock), &device.boot, left, standing);
    let (why, standing) = earlier.expect_err("the run is refused");
    let cut = format!("identity-unsynced: {reason}");
    assert!(!retired, "no sweep ran");
    assert_eq!(kept(), before, "the retirement removes nothing");
    drop(lock);
    let binder = Releasing {
        state: state.path().to_owned(),
        asked: Cell::new(0),
        asks: Default::default(),
    };
    let held = (&binder as &dyn Steps, &guard);
    let released = unwound(&device, standing.clone(), held, u64::MAX);
    let asked = binder.asked.get();

    let custody = resealed_free(state.path(), &guard, retired);
    assert!(custody.is_some(), "premise: the lock is taken again");
    assert!(
        publishing_as(custody.as_ref(), retired, &line, &pinned).is_some(),
        "premise: the final reads pass for the claim pinned at the admission"
    );
    let publishing = publishing_as(custody.as_ref(), retired, &line, &claim);
    let locked = publishing.is_some();
    let tools = shell_pinned();
    let end = End {
        inputs: &inputs,
        kind: "made",
        tools: &tools,
        sealing: custody.as_ref(),
        samples: None,
        limit_us: clock_us().unwrap() + 600_000_000,
        rate: 3,
        restart_span_s: 120,
        saturation: None,
        spans: &[],
        seal: &Pinned::of,
    };
    let ended = end.judged(Err(why.clone()), None, released.clone(), provenance());
    let sealed_in = sealing_inputs(&inputs, custody.as_ref());
    let mut out = Vec::new();
    let exit = finished_sealed(&sealed_in, ended, locked, &mut out, || ());
    drop(custody);
    let printed = String::from_utf8(out).unwrap();
    let record = printed.strip_prefix("\nRECORD ").expect("the record alone");
    let record: Value = serde_json::from_str(record).unwrap();
    assert_eq!(exit, 1);
    assert_eq!((&record["exit"], &record["cut"]), (&json!(1), &json!(cut)));
    for name in [RECORD, SAMPLES, CAPTURE_SAMPLES] {
        let bytes = std::fs::read(state.path().join(name)).unwrap();
        assert_eq!(bytes, b"an earlier run's\n", "{name} keeps its bytes");
    }
    assert_eq!(asked, 0, "no release is asked");
    assert_eq!(kept(), before, "every entry as it stood");
    assert!(
        matches!(claim, Claim::Elsewhere) && !locked,
        "no claim and no lock"
    );
    assert_eq!((why, standing), (cut, Standing::Published));
    let stands = "a mappings file of this boot stands".to_owned();
    assert_eq!(released, Err(stands), "the mapping stays");

    let handed = unwound(&device, Standing::Unrestored, held, u64::MAX);
    let release = "the binder's release was asked".to_owned();
    assert_eq!((handed, binder.asked.get()), (Err(release), 1), "premise");
    let own = (device.serial.clone(), device.bound.clone());
    let asks = binder.asks.borrow();
    assert_eq!(*asks, [own], "premise: the device's own binding");

    let source = include_str!("measure.rs");
    let driver = source.split("\nfn measured(").nth(1).expect("the driver");
    let driver = driver.split("\n}\n").next().unwrap();
    for text in [
        "let claim = match left.claim(&lock) {\n        Ok(claim) => claim,\n        Err(reason) => return usage(&reason),\n    };",
        "= retired_earlier(&held, &device.boot, left, standing_of(device.step));",
        "Err((why, standing)) => unbound(why, standing),",
        "released: unwound(&device, standing, (&binder, &admitted), limit_us),",
    ] {
        assert_eq!(driver.matches(text).count(), 1, "{text}");
    }
    assert_eq!(driver.matches("Claim::under(").count(), 0);
}

/// The driver reaches the cell's admission through the guard and the two holds alone, by its source: the cell's admission is called in `admitted_held`, `admitted_held` under the guard in `AdmittedDir::admitting`, `admitting` in `entered`, and the driver enters by `entered`. No device-free case can run the driver, so its text is held.
#[test]
fn the_driver_reaches_the_cell_s_admission_through_the_guard_and_the_holds_alone() {
    let source = include_str!("measure.rs");
    let calls = |call: &str| source.matches(call).count();
    assert_eq!(calls(" admit("), 1, "the cell's admission");
    assert_eq!(calls("= admit(base, owner, probe)?;\n    let line = "), 1);
    assert_eq!(calls(" admitted_held("), 2, "its definition and one call");
    assert_eq!(
        calls("= admitted_held(&through, owner, held);\n        if elsewhere.get() {"),
        1
    );
    assert_eq!(calls(".admitting("), 1);
    assert_eq!(
        calls(
            "let guard = AdmittedDir::at(&base.state)?;\n    // The rule of mode and owner comes ahead of the lifecycle lock, whose acquisition makes the lock file: a directory the rule refuses gains no entry.\n    state_rule(&guard.held().join(\".\"), owner)\n        .map_err(|why| format!(\"KESTRIKE_CELL_STATE: {why}\"))?;\n    held_apart(&guard, device)?;\n    if let Some(name) = unlocked(&guard.held()) {\n        return Err(name.to_owned());\n    }\n    guard.alone()?.admitting(base, owner, probe)\n}"
        ),
        1
    );
    assert_eq!(
        calls(
            "let device = Path::new(super::super::cell::device::DEVICE_DIR);\n    entered_beside(base, owner, device, |_| None, probe)\n}"
        ),
        1,
        "the entry hands in the cell's device directory"
    );
    let driver = source.split("\nfn measured(").nth(1).expect("the driver");
    let driver = driver.split("\n}\n").next().unwrap();
    assert_eq!(
        driver.matches("= entered_with(var, &inputs, 0, ").count(),
        1
    );
    assert_eq!(
        driver.matches("admit").count(),
        driver.matches("admitted").count()
    );
}

/// The driver holds its inputs against the admitted directory inside the admission's probe and once more ahead of the retirement of an earlier run's files, by its source: the probe handed to the one admission is [`probing`] over the run's inputs, a refusal it kept ends the run by the input's variable, and the one call of `retired_input` with the admission's `left` stands between the admission and the one call of the retirement. By its source `retired_input` decides on `Unsynced::Elsewhere` first and then checks by path ahead of the comparison by device and inode. No device-free case can run the driver, so its text is held.
#[test]
fn the_driver_checks_its_inputs_in_the_admitted_directory_ahead_of_the_retirement() {
    let source = include_str!("measure.rs");
    let driver = source.split("\nfn measured(").nth(1).expect("the driver");
    let driver = driver.split("\n}\n").next().unwrap();
    let probed = "let read = unmarked(Reads::host(&binder), |lock| {\n        device(serial.as_deref(), &inputs, &binder, lock)\n    });\n    let probe = probing(var, &inputs, &held_refused, read);\n    let entry = entered_with(var, &inputs, 0, probe);\n    if let Some(name) = held_refused.get() {\n        return usage(name);\n    }";
    let admission = "let (admitted, Admission { device, lock, left }) = match entry {";
    let check = "if let Some(name) = retired_input(var, &inputs, &lock, &left) {\n        return usage(name);\n    }";
    let retirement = "= retired_earlier(&held, ";
    for text in [probed, admission, check, retirement] {
        assert_eq!(driver.matches(text).count(), 1, "{text}");
    }
    for direct in ["held_input(", "aliased_input("] {
        assert_eq!(driver.matches(direct).count(), 0, "{direct}");
    }
    assert_eq!(driver.matches("retired_earlier(").count(), 1);
    assert_eq!(driver.matches("entered_with(").count(), 1, "one admission");
    let at = |text: &str| driver.find(text).expect("counted above");
    assert!(at(probed) < at(admission) && at(admission) < at(check) && at(check) < at(retirement));
    let checks = source.split("\npub(super) fn retired_input(").nth(1);
    let checks = checks.expect("the checks").split("\n}\n").next().unwrap();
    let steps = [
        "Unsynced::Elsewhere(_) => None,",
        "Unsynced::Nothing | Unsynced::Own(_) => held_input(var, inputs, lock)",
        ".or_else(|| aliased_input(var, inputs, &binding::held_state(lock))),",
    ];
    let places = steps.map(|step| checks.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
}

/// The stop mark is read through the owner lock's descriptor ahead of the device's read, whatever stands at the state directory's name. With no mark in the locked directory the device is read. With a stop mark of this boot there the run is refused by the cell's words for that mark and the device is not read, and so it is with another directory at the locked one's name, which holds no mark: a read of the mark by the name would find none there and go on to the device. The other way round, with the mark in the directory at the name and none in the locked one, the device is read: the mark of another directory is not the run's. The read's own order is held by its source: the mark's read through the lock's descriptor, then the device's.
#[test]
fn a_stop_mark_in_the_locked_directory_refuses_the_run_with_the_device_unread() {
    use super::super::cell::measure::{mark_written, marked};
    use super::measure::unmarked;
    let (root, state, second, park) = (Dir::new(), Dir::new(), Dir::new(), Dir::new());
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    let own = host.instance_and_boot().map(|(_, boot)| boot);
    assert_eq!(own.as_deref(), Some(BOOT), "premise: the host's boot");
    let inputs = inputs(state.path(), false);
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let reads = Cell::new(0u32);
    let device = |_: &OwnerLock| {
        reads.set(reads.get() + 1);
        Ok(probed(&inputs))
    };
    let read = |lock: &OwnerLock| unmarked(&host, device)(lock).map(|_| ());
    assert_eq!(read(&lock), Ok(()), "no mark");
    assert_eq!(reads.get(), 1, "the device is read");

    let unwritten = || panic!("premise: the mark is written");
    let mark = |dir: &Path| mark_written(dir, || Some(BOOT.to_owned()), unwritten);
    mark(state.path());
    let stated = marked(state.path(), BOOT);
    assert!(stated.is_err(), "premise: the cell refuses the mark");
    assert_eq!(read(&lock), stated, "a mark of this boot");
    let moved = park.path().join("held");
    let pair = Restored::of(state.path(), second.path(), &moved);
    pair.swap();
    assert_eq!(marked(state.path(), BOOT), Ok(()), "premise: the name");
    assert_eq!(read(&lock), stated, "another directory at the name");
    drop(pair);
    assert_eq!(reads.get(), 1, "the device is not read");

    let (third, fourth) = (Dir::new(), Dir::new());
    mark(fourth.path());
    let free = OwnerLock::acquire(third.path()).unwrap();
    let pair = Restored::of(third.path(), fourth.path(), &moved);
    pair.swap();
    assert!(marked(third.path(), BOOT).is_err(), "premise: the name");
    assert_eq!(read(&free), Ok(()), "a mark of another directory");
    drop(pair);
    assert_eq!(reads.get(), 2, "the device is read");

    let source = include_str!("measure.rs");
    let wrapped = source.split("\npub(super) fn unmarked<").nth(1);
    let wrapped = wrapped.expect("the read").split("\n}\n").next().unwrap();
    let steps = ["marked(&binding::held_state(lock), &boot)?;", "probe(lock)"];
    for step in steps {
        assert_eq!(wrapped.matches(step).count(), 1, "{step}");
    }
    let places = steps.map(|step| wrapped.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
}

#[test]
fn a_host_that_gives_no_identity_is_refused_by_the_cell_s_words_with_no_probe_called() {
    use super::measure::unmarked;
    let (root, state) = (Dir::new(), Dir::new());
    let host = Host::rooted(root.path(), "i-0", BOOT);
    assert_eq!(host.instance_and_boot(), None, "premise: no identity");
    let inputs = inputs(state.path(), false);
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let probes = Cell::new(0u32);
    let device = |_: &OwnerLock| {
        probes.set(probes.get() + 1);
        Ok(probed(&inputs))
    };
    let refused = unmarked(&host, device)(&lock).map(|_| ());
    assert_eq!(refused, Err("the host's identity".to_owned()));
    assert_eq!(probes.get(), 0, "no probe is called");
    let cell = include_str!("../cell/measure.rs");
    let words = "host.instance_and_boot().ok_or(\"the host's identity\")?;";
    assert_eq!(cell.matches(words).count(), 1, "the cell probe's words");
}

/// The run's inputs are held against the directory the admission's owner lock holds inside the admission's probe, ahead of every change the admission makes there. An input at the name of the cell's claim mark in the locked directory, which the cell's admission removes as a stale mark, refuses the run by its variable's name: the device is not read, the cell's admission is refused at its probe, and the input keeps its bytes, with every other entry of the directory. With no such input the probe reads the device and the run is admitted.
#[test]
fn an_input_at_a_name_of_the_locked_directory_refuses_the_run_inside_the_admission_s_probe() {
    device_dir_listed();
    let state = Dir::new();
    let free = inputs(state.path(), false);
    let user = owner(state.path());
    let mark = state.path().join("cell-identity.tmp");
    std::fs::write(&mark, "an operator's input\n").unwrap();
    let given = Inputs {
        workload: mark.clone(),
        ..free.clone()
    };
    let before = entries(state.path());
    let (refused, read) = (Cell::new(None), Cell::new(0u32));
    let device = |_: &OwnerLock| {
        read.set(read.get() + 1);
        Ok(probed(&free))
    };
    let entry = admitted_held(
        &given.base(),
        user,
        probing(&unset, &given, &refused, device),
    );
    assert!(entry.is_err(), "the admission is refused at its probe");
    assert_eq!(refused.get(), Some("KESTRIKE_CELL_WORKLOAD"));
    assert_eq!(read.get(), 0, "the device is not read");
    let kept = std::fs::read_to_string(&mark).unwrap();
    assert_eq!(
        kept, "an operator's input\n",
        "the input at the mark's name"
    );
    let after = entries(state.path());
    let names = |all: &[Entry]| -> Vec<std::path::PathBuf> {
        all.iter()
            .map(|(name, ..)| name.clone())
            .filter(|name| !name.to_string_lossy().contains("lock"))
            .collect()
    };
    assert_eq!(names(&after), names(&before), "no entry made or removed");

    std::fs::remove_file(&mark).unwrap();
    // The refused admission released its owner lock. A child process that another case of this test process starts holds a copy of that lock's descriptor until its `exec`, and the lock reads as held until then, so the second admission is asked again while its refusal is `LOCK_BUSY`, for up to ten seconds. A try that the lock refuses never reaches its probe.
    let refused = Cell::new(None);
    let admission = || {
        let probe = probing(&unset, &free, &refused, device);
        admitted_held(&free.base(), user, probe)
    };
    let entry = once_free(admission, lock_busy);
    assert!(entry.is_ok(), "{:?}", entry.err());
    assert_eq!(
        (refused.get(), read.get()),
        (None, 1),
        "the device is read once"
    );
}

/// The admission compares its owner lock's directory and the state path with one read of the guard's numbers, by its source: the guard is read once, ahead of the admission, and the lock's numbers and the numbers at the state path's name are held to that reading inside the admission's probe, ahead of the one call of the run's probe, and once more behind the admission, so an unread guard, an unread lock and an unread path each refuse and two reads that both fail do not compare equal. The admission is handed the state as the guard's held form, so its lock is the guarded directory's.
#[test]
fn the_admission_holds_its_lock_to_one_read_of_the_guard_s_numbers() {
    let source = include_str!("measure.rs");
    let admitting = source.split("\n    pub(super) fn admitting(").nth(1);
    let admitting = admitting.expect("the admission under the guard");
    let admitting = admitting.split("\n    }\n").next().unwrap();
    assert_eq!(admitting.matches("self.identity()").count(), 1);
    let read = "let here =\n            |lock: &OwnerLock| guarded.is_some() && identity(lock) == guarded && named() == guarded;";
    let path = "let named = std::fs::symlink_metadata(&base.state).ok();\n            named.map(|named| (named.dev(), named.ino()))";
    let through = "let through = Base {\n            state: self.held().join(\".\"),\n            ..base.clone()\n        };\n        let admitted = admitted_held(&through, owner, held);";
    assert_eq!(admitting.matches(path).count(), 1, "the state path's read");
    assert_eq!(admitting.matches(through).count(), 1, "the held form");
    let inside =
        "let held = |lock: &OwnerLock| match here(lock) {\n            true => probe(lock),";
    let held = "match here(&admitted.lock) {";
    assert_eq!(
        admitting.matches(read).count(),
        1,
        "read ahead of the admission"
    );
    assert_eq!(
        admitting.matches(inside).count(),
        1,
        "the lock held to that reading ahead of the probe"
    );
    assert_eq!(admitting.matches("probe(lock)").count(), 1);
    assert_eq!(
        admitting.matches(held).count(),
        1,
        "the lock held to that reading"
    );
}

/// A run reads as one that retired an earlier run's files wherever the sweep of them ran whole, whatever refuses the run behind it. With the identity record left unsynced the run is refused, and it has removed the earlier run's record, samples and capture samples all the same: it reads as retired, so under the owner lock taken again a record that another command published since leaves it no lock to seal or publish under, and that record stands. A retirement that was refused ahead of every removal reads as not retired, and a whole sweep with nothing left unsynced as retired.
#[test]
fn a_run_reads_as_retired_where_the_sweep_ran_whole_whatever_refused_it_behind() {
    use super::super::cell::record::{RECORD, SAMPLES};
    use super::measure::publishing;
    const BOOT: &str = "01234567-89ab-cdef-0123-456789abcdef";
    let names = [RECORD, SAMPLES, CAPTURE_SAMPLES];
    let left = |state: &Dir| names.map(|name| state.path().join(name).exists());
    let earlier = |state: &Dir| {
        for name in names {
            std::fs::write(state.path().join(name), "an earlier run's\n").unwrap();
        }
    };
    let state = Dir::new();
    let admitted = AdmittedDir::at(state.path()).unwrap();
    earlier(&state);
    let unsynced = Unsynced::Own("the directory's sync".to_owned());
    let (whole, ended) = retired_earlier(state.path(), BOOT, unsynced, Standing::Stale);
    assert!(ended.is_err(), "the unsynced identity refuses the run");
    assert!(whole, "the sweep ran whole");
    assert_eq!(left(&state), [false; 3]);
    let absent = pinned_now(&admitted);
    assert!(absent.is_some(), "premise: the pin behind the sweep");
    let named = state.path().join(RECORD);
    std::fs::write(&named, "another command's, published since\n").unwrap();
    drop(resealed_free(state.path(), &admitted, false).expect("the lock"));
    let before = entries(state.path());
    assert!(resealed_taken(state.path(), &admitted, (whole, absent.as_ref())).is_none());
    let lock = resealed_free(state.path(), &admitted, false).expect("the lock");
    assert!(
        publishing(Some(&lock), whole).is_none(),
        "no lock to publish under"
    );
    drop(lock);
    assert_eq!(entries(state.path()), before, "the record published since");
    std::fs::remove_file(&named).unwrap();

    earlier(&state);
    assert_eq!(
        retired_earlier(state.path(), BOOT, Unsynced::Nothing, Standing::Stale),
        (true, Ok(()))
    );
    earlier(&state);
    std::fs::remove_file(state.path().join(CAPTURE_SAMPLES)).unwrap();
    std::fs::create_dir(state.path().join(CAPTURE_SAMPLES)).unwrap();
    let (whole, ended) = retired_earlier(state.path(), BOOT, Unsynced::Nothing, Standing::Stale);
    assert!(!whole && ended.is_err(), "refused ahead of every removal");
    assert_eq!(left(&state), [true; 3]);
}

/// A standard output that takes a run's lines up to the line of the number `refused`, counted from 0, and refuses that one with a broken pipe, behind a call of `at_refusal`. The run's end writes each line and `RECORD` in one write.
struct RefusingFrom<F: FnMut()> {
    lines: usize,
    refused: usize,
    at_refusal: F,
}

impl<F: FnMut()> std::io::Write for RefusingFrom<F> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.lines >= self.refused {
            (self.at_refusal)();
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        self.lines += 1;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A run publishes its record ahead of its lines' delivery, so a run whose standard output refuses a line, or `RECORD` alone behind every line, publishes the record once more: the command's status is 1, and the record at the name states exit 1, no measure counted, no verdict and, under `undelivered`, the kind of the error, with every other member as the run's end stated it. The second publication stands ahead of the hold of the run's end. A run whose output was delivered publishes its record once, with `undelivered` as null.
#[test]
fn a_run_whose_output_is_refused_publishes_its_record_again_with_exit_1_and_undelivered() {
    use super::super::cell::record::RECORD;
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!((ended.exit, ended.measures.len()), (0, 5), "both arms");
    let name = run.state.path().join(RECORD);
    let published = || -> Value {
        let text = std::fs::read_to_string(&name).expect("a record at the name");
        serde_json::from_str(&text).unwrap()
    };

    let mut out = Vec::new();
    let exit = finished_sealed(&inputs, ended.clone(), true, &mut out, || ());
    let mut delivered = ended.record.clone();
    delivered["undelivered"] = Value::Null;
    assert_eq!((exit, published()), (0, delivered.clone()), "the control");
    assert_eq!(delivered["exit"], 0);
    let printed = String::from_utf8(out).unwrap();
    assert!(printed.ends_with(&format!("\nRECORD {delivered}\n")));

    let mut amended = delivered;
    amended["exit"] = 1.into();
    amended["measures"] = 0.into();
    amended["verdict"] = Value::Null;
    amended["undelivered"] = "BrokenPipe".into();
    for (what, refused) in [("the first line", 0), ("RECORD alone", 5)] {
        std::fs::remove_file(&name).unwrap();
        let at_refusal = Cell::new(None);
        let mut out = RefusingFrom {
            lines: 0,
            refused,
            at_refusal: || at_refusal.set(Some(published()["exit"].clone())),
        };
        let at_hold = Cell::new(None);
        let hold = || at_hold.set(Some(published()["exit"].clone()));
        let exit = finished_sealed(&inputs, ended.clone(), true, &mut out, hold);
        assert_eq!((exit, out.lines), (1, refused), "{what}");
        assert_eq!(
            at_refusal.take(),
            Some(json!(0)),
            "{what}: the record is published ahead of the lines"
        );
        assert_eq!(
            at_hold.take(),
            Some(json!(1)),
            "{what}: amended ahead of the hold"
        );
        assert_eq!(published(), amended, "{what}");
    }
}

/// If the install of the amended record fails after the removal of the published record, the record's name is vacant and the command exits with status 1. The install's link fails here with `EIO`.
#[test]
fn a_second_publication_that_fails_leaves_no_entry_at_the_record_s_name() {
    use super::super::cell::record::RECORD;
    use super::super::cell::state::REFUSED;
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let name = run.state.path().join(RECORD);
    let stood = Cell::new(false);
    let mut out = RefusingFrom {
        lines: 0,
        refused: 0,
        at_refusal: || {
            stood.set(name.is_file());
            REFUSED.set(Some(libc::EIO));
        },
    };
    let exit = finished_sealed(&inputs, ended, true, &mut out, || ());
    assert!(
        stood.get(),
        "premise: the first publication stood at the refusal"
    );
    assert_eq!(REFUSED.take(), None, "premise: the link was refused");
    assert_eq!(exit, 1);
    let gone = std::fs::symlink_metadata(&name).map_err(|error| error.kind());
    assert_eq!(gone.err(), Some(std::io::ErrorKind::NotFound));
}

/// If another writer puts a file at the record's name between the removal's check and its rename, or between the install's file sync and its link, the command exits with status 1 and that file keeps its inode and bytes.
#[test]
fn a_second_publication_that_fails_leaves_another_writer_s_entry_at_the_record_s_name() {
    use std::os::unix::fs::MetadataExt;
    use std::rc::Rc;

    use super::super::cell::record::RECORD;
    use super::super::cell::state::{PLACING, TAKING};
    const OTHER: &str = "another writer's record\n";
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let name = run.state.path().join(RECORD);
    let other = run.state.path().join(format!("{RECORD}.another"));
    let entry = |path: &Path| {
        let entry = std::fs::symlink_metadata(path).map_err(|error| error.kind())?;
        let bytes = std::fs::read_to_string(path).map_err(|error| error.kind())?;
        Ok::<_, std::io::ErrorKind>((entry.dev(), entry.ino(), bytes))
    };

    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (what, hook, stands) in [
        ("ahead of the removal's rename", &TAKING, true),
        ("ahead of the install's link", &PLACING, false),
    ] {
        let _ = std::fs::remove_file(&name);
        std::fs::write(&other, OTHER).unwrap();
        let written = entry(&other).expect("the other writer's file");
        let stood = Rc::new(Cell::new(None));
        let put: Box<dyn FnOnce()> = {
            let (name, other, stood) = (name.clone(), other.clone(), stood.clone());
            Box::new(move || {
                stood.set(Some(name.is_file()));
                std::fs::rename(&other, &name).unwrap();
            })
        };
        let armed = Cell::new(Some(put));
        let mut out = RefusingFrom {
            lines: 0,
            refused: 0,
            at_refusal: || hook.set(armed.take()),
        };
        let exit = finished_sealed(&inputs, ended.clone(), true, &mut out, || ());
        let ran = hook.take().is_none();
        found.push((what, ran, stood.take(), exit, entry(&name)));
        expected.push((what, true, Some(stands), 1, Ok(written)));
    }
    assert_eq!(found, expected);
}

/// An undisturbed repair reaches `RecordStep::Unlink` and leaves the amended record with `exit` set to 1 at the record's name. Every step it reaches is an unlink, a directory open or a directory sync.
#[test]
fn an_undisturbed_repair_leaves_the_amended_record_and_renames_no_file_over_the_name() {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script};
    use super::super::cell::record::RECORD;
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let mut amended = ended.record.clone();
    amended["exit"] = 1.into();
    amended["measures"] = 0.into();
    amended["verdict"] = Value::Null;
    amended["undelivered"] = "BrokenPipe".into();
    let script = Cell::new(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(|_| ()),
    }));
    let mut out = RefusingFrom {
        lines: 0,
        refused: 0,
        at_refusal: || SCRIPT.set(script.take()),
    };
    let exit = finished_sealed(&inputs, ended, true, &mut out, || ());
    let script = SCRIPT.take().expect("premise: the output was refused");
    let name = run.state.path().join(RECORD);
    let text = std::fs::read_to_string(name).expect("a record at the name");
    let stands: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((exit, stands), (1, amended));
    let steps: Vec<RecordStep> = script.reached.iter().map(|(step, _)| *step).collect();
    assert!(steps.contains(&RecordStep::Unlink), "premise: {steps:?}");
    let own = [
        RecordStep::Unlink,
        RecordStep::DirectoryOpen,
        RecordStep::DirectorySync,
    ];
    assert!(steps.iter().all(|step| own.contains(step)), "{steps:?}");
}

#[test]
fn an_entry_of_other_bytes_and_a_link_at_the_record_s_name_stay() {
    use super::super::cell::record::RECORD;
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let name = run.state.path().join(RECORD);
    let refused = |at_refusal: &dyn Fn()| {
        let mut out = RefusingFrom {
            lines: 0,
            refused: 0,
            at_refusal,
        };
        finished_sealed(&inputs, ended.clone(), true, &mut out, || ())
    };

    let changed = Cell::new(Vec::new());
    let exit = refused(&|| {
        let mut bytes = std::fs::read(&name).expect("premise: the published record");
        bytes.push(0xff);
        std::fs::write(&name, &bytes).unwrap();
        changed.set(bytes);
    });
    let kept = std::fs::read(&name).ok();
    let other = Some(changed.take());
    assert_eq!((exit, kept), (1, other), "other bytes stay");

    let exit = refused(&|| {
        std::fs::remove_file(&name).unwrap();
        std::os::unix::fs::symlink("another-writer-s", &name).unwrap();
    });
    let kept = std::fs::read_link(&name).ok();
    let link = Some(Path::new("another-writer-s"));
    assert_eq!((exit, kept.as_deref()), (1, link), "a link stays");
}

/// An in-place rewrite after the first read preserves the record's inode. After moving the entry aside, `cell_form::removed_as_read` rereads it through the open descriptor. The changed bytes trigger restoration of the rewritten record, and the command exits with status 1.
#[test]
fn a_record_rewritten_in_place_ahead_of_its_move_aside_stays_with_its_new_bytes() {
    use std::os::unix::fs::MetadataExt;
    use std::rc::Rc;

    use super::super::cell::record::RECORD;
    use super::super::cell::state::TAKING;
    fn numbers(path: &Path) -> Option<(u64, u64)> {
        let entry = std::fs::symlink_metadata(path).ok()?;
        Some((entry.dev(), entry.ino()))
    }
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let name = run.state.path().join(RECORD);
    let rewritten = Rc::new(Cell::new(None));
    let rewrite: Box<dyn FnOnce()> = {
        let (name, rewritten) = (name.clone(), rewritten.clone());
        Box::new(move || {
            let published = numbers(&name);
            let mut bytes = std::fs::read(&name).expect("premise: the published record");
            bytes.push(0xff);
            std::fs::write(&name, &bytes).unwrap();
            rewritten.set(Some((published, bytes)));
        })
    };
    let armed = Cell::new(Some(rewrite));
    let mut out = RefusingFrom {
        lines: 0,
        refused: 0,
        at_refusal: || TAKING.set(armed.take()),
    };
    let exit = finished_sealed(&inputs, ended, true, &mut out, || ());
    assert!(TAKING.take().is_none(), "premise: the removal ran");
    let (published, bytes) = rewritten.take().expect("premise: the rewrite ran");
    assert!(published.is_some(), "premise: the record stood");
    let left = (numbers(&name), std::fs::read(&name).ok());
    assert_eq!((exit, left), (1, (published, Some(bytes))));
    let aside = (run.state.path()).join(format!("{RECORD}.{}.aside", std::process::id()));
    assert_eq!(numbers(&aside), None, "no entry stays at the aside name");
}

/// When standard output refuses the first line, `unrepaired` creates a directory at the record's aside name, which fails the removal's rename. It returns the command's status.
pub(super) fn unrepaired(inputs: &Inputs, ended: Ended) -> i32 {
    use super::super::cell::record::RECORD;
    let aside = (inputs.state).join(format!("{RECORD}.{}.aside", std::process::id()));
    let mut out = RefusingFrom {
        lines: 0,
        refused: 0,
        at_refusal: || std::fs::create_dir(&aside).unwrap(),
    };
    finished_sealed(inputs, ended, true, &mut out, || ())
}

/// If the second publication and the removal both fail, the exit-0 record remains at `cell-record`. The command exits with status 1 and writes one line to its error stream that says `cell-record` can still state exit 0. The case uses a child process to capture that line.
#[test]
fn a_repair_that_neither_amends_nor_removes_leaves_the_record_and_says_so() {
    use super::super::cell::record::RECORD;
    use crate::exact_child;
    let id = concat!(
        module_path!(),
        "::a_repair_that_neither_amends_nor_removes_leaves_the_record_and_says_so",
    );
    let id = id.split_once("::").expect("a module").1;
    let child = exact_child::is_child(id);
    if child {
        exact_child::report(&exact_child::entered(id));
    }
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let mut published = ended.record.clone();
    published["undelivered"] = Value::Null;
    assert_eq!(published["exit"], 0, "premise");
    let exit = unrepaired(&inputs, ended);
    let name = run.state.path().join(RECORD);
    let text = std::fs::read_to_string(name).expect("a record at the name");
    let left: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((exit, left), (1, published), "the record of exit 0 stays");
    if child {
        return;
    }
    let said = said_by_a_child(id);
    let line = format!(
        "measure: {RECORD}: the record of a run whose lines were not delivered was neither amended nor removed, AlreadyExists: a record of exit 0 can stand at that name"
    );
    let told = said.iter().filter(|said| **said == line).count();
    assert_eq!(told, 1, "{said:?}");
}

/// Callers count diagnostic lines from the child run. `said_by_a_child` returns those lines only if `exact_child::credited` accepts the child's end for `id`.
fn said_by_a_child(id: &str) -> Vec<String> {
    use std::time::{Duration, Instant};

    use crate::exact_child::{self, ExactChild};
    let child = ExactChild::spawn(id, &[]).expect("the case's own child");
    let (ended, said) = child.finish_observed(Instant::now() + Duration::from_secs(60));
    assert!(exact_child::credited(id, &ended), "{ended:?}");
    said
}

/// If the removal's unlink succeeds, its directory sync returns `EIO` and the install's link returns `ENOSPC`, the record's name stays vacant. The command exits with status 1 and reports the removal and the failed install exactly once on its error stream.
#[test]
fn a_removal_unsynced_behind_its_unlink_and_a_refused_install_leave_no_entry_and_say_so() {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script, Scripted};
    use super::super::cell::record::RECORD;
    use super::super::cell::state::REFUSED;
    use crate::exact_child;
    let id = concat!(
        module_path!(),
        "::a_removal_unsynced_behind_its_unlink_and_a_refused_install_leave_no_entry_and_say_so",
    );
    let id = id.split_once("::").expect("a module").1;
    let child = exact_child::is_child(id);
    if child {
        exact_child::report(&exact_child::entered(id));
    }
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let name = run.state.path().join(RECORD);
    let unsynced = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let script = Cell::new(Some(Script {
        outcomes: vec![unsynced],
        reached: Vec::new(),
        observe: Box::new(|_| ()),
    }));
    let stood = Cell::new(false);
    let mut out = RefusingFrom {
        lines: 0,
        refused: 0,
        at_refusal: || {
            stood.set(name.is_file());
            SCRIPT.set(script.take());
            REFUSED.set(Some(libc::ENOSPC));
        },
    };
    let exit = finished_sealed(&inputs, ended, true, &mut out, || ());
    let script = SCRIPT.take().expect("premise: the output was refused");
    assert!(
        stood.get(),
        "premise: the first publication stood at the refusal"
    );
    let removal = [
        (RecordStep::Unlink, None),
        (RecordStep::DirectoryOpen, None),
        (unsynced.0, Some(unsynced.1)),
    ];
    assert_eq!(script.reached, removal, "premise: the removal's steps");
    assert_eq!(REFUSED.take(), None, "premise: the link was refused");
    assert_eq!(exit, 1);
    let gone = std::fs::symlink_metadata(&name).map_err(|error| error.kind());
    assert_eq!(gone.err(), Some(std::io::ErrorKind::NotFound));
    if child {
        return;
    }
    let said = said_by_a_child(id);
    let line = format!(
        "measure: {RECORD}: the record of a run whose lines were not delivered was removed and its amended record was not installed, StorageFull"
    );
    let told = said.iter().filter(|said| **said == line).count();
    assert_eq!(told, 1, "{said:?}");
}

/// If the removal succeeds and the install's link returns `ENOSPC`, the record's name stays vacant. If another writer puts a file at the name between the removal and the install's link, that file keeps its bytes. In both runs the command exits with status 1 and reports the removal and the failed install exactly once on its error stream, with the link's error kind or with the entry at the name.
#[test]
fn a_removed_record_whose_amended_record_is_not_installed_says_why() {
    use std::rc::Rc;

    use super::super::cell::record::RECORD;
    use super::super::cell::state::{PLACING, REFUSED};
    use crate::exact_child;
    const OTHER: &str = "another writer's record\n";
    let id = concat!(
        module_path!(),
        "::a_removed_record_whose_amended_record_is_not_installed_says_why",
    );
    let id = id.split_once("::").expect("a module").1;
    let child = exact_child::is_child(id);
    if child {
        exact_child::report(&exact_child::entered(id));
    }
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let name = run.state.path().join(RECORD);
    let left = || std::fs::read_to_string(&name).map_err(|error| error.kind());

    let stood = Cell::new(false);
    let mut out = RefusingFrom {
        lines: 0,
        refused: 0,
        at_refusal: || {
            stood.set(name.is_file());
            REFUSED.set(Some(libc::ENOSPC));
        },
    };
    let exit = finished_sealed(&inputs, ended.clone(), true, &mut out, || ());
    assert!(
        stood.get(),
        "premise: the first publication stood at the refusal"
    );
    assert_eq!(REFUSED.take(), None, "premise: the link was refused");
    let vacant = Err(std::io::ErrorKind::NotFound);
    assert_eq!((exit, left()), (1, vacant), "a refused link");

    let removed = Rc::new(Cell::new(None));
    let put: Box<dyn FnOnce()> = {
        let (name, removed) = (name.clone(), removed.clone());
        Box::new(move || {
            let entry = std::fs::symlink_metadata(&name).map_err(|error| error.kind());
            removed.set(Some(entry.err() == Some(std::io::ErrorKind::NotFound)));
            std::fs::write(&name, OTHER).unwrap();
        })
    };
    let armed = Cell::new(Some(put));
    let mut out = RefusingFrom {
        lines: 0,
        refused: 0,
        at_refusal: || PLACING.set(armed.take()),
    };
    let exit = finished_sealed(&inputs, ended, true, &mut out, || ());
    assert!(PLACING.take().is_none(), "premise: the install ran");
    assert_eq!(removed.take(), Some(true), "premise: the removal ran");
    let other = Ok(OTHER.to_owned());
    assert_eq!((exit, left()), (1, other), "another writer's entry");
    if child {
        return;
    }
    let said = said_by_a_child(id);
    for why in ["StorageFull", "an entry stands at that name"] {
        let line = format!(
            "measure: {RECORD}: the record of a run whose lines were not delivered was removed and its amended record was not installed, {why}"
        );
        let told = said.iter().filter(|said| **said == line).count();
        assert_eq!(told, 1, "{why}: {said:?}");
    }
}

/// The test runs in a child process because lowering the process-wide `RLIMIT_NOFILE` soft limit to 0 would affect other tests in the same process.
#[test]
fn a_regular_record_whose_open_fails_stays_and_the_command_says_so() {
    use super::super::cell::record::RECORD;
    use crate::exact_child;
    /// `PutBack` restores the soft descriptor limit on drop, including during a panic's unwind.
    struct PutBack(libc::rlimit);
    impl Drop for PutBack {
        fn drop(&mut self) {
            // SAFETY: `setrlimit` reads one `rlimit` through the pointer, and `self.0` lives until the call returns.
            unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const self.0) };
        }
    }
    let id = concat!(
        module_path!(),
        "::a_regular_record_whose_open_fails_stays_and_the_command_says_so",
    );
    let id = id.split_once("::").expect("a module").1;
    let limit = || {
        let mut open = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `getrlimit` writes one `rlimit` through the pointer, and `open` is a live `rlimit` of this frame.
        let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut open) };
        assert_eq!(read, 0, "premise: the descriptor limit is read");
        open
    };
    if !exact_child::is_child(id) {
        let before = limit().rlim_cur;
        let said = said_by_a_child(id);
        let kind = std::io::Error::from_raw_os_error(libc::EMFILE).kind();
        let line = format!(
            "measure: {RECORD}: the record of a run whose lines were not delivered was neither amended nor removed, {kind:?}: a record of exit 0 can stand at that name"
        );
        let told = said.iter().filter(|said| **said == line).count();
        assert_eq!(told, 1, "{said:?}");
        let behind = limit().rlim_cur;
        assert!(before > 0, "premise: the parent may open descriptors");
        assert_eq!(behind, before, "the parent's soft limit stays");
        return;
    }
    exact_child::report(&exact_child::entered(id));
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let mut published = ended.record.clone();
    published["undelivered"] = Value::Null;
    assert_eq!(published["exit"], 0, "premise");
    let name = run.state.path().join(RECORD);
    let open = limit();
    let limited = |to: libc::rlimit| {
        // SAFETY: `setrlimit` reads one `rlimit` through the pointer, and `to` lives until the call returns.
        let set = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const to) };
        assert_eq!(set, 0, "premise: the descriptor limit is set");
    };
    let closed = libc::rlimit {
        rlim_cur: 0,
        ..open
    };
    let (unopened, lowered) = (Cell::new(None), Cell::new(None));
    let mut out = RefusingFrom {
        lines: 0,
        refused: 0,
        at_refusal: || {
            let put_back = lowered.take().unwrap_or_else(|| PutBack(open));
            limited(closed);
            lowered.set(Some(put_back));
        },
    };
    let hold = || {
        let regular = name.symlink_metadata().is_ok_and(|entry| entry.is_file());
        let refused = std::fs::File::open(&name).map_err(|error| error.raw_os_error());
        unopened.set(Some((regular, refused.err())));
        drop(lowered.take());
    };
    let exit = finished_sealed(&inputs, ended, true, &mut out, hold);
    let restored = limit().rlim_cur;
    assert_eq!(restored, open.rlim_cur, "premise: the limit is put back");
    let unopened = unopened.take();
    let regular_and_refused = Some((true, Some(Some(libc::EMFILE))));
    assert_eq!(unopened, regular_and_refused, "premise: the open failed");
    let text = std::fs::read_to_string(name).expect("a record at the name");
    let left: Value = serde_json::from_str(&text).unwrap();
    assert_eq!((exit, left), (1, published), "the record of exit 0 stays");
}

/// The final seal runs as locked only where the record's name is read as a regular file or as free. A name that cannot be read counts as standing, as in every other check of the run's names: where the state path leads to an entry that is no directory, so the lookup of the record's name fails with another error than a missing entry, the seal runs as one that holds no lock, and the printed record states the end as unsynced in that seal's word.
#[test]
fn the_final_seal_takes_a_record_name_it_cannot_read_as_standing() {
    let (state, elsewhere) = (Dir::new(), Dir::new());
    let file = elsewhere.path().join("no-directory");
    std::fs::write(&file, "a file at the state path\n").unwrap();
    let unread = Inputs {
        state: file.clone(),
        ..inputs(state.path(), false)
    };
    let lookup = std::fs::symlink_metadata(file.join("cell-record")).unwrap_err();
    assert_ne!(lookup.kind(), std::io::ErrorKind::NotFound, "premise");
    let failed = Ended {
        exit: 1,
        measures: Vec::new(),
        record: json!({"cut": "a run that ended early", "exit": 1}),
    };
    let mut out = Vec::new();
    let exit = finished_sealed(&unread, failed, true, &mut out, || ());
    let printed = String::from_utf8(out).unwrap();
    assert_eq!(exit, 1);
    assert!(printed.contains("\"unsynced\":\"WouldBlock\""), "{printed}");
    let kept = std::fs::read_to_string(&file).unwrap();
    assert_eq!(kept, "a file at the state path\n");
}

/// The final seal leaves a link at the record's name where its own read of that name fails, under a held owner lock. A link that the retirement refused stands at the record's name, and the run holds the directory's owner lock. The state path is spelled long: the held form of the locked directory, as the driver seals through it, with `/.` behind it as often as fits into the longest path a lookup takes. The directory is still opened by that path, and the lookup of the record's name below it, which is longer, fails as too long: an error that is no missing entry, at the lookups by the name and not at the directory's open. The seal runs as one that holds no lock: the printed record states the end as unsynced in that seal's word, and the link stands. A seal that ran as locked there fails both of its publications at the same lookup and then removes the entry at the record's name through the directory, which it opens by the path that still fits: with the seal's own read taken as a missing entry, this case ends with the link gone.
#[test]
fn the_final_seal_leaves_a_link_at_a_record_name_it_cannot_read() {
    use super::super::cell::record::RECORD;
    let state = Dir::new();
    let link = state.path().join(RECORD);
    std::os::unix::fs::symlink("another-writer-s", &link).unwrap();
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let sealed_in = sealing_inputs(&inputs(state.path(), false), Some(&lock));
    let before = entries(state.path());
    // The bound of a path counts its closing byte, so a lookup takes one byte less.
    let longest = libc::PATH_MAX as usize - 1;
    let mut spelled = sealed_in.state.as_os_str().to_owned();
    while spelled.len() + 2 <= longest {
        spelled.push("/.");
    }
    let spelled = PathBuf::from(spelled);
    let opened = std::fs::read_dir(&spelled).map(Iterator::count);
    assert_eq!(
        opened.ok(),
        Some(before.len()),
        "premise: the directory opens"
    );
    let lookup = std::fs::symlink_metadata(spelled.join(RECORD)).unwrap_err();
    assert_ne!(lookup.kind(), std::io::ErrorKind::NotFound, "premise");
    let unread = Inputs {
        state: spelled,
        ..sealed_in
    };
    let failed = Ended {
        exit: 1,
        measures: Vec::new(),
        record: json!({"cut": "a run that ended early", "exit": 1}),
    };
    let mut out = Vec::new();
    let exit = finished_sealed(&unread, failed, true, &mut out, || ());
    let printed = String::from_utf8(out).unwrap();
    let kept = std::fs::read_link(&link).ok();
    assert_eq!(
        kept.as_deref(),
        Some(Path::new("another-writer-s")),
        "the link stands"
    );
    assert_eq!(entries(state.path()), before, "every entry stays");
    assert_eq!(exit, 1);
    assert!(printed.contains("\"unsynced\":\"WouldBlock\""), "{printed}");
}

/// The driver publishes its samples and its capture samples, and seals its record, under the lock of `publishing` alone, by its source: each of the three is called once in the driver, the samples under the lock that `publishing` gave, the capture samples with what it gave, and the final seal as locked only where it gave one. No device-free case can run the driver, so its text is held.
#[test]
fn the_driver_publishes_and_seals_under_the_lock_of_publishing_alone() {
    let source = include_str!("measure.rs");
    let driver = source.split("\nfn measured(").nth(1).expect("the driver");
    let driver = driver.split("\n}\n").next().unwrap();
    let once = [
        "let claim = match left.claim(&lock) {\n        Ok(claim) => claim,\n        Err(reason) => return usage(&reason),\n    };",
        "let pinned = untouched(sealing.as_ref(), outputs.as_ref());\n    let publishing = publishing_as(pinned, retired, &line, &claim);",
        "let copy = match (&ran, publishing) {\n        (Ok(ran), Some(lock)) => {\n            published_sealed(Some(lock), SAMPLES, ran.samples.text(), &Pinned::of)\n        }\n        _ => None,\n    };",
        "shed_capture(publishing, captured, &Pinned::of)",
        "let locked = publishing.is_some();",
        "finished_sealed(&sealed_in, ended, locked, &mut Printed, hold)",
    ];
    for text in once {
        assert_eq!(driver.matches(text).count(), 1, "{text}");
    }
    for call in ["published_sealed(", "shed_capture(", "finished_sealed("] {
        assert_eq!(driver.matches(call).count(), 1, "{call}");
    }
    for other in ["published_as(", "published_capture(", "finished_held("] {
        assert_eq!(driver.matches(other).count(), 0, "{other}");
    }
    // The identity claim is read under the admission's lock, which the retirement's road consumes.
    let at = |text: &str| driver.find(text).expect("counted above");
    assert!(at(once[0]) < at("= retired_earlier(&held, "));
}

/// A writer that holds the owner lock alone publishes in the gap. The cell's own measure takes the owner lock by the state directory's name and never the run's guard, so it can publish a record and samples in the admitted directory while a run of this entry holds no owner lock. A run that retired those names at its admission then takes no lock to seal under and writes nothing: neither its samples nor its capture samples are published, its final seal writes and removes nothing, and the writer's record and samples stand byte for byte, the samples with the digest the writer's record states.
#[test]
fn a_writer_under_the_owner_lock_alone_in_the_gap_keeps_the_record_and_samples_it_published() {
    use super::super::cell::record::{RECORD, SAMPLES};
    use super::measure::publishing;
    let (state, device) = (Dir::new(), Dir::new());
    let admitted = AdmittedDir::at(state.path()).unwrap();
    let numbers = admitted.identity();
    assert!(numbers.is_some(), "premise: the directory's numbers");
    let absent = pinned_now(&admitted);
    assert!(absent.is_some(), "premise: the pin behind the retirement");
    // The gap: the run holds its guard and no owner lock. The writer takes the owner lock by the name, publishes under it and ends.
    let writer = resealed_free(state.path(), &admitted, false).expect("the writer's owner lock");
    let samples = "the writer's samples\n";
    let digest = published_as(Some(&writer), SAMPLES, samples).expect("the writer's samples");
    let record = format!("{{\"samples_sha256\":\"{digest}\"}}\n");
    std::fs::write(state.path().join(RECORD), &record).unwrap();
    drop(writer);
    let before = entries(state.path());

    // The run's end, by the driver's steps: the lock taken again, the lock to publish under, both publications and the final seal.
    let custody = resealed_taken(state.path(), &admitted, (true, absent.as_ref()));
    let publishing = publishing(custody.as_ref(), true);
    let stored = published_sealed(publishing, SAMPLES, "the run's samples\n", &Pinned::of);
    let (mut whole, _) = played(&plan(), &device);
    assert!(whole.samples.whole(), "premise: capture samples to publish");
    let captured = shed_capture(publishing, &mut whole, &Pinned::of);
    let sealed_in = sealing_inputs(&inputs(state.path(), false), custody.as_ref());
    let ended = Ended {
        exit: 1,
        measures: Vec::new(),
        record: json!({"exit": 1}),
    };
    let mut out = Vec::new();
    let exit = finished_sealed(&sealed_in, ended, publishing.is_some(), &mut out, || ());
    assert!(custody.is_none(), "no lock to seal under");
    assert!(stored.is_none() && captured.is_none(), "nothing published");
    assert_eq!(exit, 1);
    assert_eq!(entries(state.path()), before, "every entry of the writer's");
    let kept = std::fs::read(state.path().join(SAMPLES)).unwrap();
    assert_eq!(sha256_of(&kept), digest, "the samples the record states");
    let stated = std::fs::read_to_string(state.path().join(RECORD)).unwrap();
    assert_eq!(stated, record, "the writer's record");
}

/// A run publishes and seals only in a directory that still states the run. Under the lock it ends with, the identity record of the directory that lock holds is read again: with the run's own line there the lock is the one to publish under, and with no record, with another run's line, or with an entry that is no regular file, the run publishes under no lock, retired or not, and leaves every entry as it stands. A directory that a command of the cell cleared and claimed for another run while this run held no owner lock reads so: its numbers are the admitted ones and none of the retired names stands in it.
#[test]
fn a_run_publishes_only_where_the_locked_directory_still_states_the_run() {
    use super::super::cell::record::{IDENTITY, identity as stated};
    use super::measure::{Claim, publishing_as};
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let device = probed(&inputs);
    let line = stated(&inputs.base(), &device.serial, &device.namespace);
    let elsewhere = Inputs {
        run: "another-run-1".to_owned(),
        ..inputs.clone()
    };
    let another = stated(&elsewhere.base(), &device.serial, &device.namespace);
    assert!(another != line, "premise: two runs");
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let claimed = || Claim::under(&lock).expect("premise: the claim's names are read");
    let named = state.path().join(IDENTITY);
    let unclaimed = claimed();
    assert!(
        publishing_as(Some(&lock), true, &line, &unclaimed).is_none(),
        "no record"
    );
    // The claim is read with the run's own record in place, as behind an admission; the record's bytes are then changed in place, so the entry stays the one the claim holds and the line alone refuses.
    std::fs::write(&named, &line).unwrap();
    let claim = claimed();
    let claim = &claim;
    assert!(
        publishing_as(Some(&lock), true, &line, claim).is_some(),
        "the run's own"
    );
    assert!(publishing_as(None, true, &line, claim).is_none(), "no lock");
    std::fs::write(&named, &another).unwrap();
    let before = entries(state.path());
    for retired in [true, false] {
        let refused = publishing_as(Some(&lock), retired, &line, claim).is_none();
        assert!(refused, "another run's record, retired: {retired}");
    }
    assert_eq!(entries(state.path()), before, "the other run's record");
    std::fs::remove_file(&named).unwrap();
    std::fs::create_dir(&named).unwrap();
    let refused = publishing_as(Some(&lock), true, &line, claim).is_none();
    assert!(refused, "no file");
}

/// A run publishes and seals only where the identity claim stands as the run's admission left it: the entry at the identity record's name and what stands at the name of the cell's claim mark. Under the admission's lock the run reads both, and under the lock it ends with the same must stand at each, beside the run's own identity line. With the record the admission left and the mark's name free at both reads, the lock is the one to publish under. A record that was removed and claimed again since, with this run's own line and no mark left, is another entry than the one the admission held: the run publishes under no lock, retired or not, and every entry stays. A mark that stands at the end where none stood at the admission is another command's claim as well; a directory or a link at the name counts as a file does. With a mark left by the run's own admission, as a claim whose end the cell could not prove leaves one, the run publishes while that entry stands; another file at the name with the same bytes, and a mark that went, give it no lock. The claim of an admission that left the identity unsynced in a directory that states no record of the run gives none either.
#[test]
fn a_run_publishes_only_where_the_claim_stands_as_its_admission_left_it() {
    use super::super::cell::record::{IDENTITY, identity as stated};
    use super::measure::{Claim, publishing_as};
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let device = probed(&inputs);
    let line = stated(&inputs.base(), &device.serial, &device.namespace);
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let record = state.path().join(IDENTITY);
    std::fs::write(&record, &line).unwrap();
    let named = state.path().join("cell-identity.tmp");
    let publishes =
        |claim: &Claim, retired| publishing_as(Some(&lock), retired, &line, claim).is_some();
    let claimed = || Claim::under(&lock).expect("the claim's names are read");

    let free = claimed();
    assert!(publishes(&free, true), "as the admission left it");
    std::fs::write(&named, &line).unwrap();
    let before = entries(state.path());
    for retired in [true, false] {
        assert!(!publishes(&free, retired), "a claim since: {retired}");
    }
    assert_eq!(entries(state.path()), before, "every entry stays");
    std::fs::remove_file(&named).unwrap();
    std::fs::create_dir(&named).unwrap();
    assert!(!publishes(&free, true), "a directory at the name");
    std::fs::remove_dir(&named).unwrap();
    std::os::unix::fs::symlink("nowhere", &named).unwrap();
    assert!(!publishes(&free, true), "a link at the name");
    std::fs::remove_file(&named).unwrap();
    assert!(publishes(&free, true), "free again");

    std::fs::write(&named, &line).unwrap();
    let left = claimed();
    for retired in [true, false] {
        assert!(publishes(&left, retired), "the entry it left: {retired}");
    }
    std::fs::remove_file(&named).unwrap();
    assert!(!publishes(&left, true), "a mark that went");
    std::fs::write(&named, &line).unwrap();
    assert!(!publishes(&left, true), "another file of its bytes");
    std::fs::remove_file(&named).unwrap();
    assert!(!publishes(&Claim::Elsewhere, true), "a claim of no record");

    // The record is removed and claimed again with the run's own line, and the claim's mark is gone again: the directory reads as it did, by its names and its bytes.
    assert!(publishes(&free, true), "premise: the first claim stands");
    std::fs::remove_file(&record).unwrap();
    std::fs::write(&record, &line).unwrap();
    let before = entries(state.path());
    for retired in [true, false] {
        assert!(
            !publishes(&free, retired),
            "a record claimed again: {retired}"
        );
    }
    assert_eq!(entries(state.path()), before, "every entry stays");
    assert!(publishes(&claimed(), true), "a claim read since");
}

/// The driver's name of the claim mark is the cell's. The cell keeps its constant private, so the driver spells the mark as the identity record's name with the staging suffix and reads the claim's second entry there. Where the cell's source states a claim mark, as this tree's does, the name it states is that spelling, and the cell's admission removes an entry of one link at the spelling as a cut claim's mark; the start commit's cell states no mark and leaves the entry. An entry at the spelling is the claim's mark to the driver in both: a claim read ahead of it does not stand behind it.
#[test]
fn the_driver_s_name_of_the_claim_mark_is_the_cell_s() {
    use super::super::cell::record::IDENTITY;
    use super::measure::Claim;
    let spelled = format!("{IDENTITY}.tmp");
    let cell = include_str!("../cell/measure.rs");
    let marks = cell.matches("const CLAIM_MARK: &str = ").count();
    assert!(marks <= 1, "one claim mark at the most");
    let stated = format!("const CLAIM_MARK: &str = \"{spelled}\";");
    assert_eq!(cell.matches(stated.as_str()).count(), marks, "{stated}");
    let driver = include_str!("measure.rs");
    let read = "mark: entry_at(held, &format!(\"{}.tmp\", record::IDENTITY))?,";
    assert_eq!(driver.matches(read).count(), 1, "the claim's second entry");

    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    let mark = state.path().join(&spelled);
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let free = Claim::under(&lock).expect("the claim is read");
    std::fs::write(&mark, "a cut claim's\n").unwrap();
    assert!(!free.stands(&lock), "an entry at the spelling is the mark");
    drop((free, lock));
    let refused = Cell::new(None);
    let admitted = probing_once_free(&inputs, &refused, |_| Ok(probed(&inputs)));
    assert!(admitted.is_ok(), "{:?}", admitted.err());
    assert_eq!(
        mark.exists(),
        marks == 0,
        "the cell's admission and its mark"
    );
}

/// A claim's descriptors pin the record and mark inodes after unlinking, so replacements at the same paths have distinct (dev, ino) pairs and `claim.stands(&lock)` returns false. At each `open_on` call, a directory entry or a claim descriptor pins the inode being counted.
#[test]
fn a_claim_keeps_the_entries_it_read_open_while_it_lives() {
    use super::super::cell::record::IDENTITY;
    use super::measure::Claim;
    use std::os::unix::fs::MetadataExt;
    let state = Dir::new();
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let names = [IDENTITY.to_owned(), format!("{IDENTITY}.tmp")];
    let [record, mark] = names.map(|name| state.path().join(name));
    let made = || {
        let numbers = |entry: &PathBuf| {
            std::fs::write(entry, "a run's line\n").unwrap();
            let entry = std::fs::symlink_metadata(entry).unwrap();
            (entry.dev(), entry.ino())
        };
        [numbers(&record), numbers(&mark)]
    };
    let first = made();
    assert_eq!(
        first.map(open_on),
        [0, 0],
        "premise: none ahead of the read"
    );
    let claim = Claim::under(&lock).expect("the claim is read");
    assert_eq!(first.map(open_on), [1, 1], "one descriptor on each entry");
    drop(claim);
    assert_eq!(first.map(open_on), [0, 0], "none behind the claim's drop");
    let claim = Claim::under(&lock).expect("the claim is read again");
    assert!(claim.stands(&lock), "premise: the claim as it was read");
    std::fs::remove_file(&record).unwrap();
    std::fs::remove_file(&mark).unwrap();
    assert_eq!(first.map(open_on), [1, 1], "behind the entries' removal");
    let second = made();
    assert!(second[0] != first[0] && second[1] != first[1], "{second:?}");
    assert!(!claim.stands(&lock), "a record and a mark made since");
}

/// A run whose pin of its three output names was not read is cut ahead of the bind. Every seal of a run is held to that pin, so a run with none could publish nothing behind its arms. A pin that was not read, as below a level that is no directory, cuts the run by the state's variable with the standing that its step leaves ahead of the bind, for each step a mappings file asks of the bind. The run's end over that cut prints the `RECORD` alone, with exit 1 and the cut's words, and for a run with no bind on record the hand-back asks no release. No device-free case can run the driver, so its order is held by its source: the retirement, the pin, this hold, then the limit's check and the bind in one chain, whose refusal goes to the hand-back, so no bind is made and no arm runs.
#[test]
fn a_run_whose_pin_of_its_output_names_was_not_read_is_cut_ahead_of_the_bind() {
    use super::super::cell::record::RECORD;
    use super::measure::{OUTPUTS_UNREAD, Outputs, pin_read, unwound};
    let state = Dir::new();
    let inputs = inputs(state.path(), false);
    std::fs::write(state.path().join(RECORD), "an earlier run's\n").unwrap();
    let unread = Outputs::read(&state.path().join(RECORD).join("below-a-file"));
    assert!(unread.is_err(), "premise: a pin that is not read");
    let steps = [
        Binding::Bind,
        Binding::Reuse,
        Binding::RemoveThenBind,
        Binding::Refuse,
    ];
    for step in steps {
        let cut = format!("{OUTPUTS_UNREAD}: NotADirectory");
        let cut = (cut, standing_of(step));
        assert_eq!(pin_read(unread.as_ref(), step), Err(cut), "{step:?}");
    }
    assert!(OUTPUTS_UNREAD.starts_with("KESTRIKE_CELL_STATE: "));

    let device = probed(&inputs);
    let cut = pin_read(unread.as_ref(), device.step).expect_err("the cut");
    let (why, standing) = cut;
    let guard = AdmittedDir::at(state.path()).unwrap();
    let binder = Releasing {
        state: state.path().to_owned(),
        asked: Cell::new(0),
        asks: Default::default(),
    };
    let held = (&binder as &dyn Steps, &guard);
    let released = unwound(&device, standing, held, u64::MAX);
    assert_eq!(binder.asked.get(), 0, "no release is asked");
    let tools = shell_pinned();
    let end = End {
        inputs: &inputs,
        kind: "made",
        tools: &tools,
        sealing: None,
        samples: None,
        limit_us: clock_us().unwrap() + 600_000_000,
        rate: 3,
        restart_span_s: 120,
        saturation: None,
        spans: &[],
        seal: &Pinned::of,
    };
    let ended = end.judged(Err(why.clone()), None, released, provenance());
    let mut out = Vec::new();
    let exit = finished_sealed(&inputs, ended, false, &mut out, || ());
    let printed = String::from_utf8(out).unwrap();
    let record = printed.strip_prefix("\nRECORD ").expect("the record alone");
    let record: Value = serde_json::from_str(record).unwrap();
    assert_eq!(exit, 1);
    assert_eq!((&record["exit"], &record["cut"]), (&json!(1), &json!(why)));
    assert_eq!(record["measures"], json!(0), "no line of either arm");

    let source = include_str!("measure.rs");
    let driver = source.split("\nfn measured(").nth(1).expect("the driver");
    let driver = driver.split("\n}\n").next().unwrap();
    let order = [
        "= retired_earlier(&held, &device.boot, left, standing_of(device.step));",
        "let outputs = Outputs::under(&lock);",
        "} = match earlier\n        .and_then(|()| pin_read(outputs.as_ref(), device.step))\n        .and_then(|()| timely(&mut now, limit_us, &device, lock))\n        .and_then(|lock| {",
        "let binding = bind(&device, manifest, &binder, lock, clock, &inputs.base())?;",
        "Err((why, standing)) => unbound(why, standing),",
    ];
    for step in order {
        assert_eq!(driver.matches(step).count(), 1, "{step}");
    }
    let places = order.map(|step| driver.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
}

/// `pin_read` reports an `Outputs::read` error as `OUTPUTS_UNREAD: {kind:?}`. Missing output entries form a valid pin.
#[test]
fn the_cut_of_an_unread_pin_names_the_kind_of_the_read_s_error() {
    use super::measure::{OUTPUTS_UNREAD, Outputs, pin_read};
    let state = Dir::new();
    let file = state.path().join("a-file");
    std::fs::write(&file, "no directory\n").unwrap();
    let link = state.path().join("a-loop");
    std::os::unix::fs::symlink(&link, &link).unwrap();
    let looped = std::io::Error::from_raw_os_error(libc::ELOOP).kind();
    let unread = [(&file, std::io::ErrorKind::NotADirectory), (&link, looped)];
    for (held, kind) in unread {
        let read = Outputs::read(held);
        let found = read.as_ref().err().map(std::io::Error::kind);
        assert_eq!(found, Some(kind), "the read returns its error");
        let cut = pin_read(read.as_ref(), Binding::Bind).expect_err("the cut");
        let words = format!("{OUTPUTS_UNREAD}: {kind:?}");
        assert_eq!(cut, (words, standing_of(Binding::Bind)));
    }
    let absent = Outputs::read(state.path());
    assert_eq!(pin_read(absent.as_ref(), Binding::Bind), Ok(()));
}

/// A pin of the three output names that was read lets the run go on to its bind. A directory with no entry at any of the three names reads as a pin of three absent names, and so does one with an earlier run's file at each: the hold returns no cut for either, for each step a mappings file asks of the bind. A missing entry is no unread pin.
#[test]
fn a_pin_of_the_output_names_that_was_read_lets_the_run_go_on_to_its_bind() {
    use super::super::cell::record::{RECORD, SAMPLES};
    use super::measure::{Outputs, pin_read};
    let state = Dir::new();
    let steps = [
        Binding::Bind,
        Binding::Reuse,
        Binding::RemoveThenBind,
        Binding::Refuse,
    ];
    let absent = Outputs::read(state.path());
    assert!(absent.is_ok(), "no entry at any name");
    for name in [RECORD, SAMPLES, CAPTURE_SAMPLES] {
        std::fs::write(state.path().join(name), "an earlier run's\n").unwrap();
    }
    let standing = Outputs::read(state.path());
    assert!(standing.is_ok(), "a file at each name");
    for step in steps {
        assert_eq!(pin_read(absent.as_ref(), step), Ok(()), "{step:?}");
        assert_eq!(pin_read(standing.as_ref(), step), Ok(()), "{step:?}");
    }
}

/// A claim that cannot be read refuses the run by the state's variable, ahead of the retirement of an earlier run's files and of the bind. The read of the claim's two entries returns every error of an open but a missing entry: a level that is no directory is such an error, and a directory with no entry at either name reads as a claim of nothing at both. The run's step turns an error of that read into the refusal by the state's variable, with the error's kind, for an admission that left nothing unsynced as for one that left its own record unsynced, and with the entries read it goes on. An admission that left the identity unsynced in a directory that states no record of the run reads nothing. An earlier run's record, samples and capture samples stand as they stood behind the refusal. No device-free case can run the driver, so its order is held by its source: the input checks behind the admission, the claim's read with its refusal through `usage`, whose status is 2 as for every refused input, then the retirement, then the bind.
#[test]
fn a_claim_that_cannot_be_read_refuses_the_run_ahead_of_the_retirement_and_the_bind() {
    use super::super::cell::record::{RECORD, SAMPLES};
    use super::measure::{CLAIM_UNREAD, Claim};
    let state = Dir::new();
    for name in [RECORD, SAMPLES, CAPTURE_SAMPLES] {
        std::fs::write(state.path().join(name), "an earlier run's\n").unwrap();
    }
    let lock = OwnerLock::acquire(state.path()).unwrap();
    let before = entries(state.path());
    let below = state.path().join(RECORD).join("below-a-file");
    let unread = Claim::read(&below).err().map(|error| error.kind());
    assert_eq!(unread, Some(std::io::ErrorKind::NotADirectory));
    assert!(Claim::read(state.path()).is_ok(), "no entry at either name");

    let unread = |_: &OwnerLock| Claim::read(&below);
    for left in [Unsynced::Nothing, Unsynced::Own("unsynced".to_owned())] {
        let refused = left.claim_by(&lock, unread).err();
        let stated = format!("{CLAIM_UNREAD}: NotADirectory");
        assert_eq!(refused, Some(stated), "{left:?}");
        assert!(left.claim(&lock).is_ok(), "a missing entry: {left:?}");
    }
    assert!(CLAIM_UNREAD.starts_with("KESTRIKE_CELL_STATE: "));
    let reads = Cell::new(0u32);
    let counted = |lock: &OwnerLock| {
        reads.set(reads.get() + 1);
        Claim::under(lock)
    };
    let elsewhere = Unsynced::Elsewhere("left".to_owned()).claim_by(&lock, counted);
    assert!(matches!(elsewhere, Ok(Claim::Elsewhere)), "no claim");
    assert_eq!(reads.get(), 0, "nothing is read for it");
    assert_eq!(entries(state.path()), before, "no earlier file is retired");

    let source = include_str!("measure.rs");
    let usage = "fn usage(why: &str) -> i32 {\n    said::said(format_args!(\"measure: {why}\\n{USAGE}\\n{NOTE}\"));\n    2\n}";
    assert_eq!(source.matches(usage).count(), 1, "the refusal's status");
    let driver = source.split("\nfn measured(").nth(1).expect("the driver");
    let driver = driver.split("\n}\n").next().unwrap();
    let steps = [
        "if let Some(name) = retired_input(var, &inputs, &lock, &left) {",
        "let claim = match left.claim(&lock) {\n        Ok(claim) => claim,\n        Err(reason) => return usage(&reason),\n    };",
        "= retired_earlier(&held, &device.boot, left, standing_of(device.step));",
        "let binding = bind(&device, manifest, &binder, lock, clock, &inputs.base())?;",
    ];
    for step in steps {
        assert_eq!(driver.matches(step).count(), 1, "{step}");
    }
    let places = steps.map(|step| driver.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
}

/// A run publishes under the lock it ends with only where none of the names it retired stands, whichever way it came by the lock: a lock in custody was taken again behind the bind's release, as the lock taken again behind a tenure was. An entry at the record's, the samples' or the capture samples' name leaves a run that retired them no lock to publish under; a run whose retirement was refused publishes under it, and so does a run under a mappings record alone, which under a lock in custody is its own bind.
#[test]
fn a_run_publishes_under_no_lock_where_a_name_it_retired_stands() {
    use super::super::cell::binding::mappings_path;
    use super::super::cell::record::{RECORD, SAMPLES};
    use super::measure::publishing;
    let state = Dir::new();
    let lock = OwnerLock::acquire(state.path()).unwrap();
    assert!(publishing(Some(&lock), true).is_some(), "a clean directory");
    assert!(publishing(None, true).is_none() && publishing(None, false).is_none());
    for name in [RECORD, SAMPLES, CAPTURE_SAMPLES] {
        let named = state.path().join(name);
        std::fs::write(&named, "another run's\n").unwrap();
        let before = entries(state.path());
        assert!(publishing(Some(&lock), true).is_none(), "{name}");
        assert!(
            publishing(Some(&lock), false).is_some(),
            "unretired: {name}"
        );
        assert_eq!(entries(state.path()), before, "{name}");
        std::fs::remove_file(&named).unwrap();
    }
    std::fs::write(mappings_path(state.path()), "the run's own bind\n").unwrap();
    assert!(publishing(Some(&lock), true).is_some(), "a mappings record");
}

/// A run that names a step gate is refused by the variable's name, whatever the variable holds, and a run that names none is not.
#[test]
fn a_run_that_names_a_step_gate_is_refused_by_the_variable_s_name() {
    let refusal = Some("KESTRIKE_CELL_STEP: this entry takes no step gate");
    for value in ["3,4", ""] {
        let step = |name: &str| (name == "KESTRIKE_CELL_STEP").then(|| value.into());
        assert_eq!(stepped(&step), refusal, "{value:?}");
    }
    assert_eq!(stepped(&unset), None);
    let other = |name: &str| (name == "KESTRIKE_CELL_SHAPE").then(|| "3,4".into());
    assert_eq!(stepped(&other), None);
}

/// The case runs under every class of the cell but `characterization`, which it refuses by the variable's name.
#[test]
fn the_class_characterization_is_refused_and_each_other_class_admitted() {
    assert_eq!(
        CLASSES,
        ["baseline", "noise", "characterization", "candidate"]
    );
    for class in CLASSES {
        let refused = class_admitted(class).err();
        match class {
            "characterization" => {
                let named = refused.is_some_and(|why| why.starts_with("KESTRIKE_CELL_CLASS: "));
                assert!(named, "{class}");
            }
            _ => assert_eq!(refused, None, "{class}"),
        }
    }
}

/// The five phases' clock hands every reading on, and reads the serving thread's processor clock at the first reading and at each reading a grain or more behind the last one it kept. The processor time of a span is the time between the first and the last kept reading inside it, and none where fewer than two lie inside.
#[test]
fn the_metered_clock_reads_the_processor_clock_once_a_grain_and_sums_inside_a_span() {
    let (now, cpu, reads) = (Cell::new(1_000u64), Cell::new(500u64), Cell::new(0u32));
    let clock = || {
        now.set(now.get() + 2_500);
        Some(now.get())
    };
    let processor = || {
        reads.set(reads.get() + 1);
        cpu.set(cpu.get() + 9_000);
        Some(cpu.get())
    };
    let mut metered = Metered::over(clock, processor);
    let readings: Vec<u64> = (0..13).map(|_| metered.reading().unwrap()).collect();
    let all: Vec<u64> = (1..=13).map(|at| 1_000 + at * 2_500).collect();
    assert_eq!(readings, all, "every reading is the clock's");
    assert_eq!(CPU_GRAIN_US, 10_000);
    assert_eq!(
        reads.get(),
        4,
        "at 3,500, 13,500, 23,500 and 33,500 microseconds"
    );
    let windowed = |cpu_us, window_us| Some(Windowed { cpu_us, window_us });
    assert_eq!(metered.between(3_500, 33_500), windowed(27_000, 30_000));
    assert_eq!(metered.between(3_501, 33_499), windowed(9_000, 10_000));
    assert_eq!(
        metered.between(13_500, 23_499),
        None,
        "one kept reading inside"
    );
    assert_eq!(metered.between(40_000, 50_000), None);

    let mut unread = Metered::over(|| Some(7), || None);
    assert_eq!(unread.reading(), Some(7));
    assert_eq!(unread.between(0, 10), None);
    let mut stopped = Metered::over(|| None, || Some(1));
    assert_eq!(stopped.reading(), None);
}

/// The metered clock keeps its pairs in memory it reserves fallibly: a reservation that is refused ends the keeping and cuts nothing. Every reading behind it is still the clock's, the processor clock is read no more, and no span states a processor time, a span that lay whole ahead of the refusal among them.
#[test]
fn a_refused_reservation_ends_the_metered_clock_s_keeping_and_no_reading() {
    let (now, reads) = (Cell::new(0u64), Cell::new(0u32));
    let clock = || {
        now.set(now.get() + 10_000);
        Some(now.get())
    };
    let processor = || {
        reads.set(reads.get() + 1);
        Some(u64::from(reads.get()) * 7_000)
    };
    let mut metered = Metered::over(clock, processor);
    let kept: Vec<u64> = (0..3).map(|_| metered.reading().unwrap()).collect();
    assert_eq!(kept, [10_000, 20_000, 30_000]);
    let whole = Some(Windowed {
        cpu_us: 14_000,
        window_us: 20_000,
    });
    assert_eq!(metered.between(10_000, 30_000), whole);
    assert_eq!(metered.reading_by(|_| false), Some(40_000), "the refusal");
    let behind: Vec<u64> = (0..3).map(|_| metered.reading().unwrap()).collect();
    assert_eq!(
        behind,
        [50_000, 60_000, 70_000],
        "every reading is the clock's"
    );
    assert_eq!(reads.get(), 3, "no processor reading behind the refusal");
    assert_eq!(metered.between(10_000, 30_000), None);
    assert_eq!(metered.between(0, u64::MAX), None);
}

/// The arm "none"'s saturation span states the count of the rows the span sampled, the span's microseconds by its two readings, and the processor time with its window that it is handed for those two readings; samples with no closed saturation span state none.
#[test]
fn the_saturation_span_of_the_five_phases_states_its_rows_its_length_and_its_processor_time() {
    let none = five(&Dir::new());
    let text = none.samples.text();
    let mut inside = false;
    let mut rows = Counted::default();
    let mut readings = Vec::new();
    for line in text.lines().skip(1) {
        let value: Value = serde_json::from_str(line).unwrap();
        if value["phase"] == "saturation" {
            inside = value.get("begin_us").is_some();
            readings.extend(value["begin_us"].as_u64().or(value["end_us"].as_u64()));
        } else if inside && value.is_array() {
            rows.completed += 1;
            let get = value[3] == "get";
            rows.hits += u64::from(get && value[6] == "hit");
            rows.refused += u64::from(get && value[6] == "refused");
            rows.failed += u64::from(get && value[6] == "error");
        }
    }
    let [begin_us, end_us] = readings[..] else {
        panic!("{readings:?}");
    };
    assert!(rows.hits > 0 && rows.completed >= rows.hits && end_us > begin_us);
    let handed = Cell::new((0, 0));
    let window = Windowed {
        cpu_us: 31,
        window_us: 47,
    };
    let spans = phased(&none.samples);
    let span = saturated(&none.samples, &spans, |begin, end| {
        handed.set((begin, end));
        Some(window)
    });
    let stated = Saturated {
        rows,
        length_us: end_us - begin_us,
        cpu: Some(window),
        cpu_grain_us: CPU_GRAIN_US,
    };
    assert_eq!(span, Some(stated));
    assert_eq!(handed.get(), (begin_us, end_us));
    let unread = saturated(&none.samples, &spans, |_, _| None);
    let null = Saturated {
        cpu: None,
        ..stated
    };
    assert_eq!(
        unread,
        Some(null),
        "fewer than two readings inside: no processor time, and the grain"
    );

    let limited = Plan {
        limit_us: FIRST_US + 600_000,
        ..plan()
    };
    let (cut, _) = played(&limited, &Dir::new());
    assert!(cut.cut.is_some(), "premise: a tenure cut inside its steady");
    let closed = phased(&cut.samples);
    assert_eq!(saturated(&cut.samples, &closed, |_, _| Some(window)), None);
}

/// `samples` with one closed saturation span behind what it holds, from `begin_us` to `end_us`, with a row for each operation and outcome of `rows`, as the cell's writer writes them: a get under a key of its own, and a fill under the key of the row ahead of it, the get that missed and queued it.
fn saturation_behind(samples: Samples, span: (u64, u64), rows: &[(Op, Outcome)]) -> Samples {
    span_behind(samples, "saturation", span, rows)
}

/// `samples` with one closed span of `phase` behind what it holds, from `begin_us` to `end_us`, with a row for each operation and outcome of `rows`, as [`saturation_behind`] writes a saturation span's.
fn span_behind(
    mut samples: Samples,
    phase: &'static str,
    (begin_us, end_us): (u64, u64),
    rows: &[(Op, Outcome)],
) -> Samples {
    samples.begin(phase, begin_us, None).unwrap();
    let mut key = 0;
    for (at, &(op, outcome)) in rows.iter().enumerate() {
        if op != Op::Fill {
            key = at as u64;
        }
        let row = Sample {
            intended_us: begin_us,
            start_us: begin_us,
            end_us,
            op,
            key,
            bytes: 4096,
            outcome,
        };
        samples.take(row).unwrap();
    }
    samples.end(end_us).unwrap();
    samples
}

/// Samples that hold one closed saturation span and nothing ahead of it.
fn saturation(begin_us: u64, end_us: u64, rows: &[(Op, Outcome)]) -> Samples {
    saturation_behind(Samples::bounded(FILE_LIMIT), (begin_us, end_us), rows)
}

/// The member `saturation` of a run's record for `span`.
fn recorded(span: Option<Saturated>) -> Value {
    let ended = Ended {
        exit: 0,
        measures: Vec::new(),
        record: json!({"kind": "made"}),
    };
    let driven = Driven {
        saturation: span,
        spans: Vec::new(),
        owed: Owed::plain("made"),
        rate: 3,
        restart_span_s: 120,
        install_run: 16,
    };
    amended(ended, None, None, driven).record["saturation"].clone()
}

/// The member `saturation` of a run whose five phases read their clock at each of `readings` and whose saturation span ran from `begin_us` to `end_us`. The serving thread's processor clock gains 4,000 microseconds between two reads of it.
fn metered_saturation(readings: &[u64], (begin_us, end_us): (u64, u64)) -> Value {
    let (mut left, spent) = (readings.iter().copied(), Cell::new(0u64));
    let processor = || {
        spent.set(spent.get() + 4_000);
        Some(spent.get())
    };
    let mut metered = Metered::over(|| left.next(), processor);
    for &at in readings {
        assert_eq!(metered.reading(), Some(at));
    }
    let samples = saturation(begin_us, end_us, &[]);
    recorded(saturated(&samples, &phased(&samples), |begin, end| {
        metered.between(begin, end)
    }))
}

/// Two kept readings inside a span give both figures: the processor microseconds between them as `cpu_us` and the microseconds of the run's clock between the same two as `cpu_window_us`.
#[test]
fn two_kept_readings_inside_a_span_state_its_processor_time_and_the_window_between_them() {
    let stated = metered_saturation(&[0, 10_000, 20_000, 30_000], (10_000, 20_000));
    let figures = (
        &stated["cpu_us"],
        &stated["cpu_window_us"],
        &stated["length_us"],
    );
    assert_eq!(figures, (&json!(4_000), &json!(10_000), &json!(10_000)));
    assert_eq!(stated["cpu_grain_us"], json!(CPU_GRAIN_US));
}

/// One kept reading inside a span gives null for both figures: the readings at 14,000 and 18,000 lie closer than the grain behind the one kept at 10,000, so the span from 12,000 holds the reading kept at 20,000 alone.
#[test]
fn one_kept_reading_inside_a_span_states_null_for_its_processor_time_and_its_window() {
    let readings = [0, 10_000, 14_000, 18_000, 20_000];
    let stated = metered_saturation(&readings, (12_000, 20_000));
    assert_eq!(
        (stated.get("cpu_us"), stated.get("cpu_window_us")),
        (Some(&Value::Null), Some(&Value::Null)),
        "each member stated, as null"
    );
    assert_eq!(
        (&stated["length_us"], &stated["cpu_grain_us"]),
        (&json!(8_000), &json!(CPU_GRAIN_US))
    );
}

/// A span whose first kept reading lies later than the grain behind its begin states a window shorter than the span by that much. The phases read their clock at 5,000, the span's begin, which is closer than the grain behind the reading kept at 0 and so is not kept, and next at 50,000: the window runs from there to 70,000, 45,000 microseconds short of the span, and the processor time is of that window.
#[test]
fn a_first_kept_reading_later_than_the_grain_behind_a_span_s_begin_shortens_its_window_by_that() {
    let readings = [0, 5_000, 50_000, 60_000, 70_000];
    let (begin_us, end_us) = (5_000, 70_000);
    let stated = metered_saturation(&readings, (begin_us, end_us));
    let (first_kept, last_kept) = (50_000, 70_000);
    assert!(first_kept - begin_us > CPU_GRAIN_US);
    let window = stated["cpu_window_us"].as_u64().unwrap();
    let length = stated["length_us"].as_u64().unwrap();
    assert_eq!(
        (window, length),
        (last_kept - first_kept, end_us - begin_us)
    );
    assert_eq!(length - window, first_kept - begin_us);
    assert_eq!(stated["cpu_us"], json!(8_000), "two reads behind the first");
}

/// The arm "none"'s saturation span states every row it sampled as `completed`, and of them the get answered with a hit as `hits`: a span that holds a hit, a miss with the fill it queued, two gets that were refused and one that failed counts six rows and one hit, with the refused gets and the failed one apart. The rows of the span ahead of it count in neither.
#[test]
fn the_saturation_span_counts_every_row_as_completed_and_its_hit_alone_as_hits() {
    let sampled = [
        (Op::Get, Outcome::Hit),
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Acked),
        (Op::Get, Outcome::Refused),
        (Op::Get, Outcome::Refused),
        (Op::Get, Outcome::Error),
    ];
    let mut steady = Samples::bounded(FILE_LIMIT);
    steady.begin("steady", 1_000, None).unwrap();
    for key in 0..2 {
        let hit = Sample {
            intended_us: 1_000,
            start_us: 1_000,
            end_us: 2_000,
            op: Op::Get,
            key,
            bytes: 4096,
            outcome: Outcome::Hit,
        };
        steady.take(hit).unwrap();
    }
    steady.end(2_000).unwrap();
    let samples = saturation_behind(steady, (7_000, 9_000), &sampled);
    let rows = samples.text().lines().filter(|line| line.starts_with('['));
    assert_eq!(rows.count(), 8, "two rows of the steady and six behind");
    let span = saturated(&samples, &phased(&samples), |_, _| None).unwrap();
    let counted = Counted {
        completed: 6,
        hits: 1,
        refused: 2,
        failed: 1,
        ..Counted::default()
    };
    assert_eq!((span.rows, span.length_us), (counted, 2_000));
    let stated = recorded(Some(span));
    let counts = (
        &stated["completed"],
        &stated["hits"],
        &stated["refused"],
        &stated["failed"],
    );
    assert_eq!(counts, (&json!(6), &json!(1), &json!(2), &json!(1)));
}

/// The member `spans` of a run's record for the closed spans `spans` of its arm "none", with `saturation` as its saturation span.
fn spans_recorded(spans: Vec<Phased>, saturation: Option<Saturated>) -> (Value, Value) {
    let ended = Ended {
        exit: 0,
        measures: Vec::new(),
        record: json!({"kind": "made"}),
    };
    let driven = Driven {
        saturation,
        spans,
        owed: Owed::plain("made"),
        rate: 3,
        restart_span_s: 120,
        install_run: 16,
    };
    let record = amended(ended, None, None, driven).record;
    (record["spans"].clone(), record["saturation"].clone())
}

/// `RECORD` states under `spans` each closed span of the arm "none" with the refused and the failed gets and the refused and the failed fills of its own rows. The steady span here holds a hit, a refused get, a failed get and three gets that missed, whose fills were refused, failed and acknowledged; the saturation span behind it holds two hits. The steady's entry states one of each of the four counts and the saturation's none of them, so a rule that reads a span's refused and failed requests reads them of that span alone. Samples that closed no span state an empty list.
#[test]
fn the_record_s_spans_state_each_closed_span_s_refused_and_failed_gets_and_fills() {
    let steady = [
        (Op::Get, Outcome::Hit),
        (Op::Get, Outcome::Refused),
        (Op::Get, Outcome::Error),
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Refused),
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Error),
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Acked),
    ];
    let hits = [(Op::Get, Outcome::Hit), (Op::Get, Outcome::Hit)];
    let samples = Samples::bounded(FILE_LIMIT);
    let samples = span_behind(samples, "steady", (1_000, 4_000), &steady);
    let samples = saturation_behind(samples, (7_000, 9_000), &hits);
    let spans = phased(&samples);
    let counted = Counted {
        completed: 9,
        hits: 1,
        refused: 1,
        failed: 1,
        fills_refused: 1,
        fills_failed: 1,
    };
    let closed = [
        Phased {
            phase: "steady",
            length_us: 3_000,
            rows: counted,
        },
        Phased {
            phase: "saturation",
            length_us: 2_000,
            rows: Counted {
                completed: 2,
                hits: 2,
                ..Counted::default()
            },
        },
    ];
    assert_eq!(spans, closed);
    let (stated, _) = spans_recorded(spans, None);
    let expected = json!([
        {
            "phase": "steady", "length_us": 3_000, "completed": 9, "hits": 1, "refused": 1,
            "failed": 1, "fills_refused": 1, "fills_failed": 1,
        },
        {
            "phase": "saturation", "length_us": 2_000, "completed": 2, "hits": 2, "refused": 0,
            "failed": 0, "fills_refused": 0, "fills_failed": 0,
        },
    ]);
    assert_eq!(stated, expected);

    let mut open = Samples::bounded(FILE_LIMIT);
    assert_eq!(phased(&open), Vec::new(), "samples with no span");
    open.begin("steady", 1_000, None).unwrap();
    assert_eq!(phased(&open), Vec::new(), "a span that did not close");
    let (stated, saturation) = spans_recorded(phased(&open), None);
    assert_eq!((stated, saturation), (json!([]), Value::Null));
}

/// A get whose outcome the cell's form lists as a failed get is counted under its span's `failed`, read from the samples text by the cell's own word for that outcome: a get that ended in an error over both cells, and over this tree's cell a get that ended mismatched as well. The case names no outcome that the start commit's cell lacks, so it holds each form's list over that form's cell.
#[test]
fn each_get_the_cell_s_form_lists_as_failed_is_counted_failed_from_the_samples_text() {
    let listed = super::cell_form::failed_gets();
    assert!(listed.contains(&Outcome::Error), "{listed:?}");
    for failed in listed {
        let rows = [
            (Op::Get, Outcome::Hit),
            (Op::Get, *failed),
            (Op::Get, Outcome::Refused),
            (Op::Get, Outcome::Miss),
        ];
        let samples = Samples::bounded(FILE_LIMIT);
        let samples = span_behind(samples, "steady", (1_000, 4_000), &rows);
        let counted = Counted {
            completed: 4,
            hits: 1,
            refused: 1,
            failed: 1,
            ..Counted::default()
        };
        let spans = phased(&samples);
        assert_eq!(spans.len(), 1, "{}", failed.word());
        assert_eq!(spans[0].rows, counted, "{}", failed.word());
    }
}

/// A get row whose outcome is a word that the reader of a samples row does not name and the cell's form does not list counts under `completed` alone, as it did before the list: the list makes a get failed by the outcomes it holds and by no other word, so a later word of the cell is not counted as failed by the list's reach. The text here is a span's own text with the word of its failed get replaced.
#[test]
fn a_get_row_of_a_word_outside_the_reader_s_outcomes_and_the_list_counts_under_completed_alone() {
    let rows = [(Op::Get, Outcome::Hit), (Op::Get, Outcome::Error)];
    let samples = Samples::bounded(FILE_LIMIT);
    let samples = span_behind(samples, "steady", (1_000, 4_000), &rows);
    let listed = Counted {
        completed: 2,
        hits: 1,
        failed: 1,
        ..Counted::default()
    };
    assert_eq!(counted(samples.text()), [("steady", listed)]);
    let novel = samples.text().replace("\"error\"", "\"novel\"");
    assert_eq!(novel.matches("\"novel\"").count(), 1, "premise: {novel}");
    let unlisted = Counted {
        completed: 2,
        hits: 1,
        ..Counted::default()
    };
    assert_eq!(counted(&novel), [("steady", unlisted)]);
}

/// The entry of `spans` for the saturation phase states the four counts and the length that `saturation` states: both are read from the same rows of the five phases' samples. The spans of a whole run stand in the phases' order, each with the length of its two readings, and the load and the refill count no get, since the samples hold none of theirs. The counts of the rig's own timed loop are those the checker holds a record's entries to: the refill counts the load's rows, which are acknowledged fills alone, and the steady, the saturation and the restart entry each count a hit, with their hits, refused and failed gets together at or below their rows.
#[test]
fn the_saturation_span_s_entry_of_spans_states_the_counts_that_saturation_states() {
    let none = five(&Dir::new());
    let spans = phased(&none.samples);
    let phases: Vec<&str> = spans.iter().map(|span| span.phase).collect();
    assert_eq!(
        phases,
        ["load", "steady", "saturation", "restart", "refill"]
    );
    for span in &spans {
        let read = none.samples.spanned(span.phase).expect("a closed span");
        assert_eq!(
            span.length_us,
            read.end_us - read.begin_us,
            "{}",
            span.phase
        );
        let fills_alone = ["load", "refill"].contains(&span.phase);
        assert!(span.rows.completed > 0, "{}", span.phase);
        if span.phase != "restart" {
            assert_eq!(span.rows.hits == 0, fills_alone, "{}", span.phase);
        }
    }
    let (load, refill) = (spans[0].rows, spans[4].rows);
    assert_eq!(load, refill, "the refill counts the load's rows");
    let acked = Counted {
        completed: load.completed,
        ..Counted::default()
    };
    assert_eq!(load, acked, "acknowledged fills alone");
    for span in &spans[1..4] {
        let rows = span.rows;
        let gets = rows.hits + rows.refused + rows.failed;
        let hit = rows.hits >= 1 && gets <= rows.completed;
        assert!(hit, "{}: {rows:?}", span.phase);
    }
    let saturation =
        saturated(&none.samples, &spans, |_, _| None).expect("a closed saturation span");
    assert_eq!(
        (spans[2].rows, spans[2].length_us),
        (saturation.rows, saturation.length_us)
    );
    let (stated, span) = spans_recorded(spans, Some(saturation));
    for member in ["completed", "hits", "refused", "failed", "length_us"] {
        assert_eq!(stated[2][member], span[member], "{member}");
        assert!(span[member].is_u64(), "{member}: {span}");
    }
    assert_eq!(stated[2]["phase"], "saturation");
    assert_eq!(stated.as_array().map(Vec::len), Some(5));
}

/// The differing values distinguish the two sources: `saturated` takes `rows` and `length_us` from the first saturation entry in `spans` and passes the saturation span's opening and closing readings from `samples` to `cpu_between`.
#[test]
fn the_saturation_span_states_the_list_s_entry_and_the_samples_two_readings() {
    let steady = [(Op::Get, Outcome::Hit), (Op::Get, Outcome::Refused)];
    let sampled = [
        (Op::Get, Outcome::Hit),
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Acked),
    ];
    let samples = Samples::bounded(FILE_LIMIT);
    let samples = span_behind(samples, "steady", (1_000, 4_000), &steady);
    let samples = saturation_behind(samples, (7_000, 9_000), &sampled);
    let mut spans = phased(&samples);
    let of_text = Phased {
        phase: "saturation",
        length_us: 2_000,
        rows: Counted {
            completed: 3,
            hits: 1,
            ..Counted::default()
        },
    };
    assert_eq!(spans.get(1), Some(&of_text), "premise: the text's count");
    let listed = Counted {
        completed: 70,
        hits: 50,
        refused: 11,
        failed: 9,
        fills_refused: 3,
        fills_failed: 2,
    };
    spans[1] = Phased {
        length_us: 123,
        rows: listed,
        ..of_text
    };
    let handed = Cell::new((0, 0));
    let window = Windowed {
        cpu_us: 31,
        window_us: 47,
    };
    let span = saturated(&samples, &spans, |begin, end| {
        handed.set((begin, end));
        Some(window)
    });
    let stated = Saturated {
        rows: listed,
        length_us: 123,
        cpu: Some(window),
        cpu_grain_us: CPU_GRAIN_US,
    };
    assert_eq!(span, Some(stated), "the list's counts and length");
    assert_eq!(handed.get(), (7_000, 9_000), "the samples' two readings");
    let steady_alone = &spans[..1];
    assert_eq!(
        saturated(&samples, steady_alone, |_, _| Some(window)),
        None,
        "a list with the steady's entry alone"
    );
}

/// `phased` counts rows per closed span. `saturated` takes `rows` and `length_us` from the first saturation entry in `spans`. It returns `Some` with zero counts for a closed, rowless saturation span and `None` for empty samples or an open saturation span.
#[test]
fn mixed_outcomes_in_three_phases_count_apart_and_the_saturation_span_states_its_entry() {
    let steady = [
        (Op::Get, Outcome::Hit),
        (Op::Get, Outcome::Refused),
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Error),
    ];
    let sampled = [
        (Op::Get, Outcome::Hit),
        (Op::Get, Outcome::Hit),
        (Op::Get, Outcome::Error),
        (Op::Get, Outcome::Error),
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Refused),
        (Op::Get, Outcome::Refused),
        (Op::Get, Outcome::Refused),
        (Op::Get, Outcome::Refused),
    ];
    let restart = [
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Acked),
        (Op::Get, Outcome::Error),
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Refused),
        (Op::Get, Outcome::Miss),
        (Op::Fill, Outcome::Refused),
    ];
    let samples = Samples::bounded(FILE_LIMIT);
    let samples = span_behind(samples, "steady", (1_000, 4_000), &steady);
    let samples = saturation_behind(samples, (7_000, 9_500), &sampled);
    let samples = span_behind(samples, "restart", (10_000, 15_000), &restart);
    let spans = phased(&samples);
    let entry = |phase, length_us, counts: [u64; 6]| {
        let [
            completed,
            hits,
            refused,
            failed,
            fills_refused,
            fills_failed,
        ] = counts;
        Phased {
            phase,
            length_us,
            rows: Counted {
                completed,
                hits,
                refused,
                failed,
                fills_refused,
                fills_failed,
            },
        }
    };
    let closed = [
        entry("steady", 3_000, [4, 1, 1, 0, 0, 1]),
        entry("saturation", 2_500, [9, 2, 3, 2, 1, 0]),
        entry("restart", 5_000, [7, 0, 0, 1, 2, 0]),
    ];
    assert_eq!(spans, closed);
    let handed = Cell::new((0, 0));
    let whole = saturated(&samples, &spans, |begin, end| {
        handed.set((begin, end));
        None
    });
    let whole = whole.expect("a closed saturation span");
    assert_eq!(
        (whole.rows, whole.length_us),
        (closed[1].rows, closed[1].length_us)
    );
    assert_eq!(handed.get(), (7_000, 9_500));
    let (stated, span) = spans_recorded(spans, Some(whole));
    for member in ["completed", "hits", "refused", "failed", "length_us"] {
        assert_eq!(stated[1][member], span[member], "{member}");
    }
    let counts = ["completed", "hits", "refused", "failed"].map(|member| &span[member]);
    assert_eq!(counts, [&json!(9), &json!(2), &json!(3), &json!(2)]);
    assert_eq!(stated[1]["fills_refused"], json!(1));

    let window = Windowed {
        cpu_us: 31,
        window_us: 47,
    };
    let blank = Samples::bounded(FILE_LIMIT);
    let listed = phased(&blank);
    assert_eq!(listed, Vec::new(), "samples with an empty text");
    assert_eq!(saturated(&blank, &listed, |_, _| Some(window)), None);

    let mut open = span_behind(blank, "steady", (1_000, 4_000), &steady);
    open.begin("saturation", 7_000, None).unwrap();
    let hit = Sample {
        intended_us: 7_000,
        start_us: 7_000,
        end_us: 8_000,
        op: Op::Get,
        key: 0,
        bytes: 4096,
        outcome: Outcome::Hit,
    };
    open.take(hit).unwrap();
    open.rows().unwrap();
    let last = open.text().lines().last().expect("a row");
    assert!(last.starts_with("[7000,"), "premise: a row: {last}");
    let listed = phased(&open);
    assert_eq!(listed, closed[..1], "the steady's entry alone");
    let unclosed = saturated(&open, &listed, |_, _| Some(window));
    assert_eq!(unclosed, None, "an open saturation span");
    let (stated, span) = spans_recorded(listed, unclosed);
    assert_eq!(stated.as_array().map(Vec::len), Some(1));
    assert_eq!(span, Value::Null);

    let empty = saturation(7_000, 9_000, &[]);
    let listed = phased(&empty);
    assert_eq!(listed, [entry("saturation", 2_000, [0; 6])]);
    let zero = Saturated {
        rows: Counted::default(),
        length_us: 2_000,
        cpu: Some(window),
        cpu_grain_us: CPU_GRAIN_US,
    };
    let span = saturated(&empty, &listed, |_, _| Some(window));
    assert_eq!(span, Some(zero), "a closed span of zero rows");
    let (stated, span) = spans_recorded(listed, span);
    for member in ["completed", "hits", "refused", "failed"] {
        assert_eq!((&stated[0][member], &span[member]), (&json!(0), &json!(0)));
    }
}

/// The driver's lines, read from the source: it lists the closed spans once, hands that list to the saturation span, and `counted` is called in one place, inside `phased`.
#[test]
fn the_driver_lists_the_spans_once_and_hands_the_list_to_the_saturation_span() {
    let source = include_str!("measure.rs");
    let driver = source.split("\nfn measured(").nth(1).expect("the driver");
    let driver = driver.split("\n}\n").next().unwrap();
    let listed = "let spans = phased(&none.samples);";
    let handed = "let saturation = saturated(&none.samples, &spans, between);";
    for text in [listed, handed] {
        assert_eq!(driver.matches(text).count(), 1, "{text}");
    }
    for call in ["phased(", "saturated("] {
        assert_eq!(driver.matches(call).count(), 1, "{call}");
    }
    assert_eq!(driver.matches("counted(").count(), 0);
    assert!(driver.find(listed) < driver.find(handed));
    let code = source
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"));
    let calls: Vec<&str> = code
        .filter(|line| line.contains("counted(") && !line.starts_with("pub(super) fn counted("))
        .collect();
    assert_eq!(calls, ["let closed = counted(samples.text());"]);
    let lister = source.split("\npub(super) fn phased(").nth(1);
    let lister = lister.expect("the lister").split("\n}\n").next().unwrap();
    assert_eq!(lister.matches("= counted(samples.text());").count(), 1);
}

/// A refusal ahead of the bind leaves the standing the cell's own refusal of an unread manifest leaves at the same step.
#[test]
fn a_refusal_ahead_of_the_bind_leaves_the_cell_s_standing_for_its_step() {
    let unread = Err("unread".to_owned());
    for step in [
        Binding::Bind,
        Binding::Reuse,
        Binding::RemoveThenBind,
        Binding::Refuse,
    ] {
        let cell = approved(&unread, step).map(|_| ()).unwrap_err().1;
        assert_eq!(standing_of(step), cell, "{step:?}");
    }
}

/// The capture samples' judge is a step of the capture arm alone: where it exits otherwise, prints a line the run refuses, or the capture samples were not published, the run still ends with exit 0 and the arm "none"'s lines, and `RECORD` states the refusal.
#[test]
fn a_refused_capture_judge_keeps_the_capture_lines_back_and_the_arm_none_s_stand() {
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    let none = membered(&NONE_LINES);

    stand_in(&inputs, &CAPTURE_LINES, 3);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!((ended.exit, &ended.measures), (0, &none));
    let arm = &ended.record["capture"];
    assert_eq!(arm["judge"], "measure-judge exited 3");
    let withheld = arm_stated(Some("judge"), &[], Some(&OWED_CAPTURE));
    assert_eq!(ended.record["arms"]["capture"], withheld);
    assert_eq!(ended.record["arms"]["none"]["printed"], true);

    stand_in(&inputs, &["MEASURE {}"], 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!((ended.exit, &ended.measures), (0, &none));
    assert_eq!(
        ended.record["capture"]["judge"],
        "measure-judge printed \"MEASURE {}\""
    );

    stand_in(&inputs, &[], 0);
    let ended = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!(
        (ended.exit, &ended.measures),
        (0, &none),
        "a capture judge with no line"
    );
    assert_eq!(ended.record["capture"]["judge"], Value::Null);

    let unpublished = Run {
        copies: (run.copies.0, std::cell::OnceCell::from(None)),
        ..run
    };
    stand_in(&inputs, &CAPTURE_LINES, 0);
    std::fs::remove_file(unpublished.state.path().join("words")).unwrap();
    let ended = unpublished.ended(&inputs, Ok(&unpublished.none), true);
    assert_eq!((ended.exit, &ended.measures), (0, &none));
    assert_eq!(
        unpublished.words().len(),
        1,
        "no judge run on samples that were not published"
    );
    assert_eq!(ended.record["capture"]["samples_sha256"], Value::Null);
}

/// Puts a state directory that a judge's stand-in parked at `moved` back at `state` at its drop, on a return and on an unwind. `moved` is a name in a directory of the case's own, so a directory there is the parked one: the empty directory the stand-in made at `state` is removed, and the parked one goes back by a move that replaces nothing. Where nothing was parked the drop leaves both names as they stand.
struct Unparked<'p> {
    state: &'p Path,
    moved: &'p Path,
}

impl Drop for Unparked<'_> {
    fn drop(&mut self) {
        if !self.moved.is_dir() {
            return;
        }
        let back = std::fs::remove_dir(self.state)
            .and_then(|()| super::super::cell::state::aside(self.moved, self.state));
        if !std::thread::panicking() {
            back.unwrap();
        }
    }
}

/// The arm "none" is judged and checked ahead of the capture samples' judge run, so a check that fails behind that run is the capture arm's alone: where the state directory's name leads to another directory once the capture judge has run, the run still ends with exit 0 and the arm "none"'s lines, and `RECORD` states the refused check as the capture judge's.
#[test]
fn a_check_that_fails_behind_the_capture_judge_leaves_the_arm_none_s_verdict() {
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let state = run.state.path();
    // The directory is parked at a name of a directory this case made, which no other entry can hold, and the move takes no directory at its destination as a place to move into.
    let park = Dir::new();
    let moved = park.path().join("held");
    let (here, there) = (quoted(state), quoted(&moved));
    // The stand-in tells the capture judge's run by the digest of the samples it is handed, as [`stand_in`] does.
    let capture = sha256_of(run.capture.samples.text().as_bytes());
    let script = format!(
        "#!/bin/sh\nsamples=\nwhile [ $# -gt 1 ]; do\n  case \"$1\" in --samples) samples=\"$2\";; esac\n  shift\ndone\n\
         case \"$(sha256sum < \"$samples\" | cut -d' ' -f1)\" in\n  {capture}) mv -T {here} {there} && mkdir {here} && cat {there}/capture.out;;\n  *) cat {here}/none.out;;\nesac\n"
    );
    std::fs::write(&inputs.top, script).unwrap();
    let unparked = Unparked {
        state,
        moved: &moved,
    };
    let ended = run.ended(&inputs, Ok(&run.none), true);
    let swapped = moved.is_dir();
    drop(unparked);
    assert!(
        swapped,
        "premise: the capture judge ran and moved the directory"
    );
    assert_eq!(
        (ended.exit, &ended.measures),
        (0, &membered(&NONE_LINES)),
        "{}",
        ended.record
    );
    let record = &ended.record;
    assert_eq!(
        (&record["judge"], &record["limit"]),
        (&Value::Null, &Value::Null)
    );
    assert_eq!(
        record["capture"]["judge"],
        "the state directory's path names another directory than the locked one"
    );
}

/// The capture judge is started only where the state directory's name leads to the locked directory at its start. With another private directory at the name behind the arm "none"'s half of the end, the second half starts no judge run: no entry is made in the directory at the name, the arm "none"'s run stays the one run on record, the refusal is the capture judge's, and the arm "none" keeps its exit 0 and its lines. The run has a targets file, and the end seals one copy of its rows, the arm "none"'s.
#[test]
fn a_state_name_that_leads_elsewhere_ahead_of_the_capture_judge_starts_no_judge_run() {
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), true);
    std::fs::write(inputs.targets.as_ref().unwrap(), TARGETS).unwrap();
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let seals = std::cell::RefCell::new(Vec::new());
    let seal = |bytes: &[u8]| {
        seals.borrow_mut().push(bytes.to_vec());
        Pinned::of(bytes)
    };
    let split = copies(TARGETS.as_bytes()).unwrap();
    let end = End {
        inputs: &inputs,
        kind: "made",
        tools: &run.tools,
        sealing: Some(&run.sealing),
        samples: run.copies.0.as_ref(),
        limit_us: clock_us().unwrap() + 600_000_000,
        rate: 3,
        restart_span_s: 120,
        saturation: None,
        spans: &[],
        seal: &seal,
    };
    let released = Ok("ok".to_owned());
    let (ended, judging, install_run) = end.none_judged(Ok(&run.none), released, provenance());
    assert_eq!(ended.exit, 0, "premise: {}", ended.record);
    assert_eq!(seals.borrow().len(), 1, "premise: the arm none's seal");
    let arm = Some((&run.capture, run.captured()));
    let (other, park) = (Dir::new(), Dir::new());
    let moved = park.path().join("held");
    let (ended, made) = {
        let pair = Restored::of(run.state.path(), other.path(), &moved);
        pair.swap();
        let ended = end.capture_amended(ended, judging.as_ref(), arm, install_run);
        (ended, std::fs::read_dir(run.state.path()).unwrap().count())
    };
    assert_eq!(made, 0, "no entry in the directory at the name");
    let sealed = seals.borrow();
    assert_eq!(sealed.len(), 1, "the arm none's seal alone");
    assert!(sealed[0] == split.none, "the arm none's copy");
    assert!(split.capture != split.none, "premise: two copies");
    assert_eq!(run.words().len(), 1, "the arm none's judge run alone");
    assert_eq!((ended.exit, &ended.measures), (0, &membered(&NONE_LINES)));
    assert_eq!(
        ended.record["capture"]["judge"],
        "the state directory's path names another directory than the locked one"
    );
}

/// The cell's input check lays the shape a run was given into its provenance, and the run's end hands it to the record unchanged: a run given a shape record states that record, its digest and its six members, under `shape` in the published `RECORD`, and a run given none states null there. A row's counts are those of the default shape, so a reader that counts a run for a row holds it to this member.
#[test]
fn the_published_record_states_the_shape_record_a_run_was_given_or_null() {
    use super::super::cell::record::RECORD;
    use super::super::cell::shape::Record;
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let published = |shape: Option<Value>| {
        let ended = run.ended_shaped(&inputs, Ok(&run.none), true, shape);
        let mut out = Vec::new();
        let exit = finished_sealed(&inputs, ended, true, &mut out, || ());
        let text = std::fs::read_to_string(run.state.path().join(RECORD)).unwrap();
        let record: Value = serde_json::from_str(&text).unwrap();
        let printed = String::from_utf8(out).unwrap();
        let line = format!("\nRECORD {}\n", text.trim_end());
        assert!(
            printed.ends_with(&line),
            "the record printed is the one published"
        );
        (exit, record)
    };
    let text = br#"{"read_ops": 4, "read_commands": 4, "read_ahead": 0, "buffer_bytes": 16384, "table_depth": 64, "metadata_commands": 2}"#;
    let given = Record::parse(text).unwrap().json();
    let members = given.as_object().unwrap();
    assert_eq!(members.len(), 7, "the digest and the six members: {given}");
    assert_eq!(given["sha256"], sha256_of(text).as_str());

    let (exit, record) = published(Some(given.clone()));
    assert_eq!((exit, record.get("shape")), (0, Some(&given)));
    let (exit, record) = published(None);
    assert_eq!((exit, record.get("shape")), (0, Some(&Value::Null)));
}

/// When another directory takes the state directory's name ahead of the capture judge's run, the judge stages its output in the directory the sealing lock holds. Staging preserves the final directory entries, so the case uses modification times to identify which directory the judge touched. The subsequent path check rejects the capture arm and preserves the arm "none"'s verdict.
#[test]
fn a_tool_run_stages_its_output_in_the_held_directory_under_a_state_name_that_leads_elsewhere() {
    let run = Run::new(None);
    let (outside, other, park) = (Dir::new(), Dir::new(), Dir::new());
    let given = inputs(run.state.path(), true);
    std::fs::write(given.targets.as_ref().unwrap(), TARGETS).unwrap();
    let lines = outside.path().join("lines");
    std::fs::write(&lines, NONE_LINES.map(|line| format!("{line}\n")).concat()).unwrap();
    let inputs = Inputs {
        top: outside.path().join("top"),
        ..given
    };
    std::fs::write(&inputs.top, format!("#!/bin/sh\ncat {}\n", quoted(&lines))).unwrap();

    let moved = park.path().join("held");
    let pair = Restored::of(run.state.path(), other.path(), &moved);
    let locked = std::fs::File::open(run.state.path()).unwrap();
    let named = std::fs::File::open(other.path()).unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let modified = |dir: &std::fs::File| dir.metadata().unwrap().modified().unwrap();
    let (seals, before) = (Cell::new(0u32), Cell::new(None));
    let seal = |copy: &[u8]| {
        seals.set(seals.get() + 1);
        if seals.get() == 2 {
            before.set(Some(entries(run.state.path())));
            pair.swap();
            locked.set_modified(old)?;
            named.set_modified(old)?;
        }
        Pinned::of(copy)
    };
    let end = End {
        inputs: &inputs,
        kind: "made",
        tools: &run.tools,
        sealing: Some(&run.sealing),
        samples: run.copies.0.as_ref(),
        limit_us: clock_us().unwrap() + 600_000_000,
        rate: 3,
        restart_span_s: 120,
        saturation: None,
        spans: &[],
        seal: &seal,
    };
    let arm = Some((&run.capture, run.captured()));
    let ended = end.judged(Ok(&run.none), arm, Ok("ok".to_owned()), provenance());
    let swapped = moved.is_dir();
    let (staged, kept) = (modified(&locked), modified(&named));
    let made = std::fs::read_dir(run.state.path()).unwrap().count();
    let after = swapped.then(|| entries(&moved));
    drop(pair);
    assert!(
        swapped && seals.get() == 2,
        "premise: the capture arm's seal swapped the directories"
    );
    assert_eq!(kept, old, "no entry made or removed at the name");
    assert_eq!(made, 0, "no entry in the directory at the name");
    assert!(
        staged > old,
        "the stage file was made in the locked directory"
    );
    assert_eq!(after, before.take(), "and removed there");
    assert_eq!(
        ended.record["capture"]["judge"],
        "the state directory's path names another directory than the locked one"
    );
    assert_eq!((ended.exit, &ended.measures), (0, &membered(&NONE_LINES)));

    // The source assertions require `judged` and `relayed` to receive inputs from `sealing_inputs` and `taped` to receive `admitted.held()` as its input state.
    let source = include_str!("measure.rs");
    let once = [
        "let held = sealing_inputs(&of.none, self.sealing);\n                let lines = judged((&held, tools), self.kind, &copy.path(), clock)?;",
        "let inputs = sealing_inputs(&sealed.inputs, sealing);\n    let samples = copy.path();\n    Some(relayed(\n        (&inputs, tools),",
        "let staging = Inputs {\n                state: admitted.held(),\n                ..inputs.clone()\n            };\n            let tape = taped(\n                (&staging, tools),",
        "let judged = judged((inputs, tools), kind, samples, clock);",
    ];
    for text in once {
        assert_eq!(source.matches(text).count(), 1, "{text}");
    }
    for (call, count) in [(" judged((", 2), ("= taped(", 1), ("(relayed(", 1)] {
        assert_eq!(source.matches(call).count(), count, "{call}");
    }
}

/// A run with a targets file that is cut ahead of its judge step states `owed` as null for both arms, though its preflight sealed the arm "none"'s copy and read its ids: the record's `owed` follows the judge step's seal alone, and no judge ran. A run with no targets file that is cut there owes its kind's own rows. The usage note names both seals.
#[test]
fn a_run_with_a_targets_file_cut_between_its_two_seals_states_owed_null_for_both_arms() {
    let run = Run::new(None);
    let candidate = inputs(run.state.path(), true);
    std::fs::write(candidate.targets.as_ref().unwrap(), TARGETS).unwrap();
    stand_in(&candidate, &CAPTURE_LINES, 0);
    let preflight = Judging::of(&candidate).and_then(|judging| judging.of_kind("made"));
    let sealed = preflight.expect("the preflight's seal").owed("made");
    let ids = |owed: &[&str]| -> Vec<String> { owed.iter().map(|id| (*id).to_owned()).collect() };
    assert_eq!(
        (sealed.none, sealed.capture),
        (Some(ids(&OWED_NONE)), None),
        "the preflight seals the arm none's copy alone"
    );

    let refused = || Err("the tape was refused".to_owned());
    let cut = run.ended(&candidate, refused(), true);
    assert_eq!((cut.exit, cut.measures.len()), (1, 0));
    assert_eq!(cut.record["cut"], "the tape was refused");
    assert!(run.words().is_empty(), "no judge ran and sealed a copy");
    for arm in ["none", "capture"] {
        assert_eq!(cut.record["arms"][arm]["owed"], Value::Null, "{arm}");
    }

    let plain = inputs(run.state.path(), false);
    let cut = run.ended(&plain, refused(), true);
    assert_eq!(cut.record["arms"]["none"]["owed"], json!(OWED_NONE));
    assert_eq!(cut.record["arms"]["capture"]["owed"], json!(OWED_CAPTURE));

    let source = include_str!("measure.rs");
    for text in [
        "and null where the run's end\nsealed no copy of the arm for its judge.",
        "A run cut between the preflight's seal and the\njudge step's seal states owed as null for both arms, though its preflight sealed the arm none's copy.",
    ] {
        assert_eq!(source.matches(text).count(), 1, "{text}");
    }
    assert_eq!(source.matches("null where the run sealed no").count(), 0);
}

/// A run whose arm "none" has no verdict prints no line of either arm, and its record still holds the capture arm's member; a run with no capture tenure ends as the cell's run does.
#[test]
fn a_run_with_no_verdict_prints_neither_arm_and_keeps_the_capture_record() {
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let refused = run.ended(&inputs, Err("the tape was refused".to_owned()), true);
    assert_eq!((refused.exit, refused.measures.len()), (1, 0));
    assert_eq!(refused.record["cut"], "the tape was refused");
    assert!(run.words().is_empty(), "no judge runs behind a refused run");
    let arm = &refused.record["capture"];
    assert_eq!(
        (&refused.record["measures"], &arm["pass"]["intact"]),
        (&json!(0), &json!(true))
    );

    std::fs::write(&inputs.top, "#!/bin/sh\nexit 1\n").unwrap();
    let unjudged = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!((unjudged.exit, unjudged.measures.len()), (1, 0));
    assert_eq!(unjudged.record["judge"], "measure-judge exited 1");
    assert_eq!(unjudged.record["capture"]["judge"], Value::Null);

    stand_in(&inputs, &CAPTURE_LINES, 0);
    let alone = run.ended(&inputs, Ok(&run.none), false);
    assert_eq!((alone.exit, &alone.measures), (0, &membered(&NONE_LINES)));
    assert_eq!(alone.record.get("capture"), None);
}

/// A run whose arm "none"'s samples file was not published starts no judge and prints no line, and `RECORD` states the refusal in the cell's words for it. The words are the same over this tree's cell, which takes them from its caller, and over the start commit's cell, which states them itself.
#[test]
fn a_run_whose_samples_file_was_not_published_is_refused_by_the_cell_s_words() {
    let mut run = Run::new(None);
    let inputs = inputs(run.state.path(), false);
    stand_in(&inputs, &CAPTURE_LINES, 0);
    run.copies.0 = None;
    let unpublished = run.ended(&inputs, Ok(&run.none), true);
    assert_eq!((unpublished.exit, unpublished.measures.len()), (1, 0));
    assert_eq!(
        unpublished.record["judge"],
        "the samples file was not published"
    );
    assert_eq!(unpublished.record["samples_sha256"], Value::Null);
    assert!(
        run.words().is_empty(),
        "no judge run on an unpublished file"
    );
}

/// Stands in for the cell's `kind_gate` on a tree whose cell holds none: the module's own gate.
#[allow(
    dead_code,
    reason = "the cell's own item answers on a tree whose cell holds one"
)]
fn kind_gate(
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    host: Host,
    state: &Path,
    word: &str,
    _: Kind<'_>,
) -> Result<Box<dyn Steps>, i32> {
    gate(var, host, state, word).map(|steps| Box::new(steps) as Box<dyn Steps>)
}

/// Stands in for the cell's `unwound` on a tree whose cell holds none: the module's own hand-back.
#[allow(
    dead_code,
    reason = "the cell's own item answers on a tree whose cell holds one"
)]
fn unwound(device: &Device, standing: Standing, binder: &dyn Steps, limit_us: u64) -> Released {
    let admitted = guarded_once_free(binder.state_dir());
    super::measure::unwound(device, standing, (binder, &admitted), limit_us)
}

/// The run's guard on the directory at `state`, asked again for up to ten seconds while its refusal reads that another run holds the directory: a child process that another case of this test process starts holds a copy of each of the process's descriptors until its `exec`, the descriptor of a guard this case released among them, and the guard reads as held until then.
fn guarded_once_free(state: &Path) -> AdmittedDir {
    let held = |taken: &Result<AdmittedDir, String>| {
        taken.as_ref().is_err_and(|held| held == HELD_BY_A_RUN)
    };
    once_free(|| AdmittedDir::at(state), held).expect("the guard")
}

/// The device and inode numbers of the directory at `binder`'s state path, which a run admitted in that directory holds.
fn named(binder: &dyn Steps) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let named = std::fs::symlink_metadata(binder.state_dir()).ok()?;
    Some((named.dev(), named.ino()))
}

type Gate = fn(
    &dyn Fn(&str) -> Option<std::ffi::OsString>,
    Host,
    &Path,
    &str,
    Kind<'_>,
) -> Result<Box<dyn Steps>, i32>;

/// The cell's gate, where this tree's cell holds a `kind_gate`. A glob import in a block names an item ahead of the enclosing module's, so the stand-in above answers only on a tree whose cell holds none, and the comparison there holds the module's gate to itself. The block names nothing else, so no other item of the cell's measure file is taken by its name here.
fn cell_gate() -> Gate {
    use super::super::cell::measure::*;
    kind_gate
}

/// The cell's hand-back of an unfinished bind, where this tree's cell holds an `unwound`, by the same rule as [`cell_gate`].
fn cell_unwound() -> fn(&Device, Standing, &dyn Steps, u64) -> Released {
    use super::super::cell::measure::*;
    unwound
}

/// The gate hands the kind's steps to a workload of kind `io2` and ends every other kind with exit 2, and it answers each word and each ENI as the cell's own gate over the kind's steps does.
#[test]
fn the_gate_admits_the_kind_io2_and_ends_each_other_kind_with_exit_2() {
    let dir = Dir::new();
    let own = |var: &dyn Fn(&str) -> Option<std::ffi::OsString>, word: &str| {
        let admitted = gate(var, Host::system(), dir.path(), word);
        admitted.map(|steps| steps.state_dir().to_owned())
    };
    assert_eq!(own(&unset, "io2"), Ok(dir.path().to_owned()));
    let eni = |name: &str| (name == "KESTRIKE_CELL_ENI").then(|| "eni-0".into());
    for word in ["ebs", "nvme", "hdd", "made", ""] {
        assert_eq!(own(&unset, word), Err(2), "{word}");
    }
    assert_eq!(own(&eni, "io2"), Err(2));
    let kind = |binder| Ok(Box::new(Io2::over(binder)) as Box<dyn Steps>);
    let cell = |var: &dyn Fn(&str) -> Option<std::ffi::OsString>, word: &str| {
        let admitted = cell_gate()(var, Host::system(), dir.path(), word, &kind);
        admitted.map(|steps| steps.state_dir().to_owned())
    };
    for word in ["io2", "ebs", "nvme", "hdd", "made", ""] {
        assert_eq!(own(&unset, word), cell(&unset, word), "{word}");
        assert_eq!(own(&eni, word), cell(&eni, word), "{word} with an ENI");
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

/// A bind this run did not complete, and that left nothing to hand back, is refused by the cell's words: each such standing by its own, and a run that holds no record of its bind as having handed nothing back. No release is tried, and each answer is the answer of the cell's own hand-back.
#[test]
fn a_bind_that_left_nothing_to_hand_back_is_refused_by_the_cell_s_words() {
    let (root, state) = (Dir::new(), Dir::new());
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    let binder = Io2::over(Binder::new(host, state.path().to_owned()));
    let device = |step: Binding| Device {
        serial: "vol0123456789abcdef".to_owned(),
        namespace: "nvme1n1".to_owned(),
        size: 1 << 30,
        step,
        bound: None,
        resolved: None,
        boot: BOOT.to_owned(),
    };
    let unheld = "measure holds no record of its bind: it handed nothing back, and the binding stands for stop";
    let refusals = [
        (Standing::None, "no bind stood"),
        (Standing::Stale, "a mappings file of another boot stands"),
        (Standing::Published, "a mappings file of this boot stands"),
        (
            Standing::Unread,
            "the mappings file is unread behind the refused bind",
        ),
        (Standing::Unrestored, unheld),
    ];
    let steps = [
        Binding::Bind,
        Binding::Reuse,
        Binding::RemoveThenBind,
        Binding::Refuse,
    ];
    for (standing, refusal) in refusals {
        for step in steps {
            let device = device(step);
            let guard = guarded_once_free(state.path());
            let admitted = (&binder as &dyn Steps, &guard);
            let own = super::measure::unwound(&device, standing.clone(), admitted, u64::MAX);
            drop(guard);
            assert_eq!(own, Err(refusal.to_owned()), "{standing:?} {step:?}");
            let cell = cell_unwound()(&device, standing.clone(), &binder, u64::MAX);
            assert_eq!(own, cell, "{standing:?} {step:?}");
        }
    }
    assert_eq!(
        std::fs::read_dir(state.path()).unwrap().count(),
        0,
        "no release was tried"
    );
}

/// The steps of a kind whose release counts its calls and writes a file in the directory at its state path, as the binder's release acts through that path, and then fails. It keeps the serial and the whole record of each ask, in the order of the asks, and three cases read them: [`a_release_through_a_state_name_that_leads_elsewhere_is_refused_ahead_of_the_binder`], [`a_start_between_the_tenure_s_close_and_the_release_is_refused_as_busy`] and [`a_failed_identity_read_at_the_admission_keeps_the_run_from_publishing_and_releasing_to_its_end`].
struct Releasing {
    state: PathBuf,
    asked: Cell<u32>,
    asks: std::cell::RefCell<Vec<(String, Option<Recorded>)>>,
}

impl Reads for Releasing {
    fn host(&self) -> &Host {
        unreachable!("a release that fails reads no host")
    }

    fn held(&self, _: &OwnerLock, _: (&str, &str)) -> Result<Option<(Recorded, bool)>, String> {
        unreachable!("a release that fails reads no record")
    }

    fn resolved(&self, _: &str) -> Result<Resolved, String> {
        unreachable!("a release that fails resolves no serial")
    }
}

impl Steps for Releasing {
    fn attached(&self, _: &str) -> Result<(), String> {
        unreachable!("a release attaches no kind")
    }

    fn state_dir(&self) -> &Path {
        &self.state
    }

    fn bind(&self, _: &str, _: &Manifest, _: bool) -> Result<Option<Recorded>, Unbound> {
        unreachable!("a release binds nothing")
    }

    fn bound(
        &self,
        _: &Path,
        _: &Recorded,
        _: &str,
        _: Option<Cpus>,
    ) -> Result<(OwnerLock, crate::native::Environment), Untenured> {
        unreachable!("a release starts no tenure")
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&Recorded>,
        _: Left<'_>,
    ) -> Result<Recorded, String> {
        self.asked.set(self.asked.get() + 1);
        let ask = (serial.to_owned(), whole.cloned());
        self.asks.borrow_mut().push(ask);
        std::fs::write(self.state.join("released"), "through the state path\n").unwrap();
        Err("the binder's release was asked".to_owned())
    }
}

/// The release behind a tenure and the hand-back of an unfinished bind go through the binder's saved state path, and each is started only where that path still leads to the directory the run was admitted in. Both are lent the admitted directory itself and read its numbers from its open descriptor inside the call: by the form of the call a caller hands them no numbers, so none of a directory it has dropped, which another directory could have taken since. With the admitted directory parked behind the tenure and another private directory at the path, both are refused ahead of the binder: its release is not asked, and the directory at the path keeps every entry. A directory made at the path behind the removal of the admitted one is refused the same way, since the lent directory, still open, keeps its numbers from passing to the new one. With the admitted directory at its name, each goes to the binder: the release with the serial and the whole record it was given, and the hand-back with the serial and the record of the device's own binding.
#[test]
fn a_release_through_a_state_name_that_leads_elsewhere_is_refused_ahead_of_the_binder() {
    use super::measure::{RELEASED_ELSEWHERE, released_in, unwound};
    use std::os::unix::fs::PermissionsExt;
    let (state, other, park) = (Dir::new(), Dir::new(), Dir::new());
    std::fs::write(other.path().join("mappings"), "another cell's\n").unwrap();
    let admitted = AdmittedDir::at(state.path()).unwrap();
    let binder = Releasing {
        state: state.path().to_owned(),
        asked: Cell::new(0),
        asks: Default::default(),
    };
    let (binding, _) = Record::sample().standing(Check::Current).unwrap();
    let (own, _) = Record::sample()
        .swapped("vol0fedcba9876543210", "0000:00:1e.0")
        .standing(Check::Current)
        .unwrap();
    let device = Device {
        serial: "vol0own".to_owned(),
        step: Binding::Reuse,
        bound: Some(own.clone()),
        ..probed(&inputs(state.path(), false))
    };
    let released = || released_in("vol0abc", Some(&binding), (&binder, &admitted), u64::MAX);
    let handed = || {
        unwound(
            &device,
            Standing::Unrestored,
            (&binder, &admitted),
            u64::MAX,
        )
    };
    let refused = Err(RELEASED_ELSEWHERE.to_owned());

    let moved = park.path().join("held");
    let pair = Restored::of(state.path(), other.path(), &moved);
    pair.swap();
    let before = entries(state.path());
    let elsewhere = (released(), handed());
    let (asked, after) = (binder.asked.get(), entries(state.path()));
    drop(pair);
    assert!(
        admitted.identity().is_some(),
        "premise: the admitted directory is read"
    );
    assert_eq!(elsewhere, (refused.clone(), refused.clone()));
    assert_eq!(asked, 0, "the binder's release is not asked");
    assert_eq!(after, before, "the directory at the path");

    let asked = Err("the binder's release was asked".to_owned());
    assert_eq!((released(), handed()), (asked.clone(), asked));
    assert_eq!(binder.asked.get(), 2, "the admitted directory at its name");
    let release = ("vol0abc".to_owned(), Some(binding.clone()));
    let hand_back = ("vol0own".to_owned(), Some(own));
    assert!(release.0 != hand_back.0 && release.1 != hand_back.1);
    let asks = binder.asks.borrow().clone();
    assert_eq!(asks, [release, hand_back], "each with its own binding");
    assert!(state.path().join("released").exists());

    std::fs::remove_dir_all(state.path()).unwrap();
    std::fs::create_dir(state.path()).unwrap();
    std::fs::set_permissions(state.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!((released(), handed()), (refused.clone(), refused));
    assert_eq!(binder.asked.get(), 2, "a directory made at the path since");
    assert_eq!(std::fs::read_dir(state.path()).unwrap().count(), 0);

    let source = include_str!("measure.rs");
    for call in ["\npub(super) fn released_in(", "\npub(crate) fn unwound("] {
        let taken = source.split(call).nth(1).expect(call);
        let taken = taken.split(") -> ").next().unwrap();
        assert_eq!(
            taken.matches("(&dyn Steps, &AdmittedDir)").count(),
            1,
            "{call}"
        );
        assert_eq!(taken.matches("u64, u64").count(), 0, "no numbers: {call}");
    }
}

/// The bind module's `DirectoryLockRefusal` by its word, for a tree whose bind module holds no type of that name, which is the start commit of the kind. Where the module holds the type, a glob of the module inside a block hides this one there.
struct DirectoryLockRefusal;

impl DirectoryLockRefusal {
    /// `Some` where `refused` carries an error whose `Debug` word is the type's name. An error of another path with the same word passes it as well, and the crate holds none.
    fn of(refused: &std::io::Error) -> Option<Self> {
        let word = refused.get_ref().map(|carried| format!("{carried:?}"))?;
        (word == "DirectoryLockRefusal").then_some(Self)
    }
}

/// A release that finds the state directory's owner lock held is asked again inside its bound. The binder asks for that lock ahead of every read and change, and a run of this entry whose state name was led to this directory holds it from its admission's acquisition to the refusal inside its probe. With no holder the release is asked once and waits for nothing. With a holder that frees the lock at the third wait, the fourth ask goes through to the binder, which answers for a directory with no mappings record. With a holder that keeps the lock, the answer is the cell's own for a held lock, behind the bound of asks, and the directory holds the lock file alone. Both holders stand in two forms, one for each refusal of the lock: beside the first an acquisition meets the lock of the file `bind.lock`, and beside the second, whose lock file another file replaced behind its acquisition, the holder's byte of the directory. The refusal of that byte carries the bind module's `DirectoryLockRefusal`, which the case reads twice: by the `Debug` word of the carried error, through this file's own [`DirectoryLockRefusal`], and by the bind module's type and its downcast, through a glob of that module inside one block, where the module's type hides the file's. The module is laid over a start commit whose bind module holds no such type: there the name inside the block stays the file's, so the file compiles, and the case holds that only the start form reads the word at both places. That commit's acquisition locks the file alone, and beside the second holder it is refused nothing. Laid over that commit, the case asks the first holder alone. The case runs in a child of its own, where no other case's child holds a copy of a lock it released.
#[test]
fn a_release_that_finds_the_owner_lock_held_is_asked_again_inside_its_bound() {
    use super::measure::{RELEASE_ASKS, RELEASE_BUSY, released_in_by};
    const BY_DIRECTORY: &str = "DirectoryLockRefusal";
    let id = concat!(
        module_path!(),
        "::a_release_that_finds_the_owner_lock_held_is_asked_again_inside_its_bound",
    );
    let id = id.split_once("::").expect("a module").1;
    crate::exact_child::run(id, std::time::Duration::from_secs(60), || {
        let (root, state) = (Dir::new(), Dir::new());
        let host = Host::rooted(root.path(), INSTANCE, BOOT);
        let binder = Io2::over(Binder::new(host, state.path().to_owned()));
        let admitted = AdmittedDir::at(state.path()).unwrap();
        let (binding, _) = Record::sample().standing(Check::Current).unwrap();
        let unrecorded = Err("release: the mappings file: mappings".to_owned());
        let asked = |held: Option<OwnerLock>, frees_at: u32| {
            let (held, waits) = (std::cell::RefCell::new(held), Cell::new(0u32));
            let pause = || {
                waits.set(waits.get() + 1);
                if waits.get() == frees_at {
                    drop(held.borrow_mut().take());
                }
            };
            let lent: (&dyn Steps, _) = (&binder, &admitted);
            let released =
                released_in_by("vol0abc", Some(&binding), lent, u64::MAX, clock_us, pause);
            (released, waits.get())
        };
        let holder = || Some(OwnerLock::acquire(state.path()).expect("the holder's lock"));
        let replaced = || {
            let held = holder();
            let aside = state.path().join("aside");
            std::fs::write(&aside, "").unwrap();
            std::fs::rename(&aside, state.path().join("bind.lock")).unwrap();
            held
        };
        assert_eq!(asked(None, 0), (unrecorded.clone(), 0), "no holder");
        let forms: [(&dyn Fn() -> Option<OwnerLock>, _); 2] =
            [(&holder, None), (&replaced, Some(BY_DIRECTORY))];
        let start_form = include_str!("cell_form.rs") == include_str!("cell_form.start.rs");
        for (holder, refusal) in forms.into_iter().take(2 - usize::from(start_form)) {
            let held = holder();
            let beside = OwnerLock::acquire(state.path()).map(drop).unwrap_err();
            // A glob of a block hides an item of the file. Where the bind module holds `DirectoryLockRefusal`, the name is that type inside this block and `of` is its downcast; where the module holds none, the name stays the file's type, whose `of` reads the word. `beside` is the refusal of the cell's own `OwnerLock`, acquired outside the block, so either `of` reads what that wrapper hands on.
            let (typed, asked_of) = {
                use crate::bind::*;
                let typed = DirectoryLockRefusal::of(&beside).map(|_| BY_DIRECTORY);
                let asked_of = std::any::TypeId::of::<DirectoryLockRefusal>();
                (typed, asked_of)
            };
            drop(held);
            let worded = DirectoryLockRefusal::of(&beside).map(|_| BY_DIRECTORY);
            let the_file_s = asked_of == std::any::TypeId::of::<DirectoryLockRefusal>();
            assert_eq!(
                the_file_s, start_form,
                "the head form asks the bind module's type"
            );
            let met = (beside.kind(), worded, typed);
            let owed = (std::io::ErrorKind::WouldBlock, refusal, refusal);
            assert_eq!(met, owed, "premise: the refusal beside this holder");
            let freed = asked(holder(), 3);
            assert_eq!(
                freed,
                (unrecorded.clone(), 3),
                "a holder that frees: {refusal:?}"
            );
            let kept = asked(holder(), u32::MAX);
            let busy = Err(RELEASE_BUSY.to_owned());
            assert_eq!(
                kept,
                (busy, RELEASE_ASKS - 1),
                "a holder that keeps: {refusal:?}"
            );
        }
        let left = entries(state.path());
        let left: Vec<_> = left.iter().map(|(name, ..)| name.as_path()).collect();
        assert_eq!(left, [Path::new("bind.lock")], "the lock file alone");
    });
}

#[test]
fn a_release_s_retry_ends_with_the_last_busy_answer_where_its_pause_outlasts_the_limit() {
    use super::measure::{RELEASE_ASKS, RELEASE_BUSY, released_in_by};
    struct Busy(Releasing);
    impl Reads for Busy {
        fn host(&self) -> &Host {
            self.0.host()
        }

        fn held(
            &self,
            lock: &OwnerLock,
            host: (&str, &str),
        ) -> Result<Option<(Recorded, bool)>, String> {
            self.0.held(lock, host)
        }

        fn resolved(&self, serial: &str) -> Result<Resolved, String> {
            self.0.resolved(serial)
        }
    }
    impl Steps for Busy {
        fn attached(&self, kind: &str) -> Result<(), String> {
            self.0.attached(kind)
        }

        fn state_dir(&self) -> &Path {
            self.0.state_dir()
        }

        fn bind(
            &self,
            serial: &str,
            manifest: &Manifest,
            whole: bool,
        ) -> Result<Option<Recorded>, Unbound> {
            self.0.bind(serial, manifest, whole)
        }

        fn bound(
            &self,
            state: &Path,
            whole: &Recorded,
            serial: &str,
            cpus: Option<Cpus>,
        ) -> Result<(OwnerLock, crate::native::Environment), Untenured> {
            self.0.bound(state, whole, serial, cpus)
        }

        fn release(
            &self,
            serial: &str,
            whole: Option<&Recorded>,
            left: Left<'_>,
        ) -> Result<Recorded, String> {
            self.0
                .release(serial, whole, left)
                .map_err(|_| RELEASE_BUSY.to_owned())
        }
    }
    let state = Dir::new();
    let admitted = AdmittedDir::at(state.path()).unwrap();
    let binder = Busy(Releasing {
        state: state.path().to_owned(),
        asked: Cell::new(0),
        asks: Default::default(),
    });
    let (binding, _) = Record::sample().standing(Check::Current).unwrap();
    const LIMIT_US: u64 = 1_000;
    let (now, waits) = (Cell::new(0u64), Cell::new(0u32));
    let asked = |step_us: u64| {
        binder.0.asked.set(0);
        now.set(0);
        waits.set(0);
        let pause = || {
            waits.set(waits.get() + 1);
            now.set(now.get() + step_us);
        };
        let (lent, clock): ((&dyn Steps, _), _) = ((&binder, &admitted), || Some(now.get()));
        let released = released_in_by("vol0abc", Some(&binding), lent, LIMIT_US, clock, pause);
        assert_eq!(released, Err(RELEASE_BUSY.to_owned()), "{step_us}");
        (binder.0.asked.get(), waits.get())
    };
    assert_eq!(asked(LIMIT_US), (1, 1), "a pause that ends at the limit");
    assert_eq!(asked(LIMIT_US + 1), (1, 1), "a pause that ends past it");
    assert_eq!(asked(LIMIT_US / 2), (2, 2), "the second pause ends at it");
    let bound = (RELEASE_ASKS, RELEASE_ASKS - 1);
    assert_eq!(asked(0), bound, "an unmoved clock leaves the bound of asks");
}

/// Behind the admission the driver builds the steps of the bind, the tenure, the release and the hand-back over the path the admission's lock resolved (`steps_behind`), so a directory that takes the given state path behind the admission is neither bound nor released in. The given path here leads through a link, which is pointed at another private directory behind the admission: the bind, the release and the hand-back take their lock in the admitted directory, the bind writes no mapping, and the other directory keeps every entry, where the gate's own steps, built from the given path, are refused the release and take their lock in the other directory. The driver's source holds the order: the gate, the admission, the resolved path, the steps behind it, and each use of them.
#[test]
fn a_directory_at_the_given_state_path_behind_the_admission_is_neither_bound_nor_released_in() {
    use super::super::cell::binding::mappings_path;
    use super::measure::{RELEASED_ELSEWHERE, released_in, steps_behind, unwound};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
    let (root, sys) = (Dir::new(), Dir::new());
    let private = |path: &Path| {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    let (first, second) = (root.path().join("first"), root.path().join("second"));
    let (state, other) = (first.join("state"), second.join("state"));
    private(&state);
    private(&other);
    let above = root.path().join("above");
    symlink(&first, &above).unwrap();
    let given = inputs(&above.join("state"), false);
    let host = Host::rooted(sys.path(), INSTANCE, BOOT);
    let gated = gate(&unset, host, &given.state, "io2").expect("the kind's gate");
    let entry = entered(&given.base(), owner(&state), |_| Ok(probed(&given)));
    let (admitted, Admission { lock, .. }) = entry.expect("the admission");
    let behind = steps_behind(&gated, lock.0.state_dir());
    drop(lock);
    let numbers = admitted.identity();

    std::fs::remove_file(&above).unwrap();
    symlink(&second, &above).unwrap();
    std::fs::write(other.join("mappings"), "another cell's\n").unwrap();
    let before = entries(&other);
    assert!(
        numbers.is_some(),
        "premise: the admitted directory was read"
    );
    assert_ne!(named(&gated), numbers, "premise: the given path");

    // Removing `bind.lock` before each step makes its reappearance evidence that the step acquired the admitted directory's lock.
    let lock_file = state.join("bind.lock");
    let made = |step: &dyn Fn() -> bool| {
        let _ = std::fs::remove_file(&lock_file);
        step() && lock_file.is_file()
    };
    let (binding, _) = Record::sample().standing(Check::Current).unwrap();
    let device = Device {
        step: Binding::Reuse,
        bound: Some(binding.clone()),
        ..probed(&given)
    };
    let manifest = Record::sample().manifest();
    let unrecorded = Err("release: the mappings file: mappings".to_owned());
    let bound = made(&|| Steps::bind(&behind, &device.serial, &manifest, false).is_err());
    let released = made(&|| {
        let held: (&dyn Steps, _) = (&behind, &admitted);
        released_in(&device.serial, Some(&binding), held, u64::MAX) == unrecorded
    });
    let handed = made(&|| {
        let held: (&dyn Steps, _) = (&behind, &admitted);
        unwound(&device, Standing::Unrestored, held, u64::MAX) == unrecorded
    });
    assert_eq!(entries(&other), before, "the other directory");
    assert_eq!(named(&behind), numbers, "the steps' path");
    assert!(bound, "the bind takes its lock in the admitted directory");
    assert!(released, "the release reads the admitted directory");
    assert!(handed, "the hand-back reads the admitted directory");
    assert!(!mappings_path(&state).exists(), "no record is written");

    let gate_s: (&dyn Steps, _) = (&gated, &admitted);
    let refused = released_in(&device.serial, Some(&binding), gate_s, u64::MAX);
    assert_eq!(refused, Err(RELEASED_ELSEWHERE.to_owned()));
    let elsewhere = Steps::bind(&gated, &device.serial, &manifest, false);
    assert!(elsewhere.is_err() && other.join("bind.lock").is_file());

    let source = include_str!("measure.rs");
    let driver = source.split("\nfn measured(").nth(1).expect("the driver");
    let driver = driver.split("\n}\n").next().unwrap();
    let built = "let binder = steps_behind(&binder, &inputs.state);";
    assert_eq!(driver.matches(built).count(), 1, "the steps behind");
    let at = |text: &str| driver.find(text).expect(text);
    let steps = [
        at("let binder = match gate("),
        at("= entered_with("),
        at("state: lock.0.state_dir().to_owned(),"),
        at(built),
        at("unwound(&device, standing, (&binder, "),
        at("bind(&device, manifest, &binder, "),
        at("&binder,\n                );"),
        at("let held: (&dyn Steps, _) = (&binder, &admitted);"),
    ];
    assert!(steps.is_sorted(), "{steps:?}");
}

/// With a targets file each arm's judge inputs name a sealed copy of that arm's rows and are the run's inputs otherwise; with none both are the run's inputs. A targets file that cannot be read or split refuses both.
#[test]
fn the_judge_runs_inputs_name_a_sealed_targets_copy_for_each_arm() {
    let dir = Dir::new();
    let plain = inputs(dir.path(), false);
    let judging = Judging::of(&plain).unwrap();
    let unsplit = judging.capture_by(&Pinned::of).unwrap();
    assert_eq!((&judging.none, &unsplit.inputs), (&plain, &plain));

    let candidate = inputs(dir.path(), true);
    let unread = Judging::of(&candidate).err();
    assert_eq!(unread.as_deref(), Some("the targets file: NotFound"));
    let targets = candidate.targets.clone().unwrap();
    std::fs::write(&targets, "{}").unwrap();
    let unsplit = "the targets file: no object of a kind and of rows that each hold an id";
    assert_eq!(Judging::of(&candidate).err().as_deref(), Some(unsplit));

    std::fs::write(&targets, TARGETS).unwrap();
    let judging = Judging::of(&candidate).unwrap();
    let split = copies(TARGETS.as_bytes()).unwrap();
    let sealed = judging.capture_by(&Pinned::of).unwrap();
    let sealed = &sealed.inputs;
    for (arm, copy) in [(&judging.none, &split.none), (sealed, &split.capture)] {
        let path = arm.targets.clone().unwrap();
        assert!(
            path != targets && std::fs::read(&path).unwrap() == *copy,
            "{path:?}"
        );
        let rest = Inputs {
            targets: candidate.targets.clone(),
            ..arm.clone()
        };
        assert_eq!(rest, candidate);
    }
    assert_ne!(judging.none.targets, sealed.targets);
}

/// The capture arm's targets copy and the capture samples' publication are steps of the capture arm alone. The arm "none"'s half of the end seals that arm's copy and no other; the capture arm's copy is sealed in the second half, behind the arm "none"'s verdict. A seal of the capture copy that fails refuses the capture judge by its reason, a seal of it that takes the run past the command's limit refuses the capture judge as late, and so does a capture arm taken up behind that limit, as behind a publication that spent it: in each the arm "none" keeps its exit 0 and its lines, and no capture line is printed. A seal of the arm "none"'s copy that fails refuses both arms.
#[test]
fn a_capture_seal_that_fails_and_a_late_capture_arm_leave_the_arm_none_s_verdict() {
    let run = Run::new(None);
    let inputs = inputs(run.state.path(), true);
    std::fs::write(inputs.targets.as_ref().unwrap(), TARGETS).unwrap();
    stand_in(&inputs, &CAPTURE_LINES, 0);
    let none = membered(&NONE_LINES);
    let seals = std::cell::Cell::new(0);
    let (fails, slow_us) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    let seal = |bytes: &[u8]| {
        seals.set(seals.get() + 1);
        if seals.get() == 2 {
            std::thread::sleep(std::time::Duration::from_micros(slow_us.get()));
        }
        match seals.get() == fails.get() {
            true => Err(std::io::ErrorKind::OutOfMemory.into()),
            false => Pinned::of(bytes),
        }
    };
    let end = |limit_us: u64| End {
        inputs: &inputs,
        kind: "made",
        tools: &run.tools,
        sealing: Some(&run.sealing),
        samples: run.copies.0.as_ref(),
        limit_us,
        rate: 3,
        restart_span_s: 120,
        saturation: None,
        spans: &[],
        seal: &seal,
    };
    let far = clock_us().unwrap() + 600_000_000;
    let arm = Some((&run.capture, run.captured()));
    let first = |fail: usize| {
        seals.set(0);
        fails.set(fail);
        let released = Ok("ok".to_owned());
        let half = end(far).none_judged(Ok(&run.none), released, provenance());
        (half, seals.get())
    };
    // A capture arm whose copy's seal failed states no id it owes; one whose copy was sealed states that copy's ids.
    let withheld = arm_stated(Some("judge"), &[], None);
    let judged_late = arm_stated(Some("judge"), &[], Some(&OWED_CAPTURE));
    let reason = "the targets file: OutOfMemory";

    let ((ended, judging, _), sealed) = first(1);
    assert!(
        ended.exit != 0 && ended.measures.is_empty() && judging.is_none(),
        "both arms: {}",
        ended.record
    );
    assert_eq!(sealed, 1);

    let ((ended, unsealed, install_run), sealed) = first(2);
    assert_eq!(sealed, 1, "the arm none's half seals that arm's copy alone");
    assert!(
        (unsealed.as_ref()).is_some_and(|judging| judging.none.targets.is_some()),
        "the arm none's copy stands"
    );
    let ended = end(far).capture_amended(ended, unsealed.as_ref(), arm, install_run);
    assert_eq!(seals.get(), 2, "the capture arm's copy, in the second half");
    assert_eq!(
        (ended.exit, &ended.measures),
        (0, &none),
        "{}",
        ended.record
    );
    assert_eq!(ended.record["capture"]["judge"], reason);
    assert_eq!(ended.record["arms"]["capture"], withheld);
    assert_eq!(ended.record["arms"]["none"]["printed"], true);

    let ((ended, judging, install_run), _) = first(0);
    slow_us.set(60_000);
    let near = clock_us().unwrap() + 50_000;
    let ended = end(near).capture_amended(ended, judging.as_ref(), arm, install_run);
    slow_us.set(0);
    assert_eq!(seals.get(), 2);
    assert_eq!(
        (ended.exit, &ended.measures),
        (0, &none),
        "a seal past the limit: {}",
        ended.record
    );
    let late = "cell-measures: the limit passed ahead of its start";
    assert_eq!(ended.record["capture"]["judge"], late);
    assert_eq!(ended.record["arms"]["capture"], judged_late);

    let ((ended, judging, install_run), _) = first(0);
    let ended = end(0).capture_amended(ended, judging.as_ref(), arm, install_run);
    assert_eq!(
        (ended.exit, &ended.measures),
        (0, &none),
        "{}",
        ended.record
    );
    assert_eq!(ended.record["capture"]["judge"], late);
    assert_eq!(ended.record["arms"]["capture"], judged_late);
    let digest = sha256_of(run.capture.samples.text().as_bytes());
    assert_eq!(ended.record["capture"]["samples_sha256"], digest.as_str());
}

/// `published_refused` calls [`published_as`] with `EIO` scripted for `refused`. If publication reaches `refused`, `at_refusal` runs once, just before the failure. The returned flag is true exactly when `refused` takes that failure.
fn published_refused(
    lock: &OwnerLock,
    (name, text): (&str, &str),
    refused: super::super::cell::binding::RecordStep,
    at_refusal: impl FnOnce() + 'static,
) -> (Option<String>, bool) {
    use super::super::cell::binding::{RecordStep, SCRIPT, Script, Scripted};
    let outcome = (refused, Scripted::Errno(libc::EIO));
    let mut armed = Some(at_refusal);
    let observe = move |step: RecordStep| {
        let act = (step == refused).then(|| armed.take()).flatten();
        if let Some(act) = act {
            act();
        }
    };
    SCRIPT.set(Some(Script {
        outcomes: vec![outcome],
        reached: Vec::new(),
        observe: Box::new(observe),
    }));
    let digest = published_as(Some(lock), name, text);
    let script = SCRIPT.take().expect("the script of the publication");
    let taken = (outcome.0, Some(outcome.1));
    (digest, script.reached.contains(&taken))
}

/// The samples of each arm are published under the owner lock at their own name, with the digest of their text: the capture samples at theirs, the five phases' at the cell's. No lock, and an entry at the name that is no regular file, publish nothing, and such an entry stays where it stands, a directory as a link. A publication with a sealed copy seals nothing with no lock, publishes nothing where the seal fails, and returns a copy that holds the published bytes with their digest, also where the file at the name is replaced behind it.
#[test]
fn the_capture_samples_are_published_under_the_owner_lock_with_their_digest() {
    use super::super::cell::record::SAMPLES;
    let dir = Dir::new();
    let seals = Cell::new(0);
    let counted = |bytes: &[u8]| {
        seals.set(seals.get() + 1);
        Pinned::of(bytes)
    };
    assert!(published_capture(None, "text\n", &counted).is_none());
    assert_eq!(seals.get(), 0, "no lock, no seal");
    let lock = OwnerLock::acquire(dir.path()).unwrap();
    let capture = dir.path().join(CAPTURE_SAMPLES);
    assert_eq!(capture.file_name().unwrap(), "cell-samples-capture");
    for name in [CAPTURE_SAMPLES, SAMPLES] {
        let named = dir.path().join(name);
        for text in ["first\n", "a second run's\n"] {
            let digest = published_as(Some(&lock), name, text);
            assert_eq!(digest, Some(sha256_of(text.as_bytes())), "{name}");
            assert_eq!(std::fs::read_to_string(&named).unwrap(), text);
        }
        std::fs::remove_file(&named).unwrap();
        std::fs::create_dir(&named).unwrap();
        assert_eq!(published_as(Some(&lock), name, "text\n"), None, "{name}");
        assert!(named.is_dir(), "{name}: another writer's entry stays");
        std::fs::remove_dir(&named).unwrap();
        let elsewhere = Dir::new();
        let file = elsewhere.path().join("another");
        std::fs::write(&file, "another writer's\n").unwrap();
        std::os::unix::fs::symlink(&file, &named).unwrap();
        assert_eq!(published_as(Some(&lock), name, "text\n"), None, "{name}");
        assert!(named.is_symlink(), "{name}: another writer's link stays");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "another writer's\n"
        );
    }
    std::fs::remove_file(&capture).unwrap();
    let unsealed =
        |_: &[u8]| -> std::io::Result<Pinned> { Err(std::io::ErrorKind::OutOfMemory.into()) };
    assert!(published_capture(Some(&lock), "text\n", &unsealed).is_none());
    assert!(!capture.exists(), "a seal that fails publishes nothing");
    let copy = published_capture(Some(&lock), "text\n", &counted).expect("the sealed copy");
    assert_eq!((copy.sha256(), seals.get()), (&*sha256_of(b"text\n"), 1));
    assert_eq!(std::fs::read_to_string(&capture).unwrap(), "text\n");
    std::fs::write(&capture, "another writer's\n").unwrap();
    let sealed = std::fs::read_to_string(copy.path()).unwrap();
    assert_eq!(sealed, "text\n", "the copy keeps the published bytes");
    std::fs::remove_file(&capture).unwrap();
    std::fs::create_dir(&capture).unwrap();
    let unpublished = published_capture(Some(&lock), "text\n", &counted);
    assert!(
        unpublished.is_none() && capture.is_dir(),
        "no copy of a file that was not published"
    );
    std::fs::remove_dir(&capture).unwrap();
    // If directory sync fails after the rename, publication returns `None`, but the destination retains the new contents.
    for earlier in [None, Some("an earlier run's\n")] {
        let _ = std::fs::remove_file(&capture);
        if let Some(earlier) = earlier {
            std::fs::write(&capture, earlier).unwrap();
        }
        let unsynced = super::super::cell::binding::RecordStep::DirectorySync;
        let written = (CAPTURE_SAMPLES, "text\n");
        let (digest, refused) = published_refused(&lock, written, unsynced, || ());
        assert!(refused, "premise: the sync was refused: {earlier:?}");
        assert_eq!(digest, None, "no digest of a failed write: {earlier:?}");
        let left = std::fs::read_to_string(&capture).ok();
        assert_eq!(left.as_deref(), Some("text\n"), "{earlier:?}");
    }
}

/// A write that fails ahead of its rename leaves the regular file that stood at the name: its inode and its bytes stay. The name here is as long as a name may be less three bytes, so the staging name is too long and the write fails before it stages a byte.
#[test]
fn a_write_that_fails_ahead_of_its_rename_leaves_the_file_that_stood_at_the_name() {
    use std::os::unix::fs::MetadataExt;
    let dir = Dir::new();
    let lock = OwnerLock::acquire(dir.path()).unwrap();
    let name = "n".repeat(252);
    let named = dir.path().join(&name);
    std::fs::write(&named, "an earlier writer's\n").unwrap();
    let stood = std::fs::metadata(&named).unwrap().ino();
    let staging = dir.path().join(format!("{name}.tmp"));
    let unstaged = std::fs::write(&staging, "").map_err(|error| error.raw_os_error());
    assert_eq!(unstaged, Err(Some(libc::ENAMETOOLONG)), "premise");
    assert_eq!(published_as(Some(&lock), &name, "text\n"), None);
    assert_eq!(
        std::fs::metadata(&named).ok().map(|file| file.ino()),
        Some(stood)
    );
    assert_eq!(
        std::fs::read_to_string(&named).ok().as_deref(),
        Some("an earlier writer's\n")
    );

    // If the rename is refused after another writer's file takes the name, that file keeps its inode and bytes.
    let named = dir.path().join(CAPTURE_SAMPLES);
    let other = dir.path().join("another");
    std::fs::write(&named, "an earlier writer's\n").unwrap();
    std::fs::write(&other, "another writer's\n").unwrap();
    let put = std::fs::metadata(&other).unwrap().ino();
    let moved = {
        let (other, named) = (other.clone(), named.clone());
        move || std::fs::rename(&other, &named).unwrap()
    };
    let unrenamed = super::super::cell::binding::RecordStep::Rename;
    let written = (CAPTURE_SAMPLES, "text\n");
    let (digest, refused) = published_refused(&lock, written, unrenamed, moved);
    assert!(refused, "premise: the rename was refused");
    assert_eq!(digest, None, "no digest of a failed write");
    assert!(!other.exists(), "premise: the other file took the name");
    assert_eq!(
        std::fs::metadata(&named).ok().map(|file| file.ino()),
        Some(put),
        "another writer's file"
    );
    assert_eq!(
        std::fs::read_to_string(&named).ok().as_deref(),
        Some("another writer's\n")
    );
}

/// The workload file is read ahead of the input check and again behind it: its bytes are taken where the two reads hold the same bytes and those parse to the workload the check read. A file that changed between the two reads is refused by the variable's name, also where both forms parse to one workload (another spacing, or another nonzero miss share, which makes another tape), as is a file that parses to another workload than the check's or cannot be read at either end.
#[test]
fn a_workload_file_that_changed_around_the_input_check_is_refused() {
    let dir = Dir::new();
    let inputs = inputs(dir.path(), false);
    let golden = include_str!("../../../../../../../kestrike-tools/tests/measure/workload.json");
    let checked = Workload::parse(golden.as_bytes()).unwrap();
    let first = Some(golden.as_bytes());
    let changed = Err("KESTRIKE_CELL_WORKLOAD: the file changed around the input check".to_owned());
    assert_eq!(reread(&inputs, &checked, first), changed, "no file");
    std::fs::write(&inputs.workload, golden).unwrap();
    assert_eq!(
        reread(&inputs, &checked, first),
        Ok(golden.as_bytes().to_vec())
    );
    assert_eq!(
        reread(&inputs, &checked, None),
        changed,
        "no read ahead of the check"
    );
    let spaced = golden.replace("\"steady_s\": 2", "\"steady_s\":  2");
    let shared = golden.replace("\"miss_share\": 0.25", "\"miss_share\": 0.75");
    for (other, why) in [
        (&spaced, "another spacing"),
        (&shared, "another miss share"),
    ] {
        assert_ne!(other, golden, "{why}");
        let parsed = Workload::parse(other.as_bytes()).unwrap();
        assert_eq!(
            format!("{parsed:?}"),
            format!("{checked:?}"),
            "premise: {why} parses to the workload the check read"
        );
        std::fs::write(&inputs.workload, other).unwrap();
        assert_eq!(reread(&inputs, &checked, first), changed, "{why}");
        let same = reread(&inputs, &checked, Some(other.as_bytes()));
        assert_eq!(same, Ok(other.as_bytes().to_vec()), "{why} at both reads");
    }
    let longer = golden.replace("\"steady_s\": 2", "\"steady_s\": 3");
    assert_ne!(longer, golden);
    std::fs::write(&inputs.workload, &longer).unwrap();
    assert_eq!(
        reread(&inputs, &checked, Some(longer.as_bytes())),
        changed,
        "another steady span"
    );
    std::fs::write(&inputs.workload, "{").unwrap();
    assert_eq!(
        reread(&inputs, &checked, Some(b"{")),
        changed,
        "no workload"
    );
}
