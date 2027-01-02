//! WINDOW-WAIT histories (`storage::volume::fence`): a former owner that stays attached behind its successor's
//! preempt, and what each of the two answers.
//!
//! C serves one volume with D. C runs no duties, so it reads no record of the store and never sees the end of its
//! own attach entry, which the takeover's fence laid ahead of D's takeover; the twin at the file's end gives it
//! duties. Until the preempt its Reports show
//! its own holding, and from the preempt on its device answers no Report of it, so its window stands on the last
//! Report it judged and ends by itself ([`silenced`]). Both owners state one window, [`WINDOW_US`].
//!
//! D is the successor: by its takeover, or by a takeover whose write committed with an unknown reply and the
//! restart that follows, which preempts C through its lineage arm. Each tenure of this world counts its own true
//! time from its start, and a sequence takes none of it, so D's start stands for the completion of its preempt.
//! A history gives C's cell the time that D's tenure took before it asks C anything.
//!
//! These worlds state a window, so each of their tenures plays the wait, C's own start included. The control,
//! and the row of the invalidation's history that shows the time before the rule, plant a successor that
//! opens at once (`World::opens_at_once`).
//!
//! The agreed properties:
//!
//! - A key whose fill the successor acknowledged is answered `Missing` by nobody: the successor opens its reads
//!   only once [`WAIT_US`] have passed on its clock, and the former owner's window, which stands on a Report
//!   submitted ahead of the preempt, has ended by then. The former owner then sends no frame for a get, a refusal
//!   included, since each reply asks the serving gate (`net/owner.rs`, `send_replies`), and its client's get
//!   ends at its own deadline. Its fill is refused ahead of any device write (`Operation::Fill`).
//! - The control: a successor that opens at once is contradicted. The former owner, inside its window, answers
//!   `Missing` for the key the successor filled. The world's clients share one route table, which the successor's
//!   READY raises; a second client process holds a table of its own that still names the former owner, and the
//!   plant `NO_ROUTE_CHECK` stands in for it.
//! - An INVALIDATE that the successor acknowledged is contradicted by no answer of the former owner with or
//!   without the wait: its get of the object needs a device read, which ends in the conflict and withdraws it.
//! - Inside its wait the successor has loaded and is `Recovering`: it sends no frame, opens no session, holds an
//!   INVALIDATE of a key it does not hold with no page write, and acknowledges it by the page's commit behind the
//!   close. A removal of a resident entry is refused while its log is closed, as in every tenure whose log is
//!   closed, and a drop of the displaced owner's pair inside the wait moves no close.
//! - A restart behind the host's own takeover states the displaced host until a serving owner dropped that
//!   host's pair.
//! - The harness leaves the wait out by the clock of the run: under a clock that stands the successor states no
//!   displaced host and serves at its load's end, and the same history under a clock that moves plays the wait.
//!
//! - The twin: a former owner that reads the store views the end of its own attach entry, which the takeover's
//!   fence laid, and withdraws ahead of the preempt (`host::duties`, the view's `Contradiction::Ended`), so it
//!   answers nothing whatever its successor acknowledges.
//!
//! What the histories do not play: two clocks that drift apart. The gate's cases hold the margin by the count.

use crate::failover::serving::State;
use crate::failover::takeover::{Check, Next};
use crate::net::client::NO_ROUTE_CHECK;
use crate::storage::gate_fixture::{bounds_with, limits};
use crate::storage::store::StoreError;
use crate::storage::store::sim::Arm;
use crate::storage::store_tests::client as store_client;
use crate::storage::warm_sim::{object_key, storage};
use crate::storage::{AuthorityRefusal, MetadataOutcome, Operation, write_guard};

use super::{
    Decider, Fetched, GetRecord, Grounds, Inline, Pools, ROUND_US, Restarted, Serving,
    SessionState, Source, Status, TAU, Unarmed, World, activate, c_host, closed, d_host,
    fence_ahead, first, hold, honest, open, publish, serve, serve_taken, takeover_of,
};

/// The serving window of both owners, in microseconds: 500 rounds.
const WINDOW_US: u64 = 50_000;
/// The least time that window does not reach, worked by hand: 50,000 times 1,226,000 over 774,000 is 79,198.96.
const WAIT_US: u64 = 79_199;
/// The deadline of a get by the former owner's client: longer than the wait, so no get ends ahead of an answer
/// that the former owner could still give.
const GET_WAIT_US: u64 = 100_000;
/// The object no tenure held before the successor's fill.
const FILLED: u8 = 9;

