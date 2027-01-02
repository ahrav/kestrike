//! Power cuts inside a capture pass of the plan's owner on an `ebs` volume. The pass writes its checkpoint in runs of
//! several units, one device command a run, and reads each run back ahead of its Publish. Until that Publish the shard
//! record names another slot, so a restart loads the checkpoint of that slot, whatever the cut left of a run.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::super::{
    LAB, PUBLISHED, Plan, Round, Upload, Volume, get, holding_mib, journal_at_rest, on_threads,
    page_of, planned_on, put, shared_table, tenure_under,
};
use super::{configured, key, object, volume_of};
use crate::bind::DeviceKind;
use crate::failover::records::{CoveragePage, FIRST_SLOT_UNIT, Record};
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::recover::Role;
use crate::host::serve::loop_tests::journal_units;
use crate::net::owner_tests::OWNER;
use crate::net::{Outcome as Fetched, UploadOutcome};
use crate::sim::unwind::caught;
use crate::storage::device::sim::{Attempt, Captured, Fault, HeldCommand, SimControl};
use crate::storage::device::{CommandToken, DeviceRange, Operation};
use crate::storage::page_coverage::decode_entries;
use crate::storage::seeded::SplitMix64;
use crate::storage::store::Key;
use crate::storage::warm_read::walk_at;
use crate::storage::{CacheVersion, IO_UNIT, SECTOR};

/// The objects of a checkpoint of 71 units: unit 0, and 70 units of 41 entries each.
const OBJECTS: u64 = 2_830;
/// The units of each write of the pass: the plan's full run, and the rest of the 71.
const RUNS: [usize; 2] = [64, 7];
/// The key whose INVALIDATE one arm sends while the pass walks.
const REMOVED: u64 = 1_234;
/// The version of the PUTs of the tenure that is cut.
const LAST: u64 = 5;

/// The version that stands of each key.
type Standing = BTreeMap<u64, u64>;

/// A key with the version that a PUT publishes, or with `None` for an INVALIDATE of what stood at the tenure's start.
type Change = (u64, Option<u64>);

/// What the client of one tenure had acknowledged, in order, and its one change in flight.
#[derive(Default)]
struct Ledger {
    start: Standing,
    changes: Vec<Change>,
    /// The changes acknowledged by the last round that found the journal at rest.
    durable: usize,
    flying: Option<Change>,
    /// Whether the client had begun the PUT in flight in a round ahead of the cut's, and lacked its answer at the cut.
    begun: bool,
    /// Whether the owner had published the PUT in flight ahead of the cut.
    published: bool,
    upload: Upload,
    sent: bool,
}

impl Ledger {
    /// What stands behind the first `changes` changes. The one in flight counts as the last.
    fn standing(&self, changes: usize) -> Standing {
        let mut standing = self.start.clone();
        for (n, version) in self.changes.iter().chain(&self.flying).take(changes) {
            match *version {
                Some(version) => standing.insert(*n, version),
                None => standing.remove(n),
            };
        }
        standing
    }

    /// Takes the change in flight one round on, or `next` where none is, and returns the change acknowledged.
    fn turn(&mut self, round: &mut Round<'_, '_>, next: Option<Change>) -> Option<Change> {
        if self.flying.is_none() {
            (self.flying, self.sent) = (next, false);
        }
        let client = &mut round.clients[0];
        let ended = match self.flying {
            None => false,
            Some((n, Some(version))) => {
                let (named, object) = ((key(n), version), object(n, version));
                let outcome = put(client, &mut self.upload, named, &object, round.now).0;
                let published = matches!(outcome, None | Some(UploadOutcome::Published));
                assert!(published, "premise: the PUT of key {n} ends {outcome:?}");
                outcome.is_some()
            }
            Some((n, None)) => {
                let version = self.start[&n];
                self.sent = self.sent || client.invalidate(key(n), 0, version).is_ok();
                let answer = client.take_invalidated();
                answer.is_some_and(|of| (of.key, of.high) == (key(n), version))
            }
        };
        let acknowledged = self.flying.take_if(|_| ended);
        self.changes.extend(acknowledged);
        if journal_at_rest(round) {
            self.durable = self.changes.len();
        }
        acknowledged
    }

