use std::path::PathBuf;

use serde_json::{Value, json};

use super::super::cell::channel::{Call, Replied, Reply};
use super::super::cell::exercise::{Exercise, record_name};
use super::super::cell::inputs::Base;
use super::super::cell::ledger::{Book, Header, LEDGER, Ledger, Line};
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Fate, Pattern as Acts};
use super::super::cell::rules::{Arm, Composition, Event, Opening};
use super::super::cell::sim::{CYCLE, RUN};
use super::super::cell::state;
use super::covered::{COVERED, admitted, checked, covered, covered_as, covered_over, failed};
use super::owner_tests::{Doubled, SEED, rig, shape, shard_record};
use super::replace_tests::{Cell, SPARE, act, acts, filled_and_stopped, opening_of};
use crate::failover::records::{CoveragePage, Record};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;

const AHEAD: u64 = (1 << 32) + 2;
const BEHIND: u64 = (2 << 32) + 2;

fn exercise(base: &Base, event: Event, arm: Arm) -> Exercise {
    Exercise {
        base: base.clone(),
        workload: PathBuf::new(),
        seed: SEED,
        keys: acts().keys,
        event,
        arm,
        peer: None,
        boundary: None,
    }
}

fn invalidated(acts: &Acts) -> Vec<u64> {
    (0..acts.keys)
        .filter(|&key| acts.fate(key) == Fate::Invalidated)
        .collect()
}

fn booked(base: &Base, ledger: &Ledger) -> Vec<u8> {
    let mut book = Book::create(&base.state, &ledger.header).unwrap();
    for line in &ledger.lines {
        (book.append(line.op, line.key, line.version, line.session)).unwrap();
    }
    drop(book);
    std::fs::read(base.state.join(LEDGER)).unwrap()
}

struct Lent<'c> {
    call: &'c mut dyn Call,
    asked: Vec<(Request, Replied)>,
}

impl Call for &mut Lent<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let reply = self.call.call(request)?;
        self.asked.push((request, reply.replied.clone()));
        Ok(reply)
    }

    fn refused_as(&self) -> Option<&str> {
        self.call.refused_as()
    }
}

fn pairs(acts: &Acts, keys: &[u64], answers: [Replied; 2]) -> Vec<(Request, Replied)> {
    let asked = |op, key, version| Request {
        op,
        key,
        version,
        class: acts.class(key),
    };
    (keys.iter())
        .flat_map(|&key| {
            [
                (asked(Op::Fill, key, 1), answers[0].clone()),
                (asked(Op::Get, key, 0), answers[1].clone()),
            ]
        })
        .collect()
}

fn emptied(cell: &Cell) -> usize {
    let pages = shard_record(&cell.setup).pages.get();
    let (mut client, (shard, ..)) = crate::soak::gated_client(&cell.setup.lock).unwrap();
    let mut covering = 0;
    for page in 0..pages {
        let read = client.read::<CoveragePage>(Key::Page(shard, page)).unwrap();
        covering += read.value().entries.len();
        let emptied = CoveragePage {
            entries: Vec::new(),
            ..read.value().clone()
        };
        let bytes = emptied.encode();
        crate::soak::planted(
            &cell.setup.lock,
            Key::Page(shard, page),
            read.version(),
            bytes,
        );
    }
    covering
}

/// The volume ahead takes the pattern and stops, the change runs, and the spare opens cold at generation 2. The
/// check's step then sends each key the pattern leaves invalidated one fill at version 1, the version the
/// invalidation of the volume ahead covers, and one read. The owner refuses each fill, each read misses, the step
/// passes, and the ledger's bytes stand as they stood. With the coverage pages emptied behind the flip, the
/// planted loss, the owner acknowledges the first such fill: the step reads `check:covered-fill` and sends no
/// further request.
#[test]
fn the_spare_refuses_each_covered_fill_and_a_spare_that_lost_the_coverage_reads_covered_fill() {
    for lost in [false, true] {
        let mut cell = Cell::new();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut ahead, _) = rig(&arena);
        let (acts, ledger) = filled_and_stopped(&cell, (&mut ahead, &mut Doubled::new()));
        let gone = invalidated(&acts);
        assert!(gone.len() > 1, "premise: {gone:?}");
        act(&mut cell).unwrap();
        if lost {
            assert!(emptied(&cell) > 0, "premise: the pages held invalidations");
        }
        let rows = booked(&cell.base, &ledger);

        cell.presented(SPARE);
        let (mut spare, _) = rig(&arena);
        let base = cell.base.clone();
        let step = |call: &mut dyn Call| {
            let exercise = exercise(&base, Event::Replace, Arm::Event);
            let open = opening_of(&base, 2, exercise.keys);
            let mut lent = Lent {
                call,
                asked: Vec::new(),
            };
            let (rows, _book) = Book::open(&base.state, &exercise.header())
                .unwrap()
                .unwrap();
            let judged = covered_over(&exercise, (&acts, &rows, &open), |_, _, _| Ok(&mut lent));
            (judged, lent.asked)
        };
        let run = cell.on(SPARE, 2);
        let (tenured, (judged, asked)) = cell.called((&mut spare, &mut Doubled::new()), run, step);
        assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
        match lost {
            false => {
                assert_eq!(judged, Ok(None));
                let expected = pairs(&acts, &gone, [Replied::Refused, Replied::Miss]);
                assert_eq!(asked, expected);
            }
            true => {
                assert_eq!(judged, Ok(Some(COVERED)));
                let expected = pairs(&acts, &gone[..1], [Replied::Acked, Replied::Miss]);
                assert_eq!(asked, expected[..1]);
            }
        }
        assert_eq!(std::fs::read(cell.base.state.join(LEDGER)).unwrap(), rows);
    }
}

