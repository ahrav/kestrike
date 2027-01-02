//! The park of a restart turned down over a volume record that it read again under another layout than its
//! step 1 admitted (LAYOUT-ADMITTED in `failover::restart`), read where its host's agent and an operator read
//! it. Each case drives the restart and its park through [`incarnate`] over the warm volume. A writer outside the
//! product replaces the volume record in the restart's connect, which stands behind step 1 and ahead of Report
//! #1, and this host's agent turns in each call of the park over the status the link's cell holds.

use super::early_end::early;
use super::*;
use crate::failover::report::VolumeEntry;

/// The alarm row that reads such a park's entry.
const ROW: &str = "restart-relaid";

/// Replaces the volume record of `store` with one whose layout counts `slots` checkpoint slots more, by a raw
/// write at the record's version, as no writer of the product does: a volume record keeps its layout.
fn relay(store: &Shared, slots: i64) {
    rewrite_volume(store, |volume| {
        let moved = i64::from(volume.layout.slots) + slots;
        volume.layout.slots = u32::try_from(moved).expect("a slot count");
    });
}

/// The entry of a restart's request to retire over a volume record read again under another layout, written out
/// on the report cases' own fixture: the role `owner`, the phase `parked`, the label `retire` and the recovery
/// part of the refusal, kind `restart`, outcome `refused`, the check `records`, the next step `flip`, the store
/// class `successor`, one attempt, and the 100 microseconds from the turn clock's first reading, which dates the
/// start, to its second, which dates the status. It names no tenure and no serving state and holds no flip flag.
fn relaid_entry() -> VolumeEntry {
    let refused = Part {
        kind: Some(RecoveryKind::Restart),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(RecoveryCheck::Records),
        next: Some(RecoveryNext::Flip),
        store: Some(StoreClass::Successor),
        attempts: Some(1),
        age_us: Some(100),
    };
    let entry = VolumeEntry {
        recovery: refused,
        ..early(Phase::Parked, Label::Retire)
    };
    assert!(
        entry.tenure.is_none() && entry.serving.is_none() && !entry.flip,
        "premise: the entry written out names no tenure, no serving state and no flip"
    );
    entry
}

/// The parked status of that request for the run `run`: the phase `Parked`, the label `retire`, no tenure,
/// `target` and the entry of [`relaid_entry`].
fn relaid_request(target: Target, run: Run) -> Status {
    let entry = relaid_entry();
    Status {
        target: Some(target),
        entry: Some(entry),
        ended: Some(Label::Retire),
        ..Status::idle(inputs().shard(), entry.volume, run, Phase::Parked)
    }
}

