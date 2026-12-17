//! The flip rows of the parent module with FLIP-FENCE. C, whose pair the left volume's record enrolls, runs
//! [`flip_fence::fence`] a number of owner turns behind the flip. The displaced tenure's device double ends a
//! medium command with a reservation conflict while the shared table holds no registration of that tenure's pair.

use super::*;
use crate::failover::evidence::Pair;
use crate::failover::flip_fence::{self, LeftFenced, Refused};
use crate::failover::records::Host;
use crate::failover::restart::tests::{Stored, restart_of, sample};
use crate::failover::takeover::tests::{b_host, b_pair, stored_b, volume_now};
use crate::storage::HolderRefusal;
use crate::storage::store::sim::Arm;

/// C's sequence beside one row of the parent module.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Fence {
    /// Serving-clock microseconds from the flip's commit to the owner turn of C's sequence.
    at: Option<u64>,
    outcome: Option<Result<LeftFenced, Refused>>,
    /// The GETs sent at or after that turn that returned the object's bytes.
    hits: u64,
    /// The reservation commands the shared table logged for C's sequence.
    commands: usize,
    /// At the row's end the table shows C as the one holder and holds no registration of the displaced pair.
    holds: bool,
}

/// FLIP-FENCE of the warm volume by the host of `who`, through that host's double on the shared table.
fn fence_as(
    world: (&Shared, &Control, &Media),
    who: (Host, Pair, Stored),
) -> Result<LeftFenced, Refused> {
    fence_over(world, who, false)
}

/// [`fence_as`]; with `gone`, every submit to the host's device fails as a device that left.
fn fence_over(
    (store, registry, media): (&Shared, &Control, &Media),
    (host, pair, local): (Host, Pair, Stored),
    gone: bool,
) -> Result<LeftFenced, Refused> {
    let (disk, control) = host_over(registry, media, pair);
    if gone {
        control.set_gone();
    }
    let arena = arena_with(16, 9);
    let clock = Ticking::default();
    let mut fencer = fencer_of(disk, pair, &arena, &clock);
    let mut client = store_client(store);
    let restart = restart_of(shard(), holder_of(host));
    flip_fence::fence(&restart, &mut client, &local, &mut fencer)
}

/// C's FLIP-FENCE of the warm volume.
fn fence_left(store: &Shared, registry: &Control, media: &Media) -> Result<LeftFenced, Refused> {
    fence_as((store, registry, media), (c_host(), c_pair(), stored_c()))
}

fn registered(registry: &Control, pair: Pair) -> bool {
    let table = registry.borrow();
    table.entries.iter().any(|entry| entry.pair == pair)
}

fn holds(registry: &Control, pair: Pair) -> bool {
    let table = registry.borrow();
    let holders = table.entries.iter().filter(|entry| entry.holder);
    holders.map(|entry| entry.pair).eq([pair])
}

/// [`pump`], which also counts in `behind` each hit of a GET sent at or after `fence`.
fn pump_behind(
    rounds: &Rounds<'_>,
    now: u64,
    point: Option<u64>,
    held: (&RefCell<Pending>, &RefCell<Option<Vec<u8>>>),
    row: &RefCell<Row>,
    (fence, behind): (Option<u64>, &Cell<u64>),
) {
    let sent = held.0.borrow().as_ref().map(|(_, sent, _)| *sent);
    let before = row.borrow().hits;
    pump(rounds, now, point, held, row);
    let after = sent.zip(fence).is_some_and(|(sent, fence)| sent >= fence);
    if after && row.borrow().hits > before {
        behind.set(behind.get() + 1);
    }
}

/// [`displaced_under`] with the device's commands held for the script, and with C's sequence `delay` owner turns
/// behind the flip when `delay` is some. The flip's script ends at `upto`.
fn fenced(
    (delay, upto, fill): (Option<u64>, Upto, Option<u64>),
    phase: u64,
    reads: Reads,
    peers: Peers,
    jump: (u64, u64),
    horizon: u64,
) -> (Row, Fence) {
    fenced_on(
        None,
        (delay, upto, fill),
        phase,
        reads,
        peers,
        jump,
        horizon,
    )
}

