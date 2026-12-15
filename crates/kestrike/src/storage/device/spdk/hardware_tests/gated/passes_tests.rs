use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant as Reading};

use super::super::cell::channel::{Call, Replied};
use super::super::cell::exercise::fill;
use super::super::cell::measure::Stopped;
use super::super::cell::ops::{Op, Request};
use super::super::cell::owner::Opened;
use super::super::cell::pattern::{Fate, Pattern as Acts};
use super::super::cell::sim::Sim;
use super::commands_tests::{
    Clocked, Held, KEYS, Raised, SPAN, acts, based, delta_region, header, opening, remote, unhooked,
};
use super::instants::{Checkpoint, Given, Instant, Loaded, Record, Want, Watch, ask_for, watching};
use super::ops::{Link, PLANT, Plant};
use super::owner::{Tenured, WINDOW};
use super::owner_tests::{Doubled, Run, rig, shape, shard_record, tenured_by};
use super::passes::{IDLE, Pass, Removal};
use crate::bind::authority_tests::{Setup, owner_setup};
use crate::failover::records::NamedCheckpoint;
use crate::host::lane::hold::{self, Point, Stage};
use crate::storage::owner_fixture::TestPlatform;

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

/// `answered` asks the owner of start 1 for `want` and waits for the record that answers the ask.
fn answered(dir: &Path, want: Want) -> Result<Record, String> {
    let number = ask_for(dir, &based(dir), 1, want)?;
    recorded(dir, |record| record.ask == Some(number), "answers the ask")
}

/// The pass of a record of a tenure that a pass instant armed.
fn pass(record: &Record) -> &super::passes::Passing {
    record.pass.as_ref().expect("a pass instant's record")
}

