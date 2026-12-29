use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant as Reading};

use super::super::cell::channel::{Call, Replied};
use super::super::cell::commands::{Put, put};
use super::super::cell::exercise::fill;
use super::super::cell::measure::Stopped;
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Fate, Pattern as Acts};
use super::super::cell::sim::Sim;
use super::commands_tests::{
    Clocked, Held, KEYS, Raised, SPAN, acts, based, delta_region, header, opening, remote, unhooked,
};
use super::instants::{
    ASK_PERIOD_US, ASKED, Checkpoint, Given, Instant, Loaded, Record, Turn, Want, Watch, ask_for,
    turned, watching,
};
use super::instants_tests::captured;
use super::ops::{Counts, Link, PLANT, Plant};
use super::owner::{LANE_ENDS, PASS_WALK, SERVICING, Tenured, VETTED, WINDOW};
use super::owner_tests::{Doubled, Run, rig, shape, shard_record, tenured_by};
use super::passes::{IDLE, Pass, Passing, Removal};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::failover::records::{FIRST_SLOT_UNIT, NamedCheckpoint, ShardRecord};
use crate::failover::retire::Target;
use crate::host::lane::hold::{self, LaneHook, Point, Stage};
use crate::host::lane::{Done, Job, Lane, Publish};
use crate::storage::VolumeReport;
use crate::storage::checkpoint::tests::{SESSION, layout};
use crate::storage::checkpoint::{LostTries, PossiblyNamed, StagedCheckpoint};
use crate::storage::device::sim::{SimControl, Stage as Device};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::recovery::checkpoint::UNIT_LEN;
use crate::storage::recovery::{Capture, CaptureEpoch, SideCap};
use crate::storage::store::sim::Shared;
use crate::storage::store::{Key, Read};
use crate::storage::store_tests::{client, record, shard};

const PASSES: [Instant; 5] = [
    Instant::WalkDone,
    Instant::UnitWritten,
    Instant::UnitsVerified,
    Instant::PublishSubmitted,
    Instant::PublishCommitted,
];

/// The two lane instants hold the lane thread, so their cases run a threaded lane.
fn threaded(instant: Instant) -> bool {
    matches!(
        instant,
        Instant::PublishSubmitted | Instant::PublishCommitted
    )
}

/// `recorded` waits for a record of start 1 that `shows` what the caller waits for.
fn recorded(dir: &Path, shows: impl Fn(&Record) -> bool, what: &str) -> Result<Record, String> {
    let begun = Reading::now();
    loop {
        match Record::read(dir, &based(dir), 1)? {
            Some(record) if shows(&record) => return Ok(record),
            last if begun.elapsed() > SPAN => return Err(format!("no record {what}: {last:?}")),
            _ => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

/// `answered` asks the owner of start 1 for `want` and waits for a record that states the ask as answered. A
/// record of a hold that follows the answer states the ask's number too.
fn answered(dir: &Path, want: Want) -> Result<Record, String> {
    let number = ask_for(dir, &based(dir), 1, want)?;
    let answers = |record: &Record| record.ask.is_some_and(|answered| answered >= number);
    recorded(dir, answers, "answers the ask")
}

/// The pass of a record of a tenure that a pass instant armed.
fn pass(record: &Record) -> &Passing {
    record.pass.as_ref().expect("a pass instant's record")
}

/// Whether `record` shows the pass or the lane held at the stage of `instant`.
fn held_at(record: &Record, instant: Instant) -> bool {
    (record.pass.as_ref()).is_some_and(|pass| pass.held && pass.stage == instant.word())
}

/// `held` asks the owner of start 1 for a pass and waits for the record of its hold at `instant`.
fn held(dir: &Path, instant: Instant) -> Result<Record, String> {
    ask_for(dir, &based(dir), 1, Want::Pass)?;
    recorded(dir, |record| held_at(record, instant), "of the hold")
}

/// The checkpoint the store names.
fn named(setup: &Setup) -> Option<Checkpoint> {
    shard_record(setup).checkpoint.map(Checkpoint::from)
}

/// `read` gets `key` from the owner and returns the bytes of a hit.
fn read(remote: &mut Clocked, acts: &Acts, key: u64) -> Result<Option<Vec<u8>>, String> {
    let request = Request {
        op: Op::Get,
        key,
        version: 0,
        class: acts.class(key),
    };
    match remote.call(request)?.replied {
        Replied::Hit {
            bytes,
            judged_error: false,
            ..
        } => Ok(Some(bytes)),
        Replied::Miss => Ok(None),
        other => Err(format!(
            "the owner answered {other:?} to the read of key {key}"
        )),
    }
}

/// The keys of the pattern that keep their first fill.
fn kept(acts: &Acts) -> Vec<u64> {
    let once = |key: &u64| acts.fate(*key) == Fate::Once;
    (0..KEYS).filter(once).collect()
}

/// What the owner answered to the read of a key: the key, and the bytes of a hit.
type Answer = (u64, Option<Vec<u8>>);

/// `hits` reads each key that keeps its first fill and returns what the owner answered.
fn hits(remote: &mut Clocked, acts: &Acts) -> Result<Vec<Answer>, String> {
    let mut hits = Vec::new();
    for key in kept(acts) {
        hits.push((key, read(remote, acts, key)?));
    }
    Ok(hits)
}

/// `changed` has the owner acknowledge one act behind the cut of the pass that came back idle: one put of a key
/// that keeps its first fill, at the version above the one the pattern issued. The duties start no pass that the
/// time ceiling alone makes due while the log holds no block behind the cut of the tenure's checkpoint, so a case
/// that waits for a further pass of one tenure sends one act between the two.
fn changed(remote: &mut Clocked, acts: &Acts) -> Result<(), String> {
    let key = kept(acts)[0];
    let put = Request {
        op: Op::Fill,
        key,
        version: acts.issued(key) + 1,
        class: acts.class(key),
    };
    match remote.call(put)?.replied {
        Replied::Acked => Ok(()),
        other => Err(format!(
            "the owner answered {other:?} to the put of key {key}"
        )),
    }
}

/// What wraps the lane's hook that the watch of a pass instant installed, ahead of the lane's start.
type Wrap = Box<dyn FnOnce(LaneHook) -> LaneHook>;

/// What a case arms start 1 with: the instant; the wire's wait for one act in the place of its own; an act from
/// whose taking until the wire takes a get no write of a journal block executes; whether a tenure of a lane
/// instant runs the inline lane all the same; the publication of the owner's record, counted from 1 in the
/// tenure, from which each fails ahead of its rename with nothing written; and a wrap of the lane's hook.
#[derive(Default)]
struct Scene {
    instant: Option<Instant>,
    wait_us: Option<u64>,
    stalled: Option<Request>,
    inline: bool,
    fails_from: Option<u32>,
    lane: Option<Wrap>,
}

impl Scene {
    fn of(instant: Instant) -> Self {
        Self {
            instant: Some(instant),
            ..Self::default()
        }
    }
}

/// What the client of an armed tenure reads beside the owner's answers: the state directory; the counts of the
/// writes and of the reads of checkpoint units that the simulated device was handed, which no record of the
/// harness states; the count of the publications of the owner's record that the tenure tried; and what the
/// duties' capture state read of the pass.
struct Seen<'s> {
    dir: &'s Path,
    units: &'s Handed,
    tried: &'s AtomicU32,
    walks: &'s Walks,
}

/// What `Duties::pass_walk` reads of the capture state: `None` while no pass stands, and for a standing pass
/// whether its walk has ended, with the members of the walk's copy while the pass keeps it.
type Walk = Option<(bool, Option<usize>)>;

/// The readings of the capture state that a tenure's serving turns took, each behind the duties' turn and ahead
/// of the turn's watch: the last one, and the count of the turns whose seam showed the pass's hook the idle
/// stage over a standing pass. The duties move the pass in their own turn alone, so the reading of one serving
/// turn is the pass that the seam of the next reads, unless that turn adopts a Publish's completion, and such a
/// turn shows the hook nothing.
#[derive(Default)]
struct Walks {
    last: Mutex<Option<Walk>>,
    idle_over_pass: AtomicU64,
}

impl Walks {
    fn last(&self) -> Option<Walk> {
        *self.last.lock().unwrap()
    }
}

/// The writes and the reads of checkpoint units that the simulated device was handed, and the first block of the
/// unit it was last handed to write. While `withheld` stands, the device executes the first `spared` reads of a
/// checkpoint unit that it is handed from then on, and no further one.
#[derive(Default)]
struct Handed {
    written: AtomicU64,
    read: AtomicU64,
    last: AtomicU64,
    withheld: AtomicBool,
    spared: AtomicU64,
}

impl Seen<'_> {
    fn units(&self) -> u64 {
        self.units.written.load(Ordering::Acquire)
    }

    /// The unit writes and the unit reads the device was handed.
    fn handed(&self) -> (u64, u64) {
        (self.units(), self.units.read.load(Ordering::Acquire))
    }

    /// What the capture state read of the pass on the tenure's last serving turn. A caller that read a record of
    /// the owner first holds the reading of the record's turn or of a later one: a turn reads the state ahead of
    /// its watch, which writes the record.
    fn walk(&self) -> Walk {
        self.walks.last().expect("a serving turn's reading")
    }

    /// The turns whose seam showed the pass's hook the idle stage over a standing pass.
    fn idle_over_pass(&self) -> u64 {
        self.walks.idle_over_pass.load(Ordering::Acquire)
    }
}

/// `reading` has the tenure that the calling thread runs next read its capture state into `walks` on each serving
/// turn. Where a watch installed the pass's hook, each showing of the idle stage is counted whose turn began
/// with a standing pass, which the reading of the turn before states.
fn reading(walks: &Arc<Walks>) {
    if let Some(mut hook) = hold::PASS.take() {
        let read = Arc::clone(walks);
        hold::PASS.set(Some(Box::new(move |stage, published, unsettled| {
            if stage == Stage::Idle && read.last().flatten().is_some() {
                read.idle_over_pass.fetch_add(1, Ordering::AcqRel);
            }
            hook(stage, published, unsettled)
        })));
    }
    let read = Arc::clone(walks);
    PASS_WALK.set(Some(Box::new(move |walk| {
        *read.last.lock().unwrap() = Some(walk);
    })));
}

/// What an armed tenure left: the tenure, what its client returned, and the checkpoint the store named when the
/// open stood, which is the tenure's first Publish.
struct Ran<T> {
    tenured: Tenured,
    done: T,
    opened: Option<Checkpoint>,
}

/// `counting` counts into `units` each write and each read of a checkpoint slot's unit that the device of `rig`
/// is handed from the tenure's first such write on, ahead of the device hook that [`Held::hook`] installed, which
/// it keeps. A read that the device is handed while `units.withheld` stands stays unexecuted until the flag is
/// lowered.
fn counting(rig: &mut Sim<'_>, acts: &Acts, units: Arc<Handed>) {
    let slots = FIRST_SLOT_UNIT..delta_region(acts).start;
    let attached = Rc::new(RefCell::new(None::<SimControl>));
    let (watched, mut watch) = (
        Rc::clone(&attached),
        rig.watch.take().expect("a device hook"),
    );
    rig.watch = Some(Box::new(move |control| {
        *watched.borrow_mut() = control.cloned();
        watch(control);
    }));
    let mut servicing = SERVICING.take().expect("a device hook");
    let mut counted = HashSet::new();
    let mut withheld = Vec::new();
    let service = move || {
        if let Some(control) = attached.borrow().as_ref() {
            let withholding = units.withheld.load(Ordering::Acquire);
            if !withholding {
                for token in withheld.drain(..) {
                    control.release(token);
                }
            }
            let ready = control.ready(Device::Execute);
            for (token, candidate) in ready.into_iter().zip(control.candidates(Device::Execute)) {
                let bytes = candidate.0;
                let start = u64::from_be_bytes([0, 0, 0, 0, 0, bytes[13], bytes[14], bytes[15]]);
                let ordinal: [u8; 8] = bytes[2..10].try_into().expect("an ordinal of 8 bytes");
                if slots.contains(&start) && counted.insert(ordinal) {
                    let written = bytes[10] == 1;
                    // The count starts at the tenure's first unit write. Ahead of it the device is handed reads
                    // that no capture pass makes, the look of a fresh acquisition at the volume and the read of
                    // the volume's own bring-up, and the unit they read can lie among the slots.
                    if !written && units.written.load(Ordering::Acquire) == 0 {
                        continue;
                    }
                    let count = match written {
                        true => &units.written,
                        false => &units.read,
                    };
                    count.fetch_add(1, Ordering::AcqRel);
                    if written {
                        units.last.store(start, Ordering::Release);
                    }
                    if withholding && !written {
                        let spare = |left: u64| left.checked_sub(1);
                        let spared =
                            (units.spared).try_update(Ordering::AcqRel, Ordering::Acquire, spare);
                        if spared.is_err() {
                            control.hold(token);
                            withheld.push(token);
                        }
                    }
                }
            }
        }
        servicing();
    };
    SERVICING.set(Some(Box::new(service)));
}

/// `armed` runs start 1 as `scene` says while a client fills the pattern and then does as `after` says. Behind
/// `after` the tenure ends as a kill ends it: no device command executes from then on, and the stop is raised. A
/// tenure of a lane instant runs a threaded lane and recovers on helper threads unless the scene says inline.
///
/// # Panics
///
/// `armed` panics with the client's error beside the tenure, where the wire did not apply the client's kill, and
/// where the lane's start left the lane's hook on the tenure's thread, which the open reads: the start takes the
/// hook for the lane thread it spawns, and an inline lane drops it. It panics where
/// the scene wraps the lane's hook of a watch that installed none.
fn armed<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    scene: Scene,
    after: impl FnOnce(&mut Clocked, &Seen<'_>) -> Result<T, String> + Send,
) -> Ran<T> {
    let Scene {
        instant,
        wait_us,
        stalled,
        inline,
        fails_from,
        lane,
    } = scene;
    let acts = acts();
    let device = Held::default();
    device.hook(rig, delta_region(&acts));
    let units = Arc::new(Handed::default());
    counting(rig, &acts, Arc::clone(&units));
    let stop = Arc::new(AtomicBool::new(false));
    let kill = Arc::new(AtomicBool::new(false));
    let (raised, killed, killing, writes) = (
        Arc::clone(&stop),
        Arc::clone(&kill),
        Rc::clone(&device.killed),
        Rc::clone(&device.removals),
    );
    let link: Link = Box::new(move |(request, ended), _| {
        match request {
            Some(request) if Some(request) == stalled && ended.is_none() => writes.set(true),
            Some(request) if request.op == Op::Get => writes.set(false),
            _ => {}
        }
        if killed.load(Ordering::Acquire) {
            killing.set(true);
            raised.store(true, Ordering::Release);
        }
    });
    PLANT.with(|planted| {
        *planted.borrow_mut() = Plant {
            link: Some(link),
            wait_us,
            ..Plant::default()
        }
    });
    let dir = setup.state.clone();
    let park = Box::new(|| ());
    let watch = Watch::of(&dir, &based(&dir), (1, KEYS), instant, park).unwrap();
    let watching = watching(watch);
    let walks = Arc::new(Walks::default());
    reading(&walks);
    if let Some(wrap) = lane {
        let hook = hold::LANE.take().expect("the lane's hook of the watch");
        hold::LANE.set(Some(wrap(hook)));
    }
    let tried = AtomicU32::new(0);
    let refusing = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        if !name.starts_with("cell-instant.") {
            return put(dir, name, bytes, form);
        }
        let attempt = tried.fetch_add(1, Ordering::AcqRel) + 1;
        match fails_from.is_some_and(|from| attempt >= from) {
            true => Err(std::io::ErrorKind::StorageFull.into()),
            false => put(dir, name, bytes, form),
        }
    };
    let at_open = Cell::new(None);
    let left = Cell::new(false);
    let opened = |setup: &Setup| {
        at_open.set(named(setup));
        left.set(hold::LANE.take().is_some());
    };
    let (tenured, done) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _killed = Raised(&kill);
            let mut remote = remote(&dir)?;
            let session = opening(&dir, 1).session.ok_or("no session")?;
            fill(&mut remote, &dir, (&header(), session), &acts)?;
            let seen = Seen {
                dir: &dir,
                units: &units,
                tried: &tried,
                walks: &walks,
            };
            after(&mut remote, &seen)
        });
        let run = Run {
            pattern: super::commands::counted(&acts),
            stop: Some(&stop),
            stops_at_open: false,
            patience_us: 200_000,
            opened: &opened,
            publish: &refusing,
            threaded: instant.is_some_and(threaded) && !inline,
            ..Run::of(1)
        };
        let tenured = tenured_by(rig, doubled, setup, run);
        (tenured, client.join().unwrap())
    });
    drop(watching);
    unhooked();
    PASS_WALK.take();
    assert!(
        !left.get(),
        "the lane's start left its hook on the tenure's thread: {tenured:?}"
    );
    let done = done.unwrap_or_else(|why| panic!("{why}: {tenured:?}"));
    assert!(
        device.killed.get(),
        "the tenure ended ahead of the kill: the wire took no poll behind the client's end: {tenured:?}"
    );
    Ran {
        tenured,
        done,
        opened: at_open.get(),
    }
}

