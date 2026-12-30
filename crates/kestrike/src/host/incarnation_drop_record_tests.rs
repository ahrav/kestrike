//! Two incarnations of an owner run through [`incarnate`]. The first incarnation attempts to clear the named
//! checkpoint in `fall_back`. A case names the recovery status the second starts from: the status the first
//! left in memory, the status of no attempt, or the status the state directory's owner lock, taken anew, reads
//! from the record the first incarnation's writer kept.

use std::path::Path;

use super::*;
use crate::bind::{DROP_RECORD_NAME, OwnerLock};
use crate::failover::report::alarm_tests::fired_on_entries;
use crate::failover::report::tests::carried;
use crate::failover::report::{FellBack, Gauge, Metadata, VolumeEntry};
use crate::failover::rollout::tests::{self as zone, Hosted};
use crate::failover::rollout::{Action, Gate, Grade, Reason, State as Wave, grade};
use crate::host::config::tests::Scratch;
use crate::host::fallback::Held as Hold;
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event as Supervised, Output, PUBLISH_TRIES, Policy, Terms,
    Unpublished,
};
use crate::storage::IO_UNIT;
use crate::storage::warm_sim::{block_unit, region};

const REPORT_US: u64 = 1_000;
const STEP_US: u64 = 100_000;
const PID: u32 = 7;
const TURNS: u32 = 300;
const OTHER: (u64, u64) = (9_001, 9_002);

/// The recovery status the second incarnation starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Caller {
    /// The status the first incarnation left.
    Carries,
    /// `RecoveryStatus::NO_ATTEMPT`.
    Process,
    /// The status the owner lock of the state directory, taken anew behind the first incarnation's end, reads
    /// from the record that incarnation's writer kept (`OwnerLock::kept_status`). The first incarnation's
    /// writer owns the directory's owner lock and keeps the record through it.
    Reads,
}

/// What a case runs where the first incarnation's bring-up ended short, with the world's store and the log
/// of that incarnation's store client.
type AtShort = Box<dyn Fn(&Shared, &MemLog)>;

/// What a case runs between the two incarnations, with the state directory and the world.
type Between = Box<dyn FnOnce(&Path, &World)>;

/// How a case crosses from the first incarnation to the second.
struct Crossing {
    caller: Caller,
    /// Runs where the first incarnation's bring-up ended short, ahead of its fallback.
    short: AtShort,
    /// Under [`Caller::Reads`], makes the first incarnation's writer keep nothing, and the case write the
    /// record it was given through the owner lock behind that incarnation's end.
    late: bool,
    /// Runs between the two incarnations.
    between: Between,
}

impl Crossing {
    /// A crossing behind a clear that commits and is answered, with nothing done between the two.
    fn plain(caller: Caller) -> Self {
        Self {
            caller,
            short: Box::new(|_, _| {}),
            late: false,
            between: Box::new(|_, _| {}),
        }
    }
}

/// What the first incarnation left, read ahead of the drop of what it ran with.
#[derive(Debug, Clone, PartialEq, Eq)]
struct First {
    exit: Exit,
    fallback: Option<Fell>,
    /// Whether a final status came back unpublished.
    unpublished: bool,
    /// The cold-fallback record of the recovery status the incarnation left in memory.
    fell: Option<FellBack>,
}

#[derive(Debug, Clone)]
struct Sealed {
    incarnation: u64,
    entry: Option<VolumeEntry>,
    record: ShardRecord,
    carried: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Read {
    incarnation: u64,
    entry: bool,
    load_refusal: Option<LoadRefusal>,
    grade: Grade,
    state: Wave,
    reason: Option<Reason>,
    unreleased: bool,
}

struct Hosting {
    agent: Agent,
    placement: [(Host, Partition); 4],
    link: &'static Link,
    store: Shared,
    now: u64,
    running: u64,
    took: Vec<Status>,
    sealed: Vec<Sealed>,
    zone: zone::World,
    gate: Gate,
    restart: Action,
    reads: Vec<Read>,
}

impl Hosting {
    fn over(world: &World, link: &'static Link) -> Self {
        let record = shard_now(&world.store);
        let own = record.owner;
        let agent = Agent::new(
            (&HostGate::qualified(), &Source::INITIAL),
            (own, boot_of(own), 1_000),
            watch_bounds(),
            keys(own),
            reporting(own, REPORT_US),
        )
        .unwrap();
        let placement = [own, c_host(), host(21), host(22)].map(|host| (host, Partition(1)));
        let mut around = zone::World::new();
        around.records.clear();
        around.entries.clear();
        around.states.clear();
        let placed = [
            (own, 5, zone::A),
            (c_host(), 6, zone::B),
            (host(OTHER.0), 7, zone::A),
            (host(OTHER.1), 8, zone::B),
        ];
        for (number, partition, color) in placed {
            let hosted = Hosted {
                placement: zone::placed(partition, color),
                digest: Some(zone::OLD),
                boot: 1,
                sequence: 1,
                fresh: true,
                reported: true,
                recovery: Gauge::known(0, 1),
                schema: crate::failover::report::SCHEMA,
            };
            around.hosts.insert(number, hosted);
        }
        around.put(zone::sixth(OTHER.0, OTHER.1));
        around.put(record);
        let mut gate = zone::gate();
        around.later(20);
        let command = zone::start(zone::A, zone::release(1, zone::NEW));
        let started = zone::tick(&mut gate, &mut around, vec![command]);
        let [restart] = started.admitted[..] else {
            panic!("the start admits one restart: {started:?}");
        };
        assert_eq!((restart.host, restart.shard.0), (own, record.shard));
        assert_eq!(restart.shard.2, record.attempts);
        let hosted = around.hosts.get_mut(&own).expect("the owner's host");
        hosted.digest = Some(zone::NEW);
        hosted.boot += 1;
        Self {
            agent,
            placement,
            link,
            store: world.store.clone(),
            now: 0,
            running: 0,
            took: Vec::new(),
            sealed: Vec::new(),
            zone: around,
            gate,
            restart,
            reads: Vec::new(),
        }
    }

