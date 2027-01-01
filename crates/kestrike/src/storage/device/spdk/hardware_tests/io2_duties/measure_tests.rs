//! The measure case with no cell: what its entry refuses, how it enters and leaves its state directory, and the end of a
//! run over a stand-in for the tools.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::super::cell::binding::{BOOT, Binder, Host, INSTANCE, Manifest, OwnerLock, held_state};
use super::super::cell::commands::lifecycle;
use super::super::cell::inputs::Inputs;
use super::super::cell::measure::{Stopped, Untenured, finished_held};
use super::super::cell::owner::{Cut, cpus_of};
use super::super::cell::record::{RECORD, Released, SAMPLES};
use super::super::cell::samples::Samples;
use super::super::cell::tape::Header;
use super::super::cell::tools::{Tools, sha256_of};
use super::super::io2::admission::Io2;
use super::super::io2::tenure_tests::{Dir, names};
use super::bound::Asked;
use super::bound_tests::{PACE_NS, RUN, over_the_rig, small, small_text};
use super::fill::{FillLeft, Filled};
use super::fill_tests::{filled, logged};
use super::hit::Left;
use super::log::Sampling;
use super::measure::{
    Behind, End, Entered, Entry, FILL_SAMPLES, SERIAL, Stated, entered, probed, retaken, targeted,
    to_the_bind, vacant,
};
use super::passes::Flight;
use super::sizing::Plan;
use super::span_tests::spanned;
use super::tenure_tests::shape;
use crate::failover::records::Suffix;
use crate::storage::{CaptureError, CpuSet};

/// The serial of the volume that [`shown`] shows, and another volume's.
const OWN: &str = "vol0123456789abcdef0";
const ANOTHER: &str = "vol0123456789abcdef1";

/// The user of the case's own process, which owns the directories that it makes.
fn user() -> u32 {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata("/proc/self").unwrap().uid()
}

/// The variables of a run of `class` over the state directory `state`, whose files stand there as well.
fn variables(state: &Path, class: &str) -> HashMap<&'static str, String> {
    let within = |name: &str| state.join(name).to_str().unwrap().to_owned();
    let mut given = HashMap::from([
        ("KESTRIKE_CELL_RUN", RUN.to_owned()),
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
    given
}

/// The inputs of a run of [`variables`].
fn inputs(state: &Path, class: &str) -> Inputs {
    let given = variables(state, class);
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

/// A run that gives a value to a variable that the entry has no use for is refused by that variable's name.
#[test]
fn a_run_that_sets_a_variable_which_the_entry_takes_no_value_of_is_refused() {
    for name in [
        "KESTRIKE_CELL_STEP",
        "KESTRIKE_CELL_SHAPE",
        "KESTRIKE_CELL_END",
        "KESTRIKE_CELL_COMPARE",
        "KESTRIKE_CELL_CLOCK",
    ] {
        let var = |asked: &str| [SERIAL, name].contains(&asked).then(|| OWN.into());
        let refused = Entry::read(&var).err().unwrap();
        assert_eq!(refused, format!("{name}: this entry takes no value of it"));
    }
}

/// The entry admits the volume whose serial the caller named. Another volume's serial refuses the run inside the
/// admission's probe, ahead of the identity record: the directory holds the two locks and nothing that states a run.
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
        let base = inputs(state.path(), "baseline").base();
        let probe = |lock: &OwnerLock| probed(&serial.into(), &base, &steps, lock);
        let entry = entered(&base, user(), probe).map(drop);
        assert_eq!(entry, admits, "{serial}");
        let left = names(state.path());
        let identity = left.iter().any(|name| name == "cell-identity");
        assert_eq!(identity, admits.is_ok(), "{serial}: {left:?}");
    }
}