/// `Windowed` gives the tenures of the calling thread a serving window of their own until it drops.
struct Windowed;

impl Windowed {
    fn set(window_us: u64) -> Self {
        WINDOW.set(Some(window_us));
        Self
    }
}

impl Drop for Windowed {
    fn drop(&mut self) {
        WINDOW.set(None);
    }
}

#[test]
fn a_lane_held_for_longer_than_one_serving_window_leaves_the_owner_serving_exact_hits() {
    const WINDOW_US: u64 = 2_500_000;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let instant = Instant::PublishSubmitted;
    let acts = acts();
    let window = Windowed::set(WINDOW_US);
    let ran = armed(
        &setup,
        &mut rig,
        &mut doubled,
        Scene::of(instant),
        |remote, seen| {
            let held = held(seen.dir, instant)?;
            std::thread::sleep(Duration::from_micros(WINDOW_US + WINDOW_US / 4));
            let hits = hits(remote, &acts)?;
            Ok((held, hits, answered(seen.dir, Want::Record)?))
        },
    );
    drop(window);
    assert_eq!(ran.tenured.open, Opened::Cold, "{:?}", ran.tenured);
    let (held, hits, after) = ran.done;
    assert!(!hits.is_empty(), "the pattern keeps a key's first fill");
    for (key, bytes) in hits {
        let exact = acts.content(key, acts.issued(key));
        assert_eq!(bytes, Some(exact), "key {key} behind a hold of one window");
    }
    assert!(held_at(&after, instant), "the lane stands held: {after:?}");
    assert!(pass(&after).turns > pass(&held).turns, "{held:?} {after:?}");
    assert_eq!(pass(&after).committed, None, "{after:?}");
    assert!(pass(&held).before.is_some(), "{held:?}");
    assert_eq!(
        named(&setup),
        pass(&held).before,
        "a Publish held ahead of its store write and ended with the tenure wrote nothing"
    );
    // The case's window is the tenure's bounds: one that does not pass the Report's period and deadline is
    // refused there.
    const SHORT_US: u64 = 1_050_000;
    let other = owner_setup();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = self::rig(&fresh);
    let _window = Windowed::set(SHORT_US);
    let refused = tenured_by(&mut rig, &mut Doubled::new(), &other, Run::of(1));
    assert_eq!(
        (refused.open, refused.code.as_str()),
        (Opened::Refused, "bounds"),
        "{refused:?}"
    );
    let why = refused.reason.unwrap_or_default();
    assert!(
        why.contains(&format!("WindowTooShort {{ window: {SHORT_US}")),
        "{why}"
    );
}

/// `again` runs start 2 over the medium `killed` left, under a watch that is given `instant` as every start of
/// a cycle is, and returns its tenure with the checkpoint its record `cell-loaded.2` names. A start behind an
/// earlier start whose open was accepted arms nothing, so the watch installs no hook.
fn again(
    setup: &Setup,
    killed: &Sim<'_>,
    doubled: &mut Doubled,
    instant: Instant,
) -> (Tenured, Option<Checkpoint>) {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut next, _) = rig(&arena);
    next.media = Rc::clone(&killed.media);
    let (dir, base) = (&setup.state, based(&setup.state));
    let watch = Watch::of(dir, &base, (2, KEYS), Some(instant), Box::new(|| ())).unwrap();
    let watching = watching(watch);
    let unhooked =
        hold::PASS.with_borrow(Option::is_none) && hold::LANE.with_borrow(Option::is_none);
    assert!(
        unhooked,
        "a start behind an earlier accepted open installs no hook"
    );
    let run = Run {
        pattern: super::commands::counted(&acts()),
        ..Run::of(2)
    };
    let tenured = tenured_by(&mut next, doubled, setup, run);
    drop(watching);
    let loaded = Loaded::read(dir, &base, 2).unwrap();
    (tenured, loaded.expect("cell-loaded.2").checkpoint)
}

#[test]
fn each_pass_instant_holds_at_its_stage_while_reads_are_served_and_the_next_start_opens_warm_with_a_record_of_the_checkpoint_the_store_names()
 {
    let mut whole_stages = Vec::new();
    for instant in PASSES {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (acts, word) = (acts(), instant.word());
        let ran = armed(
            &setup,
            &mut rig,
            &mut doubled,
            Scene::of(instant),
            |remote, seen| {
                let idle = (answered(seen.dir, Want::Record)?, seen.handed());
                let asked = ask_for(seen.dir, &based(seen.dir), 1, Want::Pass)?;
                let shows = |record: &Record| held_at(record, instant);
                let held = recorded(seen.dir, shows, "of the hold")?;
                let walk = seen.walk();
                let (written, read) = seen.handed();
                let hits = hits(remote, &acts)?;
                let after = answered(seen.dir, Want::Record)?;
                let pass = (written - idle.1.0, read - idle.1.1);
                Ok((idle, (asked, held, walk), hits, after, pass, seen.handed()))
            },
        );
        let first = ran.opened.expect("the tenure's first Publish");
        let ((idle, at_idle), (asked, held, walk), hits, after, (written, read), later) = ran.done;
        assert_eq!(
            (pass(&idle).stage.as_str(), pass(&idle).reached, at_idle),
            (
                IDLE,
                false,
                (u64::from(first.units), u64::from(first.units))
            ),
            "{word}: ahead of the ask the device took the first Publish's units alone: {idle:?}"
        );
        assert_eq!(
            held.instant, word,
            "{word}: the owner records the hold itself"
        );
        assert_eq!(
            held.ask,
            Some(asked),
            "{word}: the hold's record states the number of the ask for its pass, the last the owner answered: {held:?}"
        );
        assert!(
            held_at(&held, instant) && pass(&held).reached,
            "{word}: {held:?}"
        );
        let unit = (instant == Instant::UnitWritten).then_some(0);
        assert_eq!(pass(&held).unit, unit, "{word}: {held:?}");
        assert_eq!(pass(&held).before, Some(first), "{word}: {held:?}");
        assert_eq!(
            first.session, held.session,
            "{word}: a checkpoint of the tenure"
        );
        // The device, which no hook writes for, shows the stage: the unit writes and the read-backs it was handed
        // for the pass. A unit whose read-back is still to stage shows one read fewer than writes. At `walk-done`
        // the device was handed no unit, which a pass that walks or encodes leaves as well, and the capture state
        // tells them apart: it reads a pass whose walk has ended and which keeps the walk's copy, as no pass does
        // that still walks or that dispatched its encode. The copy holds one member for each key that the
        // client's fill left resident, every key of the pattern but those it invalidates and fills no more.
        match instant {
            Instant::WalkDone => {
                assert_eq!(written, 0, "{word}: no unit is written");
                let resident = |key: &u64| acts.fate(*key) != Fate::Invalidated;
                let members = (0..KEYS).filter(resident).count();
                assert_eq!(
                    walk,
                    Some((true, Some(members))),
                    "{word}: the hold stands behind the walk's end, over a copy of the resident keys"
                );
            }
            Instant::UnitWritten => assert_eq!(written, 1, "{word}: unit 0 alone is written"),
            _ => whole_stages.push((word, written)),
        }
        assert_eq!(read, written, "{word}: each unit written is read back");
        assert_eq!(
            later,
            (at_idle.0 + written, at_idle.1 + read),
            "{word}: the pass was handed a unit command under its hold"
        );
        assert!(!hits.is_empty(), "the pattern keeps a key's first fill");
        for (key, bytes) in hits {
            let exact = acts.content(key, acts.issued(key));
            assert_eq!(bytes, Some(exact), "{word}: key {key} under the hold");
        }
        assert!(
            held_at(&after, instant) && pass(&after).turns > pass(&held).turns,
            "{word}: the owner turned on under the hold: {held:?} {after:?}"
        );
        assert_eq!(
            (pass(&after).unit, pass(&after).before),
            (unit, Some(first))
        );
        let committed = pass(&after).committed;
        let stands = match instant {
            Instant::PublishCommitted => {
                let new = committed.expect("the checkpoint the returned read named");
                assert_eq!(pass(&held).committed, Some(new), "{held:?}");
                assert_eq!(
                    (new.session, new.capture),
                    (first.session, first.capture + 1)
                );
                assert_eq!(u64::from(new.units), written, "{word}: the stage's units");
                new
            }
            _ => {
                assert_eq!(committed, None, "{word}: {after:?}");
                first
            }
        };
        assert_eq!(
            named(&setup),
            Some(stands),
            "{word}: the checkpoint the store names"
        );
        let base = based(&setup.state);
        let cold = Loaded::read(&setup.state, &base, 1).unwrap();
        assert_eq!(cold.map(|loaded| loaded.checkpoint), Some(None), "{word}");
        let (second, loaded) = again(&setup, &rig, &mut doubled, instant);
        assert_eq!(second.open, Opened::Warm, "{word}: {second:?}");
        assert_eq!(second.stopped, Stopped::Clean, "{word}: {second:?}");
        assert_eq!(
            loaded,
            Some(stands),
            "{word}: the checkpoint the next start's record names, the one its tenure's load was given"
        );
    }
    let units = whole_stages.last().map(|(_, units)| *units);
    assert!(
        units.is_some_and(|units| units >= 2),
        "a stage of two units: {whole_stages:?}"
    );
    for (word, written) in whole_stages {
        assert_eq!(
            Some(written),
            units,
            "{word}: every unit of the stage is written"
        );
    }
}

