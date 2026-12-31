//! The command against the program that writes a driver's file: a run of the measuring driver
//! on its stand-in client, read by `measure-pair lines`. The command's other cases read
//! fixture files written by hand in the form's text, which follow no edit of the driver. Here
//! the driver's own writer makes the file, so a change of the driver's header, phase lines,
//! rows or closing line that the reader does not take fails a case of this crate, for the forms
//! a clean run on the stand-in writes: no member of the client, no patch set of a native
//! install, the owner 0 and no instant of an engine's admission on every row, each
//! request a hit, a miss or an acknowledged fill, and a closing line of a run that closed. The
//! file's last case adds the forms of a run that did not go clean: a refused fill, a miss in
//! the saturation, and the `failed` line of a run that stopped at a hit.

use std::collections::BTreeMap;
use std::io::BufWriter;

use super::super::super::fixtures::{Desk, held, member, number, recorded, retried, rows, text};
use super::super::Ended;
use super::targets;
use crate::measure::tape;
use crate::measure::workload::Workload;
use crate::tools::measure_drive::{
    Admission, Bound, Cause, Client, Counters, Decided, Decision, Pair, Patches, Phase, Plan, Poll,
    Port, Readings, StandIn, Stop, Tape, drive,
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
pub(super) fn taped() -> (Workload, Tape) {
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
/// retried `10k^2` GETs, so the retries rise by another amount between each two answers; and
/// a thread of its runtime has turned its poll `100k` times. Where `timed` is set, that thread
/// has run `1000 + 10k^2` microseconds of CPU time and its longest turn is of `20 + k`
/// microseconds, at every answer; a client that sets it not answers neither time. Where
/// `named` holds a name, its
/// answer `at`, the answer 0 of a client that sets none, states one counter more under that
/// name, at 7, and where `member` holds one, its header states one member under that name,
/// at 7.
#[derive(Default)]
struct Counting {
    inner: StandIn,
    answers: u64,
    named: String,
    at: u64,
    member: String,
    timed: bool,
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
        let mut members = BTreeMap::new();
        if !self.member.is_empty() {
            members.insert(self.member.clone(), 7);
        }
        members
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
        let mut handle = BTreeMap::from([("fetch.get_retries".to_owned(), 10 * k * k)]);
        if k == self.at && !self.named.is_empty() {
            handle.insert(self.named.clone(), 7);
        }
        Counters {
            port: Port {
                bw_in_allowance_exceeded: Some(k),
                bw_out_allowance_exceeded: Some(2 * k),
                pps_allowance_exceeded: Some(3 * k),
                conntrack_allowance_exceeded: None,
                linklocal_allowance_exceeded: Some(5 * k),
                rx_missed_frames: Some(6 * k),
            },
            handle,
            poll: Poll::Runtime(Readings {
                turns: Some(100 * k),
                cpu_us: self.timed.then_some(1_000 + 10 * k * k),
                longest_us: self.timed.then_some(20 + k),
            }),
        }
    }
}

/// The run of the driver on `client` over `tape`, stated as a build without debug assertions
/// that linked no native install: how the run ended and the samples file it left.
fn ran(client: &mut Counting, tape: &Tape) -> (Result<(), Stop>, String) {
    let mut samples = Vec::new();
    let driven = drive(client, tape, false, None, &mut samples);
    let samples = String::from_utf8(samples).expect("the samples file is UTF-8");
    (driven, samples)
}

/// Holds that `ended` prints a latency line and gives one note on the client's GET retries
/// for each latency line it prints, in the lines' order and each with `rise` as the steady
/// phase's rise, and no other note on them.
fn retries_noted(ended: &Ended, rise: &str) {
    let notes = ended
        .err
        .iter()
        .filter(|note| note.contains("fetch.get_retries"));
    let notes: Vec<&String> = notes.collect();
    let targets = targets(&ended.out);
    let rows = targets
        .iter()
        .filter_map(|target| target.strip_prefix("io2-served."));
    let due: Vec<String> = rows.flat_map(|row| retried(&[row], rise)).collect();
    assert!(!due.is_empty(), "{}", ended.out);
    assert_eq!(notes, due.iter().collect::<Vec<_>>());
}

/// The driver runs the workload's tape on its stand-in, stated as a build without debug
/// assertions that linked no native install, and the command takes the file it wrote: exit 0,
/// with both throughput lines. Each line appends `"no_install": 1` after the record's
/// `"stand_in": 1` in `members`.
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
/// the file's eight opening and closing lines states the driver's count of its turns. The
/// reader holds six of the eight, those of `load`, `steady` and `saturation`, to the rule on
/// a phase's two counts and keeps them for the record's `poll`, and keeps the two of
/// `read_back` for nothing.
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
    let mark = ", \"members\": {\"stand_in\": 1, \"no_install\": 1}}";
    assert!(
        ended.out.lines().all(|line| line.ends_with(mark)),
        "{}",
        ended.out
    );
    assert_eq!(held(&record, &["members"]), "{\"stand_in\": 1}");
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
    retries_noted(&ended, "is unknown");

    let digest = "c4".repeat(32);
    let pair = Pair::new(Some(&digest), &digest).expect("a pair of one digest");
    let unstated = ", \"members\": {\"stand_in\": 1, \"owner_unstated\": 1}}";
    let named = ", \"members\": {\"stand_in\": 1}}";
    for (owner, mark) in [(Some(pair.clone()), named), (None, unstated)] {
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
        let carried = |line: &str| line.ends_with(mark);
        assert!(marked.out.lines().all(carried), "{}", marked.out);
    }
}

