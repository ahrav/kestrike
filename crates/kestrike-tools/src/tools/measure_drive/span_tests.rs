//! The spans of a run on a clock that the stand-in does not step alone. A clock that goes on while
//! the samples file is written shows that a phase's begin and end are read around its turns and
//! that no line of the file is written between them. A clock near the top of its range shows that
//! the driver refuses a phase whose last deadline the sample clock cannot read, ahead of the
//! phase's first request.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::rc::Rc;

use super::readers_tests::PLAN;
use super::support_tests::{Case, File, ORIGIN_US, POPULATION, Rig, tape_text};
use super::{Admission, Bound, Client, Decided, Phase, Plan, StandIn, Stop, Tape, drive};

/// The text of `file`, a samples file the cases' reader took.
fn text(file: &File) -> String {
    file.lines.iter().map(|line| format!("{line}\n")).collect()
}

/// The fills of the load of the cases' workload, one decision each.
const LOADED: usize = POPULATION as usize;

/// The tape of the cases' workload under the cases' plan.
pub(super) fn tape() -> Tape {
    let plan = Plan::read(PLAN).expect("the plan reads");
    Tape::read(&tape_text(), plan).expect("the tape reads")
}

/// The stand-in on a clock that reads `ahead` microseconds past the stand-in's own. Once the
/// client has handed over the count of decisions `jump` names, `ahead` is the time `jump` names.
struct Ahead {
    inner: StandIn,
    ahead: Rc<Cell<u64>>,
    jump: Option<(usize, u64)>,
    handed: usize,
}

impl Ahead {
    fn new(ahead_us: u64, jump: Option<(usize, u64)>) -> Ahead {
        Ahead {
            inner: StandIn::default(),
            ahead: Rc::new(Cell::new(ahead_us)),
            jump,
            handed: 0,
        }
    }
}

impl Client for Ahead {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        let before = decided.len();
        self.inner.poll(decided);
        self.handed += decided.len() - before;
        if let Some((_, ahead_us)) = self.jump.filter(|(at, _)| self.handed >= *at) {
            self.ahead.set(ahead_us);
            self.jump = None;
        }
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.inner.members()
    }

    fn now_us(&self) -> u64 {
        self.inner.now_us() + self.ahead.get()
    }

    fn unix_us(&self) -> u64 {
        self.inner.unix_us()
    }
}

/// A samples file whose every write moves the client's clock on by `write_us`.
struct Moving {
    out: Vec<u8>,
    ahead: Rc<Cell<u64>>,
    write_us: u64,
}

