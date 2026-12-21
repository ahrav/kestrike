//! The command against the program that writes a driver's file: a run of the measuring driver
//! on its stand-in client, read by `measure-pair lines`. The command's other cases read
//! fixture files written by hand in the form's text, which follow no edit of the driver. Here
//! the driver's own writer makes the file, so a change of the driver's header, phase lines,
//! rows or closing line that the reader does not take fails a case of this crate, for the forms
//! a clean run on the stand-in writes: no member of the client, no patch set of a native
//! install, the owner 0 and no instant of an engine's admission on every row, each
//! request a hit, a miss or an acknowledged fill, and a closing line of a run that closed.

use std::collections::BTreeMap;

use super::super::super::fixtures::{Desk, held, number, recorded, retried, rows, text};
use crate::measure::tape;
use crate::measure::workload::Workload;
use crate::tools::measure_drive::{
    Admission, Bound, Client, Counters, Decided, Pair, Patches, Phase, Plan, Poll, Port, StandIn,
    Tape, drive,
};

/// 30 requests a second for 2 seconds, a tenth of them misses, over 64 keys of four small
/// classes, with 4 requests in flight in a closed loop and one second of saturation.
const WORKLOAD: &str = r#"{
 "kind": "io2-served",
 "inputs": [],
 "sizes": {"object_bytes": [64, 123, 1883, 63], "metadata_bytes": [48, 48, 48, 0],
  "weights": [1, 1, 1, 1], "large_object_bytes": 1883, "volume_gib": 1,
  "population_objects": 64, "keys": "uniform"},
 "rates": {"concurrency": 4, "requests_per_second": 30, "miss_share": 0.1, "raw_flush": false},
 "durations": {"steady_s": 2, "saturation_s": 1, "restart_span_s": 2, "refill_cap_s": 1},
 "seeds": [1, 2]
}
"#;

/// [`WORKLOAD`] and the tape of its seed 1 under a plan of its values, as the driver's reader
/// takes them.
fn taped() -> (Workload, Tape) {
    let workload = Workload::read(WORKLOAD.as_bytes()).expect("the workload reads");
    let mut taped = Vec::new();
    tape::write(&workload, 1, &mut taped).expect("the tape is written");
    let taped = String::from_utf8(taped).expect("the tape is UTF-8");
    let plan = Plan::new(
        "pair",
        workload.object_bytes(),
        workload.metadata_bytes(),
        workload.concurrency(),
        workload.steady_s(),
        workload.saturation_s(),
        workload.sha256(),
    );
    let plan = plan.expect("the plan holds the workload's values");
    let tape = Tape::read(&taped, plan).expect("the driver's reader takes the tape");
    (workload, tape)
}

/// The stand-in behind a port and a runtime that count. At its answer `k`, counted from 0,
/// the six counts of its port are `k`, `2k`, `3k`, a missing count, `5k` and `6k`; it has
/// retried `10k` GETs; and a thread of its runtime has turned its poll `100k` times.
#[derive(Default)]
struct Counting {
    inner: StandIn,
    answers: u64,
}

impl Client for Counting {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.inner.poll(decided);
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.inner.members()
    }

    fn now_us(&self) -> u64 {
        self.inner.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.inner.unix_us()
    }

    fn bound(&mut self, _phase: Phase, _bound: Bound) -> Counters {
        let k = self.answers;
        self.answers += 1;
        Counters {
            port: Port {
                bw_in_allowance_exceeded: Some(k),
                bw_out_allowance_exceeded: Some(2 * k),
                pps_allowance_exceeded: Some(3 * k),
                conntrack_allowance_exceeded: None,
                linklocal_allowance_exceeded: Some(5 * k),
                rx_missed_frames: Some(6 * k),
            },
            handle: BTreeMap::from([("fetch.get_retries".to_owned(), 10 * k)]),
            poll: Poll::Runtime(Some(100 * k)),
        }
    }
}

