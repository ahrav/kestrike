//! These tests exercise both hosts' agents and the supervisor's core when A's restart leaves the volume closed.
//!
//! A serves the warm volume beside its named standby C and stops. The supervisor's core then starts A's next
//! incarnations under its terms. Each incarnation publishes its `Starting` status and runs the production restart
//! under one fault. An exit that parks runs the production park, whose process publishes nothing: the fleet
//! harness fails a run in which the parked process of a refused restart publishes a status
//! (`PARKED_STATUS` in `net/takeover_history_tests/fleet/hosts.rs`). Any other exit ends the process, hands over
//! the final status `held_status` builds for it, and the core starts the next incarnation behind its backoff. A's
//! agent turns over what A's link holds each detector window, its heartbeats reach C's agent, and C's agent turns
//! with the stand-in probers of the fixture.
//!
//! Each run reads A's health bit at every turn, the turn of C's first nomination, the failure kinds C's detector
//! read of A, the exits of A's incarnations and the shard record. A's host then stops, and C's standby wait takes
//! the volume over and serves.
//!
//! The faults of A's host alone: the host-local record absent, torn, unreadable, bound to another instance, or
//! under another key than the volume record enrolls, and a read of it that unwinds. The device, the store and the
//! reservation table stand whole under each.

use super::*;
use crate::failover::admission::AdmissionError;
use crate::failover::fresh::tests as fresh_tests;
use crate::failover::fresh::{LocalRecords, Refusals};
use crate::failover::identity::Key as ReservationKey;
use crate::failover::poll::Holder;
use crate::failover::record::{LocalRecord, RecordError};
use crate::failover::report::Ended;
use crate::failover::restart::tests::own;
use crate::failover::restart::{Check, Local, LocalSource};
use crate::failover::single_reach::{HoldRecords, HoldSource};
use crate::failover::takeover::tests::c_record;
use crate::host::link::Incarnation;
use crate::host::recover::{Reached, Sources, held_status, recover};
use crate::host::recover_tests::reached_over;
use crate::host::serve::wait;
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event, Output, PUBLISH_TRIES, Policy, Terms, Unpublished,
    Wait,
};
use crate::host::{Refusal, Rerun};
use crate::storage::store::sim::Arm;

/// What A's restart finds where its host-local record stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    /// The record the volume record enrolls for A's attach.
    Own,
    Absent,
    /// A record whose checksum fails, as a torn or damaged sector leaves it.
    Torn,
    Unreadable,
    /// A record bound to another instance, C's.
    OtherInstance,
    /// A record of A's binding under another key than the volume record enrolls.
    OtherKey,
    /// The read unwinds.
    Unwinds,
}

/// A's host-local source under one [`Found`].
struct Kept(Found);

impl LocalSource for Kept {
    fn local(&self) -> Result<LocalRecord, Local> {
        match self.0 {
            Found::Own => Ok(crate::failover::assignment_tests::record()),
            Found::Absent => Err(Local::Absent),
            Found::Torn => Err(Local::Invalid(RecordError::Torn)),
            Found::Unreadable => Err(Local::Unreadable),
            Found::OtherInstance => Ok(c_record()),
            Found::OtherKey => Ok(fresh_tests::local_record()),
            Found::Unwinds => panic!("the read of the host-local record unwinds"),
        }
    }
}

impl LocalRecords for Kept {
    fn persist(
        &mut self,
        _: &Holder,
        _: u32,
        _: ReservationKey,
    ) -> Result<LocalRecord, AdmissionError> {
        unreachable!("the restart persists no local record")
    }

    fn retain_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        unreachable!("the restart retains no refusal")
    }

    fn release_refusal(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        unreachable!("the restart releases no refusal")
    }
}

impl HoldSource for Kept {
    fn held(&self, _: &LocalRecord) -> Result<bool, Local> {
        unreachable!("a restart of shared reach reads no hold")
    }

    fn release_held(&self, _: &LocalRecord) -> Result<(), AdmissionError> {
        unreachable!("a restart of shared reach releases no hold")
    }
}