/// `Vetted` plants the hook that the next tenure of the calling thread runs behind its vetting step, and removes
/// it when it drops.
struct Vetted;

impl Vetted {
    fn plant(hook: impl FnMut() + 'static) -> Self {
        VETTED.set(Some(Box::new(hook)));
        Self
    }
}

impl Drop for Vetted {
    fn drop(&mut self) {
        VETTED.take();
    }
}

#[test]
fn the_loaded_record_names_the_checkpoint_the_restart_s_own_read_gave_its_load_where_the_role_read_named_another()
 {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let instant = Instant::PublishSubmitted;
    let acts = acts();
    // Start 1 publishes twice, its first Publish and the pass that a release frees, and is killed with a further
    // pass held ahead of its store write: that pass's units stand on the device, and the store names the
    // released pass's checkpoint.
    let ran = armed(
        &setup,
        &mut rig,
        &mut doubled,
        Scene::of(instant),
        |remote, seen| {
            let held = held(seen.dir, instant)?;
            // The released pass's units are written: every unit the device is handed from here on is the next
            // pass's.
            let handed = seen.units();
            answered(seen.dir, Want::Release)?;
            answered(seen.dir, Want::Pass)?;
            changed(remote, &acts)?;
            let published = |record: &Record| pass(record).before != pass(&held).before;
            let second = recorded(
                seen.dir,
                |record| held_at(record, instant) && published(record),
                "of the second hold",
            )?;
            let last = seen.units.last.load(Ordering::Acquire);
            Ok((second, seen.units() - handed, last))
        },
    );
    let (held, units, last) = ran.done;
    let stored = shard_record(&setup);
    let named = stored.checkpoint.expect("the released pass's Publish");
    assert_eq!(pass(&held).before, Some(named.into()), "{held:?}");
    // The held pass's checkpoint, as its Publish would have named it: the next capture of the tenure, in the slot
    // of the last unit the device was handed, over the units the pass wrote. The client sent one put between the
    // two passes, without which the duties defer the further pass; the record that lands below keeps the released
    // pass's cut.
    let slots = FIRST_SLOT_UNIT..delta_region(&acts).start;
    let staged = NamedCheckpoint {
        slot: u32::try_from((last - slots.start) * 3 / (slots.end - slots.start)).unwrap(),
        capture: named.capture + 1,
        units: u32::try_from(units).unwrap(),
        ..named
    };
    assert_ne!(staged.slot, named.slot, "the held pass wrote another slot");
    // Behind the vetting step of start 2, whose role read names the released pass's checkpoint, another writer
    // lands the held pass's Publish, which the restart's own read then returns: the two reads of one start name
    // different checkpoints, and the load is given the second.
    let (mut other, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    let vetted = Rc::new(Cell::new(None));
    let seen = Rc::clone(&vetted);
    let _vetted = Vetted::plant(move || {
        let read = other.read::<ShardRecord>(Key::Shard(shard)).unwrap();
        seen.set(Some(read.value().checkpoint));
        let landed = ShardRecord {
            checkpoint: Some(staged),
            ..*read.value()
        };
        other.replace(&read, landed).unwrap();
    });
    let (restarted, loaded) = again(&setup, &rig, &mut doubled, instant);
    assert_eq!(
        vetted.get(),
        Some(Some(named)),
        "the role read of start 2 named the released pass's checkpoint: {restarted:?}"
    );
    assert_eq!(restarted.open, Opened::Warm, "{restarted:?}");
    assert_eq!(
        loaded,
        Some(staged.into()),
        "the record names the checkpoint the restart's own read gave the load"
    );
}

#[test]
fn a_unit_whose_read_back_is_pending_holds_no_pass_at_unit_written() {
    const WAIT: Duration = Duration::from_millis(100);
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let instant = Instant::UnitWritten;
    let ran = armed(
        &setup,
        &mut rig,
        &mut doubled,
        Scene::of(instant),
        |_, seen| {
            let idle = seen.handed();
            // From here the device executes no read of a checkpoint unit, so the read-back of unit 0 stays pending.
            seen.units.withheld.store(true, Ordering::Release);
            answered(seen.dir, Want::Pass)?;
            let begun = Reading::now();
            while seen.handed() != (idle.0 + 1, idle.1 + 1) {
                if begun.elapsed() > SPAN {
                    let handed = seen.handed();
                    return Err(format!(
                        "the device was not handed the read-back of unit 0: {handed:?} behind {idle:?}"
                    ));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let pending = answered(seen.dir, Want::Record)?;
            std::thread::sleep(WAIT);
            let still = answered(seen.dir, Want::Record)?;
            let handed = seen.handed();
            seen.units.withheld.store(false, Ordering::Release);
            let shows = |record: &Record| held_at(record, instant);
            let held = recorded(seen.dir, shows, "of the hold")?;
            Ok((idle, [pending, still], handed, held))
        },
    );
    let (idle, pending, handed, held) = ran.done;
    for record in &pending {
        let pass = pass(record);
        assert_eq!(
            (pass.stage.as_str(), pass.unit, pass.held, pass.reached),
            (Instant::WalkDone.word(), None, false, false),
            "unit 0 is written and its read-back is pending, so the pass stands at no hold: {record:?}"
        );
    }
    assert_eq!(
        handed,
        (idle.0 + 1, idle.1 + 1),
        "the pass staged no unit behind the pending read-back"
    );
    assert!(
        held_at(&held, instant) && pass(&held).reached,
        "the hold stands once unit 0 read back: {held:?}"
    );
    assert_eq!(pass(&held).unit, Some(0), "{held:?}");
}

#[test]
fn the_last_unit_s_pending_read_back_holds_no_pass_at_units_verified() {
    const WAIT: Duration = Duration::from_millis(100);
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let instant = Instant::UnitsVerified;
    let ran = armed(
        &setup,
        &mut rig,
        &mut doubled,
        Scene::of(instant),
        |_, seen| {
            let idle = seen.handed();
            // The stage behind the fill spans two units. From here the device executes the first read of a
            // checkpoint unit that it is handed, unit 0's, and no further one: the read-back of the stage's last
            // unit stays pending.
            seen.units.spared.store(1, Ordering::Release);
            seen.units.withheld.store(true, Ordering::Release);
            answered(seen.dir, Want::Pass)?;
            let begun = Reading::now();
            while seen.handed() != (idle.0 + 2, idle.1 + 2) {
                if begun.elapsed() > SPAN {
                    let handed = seen.handed();
                    return Err(format!(
                        "the device was not handed the read-back of unit 1: {handed:?} behind {idle:?}"
                    ));
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let pending = answered(seen.dir, Want::Record)?;
            std::thread::sleep(WAIT);
            let still = answered(seen.dir, Want::Record)?;
            let handed = seen.handed();
            seen.units.withheld.store(false, Ordering::Release);
            let shows = |record: &Record| held_at(record, instant);
            let held = recorded(seen.dir, shows, "of the hold")?;
            Ok((idle, [pending, still], handed, held, seen.handed()))
        },
    );
    let (idle, pending, handed, held, later) = ran.done;
    for record in &pending {
        let pass = pass(record);
        assert_eq!(
            (pass.stage.as_str(), pass.unit, pass.held, pass.reached),
            (Instant::UnitWritten.word(), Some(0), false, false),
            "the last unit is written and its read-back is pending, so the pass stands at no hold: {record:?}"
        );
    }
    assert_eq!(
        handed,
        (idle.0 + 2, idle.1 + 2),
        "the pass staged no unit behind the pending read-back"
    );
    assert!(
        held_at(&held, instant) && pass(&held).reached,
        "the hold stands once the last unit read back: {held:?}"
    );
    assert_eq!(
        later, handed,
        "the withheld read was the stage's last: the device is handed no unit between it and the hold"
    );
}

#[test]
fn behind_the_tenure_s_first_publish_no_pass_starts_until_a_command_asks_for_one() {
    const WAIT: Duration = Duration::from_millis(100);
    let run = |instant: Option<Instant>, above: Option<u32>| {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let scene = Scene {
            instant,
            ..Scene::default()
        };
        // The control reads the store through a client of its own, opened on this thread, which holds the lock.
        let mut store = above.map(|above| (above, crate::soak::gated_client(&setup.lock).unwrap()));
        let ran = armed(&setup, &mut rig, &mut doubled, scene, move |_, seen| {
            let early = answered(seen.dir, Want::Record)?;
            let walk = seen.walk();
            // The control waits, to a bound, until the store names a capture above the armed leg's first: its
            // next pass published. The fixed wait behind it is the armed leg's watch.
            if let Some((above, (client, (shard, ..)))) = store.as_mut() {
                let begun = Reading::now();
                loop {
                    let read = client.read::<ShardRecord>(Key::Shard(*shard));
                    let read = read.map_err(|error| format!("the control's read: {error:?}"))?;
                    let named = read.value().checkpoint;
                    if named.is_some_and(|named| named.capture > *above) {
                        break;
                    }
                    if begun.elapsed() > SPAN {
                        return Err(format!("the store names no capture above {above}"));
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
            std::thread::sleep(WAIT);
            let late = answered(seen.dir, Want::Record)?;
            let walks = [walk, seen.walk()];
            Ok((early, late, seen.units(), walks, seen.idle_over_pass()))
        });
        let first = ran.opened.expect("the tenure's first Publish");
        (ran.done, first, named(&setup))
    };
    let ((early, late, units, walks, idle_over_pass), first, last) =
        run(Some(Instant::WalkDone), None);
    // The idle hold of a record is the seam's word, and a device that was handed no further unit is left by a
    // pass that still walks as well. The capture state tells them apart: behind each record it reads no pass,
    // and the seam showed the hook the idle stage on no turn that began with a standing pass.
    for (record, walk) in [&early, &late].into_iter().zip(walks) {
        let pass = pass(record);
        assert_eq!((pass.stage.as_str(), pass.held), (IDLE, true), "{record:?}");
        assert_eq!((pass.before, pass.committed), (None, None), "{record:?}");
        assert!(!pass.reached, "{record:?}");
        assert_eq!(walk, None, "the idle hold stands with no pass: {record:?}");
    }
    assert_eq!(
        idle_over_pass, 0,
        "the seam showed the idle stage on a turn that began with a standing pass"
    );
    assert!(pass(&late).turns > pass(&early).turns, "{early:?} {late:?}");
    assert_eq!(
        last,
        Some(first),
        "the store names the first Publish to the tenure's end"
    );
    assert_eq!(
        units,
        u64::from(first.units),
        "the device was handed the units of the first Publish and of no other pass"
    );
    let ((unarmed, _, unheld_units, ..), _, unheld_last) = run(None, Some(first.capture));
    assert_eq!((&unarmed.pass, &unarmed.removal), (&None, &None));
    let later = unheld_last.is_some_and(|last| last.capture > first.capture);
    assert!(
        later && unheld_units > units,
        "with no instant the tenure's passes run on behind its first: {first:?} {unheld_last:?}"
    );
}

/// `settled` asks for the record until it shows the pass let go committed and the idle pass held behind it.
fn settled(dir: &Path) -> Result<Record, String> {
    let begun = Reading::now();
    loop {
        let record = answered(dir, Want::Record)?;
        let pass = pass(&record);
        if pass.committed.is_some() && pass.held && pass.stage == IDLE {
            return Ok(record);
        }
        if begun.elapsed() > SPAN {
            return Err(format!("the released pass did not publish: {record:?}"));
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn a_release_lets_the_held_pass_publish_and_the_idle_pass_then_waits_for_the_next_ask() {
    for instant in [Instant::UnitsVerified, Instant::PublishSubmitted] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let word = instant.word();
        let acts = acts();
        let ran = armed(
            &setup,
            &mut rig,
            &mut doubled,
            Scene::of(instant),
            |remote, seen| {
                let held = held(seen.dir, instant)?;
                let released = answered(seen.dir, Want::Release)?;
                // The ask finds the released pass still running or idle, and is owed the next pass either way; the
                // hook's case shows that it stands beside a released pass. The pass it lets go starts behind the
                // act that follows the ask's answer.
                answered(seen.dir, Want::Pass)?;
                changed(remote, &acts)?;
                let committed = |record: &Record| pass(record).before != pass(&held).before;
                let second = recorded(
                    seen.dir,
                    |record| held_at(record, instant) && committed(record),
                    "of the second hold",
                )?;
                Ok((held, released, second))
            },
        );
        let first = ran.opened.expect("the tenure's first Publish");
        let (held, released, second) = ran.done;
        assert_eq!(pass(&held).before, Some(first), "{word}: {held:?}");
        assert!(
            !pass(&released).held && pass(&released).reached,
            "{word}: a release ends the hold and leaves its mark: {released:?}"
        );
        let published = pass(&second)
            .before
            .expect("the checkpoint the released pass committed");
        assert_eq!(
            (published.session, published.capture),
            (first.session, first.capture + 1),
            "{word}: the released pass is the next pass of the tenure"
        );
        assert_eq!(pass(&second).committed, None, "{word}: {second:?}");
        assert_eq!(
            named(&setup),
            Some(published),
            "{word}: the released pass published, and the second holds short of its store write"
        );
    }
}

#[test]
fn an_invalidation_taken_under_a_held_lane_stands_in_the_record_until_it_is_sent_again_behind_the_release()
 {
    const WAIT_US: u64 = 300_000;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let instant = Instant::PublishSubmitted;
    let acts = acts();
    let gone = kept(&acts)[0];
    let invalidate = Request {
        op: Op::Invalidate,
        key: gone,
        version: acts.issued(gone),
        class: acts.class(gone),
    };
    let scene = Scene {
        wait_us: Some(WAIT_US),
        stalled: Some(invalidate),
        ..Scene::of(instant)
    };
    let ran = armed(&setup, &mut rig, &mut doubled, scene, |remote, seen| {
        let dir = seen.dir;
        let held = held(dir, instant)?;
        let unanswered = remote.call(invalidate)?.replied;
        let unwritten = answered(dir, Want::Record)?;
        let missed = read(remote, &acts, gone)?;
        let mut standing = answered(dir, Want::Record)?;
        let begun = Reading::now();
        while !standing
            .removal
            .is_some_and(|removal| removal.persisted == Some(true))
        {
            if begun.elapsed() > SPAN {
                return Err(format!(
                    "the removal's record stayed unwritten: {standing:?}"
                ));
            }
            std::thread::sleep(Duration::from_millis(2));
            standing = answered(dir, Want::Record)?;
        }
        answered(dir, Want::Release)?;
        let published = settled(dir)?;
        let again = remote.call(invalidate)?.replied;
        let cleared = answered(dir, Want::Record)?;
        let replied = (unanswered, again);
        Ok((
            held, replied, unwritten, standing, missed, published, cleared,
        ))
    });
    let (held, (unanswered, again), unwritten, standing, missed, published, cleared) = ran.done;
    assert_eq!(
        held.removal, None,
        "no invalidation is in flight at the hold: {held:?}"
    );
    assert_eq!(
        unanswered,
        Replied::Error,
        "a held lane writes no coverage page, so the invalidation is not acknowledged"
    );
    let above = Removal {
        key: gone,
        version: invalidate.version,
        persisted: Some(false),
    };
    assert_eq!(unwritten.removal, Some(above), "{unwritten:?}");
    assert!(
        unwritten.journal.persisted < unwritten.journal.head,
        "the removal's journal block is unwritten: {unwritten:?}"
    );
    let inside = Removal {
        persisted: Some(true),
        ..above
    };
    assert_eq!(standing.removal, Some(inside), "{standing:?}");
    assert!(held_at(&standing, instant), "{standing:?}");
    assert_eq!(
        standing.in_flight, None,
        "the wire gave the act up: {standing:?}"
    );
    assert_eq!(standing.acked, held.acked, "{standing:?}");
    assert_eq!(
        missed, None,
        "the removal took the object ahead of its acknowledgment"
    );
    assert_eq!(published.removal, standing.removal, "{published:?}");
    assert_eq!(
        again,
        Replied::Acked,
        "the owner acknowledges the invalidation sent again"
    );
    assert_eq!(
        (cleared.removal, cleared.acked),
        (None, held.acked + 1),
        "{cleared:?}"
    );
}

#[test]
fn an_invalidation_under_a_held_pass_whose_lane_runs_is_acknowledged_and_stands_in_no_record() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let instant = Instant::WalkDone;
    let acts = acts();
    let gone = kept(&acts)[0];
    let invalidate = Request {
        op: Op::Invalidate,
        key: gone,
        version: acts.issued(gone),
        class: acts.class(gone),
    };
    let ran = armed(
        &setup,
        &mut rig,
        &mut doubled,
        Scene::of(instant),
        |remote, seen| {
            let held = held(seen.dir, instant)?;
            let resident = read(remote, &acts, gone)?;
            let replied = remote.call(invalidate)?.replied;
            let missed = read(remote, &acts, gone)?;
            let after = answered(seen.dir, Want::Record)?;
            Ok((held, resident, replied, missed, after))
        },
    );
    let (held, resident, replied, missed, after) = ran.done;
    assert_eq!(
        resident,
        Some(acts.content(gone, acts.issued(gone))),
        "key {gone} ahead of its invalidation"
    );
    assert_eq!(replied, Replied::Acked);
    assert_eq!(
        missed, None,
        "the acknowledged invalidation removed key {gone} under the hold"
    );
    assert!(held_at(&after, instant), "{after:?}");
    assert_eq!(
        (after.removal, after.acked),
        (None, held.acked + 1),
        "{after:?}"
    );
}

#[test]
fn an_inline_lane_drops_the_lane_s_hook_so_a_lane_instant_holds_nothing_there() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let scene = Scene {
        inline: true,
        ..Scene::of(Instant::PublishSubmitted)
    };
    let ran = armed(&setup, &mut rig, &mut doubled, scene, |_, seen| {
        answered(seen.dir, Want::Pass)?;
        settled(seen.dir)
    });
    let first = ran.opened.expect("the tenure's first Publish");
    let published = ran.done;
    let pass = pass(&published);
    assert!(
        !pass.reached,
        "the pass let go published with no hold: {published:?}"
    );
    let new = pass
        .committed
        .expect("the checkpoint the view names behind the Publish");
    assert_eq!((pass.before, new.capture), (Some(first), first.capture + 1));
    assert_eq!(named(&setup), Some(new));
}

/// A Publish of capture `capture` into `slot` over `read`, its one unit written and read back and its cut proved,
/// as a pass submits one to the lane.
fn publishing(
    named: Option<NamedCheckpoint>,
    read: Read<ShardRecord>,
    (slot, capture): (u32, u32),
) -> Job {
    let tenure = (shard(), SESSION);
    let mut possible = PossiblyNamed::new(tenure, layout(4), named);
    let checkpoint = crate::storage::recovery::checkpoint::Checkpoint {
        shard: tenure.0,
        session: tenure.1,
        capture,
    };
    let units = vec![Box::new([0; UNIT_LEN])];
    let mut staged = StagedCheckpoint::reserved_at(&mut possible, checkpoint, slot, units);
    staged.wrote(0);
    staged.read_back((slot, 0), &[0; UNIT_LEN]);
    let (cap, epoch) = (
        SideCap {
            entries: 1,
            words: 1,
        },
        CaptureEpoch::default(),
    );
    let mut pass = Capture::at_counter(u64::from(capture) - 1);
    pass.start((1, epoch), 1, 0, 1, true, cap).unwrap();
    pass.advance(1).unwrap();
    let publish = Publish {
        own: Target::of(read.value()),
        cut: pass.intact(tenure, epoch).unwrap(),
        possible,
        read,
        epoch,
        staged,
        loss: None,
    };
    Job::Publish(Box::new(publish))
}

#[test]
fn an_inline_lane_built_directly_shows_the_thread_s_hook_no_point_of_a_publish_at_its_submit_or_at_a_deferred_release()
 {
    let _unhooked = Unhooked;
    let store = Shared::new();
    let mut host = client(&store);
    let tenure = ShardRecord {
        attempts: 1,
        ..record()
    };
    host.create_shard(tenure).unwrap();
    let read = host.read::<ShardRecord>(Key::Shard(shard())).unwrap();
    let storage = crate::storage::owner_fixture::storage(8);
    // The hook counts its calls and holds nothing. It stands on the thread ahead of the lane, as one that a
    // watch installed for a lane the thread starts later.
    let calls = Arc::new(AtomicU32::new(0));
    let counting = |calls: &Arc<AtomicU32>| -> LaneHook {
        let calls = Arc::clone(calls);
        Box::new(move |_| {
            calls.fetch_add(1, Ordering::AcqRel);
        })
    };
    hold::LANE.set(Some(counting(&calls)));
    let mut lane = Lane::inline(host, &storage);
    let committed = |lane: &mut Lane<'_, _, _, _>, what: &str| match lane.poll() {
        Some(Done::Publish {
            published: Ok(read),
            ..
        }) => read,
        other => panic!("{what}: {other:?}"),
    };
    lane.submit(publishing(None, read, (0, 1))).unwrap();
    let read = committed(&mut lane, "the Publish run at its submit");
    let first = read.value().checkpoint;
    assert_eq!(first.map(|named| (named.slot, named.capture)), Some((0, 1)));
    // The second Publish is queued ahead of its hook's install and runs at the release.
    lane.inline_mut().defer();
    lane.submit(publishing(first, read, (1, 2))).unwrap();
    assert!(lane.poll().is_none(), "a deferred job runs at its release");
    hold::LANE.set(Some(counting(&calls)));
    assert!(lane.inline_mut().release_deferred());
    let read = committed(&mut lane, "the Publish run at its release");
    let second = read.value().checkpoint;
    assert_eq!(
        second.map(|named| (named.slot, named.capture)),
        Some((1, 2))
    );
    assert_eq!(
        calls.load(Ordering::Acquire),
        0,
        "an inline lane's Publish shows the thread's hook neither of its two points"
    );
    assert!(
        hold::LANE.with_borrow(Option::is_some),
        "the hook stands on the thread behind the inline jobs, for a lane the thread starts later"
    );
    drop(lane.end());
}

#[test]
fn a_publish_whose_store_write_is_refused_shows_the_lane_s_hook_no_committed_point_and_holds_nothing()
 {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let instant = Instant::PublishCommitted;
    let (mut other, (shard, ..)) = crate::soak::gated_client(&setup.lock).unwrap();
    let shown = Arc::new(Mutex::new(Vec::new()));
    let showing = Arc::clone(&shown);
    // The wrap notes each point the lane thread shows. At the second point ahead of a store write, which is the
    // one of the pass let go, another writer replaces the shard record, so that Publish's exact-version write is
    // refused.
    let wrap: Wrap = Box::new(move |mut hook| {
        Box::new(move |point| {
            let submitted = {
                let mut shown = showing.lock().unwrap();
                shown.push(point);
                let submitted = |shown: &&Point| **shown == Point::Submitted;
                shown.iter().filter(submitted).count()
            };
            if (point, submitted) == (Point::Submitted, 2) {
                let read = other.read::<ShardRecord>(Key::Shard(shard)).unwrap();
                let same = *read.value();
                other.replace(&read, same).unwrap();
            }
            hook(point);
        })
    });
    let scene = Scene {
        lane: Some(wrap),
        ..Scene::of(instant)
    };
    let ran = armed(&setup, &mut rig, &mut doubled, scene, |_, seen| {
        answered(seen.dir, Want::Pass)?;
        // The pass let go ends with its Publish refused, and the idle pass behind it is held again.
        let begun = Reading::now();
        loop {
            let record = answered(seen.dir, Want::Record)?;
            let pass = pass(&record);
            if pass.before.is_some() && pass.held && pass.stage == IDLE {
                return Ok(record);
            }
            if begun.elapsed() > SPAN {
                return Err(format!("the pass let go did not end: {record:?}"));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    });
    let first = ran.opened.expect("the tenure's first Publish");
    let committed = |point: &Point| match point {
        Point::Submitted => None,
        Point::Committed(named) => Some(named.map(Checkpoint::from)),
    };
    let points: Vec<_> = shown.lock().unwrap().iter().map(committed).collect();
    assert_eq!(
        points,
        [None, Some(Some(first)), None],
        "the lane's hook is shown the first Publish's two points, and of the refused Publish the point ahead \
         of its store write alone"
    );
    let ended = pass(&ran.done);
    assert_eq!(
        (ended.before, ended.committed, ended.reached),
        (Some(first), None, false),
        "the record shows no hold at the instant and no committed checkpoint: {:?}",
        ran.done
    );
    assert_eq!(
        named(&setup),
        Some(first),
        "the store names the first Publish"
    );
}

#[test]
fn a_publish_left_unanswered_is_settled_ahead_of_the_next_pass_which_starts_from_the_checkpoint_the_store_names()
 {
    // Each row: the Publish whose store write commits and is answered as unknown, counted by its point ahead of
    // the write, and whether the ask for the next pass stands across that Publish's settlement or follows it. The
    // first Publish of a tenure is settled by the Confirm of the open that runs again, and a later one by the
    // settling Confirm of the opened tenure.
    for (unanswered, standing) in [(2, false), (2, true), (1, false)] {
        let row = format!("Publish {unanswered}, standing {standing}");
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let instant = Instant::PublishSubmitted;
        let shown = Arc::new(Mutex::new(Vec::new()));
        let showing = Arc::clone(&shown);
        // The wrap notes each point the lane thread shows. Behind the chosen point ahead of a store write, once
        // the instant's hold there ended, the next write of the lane thread, which is that Publish's, commits
        // and is answered as unknown.
        let wrap: Wrap = Box::new(move |mut hook| {
            Box::new(move |point| {
                let submitted = {
                    let mut shown = showing.lock().unwrap();
                    shown.push(point);
                    let submitted = |shown: &&Point| **shown == Point::Submitted;
                    shown.iter().filter(submitted).count()
                };
                hook(point);
                if (point, submitted) == (Point::Submitted, unanswered) {
                    crate::soak::FAULT.set(Some(crate::soak::Fault::WriteUnanswered));
                }
            })
        });
        let scene = Scene {
            lane: Some(wrap),
            ..Scene::of(instant)
        };
        let acts = acts();
        let ran = armed(&setup, &mut rig, &mut doubled, scene, |remote, seen| {
            let first = held(seen.dir, instant)?;
            if unanswered == 1 {
                return Ok((first, None, None));
            }
            answered(seen.dir, Want::Release)?;
            let settled = match standing {
                true => None,
                false => Some(settled(seen.dir)?),
            };
            ask_for(seen.dir, &based(seen.dir), 1, Want::Pass)?;
            changed(remote, &acts)?;
            let next = |record: &Record| pass(record).before != pass(&first).before;
            let second = recorded(
                seen.dir,
                |record| held_at(record, instant) && next(record),
                "of the second hold",
            )?;
            Ok((first, settled, Some(second)))
        });
        let opened = ran.opened.expect("the tenure's first Publish");
        let (first, settled, second) = ran.done;
        let stored = named(&setup).expect("the checkpoint the store names");
        let committed = |point: &Point| match point {
            Point::Submitted => None,
            Point::Committed(named) => Some(named.map(Checkpoint::from)),
        };
        let points: Vec<_> = shown.lock().unwrap().iter().map(committed).collect();
        assert_eq!(
            (pass(&first).before, pass(&first).committed),
            (Some(opened), None),
            "{row}: the first pass let go starts from the tenure's first Publish: {first:?}"
        );
        let Some(second) = second else {
            // The tenure's first Publish showed its hook no committed point, and the open's Confirm found it: the
            // duties count it, so the first ask is owed a pass, which holds ahead of its own store write.
            assert_eq!(points, [None, None], "{row}");
            assert_eq!(stored, opened, "{row}: the store names the first Publish");
            continue;
        };
        assert_eq!(
            points,
            [None, Some(Some(opened)), None, None],
            "{row}: the unanswered Publish shows the lane's hook no committed point"
        );
        assert_eq!(
            (stored.session, stored.capture),
            (opened.session, opened.capture + 1),
            "{row}: the unanswered Publish committed"
        );
        if let Some(settled) = settled {
            assert_eq!(
                (pass(&settled).before, pass(&settled).committed),
                (Some(opened), Some(stored)),
                "{row}: the Confirm's rise is the commit of the pass whose Publish it found: {settled:?}"
            );
        }
        assert_eq!(
            (pass(&second).before, pass(&second).committed),
            (Some(stored), None),
            "{row}: the next pass starts from the checkpoint the store names and has committed none: {second:?}"
        );
    }
}

#[test]
fn a_hold_s_record_whose_publication_fails_is_told_once_and_tried_no_further_while_the_owner_serves()
 {
    // The child writes the cell's lines to its own descriptors, so its standard error holds what was written.
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::passes_tests::a_hold_s_record_whose_publication_fails_is_told_once_and_tried_no_further_while_the_owner_serves",
        Duration::from_secs(120),
        || {
            let setup = owner_setup();
            let arena = shape().arena(TestPlatform::heap(4096));
            let (mut rig, _) = rig(&arena);
            let mut doubled = Doubled::new();
            let instant = Instant::WalkDone;
            let acts = acts();
            // The answer to the ask for a pass is the tenure's first publication of its record, and the record of
            // the hold its second.
            let scene = Scene {
                fails_from: Some(2),
                ..Scene::of(instant)
            };
            let (ran, written) = captured(|| {
                let serving = |remote: &mut Clocked, seen: &Seen<'_>| {
                    let (dir, base) = (seen.dir, based(seen.dir));
                    let asked = answered(dir, Want::Pass)?.ask;
                    let begun = Reading::now();
                    while seen.tried.load(Ordering::Acquire) < 2 {
                        if begun.elapsed() > SPAN {
                            return Err("the owner tried no record of its hold".to_owned());
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    // The hold stands through twenty of the owner's looks, and an ask above the answered number
                    // through twenty more.
                    std::thread::sleep(Duration::from_micros(20 * ASK_PERIOD_US));
                    // The ask behind the failure is a release, whose effect needs no record: the device is handed
                    // a unit of the held pass only once the owner did what the ask wants. The hits and the count
                    // of publications are read behind that, and behind twenty more of the owner's looks.
                    let handed = seen.units();
                    let later = ask_for(dir, &base, 1, Want::Release)?;
                    let begun = Reading::now();
                    while seen.units() == handed {
                        if begun.elapsed() > SPAN {
                            return Err(
                                "the owner did not release the pass behind the failure".to_owned()
                            );
                        }
                        std::thread::sleep(Duration::from_millis(1));
                    }
                    std::thread::sleep(Duration::from_micros(20 * ASK_PERIOD_US));
                    let hits = hits(remote, &acts)?;
                    let left = Record::read(dir, &base, 1)?.ok_or("no record stands")?;
                    let tried = seen.tried.load(Ordering::Acquire);
                    Ok((asked, hits, later, left, tried))
                };
                armed(&setup, &mut rig, &mut doubled, scene, serving).done
            });
            let (asked, hits, later, left, tried) = ran.expect("the tenure returned");
            assert_eq!(
                tried, 2,
                "no publication is tried behind the one that failed, for the hold or for an ask"
            );
            assert_eq!(
                written
                    .matches("cell: cell-instant.1: StorageFull\n")
                    .count(),
                1,
                "the refusal of the hold's record is written once: {written:?}"
            );
            assert!(
                !written.contains("is not written behind an earlier failed publication"),
                "no later turn of the hold tells a second refusal: {written:?}"
            );
            assert_eq!(
                (
                    left.instant.as_str(),
                    left.ask,
                    asked.map(|asked| asked + 1)
                ),
                (ASKED, asked, Some(later)),
                "the answer to the ask for the pass stands, and the ask behind the failure, whose want the owner \
                 did, gets none: {left:?}"
            );
            assert!(!hits.is_empty(), "the pattern keeps a key's first fill");
            for (key, bytes) in hits {
                let exact = acts.content(key, acts.issued(key));
                assert_eq!(
                    bytes,
                    Some(exact),
                    "key {key}: the owner serves on behind the failed publication"
                );
            }
        },
    );
}

#[test]
fn an_ask_for_a_pass_whose_answer_fails_its_publication_lets_one_pass_go_and_none_behind_it() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    // Over an inline lane a lane instant holds nothing, so the pass let go publishes and comes back idle while
    // its ask stands unanswered: the answer is the tenure's first publication of its record, which fails.
    let scene = Scene {
        inline: true,
        fails_from: Some(1),
        ..Scene::of(Instant::PublishSubmitted)
    };
    // The case reads the store through a client of its own, opened on this thread, which holds the lock.
    let mut store = crate::soak::gated_client(&setup.lock).unwrap();
    let ran = armed(&setup, &mut rig, &mut doubled, scene, move |_, seen| {
        let (client, (shard, ..)) = &mut store;
        let mut named = || {
            let read = client.read::<ShardRecord>(Key::Shard(*shard));
            let read = read.map_err(|error| format!("the store's read: {error:?}"))?;
            Ok::<_, String>(read.value().checkpoint)
        };
        let first = named()?.ok_or("the tenure's first Publish")?;
        ask_for(seen.dir, &based(seen.dir), 1, Want::Pass)?;
        let begun = Reading::now();
        while named()? == Some(first) {
            if begun.elapsed() > SPAN {
                return Err("the pass let go did not publish".to_owned());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        // The ask stands above the answered number through twenty of the owner's looks behind its pass.
        std::thread::sleep(Duration::from_micros(20 * ASK_PERIOD_US));
        Ok((first, named()?, seen.tried.load(Ordering::Acquire)))
    });
    let (first, last, tried) = ran.done;
    assert_eq!(
        last.map(|last| (last.session, last.capture)),
        Some((first.session, first.capture + 1)),
        "the ask's want is done once: one pass is let go, and none behind it while the ask stands"
    );
    assert_eq!(
        tried, 1,
        "no publication is tried behind the answer that failed"
    );
}

#[test]
fn the_five_pass_instants_are_words_the_start_admits_and_none_parks_the_owner_or_sizes_a_stream() {
    let words = [
        "walk-done",
        "unit-written",
        "units-verified",
        "publish-submitted",
        "publish-committed",
    ];
    for (word, instant) in words.into_iter().zip(PASSES) {
        assert_eq!(Instant::parse(word), Some(instant));
        assert!(instant.pass() && !instant.held(), "{word}");
        let given = Given::read(&|name| {
            (name == "KESTRIKE_CELL_INSTANT").then(|| std::ffi::OsString::from(word))
        });
        let given = given.unwrap();
        assert_eq!(given.instant, Some(instant));
        assert_eq!(
            given.passed(),
            [("KESTRIKE_CELL_INSTANT".to_owned(), word.to_owned())]
        );
        assert_eq!(given.refills(&acts()), Some(0), "{word}");
        assert!(Pass::of(Some(instant)).is_some(), "{word}");
    }
    for instant in [
        Instant::PayloadWrite,
        Instant::SuffixWrite,
        Instant::Streaming,
    ] {
        assert!(!instant.pass() && Pass::of(Some(instant)).is_none());
    }
    assert!(Pass::of(None).is_none());
    assert_eq!(Instant::parse(IDLE), None, "the idle pass is no instant");
}

#[test]
fn a_record_s_word_pairs_with_its_ask_s_number_as_an_answer_a_hold_or_a_pass_instant_s_hold_states_it()
 {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    // The record states what a hold at either held instant writes, so a row's word and number alone decide it.
    let read = |word: &str, ask: Option<u64>| {
        let record: Record = serde_json::from_value(serde_json::json!({
            "form": super::super::cell::owner::FORM, "run": base.run, "cycle": base.cycle, "ordinal": 1,
            "instant": word, "ask": ask, "session": 7,
            "outstanding": {"payload_writes": 1, "metadata_commands": 1, "table_commands": 0},
            "journal": {"certified": 0, "persisted": 0, "head": 1},
            "tries": {
                "pool_gate": 0, "shard_gates": 0, "capture_owner": 0,
                "capture_lane": {
                    "sample": 0, "continuation": 0, "certification": 0, "extension": 0, "placement": 0,
                    "open": 0,
                },
            },
            "acked": 0, "owed": 0, "in_flight": null, "ranges": [], "unlisted_rise": 0,
            "reuse": null, "pass": null, "removal": null,
        }))
        .unwrap();
        let text = super::instants::line(&record);
        super::super::cell::state::publish(&dir, "cell-instant.1", text.as_bytes()).unwrap();
        Record::read(&dir, &base, 1).map(|record| record.is_some())
    };
    // Each word, and whether the reader admits it beside no number, beside the number 0 and beside the number 1.
    let rows = [
        (ASKED, [false, false, true]),
        ("payload-write-outstanding", [true, false, false]),
        ("suffix-write-outstanding", [true, false, false]),
        ("streaming", [false, false, false]),
        ("walk-done", [true, false, true]),
        ("unit-written", [true, false, true]),
        ("units-verified", [true, false, true]),
        ("publish-submitted", [true, false, true]),
        ("publish-committed", [true, false, true]),
        (IDLE, [false, false, false]),
    ];
    let unpaired = "cell-instant.1 states a word that its ask's number does not pair with";
    for (word, admitted) in rows {
        for (ask, admitted) in [None, Some(0), Some(1)].into_iter().zip(admitted) {
            let expected = match admitted {
                true => Ok(true),
                false => Err(unpaired.to_owned()),
            };
            assert_eq!(read(word, ask), expected, "{word} beside {ask:?}");
        }
    }
}

/// `Unhooked` removes the calling thread's hooks when a case of the hooks returns or unwinds.
struct Unhooked;

impl Drop for Unhooked {
    fn drop(&mut self) {
        super::passes::unhooked();
    }
}

/// Shows the calling thread's pass hook `stage` beside a count of committed Publishes, with no Publish unsettled,
/// as the duties' capture does at the head of a turn.
fn shown(stage: Stage, published: u64) -> bool {
    seamed(stage, published, false)
}

/// Shows the calling thread's pass hook `stage` beside a count of committed Publishes and whether a Publish stands
/// unsettled.
fn seamed(stage: Stage, published: u64, unsettled: bool) -> bool {
    hold::PASS.with_borrow_mut(|hook| {
        hook.as_mut().expect("the pass's hook")(stage, published, unsettled)
    })
}

fn checkpoint(capture: u32) -> NamedCheckpoint {
    NamedCheckpoint {
        slot: capture % 2,
        session: 7,
        capture,
        units: 1,
    }
}

#[test]
fn a_record_s_checkpoint_states_each_member_of_the_named_checkpoint_it_is_made_from() {
    let raw = NamedCheckpoint {
        slot: 2,
        session: 17,
        capture: 9,
        units: 3,
    };
    assert_eq!(
        serde_json::to_value(Checkpoint::from(raw)).unwrap(),
        serde_json::json!({"slot": 2, "session": 17, "capture": 9, "units": 3})
    );
}

#[test]
fn a_release_outside_a_hold_at_the_stage_leaves_the_idle_hold_and_frees_an_owed_pass_of_its_stage()
{
    let _unhooked = Unhooked;
    let mut pass = Pass::of(Some(Instant::WalkDone)).unwrap();
    pass.install();
    let [first, second] = [1, 2].map(|capture| Checkpoint::from(checkpoint(capture)));
    // Ahead of the tenure's first Publish a release holds nothing back, and an ask for a pass stands.
    assert!(pass.wanted(Want::Release, || unreachable!()));
    assert!(
        !shown(Stage::Idle, 0) && !shown(Stage::WalkDone, 0),
        "the pass of the tenure's first Publish runs free"
    );
    assert!(
        !pass.wanted(Want::Pass, || Some(first)),
        "no pass is let go ahead of the first Publish"
    );
    // Under the idle hold a release is done and leaves that hold in its own answer.
    assert!(shown(Stage::Idle, 1));
    assert!(pass.wanted(Want::Release, || unreachable!()));
    assert!(pass.passing(None).held, "a release leaves the idle hold");
    // Beside a pass that is owed and has not ended its walk: a second ask is done and lets none go, and a
    // release takes the hold of that pass's stage away.
    assert!(pass.wanted(Want::Pass, || Some(first)));
    assert!(
        pass.wanted(Want::Pass, || unreachable!()),
        "an ask beside an owed pass is done"
    );
    assert!(pass.wanted(Want::Release, || unreachable!()));
    assert!(
        !pass.wanted(Want::Pass, || unreachable!()),
        "an ask beside an owed, released pass stands"
    );
    assert!(
        !shown(Stage::Idle, 1) && !shown(Stage::WalkDone, 1),
        "the released pass holds nowhere"
    );
    assert!(pass.wanted(Want::Release, || unreachable!()));
    assert!(
        !shown(Stage::WalkDone, 1) && !pass.passing(None).reached,
        "a release repeated beside a released pass holds it nowhere and leaves no mark of a hold"
    );
    // The released pass published: the idle pass is held again, and the next ask's pass holds at its stage.
    assert!(shown(Stage::Idle, 2));
    assert!(pass.wanted(Want::Pass, || Some(second)));
    assert!(!shown(Stage::Idle, 2));
    assert!(
        shown(Stage::WalkDone, 2),
        "the next pass holds at its stage"
    );
    assert!(pass.passing(None).reached);
}

/// The stages of a pass that holds at none of them, each shown beside `published`.
fn passed(published: u64) -> [bool; 3] {
    let stages = [Stage::WalkDone, Stage::UnitWritten(0), Stage::UnitsVerified];
    stages.map(|stage| shown(stage, published))
}

#[test]
fn the_pass_s_hook_frees_the_first_publish_holds_the_idle_pass_behind_it_and_one_stage_of_a_pass_let_go()
 {
    let _unhooked = Unhooked;
    let mut pass = Pass::of(Some(Instant::UnitWritten)).unwrap();
    pass.install();
    assert!(!shown(Stage::Idle, 0));
    assert_eq!(passed(0), [false; 3], "the tenure's first pass");
    assert!(
        !shown(Stage::Idle, 0),
        "a first pass that ended unpublished frees the next"
    );
    assert_eq!(passed(0), [false; 3]);
    assert!(
        shown(Stage::Idle, 1),
        "the idle pass behind the first Publish"
    );
    assert!(
        !pass.turn(),
        "a turn under the idle hold owes no record, and the count of turns restarts at the next stage"
    );
    let (first, second) = (checkpoint(1).into(), checkpoint(2).into());
    assert!(
        !pass.wanted(Want::Pass, || None),
        "the view names no checkpoint yet"
    );
    assert!(shown(Stage::Idle, 1));
    assert!(pass.wanted(Want::Pass, || Some(first)));
    assert!(
        !pass.passing(Some(first)).held,
        "the answer to the ask states the idle pass let go"
    );
    assert_eq!(
        [shown(Stage::Idle, 1), shown(Stage::Idle, 1)],
        [false; 2],
        "owed a pass"
    );
    assert!(!shown(Stage::WalkDone, 1), "another instant's stage");
    assert!(shown(Stage::UnitWritten(0), 1) && shown(Stage::UnitWritten(0), 1));
    assert!(pass.turn(), "the hold's record is owed");
    pass.recorded();
    assert!(!pass.turn(), "the record is published once");
    let held = pass.passing(Some(first));
    assert_eq!(
        (
            held.stage.as_str(),
            held.unit,
            held.held,
            held.turns,
            held.reached
        ),
        ("unit-written", Some(0), true, 2, true)
    );
    assert_eq!((held.before, held.committed), (Some(first), None));
    assert!(pass.wanted(Want::Pass, || unreachable!("a held pass is the ask's pass")));
    assert!(
        shown(Stage::UnitWritten(0), 1),
        "a second ask let no second pass go"
    );
    assert!(pass.wanted(Want::Release, || unreachable!()));
    let released = pass.passing(Some(first));
    assert_eq!(
        (released.held, released.reached),
        (false, true),
        "a release ends the hold at once and leaves its mark"
    );
    assert!(!pass.turn(), "a turn behind the release owes no record");
    assert_eq!(
        pass.passing(Some(first)).turns,
        held.turns,
        "a turn that ends under no hold is not counted"
    );
    assert!(
        !pass.wanted(Want::Pass, || unreachable!("a released pass runs out")),
        "an ask beside a released pass stands until the idle pass"
    );
    let rest = [
        Stage::UnitWritten(0),
        Stage::UnitWritten(1),
        Stage::UnitsVerified,
    ];
    assert_eq!(
        rest.map(|stage| shown(stage, 1)),
        [false; 3],
        "a released pass holds at no later stage"
    );
    assert!(
        shown(Stage::Idle, 2),
        "the idle pass behind the released one"
    );
    assert_eq!(
        pass.passing(Some(first)).committed,
        None,
        "the view lags the Publish"
    );
    assert!(
        !pass.wanted(Want::Pass, || Some(first)),
        "no pass goes against a view that lags the last Publish"
    );
    assert_eq!(pass.passing(Some(second)).committed, Some(second));
    assert!(pass.wanted(Want::Pass, || Some(second)));
    let let_go = pass.passing(Some(second));
    assert_eq!(
        (let_go.before, let_go.committed, let_go.reached),
        (Some(second), None, false)
    );
    assert!(!shown(Stage::Idle, 2) && !shown(Stage::WalkDone, 2));
    assert!(
        shown(Stage::UnitWritten(0), 2),
        "the next pass let go holds again"
    );
}

#[test]
fn a_pass_let_go_that_never_stands_at_its_stage_leaves_no_mark_and_spends_its_ask_behind_its_walk()
{
    let _unhooked = Unhooked;
    let mut pass = Pass::of(Some(Instant::UnitWritten)).unwrap();
    pass.install();
    assert!(shown(Stage::Idle, 1));
    let (first, second) = (checkpoint(1).into(), checkpoint(2).into());
    assert!(pass.wanted(Want::Pass, || Some(first)));
    let one_unit = [Stage::Idle, Stage::WalkDone, Stage::UnitsVerified];
    assert_eq!(
        one_unit.map(|stage| shown(stage, 1)),
        [false; 3],
        "a stage of one unit shows no unit written"
    );
    assert!(
        shown(Stage::Idle, 2),
        "the ask is spent on the pass that ended its walk"
    );
    let published = pass.passing(Some(second));
    assert_eq!(
        (
            published.stage.as_str(),
            published.reached,
            published.committed
        ),
        (IDLE, false, Some(second)),
        "a pass that published with no hold was not held at its stage"
    );
    assert!(pass.wanted(Want::Pass, || Some(second)));
    assert_eq!(
        [shown(Stage::Idle, 2), shown(Stage::Idle, 2)],
        [false; 2],
        "a pass abandoned in its walk leaves the ask owed"
    );
    assert!(!shown(Stage::WalkDone, 2));
    assert!(
        shown(Stage::Idle, 2),
        "a pass abandoned behind its walk spends the ask"
    );
    let abandoned = pass.passing(Some(second));
    assert_eq!((abandoned.reached, abandoned.committed), (false, None));
    assert!(
        pass.wanted(Want::Pass, || Some(second)),
        "the next ask is owed a pass"
    );
    assert!(!shown(Stage::Idle, 2));
}

#[test]
fn an_ask_for_a_pass_stands_while_a_publish_is_unsettled_and_its_pass_starts_from_the_checkpoint_the_confirm_settled()
 {
    let [first, second] = [1, 2].map(|capture| Checkpoint::from(checkpoint(capture)));
    // Each row: the checkpoint the owner's view names when the ask is looked at while the Publish stands
    // unsettled, the first ahead of the view's move and the second between the view and the Confirm, and
    // whether the Confirm finds the Publish committed.
    for (viewed, committed) in [(first, true), (second, true), (first, false)] {
        let row = format!("view {}, committed {committed}", viewed.capture);
        let _unhooked = Unhooked;
        let mut pass = Pass::of(Some(Instant::WalkDone)).unwrap();
        pass.install();
        // Behind the tenure's first Publish a pass is let go, held at its stage and released. Its Publish's store
        // write returns an error: no point of the lane shows a commit, the count stays, and the pass comes back
        // idle with that Publish unsettled.
        assert!(seamed(Stage::Idle, 1, false));
        assert!(pass.wanted(Want::Pass, || Some(first)));
        assert!(!seamed(Stage::Idle, 1, false));
        assert!(seamed(Stage::WalkDone, 1, false));
        assert!(pass.wanted(Want::Release, || unreachable!()));
        assert!(!seamed(Stage::WalkDone, 1, false));
        assert!(seamed(Stage::Idle, 1, true), "{row}: the idle pass is held");
        assert!(
            !pass.wanted(Want::Pass, || Some(viewed)),
            "{row}: an ask stands while a Publish is unsettled"
        );
        assert!(
            seamed(Stage::Idle, 1, true),
            "{row}: the ask that stands lets no pass go"
        );
        // The Confirm settles the Publish: the seam shows the count it raised and no Publish unsettled in one
        // call, and the owner's view names the checkpoint the Confirm read.
        let (count, named) = match committed {
            true => (2, second),
            false => (1, first),
        };
        assert!(seamed(Stage::Idle, count, false));
        assert_eq!(
            pass.passing(Some(named)).committed,
            committed.then_some(second),
            "{row}: the rise is the commit of the pass whose Publish the Confirm found"
        );
        assert!(
            pass.wanted(Want::Pass, || Some(named)),
            "{row}: a later look lets the pass go"
        );
        assert!(!seamed(Stage::Idle, count, false));
        assert!(
            seamed(Stage::WalkDone, count, false),
            "{row}: the hold at the stage"
        );
        let held = pass.passing(Some(named));
        assert_eq!(
            (held.before, held.committed),
            (Some(named), None),
            "{row}: the pass starts from the settled checkpoint and has committed none"
        );
        // That pass ends with no Publish. The count rose for no pass since it was let go, so the next ask is
        // owed a pass against the same view.
        assert!(pass.wanted(Want::Release, || unreachable!()));
        assert!(seamed(Stage::Idle, count, false));
        assert!(
            pass.wanted(Want::Pass, || Some(named)),
            "{row}: an ask behind a pass that ended with no Publish is owed a pass"
        );
    }
}

/// Shows `lane` the `point` on a thread of its own and returns the hook once its call returned. A hook that
/// holds at the point fails the case in place of hanging it.
fn returned(mut lane: LaneHook, point: Point) -> LaneHook {
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        lane(point);
        let _ = told.send(lane);
    });
    let returned = heard.recv_timeout(SPAN);
    returned.unwrap_or_else(|_| panic!("the lane's hook held at {point:?}"))
}

/// `unwound` shows `lane` the point ahead of a Publish's store write and returns whether the call unwound.
fn unwound(lane: &mut LaneHook) -> bool {
    let shown = std::panic::AssertUnwindSafe(|| lane(Point::Submitted));
    std::panic::catch_unwind(shown).is_err()
}

#[test]
fn the_lane_s_hook_waits_at_its_point_for_a_release_and_unwinds_a_hold_that_the_tenure_s_end_finds()
{
    let _unhooked = Unhooked;
    let mut pass = Pass::of(Some(Instant::PublishSubmitted)).unwrap();
    pass.install();
    let lane = hold::LANE.take().expect("the lane's hook");
    let (first, second) = (checkpoint(1), checkpoint(2));
    assert!(!shown(Stage::Idle, 0));
    assert_eq!(passed(0), [false; 3]);
    let lane = returned(lane, Point::Submitted);
    let lane = returned(lane, Point::Committed(Some(first)));
    assert_eq!(
        pass.passing(None).committed,
        None,
        "the tenure's first Publish is no pass let go"
    );
    assert!(shown(Stage::Idle, 1));
    assert!(pass.wanted(Want::Pass, || Some(first.into())));
    assert!(!shown(Stage::Idle, 1));
    assert_eq!(
        passed(1),
        [false; 3],
        "the lane's instant holds no stage of the pass"
    );
    let held = |pass: &Pass| {
        let begun = Reading::now();
        while !pass.passing(None).held {
            assert!(begun.elapsed() < SPAN, "the lane's hook holds nothing");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    // Each thread that calls the hook is unscoped and tells its end on a channel, so a hook that misses its wake
    // fails the case at the bound in place of hanging it.
    let (told, heard) = std::sync::mpsc::channel();
    let mut hook = lane;
    std::thread::spawn(move || {
        hook(Point::Submitted);
        let _ = told.send(None);
        hook(Point::Committed(Some(second)));
        let _ = told.send(Some(hook));
    });
    held(&pass);
    std::thread::sleep(Duration::from_millis(20));
    assert!(heard.try_recv().is_err(), "the lane ran on under its hold");
    assert_eq!(pass.passing(None).stage, "publish-submitted");
    assert!(pass.wanted(Want::Release, || unreachable!()));
    let woken = heard.recv_timeout(SPAN);
    assert!(
        woken.is_ok_and(|hook| hook.is_none()),
        "the release wakes the hold"
    );
    let committed = heard.recv_timeout(SPAN);
    let mut hook = committed
        .ok()
        .flatten()
        .expect("the hook behind the commit");
    let passing = pass.passing(None);
    assert_eq!(
        (passing.held, passing.committed),
        (false, Some(second.into())),
        "the hook reads the checkpoint the released Publish committed"
    );
    assert!(shown(Stage::Idle, 2));
    assert!(
        !pass.wanted(Want::Pass, || Some(checkpoint(3).into())),
        "no pass goes against a view that names another checkpoint than the returned read"
    );
    assert!(pass.wanted(Want::Pass, || Some(second.into())));
    assert!(!shown(Stage::Idle, 2));
    assert_eq!(passed(2), [false; 3]);
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let ended = unwound(&mut hook);
        let _ = told.send((ended, hook));
    });
    held(&pass);
    pass.ended();
    let unwinding = heard.recv_timeout(SPAN);
    let (ended, mut hook) = unwinding.expect("the tenure's end wakes the hold");
    assert!(ended, "the hold returned to its job at the tenure's end");
    assert!(
        unwound(&mut hook),
        "a hook shown its point behind the tenure's end unwinds with no wait"
    );
}

/// `lane_held` drives turns of the calling thread's watch of start 1 until its record states the lane held at
/// `publish-submitted`, and fails the case at the bound. The lane's hook shows that stage and its hold under the
/// mutex that only its wait gives up, so a turn reads the hold only while the lane thread waits in its hook.
fn lane_held(dir: &Path) {
    let base = based(dir);
    let storage = crate::storage::owner_fixture::storage(8);
    let (named, stopped) = (|| Some(checkpoint(1)), || false);
    let publish = |name: &str, bytes: &[u8]| super::super::cell::state::publish(dir, name, bytes);
    let begun = Reading::now();
    loop {
        turned(|| Turn {
            now_us: 0,
            acts: Counts::default(),
            report: VolumeReport::default(),
            table_commands: 0,
            capture_lost: (LostTries::default(), 0),
            named: &named,
            storage: &storage,
            session: checkpoint(1).session,
            ending: false,
            stopped: &stopped,
            dir,
            publish: &publish,
        });
        let record = Record::read(dir, &base, 1).unwrap();
        if record.is_some_and(|record| held_at(&record, Instant::PublishSubmitted)) {
            return;
        }
        assert!(begun.elapsed() < SPAN, "the lane's hook holds nothing");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_watch_removed_under_a_held_lane_unwinds_the_lane_s_job() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let armed = Some(Instant::PublishSubmitted);
    let watch = Watch::of(&dir, &base, (1, KEYS), armed, Box::new(|| ())).unwrap();
    let watching = watching(watch);
    assert!(shown(Stage::Idle, 1), "a Publish of the tenure committed");
    let mut lane = hold::LANE.take().expect("the lane's hook of the watch");
    // The thread that calls the hook is unscoped and tells its end on a channel, so a hold that the watch's
    // removal does not end fails the case at the bound in place of hanging it.
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = told.send(unwound(&mut lane));
    });
    lane_held(&dir);
    assert!(heard.try_recv().is_err(), "the lane ran on under its hold");
    drop(watching);
    assert_eq!(
        heard.recv_timeout(SPAN),
        Ok(true),
        "the removal of the watch ends the hold by unwinding the lane's job"
    );
}

#[test]
fn a_watch_s_removal_leaves_neither_hook_of_its_pass_instant_on_the_thread() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let armed = Some(Instant::PublishSubmitted);
    let watch = Watch::of(&dir, &base, (1, KEYS), armed, Box::new(|| ())).unwrap();
    let watching = watching(watch);
    let hooked = || {
        (
            hold::PASS.with_borrow(Option::is_some),
            hold::LANE.with_borrow(Option::is_some),
        )
    };
    assert_eq!(
        hooked(),
        (true, true),
        "the watch of a pass instant installs both hooks"
    );
    // No lane starts on this thread, so the lane's hook stands where the watch installed it.
    drop(watching);
    assert_eq!(
        hooked(),
        (false, false),
        "the removal of the watch takes both hooks off the thread, the lane's also where no lane took it"
    );
}

#[test]
fn a_watch_refused_over_a_standing_one_leaves_that_one_its_hold_of_the_lane_s_job_until_its_own_guard_drops()
 {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let armed = Some(Instant::PublishSubmitted);
    let watch = || Watch::of(&dir, &base, (1, KEYS), armed, Box::new(|| ())).unwrap();
    let standing = watching(watch());
    assert!(shown(Stage::Idle, 1), "a Publish of the tenure committed");
    // The refused watch is armed as the standing one is, and the lane's hook is taken behind the refusal: hooks
    // that a refused watch installed would be the ones taken here, and the standing watch's record would state
    // no hold of theirs.
    let second = watch();
    let installed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| watching(second)));
    assert!(
        installed.is_err(),
        "every build refuses a second watch on one thread"
    );
    let mut lane = hold::LANE
        .take()
        .expect("the lane's hook of the standing watch");
    // The thread that calls the hook is unscoped and tells its end on a channel, so a hold that the standing
    // guard's drop does not end fails the case at the bound in place of hanging it.
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = told.send(unwound(&mut lane));
    });
    lane_held(&dir);
    assert!(heard.try_recv().is_err(), "the lane ran on under its hold");
    drop(standing);
    assert_eq!(
        heard.recv_timeout(SPAN),
        Ok(true),
        "the drop of the standing watch's own guard ends its hold by unwinding the lane's job"
    );
}

#[test]
fn a_pass_instant_s_hold_is_recorded_on_no_turn_that_is_ending_or_whose_stop_its_read_sees() {
    // An owner-thread stage and a lane stage, each under a watch whose turns the case drives.
    for instant in [Instant::WalkDone, Instant::PublishSubmitted] {
        let word = instant.word();
        let setup = owner_setup();
        let (dir, base) = (setup.state.clone(), based(&setup.state));
        let storage = crate::storage::owner_fixture::storage(8);
        let watch = Watch::of(&dir, &base, (1, KEYS), Some(instant), Box::new(|| ())).unwrap();
        let watching = watching(watch);
        let (stops, now, holds) = (Cell::new(false), Cell::new(0), Cell::new(0));
        let mark = format!("\"instant\":\"{word}\"");
        // The publisher counts the records of a hold at the instant's stage.
        let publish = |name: &str, bytes: &[u8]| {
            if std::str::from_utf8(bytes).is_ok_and(|line| line.contains(&mark)) {
                holds.set(holds.get() + 1);
            }
            super::super::cell::state::publish(&dir, name, bytes)
        };
        // One turn of the watch, one ask period behind the last, and the record that stands behind it.
        let (stopped, named) = (|| stops.get(), || Some(checkpoint(1)));
        let turn = |ending: bool| {
            now.set(now.get() + ASK_PERIOD_US);
            turned(|| Turn {
                now_us: now.get(),
                acts: Counts::default(),
                report: VolumeReport::default(),
                table_commands: 0,
                capture_lost: (LostTries::default(), 0),
                named: &named,
                storage: &storage,
                session: checkpoint(1).session,
                ending,
                stopped: &stopped,
                dir: &dir,
                publish: &publish,
            });
            Record::read(&dir, &base, 1).unwrap()
        };
        let ask = |want| ask_for(&dir, &base, 1, want).unwrap();
        let stated = |record: &Option<Record>| {
            let record = record.as_ref().expect("a record of the tenure");
            (record.instant.clone(), record.ask, held_at(record, instant))
        };
        // The tenure's first Publish committed and the idle pass is held. An ending turn lets no pass go for an
        // ask; the next turn does.
        assert!(shown(Stage::Idle, 1));
        let let_go = ask(Want::Pass);
        assert!(
            turn(true).is_none(),
            "{word}: an ending turn lets no pass go"
        );
        assert!(shown(Stage::Idle, 1), "{word}: the idle pass stays held");
        assert_eq!(stated(&turn(false)).1, Some(let_go), "{word}");
        assert!(!shown(Stage::Idle, 1), "{word}: the pass is let go");
        // The pass reaches its stage: on this thread through the pass's hook, or on a lane thread through the
        // lane's, whose call returns at the release.
        let lane = hold::LANE.take().expect("the lane's hook of the watch");
        let (told, heard) = std::sync::mpsc::channel();
        if instant == Instant::WalkDone {
            assert!(
                shown(Stage::WalkDone, 1),
                "{word}: the pass holds at its stage"
            );
            drop((lane, told));
        } else {
            std::thread::spawn(move || {
                let mut lane = lane;
                let _ = told.send(unwound(&mut lane));
            });
        }
        // An ending turn answers an ask for the record, which states the hold once it stands, and publishes no
        // record of the hold.
        let begun = Reading::now();
        let asked = loop {
            let asked = ask(Want::Record);
            let answer = stated(&turn(true));
            if answer == (ASKED.to_owned(), Some(asked), true) {
                break asked;
            }
            assert!(begun.elapsed() < SPAN, "{word}: no hold stands: {answer:?}");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(
            holds.get(),
            0,
            "{word}: an ending turn publishes no record of the hold"
        );
        // A turn whose stop the hold's read sees publishes none either, and the first turn behind it that
        // neither ends nor is stopped publishes it, once.
        stops.set(true);
        turn(false);
        assert_eq!(
            holds.get(),
            0,
            "{word}: a stopped turn publishes no record of the hold"
        );
        stops.set(false);
        let recorded = stated(&turn(false));
        turn(false);
        assert_eq!(
            (recorded, holds.get()),
            ((word.to_owned(), Some(asked), true), 1),
            "{word}: the hold is recorded once, by a turn that serves on"
        );
        // An ending turn does no release; the next turn does, and the lane's hook returns to its job.
        let release = ask(Want::Release);
        assert_eq!(
            stated(&turn(true)),
            (word.to_owned(), Some(asked), true),
            "{word}: an ending turn releases no hold"
        );
        assert_eq!(
            stated(&turn(false)),
            (ASKED.to_owned(), Some(release), false),
            "{word}: the release is done on a turn that serves on"
        );
        if instant != Instant::WalkDone {
            assert_eq!(
                heard.recv_timeout(SPAN),
                Ok(false),
                "{word}: the release wakes the lane's hold"
            );
        }
        drop(watching);
    }
}

#[test]
fn an_ask_for_a_pass_stands_while_the_owner_s_view_names_a_checkpoint_of_another_session() {
    let setup = owner_setup();
    let (dir, base) = (setup.state.clone(), based(&setup.state));
    let storage = crate::storage::owner_fixture::storage(8);
    let watch = Watch::of(
        &dir,
        &base,
        (1, KEYS),
        Some(Instant::WalkDone),
        Box::new(|| ()),
    );
    let _watching = watching(watch.unwrap());
    // The shard record names a checkpoint that an earlier session left until the owner's view reads the tenure's
    // own first Publish.
    let own = checkpoint(2);
    let earlier = NamedCheckpoint {
        session: own.session - 1,
        ..checkpoint(1)
    };
    let (viewed, now) = (Cell::new(earlier), Cell::new(0));
    let publish = |name: &str, bytes: &[u8]| super::super::cell::state::publish(&dir, name, bytes);
    let (stopped, named) = (|| false, || Some(viewed.get()));
    // One turn of the watch, one ask period behind the last, and the record that stands behind it.
    let turn = || {
        now.set(now.get() + ASK_PERIOD_US);
        turned(|| Turn {
            now_us: now.get(),
            acts: Counts::default(),
            report: VolumeReport::default(),
            table_commands: 0,
            capture_lost: (LostTries::default(), 0),
            named: &named,
            storage: &storage,
            session: own.session,
            ending: false,
            stopped: &stopped,
            dir: &dir,
            publish: &publish,
        });
        Record::read(&dir, &base, 1).unwrap()
    };
    assert!(shown(Stage::Idle, 1), "a Publish of the tenure committed");
    let asked = ask_for(&dir, &base, 1, Want::Pass).unwrap();
    assert_eq!(
        turn(),
        None,
        "the view names a checkpoint of another session, so the ask stands unanswered"
    );
    assert!(shown(Stage::Idle, 1), "and the idle pass stays held");
    viewed.set(own);
    let answer = turn().expect("the answer to the ask");
    assert_eq!(
        (answer.instant.as_str(), answer.ask, pass(&answer).before),
        (ASKED, Some(asked), Some(own.into())),
        "the pass is let go from the checkpoint of the tenure's own session: {answer:?}"
    );
    assert!(!shown(Stage::Idle, 1), "the pass is let go");
}

#[test]
fn the_removal_s_place_is_the_journal_s_end_on_the_turn_its_record_entered_the_log_and_unknown_without_that_turn()
 {
    let gone = Request {
        op: Op::Invalidate,
        key: 3,
        version: 1,
        class: 0,
    };
    let acts = |acked: u64, flight: Option<Request>| super::ops::Counts {
        taken: acked + u64::from(flight.is_some()),
        acked,
        flight,
    };
    let unread =
        || -> Option<(u64, u64)> { unreachable!("the watch reads no journal on this turn") };
    let place = |pass: &Pass, prefix: u64| pass.removal(prefix).map(|removal| removal.persisted);
    let (inside, above, unknown) = (Some(Some(true)), Some(Some(false)), Some(None));
    let mut pass = Pass::of(Some(Instant::PublishSubmitted)).unwrap();
    let fill = Request {
        op: Op::Fill,
        ..gone
    };
    pass.follow(acts(4, Some(fill)), unread);
    assert_eq!(
        pass.removal(u64::MAX),
        None,
        "a fill in flight is no removal"
    );
    pass.follow(acts(4, Some(gone)), || Some((7, 20)));
    pass.follow(acts(4, Some(gone)), || Some((7, 21)));
    assert_eq!(
        place(&pass, u64::MAX),
        above,
        "every turn was read and no record entered the log"
    );
    pass.follow(acts(4, Some(gone)), || Some((8, 22)));
    assert_eq!(
        [place(&pass, 21), place(&pass, 22), place(&pass, 23)],
        [above, inside, inside],
        "inside the prefix once the prefix reaches the end sampled on the turn the record entered"
    );
    pass.follow(acts(4, Some(gone)), unread);
    pass.follow(acts(4, None), unread);
    let stands = Removal {
        key: 3,
        version: 1,
        persisted: Some(true),
    };
    assert_eq!(
        pass.removal(22),
        Some(stands),
        "an act the wire gave up stands taken"
    );
    pass.follow(acts(5, None), unread);
    assert_eq!(
        pass.removal(22),
        Some(stands),
        "another act's acknowledgment is not its own"
    );
    pass.follow(acts(5, Some(gone)), unread);
    pass.follow(acts(5, None), unread);
    assert_eq!(
        pass.removal(22),
        Some(stands),
        "an act sent again and given up stands: the acknowledgments are counted anew when it is taken again"
    );
    pass.follow(acts(5, Some(gone)), unread);
    pass.follow(acts(6, None), unread);
    assert_eq!(pass.removal(u64::MAX), None, "sent again and acknowledged");
    // The flight of `gone` over the reads of its turns, the first on the turn the wire takes it.
    let flown = |reads: &[Option<(u64, u64)>]| {
        let mut pass = Pass::of(Some(Instant::PublishSubmitted)).unwrap();
        for read in reads {
            pass.follow(acts(0, Some(gone)), || *read);
        }
        pass
    };
    let first = Some((3, 9));
    assert_eq!(
        place(&flown(&[None, first, Some((4, 10))]), u64::MAX),
        unknown,
        "no read on the turn the wire took the act: a later first read can stand behind the record"
    );
    assert_eq!(
        place(&flown(&[first, None, Some((4, 10))]), u64::MAX),
        unknown,
        "a turn of the flight with no read"
    );
    assert_eq!(
        place(&flown(&[first, Some((5, 11))]), u64::MAX),
        unknown,
        "the sequence number rose by more than one between two reads"
    );
    let mut ended = flown(&[first]);
    ended.follow(acts(0, None), || Some((4, 10)));
    assert_eq!(
        [place(&ended, 9), place(&ended, 10)],
        [above, inside],
        "the record entered the log on the turn the wire gave the act up, which is read too"
    );
    let mut unseen = flown(&[first]);
    unseen.follow(acts(0, None), || first);
    unseen.follow(acts(0, Some(gone)), unread);
    assert_eq!(
        place(&unseen, u64::MAX),
        unknown,
        "a flight that ended with no record seen leaves the place unknown, also when the act is sent again"
    );
    let other = Request { key: 5, ..gone };
    let mut replaced = flown(&[first]);
    replaced.follow(acts(0, Some(other)), || first);
    let last = Removal {
        key: 5,
        version: 1,
        persisted: Some(false),
    };
    assert_eq!(
        replaced.removal(u64::MAX),
        Some(last),
        "the record names the invalidation taken last, and one read serves both acts of the turn"
    );
}

#[test]
fn a_panic_in_the_teardown_under_a_held_lane_unwinds_the_tenure_and_joins_no_lane_that_waits_in_its_hook()
 {
    // The tenure runs on a thread of its own, so a teardown that joins a lane thread waiting in its hook fails
    // the case at the bound in place of hanging it.
    const PLANTED: &str = "the hook of the lane's end fails";
    let (told, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let instant = Instant::PublishSubmitted;
        LANE_ENDS.set(Some(Box::new(|| panic!("{}", PLANTED))));
        let saw = AtomicBool::new(false);
        let tenure = std::panic::AssertUnwindSafe(|| {
            let scene = Scene::of(instant);
            let held = |_: &mut Clocked, seen: &Seen<'_>| {
                held(seen.dir, instant)?;
                saw.store(true, Ordering::Release);
                Ok(())
            };
            armed(&setup, &mut rig, &mut doubled, scene, held).done
        });
        let unwound = std::panic::catch_unwind(tenure).err();
        let payload = unwound.and_then(|payload| payload.downcast::<String>().ok());
        let _ = told.send((saw.load(Ordering::Acquire), payload.map(|text| *text)));
    });
    let unwound = heard.recv_timeout(SPAN + SPAN);
    assert_eq!(
        unwound,
        Ok((true, Some(PLANTED.to_owned()))),
        "the client saw the lane held, and the unwind that dropped the duties while the lane thread waited in \
         its hook carries the payload planted at the lane's end"
    );
}