/// The driver runs the workload's tape on its stand-in, stated as a build without debug
/// assertions that linked no native install, and the command takes the file it wrote: exit 0,
/// with both throughput lines, each line with the mark of a writer that linked no install as
/// the one member of its `members`.
/// The stand-in admits every request and decides it at its next turn, so each closed loop holds
/// the workload's 4 requests in flight through its whole span, and the record states a mean of
/// 4 for both. The record states the caller's form that the driver's header states, `polling`.
///
/// The load runs at the workload's concurrency, and its rows say so where its stamps do not:
/// each turn's four fills end at the stamp at which the next four start, so the stamps admit
/// eight requests in flight and force four, and the greatest `in_flight` of the phase's rows is
/// the four the stand-in held. The stand-in reports no instant of an engine's admission, so
/// every row's last member is `null`.
///
/// A patch set that the driver's caller states reaches the reader in the driver's own text:
/// with one digest stated four times no line carries a mark, and with no pair for the owner
/// each line carries `owner_unstated`.
///
/// The stand-in reads no port and keeps no counter. Each of the six snapshots the record
/// holds, the two of each phase, states `null` for each of the six counts, and so does each
/// difference: a missing count is never 0. Each latency line's note states the rise of the
/// client's GET retries as unknown. The driver's thread turns the stand-in's poll, so each of
/// the file's eight opening and closing lines states the driver's count of its turns, which
/// the reader takes and keeps for nothing.
#[test]
fn a_file_the_measuring_driver_writes_on_its_stand_in_is_read_at_exit_0() {
    let (workload, tape) = taped();
    let mut samples = Vec::new();
    let driven = drive(&mut StandIn::default(), &tape, false, None, &mut samples);
    assert!(driven.is_ok(), "the run closes: {driven:?}");
    let samples = String::from_utf8(samples).expect("the samples file is UTF-8");
    // The command is given the driver's own bytes: each line ends in one line feed and no
    // other byte, so the lines written again are the file.
    let lines: Vec<String> = samples.lines().map(str::to_owned).collect();
    assert_eq!(text(&lines), samples, "the driver's bytes");

    let desk = Desk::new();
    desk.put("workload.json", WORKLOAD);
    let (ended, record) = recorded(&desk, &lines, "record.json");
    for row in ["hit-throughput", "fill-throughput"] {
        let target = format!("\"io2-served.{row}\"");
        assert!(ended.out.contains(&target), "{row}: {:?}", ended.err);
    }
    let mark = ", \"members\": {\"no_install\": 1}}";
    assert!(
        ended.out.lines().all(|line| line.ends_with(mark)),
        "{}",
        ended.out
    );
    let means = r#"{"load": 4.0, "saturation": 4.0}"#;
    assert_eq!(held(&record, &["in_flight_mean"]), means);
    assert_eq!(held(&record, &["debug_assertions"]), "false");
    assert_eq!(held(&record, &["caller"]), "\"polling\"");
    let stated = |phase: &str| {
        let stated = lines[rows(&lines, phase)].iter().map(|row| number(row, 11));
        stated.max().expect("the phase holds a row")
    };
    assert_eq!(stated("load"), workload.concurrency());
    assert_eq!(held(&record, &["in_flight", "load"]), "4");
    assert_eq!(held(&record, &["in_flight_most", "load"]), "8");
    for phase in ["load", "steady", "saturation"] {
        let rows = &lines[rows(&lines, phase)];
        let unstamped = rows.iter().all(|row| row.ends_with(",null]"));
        assert!(!rows.is_empty() && unstamped, "{phase}");
    }
    let none = "[null, null, null, null, null, null]";
    let phase = format!("{{\"begin\": {none}, \"end\": {none}, \"difference\": {none}}}");
    let counters = format!("{{\"load\": {phase}, \"steady\": {phase}, \"saturation\": {phase}}}");
    assert_eq!(held(&record, &["counters"]), counters);
    let bounds = lines.iter().filter(|line| line.starts_with("{\"phase\":"));
    let turned = bounds.filter(|line| line.contains(",\"handle_counters\":{},\"poll_turns\":"));
    assert_eq!(turned.count(), 8);
    let retries = ended
        .err
        .iter()
        .filter(|note| note.contains("fetch.get_retries"));
    let retries: Vec<&String> = retries.collect();
    let latency = [
        "hit-latency-p50",
        "hit-latency-p90",
        "hit-latency-p99",
        "hit-latency-large-p99",
        "fill-latency-p99",
    ];
    let printed = latency
        .iter()
        .filter(|row| ended.out.contains(&format!("\"io2-served.{row}\"")));
    let printed: Vec<&str> = printed.copied().collect();
    assert!(!printed.is_empty(), "{}", ended.out);
    assert_eq!(
        retries,
        retried(&printed, "is unknown").iter().collect::<Vec<_>>()
    );

    let digest = "c4".repeat(32);
    let pair = Pair::new(Some(&digest), &digest).expect("a pair of one digest");
    let unstated = ", \"members\": {\"owner_unstated\": 1}}";
    for (owner, mark) in [(Some(pair.clone()), None), (None, Some(unstated))] {
        let patches = Patches {
            client: pair.clone(),
            owner,
        };
        let mut stated = Vec::new();
        let driven = drive(
            &mut StandIn::default(),
            &tape,
            false,
            Some(&patches),
            &mut stated,
        );
        assert!(driven.is_ok(), "the run closes: {driven:?}");
        let stated = String::from_utf8(stated).expect("the samples file is UTF-8");
        let marked = desk.file(&stated, &[]);
        assert_eq!(marked.code, 0, "{:?}", marked.err);
        assert_eq!(marked.out.lines().count(), ended.out.lines().count());
        let carried = |line: &str| match mark {
            Some(mark) => line.ends_with(mark),
            None => !line.contains("members"),
        };
        assert!(marked.out.lines().all(carried), "{}", marked.out);
    }
}

