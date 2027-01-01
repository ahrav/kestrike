//! The measure case with no cell: what its entry refuses, how it enters and leaves its state directory, and the end of a
//! run over a stand-in for the tools.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::super::cell::binding::{BOOT, Binder, Host, INSTANCE, OwnerLock, held_state};
use super::super::cell::inputs::{Inputs, USAGE};
use super::super::cell::measure::{Stopped, Untenured, finished_held};
use super::super::cell::measure_tests::{on_low_cpus, variables};
use super::super::cell::owner::{Cut, cpus_of};
use super::super::cell::record::{Ended, RECORD, Released, SAMPLES};
use super::super::cell::samples::Samples;
use super::super::cell::tape::Header;
use super::super::cell::tools::{Tools, sha256_of};
use super::super::io2::admission::Io2;
use super::super::io2::tenure_tests::{Dir, names};
use super::bound::Asked;
use super::bound_tests::{PACE_NS, over_the_rig, small};
use super::hit::Left;
use super::measure::{
    Behind, End, Entered, Entry, SERIAL, Stated, entered, mapped, probe, retaken, targeted, vacant,
};
use super::sizing::Plan;
use super::span_tests::spanned;
use super::tenure_tests::shape;
use crate::storage::CpuSet;
use crate::storage::owner_fixture::TestPlatform;

/// The serial of the volume that [`shown`] shows, and another volume's.
const OWN: &str = "vol0123456789abcdef0";
const ANOTHER: &str = "vol0123456789abcdef1";

/// The user of the case's own process, which owns the directories that it makes.
fn user() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").unwrap().uid()
}

/// The inputs of a run of `class` over the state directory `state`, whose files stand there as well.
fn inputs(state: &Path, class: &str) -> Inputs {
    let within = |name: &str| state.join(name).to_str().unwrap().to_owned();
    let mut given = HashMap::from([
        ("KESTRIKE_CELL_RUN", "made-run-1".to_owned()),
        ("KESTRIKE_CELL_CYCLE", "1".to_owned()),
        ("KESTRIKE_CELL_DEVICE", "/dev/nvme1n1".to_owned()),
        ("KESTRIKE_CELL_BYTES", (1_u64 << 30).to_string()),
        ("KESTRIKE_CELL_STATE", state.to_str().unwrap().to_owned()),
        ("KESTRIKE_CELL_LIMIT_S", "600".to_owned()),
        ("KESTRIKE_CELL_WC_MANIFEST", within("wc-manifest")),
        ("KESTRIKE_CELL_WORKLOAD", within("workload.json")),
        ("KESTRIKE_CELL_SEED", "5".to_owned()),
        ("KESTRIKE_CELL_COMMIT", "0123456789".repeat(4)),
        ("KESTRIKE_CELL_TOOLS", within("sh")),
        ("KESTRIKE_CELL_TOP", within("top")),
        ("KESTRIKE_CELL_CLASS", class.to_owned()),
    ]);
    if class == "candidate" {
        given.insert("KESTRIKE_CELL_TARGETS", within("targets.json"));
    }
    Inputs::read(&|name| given.get(name).map(OsString::from)).unwrap()
}

/// Makes `host` show an EBS volume of the serial [`OWN`] on its kernel node `nvme1n1`, as the cell's probe reads one.
fn shown(host: &Host) {
    let written = |path: PathBuf, text: &str| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let function = host.sys().join("bus/pci/devices/0000:00:1f.0");
    written(function.join("vendor"), "0x1d0f\n");
    written(function.join("device"), "0x8061\n");
    let class = host.sys().join("class/nvme/nvme1");
    written(class.join("serial"), &format!("{OWN}\n"));
    written(class.join("model"), "Amazon Elastic Block Store\n");
    std::os::unix::fs::symlink(&function, class.join("device")).unwrap();
    let namespace = class.join("nvme1n1");
    written(namespace.join("nsid"), "1\n");
    written(namespace.join("size"), "134217728\n");
    written(namespace.join("queue/logical_block_size"), "512\n");
    let node = host.sys().join("block/nvme1n1/device/serial");
    written(node, &format!("{OWN}\n"));
}

