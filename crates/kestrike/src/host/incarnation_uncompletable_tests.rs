//! The park of a restart refused on a shard record that no host can complete on, read where its host's agent
//! and an operator read it. Each case but the control drives the refusal and the park through [`incarnate`] over
//! the warm volume,
//! whose shard record names a standby on another host. The cases of the host's health turn this host's agent in
//! each call of the park over the status the link's cell holds; that agent also waits as the standby of a second
//! shard whose owner falls silent, so its turns show the nomination for that shard beside the health bit. The
//! cases of the park's status, of its wake and of another shard's name beside it read the cell in each call of
//! the park, and the report an agent seals of what the cell held.

use super::early_end::{Sealed, early, final_of, turned};
use super::*;
use crate::failover::detect::tests::SILENT;
use crate::failover::records::{Ancestry, NamedCheckpoint, Record, Suffix};
use crate::failover::report::{
    Health, Members, Recovery as Part, RecoveryCheck, RecoveryNext, RecoveryOutcome, VolumeEntry,
};
use crate::host::Inbound;
use crate::host::agent::tests::{answer, record as record_of, slices, status as status_of};
use crate::storage::page_coverage::{FenceRefused, FencingRefusal};

/// The two grounds on which a shard record is one that no host can complete on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ground {
    /// The record names an earlier capture of its session at the volume layout's slot count, a slot the layout
    /// does not hold.
    Named,
    /// The record's page cap lies one byte below the encoded empty coverage page.
    PageCap,
}

impl Ground {
    /// The exit of a restart refused on this ground, which parks.
    fn exit(self) -> Exit {
        let page_cap = FenceRefused::Fencing(FencingRefusal::PageCap(
            crate::storage::page_coverage::SHORT_BY_ONE,
        ));
        Exit::Refused(Refusal::Restart(match self {
            Self::Named => restart::Check::Named,
            Self::PageCap => restart::Check::Coverage(page_cap),
        }))
    }

    /// The recovery part of a restart refused on this ground, as a report states it: the label of the refused
    /// check and its next step, a stop for the named checkpoint and a hold for the page cap, behind the one
    /// attempt of the incarnation, with no age.
    fn refused(self) -> Part {
        let (check, next) = match self {
            Self::Named => (RecoveryCheck::Named, RecoveryNext::Stop),
            Self::PageCap => (RecoveryCheck::Coverage, RecoveryNext::Hold),
        };
        Part {
            kind: Some(RecoveryKind::Restart),
            outcome: Some(RecoveryOutcome::Refused),
            check: Some(check),
            next: Some(next),
            store: None,
            attempts: Some(1),
            age_us: None,
        }
    }

    /// Plants this ground's defect on the shard record of `store`. The named checkpoint becomes the capture before
    /// the one the warm volume's record names, at the layout's slot count: the medium holds the record's own
    /// capture, which a repair can name as a later one.
    fn plant(self, store: &Shared) {
        let volume = Key::Volume(inputs().holder().volume);
        let item = store.0.borrow().current(&volume).cloned().unwrap();
        let slots = VolumeRecord::decode(&item.value).unwrap().layout.slots;
        rewrite(store, |record| match self {
            Self::Named => {
                let named = record.checkpoint.expect("the record names a checkpoint");
                ShardRecord {
                    checkpoint: Some(NamedCheckpoint {
                        slot: slots,
                        capture: named.capture - 1,
                        ..named
                    }),
                    ..record
                }
            }
            Self::PageCap => ShardRecord {
                page_cap: restart::tests::below_the_empty_page(),
                ..record
            },
        });
    }

    /// Repairs this ground on the shard record of `store`, with the record's owner and its attempt count left as
    /// they stand: the page cap and the named checkpoint read again as the store's first record of the shard
    /// holds them, the warm volume's own. The repaired name is a later capture than the planted one, at the slot
    /// where the medium holds it, so the parked process's store client, which holds the checkpoint it last read,
    /// reads the repaired record.
    fn repair(self, store: &Shared) {
        let sound = sound(store);
        rewrite(store, |record| match self {
            Self::Named => ShardRecord {
                checkpoint: sound.checkpoint,
                ..record
            },
            Self::PageCap => ShardRecord {
                page_cap: sound.page_cap,
                ..record
            },
        });
    }
}

/// The shard record the warm volume's store was seeded with, the first version it committed.
fn sound(store: &Shared) -> ShardRecord {
    let seed = store.0.borrow().versions(&Key::Shard(inputs().shard()))[0].clone();
    ShardRecord::decode(&seed.value).expect("the seeded shard record")
}

/// The warm volume, whose shard record names a standby on another host, with the defect of `ground` on that
/// record.
fn uncompletable(ground: Ground) -> World {
    let world = World::warm(false);
    let seeded = shard_now(&world.store);
    assert_eq!(
        (seeded, seeded.standby),
        (sound(&world.store), Some(c_host())),
        "premise: the store's first record is the warm volume's, with a standby on another host"
    );
    ground.plant(&world.store);
    world
}

