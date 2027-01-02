//! The characterization's parts that run without a device: the eight lines over the judge's lines of a recorded fio output, the two tool runs and the run's end over a stand-in for the tools, and the refusals of the class, of the limit, of fio's variable and of a recorded binding.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde_json::{Value, json};

use super::super::cell::binding::{BOOT, Host, INSTANCE, OwnerLock};
use super::super::cell::inputs::{CLASSES, Inputs, Workload};
use super::super::cell::measure::{Reads, clock_us};
use super::super::cell::record::{Binding, Ended};
use super::super::cell::state;
use super::super::cell::tools::{Hashed, Pinned, Tools, sha256_of};
use super::admission::admitted;
use super::cell_form::{path_of, refused};
use super::characterize::{
    Collected, FIO_BYTES, JOB, NAMED_ELSEWHERE, OUTPUT, RAW, RAW_BLOCK, RECEIPT, Raw, Stated, Sums,
    class_admitted, executable_sha256, fio_listed, fio_named, fio_named_by, fio_of, fio_placed,
    guarded_lock, guarded_lock_by, held_admitted, limit_admitted, misses_admitted, node_of,
    node_opened, printed, procfs_devices, through_procfs, unbound, under_targets, volume_admitted,
};
use super::measure::{CAPTURE_SAMPLES, HELD_BY_A_RUN, reserved_input};
use super::measure_tests::{inputs, once_free, quoted, shell_in, shell_pinned as tools};
use super::relay::{CAPTURED, NONE};
use super::tenure::identity;
use super::tenure_tests::{Dir, Restored, entries};

/// A recorded output of fio 3.32 for the tools' golden workload, of kind `made`, and the seven lines `measure-judge fio` prints for it: both are the tools' own golden files, which that judge's cases hold to each other.
const OUTPUT_RECORDED: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/fio.json");
const RAW_LINES: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/raw-measures.txt");

/// The eight lines of the recorded output: the five rows of the arm "none", in the order the judge prints that arm's measures, and the three of the capture arm, each with the figures of its raw counterpart in [`RAW_LINES`] and the member.
const EIGHT: [&str; 8] = [
    r#"MEASURE {"target": "made.hit-latency-p50", "value": 1.581, "low": 1.581, "high": 1.581, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.hit-latency-p99", "value": 2.146, "low": 2.146, "high": 2.146, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.fill-latency-p99", "value": 3.883, "low": 3.883, "high": 3.883, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.hit-throughput", "value": 1046485120, "low": 524288000, "high": 1258291200, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.fill-throughput", "value": 657847880, "low": 648758272, "high": 671088640, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.hit-latency-p50-capture", "value": 1.581, "low": 1.581, "high": 1.581, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.hit-latency-p99-capture", "value": 2.146, "low": 2.146, "high": 2.146, "members": {"warm_install_run": 1048576}}"#,
    r#"MEASURE {"target": "made.hit-throughput-capture", "value": 1046485120, "low": 524288000, "high": 1258291200, "members": {"warm_install_run": 1048576}}"#,
];

/// The bytes a case seals as the workload file's, in the place of the bytes a run's input check reads: the cases run no input check. No file of a case holds them: the cases' workload path names no file, so a tool that is handed that path reads nothing.
const WORKLOAD_BYTES: &[u8] = b"the workload file's bytes as the input check read them\n";

/// The sealed copy of [`WORKLOAD_BYTES`] that every run of these cases hands its tools.
static WORKLOAD: LazyLock<Pinned> =
    LazyLock::new(|| Pinned::of(WORKLOAD_BYTES).expect("a sealed copy"));

/// The digest of [`WORKLOAD_BYTES`], which the stand-in's receipt names.
fn workload_sha256() -> String {
    sha256_of(WORKLOAD_BYTES)
}

/// The device number a case states for the volume's kernel node, which the stand-in's receipt names as a block device's.
const NODE: u64 = 66_305;

/// The check of the node behind `fio-run` in a case whose host shows the node as it stood ahead of the run.
fn same_node() -> Result<u64, String> {
    Ok(NODE)
}

/// The entry of the state directory that holds the run's mark of an unproven stop, by the name the cell's probe reads it under.
const MARK: &str = "cell-unstopped";

/// A late-start refusal yields `Writer::Ended`. `RECORD` uses `fio_left` for all other `fio-run` runner errors, including pre-spawn failures, because the error does not establish whether `fio` can still write the volume.
const LEFT: &str = "the runner ended in an error at fio-run that cannot be told from one behind a start: if fio-run started, it and every fio it started can still write the volume; unstopped states the mark";

const STANDS: &str = "the end of fio-run is unproven: the entry cell-unstopped stands in the state directory, and under it every command of the kind and of the cell that is given this state directory and binds the volume is refused in this boot, in the cell's words on an unproven stop";

const UNREAD: &str = "; a command given another state directory, another host the volume is attached to, and the cell's fill and check read no mark, so the operator keeps them off the volume by hand, from ahead of the run until this run's command has returned, fio-run and every fio process it started have exited and no process holds the node; ";

fn own_note() -> String {
    format!(
        "{STANDS}, though no driver was stopped{UNREAD}a reboot of the host lifts the mark, or the operator's removal of the entry once this run's command has returned, they have exited and no process holds the node, where no other command of the cell has run in this state directory since this record; where one has, a reboot alone lifts the mark; the operator removes the entry only where the state path has named the same directory since this record; where a mount, a link or a name on that path changed in between, a reboot alone lifts the entry"
    )
}

fn unowned_note() -> String {
    format!(
        "{STANDS}{UNREAD}the entry holds this boot's id and is not read as the file this run lodged there, so its writer is unknown: it can be the mark of a driver's stop that was not proven, and a reboot of the host alone lifts it"
    )
}

/// The tools' golden workload file, whose recorded fio output [`OUTPUT_RECORDED`] is.
const WORKLOAD_GOLDEN: &str =
    include_str!("../../../../../../../kestrike-tools/tests/measure/workload.json");

/// A standard output that refuses every write.
pub(super) struct Refusing;

impl std::io::Write for Refusing {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn raw_lines() -> Vec<String> {
    RAW_LINES.lines().map(str::to_owned).collect()
}

/// The inputs of a characterization in `state`: those of the measure's cases under the class `characterization`, with a device node that names no file.
fn characterizing(state: &Path) -> Inputs {
    Inputs {
        class: "characterization".to_owned(),
        ..inputs(state, false)
    }
}

/// What a stand-in for the tools does: the lines it prints as `fio`, the two exits, and the receipt it writes as `fio-run`, or `None` where it writes none.
struct StandIn<'s> {
    lines: &'s str,
    statuses: (i32, i32),
    receipt: Option<String>,
}

impl StandIn<'_> {
    /// A stand-in whose two tools end with exit 0 and whose receipt names the case's workload digest, the digest of the recorded output, a block device of the case's number and, as the tool's receipt does, the invocation: fio's program, the output's name and the job text's name in its argument vector and the device's path, each a mark that the stand-in fills with what its run was handed.
    fn whole() -> Self {
        let output = sha256_of(OUTPUT_RECORDED.as_bytes());
        let (workload, job) = (workload_sha256(), sha256_of(b"[prefill]\n"));
        let receipt = format!(
            r#"{{"form": 1, "workload_sha256": "{workload}", "job_sha256": "{job}", "arguments": ["@FIO@", "--filename=node", "--size=1", "--output-format=json", "--output=@OUTPUT@", "@JOB@"], "device": {{"path": "@DEVICE@", "rdev": {NODE}, "type": "block"}}, "output_sha256": "{output}"}}"#
        );
        Self {
            lines: RAW_LINES,
            statuses: (0, 0),
            receipt: Some(receipt),
        }
    }

    /// Writes the stand-in at `inputs.top` and a stand-in for fio beside it, and returns fio's path. Each run of the tools adds its words to `words`, a line a run, and the digest of each file it was handed to `handed`, a line a file: as `fio-run` the workload's, and as `fio` the workload's, the output's and the receipt's. As `fio-run` it first copies the run's mark, as it stands at its start, to `marked`, then refuses a name that stands, the receipt's staging name among them and a link that leads nowhere, as the tool does, and otherwise writes a job text, the recorded output and its receipt under the three names it was handed, and exits `statuses.0`. As `fio` it prints `lines` and exits `statuses.1`.
    fn written(&self, inputs: &Inputs) -> PathBuf {
        let state = &inputs.state;
        std::fs::write(state.join("recorded.json"), OUTPUT_RECORDED).unwrap();
        std::fs::write(state.join("judge.out"), self.lines).unwrap();
        let named = |name: &str| quoted(&state.join(name));
        let (words, recorded, judge) = (named("words"), named("recorded.json"), named("judge.out"));
        let handed = named("handed");
        let (mark, marked) = (named(MARK), named("marked"));
        let receipt = match &self.receipt {
            Some(receipt) => {
                std::fs::write(state.join("receipt.json"), receipt).unwrap();
                format!(
                    "sed -e \"s|@FIO@|$fio|\" -e \"s|@DEVICE@|$device|\" -e \"s|@JOB@|$job|\" -e \"s|@OUTPUT@|$output|\" {} > \"$receipt\"",
                    named("receipt.json")
                )
            }
            None => ":".to_owned(),
        };
        let (run, judged) = self.statuses;
        let script = format!(
            "#!/bin/sh\necho \"$*\" >> {words}\nword=\"$2\"\nworkload=; job=; output=; receipt=; fio=; device=\n\
             while [ $# -gt 1 ]; do\n  case \"$1\" in --workload) workload=\"$2\";; --job) job=\"$2\";; --output) output=\"$2\";; --receipt) receipt=\"$2\";; --fio) fio=\"$2\";; --device) device=\"$2\";; esac\n  shift\ndone\n\
             digest() {{ sha256sum < \"$1\" | cut -d' ' -f1 >> {handed}; }}\n\
             case \"$word\" in\n  fio-run)\n    cat {mark} > {marked} 2> /dev/null\n    digest \"$workload\"\n    \
             for name in \"$job\" \"$output\" \"$receipt\" \"$receipt.part\"; do {{ [ -e \"$name\" ] || [ -L \"$name\" ]; }} && exit 1; done\n    \
             echo '[prefill]' > \"$job\"; cat {recorded} > \"$output\"; {receipt}\n    exit {run};;\n  \
             fio) digest \"$workload\"; digest \"$output\"; digest \"$receipt\"; cat {judge}; exit {judged};;\n  *) exit 2;;\nesac\n"
        );
        std::fs::write(&inputs.top, script).unwrap();
        let fio = state.join("fio");
        std::fs::write(&fio, b"#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&fio, std::fs::Permissions::from_mode(0o755)).unwrap();
        fio
    }
}

/// The digest of the stand-in for fio that [`StandIn::written`] writes.
fn fio_sha256() -> String {
    sha256_of(b"#!/bin/sh\nexit 0\n")
}

/// The receipt that the stand-in writes from `template` in a run over `inputs` with `fio` as fio's program: each mark filled with what the run hands `fio-run`.
fn receipt_filled(template: &str, inputs: &Inputs, fio: &Path) -> String {
    let named = |name: &str| {
        let at = (inputs.state).join(format!("{name}.{}.{}", inputs.run, inputs.cycle));
        at.to_str().expect("a name in UTF-8").to_owned()
    };
    template
        .replace("@FIO@", fio.to_str().expect("a path in UTF-8"))
        .replace("@DEVICE@", inputs.device.to_str().expect("a path in UTF-8"))
        .replace("@JOB@", &named(JOB))
        .replace("@OUTPUT@", &named(OUTPUT))
}

fn words(state: &Path) -> Vec<String> {
    lines_of(&state.join("words")).unwrap_or_else(|unread| panic!("{unread}"))
}

/// The lines of the stand-in's record file at `path`: none where the file is absent, which is what shows that no tool wrote it, and the refusal of a file that stands and cannot be read, which shows nothing.
fn lines_of(path: &Path) -> Result<Vec<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text.lines().map(str::to_owned).collect()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(format!("{}: {:?}", path.display(), error.kind())),
    }
}

/// The digests of the files the stand-in's runs were handed, in the order [`StandIn::written`] states.
fn handed(state: &Path) -> Vec<String> {
    lines_of(&state.join("handed")).unwrap_or_else(|unread| panic!("{unread}"))
}

/// The host's load that a case hands a run for its end, apart from the load the cases state for its start.
fn loaded() -> Option<String> {
    Some("0.70 0.80 0.90".to_owned())
}

fn stated() -> Stated<'static> {
    Stated {
        executable_sha256: "e0e0",
        serial: "vol0123456789abcde",
        rate: 1200,
        load_start: Some("0.10 0.20 0.30".to_owned()),
    }
}

/// The sums of the tools' golden workload, read from its file as the driver reads the kind's: its one weighted class is a body of whole blocks, so the bodies equal the blocks and a raw rate of the recorded output is printed as it stands.
fn golden() -> Sums {
    let workload = Workload::parse(WORKLOAD_GOLDEN.as_bytes()).expect("the golden workload");
    Sums::of_workload(&workload).expect("its sums")
}

/// `aliased_input` returns the state's variable when listing an existing host device directory fails, regardless of the test fixture. `device_dir_listed` uses the driver's listing procedure to report the directory and error kind. `NotFound` satisfies the premise because the missing path contributes no entry to compare.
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

/// The class table of the kind's workload file: four bodies at equal weights.
const KIND_CLASSES: [(u64, u64); 4] = [(8192, 1), (15_743, 1), (241_011, 1), (8076, 1)];

/// A run over `inputs` with `fio` as fio's program at the digest of the stand-in's, a limit `limit_us` and no owner lock.
fn raw<'r>(
    inputs: &'r Inputs,
    tools: &'r Result<Tools, String>,
    fio: (&'r Path, &'r str),
    limit_us: u64,
) -> Raw<'r> {
    Raw {
        inputs,
        kind: "made",
        tools,
        fio: fio.0,
        fio_sha256: fio.1,
        rdev: NODE,
        node: &same_node,
        boot: BOOT,
        workload: &WORKLOAD,
        sealing: None,
        limit_us,
        timed_us: 0,
        sums: golden(),
        install_run: 1 << 20,
    }
}

/// The run's end over `inputs` with the stand-in `tool`, the real clock and a limit ten minutes ahead, under the run's mark, which the state directory of a new case admits.
fn ended(inputs: &Inputs, tool: &StandIn<'_>) -> Ended {
    let fio = tool.written(inputs);
    let limit_us = clock_us().unwrap() + 600_000_000;
    let (tools, digest) = (tools(), fio_sha256());
    let run = raw(inputs, &tools, (&fio, &digest), limit_us);
    run.marked(&stated(), &mut clock_us, &loaded)
        .expect("the mark")
}

/// Each raw figure is printed under the id of the row it bounds, with its own value, low and high and with the member: the five rows of the arm "none" in the order the judge prints that arm's measures, then the three rows of the capture arm with the figures of their twins. The two raw lines that bound no row of the kind are dropped: with the figures of `raw-read-p90` changed, which the recorded output holds equal to those of `raw-read-p99`, the eight lines stand as they stood. A judge that printed no line of a row's counterpart gives no line at all.
#[test]
fn the_raw_lines_of_a_recorded_output_stand_under_the_eight_target_ids_with_the_member() {
    let raw = raw_lines();
    let lines =
        |raw: &[String]| under_targets(raw, "made", golden(), 1 << 20).map(|(lines, _)| lines);
    assert_eq!(raw.len(), 7, "the judge's seven raw lines");
    assert_eq!(lines(&raw).unwrap(), EIGHT);
    for dropped in ["raw-read-p90", "raw-read-large-p99"] {
        assert!(raw.iter().any(|line| line.contains(dropped)), "{dropped}");
        assert!(
            !EIGHT.iter().any(|line| line.contains(dropped)),
            "{dropped}"
        );
    }
    let p90 =
        r#"MEASURE {"target": "made.raw-read-p90", "value": 2.146, "low": 2.146, "high": 2.146}"#;
    let other = p90.replace("2.146", "2.000");
    assert!(raw.contains(&p90.to_owned()), "the recorded line of p90");
    let changed: Vec<String> = (raw.iter())
        .map(|line| {
            if line == p90 {
                other.clone()
            } else {
                line.clone()
            }
        })
        .collect();
    assert_eq!(lines(&changed).unwrap(), EIGHT);
    for counterpart in [
        "raw-read-p50",
        "raw-read-p99",
        "raw-write-p99",
        "raw-read-rate",
        "raw-write-rate",
    ] {
        let lacking: Vec<String> = (raw.iter())
            .filter(|line| !line.contains(&format!(".{counterpart}\"")))
            .cloned()
            .collect();
        assert_eq!(lacking.len(), 6, "{counterpart}");
        let refused = lines(&lacking);
        let why = format!("measure-judge printed no line of {counterpart}");
        assert_eq!(refused, Err(why));
    }
    assert!(
        under_targets(&raw, "io2", golden(), 1 << 20).is_err(),
        "lines of another kind"
    );
}

