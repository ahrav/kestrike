use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};

use super::*;
use crate::failover::detect::host::Revalidated;
use crate::failover::evidence::{Pair, RESERVATION_CONFLICT, Registrant};
use crate::failover::identity::Exhid;
use crate::failover::restart::{self, Driver, Failed, Local, LocalSource, Restart};
use crate::failover::retire::Target;
use crate::failover::takeover::{self, Takeover};
use crate::storage::activation::RECORD_LEN;
use crate::storage::gate_fixture::encode_report;
use crate::storage::{DeviceStatus, Fenced, LineagePreempt, SelfPreempt};

struct Died;

#[derive(Default)]
struct Life {
    left: Counter<Option<usize>>,
    dead: Counter<bool>,
    late: Counter<usize>,
    trace: RefCell<Vec<String>>,
}

impl Life {
    fn of(left: Option<usize>) -> Rc<Self> {
        Rc::new(Self {
            left: Counter::new(left),
            ..Self::default()
        })
    }

    fn effect(&self, name: String) -> bool {
        if self.dead.get() {
            self.late.set(self.late.get() + 1);
            return false;
        }
        match self.left.get() {
            Some(0) => {
                self.dead.set(true);
                resume_unwind(Box::new(Died));
            }
            Some(left) => self.left.set(Some(left - 1)),
            None => {}
        }
        self.trace.borrow_mut().push(name);
        true
    }
}

struct Wire {
    inner: Shared,
    life: Rc<Life>,
}

impl Store for Wire {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if self.life.dead.get() {
            return Err(Unavailable);
        }
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Written {
        let name = match key {
            Key::Shard(_) => "store shard".to_owned(),
            Key::Volume(_) => "store volume".to_owned(),
            Key::Page(_, page) => format!("store page {page}"),
            other => format!("store {other:?}"),
        };
        if !self.life.effect(name) {
            return Written::NotCommitted(Refusal::Unsent);
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.inner.namespace()
    }
}

#[derive(Default)]
pub(super) struct Disk {
    entries: Vec<Registrant>,
    rtype: u8,
    unit: Option<Vec<u8>>,
}

struct Plug<'a> {
    disk: &'a mut Disk,
    life: Rc<Life>,
    cntlid: u16,
}

impl Plug<'_> {
    fn command(&self, name: &str) -> Result<(), Failed> {
        match self.life.effect(format!("device {name}")) {
            true => Ok(()),
            false => Err(Failed(None)),
        }
    }

    fn enter(&mut self, own: Pair) {
        if self.disk.entries.iter().all(|entry| entry.pair != own) {
            self.disk.entries.push(Registrant {
                cntlid: self.cntlid,
                pair: own,
                holder: false,
            });
        }
    }

    fn listed(&self) -> Vec<u8> {
        encode_report(self.disk.rtype, &self.disk.entries)
    }

    fn oust(&mut self, preempt: LineagePreempt) {
        let (own, key) = (preempt.pair(), preempt.preempted());
        let entries = &mut self.disk.entries;
        let transfers = entries
            .iter()
            .any(|entry| entry.holder && entry.pair.key == key);
        entries.retain(|entry| entry.pair.key != key);
        if transfers {
            for entry in entries.iter_mut() {
                entry.holder = entry.pair == own;
            }
        }
    }
}

impl crate::failover::fresh::Device for Plug<'_> {
    fn set_host_id(&mut self, _: Exhid) -> Result<(), Failed> {
        self.command("host id")
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("register")?;
        self.enter(own);
        Ok(())
    }

    fn acquire(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("acquire")?;
        let entries = &mut self.disk.entries;
        if entries
            .iter()
            .any(|entry| entry.holder && entry.pair != own)
        {
            let conflict = DeviceStatus::Nvme(RESERVATION_CONFLICT << 1);
            return Err(Failed(Some(conflict)));
        }
        for entry in entries.iter_mut() {
            entry.holder = entry.pair == own;
        }
        self.disk.rtype = 2;
        Ok(())
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.command("report")?;
        Ok(self.listed())
    }

    fn write(&mut self, _: &Fenced, _: u64, bytes: &[u8; RECORD_LEN]) -> Result<(), Failed> {
        self.command("activation write")?;
        self.disk.unit = Some(bytes.to_vec());
        Ok(())
    }

    fn read(&mut self, _: &Fenced, _: u64) -> Result<Vec<u8>, Failed> {
        self.command("activation read")?;
        self.disk.unit.clone().ok_or(Failed(None))
    }
}

