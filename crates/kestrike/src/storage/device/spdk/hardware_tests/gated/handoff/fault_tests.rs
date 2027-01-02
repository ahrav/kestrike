//! A handoff whose transfer write the store refuses, and one whose write commits with no answer, over two simulated rigs of
//! one medium. The store lane runs on its own thread, where the fault is armed.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use serde_json::Value;

use super::super::super::cell::binding::{Binder, Host as Machine};
use super::super::super::cell::commands::{
    PATTERN, UNWOUND, exit_told, lifecycle, opened_by, stop_run, submitted,
};
use super::super::super::cell::exercise::{
    Ended, caused_end_record, end_record, ended, pending_end_record, record_name, start_record,
};
use super::super::super::cell::inputs::{Base, Launch, Reader};
use super::super::super::cell::ledger::{LEDGER, Line};
use super::super::super::cell::measure::{Stopped, UNSTOPPED, mark};
use super::super::super::cell::ops::Op;
use super::super::super::cell::owner::{FORM, Opened};
use super::super::super::cell::rules::Arm;
use super::super::super::cell::state;
use super::super::super::cell::units::{
    Live, Runner, Stopped as Ceased, Units, Unlaunched, unit_name,
};
use super::super::crash::filled;
use super::super::crash_tests::{Cycle, Hosting, tagged, tenure_as, untouched};
use super::super::instants::{Given, line as line_of, recorded};
use super::super::owner::PARKING;
use super::super::owner_tests::{Doubled, rig, shape, shard_record};
use super::super::successor::{self, Stated};
use super::acts_tests::{STANDBY, limits};
use super::check::remote;
use super::commands::{Stored, stored};
use super::faults::{Instant, TAKEN, Taken, planted};
use super::pair_tests::{self, BOOT, again, carried, checked, handed_over, repeated, succeeded};
use super::records::{ASK, File, HANDOFF, Handoff, Left, Of, files};
use super::resolve::{RESOLVED, Start, judged, made, resolved, returned, role, ruled};
use super::standby::{KIND, Standing};
use super::tenure::arming;
use crate::failover::attachments::InstanceId;
use crate::failover::poll::Holder;
use crate::failover::records::{Host, ShardRecord, VolumeId};
use crate::host::lane::{LANE_HOOK, Point};
use crate::soak::{FAULT, Fault};
use crate::storage::owner_fixture::TestPlatform;

/// The two words of the exercise, each with its fault and whether the second host owns behind it.
const WORDS: [(&str, Instant, bool); 2] = [
    ("transfer-refused", Instant::Refused, false),
    ("transfer-unknown", Instant::Unknown, true),
];

/// The variable takes the exercise's two words and no other. Unset and empty name no fault.
#[test]
fn the_transfer_s_variable_takes_the_two_words_of_the_exercise() {
    let read = |word: Option<&str>| {
        let var = |name: &str| {
            assert_eq!(name, "KESTRIKE_CELL_TRANSFER");
            word.map(Into::into)
        };
        Instant::read(&Reader(&var))
    };
    for (word, fault, _) in WORDS {
        assert_eq!(read(Some(word)), Ok(Some(fault)));
        assert_eq!(serde_json::to_value(fault).unwrap(), word);
    }
    assert_eq!((read(None), read(Some(""))), (Ok(None), Ok(None)));
    let other = read(Some("transfer_refused")).unwrap_err();
    assert!(other.contains("KESTRIKE_CELL_TRANSFER"), "{other}");
}