/// Under a rate row's id the raw rate is printed in body bytes a second: fio's whole-block bytes a second times the classes' bodies over their whole-block lengths, at the kind's weights. A raw rate of exactly a number of commands a second times the whole-block mean prints that number times the mean body, the value a rate row's limit states for it, and not more. A class table with one class changed moves both sums and the printed figure. A latency line is printed as the judge printed it, whatever the sums, and the record's part states the two sums with fio's own figures and the printed ones.
#[test]
fn a_raw_rate_is_printed_in_body_bytes_a_second_and_a_raw_latency_as_the_judge_printed_it() {
    let kind = Sums::of(&KIND_CLASSES).unwrap();
    assert_eq!(kind.both(), (273_022, 274_432));
    let commands = 16_000_u64;
    let (blocks_rate, bodies_rate) = (commands * 274_432 / 4, commands * 273_022 / 4);
    assert_eq!((blocks_rate, bodies_rate), (1_097_728_000, 1_092_088_000));
    let rate = |name: &str, value: u64| {
        format!(
            r#"MEASURE {{"target": "made.{name}", "value": {value}, "low": {}, "high": {}}}"#,
            value - 4096,
            value + 4096
        )
    };
    let raw: Vec<String> = raw_lines()
        .into_iter()
        .map(|line| match line.contains("raw-read-rate") {
            true => rate("raw-read-rate", blocks_rate),
            false => line,
        })
        .collect();
    let (lines, rates) = under_targets(&raw, "made", kind, 1 << 20).unwrap();
    let printed = |row: &str| {
        let head = format!("MEASURE {{\"target\": \"made.{row}\", ");
        let line = lines.iter().find_map(|line| line.strip_prefix(&head));
        line.unwrap_or_else(|| panic!("{row}: {lines:?}"))
            .to_owned()
    };
    let member = r#", "members": {"warm_install_run": 1048576}}"#;
    let in_body_bytes =
        format!(r#""value": 1092088000, "low": 1092083925, "high": 1092092074{member}"#);
    assert_eq!(printed("hit-throughput"), in_body_bytes);
    assert_eq!(printed("hit-throughput-capture"), in_body_bytes);
    let write = r#""value": 654467933, "low": 645425026, "high": 667640663"#;
    assert_eq!(printed("fill-throughput"), format!("{write}{member}"));
    let (golden_lines, _) = under_targets(&raw, "made", golden(), 1 << 20).unwrap();
    for (at, row) in ["hit-latency-p50", "hit-latency-p99", "fill-latency-p99"]
        .iter()
        .enumerate()
    {
        assert_eq!(lines[at], EIGHT[at], "{row}: a time is not converted");
        assert_eq!(golden_lines[at], EIGHT[at], "{row}");
    }
    let stated = json!({
        "bodies": 273_022,
        "blocks": 274_432,
        "raw-read-rate": {
            "fio": {"value": blocks_rate, "low": blocks_rate - 4096, "high": blocks_rate + 4096},
            "printed": {"value": bodies_rate, "low": 1_092_083_925, "high": 1_092_092_074},
        },
        "raw-write-rate": {
            "fio": {"value": 657_847_880, "low": 648_758_272, "high": 671_088_640},
            "printed": {"value": 654_467_933, "low": 645_425_026, "high": 667_640_663},
        },
    });
    assert_eq!(rates, stated);

    let mut other = KIND_CLASSES;
    other[3] = (4096, 1);
    let moved = Sums::of(&other).unwrap();
    assert_eq!(moved.both(), (269_042, 270_336));
    let (lines, rates) = under_targets(&raw, "made", moved, 1 << 20).unwrap();
    let value = 1_092_473_575_u64;
    assert_ne!(value, bodies_rate);
    assert_eq!(rates["raw-read-rate"]["printed"]["value"], json!(value));
    assert!(
        lines[3].contains(&format!("\"value\": {value}, ")),
        "{}",
        lines[3]
    );
}

/// The sums are taken over the workload's class table as the tools read it for the raw jobs: each class's body, with no metadata, at its weight, and the body's length in whole blocks. A weight above 1 counts its class that many times in both sums.
#[test]
fn the_sums_are_the_workload_s_bodies_and_their_whole_block_lengths_at_its_weights() {
    assert_eq!(golden().both(), (1_048_576, 1_048_576));
    let unequal = WORKLOAD_GOLDEN
        .replace("\"object_bytes\": [4096, ", "\"object_bytes\": [4000, ")
        .replace("\"weights\": [0, 1]", "\"weights\": [1, 1]");
    assert_ne!(unequal, WORKLOAD_GOLDEN);
    let workload = Workload::parse(unequal.as_bytes()).expect("the changed workload");
    let sums = Sums::of_workload(&workload).expect("its sums");
    assert_eq!(sums.both(), (4000 + 1_048_576, 4096 + 1_048_576));
    assert_eq!(
        Sums::of(&[(1, 3), (4096, 1)]).map(|sums| sums.both()),
        Some((4099, 16_384))
    );
}

/// A class table that gives no conversion gives no sums: no class, no class with a weight, a weighted body of no byte, a body whose whole blocks pass the type, a product or a sum of the bodies, of the blocks or of the weights that passes it, and weights at which the classes of one whole-block length hold no whole percent of the weights, since the tools hand fio whole percents and the raw jobs would draw another mix than the cache's requests. Classes that share a length share its percent. A raw rate line that is no three whole numbers refuses every line.
#[test]
fn a_class_table_or_a_rate_line_that_gives_no_conversion_is_refused() {
    assert_eq!(Sums::of(&[]), None, "no class");
    assert_eq!(Sums::of(&[(8192, 0)]), None, "no class with a weight");
    assert_eq!(Sums::of(&[(0, 1)]), None, "a body of no byte");
    assert_eq!(
        Sums::of(&[(u64::MAX, 2)]),
        None,
        "a body whose whole blocks pass the type"
    );
    let unrounded = [(u64::MAX - RAW_BLOCK + 2, 1), (1, 1)];
    assert_eq!(
        Sums::of(&unrounded),
        None,
        "the least body whose whole blocks pass the type, beside a class that fits"
    );
    // Each rounded body below fits in `u64`; `Sums::of` returns `None` because a weighted product or a total exceeds `u64::MAX`.
    let past: [(&[(u64, u64)], &str); 5] = [
        (&[(1 << 62, 4)], "a weighted body, and its blocks with it"),
        (
            &[(1 << 63, 1), (1 << 63, 1)],
            "the bodies' sum, and the blocks' with it",
        ),
        (
            &[(u64::MAX / 3, 3)],
            "a class's weighted blocks over bodies that fit",
        ),
        (
            &[(u64::MAX - RAW_BLOCK - 1, 1), (RAW_BLOCK + 1, 1)],
            "the blocks' sum over bodies that fit",
        ),
        (
            &[(RAW_BLOCK, 2), (0, u64::MAX)],
            "the weights' sum over blocks that fit",
        ),
    ];
    for (classes, sum) in past {
        let rounds = |(body, _): &(u64, u64)| body.checked_next_multiple_of(RAW_BLOCK).is_some();
        assert!(classes.iter().all(rounds), "{sum}: each body rounds up");
        assert_eq!(Sums::of(classes), None, "{sum} past the type");
    }
    assert_eq!(Sums::of(&[(4096, 1), (8192, 2)]), None, "a third");
    let thirds = [(100, 1), (200, 1), (5000, 1)];
    assert_eq!(Sums::of(&thirds), None, "two thirds of one length");
    let halves = [(1, 1), (2, 1), (5000, 1), (6000, 1)];
    assert_eq!(
        Sums::of(&halves).map(|sums| sums.both()),
        Some((11_003, 24_576)),
        "two classes of a length share its half"
    );
    assert!(Sums::of(&KIND_CLASSES).is_some(), "the kind's quarters");

    let kind = Sums::of(&KIND_CLASSES).unwrap();
    let decimal = raw_lines()
        .into_iter()
        .map(|line| match line.contains("raw-write-rate") {
            true => line.replace("657847880", "657847880.5"),
            false => line,
        })
        .collect::<Vec<String>>();
    let refused = under_targets(&decimal, "made", kind, 1 << 20).unwrap_err();
    assert_eq!(
        refused,
        "measure-judge printed raw-write-rate in another form"
    );
}

/// The block this case rounds a body up to is the tools' own: the raw mode's source states one block length and rounds each class's bytes up to whole blocks of it.
#[test]
fn the_block_of_the_conversion_is_the_block_the_tools_round_a_class_up_to() {
    let source = include_str!("../../../../../../../kestrike-tools/src/measure/fio.rs");
    assert!(source.contains(&format!("const BLOCK: u128 = {RAW_BLOCK};")));
    assert!(source.contains("u128::from(bytes).div_ceil(BLOCK) * BLOCK"));
}

/// The run and its stand-in depend on `measure-judge`'s command name, `fio-run` and `fio` flags, receipt keys, and `block` device type. `fio-run` rejects an existing entry at the job, output, receipt, or `.part` path, including a dangling symlink.
#[test]
fn the_flags_the_receipt_s_members_and_the_refused_names_are_the_tools_own() {
    let source = include_str!("../../../../../../../kestrike-tools/src/tools/measure_judge.rs");
    let between = |start: &str, end: &str| {
        let behind = source.split_once(start).map(|(_, behind)| behind);
        let stated = behind.and_then(|behind| behind.split_once(end));
        stated.map_or_else(|| panic!("{start} to {end}"), |(stated, _)| stated)
    };
    let flags = "input::flags(rest, names)";
    let run_flags = between(r#"Some("fio-run") => {"#, flags);
    let judge_flags = between(r#"Some("fio") => {"#, flags);
    let members = between("const RECEIPT_KEYS: ", "];");
    let device = between("const DEVICE_KEYS: ", "];");
    let absent = between("fn absent(path: &Path) -> Result<(), String> {", "\n}\n");
    let held: [(&str, &[&str]); 6] = [
        (
            run_flags,
            &[
                r#""--workload""#,
                r#""--device""#,
                r#""--fio""#,
                r#""--job""#,
                r#""--output""#,
                r#""--receipt""#,
            ],
        ),
        (
            judge_flags,
            &[r#""--workload""#, r#""--output""#, r#""--receipt""#],
        ),
        (
            members,
            &[
                r#""workload_sha256""#,
                r#""job_sha256""#,
                r#""arguments""#,
                r#""device""#,
                r#""output_sha256""#,
            ],
        ),
        (device, &[r#""path""#, r#""rdev""#, r#""type""#]),
        (absent, &["fs::symlink_metadata(path)", "Ok(_) => Err("]),
        (
            source,
            &[
                r#"pub const NAME: &str = "measure-judge";"#,
                r#"DeviceFileType::Block => "block","#,
                r#"format!("--output={output}"),"#,
                r#"part.push(".part");"#,
                "let names = [&run.job, &run.output, &run.receipt, &part];",
                "absent(name)?;",
            ],
        ),
    ];
    let unstated: Vec<&str> = (held.iter())
        .flat_map(|(text, fragments)| {
            fragments
                .iter()
                .filter(move |fragment| !text.contains(**fragment))
        })
        .copied()
        .collect();
    assert!(
        unstated.is_empty(),
        "the tools' source no longer states {unstated:?}"
    );
}

/// The rows the characterization prints are the kind's eight: its five measures are the arm "none"'s, each once, and its capture rows are the capture arm's three. A hit's rows take the raw read figures and a fill's the raw write figures.
#[test]
fn the_characterization_s_rows_are_the_rows_of_the_measure_case_s_two_arms() {
    let mut rows: Vec<&str> = RAW.iter().map(|(measure, _)| *measure).collect();
    let mut none = NONE.to_vec();
    rows.sort_unstable();
    none.sort_unstable();
    assert_eq!(rows, none);
    assert!(CAPTURED.iter().all(|measure| rows.contains(measure)));
    for (measure, counterpart) in RAW {
        let side = if measure.starts_with("hit-") {
            "raw-read-"
        } else {
            "raw-write-"
        };
        assert!(counterpart.starts_with(side), "{measure}: {counterpart}");
    }
}

/// A run over a recorded fio output prints the eight lines and `RECORD`. `fio-run` is handed the sealed copy of the workload's bytes, the device's node, fio's path and the run's three names in the state directory, and `fio` the same sealed copy with sealed copies of the output and of the receipt, with no targets file: neither tool is handed the workload file's name, and the judge is handed neither of the two names. The record holds every member the usage text names: what the driver states, the run's inputs, the three names, the digests of the output and the receipt as the judge was handed them, the judge's seven lines, the count of the lines and exit 0.
#[test]
fn a_run_over_a_recorded_fio_output_prints_the_eight_lines_and_its_record() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let ended = ended(&inputs, &StandIn::whole());
    assert_eq!(ended.measures, EIGHT);

    let named = |name: &str| format!("{name}.made-run-1.1");
    let at = |name: &str| state.path().join(named(name));
    let (workload, device) = (WORKLOAD.path(), inputs.device.display());
    let workload = workload.display();
    let (job, output, receipt) = (at(JOB), at(OUTPUT), at(RECEIPT));
    let (job, output, receipt) = (job.display(), output.display(), receipt.display());
    let fio = state.path().join("fio");
    let run = format!(
        "measure-judge fio-run --workload {workload} --device {device} --fio {} --job {job} --output {output} --receipt {receipt}",
        fio.display()
    );
    let sealed = format!("/proc/{}/fd/", std::process::id());
    let judge = format!("measure-judge fio --workload {workload} --output {sealed}");
    let ran = words(state.path());
    assert_eq!(ran.len(), 2, "{ran:?}");
    assert_eq!(ran[0], run);
    let copies = ran[1].strip_prefix(&judge).expect(&ran[1]);
    let (_, receipt_copy) = copies.split_once(" --receipt ").expect(&ran[1]);
    assert!(receipt_copy.starts_with(&sealed), "{}", ran[1]);
    let named_at = state.path().display().to_string();
    assert!(!ran[1].contains(&named_at), "the judge is handed no name");
    let named_workload = inputs.workload.display().to_string();
    assert!(!ran.iter().any(|words| words.contains(&named_workload)));

    let digest = |name: &str| sha256_of(&std::fs::read(at(name)).unwrap());
    assert_eq!(digest(OUTPUT), sha256_of(OUTPUT_RECORDED.as_bytes()));
    let sealed_workload = workload_sha256();
    let handed_to = [
        &sealed_workload,
        &sealed_workload,
        &digest(OUTPUT),
        &digest(RECEIPT),
    ];
    assert_eq!(
        handed(state.path()).iter().collect::<Vec<_>>(),
        handed_to,
        "each tool read the sealed bytes"
    );
    let mut record = json!({
        "form": 1,
        "run": "made-run-1",
        "cycle": 1,
        "kind": "made",
        "seed": 6,
        "class": "characterization",
        "commit": "0".repeat(40),
        "executable_sha256": "e0e0",
        "tools_sha256": tools().unwrap().sha256(),
        "rustc": env!("KESTRIKE_RUSTC_VERSION"),
        "load_source": "/proc/loadavg",
        "load_start": "0.10 0.20 0.30",
        "workload_sha256": workload_sha256(),
        "working": {"requests_per_second": 1200},
        "device": {"node": "/dev/nvme1n1", "serial": "vol0123456789abcde", "rdev": NODE},
        "fio": {"path": fio, "sha256": fio_sha256()},
        "warm": {"install_run": 1 << 20},
        "raw": {
            "job": named(JOB),
            "output": named(OUTPUT),
            "receipt": named(RECEIPT),
            "output_sha256": digest(OUTPUT),
            "receipt_sha256": digest(RECEIPT),
            "lines": raw_lines(),
            "rates": {
                "bodies": 1_048_576,
                "blocks": 1_048_576,
                "raw-read-rate": {
                    "fio": {"value": 1_046_485_120, "low": 524_288_000, "high": 1_258_291_200},
                    "printed": {"value": 1_046_485_120, "low": 524_288_000, "high": 1_258_291_200},
                },
                "raw-write-rate": {
                    "fio": {"value": 657_847_880, "low": 648_758_272, "high": 671_088_640},
                    "printed": {"value": 657_847_880, "low": 648_758_272, "high": 671_088_640},
                },
            },
        },
        "measures": 8,
        "cut": null,
        "limit": null,
        "fio_left": null,
        "unstopped": null,
        "exit": 0,
    });
    record["load_end"] = json!("0.70 0.80 0.90");
    assert_eq!((ended.exit, &ended.record), (0, &record));
    let marked = std::fs::read_to_string(state.path().join("marked")).unwrap();
    assert_eq!(
        marked, BOOT,
        "the mark stood with the boot's id when fio-run started"
    );
    assert!(
        !state.path().join(MARK).exists(),
        "and it left at the proven end"
    );

    let mut out = Vec::new();
    assert_eq!(printed(&ended, &mut out), 0);
    let mut text: String = EIGHT.iter().map(|line| format!("\n{line}\n")).collect();
    text.push_str(&format!("\nRECORD {record}\n"));
    assert_eq!(String::from_utf8(out).unwrap(), text);
}

/// A run that a tool or a check behind it ends prints `RECORD` and no line, with exit 1 and what ended it under `cut`: a `fio-run` that exits otherwise than 0, behind which no judge starts; a judge that exits otherwise than 0, that prints a line the cell refuses, or that prints no line of a row's counterpart; a `fio-run` that left no receipt, a receipt of another workload file, one of another output, one of a regular file, one of a block device of another number and one that states a member twice, the second time as the run's, each read behind `fio-run` with no judge started; fio's file changed behind its digest, ahead of the judge; tools whose image was refused; and each of the run's four names that stands, alone in a directory of its own, a link that leads nowhere among them, which `fio-run` refuses with nothing removed and nothing else made. None of them states a fio left running or the limit.
#[test]
fn a_run_that_a_tool_ends_prints_its_record_and_no_line_with_exit_1() {
    let lacking: String = (RAW_LINES.lines())
        .filter(|line| !line.contains("raw-write-rate"))
        .map(|line| format!("{line}\n"))
        .collect();
    let unformed = RAW_LINES.replace("\"low\"", "\"least\"");
    let other = "6".repeat(64);
    let receipt_of = |stood: &str| {
        let receipt = StandIn::whole().receipt.expect("a receipt");
        assert!(receipt.contains(stood));
        Some(receipt.replace(stood, &other))
    };
    let foreign = receipt_of(&workload_sha256());
    let unread = receipt_of(&sha256_of(OUTPUT_RECORDED.as_bytes()));
    let regular = receipt_of("\"type\": \"block\"")
        .map(|receipt| receipt.replace(&other, "\"type\": \"regular\""));
    let renumbered = receipt_of(&format!("\"rdev\": {NODE}"))
        .map(|receipt| receipt.replace(&other, "\"rdev\": 66306"));
    // The member that names the output stands twice: first with another digest, then with the run's, which a reader that keeps the last member would take.
    let twice = StandIn::whole().receipt.map(|receipt| {
        receipt.replacen(
            "{\"form\": 1, ",
            &format!("{{\"form\": 1, \"output_sha256\": \"{other}\", "),
            1,
        )
    });
    let another_device =
        "the receipt names another device than the block node of the probed volume";
    let whole = StandIn::whole;
    let cases: [(StandIn<'_>, &str, usize); 10] = [
        (
            StandIn {
                receipt: regular,
                ..whole()
            },
            another_device,
            1,
        ),
        (
            StandIn {
                receipt: renumbered,
                ..whole()
            },
            another_device,
            1,
        ),
        (
            StandIn {
                receipt: twice,
                ..whole()
            },
            "the receipt behind fio-run: ",
            1,
        ),
        (
            StandIn {
                statuses: (1, 0),
                ..whole()
            },
            "measure-judge fio-run exited 1",
            1,
        ),
        (
            StandIn {
                statuses: (0, 3),
                ..whole()
            },
            "measure-judge fio exited 3",
            2,
        ),
        (
            StandIn {
                lines: &lacking,
                ..whole()
            },
            "measure-judge printed no line of raw-write-rate",
            2,
        ),
        (
            StandIn {
                lines: &unformed,
                ..whole()
            },
            "measure-judge printed \"MEASURE",
            2,
        ),
        (
            StandIn {
                receipt: None,
                ..whole()
            },
            "cell-raw-receipt.made-run-1.1: no such file behind fio-run",
            1,
        ),
        (
            StandIn {
                receipt: foreign,
                ..whole()
            },
            "the receipt names another workload file or another output than the run's",
            1,
        ),
        (
            StandIn {
                receipt: unread,
                ..whole()
            },
            "the receipt names another workload file or another output than the run's",
            1,
        ),
    ];
    let unprinted = |ended: &Ended, why: &str| {
        assert_eq!((ended.exit, ended.measures.len()), (1, 0), "{why}");
        let record = &ended.record;
        let cut = record["cut"].as_str().unwrap();
        assert!(cut.starts_with(why), "{why}: {cut}");
        let stated = ["exit", "measures", "limit", "fio_left"].map(|member| &record[member]);
        assert_eq!(
            stated,
            [&json!(1), &json!(0), &Value::Null, &Value::Null],
            "{why}"
        );
        let unproven = why == "measure-judge fio-run exited 1";
        assert_eq!(record["unstopped"].is_string(), unproven, "{why}");
        let raw = ["output_sha256", "receipt_sha256", "lines"].map(|member| &record["raw"][member]);
        let collected = why.starts_with("measure-judge printed no line of ");
        assert!(
            raw.iter().all(|member| member.is_null() != collected),
            "{why}: the digests and the lines stand where both runs and their checks held"
        );
        assert_eq!(record["raw"]["rates"], Value::Null, "{why}");
        let mut out = Vec::new();
        assert_eq!(printed(ended, &mut out), 1);
        let text = String::from_utf8(out).unwrap();
        assert_eq!(text, format!("\nRECORD {record}\n"), "{why}");
    };
    for (tool, why, runs) in cases {
        let state = Dir::new();
        let inputs = characterizing(state.path());
        unprinted(&ended(&inputs, &tool), why);
        assert_eq!(words(state.path()).len(), runs, "{why}");
        let mark = std::fs::read_to_string(state.path().join(MARK)).ok();
        let kept = (why == "measure-judge fio-run exited 1").then(|| BOOT.to_owned());
        assert_eq!(
            mark, kept,
            "{why}: the mark stays behind an exit of fio-run other than 0 alone"
        );
    }

    let state = Dir::new();
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let limit_us = clock_us().unwrap() + 600_000_000;
    let changed = "7".repeat(64);
    let ended_as = |tools: &Result<Tools, String>, digest: &str| {
        let run = raw(&inputs, tools, (&fio, digest), limit_us);
        run.marked(&stated(), &mut clock_us, &loaded)
            .expect("the mark")
    };
    let read = |name: &str| std::fs::read_to_string(state.path().join(name)).ok();
    unprinted(
        &ended_as(&Err("the tools binary: its seal".to_owned()), &fio_sha256()),
        "the tools binary: its seal",
    );
    assert_eq!(words(state.path()).len(), 0, "no tool started");
    assert_eq!(read(MARK), None, "the mark left: no tool started");
    unprinted(
        &ended_as(&tools(), &changed),
        "fio's program changed behind its digest",
    );
    assert_eq!(
        words(state.path()).len(),
        1,
        "no judge behind a changed fio"
    );
    assert_eq!(
        read("marked").as_deref(),
        Some(BOOT),
        "the mark stood when fio-run started"
    );
    assert_eq!(read(MARK), None, "the mark left: fio-run ended by itself");

    // This entry refuses a run if an existing entry, including a dangling symlink, occupies the job, output, receipt, or receipt `.part` path: by the cycle's variable, ahead of its mark and of every tool, with the entry left as it stood.
    let listed = |state: &Path| {
        let mut entries: Vec<_> = (std::fs::read_dir(state).unwrap())
            .map(|entry| {
                let at = entry.unwrap().path();
                let name = at.file_name().unwrap().to_str().unwrap().to_owned();
                let read = std::fs::read(&at).ok().map(|bytes| sha256_of(&bytes));
                (name, std::fs::read_link(&at).ok(), read)
            })
            .collect();
        entries.sort();
        entries
    };
    let named = |name: &str, behind: &str| format!("{name}.made-run-1.1{behind}");
    let standing = [
        (named(JOB, ""), false),
        (named(OUTPUT, ""), false),
        (named(RECEIPT, ""), false),
        (named(RECEIPT, ".part"), false),
        (named(OUTPUT, ""), true),
    ];
    for (name, link) in standing {
        let state = Dir::new();
        let inputs = characterizing(state.path());
        let fio = StandIn::whole().written(&inputs);
        let stood = state.path().join(&name);
        match link {
            true => std::os::unix::fs::symlink("nowhere", &stood).unwrap(),
            false => std::fs::write(&stood, "an earlier run's").unwrap(),
        }
        let before = listed(state.path());
        let limit_us = clock_us().unwrap() + 600_000_000;
        let (tools, digest) = (tools(), fio_sha256());
        let run = raw(&inputs, &tools, (&fio, &digest), limit_us);
        let refused = run
            .marked(&stated(), &mut clock_us, &loaded)
            .err()
            .unwrap_or_else(|| panic!("{name}: a run over a name that stands"));
        assert_eq!(
            refused,
            format!(
                "KESTRIKE_CELL_CYCLE: {name}: it stands in the state directory, and fio-run takes new names"
            ),
            "a link: {link}"
        );
        assert_eq!(words(state.path()).len(), 0, "{name}: no tool started");
        let mark = std::fs::symlink_metadata(state.path().join(MARK)).map(drop);
        assert!(
            mark.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound),
            "{name}: no mark was written"
        );
        match link {
            true => assert_eq!(
                std::fs::read_link(&stood).unwrap(),
                Path::new("nowhere"),
                "{name}"
            ),
            false => assert_eq!(
                std::fs::read(&stood).unwrap(),
                b"an earlier run's",
                "{name}"
            ),
        }
        let own = ["words", "handed", "marked", MARK];
        let mut after = listed(state.path());
        after.retain(|(entry, ..)| !own.contains(&entry.as_str()));
        assert_eq!(after, before, "{name} alone stood, a link: {link}");
    }
}

/// A run whose limit has passed starts no tool: it ends with exit 1, the limit's note and no word of a fio left running. A run whose two tools ended inside the limit and whose reading behind them lies past it prints no line either, and states the judge's lines with the limit's note.
#[test]
fn a_run_at_or_past_its_limit_prints_no_line_and_states_the_limit() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let (tools, digest) = (tools(), fio_sha256());
    let run = raw(&inputs, &tools, (&fio, &digest), clock_us().unwrap());
    let ended = run
        .marked(&stated(), &mut clock_us, &loaded)
        .expect("the mark");
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    assert_eq!(ended.record["cut"], "the limit passed ahead of fio-run");
    assert!(ended.record["limit"].is_string(), "{}", ended.record);
    assert_eq!(ended.record["fio_left"], Value::Null);
    assert_eq!(ended.record["unstopped"], Value::Null);
    assert_eq!(words(state.path()).len(), 0, "no tool started");
    assert!(!state.path().join(MARK).exists(), "the mark left");

    let collected = || Collected {
        lines: raw_lines(),
        output_sha256: "0".repeat(64),
        receipt_sha256: "1".repeat(64),
    };
    let inside = run.concluded(
        &stated(),
        Ok(collected()),
        (false, Some("0.40 0.50 0.60".to_owned())),
        Ok(None),
    );
    assert_eq!(
        (inside.exit, &inside.measures[..]),
        (0, &EIGHT.map(str::to_owned)[..])
    );
    assert_eq!(inside.record["limit"], Value::Null, "the control");
    assert_eq!(inside.record["load_end"], "0.40 0.50 0.60");
    assert!(inside.record["raw"]["rates"].is_object(), "the control");
    let late = run.concluded(&stated(), Ok(collected()), (true, None), Ok(None));
    assert_eq!((late.exit, late.measures.len()), (1, 0));
    assert_eq!(
        late.record["cut"],
        "the limit passed behind the judge's run"
    );
    assert_eq!(late.record["raw"]["lines"], json!(raw_lines()));
    assert_eq!(late.record["raw"]["rates"], Value::Null);
    assert_eq!(late.record["load_end"], Value::Null);
    assert!(late.record["limit"].is_string(), "{}", late.record);
    assert_eq!(late.record["fio_left"], Value::Null);
    // A mark that stays beside two tool runs that held prints no line: the lines stand only where the mark left.
    let note = "the end of fio-run is unproven: a note of a mark that stays";
    let kept = run.concluded(
        &stated(),
        Ok(collected()),
        (false, Some("0.40 0.50 0.60".to_owned())),
        Ok(Some(note.to_owned())),
    );
    assert_eq!((kept.exit, kept.measures.len()), (1, 0));
    assert_eq!(kept.record["cut"], json!(note));
    assert_eq!(kept.record["unstopped"], json!(note));
    assert_eq!(kept.record["raw"]["rates"], Value::Null);
    assert_eq!(kept.record["raw"]["lines"], json!(raw_lines()));
    assert_eq!(kept.record["limit"], Value::Null);
}

/// The read-write open succeeds before a reader connects. If the returned file holds the last write end, dropping it on return or unwind gives blocked readers EOF.
fn held_fifo(at: &Path) -> std::fs::File {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(at.as_os_str().as_bytes()).expect("a path with no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "premise: a FIFO at {}", at.display());
    let both = std::fs::OpenOptions::new().read(true).write(true).open(at);
    both.expect("premise: the FIFO's two ends")
}

/// Descriptor 3 supplies a writer so descriptor 4 can open `at` regardless of whether the case holds a writer. After the shell closes descriptor 3, a read from an empty FIFO on descriptor 4 blocks while a writer remains and returns EOF when the last writer closes. If an open fails, the shell exits with status 1.
fn reading(at: &Path) -> String {
    let at = quoted(at);
    format!("exec 3<> {at} 4< {at} 3>&- || exit 1")
}

/// If the FIFO `at` is empty, `read` blocks while a writer remains. The shell exits with status 1 when `read` finishes, whether it reads a line or reaches EOF.
fn stalled_on(at: &Path) -> String {
    format!("{}; read -r word <&4; exit 1;", reading(at))
}

/// The fixture holds the empty FIFO's writer open so the stand-in stays blocked in `arm` until the runner stops it at the limit. The clock reads the real time until the stand-in has recorded `starts` runs in `words`, and a time past every limit from then on.
fn ended_stalled(inputs: &Inputs, (arm, starts): (&str, usize)) -> Ended {
    let fio = StandIn::whole().written(inputs);
    let gates = Dir::new();
    let stall = gates.path().join("stall");
    let _stalled = held_fifo(&stall);
    let script = std::fs::read_to_string(&inputs.top).unwrap();
    let stalled = script.replacen(arm, &format!("{arm} {}", stalled_on(&stall)), 1);
    assert_ne!(stalled, script, "{arm}");
    std::fs::write(&inputs.top, stalled).unwrap();
    let (tools, digest) = (tools(), fio_sha256());
    let limit_us = clock_us().unwrap() + 600_000_000;
    // A record of the stand-in's words that stands and cannot be read ends the run by the clock, so that the runner takes its own stop of the tool, and fails the case behind the run.
    let unread = std::cell::RefCell::new(None);
    let mut clock = || match lines_of(&inputs.state.join("words")) {
        Ok(lines) if lines.len() < starts => clock_us(),
        Ok(_) => Some(u64::MAX),
        Err(error) => {
            unread.replace(Some(error));
            Some(u64::MAX)
        }
    };
    let ended = raw(inputs, &tools, (&fio, &digest), limit_us)
        .marked(&stated(), &mut clock, &loaded)
        .expect("the mark");
    if let Some(unread) = unread.take() {
        panic!("{unread}");
    }
    ended
}

/// Where the runner ends its capture of `fio-run` in an error, here at a limit that passes while the tool still runs, the run ends with exit 1, the run's mark stays in the state directory with the boot's id, and `RECORD` states both, each in its own member: `fio_left` the writer alone, that `fio-run` and every fio it started can still write the volume if `fio-run` started, and `unstopped` the mark, that it stands, what is refused under it among the commands given this state directory, what reads no mark, and what lifts it. The runner's error in the judge's run states no fio left running and leaves no mark, since the runner read the exit of `fio-run` as 0 ahead of it.
#[test]
fn a_runner_s_error_in_fio_run_states_that_fio_may_be_left_running() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let ended = ended_stalled(&inputs, ("  fio-run)", 1));
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    let record = &ended.record;
    let cut = record["cut"].as_str().unwrap();
    assert_eq!(
        cut, "cell-raw: unfinished at the limit",
        "the runner stopped a tool that still ran"
    );
    assert_eq!(record["fio_left"], json!(LEFT));
    assert!(!LEFT.contains("stands"), "the writer's note states no mark");
    assert_eq!(record["unstopped"], json!(own_note()));
    assert!(record["limit"].is_string(), "{record}");
    assert_eq!(words(state.path()).len(), 1, "no judge behind it");
    let kept = std::fs::read_to_string(state.path().join(MARK)).unwrap();
    assert_eq!(kept, BOOT, "the mark stays with the boot's id");

    let state = Dir::new();
    let inputs = characterizing(state.path());
    let ended = ended_stalled(&inputs, ("  fio)", 2));
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    let record = &ended.record;
    let cut = record["cut"].as_str().unwrap();
    assert_eq!(
        cut, "cell-measures: unfinished at the limit",
        "the runner stopped a judge that still ran"
    );
    assert_eq!(record["fio_left"], Value::Null, "fio-run ended by itself");
    assert_eq!(record["unstopped"], Value::Null, "fio-run ended by itself");
    assert!(record["limit"].is_string(), "{record}");
    assert_eq!(words(state.path()).len(), 2);
    assert!(!state.path().join(MARK).exists(), "the mark left");
}

/// Brings a state directory that a case or its stand-in parked back to its name when dropped, on a return and on an unwind: the directory that was made at the name is removed where it is empty, and the parked one is moved back with no replacement. Where nothing stands parked, or the directory at the name holds an entry, both stay where they are, each inside a directory of the case's own, which removes them.
struct Unparked<'p> {
    state: &'p Path,
    parked: &'p Path,
}

impl Drop for Unparked<'_> {
    fn drop(&mut self) {
        if self.parked.is_dir() {
            let _ = std::fs::remove_dir(self.state)
                .and_then(|()| state::aside(self.parked, self.state));
        }
    }
}

/// A run holds its two tools and its reads to the directory its owner lock holds. Under the lock a whole run prints its eight lines. With the state directory parked and another directory at its name ahead of the run, the run starts no tool, ends with exit 1 and the cell's words for a name that leads elsewhere, and leaves the directory at the name empty. The name is read again behind each tool: a tool that parks the directory and makes another at its name ends the run with those words, behind `fio-run` with no judge started. The stand-in's script stands outside the state directory, so a tool started behind a swap would run and add its words at the name, and the directory is parked inside a directory of the case's own, under a name no other case can hold.
#[test]
fn a_run_under_its_owner_lock_refuses_a_state_name_that_leads_elsewhere() {
    let elsewhere = "the state directory's path names another directory than the locked one";
    let (state, aside) = (Dir::new(), Dir::new());
    let inputs = Inputs {
        top: aside.path().join("top"),
        ..characterizing(state.path())
    };
    let fio = StandIn::whole().written(&inputs);
    let (tools, digest) = (tools(), fio_sha256());
    let lock = OwnerLock::acquire(state.path()).expect("the owner lock");
    let locked = || Raw {
        sealing: Some(&lock),
        ..raw(
            &inputs,
            &tools,
            (&fio, &digest),
            clock_us().unwrap() + 600_000_000,
        )
    };
    let ended = locked()
        .marked(&stated(), &mut clock_us, &loaded)
        .expect("the mark");
    assert_eq!(
        (ended.exit, &ended.measures[..]),
        (0, &EIGHT.map(str::to_owned)[..])
    );
    assert_eq!(words(state.path()).len(), 2);
    let read = |at: &Path| std::fs::read_to_string(at).ok();
    let boot = Some(BOOT.to_owned());
    let mark = state.path().join(MARK);
    assert_eq!(
        read(&state.path().join("marked")),
        boot,
        "the mark stood with the boot's id when fio-run started"
    );
    assert_eq!(read(&mark), None, "the mark left at the proven end");

    std::fs::write(&mark, BOOT).unwrap();
    let refused = locked().marked(&stated(), &mut clock_us, &loaded).err();
    assert_eq!(
        refused.as_deref(),
        Some(
            "KESTRIKE_CELL_DEVICE: a driver's stop was unproven in this boot: reboot the host before the next bind"
        )
    );
    assert_eq!(words(state.path()).len(), 2, "no tool started under it");
    assert_eq!(read(&mark), boot, "the mark stands as it stood");
    std::fs::remove_file(&mark).unwrap();
    // The first run's three files are taken away, as a second run of one run and cycle needs them: a name that stands refuses the run ahead of its mark.
    for name in [JOB, OUTPUT, RECEIPT] {
        let stood = state.path().join(format!("{name}.made-run-1.1"));
        std::fs::remove_file(stood).unwrap();
    }

    let parked = aside.path().join("parked");
    let unparked = Unparked {
        state: state.path(),
        parked: &parked,
    };
    state::aside(state.path(), &parked).unwrap();
    std::fs::create_dir(state.path()).unwrap();
    let mut seen = Vec::new();
    let mut clock = || {
        let empty = std::fs::read_dir(state.path()).unwrap().next().is_none();
        seen.push((read(&parked.join(MARK)), empty));
        clock_us()
    };
    let ended = locked()
        .marked(&stated(), &mut clock, &loaded)
        .expect("the mark");
    let empty = std::fs::read_dir(state.path()).unwrap().next().is_none();
    let started = words(&parked).len();
    let left = read(&parked.join(MARK));
    drop(unparked);
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    assert_eq!(ended.record["cut"], elsewhere);
    assert_eq!(
        seen.first(),
        Some(&(boot.clone(), true)),
        "at the run's first reading of the clock the mark stood in the locked directory and nothing at the name"
    );
    assert!(empty, "nothing was written at the name");
    assert_eq!(left, None, "the mark left the locked directory");
    assert_eq!(started, 2, "no tool started behind the swap");
    assert_eq!(words(state.path()).len(), 2, "the directory is back");
    drop(lock);

    for (arm, starts) in [("    exit 0;;", 1), (" exit 0;;\n  *)", 2)] {
        let (state, aside) = (Dir::new(), Dir::new());
        let inputs = Inputs {
            top: aside.path().join("top"),
            ..characterizing(state.path())
        };
        let fio = StandIn::whole().written(&inputs);
        let parked = aside.path().join("parked");
        let (here, there) = (quoted(state.path()), quoted(&parked));
        let script = std::fs::read_to_string(&inputs.top).unwrap();
        let swap = format!(" {{ mv -T {here} {there} && mkdir {here}; }} || exit 9;{arm}");
        let swapping = script.replacen(arm, &swap, 1);
        assert_ne!(swapping, script, "{arm}");
        std::fs::write(&inputs.top, swapping).unwrap();
        let lock = OwnerLock::acquire(state.path()).expect("the owner lock");
        let run = Raw {
            sealing: Some(&lock),
            ..raw(
                &inputs,
                &tools,
                (&fio, &digest),
                clock_us().unwrap() + 600_000_000,
            )
        };
        let unparked = Unparked {
            state: state.path(),
            parked: &parked,
        };
        let ended = run
            .marked(&stated(), &mut clock_us, &loaded)
            .expect("the mark");
        let empty = std::fs::read_dir(state.path()).unwrap().next().is_none();
        let started = words(&parked).len();
        let (marked, left) = (read(&parked.join("marked")), read(&parked.join(MARK)));
        drop(unparked);
        assert_eq!((ended.exit, ended.measures.len()), (1, 0), "{starts}");
        assert_eq!(ended.record["cut"], elsewhere, "{starts}");
        assert_eq!(ended.record["raw"]["lines"], Value::Null, "{starts}");
        assert!(empty, "{starts}: no tool started behind the swap");
        assert_eq!(
            marked, boot,
            "{starts}: the mark stood in the locked directory when fio-run started"
        );
        assert_eq!(left, None, "{starts}: the mark left the locked directory");
        assert_eq!(started, starts, "the tools started ahead of the swap");
        assert_eq!(words(state.path()).len(), starts, "the directory is back");
    }
}

/// The runner immediately unlinks its staging file, so the test uses directory modification times to locate the stage for each tool. The test resets both times at the swap and keeps stand-in writes outside both directories. By the final clock reading, only the locked directory's modification time has changed.
fn staged_behind_a_swap(tool: &str, starts: usize) {
    use std::cell::{Cell, RefCell};
    let elsewhere = "the state directory's path names another directory than the locked one";
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let modified = |dir: &std::fs::File| dir.metadata().unwrap().modified().unwrap();
    let (state, outside, other, park) = (Dir::new(), Dir::new(), Dir::new(), Dir::new());
    let inputs = Inputs {
        top: outside.path().join("top"),
        ..characterizing(state.path())
    };
    let apart = Inputs {
        state: outside.path().to_owned(),
        ..inputs.clone()
    };
    let fio = StandIn::whole().written(&apart);
    if starts == 1 {
        let script = std::fs::read_to_string(&inputs.top).unwrap();
        let idle = script.replacen("  fio-run)\n", "  fio-run)\n    exit 0\n", 1);
        assert_ne!(idle, script, "{tool}");
        std::fs::write(&inputs.top, idle).unwrap();
    }
    let (tools, digest) = (tools(), fio_sha256());
    let lock = OwnerLock::acquire(state.path()).expect("the owner lock");
    let moved = park.path().join("held");
    let pair = Restored::of(state.path(), other.path(), &moved);
    let locked = std::fs::File::open(state.path()).unwrap();
    let named = std::fs::File::open(other.path()).unwrap();
    let before = RefCell::new(None);
    let swap = || {
        before.replace(Some(entries(state.path())));
        pair.swap();
        locked.set_modified(old).unwrap();
        named.set_modified(old).unwrap();
    };
    let (readings, first, last) = (Cell::new(0u32), RefCell::new(None), RefCell::new(None));
    let mut clock = || {
        readings.set(readings.get() + 1);
        if starts == 1 && readings.get() == 1 {
            swap();
        } else if before.borrow().is_some() {
            let at_name = std::fs::read_dir(state.path()).unwrap().count();
            let read = (
                (modified(&locked), modified(&named)),
                entries(&moved),
                at_name,
            );
            first.borrow_mut().get_or_insert_with(|| read.0);
            last.replace(Some(read));
        }
        clock_us()
    };
    let node = || {
        if starts == 2 {
            swap();
        }
        same_node()
    };
    let run = Raw {
        sealing: Some(&lock),
        node: &node,
        ..raw(
            &inputs,
            &tools,
            (&fio, &digest),
            clock_us().unwrap() + 600_000_000,
        )
    };
    let ended = run
        .marked(&stated(), &mut clock, &loaded)
        .expect("the mark");
    let swapped = moved.is_dir();
    let made = std::fs::read_dir(state.path()).unwrap().count();
    drop(pair);
    assert!(swapped, "{tool}: premise: the directories were swapped");
    assert_eq!(
        first.take(),
        Some((old, old)),
        "{tool}: premise: both times stood as set ahead of the stage"
    );
    let ((staged, kept), after, at_name) = last.take().expect("a reading behind the swap");
    assert_eq!(kept, old, "{tool}: no entry made or removed at the name");
    assert_eq!(
        (at_name, made),
        (0, 0),
        "{tool}: no entry in the directory at the name"
    );
    assert!(
        staged > old,
        "{tool}: the stage file was made in the locked directory"
    );
    assert_eq!(Some(after), before.take(), "{tool}: and removed there");
    assert_eq!((ended.exit, ended.measures.len()), (1, 0), "{tool}");
    assert_eq!(ended.record["cut"], elsewhere, "{tool}");
    let started = words(outside.path()).len();
    assert_eq!(started, starts, "{tool}: the tool ran behind the swap");
}

/// The test swaps directories during the run's first clock reading, after the driver compares the named state directory with the locked directory and before `fio-run` starts.
#[test]
fn fio_run_stages_its_output_in_the_locked_directory_under_a_state_name_that_leads_elsewhere() {
    staged_behind_a_swap("fio-run", 1);
}

/// The test swaps directories inside the check of the node behind `fio-run`, after the driver compares the named state directory with the locked directory behind that tool and before the judge starts.
#[test]
fn the_judge_stages_its_output_in_the_locked_directory_under_a_state_name_that_leads_elsewhere() {
    staged_behind_a_swap("the judge", 2);
}

/// The driver makes exactly two runner calls, both with the inputs returned by `sealing_inputs`.
#[test]
fn the_driver_hands_both_runner_calls_the_inputs_of_the_held_state() {
    let source = include_str!("characterize.rs");
    let once = [
        "let staged = sealing_inputs(inputs, self.sealing);",
        "let ran = tool((&staged, tools), &words, (RUN, MEASURES_BYTES), run);",
        "let judged = tool((&staged, tools), &words, (MEASURES, MEASURES_BYTES), judge);",
    ];
    for text in once {
        assert_eq!(source.matches(text).count(), 1, "{text}");
    }
    assert_eq!(source.matches(" tool((").count(), 2, "the runner's calls");
}

/// fio's file is read under its reader's clock, and its digest is of the bytes its reads return up to the file's end, at most the length the file had at its opening, with one byte more read as a probe of growth that enters no digest: a reader that refuses the first block gives the read as late, where the same file gives its digest to a reader that does not; a file that grows under the read, here by one byte inside the reader's first call, gives it as longer; and a file above the bound of fio's program gives nothing, from its length alone.
#[test]
fn fio_s_file_is_read_under_its_reader_s_clock() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let whole = Some(Hashed::Whole(fio_sha256()));
    assert_eq!(executable_sha256(&fio, &mut || true), whole);
    assert_eq!(executable_sha256(&fio, &mut || false), Some(Hashed::Late));
    let mut grown = false;
    let mut growing = || {
        if !grown {
            let mut file = std::fs::OpenOptions::new().append(true).open(&fio).unwrap();
            std::io::Write::write_all(&mut file, b"#").unwrap();
            grown = true;
        }
        true
    };
    assert_eq!(executable_sha256(&fio, &mut growing), Some(Hashed::Longer));
    let long = std::fs::OpenOptions::new().write(true).open(&fio).unwrap();
    long.set_len(FIO_BYTES).unwrap();
    assert!(
        executable_sha256(&fio, &mut || false).is_some(),
        "the bound"
    );
    long.set_len(FIO_BYTES + 1).unwrap();
    assert_eq!(
        executable_sha256(&fio, &mut || true),
        None,
        "past the bound"
    );
}

/// A standard output that refuses a line ends the print with exit 1, whatever the run's own exit.
#[test]
fn a_refused_write_of_a_line_ends_the_print_with_exit_1() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let ended = ended(&inputs, &StandIn::whole());
    assert_eq!(printed(&ended, &mut Vec::new()), 0, "the control");
    assert_eq!(printed(&ended, &mut Refusing), 1);
}

