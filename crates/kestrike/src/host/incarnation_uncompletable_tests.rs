//! The park of a restart refused on a shard record that no host can complete on, read where its host's agent
//! and an operator read it. Each case but the control drives the refusal and the park through [`incarnate`] over
//! the warm volume,
//! whose shard record names a standby on another host. The cases of the host's health turn this host's agent in
//! each call of the park over the status the link's cell holds; that agent also waits as the standby of a second
//! shard whose owner falls silent, so its turns show whether the host can still be named for that shard. The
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
        let page_cap = FenceRefused::Fencing(FencingRefusal::PageCap);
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
        rewrite(store, |record| {
            let named = record.checkpoint.expect("the record names a checkpoint");
            match self {
                Self::Named => ShardRecord {
                    checkpoint: Some(NamedCheckpoint {
                        slot: slots,
                        capture: named.capture - 1,
                        ..named
                    }),
                    ..record
                },
                Self::PageCap => ShardRecord {
                    page_cap: restart::tests::below_the_empty_page(),
                    ..record
                },
            }
        });
    }

    /// Repairs this ground on the shard record of `store`, with the record's owner and its attempt count left as
    /// they stand: the page cap and the named checkpoint read again as the warm volume's record holds them. The
    /// repaired name is a later capture than the planted one, at the slot where the medium holds it: the host's
    /// store client reads the capture it last read under another slot as a checkpoint regression and fails the
    /// read, so no repair of the name keeps the capture.
    fn repair(self, store: &Shared) {
        let sound = shard_now(&World::warm(false).store);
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

/// The warm volume under a standby named on another host, with the defect of `ground` on its shard record.
fn uncompletable(ground: Ground) -> World {
    let world = World::warm(false);
    rewrite(&world.store, |record| ShardRecord {
        standby: Some(c_host()),
        ..record
    });
    ground.plant(&world.store);
    world
}

/// What this host's agent read behind each of its turns: the statuses it took of the link's cell, the host's
/// health bit, and whether the turn sent the waiting process a nomination of the second shard.
type Turns = Rc<RefCell<Vec<(Vec<Status>, bool, bool)>>>;

/// The `park` of a case that watches a process of `owned`'s owner through that host's agent, with what its turns
/// read. The agent holds a restart grace of two detector windows. It syncs `owned` and the record of a second
/// shard that names host 13 owner and this host standby, whose waiting process reports in the first turn, and
/// host 13 sends no heartbeat. The turns follow the windows of the detector: the first at time zero with the
/// sync, one at each of the next three window closes, a second at the third close with the SILENT votes of
/// probers 21 and 22 on every open probe round, and one a window later with their votes again, where a healthy
/// observer nominates its waiting process. Each turn takes the status the link's cell holds.
fn observing(link: &Link, owned: ShardRecord) -> (impl FnMut(), Turns) {
    let (own, h) = (owned.owner, watch_bounds().detect.h);
    let peers = [c_host(), host(13), host(21), host(22)];
    let mut agent = Agent::new(
        &HostGate::qualified(),
        (own, boot_of(own), 1_000),
        watch_bounds(),
        keys(own, &peers),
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
        let inputs = Turn {
            statuses: &statuses,
            probes: &slices(&votes),
            sync: first.then_some(Synced {
                records: &records,
                placement: &placement,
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
/// turn on. The host reads healthy behind every turn, and the agent nominates its waiting process for the second
/// shard, whose owner fell silent: the nomination is not declined for the observer's health. A park that
/// published nothing behind its `Starting` status would read silent past the grace, the host unhealthy, and the
/// nomination declined.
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
/// nowhere still reads unhealthy past the restart grace, and its agent nominates nobody. The owner's process
/// here is one that ended behind that status, over the same records, the same agent and the same six turns.
#[test]
fn control_an_owner_that_publishes_nothing_and_parks_nowhere_reads_its_host_unhealthy_past_the_grace()
 {
    let world = uncompletable(Ground::Named);
    let (link, holder) = (Link::default(), *inputs().holder());
    let starting = Status::idle(inputs().shard(), holder.volume, run(2), Phase::Starting);
    assert!(link.status.publish(starting), "the cell takes the status");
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
    assert_eq!(
        read_of(&read),
        (silent_past_the_grace, false),
        "{violation}"
    );
}

/// The rule of the two grounds reaches no other park with no served tenure: a restart parked on a record that
/// names suffixes and no checkpoint publishes nothing behind its `Starting` status, so its host reads
/// unhealthy past the restart grace and its agent nominates nobody. The case of a park behind a host-local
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
            standby: Some(c_host()),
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
    assert_eq!(read_of(&read), (silent_past_the_grace, false));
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
/// The cell holds the same parked status in each call of the park: the phase `parked`, the label `refused`, no
/// tenure, no target, and an entry of the role `owner` whose recovery part reads kind `restart`, outcome
/// `refused`, the check `named` with the next step `stop` or the check `coverage` with the next step `hold`, one
/// attempt and no age. The cell took the status, so none comes back unpublished. An agent that takes it seals
/// that entry alone, on which the alarm row `record-uncompletable` fires once, counts the owned role as produced,
/// since the process stands, and reads the host healthy.
#[test]
fn the_park_of_a_restart_refused_on_such_a_record_publishes_the_entry_of_its_refusal() {
    for ground in [Ground::Named, Ground::PageCap] {
        let (world, link) = (uncompletable(ground), Link::default());
        let found = RefCell::new(Vec::new());
        let mut take = || found.borrow_mut().push(link.status.take());
        let drive = Drive {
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
            "{ground:?}: the catalog's row fires once on the sealed entry, however many reports hold it"
        );
        assert_eq!(
            (missing, health),
            (Members::Known { used: 0, limit: 1 }, Some(Health::Healthy)),
            "{ground:?}: the entry of a process that stands credits its owned role"
        );
    }
}

/// Where a row of the case below repairs its record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repair {
    /// In the first call of the park, so the park's second role read returns the repaired record.
    InPark,
    /// In the caller's stop, so the park's first role read returns it.
    AtStop,
    /// In the caller's stop, where the link side also takes hold of the cell and keeps it, so the cell takes no
    /// publication of the park.
    AtStopHeld,
}

/// A record repaired at the same owner and epoch ends the park, and the next incarnation runs the restart. Each
/// row plants its grounds on the warm volume's record and repairs some of them, with the record's owner and
/// attempt count left as they stand: in the caller's stop, so the park's first role read returns the repaired
/// record, or in the first call of the park, so its second does. Where the repair leaves the record one that
/// both checks pass, that read ends the park `Rerun::RoleChanged`, with no call of the park where it is the
/// first: the park hands back no parked status and leaves none in the cell, and the next incarnation of the
/// volume runs the restart, which bumps, acquires its tenure and opens warm over the checkpoint the record
/// names. Where the link side holds the cell from the caller's stop on, the cell takes no publication of the
/// park: the park that ends on the repaired record still hands no status back, and the park that goes on to its
/// stop over a record with one ground left hands its parked status back unpublished. Where one ground still
/// stands, the park goes on to its stop and still publishes the status it began
/// with, which keeps the check its restart refused. The calls of the park read the cell and take nothing from
/// it, so a status the wake left there would still stand behind the incarnation; a cell the link side holds is
/// not read.
#[test]
fn a_record_repaired_at_the_same_owner_and_epoch_ends_the_park_and_the_next_incarnation_runs_the_restart()
 {
    use Ground::{Named, PageCap};
    use Repair::{AtStop, AtStopHeld, InPark};
    let changed = Exit::Rerun(Rerun::RoleChanged);
    // The grounds planted, the grounds repaired, where the repair runs, and how the park ends.
    let rows: [(&[Ground], &[Ground], Repair, &Exit); 8] = [
        (&[Named], &[Named], InPark, &changed),
        (&[PageCap], &[PageCap], InPark, &changed),
        (&[Named], &[Named], AtStop, &changed),
        (&[PageCap], &[PageCap], AtStop, &changed),
        (&[Named], &[Named], AtStopHeld, &changed),
        (&[Named, PageCap], &[Named], InPark, &Exit::Stopped),
        (&[Named, PageCap], &[PageCap], InPark, &Exit::Stopped),
        (&[Named, PageCap], &[Named], AtStopHeld, &Exit::Stopped),
    ];
    for (planted, repaired, when, left) in rows {
        let row = (planted, repaired, when);
        let (world, link) = (uncompletable(planted[0]), Rc::new(Link::default()));
        for ground in &planted[1..] {
            ground.plant(&world.store);
        }
        let before = shard_now(&world.store);
        // The host's watermark log, which the next incarnation's store client opens over as the first left it.
        let log = MemLog::default();
        let (behind, found) = (world.store.clone(), RefCell::new(Vec::new()));
        let held = when == AtStopHeld;
        let mut read = || {
            // A read of a cell the link side holds would wait on that hold, so such a call records nothing.
            found.borrow_mut().push(match held {
                true => None,
                false => *link.status.hold(),
            });
            if found.borrow().len() == 1 && when == InPark {
                repaired.iter().for_each(|ground| ground.repair(&behind));
            }
        };
        let (ahead, fixed, at_stop) = (world.store.clone(), repaired.to_vec(), Rc::clone(&link));
        let stopping = Box::new(move || {
            if when != InPark {
                fixed.iter().for_each(|ground| ground.repair(&ahead));
            }
            if held {
                std::mem::forget(at_stop.status.hold());
            }
        });
        let drive = Drive {
            log: log.clone(),
            stopping,
            park: &mut read,
            park_calls: 2,
            ..Drive::plain()
        };
        let ran = incarnation(&world, &link, drive);
        let ending = ran.ending.expect("a restart role runs its sequence");
        // A record with both defects is refused on its named checkpoint, whose check stands first.
        assert_eq!(ending.exit, planted[0].exit(), "{row:?}");
        assert_eq!(
            ending.left.as_ref(),
            Some(left),
            "{row:?}: how the park ends"
        );
        let after = shard_now(&world.store);
        assert_eq!(
            (after.owner, after.attempts, after.generation),
            (before.owner, before.attempts, before.generation),
            "{row:?}: the repair and the park leave the owner and the epoch as they stood"
        );
        let parked = Some(parked_on(planted[0]));
        let woken = *left == changed;
        let calls = match (woken, when) {
            (true, InPark) => 2,
            (true, _) => 0,
            (false, _) => 4,
        };
        assert_eq!(
            found.take(),
            vec![parked.filter(|_| !held); calls],
            "{row:?}: what each call of the park found in the cell"
        );
        assert_eq!(
            (link.status.take(), ending.unpublished.map(|status| *status)),
            (
                parked.filter(|_| !woken && !held),
                parked.filter(|_| !woken && held)
            ),
            "{row:?}: the status the cell holds behind the park, and the status that comes back unpublished"
        );
        if !woken || held {
            continue;
        }
        let drive = Drive {
            run: run(3),
            log,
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
}

/// The park over such a record judges no role read for another shard's name: it keeps the status of its refusal
/// where the name comes and goes, and its wake reads no pair that carries the name. The name lands on the
/// volume's record in the caller's stop, between the refusal and the park's first role read, so that read returns
/// it. Each call of the park finds the refusal's status in the cell, with its entry, under the name and behind
/// it. While the name stays the park goes on to its stop, also where the shard record is repaired meanwhile: a
/// pair that carries the name reads as a retired role, which is no read of the restart role over a record both
/// checks pass. Where the name leaves over the record as it was refused the park goes on as well. Where the name
/// leaves and the record is repaired, the park's next role read ends it `Rerun::RoleChanged` and the park hands
/// back no status.
#[test]
fn the_park_over_such_a_record_keeps_the_status_of_its_refusal_under_another_shard_s_name() {
    let (shard, holder) = (inputs().shard(), *inputs().holder());
    let another = crate::net::ownership::Shard::new(shard.get() + 1).unwrap();
    let volume = Key::Volume(holder.volume);
    let changed = Exit::Rerun(Rerun::RoleChanged);
    let rows = [
        (Ground::Named, Name::Stays, &Exit::Stopped, 4),
        (Ground::PageCap, Name::Stays, &Exit::Stopped, 4),
        (Ground::Named, Name::Leaves, &Exit::Stopped, 4),
        (Ground::PageCap, Name::Leaves, &Exit::Stopped, 4),
        (Ground::Named, Name::StaysOverRepair, &Exit::Stopped, 4),
        (Ground::PageCap, Name::StaysOverRepair, &Exit::Stopped, 4),
        (Ground::Named, Name::LeavesOverRepair, &changed, 2),
        (Ground::PageCap, Name::LeavesOverRepair, &changed, 2),
    ];
    for (ground, name, left, calls) in rows {
        let row = (ground, name);
        let (world, link) = (uncompletable(ground), Rc::new(Link::default()));
        let item = world.store.0.borrow().current(&volume).cloned().unwrap();
        let original = VolumeRecord::decode(&item.value).unwrap().shard;
        assert_ne!(original, Some(another), "{row:?}: premise");
        let (at_stop, lands) = (Rc::clone(&link), world.store.clone());
        let stopping = Box::new(move || {
            let _ = at_stop.status.take();
            name_lands(&lands, holder.volume, another);
        });
        let (behind, found) = (world.store.clone(), RefCell::new(Vec::new()));
        let mut take = || {
            found.borrow_mut().push(link.status.take());
            if found.borrow().len() > 1 {
                return;
            }
            if matches!(name, Name::StaysOverRepair | Name::LeavesOverRepair) {
                ground.repair(&behind);
            }
            if matches!(name, Name::Leaves | Name::LeavesOverRepair) {
                let leaves = |named| VolumeRecord {
                    shard: original,
                    ..named
                };
                crate::host::duties::tests::rewrite::<VolumeRecord>(&behind, volume, leaves);
            }
        };
        let drive = Drive {
            stopping,
            park: &mut take,
            park_calls: 2,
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