/// Asks `ask` again while it answers nothing, for ten seconds at most: a child process that another case starts keeps an
/// inherited copy of a lock's descriptor until its own exec.
fn once_free<T>(mut ask: impl FnMut() -> Option<T>) -> Option<T> {
    let begun = Instant::now();
    loop {
        let answer = ask();
        if answer.is_some() || begun.elapsed() > Duration::from_secs(10) {
            return answer;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// A run starts where its host holds a page of 2 MiB free for each that the two arenas map, a page begun counted whole
/// and each arena rounded by itself: 70 for 146,800,640 bytes and 1 for one byte, and 2 and 2 for two arenas of 3 MiB,
/// whose sum would round to 3. One page fewer refuses the run by both figures, and so does a count that did not read,
/// and a share of the cell's pages that the two arenas pass. The run's tenure states its two arenas for that check: the
/// plan's, which maps no page in this tree, and the stand's, which is the arena that the rig holds.
#[test]
fn a_run_whose_host_cannot_map_both_arenas_is_refused_by_both_figures() {
    let arenas = [146_800_640, 1];
    let figures = json!({"asked": 71, "free": 71, "plan": 70, "stand": 1, "share": null});
    assert_eq!(mapped(arenas, None, Some(71)), Ok(figures));
    let short = "hugepages: 70 free pages of 2 MiB, fewer than the 71 that the plan's arena and the stand's map";
    assert_eq!(mapped(arenas, None, Some(70)), Err(short.to_owned()));
    let unread = "hugepages: the host's count of free pages of 2 MiB does not read";
    assert_eq!(mapped(arenas, None, None), Err(unread.to_owned()));
    let apart = json!({"asked": 4, "free": 4, "plan": 2, "stand": 2, "share": 4});
    assert_eq!(mapped([3 << 20, 3 << 20], Some(4), Some(4)), Ok(apart));
    assert!(mapped([3 << 20, 3 << 20], None, Some(3)).is_err());
    let above =
        "hugepages: the plan's arena and the stand's map 4 pages of 2 MiB, above the share of 3";
    assert_eq!(
        mapped([3 << 20, 3 << 20], Some(3), Some(9)),
        Err(above.to_owned())
    );
    let (cell, tape) = small();
    let asked = Asked::of(&cell, &tape).unwrap();
    let held = asked.shape.arena(TestPlatform::heap(4096));
    let stand = held.config().backing_len();
    assert_eq!(asked.arenas(), Ok([0, stand]));
    assert!(stand > 0);
}

/// A run that names no serial is refused by the variable's name, and it asked for no other variable by then: so it read no
/// file, took no lock and wrote nothing. The refusal says why the variable is asked.
#[test]
fn a_run_that_names_no_serial_is_refused_ahead_of_every_other_read() {
    let asked = RefCell::new(Vec::new());
    let var = |name: &str| {
        asked.borrow_mut().push(name.to_owned());
        None
    };
    let refused = Entry::read(&var).err().unwrap();
    let why = "KESTRIKE_CELL_ADMITTED_SERIAL: unset, and this run writes the volume at KESTRIKE_CELL_DEVICE";
    assert!(refused.starts_with(why), "{refused}");
    assert_eq!(asked.into_inner(), [SERIAL]);
}

/// A run that gives a value to a variable that the entry has no use for is refused by that variable's name. The names are
/// the cell's own: every variable that the cell's usage text states is either one of the sixteen that the entry takes,
/// written here by hand, or refused. The eight that this tree's cell states beside them are written here as well, the
/// end's `KESTRIKE_CELL_ENDS` and the fills' `KESTRIKE_CELL_FILLS_IN_FLIGHT` among them. An entry that holds a list of
/// its own, which misses a control of the cell or spells one otherwise, lets that control's request pass unhonored,
/// and fails here.
#[test]
fn a_run_that_sets_a_variable_which_the_entry_takes_no_value_of_is_refused() {
    let refused_by = |name: &str| {
        let var = |asked: &str| [SERIAL, name].contains(&asked).then(|| OWN.into());
        let refused = Entry::read(&var).err().unwrap();
        refused == format!("{name}: this entry takes no value of it")
    };
    for name in [
        "KESTRIKE_CELL_STEP",
        "KESTRIKE_CELL_SHAPE",
        "KESTRIKE_CELL_ENDS",
        "KESTRIKE_CELL_COMPARE",
        "KESTRIKE_CELL_CLOCK",
        "KESTRIKE_CELL_FILLS_IN_FLIGHT",
        "KESTRIKE_CELL_VOLUME_IOPS",
        "KESTRIKE_CELL_VOLUME_BYTES_PER_SEC",
    ] {
        assert!(refused_by(name), "{name}");
    }
    let taken = [
        "ADMITTED_SERIAL",
        "BYTES",
        "CLASS",
        "COMMIT",
        "CYCLE",
        "DEVICE",
        "HUGEPAGES",
        "LIMIT_S",
        "RUN",
        "SEED",
        "STATE",
        "TARGETS",
        "TOOLS",
        "TOP",
        "WC_MANIFEST",
        "WORKLOAD",
    ];
    let word =
        |letter: char| letter.is_ascii_uppercase() || letter.is_ascii_digit() || letter == '_';
    let stated = USAGE.split(|letter| !word(letter));
    let mut seen = 0;
    for name in stated.filter(|name| name.len() > "KESTRIKE_CELL_".len()) {
        let Some(short) = name.strip_prefix("KESTRIKE_CELL_") else {
            continue;
        };
        assert_eq!(refused_by(name), !taken.contains(&short), "{name}");
        seen += 1;
    }
    assert!(seen >= 24, "{seen} names in the cell's usage text");
    // A name that no text of the cell states asks for nothing, and is no refusal's.
    assert!(!refused_by("KESTRIKE_CELL_END"));
}

/// The entry admits the volume whose serial the caller named. Another volume's serial refuses the run inside the
/// admission's probe, ahead of the identity record: the directory holds the two locks and nothing that states a run.
/// The probe is the entry's own, the one that the command hands the admission, so a command that probes with no serial
/// fails here.
#[test]
fn a_volume_of_another_serial_than_the_caller_named_is_refused_ahead_of_the_run_s_identity() {
    let another = format!(
        "KESTRIKE_CELL_DEVICE: the volume's serial reads \"{OWN}\", and KESTRIKE_CELL_ADMITTED_SERIAL names another"
    );
    for (serial, admits) in [(ANOTHER, Err(another)), (OWN, Ok(()))] {
        let (root, state) = (Dir::new(), Dir::new());
        let host = Host::rooted(root.path(), INSTANCE, BOOT);
        shown(&host);
        let steps = Io2::over(Binder::new(host, state.path().to_owned()));
        let inputs = inputs(state.path(), "baseline");
        let entry = entered(&inputs.base(), user(), probe(serial, &inputs, &steps)).map(drop);
        assert_eq!(entry, admits, "{serial}");
        let left = names(state.path());
        let identity = left.iter().any(|name| name == "cell-identity");
        assert_eq!(identity, admits.is_ok(), "{serial}: {left:?}");
    }
}

/// A candidate's run is admitted where the targets file holds the measure's own row beside others, and refused where it
/// holds none, where it is another kind's, and where it does not read.
#[test]
fn a_candidate_s_targets_file_holds_the_measure_s_own_row_or_refuses_the_run() {
    let row = |id: &str| json!({"id": id, "measure": "below", "value": 1.5});
    let file = |kind: &str, ids: &[&str]| {
        let rows: Vec<Value> = ids.iter().map(|id| row(id)).collect();
        json!({"kind": kind, "targets": rows}).to_string()
    };
    let (own, sealed) = ("io2.hit-latency-p99-duties-capture", "io2.hit-latency-p99");
    assert_eq!(
        targeted(file("io2", &[sealed, own]).as_bytes(), "io2"),
        Ok(())
    );
    let absent = format!(
        "KESTRIKE_CELL_TARGETS: no row {own}: a candidate's run prints no id ahead of its append"
    );
    assert_eq!(
        targeted(file("io2", &[sealed]).as_bytes(), "io2"),
        Err(absent.clone())
    );
    let other = file("ebs", &["ebs.hit-latency-p99-duties-capture"]);
    assert_eq!(targeted(other.as_bytes(), "io2"), Err(absent));
    let unread = targeted(b"[]", "io2").unwrap_err();
    assert!(unread.starts_with("KESTRIKE_CELL_TARGETS: "), "{unread}");
}

/// Enters `state` for a run of a device that no probe reads.
fn entering(state: &Path) -> Result<Entered, String> {
    use super::super::cell::measure::Device;
    use super::super::cell::record::Binding;
    let device = Device {
        serial: OWN.to_owned(),
        namespace: "nvme1n1".to_owned(),
        size: (1 << 30) + 4096,
        step: Binding::Bind,
        bound: None,
        resolved: None,
        boot: BOOT.to_owned(),
    };
    entered(&inputs(state, "baseline").base(), user(), |_| Ok(device))
}

/// A run holds its directory to its end: a second run is refused while the first one's guard stands, with nothing
/// changed. Behind its tenure the run takes the owner lock again only where the directory's name still leads to the
/// guarded one, and it publishes under a lock only where the directory states the run and holds none of its outputs.
#[test]
fn a_run_publishes_only_in_the_directory_it_entered_which_no_second_run_enters_meanwhile() {
    let state = Dir::new();
    let run = entering(state.path()).unwrap();
    let held = names(state.path());
    let second = entering(state.path()).err();
    let busy = "KESTRIKE_CELL_STATE: another run of this entry holds the state directory";
    assert_eq!(second.as_deref(), Some(busy));
    assert_eq!(names(state.path()), held);
    drop(run.admitted.lock);
    let lock = once_free(|| retaken(state.path(), &run.guard)).expect("the lock taken again");
    assert!(vacant(&lock, &run.line), "{held:?}");
    assert!(!vacant(
        &lock,
        &run.line.replace("made-run-1", "made-run-2")
    ));
    for name in [RECORD, SAMPLES] {
        std::fs::write(state.path().join(name), "another's").unwrap();
        assert!(!vacant(&lock, &run.line), "{name}");
        std::fs::remove_file(state.path().join(name)).unwrap();
    }
    drop(lock);
    let aside = state.path().with_extension("aside");
    std::fs::rename(state.path(), &aside).unwrap();
    let gone = retaken(state.path(), &run.guard).is_none();
    // Another directory at the name, which states the same run: a lock of it is none of the directory that the run
    // entered, and nothing in it is touched.
    std::fs::create_dir(state.path()).unwrap();
    let sentinels = [
        ("cell-identity", run.line.as_str()),
        ("sentinel", "another's"),
    ];
    for (name, text) in sentinels {
        std::fs::write(state.path().join(name), text).unwrap();
    }
    let replaced = retaken(state.path(), &run.guard).is_none();
    let mut kept = names(state.path());
    kept.sort();
    for (name, text) in sentinels {
        let held = std::fs::read_to_string(state.path().join(name)).unwrap();
        assert_eq!(held, text, "{name}");
        std::fs::remove_file(state.path().join(name)).unwrap();
    }
    std::fs::remove_dir(state.path()).unwrap();
    std::fs::rename(&aside, state.path()).unwrap();
    assert!(gone, "a lock of a directory that its name does not lead to");
    assert!(replaced, "a lock of another directory at the name");
    assert_eq!(kept, ["cell-identity", "sentinel"]);
}

/// The release runs behind each end of a tenure whose driver's stop is proven, a refused one and one whose teardown left
/// something undone among them, so the volume goes back to the kernel's driver. Behind an unproven stop it does not run,
/// and the run states that it keeps the lock.
#[test]
fn the_volume_is_released_behind_every_end_but_an_unproven_stop() {
    let cut = || Err("recover: refused; connect: refused".to_owned());
    let stopped = |stopped| Ok((cut(), stopped));
    let undone = || "environment".to_owned();
    for (ran, asks, teardown) in [
        (stopped(Stopped::Clean), 1, false),
        (stopped(Stopped::Unfinished(undone())), 1, true),
        (stopped(Stopped::Unproven(undone())), 0, true),
        (Err(Untenured::refused(undone())), 1, false),
        (Err(Untenured::marked(undone())), 0, false),
    ] {
        let (stated, released) = (
            format!("{:?}", ran.as_ref().map(|(_, stopped)| stopped)),
            Cell::new(0),
        );
        let behind = Behind::of(ran, || {
            released.set(released.get() + 1);
            Ok("ok".to_owned())
        });
        assert_eq!(released.get(), asks, "{stated}");
        assert_eq!(behind.released.is_ok(), asks == 1, "{stated}");
        assert_eq!(behind.unstopped, asks == 0, "{stated}");
        assert_eq!(behind.teardown.is_some(), teardown, "{stated}");
    }
}

/// The lines of the kind's judge over a samples file of the hit span, the ones of its empty phases among them.
const JUDGED: [&str; 3] = [
    r#"MEASURE {"target": "io2.hit-latency-p50", "value": 0.400, "low": 0.400, "high": 0.400}"#,
    r#"MEASURE {"target": "io2.hit-latency-p99", "value": 0.713, "low": 0.700, "high": 0.730}"#,
    r#"MEASURE {"target": "io2.first-recovered-hit", "value": 60.000, "low": 60.000, "high": 60.000}"#,
];

/// A state directory of a run, with a shell in the place of the tools binary and a script in the place of the checkout
/// that it runs on. The script writes its arguments to `words` and the bytes of the samples to `read`.
struct Stand {
    state: Dir,
    lock: OwnerLock,
    inputs: Inputs,
    tools: Result<Tools, String>,
}

impl Stand {
    /// A stand whose judge prints `lines` and exits with `status`.
    fn new(class: &str, lines: &[&str], status: i32) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let state = Dir::new();
        let inputs = inputs(state.path(), class);
        std::fs::copy("/bin/sh", &inputs.tools).unwrap();
        std::fs::set_permissions(&inputs.tools, PermissionsExt::from_mode(0o755)).unwrap();
        let at = |name: &str| format!("'{}'", state.path().join(name).display());
        let printed: String = lines.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(state.path().join("printed"), printed).unwrap();
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\ncat \"$6\" > {}\ncat {}\nexit {status}\n",
            at("words"),
            at("read"),
            at("printed"),
        );
        std::fs::write(&inputs.top, script).unwrap();
        let lock = OwnerLock::acquire(state.path()).unwrap();
        let tools = Tools::pinned(&inputs.tools).map_err(|refused| format!("{refused:?}"));
        Self {
            state,
            lock,
            inputs,
            tools,
        }
    }

    fn end(&self, publishing: bool, limit_us: u64) -> End<'_> {
        End {
            inputs: &self.inputs,
            kind: "io2",
            tools: &self.tools,
            publishing: publishing.then_some(&self.lock),
            limit_us,
        }
    }

    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.state.path().join(name)).ok()
    }
}