impl restart::Device for Plug<'_> {
    fn start(&mut self) -> Result<(), Driver> {
        self.command("start").map_err(|_| Driver::LiveQueues)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command("ready")
    }

    fn set_host_id(&mut self, _: Exhid) -> Result<(), Failed> {
        self.command("host id")
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.command("report")?;
        Ok(self.listed())
    }

    fn preempt(&mut self, _: SelfPreempt) -> Result<(), Failed> {
        self.command("self preempt")
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("register")?;
        self.enter(own);
        Ok(())
    }

    fn preempt_lineage(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.command("lineage preempt")?;
        self.oust(preempt);
        Ok(())
    }
}

impl takeover::Device for Plug<'_> {
    fn start(&mut self) -> Result<(), Driver> {
        self.command("start").map_err(|_| Driver::LiveQueues)
    }

    fn ready(&mut self) -> Result<(), Failed> {
        self.command("ready")
    }

    fn set_host_id(&mut self, _: Exhid) -> Result<(), Failed> {
        self.command("host id")
    }

    fn report(&mut self) -> Result<Vec<u8>, Failed> {
        self.command("report")?;
        Ok(self.listed())
    }

    fn register(&mut self, own: Pair) -> Result<(), Failed> {
        self.command("register")?;
        self.enter(own);
        Ok(())
    }

    fn preempt(&mut self, preempt: LineagePreempt) -> Result<(), Failed> {
        self.command("takeover preempt")?;
        self.oust(preempt);
        Ok(())
    }
}

struct Desk<'a> {
    shelf: &'a mut Shelf,
    life: Rc<Life>,
}

impl LocalRecords for Desk<'_> {
    fn persist(
        &mut self,
        holder: &Holder,
        attempt: u32,
        key: ReservationKey,
    ) -> Result<LocalRecord, AdmissionError> {
        if self.shelf.retained {
            return Err(AdmissionError::Retained);
        }
        if attempt > 0 {
            return Err(AdmissionError::AttemptConsumed);
        }
        if !self.life.effect("local record".to_owned()) {
            return Err(AdmissionError::DurableWrite);
        }
        self.shelf.persist(holder, attempt, key)
    }

    fn retain_refusal(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        if !self.life.effect("local retention".to_owned()) {
            return Err(AdmissionError::DurableWrite);
        }
        self.shelf.retain_refusal(record)
    }

    fn release_refusal(&mut self, record: &LocalRecord) -> Result<(), AdmissionError> {
        if !self.life.effect("local release".to_owned()) {
            return Err(AdmissionError::DurableWrite);
        }
        self.shelf.release_refusal(record)
    }
}

impl LocalSource for Desk<'_> {
    fn local(&self) -> Result<LocalRecord, Local> {
        if self.shelf.retained {
            return Err(Local::Retained);
        }
        self.shelf.record.clone().ok_or(Local::Absent)
    }
}

enum End {
    Died,
    Activated,
    Restarted,
    Fresh(Refused),
    Restart(restart::Refused),
    Role(String),
}

fn guarded<T>(run: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(result) => Some(result),
        Err(payload) if payload.is::<Died>() => None,
        Err(payload) => resume_unwind(payload),
    }
}

fn parks(refused: &restart::Refused) -> (&'static str, bool) {
    use restart::Check;
    match &refused.check {
        Check::Deposed => ("ends deposed", false),
        Check::Records(_) | Check::Fresh | Check::Reach(_) | Check::Local(Local::Unreadable) => {
            ("ends for a rerun", false)
        }
        Check::Unheld => ("parks refused", true),
        _ => match (refused.flip, refused.recovery) {
            (Some(_), _) => ("parks with a request to retire", true),
            (None, Some(_)) => ("ends held", false),
            (None, None) => ("parks refused", true),
        },
    }
}