/// The class `characterization` is this case's and no other class is: each class of the cell is taken by exactly one of the module's two cases that read it, the raw volume's by this one and the cache's three by the case `measure`.
#[test]
fn the_class_characterization_is_this_case_s_alone_and_the_measure_case_takes_the_others() {
    for class in CLASSES {
        let raw = class_admitted(class).is_ok();
        let cache = super::measure::class_admitted(class).is_ok();
        assert_eq!(raw, class == "characterization", "{class}");
        assert_ne!(raw, cache, "{class}: one case takes it");
    }
    let refused = class_admitted("baseline").unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_CLASS: "), "{refused}");
}

/// A limit at or below the seconds of the raw run's five timed sections is refused by the limit's variable, and the smallest limit above them is taken: at the kind's durations, three steady spans of 300 s and two saturation spans of 60 s make 1,020 s, so 1,020 is refused and 1,021 is taken. The comparison is of 128 bits: a sum past the greatest limit refuses every limit, and the greatest limit is refused where the sum equals it.
#[test]
fn a_limit_at_or_below_the_seconds_of_the_timed_jobs_is_refused_by_its_variable() {
    let not_above = "KESTRIKE_CELL_LIMIT_S: not above the 1020 seconds of the raw run's timed jobs";
    assert_eq!(limit_admitted(1021, (300, 60)), Ok(()), "one above");
    assert_eq!(limit_admitted(604_800, (300, 60)), Ok(()));
    for (limit_s, row) in [(1020, "equal"), (1019, "one below"), (0, "none")] {
        let refused = limit_admitted(limit_s, (300, 60));
        assert_eq!(refused, Err(not_above.to_owned()), "{row}");
    }
    assert!(limit_admitted(u64::MAX - 1, (u64::MAX, u64::MAX)).is_err());
    assert!(
        limit_admitted(u64::MAX, (u64::MAX, u64::MAX)).is_err(),
        "the greatest limit lies below five times the greatest span"
    );
    assert_eq!(
        u64::MAX % 3,
        0,
        "premise: three spans can sum to the greatest limit"
    );
    assert!(
        limit_admitted(u64::MAX, (u64::MAX / 3, 0)).is_err(),
        "the greatest limit equals the sum"
    );
    assert_eq!(limit_admitted(u64::MAX, (u64::MAX / 3 - 1, 1)), Ok(()));
}

