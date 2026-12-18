//! `Plane` lets a host's commands reach the volume only while the zone double's listing shows its instance, and
//! shares the volume's reservation table with the other host controllers.

use std::cell::RefCell;

use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::{Pair, Registrant};
use crate::failover::identity::Exhid;
use crate::failover::poll::{Holder, Reads, Verdict as Poll, poll};
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::{EventKind, Host, VolumeId};
use crate::failover::restart::tests::Stored;
use crate::failover::restart::{Driver, Failed, Restart, Restarted};
use crate::failover::retire::Target;
use crate::failover::takeover::{self, Refused, Takeover};
use crate::storage::page_coverage::{Interval, Progress};
use crate::storage::store::Client;
use crate::storage::store::sim::MemLog;
use crate::storage::{CacheVersion, LineagePreempt};

use super::actuate::{Cell, shard};
use super::directory::instance;
use super::takeover_fence::nominating;

const TICKS: usize = 400;

const VERSION: CacheVersion = CacheVersion(1);

pub(super) struct Table {
    pub(super) entries: Vec<Registrant>,
    pub(super) rtype: u8,
}

fn lists(cell: &Cell, volume: VolumeId, host: Host) -> bool {
    let rows = cell.fixture.world.volumes.iter();
    let mut rows = rows.filter(|row| row.volume == volume);
    let instance = instance(host.get());
    rows.any(|row| row.attachments.iter().any(|id| id == instance.as_str()))
}

/// Whether the device accepts a medium command of `host` under `pair`: the listing shows its instance, and the
/// table either has `rtype == 0` or every entry marked `holder` has the supplied `pair`.
fn lands(cell: &Cell, table: &Table, volume: VolumeId, (host, pair): (Host, Pair)) -> bool {
    let mut holders = table.entries.iter().filter(|entry| entry.holder);
    let admitted = table.rtype == 0 || holders.all(|entry| entry.pair == pair);
    lists(cell, volume, host) && admitted
}

struct Plane<'a> {
    cell: &'a Cell,
    table: &'a RefCell<Table>,
    volume: VolumeId,
    host: Host,
    own: Pair,
    exhid: Option<Exhid>,
}

impl Plane<'_> {
    fn command(&self) -> Result<(), Failed> {
        match lists(self.cell, self.volume, self.host) {
            true => Ok(()),
            false => Err(Failed(None)),
        }
    }
}

impl takeover::Device for Plane<'_> {
    fn start(&mut self) -> Result<(), Driver> {
        self.command().map_err(|_| Driver::LiveQueues)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command()
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.command()?;
        self.exhid = Some(exhid);
        Ok(())
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.command()?;
        let table = self.table.borrow();
        Ok(crate::storage::gate_fixture::encode_report(
            table.rtype,
            &table.entries,
        ))
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.command()?;
        let mut table = self.table.borrow_mut();
        if table.entries.iter().all(|entry| entry.pair != own) {
            let cntlid = u16::try_from(table.entries.len() + 1).unwrap();
            let entry = crate::failover::fresh::tests::registrant(own, cntlid, false);
            table.entries.push(entry);
        }
        Ok(())
    }

    fn preempt(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.command()?;
        assert_eq!(preempt.pair(), self.own);
        let mut table = self.table.borrow_mut();
        let named = preempt.preempted();
        let own = self.own;
        table
            .entries
            .retain(|entry| entry.pair == own || entry.pair.key != named);
        for entry in &mut table.entries {
            entry.holder = entry.pair == own;
        }
        table.rtype = 2;
        Ok(())
    }
}

pub(super) fn local_of(host: Host, volume: VolumeId, pair: Pair) -> Stored {
    let bound = instance(host.get());
    let binding = Binding {
        instance: bound.as_str().to_owned(),
        volume: volume.as_str().to_owned(),
        attachment: format!("{}-attach", bound.as_str()),
    };
    let record = LocalRecord::fresh(binding, pair.key, || Some(pair.exhid.bytes()));
    Stored(Ok(record.unwrap()))
}

pub(super) fn take_over(
    cell: &Cell,
    table: &RefCell<Table>,
    (host, own): (Host, Pair),
    local: &Stored,
) -> Result<Restarted, Refused> {
    let record = cell.shard(1);
    let holder = Holder {
        volume: record.active,
        host,
        instance: instance(host.get()),
    };
    let restart = Restart {
        shard: shard(1),
        holder,
        bounds: *cell.bounds.bounds(),
        limits: crate::storage::gate_fixture::limits(),
        peers: &[],
        intervals: 4,
    };
    let witness = Revalidated {
        shard: shard(1),
        target: Target::of(&record),
        until_us: u64::MAX,
    };
    let mut device = Plane {
        cell,
        table,
        volume: record.active,
        host,
        own,
        exhid: None,
    };
    let mut client = Client::open(cell.store().clone(), MemLog::default()).unwrap();
    let takeover = Takeover::nominated(restart, &witness, 0).unwrap();
    takeover.run(&mut client, local, &mut device)
}

