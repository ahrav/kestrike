//! The park of a restart refused on a shard record that no host can complete on, read where its host's agent
//! reads it. Each case drives the refusal and the park through [`incarnate`] over the warm volume, whose shard
//! record names a standby on another host, and turns this host's agent in each call of the park over the status
//! the link's cell holds. The agent also waits as the standby of a second shard whose owner falls silent, so its
//! turns show whether the host can still be named for that shard.

use super::*;
use crate::failover::detect::tests::SILENT;
use crate::failover::records::{NamedCheckpoint, Record};
use crate::host::Inbound;
use crate::host::agent::tests::{answer, record as record_of, slices, status as status_of};
use crate::storage::page_coverage::{FenceRefused, FencingRefusal};

/// The two grounds on which a shard record is one that no host can complete on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ground {
    /// The record names a checkpoint at the volume layout's slot count, a slot the layout does not hold.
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
}

/// The warm volume under a standby named on another host, with the defect of `ground` on its shard record.
fn uncompletable(ground: Ground) -> World {
    let world = World::warm(false);
    let volume = Key::Volume(inputs().holder().volume);
    let item = world.store.0.borrow().current(&volume).cloned().unwrap();
    let slots = VolumeRecord::decode(&item.value).unwrap().layout.slots;
    rewrite(&world.store, |record| {
        let named = record
            .checkpoint
            .expect("the warm record names a checkpoint");
        let record = ShardRecord {
            standby: Some(c_host()),
            ..record
        };
        match ground {
            Ground::Named => ShardRecord {
                checkpoint: Some(NamedCheckpoint {
                    slot: slots,
                    ..named
                }),
                ..record
            },
            Ground::PageCap => ShardRecord {
                page_cap: restart::tests::below_the_empty_page(),
                ..record
            },
        }
    });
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
    assert_eq!(read_of(&read), (silent_past_the_grace, false));
}