fn lines(acts: &Acts, session: u64) -> Vec<Line> {
    let line = |(seq, act): (usize, super::super::cell::pattern::Act)| Line {
        seq: seq as u64,
        op: act.op,
        key: act.key,
        version: act.version,
        session,
    };
    acts.steps().enumerate().map(line).collect()
}

fn ledgered(acts: &Acts, lines: Vec<Line>) -> Ledger {
    Ledger {
        header: Header::new(RUN, CYCLE, SEED, acts.keys),
        lines,
    }
}

fn cold(session: u64) -> Opening {
    Opening {
        open: Opened::Cold,
        reason_code: "opened fresh".to_owned(),
        generation: Some(session >> 32),
        session: Some(session),
        owner_file: false,
        run: RUN.to_owned(),
        cycle: CYCLE,
        format_version: crate::storage::recovery::BLOCK_VERSION,
        composition: Composition::Cache { named: Some(false) },
        clock: super::super::cell::rules::Clock::Scripted,
    }
}

/// The step takes the keys whose last row is an invalidation of the tenure ahead, each with that row's version:
/// for this pattern, the keys of fate `Invalidated` at version 1. Fill rows under the judged open's session, as
/// the cell's check appends for its refills, change nothing, and an invalidation under the judged session names
/// no key of the tenure ahead. A ledger that holds no such key ends the check with exit 1.
#[test]
fn the_covered_keys_are_those_the_tenure_ahead_left_invalidated() {
    let acts = acts();
    let (gone, open) = (invalidated(&acts), cold(BEHIND));
    let expected: Vec<(u64, u64)> = gone.iter().map(|&key| (key, 1)).collect();
    let whole = lines(&acts, AHEAD);
    assert_eq!(
        covered(&ledgered(&acts, whole.clone()), &open),
        Ok(expected.clone())
    );

    let row = |op, key, version| Line {
        seq: 0,
        op,
        key,
        version,
        session: BEHIND,
    };
    let kept = (0..acts.keys).find(|&key| acts.fate(key) == Fate::Once);
    let kept = kept.expect("premise: a key of fate once");
    let mut refilled = whole.clone();
    refilled.push(row(Op::Fill, kept, 1));
    refilled.push(row(Op::Invalidate, kept, 1));
    assert_eq!(covered(&ledgered(&acts, refilled), &open), Ok(expected));

    let mut under_own = whole;
    for line in &mut under_own {
        line.session = BEHIND;
    }
    for (rows, why) in [
        (under_own, "under the judged session"),
        (Vec::new(), "none"),
    ] {
        let ended = covered(&ledgered(&acts, rows), &open).unwrap_err();
        assert_eq!(ended.0, 1, "{why}: {ended:?}");
    }
}

struct Scripted {
    replies: Vec<Reply>,
    asked: Vec<Request>,
    refused_as: Option<&'static str>,
}

impl Call for Scripted {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.asked.push(request);
        match self.asked.len() <= self.replies.len() {
            true => Ok(self.replies[self.asked.len() - 1].clone()),
            false => Err("no reply is scripted".to_owned()),
        }
    }

    fn refused_as(&self) -> Option<&str> {
        let last = self.asked.len().checked_sub(1)?;
        let refused = self.replies.get(last)?.replied == Replied::Refused;
        self.refused_as.filter(|_| refused)
    }
}

fn hit() -> Replied {
    Replied::Hit {
        version: 0,
        bytes: vec![7; 8],
        at_us: None,
        judged_error: false,
    }
}

/// Each covered key takes a fill and then a read. A fill refused as `Covered` with a missed read passes the
/// key. An acknowledged fill and a hit behind a refused fill each name the key and end the step with no further
/// request. Each other answer, and an answer under another session than the open record's, is an error. So is
/// a fill that the owner refuses with no status or as another one than `Covered`: an owner that lost the
/// invalidation and failed the fill for a device error, a pressure or a closed gate answers `Refused` as well.
#[test]
fn an_acknowledged_covered_fill_or_a_hit_behind_it_fails_the_step_and_other_answers_end_it() {
    let acts = acts();
    let open = cold(BEHIND);
    let keys = [(3, 1), (5, 1)];
    let stating = |session: u64, replied: &[Replied], refused_as| Scripted {
        replies: (replied.iter().cloned())
            .map(|replied| Reply { session, replied })
            .collect(),
        asked: Vec::new(),
        refused_as,
    };
    let under = |session: u64, replied: &[Replied]| stating(session, replied, Some("Covered"));
    let (refused, miss) = (Replied::Refused, Replied::Miss);
    let all = [refused.clone(), miss.clone(), refused.clone(), miss.clone()];
    let mut call = under(BEHIND, &all);
    assert_eq!(admitted(&acts, &keys, &open, &mut call), Ok(None));
    let asked = |op, key, version| Request {
        op,
        key,
        version,
        class: acts.class(key),
    };
    assert_eq!(
        call.asked,
        [
            asked(Op::Fill, 3, 1),
            asked(Op::Get, 3, 0),
            asked(Op::Fill, 5, 1),
            asked(Op::Get, 5, 0)
        ]
    );

    let failing: [(&[Replied], usize, &str); 3] = [
        (&[Replied::Acked], 1, "key 3"),
        (&[refused.clone(), hit()], 2, "key 3"),
        (&[refused.clone(), miss.clone(), Replied::Acked], 3, "key 5"),
    ];
    for (replied, sent, named) in failing {
        let mut call = under(BEHIND, replied);
        let failed = admitted(&acts, &keys, &open, &mut call).unwrap().unwrap();
        assert!(failed.starts_with(named), "{failed}");
        assert_eq!(call.asked.len(), sent, "{failed}");
    }
    let erring: [&[Replied]; 6] = [
        &[Replied::Error],
        &[Replied::Foreign],
        &[Replied::Miss],
        &[hit()],
        &[refused.clone(), Replied::Refused],
        &[refused.clone(), Replied::Acked],
    ];
    for replied in erring {
        let mut call = under(BEHIND, replied);
        let ended = admitted(&acts, &keys, &open, &mut call);
        assert!(ended.is_err(), "{replied:?}: {ended:?}");
        assert_eq!(call.asked.len(), replied.len(), "{replied:?}");
    }
    let mut call = under(AHEAD, &all);
    let ended = admitted(&acts, &keys, &open, &mut call);
    assert!(ended.is_err() && call.asked.len() == 1, "{ended:?}");

    let causes = [
        None,
        Some("DeviceError"),
        Some("StoragePressure"),
        Some("Closed"),
        Some("contended"),
    ];
    for cause in causes {
        let mut call = stating(BEHIND, &all, cause);
        let ended = admitted(&acts, &keys, &open, &mut call).unwrap_err();
        assert!(
            ended.starts_with("the owner refused the covered fill of key 3 as"),
            "{cause:?}: {ended}"
        );
        assert_eq!(call.asked.len(), 1, "{cause:?}");
    }
}