fn outcome(end: &End, ends: Option<usize>, active: VolumeId) -> (String, Process) {
    let done = match ends {
        Some(_) => (", and the process ended behind it", Process::Ended),
        None => ("", Process::Serving),
    };
    match end {
        End::Died => (
            "the process ended inside its sequence".to_owned(),
            Process::Ended,
        ),
        End::Activated => (format!("fresh: activated{}", done.0), done.1),
        End::Restarted => (format!("restart: completed{}", done.0), done.1),
        End::Fresh(refused) => {
            let retires = refused.retirement(active).is_some();
            let label = format!(
                "fresh: refused {:?}, flip at E {:?}",
                refused.check,
                refused.flip.map(|flip| flip.attempts)
            );
            match retires {
                true => (label, Process::Parked),
                false => (label, Process::Ended),
            }
        }
        End::Restart(refused) => {
            let (exit, parked) = parks(refused);
            let label = format!(
                "restart: refused {:?}, {exit}, flip at E {:?}, recovery at E {:?}",
                refused.check,
                refused.flip.map(|flip| flip.attempts),
                refused.recovery.map(|hint| hint.attempts)
            );
            match parked {
                true => (label, Process::Parked),
                false => (label, Process::Ended),
            }
        }
        End::Role(role) => (format!("role {role}: no sequence"), Process::Parked),
    }
}

impl Start {
    pub(super) fn runs(&self) -> bool {
        matches!(self.case.owner, Owner::Runs { .. })
    }

    fn sequence(&mut self, ends: Option<usize>) -> (End, Rc<Life>) {
        let first = self.road.script.first;
        let cell = &self.road.lab.cell;
        let record = cell.shard(first);
        let named = record.owner.get();
        let holder = Holder {
            volume: record.active,
            host: record.owner,
            instance: instance(named),
        };
        let life = Life::of(ends);
        let store = Wire {
            inner: cell.store().clone(),
            life: life.clone(),
        };
        let mut client = Client::open(store, MemLog::default()).unwrap();
        let read = role(&mut client, shard(first), &holder);
        let bounds = *cell.bounds.bounds();
        let listed = cell.listed(first);
        let shelf = self.shelves.entry((named, record.active)).or_default();
        let disk = self.disks.entry(record.active).or_default();
        let mut desk = Desk {
            shelf,
            life: life.clone(),
        };
        let mut plug = Plug {
            disk,
            life: life.clone(),
            cntlid: named as u16,
        };
        let end = match read {
            Ok(Role::Fresh) => {
                let fresh = Fresh {
                    shard: shard(first),
                    holder,
                    bounds,
                    limits: limits(),
                    intervals: 4,
                };
                let mut plane = Plane {
                    listed: BTreeMap::from([(holder.volume, listed)]),
                    down: 0,
                };
                let mut refusals = Refusals::default();
                let run = guarded(|| {
                    let ran =
                        fresh.run(&mut client, &mut plane, &mut desk, &mut plug, &mut refusals);
                    ran.map(drop)
                });
                match run {
                    None => End::Died,
                    Some(Ok(())) => End::Activated,
                    Some(Err(refused)) => End::Fresh(refused),
                }
            }
            Ok(Role::Restart) => {
                let restart = Restart {
                    shard: shard(first),
                    holder,
                    bounds,
                    limits: limits(),
                    peers: &[],
                    intervals: 4,
                };
                let run = guarded(|| restart.run(&mut client, &desk, &mut plug).map(drop));
                match run {
                    None => End::Died,
                    Some(Ok(())) => End::Restarted,
                    Some(Err(refused)) => End::Restart(refused),
                }
            }
            other => End::Role(format!("{other:?}")),
        };
        (end, life)
    }
}

impl Start {
    pub(super) fn begin(&mut self, ends: Option<usize>) {
        let first = self.road.script.first;
        let record = self.road.lab.cell.shard(first);
        let named = record.owner.get();
        let (end, life) = self.sequence(ends);
        self.late += life.late.get();
        if self.starts.len() == 1 && self.case.ends_again.is_some() {
            let effects = life.trace.borrow().join(", ");
            self.state
                .push(format!("effects of the second start: {effects}"));
        }
        if self.stops.is_empty() {
            self.stops = life.trace.borrow().clone();
        }
        let (label, process) = outcome(&end, ends, record.active);
        let number = self.starts.len() + 1;
        self.starts.push(format!("start {number}: {label}"));
        *self.attempts.entry(label).or_default() += 1;
        self.process = process;
        self.dark = process != Process::Serving;
        let lab = &mut self.road.lab;
        lab.mute = match process {
            Process::Serving => None,
            _ => Some((named, first)),
        };
        if process != Process::Serving {
            lab.starting.push((named, first));
        }
        if self.case.forgets
            && matches!(end, End::Died)
            && let Some(shelf) = self.shelves.get_mut(&(named, record.active))
        {
            shelf.retained = false;
        }
    }

