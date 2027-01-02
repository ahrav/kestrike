//! A host that a designation names between the reads of its own attach's end and that end's volume write runs the
//! production takeover there.

use std::cell::RefCell;
use std::rc::Rc;

use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::Pair;
use crate::failover::identity::Exhid;
use crate::failover::records::{Host, ShardRecord, VolumeRecord};
use crate::failover::restart::{Driver, Failed};
use crate::failover::retire::Target;
use crate::failover::takeover::{Attachments, Check, Device, Refused, Takeover};
use crate::failover::zone_loop::config::WRITES_PER_TICK;
use crate::storage::LineagePreempt;
use crate::storage::store::sim::MemLog;
use crate::storage::store::{Client, Key};

use super::actuate::{Cell, owner, shard};
use super::confirmed_ends::planned_slot_end;
use super::takeover_detach::{local_of, restart_of};
use super::takeover_fence::{FRESH_US, TICKS, free_host, marked, nominated_tick, run};
use super::takeover_set::{attach, marked_owner};

/// The device of a takeover that refuses ahead of its first command.
struct Untouched;

impl Device for Untouched {
    fn start(&mut self) -> Result<(), Driver> {
        panic!("a device command of a takeover that its first step refuses")
    }
    fn ready(&mut self) -> Result<(), Failed> {
        unreachable!()
    }
    fn set_host_id(&mut self, _: Exhid) -> Result<(), Failed> {
        unreachable!()
    }
    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        unreachable!()
    }
    fn register(&mut self, _: Pair) -> Result<(), Failed> {
        unreachable!()
    }
    fn preempt(&mut self, _: LineagePreempt) -> Result<(), Failed> {
        unreachable!()
    }
}

type Seen = Rc<RefCell<Option<Refused>>>;

/// Arms the next write of shard 1's volume record: ahead of it a designation names `host`, whose entry is live, and
/// `host` runs its production takeover to its end. Returns the place its refusal goes to.
fn named_and_takes_over(cell: &Cell, host: Host) -> Seen {
    let (volume, pair) = (cell.shard(1).active, cell.volume(1).enrolled(host).unwrap());
    let (restart, local) = (restart_of(cell, host), local_of(host, volume, pair));
    let (store, listed) = (cell.store().clone(), cell.listed(1));
    let seen = Seen::default();
    let kept = Rc::clone(&seen);
    let crosses = move || {
        let mut peer = owner(&store);
        let read = peer.read::<ShardRecord>(Key::Shard(shard(1))).unwrap();
        let target = Target::of(read.value());
        peer.designate(&read, target, host).unwrap();
        let held = peer.read::<VolumeRecord>(Key::Volume(volume)).unwrap();
        assert_eq!(held.value().enrolled(host), Some(pair), "its entry is live");
        let witness = Revalidated {
            shard: shard(1),
            target,
            until_us: u64::MAX,
        };
        let shows = |_: &_| Ok(listed.clone());
        let takeover = Takeover::nominated(restart, &witness, 0, Attachments(&shows)).unwrap();
        let mut client = Client::open(store, MemLog::default()).unwrap();
        *kept.borrow_mut() = takeover.run(&mut client, &local, &mut Untouched).err();
    };
    *cell.hook.borrow_mut() = Some((Key::Volume(volume), Box::new(crosses)));
    seen
}

/// A takeover writes only behind the fence of every other host. Each end is crossed by a designation of its host,
/// which still reads its entry live and refuses `Unfenced` with no write: beside a live owner where the end is the
/// unfenced one of a lost host, and beside the nominated standby where it is the fenced one of a third host behind the
/// owner's mark. In the second the loop names the nominated standby again, and its fence is whole two settle times
/// behind the third host's detach.
#[test]
fn a_host_named_inside_the_end_of_its_attach_writes_no_takeover() {
    let unfenced = |seen: &Seen| {
        let refused = seen.borrow_mut().take().expect("the takeover refuses");
        assert_eq!((refused.check, refused.recovery), (Check::Unfenced, None));
    };
    for hosts in [2, 6] {
        let (mut cell, (ended, _), survey) = planned_slot_end(hosts, WRITES_PER_TICK);
        let (record, seen) = (cell.shard(1), named_and_takes_over(&cell, ended));
        cell.actuate(&survey);
        unfenced(&seen);
        assert!(cell.volume(1).ended(ended));
        let named = ShardRecord {
            standby: Some(ended),
            ..record
        };
        assert_eq!(cell.shard(1), named);
    }

    let (mut cell, former, standby) = marked_owner();
    let third = free_host(&cell, &[]);
    attach(&mut cell, third);
    let (record, seen) = (cell.shard(1), named_and_takes_over(&cell, third));
    nominated_tick(&mut cell, standby, FRESH_US);
    unfenced(&seen);
    assert!(cell.volume(1).ended(third));
    assert_eq!(cell.shard(1).standby, Some(third));
    let whole = |cell: &Cell| cell.volume(1).fenced_beside(standby).is_ok();
    let seen = run(&mut cell, Some(standby), TICKS, whole);
    assert_eq!((seen.len(), whole(&cell)), (64, true));
    assert_eq!(cell.shard(1), record);
    assert!(marked(&cell.volume(1), former));
}