/// A refused reply states the owner's status in the member `refused_as`, and a reply with no such member
/// states none. The member beside another outcome than `refused` is no reply.
#[test]
fn a_refused_reply_carries_the_owner_s_status_and_no_other_outcome_does() {
    use super::super::cell::channel::stated_reply;
    let line = |outcome: &str, stated: &str| {
        format!(
            r#"{{"form":1,"id":7,"session":9,"outcome":"{outcome}","version":null,"at_us":null,"host_time":null,"bytes":null{stated}}}"#
        )
    };
    let refused = Reply {
        session: 9,
        replied: Replied::Refused,
    };
    let stated = r#","refused_as":"Contended""#;
    assert_eq!(
        stated_reply(&line("refused", stated), 7),
        Ok((refused.clone(), Some("Contended".to_owned())))
    );
    assert_eq!(stated_reply(&line("refused", ""), 7), Ok((refused, None)));
    for outcome in ["acked", "miss", "error", "mismatched", "foreign"] {
        assert!(stated_reply(&line(outcome, ""), 7).is_ok(), "{outcome}");
        assert!(
            stated_reply(&line(outcome, stated), 7).is_err(),
            "{outcome}"
        );
    }
    use super::super::cell::channel::Desk;
    use super::super::cell::ops::Outcome;
    let mut desk = Desk::new(RUN, CYCLE, 9);
    let told = |desk: &mut Desk, outcome| {
        let line = desk.ended(outcome, None, None);
        stated_reply(line.trim_end(), 0).map(|(reply, stated)| (reply.replied, stated))
    };
    desk.stating(Some("Contended".to_owned()));
    let contended = Some("Contended".to_owned());
    assert_eq!(
        told(&mut desk, Outcome::Refused),
        Ok((Replied::Refused, contended))
    );
    assert_eq!(
        told(&mut desk, Outcome::Refused),
        Ok((Replied::Refused, None)),
        "a status is stated with one reply"
    );
    desk.stating(Some("Contended".to_owned()));
    assert_eq!(
        told(&mut desk, Outcome::Acked),
        Ok((Replied::Acked, None)),
        "a status stands beside a refused reply alone"
    );
    assert_eq!(
        told(&mut desk, Outcome::Refused),
        Ok((Replied::Refused, None))
    );
    use super::endings::Phase;
    use super::ops::refused_as;
    use crate::net::{Status, UploadOutcome};
    let begin = Some(Phase::Begin);
    assert_eq!(
        refused_as(UploadOutcome::Failed(Status::Contended), begin),
        Some("Contended".to_owned())
    );
    assert_eq!(
        refused_as(UploadOutcome::Failed(Status::DeviceError), begin),
        Some("DeviceError".to_owned())
    );
    for other in [
        UploadOutcome::Published,
        UploadOutcome::NotStarted,
        UploadOutcome::Unknown,
    ] {
        assert_eq!(refused_as(other, begin), None, "{other:?}");
    }
}

/// An owner whose every fill ends as a put that failed with `status` and with the client's put at one stage, and whose
/// every read misses. Each reply is what a gated owner's serving turn makes of such an end: the operations fold
/// the failed put into the outcome and state its status, the channel's desk writes the reply's line, and the
/// client's reader takes the reply and the stated status from that line.
struct Refusing {
    status: crate::net::Status,
    desk: super::super::cell::channel::Desk,
    phase: super::endings::Phase,
    stated: Option<String>,
    asked: usize,
}

impl Refusing {
    fn at(status: crate::net::Status, phase: super::endings::Phase) -> Self {
        Self {
            status,
            desk: super::super::cell::channel::Desk::new(RUN, CYCLE, BEHIND),
            phase,
            stated: None,
            asked: 0,
        }
    }
}

impl Call for Refusing {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        use super::super::cell::channel::stated_reply;
        use super::super::cell::ops::Outcome;
        use super::ops::{refused_as, uploaded};
        use crate::net::UploadOutcome;
        self.asked += 1;
        let outcome = match request.op {
            Op::Fill => {
                let failed = UploadOutcome::Failed(self.status);
                self.desk.stating(refused_as(failed, Some(self.phase)));
                uploaded(failed)
            }
            Op::Get | Op::Invalidate => Outcome::Miss,
        };
        let line = self.desk.ended(outcome, None, None);
        let (reply, stated) = stated_reply(line.trim_end(), 0)?;
        self.stated = stated;
        Ok(reply)
    }

    fn refused_as(&self) -> Option<&str> {
        self.stated.as_deref()
    }
}