    fn turn(&mut self, by_us: u64) -> Vec<Status> {
        self.now += by_us;
        let statuses: Vec<Status> = self.link.status.take().into_iter().collect();
        let record = shard_now(&self.store);
        let synced = Synced {
            records: &[record],
            directory: &directory(1, &self.placement),
        };
        let inputs = Turn {
            statuses: &statuses,
            sync: Some(synced),
            clock: clock(self.now),
            ..Turn::NONE
        };
        let out = self.agent.turn(self.now, inputs);
        self.took.extend(statuses.iter().copied());
        if let Some(report) = &out.report {
            let report = Reader::default().accept(report, reader_key).unwrap();
            let mut entries = report.entries.iter().filter(|e| e.shard == record.shard);
            let entry = entries.next().copied();
            assert!(entries.next().is_none(), "one entry of the shard a report");
            let sealed = Sealed {
                incarnation: self.running,
                entry,
                record,
                carried: carried(record.owner, &report.entries).len(),
            };
            self.read(&sealed);
            self.sealed.push(sealed);
        }
        statuses
    }

    fn read(&mut self, sealed: &Sealed) {
        let shard = sealed.record.shard;
        self.zone.records.insert(shard, sealed.record);
        match sealed.entry {
            Some(entry) => {
                self.zone.unreported.retain(|at| *at != shard);
                self.zone.entries.insert(shard, entry);
            }
            None if !self.zone.unreported.contains(&shard) => self.zone.unreported.push(shard),
            None => {}
        }
        self.zone.later(20);
        let outcome = zone::tick(&mut self.gate, &mut self.zone, Vec::new());
        let graded = grade(&self.restart, &self.zone.observation(), &zone::bounds());
        let restart = self.restart.id;
        self.reads.push(Read {
            incarnation: sealed.incarnation,
            entry: sealed.entry.is_some_and(|entry| !short(&entry)),
            load_refusal: sealed.entry.and_then(|entry| entry.load_refusal),
            grade: graded,
            state: outcome.state,
            reason: outcome.reason,
            unreleased: self.gate.unreleased().any(|action| action.id == restart),
        });
    }
}

struct Across {
    first: First,
    second: Ran,
    label: Option<Label>,
    incarnations: [u64; 2],
    backoff_us: u64,
    records: [ShardRecord; 3],
    took: Vec<Status>,
    sealed: Vec<Sealed>,
    reads: Vec<Read>,
    last: (Wave, Option<Reason>),
    /// Whether the shard record named a checkpoint at each write of the record through the owner lock, under
    /// [`Caller::Reads`]: the write of the first incarnation's writer, or under a late crossing the case's
    /// own write behind that incarnation's end.
    named: Vec<bool>,
    /// The record's bytes as the first incarnation left them in the state directory, `None` for no file.
    kept: Option<Vec<u8>>,
    /// The cold-fallback record of the status the second incarnation started from, and under
    /// [`Caller::Reads`] the line of a record that did not read.
    started: (Option<FellBack>, Option<String>),
}

fn watching(hosting: &Rc<RefCell<Hosting>>, core: &Rc<RefCell<Core>>) -> Reading<'static> {
    let (hosting, core) = (Rc::clone(hosting), Rc::clone(core));
    Box::new(move |_, _, _| {
        for status in hosting.borrow_mut().turn(100) {
            let _ = core.borrow_mut().step(Supervised::status(&status));
        }
    })
}

fn policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 12_000_000,
        start_us: 40_000_000,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).unwrap()
}

fn started(
    hosting: &Rc<RefCell<Hosting>>,
    core: &Rc<RefCell<Core>>,
) -> (Incarnation, Option<Label>) {
    let now_us = hosting.borrow().now;
    let out = core.borrow_mut().step(Supervised::Tick { now_us });
    let Some(Output::Start {
        incarnation, ended, ..
    }) = out
    else {
        panic!("the core answered a due tick with {out:?}");
    };
    hosting.borrow_mut().running = incarnation.get();
    (incarnation, ended)
}

