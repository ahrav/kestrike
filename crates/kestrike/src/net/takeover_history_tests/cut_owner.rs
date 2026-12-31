//! One hand-written history of an owner that is cut off from the store while a standby takes its volume over, with
//! a write of the owner's in flight at the standby's preempt, run in the two orders of the standby's enrollment and
//! under the two statuses the harness scripts for such a write.
//!
//! The question the history answers is what first ends the cut-off owner's tenure. The lab exercise that cuts a
//! serving owner from the store counts a run only where the owner withdraws on a device status, the report's labels
//! `Conflict` or `PreemptAborted`: there the volume refused the owner, and no record of the store did. The answer
//! can depend on when the standby enrolled, since an enrollment behind the cut is one the owner never reads. Under
//! this history's one Report the order changes what the owner's views read and reaches no cause.
//!
//! The history, as states of its procedure ([`run`]):
//!
//! 1. A single-shard world whose record names the seeded checkpoint. C takes it over, serves and reads every
//!    object.
//! 2. C's production serving duties are built over C's own reach of the store ([`Faulted`]), with a view period of
//!    [`VIEW`] rounds, and turn until C's journal is open. The reconciler's fresh-host steps name D standby either
//!    ahead of that, so that the view of C's open follows the enrollment ([`Order::Ahead`]), or behind the cut's
//!    start, so that no read of C's holds it ([`Order::Inside`]).
//! 3. The cut: an outage stops every request of C's reach from here to the history's end, while the world's store
//!    stays whole for D. C turns [`CUT`] rounds under its duties, in which each view is refused. Under
//!    [`Order::Inside`] the enrollment follows the outage's start.
//! 4. D's takeover runs over a device that runs a window between the takeover's compare-and-swap and its preempt
//!    (`deposed_commands::Windowed`). In the window C turns two view periods more under its duties and then
//!    receives a fill whose one write is submitted and stays unexecuted at the device.
//! 5. Behind the preempt the harness ends the held write with the status it scripts for the run ([`Status`]), and C
//!    is stepped.
//!
//! What the history pins, by what each reading rests on:
//!
//! - Through the cut the library's serving machine keeps C serving: no turn of the duties names an exit and the
//!   authority records no withdrawal, in either order. A view that the store refuses moves no serving state, and
//!   C serves on the one Report of its gate, under a window that does not end.
//! - Behind the preempt C's authority withdraws on the held write's status, as its first cause, under the label of
//!   that status: `Conflict` for Reservation Conflict and `PreemptAborted` for a command that a Preempt-and-Abort
//!   aborted, in either order. The status is the harness's script, as the parent module states for a deposed
//!   tenure's waiting command: the simulated device draws no fence of its own, so the history shows which cause
//!   the owner records for a status and establishes no premise of the device. It runs no held write that the device
//!   executes.
//! - The tally of C's store client, as the duties report its gain each turn, names the end of the store cycle
//!   (`host::cycle::CycleEnd`) from the first refused view on, and names it still at the preempt. The reading is the
//!   tally's, as a caller sees it that reads the tally on each turn: such a caller reads the end more than [`CUT`]
//!   rounds ahead of the preempt. On that reading the serving duties name no exit and the authority records no
//!   withdrawal. A composition whose turn reads the tally, as `host::range_serves` does, ends the tenure there with
//!   no withdrawal recorded. The lab owner's run ends so where its check falls inside that span: the period of its
//!   check is not read here. [`run`] returns the end with the rounds its first reading stood ahead of the preempt
//!   and the end the tally names at the preempt.
//! - The control runs the history over a reach that is never cut. C's view in the window then reads the record D's
//!   takeover wrote, and C withdraws on that record ahead of the preempt, with no write held: the cut accounts for
//!   the place and the kind of the witness's first cause, the script for the status.
//!
//! - The journal's reading ([`fills_inside_the_cut`]): a cut-off owner that takes fills sends one shard-record
//!   write on the read its duties held at the cut, a suffix step by the code's reading, that write ends unknown,
//!   and no write follows while the views are refused. The journal's room for one more PUT, read as a PUT's first
//!   PREPARE reads it, then refuses, so a load of PUTs reaches the device only for as long as that room lasts.
//!
//! What the history does not show. In the witness C makes no store write inside the cut: its held fill is never
//! published. It runs no PUT through a client: the fills of the journal's reading are local ones, which the
//! storage publishes past the point where a PUT's PREPARE is refused. The authority of these histories issues one
//! Report in its tenure, at its gate, under a window that does not end, so the history shows nothing of a periodic
//! Report that reads the loss of the reservation ahead of a command's status, and its clock counts rounds and no
//! time of a nomination.
//!
//! The history is written by hand, draws nothing and binds no trace or model, so it carries no trace-replay credit.
//! It judges no history through the oracle: D serves nothing here, and what a deposed tenure's write leaves on the
//! media is `deposed_commands`' to judge.