    pub(super) fn supervise(&mut self, since: usize) {
        let first = self.road.script.first;
        let named = self.host.unwrap_or(0);
        if self.case.loses.contains(&Some(since)) {
            let owner = self.road.lab.cell.shard(first).owner.get();
            self.road.end(owner);
        }
        let owner = self.road.lab.cell.shard(first).owner.get();
        let gone = self.road.lab.dead.contains(&owner) || self.road.lab.ailing.contains(&owner);
        let nominated = self.case.nominates == Some(since);
        if (gone || nominated) && self.road.lab.covered(first) {
            self.take_over();
        }
        let owner = self.road.lab.cell.shard(first).owner.get();
        if owner != named || self.heir.is_some() {
            if owner != named && self.process != Process::Deposed {
                self.process = Process::Deposed;
                self.road.lab.mute = None;
            }
            self.dark = false;
            self.heir_turn(since);
            self.deposed_turn();
            return;
        }
        if self.road.lab.dead.contains(&named) {
            return;
        }
        let forced = self.case.restarts_at == Some(since);
        match self.process {
            Process::Ended => {
                let ends = self.case.ends_again.filter(|_| self.starts.len() == 1);
                self.begin(ends)
            }
            Process::Parked | Process::Serving if forced => self.begin(None),
            _ => {}
        }
    }
}

impl Start {
    fn take_over(&mut self) {
        let first = self.road.script.first;
        let tick = self.road.tick;
        let cell = &self.road.lab.cell;
        let (record, volume) = (cell.shard(first), cell.volume(first));
        let Some(standby) = record.standby else {
            return;
        };
        let Some(pair) = volume.enrolled(standby) else {
            return;
        };
        if self.away.iter().any(|(host, _)| *host == standby.get()) {
            return;
        }
        let holder = Holder {
            volume: record.active,
            host: standby,
            instance: instance(standby.get()),
        };
        self.takeovers += 1;
        if self.takeovers == 1 {
            self.mark = self.flat();
            self.write_tick = tick;
            self.old_attempts = record.attempts;
        }
        let cell = &self.road.lab.cell;
        let ends = self.case.heir_ends.filter(|_| self.takeovers == 1);
        let life = Life::of(ends);
        let store = Wire {
            inner: cell.store().clone(),
            life: life.clone(),
        };
        let mut client = Client::open(store, MemLog::default()).unwrap();
        let now_us = cell.now_us;
        let restart = Restart {
            shard: shard(first),
            holder,
            bounds: *cell.bounds.bounds(),
            limits: limits(),
            peers: &[],
            intervals: 4,
        };
        let witness = Revalidated {
            shard: shard(first),
            target: Target::of(&record),
            until_us: now_us + 1,
        };
        let takeover = Takeover::nominated(restart, &witness, now_us).unwrap();
        let waiting = || {
            let binding = Binding {
                instance: holder.instance.as_str().to_owned(),
                volume: holder.volume.as_str().to_owned(),
                attachment: format!("{}-attach", holder.instance.as_str()),
            };
            let tag = standby.get() as u8;
            let record = LocalRecord::fresh(binding, pair.key, || Some([tag; 16]));
            Shelf {
                record: Some(record.unwrap()),
                retained: false,
            }
        };
        let key = (standby.get(), record.active);
        let shelf = self.shelves.entry(key).or_insert_with(waiting);
        let disk = self.disks.entry(record.active).or_default();
        let desk = Desk {
            shelf,
            life: life.clone(),
        };
        let mut plug = Plug {
            disk,
            life: life.clone(),
            cntlid: standby.get() as u16,
        };
        let result = guarded(|| takeover.run(&mut client, &desk, &mut plug).map(drop));
        let from = record.owner.get();
        let label = match &result {
            None => format!(
                "takeover by host {} over host {from}: the process ended inside it",
                standby.get()
            ),
            Some(Ok(())) => format!(
                "takeover by host {} over host {from}: completed",
                standby.get()
            ),
            Some(Err(refused)) => format!(
                "takeover by host {} over host {from}: refused {:?}, a restart is next {}",
                standby.get(),
                refused.check,
                refused.restarts()
            ),
        };
        let seen = self.attempts.entry(label.clone()).or_default();
        *seen += 1;
        if *seen == 1 {
            let at = self.behind(Some(tick));
            let effects = life.trace.borrow().join(", ");
            self.taken
                .push(format!("{at}: {label}; effects: {effects}"));
        }
        if self.takeovers == 1 {
            self.heir_stops = life.trace.borrow().clone();
        }
        self.late += life.late.get();
        let completed = matches!(result, Some(Ok(())));
        let named = self.road.lab.cell.shard(first).owner == standby;
        let rerun = matches!(&result, Some(Err(refused)) if refused.restarts()) && named;
        if completed || result.is_none() || rerun {
            self.road.moves.push((tick, first, from, standby.get()));
            self.road.lab.moved.push(first);
        }
        let ended = result.is_none() || (completed && ends.is_some()) || rerun;
        if ended || completed {
            self.succeed(standby.get(), ended);
        }
    }