fn across(caller: Caller) -> Across {
    crossed(Crossing::plain(caller))
}

fn crossed(crossing: Crossing) -> Across {
    // The fixture and a case's hook hold the state directory's owner lock through a file of their own, drop
    // it and take it anew. A child forked while such a file is open holds a copy of it until it executes,
    // and the lock with the copy, so a take of the lock behind that fork would refuse. The membership keeps
    // each start behind `spawn_quiet` away from ahead of the fixture's first lock to behind its last.
    let _live = crate::bind::fixture::Live::enter();
    let Crossing {
        caller,
        short,
        late,
        between,
    } = crossing;
    let world = World::warm(true);
    rewrite(&world.store, |record| ShardRecord {
        standby: Some(c_host()),
        ..record
    });
    let link: &'static Link = Box::leak(Box::default());
    let before = shard_now(&world.store);
    let hosting = Rc::new(RefCell::new(Hosting::over(&world, link)));
    let core = Rc::new(RefCell::new(
        Core::new(policy(), Incarnation::new(1), &Source::INITIAL).unwrap(),
    ));
    let mut keeper = Unpublished::new();
    hosting.borrow_mut().turn(100);

    let state = Scratch::new("drop-record");
    let dir = state.path("");
    let named = Rc::new(RefCell::new(Vec::new()));
    let given = Rc::new(Cell::new(None::<DropRecord>));
    let keep_drop: Keeping = match caller {
        Caller::Reads if late => {
            let given = Rc::clone(&given);
            Box::new(move |record| {
                given.set(Some(*record));
                Ok(())
            })
        }
        Caller::Reads => {
            let lock = OwnerLock::acquire(&dir).expect("the owner lock");
            let (store, named) = (world.store.clone(), Rc::clone(&named));
            Box::new(move |record| {
                let standing = names_checkpoint(&store);
                named.borrow_mut().push(standing);
                lock.keep_drop(record)
            })
        }
        Caller::Carries | Caller::Process => Box::new(|_| Ok(())),
    };
    let (incarnation, ended) = started(&hosting, &core);
    let log = MemLog::default();
    let (store, planted) = (world.store.clone(), log.clone());
    let drive = Drive {
        run: (PID, incarnation),
        ended,
        log: log.clone(),
        short: Box::new(move || short(&store, &planted)),
        keep_drop,
        reading: watching(&hosting, &core),
        ..Drive::plain()
    };
    let ran = super::incarnation(&world, link, drive);
    log.unwind.set(false);
    let ending = ran
        .ending
        .as_ref()
        .expect("a restart role runs its sequence");
    let label = Some(Label::from(&ending.exit));
    let unpublished = ending.unpublished.clone();
    let first = First {
        exit: ending.exit.clone(),
        fallback: ending.fallback.clone(),
        unpublished: unpublished.is_some(),
        fell: ran.status.fallen_back(),
    };
    let left = ran.status;
    // The first incarnation's values end here: its writer and the owner lock went with its drive. Two things
    // of it stay with the case: `left`, a copy of its recovery status, which only `Caller::Carries` hands
    // the second incarnation, and the case's own handle of the store client's log, which nothing reads
    // behind this point. The state directory and the world go on.
    drop(ran);
    if let Some(record) = given.take() {
        let lock = OwnerLock::acquire(&dir).expect("the owner lock");
        let standing = names_checkpoint(&world.store);
        named.borrow_mut().push(standing);
        lock.keep_drop(&record)
            .expect("the record, behind the clear");
    }
    let ended_us = hosting.borrow().now;
    let mut out = keeper.end(
        &mut core.borrow_mut(),
        incarnation,
        ended_us,
        label,
        unpublished,
    );
    while let Some(Output::Publish { incarnation }) = out {
        let accepted =
            (keeper.status(incarnation)).is_some_and(|status| link.status.publish(*status));
        out = core.borrow_mut().step(Supervised::Published {
            incarnation,
            accepted,
        });
    }
    let Some(Output::Wake { at_us }) = out else {
        panic!("the core answered an end with {out:?}");
    };
    let after = shard_now(&world.store);
    loop {
        let now = hosting.borrow().now;
        if now >= at_us {
            break;
        }
        let statuses = hosting.borrow_mut().turn(STEP_US.min(at_us - now));
        for status in statuses {
            let _ = core.borrow_mut().step(Supervised::status(&status));
        }
    }

    let kept = std::fs::read(dir.join(DROP_RECORD_NAME)).ok();
    between(&dir, &world);
    let (next, given) = started(&hosting, &core);
    let (recovery, line, keep_drop): (_, _, Keeping) = match caller {
        Caller::Carries => (left, None, Box::new(|_| Ok(()))),
        Caller::Process => (RecoveryStatus::NO_ATTEMPT, None, Box::new(|_| Ok(()))),
        Caller::Reads => {
            let lock = OwnerLock::acquire(&dir).expect("the owner lock, taken anew");
            let (status, line) = lock.kept_status();
            (status, line, Box::new(move |record| lock.keep_drop(record)))
        }
    };
    let mut turns = 0;
    let drive = Drive {
        run: (PID, next),
        ended: given,
        recovery,
        keep_drop,
        entered: true,
        hooked: Some(Box::new(move |_| {
            turns += 1;
            (turns > TURNS).then_some(Exit::Stopped)
        })),
        reading: watching(&hosting, &core),
        ..Drive::plain()
    };
    let second = super::incarnation(&world, link, drive);
    for _ in 0..5 {
        hosting.borrow_mut().turn(REPORT_US);
    }
    let last = shard_now(&world.store);
    let mut hosting = hosting.borrow_mut();
    let state = (hosting.reads.last()).map_or((Wave::Idle, None), |read| (read.state, read.reason));
    Across {
        first,
        second,
        label: given,
        incarnations: [incarnation.get(), next.get()],
        backoff_us: at_us - ended_us,
        records: [before, after, last],
        took: std::mem::take(&mut hosting.took),
        sealed: std::mem::take(&mut hosting.sealed),
        reads: std::mem::take(&mut hosting.reads),
        last: state,
        named: named.take(),
        kept,
        started: (recovery.fallen_back(), line),
    }
}