use super::deposed_commands::takeover_around;
use super::*;
use crate::failover::evidence::PREEMPT_ABORTED;
use crate::failover::report::Withdrawal;
use crate::failover::serving::{Cause, Deposing};
use crate::host::cycle::CycleEnd;
use crate::host::duties::capture_tests::policy_bounded;
use crate::host::duties::{Open, Periods};
use crate::storage::SuffixShort;
use crate::storage::WritableFill;
use crate::storage::store::sim::{ActorFaults, Faulted, MemLog, Sent};

/// The objects the seeded checkpoint holds.
const OBJECTS: u8 = 4;
/// The view period of C's duties, in rounds.
const VIEW: u64 = 8;
/// The rounds C turns inside the cut ahead of D's takeover: four view periods.
const CUT: u64 = 4 * VIEW;
/// The turns a wait for C's open journal may take.
const TURNS: u64 = 64;
/// The rounds C is stepped behind D's preempt.
const BEHIND: u64 = 4;
/// The actor of C's own reach of the store, the one the outage names.
const C_ACTOR: u32 = 1;
/// The most fills C takes inside the cut in the journal's reading.
const FILLS: u8 = 200;

/// When the reconciler enrolls D and names it standby.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Order {
    /// Ahead of the cut: the view of C's open follows the enrollment.
    Ahead,
    /// Inside the cut: no read of C's holds the enrollment.
    Inside,
}

/// The status the harness scripts for C's held write behind D's preempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    /// Reservation Conflict, the harness's standing script for a deposed tenure's waiting command.
    Conflict,
    /// The status of a command that a Preempt-and-Abort aborted.
    Aborted,
}

/// Tenure C under its production serving duties over its own reach of the store.
struct Cut<'a, 'w> {
    c: &'a mut Serving<'w>,
    duties: crate::host::Duties<'w, Faulted<Shared>, MemLog, TestPlatform>,
    faults: Rc<RefCell<ActorFaults>>,
    /// The round of the first turn whose reading of the store tally named the end of the cycle, with that end.
    ended: Option<(u64, CycleEnd)>,
}

impl<'a, 'w> Cut<'a, 'w> {
    /// C's duties over its own reach of `world`'s store, built at C's current round: a view every [`VIEW`]
    /// rounds and a capture policy whose time ceiling no round of the history reaches.
    fn over(world: &World, c: &'a mut Serving<'w>) -> Self {
        let faults = Rc::new(RefCell::new(ActorFaults::default()));
        let reach = Faulted {
            inner: world.records.clone(),
            actor: C_ACTOR,
            faults: Rc::clone(&faults),
        };
        let client = StoreClient::open(reach, MemLog::default()).expect("the duties' store client");
        let view_us = VIEW * ROUND_US;
        let periods = Periods::new(&world.bounds, view_us, view_us, (1, ROUND_US));
        let never_ns = (c.time() + (1 << 20) * ROUND_US) * 1_000;
        let mut duties = capturing_duties(
            c,
            c_host(),
            client,
            (
                periods.expect("periods the world's bounds admit"),
                policy_bounded(never_ns, 1 << 12),
            ),
        );
        duties.period_only = true;
        Self {
            c,
            duties,
            faults,
            ended: None,
        }
    }
}