/// A refused value is shown with its control characters escaped and every printable one as it is, an apostrophe and a backslash among them, whole up to 200 bytes and above that cut to them at a character's start with the two lengths behind the cut, and a value outside UTF-8 is refused with its bytes replaced. The cut and both lengths are of the value's UTF-8 text ahead of the escapes; for a value outside UTF-8 that is the text with its bytes already replaced. The start commit's cell holds none of these words, so its form states them itself, and the case holds each form over its own cell.
#[test]
fn a_refused_value_is_shown_escaped_and_cut_by_the_cell_s_form() {
    use std::os::unix::ffi::OsStringExt;
    let shown = |value: &str| refused("FIO", value, "a rule");
    let escaped = "KESTRIKE_CELL_FIO: /a\\n\\u{1b}b: a rule";
    assert_eq!(shown("/a\n\u{1b}b"), escaped);
    let whole = "é".repeat(100);
    assert_eq!(shown(&whole), format!("KESTRIKE_CELL_FIO: {whole}: a rule"));
    let kept = format!("/{}", "é".repeat(99));
    let cut = format!("KESTRIKE_CELL_FIO: {kept} (the first 199 of 301 bytes): a rule");
    assert_eq!(shown(&format!("/{}", "é".repeat(150))), cut);
    let kept = format!("\\n\\u{{85}}'\\{}", "a".repeat(195));
    let both = format!("KESTRIKE_CELL_FIO: {kept} (the first 200 of 205 bytes): a rule");
    assert_eq!(shown(&format!("\n\u{85}'\\{}", "a".repeat(200))), both);
    let bytes = |_: &str| Some(OsString::from_vec(b"/\xff".to_vec()));
    let unread = "KESTRIKE_CELL_FIO: /\u{fffd}: a value in UTF-8";
    assert_eq!(path_of(&bytes, "FIO"), Err(unread.to_owned()));
    let kept = format!("/{}", "\u{fffd}".repeat(66));
    for (count, total) in [(100, 301), (200, 601)] {
        let value = [b"/".as_slice(), &vec![0xff; count]].concat();
        let bytes = |_: &str| Some(OsString::from_vec(value.clone()));
        let cut = format!("{kept} (the first 199 of {total} bytes)");
        let unread = format!("KESTRIKE_CELL_FIO: {cut}: a value in UTF-8");
        assert_eq!(path_of(&bytes, "FIO"), Err(unread), "{count}");
    }
}