/// What a client answers at a phase's bounds reaches the record through the driver's own
/// writer and the command's reader: the driver asks [`Counting`] eight times, at the two
/// bounds of the load, of the steady phase, of the read-back and of the saturation, and writes
/// each answer into that bound's line. The record states the port's counts of the answers 0
/// and 1 for the load, 2 and 3 for the steady phase and 6 and 7 for the saturation, each
/// count's difference of one answer's step, and the fourth count as missing by itself in every
/// reading and difference; the read-back's answers 4 and 5 enter no member. Each latency
/// line's note states a rise of 10 GET retries over the steady phase, the answer 3 less the
/// answer 2. Each of the eight lines states the runtime's count of its poll's turns and not
/// the driver's count of its own. A writer that set a count in another place and a reader that
/// took the answers of other bounds fail here.
#[test]
fn a_client_s_answers_at_each_bound_reach_the_record_and_the_notes_through_the_driver() {
    let (_, tape) = taped();
    let mut samples = Vec::new();
    let mut client = Counting::default();
    let driven = drive(&mut client, &tape, false, None, &mut samples);
    assert!(driven.is_ok(), "the run closes: {driven:?}");
    assert_eq!(client.answers, 8);
    let samples = String::from_utf8(samples).expect("the samples file is UTF-8");
    let lines: Vec<String> = samples.lines().map(str::to_owned).collect();
    let bounds = lines.iter().filter(|line| line.starts_with("{\"phase\":"));
    for (k, line) in bounds.enumerate() {
        let turns = format!(",\"poll_turns\":{}}}", 100 * k);
        assert!(line.ends_with(&turns), "{line}");
    }

    let desk = Desk::new();
    desk.put("workload.json", WORKLOAD);
    let (ended, record) = recorded(&desk, &lines, "record.json");
    let step = "\"difference\": [1, 2, 3, null, 5, 6]";
    let counters = format!(
        "{{\"load\": {{\"begin\": [0, 0, 0, null, 0, 0], \"end\": [1, 2, 3, null, 5, 6], {step}}}, \
         \"steady\": {{\"begin\": [2, 4, 6, null, 10, 12], \"end\": [3, 6, 9, null, 15, 18], {step}}}, \
         \"saturation\": {{\"begin\": [6, 12, 18, null, 30, 36], \
         \"end\": [7, 14, 21, null, 35, 42], {step}}}}}"
    );
    assert_eq!(held(&record, &["counters"]), counters);
    let retries = ended
        .err
        .iter()
        .filter(|note| note.contains("fetch.get_retries"));
    let retries: Vec<&String> = retries.collect();
    assert!(!retries.is_empty(), "{:?}", ended.err);
    let risen = ": phase steady: the rise of the client's fetch.get_retries is 10";
    assert!(
        retries.iter().all(|note| note.ends_with(risen)),
        "{retries:?}"
    );
}
