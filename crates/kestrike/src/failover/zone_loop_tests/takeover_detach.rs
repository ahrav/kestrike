//! `Plane` lets a host's commands reach the volume only while the zone double's listing shows its instance, and
//! shares the volume's reservation table with the other host controllers.

use std::cell::RefCell;

use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::{Pair, RESERVATION_CONFLICT, Registrant};
use crate::failover::identity::Exhid;
use crate::failover::poll::{Holder, Reads, Verdict as Poll, poll};
use crate::failover::record::{Binding, LocalRecord};
use crate::failover::records::{EventKind, Host, ShardRecord, VolumeId};
use crate::failover::restart::tests::Stored;
use crate::failover::restart::{self, Driver, Failed, Restart, Restarted};
use crate::failover::retire::Target;
use crate::failover::takeover::{self, Check, Refused, Takeover};
use crate::storage::page_coverage::{Interval, Progress};
use crate::storage::store::Client;
use crate::storage::store::sim::MemLog;
use crate::storage::{CacheVersion, DeviceStatus, HolderRefusal, LineagePreempt, SelfPreempt};

use super::actuate::{Cell, shard};
use super::directory::instance;
use super::observe::S;
use super::takeover_fence::{
    FRESH_US, advanced_end, fenced_cell, marked, nominated_tick, nominating, requested,
};

const TICKS: usize = 400;

const VERSION: CacheVersion = CacheVersion(1);

pub(super) struct Table {
    pub(super) entries: Vec<Registrant>,
    pub(super) rtype: u8,
}

pub(super) fn lists(cell: &Cell, volume: VolumeId, host: Host) -> bool {
    let rows = cell.fixture.world.volumes.iter();
    let mut rows = rows.filter(|row| row.volume == volume);
    let instance = instance(host.get());
    rows.any(|row| row.attachments.iter().any(|id| id == instance.as_str()))
}

/// Whether the device accepts a medium command of `host` under `pair`: the listing shows its instance, and the
/// table either has `rtype == 0` or every entry marked `holder` has the supplied `pair`.
pub(super) fn lands(
    cell: &Cell,
    table: &Table,
    volume: VolumeId,
    (host, pair): (Host, Pair),
) -> bool {
    let mut holders = table.entries.iter().filter(|entry| entry.holder);
    let admitted = table.rtype == 0 || holders.all(|entry| entry.pair == pair);
    lists(cell, volume, host) && admitted
}

pub(super) struct Plane<'a> {
    cell: &'a Cell,
    table: &'a RefCell<Table>,
    volume: VolumeId,
    host: Host,
    own: Pair,
    exhid: Option<Exhid>,
    /// `log` records host commands in issue order, including those that fail the `lists` check.
    pub(super) log: Vec<&'static str>,
}

impl Plane<'_> {
    fn command(&mut self, name: &'static str) -> Result<(), Failed> {
        self.log.push(name);
        match lists(self.cell, self.volume, self.host) {
            true => Ok(()),
            false => Err(Failed(None)),
        }
    }
}

