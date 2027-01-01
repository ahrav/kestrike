use super::*;
use crate::failover::detect::host::Revalidated;
use crate::failover::reconcile::Reconciler;
use crate::failover::report::{
    RecordedRole, Recovery as Part, RecoveryCheck, RecoveryNext, RecoveryOutcome, StoreClass,
    VolumeEntry,
};
use crate::failover::zone_loop::config::ZoneBounds;
use crate::host::Inbound;
use crate::storage::store::sim::AsReconciler;

pub(crate) struct Turned {
    pub(super) at: u64,
    pub(super) took: Vec<Status>,
    pub(super) report: Vec<u8>,
    pub(super) healthy: bool,
}

pub(crate) type Turns = Rc<RefCell<Vec<Turned>>>;

/// Each callback invocation advances the clock by `STATUS_US` and runs `own`'s agent with `link.status.take()`
/// and the latest shard record from `store`.
pub(crate) fn watched(
    own: Host,
    store: &Shared,
    link: &'static Link,
) -> (impl FnMut() + use<>, Turns) {
    let peer = if own == c_host() {
        inputs().holder().host
    } else {
        c_host()
    };
    let (mut agent, placement) = agent_on(own, peer);
    let store = store.clone();
    let turns = Turns::default();
    let (kept, mut now) = (Rc::clone(&turns), 0);
    let turn = move || {
        now += STATUS_US;
        let took: Vec<Status> = link.status.take().into_iter().collect();
        let synced = Synced {
            records: &[shard_now(&store)],
            directory: &directory(1, &placement),
        };
        let inputs = Turn {
            statuses: &took,
            sync: Some(synced),
            clock: clock(now),
            ..Turn::NONE
        };
        let out = agent.turn(now, inputs);
        assert!(
            out.refused.is_empty(),
            "the agent refused {:?}",
            out.refused
        );
        let report = out.report.expect("a report each status period");
        kept.borrow_mut().push(Turned {
            at: now,
            took,
            report,
            healthy: agent.healthy(now),
        });
    };
    (turn, turns)
}

pub(crate) fn sealed(turns: &Turns) -> Vec<Vec<VolumeEntry>> {
    let shard = inputs().shard();
    let mut reader = Reader::default();
    (turns.borrow().iter())
        .map(|turn| {
            let report = reader.accept(&turn.report, reader_key).expect("a report");
            let own = report.entries.iter().filter(|entry| entry.shard == shard);
            own.copied().collect()
        })
        .collect()
}

/// Each firing of a catalog row over the turns' reports, in the catalog's order of rows: the row, its severity
/// and the turn it fired at (numbered from 1).
pub(crate) fn firings(turns: &Turns) -> Vec<(String, &'static str, u64)> {
    use crate::failover::report::alarm_tests::{Deltas, Input, catalog, evaluate};
    let mut reader = Reader::default();
    let records: Vec<Input> = (turns.borrow().iter())
        .map(|turn| {
            let report = reader.accept(&turn.report, reader_key).expect("a report");
            Input::Record {
                at_us: turn.at,
                source: "report",
                view: crate::failover::report::tests::view(&report),
            }
        })
        .collect();
    let catalog = catalog();
    let rows = catalog["rows"].as_array().expect("the catalog's rows");
    (rows.iter())
        .flat_map(|row| evaluate(row, &records, Deltas::ResetAware))
        .map(|alarm| (alarm.row, alarm.severity, alarm.at_us / STATUS_US))
        .collect()
}

/// `fired` maps each firing catalog row to its severity and first firing turn (numbered from 1).
pub(crate) fn fired(turns: &Turns) -> BTreeMap<String, (&'static str, u64)> {
    let mut fired = BTreeMap::new();
    for (row, severity, turn) in firings(turns) {
        let first = fired.entry(row).or_insert((severity, u64::MAX));
        first.1 = first.1.min(turn);
    }
    fired
}

/// `unheld_parked` defines the expected status independently of the builder under test.
pub(super) fn unheld_parked(holder: &Holder, run: Run) -> Status {
    let unheld = (RecoveryKind::Restart, RecoveryCheck::Unheld);
    let mut status = refused_parked(holder, run, unheld, (RecoveryNext::Hold, None));
    if let Some(entry) = &mut status.entry {
        entry.recovery.attempts = Some(2);
    }
    status
}