    /// Takes in what stands at a cut, ahead of any change to the device: an acknowledgment that reached the client behind
    /// the last round, the journal's rest, and whether the client had begun the PUT in flight and the owner had published
    /// it. A PUT that the turn here begins has no poll to send it ahead of the cut, so it does not count as begun. The
    /// owner counts each PUT that it publishes, so a published one in flight is the one PUT of that count that the client
    /// lacks.
    fn at_cut(&mut self, round: &mut Round<'_, '_>) {
        let begun = self.upload.is_some();
        self.turn(round, None);
        self.begun = begun && self.upload.is_some();
        let puts = self.changes.iter().filter(|(_, version)| version.is_some());
        let lacking = PUBLISHED.get().0.checked_sub(puts.count() as u64);
        let begun = self.begun && self.flying.is_some_and(|(_, version)| version.is_some());
        let counted = lacking == Some(0) || (lacking == Some(1) && begun);
        assert!(
            counted,
            "premise: the owner counts {lacking:?} PUTs beyond the client's, and a begun one is in flight: {begun}"
        );
        self.published = lacking == Some(1);
    }

    /// Holds what a restart served to one prefix of the ledger at or above the durable floor. The PUT in flight counts as
    /// a last change where the owner had published it, and only there. Where the store's page covers the removed key, no
    /// prefix holds that key.
    fn judge(&self, covered: bool, served: &Standing) -> Result<(), String> {
        let most = self.changes.len() + usize::from(self.published);
        let fits = |changes: usize| {
            let mut standing = self.standing(changes);
            standing.retain(|n, _| !covered || *n != REMOVED);
            standing == *served
        };
        if (self.durable..=most).any(fits) {
            return Ok(());
        }
        let last = self.standing(self.changes.len());
        let differ = (0..OBJECTS).filter(|n| last.get(n) != served.get(n));
        let differ = differ.count();
        Err(format!(
            "serves no prefix, and {differ} keys otherwise than the whole ledger"
        ))
    }
}

/// A cut at one run of the pass: each but the last while the run's write waits on the device, and the last behind that
/// write's completion, while the run's read-back waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cut {
    Whole,
    Old,
    /// Each unit lands whole or keeps its old bytes.
    Units(u64),
    /// Each sector lands, keeps its old bytes or holds garbage, as the device draws it.
    Sectors(u64),
    ReadBack,
}

const CUTS: [Cut; 6] = [
    Cut::Whole,
    Cut::Old,
    Cut::Units(1),
    Cut::Units(2),
    Cut::Sectors(3),
    Cut::ReadBack,
];

/// What the medium holds behind a cut at the place of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Landing {
    /// The run's bytes.
    Whole,
    /// The bytes that stood there at the cut.
    Old,
    /// A mix of whole units of the two.
    Units,
    /// A unit that is neither's. `garbage` is whether a sector is neither's as well.
    Sectors { garbage: bool },
}

impl Landing {
    fn of(place: &[u8], run: &[u8], old: &[u8]) -> Self {
        let neither = |len: usize| {
            let mut chunks = (place.chunks(len).zip(run.chunks(len))).zip(old.chunks(len));
            chunks.any(|((place, run), old)| place != run && place != old)
        };
        match (place == run, place == old, neither(IO_UNIT)) {
            (true, ..) => Self::Whole,
            (_, true, _) => Self::Old,
            (.., false) => Self::Units,
            (.., true) => Self::Sectors {
                garbage: neither(SECTOR),
            },
        }
    }
}

/// The landing that each family of cuts owes at either command, and its count.
const OWED: [(&str, Landing, usize); 5] = [
    ("whole", Landing::Whole, 1),
    ("old", Landing::Old, 1),
    ("by units", Landing::Units, 2),
    ("by sectors", Landing::Sectors { garbage: true }, 1),
    ("read-back", Landing::Whole, 1),
];