impl takeover::Device for Plane<'_> {
    fn start(&mut self) -> Result<(), Driver> {
        self.command("start").map_err(|_| Driver::LiveQueues)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command("ready")
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        self.command("host")?;
        self.exhid = Some(exhid);
        Ok(())
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.command("report")?;
        let table = self.table.borrow();
        Ok(crate::storage::gate_fixture::encode_report(
            table.rtype,
            &table.entries,
        ))
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("register")?;
        let mut table = self.table.borrow_mut();
        if table.entries.iter().all(|entry| entry.pair != own) {
            let cntlid = u16::try_from(table.entries.len() + 1).unwrap();
            let entry = crate::failover::fresh::tests::registrant(own, cntlid, false);
            table.entries.push(entry);
        }
        Ok(())
    }

    fn preempt(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.command("preempt")?;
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

impl restart::Device for Plane<'_> {
    fn start(&mut self) -> Result<(), Driver> {
        takeover::Device::start(self)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        takeover::Device::ready(self)
    }

    fn set_host_id(&mut self, exhid: Exhid) -> Result<(), Failed> {
        takeover::Device::set_host_id(self, exhid)
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        takeover::Device::report(self)
    }

    fn preempt(&mut self, preempt: SelfPreempt) -> Result<(), Failed> {
        self.command("self preempt")?;
        assert_eq!(preempt.pair(), self.own);
        Ok(())
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        takeover::Device::register(self, own)
    }

    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        takeover::Device::preempt(self, preempt)
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("acquire")?;
        let mut table = self.table.borrow_mut();
        let registered = table.entries.iter().any(|entry| entry.pair == own);
        let held = (table.entries.iter()).any(|entry| entry.holder && entry.pair != own);
        if !registered || held {
            return Err(Failed(Some(DeviceStatus::Nvme(RESERVATION_CONFLICT << 1))));
        }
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

pub(super) fn restart_of(cell: &Cell, host: Host) -> Restart<'static> {
    let holder = Holder {
        volume: cell.shard(1).active,
        host,
        instance: instance(host.get()),
    };
    Restart {
        shard: shard(1),
        holder,
        bounds: *cell.bounds.bounds(),
        limits: crate::storage::gate_fixture::limits(),
        peers: &[],
        intervals: 4,
        behind: None,
    }
}

pub(super) fn plane<'a>(
    cell: &'a Cell,
    table: &'a RefCell<Table>,
    (host, own): (Host, Pair),
) -> Plane<'a> {
    Plane {
        cell,
        table,
        volume: cell.shard(1).active,
        host,
        own,
        exhid: None,
        log: Vec::new(),
    }
}

pub(super) fn take_over(
    cell: &Cell,
    table: &RefCell<Table>,
    (host, own): (Host, Pair),
    local: &Stored,
) -> Result<Restarted, Refused> {
    let witness = Revalidated {
        shard: shard(1),
        target: Target::of(&cell.shard(1)),
        until_us: u64::MAX,
    };
    let mut client = Client::open(cell.store().clone(), MemLog::default()).unwrap();
    let takeover = Takeover::nominated(restart_of(cell, host), &witness, 0).unwrap();
    takeover.run(&mut client, local, &mut plane(cell, table, (host, own)))
}