pub(super) fn refused_parked(
    holder: &Holder,
    run: Run,
    (kind, check): (RecoveryKind, RecoveryCheck),
    (next, store): (RecoveryNext, Option<StoreClass>),
) -> Status {
    let shard = inputs().shard();
    let recovery = Part {
        kind: Some(kind),
        outcome: Some(RecoveryOutcome::Refused),
        check: Some(check),
        next: Some(next),
        store,
        attempts: Some(1),
        age_us: None,
    };
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        recovery,
        ..VolumeEntry::unobserved(holder.volume, shard)
    };
    Status {
        entry: Some(entry),
        ended: Some(Label::Refused),
        ..Status::idle(shard, holder.volume, run, Phase::Parked)
    }
}

pub(super) fn reach_parked(holder: &Holder, run: Run, kind: RecoveryKind) -> Status {
    let records = (kind, RecoveryCheck::Records);
    refused_parked(holder, run, records, (RecoveryNext::Stop, None))
}

#[test]
fn a_restart_parked_for_want_of_a_holder_publishes_its_refusal_each_status_period() {
    const TURNS: usize = 90;
    assert!(TURNS as u64 * STATUS_US > RESTART_GRACE_US.max(STALE_US));
    for (standby, second, named) in [
        (true, false, false),
        (false, false, false),
        (true, true, false),
        (true, false, true),
        (false, false, true),
    ] {
        let world = match second {
            true => unheld_at_the_second_report(),
            false => unheld(),
        };
        let (issues, attempts) = match second {
            true => (vec!["report", "preempt", "report"], 5),
            false => (vec!["report"], 4),
        };
        let link: &'static Link = Box::leak(Box::default());
        rewrite(&world.store, |record| ShardRecord {
            standby: standby.then(c_host),
            ..record
        });
        let holder = *inputs().holder();
        let (mut turn, turns) = watched(holder.host, &world.store, link);
        let issued = Rc::new(RefCell::new(None));
        let (at_stop, registry) = (Rc::clone(&issued), Rc::clone(&world.registry));
        let drive = Drive {
            stopping: Box::new(move || {
                let cell = *link.status.hold();
                *at_stop.borrow_mut() = Some((commands(&registry), cell));
            }),
            park: &mut turn,
            park_calls: 45,
            ..Drive::plain()
        };
        let drive = match named {
            true => named_behind_the_report(&world, drive),
            false => drive,
        };
        let ran = incarnation(&world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let check = restart::Check::Unheld;
        assert_eq!(ending.exit, Exit::Refused(Refusal::Restart(check)));
        assert_eq!(ending.left, Some(Exit::Stopped));
        assert!(ending.unpublished.is_none(), "the cell took the status");
        assert_eq!(names_another(&world.store), named, "standby {standby}");
        assert_eq!(ran.custody, Some(Handed::Driver));
        assert_eq!(ran.events[..3], ["told", "stop", "park"]);
        let starting = Status::idle(inputs().shard(), holder.volume, run(2), Phase::Starting);
        let at_stop = Some((issues.clone(), Some(starting)));
        assert_eq!(issued.take(), at_stop, "standby {standby}, second {second}");
        assert_eq!(commands(&world.registry), issues, "standby {standby}");
        assert_eq!(
            ran.recorder.take(),
            two_role_reads(&holder),
            "standby {standby}, second {second}, named {named}: the store requests behind the stop"
        );
        assert_eq!(
            shard_now(&world.store).attempts,
            attempts,
            "second {second}"
        );
        let parked = unheld_parked(&holder, run(2));
        assert_eq!((parked.tenure, parked.target), (None, None));
        let entry = parked.entry.expect("the status's entry");
        assert!(!entry.flip && entry.tenure.is_none() && entry.serving.is_none());
        {
            let turns = turns.borrow();
            assert_eq!(turns.len(), TURNS, "standby {standby}");
            for (at, turn) in turns.iter().enumerate() {
                assert_eq!(turn.took, [parked], "standby {standby}: turn {at}");
                assert!(turn.healthy, "standby {standby}: turn {at}");
            }
        }
        let sealed_entry = VolumeEntry {
            phase: Some(Phase::Parked),
            ended: Some(Label::Refused),
            ..entry
        };
        for (at, entries) in sealed(&turns).iter().enumerate() {
            assert_eq!(entries, &[sealed_entry], "standby {standby}: report {at}");
        }
        let page = BTreeMap::from([("hold-no-holder".to_owned(), ("page", 1))]);
        assert_eq!(fired(&turns), page, "standby {standby}");
    }
}

/// The warm volume whose own pair holds at the first Report and whose reservation the self preempt leaves with
/// no holder, so the restart refuses `Unheld` at its second Report, behind its bump.
fn unheld_at_the_second_report() -> World {
    let world = World::warm(false);
    world.registry.borrow_mut().preempted_rtype = 0;
    world
}

struct Landing(Box<dyn FnMut()>);

impl ServingClock for Landing {
    fn now_us(&self) -> Option<u64> {
        Some(0)
    }
}

impl Drop for Landing {
    fn drop(&mut self) {
        (self.0)();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Publishes {
    StartingAlone,
    EntrylessParked(Label),
    UnheldParked,
    ReachParked,
    /// The parked status of a fresh acquisition's request to retire, which carries the request's entry and its
    /// target.
    RequestParked,
}

fn names_another_shard(store: &Shared) {
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let key = Key::Volume(holder.volume);
    crate::host::duties::tests::rewrite::<VolumeRecord>(store, key, |held| VolumeRecord {
        shard: Some(another),
        ..held
    });
}

fn two_role_reads(holder: &Holder) -> Vec<Request> {
    let pair = [
        Request::Read(Key::Volume(holder.volume)),
        Request::Read(Key::Shard(inputs().shard())),
    ];
    [pair.clone(), pair].concat()
}

fn names_another(store: &Shared) -> bool {
    use crate::failover::records::Record;
    let key = Key::Volume(inputs().holder().volume);
    let item = store.0.borrow().current(&key).cloned().unwrap();
    let named = VolumeRecord::decode(&item.value).unwrap().shard;
    named.is_some_and(|named| named != inputs().shard())
}

fn named_behind_the_report<'d>(world: &World, drive: Drive<'d>) -> Drive<'d> {
    let store = world.store.clone();
    let clock = Landing(Box::new(move || names_another_shard(&store)));
    Drive {
        clock: Box::new(clock),
        ..drive
    }
}

fn named_in_the_vet<'d>(world: &World, drive: Drive<'d>) -> Drive<'d> {
    let store = world.store.clone();
    let vet: Vet = Box::new(move |_, _, _, _| {
        names_another_shard(&store);
        Ok(())
    });
    Drive { vet, ..drive }
}