/// The record of the fault stands behind a transfer whose write took it. A transfer that the client refused ahead of its
/// write leaves no record and no fault for the lane's next write, and neither does one whose enrollment the lane refused. A
/// record that does not publish leaves its error for the owner's thread.
#[test]
fn a_transfer_whose_write_took_no_fault_leaves_no_record_and_no_fault() {
    let cycle = Cycle::new();
    let base = cycle.base();
    let of = Of {
        form: FORM,
        run: base.run.clone(),
        cycle: base.cycle,
        ordinal: 1,
        started: String::new(),
        session: 2,
    };
    let transfer = Instant::Refused;
    let transferred = |base: &Base, submits: bool, writes: bool| {
        let faults = planted(base);
        let hook = LANE_HOOK.take().unwrap();
        let of = of.clone();
        faults.give(Taken { of, transfer });
        if submits {
            hook(Point::TransferSubmitted);
        }
        let armed = submits.then_some(Fault::WriteRefused);
        assert_eq!(FAULT.get(), armed);
        if writes {
            FAULT.set(None);
        }
        hook(Point::Transferred);
        assert_eq!(FAULT.get(), None, "a fault for the lane's next write");
        faults.unpublished()
    };
    let stands = || recorded::<Taken>(cycle.dir(), TAKEN, 1, base).unwrap();
    for (submits, writes) in [(false, false), (true, false)] {
        assert_eq!(transferred(base, submits, writes), None);
        assert_eq!(stands(), None, "{submits}");
    }
    let absent = Base {
        state: cycle.dir().join("absent"),
        ..base.clone()
    };
    let why = transferred(&absent, true, true).expect("no directory");
    assert!(why.contains("cell-handoff-fault.1"), "{why}");

    // A transfer that the lane submits ahead of the tenure's ask is no end by the fault, which the ask's own still takes.
    let faults = planted(base);
    let hook = LANE_HOOK.take().unwrap();
    let reached = |point| {
        hook(point);
        (faults.reached(), FAULT.get())
    };
    assert_eq!(reached(Point::TransferSubmitted), (false, None));
    assert_eq!(reached(Point::Transferred), (false, None));
    let asked = of.clone();
    faults.give(Taken {
        of: asked,
        transfer,
    });
    let armed = Some(Fault::WriteRefused);
    assert_eq!(reached(Point::TransferSubmitted), (true, armed));
    assert_eq!(reached(Point::Transferred), (true, None));
    assert_eq!(stands(), None);

    assert_eq!(transferred(base, true, true), None);
    let of = of.clone();
    assert_eq!(stands(), Some(Taken { of, transfer }));
}

/// The mappings record of a bind in the state directory `dir`, which stands until the device is released.
fn bound(dir: &Path) {
    let mappings = crate::bind::mappings_tests::sample(None);
    mappings.write(&dir.join("mappings")).unwrap();
}

/// What `run` gives while the file at `path` holds what `alter` makes of its text, or is away where that is `None`.
fn altered<T>(
    path: &Path,
    alter: impl FnOnce(&str) -> Option<String>,
    run: impl FnOnce() -> T,
) -> T {
    let kept = std::fs::read_to_string(path).unwrap();
    match alter(&kept) {
        Some(text) => {
            assert_ne!(text, kept, "{path:?}");
            std::fs::write(path, text).unwrap();
        }
        None => std::fs::remove_file(path).unwrap(),
    }
    let ran = run();
    std::fs::write(path, kept).unwrap();
    ran
}