pub(super) fn invalidate(cell: &Cell, done: Restarted) -> bool {
    let mut fencing = done.into_parts().fencing;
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

/// Shard 1's owner A and named standby C both have enrolled pairs on the active volume.
pub(super) struct Roles {
    pub(super) record: ShardRecord,
    pub(super) owner: Host,
    pub(super) standby: Host,
    pub(super) volume: VolumeId,
    pub(super) a_pair: Pair,
    pub(super) c_pair: Pair,
}

/// A and C are registrants of the returned table; A holds the type-2 reservation.
pub(super) fn seeded() -> (Cell, Roles, RefCell<Table>, Stored) {
    let (cell, owner) = fenced_cell();
    let record = cell.shard(1);
    let (standby, volume) = (record.standby.unwrap(), record.active);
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
    let roles = Roles {
        record,
        owner,
        standby,
        volume,
        a_pair,
        c_pair,
    };
    (cell, roles, table, local)
}

/// The successor C takes over only once the zone loop, at C's nomination, has detached the lost owner A and marked
/// it. After the test removes C's registration and releases the reservation, A's detachment still fences A's medium
/// command.
#[test]
fn a_released_reservation_leaves_the_predecessor_no_command_once_its_fence_detached_it() {
    let (mut cell, roles, table, local) = seeded();
    let Roles {
        record,
        owner,
        standby,
        volume,
        a_pair,
        c_pair,
    } = roles;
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
    let nomination = nominating(&record, Some(1_000_000));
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

type Release = fn(&mut Table, Pair);

/// A releases its reservation at its detach and stays registered.
fn holds_nothing(table: &mut Table, a_pair: Pair) {
    let entries = table.entries.iter_mut();
    for entry in entries.filter(|entry| entry.pair == a_pair) {
        entry.holder = false;
    }
}

/// A's registration leaves the table at its detach.
fn unregisters(table: &mut Table, a_pair: Pair) {
    table.entries.retain(|entry| entry.pair != a_pair);
}

/// HOST-LOSS-KEEPS-VOLUME: the detach releases A's reservation in the first round that omits A from the listing,
/// whether A stays registered or unregisters. The loop still marks A, and C's takeover commits its CAS, then returns
/// `Holder(Unresolved)` and preserves the reservation table. C's same-host restart returns `Unheld` on its first
/// Report and preserves the committed shard record. C retains ownership of the unheld volume, and the shard stays
/// unserved. Automatic takeover requires A's reservation to survive the detach.
#[test]
fn a_reservation_released_at_the_predecessor_s_detach_leaves_the_successor_owner_and_held() {
    let variants: [(&str, Release); 2] = [
        ("A registered", holds_nothing),
        ("A unregistered", unregisters),
    ];
    for (name, release) in variants {
        let (mut cell, roles, table, local) = seeded();
        let Roles {
            record,
            owner,
            standby,
            volume,
            a_pair,
            c_pair,
        } = roles;
        assert!(lists(&cell, volume, owner), "{name}");
        cell.lose(owner.get());
        let mut released = None;
        for _ in 0..TICKS {
            let at = cell.now_us;
            nominated_tick(&mut cell, standby, FRESH_US);
            if released.is_none() && !lists(&cell, volume, owner) {
                let mut held = table.borrow_mut();
                release(&mut held, a_pair);
                held.rtype = 0;
                released = Some(at);
            }
            if marked(&cell.volume(1), owner) {
                break;
            }
        }
        assert!(
            marked(&cell.volume(1), owner),
            "{name}: no mark within {TICKS} rounds"
        );
        assert!(released.is_some(), "{name}: A's detach never landed");
        let cleared = table.borrow().entries.clone();
        let own_target = Target {
            owner: standby,
            attempts: record.attempts + 1,
            ..Target::of(&record)
        };

        let refused = take_over(&cell, &table, (standby, c_pair), &local).unwrap_err();
        let unresolved = Refused {
            check: Check::Holder(HolderRefusal::Unresolved),
            recovery: Some(own_target),
        };
        assert_eq!(refused, unresolved, "{name}");
        assert!(refused.restarts(), "{name}");
        let taken = cell.shard(1);
        assert_eq!(
            (Target::of(&taken), taken.standby),
            (own_target, None),
            "{name}: C's CAS committed"
        );
        assert_eq!(table.borrow().entries, cleared, "{name}: no preempt");
        assert_eq!(table.borrow().rtype, 0, "{name}");

        let mut device = plane(&cell, &table, (standby, c_pair));
        let mut client = Client::open(cell.store().clone(), MemLog::default()).unwrap();
        let refused = restart_of(&cell, standby)
            .run(&mut client, &local, &mut device)
            .unwrap_err();
        assert_eq!(
            (refused.check, refused.flip, refused.recovery),
            (restart::Check::Unheld, None, Some(own_target)),
            "{name}"
        );
        assert_eq!(
            device.log,
            ["start", "ready", "host", "report"],
            "{name}: no Register or preempt"
        );
        assert_eq!(cell.shard(1), taken, "{name}: no bump");
        assert_eq!(table.borrow().entries, cleared, "{name}");
        cell.clean();
    }
}

/// The cell's clock at each stage of one takeover after A's loss; `None` marks a stage the run did not reach.
#[derive(Debug)]
struct Stages {
    nominated: u64,
    ended: Option<u64>,
    detached: Option<u64>,
    marked: Option<u64>,
    taken: Option<u64>,
    acted: Option<u64>,
}

/// Runs one takeover after A's loss. C attempts takeover before the zone loop advances each round, and reports its
/// nomination while step 1 returns `Unfenced`. The first visible act is C's first acknowledged INVALIDATE. When
/// `present` is true, `takeover::tests::Unfenced` supplies the mark for step 1 and the Report rereads. The returned
/// array contains the detach settle time, tick interval and report period, in microseconds.
fn stages(present: bool) -> (Stages, [u64; 3]) {
    let (mut cell, roles, table, local) = seeded();
    let Roles {
        owner,
        standby,
        c_pair,
        ..
    } = roles;
    let config = cell.bounds.config();
    let pace = [
        config.detach_settle_us,
        config.tick_us,
        config.report_period_us,
    ];
    let _unfenced = present.then(takeover::tests::Unfenced::set);
    cell.lose(owner.get());
    let mut stages = Stages {
        nominated: cell.now_us,
        ended: None,
        detached: None,
        marked: None,
        taken: None,
        acted: None,
    };
    let unfenced = Refused {
        check: Check::Unfenced,
        recovery: None,
    };
    for _ in 0..TICKS {
        let at = cell.now_us;
        match take_over(&cell, &table, (standby, c_pair), &local) {
            Ok(done) => {
                stages.taken = Some(at);
                stages.acted = invalidate(&cell, done).then_some(at);
                break;
            }
            Err(refused) => assert_eq!(refused, unfenced, "at {at}"),
        }
        let (_, outcomes) = nominated_tick(&mut cell, standby, FRESH_US);
        let first = |seen: Option<u64>, now: bool| seen.or(now.then_some(at));
        stages.ended = first(stages.ended, outcomes.iter().any(advanced_end(owner)));
        stages.detached = first(stages.detached, outcomes.iter().any(requested(owner)));
        stages.marked = first(stages.marked, marked(&cell.volume(1), owner));
    }
    cell.clean();
    (stages, pace)
}

/// Both runs measure cell time from the nomination after A's loss. The fenced takeover waits for the loop's End, its
/// detach request and two listings a settle time apart, and the unfenced form takes over at C's first attempt. Each
/// fenced stage stays within a bound from the zone configuration, and the fenced first visible act trails the
/// unfenced one by at most two settle times and four ticks. Each run must reach its first visible act within `TICKS`
/// rounds.
#[test]
fn the_fenced_takeover_s_first_act_trails_the_unfenced_form_by_two_settle_times_and_four_ticks() {
    let (fenced, pace) = stages(false);
    let (present, present_pace) = stages(true);
    let [settle, tick, period] = pace;
    assert_eq!(present_pace, pace);
    assert_eq!(present.nominated, fenced.nominated, "one seeded state");
    for (form, run) in [("fenced", &fenced), ("unfenced", &present)] {
        let at = |stage: Option<u64>| stage.map(|us| (us - run.nominated) / S);
        println!(
            "{form}: seconds after the nomination at {} s: End {:?}, detach {:?}, mark {:?}, CAS {:?}, first act {:?}",
            run.nominated / S,
            at(run.ended),
            at(run.detached),
            at(run.marked),
            at(run.taken),
            at(run.acted),
        );
    }
    let reached = |run: &Stages| {
        (run.acted).unwrap_or_else(|| panic!("no first act within {TICKS} rounds: {run:?}"))
    };
    let (fenced_act, present_act) = (reached(&fenced), reached(&present));
    assert_eq!(
        (present.taken, present_act),
        (Some(present.nominated), present.nominated),
        "the unfenced form takes over at its first attempt"
    );
    let stage = |stage: Option<u64>, name: &str| {
        stage.unwrap_or_else(|| panic!("the fenced run reached no {name}: {fenced:?}"))
    };
    let ended = stage(fenced.ended, "End");
    let detached = stage(fenced.detached, "detach");
    let mark = stage(fenced.marked, "mark");
    let taken = stage(fenced.taken, "CAS");
    assert!(
        ended <= fenced.nominated + tick,
        "End at {ended}, nomination at {}",
        fenced.nominated
    );
    assert!(
        ended <= detached && detached <= ended + tick,
        "End at {ended}, detach at {detached}"
    );
    assert!(
        mark >= detached + 2 * settle && mark <= detached + 2 * settle + 2 * tick,
        "mark at {mark}, detach at {detached}"
    );
    assert!(
        mark < taken && taken <= mark + period,
        "CAS at {taken}, mark at {mark}"
    );
    assert!(
        fenced_act - mark <= 2 * tick,
        "first act at {fenced_act}, mark at {mark}"
    );
    assert!(
        fenced_act - present_act <= 2 * settle + 4 * tick,
        "fenced first act at {fenced_act}, unfenced at {present_act}"
    );
}