/// A restart that a volume record read again under another layout turns down asks to retire the volume and parks
/// on a status that carries the entry of that request. Step 1 admits the warm volume's layout; the volume record
/// is replaced in the connect with one of a slot more, and the reread behind Report #1 turns the restart down
/// ahead of its bump, so the request names the `(g, owner, E)` that step 1 read. The host's agent turns once in
/// each call of `park`, a status period apart, for eight periods, which pass its staleness bound: each turn takes
/// the parked status, written out here by hand, and each report seals its one entry. Over the eight reports the
/// row `restart-relaid` pages once, at the first, and no other row fires: `hold-store` reads the next step
/// `hold`, and `retirement-parked-fresh` the kind `fresh`. The request goes by the park and by no handover: the
/// caller's intake, which counts its calls and refuses, is never called, and the end holds no unreceived request.
///
/// The case fails on a driver that hands this request to the intake, where the first turn takes the `Starting`
/// status and no report seals an entry, and on a catalog with no row for the entry, where nothing fires.
#[test]
fn a_restart_turned_down_over_another_layout_parks_on_the_entry_of_its_request_and_pages_once() {
    let world = World::warm(false);
    let link: &'static Link = Box::leak(Box::default());
    let holder = *inputs().holder();
    let read = Target::of(&shard_now(&world.store));
    let (mut turn, turns) = unheld_park::watched(holder.host, &world.store, link);
    let (intake, calls) = counting_intake();
    let writer = world.store.clone();
    let drive = Drive {
        connecting: Box::new(move || relay(&writer, 1)),
        intake,
        park: &mut turn,
        park_calls: 4,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(
        Target::of(&shard_now(&world.store)),
        read,
        "premise: the restart sent no bump"
    );
    assert_eq!(ending.exit, Exit::Retire(read));
    assert_eq!(ending.left, Some(Exit::Stopped));
    let parked = relaid_request(read, run(2));
    let turns_read = turns.borrow();
    assert_eq!(turns_read.len(), 8);
    const { assert!(8 * STATUS_US > STALE_US + STATUS_US) };
    for (at, turn) in turns_read.iter().enumerate() {
        assert_eq!(
            turn.took,
            [parked],
            "turn {at}: the park offers the status of the request"
        );
    }
    drop(turns_read);
    for (at, entries) in unheld_park::sealed(&turns).iter().enumerate() {
        assert_eq!(entries, &[relaid_entry()], "report {at}");
    }
    assert_eq!(
        unheld_park::firings(&turns),
        [(ROW.to_owned(), "page", 1)],
        "the one page, at the first report"
    );
    assert_eq!(
        (calls.get(), ending.unreceived.as_deref()),
        (0, None),
        "the request goes by the park and to no intake"
    );
    assert!(ending.unpublished.is_none());
}

/// The entry stays in the reports until somebody acts, and a next start that is turned down the same way says so
/// again. Two starts of the host's owner run in a row over one agent, each turned down over a volume record that
/// a writer outside the product replaced in that start's connect: the first over a layout of a slot more than
/// its step 1 admitted, and the second, whose step 1 admits that replaced layout as its first read, over the
/// first layout put back. The first start's park offers its status in each of its eight periods, and each
/// report of those periods seals the entry. The agent takes the second start's `Starting` status in that
/// start's connect, so the report of that turn holds that status's entry, of the phase `starting` with no role
/// and no recovery part, on which the row's filters match nothing; the second park then offers the
/// status of its own run, and each of its eight reports seals the entry again. The row pages at the first
/// report of each park, turns 1 and 10, and at no other. Neither start hands its request to the intake.
#[test]
fn two_starts_in_a_row_each_page_at_the_first_report_of_their_park() {
    let world = World::warm(false);
    let link: &'static Link = Box::leak(Box::default());
    let holder = *inputs().holder();
    let read = Target::of(&shard_now(&world.store));
    let (turn, turns) = unheld_park::watched(holder.host, &world.store, link);
    let turn = Rc::new(RefCell::new(turn));
    let (intake, calls) = counting_intake();
    let writer = world.store.clone();
    let mut park = {
        let turn = Rc::clone(&turn);
        move || (turn.borrow_mut())()
    };
    let first = Drive {
        connecting: Box::new(move || relay(&writer, 1)),
        intake,
        park: &mut park,
        park_calls: 4,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, first);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Retire(read), "the first start");
    assert_eq!(turns.borrow().len(), 8, "the first park's periods");

    let (intake, again) = counting_intake();
    let (writer, agent) = (world.store.clone(), Rc::clone(&turn));
    let second = Drive {
        connecting: Box::new(move || {
            relay(&writer, -1);
            (agent.borrow_mut())();
        }),
        intake,
        park: &mut park,
        park_calls: 4,
        run: run(3),
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, second);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Retire(read), "the second start");
    assert_eq!(ending.left, Some(Exit::Stopped), "the second start");
    assert_eq!(
        (calls.get(), again.get(), ending.unreceived.as_deref()),
        (0, 0, None),
        "neither request goes to an intake"
    );

    let starting = Status::idle(inputs().shard(), holder.volume, run(3), Phase::Starting);
    let turns_read = turns.borrow();
    assert_eq!(turns_read.len(), 17);
    for (at, turn) in turns_read.iter().enumerate() {
        let took = match at {
            0..8 => relaid_request(read, run(2)),
            8 => starting,
            _ => relaid_request(read, run(3)),
        };
        assert_eq!(turn.took, [took], "turn {at}");
    }
    drop(turns_read);
    for (at, entries) in unheld_park::sealed(&turns).iter().enumerate() {
        if at == 8 {
            let read: Vec<_> = (entries.iter())
                .map(|entry| (entry.phase, entry.role, entry.recovery))
                .collect();
            let starts = (Some(Phase::Starting), None, Part::UNAVAILABLE);
            assert_eq!(read, [starts], "report {at}: the second start's own entry");
        } else {
            assert_eq!(entries, &[relaid_entry()], "report {at}");
        }
    }
    assert_eq!(
        unheld_park::firings(&turns),
        [(ROW.to_owned(), "page", 1), (ROW.to_owned(), "page", 10)],
        "one page at the first report of each park"
    );
}