/// `handoff` asked again over the records that it passed under `fault`, one of them at a time another: a cause, the fault's
/// own cause under another launch than the open record's, a clean end that is final or pending, no record of the fault or
/// the other fault's, a device that was not returned, a mark of an unproven stop, and a shard record of the other form or of
/// a third host. Each exits 1 with no line, and the records as they stood pass once more.
fn each_record_refuses_alone(cycle: &Cycle, fault: Instant, record: ShardRecord) {
    let (base, dir) = (cycle.base(), cycle.dir());
    let end = std::fs::read_to_string(dir.join(record_name("end", 1))).unwrap();
    let (other, lands) = match fault {
        Instant::Refused => (Instant::Unknown, false),
        Instant::Unknown => (Instant::Refused, true),
    };
    let unread = |_: &Path| panic!("the store is read behind another record");
    let refused = |end: &str| again(cycle, Some(end), Some(fault), &unread) == (1, false);
    let caused = caused_end_record(base, 1, other.cause()).unwrap();
    let clean = end_record(base, 1, Ended::Clean);
    assert!(refused(&caused) && refused(&clean) && refused(&pending_end_record(base, 1)));
    let taken = dir.join(record_name(TAKEN, 1));
    let another = |text: &str| Some(text.replace(fault.word(), other.word()));
    assert!(altered(&taken, |_| None, || refused(&end)));
    assert!(altered(&taken, another, || refused(&end)));
    let under = |id: Option<&str>| {
        let launch = id.map(|id| Launch {
            id: id.repeat(32),
            state: (1, 1),
        });
        let base = Base {
            launch,
            ..base.clone()
        };
        let end = caused_end_record(&base, 1, fault.cause()).unwrap();
        again(cycle, Some(&end), Some(fault), &|_| {
            Ok((record, Box::new(())))
        })
    };
    let launched = |text: &str| {
        let mut open: Value = serde_json::from_str(text).unwrap();
        open["launch"] = "a".repeat(32).into();
        Some(format!("{open}\n"))
    };
    let unstated = [None, Some("b")].map(under);
    let stated = altered(&dir.join(record_name("open", 1)), launched, || {
        [None, Some("a"), Some("b")].map(under)
    });
    let (taken, other) = ((0, true), (1, false));
    assert_eq!(
        (unstated, stated),
        ([taken, other], [taken, taken, other]),
        "ends of no launch, of `a` and of `b`, beside an open of none and beside one of `a`"
    );

    // The command holds the owner lock until its record states what the owner left.
    struct Held(Base, Rc<Cell<bool>>);
    impl Drop for Held {
        fn drop(&mut self) {
            let own = recorded::<Handoff>(&self.0.state, HANDOFF, 1, &self.0).unwrap();
            self.1.set(own.unwrap().left.is_some());
        }
    }
    let published = Rc::new(Cell::new(false));
    let read = |_: &Path| -> Result<Stored, String> {
        let record = stored(&cycle.setup.lock, Some(Some(BOOT)))?;
        let held = Held(base.clone(), Rc::clone(&published));
        Ok((record, Box::new(held)))
    };
    let asks = || again(cycle, Some(&end), Some(fault), &read);
    bound(dir);
    assert_eq!(asks(), (1, false), "a mappings record stands");
    std::fs::remove_file(dir.join("mappings")).unwrap();
    // A removal that ended between its rename and its unlink leaves the mark at the second name.
    for mark in [UNSTOPPED, "cell-unstopped.7.aside"] {
        std::fs::write(dir.join(mark), BOOT).unwrap();
        assert_eq!(asks(), (1, false), "{mark}: the driver's stop is unproven");
        std::fs::remove_file(dir.join(mark)).unwrap();
    }
    let form = |owner: u64, lands: bool| ShardRecord {
        owner: Host::new(owner).unwrap(),
        attempts: 1 + u32::from(lands),
        standby: (!lands).then(successor::host),
        ..record
    };
    assert_eq!(form(1 + u64::from(lands), lands), record);
    for other in [form(2 - u64::from(lands), !lands), form(3, false)] {
        let ran = again(cycle, Some(&end), Some(fault), &|_| {
            Ok((other, Box::new(())))
        });
        assert_eq!(ran, (1, false), "{other:?}");
    }
    published.set(false);
    assert_eq!(asks(), (0, true), "the records as they stood");
    assert!(published.get(), "the lock is let go ahead of the record");
    let twice = repeated(cycle, Some(fault), &unread);
    assert_eq!(twice, (1, false), "a handoff that ended is asked no more");
}

/// A service manager whose census fails, that lists the unit given until a stop asks it to end, or whose unit stays behind
/// each stop.
enum Census {
    Unread,
    Lists(Option<String>),
    Stays(String),
}