impl Cut<'_, '_> {
    /// One round of C under its duties. Behind the duties' turn it reads the gain of the store client's tally as
    /// the duties report it, and keeps the first round whose reading names the end of the cycle. Returns the exit
    /// the duties named.
    fn turn(&mut self) -> Option<crate::host::Exit> {
        let now = self.c.step();
        let exit = self.duties.turn(&mut self.c.owner, now);
        let end = self.duties.observed().store.as_ref().and_then(CycleEnd::of);
        if let (None, Some(end)) = (self.ended, end) {
            self.ended = Some((self.c.turn, end));
        }
        exit
    }

    /// Turns C until its duties' open ended with its journal open, each turn with no exit.
    fn open(&mut self) {
        for _ in 0..TURNS {
            assert_eq!(self.turn(), None, "C's duties keep the tenure serving");
            let journal = self.c.storage.with_suffix(|log| log.is_open());
            if self.duties.open() == Open::Opened && journal == Ok(true) {
                return;
            }
        }
        panic!("C's duties did not open its journal in {TURNS} turns");
    }

    /// Step 3: C turns [`CUT`] rounds under its duties. Each turn names no exit and leaves the authority with no
    /// withdrawal.
    fn inside(&mut self) {
        for _ in 0..CUT {
            let exit = self.turn();
            let withdrawal = self.c.owner.authority_withdrawal();
            assert_eq!(
                (exit, withdrawal),
                (None, None),
                "ahead of the takeover the duties name no exit and the authority records no withdrawal"
            );
        }
    }

    /// Step 4's command: C receives a fill of a key outside the seeded cut, whose one write is submitted and
    /// stays unexecuted at the device. Returns that fill. No turn follows.
    fn hold_a_write<'w>(c: &mut Serving<'w>) -> WritableFill<'w, 'w, TestPlatform> {
        c.idle_device();
        let (metadata, body) = (METADATA as usize, BODY as usize);
        let key = object_key(OBJECTS + 1);
        let reserved = crate::storage::owner_fixture::reserve_at(
            c.storage,
            &key,
            CacheVersion(1),
            metadata,
            body,
        );
        let mut fill = reserved.expect("a reserved fill of a key outside the cut");
        let payload = content(OBJECTS + 1, SECOND);
        let mut budget = WorkBudget::with_io(0, usize::MAX, usize::MAX);
        let taken = c.owner.receive_fill(&mut fill, &payload, &mut budget);
        assert!(
            matches!(taken, Ok(taken) if taken == payload.len()),
            "the fill takes its bytes: {taken:?}"
        );
        let waiting = (c.control.pending(), c.control.ready(Stage::Execute).len());
        assert_eq!(waiting, (1, 1), "the fill's one write waits unexecuted");
        fill
    }

    /// Step 5: behind D's preempt the harness ends the held write with `status`, and C is stepped [`BEHIND`]
    /// rounds without its duties, as `deposed_commands` steps a deposed tenure. The harness's standing script
    /// gives Reservation Conflict; for [`Status::Aborted`] the write takes its status here and is executed at once,
    /// so that script never meets it. In those rounds C issues no command: its device accepts none, and the count
    /// of medium submissions its driver keeps, admitted or refused, does not move. Returns the cause the authority
    /// recorded.
    fn fenced(&mut self, status: Status) -> Option<Cause> {
        if status == Status::Aborted {
            let aborted = Fault::Status(DeviceStatus::Nvme(PREEMPT_ABORTED << 1));
            for token in self.c.control.ready(Stage::Execute) {
                let scripted = self.c.control.try_fault(token, aborted);
                scripted.expect("the held write takes the abort's status");
                self.c.control.execute(token);
            }
        }
        self.c.fence(true);
        let submitted = (
            accepted_by(&self.c.control),
            self.c.registry.borrow().medium,
        );
        for _ in 0..BEHIND {
            self.c.step();
        }
        let behind = (
            self.c.control.pending(),
            accepted_by(&self.c.control),
            self.c.registry.borrow().medium,
        );
        assert_eq!(
            behind,
            (0, submitted.0, submitted.1),
            "the held write reached its terminal, and behind the preempt C's device accepted no command and its \
             driver counted no medium submission"
        );
        self.c.owner.authority_withdrawal()
    }
}