/// The `Starting` status of run 2, which the incarnation publishes ahead of its role read.
fn starting() -> Status {
    Status::idle(
        inputs().shard(),
        inputs().holder().volume,
        run(2),
        Phase::Starting,
    )
}

/// What this host's agent read behind each of its turns: the statuses it took of the link's cell, the host's
/// health bit, and whether the turn sent the waiting process a nomination of the second shard.
type Turns = Rc<RefCell<Vec<(Vec<Status>, bool, bool)>>>;

/// The `park` of a case that watches a process of `owned`'s owner through that host's agent, with what its turns
/// read. The agent holds a restart grace of two detector windows. It syncs `owned` and the record of a second
/// shard that names host 13 owner and this host standby, whose waiting process reports in the first turn, and
/// host 13 sends no heartbeat. The turns follow the windows of the detector: the first at time zero with the
/// sync, one at each of the next three window closes, a second at the third close with the SILENT votes of
/// probers 21 and 22 on every open probe round, and one a window later with their votes again, where the
/// observer nominates its waiting process, whatever its own health bit reads. Each turn takes the status the
/// link's cell holds.
fn observing(link: &Link, owned: ShardRecord) -> (impl FnMut(), Turns) {
    let (own, h) = (owned.owner, watch_bounds().detect.h);
    let mut agent = Agent::new(
        (&HostGate::qualified(), &Source::INITIAL),
        (own, boot_of(own), 1_000),
        watch_bounds(),
        keys(own),
        reporting(own, STATUS_US),
    )
    .unwrap();
    agent.set_restart_grace(2 * h);
    let placement = [(own, 9), (c_host(), 1), (host(13), 1)]
        .into_iter()
        .chain([(host(21), 2), (host(22), 3)])
        .map(|(host, partition)| (host, Partition(partition)))
        .collect::<Vec<_>>();
    let second = owned.shard.get() + 1;
    let waited = record_of(second, 13, Some(own.get()));
    let waiting = status_of(second, Phase::Standby);
    let read = Turns::default();
    let (reading, mut turned, mut now) = (Rc::clone(&read), 0_u32, 0);
    let turn = move || {
        // The fifth turn stands at the time of the fourth, the third window's close, and brings the votes.
        if turned != 0 && turned != 4 {
            now += h;
        }
        let took: Vec<Status> = link.status.take().into_iter().collect();
        let first = turned == 0;
        let statuses: Vec<Status> = (took.iter().copied())
            .chain(first.then_some(waiting))
            .collect();
        let votes: Vec<Vec<u8>> = match turned >= 4 {
            true => (agent.watch().probes())
                .flat_map(|request| [21, 22].map(|prober| answer(request, prober, own, SILENT)))
                .collect(),
            false => Vec::new(),
        };
        let records = [owned, waited];
        let listed = directory(1, &placement);
        let inputs = Turn {
            statuses: &statuses,
            probes: &slices(&votes),
            sync: first.then_some(Synced {
                records: &records,
                directory: &listed,
            }),
            clock: clock(now),
            ..Turn::NONE
        };
        let out = agent.turn(now, inputs);
        assert!(
            out.refused.is_empty(),
            "the agent refused {:?} of its turn",
            out.refused
        );
        let nominated = (out.messages.iter())
            .any(|(to, sent)| *to == waiting.volume && matches!(sent, Inbound::Nominate(_)));
        (reading.borrow_mut()).push((took, agent.healthy(now), nominated));
        turned += 1;
    };
    (turn, read)
}

/// The health bit behind each of the six turns, and whether any of them sent the nomination.
fn read_of(read: &Turns) -> ([bool; 6], bool) {
    let read = read.borrow();
    let bits: Vec<bool> = read.iter().map(|(_, healthy, _)| *healthy).collect();
    let nominated = read.iter().any(|(.., nominated)| *nominated);
    (bits.try_into().expect("six turns"), nominated)
}