fn stated() -> Stated {
    Stated {
        executable_sha256: "e".repeat(64),
        workload_sha256: "0".repeat(64),
        manifest_sha256: Some("c".repeat(64)),
        targets_sha256: None,
        load_start: Some("0.10 0.20 0.30".to_owned()),
        cpus: cpus_of(Ok(CpuSet::from_cpus(&[0, 1, 2]).unwrap()), Ok(5)).unwrap(),
        hugepages: None,
    }
}

/// The end of the clock that a run's end reads, far behind the case.
const LATE_US: u64 = u64::MAX;

/// A run whose span the module played over the simulated rig ends with exit 0, its two lines and its `RECORD`. Ahead of the
/// two stand the time between the marks of the load's phase, which is the samples file's, with the end of the load's
/// last fill inside it, and the longest time that the storage's answers showed one
/// capture, which its paced writes take. The judge
/// runs once, over the workload file and the bytes that the run published as its samples, and is handed no targets file
/// in a candidate's run. The row's line holds the judge's figures under the row's own id, and no other line of the judge
/// is printed. `RECORD` states the samples' digest, the passes planned, the capture named last and the pace. The samples are the run's
/// own: their header and `RECORD` state one run, kind, seed and workload. The judge here is a stand-in that prints its
/// lines whatever it reads, so this case holds nothing of what the tools' judge takes.
#[test]
fn a_run_over_the_rig_ends_with_its_row_and_its_record_by_one_judge_run() {
    let (cell, tape) = small();
    let mut asked = Asked::of(&cell, &tape).unwrap();
    asked.plan.paced_unit_ns = PACE_NS;
    let stand = Stand::new("candidate", &JUDGED, 0);
    // The samples are the run's own: their header states the stand's run and the tape's workload.
    asked.run = &stand.inputs.run;
    let left = over_the_rig(&asked);
    let (used, plan) = (left.used, asked.plan.clone());
    let behind = Behind::of(Ok((Ok((left, plan.clone())), Stopped::Clean)), whole);
    let stated = Stated {
        workload_sha256: tape.header().workload_sha256.clone(),
        ..stated()
    };
    let ended = stand.end(true, LATE_US).ended(behind, stated);
    let samples = stand.read(SAMPLES).unwrap();
    assert_eq!(stand.read("read").as_ref(), Some(&samples));
    let words = stand.read("words").unwrap();
    let workload = stand.inputs.workload.display();
    let asks = format!("measure-judge samples --workload {workload} --samples /proc/");
    assert!(
        words.starts_with(&asks) && words.lines().count() == 1,
        "{words}"
    );
    assert_eq!(words.split_whitespace().count(), 6, "{words}");
    let mut printed = Vec::new();
    let inputs = &stand.inputs;
    let exit = finished_held(inputs, ended.clone(), true, &mut printed, || ());
    let printed = String::from_utf8(printed).unwrap();
    let lines: Vec<&str> = printed.lines().filter(|line| !line.is_empty()).collect();
    let [load, pass, row, beside, record] = lines[..] else {
        panic!("{printed}");
    };
    let line = r#"MEASURE {"target": "io2.hit-latency-p99-duties-capture", "value": 0.713, "low": 0.700, "high": 0.730, "members": "#;
    assert!(row.starts_with(line), "{row}");
    let span = r#"SPAN {"target": "io2.hit-latency-p99-duties-capture", "in_flight_percent": "#;
    assert!(beside.starts_with(span), "{beside}");
    let record: Value = serde_json::from_str(record.strip_prefix("RECORD ").unwrap()).unwrap();
    assert_eq!((exit, &record["exit"]), (0, &json!(0)));
    let length = |line: &str, tag: &str, name: &str| {
        let text = line.strip_prefix(tag).unwrap_or_else(|| panic!("{line}"));
        serde_json::from_str::<Value>(text).unwrap()[name]
            .as_u64()
            .unwrap()
    };
    let load_us = length(load, "LOAD ", "load_phase_us");
    let fills_us = length(load, "LOAD ", "fills_ended_us");
    let edges = ["begin_us", "end_us"].map(|edge| {
        let lines = samples.lines().map(serde_json::from_str::<Value>);
        let mut held = lines
            .map_while(Result::ok)
            .filter(|line| line["phase"] == "load");
        held.find_map(|line| line[edge].as_u64()).unwrap()
    });
    assert_eq!(load_us, edges[1] - edges[0]);
    // The last fill ended inside the load's phase, and the phase closed at a reading behind that end.
    assert!(
        0 < fills_us && fills_us <= load_us,
        "{fills_us} of {load_us}"
    );
    // The checkpoint of 130 objects takes one unit and four of 41 entries, and a pace stands ahead of each but the first.
    // The answers showed one capture for those four paces or longer. The case sets no upper end, which a helper or a
    // lane that the host holds back would pass: the witness's own cases hold the figure to the longest of its captures,
    // on a time line of theirs.
    let paced_us = 4 * PACE_NS / 1_000;
    let pass_us = length(pass, "SHOWN ", "capture_shown_us");
    assert!(pass_us >= paced_us, "{pass_us} of {paced_us}");
    let published: Value = serde_json::from_str(&stand.read(RECORD).unwrap()).unwrap();
    assert_eq!(published, record);
    let spanned = &record["duties"]["spans"][0];
    assert_eq!(spanned["selected"], true);
    assert_eq!(spanned["load"]["phase_us"], load_us);
    assert_eq!(spanned["load"]["fills_ended_us"], fills_us);
    assert_eq!(spanned["flight"]["capture_shown_us"], pass_us);
    assert_eq!(spanned["samples_sha256"], sha256_of(samples.as_bytes()));
    let working = &record["duties"]["working"];
    assert_eq!(working["passes_planned"], plan.layout.slots);
    assert_eq!(working["last_named_capture"], used);
    assert_eq!(working.get("passes_used"), None);
    // A span opens at the second of two namings, and a naming stands behind its close: the capture named last is the
    // third or a later one behind the captures that the span's own reads count.
    let adopted = spanned["flight"]["adopted"].as_u64().unwrap();
    assert!(
        u64::from(used) >= adopted + 3,
        "capture {used} of {adopted}"
    );
    let paced = &working["capture_policy"]["paced_unit_us"];
    assert_eq!(paced, &json!(PACE_NS / 1_000));
    assert_eq!(record["commit"], "0123456789".repeat(4));
    assert_eq!(record["shape"]["read_ops"], 16);
    // One run's name, kind, seed and workload stand in the samples' header and in `RECORD`.
    let header: Value = serde_json::from_str(samples.lines().next().unwrap()).unwrap();
    let one = json!(["made-run-1", "io2", 5, tape.header().workload_sha256]);
    for stated in [&header, &record] {
        let held = ["run", "kind", "seed", "workload_sha256"].map(|member| &stated[member]);
        assert_eq!(json!(held), one);
    }
    for member in ["cut", "teardown", "release", "targets_sha256"] {
        assert_eq!(record[member], Value::Null, "{member}");
    }
}