/// What a client answers at a phase's bounds reaches the record through the driver's own
/// writer and the command's reader: the driver asks [`Counting`] eight times, at the two
/// bounds of the load, of the steady phase, of the read-back and of the saturation, and writes
/// each answer into that bound's line. The record states the port's counts of the answers 0
/// and 1 for the load, 2 and 3 for the steady phase and 6 and 7 for the saturation, each
/// count's difference of one answer's step, and the fourth count as missing by itself in every
/// reading and difference; the read-back's answers 4 and 5 enter no member. The client's GET
/// retries rise by another amount over each phase: they stand at 0, 10, 40, 90, 160, 250, 360
/// and 490 at the eight answers, so they rise by 10 over the load, by 50 over the steady
/// phase, by 90 over the read-back and by 130 over the saturation. The command gives one note
/// for each latency line it prints and no other note on the retries, and each states the
/// steady phase's own rise, 50, the answer 3 less the answer 2. Each of the eight lines states
/// the runtime's count of its poll's turns and not
/// the driver's count of its own. A writer that set a count in another place, a reader that
/// took the answers of other bounds and a note that states the rise over another phase's two
/// lines under the steady phase's name, the load's 10 among them, fail here.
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
    assert_eq!(text(&lines), samples, "the driver's bytes");
    let (ended, record) = recorded(&desk, &lines, "record.json");
    let step = "\"difference\": [1, 2, 3, null, 5, 6]";
    let counters = format!(
        "{{\"load\": {{\"begin\": [0, 0, 0, null, 0, 0], \"end\": [1, 2, 3, null, 5, 6], {step}}}, \
         \"steady\": {{\"begin\": [2, 4, 6, null, 10, 12], \"end\": [3, 6, 9, null, 15, 18], {step}}}, \
         \"saturation\": {{\"begin\": [6, 12, 18, null, 30, 36], \
         \"end\": [7, 14, 21, null, 35, 42], {step}}}}}"
    );
    assert_eq!(held(&record, &["counters"]), counters);
    retries_noted(&ended, "is 50");
}