/// The owner refuses a covered fill `Covered` at the BEGIN, where it reads the version's coverage. A put that
/// fails `Covered` behind its BEGIN met an interval that rose meanwhile, and one that fails `Contended` met a
/// cause that passes: neither shows that the owner held the version covered when it was asked. So a fill that
/// ends in either way ends the check with an error at the first key, where `Covered` at the BEGIN passes each key.
#[test]
fn a_fill_refused_as_covered_behind_its_begin_or_as_contended_ends_the_check_with_an_error() {
    use super::endings::Phase;
    use crate::net::Status;
    let acts = acts();
    let open = cold(BEHIND);
    let keys = [(3, 1), (5, 1)];
    let mut at_begin = Refusing::at(Status::Covered, Phase::Begin);
    assert_eq!(admitted(&acts, &keys, &open, &mut at_begin), Ok(None));
    assert_eq!(at_begin.asked, 4, "a fill and a read for each key");
    for (status, phase) in [
        (Status::Covered, Phase::Reserve),
        (Status::Covered, Phase::Data),
        (Status::Contended, Phase::Begin),
    ] {
        let mut behind = Refusing::at(status, phase);
        let ended = admitted(&acts, &keys, &open, &mut behind);
        let stage = (behind.status, behind.phase);
        let ended = ended.expect_err(&format!("a fill refused at {stage:?} passed"));
        assert!(
            ended.starts_with("the owner refused the covered fill of key 3 as"),
            "{stage:?}: {ended}"
        );
        assert_eq!(behind.asked, 1, "{stage:?}");
    }
}

/// The word a client reads beside the reply of a fill whose put failed with `status` at `phase`: what the
/// operations state of that end, as the channel's desk writes it into the reply's line and the reply's reader
/// takes it from that line.
fn stated(status: crate::net::Status, phase: super::endings::Phase) -> Option<String> {
    use super::super::cell::channel::{Desk, stated_reply};
    use super::ops::{refused_as, uploaded};
    let failed = crate::net::UploadOutcome::Failed(status);
    let mut desk = Desk::new(RUN, CYCLE, BEHIND);
    desk.stating(refused_as(failed, Some(phase)));
    let line = desk.ended(uploaded(failed), None, None);
    let (_, stated) = stated_reply(line.trim_end(), 0).expect("the desk's line is a reply");
    stated
}

/// A failed put states its status at every stage, so the caller of a fill reads the cause of a refusal that
/// arose at the reservation or later, as an object pressure does. The word of a put that failed behind its
/// BEGIN carries a mark, so the check of a covered fill, which passes the bare `Covered` alone, takes no
/// such refusal for the owner's answer on a version's coverage.
#[test]
fn a_failed_put_states_its_status_at_every_stage_and_marks_it_behind_the_begin() {
    use super::endings::Phase;
    use crate::net::Status;
    let rows = [
        (
            Status::ObjectPressure,
            Phase::Reserve,
            "ObjectPressure behind the BEGIN",
        ),
        (Status::Contended, Phase::Data, "Contended behind the BEGIN"),
        (Status::Contended, Phase::Begin, "Contended"),
    ];
    for (status, phase, word) in rows {
        let read = stated(status, phase);
        assert_eq!(read.as_deref(), Some(word), "{status:?} at {phase:?}");
    }
}

/// The step reads its keys from the ledger ahead of its connection. Over the pattern of the tenure ahead an
/// owner that does not connect ends the check with exit 1, and a ledger with no row of that tenure ends it
/// with exit 1 and no connection.
#[test]
fn the_step_connects_behind_its_reading_of_the_ledger_and_ends_where_no_owner_answers() {
    let cell = Cell::new();
    let (acts, base) = (acts(), &cell.base);
    let exercise = exercise(base, Event::Replace, Arm::Event);
    let connected = std::cell::Cell::new(0);
    let unanswered = |_: &Exercise, _: &Acts, _: &Opening| {
        connected.set(connected.get() + 1);
        Err::<Scripted, _>("no owner answers".to_owned())
    };
    let open = cold(BEHIND);
    let whole = ledgered(&acts, lines(&acts, AHEAD));
    let ended = covered_over(&exercise, (&acts, &whole, &open), unanswered).unwrap_err();
    assert_eq!(
        (ended.0, ended.1.as_str(), connected.get()),
        (1, "no owner answers", 1)
    );
    let none = ledgered(&acts, lines(&acts, BEHIND));
    let ended = covered_over(&exercise, (&acts, &none, &open), unanswered).unwrap_err();
    assert_eq!((ended.0, connected.get()), (1, 1), "{ended:?}");
}

const PASSED: &str = "\nRESULT {\"first_hit_ms\":null,\"format_version\":32772,\"ok\":true,\"open\":\"cold\",\
                      \"order\":\"shown\",\"reason_code\":\"opened fresh\",\"refill_s\":3}\n\nCLOCK \
                      {\"source\":\"none\"}\n";

const REPORT: &str = "{\"arm\":\"event\",\"cycle\":4,\"form\":1,\"missed_fills\":0,\"ordinal\":2,\"result\":\
                      {\"first_hit_ms\":null,\"format_version\":32772,\"ok\":true,\"open\":\"cold\",\"order\":\
                      \"shown\",\"reason_code\":\"opened fresh\",\"refill_s\":3},\"run\":\"made-run-1\"}\n";

/// A failing rule of the step replaces the cell's `RESULT` line and the result of the report the cell's check
/// handed over, and leaves the `CLOCK` line: the result reads `ok` false under the rule's code and holds no
/// `order`. A report that is no line of an object gives no report to publish.
#[test]
fn a_failing_rule_restates_the_result_line_and_the_report_and_keeps_the_clock_line() {
    let mut printed = PASSED.as_bytes().to_vec();
    let report = failed(&mut printed, REPORT.as_bytes(), COVERED).unwrap();
    let result = "{\"first_hit_ms\":null,\"format_version\":32772,\"ok\":false,\"open\":\"cold\",\
                  \"reason_code\":\"check:covered-fill\",\"refill_s\":3}";
    let expected = format!("\nRESULT {result}\n\nCLOCK {{\"source\":\"none\"}}\n");
    assert_eq!(String::from_utf8(printed).unwrap(), expected);
    let restated = format!(
        "{{\"arm\":\"event\",\"cycle\":4,\"form\":1,\"missed_fills\":0,\"ordinal\":2,\"result\":{result},\
         \"run\":\"made-run-1\"}}\n"
    );
    assert_eq!(String::from_utf8(report).unwrap(), restated);
    for unread in ["", "{}", "[1]\n", "no report\n"] {
        let mut printed = PASSED.as_bytes().to_vec();
        assert_eq!(
            failed(&mut printed, unread.as_bytes(), COVERED),
            None,
            "{unread:?}"
        );
    }
}