    pub(super) fn show_starts(&self) {
        if !self.runs() {
            return;
        }
        let stops: Vec<String> = (self.stops.iter().enumerate())
            .map(|(at, name)| format!("{} {name}", at + 1))
            .collect();
        println!("   effects of the first start: {}", stops.join(", "));
        for line in self.starts.iter().take(4) {
            println!("   {line}");
        }
        let named = self.host.unwrap_or(0);
        println!(
            "   starts {}; effects issued behind an end {}; the first owner's process at the end {:?}; reports of host {named} that state it unhealthy {}; inputs the agents refused {}",
            self.starts.len(),
            self.late,
            self.process,
            self.road.lab.unwell.get(&named).copied().unwrap_or(0),
            self.road.lab.refusals
        );
        for line in &self.taken {
            println!("   {line}");
        }
    }
}

fn runs(ends: Option<usize>) -> Case {
    Case {
        syncs: true,
        ..case(Owner::Runs { ends })
    }
}

impl Start {
    fn line(&self, name: &str) -> String {
        let record = self.record();
        let named = self.host.unwrap_or(0);
        let last = self.starts.last().map_or("", |line| line.as_str());
        format!(
            "{name} | owner {} | standby {} | overdue {} | starts {} | {last} | at the end owner {} E {} standby {:?} | unhealthy reports {} | refused inputs {} | volumes {} | takeovers {}",
            self.owned(),
            self.covered(),
            self.overdue(),
            self.starts.len(),
            record.owner.get(),
            record.attempts,
            record.standby.map(Host::get),
            self.road.lab.unwell.get(&named).copied().unwrap_or(0),
            self.road.lab.refusals,
            self.made(),
            self.taken.join(" ; ")
        )
    }
}

#[test]
fn the_first_second_of_a_shard_in_one_table() {
    let twin = Start::run(runs(None));
    twin.show("twin, the process does not end");
    let mut lines = vec![twin.line("twin")];
    let effects = twin.stops.len();
    for behind in 1..=effects {
        let ended = Start::run(runs(Some(behind)));
        let name = format!("ends behind effect {behind}, {}", twin.stops[behind - 1]);
        ended.show(&name);
        lines.push(ended.line(&name));
    }
    let again = |plain: Case| Case {
        restarts_at: Some(30),
        ..plain
    };
    let lost = |at: usize, plain: Case| Case {
        loses: [Some(at), None],
        ..plain
    };
    let forgets = |plain: Case| Case {
        forgets: true,
        ..plain
    };
    let large = |plain: Case| Case {
        size: LARGE,
        ..plain
    };
    let mut rows = vec![
        (
            "a third start at 30 ticks, effect 3".to_owned(),
            again(runs(Some(3))),
        ),
        (
            "a third start at 30 ticks, effect 9".to_owned(),
            again(runs(Some(9))),
        ),
        (
            "a third start at 30 ticks, twin".to_owned(),
            again(runs(None)),
        ),
        (
            "the owner's host ends at 100 ticks, effect 3".to_owned(),
            lost(100, runs(Some(3))),
        ),
        (
            "the owner's host ends at 100 ticks, effect 9".to_owned(),
            lost(100, runs(Some(9))),
        ),
        (
            "the owner's host ends at 200 ticks, twin".to_owned(),
            lost(200, runs(None)),
        ),
        (
            "the new owner's host ends at 200 ticks, effect 12".to_owned(),
            lost(200, runs(Some(12))),
        ),
        ("30 hosts and 72 shards, twin".to_owned(), large(runs(None))),
        (
            "30 hosts and 72 shards, effect 9".to_owned(),
            large(runs(Some(9))),
        ),
        (
            "30 hosts and 72 shards, effect 12".to_owned(),
            large(runs(Some(12))),
        ),
    ];
    for behind in 8..=13 {
        let name = format!("prototype, a marker behind an end reads as none, effect {behind}");
        rows.push((name, forgets(runs(Some(behind)))));
    }
    for (name, plain) in rows {
        let run = Start::run(plain);
        run.show(&name);
        lines.push(run.line(&name));
    }
    for (name, plain) in [
        ("a new shard, twin", runs(None)),
        ("a new shard, effect 3", runs(Some(3))),
        ("a new shard, effect 9", runs(Some(9))),
        ("a new shard, effect 12", runs(Some(12))),
    ] {
        let run = Start::created(plain, (4, 5));
        run.show(name);
        lines.push(run.line(name));
    }
    for line in lines {
        println!("LINE {line}");
    }
}