/// The polling thread's two times reach the record through the driver's own writer and the
/// command's reader, with no byte of the file changed between them. [`Counting`] with its
/// times answers, at each of the eight bounds, a CPU time of 1,000 microseconds and ten more
/// for each square of the answer's place, and a longest turn of 20 and one more for each
/// answer ahead of it, at the opening bounds as well. The writer leaves the longest turn off
/// each opening line, where the reader takes none, and the record's `poll` states for the
/// load, the steady phase and the saturation the CPU time's rise over the phase's two
/// answers, 10, 50 and 130, the hundred turns between them, and the closing answer's longest
/// turn, 21, 23 and 27; the read-back's answers 4 and 5 enter no member. A writer and a
/// reader that differ on a member's name or place, a reader that takes another bound's
/// reading and a writer that states a longest turn on an opening line fail here, which lines
/// made by hand do not show.
#[test]
fn the_polling_thread_s_two_times_reach_the_record_through_the_driver() {
    let (_, tape) = taped();
    let mut samples = Vec::new();
    let mut client = Counting {
        timed: true,
        ..Counting::default()
    };
    let driven = drive(&mut client, &tape, false, None, &mut samples);
    assert!(driven.is_ok(), "the run closes: {driven:?}");
    assert_eq!(client.answers, 8);
    let samples = String::from_utf8(samples).expect("the samples file is UTF-8");
    let lines: Vec<String> = samples.lines().map(str::to_owned).collect();
    let bounds = lines.iter().filter(|line| line.starts_with("{\"phase\":"));
    for (k, line) in (0u64..).zip(bounds) {
        let cpu_us = 1_000 + 10 * k * k;
        let cpu = format!(",\"poll_turns\":{},\"poll_cpu_us\":{cpu_us}", 100 * k);
        let times = match k % 2 {
            1 => format!("{cpu},\"poll_longest_us\":{}}}", 20 + k),
            _ => format!("{cpu}}}"),
        };
        assert!(line.ends_with(&times), "{line}");
    }

    let desk = Desk::new();
    desk.put("workload.json", WORKLOAD);
    assert_eq!(text(&lines), samples, "the driver's bytes");
    let (_, record) = recorded(&desk, &lines, "record.json");
    let poll = concat!(
        r#"{"load": {"cpu_us": 10, "turns": 100, "longest_us": 21}, "#,
        r#""steady": {"cpu_us": 50, "turns": 100, "longest_us": 23}, "#,
        r#""saturation": {"cpu_us": 130, "turns": 100, "longest_us": 27}, "#,
        r#""longest_span": "turn-call"}"#,
    );
    assert_eq!(held(&record, &["poll"]), poll);
}