/// The step publishes the report that the cell's check handed over. With no report handed over, as behind a
/// check that published its own, it exits 2, connects to no owner and leaves the cell's lines as they stood,
/// where the case runs in the host's PID namespace.
#[test]
fn the_step_exits_2_where_the_cell_s_check_handed_over_no_report() {
    use super::super::cell::binding::Host;
    use super::super::cell::inputs::Reader;
    use super::commands_tests::custody::Cycle;
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    let mut cycle = Cycle::new();
    cycle
        .vars
        .insert(Reader::name("EVENT"), "replace".to_owned());
    let exercise = Exercise::read(&cycle.var()).unwrap();
    let connected = std::cell::Cell::new(0);
    let connect = |_: &Exercise, _: &Acts, _: &Opening| {
        connected.set(connected.get() + 1);
        Err::<Scripted, _>("no owner answers".to_owned())
    };
    let mut printed = PASSED.as_bytes().to_vec();
    let ended = covered_as(exercise, connect, &mut printed, (None, None, None));
    assert_eq!((ended, connected.get()), (2, 0));
    assert_eq!(String::from_utf8(printed).unwrap(), PASSED);
}

/// The gated check's command runs one body for the host's own caller and output, and that body hands the cell's
/// seams, its witness of a cycle held ahead of its first open, the step's own connection, the clock and the
/// buffer of the cell's lines to the composition, once. The composition hands that witness to the cell's own
/// check, in the seam of every check but the step's, which judges a cycle that was filled.
#[test]
fn the_command_runs_the_cell_s_check_and_the_step_through_one_composition() {
    let source = include_str!("check.rs");
    let body = |name: &str| {
        let opens = format!("\npub(crate) fn {name}(");
        let body = &source[source.find(&opens).unwrap()..];
        &body[..body.find("\n}\n").unwrap()]
    };
    let runs = "\npub(crate) fn check_command(var: Var<'_>) -> i32 {\n    checked_for(var, (0, (own_euid(), &Host::system())), &mut Printed)";
    assert_eq!(body("check_command"), runs);
    let command = body("checked_for");
    let call = "super::covered::checked(var, caller, seams, remote, &mut clock_us, printed)";
    let seams = "let seams = (answers, calls, &held as Unfilled<'_>);";
    assert_eq!(command.matches("let held = held_ahead(seen);").count(), 1);
    assert_eq!(command.matches(seams).count(), 1, "{command}");
    assert_eq!(command.matches(call).count(), 1, "{command}");
    assert_eq!(command.matches("check_as(").count(), 0, "{command}");
    let composed = include_str!("covered.rs");
    let composed = &composed[composed.find("\npub(crate) fn checked<").unwrap()..];
    let composed = &composed[..composed.find("\n}\n").unwrap()];
    let own = "((listening, connect_cell), (Seam::unfilled(unfilled), None));\n            return check_with(var, caller, seams, clock, printed, handed);";
    assert_eq!(composed.matches(own).count(), 1, "{composed}");
    assert_eq!(composed.matches("unfilled").count(), 3, "{composed}");
    assert_eq!(composed.matches("check_with(").count(), 2, "{composed}");
}

const KEYS: u64 = 12;
const WORKLOAD: &[u8] = include_bytes!("../cell/fixtures/workload.json");
const FIXTURE: &str = "src/storage/device/spdk/hardware_tests/cell/fixtures/workload.json";

type Plant = fn(&Cell);

/// One cycle of the exercise through the cell's own commands: what is planted behind the change, the words of
/// the check, the pattern's key count, and what the spare's owner meets around the check.
struct Cycled {
    plant: Plant,
    event: &'static str,
    arm: Option<&'static str>,
    keys: u64,
    /// A fill of the first key ahead of the check, with no ledger row.
    early: bool,
    /// The cell's check gets an acknowledgment for each fill it sends, and the owner gets none of them.
    forgetful: bool,
    /// The step gets `Refused` with no status for each fill it sends, and the owner gets none of them.
    unstated: bool,
    /// The spare's first start left a start record alone, as a start whose bind was refused, and the start
    /// behind it opens the spare.
    refused_bind: bool,
    /// The check runs a second time, with the owner's own answers.
    again: bool,
    /// During the first check, a replacement directory takes the state path after the cell's
    /// `commands::remote` succeeds.
    substituted: bool,
    /// During the first check, the cell's connection unlinks the ledger at its first get behind a refill.
    unlinked: bool,
}

impl Cycled {
    fn of(plant: Plant) -> Self {
        Self {
            plant,
            event: "replace",
            arm: None,
            keys: KEYS,
            early: false,
            forgetful: false,
            unstated: false,
            refused_bind: false,
            again: false,
            substituted: false,
            unlinked: false,
        }
    }
}

struct Checked {
    exit: i32,
    result: Option<Value>,
    lines: usize,
    rows: Vec<Line>,
    acts: Acts,
    behind: u64,
    report: Option<Value>,
    /// The second check's exit and count of lines, and whether the report's text stood through it.
    again: Option<(i32, usize, bool)>,
    replacement_entries: Option<Vec<std::ffi::OsString>>,
    ledger_opened_once: bool,
}