/// A restart parked ahead of a served tenure on a record that no host can complete on is a refusal its host
/// knows, and no failure of the host. On each of the two grounds the restart refuses and parks with a standby
/// named on another host, and the agent turns in each call of the park, past its restart grace from the fourth
/// turn on. The park's status reaches the agent in each call of the park, so the host reads healthy behind every
/// turn, and the agent nominates its waiting process for the second
/// shard, whose owner fell silent. A park that
/// published nothing behind its `Starting` status would read silent past the grace and its host unhealthy, as the
/// control below reads; the nomination goes out either way, since the observer's own health bit bars none.
#[test]
fn a_restart_parked_on_a_record_no_host_can_complete_on_leaves_its_host_healthy_and_nameable_past_the_grace()
 {
    let read = [Ground::Named, Ground::PageCap].map(|ground| {
        let world = uncompletable(ground);
        let link = Link::default();
        let (mut turn, read) = observing(&link, shard_now(&world.store));
        let drive = Drive {
            park: &mut turn,
            park_calls: 3,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(
            (ending.exit, ending.left),
            (ground.exit(), Some(Exit::Stopped)),
            "{ground:?}: the restart refuses on its ground and parks to its stop"
        );
        (ground, read_of(&read))
    });
    let healthy_and_named = ([true; 6], true);
    assert_eq!(
        read,
        [
            (Ground::Named, healthy_and_named),
            (Ground::PageCap, healthy_and_named)
        ],
        "the health bit behind each turn, and whether the waiting process was nominated for the second shard"
    );
}

/// The control of the case above: a host whose owner publishes nothing behind its `Starting` status and parks
/// nowhere still reads unhealthy past the restart grace. Its agent nominates its waiting process all the same:
/// the observer's own health bit bars no nomination, so the bit is what this control holds. The case runs no owner:
/// it models one that ended behind that status by the one `Starting` status in the cell and five turns that find
/// none, over the same records, the same agent and the same six turns.
#[test]
fn control_an_owner_that_publishes_nothing_and_parks_nowhere_reads_its_host_unhealthy_past_the_grace()
 {
    let world = uncompletable(Ground::Named);
    let link = Link::default();
    assert!(link.status.publish(starting()), "the cell takes the status");
    let (mut turn, read) = observing(&link, shard_now(&world.store));
    for _ in 0..6 {
        turn();
    }
    let took: Vec<_> = read.borrow().iter().map(|(took, ..)| took.len()).collect();
    assert_eq!(
        took,
        [1, 0, 0, 0, 0, 0],
        "the agent took the Starting status alone"
    );
    let silent_past_the_grace = [true, true, true, false, false, false];
    let violation = "a host whose owner publishes nothing and parks nowhere reads unhealthy past the restart grace";
    assert_eq!(read_of(&read), (silent_past_the_grace, true), "{violation}");
}

/// The rule of the two grounds reaches no other park with no served tenure: a restart parked on a record that
/// names suffixes and no checkpoint publishes nothing behind its `Starting` status, so its host reads
/// unhealthy past the restart grace. Its agent nominates its waiting process all the same, since the observer's
/// own health bit bars no nomination. The case of a park behind a host-local
/// refusal, which reads the
/// same, stands with the driver's cases.
#[test]
fn a_restart_parked_on_a_suffix_only_record_still_reads_its_host_unhealthy_past_the_grace() {
    let world = World::warm(false);
    rewrite(&world.store, |record| {
        let named = record.checkpoint.expect("the record names a checkpoint");
        let suffix = Suffix {
            session: named.session,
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
    let link = Link::default();
    let (mut turn, read) = observing(&link, shard_now(&world.store));
    let drive = Drive {
        park: &mut turn,
        park_calls: 3,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    let suffix_only = Exit::Refused(Refusal::Restart(restart::Check::SuffixOnly));
    assert_eq!(
        (ending.exit, ending.left),
        (suffix_only, Some(Exit::Stopped))
    );
    let phases: Vec<Vec<Phase>> = (read.borrow().iter())
        .map(|(took, ..)| took.iter().map(|status| status.phase).collect())
        .collect();
    let starting_alone = [
        vec![Phase::Starting],
        vec![],
        vec![],
        vec![],
        vec![],
        vec![],
    ];
    assert_eq!(phases, starting_alone, "the park publishes nothing");
    let silent_past_the_grace = [true, true, true, false, false, false];
    assert_eq!(read_of(&read), (silent_past_the_grace, true));
}

/// The parked status of run 2 for a restart refused on `ground`: the park's phase, the label `refused`, no
/// tenure and no target, and an entry that
/// holds the role `Owner`, the same phase and label and the refusal's recovery part, with every other field
/// absent or unavailable.
fn parked_on(ground: Ground) -> Status {
    let entry = VolumeEntry {
        recovery: ground.refused(),
        ..early(Phase::Parked, Label::Refused)
    };
    final_of(entry, None)
}

/// The park of a restart refused on either ground publishes the entry of its refusal, and a report seals it.
/// The caller's stop finds the run's `Starting` status in the cell, so no parked status stands there ahead of
/// the stop. The cell holds the same parked status in each call of the park: the phase `parked`, the label
/// `refused`, no
/// tenure, no target, and an entry of the role `owner` whose recovery part reads kind `restart`, outcome
/// `refused`, the check `named` with the next step `stop` or the check `coverage` with the next step `hold`, one
/// attempt and no age. The cell took the status, so none comes back unpublished. An agent that takes it seals
/// that entry alone, on which the alarm row `record-uncompletable` fires once, counts the owned role as produced,
/// since the process stands, and reads the host healthy. Behind a stop that is not proven no park runs: the
/// incarnation hands back no parked status and the cell still holds `Starting`.
#[test]
fn the_park_of_a_restart_refused_on_such_a_record_publishes_the_entry_of_its_refusal() {
    for ground in [Ground::Named, Ground::PageCap] {
        let (world, link) = (uncompletable(ground), Rc::new(Link::default()));
        let (at_stop, stood) = (Rc::clone(&link), Rc::new(Cell::new(None)));
        let stopped = Rc::clone(&stood);
        let found = RefCell::new(Vec::new());
        let mut take = || found.borrow_mut().push(link.status.take());
        let drive = Drive {
            stopping: Box::new(move || stopped.set(*at_stop.status.hold())),
            park: &mut take,
            park_calls: 2,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(
            (ending.exit, ending.left),
            (ground.exit(), Some(Exit::Stopped)),
            "{ground:?}"
        );
        assert_eq!(
            stood.get(),
            Some(starting()),
            "{ground:?}: what the caller's stop found in the cell"
        );
        let parked = parked_on(ground);
        assert_eq!(
            found.take(),
            [Some(parked); 4],
            "{ground:?}: what each call of the park found in the cell"
        );
        assert!(
            ending.unpublished.is_none(),
            "{ground:?}: the cell took the parked status"
        );
        let (mut agent, placement) = agent_of(&world);
        let agent = (&mut agent, &placement[..]);
        let Sealed {
            entries,
            missing,
            health,
        } = turned(agent, &world.store, STATUS_US, &[parked]);
        assert_eq!(entries, [parked.entry.unwrap()], "{ground:?}");
        assert_eq!(
            crate::failover::report::alarm_tests::fired_on_entries(
                "record-uncompletable",
                &[entries[0]; 3]
            ),
            1,
            "{ground:?}: the catalog's row fires once on the sealed entry over three reports that hold it"
        );
        assert_eq!(
            (missing, health),
            (Members::Known { used: 0, limit: 1 }, Some(Health::Healthy)),
            "{ground:?}: the entry of a process that stands credits its owned role"
        );

        let (world, link) = (uncompletable(ground), Link::default());
        let drive = Drive {
            unproven: true,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(
            (ending.exit, ending.left),
            (ground.exit(), None),
            "{ground:?}: no park behind a stop that is not proven"
        );
        assert!(
            !ran.events.contains(&"park"),
            "{ground:?}: {:?}",
            ran.events
        );
        assert_eq!(
            (ending.unpublished.map(|status| *status), link.status.take()),
            (None, Some(starting())),
            "{ground:?}: the status that comes back unpublished, and what the cell holds"
        );
    }
}

/// Where a row of the case below repairs its record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repair {
    /// In the first call of the park, so the park's second role read returns the repaired record.
    InPark,
    /// In the first call of the park, by one write that mends the page cap and raises the record's attempt count
    /// by one.
    InParkRaising,
    /// In the caller's stop, so the park's first role read returns it.
    AtStop,
    /// In the caller's stop, where the link side also takes hold of the cell and keeps it, so the cell takes no
    /// publication of the park.
    AtStopHeld,
}

/// A status a row of the case below expects in the link's cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// No status.
    Nothing,
    /// The run's `Starting` status.
    Starting,
    /// The parked status of the refusal.
    Parked,
}

/// What the cell of `link` holds: read through the link side's hold of the cell where `guard` keeps one, since a
/// second hold would wait on it, and through a hold of its own otherwise.
fn held_or_read<G>(guard: &RefCell<Option<G>>, link: &Link) -> Option<Status>
where
    G: std::ops::Deref<Target = Option<Status>>,
{
    match guard.borrow().as_ref() {
        Some(held) => **held,
        None => *link.status.hold(),
    }
}

/// One row of the case below: what it plants and repairs, and what it expects.
#[derive(Debug)]
struct Repaired {
    /// The grounds planted. The restart refuses the first: of both, the named checkpoint, whose check stands
    /// first.
    planted: &'static [Ground],
    /// The grounds the repair mends.
    mended: &'static [Ground],
    when: Repair,
    /// How the park ends.
    left: Exit,
    /// The calls of the park, and what each finds in the cell.
    calls: (usize, Holds),
    /// What the cell holds behind the park.
    cell: Holds,
    /// Whether the parked status comes back unpublished.
    handed_back: bool,
}

/// A record repaired at the same owner and epoch ends the park, and the next incarnation runs the restart. Each
/// row plants its grounds on the warm volume's record and repairs some of them, with the record's owner
/// left as it stands: in the caller's stop, so the park's first role read returns the repaired
/// record, or in the first call of the park, so its second does. The caller's stop finds the run's `Starting`
/// status in the cell in every row. Where the repair leaves the record one that
/// both checks pass, that read ends the park `Rerun::RoleChanged`, with no call of the park where it is the
/// first: the park hands back no parked status and leaves none in the cell, and the next incarnation of the
/// volume runs the restart, which bumps, acquires its tenure and opens warm over the checkpoint the record
/// names. A rewrite of the page cap whose one write also raises the record's attempt count ends the park the
/// same way, since the
/// park compares no attempt count, and the next restart bumps from the raised count. Where the link side holds
/// the cell from the caller's stop on, the cell keeps `Starting` and takes no publication of the
/// park: the park that ends on the repaired record still hands no status back, and the park that goes on to its
/// stop over a record with one ground left hands its parked status back unpublished. Where one ground still
/// stands, the park goes on to its stop and still publishes the status it began
/// with, which keeps the check its restart refused. The calls of the park read the cell and take nothing from
/// it, so a status the wake left there would still stand behind the incarnation.
#[test]
fn a_record_repaired_at_the_same_owner_and_epoch_ends_the_park_and_the_next_incarnation_runs_the_restart()
 {
    use Ground::{Named, PageCap};
    use Repair::{AtStop, AtStopHeld, InPark, InParkRaising};
    let changed = Exit::Rerun(Rerun::RoleChanged);
    let row = |planted, mended, when, left: &Exit, calls, cell, handed_back| Repaired {
        planted,
        mended,
        when,
        left: left.clone(),
        calls,
        cell,
        handed_back,
    };
    let (nothing, parked, kept) = (Holds::Nothing, Holds::Parked, Holds::Starting);
    let rows = [
        row(
            &[Named],
            &[Named],
            InPark,
            &changed,
            (2, parked),
            nothing,
            false,
        ),
        row(
            &[PageCap],
            &[PageCap],
            InPark,
            &changed,
            (2, parked),
            nothing,
            false,
        ),
        row(
            &[PageCap],
            &[PageCap],
            InParkRaising,
            &changed,
            (2, parked),
            nothing,
            false,
        ),
        row(
            &[Named],
            &[Named],
            AtStop,
            &changed,
            (0, parked),
            nothing,
            false,
        ),
        row(
            &[PageCap],
            &[PageCap],
            AtStop,
            &changed,
            (0, parked),
            nothing,
            false,
        ),
        row(
            &[Named],
            &[Named],
            AtStopHeld,
            &changed,
            (0, kept),
            kept,
            false,
        ),
        row(
            &[Named, PageCap],
            &[Named],
            InPark,
            &Exit::Stopped,
            (4, parked),
            parked,
            false,
        ),
        row(
            &[Named, PageCap],
            &[PageCap],
            InPark,
            &Exit::Stopped,
            (4, parked),
            parked,
            false,
        ),
        row(
            &[Named, PageCap],
            &[Named],
            AtStopHeld,
            &Exit::Stopped,
            (4, kept),
            kept,
            true,
        ),
    ];
    for row in rows {
        let world = uncompletable(row.planted[0]);
        for ground in &row.planted[1..] {
            ground.plant(&world.store);
        }
        let before = shard_now(&world.store);
        let raised = u32::from(row.when == InParkRaising);
        // The host's watermark log, which the next incarnation's store client opens over as the first left it.
        let log = MemLog::default();
        // The link side's hold of the cell, which a row that holds it takes in the caller's stop and keeps.
        let link: &'static Link = Box::leak(Box::default());
        let guard = Rc::new(RefCell::new(None));
        let (behind, found, in_park) = (world.store.clone(), RefCell::new(Vec::new()), &guard);
        let mut read = || {
            found.borrow_mut().push(held_or_read(in_park, link));
            if found.borrow().len() > 1 {
                return;
            }
            match row.when {
                InPark => row.mended.iter().for_each(|ground| ground.repair(&behind)),
                InParkRaising => {
                    assert_eq!(
                        row.mended,
                        [PageCap],
                        "premise: the one write mends the cap"
                    );
                    let page_cap = sound(&behind).page_cap;
                    rewrite(&behind, |record| ShardRecord {
                        page_cap,
                        attempts: record.attempts + 1,
                        ..record
                    });
                }
                AtStop | AtStopHeld => {}
            }
        };
        let (ahead, when, mended) = (world.store.clone(), row.when, row.mended);
        let (stood, taken) = (Rc::new(Cell::new(None)), Rc::clone(&guard));
        let stopped = Rc::clone(&stood);
        let stopping = Box::new(move || {
            stopped.set(*link.status.hold());
            if matches!(when, AtStop | AtStopHeld) {
                mended.iter().for_each(|ground| ground.repair(&ahead));
            }
            if when == AtStopHeld {
                *taken.borrow_mut() = Some(link.status.hold());
            }
        });
        let drive = Drive {
            log: log.clone(),
            stopping,
            park: &mut read,
            park_calls: 2,
            ..Drive::plain()
        };
        let ran = incarnation(&world, link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(ending.exit, row.planted[0].exit(), "{row:?}");
        assert_eq!(
            ending.left,
            Some(row.left.clone()),
            "{row:?}: how the park ends"
        );
        assert_eq!(
            stood.get(),
            Some(starting()),
            "{row:?}: what the caller's stop found in the cell"
        );
        let after = shard_now(&world.store);
        assert_eq!(
            (after.owner, after.generation, after.attempts),
            (before.owner, before.generation, before.attempts + raised),
            "{row:?}: the owner and the generation as they stood, and the attempt count as the repair left it"
        );
        let status = |holds| match holds {
            Holds::Nothing => None,
            Holds::Starting => Some(starting()),
            Holds::Parked => Some(parked_on(row.planted[0])),
        };
        let (calls, each) = row.calls;
        assert_eq!(
            found.take(),
            vec![status(each); calls],
            "{row:?}: what each call of the park found in the cell"
        );
        assert_eq!(
            (
                held_or_read(&guard, link),
                ending.unpublished.map(|status| *status)
            ),
            (
                status(row.cell),
                status(Holds::Parked).filter(|_| row.handed_back)
            ),
            "{row:?}: the status the cell holds behind the park, and the status that comes back unpublished"
        );
        if row.left != changed || row.when == AtStopHeld {
            continue;
        }
        let drive = Drive {
            run: run(3),
            log,
            ..Drive::plain()
        };
        let next = incarnation(&world, link, drive);
        let ending = next.ending.expect("a restart role runs its sequence");
        let recovery = next.status.recovery(0);
        assert_eq!(
            (
                shard_now(&world.store).attempts,
                recovery.kind,
                recovery.outcome
            ),
            (
                before.attempts + raised + 1,
                Some(RecoveryKind::Restart),
                Some(RecoveryOutcome::Completed)
            ),
            "{row:?}: the next incarnation's restart bumps and acquires its tenure"
        );
        assert!(
            matches!(ending.open, Opening::Warm(..)) && ending.exit == Exit::Stopped,
            "{row:?}: the open ended {:?} and the incarnation {:?}",
            ending.open,
            ending.exit
        );
    }
}

/// What becomes of another shard's name on the volume's record in one row of the case below, behind its landing
/// in the caller's stop, and of the shard record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Name {
    /// The name stays for the park's life.
    Stays,
    /// The name leaves in the first call of the park, over the shard record as it was refused.
    Leaves,
    /// The name stays, and the shard record is repaired in the first call of the park.
    StaysOverRepair,
    /// The name leaves in the first call of the park, and the shard record is repaired in that call.
    LeavesOverRepair,
    /// The shard record is repaired in the first call of the park, so the park's second role read returns the
    /// repaired record under the name, and the name leaves in the third call, a view period later.
    LeavesBehindRepair,
}

/// The park over such a record judges no role read for another shard's name: it keeps the status of its refusal
/// where the name comes and goes, and its wake reads no pair that carries the name. The name lands on the
/// volume's record in the caller's stop, between the refusal and the park's first role read, so that read returns
/// it; the stop finds the run's `Starting` status in the cell. Each call of the park finds the refusal's status
/// in the cell, with its entry, under the name and behind
/// it. While the name stays the park goes on to its stop, also where the shard record is repaired meanwhile: a
/// pair that carries the name reads as a retired role, which is no read of the restart role over a record both
/// checks pass. Where the name leaves over the record as it was refused the park goes on as well. Where the name
/// leaves and the record is repaired, the park's next role read ends it `Rerun::RoleChanged` and the park hands
/// back no status: in the call that repairs the record, or a view period behind a role read that returned the
/// repaired record under the name, so the park judges an unchanged shard record again at each read.
#[test]
fn the_park_over_such_a_record_keeps_the_status_of_its_refusal_under_another_shard_s_name() {
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let volume = Key::Volume(holder.volume);
    let changed = Exit::Rerun(Rerun::RoleChanged);
    // The ground, what becomes of the name, how the park ends over three view periods of two calls each, and the
    // calls of the park.
    let rows = [
        (Ground::Named, Name::Stays, &Exit::Stopped, 6),
        (Ground::PageCap, Name::Stays, &Exit::Stopped, 6),
        (Ground::Named, Name::Leaves, &Exit::Stopped, 6),
        (Ground::PageCap, Name::Leaves, &Exit::Stopped, 6),
        (Ground::Named, Name::StaysOverRepair, &Exit::Stopped, 6),
        (Ground::PageCap, Name::StaysOverRepair, &Exit::Stopped, 6),
        (Ground::Named, Name::LeavesOverRepair, &changed, 2),
        (Ground::PageCap, Name::LeavesOverRepair, &changed, 2),
        (Ground::Named, Name::LeavesBehindRepair, &changed, 4),
        (Ground::PageCap, Name::LeavesBehindRepair, &changed, 4),
    ];
    for (ground, name, left, calls) in rows {
        let row = (ground, name);
        let (world, link) = (uncompletable(ground), Rc::new(Link::default()));
        let item = world.store.0.borrow().current(&volume).cloned().unwrap();
        let original = VolumeRecord::decode(&item.value).unwrap().shard;
        assert_ne!(original, Some(another), "{row:?}: premise");
        let (at_stop, lands) = (Rc::clone(&link), world.store.clone());
        let stood = Rc::new(Cell::new(None));
        let stopped = Rc::clone(&stood);
        let stopping = Box::new(move || {
            stopped.set(at_stop.status.take());
            name_lands(&lands, holder.volume, another);
        });
        let (behind, found) = (world.store.clone(), RefCell::new(Vec::new()));
        let mut take = || {
            found.borrow_mut().push(link.status.take());
            let call = found.borrow().len();
            let mends = matches!(
                name,
                Name::StaysOverRepair | Name::LeavesOverRepair | Name::LeavesBehindRepair
            );
            if call == 1 && mends {
                ground.repair(&behind);
            }
            let leaves = match name {
                Name::Leaves | Name::LeavesOverRepair => call == 1,
                Name::LeavesBehindRepair => call == 3,
                Name::Stays | Name::StaysOverRepair => false,
            };
            if leaves {
                let unnamed = |named| VolumeRecord {
                    shard: original,
                    ..named
                };
                crate::host::duties::tests::rewrite::<VolumeRecord>(&behind, volume, unnamed);
            }
        };
        let drive = Drive {
            stopping,
            park: &mut take,
            park_calls: 2,
            park_periods: 3,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert_eq!(ending.exit, ground.exit(), "{row:?}");
        assert_eq!(
            ending.left.as_ref(),
            Some(left),
            "{row:?}: how the park ends"
        );
        assert_eq!(
            stood.get(),
            Some(starting()),
            "{row:?}: what the caller's stop took of the cell"
        );
        assert_eq!(
            found.take(),
            vec![Some(parked_on(ground)); calls],
            "{row:?}: what each call of the park found in the cell"
        );
        assert!(
            ending.unpublished.is_none() && link.status.take().is_none(),
            "{row:?}: no status comes back unpublished, and the cell holds none behind the park"
        );
    }
}

#[test]
fn a_rewrite_that_keeps_the_capture_ends_the_park_through_its_record_read_and_the_next_incarnation_refuses_it_too()
 {
    let world = World::warm(false);
    let volume = Key::Volume(inputs().holder().volume);
    let item = world.store.0.borrow().current(&volume).cloned().unwrap();
    let slots = VolumeRecord::decode(&item.value).unwrap().layout.slots;
    rewrite(&world.store, |record| {
        let named = record.checkpoint.expect("the record names a checkpoint");
        ShardRecord {
            checkpoint: Some(NamedCheckpoint {
                slot: slots,
                ..named
            }),
            ..record
        }
    });
    let before = shard_now(&world.store);
    let (link, log) = (Link::default(), MemLog::default());
    let (behind, found) = (world.store.clone(), RefCell::new(Vec::new()));
    let mut read = || {
        found.borrow_mut().push(*link.status.hold());
        if found.borrow().len() == 1 {
            Ground::Named.repair(&behind);
        }
    };
    let drive = Drive {
        log: log.clone(),
        park: &mut read,
        park_calls: 2,
        ..Drive::plain()
    };
    let ran = incarnation(&world, &link, drive);
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(
        (ending.exit, ending.left),
        (Ground::Named.exit(), Some(Exit::Rerun(Rerun::Records))),
        "the park ends at the role read its client refuses"
    );
    let parked = Some(parked_on(Ground::Named));
    assert_eq!(
        found.take(),
        [parked; 2],
        "what each call of the park found in the cell"
    );
    assert_eq!(
        (
            *link.status.hold(),
            ending.unpublished.map(|status| *status)
        ),
        (parked, None),
        "the status the cell holds behind the park, and the status that comes back unpublished"
    );
    let drive = Drive {
        run: run(3),
        log: log.clone(),
        ..Drive::plain()
    };
    let next = incarnation(&world, &link, drive);
    let ending = next.ending.expect("a restart role runs its sequence");
    let recovery = next.status.recovery(0);
    assert_eq!(
        (
            shard_now(&world.store).attempts,
            recovery.kind,
            recovery.outcome
        ),
        (before.attempts, None, None),
        "the next incarnation, over the log that holds the observation: no bump and no recovery"
    );
    assert!(
        matches!(ending.open, Opening::Refused(..)) && ending.exit == Exit::Rerun(Rerun::Records),
        "the open ended {:?} and the incarnation {:?}",
        ending.open,
        ending.exit
    );
    let mut bare = log.clone();
    crate::storage::store::WatermarkLog::record(&mut bare, &log.held().unobserved()).unwrap();
    let drive = Drive {
        run: run(3),
        log: bare,
        ..Drive::plain()
    };
    let next = incarnation(&world, &link, drive);
    let ending = next.ending.expect("a restart role runs its sequence");
    let recovery = next.status.recovery(0);
    assert_eq!(
        (
            shard_now(&world.store).attempts,
            recovery.kind,
            recovery.outcome
        ),
        (
            before.attempts + 1,
            Some(RecoveryKind::Restart),
            Some(RecoveryOutcome::Completed)
        ),
        "an incarnation over the same marks with no observation: its restart bumps and acquires its tenure"
    );
    assert!(
        matches!(ending.open, Opening::Warm(..)) && ending.exit == Exit::Stopped,
        "the open ended {:?} and the incarnation {:?}",
        ending.open,
        ending.exit
    );
}

/// The wake belongs to the park that began on the status of a restart's refusal, and to no other park whose
/// exit reads the same. A warm owner serves over a sound record, and the caller's hook ends its first serving
/// turn with the exit of either refusal. The park behind that tenure publishes the tenure's ending status as its
/// parked status, with the exit's label and the turn's entry, which holds the tenure and whose recovery part is
/// the completed restart's,
/// and stays to its stop over two view periods: its role reads return the restart role over a record that
/// passes both checks, which would end a park of the refusal and must not end this one.
#[test]
fn a_served_tenure_ended_with_either_refusal_parks_on_its_ending_status_and_takes_no_wake() {
    let read = [Ground::Named, Ground::PageCap].map(|ground| {
        let (world, link) = (World::warm(false), Link::default());
        let found = RefCell::new(Vec::new());
        let mut take = || found.borrow_mut().push(link.status.take());
        let drive = Drive {
            exit: Some(ground.exit()),
            entered: true,
            park: &mut take,
            park_calls: 2,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        assert!(
            matches!(ending.open, Opening::Warm(..)) && ending.exit == ground.exit(),
            "{ground:?}: the tenure opened {:?} and ended {:?}",
            ending.open,
            ending.exit
        );
        assert!(ending.unpublished.is_none(), "{ground:?}");
        let found: Vec<_> = (found.take().into_iter())
            .map(|status| {
                let status = status.expect("each call of the park finds a status in the cell");
                let entry = status
                    .entry
                    .expect("the tenure's ending status keeps its entry");
                let part = entry.recovery;
                (
                    (status.phase, status.ended),
                    entry.tenure.is_some(),
                    (part.outcome, part.check),
                )
            })
            .collect();
        (ground, ending.left, found)
    });
    let ending_status = (
        (Phase::Parked, Some(Label::Refused)),
        true,
        (Some(RecoveryOutcome::Completed), None),
    );
    let stays = |ground| (ground, Some(Exit::Stopped), vec![ending_status; 4]);
    assert_eq!(
        read,
        [stays(Ground::Named), stays(Ground::PageCap)],
        "how each park ended, and what each of its calls found in the cell"
    );
}

/// The wake on a repaired record belongs to the park of a restart that ended on one of the two checks of a record
/// no host can complete on, and to no restart that read such a record and ended on another check. The warm
/// volume's record holds a page cap below the empty coverage page, and the host-local record retains a refusal:
/// the restart reads that marker ahead of the two checks, so it ends with a request to retire at the
/// `(g, owner, E)` its role read returned, with no bump and no reservation command, and not on the page cap. The
/// incarnation hands the request to the caller's intake once, behind the stop: the refusal's check `local`, no
/// store class, the next step `flip` and the label `retire`; the intake refuses, so the same value comes back
/// unreceived. The caller's stop mends the page cap, so the park's first role read returns the restart role over
/// a record both checks pass, the read that ends a park of the page cap's refusal. This park began on no status
/// of that refusal and takes no wake of it: its first call takes the run's `Starting` status, its second finds
/// the cell empty, and it stays to its stop. The control is the same record with no retained refusal: its restart
/// refuses on the page cap, its intake is never called, and its park ends at the read of the mended record.
#[test]
fn a_restart_that_asks_to_retire_over_such_a_record_takes_no_wake_of_its_repair() {
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    for retained in [true, false] {
        let (world, link) = (uncompletable(Ground::PageCap), Rc::new(Link::default()));
        let before = shard_now(&world.store);
        let read = Target::of(&before);
        let mut local = world.local();
        local.refused = retained;
        let taken = Rc::new(RefCell::new(Vec::new()));
        let (handed, mends) = (Rc::clone(&taken), world.store.clone());
        let found = RefCell::new(Vec::new());
        let mut take = || found.borrow_mut().push(link.status.take());
        let drive = Drive {
            records: Some(local),
            stopping: Box::new(move || Ground::PageCap.repair(&mends)),
            intake: Box::new(move |retiring| {
                handed.borrow_mut().push(retiring);
                false
            }),
            park: &mut take,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        let after = shard_now(&world.store);
        assert_eq!(
            (Target::of(&after), after.page_cap),
            (read, sound(&world.store).page_cap),
            "retained {retained}: the record's (g, owner, E) as the role read returned it, and the cap as the \
             stop mended it"
        );
        assert!(
            commands(&world.registry).is_empty(),
            "retained {retained}: no reservation command"
        );
        if !retained {
            assert_eq!(
                (ending.exit, ending.left),
                (
                    Ground::PageCap.exit(),
                    Some(Exit::Rerun(Rerun::RoleChanged))
                ),
                "the control: a restart refused on the page cap parks on that refusal and ends at the repair"
            );
            assert_eq!(
                (taken.borrow().len(), ending.unreceived, found.take()),
                (0, None, vec![]),
                "the control: no request is handed over, and the park passes no period"
            );
            continue;
        }
        let retiring = Retiring {
            host: holder.host,
            volume: holder.volume,
            shard,
            run: run(2),
            target: read,
            observed: read,
            check: Some(RecoveryCheck::Local),
            store: None,
            next: Some(RecoveryNext::Flip),
            ended: Label::Retire,
        };
        assert_eq!(
            ending.exit,
            Exit::Retire(read),
            "the restart ends on its retained refusal, at the tenure it read"
        );
        assert_eq!(
            (&taken.borrow()[..], ending.unreceived.as_deref()),
            (&[retiring][..], Some(&retiring)),
            "the one request the intake was handed, and the request it refused"
        );
        assert_eq!(
            (found.take(), ending.left),
            (vec![Some(starting()), None], Some(Exit::Stopped)),
            "what each call of the park took of the cell, and how the park ended: on no read of the mended record"
        );
        assert!(
            ending.unpublished.is_none(),
            "no status comes back unpublished"
        );
    }
}