/// `fio_of` returns the path from `KESTRIKE_CELL_FIO` and the file's SHA-256 digest. It reports `KESTRIKE_CELL_FIO` if the variable is unset; the path is relative, contains `=`, or names a state-directory entry the cell run writes, the measure case's capture samples, or their staging entry; or the target is missing, is a directory, or lacks an execute bit. Checking `=` before any tool starts enforces `fio-run`'s program-path restriction.
#[test]
fn fio_s_variable_names_a_regular_executable_file_outside_the_cell_s_names() {
    let (state, held) = (Dir::new(), Dir::new());
    let executable = |path: &Path, mode: u32| {
        std::fs::write(path, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let fio = held.path().join("fio");
    executable(&fio, 0o755);
    let plain = held.path().join("plain");
    executable(&plain, 0o644);
    let record = state.path().join("cell-record");
    executable(&record, 0o755);
    let limit_us = clock_us().unwrap() + 600_000_000;
    let read = |value: Option<OsString>| {
        fio_of(
            &|name| {
                (name == "KESTRIKE_CELL_FIO")
                    .then(|| value.clone())
                    .flatten()
            },
            state.path(),
            (&mut clock_us, limit_us),
        )
    };
    let given = |path: &Path| read(Some(path.as_os_str().to_owned()));
    assert_eq!(given(&fio), Ok((fio.clone(), sha256_of(b"#!/bin/sh\n"))));
    let refused =
        |path: &Path, rule: &str| Err(format!("KESTRIKE_CELL_FIO: {}: {rule}", path.display()));
    let kept = "a path at or below no name the cell's run writes in the state directory";
    let captured = "a path at or below no name of the measure case's capture samples or receipt in the state directory";
    let whole =
        "a regular file with an execute bit of at most 268435456 bytes that the command reads";
    let unset = Err("KESTRIKE_CELL_FIO is not set".to_owned());
    assert_eq!(read(None), unset, "unset");
    let relative = Err("KESTRIKE_CELL_FIO: fio: an absolute path".to_owned());
    assert_eq!(read(Some("fio".into())), relative, "relative");
    let assigned = held.path().join("fio=3.32");
    executable(&assigned, 0o755);
    let plainly = "a path with no =, which /usr/bin/env reads as an assignment";
    assert_eq!(
        given(&assigned),
        refused(&assigned, plainly),
        "a path that holds '='"
    );
    assert_eq!(
        given(&record),
        refused(&record, kept),
        "a name of the cell's run"
    );
    for name in [CAPTURE_SAMPLES.to_owned(), format!("{CAPTURE_SAMPLES}.tmp")] {
        let samples = state.path().join(&name);
        executable(&samples, 0o755);
        assert_eq!(
            given(&samples),
            refused(&samples, captured),
            "{name}: the capture samples"
        );
    }
    assert_eq!(
        given(held.path()),
        refused(held.path(), whole),
        "a directory"
    );
    assert_eq!(given(&plain), refused(&plain, whole), "no execute bit");
    let absent = held.path().join("absent");
    assert_eq!(given(&absent), refused(&absent, whole), "absent");
    let named = |_: &str| Some(OsString::from(fio.clone()));
    let nowhere = state.path().join("absent");
    let gone = fio_of(&named, &nowhere, (&mut clock_us, limit_us));
    let unresolved = format!(
        "KESTRIKE_CELL_STATE: {}: a path that resolves: the read gave NotFound",
        nowhere.display()
    );
    assert_eq!(gone, Err(unresolved));
    let late = fio_of(&named, state.path(), (&mut || Some(limit_us), limit_us));
    assert_eq!(
        late,
        Err("KESTRIKE_CELL_LIMIT_S: the limit passed in the read of fio's program".to_owned()),
        "the first read stands under the command's limit"
    );
    // The file's bytes arrive at the first read and its end at the second; `fio_of` asks the clock before each.
    let whole = Ok((fio.clone(), sha256_of(b"#!/bin/sh\n")));
    for (within, read) in [(1, &late), (2, &whole)] {
        let mut asked = 0;
        let mut clock = || {
            asked += 1;
            Some(if asked > within { limit_us } else { 0 })
        };
        let ended = fio_of(&named, state.path(), (&mut clock, limit_us));
        assert_eq!(&ended, read, "inside the limit at {within} askings");
        assert_eq!(asked, 2, "one asking ahead of each read");
    }
}

/// `fio_of` rejects the procfs route to an otherwise accepted executable before reading the state directory, including when a symlink introduces that route. `through_procfs` matches devices along the resolved path against the device numbers from `proc` mountinfo entries.
#[test]
fn fio_s_program_through_procfs_is_refused_by_its_variable_ahead_of_the_state_directory() {
    use std::os::unix::fs::MetadataExt;
    let (state, held) = (Dir::new(), Dir::new());
    let fio = held.path().join("fio");
    std::fs::write(&fio, b"#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&fio, std::fs::Permissions::from_mode(0o755)).unwrap();
    let listed = procfs_devices(&std::fs::read("/proc/self/mountinfo").expect("the mount list"));
    let proc = std::fs::metadata("/proc").expect("the procfs").dev();
    assert!(
        listed.contains(&proc),
        "the premise: the mount list names the procfs at /proc"
    );
    let through = PathBuf::from(format!("/proc/self/root{}", fio.display()));
    assert_eq!(
        std::fs::read(&through).ok().as_deref(),
        Some(&b"#!/bin/sh\n"[..]),
        "the premise: the path through procfs names the stand-in's file"
    );
    let link = held.path().join("link");
    std::os::unix::fs::symlink(&through, &link).unwrap();
    let limit_us = clock_us().unwrap() + 600_000_000;
    let read = |path: &Path, state: &Path| {
        let named = |_: &str| Some(path.as_os_str().to_owned());
        fio_of(&named, state, (&mut clock_us, limit_us))
    };
    let taken = Ok((fio.clone(), sha256_of(b"#!/bin/sh\n")));
    assert_eq!(read(&fio, state.path()), taken, "the plain path");
    // The absent state path yields `KESTRIKE_CELL_STATE` at its first read, so `KESTRIKE_CELL_FIO` shows a refusal made before that read.
    let absent = held.path().join("absent");
    let unread = Err(format!(
        "KESTRIKE_CELL_STATE: {}: a path that resolves: the read gave NotFound",
        absent.display()
    ));
    assert_eq!(read(&fio, &absent), unread, "the plain path");
    for path in [&through, &link] {
        let refused = Err(format!(
            "KESTRIKE_CELL_FIO: {}: a path that leads through no procfs mount",
            path.display()
        ));
        assert_eq!(read(path, &absent), refused, "{}", path.display());
        assert!(through_procfs(path, &listed), "{}", path.display());
    }
    assert!(!through_procfs(&fio, &listed), "the plain path");
    let own = std::fs::metadata(held.path()).unwrap().dev();
    assert!(through_procfs(&fio, &[own]), "a level on a listed device");
    let rows = b"22 28 0:21 / /proc rw,nosuid,relatime shared:13 - proc proc rw\n\
        28 1 259:2 / / rw,relatime shared:1 - ext4 /dev/root rw\n\
        640 28 0:58 / /srv/jail/proc rw,relatime - proc none rw\n";
    let mounted = [libc::makedev(0, 21), libc::makedev(0, 58)];
    assert_eq!(procfs_devices(rows), mounted);
}

/// `admission` calls `fio_named` before creating the state directory. `fio_named` passes the process mount-list read result to `fio_listed`. `fio_listed` refuses `KESTRIKE_CELL_FIO` on a read error. A list whose one `proc` row names a device off the path passes the mount check, and so does an empty list.
#[test]
fn a_mount_list_that_cannot_be_read_refuses_fio_s_variable_ahead_of_the_state_directory() {
    use std::io::ErrorKind::{NotFound, PermissionDenied};
    let held = Dir::new();
    let fio = held.path().join("fio");
    std::fs::write(&fio, b"#!/bin/sh\n").unwrap();
    let named = |_: &str| Some(fio.as_os_str().to_owned());
    let rows = b"28 1 259:2 / / rw,relatime shared:1 - ext4 /dev/root rw\n\
        640 28 4000:999999 / /srv/jail/proc rw,relatime - proc none rw\n";
    assert_eq!(procfs_devices(rows), [libc::makedev(4000, 999_999)]);
    let taken = Ok(fio.clone());
    assert_eq!(fio_listed(&named, Ok(rows.to_vec())), taken, "no row");
    assert_eq!(fio_listed(&named, Ok(Vec::new())), taken, "an empty list");
    assert_eq!(fio_named(&named), taken, "the process's own list");
    for kind in [PermissionDenied, NotFound] {
        let refused = Err(format!(
            "KESTRIKE_CELL_FIO: {}: a path held against the process's mount list /proc/self/mountinfo: the read gave {kind:?}",
            fio.display()
        ));
        assert_eq!(fio_listed(&named, Err(kind.into())), refused, "{kind:?}");
    }
    let source = include_str!("characterize.rs");
    let read = "fio_listed(var, regular(list))";
    assert_eq!(source.matches(read).count(), 1, "the read handed over");
    let named_at = "fio_named_by(var, Path::new(MOUNTS))";
    assert_eq!(source.matches(named_at).count(), 1, "the list's own name");
    assert_eq!(source.matches("std::fs::read(MOUNTS)").count(), 0);
    let (_, admission) = source.split_once("\nfn admission(").expect("the admission");
    let asked = admission.find("fio_named(var)?;").expect("the first read");
    let created = admission.find("settled(&inputs.state, 0)?;");
    assert!(asked < created.expect("the state directory's creation"));
}

/// The mount list is read through the cell's bounded reader of regular files, at 1 MiB, the bound `fio-run` holds its own reads of the list to: `fio-run` refuses a longer list behind the run's mark, so the preflight refuses it ahead of the state directory. A list of exactly the bound is taken and one of a byte more refuses fio's variable; both state their length at the open, so the longer one is refused by that length with no byte read.
#[test]
fn a_mount_list_at_the_runner_s_bound_is_taken_and_one_byte_above_it_refuses_fio_s_variable() {
    const BOUND: usize = 1 << 20;
    let held = Dir::new();
    let fio = held.path().join("fio");
    std::fs::write(&fio, b"#!/bin/sh\n").unwrap();
    let named = |_: &str| Some(fio.as_os_str().to_owned());
    let taken = Ok(fio.clone());
    let refused = Err(format!(
        "KESTRIKE_CELL_FIO: {}: a path held against the process's mount list /proc/self/mountinfo: the read gave InvalidData",
        fio.display()
    ));
    let list = held.path().join("mountinfo");
    let row = b"28 1 259:2 / / rw,relatime shared:1 - ext4 /dev/root rw\n";
    let mut rows = row.repeat(BOUND / row.len() + 1);
    rows.truncate(BOUND - 1);
    rows.push(b'\n');

    std::fs::write(&list, &rows).unwrap();
    assert_eq!(std::fs::metadata(&list).unwrap().len(), BOUND as u64);
    assert_eq!(fio_named_by(&named, &list), taken, "a list at the bound");
    rows.push(b'\n');
    std::fs::write(&list, &rows).unwrap();
    assert_eq!(fio_named_by(&named, &list), refused, "one byte above it");
    std::fs::write(&list, row).unwrap();
    assert_eq!(fio_named_by(&named, &list), taken, "a short list");
}

/// An entry of another type than a regular file at the mount list's name refuses fio's variable, with no wait: a character device, which a plain read would take as an empty list; a link to a list the reader takes, which a plain read would follow; a FIFO with no writer, which a plain read would wait on; a directory; and a name with no entry.
#[test]
fn a_mount_list_that_is_no_regular_file_refuses_fio_s_variable_with_no_wait() {
    let held = Dir::new();
    let fio = held.path().join("fio");
    std::fs::write(&fio, b"#!/bin/sh\n").unwrap();
    let named = |_: &str| Some(fio.as_os_str().to_owned());
    let taken = Ok(fio.clone());
    let refused = |kind: &str| {
        Err(format!(
            "KESTRIKE_CELL_FIO: {}: a path held against the process's mount list /proc/self/mountinfo: the read gave {kind}",
            fio.display()
        ))
    };
    let list = held.path().join("mountinfo");
    let row = b"28 1 259:2 / / rw,relatime shared:1 - ext4 /dev/root rw\n";
    std::fs::write(&list, row).unwrap();
    assert_eq!(fio_named_by(&named, &list), taken, "a regular file");

    let null = Path::new("/dev/null");
    assert_eq!(std::fs::read(null).ok(), Some(Vec::new()), "the premise");
    assert_eq!(
        fio_named_by(&named, null),
        refused("InvalidData"),
        "a character device"
    );
    let link = held.path().join("link");
    std::os::unix::fs::symlink(&list, &link).unwrap();
    assert_eq!(
        fio_named_by(&named, &link),
        refused("FilesystemLoop"),
        "a link to a list"
    );
    let fifo = held.path().join("fifo");
    let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `mkfifo` reads the NUL-terminated path `name` and keeps no pointer.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0, "the FIFO");
    assert_eq!(
        fio_named_by(&named, &fifo),
        refused("InvalidData"),
        "a FIFO with no writer"
    );
    assert_eq!(
        fio_named_by(&named, held.path()),
        refused("InvalidData"),
        "a directory"
    );
    let absent = held.path().join("absent");
    assert_eq!(
        fio_named_by(&named, &absent),
        refused("NotFound"),
        "no entry"
    );
}

/// `Workload::parse` admits `0`, `0.0`, and `0.000000000` for `rates.miss_share`; `misses_admitted` rejects all three but accepts `0.000000001`.
#[test]
fn a_workload_with_a_miss_share_of_0_is_refused_by_the_workload_s_variable() {
    let shared = |share: &str| {
        let written = format!("\"miss_share\": {share},");
        let file = WORKLOAD_GOLDEN.replace("\"miss_share\": 0.25,", &written);
        assert!(file.contains(&written), "{share}");
        Workload::parse(file.as_bytes()).expect("a file the cell's reader admits");
        misses_admitted(file.as_bytes())
    };
    for share in ["0.25", "0.000000001", "0.10", "0.5"] {
        assert_eq!(shared(share), Ok(()), "{share}");
    }
    for share in ["0", "0.0", "0.000000000"] {
        let refused = shared(share).expect_err(share);
        let named = "KESTRIKE_CELL_WORKLOAD: its rates.miss_share is 0";
        assert!(refused.starts_with(named), "{share}: {refused}");
    }
}

/// The case runs where the cell's probe read no binding on record, and is refused by the device's variable at every other step of that probe: a bound volume and a stale record alike.
#[test]
fn a_volume_with_a_binding_on_record_is_refused_by_the_device_s_variable() {
    assert_eq!(unbound(Binding::Bind), Ok(()));
    for step in [Binding::Reuse, Binding::RemoveThenBind, Binding::Refuse] {
        let refused = unbound(step).unwrap_err();
        assert!(refused.starts_with("KESTRIKE_CELL_DEVICE: "), "{step:?}");
    }
}

/// The volume holds the run's span with the cell's margin, one block of 4,096 bytes behind it: a volume of exactly the span and one that lacks a byte of the block are refused by the bytes' variable, as the measure case refuses them, and a volume with the block is taken. A binding on record is refused first, by the device's variable.
#[test]
fn a_volume_with_no_block_behind_the_span_is_refused_by_the_bytes_variable() {
    let bytes = 1_u64 << 30;
    let refused = |size: u64| {
        Err(format!(
            "KESTRIKE_CELL_BYTES: {bytes}: at least 4096 bytes below the device's size, {size} bytes"
        ))
    };
    assert_eq!(
        volume_admitted((Binding::Bind, bytes + 4096), bytes),
        Ok(())
    );
    assert_eq!(volume_admitted((Binding::Bind, u64::MAX), bytes), Ok(()));
    assert_eq!(
        volume_admitted((Binding::Bind, bytes + 4095), bytes),
        refused(1073745919)
    );
    assert_eq!(
        volume_admitted((Binding::Bind, bytes), bytes),
        refused(1073741824)
    );
    let most = "KESTRIKE_CELL_BYTES: 18446744073709551615: at least 4096 bytes below the device's size, 18446744073709551615 bytes";
    assert_eq!(
        volume_admitted((Binding::Bind, u64::MAX), u64::MAX),
        Err(most.to_owned())
    );
    let bound = volume_admitted((Binding::Reuse, bytes), bytes).unwrap_err();
    assert!(bound.starts_with("KESTRIKE_CELL_DEVICE: "), "{bound}");
}

/// Both tools read the sealed copy the run is handed, not the workload file's name: with other bytes at that name by the time the tools start, each tool is handed the sealed copy's bytes, and `RECORD` states its digest. The case starts from a sealed copy it made itself and does not run the input check.
#[test]
fn a_workload_file_changed_behind_the_input_check_reaches_neither_tool() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let other = b"another workload, of a longer span\n";
    std::fs::write(&inputs.workload, other).unwrap();
    let ended = ended(&inputs, &StandIn::whole());
    assert_eq!((ended.exit, ended.measures.len()), (0, 8));
    let (read, sealed) = (handed(state.path()), workload_sha256());
    assert_ne!(sealed, sha256_of(other));
    assert_eq!((&read[0], &read[1]), (&sealed, &sealed));
    assert_eq!(ended.record["workload_sha256"], json!(sealed));
}

/// A run's lines and its two digests are of one read of the output and the receipt. A judge's run under which another output stands at the output's name, with a receipt at the receipt's name that names that output, so that the two names agree with each other, reads the copies this entry sealed behind `fio-run`, and `RECORD` states the digests of those copies.
#[test]
fn an_output_and_a_receipt_swapped_under_the_judge_reach_neither_the_judge_nor_the_record() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let first = sha256_of(OUTPUT_RECORDED.as_bytes());
    let other = format!("{OUTPUT_RECORDED}\n");
    let whole = StandIn::whole().receipt.expect("a receipt");
    let other_receipt = whole.replace(&first, &sha256_of(other.as_bytes()));
    assert_ne!(other_receipt, whole);
    let at = |name: &str| state.path().join(format!("{name}.made-run-1.1"));
    let (others, receipts) = (
        state.path().join("other"),
        state.path().join("other-receipt"),
    );
    std::fs::write(&others, &other).unwrap();
    std::fs::write(&receipts, &other_receipt).unwrap();
    let swap = format!(
        "  fio) cat {} > {}; cat {} > {};",
        quoted(&others),
        quoted(&at(OUTPUT)),
        quoted(&receipts),
        quoted(&at(RECEIPT))
    );
    let script = std::fs::read_to_string(&inputs.top).unwrap();
    let swapping = script.replacen("  fio)", &swap, 1);
    assert_ne!(swapping, script);
    std::fs::write(&inputs.top, swapping).unwrap();
    let limit_us = clock_us().unwrap() + 600_000_000;
    let (tools, digest) = (tools(), fio_sha256());
    let run = raw(&inputs, &tools, (&fio, &digest), limit_us);
    let ended = run
        .marked(&stated(), &mut clock_us, &loaded)
        .expect("the mark");
    assert_eq!((ended.exit, ended.measures.len()), (0, 8));
    let marked = std::fs::read_to_string(state.path().join("marked")).ok();
    assert_eq!(marked.as_deref(), Some(BOOT), "the mark stood at fio-run");
    assert!(!state.path().join(MARK).exists(), "the mark left");
    assert_eq!(std::fs::read(at(OUTPUT)).unwrap(), other.as_bytes());
    assert_eq!(
        std::fs::read(at(RECEIPT)).unwrap(),
        other_receipt.as_bytes()
    );
    let read = handed(state.path());
    assert_eq!(
        read[2], first,
        "the judge read the output this entry sealed"
    );
    let filled = receipt_filled(&whole, &inputs, &fio);
    assert_eq!(read[3], sha256_of(filled.as_bytes()), "and its receipt");
    assert_eq!(ended.record["raw"]["output_sha256"], json!(read[2]));
    assert_eq!(ended.record["raw"]["receipt_sha256"], json!(read[3]));
}

/// The node that `fio-run` is handed is held to the probed volume ahead of every tool: over a host that shows no controller of the probed serial, the check is refused by the device's variable as a node that is no block device of that volume, and gives no device number.
#[test]
fn a_node_that_the_host_shows_as_no_block_device_of_the_probed_volume_is_refused() {
    let (root, state) = (Dir::new(), Dir::new());
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    let steps = admitted(&|_| None, host, state.path(), "io2");
    let steps = steps.unwrap_or_else(|refused| panic!("{refused}"));
    let refused = node_of(
        steps.host(),
        ("vol0123456789abcdef", "nvme1n1"),
        &node_opened,
    )
    .unwrap_err();
    assert_eq!(
        refused,
        "KESTRIKE_CELL_DEVICE: the node at the device's name is no block device of the volume the probe read"
    );
}

/// The run's mark at its install. With this boot's id at the mark's name the run is refused by the device's variable, in the cell's words on an unproven stop, and starts no tool. With a file at the name that holds no boot's id it is refused as well, starts no tool and leaves the file as it stands. With the well-formed id of another boot at the name the run is admitted: it prints its eight lines, and the entry is gone behind it.
#[test]
fn a_mark_of_this_boot_refuses_the_run_and_a_mark_of_another_boot_does_not() {
    let other_boot = "6f2a9a1c-0000-4000-8000-000000000003";
    assert_ne!(other_boot, BOOT);
    let under = |held: &str| {
        let state = Dir::new();
        let inputs = characterizing(state.path());
        let fio = StandIn::whole().written(&inputs);
        std::fs::write(state.path().join(MARK), held).unwrap();
        let limit_us = clock_us().unwrap() + 600_000_000;
        let (tools, digest) = (tools(), fio_sha256());
        let run = raw(&inputs, &tools, (&fio, &digest), limit_us);
        let ended = run.marked(&stated(), &mut clock_us, &loaded);
        let left = std::fs::read_to_string(state.path().join(MARK)).ok();
        (ended, words(state.path()).len(), left)
    };
    let (ended, started, left) = under(BOOT);
    let Err(refused) = ended else {
        panic!("this boot's mark admitted the run");
    };
    assert_eq!(
        refused,
        "KESTRIKE_CELL_DEVICE: a driver's stop was unproven in this boot: reboot the host before the next bind"
    );
    assert_eq!((started, left.as_deref()), (0, Some(BOOT)));

    let (ended, started, left) = under("another writer's words");
    let Err(refused) = ended else {
        panic!("a file of no boot's id admitted the run");
    };
    assert!(refused.starts_with("KESTRIKE_CELL_DEVICE: "), "{refused}");
    assert_eq!(
        (started, left.as_deref()),
        (0, Some("another writer's words"))
    );

    let (ended, started, left) = under(other_boot);
    let ended = ended.expect("a mark of another boot");
    assert_eq!((ended.exit, ended.measures.len()), (0, 8));
    assert_eq!((started, left), (2, None));
}

/// A mark that another writer replaces during the run is not this run's to remove: `fio-run` ends with exit 0, the entry at the mark's name stays as the other writer left it, and the run ends with exit 1 and no line, with the removal's refusal under `cut` and `unstopped` alike, in words that say the removal did not complete and claim neither that the entry stands nor that it is gone.
#[test]
fn a_mark_replaced_during_the_run_is_not_removed_and_ends_the_run_with_exit_1() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let (mark, aside) = (state.path().join(MARK), state.path().join("aside"));
    let replace = format!(
        "  fio-run)\n    mv {} {}; printf %s {BOOT} > {}",
        quoted(&mark),
        quoted(&aside),
        quoted(&mark)
    );
    let script = std::fs::read_to_string(&inputs.top).unwrap();
    let replacing = script.replacen("  fio-run)", &replace, 1);
    assert_ne!(replacing, script);
    std::fs::write(&inputs.top, replacing).unwrap();
    let limit_us = clock_us().unwrap() + 600_000_000;
    let (tools, digest) = (tools(), fio_sha256());
    let run = raw(&inputs, &tools, (&fio, &digest), limit_us);
    let ended = run
        .marked(&stated(), &mut clock_us, &loaded)
        .expect("the mark");
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    assert_eq!(words(state.path()).len(), 2, "both tools ran");
    let unremoved = ended.record["unstopped"]
        .as_str()
        .expect("the removal's refusal");
    assert!(
        unremoved.starts_with("cell-unstopped: ")
            && unremoved.ends_with(
                ": the removal of the run's mark at its proven end did not complete, and the entry may or may not stand"
            ),
        "{unremoved}"
    );
    assert_eq!(ended.record["cut"], json!(unremoved));
    assert_eq!(ended.record["raw"]["lines"], json!(raw_lines()));
    assert_eq!(std::fs::read_to_string(&mark).unwrap(), BOOT);
}

/// After an unproven stop, file identity determines removal advice. If the mark's device and inode match the run's file, `unstopped` permits operator removal after `fio-run` and its `fio` processes have exited and all processes have released the node. A replacement mark with the same boot id blocks the next bind until reboot.
#[test]
fn a_mark_of_this_boot_that_replaced_the_run_s_at_an_unproven_end_gets_no_removal_advice() {
    use std::os::unix::fs::MetadataExt;
    let file = |path: &Path| {
        let meta = std::fs::symlink_metadata(path).expect("an entry");
        (meta.dev(), meta.ino())
    };
    let unstopped_of = |replaced: bool| {
        let state = Dir::new();
        let inputs = characterizing(state.path());
        let exits = StandIn {
            statuses: (1, 0),
            ..StandIn::whole()
        };
        let fio = exits.written(&inputs);
        let at = |name: &str| state.path().join(name);
        let (mark, aside, other) = (at(MARK), at("aside"), at("other"));
        std::fs::write(&other, BOOT).unwrap();
        if replaced {
            let replace = format!(
                "  fio-run)\n    mv {} {}; ln {} {}",
                quoted(&mark),
                quoted(&aside),
                quoted(&other),
                quoted(&mark)
            );
            let script = std::fs::read_to_string(&inputs.top).unwrap();
            let replacing = script.replacen("  fio-run)", &replace, 1);
            assert_ne!(replacing, script);
            std::fs::write(&inputs.top, replacing).unwrap();
        }
        let limit_us = clock_us().unwrap() + 600_000_000;
        let (tools, digest) = (tools(), fio_sha256());
        let run = raw(&inputs, &tools, (&fio, &digest), limit_us);
        let ended = run
            .marked(&stated(), &mut clock_us, &loaded)
            .expect("the mark");
        assert_eq!((ended.exit, ended.measures.len()), (1, 0));
        assert_eq!(ended.record["cut"], "measure-judge fio-run exited 1");
        assert_eq!(ended.record["fio_left"], Value::Null);
        assert_eq!(words(state.path()).len(), 1, "no judge behind it");
        assert_eq!(std::fs::read_to_string(&mark).unwrap(), BOOT);
        assert_eq!(
            file(&mark) == file(&other),
            replaced,
            "the entry at the mark's name stays as the run's end found it"
        );
        if replaced {
            assert_eq!(std::fs::read_to_string(&aside).unwrap(), BOOT);
            assert_ne!(file(&mark), file(&aside), "two files of one boot id");
        }
        let again = run.marked(&stated(), &mut clock_us, &loaded);
        assert_eq!(
            again.err().as_deref(),
            Some(
                "KESTRIKE_CELL_DEVICE: a driver's stop was unproven in this boot: reboot the host before the next bind"
            )
        );
        assert_eq!(words(state.path()).len(), 1, "no tool started");
        assert_eq!(file(&mark) == file(&other), replaced);
        ended.record["unstopped"].clone()
    };
    let unowned = unstopped_of(true);
    let stated = unowned.as_str().expect("a mark that stays");
    assert!(
        !stated.contains("removal"),
        "RECORD offers the removal of an entry that the run did not lodge: {stated}"
    );
    assert!(
        stated.ends_with("a reboot of the host alone lifts it"),
        "{stated}"
    );
    assert_eq!(unowned, json!(unowned_note()));
    assert_eq!(unstopped_of(false), json!(own_note()));
    assert!(own_note().contains("or the operator's removal of the entry"));
}