fn tagged_result(text: &str) -> Option<Value> {
    let line = text.lines().find_map(|line| line.strip_prefix("RESULT "))?;
    serde_json::from_str(line).ok()
}

/// A connection that hands each request to the owner, or, where `fills` holds a reply and a session, answers
/// each fill with that reply under that session, states no status, and hands the owner no fill.
/// Where `unlinks` holds the ledger's name, the connection simulates another writer unlinking that name while
/// the cell still holds the file.
struct Standing<C> {
    call: C,
    fills: Option<(Replied, u64)>,
    unlinks: Option<PathBuf>,
    filled: bool,
}

impl<C: Call> Call for Standing<C> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.filled |= request.op == Op::Fill;
        if let Some(ledger) = self
            .unlinks
            .take_if(|_| self.filled && request.op == Op::Get)
        {
            std::fs::remove_file(ledger).unwrap();
        }
        match (request.op, &self.fills) {
            (Op::Fill, Some((replied, session))) => Ok(Reply {
                session: *session,
                replied: replied.clone(),
            }),
            _ => self.call.call(request),
        }
    }

    fn refused_as(&self) -> Option<&str> {
        match self.fills {
            Some(_) => None,
            None => self.call.refused_as(),
        }
    }
}

/// `whole_cycle` runs the exercise's cycle through the cell's own commands over the simulated disk: the gated
/// owner's tenure on the volume ahead with the cell's `fill`, the change, the plant, and the gated owner's
/// tenure on the spare with the composition the gated check's command runs.
fn whole_cycle(cycled: &Cycled) -> Option<Checked> {
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::fs::{DirBuilder, Permissions};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    use super::super::cell::binding::Host;
    use super::super::cell::commands::{self, Var, own_euid};
    use super::super::cell::inputs::Reader;
    use super::super::cell::ledger::SCANNED;
    use super::super::cell::measure::{Stopped, clock_us};
    use super::check::{Witness, check_under};
    use super::owner_tests::Run;
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the commands need the host's PID namespace");
        return None;
    }
    let mut cell = Cell::sized(1 << 30);
    let keys = cycled.keys;
    let exercise = Exercise {
        workload: std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE),
        keys,
        ..exercise(&cell.base, Event::Replace, Arm::Event)
    };
    let (acts, _) = exercise.loaded().unwrap();
    let counted = super::commands::counted(&acts);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut ahead, _) = rig(&arena);
    let run = Run {
        pattern: counted,
        keys,
        ..Run::of(1)
    };
    let filling = || commands::filled(&exercise, commands::remote);
    let on = (&mut ahead, &mut Doubled::new());
    let (tenured, filled) = cell.commanded(on, (run, WORKLOAD), filling);
    assert_eq!(
        (tenured.open, &tenured.stopped, filled),
        (Opened::Cold, &Stopped::Clean, 0),
        "premise: {tenured:?}"
    );
    cell.handed_back();
    act(&mut cell).unwrap();
    (cycled.plant)(&cell);
    cell.presented(SPARE);

    let base = &cell.base;
    let mut words: HashMap<String, String> = [
        ("RUN", base.run.clone()),
        ("CYCLE", base.cycle.to_string()),
        ("DEVICE", base.device.to_str().unwrap().to_owned()),
        ("BYTES", base.bytes.to_string()),
        ("STATE", base.state.to_str().unwrap().to_owned()),
        ("LIMIT_S", base.limit_s.to_string()),
        ("WC_MANIFEST", "/etc/kestrike/wc.json".to_owned()),
        ("WORKLOAD", exercise.workload.to_str().unwrap().to_owned()),
        ("SEED", SEED.to_string()),
        ("KEYS", keys.to_string()),
        ("EVENT", cycled.event.to_owned()),
    ]
    .into_iter()
    .map(|(name, word)| (Reader::name(name), word))
    .collect();
    if let Some(arm) = cycled.arm {
        words.insert(Reader::name("ARM"), arm.to_owned());
    }
    let var = |name: &str| words.get(name).map(OsString::from);
    let ordinal = match cycled.refused_bind {
        true => {
            cell.started(2);
            3
        }
        false => 2,
    };
    let report_name = record_name("check", ordinal);
    let checking = || {
        let open = opening_of(&exercise.base, ordinal, keys);
        if cycled.early {
            let mut early = commands::remote(&exercise, &acts, &open).unwrap();
            let ahead = Request {
                op: Op::Fill,
                key: 0,
                version: 1,
                class: acts.class(0),
            };
            assert_eq!(early.call(ahead).unwrap().replied, Replied::Acked);
        }
        let caller = (own_euid(), (0, &host));
        let dir = &exercise.base.state;
        let judged = &dir.with_file_name("judged");
        let standing = |fills: Option<Replied>| {
            move |exercise: &Exercise, pattern: &Acts, opening: &Opening| {
                let call = commands::remote(exercise, pattern, opening)?;
                let fills = fills.zip(opening.session);
                Ok(Standing {
                    call,
                    fills,
                    unlinks: None,
                    filled: false,
                })
            }
        };
        let check = |forgetful: bool, unstated: bool, (swapped, unlinked): (bool, bool)| {
            let answered = standing(forgetful.then_some(Replied::Acked));
            let connected = move |exercise: &Exercise, pattern: &Acts, opening: &Opening| {
                let mut call = answered(exercise, pattern, opening)?;
                call.unlinks = unlinked.then(|| dir.join(LEDGER));
                if swapped {
                    std::fs::rename(dir, judged).unwrap();
                    DirBuilder::new().mode(0o700).create(dir).unwrap();
                    std::fs::set_permissions(dir, Permissions::from_mode(0o700)).unwrap();
                }
                SCANNED.set(Some(Box::new(|| {})));
                Ok(call)
            };
            let unheld = |_: &Exercise, _: u64| false;
            let seams = (
                commands::answering,
                connected,
                &unheld as commands::Unfilled<'_>,
            );
            let stepped = standing(unstated.then_some(Replied::Refused));
            let step = move |exercise: &Exercise, pattern: &Acts, opening: &Opening| {
                if !unlinked {
                    let opened = Book::open(&exercise.base.state, &exercise.header());
                    assert_eq!(
                        opened.map(|kept| kept.is_some()),
                        Err("the ledger has another writer".to_owned()),
                        "the check holds the judged ledger's lock through its step"
                    );
                }
                stepped(exercise, pattern, opening)
            };
            let cell = |var: Var<'_>, printed: &mut Vec<u8>, _: &Witness| {
                checked(var, caller, seams, step, &mut clock_us, printed)
            };
            let mut out = Vec::new();
            let exit = check_under(&var, own_euid(), cell, &mut out);
            let opened_once = SCANNED.take().is_some();
            (exit, String::from_utf8(out).unwrap(), opened_once)
        };
        let planted = (cycled.substituted, cycled.unlinked);
        let first = check(cycled.forgetful, cycled.unstated, planted);
        let replacement_entries = cycled.substituted.then(|| {
            let entries = std::fs::read_dir(dir).unwrap();
            let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            std::fs::remove_dir_all(dir).unwrap();
            std::fs::rename(judged, dir).unwrap();
            names
        });
        let report = state::read(&exercise.base.state, &report_name).unwrap();
        let again = cycled.again.then(|| {
            let (exit, out, _) = check(false, false, (false, false));
            let kept = state::read(&exercise.base.state, &report_name).unwrap() == report;
            (
                exit,
                out.lines().filter(|line| !line.is_empty()).count(),
                kept,
            )
        });
        (first, report, again, replacement_entries)
    };
    let (mut spare, _) = rig(&arena);
    let run = Run {
        pattern: counted,
        keys,
        ..cell.on(SPARE, ordinal)
    };
    let on = (&mut spare, &mut Doubled::new());
    let (tenured, ((exit, out, ledger_opened_once), report, again, replacement_entries)) =
        cell.commanded(on, (run, WORKLOAD), checking);
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
    let rows = Book::open(&base.state, &exercise.header()).unwrap();
    let open_name = record_name("open", ordinal);
    let behind = super::owner_tests::record(&cell.setup, &open_name)["session"].as_u64();
    Some(Checked {
        exit,
        result: tagged_result(&out),
        lines: out.lines().filter(|line| !line.is_empty()).count(),
        rows: rows.map_or_else(Vec::new, |(ledger, _)| ledger.lines),
        acts,
        behind: behind.unwrap(),
        report: report.map(|text| serde_json::from_str(text.trim_end()).unwrap()),
        again,
        replacement_entries,
        ledger_opened_once,
    })
}