fn invalidate(cell: &Cell, done: Restarted) -> bool {
    let (_, _, _, mut fencing, _, _) = done.into_parts();
    let entry = ([0x1d; 32], Interval::new(VERSION, VERSION).unwrap());
    let mut client = Client::open(cell.store().clone(), MemLog::default()).unwrap();
    for _ in 0..3 {
        match fencing.cover_page(&mut client, &[entry]) {
            Ok(Progress::Done) => return true,
            Ok(Progress::Unresolved) => {}
            _ => return false,
        }
    }
    false
}

/// The successor C takes over only once the zone loop, at C's nomination, has detached the lost owner A and marked
/// it. After the test removes C's registration and releases the reservation, A's detachment still fences A's medium
/// command.
#[test]
fn a_released_reservation_leaves_the_predecessor_no_command_once_its_fence_detached_it() {
    let mut cell = Cell::new(6, 1);
    let enrolled = |cell: &Cell| {
        let named = cell.shard(1).standby;
        named.is_some_and(|named| cell.volume(1).enrolled(named).is_some())
    };
    cell.run_until(80, enrolled);
    let record = cell.shard(1);
    let (owner, standby, volume) = (record.owner, record.standby.unwrap(), record.active);
    let held = cell.volume(1);
    let (a_pair, c_pair) = (
        held.enrolled(owner).unwrap(),
        held.enrolled(standby).unwrap(),
    );
    let registrant = crate::failover::fresh::tests::registrant;
    let table = RefCell::new(Table {
        entries: vec![registrant(a_pair, 1, true), registrant(c_pair, 2, false)],
        rtype: 2,
    });
    let local = local_of(standby, volume, c_pair);
    let release = |table: &RefCell<Table>| {
        table
            .borrow_mut()
            .entries
            .retain(|entry| entry.pair != c_pair);
        table.borrow_mut().rtype = 0;
    };
    let probe = |cell: &Cell, done: Restarted| {
        let acknowledged = invalidate(cell, done);
        release(&table);
        (
            acknowledged,
            lands(cell, &table.borrow(), volume, (owner, a_pair)),
        )
    };
    let early = take_over(&cell, &table, (standby, c_pair), &local);
    let early_refused = early.is_err();
    let mut after = early.ok().map(|done| probe(&cell, done));

    cell.lose(owner.get());
    let marked = |cell: &Cell| {
        let latest = cell
            .volume(1)
            .events
            .iter()
            .rfind(|event| event.host == owner)
            .copied();
        latest.is_some_and(|event| event.kind == EventKind::Detach)
    };
    let mut listed_at_mark = None;
    let nomination = nominating(record.shard, volume, Some(1_000_000));
    for _ in 0..TICKS {
        let listed = lists(&cell, volume, owner);
        let survey = cell.survey_of(|number| match number == standby.get() {
            true => vec![nomination],
            false => Vec::new(),
        });
        cell.actuate(&survey);
        cell.after_actuate();
        if marked(&cell) {
            listed_at_mark = Some(listed);
            break;
        }
    }
    if after.is_none() {
        let late = take_over(&cell, &table, (standby, c_pair), &local);
        after = late.ok().map(|done| probe(&cell, done));
    }
    let (acknowledged, a_lands) = after.expect("C took over");
    assert!(
        !a_lands,
        "the preempted predecessor's medium command lands with no reservation standing"
    );
    assert!(early_refused, "C took over while A's entry was live");
    assert_eq!(
        listed_at_mark,
        Some(false),
        "the mark committed while A was listed"
    );
    assert!(acknowledged, "C's INVALIDATE is acknowledged");

    let now = cell.volume(1);
    let listed: Vec<String> = cell.listed(1);
    let entries = table.borrow().entries.clone();
    let report = crate::failover::poll_tests::report_of(&entries);
    let named = cell.shard(1);
    let reads = Reads {
        shard: Some(&named),
        volume: Some(&now),
        listed: Some(&listed),
        peers: &[],
    };
    let holder = Holder {
        volume,
        host: owner,
        instance: instance(owner.get()),
    };
    let seq = crate::failover::records::attachment_seq(a_pair.key);
    let bounds = cell.bounds.bounds();
    let verdict = poll(
        &holder,
        Target::of(&record),
        a_pair,
        seq,
        Ok(&report),
        &reads,
        bounds,
    );
    let withdraws = matches!(verdict, Poll::Withdraw | Poll::Deposed | Poll::Retire(_));
    assert!(withdraws, "{verdict:?}");
    cell.clean();
}