impl Start {
    fn unwell(&self) -> usize {
        let named = self.host.unwrap_or(0);
        self.road.lab.unwell.get(&named).copied().unwrap_or(0)
    }

    fn unreported(&self) -> usize {
        let named = self.host.unwrap_or(0);
        self.road.lab.missing.get(&named).copied().unwrap_or(0)
    }

    fn stuck(&self, check: &str) {
        let record = self.record();
        assert_eq!((record.attempts, record.standby), (1, None));
        assert_eq!(record.owner.get(), self.host.unwrap());
        assert_eq!(
            (self.owned(), self.covered()),
            ("never".into(), "never".into())
        );
        assert_eq!(self.tried(check), self.starts.len() - 1, "{check}");
        assert_eq!(self.process, Process::Parked);
        assert_eq!(self.rows("phase: Reserved"), BEHIND - 1);
        assert_eq!(self.rows("Protected"), 0);
        assert_eq!(
            self.steps("RecordAttach -> Wait(OwnerNotReady)"),
            BEHIND - 1
        );
        assert_eq!((self.class("Silent"), self.units), (BEHIND, BEHIND - 1));
        assert_eq!(self.signal("zones.classes.silent"), BEHIND);
        assert_eq!(self.signal("zones.classes.blocked"), 0);
        assert_eq!(self.signal("zones.owners_ended"), 0);
        assert_eq!(self.signal("zones.standby.past"), 0);
        assert_eq!(self.signal("zones.blockers RetirementRequested"), 0);
        assert_eq!((self.unwell(), self.late, self.made()), (0, 0, 1));
        assert!(self.road.able.unwrap() >= 5);
    }
}

const STOPS: [&str; 14] = [
    "local record",
    "store volume",
    "store shard",
    "device host id",
    "device register",
    "device acquire",
    "device report",
    "local retention",
    "device activation write",
    "device activation read",
    "store shard",
    "store page 0",
    "store page 1",
    "local release",
];