fn whole() -> Released {
    Ok("ok".to_owned())
}

/// What a run left whose span stands at the share, with a samples file of its five phases and no row.
fn left() -> (Left, Plan) {
    let mut samples = Samples::bounded(1 << 20);
    let header = Header {
        kind: "io2".to_owned(),
        seed: 5,
        workload_sha256: "0".repeat(64),
    };
    samples.header(&header, "made-run-1").unwrap();
    for phase in ["load", "steady", "saturation", "restart", "refill"] {
        let command_us = ["restart", "refill"].contains(&phase).then_some(7);
        samples.begin(phase, 7, command_us).unwrap();
        samples.end(8).unwrap();
    }
    let left = Left {
        span: spanned(),
        samples,
        used: 5,
        waits: Some(false),
    };
    (left, Plan::new(&shape(), &[24], 24, 8).unwrap())
}

/// Each end but a whole one prints no line, exits with 1 and leaves a `RECORD` that says why, and the volume's end stands
/// in it. Only a span that stands in a run that is whole behind it is judged.
#[test]
fn a_run_that_is_not_whole_prints_no_line_and_its_record_says_why() {
    let cut = |what: &str| {
        let (mut left, plan) = left();
        left.span.cut = Some(Cut::new(what));
        Ok((left, plan))
    };
    let undone = Stopped::Unfinished("environment".to_owned());
    let unreleased = || Err("release: WouldBlock".to_owned());
    let refused = Untenured::refused("the limit passed ahead of the first tenure".to_owned());
    let none = [JUDGED[0], JUDGED[2]];
    let connect = "recover: refused; connect: Attach";
    let span = |word: &'static str| ("/duties/spans/0/withheld", json!(word));
    let why = |word: &'static str| ("/duties/spans/0/why", json!(word));
    let (late, clean) = (0, || Stopped::Clean);
    for (ran, release, (lines, status), limit_us, judged, stated_as) in [
        (
            Ok((cut(connect), clean())),
            whole as fn() -> Released,
            (&JUDGED[..], 0),
            LATE_US,
            false,
            vec![span("cut"), why(connect), ("/kernel_read", json!("ok"))],
        ),
        (
            Ok((Ok(left()), undone)),
            whole,
            (&JUDGED, 0),
            LATE_US,
            false,
            vec![
                ("/teardown", json!("environment")),
                span("unjudged"),
                why("teardown: environment"),
            ],
        ),
        (
            Ok((Ok(left()), clean())),
            unreleased,
            (&JUDGED, 0),
            LATE_US,
            false,
            vec![
                ("/release", json!("release: WouldBlock")),
                span("unjudged"),
                why("release: release: WouldBlock"),
            ],
        ),
        (
            Ok((Ok(left()), clean())),
            whole,
            (&JUDGED, 0),
            late,
            false,
            vec![("/limit_reached", json!(true))],
        ),
        (
            Ok((Ok(left()), clean())),
            whole,
            (&JUDGED, 3),
            LATE_US,
            true,
            vec![span("judge"), why("measure-judge exited 3")],
        ),
        (
            Ok((Ok(left()), clean())),
            whole,
            (&none, 0),
            LATE_US,
            true,
            vec![span("judge")],
        ),
        (
            Err(refused),
            whole,
            (&JUDGED, 0),
            LATE_US,
            false,
            vec![
                ("/duties", Value::Null),
                ("/cut", json!("the limit passed ahead of the first tenure")),
            ],
        ),
    ] {
        let stand = Stand::new("baseline", lines, status);
        let ended = stand
            .end(true, limit_us)
            .ended(Behind::of(ran, release), stated());
        let record = &ended.record;
        assert_eq!((ended.exit, ended.measures.len()), (1, 0), "{record}");
        assert_eq!(record["exit"], 1, "{record}");
        for (member, value) in stated_as {
            assert_eq!(record.pointer(member), Some(&value), "{record}");
        }
        assert_eq!(stand.read("words").is_some(), judged, "{record}");
        assert_eq!(
            stand.read(SAMPLES).is_some(),
            record["duties"] != Value::Null
        );
        // The refusal's record is the one line that the run delivers, and the one that it installs.
        let mut delivered = Vec::new();
        let exit = finished_held(&stand.inputs, ended.clone(), true, &mut delivered, || ());
        let delivered = String::from_utf8(delivered).unwrap();
        let lines: Vec<&str> = delivered.lines().filter(|line| !line.is_empty()).collect();
        let installed = stand.read(RECORD).expect("the installed record");
        assert_eq!(lines, [format!("RECORD {}", installed.trim_end())]);
        let installed: Value = serde_json::from_str(&installed).unwrap();
        assert_eq!((exit, &installed), (1, record));
    }
}