/// If an existing stage entry prevents the runner from spawning `fio-run`, the run retains the mark and `fio_left` warns that a writer may remain.
#[test]
fn a_runner_s_error_ahead_of_the_spawn_keeps_the_mark_and_states_a_writer_that_can_be_left() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let now = clock_us().unwrap();
    let stage = format!(".cell-raw.{}.{now}.out", std::process::id());
    std::fs::write(state.path().join(stage), b"").unwrap();
    let (tools, digest) = (tools(), fio_sha256());
    let run = raw(&inputs, &tools, (&fio, &digest), now + 600_000_000);
    let ended = run
        .marked(&stated(), &mut || Some(now), &loaded)
        .expect("the mark");
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    assert_eq!(ended.record["cut"], "cell-raw: AlreadyExists");
    assert_eq!(words(state.path()).len(), 0, "no tool started");
    assert_eq!(ended.record["fio_left"], json!(LEFT));
    assert!(
        !LEFT.contains("kill") && !LEFT.contains("capture"),
        "the writer's note states a kill or a capture: {LEFT}"
    );
    assert_eq!(ended.record["unstopped"], json!(own_note()));
    let kept = std::fs::read_to_string(state.path().join(MARK)).unwrap();
    assert_eq!(kept, BOOT, "the mark stays with the boot's id");
}

/// The runner reads the clock itself ahead of its start. A limit that passes between this case's reading and the runner's is the runner's refusal of a late start, with no tool started: the run states no fio left running, and its mark leaves.
#[test]
fn a_runner_s_refusal_of_a_late_start_states_no_fio_left_running() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let limit_us = clock_us().unwrap() + 600_000_000;
    let (tools, digest) = (tools(), fio_sha256());
    let mut readings = 0;
    let mut clock = || {
        readings += 1;
        match readings {
            1 => clock_us(),
            _ => Some(u64::MAX),
        }
    };
    let run = raw(&inputs, &tools, (&fio, &digest), limit_us);
    let ended = run
        .marked(&stated(), &mut clock, &loaded)
        .expect("the mark");
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    assert_eq!(
        ended.record["cut"],
        "cell-raw: the limit passed ahead of its start"
    );
    assert_eq!(words(state.path()).len(), 0, "no tool started");
    assert_eq!(ended.record["fio_left"], Value::Null);
    assert_eq!(ended.record["unstopped"], Value::Null);
    assert!(ended.record["limit"].is_string(), "{}", ended.record);
    assert!(!state.path().join(MARK).exists(), "the mark left");
}

/// The tools are held to their sealed image behind each tool: a `fio-run` that adds a byte to the operator's file of the tools ends the run with the cell's words for a tools binary that changed, with no judge started.
#[test]
fn a_tools_file_changed_under_fio_run_ends_the_run_ahead_of_the_judge() {
    let (state, aside) = (Dir::new(), Dir::new());
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let copy = shell_in(aside.path());
    let pinned = Tools::pinned(&copy).map_err(|_| "unpinned".to_owned());
    let script = std::fs::read_to_string(&inputs.top).unwrap();
    let append = format!("  fio-run)\n    printf x >> {}", quoted(&copy));
    let appending = script.replacen("  fio-run)", &append, 1);
    assert_ne!(appending, script);
    std::fs::write(&inputs.top, appending).unwrap();
    let limit_us = clock_us().unwrap() + 600_000_000;
    let digest = fio_sha256();
    let run = raw(&inputs, &pinned, (&fio, &digest), limit_us);
    let ended = run
        .marked(&stated(), &mut clock_us, &loaded)
        .expect("the mark");
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    assert_eq!(
        ended.record["cut"],
        "the tools binary changed behind its digest"
    );
    assert_eq!(words(state.path()).len(), 1, "no judge behind it");
    let marked = std::fs::read_to_string(state.path().join("marked")).ok();
    assert_eq!(marked.as_deref(), Some(BOOT), "the mark stood at fio-run");
    assert!(
        !state.path().join(MARK).exists(),
        "the mark left: fio-run ended by itself"
    );
}

/// The read of fio's file behind `fio-run` tells a limit that ends it from a file that changed: inside the limit the file of the digest of the input check passes; at the limit, and under a clock that gives no reading, the read is stated as the limit's; and a file of another digest is stated as changed.
#[test]
fn fio_s_recheck_tells_the_limit_from_a_changed_file() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let (tools, digest, other) = (tools(), fio_sha256(), "7".repeat(64));
    let run = raw(&inputs, &tools, (&fio, &digest), 1_000);
    let late = Err("fio's program: its recheck reached the limit".to_owned());
    assert_eq!(run.fio_unchanged(&mut || Some(999)), Ok(()));
    assert_eq!(run.fio_unchanged(&mut || Some(1_000)), late);
    assert_eq!(run.fio_unchanged(&mut || None), late);
    let changed = raw(&inputs, &tools, (&fio, &other), 1_000);
    assert_eq!(
        changed.fio_unchanged(&mut || Some(999)),
        Err("fio's program changed behind its digest".to_owned())
    );
}

/// The limit is read once ahead of `fio-run`, against the seconds of the raw run's timed jobs: with less left at that reading the run starts no tool, ends with exit 1 and those words, leaves no mark and states no limit passed; with exactly those seconds left at it the stand-in runs whole under the case's fixed clock. The reading is no promise of those seconds at the tool's own start.
#[test]
fn a_limit_that_leaves_less_than_the_timed_jobs_starts_no_tool() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let (tools, digest) = (tools(), fio_sha256());
    let now = clock_us().unwrap();
    let run = |timed_us: u64| Raw {
        timed_us,
        ..raw(&inputs, &tools, (&fio, &digest), now + 600_000_000)
    };
    let short = run(600_000_001).marked(&stated(), &mut || Some(now), &loaded);
    let short = short.expect("the mark");
    assert_eq!((short.exit, short.measures.len()), (1, 0));
    assert_eq!(
        short.record["cut"],
        "the limit leaves less than the 600 seconds of the raw run's timed jobs ahead of fio-run"
    );
    assert_eq!(words(state.path()).len(), 0, "no tool started");
    let stated_of = ["unstopped", "fio_left", "limit"].map(|member| &short.record[member]);
    assert_eq!(stated_of, [&Value::Null; 3]);
    assert!(!state.path().join(MARK).exists(), "the mark left");
    let whole = run(600_000_000).marked(&stated(), &mut || Some(now), &loaded);
    let whole = whole.expect("the mark");
    assert_eq!((whole.exit, whole.measures.len()), (0, 8));
}

/// The job text as it stands saved under the run's name is held to the text the receipt hashes: a receipt of another job text ends the run behind `fio-run`, with no judge started.
#[test]
fn a_receipt_of_another_job_text_ends_the_run_ahead_of_the_judge() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let whole = StandIn::whole().receipt.expect("a receipt");
    let job = sha256_of(b"[prefill]\n");
    assert!(whole.contains(&job), "{whole}");
    let other = StandIn {
        receipt: Some(whole.replace(&job, &"6".repeat(64))),
        ..StandIn::whole()
    };
    let ended = ended(&inputs, &other);
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    assert_eq!(
        ended.record["cut"],
        "the receipt names another job text than the saved one"
    );
    assert_eq!(words(state.path()).len(), 1, "no judge behind it");
}

/// The directory a run holds is one of mode 0700 that the command's user owns, by the cell's rule of a state directory, and holds no owner file: a directory of mode 0755, one of another owner, and one with an entry at the owner file's name, a link that leads nowhere among them, are each refused by the state's variable.
#[test]
fn a_held_directory_of_another_mode_or_with_an_owner_file_is_refused_by_the_state_s_variable() {
    use std::os::unix::fs::MetadataExt;
    let state = Dir::new();
    let owner = std::fs::metadata(state.path()).unwrap().uid();
    let mode = |mode: u32| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(state.path(), mode).unwrap();
    };
    let rule = "KESTRIKE_CELL_STATE: a directory of mode 0700 that the command's user owns";
    assert_eq!(held_admitted(state.path(), owner), Ok(()));
    mode(0o755);
    assert_eq!(held_admitted(state.path(), owner), Err(rule.to_owned()));
    mode(0o700);
    let another = owner.wrapping_add(1);
    assert_eq!(held_admitted(state.path(), another), Err(rule.to_owned()));
    let owned = state.path().join("cell-owner");
    let stands = "KESTRIKE_CELL_STATE: cell-owner stands in the state directory, ";
    std::fs::write(&owned, b"an owner file").unwrap();
    let refused = held_admitted(state.path(), owner).unwrap_err();
    assert!(refused.starts_with(stands), "{refused}");
    std::fs::remove_file(&owned).unwrap();
    std::os::unix::fs::symlink("absent", &owned).unwrap();
    let refused = held_admitted(state.path(), owner).unwrap_err();
    assert!(refused.starts_with(stands), "a link: {refused}");
    std::fs::remove_file(&owned).unwrap();
    assert_eq!(held_admitted(state.path(), owner), Ok(()));
}

/// An external hard link can pass path checks while sharing a device and inode with `CAPTURE_SAMPLES` or another entry that `aliased_input` compares, each also at its `.tmp` name. `aliased` reports the matching input or fio variable and preserves the directory entries and file contents.
#[test]
fn an_input_or_fio_that_is_a_capture_samples_entry_by_device_and_inode_is_refused() {
    use super::super::cell::binding::HANDOFF;
    use super::super::cell::state::{OWNER, SCOPE};
    use super::characterize::aliased;
    use super::measure::colliding_input;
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
        ..characterizing(outside.path())
    };
    let fio = own("fio");
    std::fs::set_permissions(&fio, std::fs::Permissions::from_mode(0o755)).unwrap();
    let unset = |_: &str| None;
    let held = state.path();
    let by_path = || {
        let held_inputs = Inputs {
            state: held.join("."),
            ..given.clone()
        };
        let name =
            reserved_input(&unset, &held_inputs).or_else(|| colliding_input(&unset, &held_inputs));
        match name {
            Some(name) => Err(name.to_owned()),
            None => fio_placed(&held_inputs.state, &fio),
        }
    };
    assert_eq!(aliased(&unset, &given, held, &fio), Ok(()), "no entry");
    let mappings = crate::bind::MAPPINGS_NAME;
    let added = ["cell-unstopped", OWNER, SCOPE, HANDOFF, "cell-discard"];
    let first = [CAPTURE_SAMPLES, mappings];
    let names: Vec<String> = (first.into_iter().chain(added))
        .flat_map(|name| [name.to_owned(), format!("{name}.tmp")])
        .collect();
    for name in &names {
        std::fs::write(held.join(name), "an earlier run's\n").unwrap();
    }
    assert_eq!(
        aliased(&unset, &given, held, &fio),
        Ok(()),
        "other files at the names"
    );
    let rows: [(&str, &Path); 3] = [
        ("KESTRIKE_CELL_WORKLOAD", &given.workload),
        ("KESTRIKE_CELL_TOP", &given.top),
        ("KESTRIKE_CELL_FIO", &fio),
    ];
    let reserved = "a path that the check reads to an entry apart from each entry the run reserves in the state directory and in the device directory";
    let refused = |variable: &str, input: &Path| match variable {
        "KESTRIKE_CELL_FIO" => Err(format!("{variable}: {}: {reserved}", input.display())),
        _ => Err(variable.to_owned()),
    };
    let mut refusals = 0;
    for name in &names {
        let entry = held.join(name);
        for (variable, input) in rows {
            let bytes = std::fs::read(input).unwrap();
            std::fs::remove_file(&entry).unwrap();
            std::fs::hard_link(input, &entry).unwrap();
            let before = entries(held);
            assert_eq!(by_path(), Ok(()), "premise: the checks by path: {name}");
            assert_eq!(
                aliased(&unset, &given, held, &fio),
                refused(variable, input),
                "{name}"
            );
            assert_eq!(entries(held), before, "the entries stay: {name}");
            assert_eq!(std::fs::read(&entry).unwrap(), bytes, "the entry: {name}");
            assert_eq!(std::fs::read(input).unwrap(), bytes, "the input: {name}");
            refusals += 1;
        }
        std::fs::remove_file(&entry).unwrap();
        std::fs::write(&entry, "an earlier run's\n").unwrap();
    }
    assert_eq!(refusals, 42, "each name, and each variable by its own");

    let missing = Inputs {
        workload: outside.path().join("no-file"),
        ..given.clone()
    };
    let no_fio = outside.path().join("no-fio");
    assert_eq!(
        aliased(&unset, &missing, held, &no_fio),
        Ok(()),
        "nothing at the paths"
    );
    let looped = outside.path().join("looped");
    std::os::unix::fs::symlink("looped", &looped).unwrap();
    assert_eq!(
        aliased(&unset, &given, held, &looped),
        refused("KESTRIKE_CELL_FIO", &looped),
        "a program that cannot be read"
    );
    let unread = given.workload.join("below-a-file");
    assert_eq!(
        aliased(&unset, &given, &unread, &fio),
        Err("KESTRIKE_CELL_STATE".to_owned()),
        "a name that cannot be read"
    );
}

/// The directory a run holds carries no claim of a run of the cell: with an identity record in it, and neither a mappings record nor an owner file, which is what a measure or a start of the cell leaves between its probe and its bind, the directory is refused by the state's variable, and the record stands as it stood. A link that leads nowhere at the record's name is refused as well, and a directory with no entry there is admitted.
#[test]
fn a_held_directory_that_a_run_of_the_cell_claimed_is_refused_by_the_state_s_variable() {
    use std::os::unix::fs::MetadataExt;
    let state = Dir::new();
    let owner = std::fs::metadata(state.path()).unwrap().uid();
    let claimed = state.path().join("cell-identity");
    let stands = "KESTRIKE_CELL_STATE: cell-identity stands in the state directory, the claim of a run of the cell that can have passed its probe and not yet bound the volume: the cell's pass that empties the state directory comes first";
    assert_eq!(held_admitted(state.path(), owner), Ok(()));
    std::fs::write(&claimed, b"a run's identity line\n").unwrap();
    assert_eq!(held_admitted(state.path(), owner), Err(stands.to_owned()));
    assert_eq!(
        std::fs::read(&claimed).unwrap(),
        b"a run's identity line\n",
        "the claim stands as it stood"
    );
    assert!(!state.path().join("cell-owner").exists());
    std::fs::remove_file(&claimed).unwrap();
    std::os::unix::fs::symlink("absent", &claimed).unwrap();
    assert_eq!(
        held_admitted(state.path(), owner),
        Err(stands.to_owned()),
        "a link"
    );
    std::fs::remove_file(&claimed).unwrap();
    assert_eq!(held_admitted(state.path(), owner), Ok(()));
}

/// An end with a writer left whose mark cannot be written again keeps the lock until the mark stands. A stand-in `fio-run` removes the run's mark and stalls, the runner ends it at the limit, and the cell's rewrite of the mark is refused once: `RECORD` then states under `fio_left` the writer alone and under `unstopped` the cell's words and that the mark could not be written again when the record was printed, and no mark stands. The run's hold behind the record is refused twice more: at each of its pauses no mark stands and a second owner is refused the lock, and the hold returns only behind the attempt that held, with the boot's id at the mark's name. The next run of the same state directory in this boot is then refused by the mark, with no tool started.
#[test]
fn an_end_with_a_writer_left_keeps_the_lock_until_the_mark_that_could_not_be_written_stands() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let mark = state.path().join(MARK);
    let script = std::fs::read_to_string(&inputs.top).unwrap();
    let unmarked = format!("  fio-run) rm -f {}; exec sleep 30;", quoted(&mark));
    let stalled = script.replacen("  fio-run)", &unmarked, 1);
    assert_ne!(stalled, script);
    std::fs::write(&inputs.top, stalled).unwrap();
    let (tools, digest) = (tools(), fio_sha256());
    let limit_us = clock_us().unwrap() + 600_000_000;
    let lock = OwnerLock::acquire(state.path()).expect("the owner lock");
    let run = Raw {
        sealing: Some(&lock),
        ..raw(&inputs, &tools, (&fio, &digest), limit_us)
    };
    let refuse = || state::REFUSED.set(Some(libc::EACCES));
    // Once the stand-in has started and removed the mark, each reading is past the limit and arms a refusal of the next install's link: the last reading ahead of the mark's lift is the run's own, so the lift's rewrite is the install that meets it.
    let mut clock = || match lines_of(&inputs.state.join("words")) {
        Ok(lines) if lines.is_empty() || mark.exists() => clock_us(),
        _ => {
            refuse();
            Some(u64::MAX)
        }
    };
    let (ended, proven) = run.run(&stated(), &mut clock, &loaded).expect("the mark");
    assert!(!proven, "the runner ended its capture in an error");
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    assert_eq!(ended.record["fio_left"], json!(LEFT));
    assert_eq!(
        ended.record["unstopped"],
        json!(
            "the end of fio-run is unproven; cell-unstopped: PermissionDenied: the mark could not be written again when this record was printed: the process keeps the owner lock and writes the mark again until it stands, and ending it is a killed owner; until the mark stands no command is refused by it, and fio-run or a fio it started can still write the volume"
        )
    );
    let absent = || {
        let read = std::fs::symlink_metadata(&mark).map(drop);
        read.is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    };
    assert!(absent(), "no mark stands when the record is printed");
    let pauses = std::cell::Cell::new(0);
    refuse();
    run.mark_held(&mut || {
        pauses.set(pauses.get() + 1);
        assert!(absent(), "no mark stands while the hold pauses");
        let second = OwnerLock::acquire(state.path()).map(drop);
        assert!(
            second.is_err(),
            "a second owner takes no lock under the hold"
        );
        if pauses.get() < 2 {
            refuse();
        }
    });
    assert_eq!(
        pauses.get(),
        2,
        "the hold returned behind its third attempt"
    );
    assert_eq!(std::fs::read_to_string(&mark).unwrap(), BOOT);
    let started = words(state.path()).len();
    let again = run.marked(&stated(), &mut clock_us, &loaded);
    assert_eq!(
        again.err().as_deref(),
        Some(
            "KESTRIKE_CELL_DEVICE: a driver's stop was unproven in this boot: reboot the host before the next bind"
        )
    );
    assert_eq!(words(state.path()).len(), started, "no tool started");
}