#[test]
fn a_process_that_ends_in_its_first_acquisition_finds_its_way_out_at_four_of_thirteen_stops() {
    let twin = Start::run(runs(None));
    assert_eq!(twin.stops, STOPS);
    assert_eq!(
        (twin.owned(), twin.covered()),
        ("tick 68".into(), "tick 72".into())
    );
    assert_eq!(
        (twin.starts.len(), twin.unwell(), twin.unreported()),
        (1, 0, 0)
    );
    for behind in 1..=STOPS.len() {
        let ended = Start::run(runs(Some(behind)));
        ended.show(&format!("the process ends behind {}", STOPS[behind - 1]));
        assert_eq!(ended.stops, STOPS[..behind]);
        assert_eq!((ended.starts.len(), ended.late), (2, 0));
        let record = ended.record();
        match behind {
            1 | 2 => {
                assert_eq!(ended.tried("fresh: activated"), 1);
                assert_eq!((ended.owned(), record.attempts), ("tick 69".into(), 1));
                assert_eq!((ended.covered(), ended.overdue()), ("tick 73".into(), 0));
            }
            6 | 7 | 14 => {
                assert_eq!(ended.tried("restart: completed"), 1);
                assert_eq!((ended.owned(), record.attempts), ("tick 69".into(), 2));
                assert_eq!((ended.covered(), ended.overdue()), ("tick 73".into(), 0));
            }
            3..=5 => {
                ended.stuck("restart: refused Unheld, parks refused");
                assert_eq!(ended.overdue(), BEHIND - 61);
                assert_eq!(ended.signal("zones.enrolling_past"), BEHIND - 91);
                assert_eq!(ended.unreported(), BEHIND);
            }
            8..=11 => {
                ended.stuck("restart: refused Local(Retained), parks with a request to retire");
                assert_eq!(ended.overdue(), BEHIND - 61);
                assert_eq!(ended.signal("zones.enrolling_past"), BEHIND - 91);
                assert_eq!(ended.unreported(), BEHIND);
            }
            _ => {
                assert_eq!(ended.tried("refused Local(Retained)"), 1);
                assert_eq!(ended.tried("takeover by host 1 over host 2: completed"), 1);
                assert_eq!(
                    (ended.owned(), ended.covered()),
                    ("tick 77".into(), "tick 79".into())
                );
                assert_eq!((record.owner, record.standby), (host(1), Some(host(2))));
                assert_eq!(
                    (record.attempts, ended.unwell(), ended.overdue()),
                    (2, 1, 0)
                );
                assert_eq!(ended.rows("Protected, None"), BEHIND - 6);
                let cell = &ended.road.lab.cell;
                let last: CoveragePage = stored(cell.store(), Key::Page(shard(1), 1));
                assert_eq!((last.fence >> 32, last.fence & 0xffff_ffff), (4, 4));
                assert_eq!(fence_of(cell, 1), (4, 4));
            }
        }
    }
}

const RETAINED: &str = "restart: refused Local(Retained), parks with a request to retire";

#[test]
fn a_third_start_ends_as_the_second_and_the_host_s_end_leaves_the_shard_as_it_stands() {
    for (behind, check) in [(3, "restart: refused Unheld, parks refused"), (9, RETAINED)] {
        let again = Start::run(Case {
            restarts_at: Some(30),
            ..runs(Some(behind))
        });
        again.show("a third start 30 ticks behind the flip");
        assert_eq!(again.starts.len(), 3);
        again.stuck(check);
        let lost = Start::run(Case {
            loses: [Some(100), None],
            ..runs(Some(behind))
        });
        lost.show("the owner's host ends 100 ticks behind the flip");
        assert_eq!(
            (lost.owned(), lost.covered()),
            ("never".into(), "never".into())
        );
        assert_eq!((lost.record().attempts, lost.made()), (1, 1));
        assert!(lost.taken.is_empty());
    }
    let served = Start::run(Case {
        restarts_at: Some(30),
        ..runs(None)
    });
    assert_eq!(served.tried("restart: completed"), 1);
    assert_eq!(
        (served.owned(), served.record().attempts),
        ("tick 68".into(), 2)
    );
}

#[test]
fn the_deposed_owner_is_named_standby_again_and_its_marker_refuses_every_takeover() {
    let twin = Start::run(Case {
        loses: [Some(200), None],
        ..runs(None)
    });
    twin.show("twin, no end, and the owner's host ends 200 ticks behind the flip");
    assert_eq!(twin.tried("takeover by host 1 over host 2: completed"), 1);
    assert_eq!(
        (twin.owned(), twin.covered()),
        ("tick 68".into(), "tick 272".into())
    );
    assert_eq!(twin.record().standby, Some(host(6)));

    for behind in [12, 13] {
        let ended = Start::run(Case {
            loses: [Some(200), None],
            ..runs(Some(behind))
        });
        ended.show("the process ends behind a fenced page 0, and the new owner's host ends later");
        let record = ended.record();
        assert_eq!((record.owner, record.standby), (host(1), Some(host(2))));
        assert_eq!(ended.tried("takeover by host 1 over host 2: completed"), 1);
        let refused =
            "takeover by host 2 over host 1: refused Local(Retained), a restart is next false";
        assert_eq!(ended.tried(refused), BEHIND - 199);
        assert_eq!(
            (ended.owned(), ended.covered()),
            ("never".into(), "tick 79".into())
        );
        assert_eq!(
            (ended.rows("Protected, None"), ended.overdue()),
            (BEHIND - 6, 0)
        );
        assert_eq!(ended.signal("zones.classes.blocked"), 0);
        assert_eq!(ended.signal("zones.standby.past"), 0);
        assert_eq!(ended.made(), 1);
    }
}