const DROPPED: (Option<LoadRefusal>, Option<LoadCause>) =
    (Some(LoadRefusal::StaleWrite), Some(LoadCause::Saved));

fn first_of(run: &Across) -> (Vec<Phase>, Vec<&Sealed>) {
    let [first, _] = run.incarnations;
    let phases = (run.took.iter())
        .filter(|status| status.incarnation.get() == first)
        .map(|status| status.phase)
        .collect();
    let sealed = (run.sealed.iter())
        .filter(|sealed| sealed.incarnation == first)
        .collect();
    (phases, sealed)
}

fn second_of(run: &Across) -> Vec<&Sealed> {
    let [_, second] = run.incarnations;
    (run.sealed.iter())
        .filter(|sealed| sealed.incarnation == second)
        .collect()
}

fn cleared(run: &Across) {
    assert!(
        matches!(run.first.exit, Exit::Held { .. }),
        "{:?}",
        run.first.exit
    );
    assert!(
        matches!(run.first.fallback, Some(Fell::Back(Fallback::Dropped(_)))),
        "{:?}",
        run.first.fallback
    );
    assert!(!run.first.unpublished);
    let [before, after, last] = run.records;
    assert!(before.checkpoint.is_some());
    assert_eq!(
        (after.attempts, after.checkpoint),
        (before.attempts + 1, None)
    );
    assert_eq!(
        (last.attempts, last.checkpoint),
        (before.attempts + 2, None)
    );
    let fell = run.first.fell;
    assert_eq!(
        fell.map(|fell| (Some(fell.refusal), Some(fell.cause))),
        Some(DROPPED)
    );
    let (phases, sealed) = first_of(run);
    assert_eq!(phases, [Phase::Starting]);
    assert!(!sealed.is_empty());
    for sealed in sealed {
        assert_eq!((sealed.entry, sealed.carried), (None, 0), "{sealed:?}");
    }
    assert_eq!((run.label, run.backoff_us), (Some(Label::Held), BACKOFF_US));
    opened_cold(run);
}

/// The second incarnation opened cold and served until the case's stop.
fn opened_cold(run: &Across) {
    let cold = run.second.ending.as_ref().expect("the second ending");
    assert_eq!(cold.exit, Exit::Stopped);
    assert!(
        matches!(run.second.opened, Some(Opening::Cold(..))),
        "{:?}",
        run.second.opened
    );
}

fn short(entry: &VolumeEntry) -> bool {
    let bare = VolumeEntry::unobserved(entry.volume, entry.shard);
    let labelled = VolumeEntry {
        phase: entry.phase,
        ended: entry.ended,
        ..bare
    };
    *entry == labelled
}

fn cold_entries(run: &Across) -> Vec<(&Sealed, VolumeEntry)> {
    let entries = entries(run);
    for (_, entry) in &entries {
        assert_eq!(
            (entry.metadata, entry.ended, entry.retention, entry.served),
            (Some(Metadata::Open), run.label, None, Some(0))
        );
    }
    entries
}

/// The second incarnation's entries that report more than its phase and its label, each with the report that
/// sealed it.
fn entries(run: &Across) -> Vec<(&Sealed, VolumeEntry)> {
    let entries: Vec<_> = (second_of(run).into_iter())
        .filter_map(|sealed| sealed.entry.map(|entry| (sealed, entry)))
        .filter(|(_, entry)| !short(entry))
        .collect();
    assert!(!entries.is_empty());
    entries
}

#[test]
fn a_cold_incarnation_given_the_clearing_incarnation_s_status_reports_the_refusal_and_halts_the_gate()
 {
    let run = across(Caller::Carries);
    cleared(&run);
    for (sealed, entry) in cold_entries(&run) {
        assert_eq!((entry.load_refusal, entry.load_cause), DROPPED);
        assert_eq!(sealed.carried, 1);
        assert_eq!(fired_on_entries("load-refused", &[entry]), 1);
    }
    halts_on_the_refusal(&run);
}

