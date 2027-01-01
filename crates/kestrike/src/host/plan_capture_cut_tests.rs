//! Power cuts inside a capture pass of the plan's owner on an `ebs` volume. The pass writes its checkpoint in runs of
//! several units, one device command a run, and reads each run back ahead of its Publish. Until that Publish the shard
//! record names another slot, so a restart loads the checkpoint of that slot, whatever the cut left of a run.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::atomic::Ordering;

use super::super::{
    LAB, Plan, Round, Upload, Volume, get, holding_mib, journal_at_rest, on_threads, page_of,
    planned_on, put, shared_table, tenure_under,
};
use super::{configured, key, object, volume_of};
use crate::bind::DeviceKind;
use crate::failover::records::FIRST_SLOT_UNIT;
use crate::host::Exit;
use crate::host::config::Config;
use crate::host::recover::Role;
use crate::host::serve::loop_tests::journal_units;
use crate::net::owner_tests::OWNER;
use crate::net::{Outcome as Fetched, UploadOutcome};
use crate::sim::unwind::caught;
use crate::storage::IO_UNIT;
use crate::storage::device::sim::{Attempt, Captured, Fault, HeldCommand, SimControl};
use crate::storage::device::{CommandToken, Operation};
use crate::storage::seeded::SplitMix64;
use crate::storage::store::Key;
use crate::storage::warm_read::walk_at;

/// The objects of a checkpoint of 71 units, which the plan's run of 64 units writes in two commands.
const OBJECTS: u64 = 2_830;
/// The fewest units that a command of the pass may carry in this case.
const LEAST: usize = 4;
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

