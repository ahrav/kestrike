use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::inputs::{Kind, SHAPE, WORKLOAD};
use crate::record_tests::WRITTEN;
use crate::verify::{self, CHECK};
use crate::{
    Call, Ended, STATE_ROOT, driven, json, options, sha256, slow, taken, unbounded, workload,
};

const BENCH: &str = "campaign-perf/bench";

const DISK_BENCH: &str = "campaign-perf/nvme/bench";

const STAND_IN: &str = r#"#!/bin/sh
run=check-$$-1-000000001
state=$CAMPAIGN_PERF_STATE_ROOT/$run
kind=${STAND_IN_KIND-ebs}
compare=whole
if [ "$kind" = nvme ]; then compare=edges; fi
GENERATOR='{"compared_bytes":67108864,"hit_bytes":24576,"pattern_bytes":67108864,"pattern_us":200,"share_ppm":10000,"span_us":20000}'
workload=$(sha256sum < "$3/workload.json") || exit 128
workload=${workload%% *}
mkdir -p "$state" || exit 128
printf '%s\n' "$@" > "$state/arguments"
env > "$state/environment"
echo "verify: run $run: KESTRIKE_CELL_COMMIT 0123456789abcdef0123456789abcdef01234567 is the Git tree id of the checkout's files"
if [ -n "${STAND_IN_REPEAT-}" ]; then while echo "verify: run $run: the first line again"; do :; done; exit 141; fi
if [ "${STAND_IN_SAMPLES-}" = fifo ]; then mkfifo "$state/cell-samples" || exit 128; STAND_IN_SAMPLES=none; fi
if [ "${STAND_IN_SAMPLES-}" != none ]; then
cat > "$state/cell-samples" <<EOF
{"form":1,"kind":"${STAND_IN_HEADER_KIND-$kind}","seed":${STAND_IN_SEED-$7},"workload_sha256":"${STAND_IN_WORKLOAD-$workload}","run":"$run"}
{"phase":"load","begin_us":1}
[1,1,2,"fill",$7,8192,"${STAND_IN_FILLED-acked}"]
[2,2,10001,"fill",$7,8192,"${STAND_IN_FILLED-acked}"]
{"phase":"load","end_us":10001}
{"phase":"steady","begin_us":10002}
{"phase":"steady","end_us":10004}
{"phase":"saturation","begin_us":10005}
[10005,10005,10015,"get",$7,8192,"hit"]
[10005,10005,10008,"get",$7,8192,"hit"]
[10008,10008,10009,"get",$7,8192,"hit"]
{"phase":"saturation","end_us":30005}
{"phase":"restart","begin_us":30006,"command_us":30007}
{"phase":"restart","end_us":30009}
{"phase":"refill","begin_us":30010,"command_us":30011}
[30011,30011,30012,"fill",$7,8192,"acked"]
{"phase":"refill","end_us":30013}
EOF
fi
gets=3
if [ -n "${STAND_IN_UNSERVED-}" ]; then
  gets=4
  sed -i "s/^{\"phase\":\"saturation\",\"end_us\":30005}\$/[10009,10009,10010,\"get\",$7,8192,\"$STAND_IN_UNSERVED\"]\n&/" "$state/cell-samples"