/// The reading of the clock and of the load behind the two tool runs is taken behind a collection that held: a reading at the limit ends such a run with no line, the limit's note and the judge's lines in `RECORD`, and the load a case hands the end stands under `load_end`; a reading inside the limit prints the eight lines with the same load.
#[test]
fn a_collection_that_held_is_ended_by_a_reading_at_the_limit_and_states_the_load_behind_it() {
    let state = Dir::new();
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let (tools, digest) = (tools(), fio_sha256());
    let run = raw(&inputs, &tools, (&fio, &digest), 1_000);
    let collected = || Collected {
        lines: raw_lines(),
        output_sha256: "0".repeat(64),
        receipt_sha256: "1".repeat(64),
    };
    // The case installs no mark, so it hands the end a mark that left and no lift of its own: the end's reading and its load are what it reads.
    let left = |_: &Result<Collected, _>| Ok(None);
    let at_limit = run.finished(
        &stated(),
        Ok(collected()),
        &mut || Some(1_000),
        &loaded,
        &left,
    );
    assert_eq!((at_limit.exit, at_limit.measures.len()), (1, 0));
    assert_eq!(
        at_limit.record["cut"],
        "the limit passed behind the judge's run"
    );
    assert!(at_limit.record["limit"].is_string(), "{}", at_limit.record);
    assert_eq!(at_limit.record["raw"]["lines"], json!(raw_lines()));
    assert_eq!(at_limit.record["load_end"], "0.70 0.80 0.90");
    let inside = run.finished(
        &stated(),
        Ok(collected()),
        &mut || Some(999),
        &loaded,
        &left,
    );
    assert_eq!((inside.exit, inside.measures.len()), (0, 8));
    assert_eq!(inside.record["limit"], Value::Null);
    assert_eq!(inside.record["load_end"], "0.70 0.80 0.90");
}