fn unheld_under_a_standby() -> World {
    let world = unheld();
    rewrite(&world.store, |record| ShardRecord {
        standby: Some(c_host()),
        ..record
    });
    world
}

fn suffix_only() -> World {
    use crate::failover::records::{Ancestry, Suffix};
    let world = World::warm(false);
    rewrite(&world.store, |record| {
        let suffix = Suffix {
            session: crate::net::ownership::session_of(record.generation.get() as u32, 4),
            start: 0,
            certified: 3,
            end: 3,
        };
        ShardRecord {
            checkpoint: None,
            cut: 0,
            ancestry: Ancestry::new(&[suffix]).unwrap(),
            ..record
        }
    });
    world
}

fn single_reach() -> World {
    let world = World::warm(false);
    use crate::failover::single_reach::tests::{instance, single};
    rewrite(&world.store, |record| single(record, instance()));
    world
}

pub(super) fn unrecorded_registrant() -> World {
    let mut world = World::warm(false);
    let unrecorded = vec![registrant(own(), 1, true), registrant(foreign(), 2, false)];
    world.registry = shared_table(unrecorded);
    world
}

fn named_at_the_role_read() -> World {
    let another = crate::net::ownership::Shard::new(inputs().shard().get() + 1).unwrap();
    let stamped = VolumeRecord {
        shard: Some(another),
        ..fresh_tests::volume_record()
    };
    World {
        store: fresh_tests::store(fresh_tests::shard_record(0), stamped),
        ..World::fresh()
    }
}