/// Whether `record` shows the pass or the lane held at the stage of `instant`.
fn held_at(record: &Record, instant: Instant) -> bool {
    (record.pass.as_ref()).is_some_and(|pass| pass.held && pass.stage == instant.word())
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
        Replied::Hit { bytes, .. } => Ok(Some(bytes)),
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

/// `armed` runs start 1 under the watch of `instant` while a client fills the pattern and then does as `after`
/// says. Behind `after` the tenure ends as a kill ends it: no device command executes from then on, and the stop
/// is raised. A tenure of a lane instant runs a threaded lane and recovers on helper threads. `wait_us` is the
/// wire's wait for one act in the place of its own. From the turn the wire takes `stalled` until it takes a get,
/// no write of a journal block executes.
fn armed<T: Send>(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Doubled,
    (instant, wait_us, stalled): (Option<Instant>, Option<u64>, Option<Request>),
    after: impl FnOnce(&mut Clocked, &Path) -> Result<T, String> + Send,
) -> (Tenured, Result<T, String>) {
    let acts = acts();
    let held = Held::default();
    held.hook(rig, delta_region(&acts));
    let stop = Arc::new(AtomicBool::new(false));
    let kill = Arc::new(AtomicBool::new(false));
    let (raised, killed, killing, writes) = (
        Arc::clone(&stop),
        Arc::clone(&kill),
        Rc::clone(&held.killed),
        Rc::clone(&held.removals),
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
    let watch = Watch::of(&dir, &based(&dir), (1, KEYS), instant, Box::new(|| ())).unwrap();
    let watching = watching(watch);
    let (tenured, answered) = std::thread::scope(|threads| {
        let client = threads.spawn(|| {
            let _killed = Raised(&kill);
            let mut remote = remote(&dir)?;
            let session = opening(&dir, 1).session.ok_or("no session")?;
            fill(&mut remote, &dir, (&header(), session), &acts)?;
            after(&mut remote, &dir)
        });
        let run = Run {
            pattern: super::commands::counted(&acts),
            stop: Some(&stop),
            stops_at_open: false,
            patience_us: 200_000,
            threaded: instant.is_some_and(threaded),
            ..Run::of(1)
        };
        let tenured = tenured_by(rig, doubled, setup, run);
        (tenured, client.join().unwrap())
    });
    drop(watching);
    unhooked();
    (tenured, answered)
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
    const WINDOW_US: u64 = 1_500_000;
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let mut doubled = Doubled::new();
    let _window = Windowed::set(WINDOW_US);
    let instant = Instant::PublishSubmitted;
    let acts = acts();
    let (tenured, served) = armed(
        &setup,
        &mut rig,
        &mut doubled,
        (Some(instant), None, None),
        |remote, dir| {
            ask_for(dir, &based(dir), 1, Want::Pass)?;
            let held = recorded(dir, |record| held_at(record, instant), "of the hold")?;
            std::thread::sleep(Duration::from_micros(WINDOW_US + WINDOW_US / 4));
            let mut hits = Vec::new();
            for key in kept(&acts) {
                hits.push((key, read(remote, &acts, key)?));
            }
            Ok((held, hits, answered(dir, Want::Record)?))
        },
    );
    let (held, hits, after) = served.unwrap_or_else(|why| panic!("{why}: {tenured:?}"));
    assert_eq!(tenured.open, Opened::Cold, "{tenured:?}");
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
}

/// `again` runs start 2 over the medium `killed` left and returns its tenure with the checkpoint its record
/// `cell-loaded.2` names.
fn again(setup: &Setup, killed: &Sim<'_>, doubled: &mut Doubled) -> (Tenured, Option<Checkpoint>) {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut next, _) = rig(&arena);
    next.media = Rc::clone(&killed.media);
    let run = Run {
        pattern: super::commands::counted(&acts()),
        ..Run::of(2)
    };
    let tenured = tenured_by(&mut next, doubled, setup, run);
    let loaded = Loaded::read(&setup.state, &based(&setup.state), 2).unwrap();
    (tenured, loaded.expect("cell-loaded.2").checkpoint)
}

#[test]
fn each_pass_instant_holds_at_its_stage_while_reads_are_served_and_the_next_start_loads_the_checkpoint_it_names()
 {
    for instant in PASSES {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (acts, word) = (acts(), instant.word());
        let armed_with = (Some(instant), None, None);
        let (first, served) = armed(&setup, &mut rig, &mut doubled, armed_with, |remote, dir| {
            let let_go = answered(dir, Want::Pass)?;
            let held = recorded(dir, |record| record.instant == word, "of the hold")?;
            let mut hits = Vec::new();
            for key in kept(&acts) {
                hits.push((key, read(remote, &acts, key)?));
            }
            Ok((let_go, held, hits, answered(dir, Want::Record)?))
        });
        let (let_go, held, hits, after) =
            served.unwrap_or_else(|why| panic!("{word}: {why}: {first:?}"));
        assert_eq!(held.ask, None, "{word}: the owner records a hold unasked");
        assert!(held_at(&held, instant), "{word}: {held:?}");
        assert!(pass(&held).reached && !pass(&let_go).reached, "{word}");
        let unit = (instant == Instant::UnitWritten).then_some(0);
        assert_eq!(pass(&held).unit, unit, "{word}: {held:?}");
        let before = pass(&let_go).before;
        assert!(before.is_some(), "{word}: {let_go:?}");
        assert_eq!(before.map(|named| named.session), Some(held.session));
        assert_eq!(pass(&held).before, before, "{word}: {held:?}");
        assert!(!hits.is_empty(), "the pattern keeps a key's first fill");
        for (key, bytes) in hits {
            let exact = acts.content(key, acts.issued(key));
            assert_eq!(bytes, Some(exact), "{word}: key {key} under the hold");
        }
        assert!(
            held_at(&after, instant) && pass(&after).turns > pass(&held).turns,
            "{word}: the pass moved over turns that served reads: {held:?} {after:?}"
        );
        assert_eq!((pass(&after).unit, pass(&after).before), (unit, before));
        let committed = pass(&after).committed;
        let stands = match instant {
            Instant::PublishCommitted => {
                assert!(committed.is_some() && committed != before, "{after:?}");
                assert_eq!(pass(&held).committed, committed, "{held:?}");
                committed
            }
            _ => {
                assert_eq!(committed, None, "{word}: {after:?}");
                before
            }
        };
        assert_eq!(
            named(&setup),
            stands,
            "{word}: the checkpoint the store names"
        );
        let base = based(&setup.state);
        let cold = Loaded::read(&setup.state, &base, 1).unwrap();
        assert_eq!(cold.map(|loaded| loaded.checkpoint), Some(None), "{word}");
        let (second, loaded) = again(&setup, &rig, &mut doubled);
        assert_eq!(second.open, Opened::Warm, "{word}: {second:?}");
        assert_eq!(second.stopped, Stopped::Clean, "{word}: {second:?}");
        assert_eq!(
            loaded, stands,
            "{word}: the checkpoint the next start loaded"
        );
    }
}

#[test]
fn behind_the_tenure_s_first_publish_no_pass_starts_until_a_command_asks_for_one() {
    const WAIT: Duration = Duration::from_millis(100);
    let run = |instant: Option<Instant>| {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let mut doubled = Doubled::new();
        let (tenured, asked) = armed(
            &setup,
            &mut rig,
            &mut doubled,
            (instant, None, None),
            |_, dir| {
                let early = answered(dir, Want::Record)?;
                std::thread::sleep(WAIT);
                Ok((early, answered(dir, Want::Record)?))
            },
        );
        let asked = asked.unwrap_or_else(|why| panic!("{why}: {tenured:?}"));
        let named = named(&setup).expect("the tenure's first Publish");
        (asked, named)
    };
    let ((early, late), first) = run(Some(Instant::WalkDone));
    for record in [&early, &late] {
        let pass = pass(record);
        assert_eq!((pass.stage.as_str(), pass.held), (IDLE, true), "{record:?}");
        assert_eq!((pass.before, pass.committed), (None, None), "{record:?}");
        assert!(!pass.reached, "{record:?}");
    }
    assert!(pass(&late).turns > pass(&early).turns, "{early:?} {late:?}");
    assert_eq!(first.session, late.session);
    let ((unarmed, _), later) = run(None);
    assert_eq!((&unarmed.pass, &unarmed.removal), (&None, &None));
    assert!(
        later.capture > first.capture,
        "with no instant the passes run on, and under one the store names the first: {first:?} {later:?}"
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
        let armed_with = (Some(instant), None, None);
        let (tenured, passed) = armed(&setup, &mut rig, &mut doubled, armed_with, |_, dir| {
            answered(dir, Want::Pass)?;
            let held = recorded(dir, |record| held_at(record, instant), "of the hold")?;
            answered(dir, Want::Release)?;
            let published = settled(dir)?;
            let committed = pass(&published).committed;
            answered(dir, Want::Pass)?;
            let next =
                |record: &Record| held_at(record, instant) && pass(record).before == committed;
            Ok((held, published, recorded(dir, next, "of the second hold")?))
        });
        let (held, published, second) =
            passed.unwrap_or_else(|why| panic!("{word}: {why}: {tenured:?}"));
        let (before, committed) = (pass(&held).before, pass(&published).committed);
        assert_eq!(pass(&published).before, before, "{word}: {published:?}");
        assert!(
            pass(&published).reached,
            "{word}: the released pass was held at its stage: {published:?}"
        );
        assert!(
            before.is_some() && committed != before,
            "{word}: {published:?}"
        );
        assert_eq!(pass(&second).committed, None, "{word}: {second:?}");
        assert_eq!(
            named(&setup),
            committed,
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
    let armed_with = (Some(instant), Some(WAIT_US), Some(invalidate));
    let (tenured, taken) = armed(&setup, &mut rig, &mut doubled, armed_with, |remote, dir| {
        answered(dir, Want::Pass)?;
        let held = recorded(dir, |record| held_at(record, instant), "of the hold")?;
        let unanswered = remote.call(invalidate)?.replied;
        let unwritten = answered(dir, Want::Record)?;
        let missed = read(remote, &acts, gone)?;
        let mut standing = answered(dir, Want::Record)?;
        let begun = Reading::now();
        while !standing.removal.is_some_and(|removal| removal.persisted) {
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
    let (held, (unanswered, again), unwritten, standing, missed, published, cleared) =
        taken.unwrap_or_else(|why| panic!("{why}: {tenured:?}"));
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
        persisted: false,
    };
    assert_eq!(unwritten.removal, Some(above), "{unwritten:?}");
    assert!(
        unwritten.journal.persisted < unwritten.journal.head,
        "the removal's journal block is unwritten: {unwritten:?}"
    );
    let inside = Removal {
        persisted: true,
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
    let armed_with = (Some(instant), None, None);
    let (tenured, taken) = armed(&setup, &mut rig, &mut doubled, armed_with, |remote, dir| {
        answered(dir, Want::Pass)?;
        let held = recorded(dir, |record| held_at(record, instant), "of the hold")?;
        let replied = remote.call(invalidate)?.replied;
        Ok((held, replied, answered(dir, Want::Record)?))
    });
    let (held, replied, after) = taken.unwrap_or_else(|why| panic!("{why}: {tenured:?}"));
    assert_eq!(replied, Replied::Acked, "{tenured:?}");
    assert!(held_at(&after, instant), "{after:?}");
    assert_eq!(
        (after.removal, after.acked),
        (None, held.acked + 1),
        "{after:?}"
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

/// `Unhooked` removes the calling thread's hooks when a case of the hooks returns or unwinds.
struct Unhooked;

impl Drop for Unhooked {
    fn drop(&mut self) {
        super::passes::unhooked();
    }
}

/// Shows the calling thread's pass hook `stage`, as the duties' capture does at the head of a turn.
fn shown(stage: Stage) -> bool {
    hold::PASS.with_borrow_mut(|hook| hook.as_mut().expect("the pass's hook")(stage))
}

fn checkpoint(capture: u32) -> NamedCheckpoint {
    NamedCheckpoint {
        slot: capture % 2,
        session: 7,
        capture,
        units: 1,
    }
}

/// A pass of `instant` whose hooks stand on the calling thread, behind the stages of a first pass that no turn
/// counted unpublished: the next idle turn finds its Publish committed.
fn proved(instant: Instant) -> Pass {
    let mut pass = Pass::of(Some(instant)).unwrap();
    pass.install();
    let stages = [
        Stage::Idle,
        Stage::WalkDone,
        Stage::UnitWritten(0),
        Stage::UnitsVerified,
    ];
    assert_eq!(stages.map(shown), [false; 4], "the tenure's first pass");
    assert!(!pass.turn(0));
    pass
}

#[test]
fn the_pass_s_hook_frees_the_first_publish_holds_the_idle_pass_behind_it_and_one_stage_of_a_pass_let_go()
 {
    let _unhooked = Unhooked;
    let mut pass = Pass::of(Some(Instant::UnitWritten)).unwrap();
    pass.install();
    assert!(!shown(Stage::UnitsVerified));
    assert!(
        !pass.turn(1),
        "the duties count the pass unpublished on the turn that ends it"
    );
    assert!(
        !shown(Stage::Idle),
        "a first pass that ended unpublished frees the next"
    );
    drop(_unhooked);
    let _unhooked = Unhooked;
    let mut pass = proved(Instant::UnitWritten);
    assert!(shown(Stage::Idle), "the idle pass behind the first Publish");
    let (first, second) = (checkpoint(1).into(), checkpoint(2).into());
    assert!(
        !pass.wanted(Want::Pass, || None),
        "the view names no checkpoint yet"
    );
    assert!(shown(Stage::Idle));
    assert!(pass.wanted(Want::Pass, || Some(first)));
    assert_eq!(
        [shown(Stage::Idle), shown(Stage::Idle)],
        [false; 2],
        "owed a pass"
    );
    assert!(!shown(Stage::WalkDone), "another instant's stage");
    assert!(shown(Stage::UnitWritten(0)) && shown(Stage::UnitWritten(0)));
    assert!(pass.turn(0), "the hold's record is owed");
    pass.recorded();
    assert!(!pass.turn(0), "the record is published once");
    let passing = pass.passing(Some(first));
    assert_eq!(
        (
            passing.stage.as_str(),
            passing.unit,
            passing.held,
            passing.turns
        ),
        ("unit-written", Some(0), true, 2)
    );
    assert_eq!((passing.before, passing.committed), (Some(first), None));
    assert!(passing.reached);
    assert!(pass.wanted(Want::Pass, || unreachable!("a pass let go is running")));
    assert!(
        shown(Stage::UnitWritten(0)),
        "a second ask let no second pass go"
    );
    assert!(pass.wanted(Want::Release, || unreachable!()));
    let rest = [
        Stage::UnitWritten(0),
        Stage::UnitWritten(1),
        Stage::UnitsVerified,
    ];
    assert_eq!(
        rest.map(shown),
        [false; 3],
        "a released pass holds at no later stage"
    );
    assert!(shown(Stage::Idle), "the idle pass behind the released one");
    let published = pass.passing(Some(second));
    assert_eq!(
        (published.committed, published.reached),
        (Some(second), true),
        "a release leaves the record of the hold it ended"
    );
    assert!(
        !pass.wanted(Want::Pass, || Some(first)),
        "the view lags the last Publish"
    );
    assert!(pass.wanted(Want::Pass, || Some(second)));
    assert!(!pass.passing(Some(second)).reached);
    assert!(!shown(Stage::Idle) && !shown(Stage::WalkDone));
    assert!(
        shown(Stage::UnitWritten(0)),
        "the next pass let go holds again"
    );
    let passing = pass.passing(Some(second));
    assert_eq!((passing.before, passing.committed), (Some(second), None));
}

#[test]
fn the_lane_s_hook_waits_at_its_point_for_a_release_and_unwinds_a_hold_that_the_tenure_s_end_finds()
{
    let _unhooked = Unhooked;
    let mut pass = proved(Instant::PublishSubmitted);
    let mut lane = hold::LANE.take().expect("the lane's hook");
    let (first, second) = (checkpoint(1), checkpoint(2));
    lane(Point::Submitted);
    lane(Point::Committed(Some(first)));
    assert_eq!(
        pass.passing(None).committed,
        None,
        "the tenure's first Publish"
    );
    assert!(shown(Stage::Idle));
    assert!(pass.wanted(Want::Pass, || Some(first.into())));
    let walked = [Stage::Idle, Stage::WalkDone, Stage::UnitsVerified];
    assert_eq!(
        walked.map(shown),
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
    std::thread::scope(|threads| {
        let (told, heard) = std::sync::mpsc::channel();
        let publishing = threads.spawn(move || {
            lane(Point::Submitted);
            told.send(()).unwrap();
            lane(Point::Committed(Some(second)));
            lane
        });
        held(&pass);
        std::thread::sleep(Duration::from_millis(20));
        assert!(heard.try_recv().is_err(), "the lane ran on under its hold");
        assert_eq!(pass.passing(None).stage, "publish-submitted");
        assert!(pass.wanted(Want::Release, || unreachable!()));
        let mut lane = publishing.join().unwrap();
        heard.recv().unwrap();
        let passing = pass.passing(None);
        assert_eq!(
            (passing.held, passing.committed),
            (false, Some(second.into()))
        );
        assert!(!pass.turn(0));
        assert!(shown(Stage::Idle));
        assert!(pass.wanted(Want::Pass, || Some(second.into())));
        assert_eq!(walked.map(shown), [false; 3]);
        let ended = threads.spawn(move || {
            let unwound = std::panic::AssertUnwindSafe(move || lane(Point::Submitted));
            std::panic::catch_unwind(unwound).is_err()
        });
        held(&pass);
        pass.ended();
        assert!(
            ended.join().unwrap(),
            "the hold returned to its job at the tenure's end"
        );
    });
}