/// The stage of [`staged`], or with `period` the stage of [`slow_reports`].
fn stage_of<R>(period: Option<u64>, body: impl for<'w> FnOnce(Stage<'w>) -> R) -> R {
    match period {
        None => staged(body),
        Some(period) => slow_reports(period, body),
    }
}

/// [`fenced`] on the stage that [`stage_of`] selects for `period`.
fn fenced_on(
    period: Option<u64>,
    (delay, upto, fill): (Option<u64>, Upto, Option<u64>),
    phase: u64,
    reads: Reads,
    peers: Peers,
    jump: (u64, u64),
    horizon: u64,
) -> (Row, Fence) {
    let row = RefCell::new(Row::default());
    let fence = RefCell::new(Fence::default());
    stage_of(period, |mut stage| {
        stage.rounds.frozen.set(true);
        let listing = Listing::new(&Events::default());
        let (mut duties, logged) = view_duties(&stage, Some(listing));
        let (store, registry, media) = (
            stage.store.clone(),
            stage.registry.clone(),
            stage.media.clone(),
        );
        let storage = stage.storage;
        let mut filling: Filling<'_> = None;
        let (fail, views) = (Rc::clone(&logged.fail), Rc::clone(&logged.shard_reads));
        let flipped = Cell::new(None::<(u64, u64)>);
        let (fenced_at, behind) = (Cell::new(None::<u64>), Cell::new(0_u64));
        let pending: RefCell<Pending> = RefCell::new(None);
        let expected = RefCell::new(None::<Vec<u8>>);
        let (mut base, mut due, mut turns, mut viewed) = (None, None, 0_u64, 0);
        let last = Cell::new(0);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                if let Some((at, _)) = flipped.get() {
                    if jump.0 > 0 && turn % jump.0 == 0 {
                        rounds.skip.set(rounds.skip.get() + jump.1);
                    }
                    if turn * ROUND_US + rounds.skip.get() >= at + horizon {
                        stop.store(true, Ordering::Release);
                    }
                }
                let now = turn * ROUND_US + rounds.skip.get();
                if !registered(&registry, own()) {
                    for command in rounds.control.held() {
                        if !command.moved && !command.posted {
                            let status = DeviceStatus::Nvme(0x83 << 1);
                            let _ = rounds
                                .control
                                .try_fault(command.token, Fault::Status(status));
                        }
                    }
                }
                rounds.control.tick(64);
                let point = flipped.get().map(|(at, _)| at);
                let held = (&pending, &expected);
                pump_behind(rounds, now, point, held, &row, (fenced_at.get(), &behind));
                send(rounds, now, &pending, stop.load(Ordering::Acquire));
            },
            |owner, now| {
                turns += 1;
                last.set(now);
                if flipped.get().is_none() && duties.open == Open::Opened {
                    let seen = views.borrow().len();
                    let base = *base.get_or_insert(seen);
                    if due.is_none() && seen >= base + 3 {
                        due = Some(turns + phase);
                    }
                    if due == Some(turns) {
                        assert!(expected.borrow().is_some(), "premise: a GET's bytes");
                        assert_eq!(owner.authority_report().state, State::Serving);
                        flip_upto(&store, upto);
                        flipped.set(Some((now, turns)));
                        fail.set(reads == Reads::Unavailable);
                        viewed = seen;
                    }
                }
                if let Some((at, turn)) = flipped.get() {
                    if delay.is_some_and(|delay| turns == turn + delay) {
                        let logged = registry.borrow().log.len();
                        let outcome = fence_left(&store, &registry, &media);
                        let mut fence = fence.borrow_mut();
                        fence.commands = registry.borrow().log.len() - logged;
                        (fence.at, fence.outcome) = (Some(now - at), Some(outcome));
                        fenced_at.set(Some(now));
                    }
                    let read_at = match peers {
                        Peers::Silent => None,
                        Peers::Reading => Some(now),
                        Peers::Failing => Some(at.saturating_sub(1)),
                    };
                    if read_at.is_some() {
                        owner.authority_event(Event::Peer { read_at }, now);
                    }
                }
                let exit = duties.turn(owner, now);
                if let Some((at, _)) = flipped.get() {
                    let mut row = row.borrow_mut();
                    if owner.authority_report().withheld {
                        row.withheld.get_or_insert(now - at);
                    }
                    row.cause = owner.authority_report().withdrawal.or(row.cause);
                    if row.filled.is_none() && fill.is_some_and(|after| now >= at + after) {
                        row.filled = fill_step(owner, storage, &mut filling, 9)
                            .map(|published| (now - at, published.is_ok()));
                    }
                    row.views = views.borrow().len() - viewed;
                    if let Some(exit) = &exit {
                        row.ended = Some((now - at, exit.clone()));
                    }
                }
                exit
            },
        );
        let (at, _) = flipped.get().expect("the flip committed");
        let mut row = row.borrow_mut();
        if row.ended.is_none() && served.exit != Exit::Stopped {
            row.ended = Some((last.get() - at, served.exit));
        }
        let mut fence = fence.borrow_mut();
        fence.hits = behind.get();
        fence.holds = holds(&stage.registry, c_pair()) && !registered(&stage.registry, own());
    });
    (row.into_inner(), fence.into_inner())
}