/// A candidate's run is admitted where the targets file holds both of the measure's own rows beside others, and refused by
/// the id of the first row that it lacks, where it is another kind's, and where it does not read.
#[test]
fn a_candidate_s_targets_file_holds_the_measure_s_own_row_or_refuses_the_run() {
    let row = |id: &str| json!({"id": id, "measure": "below", "value": 1.5});
    let file = |kind: &str, ids: &[&str]| {
        let rows: Vec<Value> = ids.iter().map(|id| row(id)).collect();
        json!({"kind": kind, "targets": rows}).to_string()
    };
    let (own, sealed) = ("io2.hit-latency-p99-duties-capture", "io2.hit-latency-p99");
    let fill = "io2.fill-latency-p99-duties-capture";
    let held = |ids: &[&str]| targeted(file("io2", ids).as_bytes(), "io2");
    let absent = |id: &str| {
        Err(format!(
            "KESTRIKE_CELL_TARGETS: no row {id}: a candidate's run prints no id ahead of its append"
        ))
    };
    assert_eq!(held(&[sealed, own, fill]), Ok(()));
    assert_eq!(held(&[sealed, fill]), absent(own));
    assert_eq!(held(&[sealed, own]), absent(fill));
    let other = file("ebs", &["ebs.hit-latency-p99-duties-capture"]);
    assert_eq!(targeted(other.as_bytes(), "io2"), absent(own));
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
/// changed, and so is a command of the cell that takes the lifecycle lock alone and no guard. Behind its tenure the run
/// takes the owner lock again only where the directory's name still leads to the guarded one, and it publishes under a lock
/// only where the directory states the run and holds none of its outputs.
#[test]
fn a_run_publishes_only_in_the_directory_it_entered_which_no_second_run_enters_meanwhile() {
    let state = Dir::new();
    let run = entering(state.path()).unwrap();
    let held = names(state.path());
    let second = entering(state.path()).err();
    let busy = "KESTRIKE_CELL_STATE: another run of this entry holds the state directory";
    assert_eq!(second.as_deref(), Some(busy));
    assert!(lifecycle(state.path()).is_err(), "a second lifecycle lock");
    assert_eq!(names(state.path()), held);
    drop(run.admitted.lock);
    let lock = once_free(|| retaken(state.path(), &run.guard)).expect("the lock taken again");
    assert!(vacant(&lock, &run.line), "{held:?}");
    assert!(!vacant(&lock, &run.line.replace(RUN, "made-run-2")));
    for name in [RECORD, SAMPLES, FILL_SAMPLES] {
        std::fs::write(state.path().join(name), "another's").unwrap();
        assert!(!vacant(&lock, &run.line), "{name}");
        std::fs::remove_file(state.path().join(name)).unwrap();
    }
    drop(lock);
    let aside = state.path().with_extension("aside");
    std::fs::rename(state.path(), &aside).unwrap();
    let gone = retaken(state.path(), &run.guard).is_none();
    std::fs::rename(&aside, state.path()).unwrap();
    assert!(gone, "a lock of a directory that its name does not lead to");
    drop((run.guard, run.cycle));
    let free = once_free(|| lifecycle(state.path()).ok());
    assert!(free.is_some(), "the lifecycle lock behind the run");
}

/// A run reaches its bind behind the sweep of an earlier run's three outputs, and a run that is refused ahead of it never
/// does. The case's bind records what the state directory holds at its call: none of the three, and each file of another
/// name. The refusals are a name of the fill span's samples that holds a directory, which no sweep removes, a limit that
/// has passed, tools that did not seal and a manifest that did not read.
#[test]
fn a_run_binds_behind_the_sweep_of_an_earlier_run_s_outputs_or_not_at_all() {
    let unread = |what: &str| what.to_owned();
    let others = ["cell-samples-capture.1", "another-file"];
    for (blocked, limit_us, tools, manifest, why) in [
        (false, LATE_US, true, true, None),
        (
            true,
            LATE_US,
            true,
            true,
            Some("cell-samples-capture: IsADirectory"),
        ),
        (
            false,
            0,
            true,
            true,
            Some("the limit passed ahead of the bind"),
        ),
        (false, LATE_US, false, true, Some("the tools")),
        (
            false,
            LATE_US,
            true,
            false,
            Some("wc-manifest: the manifest"),
        ),
    ] {
        let state = Dir::new();
        for name in [RECORD, SAMPLES].iter().chain(&others) {
            std::fs::write(state.path().join(name), "an earlier run's").unwrap();
        }
        let fills = state.path().join(FILL_SAMPLES);
        match blocked {
            true => std::fs::create_dir(fills).unwrap(),
            false => std::fs::write(fills, "an earlier run's").unwrap(),
        }
        let Entered { admitted, .. } = entering(state.path()).unwrap();
        let tools = match tools {
            true => {
                let path = state.path().join("sh");
                shell(&path);
                Tools::pinned(&path).map_err(|refused| format!("{refused:?}"))
            }
            false => Err(unread("the tools")),
        };
        let manifest = match manifest {
            true => read_manifest(state.path()),
            false => Err(unread("the manifest")),
        };
        let mut bound = None;
        let end = to_the_bind(
            (&admitted.device, admitted.left, admitted.lock),
            (&tools, &manifest),
            (&mut || Some(1), limit_us),
            |_, lock, _| {
                bound = Some(names(&held_state(&lock)));
                Ok(())
            },
        );
        let refused = end.map(drop).map_err(|(refused, _)| refused).err();
        assert_eq!(refused.as_deref(), why);
        assert_eq!(bound.is_some(), why.is_none(), "{why:?}: {bound:?}");
        let Some(bound) = bound else { continue };
        let holds = |name: &str| bound.iter().any(|held| held == name);
        assert!(others.iter().all(|name| holds(name)), "{bound:?}");
        let swept = [RECORD, SAMPLES, FILL_SAMPLES];
        assert!(!swept.iter().any(|name| holds(name)), "{bound:?}");
    }
}

/// A manifest that reads, under `dir`.
fn read_manifest(dir: &Path) -> Result<Manifest, String> {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("wc-manifest");
    let text = format!(
        "kernel=6.1.0-wc\nconfig_sha256={}\npatch=distribution-unpatched\n\
         module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n",
        "aa".repeat(32),
        "bb".repeat(32)
    );
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    Manifest::read(&path, user())
}

/// The entry holds a candidate's own targets file to both rows of the measure, behind the cell's check of the variables and
/// ahead of everything that the run does next. A file that lacks the fill row ends it there by that row's id.
#[test]
fn the_entry_of_a_candidate_s_run_is_refused_where_its_targets_file_lacks_the_fill_row() {
    use super::super::cell::measure_tests::{cell_checked, on_low_cpus};
    let (files, state) = (Dir::new(), Dir::new());
    let mut variables = variables(files.path(), "candidate");
    for (name, value) in [
        ("KESTRIKE_CELL_STATE", state.path().to_str().unwrap()),
        ("KESTRIKE_CELL_BYTES", "68719476736"),
    ] {
        variables.insert(name, value.to_owned());
    }
    shell(Path::new(&variables["KESTRIKE_CELL_TOOLS"]));
    let var = |name: &str| variables.get(name).map(OsString::from);
    let workload = small_text().into_bytes();
    std::fs::write(&variables["KESTRIKE_CELL_WORKLOAD"], &workload).unwrap();
    let ids = ["hit", "fill"].map(|row| format!("io2.{row}-latency-p99-duties-capture"));
    for (held, lacks) in [(2, None), (1, Some(&ids[1]))] {
        let rows: Vec<Value> = ids[..held].iter().map(|id| json!({"id": id})).collect();
        let file = json!({"kind": "io2", "targets": rows}).to_string();
        std::fs::write(&variables["KESTRIKE_CELL_TARGETS"], file).unwrap();
        let checked = on_low_cpus(|| cell_checked(&var)).unwrap();
        let entry = Entry::over((OWN.into(), Some(workload.clone())), checked);
        let refused = entry.map(drop).err();
        let why = lacks.map(|id| {
            format!("KESTRIKE_CELL_TARGETS: no row {id}: a candidate's run prints no id ahead of its append")
        });
        assert_eq!(refused, why);
    }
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
        (Err(Untenured::refused(undone())), 1, true),
        (Err(Untenured::marked(undone())), 0, true),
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

/// The lines of the kind's judge over the samples files of the two spans, the ones of their empty phases among them.
const JUDGED: [&str; 4] = [
    super::fill_tests::JUDGED,
    r#"MEASURE {"target": "io2.hit-latency-p50", "value": 0.400, "low": 0.400, "high": 0.400}"#,
    r#"MEASURE {"target": "io2.hit-latency-p99", "value": 0.713, "low": 0.700, "high": 0.730}"#,
    r#"MEASURE {"target": "io2.first-recovered-hit", "value": 60.000, "low": 60.000, "high": 60.000}"#,
];

/// Puts a shell at `path`, in the place of the tools binary.
fn shell(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::copy("/bin/sh", path).unwrap();
    std::fs::set_permissions(path, PermissionsExt::from_mode(0o755)).unwrap();
}

/// A state directory of a run, with a shell in the place of the tools binary and a script in the place of the checkout
/// that it runs on. The script writes its arguments to `words` and the bytes of the samples to `read`, behind those of its
/// earlier runs. It judges no samples of another run: it exits with 4 where the file's first line is not the header of a
/// run of the kind `io2`, of this run's name and seed, over the workload file that it is handed.
struct Stand {
    state: Dir,
    lock: OwnerLock,
    inputs: Inputs,
    tools: Result<Tools, String>,
}

impl Stand {
    /// A stand of the workload [`small_text`] whose judge prints `lines` and exits with `status`.
    fn new(class: &str, lines: &[&str], status: i32) -> Self {
        let state = Dir::new();
        let inputs = inputs(state.path(), class);
        std::fs::write(&inputs.workload, small_text()).unwrap();
        shell(&inputs.tools);
        let at = |name: &str| format!("'{}'", state.path().join(name).display());
        let printed: String = lines.iter().map(|line| format!("{line}\n")).collect();
        std::fs::write(state.path().join("printed"), printed).unwrap();
        let header = concat!(
            r#"{\"form\":1,\"kind\":\"io2\",\"seed\":5,\"workload_sha256\":\"${digest%% *}\","#,
            r#"\"run\":\"made-run-1\"}"#
        );
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> {}\ncat \"$6\" >> {}\ndigest=$(sha256sum < \"$4\")\n\
             IFS= read -r header < \"$6\"\n[ \"$header\" = \"{header}\" ] || exit 4\ncat {}\nexit {status}\n",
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
        workload_sha256: sha256_of(small_text().as_bytes()),
        manifest_sha256: Some("c".repeat(64)),
        targets_sha256: None,
        load_start: Some("0.10 0.20 0.30".to_owned()),
        cpus: cpus_of(Ok(CpuSet::from_cpus(&[0, 1, 2]).unwrap()), Ok(5)).unwrap(),
        hugepages: None,
    }
}

/// The end of the clock that a run's end reads, far behind the case.
const LATE_US: u64 = u64::MAX;

/// A run whose spans the module played over the simulated rig ends with exit 0, the two lines of its hit span, the three of
/// its fill span and its `RECORD`. The judge runs once for each span, over the workload file and the bytes that the run
/// published as that span's samples, and is handed no targets file in a candidate's run. Each row's line holds the judge's
/// figures under the row's own id, and no other line of the judge is printed. `RECORD` states the digest of each samples
/// file, both samples of the log with its bounds, and the passes planned and used.
///
/// Both files and `RECORD` are of one run: each file's header names the run, its seed, its kind and the digest of the
/// workload file that the judge was handed, and `RECORD` states the same four.
#[test]
fn a_run_over_the_rig_ends_with_both_rows_and_its_record_by_one_judge_run_a_span() {
    let (cell, tape) = small();
    let mut asked = Asked::of(&cell, &tape).unwrap();
    asked.plan.paced_unit_ns = PACE_NS;
    let spans = over_the_rig(&asked);
    let (used, plan) = (spans.1.used, asked.plan.clone());
    let stand = Stand::new("candidate", &JUDGED, 0);
    let behind = Behind::of(Ok((Ok((spans, plan.clone())), Stopped::Clean)), whole);
    let ended = stand.end(true, LATE_US).ended(behind, stated());
    let samples = [SAMPLES, FILL_SAMPLES].map(|name| stand.read(name).unwrap());
    assert_eq!(stand.read("read").unwrap(), samples.concat());
    let fills = samples.each_ref().map(|text| text.contains("\"acked\"]"));
    assert_eq!(fills, [false, true]);
    let words = stand.read("words").unwrap();
    let workload = stand.inputs.workload.display();
    let asks = format!("measure-judge samples --workload {workload} --samples /proc/");
    assert_eq!(words.lines().count(), 2, "{words}");
    for words in words.lines() {
        assert!(words.starts_with(&asks), "{words}");
        assert_eq!(words.split_whitespace().count(), 6, "{words}");
    }
    let mut printed = Vec::new();
    let inputs = &stand.inputs;
    let exit = finished_held(inputs, ended.clone(), true, &mut printed, || ());
    let printed = String::from_utf8(printed).unwrap();
    let lines: Vec<&str> = printed.lines().filter(|line| !line.is_empty()).collect();
    let [row, beside, fill, under, log, record] = lines[..] else {
        panic!("{printed}");
    };
    let line = r#"MEASURE {"target": "io2.hit-latency-p99-duties-capture", "value": 0.713, "low": 0.700, "high": 0.730, "members": "#;
    assert!(row.starts_with(line), "{row}");
    let span = r#"SPAN {"target": "io2.hit-latency-p99-duties-capture", "in_flight_percent": "#;
    assert!(beside.starts_with(span), "{beside}");
    let line = r#"MEASURE {"target": "io2.fill-latency-p99-duties-capture", "value": 1.912, "low": 1.801, "high": 2.033, "members": "#;
    assert!(fill.starts_with(line), "{fill}");
    assert!(under.starts_with(&span.replace("hit", "fill")), "{under}");
    let log: Value = serde_json::from_str(log.strip_prefix("LOG ").unwrap()).unwrap();
    let record: Value = serde_json::from_str(record.strip_prefix("RECORD ").unwrap()).unwrap();
    assert_eq!((exit, &record["exit"]), (0, &json!(0)));
    let published: Value = serde_json::from_str(&stand.read(RECORD).unwrap()).unwrap();
    assert_eq!(published, record);
    let spans = &record["duties"]["spans"];
    for (nth, samples) in samples.iter().enumerate() {
        assert_eq!(spans[nth]["printed"], true);
        assert_eq!(spans[nth]["samples_sha256"], sha256_of(samples.as_bytes()));
    }
    for member in ["moved", "opening", "closing"] {
        assert_eq!(spans[1]["log"][member], log[member], "{member}");
    }
    let certified = log["closing"]["certified"].as_u64().unwrap();
    assert!(
        certified >= log["opening"]["head"].as_u64().unwrap() + 2,
        "{log}"
    );
    let working = &record["duties"]["working"];
    assert_eq!(working["passes_planned"], plan.layout.slots);
    assert_eq!(working["passes_used"], used);
    assert_eq!(working["suffix_log"], super::fill::working());
    assert_eq!(record["commit"], "0123456789".repeat(4));
    assert_eq!(record["shape"]["read_ops"], 16);
    for member in ["cut", "teardown", "release", "targets_sha256"] {
        assert_eq!(record[member], Value::Null, "{member}");
    }
    let digest = sha256_of(&std::fs::read(&inputs.workload).unwrap());
    let named = json!({"form": 1, "kind": "io2", "seed": 5, "workload_sha256": digest, "run": "made-run-1"});
    for member in ["kind", "seed", "workload_sha256", "run"] {
        assert_eq!(record[member], named[member], "{member}");
    }
    for samples in &samples {
        let phase = |line: &str| line.starts_with("{\"phase\"") || line.starts_with('[');
        let headers: Vec<&str> = samples.lines().filter(|line| !phase(line)).collect();
        let [header] = headers[..] else {
            panic!("{headers:?}");
        };
        assert_eq!(serde_json::from_str::<Value>(header).unwrap(), named);
    }
}

fn whole() -> Released {
    Ok("ok".to_owned())
}

/// The header of the samples of this file's runs.
fn header() -> Header {
    Header {
        kind: "io2".to_owned(),
        seed: 5,
        workload_sha256: sha256_of(small_text().as_bytes()),
    }
}

/// A samples file of the five phases with no row, under `header` and the name of `run`.
fn samples(header: &Header, run: &str) -> Samples {
    let mut samples = Samples::bounded(1 << 20);
    samples.header(header, run).unwrap();
    for phase in ["load", "steady", "saturation", "restart", "refill"] {
        let command_us = ["restart", "refill"].contains(&phase).then_some(7);
        samples.begin(phase, 7, command_us).unwrap();
        samples.end(8).unwrap();
    }
    samples
}

/// What a run left whose spans stand, each by every condition of its own.
fn left() -> ((Left, FillLeft), Plan) {
    let fill = FillLeft {
        span: filled(),
        samples: samples(&header(), RUN),
        used: 7,
    };
    let left = Left {
        span: spanned(),
        samples: samples(&header(), RUN),
        used: 5,
        waits: Some(false),
    };
    ((left, fill), Plan::new(&shape(), &[24], 24, 8).unwrap())
}

/// Each end but a whole one prints no line, exits with 1 and leaves a `RECORD` that says why, and the volume's end stands
/// in it. Only a span that stands in a run that is whole behind it is judged.
#[test]
fn a_run_that_is_not_whole_prints_no_line_and_its_record_says_why() {
    let cut = |what: &str| {
        let ((mut hit, mut fill), plan) = left();
        hit.span.cut = Some(Cut::new(what));
        fill.span.span.cut = Some(Cut::new("the tenure ended while the fill span Waits"));
        Ok(((hit, fill), plan))
    };
    let undone = Stopped::Unfinished("environment".to_owned());
    let unreleased = || Err("release: WouldBlock".to_owned());
    let refused = Untenured::refused("the limit passed ahead of the first tenure".to_owned());
    let none = [JUDGED[1], JUDGED[3]];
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
            vec![("/teardown", json!("environment"))],
        ),
        (
            Ok((Ok(left()), clean())),
            unreleased,
            (&JUDGED, 0),
            LATE_US,
            false,
            vec![("/release", json!("release: WouldBlock"))],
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
    }
}

/// A run that holds no lock to publish under leaves each entry of the directory with its bytes, has nothing judged and
/// writes one line, its `RECORD`.
#[test]
fn a_run_with_no_lock_to_publish_under_writes_nothing_and_prints_no_line() {
    let stand = Stand::new("baseline", &JUDGED, 0);
    let held = || -> Vec<(String, Vec<u8>)> {
        let state = held_state(&stand.lock);
        let read = |name: String| (name.clone(), std::fs::read(state.join(name)).unwrap());
        names(&state).into_iter().map(read).collect()
    };
    let before = held();
    let behind = Behind::of(Ok((Ok(left()), Stopped::Clean)), whole);
    let ended = stand.end(false, LATE_US).ended(behind, stated());
    let record = ended.record.clone();
    let mut printed = Vec::new();
    let exit = finished_held(&stand.inputs, ended, false, &mut printed, || ());
    let printed = String::from_utf8(printed).unwrap();
    let lines: Vec<&str> = printed.lines().filter(|line| !line.is_empty()).collect();
    let [line] = lines[..] else {
        panic!("{printed}");
    };
    let line = line.strip_prefix("RECORD ").map(serde_json::from_str);
    let line: Value = line.unwrap().unwrap();
    assert_eq!((exit, &line["exit"]), (1, &json!(1)), "{printed}");
    let spans = |record: &Value| record["duties"]["spans"].clone();
    assert_eq!(spans(&line), spans(&record));
    assert!(before.iter().any(|(name, _)| name == "printed"));
    assert_eq!(held(), before);
}

/// A samples file of the fill span that is of another run is judged under no row, whichever of the four names in its header
/// is another's: the kind, the seed, the workload's digest or the run. The hit span's own row is printed all the same.
#[test]
fn a_fill_span_s_samples_of_another_run_print_no_row() {
    type Crossed = fn(&mut Header);
    let kept: Crossed = |_| ();
    let crossed: [(Crossed, &str, Option<&str>); 5] = [
        (kept, RUN, None),
        (|header| header.kind = "ebs".to_owned(), RUN, Some("judge")),
        (|header| header.seed = 6, RUN, Some("judge")),
        (
            |header| header.workload_sha256 = "0".repeat(64),
            RUN,
            Some("judge"),
        ),
        (kept, "made-run-2", Some("judge")),
    ];
    for (nth, (change, run, word)) in crossed.into_iter().enumerate() {
        let ((hit, mut fill), plan) = left();
        let mut named = header();
        change(&mut named);
        fill.samples = samples(&named, run);
        let stand = Stand::new("baseline", &JUDGED, 0);
        let behind = Behind::of(Ok((Ok(((hit, fill), plan)), Stopped::Clean)), whole);
        let ended = stand.end(true, LATE_US).ended(behind, stated());
        let lines = if word.is_none() { 5 } else { 2 };
        assert_eq!((ended.exit, ended.measures.len()), (0, lines), "{nth}");
        let fill = &ended.record["duties"]["spans"][1];
        let why = word.map(|_| "measure-judge exited 4");
        let told = ["printed", "withheld", "why"].map(|member| &fill[member]);
        assert_eq!(json!(told), json!([word.is_none(), word, why]), "{nth}");
    }
}

/// The spans stand apart. Each end of the fill span that a condition, the gate or a void holds back prints no line of it,
/// and `RECORD` keeps its counts, its log as the case writes it here for each end, and the word of why. The judge runs over
/// no samples of a fill span that is held back, but for the one end that the judge's own output makes. The hit span's two
/// lines are printed all the same, and the run exits with 0. The ends, by the condition or the clause that each fails:
///
/// - The first condition: a microsecond of gaps more than 5 percent of the span, and reads that bound no share.
/// - The second: one Publish inside the span.
/// - The third: a span that never opened, since no turn showed an open log behind two captures.
/// - The fourth, and the gate's one log: a closing sample of another session or of another start, and two samples of a log
///   that never opened.
/// - The fifth: a judge that printed no line of a fill, as over too few of them.
/// - The sixth: a get or a fill that was refused, and one that failed.
/// - The gate's other clauses: a sample that no turn read, a log that stood closed at the close, a sample whose own ends
///   contradict one another, an end that reads lower at the close, and a closing certified end one block above the opening
///   head.
/// - A loaded key that missed.
///
/// Between two logs, with one sample alone and over a closed or a contradicted one `RECORD` states no movement.
///
/// A hit span that is held back leaves the fill span's three lines standing as well.
#[test]
fn an_end_that_holds_the_fill_row_back_leaves_the_hit_row_printed() {
    type Change = fn(&mut Filled);
    type Reads = (&'static str, Value);
    type Held = (Change, &'static str, Option<&'static str>, Vec<Reads>);
    fn recorded(sampling: &mut Sampling) -> &mut Suffix {
        &mut sampling.ended.as_mut().unwrap().as_mut().unwrap().recorded
    }
    fn flight(fill: &mut Filled) -> &mut Flight {
        fill.span.flight.as_mut().unwrap()
    }
    let (gate, moved) = ("/gate", "/moved");
    let another = || vec![(gate, json!("another")), (moved, Value::Null)];
    let beside = |mut log: Vec<Reads>, end: &'static str, reads: Value| {
        log.push((end, reads));
        log
    };
    let of = |word: &str, end, reads| {
        beside(vec![(gate, word.into()), (moved, Value::Null)], end, reads)
    };
    let changes: Vec<Held> = vec![
        (
            |fill| flight(fill).idle.as_mut().unwrap().total_us += 1,
            "share",
            None,
            vec![],
        ),
        (
            |fill| fill.span.flight = Err("a count moved".to_owned()),
            "passes",
            Some("a count moved"),
            vec![],
        ),
        (
            |fill| flight(fill).adopted = 1,
            "adopted",
            Some("fewer than two Publishes were adopted"),
            vec![],
        ),
        (
            |fill| {
                (fill.opening, fill.closing, fill.opened_us) = Default::default();
                fill.span.cut = Some(Cut::new("the tenure ended while the fill span Waits"));
            },
            "cut",
            Some("the tenure ended while the fill span Waits"),
            vec![
                (gate, json!("unread")),
                (moved, Value::Null),
                ("/opening", Value::Null),
                ("/closing", Value::Null),
                ("/opening_held", json!(0)),
                ("/closing_held", json!(0)),
                ("/opened_us", Value::Null),
            ],
        ),
        (
            |fill| recorded(&mut fill.closing).session += 1,
            "log",
            Some("another"),
            beside(another(), "/closing/session", json!(8)),
        ),
        (
            |fill| recorded(&mut fill.closing).start += 1,
            "log",
            Some("another"),
            beside(another(), "/closing/start", json!(101)),
        ),
        (
            |fill| {
                recorded(&mut fill.opening).session = 0;
                recorded(&mut fill.closing).session = 0;
            },
            "log",
            Some("another"),
            beside(
                beside(another(), "/opening/session", json!(0)),
                "/closing/session",
                json!(0),
            ),
        ),
        (|_| {}, "judge", None, vec![]),
        (
            |fill| fill.span.counts.refused = 1,
            "requests",
            None,
            vec![],
        ),
        (|fill| fill.span.counts.failed = 1, "requests", None, vec![]),
        (
            |fill| fill.span.counts.fills_refused = 1,
            "requests",
            None,
            vec![],
        ),
        (
            |fill| fill.span.counts.fills_failed = 1,
            "requests",
            None,
            vec![],
        ),
        (
            |fill| fill.opening.ended = Some(Err(CaptureError::Unavailable)),
            "log",
            Some("unread"),
            of("unread", "/opening", Value::Null),
        ),
        (
            |fill| fill.closing.ended = Some(Err(CaptureError::Unavailable)),
            "log",
            Some("unread"),
            of("unread", "/closing", Value::Null),
        ),
        (
            |fill| fill.closing.ended.as_mut().unwrap().as_mut().unwrap().open = false,
            "log",
            Some("closed"),
            of("closed", "/closing/open", json!(false)),
        ),
        (
            |fill| recorded(&mut fill.closing).certified = 126,
            "log",
            Some("crossed"),
            of("crossed", "/closing/certified", json!(126)),
        ),
        (
            |fill| recorded(&mut fill.closing).end = 183,
            "log",
            Some("back"),
            vec![
                (gate, json!("back")),
                ("/moved/reserved", json!(-1)),
                ("/closing/reserved", json!(183)),
            ],
        ),
        (
            |fill| recorded(&mut fill.closing).certified = 121,
            "log",
            Some("idle"),
            vec![
                (gate, json!("idle")),
                ("/moved/certified", json!(11)),
                ("/closing/certified", json!(121)),
            ],
        ),
        (
            |fill| fill.loaded = 1,
            "loaded",
            Some("a loaded key missed"),
            vec![],
        ),
    ];
    for (nth, (change, word, why, ends)) in changes.into_iter().enumerate() {
        let ((hit, mut fill), plan) = left();
        change(&mut fill.span);
        let counts = fill.span.span.counts;
        let mut log = logged();
        for (end, reads) in ends {
            *log.pointer_mut(end).unwrap() = reads;
        }
        let (lines, runs) = match word {
            "judge" => (&JUDGED[1..], 2),
            _ => (&JUDGED[..], 1),
        };
        let stand = Stand::new("baseline", lines, 0);
        let behind = Behind::of(Ok((Ok(((hit, fill), plan)), Stopped::Clean)), whole);
        let ended = stand.end(true, LATE_US).ended(behind, stated());
        let (record, measures) = (&ended.record, &ended.measures);
        let told = format!("end {nth}, {word}: {measures:?}");
        assert_eq!((ended.exit, measures.len()), (0, 2), "{told}");
        let own = "\"target\": \"io2.hit-latency-p99-duties-capture\"";
        assert!(measures.iter().all(|line| line.contains(own)), "{told}");
        let words = stand.read("words").unwrap();
        assert_eq!(words.lines().count(), runs, "{told}");
        let spans = &record["duties"]["spans"];
        assert_eq!(spans[0]["printed"], true, "{told}");
        let members = ["printed", "withheld", "why", "relayed"];
        let members = members.map(|member| &spans[1][member]);
        assert_eq!(json!(members), json!([false, word, why, null]), "{told}");
        assert_eq!(spans[1]["log"], log, "{told}");
        let ends = [
            "completed",
            "refused",
            "failed",
            "fills_refused",
            "fills_failed",
        ];
        let counted = json!([
            counts.completed,
            counts.refused,
            counts.failed,
            counts.fills_refused,
            counts.fills_failed
        ]);
        assert_eq!(json!(ends.map(|member| &spans[1][member])), counted);
        assert!(stand.read(FILL_SAMPLES).is_some(), "{word}");
    }
    let ((mut hit, fill), plan) = left();
    hit.span.counts.refused = 1;
    let stand = Stand::new("baseline", &JUDGED, 0);
    let behind = Behind::of(Ok((Ok(((hit, fill), plan)), Stopped::Clean)), whole);
    let ended = stand.end(true, LATE_US).ended(behind, stated());
    assert_eq!(
        (ended.exit, ended.measures.len()),
        (0, 3),
        "{:?}",
        ended.measures
    );
    assert_eq!(ended.record["duties"]["spans"][0]["withheld"], "requests");
}
