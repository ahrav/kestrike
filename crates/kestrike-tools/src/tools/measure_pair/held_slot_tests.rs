//! The command against a run of the measuring driver whose client held one request of a closed
//! loop and then failed it. The driver writes each file here, on its stand-in with one call
//! kept back, so the files are a run's own: the closed loop holds its two requests in flight
//! through the whole phase, and one request among a thousand or more ends in an error.

use std::collections::BTreeMap;

use super::super::super::fixtures::{Desk, held, recorded};
use crate::measure::tape;
use crate::measure::workload::Workload;
use crate::tools::measure_drive::{
    Admission, Bound, Client, Counters, Decided, Decision, Phase, Plan, StandIn, Tape, drive,
};

/// One class of 64 bytes over 8 keys, 30 requests a second for one second with no miss, two
/// requests in flight in a closed loop and two seconds of saturation.
const WORKLOAD: &str = r#"{
 "kind": "io2-served",
 "inputs": [],
 "sizes": {"object_bytes": [64], "metadata_bytes": [48],
  "weights": [1], "large_object_bytes": 64, "volume_gib": 1,
  "population_objects": 8, "keys": "uniform"},
 "rates": {"concurrency": 2, "requests_per_second": 30, "miss_share": 0, "raw_flush": false},
 "durations": {"steady_s": 1, "saturation_s": 2, "restart_span_s": 1, "refill_cap_s": 1},
 "seeds": [1, 2]
}
"#;

/// The token of the saturation's first GET: the run's tokens count its admitted calls from 0,
/// and the load's 8 fills and the steady phase's 30 GETs, which all hit, stand ahead of it.
const FIRST_SATURATION_GET: u64 = 8 + 30;

/// The driver's stand-in with one call kept back: the GET or the PUT of the token `kept` is
/// admitted, held for `hold_us` microseconds of the stand-in's clock and then handed over as
/// failed, by no owner. Every other call of a request, of a turn, of a clock and of a phase's
/// bound is the stand-in's, so each of its phase lines states the driver's count of the poll's
/// turns.
struct Holding {
    stand_in: StandIn,
    kept: u64,
    hold_us: u64,
    /// The kept call's token and the clock at which it is handed over, while the client holds it.
    due: Option<(u64, u64)>,
}

impl Holding {
    /// Admits the kept call of `token` and notes the clock at which it is handed over.
    fn keep(&mut self, token: u64) -> Admission {
        self.due = Some((token, self.stand_in.now_us() + self.hold_us));
        Admission::Admitted
    }
}

impl Client for Holding {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        if token != self.kept {
            return self.stand_in.get(token, key);
        }
        self.keep(token)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        if token != self.kept {
            return self.stand_in.put(token, key, metadata, body);
        }
        self.keep(token)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        self.stand_in.poll(decided);
        let now_us = self.stand_in.now_us();
        if let Some((token, _)) = self.due.filter(|(_, due_us)| *due_us <= now_us) {
            self.due = None;
            decided.push(Decided {
                token,
                decision: Decision::Failed,
                owner: None,
                engine_us: None,
            });
        }
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.stand_in.members()
    }

    fn now_us(&self) -> u64 {
        self.stand_in.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.stand_in.unix_us()
    }

    fn bound(&mut self, phase: Phase, bound: Bound) -> Counters {
        self.stand_in.bound(phase, bound)
    }
}

/// The lines of the file the driver writes for `workload` on a stand-in that holds the call of
/// the token `kept.0` for `kept.1` microseconds, and on the stand-in alone where `kept` is
/// `None`. The driver is stated as a build without debug assertions that linked no native
/// install, so each line the command prints of the file carries the mark `no_install`.
fn driven(workload: &str, kept: Option<(u64, u64)>) -> Vec<String> {
    let workload = Workload::read(workload.as_bytes()).expect("the workload reads");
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
    // A token no call of the run spends keeps no call back.
    let (kept, hold_us) = kept.unwrap_or((u64::MAX, 0));
    let mut client = Holding {
        stand_in: StandIn::default(),
        kept,
        hold_us,
        due: None,
    };
    let mut samples = Vec::new();
    let closed = drive(&mut client, &tape, false, None, &mut samples);
    assert!(closed.is_ok(), "the run closes: {closed:?}");
    let samples = String::from_utf8(samples).expect("the samples file is UTF-8");
    samples.lines().map(str::to_owned).collect()
}