fn world() -> World {
    let mut world = World::new(4, false);
    world.strategy = honest(0);
    world.bounds = bounds_with(limits(), WINDOW_US, TAU);
    world
}

/// What the owner sent so far: its ERROR frames with `Missing` and with `OwnerUnavailable`, and every datagram.
fn sent(owner: &Serving<'_>) -> (u64, u64, u64) {
    let report = owner.owner.serve_report();
    (
        report.errors_of(Status::Missing),
        report.errors_of(Status::OwnerUnavailable),
        owner.owner.report().sent,
    )
}

/// From here on C's device answers no Report of C: its window stands on the last Report it judged.
fn silenced(c: &mut Serving<'_>) {
    c.idle_device();
    c.registry.borrow_mut().budget = Some(0);
}

/// D's takeover of the volume C serves.
fn taken_over(world: &mut World, c: &Serving<'_>) -> Restarted {
    let (taken, log) = world.takeover(d_host());
    assert!(taken.is_ok() && c.deposed(), "{log:?}");
    taken.expect("D's takeover")
}

/// D's tenure to the acknowledgement of `act`, and the true time it took from D's start.
fn acknowledged(
    world: &mut World,
    taken: Restarted,
    act: impl FnOnce(&mut World, &mut Serving<'_>) -> bool,
) -> u64 {
    serve(world, taken, Source::Named, |world, d, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open);
        assert!(d.open_suffix(&world.records), "D's suffix opens");
        assert!(act(world, d), "D acknowledged");
        d.time()
    })
}

/// What a get of object `n` by a client whose route still names C meets at C, once C's cell took `d_us`: the
/// frames C sent for it, how the client's get ended, and the bytes it surfaced.
fn asked(
    world: &mut World,
    c: &mut Serving<'_>,
    (n, d_us): (u8, u64),
) -> ((u64, u64, u64), (Fetched, Decider), Vec<u8>) {
    // True time is one: C's cell takes what D's tenure took.
    c.pause(d_us / ROUND_US);
    let before = sent(c);
    NO_ROUTE_CHECK.with(|plant| plant.set(true));
    let get = c.send_within(object_key(n), GET_WAIT_US);
    let mut get = GetRecord::new(get, (n, &[first(n)]), c);
    let ended = c.finish(world, &mut get);
    NO_ROUTE_CHECK.with(|plant| plant.set(false));
    let after = sent(c);
    let frames = (after.0 - before.0, after.1 - before.1, after.2 - before.2);
    (frames, (ended.outcome, ended.decided_by), get.bytes.clone())
}

/// The finding and its cure, on the takeover's road. D waits, so its fill is acknowledged [`WAIT_US`] or more
/// behind its start; C's window, at most [`WINDOW_US`] behind the preempt, has ended; C sends no frame for the
/// get, which ends at its client's deadline; and C's fill is refused with no write at its device.
#[test]
fn a_former_owner_answers_nobody_once_its_waiting_successor_has_answered() {
    let mut world = world();
    serve_taken(&mut world, c_host(), |world, c, outcome| {
        assert_eq!(outcome, MetadataOutcome::Open);
        assert_eq!(c.read_all(world).len(), 4, "C serves");
        world.designate_fresh();
        silenced(c);
        let taken = taken_over(world, c);
        assert!(
            taken.displaced(),
            "a takeover's preempt names another host's key"
        );
        let d_us = acknowledged(world, taken, |world, d| d.fill(world, FILLED));
        assert!(d_us >= WAIT_US, "D answered {d_us} us behind its preempt");
        let (frames, ended, bytes) = asked(world, c, (FILLED, d_us));
        assert_eq!(frames, (0, 0, 0), "C sent no frame, a refusal included");
        assert_eq!(ended, (Fetched::Failed(Status::TimedOut), Decider::Wait));
        assert!(bytes.is_empty());
        let report = c.owner.authority_report();
        assert_eq!(
            (report.state, report.refusal),
            (State::Serving, Some(AuthorityRefusal::ReportTimeout)),
            "C's window ended by itself, and its process lives on"
        );
        let writes = c.control.accepted(Operation::Write);
        assert!(!c.fill(world, 10), "C's fill publishes nothing");
        assert_eq!(
            c.control.accepted(Operation::Write),
            writes,
            "and reaches no write"
        );
    });
}