/// Each read of the gate over an entry that carries a load refusal grades the restart unhealthy for load
/// damage and halts the wave with the restart unreleased, and the wave ends halted.
fn halts_on_the_refusal(run: &Across) {
    let refused: Vec<_> = (run.reads.iter())
        .filter(|read| read.load_refusal.is_some())
        .collect();
    assert!(!refused.is_empty());
    for read in refused {
        assert_eq!(read.grade, Grade::Unhealthy(Reason::LoadDamage));
        assert_eq!(
            (read.state, read.reason, read.unreleased),
            (Wave::Halted, Some(Reason::LoadDamage), true)
        );
    }
    assert_eq!(run.last, (Wave::Halted, Some(Reason::LoadDamage)));
}

#[test]
fn a_cold_incarnation_given_no_attempt_reports_no_refusal_and_halts_the_gate_as_load_damage() {
    let run = across(Caller::Process);
    cleared(&run);
    assert_eq!(run.second.status.fallen_back(), None);
    for (sealed, entry) in cold_entries(&run) {
        assert_eq!((entry.load_refusal, entry.load_cause), (None, None));
        assert_eq!(sealed.carried, 0);
        assert_eq!(fired_on_entries("load-refused", &[entry]), 0);
    }
    halts_on_the_cold_open(&run);
}

/// No report of the crossing carries a cold fallback; each read of the gate over an entry of the cold open
/// grades the restart unhealthy for load damage and halts the wave with the restart unreleased, each read
/// ahead of such an entry stays inconclusive, and the wave ends halted.
fn halts_on_the_cold_open(run: &Across) {
    assert!(run.sealed.iter().all(|sealed| sealed.carried == 0));
    let [first, _] = run.incarnations;
    for read in &run.reads {
        assert!(read.unreleased, "{read:?}");
        let expected = match read.entry {
            true => (
                Grade::Unhealthy(Reason::LoadDamage),
                Wave::Halted,
                Some(Reason::LoadDamage),
            ),
            false => (Grade::Inconclusive, Wave::Verifying, Some(Reason::Canary)),
        };
        assert_eq!((read.grade, read.state, read.reason), expected, "{read:?}");
        assert!(!(read.entry && read.incarnation == first), "{read:?}");
    }
    assert!(run.reads.iter().any(|read| read.entry));
    assert_eq!(run.last, (Wave::Halted, Some(Reason::LoadDamage)));
}

/// The refusal and the cause of the warm volume's damaged load, as a recovery status notes them.
const FELL: FellBack = FellBack {
    refusal: LoadRefusal::StaleWrite,
    cause: LoadCause::Saved,
};

/// The generation and the owner of the warm volume's shard record.
const TENURE: (u64, u64) = (3, 11);

/// The record of the first restart's clear, written by hand: the version 1; the code 9 of
/// `LoadRefusal::StaleWrite`, the ninth refusal its type declares, and the code 1 of the cause `Saved`; two
/// zero bytes; the generation 3 and the owner 11 of [`TENURE`] and `E` = 5, the restart's bump of the warm
/// volume's `E` = 4, each little-endian; and the crc32c of those 28 bytes, `0x7830EF03`, worked apart from
/// the crate, bit by bit over the reflected Castagnoli polynomial `0x82F63B78`.
const KEPT: [u8; 32] = [
    1, 0, 0, 0, 9, 1, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 11, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0x03,
    0xEF, 0x30, 0x78,
];

/// The second incarnation's entries read the refusal and the cause of the cleared checkpoint, and the row
/// `load-refused` fires once on each.
fn reports_the_clear(run: &Across) {
    for (sealed, entry) in cold_entries(run) {
        assert_eq!(
            (entry.load_refusal, entry.load_cause),
            (Some(LoadRefusal::StaleWrite), Some(LoadCause::Saved))
        );
        assert_eq!(sealed.carried, 1);
        assert_eq!(fired_on_entries("load-refused", &[entry]), 1);
    }
}

/// The entries read neither field, and the row `load-refused` fires on none.
fn reports_none(entries: Vec<(&Sealed, VolumeEntry)>) {
    for (sealed, entry) in entries {
        assert_eq!((entry.load_refusal, entry.load_cause), (None, None));
        assert_eq!(sealed.carried, 0);
        assert_eq!(fired_on_entries("load-refused", &[entry]), 0);
    }
}

/// Whether the shard record the store holds names a checkpoint, read with no store request, so an arm a case
/// scheduled stays for the fallback's own write.
fn names_checkpoint(store: &Shared) -> bool {
    let held = store.0.borrow();
    let record = (held.current(&Key::Shard(shard()))).and_then(|item| {
        <ShardRecord as crate::failover::records::Record>::decode(&item.value).ok()
    });
    record.is_some_and(|record| record.checkpoint.is_some())
}