/// What a run of the history read.
#[derive(Debug, PartialEq, Eq)]
struct Ran {
    /// C's requests on the shard record inside the cut, from the outage's start to the end of step 3: its stopped
    /// reads are the views the outage refused, and they are views alone where it counts no write.
    views: Sent,
    /// The first cause C's authority recorded, as the report labels it.
    label: Option<Withdrawal>,
    /// Whether that cause stood ahead of D's preempt.
    ahead: bool,
    /// The end of the store cycle that the tally named, and how many rounds ahead of the preempt its first
    /// reading stood.
    cycle: Option<(CycleEnd, u64)>,
    /// The end of the store cycle that the tally names at the preempt.
    standing: Option<CycleEnd>,
}

/// Runs the procedure with D enrolled at `order` and C's held write ended with `status`, over a reach that the
/// outage stops from step 3 on where `severed` holds and that stays whole where it does not, which is the plant
/// of the history's control. In the window C first turns two view periods under its duties, so that a view of a
/// whole reach reads the record D's takeover wrote, and holds its write only where it then still serves. It
/// asserts each step's premises: that C reads every object, that the tally names no end ahead of the cut, that
/// the window lies behind the takeover's write and ahead of its preempt with C still registered, and that the
/// preempt removed C's registration.
fn run(order: Order, status: Status, severed: bool) -> Ran {
    let mut world = World::new(OBJECTS, false);
    serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), usize::from(OBJECTS));
        if order == Order::Ahead {
            world.designate_fresh();
        }
        let _inline = Inline::set();
        let mut cut = Cut::over(world, c);
        cut.open();
        assert_eq!(cut.ended, None, "ahead of the cut the tally names no end");
        let key = crate::storage::store::Key::Shard(world.shard);
        let sent = |cut: &Cut<'_, '_>| cut.faults.borrow().sent(C_ACTOR, &key);
        let started = sent(&cut);
        if severed {
            // The outage stands from the next request of C's reach on, so no read of C's follows an enrollment
            // inside it.
            cut.faults.borrow_mut().outage(Some(C_ACTOR), 0, u64::MAX);
        }
        if order == Order::Inside {
            world.designate_fresh();
        }
        cut.inside();
        let views = sent(&cut).since(started);
        let version = world.record_version();
        let (mut held, mut ahead) = (None, None);
        cut.c.detaches = false;
        takeover_around(world, (d_host(), None), |world| {
            let moved = world.record_version() == version + 2;
            assert!(
                moved && !cut.c.deposed() && cut.c.owner.authority_withdrawal().is_none(),
                "the window lies behind the takeover's write and ahead of its preempt, and C serves into it"
            );
            for _ in 0..2 * VIEW {
                let exit = cut.turn();
                ahead = cut.c.owner.authority_withdrawal();
                if exit.is_some() || ahead.is_some() {
                    return;
                }
            }
            held = Some(Cut::hold_a_write(cut.c));
        });
        assert!(cut.c.deposed(), "D's preempt removed C's registration");
        let preempted = cut.c.turn;
        let standing = cut.duties.observed().store.as_ref().and_then(CycleEnd::of);
        let behind = held.is_some().then(|| cut.fenced(status)).flatten();
        // The fill ends here, behind its write's terminal.
        drop(held);
        Ran {
            views,
            label: ahead.or(behind).map(Withdrawal::from),
            ahead: ahead.is_some(),
            cycle: cut.ended.map(|(at, end)| (end, preempted - at)),
            standing,
        }
    })
}

/// The two orders of D's enrollment, each with its name.
const ORDERS: [(Order, &str); 2] = [
    (Order::Ahead, "D enrolled ahead of the cut"),
    (Order::Inside, "D enrolled inside the cut"),
];