/// The control of the history above: with no wait D acknowledges its fill inside C's window, and C answers the
/// get of that key `Missing`.
#[test]
fn control_a_successor_that_opens_at_once_is_contradicted_by_its_former_owner() {
    let mut world = world();
    serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), 4, "C serves");
        world.designate_fresh();
        silenced(c);
        let taken = taken_over(world, c);
        world.opens_at_once = true;
        let d_us = acknowledged(world, taken, |world, d| d.fill(world, FILLED));
        assert!(d_us < WINDOW_US, "premise: D answered inside C's window");
        let (frames, ended, _) = asked(world, c, (FILLED, d_us));
        assert_eq!(frames, (1, 0, 1), "C answered `Missing`");
        assert_eq!(ended, (Fetched::Missing, Decider::Owner));
    });
}

/// An INVALIDATE that D acknowledged is contradicted by no answer of C, with the wait and without it. Without it
/// C's get of the object reaches its device inside its window, ends in the conflict and withdraws C; with it
/// C's window has ended and the get is refused ahead of the device. Neither surfaces a byte or sends a frame.
#[test]
fn a_former_owner_surfaces_no_byte_of_an_object_that_its_successor_invalidated() {
    for waits in [false, true] {
        let mut world = world();
        serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4, "C serves");
            world.designate_fresh();
            silenced(c);
            let taken = taken_over(world, c);
            world.opens_at_once = !waits;
            let d_us = acknowledged(world, taken, |world, d| {
                hold(d, 1).expect("D holds the INVALIDATE");
                publish(world, d, 1, &mut store_client(&world.records))
            });
            let (frames, ended, bytes) = asked(world, c, (1, d_us));
            assert_eq!(frames, (0, 0, 0), "waits {waits}");
            assert_eq!(ended.1, Decider::Wait, "waits {waits}");
            assert!(bytes.is_empty(), "waits {waits}");
            let report = c.owner.authority_report();
            let met = match waits {
                false => (State::Withdrawn, Some(AuthorityRefusal::Conflict)),
                true => (State::Serving, Some(AuthorityRefusal::ReportTimeout)),
            };
            assert_eq!((report.state, report.refusal), met, "waits {waits}");
        });
    }
}

/// The second road: D's takeover write commits with an unknown reply and issues no device command, so C goes on
/// serving; D's restart then preempts C through its lineage arm, over the holder that the takeover's fence marked.
/// The restart's tenure waits as a takeover's does, and C answers nobody behind D's first answer.
#[test]
fn a_restart_that_preempts_another_hosts_marked_holder_waits_as_a_takeover_does() {
    let mut world = world();
    serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), 4, "C serves");
        world.designate_fresh();
        // C stays attached behind its mark: its device goes on answering until the preempt.
        c.detaches = false;
        let (mut card, local) = world.host(d_host());
        fence_ahead(&world.records, world.shard, d_host());
        let path = takeover_of(&world.records, d_host());
        for arm in [Arm::Pass, Arm::Pass, Arm::Timeout { commit: true }] {
            world.records.schedule(arm);
        }
        let refused = path
            .run(&mut store_client(&world.records), &local, &mut card)
            .unwrap_err();
        assert_eq!(refused.check, Check::TakeOver(StoreError::Unknown));
        assert!(
            card.log.is_empty() && !c.deposed(),
            "no device command: C holds"
        );
        assert_eq!(c.read_all(world).len(), 4, "C serves on behind D's write");
        let Next::Restart(restart) = path.next(&refused) else {
            panic!("an unknown outcome continues by the restart alone");
        };
        silenced(c);
        let (mut restarting, _) = world.host(d_host());
        let restarted = restart
            .run(&mut store_client(&world.records), &local, &mut restarting)
            .expect("D's restart");
        assert!(
            restarted.lineage() && c.deposed(),
            "D's lineage arm preempted C"
        );
        assert!(
            restarted.displaced(),
            "the holder's pair pins the entry behind the mark"
        );
        world.fence(&restarted);
        let d_us = acknowledged(world, restarted, |world, d| d.fill(world, FILLED));
        assert!(d_us >= WAIT_US, "D answered {d_us} us behind its preempt");
        let (frames, ended, _) = asked(world, c, (FILLED, d_us));
        assert_eq!(frames, (0, 0, 0), "C sent no frame");
        assert_eq!(ended, (Fetched::Failed(Status::TimedOut), Decider::Wait));
    });
}