fi
echo
digest() { sha256sum < "$1" | cut -d ' ' -f 1; }
samples=none
if [ -f "$state/cell-samples" ]; then samples=$(digest "$state/cell-samples"); fi
if [ -n "${STAND_IN_LATE_ROW-}" ]; then sed -i 's/,10015,/,10016,/' "$state/cell-samples"; fi
stated="\"samples_sha256\":\"$samples\","
if [ -n "${STAND_IN_UNDATED-}" ]; then stated=; fi
cat > "$state/cell-record" <<EOF
{"form":1,"exit":0,"compare":"${STAND_IN_COMPARE-$compare}","clock":"scripted","kind":"$kind","run":"${STAND_IN_RECORD_RUN-$run}","seed":$7,"workload_sha256":"$workload","shape":{"sha256":"${STAND_IN_SHAPE-$(digest "$3/shape.json")}"},$stated"executable_sha256":"${STAND_IN_EXECUTABLE-$(digest "${0%/*}/measure")}","generator":${STAND_IN_GENERATOR-$GENERATOR}}
EOF
echo 'MEASURE {"target": "'"$kind"'.hit-throughput", "value": 1052000849, "low": 1049531224, "high": 1053680042, "members": {"warm_install_run": 1048576}}'
echo 'MEASURE {"target": "'"$kind"'.fill-throughput", "value": 880321041, "low": 872847957, "high": 885643796, "members": {"warm_install_run": 1048576}}'
echo "BUSY {\"busy_ns\":20000000,\"busy_turns\":2,\"cpu_ns\":60000000,\"hits\":${STAND_IN_HITS-3},\"idle_turns\":5,\"owner_cpu_ns\":59000000,\"phase\":\"saturation\",\"span_us\":${STAND_IN_SPAN-20000}}"
if [ "${STAND_IN_FILL_BUSY-}" != none ]; then
echo "FILL-BUSY {\"busy_ns\":9000000,\"busy_turns\":4,\"cpu_ns\":30000000,\"fills\":${STAND_IN_FILLS-2},\"idle_turns\":6,\"made_ns\":${STAND_IN_MADE-2000000},\"owner_cpu_ns\":29000000,\"phase\":\"load\",\"span_us\":${STAND_IN_FILL_SPAN-10000}}"
fi
if [ -n "${STAND_IN_BYTES-}" ]; then printf '\377\n'; fi
if [ -n "${STAND_IN_SIGNAL-}" ]; then kill -s "$STAND_IN_SIGNAL" $$; fi
if [ -n "${STAND_IN_HOLD-}" ]; then sleep "$STAND_IN_HOLD" & fi
if [ "${STAND_IN_EXIT-0}" != 0 ]; then exit "$STAND_IN_EXIT"; fi
echo "verify: run $run: the saturation's $gets get rows hold 3 hits and no error row"
"#;

struct Scratch(PathBuf);

impl Scratch {
    fn new(case: &str) -> Self {
        let base = std::env::temp_dir();
        for attempt in 0..100u32 {
            let path = base.join(format!("driver-{case}-{}-{attempt}", std::process::id()));
            if fs::DirBuilder::new().mode(0o700).create(&path).is_ok() {
                return Self(path);
            }
        }
        panic!(
            "no scratch directory could be made under {}",
            base.display()
        );
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn script(path: &Path, text: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-c", "cat > \"$0\" && chmod 755 \"$0\""])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("the writer starts");
    let mut input = writer.stdin.take().expect("a pipe");
    input.write_all(text.as_bytes()).expect("written");
    drop(input);
    assert!(writer.wait().expect("the writer ends").success());
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct Rig {
    _scratch: Scratch,
    top: PathBuf,
    root: PathBuf,
}

const STATED: &str = "{\"kind\": \"ebs\", \"seeds\": [1, 2, 3, 4, 5]}\n";

const DISK_STATED: &str = "{\"kind\": \"nvme\", \"seeds\": [6, 7]}\n";

const RUN_FILE: &str = "{\"inputs\": \"campaign-perf/bench\", \"bytes\": 4096, \"limit_s\": 60}\n";

impl Rig {
    fn new(case: &str) -> Self {
        let scratch = Scratch::new(case);
        let (top, root) = (scratch.0.join("top"), scratch.0.join("state"));
        fs::create_dir_all(top.join("target/campaign-perf")).expect("made");
        fs::create_dir_all(top.join(BENCH)).expect("made");
        fs::create_dir(&root).expect("made");
        script(&top.join(CHECK), STAND_IN);
        fs::write(top.join(crate::MEASURE), "the published measure\n").expect("written");
        fs::write(top.join(BENCH).join(WORKLOAD), STATED).expect("written");
        fs::write(top.join(BENCH).join(SHAPE), "{}\n").expect("written");
        fs::write(top.join("run.json"), RUN_FILE).expect("written");
        Self {
            _scratch: scratch,
            top,
            root,
        }
    }

    fn local(case: &str) -> Self {
        Self::of(case, DISK_BENCH, DISK_STATED)
    }

    fn of(case: &str, inputs: &str, workload: &str) -> Self {
        let rig = Self::new(case);
        let bench = rig.top.join(inputs);
        fs::create_dir_all(&bench).expect("made");
        fs::write(bench.join(WORKLOAD), workload).expect("written");
        fs::write(bench.join(SHAPE), "{\"read_ops\": 8}\n").expect("written");
        let run_file = RUN_FILE.replace(BENCH, inputs);
        fs::write(rig.top.join("run.json"), run_file).expect("written");
        rig
    }

    fn call(&self, vars: &[(&str, &str)]) -> Call {
        let path = std::env::var_os("PATH").expect("a PATH");
        let root = self.root.clone().into_os_string();
        let mut all = vec![
            (OsString::from("PATH"), path),
            (OsString::from(STATE_ROOT), root),
        ];
        all.extend(
            vars.iter()
                .map(|(name, value)| (OsString::from(name), OsString::from(value))),
        );
        Call {
            top: self.top.clone(),
            arguments: vec![OsString::from("run.json")],
            vars: all,
            grace: Duration::from_secs(30),
        }
    }

    fn run(&self, call: &Call) -> (Result<(), Ended>, String) {
        let mut out = Vec::new();
        let ended = driven(call, &mut out, &mut slow::processor_ns);
        (ended, String::from_utf8(out).expect("UTF-8"))
    }

    fn driven(&self, vars: &[(&str, &str)]) -> (Result<(), Ended>, String) {
        self.run(&self.call(vars))
    }

    fn printed(&self, vars: &[(&str, &str)]) -> Vec<String> {
        let (ended, out) = self.driven(vars);
        assert_eq!(ended, Ok(()), "{out}");
        out.lines().map(str::to_owned).collect()
    }

    fn kept(&self, name: &str) -> String {
        let mut runs = fs::read_dir(&self.root).expect("the state root lists");
        let run = runs.next().expect("one run").expect("an entry").path();
        assert!(runs.next().is_none(), "one run directory");
        fs::read_to_string(run.join(name)).expect("the run's file reads")
    }
}

fn unknown(ended: (Result<(), Ended>, String), part: &str) {
    let (ended, out) = ended;
    assert!(
        matches!(&ended, Err(Ended::Unknown(reason)) if reason.contains(part)),
        "{part}: {ended:?}"
    );
    assert!(!out.contains("METRIC ") && !out.contains("WORK "), "{out}");
}

const BOUND: Duration = Duration::from_secs(10);

fn bounded<T: Send + 'static>(call: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || sender.send(call()));
    let ended = receiver.recv_timeout(BOUND);
    ended.expect("the call ends inside its bound")
}

fn driven_bounded(call: Call) -> (Result<(), Ended>, String) {
    bounded(move || {
        let mut out = Vec::new();
        let ended = driven(&call, &mut out, &mut slow::processor_ns);
        (ended, String::from_utf8(out).expect("UTF-8"))
    })
}

fn work(lines: &[String]) -> &str {
    let found: Vec<&str> = (lines.iter())
        .filter_map(|line| line.strip_prefix("WORK "))
        .collect();
    let [digest] = found.as_slice() else {
        panic!("one WORK line: {lines:?}");
    };
    digest
}

fn wanted_lines(
    kind: &str,
    (judge_seed, seed): (u64, u64),
    (inputs, workload): (&str, &str),
) -> Vec<String> {
    let folded = format!(
        "judge-seed {judge_seed}\nkind {kind}\nseed {seed}\nworkload {}\nphase load\nfill {seed} 8192 acked\n\
         phase steady\nphase saturation\nget {seed} 8192 hit\nphase restart\nphase refill\nfill {seed} 8192 acked\n",
        sha256::hex(workload.as_bytes())
    );
    vec![
        format!("driver: CAMPAIGN_SEED {judge_seed} takes seed {seed} of {inputs}/workload.json"),
        "METRIC busy_ns_per_hit=6666666.666667".to_owned(),
        "METRIC busy_ns_per_fill=3500000.000000".to_owned(),
        "METRIC hit_throughput=1052000849".to_owned(),
        "METRIC fill_throughput=880321041".to_owned(),
        "METRIC verified_hits=3".to_owned(),
        "METRIC hit_p99_us=10".to_owned(),
        "METRIC busy_ns=20000000".to_owned(),
        "METRIC acked_fills=2".to_owned(),
        "METRIC fill_ns=7000000".to_owned(),
        "METRIC made_ns=2000000".to_owned(),
        "METRIC cpu_ns=60000000".to_owned(),
        format!("WORK {}", sha256::hex(folded.as_bytes())),
    ]
}

#[test]
fn a_verified_run_prints_each_metric_once_and_one_work_line() {
    let rig = Rig::new("verified");
    let lines = rig.printed(&[("CAMPAIGN_SEED", "7"), ("CAMPAIGN_RUN", "4")]);
    assert_eq!(lines, wanted_lines("ebs", (7, 3), (BENCH, STATED)));
    assert_eq!(
        rig.kept("arguments"),
        "verify\n--inputs\ncampaign-perf/bench\n--bytes\n4096\n--seed\n3\n--limit-s\n60\n"
    );
    let environment = rig.kept("environment");
    assert!(
        environment.contains("CAMPAIGN_PERF_STATE_ROOT="),
        "{environment}"
    );
    for judge in verify::JUDGE_NAMES {
        assert!(!environment.contains(judge), "{judge}: {environment}");
    }
}

#[test]
fn one_judge_seed_gives_one_work_line_and_another_seed_another() {
    let rig = Rig::new("seeds");
    let first = rig.printed(&[("CAMPAIGN_SEED", "7")]);
    let again = Rig::new("seeds-again").printed(&[("CAMPAIGN_SEED", "7")]);
    assert_eq!(work(&first), work(&again));
    let same_workload_seed = Rig::new("seeds-12").printed(&[("CAMPAIGN_SEED", "12")]);
    assert_eq!(
        same_workload_seed[0],
        first[0].replace("CAMPAIGN_SEED 7", "CAMPAIGN_SEED 12")
    );
    assert_ne!(work(&same_workload_seed), work(&first));
    let other = Rig::new("seeds-8").printed(&[("CAMPAIGN_SEED", "8")]);
    assert!(other[0].contains("takes seed 4 of"), "{other:?}");
    assert_ne!(work(&other), work(&first));
    let largest = Rig::new("seeds-max").printed(&[("CAMPAIGN_SEED", "18446744073709551615")]);
    assert!(largest[0].contains("takes seed 1 of"), "{largest:?}");
}

#[test]
fn a_stretched_run_adds_a_spend_to_each_unit_s_time_and_keeps_every_other_line() {
    let rig = Rig::new("stretched");
    let plain = rig.printed(&[("CAMPAIGN_SEED", "7")]);
    let rig = Rig::new("stretched-fake");
    let mut now = 0u64;
    let mut clock = || {
        now += 1_000_000;
        Ok(now)
    };
    let mut out = Vec::new();
    let call = rig.call(&[("CAMPAIGN_SEED", "7"), ("CAMPAIGN_SLOW", "0.5")]);
    assert_eq!(driven(&call, &mut out, &mut clock), Ok(()));
    let slowed: Vec<String> = String::from_utf8(out)
        .expect("UTF-8")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(slowed[1], "METRIC busy_ns_per_hit=10000000.000000");
    assert_eq!(slowed[2], "METRIC busy_ns_per_fill=5500000.000000");
    assert_eq!(slowed[7], "METRIC busy_ns=30000000");
    assert_eq!(slowed[9], "METRIC fill_ns=11000000");
    let others =
        |lines: &[String]| [&lines[..1], &lines[3..7], &lines[8..9], &lines[10..]].concat();
    assert_eq!(others(&slowed), others(&plain));
    assert!(!rig.kept("environment").contains("CAMPAIGN_SLOW"));
    let rig = Rig::new("stretched-real");
    let real = rig.printed(&[("CAMPAIGN_SEED", "7"), ("CAMPAIGN_SLOW", "0.9")]);
    let busy_ns: u64 = (real[7]
        .strip_prefix("METRIC busy_ns=")
        .and_then(|text| text.parse().ok()))
    .expect("busy_ns");
    assert!(busy_ns >= 38_000_000, "{busy_ns}");
    assert_eq!(
        real[1],
        format!("METRIC busy_ns_per_hit={:.6}", busy_ns as f64 / 3.0)
    );
}

#[test]
fn a_run_of_a_local_disk_reads_the_rows_and_the_samples_of_its_own_kind() {
    let rig = Rig::local("nvme");
    let (seed, kind) = (("CAMPAIGN_SEED", "1"), ("STAND_IN_KIND", "nvme"));
    unknown(
        rig.driven(&[seed]),
        "no MEASURE line of nvme.hit-throughput",
    );
    let header = ("STAND_IN_HEADER_KIND", "ebs");
    unknown(
        rig.driven(&[seed, kind, header]),
        "kind ebs and seed 7, and the check ran",
    );
    let whole = ("STAND_IN_COMPARE", "whole");
    unknown(
        rig.driven(&[seed, kind, whole]),
        "cell-record: the record is of another compare than edges",
    );
    fs::remove_dir_all(&rig.root).expect("removed");
    fs::create_dir(&rig.root).expect("made");
    let lines = rig.printed(&[seed, kind]);
    let wanted = wanted_lines("nvme", (1, 7), (DISK_BENCH, DISK_STATED));
    assert_eq!(lines, wanted);
    let edges = Rig::new("unmade").printed(&[seed, ("STAND_IN_MADE", "0")]);
    assert_eq!(edges[2], "METRIC busy_ns_per_fill=4500000.000000");
    assert_eq!(
        rig.kept("arguments"),
        "verify\n--inputs\ncampaign-perf/nvme/bench\n--bytes\n4096\n--seed\n7\n--limit-s\n60\n"
    );
}

#[test]
fn a_run_of_kind_hdd_takes_the_whole_compare_and_reads_the_rows_of_its_own_kind() {
    let stated = "{\"kind\": \"hdd\", \"seeds\": [6, 7]}\n";
    let (seed, kind) = (("CAMPAIGN_SEED", "1"), ("STAND_IN_KIND", "hdd"));
    let rig = Rig::of("hdd", BENCH, stated);
    let lines = rig.printed(&[seed, kind]);
    assert_eq!(lines, wanted_lines("hdd", (1, 7), (BENCH, stated)));
    assert_eq!(
        rig.kept("arguments"),
        "verify\n--inputs\ncampaign-perf/bench\n--bytes\n4096\n--seed\n7\n--limit-s\n60\n"
    );
    let edges = ("STAND_IN_COMPARE", "edges");
    unknown(
        Rig::of("hdd-edges", BENCH, stated).driven(&[seed, kind, edges]),
        "cell-record: the record is of another compare than whole",
    );
    unknown(
        Rig::of("hdd-rows", BENCH, stated).driven(&[seed]),
        "no MEASURE line of hdd.hit-throughput",
    );
}

#[test]
fn the_check_s_status_other_than_0_ends_the_driver_with_that_status_and_no_metric() {
    for status in [1u8, 101, 128] {
        let rig = Rig::new("status");
        let exit = status.to_string();
        let (ended, out) = rig.driven(&[("CAMPAIGN_SEED", "7"), ("STAND_IN_EXIT", &exit)]);
        assert_eq!(ended, Err(Ended::Check(status, None)));
        assert_eq!(out.lines().count(), 1, "{out}");
    }
}

#[test]
fn the_check_s_status_other_than_0_stands_where_its_output_has_a_fault_or_stays_open() {
    let seed = ("CAMPAIGN_SEED", "7");
    let refused = ("STAND_IN_EXIT", "101");
    let bytes = ("STAND_IN_BYTES", "1");
    let rig = Rig::new("status-bytes");
    let (ended, out) = rig.driven(&[seed, refused, bytes]);
    assert!(matches!(ended, Err(Ended::Check(101, _))), "{ended:?}");
    assert_eq!(out.lines().count(), 1, "{out}");
    let rig = Rig::new("status-held");
    let mut call = rig.call(&[seed, refused, ("STAND_IN_HOLD", "3")]);
    call.grace = Duration::from_millis(200);
    let (ended, out) = rig.run(&call);
    assert!(matches!(ended, Err(Ended::Check(101, _))), "{ended:?}");
    assert_eq!(out.lines().count(), 1, "{out}");
    unknown(Rig::new("bytes").driven(&[seed, bytes]), "not UTF-8");
}

#[test]
fn a_fault_of_the_check_s_output_stands_beside_the_status_the_check_ended_with() {
    let seed = ("CAMPAIGN_SEED", "7");
    let refused = ("STAND_IN_EXIT", "101");
    let bytes = ("STAND_IN_BYTES", "1");
    let (ended, _) = Rig::new("fault-bytes").driven(&[seed, refused, bytes]);
    let Err(Ended::Check(101, Some(fault))) = ended else {
        panic!("{ended:?}");
    };
    assert!(fault.contains("not UTF-8"), "{fault}");
    let rig = Rig::new("fault-held");
    let mut call = rig.call(&[seed, refused, ("STAND_IN_HOLD", "3")]);
    call.grace = Duration::from_millis(200);
    let (ended, _) = rig.run(&call);
    let Err(Ended::Check(101, Some(fault))) = ended else {
        panic!("{ended:?}");
    };
    assert!(fault.contains("stayed open 0 seconds behind it"), "{fault}");
    let killed = ("STAND_IN_SIGNAL", "KILL");
    let (ended, _) = Rig::new("fault-signal").driven(&[seed, bytes, killed]);
    let Err(Ended::Unknown(reason)) = ended else {
        panic!("{ended:?}");
    };
    assert!(reason.contains("signal: 9"), "{reason}");
    assert!(reason.contains("not UTF-8"), "{reason}");
}

#[test]
fn a_run_the_driver_cannot_read_whole_ends_as_unknown_with_no_metric() {
    let seed = ("CAMPAIGN_SEED", "7");
    unknown(Rig::new("unset").driven(&[]), "CAMPAIGN_SEED is unset");
    unknown(
        Rig::new("letters").driven(&[("CAMPAIGN_SEED", "7x")]),
        "no whole number of 64 bits",
    );
    let past = ("CAMPAIGN_SEED", "18446744073709551616");
    unknown(
        Rig::new("past").driven(&[past]),
        "no whole number of 64 bits",
    );
    unknown(
        Rig::new("slow").driven(&[seed, ("CAMPAIGN_SLOW", "2")]),
        "CAMPAIGN_SLOW holds \"2\"",
    );
    let none = ("STAND_IN_SAMPLES", "none");
    unknown(
        Rig::new("no-samples").driven(&[seed, none]),
        "cell-samples cannot be read",
    );
    let other = ("STAND_IN_SEED", "9");
    unknown(
        Rig::new("other-seed").driven(&[seed, other]),
        "and seed 9, and the check ran",
    );
    let fewer = ("STAND_IN_HITS", "2");
    unknown(
        Rig::new("fewer").driven(&[seed, fewer]),
        "BUSY states 2 hits",
    );
    let no_line = ("STAND_IN_FILL_BUSY", "none");
    unknown(
        Rig::new("no-fill-line").driven(&[seed, no_line]),
        "0 FILL-BUSY lines",
    );
    for stated in ["3", "1"] {
        let fault = format!("the load holds 2 acknowledged fills, and FILL-BUSY states {stated}");
        let other = ("STAND_IN_FILLS", stated);
        unknown(Rig::new("other-fills").driven(&[seed, other]), &fault);
    }
    for (name, value, fault) in [
        ("STAND_IN_WORKLOAD", "ab", "a workload of SHA-256 ab, and"),
        (
            "STAND_IN_SHAPE",
            "ab",
            "the record is of another shape than",
        ),
        (
            "STAND_IN_COMPARE",
            "edges",
            "cell-record: the record is of another compare than whole",
        ),
        (
            "STAND_IN_EXECUTABLE",
            "ab",
            "cell-record: the record is of another executable than",
        ),
        (
            "STAND_IN_LATE_ROW",
            "1",
            "cell-samples: other bytes than the record states",
        ),
        (
            "STAND_IN_UNDATED",
            "1",
            "cell-record: the record states no digest of the samples file",
        ),
        (
            "STAND_IN_UNSERVED",
            "refused",
            "the saturation holds 4 get rows and 3 hits, and a figure needs hits alone",
        ),
        (
            "STAND_IN_UNSERVED",
            "miss",
            "the saturation holds 4 get rows and 3 hits, and a figure needs hits alone",
        ),
        (
            "STAND_IN_SPAN",
            "20001",
            "the saturation holds 20000 microseconds, and BUSY states 20001",
        ),
        (
            "STAND_IN_FILL_SPAN",
            "9999",
            "the load holds 10000 microseconds, and FILL-BUSY states 9999",
        ),
    ] {
        unknown(Rig::new("other").driven(&[seed, (name, value)]), fault);
    }
    let none = [("STAND_IN_FILLED", "refused"), ("STAND_IN_FILLS", "0")];
    unknown(
        Rig::new("no-fills").driven(&[seed, none[0], none[1]]),
        "the load holds 0 acknowledged fills in 7000000 ns",
    );
    let all = ("STAND_IN_MADE", "9000000");
    unknown(
        Rig::new("all-made").driven(&[seed, all]),
        "2 acknowledged fills in 0 ns",
    );
    let rig = Rig::new("held");
    let mut call = rig.call(&[seed, ("STAND_IN_HOLD", "3")]);
    call.grace = Duration::from_millis(200);
    unknown(rig.run(&call), "stayed open 0 seconds behind it");
}

#[test]
fn a_run_that_the_generator_bounds_or_whose_share_is_unknown_gives_no_figure() {
    let seed = ("CAMPAIGN_SEED", "7");
    let stated = |pattern_us: u64, share_ppm: &str, span_us: u64| {
        format!(
            "{{\"compared_bytes\":67108864,\"hit_bytes\":24576,\"pattern_bytes\":67108864,\"pattern_us\":{pattern_us},\"share_ppm\":{share_ppm},\"span_us\":{span_us}}}"
        )
    };
    let ran =
        |generator: &str| Rig::new("generator").driven(&[seed, ("STAND_IN_GENERATOR", generator)]);
    let (ended, out) = ran(&stated(4_999, "249950", 20_000));
    assert_eq!(ended, Ok(()));
    assert!(out.contains("METRIC busy_ns_per_hit="), "{out}");
    let merge = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/merge.rs";
    let bound = crate::GENERATOR_PPM.to_string();
    let twin = format!(
        "pub(crate) const BOUND_PPM: u64 = {}_{};",
        &bound[..3],
        &bound[3..]
    );
    assert!(tracked(merge).contains(&twin), "the cell's own bound");
    let floor = "pub(crate) const EDGES_BYTES: u64 = 2 * super::ops::BLOCK as u64;";
    let block = "pub(crate) const BLOCK: usize = 64;";
    let ops = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/ops.rs";
    assert!(tracked(merge).contains(floor) && tracked(ops).contains(block));
    assert_eq!(crate::HIT_BYTES, 2 * 64, "the cell's own floor");
    let measure = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/measure.rs";
    let pattern = "pub(crate) const PATTERN_BYTES: usize = 1 << 26;";
    assert!(
        tracked(measure).contains(pattern),
        "the probe's own pattern"
    );
    assert_eq!(crate::PATTERN_BYTES, 67_108_864);
    let compared = |bytes: u64, pattern_us: u64, share_ppm: &str| {
        let stated = stated(pattern_us, share_ppm, 20_000);
        let pattern = "\"compared_bytes\":67108864";
        stated.replace(pattern, &format!("\"compared_bytes\":{bytes}"))
    };
    // The stand-in's saturation holds three hits of 8,192 bytes. A whole compare reads each byte of
    // them, so its floor is their 24,576 bytes; an edges compare reads 128 bytes of each or more.
    let (ended, out) = ran(&compared(24_576, 200, "3"));
    assert_eq!(ended, Ok(()), "a whole compare at its floor: {out}");
    let local = |generator: &str| {
        let kind = ("STAND_IN_KIND", "nvme");
        let generator = ("STAND_IN_GENERATOR", generator);
        Rig::local("generator-edges").driven(&[("CAMPAIGN_SEED", "1"), kind, generator])
    };
    let (ended, out) = local(&compared(384, 200, "0"));
    assert_eq!(ended, Ok(()), "an edges compare at its floor: {out}");
    for bytes in [0, 383] {
        let fault =
            format!("generator.compared_bytes is {bytes}, and 3 hits take 128 each or more");
        unknown(local(&compared(bytes, 200, "0")), &fault);
    }
    for (generator, fault) in [
        (
            compared(24_575, 200, "3"),
            "generator.compared_bytes is 24575, and a whole compare reads the 24576 bytes of the saturation's hits or more",
        ),
        (
            compared(384, 200, "0"),
            "generator.compared_bytes is 384, and a whole compare reads the 24576 bytes of the saturation's hits or more",
        ),
        (compared(67_108_864, 0, "0"), "generator.pattern_us is 0"),
        (
            stated(200, "5000", 20_000)
                .replace("\"pattern_bytes\":67108864", "\"pattern_bytes\":134217728"),
            "generator.pattern_bytes is 134217728, and the probe's pattern holds 67108864",
        ),
        (
            stated(200, "10000", 20_000).replace("\"hit_bytes\":24576", "\"hit_bytes\":24575"),
            "generator.hit_bytes is 24575, and the saturation's hits hold 24576",
        ),
    ] {
        unknown(ran(&generator), fault);
    }
    let bounds = "the harness bounds the run: generator.share_ppm is 250000";
    unknown(ran(&stated(5_000, "250000", 20_000)), bounds);
    for (generator, fault) in [
        ("null".to_owned(), "generator is a value that is no object"),
        ("{}".to_owned(), "members are not exactly"),
        (
            stated(5_000, "null", 20_000),
            "generator.share_ppm is no whole number",
        ),
        (
            stated(5_000, "10000", 20_000),
            "which its own members do not give",
        ),
        (stated(200, "10000", 20_001), "the saturation holds 20000"),
    ] {
        unknown(ran(&generator), fault);
    }
    let other = ("STAND_IN_RECORD_RUN", "check-1-2-3");
    unknown(
        Rig::new("record-run").driven(&[seed, other]),
        "cell-record: the record is of another run",
    );
}

#[test]
fn the_share_of_a_generator_whose_two_byte_counts_differ_is_the_one_its_members_give() {
    let generator = |record: &str| {
        let record = json::parse(record).expect("the record reads");
        record.member("generator").cloned().expect("a generator")
    };
    let saturation = (60_000_366, 1, 168_659_701_190);
    let written = generator(WRITTEN);
    assert_eq!(unbounded(Some(&written), "edges", saturation), Ok(()));
    let refusal = unbounded(Some(&written), "whole", saturation).expect_err("fewer than the hits");
    let wanted = "generator.compared_bytes is 2932928189, and a whole compare reads the 168659701190 bytes of the saturation's hits or more";
    assert!(refusal.ends_with(wanted), "{refusal}");
    for (from, to) in [
        (
            r#""compared_bytes":2932928189"#,
            r#""compared_bytes":67108864"#,
        ),
        (
            r#""pattern_bytes":67108864"#,
            r#""pattern_bytes":2932928189"#,
        ),
    ] {
        assert_eq!(WRITTEN.matches(from).count(), 1, "{from}");
        let other = generator(&WRITTEN.replace(from, to));
        let refusal = unbounded(Some(&other), "edges", saturation).expect_err("another share");
        assert!(
            refusal.contains("generator.share_ppm is 10202, which its own members do not give"),
            "{refusal}"
        );
    }
}

#[test]
fn a_fifo_in_the_place_of_an_input_ends_as_unknown_with_no_wait_for_a_writer() {
    let seed = ("CAMPAIGN_SEED", "7");
    let fifo = |path: &Path| {
        let _ = fs::remove_file(path);
        let made = Command::new("mkfifo").arg(path).status();
        assert!(made.expect("mkfifo starts").success());
    };
    let rig = Rig::new("fifo-run-file");
    fifo(&rig.top.join("run.json"));
    let ended = driven_bounded(rig.call(&[seed]));
    unknown(ended, "run.json is no regular file");
    let rig = Rig::new("fifo-workload");
    fifo(&rig.top.join(BENCH).join(WORKLOAD));
    let ended = driven_bounded(rig.call(&[seed]));
    unknown(ended, "workload.json is no regular file");
    let rig = Rig::new("linked-workload");
    let (bench, kept) = (rig.top.join(BENCH), rig.top.join("kept.json"));
    fs::rename(bench.join(WORKLOAD), &kept).expect("moved");
    std::os::unix::fs::symlink(&kept, bench.join(WORKLOAD)).expect("linked");
    unknown(rig.driven(&[seed]), "workload.json is no regular file");
    let rig = Rig::new("fifo-samples");
    let samples = ("STAND_IN_SAMPLES", "fifo");
    let ended = driven_bounded(rig.call(&[seed, samples]));
    unknown(ended, "cell-samples is no regular file");
}

#[test]
fn a_reader_that_cannot_start_ends_as_unknown_and_the_check_ends_at_its_first_line() {
    let rig = Rig::new("no-reader");
    let call = rig.call(&[("CAMPAIGN_SEED", "7"), ("STAND_IN_REPEAT", "1")]);
    let options = verify::Options {
        inputs: BENCH.to_owned(),
        bytes: 4096,
        limit_s: 60,
    };
    let refusing = |stdout: std::process::ChildStdout| {
        drop(stdout);
        Err(std::io::Error::other("no thread"))
    };
    let ran =
        bounded(move || verify::ran(&call.top, &options, 3, &call.vars, call.grace, refusing));
    let refusal = ran.expect_err("a run with no reader");
    assert!(refusal.contains("cannot start: no thread"), "{refusal}");
    let ends = ["signal: 13", "exit status: 141"];
    assert!(ends.iter().any(|end| refusal.contains(end)), "{refusal}");
    assert!(
        rig.kept("environment")
            .contains("CAMPAIGN_PERF_STATE_ROOT=")
    );
}

#[test]
fn a_call_with_another_argument_count_run_file_or_state_root_ends_as_unknown() {
    let seed = ("CAMPAIGN_SEED", "7");
    let rig = Rig::new("arguments");
    let mut call = rig.call(&[seed]);
    call.arguments.clear();
    unknown(rig.run(&call), "the driver takes one run file");
    call.arguments = vec![OsString::from("run.json"), OsString::from("run.json")];
    unknown(rig.run(&call), "the driver takes one run file");
    call.arguments = vec![OsString::from("absent.json")];
    unknown(rig.run(&call), "absent.json cannot be read");
    call.arguments = vec![OsString::from("campaign-perf")];
    unknown(rig.run(&call), "campaign-perf is no regular file");
    for (text, fault) in [
        (
            r#""bytes": 4096, "limit_s": 60, "seed": 1"#,
            "members are not exactly",
        ),
        (r#""bytes": 4096"#, "members are not exactly"),
        (r#""bytes": 0, "limit_s": 60"#, "whole numbers above 0"),
        (r#""bytes": 4096, "limit_s": 60.5"#, "whole numbers above 0"),
        (
            r#""bytes": 4096, "bytes": 4096, "limit_s": 60"#,
            "stands twice",
        ),
    ] {
        let rig = Rig::new("run-file");
        let text = format!(r#"{{"inputs": "{BENCH}", {text}}}"#);
        fs::write(rig.top.join("run.json"), text).expect("written");
        unknown(rig.driven(&[seed]), fault);
    }
    for (inputs, fault) in [
        ("", "members are not exactly"),
        (r#""inputs": 1, "#, "inputs is no string"),
        (r#""inputs": "../bench", "#, "no path of plain names"),
        (
            r#""inputs": "/campaign-perf/bench", "#,
            "no path of plain names",
        ),
        (
            r#""inputs": "campaign-perf", "#,
            "campaign-perf/workload.json cannot be read",
        ),
        (r#""inputs": "linked", "#, "linked is no directory"),
    ] {
        let rig = Rig::new("run-file");
        std::os::unix::fs::symlink(BENCH, rig.top.join("linked")).expect("linked");
        let text = format!(r#"{{{inputs}"bytes": 4096, "limit_s": 60}}"#);
        fs::write(rig.top.join("run.json"), text).expect("written");
        unknown(rig.driven(&[seed]), fault);
    }
    let rig = Rig::new("state-root");
    let mut call = rig.call(&[seed]);
    call.vars.retain(|(name, _)| name != STATE_ROOT);
    unknown(rig.run(&call), "CAMPAIGN_PERF_STATE_ROOT is unset");
    call.vars
        .push((OsString::from(STATE_ROOT), OsString::from("state")));
    unknown(
        rig.run(&call),
        "CAMPAIGN_PERF_STATE_ROOT is no absolute path",
    );
    let rig = Rig::new("workload");
    fs::write(
        rig.top.join(BENCH).join(WORKLOAD),
        "{\"kind\": \"ebs\", \"seeds\": []}",
    )
    .expect("written");
    unknown(
        rig.driven(&[seed]),
        "seeds is no array of one whole number or more",
    );
    let rig = Rig::new("kind");
    fs::write(
        rig.top.join(BENCH).join(WORKLOAD),
        "{\"kind\": \"io2\", \"seeds\": [1]}",
    )
    .expect("written");
    unknown(rig.driven(&[seed]), "the workload's kind is \"io2\"");
    let rig = Rig::new("no-check");
    fs::remove_file(rig.top.join(CHECK)).expect("removed");
    unknown(rig.driven(&[seed]), "check cannot start");
}

fn tracked(path: &str) -> String {
    let path = repository().join(path);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

const CONTRACTS: [(&str, &str, Kind, &[&str]); 2] = [
    ("campaign-perf", "ebs-hit-path/run.json", Kind::Ebs, &[]),
    (
        "campaign-perf/nvme",
        "run.json",
        Kind::Nvme,
        &["--compare", "whole"],
    ),
];

#[test]
fn each_committed_run_file_holds_its_correctness_command_s_inputs_bytes_and_limit() {
    for (contract, run_file, _, compare) in CONTRACTS {
        let project = tracked(&format!("{contract}/project.toml"));
        let (_, rest) = project
            .split_once("\ncorrectness = [")
            .expect("the command stands");
        let (body, _) = rest.split_once(']').expect("the command closes");
        let words: Vec<&str> = body.split('"').skip(1).step_by(2).collect();
        let run = tracked(&format!("{contract}/bench/{run_file}"));
        let run = options(&run).expect("the run file reads");
        assert_eq!(run.inputs, format!("{contract}/bench"));
        let (bytes, limit_s) = (run.bytes.to_string(), run.limit_s.to_string());
        let wanted = [
            CHECK,
            "verify",
            "--inputs",
            &run.inputs,
            "--bytes",
            &bytes,
            "--seed",
            "1",
            "--limit-s",
            &limit_s,
        ];
        assert_eq!(words, [&wanted[..], compare].concat(), "{contract}");
    }
}

#[test]
fn each_committed_workload_s_seed_follows_the_judge_s_seed_by_its_remainder() {
    for (contract, _, kind, _) in CONTRACTS {
        let text = tracked(&format!("{contract}/bench/{WORKLOAD}"));
        let (read, seeds) = workload(&text).expect("the workload reads");
        assert_eq!((read, &seeds[..]), (kind, &[1, 2, 3, 4, 5][..]));
        assert_eq!(taken(&seeds, 0), Some(1));
        assert_eq!(taken(&seeds, 4), Some(5));
        assert_eq!(taken(&seeds, 5), Some(1));
        assert_eq!(taken(&seeds, 11_457_830_140_244_447_029), Some(5));
    }
    assert_eq!(taken(&[], 3), None);
}

#[test]
fn the_driver_prints_each_metric_the_committed_row_declares() {
    let ledger =
        json::parse(&tracked("campaign-perf/ledger/ebs-hit-path.json")).expect("the ledger reads");
    let rows = ledger
        .member("rows")
        .and_then(json::Value::items)
        .expect("rows");
    let [row] = rows else {
        panic!("one row");
    };
    let perf = row.member("perf").expect("perf");
    let bench: Vec<&str> = (perf
        .member("bench")
        .and_then(json::Value::items)
        .expect("bench"))
    .iter()
    .filter_map(json::Value::text)
    .collect();
    assert_eq!(
        bench,
        [
            "target/campaign-perf/driver",
            "campaign-perf/bench/ebs-hit-path/run.json"
        ]
    );
    let guardrails = perf
        .member("guardrails")
        .and_then(json::Value::items)
        .expect("guardrails");
    let mut declared: Vec<&str> = (guardrails.iter())
        .map(|guardrail| {
            guardrail
                .member("metric")
                .and_then(json::Value::text)
                .expect("a metric")
        })
        .collect();
    declared.push(
        perf.member("metric")
            .and_then(json::Value::text)
            .expect("the metric"),
    );
    assert_eq!(declared.len(), 5);
    let printed = Rig::new("declared").printed(&[("CAMPAIGN_SEED", "7")]);
    for metric in declared {
        let lines = printed
            .iter()
            .filter(|line| line.starts_with(&format!("METRIC {metric}=")));
        assert_eq!(lines.count(), 1, "{metric}");
    }
}