/// A run that holds no lock to publish under writes nothing into the directory and has nothing judged: the record and
/// the samples that an earlier run left there keep their bytes, and the run delivers its `RECORD` and no other line.
#[test]
fn a_run_with_no_lock_to_publish_under_writes_nothing_and_prints_no_line() {
    let stand = Stand::new("baseline", &JUDGED, 0);
    let earlier = [
        (RECORD, "an earlier run's record\n"),
        (SAMPLES, "an earlier run's samples\n"),
    ];
    for (name, bytes) in earlier {
        std::fs::write(stand.state.path().join(name), bytes).unwrap();
    }
    let before = names(&held_state(&stand.lock));
    let behind = Behind::of(Ok((Ok(left()), Stopped::Clean)), whole);
    let ended = stand.end(false, LATE_US).ended(behind, stated());
    let mut printed = Vec::new();
    let exit = finished_held(&stand.inputs, ended, false, &mut printed, || ());
    let printed = String::from_utf8(printed).unwrap();
    let lines: Vec<&str> = printed.lines().filter(|line| !line.is_empty()).collect();
    let [record] = lines[..] else {
        panic!("{printed}");
    };
    assert!(record.starts_with("RECORD {"), "{record}");
    assert_eq!(exit, 1);
    assert_eq!(names(&held_state(&stand.lock)), before);
    for (name, bytes) in earlier {
        assert_eq!(stand.read(name).as_deref(), Some(bytes), "{name}");
    }
    assert_eq!(stand.read("words"), None);
}