const FLIPS: [Upto; 2] = [Upto::Flip, Upto::Retired];

#[test]
fn the_held_device_script_leaves_the_flip_rows_as_they_stand() {
    let cases = [
        (Reads::Answered, Peers::Silent, (0, 0), 20 * TEST_VIEW_US),
        (Reads::Unavailable, Peers::Silent, JUMP, 3 * W_US),
        (Reads::Unavailable, Peers::Reading, JUMP, 3 * W_US),
    ];
    for (reads, peers, jump, horizon) in cases {
        for phase in [0, VIEW_ROUNDS / 2] {
            let under = (None, Upto::Retired, None);
            let (row, fence) = fenced(under, phase, reads, peers, jump, horizon);
            println!("ROW fence none {reads:?} {peers:?} phase={phase} {row:?}");
            assert_eq!(row, displaced(phase, reads, peers, jump, horizon));
            assert_eq!(fence, Fence::default());
        }
    }
}

#[test]
fn a_fence_by_the_enrolled_standby_ends_a_displaced_tenure_whose_views_fail() {
    for upto in FLIPS {
        for phase in [0, VIEW_ROUNDS / 2] {
            for peers in [Peers::Silent, Peers::Reading, Peers::Failing] {
                for delay in [0, 10] {
                    let under = (Some(delay), upto, None);
                    let (row, fence) =
                        fenced(under, phase, Reads::Unavailable, peers, JUMP, 3 * W_US);
                    println!(
                        "ROW fence unavailable {peers:?} phase={phase} delay={delay} {upto:?} \
                         {row:?} {fence:?}"
                    );
                    let own_key = own().key;
                    assert!(
                        matches!(fence.outcome, Some(Ok(done)) if done.preempted == own_key),
                        "{fence:?}"
                    );
                    assert_eq!((fence.at, fence.hits), (Some(delay * ROUND_US), 0));
                    assert_eq!((fence.commands, fence.holds), (2, true));
                    assert_eq!(row.cause, Some(Cause::RecordedHolder));
                    assert_eq!((row.misses, row.withheld, &row.ended), (0, None, &None));
                    let last = (delay > 0).then_some((delay + 1) * ROUND_US);
                    assert_eq!((row.hits, row.last_hit), (delay / 5, last));
                }
            }
        }
    }
}