/// Puts the true bytes of the warm volume's suffix block back into the world's medium: the block of a
/// volume written with no damage.
fn restore(world: &World) {
    let (_, sound, _) = warm_volume_with(false);
    let at = block_unit(region()) as usize * IO_UNIT;
    let medium = world.media.as_ref().expect("the warm volume's medium");
    medium.borrow_mut()[at..at + IO_UNIT].copy_from_slice(&sound.borrow()[at..at + IO_UNIT]);
}

/// The rule of the record's order over one crossing: the record was written through the owner lock once, at
/// a shard record that still named the checkpoint, and that write left the record. `named` holds, for each
/// write of the record through the lock, whether the shard record named a checkpoint at that write, and
/// `kept` the record's bytes as the first incarnation left them.
fn kept_ahead(named: &[bool], kept: Option<&[u8]>) -> Result<(), &'static str> {
    match (named, kept) {
        ([true], Some(_)) => Ok(()),
        ([true], None) => Err("the record's write left no record"),
        ([], _) => Err("the record was not written"),
        _ => Err("the record was written behind the clear"),
    }
}

/// The first incarnation left the record of [`KEPT`], written ahead of its clear ([`kept_ahead`]).
fn kept(run: &Across) {
    assert_eq!(kept_ahead(&run.named, run.kept.as_deref()), Ok(()));
    assert_eq!(run.kept.as_deref(), Some(&KEPT[..]));
}

/// Control of [`kept_ahead`]: a record that is published behind the clear fails the rule. The fallback
/// calls the composition's writer ahead of its clear here as in every crossing; that writer keeps nothing
/// and answers `Ok`, and the case writes the record the writer was given, through the owner lock, once the
/// clear has committed. The control so delays the record's publication behind the commit and leaves the
/// fallback's call of its writer where it stands: it holds the rule to the place of the record's write, and
/// shows nothing of the place of that call.
#[test]
fn control_a_record_written_behind_its_clear_fails_the_rule_of_the_record_s_order() {
    let run = crossed(Crossing {
        late: true,
        ..Crossing::plain(Caller::Reads)
    });
    cleared(&run);
    assert_eq!(
        kept_ahead(&run.named, run.kept.as_deref()),
        Err("the record was written behind the clear")
    );
}

/// The cause stands across the end of the owner that cleared. The first incarnation's writer owns the owner
/// lock of the state directory, and the lock ends with that incarnation's drive. The second incarnation is
/// handed nothing of the first's memory: it starts from what the lock, taken anew, reads of the directory,
/// and the copy of the first's recovery status that the fixture keeps goes to no incarnation under this
/// caller. The record's bytes are [`KEPT`], and each entry of the cold open reports the refusal and
/// the cause. With the record removed between the two, the same crossing reports neither, so the status
/// crosses in the file and in no memory of the process.
#[test]
fn a_cold_owner_reports_the_refusal_that_the_clearing_owner_s_process_kept_in_its_state_directory()
{
    let run = crossed(Crossing::plain(Caller::Reads));
    cleared(&run);
    let [_, cleared_at, _] = run.records;
    assert_eq!(
        (cleared_at.generation.get(), cleared_at.owner.get()),
        TENURE
    );
    kept(&run);
    assert_eq!(run.started, (Some(FELL), None));
    reports_the_clear(&run);
    halts_on_the_refusal(&run);

    let removed = crossed(Crossing {
        between: Box::new(|state, _| {
            std::fs::remove_file(state.join(DROP_RECORD_NAME)).expect("the record's removal");
        }),
        ..Crossing::plain(Caller::Reads)
    });
    cleared(&removed);
    kept(&removed);
    assert_eq!(removed.started, (None, None));
    reports_none(cold_entries(&removed));
    halts_on_the_cold_open(&removed);
}

/// A clear whose answer is unknown, and a clear behind which the store client's log unwinds, are reported
/// by the next owner: the writer's one call found the checkpoint still named in the shard record, so the
/// record stood ahead of the clear, and the first incarnation's own status notes nothing.
#[test]
fn a_clear_that_commits_unanswered_or_ahead_of_an_unwind_is_reported_by_the_next_owner() {
    let unanswered: fn(&Shared, &MemLog) = |store, _| store.schedule(Arm::Timeout { commit: true });
    let unwinds: fn(&Shared, &MemLog) = |_, log| log.unwind.set(true);
    let unknown = Some(Fell::Back(Fallback::Refused(StoreError::Unknown)));
    let rows = [
        (unanswered, unknown, Label::Held),
        (unwinds, Some(Fell::Unwound), Label::Rerun),
    ];
    for (short, fallback, label) in rows {
        let run = crossed(Crossing {
            short: Box::new(short),
            ..Crossing::plain(Caller::Reads)
        });
        assert_eq!(run.first.fallback, fallback);
        assert_eq!(
            run.first.fell, None,
            "the note in memory stays behind the store's answer"
        );
        kept(&run);
        let [before, after, last] = run.records;
        assert_eq!(
            (after.attempts, after.checkpoint),
            (before.attempts + 1, None),
            "the clear committed"
        );
        assert_eq!(
            (last.attempts, last.checkpoint),
            (before.attempts + 2, None)
        );
        assert_eq!(run.label, Some(label));
        assert_eq!(run.started, (Some(FELL), None));
        opened_cold(&run);
        reports_the_clear(&run);
    }
}