impl HoldRecords for Kept {
    fn hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        unreachable!("the restart writes no hold")
    }

    fn release_hold(&mut self, _: &LocalRecord) -> Result<(), AdmissionError> {
        unreachable!("the restart releases no fresh hold")
    }
}

/// The one fault A's restarts run under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// A fault of A's host alone: its host-local record as [`Found`] names it.
    Local(Found),
    /// The control: the reply of the restart's bump is lost and the bump does not commit.
    BumpUnknown,
    /// The control: the store denies the restart's bump, as it denies every write of A's principal.
    BumpDenied,
    /// A state that is not of A's host alone: the reservation table shows nobody holding beside its recorded
    /// registrants.
    Unheld,
}

/// One restart of A through `recover` on A's pair, over `store` with `found` as its host-local record, as an
/// incarnation that marks `marks`. Returns the exit of the recovery, which acquired no tenure.
fn ended_through<S: Store>(
    store: S,
    reached: Reached,
    found: Found,
    registry: &Control,
    marks: (&mut RecoveryStatus, u64),
) -> Exit {
    let arena = arena_with(16, 9);
    let ticking = Ticking::default();
    let disk = crate::host::fencer_tests::host(registry, own(), 1).0;
    let fencer = fencer_of(disk, own(), &arena, &ticking);
    let mut client = Client::open(store, MemLog::default()).unwrap();
    let recovery = recover(
        &HostGate::qualified(),
        (Role::Restart, reached),
        (&inputs_of(a_host()), &[]),
        Sources {
            client: &mut client,
            local: &mut Kept(found),
            plane: &mut fresh_tests::plane(),
            refusals: &mut Refusals::default(),
        },
        fencer,
        Box::new(ZeroClock),
        marks,
    );
    match recovery {
        Recovery::Ended(ended) => ended.exit.clone(),
        Recovery::Tenure(_) => panic!("{found:?}: the restart acquired a tenure"),
        Recovery::Waits => panic!("{found:?}: the restart waits"),
    }
}

/// One restart of A under `fault`, as an incarnation that starts at `now_us` and marks `attempts`.
fn restart_under(
    fault: Fault,
    store: &Shared,
    registry: &Control,
    attempts: &mut RecoveryStatus,
    now_us: u64,
) -> Exit {
    let reached = reached_over(store);
    let marks = (attempts, now_us);
    match fault {
        Fault::Local(found) => ended_through(store.clone(), reached, found, registry, marks),
        Fault::BumpUnknown => {
            let bump = Arm::Timeout { commit: false };
            for arm in [Arm::Pass, Arm::Pass, Arm::Pass, bump] {
                store.schedule(arm);
            }
            ended_through(store.clone(), reached, Found::Own, registry, marks)
        }
        Fault::BumpDenied => {
            let denying = Denying {
                store: store.clone(),
                writes: Rc::new(Cell::new(0)),
            };
            ended_through(denying, reached, Found::Own, registry, marks)
        }
        Fault::Unheld => {
            for entry in &mut registry.borrow_mut().entries {
                entry.holder = false;
            }
            ended_through(store.clone(), reached, Found::Own, registry, marks)
        }
    }
}

/// What both agents read over one span of turns, one turn a detector window.
#[derive(Debug, Default)]
struct Span {
    turns: u64,
    /// The turns at which A's health bit read unhealthy, and the first of them.
    unhealthy: u64,
    first_unhealthy: Option<u64>,
    /// The turn of C's first nomination, at which the span ends.
    nominated: Option<u64>,
    /// The reports A's agent sealed, and those that hold an entry of the shard.
    reports: u64,
    entries: u64,
    /// The producer-missing gauge of the last report A's agent sealed.
    missing: Option<Members>,
    /// The turns at which the writer of A's agent refused a seal.
    unsealed: u64,
}