/// A throughput row stands on the slot time its phase's other outcomes held. The saturation
/// spans 2,000,000 microseconds at a concurrency of 2, a slot time of 4,000,000, of which the
/// rows that ended otherwise may hold a twentieth, 200,000. The stand-in's turn is 1,000
/// microseconds, and a slot ends one hit of 64 bytes a turn.
///
/// On the stand-in alone both slots end a hit in each of the 2,000 turns: 4,000 hits, 128,000
/// bytes a second, with 398 hits in the first tenth of the span, whose ends stand from 1,000
/// to 199,000 microseconds, and 402 in the last.
///
/// With the saturation's first GET held for 1,900,000 microseconds and then failed, the other
/// slot ends one hit a turn through 1,900 turns and the last 100 turns end two: 2,100 hits.
/// One of the 2,101 requests of the one record size ended otherwise, under one in a thousand,
/// and the phase holds 1,900,000 and 2,100 times 1,000 microseconds in flight, a mean of 2
/// over its span: the count and the width pass the phase, whose rate, 67,200 bytes a second,
/// is the rate of the slot that was left. The held GET's 1,900,000 microseconds stand above
/// the 200,000, and the row gives its note and no line, while `fill-throughput` stands.
///
/// A GET held for 200,000 microseconds holds the bound: 200 turns end one hit and 1,800 end
/// two, 3,800 hits and 121,600 bytes a second, with 199 hits in the first tenth and 402 in
/// the last, and the line stands. Held one turn longer, 201,000 microseconds, it gives the
/// note.
///
/// The case rejects a reader that holds a throughput row to the count of its other outcomes
/// and to its width alone: that reader prints the three lines of the held runs.
#[test]
fn a_throughput_row_gives_a_note_where_other_outcomes_held_its_phase_s_slots() {
    let desk = Desk::new();
    desk.put("workload.json", WORKLOAD);
    let line = |value: u64, low: u64, high: u64| {
        format!(
            "MEASURE {{\"target\": \"io2-served.hit-throughput\", \"value\": {value}, \"low\": {low}, \
             \"high\": {high}, \"members\": {{\"stand_in\": 1, \"no_install\": 1}}}}"
        )
    };
    let note = |held_us: u64| {
        format!(
            "measure-pair: hit-throughput: the requests of phase saturation that ended with \
             another outcome held {held_us} microseconds in flight, above the 200000 that a \
             twentieth of the phase's slot time, its span times the workload file's \
             concurrency of 2, allows"
        )
    };
    let printed = |out: &str, line: &str| out.lines().any(|found| found == line);

    let (ended, record) = recorded(&desk, &driven(WORKLOAD, None), "alone.json");
    let alone = line(128_000, 127_360, 128_640);
    assert!(printed(&ended.out, &alone), "{alone}\n{}", ended.out);
    assert_eq!(held(&record, &["in_flight_mean", "saturation"]), "2.0");

    for (hold_us, name) in [(1_900_000, "held.json"), (201_000, "over.json")] {
        let kept = Some((FIRST_SATURATION_GET, hold_us));
        let (ended, record) = recorded(&desk, &driven(WORKLOAD, kept), name);
        assert!(ended.err.contains(&note(hold_us)), "{:#?}", ended.err);
        assert!(!ended.out.contains("hit-throughput"), "{}", ended.out);
        assert!(ended.out.contains("fill-throughput"), "{}", ended.out);
        // The count and the width pass the phase: one error, and a mean of the whole width.
        assert_eq!(held(&record, &["outcomes", "error"]), "1");
        assert_eq!(held(&record, &["in_flight_mean", "saturation"]), "2.0");
    }

    let kept = Some((FIRST_SATURATION_GET, 200_000));
    let (ended, record) = recorded(&desk, &driven(WORKLOAD, kept), "bound.json");
    let bound = line(121_600, 63_680, 128_640);
    assert!(printed(&ended.out, &bound), "{bound}\n{}", ended.out);
    assert_eq!(held(&record, &["outcomes", "error"]), "1");
}