/// A clear that did not commit is reported as none. Another writer moves the shard record ahead of the
/// fallback, so the store refuses the clear behind the record's write and the checkpoint stays named. With
/// the suffix block's true bytes back in the medium the next owner starts from the record, loads warm, and
/// its entries read neither field: the record is no proof of a clear.
#[test]
fn a_record_kept_ahead_of_a_clear_the_store_refused_is_reported_by_no_warm_load_behind_it() {
    let run = crossed(Crossing {
        short: Box::new(|store, _| {
            rewrite(store, |record| ShardRecord {
                standby: None,
                ..record
            });
        }),
        between: Box::new(|_, world| restore(world)),
        ..Crossing::plain(Caller::Reads)
    });
    assert!(
        matches!(
            run.first.fallback,
            Some(Fell::Back(Fallback::Refused(StoreError::Refused(_))))
        ),
        "{:?}",
        run.first.fallback
    );
    kept(&run);
    let [before, after, last] = run.records;
    assert!(before.checkpoint.is_some());
    assert_eq!(
        (after.attempts, after.checkpoint),
        (before.attempts + 1, before.checkpoint),
        "the checkpoint stays named"
    );
    assert_eq!(
        (last.attempts, last.checkpoint),
        (before.attempts + 2, before.checkpoint)
    );
    assert_eq!(run.started, (Some(FELL), None));
    assert!(
        matches!(run.second.opened, Some(Opening::Warm(..))),
        "{:?}",
        run.second.opened
    );
    // The reports sealed behind the second start hold the first incarnation's held final status until the
    // second's own status takes its row; the entries of the warm open are the ones that read metadata open.
    let warm: Vec<_> = (entries(&run).into_iter())
        .filter(|(_, entry)| entry.metadata == Some(Metadata::Open))
        .collect();
    assert!(!warm.is_empty());
    for (_, entry) in &warm {
        assert!(
            entry.retention.is_some(),
            "a warm load's account: {entry:?}"
        );
    }
    reports_none(warm);
}

/// A fallback whose record is not kept sends no clear: the shard record keeps its checkpoint behind the
/// restart's bump alone, the fallback answers the hold of the record, and the held final status goes out to
/// the free cell as behind every hold. The store requests the incarnation had issued at the writer's call are
/// reads of the volume record, of the shard record and of the shard's coverage pages, and three writes: the
/// restart's bump of the shard record, whose value still names the checkpoint, and one of each of the two
/// coverage pages. Between that call and its stop the incarnation issued no further request, and behind the
/// stop none. The status the cell takes names the held tenure as its target, and its entry reads the held
/// phase and its label, an unloadable load, and the load's refusal and cause.
#[test]
fn a_fallback_whose_record_is_not_kept_sends_no_clear_and_hands_the_held_final_status_over() {
    let world = World::warm(true);
    let link: &'static Link = Box::leak(Box::default());
    let calls = Rc::new(RefCell::new(Vec::new()));
    let given = Rc::clone(&calls);
    // The requests the world's store has taken ahead of the incarnation, and the store for the writer's count.
    let (store, seeded) = (world.store.clone(), world.store.0.borrow().asked());
    let drive = Drive {
        keep_drop: Box::new(move |record| {
            let asked = store.0.borrow().asked() - seeded;
            given.borrow_mut().push((*record, asked));
            Err(std::io::Error::other(
                "the state directory refused the record",
            ))
        }),
        ..Drive::plain()
    };
    let ran = incarnation(&world, link, drive);
    let commits = (world.store.0.borrow()).commit_count(&Key::Shard(shard()));
    let record = shard_now(&world.store);
    assert_eq!(
        (commits, record.attempts, record.checkpoint.is_some()),
        (2, 5, true),
        "the seed and the restart's bump: no clear was sent"
    );
    let ending = ran.ending.expect("a restart role runs its sequence");
    assert_eq!(
        ending.fallback,
        Some(Fell::Back(Fallback::Held(Hold::Record)))
    );
    let cleared = Target {
        generation: ShardGeneration::new(TENURE.0).expect("a generation"),
        owner: Host::new(TENURE.1).expect("a host"),
        attempts: 5,
    };
    let record = DropRecord {
        fell_back: FELL,
        tenure: cleared,
    };
    // Each store request ahead of the stop by its kind; a write of the shard record is the restart's bump
    // where its value names a checkpoint, and a clear where it names none.
    let trace: Vec<&str> = (ran.before_stop.iter())
        .filter_map(|request| match request {
            Request::Read(Key::Volume(_)) => Some("volume"),
            Request::Read(Key::Shard(_)) => Some("shard"),
            Request::Read(Key::Page(..)) => Some("page"),
            Request::Write(Key::Page(..), _) => Some("page-write"),
            Request::Write(Key::Shard(_), Write::Exact { value, .. }) => {
                let written = <ShardRecord as crate::failover::records::Record>::decode(value);
                let named = written.is_ok_and(|written| written.checkpoint.is_some());
                Some(if named { "bump" } else { "clear" })
            }
            Request::Device(_) => None,
            _ => Some("other"),
        })
        .collect();
    let reads = ["volume", "shard", "page"];
    let writes: Vec<&str> = (trace.iter().copied())
        .filter(|kind| !reads.contains(kind))
        .collect();
    assert_eq!(writes, ["bump", "page-write", "page-write"], "{trace:?}");
    assert_eq!(
        calls.take(),
        [(record, trace.len() as u64)],
        "the writer's one call, with the load's refusal and cause and the fallback's tenure, behind every \
         store request the incarnation issued ahead of its stop"
    );
    assert_eq!(ran.recorder.take(), [], "no store request behind the stop");
    assert_eq!(ran.status.fallen_back(), None);
    assert_eq!(ran.events, ["short", "handed", "told", "stop"]);
    assert_eq!(
        (ran.custody, ending.stopped),
        (Some(Handed::Driver), Stopped::Custody(Ok(()))),
        "the driver reaches the caller's stop"
    );
    assert!(ending.unpublished.is_none());
    let last = link.status.take().expect("the cell took the final status");
    assert_eq!(
        (last.phase, last.ended, last.run()),
        (Phase::Held, Some(Label::Held), run(2))
    );
    assert_eq!((last.tenure, last.target), (None, Some(cleared)));
    let entry = last.entry.expect("the final status's entry");
    assert!(entry.held_load(), "{entry:?}");
    assert_eq!(
        (entry.phase, entry.ended),
        (Some(Phase::Held), Some(Label::Held))
    );
    assert_eq!(
        (entry.metadata, entry.load_refusal, entry.load_cause),
        (
            Some(Metadata::Unloadable),
            Some(FELL.refusal),
            Some(FELL.cause)
        )
    );
    assert_eq!(fired_on_entries("load-refused", &[entry]), 1);
}