#[test]
fn a_fence_by_the_enrolled_standby_ends_a_displaced_tenure_ahead_of_its_answered_view() {
    let horizon = 20 * TEST_VIEW_US;
    for upto in FLIPS {
        for phase in [0, VIEW_ROUNDS / 3, 2 * VIEW_ROUNDS / 3] {
            let present = displaced(phase, Reads::Answered, Peers::Silent, (0, 0), horizon);
            for delay in [0, 10] {
                let under = (Some(delay), upto, None);
                let (row, fence) = fenced(
                    under,
                    phase,
                    Reads::Answered,
                    Peers::Silent,
                    (0, 0),
                    horizon,
                );
                println!(
                    "ROW fence answered phase={phase} delay={delay} {upto:?} {row:?} {fence:?}"
                );
                if fence.at.is_none() {
                    assert_eq!(row, present, "the tenure's view ended it ahead of C's turn");
                    continue;
                }
                assert!(matches!(fence.outcome, Some(Ok(_))), "{fence:?}");
                assert_eq!((fence.hits, fence.holds), (0, true));
                assert_eq!(row.cause, Some(Cause::RecordedHolder));
                assert_eq!(row.ended, present.ended);
                assert!(row.hits <= present.hits.min(delay / 5), "{row:?}");
            }
        }
    }
}

#[test]
fn a_fill_begun_in_the_turn_of_the_fence_stays_unpublished() {
    let horizon = 20 * TEST_VIEW_US;
    let present = displaced_under(Some(0), 0, Reads::Answered, Peers::Silent, (0, 0), horizon);
    assert_eq!(present.filled, Some((ROUND_US, true)));
    for reads in [Reads::Answered, Reads::Unavailable] {
        let under = (Some(0), Upto::Retired, Some(0));
        let (row, fence) = fenced(under, 0, reads, Peers::Silent, (0, 0), horizon);
        println!("ROW fence fill {reads:?} {row:?} {fence:?}");
        assert!(matches!(fence.outcome, Some(Ok(_))), "{fence:?}");
        assert_eq!((row.filled, row.hits), (None, 0));
    }
}

#[test]
fn a_status_ends_a_fenced_tenure_between_its_reports() {
    for period in [5_000, 20_000] {
        let on = |delay| {
            fenced_on(
                Some(period),
                (delay, Upto::Flip, None),
                0,
                Reads::Unavailable,
                Peers::Silent,
                (0, 0),
                4 * period,
            )
        };
        let (present, _) = on(None);
        println!("ROW fence slow none period={period} {present:?}");
        assert!(present.hits > 0 && present.ended.is_none(), "{present:?}");
        for delay in [0, 10] {
            let (row, fence) = on(Some(delay));
            println!("ROW fence slow delay={delay} period={period} {row:?} {fence:?}");
            assert!(matches!(fence.outcome, Some(Ok(_))), "{fence:?}");
            assert_eq!((fence.hits, fence.holds), (0, true));
            assert!(row.hits < present.hits, "{row:?}");
        }
    }
}

/// The warm volume's store and media, beside a table on which A holds and C is registered.
fn bare() -> (Shared, Control, Media) {
    let (store, media) = warm_volume();
    (store, own_holds(), media)
}

fn table(registry: &Control) -> (Vec<(Pair, bool)>, usize) {
    let table = registry.borrow();
    let entries = table.entries.iter().map(|entry| (entry.pair, entry.holder));
    (entries.collect(), table.log.len())
}

#[test]
fn the_fence_refuses_a_volume_the_shard_record_names_active() {
    for upto in [None, Some(Upto::Spare)] {
        let (store, registry, media) = bare();
        if let Some(upto) = upto {
            flip_upto(&store, upto);
        }
        let before = table(&registry);
        assert_eq!(fence_left(&store, &registry, &media), Err(Refused::Held));
        assert_eq!(table(&registry), before);
        assert_eq!(before.1, 0);
    }
}

#[test]
fn the_fence_moves_the_left_volumes_reservation_once_and_writes_no_record() {
    for upto in FLIPS {
        let (store, registry, media) = bare();
        flip_upto(&store, upto);
        let records = (shard_now(&store), volume_now(&store));
        let done = fence_left(&store, &registry, &media).expect("C's fence");
        assert_eq!((done.preempted, done.registered), (own().key, false));
        assert!(holds(&registry, c_pair()) && !registered(&registry, own()));
        assert_eq!((shard_now(&store), volume_now(&store)), records);
        let fenced = table(&registry);
        let again = fence_left(&store, &registry, &media);
        println!("ROW fence again {upto:?} {again:?}");
        assert_eq!(again, Err(Refused::Holder(HolderRefusal::Own)));
        assert_eq!(table(&registry).0, fenced.0);
    }
}