fn reason(checked: &Checked) -> (i32, Option<bool>, Option<&str>) {
    let result = checked.result.as_ref();
    (
        checked.exit,
        result.and_then(|result| result["ok"].as_bool()),
        result.and_then(|result| result["reason_code"].as_str()),
    )
}

/// The cycle through the cell's own commands passes: the check prints its two lines with `ok` true behind a
/// cold open, and the ledger's rows under the spare's session are the refills of the keys whose last act on
/// the volume ahead is a fill, one each. The step's fills leave no row. The report on disk states the printed
/// result.
#[test]
fn the_whole_cycle_passes_and_the_ledger_takes_the_refills_alone() {
    let Some(checked) = whole_cycle(&Cycled::of(|_| {})) else {
        return;
    };
    assert_eq!(checked.exit, 0);
    let result = checked.result.as_ref().expect("a RESULT line");
    assert_eq!(
        (
            result["ok"].as_bool(),
            result["open"].as_str(),
            checked.lines
        ),
        (Some(true), Some("cold"), 2),
        "{result}"
    );
    let acts = &checked.acts;
    assert!(!invalidated(acts).is_empty(), "premise: an invalidated key");
    let (ahead, behind): (Vec<&Line>, Vec<&Line>) =
        (checked.rows.iter()).partition(|line| line.session != checked.behind);
    assert_eq!(ahead.len(), acts.steps().count());
    let refilled: Vec<(Op, u64)> = behind.iter().map(|line| (line.op, line.key)).collect();
    let live: Vec<(Op, u64)> = (0..acts.keys)
        .filter(|&key| acts.fate(key) != Fate::Invalidated)
        .map(|key| (Op::Fill, key))
        .collect();
    assert_eq!(refilled, live);
    let report = checked.report.as_ref().expect("the check report");
    assert_eq!(report["ordinal"], json!(2));
    let mut stated = report["result"].clone();
    stated["format_version"] = json!(stated["format_version"].as_u64().unwrap().to_string());
    assert_eq!(&stated, result, "the report states the printed result");
}