/// D from its attach to the end of its bootstrap, with no client session asked yet: what `serve_rounds` does ahead
/// of its session. `body` runs inside D's wait.
fn loaded<R>(
    world: &mut World,
    taken: Restarted,
    body: impl for<'w> FnOnce(&mut World, &mut Serving<'w>) -> R,
) -> R {
    let grounds = Grounds::over(storage(1));
    let pools = Pools::new(&grounds);
    let mut d = open(world, (&grounds, &pools), taken, Source::Named, 0);
    let outer = Unarmed::set();
    let inline = Inline::set();
    for _ in 0..2_000 {
        if !d.owner.readiness().initializing() {
            break;
        }
        d.step();
    }
    drop(inline);
    write_guard::arm(true);
    assert_eq!(
        activate(world, &mut d, Source::Named),
        MetadataOutcome::Open
    );
    let result = body(world, &mut d);
    closed(world, &d);
    drop(outer);
    world.guarded.merge(write_guard::take());
    result
}

/// Inside its wait D has loaded and answers nobody: it is `Recovering` on every round whose time lies below the
/// close, sends no frame, opens no session for its client, and holds an INVALIDATE with no acknowledgement. The
/// round whose time has reached the close opens its reads; behind it the session opens, the held INVALIDATE is
/// acknowledged by its page's commit, and a get is answered.
#[test]
fn a_waiting_successor_loads_holds_an_invalidate_and_opens_at_the_round_that_reaches_its_close() {
    let mut world = world();
    serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), 4, "C serves");
        world.designate_fresh();
        silenced(c);
        let taken = taken_over(world, c);
        loaded(world, taken, |world, d| {
            let state = |d: &Serving<'_>| d.owner.authority_report().state;
            assert_eq!(state(d), State::Recovering, "loaded, and inside the wait");
            assert!(
                d.time() < WAIT_US,
                "premise: the load ended inside the wait"
            );
            let now = d.step();
            d.client.session(now);
            assert_eq!(
                hold(d, 1),
                Err("History".to_owned()),
                "a removal of a resident entry is refused while the log is closed, as in every such tenure"
            );
            assert_eq!(
                hold(d, FILLED),
                Ok(false),
                "an INVALIDATE of a key D does not hold"
            );
            let mut client = store_client(&world.records);
            assert!(
                !publish(world, d, FILLED, &mut client),
                "no acknowledgement inside the wait"
            );
            assert_eq!(d.owner.held_invalidations(), 1, "the INVALIDATE stays held");
            // A drop of the displaced owner's pair inside the wait moves no close: the gate recorded it once.
            crate::failover::takeover::tests::rewrite_volume(&world.records, |volume| {
                volume.pairs.retain(|held| held.host == d_host());
            });
            loop {
                let at = d.step();
                if at >= WAIT_US {
                    assert_eq!(
                        state(d),
                        State::Serving,
                        "the round at {at} reached the close"
                    );
                    break;
                }
                assert_eq!(
                    state(d),
                    State::Recovering,
                    "the round at {at} lies below the close"
                );
                assert_eq!(d.owner.report().sent, 0, "no frame inside the wait");
                assert_ne!(
                    d.client.state(),
                    SessionState::Active,
                    "no session inside the wait"
                );
            }
            assert!(
                publish(world, d, FILLED, &mut client),
                "acknowledged behind the close"
            );
            for _ in 0..2_000 {
                if d.client.state() == SessionState::Active {
                    break;
                }
                d.step();
            }
            assert!(
                d.read(world, 2, &[first(2)]),
                "a get is answered behind the close"
            );
        });
    });
}