#[test]
fn the_fence_registers_a_pair_its_report_omits() {
    let (store, registry, media) = bare();
    flip_upto(&store, Upto::Flip);
    let c = c_pair();
    registry
        .borrow_mut()
        .entries
        .retain(|entry| entry.pair != c);
    let done = fence_left(&store, &registry, &media).expect("C's fence");
    assert!(done.registered && holds(&registry, c) && !registered(&registry, own()));
}

#[test]
fn the_fence_refuses_ahead_of_its_preempt() {
    let a = || (host(), own(), sample());
    let b = || (b_host(), b_pair(), stored_b());
    let c = || (c_host(), c_pair(), stored_c());

    // Nobody holds the left volume.
    let (store, registry, media) = bare();
    flip_upto(&store, Upto::Flip);
    for entry in &mut registry.borrow_mut().entries {
        entry.holder = false;
    }
    let unheld = fence_as((&store, &registry, &media), c());
    println!("ROW fence refusal unheld {unheld:?}");
    assert!(matches!(unheld, Err(Refused::Holder(_))), "{unheld:?}");
    assert!(registered(&registry, own()));

    // A record read fails.
    let (store, registry, media) = bare();
    flip_upto(&store, Upto::Flip);
    store.schedule(Arm::Unavailable);
    let unread = fence_as((&store, &registry, &media), c());
    println!("ROW fence refusal unread {unread:?}");
    assert!(matches!(unread, Err(Refused::Records(_))), "{unread:?}");
    assert_eq!(table(&registry).1, 0);

    // The displaced owner's own host runs the sequence.
    let (store, registry, media) = bare();
    flip_upto(&store, Upto::Flip);
    let before = table(&registry);
    let own_host = fence_as((&store, &registry, &media), a());
    println!("ROW fence refusal own-host {own_host:?}");
    assert_eq!(own_host, Err(Refused::Holder(HolderRefusal::Own)));
    assert_eq!(table(&registry).0, before.0);

    // The device of the left volume accepts no command from C.
    let (store, registry, media) = bare();
    flip_upto(&store, Upto::Flip);
    let before = table(&registry);
    let lost = fence_over((&store, &registry, &media), c(), true);
    println!("ROW fence refusal device-gone {lost:?}");
    assert!(lost.is_err(), "{lost:?}");
    assert_eq!(table(&registry).0, before.0);

    // A host whose pair the left volume's record leaves unenrolled runs the sequence.
    let (store, registry, media) = bare();
    flip_upto(&store, Upto::Flip);
    let unenrolled = fence_as((&store, &registry, &media), b());
    println!("ROW fence refusal unenrolled {unenrolled:?}");
    assert!(
        matches!(unenrolled, Err(Refused::Local(_))),
        "{unenrolled:?}"
    );
    assert_eq!(table(&registry).1, 0);
}

#[test]
fn the_displaced_hosts_restart_sends_no_reservation_command_behind_the_fence() {
    for upto in FLIPS {
        for answered in [true, false] {
            let (store, registry, media) = bare();
            flip_upto(&store, upto);
            fence_left(&store, &registry, &media).expect("C's fence");
            let fenced = table(&registry);
            if !answered {
                store.schedule(Arm::Unavailable);
            }
            let (disk, _control) = host_over(&registry, &media, own());
            let arena = arena_with(16, 9);
            let clock = Ticking::default();
            let mut fencer = fencer_of(disk, own(), &arena, &clock);
            let restart = restart_of(shard(), holder_of(host()));
            let run = restart.run(&mut store_client(&store), &sample(), &mut fencer);
            let Err(refused) = run else {
                panic!("the restart refuses");
            };
            println!(
                "ROW restart behind the fence {upto:?} answered={answered} {:?}",
                refused.check
            );
            assert_eq!(table(&registry), fenced);
            assert!(holds(&registry, c_pair()) && !registered(&registry, own()));
        }
    }
}