/// If `state.path()` names a replacement directory during acquisition, `OwnerLock::acquire(held)` creates `bind.lock` in the guarded directory, the replacement directory stays empty, and `guarded_lock_by` returns `NAMED_ELSEWHERE`, the refusal that names the path: the lock holds the guarded directory there.
#[test]
fn a_directory_put_at_the_state_s_name_inside_the_admission_gets_no_lock_and_no_lock_file() {
    use std::os::unix::fs::MetadataExt;
    let state = Dir::new();
    let owner = std::fs::metadata(state.path()).unwrap().uid();
    let (park, second) = (Dir::new(), Dir::new());
    let moved = park.path().join("held");
    let pair = Restored::of(state.path(), second.path(), &moved);
    let swapped = |held: &Path| {
        pair.swap();
        OwnerLock::acquire(held)
    };
    let refused = guarded_lock_by(state.path(), owner, swapped).map(drop);
    let other = entries(state.path());
    let parked: Vec<PathBuf> = (entries(&moved).into_iter().map(|entry| entry.0)).collect();
    drop(pair);
    assert_eq!(other, Vec::new(), "no lock file in the other directory");
    assert_eq!(refused, Err(NAMED_ELSEWHERE.to_owned()));
    assert_eq!(parked, [PathBuf::from("bind.lock")], "the lock file");
    // If another test forks while the descriptors are open, its child can keep the locks held until `exec`. The `guarded_lock` retries accommodate that delay.
    let asked = std::time::Instant::now();
    let admitted = loop {
        match guarded_lock(state.path(), owner) {
            Err(_) if asked.elapsed() < std::time::Duration::from_secs(10) => {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            answered => break answered,
        }
    };
    let (guard, lock) = admitted.expect("the guarded directory, back at its name");
    assert!(guard.identity().is_some() && identity(&lock) == guard.identity());
}

/// The guarded directory is held to the rule of a state directory ahead of the owner lock's acquisition, which makes the lock file: a directory of mode 0755 that the command's user owns is refused by the state's variable and holds no entry behind the refusal, where the same directory at mode 0700 gives the guard and the lock and holds the lock file; a directory of another owner is refused the same way.
#[test]
fn a_guarded_directory_that_the_rule_refuses_gets_no_lock_file() {
    use std::os::unix::fs::MetadataExt;
    let state = Dir::new();
    let owner = std::fs::metadata(state.path()).unwrap().uid();
    let mode = |mode: u32| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(state.path(), mode).unwrap();
    };
    let rule = "KESTRIKE_CELL_STATE: a directory of mode 0700 that the command's user owns";
    let named =
        |dir: &Path| -> Vec<PathBuf> { (entries(dir).into_iter().map(|entry| entry.0)).collect() };
    mode(0o755);
    let refused = guarded_lock_by(state.path(), owner, OwnerLock::acquire).map(drop);
    assert_eq!(refused, Err(rule.to_owned()));
    assert_eq!(named(state.path()), Vec::<PathBuf>::new(), "no lock file");
    mode(0o700);
    // A child that another test forked while the refused call above held the guard keeps it held until `exec`.
    let wrong_owner =
        || guarded_lock_by(state.path(), owner.wrapping_add(1), OwnerLock::acquire).map(drop);
    let another = once_free(wrong_owner, |held| {
        held.as_ref().is_err_and(|held| held == HELD_BY_A_RUN)
    });
    assert_eq!(another, Err(rule.to_owned()));
    assert_eq!(named(state.path()), Vec::<PathBuf>::new(), "no lock file");
    // If another test forks while the descriptors are open, its child can keep the guard held until `exec`: the acquisition is asked again inside ten seconds.
    let asked = std::time::Instant::now();
    let admitted = loop {
        match guarded_lock_by(state.path(), owner, OwnerLock::acquire) {
            Err(_) if asked.elapsed() < std::time::Duration::from_secs(10) => {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            answered => break answered,
        }
    };
    let (guard, lock) = admitted.expect("the directory of mode 0700");
    assert!(guard.identity().is_some() && identity(&lock) == guard.identity());
    assert_eq!(named(state.path()), [PathBuf::from("bind.lock")]);
}

/// A symlink retarget can invalidate `Overlap::Apart`. `guarded_lock_beside` therefore rechecks the directory opened by the guard and refuses `KESTRIKE_CELL_STATE` on overlap before asking for the owner lock, whose acquisition creates the lock file.
#[test]
fn a_guarded_directory_that_overlaps_the_device_directory_gets_no_lock_file() {
    use super::super::cell::owner::{Overlap, overlap};
    use super::characterize::guarded_lock_beside;
    use std::os::unix::fs::MetadataExt;
    let refusal = |device: &Path| {
        let device = device.display();
        Err(format!(
            "KESTRIKE_CELL_STATE: the directory the run holds: a directory apart from the device directory {device}: none at, inside or holding it"
        ))
    };
    let asked = std::cell::Cell::new(0);
    let acquire = |held: &Path| {
        asked.set(asked.get() + 1);
        OwnerLock::acquire(held)
    };

    let state = Dir::new();
    let owner = std::fs::metadata(state.path()).unwrap().uid();
    let before = entries(state.path());
    let refused =
        guarded_lock_beside(state.path(), owner, state.path(), |_| Ok(()), acquire).map(drop);
    assert_eq!(
        refused,
        refusal(state.path()),
        "the device directory itself"
    );
    assert_eq!(entries(state.path()), before, "no lock file");

    let (first, second, links) = (Dir::new(), Dir::new(), Dir::new());
    let via = links.path().join("via");
    let led = |to: &Dir| {
        let _ = std::fs::remove_file(&via);
        std::os::unix::fs::symlink(to.path().parent().unwrap(), &via).unwrap();
    };
    led(&first);
    let (given, device) = (via.join("state"), second.path());
    let apart = overlap(&given, device);
    assert_eq!(apart, Overlap::Apart, "premise: the path as given");
    led(&second);
    let before = entries(device);
    let refused = guarded_lock_beside(&given, owner, device, |_| Ok(()), acquire).map(drop);
    assert_eq!(
        refused,
        refusal(device),
        "a path led to the device directory"
    );
    assert_eq!(entries(device), before, "no lock file");
    assert_eq!(asked.get(), 0, "no owner lock is asked for");
}

/// Under the guard and ahead of the owner lock's acquisition, `unlocked` compares the shared inputs and fio's program with the entry at the lock's name in the guarded directory, by device and inode. An input, or fio's program, that is a second name of a lock file that stands is refused by its variable; through `guarded_lock_beside` that refusal ends the run with no lock asked for and every entry of the directory as it stood, the lock file's mode among them. Inputs and a program beside the entry pass, and so do all where no entry stands at the name.
#[test]
fn an_input_or_fio_that_is_a_second_name_of_the_owner_lock_s_file_is_refused_ahead_of_the_lock() {
    use super::characterize::{guarded_lock_beside, unlocked};
    use std::os::unix::fs::MetadataExt;
    let (state, outside) = (Dir::new(), Dir::new());
    let owner = std::fs::metadata(state.path()).unwrap().uid();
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
        ..characterizing(outside.path())
    };
    let fio = own("fio");
    let unset = |_: &str| None;
    let held = state.path();
    assert_eq!(unlocked(&unset, &given, held, &fio), Ok(()), "no lock file");
    let lock_file = held.join("bind.lock");
    std::fs::write(&lock_file, "").unwrap();
    std::fs::set_permissions(&lock_file, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(unlocked(&unset, &given, held, &fio), Ok(()), "beside it");
    let second = outside.path().join("a-second-name");
    std::fs::hard_link(&lock_file, &second).expect("premise: one file system");
    let linked = Inputs {
        tools: second.clone(),
        ..given.clone()
    };
    let refused = unlocked(&unset, &linked, held, &fio);
    assert_eq!(refused, Err("KESTRIKE_CELL_TOOLS".to_owned()), "an input");
    let refused = unlocked(&unset, &given, held, &second);
    let locked = format!(
        "KESTRIKE_CELL_FIO: {}: a path that the check reads to an entry other than the owner lock's file in the state directory",
        second.display()
    );
    assert_eq!(refused, Err(locked.clone()), "fio's program");

    let asked = std::cell::Cell::new(0);
    let acquire = |held: &Path| {
        asked.set(asked.get() + 1);
        OwnerLock::acquire(held)
    };
    let device = outside.path().join("no-device-directory");
    let before = entries(held);
    let free = |held: &Path| unlocked(&unset, &given, held, &second);
    let refused = guarded_lock_beside(held, owner, &device, free, acquire).map(drop);
    assert_eq!(refused, Err(locked));
    assert_eq!(asked.get(), 0, "no owner lock is asked for");
    assert_eq!(
        entries(held),
        before,
        "each entry as it stood, its mode too"
    );
}

#[test]
fn a_guarded_directory_beside_the_device_directory_gets_the_guard_and_the_lock() {
    use super::characterize::guarded_lock_beside;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    let state = Dir::new();
    let owner = std::fs::metadata(state.path()).unwrap().uid();
    let device = state.path().with_file_name("device");
    let private = std::fs::DirBuilder::new().mode(0o700).create(&device);
    private.expect("a directory beside the state directory");
    let admitted =
        guarded_lock_beside(state.path(), owner, &device, |_| Ok(()), OwnerLock::acquire);
    let (guard, lock) = admitted.expect("a directory beside the device's");
    assert!(guard.identity().is_some() && identity(&lock) == guard.identity());
    assert!(state.path().join("bind.lock").exists(), "the lock file");
}

/// The entry of the characterization holds the volume at the device's name to the serial its caller admitted, in its probe under the owner lock, ahead of the mark, of every tool and so of fio: another serial refuses the run by the device's variable, and the volume's own serial and an unset variable give the volume. The probe writes no entry whichever it answers. The driver's own line of the probe is held by its text in the case behind this one.
#[test]
fn the_characterization_entry_refuses_a_volume_of_another_serial_and_admits_one_where_none_is_named()
 {
    use super::characterize::guarded_lock_beside;
    use super::measure::{serial_named, unmarked};
    use super::measure_tests::{ADMITTED_SERIALS, SHOWN, inputs_admitting, node_shown};
    use std::os::unix::fs::MetadataExt;
    for (serial, admits) in ADMITTED_SERIALS {
        let (root, state) = (Dir::new(), Dir::new());
        let host = Host::rooted(root.path(), INSTANCE, BOOT);
        node_shown(&host);
        let steps = admitted(&|_| None, host, state.path(), "io2");
        let steps = steps.unwrap_or_else(|refused| panic!("{refused}"));
        let inputs = Inputs {
            class: "characterization".to_owned(),
            ..inputs_admitting(state.path(), false, serial)
        };
        assert_eq!(class_admitted(&inputs.class), Ok(()), "premise: the class");
        let var = |name: &str| -> Option<OsString> {
            (serial.filter(|_| name == "KESTRIKE_CELL_ADMITTED_SERIAL")).map(Into::into)
        };
        let user = std::fs::metadata(state.path()).unwrap().uid();
        let beside = root.path().join("no-device-directory");
        let free = |_: &Path| Ok(());
        let taken = guarded_lock_beside(state.path(), user, &beside, free, OwnerLock::acquire);
        let (_guard, lock) = taken.expect("the guard and the lock");
        let before = entries(state.path());
        let admitted = serial_named(&var).unwrap();
        let read = unmarked(steps.host(), |lock| {
            super::cell_form::device(admitted.as_deref(), &inputs, &steps, lock)
        });
        let device = read(&lock).map_err(|why| format!("KESTRIKE_CELL_DEVICE: {why}"));
        let shown = admits.map(|()| SHOWN.to_owned()).map_err(str::to_owned);
        assert_eq!(device.map(|device| device.serial), shown, "{serial:?}");
        assert_eq!(entries(state.path()), before, "{serial:?}");
    }
}

/// The driver's admission holds each of its refusals once and in this order, ahead of the run: the signals, the step gate, the admitted serial's form, the shared input check, the class, the names of the measure case's capture samples, the form of fio's variable and its path's walk for procfs, the limit's floor, the sums, the second read of the workload, its miss share and its sealed copy, the caller, the kind, the state directory's creation, the read of fio's file under the limit, the guard, the owner lock and their one directory, the held directory's rule, the shared inputs and fio's program against the held directory by their paths and then by device and inode, the stop mark through the lock's descriptor and the cell's probe inside that read, the volume's span and the node. The driver gives the usage text for a refusal of the admission and of the mark, and hands the run the lock, the timed jobs' length and the host's load.
#[test]
fn the_admission_holds_each_refusal_once_and_in_its_order() {
    let source = include_str!("characterize.rs");
    let (_, admission) = source.split_once("\nfn admission(").expect("the admission");
    let (admission, driver) = admission
        .split_once("\nfn characterized(")
        .expect("the driver");
    let (driver, _) = driver.split_once("\n#[test]").expect("the entry");
    let steps = [
        "limits_as_errors().and_then(|()| children_awaited())?;",
        "stepped(var)",
        "serial_named(var)?;",
        "checked(var)?;",
        "class_admitted(&inputs.class)?;",
        "reserved_input(var, &inputs)",
        "fio_named(var)?;",
        "limit_admitted(inputs.limit_s, spans)?;",
        "Sums::of_workload(&workload)",
        "reread(&inputs, &workload, first.as_deref())?;",
        "misses_admitted(&bytes)?;",
        "Pinned::of(&bytes)",
        "libc::geteuid()",
        "admitted(var, host, &inputs.state, &workload.kind)?;",
        "settled(&inputs.state, 0)?;",
        "fio_of(var, &inputs.state, (&mut now, plan.limit_us))?;",
        "guarded_lock_beside(&inputs.state, 0, beside, free, OwnerLock::acquire)?;",
        "held_admitted(&binding::held_state(&lock), 0)?;",
        "reserved_input(var, &held_inputs).or_else(|| colliding_input(var, &held_inputs));",
        "fio_placed(&held_inputs.state, &fio)?;",
        "aliased(var, &inputs, &binding::held_state(&lock), &fio)?;",
        "let read = unmarked(binder.host(), |lock| {\n        device(serial.as_deref(), &inputs, &binder, lock)\n    });",
        "read(&lock).map_err(|why| format!(\"KESTRIKE_CELL_DEVICE: {why}\"))?;",
        "volume_admitted((device.step, device.size), inputs.bytes)?;",
        "node_of(&host, (&device.serial, &device.namespace), &node_opened)?;",
    ];
    let mut from = 0;
    for step in steps {
        assert_eq!(admission.matches(step).count(), 1, "{step}");
        let at = admission.find(step).expect(step);
        assert!(at >= from, "{step}: out of its order");
        from = at;
    }
    assert_eq!(driver.matches("usage(&reason)").count(), 2, "{driver}");
    let (_, guarded) = source
        .split_once("\npub(super) fn guarded_lock_beside(")
        .expect("the guard and the lock");
    let (guarded, _) = guarded.split_once("\n}\n").expect("its end");
    let taken = [
        "AdmittedDir::at(state)?;",
        "state_rule(&guard.held().join(\".\"), owner)",
        "super::measure::held_apart(&guard, device)?;",
        "unlocked(&guard.held())?;",
        "acquire(&guard.held())",
        "std::fs::symlink_metadata(state)",
        "guarded.is_some() && identity(&lock) == guarded,",
        "named == guarded,",
        "(true, false) => Err(NAMED_ELSEWHERE.to_owned()),",
    ];
    let places = taken.map(|step| guarded.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
    assert_eq!(
        guarded.matches("guard.identity()").count(),
        1,
        "the guard's numbers are read once, so two reads that fail never compare equal"
    );
    let (_, handed) = source
        .split_once("\npub(super) fn guarded_lock_by(")
        .expect("the form that hands in the device directory");
    let (handed, _) = handed.split_once("\n}\n").expect("its end");
    for step in [
        "let device = Path::new(super::super::cell::device::DEVICE_DIR);",
        "guarded_lock_beside(state, owner, device, |_| Ok(()), acquire)",
    ] {
        assert_eq!(handed.matches(step).count(), 1, "{step}");
    }
    for held in [
        "match admission(var) {",
        "sealing: Some(&admission.lock),",
        "timed_us: admission.timed_us,",
        "match raw.run(&stated, &mut clock_us, &load) {",
        "let exit = printed(&ended, &mut Printed);",
        "raw.mark_held(&mut || std::thread::sleep(MARK_PAUSE));",
    ] {
        assert_eq!(driver.matches(held).count(), 1, "{held}");
    }
}

/// fio's program stands clear of the capture samples' names in the state directory by every form of its path: a path below such a name and a link that leads to one are refused by fio's variable, against the state path and against the form the driver gives the directory its lock holds, and a path outside the state directory is taken by both.
#[test]
fn fio_s_program_below_a_capture_samples_name_or_behind_a_link_to_one_is_refused() {
    let (state, aside) = (Dir::new(), Dir::new());
    let executable = |path: &Path| {
        std::fs::write(path, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let below = state.path().join(CAPTURE_SAMPLES);
    std::fs::create_dir(&below).unwrap();
    let (fio, link, clear) = (
        below.join("fio"),
        aside.path().join("link"),
        aside.path().join("fio"),
    );
    executable(&fio);
    executable(&clear);
    std::os::unix::fs::symlink(&fio, &link).unwrap();
    let held = state.path().join(".");
    let refused = |path: &Path| {
        Err(format!(
            "KESTRIKE_CELL_FIO: {}: a path at or below no name of the measure case's capture samples or receipt in the state directory",
            path.display()
        ))
    };
    for dir in [state.path(), &held] {
        assert_eq!(fio_placed(dir, &fio), refused(&fio), "below the name");
        assert_eq!(fio_placed(dir, &link), refused(&link), "a link to it");
        assert_eq!(fio_placed(dir, &clear), Ok(()), "outside");
    }
    let unmade = aside.path().join("unmade");
    std::os::unix::fs::symlink(aside.path().join("absent"), &unmade).unwrap();
    let unwalked = format!(
        "KESTRIKE_CELL_FIO: {}: a path the check walks against the names the cell's run writes in the state directory: the walk gave NotFound",
        unmade.display()
    );
    assert_eq!(
        fio_placed(state.path(), &unmade),
        Err(unwalked),
        "a link to no entry"
    );
}

/// The shared inputs of a characterization are held off the capture samples' names by their own variables, against the state path and against the form the driver gives the directory its lock holds: the workload at the name and the tools' top word at the staging name are each refused by the variable that names them, and inputs outside the state directory by none.
#[test]
fn a_shared_input_at_a_capture_samples_name_is_refused_by_its_own_variable() {
    let (state, aside) = (Dir::new(), Dir::new());
    let free = Inputs {
        state: state.path().to_owned(),
        ..characterizing(aside.path())
    };
    let at_name = Inputs {
        workload: state.path().join(CAPTURE_SAMPLES),
        ..free.clone()
    };
    let at_staging = Inputs {
        top: state.path().join(format!("{CAPTURE_SAMPLES}.tmp")),
        ..free.clone()
    };
    let unset = |_: &str| None;
    let held = |inputs: &Inputs| Inputs {
        state: state.path().join("."),
        ..inputs.clone()
    };
    for (inputs, name) in [
        (&free, None),
        (&at_name, Some("KESTRIKE_CELL_WORKLOAD")),
        (&at_staging, Some("KESTRIKE_CELL_TOP")),
    ] {
        assert_eq!(reserved_input(&unset, inputs), name);
        assert_eq!(reserved_input(&unset, &held(inputs)), name, "held");
    }
}

/// A regular file at the node's name is refused where the kernel's attribute under that name states a device number: the open of a regular file gives no block device and the number 0, which the name's attribute does not show. The refusal of an open that gives the name's own number and no block device is held by the case behind this one, which hands the check what an open gives: a block device at the name needs root to make, which the module's cases run without.
#[test]
fn a_regular_file_at_the_node_s_name_is_refused_though_the_host_shows_its_number() {
    let root = Dir::new();
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    let shown = root.path().join("sys/block/nvme1n1");
    std::fs::create_dir_all(&shown).unwrap();
    std::fs::write(shown.join("dev"), "259:1\n").unwrap();
    std::fs::create_dir_all(root.path().join("dev")).unwrap();
    std::fs::write(root.path().join("dev/nvme1n1"), b"a regular file").unwrap();
    let refused = node_of(&host, ("vol0123456789abcdef", "nvme1n1"), &node_opened).unwrap_err();
    assert_eq!(
        refused,
        "KESTRIKE_CELL_DEVICE: the node at the device's name is no block device of the volume the probe read"
    );
}

/// The node's check holds one open of the node the tool is handed to the probed volume, by that open's own number. Over a host whose kernel shows the number 259:1 under the name and the probe's serial under that number, an open that gives a block device of that number is admitted and its number returned. The same open is refused where the kernel shows another number under the name, though the probe's serial stands under the open's number: the name was given another volume. It is refused where the serial under the open's number is another volume's, though the number under the name agrees: a receipt of that number would otherwise pass for the probed serial. An open that gives no block device and a name that does not open are refused. Each open is of the entry of the host's device directory that the tool is handed. The serial is compared as an identity's text: with the name, the block type and the number of the admitted node, an attribute that holds the probe's serial behind a leading space or a leading tab, ahead of a tab, or ahead of two line feeds is refused, and the kernel's own form of the field, the probe's serial padded with spaces ahead of one line feed, is admitted.
#[test]
fn a_node_is_held_to_the_probed_volume_by_the_number_and_the_serial_of_its_own_open() {
    let root = Dir::new();
    let host = Host::rooted(root.path(), INSTANCE, BOOT);
    let serial = "vol0123456789abcdef";
    let sys = root.path().join("sys");
    let shows_as = |number: &str, text: &str| {
        let device = sys.join("dev/block").join(number).join("device");
        std::fs::create_dir_all(&device).unwrap();
        std::fs::write(device.join("serial"), text).unwrap();
    };
    let shows = |number: &str, serial: &str| shows_as(number, &format!("{serial}\n"));
    let named = |number: &str| {
        std::fs::create_dir_all(sys.join("block/nvme1n1")).unwrap();
        std::fs::write(sys.join("block/nvme1n1/dev"), format!("{number}\n")).unwrap();
    };
    let node = root.path().join("dev/nvme1n1");
    let opened = |gives: Option<(u64, bool)>| {
        let node = node.clone();
        move |path: &Path| {
            assert_eq!(path, node, "the open is of the node the tool is handed");
            gives
        }
    };
    let check = |gives| node_of(&host, (serial, "nvme1n1"), &opened(gives));
    let refusal = "KESTRIKE_CELL_DEVICE: the node at the device's name is no block device of the volume the probe read";
    let other = libc::makedev(259, 2);
    named("259:1");
    shows("259:1", serial);
    shows("259:2", serial);
    assert_eq!(
        check(Some((NODE, true))),
        Ok(NODE),
        "the probed volume's node"
    );
    assert_eq!(
        check(Some((other, true))).unwrap_err(),
        refusal,
        "a node of another number than the name's"
    );
    assert_eq!(
        check(Some((NODE, false))).unwrap_err(),
        refusal,
        "no block device"
    );
    assert_eq!(
        check(None).unwrap_err(),
        refusal,
        "a name that does not open"
    );
    let refused = Err(refusal.to_owned());
    for (text, why) in [
        (format!(" {serial}\n"), "a leading space"),
        (format!("\t{serial}\n"), "a leading tab"),
        (format!("{serial}\t\n"), "a trailing tab"),
        (format!("{serial}\n\n"), "a second line feed"),
    ] {
        shows_as("259:1", &text);
        assert_eq!(check(Some((NODE, true))), refused, "{why}");
    }
    shows_as("259:1", &format!("{serial:<24}\n"));
    assert_eq!(
        check(Some((NODE, true))),
        Ok(NODE),
        "the serial padded with spaces ahead of one line feed"
    );
    shows("259:1", "vol0000000000000000");
    assert_eq!(
        check(Some((NODE, true))).unwrap_err(),
        refusal,
        "a number that shows another volume's serial"
    );
    named("259:2");
    assert_eq!(
        check(Some((other, true))),
        Ok(other),
        "the volume under its new number"
    );
}

/// `serial_shown` requires a sysfs filesystem when the supplied root is a mount root. A rooted host may supply a `sys` directory within another filesystem; attributes must stay on that directory's mount.
#[test]
fn the_serial_s_read_takes_a_bounded_regular_file_on_the_mount_of_the_host_s_sysfs() {
    use super::cell_form::serial_shown;
    // The kernel fixes the `possible` CPU set at boot.
    let possible = Path::new("/sys/devices/system/cpu/possible");
    let text = std::fs::read_to_string(possible).unwrap();
    let (real, version) = (Path::new("/sys"), Path::new("/proc/version"));
    assert!(text.ends_with('\n') && std::fs::read(version).is_ok());
    assert_eq!(
        serial_shown(real, possible).as_deref(),
        text.strip_suffix('\n')
    );
    assert_eq!(serial_shown(real, version), None, "another mount");
    let other = serial_shown(Path::new("/proc"), version);
    assert_eq!(other, None, "a mount's root that is no sysfs");
    let root = Dir::new();
    let sys = root.path().join("sys");
    let at = |name: &str| sys.join(name);
    std::fs::create_dir_all(at("dir")).unwrap();
    std::fs::write(at("whole"), "a".repeat(4095) + "\n").unwrap();
    std::fs::write(at("long"), "a".repeat(4096) + "\n").unwrap();
    std::fs::write(at("bytes"), [0xff, b'\n']).unwrap();
    std::os::unix::fs::symlink(at("whole"), at("link")).unwrap();
    std::os::unix::fs::symlink("/sys/devices/system/cpu", at("away")).unwrap();
    assert_eq!(serial_shown(&sys, &at("whole")), Some("a".repeat(4095)));
    assert!(std::fs::read(at("away/online")).is_ok(), "premise");
    for refused in ["long", "bytes", "link", "dir", "absent", "away/online"] {
        assert_eq!(serial_shown(&sys, &at(refused)), None, "{refused}");
    }
    assert_eq!(serial_shown(&at("absent"), &at("whole")), None);
}

/// The node's check reads no byte of the volume: the source of the characterization names neither the cell's read of an unrecorded volume, which reads the node's first block, nor a positioned read, nor the flag of a direct open. The check's own open returns the attributes of its descriptor and nothing else, which its type holds.
#[test]
fn the_node_s_check_reads_no_byte_of_the_volume() {
    let source = include_str!("characterize.rs");
    for read in ["unrecorded_read", "read_at", "O_DIRECT", "kernel_read"] {
        assert!(!source.contains(read), "{read}");
    }
    let opened: fn(&Path) -> Option<(u64, bool)> = node_opened;
    assert_eq!(opened(Path::new("/nonexistent/node")), None);
}

/// A receipt is held to the invocation this run handed `fio-run`. A stand-in `fio-run` ends with exit 0 and leaves an output and a receipt whose digests agree with each other, with the workload and with the saved job text, and whose device is a block device of the probed number; where that receipt names another cycle's output, another cycle's job text, another program as fio or another path as the device, it is a receipt of another invocation: the run ends with exit 1 and no line, the judge is not started, and the mark leaves, since the end of `fio-run` was read. The receipt that names what the run handed prints the eight lines.
#[test]
fn a_receipt_of_another_invocation_ends_the_run_ahead_of_the_judge() {
    let template = StandIn::whole().receipt.expect("a receipt");
    let invocation =
        "the receipt names another fio, output or job text than this run handed fio-run";
    let device = "the receipt names another device than the block node of the probed volume";
    let rows = [
        (
            "--output=@OUTPUT@",
            "--output=@OUTPUT@.older",
            Some(invocation),
        ),
        ("\"@JOB@\"]", "\"@JOB@.older\"]", Some(invocation)),
        ("[\"@FIO@\"", "[\"@FIO@.other\"", Some(invocation)),
        ("\"--size=1\", ", "", Some(invocation)),
        (
            "\"path\": \"@DEVICE@\"",
            "\"path\": \"@DEVICE@p1\"",
            Some(device),
        ),
        ("@FIO@", "@FIO@", None),
    ];
    for (stood, stands, cut) in rows {
        assert!(template.contains(stood), "{stood}");
        let state = Dir::new();
        let inputs = characterizing(state.path());
        let tool = StandIn {
            receipt: Some(template.replacen(stood, stands, 1)),
            ..StandIn::whole()
        };
        let ended = ended(&inputs, &tool);
        let started = words(state.path());
        assert_eq!(ended.record["cut"], json!(cut), "{stands}");
        assert!(!state.path().join(MARK).exists(), "{stands}: the mark left");
        match cut {
            Some(_) => {
                assert_eq!((ended.exit, ended.measures.len()), (1, 0), "{stands}");
                assert_eq!(started.len(), 1, "{stands}: no judge: {started:?}");
                assert_eq!(ended.record["raw"]["lines"], Value::Null, "{stands}");
            }
            None => assert_eq!((ended.exit, ended.measures.len()), (0, 8)),
        }
    }
}

/// The node is held to the probed volume again behind `fio-run`, ahead of the judge. A stand-in `fio-run` ends with exit 0 and a receipt of the probed number; where the check behind it then gives another number, as a name that the kernel gave another volume during the run would, and where it refuses the node, as a name that shows another serial under the same number would, the run ends with exit 1 and no line, the judge is not started, and the mark leaves, since the end of `fio-run` was read. With the check giving the number of the run's start the same stand-in prints the eight lines. Two rows hand the run the node's own check, `node_of`, over a host that shows the receipt's number under the name and under an open of that number: where the serial under that number is the probe's behind a leading space the run ends as refused, and where it is the probe's padded with spaces ahead of one line feed the run prints the eight lines. Each run is stated the serial those rows check, and a run that prints its lines names that serial in `RECORD`'s `device.serial`.
#[test]
fn a_node_that_shows_another_volume_behind_fio_run_ends_the_run_ahead_of_the_judge() {
    const SERIAL: &str = "vol0123456789abcdef";
    let another = || Ok(NODE + 1);
    let refused = || {
        Err("KESTRIKE_CELL_DEVICE: the node at the device's name is no block device of the volume the probe read".to_owned())
    };
    let showing = |text: &str| {
        let root = Dir::new();
        let sys = root.path().join("sys");
        let device = sys.join("dev/block/259:1/device");
        std::fs::create_dir_all(&device).unwrap();
        std::fs::create_dir_all(sys.join("block/nvme1n1")).unwrap();
        std::fs::write(sys.join("block/nvme1n1/dev"), "259:1\n").unwrap();
        std::fs::write(device.join("serial"), text).unwrap();
        (Host::rooted(root.path(), INSTANCE, BOOT), root)
    };
    let held = |host: &Host| node_of(host, (SERIAL, "nvme1n1"), &|_| Some((NODE, true)));
    let hosts = (
        showing(&format!(" {SERIAL}\n")),
        showing(&format!("{SERIAL:<24}\n")),
    );
    let (spaced, padded) = (|| held(&hosts.0.0), || held(&hosts.1.0));
    type Check<'c> = &'c dyn Fn() -> Result<u64, String>;
    let rows: [(Check<'_>, Option<&str>); 5] = [
        (
            &another,
            Some("the node at the device's name shows another device number behind fio-run"),
        ),
        (
            &refused,
            Some(
                "KESTRIKE_CELL_DEVICE: the node at the device's name is no block device of the volume the probe read, behind fio-run",
            ),
        ),
        (&same_node, None),
        (
            &spaced,
            Some(
                "KESTRIKE_CELL_DEVICE: the node at the device's name is no block device of the volume the probe read, behind fio-run",
            ),
        ),
        (&padded, None),
    ];
    for (node, cut) in rows {
        let state = Dir::new();
        let inputs = characterizing(state.path());
        let fio = StandIn::whole().written(&inputs);
        let (tools, digest) = (tools(), fio_sha256());
        let limit_us = clock_us().unwrap() + 600_000_000;
        let run = Raw {
            node,
            ..raw(&inputs, &tools, (&fio, &digest), limit_us)
        };
        let probed = Stated {
            serial: SERIAL,
            ..stated()
        };
        let ended = run
            .marked(&probed, &mut clock_us, &loaded)
            .expect("the mark");
        let started = words(state.path());
        assert_eq!(ended.record["cut"], json!(cut), "{}", ended.record);
        assert_eq!(ended.record["unstopped"], Value::Null, "a proven end");
        assert!(!state.path().join(MARK).exists(), "the mark left");
        match cut {
            Some(_) => {
                assert_eq!((ended.exit, ended.measures.len()), (1, 0));
                assert_eq!(started.len(), 1, "the judge is not started: {started:?}");
                assert_eq!(ended.record["raw"]["lines"], Value::Null);
            }
            None => {
                assert_eq!((ended.exit, ended.measures.len()), (0, 8));
                assert_eq!(started.len(), 2, "both tools ran: {started:?}");
                let named = &ended.record["device"]["serial"];
                assert_eq!(named, &json!(SERIAL), "the volume the check read");
            }
        }
    }
}

/// A writer that outlives `fio-run` meets a refused probe. A stand-in `fio-run` starts a child that lives on and then stalls; the runner ends the tools program at the limit, the child still lives behind the run, and the next run of the same state directory is refused by the mark, in the cell's words on an unproven stop, with no tool started.
#[test]
fn a_writer_that_outlives_fio_run_leaves_the_next_run_refused_by_the_mark() {
    use std::io::{BufRead, Write};
    let (state, gates) = (Dir::new(), Dir::new());
    let inputs = characterizing(state.path());
    let fio = StandIn::whole().written(&inputs);
    let child = state.path().join("child");
    let at = |name: &str| gates.path().join(name);
    // The case keeps `stall`'s writer open so the tools program blocks on the empty FIFO. The child reads probes from `gate` and gets EOF when the case drops the writer on return or unwind.
    let (mut gate, _stalled) = (held_fifo(&at("gate")), held_fifo(&at("stall")));
    // The child holds the sole writer for `answers`, so the case reads EOF after the child exits and the case consumes any buffered answers.
    let answers = {
        let _both = held_fifo(&at("answers"));
        std::fs::File::open(at("answers")).expect("the reading end of the answers")
    };
    let mut answers = std::io::BufReader::new(answers);
    let answering = quoted(&at("answers"));
    let living = format!(
        "  fio-run) ( {}; exec 3<> {answering} 5> {answering} 3>&- || exit 1; echo ready > {}; while read -r word <&4; do echo \"$word\" >&5; done ) & {}",
        reading(&at("gate")),
        quoted(&child),
        stalled_on(&at("stall"))
    );
    let script = std::fs::read_to_string(&inputs.top).unwrap();
    let stalled = script.replacen("  fio-run)", &living, 1);
    assert_ne!(stalled, script);
    std::fs::write(&inputs.top, stalled).unwrap();
    let (tools, digest) = (tools(), fio_sha256());
    let first = clock_us().unwrap();
    let run = raw(&inputs, &tools, (&fio, &digest), first + 600_000_000);
    let asked = std::time::Instant::now();
    let overran = std::cell::Cell::new(false);
    // The clock gives one reading inside the limit until the child has written `child`, and a reading past the limit from then on. Without `child` after 120 seconds it also passes the limit and sets `overran`, which fails the case.
    let mut clock = || match std::fs::read_to_string(&child) {
        Ok(ready) if ready.ends_with('\n') => Some(u64::MAX),
        _ if asked.elapsed() >= std::time::Duration::from_secs(120) => {
            overran.set(true);
            Some(u64::MAX)
        }
        _ => Some(first),
    };
    let ended = run
        .marked(&stated(), &mut clock, &loaded)
        .expect("the mark");
    assert!(!overran.get(), "the child of fio-run wrote no `child`");
    assert_eq!((ended.exit, ended.measures.len()), (1, 0));
    assert_eq!(
        ended.record["cut"], "cell-raw: unfinished at the limit",
        "the runner stopped a tool that still ran"
    );
    assert!(ended.record["unstopped"].is_string(), "{}", ended.record);
    let kept = || std::fs::read_to_string(state.path().join(MARK)).ok();
    assert_eq!(kept().as_deref(), Some(BOOT), "the mark stays");
    // The child echoes each line of the gate to the answers, so an echo shows that the child still runs.
    let mut answered = |word: &str| {
        let asked = gate.write_all(format!("{word}\n").as_bytes());
        asked.expect("a line to the gate");
        let mut answer = String::new();
        let read = answers.read_line(&mut answer);
        read.expect("a read of the answers");
        answer
    };
    assert_eq!(
        answered("behind the kill"),
        "behind the kill\n",
        "the child of fio-run outlived the runner's kill"
    );
    let again = run.marked(&stated(), &mut clock_us, &loaded);
    let Err(refused) = again else {
        panic!("the mark admitted a run beside a living writer");
    };
    assert_eq!(
        refused,
        "KESTRIKE_CELL_DEVICE: a driver's stop was unproven in this boot: reboot the host before the next bind"
    );
    assert_eq!(words(state.path()).len(), 1, "no tool started");
    assert_eq!(kept().as_deref(), Some(BOOT), "the mark stays");
    assert_eq!(
        answered("behind the refusal"),
        "behind the refusal\n",
        "the child of fio-run lived through the refused run"
    );
}
