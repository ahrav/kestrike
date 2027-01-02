//! `Figures::of` takes the closure in `BETWEEN` and calls it between its two reads of the samples files, so a case can change a unit's files after `judged` has read them.
//! `BETWEEN` is thread-local, so `Figures::of` calls a closure only on the test thread that set it.

use std::cell::Cell;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use super::super::command::{Asked, Call};
use super::super::unit::{Host, Refusal, host, in_host_time, read as units};
use super::{
    Burst, COUNT_MAX, Figures, Latency, P50, P99, QUANTILES, Requests, Shared, as_the_cell_ends,
    idle, ranked,
};
use crate::measure::samples::{PhaseName, Row, Samples};
use crate::measure::sha256;
use crate::measure::workload::Workload;
use crate::paths::tests::Scratch;
use crate::tools::measure_composed::member::split;

type Between = Option<Box<dyn FnOnce()>>;

thread_local! {
    pub(super) static BETWEEN: Cell<Between> = const { Cell::new(None) };
}

#[test]
fn a_samples_file_that_the_cell_wrote_closes_as_the_judge_asks() {
    let written = include_str!(
        "../../../../kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures/samples.jsonl"
    );
    let workload = include_bytes!(
        "../../../../kestrike/src/storage/device/spdk/hardware_tests/cell/plan_tests/composed/fixtures/workload.json"
    );
    let plain = split(workload).expect("a composed workload").plain;
    let workload = Workload::read(plain.as_bytes()).expect("the workload");
    let read = |text: &str| Samples::read(text.as_bytes()).expect("a samples file");
    let samples = read(written);
    assert_eq!(samples.phases().len(), 5);
    let mut own = written.to_owned();
    for name in [PhaseName::Steady, PhaseName::Restart] {
        let phase = samples.phase(name).expect("a phase of the run");
        let last = phase.rows().iter().map(Row::end_us).max();
        let end = |at: u64| format!("{{\"phase\":\"{}\",\"end_us\":{at}}}", name.word());
        let last = end(last.expect("a row"));
        assert!(own.contains(&end(phase.end_us())), "{last}");
        own = own.replace(&end(phase.end_us()), &last);
    }
    assert_eq!(as_the_cell_ends(&read(&own), &workload), Ok(()));
}

#[test]
fn a_count_above_the_limit_of_the_interval_keeps_its_nearest_rank_and_has_no_interval() {
    let [rank, low, high] = ranked(1 << 25, P99);
    assert_eq!(rank, Some(33_218_888));
    assert!(low.is_some() && low < rank && high > rank);
    let above = Some(33_218_889);
    assert_eq!(ranked(COUNT_MAX + 1, P99), [above, None, None]);
    let above = Some(16_777_217);
    assert_eq!(ranked(COUNT_MAX + 1, P50), [above, None, None]);
}

#[test]
fn an_owner_is_idle_under_one_tenth_of_an_even_share_also_where_most_owners_are() {
    assert_eq!(idle(&[19, 1]), None);
    assert_eq!(idle(&[20, 1]), Some(1));
    assert_eq!(idle(&[800, 1, 1, 1]), Some(1));
    assert_eq!(idle(&[10, 10, 0]), Some(2));
    assert_eq!(idle(&[0, 0]), Some(0));
}

fn read(burst: Burst, end_us: u64) -> Option<(u64, u64, Vec<u128>)> {
    let mut shared = Shared {
        name: PhaseName::Load,
        spans: vec![(1_000_000, end_us), (400_000, 40_000_000)],
        offered_us: u64::MAX,
        bytes: Vec::new(),
        requests: Requests::default(),
        burst,
        settled_bytes: vec![0; 2],
        ended: Vec::new(),
    };
    for (owner, row) in [
        (0, (21_000_000, 40)),
        (1, (1_500_000, 700)),
        (1, (26_000_000, 60)),
        (0, (20_999_999, 200)),
    ] {
        shared.count(owner, 1_000_000, row);
    }
    shared.ordered();
    let settled = shared.settled();
    settled.map(|settled| (settled.begin_us, settled.us, settled.bytes))
}

#[test]
fn a_settled_rate_leaves_out_the_burst_s_seconds_and_asks_five_behind_them() {
    let burst = Burst::Seconds(20);
    assert_eq!(
        read(burst, 26_000_000),
        Some((21_000_000, 5_000_000, vec![40, 60]))
    );
    assert_eq!(read(burst, 25_999_999), None);
    assert_eq!(read(burst, 2_000_000), None);
}