/// The same cycle with one thing planted, each row with the printed result and the result of the report on
/// disk. With the generation record of the judged start removed, the check reads `check:4`, also where the
/// coverage is lost beside it: the step runs behind a passed result alone. With the coverage pages emptied
/// behind the flip, the spare acknowledges a covered fill and the check reads `check:covered-fill`, in its
/// line and in its report. Under the control arm the same emptied pages leave the cell's result standing: that
/// arm sends no covered fill. A key that the spare answers with a hit ahead of any refill, and an owner that
/// keeps no refill, read `check:4`. A spare whose first start left a start record alone, as a start whose bind
/// was refused, and whose next start opens it, passes.
#[test]
fn the_whole_cycle_reads_its_rule_in_the_line_and_in_the_report_for_each_planted_fault() {
    let unrecorded: Plant = |cell| {
        std::fs::remove_file(cell.base.state.join("cell-generation.2")).unwrap();
    };
    let lost: Plant = |cell| assert!(emptied(cell) > 0, "premise: the pages held invalidations");
    let neither: Plant = |cell| {
        std::fs::remove_file(cell.base.state.join("cell-generation.2")).unwrap();
        assert!(emptied(cell) > 0, "premise: the pages held invalidations");
    };
    let rows = [
        ("no record", Cycled::of(unrecorded), (false, "check:4")),
        (
            "lost coverage",
            Cycled {
                arm: Some("event"),
                ..Cycled::of(lost)
            },
            (false, COVERED),
        ),
        (
            "the control arm",
            Cycled {
                arm: Some("control"),
                ..Cycled::of(lost)
            },
            (true, "opened fresh"),
        ),
        (
            "a hit ahead of any refill",
            Cycled {
                early: true,
                ..Cycled::of(|_| {})
            },
            (false, "check:4"),
        ),
        (
            "no refill kept",
            Cycled {
                forgetful: true,
                ..Cycled::of(|_| {})
            },
            (false, "check:4"),
        ),
        (
            "no record and lost coverage",
            Cycled::of(neither),
            (false, "check:4"),
        ),
        (
            "a start refused at its bind ahead of the spare's open",
            Cycled {
                refused_bind: true,
                ..Cycled::of(|_| {})
            },
            (true, "opened fresh"),
        ),
    ];
    for (row, cycled, (ok, code)) in rows {
        let Some(checked) = whole_cycle(&cycled) else {
            return;
        };
        assert_eq!(
            reason(&checked),
            (0, Some(ok), Some(code)),
            "{row}: {:?}",
            checked.result
        );
        assert_eq!(checked.lines, 2, "{row}");
        let report = checked.report.as_ref().expect("the check report");
        assert_eq!(
            (
                report["result"]["ok"].as_bool(),
                report["result"]["reason_code"].as_str()
            ),
            (Some(ok), Some(code)),
            "{row}: {report}"
        );
    }
}

/// A ledger with no witness ends the check with exit 2. With seven keys the pattern leaves no key invalidated:
/// no line prints and no report of the judged start stands.
#[test]
fn a_ledger_with_no_witness_ends_the_check_with_exit_2_and_leaves_no_report() {
    let seven = Cycled {
        keys: 7,
        ..Cycled::of(|_| {})
    };
    let Some(checked) = whole_cycle(&seven) else {
        return;
    };
    assert!(invalidated(&checked.acts).is_empty(), "premise");
    assert_eq!(
        (checked.exit, checked.lines, &checked.report),
        (2, 0, &None)
    );
}

/// A replace is checked once. Behind a check that passed, a second check exits 2 with no line, and the first
/// report stands byte for byte.
#[test]
fn a_second_check_behind_a_passed_one_exits_2_and_the_first_report_stands() {
    let twice = Cycled {
        again: true,
        ..Cycled::of(|_| {})
    };
    let Some(checked) = whole_cycle(&twice) else {
        return;
    };
    assert_eq!(reason(&checked), (0, Some(true), Some("opened fresh")));
    assert!(checked.report.is_some(), "the first check's report");
    assert_eq!(checked.again, Some((2, 0, true)));
}

/// A step that ends in an error ends the cycle. The coverage is lost, and the step's fills are answered
/// `Refused` with no status, as an owner answers that fails a fill for another cause than a covered version:
/// the check exits 1 with no line and no report. A second check exits 2 with no line and no report, since the
/// ledger holds the first check's refills under the judged open's session.
#[test]
fn a_step_that_ends_in_an_error_leaves_no_report_and_a_second_check_exits_2() {
    let lost: Plant = |cell| assert!(emptied(cell) > 0, "premise: the pages held invalidations");
    let ended = Cycled {
        unstated: true,
        again: true,
        ..Cycled::of(lost)
    };
    let Some(checked) = whole_cycle(&ended) else {
        return;
    };
    assert_eq!(
        (checked.exit, checked.lines, &checked.report),
        (1, 0, &None)
    );
    let refills = (checked.rows.iter()).filter(|line| line.session == checked.behind);
    assert!(refills.count() > 0, "premise: the first check refilled");
    assert_eq!(checked.again, Some((2, 0, true)));
}

#[test]
fn a_ledger_that_leaves_its_name_behind_the_cell_s_refills_ends_the_step_with_exit_1_and_no_report()
{
    let unlinked = Cycled {
        unlinked: true,
        ..Cycled::of(|_| {})
    };
    let Some(checked) = whole_cycle(&unlinked) else {
        return;
    };
    assert!(checked.rows.is_empty(), "premise: the ledger left its name");
    assert_eq!(
        (checked.exit, checked.lines, &checked.report),
        (1, 0, &None)
    );
}

#[test]
fn the_step_keeps_the_directory_and_the_ledger_hold_of_the_cell_s_check() {
    let lost: Plant = |cell| assert!(emptied(cell) > 0, "premise: the pages held invalidations");
    let kept: Plant = |_| {};
    let rows = [
        (false, kept, (true, "opened fresh")),
        (true, kept, (true, "opened fresh")),
        (true, lost, (false, COVERED)),
    ];
    for (substituted, plant, (ok, code)) in rows {
        let row = format!("substituted {substituted}, {code}");
        let cycled = Cycled {
            substituted,
            ..Cycled::of(plant)
        };
        let Some(checked) = whole_cycle(&cycled) else {
            return;
        };
        assert_eq!(reason(&checked), (0, Some(ok), Some(code)), "{row}");
        assert_eq!(checked.lines, 2, "{row}");
        let report = checked
            .report
            .as_ref()
            .expect("the judged directory's report");
        let stated = &report["result"];
        assert_eq!(
            (stated["ok"].as_bool(), stated["reason_code"].as_str()),
            (Some(ok), Some(code)),
            "{row}: {report}"
        );
        let untouched = substituted.then(Vec::new);
        assert_eq!(checked.replacement_entries, untouched, "{row}");
        assert!(checked.ledger_opened_once, "{row}");
    }
}