impl Cut {
    fn family(self) -> &'static str {
        match self {
            Self::Whole => "whole",
            Self::Old => "old",
            Self::Units(_) => "by units",
            Self::Sectors(_) => "by sectors",
            Self::ReadBack => "read-back",
        }
    }

    /// Cuts the power with the command `token` on the device, over the place of a run of `bytes` from `start` on.
    fn over(
        self,
        control: &SimControl,
        token: CommandToken,
        (start, bytes): &(u64, Vec<u8>),
    ) -> Landing {
        let place = || control.device(*start as usize, bytes.len());
        let ahead = place();
        let stood = |unit: &[u8]| unit.iter().any(|byte| *byte != 0);
        let covers = ahead.chunks(IO_UNIT).all(stood);
        assert!(covers, "premise: an earlier checkpoint fills the place");
        match self {
            Self::Whole => control.execute(token),
            Self::Old | Self::Units(_) => {
                control.fault(token, Fault::DropCommand);
                control.execute(token);
            }
            Self::Sectors(_) | Self::ReadBack => {}
        }
        let seed = match self {
            Self::Units(seed) | Self::Sectors(seed) => seed,
            Self::Whole | Self::Old | Self::ReadBack => 0,
        };
        control.cut(seed);
        if matches!(self, Self::Units(_)) {
            let mut draws = SplitMix64::new(seed);
            let units = (*start..).step_by(IO_UNIT).zip(bytes.chunks(IO_UNIT));
            for (start, unit) in units.filter(|_| draws.below(2) == 0) {
                let bytes = unit.to_vec();
                control.land_attempt(&Attempt { start, bytes });
            }
        }
        Landing::of(&place(), bytes, &ahead)
    }
}

/// Whether `device` holds a byte of `units`.
fn meets(device: DeviceRange, units: &Range<u64>) -> bool {
    let bytes = |unit: u64| unit * IO_UNIT as u64;
    device.start() < bytes(units.end) && bytes(units.start) < device.end()
}

fn journal_open(round: &Round<'_, '_>) -> bool {
    round.storage.with_suffix(|log| log.is_open()) == Ok(true)
}

/// A volume whose next pass writes over an earlier checkpoint of as many units, and what stands on it.
struct Scene {
    config: Config,
    plan: Plan,
    volume: Volume,
    standing: Standing,
}

impl Scene {
    fn new() -> Self {
        let config = Config {
            endpoint: OWNER.endpoint,
            keys_max: 2_880,
            volume_bytes: 64 << 20,
            ..configured()
        };
        let plan = planned_on(&config, DeviceKind::Ebs).expect("the sizing plans");
        let run = plan.maintenance_bytes() as usize / IO_UNIT;
        assert_eq!(run, RUNS[0], "premise: the plan's run");
        let volume = volume_of(DeviceKind::Ebs, &plan, config.volume_bytes);
        let mut scene = Self {
            config,
            plan,
            volume,
            standing: Standing::new(),
        };
        scene.settled(Role::Fresh, (0..OBJECTS).map(|n| (n, Some(1))).collect());
        for version in 2..LAST {
            let changed = (0..OBJECTS).filter(|n| n % 8 == version);
            scene.settled(Role::Restart, changed.map(|n| (n, Some(version))).collect());
            let given = scene.standing.values().filter(|held| **held == version);
            let held = (scene.standing.len() as u64, given.count());
            assert_eq!(held, (OBJECTS, 354), "premise: version {version}");
        }
        scene
    }