/// Control: every other request of a restart keeps the handover. The same drive runs over a reservation in which
/// a registrant that no record names stands, so the restart refuses behind its first report on what that report
/// shows and asks to retire, as it does with no replaced record. The intake is handed the request once, with
/// the check `not-holding`, no store class and the next step `flip`, and the park publishes no status of it: the
/// agent's first turn takes the run's `Starting` status, each later one takes nothing and no report seals an
/// entry of the shard. One row fires, and it reads that absence: `producer-missing`, a ticket, at the third
/// report of a host that owns the shard and produces no entry for it.
#[test]
fn control_a_restart_s_request_on_an_observed_report_keeps_the_handover_and_publishes_no_entry() {
    let world = unheld_park::unrecorded_registrant();
    let link: &'static Link = Box::leak(Box::default());
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let read = Target::of(&shard_now(&world.store));
    let (mut turn, turns) = unheld_park::watched(holder.host, &world.store, link);
    let (intake, calls) = counting_intake();
    let drive = Drive {
        intake,
        park: &mut turn,
        park_calls: 4,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(ending.exit, Exit::Retire(read));
    let retiring = Retiring {
        host: holder.host,
        volume: holder.volume,
        shard,
        run: run(2),
        target: read,
        observed: read,
        check: Some(RecoveryCheck::NotHolding),
        store: None,
        next: Some(RecoveryNext::Flip),
        ended: Label::Retire,
    };
    assert_eq!(
        (calls.get(), ending.unreceived.as_deref()),
        (1, Some(&retiring)),
        "the intake is handed the request once, and the one it refused comes back"
    );
    let starting = Status::idle(shard, holder.volume, run(2), Phase::Starting);
    let turns_read = turns.borrow();
    assert_eq!(turns_read.len(), 8);
    for (at, turn) in turns_read.iter().enumerate() {
        let took = if at == 0 { vec![starting] } else { Vec::new() };
        assert_eq!(turn.took, took, "turn {at}");
    }
    drop(turns_read);
    for (at, entries) in unheld_park::sealed(&turns).iter().enumerate() {
        assert_eq!(entries, &[], "report {at}");
    }
    assert_eq!(
        unheld_park::firings(&turns),
        [("producer-missing".to_owned(), "ticket", 3)]
    );
}

/// The park of that request is a refusal its host knows, and no silence of the host. The restart is turned down
/// over the layout and parks with a standby named on another host, and the agent turns in each call of the park,
/// past its restart grace from the fourth turn on: the parked status reaches it in each call, so the host reads
/// healthy behind every turn. The control runs the same drive for a request that keeps the handover, over a
/// registrant that no record names: that park publishes nothing behind its `Starting` status, and its host reads
/// unhealthy from the fourth turn on. A clause that built no status for the request over the layout reads so
/// in the first row as well.
#[test]
fn a_restart_parked_on_its_request_over_another_layout_leaves_its_host_healthy_past_the_grace() {
    use super::uncompletable::{observing, read_of};
    let relaid = World::warm(false);
    let writer = relaid.store.clone();
    let connecting: [(World, Box<dyn FnMut()>); 2] = [
        (relaid, Box::new(move || relay(&writer, 1))),
        (unheld_park::unrecorded_registrant(), Box::new(|| {})),
    ];
    let bits = connecting.map(|(world, connecting)| {
        let read = Target::of(&shard_now(&world.store));
        let link = Link::default();
        let (mut turn, turns) = observing(&link, shard_now(&world.store));
        let drive = Drive {
            connecting,
            park: &mut turn,
            park_calls: 3,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(
            (ending.exit, ending.left),
            (Exit::Retire(read), Some(Exit::Stopped)),
            "the restart asks to retire and parks to its stop"
        );
        read_of(&turns).0
    });
    let silent_past_the_grace = [true, true, true, false, false, false];
    assert_eq!(
        bits,
        [[true; 6], silent_past_the_grace],
        "the health bit behind each turn: the park on a status, and the control's park on none"
    );
}

/// The entry is told while its park lives and no longer: a parked status is no latch. The restart is turned down
/// over the layout and parks for eight periods, in which each report seals the entry; the park then ends at its
/// stop request, and the agent turns eight periods more with no status to take. The agent's last receipt stays
/// fresh for its staleness bound, so the reports of the first periods behind the park still seal the entry, and
/// every later report omits it. The page fired once, at the first report, and fires no second time. Behind the
/// entry's leaving the host still owns the shard and produces no entry for it, which `producer-missing` tickets
/// at the third such report: the ticket follows the page and never stands on one report with it.
#[test]
fn the_entry_leaves_the_reports_behind_the_park_s_end_and_the_page_fires_no_second_time() {
    let world = World::warm(false);
    let link: &'static Link = Box::leak(Box::default());
    let holder = *inputs().holder();
    let (turn, turns) = unheld_park::watched(holder.host, &world.store, link);
    let turn = Rc::new(RefCell::new(turn));
    let mut park = {
        let turn = Rc::clone(&turn);
        move || (turn.borrow_mut())()
    };
    let writer = world.store.clone();
    let drive = Drive {
        connecting: Box::new(move || relay(&writer, 1)),
        park: &mut park,
        park_calls: 4,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(
        ending.left,
        Some(Exit::Stopped),
        "the park ends at its stop"
    );
    for _ in 0..8 {
        (turn.borrow_mut())();
    }
    let sealed = unheld_park::sealed(&turns);
    let carried: Vec<bool> = (sealed.iter())
        .map(|entries| entries == &[relaid_entry()])
        .collect();
    let stale = usize::try_from(STALE_US / STATUS_US).expect("the staleness bound in periods");
    let expected: Vec<bool> = (0..16).map(|at| at < 8 + stale).collect();
    assert_eq!(
        carried, expected,
        "each report of the park and of the staleness bound behind it holds the entry, and no later one"
    );
    let omitted = u64::try_from(8 + stale + 3).expect("a turn's number");
    // The firings stand in the catalog's order of rows, in which the ticket's row stands ahead of the page's.
    assert_eq!(
        unheld_park::firings(&turns),
        [
            ("producer-missing".to_owned(), "ticket", omitted),
            (ROW.to_owned(), "page", 1)
        ],
        "the page at the first report, and the ticket at the third report that omits the entry"
    );
}