impl Cut {
    /// Cuts the power with the command `token` on the device, over the place of a run of `bytes` from `start` on. Returns
    /// whether the place then holds those bytes, and whether it holds what stood there at the cut.
    fn over(
        self,
        control: &SimControl,
        token: CommandToken,
        (start, bytes): &(u64, Vec<u8>),
    ) -> (bool, bool) {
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
        (place() == *bytes, place() == ahead)
    }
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
        let volume = volume_of(DeviceKind::Ebs, &plan, config.volume_bytes);
        let mut scene = Self {
            config,
            plan,
            volume,
            standing: Standing::new(),
        };
        scene.settled(Role::Fresh, (0..OBJECTS).map(|n| (n, Some(1))));
        for version in 2..LAST {
            let changed = (0..OBJECTS).filter(|n| n % 8 == version);
            scene.settled(Role::Restart, changed.map(|n| (n, Some(version))));
        }
        scene
    }

    /// Runs a tenure that makes `changes`, and ends it behind a Publish of its own with the journal at rest.
    fn settled(&mut self, role: Role, mut changes: impl Iterator<Item = Change>) {
        let mut ledger = self.ledger();
        let ahead = self.volume.shard().checkpoint;
        let script = &mut |round: &mut Round<'_, '_>| {
            round.control.clear_capture();
            if !journal_open(round) {
                return;
            }
            let next = ledger.flying.is_none().then(|| changes.next()).flatten();
            ledger.turn(round, next);
            let rests = ledger.flying.is_none() && journal_at_rest(round);
            if rests && self.volume.shard().checkpoint != ahead {
                round.stop.store(true, Ordering::Relaxed);
            }
        };
        let (bytes, held) = (self.config.volume_bytes, (role, &self.volume));
        let (exit, _) = tenure_under(&self.plan, bytes, held, (1, Some(LAB)), script);
        assert_eq!(exit, Exit::Stopped);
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

    /// Cuts the first pass of a tenure at its run `nth`. The client sends one change behind another until then, and with
    /// `removes` one of them is an INVALIDATE whose coverage page the store takes, and whose acknowledgment the client
    /// has, while the pass walks.
    fn cut(&self, (nth, cut): (usize, Cut), removes: bool) -> Left {
        let volume = self.forked();
        let slots = FIRST_SLOT_UNIT..journal_units(&self.plan.layout()).start;
        let record = volume.shard();
        let page = Key::Page(record.shard, page_of(&key(REMOVED), record.pages));
        // The pass, its first slot not visited, and the commits of the removed key's page.
        let walk = |round: &Round<'_, '_>| {
            let (pass, cursor) = walk_at(round.storage)?;
            Some((pass, cursor, volume.store.0.borrow().commit_count(&page)))
        };
        let mut ledger = self.ledger();
        let mut puts = (0..OBJECTS).filter(|n| n % 8 == LAST);
        let (mut runs, mut rounds, mut left) = (Vec::<(u64, Vec<u8>)>::new(), 0, None);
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
                let (start, writes) = (device.start(), operation == Operation::Write);
                if !slots.contains(&(start / IO_UNIT as u64)) {
                    continue;
                }
                if let Some(bytes) = control.submitted(token).filter(|_| writes) {
                    let units = bytes.len() / IO_UNIT;
                    assert!(units >= LEAST, "premise: a command carries {units} units");
                    runs.push((start, bytes));
                }
                let here = match cut {
                    Cut::ReadBack => !writes && runs.get(nth).is_some_and(|run| run.0 == start),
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
                left = Some((cut.over(control, token, &runs[nth]), volume.copied()));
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
        let (place, volume) = left.expect("the pass is cut");
        let units = runs[nth].1.len() / IO_UNIT;
        Left {
            volume,
            ledger,
            place,
            units,
        }
    }

    /// Restarts over the volume of `left` and returns the version that each key is served at. A GET that ends neither
    /// missing nor with the whole object of a version counts as version 0, which no PUT wrote.
    fn served(&self, left: &Left) -> Standing {
        let (cut, mut named) = (left.volume.shard().checkpoint, None);
        let (mut served, mut fetch, mut next) = (Standing::new(), None, 0);
        let script = &mut |round: &mut Round<'_, '_>| {
            named = named.or(Some(left.volume.shard().checkpoint));
            if next == OBJECTS {
                round.stop.store(true, Ordering::Relaxed);
                return;
            }
            let fetched = get(&mut round.clients[0], &mut fetch, key(next), round.now);
            let Some((outcome, bytes)) = fetched else {
                return;
            };
            if outcome != Fetched::Missing {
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
        served
    }
}

/// What a cut left.
struct Left {
    volume: Volume,
    ledger: Ledger,
    /// What [`Cut::over`] returned, and the units of the run.
    place: (bool, bool),
    units: usize,
}

#[derive(Debug, Default)]
struct Counts {
    whole: usize,
    old: usize,
    torn: usize,
    read_backs: usize,
    /// The cuts at which the client had a change acknowledged above the durable floor.
    above: usize,
    /// The units of each command of the pass.
    units: [usize; 2],
    failed: Vec<String>,
}

fn cuts_of_a_pass(removes: bool) -> Counts {
    let scene = Scene::new();
    let mut counts = Counts::default();
    for at in (0..2).flat_map(|nth| CUTS.map(|cut| (nth, cut))) {
        let left = scene.cut(at, removes);
        let ledger = &left.ledger;
        *match (at.1, left.place) {
            (Cut::ReadBack, (true, _)) => &mut counts.read_backs,
            (Cut::ReadBack, _) => panic!("premise: a completed write stands whole"),
            (_, (true, _)) => &mut counts.whole,
            (_, (_, true)) => &mut counts.old,
            _ => &mut counts.torn,
        } += 1;
        counts.above += usize::from(ledger.changes.len() > ledger.durable);
        counts.units[at.0] = left.units;
        let judged = caught(|| scene.served(&left)).and_then(|served| {
            let most = ledger.changes.len() + usize::from(ledger.flying.is_some());
            // The coverage page keeps the removed key out of each prefix.
            let fits = |changes: usize| {
                let mut standing = ledger.standing(changes);
                standing.retain(|n, _| !removes || *n != REMOVED);
                standing == served
            };
            if (ledger.durable..=most).any(fits) {
                return Ok(());
            }
            let last = ledger.standing(ledger.changes.len());
            let differ = (0..OBJECTS).filter(|n| last.get(n) != served.get(n));
            let differ = differ.count();
            Err(format!(
                "serves no prefix, and {differ} keys otherwise than the whole ledger"
            ))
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
    for arm in &arms {
        assert!(
            arm.failed.is_empty(),
            "a restart ends short of its last GET, or serves no prefix at or above the durable floor: {arm:?}"
        );
        let reached = [arm.whole, arm.old, arm.torn, arm.read_backs, arm.above];
        assert!(!reached.contains(&0), "premise: {arm:?}");
    }
}