#[test]
fn a_settled_rate_leaves_out_each_owner_s_own_part_of_the_burst_s_bytes() {
    let lagging = (20_999_999, 9_000_001, vec![40, 60]);
    let later = (21_000_000, 9_000_000, vec![0, 60]);
    for (burst, settled, sum) in [
        (
            400,
            Some(lagging),
            "200 each: 700 at 1.5 s, 200 at 20.999999 s",
        ),
        (401, Some(later.clone()), "201 each: 200 + 40 at 21 s"),
        (480, Some(later), "240 each: 200 + 40 at 21 s"),
        (481, None, "241 each: owner 0 ends 240"),
    ] {
        assert_eq!(read(Burst::Bytes(burst), 30_000_000), settled, "{sum}");
    }
    assert_eq!(read(Burst::Bytes(1_001), 40_000_000), None);
}

#[test]
fn a_latency_of_no_request_has_no_quantile() {
    let none = Latency::of("fill-latency", &[], &QUANTILES, |_| true);
    let quantiles = none.submit_intended.map(|side| side.len());
    assert_eq!((none.count, quantiles), (0, [0, 0]));
}

#[test]
fn a_process_reads_the_host_s_clocks_in_the_first_time_namespace_or_on_a_kernel_with_none() {
    let scratch = Scratch::new("measure-host-namespaces");
    let (time, mnt) = (scratch.0.join("time"), scratch.0.join("mnt"));
    let kind = || in_host_time(&scratch.0).map_err(|error| error.kind());
    let refused = |why: &str| host(&scratch.0).err().is_some_and(|err| err.contains(why));
    assert_eq!(kind(), Err(ErrorKind::NotFound));
    assert!(refused("the time namespace is not read"));
    fs::write(&mnt, "").expect("the entry is made");
    assert_eq!(kind(), Ok(true));
    assert!(host(&scratch.0).is_ok());
    fs::write(&time, "").expect("the entry is made");
    assert_eq!(kind(), Ok(false));
    assert!(refused("another time namespace than the host's"));
    fs::remove_file(&time).expect("the entry goes");
    symlink(scratch.0.join("absent"), &time).expect("the link is made");
    assert_eq!(kind(), Err(ErrorKind::NotFound));
}

#[test]
fn completions_of_one_instant_are_cut_alike_in_either_order_of_the_owners() {
    let read = |instant: &[(usize, u64)], swapped: usize| {
        let mut shared = Shared {
            name: PhaseName::Load,
            spans: vec![(0, 9_000_000); 2],
            offered_us: u64::MAX,
            bytes: Vec::new(),
            requests: Requests::default(),
            burst: Burst::Bytes(100),
            settled_bytes: vec![0; 2],
            ended: Vec::new(),
        };
        let instant = instant.iter();
        let instant = instant.map(|(owner, bytes)| (*owner, (2_000_000, *bytes)));
        for (owner, row) in instant.chain([(1, (3_000_000, 7))]) {
            shared.count(owner ^ swapped, 0, row);
        }
        shared.ordered();
        let settled = shared.settled().expect("a settled part");
        let mut bytes = settled.bytes;
        bytes.rotate_left(swapped);
        (settled.begin_us, settled.us, bytes)
    };
    for instant in [
        &[(0, 300), (1, 120)][..],
        &[(0, 120), (1, 120)],
        &[(0, 50), (1, 60), (0, 70)],
    ] {
        for swapped in [0, 1] {
            let settled = read(instant, swapped);
            assert_eq!(settled, (2_000_000, 7_000_000, vec![0, 7]), "{instant:?}");
        }
    }
}

const WORKLOAD: &str = include_str!("../../../tests/measure/workload.json");
const SAMPLES: &str = include_str!("../../../tests/measure/samples.jsonl");
const LAST_US: u64 = 12_403_360;

fn whole() -> String {
    let mut text = SAMPLES.to_owned();
    for (golden, made) in [
        ("\"end_us\":5003600", "\"end_us\":5003570"),
        ("\"end_us\":8000000", "\"end_us\":7667010"),
        ("\"end_us\":12300000", "\"end_us\":11867000"),
        ("\"end_us\":12410000", "\"end_us\":12403360"),
        (
            "[12400960,12400960,12401760,\"fill\",3,1048576,\"acked\"]\n",
            "",
        ),
    ] {
        assert!(text.contains(golden), "{golden}");
        text = text.replace(golden, made);
    }
    text
}