/// The end of a run whose span stands, over a stand-in judge that would print the row.
fn standing(stand: &Stand, release: fn() -> Released) -> Ended {
    let behind = Behind::of(Ok((Ok(left()), Stopped::Clean)), release);
    stand.end(true, LATE_US).ended(behind, stated())
}

/// The word and the reason that `RECORD` states of the run's one span.
fn told(ended: &Ended) -> [&Value; 2] {
    let span = &ended.record["duties"]["spans"][0];
    [&span["withheld"], &span["why"]]
}

/// `RECORD` names a teardown only where one was owed and left something undone. A tenure that was refused ahead of its
/// bind owed none, and states none; one that was refused behind it states what its unbinding left.
#[test]
fn a_refused_tenure_states_a_teardown_only_where_one_was_owed() {
    let plain = Untenured::refused("the limit passed ahead of the first tenure".to_owned());
    let unbound = Untenured::refused("the lock holds another directory".to_owned());
    let unbound = unbound.behind(Err("environment: Busy".to_owned()));
    for (refused, owed) in [(plain, false), (unbound, true)] {
        let stand = Stand::new("baseline", &JUDGED, 0);
        let behind = Behind::of(Err(refused), whole);
        let ended = stand.end(true, LATE_US).ended(behind, stated());
        let teardown = &ended.record["teardown"];
        assert_eq!(teardown.is_string(), owed, "{teardown}");
        let names = teardown
            .as_str()
            .is_some_and(|what| what.contains("environment: Busy"));
        assert_eq!(names, owed, "{teardown}");
        assert_eq!(ended.exit, 1);
    }
}