impl Units for Census {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        let unit = match self {
            Self::Unread => return Err("no census".to_owned()),
            Self::Lists(unit) => unit.as_ref(),
            Self::Stays(unit) => Some(&*unit),
        };
        let live = unit.into_iter().map(|unit| Live {
            unit: unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        });
        Ok(live.collect())
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<Ceased, String> {
        if !matches!(self, Self::Stays(_)) {
            *self = Self::Lists(None);
        }
        Ok(Ceased::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

impl Runner for Census {
    fn run(&mut self, _: &[String]) -> Result<(), Unlaunched> {
        Ok(())
    }

    fn deadline(&self) -> Result<u64, String> {
        Ok(LIMIT_US)
    }

    /// A unit that is listed is the launch's own.
    fn shows(&mut self, _: &str, _: &Path, _: u64, _: Option<&Launch>) -> Result<bool, String> {
        Ok(!matches!(self, Self::Lists(None)))
    }
}

/// The exit of `handoff_stop` over the records of `base`. `freed` is whether its release returned the device.
fn stops(base: &Base, mut census: Census, freed: bool) -> i32 {
    let held = std::fs::File::open(&base.state).unwrap();
    let (step, mut now) = (base.limit_s * 1_000_000 / 16, 0);
    let mut clock = || {
        now += step;
        Some(now)
    };
    let own = || Ok(|_: &str, _: u64| (freed, None));
    let custody = (Some(BOOT), false);
    ruled(|| stop_run(base, &held, &mut census, &mut clock, own, custody))
}

/// The text of a second host's record with no former.
fn unformered(text: &str) -> Option<String> {
    let (ahead, behind) = text.split_once("\"former\":{").unwrap();
    let (_, behind) = behind.split_once('}').unwrap();
    Some(format!("{ahead}\"former\":null{behind}"))
}

/// The exit of the start `ordinal` of `cycle`'s host, which is the second one where `second`. Its launch made that start,
/// returned `exit` behind a clean-up that ended well, and found the store of `found`.
fn starts(cycle: &Cycle, of: (i32, u64, bool), found: &[File]) -> i32 {
    UNWOUND.set(true);
    judges(cycle, of, found)
}

/// [`starts`] behind the word that the launch itself left on its clean-up.
fn judges(cycle: &Cycle, (exit, ordinal, second): (i32, u64, bool), found: &[File]) -> i32 {
    let start = Start {
        made: Ok(Some(ordinal)),
        second,
        found: Ok(found.to_vec()),
        returned: &|| returned(&cycle.setup.lock, Some(BOOT)),
    };
    judged(exit, cycle.base(), &start)
}

/// Where the clock of [`launches`] ends the wait for an open record.
const LIMIT_US: u64 = 1_000_000;

/// The exit of a launch of the start `ordinal` over `units`, whose owner left the records that stand. `freed` is whether
/// the launch's release returned the device.
fn launches(cycle: &Cycle, ordinal: u64, mut units: Census, freed: bool) -> i32 {
    let base = cycle.base();
    let var = |name: &str| {
        let state = base.state.clone().into_os_string();
        (name == "KESTRIKE_CELL_STATE").then_some(state)
    };
    let host = crate::scratch::own_dir(base.state.parent().unwrap(), "host", 0o700);
    let binder = Binder::new(Machine::rooted(&host, "i-0", BOOT), base.state.clone());
    let now = Cell::new(0);
    let clock = || {
        now.set(now.get() + LIMIT_US / 4);
        Some(now.get())
    };
    exit_told(submitted(
        &var,
        &binder,
        (base, ordinal, "/cell", "a digest"),
        &mut units,
        &clock,
        |opened| opened_by(opened, &mut Vec::new()),
        |_| freed,
    ))
}

/// The files of `store` with the digest of the first one turned.
fn another(store: &[File]) -> Vec<File> {
    let mut store = store.to_vec();
    store[0].sha256 = "0".repeat(64);
    store
}

/// The start `ordinal`, which was refused with the code of its wait, and its host's `stop` each exit 0 behind the records
/// that such a start leaves. Each exits 1 beside a record that tells of another end, the start as well over another store
/// than `store` and where its launch could not end the unit or hand the device back, and `stop` as well where it had to end
/// the unit, where its census fails, where the device does not come back and while another command holds its lock.
fn each_record_fails_the_wait(cycle: &Cycle, ordinal: u64, code: &str, store: &[File]) {
    let (base, second) = (cycle.base(), code == "Exit::Stopped");
    let at = |kind: &str| base.state.join(record_name(kind, ordinal));
    let start = || starts(cycle, (1, ordinal, second), store);
    let stop = || stops(base, Census::Lists(None), true);
    let both = || (start(), stop());
    assert_eq!(start(), 1, "a mappings record stands");
    std::fs::remove_file(base.state.join("mappings")).unwrap();
    assert_eq!(both(), (0, 1), "no end record");
    let end = end_record(base, ordinal, Ended::Failed);
    state::publish(&base.state, &record_name("end", ordinal), end.as_bytes()).unwrap();
    assert_eq!(both(), (0, 0));
    let stays = Census::Stays(unit_name(base, ordinal));
    for (units, freed, exit) in [
        (stays, true, 1),
        (Census::Lists(None), false, 1),
        (Census::Lists(None), true, 0),
    ] {
        let launched = launches(cycle, ordinal, units, freed);
        assert_eq!(launched, 1, "a launch of a refused open");
        let of = (launched, ordinal, second);
        assert_eq!(judges(cycle, of, store), exit, "its clean-up");
    }
    let unread = returned(&cycle.setup.lock, None);
    assert!(unread.unwrap_err().contains("boot id"));
    assert_eq!(
        starts(cycle, (1, ordinal, second), &another(store)),
        1,
        "another store"
    );
    mark(&base.state, BOOT).unwrap();
    assert_eq!(both(), (1, 1), "the driver's stop is unproven");
    std::fs::remove_file(base.state.join(UNSTOPPED)).unwrap();

    let turned = |text: &str| Some(text.replace(code, "another"));
    assert_eq!(altered(&at("open"), turned, both), (1, 1));
    for end in [
        end_record(base, ordinal, Ended::Clean),
        pending_end_record(base, ordinal),
    ] {
        assert_eq!(altered(&at("end"), |_| Some(end), stop), 1);
    }
    if second {
        // The copy was taken ahead of a transfer that this host never saw land, and no `resolve` named the first host.
        assert_eq!(altered(&at(RESOLVED), |_| None, both), (1, 1));
        // The start found another store than `resolve` read, or was stopped ahead of its open as the owner.
        let store = |text: &str| Some(text.replacen("\"sha256\":\"", "\"sha256\":\"0", 1));
        assert_eq!(altered(&at(RESOLVED), store, both), (1, 1));
        let owner = |text: &str| {
            let former = "\"former\":{\"instance\":\"i-0\",\"session\":2}";
            Some(text.replace("\"former\":null", former))
        };
        assert_eq!(altered(&at(KIND), owner, both), (1, 1));
        // The same refusal ahead of the product's wait.
        let ahead = |text: &str| Some(text.replace("\"waited\":true", "\"waited\":false"));
        assert_eq!(altered(&at(KIND), ahead, both), (1, 1));
    }

    let unit = Some(unit_name(base, ordinal));
    assert_eq!(stops(base, Census::Lists(unit), true), 1, "stop ended it");
    assert_eq!(stops(base, Census::Unread, true), 1, "no census");
    assert_eq!(stops(base, Census::Lists(None), false), 1, "no device");
    let held = lifecycle(&base.state).unwrap();
    assert_eq!(stop(), 1, "another command's lock");
    drop(held);
    assert_eq!(both(), (0, 0), "the records as they stood");
}

/// The store of `second`, which names that host the standby, admits it with the instance and the volume that the store
/// enrolls and with no other. The start's record states the wait once the owner's view period ran.
fn the_standby_s_admission_holds_the_pair(second: &Cycle) {
    let lock = &second.setup.lock;
    let (mut client, _) = crate::soak::store::reconciler_client(lock).unwrap();
    let record = shard_record(&second.setup);
    let own = Holder {
        volume: record.active,
        host: successor::host(),
        instance: InstanceId::new(STANDBY).unwrap(),
    };
    let mut admits = |holder: Holder, runs: bool| {
        let standing = Standing::default();
        let admitted = standing.admitted(&mut client, &record, (&holder, second.dir()));
        if runs {
            PARKING.with(|hook| hook.borrow_mut().as_mut().unwrap()());
        }
        let line = standing.line(&Stated {
            run: &second.base().run,
            cycle: second.base().cycle,
            ordinal: 9,
            instance: STANDBY,
            pair: successor::pair(),
            open: Opened::Refused.word(),
            code: "Exit::Stopped",
            session: None,
        });
        admitted.map(|()| line.contains("\"waited\":true"))
    };
    assert_eq!(
        (admits(own, true), admits(own, false)),
        (Ok(true), Ok(false))
    );
    let instance = InstanceId::new("i-0ccccccccccccccc0").unwrap();
    assert!(admits(Holder { instance, ..own }, false).is_err());
    let volume = VolumeId::new("vol-0ccccccccccccccc0").unwrap();
    assert!(admits(Holder { volume, ..own }, false).is_err());
}

/// P-PH-3 and P-PH-4, for each of the two faults. The fault meets the transfer's store write and no other: the four acts
/// and the drain's Publish committed ahead of it, the former ends with the fault's own cause, and the shard record holds
/// what that one write left. `resolve` on the second host then names the owner by that record, over the former's own store
/// alone. That host's start serves exactly the boundary's membership, and a row behind that boundary fails the first host's
/// check, whose start was asked again behind a refused bind. The other host's start is refused with the code of its wait and
/// issues no reservation command. It exits 0, as its `stop` does, and either fails where another record tells otherwise.
#[test]
fn behind_each_fault_of_the_transfer_the_host_that_resolve_names_serves_and_the_other_waits() {
    for (word, fault, second_owns) in WORDS {
        let mut doubled = Doubled::new();
        let former = handed_over(&mut doubled, true, Some(fault));
        let (cycle, rows) = (&former.cycle, &former.rows.lines);
        let (exit, out) = &former.ran;
        assert_eq!(*exit, 0, "{fault:?}: {out} {:?}", former.tenured);
        let line: Value = tagged(out, "HANDOFF").expect("the command's line");
        assert_eq!(line["outcome"], word);
        let cause = ended(cycle.dir(), 1, cycle.base()).unwrap().unwrap().0;
        assert_eq!(cause.as_deref(), Some(fault.cause()));
        assert_eq!(former.tenured.stopped, Stopped::Clean);

        let (record, session) = (shard_record(&cycle.setup), rows[0].session);
        let of = (record.owner == successor::host(), record.attempts);
        assert_eq!(of, (second_owns, 1 + u32::from(second_owns)), "{record:?}");
        assert_eq!(record.standby, (!second_owns).then(successor::host));
        assert_eq!(record.checkpoint.unwrap().session, session);
        each_record_refuses_alone(cycle, fault, record);
        let handoff = recorded::<Handoff>(cycle.dir(), HANDOFF, 1, cycle.base());
        let handoff = handoff.unwrap().unwrap();
        let left = handoff.left.clone().unwrap();

        let named = Cell::new(None);
        let ahead = |second: &Cycle| {
            let resolves = |former| resolved(second.base(), &second.setup.lock, former, STANDBY);
            // A copy that is not the store which the former left, and a former whose handoff has no end on record.
            let stale = Handoff {
                left: Some(Left {
                    store: another(&left.store),
                    ..left.clone()
                }),
                ..handoff.clone()
            };
            let unended = Handoff {
                left: None,
                ..handoff.clone()
            };
            assert!(resolves(&stale).is_err() && resolves(&unended).is_err());
            // The files are compared ahead of the client's opening, which sweeps a staging entry like this one.
            let stray = format!("{}.tmp", left.store[0].name);
            let stray = second.dir().join(crate::soak::STORE_DIR).join(stray);
            std::fs::write(&stray, "").unwrap();
            assert!(resolves(&handoff).is_err() && stray.exists());
            std::fs::remove_file(stray).unwrap();
            let elsewhere = resolved(second.base(), &second.setup.lock, &handoff, "i-0");
            assert!(elsewhere.unwrap_err().contains("this host is i-0"));
            let last = second.dir().join(record_name("start", u64::MAX));
            std::fs::write(&last, "").unwrap();
            let past = resolves(&handoff).unwrap_err();
            assert!(past.contains("past u64"), "{past}");
            std::fs::remove_file(last).unwrap();
            assert_eq!(role(second.base(), 1), Ok(None), "no record of these");
            let read = resolves(&handoff).unwrap();
            named.set(Some((read.owner, read.instance)));
        };
        let peer = carried(&former, "peer", |_, _, _| ());
        let commands = |doubled: &Doubled| doubled.registry().borrow().log.len();
        let before = commands(&doubled);
        let of = (cycle, &former.media, true);
        let (second, on_b, checked_b) = succeeded(of, &mut doubled, ahead, |exercise| {
            checked(exercise, Some(&peer))
        });
        let by_b = commands(&doubled) - before;
        let local = crate::failover::fresh::tests::local_record();
        let owner = match second_owns {
            true => (successor::host().get(), STANDBY.to_owned()),
            false => (1, local.binding().instance.clone()),
        };
        assert_eq!(named.take(), Some(owner));

        // The first host's start 2 was refused at its bind, and start 3 is the one asked again.
        let start = start_record(cycle.base(), 2, BOOT, (1_000_000, None, None), true);
        state::publish(cycle.dir(), &record_name("start", 2), start.as_bytes()).unwrap();
        bound(cycle.dir());
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        rig.media = Rc::clone(&former.media);
        let hosting = Hosting {
            threaded: true,
            ..Hosting::OWN
        };
        let _armed = arming(cycle.base(), 3, limits(cycle));
        let (rigs, start) = ((&mut rig, &mut doubled), (3, &Given::default()));
        // Its words name the event arm and no peer: this host is judged by its own ledger.
        let (exercise, dir) = (&cycle.exercise, cycle.dir());
        assert_eq!(exercise.arm, Arm::Event);
        let asks = |_: &AtomicBool| {
            let check = || pair_tests::judged(exercise, &remote);
            let whole = check();
            let at = |name: &str| dir.join(name);
            let row = |line: &Line, act: fn(&mut Line)| {
                let mut line = *line;
                act(&mut line);
                line_of(&line)
            };
            let unended = line_of(&Handoff {
                left: None,
                ..handoff.clone()
            });
            let first = (line_of(&rows[0]), row(&rows[0], |line| line.version += 1));
            let (own, later) = (session + 2, session + 4);
            let later = |text: &str| {
                let [own, later] = [own, later].map(|of| format!("\"session\":{of}"));
                Some(text.replace(&own, &later))
            };
            let of = record_name(HANDOFF, 1);
            let mut refused = vec![
                checked(exercise, Some(&peer)),
                checked(exercise, None),
                altered(&at(&of), |_| None, || checked(exercise, None)),
                altered(&at(&of), |_| None, check),
                altered(&at(&of), |_| Some(unended), check),
                altered(&at(PATTERN), |_| None, check),
                altered(
                    &at(LEDGER),
                    |text| Some(text.replace(&first.0, &first.1)),
                    check,
                ),
            ];
            if !second_owns {
                refused.push(altered(&at(&record_name("open", 3)), later, check));
            }
            let late = row(rows.last().unwrap(), |line| {
                (line.seq, line.op) = (line.seq + 1, Op::Invalidate);
                line.version += 1;
            });
            let grown = altered(&at(LEDGER), |text| Some(text.to_owned() + &late), check);
            (whole, refused, grown)
        };
        let (on_a, (checked_a, refused, grown), _) =
            tenure_as(cycle, rigs, start, untouched(), &hosting, asks);
        let by_a = commands(&doubled) - before - by_b;
        for (at, refused) in refused.into_iter().enumerate() {
            assert_eq!(refused, (2, None), "{fault:?}: {at}");
        }
        if !second_owns {
            let result = grown.1.expect("the check beside a later row")["result"].take();
            assert_eq!(result["reason_code"], "check:late-row", "{result}");
        } else {
            assert_eq!(checked_a, (2, None), "the second host owns");
        }

        let a = (cycle, 3, on_a, checked_a, by_a);
        let b = (&second, 1, on_b, checked_b, by_b);
        let (owns, other) = if second_owns { (b, a) } else { (a, b) };
        let (host, ordinal, tenured, (exit, report), _) = owns;
        let of = (tenured.open, tenured.ended.as_deref());
        assert_eq!(of, (Opened::Warm, None), "{fault:?}: {tenured:?}");
        let base = host.base();
        assert_eq!(role(base, ordinal).unwrap().unwrap().waits, None);
        let start = || starts(host, (0, ordinal, second_owns), &left.store);
        let stop = || stops(base, Census::Lists(None), true);
        let end = end_record(base, ordinal, Ended::Clean);
        state::publish(&base.state, &record_name("end", ordinal), end.as_bytes()).unwrap();
        assert_eq!((start(), stop()), (0, 0));
        let over = starts(host, (0, ordinal, second_owns), &another(&left.store));
        assert_eq!(over, 1, "it served over another store");
        let at = |kind: &str| base.state.join(record_name(kind, ordinal));
        if second_owns {
            // Had `resolve` named the first host, this start would have served against it. A third host is no answer of
            // `resolve`.
            for host in ["1", "3"] {
                let named =
                    |text: &str| Some(text.replace("\"owner\":2", &format!("\"owner\":{host}")));
                let ran = altered(&at(RESOLVED), named, || (start(), stop()));
                assert_eq!(ran, (1, 1), "{host}");
            }
            let third = |text: &str| Some(text.replace("\"owner\":2", "\"owner\":3"));
            assert!(altered(&at(RESOLVED), third, || role(base, ordinal)).is_err());
            // With no record of `resolve` a start that served is held to its own record, which names a former.
            let lone = || altered(&at(RESOLVED), |_| None, start);
            assert_eq!((lone(), altered(&at(KIND), unformered, lone)), (0, 1));
            let store = |text: &str| Some(text.replacen("\"sha256\":\"", "\"sha256\":\"0", 1));
            assert_eq!(altered(&at(KIND), store, start), 1, "it opened another");
        }
        let report = report.expect("the owner's check");
        assert_eq!((exit, &report["result"]["ok"]), (0, &true.into()));
        let held = filled(&former.rows).len();
        assert_eq!(report["membership"]["held"], held, "{report}");
        assert_eq!(report["inside"], rows.len(), "{report}");

        let (host, ordinal, tenured, (_, report), issued) = other;
        let base = host.base();
        let part = role(base, ordinal)
            .unwrap()
            .expect("a start behind a fault");
        let code = part.waits.expect("a start that waits");
        let of = (tenured.open, tenured.code.as_str(), issued);
        assert_eq!(of, (Opened::Refused, code, 0), "{fault:?}: {tenured:?}");
        each_record_fails_the_wait(host, ordinal, code, &left.store);
        // A start whose bind was refused leaves no record of its own, and the next one keeps the host's part, however far
        // its ordinal stands behind.
        assert_eq!(role(base, 1 << 40), Ok(Some(part)));
        // A launch that made no start answers for none, and the last start of another launch is none of its own.
        let first = 1_000_000;
        assert_eq!(made(base, Some(first)), Ok(Some(ordinal)));
        assert_eq!(made(base, Some(first + 1)), Ok(None));
        for exit in [1, 2] {
            let start = Start {
                made: Ok(None),
                second: !second_owns,
                found: Ok(left.store.clone()),
                returned: &|| Ok(()),
            };
            assert_eq!(judged(exit, base, &start), exit);
            assert_eq!(judged(0, base, &start), 1);
        }
        // The record of the handoff tells the fault: the ask is away since the last command that was refused. Until the
        // command saw the end, no record of the first host tells who owns.
        assert!(!cycle.dir().join(record_name(ASK, 1)).exists());
        let own = || role(cycle.base(), 3);
        assert_eq!(own().unwrap().unwrap().waits.is_some(), second_owns);
        let unended = line_of(&Handoff {
            left: None,
            ..handoff.clone()
        });
        let at = cycle.dir().join(record_name(HANDOFF, 1));
        let unknown = altered(&at, |_| Some(unended), own);
        assert!(unknown.unwrap_err().contains("no end on record"));
        if !second_owns {
            let report = report.expect("the other host's check");
            assert_eq!(report["result"]["reason_code"], "check:open", "{report}");
            assert_eq!(report["inside"], Value::Null, "{report}");
            the_standby_s_admission_holds_the_pair(&second);
            // The first host's own start moved its shard record, which is no transfer's any more.
            let store = files(cycle.dir()).unwrap();
            let left = Some(Left { store, ..left });
            let moved = resolved(
                cycle.base(),
                &cycle.setup.lock,
                &Handoff { left, ..handoff },
                STANDBY,
            );
            assert!(moved.unwrap_err().contains("no landed and no refused"));
        }
    }
}