fn made(scratch: &Scratch) -> (Call, PathBuf) {
    let dir = scratch.0.join("unit");
    fs::create_dir(&dir).expect("the unit's directory is made");
    let digest = |text: &str| sha256::hex(text.as_bytes());
    let (samples, workload, other) = (digest(&whole()), digest(WORKLOAD), digest("other"));
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let none = ["load", "steady", "saturation", "restart", "refill"]
        .map(|phase| format!("\"{phase}\":{{\"hit\":0,\"other\":0}}"));
    let head = "\"form\":1,\"run\":\"made-run-1\",\"cycle\":3";
    let nulls = ["cut", "teardown", "unstopped", "release", "judge", "limit"];
    let nulls = nulls.map(|mark| format!("\"{mark}\":null")).join(",");
    let record = format!(
        "{{{head},{nulls},\"kind\":\"made\",\"seed\":6,\"class\":\"baseline\",\
         \"commit\":\"{commit}\",\"executable_sha256\":\"{other}\",\"tools_sha256\":\"{other}\",\
         \"workload_sha256\":\"{workload}\",\"samples_sha256\":\"{samples}\",\"shape\":null,\
         \"cpus\":{{\"owner\":2}},\"kernel_read\":\"released\",\"measures\":8,\"verdict\":null,\
         \"exit\":0,\"gets_reported_from_draining\":{{{}}},\"generator\":{{\
         \"pattern_bytes\":67108864,\"pattern_us\":1,\"hit_bytes\":9437184,\
         \"compared_bytes\":9437184,\"span_us\":1000000,\"share_ppm\":0}}}}\n",
        none.join(",")
    );
    let identity = format!(
        "{{{head},\"bytes\":1073741824,\"serial\":\"made-1\",\"namespace\":\"nvme0n1\"}}\n"
    );
    for (name, text) in [
        ("cell-record", record),
        ("cell-identity", identity),
        ("cell-samples", whole()),
    ] {
        fs::write(dir.join(name), text).expect("a file of the unit");
    }
    let asked = Asked {
        owners: 1,
        units: vec![(dir.clone(), "made-1".to_owned())],
        ended: Vec::new(),
        run: "made-run-1".to_owned(),
        cycle: 3,
        workload: PathBuf::new(),
        commit: commit.to_owned(),
        executable: other,
        record: PathBuf::new(),
        bound_ppm: 250_000,
        burst_s: 20,
        burst_bytes: None,
    };
    let workload = Workload::read(WORKLOAD.as_bytes()).expect("the workload");
    let host = Host {
        product: None,
        boot_id: "made".to_owned(),
        booted_s: 0,
        now_us: LAST_US,
    };
    ((asked, workload, host), dir)
}

fn figured(call: &Call) -> Result<u128, Refusal> {
    let figures = units(call).and_then(|units| Figures::of(call, units))?;
    Ok(figures.phases[1].total())
}

#[test]
fn a_samples_file_that_changes_between_its_two_reads_gives_no_figure() {
    let scratch = Scratch::new("measure-host-between");
    let (call, dir) = made(&scratch);
    let steady = figured(&call).map_err(|refusal| refusal.why);
    assert_eq!(steady, Ok(5 << 20));
    let away = scratch.0.join("away");
    let (from, to) = (dir.clone(), away.clone());
    let moved = move || fs::rename(from, to).expect("the directory moves");
    BETWEEN.set(Some(Box::new(moved)));
    let steady = figured(&call).map_err(|refusal| refusal.why);
    assert_eq!(steady, Ok(5 << 20));
    fs::rename(&away, &dir).expect("the directory returns");
    let row = "7333617,\"get\",4,1048576,\"hit\"";
    let other = whole().replacen(row, &row.replace("hit", "refused"), 1);
    assert_ne!(other, whole());
    let changed = move || fs::write(dir.join("cell-samples"), other).expect("other samples");
    BETWEEN.set(Some(Box::new(changed)));
    let refusal = figured(&call).expect_err("the second read is of another file");
    let said = (refusal.word, refusal.serial.as_deref());
    assert_eq!(said, ("judge", Some("made-1")));
    assert!(refusal.why.contains("samples_sha256"), "{}", refusal.why);
}

#[test]
fn a_last_stamp_at_the_clock_s_reading_passes_and_one_microsecond_above_it_is_stale() {
    let scratch = Scratch::new("measure-host-clock");
    let (mut call, _) = made(&scratch);
    assert_eq!(figured(&call).map_err(|refusal| refusal.why), Ok(5 << 20));
    call.2.now_us = LAST_US - 1;
    let refusal = figured(&call).expect_err("the clock stands behind the last stamp");
    assert_eq!(refusal.word, "stale");
    let both = "ends at 12403360, above this boot's monotonic clock at 12403359";
    assert!(refusal.why.contains(both), "{}", refusal.why);
}