/// A span that stands and that the judge never read is stated as unjudged, with the cause, and no word blames a judge
/// that did not run: samples that the run could not publish, by a name that no file may take or under no lock.
#[test]
fn a_span_that_the_judge_never_read_states_the_cause_and_blames_no_judge() {
    let stand = Stand::new("baseline", &JUDGED, 0);
    std::fs::create_dir(stand.state.path().join(SAMPLES)).unwrap();
    let ended = standing(&stand, whole);
    let [word, why] = told(&ended);
    let why = why.as_str().unwrap_or_default();
    assert_eq!((ended.exit, word), (1, &json!("unjudged")), "{why}");
    assert!(why.starts_with("samples: the publication: "), "{why}");
    assert_eq!(stand.read("words"), None);
    assert_eq!(
        ended.record["duties"]["spans"][0]["samples_sha256"],
        Value::Null
    );
    let stand = Stand::new("baseline", &JUDGED, 0);
    let behind = Behind::of(Ok((Ok(left()), Stopped::Clean)), whole);
    let ended = stand.end(false, LATE_US).ended(behind, stated());
    let unlocked =
        "samples: no lock of a directory that states the run and holds none of its outputs";
    assert_eq!(told(&ended), [&json!("unjudged"), &json!(unlocked)]);
    assert_eq!(stand.read("words"), None);
}

/// A volume is handed back whole only where the kernel's read behind the release returned the block that it asked for.
/// The release's helper states a short read and a failed one as labels of a release that succeeded: a run under either
/// is not whole, so its span is not judged and no line is printed, and `RECORD` keeps the label. A run that takes any
/// label of a finished release for a volume handed back prints the row here.
#[test]
fn a_release_whose_kernel_read_is_short_or_failed_leaves_the_run_unjudged() {
    let short: fn() -> Released = || Ok("Short 512".to_owned());
    let failed: fn() -> Released = || Ok("TimedOut errno 110".to_owned());
    for (release, label) in [(short, "Short 512"), (failed, "TimedOut errno 110")] {
        let stand = Stand::new("baseline", &JUDGED, 0);
        let ended = standing(&stand, release);
        let record = &ended.record;
        assert_eq!((ended.exit, ended.measures.len()), (1, 0), "{record}");
        assert_eq!(stand.read("words"), None, "{label}: the judge ran");
        assert_eq!(record["kernel_read"], label);
        assert_eq!(record["release"], Value::Null);
        let why = format!("the kernel's read of the released volume: {label}");
        assert_eq!(told(&ended), [&json!("unjudged"), &json!(why)]);
    }
}

/// A run has only its own samples judged: a header that states another run, kind, seed or workload than the run's end
/// holds refuses the samples ahead of their publication and of the judge, and `RECORD` names the member. An end that
/// hands the judge whatever samples it is given prints the row of a crossed pair here.
#[test]
fn samples_of_another_run_kind_seed_or_workload_are_refused_ahead_of_the_judge() {
    for member in ["run", "kind", "seed", "workload_sha256"] {
        let mut stand = Stand::new("baseline", &JUDGED, 0);
        let (mut stated, mut kind) = (stated(), "io2");
        match member {
            "run" => stand.inputs.run = "made-run-2".to_owned(),
            "kind" => kind = "ebs",
            "seed" => stand.inputs.seed = 4,
            _ => stated.workload_sha256 = "d".repeat(64),
        }
        let end = End {
            kind,
            ..stand.end(true, LATE_US)
        };
        let behind = Behind::of(Ok((Ok(left()), Stopped::Clean)), whole);
        let ended = end.ended(behind, stated);
        assert_eq!((ended.exit, ended.measures.len()), (1, 0), "{member}");
        let why = format!("samples: the header's {member} is not the run's");
        assert_eq!(told(&ended), [&json!("unjudged"), &json!(why)]);
        assert_eq!(stand.read("words"), None, "{member}: the judge ran");
        assert_eq!(stand.read(SAMPLES), None, "{member}: published");
    }
}

/// A writer that takes no byte, as a closed pipe does.
struct Closed;