#[test]
fn a_marker_that_reads_as_none_behind_an_end_lets_the_product_s_restart_complete_at_each_stop() {
    for behind in 8..=13 {
        let cured = Start::run(Case {
            forgets: true,
            ..runs(Some(behind))
        });
        cured.show("prototype, a marker behind an end reads as none");
        assert_eq!(cured.tried("restart: completed"), 1);
        assert_eq!(
            (cured.owned(), cured.covered()),
            ("tick 69".into(), "tick 73".into())
        );
        assert_eq!(
            (cured.record().attempts, cured.made(), cured.late),
            (2, 1, 0)
        );
        assert_eq!((cured.overdue(), cured.unwell()), (0, 0));
    }
}

#[test]
fn a_new_shard_and_the_large_zone_meet_the_same_stops() {
    let large = |ends| Case {
        size: LARGE,
        ..runs(ends)
    };
    let twin = Start::run(large(None));
    assert_eq!(
        (twin.owned(), twin.covered()),
        ("tick 68".into(), "tick 72".into())
    );
    let stuck = Start::run(large(Some(9)));
    stuck.show("30 hosts and 72 shards, the process ends behind its activation write");
    assert_eq!(
        (stuck.owned(), stuck.covered()),
        ("never".into(), "never".into())
    );
    assert_eq!((stuck.units, stuck.unreported()), (BEHIND - 1, BEHIND));
    let moved = Start::run(large(Some(12)));
    moved.show("30 hosts and 72 shards, the process ends behind the fence of page 0");
    assert_eq!((moved.owned(), moved.unwell()), ("tick 77".into(), 1));
    assert_eq!(moved.record().standby, moved.host.map(host));

    let born = Start::created(runs(None), (4, 5));
    assert_eq!(
        (born.owned(), born.covered()),
        ("tick 1".into(), "tick 4".into())
    );
    for (behind, check) in [(3, "restart: refused Unheld"), (9, RETAINED)] {
        let new = Start::created(runs(Some(behind)), (4, 5));
        new.show("a new shard, the process ends inside its first acquisition");
        assert_eq!(
            (new.owned(), new.covered()),
            ("never".into(), "never".into())
        );
        assert_eq!((new.tried(check), new.units), (1, RUN_TICKS - 1));
    }
    let taken = Start::created(runs(Some(12)), (4, 5));
    assert_eq!(
        (taken.owned(), taken.covered()),
        ("tick 9".into(), "tick 11".into())
    );
    assert_eq!(taken.record().standby, Some(host(5)));
}

const RESTART_STOPS: [&str; 9] = [
    "device start",
    "device ready",
    "device host id",
    "device report",
    "store shard",
    "device self preempt",
    "device report",
    "store page 0",
    "store page 1",
];

#[test]
fn a_restart_that_ends_at_any_of_its_own_stops_is_completed_by_the_third_start() {
    for first in [6, 14] {
        for behind in 1..=RESTART_STOPS.len() {
            let ended = Start::run(Case {
                ends_again: Some(behind),
                ..runs(Some(first))
            });
            ended.show(
                "the first start ends, and the restart behind it ends at one of its own stops",
            );
            let effects = RESTART_STOPS[..behind].join(", ");
            let second = format!("effects of the second start: {effects}");
            assert!(ended.state.contains(&second), "{:?}", ended.state);
            assert_eq!((ended.starts.len(), ended.late), (3, 0));
            assert_eq!(ended.attempts.get("restart: completed"), Some(&1));
            assert_eq!(ended.process, Process::Serving);
            let attempts = if behind >= 5 { 3 } else { 2 };
            assert_eq!(
                (ended.owned(), ended.record().attempts),
                ("tick 70".into(), attempts)
            );
            assert_eq!((ended.overdue(), ended.unwell()), (0, 0));
            assert!(["tick 73", "tick 74"].contains(&ended.covered().as_str()));
        }
    }
}

mod takeover_ends;
