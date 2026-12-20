//! The command against a run of the measuring driver whose client held one request of the
//! saturation and then failed it. The driver writes each file here, on its stand-in with one
//! GET kept back, so the files are a run's own: the closed loop holds its two requests in
//! flight through the whole phase, and one request among thousands ends in an error.

use std::collections::BTreeMap;

use super::super::super::fixtures::{Desk, held, recorded};
use crate::measure::tape;
use crate::measure::workload::Workload;
use crate::tools::measure_drive::{
    Admission, Client, Decided, Decision, Plan, StandIn, Tape, drive,
};

/// One class of 64 bytes over 8 keys, 30 requests a second for one second with no miss, two
/// requests in flight in a closed loop and two seconds of saturation.
const WORKLOAD: &str = r#"{
 "kind": "io2",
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

/// The driver's stand-in with one GET kept back: the GET of the token `kept` is admitted, held
/// for `hold_us` microseconds of the stand-in's clock and then handed over as failed, by no
/// owner. Every other call is the stand-in's.
struct Holding {
    stand_in: StandIn,
    kept: u64,
    hold_us: u64,
    /// The kept GET's token and the clock at which it is handed over, while the client holds it.
    due: Option<(u64, u64)>,
}

impl Client for Holding {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        if token != self.kept {
            return self.stand_in.get(token, key);
        }
        self.due = Some((token, self.stand_in.now_us() + self.hold_us));
        Admission::Admitted
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.stand_in.put(token, key, metadata, body)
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
}

/// The lines of the file the driver writes on a stand-in that holds the saturation's first GET
/// for `hold_us` microseconds, and on the stand-in alone where `hold_us` is `None`.
fn driven(hold_us: Option<u64>) -> Vec<String> {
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
    let mut client = Holding {
        stand_in: StandIn::default(),
        // A token no call of the run spends keeps no GET back.
        kept: hold_us.map_or(u64::MAX, |_| FIRST_SATURATION_GET),
        hold_us: hold_us.unwrap_or(0),
        due: None,
    };
    let mut samples = Vec::new();
    let closed = drive(&mut client, &tape, false, &mut samples);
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
            "MEASURE {{\"target\": \"io2.hit-throughput\", \"value\": {value}, \"low\": {low}, \
             \"high\": {high}}}"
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

    let (ended, record) = recorded(&desk, &driven(None), "alone.json");
    let alone = line(128_000, 127_360, 128_640);
    assert!(printed(&ended.out, &alone), "{alone}\n{}", ended.out);
    assert_eq!(held(&record, &["in_flight_mean", "saturation"]), "2.0");

    for (hold_us, name) in [(1_900_000, "held.json"), (201_000, "over.json")] {
        let (ended, record) = recorded(&desk, &driven(Some(hold_us)), name);
        assert!(ended.err.contains(&note(hold_us)), "{:#?}", ended.err);
        assert!(!ended.out.contains("hit-throughput"), "{}", ended.out);
        assert!(ended.out.contains("fill-throughput"), "{}", ended.out);
        // The count and the width pass the phase: one error, and a mean of the whole width.
        assert_eq!(held(&record, &["outcomes", "error"]), "1");
        assert_eq!(held(&record, &["in_flight_mean", "saturation"]), "2.0");
    }

    let (ended, record) = recorded(&desk, &driven(Some(200_000)), "bound.json");
    let bound = line(121_600, 63_680, 128_640);
    assert!(printed(&ended.out, &bound), "{bound}\n{}", ended.out);
    assert_eq!(held(&record, &["outcomes", "error"]), "1");
}