/// One turn of both agents at `now`: A's over the status its link holds, its heartbeats to C delivered, then C's.
fn turn_both(owner: &mut Owner, standby: &mut Standby, now: u64, span: &mut Span) {
    let out = owner_turn(owner, now);
    standby
        .inbound
        .borrow_mut()
        .extend(beats_to(&out, c_host()));
    if let Some(report) = &out.report {
        let report = Reader::default().accept(report, reader_key).unwrap();
        span.reports += 1;
        span.entries += u64::from(report.entries.iter().any(|entry| entry.shard == shard()));
        span.missing = Some(report.host.producer_missing);
    }
    span.unsealed += u64::from(out.seal_refused.is_some());
    span.turns += 1;
    if !owner.agent.healthy(now) {
        span.unhealthy += 1;
        span.first_unhealthy.get_or_insert(span.turns);
    }
    standby.turn(now);
    if standby.nominations.get() > 0 {
        span.nominated.get_or_insert(span.turns);
    }
}

/// The process id of A's incarnations under the core.
const PID: u32 = 2;

/// One run: A's incarnations under the supervisor's core and one fault, what both agents read beside them, and
/// C's takeover once A's host stops.
struct Closed {
    /// The incarnations the core started.
    starts: u64,
    /// The exit of each incarnation's restart, in order.
    exits: Vec<Exit>,
    span: Span,
    /// The failure kinds C's detector read of A during the span, each once, and the count of its readings of A
    /// as dead ahead of the span, while A served and stopped.
    read: Vec<Failure>,
    ahead: usize,
    /// The shard record ahead of the span and at its end.
    records: (ShardRecord, ShardRecord),
    /// The reservation commands A's incarnations issued during the span.
    commands: usize,
    /// C's takeover behind the span, where the run stops A's host, and the shard record behind it.
    taken: Option<Succeeded>,
    after: ShardRecord,
}

/// What a parked process of A publishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Parks {
    /// Nothing behind the `Starting` status, as the fleet harness requires of a refused restart's park.
    Silent,
    /// The control: one status as the park begins, `Status::parked` of the incarnation's `Starting` status, the
    /// status a retired serving tenure's park publishes of its last one.
    Labeled,
}

/// The production park of A's process, for the rest of the span: each view period both agents turn and the park
/// reads the role again. The process publishes nothing inside it. The park ends at its stop request, which the
/// span's end or C's first nomination raises.
fn park(
    (store, owner, standby): (&Shared, &mut Owner, &mut Standby),
    (now, turns, span): (&mut u64, u64, &mut Span),
) {
    let stop = AtomicBool::new(false);
    let holder = holder_of(a_host());
    let left = wait(
        &HostGate::qualified(),
        Role::Restart,
        (shard(), &holder),
        &mut client(store),
        &stop,
        || {
            if span.turns >= turns || span.nominated.is_some() {
                stop.store(true, Ordering::Release);
                return;
            }
            *now += H;
            turn_both(owner, standby, *now, span);
        },
    );
    assert_eq!(left, Exit::Stopped, "the park ends at its stop request");
}