/// The fills' throughput row is held to the same bound. The load of [`WORKLOAD`] over 1,000
/// keys puts 1,000 fills of 64 bytes through two slots, one fill a slot in each turn of 1,000
/// microseconds, and its first PUT is the run's first call, the token 0.
///
/// With that PUT held for 52,000 microseconds and then failed, the other slot ends one fill a
/// turn through 52 turns, 473 turns end two and a last turn ends the one left: 999 fills over
/// a span of 526,000 microseconds, a slot time of 1,052,000, of which a twentieth is 52,600.
/// The held PUT's 52,000 stand under it and the line stands: 63,936 bytes over the span are
/// 121,551 a second, the first tenth of the span ends 52 fills, 63,269 bytes a second, and a
/// tenth of 53 turns ends 106, 128,973. Held one turn longer, 53,000 microseconds, the PUT
/// fails as the 53rd turn ends, 473 turns end the 946 fills left, and the span is 526,000
/// again: the 53,000 stand above the 52,600, and the row gives its note and no line. One of
/// 1,000 fills ended otherwise and both runs hold two requests in flight but for the one
/// empty slot of the first run's last turn, so the count and the width pass both.
///
/// The case rejects a reader that holds the saturation's row to the bound and not the load's.
#[test]
fn the_fills_throughput_row_gives_a_note_where_a_failed_put_held_the_load_s_slots() {
    let desk = Desk::new();
    let workload = WORKLOAD.replace("\"population_objects\": 8", "\"population_objects\": 1000");
    assert_ne!(workload, WORKLOAD, "the load holds 1,000 fills");
    desk.put("workload.json", &workload);

    let under = driven(&workload, Some((0, 52_000)));
    let (ended, record) = recorded(&desk, &under, "under.json");
    let line = "MEASURE {\"target\": \"io2-served.fill-throughput\", \"value\": 121551, \"low\": 63269, \
                \"high\": 128973, \"members\": {\"stand_in\": 1, \"no_install\": 1}}";
    assert!(
        ended.out.lines().any(|found| found == line),
        "{}",
        ended.out
    );
    assert_eq!(held(&record, &["held_share", "load"]), "0.05");

    let (ended, record) = recorded(&desk, &driven(&workload, Some((0, 53_000))), "over.json");
    let note = "measure-pair: fill-throughput: the requests of phase load that ended with \
                another outcome held 53000 microseconds in flight, above the 52600 that a \
                twentieth of the phase's slot time, its span times the workload file's \
                concurrency of 2, allows";
    assert!(
        ended.err.iter().any(|found| found == note),
        "{:#?}",
        ended.err
    );
    assert!(!ended.out.contains("fill-throughput"), "{}", ended.out);
    assert_eq!(held(&record, &["outcomes", "error"]), "1");
    assert_eq!(held(&record, &["in_flight_mean", "load"]), "2.0");
    assert_eq!(held(&record, &["held_share", "load"]), "0.051");
}

/// The record states, for each closed phase, the share of the phase's slot time that its
/// requests of another outcome held, rounded up to a thousandth, whether or not the phase's
/// throughput row gives its line. The saturation of [`WORKLOAD`] has a slot time of 4,000,000
/// microseconds. On the stand-in alone no request ends otherwise, and both shares are 0. A
/// GET held 200,000 microseconds holds a twentieth, 0.05, and the line stands; one held
/// 201,000 holds 0.05025, which reads 0.051, above the bound as the withheld line is; and
/// one held 1,900,000 holds 0.475.
///
/// The case rejects a record that rounds the share down, under which the run past the bound
/// reads at it, and one that takes the share of the rows of every outcome.
#[test]
fn the_record_states_the_share_of_a_phase_s_slot_time_that_other_outcomes_held() {
    let desk = Desk::new();
    desk.put("workload.json", WORKLOAD);
    let (_, record) = recorded(&desk, &driven(WORKLOAD, None), "alone.json");
    let none = r#"{"load": 0.0, "saturation": 0.0}"#;
    assert_eq!(held(&record, &["held_share"]), none);

    for (hold_us, share, line) in [
        (200_000, "0.05", true),
        (201_000, "0.051", false),
        (1_900_000, "0.475", false),
    ] {
        let kept = Some((FIRST_SATURATION_GET, hold_us));
        let name = format!("{hold_us}.json");
        let (ended, record) = recorded(&desk, &driven(WORKLOAD, kept), &name);
        let shares = format!("{{\"load\": 0.0, \"saturation\": {share}}}");
        assert_eq!(held(&record, &["held_share"]), shares, "held {hold_us}");
        assert_eq!(ended.out.contains("hit-throughput"), line, "held {hold_us}");
    }
}