impl Write for Moving {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.ahead.set(self.ahead.get() + self.write_us);
        self.out.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The file's lines with each phase's stamps counted from the phase's begin, and each opening
/// and closing line as its word and its stamp alone.
pub(super) fn from_begin(text: &str) -> Vec<String> {
    let stamp = |text: &str| text.parse::<u64>().expect("a stamp");
    // The stamp of a phase line stands ahead of the line's counters.
    let edge = |text: &str| stamp(text.split_once(',').expect("a phase line's counters").0);
    let mut begin_us = 0;
    let mut lines = Vec::new();
    for line in text.lines() {
        if let Some((phase, begin)) = line.split_once(",\"begin_us\":") {
            begin_us = edge(begin);
            lines.push(format!("{phase} begins"));
        } else if let Some((phase, end)) = line.split_once(",\"end_us\":") {
            let end_us = edge(end);
            lines.push(format!("{phase} ends at {}", end_us - begin_us));
        } else if let Some(row) = line.strip_prefix('[') {
            let values = row.trim_end_matches(']').split(',');
            let mut values: Vec<String> = values.map(str::to_owned).collect();
            // `intended_us`, `start_us`, `end_us` and `attempted_us` of a row, and its
            // `engine_us` where the client reported one.
            for at in [0, 1, 2, 8, 12] {
                if values[at] != "null" {
                    values[at] = (stamp(&values[at]) - begin_us).to_string();
                }
            }
            lines.push(values.join(","));
        } else {
            lines.push(line.to_owned());
        }
    }
    lines
}

/// The file a stopped run left: its lines, with no line behind the opening of `phase`.
fn stopped_at_the_opening_of(text: &str, phase: &str, closed: &str) {
    let lines: Vec<&str> = text.lines().collect();
    let [.., before, last] = lines.as_slice() else {
        panic!("the file holds fewer than two lines: {text}");
    };
    let opening = format!("{{\"phase\":\"{phase}\",\"begin_us\":");
    assert!(last.starts_with(&opening), "{last}");
    let closing = format!("{{\"phase\":\"{closed}\",\"end_us\":");
    assert!(before.starts_with(&closing), "{before}");
}

#[test]
fn no_span_of_a_phase_holds_the_time_the_samples_file_takes_to_write() {
    let tape = tape();
    let run = |write_us: u64| {
        let mut client = Ahead::new(0, None);
        let mut out = Moving {
            out: Vec::new(),
            ahead: Rc::clone(&client.ahead),
            write_us,
        };
        let ended = drive(&mut client, &tape, false, None, &mut out);
        assert!(ended.is_ok(), "{ended:?}");
        String::from_utf8(out.out).expect("the samples file is UTF-8")
    };
    // 7 microseconds a write stand between two turns of the stand-in, 1,000 microseconds apart.
    let (still, moving) = (run(0), run(7));
    assert_ne!(still, moving, "the writer moved the clock");
    assert_eq!(from_begin(&moving), from_begin(&still));
}

/// The driver asks the client's counters outside every span. On a rig whose every read of its
/// counters takes 7 microseconds of its clock, each phase's begin moves by the reads ahead of
/// it and no stamp moves against its phase's begin: the file's phases, the read-back among
/// them, hold the spans and the rows of a run whose reads take no time. The rig is asked once
/// for each of the eight bounds in the file's order, the begin of a phase ahead of every call
/// of the phase and its end behind the last decision, and the clock at which each call began is
/// the stamp of the bound's line: the begin's read stands directly behind the call, and the
/// end's directly ahead of it.
#[test]
fn no_span_of_a_phase_holds_a_read_of_the_client_s_counters() {
    let case = Case::new();
    let run = |bound_us: u64| {
        let mut rig = Rig::default();
        rig.bound_us = bound_us;
        let file = case.closes(&mut rig);
        (rig, file)
    };
    let ((_, still), (rig, slow)) = (run(0), run(7));
    assert_ne!(still.lines, slow.lines, "the reads moved the clock");
    assert_eq!(from_begin(&text(&slow)), from_begin(&text(&still)));
    let asked: Vec<(Phase, Bound)> = rig
        .bounds
        .iter()
        .map(|(phase, bound, ..)| (*phase, *bound))
        .collect();
    let phases = [
        Phase::Load,
        Phase::Steady,
        Phase::ReadBack,
        Phase::Saturation,
    ];
    let expected: Vec<(Phase, Bound)> = phases
        .into_iter()
        .flat_map(|phase| [(phase, Bound::Begin), (phase, Bound::End)])
        .collect();
    assert_eq!(asked, expected);
    assert_eq!(slow.edges.len(), 8);
    for ((_, bound, asked_us, _), edge) in rig.bounds.iter().zip(&slow.edges) {
        // A begin is read behind the call, which took 7 microseconds, and an end ahead of it.
        let read_us = match bound {
            Bound::Begin => asked_us + 7,
            Bound::End => *asked_us,
        };
        assert_eq!(edge.stamp_us + ORIGIN_US, read_us, "{edge:?}");
    }
}

#[test]
fn a_steady_phase_whose_last_intended_send_is_past_the_clock_stops_ahead_of_its_first_request() {
    // The clock jumps to one second below its top in the turn that decides the last fill.
    let mut client = Ahead::new(0, Some((LOADED, u64::MAX - 1_000_000)));
    let mut out = Vec::new();
    let ended = drive(&mut client, &tape(), false, None, &mut out);
    assert!(matches!(ended, Err(Stop::Client(_))), "{ended:?}");
    assert_eq!(client.handed, LOADED, "no steady request was admitted");
    let text = String::from_utf8(out).expect("the samples file is UTF-8");
    stopped_at_the_opening_of(&text, "steady", "load");
}

#[test]
fn a_saturation_whose_span_ends_past_the_clock_stops_ahead_of_its_first_request() {
    // The clock starts 2.5 seconds below its top: the steady phase of 2 seconds ends inside the
    // clock's range, and the saturation's span of 1 second behind it does not.
    let mut client = Ahead::new(u64::MAX - 2_500_000, None);
    let mut out = Vec::new();
    let ended = drive(&mut client, &tape(), false, None, &mut out);
    assert!(matches!(ended, Err(Stop::Client(_))), "{ended:?}");
    let text = String::from_utf8(out).expect("the samples file is UTF-8");
    // The read-back closed ahead of the saturation's opening line.
    stopped_at_the_opening_of(&text, "saturation", "read_back");
    // Every request the client decided is a row of the load or of the steady phase, or a
    // read-back: the saturation admitted none.
    let rows = text.lines().filter(|line| line.starts_with('[')).count();
    let acked = "\"fill\",";
    let steady_fills = text.lines().filter(|line| line.contains(acked)).count() - LOADED;
    assert_eq!(client.handed, rows + steady_fills);
}