/// A serves and stops. The core of `policy` then runs A's incarnations under `fault` for `turns` detector windows
/// or until C's first nomination, with A's agent at the restart grace `grace_us`. A park publishes what `parks`
/// names, and the stand-in probers answer `reading`. A's host then stops, and C's standby wait takes the volume
/// over, except under [`Fault::Unheld`], whose table a takeover refuses.
fn closed(
    fault: Fault,
    policy: Policy,
    (turns, grace_us): (u64, u64),
    (parks, reading): (Parks, Reading),
) -> Closed {
    let volume = warm_volume_certified(0);
    let store = volume.0.clone();
    let (registry, media, exit, mut owner, mut standby) = serve_beside(volume, &store);
    assert_eq!(exit, Exit::Stopped);
    owner.agent.set_restart_grace(grace_us);
    standby.reading = reading;
    let ahead = standby.read.take().len();
    let before = shard_now(&store);
    let issued = registry.borrow().log.len();
    let mut now = standby.now.get() + H;
    resync(&mut owner.agent, &store, now);
    resync(&mut standby.agent, &store, now);
    let mut core = Core::new(policy, Incarnation::new(1));
    let mut keeper = Unpublished::new();
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let mut span = Span::default();
    let (mut exits, mut starts) = (Vec::new(), 0);
    let mut due = Some(now + H);
    let mut child: Option<Status> = None;
    while span.turns < turns && span.nominated.is_none() {
        now += H;
        if let Some(starting) = child.take() {
            // The sequence runs one window behind the incarnation's `Starting` status, which A's agent took.
            let exit = restart_under(fault, &store, &registry, &mut attempts, now);
            exits.push(exit.clone());
            if exit.parks() {
                if parks == Parks::Labeled {
                    let parked = starting.parked(&exit);
                    assert!(owner.link.status.publish(parked), "the parked status");
                    let _ = core.step(Event::status(&parked));
                }
                turn_both(&mut owner, &mut standby, now, &mut span);
                let hosts = (&store, &mut owner, &mut standby);
                park(hosts, (&mut now, turns, &mut span));
                break;
            }
            let last = held_status(
                (&holder_of(a_host()), shard(), starting.run()),
                &exit,
                &attempts,
                now,
            );
            let label = Some(Ended::from(&exit));
            let ended = starting.incarnation;
            let mut out = keeper.end(&mut core, ended, now, label, last.map(Box::new));
            while let Some(Output::Publish { incarnation }) = out {
                let accepted = (keeper.status(incarnation))
                    .is_some_and(|status| owner.link.status.publish(*status));
                out = core.step(Event::Published {
                    incarnation,
                    accepted,
                });
            }
            let Some(Output::Wake { at_us }) = out else {
                panic!("{fault:?}: the core answered an end with {out:?}");
            };
            due = Some(at_us);
        } else if due.is_some_and(|at| now >= at) {
            match core.step(Event::Tick { now_us: now }) {
                Some(Output::Start { incarnation, ended }) => {
                    starts += 1;
                    let starting = Status {
                        ended,
                        ..Status::idle(shard(), volume_id(), (PID, incarnation), Phase::Starting)
                    };
                    assert!(owner.link.status.publish(starting), "the Starting status");
                    let _ = core.step(Event::status(&starting));
                    (child, due) = (Some(starting), None);
                }
                Some(Output::Wake { at_us }) => due = Some(at_us),
                other => panic!("{fault:?}: the core answered a due tick with {other:?}"),
            }
        }
        turn_both(&mut owner, &mut standby, now, &mut span);
    }
    let mut read = Vec::new();
    for failure in standby.read.take() {
        if !read.contains(&failure) {
            read.push(failure);
        }
    }
    let record = shard_now(&store);
    let commands = registry.borrow().log.len() - issued;
    // A's host stops: its agent turns no more, and the probers read the silence.
    standby.reading = SILENT;
    let taken = (fault != Fault::Unheld).then(|| succeed(&store, &media, &registry, &mut standby));
    Closed {
        starts,
        exits,
        span,
        read,
        ahead,
        records: (before, record),
        commands,
        taken,
        after: shard_now(&store),
    }
}

/// One second of the supervisor's terms and of the restart grace, in the detector windows of this stage.
const SECOND: u64 = 1_000_000;

/// The supervisor's own terms: a first backoff of 1 s, a cap of 8 s and three publish tries, with the run-behind
/// and start bounds that bring one restart to the restart grace.
fn terms() -> Terms {
    Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 12 * SECOND,
        start_us: 40 * SECOND,
        tries: PUBLISH_TRIES,
    }
}

fn own_policy() -> Policy {
    Policy::new(terms(), None).unwrap()
}