/// The command's reader refuses no line of the client's names that the driver's writer
/// writes for its length: the writer holds the header and a phase line to the bound the
/// reader holds them to. The
/// load's opening line of a run on [`Counting`] is, with a second counter of an empty name,
/// `{"phase":"load","begin_us":0,"counters":[0,0,0,null,0,0],"handle_counters":{"":7,
/// "fetch.get_retries":0},"poll_turns":0}`: the answer 0 at the stand-in's clock of 0. A name
/// that opens with a quote, two bytes in the line, and a letter of two bytes and fills that
/// line to 65,536 bytes gives a run that closes, and the command takes the
/// driver's own bytes at exit 0. With one byte more in the name the driver stops at that line
/// with the writer's refusal: the file holds the header and no byte behind it, so no closing
/// line vouches for a file the command would refuse for that line's length. A buffered
/// writer that the caller keeps, with room for the header, holds the same bytes under its
/// buffer at the driver's return: the stop leaves the lines ahead of the refused one in the
/// file.
///
/// The header of that run holds no member. A member's name that fills it to 65,536 bytes
/// gives a run that closes and a file the command takes at exit 0. With one byte more the
/// driver stops ahead of the file's first byte and asks the client for no bound.
///
/// The case rejects a writer with no bound or with another than the reader's, under which
/// the longer run closes or the command refuses the shorter one's file, a reader whose bound
/// of line 1 stands a byte under the writer's, a driver that goes on behind a line its
/// writer refused, and a writer that refuses a line and leaves the lines ahead of it in a
/// buffer.
#[test]
fn a_run_closes_on_a_phase_line_at_the_reader_s_bound_and_stops_a_byte_past_it() {
    let (_, tape) = taped();
    let frame = "{\"phase\":\"load\",\"begin_us\":0,\"counters\":[0,0,0,null,0,0],\
                 \"handle_counters\":{\"\":7,\"fetch.get_retries\":0},\"poll_turns\":0}";
    let counter = |bytes: usize| Counting {
        named: format!("\"\u{e9}{}", "a".repeat(bytes - frame.len() - 4)),
        ..Counting::default()
    };
    let (driven, samples) = ran(&mut counter(65_536), &tape);
    assert!(driven.is_ok(), "the run closes: {driven:?}");
    let lines: Vec<String> = samples.lines().map(str::to_owned).collect();
    let opening = frame.replace(
        "\"\":7",
        &format!("\"\\\"\u{e9}{}\":7", "a".repeat(65_536 - frame.len() - 4)),
    );
    assert_eq!((lines[1].len(), &lines[1]), (65_536, &opening));
    let desk = Desk::new();
    desk.put("workload.json", WORKLOAD);
    let ended = desk.file(&samples, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert!(!ended.out.is_empty(), "the command prints its lines");

    let (driven, stopped) = ran(&mut counter(65_537), &tape);
    let Err(Stop::Write(refused)) = driven else {
        panic!("the run stops at the line its writer refuses: {driven:?}");
    };
    let reason = "the opening line of load holds 65537 bytes, and a line that holds the client's \
                  names holds at most 65536";
    assert_eq!(refused.to_string(), reason);
    assert_eq!(
        stopped,
        format!("{}\n", lines[0]),
        "the header and no byte more"
    );
    let mut kept = BufWriter::with_capacity(1 << 20, Vec::new());
    let driven = drive(&mut counter(65_537), &tape, false, None, &mut kept);
    assert!(matches!(driven, Err(Stop::Write(_))), "{driven:?}");
    assert_eq!(kept.get_ref().as_slice(), stopped.as_bytes());

    let bare = &lines[0];
    assert_eq!(bare.matches("\"members\":{}").count(), 1, "{bare}");
    let member = |bytes: usize| Counting {
        member: "m".repeat(bytes - bare.len() - "\"\":7".len()),
        ..Counting::default()
    };
    let mut client = member(65_536);
    let (driven, samples) = ran(&mut client, &tape);
    assert!(driven.is_ok(), "the run closes: {driven:?}");
    let named = format!("\"members\":{{\"{}\":7}}", client.member);
    let header = bare.replace("\"members\":{}", &named);
    let first = samples.lines().next().expect("the file holds a header");
    assert_eq!((first.len(), first), (65_536, header.as_str()));
    let ended = desk.file(&samples, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert!(!ended.out.is_empty(), "the command prints its lines");

    let mut client = member(65_537);
    let (driven, stopped) = ran(&mut client, &tape);
    let Err(Stop::Write(refused)) = driven else {
        panic!("the run stops at the header its writer refuses: {driven:?}");
    };
    let reason = "the header holds 65537 bytes, and a line that holds the client's names holds \
                  at most 65536";
    assert_eq!(refused.to_string(), reason);
    assert_eq!((stopped.as_str(), client.answers), ("", 0));
}

/// The writer holds a phase's closing line to the reader's bound as it holds the opening
/// line, and the driver stops at a closing line its writer refuses. The load's closing line
/// of a run on [`Counting`] is, with a second counter of an empty name at the client's answer
/// 1, `{"phase":"load","end_us":16000,"counters":[1,2,3,null,5,6],"handle_counters":{"":7,
/// "fetch.get_retries":10},"poll_turns":100}`: the stand-in decides the load's 64 fills four
/// a turn of 1,000 microseconds, so the load ends at 16,000. A name that opens with a quote
/// and a letter of two bytes and fills that line to 65,536 bytes gives a run that closes: the
/// line stands behind the header, the load's opening line and its 64 rows, and the command
/// takes the driver's own bytes at exit 0. With one byte more in the name the driver stops at
/// that line with the writer's refusal, behind the client's second answer and ahead of every
/// later phase: the file holds the lines that stand ahead of the closing line in the other
/// run's file and no byte behind them, so no later line vouches for a load that no line
/// closes.
///
/// The case rejects a driver that goes on behind a closing line its writer refused: it
/// writes the later phases and the file's last line behind a load with no closing line and
/// reports a closed run.
#[test]
fn a_run_stops_at_a_closing_line_a_byte_past_the_reader_s_bound_with_the_phase_s_rows_written() {
    let (_, tape) = taped();
    let frame = "{\"phase\":\"load\",\"end_us\":16000,\"counters\":[1,2,3,null,5,6],\
                 \"handle_counters\":{\"\":7,\"fetch.get_retries\":10},\"poll_turns\":100}";
    let counter = |bytes: usize| Counting {
        named: format!("\"\u{e9}{}", "a".repeat(bytes - frame.len() - 4)),
        at: 1,
        ..Counting::default()
    };
    let (driven, samples) = ran(&mut counter(65_536), &tape);
    assert!(driven.is_ok(), "the run closes: {driven:?}");
    let lines: Vec<&str> = samples.lines().collect();
    let closing = frame.replace(
        "\"\":7",
        &format!("\"\\\"\u{e9}{}\":7", "a".repeat(65_536 - frame.len() - 4)),
    );
    // The header, the load's opening line and its 64 rows stand ahead of the closing line.
    let ahead = 2 + 64;
    assert_eq!(
        (lines[ahead].len(), lines[ahead]),
        (65_536, closing.as_str())
    );
    let desk = Desk::new();
    desk.put("workload.json", WORKLOAD);
    let ended = desk.file(&samples, &[]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    assert!(!ended.out.is_empty(), "the command prints its lines");

    let mut client = counter(65_537);
    let (driven, stopped) = ran(&mut client, &tape);
    let Err(Stop::Write(refused)) = driven else {
        panic!("the run stops at the closing line its writer refuses: {driven:?}");
    };
    let reason = "the closing line of load holds 65537 bytes, and a line that holds the client's \
                  names holds at most 65536";
    assert_eq!(refused.to_string(), reason);
    let written: String = lines[..ahead]
        .iter()
        .map(|line| format!("{line}\n"))
        .collect();
    assert_eq!(
        stopped, written,
        "the lines ahead of the closing line alone"
    );
    assert_eq!(client.answers, 2, "no bound of a later phase is asked");
}

/// The stand-in behind three planted endings, each of one request. Where `ends` is set, the
/// first PUT of the steady phase, a fill, is handed over refused and the first GET of the
/// saturation as a miss; where `flips` is set, the first hit of the steady phase is handed
/// over with one bit of byte 9 of its body flipped. The client learns the phase from the bound
/// the driver asks at each phase's begin, and keeps what it planted: the key of the fill, the
/// key of the miss, and the key of the flipped hit with the place of the flipped byte among
/// the object's bytes, its metadata's ahead of its body's. The stand-in publishes a PUT it is
/// handed, so a later GET of the refused fill's key hits.
#[derive(Default)]
struct Planted {
    inner: StandIn,
    ends: bool,
    flips: bool,
    phase: Option<Phase>,
    /// The key of each request the stand-in has yet to decide, by its token.
    keys: BTreeMap<u64, u64>,
    /// The token and the key of the refused fill, and of the GET that ends as a miss.
    refused: Option<(u64, u64)>,
    missed: Option<(u64, u64)>,
    /// The key of the flipped hit and the offset of its flipped byte.
    flipped: Option<(u64, u64)>,
}

impl Client for Planted {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.keys.insert(token, key);
        if self.ends && self.phase == Some(Phase::Saturation) && self.missed.is_none() {
            self.missed = Some((token, key));
        }
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        if self.ends && self.phase == Some(Phase::Steady) && self.refused.is_none() {
            self.refused = Some((token, key));
        }
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        let ahead = decided.len();
        self.inner.poll(decided);
        let planted = |planted: Option<(u64, u64)>, token: u64| {
            planted.is_some_and(|(named, _)| named == token)
        };
        for one in &mut decided[ahead..] {
            let key = self.keys.remove(&one.token);
            if planted(self.refused, one.token) {
                one.decision = Decision::Refused;
            } else if planted(self.missed, one.token) {
                one.decision = Decision::Miss;
            } else if let Decision::Hit { metadata, body } = &mut one.decision
                && self.flips
                && self.phase == Some(Phase::Steady)
                && self.flipped.is_none()
            {
                body[9] ^= 1;
                let key = key.expect("the hit answers a GET of this client");
                self.flipped = Some((key, metadata.len() as u64 + 9));
            }
        }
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

    fn bound(&mut self, phase: Phase, bound: Bound) -> Counters {
        if bound == Bound::Begin {
            self.phase = Some(phase);
        }
        self.inner.bound(phase, bound)
    }
}

/// The command reads what the driver's writer makes of a run that did not go clean. On a
/// client that refuses one steady fill and ends one saturation GET as a miss the run closes:
/// the file holds one refused row, the steady fill of the key the client refused, and one miss
/// in its saturation, the GET of the key the client missed, and the command takes the driver's
/// own bytes at exit 0 and counts each row under the outcome the row states. The counts the
/// record is held to are taken here from the text of the file's rows.
///
/// On a client that hands one steady hit over with a flipped byte the driver stops at that hit
/// and writes its `failed` line as the file's last. The command refuses the file at that line,
/// exit 1 with no line and no record, and names the line's four members: the steady phase, the
/// key the client flipped, `differs`, and the offset of the byte it flipped.
///
/// The case rejects a writer of a refused row, of a row's outcome word or of the `failed`
/// line's members that the reader does not take, and a reader that takes a `failed` line for
/// another line of the form or names another member than the line holds.
#[test]
fn a_file_of_a_run_with_a_refused_fill_a_miss_and_a_failed_hit_is_read_as_the_driver_wrote_it() {
    let (_, tape) = taped();
    let mut client = Planted {
        ends: true,
        ..Planted::default()
    };
    let mut samples = Vec::new();
    let driven = drive(&mut client, &tape, false, None, &mut samples);
    assert!(driven.is_ok(), "the run closes: {driven:?}");
    let samples = String::from_utf8(samples).expect("the samples file is UTF-8");
    let lines: Vec<String> = samples.lines().map(str::to_owned).collect();
    let (_, refused) = client.refused.expect("the steady phase offers a fill");
    let (_, missed) = client.missed.expect("the saturation offers a GET");
    // Each row of `phase` that ended as `outcome`: its operation and its key.
    let ended = |phase: &str, outcome: &str| {
        let rows = lines[rows(&lines, phase)].iter();
        let ended = rows.filter(|row| member(row, 6) == outcome);
        let named = ended.map(|row| (member(row, 3).to_owned(), number(row, 4)));
        named.collect::<Vec<_>>()
    };
    let fill = [("\"fill\"".to_owned(), refused)];
    assert_eq!(ended("steady", "\"refused\""), fill);
    let get = [("\"get\"".to_owned(), missed)];
    assert_eq!(ended("saturation", "\"miss\""), get);

    let desk = Desk::new();
    desk.put("workload.json", WORKLOAD);
    let (_, record) = recorded(&desk, &lines, "record.json");
    let count = |outcome: &str| {
        let rows = lines.iter().filter(|line| line.starts_with('['));
        let outcome = format!("\"{outcome}\"");
        rows.filter(|row| member(row, 6) == outcome).count()
    };
    assert_eq!((count("refused"), count("error")), (1, 0));
    let outcomes = format!(
        r#"{{"hit": {}, "miss": {}, "acked": {}, "refused": 1, "error": 0}}"#,
        count("hit"),
        count("miss"),
        count("acked")
    );
    assert_eq!(held(&record, &["outcomes"]), outcomes);

    let mut client = Planted {
        flips: true,
        ..Planted::default()
    };
    let mut stopped = Vec::new();
    let driven = drive(&mut client, &tape, false, None, &mut stopped);
    let (key, offset) = client.flipped.expect("the steady phase holds a hit");
    let failed = matches!(
        driven,
        Err(Stop::Failed { phase: Phase::Steady, key: named, cause: Cause::Differs(at) })
            if (named, at) == (key, offset)
    );
    assert!(failed, "the run stops at the flipped hit: {driven:?}");
    let stopped = String::from_utf8(stopped).expect("the samples file is UTF-8");
    let ended = desk.file(&stopped, &[]);
    assert_eq!((ended.code, ended.out.as_str()), (1, ""), "{:?}", ended.err);
    let refusal = format!(
        "line {}: the driver stopped in the phase steady at key {key}: differs, offset {offset}",
        stopped.lines().count()
    );
    assert!(ended.err[0].ends_with(&refusal), "{:?}", ended.err);
    desk.unrecorded(&stopped, &ended);
}