/// An owner that is cut off from the store serves through the cut and into the window behind its successor's
/// takeover write, and withdraws first on the status its held write ends with: under `Conflict` for Reservation
/// Conflict and under `PreemptAborted` for the status of a command that a Preempt-and-Abort aborted, whether the
/// standby enrolled ahead of the cut or inside it. Inside the cut the outage refused one view a view period, and C
/// sent no write of its shard record. A serving machine that withdrew on a refused view would record its cause
/// ahead of the preempt, and one that recorded a held write's status under the Report's label would fail the label.
#[test]
fn an_owner_cut_off_from_the_store_withdraws_first_on_the_status_of_its_held_write_in_either_order()
{
    let statuses = [
        (Status::Conflict, Withdrawal::Conflict),
        (Status::Aborted, Withdrawal::PreemptAborted),
    ];
    let refused = Sent {
        reads: CUT / VIEW,
        writes: 0,
        stopped: CUT / VIEW,
    };
    for (order, name) in ORDERS {
        for (status, label) in statuses {
            let ran = run(order, status, true);
            assert_eq!(
                (ran.label, ran.ahead),
                (Some(label), false),
                "{name}, {status:?}"
            );
            assert_eq!(
                ran.views, refused,
                "{name}, {status:?}: inside the cut the outage refused one view a view period, and C sent no write"
            );
        }
    }
}

/// The control: the same history over a reach that is never cut. C's view in the window reads the record D's
/// takeover wrote, and C's first cause stands ahead of the preempt under the label `Flipped`, in either order: the
/// shard record of the store deposed the owner, since this history retires no volume, and its held write was never
/// submitted. So the cut accounts for the place and the kind of the witness's first cause, the script for the status.
#[test]
fn control_an_owner_that_still_reads_the_store_withdraws_on_its_record_ahead_of_the_preempt() {
    for (order, name) in ORDERS {
        let ran = run(order, Status::Conflict, false);
        assert_eq!(
            (ran.label, ran.ahead),
            (Some(Withdrawal::Flipped), true),
            "{name}: {ran:?}"
        );
        assert_eq!((ran.views.stopped, ran.cycle), (0, None), "{name}");
    }
}

/// The reading that a caller takes which reads the tally on each turn stands ahead of the preempt in either order:
/// the tally of the cut-off owner's store client names the end of the cycle, an unavailable read, from the cut's
/// first view period on, a whole cut and a view period or more ahead of the preempt, and names it still at the
/// preempt. On that reading the serving duties name no exit and the authority records no withdrawal, which the
/// witness above shows. A composition whose turn reads the tally, as `host::range_serves` does, ends the tenure
/// there with no withdrawal recorded; the lab owner's run ends so where its check falls inside that span, and the
/// period of its check is not read here. A client whose tally counted no refused read would name no end, and one
/// whose end cleared on a later turn would name none at the preempt.
#[test]
fn the_tally_of_a_cut_off_owner_names_the_end_of_its_store_cycle_ahead_of_the_preempt_in_either_order()
 {
    for (order, name) in ORDERS {
        let ran = run(order, Status::Conflict, true);
        let (end, rounds_ahead) = ran
            .cycle
            .unwrap_or_else(|| panic!("{name}: the tally named no end"));
        assert_eq!(end, CycleEnd::Unavailable, "{name}");
        assert!(
            rounds_ahead >= CUT + VIEW,
            "{name}: the first reading stands inside the cut's first view period, ahead of the takeover's window \
             of two: {rounds_ahead} rounds ahead of the preempt"
        );
        assert_eq!(
            ran.standing,
            Some(end),
            "{name}: the end stands at the preempt"
        );
    }
}

/// What the journal of a cut-off owner read while the owner took fills.
#[derive(Debug)]
struct Room {
    /// The fills C published inside the cut while the journal's room admitted one more PUT.
    admitted: u8,
    /// The fills C published inside the cut.
    published: u8,
    /// The end of the store cycle that the tally names behind the fills.
    cycle: Option<CycleEnd>,
    /// The writes of its shard record that C sent from the outage's start on.
    writes: u64,
}