/// The exit label of each incarnation, with the count of each run of equal labels.
fn labels(exits: &[Exit]) -> String {
    let mut runs: Vec<(Ended, usize)> = Vec::new();
    for exit in exits {
        let label = Ended::from(exit);
        match runs.last_mut() {
            Some((last, count)) if *last == label => *count += 1,
            _ => runs.push((label, 1)),
        }
    }
    (runs.iter())
        .map(|(label, count)| format!("{label:?}x{count}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Terms whose cap, two restart graces, puts one restart past the grace, with the wait they name.
fn long_policy() -> Policy {
    let wait = Wait {
        name: "a backoff cap of two restart graces",
        effect: "the agent reads an owner silent inside a backoff past the grace",
    };
    let terms = Terms {
        cap_us: 2 * RESTART_GRACE_US,
        ..terms()
    };
    Policy::new(terms, Some(wait)).unwrap()
}

/// The detector windows in `graces` restart graces.
fn windows(graces: u64) -> (u64, u64) {
    (graces * RESTART_GRACE_US / H, RESTART_GRACE_US)
}

/// The retained set, which C serves behind its takeover.
fn retained_set() -> Vec<(u8, Option<Vec<u8>>)> {
    (1..=4).map(|n| (n, Some(retained(n)))).collect()
}

/// Asserts that C took the volume over behind A's host stop: C's tenure served the retained set and the shard
/// record names C owner one attempt above the record the span left.
fn opened_by_the_standby(name: &str, closed: &Closed) {
    let taken = closed.taken.as_ref().expect("the run stops A's host");
    assert_eq!(taken.exit, Exit::Stopped, "{name}");
    assert_eq!(
        taken.served,
        retained_set(),
        "{name}: C serves the retained set"
    );
    let (after, left) = (&closed.after, &closed.records.1);
    assert_eq!((after.owner, after.standby), (c_host(), None), "{name}");
    assert_eq!(after.attempts, left.attempts + 1, "{name}");
}

/// Asserts that A read healthy at every turn of the whole span, C was never nominated and the shard record
/// stands as it stood ahead of the span.
fn healthy_and_unnominated(name: &str, closed: &Closed, turns: u64) {
    let span = &closed.span;
    assert_eq!(closed.ahead, 0, "{name}: C read A alive while A served");
    assert_eq!(span.turns, turns, "{name}: the span ran whole");
    assert_eq!((span.unhealthy, span.nominated), (0, None), "{name}");
    assert_eq!(closed.records.0, closed.records.1, "{name}: the record");
}

/// The turn at which A's agent first reads a process silent whose one status, `Starting`, it took at the span's
/// first turn: one restart grace of windows behind that turn, and one more.
fn silent_at() -> u64 {
    RESTART_GRACE_US / H + 2
}

/// The four host-local records that park A's restart, each with the refusal the restart gives it.
fn parking() -> [(Found, Local); 4] {
    [
        (Found::Absent, Local::Absent),
        (Found::Torn, Local::Invalid(RecordError::Torn)),
        (Found::OtherInstance, Local::Binding),
        (Found::OtherKey, Local::Altered),
    ]
}

/// A restart that refuses its host-local record parks with no device command and no bump, and its process
/// publishes nothing. A's agent reads it silent one restart grace behind its `Starting` status, C is nominated four
/// windows later on the probers' declared votes, and C's takeover serves the retained set. No report A's agent
/// seals holds an entry of the shard, and each counts the owned role without a producer.
#[test]
fn an_owner_parked_on_its_host_local_record_reads_silent_a_restart_grace_later_and_is_taken_over() {
    let (turns, grace) = windows(2);
    for (found, refusal) in parking() {
        let name = format!("{found:?}");
        let silent = (Parks::Silent, DECLARED);
        let closed = closed(Fault::Local(found), own_policy(), (turns, grace), silent);
        let parked = Exit::Refused(Refusal::Restart(Check::Local(refusal)));
        assert_eq!(
            closed.exits,
            [parked],
            "{name}: one incarnation, which parks"
        );
        let span = &closed.span;
        assert_eq!(span.first_unhealthy, Some(silent_at()), "{name}");
        assert_eq!(span.nominated, Some(silent_at() + 4), "{name}");
        assert_eq!(
            span.unhealthy, 5,
            "{name}: unhealthy from its first such turn on"
        );
        assert!(closed.read.contains(&Failure::Declared), "{name}");
        assert!(span.reports > 0, "{name}: A's agent sealed reports");
        assert_eq!((span.entries, span.unsealed), (0, 0), "{name}");
        let missing = Members::Known { used: 1, limit: 1 };
        assert_eq!(
            span.missing,
            Some(missing),
            "{name}: the role has no producer"
        );
        assert_eq!(closed.records.0, closed.records.1, "{name}: the record");
        assert_eq!(closed.commands, 0, "{name}: no reservation command");
        opened_by_the_standby(&name, &closed);
    }
}

/// The control: a refused restart's park that publishes one status as it begins, `Status::parked` of its
/// `Starting` status, as a retired serving tenure's park publishes of its last status. The health rule counts no
/// silence behind a parked status, so over five restart graces A reads healthy at every turn and C is never
/// nominated, though the probers vote the declared reading. The fleet harness fails a run whose refused restart's
/// park publishes a status. C's takeover serves the retained set once A's host stops.
#[test]
fn the_control_whose_refused_restart_publishes_one_parked_status_is_never_nominated() {
    let (turns, grace) = windows(5);
    for (found, refusal) in parking() {
        let name = format!("{found:?}");
        let labeled = (Parks::Labeled, DECLARED);
        let closed = closed(Fault::Local(found), own_policy(), (turns, grace), labeled);
        let parked = Exit::Refused(Refusal::Restart(Check::Local(refusal)));
        assert_eq!(closed.exits, [parked], "{name}");
        healthy_and_unnominated(&name, &closed, turns);
        assert_eq!(closed.span.entries, 0, "{name}: no entry of the shard");
        assert_eq!(closed.commands, 0, "{name}: no reservation command");
        opened_by_the_standby(&name, &closed);
    }
}

/// A park on a reservation nobody holds is silent as every refused restart's park is, so A's agent reads it silent
/// one restart grace behind its `Starting` status and C is nominated four windows later. The run stops no host:
/// a takeover's Report #1 with nobody holding refuses.
#[test]
fn an_owner_parked_on_a_reservation_nobody_holds_is_nominated_a_restart_grace_later() {
    let silent = (Parks::Silent, DECLARED);
    let closed = closed(Fault::Unheld, own_policy(), windows(2), silent);
    let unheld = Exit::Refused(Refusal::Restart(Check::Unheld));
    assert_eq!(closed.exits, [unheld]);
    let span = &closed.span;
    assert_eq!(span.first_unhealthy, Some(silent_at()));
    assert_eq!(span.nominated, Some(silent_at() + 4));
    assert_eq!(closed.records.0, closed.records.1, "the record");
    assert!(closed.taken.is_none(), "the run stops no host");
}

/// An owner whose every incarnation ends short of `Serving` with a rerun restarts inside the restart grace under
/// the supervisor's own terms, whose run-behind bound, cap and start bound sum to that grace. Each `Starting`
/// status reaches A's agent before the last one is a grace old: over five restart graces A reads healthy at every
/// turn and C is never nominated. The restarts issue no reservation command and no bump, and C's takeover serves
/// the retained set once A's host stops.
#[test]
fn an_owner_that_restarts_short_of_serving_reads_healthy_under_the_supervisors_own_terms() {
    let (turns, grace) = windows(5);
    for (found, rerun) in [
        (Found::Unreadable, Rerun::Records),
        (Found::Unwinds, Rerun::Unwound),
    ] {
        let name = format!("{found:?}");
        let silent = (Parks::Silent, DECLARED);
        let closed = closed(Fault::Local(found), own_policy(), (turns, grace), silent);
        // Backoffs of 1, 2 and 4 s and then 8 s each: 40 starts in five graces of 60 s.
        assert_eq!(closed.starts, 40, "{name}");
        assert_eq!(closed.exits.len() as u64, closed.starts, "{name}");
        assert!(
            closed.exits.iter().all(|exit| *exit == Exit::Rerun(rerun)),
            "{name}: {}",
            labels(&closed.exits)
        );
        healthy_and_unnominated(&name, &closed, turns);
        assert_eq!(closed.commands, 0, "{name}: no reservation command");
        opened_by_the_standby(&name, &closed);
    }
}

/// The same loop under terms whose cap is two restart graces reads silent inside the first backoff past the
/// grace: the seventh incarnation ends 63 s of backoff behind the first, its 64 s backoff passes the grace, and C
/// is nominated four windows later on the probers' declared votes.
#[test]
fn the_restart_loop_is_nominated_inside_the_first_backoff_past_the_restart_grace() {
    let silent = (Parks::Silent, DECLARED);
    let fault = Fault::Local(Found::Unreadable);
    let closed = closed(fault, long_policy(), windows(5), silent);
    assert_eq!(labels(&closed.exits), "Rerunx7");
    let span = &closed.span;
    let first = span.first_unhealthy.expect("A reads unhealthy");
    // Seven incarnations each run one window and take one more to start behind their wake.
    let past = 63 * SECOND / H + RESTART_GRACE_US / H;
    assert!(
        (past..past + 16).contains(&first),
        "the first unhealthy turn, {first}, lies behind 63 s of backoff and one grace"
    );
    assert_eq!(span.nominated, Some(first + 4));
    assert!(closed.read.contains(&Failure::Declared));
    opened_by_the_standby("long cap", &closed);
}

/// A restart held at a bump the store denies hands over no final status. Under the supervisor's restarts its next
/// incarnation starts one backoff later with the exit label `held`, so A reads unhealthy from that `Starting`
/// status on and C is nominated four windows behind it, one backoff of 1 s behind the hold.
#[test]
fn a_restart_held_on_a_denied_bump_is_nominated_one_backoff_behind_its_hold() {
    let closed = closed(
        Fault::BumpDenied,
        own_policy(),
        windows(1),
        (Parks::Silent, DECLARED),
    );
    assert!(matches!(
        closed.exits[..],
        [Exit::Held { .. }, Exit::Held { .. }]
    ));
    let span = &closed.span;
    let backoff = BACKOFF_US / H;
    let first = span.first_unhealthy.expect("A reads unhealthy");
    assert!(
        (backoff..backoff + 5).contains(&first),
        "the first unhealthy turn, {first}, lies one backoff behind the hold"
    );
    assert_eq!(span.nominated, Some(first + 4));
    assert_eq!(span.entries, 0, "the denied hold reaches no report");
    assert_eq!(closed.records.0, closed.records.1, "the record");
    opened_by_the_standby("denied", &closed);
}

/// A nomination rests on the probers' vote. Where they answer a stall, C is nominated neither over a restart held
/// at a bump whose reply is lost nor over a silent park, though A reads unhealthy at every turn behind its first
/// such turn and C's detector reads the declaration: gray votes of the one prober class nominate nothing.
#[test]
fn probers_that_read_a_stall_nominate_neither_a_held_restart_nor_a_silent_park() {
    let gray = Reading::Dead(Failure::Gray);
    let (turns, grace) = windows(2);
    let held = closed(
        Fault::BumpUnknown,
        own_policy(),
        (turns, grace),
        (Parks::Silent, gray),
    );
    let parked = Fault::Local(Found::Absent);
    let parked = closed(parked, own_policy(), (turns, grace), (Parks::Silent, gray));
    for (name, closed, first) in [("held", &held, 2), ("parked", &parked, silent_at())] {
        let span = &closed.span;
        assert_eq!(span.turns, turns, "{name}: the span ran whole");
        assert_eq!(span.first_unhealthy, Some(first), "{name}");
        assert_eq!(
            span.unhealthy,
            turns - first + 1,
            "{name}: unhealthy from then on"
        );
        assert_eq!(span.nominated, None, "{name}");
        assert!(closed.read.contains(&Failure::Declared), "{name}");
    }
}