type Customize = fn(&World, Drive<'static>) -> Drive<'static>;
type NamedPark = (fn() -> World, Customize, &'static str);
type ParkRow = (
    &'static str,
    fn() -> World,
    Customize,
    &'static str,
    Publishes,
);

#[test]
fn only_a_restart_with_no_holder_and_a_refusal_of_single_reach_park_on_a_status_that_carries_the_refusal()
 {
    use Publishes::{EntrylessParked, ReachParked, RequestParked, StartingAlone, UnheldParked};
    let plain: Customize = |_, drive| drive;
    let refused_connect: Customize = |_, drive| Drive {
        refused: Some(SpdkAttachError::Connect),
        ..drive
    };
    let rows: [ParkRow; 10] = [
        (
            "nobody holding",
            unheld_under_a_standby,
            plain,
            "Unheld",
            UnheldParked,
        ),
        (
            "nobody holding, and another shard's name behind the Report",
            unheld_under_a_standby,
            named_behind_the_report,
            "Unheld",
            UnheldParked,
        ),
        (
            "an ended attach",
            ended_attach,
            plain,
            "Local(Ended)",
            StartingAlone,
        ),
        (
            "a suffix-only record",
            suffix_only,
            plain,
            "SuffixOnly",
            StartingAlone,
        ),
        (
            "a record of another reach",
            single_reach,
            plain,
            "SingleReach(Reach(",
            ReachParked,
        ),
        (
            "an unrecorded registrant",
            unrecorded_registrant,
            plain,
            "Retire(",
            StartingAlone,
        ),
        (
            "a retired volume",
            World::retired,
            plain,
            "Retired",
            StartingAlone,
        ),
        (
            "another shard's name at the role read",
            named_at_the_role_read,
            plain,
            "Retired",
            EntrylessParked(Label::Retired),
        ),
        (
            "another shard's name behind the role read",
            || World::warm(false),
            named_in_the_vet,
            "Retire(",
            EntrylessParked(Label::Retire),
        ),
        (
            "a fresh acquisition whose connect refuses",
            World::fresh,
            refused_connect,
            "Retire(",
            RequestParked,
        ),
    ];
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let grace = (RESTART_GRACE_US / STATUS_US) as usize;
    for (name, world, customize, exit, publishes) in rows {
        let world = world();
        let link: &'static Link = Box::leak(Box::default());
        let (turn, turns) = watched(holder.host, &world.store, link);
        let turn = Rc::new(RefCell::new(turn));
        let in_park = Rc::clone(&turn);
        let drive = Drive {
            park: Box::leak(Box::new(move || (in_park.borrow_mut())())),
            park_calls: 2,
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, customize(&world, drive));
        let ending = ran.ending.expect("each row's role ends its incarnation");
        assert!(ending.exit.parks(), "{name}: {:?}", ending.exit);
        let ended = format!("{:?}", ending.exit);
        assert!(ended.contains(exit), "{name}: {ended}");
        assert_eq!(ending.left, Some(Exit::Stopped), "{name}");
        let starting = Status::idle(shard, holder.volume, run(2), Phase::Starting);
        let entryless = |label| Status {
            ended: Some(label),
            ..Status::idle(shard, holder.volume, run(2), Phase::Parked)
        };
        let expected = match publishes {
            StartingAlone => vec![vec![starting], vec![], vec![], vec![]],
            EntrylessParked(label) => vec![vec![entryless(label)]; 4],
            UnheldParked => vec![vec![unheld_parked(&holder, run(2))]; 4],
            ReachParked => vec![vec![reach_parked(&holder, run(2), RecoveryKind::Restart)]; 4],
            RequestParked => vec![vec![refused_connect_request(&world.store)]; 4],
        };
        let took: Vec<Vec<Status>> = (turns.borrow().iter())
            .map(|turn| turn.took.clone())
            .collect();
        assert_eq!(took, expected, "{name}: what the agent took of the park");
        let checked = sealed(&turns).concat();
        let unheld = |entry: &VolumeEntry| entry.recovery.check == Some(RecoveryCheck::Unheld);
        let pages = fired(&turns).contains_key("hold-no-holder");
        let carries = publishes == UnheldParked;
        assert_eq!(checked.iter().any(unheld), carries, "{name}");
        assert_eq!(pages, carries, "{name}: the page fires for this park alone");
        let took = took.concat();
        let flips = |status: &Status| status.entry.is_some_and(|entry| entry.flip);
        assert!(!took.iter().any(flips), "{name}: a flip request");
        let targets = took.iter().filter(|status| status.target.is_some());
        let requests = if publishes == RequestParked { 4 } else { 0 };
        assert_eq!(targets.count(), requests, "{name}: a target");
        if !carries {
            continue;
        }
        let first = fired(&turns).get("hold-no-holder").copied();
        assert_eq!(first, Some(("page", 1)), "{name}: the first report pages");
        for _ in 0..grace + 2 {
            (turn.borrow_mut())();
        }
        let bits: Vec<bool> = (turns.borrow().iter()).map(|turn| turn.healthy).collect();
        let mut expected = vec![true; 4 + grace];
        expected.extend([false, false]);
        assert_eq!(bits, expected, "{name}: the bit behind the stopped park");
    }
}

#[test]
fn the_successor_of_a_takeover_that_found_nobody_holding_parks_on_its_refusal_and_pages() {
    const TURNS: usize = 90;
    let holder = Holder {
        host: c_host(),
        instance: instance_of(c_host()),
        ..*inputs().holder()
    };
    for table in [vec![], vec![registrant(c_pair(), 2, false)]] {
        let rows = table.len();
        let mut world = World::fenced();
        world.registry = shared_table(table);
        let link: &'static Link = Box::leak(Box::default());
        let witness = Revalidated {
            shard: shard(),
            target: Target::of(&shard_now(&world.store)),
            until_us: 1_000,
        };
        let mut deliver = || {
            let _ = link.inbox.deliver(Inbound::Nominate(witness));
        };
        let took = incarnation(&world, link, standby::nominated(&mut deliver));
        let ending = took
            .ending
            .expect("the refused takeover ends the incarnation");
        assert_eq!(
            (ending.exit, ending.left),
            (Exit::Rerun(Rerun::Takeover), None),
            "{rows} rows"
        );
        let record = shard_now(&world.store);
        assert_eq!(
            (record.owner, record.attempts),
            (c_host(), 5),
            "{rows} rows"
        );
        let waited = link.status.take().expect("the wait's last status");
        assert_eq!(waited.phase, Phase::Standby, "{rows} rows");
        let (mut turn, turns) = watched(c_host(), &world.store, link);
        let drive = Drive {
            holder,
            run: run(3),
            park: &mut turn,
            park_calls: 45,
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let check = restart::Check::Unheld;
        assert_eq!(
            (ending.exit, ending.left),
            (Exit::Refused(Refusal::Restart(check)), Some(Exit::Stopped)),
            "{rows} rows"
        );
        assert_eq!(commands(&world.registry), ["report", "report"]);
        assert_eq!(
            ran.recorder.take(),
            two_role_reads(&holder),
            "{rows} rows: the store requests behind the stop"
        );
        assert_eq!(shard_now(&world.store), record, "{rows} rows: no bump");
        let parked = unheld_parked(&holder, run(3));
        let turns_taken = turns.borrow().len();
        assert_eq!(turns_taken, TURNS, "{rows} rows");
        for (at, turn) in turns.borrow().iter().enumerate() {
            assert_eq!(turn.took, [parked], "{rows} rows: turn {at}");
            assert!(turn.healthy, "{rows} rows: turn {at}");
        }
        let page = BTreeMap::from([("hold-no-holder".to_owned(), ("page", 1))]);
        assert_eq!(fired(&turns), page, "{rows} rows");
    }
}

/// A takeover refuses a suffix under no checkpoint at its last shard read, and the same process restarts over the
/// unchanged record, which by then names its host owner, and parks. The process's recovery status holds the check
/// `suffix-only`, and no entry of that host's reports does: the one behind the takeover is the waiting standby's,
/// with no attempt, and those of the park are the `Starting` status's, with no recovery part.
#[test]
fn a_takeover_refused_at_its_last_read_and_its_successor_report_suffix_only_in_no_entry() {
    let world = World::fenced();
    rewrite(&world.store, |record| ShardRecord {
        checkpoint: None,
        cut: 0,
        ancestry: crate::failover::records::Ancestry::default(),
        ..record
    });
    let link: &'static Link = Box::leak(Box::default());
    let (mut turn, turns) = watched(c_host(), &world.store, link);
    let witness = standby::witness_of(&world.store);
    let mut deliver = || {
        let _ = link.inbox.deliver(Inbound::Nominate(witness));
    };
    let replaced = world.store.clone();
    let drive = Drive {
        connecting: Box::new(move || rewrite(&replaced, restart::tests::suffixed)),
        ..standby::nominated(&mut deliver)
    };
    let took = incarnation(&world, link, drive);
    let refused = took.status.recovery(0);
    let held = (Some(RecoveryCheck::SuffixOnly), Some(RecoveryNext::Restart));
    assert_eq!((refused.check, refused.next), held);
    turn();
    let drive = Drive {
        holder: standby::c_holder(),
        run: run(3),
        recovery: took.status,
        park: &mut turn,
        ..Drive::plain()
    };
    let parked = incarnation(&world, link, drive).ending.expect("it parks");
    let suffix_only = Exit::Refused(Refusal::Restart(restart::Check::SuffixOnly));
    assert_eq!(parked.exit, suffix_only);
    let entries = sealed(&turns).concat();
    let read = entries.iter().map(|entry| (entry.phase, entry.recovery));
    let bare = [Phase::Standby, Phase::Starting, Phase::Starting];
    assert!(read.eq(bare.map(|phase| (Some(phase), Part::UNAVAILABLE))));
}

#[test]
fn a_named_standby_takes_over_a_no_holder_park_once_it_stops_and_its_takeover_refuses() {
    const STANDING: usize = 90;
    let grace = (RESTART_GRACE_US / STATUS_US) as usize;
    assert!(STANDING > grace);
    let mut world = unheld();
    rewrite(&world.store, |record| ShardRecord {
        standby: Some(c_host()),
        ..record
    });
    let link: &'static Link = Box::leak(Box::default());
    let holder = *inputs().holder();
    let (mut turn, turns) = watched(holder.host, &world.store, link);
    let drive = Drive {
        park: &mut turn,
        park_calls: 45,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let check = restart::Check::Unheld;
    assert_eq!(ending.exit, Exit::Refused(Refusal::Restart(check)));
    assert_eq!(ending.left, Some(Exit::Stopped));
    let bits = || -> Vec<bool> { turns.borrow().iter().map(|turn| turn.healthy).collect() };
    assert_eq!(
        bits(),
        [true; STANDING],
        "a standing park keeps the health bit true past the restart grace"
    );
    let page = BTreeMap::from([("hold-no-holder".to_owned(), ("page", 1))]);
    assert_eq!(fired(&turns), page);

    for _ in 0..grace + 2 {
        turn();
    }
    let stopped = &turns.borrow()[STANDING..];
    assert!(stopped.iter().all(|turn| turn.took.is_empty()));
    let mut silent = vec![true; grace];
    silent.extend([false, false]);
    assert_eq!(
        bits()[STANDING..],
        silent,
        "the stopped park's last status reads silent strictly past the restart grace"
    );

    crate::failover::takeover::tests::fence_owner(&world.store);
    world.standby = true;
    let at_c: &'static Link = Box::leak(Box::default());
    let witness = Revalidated {
        shard: shard(),
        target: Target::of(&shard_now(&world.store)),
        until_us: 1_000,
    };
    let mut deliver = || {
        let _ = at_c.inbox.deliver(Inbound::Nominate(witness));
    };
    let took = incarnation(&world, at_c, standby::nominated(&mut deliver));
    let ending = took.ending.expect("the refused takeover ends");
    assert_eq!(
        (ending.exit, ending.left),
        (Exit::Rerun(Rerun::Takeover), None)
    );
    let part = took.status.recovery(0);
    assert_eq!(
        (part.kind, part.outcome, part.check),
        (
            Some(RecoveryKind::Takeover),
            Some(RecoveryOutcome::Refused),
            Some(RecoveryCheck::Holder)
        ),
        "the takeover refuses for want of a holder"
    );
    let record = shard_now(&world.store);
    assert_eq!(
        (record.owner, record.standby, record.attempts),
        (c_host(), None, 5),
        "the takeover's write stands"
    );
    assert_eq!(commands(&world.registry), ["report", "report"]);
}

#[test]
fn a_no_holder_park_whose_status_the_cell_never_takes_returns_it_unpublished() {
    let world = unheld();
    let link: &'static Link = Box::leak(Box::default());
    let holder = *inputs().holder();
    let held = Rc::new(RefCell::new(None));
    let at_stop = Rc::clone(&held);
    let calls = Rc::new(Cell::new(0));
    let counted = Rc::clone(&calls);
    let mut park = move || counted.set(counted.get() + 1);
    let drive = Drive {
        stopping: Box::new(move || *at_stop.borrow_mut() = Some(link.status.hold())),
        park: &mut park,
        park_calls: 2,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let check = restart::Check::Unheld;
    assert_eq!(ending.exit, Exit::Refused(Refusal::Restart(check)));
    assert_eq!(
        ending.left,
        Some(Exit::Stopped),
        "the park runs to its stop"
    );
    assert_eq!(
        calls.get(),
        4,
        "two view periods of two park calls each, and the callback runs once a park call"
    );
    let parked = unheld_parked(&holder, run(2));
    assert_eq!(ending.unpublished.as_deref(), Some(&parked));
    let starting = Status::idle(inputs().shard(), holder.volume, run(2), Phase::Starting);
    let cell = held.borrow_mut().take().expect("the stop ran");
    assert_eq!(*cell, Some(starting), "the cell took no parked status");
}

#[test]
fn a_no_holder_restart_whose_stop_is_unproven_runs_no_park_and_publishes_no_refusal() {
    let world = unheld();
    let link: &'static Link = Box::leak(Box::default());
    let holder = *inputs().holder();
    let drive = Drive {
        unproven: true,
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let check = restart::Check::Unheld;
    assert_eq!(ending.exit, Exit::Refused(Refusal::Restart(check)));
    assert_eq!(
        ending.left, None,
        "no park behind a stop that is not proven"
    );
    assert!(!ran.events.contains(&"park"), "{:?}", ran.events);
    assert!(ending.unpublished.is_none());
    let starting = Status::idle(inputs().shard(), holder.volume, run(2), Phase::Starting);
    assert_eq!(link.status.take(), Some(starting));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    Own,
    AnotherFirst,
    AnotherBetween,
}

#[test]
fn a_no_holder_park_keeps_its_refusal_and_stays_whatever_shard_the_volume_s_record_names() {
    const PERIODS: u32 = 4;
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    for named in [Named::Own, Named::AnotherFirst, Named::AnotherBetween] {
        let world = unheld();
        name_lands(&world.store, holder.volume, shard);
        let link: &'static Link = Box::leak(Box::default());
        let (mut turn, turns) = watched(holder.host, &world.store, link);
        let (at_stop, in_park) = (world.store.clone(), world.store.clone());
        let mut calls = 0;
        let mut park = || {
            turn();
            calls += 1;
            match (named, calls) {
                (Named::AnotherFirst, 1) | (Named::AnotherBetween, 2) => {
                    name_lands(&in_park, holder.volume, shard);
                }
                (Named::AnotherBetween, 1) => name_lands(&in_park, holder.volume, another),
                _ => {}
            }
        };
        let drive = Drive {
            stopping: Box::new(move || {
                if named == Named::AnotherFirst {
                    name_lands(&at_stop, holder.volume, another);
                }
            }),
            park: &mut park,
            park_periods: PERIODS,
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let check = restart::Check::Unheld;
        assert_eq!(
            (ending.exit, ending.left),
            (Exit::Refused(Refusal::Restart(check)), Some(Exit::Stopped)),
            "{named:?}: the park stays to its stop request"
        );
        assert_eq!(calls, PERIODS, "{named:?}");
        let parked = unheld_parked(&holder, run(2));
        let took: Vec<_> = (turns.borrow().iter())
            .map(|turn| turn.took.clone())
            .collect();
        assert_eq!(took, vec![vec![parked]; PERIODS as usize], "{named:?}");
        let page = BTreeMap::from([("hold-no-holder".to_owned(), ("page", 1))]);
        assert_eq!(fired(&turns), page, "{named:?}");
        assert_eq!(commands(&world.registry), ["report"], "{named:?}");
    }
}

struct Zoned {
    parts: Vec<crate::failover::report::status::ZonePart>,
    rows: Vec<crate::failover::zone_loop::status::ShardStatus>,
    warmed: usize,
}

fn zoned(turns: &Turns, store: &Shared, bounds: ZoneBounds) -> Zoned {
    use crate::failover::records::Record;
    use crate::failover::report::Writer;
    use crate::failover::zone_loop::ZoneLoop;
    use crate::failover::zone_loop::directory::{DerivedKey, Directory, HostEntry, ShardEntry};
    use crate::failover::zone_loop::evidence::{Instance, InstanceState, StatusCheck};
    use crate::failover::zone_loop::tests::directory::{entry, listing, report_keys, shard_entry};
    use crate::failover::zone_loop::tests::observe::{ZONE, host_state, in_use, period};
    use crate::failover::zone_loop::tests::world::World as Zone;
    use crate::host::agent::tests::host_key;
    let holder = *inputs().holder();
    let hosts = [holder.host, c_host(), host(21), host(22)];
    let instance = |of: Host| match of == holder.host {
        true => holder.instance,
        false => crate::failover::sim::instance_of_host(of),
    };
    let mut listed = listing(0, 0);
    listed.hosts = (hosts.iter())
        .map(|&of| HostEntry {
            host: of,
            instance: instance(of),
            ..entry(of.get(), (of.get() % 3) as u32)
        })
        .collect();
    listed.hosts.sort_by_key(|entry| entry.host);
    listed.shards = vec![ShardEntry {
        shard: inputs().shard(),
        ..shard_entry(1)
    }];
    let mut keys = report_keys(&listed);
    for (of, key) in &mut keys {
        if matches!(key, DerivedKey::Report(_)) {
            *key = DerivedKey::Report(reader_key(*of).unwrap());
        }
    }
    rewrite(store, |record| ShardRecord {
        spare: None,
        ..record
    });
    let mut world = Zone::new(ZONE);
    world.instances.extend(hosts.map(|of| Instance {
        instance: instance(of),
        state: InstanceState::Running,
        system_check: StatusCheck::Ok,
        instance_check: StatusCheck::Ok,
    }));
    world.volume(holder.volume, in_use());
    world.attach(holder.volume, holder.instance);
    let standby = Holder {
        volume: holder.volume,
        host: c_host(),
        instance: instance(c_host()),
    };
    world.attach(standby.volume, standby.instance);
    let mut writer = Writer::new(standby.host, &host_key(standby.host), period()).unwrap();
    let client = Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap();
    let tick_us = bounds.config().tick_us;
    let mut zone = ZoneLoop::new(Reconciler::new(client), bounds);
    let (mut parts, mut rows) = (Vec::new(), Vec::new());
    for (at, turn) in turns.borrow().iter().enumerate() {
        world.reports.insert(holder.host, turn.report.clone());
        let item = store
            .0
            .borrow()
            .current(&Key::Volume(holder.volume))
            .cloned();
        let volume = VolumeRecord::decode(&item.unwrap().value).unwrap();
        let waiting = (&standby, inputs().shard(), run(1));
        let status =
            crate::host::recover::standing(waiting, (&volume, &shard_now(store)), None, false);
        let entry = VolumeEntry {
            phase: Some(status.phase),
            ..status.entry.unwrap()
        };
        let sent_us = period().get() * (at as u64 + 1);
        let report = writer.seal(&host_state(), &[entry], sent_us, sent_us);
        world.reports.insert(standby.host, report.unwrap());
        let directory = Ok(Directory::new(listed.clone(), keys.clone()).unwrap());
        let tick = zone.tick(directory, &mut world, 1_000 * tick_us + at as u64 * tick_us);
        assert_eq!(tick.survey.plan().steps, [], "no step over the volume");
        rows.push(tick.survey.status().shards[0]);
        parts.push(tick.part);
    }
    let warmed = parts.iter().position(|part| !part.flags.warm_up);
    Zoned {
        warmed: warmed.expect("the warm-up ends"),
        parts,
        rows,
    }
}

#[test]
fn a_park_under_another_shard_s_name_pages_shard_unserved_and_the_zone_s_row_names_the_cause() {
    use crate::failover::report::alarm_tests::{catalog, fired_on_parts};
    use crate::failover::zone_loop::status::{Blocker, ShardState};
    use crate::failover::zone_loop::tests::config::config_of;
    let plain: Customize = |_, drive| drive;
    let named_warm: fn() -> World = || {
        let world = World::warm(false);
        names_another_shard(&world.store);
        world
    };
    let parks: [NamedPark; 3] = [
        (named_warm, plain, "Retired"),
        (named_at_the_role_read, plain, "Retired"),
        (|| World::warm(false), named_in_the_vet, "Retire("),
    ];
    for (settle_s, turned, bound_ticks) in [(150, 90, 64), (300, 120, 109)] {
        for (world, customize, exit) in parks {
            let world = world();
            let link: &'static Link = Box::leak(Box::default());
            let own = inputs().holder().host;
            let (turn, turns) = watched(own, &world.store, link);
            let drive = Drive {
                park: Box::leak(Box::new(turn)),
                park_calls: turned / 2,
                ..Drive::plain()
            };
            let ran = incarnation(&world, link, customize(&world, drive));
            let ending = ran.ending.expect("each park ends its incarnation");
            let ended = format!("{:?}", ending.exit);
            assert!(ending.exit.parks() && ended.contains(exit), "{ended}");
            assert_eq!(turns.borrow().len(), turned as usize, "{exit}");
            assert!(turns.borrow().iter().all(|turn| turn.healthy), "{exit}");
            let ticket = BTreeMap::from([("producer-missing".to_owned(), ("ticket", 3))]);
            assert_eq!(fired(&turns), ticket, "{exit}: the host's own rows");
            let mut config = config_of(1);
            config.detach_settle_us = settle_s * 1_000_000;
            let zone = zoned(&turns, &world.store, config.validate().unwrap());
            let at = zone.warmed + bound_ticks;
            let fires = |to: usize| fired_on_parts("shard-unserved", &zone.parts[..to]);
            assert_eq!((fires(at), fires(at + 1)), (0, 1), "{exit}: at {at}");
            assert_eq!(fires(zone.parts.len()), 1, "{exit}");
            let row = crate::failover::report::alarm_tests::row(&catalog(), "shard-unserved");
            assert_eq!(row["severity"], "page");
            for row in &zone.rows[zone.warmed..] {
                assert_eq!(row.blocker, Some(Blocker::ForeignVolume), "{exit}: {row:?}");
            }
            let silent = zone.rows.last().unwrap().state == ShardState::StandbySilent;
            assert_eq!(silent, shard_now(&world.store).standby.is_some(), "{exit}");
        }
    }
}