/// C under its duties, cut off from the store as in [`run`], takes local fills of keys outside the seeded cut,
/// one a round, until a fill fails or [`FILLS`] are published. Ahead of each fill it reads the journal's room for
/// one more PUT as a PUT's first PREPARE reads it (`Storage::admits_prepare`): an admission admits, the room's
/// refusal refuses, and any other reading fails the case. Behind each fill it turns once. It asserts that the room
/// admits a PUT ahead of the cut, that it never admits one again behind its first refusal, and that no turn names
/// an exit and neither a turn nor the fill that failed records a withdrawal.
fn fills_inside_the_cut() -> Room {
    let mut world = World::new(OBJECTS, false);
    serve_taken(&mut world, c_host(), |world, c, _| {
        world.designate_fresh();
        let _inline = Inline::set();
        let mut cut = Cut::over(world, c);
        cut.open();
        let admits = |cut: &Cut<'_, '_>| match cut.c.storage.admits_prepare(1, 1) {
            Ok(Ok(())) => true,
            Ok(Err(SuffixShort::Room)) => false,
            other => panic!("the room reads neither an admission nor its refusal: {other:?}"),
        };
        assert!(admits(&cut), "ahead of the cut the journal admits a PUT");
        let key = crate::storage::store::Key::Shard(world.shard);
        let started = cut.faults.borrow().sent(C_ACTOR, &key);
        cut.faults.borrow_mut().outage(Some(C_ACTOR), 0, u64::MAX);
        let (mut admitted, mut published, mut refused) = (0, 0, false);
        for n in 0..FILLS {
            let admitting = admits(&cut);
            assert!(
                !(refused && admitting),
                "behind its first refusal the reading admits no PUT while the cut stands"
            );
            refused |= !admitting;
            if !cut.c.fill(world, OBJECTS + 2 + n) {
                let withdrawal = cut.c.owner.authority_withdrawal();
                assert_eq!(withdrawal, None, "a fill failed with no withdrawal");
                break;
            }
            published += 1;
            admitted += u8::from(admitting);
            let turned = (cut.turn(), cut.c.owner.authority_withdrawal());
            assert_eq!(
                turned,
                (None, None),
                "the duties name no exit and the authority records no withdrawal"
            );
        }
        assert!(refused, "the reading refused a PUT inside {FILLS} fills");
        let cycle = cut.duties.observed().store.as_ref().and_then(CycleEnd::of);
        let writes = cut
            .faults
            .borrow()
            .sent(C_ACTOR, &key)
            .since(started)
            .writes;
        Room {
            admitted,
            published,
            cycle,
            writes,
        }
    })
}

/// A cut-off owner's journal stops admitting PUTs. The shard-record write that the first fills make due, a suffix
/// step by the code's reading, is sent on the read the duties held at the cut, and it ends unknown, so the tally
/// then names an unknown write, the end that outranks an unavailable read. No write of the shard record follows
/// while the views are refused, the log's reserved end stands where the store last moved it, and the journal's
/// room for one more PUT, read as a PUT's first PREPARE reads it, refuses from then on, here ahead of the fill
/// that failed. The serving duties name no exit behind the unknown write and the authority records no withdrawal;
/// a composition whose turn reads the tally, as `host::range_serves` does, ends the tenure on it. So a load of
/// PUTs reaches the device of a cut-off owner only for as long as the journal's room behind the last committed
/// end lasts. Over a store that is whole the course is another, by the code's reading and with no case that runs
/// it: the room refuses a PUT while the log awaits room and admits one again once the room is back, and this case
/// would fail at its assertion that no reading admits a PUT behind the first refusal.
#[test]
fn the_journal_of_a_cut_off_owner_stops_admitting_puts_behind_one_shard_record_write_of_unknown_outcome()
 {
    let room = fills_inside_the_cut();
    assert!(
        room.admitted > 0 && room.admitted < room.published && room.published < FILLS,
        "the room admitted some fills and refused ahead of the fill that failed: {room:?}"
    );
    assert_eq!(
        (room.cycle, room.writes),
        (Some(CycleEnd::Unknown), 1),
        "{room:?}"
    );
}