/// The twin of the finding: the same history with a store that C can read. C's serving duties view the records,
/// read the end of C's own attach entry, which the takeover's fence laid, and withdraw C ahead of D's preempt.
/// C's window is gone with that withdrawal, so whatever D acknowledges, C answers nothing.
#[test]
fn a_former_owner_that_reads_the_store_withdraws_on_its_marked_entry_ahead_of_the_preempt() {
    use crate::host::duties::Periods;
    use crate::host::duties::capture_tests::policy_bounded;
    use crate::storage::store::Client as StoreClient;
    use crate::storage::store::sim::MemLog;
    /// The rounds between two views of C's duties: a quarter of C's window.
    const VIEW: u64 = 125;
    let mut world = world();
    serve_taken(&mut world, c_host(), |world, c, _| {
        assert_eq!(c.read_all(world).len(), 4, "C serves");
        let client = StoreClient::open(world.records.clone(), MemLog::default());
        let view_us = VIEW * ROUND_US;
        let periods = Periods::new(&world.bounds, view_us, view_us, (1, ROUND_US));
        let mut duties = super::capturing_duties(
            c,
            c_host(),
            client.expect("the duties' store client"),
            (
                periods.expect("periods the world's bounds admit"),
                policy_bounded(u64::MAX, 1 << 12),
            ),
        );
        duties.period_only = true;
        world.designate_fresh();
        assert!(
            fence_ahead(&world.records, world.shard, d_host()),
            "the takeover's fence marks C's entry"
        );
        let state = |c: &Serving<'_>| c.owner.authority_report().state;
        for _ in 0..2 * VIEW {
            if state(c) == State::Withdrawn {
                break;
            }
            let now = c.step();
            let _ = duties.turn(&mut c.owner, now);
        }
        assert!(
            state(c) == State::Withdrawn && !c.deposed(),
            "C withdrew on the end of its own entry, ahead of the preempt"
        );
        c.note_withdrawal();
        let taken = taken_over(world, c);
        let d_us = acknowledged(world, taken, |world, d| d.fill(world, FILLED));
        let (frames, ended, bytes) = asked(world, c, (FILLED, d_us));
        assert_eq!(frames, (0, 0, 0), "C sent no frame");
        assert_eq!(ended.1, Decider::Wait);
        assert!(bytes.is_empty());
    });
}

/// A restart behind the host's own earlier process. C took the volume over, so the volume record keeps the
/// displaced owner's pair behind its ended, marked entry: a restart of C that finds it waits anew from its own
/// preempt, since nothing shows that C's earlier process served behind its wait. Once a serving owner has dropped
/// that pair, which needs an owner whose read gate admits (`Volume::owner_reclaim`), the restart waits for nothing.
#[test]
fn a_restart_behind_its_own_takeover_waits_until_a_serving_owner_dropped_the_displaced_pair() {
    use crate::failover::takeover::tests::{holder_of, rewrite_volume};
    let world = world();
    let (taken, log) = world.takeover(c_host());
    assert!(taken.expect("C's takeover").displaced(), "{log:?}");
    let restart = |world: &World| {
        let (mut card, local) = world.host(c_host());
        let restart = super::restart_tests::restart_of(world.shard, holder_of(c_host()));
        let restarted = restart
            .run(&mut store_client(&world.records), &local, &mut card)
            .expect("C's restart");
        assert!(!restarted.lineage(), "C's own pair holds: the self preempt");
        restarted.displaced()
    };
    assert!(
        restart(&world),
        "the displaced owner's pair pins its ended entry"
    );
    rewrite_volume(&world.records, |volume| {
        volume.pairs.retain(|held| held.host == c_host());
    });
    assert!(
        !restart(&world),
        "no pair of another host behind an ended attach"
    );
}

/// The harness leaves the wait out by the clock of the run and not by the history (`open`). The same history, a
/// takeover behind a former owner that stays attached, runs twice: under a clock that stands, where no reading
/// reaches a close, D states no displaced host and is `Serving` at its load's end with no close recorded; under a
/// clock that moves D is `Recovering` there and its close lies ahead of it.
#[test]
fn a_run_whose_clock_stands_leaves_the_wait_out_and_the_same_history_under_a_moving_clock_plays_it()
{
    use crate::storage::gate_fixture::Strategy;
    for (strategy, plays) in [(Strategy::Frozen, false), (honest(0), true)] {
        let mut world = world();
        world.strategy = strategy;
        serve_taken(&mut world, c_host(), |world, c, _| {
            assert_eq!(c.read_all(world).len(), 4, "C serves under {strategy:?}");
            world.designate_fresh();
            silenced(c);
            let taken = taken_over(world, c);
            assert!(
                taken.displaced(),
                "the sequence is the same under each clock"
            );
            loaded(world, taken, |_, d| {
                let state = d.owner.authority_report().state;
                let left = d.owner.window_wait_left();
                match plays {
                    true => {
                        assert_eq!(state, State::Recovering, "under {strategy:?}");
                        assert!(left.is_some_and(|left| left <= WAIT_US), "{left:?}");
                    }
                    false => {
                        assert_eq!((state, left), (State::Serving, None), "under {strategy:?}")
                    }
                }
            });
        });
    }
}