/// The stale rule holds over a record that is read. Behind a committed clear the record is written again
/// under another generation, under another owner, and at the next owner's own `E`: each reads into the
/// status the second incarnation starts from, and no entry of its cold open reports it.
#[test]
fn a_record_of_another_generation_of_another_owner_or_of_the_next_owner_s_own_attempt_is_reported_on_no_entry()
 {
    let others: [fn(Target) -> Target; 3] = [
        |cleared| Target {
            generation: ShardGeneration::new(cleared.generation.get() + 1).expect("a generation"),
            ..cleared
        },
        |cleared| Target {
            owner: c_host(),
            ..cleared
        },
        |cleared| Target {
            attempts: cleared.attempts + 1,
            ..cleared
        },
    ];
    for other in others {
        let run = crossed(Crossing {
            between: Box::new(move |state, world| {
                let cleared = Target::of(&shard_now(&world.store));
                assert_eq!(
                    (
                        cleared.generation.get(),
                        cleared.owner.get(),
                        cleared.attempts
                    ),
                    (TENURE.0, TENURE.1, 5)
                );
                let record = DropRecord {
                    fell_back: FELL,
                    tenure: other(cleared),
                };
                let lock = OwnerLock::acquire(state).expect("the owner lock");
                lock.keep_drop(&record).expect("the record, written again");
            }),
            ..Crossing::plain(Caller::Reads)
        });
        cleared(&run);
        kept(&run);
        assert_eq!(run.started, (Some(FELL), None), "the record reads");
        reports_none(cold_entries(&run));
        halts_on_the_cold_open(&run);
    }
}

/// A record that does not read holds no volume back and reports no value: over a record cut to 31 bytes and
/// over one whose refusal's code reads 10 where it read 9, the lock gives the status of no attempt beside
/// the line that names the record and the refusing check, the second incarnation opens cold, and its entries
/// read neither field.
#[test]
fn a_record_that_does_not_read_gives_its_line_holds_no_start_back_and_reports_no_value() {
    let cut: fn(&mut Vec<u8>) = |bytes| bytes.truncate(31);
    let changed: fn(&mut Vec<u8>) = |bytes| bytes[4] = 10;
    for (damage, check) in [(cut, "its length check"), (changed, "its checksum")] {
        let run = crossed(Crossing {
            between: Box::new(move |state, _| {
                let file = state.join(DROP_RECORD_NAME);
                if let Ok(mut bytes) = std::fs::read(&file) {
                    damage(&mut bytes);
                    std::fs::write(&file, bytes).expect("the damaged record");
                }
            }),
            ..Crossing::plain(Caller::Reads)
        });
        cleared(&run);
        kept(&run);
        let line = format!(
            "the record checkpoint-drop is not read, and this start reports no cleared checkpoint from it: \
             {check}"
        );
        assert_eq!(run.started, (None, Some(line)));
        reports_none(cold_entries(&run));
        halts_on_the_cold_open(&run);
    }
}