impl std::io::Write for Closed {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `RECORD` states that a row was selected, and claims neither its own seal nor the delivery of a line, which both come
/// behind it. A seal that fails leaves a record of exit 1 with no line, and an output that takes no byte leaves the
/// sealed record as it was while the command exits with 1: in both the span reads `selected`, no member reads
/// `printed`, and the record's limits say where the delivery is stated.
#[test]
fn the_record_states_a_row_as_selected_and_claims_no_delivery() {
    let stand = Stand::new("baseline", &JUDGED, 0);
    let ended = standing(&stand, whole);
    assert_eq!(
        (ended.exit, ended.measures.len()),
        (0, 4),
        "{}",
        ended.record
    );
    let mut unsealed = Vec::new();
    let exit = finished_held(&stand.inputs, ended.clone(), false, &mut unsealed, || ());
    let unsealed = String::from_utf8(unsealed).unwrap();
    let lines: Vec<&str> = unsealed.lines().filter(|line| !line.is_empty()).collect();
    let [record] = lines[..] else {
        panic!("{unsealed}");
    };
    let record: Value = serde_json::from_str(record.strip_prefix("RECORD ").unwrap()).unwrap();
    assert_eq!((exit, &record["exit"]), (1, &json!(1)));
    let exit = finished_held(&stand.inputs, ended, true, &mut Closed, || ());
    let sealed: Value = serde_json::from_str(&stand.read(RECORD).unwrap()).unwrap();
    assert_eq!((exit, &sealed["exit"]), (1, &json!(0)));
    for record in [&record, &sealed] {
        let span = &record["duties"]["spans"][0];
        assert_eq!(span.get("printed"), None, "{span}");
        assert_eq!(span["selected"], true, "{span}");
        let limits = record["limits"].as_array().unwrap();
        let delivery = limits.iter().filter_map(Value::as_str);
        assert_eq!(
            delivery
                .filter(|limit| limit.starts_with("delivery: "))
                .count(),
            1
        );
    }
}

/// `RECORD` states, each once and under its own name, what the command cannot establish by itself: the delivery of its
/// lines, the source revision behind the commit that its caller stated, the sealed workload behind the file that its
/// caller named, the directory that a boot's mark reaches behind a marked refusal that handed no lock back, and that
/// any one hit of the row's span met a pass.
#[test]
fn the_record_states_what_the_command_cannot_establish() {
    let stand = Stand::new("baseline", &JUDGED, 0);
    let ended = standing(&stand, whole);
    let limits = ended.record["limits"].as_array().expect("the limits");
    let names = limits.iter().map(|limit| {
        let limit = limit.as_str().unwrap();
        limit.split_once(": ").expect(limit).0
    });
    let names: Vec<&str> = names.collect();
    assert_eq!(names, ["delivery", "commit", "workload", "mark", "row"]);
}

/// Reads the entry of a run whose variables are `vars`, on the CPUs that the cell's input check takes, and returns its
/// refusal.
fn refusal(var: &(dyn Fn(&str) -> Option<OsString> + Sync)) -> Option<String> {
    on_low_cpus(|| Entry::read(&|name| var(name)).err())
}

/// The variables of a run that the cell's input check admits, with the serial [`OWN`]: the cell's own variables of a
/// run over the state directory `state` in `root`, with the tools crate's workload of its cases and a shell in the
/// place of the tools binary, both in `root`.
fn admissible(root: &Path) -> HashMap<String, String> {
    use std::os::unix::fs::PermissionsExt;
    let workload =
        include_bytes!("../../../../../../../kestrike-tools/tests/measure/workload.json");
    let at = |name: &str| root.join(name).to_str().unwrap().to_owned();
    std::fs::write(root.join("workload.json"), workload).unwrap();
    std::fs::copy("/bin/sh", root.join("sh")).unwrap();
    std::fs::set_permissions(root.join("sh"), PermissionsExt::from_mode(0o755)).unwrap();
    let mut whole = variables(&root.join("state"));
    for (name, value) in [
        ("KESTRIKE_CELL_WORKLOAD", at("workload.json")),
        ("KESTRIKE_CELL_TOOLS", at("sh")),
        (SERIAL, OWN.to_owned()),
    ] {
        whole.insert(name.to_owned(), value);
    }
    whole
}

/// A run admits its volume on one serial. The entry takes the first reading of the serial's variable, and the cell's
/// input check reads the variable again: a later reading that names another serial refuses the run by the variable's
/// name, and a run whose every reading names one serial is read whole. An entry that keeps the first reading and lets
/// the input check validate another admits the run, and fails here.
#[test]
fn a_later_reading_of_the_serial_that_names_another_refuses_the_run() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let scratch = Dir::new();
    let whole = admissible(scratch.path());
    let plain = |name: &str| whole.get(name).cloned().map(OsString::from);
    assert_eq!(refusal(&plain), None);
    let reads = AtomicU32::new(0);
    let crossed = |name: &str| match name == SERIAL && reads.fetch_add(1, Ordering::SeqCst) > 0 {
        true => Some(ANOTHER.into()),
        false => plain(name),
    };
    let differ =
        format!("{SERIAL}: its readings differ, and the run admits a volume on one serial alone");
    assert_eq!(refusal(&crossed), Some(differ));
    assert!(
        reads.load(Ordering::SeqCst) >= 2,
        "one reading of the serial"
    );
}

/// The run writes its tenure's host-local record at one name in the state directory, `authority`, which the cell's
/// input check does not reserve. An input at that name, or below it, is refused by its variable ahead of the bind, by
/// its spelling and through a second name of the directory. An entry that admits it has the tape's tool read a
/// workload that the record then replaces ahead of the judge.
#[test]
fn an_input_at_the_name_of_the_run_s_host_local_record_is_refused() {
    let scratch = Dir::new();
    let whole = admissible(scratch.path());
    let state = PathBuf::from(&whole["KESTRIKE_CELL_STATE"]);
    std::fs::create_dir_all(&state).unwrap();
    let record = state.join("authority");
    std::fs::copy(&whole["KESTRIKE_CELL_WORKLOAD"], &record).unwrap();
    let alias = scratch.path().join("alias");
    std::os::unix::fs::symlink(&state, &alias).unwrap();
    for path in [record, alias.join("authority")] {
        let path = path.to_str().unwrap();
        let mut changed = whole.clone();
        changed.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), path.to_owned());
        let refused = refusal(&|name| changed.get(name).cloned().map(OsString::from));
        let refused = refused.unwrap_or_default();
        let named = format!("KESTRIKE_CELL_WORKLOAD: {path}: ");
        assert!(refused.starts_with(&named), "{path}: {refused}");
        assert!(refused.contains("host-local record"), "{refused}");
    }
}