    /// Runs a tenure that makes each of `changes`, and ends it behind a Publish of its own with the journal at rest.
    fn settled(&mut self, role: Role, changes: Vec<Change>) {
        let (mut ledger, mut next) = (self.ledger(), changes.iter().copied());
        let ahead = self.volume.shard().checkpoint;
        let script = &mut |round: &mut Round<'_, '_>| {
            round.control.clear_capture();
            if !journal_open(round) {
                return;
            }
            let change = ledger.flying.is_none().then(|| next.next()).flatten();
            ledger.turn(round, change);
            let rests = ledger.changes.len() == changes.len() && journal_at_rest(round);
            if rests && self.volume.shard().checkpoint != ahead {
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let (bytes, held) = (self.config.volume_bytes, (role, &self.volume));
        let (exit, _) = tenure_under(&self.plan, bytes, held, (1, Some(LAB)), script);
        assert_eq!(exit, Exit::Stopped);
        assert!(ledger.changes == changes, "premise: each change is made");
        self.standing = ledger.standing(usize::MAX);
    }

    fn ledger(&self) -> Ledger {
        Ledger {
            start: self.standing.clone(),
            ..Ledger::default()
        }
    }

    /// The volume over bytes, a store and a reservation table of its own.
    fn forked(&self) -> Volume {
        let held = self.volume.registry.borrow();
        let registry = shared_table(held.entries.clone());
        registry.borrow_mut().rtype = held.rtype;
        Volume {
            media: Rc::new(RefCell::new(self.volume.media.borrow().clone())),
            registry,
            ..self.volume.copied()
        }
    }

    /// Whether the page that the store of `volume` holds for the removed key has an entry over the version that stood of it
    /// at the tenure's start.
    fn covered(&self, volume: &Volume) -> bool {
        let (record, removed) = (volume.shard(), key(REMOVED));
        let page = Key::Page(record.shard, page_of(&removed, record.pages));
        let store = volume.store.0.borrow();
        let Some(item) = store.current(&page) else {
            return false;
        };
        let page = CoveragePage::decode(&item.value).expect("a stored page decodes");
        assert!(
            !page.saturated,
            "premise: the page excludes by its entries alone"
        );
        let entries = decode_entries(&page.entries).expect("its entries decode");
        let version = CacheVersion(self.standing[&REMOVED]);
        (entries.iter()).any(|(key, interval)| *key == removed && interval.contains(version))
    }

    /// Cuts the first pass of a tenure at its run `nth`. The client sends one change behind another until then, and with
    /// `removes` one of them is an INVALIDATE whose coverage page the store takes, and whose acknowledgment the client
    /// has, while the pass walks.
    fn cut(&self, (nth, cut): (usize, Cut), removes: bool) -> Left {
        let volume = self.forked();
        let slots = FIRST_SLOT_UNIT..journal_units(&self.plan.layout()).start;
        let record = volume.shard();
        let named = record.checkpoint.expect("an earlier Publish").slot;
        let layout = self.plan.layout();
        // The first units of the slots that the record does not name.
        let free: Vec<u64> = (0..layout.slots)
            .filter(|slot| *slot != named)
            .filter_map(|slot| layout.prefix_unit(slot, 0))
            .collect();
        let page = Key::Page(record.shard, page_of(&key(REMOVED), record.pages));
        // The pass, its first slot not visited, and the commits of the removed key's page.
        let walk = |round: &Round<'_, '_>| {
            let (pass, cursor) = walk_at(round.storage)?;
            Some((pass, cursor, volume.store.0.borrow().commit_count(&page)))
        };
        let mut ledger = self.ledger();
        let mut puts = (0..OBJECTS).filter(|n| n % 8 == LAST);
        let (mut runs, mut reads) = (Vec::<(u64, Vec<u8>)>::new(), 0);
        let (mut rounds, mut left) = (0, None);
        let (mut asked, mut answered) = (None, None);
        let script = &mut |round: &mut Round<'_, '_>| {
            if left.is_some() {
                return;
            }
            rounds += 1;
            assert!(rounds < 5_000, "premise: {} runs, not {nth}", runs.len());
            let (control, capture) = (round.control, round.control.capture());
            control.clear_capture();
            assert!(!capture.overflow, "premise: the capture holds each command");
            for event in &capture.events {
                let Captured::Submitted {
                    token,
                    operation,
                    device,
                    ..
                } = *event
                else {
                    continue;
                };
                if !meets(device, &slots) {
                    continue;
                }
                let (start, len) = (device.start(), device.byte_len() as usize);
                let unit = start / IO_UNIT as u64;
                let writes = operation == Operation::Write;
                if writes {
                    let n = runs.len();
                    let slot = runs.first().map_or(unit, |run| run.0 / IO_UNIT as u64);
                    let from = slot + RUNS.iter().take(n).sum::<usize>() as u64;
                    let owed = RUNS
                        .get(n)
                        .map(|units| (from * IO_UNIT as u64, units * IO_UNIT));
                    assert!(
                        owed == Some((start, len)) && free.contains(&slot),
                        "premise: write {n} of the pass carries {len} bytes from byte {start} on, not {owed:?}"
                    );
                    let bytes = control.submitted(token);
                    runs.push((start, bytes.expect("premise: it waits")));
                }
                // The bring-up reads the slots ahead of the pass's first write, and the pass alone behind it.
                let reads_back = operation == Operation::Read && !runs.is_empty();
                if reads_back {
                    let owed = runs.get(reads).map(|(start, run)| (*start, run.len()));
                    assert!(
                        owed == Some((start, len)),
                        "premise: read-back {reads} of the pass takes {len} bytes from byte {start} on, not {owed:?}"
                    );
                    reads += 1;
                }
                let here = match cut {
                    Cut::ReadBack => reads_back && reads == nth + 1,
                    _ => writes && runs.len() == nth + 1,
                };
                if !here {
                    continue;
                }
                let waits = |held: &HeldCommand| held.token == token && !held.moved;
                assert!(control.held().iter().any(waits), "premise: it waits");
                let inside = match (asked, answered, walk(round)) {
                    (Some((from, began, ahead)), Some((to, at, behind)), Some((pass, end, _))) => {
                        (from, to) == (pass, pass) && began <= at && at < end && ahead < behind
                    }
                    _ => false,
                };
                assert_eq!(
                    inside, removes,
                    "premise: the walk goes on behind the acknowledgment: {asked:?}, {answered:?}"
                );
                ledger.at_cut(round);
                let landing = cut.over(control, token, &runs[nth]);
                let copied = volume.copied();
                assert_eq!(
                    copied.shard().checkpoint,
                    record.checkpoint,
                    "premise: no Publish of the pass stands in the record at the cut"
                );
                left = Some((landing, copied));
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            if !journal_open(round) {
                return;
            }
            let now = walk(round);
            let next = match ledger.flying {
                Some(_) => None,
                None if removes && asked.is_none() && now.is_some() => {
                    asked = now;
                    Some((REMOVED, None))
                }
                None => puts.next().map(|n| (n, Some(LAST))),
            };
            if let Some((_, None)) = ledger.turn(round, next) {
                answered = now;
            }
        };
        let (bytes, held) = (self.config.volume_bytes, (Role::Restart, &volume));
        tenure_under(&self.plan, bytes, held, (1, Some(LAB)), script);
        let (landing, volume) = left.expect("the pass is cut");
        Left {
            covered: self.covered(&volume),
            volume,
            ledger,
            landing,
        }
    }

    /// Restarts over the volume of `left` and returns the version that each key is served at, and whether the bring-up read
    /// the checkpoint slot that the record names and no byte of another. A GET that ends neither missing with no byte nor
    /// with the whole object of a version counts as version 0, which no PUT wrote.
    fn served(&self, left: &Left) -> (Standing, bool) {
        let (cut, mut named) = (left.volume.shard().checkpoint, None);
        let layout = self.plan.layout();
        let slots = FIRST_SLOT_UNIT..journal_units(&layout).start;
        let slot = cut.and_then(|named| layout.prefix_unit(named.slot, 0));
        let slot = slot.expect("the record names a slot");
        let slot = slot..slot + u64::from(layout.slot_units);
        let mut read = Vec::new();
        let (mut served, mut fetch, mut next) = (Standing::new(), None, 0);
        let script = &mut |round: &mut Round<'_, '_>| {
            if named.is_none() {
                named = Some(left.volume.shard().checkpoint);
                let capture = round.control.capture();
                assert!(!capture.overflow, "premise: the capture holds each command");
                read.extend(capture.events.iter().filter_map(|event| match event {
                    Captured::Submitted {
                        operation: Operation::Read,
                        device,
                        ..
                    } => Some(*device),
                    _ => None,
                }));
                read.retain(|device| meets(*device, &slots));
            }
            if next == OBJECTS {
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            let fetched = get(&mut round.clients[0], &mut fetch, key(next), round.now);
            let Some((outcome, bytes)) = fetched else {
                return;
            };
            if outcome != Fetched::Missing || !bytes.is_empty() {
                let stated = bytes.get(8..16).and_then(|field| field.try_into().ok());
                let version = stated.map_or(0, u64::from_le_bytes);
                let whole = outcome == Fetched::Complete && bytes == object(next, version);
                served.insert(next, if whole { version } else { 0 });
            }
            next += 1;
        };
        let (bytes, held) = (self.config.volume_bytes, (Role::Restart, &left.volume));
        let (exit, warm) = tenure_under(&self.plan, bytes, held, (1, Some(LAB)), script);
        assert_eq!((exit, warm), (Exit::Stopped, true));
        assert_eq!(named, Some(cut), "the restart's record names the cut's");
        let [from, to] = [slot.start, slot.end].map(|unit| unit * IO_UNIT as u64);
        let inside = |read: &DeviceRange| from <= read.start() && read.end() <= to;
        let alone = !read.is_empty() && read.iter().all(inside);
        (served, alone)
    }
}

/// What a cut left.
struct Left {
    volume: Volume,
    ledger: Ledger,
    landing: Landing,
    /// What [`Scene::covered`] returned for the store of the cut.
    covered: bool,
}

#[derive(Debug, Default)]
struct Counts {
    /// The landings at each of the two commands, by the family of their cuts.
    landings: BTreeMap<(usize, &'static str, Landing), usize>,
    /// The cuts at which the client had a change acknowledged above the durable floor.
    above: usize,
    /// The cuts at which a PUT that the client had begun lacked its answer: those where the owner had not published it, and
    /// those where it had.
    flying: [usize; 2],
    /// The cuts at which the store's page covered the removed key.
    covered: usize,
    failed: Vec<String>,
}

fn cuts_of_a_pass(removes: bool) -> Counts {
    let scene = Scene::new();
    let mut counts = Counts::default();
    for at in (0..2).flat_map(|nth| CUTS.map(|cut| (nth, cut))) {
        let left = scene.cut(at, removes);
        assert_eq!(
            left.covered, removes,
            "{at:?}: the store's page covers the removed key where its INVALIDATE was acknowledged, and only there"
        );
        let ledger = &left.ledger;
        let cell = (at.0, at.1.family(), left.landing);
        *counts.landings.entry(cell).or_default() += 1;
        counts.above += usize::from(ledger.changes.len() > ledger.durable);
        counts.covered += usize::from(left.covered);
        if ledger.begun {
            counts.flying[usize::from(ledger.published)] += 1;
        }
        let judged = caught(|| scene.served(&left)).and_then(|(served, alone)| {
            ledger.judge(left.covered, &served)?;
            let other = || "reads another slot than the record names".to_owned();
            alone.then_some(()).ok_or_else(other)
        });
        let failed = judged.err().map(|failure| format!("{at:?}: {failure}"));
        counts.failed.extend(failed);
    }
    counts
}

/// The wrong form is a start that loads the slot of the pass that was cut and takes each unit in it as it stands.
#[test]
fn a_power_cut_over_a_run_of_several_units_of_a_pass_restarts_on_a_durable_prefix_of_the_ledger() {
    let _memory = holding_mib(250);
    let arms = on_threads([false, true], cuts_of_a_pass);
    println!("with no INVALIDATE in the walk, and with one: {arms:?}");
    let owed = (0..2).flat_map(|nth| OWED.map(|(family, of, cuts)| ((nth, family, of), cuts)));
    let owed = BTreeMap::from_iter(owed);
    for (arm, removes) in arms.iter().zip([false, true]) {
        assert!(
            arm.failed.is_empty(),
            "a restart ends short of its last GET, reads another slot than its record names, or serves no prefix at or \
             above the durable floor: {arm:?}"
        );
        assert_eq!(arm.landings, owed, "premise: {arm:?}");
        let reached = arm.above > 0 && arm.flying[0] > 0 && (arm.covered > 0) == removes;
        assert!(reached, "premise: {arm:?}");
    }
}

/// Each refused row passes under a judgment that is wrong in one way: the first where every PUT in flight counts as a last
/// change, and the last where an INVALIDATE takes its key out of the prefixes ahead of it with no page that covers the key.
#[test]
fn a_restart_passes_with_the_put_in_flight_only_behind_its_publication_and_without_a_removed_key_only_under_its_page()
 {
    let ledger = |published| Ledger {
        start: BTreeMap::from([(5, 1), (13, 1), (REMOVED, 2)]),
        changes: vec![(5, Some(LAST)), (REMOVED, None)],
        flying: Some((13, Some(LAST))),
        published,
        ..Ledger::default()
    };
    let in_flight = BTreeMap::from([(5, LAST), (13, LAST)]);
    let ahead = BTreeMap::from([(5, 1), (13, 1)]);
    let rows = [
        ((false, false), &in_flight, false),
        ((true, false), &in_flight, true),
        ((false, true), &ahead, true),
        ((false, false), &ahead, false),
    ];
    for ((published, covered), served, passes) in rows {
        let judged = ledger(published).judge(covered, served);
        println!("published {published}, covered {covered}, {served:?}: {judged:?}");
        assert_eq!(judged.is_ok(), passes, "{published}, {covered}, {served:?}");
    }
}
