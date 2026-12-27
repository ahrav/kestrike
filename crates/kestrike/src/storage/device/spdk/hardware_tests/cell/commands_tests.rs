use std::collections::HashMap;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use serde_json::Value;

use super::binding::{Check, OwnerLock, Record, Recorded};
use super::binding_tests::{
    Bound, EBS, RESTORED, SERIAL, THIRD_SERIAL, UNRESTORED, beside_a_kernel_bind, locked,
    on_driver, planted, renew, stated,
};
use super::channel::{Call, Desk, Replied, Reply, SOCKET, Server};
use super::commands::{
    CHECKED, Hand, LIFECYCLE, Put, Seen, Settle, Unit, Untaken, admitted_start, admitted_workload,
    announced, answering, blank, ceased, ceasing, check_as, checked, checked_held, chosen,
    custody_exit, custody_held, end_published, end_published_by, entered, exit_told, fill_as,
    filled, held_beside, held_last, last_open, lifecycle, mark_cleared, open_published, opened_by,
    outside_state, owned, owner_as, patterned, peer, peer_rows, prelaunch, put, readied,
    refused_cleared, released_by, relinquished, remote, returned, ruled, ruled_by, settle_of,
    settle_step, settled_by, start_as, state_held, still_last, stop_run, stopped, taken, unit_env,
    untaken, unwound, within, within_state, yielded,
};
use super::exercise::{
    Ended, Exercise, SNAPSHOTS, end_record, end_status, open_record, pending_end_record,
    record_name, start_record,
};
use super::exercise_tests::base;
use super::inputs::Launch;
use super::ledger::{Book, Header, LEDGER};
use super::ledger_tests::{Faulty, Metered, behind_a_bad_row, thread_reads};
use super::measure::{Device, Standing};
use super::measure_tests::{of_this_thread, on_low_cpus, on_two_low_cpus};
use super::ops::{Op, Ops, Outcome, Request};
use super::owner::{OpenRecord, Opened, Refused};
use super::owner_tests::Scratch;
use super::pattern::Pattern;
use super::record::{Binding, Released};
use super::rules::{Event, Opening};
use super::rules_tests::{KEYS, SEED, STALE, pattern};
use super::state;
use super::units::{
    Live, Stopped, Units, Unlaunched, own_unit, pending_ready_record, ready_digest, ready_record,
};
use super::units_tests::{Listed, Unlisted};
use super::workload::{STEPS, Step};

type Effect = fn(&Path);
type Linked = fn(&Path, &Path);

struct Fake {
    live: Vec<String>,
    stopped: Vec<String>,
    lingering: u32,
}

impl Units for Fake {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        let shown = (self.live.iter())
            .map(|unit| Live {
                unit: unit.clone(),
                state: Some("active".to_owned()),
                named: true,
            })
            .collect();
        match self.lingering.checked_sub(1) {
            Some(left) => self.lingering = left,
            None => (self.live).retain(|unit| !self.stopped.contains(unit)),
        }
        Ok(shown)
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        self.stopped.push(unit.to_owned());
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

/// `launch_data` sets the two variables `start` gives its owner beside the starter's own: the ordinal 1 and the
/// SHA-256 of `workload`, the bytes `start` chose the owner by.
pub(crate) fn launch_data(vars: &mut HashMap<String, String>, workload: &[u8]) {
    vars.insert("KESTRIKE_CELL_ORDINAL".to_owned(), "1".to_owned());
    let chosen = super::tools::sha256_of(workload);
    vars.insert("KESTRIKE_CELL_WORKLOAD_SHA256".to_owned(), chosen);
    let image = super::tools::built().unwrap();
    vars.insert("KESTRIKE_CELL_IMAGE_SHA256".to_owned(), image);
}

fn vars(state: &std::path::Path) -> HashMap<String, String> {
    let pairs = [
        ("RUN", "made-run-1"),
        ("CYCLE", "4"),
        ("DEVICE", "/dev/nvme1n1"),
        ("BYTES", "1073741824"),
        ("STATE", state.to_str().unwrap()),
        ("LIMIT_S", "160"),
        ("WC_MANIFEST", "/etc/kestrike/wc.json"),
        ("WORKLOAD", "/etc/kestrike/workload.json"),
        ("SEED", "7"),
    ];
    let launch = launch_at(state).map(|launch| launch.passed());
    (pairs.iter())
        .map(|(name, value)| (format!("KESTRIKE_CELL_{name}"), (*value).to_owned()))
        .chain(launch.into_iter().flatten())
        .collect()
}

const LAUNCH: &str = "0123456789abcdef0123456789abcdef";

/// The launch a `start` that held the directory at `state` would hand its owner, with the fixed identifier `LAUNCH`, or `None` where no directory stands there.
pub(crate) fn launch_at(state: &std::path::Path) -> Option<Launch> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(state).ok()?;
    Some(Launch {
        id: LAUNCH.to_owned(),
        state: (meta.dev(), meta.ino()),
    })
}

/// `ceased` measures the cleanup window from the call to `ceased`.
#[test]
fn a_failed_starts_cleanup_stops_its_own_unit_inside_a_window_of_its_own() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut units = Fake {
        live: vec!["made-run-1-4-1".to_owned(), "made-run-1-4-2".to_owned()],
        stopped: Vec::new(),
        lingering: 2,
    };
    let mut now = 500_000_000_u64;
    let mut clock = || {
        now += 1_000;
        Some(now)
    };
    assert_eq!(ceased(&mut units, &base, 2, &mut clock), Ok(()));
    assert_eq!(units.stopped, ["made-run-1-4-2"]);
    assert_eq!(units.live, ["made-run-1-4-1"]);
}

/// `ceased` returns an error naming the unit when the unit stays active past its window.
#[test]
fn a_unit_that_outlives_the_cleanup_window_is_reported() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut units = Fake {
        live: vec!["made-run-1-4-3".to_owned()],
        stopped: Vec::new(),
        lingering: u32::MAX,
    };
    let mut now = 0_u64;
    let mut clock = || {
        now += 30_000_000;
        Some(now)
    };
    let ceased = ceased(&mut units, &base, 3, &mut clock);
    assert!(ceased.is_err_and(|why| why.contains("made-run-1-4-3")));
}

fn successor(scratch: &Scratch, peer_run: &str, ledger_run: &str) -> Exercise {
    let own = base(scratch.path());
    let mut peer_base = own.clone();
    peer_base.run = peer_run.to_owned();
    let (open_dir, ledger_dir) = (scratch.path().join("open"), scratch.path().join("ledger"));
    std::fs::create_dir(&open_dir).unwrap();
    std::fs::create_dir(&ledger_dir).unwrap();
    let record = OpenRecord {
        open: Opened::Warm,
        reason_code: "Open".to_owned(),
        reason: None,
        generation: Some(3),
        session: Some((3 << 32) + 2),
        owner_file: true,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    };
    let line = open_record(&peer_base, 1, &record);
    state::publish(&scratch.held_at(&open_dir), "open", line.as_bytes()).unwrap();
    Book::create(&ledger_dir, &Header::new(ledger_run, own.cycle, 7, 12)).unwrap();
    Exercise {
        base: own,
        workload: "/etc/kestrike/workload.json".into(),
        seed: 7,
        keys: 12,
        event: Event::Successor,
        arm: super::rules::Arm::Event,
        peer: Some((open_dir.join("open"), ledger_dir.join(LEDGER))),
        boundary: None,
    }
}

#[test]
fn a_peer_ledger_of_another_run_than_its_open_record_is_refused() {
    let scratch = Scratch::new();
    let matched = successor(&scratch, "peer-run", "peer-run");
    let (opening, ledger) = peer(&matched).unwrap().unwrap();
    assert_eq!(
        (opening.open, ledger.header.run.as_str()),
        (Opened::Warm, "peer-run")
    );
    let scratch = Scratch::new();
    let foreign = successor(&scratch, "peer-run", "other-run");
    assert!(peer(&foreign).is_err_and(|why| why.starts_with("KESTRIKE_CELL_PEER_LEDGER: ")));
    let scratch = Scratch::new();
    let mut missing = successor(&scratch, "peer-run", "peer-run");
    missing.peer.as_mut().unwrap().1 = scratch.path().join("absent");
    assert_eq!(
        peer(&missing).map(drop),
        Err("KESTRIKE_CELL_PEER_LEDGER is unreadable".to_owned())
    );
}

/// `blank` accepts an absent ledger and leaves it absent; an existing ledger must hold only the expected header.
#[test]
fn fill_refuses_a_foreign_or_written_ledger_as_input() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let own = Header::new("made-run-1", 4, 7, 12);
    assert_eq!(blank(scratch.path(), &own), Ok(()));
    assert!(!scratch.path().join(LEDGER).exists());
    drop(Book::create(scratch.path(), &own).unwrap());
    assert_eq!(blank(scratch.path(), &own), Ok(()));
    let foreign = Header::new("other-run", 4, 7, 12);
    assert!(blank(scratch.path(), &foreign).is_err());
    let (_, mut book) = Book::open(scratch.path(), &own).unwrap().unwrap();
    book.append(Op::Fill, 1, 1, (3 << 32) + 2).unwrap();
    drop(book);
    assert!(blank(scratch.path(), &own).is_err_and(|why| why.contains("holds acts")));
}

/// The owner unit preserves the starter's `base`, `workload`, `seed` and `keys` and reads `(event, peer)` as
/// `(Event::Plain, None)` even when the starter specifies `successor` and both peer paths.
#[test]
fn the_owner_unit_reads_the_starters_cycle_with_a_plain_event() {
    let scratch = state_scratch();
    let mut starter = vars(scratch.path());
    for (name, value) in [
        ("KEYS", "12"),
        ("EVENT", "successor"),
        ("PEER_OPEN", "/var/lib/peer/cell-open.1"),
        ("PEER_LEDGER", "/var/lib/peer/cell-ledger"),
    ] {
        starter.insert(format!("KESTRIKE_CELL_{name}"), value.to_owned());
    }
    starter.insert("KESTRIKE_CELL_WORKLOAD_SHA256".to_owned(), changed_digest());
    let started = Exercise::read(&|name| starter.get(name).map(std::ffi::OsString::from)).unwrap();
    let chosen = loaded_digest();
    let passed = unit_env(
        &|name| starter.get(name).map(std::ffi::OsString::from),
        5,
        &chosen,
    );
    let names = passed.iter().map(|(name, _)| name.as_str());
    let named = |name: &str| names.clone().filter(|passed| *passed == name).count();
    assert_eq!(
        (
            named("KESTRIKE_CELL_ORDINAL"),
            named("KESTRIKE_CELL_WORKLOAD_SHA256")
        ),
        (1, 1),
        "{passed:?}"
    );
    let env: HashMap<String, String> = passed.into_iter().collect();
    let owned = Exercise::read(&|name| env.get(name).map(std::ffi::OsString::from)).unwrap();
    assert_eq!(
        (&owned.base, &owned.workload, owned.seed, owned.keys),
        (&started.base, &started.workload, started.seed, started.keys)
    );
    assert_eq!((owned.event, &owned.peer), (Event::Plain, &None));
    assert_eq!(
        env.get("KESTRIKE_CELL_ORDINAL").map(String::as_str),
        Some("5")
    );
    assert_eq!(
        env.get("KESTRIKE_CELL_WORKLOAD_SHA256"),
        Some(&chosen),
        "the digest start chose the owner by travels beside the ordinal, and a digest in the starter's own \
         environment does not"
    );
}

#[test]
fn an_event_variable_that_is_no_utf_8_text_is_refused_by_its_name_and_an_absent_one_is_plain() {
    use std::os::unix::ffi::OsStringExt;
    let scratch = state_scratch();
    let vars = vars(scratch.path());
    let given = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let plain = Exercise::read(&given).unwrap();
    assert_eq!((plain.event, plain.peer), (Event::Plain, None));
    let undecodable = |name: &str| match name {
        "KESTRIKE_CELL_EVENT" => Some(std::ffi::OsString::from_vec(vec![0xff, 0xfe])),
        name => given(name),
    };
    let refused = Exercise::read(&undecodable).unwrap_err();
    assert_eq!(
        refused,
        "KESTRIKE_CELL_EVENT: \u{fffd}\u{fffd}: a value in UTF-8"
    );
    let host = super::binding::Host::system();
    let unreached = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("a command with a refused input connects to no owner")
    };
    assert_eq!(fill_as(&undecodable, (euid(), (0, &host)), unreached), 2);
}

#[test]
fn start_opens_the_state_directory_it_holds_to_the_rule_and_locks_inside_that_one() {
    let scratch = Scratch::new();
    let (state, moved) = (scratch.path().join("state"), scratch.path().join("moved"));
    let refused = state_held(&state, euid()).unwrap_err();
    assert!(
        refused.starts_with("KESTRIKE_CELL_STATE: NotFound"),
        "{refused}"
    );
    assert!(!state.exists(), "start makes no state directory");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, Permissions::from_mode(0o750)).unwrap();
    let refused = state_held(&state, euid()).unwrap_err();
    assert!(refused.contains("mode 0700"), "{refused}");
    std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    let refused = state_held(&state, euid() + 1).unwrap_err();
    assert!(refused.contains("the command's user owns"), "{refused}");
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&state, &link).unwrap();
    let refused = state_held(&link, euid()).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_STATE: "), "{refused}");
    let held = state_held(&state, euid()).unwrap();
    std::fs::rename(&state, &moved).unwrap();
    std::fs::create_dir(&state).unwrap();
    let lock = lifecycle(&within(&held)).unwrap();
    assert!(
        moved.join(LIFECYCLE).is_file(),
        "the lock stands in the held directory"
    );
    assert_eq!(
        std::fs::read_dir(&state).unwrap().count(),
        0,
        "the replacement is untouched"
    );
    let second = lifecycle(&moved).map(drop).map_err(|error| error.kind());
    assert_eq!(second, Err(std::io::ErrorKind::WouldBlock));
    drop(lock);
}

#[test]
fn an_owner_whose_start_is_no_longer_the_last_is_refused_under_its_lock() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let last = (
        super::exercise::last_start(dir).unwrap(),
        super::exercise::last_start_of_all(dir).unwrap(),
    );
    assert_eq!(last, (0, 0), "an empty directory");
    started(&scratch.anchored(), 1);
    let lock = OwnerLock::acquire(dir).unwrap();
    assert!(still_last(dir, 1, &lock).is_ok());
    std::fs::create_dir(dir.join("cell-start.3")).unwrap();
    let unread = super::exercise::last_start_of_all(dir).map_err(|error| error.kind());
    let invalid = Err(std::io::ErrorKind::InvalidData);
    assert_eq!(unread, invalid, "an entry's error beside a start record");
    assert_eq!(still_last(dir, 1, &lock).unwrap_err().code, "history");
    std::fs::remove_dir(dir.join("cell-start.3")).unwrap();
    started(&scratch.anchored(), 2);
    let refused = still_last(dir, 1, &lock).unwrap_err();
    assert_eq!(refused.code, "superseded");
    assert!(still_last(dir, 2, &lock).is_ok());
}

#[test]
fn an_owner_hands_back_only_while_its_start_is_the_last() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    started(&scratch.anchored(), 1);
    let acts = std::cell::Cell::new((0, 0));
    let held = || {
        assert!(OwnerLock::acquire(dir).is_err(), "the lock is held");
        acts.set((acts.get().0 + 1, acts.get().1));
    };
    let base = base(dir);
    let release = |lock: OwnerLock| {
        let (exit, refused) = admitted_start(&base, euid(), |_| Ok(bindable(&base)))
            .map(drop)
            .unwrap_err();
        assert_eq!(exit, 2, "a start beside the hand-back's release");
        assert!(refused.contains("the owner lock"), "{refused}");
        assert!(!dir.join(record_name("start", 2)).exists());
        drop(lock);
        acts.set((acts.get().0, acts.get().1 + 1));
    };
    let lock = OwnerLock::acquire(dir).unwrap();
    assert!(returned(dir, 1, lock, held, release));
    assert_eq!(acts.get(), (1, 1), "the last start");
    assert!(
        OwnerLock::acquire(dir).is_ok(),
        "the release freed the lock"
    );
    started(&scratch.anchored(), 2);
    let lock = OwnerLock::acquire(dir).unwrap();
    assert!(!returned(dir, 1, lock, held, release));
    assert_eq!(acts.get(), (1, 1), "a superseded start");
    assert!(OwnerLock::acquire(dir).is_ok(), "the lock is free");

    let source = include_str!("commands.rs");
    let tenure = &source[source.find("\nfn tenure(").unwrap()..];
    let tenure = &tenure[..tenure.find("\n}\n").unwrap()];
    let (ahead, behind) = tenure.split_at(tenure.find("    drop(lock);\n").unwrap());
    assert_eq!(ahead.matches("hand.back(lock, ").count(), 1, "{ahead}");
    assert!(ahead.contains("hand.back(lock, None, false)"), "{ahead}");
    let admitted = behind.matches("hand.back(lock, Some(&binding), ").count();
    assert_eq!(admitted, 2, "{behind}");
    assert_eq!(behind.matches("hand.back(lock, ").count(), 2, "{behind}");
    assert!(
        behind.contains("hand.attached(binder.bound(dir, &binding, &boot, shape.cpus), &binding)")
    );
    assert!(behind.contains("hand.parted(boot, &binding, stopped, (lock, until))"));
    assert_eq!(tenure.matches("release").count(), 0, "{tenure}");
}

/// If a later start supersedes the owner or `last_start` returns an error, `yielded` preserves the custody mark and
/// the took record behind a proven stop, so `custody_exit` returns 1 while the mark stands.
#[test]
fn a_superseded_owner_keeps_its_custody_mark_and_took_record_behind_a_proven_stop() {
    let _quiet = super::binding::spawn_quiet();
    use super::measure::Stopped::{Clean, Unfinished};
    let unfinished = || Unfinished("the arena stayed held".to_owned());
    let cases = [
        (true, Clean, false),
        (false, Clean, false),
        (true, unfinished(), false),
        (true, Clean, true),
    ];
    for (early, stopped, unread) in cases {
        let scratch = Scratch::new();
        let dir = scratch.path();
        started(&scratch.anchored(), 1);
        taken(dir, 1, BOOT, early).unwrap();
        match unread {
            true => std::fs::write(dir.join("cell-start.x"), b"").unwrap(),
            false => started(&scratch.anchored(), 2),
        }
        let lock = OwnerLock::acquire(dir).unwrap();
        let mut released = false;
        let release = |_: OwnerLock| {
            released = true;
            Ok(())
        };
        let custody = (1, Some(BOOT.to_owned()), early);
        assert!(!yielded(dir, custody, stopped, lock, release, unheld));
        assert!(!released, "early {early}");
        assert_eq!(custody_held(dir, BOOT), early, "the mark as it stood");
        assert_eq!(custody_exit(0, dir, Some(BOOT), early), i32::from(early));
        let took = state::read(dir, &record_name("took", 1)).unwrap();
        assert_eq!(took, Some(super::commands::took_record(1, BOOT)));
        assert!(OwnerLock::acquire(dir).is_ok(), "the lock is free");
    }
}

fn unheld(_: &Path) {
    panic!("a proven stop or a written mark holds no process");
}

fn admitted_on(bound: &Bound) -> (super::inputs::Base, Recorded) {
    started(&bound.held(), 1);
    let lock = locked(&bound.state);
    let admitted = super::binding::admitted_volume(&lock, bound.mappings.pair(), SERIAL, None);
    let mut base = base(&bound.state);
    base.limit_s = 2;
    (base, admitted.unwrap())
}

fn parting_on(bound: &Bound) -> (super::inputs::Base, Recorded) {
    let (mut base, admitted) = admitted_on(bound);
    base.limit_s = 8;
    (base, admitted)
}

fn stepped(now: &std::cell::Cell<u64>) -> Option<u64> {
    now.set(now.get() + 1_000_000);
    Some(now.get())
}

const PARTING_END: Option<u64> = Some(3_600_000_000);

/// `whole_node` stands in for a read of a released record's block node that answers `WHOLE_READ` at once.
fn whole_node(
    _: &dyn super::measure::Reads,
    _: &str,
    _: &Recorded,
    _: &dyn Fn() -> bool,
) -> super::measure::NodeResolved {
    Ok(Some(Box::new(|_| {
        Some(super::measure::WHOLE_READ.to_owned())
    })))
}

pub(crate) const REPLACED_AT: &str = "0000:00:1d.0";

/// `replaced` changes the mapping for `SERIAL` to [`REPLACED_AT`], binds the replacement to `nvme`, and gives the
/// admitted address another volume's serial. It returns the replacement record's bytes and the path of the driver
/// override at [`REPLACED_AT`].
pub(crate) fn replaced(bound: &Bound) -> (Vec<u8>, std::path::PathBuf) {
    let host = bound.binder().host().clone();
    planted(&host, "nvme3", REPLACED_AT, SERIAL, EBS);
    let moved = on_driver(&host, REPLACED_AT, "nvme");
    stated(&host, "nvme1", THIRD_SERIAL);
    bound
        .mappings
        .swapped(SERIAL, REPLACED_AT)
        .write(&bound.held());
    (bound.record().unwrap(), moved)
}

#[test]
fn a_mapping_changed_behind_the_admission_is_released_by_no_hand_back_of_the_admitted_record() {
    use super::device::unmarked;
    use super::measure::{Stopped::Clean, marked};
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum By {
        Serial,
        Record,
        Attach,
        Start,
        Teardown,
    }
    let _quiet = super::binding::spawn_quiet();
    for by in [By::Serial, By::Record, By::Attach, By::Start, By::Teardown] {
        let bound = Bound::on("nvme");
        let (base, binding) = admitted_on(&bound);
        let (binder, state) = (bound.binder(), bound.state.as_path());
        let (_, boot) = bound.mappings.pair();
        let now = std::cell::Cell::new(0);
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: SERIAL,
            binder: &binder,
            early: false,
            clock: &|| stepped(&now),
            read: &whole_node,
            wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
            stop_asked: &|| false,
            pause: &|delay, _| std::thread::sleep(delay),
        };
        let host = binder.host();
        let moved = std::cell::RefCell::new(None);
        let change = || {
            let (changed, at) = replaced(&bound);
            moved.replace(Some(at));
            changed
        };
        let unstarted = |_: &Recorded| -> Result<(), Refused> { panic!("the environment started") };
        let (changed, code) = match by {
            By::Serial | By::Record => {
                let changed = change();
                hand.back(locked(state), (by == By::Record).then_some(&binding), false);
                (changed, None)
            }
            By::Attach => {
                let changed = change();
                let refused = unmarked(host, (state, boot), &binding, marked, unstarted);
                assert!(hand.attached(refused, &binding).is_none());
                (changed, Some("mappings-volume"))
            }
            By::Start => {
                let changed = std::cell::RefCell::new(None);
                let failed = unmarked(host, (state, boot), &binding, marked, |_| {
                    changed.replace(Some(change()));
                    Err::<(), _>(Refused::new("environment"))
                });
                assert!(hand.attached(failed, &binding).is_none());
                (changed.take().unwrap(), Some("environment"))
            }
            By::Teardown => {
                let changed = change();
                taken(state, 1, boot, false).unwrap();
                let lock = locked(state);
                assert!(!hand.parted(boot.to_owned(), &binding, Clean, (lock, PARTING_END)));
                (changed, None)
            }
        };
        let unrestored = (UNRESTORED.to_owned(), UNRESTORED.to_owned());
        assert_eq!(bound.overrides(), unrestored, "{by:?}");
        let moved = std::fs::read_to_string(moved.take().unwrap()).unwrap();
        if by == By::Serial {
            assert_eq!(bound.record(), None, "released by the serial alone");
            assert_eq!(moved, RESTORED, "released by the serial alone");
            continue;
        }
        assert_eq!(bound.record(), Some(changed), "{by:?}");
        assert_eq!(moved, UNRESTORED, "{by:?}");
        drop(locked(state));
        let published = super::exercise::opening(state, 1, &base).unwrap();
        let published = published.map(|(opening, _)| (opening.open, opening.reason_code));
        let refused = code.map(|code| (Opened::Refused, code.to_owned()));
        assert_eq!(published, refused, "{by:?}");
    }

    let bound = Bound::on("nvme");
    let (base, binding) = parting_on(&bound);
    let (binder, state) = (bound.binder(), bound.state.as_path());
    let (_, boot) = bound.mappings.pair();
    let now = std::cell::Cell::new(0);
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: SERIAL,
        binder: &binder,
        early: false,
        clock: &|| stepped(&now),
        read: &whole_node,
        wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
        stop_asked: &|| false,
        pause: &|delay, _| std::thread::sleep(delay),
    };
    taken(state, 1, boot, false).unwrap();
    assert!(hand.parted(
        boot.to_owned(),
        &binding,
        Clean,
        (locked(state), PARTING_END)
    ));
    assert_eq!(bound.record(), None, "the admitted record as it stood");
    let restored = (RESTORED.to_owned(), UNRESTORED.to_owned());
    assert_eq!(bound.overrides(), restored);
}

/// A fresh bind that returns `Err(Unbound { unrestored: true, .. })` or `Ok(None)` leaves the command with
/// `Standing::Unrestored`. A record of the same serial that another command writes behind that bind keeps its bytes
/// and its driver override through the unwind, and `unwound` returns `Err(UNHELD_BIND.to_owned())`.
#[test]
fn a_fresh_bind_that_returned_no_record_is_unwound_by_no_release_of_a_replacement_of_its_serial() {
    use super::binding::{Unbound, mappings_path};
    use super::measure::{UNHELD_BIND, bind, clock_us, device, unwound};
    type Bind = dyn Fn() -> Result<Option<Recorded>, Unbound>;
    let _quiet = super::binding::spawn_quiet();
    let refused = || {
        Err(Unbound {
            why: "the rollback did not finish".to_owned(),
            unrestored: true,
            manifest: false,
        })
    };
    let unrecorded = || Ok(None);
    let binds: [(&str, &Bind); 2] = [
        ("bind: the rollback did not finish", &refused),
        ("bind: no volume recorded", &unrecorded),
    ];
    for (why, returned) in binds {
        let bound = Bound::on("nvme");
        std::fs::remove_file(mappings_path(&bound.state)).unwrap();
        let base = base(&bound.state);
        let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let seams = Seams {
            bind: Some(returned),
            ..Seams::default()
        };
        let binder = Told(bound.binder(), Ok(None), steps.clone(), seams);
        let lock = locked(&bound.state);
        let device = device(&base, &binder, &lock).unwrap();
        assert_eq!(device.step, Binding::Bind, "{why}");
        let manifest = bound.mappings.manifest();
        let mut now = counting();
        let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
        let refusal = bind(&device, &manifest, &binder, lock, limit, &base).unwrap_err();
        assert_eq!(refusal, (why.to_owned(), Standing::Unrestored));
        let replacement = replaced(&bound);
        steps.borrow_mut().clear();
        let limit_us = clock_us().unwrap() + 2_000_000;
        let released = unwound(&device, refusal.1, &binder, limit_us);
        let released_by: Vec<&str> = (steps.borrow().iter().copied())
            .filter(|step| step.starts_with("release"))
            .collect();
        assert_eq!(released_by, Vec::<&str>::new(), "{why}");
        replacement_stands(&bound, replacement);
        assert_eq!(released, Err(UNHELD_BIND.to_owned()), "{why}");
        let unjudged = || -> Result<Vec<String>, super::record::Unjudged> { panic!("a judge ran") };
        let inputs = super::measure_tests::inputs(&bound.state);
        let provenance = super::measure_tests::provenance();
        let run = (&inputs, "ebs");
        let end = super::record::ended(run, Err(why.to_owned()), released, unjudged, provenance);
        assert_eq!(end.exit, 1, "{why}");
        assert_eq!(end.record["release"], UNHELD_BIND, "{why}");
        assert!(end.record["kernel_read"].is_null(), "{why}");
    }

    let held = [
        (SERIAL, Binding::Bind),
        (THIRD_SERIAL, Binding::Bind),
        (SERIAL, Binding::Reuse),
    ];
    for (probed, step) in held {
        let bound = Bound::on("nvme");
        let (record, _) = super::binding::held(&locked(&bound.state), bound.mappings.pair())
            .unwrap()
            .unwrap();
        assert_eq!(record.serial(), SERIAL);
        let (reused, standing) = match step {
            Binding::Reuse => (Some(record), Standing::Unrestored),
            _ => (None, Standing::Misbound(Box::new(record))),
        };
        let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let binder = Told(bound.binder(), Ok(None), steps.clone(), Seams::default());
        let device = Device {
            serial: probed.to_owned(),
            namespace: "nvme1n1".to_owned(),
            size: 0,
            step,
            bound: reused,
            resolved: None,
            boot: BOOT.to_owned(),
        };
        let limit_us = clock_us().unwrap() + 200_000;
        let released = unwound(&device, standing, &binder, limit_us);
        assert_ne!(released, Err(UNHELD_BIND.to_owned()), "{probed} {step:?}");
        let whole = ["release whole"];
        assert_eq!(released_steps(&steps), whole, "{probed} {step:?}");
        assert_eq!(bound.record(), None, "{probed} {step:?}");
        assert_eq!(bound.overrides().0, RESTORED, "{probed} {step:?}");
    }

    for step in [Binding::RemoveThenBind, Binding::Refuse, Binding::Bind] {
        let bound = Bound::on("nvme");
        let (stale, _) = super::binding::held(&locked(&bound.state), bound.mappings.pair())
            .unwrap()
            .unwrap();
        let (record, overrides) = (bound.record(), bound.overrides());
        assert!(record.is_some(), "{step:?}");
        let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let binder = Told(bound.binder(), Ok(None), steps.clone(), Seams::default());
        let device = Device {
            serial: SERIAL.to_owned(),
            namespace: "nvme1n1".to_owned(),
            size: 0,
            step,
            bound: Some(stale),
            resolved: None,
            boot: BOOT.to_owned(),
        };
        let limit_us = clock_us().unwrap() + 200_000;
        let released = unwound(&device, Standing::Unrestored, &binder, limit_us);
        let why = "a stale record under a step other than reuse is no record of this bind";
        assert_eq!(released, Err(UNHELD_BIND.to_owned()), "{why}: {step:?}");
        assert_eq!(
            released_steps(&steps),
            Vec::<&str>::new(),
            "{why}: {step:?}"
        );
        assert_eq!(bound.record(), record, "{why}: {step:?}");
        assert_eq!(bound.overrides(), overrides, "{why}: {step:?}");
    }
}

#[test]
fn a_parting_clears_the_took_record_of_the_locked_directory_behind_a_re_pointed_state_path() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let (base, binding) = admitted_on(&bound);
    let (binder, state) = (bound.binder(), bound.state.as_path());
    let (_, boot) = bound.mappings.pair();
    let now = std::cell::Cell::new(0);
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: SERIAL,
        binder: &binder,
        early: false,
        clock: &|| stepped(&now),
        read: &super::measure::kernel_node,
        wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
        stop_asked: &|| false,
        pause: &|delay, _| std::thread::sleep(delay),
    };
    taken(state, 1, boot, false).unwrap();
    let took = record_name("took", 1);
    let lock = locked(state);
    let aside = state.with_extension("aside");
    std::fs::rename(state, &aside).unwrap();
    super::owner_tests::private(state);
    std::fs::write(state.join(&took), b"the stand-in's took record").unwrap();
    let clean = super::measure::Stopped::Clean;
    let _parted = hand.parted(boot.to_owned(), &binding, clean, (lock, None));
    let stand_in = std::fs::read(state.join(&took)).ok();
    let locked_took = aside.join(&took).exists();
    bound.renew(state, false);
    std::fs::rename(&aside, state).unwrap();
    assert_eq!(
        (stand_in.as_deref(), locked_took),
        (Some(&b"the stand-in's took record"[..]), false),
        "(the stand-in's took record, a took record in the locked directory)"
    );
}

#[test]
fn a_hand_back_opens_the_window_of_its_node_wait_after_the_release() {
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let (base, binding) = admitted_on(&bound);
    let binder = bound.binder();
    let (now, stood) = (std::cell::Cell::new(0), std::cell::RefCell::new(Vec::new()));
    let clock = || {
        stood.borrow_mut().push(bound.record().is_some());
        stepped(&now)
    };
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: SERIAL,
        binder: &binder,
        early: false,
        clock: &clock,
        read: &super::measure::kernel_node,
        wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
        stop_asked: &|| false,
        pause: &|delay, _| std::thread::sleep(delay),
    };
    hand.back(locked(&bound.state), Some(&binding), false);
    assert_eq!(bound.record(), None, "the release removed the record");
    let restored = (RESTORED.to_owned(), UNRESTORED.to_owned());
    assert_eq!(bound.overrides(), restored);
    let stood = stood.take();
    assert_eq!(
        stood, [false; 4],
        "the window and its wait read the clock after the record's removal"
    );
}

#[test]
fn a_hand_back_whose_window_s_opening_reading_fails_reads_no_node() {
    let _quiet = super::binding::spawn_quiet();
    for opening in [None, Some(u64::MAX)] {
        let bound = Bound::on("nvme");
        let (base, binding) = admitted_on(&bound);
        let binder = Told(
            bound.binder(),
            Ok(None),
            Default::default(),
            Seams::default(),
        );
        let readings = std::cell::Cell::new(0_u64);
        let clock = || {
            readings.set(readings.get() + 1);
            match readings.get() {
                1 => opening,
                2 => Some(1),
                more => {
                    panic!("reading {more}: the wait went on behind a window that never opened")
                }
            }
        };
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: SERIAL,
            binder: &binder,
            early: false,
            clock: &clock,
            read: &super::measure::kernel_node,
            wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
            stop_asked: &|| false,
            pause: &|delay, _| std::thread::sleep(delay),
        };
        let mut reported = None;
        hand.back_with(locked(&bound.state), Some(&binding), false, |why| {
            reported = Some(why)
        });
        assert_eq!(
            reported.as_deref(),
            Some("the volume's block node did not return by the end of the hand-back's limit")
        );
        assert_eq!(bound.record(), None, "the release removed the record");
        assert_eq!(readings.get(), 2, "the window's reading and the wait's one");
        assert_eq!(
            *binder.2.borrow(),
            ["release_under whole"],
            "no read of the node"
        );
    }
}

#[test]
fn a_hand_back_reads_the_node_through_one_resolution_of_the_released_record() {
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let (base, binding) = admitted_on(&bound);
    let binder = Told(
        bound.binder(),
        Ok(None),
        Default::default(),
        Seams::default(),
    );
    let now = std::cell::Cell::new(0);
    let entered = std::cell::Cell::new(false);
    let wait = |read, deadline: super::measure::ReadDeadline<'_>| {
        entered.set(true);
        assert_eq!(deadline.end, base.limit_s * 1_000_000 + 1);
        let answer = super::measure::read_inline(read, deadline);
        now.set(deadline.end);
        answer
    };
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: SERIAL,
        binder: &binder,
        early: false,
        clock: &|| {
            now.set(now.get() + 1);
            Some(now.get())
        },
        read: &super::measure::kernel_node,
        wait: &wait,
        stop_asked: &|| false,
        pause: &|_, _| panic!("the wait has already spent its window"),
    };
    hand.back(locked(&bound.state), Some(&binding), false);
    assert!(entered.get(), "the hand-back enters the bounded node wait");
    assert_eq!(bound.record(), None, "the release removed the record");
    assert_eq!(
        *binder.2.borrow(),
        ["release_under whole", "resolved"],
        "one read of the node resolves the serial once"
    );
    let source = include_str!("commands.rs");
    let back = &source[source.find("    pub(super) fn back_with(").unwrap()..];
    let back = &back[..back.find("\n    }\n").unwrap()];
    assert_eq!(
        back.matches("self.read_returned(&admitted, end,").count(),
        1,
        "{back}"
    );
    assert!(!back.contains("unrecorded_read"), "{back}");
    let tenure = &source[source.find("\nfn tenure(").unwrap()..];
    let tenure = &tenure[..tenure.find("\n}\n").unwrap()];
    assert_eq!(tenure.matches("        read: &kernel_node,\n").count(), 1);
}

#[test]
fn a_hand_back_reports_the_label_of_a_short_or_failed_block_read() {
    for label in ["Short 512", "Uncategorized errno 5"] {
        let _quiet = super::binding::spawn_quiet();
        let bound = Bound::on("nvme");
        let (base, binding) = admitted_on(&bound);
        let binder = bound.binder();
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: SERIAL,
            binder: &binder,
            early: false,
            clock: &|| Some(1),
            read: &|_, _, _, _| Ok(Some(Box::new(move |_| Some(label.to_owned())))),
            wait: &super::measure::read_inline,
            stop_asked: &|| false,
            pause: &|_, _| panic!("one read answers"),
        };
        let mut error = None;
        hand.back_with(locked(&bound.state), Some(&binding), false, |why| {
            error = Some(why)
        });
        assert_eq!(
            error,
            Some(format!("the block node's read answered {label}"))
        );
        assert_eq!(bound.record(), None);
    }
}

#[test]
fn an_unread_clock_during_a_parting_poll_does_not_admit_a_second_resolution() {
    use std::cell::Cell;
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let (base, binding) = parting_on(&bound);
    let state = bound.state.as_path();
    let (_, boot) = bound.mappings.pair();
    let binder = bound.binder();
    let unread = Cell::new(false);
    let attempts = Cell::new(0);
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: SERIAL,
        binder: &binder,
        early: false,
        clock: &|| (!unread.replace(false)).then_some(1),
        read: &|_, _, _, _| {
            assert_eq!(
                attempts.replace(attempts.get() + 1),
                0,
                "a failed clock ends the parting"
            );
            unread.set(true);
            Ok(None)
        },
        wait: &super::measure::read_inline,
        stop_asked: &|| false,
        pause: &|_, _| panic!("an unread clock admits no wait"),
    };
    let exit = owned(&base, 1, |lock| {
        taken(state, 1, boot, false).unwrap();
        hand.parted(
            boot.to_owned(),
            &binding,
            super::measure::Stopped::Clean,
            (lock, Some(100)),
        )
    });
    assert_eq!(attempts.get(), 1);
    assert_eq!(exit, 1);
    assert_eq!(end_status(state, 1, &base), Ok(Some(1)));
}

#[test]
fn a_parting_of_kind_ebs_ends_clean_only_behind_a_read_of_the_released_record_s_block_node() {
    use super::measure::{NodeRead, Reads, Stopped::Clean, WHOLE_READ, kernel_node};
    const END: u64 = 10_000_000;
    const BEHIND_THE_READ: i32 = 3;
    const UNRETURNED: &str = "the volume's block node did not return by the parting's end";
    const PASSED: &str = "the block node is unread: the parting's end has passed or is unread";
    const UNTIMED: &str = "the clock is unread behind the block node's read";
    const SHORT: &str = "the block node's read answered Short 512";
    const LATE: &str = "the block node's read returned at or past the parting's end";
    let _quiet = super::binding::spawn_quiet();
    let rows = [
        (
            "an answer",
            Some(END),
            Some(WHOLE_READ),
            None,
            None,
            Some((1, 3)),
            None,
        ),
        (
            "no node",
            Some(END),
            None,
            None,
            Some(UNRETURNED),
            Some((4, 10)),
            None,
        ),
        (
            "a short read",
            Some(END),
            Some("Short 512"),
            None,
            Some(SHORT),
            Some((1, 3)),
            None,
        ),
        (
            "an unread end",
            None,
            Some(WHOLE_READ),
            None,
            Some(PASSED),
            Some((0, 1)),
            None,
        ),
        (
            "a zero end",
            Some(0),
            Some(WHOLE_READ),
            None,
            Some(PASSED),
            Some((0, 1)),
            None,
        ),
        (
            "an end the release passes",
            Some(1_000_000),
            Some(WHOLE_READ),
            None,
            Some(PASSED),
            Some((0, 1)),
            None,
        ),
        (
            "no reading behind the release",
            Some(END),
            Some(WHOLE_READ),
            Some(1),
            Some(PASSED),
            Some((0, 1)),
            None,
        ),
        (
            "no reading behind the read",
            Some(END),
            Some(WHOLE_READ),
            Some(BEHIND_THE_READ),
            Some(UNTIMED),
            Some((1, 3)),
            None,
        ),
        (
            "the owner's read",
            Some(END),
            None,
            None,
            Some(UNRETURNED),
            None,
            None,
        ),
        (
            "a release that moves the clock past the parting's end",
            Some(END),
            Some(WHOLE_READ),
            None,
            Some(PASSED),
            Some((0, 1)),
            Some(("release", 20_000_000)),
        ),
        (
            "a whole read at the parting's end",
            Some(END),
            Some(WHOLE_READ),
            None,
            Some(LATE),
            Some((1, 3)),
            Some(("read", END - 1_000_000)),
        ),
    ];
    for (row, until, answer, unread_at, said, figures, moves) in rows {
        for through_parted in [true, false] {
            let bound = Bound::on("nvme");
            let (base, binding) = parting_on(&bound);
            let state = bound.state.as_path();
            let (_, boot) = bound.mappings.pair();
            let (now, readings) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
            let behind_release = || {
                if let Some(("release", at)) = moves {
                    now.set(at);
                }
            };
            let seams = Seams {
                released: Some(&behind_release),
                ..Seams::default()
            };
            let binder = Told(bound.binder(), Ok(None), Default::default(), seams);
            assert!(!super::commands::Owner::waits_behind_its_bind(&binder));
            let clock = || {
                readings.set(readings.get() + 1);
                if let (Some(("read", at)), BEHIND_THE_READ) = (moves, readings.get()) {
                    now.set(at);
                }
                match Some(readings.get()) == unread_at {
                    true => None,
                    false => stepped(&now),
                }
            };
            let planted = |_: &dyn Reads, serial: &str, whole: &Recorded, _: &dyn Fn() -> bool| {
                binder.2.borrow_mut().push("read");
                let read = (serial, whole);
                assert_eq!(
                    read,
                    (SERIAL, &binding),
                    "{row}: the read's serial and record"
                );
                let node: NodeRead = Box::new(move |_| answer.map(str::to_owned));
                Ok(answer.is_some().then_some(node))
            };
            let hand = Hand {
                base: &base,
                ordinal: 1,
                serial: SERIAL,
                binder: &binder,
                early: false,
                clock: &clock,
                read: match row {
                    "the owner's read" => &kernel_node,
                    _ => &planted,
                },
                wait: &super::measure::read_inline,
                stop_asked: &|| false,
                pause: &|_, _| {},
            };
            taken(state, 1, boot, false).unwrap();
            let lock = locked(state);
            match through_parted {
                true => {
                    let parted = hand.parted(boot.to_owned(), &binding, Clean, (lock, until));
                    assert_eq!(
                        parted,
                        said.is_none(),
                        "{row}: a clean parting behind a whole answer alone"
                    );
                }
                false => {
                    let released = hand.released(lock, &binding, until);
                    assert_eq!(
                        released.err().as_deref(),
                        said,
                        "{row}: the parting's words"
                    );
                }
            }
            assert_eq!(
                bound.record(),
                None,
                "{row}: the release removed the record"
            );
            let steps = binder.2.take();
            let (release, behind) = steps.split_first().expect("the parting's steps");
            assert_eq!(*release, "release_under whole", "{row}: {steps:?}");
            let Some((reads, counted)) = figures else {
                assert!(!behind.is_empty(), "{row}: {steps:?}");
                let resolved = behind.iter().all(|step| *step == "resolved");
                assert!(resolved, "{row}: {steps:?}");
                assert!(
                    now.get() >= END,
                    "{row}: the polls ran to the parting's end"
                );
                continue;
            };
            assert_eq!(behind.len(), reads, "{row}: {steps:?}");
            assert!(
                behind.iter().all(|step| *step == "read"),
                "{row}: {steps:?}"
            );
            assert_eq!(readings.get(), counted, "{row}: the clock's readings");
        }
    }
    let source = include_str!("commands.rs");
    let released = &source[source.find("    pub(crate) fn released(").unwrap()..];
    let released = &released[..released.find("\n    }\n").unwrap()];
    assert_eq!(
        released
            .matches("self.read_returned(&admitted, until_us,")
            .count(),
        1,
        "{released}"
    );
}

#[test]
fn an_owner_of_kind_ebs_writes_a_clean_end_record_behind_a_read_inside_its_parting_s_end_and_a_failed_one_with_no_read_behind_an_end_that_has_passed()
 {
    use super::measure::{Ahead, OpenedNode, Reads, Stopped::Clean, kernel_node_by};
    use std::sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    };
    const END: u64 = 10_000_000;
    let _quiet = super::binding::spawn_quiet();
    let rows = [
        ("a read inside the end", Some(END), false, Ended::Clean, 1),
        (
            "an open that spends the window",
            Some(END),
            true,
            Ended::Failed,
            0,
        ),
        ("an end already passed", Some(1), false, Ended::Failed, 0),
        ("a zero end", Some(0), false, Ended::Failed, 0),
        (
            "a zero end behind the release's own bind",
            Some(0),
            false,
            Ended::Failed,
            0,
        ),
        ("an unread end", None, false, Ended::Failed, 0),
    ];
    for (row, until, expires_on_open, ended, reads) in rows {
        let own_bind = row == "a zero end behind the release's own bind";
        let bound = Bound::on("nvme");
        let (base, binding) = parting_on(&bound);
        let state = bound.state.as_path();
        let (_, boot) = bound.mappings.pair();
        let binder = bound.binder();
        assert!(!super::commands::Owner::waits_behind_its_bind(&binder));
        if own_bind {
            let pci = binder.host().sys().join("bus/pci/devices");
            std::fs::remove_file(pci.join(binding.bdf()).join("driver")).unwrap();
        }
        let rdev = planted_ebs_block(&binder, &binding);
        let (now, reads_started) = (Arc::new(AtomicU64::new(1)), Arc::new(AtomicUsize::new(0)));
        let counted = |host: &dyn Reads, serial: &str, whole: &Recorded, ahead: Ahead<'_>| {
            let now = Arc::clone(&now);
            let started = Arc::clone(&reads_started);
            let open: super::measure::Opener = Box::new(move |_| {
                if expires_on_open {
                    now.store(END, Ordering::Release);
                }
                Some(OpenedNode {
                    rdev,
                    block: true,
                    first_block: Box::new(move |block| {
                        started.fetch_add(1, Ordering::Relaxed);
                        Ok(block.len())
                    }),
                })
            });
            kernel_node_by(host, serial, whole, open, ahead)
        };
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: SERIAL,
            binder: &binder,
            early: false,
            clock: &|| Some(now.load(Ordering::Acquire)),
            read: &counted,
            wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
            stop_asked: &|| false,
            pause: &|_, _| {},
        };
        let parted = || {
            owned(&base, 1, |lock| {
                taken(state, 1, boot, false).unwrap();
                hand.parted(boot.to_owned(), &binding, Clean, (lock, until))
            })
        };
        let (exit, bind) = match own_bind {
            true => beside_a_kernel_bind(&bound, parted),
            false => (parted(), None),
        };
        let own = own_bind.then_some(binding.bdf());
        assert_eq!(bind.as_deref(), own, "{row}: the release's own bind");
        if own_bind {
            let restored = (RESTORED.to_owned(), UNRESTORED.to_owned());
            assert_eq!(bound.overrides(), restored, "{row}: the saved override");
        }
        assert_eq!(exit, i32::from(ended == Ended::Failed), "{row}");
        let end = state::read(state, &record_name("end", 1)).unwrap();
        assert_eq!(
            end,
            Some(end_record(&base, 1, ended)),
            "{row}: the end record"
        );
        assert_eq!(
            reads_started.load(Ordering::Relaxed),
            reads,
            "{row}: the first-block reads"
        );
        assert_eq!(bound.record(), None, "{row}: the release ran");
    }
}

fn planted_ebs_block(binder: &super::binding::Binder, binding: &Recorded) -> u64 {
    use super::measure::node_entry;
    let sys = binder.host().sys();
    let rdev = libc::makedev(259, 3);
    let entry = node_entry(sys, rdev);
    for (path, data) in [
        (sys.join("block/nvme1n1/dev"), "259:3\n".to_owned()),
        (entry.join("device/serial"), format!("{SERIAL}\n")),
        (entry.join("nsid"), format!("{}\n", binding.nsid())),
        (
            entry.join("size"),
            format!("{}\n", binding.capacity() / 512),
        ),
        (
            entry.join("device/device/uevent"),
            format!("PCI_SLOT_NAME={}\n", binding.bdf()),
        ),
    ] {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }
    rdev
}

#[test]
fn an_ebs_owner_publishes_status_one_while_the_real_node_read_is_still_held() {
    use super::measure::{NodeRead, OpenedNode, ReadDeadline, kernel_node_by, read_started};
    use std::cell::{Cell, RefCell};
    use std::sync::mpsc;
    use std::time::Duration;
    const BOUND: Duration = Duration::from_secs(10);
    const END: u64 = 800_000;
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let (base, binding) = parting_on(&bound);
    let state = bound.state.as_path();
    let (_, boot) = bound.mappings.pair();
    let binder = bound.binder();
    let rdev = planted_ebs_block(&binder, &binding);
    let (entered, in_read) = mpsc::channel();
    let (unblock, held) = mpsc::channel();
    let (finished, returned) = mpsc::channel();
    let ends = RefCell::new(Some((entered, held, finished)));
    let now = Cell::new(0);
    let resolve = |host: &dyn super::measure::Reads,
                   serial: &str,
                   whole: &Recorded,
                   ahead: super::measure::Ahead<'_>| {
        let (entered, held, finished) = ends.take().expect("one resolution");
        now.set(END - 200_000);
        let open: super::measure::Opener = Box::new(move |_| {
            Some(OpenedNode {
                rdev,
                block: true,
                first_block: Box::new(move |block| {
                    entered.send(block.len()).unwrap();
                    held.recv_timeout(BOUND)
                        .expect("the owner releases the held read");
                    finished.send(()).unwrap();
                    Ok(block.len())
                }),
            })
        });
        kernel_node_by(host, serial, whole, open, ahead)
    };
    let wait = |node: NodeRead, deadline: ReadDeadline<'_>| {
        read_started(
            node,
            deadline,
            super::tools::threaded,
            || Some(END - 200_000),
            |_, end| {
                assert_eq!(in_read.recv_timeout(BOUND).unwrap(), 4096);
                assert_eq!(end, END);
                now.set(end);
                Ok(false)
            },
        )
    };
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: SERIAL,
        binder: &binder,
        early: false,
        clock: &|| Some(now.get()),
        read: &resolve,
        wait: &wait,
        stop_asked: &|| false,
        pause: &|_, _| panic!("the read has started"),
    };
    let exit = owned(&base, 1, |lock| {
        taken(state, 1, boot, false).unwrap();
        hand.parted(
            boot.to_owned(),
            &binding,
            super::measure::Stopped::Clean,
            (lock, Some(END)),
        )
    });
    assert_eq!(exit, 1);
    assert_eq!(end_status(state, 1, &base), Ok(Some(1)));
    assert!(
        returned.try_recv().is_err(),
        "the owner publishes while the block read is held"
    );
    assert_eq!(bound.record(), None);
    unblock.send(()).unwrap();
    returned
        .recv_timeout(BOUND)
        .expect("the read finishes when released");
}

#[test]
fn measure_release_and_stop_settle_keep_a_terminal_resolution_answer() {
    use super::commands::settled_on;
    use super::measure::{clock_us, kernel_read, release, unrecorded_read};
    use std::cell::Cell;
    let _quiet = super::binding::spawn_quiet();
    let terminal = "the serial's resolution answered Duplicate";
    for stop in [false, true] {
        for listings in [0, 1] {
            let bound = Bound::on("nvme");
            let (_, whole) = admitted_on(&bound);
            let count = Cell::new(0);
            let resolve = || {
                let before = count.replace(count.get() + 1);
                assert!(
                    before <= listings,
                    "a terminal resolution must end the wait"
                );
                Some(
                    if before < listings {
                        "NotFound"
                    } else {
                        "Duplicate"
                    }
                    .to_owned(),
                )
            };
            let seams = Seams {
                resolved: Some(&resolve),
                ..Seams::default()
            };
            let binder = Told(bound.binder(), Ok(None), Default::default(), seams);
            let end = clock_us().unwrap() + 10_000_000;
            if stop {
                let ((label, result), _) = settled_on(
                    &binder,
                    SERIAL,
                    Some(&whole),
                    (&mut clock_us, end),
                    (kernel_read, unrecorded_read),
                );
                assert_eq!(label, "Unopened");
                assert_eq!(result.unwrap_err(), terminal);
            } else {
                let result = release(SERIAL, Some(&whole), &binder, || end);
                assert_eq!(result.unwrap_err(), terminal);
            }
            assert_eq!(count.get(), listings + 1);
            assert_eq!(bound.record(), None);
        }
    }
}

#[test]
fn a_resolution_answer_that_stays_ends_the_read_behind_the_parting_s_release_and_the_hand_back_s() {
    use super::measure::kernel_node;
    const UNREAD: &str = "the block node is unread: the serial's resolution answered Duplicate";
    let _quiet = super::binding::spawn_quiet();
    let rows = [("Duplicate", true), ("NotFound", false)];
    for (answer, stays) in rows {
        for hand_back in [false, true] {
            let row = format!("{answer}, hand-back {hand_back}");
            let bound = Bound::on("nvme");
            let (base, binding) = parting_on(&bound);
            let state = bound.state.as_path();
            let (_, boot) = bound.mappings.pair();
            let answers = std::cell::Cell::new(0);
            let once = || {
                answers.set(answers.get() + 1);
                (answers.get() == 1).then(|| answer.to_owned())
            };
            let seams = Seams {
                resolved: Some(&once),
                ..Seams::default()
            };
            let binder = Told(bound.binder(), Ok(None), Default::default(), seams);
            let (now, readings) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
            let clock = || {
                readings.set(readings.get() + 1);
                stepped(&now)
            };
            let hand = Hand {
                base: &base,
                ordinal: 1,
                serial: SERIAL,
                binder: &binder,
                early: false,
                clock: &clock,
                read: &kernel_node,
                wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
                stop_asked: &|| false,
                pause: &|_, _| {},
            };
            taken(state, 1, boot, false).unwrap();
            let lock = locked(state);
            match hand_back {
                true => {
                    let mut reported = None;
                    hand.back_with(lock, Some(&binding), false, |why| reported = Some(why));
                    assert_eq!(
                        reported.as_deref() == Some(UNREAD),
                        stays,
                        "{row}: {reported:?}"
                    );
                }
                false => {
                    let released = hand.released(lock, &binding, Some(10_000_000)).unwrap_err();
                    assert_eq!(released == UNREAD, stays, "{row}: {released}");
                }
            }
            assert_eq!(bound.record(), None, "{row}: the release ran");
            let steps = binder.2.take();
            let resolved = steps.iter().filter(|step| **step == "resolved").count();
            match stays {
                true => {
                    assert_eq!(steps, ["release_under whole", "resolved"], "{row}");
                    assert_eq!(
                        readings.get(),
                        3,
                        "{row}: the end, the wait and the resolver's admission"
                    );
                }
                false => {
                    assert!(resolved > 1, "{row}: {steps:?}");
                    assert!(readings.get() > 2, "{row}: the polls ran on");
                }
            }
        }
    }
}

/// `held_last` publishes `Opened::Refused` with reason `superseded` for a later start or `history` for an unreadable
/// start history, calls teardown once while holding the lock, and releases the lock even if teardown fails.
/// The mappings record, both driver overrides, the custody mark and the `took` record retain their values, with and
/// without an early custody mark; without the mark the binder then releases the same record. For the last start,
/// `held_last` returns the lock and the environment and leaves the state directory as it was.
#[test]
fn a_superseded_owner_ends_with_its_refusal_and_hands_nothing_back() {
    let _quiet = super::binding::spawn_quiet();
    let later: Effect = |dir| started(dir, 2);
    let unreadable: Effect = |dir| std::fs::write(dir.join("cell-start.x"), b"").unwrap();
    let rows = [("superseded", later), ("history", unreadable)];
    let rows = rows
        .into_iter()
        .flat_map(|row| [true, false].map(|early| (row, early)));
    let rows = rows.flat_map(|row| [true, false].map(|fails| (row, fails)));
    for (((code, plant), early), fails) in rows {
        let bound = Bound::on("nvme");
        let (state, (_, boot)) = (bound.state.as_path(), bound.mappings.pair());
        started(&bound.held(), 1);
        taken(state, 1, boot, early).unwrap();
        let base = base(state);
        let took = || state::read(state, &record_name("took", 1)).unwrap();
        let standing = || {
            (
                bound.record(),
                bound.overrides(),
                custody_held(state, boot),
                took(),
            )
        };
        let (ahead, files) = (standing(), tree(state));
        let kept = held_last(&base, 1, (locked(state), ()), |()| -> Result<(), String> {
            panic!("the last start tears nothing down")
        });
        let (lock, ()) = kept.expect("the last start keeps its lock");
        drop(lock);
        assert_eq!(
            (standing(), tree(state)),
            (ahead, files),
            "{code}: the kept start"
        );
        assert_eq!(super::exercise::opening(state, 1, &base), Ok(None));
        plant(&bound.held());
        let before = standing();
        let files = tree(state);
        assert!(
            before.0.is_some() && before.2 == early && before.3.is_some(),
            "{code} {early}: the record, the mark and the took record stand"
        );
        let teardowns = std::cell::Cell::new(0);
        let teardown = |()| {
            let held = OwnerLock::acquire(state)
                .map(drop)
                .map_err(|error| error.kind());
            assert_eq!(
                held,
                Err(std::io::ErrorKind::WouldBlock),
                "the lock is held"
            );
            let published = super::exercise::opening(state, 1, &base).unwrap();
            let published = published.map(|(opening, _)| (opening.open, opening.reason_code));
            assert_eq!(
                published,
                Some((Opened::Refused, code.to_owned())),
                "ahead of the teardown"
            );
            teardowns.set(teardowns.get() + 1);
            match fails {
                true => Err(format!("{code}: the teardown fails")),
                false => Ok(()),
            }
        };
        assert!(held_last(&base, 1, (locked(state), ()), teardown).is_none());
        assert_eq!(teardowns.get(), 1, "{code}: one teardown");
        let published = super::exercise::opening(state, 1, &base).unwrap();
        let published = published.map(|(opening, _)| (opening.open, opening.reason_code));
        assert_eq!(published, Some((Opened::Refused, code.to_owned())));
        assert_eq!(standing(), before, "{code}");
        let open = state.join(record_name("open", 1));
        let after: Vec<_> = (tree(state).into_iter())
            .filter(|(path, ..)| *path != open)
            .collect();
        assert_eq!(
            after, files,
            "{code}: the state directory beside the open record"
        );
        assert!(
            OwnerLock::acquire(state).is_ok(),
            "{code}: the lock is free"
        );
        if !early {
            let released = bound
                .binder()
                .release(SERIAL, None, &|| std::time::Duration::from_secs(10));
            assert!(
                released.is_ok(),
                "{code}: the control releases: {released:?}"
            );
            assert_eq!(bound.record(), None, "{code}: the control frees the record");
            assert_ne!(bound.overrides(), before.1, "{code}: the control restores");
        }
    }

    let blocked = [("superseded", later), ("history", unreadable)];
    let blocked = blocked
        .into_iter()
        .flat_map(|row| [true, false].map(|early| (row, early)));
    for ((code, plant), early) in blocked {
        let bound = Bound::on("nvme");
        let (state, (_, boot)) = (bound.state.as_path(), bound.mappings.pair());
        started(&bound.held(), 1);
        taken(state, 1, boot, early).unwrap();
        plant(&bound.held());
        std::fs::create_dir(state.join(record_name("open", 1))).unwrap();
        let base = base(state);
        drop(locked(state));
        let took = || state::read(state, &record_name("took", 1)).unwrap();
        let standing = || {
            let mark = custody_held(state, boot);
            (bound.record(), bound.overrides(), mark, took(), tree(state))
        };
        let before = standing();
        assert!(
            before.0.is_some() && before.2 == early && before.3.is_some(),
            "{code} {early}: the record, the mark and the took record stand"
        );
        let teardowns = std::cell::Cell::new(0);
        let teardown = |()| -> Result<(), String> {
            let held = OwnerLock::acquire(state)
                .map(drop)
                .map_err(|error| error.kind());
            assert_eq!(
                held,
                Err(std::io::ErrorKind::WouldBlock),
                "the lock is held"
            );
            teardowns.set(teardowns.get() + 1);
            Ok(())
        };
        assert!(held_last(&base, 1, (locked(state), ()), teardown).is_none());
        assert_eq!(
            teardowns.get(),
            1,
            "{code} {early}: one teardown behind a refused publication"
        );
        assert_eq!(standing(), before, "{code} {early}: a refused publication");
        assert!(
            OwnerLock::acquire(state).is_ok(),
            "{code} {early}: the lock is free behind a refused publication"
        );
    }

    let source = include_str!("commands.rs");
    let tokens = |text: &str| crate::oracle::guard_tests::tokens(text).concat();
    let tenure = &source[source.find("\nfn tenure(").unwrap()..];
    let tenure = tokens(&tenure[..tenure.find("\n}\n").unwrap()]);
    let call =
        "letSome((mutlock,env))=held_last(base,ordinal,(lock,env),unbound)else{returnfalse;};";
    assert_eq!(tenure.matches(call).count(), 1, "{tenure}");
    let attached = tenure.find("hand.attached(").unwrap();
    let taken = tenure.find("ifletErr(refused)=taken(").unwrap();
    let at = tenure.find(call).unwrap();
    assert!(attached < at && at < taken, "{tenure}");
    assert_eq!(tenure.matches("still_last(").count(), 0, "{tenure}");
}

#[test]
fn stops_exit_is_one_wherever_the_release_refuses() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut clock = counting();
    for (live, freed, exit) in [
        (Vec::new(), true, 0),
        (Vec::new(), false, 1),
        (vec!["made-run-1-4-1".to_owned()], true, 1),
    ] {
        let mut units = Fake {
            live,
            stopped: Vec::new(),
            lingering: 0,
        };
        let mut asked = false;
        let release = |_| {
            asked = true;
            (freed, None)
        };
        assert_eq!(
            stopped(&base, held_id(&base.state), &mut units, &mut clock, release),
            Ok(exit)
        );
        assert!(asked);
    }
}

#[test]
fn stop_asks_a_release_only_inside_a_window_the_clock_gives_and_exits_1_without_one() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    for (given, exit) in [(false, 1), (true, 0)] {
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let mut readings = 0_u64;
        let mut clock = || {
            readings += 1;
            (given || readings != 3).then_some(readings)
        };
        let mut asked = false;
        let release = |_| {
            asked = true;
            (true, None)
        };
        let stopped = stopped(&base, held_id(&base.state), &mut units, &mut clock, release);
        assert_eq!(
            (stopped, asked),
            (Ok(exit), given),
            "the release's window given: {given}"
        );
    }
}

fn counting() -> impl FnMut() -> Option<u64> {
    let mut now = 0;
    move || {
        now += 1;
        Some(now)
    }
}

fn stopped_with_no_unit(base: &super::inputs::Base) -> (i32, Option<String>) {
    let mut units = Fake {
        live: Vec::new(),
        stopped: Vec::new(),
        lingering: 0,
    };
    let mut released = None;
    let release = |serial: &str, _| {
        released = Some(serial.to_owned());
        (true, None)
    };
    let custody = (Some(BOOT), false);
    let held = directory_held(&base.state);
    let exit = stop_run(
        base,
        &held,
        &mut units,
        &mut counting(),
        || Ok(release),
        custody,
    );
    assert!(units.stopped.is_empty(), "{:?}", units.stopped);
    (exit, released)
}

const BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000002";
const EARLIER: &str = "6f2a9a1c-0000-4000-8000-000000000001";

/// If the owner dies after attaching but before writing its open record, its custody mark persists for that boot. While
/// the mark matches the boot ID, each `stop` exits 1 whatever its own environment says about the IOMMU and `start`'s
/// admission refuses. A mark from an earlier boot preserves `stop`'s exit status. The owner's proven stop clears its
/// mark.
#[test]
fn a_custody_mark_of_this_boot_holds_stop_at_1_and_refuses_start() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let start = super::exercise::start_record(&base, 1, BOOT, (1, None, None), true);
    let name = super::exercise::record_name("start", 1);
    super::state::publish(&scratch.anchored(), &name, start.as_bytes()).unwrap();
    let exit = super::units::stop_exit(dir, &base, false).unwrap();
    assert_eq!(
        exit, 0,
        "no start left an open record and stop ended no unit"
    );
    assert_eq!(custody_exit(exit, dir, Some(BOOT), true), 0);
    taken(dir, 1, BOOT, true).unwrap();
    for (run, no_iommu) in [(0, true), (1, true), (2, false)] {
        assert_eq!(
            custody_exit(exit, dir, Some(BOOT), no_iommu),
            1,
            "stop {run}"
        );
    }
    assert_eq!(
        custody_exit(exit, dir, Some(EARLIER), true),
        0,
        "a stale mark"
    );
    let refused = super::measure::marked(dir, BOOT).unwrap_err();
    assert!(refused.contains("reboot the host"), "{refused}");
    let ended = Ok(((), super::measure::Stopped::Clean));
    super::measure::custody_ended(dir, BOOT, true, ended).unwrap();
    assert!(!custody_held(dir, BOOT));
    assert_eq!(custody_exit(exit, dir, Some(BOOT), true), 0);
    assert_eq!(custody_exit(exit, dir, None, true), 1, "an unknown boot");
}

/// On a host with an IOMMU, `stop` exits 0 for both known and unknown boot IDs when the owner dies between attach and publication of its open record.
#[test]
fn an_owner_killed_ahead_of_its_open_record_on_a_host_with_an_iommu_reads_stop_0() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let start = super::exercise::start_record(&base, 1, "b1", (1, None, None), true);
    let name = super::exercise::record_name("start", 1);
    super::state::publish(&scratch.anchored(), &name, start.as_bytes()).unwrap();
    super::measure::custody_begun(dir, "b1", false).unwrap();
    assert!(super::measure::marked(dir, "b1").is_ok(), "no mark stands");
    let exit = super::units::stop_exit(dir, &base, false).unwrap();
    for boot in [Some("b1"), None] {
        assert_eq!(custody_exit(exit, dir, boot, false), 0, "{boot:?}");
    }
}

#[test]
fn a_standing_mark_holds_stop_at_1_while_the_boot_id_is_unreadable() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    assert_eq!(custody_exit(0, dir, None, false), 0, "no mark stands");
    for held in [BOOT, EARLIER, "no boot's id"] {
        super::measure::mark(dir, held).unwrap();
        for no_iommu in [false, true] {
            assert_eq!(custody_exit(0, dir, None, no_iommu), 1, "{held}");
        }
    }
    std::fs::remove_file(dir.join("cell-unstopped")).unwrap();
    std::fs::create_dir(dir.join("cell-unstopped")).unwrap();
    assert_eq!(custody_exit(0, dir, None, false), 1, "an unreadable mark");
}

/// With `early` false, `taken` publishes the took record and leaves the custody mark unwritten. Behind a proven stop
/// `yielded` then removes the took record of its own ordinal for a known and an unknown boot id, leaves another
/// ordinal's took record in place, and returns true only where the removal succeeded.
#[test]
fn a_proven_stop_on_a_host_with_an_iommu_removes_its_own_start_s_took_record() {
    let _quiet = super::binding::spawn_quiet();
    let took = record_name("took", 1);
    for boot in [Some(BOOT.to_owned()), None] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        started(&scratch.anchored(), 1);
        taken(dir, 1, BOOT, false).unwrap();
        assert!(dir.join(&took).is_file());
        assert!(!custody_held(dir, BOOT), "the mark stays unwritten");
        let lock = OwnerLock::acquire(dir).unwrap();
        let clean = super::measure::Stopped::Clean;
        assert!(yielded(
            dir,
            (1, boot, false),
            clean,
            lock,
            |_| Ok(()),
            unheld
        ));
        assert!(!dir.join(&took).exists());
    }
    let scratch = Scratch::new();
    let dir = scratch.path();
    let other = record_name("took", 7);
    started(&scratch.anchored(), 1);
    taken(dir, 1, BOOT, false).unwrap();
    std::fs::write(dir.join(&other), b"{}\n").unwrap();
    let lock = OwnerLock::acquire(dir).unwrap();
    let clean = super::measure::Stopped::Clean;
    let custody = (1, Some(BOOT.to_owned()), false);
    assert!(yielded(dir, custody, clean, lock, |_| Ok(()), unheld));
    assert!(!dir.join(&took).exists(), "the start's own took record");
    assert!(dir.join(&other).is_file(), "another ordinal's took record");
    let scratch = Scratch::new();
    let dir = scratch.path();
    started(&scratch.anchored(), 1);
    std::fs::create_dir(dir.join(&took)).unwrap();
    let lock = OwnerLock::acquire(dir).unwrap();
    let (clean, mut released) = (super::measure::Stopped::Clean, false);
    let release = |_| {
        released = true;
        Ok(())
    };
    let custody = (1, Some(BOOT.to_owned()), false);
    assert!(!yielded(dir, custody, clean, lock, release, unheld));
    assert!(released, "a took record whose removal fails");
}

#[test]
fn an_owner_whose_lock_holds_another_directory_than_its_state_path_enters_no_tenure() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        eprintln!("skipped: the start form's state_held compares no directory");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    started(&scratch.anchored(), 1);
    let other = Scratch::new();
    let elsewhere = OwnerLock::acquire(other.path()).unwrap();
    let refused = super::commands::entered(&base, 1, elsewhere).map(drop);
    assert_eq!(
        refused.map_err(|refused| refused.code),
        Err("lock".to_owned())
    );
    for dir in [dir, other.path()] {
        assert!(!dir.join(record_name("tenure", 1)).exists());
    }
    let own = OwnerLock::acquire(dir).unwrap();
    assert!(super::commands::entered(&base, 1, own).is_ok());
    assert!(dir.join(record_name("tenure", 1)).exists());
}

#[test]
fn an_attach_whose_lock_holds_another_directory_ends_with_the_refusal_lock_and_one_teardown() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        eprintln!("skipped: the start form's state_held compares no directory");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let (state, (_, boot)) = (bound.state.as_path(), bound.mappings.pair());
    started(&bound.held(), 1);
    taken(state, 1, boot, true).unwrap();
    let base = base(state);
    let other = Scratch::new();
    let teardowns = std::cell::Cell::new(0);
    let teardown = |()| -> Result<(), String> {
        teardowns.set(teardowns.get() + 1);
        Ok(())
    };
    let lock = OwnerLock::acquire(other.path()).unwrap();
    assert!(held_last(&base, 1, (lock, ()), teardown).is_none());
    assert_eq!(teardowns.get(), 1);
    let published = super::exercise::opening(state, 1, &base).unwrap();
    let published = published.map(|(opening, _)| (opening.open, opening.reason_code));
    assert_eq!(published, Some((Opened::Refused, "lock".to_owned())));
    assert!(custody_held(state, boot), "the custody mark stays");
    assert!(bound.record().is_some(), "the mappings record stays");
}

#[test]
fn a_failed_attach_hands_the_device_back_only_where_its_state_path_names_the_locked_directory() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        eprintln!("skipped: the start form's state_held compares no directory");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    for linked in [false, true] {
        let bound = Bound::on("nvme");
        let (mut base, binding) = admitted_on(&bound);
        let binder = bound.binder();
        let link = bound.state.with_extension("link");
        if linked {
            std::os::unix::fs::symlink(&bound.state, &link).unwrap();
            base.state = link.clone();
        }
        let now = std::cell::Cell::new(0);
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: SERIAL,
            binder: &binder,
            early: false,
            clock: &|| stepped(&now),
            read: &super::measure::kernel_node,
            wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
            stop_asked: &|| false,
            pause: &|delay, _| std::thread::sleep(delay),
        };
        let failed =
            Err::<(OwnerLock, ()), _>(super::measure::Untenured::refused("environment".to_owned()));
        assert!(hand.attached(failed, &binding).is_none());
        let published = super::exercise::opening(&bound.state, 1, &base).unwrap();
        let published = published.map(|(opening, _)| (opening.open, opening.reason_code));
        assert_eq!(
            published,
            Some((Opened::Refused, "environment".to_owned())),
            "linked {linked}"
        );
        let handed_back = bound.overrides().0 == RESTORED;
        assert_eq!(
            (handed_back, bound.record().is_some()),
            (!linked, linked),
            "linked {linked}: a path that names a link to the locked directory hands nothing back"
        );
    }
}

#[test]
fn an_attach_refused_for_the_lock_or_under_a_custody_mark_hands_nothing_back() {
    use super::measure::Untenured;
    let _quiet = super::binding::spawn_quiet();
    let locked = Untenured::refused("lock".to_owned());
    let marked = Untenured::marked("a driver's stop was unproven in this boot".to_owned());
    for (untenured, code) in [(locked, "lock"), (marked, "custody")] {
        let bound = Bound::on("nvme");
        let (base, binding) = admitted_on(&bound);
        let binder = bound.binder();
        let now = std::cell::Cell::new(0);
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: SERIAL,
            binder: &binder,
            early: false,
            clock: &|| stepped(&now),
            read: &super::measure::kernel_node,
            wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
            stop_asked: &|| false,
            pause: &|delay, _| std::thread::sleep(delay),
        };
        let failed = Err::<(OwnerLock, ()), _>(untenured);
        assert!(hand.attached(failed, &binding).is_none());
        let published = super::exercise::opening(&bound.state, 1, &base).unwrap();
        let published = published.map(|(opening, _)| (opening.open, opening.reason_code));
        assert_eq!(published, Some((Opened::Refused, code.to_owned())));
        let handed_back = bound.overrides().0 == RESTORED;
        let kept = (handed_back, bound.record().is_some());
        assert_eq!(kept, (false, true), "{code}: nothing is handed back");
    }
}

#[test]
fn an_owner_that_loses_its_start_publishes_nothing_over_the_winner_s_records() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    started(&scratch.held_at(dir), 1);
    let open = open_record(&base, 1, &opened(Opened::Warm));
    let won = owned(&base, 1, |lock| {
        state::publish(
            &scratch.held_at(dir),
            &record_name("open", 1),
            open.as_bytes(),
        )
        .unwrap();
        let serving = || -> bool { panic!("a second owner ran a tenure beside the winner") };
        assert_eq!(owned(&base, 1, |_| serving()), 1, "while the winner serves");
        let read = |kind| state::read(dir, &record_name(kind, 1)).unwrap();
        assert_eq!((read("open"), read("end")), (Some(open.clone()), None));
        drop(lock);
        true
    });
    assert_eq!(won, 0);
    let records = || {
        let read = |kind| state::read(dir, &record_name(kind, 1)).unwrap();
        (read("open"), read("end"))
    };
    let before = records();
    assert_eq!(
        before,
        (Some(open), Some(end_record(&base, 1, Ended::Clean)))
    );
    let mut ran = false;
    let lost = owned(&base, 1, |_| {
        ran = true;
        true
    });
    assert_eq!((lost, ran), (1, false), "a second owner of start 1");
    assert_eq!(records(), before);
    std::fs::remove_file(dir.join(record_name("tenure", 1))).unwrap();
    let lost = owned(&base, 1, |_| {
        ran = true;
        true
    });
    assert_eq!((lost, ran), (1, false), "the tenure record removed");
    assert_eq!(records(), before);
    assert!(!dir.join(record_name("tenure", 1)).exists());
    for kind in ["open", "ready", "took", "end"] {
        let alone = Scratch::new();
        let (dir, base) = (alone.path(), super::exercise_tests::base(alone.path()));
        started(&alone.held_at(dir), 1);
        std::fs::write(dir.join(record_name(kind, 1)), b"{}\n").unwrap();
        let lost = owned(&base, 1, |_| {
            ran = true;
            true
        });
        assert_eq!((lost, ran), (1, false), "{kind}");
        assert_eq!(
            listed(dir).len(),
            3,
            "{kind}: the lock, the start and the record"
        );
    }
    started(&scratch.held_at(dir), 2);
    let held = OwnerLock::acquire(dir).unwrap();
    let lost = owned(&base, 2, |_| {
        ran = true;
        true
    });
    drop(held);
    assert_eq!((lost, ran), (1, false), "the owner lock is held");
    for kind in ["tenure", "open", "end"] {
        assert!(!dir.join(record_name(kind, 2)).exists(), "{kind}");
    }
}

#[test]
fn a_record_whose_publication_fails_behind_its_rename_reads_failed_or_is_removed_and_an_end_reads_failed()
 {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let unsynced = || Err(std::io::Error::other("the directory's sync"));
    let mut calls = 0;
    let mut once = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        calls += 1;
        put(dir, name, bytes, form)?;
        if calls == 1 { unsynced() } else { Ok(()) }
    };
    tenured(&scratch.held_at(dir), &base, 1);
    assert_eq!(end_published_by(&base, 1, Ended::Clean, &mut once), 1);
    assert_eq!(end_status(dir, 1, &base), Ok(Some(1)));
    started(&scratch.held_at(dir), 1);
    let open = open_record(&base, 1, &opened(Opened::Warm));
    state::publish(
        &scratch.held_at(dir),
        &record_name("open", 1),
        open.as_bytes(),
    )
    .unwrap();
    let credited = super::units::stop_exit(dir, &base, false);
    assert_eq!(
        credited,
        Ok(1),
        "stop credits no clean stop behind the failed publication"
    );
    let mut always = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        put(dir, name, bytes, form)?;
        unsynced()
    };
    tenured(&scratch.held_at(dir), &base, 2);
    assert_eq!(end_published_by(&base, 2, Ended::Clean, &mut always), 1);
    // The pending text stays at the name behind its refused publication, and reads as status 1.
    assert_eq!(end_status(dir, 2, &base), Ok(Some(1)));
    let warm = opened(Opened::Warm);
    let (mut entered, mut armed) = (0, 0);
    let mut refusing = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        entered += 1;
        put(dir, name, bytes, form)?;
        state::REFUSED.set(Some(libc::ENOSPC));
        armed += 1;
        unsynced()
    };
    assert!(!open_published(&base, 2, &warm, &mut refusing));
    assert_eq!(
        (entered, armed),
        (1, 1),
        "one publisher call, whose first write armed the refused link"
    );
    assert_eq!(state::REFUSED.take(), None, "the spare's link was reached");
    assert_eq!(super::exercise::opening(dir, 2, &base), Ok(None));
    let mut calls = 0;
    let mut once = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        calls += 1;
        put(dir, name, bytes, form)?;
        if calls == 1 { unsynced() } else { Ok(()) }
    };
    assert!(!open_published(&base, 4, &warm, &mut once));
    let (opening, _) = super::exercise::opening(dir, 4, &base).unwrap().unwrap();
    assert_eq!(
        (opening.open, opening.reason_code.as_str()),
        (Opened::Refused, "publication")
    );
    assert!(open_published(&base, 3, &warm, &mut put));
    let (opening, _) = super::exercise::opening(dir, 3, &base).unwrap().unwrap();
    assert_eq!(opening.open, Opened::Warm);

    use super::binding::{RecordStep, Scripted};
    let pass = |step| (step, Scripted::Pass);
    let fail = |step| (step, Scripted::Errno(libc::EIO));
    let (create, rename, sync) = (
        RecordStep::Create,
        RecordStep::Rename,
        RecordStep::DirectorySync,
    );
    let (pending, clean) = (
        pending_end_record(&base, 1),
        end_record(&base, 1, Ended::Clean),
    );
    for (outcomes, (exit, status), text, created, what) in [
        (
            vec![fail(sync)],
            (1, 1),
            &pending,
            1,
            "the pending text's sync fails and the pending text stays",
        ),
        (
            vec![pass(rename), fail(rename)],
            (1, 1),
            &pending,
            2,
            "the clean line's rename fails",
        ),
        // The publication's outcome is unknown behind its failed sync, so the owner's end reads 1 beside the
        // clean line that its rename left at the name, which a reader reads as status 0.
        (
            vec![pass(sync), fail(sync)],
            (1, 0),
            &clean,
            2,
            "the clean line's sync fails",
        ),
    ] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
        started(&scratch.held_at(dir), 1);
        state::publish(
            &scratch.held_at(dir),
            &record_name("open", 1),
            open.as_bytes(),
        )
        .unwrap();
        tenured(&scratch.held_at(dir), &base, 1);
        let planned = (outcomes.iter())
            .filter(|(_, outcome)| matches!(outcome, Scripted::Errno(_)))
            .count();
        let end = || end_published(&base, 1, Ended::Clean);
        let (ended, reached) = super::owner_tests::scripted(outcomes, Box::new(|_| {}), end);
        assert_eq!(ended, exit, "{what}: {reached:?}");
        let failed = (reached.iter())
            .filter(|(_, outcome)| matches!(outcome, Some(Scripted::Errno(_))))
            .count();
        assert_eq!(
            failed, planned,
            "{what}: each planned failure fired: {reached:?}"
        );
        let held = state::read(dir, &record_name("end", 1));
        let held = held.unwrap_or_else(|error| panic!("{what}: {error}"));
        assert_eq!(held.as_deref(), Some(text.as_str()), "{what}");
        assert_eq!(end_status(dir, 1, &base), Ok(Some(status)), "{what}");
        let credited = i32::try_from(status).unwrap();
        assert_eq!(
            super::units::stop_exit(dir, &base, false),
            Ok(credited),
            "{what}"
        );
        let creates = reached.iter().filter(|(step, _)| *step == create).count();
        assert_eq!(
            creates, created,
            "{what}: the pending text and the clean line behind it, so no clean line behind a failed pending text and no line published over the name behind either"
        );
    }

    let effects: [(&str, Effect); 3] = [
        ("bytes of no text", |path| {
            std::fs::remove_file(path).unwrap();
            super::owner_tests::put(path, b"\xff\n").unwrap();
        }),
        ("a directory", |path| {
            std::fs::remove_file(path).unwrap();
            std::fs::create_dir(path).unwrap();
        }),
        ("a read that cannot be made", |path| {
            std::fs::remove_file(path).unwrap();
            std::os::unix::fs::symlink("cell-open.1", path).unwrap();
        }),
    ];
    for (what, effect) in effects {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
        let (mut calls, mut left) = (0, None);
        let mut failing = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            if calls == 1 {
                return put(dir, name, bytes, form);
            }
            effect(&dir.join(name));
            left = Some(tree(scratch.path()));
            Err(std::io::Error::other("the clean line"))
        };
        tenured(&scratch.held_at(dir), &base, 1);
        let exit = end_published_by(&base, 1, Ended::Clean, &mut failing);
        assert_eq!(exit, 1, "{what}");
        assert_eq!(calls, 2, "{what}: no spare behind the clean line");
        assert_eq!(left, Some(tree(dir)), "{what}: no write behind the read");
    }
}

/// Behind a refused clean line, an entry at the end name that the publication did not write is another writer's: it stays as it is, the owner publishes no failed line over it, and its end reads 1. An entry that holds the clean line's own bytes stays and confirms nothing.
#[test]
fn a_clean_end_whose_confirmation_fails_over_another_entry_leaves_that_entry_whatever_it_holds() {
    let scratch = Scratch::new();
    let base = super::exercise_tests::base(scratch.path());
    let clean = end_record(&base, 2, Ended::Clean);
    let another = end_record(&base, 1, Ended::Clean);
    let refused = || Err("cell-end.2 is no record of this run, cycle and ordinal".to_owned());
    for (what, planted, exit, stays, status) in [
        ("other text", "1\n", 1, "1\n", refused()),
        (
            "the clean line of another start",
            &another,
            1,
            &another,
            refused(),
        ),
        (
            "the clean line's bytes in another file",
            &clean,
            1,
            &clean,
            Ok(Some(0)),
        ),
    ] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
        state::publish(
            &scratch.held_at(dir),
            &record_name("end", 1),
            another.as_bytes(),
        )
        .unwrap();
        tenured(&scratch.held_at(dir), &base, 2);
        let name = record_name("end", 2);
        let (mut calls, mut planted_tree) = (0, None);
        let mut planting = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            if calls == 1 {
                return put(dir, name, bytes, form);
            }
            std::fs::remove_file(dir.join(name)).unwrap();
            super::owner_tests::put(&dir.join(name), planted.as_bytes()).unwrap();
            planted_tree = Some(tree(scratch.path()));
            Err(std::io::Error::other("the clean line"))
        };
        let ended = end_published_by(&base, 2, Ended::Clean, &mut planting);
        assert_eq!((ended, calls), (exit, 2), "{what}: no line over the entry");
        let held = state::read(dir, &name).unwrap();
        assert_eq!(
            held.as_deref(),
            Some(stays),
            "{what}: the name after the owner's end"
        );
        assert_eq!(
            end_status(dir, 2, &base),
            status,
            "{what}: the end record's reader"
        );
        let others = |tree: Tree| -> Tree {
            let target = dir.join(&name);
            tree.into_iter()
                .filter(|(path, ..)| *path != target)
                .collect()
        };
        let before = others(planted_tree.expect("the plant ran"));
        assert_eq!(others(tree(dir)), before, "{what}: the other entries");
        assert_eq!(end_status(dir, 1, &base), Ok(Some(0)), "{what}");
    }
}

/// The writer rejects the owner's clean end line when another file occupies the end record's staging name, and
/// the writer preserves that file's bytes.
#[test]
fn an_end_whose_clean_line_is_refused_for_another_file_at_the_staging_name_leaves_that_file() {
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    for (row, other) in [
        ("another text at the record's name", true),
        ("no entry at the record's name", false),
    ] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        tenured(&scratch.held_at(dir), &base, 1);
        let name = record_name("end", 1);
        let mut calls = 0;
        let mut planting = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            if calls != 2 {
                return put(dir, name, bytes, form);
            }
            let (target, staging) = (dir.join(name), dir.join(format!("{name}.tmp")));
            let observe = Box::new(move |step| {
                if step == super::owner_tests::link_step() {
                    std::fs::write(&staging, b"another writer's file").unwrap();
                    std::fs::remove_file(&target).unwrap();
                    if other {
                        super::owner_tests::put(&target, b"other text\n").unwrap();
                    }
                }
            });
            let (published, _) =
                super::owner_tests::scripted(vec![], observe, || put(dir, name, bytes, form));
            published
        };
        let ended = end_published_by(&base, 1, Ended::Clean, &mut planting);
        assert_eq!(
            (ended, calls),
            (1, 2),
            "{row}: the pending line and the clean line are the two writes"
        );
        assert_eq!(
            std::fs::read(dir.join(format!("{name}.tmp")))
                .ok()
                .as_deref(),
            Some(&b"another writer's file"[..]),
            "{row}"
        );
        let stands = match other {
            true => "other text\n".to_owned(),
            false => end_record(&base, 1, Ended::Failed),
        };
        assert_eq!(state::read(dir, &name).unwrap(), Some(stands), "{row}");
    }
}

/// The failed line's install links a file that has no name. A file that another writer puts at the staging name
/// between the install's file sync and its link keeps its bytes, and the record's name holds the failed line.
#[test]
fn a_failed_line_lodged_behind_a_replaced_staging_entry_leaves_that_entry() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let staging = dir.join("record.tmp");
    std::fs::write(&staging, b"the earlier file").unwrap();
    let at = staging.clone();
    state::PLACING.set(Some(Box::new(move || {
        std::fs::remove_file(&at).unwrap();
        std::fs::write(&at, b"another writer's file").unwrap();
    })));
    let lodged = state::lodged(dir, "record", b"failed\n");
    let placed = state::PLACING.take().is_none();
    assert!(placed, "the premise: the staging entry was replaced");
    assert!(matches!(lodged, Ok(true)), "{lodged:?}");
    assert_eq!(
        std::fs::read(&staging).ok().as_deref(),
        Some(&b"another writer's file"[..])
    );
    assert_eq!(
        state::read(dir, "record").unwrap().as_deref(),
        Some("failed\n")
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Unrecorded {
    Arrives,
    Installs,
    Refused,
}

#[test]
fn a_clean_end_whose_confirmation_finds_no_record_attempts_its_failed_line() {
    let other = Err("cell-end.1 is no record of this run, cycle and ordinal".to_owned());
    for (what, row, status) in [
        (
            "another entry arrives behind the read and stays",
            Unrecorded::Arrives,
            other,
        ),
        (
            "its failed line is installed",
            Unrecorded::Installs,
            Ok(Some(1)),
        ),
        ("its install is refused", Unrecorded::Refused, Ok(None)),
    ] {
        let cell = Cell::new(Opened::Warm);
        let (base, dir) = (&cell.exercise.base, cell.dir());
        let name = record_name("end", 1);
        let mut calls = 0;
        let mut removing = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            if calls != 2 {
                return put(dir, name, bytes, form);
            }
            std::fs::remove_file(dir.join(name)).unwrap();
            if row == Unrecorded::Refused {
                super::state::REFUSED.set(Some(libc::EIO));
            }
            Err(std::io::Error::other("the clean line"))
        };
        if row == Unrecorded::Arrives {
            let arrival = dir.join(&name);
            let arrive = move || super::owner_tests::put(&arrival, b"1\n").unwrap();
            super::state::PLACING.set(Some(Box::new(arrive)));
        }
        let ended = end_published_by(base, 1, Ended::Clean, &mut removing);
        let unplaced = super::state::PLACING.take().is_some();
        assert!(!unplaced, "{what}: the step ahead of the install ran");
        let held = state::read(dir, &name).unwrap();
        let stands = match row {
            Unrecorded::Arrives => Some("1\n".to_owned()),
            Unrecorded::Installs => Some(end_record(base, 1, Ended::Failed)),
            Unrecorded::Refused => None,
        };
        assert_eq!(held, stands, "{what}: the name behind the owner");
        assert_eq!((ended, calls), (1, 2), "{what}");
        let read = end_status(dir, 1, base);
        assert_eq!(read, status, "{what}: the end record's reader");
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let waited = super::units::awaited(
            (dir, base, 1),
            &loaded_digest(),
            &mut units,
            (&mut counting(), 9),
        );
        let warm = matches!(&waited, Ok(Some((opening, _))) if opening.open == Opened::Warm);
        assert!(
            warm,
            "{what}: start's wait reads the ready record: {waited:?}"
        );
        let stopped = stopped_with_no_unit(base);
        let released = Some("vol0simulated".to_owned());
        assert_eq!(stopped, (1, released), "{what}: stop and its release");
    }
}

#[test]
fn a_clean_end_whose_pending_record_is_disturbed_reaches_its_clean_line_and_its_confirmation() {
    for (what, planted, refused, ends, stands) in [
        ("the name removed", None, false, (0, 2), Ended::Clean),
        (
            "other text at the name",
            Some("1\n"),
            false,
            (0, 2),
            Ended::Clean,
        ),
        (
            "the name removed, the clean line refused",
            None,
            true,
            (1, 2),
            Ended::Failed,
        ),
        (
            "other text at the name, the clean line refused",
            Some("1\n"),
            true,
            (1, 2),
            Ended::Failed,
        ),
    ] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
        tenured(&scratch.held_at(dir), &base, 1);
        let name = record_name("end", 1);
        let mut calls = 0;
        let mut disturbing = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            if calls == 2 && refused {
                return Err(std::io::Error::other("the clean line"));
            }
            put(dir, name, bytes, form)?;
            if calls != 1 {
                return Ok(());
            }
            std::fs::remove_file(dir.join(name))?;
            match planted {
                Some(text) => super::owner_tests::put(&dir.join(name), text.as_bytes()),
                None => Ok(()),
            }
        };
        let ended = end_published_by(&base, 1, Ended::Clean, &mut disturbing);
        assert_eq!((ended, calls), ends, "{what}");
        let held = state::read(dir, &name).unwrap();
        let status = end_status(dir, 1, &base);
        match (planted, refused) {
            // Another writer's entry stays behind the refused clean line: no failed line replaces it.
            (Some(text), true) => {
                assert_eq!(held.as_deref(), Some(text), "{what}: the other entry");
                let other = format!("{name} is no record of this run, cycle and ordinal");
                assert_eq!(status, Err(other), "{what}");
            }
            _ => {
                let line = end_record(&base, 1, stands);
                assert_eq!(held, Some(line), "{what}: the name behind the owner");
                assert_eq!(status, Ok(Some(i64::from(ended))), "{what}");
            }
        }
    }
}

#[test]
fn the_open_record_s_publication_leaves_another_writer_s_entry_at_its_name() {
    use std::os::unix::fs::MetadataExt;
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Row {
        FirstReplaced,
        LineBytesAtTheFirstLinkBehindFailedSync,
        OtherBytesBehindPlainError,
        OwnLineBehindPlainError,
        OverLimitBehindPlainError,
        SpareBytesBehindPlainError,
        ArrivalAtNameInsideRecovery,
        ArrivalAtStagingInsideRecovery,
        StagedInsideTheRefusedFirstLink,
        SpareLinkedBehindFailedSync,
        LineBytesReplaceTheSpareAtItsSync,
        SpareBytesReplaceTheSpareAtItsSync,
    }
    fn identity(path: &Path) -> (u64, u64) {
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.dev(), meta.ino())
    }
    const OTHER: &[u8] = b"another writer's open record\n";
    let rows = [
        Row::FirstReplaced,
        Row::LineBytesAtTheFirstLinkBehindFailedSync,
        Row::OtherBytesBehindPlainError,
        Row::OwnLineBehindPlainError,
        Row::OverLimitBehindPlainError,
        Row::SpareBytesBehindPlainError,
        Row::ArrivalAtNameInsideRecovery,
        Row::ArrivalAtStagingInsideRecovery,
        Row::StagedInsideTheRefusedFirstLink,
        Row::SpareLinkedBehindFailedSync,
        Row::LineBytesReplaceTheSpareAtItsSync,
        Row::SpareBytesReplaceTheSpareAtItsSync,
    ];
    for row in rows {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        let name = record_name("open", 1);
        let staging = dir.join(format!("{name}.tmp"));
        let line = open_record(&base, 1, &opened(Opened::Warm));
        let spare = open_record(&base, 1, &super::commands::refusal("publication"));
        let mut long = line.clone().into_bytes();
        long.resize(state::TEXT_LIMIT + 1, b' ');
        let long = String::from_utf8(long).unwrap();
        let grown = [long.as_bytes(), b"another writer's tail\n"].concat();
        let planted = std::rc::Rc::new(std::cell::Cell::new(None));
        let arrival_of = |at: std::path::PathBuf, bytes: Vec<u8>| {
            let (seen, side) = (std::rc::Rc::clone(&planted), dir.join("side"));
            Box::new(move || {
                super::owner_tests::put(&side, &bytes).unwrap();
                std::fs::rename(&side, &at).unwrap();
                seen.set(Some(identity(&at)));
            }) as Box<dyn FnOnce()>
        };
        let arrival = |at: std::path::PathBuf| arrival_of(at, OTHER.to_vec());
        let mut calls = 0;
        let mut publish = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            if calls > 1 {
                if let Some(arrive) = state::PLACING.take() {
                    arrive();
                }
                return put(dir, name, bytes, form);
            }
            match row {
                Row::FirstReplaced => {
                    arrival(dir.join(name))();
                    put(dir, name, bytes, form)
                }
                Row::LineBytesAtTheFirstLinkBehindFailedSync => {
                    let side = dir.join("side");
                    super::owner_tests::put(&side, bytes).unwrap();
                    std::fs::rename(&side, dir.join(name)).unwrap();
                    planted.set(Some(identity(&dir.join(name))));
                    let sync = super::binding::RecordStep::DirectorySync;
                    let failed = (sync, super::binding::Scripted::Errno(libc::EIO));
                    let act = || put(dir, name, bytes, form);
                    super::owner_tests::scripted(vec![failed], Box::new(|_| {}), act).0
                }
                Row::OtherBytesBehindPlainError => {
                    arrival(dir.join(name))();
                    Err(std::io::Error::other("behind the rename"))
                }
                Row::OwnLineBehindPlainError => {
                    put(dir, name, bytes, form)?;
                    Err(std::io::Error::other("behind the rename"))
                }
                Row::OverLimitBehindPlainError | Row::SpareBytesBehindPlainError => {
                    let side = dir.join("side");
                    let other = match row {
                        Row::OverLimitBehindPlainError => grown.as_slice(),
                        _ => spare.as_bytes(),
                    };
                    super::owner_tests::put(&side, other).unwrap();
                    std::fs::rename(&side, dir.join(name)).unwrap();
                    planted.set(Some(identity(&dir.join(name))));
                    Err(std::io::Error::other("behind the rename"))
                }
                Row::ArrivalAtNameInsideRecovery | Row::ArrivalAtStagingInsideRecovery => {
                    put(dir, name, bytes, form)?;
                    let at = match row {
                        Row::ArrivalAtNameInsideRecovery => dir.join(name),
                        _ => staging.clone(),
                    };
                    state::PLACING.set(Some(arrival(at)));
                    Err(std::io::Error::other("behind the rename"))
                }
                Row::StagedInsideTheRefusedFirstLink => {
                    state::PLACING.set(Some(arrival(staging.clone())));
                    state::REFUSED.set(Some(libc::EIO));
                    let first = put(dir, name, bytes, form);
                    let pending = (state::PLACING.take().is_some(), state::REFUSED.take());
                    assert_eq!(
                        (pending, planted.get().is_some()),
                        ((false, None), true),
                        "{row:?}: the first write's link plants the staging file and takes the refusal"
                    );
                    first
                }
                Row::SpareLinkedBehindFailedSync
                | Row::LineBytesReplaceTheSpareAtItsSync
                | Row::SpareBytesReplaceTheSpareAtItsSync => {
                    Err(std::io::Error::other("behind the rename"))
                }
            }
        };
        let mut notes = Vec::new();
        let offered = match row {
            Row::OverLimitBehindPlainError => long.as_str(),
            _ => line.as_str(),
        };
        let lines = (offered, spare.as_str());
        let sync = super::binding::RecordStep::DirectorySync;
        let unsynced = (sync, super::binding::Scripted::Errno(libc::EIO));
        let mut reached = Vec::new();
        let outgoing = std::rc::Rc::new(std::cell::RefCell::new(None));
        let published = match row {
            Row::SpareLinkedBehindFailedSync
            | Row::LineBytesReplaceTheSpareAtItsSync
            | Row::SpareBytesReplaceTheSpareAtItsSync => {
                let outcomes = match row {
                    Row::SpareLinkedBehindFailedSync => vec![unsynced],
                    _ => Vec::new(),
                };
                let mut arrive = match row {
                    Row::LineBytesReplaceTheSpareAtItsSync => Some(line.clone().into_bytes()),
                    Row::SpareBytesReplaceTheSpareAtItsSync => Some(spare.clone().into_bytes()),
                    _ => None,
                }
                .map(|bytes| arrival_of(dir.join(&name), bytes));
                let (at, stood) = (dir.join(&name), std::rc::Rc::clone(&outgoing));
                let observe = Box::new(move |step| {
                    if step == sync && stood.borrow().is_none() {
                        *stood.borrow_mut() = Some(std::fs::read(&at).ok());
                        if let Some(arrive) = arrive.take() {
                            arrive();
                        }
                    }
                });
                let act =
                    || super::commands::published(dir, &name, lines, &mut publish, &mut notes);
                let (published, steps) = super::owner_tests::scripted(outcomes, observe, act);
                reached = steps;
                published
            }
            _ => super::commands::published(dir, &name, lines, &mut publish, &mut notes),
        };
        let unrun = state::PLACING.take().is_some();
        let unrefused = state::REFUSED.take().is_some();
        let failed = published.expect_err("the first publish fails in every row");
        let confirmed = matches!(
            row,
            Row::OwnLineBehindPlainError
                | Row::ArrivalAtStagingInsideRecovery
                | Row::StagedInsideTheRefusedFirstLink
        );
        assert_eq!(
            failed.spared, confirmed,
            "{row:?}: the spare's install is confirmed"
        );
        let foreign = matches!(
            row,
            Row::OtherBytesBehindPlainError
                | Row::OverLimitBehindPlainError
                | Row::SpareBytesBehindPlainError
                | Row::ArrivalAtNameInsideRecovery
                | Row::LineBytesReplaceTheSpareAtItsSync
                | Row::SpareBytesReplaceTheSpareAtItsSync
        );
        assert_eq!(failed.foreign, foreign, "{row:?}: the spare's collision");
        let error = failed.error;
        let first = matches!(
            row,
            Row::FirstReplaced | Row::LineBytesAtTheFirstLinkBehindFailedSync
        );
        assert_eq!(state::replaced(&error), first, "{row:?}: {error}");
        match row {
            Row::FirstReplaced | Row::LineBytesAtTheFirstLinkBehindFailedSync => {}
            Row::StagedInsideTheRefusedFirstLink => {
                let returned = (error.raw_os_error(), state::foreign_staging(&error));
                assert_eq!(returned, (Some(libc::EIO), false), "{row:?}: {error}");
            }
            _ => assert_eq!(
                error.to_string(),
                "behind the rename",
                "{row:?}: the first error"
            ),
        }
        assert!(!unrun, "{row:?}: the armed arrival runs inside an install");
        assert!(!unrefused, "{row:?}: the refused link is reached");
        let stood = outgoing.borrow().clone();
        if matches!(
            row,
            Row::SpareLinkedBehindFailedSync
                | Row::LineBytesReplaceTheSpareAtItsSync
                | Row::SpareBytesReplaceTheSpareAtItsSync
        ) {
            assert_eq!(
                stood,
                Some(Some(spare.clone().into_bytes())),
                "{row:?}: the premise, the spare stands at the name at its sync"
            );
        }
        let held = state::read_bounded(dir, &name, state::TEXT_LIMIT).unwrap();
        let note = |text: &str| vec![format!("{name}{text}")];
        let unconfirmed = " holds an entry of no confirmed publication, which stays";
        let stands = |path: &Path| {
            let planted = planted.get().expect("the premise: the entry was planted");
            assert_eq!(std::fs::read(path).unwrap(), OTHER, "{row:?}: its bytes");
            assert_eq!(identity(path), planted, "{row:?}: the entry by its inode");
        };
        match row {
            Row::FirstReplaced => {
                stands(&dir.join(&name));
                let stays = " holds another writer's entry, which stays";
                assert_eq!(notes, note(stays), "{row:?}");
            }
            Row::OtherBytesBehindPlainError | Row::ArrivalAtNameInsideRecovery => {
                stands(&dir.join(&name));
                assert_eq!(notes, note(unconfirmed), "{row:?}");
            }
            Row::OwnLineBehindPlainError => {
                assert_eq!(held.as_deref(), Some(spare.as_bytes()), "{row:?}");
                assert_eq!(notes, [""; 0], "{row:?}");
            }
            Row::LineBytesAtTheFirstLinkBehindFailedSync
            | Row::OverLimitBehindPlainError
            | Row::SpareBytesBehindPlainError
            | Row::LineBytesReplaceTheSpareAtItsSync
            | Row::SpareBytesReplaceTheSpareAtItsSync => {
                let path = dir.join(&name);
                let planted = planted.get().expect("the premise: the entry was planted");
                let other = match row {
                    Row::OverLimitBehindPlainError => grown.as_slice(),
                    Row::SpareBytesBehindPlainError | Row::SpareBytesReplaceTheSpareAtItsSync => {
                        spare.as_bytes()
                    }
                    _ => line.as_bytes(),
                };
                assert_eq!(std::fs::read(&path).unwrap(), other, "{row:?}: its bytes");
                assert_eq!(identity(&path), planted, "{row:?}: the entry by its inode");
                let stays = match row {
                    Row::LineBytesAtTheFirstLinkBehindFailedSync => {
                        " holds another writer's entry, which stays"
                    }
                    _ => unconfirmed,
                };
                assert_eq!(notes, note(stays), "{row:?}");
            }
            Row::ArrivalAtStagingInsideRecovery | Row::StagedInsideTheRefusedFirstLink => {
                stands(&staging);
                assert_eq!(held.as_deref(), Some(spare.as_bytes()), "{row:?}");
                assert_eq!(notes, [""; 0], "{row:?}");
            }
            Row::SpareLinkedBehindFailedSync => {
                assert!(
                    reached.contains(&(sync, Some(unsynced.1))),
                    "{row:?}: the premise, the sync behind the spare's link fails: {reached:?}"
                );
                assert_eq!(held.as_deref(), Some(spare.as_bytes()), "{row:?}");
                let kind = std::io::Error::from_raw_os_error(libc::EIO).kind();
                let unsynced = format!("'s cleanup: {kind:?}");
                assert_eq!(notes, note(&unsynced), "{row:?}");
            }
        }
        assert_eq!(calls, 1, "{row:?}: the recovery calls no publisher");
    }
}

#[test]
fn a_cleanup_that_cannot_return_another_writer_s_file_reads_the_recovery_as_foreign() {
    const OTHER: &[u8] = b"another writer's open record\n";
    const THIRD: &[u8] = b"a third writer's open record\n";
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let name = record_name("open", 1);
    let line = open_record(&base, 1, &opened(Opened::Warm));
    let spare = open_record(&base, 1, &super::commands::refusal("publication"));
    let arrival = |bytes: &'static [u8]| {
        let (at, side) = (dir.join(&name), dir.join("side"));
        Box::new(move || {
            super::owner_tests::put(&side, bytes).unwrap();
            std::fs::rename(&side, &at).unwrap();
        }) as Box<dyn FnOnce()>
    };
    let mut publish = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        put(dir, name, bytes, form)?;
        state::TAKING.set(Some(arrival(OTHER)));
        state::RETURNING.set(Some(arrival(THIRD)));
        Err(std::io::Error::other("behind the rename"))
    };
    let mut notes = Vec::new();
    let lines = (line.as_str(), spare.as_str());
    let published = super::commands::published(dir, &name, lines, &mut publish, &mut notes);
    let unrun = [
        state::TAKING.take().is_some(),
        state::RETURNING.take().is_some(),
    ];
    assert_eq!(unrun, [false; 2], "each seam ran inside the cleanup");
    let failed = published.expect_err("the first publish fails");
    assert_eq!(failed.error.to_string(), "behind the rename");
    assert!(!failed.spared, "no spare is linked over the third file");
    assert!(failed.foreign, "the cleanup left another writer's file");
    let unconfirmed = format!("{name} holds an entry of no confirmed publication, which stays");
    assert_eq!(notes, [unconfirmed]);
    let aside = dir.join(format!("{name}.{}.aside", std::process::id()));
    assert_eq!(std::fs::read(aside).unwrap(), OTHER, "the aside name");
    assert_eq!(std::fs::read(dir.join(&name)).unwrap(), THIRD, "the name");
}

#[test]
fn the_open_record_s_first_write_keeps_a_staging_file_planted_ahead_of_it_and_returns_its_refusal()
{
    use std::os::unix::fs::MetadataExt;
    const OTHER: &[u8] = b"another writer's staging file\n";
    let plant = |dir: &Path| {
        let staging = dir.join(format!("{}.tmp", record_name("open", 1)));
        super::owner_tests::put(&staging, OTHER).unwrap();
        let meta = std::fs::symlink_metadata(&staging).unwrap();
        (staging, (meta.dev(), meta.ino()))
    };
    let stands = |(staging, planted): &(std::path::PathBuf, (u64, u64)), what: &str| {
        let meta = std::fs::symlink_metadata(staging).unwrap();
        assert_eq!((meta.dev(), meta.ino()), *planted, "{what}: by its inode");
        assert_eq!(std::fs::read(staging).unwrap(), OTHER, "{what}: its bytes");
    };
    let name = record_name("open", 1);
    let kept = format!("{name}'s staging name holds another writer's entry, which stays");

    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let planted = plant(dir);
    let line = open_record(&base, 1, &opened(Opened::Warm));
    let spare = open_record(&base, 1, &super::commands::refusal("publication"));
    let mut notes = Vec::new();
    let lines = (line.as_str(), spare.as_str());
    let published = super::commands::published(dir, &name, lines, &mut put, &mut notes);
    let failed = published.expect_err("published: the first write is refused");
    let error = &failed.error;
    assert!(state::foreign_staging(error), "published: {error}");
    assert!(!failed.spared, "published: no spare linked");
    assert_eq!(notes, std::slice::from_ref(&kept), "published");
    assert!(!dir.join(&name).exists(), "published: no entry at the name");
    stands(&planted, "published");

    let cell = Cell::new(Opened::Warm).unannounced();
    let (base, dir) = (&cell.exercise.base, cell.dir());
    let planted = plant(dir);
    let announced = announced(base, 1, &opened(Opened::Warm), &loaded_digest());
    let refused =
        super::commands::Deferred(vec![kept, "the open record: AlreadyExists".to_owned()]);
    assert_eq!(announced, Err(refused), "announced");
    assert!(!dir.join(&name).exists(), "announced: no entry at the name");
    assert!(
        !dir.join("cell-ready.1").exists(),
        "announced: no ready record"
    );
    stands(&planted, "announced");
}

/// A clean end whose final publication fails on another file at the end name takes no text of that file as its confirmation. The file stays by its inode and its bytes, the clean line's own bytes included, and the owner's end reads 1. A publication that fails with an error that names no file leaves the writer of the entry unknown, and the end reads 1 too.
#[test]
fn a_clean_end_takes_no_other_writer_s_file_at_the_end_name_as_its_confirmation() {
    use std::os::unix::fs::MetadataExt;
    for another in [true, false] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
        tenured(&scratch.held_at(dir), &base, 1);
        let name = record_name("end", 1);
        let clean = end_record(&base, 1, Ended::Clean);
        let identity = |path: &Path| {
            let meta = std::fs::symlink_metadata(path).unwrap();
            (meta.dev(), meta.ino())
        };
        let planted = std::cell::Cell::new(None);
        let mut calls = 0;
        let mut replaced = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            if calls != 2 {
                return put(dir, name, bytes, form);
            }
            let side = dir.join("side");
            super::owner_tests::put(&side, bytes).unwrap();
            std::fs::rename(&side, dir.join(name)).unwrap();
            planted.set(Some(identity(&dir.join(name))));
            Err(match another {
                true => state::another(dir, name),
                false => std::io::Error::other("a failed directory sync"),
            })
        };
        let ended = end_published_by(&base, 1, Ended::Clean, &mut replaced);
        assert_eq!((ended, calls), (1, 2), "{another}");
        let stands = Some(identity(&dir.join(&name)));
        assert_eq!(stands, planted.get(), "{another}: by its inode");
        assert_eq!(state::read(dir, &name).unwrap(), Some(clean), "{another}");
        // The entry holds the clean line in both rows, so a reader of the name reads status 0 beside either exit.
        assert_eq!(end_status(dir, 1, &base), Ok(Some(0)), "{another}");
    }
}

/// A failed tenure installs its failed end line by a link, and a clean end whose pending line is refused installs it the same way: an entry that another writer put at the end name, ahead of the end or during the refused publication, stays by its inode and its bytes, a link there stays a link, the owner publishes no line over the entry and unlinks nothing, and its end reads 1. Where the name is absent the failed line is installed, and where that install fails too the name stays absent.
#[test]
fn a_failed_tenure_and_a_refused_pending_line_leave_another_writer_s_entry_at_the_end_name() {
    use std::os::unix::fs::MetadataExt;
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Row {
        FailedOverAnother,
        FailedOverNone,
        FailedOverLink,
        PendingOverAnother,
        PendingRefusedAndUnlodged,
        PendingRefusedOverNone,
        CleanOverAnother,
    }
    let identity = |path: &Path| {
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.dev(), meta.ino())
    };
    for row in [
        Row::FailedOverAnother,
        Row::FailedOverNone,
        Row::FailedOverLink,
        Row::PendingOverAnother,
        Row::PendingRefusedAndUnlodged,
        Row::PendingRefusedOverNone,
        Row::CleanOverAnother,
    ] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
        tenured(&scratch.held_at(dir), &base, 1);
        let name = record_name("end", 1);
        let plant = |dir: &Path| {
            super::owner_tests::put(&dir.join(&name), b"1\n").unwrap();
            identity(&dir.join(&name))
        };
        let ahead = matches!(row, Row::FailedOverAnother | Row::CleanOverAnother);
        let planted = std::cell::Cell::new(ahead.then(|| plant(dir)));
        if row == Row::FailedOverLink {
            std::os::unix::fs::symlink("cell-tenure.1", dir.join(&name)).unwrap();
        }
        let mut calls = 0;
        let mut refusing = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            match (row, calls) {
                (Row::PendingOverAnother, 1) => {
                    planted.set(Some(plant(dir)));
                    Err(std::io::Error::other("the pending line"))
                }
                (Row::PendingRefusedAndUnlodged, 1) => {
                    // The failed line's own install fails too, ahead of its link.
                    state::REFUSED.set(Some(libc::EIO));
                    Err(std::io::Error::other("the pending line"))
                }
                (Row::PendingRefusedOverNone, 1) => Err(std::io::Error::other("the pending line")),
                _ => put(dir, name, bytes, form),
            }
        };
        let ended = match row {
            Row::FailedOverAnother | Row::FailedOverNone | Row::FailedOverLink => Ended::Failed,
            _ => Ended::Clean,
        };
        let exit = end_published_by(&base, 1, ended, &mut refusing);
        assert_eq!(exit, 1, "{row:?}");
        assert_eq!(
            state::REFUSED.take(),
            None,
            "{row:?}: the install's fault fired"
        );
        if row == Row::FailedOverLink {
            let link = std::fs::symlink_metadata(dir.join(&name)).unwrap();
            assert!(link.file_type().is_symlink(), "the link stays");
            let target = std::fs::read_link(dir.join(&name)).unwrap();
            assert_eq!(target, Path::new("cell-tenure.1"));
            assert!(
                end_status(dir, 1, &base).is_err(),
                "a link is no end record"
            );
            assert_eq!(calls, 0, "{row:?}: no publication over the name");
            continue;
        }
        if row == Row::PendingRefusedAndUnlodged {
            let absent = std::fs::symlink_metadata(dir.join(&name)).is_err();
            assert!(
                absent,
                "no entry: the owner unlinks nothing and installs nothing"
            );
            assert_eq!(end_status(dir, 1, &base), Ok(None));
            assert_eq!(
                calls, 1,
                "{row:?}: no publication behind the refused pending line"
            );
            continue;
        }
        let held = state::read(dir, &name).unwrap();
        match planted.get() {
            Some(another) => {
                assert_eq!(held.as_deref(), Some("1\n"), "{row:?}: the other entry");
                let stands = identity(&dir.join(&name));
                assert_eq!(stands, another, "{row:?}: by its inode");
                let other = format!("{name} is no record of this run, cycle and ordinal");
                assert_eq!(end_status(dir, 1, &base), Err(other), "{row:?}");
            }
            None => {
                let failed = end_record(&base, 1, Ended::Failed);
                assert_eq!(held, Some(failed), "{row:?}: the failed line is installed");
                assert_eq!(end_status(dir, 1, &base), Ok(Some(1)), "{row:?}");
            }
        }
        let wanted = match row {
            Row::FailedOverAnother | Row::FailedOverNone | Row::CleanOverAnother => 0,
            _ => 1,
        };
        assert_eq!(calls, wanted, "{row:?}: no publication over the name");
    }
}

/// A clean end is confirmed by the owner's own file alone, which only a publication that returned `Ok` proves. A file of another writer that holds the clean line's bytes at the end name, behind a publication that failed ahead of its rename or with an error that names no file, stays by its inode and confirms nothing: the owner's end reads 1. Where the directory's sync behind the owner's own rename fails, the publication's outcome is unknown: the clean line stays at the name and the end reads 1 too.
#[test]
fn a_clean_end_is_confirmed_by_the_file_its_publication_wrote_and_by_no_other_file_of_those_bytes()
{
    use super::binding::{RecordStep, Scripted};
    use std::os::unix::fs::MetadataExt;
    let identity = |path: &Path| {
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.dev(), meta.ino())
    };
    for kind in [std::io::ErrorKind::Other, std::io::ErrorKind::NotFound] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
        tenured(&scratch.held_at(dir), &base, 1);
        let name = record_name("end", 1);
        let planted = std::cell::Cell::new(None);
        let mut calls = 0;
        let mut foreign = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            if calls != 2 {
                return put(dir, name, bytes, form);
            }
            let side = dir.join("side");
            super::owner_tests::put(&side, bytes).unwrap();
            std::fs::rename(&side, dir.join(name)).unwrap();
            planted.set(Some(identity(&dir.join(name))));
            Err(std::io::Error::new(kind, "ahead of the rename"))
        };
        let ended = end_published_by(&base, 1, Ended::Clean, &mut foreign);
        assert_eq!((ended, calls), (1, 2), "{kind:?}: another writer's file");
        let stands = Some(identity(&dir.join(&name)));
        assert_eq!(stands, planted.get(), "{kind:?}: by its inode");
        let clean = end_record(&base, 1, Ended::Clean);
        assert_eq!(state::read(dir, &name).unwrap(), Some(clean), "{kind:?}");
    }

    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
    tenured(&scratch.held_at(dir), &base, 1);
    let sync = RecordStep::DirectorySync;
    let unsynced = vec![(sync, Scripted::Pass), (sync, Scripted::Errno(libc::EIO))];
    let end = || end_published(&base, 1, Ended::Clean);
    let (ended, reached) = super::owner_tests::scripted(unsynced, Box::new(|_| {}), end);
    assert_eq!(
        ended, 1,
        "an unsynced clean line is unconfirmed: {reached:?}"
    );
    let clean = end_record(&base, 1, Ended::Clean);
    assert_eq!(
        state::read(dir, &record_name("end", 1)).unwrap(),
        Some(clean)
    );
}

#[test]
fn a_clean_end_whose_tenure_record_does_not_read_back_is_refused_ahead_of_any_publication() {
    for (what, witness) in [
        ("no tenure record", None),
        ("other text at the tenure record", Some("1\n")),
    ] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), super::exercise_tests::base(scratch.path()));
        let tenure = record_name("tenure", 1);
        if let Some(text) = witness {
            super::owner_tests::put(&dir.join(&tenure), text.as_bytes()).unwrap();
        }
        let before = tree(dir);
        let mut calls = 0;
        let mut publishing = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            put(dir, name, bytes, form)
        };
        let ended = end_published_by(&base, 1, Ended::Clean, &mut publishing);
        assert_eq!((ended, calls), (1, 0), "{what}");
        assert_eq!(tree(dir), before, "{what}: no entry is written or removed");
        assert_eq!(end_status(dir, 1, &base), Ok(None), "{what}");
        let entry = super::exercise::tenure_record(&base, 1);
        let refused = held_beside(dir, (&tenure, &entry)).map(drop);
        let told = format!("the state directory: {tenure} is not the owner's record");
        assert_eq!(refused, Err(told), "{what}: the refusal's words");
    }
}

/// Behind a refused clean line, another writer's entry at the end name stays, whether it stood at the owner's read or arrived behind it, and readers read it while a full error stream blocks the owner's first diagnostic.
#[test]
fn a_clean_end_leaves_another_writer_s_end_entry_ahead_of_a_stalled_diagnostic() {
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_CONFIRMATION";
    let name = record_name("end", 1);
    let rows = [
        (
            "other text at the name",
            false,
            "Other",
            "holds an entry of no confirmed publication, which stays",
        ),
        (
            "an entry that arrives behind an absent read",
            true,
            "Absent",
            "holds an entry that arrived behind the read, which stays",
        ),
    ];
    if let Some(root) = std::env::var_os(ROOT) {
        let (root, dir) = (Path::new(&root), Path::new(&root).join("state"));
        let row = state::read(root, "row").unwrap().unwrap();
        let (_, arrives, ..) = rows[row.parse::<usize>().unwrap()];
        let base = super::exercise_tests::base(&dir);
        tenured(&dir, &base, 1);
        let mut calls = 0;
        let mut planting = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            if calls != 2 {
                return put(dir, name, bytes, form);
            }
            std::fs::remove_file(dir.join(name)).unwrap();
            if !arrives {
                super::owner_tests::put(&dir.join(name), b"1\n").unwrap();
            }
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        };
        if arrives {
            let (arrival, arrived) = (dir.join(&name), root.join("arrived"));
            let arrive = move || {
                super::owner_tests::put(&arrival, b"1\n").unwrap();
                super::owner_tests::put(&arrived, b"").unwrap();
            };
            super::state::PLACING.set(Some(Box::new(arrive)));
        }
        super::owner_tests::put(&root.join("held"), b"").unwrap();
        let end = || end_published_by(&base, 1, Ended::Clean, &mut planting);
        let (exit, _) = super::owner_tests::scripted(Vec::new(), Box::new(|_| {}), end);
        super::owner_tests::put(&root.join("ended"), format!("{exit}").as_bytes()).unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_clean_end_leaves_another_writer_s_end_entry_ahead_of_a_stalled_diagnostic",
    );
    for (row, (what, arrives, reading, words)) in rows.iter().enumerate() {
        let scratch = Scratch::new();
        let (root, state) = (scratch.path(), scratch.path().join("state"));
        std::fs::create_dir(&state).unwrap();
        super::owner_tests::put(&root.join("row"), row.to_string().as_bytes()).unwrap();
        let base = super::exercise_tests::base(&state);
        // Both rows preserve another writer's end entry, including one that arrives after the owner reads the name
        // as absent.
        let stands = "1\n".to_owned();
        let status = Err(format!(
            "{name} is no record of this run, cycle and ordinal"
        ));
        let (text, ended) = stalled(case, (ROOT, root), || {
            let arrived = !arrives || root.join("arrived").exists();
            match state::read(&state, &name)? {
                Some(held) if held == stands && arrived => Ok(()),
                held => Err(std::io::Error::other(format!(
                    "{name} holds {held:?}, and the entry arrived inside the owner's install: {arrived}"
                ))),
            }
        });
        let told = format!(
            "cell: {name}'s confirmation: PermissionDenied; {name} held {reading}\ncell: {name} {words}\n"
        );
        assert_eq!(text, told, "{what}");
        let code = state::read(root, "ended").unwrap();
        assert_eq!(
            code.as_deref(),
            Some("1"),
            "{what}: the child's end: {ended}"
        );
        assert!(ended.success(), "{what}: {ended}");
        assert_eq!(end_status(&state, 1, &base), status, "{what}");
    }
}
#[test]
fn a_failed_took_publication_clears_the_mark_its_own_call_wrote() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    started(&scratch.anchored(), 1);
    let took = record_name("took", 1);
    std::fs::create_dir(dir.join(&took)).unwrap();
    let refused = taken(dir, 1, BOOT, true).unwrap_err();
    assert!(
        matches!(refused, Untaken::Took(_)) && !refused.is_marked(),
        "{refused:?}"
    );
    assert!(custody_held(dir, BOOT), "the mark this call wrote");
    let unbound = Err("the environment stayed up".to_owned());
    assert!(relinquished(dir, (1, BOOT, true), &refused, unbound));
    assert!(!custody_held(dir, BOOT), "behind a failed teardown too");
    super::measure::mark(dir, BOOT).unwrap();
    assert!(relinquished(dir, (1, BOOT, true), &refused, Ok(())));
    assert!(!custody_held(dir, BOOT));
    assert!(dir.join(&took).is_dir(), "an entry of another writer stays");

    let scratch = Scratch::new();
    let dir = scratch.path();
    super::measure::mark(dir, BOOT).unwrap();
    state::publish(
        &scratch.anchored(),
        &took,
        super::commands::took_record(1, BOOT).as_bytes(),
    )
    .unwrap();
    let unpublished = Untaken::Took("the took record: Other".to_owned());
    assert!(relinquished(dir, (1, BOOT, true), &unpublished, Ok(())));
    assert!(!custody_held(dir, BOOT));
    assert!(!dir.join(&took).exists(), "this attempt's took record");

    super::measure::mark(dir, BOOT).unwrap();
    let standing = taken(dir, 1, BOOT, true).unwrap_err();
    assert!(standing.is_marked(), "{standing:?}");
    for unbound in [Ok(()), Err("the environment stayed up".to_owned())] {
        assert!(!relinquished(dir, (1, BOOT, true), &standing, unbound));
        assert!(custody_held(dir, BOOT), "a mark found standing stays");
    }
}

#[test]
fn a_refusal_ahead_of_the_attach_removes_the_took_record_on_a_host_with_an_iommu() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    started(&scratch.anchored(), 1);
    taken(dir, 1, BOOT, false).unwrap();
    let took = record_name("took", 1);
    assert!(dir.join(&took).is_file());
    assert!(untaken(dir, 1, None));
    assert!(!dir.join(&took).exists());
    taken(dir, 1, BOOT, true).unwrap();
    assert!(untaken(dir, 1, Some(Some(BOOT.to_owned()))));
    assert!(!dir.join(&took).exists() && !custody_held(dir, BOOT));
}

#[test]
fn the_owner_s_input_check_refuses_a_short_limit_a_workload_in_the_state_directory_and_an_entered_ordinal()
 {
    on_low_cpus(the_owner_s_input_check_on_low_cpus)
}

fn the_owner_s_input_check_on_low_cpus() {
    let _quiet = super::binding::spawn_quiet();
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    let (scratch, mut vars) = launchable_in(private_scratch());
    let state = scratch.path().join("state");
    let base = {
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        super::inputs::Reader(&var).base().unwrap()
    };
    let identity = super::record::identity(&base, "vol-held", "nvme1n1");
    state::publish(
        &scratch.held_at(&state),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    launch_data(&mut vars, include_bytes!("fixtures/workload.json"));
    let workload = include_str!("fixtures/workload.json");
    let owner = |vars: &HashMap<String, String>| {
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let mut served = 0;
        let exit = owner_as(
            &var,
            (euid(), (0, &host)),
            |exercise, ordinal, (serial, loaded), _| {
                served += 1;
                assert_eq!(serial, "vol-held");
                readied(&exercise.base, ordinal, loaded).unwrap();
                0
            },
        );
        (exit, served)
    };
    let started = |of: &super::inputs::Base| {
        let start = start_record(of, 1, BOOT, (1_000_000, None, None), true);
        let held = scratch.held_at(&state);
        state::publish(&held, &record_name("start", 1), start.as_bytes()).unwrap();
    };
    assert_eq!(owner(&vars), (2, 0), "no start record of the ordinal");
    let cycle = base.cycle + 1;
    started(&super::inputs::Base {
        cycle,
        ..base.clone()
    });
    assert_eq!(owner(&vars), (2, 0), "a start record of another cycle");
    started(&base);
    let mut short = vars.clone();
    short.insert("KESTRIKE_CELL_LIMIT_S".to_owned(), "159".to_owned());
    let refused = owner(&short);
    assert_eq!(
        refused,
        (2, 0),
        "an eighth of 159 s is below twice the rig's patience"
    );
    let inside = state.join("workload.json");
    std::fs::write(&inside, workload).unwrap();
    let mut within = vars.clone();
    let path = inside.to_str().unwrap().to_owned();
    within.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), path);
    let before = SNAPSHOTS.get();
    assert_eq!(owner(&within), (2, 0), "a workload in the state directory");
    assert_eq!(
        SNAPSHOTS.get(),
        before,
        "refused ahead of the workload's read"
    );
    std::fs::remove_file(&inside).unwrap();
    assert!(!state.join(record_name("tenure", 1)).exists());
    let before = SNAPSHOTS.get();
    assert_eq!(owner(&vars), (0, 1), "an ordinal no owner has entered");
    assert_eq!(SNAPSHOTS.get() - before, 1, "one read of the workload");
    let loaded = ready_digest(&state, 1, &base).unwrap();
    let hashed = super::tools::sha256_of(workload.as_bytes());
    assert_eq!(
        loaded,
        Some(hashed),
        "the owner records the workload it loaded"
    );
    assert_eq!(
        owner(&vars),
        (2, 0),
        "a ready record of the ordinal and no tenure record"
    );
    std::fs::remove_file(state.join("cell-ready.1")).unwrap();
    let lock = OwnerLock::acquire(&state).unwrap();
    drop(entered(&base, 1, lock).unwrap());
    assert_eq!(owner(&vars), (2, 0), "an ordinal whose owner has run");
}

/// The owner takes its launch from the two variables its start sets. With neither, with one alone, with a malformed identifier or directory identity, and with the identity of another directory than the one at its state path, it refuses ahead of its serve and writes no record. That holds too where the directory start held was moved aside and another with the same records stands at the path. With the identity of the directory at its path it serves, and its open record and its ready record state the launch's identifier.
#[test]
fn the_owner_enters_the_state_directory_its_start_holds_and_states_its_launch_in_its_records() {
    on_low_cpus(the_owner_s_launch_on_low_cpus)
}

fn the_owner_s_launch_on_low_cpus() {
    let _quiet = super::binding::spawn_quiet();
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    let (scratch, mut vars) = launchable_in(private_scratch());
    let state = scratch.path().join("state");
    let base = {
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        super::inputs::Reader(&var).base().unwrap()
    };
    let recorded = |state: &Path| {
        let identity = super::record::identity(&base, "vol-held", "nvme1n1");
        state::publish(state, super::record::IDENTITY, identity.as_bytes()).unwrap();
        let start = start_record(&base, 1, BOOT, (1_000_000, None, None), true);
        state::publish(state, &record_name("start", 1), start.as_bytes()).unwrap();
    };
    recorded(&scratch.held_at(&state));
    launch_data(&mut vars, include_bytes!("fixtures/workload.json"));
    let owner = |vars: &HashMap<String, String>| {
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let mut served = 0;
        let caller = (euid(), (0, &host));
        let exit = owner_as(&var, caller, |exercise, ordinal, (_, loaded), _| {
            served += 1;
            let cold = opened(Opened::Cold);
            assert!(open_published(&exercise.base, ordinal, &cold, &mut put));
            readied(&exercise.base, ordinal, loaded).unwrap();
            0
        });
        (exit, served)
    };
    let names = || {
        let entries = std::fs::read_dir(&state).unwrap();
        let mut names: Vec<_> = entries.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let before = names();
    let (launch, held) = ("KESTRIKE_CELL_LAUNCH", "KESTRIKE_CELL_STATE_ID");
    let identity = vars[held].clone();
    let (device, inode) = identity.split_once(':').unwrap();
    let elsewhere = launch_at(scratch.path()).unwrap().passed()[1].1.clone();
    let formed = |id: &str| Some(format!("{launch}: {id}: 32 lowercase hexadecimal digits"));
    let lone = |unset: &str, set: &str| {
        Some(format!(
            "{unset} is not set: a launch sets it beside {set}, which is set"
        ))
    };
    let (unpaired, unplaced) = (lone(launch, held), lone(held, launch));
    let misformed = |value: &str| {
        let rule = "<device>:<inode>, two whole numbers of digits alone, each at most 18446744073709551615 with no leading zero";
        Some(format!("{held}: {value}: {rule}"))
    };
    type Row<'r> = (&'r str, Option<&'r str>, Option<&'r str>, Option<String>);
    let rows: [Row<'_>; 10] = [
        ("no launch", None, None, None),
        ("an identifier alone", Some(LAUNCH), None, unplaced),
        (
            "a directory identity alone",
            None,
            Some(&identity),
            unpaired,
        ),
        (
            "an identifier of 31 digits",
            Some(&LAUNCH[1..]),
            Some(&identity),
            formed(&LAUNCH[1..]),
        ),
        (
            "an identifier in capitals",
            Some("0123456789ABCDEF0123456789ABCDEF"),
            Some(&identity),
            formed("0123456789ABCDEF0123456789ABCDEF"),
        ),
        (
            "an identity of one number",
            Some(LAUNCH),
            Some(device),
            misformed(device),
        ),
        (
            "an identity with a sign",
            Some(LAUNCH),
            Some(&format!("+{identity}")),
            misformed(&format!("+{identity}")),
        ),
        (
            "an identity with a leading zero",
            Some(LAUNCH),
            Some(&format!("0{identity}")),
            misformed(&format!("0{identity}")),
        ),
        (
            "an identity that is no number",
            Some(LAUNCH),
            Some(&format!("{device}:x{inode}")),
            misformed(&format!("{device}:x{inode}")),
        ),
        (
            "the identity of another directory",
            Some(LAUNCH),
            Some(&elsewhere),
            None,
        ),
    ];
    for (what, id, at, refused) in rows {
        let mut given = vars.clone();
        for (name, value) in [(launch, id), (held, at)] {
            match value {
                Some(value) => given.insert(name.to_owned(), value.to_owned()),
                None => given.remove(name),
            };
        }
        let var = |name: &str| given.get(name).map(std::ffi::OsString::from);
        let read = super::inputs::Reader(&var).launch();
        assert_eq!(read.err(), refused, "{what}: the reader's refusal");
        assert_eq!(owner(&given), (2, 0), "{what}");
        assert_eq!(names(), before, "{what}: the refused owner wrote nothing");
    }
    let aside = scratch.path().join("aside");
    std::fs::rename(&state, &aside).unwrap();
    super::owner_tests::private(&state);
    recorded(&scratch.held_at(&state));
    assert_eq!(owner(&vars), (2, 0), "another directory at the path");
    assert_eq!(names(), before, "the refused owner wrote nothing");
    renew(&scratch, &state, false);
    std::fs::rename(&aside, &state).unwrap();

    assert_eq!(owner(&vars), (0, 1), "the directory start holds");
    let member = format!("\"launch\":\"{LAUNCH}\"");
    for kind in ["open", "ready"] {
        let text = state::read(&state, &record_name(kind, 1)).unwrap();
        let text = text.unwrap_or_else(|| panic!("no {kind} record"));
        assert_eq!(text.matches(&member).count(), 1, "{kind}: {text}");
    }
    let launched = super::inputs::Base {
        launch: launch_at(&state),
        ..base.clone()
    };
    let digest = ready_digest(&state, 1, &launched);
    assert_eq!(digest, Ok(Some(loaded_digest())), "the launch's own reader");
}

#[test]
fn the_owner_refuses_a_workload_whose_parent_changes_between_its_check_and_its_read() {
    on_low_cpus(a_parent_change_on_low_cpus)
}

fn a_parent_change_on_low_cpus() {
    let _quiet = super::binding::spawn_quiet();
    let host = super::binding::Host::system();
    let (scratch, mut vars) = launchable_in(private_scratch());
    let state = scratch.path().join("state");
    let at = |name: &str| scratch.path().join(name);
    let first = include_str!("fixtures/workload.json");
    let second = first.replace("[1, 3]", "[3, 1]");
    std::fs::create_dir(at("other")).unwrap();
    std::fs::write(at("other").join("workload.json"), &second).unwrap();
    launch_data(&mut vars, include_bytes!("fixtures/workload.json"));
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let exercise = Exercise::read(&var).unwrap();
    let shaped = |text: &str| exercise.shaped(text.as_bytes(), None).unwrap();
    assert_ne!(shaped(first).0, shaped(&second).0, "two valid workloads");
    let substituted = || {
        let (inputs, other, aside) = (at("inputs"), at("other"), at("aside"));
        CHECKED.set(Some(Box::new(move || {
            std::fs::rename(&inputs, aside).unwrap();
            std::fs::rename(other, &inputs).unwrap();
        })));
    };
    let restored = || {
        assert!(
            CHECKED.take().is_none(),
            "the parent changed behind the check"
        );
        let read = std::fs::read_to_string(&exercise.workload).unwrap();
        assert_eq!(read, second, "the path names the substituted workload");
        std::fs::rename(at("inputs"), at("other")).unwrap();
        std::fs::rename(at("aside"), at("inputs")).unwrap();
    };
    substituted();
    let refused = Err(format!(
        "KESTRIKE_CELL_WORKLOAD: {}: a path that names the file the walk opened",
        exercise.workload.display()
    ));
    assert_eq!(admitted_workload(&exercise), refused);
    restored();
    let unchanged = admitted_workload(&exercise);
    assert_eq!(
        unchanged,
        Ok(first.as_bytes().to_vec()),
        "a path that stays"
    );

    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    let identity = super::record::identity(&exercise.base, "vol-held", "nvme1n1");
    state::publish(
        &scratch.held_at(&state),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let start = start_record(&exercise.base, 1, BOOT, (1_000_000, None, None), true);
    state::publish(
        &scratch.held_at(&state),
        &record_name("start", 1),
        start.as_bytes(),
    )
    .unwrap();
    let owner = || {
        let mut served = Vec::new();
        let serve = |_: &Exercise, _: u64, (_, loaded): (&str, &str), shape: &_| {
            let mut shape = super::owner::Shape::clone(shape);
            assert!(shape.cpus.take().is_some(), "the served shape holds a pair");
            served.push((loaded.to_owned(), shape));
            0
        };
        let exit = owner_as(&var, (euid(), (0, &host)), serve);
        (exit, served)
    };
    substituted();
    assert_eq!(owner(), (2, Vec::new()), "the owner serves no workload");
    restored();
    let admitted = (super::tools::sha256_of(first.as_bytes()), shaped(first).1);
    assert_eq!(owner(), (0, vec![admitted]), "the checked workload");
}

#[test]
fn the_owner_refuses_a_workload_under_its_state_directory_that_a_parent_swap_hides_from_the_walk() {
    on_low_cpus(a_parent_swap_on_low_cpus)
}

fn a_parent_swap_on_low_cpus() {
    let _quiet = super::binding::spawn_quiet();
    let host = super::binding::Host::system();
    let (scratch, mut vars) = launchable_in(private_scratch());
    let state = scratch.path().join("state");
    let at = |name: &str| scratch.path().join(name);
    let first = include_str!("fixtures/workload.json");
    let second = first.replace("[1, 3]", "[3, 1]");
    std::fs::rename(at("inputs"), at("other")).unwrap();
    std::fs::write(at("other").join("workload.json"), &second).unwrap();
    std::fs::create_dir(state.join("held")).unwrap();
    std::fs::write(state.join("held/workload.json"), first).unwrap();
    std::os::unix::fs::symlink(state.join("held"), at("inputs")).unwrap();
    launch_data(&mut vars, include_bytes!("fixtures/workload.json"));
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let exercise = Exercise::read(&var).unwrap();
    let shaped = |text: &str| exercise.shaped(text.as_bytes(), None).unwrap();
    assert_ne!(shaped(first).0, shaped(&second).0, "two valid workloads");
    let turned = |aside: &str, back: &str| -> Step {
        let (inputs, aside, back) = (at("inputs"), at(aside), at(back));
        Some(Box::new(move || {
            std::fs::rename(&inputs, aside).unwrap();
            std::fs::rename(back, &inputs).unwrap();
        }))
    };
    let swapped = || STEPS.set([turned("aside", "other"), turned("other", "aside")]);
    let restored = || {
        let left = STEPS.take();
        assert!(
            left.iter().all(Option::is_none),
            "the parent was swapped and put back"
        );
        let read = std::fs::read_to_string(&exercise.workload).unwrap();
        assert_eq!(
            read, first,
            "the path names the workload under the state directory"
        );
    };
    let within = Err("KESTRIKE_CELL_WORKLOAD: a path outside the state directory".to_owned());
    assert_eq!(admitted_workload(&exercise), within, "a path that stays");
    swapped();
    let before = SNAPSHOTS.get();
    let refused = Err(format!(
        "KESTRIKE_CELL_WORKLOAD: {}: a path that names the file the walk opened",
        exercise.workload.display()
    ));
    assert_eq!(
        admitted_workload(&exercise),
        refused,
        "the walk entered the outside directory, and the path names another file than it opened"
    );
    assert_eq!(SNAPSHOTS.get(), before, "refused ahead of any read");
    restored();

    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    let identity = super::record::identity(&exercise.base, "vol-held", "nvme1n1");
    state::publish(
        &scratch.held_at(&state),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let start = start_record(&exercise.base, 1, BOOT, (1_000_000, None, None), true);
    state::publish(
        &scratch.held_at(&state),
        &record_name("start", 1),
        start.as_bytes(),
    )
    .unwrap();
    swapped();
    let mut served = 0;
    let exit = owner_as(&var, (euid(), (0, &host)), |_, _, _, _| {
        served += 1;
        0
    });
    assert_eq!((exit, served), (2, 0), "the owner serves no workload");
    assert_eq!(SNAPSHOTS.get(), before, "the owner read no workload");
    restored();
}

#[test]
fn the_owner_s_input_check_refuses_a_thread_that_may_use_one_cpu_alone() {
    use crate::storage::CpuSet;
    let source = include_str!("commands.rs");
    let from = source.find("pub(crate) fn owner_by(").unwrap();
    let body = &source[from..];
    let body = &body[..body.find("\n}\n").unwrap()];
    let read_at = body.find("let pair = cpus()?;").unwrap();
    let held: Vec<&str> = body[read_at..].lines().take(3).map(str::trim).collect();
    let set = [
        "let pair = cpus()?;",
        "startable(&pair)?;",
        "let (word, _, shape) = exercise.kinded(&workload, Some(pair))?;",
    ];
    assert_eq!((&held[..], body.matches("cpus()").count()), (&set[..], 1));
    assert_eq!(body.matches("shape.cpus").count(), 0);
    let entry = "let held = entered_state(&exercise.base.state, owner, launch)?;";
    let entry = body.find(entry).unwrap();
    assert!(
        read_at < entry,
        "the pair is read ahead of the owner's entry"
    );
    let _quiet = super::binding::spawn_quiet();
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    let (scratch, mut vars) = launchable_in(private_scratch());
    let state = scratch.path().join("state");
    launch_data(&mut vars, include_bytes!("fixtures/workload.json"));
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let base = super::inputs::Reader(&var).base().unwrap();
    let identity = super::record::identity(&base, "vol-held", "nvme1n1");
    state::publish(
        &scratch.held_at(&state),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let start = start_record(&base, 1, BOOT, (1_000_000, None, None), true);
    state::publish(
        &scratch.held_at(&state),
        &record_name("start", 1),
        start.as_bytes(),
    )
    .unwrap();
    let owner = || {
        let mut pairs = Vec::new();
        let exit = owner_as(&var, (euid(), (0, &host)), |_, _, _, shape| {
            pairs.push(shape.cpus.map(|pair| (pair, of_this_thread(&pair))));
            0
        });
        (exit, pairs)
    };
    let lone = || {
        let lowest: Vec<usize> = CpuSet::current().unwrap().cpus().take(1).collect();
        let mask = CpuSet::from_cpus(&lowest).unwrap();
        mask.apply_current().unwrap();
        (super::owner::cpus(), owner())
    };
    let (read, refused) = std::thread::scope(|scope| scope.spawn(lone).join()).unwrap();
    let why = read.unwrap_err();
    let alone = "recovery-cpus: the thread may use the owner's CPU ";
    assert!(why.starts_with(alone), "{why}");
    assert_eq!(refused, (2, Vec::new()), "one CPU serves nothing");
    let (exit, pairs) = match on_two_low_cpus(owner) {
        Ok(ran) => ran,
        Err(premise) => {
            eprintln!("skipped: the control arm: {premise}");
            return;
        }
    };
    assert_eq!(exit, 0, "the same inputs on the low CPUs");
    let [Some((pair, of_its_thread))] = pairs[..] else {
        panic!("the served shape holds the pair the read returned: {pairs:?}");
    };
    assert!(
        of_its_thread,
        "the served pair's owner is a CPU of the serving thread's mask and its recovery the mask's other CPUs: {pair:?}"
    );
    assert!(!pair.recovery().is_empty(), "{pair:?}");
}

/// The owner reports `recovery-cpus` before comparing a well-formed `KESTRIKE_CELL_STATE_ID` with the state directory if the affinity read fails or the mask permits only one CPU. With two permitted CPUs, the owner serves valid inputs and reports `KESTRIKE_CELL_STATE_ID` if the ID identifies another directory.
#[test]
fn the_owner_s_input_check_refuses_a_failed_read_of_the_thread_s_affinity_with_exit_2() {
    const ROW: &str = "KESTRIKE_CELL_CASE_UNREAD_OWNER";
    const PLANTED: &str = "failed-skip";
    const UNRECORDED: &str = "unrecorded";
    let limit = std::time::Duration::from_secs(CHILD_LIMIT_S);
    if let Err(premise) = super::tools_tests::filter_premise(limit) {
        eprintln!("skipped: {premise}");
        return;
    }
    let quiet = super::binding::spawn_quiet();
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's rows need the host's PID namespace");
        return;
    }
    if let Some(row) = std::env::var_os(ROW) {
        use std::os::unix::fs::MetadataExt;
        let row = row.into_string().unwrap();
        let (flags, ended) = row.split_once(':').unwrap();
        if flags == PLANTED {
            let text = "skipped: this row's child fails behind its skip text";
            super::owner_tests::put(&Path::new(ended).join("ended"), text.as_bytes()).unwrap();
            panic!("{text}");
        }
        if flags == UNRECORDED {
            return;
        }
        let (scratch, mut vars) = launchable_in(private_scratch());
        let state = scratch.path().join("state");
        launch_data(&mut vars, include_bytes!("fixtures/workload.json"));
        let given = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let base = super::inputs::Reader(&given).base().unwrap();
        let identity = super::record::identity(&base, "vol-held", "nvme1n1");
        state::publish(&state, super::record::IDENTITY, identity.as_bytes()).unwrap();
        let start = start_record(&base, 1, BOOT, (1_000_000, None, None), true);
        state::publish(&state, &record_name("start", 1), start.as_bytes()).unwrap();
        if flags.ends_with('1') {
            let other = std::fs::metadata(scratch.path()).unwrap();
            let other = format!("{}:{}", other.dev(), other.ino());
            vars.insert("KESTRIKE_CELL_STATE_ID".to_owned(), other);
        }
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let stood = tree(&state);
        let owner = || {
            let answer = match flags.as_bytes()[0] {
                b'1' => super::measure_tests::unread_affinity(),
                b'2' => {
                    use crate::storage::CpuSet;
                    let lowest: Vec<usize> = CpuSet::current().unwrap().cpus().take(1).collect();
                    let mask = CpuSet::from_cpus(&lowest).unwrap();
                    mask.apply_current().unwrap();
                    None
                }
                _ => None,
            };
            let mut served = 0;
            let exit = owner_as(&var, (euid(), (0, &host)), |_, _, _, _| {
                served += 1;
                0
            });
            format!("{answer:?} {exit} {served}")
        };
        let ran = on_two_low_cpus(owner).unwrap_or_else(|premise| format!("skipped: {premise}"));
        let kept = tree(&state) == stood;
        let text = format!("{ran} {kept}");
        super::owner_tests::put(&Path::new(ended).join("ended"), text.as_bytes()).unwrap();
        return;
    }
    drop(quiet);
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "the_owner_s_input_check_refuses_a_failed_read_of_the_thread_s_affinity_with_exit_2",
    );
    let unread = "cell: recovery-cpus: the read of the thread's permitted CPUs: InvalidInput";
    let lowest = crate::storage::CpuSet::current().unwrap().cpus().next();
    let lowest = lowest.unwrap();
    let alone = format!("cell: recovery-cpus: the thread may use the owner's CPU {lowest} alone");
    let other = "cell: KESTRIKE_CELL_STATE_ID: the state directory is not the one start holds";
    let einval = format!("{:?} 2 0 true", Some(libc::EINVAL));
    let rows = [
        ("00", None, "None 0 1 "),
        ("10", Some(unread), einval.as_str()),
        ("20", Some(alone.as_str()), "None 2 0 true"),
        ("01", Some(other), "None 2 0 true"),
        ("11", Some(unread), einval.as_str()),
        ("21", Some(alone.as_str()), "None 2 0 true"),
    ];
    let told = |flags: &str| {
        let dir = scratch.path().join(flags);
        std::fs::create_dir(&dir).unwrap();
        let said = dir.join("stderr");
        let status = child_of(case, |child| {
            let stream = std::fs::File::create_new(&said).unwrap();
            let row = format!("{flags}:{}", dir.display());
            child.env(ROW, row).stderr(stream);
        });
        let said = std::fs::read_to_string(&said).unwrap();
        let read = std::fs::read_to_string(dir.join("ended"));
        if !status.success() {
            let read = read.unwrap_or_default();
            return Err(format!("{flags}: {status}: {read:?}\n{said}"));
        }
        let read = read.map_err(|error| format!("{flags}: the child's record: {error}\n{said}"))?;
        Ok((read, said))
    };
    // A row's `skipped: ` text is a skip only when the row's child exits successfully.
    let failed = told(PLANTED).unwrap_err();
    let behind_its_skip_text = format!("{PLANTED}: exit status: 101: \"skipped: ");
    assert!(failed.starts_with(&behind_its_skip_text), "{failed}");
    let unrecorded = told(UNRECORDED).expect_err("a child that records nothing fails its row");
    let named = unrecorded.starts_with("unrecorded: the child's record: ");
    assert!(named, "{unrecorded}");
    for (flags, first, ended) in rows {
        let (read, said) = told(flags).unwrap_or_else(|failed| panic!("{failed}"));
        if read.starts_with("skipped: ") {
            eprintln!("{read}");
            return;
        }
        assert!(read.starts_with(ended), "{flags}: {read:?}\n{said}");
        let told = match first {
            Some(_) => said.lines().next(),
            None => said.lines().find(|line| line.starts_with("cell: ")),
        };
        assert_eq!(told, first, "{flags}: the owner's own line\n{said}");
    }
}

/// `chosen` admits the digest `start` passed where it equals the digest of the bytes the owner admitted. An unset
/// value and each malformed one are refused with the variable's name, and a well-formed digest of other bytes with
/// the name and the reason.
#[test]
fn the_owner_s_digest_check_names_its_variable_for_an_unset_a_malformed_and_another_value() {
    use std::os::unix::ffi::OsStringExt;
    const NAME: &str = "KESTRIKE_CELL_WORKLOAD_SHA256";
    let loaded = loaded_digest();
    let held = |value: Option<&[u8]>| {
        let var = |asked: &str| {
            assert_eq!(asked, NAME, "the check reads its own variable alone");
            value.map(|value| std::ffi::OsString::from_vec(value.to_vec()))
        };
        chosen(&var, 1, &loaded)
    };
    assert_eq!(held(Some(loaded.as_bytes())), Ok(()), "start's own digest");
    let upper = loaded.to_ascii_uppercase();
    assert_ne!(upper, loaded, "the digest holds a letter");
    let lettered = loaded.replacen(|digit: char| digit.is_ascii_digit(), "g", 1);
    let rows = [
        (None, "unset"),
        (Some(String::new()), "empty"),
        (Some(upper), "upper-case digits"),
        (Some(loaded[..63].to_owned()), "one digit short"),
        (Some(format!("{loaded}0")), "one digit long"),
        (Some(format!("{loaded}\n")), "a line feed behind the digits"),
        (Some(format!(" {}", &loaded[1..])), "a space among 64 bytes"),
        (Some(lettered), "a letter past f among 64 bytes"),
    ];
    for (value, row) in rows {
        let refused = held(value.as_ref().map(|value| value.as_bytes()));
        let worded = match &value {
            None => format!("{NAME} is not set"),
            Some(value) => {
                let shown = value.replace('\n', "\\n");
                format!("{NAME}: {shown}: 64 lowercase hexadecimal digits")
            }
        };
        assert_eq!(refused, Err(worded), "{row}");
    }
    let mut torn = loaded.clone().into_bytes();
    torn[0] = 0xff;
    let lossy = format!("{NAME}: \u{fffd}{}: a value in UTF-8", &loaded[1..]);
    assert_eq!(held(Some(&torn)), Err(lossy), "no UTF-8 text");
    let other = changed_digest();
    let another =
        format!("{NAME}: the owner of start 1 admitted another workload than start chose it by");
    assert_eq!(held(Some(other.as_bytes())), Err(another));
}

#[test]
fn the_owner_s_image_check_names_its_variable_for_an_unset_a_malformed_and_another_value() {
    use super::commands::same_image;
    const NAME: &str = "KESTRIKE_CELL_IMAGE_SHA256";
    let own = super::tools::built().unwrap();
    let held = |value: Option<&str>| {
        let var = |asked: &str| {
            assert_eq!(asked, NAME, "the check reads its own variable alone");
            value.map(std::ffi::OsString::from)
        };
        same_image(&var, 1, super::tools::built)
    };
    assert_eq!(held(Some(&own)), Ok(()), "start's own executable");
    let upper = own.to_ascii_uppercase();
    assert_ne!(upper, own, "the digest holds a letter");
    let rows = [
        (None, "unset"),
        (Some(String::new()), "empty"),
        (Some(upper), "upper-case digits"),
        (Some(own[..63].to_owned()), "one digit short"),
        (Some(format!("{own}0")), "one digit long"),
        (Some(format!("{own}\n")), "a line feed behind the digits"),
    ];
    for (value, row) in rows {
        let worded = match &value {
            None => format!("{NAME} is not set"),
            Some(value) => {
                let shown = value.replace('\n', "\\n");
                format!("{NAME}: {shown}: 64 lowercase hexadecimal digits")
            }
        };
        assert_eq!(held(value.as_deref()), Err(worded), "{row}");
    }
    let other = loaded_digest();
    assert_ne!(other, own);
    let another = |ordinal: u64| {
        let why = "runs another executable than start ran from";
        Err(format!("{NAME}: the owner of start {ordinal} {why}"))
    };
    assert_eq!(
        held(Some(&other)),
        another(1),
        "another file's digest in the variable"
    );
    let var = |_: &str| Some(std::ffi::OsString::from(&own));
    let replaced = same_image(&var, 4, || Ok(other.clone()));
    assert_eq!(
        replaced,
        another(4),
        "a file replaced at the path behind start's read"
    );
    let unread = same_image(&var, 4, || Err(std::io::ErrorKind::PermissionDenied.into()));
    let named = format!("{NAME}: the owner's image: PermissionDenied");
    assert_eq!(unread, Err(named));
}

#[test]
fn the_owner_refuses_another_executable_than_start_ran_from_ahead_of_its_workload_and_its_entry() {
    let source = include_str!("commands.rs");
    let (_, body) = source.split_once("\npub(crate) fn owner_by(").unwrap();
    let (body, _) = body.split_once("\n}\n").unwrap();
    let body = crate::oracle::guard_tests::tokens(body).concat();
    let order = [
        "exercise.base.launch=Reader(var).launch()?;",
        "same_image(var,ordinal,super::tools::built)?;",
        "letworkload=admitted_workload(&exercise)?;",
        "letheld=entered_state(&exercise.base.state,owner,launch)?;",
        "letbinder=kind(binder(&exercise.base),Some(&word))?;",
        "started(&exercise.base.state,ordinal,&exercise.base)?;",
    ];
    let places: Vec<usize> = (order.iter())
        .map(|step| {
            assert_eq!(body.matches(step).count(), 1, "{step}: {body}");
            body.find(step).unwrap()
        })
        .collect();
    assert!(places.is_sorted(), "{places:?}: {body}");

    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        println!("not run: the owner's guards need the host's PID namespace");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let (scratch, mut vars) = launchable_in(private_scratch());
    let state = scratch.path().join("state");
    launch_data(&mut vars, include_bytes!("fixtures/workload.json"));
    let own = vars["KESTRIKE_CELL_IMAGE_SHA256"].clone();
    assert_eq!(own, super::tools::built().unwrap());
    let stood = tree(&state);
    for (value, row) in [(Some(loaded_digest()), "another digest"), (None, "unset")] {
        match value {
            Some(value) => vars.insert("KESTRIKE_CELL_IMAGE_SHA256".to_owned(), value),
            None => vars.remove("KESTRIKE_CELL_IMAGE_SHA256"),
        };
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let mut served = 0;
        let exit = owner_as(&var, (euid(), (0, &host)), |_, _, _, _| {
            served += 1;
            0
        });
        assert_eq!((exit, served), (2, 0), "{row}: the owner serves nothing");
        assert_eq!(
            tree(&state),
            stood,
            "{row}: the state directory as it stood"
        );
    }
}

/// The fixture workload and a second valid one of its kind and capacity. The second's larger class gives its shape
/// a longer metadata prefix, so an open for it finds the first's owner file misplaced and removes the file ahead of
/// its cold attach.
fn of_one_kind_and_capacity() -> (&'static str, String) {
    let first = include_str!("fixtures/workload.json");
    let second = first.replace("[4096, 200000]", "[4096, 1000000]").replace(
        "\"large_object_bytes\": 200000",
        "\"large_object_bytes\": 1000000",
    );
    (first, second)
}

/// `start` chooses its owner by the first of two valid workloads of one kind and capacity, and passes that
/// snapshot's digest as launch data. An owner that reads the second exits 2 ahead of its entry: its kind's factory
/// and its serve are not reached, the state directory with the standing owner file is as it stood, and the medium
/// holds the bytes it held. So does an owner whose launch data holds no digest or a malformed one. An owner that
/// reads the workload `start` chose reaches its serve, whose open is warm over the standing owner file.
#[test]
fn the_owner_refuses_another_workload_than_start_chose_it_by_ahead_of_its_entry_and_any_device_act()
{
    let source = include_str!("commands.rs");
    let (_, body) = source.split_once("\npub(crate) fn owner_by(").unwrap();
    let (body, _) = body.split_once("\n}\n").unwrap();
    let body = crate::oracle::guard_tests::tokens(body).concat();
    let order = [
        "letworkload=admitted_workload(&exercise)?;",
        "letloaded=sha256_of(&workload);",
        "chosen(var,ordinal,&loaded)?;",
        "let(word,_,shape)=exercise.kinded(&workload,Some(pair))?;",
        "letbinder=kind(binder(&exercise.base),Some(&word))?;",
    ];
    let places: Vec<usize> = (order.iter())
        .map(|step| {
            assert_eq!(body.matches(step).count(), 1, "{step}: {body}");
            body.find(step).unwrap()
        })
        .collect();
    assert!(places.is_sorted(), "{places:?}: {body}");
    on_low_cpus(the_owner_s_digest_check_on_low_cpus)
}

fn the_owner_s_digest_check_on_low_cpus() {
    use super::binding::{Binder, Host};
    use super::commands::{Owner, owner_by, start_by, submitted};
    use super::inputs::Base;
    use super::owner::{Shape, Storages, clean_stop, open, stop};
    use crate::storage::test_platform::TestPlatform;
    const NAME: &str = "KESTRIKE_CELL_WORKLOAD_SHA256";
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: start's and the owner's guards need the host's PID namespace");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let (scratch, mut vars) = launchable_in(private_scratch());
    vars.insert("KESTRIKE_CELL_KEYS".to_owned(), KEYS.to_string());
    let state = scratch.path().join("state");
    let path = scratch.path().join("inputs/workload.json");
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let exercise = Exercise::read(&var).unwrap();
    let (first, second) = of_one_kind_and_capacity();
    let kinded = |text: &str| {
        let (word, _, shape) = exercise.kinded(text.as_bytes(), None).unwrap();
        (word, shape)
    };
    // The medium is a simulated disk of 64 MiB, so each open takes the admitted workload's keys and classes at
    // that capacity.
    let scaled = |shape: &Shape| Shape {
        bytes: 64 << 20,
        cpus: None,
        ..shape.clone()
    };
    let ((word, shape), (other_word, other)) = (kinded(first), kinded(&second));
    assert_eq!(
        (&word, shape.bytes),
        (&other_word, other.bytes),
        "one kind and capacity"
    );
    let prefix = |shape: &Shape| scaled(shape).prefix().unwrap();
    assert_ne!(prefix(&shape), prefix(&other), "two metadata prefixes");
    let digest = |text: &str| super::tools::sha256_of(text.as_bytes());

    let arena = scaled(&other).arena(TestPlatform::heap(4096));
    let mut rig = super::sim::Sim::new(&arena, scaled(&shape).bytes);
    rig.run.clone_from(&exercise.base.run);
    rig.cycle = exercise.base.cycle;
    let identity = super::record::identity(&exercise.base, &rig.serial, "nvme1n1");
    state::publish(
        &scratch.held_at(&state),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let start = start_record(&exercise.base, 1, BOOT, (1_000_000, None, None), true);
    state::publish(
        &scratch.held_at(&state),
        &record_name("start", 1),
        start.as_bytes(),
    )
    .unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, &state, &scaled(&shape), &storages, &mut || Ok(()));
    assert_eq!(record.open, Opened::Cold, "{record:?}");
    clean_stop(&mut rig, tenure.unwrap(), &mut || Ok(())).unwrap();
    assert!(state.join(state::OWNER).is_file(), "a standing owner file");
    let (media, rig) = (std::rc::Rc::clone(&rig.media), std::cell::RefCell::new(rig));
    let stood = (tree(&state), media.borrow().clone());

    let made = std::cell::Cell::new(0);
    let opens = std::cell::RefCell::new(Vec::new());
    // While set, the owner's read of its digest variable, which follows its workload read, writes the second
    // workload at the path.
    let replaced = std::cell::Cell::new(false);
    let owner = |env: &HashMap<String, String>| {
        let var = |name: &str| {
            if name == NAME && replaced.take() {
                std::fs::write(&path, &second).unwrap();
            }
            env.get(name).map(std::ffi::OsString::from)
        };
        let kind = |binder: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
            made.set(made.get() + 1);
            Ok(Box::new(binder))
        };
        let caller = (euid(), (0, &host));
        owner_by(&var, caller, &kind, |_, (_, (_, loaded), shape), _| {
            let rig = &mut *rig.borrow_mut();
            let storages = Storages::default();
            let (record, tenure) = open(rig, &state, &scaled(shape), &storages, &mut || Ok(()));
            let of = match loaded == digest(first) {
                true => "the workload start chose",
                false => "another workload than start chose",
            };
            opens
                .borrow_mut()
                .push((of, record.open, record.reason_code));
            if let Some(tenure) = tenure {
                stop(rig, tenure).unwrap();
            }
            0
        })
    };
    let ebs = |binder: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        Ok(Box::new(binder))
    };
    // `start` reads the first workload, and the owner's read finds `read` under launch data that `passed` changed.
    let started_beside =
        |manager: &[(&str, &str)], read: &str, passed: &dyn Fn(&mut HashMap<String, String>)| {
            std::fs::write(&path, first).unwrap();
            let (made_before, opened_before) = (made.get(), opens.borrow().len());
            let exit = start_by(
                &var,
                (euid(), (0, &host)),
                &ebs,
                |_| Counted(0),
                |exercise, _, _, _, binder, workload_sha256| {
                    assert_eq!(workload_sha256, digest(first), "start's snapshot");
                    let launch = launch_at(&exercise.base.state);
                    let base = Base {
                        launch: Some(launch.expect("the directory start holds")),
                        ..exercise.base.clone()
                    };
                    let unstarted = || Err(Unlaunched::Unstarted("no unit".to_owned()));
                    let mut units = Recording::new(&unstarted);
                    let given = (&base, 1, EXECUTABLE, workload_sha256);
                    let write_open = |opened: Result<_, String>| Err(opened.err());
                    let clock = || Some(0);
                    let unopened =
                        submitted(&var, binder, given, &mut units, &clock, write_open, |_| {
                            true
                        });
                    assert_eq!(unopened, Err(vec!["no unit".to_owned()]));
                    let words = lane(&units.ran, binder.case());
                    let mut env = unit_environment(&words, manager);
                    passed(&mut env);
                    std::fs::write(&path, read).unwrap();
                    owner(&env)
                },
            );
            let opened = opens.borrow()[opened_before..].to_vec();
            let unchanged = (tree(&state) == stood.0, *media.borrow() == stood.1);
            (exit, made.get() - made_before, opened, unchanged)
        };
    let started = |read: &str, passed: &dyn Fn(&mut HashMap<String, String>)| {
        started_beside(&[], read, passed)
    };
    let refused = (2, 0, Vec::new(), (true, true));
    assert_eq!(
        started(&second, &|_| ()),
        refused,
        "an owner that reads another workload than start chose it by: its exit, its kind's factory calls, its \
         opens, and whether the state directory and the medium stand unchanged"
    );
    assert_eq!(
        started(first, &|env| drop(env.remove(NAME))),
        refused,
        "no digest"
    );
    let chosen = digest(first);
    let malformed = [
        String::new(),
        chosen.to_ascii_uppercase(),
        chosen[..63].to_owned(),
        format!("{chosen}0"),
        format!("{chosen}\n"),
    ];
    for value in malformed {
        let passed =
            |env: &mut HashMap<String, String>| drop(env.insert(NAME.to_owned(), value.clone()));
        assert_eq!(
            started(first, &passed),
            refused,
            "a malformed digest: {value:?}"
        );
    }
    replaced.set(true);
    let (exit, factories, opened, _) = started(first, &|_| ());
    assert_eq!(
        (exit, factories, opened),
        (
            0,
            1,
            vec![("the workload start chose", Opened::Warm, "Open".to_owned())]
        ),
        "equal digests: the owner serves the bytes it checked"
    );
    assert!(!replaced.get(), "the owner read its digest variable");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        second,
        "the path holds the second workload behind the owner's check"
    );
    let stray = [("KESTRIKE_CELL_ARM", "neither")];
    let (exit, factories, opened, _) = started_beside(&stray, first, &|_| ());
    assert_eq!(
        (exit, factories, opened.len()),
        (0, 1, 1),
        "the owner starts beside a stray arm in the service manager's environment"
    );
}

fn unit_environment(words: &[String], manager: &[(&str, &str)]) -> HashMap<String, String> {
    let managed = manager
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()));
    let mut env: HashMap<String, String> = managed.collect();
    let set = |word: &String| {
        let (name, value) = word.strip_prefix("--setenv=")?.split_once('=')?;
        Some((name.to_owned(), value.to_owned()))
    };
    env.extend(words.iter().filter_map(set));
    for word in words {
        if let Some(name) = word.strip_prefix("--property=UnsetEnvironment=") {
            env.remove(name);
        }
    }
    env
}

const UNIT: &str = "made-run-1-4-1";

fn identified(dir: &Path) {
    let line = super::record::identity(&base(dir), "vol-held", "nvme1n1");
    state::publish(dir, super::record::IDENTITY, line.as_bytes()).unwrap();
}

fn stepping(step: u64) -> impl FnMut() -> Option<u64> {
    let mut now = 0;
    move || {
        now += step;
        Some(now)
    }
}

/// `Gone` lists one unit at its first census and answers that unit's stop request with `Stopped::Absent`.
struct Gone(u32);

impl Units for Gone {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        self.0 += 1;
        let live = Live {
            unit: UNIT.to_owned(),
            state: Some("active".to_owned()),
            named: true,
        };
        Ok(Vec::from_iter((self.0 == 1).then_some(live)))
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<Stopped, String> {
        Ok(Stopped::Absent)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

/// For an absent, a truncated and a foreign identity record, `stop_run` ends the cycle's unit and calls no release.
/// It returns 1 where it ended a unit or the unit outlived its window, and 2 where it ended none.
#[test]
fn stop_behind_a_refused_identity_record_ends_the_cycle_s_units_and_releases_nothing() {
    let custodies = [(Some(BOOT), false), (None, true), (None, false)];
    for (fault, custody) in ["absent", "truncated", "foreign"]
        .into_iter()
        .flat_map(|fault| custodies.map(|custody| (fault, custody)))
    {
        for (live, lingering, exit) in [(true, 0, 1), (false, 3, 2), (true, u32::MAX, 1)] {
            let scratch = Scratch::new();
            let base = base(scratch.path());
            let written = match fault {
                "truncated" => Some("{".to_owned()),
                "foreign" => {
                    let later = super::inputs::Base {
                        cycle: base.cycle + 1,
                        ..base.clone()
                    };
                    Some(super::record::identity(&later, "vol-held", "nvme1n1"))
                }
                _ => None,
            };
            if let Some(written) = written {
                state::publish(
                    &scratch.anchored(),
                    super::record::IDENTITY,
                    written.as_bytes(),
                )
                .unwrap();
            }
            let mut units = Fake {
                live: Vec::from_iter(live.then(|| UNIT.to_owned())),
                stopped: Vec::new(),
                lingering,
            };
            let step = if lingering == u32::MAX { 20_000_000 } else { 1 };
            let mut released = false;
            let release = |_: &str, _| {
                released = true;
                (true, None)
            };
            let row = format!("{fault}, live {live}, lingering {lingering}, {custody:?}");
            let got = stop_run(
                &base,
                &directory_held(&base.state),
                &mut units,
                &mut stepping(step),
                || Ok(release),
                custody,
            );
            assert_eq!(got, exit, "{row}");
            assert_eq!(units.stopped.len(), usize::from(live), "{row}");
            assert!(live || units.lingering < 3, "{row}: stop lists the units");
            assert!(!released, "{row}");
        }
    }
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let mut gone = Gone(0);
    let exit = stop_run(
        &base,
        &directory_held(&base.state),
        &mut gone,
        &mut counting(),
        || Ok(|_: &str, _: u64| (true, None)),
        (Some(BOOT), false),
    );
    assert_eq!((exit, gone.0), (2, 2), "a unit gone at its stop request");
    super::measure::mark(dir, "no boot's id").unwrap();
    let mut units = Fake {
        live: Vec::new(),
        stopped: Vec::new(),
        lingering: 0,
    };
    let exit = stop_run(
        &base,
        &directory_held(&base.state),
        &mut units,
        &mut counting(),
        || Ok(|_: &str, _: u64| (true, None)),
        (Some(BOOT), false),
    );
    assert_eq!(exit, 1, "a custody mark holds the exit at 1");
}

/// If a start holds the lifecycle lock through the wait window, `stop_run` returns 1 and leaves the units and
/// custody unchanged. After the start frees the lock, the next `stop_run` stops the live unit.
#[test]
fn stop_beside_a_start_that_keeps_its_lock_ends_no_unit_and_releases_nothing() {
    for (live, identity) in [(false, true), (true, true), (true, false)] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        if identity {
            identified(&scratch.anchored());
        }
        let mut units = Starting::beside(dir, true);
        units.live = live;
        let mut read = 0_u32;
        let mut released = false;
        let release = |_: &str, _| {
            released = true;
            (true, None)
        };
        let own = || {
            read += 1;
            Ok(release)
        };
        let exit = stop_run(
            &base,
            &directory_held(&base.state),
            &mut units,
            &mut stepping(10_000_000),
            own,
            (Some(BOOT), false),
        );
        let row = format!("live {live}, identity {identity}");
        let ended = (exit, read, units.census, units.stopped.len(), released);
        assert_eq!(ended, (1, 0, 0, 0, false), "{row}");
        let late = super::commands::alone(&base, &mut stepping(10_000_000)).unwrap_err();
        let told = "ended no unit; while a command keeps that lock, each stop ends here";
        assert!(late.contains(told), "{row}: {late}");
        units.held.borrow_mut().take();
        let read = units.read.clone();
        let own = || {
            read.set(true);
            Ok(|_: &str, _: u64| (true, None))
        };
        stop_run(
            &base,
            &directory_held(&base.state),
            &mut units,
            &mut stepping(1),
            own,
            (Some(BOOT), false),
        );
        let ended = units.stopped.len();
        assert_eq!(ended, usize::from(live), "{row}: the holder has ended");
    }
}

/// `held` represents the start's ownership of the lifecycle lock of `dir`. `active` and `stop` require the kind's
/// read to have run and `stop_run` to hold the lifecycle lock.
struct Starting {
    held: std::rc::Rc<std::cell::RefCell<Option<std::fs::File>>>,
    dir: std::path::PathBuf,
    read: std::rc::Rc<std::cell::Cell<bool>>,
    live: bool,
    census: u32,
    stopped: Vec<String>,
}

impl Starting {
    fn beside(dir: &Path, starting: bool) -> Self {
        let held = starting.then(|| lifecycle(dir).unwrap());
        Self {
            held: std::rc::Rc::new(std::cell::RefCell::new(held)),
            dir: dir.to_owned(),
            read: std::rc::Rc::default(),
            live: starting,
            census: 0,
            stopped: Vec::new(),
        }
    }

    fn locked_by_stop(&self) -> bool {
        let second = lifecycle(&self.dir).map(drop).map_err(|error| error.kind());
        self.held.borrow().is_none() && second == Err(std::io::ErrorKind::WouldBlock)
    }
}

impl Units for Starting {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        assert!(self.read.get(), "the kind's read precedes a listing");
        assert!(self.locked_by_stop(), "stop lists the units under its lock");
        self.census += 1;
        let live = Live {
            unit: UNIT.to_owned(),
            state: Some("active".to_owned()),
            named: true,
        };
        let shown = self.live && self.stopped.is_empty();
        Ok(Vec::from_iter(shown.then_some(live)))
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        assert!(self.read.get(), "the kind's read precedes a unit's stop");
        assert!(self.locked_by_stop(), "stop ends a unit under its lock");
        self.stopped.push(unit.to_owned());
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn stop_takes_the_lifecycle_lock_behind_the_start_and_releases_under_it() {
    let _quiet = super::binding::spawn_quiet();
    let rows = [(true, false, 1), (true, true, 0), (false, false, 0)];
    for (starting, clean, exit) in rows {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        identified(&scratch.anchored());
        if clean {
            started(&scratch.anchored(), 1);
            let open = open_record(&base, 1, &opened(Opened::Warm));
            state::publish(
                &scratch.anchored(),
                &record_name("open", 1),
                open.as_bytes(),
            )
            .unwrap();
            let end = end_record(&base, 1, Ended::Clean);
            state::publish(&scratch.anchored(), &record_name("end", 1), end.as_bytes()).unwrap();
        }
        let mut units = Starting::beside(dir, starting);
        let mut released = Vec::new();
        let release = |serial: &str, _| {
            let second = lifecycle(dir).map(drop).map_err(|error| error.kind());
            released.push((serial.to_owned(), second));
            (true, None)
        };
        let row = format!("starting {starting}, clean {clean}");
        let held = units.held.clone();
        let mut readings = 0_u64;
        let mut clock = || {
            readings += 1;
            if readings == 4 {
                held.borrow_mut().take();
            }
            Some(readings)
        };
        let (start, read) = (units.held.clone(), units.read.clone());
        let own = || {
            let second = lifecycle(dir).map(drop).map_err(|error| error.kind());
            let locked = start.borrow().is_none() && second == Err(std::io::ErrorKind::WouldBlock);
            assert!(locked, "{row}: the kind's read runs under stop's lock");
            read.set(true);
            Ok(release)
        };
        let got = stop_run(
            &base,
            &directory_held(&base.state),
            &mut units,
            &mut clock,
            own,
            (Some(BOOT), false),
        );
        assert_eq!(got, exit, "{row}");
        assert_eq!(units.stopped.len(), usize::from(starting), "{row}");
        assert!(units.census > 0, "{row}: stop lists the units");
        let held = ("vol-held".to_owned(), Err(std::io::ErrorKind::WouldBlock));
        assert_eq!(released, [held], "{row}: one release under the lock");
        assert!(lifecycle(dir).is_ok(), "{row}: stop frees the lock");
    }
}

/// `shaped` and `patterned` take the bytes of one `snapshot`: behind a change of the workload file, the pattern and
/// the record's digest are the snapshot's.
#[test]
fn the_pattern_and_its_records_digest_come_from_one_snapshot_of_the_workload() {
    let cell = Cell::new(Opened::Warm);
    let first = cell.exercise.snapshot().unwrap();
    let (pattern, _) = cell.exercise.shaped(&first, None).unwrap();
    let other = include_str!("fixtures/workload.json").replace("[1, 3]", "[3, 1]");
    std::fs::write(&cell.exercise.workload, &other).unwrap();
    assert_eq!(cell.exercise.shaped(&first, None).unwrap().0, pattern);
    assert_ne!(cell.exercise.loaded().unwrap().0, pattern);
    let (record, standing) = patterned(&cell.exercise, &first).unwrap();
    assert!(!standing);
    assert!(record.contains(&super::tools::sha256_of(&first)));
    assert!(!record.contains(&super::tools::sha256_of(other.as_bytes())));
}

/// While another thread swaps the workload file between two versions, only one of which matches the ready record,
/// each `filled` call either publishes the parsed workload's SHA-256 in `cell-pattern` or exits 2 before invoking
/// the connection callback.
#[test]
fn fill_beside_a_changing_workload_file_records_the_digest_of_the_workload_it_parsed() {
    let first = include_str!("fixtures/workload.json").to_owned();
    let second = first.replace("[1, 3]", "[3, 1]");
    let cell = Cell::new(Opened::Warm);
    let path = cell.exercise.workload.clone();
    let root = path.parent().unwrap().to_owned();
    let pattern_of = |text: &str| {
        let mut exercise = cell.exercise.clone();
        exercise.workload = root.join("probe.json");
        std::fs::write(&exercise.workload, text).unwrap();
        exercise.loaded().unwrap().0
    };
    let patterns = (pattern_of(&first), pattern_of(&second));
    assert_ne!(patterns.0, patterns.1);
    let digest = |text: &str| super::tools::sha256_of(text.as_bytes());
    let digests = (digest(&first), digest(&second));
    let (begun, done) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let swapper = {
        let (begun, done, held) = (begun.clone(), done.clone(), root.join("swap.json"));
        std::thread::spawn(move || {
            let mut turn = true;
            while !done.load(Ordering::Relaxed) {
                if !begun.load(Ordering::Relaxed) {
                    std::thread::yield_now();
                    continue;
                }
                turn = !turn;
                std::fs::write(&held, if turn { &first } else { &second }).unwrap();
                std::fs::rename(&held, &path).unwrap();
            }
        })
    };
    let (mut compared, mut refused, mut mismatched) = (0, 0, 0);
    for _ in 0..300 {
        let _ = std::fs::remove_file(cell.dir().join("cell-pattern"));
        let _ = std::fs::remove_file(cell.dir().join(LEDGER));
        let mut mem = Mem {
            granted: 0,
            ..Mem::new()
        };
        let mut parsed = None;
        let exit = filled(
            &cell.exercise,
            |_: &Exercise, pattern: &Pattern, _: &Opening| {
                parsed = Some(pattern.clone());
                Ok::<_, String>(&mut mem)
            },
        );
        let record = state::read(cell.dir(), "cell-pattern").unwrap();
        if let (Some(pattern), Some(record)) = (&parsed, &record) {
            compared += 1;
            let parsed = match *pattern == patterns.0 {
                true => &digests.0,
                false => &digests.1,
            };
            let value: Value = serde_json::from_str(record).unwrap();
            mismatched += u32::from(value["workload_sha256"] != parsed.as_str());
        }
        refused += u32::from((exit, parsed, record) == (2, None, None));
        if !begun.swap(true, Ordering::Relaxed) {
            assert_eq!(
                (compared, refused),
                (1, 0),
                "the fill ahead of the first swap"
            );
        }
    }
    done.store(true, Ordering::Relaxed);
    swapper.join().unwrap();
    assert_eq!((compared + refused, mismatched), (300, 0));
}

#[test]
fn a_stop_past_the_scan_budget_ends_the_cycle_s_units_and_releases_the_device_and_then_exits_1() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    identified(&scratch.anchored());
    let held = std::fs::read_dir(dir).unwrap().count();
    for entry in held..=super::exercise::SCAN_ENTRIES {
        std::fs::File::create_new(dir.join(format!("foreign-{entry}"))).unwrap();
    }
    let live = || Fake {
        live: vec![UNIT.to_owned()],
        stopped: Vec::new(),
        lingering: 0,
    };
    let mut now = 0_u64;
    let mut clock = || {
        now += 1;
        Some(now)
    };
    let (mut units, mut releases) = (live(), 0);
    let release = |_| {
        releases += 1;
        (true, None)
    };
    let refused = stopped(&base, held_id(&base.state), &mut units, &mut clock, release);
    let quota = Err("the state directory: QuotaExceeded".to_owned());
    assert_eq!(
        (refused, releases),
        (quota, 1),
        "the release ahead of the scan"
    );
    assert_eq!(
        units.stopped,
        [UNIT],
        "the cycle's unit ended ahead of the scan"
    );
    let (mut units, mut released) = (live(), Vec::new());
    let release = |serial: &str, _| {
        released.push(serial.to_owned());
        (true, None)
    };
    let exit = stop_run(
        &base,
        &directory_held(&base.state),
        &mut units,
        &mut clock,
        || Ok(release),
        (Some(BOOT), false),
    );
    assert_eq!((exit, released.len(), units.stopped.len()), (1, 1, 1));
    let root = dir.to_owned();
    drop(scratch);
    let gone = std::fs::symlink_metadata(&root).map_err(|error| error.kind());
    assert_eq!(gone.err(), Some(std::io::ErrorKind::NotFound), "{root:?}");
}

#[test]
fn a_stop_at_the_scan_budget_ends_as_one_under_it_and_its_lock_files_refuse_no_later_scan() {
    use super::exercise::{OWNER_LOCK, SCAN_ENTRIES};
    let _quiet = super::binding::spawn_quiet();
    let run = |entries: usize, locked: bool| {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        identified(&scratch.anchored());
        if locked {
            drop(lifecycle(dir).unwrap());
        }
        let held = std::fs::read_dir(dir).unwrap().count();
        for entry in held..entries {
            std::fs::File::create_new(dir.join(format!("foreign-{entry}"))).unwrap();
        }
        let ahead = std::fs::read_dir(dir).unwrap().count();
        assert_eq!(ahead, entries, "the entries ahead of the stop");
        let stop = || {
            let mut units = Fake {
                live: Vec::new(),
                stopped: Vec::new(),
                lingering: 0,
            };
            let mut now = 0_u64;
            let mut clock = || {
                now += 1;
                Some(now)
            };
            let release = |_: &str, _| (OwnerLock::acquire(dir).is_ok(), None);
            stop_run(
                &base,
                &directory_held(&base.state),
                &mut units,
                &mut clock,
                || Ok(release),
                (Some(BOOT), false),
            )
        };
        let first = stop();
        let made = [LIFECYCLE, OWNER_LOCK].map(|lock| dir.join(lock).is_file());
        assert_eq!(made, [true, true], "stop's two lock files stand");
        let behind = std::fs::read_dir(dir).unwrap().count();
        assert_eq!(
            behind,
            entries + 2 - usize::from(locked),
            "no lock file is removed"
        );
        let scan = super::exercise::last_start(dir).map_err(|error| error.kind());
        (first, stop(), scan)
    };
    let under = run(SCAN_ENTRIES - 1, false);
    assert_eq!(under, (0, 0, Ok(0)), "one entry under the budget");
    for locked in [false, true] {
        let at = run(SCAN_ENTRIES, locked);
        assert_eq!(at, under, "at the budget, a lifecycle lock stood: {locked}");
    }
    let quota = Err(std::io::ErrorKind::QuotaExceeded);
    let past = run(SCAN_ENTRIES + 1, false);
    assert_eq!(past, (1, 1, quota), "one entry past the budget");
}

/// When `last_start` returns `QuotaExceeded`, the last start's owner clears its custody mark before release after
/// a proven stop. A later start preserves the mark and blocks release.
#[test]
fn an_owner_past_the_scan_budget_clears_its_mark_and_hands_back_unless_a_later_start_stands() {
    let _quiet = super::binding::spawn_quiet();
    use super::measure::Stopped::Clean;
    let past = |dir: &Path| {
        let held = std::fs::read_dir(dir).unwrap().count();
        for entry in held..=super::exercise::SCAN_ENTRIES {
            std::fs::File::create_new(dir.join(format!("foreign-{entry}"))).unwrap();
        }
        let scan = super::exercise::last_start(dir).map_err(|error| error.kind());
        assert_eq!(scan, Err(std::io::ErrorKind::QuotaExceeded));
    };
    let boot = || Some(BOOT.to_owned());

    let scratch = marked_by_start(true);
    let dir = scratch.path();
    past(dir);
    let lock = OwnerLock::acquire(dir).unwrap();
    let mut released = None;
    let release = |held: OwnerLock| {
        drop(held);
        let marked = custody_held(dir, BOOT);
        released = Some(marked);
        match marked {
            true => Err("release: the custody mark stands".to_owned()),
            false => Ok(()),
        }
    };
    let clean = yielded(dir, (1, boot(), true), Clean, lock, release, unheld);
    assert_eq!(
        (clean, released, custody_held(dir, BOOT)),
        (true, Some(false), false),
        "a proven stop of the last start: clean, released behind a cleared mark, no mark left"
    );
    assert!(!dir.join(record_name("took", 1)).exists());
    let lock = OwnerLock::acquire(dir).unwrap();
    assert!(still_last(dir, 1, &lock).is_ok(), "the last start");
    drop(lock);

    let scratch = marked_by_start(true);
    let dir = scratch.path();
    past(dir);
    started(&scratch.held_at(dir), 2);
    let lock = OwnerLock::acquire(dir).unwrap();
    let superseded = still_last(dir, 1, &lock).unwrap_err();
    assert_eq!(superseded.code, "superseded");
    let release = |_: OwnerLock| -> Result<(), String> { panic!("a superseded owner released") };
    assert!(!yielded(
        dir,
        (1, boot(), true),
        Clean,
        lock,
        release,
        unheld
    ));
    assert!(custody_held(dir, BOOT), "a later start keeps the mark");
    assert!(dir.join(record_name("took", 1)).exists());
    let lock = OwnerLock::acquire(dir).unwrap();
    let unentered = entered(&base(dir), 2, lock).unwrap_err();
    assert_eq!(unentered.code, "history", "the owner's entry");
    assert!(!dir.join(record_name("tenure", 2)).exists());
}

#[test]
fn stop_takes_no_lifecycle_lock_that_comes_free_at_or_past_its_window_s_end() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    identified(&scratch.anchored());
    let end = 1 + base.limit_s * 1_000_000;
    let unread = || -> Result<fn(&str, u64) -> super::commands::Freed, String> {
        panic!("stop read its kind behind a reading at or past its window's end")
    };
    for (what, late) in [("at the end", end), ("past the end", end + 1)] {
        let held = std::cell::Cell::new(Some(lifecycle(dir).unwrap()));
        let mut calls = 0_u64;
        let mut clock = || {
            calls += 1;
            if calls == 4 {
                drop(held.take());
            }
            Some(if calls < 4 { calls } else { late })
        };
        let mut units = Counted(0);
        let exit = stop_run(
            &base,
            &directory_held(&base.state),
            &mut units,
            &mut clock,
            unread,
            (Some(BOOT), false),
        );
        assert_eq!(
            (exit, units.0, calls),
            (1, 0, 4),
            "{what}: a lock freed at the reading ahead of a try"
        );
        assert!(lifecycle(dir).is_ok(), "{what}: the start freed its lock");

        let mut calls = 0_u64;
        let mut clock = || {
            calls += 1;
            Some(if calls <= 2 { calls } else { late })
        };
        let exit = stop_run(
            &base,
            &directory_held(&base.state),
            &mut units,
            &mut clock,
            unread,
            (Some(BOOT), false),
        );
        assert_eq!(
            (exit, units.0, calls),
            (1, 0, 3),
            "{what}: a lock taken behind the window's last reading"
        );
        let free = lifecycle(dir).is_ok();
        assert!(free, "{what}: stop freed the lock it took late");
    }
}

#[test]
fn a_kind_s_refusal_under_the_lifecycle_lock_exits_2_beside_a_custody_mark_and_lists_no_unit() {
    let _quiet = super::binding::spawn_quiet();
    for marked in [false, true] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        identified(&scratch.anchored());
        if marked {
            super::measure::mark(dir, BOOT).unwrap();
        }
        assert_eq!(custody_held(dir, BOOT), marked, "premise: the mark");
        let mut units = Counted(0);
        let mut read = 0_u32;
        let own = || -> Result<fn(&str, u64) -> super::commands::Freed, String> {
            read += 1;
            Err("a refused kind".to_owned())
        };
        let exit = stop_run(
            &base,
            &directory_held(&base.state),
            &mut units,
            &mut counting(),
            own,
            (Some(BOOT), false),
        );
        assert_eq!((exit, read, units.0), (2, 1, 0), "marked {marked}");
        let free = lifecycle(dir).is_ok();
        assert!(free, "marked {marked}: stop frees the lock");
    }
}

#[test]
fn a_failed_start_s_cleanup_reads_its_deadline_behind_the_census_that_shows_its_unit_ended() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut units = Fake {
        live: Vec::new(),
        stopped: Vec::new(),
        lingering: 0,
    };
    let mut readings = [0, 100_000_000].into_iter();
    let late = ceased(&mut units, &base, 1, &mut || readings.next()).unwrap_err();
    assert!(late.contains("inside the limit"), "{late}");
    assert_eq!(units.stopped, [UNIT]);
}

struct Classed(Vec<(u64, usize)>);

impl Call for &mut Classed {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.0.push((request.key, request.class));
        Ok(Reply {
            session: OWN,
            replied: Replied::Acked,
        })
    }
}

#[test]
fn fill_and_check_each_read_the_workload_once_for_the_requests_and_the_record_s_digest() {
    let first = include_str!("fixtures/workload.json");
    let second = first.replace("[1, 3]", "[3, 1]");
    let digest = |text: &str| super::tools::sha256_of(text.as_bytes());
    let recorded = |cell: &Cell| {
        let record = state::read(cell.dir(), "cell-pattern").unwrap().unwrap();
        let value: Value = serde_json::from_str(&record).unwrap();
        value["workload_sha256"].as_str().unwrap().to_owned()
    };
    let cell = Cell::new(Opened::Warm);
    let (pattern, _) = cell.exercise.loaded().unwrap();
    let mut asked = Classed(Vec::new());
    let before = SNAPSHOTS.get();
    let mut out = Vec::new();
    let exit = super::commands::filled_to(
        &cell.exercise,
        |exercise: &Exercise, _: &Pattern, _: &Opening| {
            std::fs::write(&exercise.workload, &second).unwrap();
            Ok::<_, String>(&mut asked)
        },
        &mut out,
    );
    assert_eq!((exit, SNAPSHOTS.get() - before), (0, 1));
    let acts = pattern.acts().len();
    assert!(acts > 0 && asked.0.len() == acts, "{acts}");
    let line = format!("\nFILLED {{\"acts\":{acts},\"session\":{OWN}}}\n");
    assert_eq!(String::from_utf8(out).unwrap(), line);
    let mut none = Vec::new();
    let unreached = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Classed, String> {
        panic!("a second fill of the cycle reaches no owner")
    };
    let second_fill = super::commands::filled_to(&cell.exercise, unreached, &mut none);
    assert_eq!(second_fill, 2, "a fill beside a ledger that holds acts");
    assert!(none.is_empty(), "a refused fill prints no line");
    assert_eq!(recorded(&cell), digest(first));
    let (other, _) = cell.exercise.loaded().unwrap();
    let told = |key: u64| pattern.class(key) != other.class(key);
    assert!(
        asked
            .0
            .iter()
            .all(|&(key, class)| class == pattern.class(key))
    );
    assert!(asked.0.iter().any(|&(key, _)| told(key)));

    let cell = Cell::beside(Opened::Warm);
    std::fs::write(&cell.exercise.workload, &second).unwrap();
    readied(&cell.exercise.base, 1, &digest(&second)).unwrap();
    let mut mem = Mem::new();
    mem.pattern = cell.exercise.loaded().unwrap().0;
    assert_eq!(cell.fill(&mut mem), 0);
    assert_eq!(recorded(&cell), digest(&second));
    let before = SNAPSHOTS.get();
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, SNAPSHOTS.get() - before), (0, 1), "{out}");
    std::fs::write(&cell.exercise.workload, first).unwrap();
    let (asked, before) = (mem.asked, SNAPSHOTS.get());
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, out.as_str(), mem.asked), (2, "", asked));
    assert_eq!(SNAPSHOTS.get() - before, 1);
    assert_eq!(
        recorded(&cell),
        digest(&second),
        "the record of the other workload stands"
    );
}

#[test]
fn answering_reads_an_owner_only_where_one_listens_on_the_socket() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = state_scratch();
    let dir = scratch.path();
    assert_eq!(answering(dir), Ok(false), "no socket");
    let listener = std::os::unix::net::UnixListener::bind(dir.join(SOCKET)).unwrap();
    assert_eq!(answering(dir), Ok(true));
    drop(listener);
    assert_eq!(answering(dir), Ok(false), "a socket no owner listens on");
}

#[test]
fn answering_refuses_an_entry_at_the_socket_s_name_that_is_no_socket() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = state_scratch();
    let (dir, away) = (scratch.path().join("state"), scratch.path().join("away"));
    std::fs::create_dir(&dir).unwrap();
    std::fs::create_dir(&away).unwrap();
    let _listener = std::os::unix::net::UnixListener::bind(away.join(SOCKET)).unwrap();
    std::os::unix::fs::symlink(away.join(SOCKET), dir.join(SOCKET)).unwrap();
    let refused = answering(&dir).unwrap_err();
    assert!(
        refused.contains("no socket"),
        "a link to a listener: {refused}"
    );
    std::fs::remove_file(dir.join(SOCKET)).unwrap();
    std::fs::write(dir.join(SOCKET), b"").unwrap();
    assert!(answering(&dir).is_err(), "a regular file");
    assert_eq!(answering(&away), Ok(true));
}

#[test]
fn start_stops_a_unit_behind_a_failed_launch_only_where_the_unit_is_shown_as_its_own() {
    use std::os::unix::process::ExitStatusExt;
    let unasked = || -> Result<bool, String> { panic!("the unit's environment is not read") };
    let unstarted = Unlaunched::Unstarted("systemd-run: NotFound".to_owned());
    assert_eq!(ceasing(Some(&unstarted), unasked), Ok(Unit::Unstarted));
    let refused = Unlaunched::Refused(std::process::ExitStatus::from_raw(1 << 8));
    let unknown = Unlaunched::Unknown("systemd-run: unfinished at the limit".to_owned());
    for (unlaunched, other) in [
        (None, Unit::Past),
        (Some(&refused), Unit::Unshown),
        (Some(&unknown), Unit::Unshown),
    ] {
        for (shown, read) in [
            (Ok(true), Ok(Unit::Own)),
            (Ok(false), Ok(other)),
            (
                Err("systemctl show: exit status: 1".to_owned()),
                Err("systemctl show: exit status: 1".to_owned()),
            ),
        ] {
            assert_eq!(ceasing(unlaunched, || shown), read, "{unlaunched:?}");
        }
    }
}

struct Stuck(Vec<String>);

impl Units for Stuck {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        Ok(vec![Live {
            unit: UNIT.to_owned(),
            state: Some("active".to_owned()),
            named: true,
        }])
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        self.0.push(unit.to_owned());
        Err(format!("systemctl stop {unit}: exit status: 1"))
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

#[test]
fn a_failed_start_releases_only_behind_a_unit_shown_ended_or_never_started() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let base = base(dir);
    state::publish(&scratch.anchored(), &record_name("start", 1), b"{}\n").unwrap();
    let stood = held_tree(dir);
    let live = |lingering| Fake {
        live: vec![UNIT.to_owned()],
        stopped: Vec::new(),
        lingering,
    };
    let run = |ceasing: Result<Unit, String>, units: &mut dyn Units, step: u64| {
        let mut released = 0;
        let unwound = unwound(ceasing, (units, &base, 1), &mut stepping(step), |_| {
            released += 1;
            true
        });
        (unwound, released)
    };
    let kept = |(unwound, released): (Result<(), String>, u32), cause: &str| {
        let why = unwound.expect_err(cause);
        assert!(why.contains(UNIT) && why.contains(cause), "{cause}: {why}");
        assert_eq!(released, 0, "{cause}");
    };

    let mut ended = live(2);
    assert_eq!(run(Ok(Unit::Own), &mut ended, 1_000), (Ok(()), 1));
    assert_eq!(ended.stopped, [UNIT], "a unit shown as its own and ended");
    let mut unstarted = live(u32::MAX);
    assert_eq!(run(Ok(Unit::Unstarted), &mut unstarted, 1_000), (Ok(()), 1));
    assert!(unstarted.stopped.is_empty(), "a launch that never ran");
    let mut asked = 0;
    let refused = unwound(
        Ok(Unit::Unstarted),
        (&mut unstarted, &base, 1),
        &mut stepping(1_000),
        |_| {
            asked += 1;
            false
        },
    );
    let why = refused.expect_err("a release that fails");
    assert!(
        why.contains(UNIT) && why.contains("the release failed"),
        "{why}"
    );
    assert_eq!(asked, 1);

    let mut outliving = live(u32::MAX);
    kept(
        run(Ok(Unit::Own), &mut outliving, 30_000_000),
        "inside the limit",
    );
    assert_eq!(outliving.stopped, [UNIT]);
    let mut stuck = Stuck(Vec::new());
    kept(run(Ok(Unit::Own), &mut stuck, 1_000), "systemctl stop");
    assert_eq!(stuck.0, [UNIT]);

    let unknown = Unlaunched::Unknown("systemd-run: unfinished at the limit".to_owned());
    let foreign = "KESTRIKE_CELL_STATE=/var/lib/cell/other KESTRIKE_CELL_ORDINAL=1\n";
    let shown = ceasing(Some(&unknown), || Ok(own_unit(foreign, dir, 1, None)));
    assert_eq!(shown, Ok(Unit::Unshown));
    let mut other = live(u32::MAX);
    kept(run(shown, &mut other, 1_000), "not shown as this start's");
    assert!(other.stopped.is_empty(), "another start's unit");
    let unread = || Err("systemctl show made-run-1-4-1: exit status: 1".to_owned());
    let mut unseen = live(u32::MAX);
    kept(
        run(ceasing(Some(&unknown), unread), &mut unseen, 1_000),
        "systemctl show",
    );
    assert!(
        unseen.stopped.is_empty(),
        "a unit whose environment is unread"
    );

    let launched = ceasing(None, || Ok(own_unit(foreign, dir, 1, None)));
    assert_eq!(launched, Ok(Unit::Past));
    let mut taken = live(u32::MAX);
    kept(run(launched.clone(), &mut taken, 1_000), "an active unit");
    assert!(taken.stopped.is_empty(), "a unit that took the name");
    let mut gone = Fake {
        live: Vec::new(),
        ..live(0)
    };
    assert_eq!(run(launched, &mut gone, 1_000), (Ok(()), 1));
    assert!(
        gone.stopped.is_empty(),
        "a launched unit that left the listing"
    );
    let unnamed = Live {
        unit: "loaded inactive dead".to_owned(),
        state: None,
        named: false,
    };
    let mut unknown = Listed(vec![unnamed], Vec::new());
    kept(run(Ok(Unit::Past), &mut unknown, 1_000), "an active unit");
    assert!(unknown.1.is_empty(), "a row that names no unit");
    kept(
        run(Ok(Unit::Own), &mut unknown, 30_000_000),
        "inside the limit",
    );
    assert_eq!(unknown.1, [UNIT], "the stop goes to the start's own unit");
    assert_eq!(stood.after(), stood.before, "no record removed or written");
}

#[test]
fn answering_reads_a_listener_with_a_full_backlog_as_an_owner_while_its_queue_stays_full() {
    use std::os::fd::AsRawFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    let scratch = state_scratch();
    let listener = UnixListener::bind(scratch.path().join(SOCKET)).unwrap();
    // SAFETY: `listener` keeps the socket descriptor open throughout the `listen` call.
    assert_eq!(unsafe { libc::listen(listener.as_raw_fd(), 0) }, 0);
    let _queued = UnixStream::connect(scratch.path().join(SOCKET)).unwrap();
    let dir = scratch.path().to_owned();
    let (tell, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tell.send(answering(&dir));
    });
    let probed = told.recv_timeout(std::time::Duration::from_secs(10));
    assert_eq!(probed, Ok(Ok(true)));
    drop(listener);
}

pub(super) fn euid() -> u32 {
    // SAFETY: `geteuid` always returns the calling process's effective user ID.
    unsafe { libc::geteuid() }
}

/// When the leaf passes its rule but others can write to an ancestor, `ruled_by` reports the ancestor's canonical path.
#[test]
fn a_state_directory_under_a_shared_ancestor_is_refused_there() {
    let scratch = Scratch::new();
    let shared = scratch.path().join("shared");
    let dir = shared.join("state");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(&shared, Permissions::from_mode(0o777)).unwrap();
    let shared = std::fs::canonicalize(&shared).unwrap();
    let refused = ruled_by(&base(&dir), euid()).unwrap_err();
    assert!(refused.starts_with("KESTRIKE_CELL_STATE: "), "{refused}");
    assert!(refused.contains(shared.to_str().unwrap()), "{refused}");
}

struct Counted(u32);

impl Units for Counted {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        self.0 += 1;
        Ok(Vec::new())
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<Stopped, String> {
        self.0 += 1;
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Effects {
    units: u32,
    acts: u32,
}

/// `TREE_ENTRIES` limits the total entry count across one `tree` walk.
const TREE_ENTRIES: usize = 1_024;
/// `TREE_BYTES` limits the sum of regular file lengths across one `tree` walk.
const TREE_BYTES: u64 = 8 << 20;

/// Each entry under a walked directory: its path, its mode, a link's target and a regular file's bytes.
type Tree = Vec<(std::path::PathBuf, u32, Option<std::path::PathBuf>, Vec<u8>)>;

/// `tree` opens `dir` as a directory, with a final symbolic link refused, and snapshots it through `tree_held`.
fn tree(dir: &Path) -> Tree {
    tree_held(&directory_held(dir), dir)
}

fn held_id(dir: &Path) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    let meta = directory_held(dir).metadata().unwrap();
    (meta.dev(), meta.ino())
}

fn directory_held(dir: &Path) -> std::fs::File {
    use std::os::unix::fs::OpenOptionsExt;
    let mut opened = std::fs::OpenOptions::new();
    let flags = libc::O_DIRECTORY | libc::O_NOFOLLOW;
    opened.read(true).custom_flags(flags).open(dir).unwrap()
}

/// `tree_held` snapshots every entry under the directory that `held` has open and names each entry under `dir`.
/// It reaches each entry through the descriptor of the entry's opened parent, so the snapshot is of that
/// directory after another one takes the name `dir`. It panics with `dir`'s name past `TREE_ENTRIES` entries or
/// `TREE_BYTES` file bytes in sum.
fn tree_held(held: &std::fs::File, dir: &Path) -> Tree {
    let (mut names, mut bytes_read) = (Vec::new(), 0_u64);
    walked(held, dir, (dir, &mut names, &mut bytes_read));
    names.sort();
    names
}

/// `walked` appends the entries under the directory `level` holds, which it names under `named`. It walks a
/// child directory to its end and closes it ahead of the next entry, so the open descriptors follow the
/// depth. A regular file's mode and bytes come from one opened file whose device and inode are the entry's.
fn walked(
    level: &std::fs::File,
    named: &Path,
    (dir, names, bytes_read): (&Path, &mut Tree, &mut u64),
) {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let through = within(level);
    for entry in std::fs::read_dir(&through).unwrap() {
        let name = entry.unwrap().file_name();
        let (at, path) = (through.join(&name), named.join(&name));
        let meta = std::fs::symlink_metadata(&at).unwrap();
        assert!(
            names.len() < TREE_ENTRIES,
            "{}: past {TREE_ENTRIES} entries",
            dir.display()
        );
        let child = meta.is_dir().then(|| {
            if let Some(between) = LISTED.take() {
                between();
            }
            directory_held(&at)
        });
        let (mode, bytes) = match (&child, meta.is_file()) {
            (Some(child), _) => (child.metadata().unwrap().permissions().mode(), Vec::new()),
            (None, true) => {
                let file = std::fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
                    .open(&at)
                    .unwrap();
                let opened = file.metadata().unwrap();
                let same = (opened.dev(), opened.ino()) == (meta.dev(), meta.ino());
                assert!(opened.is_file() && same, "{}", path.display());
                let bytes = charged(file, TREE_BYTES - *bytes_read, dir);
                *bytes_read += bytes.len() as u64;
                (opened.permissions().mode(), bytes)
            }
            (None, false) => (meta.permissions().mode(), Vec::new()),
        };
        let target = meta.is_symlink().then(|| std::fs::read_link(&at).unwrap());
        names.push((path.clone(), mode, target, bytes));
        if let Some(child) = child {
            walked(&child, &path, (dir, names, bytes_read));
        }
    }
}

thread_local! {
    static LISTED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> =
        const { std::cell::RefCell::new(None) };
}

#[test]
fn a_snapshot_takes_a_child_directory_s_mode_and_children_from_one_opening() {
    let scratch = Scratch::new();
    let (dir, aside, other) = (
        scratch.path().join("state"),
        scratch.path().join("aside"),
        scratch.path().join("other"),
    );
    std::fs::create_dir(&dir).unwrap();
    for (made, name, mode) in [
        (dir.join("below"), "kept", 0o700),
        (other.clone(), "planted", 0o750),
    ] {
        std::fs::create_dir(&made).unwrap();
        std::fs::write(made.join(name), name).unwrap();
        std::fs::set_permissions(made.join(name), Permissions::from_mode(0o644)).unwrap();
        std::fs::set_permissions(&made, Permissions::from_mode(mode)).unwrap();
    }
    let below = dir.join("below");
    let swapped = below.clone();
    LISTED.set(Some(Box::new(move || {
        std::fs::rename(&swapped, &aside).unwrap();
        std::fs::rename(&other, &swapped).unwrap();
    })));
    let read = tree(&dir);
    assert!(LISTED.take().is_none(), "the child directory was swapped");
    let entries: Vec<_> = (read.iter())
        .map(|(path, mode, _, bytes)| (path.clone(), mode & 0o7777, bytes.clone()))
        .collect();
    let planted = (below.join("planted"), 0o644, b"planted".to_vec());
    assert_eq!(entries, [(below, 0o750, Vec::new()), planted]);
}

/// `HeldTree` holds a directory open beside its snapshot. `after` snapshots the held directory again and requires
/// the directory at the name to be the held one.
struct HeldTree {
    held: std::fs::File,
    dir: std::path::PathBuf,
    before: Tree,
}

fn held_tree(dir: &Path) -> HeldTree {
    let held = directory_held(dir);
    let before = tree_held(&held, dir);
    HeldTree {
        held,
        dir: dir.to_owned(),
        before,
    }
}

impl HeldTree {
    fn after(&self) -> Tree {
        use std::os::unix::fs::MetadataExt;
        let (named, held) = (
            std::fs::symlink_metadata(&self.dir).unwrap(),
            self.held.metadata().unwrap(),
        );
        let same = (named.dev(), named.ino()) == (held.dev(), held.ino());
        assert!(
            same,
            "{}: another directory took the name",
            self.dir.display()
        );
        tree_held(&self.held, &self.dir)
    }
}

/// `charged` reads at most one byte past `left` from `reader` and panics with `dir`'s name where the bytes pass
/// `left`.
fn charged(reader: impl std::io::Read, left: u64, dir: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut bytes = Vec::new();
    reader.take(left + 1).read_to_end(&mut bytes).unwrap();
    assert!(
        bytes.len() as u64 <= left,
        "{}: past {TREE_BYTES} bytes of files",
        dir.display()
    );
    bytes
}

/// Two snapshots through one held directory read that directory after another directory takes its name between
/// them, and a snapshot by the name reads the other one.
#[test]
fn snapshots_through_a_held_directory_read_it_behind_a_swap_of_its_name() {
    let scratch = Scratch::new();
    let (dir, aside, other) = (
        scratch.path().join("state"),
        scratch.path().join("aside"),
        scratch.path().join("other"),
    );
    for (made, name) in [(&dir, "kept"), (&other, "planted")] {
        std::fs::create_dir_all(made.join("below")).unwrap();
        std::fs::write(made.join("below").join(name), name).unwrap();
    }
    let held = directory_held(&dir);
    let before = tree_held(&held, &dir);
    assert_eq!(before, tree(&dir), "by the held directory and by its name");
    std::fs::rename(&dir, &aside).unwrap();
    std::fs::rename(&other, &dir).unwrap();
    assert_eq!(tree_held(&held, &dir), before, "the held directory");
    std::fs::write(aside.join("below").join("late"), "late").unwrap();
    assert_eq!(
        tree_held(&held, &dir).len(),
        before.len() + 1,
        "a write into the held directory behind the swap"
    );
    std::fs::remove_file(aside.join("below").join("late")).unwrap();
    let swapped = tree(&dir);
    assert_ne!(swapped, before, "the directory at the name");
    assert_eq!(swapped[1].3, b"planted");
    std::os::unix::fs::symlink(&aside, scratch.path().join("link")).unwrap();
    let linked = std::panic::catch_unwind(|| tree(&scratch.path().join("link")));
    assert!(linked.is_err(), "a final symbolic link is refused");
}

#[test]
fn the_snapshot_of_a_tree_holds_link_targets_and_ends_at_its_budgets() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    std::os::unix::fs::symlink("one", dir.join("link")).unwrap();
    let one = tree(dir);
    std::fs::remove_file(dir.join("link")).unwrap();
    std::os::unix::fs::symlink("two", dir.join("link")).unwrap();
    let two = tree(dir);
    assert_eq!(one.len(), 1);
    assert_ne!(one, two, "one link's target");
    let below = dir.join("below");
    std::fs::create_dir(&below).unwrap();
    let half = TREE_ENTRIES / 2;
    for entry in 2..TREE_ENTRIES {
        let level = if entry < half { dir } else { below.as_path() };
        std::fs::File::create_new(level.join(format!("entry-{entry}"))).unwrap();
    }
    assert_eq!(tree(dir).len(), TREE_ENTRIES, "at the entry budget");
    std::fs::create_dir(below.join("past")).unwrap();
    let past = std::panic::catch_unwind(|| tree(dir)).unwrap_err();
    let text = past.downcast_ref::<String>().unwrap();
    assert_eq!(
        *text,
        format!("{}: past {TREE_ENTRIES} entries", dir.display())
    );

    let scratch = Scratch::new();
    let dir = scratch.path();
    let below = dir.join("below");
    std::fs::create_dir(&below).unwrap();
    let half = usize::try_from(TREE_BYTES / 2).unwrap();
    std::fs::write(dir.join("first"), vec![0_u8; half]).unwrap();
    std::fs::write(below.join("second"), vec![0_u8; half]).unwrap();
    assert_eq!(tree(dir).len(), 3, "at the byte budget");
    std::fs::write(below.join("third"), b"x").unwrap();
    let past = std::panic::catch_unwind(|| tree(dir)).unwrap_err();
    let text = past.downcast_ref::<String>().unwrap();
    let named = format!("{}: past {TREE_BYTES} bytes of files", dir.display());
    assert_eq!(*text, named);

    use std::io::Read;
    let unread = std::io::Cursor::new(vec![0_u8; 9]).chain(Unread);
    let past = std::panic::catch_unwind(|| charged(unread, 4, dir)).unwrap_err();
    let text = past.downcast_ref::<String>().unwrap();
    assert_eq!(*text, named, "a file that grew behind its length");
    let ended = std::io::Cursor::new(vec![0_u8; 5]).chain(Unread);
    let past = std::panic::catch_unwind(|| charged(ended, 4, dir)).unwrap_err();
    assert_eq!(
        past.downcast_ref::<String>(),
        Some(&named),
        "a file that ends one byte past the budget is read no further"
    );
    assert_eq!(charged(std::io::Cursor::new(vec![1_u8; 4]), 4, dir), [1; 4]);
}

/// `Unread` panics if `charged` reads from the chain's second reader.
struct Unread;

impl std::io::Read for Unread {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        panic!("a read past the byte budget's one byte")
    }
}

/// A nonzero `Effects` count of a run identifies a command entry that reached a monitored operation past its guard.
fn guarded(
    vars: &HashMap<String, String>,
    caller: (u32, &super::binding::Host),
) -> Vec<(&'static str, i32, Effects)> {
    use super::binding::Binder;
    use super::commands::{Owner, stop_by};
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let mut runs = Vec::new();
    let (made, mut effects) = (std::cell::Cell::new(0), Effects::default());
    let exit = start_as(
        &var,
        (euid(), caller),
        |_| {
            made.set(made.get() + 1);
            Counted(0)
        },
        |_, _, units| {
            effects.units += units.0;
            effects.acts += 1;
            0
        },
    );
    effects.units += made.get();
    runs.push(("start", exit, effects));
    let mut served = 0;
    let exit = owner_as(&var, (euid(), caller), |_, _, _, _| {
        served += 1;
        0
    });
    let acts = |acts| Effects { units: 0, acts };
    runs.push(("owner", exit, acts(served)));
    let mut connected = 0;
    let exit = fill_as(&var, (euid(), caller), |_, _, _| {
        connected += 1;
        Err::<&mut Mem, _>("no owner".to_owned())
    });
    runs.push(("fill", exit, acts(connected)));
    let reached = std::cell::Cell::new(0);
    let listening = |_: &Path| {
        reached.set(reached.get() + 1);
        Ok(true)
    };
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| {
        reached.set(reached.get() + 1);
        Err::<&mut Mem, _>("no owner".to_owned())
    };
    let mut out = Vec::new();
    let seams = (listening, connect);
    let exit = check_as(&var, (euid(), caller), seams, &mut counting(), &mut out);
    let printed = u32::try_from(out.len()).unwrap();
    runs.push(("check", exit, acts(reached.get() + printed)));
    let (mut units, asked) = (Counted(0), std::cell::Cell::new(0));
    // `stop_by` calls its kind's factory behind its guard and ahead of its first unit act. This factory refuses, so a
    // run that reaches it counts one act and ends with exit 2 ahead of the release.
    let refusing = |_: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        asked.set(asked.get() + 1);
        Err("a refused kind".to_owned())
    };
    let exit = match super::inputs::Reader(&var).base() {
        Ok(base) => stop_by(
            &base,
            (euid(), caller),
            &refusing,
            &mut units,
            &mut counting(),
        ),
        Err(_) => 2,
    };
    runs.push((
        "stop",
        exit,
        Effects {
            units: units.0,
            acts: asked.get(),
        },
    ));
    runs
}

#[test]
fn each_command_exits_2_ahead_of_any_unit_act_or_write_for_each_refused_caller_or_state_path() {
    let host = super::binding::Host::system();
    let _quiet = super::binding::spawn_quiet();
    let scratch = private_scratch();
    let root = scratch.path();
    let foreign = super::binding::Host::rooted(&root.join("foreign"), "i-0", BOOT);
    std::fs::create_dir_all(foreign.proc().join("self/ns")).unwrap();
    std::fs::write(foreign.proc().join("self/ns/pid"), "").unwrap();
    assert_eq!(foreign.in_initial_pid_namespace().ok(), Some(false));
    let unread = super::binding::Host::rooted(&root.join("unread"), "i-0", BOOT);
    assert!(unread.in_initial_pid_namespace().is_err());
    let inputs = root.join("inputs");
    std::fs::create_dir(&inputs).unwrap();
    std::fs::write(
        inputs.join("workload.json"),
        include_str!("fixtures/workload.json"),
    )
    .unwrap();
    let manifest = format!(
        "kernel=6.1.0-wc\nconfig_sha256={}\npatch=distribution-unpatched\n\
         module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n",
        "aa".repeat(32),
        "bb".repeat(32)
    );
    std::fs::write(inputs.join("wc"), manifest).unwrap();
    std::fs::set_permissions(inputs.join("wc"), Permissions::from_mode(0o600)).unwrap();
    let private = |path: &Path, mode: u32| {
        std::fs::create_dir_all(path).unwrap();
        std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    };
    let state = root.join("state");
    let shared = root.join("shared");
    let stocked = [state.clone(), shared.join("state")];
    private(&state, 0o700);
    private(&shared.join("state"), 0o700);
    let held = {
        let vars = vars(&state);
        super::inputs::Reader(&|name| vars.get(name).map(std::ffi::OsString::from))
            .base()
            .unwrap()
    };
    let identity = super::record::identity(&held, "vol-held", "nvme1n1");
    let starts =
        [1, 2].map(|ordinal| start_record(&held, ordinal, BOOT, (1_000_000, None, None), true));
    let open = open_record(&held, 2, &opened(Opened::Warm));
    for dir in &stocked {
        let ready = super::inputs::Base {
            state: scratch.held_at(dir),
            ..held.clone()
        };
        readied(&ready, 2, &loaded_digest()).unwrap();
        state::publish(
            &scratch.held_at(dir),
            super::record::IDENTITY,
            identity.as_bytes(),
        )
        .unwrap();
        state::publish(
            &scratch.held_at(dir),
            &record_name("start", 1),
            starts[0].as_bytes(),
        )
        .unwrap();
        state::publish(
            &scratch.held_at(dir),
            &record_name("start", 2),
            starts[1].as_bytes(),
        )
        .unwrap();
        let tenure = super::exercise::tenure_record(&held, 2);
        state::publish(
            &scratch.held_at(dir),
            &record_name("tenure", 2),
            tenure.as_bytes(),
        )
        .unwrap();
        state::publish(
            &scratch.held_at(dir),
            &record_name("open", 2),
            open.as_bytes(),
        )
        .unwrap();
    }
    std::fs::set_permissions(&shared, Permissions::from_mode(0o777)).unwrap();
    std::os::unix::fs::symlink(&state, root.join("link")).unwrap();
    let set = |path: &Path| {
        let mut vars = vars(path);
        let input = |name: &str| inputs.join(name).to_str().unwrap().to_owned();
        vars.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), input("workload.json"));
        vars.insert("KESTRIKE_CELL_WC_MANIFEST".to_owned(), input("wc"));
        launch_data(&mut vars, include_bytes!("fixtures/workload.json"));
        vars
    };
    let exercise = {
        let vars = set(&state);
        Exercise::read(&|name| vars.get(name).map(std::ffi::OsString::from)).unwrap()
    };
    let header = exercise.header();
    let (pattern, _) = patterned(&exercise, &exercise.snapshot().unwrap()).unwrap();
    for dir in &stocked {
        let into = scratch.held_at(dir);
        state::publish(&into, "cell-pattern", pattern.as_bytes()).unwrap();
        drop(Book::create(&into, &header).unwrap());
        drop(lifecycle(&into).unwrap());
    }
    // `Book::open` truncates the ledger at its last line feed, so the torn suffix makes a call detectable in the tree
    // snapshot.
    let whole = std::fs::read(scratch.held_at(&state).join(LEDGER)).unwrap();
    for dir in &stocked {
        let torn = [whole.as_slice(), br#"{"seq":0"#].concat();
        std::fs::write(scratch.held_at(dir).join(LEDGER), torn).unwrap();
    }
    let refused = |state: &Path, caller, why: &str, rows: &str| {
        let stood = held_tree(root);
        let base = super::exercise_tests::base(state);
        let ruled = ruled(&base, euid(), caller).unwrap_err();
        assert!(ruled.contains(why), "{rows}: {ruled}");
        for (name, exit, effects) in guarded(&set(state), caller) {
            assert_eq!((exit, effects), (2, Effects::default()), "{rows}: {name}");
        }
        assert_eq!(stood.after(), stood.before, "{rows}: nothing written");
    };
    refused(
        &state,
        (1000, &host),
        NOT_ROOT_WHY,
        "a caller that is not root",
    );
    refused(
        &state,
        (0, &foreign),
        NOT_HOST_PID_WHY,
        "a caller outside the host's PID namespace",
    );
    refused(
        &state,
        (0, &unread),
        NOT_HOST_PID_WHY,
        "a caller whose PID namespace is unreadable",
    );
    let fresh = root.join("fresh");
    refused(
        &fresh,
        (1000, &host),
        NOT_ROOT_WHY,
        "a missing state path and a caller that is not root",
    );
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the state-path rows need the host's PID namespace");
        return;
    }
    let rows = [
        (
            shared.join("state"),
            "writable by another user",
            "a shared ancestor",
        ),
        (
            shared.join("fresh"),
            "NotFound",
            "a missing state path under a shared ancestor",
        ),
        (root.join("link"), "mode 0700", "a final link"),
        (
            root.join("link/"),
            "spelled as its components",
            "a final link with a trailing separator",
        ),
        (
            root.join(MATRIX_PARENT_STEP),
            "no parent step",
            "a parent step",
        ),
    ];
    for (path, why, rows) in &rows {
        refused(path, (0, &host), why, rows);
    }
    std::fs::set_permissions(&state, Permissions::from_mode(0o750)).unwrap();
    refused(
        &state,
        (0, &host),
        "mode 0700",
        "a leaf of mode 0750 that holds the cycle's records",
    );
    std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    let run = std::path::PathBuf::from(format!("/run/user/{}", euid()));
    match super::binding::private_state_dir(&run, euid()) {
        Ok(()) => {
            let alias = state_guard_alias(&run, &scratch);
            match std::os::unix::fs::symlink(root, &alias) {
                Ok(()) => {
                    let unlinked = Unlinked(alias.clone());
                    refused(
                        &alias.join("state"),
                        (0, &host),
                        "outside /run",
                        "a state path spelled under /run through a link to a private directory outside it",
                    );
                    drop(unlinked);
                }
                Err(error) => eprintln!(
                    "skipped: a state path spelled under /run through a link, for {} takes no link: {:?}",
                    run.display(),
                    error.kind()
                ),
            }
            refused(&run, (0, &host), "outside /run", "a place under /run");
            refused(
                &run.join("fresh"),
                (0, &host),
                "NotFound",
                "a missing state path under /run",
            );
        }
        Err(_) => eprintln!(
            "skipped: a place under /run, for no private {} stands",
            run.display()
        ),
    }
    refused(&fresh, (0, &host), "NotFound", "a missing state path");
    std::fs::write(state.join(LEDGER), &whole).unwrap();
    let before = tree(root);
    let runs = on_low_cpus(|| guarded(&set(&state), (0, &host)));
    let exits: Vec<_> = (runs.iter())
        .map(|(name, exit, effects)| (*name, *exit, effects.acts))
        .collect();
    let reached = [
        ("start", 0, 1),
        ("owner", 0, 1),
        ("fill", 1, 1),
        ("check", 1, 1),
        ("stop", 2, 1),
    ];
    assert_eq!(exits, reached, "each command passes its guard and acts");
    assert_eq!(runs[0].2.units, 2, "start lists the units");
    assert_eq!(tree(root), before, "the guard writes nothing");
}

fn state_guard_alias(run: &Path, scratch: &Scratch) -> std::path::PathBuf {
    run.join(scratch.path().file_name().unwrap())
}

#[test]
fn state_guard_aliases_have_distinct_names_in_one_process() {
    let run = Scratch::new();
    let (first, second) = (Scratch::new(), Scratch::new());
    let first = state_guard_alias(run.path(), &first);
    let second = state_guard_alias(run.path(), &second);
    assert_eq!(first.parent(), Some(run.path()));
    assert_eq!(second.parent(), Some(run.path()));
    assert_ne!(first, second, "each scratch fixture has its own link name");
}

struct Unlinked(std::path::PathBuf);

impl Unlinked {
    /// `removed` attempts to unlink the path exactly once, even on error.
    fn removed(self) -> std::io::Result<()> {
        let mut held = std::mem::ManuallyDrop::new(self);
        std::fs::remove_file(std::mem::take(&mut held.0))
    }
}

impl Drop for Unlinked {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

const NOT_ROOT_WHY: &str = "the command runs as root";
const NOT_HOST_PID_WHY: &str = "the command runs in the host's PID namespace";

pub(crate) fn identity_premise() -> Result<(), String> {
    match euid() {
        0 => Err("the test process runs as root, so the caller rule admits it".to_owned()),
        _ => Ok(()),
    }
}

#[test]
fn each_command_forwards_the_process_s_own_identity_to_its_guard() {
    if let Err(premise) = identity_premise() {
        eprintln!("skipped: {premise}");
        return;
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = state_scratch();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    let vars = vars(&state);
    let before = tree(scratch.path());
    let told = Scratch::new();
    for name in ["start", "owner", "fill", "check", "stop"] {
        let case = format!("storage::device::spdk::hardware_tests::cell::commands::{name}");
        let written = told.path().join(name);
        let ended = child_of(&case, |child| {
            child.arg("--ignored").envs(&vars);
            child.env("KESTRIKE_CELL_ORDINAL", "1");
            child.env("KESTRIKE_CELL_WORKLOAD_SHA256", loaded_digest());
            child.stderr(std::fs::File::create_new(&written).unwrap());
        });
        let said = std::fs::read_to_string(&written).unwrap();
        assert_eq!(ended.code(), Some(2), "{name}: {said}");
        assert!(
            said.contains(&format!("cell: {NOT_ROOT_WHY}\n")),
            "{name}: {said}"
        );
    }
    assert_eq!(tree(scratch.path()), before, "nothing written");
}

fn started(dir: &std::path::Path, ordinal: u64) {
    let start = super::exercise::start_record(&base(dir), ordinal, BOOT, (1, None, None), true);
    let name = super::exercise::record_name("start", ordinal);
    state::publish(dir, &name, start.as_bytes()).unwrap();
}

fn tenured(dir: &Path, base: &super::inputs::Base, ordinal: u64) {
    let entry = super::exercise::tenure_record(base, ordinal);
    state::publish(dir, &record_name("tenure", ordinal), entry.as_bytes()).unwrap();
}

#[test]
fn the_owner_of_the_last_start_enters_once() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    started(&scratch.anchored(), 1);
    started(&scratch.anchored(), 2);
    let code = |ordinal| {
        let lock = OwnerLock::acquire(dir).unwrap();
        let entry = entered(&base, ordinal, lock);
        entry.map(drop).map_err(|refused| refused.code)
    };
    assert_eq!(code(1), Err("superseded".to_owned()));
    assert!(!dir.join("cell-tenure.1").exists());
    assert_eq!(code(2), Ok(()));
    assert!(dir.join("cell-tenure.2").is_file());
    assert_eq!(
        code(2),
        Err("entered".to_owned()),
        "a second owner of start 2"
    );
}

#[test]
fn an_empty_start_history_admits_no_owner_at_its_entry_behind_its_attach_or_at_its_handback() {
    let _quiet = super::binding::spawn_quiet();
    for ordinal in [0, 1] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        let lock = || OwnerLock::acquire(dir).unwrap();
        let entry = entered(&base, ordinal, lock()).unwrap_err();
        assert_eq!(entry.code, "history", "the entry of ordinal {ordinal}");
        let tenure = dir.join(record_name("tenure", ordinal));
        assert!(!tenure.exists(), "ordinal {ordinal}: no tenure record");
        let still = still_last(dir, ordinal, &lock()).unwrap_err();
        assert_eq!(still.code, "history", "the handback of ordinal {ordinal}");
        let torn = std::cell::Cell::new(0);
        let teardown = |()| -> Result<(), String> {
            torn.set(torn.get() + 1);
            Ok(())
        };
        let held = held_last(&base, ordinal, (lock(), ()), teardown);
        assert_eq!(
            (held.is_some(), torn.get()),
            (false, 1),
            "behind the attach of ordinal {ordinal}"
        );
        let open = std::fs::read_to_string(dir.join(record_name("open", ordinal))).unwrap();
        let open: Value = serde_json::from_str(&open).unwrap();
        let code = &open["reason_code"];
        assert_eq!(code, "history", "ordinal {ordinal}: the open refusal");
    }
}

#[test]
fn a_failed_removal_of_the_custody_mark_is_reported() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    assert!(
        mark_cleared(dir, 1, Some(BOOT.to_owned())),
        "no mark stands"
    );
    super::measure::custody_begun(dir, BOOT, true).unwrap();
    assert!(mark_cleared(dir, 1, Some(BOOT.to_owned())));
    assert!(!custody_held(dir, BOOT));
    std::fs::create_dir(dir.join("cell-unstopped")).unwrap();
    std::fs::write(dir.join("cell-unstopped/kept"), b"").unwrap();
    assert!(!mark_cleared(dir, 1, Some(BOOT.to_owned())));
    assert!(!mark_cleared(dir, 1, None), "an unknown boot id");
}

fn bindable(base: &super::inputs::Base) -> Device {
    Device {
        serial: "vol0abc".to_owned(),
        namespace: "nvme1n1".to_owned(),
        size: base.bytes + (1 << 20),
        step: Binding::Bind,
        bound: None,
        resolved: None,
        boot: BOOT.to_owned(),
    }
}

#[test]
fn starts_admission_refuses_a_broken_history_before_its_claim_and_keeps_measures_files() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    std::fs::create_dir(dir.join("cell-start.1")).unwrap();
    let refused = admitted_start(&base, euid(), |_| Ok(bindable(&base))).err();
    assert!(refused.is_some_and(|(exit, _)| exit == 2));
    assert!(!dir.join("cell-identity").exists(), "no identity claimed");
    std::fs::remove_dir(dir.join("cell-start.1")).unwrap();
    std::fs::write(dir.join("cell-start.1"), b"{").unwrap();
    let (exit, refused) = admitted_start(&base, euid(), |_| Ok(bindable(&base)))
        .map(drop)
        .unwrap_err();
    assert_eq!(exit, 2, "a torn start record");
    assert!(refused.starts_with("KESTRIKE_CELL_STATE: "), "{refused}");
    assert!(!dir.join("cell-identity").exists(), "no identity claimed");
    let held = OwnerLock::acquire(dir).unwrap();
    let (exit, refused) = admitted_start(&base, euid(), |_| Ok(bindable(&base)))
        .map(drop)
        .unwrap_err();
    drop(held);
    assert_eq!(exit, 2, "a held owner lock");
    assert!(refused.contains("the owner lock"), "{refused}");
    started(&scratch.anchored(), 1);
    for name in ["cell-record", "cell-samples"] {
        std::fs::write(dir.join(name), b"an earlier measure's file\n").unwrap();
    }
    let (device, lock, next) = admitted_start(&base, euid(), |_| Ok(bindable(&base))).unwrap();
    assert_eq!((&device, next), (&bindable(&base), 2));
    assert!(dir.join("cell-identity").is_file());
    let host =
        super::measure_steps_tests::made_host(&dir.join("host"), "i-0123456789abcdef0", BOOT);
    let binder = super::binding::Binder::new(host, dir.to_owned());
    let mut now = counting();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let manifest = Record::sample().manifest();
    let bound = super::measure::bind(&device, &manifest, &binder, lock, limit, &base);
    let (why, _) = bound.as_ref().expect_err("the fake host shows no volume");
    let why = why.clone();
    let unasked = |_: Option<&super::binding::Recorded>| -> bool {
        panic!("a bind that moved nothing asks no release")
    };
    assert_eq!(prelaunch(bound, || Ok(()), unasked), Err(why));
    for name in ["cell-record", "cell-samples"] {
        let kept = std::fs::read(dir.join(name)).unwrap();
        assert_eq!(kept, b"an earlier measure's file\n", "{name}");
    }
}

#[test]
fn a_state_path_with_a_parent_step_is_refused_with_nothing_created() {
    let scratch = Scratch::new();
    let state = scratch.path().join("missing/../state");
    let refused = ruled_by(&base(&state), euid()).unwrap_err();
    assert_eq!(refused, "KESTRIKE_CELL_STATE: a path with no parent step");
    assert!(!scratch.path().join("missing").exists());
    assert!(!scratch.path().join("state").exists());

    let (scratch, mut vars) = launchable_in(private_scratch());
    let state = scratch.path().join("gone/../fresh");
    let named = state.to_str().unwrap().to_owned();
    vars.insert("KESTRIKE_CELL_STATE".to_owned(), named);
    let read = Exercise::read(&|name| vars.get(name).map(std::ffi::OsString::from)).unwrap();
    assert_eq!(read.base.state, state);
    let refused = ruled_by(&read.base, euid()).unwrap_err();
    assert_eq!(refused, "KESTRIKE_CELL_STATE: a path with no parent step");
    assert!(!scratch.path().join("gone").exists());
    assert!(!scratch.path().join("fresh").exists());
}

#[test]
fn a_start_that_cannot_launch_hands_a_moved_volume_back() {
    let why = "bind: refused".to_owned();
    let refused = |standing| Err::<&str, _>((why.clone(), standing));
    let (wrote, _) = (Record::sample().standing(super::binding::Check::Current)).unwrap();
    let misbound = Standing::Misbound(Box::new(wrote.clone()));
    for (bound, custody, exit, released) in [
        (Ok("the bind's value"), Ok(()), Ok("the bind's value"), None),
        (
            Ok("the bind's value"),
            Err("cell-unstopped: Other"),
            Err("cell-unstopped: Other".to_owned()),
            Some(None),
        ),
        (
            refused(Standing::Unrestored),
            Ok(()),
            Err(why.clone()),
            Some(None),
        ),
        (
            refused(misbound),
            Ok(()),
            Err(why.clone()),
            Some(Some(wrote.clone())),
        ),
        (refused(Standing::Published), Ok(()), Err(why.clone()), None),
        (refused(Standing::None), Ok(()), Err(why.clone()), None),
    ] {
        let mut asked = None;
        let custody = || custody.map_err(str::to_owned);
        let got = prelaunch(bound.clone(), custody, |wrote| {
            asked = Some(wrote.cloned());
            true
        });
        assert_eq!((got, asked), (exit, released), "{bound:?}");
    }
}

#[test]
fn stop_releases_only_a_binding_of_this_boot_and_reads_the_node_behind_any_other() {
    assert_eq!(settle_step(Ok(Some(true))), Settle::Release);
    assert_eq!(
        settle_step(Ok(Some(false))),
        Settle::Read,
        "an earlier boot"
    );
    assert_eq!(settle_step(Ok(None)), Settle::Read, "no mappings file");
    let refused = settle_step(Err("the mappings file: Io".to_owned()));
    assert_eq!(refused, Settle::Refuse("the mappings file: Io".to_owned()));
}

#[test]
fn stop_releases_in_a_window_of_its_own_behind_a_unit_that_outlives_its_wait() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut units = Fake {
        live: vec!["made-run-1-4-1".to_owned()],
        stopped: Vec::new(),
        lingering: u32::MAX,
    };
    let mut now = 0_u64;
    let mut clock = || {
        now += 30_000_000;
        Some(now)
    };
    let mut asked = None;
    let release = |limit| {
        asked = Some(limit);
        (true, None)
    };
    let stopped = stopped(&base, held_id(&base.state), &mut units, &mut clock, release);
    assert!(stopped.is_err_and(|why| why.contains("past the limit")));
    assert_eq!(asked, Some(180_000_000));
}

#[test]
fn stop_over_a_record_name_the_other_commands_refuse_ends_the_unit_releases_and_exits_1() {
    let names = [
        "",
        "cell-open.03",
        "cell-open.0",
        "cell-end.2",
        "cell-tenure.03",
        "cell-tenure.0",
        "cell-tenure.1",
    ];
    for name in names {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        let line = super::record::identity(&base, "vol-held", "nvme1n1");
        state::publish(
            &scratch.anchored(),
            super::record::IDENTITY,
            line.as_bytes(),
        )
        .unwrap();
        started(&scratch.anchored(), 1);
        let open = open_record(&base, 1, &opened(Opened::Warm));
        state::publish(
            &scratch.anchored(),
            &record_name("open", 1),
            open.as_bytes(),
        )
        .unwrap();
        let end = end_record(&base, 1, Ended::Clean);
        state::publish(&scratch.anchored(), &record_name("end", 1), end.as_bytes()).unwrap();
        if ["cell-end.2", "cell-tenure.1"].contains(&name) {
            std::fs::create_dir(dir.join(name)).unwrap();
        } else if !name.is_empty() {
            std::fs::write(dir.join(name), "no record\n").unwrap();
        }
        let mut units = Fake {
            live: vec!["made-run-1-4-1".to_owned()],
            stopped: Vec::new(),
            lingering: 0,
        };
        let mut released = None;
        let exit = stop_run(
            &base,
            &directory_held(&base.state),
            &mut units,
            &mut counting(),
            || {
                Ok(|serial: &str, _: u64| {
                    released = Some(serial.to_owned());
                    (true, None)
                })
            },
            (Some(BOOT), false),
        );
        assert_eq!(exit, i32::from(!name.is_empty()), "{name:?}");
        assert_eq!(units.stopped, ["made-run-1-4-1"], "{name}: the unit's end");
        assert_eq!(released.as_deref(), Some("vol-held"), "{name}: the release");
    }
}

#[test]
fn a_refusal_s_text_ends_with_the_first_line_of_its_reason() {
    use super::commands::closed;
    use super::exercise::USAGE;
    let rows = [
        ("KESTRIKE_CELL_STATE", "KESTRIKE_CELL_STATE"),
        (
            "KESTRIKE_CELL_KEYS: its rule\nand a second line",
            "KESTRIKE_CELL_KEYS: its rule",
        ),
        ("", ""),
    ];
    for (why, reason) in rows {
        let text = closed(why, USAGE);
        let last = format!("cell: refused with 2: {reason}");
        assert_eq!(text, format!("{why}\n{USAGE}\n{last}"), "{why:?}");
        assert_eq!(text.lines().last(), Some(last.as_str()), "{why:?}");
        assert_eq!(text.lines().next(), Some(reason), "{why:?}");
    }
    let source = include_str!("commands.rs");
    let sent = "fn usage(why: &str) -> i32 {\n    told(format_args!(\"{}\", closed(why, USAGE)));\n    2\n}\n";
    assert_eq!(source.matches(sent).count(), 1);
}

#[test]
fn one_start_of_a_state_directory_holds_its_start_lock() {
    use std::os::unix::fs::MetadataExt;
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    let held = lifecycle(dir).unwrap();
    let second = lifecycle(dir).map(drop).map_err(|error| error.kind());
    assert_eq!(second, Err(std::io::ErrorKind::WouldBlock));
    drop(held);
    assert!(lifecycle(dir).is_ok());
    assert!(dir.join(LIFECYCLE).is_file());
    assert_eq!(super::exercise::last_start(dir).unwrap(), 0);

    let busy = Err(std::io::ErrorKind::WouldBlock);
    let taken = || lifecycle(dir).map(drop).map_err(|error| error.kind());
    let (name, aside) = (dir.join(LIFECYCLE), dir.join("aside"));
    let ways: [(&str, &dyn Fn()); 3] = [
        ("removed", &|| std::fs::remove_file(&name).unwrap()),
        ("moved aside", &|| std::fs::rename(&name, &aside).unwrap()),
        ("replaced", &|| {
            std::fs::write(&aside, b"").unwrap();
            std::fs::rename(&aside, &name).unwrap();
        }),
    ];
    for (way, leave) in ways {
        let held = lifecycle(dir).unwrap();
        let first = std::fs::metadata(&name).unwrap().ino();
        leave();
        assert_eq!(taken(), busy, "{way}: a second command beside the holder");
        let stands = std::fs::metadata(&name).unwrap();
        assert!(stands.is_file() && stands.ino() != first, "{way}");
        assert_eq!(taken(), busy, "{way}: a third command, over the new file");
        drop(held);
        assert_eq!(taken(), Ok(()), "{way}: behind the holder's end");
        let _ = std::fs::remove_file(&aside);
    }
    let guard = std::fs::File::open(dir).unwrap();
    guard.try_lock().unwrap();
    let held = lifecycle(dir).expect("a directory whose own descriptor another holds by flock");
    assert_eq!(taken(), busy);
    drop((held, guard));
    let taking = std::fs::File::open(&name).unwrap();
    taking.try_lock().unwrap();
    assert_eq!(
        taken(),
        busy,
        "a lock file another descriptor holds by flock"
    );
    drop(taking);
    assert_eq!(taken(), Ok(()));
}

#[test]
fn the_start_lock_follows_no_link_and_takes_no_entry_that_is_no_regular_file() {
    use std::os::unix::fs::OpenOptionsExt;
    let _quiet = super::binding::spawn_quiet();
    let (scratch, other) = (Scratch::new(), Scratch::new());
    let (dir, target) = (scratch.path(), other.path().join(LIFECYCLE));
    let refusal = || {
        lifecycle(dir)
            .map(drop)
            .map_err(|error| error.raw_os_error())
    };
    std::os::unix::fs::symlink(&target, dir.join(LIFECYCLE)).unwrap();
    assert_eq!(refusal(), Err(Some(libc::ELOOP)), "a link to no file");
    assert!(!target.exists(), "the link's target is not made");
    let held = lifecycle(other.path()).unwrap();
    let linked = "a link to another directory's lock";
    assert_eq!(refusal(), Err(Some(libc::ELOOP)), "{linked}");
    drop(held);
    std::fs::remove_file(dir.join(LIFECYCLE)).unwrap();
    super::inputs_tests::fifo(&dir.join(LIFECYCLE));
    let mut reader = std::fs::OpenOptions::new();
    reader.read(true).custom_flags(libc::O_NONBLOCK);
    let reader = reader.open(dir.join(LIFECYCLE)).unwrap();
    let taken = lifecycle(dir).map(drop).map_err(|error| error.kind());
    let denied = std::io::ErrorKind::PermissionDenied;
    assert_eq!(taken, Err(denied), "a FIFO that a reader holds open");
    drop(reader);
}

#[test]
fn a_refused_release_still_waits_for_the_node_and_reads_it() {
    let mut clock = counting();
    let refused = || Err("release: the mappings file: mappings".to_owned());
    let mut reads = 0;
    let read = || {
        reads += 1;
        (reads > 1).then(|| "ok".to_owned())
    };
    let (label, kept) = settled_by(Settle::Release, refused, read, (&mut clock, u64::MAX));
    assert_eq!(label, "ok");
    assert_eq!(kept, Err("release: the mappings file: mappings".to_owned()));
    let freed = || Ok("ok".to_owned());
    let unread = || -> Option<String> { panic!("a proven release reads its own node") };
    let (label, kept) = settled_by(Settle::Release, freed, unread, (&mut clock, u64::MAX));
    assert_eq!((label.as_str(), kept), ("ok", Ok(())));
}

#[test]
fn a_node_that_never_returns_reads_unopened_with_no_mappings_file() {
    let mut now = 0_u64;
    let mut clock = || {
        now += 1_000_000;
        Some(now)
    };
    let unasked = || -> Released { panic!("no mappings file asks no release") };
    let (label, kept) = settled_by(Settle::Read, unasked, || None, (&mut clock, 2_500_000));
    assert_eq!(label, "Unopened");
    assert!(kept.is_err_and(|why| why.contains("did not return inside the limit")));
    let (label, kept) = settled_by(
        Settle::Read,
        unasked,
        || Some("ok".to_owned()),
        (&mut clock, u64::MAX),
    );
    assert_eq!((label.as_str(), kept), ("ok", Ok(())));
}

fn stopped_behind_a_stale_mapping(read: &str) -> (Result<i32, String>, String) {
    let (step, exit, out) = stopped_behind(|dir| Record::sample().write(dir), read);
    assert_eq!(
        step,
        Settle::Read,
        "the mappings file is of an earlier boot"
    );
    (exit, out)
}

fn stopped_behind(
    place: fn(&std::path::Path),
    read: &str,
) -> (Settle, Result<i32, String>, String) {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    place(&scratch.anchored());
    let pair = Some((Record::sample().pair().0.to_owned(), BOOT.to_owned()));
    let step = settle_of(dir, &sample_serial(), pair);
    let settle = step.clone();
    let mut units = Fake {
        live: Vec::new(),
        stopped: Vec::new(),
        lingering: 0,
    };
    let (mut clock, mut node_clock) = (counting(), counting());
    let unasked = || -> Released { panic!("a mapping of no current boot asks no release") };
    let mut out = Vec::new();
    let release = |limit| {
        let node = || Some(read.to_owned());
        released_by(
            (
                settled_by(step, unasked, node, (&mut node_clock, limit)),
                None,
            ),
            &mut out,
        )
    };
    let exit = stopped(&base, held_id(&base.state), &mut units, &mut clock, release);
    (settle, exit, String::from_utf8(out).unwrap())
}

#[test]
fn stop_behind_a_stale_mapping_exits_0_only_for_a_read_of_the_held_serial() {
    let (exit, out) = stopped_behind_a_stale_mapping("ok");
    assert_eq!(exit, Ok(0));
    assert!(out.contains(r#""kernel_read":"ok""#), "{out}");
}

#[test]
fn stop_behind_a_stale_mapping_settles_any_read_of_the_verified_node_and_prints_its_label() {
    let short = super::measure::read_label(Ok(512));
    let failed = super::measure::read_label(Err(std::io::Error::from_raw_os_error(libc::EIO)));
    assert_eq!(short, "Short 512", "the label of the node's short read");
    assert!(failed.ends_with(" errno 5"), "{failed}");
    for read in [short, failed] {
        let (exit, out) = stopped_behind_a_stale_mapping(&read);
        assert_eq!(exit, Ok(0), "{read}");
        assert!(out.contains(&format!(r#""kernel_read":"{read}""#)), "{out}");
    }
    let refused = Settle::Refuse("the mappings record names another volume".to_owned());
    let unasked = || -> Released { panic!("a refused mappings record asks no release") };
    let node = || Some("Short 512".to_owned());
    let (label, kept) = settled_by(refused, unasked, node, (&mut counting(), u64::MAX));
    assert_eq!(label, "Short 512");
    assert!(kept.is_err_and(|why| why.contains("another volume")));
}

fn sample_serial() -> String {
    let (recorded, _) = Record::sample().standing(Check::Boot).unwrap();
    recorded.serial().to_owned()
}

#[test]
fn stop_refuses_a_mappings_record_of_another_volume_whatever_its_boot() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path();
    Record::sample().write(&scratch.anchored());
    let sample = Record::sample();
    let (instance, boot) = sample.pair();
    let current = || Some((instance.to_owned(), boot.to_owned()));
    let earlier = || Some((instance.to_owned(), BOOT.to_owned()));
    assert_ne!(boot, BOOT);
    assert_eq!(settle_of(dir, &sample_serial(), current()), Settle::Release);
    assert_eq!(settle_of(dir, &sample_serial(), earlier()), Settle::Read);
    for pair in [current(), earlier()] {
        let step = settle_of(dir, "vol-other", pair);
        assert!(
            matches!(&step, Settle::Refuse(why) if why.contains("another volume")),
            "{step:?}"
        );
    }
    let unread = Settle::Refuse("the host's identity".to_owned());
    assert_eq!(settle_of(dir, &sample_serial(), None), unread);
}

#[test]
fn the_read_behind_a_release_with_no_record_holds_the_opened_node_to_the_held_serial() {
    use super::measure::{node_serial, shown_identity};
    let source = include_str!("measure.rs");
    let read = concat!(
        "pub(crate) fn unrecorded_read(host: &dyn Reads, serial: &str, ahead: Ahead<'_>) -> Option<String> {\n",
        "    if !ahead() {\n",
        "        return None;\n",
        "    }\n",
        "    let controller = host.resolved(serial).ok()?;\n",
        "    let open = Box::new(node_opened);\n",
        "    node_read(\n",
        "        host.host(),\n",
        "        controller.namespace(),\n",
        "        open,\n",
        "        |rdev| {\n",
        "            let sys = host.host().sys();\n",
        "            ahead() && shown_identity(sys, &node_serial(sys, rdev)).as_deref() == Some(serial)\n",
        "        },\n",
        "        ahead,\n",
        "    )\n",
        "}\n",
    );
    assert_eq!(source.matches(read).count(), 1);
    let settled = include_str!("commands.rs");
    let fallback = concat!(
        "        || match caller {\n",
        "            Some(expected) => recorded(binder, serial, expected, &|| inside(tick(), limit_us)),\n",
        "            None => Ok(unrecorded(binder, serial, &|| inside(tick(), limit_us))),\n",
        "        },\n",
    );
    assert_eq!(settled.matches(fallback).count(), 1);
    let reads = "    let settled = settled_on(binder, serial, whole, timed, (kernel_read, unrecorded_read));\n";
    assert_eq!(settled.matches(reads).count(), 1);
    let scratch = Scratch::new();
    let sys = scratch.path().join("sys");
    let rdev = libc::makedev(259, 3);
    let shown = node_serial(&sys, rdev);
    std::fs::create_dir_all(shown.parent().unwrap()).unwrap();
    std::fs::write(&shown, format!("{:<20}\n", "vol-held")).unwrap();
    let same = |rdev: u64, serial: &str| {
        shown_identity(&sys, &node_serial(&sys, rdev)).as_deref() == Some(serial)
    };
    assert!(same(rdev, "vol-held"));
    assert!(!same(rdev, "vol-other"), "another volume's node");
    assert!(!same(libc::makedev(259, 4), "vol-held"), "another node");
    let forms = [
        ("vol-held\n", true),
        ("vol-held", true),
        (" vol-held\n", false),
        ("\tvol-held\n", false),
        ("vol-held\t\n", false),
        ("vol-held\n\n", false),
    ];
    for (form, held) in forms {
        std::fs::write(&shown, form).unwrap();
        assert_eq!(same(rdev, "vol-held"), held, "{form:?}");
    }
}

/// With no current record under the lock, `settled_on` compares the node with the record its caller holds. It
/// returns `Unopened` if the node's capacity or namespace ID or the record's address differs, and `ok` for a
/// matching node. With no caller's record it compares the node's serial alone, including when the lock holds a
/// record of an earlier boot.
#[test]
fn the_read_behind_a_release_holds_the_opened_node_to_the_record_its_caller_holds() {
    use super::binding::{held, mappings_path, moved};
    use super::commands::{Owner, settled_on};
    use super::measure::{
        OpenedNode, Reads, kernel_node_by, node_entry, node_function, node_serial, shown_attribute,
    };
    const ELSEWHERE: &str = "0000:00:1d.0";
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let binder = bound.binder();
    let record = bound.recorded.clone();
    std::fs::remove_file(mappings_path(&bound.state)).unwrap();
    let rdev = libc::makedev(259, 3);
    std::fs::write(binder.host().sys().join("block/nvme1n1/dev"), "259:3\n").unwrap();
    let entry = node_entry(binder.host().sys(), rdev);
    std::fs::create_dir_all(entry.join("device/device")).unwrap();
    let at = |bdf: &str| {
        let function = format!("DRIVER=nvme\nPCI_SLOT_NAME={bdf}\n");
        std::fs::write(entry.join("device/device/uevent"), function).unwrap();
    };
    at(record.bdf());
    let node = |nsid: u32, bytes: u64, serial: &str| {
        std::fs::write(entry.join("nsid"), format!("{nsid}\n")).unwrap();
        std::fs::write(entry.join("size"), format!("{}\n", bytes / 512)).unwrap();
        std::fs::write(entry.join("device/serial"), format!("{serial:<20}\n")).unwrap();
    };
    let (opens, blocks) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let shape = std::cell::Cell::new((true, 4096));
    let recorded = |host: &dyn Reads, serial: &str, whole: &Recorded, _: &dyn Fn() -> bool| {
        let ((block, bytes), blocks, opens) = (shape.get(), blocks.clone(), opens.clone());
        let open = move |_: &Path| {
            opens.fetch_add(1, Ordering::Relaxed);
            let first_block = move |slice: &mut [u8]| -> std::io::Result<usize> {
                blocks.fetch_add(1, Ordering::Relaxed);
                let fits = (slice.len(), slice.as_ptr().align_offset(4096)) == (4096, 0);
                Ok(if fits { bytes } else { 0 })
            };
            let first_block = Box::new(first_block);
            Some(OpenedNode {
                rdev,
                block,
                first_block,
            })
        };
        kernel_node_by(host, serial, whole, Box::new(open), super::measure::NO_END)
            .map(|node| node.and_then(|read| read(super::measure::NO_END)))
    };
    let unrecorded = |host: &dyn Reads, serial: &str, _: &dyn Fn() -> bool| {
        let sys = host.host().sys();
        let shown = shown_attribute(sys, &node_serial(sys, rdev));
        (host.resolved(serial).is_ok() && shown.as_deref() == Some(serial)).then(|| "ok".to_owned())
    };
    let settle = |binder: &dyn Owner, whole: Option<&Recorded>| {
        let mut clock = counting();
        let reads = (&recorded, &unrecorded);
        let ((label, settled), _) = settled_on(binder, SERIAL, whole, (&mut clock, 4), reads);
        let opened = opens.swap(0, Ordering::Relaxed) > 0;
        (
            label,
            settled.is_ok(),
            opened,
            blocks.swap(0, Ordering::Relaxed),
        )
    };
    let (ok, unopened) = (
        ("ok".to_owned(), true, true, 1),
        ("Unopened".to_owned(), false, true, 0),
    );
    let (refused, alone) = (
        ("Unopened".to_owned(), false, false, 0),
        ("ok".to_owned(), true, false, 0),
    );
    let (nsid, bytes) = (record.nsid(), record.capacity());
    node(nsid, bytes, SERIAL);
    assert_eq!(settle(&binder, Some(&record)), ok, "the record's node");
    shape.set((false, 4096));
    let unblocked = settle(&binder, Some(&record));
    assert_eq!(
        unblocked, unopened,
        "an opened file that is no block device"
    );
    shape.set((true, 512));
    let short = ("Short 512".to_owned(), true, true, 1);
    assert_eq!(settle(&binder, Some(&record)), short, "a short first block");
    shape.set((true, 4096));
    let elsewhere = moved(&record, ELSEWHERE);
    assert_eq!(settle(&binder, Some(&elsewhere)), refused, "an address");
    at(ELSEWHERE);
    assert_eq!(settle(&binder, Some(&record)), unopened, "a node's address");
    at(record.bdf());
    let device = entry.join("device");
    let controller = entry.join("nvme1");
    std::fs::rename(&device, &controller).unwrap();
    let subsystem = (binder.host().sys()).join("devices/virtual/nvme-subsystem/nvme-subsys1");
    std::fs::create_dir_all(&subsystem).unwrap();
    std::fs::write(subsystem.join("serial"), format!("{SERIAL:<20}\n")).unwrap();
    std::os::unix::fs::symlink(&controller, subsystem.join("nvme1")).unwrap();
    std::os::unix::fs::symlink(&subsystem, &device).unwrap();
    let sys = binder.host().sys();
    let shown = shown_attribute(sys, &node_serial(sys, rdev));
    assert_eq!(
        (shown.as_deref(), node_function(sys, rdev)),
        (Some(SERIAL), None)
    );
    let under = settle(&binder, Some(&record));
    let message = "a node entry under its subsystem beside the controller's listing";
    assert_eq!(under, unopened, "{message}");
    std::fs::remove_file(&device).unwrap();
    std::fs::rename(&controller, &device).unwrap();
    assert_eq!(
        settle(&binder, Some(&record)),
        ok,
        "the entry under its controller"
    );
    node(nsid, bytes / 2, SERIAL);
    assert_eq!(settle(&binder, Some(&record)), unopened, "a capacity");
    assert_eq!(settle(&binder, None), alone, "no record: the serial alone");
    node(nsid + 1, bytes, SERIAL);
    assert_eq!(settle(&binder, Some(&record)), unopened, "a namespace");
    node(nsid, bytes, SERIAL);
    let renamed = Scratch::new();
    let other = bound.mappings.swapped(THIRD_SERIAL, record.bdf());
    other.write(&renamed.anchored());
    let (other, _) = held(&locked(renamed.path()), bound.mappings.pair())
        .unwrap()
        .unwrap();
    assert_eq!(settle(&binder, Some(&other)), refused, "a record's serial");
    node(nsid, bytes, THIRD_SERIAL);
    assert_eq!(settle(&binder, Some(&record)), unopened, "a node's serial");
    assert_eq!(settle(&binder, None), refused, "no record: a serial");

    bound.mappings.write(&bound.held());
    let boot = binder.host().proc().join("sys/kernel/random/boot_id");
    std::fs::write(boot, BOOT).unwrap();
    let whole = Told(
        bound.binder(),
        Ok(None),
        Default::default(),
        Seams::default(),
    );
    node(nsid, bytes / 2, SERIAL);
    assert_eq!(settle(&whole, None), alone, "a record of an earlier boot");
    assert_eq!(*whole.2.borrow(), ["state_dir", "held", "resolved"]);
}

#[test]
fn the_settle_releases_with_the_caller_s_record_or_the_one_its_step_read_under_the_given_clock_and_read()
 {
    use super::binding::held;
    use super::commands::settled_on;
    use super::measure::Reads;
    let _quiet = super::binding::spawn_quiet();
    let read = |_: &dyn Reads, _: &str, whole: &Recorded, _: &dyn Fn() -> bool| {
        Ok(Some(whole.serial().to_owned()))
    };
    let unread = |_: &dyn Reads, _: &str, _: &dyn Fn() -> bool| -> Option<String> {
        panic!("a release answers")
    };
    for caller_holds in [false, true] {
        let bound = Bound::on("nvme");
        let (record, current) = held(&locked(&bound.state), bound.mappings.pair())
            .unwrap()
            .unwrap();
        assert!(current);
        let binder = Told(
            bound.binder(),
            Ok(None),
            Default::default(),
            Seams::default(),
        );
        let caller = caller_holds.then_some(&record);
        let mut clock = counting();
        let (settled, _) = settled_on(&binder, SERIAL, caller, (&mut clock, 4), (read, unread));
        assert_eq!(settled, (SERIAL.to_owned(), Ok(())), "{caller_holds}");
        let steps = ["state_dir", "held", "release_under whole"];
        assert_eq!(*binder.2.borrow(), steps, "{caller_holds}");
        assert_eq!(
            bound.record(),
            None,
            "{caller_holds}: the release removed the record"
        );
        assert_eq!(clock(), Some(3), "the wait's reading and the settle's");
    }
}

/// `settled_on` returns `ok` after one first-block read when the node matches the record and its `rdev` matches the namespace's `dev` entry. A namespace ID or `rdev` mismatch yields `Unopened` and a timeout with zero first-block reads.
#[test]
fn the_label_of_the_settle_s_release_comes_from_the_recorded_read_through_its_checks() {
    use super::commands::settled_on;
    use super::measure::{OpenedNode, Reads, kernel_node_by, node_entry, same_node};
    let _quiet = super::binding::spawn_quiet();
    let rdev = libc::makedev(259, 3);
    let rows = [
        ("every attribute the record's", 0, rdev, true),
        ("another namespace ID", 1, rdev, false),
        ("another block number", 0, libc::makedev(259, 4), false),
    ];
    for (row, nsid_offset, number, labelled) in rows {
        let bound = Bound::on("nvme");
        let (binder, record) = (bound.binder(), &bound.recorded);
        let sys = binder.host().sys();
        let write = |path: std::path::PathBuf, text: String| {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(sys.join("block/nvme1n1/dev"), "259:3\n".to_owned());
        let entry = node_entry(sys, number);
        let nsid = record.nsid() + nsid_offset;
        write(entry.join("nsid"), format!("{nsid}\n"));
        write(entry.join("size"), format!("{}\n", record.capacity() / 512));
        write(entry.join("device/serial"), format!("{SERIAL:<20}\n"));
        let function = format!("PCI_SLOT_NAME={}\n", record.bdf());
        write(entry.join("device/device/uevent"), function);
        let entered = same_node(sys, number, SERIAL, record);
        assert_eq!(
            entered,
            nsid_offset == 0,
            "{row}: the opened number's entry"
        );
        let reads = Arc::new(AtomicUsize::new(0));
        let read = |host: &dyn Reads, serial: &str, whole: &Recorded, _: &dyn Fn() -> bool| {
            let reads = reads.clone();
            let open = move |_: &Path| {
                let first_block = move |block: &mut [u8]| -> std::io::Result<usize> {
                    reads.fetch_add(1, Ordering::Relaxed);
                    let aligned = block.as_ptr().align_offset(4096) == 0;
                    Ok(if aligned { block.len() } else { 0 })
                };
                let first_block = Box::new(first_block);
                Some(OpenedNode {
                    rdev: number,
                    block: true,
                    first_block,
                })
            };
            kernel_node_by(host, serial, whole, Box::new(open), super::measure::NO_END)
                .map(|node| node.and_then(|read| read(super::measure::NO_END)))
        };
        let unread = |_: &dyn Reads, _: &str, _: &dyn Fn() -> bool| -> Option<String> {
            panic!("a release answers")
        };
        let mut clock = counting();
        let ((label, settled), _) =
            settled_on(&binder, SERIAL, None, (&mut clock, 4), (read, unread));
        assert_eq!(
            bound.record(),
            None,
            "{row}: the release removed the record"
        );
        let blocks = reads.load(Ordering::Relaxed);
        if labelled {
            assert_eq!(
                (label.as_str(), settled, blocks),
                ("ok", Ok(()), 1),
                "{row}"
            );
            continue;
        }
        assert_eq!((label.as_str(), blocks), ("Unopened", 0), "{row}");
        let why = settled.unwrap_err();
        assert!(
            why.contains("did not return inside the limit"),
            "{row}: {why}"
        );
    }
}

/// `stop` releases only the record that the settle step reads under the owner lock. If a replacement for the same
/// serial appears after the read, the release reports `mappings-volume` and preserves the replacement and its driver
/// override.
#[test]
fn a_record_replaced_behind_the_settle_step_s_read_is_refused_by_stop_s_release() {
    use super::commands::settled_on;
    use super::measure::Reads;
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let swapped = std::cell::RefCell::new(None);
    let swap = || {
        swapped.replace(Some(replaced(&bound)));
    };
    let seams = Seams {
        hook: Some(&swap),
        ..Seams::default()
    };
    let binder = Told(bound.binder(), Ok(None), Default::default(), seams);
    let read = |_: &dyn Reads, _: &str, _: &Recorded, _: &dyn Fn() -> bool| Ok(None);
    let unread = |_: &dyn Reads, _: &str, _: &dyn Fn() -> bool| -> Option<String> { None };
    let mut clock = counting();
    let ((label, settled), _) = settled_on(&binder, SERIAL, None, (&mut clock, 4), (read, unread));
    assert_eq!(label, "Unopened");
    let why = settled.unwrap_err();
    assert!(why.contains("the mappings file: mappings-volume"), "{why}");
    let steps = [
        "state_dir",
        "held",
        "release_under whole",
        "refused mappings-volume",
    ];
    assert_eq!(*binder.2.borrow(), steps);
    replacement_stands(&bound, swapped.take().unwrap());

    let source = include_str!("commands.rs");
    let tokens = |text: &str| crate::oracle::guard_tests::tokens(text).concat();
    let body = |from: &str| {
        let text = &source[source.find(from).unwrap()..];
        tokens(&text[..text.find("\n}\n").unwrap()])
    };
    let settle = body("\npub(crate) fn settled_on(");
    let whole = "letwhole=caller.or(read.as_ref());";
    assert_eq!(settle.matches(whole).count(), 1, "{settle}");
    let stop = body("\npub(crate) fn stop_by(");
    let release = "released(&*binder,serial,None,(&mutread,limit),base.limit_s)";
    assert_eq!(stop.matches(release).count(), 1, "{stop}");
    let owner = body("pub(crate) trait Owner: Steps {");
    assert!(
        owner.ends_with("fnwaits_behind_its_bind(&self)->bool;"),
        "{owner}"
    );
    assert!(!source.contains("releases_whole"));
}

#[test]
fn a_replacement_that_differs_in_one_field_alone_is_refused_by_stop_s_release() {
    use super::binding::mappings_path;
    use super::commands::settled_on;
    use super::measure::Reads;
    let _quiet = super::binding::spawn_quiet();
    let fields = [
        ("nvme.nsid", "2"),
        ("nvme.sector_size", "4096"),
        ("nvme.capacity", "1073741824"),
        ("nvme.original_override", "vfio-pci"),
        ("nvme.pci", "1d0f:8062"),
        ("wc.patch", "wc-2"),
    ];
    for (field, value) in fields {
        let bound = Bound::on("nvme");
        let path = mappings_path(&bound.state);
        let own = |line: &&str| line.split_once('=').is_some_and(|(name, _)| name == field);
        let written = std::fs::read_to_string(&path).unwrap();
        if !written.lines().any(|line| own(&line)) {
            assert_eq!(
                field, "nvme.pci",
                "each form of the record holds every other field: {written}"
            );
            continue;
        }
        let held = mappings_path(&bound.held());
        let restate = || super::binding_tests::restated(&held, field, value);
        let seams = Seams {
            hook: Some(&restate),
            ..Seams::default()
        };
        let binder = Told(bound.binder(), Ok(None), Default::default(), seams);
        let read = |_: &dyn Reads, _: &str, _: &Recorded, _: &dyn Fn() -> bool| Ok(None);
        let unread = |_: &dyn Reads, _: &str, _: &dyn Fn() -> bool| -> Option<String> { None };
        let mut clock = counting();
        let ((label, settled), _) =
            settled_on(&binder, SERIAL, None, (&mut clock, 4), (read, unread));
        assert_eq!(label, "Unopened", "{field}");
        let why = settled.unwrap_err();
        assert!(
            why.contains("the mappings file: mappings-volume"),
            "{field}: {why}"
        );
        let steps = [
            "state_dir",
            "held",
            "release_under whole",
            "refused mappings-volume",
        ];
        assert_eq!(*binder.2.borrow(), steps, "{field}");
        let stands = std::fs::read_to_string(&path).unwrap();
        let replaced = written.lines().map(|line| match own(&line) {
            true => format!("{field}={value}\n"),
            false => format!("{line}\n"),
        });
        assert_ne!(stands, written, "{field}: the replacement was written");
        assert_eq!(
            stands,
            replaced.collect::<String>(),
            "{field}: the replacement stands whole"
        );
        let unrestored = (UNRESTORED.to_owned(), UNRESTORED.to_owned());
        assert_eq!(bound.overrides(), unrestored, "{field}");
    }
}

struct Opens(std::fs::File);

impl Opens {
    fn watching(file: &Path) -> Self {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        use std::os::unix::ffi::OsStrExt;
        let refused = || -> ! {
            let error = std::io::Error::last_os_error();
            let named = file.display();
            panic!(
                "premise: the kernel grants an inotify watch of {named}; it refused one: {error}"
            )
        };
        // SAFETY: `inotify_init1` takes its flags by value.
        let created = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
        if created < 0 {
            refused();
        }
        // SAFETY: `inotify_init1` returned `created` as a fresh descriptor, and `OwnedFd` takes sole ownership.
        let queue = unsafe { OwnedFd::from_raw_fd(created) };
        let name = std::ffi::CString::new(file.as_os_str().as_bytes()).unwrap();
        // The kernel coalesces consecutive identical unread events. An intervening IN_CLOSE_WRITE keeps two IN_OPEN
        // events distinct.
        let mask = libc::IN_OPEN | libc::IN_CLOSE_WRITE;
        // SAFETY: `name` is a NUL-terminated string that outlives the call.
        if unsafe { libc::inotify_add_watch(queue.as_raw_fd(), name.as_ptr(), mask) } < 0 {
            refused();
        }
        Self(queue.into())
    }

    /// An inotify event for a watched file has a zero-length name field, so the 16-byte header is the entire
    /// record. The mask occupies bytes 4..8.
    fn taken(&self) -> usize {
        use std::io::Read;
        let mut events = [0u8; 4096];
        let read = match (&self.0).read(&mut events) {
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => 0,
            Err(error) => panic!("the watch's queue: {:?}", error.kind()),
        };
        let opened = |event: &&[u8; 16]| {
            let mask = u32::from_ne_bytes([event[4], event[5], event[6], event[7]]);
            mask & libc::IN_OPEN != 0
        };
        let (whole, _) = events[..read].as_chunks::<16>();
        whole.iter().filter(opened).count()
    }
}

/// `settled_on` holds one owner lock from the mappings record's read through its release. Where a second holder has
/// that lock, `settled_on` reports `WouldBlock` and preserves the mappings record and the device's overrides.
#[test]
fn the_settle_reads_and_releases_under_one_owner_lock_and_a_second_holder_refuses_it() {
    use super::commands::settled_on;
    use super::measure::Reads;
    let _quiet = super::binding::spawn_quiet();
    let read = |_: &dyn Reads, _: &str, whole: &Recorded, _: &dyn Fn() -> bool| {
        Ok(Some(whole.serial().to_owned()))
    };
    let unread = |_: &dyn Reads, _: &str, _: &dyn Fn() -> bool| -> Option<String> { None };
    let unrestored = (UNRESTORED.to_owned(), UNRESTORED.to_owned());

    let bound = Bound::on("nvme");
    let entry = bound.state.join(super::exercise::OWNER_LOCK);
    let opens = Opens::watching(&entry);
    let barred = || {
        std::fs::remove_file(&entry).unwrap();
        std::fs::create_dir(&entry).unwrap();
    };
    let seams = Seams {
        hook: Some(&barred),
        ..Seams::default()
    };
    let binder = Told(bound.binder(), Ok(None), Default::default(), seams);
    let (settled, held) = settled_on(&binder, SERIAL, None, (&mut counting(), 4), (read, unread));
    assert_eq!(
        opens.taken(),
        1,
        "one open of the lock's file from held_dir through the release"
    );
    let acquired = OwnerLock::acquire(&bound.state).map(drop);
    assert!(
        acquired.is_err(),
        "the lock entry is barred behind the read"
    );
    assert_eq!(
        settled,
        (SERIAL.to_owned(), Ok(())),
        "one lock from the read through the release"
    );
    assert_eq!(
        *binder.2.borrow(),
        ["state_dir", "held", "release_under whole"]
    );
    assert_eq!(held, Some(held_id(&bound.state)));
    assert_eq!(bound.record(), None, "the release removed the record");
    let restored = (RESTORED.to_owned(), UNRESTORED.to_owned());
    assert_eq!(bound.overrides(), restored);
    std::fs::remove_dir(&entry).unwrap();

    let bound = Bound::on("nvme");
    let stood = bound.record();
    let binder = Told(
        bound.binder(),
        Ok(None),
        Default::default(),
        Seams::default(),
    );
    let second = locked(&bound.state);
    let ((label, settled), held) =
        settled_on(&binder, SERIAL, None, (&mut counting(), 4), (read, unread));
    drop(second);
    let why = settled.unwrap_err();
    assert!(why.starts_with("the owner lock: WouldBlock"), "{why}");
    assert_eq!((label.as_str(), held), ("Unopened", None));
    assert_eq!(*binder.2.borrow(), ["state_dir"], "no read and no release");
    assert_eq!(bound.record(), stood, "the record stands");
    assert_eq!(bound.overrides(), unrestored);
}

/// When the mappings record names another volume, `settled_on` drops the owner lock before the node read and
/// returns the directory `held_dir` admitted under that lock. The mappings record and the device's overrides stand.
#[test]
fn a_settle_step_refused_under_its_owner_lock_frees_the_lock_ahead_of_its_node_read() {
    use super::commands::settled_on;
    use super::measure::Reads;
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let stood = bound.record();
    let binder = Told(
        bound.binder(),
        Ok(None),
        Default::default(),
        Seams::default(),
    );
    let unasked =
        |_: &dyn Reads, _: &str, _: &Recorded, _: &dyn Fn() -> bool| -> Result<_, String> {
            panic!("the caller gives no record, so the node read compares with the serial")
        };
    let node = |_: &dyn Reads, _: &str, _: &dyn Fn() -> bool| {
        let free = OwnerLock::acquire(&bound.state)
            .map(drop)
            .map_err(|error| error.kind());
        assert_eq!(free, Ok(()), "the owner lock at the node read");
        Some("ok".to_owned())
    };
    let (settled, held) = settled_on(
        &binder,
        THIRD_SERIAL,
        None,
        (&mut counting(), 4),
        (unasked, node),
    );
    let refused = Err("the mappings record names another volume".to_owned());
    assert_eq!(settled, ("ok".to_owned(), refused));
    assert_eq!(*binder.2.borrow(), ["state_dir", "held"], "no release");
    assert_eq!(held, Some(held_id(&bound.state)));
    assert_eq!(bound.record(), stood, "the record stands");
    let unrestored = (UNRESTORED.to_owned(), UNRESTORED.to_owned());
    assert_eq!(bound.overrides(), unrestored);
}

#[test]
fn a_state_path_that_held_dir_refuses_under_the_owner_lock_ends_the_owner_and_stop_with_no_record_and_no_release()
 {
    use super::binding::Binder;
    use super::commands::{pinned, settled_on};
    use super::measure::Reads;
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let (dir, aside) = (bound.state.as_path(), Scratch::new());
    let link = aside.path().join("state");
    std::os::unix::fs::symlink(dir, &link).unwrap();
    let given = base(&link);
    started(dir, 1);
    let identity = super::record::identity(&base(dir), SERIAL, "nvme1n1");
    state::publish(dir, super::record::IDENTITY, identity.as_bytes()).unwrap();
    let owner = |base: &super::inputs::Base| {
        let entered = std::cell::Cell::new(false);
        let exit = owned(base, 1, |_| {
            entered.set(true);
            true
        });
        (exit, entered.get())
    };

    let before = tree(dir);
    assert_eq!(owner(&given), (1, false), "the owner through the link");
    assert_eq!(tree(dir), before, "the owner wrote no record");
    let opened = state_held(dir, euid()).unwrap();
    std::fs::set_permissions(dir, Permissions::from_mode(0o750)).unwrap();
    let widened = owner(&base(&pinned(&opened)));
    std::fs::set_permissions(dir, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        widened,
        (1, false),
        "the owner on its pin, the directory widened"
    );
    assert_eq!(tree(dir), before, "the owner wrote no record");

    const PRIVATE: &str = "the state directory is no private directory";
    let read = |_: &dyn Reads, _: &str, _: &Recorded, _: &dyn Fn() -> bool| Ok(None);
    let unread = |_: &dyn Reads, _: &str, _: &dyn Fn() -> bool| -> Option<String> { None };
    let stop = |state: &Path| {
        let at = Binder::new(bound.binder().host().clone(), state.to_owned());
        let binder = Told(at, Ok(None), Default::default(), Seams::default());
        let seen = std::cell::RefCell::new(None);
        let release = |serial: &str, limit| {
            let node: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut stepping(20_000_000), limit);
            let settled = settled_on(&binder, serial, None, node, (read, unread));
            let refused = settled.0.1.clone().err();
            *seen.borrow_mut() = Some((
                refused.is_some_and(|why| why.starts_with(PRIVATE)),
                settled.1.is_some(),
            ));
            released_by(settled, &mut Vec::new())
        };
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let custody = (Some(BOOT), false);
        let held = directory_held(dir);
        let exit = stop_run(
            &base(state),
            &held,
            &mut units,
            &mut counting(),
            || Ok(release),
            custody,
        );
        let steps = binder.2.borrow().clone();
        (exit, steps, seen.into_inner())
    };
    let (stood, unrestored) = (
        bound.record(),
        (UNRESTORED.to_owned(), UNRESTORED.to_owned()),
    );
    let refused = Some((true, false));
    assert_eq!(
        stop(&link),
        (1, vec!["state_dir"], refused),
        "stop asked no release: held_dir refused and admitted no directory"
    );
    assert_eq!(bound.record(), stood, "the record stands");
    assert_eq!(bound.overrides(), unrestored);
    std::fs::set_permissions(dir, Permissions::from_mode(0o750)).unwrap();
    let widened = stop(dir);
    std::fs::set_permissions(dir, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        widened,
        (1, vec!["state_dir"], refused),
        "stop, the directory widened: held_dir refused and admitted no directory"
    );
    assert_eq!(bound.record(), stood, "the record stands");
    assert_eq!(bound.overrides(), unrestored);

    let released = vec!["state_dir", "held", "release_under whole"];
    let (exit, steps, seen) = stop(dir);
    assert_eq!(
        (exit, steps, seen.map(|(_, held)| held)),
        (1, released, Some(true)),
        "stop by the directory's own path releases"
    );
    assert_eq!(bound.record(), None, "the release removed the record");
    let opens = Opens::watching(&dir.join(super::exercise::OWNER_LOCK));
    assert_eq!(
        owner(&base(&pinned(&opened))),
        (0, true),
        "the owner on its pin enters"
    );
    assert_eq!(
        opens.taken(),
        1,
        "one open of the lock's file from the owner's held_dir through its tenure"
    );
}

const STALLED_OWNER_REFUSAL: &str = "KESTRIKE_CELL_CASE_STALLED_OWNER_REFUSAL";

#[test]
fn an_owner_that_held_dir_refuses_reports_its_text_and_one_whose_lock_is_refused_reports_another_owner()
 {
    if let Some(root) = stalled_child_root(STALLED_OWNER_REFUSAL) {
        return owner_refusal_child(&root);
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "an_owner_that_held_dir_refuses_reports_its_text_and_one_whose_lock_is_refused_reports_another_owner",
    );
    let rows = [
        (
            "link",
            "start 1: the state directory is no private directory",
        ),
        ("barred", "start 1 is another owner's or none's: lock"),
    ];
    let scratch = Scratch::new();
    for (row, why) in rows {
        let root = scratch.path().join(row);
        let state = root.join("state");
        super::owner_tests::private(&root);
        super::owner_tests::private(&state);
        let entry = state.join(super::exercise::OWNER_LOCK);
        match row == "link" {
            true => std::os::unix::fs::symlink(&state, root.join("given")).unwrap(),
            false => std::fs::create_dir(&entry).unwrap(),
        }
        let (said, ended) = stalled(case, (STALLED_OWNER_REFUSAL, &root), || Ok(()));
        assert!(ended.success(), "{row}: {ended}");
        assert_eq!(said, format!("cell: {why}\n"), "{row}");
        let exit = std::fs::read_to_string(root.join("ended")).ok();
        assert_eq!(exit.as_deref(), Some("1"), "{row}: the owner's exit");
        assert!(!root.join("entered").exists(), "{row}: no tenure ran");
        let held: Vec<_> = (std::fs::read_dir(&state).unwrap())
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(held, [entry], "{row}: the owner wrote no record");
    }
}

fn owner_refusal_child(root: &Path) {
    let given = match root.file_name() == Some("link".as_ref()) {
        true => root.join("given"),
        false => root.join("state"),
    };
    super::owner_tests::put(&root.join("held"), b"").unwrap();
    let exit = owned(&base(&given), 1, |_| {
        super::owner_tests::put(&root.join("entered"), b"").unwrap();
        true
    });
    super::owner_tests::put(&root.join("ended"), exit.to_string().as_bytes()).unwrap();
}

/// Retargeting the link makes `given` resolve to `second`, while `first()` still names the directory `given`
/// resolved to at the start.
struct TwoDirectories {
    bound: Bound,
    parents: Scratch,
    link: std::path::PathBuf,
    given: std::path::PathBuf,
    second: std::path::PathBuf,
}

impl TwoDirectories {
    fn under(parents: Scratch) -> Self {
        let bound = Bound::under(Scratch::under(parents.path()), "nvme");
        let other = parents.path().join("other");
        super::owner_tests::private(&other);
        let second = other.join("state");
        super::owner_tests::private(&second);
        let link = parents.path().join("link");
        std::os::unix::fs::symlink(bound.state.parent().unwrap(), &link).unwrap();
        Self {
            bound,
            parents,
            given: link.join("state"),
            link,
            second,
        }
    }

    fn first(&self) -> &Path {
        &self.bound.state
    }

    fn boot(&self) -> String {
        self.bound.mappings.pair().1.to_owned()
    }

    fn moved(&self) {
        std::fs::remove_file(&self.link).unwrap();
        std::os::unix::fs::symlink(self.second.parent().unwrap(), &self.link).unwrap();
    }

    fn handed_back(&self, row: &str) {
        assert_eq!(
            self.bound.record(),
            None,
            "{row}: the first record is released"
        );
        let restored = (RESTORED.to_owned(), UNRESTORED.to_owned());
        assert_eq!(self.bound.overrides(), restored, "{row}");
    }

    fn binder<'h>(&self, seams: Seams<'h>) -> Told<'h> {
        let at_given =
            super::binding::Binder::new(self.bound.binder().host().clone(), self.given.clone());
        Told(at_given, Ok(None), Default::default(), seams)
    }
}

fn ended_in(dir: &Path, ended: Ended) {
    let base = base(dir);
    let identity = super::record::identity(&base, SERIAL, "nvme1n1");
    state::publish(dir, super::record::IDENTITY, identity.as_bytes()).unwrap();
    started(dir, 1);
    tenured(dir, &base, 1);
    let open = open_record(&base, 1, &opened(Opened::Warm));
    state::publish(dir, &record_name("open", 1), open.as_bytes()).unwrap();
    readied(&base, 1, &loaded_digest()).unwrap();
    let end = end_record(&base, 1, ended);
    state::publish(dir, &record_name("end", 1), end.as_bytes()).unwrap();
}

#[test]
fn stop_reads_its_end_record_and_its_custody_in_the_directory_its_settle_step_released() {
    use super::binding::mappings_path;
    use super::commands::settled_on;
    use super::measure::Reads;
    let _quiet = super::binding::spawn_quiet();
    let rows = [
        (
            "the end record",
            (Ended::Clean, Ended::Failed),
            (false, false),
            true,
            0,
        ),
        (
            "the first directory's failed end",
            (Ended::Failed, Ended::Clean),
            (false, false),
            true,
            1,
        ),
        (
            "the custody read",
            (Ended::Clean, Ended::Clean),
            (false, true),
            true,
            0,
        ),
        (
            "a step that reads the block node alone",
            (Ended::Clean, Ended::Failed),
            (false, false),
            false,
            0,
        ),
        (
            "the step's directory's custody mark",
            (Ended::Clean, Ended::Clean),
            (true, false),
            false,
            1,
        ),
    ];
    for (row, (first_end, second_end), (first_marked, second_marked), recorded, stopped_with) in
        rows
    {
        let two = TwoDirectories::under(Scratch::new());
        let boot = two.boot();
        ended_in(two.first(), first_end);
        ended_in(&two.second, second_end);
        for (marked, dir) in [
            (first_marked, two.first()),
            (second_marked, two.second.as_path()),
        ] {
            if marked {
                super::measure::mark(dir, &boot).unwrap();
            }
        }
        if !recorded {
            std::fs::remove_file(mappings_path(two.first())).unwrap();
        }
        let before = tree(&two.second);
        let binder = two.binder(Seams::default());
        let moves = std::cell::Cell::new(0);
        let moving = || {
            if moves.replace(moves.get() + 1) == 0 {
                two.moved();
            }
            Some("ok".to_owned())
        };
        let read = |_: &dyn Reads, _: &str, _: &Recorded, _: &dyn Fn() -> bool| Ok(moving());
        let unread = |_: &dyn Reads, _: &str, _: &dyn Fn() -> bool| {
            let free = OwnerLock::acquire(two.first())
                .map(drop)
                .map_err(|error| error.kind());
            assert_eq!(free, Ok(()), "{row}: the owner lock at the node read");
            moving()
        };
        let mut out = Vec::new();
        let release = |serial: &str, limit| {
            let node: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut counting(), limit);
            let settled = settled_on(&binder, serial, None, node, (read, unread));
            released_by(settled, &mut out)
        };
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let custody = (Some(boot.as_str()), false);
        let exit = stop_run(
            &base(&two.given),
            &directory_held(&two.given),
            &mut units,
            &mut counting(),
            || Ok(release),
            custody,
        );
        assert_eq!(
            (exit, moves.get()),
            (stopped_with, 1),
            "{row}: the first directory's exit"
        );
        let mut steps = vec!["state_dir", "held"];
        steps.extend(recorded.then_some("release_under whole"));
        assert_eq!(*binder.2.borrow(), steps, "{row}");
        assert_eq!(
            std::fs::canonicalize(&two.given).ok(),
            std::fs::canonicalize(&two.second).ok(),
            "{row}: the given path names the second directory"
        );
        if recorded {
            two.handed_back(row);
        }
        assert_eq!(tree(&two.second), before, "{row}: the second directory");
    }

    let two = TwoDirectories::under(Scratch::new());
    let stood = two.bound.record();
    let moved = || two.moved();
    let binder = two.binder(Seams {
        hook: Some(&moved),
        ..Seams::default()
    });
    let before = tree(&two.second);
    let freed = std::cell::RefCell::new(None);
    let release = |_| {
        let node: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut stepping(20_000_000), 60_000_000);
        let step = super::commands::released(&binder, SERIAL, None, node, 60);
        *freed.borrow_mut() = Some(step);
        step
    };
    let mut units = Fake {
        live: Vec::new(),
        stopped: Vec::new(),
        lingering: 0,
    };
    let given = base(&two.given);
    let state = held_id(&given.state);
    let stopped = stopped(&given, state, &mut units, &mut counting(), release);
    let row = "a link moved behind the settle step's read";
    let first = held_id(two.first());
    assert_eq!(
        (freed.into_inner(), stopped),
        (Some((false, Some(first))), Ok(1)),
        "{row}: the refused release names the step's directory, and stop ends at 1"
    );
    let steps = binder.2.borrow();
    let releases: Vec<_> = (steps.iter())
        .filter(|step| step.starts_with("release"))
        .collect();
    assert_eq!(steps[..2], ["state_dir", "held"], "{row}: {steps:?}");
    assert_eq!(releases, [&"release_under whole"], "{row}: {steps:?}");
    assert_eq!(two.bound.record(), stood, "{row}: the first record stands");
    let unrestored = (UNRESTORED.to_owned(), UNRESTORED.to_owned());
    assert_eq!(two.bound.overrides(), unrestored, "{row}");
    assert_eq!(tree(&two.second), before, "{row}: the second directory");
}

/// `stop` reads its end record and its custody mark in the directory it holds. Where a moved link gives its settle
/// step another directory, `stopped` returns an error and `stop_run` exits 1 whatever either directory records.
#[test]
fn stop_ends_at_1_where_a_moved_link_gave_its_settle_step_another_directory_than_the_one_it_holds()
{
    use super::commands::{pinned, settled_on};
    use super::measure::Reads;
    let _quiet = super::binding::spawn_quiet();
    let rows = [
        (
            "two clean ends and no mark",
            (Ended::Clean, Ended::Clean),
            (false, false),
        ),
        (
            "the second directory's failed end and mark",
            (Ended::Clean, Ended::Failed),
            (false, true),
        ),
        (
            "the first directory's failed end and mark",
            (Ended::Failed, Ended::Clean),
            (true, false),
        ),
    ];
    for (row, (first_end, second_end), (first_marked, second_marked)) in rows {
        let two = TwoDirectories::under(Scratch::new());
        let boot = two.boot();
        ended_in(two.first(), first_end);
        ended_in(&two.second, second_end);
        for (marked, dir) in [
            (first_marked, two.first()),
            (second_marked, two.second.as_path()),
        ] {
            if marked {
                super::measure::mark(dir, &boot).unwrap();
            }
        }
        let stood = two.bound.record();
        let binder = two.binder(Seams::default());
        let unasked =
            |_: &dyn Reads, _: &str, _: &Recorded, _: &dyn Fn() -> bool| -> Result<_, String> {
                panic!("{row}: the second directory holds no mappings record")
            };
        let node = |_: &dyn Reads, _: &str, _: &dyn Fn() -> bool| Some("ok".to_owned());
        let mut out = Vec::new();
        let release = |serial: &str, limit| {
            two.moved();
            let clock: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut counting(), limit);
            let settled = settled_on(&binder, serial, None, clock, (unasked, node));
            let freed = released_by(settled, &mut out);
            let second = Some(held_id(&two.second));
            assert_eq!(freed, (true, second), "{row}: the step's directory");
            freed
        };
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let custody = (Some(boot.as_str()), false);
        let exit = stop_run(
            &base(&two.given),
            &directory_held(&two.given),
            &mut units,
            &mut counting(),
            || Ok(release),
            custody,
        );
        assert_eq!(exit, 1, "{row}: the settle step held another directory");
        assert_eq!(*binder.2.borrow(), ["state_dir", "held"], "{row}");
        assert_eq!(two.bound.record(), stood, "{row}: the first record stands");
    }

    let two = TwoDirectories::under(Scratch::new());
    ended_in(two.first(), Ended::Clean);
    let held = directory_held(two.first());
    let (base, state) = (base(&pinned(&held)), held_id(two.first()));
    let stop = |admitted: (u64, u64)| {
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let release = |_| (true, Some(admitted));
        stopped(&base, state, &mut units, &mut counting(), release)
    };
    let another =
        "state-directory: the settle step's owner lock holds another directory than stop's";
    assert_eq!(stop(held_id(&two.second)), Err(another.to_owned()));
    assert_eq!(stop(state), Ok(0), "a step in the held directory");
}

/// When another directory takes the state path's name during the release's node read, `stop` returns the exit of
/// the directory its settle step held under the owner lock and preserves the replacement directory's contents.
#[test]
fn stop_reads_its_end_record_and_its_custody_in_the_directory_its_settle_step_held_behind_a_replaced_path()
 {
    use super::binding::{Binder, mappings_path};
    use super::commands::{pinned, settled_on};
    use super::measure::Reads;
    use std::os::unix::fs::MetadataExt;
    let _quiet = super::binding::spawn_quiet();
    let rows = [
        (
            "the end record",
            (Ended::Failed, false),
            (Ended::Clean, false),
            true,
            1,
        ),
        (
            "the custody mark behind a step that reads the block node alone",
            (Ended::Clean, true),
            (Ended::Clean, false),
            false,
            1,
        ),
        (
            "a clean end beside a failed and marked replacement",
            (Ended::Clean, false),
            (Ended::Failed, true),
            true,
            0,
        ),
    ];
    for (row, held_with, replacement_with, recorded, stopped_with) in rows {
        let parents = Scratch::new();
        let bound = Bound::under(Scratch::under(parents.path()), "nvme");
        let boot = bound.mappings.pair().1.to_owned();
        let moved = parents.path().join("moved");
        let replacement = parents.path().join("replacement");
        super::owner_tests::private(&replacement);
        for (dir, (ended, marked)) in [
            (bound.state.as_path(), held_with),
            (replacement.as_path(), replacement_with),
        ] {
            ended_in(dir, ended);
            if marked {
                super::measure::mark(dir, &boot).unwrap();
            }
        }
        if !recorded {
            std::fs::remove_file(mappings_path(&bound.state)).unwrap();
        }
        let held = directory_held(&bound.state);
        let standing = directory_held(&replacement);
        let before = tree_held(&standing, &bound.state);
        let at_pin = Binder::new(bound.binder().host().clone(), pinned(&held));
        let binder = Told(at_pin, Ok(None), Default::default(), Seams::default());
        let replaced = std::cell::Cell::new(0);
        let replacing = || {
            if replaced.replace(replaced.get() + 1) == 0 {
                std::fs::rename(&bound.state, &moved).unwrap();
                std::fs::rename(&replacement, &bound.state).unwrap();
            }
            Some("ok".to_owned())
        };
        let read = |_: &dyn Reads, _: &str, _: &Recorded, _: &dyn Fn() -> bool| Ok(replacing());
        let unread = |_: &dyn Reads, _: &str, _: &dyn Fn() -> bool| replacing();
        let mut out = Vec::new();
        let release = |serial: &str, limit| {
            let node: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut counting(), limit);
            let settled = settled_on(&binder, serial, None, node, (read, unread));
            released_by(settled, &mut out)
        };
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let custody = (Some(boot.as_str()), false);
        let exit = stop_run(
            &base(&bound.state),
            &held,
            &mut units,
            &mut counting(),
            || Ok(release),
            custody,
        );
        assert_eq!(
            (exit, replaced.get()),
            (stopped_with, 1),
            "{row}: the held directory's exit"
        );
        let mut steps = vec!["state_dir", "held"];
        steps.extend(recorded.then_some("release_under whole"));
        assert_eq!(*binder.2.borrow(), steps, "{row}");
        let meta = standing.metadata().unwrap();
        assert_eq!(
            held_id(&bound.state),
            (meta.dev(), meta.ino()),
            "{row}: the state path names the replacement"
        );
        let record = std::fs::read(mappings_path(&moved)).map_err(|error| error.kind());
        assert_eq!(
            record,
            Err(std::io::ErrorKind::NotFound),
            "{row}: the held directory holds no mappings record"
        );
        let device = match recorded {
            true => RESTORED,
            false => UNRESTORED,
        };
        let overrides = (device.to_owned(), UNRESTORED.to_owned());
        assert_eq!(bound.overrides(), overrides, "{row}");
        let after = tree_held(&standing, &bound.state);
        assert_eq!(after, before, "{row}: the replacement");
    }
}

#[test]
fn stop_with_an_unread_serial_runs_no_settle_step_and_reads_its_custody_in_the_directory_it_holds()
{
    let _quiet = super::binding::spawn_quiet();
    let rows = [
        ("the held directory marked", (true, false), 1),
        ("the moved link's directory marked", (false, true), 2),
    ];
    for (row, (first_marked, second_marked), stopped_with) in rows {
        let two = TwoDirectories::under(Scratch::new());
        let boot = two.boot();
        for (marked, dir) in [
            (first_marked, two.first()),
            (second_marked, two.second.as_path()),
        ] {
            if marked {
                super::measure::mark(dir, &boot).unwrap();
            }
        }
        let unasked = |_: &str, _| -> super::commands::Freed { panic!("a settle step ran") };
        let moves = std::cell::Cell::new(0);
        let moving = || {
            if moves.replace(moves.get() + 1) == 0 {
                two.moved();
            }
        };
        let mut units = Moving(&moving);
        let custody = (Some(boot.as_str()), false);
        let exit = stop_run(
            &base(&two.given),
            &directory_held(&two.given),
            &mut units,
            &mut counting(),
            || Ok(unasked),
            custody,
        );
        assert_eq!(
            (exit, moves.get()),
            (stopped_with, 1),
            "{row}: the held directory's custody"
        );
    }
}

struct Moving<'m>(&'m dyn Fn());

impl Units for Moving<'_> {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        (self.0)();
        Ok(Vec::new())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        panic!("no unit is listed, so none is stopped: {unit}")
    }

    fn launched_over(&mut self, unit: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        panic!("no unit is listed, so none is read: {unit}")
    }
}

#[test]
fn the_owner_hands_back_the_directory_its_start_held_behind_a_moved_link_of_its_state_path() {
    if let Err(premise) = on_two_low_cpus(the_owner_s_hand_back_behind_a_moved_link_on_low_cpus) {
        eprintln!("skipped: the owner's rows: {premise}");
    }
}

fn the_owner_s_hand_back_behind_a_moved_link_on_low_cpus() {
    use super::binding::{Binder, Host};
    use super::commands::{Owner, owner_by};
    use super::measure::Stopped::Clean;
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's guard needs the host's PID namespace");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    for early in [false, true] {
        let row = format!("early custody {early}");
        let two = TwoDirectories::under(private_scratch());
        let (first, boot) = (two.first(), two.boot());
        taken(&two.second, 1, &boot, true).unwrap();
        let workload = two.parents.path().join("workload.json");
        std::fs::write(&workload, include_str!("fixtures/workload.json")).unwrap();
        let mut vars = vars(&two.given);
        let named = workload.to_str().unwrap().to_owned();
        vars.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), named);
        launch_data(&mut vars, include_bytes!("fixtures/workload.json"));
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let held = super::inputs::Reader(&var).base().unwrap();
        let identity = super::record::identity(&held, SERIAL, "nvme1n1");
        state::publish(first, super::record::IDENTITY, identity.as_bytes()).unwrap();
        let start = start_record(&held, 1, &boot, (1_000_000, None, None), true);
        state::publish(first, &record_name("start", 1), start.as_bytes()).unwrap();
        let before = tree(&two.second);
        let fixture = two.bound.binder().host().clone();
        let kind = |binder: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
            Ok(Box::new(Binder::new(
                fixture.clone(),
                binder.state_dir().to_owned(),
            )))
        };
        let marks = std::cell::Cell::new(None);
        let serve = |exercise: &Exercise,
                     (ordinal, (serial, _), _): (u64, (&str, &str), &_),
                     binder: &dyn Owner| {
            owned(&exercise.base, ordinal, |lock| {
                let (instance, boot) = binder.host().instance_and_boot().unwrap();
                let binding = binder
                    .admitted(&lock, (&instance, &boot), serial, None)
                    .unwrap();
                taken(&exercise.base.state, ordinal, &boot, early).unwrap();
                let held = (custody_held(first, &boot), custody_held(&two.second, &boot));
                marks.set(Some(held));
                two.moved();
                let now = std::cell::Cell::new(0);
                let hand = Hand {
                    base: &exercise.base,
                    ordinal,
                    serial,
                    binder,
                    early,
                    clock: &|| stepped(&now),
                    read: &whole_node,
                    wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
                    stop_asked: &|| false,
                    pause: &|delay, _| std::thread::sleep(delay),
                };
                hand.parted(boot, &binding, Clean, (lock, PARTING_END))
            })
        };
        let exit = owner_by(&var, (euid(), (0, &host)), &kind, serve);
        assert_eq!(exit, 0, "{row}");
        assert_eq!(
            std::fs::canonicalize(&two.given).ok(),
            std::fs::canonicalize(&two.second).ok(),
            "{row}: the given path names the second directory"
        );
        let marked = Some((early, true));
        assert_eq!(
            marks.get(),
            marked,
            "{row}: the first's mark, the second's own"
        );
        let took = first.join(record_name("took", 1));
        assert!(!took.exists(), "{row}: the first took record");
        assert!(
            !custody_held(first, &boot),
            "{row}: the first directory's mark"
        );
        two.handed_back(&row);
        assert_eq!(tree(&two.second), before, "{row}: the second directory");
    }
}

#[test]
fn a_node_read_that_returns_at_or_past_the_limit_is_dropped() {
    let now = std::cell::Cell::new(0_u64);
    let mut clock = || Some(now.get());
    let unasked = || -> Released { panic!("no mappings file asks no release") };
    let slow = || {
        now.set(10);
        Some("ok".to_owned())
    };
    let (label, kept) = settled_by(Settle::Read, unasked, slow, (&mut clock, 10));
    assert_eq!(label, "Unopened");
    assert!(kept.is_err_and(|why| why.contains("did not return inside the limit")));
    now.set(0);
    let timely = || {
        now.set(9);
        Some("ok".to_owned())
    };
    let (label, kept) = settled_by(Settle::Read, unasked, timely, (&mut clock, 10));
    assert_eq!((label.as_str(), kept), ("ok", Ok(())));

    let unread = || -> Option<String> { panic!("a late release reads no node again") };
    now.set(0);
    let late = || {
        now.set(10);
        Ok("ok".to_owned())
    };
    let (label, kept) = settled_by(Settle::Release, late, unread, (&mut clock, 10));
    assert_eq!(label, "Unopened");
    assert!(kept.is_err_and(|why| why.contains("at or past the limit")));
    now.set(0);
    let timely = || {
        now.set(9);
        Ok("ok".to_owned())
    };
    let (label, kept) = settled_by(Settle::Release, timely, unread, (&mut clock, 10));
    assert_eq!((label.as_str(), kept), ("ok", Ok(())));
}

const UNVERSIONED: &str = "the mappings file: Version";

#[test]
fn stop_behind_an_unreadable_mappings_file_still_reads_the_node_and_exits_1() {
    let place = |dir: &std::path::Path| std::fs::write(dir.join("mappings"), b"{").unwrap();
    let (step, exit, out) = stopped_behind(place, "ok");
    let unversioned = Settle::Refuse(UNVERSIONED.to_owned());
    assert_eq!(step, unversioned, "the mappings read's own refusal");
    assert_eq!(exit, Ok(1));
    assert!(out.contains(r#""kernel_read":"ok""#), "{out}");
}

#[test]
fn stop_behind_an_unreadable_mappings_file_stops_the_cycle_s_units_and_exits_1() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let namespace = base
        .device
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let line = super::record::identity(&base, "vol-held", &namespace);
    state::publish(
        &scratch.anchored(),
        super::record::IDENTITY,
        line.as_bytes(),
    )
    .unwrap();
    std::fs::write(scratch.anchored().join("mappings"), b"{").unwrap();
    let mut units = Fake {
        live: vec!["made-run-1-4-1".to_owned()],
        stopped: Vec::new(),
        lingering: 0,
    };
    let pair = Some((Record::sample().pair().0.to_owned(), BOOT.to_owned()));
    let mut asked = None;
    let release = |serial: &str, _| {
        let step = settle_of(&base.state, serial, pair);
        asked = Some((serial.to_owned(), step));
        (false, None)
    };
    let exit = stop_run(
        &base,
        &directory_held(&base.state),
        &mut units,
        &mut counting(),
        || Ok(release),
        (Some(BOOT), false),
    );
    assert_eq!(exit, 1);
    assert_eq!(units.stopped, ["made-run-1-4-1"]);
    let (serial, step) = asked.expect("stop asks its release");
    assert_eq!(serial, "vol-held", "the serial of the release");
    let unversioned = Settle::Refuse(UNVERSIONED.to_owned());
    assert_eq!(step, unversioned, "the mappings read's own refusal");
}

#[test]
fn a_workload_or_manifest_inside_the_state_directory_is_refused() {
    let scratch = Scratch::new();
    let (state, outside) = (scratch.path().join("state"), scratch.path().join("inputs"));
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("workload.json"), b"{}").unwrap();
    assert!(
        within_state(&state, &outside.join("workload.json")),
        "a state directory that does not resolve refuses every input"
    );
    std::fs::create_dir(&state).unwrap();
    assert!(!within_state(&state, &outside.join("workload.json")));
    for name in [
        "cell-start.1",
        "cell-tenure.1",
        "mappings",
        "cell-start.1.tmp",
    ] {
        std::fs::write(state.join(name), b"{}").unwrap();
        assert!(within_state(&state, &state.join(name)), "{name}");
        let link = outside.join(format!("{name}.link"));
        std::os::unix::fs::symlink(state.join(name), &link).unwrap();
        assert!(within_state(&state, &link), "a link to {name}");
    }
    let entry = outside.join("to-state");
    std::os::unix::fs::symlink(&state, &entry).unwrap();
    assert!(
        within_state(&state, &entry.join("cell-start.2")),
        "an absent name under it"
    );
}

#[test]
fn a_start_input_through_a_link_that_crosses_an_owned_entry_is_refused_and_stands_unchanged() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    let named = |short: &str| {
        Err(format!(
            "KESTRIKE_CELL_{short}: a path outside the state directory"
        ))
    };
    let away = scratch.path().join("away");
    std::fs::create_dir(&away).unwrap();
    let held = away.join("workload.json");
    std::fs::write(&held, b"{}").unwrap();
    let unresolved = outside_state(&state, &[("WORKLOAD", &held)]).unwrap_err();
    assert!(
        unresolved.starts_with("KESTRIKE_CELL_STATE: "),
        "{unresolved}"
    );
    assert!(
        unresolved.contains(&state.display().to_string()),
        "{unresolved}"
    );
    std::fs::create_dir_all(state.join("cell-release")).unwrap();
    let admitted = [
        ("WORKLOAD", held.as_path()),
        ("WC_MANIFEST", held.as_path()),
    ];
    assert_eq!(outside_state(&state, &admitted), Ok(()));
    let inside = state.join("cell-start.1");
    std::fs::write(&inside, b"{}").unwrap();
    let given = [
        ("WORKLOAD", held.as_path()),
        ("WC_MANIFEST", inside.as_path()),
    ];
    assert_eq!(outside_state(&state, &given), named("WC_MANIFEST"));
    let crossing = state.join("cell-release/mappings.tmp");
    std::os::unix::fs::symlink(&away, &crossing).unwrap();
    let alias = scratch.path().join("alias");
    std::os::unix::fs::symlink(&crossing, &alias).unwrap();
    let relative = scratch.path().join("relative");
    std::os::unix::fs::symlink("state/cell-release/mappings.tmp", &relative).unwrap();
    let slash = scratch.path().join("slash");
    std::os::unix::fs::symlink("alias/", &slash).unwrap();
    let slashdot = scratch.path().join("slashdot");
    std::os::unix::fs::symlink("alias/.", &slashdot).unwrap();
    for through in [&alias, &relative, &slash, &slashdot] {
        let spelling = through.join("workload.json");
        assert!(!within_state(&state, &spelling), "{}", spelling.display());
        for short in ["WORKLOAD", "WC_MANIFEST"] {
            let given = [(short, spelling.as_path())];
            assert_eq!(
                outside_state(&state, &given),
                named(short),
                "{}",
                spelling.display()
            );
            assert!(crossing.is_symlink());
            assert_eq!(std::fs::read(&held).unwrap(), b"{}");
        }
    }
    let absent = alias.join("absent/workload.json");
    assert_eq!(
        outside_state(&state, &[("WORKLOAD", &absent)]),
        named("WORKLOAD")
    );
    let staged = state.join("cell-start.1.tmp");
    std::os::unix::fs::symlink(&away, &staged).unwrap();
    let record = scratch.path().join("record");
    std::os::unix::fs::symlink(&staged, &record).unwrap();
    let spelling = record.join("workload.json");
    assert!(!within_state(&state, &spelling), "{}", spelling.display());
    let resolved = std::fs::canonicalize(&state).unwrap();
    assert_eq!(
        super::measure::collides(&resolved, &spelling).ok(),
        Some(false)
    );
    for short in ["WORKLOAD", "WC_MANIFEST"] {
        assert_eq!(
            outside_state(&state, &[(short, spelling.as_path())]),
            named(short),
            "a link at the start record's staging name"
        );
    }
    assert!(staged.is_symlink());
}

fn marked_by_start(took: bool) -> Scratch {
    let scratch = Scratch::new();
    let dir = scratch.path();
    started(&scratch.anchored(), 1);
    match took {
        true => taken(dir, 1, BOOT, true).unwrap(),
        false => super::measure::custody_begun(dir, BOOT, true).unwrap(),
    }
    scratch
}

#[test]
fn an_owner_run_by_hand_behind_a_start_that_never_launched_keeps_the_mark() {
    let scratch = marked_by_start(false);
    assert!(!refused_cleared(scratch.path(), 1, Some(BOOT.to_owned())));
    assert!(custody_held(scratch.path(), BOOT));
}

/// After an unproven driver stop, `yielded` establishes or preserves the boot's custody mark, retains the owner lock
/// and calls no release; `custody_exit` then returns 1.
#[test]
fn an_unproven_stop_leaves_the_custody_mark_and_the_lock_and_releases_nothing() {
    let _quiet = super::binding::spawn_quiet();
    for early in [false, true] {
        let scratch = match early {
            true => marked_by_start(true),
            false => Scratch::new(),
        };
        let dir = scratch.path();
        assert_eq!(custody_held(dir, BOOT), early);
        let lock = OwnerLock::acquire(dir).unwrap();
        let mut released = false;
        let release = |_| {
            released = true;
            Ok(())
        };
        let unproven = super::measure::Stopped::Unproven("a driver's stop is unproven".to_owned());
        let custody = (1, Some(BOOT.to_owned()), early);
        assert!(!yielded(dir, custody, unproven, lock, release, unheld));
        assert!(custody_held(dir, BOOT), "early {early}");
        assert_eq!(custody_exit(0, dir, Some(BOOT), early), 1);
        assert!(!released, "early {early}");
        let second = OwnerLock::acquire(dir).map(drop);
        let second = second.map_err(|error| error.kind());
        assert_eq!(second, Err(std::io::ErrorKind::WouldBlock));
    }
}

#[test]
fn an_unproven_stop_whose_mark_is_unwritten_holds_the_owner_under_its_lock_until_the_mark_stands() {
    let _quiet = super::binding::spawn_quiet();
    let held = |dir: &Path| {
        let second = OwnerLock::acquire(dir).map(drop);
        second.map_err(|error| error.kind()) == Err(std::io::ErrorKind::WouldBlock)
    };
    for boot in [Some(BOOT.to_owned()), None] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        started(&scratch.held_at(dir), 1);
        let marker = dir.join("cell-unstopped");
        std::fs::create_dir(&marker).unwrap();
        let lock = OwnerLock::acquire(dir).unwrap();
        let pauses = std::cell::Cell::new(0);
        let pause = || {
            pauses.set(pauses.get() + 1);
            assert!(held(dir), "the lock is held at the pause");
            if pauses.get() == 2 {
                std::fs::remove_dir(&marker).unwrap();
            }
        };
        let hold = |dir: &Path| super::measure::mark_written(dir, || Some(BOOT.to_owned()), pause);
        let unproven = super::measure::Stopped::Unproven("a driver's stop is unproven".to_owned());
        let mut released = false;
        let release = |_| {
            released = true;
            Ok(())
        };
        let known = boot.is_some();
        assert!(!yielded(
            dir,
            (1, boot, false),
            unproven,
            lock,
            release,
            hold
        ));
        assert_eq!(pauses.get(), 2, "known boot id: {known}");
        assert_eq!(std::fs::read(&marker).unwrap(), BOOT.as_bytes());
        assert!(custody_held(dir, BOOT) && !released && held(dir));
    }
    let source = include_str!("commands.rs");
    let parted = &source[source.find("    pub(crate) fn parted(").unwrap()..];
    let parted = &parted[..parted.find("\n    }\n").unwrap()];
    assert!(parted.contains("mark_written(dir, boot, || std::thread::sleep(MARK_PAUSE));"));
    assert!(parted.contains("yielded(&held, custody, stopped, lock, freed, hold)"));
}

/// When `/dev/full` rejects the diagnostic for `Stopped::Unproven`, `yielded` still calls `hold(dir)`, so the stop
/// mark stands when the owner's process ends. A child whose hold reads no boot id cannot write the mark: its pause
/// exits with `PAUSED` on the first failed mark attempt, identifying the `unwritten` path.
#[test]
fn an_owner_whose_error_stream_is_a_full_device_reaches_its_hold_behind_an_unproven_stop() {
    const STATE: &str = "KESTRIKE_CELL_CASE_UNPROVEN_STATE";
    const UNMARKED: &str = "KESTRIKE_CELL_CASE_UNPROVEN_UNMARKED";
    const PAUSED: i32 = 86;
    if let Some(dir) = std::env::var_os(STATE) {
        let dir = Path::new(&dir);
        let lock = OwnerLock::acquire(dir).unwrap();
        let unwritten = || {
            if std::env::var_os(UNMARKED).is_some() {
                std::process::exit(PAUSED);
            }
            panic!(
                "an_owner_whose_error_stream_is_a_full_device_reaches_its_hold_behind_an_unproven_stop: the stop mark's write failed"
            )
        };
        let boot = || {
            std::env::var_os(UNMARKED)
                .is_none()
                .then(|| BOOT.to_owned())
        };
        let hold = |dir: &Path| super::measure::mark_written(dir, boot, unwritten);
        let unproven = super::measure::Stopped::Unproven("a driver's stop is unproven".to_owned());
        let custody = (1, None, false);
        assert!(!yielded(dir, custody, unproven, lock, |_| Ok(()), hold));
        let base = base(dir);
        let unpublished = || Err(std::io::Error::other("a publication"));
        let mut refusing = |_: &Path, _: &str, _: &[u8], _: Put| unpublished();
        // Each end has an ordinal of its own: an end leaves its line at the name, and a later end of that
        // ordinal would find the entry and publish nothing.
        for (ordinal, ended) in [(1, Ended::Failed), (2, Ended::Clean)] {
            tenured(dir, &base, ordinal);
            assert_eq!(end_published_by(&base, ordinal, ended, &mut refusing), 1);
        }
        tenured(dir, &base, 3);
        let mut calls = 0;
        let mut unconfirmed = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            match calls {
                1 => put(dir, name, bytes, form),
                _ => unpublished(),
            }
        };
        let ended = end_published_by(&base, 3, Ended::Clean, &mut unconfirmed);
        assert_eq!((ended, calls), (1, 2), "the clean line's diagnostic");
        let warm = opened(Opened::Warm);
        for (kind, ordinal) in [("ready", 1), ("open", 2)] {
            std::fs::create_dir(dir.join(record_name(kind, ordinal))).unwrap();
            assert!(
                !announced(&base, ordinal, &warm, &loaded_digest()).is_ok(),
                "{kind}"
            );
        }
        return;
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "an_owner_whose_error_stream_is_a_full_device_reaches_its_hold_behind_an_unproven_stop",
    );
    let ended = child_of(case, |child| {
        child.env(STATE, scratch.path()).stderr(full_device());
    });
    let mark = std::fs::read_to_string(scratch.path().join("cell-unstopped"));
    assert_eq!(
        mark.as_deref().ok(),
        Some(BOOT),
        "the mark stands behind the child's end: {ended}"
    );
    assert!(ended.success(), "{ended}");
    let unmarked = Scratch::new();
    let ended = child_of(case, |child| {
        child
            .env(STATE, unmarked.path())
            .env(UNMARKED, "1")
            .stderr(full_device());
    });
    let mark = std::fs::symlink_metadata(unmarked.path().join("cell-unstopped"));
    assert_eq!(
        (ended.code(), mark.is_ok()),
        (Some(PAUSED), false),
        "a child whose stop mark cannot be written ends from its pause, with that status and no mark: {ended}"
    );
    let source = include_str!("commands.rs");
    let body = |name: &str| {
        let from = &source[source.find(name).unwrap()..];
        &from[..from.find("\n}\n").unwrap()]
    };
    let arm = body("\npub(crate) fn yielded(");
    let arm = &arm[arm
        .find("    if matches!(stopped, Stopped::Unproven(_)) {")
        .unwrap()..];
    let arm = &arm[..arm.find("            hold(dir);\n").unwrap()];
    assert_eq!(arm.matches("told(format_args!(").count(), 2, "{arm}");
    let tenure = body("\nfn tenure(");
    let tenure = &tenure[tenure.find("    let (record, tenure) = open(").unwrap()..];
    let spans = [
        arm,
        tenure,
        body("\npub(crate) fn end_published_by("),
        body("\nfn usage("),
        body("\nimpl Deferred {"),
    ];
    for span in spans {
        assert!(span.contains("told(format_args!("), "{span}");
        let prints = span.matches("println!(").count() + span.matches("print!(").count();
        assert_eq!(prints, 0, "{span}");
    }
    // The announcement runs beside a driver: it and the publications under it hold their diagnostics as data.
    let silent = [
        body("\npub(crate) fn announced("),
        body("\nfn open_noted("),
        body("\npub(crate) fn published("),
        body("\nfn confirmed("),
    ];
    for span in silent {
        let prints = ["told(", "println!(", "print!(", "eprintln!(", "stderr()"];
        for print in prints {
            assert_eq!(span.matches(print).count(), 0, "{print}: {span}");
        }
    }
    for held in [tenure, body("\npub(crate) fn end_published_by(")] {
        assert!(held.contains("deferred.tell()") || held.contains("Deferred(notes).tell()"));
    }
}

/// With character device 1:7 as stderr, the child's diagnostic writes fail with `ENOSPC`.
pub(crate) fn full_device() -> std::fs::File {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let mut opened = std::fs::OpenOptions::new();
    let full = opened.write(true).open("/dev/full").unwrap();
    let meta = full.metadata().unwrap();
    assert!(meta.file_type().is_char_device(), "{meta:?}");
    assert_eq!(meta.rdev(), libc::makedev(1, 7), "the full device");
    full
}

pub(crate) const CHILD_LIMIT_S: u64 = 60;

pub(super) fn ran_as_a_child(
    name: &str,
    child: std::process::Command,
    listing: bool,
    base: impl FnMut() -> Option<u64>,
) -> Result<(std::process::ExitStatus, String), super::units::Ran> {
    let limit = std::time::Duration::from_secs(CHILD_LIMIT_S);
    super::units_tests::ran_since_the_spawn(name, child, listing, (base, limit))
}

pub(crate) fn child_of(
    case: &str,
    set: impl FnOnce(&mut std::process::Command),
) -> std::process::ExitStatus {
    child_read(case, set, false).0
}

fn child_read(
    case: &str,
    set: impl FnOnce(&mut std::process::Command),
    listing: bool,
) -> (std::process::ExitStatus, String) {
    let program = std::env::current_exe().unwrap();
    child_read_by(&program, (case, case), set, listing, CHILD_LIMIT_S)
}

fn child_read_by(
    program: &Path,
    (case, row): (&str, &str),
    set: impl FnOnce(&mut std::process::Command),
    listing: bool,
    limit_s: u64,
) -> (std::process::ExitStatus, String) {
    let mut child = std::process::Command::new(program);
    child.args(["--exact", case, "--nocapture", "--test-threads=1"]);
    set(&mut child);
    let limit = std::time::Duration::from_secs(limit_s);
    let ran = super::units_tests::ran_within(row, child, listing, limit);
    ran.unwrap_or_else(|ran| panic!("{}", String::from(ran)))
}

#[test]
fn a_child_read_past_its_limit_fails_under_its_row_s_label() {
    const HELD: &str = "KESTRIKE_CELL_CASE_HELD_PAST_THE_LIMIT";
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_child_read_past_its_limit_fails_under_its_row_s_label",
    );
    if std::env::var_os(HELD).is_some() {
        std::thread::sleep(std::time::Duration::from_secs(CHILD_LIMIT_S / 2));
        return;
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let program = std::env::current_exe().unwrap();
    let held = |child: &mut std::process::Command| {
        child.env(HELD, "1");
    };
    let read = std::panic::catch_unwind(|| {
        child_read_by(&program, (case, "the row's label"), held, false, 1)
    });
    let why = read.expect_err("a child that outlasts its limit of one second");
    let why = why.downcast_ref::<String>().expect("a formatted panic");
    assert_eq!(why, "the row's label: unfinished at the limit");
}

/// `launched_behind_a_held_guard` runs `launch` on a second thread and returns what `launch` returns. The calling thread acquires the spawn guard before starting `launch`, so the caller must hold no spawn guard and no fixture membership. `launch` must read the supplied clock once before waiting for the guard and take its second reading after acquiring the guard. The clock captures the first value before signaling the calling thread. The calling thread then advances the offset by `CHILD_LIMIT_S + 1` seconds before releasing the guard, so the readings span the child limit even when the guard wait is short.
///
/// # Panics
///
/// `launched_behind_a_held_guard` releases the guard before panicking if the first-reading signal times out after `CHILD_LIMIT_S` seconds or `launch` ends before its first reading. The helper also panics if `launch` panics or returns after fewer than two readings. The gap check requires both of the first two readings to be `Some` and the second value to exceed the first by more than `CHILD_LIMIT_S` seconds.
pub(crate) fn launched_behind_a_held_guard<T: Send + std::fmt::Debug>(
    launch: impl FnOnce(&mut dyn FnMut() -> Option<u64>) -> T + Send,
) -> T {
    use std::sync::atomic::AtomicU64;
    use std::time::Duration;
    let ahead = &AtomicU64::new(0);
    let (announce, announced) = std::sync::mpsc::channel();
    let guard = super::binding::spawn_quiet();
    let (ended, total, read) = std::thread::scope(|scope| {
        let launched = scope.spawn(move || {
            let (mut total, mut read) = (0_u64, Vec::new());
            let ended = launch(&mut || {
                let offset = |now: u64| now.checked_add(ahead.load(Ordering::SeqCst));
                let value = super::measure::clock_us().and_then(offset);
                if read.len() < 2 {
                    read.push(value);
                }
                total += 1;
                if total == 1 {
                    let _ = announce.send(());
                }
                value
            });
            (ended, total, read)
        });
        let announced = announced.recv_timeout(Duration::from_secs(CHILD_LIMIT_S));
        if announced.is_ok() {
            ahead.store((CHILD_LIMIT_S + 1) * 1_000_000, Ordering::SeqCst);
        }
        drop(guard);
        assert!(
            announced.is_ok(),
            "the launch read no clock ahead of the guard: {announced:?}"
        );
        launched.join().unwrap()
    });
    assert!(
        total >= 2,
        "no reading followed the guard's release: {total} in total, and the launch returned {ended:?}"
    );
    let limit = CHILD_LIMIT_S * 1_000_000;
    let gap = match read[..] {
        [Some(first), Some(second)] => second.checked_sub(first),
        _ => None,
    };
    assert!(
        gap.is_some_and(|gap| gap > limit),
        "the second reading stands more than {limit} microseconds past the first: {read:?}"
    );
    ended
}

#[test]
fn a_child_s_limit_counts_from_its_start_where_another_case_holds_the_spawn_guard_past_it() {
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let mut child = std::process::Command::new("/bin/sh");
    child.args(["-c", "exit 0"]);
    let ended = launched_behind_a_held_guard(|base| ran_as_a_child("sh", child, false, base));
    let (status, _) = ended.unwrap_or_else(|ran| panic!("{}", String::from(ran)));
    assert!(status.success(), "{status}");
}

#[test]
fn a_child_is_ended_60_000_000_microseconds_behind_its_start_and_not_a_microsecond_below() {
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let mut sleeper = std::process::Command::new("/bin/sh");
    sleeper.args(["-c", "exec sleep 30"]);
    let script = [7, 7, 7 + 59_999_999, 7 + 60_000_000];
    let mut readings = 0;
    let ended = ran_as_a_child("sh", sleeper, false, || {
        readings += 1;
        script.get(readings - 1).copied()
    });
    let unfinished = super::units::Ran::Unknown("sh: unfinished at the limit".to_owned());
    assert_eq!((ended, readings), (Err(unfinished), script.len()));

    let scratch = Scratch::new();
    let freed = scratch.path().join("freed");
    let held = format!(
        "n=0; while [ ! -e '{}' ] && [ $n -lt 3000 ]; do sleep 0.01; n=$((n + 1)); done; exit 3",
        freed.display()
    );
    let mut waiter = std::process::Command::new("/bin/sh");
    waiter.args(["-c", &held]);
    let mut readings = 0;
    let ended = ran_as_a_child("sh", waiter, false, || {
        readings += 1;
        if readings == 3 {
            std::fs::write(&freed, "").ok()?;
        }
        Some(if readings < 3 { 7 } else { 7 + 59_999_999 })
    });
    let code = ended.map(|(status, _)| status.code());
    assert_eq!(code, Ok(Some(3)), "{readings}");
    assert!(readings > 3, "the exit showed ahead of the fourth reading");
}

const STALL_LIMIT: std::time::Duration = std::time::Duration::from_secs(20);

fn stalled_child_reaped(
    limit: std::time::Duration,
    mut try_wait: impl FnMut() -> std::io::Result<Option<std::process::ExitStatus>>,
) -> std::io::Result<()> {
    use std::time::{Duration, Instant};
    let began = Instant::now();
    loop {
        if try_wait()?.is_some() {
            return Ok(());
        }
        let left = limit.saturating_sub(began.elapsed());
        if left.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the stalled child stayed alive at the reap limit",
            ));
        }
        std::thread::sleep(left.min(Duration::from_millis(5)));
    }
}

const STALLED_CHILD_MARK: &str = "stalled-child";

fn stalled_child_root(name: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::MetadataExt;
    let root = std::path::PathBuf::from(std::env::var_os(name)?);
    let passed = std::fs::metadata("/proc/self/fd/0").ok()?;
    if !passed.is_file() {
        return None;
    }
    let named = std::fs::symlink_metadata(root.join(STALLED_CHILD_MARK)).ok()?;
    (named.is_file() && (named.dev(), named.ino()) == (passed.dev(), passed.ino())).then_some(root)
}

/// Reopening the pipe gives the filler a separate open file description, so `O_NONBLOCK` applies only to the filler.
pub(crate) fn filler_of(out: &std::io::PipeWriter) -> std::fs::File {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    let again = format!("/proc/self/fd/{}", out.as_raw_fd());
    let mut filling = std::fs::OpenOptions::new();
    (filling.write(true).custom_flags(libc::O_NONBLOCK))
        .open(again)
        .unwrap()
}

/// `topped_up` returns the number of bytes added before a one-byte write would block. A pipe that stays full
/// yields 0.
pub(crate) fn topped_up(case: &str, filling: &mut std::fs::File) -> usize {
    use std::io::Write;
    let mut wrote = 0;
    for block in [&[0u8; 4096][..], &[0u8]] {
        loop {
            match filling.write(block) {
                Ok(some) => wrote += some,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) => panic!("{case}: the pipe's filling: {:?}", error.kind()),
            }
        }
    }
    wrote
}

fn stalled<L>(
    case: &str,
    env: (&str, &Path),
    take: impl Fn() -> std::io::Result<L>,
) -> (String, std::process::ExitStatus) {
    stalled_with(case, env, std::process::Stdio::null(), take)
}

fn stalled_with<L>(
    case: &str,
    env: (&str, &Path),
    printed: std::process::Stdio,
    take: impl Fn() -> std::io::Result<L>,
) -> (String, std::process::ExitStatus) {
    stalled_by(case, env, printed, Term::Unsent, None, take)
}

/// `Term` is what a stalled case's driver does with SIGTERM.
#[derive(Clone, Copy, PartialEq)]
enum Term {
    Unsent,
    /// The driver sends SIGTERM after the child blocks on another write.
    Sent,
    /// The child starts with SIGTERM's action set to `SIG_IGN`, and the driver sends SIGTERM as for `Sent`.
    SentOverIgnored,
}

fn stalled_by<L>(
    case: &str,
    (name, root): (&str, &Path),
    printed: std::process::Stdio,
    term: Term,
    extra_env: Option<(&str, &Path)>,
    take: impl Fn() -> std::io::Result<L>,
) -> (String, std::process::ExitStatus) {
    use std::io::{Read, Write};
    use std::os::unix::fs::OpenOptionsExt;
    use std::process::Command;
    use std::time::{Duration, Instant};
    struct Ended<'a>(std::process::Child, &'a str);
    impl Drop for Ended<'_> {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let waited =
                stalled_child_reaped(Duration::from_secs(CHILD_LIMIT_S), || self.0.try_wait());
            if let Err(error) = waited {
                let _ = writeln!(std::io::stderr().lock(), "{}: {error}", self.1);
            }
        }
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let (pipe, out) = std::io::pipe().unwrap();
    let mut filling = filler_of(&out);
    let fill = |filling: &mut std::fs::File| topped_up(case, filling);
    let filler = fill(&mut filling);
    let marker = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(root.join(STALLED_CHILD_MARK))
        .unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", case, "--nocapture", "--test-threads=1"]);
    command.env(name, root).stdin(marker).stderr(out);
    command.envs(extra_env);
    command.env_remove(super::extend::NOTIFY_SOCKET);
    if term == Term::SentOverIgnored {
        use std::os::unix::process::CommandExt;
        let ignored = || {
            // SAFETY: `SIG_IGN` is a valid action for SIGTERM, and `signal` is async-signal-safe.
            match unsafe { libc::signal(libc::SIGTERM, libc::SIG_IGN) } {
                libc::SIG_ERR => Err(std::io::Error::last_os_error()),
                _ => Ok(()),
            }
        };
        // SAFETY: the hook runs in the forked child ahead of its exec and makes one async-signal-safe call.
        unsafe { command.pre_exec(ignored) };
    }
    let mut quiet = super::binding::spawn_quiet();
    let spawned = super::binding::spawned(&mut quiet, command.stdout(printed));
    drop(quiet);
    drop(command);
    let mut child = Ended(spawned.unwrap(), case);
    let running = |child: &mut Ended<'_>, what: &str| {
        let ended = child.0.try_wait().unwrap();
        assert_eq!(ended, None, "{case}: the child ended {what}");
    };
    let began = Instant::now();
    while !root.join("held").exists() {
        running(&mut child, "ahead of its held mark");
        let waited = began.elapsed() < Duration::from_secs(CHILD_LIMIT_S);
        assert!(waited, "{case}: the child left no held mark");
        std::thread::sleep(Duration::from_millis(5));
    }
    let began = Instant::now();
    let lock = loop {
        match take() {
            Ok(lock) => break lock,
            Err(error) => assert!(
                began.elapsed() < STALL_LIMIT,
                "{case}: the awaited cleanup or state stays unreached while the diagnostic's write is blocked: {:?}: {error}",
                error.kind()
            ),
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    running(
        &mut child,
        "with its awaited cleanup or state reached and its diagnostic unwritten",
    );
    let returned = root.join("ended").exists();
    assert!(!returned, "{case}: the refusal returned past a full pipe");
    assert_eq!(fill(&mut filling), 0, "{case}: the pipe stayed full");
    let filler = match term {
        Term::Sent | Term::SentOverIgnored => {
            filler - term_behind_a_page(case, child.0.id(), &pipe, filler)
        }
        Term::Unsent => filler,
    };
    drop((lock, filling));
    let (sent, text) = std::sync::mpsc::channel();
    let filled = u64::try_from(filler).unwrap();
    let bound = filled.checked_add(ERR_BYTES + 1).unwrap();
    std::thread::spawn(move || {
        let mut read = Vec::new();
        let mut bounded = pipe.take(bound);
        let _ = sent.send(bounded.read_to_end(&mut read).map(|_| read));
    });
    let text = text.recv_timeout(Duration::from_secs(CHILD_LIMIT_S));
    let text = text.expect("the child's stream ends").unwrap();
    let drained = u64::try_from(text.len()).unwrap().saturating_sub(filled);
    assert!(
        drained <= ERR_BYTES,
        "the child's error stream exceeded {ERR_BYTES} bytes: the drain read {drained}"
    );
    let mut clock = super::measure::clock_us;
    let limit = clock().unwrap() + CHILD_LIMIT_S * 1_000_000;
    let ended = super::units::reaped(&mut child.0, case, (&mut clock, limit), &mut || Ok(()));
    let ended = ended.unwrap_or_else(|ran| panic!("{}", String::from(ran)));
    let (filled, text) = text.split_at(filler);
    assert!(filled.iter().all(|byte| *byte == 0), "{case}: the filler");
    (String::from_utf8(text.to_vec()).unwrap(), ended)
}

#[test]
fn the_stalled_child_guard_bounds_its_reap_and_reports_wait_errors() {
    use std::io::ErrorKind;
    use std::os::unix::process::ExitStatusExt;
    use std::time::Duration;
    let pending = stalled_child_reaped(Duration::ZERO, || Ok(None)).unwrap_err();
    assert_eq!(pending.kind(), ErrorKind::TimedOut);
    assert_eq!(
        pending.to_string(),
        "the stalled child stayed alive at the reap limit"
    );
    let refused = stalled_child_reaped(Duration::ZERO, || Err(ErrorKind::PermissionDenied.into()));
    assert_eq!(refused.unwrap_err().kind(), ErrorKind::PermissionDenied);
    let done = std::process::ExitStatus::from_raw(0);
    assert!(stalled_child_reaped(Duration::ZERO, || Ok(Some(done))).is_ok());

    let source = include_str!("commands_tests.rs");
    let from = &source[source.find("\n    impl Drop for Ended<'_> {").unwrap()..];
    let guard = &from[..from.find("\n    }\n").unwrap()];
    let guard = crate::oracle::guard_tests::tokens(guard).concat();
    let bounded = "stalled_child_reaped(Duration::from_secs(CHILD_LIMIT_S),||self.0.try_wait());";
    assert!(
        guard.contains(bounded),
        "the guard polls with the child limit: {guard}"
    );
    assert!(
        guard.contains("ifletErr(error)=waited{let_=writeln!(std::io::stderr().lock(),"),
        "the guard reports a failed reap: {guard}"
    );
    assert!(
        !guard.contains(".wait()"),
        "the guard does not wait without a limit: {guard}"
    );
}

const STALLED_OVERRUN: &str = "KESTRIKE_CELL_CASE_STALLED_OVERRUN";

#[test]
fn a_stalled_child_s_error_stream_rejects_bytes_past_its_limit() {
    if let Some(root) = stalled_child_root(STALLED_OVERRUN) {
        return stalled_writing_child(&root, ERR_BYTES / 4096 + 1);
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_stalled_child_s_error_stream_rejects_bytes_past_its_limit",
    );
    let scratch = Scratch::new();
    let refused =
        std::panic::catch_unwind(|| stalled(case, (STALLED_OVERRUN, scratch.path()), || Ok(())));
    let Err(reason) = refused else {
        panic!("the drain must refuse the excess bytes");
    };
    let reason = reason.downcast_ref::<String>().unwrap();
    let drained = ERR_BYTES + 1;
    assert_eq!(
        reason,
        &format!("the child's error stream exceeded {ERR_BYTES} bytes: the drain read {drained}")
    );
}

fn stalled_writing_child(root: &Path, blocks: u64) {
    use std::io::Write;
    super::owner_tests::put(&root.join("held"), b"").unwrap();
    let block = [b'x'; 4096];
    let mut stderr = std::io::stderr().lock();
    for _ in 0..blocks {
        if stderr.write_all(&block).is_err() {
            return;
        }
    }
    super::owner_tests::put(&root.join("ended"), b"").unwrap();
}

const STALLED_AT_LIMIT: &str = "KESTRIKE_CELL_CASE_STALLED_AT_LIMIT";

/// The `ERR_BYTES` limit applies to the child's stderr payload behind the pipe filler.
#[test]
fn a_stalled_child_s_error_stream_at_its_limit_is_read_whole_behind_the_filler() {
    if let Some(root) = stalled_child_root(STALLED_AT_LIMIT) {
        return stalled_writing_child(&root, ERR_BYTES / 4096);
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_stalled_child_s_error_stream_at_its_limit_is_read_whole_behind_the_filler",
    );
    let scratch = Scratch::new();
    let (text, ended) = stalled(case, (STALLED_AT_LIMIT, scratch.path()), || Ok(()));
    assert!(ended.success(), "{ended}");
    assert_eq!(u64::try_from(text.len()).unwrap(), ERR_BYTES);
    assert!(text.bytes().all(|byte| byte == b'x'));
    assert!(scratch.path().join("ended").exists());
}

fn counted(dir: &Path) -> usize {
    let lock = |name: std::ffi::OsString| name == super::exercise::OWNER_LOCK || name == LIFECYCLE;
    let entries = std::fs::read_dir(dir).unwrap();
    (entries.filter(|entry| !lock(entry.as_ref().unwrap().file_name()))).count()
}

fn filled_to(dir: &Path, entries: usize) {
    for entry in counted(dir)..entries {
        std::fs::File::create_new(dir.join(format!("foreign-{entry}"))).unwrap();
    }
    assert_eq!(counted(dir), entries);
}

fn written(dir: &Path) -> Vec<String> {
    let names = std::fs::read_dir(dir).unwrap();
    let names = names.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let mut names: Vec<String> = names.filter(|name| !name.starts_with("foreign-")).collect();
    names.sort();
    names
}

fn launch_vars(root: &Path) -> HashMap<String, String> {
    let mut vars = vars(&root.join("state"));
    for (short, name) in [("WORKLOAD", "workload.json"), ("WC_MANIFEST", "wc")] {
        let path = root.join("inputs").join(name).to_str().unwrap().to_owned();
        vars.insert(format!("KESTRIKE_CELL_{short}"), path);
    }
    vars
}

/// `Marking` marks the lifecycle lock held at the cycle's listing and answers the listing with its units.
struct Marking<'a>(&'a Path, Vec<Live>);

impl Units for Marking<'_> {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        let lock = lifecycle(&self.0.join("state")).unwrap_err();
        assert_eq!(lock.kind(), std::io::ErrorKind::WouldBlock);
        super::owner_tests::put(&self.0.join("held"), b"").unwrap();
        Ok(self.1.clone())
    }

    fn stop(&mut self, _: &str, _: u64) -> Result<Stopped, String> {
        panic!("a refused start stopped a unit")
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        panic!("a refused start read a unit's launch")
    }
}

impl super::units::Runner for Marking<'_> {
    fn run(&mut self, _: &[String]) -> Result<(), Unlaunched> {
        panic!("a refused start launched a unit")
    }

    fn deadline(&self) -> Result<u64, String> {
        panic!("a refused start asked for its unit's deadline")
    }

    fn shows(&mut self, _: &str, _: &Path, _: u64, _: Option<&Launch>) -> Result<bool, String> {
        panic!("a refused start asked for its unit")
    }
}

#[test]
fn a_start_refused_for_its_reserve_frees_the_lifecycle_lock_ahead_of_a_stalled_diagnostic() {
    use super::binding::{Binder, Host, INSTANCE, Manifest};
    use super::exercise::{SCAN_ENTRIES, START_RESERVE, USAGE};
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_START";
    if let Some(root) = stalled_child_root(ROOT) {
        let root = root.as_path();
        let vars = launch_vars(root);
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let exercise = Exercise::read(&var).unwrap();
        let manifest = Manifest::read(&exercise.base.wc_manifest, euid()).unwrap();
        let host = Host::rooted(&root.join("host"), INSTANCE, BOOT);
        let binder = Binder::new(host.clone(), exercise.base.state.clone());
        let mut units = Marking(root, Vec::new());
        let clocks = ((Some(1), None, None), true);
        let digest = loaded_digest();
        let inputs = (&exercise, &manifest, digest.as_str());
        let caller = (euid(), &host);
        let held = state_held(&exercise.base.state, euid()).unwrap();
        let launched = super::commands::launched;
        let exit = launched(&var, &held, &binder, inputs, &mut units, clocks, caller);
        super::owner_tests::put(&root.join("ended"), exit.to_string().as_bytes()).unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_start_refused_for_its_reserve_frees_the_lifecycle_lock_ahead_of_a_stalled_diagnostic",
    );
    let (scratch, _) = launchable();
    let (root, state) = (scratch.path(), scratch.path().join("state"));
    filled_to(&state, SCAN_ENTRIES - START_RESERVE + 1);
    let (text, ended) = stalled(case, (ROOT, root), || lifecycle(&state));
    let reason = format!(
        "the state directory: QuotaExceeded; start reserves {START_RESERVE} of the scan's {SCAN_ENTRIES} entries"
    );
    let closing = format!("cell: refused with 2: {reason}");
    assert_eq!(text, format!("cell: {reason}\n{USAGE}\n{closing}\n"));
    let exit = std::fs::read_to_string(root.join("ended"));
    assert_eq!(exit.as_deref().ok(), Some("2"), "the child's end: {ended}");
    assert!(ended.success(), "{ended}");
    assert_eq!(written(&state), [LIFECYCLE], "no admission and no record");
    assert_eq!(counted(&state), SCAN_ENTRIES - START_RESERVE + 1);
}

#[test]
fn an_owner_refused_at_its_entry_frees_the_owner_lock_ahead_of_a_stalled_diagnostic() {
    use super::exercise::{OWNER_LOCK, OWNER_RESERVE, SCAN_ENTRIES};
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_ENTRY";
    if let Some(root) = stalled_child_root(ROOT) {
        let dir = root.join("state");
        let lock = OwnerLock::acquire(&dir).unwrap();
        super::owner_tests::put(&root.join("held"), b"").unwrap();
        let entry = entered(&base(&dir), 1, lock);
        let code = entry.map(drop).map_err(|refused| refused.code);
        super::owner_tests::put(&root.join("ended"), format!("{code:?}").as_bytes()).unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "an_owner_refused_at_its_entry_frees_the_owner_lock_ahead_of_a_stalled_diagnostic",
    );
    let scratch = Scratch::new();
    let (root, state) = (scratch.path(), scratch.path().join("state"));
    std::fs::create_dir(&state).unwrap();
    started(&scratch.held_at(&state), 1);
    filled_to(&state, SCAN_ENTRIES - OWNER_RESERVE + 1);
    let (text, ended) = stalled(case, (ROOT, root), || OwnerLock::acquire(&state));
    let reason = format!(
        "the state directory: QuotaExceeded; the owner reserves {OWNER_RESERVE} of the scan's {SCAN_ENTRIES} entries"
    );
    assert_eq!(text, format!("cell: {reason}\n"));
    let code = std::fs::read_to_string(root.join("ended"));
    let refused = "Err(\"history\")";
    assert_eq!(
        code.as_deref().ok(),
        Some(refused),
        "the child's end: {ended}"
    );
    assert!(ended.success(), "{ended}");
    let names = [OWNER_LOCK, "cell-start.1"];
    assert_eq!(written(&state), names, "no tenure record");
}

#[test]
fn an_owner_refused_behind_its_attach_frees_the_owner_lock_ahead_of_a_stalled_diagnostic() {
    use super::exercise::{OWNER_REMAINDER, SCAN_ENTRIES};
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_ATTACH";
    if let Some(root) = stalled_child_root(ROOT) {
        let dir = root.join("state");
        let base = base(&dir);
        let lock = OwnerLock::acquire(&dir).unwrap();
        let lock = entered(&base, 1, lock).unwrap();
        filled_to(&dir, SCAN_ENTRIES - OWNER_REMAINDER + 1);
        super::owner_tests::put(&root.join("held"), b"").unwrap();
        let torn = std::cell::Cell::new(0);
        let teardown = |()| -> Result<(), String> {
            torn.set(torn.get() + 1);
            Ok(())
        };
        let kept = held_last(&base, 1, (lock, ()), teardown).is_some();
        let ended = format!("{kept} {}", torn.get());
        super::owner_tests::put(&root.join("ended"), ended.as_bytes()).unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "an_owner_refused_behind_its_attach_frees_the_owner_lock_ahead_of_a_stalled_diagnostic",
    );
    let scratch = Scratch::new();
    let (root, state) = (scratch.path(), scratch.path().join("state"));
    std::fs::create_dir(&state).unwrap();
    started(&scratch.held_at(&state), 1);
    let (text, ended) = stalled(case, (ROOT, root), || OwnerLock::acquire(&state));
    let reason = format!(
        "the state directory: QuotaExceeded; the owner reserves {OWNER_REMAINDER} of the scan's {SCAN_ENTRIES} entries"
    );
    assert_eq!(text, format!("cell: {reason}\n"));
    let kept = std::fs::read_to_string(root.join("ended"));
    assert_eq!(
        kept.as_deref().ok(),
        Some("false 1"),
        "the child's end: {ended}"
    );
    assert!(ended.success(), "{ended}");
    let published = super::exercise::opening(&state, 1, &base(&state)).unwrap();
    let published = published.map(|(opening, _)| (opening.open, opening.reason_code));
    assert_eq!(published, Some((Opened::Refused, "history".to_owned())));
}

/// `--nocapture` lets stderr writes reach `/dev/full`; a panic on a failed write gives the child exit code 101.
#[test]
fn a_refused_input_exits_2_where_the_error_stream_is_a_full_device() {
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let executable = std::env::current_exe().unwrap();
    let stop = "storage::device::spdk::hardware_tests::cell::commands::stop";
    let scratch = Scratch::new();
    for (row, case) in [super::units::OWNER_CASE, stop].into_iter().enumerate() {
        let launch = (&[][..], &[][..]);
        let words = super::units::cased_words(
            "unit",
            1,
            launch,
            executable.to_str().unwrap(),
            (case, super::subcommands::Started::Case),
        )
        .unwrap();
        let named = executable.display().to_string();
        let lane = &words[words.iter().position(|word| *word == named).unwrap() + 1..];
        assert!(lane.iter().any(|word| word == "--nocapture"), "{lane:?}");
        let written = scratch.path().join(format!("stderr-{row}"));
        let streams = [full_device(), std::fs::File::create_new(&written).unwrap()];
        for (stream, kept) in streams.into_iter().zip([false, true]) {
            let mut command = std::process::Command::new(&executable);
            command.args(lane).stderr(stream);
            for (name, _) in std::env::vars_os() {
                if name.to_string_lossy().starts_with("KESTRIKE_CELL_") {
                    command.env_remove(name);
                }
            }
            let ran = ran_as_a_child(case, command, false, super::measure::clock_us);
            let (ended, _) = ran.unwrap_or_else(|ran| panic!("{case}: {}", String::from(ran)));
            assert_eq!(
                ended.code(),
                Some(2),
                "{case}, a working stream: {kept}: {ended}"
            );
            if kept {
                let text = std::fs::read_to_string(&written).unwrap();
                let usage = super::exercise::USAGE;
                assert!(text.starts_with("cell: "), "{case}: {text}");
                let reason = text
                    .lines()
                    .next()
                    .and_then(|line| line.strip_prefix("cell: "));
                let closing = format!("cell: refused with 2: {}", reason.unwrap_or_default());
                let ending = format!("\n{usage}\n{closing}\n");
                assert!(text.ends_with(&ending), "{case}: {text}");
                assert_eq!(
                    text.lines().count(),
                    usage.lines().count() + 2,
                    "{case}: {text}"
                );
            }
        }
    }
}

/// `filled` returns 1 when `/dev/full` rejects the refused-open diagnostic. With a file as stderr, the same call
/// writes that diagnostic as one line.
#[test]
fn a_fill_behind_a_refused_open_exits_1_where_the_error_stream_is_a_full_device() {
    const FULL: &str = "KESTRIKE_CELL_CASE_FULL_FAILED";
    if let Some(dir) = std::env::var_os(FULL) {
        let cell = Cell::new(Opened::Refused);
        cell.pattern_published();
        let dial = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
            panic!("a command connected behind a refused open")
        };
        let exit = filled(&cell.exercise, dial).to_string();
        super::owner_tests::put(&Path::new(&dir).join("ended"), exit.as_bytes()).unwrap();
        return;
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_fill_behind_a_refused_open_exits_1_where_the_error_stream_is_a_full_device",
    );
    let scratch = Scratch::new();
    let written = scratch.path().join("stderr");
    let streams = [full_device(), std::fs::File::create_new(&written).unwrap()];
    for (stream, kept) in streams.into_iter().zip([false, true]) {
        let dir = scratch.path().join(format!("kept-{kept}"));
        std::fs::create_dir(&dir).unwrap();
        let ended = child_of(case, |child| {
            child.env(FULL, &dir).stderr(stream);
        });
        let read = std::fs::read_to_string(dir.join("ended"));
        assert_eq!(
            read.as_deref().ok(),
            Some("1"),
            "a working stream: {kept}: the child's end: {ended}"
        );
        assert!(ended.success(), "a working stream: {kept}: {ended}");
    }
    let text = std::fs::read_to_string(&written).unwrap();
    assert_eq!(text, "cell: the last start's open was refused\n");
}

/// After a proven driver stop, `yielded` removes the took record and the mark, frees the owner lock and calls
/// `release`. It returns true only when the teardown finished, the mark is cleared and `release` succeeded.
#[test]
fn a_proven_stop_clears_its_starts_mark_and_releases_and_reads_clean_only_with_each_step() {
    let _quiet = super::binding::spawn_quiet();
    use super::measure::Stopped::{Clean, Unfinished};
    let unfinished = || Unfinished("the arena stayed held".to_owned());
    let boot = || Some(BOOT.to_owned());
    let cases = [
        (unfinished(), boot(), true, false),
        (Clean, boot(), true, true),
        (Clean, boot(), false, false),
    ];
    for (stopped, boot, frees, clean) in cases {
        let scratch = marked_by_start(true);
        let dir = scratch.path();
        let lock = OwnerLock::acquire(dir).unwrap();
        let mut released = None;
        let release = |held: OwnerLock| {
            let lock = OwnerLock::acquire(dir)
                .map(drop)
                .map_err(|error| error.kind());
            drop(held);
            let marked = custody_held(dir, BOOT);
            released = Some((lock, marked));
            if marked {
                return Err("release: the custody mark stands".to_owned());
            }
            frees.then_some(()).ok_or("release: refused".to_owned())
        };
        assert_eq!(
            yielded(dir, (1, boot, true), stopped, lock, release, unheld),
            clean
        );
        let under = Some((Err(std::io::ErrorKind::WouldBlock), false));
        assert_eq!(
            released, under,
            "release under the lock and behind the mark"
        );
        assert!(!custody_held(dir, BOOT));
        assert!(!dir.join(record_name("took", 1)).exists());
        assert!(OwnerLock::acquire(dir).is_ok(), "the lock is free");
    }
    let scratch = marked_by_start(true);
    let dir = scratch.path();
    let mut released = None;
    let release = |held: OwnerLock| {
        released = Some(
            OwnerLock::acquire(dir)
                .map(drop)
                .map_err(|error| error.kind()),
        );
        drop(held);
        Ok(())
    };
    let lock = OwnerLock::acquire(dir).unwrap();
    assert!(!yielded(dir, (1, None, true), Clean, lock, release, unheld));
    let under = Some(Err(std::io::ErrorKind::WouldBlock));
    assert_eq!(released, under, "an unknown boot id");
    assert!(custody_held(dir, BOOT), "an unknown boot id");
    let scratch = Scratch::new();
    let dir = scratch.path();
    started(&scratch.anchored(), 1);
    let lock = OwnerLock::acquire(dir).unwrap();
    let mut released = None;
    let release = |held: OwnerLock| {
        released = Some(
            OwnerLock::acquire(dir)
                .map(drop)
                .map_err(|error| error.kind()),
        );
        drop(held);
        Ok(())
    };
    assert!(yielded(
        dir,
        (1, boot(), false),
        Clean,
        lock,
        release,
        unheld
    ));
    assert_eq!(released, under, "no mark");
    assert!(!custody_held(dir, BOOT), "no mark is written");
}

#[test]
fn a_measures_mark_behind_a_failed_start_stays() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    super::measure::mark(dir, BOOT).unwrap();
    started(&scratch.anchored(), 1);
    let refused = taken(dir, 1, BOOT, true).unwrap_err();
    assert!(
        refused.is_marked() && refused.why().contains("reboot the host"),
        "{refused:?}"
    );
    assert!(!dir.join(super::exercise::record_name("took", 1)).exists());
    assert!(!refused_cleared(dir, 1, Some(BOOT.to_owned())));
    assert!(custody_held(dir, BOOT));
}

#[test]
fn the_owner_of_the_last_start_clears_its_own_mark_on_a_refusal_ahead_of_its_attach() {
    let scratch = marked_by_start(true);
    let dir = scratch.path();
    assert!(
        !refused_cleared(dir, 2, Some(BOOT.to_owned())),
        "another ordinal"
    );
    assert!(
        !refused_cleared(dir, 1, Some(EARLIER.to_owned())),
        "another boot"
    );
    assert!(!refused_cleared(dir, 1, None), "an unknown boot");
    assert!(custody_held(dir, BOOT));
    assert!(refused_cleared(dir, 1, Some(BOOT.to_owned())));
    assert!(!custody_held(dir, BOOT));
}

#[test]
fn a_rerun_of_an_owner_whose_mark_was_cleared_leaves_a_later_mark_of_the_boot() {
    let scratch = marked_by_start(true);
    let dir = scratch.path();
    assert!(mark_cleared(dir, 1, Some(BOOT.to_owned())));
    let took = super::exercise::record_name("took", 1);
    assert_eq!(state::read(dir, &took).unwrap(), None);
    super::measure::mark(dir, BOOT).unwrap();
    assert!(!refused_cleared(dir, 1, Some(BOOT.to_owned())));
    assert!(custody_held(dir, BOOT));
}

pub(super) fn listed(dir: &std::path::Path) -> Vec<std::ffi::OsString> {
    let mut names: Vec<_> = (std::fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().file_name())
        .collect();
    names.sort();
    names
}

#[test]
fn ruled_admits_a_private_state_directory_and_refuses_each_broken_rule_with_nothing_written() {
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
    let link = scratch.path().join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    let premise = super::binding::private_state_dir(scratch.path(), euid());
    if premise.is_ok() {
        assert_eq!(ruled_by(&base(&dir), euid()), Ok(()), "a private control");
    }
    let before = (listed(scratch.path()), listed(&dir));
    let refused = |state: std::path::PathBuf| {
        let why = ruled_by(&base(&state), euid()).unwrap_err();
        assert!(why.starts_with("KESTRIKE_CELL_STATE: "), "{state:?}: {why}");
        why
    };
    let why = refused(link.clone());
    assert!(why.contains("mode 0700"), "a final link: {why}");
    let spaced = scratch.path().join("a state");
    std::fs::create_dir(&spaced).unwrap();
    std::fs::set_permissions(&spaced, Permissions::from_mode(0o700)).unwrap();
    let why = refused(spaced.clone());
    assert!(why.contains("no white space"), "{why}");
    std::fs::remove_dir(&spaced).unwrap();
    for control in ['\u{8}', '\u{7f}', '\u{80}'] {
        let controlled = scratch.path().join(format!("a{control}state"));
        std::fs::create_dir(&controlled).unwrap();
        std::fs::set_permissions(&controlled, Permissions::from_mode(0o700)).unwrap();
        let why = refused(controlled.clone());
        let named = "KESTRIKE_CELL_STATE: a path with no control character";
        assert_eq!(why, named, "{control:?}");
        std::fs::remove_dir(&controlled).unwrap();

        let absent = scratch.path().join(format!("absent-control-{control}"));
        assert_eq!(
            refused(absent),
            named,
            "{control:?} precedes the directory read"
        );
        let spaced = scratch.path().join(format!("absent-spaced- {control}"));
        assert_eq!(
            refused(spaced),
            "KESTRIKE_CELL_STATE: a path of UTF-8 text with no white space",
            "white space takes precedence over {control:?}"
        );
    }
    for spelled in ["state/", "link/", "state/.", "./state"] {
        let why = refused(scratch.path().join(spelled));
        assert!(
            why.contains("spelled as its components"),
            "{spelled}: {why}"
        );
    }
    std::fs::set_permissions(&dir, Permissions::from_mode(0o750)).unwrap();
    let why = refused(dir.clone());
    assert!(why.contains("mode 0700"), "a leaf of mode 0750: {why}");
    std::fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        (listed(scratch.path()), listed(&dir)),
        before,
        "nothing written"
    );
    let run = std::path::PathBuf::from(format!("/run/user/{}", euid()));
    if let Err(shared) = super::binding::private_state_dir(&run, euid()) {
        eprintln!(
            "skipped: a place under /run and a link under it to a directory outside it, for no private {} \
             stands: {}",
            run.display(),
            shared.display()
        );
        return;
    }
    let why = refused(run.clone());
    assert!(why.contains("outside /run"), "{why}");
    let alias = state_guard_alias(&run, &scratch);
    match std::os::unix::fs::symlink(scratch.path(), &alias) {
        Ok(()) => {
            let unlinked = Unlinked(alias.clone());
            let through = ruled_by(&base(&alias.join("state")), euid());
            unlinked.removed().unwrap();
            let why = through.unwrap_err();
            assert!(why.contains("outside /run"), "a link under /run: {why}");
        }
        Err(error) => eprintln!(
            "skipped: a link under /run to a directory outside it, for {} takes none: {:?}",
            run.display(),
            error.kind()
        ),
    }
}

#[test]
fn ruled_refuses_unicode_noncharacters_before_reading_the_state_directory() {
    let scratch = Scratch::new();
    let root = scratch.path();
    let before = listed(root);
    for ch in [
        '\u{fdd0}',
        '\u{fdef}',
        '\u{fffe}',
        '\u{ffff}',
        '\u{1fffe}',
        '\u{10ffff}',
    ] {
        let state = root.join(format!("absent-noncharacter-{ch}"));
        assert_eq!(
            ruled_by(&base(&state), euid()),
            Err("KESTRIKE_CELL_STATE: a path with no Unicode noncharacter".to_owned()),
            "{ch:?} takes precedence over the missing directory"
        );
    }
    for ch in ['\u{fdcf}', '\u{fdf0}', '\u{fffd}', '\u{1fffd}'] {
        let state = root.join(format!("absent-ordinary-{ch}"));
        assert_eq!(
            ruled_by(&base(&state), euid()),
            Err("KESTRIKE_CELL_STATE: NotFound".to_owned()),
            "{ch:?}"
        );
    }
    assert_eq!(listed(root), before, "nothing written");
}

const OWN: u64 = (3 << 32) + 2;

/// `Mem` models the owner identified by `session`. A key's stored version and `pattern` determine its hit payload.
/// With `versioned` false a hit carries those bytes under version 0, as the cache's own owner answers.
struct Mem {
    pattern: Pattern,
    held: HashMap<u64, u64>,
    asked: usize,
    granted: usize,
    session: u64,
    versioned: bool,
}

impl Mem {
    fn new() -> Self {
        Self {
            pattern: pattern(),
            held: HashMap::new(),
            asked: 0,
            granted: usize::MAX,
            session: OWN,
            versioned: true,
        }
    }
}

impl Call for &mut Mem {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        self.asked += 1;
        let (key, version) = (request.key, request.version);
        let replied = match request.op {
            _ if self.asked > self.granted => Replied::Refused,
            Op::Fill => {
                self.held.insert(key, version);
                Replied::Acked
            }
            Op::Invalidate => {
                self.held.remove(&key);
                Replied::Acked
            }
            Op::Get if request.class != self.pattern.class(key) => Replied::Error,
            Op::Get => match self.held.get(&key) {
                Some(&version) => Replied::Hit {
                    version: if self.versioned { version } else { 0 },
                    bytes: self.pattern.content(key, version),
                    at_us: Some(3_000_000),
                    judged_error: false,
                },
                None => Replied::Miss,
            },
        };
        Ok(Reply {
            session: self.session,
            replied,
        })
    }
}

fn loaded_digest() -> String {
    super::tools::sha256_of(include_bytes!("fixtures/workload.json"))
}

fn opened(open: Opened) -> OpenRecord {
    let (warm, accepted) = (open == Opened::Warm, open != Opened::Refused);
    OpenRecord {
        open,
        reason_code: if accepted {
            "Open".to_owned()
        } else {
            STALE.to_owned()
        },
        reason: None,
        generation: accepted.then_some(OWN >> 32),
        session: accepted.then_some(OWN),
        owner_file: warm,
        fallback: false,
        unproven: false,
        stop: None,
        cut: None,
    }
}

/// `Cell` fixes a single start at 1 s on boot `b1`; each test chooses its `Opened` value. Behind a warm or cold open
/// the ready record of start 1 names the digest of the fixture workload.
struct Cell {
    _scratch: Scratch,
    exercise: Exercise,
    _quiet: Option<super::binding::Quiet>,
    connects: std::cell::Cell<u32>,
}

impl Cell {
    fn new(open: Opened) -> Self {
        Self::under(Scratch::new(), open)
    }

    fn under(scratch: Scratch, open: Opened) -> Self {
        Self {
            _quiet: Some(super::binding::spawn_quiet()),
            ..Self::made(scratch, open, "vol0simulated")
        }
    }

    fn beside(open: Opened) -> Self {
        Self::identified(open, "vol0simulated")
    }

    /// `identified` is `beside` over a state directory whose identity record names `serial`.
    fn identified(open: Opened, serial: &str) -> Self {
        Self::made(Scratch::new(), open, serial)
    }

    fn made(scratch: Scratch, open: Opened, serial: &str) -> Self {
        let dir = scratch.path().join("state");
        std::fs::create_dir(&dir).unwrap();
        let mut base = base(&dir);
        base.bytes = 1 << 30;
        let identity = super::record::identity(&base, serial, "nvme1n1");
        state::publish(
            &scratch.held_at(&dir),
            super::record::IDENTITY,
            identity.as_bytes(),
        )
        .unwrap();
        let start = start_record(&base, 1, "b1", (1_000_000, None, None), true);
        state::publish(
            &scratch.held_at(&dir),
            &record_name("start", 1),
            start.as_bytes(),
        )
        .unwrap();
        let tenure = super::exercise::tenure_record(&base, 1);
        state::publish(
            &scratch.held_at(&dir),
            &record_name("tenure", 1),
            tenure.as_bytes(),
        )
        .unwrap();
        if open != Opened::Refused {
            let ready = super::inputs::Base {
                state: scratch.held_at(&dir),
                ..base.clone()
            };
            readied(&ready, 1, &loaded_digest()).unwrap();
        }
        let open = open_record(&base, 1, &opened(open));
        state::publish(
            &scratch.held_at(&dir),
            &record_name("open", 1),
            open.as_bytes(),
        )
        .unwrap();
        let workload = scratch.path().join("workload.json");
        std::fs::write(&workload, include_str!("fixtures/workload.json")).unwrap();
        let exercise = Exercise {
            base,
            workload,
            seed: SEED,
            keys: KEYS,
            event: Event::Plain,
            arm: super::rules::Arm::Event,
            peer: None,
            boundary: None,
        };
        Self {
            _scratch: scratch,
            exercise,
            _quiet: None,
            connects: std::cell::Cell::new(0),
        }
    }

    fn dir(&self) -> &Path {
        &self.exercise.base.state
    }

    /// Each filesystem lookup through the returned path resolves `state` under the fixture's held root.
    fn held(&self) -> std::path::PathBuf {
        self._scratch.held_at(self.dir())
    }

    fn held_at(&self, path: &Path) -> std::path::PathBuf {
        self._scratch.held_at(path)
    }

    fn unannounced(self) -> Self {
        for kind in ["open", "ready"] {
            std::fs::remove_file(self.held().join(record_name(kind, 1))).unwrap();
        }
        self
    }

    fn pattern_published(&self) -> String {
        let snapshot = self.exercise.snapshot().unwrap();
        let (pattern, _) = patterned(&self.exercise, &snapshot).unwrap();
        state::publish(&self.held(), "cell-pattern", pattern.as_bytes()).unwrap();
        pattern
    }

    fn fill(&self, mem: &mut Mem) -> i32 {
        filled(&self.exercise, |_: &Exercise, _: &Pattern, _: &Opening| {
            self.connects.set(self.connects.get() + 1);
            Ok::<_, String>(mem)
        })
    }

    /// `checked` may probe the socket only when `opened()` returns `Opened::Refused`.
    fn check(&self, seen: &Seen, mem: Option<&mut Mem>) -> (i32, String) {
        self.check_through(seen, mem, None)
    }

    /// `check_through` is [`Cell::check`] with the report handed to `publisher`, where a case hands one.
    fn check_through(
        &self,
        seen: &Seen,
        mem: Option<&mut Mem>,
        publisher: Option<super::commands::Publish<'_>>,
    ) -> (i32, String) {
        let (warm, answers) = (self.opened() != Opened::Refused, mem.is_some());
        let listening = |_: &Path| -> Result<bool, String> {
            assert!(!warm, "check probed the socket behind a warm or cold open");
            Ok(answers)
        };
        let connect = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
            self.connects.set(self.connects.get() + 1);
            mem.ok_or_else(|| "no owner answers".to_owned())
        };
        let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
        let exit = checked(
            &self.exercise,
            seen,
            (listening, connect),
            &mut clock,
            &mut out,
            publisher,
        );
        (exit, String::from_utf8(out).unwrap())
    }

    fn opened(&self) -> Opened {
        let line = state::read(self.dir(), &record_name("open", 1));
        Opening::parse(&line.unwrap().unwrap()).unwrap().open
    }
}

fn seen(boot: &str, host_time: bool) -> Seen {
    Seen {
        boot: Some(boot.to_owned()),
        host_time,
    }
}

fn tagged(out: &str, tag: &str) -> Option<Value> {
    let prefix = format!("{tag} ");
    let line = out.lines().find_map(|line| line.strip_prefix(&prefix))?;
    Some(serde_json::from_str(line).unwrap())
}

/// For a warm open, check reports first_hit_ms from the host monotonic clock only when the observed boot ID matches the start record and check reads the host's time namespace; otherwise first_hit_ms is null and CLOCK reads source none.
#[test]
fn fill_then_check_of_a_warm_owner_exit_0_and_time_only_on_the_hosts_clock() {
    let cell = Cell::new(Opened::Warm);
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    let (ledger, _) = Book::open(cell.dir(), &cell.exercise.header())
        .unwrap()
        .unwrap();
    assert_eq!(ledger.lines.len(), pattern().acts().len());
    assert_eq!(
        patterned(&cell.exercise, &cell.exercise.snapshot().unwrap()).map(|(_, standing)| standing),
        Ok(true)
    );
    for (seen, source, first_hit_ms) in [
        (seen("b1", true), "monotonic", Value::from(2_000)),
        (seen("b1", false), "none", Value::Null),
        (seen("b2", true), "none", Value::Null),
    ] {
        let (exit, out) = cell.check(&seen, Some(&mut mem));
        assert_eq!(exit, 0, "{out}");
        let result = tagged(&out, "RESULT").unwrap();
        assert_eq!(
            (&result["ok"], &result["reason_code"]),
            (&Value::Bool(true), &Value::from("Open"))
        );
        assert_eq!(result["first_hit_ms"], first_hit_ms, "{source}");
        assert_eq!(tagged(&out, "CLOCK").unwrap()["source"], source);
    }
}

/// `fill` and `check` read the mappings record of whichever kind `start` bound. Over a record of kind `nvme` that names the identity record's serial they run to exit 0. Over one that names another serial each exits 2 ahead of its connect and leaves the state directory as it was: `fill` where the pattern stands and no ledger does, and `check` in the state that its run to exit 0 left. The start form's record holds no kind, so this case ends there at its first line.
#[test]
fn fill_then_check_run_over_a_record_of_kind_nvme_that_names_the_identity_record_s_serial() {
    let Some(other) = Record::sample().of_another_kind() else {
        return;
    };
    let cell = Cell::new(Opened::Warm);
    cell.pattern_published();
    other.write(&cell.held());
    let before = tree(cell.dir());
    let mut mem = Mem::new();
    assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "another serial");
    assert_eq!((cell.connects.get(), tree(cell.dir())), (0, before));

    let held = other.restated("vol0simulated").unwrap();
    held.write(&cell.held());
    assert_eq!(cell.fill(&mut mem), 0);
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");
    let result = tagged(&out, "RESULT").unwrap();
    assert_eq!(result["ok"], Value::Bool(true), "{out}");

    other.write(&cell.held());
    let before = (tree(cell.dir()), mem.asked, cell.connects.get());
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, out.as_str()), (2, ""), "another serial");
    let after = (tree(cell.dir()), mem.asked, cell.connects.get());
    assert_eq!(after, before, "another serial");
}

/// With no mappings record, `fill` and `check` take an identity serial of the form the binding file's `serial_admitted` accepts, the one `start` takes a device's serial in. In the head form that holds a stated serial with punctuation: behind a refused open `fill` exits 1 ahead of any connect and `check` prints its RESULT and CLOCK and exits 0, as they do over a record of kind `nvme` that names that serial. The start form admits a volume ID alone, and both commands exit 2 there.
#[test]
fn fill_and_check_take_a_punctuated_identity_serial_with_no_mappings_record() {
    let serial = "SN_0.1/a";
    let cell = Cell {
        _quiet: Some(super::binding::spawn_quiet()),
        ..Cell::identified(Opened::Refused, serial)
    };
    let unreached = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("fill connected behind a refused open")
    };
    if !super::binding::serial_admitted(serial) {
        let before = tree(cell.dir());
        assert_eq!(filled(&cell.exercise, unreached), 2);
        let (exit, out) = cell.check(&seen("b1", true), None);
        assert_eq!((exit, out.as_str()), (2, ""));
        assert_eq!((cell.connects.get(), tree(cell.dir())), (0, before));
        return;
    }
    let record = (Record::sample().of_another_kind()).and_then(|record| record.restated(serial));
    for recorded in [None, record] {
        let row = recorded.is_some();
        if let Some(record) = recorded {
            record.write(&cell.held());
        }
        assert_eq!(filled(&cell.exercise, unreached), 1, "a record: {row}");
        let (exit, out) = cell.check(&seen("b1", true), None);
        assert_eq!(exit, 0, "a record: {row}: {out}");
        let result = tagged(&out, "RESULT").unwrap();
        assert_eq!(
            (&result["open"], &result["reason_code"]),
            (&Value::from("refused"), &Value::from("check:open")),
            "a record: {row}"
        );
        assert!(tagged(&out, "CLOCK").is_some(), "a record: {row}: {out}");
    }
}

fn torn_ledger(cell: &Cell) {
    let header = serde_json::to_string(&cell.exercise.header()).unwrap();
    let torn = format!("{header}\n{{\"seq\":0");
    super::owner_tests::put(&cell.dir().join(LEDGER), torn.as_bytes()).unwrap();
}

/// After a warm or cold open, a missing pattern record makes `check` exit 2 before socket access and leaves the state
/// directory as it was.
#[test]
fn check_behind_an_opened_owner_with_no_pattern_record_exits_2_and_writes_nothing() {
    for open in [Opened::Warm, Opened::Cold] {
        for ledger in ["absent", "blank", "torn"] {
            let cell = Cell::new(open);
            assert_eq!(cell.opened(), open);
            if ledger != "absent" {
                drop(Book::create(cell.dir(), &cell.exercise.header()).unwrap());
            }
            let path = cell.dir().join(LEDGER);
            let header = std::fs::read(&path).ok();
            if ledger == "torn" {
                let mut torn = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&path)
                    .unwrap();
                std::io::Write::write_all(&mut torn, br#"{"seq":0"#).unwrap();
            }
            let before = tree(cell.dir());
            let probed = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
            let dialled = std::cell::Cell::new(0);
            let dial = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
                dialled.set(dialled.get() + 1);
                Err("no owner answers".to_owned())
            };
            let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
            let seen = seen("b1", true);
            let exit = checked(
                &cell.exercise,
                &seen,
                (probed, dial),
                &mut clock,
                &mut out,
                None,
            );
            let what = format!("{open:?}, a ledger {ledger}");
            assert_eq!(
                (exit, out.as_slice(), dialled.get()),
                (2, &b""[..], 0),
                "{what}"
            );
            assert_eq!(tree(cell.dir()), before, "{what}");
            for end in [
                end_record(&cell.exercise.base, 1, super::exercise::Ended::Clean),
                end_record(&cell.exercise.base, 1, super::exercise::Ended::Failed),
                pending_end_record(&cell.exercise.base, 1),
            ] {
                state::publish(&cell.held(), &record_name("end", 1), end.as_bytes()).unwrap();
                let ended = tree(cell.dir());
                let exit = checked(
                    &cell.exercise,
                    &seen,
                    (probed, dial),
                    &mut clock,
                    &mut out,
                    None,
                );
                assert_eq!(
                    (exit, out.as_slice(), dialled.get()),
                    (2, &b""[..], 0),
                    "{what}: an ended owner, {end}"
                );
                assert_eq!(tree(cell.dir()), ended, "{what}: an ended owner, {end}");
            }
            state::remove(cell.dir(), &record_name("end", 1)).unwrap();
            cell.pattern_published();
            let exit = checked(
                &cell.exercise,
                &seen,
                (probed, dial),
                &mut clock,
                &mut out,
                None,
            );
            assert_eq!(
                (exit, dialled.get()),
                (1, 1),
                "{what}: a pattern record stands"
            );
            if ledger != "absent" {
                let held = std::fs::read(&path).ok();
                assert_eq!(
                    held, header,
                    "{what}: the ledger's open trims the torn line"
                );
            }
        }
    }
}

/// An end record makes check and fill exit 1 before socket access behind a warm or a cold open. After a refused
/// open, fill exits 1 for every end record, and check exits 1 for clean, pending clean and unreadable end records.
#[test]
fn check_and_fill_behind_an_ended_owner_exit_1_without_reaching_the_socket() {
    for (open, ledger) in [Opened::Warm, Opened::Cold, Opened::Refused]
        .into_iter()
        .flat_map(|open| {
            ["of one refused row", "absent", "torn", "of one act"].map(|ledger| (open, ledger))
        })
    {
        let cell = Cell::new(open);
        assert_eq!(cell.opened(), open);
        let base = &cell.exercise.base;
        let (pattern, _) = patterned(&cell.exercise, &cell.exercise.snapshot().unwrap()).unwrap();
        state::publish(&cell.held(), "cell-pattern", pattern.as_bytes()).unwrap();
        if ledger == "torn" {
            torn_ledger(&cell);
        }
        if ledger == "of one act" {
            let mut book = Book::create(cell.dir(), &cell.exercise.header()).unwrap();
            book.append(Op::Fill, 0, 1, OWN).unwrap();
        }
        if ledger == "of one refused row" {
            drop(Book::create(cell.dir(), &cell.exercise.header()).unwrap());
            let path = cell.dir().join(LEDGER);
            let mut rows = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            std::io::Write::write_all(&mut rows, b"{\"seq\":0}\n").unwrap();
            let read = Book::open(cell.dir(), &cell.exercise.header()).map(drop);
            assert!(read.unwrap_err().starts_with("the ledger's line 0: "));
        }
        let refused = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
            panic!("a command connected behind an ended owner")
        };
        let probed = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
        let seen = seen("b1", true);
        for end in [
            end_record(base, 1, super::exercise::Ended::Clean),
            end_record(base, 1, super::exercise::Ended::Failed),
            pending_end_record(base, 1),
            "{".to_owned(),
        ] {
            std::fs::write(cell.dir().join(record_name("end", 1)), &end).unwrap();
            let before = tree(cell.dir());
            let what = format!("{open:?}, a ledger {ledger}, the end record {end}");
            let failed = end == end_record(base, 1, super::exercise::Ended::Failed);
            if open != Opened::Refused || !failed {
                let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
                let exit = checked(
                    &cell.exercise,
                    &seen,
                    (probed, refused),
                    &mut clock,
                    &mut out,
                    None,
                );
                assert_eq!((exit, out.as_slice()), (1, &b""[..]), "{what}");
                assert_eq!(tree(cell.dir()), before, "{what}: check");
            }
            assert_eq!(filled(&cell.exercise, refused), 1, "{what}");
            assert_eq!(tree(cell.dir()), before, "{what}: fill");
        }
        if open != Opened::Refused && ledger.starts_with("of one") {
            std::fs::remove_file(cell.dir().join(record_name("end", 1))).unwrap();
            assert_eq!(filled(&cell.exercise, refused), 2, "no end record");
        }
        let end = cell.dir().join(record_name("end", 1));
        let _ = std::fs::remove_file(&end);
        std::fs::create_dir(&end).unwrap();
        let before = tree(cell.dir());
        let what = format!("{open:?}, a ledger {ledger}, an end record's name that is a directory");
        let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
        let exit = checked(
            &cell.exercise,
            &seen,
            (probed, refused),
            &mut clock,
            &mut out,
            None,
        );
        assert_eq!((exit, out.as_slice()), (2, &b""[..]), "{what}");
        assert_eq!(filled(&cell.exercise, refused), 2, "{what}");
        assert_eq!(tree(cell.dir()), before, "{what}");
    }
}

#[test]
fn fill_and_check_refuse_the_end_record_and_stop_releases_where_the_failed_line_is_refused_over_other_text()
 {
    let rows = [false, true]
        .into_iter()
        .flat_map(|torn| [false, true].map(|another| (torn, another)));
    for (torn, another) in rows {
        let cell = Cell::new(Opened::Warm);
        let (base, dir) = (&cell.exercise.base, cell.dir());
        cell.pattern_published();
        match torn {
            true => torn_ledger(&cell),
            false => {
                let mut book = Book::create(dir, &cell.exercise.header()).unwrap();
                book.append(Op::Fill, 0, 1, OWN).unwrap();
            }
        }
        let planted = match another {
            true => end_record(base, 2, Ended::Clean),
            false => "1\n".to_owned(),
        };
        let what = format!("a torn ledger {torn}, the end name holds {planted:?}");
        let mut calls = 0;
        let mut planting = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            match calls {
                1 => return put(dir, name, bytes, form),
                2 => {
                    std::fs::remove_file(dir.join(name)).unwrap();
                    super::owner_tests::put(&dir.join(name), planted.as_bytes()).unwrap();
                }
                _ => {}
            }
            Err(std::io::Error::other("the clean line or its failed line"))
        };
        let ended = end_published_by(base, 1, Ended::Clean, &mut planting);
        assert_eq!(
            (ended, calls),
            (1, 2),
            "{what}: no failed line over the entry"
        );
        let held = state::read(dir, &record_name("end", 1)).unwrap();
        assert_eq!(held.as_deref(), Some(planted.as_str()), "{what}");
        let unread = Err("cell-end.1 is no record of this run, cycle and ordinal".to_owned());
        assert_eq!(end_status(dir, 1, base), unread, "{what}");
        let refused = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
            panic!("a command connected behind an ended owner")
        };
        let probed = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
        let before = tree(dir);
        assert_eq!(filled(&cell.exercise, refused), 1, "{what}: fill");
        assert_eq!(tree(dir), before, "{what}: fill");
        let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
        let seen = seen("b1", true);
        let exit = checked(
            &cell.exercise,
            &seen,
            (probed, refused),
            &mut clock,
            &mut out,
            None,
        );
        assert_eq!((exit, out.as_slice()), (1, &b""[..]), "{what}: check");
        assert_eq!(tree(dir), before, "{what}: check");
        let stopped = stopped_with_no_unit(base);
        let released = Some("vol0simulated".to_owned());
        assert_eq!(stopped, (1, released), "{what}: stop and its release");
        let held = state::read(dir, &record_name("end", 1)).unwrap();
        assert_eq!(
            held.as_deref(),
            Some(planted.as_str()),
            "{what}: behind stop"
        );
    }
}

#[test]
fn a_state_directory_past_the_scan_budget_refuses_each_scan_and_one_at_it_reads_as_without_its_foreign_entries()
 {
    use super::exercise::{SCAN_ENTRIES, opening, ordinals};
    let foreign = |dir: &Path, from: usize, count: usize| {
        for entry in from..from + count {
            std::fs::File::create_new(dir.join(format!("foreign-{entry}"))).unwrap();
        }
    };
    let quota = || "the state directory: QuotaExceeded".to_owned();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let stop = |dir: &Path| super::units::stop_exit_by(dir, &base, false, &mut opening);
    let empty = stop(dir);
    assert_eq!(empty, Ok(0), "an empty directory");
    foreign(dir, 0, SCAN_ENTRIES);
    assert_eq!(
        ordinals(dir, "open").map_err(|error| error.kind()),
        Ok(Vec::new())
    );
    assert_eq!(stop(dir), empty, "at the budget");
    foreign(dir, SCAN_ENTRIES, 1);
    let past = ordinals(dir, "open").unwrap_err();
    let named = format!("the state directory holds more than {SCAN_ENTRIES} entries");
    assert_eq!(
        (past.kind(), past.to_string()),
        (std::io::ErrorKind::QuotaExceeded, named)
    );
    assert_eq!(stop(dir), Err(quota()), "past the budget");

    let cell = Cell::beside(Opened::Warm);
    cell.pattern_published();
    let open = |cell: &Cell| {
        let workload = cell.exercise.snapshot().unwrap();
        last_open(&cell.exercise, &workload).map(|(last, opening)| (last, opening.open))
    };
    let answered = open(&cell);
    assert_eq!(answered, Ok((1, Opened::Warm)));
    let held = std::fs::read_dir(cell.dir()).unwrap().count();
    foreign(cell.dir(), 0, SCAN_ENTRIES - held);
    assert_eq!(open(&cell), answered, "at the budget");
    foreign(cell.dir(), SCAN_ENTRIES - held, 1);
    assert_eq!(open(&cell), Err(quota()), "past the budget");
    let dial = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("a command connected past the scan's budget")
    };
    let probed = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
    assert_eq!(filled(&cell.exercise, dial), 2, "fill");
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let seen = seen("b1", true);
    let exit = checked(
        &cell.exercise,
        &seen,
        (probed, dial),
        &mut clock,
        &mut out,
        None,
    );
    assert_eq!((exit, out.as_slice()), (2, &b""[..]), "check");
}

#[test]
fn start_fill_and_check_keep_their_reserve_of_the_scan_budget_and_write_nothing_past_it() {
    use super::exercise::{CHECK_RESERVE, FILL_RESERVE, SCAN_ENTRIES, START_RESERVE};
    let reserves = [START_RESERVE, FILL_RESERVE, CHECK_RESERVE];
    assert_eq!(reserves, [64, 8, 8], "each command's reserve");
    let filled_to = |dir: &Path, entries: usize| {
        let held = std::fs::read_dir(dir).unwrap().count();
        for entry in held..entries {
            std::fs::File::create_new(dir.join(format!("foreign-{entry}"))).unwrap();
        }
        assert_eq!(std::fs::read_dir(dir).unwrap().count(), entries);
    };
    let listed = |dir: &Path| {
        let mut names: Vec<_> = (std::fs::read_dir(dir).unwrap())
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    let refusal = |command: &str, reserve: usize| {
        format!(
            "the state directory: QuotaExceeded; {command} reserves {reserve} of the scan's {SCAN_ENTRIES} entries"
        )
    };
    let dir = |cell: &Cell| cell.dir().to_owned();
    let dialled = std::cell::Cell::new(0);
    let unanswered = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        dialled.set(dialled.get() + 1);
        Err("no owner answers".to_owned())
    };
    let refused = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("a command connected past its reserve")
    };
    let probed = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
    let seen = seen("b1", true);
    for (command, reserve) in [("fill", FILL_RESERVE), ("check", CHECK_RESERVE)] {
        let cell = Cell::beside(Opened::Warm);
        cell.pattern_published();
        let fill = |dial: bool| match dial {
            true => filled(&cell.exercise, unanswered),
            false => filled(&cell.exercise, refused),
        };
        let check = |dial: bool| {
            let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
            let exit = match dial {
                true => checked(
                    &cell.exercise,
                    &seen,
                    (probed, unanswered),
                    &mut clock,
                    &mut out,
                    None,
                ),
                false => checked(
                    &cell.exercise,
                    &seen,
                    (probed, refused),
                    &mut clock,
                    &mut out,
                    None,
                ),
            };
            assert!(out.is_empty(), "{command}");
            exit
        };
        let command_of = |dial: bool| {
            if command == "fill" {
                fill(dial)
            } else {
                check(dial)
            }
        };
        filled_to(&dir(&cell), SCAN_ENTRIES - reserve);
        assert_eq!(
            command_of(true),
            1,
            "{command} at the budget less its reserve"
        );
        assert_eq!(
            dialled.replace(0),
            1,
            "{command} at the budget less its reserve reaches its connect"
        );
        let at = std::fs::read_dir(dir(&cell)).unwrap().count();
        filled_to(&dir(&cell), at.max(SCAN_ENTRIES - reserve + 1));
        let before = listed(&dir(&cell));
        assert_eq!(command_of(false), 2, "{command} one entry past its reserve");
        assert_eq!(listed(&dir(&cell)), before, "{command} writes nothing");
        let reason = super::exercise::reserved(&dir(&cell), command, reserve);
        assert_eq!(reason, Err(refusal(command, reserve)), "{command}");
    }

    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: start's reserve rows need the host's PID namespace");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let (scratch, admitted) = launchable_in(private_scratch());
    let state = scratch.path().join("state");
    filled_to(&state, SCAN_ENTRIES - START_RESERVE);
    let read = SNAPSHOTS.get();
    assert_eq!(
        started_as(&admitted, &host, Counted(0)),
        (7, 1, 1),
        "start at the budget less its reserve"
    );
    assert_eq!(SNAPSHOTS.get() - read, 1, "start at its reserve reads once");
    filled_to(&state, SCAN_ENTRIES - START_RESERVE + 1);
    let before = listed(&state);
    let read = SNAPSHOTS.get();
    assert_eq!(
        started_as(&admitted, &host, Counted(0)),
        (2, 0, 0),
        "start one entry past its reserve"
    );
    assert_eq!(SNAPSHOTS.get() - read, 0, "start refuses before reading");
    assert_eq!(listed(&state), before, "start writes nothing");
    let reason = super::exercise::reserved(&state, "start", START_RESERVE);
    assert_eq!(reason, Err(refusal("start", START_RESERVE)));
    let absent = super::exercise::reserved(&state.join("absent"), "start", START_RESERVE);
    let unlisted = Err("the state directory: NotFound".to_owned());
    assert_eq!(absent, unlisted, "a state directory that cannot be listed");
}

#[test]
fn an_owner_enters_within_its_reserve_and_is_refused_behind_its_attach_past_the_scan_budget() {
    use super::exercise::{OWNER_LOCK, OWNER_REMAINDER, OWNER_RESERVE, SCAN_ENTRIES};
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    started(&scratch.anchored(), 1);
    let lock = OwnerLock::acquire(dir).unwrap();
    let tenure = dir.join(record_name("tenure", 1));
    filled_to(dir, SCAN_ENTRIES - OWNER_RESERVE + 1);
    let refused = entered(&base, 1, lock).unwrap_err();
    assert_eq!(refused.code, "history", "one entry past the reserve");
    assert!(!tenure.exists(), "a refused owner writes no tenure record");
    assert_eq!(counted(dir), SCAN_ENTRIES - OWNER_RESERVE + 1);
    assert!(dir.join(OWNER_LOCK).is_file(), "the owner lock's file");
    std::fs::remove_file(dir.join(format!("foreign-{}", SCAN_ENTRIES - OWNER_RESERVE))).unwrap();
    let lock = OwnerLock::acquire(dir).expect("the refusal freed the lock");
    assert!(entered(&base, 1, lock).is_ok(), "at the reserve");
    assert!(tenure.is_file(), "the tenure record");

    assert_eq!(OWNER_REMAINDER, OWNER_RESERVE - 2, "less the tenure record");
    for (entries, kept, what) in [
        (
            SCAN_ENTRIES - OWNER_REMAINDER,
            true,
            "at the remaining reserve",
        ),
        (
            SCAN_ENTRIES - OWNER_REMAINDER + 1,
            false,
            "one entry past it",
        ),
        (SCAN_ENTRIES, false, "grown to the budget"),
        (SCAN_ENTRIES + 1, false, "past the budget"),
    ] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        let base = super::exercise_tests::base(dir);
        started(&scratch.anchored(), 1);
        let lock = OwnerLock::acquire(dir).unwrap();
        let lock = entered(&base, 1, lock).unwrap();
        filled_to(dir, entries);
        let teardowns = std::cell::Cell::new(0);
        let teardown = |()| -> Result<(), String> {
            let held = OwnerLock::acquire(dir).map(drop);
            assert!(held.is_err(), "the lock is held at the teardown");
            teardowns.set(teardowns.get() + 1);
            Ok(())
        };
        let held = held_last(&base, 1, (lock, ()), teardown);
        assert_eq!(
            (held.is_some(), teardowns.get()),
            (kept, u32::from(!kept)),
            "{what}"
        );
        drop(held);
        let published = super::exercise::opening(dir, 1, &base).unwrap();
        let published = published.map(|(opening, _)| (opening.open, opening.reason_code));
        let refusal = (!kept).then(|| (Opened::Refused, "history".to_owned()));
        assert_eq!(published, refusal, "{what}");
        assert!(OwnerLock::acquire(dir).is_ok(), "{what}: the lock is free");
        let mark = std::fs::symlink_metadata(dir.join("cell-unstopped"));
        assert!(mark.is_err(), "{what}: no custody mark");
    }
}

#[test]
fn a_start_whose_directory_grows_behind_its_preflight_is_refused_under_the_lifecycle_lock() {
    use super::commands::idle_with_room;
    use super::exercise::{SCAN_ENTRIES, START_RESERVE};
    struct Growing(std::path::PathBuf, usize);
    impl Units for Growing {
        fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
            for entry in 0..self.1 {
                std::fs::File::create_new(self.0.join(format!("late-{entry}"))).unwrap();
            }
            Ok(Vec::new())
        }

        fn stop(&mut self, _: &str, _: u64) -> Result<Stopped, String> {
            panic!("start stopped a unit")
        }

        fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
            panic!("start read a unit's launch")
        }
    }
    let _quiet = super::binding::spawn_quiet();
    for (late, exit) in [(0, Ok(())), (1, Err(2))] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        for entry in 0..SCAN_ENTRIES - START_RESERVE {
            std::fs::File::create_new(dir.join(format!("foreign-{entry}"))).unwrap();
        }
        let preflight = super::exercise::reserved(dir, "start", START_RESERVE);
        assert_eq!(preflight, Ok(()), "the preflight admits the directory");
        let cycle = lifecycle(dir).unwrap();
        let mut units = Growing(dir.to_owned(), late);
        let row = format!("entries behind the preflight: {late}");
        let roomy = idle_with_room(cycle, &mut units, &base);
        assert_eq!(
            roomy.as_ref().map(|_| ()).map_err(|exit| *exit),
            exit,
            "{row}"
        );
        let free = lifecycle(dir).is_ok();
        assert_eq!(free, exit.is_err(), "{row}: a refusal frees the lock");
        let records = ["cell-start.1", super::record::IDENTITY];
        let written = records.iter().filter(|name| dir.join(name).exists());
        assert_eq!(written.count(), 0, "{row}: no record is written");
    }
}

#[test]
fn start_fill_and_check_each_ask_for_their_own_reserve_under_their_own_name() {
    let source = include_str!("commands.rs");
    for call in [
        r#"reserved(&exercise.base.state, "start", START_RESERVE)?;"#,
        r#"reserved(&exercise.base.state, "fill", FILL_RESERVE)?;"#,
        r#"reserved(&base.state, "check", CHECK_RESERVE)?;"#,
        r#"if let Err(reason) = reserved(dir, "the owner", OWNER_RESERVE) {"#,
        r#"match reserved(&base.state, "start", START_RESERVE) {"#,
        r#"reserved(&base.state, "the owner", OWNER_REMAINDER);"#,
        r#"roomed(&exercise.base, "fill", FILL_RESERVE)?"#,
        r#"roomed(&exercise.base, "check", CHECK_RESERVE)?"#,
        "match reserved(&base.state, command, reserve) {",
    ] {
        assert_eq!(source.matches(call).count(), 1, "{call}");
    }
    assert_eq!(source.matches("reserved(").count(), 7, "calls of reserved");
}

#[test]
fn the_scan_budget_keeps_an_error_s_kind_and_asks_for_no_entry_past_the_budget() {
    use super::exercise::budgeted;
    use std::io::{Error, ErrorKind};
    let ok = |count: usize| (0..count).map(Ok::<usize, Error>);
    let read_by = |entries: Box<dyn Iterator<Item = std::io::Result<usize>>>| {
        let read = budgeted(entries, 3).map(|entry| entry.map_err(|error| error.kind()));
        read.collect::<Vec<_>>()
    };
    let read = [Ok(0), Ok(1), Ok(2)];
    assert_eq!(read_by(Box::new(ok(3))), read, "at the budget");
    let denied = std::iter::once(Err(Error::from(ErrorKind::PermissionDenied)));
    assert_eq!(
        read_by(Box::new(ok(3).chain(denied))),
        [&read[..], &[Err(ErrorKind::PermissionDenied)]].concat(),
        "an error behind the budget's last entry"
    );
    let unasked = std::iter::from_fn(|| -> Option<std::io::Result<usize>> {
        panic!("the scan asked for an entry behind the one past its budget")
    });
    assert_eq!(
        read_by(Box::new(ok(4).chain(unasked))),
        [&read[..], &[Err(ErrorKind::QuotaExceeded)]].concat(),
        "one entry past the budget"
    );
}

#[test]
fn fill_and_check_behind_a_refused_open_exit_1_and_leave_a_torn_ledger_as_it_stood() {
    let cell = Cell::new(Opened::Refused);
    cell.pattern_published();
    torn_ledger(&cell);
    let dial = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("a command connected behind a refused open")
    };
    let probed = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
    let before = tree(cell.dir());
    assert_eq!(filled(&cell.exercise, dial), 1);
    assert_eq!(tree(cell.dir()), before, "fill");
    std::fs::write(cell.dir().join(record_name("end", 1)), "{").unwrap();
    let before = tree(cell.dir());
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let seen = seen("b1", true);
    let exit = checked(
        &cell.exercise,
        &seen,
        (probed, dial),
        &mut clock,
        &mut out,
        None,
    );
    assert_eq!((exit, out.as_slice()), (1, &b""[..]));
    assert_eq!(tree(cell.dir()), before, "check");
}

/// On a refused open, a pending ready record for another workload makes fill and check exit 2. Both commands leave
/// the state directory's entries and bytes unchanged, with no ledger and with a ledger whose last row is torn.
#[test]
fn a_pending_ready_record_of_another_workload_refuses_fill_and_check_behind_a_refused_open() {
    let other = super::tools::sha256_of(
        include_str!("fixtures/workload.json")
            .replace("[64, 256]", "[128, 256]")
            .as_bytes(),
    );
    for (digest, torn, exits, probes) in [
        (other.clone(), false, (2, 2), 0),
        (other, true, (2, 2), 0),
        (loaded_digest(), false, (1, 0), 1),
    ] {
        let cell = Cell::new(Opened::Refused);
        let base = &cell.exercise.base;
        let pending = pending_ready_record(base, 1, &digest);
        state::publish(
            &cell.held(),
            &super::units::ready_name(1),
            pending.as_bytes(),
        )
        .unwrap();
        if torn {
            drop(Book::create(cell.dir(), &cell.exercise.header()).unwrap());
            let ledger = cell.dir().join(LEDGER);
            let mut ledger = std::fs::OpenOptions::new().append(true).open(ledger);
            std::io::Write::write_all(ledger.as_mut().unwrap(), br#"{"seq":0"#).unwrap();
        }
        let before = tree(cell.dir());
        let refused = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
            panic!("fill connected behind a refused open")
        };
        assert_eq!(filled(&cell.exercise, refused), exits.0, "{digest}");
        if exits.0 == 2 {
            assert_eq!(tree(cell.dir()), before, "fill, a torn ledger: {torn}");
        }
        let probed = std::cell::Cell::new(0);
        let listening = |_: &Path| -> Result<bool, String> {
            probed.set(probed.get() + 1);
            Ok(false)
        };
        let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
        let seen = seen("b1", true);
        let exit = checked(
            &cell.exercise,
            &seen,
            (listening, refused),
            &mut clock,
            &mut out,
            None,
        );
        let out = String::from_utf8(out).unwrap();
        assert_eq!((exit, probed.get()), (exits.1, probes), "{digest}: {out}");
        if exits.1 == 2 {
            assert!(out.is_empty(), "{out}");
            assert_eq!(tree(cell.dir()), before, "check, a torn ledger: {torn}");
            for written in [LEDGER, "cell-pattern"] {
                assert_eq!(cell.dir().join(written).exists(), torn && written == LEDGER);
            }
        }
    }
}

/// On a refused open, fill exits 1 before socket access; check exits 0 and reports open="refused" and reason_code="check:open" in RESULT.
#[test]
fn a_refused_open_gives_fill_1_and_check_a_result_where_no_owner_listens() {
    let cell = Cell::new(Opened::Refused);
    let refused = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("fill connected behind a refused open")
    };
    assert_eq!(filled(&cell.exercise, refused), 1);
    let (exit, out) = cell.check(&seen("b1", true), None);
    assert_eq!(exit, 0, "{out}");
    let result = tagged(&out, "RESULT").unwrap();
    assert_eq!(
        (&result["open"], &result["reason_code"]),
        (&Value::from("refused"), &Value::from("check:open"))
    );
}

struct Missing(Arc<std::sync::Mutex<Vec<u64>>>);

impl Ops for Missing {
    fn start(&mut self, _: u64, request: Request) -> Option<Outcome> {
        if request.op == Op::Get {
            self.0.lock().unwrap().push(request.key);
        }
        Some(Outcome::Miss)
    }

    fn settle(&mut self, _: &mut Vec<(u64, Outcome)>) {}
}

#[test]
fn check_behind_a_refused_open_reads_an_answering_owner_of_the_session_it_names() {
    let cell = Cell::under(state_scratch(), Opened::Refused);
    let base = &cell.exercise.base;
    let desk = Desk::new(&base.run, base.cycle, OWN);
    let mut server = Server::bind(&base.state, desk).unwrap();
    let done = Arc::new(AtomicBool::new(false));
    let ended = Arc::clone(&done);
    let reads = Arc::new(std::sync::Mutex::new(Vec::new()));
    let mut asked = Missing(Arc::clone(&reads));
    let owner = std::thread::spawn(move || {
        while !ended.load(Ordering::Relaxed) {
            server.turn(&mut asked).unwrap();
            std::thread::yield_now();
        }
    });
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let seen = seen("b1", true);
    let exit = checked(
        &cell.exercise,
        &seen,
        (answering, remote),
        &mut clock,
        &mut out,
        None,
    );
    done.store(true, Ordering::Relaxed);
    owner.join().unwrap();
    let out = String::from_utf8(out).unwrap();
    assert_eq!(exit, 0, "{out}");
    let result = tagged(&out, "RESULT").unwrap();
    assert_eq!(&result["open"], &Value::from("refused"));
    let mut read = reads.lock().unwrap().clone();
    read.sort_unstable();
    let keys: Vec<u64> = (0..cell.exercise.keys).collect();
    assert_eq!(read, keys, "each key read once");
}

/// A fill interrupted at its first act still records the weights. On a mismatch, the next fill exits 2 before its first request. After a complete fill, check exits 2 on a mismatch before its first read, with empty output.
#[test]
fn fill_and_check_of_other_weights_than_the_pattern_record_exit_2() {
    let weights = include_str!("fixtures/workload.json").replace("[1, 3]", "[3, 1]");
    let cut = Cell::new(Opened::Warm);
    assert_eq!(
        cut.fill(&mut Mem {
            granted: 0,
            ..Mem::new()
        }),
        1
    );
    std::fs::write(&cut.exercise.workload, &weights).unwrap();
    let mut mem = Mem::new();
    assert_eq!(cut.fill(&mut mem), 2);
    assert_eq!(mem.asked, 0);
    let whole = Cell::beside(Opened::Warm);
    assert_eq!(whole.fill(&mut mem), 0);
    std::fs::write(&whole.exercise.workload, &weights).unwrap();
    let asked = mem.asked;
    let (exit, out) = whole.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, out.as_str(), mem.asked), (2, "", asked));
}

#[test]
fn fill_and_check_refuse_a_pattern_record_that_cannot_be_read() {
    let effects: [(&str, Linked); 3] = [
        ("a directory", |path, _| std::fs::create_dir(path).unwrap()),
        ("bytes of no text", |path, _| {
            std::fs::write(path, b"\xff\n").unwrap()
        }),
        ("a link", |path, line| {
            std::os::unix::fs::symlink(line, path).unwrap()
        }),
    ];
    for open in [Opened::Warm, Opened::Cold, Opened::Refused] {
        for ledger in ["absent", "torn"] {
            for (entry, effect) in effects {
                let cell = Cell::new(open);
                let workload = cell.exercise.snapshot().unwrap();
                let (line, _) = patterned(&cell.exercise, &workload).unwrap();
                let target = cell.exercise.workload.with_file_name("pattern-line");
                std::fs::write(&target, &line).unwrap();
                effect(&cell.dir().join("cell-pattern"), &target);
                if ledger == "torn" {
                    torn_ledger(&cell);
                }
                let before = tree(cell.dir());
                let what = format!("{open:?}, {entry}, a ledger {ledger}");
                let dial = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
                    panic!("{what}: a command connected")
                };
                let probed = |_: &Path| -> Result<bool, String> { panic!("{what}: check probed") };
                assert_eq!(filled(&cell.exercise, dial), 2, "{what}");
                assert_eq!(tree(cell.dir()), before, "{what}: fill");
                let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
                let seen = seen("b1", true);
                let exit = checked(
                    &cell.exercise,
                    &seen,
                    (probed, dial),
                    &mut clock,
                    &mut out,
                    None,
                );
                assert_eq!((exit, out.as_slice()), (2, &b""[..]), "{what}");
                assert_eq!(tree(cell.dir()), before, "{what}: check");
            }
        }
    }
}

#[test]
fn fill_and_check_refuse_a_workload_at_the_pattern_records_staging_name() {
    let mut cell = Cell::new(Opened::Warm);
    let pattern = cell.pattern_published();
    let staged = cell.dir().join("cell-pattern.tmp");
    let workload = include_str!("fixtures/workload.json");
    std::fs::write(&staged, workload).unwrap();
    let alias = cell.exercise.workload.with_file_name("alias.json");
    std::os::unix::fs::symlink(&staged, &alias).unwrap();
    let outside = cell.exercise.workload.clone();
    for path in [staged.clone(), alias] {
        cell.exercise.workload = path;
        let mut mem = Mem::new();
        assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0));
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0));
        assert_eq!(std::fs::read_to_string(&staged).unwrap(), workload);
        let held = std::fs::read_to_string(cell.dir().join("cell-pattern"));
        assert_eq!(held.unwrap(), pattern);
        assert!(!cell.dir().join(LEDGER).exists());
    }
    cell.exercise.workload = outside;
    assert_eq!(
        cell.fill(&mut Mem::new()),
        0,
        "the same workload outside the state directory"
    );
}

#[test]
fn fill_and_check_refuse_a_peer_input_at_the_pattern_records_staging_name() {
    let mut cell = Cell::new(Opened::Warm);
    succeeding(
        &mut cell,
        &Header::new("made-run-1", 4, SEED, KEYS),
        &[(0, 1)],
    );
    let (open, ledger) = cell.exercise.peer.clone().unwrap();
    let pattern = cell.pattern_published();
    let staged = cell.dir().join("cell-pattern.tmp");
    for at in [0, 1] {
        std::fs::copy([&open, &ledger][at], &staged).unwrap();
        let record = std::fs::read(&staged).unwrap();
        let mut pair = [open.clone(), ledger.clone()];
        pair[at].clone_from(&staged);
        let [peer_open, peer_ledger] = pair;
        cell.exercise.peer = Some((peer_open, peer_ledger));
        let mut mem = Mem::new();
        assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "input {at}");
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0), "input {at}");
        assert_eq!(std::fs::read(&staged).unwrap(), record);
        let held = std::fs::read_to_string(cell.dir().join("cell-pattern"));
        assert_eq!(held.unwrap(), pattern);
        assert!(!cell.dir().join(LEDGER).exists());
        std::fs::remove_file(&staged).unwrap();
    }
    cell.exercise.peer = Some((open, ledger));
    let mut mem = Mem::new();
    assert_eq!(
        cell.fill(&mut mem),
        0,
        "the same pair outside the state directory"
    );
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");
}

#[test]
fn fill_and_check_refuse_a_peer_ledger_that_is_the_local_ledger() {
    for linked in [false, true] {
        let mut cell = Cell::new(Opened::Warm);
        drop(Book::create(cell.dir(), &cell.exercise.header()).unwrap());
        let ledger = cell.dir().join(LEDGER);
        let mut bytes = std::fs::read(&ledger).unwrap();
        bytes.extend_from_slice(br#"{"seq":0"#);
        std::fs::write(&ledger, &bytes).unwrap();
        let alias = cell.exercise.workload.with_file_name("peer-ledger");
        if linked {
            std::fs::hard_link(&ledger, &alias).unwrap();
        }
        let named = if linked { alias } else { ledger.clone() };
        let open = cell.exercise.workload.with_file_name("peer-open");
        std::fs::copy(cell.dir().join(record_name("open", 1)), &open).unwrap();
        cell.exercise.event = Event::Successor;
        cell.exercise.peer = Some((open, named));
        let refused = peer(&cell.exercise).unwrap_err();
        assert!(refused.contains("this cycle's own ledger"), "{refused}");
        let mut mem = Mem::new();
        assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "linked {linked}");
        cell.pattern_published();
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0));
        assert_eq!(std::fs::read(&ledger).unwrap(), bytes, "linked {linked}");
    }
}

#[test]
fn a_second_fill_leaves_the_pattern_record_of_the_fill_that_holds_the_ledger() {
    for granted in [usize::MAX, 0] {
        let first = Cell::new(Opened::Warm);
        let mut second = first.exercise.clone();
        second.workload = first.exercise.workload.with_file_name("other.json");
        let other = include_str!("fixtures/workload.json").replace("[1, 3]", "[3, 1]");
        std::fs::write(&second.workload, &other).unwrap();
        let other = super::tools::sha256_of(other.as_bytes());
        readied(&first.exercise.base, 1, &other).unwrap();
        let (mut held, mut late) = (Mem::new(), Mem::new());
        held.granted = granted;
        let exit = filled(&second, |_: &Exercise, _: &Pattern, _: &Opening| {
            readied(&first.exercise.base, 1, &loaded_digest()).unwrap();
            assert_eq!(first.fill(&mut held), i32::from(granted == 0));
            Ok::<_, String>(&mut late)
        });
        assert_eq!((exit, late.asked), (1, 0), "granted {granted}");
        let snapshot = first.exercise.snapshot().unwrap();
        let standing = patterned(&first.exercise, &snapshot).map(|(_, standing)| standing);
        assert_eq!(standing, Ok(true), "granted {granted}");
    }
}

#[test]
fn check_behind_a_refused_open_exits_1_over_an_end_record_it_cannot_read() {
    let mut cell = Cell::new(Opened::Refused);
    cell.exercise.event = Event::Return;
    let listening = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("check connected behind an unreadable end record")
    };
    let end = record_name("end", 1);
    for torn in [&b"{"[..], b"{\"form\":1,\"ordinal\":1,\"status\":7}\n"] {
        std::fs::write(cell.dir().join(&end), torn).unwrap();
        let mut out = Vec::new();
        let exit = checked(
            &cell.exercise,
            &seen("b1", true),
            (listening, connect),
            &mut || Some(3_000_000),
            &mut out,
            None,
        );
        assert_eq!((exit, out.len()), (1, 0));
    }
    let failed = end_record(&cell.exercise.base, 1, Ended::Failed);
    std::fs::write(cell.dir().join(&end), failed).unwrap();
    let (exit, out) = cell.check(&seen("b1", true), None);
    assert_eq!(exit, 0, "{out}");
    let result = tagged(&out, "RESULT").unwrap();
    assert_eq!(result["open"], "refused");
    assert_eq!(result["reason_code"], STALE);
    let clean = end_record(&cell.exercise.base, 1, Ended::Clean);
    std::fs::write(cell.dir().join(&end), clean).unwrap();
    let mut out = Vec::new();
    let exit = checked(
        &cell.exercise,
        &seen("b1", true),
        (listening, connect),
        &mut || Some(3_000_000),
        &mut out,
        None,
    );
    assert_eq!((exit, out.len()), (1, 0), "a clean end record");
}

/// Given a refused open and a clean end record, `checked` returns 1 and leaves the state directory unchanged
/// whether the ledger is absent or holds rows the reader refuses.
#[test]
fn check_over_a_refused_open_beside_a_clean_end_record_exits_1_and_creates_no_ledger() {
    let cell = Cell::new(Opened::Refused);
    let clean = end_record(&cell.exercise.base, 1, Ended::Clean);
    state::publish(&cell.held(), &record_name("end", 1), clean.as_bytes()).unwrap();
    let listening = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("check connected behind a clean end record")
    };
    for ledger in [None, Some(&b"rows the reader refuses\n"[..])] {
        if let Some(rows) = ledger {
            std::fs::write(cell.dir().join(LEDGER), rows).unwrap();
        }
        let before = tree(cell.dir());
        let mut out = Vec::new();
        let exit = checked(
            &cell.exercise,
            &seen("b1", true),
            (listening, connect),
            &mut || Some(3_000_000),
            &mut out,
            None,
        );
        assert_eq!((exit, out.len()), (1, 0), "{ledger:?}");
        assert_eq!(cell.dir().join(LEDGER).exists(), ledger.is_some());
        assert_eq!(tree(cell.dir()), before, "{ledger:?}");
    }
}

#[test]
fn check_over_a_refused_open_beside_a_pending_clean_end_record_exits_1_and_creates_no_ledger() {
    let cell = Cell::new(Opened::Refused);
    let pending = pending_end_record(&cell.exercise.base, 1);
    state::publish(&cell.held(), &record_name("end", 1), pending.as_bytes()).unwrap();
    let listening = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
    let connect = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("check connected behind a pending clean end record")
    };
    let before = tree(cell.dir());
    let mut out = Vec::new();
    let exit = checked(
        &cell.exercise,
        &seen("b1", true),
        (listening, connect),
        &mut || Some(3_000_000),
        &mut out,
        None,
    );
    assert_eq!((exit, out.len()), (1, 0));
    assert!(!cell.dir().join(LEDGER).exists());
    assert_eq!(tree(cell.dir()), before);
}

#[test]
fn fill_and_check_refuse_a_workload_of_another_split_than_the_owner_loaded() {
    let first = include_str!("fixtures/workload.json");
    let second = first
        .replace("[4096, 200000]", "[4032, 200000]")
        .replace("[64, 256]", "[128, 256]");
    let digest = |text: &str| super::tools::sha256_of(text.as_bytes());
    let cell = Cell::new(Opened::Warm);
    readied(&cell.exercise.base, 1, &digest(first)).unwrap();
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0, "the workload the owner loaded");
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");

    let other = Cell::beside(Opened::Warm);
    let (loaded, _) = other.exercise.loaded().unwrap();
    readied(&other.exercise.base, 1, &digest(first)).unwrap();
    std::fs::write(&other.exercise.workload, &second).unwrap();
    let (split, _) = other.exercise.loaded().unwrap();
    let totals = |pattern: &Pattern| -> Vec<usize> {
        let total = |class: &super::ops::Class| class.metadata + class.body;
        pattern.classes().iter().map(total).collect()
    };
    assert_eq!(totals(&loaded), totals(&split), "equal totals");
    assert_ne!(loaded.classes(), split.classes(), "another split");
    let mut mem = Mem::new();
    assert_eq!((other.fill(&mut mem), mem.asked), (2, 0));
    for written in [LEDGER, "cell-pattern"] {
        assert!(!other.dir().join(written).exists(), "{written}");
    }
    other.pattern_published();
    let (exit, out) = other.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0));
    assert!(!other.dir().join(LEDGER).exists());
    std::fs::remove_file(other.dir().join("cell-pattern")).unwrap();
    std::fs::write(other.dir().join("cell-ready.1"), b"1\n").unwrap();
    assert_eq!(
        (other.fill(&mut mem), mem.asked),
        (2, 0),
        "a ready record of another form"
    );

    let mut foreign = cell.exercise.base.clone();
    foreign.cycle += 1;
    for (record, what) in [
        (ready_record(&foreign, 1, &digest(first)), "another cycle"),
        (
            ready_record(&cell.exercise.base, 1, &digest(first).to_uppercase()),
            "an uppercase digest",
        ),
        (
            pending_ready_record(&cell.exercise.base, 1, &digest(first)),
            "a pending record",
        ),
    ] {
        let third = Cell::beside(Opened::Warm);
        std::fs::write(third.dir().join("cell-ready.1"), record).unwrap();
        let mut mem = Mem::new();
        assert_eq!((third.fill(&mut mem), mem.asked), (2, 0), "{what}");
        third.pattern_published();
        let (exit, out) = third.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0), "{what}");
    }
}

#[test]
fn the_open_record_s_publication_writes_the_ready_record_that_fill_reads() {
    let cell = Cell::new(Opened::Warm);
    let (base, dir) = (&cell.exercise.base, cell.dir());
    for kind in ["open", "ready"] {
        std::fs::remove_file(dir.join(record_name(kind, 1))).unwrap();
    }
    assert!(announced(base, 1, &opened(Opened::Warm), &loaded_digest()).is_ok());
    let written = std::fs::read_to_string(dir.join("cell-ready.1")).unwrap();
    assert_eq!(written, ready_record(base, 1, &loaded_digest()));
    assert_eq!(ready_digest(dir, 1, base), Ok(Some(loaded_digest())));
    assert_eq!(cell.fill(&mut Mem::new()), 0);

    let unpublished = Cell::beside(Opened::Warm);
    let dir = unpublished.dir();
    for kind in ["open", "ready"] {
        std::fs::remove_file(dir.join(record_name(kind, 1))).unwrap();
    }
    std::fs::create_dir(dir.join("cell-open.1")).unwrap();
    let base = &unpublished.exercise.base;
    assert!(!announced(base, 1, &opened(Opened::Warm), &loaded_digest()).is_ok());
    assert!(!dir.join("cell-ready.1").exists());
    std::fs::remove_dir(dir.join("cell-open.1")).unwrap();
    std::fs::create_dir(dir.join("cell-ready.1")).unwrap();
    assert!(
        !announced(base, 1, &opened(Opened::Warm), &loaded_digest()).is_ok(),
        "a ready record that does not publish"
    );
    assert!(dir.join("cell-open.1").is_file());
}

#[test]
fn a_ready_record_whose_directory_sync_fails_is_removed_and_start_reads_no_ready_owner() {
    use super::binding::{RecordStep, Scripted};
    let synced = (RecordStep::DirectorySync, Scripted::Pass);
    let unsynced = (RecordStep::DirectorySync, Scripted::Errno(libc::EIO));
    let kept = (RecordStep::Unlink, Scripted::Errno(libc::EACCES));
    for (outcomes, stays) in [
        (vec![synced, unsynced], false),
        (vec![synced, unsynced, kept], true),
    ] {
        let cell = Cell::new(Opened::Warm).unannounced();
        let (base, dir) = (&cell.exercise.base, cell.dir());
        let announce = || announced(base, 1, &opened(Opened::Warm), &loaded_digest()).is_ok();
        let (announced, reached) =
            super::owner_tests::scripted(outcomes, Box::new(|_| {}), announce);
        assert!(!announced, "{reached:?}");
        let failed = |(_, outcome): &&(RecordStep, Option<Scripted>)| {
            matches!(outcome, Some(Scripted::Errno(_)))
        };
        let failures = reached.iter().filter(failed).count();
        assert_eq!(failures, 1 + usize::from(stays), "{reached:?}");
        let (opening, _) = super::exercise::opening(dir, 1, base).unwrap().unwrap();
        assert_eq!(opening.open, Opened::Warm, "the open record stands");
        assert_eq!(ready_digest(dir, 1, base), Ok(None), "{reached:?}");
        let held = std::fs::read_to_string(dir.join("cell-ready.1")).ok();
        let pending = pending_ready_record(base, 1, &loaded_digest());
        assert_eq!(held, None, "{reached:?}");
        let aside = format!("cell-ready.1.{}.aside", std::process::id());
        let taken = std::fs::read_to_string(dir.join(aside)).ok();
        assert_eq!(taken, stays.then_some(pending), "an unlink that fails");
        assert_eq!(
            super::units::none_above(dir, 1),
            Ok(()),
            "the next history scan reads the record taken aside as no record: {reached:?}"
        );
        let listed = super::exercise::ordinals(dir, "ready").map_err(|error| error.kind());
        assert_eq!(listed, Ok(Vec::new()), "{reached:?}");
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let waited = super::units::awaited(
            (dir, base, 1),
            &loaded_digest(),
            &mut units,
            (&mut counting(), 9),
        );
        let why = waited.expect_err("start reads the unit's end");
        assert!(
            why.contains("left no ready record behind its open"),
            "{why}"
        );
    }
}

#[test]
fn a_final_ready_publish_that_another_file_replaced_confirms_nothing_and_leaves_that_file() {
    use super::binding::RecordStep;
    use std::os::unix::fs::MetadataExt;
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        eprintln!("skipped: the start form's writer carries no typed cause of a replaced install");
        return;
    }
    let rows = [
        (
            "the install renames another file",
            RecordStep::Rename,
            2,
            "Other",
            "cell-ready.1",
        ),
        (
            "the staging name links another file",
            super::owner_tests::link_step(),
            1,
            "AlreadyExists",
            "cell-ready.1.tmp",
        ),
    ];
    for (row, step, renamed, kind, other) in rows {
        let cell = Cell::new(Opened::Warm).unannounced();
        let (base, dir) = (&cell.exercise.base, cell.dir());
        let (staged, name) = (dir.join("cell-ready.1.tmp"), dir.join("cell-ready.1"));
        let confirmed = ready_record(base, 1, &loaded_digest());
        let planted = std::rc::Rc::new(std::cell::Cell::new(None));
        let (seen, line, at_name, mut reached_staged) = (
            std::rc::Rc::clone(&planted),
            confirmed.clone(),
            name.clone(),
            0,
        );
        let observe = Box::new(move |at| {
            if at != step || (step == RecordStep::Rename && !staged.exists()) {
                return;
            }
            reached_staged += 1;
            if reached_staged != 2 {
                return;
            }
            let other = match step {
                RecordStep::Rename => {
                    std::fs::remove_file(&staged).unwrap();
                    &staged
                }
                _ => {
                    std::fs::write(&staged, b"another writer's file").unwrap();
                    std::fs::remove_file(&at_name).unwrap();
                    &at_name
                }
            };
            super::owner_tests::put(other, line.as_bytes()).unwrap();
            seen.set(Some(std::fs::metadata(other).unwrap().ino()));
        });
        let announce = || announced(base, 1, &opened(Opened::Warm), &loaded_digest());
        let (announced, reached) = super::owner_tests::scripted(Vec::new(), observe, announce);
        let renames = reached.iter().filter(|(at, _)| *at == RecordStep::Rename);
        assert_eq!(renames.count(), renamed, "{row}: {reached:?}");
        let planted = planted.get().expect("premise: the other file was planted");
        let notes = match announced {
            Ok(_) => panic!("{row}: another file's confirmed line confirmed the ready record"),
            Err(refused) => refused.0,
        };
        let stands = (
            std::fs::read_to_string(&name).ok(),
            std::fs::metadata(&name).ok().map(|meta| meta.ino()),
        );
        assert_eq!(
            stands,
            (Some(confirmed), Some(planted)),
            "{row}: the other file stays at the ready name: {notes:?}"
        );
        let note = format!(
            "cell-ready.1's confirmation: {kind}; {other} holds another file than the one written, which stays"
        );
        assert_eq!(notes, [note], "{row}");
    }
}

/// After `Create`, `FileSync` or `Rename` fails during the final ready publication, `announced` returns `Err`
/// for a matching line on another inode at `cell-ready.1` and preserves that file.
#[test]
fn a_final_ready_publish_that_fails_takes_another_file_s_confirmed_line_as_no_confirmation_and_leaves_it()
 {
    use super::binding::{RecordStep, Scripted};
    use std::os::unix::fs::MetadataExt;
    let rows = [
        ("the rename fails", RecordStep::Rename, libc::EIO),
        (
            "the staging file's sync fails",
            RecordStep::FileSync,
            libc::EIO,
        ),
        (
            "the staging file's create finds a full store",
            RecordStep::Create,
            libc::ENOSPC,
        ),
    ];
    let (mut seen, mut expected) = (Vec::new(), Vec::new());
    for (row, step, errno) in rows {
        let cell = Cell::new(Opened::Warm).unannounced();
        let (base, dir) = (&cell.exercise.base, cell.dir());
        let (name, beside) = (dir.join("cell-ready.1"), dir.join("another-writer"));
        let confirmed = ready_record(base, 1, &loaded_digest());
        let inodes = std::rc::Rc::new(std::cell::Cell::new(None));
        let (planted, line, at_name, mut reached_step) = (
            std::rc::Rc::clone(&inodes),
            confirmed.clone(),
            name.clone(),
            0,
        );
        let observe = Box::new(move |at: RecordStep| {
            reached_step += usize::from(at == step);
            if reached_step == 2 && at == step {
                let own = std::fs::metadata(&at_name).unwrap().ino();
                super::owner_tests::put(&beside, line.as_bytes()).unwrap();
                std::fs::rename(&beside, &at_name).unwrap();
                planted.set(Some((own, std::fs::metadata(&at_name).unwrap().ino())));
            }
        });
        let pass = (step, Scripted::Pass);
        let failed = (step, Scripted::Errno(errno));
        let announce = || announced(base, 1, &opened(Opened::Warm), &loaded_digest());
        let (announced, reached) =
            super::owner_tests::scripted(vec![pass, failed], observe, announce);
        let (own, planted) = inodes.get().expect("premise: the other file was planted");
        assert_ne!(own, planted, "premise: {row}: the planted file is another");
        assert_eq!(
            reached.last(),
            Some(&(step, Some(failed.1))),
            "{row}: the failed step is the last record step: {reached:?}"
        );
        let (made, notes) = match announced {
            Ok(notes) => (true, notes.0),
            Err(refused) => (false, refused.0),
        };
        let stands = (
            std::fs::read_to_string(&name).ok(),
            std::fs::metadata(&name).ok().map(|meta| meta.ino()),
        );
        seen.push((row, made, stands == (Some(confirmed), Some(planted)), notes));
        let kind = std::io::Error::from_raw_os_error(errno).kind();
        let notes = vec![
            format!("cell-ready.1's confirmation: {kind:?}; cell-ready.1 held Other"),
            "cell-ready.1 holds an entry of no confirmed publication, which stays".to_owned(),
        ];
        expected.push((row, false, true, notes));
    }
    assert_eq!(
        seen, expected,
        "(the failed step, the announcement made, the planted inode and its line at the ready name, the notes)"
    );
}

#[test]
fn a_ready_record_that_another_file_replaced_is_removed_and_start_reads_no_ready_owner() {
    use super::binding::RecordStep;
    let cell = Cell::new(Opened::Warm).unannounced();
    let (base, dir) = (&cell.exercise.base, cell.dir());
    let (staged, confirmed) = (
        dir.join("cell-ready.1.tmp"),
        ready_record(base, 1, &loaded_digest()),
    );
    let observe = Box::new(move |at| {
        if at == RecordStep::Rename && staged.exists() {
            std::fs::remove_file(&staged).unwrap();
            super::owner_tests::put(&staged, confirmed.as_bytes()).unwrap();
        }
    });
    let announce = || announced(base, 1, &opened(Opened::Warm), &loaded_digest()).is_ok();
    let (announced, reached) = super::owner_tests::scripted(Vec::new(), observe, announce);
    assert!(!announced, "{reached:?}");
    let renames = reached.iter().filter(|(at, _)| *at == RecordStep::Rename);
    assert_eq!(
        renames.count(),
        1,
        "the pending ready record, beside the linked open record: {reached:?}"
    );
    let (opening, _) = super::exercise::opening(dir, 1, base).unwrap().unwrap();
    assert_eq!(opening.open, Opened::Warm, "the open record stands");
    assert!(!dir.join("cell-ready.1").exists(), "the name is gone");
    assert_eq!(ready_digest(dir, 1, base), Ok(None), "no ready record");
    let mut units = Fake {
        live: Vec::new(),
        stopped: Vec::new(),
        lingering: 0,
    };
    let waited = super::units::awaited(
        (dir, base, 1),
        &loaded_digest(),
        &mut units,
        (&mut counting(), 9),
    );
    let why = waited.expect_err("start reads the unit's end");
    assert!(
        why.contains("left no ready record behind its open"),
        "{why}"
    );
}

/// While the unit is live, `start` waits until its deadline at the pending record's directory sync and at the
/// confirmation's rename.
#[test]
fn start_waits_across_a_pending_ready_record_until_its_deadline() {
    use super::binding::RecordStep;
    fn live(base: &super::inputs::Base) -> Fake {
        Fake {
            live: vec![super::units::unit_name(base, 1)],
            stopped: Vec::new(),
            lingering: 0,
        }
    }
    let cell = Cell::beside(Opened::Warm).unannounced();
    let (base, dir) = (&cell.exercise.base, cell.dir());
    let waits = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (paused, at) = (std::rc::Rc::clone(&waits), (dir.to_owned(), base.clone()));
    let (mut syncs, mut renames) = (0, 0);
    let observe = Box::new(move |step: RecordStep| {
        let pause = match step {
            RecordStep::DirectorySync => {
                syncs += 1;
                syncs == 2
            }
            RecordStep::Rename => {
                renames += 1;
                renames == 2
            }
            _ => false,
        };
        if !pause {
            return;
        }
        let (dir, base) = (at.0.as_path(), &at.1);
        let held = std::fs::read_to_string(dir.join("cell-ready.1")).unwrap();
        let mut reads = 0;
        let mut clock = || {
            reads += 1;
            Some(reads)
        };
        let waited = super::units::awaited(
            (dir, base, 1),
            &loaded_digest(),
            &mut live(base),
            (&mut clock, 9),
        );
        paused.borrow_mut().push((step, held, waited, reads));
    });
    let announce = || announced(base, 1, &opened(Opened::Warm), &loaded_digest()).is_ok();
    let (announced, reached) = super::owner_tests::scripted(Vec::new(), observe, announce);
    assert!(announced, "{reached:?}");
    let pending = pending_ready_record(base, 1, &loaded_digest());
    let late = Err("the open record did not stand inside the limit".to_owned());
    let unsynced = (RecordStep::DirectorySync, pending.clone(), late.clone(), 9);
    assert_eq!(
        *waits.borrow(),
        [
            unsynced,
            (RecordStep::Rename, pending.clone(), late.clone(), 9)
        ]
    );
    let waited = super::units::awaited(
        (dir, base, 1),
        &loaded_digest(),
        &mut live(base),
        (&mut counting(), 9),
    );
    let (opening, _) = waited.unwrap().expect("start accepts the confirmed record");
    assert_eq!(opening.open, Opened::Warm);

    struct Confirming {
        dir: std::path::PathBuf,
        line: String,
        unit: String,
        censuses: u32,
    }
    impl Units for Confirming {
        fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
            self.censuses += 1;
            if self.censuses == 2 {
                state::publish(&self.dir, "cell-ready.1", self.line.as_bytes()).unwrap();
            }
            Ok(vec![Live {
                unit: self.unit.clone(),
                state: Some("active".to_owned()),
                named: true,
            }])
        }

        fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
            panic!("the wait stopped {unit}")
        }

        fn launched_over(&mut self, unit: &str, _: (u64, u64), _: u64) -> Result<(), String> {
            panic!("the wait read the launch of {unit}")
        }
    }
    for (limit, accepts) in [(9, true), (5, false)] {
        state::publish(&cell.held(), "cell-ready.1", pending.as_bytes()).unwrap();
        let mut units = Confirming {
            dir: cell.held(),
            line: ready_record(base, 1, &loaded_digest()),
            unit: super::units::unit_name(base, 1),
            censuses: 0,
        };
        let waited = super::units::awaited(
            (dir, base, 1),
            &loaded_digest(),
            &mut units,
            (&mut counting(), limit),
        );
        assert_eq!(
            units.censuses, 2,
            "the confirmation lands in the wait's second poll"
        );
        match accepts {
            true => assert_eq!(waited.unwrap().unwrap().0.open, Opened::Warm),
            false => assert_eq!(waited, late, "a confirmation found at the deadline"),
        }
    }
}

/// `announced` returns `true` after a failed final ready publication only if `cell-ready.1` holds the final line.
/// It returns `false` if `cell-ready.1` holds the pending line or other text, if the entry is absent, or if the
/// read fails. Each trace contains zero `RecordStep::Unlink` steps.
#[test]
fn a_ready_record_whose_confirmation_fails_ends_the_owner_unless_the_confirmed_text_may_stand() {
    use super::binding::{RecordStep, Scripted};
    use super::owner_tests::put;
    use std::io::ErrorKind;
    type Plant = fn(&Path, &super::inputs::Base);
    type Refusal = Option<(ErrorKind, Option<i32>)>;
    let pass = |step| (step, Scripted::Pass);
    let fail = |step| (step, Scripted::Errno(libc::EIO));
    let (rename, sync) = (RecordStep::Rename, RecordStep::DirectorySync);
    fn ended_at_the_error(what: &str, reached: &[(RecordStep, Option<Scripted>)]) {
        let failed = |(_, outcome): &&(RecordStep, Option<Scripted>)| {
            matches!(outcome, Some(Scripted::Errno(_)))
        };
        assert_eq!(
            reached.iter().filter(failed).count(),
            1,
            "{what}: {reached:?}"
        );
        assert!(
            reached.last().is_some_and(|last| failed(&last)),
            "{what}: a record step follows the injected error: {reached:?}"
        );
        let unlinks = reached.iter().filter(|(at, _)| *at == RecordStep::Unlink);
        assert_eq!(
            unlinks.count(),
            0,
            "{what}: a record's unlink step is reached: {reached:?}"
        );
    }
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    for (outcomes, installed, serves) in [
        (vec![pass(rename), fail(rename)], false, false),
        (vec![pass(sync), pass(sync), fail(sync)], true, head_form),
    ] {
        let cell = Cell::under(private_scratch(), Opened::Warm).unannounced();
        let (base, dir) = (&cell.exercise.base, cell.dir());
        let announce = || announced(base, 1, &opened(Opened::Warm), &loaded_digest()).is_ok();
        let (announced, reached) =
            super::owner_tests::scripted(outcomes, Box::new(|_| {}), announce);
        assert_eq!(announced, serves, "{reached:?}");
        ended_at_the_error("the first table", &reached);
        let (text, digest) = match installed {
            true => (
                ready_record(base, 1, &loaded_digest()),
                Some(loaded_digest()),
            ),
            false => (pending_ready_record(base, 1, &loaded_digest()), None),
        };
        let held = state::read(dir, "cell-ready.1");
        let held = held.unwrap_or_else(|error| panic!("{reached:?}: {error}"));
        assert_eq!(held, Some(text), "{reached:?}");
        assert_eq!(ready_digest(dir, 1, base), Ok(digest));
    }

    let os = |errno: i32| {
        let kind = std::io::Error::from_raw_os_error(errno).kind();
        Some((kind, Some(errno)))
    };
    let data: Refusal = Some((ErrorKind::InvalidData, None));
    let plants: [(&str, Plant, Refusal); 6] = [
        ("no record", |_, _| {}, None),
        (
            "a directory",
            |path, _| std::fs::create_dir(path).unwrap(),
            data,
        ),
        (
            "bytes of no text",
            |path, _| put(path, b"\xff\n").unwrap(),
            data,
        ),
        (
            "a link to a file that holds the final line",
            |path, base| {
                let line = ready_record(base, 1, &loaded_digest());
                put(&path.with_file_name("witness"), line.as_bytes()).unwrap();
                std::os::unix::fs::symlink("witness", path).unwrap();
                let followed = std::fs::read_to_string(path).unwrap();
                assert_eq!(followed, line, "a read that follows the link");
            },
            os(libc::ELOOP),
        ),
        (
            "text one byte past the limit",
            |path, _| put(path, &vec![b'a'; state::TEXT_LIMIT + 1]).unwrap(),
            data,
        ),
        (
            "a socket",
            |path, _| drop(std::os::unix::net::UnixListener::bind(path).unwrap()),
            os(libc::ENXIO),
        ),
    ];
    fn settled(dir: &Path) -> Tree {
        let staged = |path: &std::path::PathBuf| path.extension() == Some("tmp".as_ref());
        tree(dir)
            .into_iter()
            .filter(|(path, ..)| !staged(path))
            .collect()
    }
    fn brief(tree: &Option<Tree>) -> Vec<(&Path, u32, Option<&Path>, usize, String)> {
        let entries = tree.iter().flatten();
        let brief = entries.map(|(path, mode, link, bytes)| {
            let digest = super::tools::sha256_of(bytes);
            (path.as_path(), *mode, link.as_deref(), bytes.len(), digest)
        });
        brief.collect()
    }
    for (what, plant, unread) in plants {
        let cell = Cell::under(private_scratch(), Opened::Warm).unannounced();
        let (base, dir) = (&cell.exercise.base, cell.dir());
        let left = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (taken, at, mut renames) =
            (std::rc::Rc::clone(&left), (dir.to_owned(), base.clone()), 0);
        let observe = Box::new(move |step: RecordStep| {
            renames += usize::from(step == RecordStep::Rename);
            if renames == 2 && step == RecordStep::Rename {
                let ready = at.0.join("cell-ready.1");
                std::fs::remove_file(&ready).unwrap();
                plant(&ready, &at.1);
                *taken.borrow_mut() = Some(settled(&at.0));
            }
        });
        let outcomes = vec![pass(rename), fail(rename)];
        let announce = || announced(base, 1, &opened(Opened::Warm), &loaded_digest()).is_ok();
        let (announced, reached) = super::owner_tests::scripted(outcomes, observe, announce);
        assert!(!announced, "{what}: {reached:?}");
        ended_at_the_error(what, &reached);
        let (before, after) = (left.borrow(), Some(settled(dir)));
        assert!(
            *before == after,
            "{what}: a settled entry changed behind the plant: {:?} became {:?}",
            brief(&before),
            brief(&after)
        );
        let refused = state::read(dir, "cell-ready.1").err();
        let refused = refused.map(|error| (error.kind(), error.raw_os_error()));
        assert_eq!(refused, unread, "{what}: the read of the entry");
        let read = super::units::ready_state(dir, 1, base);
        assert_eq!(read.is_err(), unread.is_some(), "{what}: {read:?}");
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let waited = super::units::awaited(
            (dir, base, 1),
            &loaded_digest(),
            &mut units,
            (&mut counting(), 9),
        );
        assert!(waited.is_err(), "{what}: start's reader: {waited:?}");
    }
}

/// The final line remains in place after confirmation fails, and the owner's read of `cell-ready.1` fails with
/// `EIO`. The read failure ends the owner, but `start` accepts the final line.
#[test]
fn a_failed_read_of_the_final_ready_line_ends_the_owner_while_start_accepts_the_line() {
    use super::binding::{Binder, Host, INSTANCE, RecordStep, Scripted};
    use super::commands::{UNREAD, submitted};
    let sync = RecordStep::DirectorySync;
    let unsynced = (sync, Scripted::Errno(libc::ENOSPC));
    let outcomes = vec![(sync, Scripted::Pass), (sync, Scripted::Pass), unsynced];
    let cell = Cell::new(Opened::Warm).unannounced();
    let (base, dir) = (&cell.exercise.base, cell.dir());
    UNREAD.set(Some(libc::EIO));
    let announce = || announced(base, 1, &opened(Opened::Warm), &loaded_digest()).is_ok();
    let (announced, reached) = super::owner_tests::scripted(outcomes, Box::new(|_| {}), announce);
    assert_eq!(UNREAD.take(), None, "the read was made: {reached:?}");
    assert!(!announced, "{reached:?}");
    assert_eq!(
        reached.last(),
        Some(&(sync, Some(unsynced.1))),
        "{reached:?}"
    );
    let unlinks = reached.iter().filter(|(at, _)| *at == RecordStep::Unlink);
    assert_eq!(unlinks.count(), 0, "{reached:?}");
    let held = state::read(dir, "cell-ready.1").unwrap();
    assert_eq!(held, Some(ready_record(base, 1, &loaded_digest())));
    let mut units = Fake {
        live: Vec::new(),
        stopped: Vec::new(),
        lingering: 0,
    };
    let waited = super::units::awaited(
        (dir, base, 1),
        &loaded_digest(),
        &mut units,
        (&mut counting(), 9),
    );
    let accepted = waited.unwrap().map(|(opening, _)| opening.open);
    assert_eq!(accepted, Some(Opened::Warm), "start accepts the final line");

    assert_eq!(end_published(base, 1, Ended::Failed), 1);
    let ended = state::read(dir, &record_name("end", 1)).unwrap();
    assert_eq!(ended, Some(end_record(base, 1, Ended::Failed)));
    let held = state::read(dir, "cell-ready.1").unwrap();
    let line = ready_record(base, 1, &loaded_digest());
    assert_eq!(held, Some(line), "the final line behind the failed end");
    let binder = Binder::new(
        Host::rooted(&dir.join("host"), INSTANCE, BOOT),
        dir.to_owned(),
    );
    let vars = vars(dir);
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let mut units = Recording::new(&|| Ok(()));
    let (now, mut out) = (std::cell::Cell::new(0), Vec::new());
    let unopened = submitted(
        &var,
        &binder,
        (base, 1, EXECUTABLE, &loaded_digest()),
        &mut units,
        &|| stepped(&now),
        |open| opened_by(open, &mut out),
        |_| panic!("start unwinds behind a ready record it accepted"),
    );
    assert_eq!(unopened, Ok(()), "start's submission");
    let open = open_record(base, 1, &opened(Opened::Warm));
    let printed = String::from_utf8(out).unwrap();
    assert_eq!(printed, format!("\nOPEN {}\n", open.trim_end()));
    assert_eq!(exit_told(unopened), 0, "start's exit");
    assert_eq!(units.ran.len(), 1, "one unit launched");
}

/// A symbolic link at `cell-ready.1` fails the read after the final publication's error, and `announced` returns
/// `false`. When `announced` returns `false`, `tended` stops the driver.
#[test]
fn an_announcement_refused_over_an_unread_ready_record_stops_the_driver() {
    use super::binding::{RecordStep, Scripted};
    use super::commands::tended;
    let cell = Cell::new(Opened::Warm).unannounced();
    let (base, dir) = (&cell.exercise.base, cell.dir());
    let owner = Scratch::new();
    let shape = super::owner_tests::shape();
    let arena = shape.arena(crate::storage::test_platform::TestPlatform::heap(4096));
    let mut rig = super::sim::Sim::new(&arena, shape.bytes);
    super::owner::zero(&mut rig, owner.path(), &shape, &mut || Ok(())).unwrap();
    let storages = super::owner::Storages::default();
    let (record, tenure) = super::owner_tests::opened(&mut rig, owner.path(), &storages);
    let (ready, rename, mut renames) = (dir.join("cell-ready.1"), RecordStep::Rename, 0);
    let observe = Box::new(move |step: RecordStep| {
        renames += usize::from(step == rename);
        if renames == 2 && step == rename {
            std::fs::remove_file(&ready).unwrap();
            std::os::unix::fs::symlink("cell-open.1", &ready).unwrap();
        }
    });
    let pass = (rename, Scripted::Pass);
    let outcomes = vec![pass, (rename, Scripted::Errno(libc::EIO))];
    let announce = || announced(base, 1, &record, &loaded_digest());
    let (noted, reached) = super::owner_tests::scripted(outcomes, observe, announce);
    // The refusal carries its diagnostic as data: the confirmation's failure and the unread name.
    let refusal = noted.as_ref().expect_err("the announcement is refused");
    let [told] = refusal.0.as_slice() else {
        panic!("one diagnostic: {refusal:?}: {reached:?}")
    };
    assert!(
        told.starts_with("cell-ready.1's confirmation: ") && told.contains("held Unread("),
        "{told}"
    );
    let failed = (rename, Some(Scripted::Errno(libc::EIO)));
    assert_eq!(reached.last(), Some(&failed), "{reached:?}");
    let renames = reached.iter().filter(|(at, _)| *at == rename);
    assert_eq!(renames.count(), 2, "{reached:?}");
    let unread = state::read(dir, "cell-ready.1").err();
    let unread = unread.and_then(|error| error.raw_os_error());
    assert_eq!(unread, Some(libc::ELOOP), "the read of the planted link");
    let (attached, stops) = (rig.attached(), rig.stops);
    let served = tended(&mut rig, Some(tenure), noted.is_ok(), |_, _| {
        panic!("a refused announcement is served")
    });
    let stopped = (attached, served, rig.attached(), rig.stops - stops);
    assert_eq!(stopped, (true, false, false, 1));
    let source = include_str!("commands.rs");
    let tenure = &source[source.find("\nfn tenure(").unwrap()..];
    let tenure = &tenure[..tenure.find("\n}\n").unwrap()];
    let order = [
        "let noted = announced_row(base, ordinal, row, workload_sha256);",
        "let parting = hand.looked();",
        "let served = tended(&mut rig, tenure, noted.is_ok(), ",
        "|| hand.asked(&parting),",
        "let until = hand.until(&parting);",
        "let parted = hand.parted(boot, &binding, stopped, (lock, until));",
        "parted && served",
    ];
    let places = order.map(|step| tenure.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
    assert!(tenure.ends_with(order[6]), "{tenure}");
    for own in [
        "parting_end(",
        "Serving::requested()",
        "parting.set(",
        "parting.get(",
    ] {
        assert_eq!(
            tenure.matches(own).count(),
            0,
            "{own}: the hand holds the reading"
        );
    }
}

#[test]
fn a_final_ready_publication_that_succeeds_is_served_with_no_read_back() {
    use super::commands::{UNREAD, tended};
    let cell = Cell::new(Opened::Warm).unannounced();
    let (base, dir) = (&cell.exercise.base, cell.dir());
    let owner = Scratch::new();
    let shape = super::owner_tests::shape();
    let arena = shape.arena(crate::storage::test_platform::TestPlatform::heap(4096));
    let mut rig = super::sim::Sim::new(&arena, shape.bytes);
    super::owner::zero(&mut rig, owner.path(), &shape, &mut || Ok(())).unwrap();
    let storages = super::owner::Storages::default();
    let (record, tenure) = super::owner_tests::opened(&mut rig, owner.path(), &storages);
    UNREAD.set(Some(libc::EIO));
    let noted = announced(base, 1, &record, &loaded_digest());
    assert_eq!(UNREAD.take(), Some(libc::EIO), "the read fault stays armed");
    assert_eq!(noted, Ok(super::commands::Deferred::default()));
    let held = state::read(dir, "cell-ready.1").unwrap();
    assert_eq!(held, Some(ready_record(base, 1, &loaded_digest())));
    let (mut serves, stops) = (0, rig.stops);
    let served = tended(&mut rig, Some(tenure), noted.is_ok(), |_, _| {
        serves += 1;
        true
    });
    let stopped = rig.stops - stops;
    assert_eq!((served, serves, stopped), (true, 1, 0));
}

#[test]
fn a_ready_record_whose_confirmation_fails_over_another_entry_leaves_that_entry_and_start_reads_what_remains()
 {
    use super::binding::{RecordStep, Scripted};
    use std::os::unix::fs::MetadataExt;
    enum Plant {
        Other,
        AnotherWorkload,
        Final,
        Pending,
    }
    let rename = RecordStep::Rename;
    let other_workload = "0".repeat(64);
    assert_ne!(other_workload, loaded_digest());
    let (unended, unready, another) = (
        Some("left no ready record behind its open"),
        Some("is no ready record"),
        Some("the owner of start 1 loaded another workload"),
    );
    for (what, plant, refusal) in [
        ("other text", Plant::Other, unready),
        (
            "a ready record of another workload",
            Plant::AnotherWorkload,
            another,
        ),
        ("another file's final text", Plant::Final, None),
        ("the owner's own pending record", Plant::Pending, unended),
    ] {
        let cell = Cell::new(Opened::Warm).unannounced();
        let (base, dir) = (&cell.exercise.base, cell.dir());
        let planted = match plant {
            Plant::Other => "1\n".to_owned(),
            Plant::AnotherWorkload => ready_record(base, 1, &other_workload),
            Plant::Final => ready_record(base, 1, &loaded_digest()),
            Plant::Pending => pending_ready_record(base, 1, &loaded_digest()),
        };
        let settled = |dir: &Path| -> Tree {
            let skipped = |path: &std::path::PathBuf| {
                path.extension() == Some("tmp".as_ref()) || path.ends_with("cell-ready.1")
            };
            tree(dir)
                .into_iter()
                .filter(|(path, ..)| !skipped(path))
                .collect()
        };
        let left = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (taken, at, text, mut renames) = (
            std::rc::Rc::clone(&left),
            dir.to_owned(),
            planted.clone(),
            0,
        );
        let observe = Box::new(move |step: RecordStep| {
            renames += usize::from(step == rename);
            if renames == 2 && step == rename {
                let ready = at.join("cell-ready.1");
                std::fs::remove_file(&ready).unwrap();
                super::owner_tests::put(&ready, text.as_bytes()).unwrap();
                let inode = std::fs::metadata(&ready).unwrap().ino();
                *taken.borrow_mut() = Some((settled(&at), inode));
            }
        });
        let outcomes = vec![
            (rename, Scripted::Pass),
            (rename, Scripted::Errno(libc::EIO)),
        ];
        let announce = || announced(base, 1, &opened(Opened::Warm), &loaded_digest()).is_ok();
        let (announced, reached) = super::owner_tests::scripted(outcomes, observe, announce);
        assert!(!announced, "{what}: {reached:?}");
        let failed = reached
            .iter()
            .filter(|(_, outcome)| matches!(outcome, Some(Scripted::Errno(_))));
        assert_eq!(failed.count(), 1, "{what}: {reached:?}");
        let unlinks = reached
            .iter()
            .filter(|(step, _)| *step == RecordStep::Unlink);
        assert_eq!(unlinks.count(), 0, "{what}: no removal: {reached:?}");
        let held = state::read(dir, "cell-ready.1").unwrap();
        assert_eq!(held, Some(planted), "{what}: the name behind announced");
        let (before, inode) = left.borrow_mut().take().expect("the plant ran");
        assert_eq!(settled(dir), before, "{what}: the other entries");
        let kept = std::fs::metadata(dir.join("cell-ready.1")).unwrap().ino();
        assert_eq!(kept, inode, "{what}: the planted entry's inode");
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let waited = super::units::awaited(
            (dir, base, 1),
            &loaded_digest(),
            &mut units,
            (&mut counting(), 9),
        );
        match refusal {
            None => {
                let warm = matches!(&waited, Ok(Some((open, _))) if open.open == Opened::Warm);
                assert!(warm, "{what}: start's wait reads the warm open: {waited:?}");
            }
            Some(refusal) => {
                let why = waited.expect_err("start reads no ready owner");
                assert!(why.contains(refusal), "{what}: {why}");
            }
        }
    }
}

fn rewritten(path: &Path) {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .unwrap();
    file.write_all(b"1\n").unwrap();
}

#[test]
fn a_ready_owner_whose_open_record_does_not_read_back_is_refused_ahead_of_its_pending_record() {
    use super::binding::RecordStep;
    let cell = Cell::new(Opened::Warm).unannounced();
    let (base, dir) = (&cell.exercise.base, cell.dir());
    let name = record_name("open", 1);
    let (open, mut syncs) = (dir.join(&name), 0);
    let observe = Box::new(move |step: RecordStep| {
        syncs += usize::from(step == RecordStep::DirectorySync);
        if syncs == 1 && step == RecordStep::DirectorySync {
            rewritten(&open);
        }
    });
    let announce = || announced(base, 1, &opened(Opened::Warm), &loaded_digest());
    let (announced, reached) = super::owner_tests::scripted(Vec::new(), observe, announce);
    let told = format!("the state directory: {name} is not the owner's record");
    let refused = Err(super::commands::Deferred(vec![told.clone()]));
    assert_eq!(announced, refused, "{reached:?}");
    let count = |step| reached.iter().filter(|(at, _)| *at == step).count();
    assert_eq!(
        (count(RecordStep::Rename), count(RecordStep::Unlink)),
        (0, 0),
        "no rename, since the open record is linked, and no removal: {reached:?}"
    );
    let ready = state::read(dir, "cell-ready.1").unwrap();
    assert_eq!(ready, None, "no ready name");
    let held = state::read(dir, &name).unwrap();
    assert_eq!(held.as_deref(), Some("1\n"), "the other text stays");
    let line = open_record(base, 1, &opened(Opened::Warm));
    let refused = held_beside(dir, (&name, &line)).map(drop);
    assert_eq!(refused, Err(told), "the refusal's words");
}

fn opened_to(dir: &Path) -> usize {
    let dir = std::fs::canonicalize(dir).unwrap();
    let fds = std::fs::read_dir("/proc/thread-self/fd").unwrap();
    let links = fds.filter_map(|fd| std::fs::read_link(fd.ok()?.path()).ok());
    links.filter(|link| *link == dir).count()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rebind {
    Pending,
    Removal,
    Publication,
    ReadBack,
    Cleanup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stood {
    Pending,
    Final,
    Nothing,
}

#[test]
fn a_ready_record_s_cleanup_behind_a_rebound_state_path_acts_in_the_held_directory_and_syncs_it() {
    use super::binding::{RecordStep, Scripted};
    let (rename, sync) = (RecordStep::Rename, RecordStep::DirectorySync);
    let (pass, fail) = (Scripted::Pass, Scripted::Errno(libc::EIO));
    let refused = vec![(rename, pass), (rename, fail)];
    let unsynced = vec![(sync, pass), (sync, fail)];
    for (what, rebind, outcomes, serves, at_sync) in [
        (
            "ahead of the pending publication",
            Rebind::Pending,
            Vec::new(),
            true,
            Stood::Pending,
        ),
        (
            "ahead of the pending record's removal",
            Rebind::Removal,
            unsynced,
            false,
            Stood::Pending,
        ),
        (
            "ahead of the final publication",
            Rebind::Publication,
            Vec::new(),
            true,
            Stood::Final,
        ),
        (
            "ahead of the read-back",
            Rebind::ReadBack,
            refused,
            false,
            Stood::Nothing,
        ),
    ] {
        let cell = Cell::new(Opened::Warm).unannounced();
        let (base, dir) = (&cell.exercise.base, cell.dir());
        let (held_at, second) = (
            dir.with_file_name("state.held"),
            dir.with_file_name("state.second"),
        );
        super::owner_tests::private(&second);
        let line = ready_record(base, 1, &loaded_digest());
        let pending = pending_ready_record(base, 1, &loaded_digest());
        // The read-back's row puts the owner's pending line at the path, so a read by the path would report
        // `Pending` where the held directory's entry reads `Other`.
        let sentinel = match rebind {
            Rebind::ReadBack => pending.clone(),
            _ => ready_record(base, 1, &"1".repeat(64)),
        };
        state::publish(&cell.held_at(&second), "cell-ready.1", sentinel.as_bytes()).unwrap();
        let another = ready_record(base, 1, &"0".repeat(64));
        let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (synced, at, to, from, planted) = (
            std::rc::Rc::clone(&seen),
            dir.to_owned(),
            held_at.clone(),
            second,
            another.clone(),
        );
        let (mut renames, mut stagings, mut syncs, mut rebound) = (0, 0, 0, false);
        let observe = Box::new(move |step: RecordStep| {
            renames += usize::from(step == rename);
            stagings += usize::from(step == RecordStep::Create);
            syncs += usize::from(step == sync);
            let ready = at.join("cell-ready.1");
            if rebind == Rebind::ReadBack && renames == 2 && step == rename {
                std::fs::remove_file(&ready).unwrap();
                super::owner_tests::put(&ready, planted.as_bytes()).unwrap();
            }
            let due = match rebind {
                Rebind::Pending => stagings == 1 && step == RecordStep::Create,
                Rebind::Removal => syncs == 2 && step == sync,
                Rebind::Publication => stagings == 2 && step == RecordStep::Create,
                Rebind::ReadBack => renames == 2 && step == rename,
                Rebind::Cleanup => step == RecordStep::Unlink,
            };
            if due && !rebound {
                rebound = true;
                std::fs::rename(&at, &to).unwrap();
                std::fs::rename(&from, &at).unwrap();
            }
            if rebound && step == sync && synced.borrow().is_none() {
                let stood = state::read(&to, "cell-ready.1").unwrap();
                *synced.borrow_mut() = Some((opened_to(&to), opened_to(&at), stood));
            }
        });
        let announce = || announced(base, 1, &opened(Opened::Warm), &loaded_digest());
        let (noted, reached) = super::owner_tests::scripted(outcomes, observe, announce);
        assert_eq!(noted.is_ok(), serves, "{what}: {reached:?}");
        let read =
            |dir: &Path| state::read_bounded(dir, "cell-ready.1", state::TEXT_LIMIT).unwrap();
        assert_eq!(
            read(dir),
            Some(sentinel.into_bytes()),
            "{what}: the sentinel, byte for byte"
        );
        let stands = match rebind {
            Rebind::ReadBack => Some(another.into_bytes()),
            _ => serves.then(|| line.clone().into_bytes()),
        };
        assert_eq!(
            read(&held_at),
            stands,
            "{what}: the held directory holds the owner's final line, no ready record, or the entry the read-back found"
        );
        if rebind == Rebind::ReadBack {
            let notes = format!("{noted:?}");
            assert!(
                notes.contains("cell-ready.1 held Other"),
                "{what}: the read-back reads the held directory: {notes}"
            );
        }
        let open = state::read(&held_at, &record_name("open", 1)).unwrap();
        assert_eq!(open, Some(open_record(base, 1, &opened(Opened::Warm))));
        let stood = match at_sync {
            Stood::Pending => Some(pending),
            Stood::Final => Some(line),
            Stood::Nothing => None,
        };
        let synced = seen.borrow().clone();
        let expected = match rebind {
            Rebind::ReadBack => None,
            _ => Some((2, 0, stood)),
        };
        assert_eq!(
            synced, expected,
            "{what}: the first sync behind the rebind opens the held directory, which holds the record of that step, and the read-back's refusal makes none: {reached:?}"
        );
    }
}

#[test]
fn a_clean_end_s_failed_line_behind_a_rebound_state_path_lands_in_the_held_directory_and_syncs_it()
{
    use super::binding::RecordStep;
    for (what, rebind, sentinel, stands, ends) in [
        (
            "ahead of the pending publication",
            Rebind::Pending,
            Ended::Failed,
            Ended::Clean,
            (0, 2),
        ),
        (
            "ahead of the final publication",
            Rebind::Publication,
            Ended::Failed,
            Ended::Clean,
            (0, 2),
        ),
        (
            "ahead of the read-back",
            Rebind::ReadBack,
            Ended::Clean,
            Ended::Failed,
            (1, 2),
        ),
        (
            "ahead of the cleanup",
            Rebind::Cleanup,
            Ended::Clean,
            Ended::Failed,
            (1, 2),
        ),
    ] {
        let scratch = Scratch::new();
        let root = scratch.path();
        let (dir, held_at, second) = (
            root.join("state"),
            root.join("state.held"),
            root.join("state.second"),
        );
        for made in [&dir, &second] {
            super::owner_tests::private(made);
        }
        let base = super::exercise_tests::base(&dir);
        tenured(&scratch.held_at(&dir), &base, 1);
        let name = record_name("end", 1);
        let sentinel = end_record(&base, 1, sentinel);
        state::publish(&scratch.held_at(&second), &name, sentinel.as_bytes()).unwrap();
        let (at, to) = (dir.clone(), held_at.clone());
        let first = std::cell::RefCell::new(None);
        let mut calls = 0;
        let mut rebinding = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
            calls += 1;
            let rebound = || {
                std::fs::rename(&at, &to).unwrap();
                std::fs::rename(&second, &at).unwrap();
            };
            match (calls, rebind) {
                (1, Rebind::Pending) | (2, Rebind::Publication) => rebound(),
                // The name is absent behind the refused clean line, so the cleanup links the failed line.
                (2, Rebind::ReadBack | Rebind::Cleanup) => {
                    std::fs::remove_file(dir.join(name)).unwrap();
                    match rebind == Rebind::ReadBack {
                        true => rebound(),
                        false => {
                            let (at, to, second) = (at.clone(), to.clone(), second.clone());
                            super::state::PLACING.set(Some(Box::new(move || {
                                std::fs::rename(&at, &to).unwrap();
                                std::fs::rename(&second, &at).unwrap();
                            })));
                        }
                    }
                    return Err(std::io::Error::other("the clean line"));
                }
                _ => {}
            }
            let published = put(dir, name, bytes, form);
            if calls == 1 {
                let stands = if rebind == Rebind::Pending { &to } else { &at };
                first.replace(state::read(stands, name).unwrap());
            }
            published
        };
        let seen = std::rc::Rc::new(std::cell::RefCell::new(None));
        let (synced, held, rebound, mut syncs) =
            (std::rc::Rc::clone(&seen), held_at.clone(), dir.clone(), 0);
        let observe = Box::new(move |step: RecordStep| {
            syncs += usize::from(step == RecordStep::DirectorySync);
            if syncs == 2 && step == RecordStep::DirectorySync {
                *synced.borrow_mut() = Some((opened_to(&held), opened_to(&rebound)));
            }
        });
        let end = || end_published_by(&base, 1, Ended::Clean, &mut rebinding);
        let (ended, reached) = super::owner_tests::scripted(Vec::new(), observe, end);
        assert_eq!((ended, calls), ends, "{what}: {reached:?}");
        let pending = pending_end_record(&base, 1);
        assert_eq!(
            first.take(),
            Some(pending),
            "{what}: the pending record stands in the first directory"
        );
        let read = |dir: &Path| state::read_bounded(dir, &name, state::TEXT_LIMIT).unwrap();
        assert_eq!(
            read(&dir),
            Some(sentinel.into_bytes()),
            "{what}: the sentinel, byte for byte"
        );
        let stands = end_record(&base, 1, stands);
        assert_eq!(
            read(&held_at),
            Some(stands.into_bytes()),
            "{what}: the held directory holds the owner's line"
        );
        let synced = *seen.borrow();
        assert_eq!(
            synced,
            Some((2, 0)),
            "{what}: the second sync opens the held directory: {reached:?}"
        );
    }
}

pub(crate) fn with_private_descriptor_table<T: Send + 'static>(
    other: &Path,
    act: impl FnOnce(libc::c_int) -> T + Send + 'static,
) -> Option<T> {
    use std::os::fd::AsRawFd;
    let witness = std::fs::File::open(other).unwrap();
    let number = witness.as_raw_fd();
    let unshared = move || {
        let mut quiet = super::binding::spawn_quiet();
        if cfg!(kestrike_tsan) {
            eprintln!("not run: ThreadSanitizer reads one descriptor table for the whole process");
            return None;
        }
        // SAFETY: A successful `unshare(CLONE_FILES)` gives the calling thread a private file descriptor table.
        if unsafe { super::binding::unshared(&mut quiet, libc::CLONE_FILES) } != 0 {
            eprintln!("not run: this host refuses `unshare(CLONE_FILES)`");
            return None;
        }
        // SAFETY: `witness` owns the descriptor in the spawning thread's table; the closure assumes ownership of the copy at `number` in its private table.
        assert_eq!(unsafe { libc::close(number) }, 0);
        let mut lower = Vec::new();
        loop {
            let free = std::fs::File::open("/dev/null").unwrap();
            if free.as_raw_fd() == number {
                break;
            }
            assert!(free.as_raw_fd() < number, "the lowest free descriptor");
            lower.push(free);
        }
        Some(act(number))
    };
    let result = std::thread::spawn(unshared).join().unwrap();
    drop(witness);
    result
}

#[test]
fn a_clean_end_on_a_thread_with_a_descriptor_table_of_its_own_acts_in_the_directory_it_holds() {
    let scratch = Scratch::new();
    let (dir, other) = (scratch.path().join("state"), scratch.path().join("other"));
    for made in [&dir, &other] {
        super::owner_tests::private(made);
    }
    let base = super::exercise_tests::base(&dir);
    let name = record_name("end", 1);
    let mut foreign = super::exercise_tests::base(&other);
    foreign.run = "made-run-2".to_owned();
    let sentinel = pending_end_record(&foreign, 1);
    tenured(&scratch.held_at(&dir), &base, 1);
    tenured(&scratch.held_at(&other), &foreign, 1);
    state::publish(&scratch.held_at(&other), &name, sentinel.as_bytes()).unwrap();
    let at = base.clone();
    let Some(ended) =
        with_private_descriptor_table(&other, move |_| end_published(&at, 1, Ended::Clean))
    else {
        return;
    };
    let read = |dir: &Path| state::read(dir, &name).unwrap();
    assert_eq!(
        read(&other),
        Some(sentinel),
        "the directory open at the same number in the leader's table keeps its record"
    );
    let clean = end_record(&base, 1, Ended::Clean);
    assert_eq!((ended, read(&dir)), (0, Some(clean)));
}

#[test]
fn a_ready_confirmation_on_a_thread_with_a_descriptor_table_of_its_own_acts_in_the_directory_it_holds()
 {
    use super::binding::RecordStep;
    let scratch = Scratch::new();
    let (dir, other, held_at) = (
        scratch.path().join("state"),
        scratch.path().join("other"),
        scratch.path().join("held"),
    );
    for made in [&dir, &other] {
        super::owner_tests::private(made);
    }
    let base = super::exercise_tests::base(&dir);
    let name = "cell-ready.1";
    let open = opened(Opened::Warm);
    let open_name = record_name("open", 1);
    let witness = open_record(&base, 1, &open);
    let foreign = open_record(&base, 1, &opened(Opened::Cold));
    state::publish(&scratch.held_at(&other), &open_name, foreign.as_bytes()).unwrap();
    let digest = loaded_digest();
    let sentinel = ready_record(&base, 1, &"1".repeat(64));
    state::publish(&scratch.held_at(&other), name, sentinel.as_bytes()).unwrap();
    let (at, from, to) = (dir.clone(), other.clone(), held_at.clone());
    let line = ready_record(&base, 1, &digest);
    let act = move |number| {
        let pending = pending_ready_record(&base, 1, &digest);
        let mut syncs = 0;
        let observe = Box::new(move |step: RecordStep| {
            syncs += usize::from(step == RecordStep::DirectorySync);
            if syncs == 2 && step == RecordStep::DirectorySync {
                let fd = format!("/proc/thread-self/fd/{number}");
                assert_eq!(
                    std::fs::read_link(fd).unwrap(),
                    std::fs::canonicalize(&at).unwrap()
                );
                assert_eq!(
                    state::read(&at, name).unwrap().as_deref(),
                    Some(pending.as_str())
                );
                std::fs::rename(&at, &to).unwrap();
                std::fs::rename(&from, &at).unwrap();
            }
        });
        super::owner_tests::scripted(Vec::new(), observe, || announced(&base, 1, &open, &digest)).0
    };
    let Some(result) = with_private_descriptor_table(&other, act) else {
        return;
    };
    assert_eq!(result, Ok(super::commands::Deferred::default()));
    assert_eq!(
        state::read(&held_at, name).unwrap(),
        Some(line),
        "the held directory receives the final ready record"
    );
    assert_eq!(
        state::read(&dir, name).unwrap(),
        Some(sentinel),
        "the leader's directory keeps its ready record"
    );
    assert_eq!(state::read(&held_at, &open_name).unwrap(), Some(witness));
    assert_eq!(state::read(&dir, &open_name).unwrap(), Some(foreign));
}

#[test]
fn a_ready_record_s_removal_behind_a_failed_publish_precedes_a_stalled_diagnostic() {
    use super::binding::{RecordStep, Scripted};
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_READY";
    let (rename, sync) = (RecordStep::Rename, RecordStep::DirectorySync);
    let (pass, fail) = (Scripted::Pass, Scripted::Errno(libc::EIO));
    let refused = vec![(rename, pass), (rename, fail)];
    let confirmation =
        "cell: cell-ready.1's confirmation: InputOutputError; cell-ready.1 held Other\n";
    let stays = "cell: cell-ready.1 holds an entry of no confirmed publication, which stays\n";
    let rows = [
        (
            "the final confirmation over a ready record of another workload, which stays",
            false,
            refused,
            format!("{confirmation}{stays}"),
        ),
        (
            "the pending record's directory sync fails",
            true,
            vec![(sync, pass), (sync, fail)],
            "cell: the ready record: InputOutputError\n".to_owned(),
        ),
    ];
    if let Some(root) = std::env::var_os(ROOT) {
        let (root, dir) = (Path::new(&root), Path::new(&root).join("state"));
        let row = state::read(root, "row").unwrap().unwrap();
        let (_, pending, outcomes, _) = rows[row.parse::<usize>().unwrap()].clone();
        let base = super::exercise_tests::base(&dir);
        let another = ready_record(&base, 1, &"0".repeat(64));
        let (marker, synced) = (root.join("held"), root.join("synced"));
        let (mut renames, mut syncs, mut unlinked) = (0, 0, false);
        let observe = Box::new(move |step: RecordStep| {
            (renames, syncs) = (
                renames + usize::from(step == rename),
                syncs + usize::from(step == sync),
            );
            unlinked |= step == RecordStep::Unlink;
            let ready = dir.join("cell-ready.1");
            if !pending && renames == 2 && step == rename {
                std::fs::remove_file(&ready).unwrap();
                super::owner_tests::put(&ready, another.as_bytes()).unwrap();
            }
            let occupied = (pending && syncs == 2 && step == sync)
                || (!pending && renames == 2 && step == rename);
            if occupied {
                super::owner_tests::put(&marker, b"").unwrap();
            }
            if unlinked && step == sync {
                super::owner_tests::put(&synced, b"").unwrap();
            }
        });
        let announce = || announced(&base, 1, &opened(Opened::Warm), &loaded_digest());
        let (noted, _) = super::owner_tests::scripted(outcomes, observe, announce);
        let served = noted.is_ok();
        // The announcement returned its diagnostics as data; the caller's print is what the stalled stream holds.
        let (Ok(deferred) | Err(deferred)) = noted;
        deferred.tell();
        super::owner_tests::put(&root.join("ended"), served.to_string().as_bytes()).unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_ready_record_s_removal_behind_a_failed_publish_precedes_a_stalled_diagnostic",
    );
    for (row, (what, pending, _, told)) in rows.iter().enumerate() {
        let scratch = Scratch::new();
        let (root, state) = (scratch.path(), scratch.path().join("state"));
        std::fs::create_dir(&state).unwrap();
        super::owner_tests::put(&root.join("row"), row.to_string().as_bytes()).unwrap();
        let base = super::exercise_tests::base(&state);
        let another = ready_record(&base, 1, &"0".repeat(64));
        let (text, ended) = stalled(case, (ROOT, root), || {
            let synced = root.join("synced").exists();
            match (state::read(&state, "cell-ready.1")?, *pending) {
                (None, true) if synced => Ok(()),
                (Some(held), false) if held == another => Ok(()),
                (held, _) => Err(std::io::Error::other(format!(
                    "cell-ready.1 holds {held:?}, and the removal's directory sync is reached: {synced}"
                ))),
            }
        });
        assert_eq!(&text, told, "{what}");
        let served = state::read(root, "ended").unwrap();
        assert_eq!(
            served.as_deref(),
            Some("false"),
            "{what}: the child's end: {ended}"
        );
        assert!(ended.success(), "{what}: {ended}");
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let waited = super::units::awaited(
            (&state, &base, 1),
            &loaded_digest(),
            &mut units,
            (&mut counting(), 9),
        );
        let why = waited.expect_err("start reads no ready owner");
        let unready = match *pending {
            true => "left no ready record behind its open",
            false => "the owner of start 1 loaded another workload",
        };
        assert!(why.contains(unready), "{what}: {why}");
        let held = state::read(&state, "cell-ready.1").unwrap();
        assert_eq!(held, (!*pending).then_some(another), "{what}");
    }
}

/// Each refusal of the announcement is data until the driver has stopped and the device is handed back: with a stalled error stream, the stop's and the hand-back's marks stand before the first byte of the refusal's diagnostic is read. The arms are a refused open record, a refused hold of the open record, a refused pending ready line and a refused confirmation of the final ready line.
#[test]
fn a_refused_announcement_stops_the_driver_and_hands_back_ahead_of_a_stalled_diagnostic() {
    use super::binding::{RecordStep, Scripted};
    use super::commands::tended;
    use super::measure::Stopped::Clean;
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_HOLD";
    let refused = (RecordStep::Rename, Scripted::Errno(libc::EACCES));
    let passed = (RecordStep::Rename, Scripted::Pass);
    let arms = [
        (
            "open",
            Vec::new(),
            "cell: the open record: PermissionDenied\n",
        ),
        (
            "hold",
            Vec::new(),
            "cell: the state directory: cell-open.1 is not the owner's record\n",
        ),
        (
            "pending",
            vec![refused],
            "cell: the ready record: PermissionDenied\n",
        ),
        (
            "confirmation",
            vec![passed, refused],
            "cell: cell-ready.1's confirmation: PermissionDenied; cell-ready.1 held Pending\n",
        ),
    ];
    if let Some(root) = std::env::var_os(ROOT) {
        // The child's root directory is named for its arm.
        let arm = Path::new(&root).file_name().unwrap().to_str().unwrap();
        let arm = arm.to_owned();
        let (_, script, _) = (arms.into_iter()).find(|(name, ..)| *name == arm).unwrap();
        let (root, owner) = (Path::new(&root), Path::new(&root).join("owner"));
        super::owner_tests::private(&owner);
        let _quiet = super::binding::spawn_quiet();
        let bound = Bound::on("nvme");
        let (base, binding) = parting_on(&bound);
        let (binder, state) = (bound.binder(), bound.state.as_path());
        let (_, boot) = bound.mappings.pair();
        let now = std::cell::Cell::new(0);
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: SERIAL,
            binder: &binder,
            early: false,
            clock: &|| stepped(&now),
            read: &whole_node,
            wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
            stop_asked: &|| false,
            pause: &|delay, _| std::thread::sleep(delay),
        };
        taken(state, 1, boot, false).unwrap();
        let shape = super::owner_tests::shape();
        let arena = shape.arena(crate::storage::test_platform::TestPlatform::heap(4096));
        let mut rig = super::sim::Sim::new(&arena, shape.bytes);
        super::owner::zero(&mut rig, &owner, &shape, &mut || Ok(())).unwrap();
        let storages = super::owner::Storages::default();
        let (record, tenure) = super::owner_tests::opened(&mut rig, &owner, &storages);
        let (open, mut syncs) = (state.join(record_name("open", 1)), 0);
        let refusing = arm == "open";
        let observe = Box::new(move |step: RecordStep| {
            syncs += usize::from(step == RecordStep::DirectorySync);
            if arm == "hold" && syncs == 1 && step == RecordStep::DirectorySync {
                rewritten(&open);
            }
        });
        super::owner_tests::put(&root.join("held"), b"").unwrap();
        if refusing {
            state::REFUSED.set(Some(libc::EACCES));
        }
        let announce = || announced(&base, 1, &record, &loaded_digest());
        let (noted, _) = super::owner_tests::scripted(script, observe, announce);
        let attached = rig.attached();
        let served = tended(&mut rig, Some(tenure), noted.is_ok(), |_, _| true);
        let stopped = format!("{attached} {served} {}", rig.attached());
        super::owner_tests::put(&root.join("stopped"), stopped.as_bytes()).unwrap();
        let parted = hand.parted(
            boot.to_owned(),
            &binding,
            Clean,
            (locked(state), PARTING_END),
        );
        let parted = format!("{parted} {}", bound.record().is_none());
        super::owner_tests::put(&root.join("parted"), parted.as_bytes()).unwrap();
        noted.expect_err("the announcement is refused").tell();
        super::owner_tests::put(&root.join("ended"), b"").unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_refused_announcement_stops_the_driver_and_hands_back_ahead_of_a_stalled_diagnostic",
    );
    for (arm, _, told) in arms {
        let scratch = Scratch::new();
        let root = &scratch.path().join(arm);
        super::owner_tests::private(root);
        let take = || {
            let read = |name: &str| state::read(root, name).map(Option::unwrap_or_default);
            match (read("stopped")?.as_str(), read("parted")?.as_str()) {
                ("true false false", "true true") => Ok(()),
                marks => Err(std::io::Error::other(format!(
                    "the stop's and the hand-back's marks read {marks:?}"
                ))),
            }
        };
        let (text, ended) = stalled(case, (ROOT, root), take);
        assert_eq!(text, told, "{arm}");
        assert!(ended.success(), "{arm}: {ended}");
        assert!(
            root.join("ended").exists(),
            "{arm}: the child's end: {ended}"
        );
    }
    let source = include_str!("commands.rs");
    let tenure = &source[source.find("\nfn tenure(").unwrap()..];
    let tenure = &tenure[..tenure.find("\n}\n").unwrap()];
    let order = [
        "announced_row(base, ordinal, row, workload_sha256)",
        "tended(&mut rig, tenure, noted.is_ok(), ",
        "hand.parted(boot, &binding, stopped, (lock, until))",
        "deferred.tell()",
    ];
    let places = order.map(|step| tenure.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
}

fn all_sleeping(pid: u32) -> std::io::Result<bool> {
    let mut tasks = 0;
    for task in std::fs::read_dir(format!("/proc/{pid}/task"))? {
        let stat = std::fs::read_to_string(task?.path().join("stat"))?;
        let state = stat
            .rsplit_once(") ")
            .and_then(|(_, rest)| rest.chars().next());
        if state != Some('S') {
            return Ok(false);
        }
        tasks += 1;
    }
    Ok(tasks > 0)
}

/// `Sent` classifies a process-directed signal from `/proc/<pid>/status`.
#[derive(Debug, PartialEq)]
enum Sent {
    /// The state is other than `Z (zombie)` and the shared pending set holds the signal.
    Pending,
    /// The state is other than `Z (zombie)` and the shared pending set lacks the signal.
    Taken,
    /// The state is `Z (zombie)`, whatever the shared pending set holds.
    Ended,
}

/// `sent` returns `None` unless `status` holds one `State:` line and one `ShdPnd:` line of sixteen hexadecimal
/// digits and `signal` is one of 1 to 64.
fn sent(status: &str, signal: libc::c_int) -> Option<Sent> {
    let one = |field: &str| {
        let mut values = status.lines().filter_map(|line| line.strip_prefix(field));
        let value = values.next()?;
        values.next().is_none().then_some(value)?.strip_prefix('\t')
    };
    let (state, pending) = (one("State:")?, one("ShdPnd:")?);
    let whole = pending.len() == 16 && pending.bytes().all(|digit| digit.is_ascii_hexdigit());
    let pending = u64::from_str_radix(pending, 16).ok().filter(|_| whole)?;
    let bit = u32::try_from(signal).ok()?.checked_sub(1)?;
    let held = pending.checked_shr(bit)? & 1 == 1;
    Some(match (state == "Z (zombie)", held) {
        (true, _) => Sent::Ended,
        (false, true) => Sent::Pending,
        (false, false) => Sent::Taken,
    })
}

fn term_taken(
    mut status: impl FnMut() -> std::io::Result<String>,
    limit: std::time::Instant,
) -> Result<Sent, (Option<Sent>, std::io::Result<String>)> {
    loop {
        let text = status();
        let read = text.as_deref().ok();
        let read = read.and_then(|text| sent(text, libc::SIGTERM));
        if let Some(ended @ (Sent::Taken | Sent::Ended)) = read {
            return Ok(ended);
        }
        if std::time::Instant::now() >= limit {
            return Err((read, text));
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

fn term_behind_a_page(case: &str, pid: u32, pipe: &std::io::PipeReader, filler: usize) -> usize {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::time::{Duration, Instant};
    const PAGE: usize = 4096;
    let began = Instant::now();
    let asleep = |what: &str| {
        let sleeps = || all_sleeping(pid).unwrap_or(false);
        let mut slept = false;
        loop {
            let sleeps = sleeps();
            if slept && sleeps {
                break;
            }
            slept = sleeps;
            let waited = began.elapsed() < STALL_LIMIT;
            assert!(waited, "{case}: a thread of the child runs {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    asleep("with the pipe full");
    let mut page = [1u8; PAGE];
    let mut reader = pipe;
    reader.read_exact(&mut page).unwrap();
    assert!(page.iter().all(|byte| *byte == 0), "{case}: the filler");
    let queued = || {
        let mut bytes: libc::c_int = 0;
        // SAFETY: `bytes` is writable for the one count the request stores.
        let read = unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &raw mut bytes) };
        assert_eq!(read, 0, "{case}: the pipe's count");
        usize::try_from(bytes).unwrap()
    };
    while queued() <= filler - PAGE {
        let waited = began.elapsed() < STALL_LIMIT;
        assert!(waited, "{case}: the child wrote no byte into the read page");
        std::thread::sleep(Duration::from_millis(5));
    }
    asleep("behind its first write");
    let pid = libc::pid_t::try_from(pid).unwrap();
    assert!(pid > 1, "{case}: the child's number");
    // SAFETY: `pid` names the caller's unreaped child.
    let killed = unsafe { libc::kill(pid, libc::SIGTERM) };
    assert_eq!(killed, 0, "{case}: the signal");
    let status = || std::fs::read_to_string(format!("/proc/{pid}/status"));
    if let Err((read, status)) = term_taken(status, began + STALL_LIMIT) {
        panic!(
            "{case}: the child's status shows the signal neither taken nor the child ended: {read:?} from {status:?}"
        );
    }
    PAGE
}

const STALLED_NATIVE: &str = "KESTRIKE_CELL_CASE_STALLED_NATIVE";
const NATIVE_PARSES: usize = 400;
const NATIVE_PORTS: usize = 2000;
const REFUSED_PORT: &str = "ETHDEV: Cannot get port ID to NULL for none\n";
const FORWARDED_PORT: &str = "ETHDEV: Cannot get port ID to NULL for forwarded\n";
const QUEUED_LINES: usize = 4096;

fn forwards(row: &str) -> Option<(usize, usize)> {
    match row {
        "forward" => Some((1, 0)),
        "overflow" => Some((1 + QUEUED_LINES, 7)),
        _ => None,
    }
}

fn refused_port(name: &std::ffi::CStr) -> bool {
    // SAFETY: the name is NUL-terminated, and the lookup returns at its check of the null port pointer.
    unsafe { spdk_sys::rte_eth_dev_get_port_by_name(name.as_ptr(), std::ptr::null_mut()) < 0 }
}

/// Returns whether `/proc` shows any thread of this process in `write` on descriptor 2.
fn an_error_write_blocks() -> bool {
    let call = format!("{} 0x2 ", libc::SYS_write);
    let tasks = std::fs::read_dir("/proc/self/task").unwrap();
    tasks.flatten().any(|task| {
        let read = std::fs::read_to_string(task.path().join("syscall"));
        read.is_ok_and(|text| text.starts_with(&call))
    })
}

fn forwarded_outside_a_hold(lines: usize) -> bool {
    use super::binding::HeldLog;
    use std::time::{Duration, Instant};
    // SAFETY: this thread is the child's one caller of SPDK and DPDK.
    let installed = unsafe { HeldLog::begin() }.is_some();
    let limit = Instant::now() + Duration::from_secs(10);
    let paused = || {
        std::thread::sleep(Duration::from_millis(1));
        Instant::now() < limit
    };
    let forward =
        |lines: usize| std::thread::spawn(move || (0..lines).all(|_| refused_port(c"forwarded")));
    let first = forward(1);
    while !an_error_write_blocks() && paused() {}
    let blocked = an_error_write_blocks();
    let rest = forward(lines - 1);
    while !(first.is_finished() && rest.is_finished()) && paused() {}
    let finished = first.is_finished() && rest.is_finished();
    let logged = finished && first.join().is_ok_and(|all| all) && rest.join().is_ok_and(|all| all);
    // SAFETY: the first hold installed the callback and the stream.
    let again = unsafe { HeldLog::begin() }.is_some();
    installed && blocked && logged && again
}

/// Returns `text` without the forwarded lines and the queue's count line, then the number of forwarded lines and the count.
fn without_the_forwards(text: &str) -> (String, usize, usize) {
    const COUNTED: &str = "spdk-sys: the queue of DPDK's log lines dropped ";
    let forwarded = text.matches(FORWARDED_PORT).count();
    let text = text.replace(FORWARDED_PORT, "");
    let Some((ahead, behind)) = text.split_once(COUNTED) else {
        return (text, forwarded, 0);
    };
    let (count, behind) = behind.split_once(" lines\n").expect("the count's end");
    let dropped = count.parse().expect("the count of dropped lines");
    (format!("{ahead}{behind}"), forwarded, dropped)
}

/// For the `openssl` row, OpenSSL queues two errors in order: a system error for the include of a name
/// that is absent from `/proc/self`, then a parse error for the section header's missing closing `]`.
const MALFORMED_OPENSSL_CONF: &[u8] = b".include /proc/self/kestrike-absent.cnf\n[ section\n";

/// The failed `stat` detail identifies the include error in OpenSSL's queue.
const ABSENT_INCLUDE: &str = "calling stat(/proc/self/kestrike-absent.cnf)";

fn stalled_native_child(root: &Path) {
    use super::binding::HeldLog;
    use super::measure::Stopped;
    let row = root.file_name().unwrap().to_str().unwrap().to_owned();
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let (base, binding) = admitted_on(&bound);
    let (binder, state) = (bound.binder(), bound.state.as_path());
    let (_, boot) = bound.mappings.pair();
    let now = std::cell::Cell::new(0);
    let label = match row.as_str() {
        "read" => "Short 512",
        _ => super::measure::WHOLE_READ,
    };
    let hand = Hand {
        base: &base,
        ordinal: 1,
        serial: SERIAL,
        binder: &binder,
        early: false,
        clock: &|| stepped(&now),
        read: &|_, _, _, _| Ok(Some(Box::new(move |_| Some(label.to_owned())))),
        wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
        stop_asked: &|| false,
        pause: &|delay, _| std::thread::sleep(delay),
    };
    let put = |name: &str, text: &str| {
        super::owner_tests::put(&root.join(name), text.as_bytes()).unwrap();
    };
    put("state", state.to_str().unwrap());
    put("boot", boot);
    let mut id = spdk_sys::spdk_nvme_transport_id::default();
    let text = c"traddr".as_ptr();
    // SAFETY: `id` is a writable transport ID, and the text is NUL-terminated and outlives the call.
    let mut parse = || unsafe { spdk_sys::spdk_nvme_transport_id_parse(&raw mut id, text) } != 0;
    let port = || refused_port(c"none");
    if let Some((kept, dropped)) = forwards(&row) {
        let forwarded = forwarded_outside_a_hold(kept + dropped);
        put("forwarded", &forwarded.to_string());
    }
    if row == "unwind" {
        std::panic::set_hook(Box::new(|_| {}));
    }
    put("held", "");
    let started = term_action();
    // SAFETY: `SIG_DFL` is a valid action for SIGTERM.
    let reset = unsafe { libc::signal(libc::SIGTERM, libc::SIG_DFL) };
    assert_ne!(reset, libc::SIG_ERR, "{row}: SIGTERM's default action");
    let owner = || {
        super::commands::owner_held(&base, 1, |lock| {
            taken(state, 1, boot, false).unwrap();
            let logged = match row.as_str() {
                "dpdk" | "forward" | "overflow" => std::iter::repeat_with(port)
                    .take(NATIVE_PORTS)
                    .all(|refused| refused),
                "openssl" => {
                    let config = crate::native::EnvConfig {
                        core: 0,
                        hugepage_dir: Path::new("/dev/hugepages"),
                        allowed: &[],
                    };
                    let refused = crate::native::Environment::initialize(&config).err();
                    refused == Some(crate::native::EnvError::Init(-libc::EINVAL))
                }
                _ => {
                    (std::iter::repeat_with(&mut parse).take(NATIVE_PARSES)).all(|refused| refused)
                }
            };
            put("logged", &logged.to_string());
            let (stopped, until) = match row.as_str() {
                "unwind" => panic!("the row's tenure unwinds"),
                "openssl" => return false,
                "dpdk" => (
                    Stopped::Unproven("the row's stop is unproven".to_owned()),
                    None,
                ),
                "read" => (Stopped::Clean, Some(1_000_000_000)),
                _ => (Stopped::Clean, PARTING_END),
            };
            let parted = hand.parted(boot.to_owned(), &binding, stopped, (lock, until));
            put("parted", &format!("{parted} {}", bound.record().is_none()));
            parted
        })
    };
    let exit = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(owner)) {
        Ok(exit) => exit.to_string(),
        Err(_) => "unwound".to_owned(),
    };
    // SAFETY: The owner's hold keeps the log callback installed during the call.
    let behind = parse() && unsafe { HeldLog::begin() }.is_some();
    put("term", &format!("{started} {}", term_action()));
    put("ended", &format!("{exit} {behind}"));
}

fn term_action() -> &'static str {
    let mut action = std::mem::MaybeUninit::<libc::sigaction>::zeroed();
    // SAFETY: A null new-action pointer requests the installed action; `action` provides writable storage
    // for one `sigaction`.
    let read = unsafe { libc::sigaction(libc::SIGTERM, std::ptr::null(), action.as_mut_ptr()) };
    assert_eq!(read, 0, "{}", std::io::Error::last_os_error());
    // SAFETY: the call that returned 0 wrote the handler's field, and the read goes through a raw pointer to
    // that field alone.
    match unsafe { (&raw const (*action.as_ptr()).sa_sigaction).read() } {
        libc::SIG_DFL => "default",
        libc::SIG_IGN => "ignored",
        _ => "caught",
    }
}

/// `expected = None` matches only an absent `cell-unstopped` entry. `marked` returns an error if the entry is a symlink, FIFO, or directory.
fn marked(state: &Path, expected: Option<&[u8]>) -> std::io::Result<bool> {
    let held = state::read_bounded(state, "cell-unstopped", state::TEXT_LIMIT)?;
    Ok(held.as_deref() == expected)
}

#[test]
fn the_stalled_case_s_stop_mark_is_a_regular_file_of_the_boot_s_bytes_or_an_absent_name() {
    use std::os::unix::ffi::OsStrExt;
    const BOOT: &[u8] = b"7c2b6d0e-boot\n";
    let scratch = Scratch::new();
    let row = |name: &str| {
        let dir = scratch.path().join(name);
        std::fs::create_dir(&dir).unwrap();
        dir
    };
    let read = |dir: std::path::PathBuf| {
        let (sent, read) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let both = [Some(BOOT), None].map(|expected| marked(&dir, expected).ok());
            let _ = sent.send(both);
        });
        read.recv_timeout(std::time::Duration::from_secs(5)).ok()
    };
    let absent = row("absent");
    assert_eq!(read(absent), Some([Some(false), Some(true)]), "absent");
    let rows: [(&str, &[u8]); 4] = [
        ("boot", BOOT),
        ("other", b"another-boot\n"),
        ("longer", b"7c2b6d0e-boot\nx"),
        ("empty", b""),
    ];
    for (name, bytes) in rows {
        let dir = row(name);
        std::fs::write(dir.join("cell-unstopped"), bytes).unwrap();
        let same = Some(bytes == BOOT);
        assert_eq!(read(dir), Some([same, Some(false)]), "{name}");
    }
    let directory = row("directory");
    std::fs::create_dir(directory.join("cell-unstopped")).unwrap();
    assert_eq!(read(directory), Some([None, None]), "a directory");
    let link = row("link");
    std::fs::write(link.join("target"), BOOT).unwrap();
    std::os::unix::fs::symlink(link.join("target"), link.join("cell-unstopped")).unwrap();
    assert_eq!(read(link), Some([None, None]), "a link to the boot's bytes");
    let fifo = row("fifo");
    let name = fifo.join("cell-unstopped");
    let name = std::ffi::CString::new(name.as_os_str().as_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
    assert_eq!(read(fifo), Some([None, None]), "a FIFO with no writer");
}

#[test]
fn the_stalled_case_s_signal_reads_taken_only_from_one_whole_status_whose_shared_set_lacks_it() {
    const TERM: libc::c_int = libc::SIGTERM;
    let status = |state: &str, shared: &str| {
        let thread = "SigPnd:\t0000000000004000";
        format!(
            "Name:\tkestrike\nState:\t{state}\nTgid:\t7\n{thread}\nShdPnd:\t{shared}\nSigBlk:\t0\n"
        )
    };
    let rows = [
        ("S (sleeping)", "0000000000004000", Some(Sent::Pending)),
        ("R (running)", "0000000000004001", Some(Sent::Pending)),
        ("S (sleeping)", "0000000000000000", Some(Sent::Taken)),
        ("S (sleeping)", "ffffffffffffbfff", Some(Sent::Taken)),
        ("Z (zombie)", "0000000000004000", Some(Sent::Ended)),
        ("Z (zombie)", "0000000000000000", Some(Sent::Ended)),
        ("S (sleeping)", "000000000004000", None),
        ("S (sleeping)", "00000000000004000", None),
        ("S (sleeping)", "+000000000004000", None),
        ("S (sleeping)", "000000000000400g", None),
        ("S (sleeping)", "", None),
    ];
    for (state, shared, read) in rows {
        let text = status(state, shared);
        assert_eq!(sent(&text, TERM), read, "{state} {shared}");
    }
    let whole = status("S (sleeping)", "0000000000000000");
    for (field, other) in [
        ("State:", "State: Z (zombie)"),
        ("ShdPnd:", "ShdPnd: 0000000000004000"),
    ] {
        let named = |line: &&str| line.starts_with(field);
        let lacking: Vec<&str> = whole.lines().filter(|line| !named(line)).collect();
        assert_eq!(sent(&lacking.join("\n"), TERM), None, "no {field} line");
        let twice = format!("{whole}{}\n", whole.lines().find(named).unwrap());
        assert_eq!(sent(&twice, TERM), None, "two {field} lines");
        for both in [format!("{whole}{other}\n"), format!("{other}\n{whole}")] {
            assert_eq!(sent(&both, TERM), None, "{other} beside the field's line");
        }
        let spaced = whole.replace(&format!("{field}\t"), &format!("{field} "));
        assert_eq!(sent(&spaced, TERM), None, "{field} and a space");
    }
    let ends = status("S (sleeping)", "8000000000000001");
    let signals = [
        (-1, None),
        (0, None),
        (1, Some(Sent::Pending)),
        (2, Some(Sent::Taken)),
        (63, Some(Sent::Taken)),
        (64, Some(Sent::Pending)),
        (65, None),
    ];
    for (signal, read) in signals {
        assert_eq!(sent(&ends, signal), read, "signal {signal}");
    }
    let own = std::fs::read_to_string("/proc/self/status").unwrap();
    let read = sent(&own, TERM);
    assert!(
        matches!(read, Some(Sent::Pending | Sent::Taken)),
        "{read:?}: {own}"
    );
    let source = include_str!("commands_tests.rs");
    let driver = &source[source.find("\nfn term_behind_a_page(").unwrap()..];
    let driver = &driver[..driver.find("\n}\n").unwrap()];
    let order = [
        "libc::kill(pid, libc::SIGTERM)",
        "if let Err((read, status)) = term_taken(status, began + STALL_LIMIT) {\n        panic!(",
    ];
    for step in order {
        assert_eq!(driver.matches(step).count(), 1, "{step}");
    }
    let places = order.map(|step| driver.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
    assert!(driver.ends_with("\n    }\n    PAGE"), "the driver's end");
}

#[test]
fn the_stalled_case_s_poll_returns_on_taken_or_ended_and_at_its_limit_with_its_last_reading() {
    use std::time::{Duration, Instant};
    let status = |state: &str, shared: &str| format!("State:\t{state}\nShdPnd:\t{shared}\n");
    let pending = status("S (sleeping)", "0000000000004000");
    let taken = status("S (sleeping)", "0000000000000000");
    let zombie = status("Z (zombie)", "0000000000004000");
    let polled = |script: &[&str], limit: Duration| {
        let mut reads = 0;
        let status = || {
            reads += 1;
            match script.get(reads - 1).or(script.last()) {
                Some(text) => Ok((*text).to_owned()),
                None => Err(std::io::Error::other("the row's status is unread")),
            }
        };
        let began = Instant::now();
        let polled = term_taken(status, began + limit);
        (polled, reads, began.elapsed())
    };
    const FAR: Duration = Duration::from_secs(60);
    let (read, reads, _) = polled(&[&pending, "", &pending, &taken], FAR);
    assert_eq!(
        (read.ok(), reads),
        (Some(Sent::Taken), 4),
        "pending, no reading, pending, then taken"
    );
    let (read, reads, _) = polled(&[&zombie], FAR);
    assert_eq!((read.ok(), reads), (Some(Sent::Ended), 1), "a zombie");
    let (read, reads, _) = polled(&[&taken], Duration::ZERO);
    assert_eq!(
        (read.ok(), reads),
        (Some(Sent::Taken), 1),
        "a taken reading behind a passed limit"
    );
    const NEAR: Duration = Duration::from_millis(50);
    let (read, reads, spent) = polled(&[], NEAR);
    assert!(
        matches!(&read, Err((None, Err(_)))) && spent >= NEAR,
        "no reading until the limit: {read:?} behind {reads} reads in {spent:?}"
    );
    let (read, reads, spent) = polled(&[&pending], NEAR);
    assert!(
        matches!(&read, Err((Some(Sent::Pending), Ok(text))) if *text == pending),
        "a pending reading until the limit: {read:?}"
    );
    assert!(spent >= NEAR, "{reads} reads in {spent:?}");
}

#[test]
fn native_lines_wait_for_the_owner_s_end_ahead_of_a_stalled_error_stream() {
    use std::process::Stdio;
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    if let Some(root) = stalled_child_root(STALLED_NATIVE) {
        return stalled_native_child(&root);
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "native_lines_wait_for_the_owner_s_end_ahead_of_a_stalled_error_stream",
    );
    let parse = [
        ":parse_next_key: *ERROR*: Key without ':' or '=' separator\n",
        ":spdk_nvme_transport_id_parse: *ERROR*: Failed to parse transport ID\n",
    ];
    let parsed = |lines: &[&str]| {
        let pairs = lines.iter().zip(parse.iter().cycle());
        pairs.fold(true, |whole, (line, told)| {
            whole && line.starts_with('[') && line.ends_with(told)
        })
    };
    let unproven = concat!(
        "cell: the row's stop is unproven\n",
        "cell: the asks to extend the unit's stop timeout did not start: NotFound\n",
    );
    let unread = "cell: release: the block node's read answered Short 512\n";
    let rows = [
        (
            "spdk",
            ["true", "true true"],
            Ok(Some((0, true))),
            false,
            "",
            "0",
        ),
        (
            "dpdk",
            ["true", "false false"],
            Ok(Some((1, false))),
            true,
            unproven,
            "1",
        ),
        (
            "read",
            ["true", "false true"],
            Ok(Some((1, false))),
            false,
            unread,
            "1",
        ),
        ("unwind", ["true", ""], Ok(None), false, "", "unwound"),
        (
            "ignored",
            ["true", "true true"],
            Ok(Some((0, true))),
            false,
            "",
            "0",
        ),
        (
            "openssl",
            ["true", ""],
            Ok(Some((1, false))),
            false,
            "",
            "1",
        ),
        (
            "forward",
            ["true", "true true"],
            Ok(Some((0, true))),
            false,
            "",
            "0",
        ),
        (
            "overflow",
            ["true", "true true"],
            Ok(Some((0, true))),
            false,
            "",
            "0",
        ),
    ];
    for (row, marks, end, mark, told, exit) in rows {
        let scratch = Scratch::new();
        let root = &scratch.path().join(row);
        super::owner_tests::private(root);
        let conf = scratch.path().join("openssl.cnf");
        let extra_env = (row == "openssl").then(|| {
            super::owner_tests::put(&conf, MALFORMED_OPENSSL_CONF).unwrap();
            ("OPENSSL_CONF", conf.as_path())
        });
        let take = || {
            let read = |name: &str| state::read(root, name).map(Option::unwrap_or_default);
            let (state, boot) = (std::path::PathBuf::from(read("state")?), read("boot")?);
            let mut base = base(&state);
            base.limit_s = 2;
            let seen = (
                [read("logged")?, read("parted")?],
                super::exercise::ending(&state, 1, &base),
                marked(&state, mark.then_some(boot.as_bytes()))?,
            );
            if (seen.0.each_ref().map(String::as_str), &seen.1, seen.2) != (marks, &end, true) {
                return Err(std::io::Error::other(format!(
                    "{row}: the tenure's marks, the end record and the stop mark's match read {seen:?}"
                )));
            }
            Ok(())
        };
        let term = match row {
            "openssl" => Term::Unsent,
            "ignored" => Term::SentOverIgnored,
            _ if forwards(row).is_some() => Term::Unsent,
            _ => Term::Sent,
        };
        // The signalled path frees one 4096-byte page and waits for the child to block on another
        // write before it signals. The `openssl` row's drain can fit in that page, and its child then
        // ends without blocking again, so the row reads its failed end record unsignalled.
        let (text, ended) = stalled_by(
            case,
            (STALLED_NATIVE, root),
            Stdio::null(),
            term,
            extra_env,
            take,
        );
        assert!(ended.success(), "{row}: {ended}");
        let actions = state::read(root, "term").unwrap().unwrap_or_default();
        let (started, ended) = actions.split_once(' ').unwrap_or_default();
        assert_eq!(
            ended, "default",
            "{row}: SIGTERM's action behind the owner's end"
        );
        if term == Term::SentOverIgnored {
            assert_eq!(
                started, "ignored",
                "{row}: SIGTERM's action at the child's start"
            );
        }
        let behind = state::read(root, "ended").unwrap();
        assert_eq!(behind, Some(format!("{exit} true")), "{row}: {ended}");
        let (text, forwarded, dropped) = without_the_forwards(&text);
        let premise = state::read(root, "forwarded").unwrap();
        let expected = forwards(row).map(|_| "true");
        assert_eq!(premise.as_deref(), expected, "{row}: the premise");
        let expected = forwards(row).unwrap_or((0, 0));
        assert_eq!((forwarded, dropped), expected, "{row}: the forwards");
        let banner = "owner serving until 18446744073709551615.999999999s or SIGTERM\n";
        let queued = format!("{banner}{told}");
        let native = text.strip_prefix(&*queued);
        let native = native.unwrap_or_else(|| panic!("{row}: the queue's lines: {text:?}"));
        let lines: Vec<&str> = native.split_inclusive('\n').collect();
        if row == "openssl" {
            let (held, live) = lines.split_at(lines.len().saturating_sub(2));
            let single = |line: &&str| line.matches("*ERROR*: ").count() == 1;
            let spdk = |line: &&str, told: &str| {
                line.starts_with('[') && single(line) && line.contains(told)
            };
            let failed = ":spdk_env_init: *ERROR*: Failed to initialize OpenSSL\n";
            let (first, queue) = held.split_first().unwrap_or((&"", &[]));
            assert!(spdk(first, failed), "{row}: {held:?}");
            let callback = ":openssl_error_logged: *ERROR*: ";
            let queued = queue.iter().all(|line| spdk(line, callback));
            assert!(queued, "{row}: {held:?}");
            let once = |reason: &str| {
                let named = queue.iter().enumerate();
                let mut named = named.filter(|(_, line)| line.contains(reason));
                match (named.next(), named.next()) {
                    (Some((at, _)), None) => Some(at),
                    _ => None,
                }
            };
            let both = once(ABSENT_INCLUDE).zip(once("missing close square bracket"));
            let ordered = both.is_some_and(|(absent, malformed)| absent < malformed);
            assert!(ordered, "{row}: each queued error once, in order: {held:?}");
            assert!(parsed(live) && live.iter().all(single), "{row}: {live:?}");
            continue;
        }
        let count = lines.iter().position(|line| line.starts_with("cell: "));
        let (held, behind) = lines.split_at(count.unwrap_or(lines.len()));
        let (counted, live) = behind.split_first().unwrap_or((&"", &[]));
        let refused = counted.strip_prefix("cell: the held log's buffer refused ");
        let refused =
            refused.and_then(|count| count.strip_suffix(" lines\n")?.parse::<usize>().ok());
        let logged = match row {
            "dpdk" | "forward" | "overflow" => {
                assert!(
                    held.iter().all(|line| *line == REFUSED_PORT),
                    "{row}: {held:?}"
                );
                NATIVE_PORTS
            }
            _ => {
                assert!(
                    parsed(held),
                    "{row}: the held lines are the library's, in order"
                );
                2 * NATIVE_PARSES
            }
        };
        let bytes: usize = held.iter().map(|line| line.len()).sum();
        assert!(
            (1..=65536).contains(&bytes),
            "{row}: {bytes} bytes were held"
        );
        assert!(refused > Some(0), "{row}: {counted:?}");
        let all = refused.and_then(|refused| refused.checked_add(held.len()));
        assert_eq!(all, Some(logged), "{row}: {counted:?}");
        assert!(parsed(live) && live.len() == 2, "{row}: {live:?}");
    }
    let source = include_str!("commands.rs");
    let served = &source[source.find("\nfn served(").unwrap()..];
    let served = &served[..served.find("\n}\n").unwrap()];
    let whole = concat!(
        ") -> i32 {\n    owner_held(&exercise.base, ordinal, |lock| {\n",
        "        tenure(exercise, (ordinal, lock), loaded, shape, binder)\n    })",
    );
    assert!(served.ends_with(whole), "served's body: {served}");
}

#[test]
fn fill_and_check_refuse_a_torn_start_record_of_the_last_start_ahead_of_any_request() {
    let cell = Cell::new(Opened::Warm);
    std::fs::write(cell.dir().join(record_name("start", 1)), b"{").unwrap();
    let mut mem = Mem::new();
    assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0));
    for written in [LEDGER, "cell-pattern"] {
        assert!(!cell.dir().join(written).exists(), "{written}");
    }
    cell.pattern_published();
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0));
    assert!(!cell.dir().join(LEDGER).exists());
}

#[test]
fn fill_refuses_an_earlier_start_that_check_refuses_ahead_of_any_request() {
    let cell = Cell::new(Opened::Warm);
    let (base, dir) = (&cell.exercise.base, cell.dir());
    let start = start_record(base, 2, "b1", (2_000_000, None, None), true);
    state::publish(&cell.held(), &record_name("start", 2), start.as_bytes()).unwrap();
    let open = open_record(base, 2, &opened(Opened::Cold));
    state::publish(&cell.held(), &record_name("open", 2), open.as_bytes()).unwrap();
    let entry = super::exercise::tenure_record(base, 2);
    state::publish(&cell.held(), &record_name("tenure", 2), entry.as_bytes()).unwrap();
    readied(base, 2, &loaded_digest()).unwrap();
    let first = dir.join(record_name("start", 1));
    let whole = std::fs::read(&first).unwrap();
    std::fs::write(&first, b"{").unwrap();
    let mut mem = Mem::new();
    assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0));
    for written in [LEDGER, "cell-pattern"] {
        assert!(!dir.join(written).exists(), "{written}");
    }
    cell.pattern_published();
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0));
    assert!(!dir.join(LEDGER).exists());
    std::fs::remove_file(dir.join("cell-pattern")).unwrap();
    std::fs::write(&first, whole).unwrap();
    let tenure = dir.join(record_name("tenure", 1));
    let entry = std::fs::read(&tenure).unwrap();
    std::fs::remove_file(&tenure).unwrap();
    assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "no tenure record");
    assert!(!dir.join("cell-pattern").exists(), "no tenure record");
    cell.pattern_published();
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(
        (exit, out.as_str(), mem.asked),
        (2, "", 0),
        "no tenure record"
    );
    std::fs::remove_file(dir.join("cell-pattern")).unwrap();
    std::fs::write(&tenure, entry).unwrap();
    assert_eq!(cell.fill(&mut mem), 0, "an earlier start read whole");
}

#[test]
fn fill_and_check_refuse_a_last_start_with_an_open_record_and_no_tenure_record() {
    let cell = Cell::new(Opened::Warm);
    let tenure = cell.dir().join(record_name("tenure", 1));
    let entry = std::fs::read(&tenure).unwrap();
    for torn in [None, Some(&b"{}\n"[..])] {
        match torn {
            None => std::fs::remove_file(&tenure).unwrap(),
            Some(text) => std::fs::write(&tenure, text).unwrap(),
        }
        let mut mem = Mem::new();
        assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "{torn:?}");
        for written in [LEDGER, "cell-pattern"] {
            assert!(!cell.dir().join(written).exists(), "{torn:?}: {written}");
        }
        cell.pattern_published();
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0), "{torn:?}");
        assert!(!cell.dir().join(LEDGER).exists(), "{torn:?}");
        std::fs::remove_file(cell.dir().join("cell-pattern")).unwrap();
    }
    let refused = last_open(&cell.exercise, &cell.exercise.snapshot().unwrap()).unwrap_err();
    assert!(refused.contains("cell-tenure.1"), "{refused}");
    std::fs::remove_file(&tenure).unwrap();
    let refused = last_open(&cell.exercise, &cell.exercise.snapshot().unwrap()).unwrap_err();
    assert_eq!(refused, "start 1 holds an open record and no tenure record");
    std::fs::write(&tenure, entry).unwrap();
    assert_eq!(cell.fill(&mut Mem::new()), 0, "the tenure record stands");
}

#[test]
fn fill_and_check_refuse_a_record_above_the_last_start_ahead_of_any_request() {
    let cell = Cell::new(Opened::Warm);
    let mut mem = Mem::new();
    for kind in ["open", "end", "tenure", "took", "ready"] {
        let above = cell.dir().join(record_name(kind, 2));
        std::fs::write(&above, b"{}\n").unwrap();
        assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "{kind}");
        for written in [LEDGER, "cell-pattern"] {
            assert!(!cell.dir().join(written).exists(), "{kind}: {written}");
        }
        cell.pattern_published();
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0), "{kind}");
        assert!(!cell.dir().join(LEDGER).exists(), "{kind}");
        std::fs::remove_file(cell.dir().join("cell-pattern")).unwrap();
        std::fs::remove_file(above).unwrap();
    }
    assert_eq!(cell.fill(&mut mem), 0, "no record above the last start");
}

#[test]
fn fill_and_check_refuse_a_warm_or_cold_open_with_no_ready_record() {
    let _quiet = super::binding::spawn_quiet();
    for cold in [false, true] {
        let cell = Cell::beside(if cold { Opened::Cold } else { Opened::Warm });
        std::fs::remove_file(cell.dir().join("cell-ready.1")).unwrap();
        let mut mem = Mem::new();
        assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "cold {cold}");
        for written in [LEDGER, "cell-pattern"] {
            assert!(!cell.dir().join(written).exists(), "cold {cold}: {written}");
        }
        cell.pattern_published();
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0), "cold {cold}");
        assert!(!cell.dir().join(LEDGER).exists(), "cold {cold}");
    }
    let warm = Cell::beside(Opened::Warm);
    assert_eq!(warm.fill(&mut Mem::new()), 0, "a ready record stands");
    let refused = Cell::beside(Opened::Refused);
    assert!(!refused.dir().join("cell-ready.1").exists());
    let (exit, out) = refused.check(&seen("b1", true), None);
    assert_eq!(exit, 0, "{out}");
    assert_eq!(tagged(&out, "RESULT").unwrap()["open"], "refused");
}

#[test]
fn a_took_record_that_stays_keeps_the_custody_mark() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    super::measure::mark(dir, BOOT).unwrap();
    std::fs::create_dir(dir.join(record_name("took", 1))).unwrap();
    assert!(!mark_cleared(dir, 1, Some(BOOT.to_owned())));
    assert!(custody_held(dir, BOOT));
}

#[test]
fn the_owner_s_tenure_records_the_digest_its_input_check_hashed() {
    let source = include_str!("commands.rs");
    let body = |name: &str| {
        let from = &source[source.find(name).unwrap()..];
        &from[..from.find("\n}\n").unwrap()]
    };
    let tenure = body("\nfn tenure(");
    assert!(
        tenure.contains("announced_row(base, ordinal, row, workload_sha256)"),
        "{tenure}"
    );
    let written = tenure.matches("readied(").count() + tenure.matches("ready_name(").count();
    assert_eq!(written, 0, "{tenure}");
    let served = body("\nfn served(");
    assert!(
        served.contains("tenure(exercise, (ordinal, lock), loaded, shape, binder)"),
        "{served}"
    );
    assert!(super::exercise::USAGE.contains("refuse a file of another digest"));
}

#[test]
fn start_locks_the_state_directory_it_opened() {
    let source = include_str!("commands.rs");
    let launched = &source[source.find("\npub(crate) fn launched(").unwrap()..];
    let launched = &launched[..launched.find("\n}\n").unwrap()];
    for open in ["state_held(", "OpenOptions", "File::open("] {
        assert!(!launched.contains(open), "{open}: {launched}");
    }
    let made = launched
        .find("let launch = match launch_of(held) {")
        .unwrap();
    let locked = launched
        .find("let cycle = match lifecycle(&within(held)) {")
        .unwrap();
    let roomy = launched
        .find("let cycle = match idle_with_room(cycle, units, base) {")
        .unwrap();
    let admitted = launched.find("admitted_start(base, owner,").unwrap();
    assert!(
        made < locked && locked < roomy && roomy < admitted,
        "{launched}"
    );
    assert_eq!(launched.matches("lifecycle(").count(), 1, "{launched}");
    assert!(!launched.contains("settled("), "{launched}");
    let pinned = concat!(
        "    let launched = Base {\n",
        "        state: pinned(held),\n",
        "        launch: Some(launch),\n",
        "        ..base.clone()\n",
        "    };\n",
        "    let (base, dir) = (&launched, launched.state.as_path());\n",
    );
    let rebound = launched
        .find(pinned)
        .expect("the base of the held directory");
    assert!(made < rebound && rebound < locked, "{launched}");
    let handed = "let base = &exercise.base;";
    let stated = launched.find(handed).expect("the base start_by handed");
    assert!(stated < made, "{launched}");
    assert_eq!(launched.matches("exercise.base").count(), 1, "{launched}");
    let start_by = &source[source.find("\npub(crate) fn start_by<").unwrap()..];
    let start_by = &start_by[..start_by.find("\n}\n").unwrap()];
    assert_eq!(start_by.matches("state_held(").count(), 1, "{start_by}");
    let start_of = &source[source.find("\npub(crate) fn start_of(").unwrap()..];
    let start_of = &start_of[..start_of.find("\n}\n").unwrap()];
    assert!(!start_of.contains("state_held("), "{start_of}");
}

#[test]
fn stop_behind_a_tenure_record_of_other_text_ends_the_unit_releases_and_exits_1() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    identified(&scratch.anchored());
    started(&scratch.anchored(), 1);
    let open = open_record(&base, 1, &opened(Opened::Warm));
    state::publish(
        &scratch.anchored(),
        &record_name("open", 1),
        open.as_bytes(),
    )
    .unwrap();
    let end = end_record(&base, 1, Ended::Clean);
    state::publish(&scratch.anchored(), &record_name("end", 1), end.as_bytes()).unwrap();
    for (text, refused, exit) in [("1\n", true, 1), ("", true, 1)] {
        std::fs::write(dir.join(record_name("tenure", 1)), text).unwrap();
        let mut units = Fake {
            live: vec![UNIT.to_owned()],
            stopped: Vec::new(),
            lingering: 0,
        };
        let mut released = Vec::new();
        let release = |serial: &str, _| {
            released.push(serial.to_owned());
            (true, None)
        };
        let got = stop_run(
            &base,
            &directory_held(&base.state),
            &mut units,
            &mut counting(),
            || Ok(release),
            (Some(BOOT), false),
        );
        assert_eq!((got, refused), (exit, true), "{text:?}");
        assert_eq!(units.stopped, [UNIT], "{text:?}");
        assert_eq!(released, ["vol-held"], "{text:?}");
    }
    let refused_open = open_record(&base, 1, &opened(Opened::Refused));
    state::publish(
        &scratch.anchored(),
        &record_name("open", 1),
        refused_open.as_bytes(),
    )
    .unwrap();
    std::fs::remove_file(dir.join(record_name("tenure", 1))).unwrap();
    let mut units = Fake {
        live: Vec::new(),
        stopped: Vec::new(),
        lingering: 0,
    };
    let mut released = 0;
    let release = |_: &str, _| {
        released += 1;
        (true, None)
    };
    let got = stop_run(
        &base,
        &directory_held(&base.state),
        &mut units,
        &mut counting(),
        || Ok(release),
        (Some(BOOT), false),
    );
    assert_eq!((got, released), (1, 1), "a clean end beside a refused open");
}

#[test]
fn the_peer_reader_refuses_a_foreign_header_ahead_of_the_rows_behind_it() {
    let mut cell = Cell::new(Opened::Warm);
    succeeding(&mut cell, &Header::new("other-run", 4, SEED, KEYS), &[]);
    let (_, ledger) = cell.exercise.peer.clone().unwrap();
    let mut bytes = std::fs::read(&ledger).unwrap();
    bytes.extend_from_slice(&[0xff, 0xfe, b'\n']);
    std::fs::write(&ledger, &bytes).unwrap();
    let refused = peer(&cell.exercise).unwrap_err();
    assert!(refused.contains("its header must name"), "{refused}");
    let own = Header::new("made-run-1", 4, SEED, KEYS);
    let header = format!("{}\n", serde_json::json!(own));
    let mut bytes = header.into_bytes();
    bytes.extend_from_slice(&[0xff, 0xfe, b'\n']);
    std::fs::write(&ledger, &bytes).unwrap();
    assert_eq!(
        peer(&cell.exercise).unwrap_err(),
        "KESTRIKE_CELL_PEER_LEDGER is unreadable"
    );
    std::fs::write(&ledger, vec![b'x'; state::TEXT_LIMIT + 2]).unwrap();
    let refused = peer(&cell.exercise).unwrap_err();
    assert!(refused.contains("past a row's bound"), "{refused}");
    let (bad, ahead) = behind_a_bad_row(&own);
    std::fs::write(&ledger, &bad).unwrap();
    let before = thread_reads();
    let refused = peer(&cell.exercise).unwrap_err();
    let taken = thread_reads() - before;
    assert!(refused.contains("the ledger's line 0"), "{refused}");
    let most = (ahead + 8 * 1024 + 64 * 1024) as u64;
    assert!(taken <= most, "{taken} bytes read of {}", bad.len());
    assert!(
        taken >= ahead as u64,
        "{taken} bytes read, the meter missed the rows"
    );

    let read = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = |bytes: Vec<u8>| {
        read.set(0);
        let rows = Metered(std::io::Cursor::new(bytes), read.clone());
        std::io::BufReader::with_capacity(64, rows)
    };
    let foreign = format!(
        "{}\n",
        serde_json::json!(Header::new("other-run", 4, SEED, KEYS))
    );
    let mut long = foreign.clone().into_bytes();
    long.resize(long.len() + (1 << 20), b'x');
    let refused = peer_rows(counted(long), &own).unwrap_err();
    assert!(refused.contains("its header must name"), "{refused}");
    assert!(
        read.get() <= foreign.len() + 64,
        "{} bytes read",
        read.get()
    );
    let unended = vec![b'x'; 4 * state::TEXT_LIMIT];
    let refused = peer_rows(counted(unended), &own).unwrap_err();
    assert!(refused.contains("past a row's bound"), "{refused}");
    let most = state::TEXT_LIMIT + 1 + 64;
    assert!(read.get() <= most, "{} bytes read", read.get());
}

#[test]
fn the_peer_reader_refuses_a_bad_row_behind_a_valid_header_within_two_rows_and_its_buffer() {
    let own = Header::new("made-run-1", 4, SEED, KEYS);
    let (bytes, ahead) = behind_a_bad_row(&own);
    let read = std::rc::Rc::new(std::cell::Cell::new(0));
    let rows = Metered(std::io::Cursor::new(bytes), read.clone());
    let refused = peer_rows(std::io::BufReader::with_capacity(64, rows), &own).unwrap_err();
    assert!(refused.contains("the ledger's line 0"), "{refused}");
    assert!(refused.contains("its header must name"), "{refused}");
    assert!(read.get() <= ahead + 64, "{} bytes read", read.get());
}

#[test]
fn the_peer_reader_retries_an_interrupted_read_and_reports_any_other_as_unreadable() {
    let own = Header::new("made-run-1", 4, SEED, KEYS);
    let header = format!("{}\n", serde_json::json!(own));
    let read = |kind| {
        let rows = Faulty {
            rows: header.as_bytes(),
            reads: 0,
            kind: Some(kind),
        };
        peer_rows(std::io::BufReader::with_capacity(16, rows), &own)
    };
    let retried = read(std::io::ErrorKind::Interrupted).unwrap();
    assert_eq!((retried.header, retried.lines.len()), (own.clone(), 0));
    assert_eq!(
        read(std::io::ErrorKind::PermissionDenied).unwrap_err(),
        "KESTRIKE_CELL_PEER_LEDGER is unreadable"
    );
}

#[test]
fn the_peer_reader_holds_each_row_to_the_text_limit_and_drops_a_tail_that_parses_as_a_row() {
    let own = Header::new("made-run-1", 4, SEED, KEYS);
    let head = format!("{}\n", serde_json::json!(own));
    let row = format!("\"seq\":0,\"op\":\"fill\",\"key\":3,\"version\":1,\"session\":{PEER}}}\n");
    let padded = |row: &str, len: usize| format!("{{{}{row}", " ".repeat(len - row.len() - 1));
    let at = format!("{head}{}", padded(&row, state::TEXT_LIMIT));
    assert_eq!(at.len(), head.len() + state::TEXT_LIMIT);
    assert_eq!(peer_rows(at.as_bytes(), &own).unwrap().lines.len(), 1);
    let past = format!("{head}{}", padded(&row, state::TEXT_LIMIT + 1));
    let refused = peer_rows(past.as_bytes(), &own).unwrap_err();
    assert!(
        refused.contains("the ledger's line 0 is past a row's bound"),
        "{refused}"
    );

    let wide = padded(&head[1..], state::TEXT_LIMIT);
    let admitted = peer_rows(wide.as_bytes(), &own).unwrap();
    assert_eq!((admitted.header, admitted.lines.len()), (own.clone(), 0));
    let wider = padded(&head[1..], state::TEXT_LIMIT + 1);
    let refused = peer_rows(wider.as_bytes(), &own).unwrap_err();
    assert!(
        refused.contains("the ledger's header row is past a row's bound"),
        "{refused}"
    );

    let next = row.replace("\"seq\":0", "\"seq\":1");
    let torn = format!("{head}{{{row}{{{}", next.trim_end());
    let whole = format!("{torn}\n");
    assert_eq!(peer_rows(whole.as_bytes(), &own).unwrap().lines.len(), 2);
    assert_eq!(
        peer_rows(torn.as_bytes(), &own).unwrap().lines.len(),
        1,
        "a row with no line feed is a tail"
    );
}

struct Filled<'a> {
    head: &'a [u8],
    rest: u64,
}

impl std::io::Read for Filled<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let block = std::io::BufRead::fill_buf(self)?;
        let len = block.len().min(buffer.len());
        buffer[..len].copy_from_slice(&block[..len]);
        std::io::BufRead::consume(self, len);
        Ok(len)
    }
}

impl std::io::BufRead for Filled<'_> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        static FILL: [u8; 65536] = [b'x'; 65536];
        if !self.head.is_empty() {
            return Ok(self.head);
        }
        let len = self.rest.min(FILL.len() as u64) as usize;
        Ok(&FILL[..len])
    }

    fn consume(&mut self, amount: usize) {
        if self.head.is_empty() {
            self.rest -= amount as u64;
        } else {
            self.head = &self.head[amount..];
        }
    }
}

#[test]
fn the_peer_reader_admits_a_ledger_of_the_ledgers_size_and_refuses_one_byte_more() {
    let own = Header::new("made-run-1", 4, SEED, KEYS);
    let head = format!("{}\n", serde_json::json!(own));
    let read = |rest: u64| {
        let rows = Filled {
            head: head.as_bytes(),
            rest,
        };
        peer_rows(rows, &own)
    };
    let room = super::ledger::MAX_LEDGER - head.len() as u64;
    let admitted = read(room).unwrap();
    assert_eq!((admitted.header, admitted.lines.len()), (own.clone(), 0));
    assert_eq!(
        read(room + 1).unwrap_err(),
        "KESTRIKE_CELL_PEER_LEDGER is unreadable"
    );
}

const PEER: u64 = (5 << 32) + 2;

fn succeeding(cell: &mut Cell, header: &Header, fills: &[(u64, u64)]) {
    let root = cell.exercise.workload.parent().unwrap().to_owned();
    let (open_dir, ledger_dir) = (root.join("peer-open"), root.join("peer-ledger"));
    std::fs::create_dir(&open_dir).unwrap();
    std::fs::create_dir(&ledger_dir).unwrap();
    peer_open(&cell.held_at(&open_dir), &cell.exercise.base, PEER);
    let mut book = Book::create(&ledger_dir, header).unwrap();
    for &(key, version) in fills {
        book.append(Op::Fill, key, version, PEER).unwrap();
    }
    cell.exercise.event = Event::Successor;
    cell.exercise.peer = Some((open_dir.join("open"), ledger_dir.join(LEDGER)));
}

fn peer_open(dir: &Path, base: &super::inputs::Base, session: u64) {
    let record = OpenRecord {
        generation: Some(session >> 32),
        session: Some(session),
        ..opened(Opened::Warm)
    };
    let line = open_record(base, 1, &record);
    state::publish(dir, "open", line.as_bytes()).unwrap();
}

#[test]
fn fill_and_check_refuse_a_consistent_peer_of_another_run_or_cycle_than_the_cell_s() {
    for (run, cycle) in [("other-run", 4), ("made-run-1", 9)] {
        let header = Header::new(run, cycle, SEED, KEYS);
        let mut cell = Cell::new(Opened::Warm);
        succeeding(&mut cell, &header, &[(0, 1)]);
        let (open, _) = cell.exercise.peer.clone().unwrap();
        let mut theirs = cell.exercise.base.clone();
        (theirs.run, theirs.cycle) = (run.to_owned(), cycle);
        peer_open(&cell.held_at(open.parent().unwrap()), &theirs, PEER);
        assert!(peer(&cell.exercise).is_ok(), "{header:?}");
        let mut mem = Mem::new();
        assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "{header:?}");
        for written in [LEDGER, "cell-pattern"] {
            assert!(!cell.dir().join(written).exists(), "{header:?}: {written}");
        }
        let workload = cell.exercise.snapshot().unwrap();
        let (record, _) = patterned(&cell.exercise, &workload).unwrap();
        state::publish(&cell.held(), "cell-pattern", record.as_bytes()).unwrap();
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0), "{header:?}");
        assert_eq!(cell.connects.get(), 0, "{header:?}: no connect");
        assert!(!cell.dir().join(LEDGER).exists(), "{header:?}");
        let standing = state::read(cell.dir(), "cell-pattern").unwrap();
        assert_eq!(standing, Some(record), "{header:?}: the pattern record");
    }
    let usage: Vec<&str> = super::exercise::USAGE.split_whitespace().collect();
    let stated = "fill and check refuse a peer whose open record names another run or cycle than this cell's open record;";
    assert!(usage.join(" ").contains(stated), "the usage's peer lines");
}

/// `check` validates the peer pair before creating the local ledger. A run mismatch or an out-of-pattern fill yields exit 2 and empty output. After a successful local fill with a matching pair, `check` reports `reason_code` `check:6`.
#[test]
fn a_refused_peer_pair_exits_2_before_the_local_ledger_and_a_matched_pair_reads_check_6() {
    let matched = Header::new("made-run-1", 4, SEED, KEYS);
    let foreign = Header::new("other-run", 4, SEED, KEYS);
    for (header, fills) in [(&foreign, &[][..]), (&matched, &[(5, 1)][..])] {
        let mut cell = Cell::new(Opened::Warm);
        succeeding(&mut cell, header, fills);
        let mut mem = Mem::new();
        assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "{header:?}");
        for written in [LEDGER, "cell-pattern"] {
            assert!(!cell.dir().join(written).exists(), "{header:?}: {written}");
        }
        cell.pattern_published();
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0), "{header:?}");
        assert!(!cell.dir().join(LEDGER).exists(), "{header:?}");
    }
    let mut cell = Cell::new(Opened::Warm);
    succeeding(&mut cell, &matched, &[(0, 1)]);
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");
    assert_eq!(tagged(&out, "RESULT").unwrap()["reason_code"], "check:6");
}

#[test]
fn check_over_a_local_ledger_line_off_the_pattern_exits_1_with_no_request_and_no_output() {
    let cell = Cell::new(Opened::Warm);
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    let (_, mut book) = Book::open(cell.dir(), &cell.exercise.header())
        .unwrap()
        .unwrap();
    book.append(Op::Invalidate, 0, 1, OWN).unwrap();
    drop(book);
    let asked = mem.asked;
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, out.as_str(), mem.asked), (1, "", asked));

    let ledger = cell.dir().join(LEDGER);
    let whole = std::fs::read_to_string(&ledger).unwrap();
    let (rows, last) = whole.trim_end().rsplit_once('\n').unwrap();
    let own = format!("\"session\":{OWN}");
    assert!(last.contains(&own), "{last}");
    for (session, what) in [
        (FORMER, "a falling session"),
        (4 << 32, "no tenure's session"),
    ] {
        let turned = last.replace(&own, &format!("\"session\":{session}"));
        std::fs::write(&ledger, format!("{rows}\n{turned}\n")).unwrap();
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", asked), "{what}");
    }
}

/// `peer` validates the ledger against the open record's run and cycle. It reads through the final line feed even when the ledger exceeds `state::TEXT_LIMIT`, and names `KESTRIKE_CELL_PEER_OPEN` for an absent open record.
#[test]
fn the_peer_reader_takes_the_cycle_of_the_peer_open_record_and_reads_a_long_ledger() {
    let mut cell = Cell::new(Opened::Warm);
    succeeding(&mut cell, &Header::new("made-run-1", 4, SEED, KEYS), &[]);
    let (open, _) = cell.exercise.peer.clone().unwrap();
    let mut other = cell.exercise.base.clone();
    other.cycle = 9;
    peer_open(&cell.held_at(open.parent().unwrap()), &other, PEER);
    let refused = peer(&cell.exercise).unwrap_err();
    assert!(
        refused.starts_with("KESTRIKE_CELL_PEER_LEDGER: "),
        "{refused}"
    );
    let header = Header::new("made-run-1", 9, SEED, KEYS);
    let mut text = format!("{}\n", serde_json::json!(header)).into_bytes();
    let rows = 16_000;
    for seq in 0..rows {
        let line = super::ledger::Line {
            seq,
            op: Op::Fill,
            key: seq % KEYS,
            version: 1,
            session: PEER,
        };
        text.extend(format!("{}\n", serde_json::json!(line)).bytes());
    }
    text.extend([b'{', 0xff, 0xfe]);
    assert!(text.len() > state::TEXT_LIMIT);
    let (_, ledger_path) = cell.exercise.peer.clone().unwrap();
    std::fs::write(&ledger_path, &text).unwrap();
    let (opening, ledger) = peer(&cell.exercise).unwrap().unwrap();
    assert_eq!(
        (opening.cycle, ledger.header, ledger.lines.len()),
        (9, header, rows as usize)
    );
    cell.exercise.peer.as_mut().unwrap().0 = ledger_path.with_file_name("absent");
    assert_eq!(
        peer(&cell.exercise).map(drop),
        Err("KESTRIKE_CELL_PEER_OPEN is unreadable".to_owned())
    );
}

#[test]
fn start_reads_opened_only_for_a_warm_or_cold_open_whose_line_it_printed() {
    let scratch = Scratch::new();
    let base = base(scratch.path());
    let cold = opened(Opened::Cold);
    let stands = |record: &OpenRecord| {
        let line = open_record(&base, 1, record);
        Ok(Some((Opening::parse(&line).unwrap(), line)))
    };
    for (record, accepted) in [
        (opened(Opened::Warm), Ok(())),
        (cold, Ok(())),
        (opened(Opened::Refused), Err(None)),
    ] {
        let mut out = Vec::new();
        assert_eq!(opened_by(stands(&record), &mut out), accepted);
        let line = open_record(&base, 1, &record);
        assert_eq!(String::from_utf8(out).unwrap(), format!("\nOPEN {line}"));
        let mut full: &mut [u8] = &mut [];
        let unwritten = Err(Some("standard output: WriteZero".to_owned()));
        assert_eq!(opened_by(stands(&record), &mut full), unwritten);
    }
    let mut out = Vec::new();
    let ended = Err(Some("the unit ended with no open record".to_owned()));
    assert_eq!(opened_by(Ok(None), &mut out), ended);
    let late = "the open record did not stand inside the limit".to_owned();
    assert_eq!(opened_by(Err(late.clone()), &mut out), Err(Some(late)));
    assert!(out.is_empty());
}

#[test]
fn a_refused_open_has_no_failure_reason_and_start_exits_1() {
    let mut out = Vec::new();
    let mut released = 0;
    let failure = submit_open_for_case(Opened::Refused, &mut out, |_| {
        released += 1;
        true
    });
    let out = String::from_utf8(out).unwrap();
    let [line] = open_lines(&out)[..] else {
        panic!("one OPEN line: {out}");
    };
    assert_eq!(
        Opening::parse(&format!("{line}\n")).unwrap().open,
        Opened::Refused
    );
    assert_eq!(released, 1);
    assert_eq!(failure, Err(Vec::new()));
    assert_eq!(
        exit_told(failure),
        1,
        "a refusal with no reasons is still a failure"
    );
    assert_eq!(exit_told(Ok(())), 0);
}

fn submit_open_for_case(
    open: Opened,
    out: &mut impl std::io::Write,
    release: impl FnOnce(u64) -> bool,
) -> Result<(), Vec<String>> {
    use super::binding::{Binder, Host, INSTANCE};
    use super::commands::submitted;
    let scratch = Scratch::new();
    let state = scratch.path();
    let base = base(state);
    let host = Host::rooted(&state.join("host"), INSTANCE, BOOT);
    let binder = Binder::new(host, state.to_owned());
    let vars = vars(state);
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let digest = loaded_digest();
    started(&scratch.anchored(), 1);
    if open != Opened::Refused {
        readied(&base, 1, &digest).unwrap();
    }
    let line = open_record(&base, 1, &opened(open));
    state::publish(
        &scratch.anchored(),
        &record_name("open", 1),
        line.as_bytes(),
    )
    .unwrap();
    let mut units = Recording::new(&|| Ok(()));
    let now = std::cell::Cell::new(0);
    let result = submitted(
        &var,
        &binder,
        (&base, 1, EXECUTABLE, &digest),
        &mut units,
        &|| stepped(&now),
        |open| opened_by(open, out),
        release,
    );
    assert_eq!(units.ran.len(), 1);
    assert_eq!(units.stopped, [LAUNCHED]);
    result
}

#[test]
fn start_reads_each_value_it_passes_to_its_unit_once_and_each_later_reader_gets_that_reading() {
    use super::commands::{passable, passed_once, unit_env};
    let asked = std::cell::RefCell::new(HashMap::<String, u32>::new());
    let changing = |name: &str| -> Option<std::ffi::OsString> {
        let mut asked = asked.borrow_mut();
        let count = asked.entry(name.to_owned()).or_insert(0);
        *count += 1;
        match (name, *count) {
            ("KESTRIKE_CELL_SEED", _) => None,
            ("KESTRIKE_CELL_PEER", count) => Some(format!("peer-{count}").into()),
            (_, 1) => Some("first".into()),
            _ => Some("later\u{fdd0}".into()),
        }
    };
    let once = passed_once(&changing);
    let var: super::commands::Var<'_> = &once;
    let (checked, submitted) = (unit_env(var, 1, "digest"), unit_env(var, 1, "digest"));
    assert_eq!(passable(&checked), Ok(()));
    assert_eq!(checked, submitted, "the second reader's values");
    let cell: Vec<&str> = (checked.iter())
        .filter(|(_, value)| value == "first")
        .map(|(name, _)| name.as_str())
        .collect();
    let names = [
        "KESTRIKE_CELL_RUN",
        "KESTRIKE_CELL_CYCLE",
        "KESTRIKE_CELL_DEVICE",
        "KESTRIKE_CELL_BYTES",
        "KESTRIKE_CELL_STATE",
        "KESTRIKE_CELL_LIMIT_S",
        "KESTRIKE_CELL_WC_MANIFEST",
        "KESTRIKE_CELL_WORKLOAD",
        "KESTRIKE_CELL_KEYS",
    ];
    assert_eq!(
        cell, names,
        "each set value start passes, at its first reading"
    );
    assert_eq!(checked.len(), names.len() + 2, "{checked:?}");
    let peer = [var("KESTRIKE_CELL_PEER"), var("KESTRIKE_CELL_PEER")];
    assert_eq!(peer, [Some("peer-1".into()), Some("peer-2".into())]);
    let counted = asked.borrow().clone();
    let once_each = (names.iter().chain(&["KESTRIKE_CELL_SEED"])).all(|name| counted[*name] == 1);
    assert!(
        once_each,
        "the provider is asked once for each value: {counted:?}"
    );
    let unwrapped = unit_env(&changing, 1, "digest");
    assert!(
        passable(&unwrapped).is_err(),
        "premise: a second reading differs"
    );
}

#[test]
fn a_unit_is_submitted_only_with_values_that_pass_the_check_as_the_submission_reads_them() {
    use super::binding::{Binder, Host, INSTANCE};
    use super::commands::submitted;
    let rows = [
        ("made-run-1", None),
        (
            "made\u{fdd0}run",
            Some("KESTRIKE_CELL_RUN: a value with no Unicode noncharacter"),
        ),
        (
            "made\rrun",
            Some("KESTRIKE_CELL_RUN: a value with no control character"),
        ),
    ];
    for (run, refusal) in rows {
        let scratch = Scratch::new();
        let state = scratch.path();
        let base = base(state);
        let host = Host::rooted(&state.join("host"), INSTANCE, BOOT);
        let binder = Binder::new(host, state.to_owned());
        let mut vars = vars(state);
        vars.insert("KESTRIKE_CELL_RUN".to_owned(), run.to_owned());
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let digest = loaded_digest();
        started(&scratch.anchored(), 1);
        let mut units = Recording::new(&|| Ok(()));
        let (now, released) = (std::cell::Cell::new(0), std::cell::Cell::new(0_u32));
        let result = submitted(
            &var,
            &binder,
            (&base, 1, EXECUTABLE, &digest),
            &mut units,
            &|| stepped(&now),
            |open| opened_by(open, &mut Vec::new()),
            |_| {
                released.set(released.get() + 1);
                true
            },
        );
        let reasons = result.unwrap_err();
        let found = (units.ran.len(), reasons.first().map(String::as_str));
        let expected = match refusal {
            Some(refusal) => (0, Some(refusal)),
            None => (1, Some("the unit ended with no open record")),
        };
        assert_eq!(
            found, expected,
            "(the units submitted, the first reason), {run:?}"
        );
        assert_eq!(released.get(), 1, "the unwind's release, {run:?}");
    }
}

const STALLED_OPEN_WRITE: &str = "KESTRIKE_CELL_CASE_STALLED_OPEN_WRITE";

#[test]
fn a_failed_open_write_unwinds_before_reporting_the_failure() {
    if let Some(root) = stalled_child_root(STALLED_OPEN_WRITE) {
        return failed_open_write_child(&root);
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_failed_open_write_unwinds_before_reporting_the_failure",
    );
    let scratch = Scratch::new();
    let root = scratch.path();
    let (err, ended) = stalled(case, (STALLED_OPEN_WRITE, root), || {
        std::fs::metadata(root.join("unwound")).map(drop)
    });
    assert!(ended.success(), "{ended}");
    assert_eq!(err, "cell: standard output: WriteZero\n");
    assert_eq!(std::fs::read_to_string(root.join("ended")).unwrap(), "1");
}

fn failed_open_write_child(root: &Path) {
    super::owner_tests::put(&root.join("held"), b"").unwrap();
    let mut full: &mut [u8] = &mut [];
    let mut released = 0;
    let failure = submit_open_for_case(Opened::Warm, &mut full, |_| {
        released += 1;
        true
    });
    assert_eq!(failure, Err(vec!["standard output: WriteZero".to_owned()]));
    assert_eq!(released, 1);
    super::owner_tests::put(&root.join("unwound"), b"").unwrap();
    let exit = exit_told(failure);
    super::owner_tests::put(&root.join("ended"), exit.to_string().as_bytes()).unwrap();
}

#[test]
fn the_owner_exits_with_its_end_records_status_and_1_where_the_record_does_not_publish() {
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    tenured(&scratch.anchored(), &base, 1);
    assert_eq!(end_published(&base, 1, Ended::Clean), 0);
    assert_eq!(end_status(dir, 1, &base), Ok(Some(0)));
    assert_eq!(end_published(&base, 2, Ended::Failed), 1);
    assert_eq!(end_status(dir, 2, &base), Ok(Some(1)));
    for (ordinal, ended) in [(1, Ended::Clean), (2, Ended::Failed)] {
        let held = std::fs::read_to_string(dir.join(record_name("end", ordinal))).unwrap();
        assert_eq!(held, end_record(&base, ordinal, ended), "{ended:?}");
    }
    std::fs::create_dir(dir.join(record_name("end", 3))).unwrap();
    tenured(&scratch.anchored(), &base, 3);
    assert_eq!(
        end_published(&base, 3, Ended::Clean),
        1,
        "an unpublished record"
    );
    let end = dir.join(record_name("end", 4));
    std::fs::write(&end, b"another writer\n").unwrap();
    assert_eq!(end_published(&base, 4, Ended::Failed), 1);
    assert_eq!(std::fs::read(end).unwrap(), b"another writer\n");
}

const FORMER: u64 = (2 << 32) + 2;

/// `preceded` sets up the peer as a former owner with session `FORMER`.
fn preceded(cell: &mut Cell) -> u64 {
    let header = Header::new("made-run-1", 4, SEED, KEYS);
    succeeding(cell, &header, &[]);
    let (open, ledger) = cell.exercise.peer.clone().unwrap();
    peer_open(
        &cell.held_at(open.parent().unwrap()),
        &cell.exercise.base,
        FORMER,
    );
    let (_, mut book) = Book::open(ledger.parent().unwrap(), &header)
        .unwrap()
        .unwrap();
    let (pattern, _) = cell.exercise.loaded().unwrap();
    for act in pattern.steps() {
        book.append(act.op, act.key, act.version, FORMER).unwrap();
    }
    pattern.steps().map(|act| act.version).max().unwrap()
}

#[test]
fn fill_and_check_as_the_successor_of_a_former_peer_write_and_read_above_its_versions() {
    let mut cell = Cell::new(Opened::Warm);
    let highest = preceded(&mut cell);
    let (own, _) = cell.exercise.loaded().unwrap();
    let based = own.starting_at(highest + 1).unwrap();
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    let (ledger, book) = Book::open(cell.dir(), &cell.exercise.header())
        .unwrap()
        .unwrap();
    drop(book);
    let written: Vec<_> = (ledger.lines.iter())
        .map(|line| (line.op, line.key, line.version))
        .collect();
    let acts: Vec<_> = (based.steps())
        .map(|act| (act.op, act.key, act.version))
        .collect();
    assert_eq!(written, acts, "the pattern based above the former's");
    assert!(written.iter().all(|&(_, _, version)| version > highest));
    let asked = mem.asked;
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");
    let keys = usize::try_from(KEYS).unwrap();
    assert_eq!(mem.asked - asked, keys, "check reads each key");
    assert_eq!(tagged(&out, "RESULT").unwrap()["reason_code"], "check:6");
}

const MATRIX_PARENT_STEP: &str = "state/../state";

fn socket_room(root: &Path, step: &str) -> Result<(), String> {
    let socket = root.join(step).join(SOCKET);
    std::os::unix::net::SocketAddr::from_pathname(&socket)
        .map(drop)
        .map_err(|why| format!("owner socket {}: {why}", socket.display()))
}

fn matrix_socket_room(root: &Path) -> Result<(), String> {
    socket_room(root, MATRIX_PARENT_STEP)
}

fn state_socket_room(root: &Path) -> Result<(), String> {
    socket_room(root, "state")
}

fn scratch_admitted(root: &Path) -> Result<(), String> {
    chained(root)?;
    matrix_socket_room(root)
}

fn chained(root: &Path) -> Result<(), String> {
    if !root.is_absolute() {
        return Err(format!("state path {} must be absolute", root.display()));
    }
    ruled_by(&base(root), euid())
}

pub(super) fn private_scratch() -> Scratch {
    private_scratch_from(made(Scratch::new))
}

type Base<'b> = (&'b str, &'b dyn Fn() -> Result<std::path::PathBuf, String>);

fn private_scratch_from(candidate: Result<Scratch, String>) -> Scratch {
    let executable = std::env::current_exe().unwrap();
    let beside = || Ok(executable.parent().unwrap().to_owned());
    let home = || home_base(std::env::var_os("HOME").map(std::path::PathBuf::from));
    let later: [Base<'_>; 2] = [("beside executable", &beside), ("under home", &home)];
    let selected = selected(candidate, &later);
    selected.unwrap_or_else(|why| panic!("no usable scratch directory: {why}"))
}

fn made(make: impl FnOnce() -> Scratch) -> Result<Scratch, String> {
    let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(make));
    made.map_err(|panic| match panic.downcast::<String>() {
        Ok(why) => *why,
        Err(_) => "the root could not be made".to_owned(),
    })
}

fn selected(first: Result<Scratch, String>, later: &[Base<'_>]) -> Result<Scratch, String> {
    let mut refused = match first.and_then(admitted) {
        Ok(scratch) => return Ok(scratch),
        Err(why) => vec![format!("temporary {why}")],
    };
    for (label, base) in later {
        let candidate = base().and_then(|base| made(|| Scratch::under(&base)));
        match candidate.and_then(admitted) {
            Ok(scratch) => return Ok(scratch),
            Err(why) => refused.push(format!("{label} {why}")),
        }
    }
    Err(refused.join("; "))
}

#[test]
fn a_base_whose_root_cannot_be_made_is_refused_and_the_next_base_is_tried() {
    let scratch = private_scratch();
    let closed = scratch.path().join("closed");
    let open = scratch.path().parent().unwrap().to_owned();
    super::owner_tests::private(&closed);
    let moded = |mode| std::fs::set_permissions(&closed, Permissions::from_mode(mode)).unwrap();
    moded(0o500);
    if std::fs::create_dir(closed.join("probe")).is_ok() {
        moded(0o700);
        eprintln!("skipped: a base without room for a root: its user makes entries at mode 0500");
        return;
    }
    let (first, second) = (|| Ok(closed.clone()), || Ok(open.clone()));
    let taken = selected(made(|| Scratch::under(&closed)), &[("first", &first)]);
    let unmade = taken.err().expect("no base takes a root");
    let both = unmade
        .split("; ")
        .map(|why| why.starts_with("temporary create "));
    assert_eq!(both.collect::<Vec<_>>(), [true, false], "{unmade}");
    assert!(unmade.contains("; first create "), "{unmade}");
    let later: [Base<'_>; 2] = [("first", &first), ("second", &second)];
    let taken = selected(made(|| Scratch::under(&closed)), &later);
    moded(0o700);
    let taken = taken.expect("the second base takes the root");
    assert_eq!(taken.path().parent(), Some(open.as_path()));
}

fn home_base(home: Option<std::path::PathBuf>) -> Result<std::path::PathBuf, String> {
    home_base_by(home, &tmp_made)
}

fn tmp_made(tmp: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new().mode(0o700).create(tmp)
}

/// `home_base_by` opens `HOME` once and reads and creates `.tmp` through that descriptor. `make` receives the
/// descriptor-relative path of `.tmp` and runs only when `.tmp` is absent and `HOME` passes the private-chain rule.
///
/// # Errors
///
/// `home_base_by` returns an error when `.tmp` is a symbolic link, is not a directory, has the device and inode of
/// `HOME`, or has the set-group-ID bit, and when `HOME` resolves to another directory after those reads. A root
/// created under a set-group-ID `.tmp` inherits the bit.
fn home_base_by(
    home: Option<std::path::PathBuf>,
    make: &dyn Fn(&Path) -> std::io::Result<()>,
) -> Result<std::path::PathBuf, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let home = home.filter(|home| home.is_absolute());
    let home = home.ok_or("HOME names no absolute directory")?;
    let unread = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
    let mut held = std::fs::OpenOptions::new();
    let held = held.read(true).custom_flags(libc::O_PATH).open(&home);
    let held = held.map_err(|error| unread(&home, error))?;
    let own = held.metadata().map_err(|error| unread(&home, error))?;
    if !own.is_dir() {
        return Err(format!("{} is no directory", home.display()));
    }
    let base = home.join(".tmp");
    let through = within(&held).join(".tmp");
    let read = || match std::fs::symlink_metadata(&through) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(format!("{} is a symbolic link", base.display()))
        }
        Ok(meta) if !meta.is_dir() => Err(format!("{} is no directory", base.display())),
        Ok(meta) => Ok(Some(meta)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(unread(&base, error)),
    };
    let ruled = |path: &Path| {
        let shared = super::binding::private_state_dir(path, euid());
        shared.map_err(|shared| {
            let (base, shared) = (base.display(), shared.display());
            format!("{base}: the private-chain rule refuses {shared}")
        })
    };
    if read()?.is_none() {
        ruled(&home)?;
        if own.mode() & 0o2000 != 0 {
            return Err(format!("{} has the set-group-ID bit", home.display()));
        }
        match make(&through) {
            Err(error) if error.kind() != std::io::ErrorKind::AlreadyExists => {
                return Err(unread(&base, error));
            }
            _ => {}
        }
    }
    let tmp = read()?.ok_or_else(|| format!("{} is no directory", base.display()))?;
    if (tmp.dev(), tmp.ino()) == (own.dev(), own.ino()) {
        return Err(format!("{} is the home directory itself", base.display()));
    }
    if tmp.mode() & 0o2000 != 0 {
        return Err(format!("{} has the set-group-ID bit", base.display()));
    }
    ruled(&base)?;
    let named = std::fs::metadata(&home).map_err(|error| unread(&home, error))?;
    if (named.dev(), named.ino()) != (own.dev(), own.ino()) {
        return Err(format!("{} names another directory", home.display()));
    }
    Ok(base)
}

pub(super) fn state_scratch() -> Scratch {
    match made(Scratch::new) {
        Ok(scratch) if plain_root_kept(scratch.path()) => scratch,
        candidate => private_scratch_from(candidate),
    }
}

fn plain_root_kept(root: &Path) -> bool {
    state_socket_room(root).is_ok() && chained(root).is_ok()
}

fn admitted(candidate: Scratch) -> Result<Scratch, String> {
    match scratch_admitted(candidate.path()) {
        Ok(()) => Ok(candidate),
        Err(why) => Err(format!("{}: {why}", candidate.path().display())),
    }
}

/// `NARROWEST` is the byte length of the shortest root name `Scratch::under` makes: `cell-`, a process ID of one
/// digit, `-` and a suffix of 16 bytes.
const NARROWEST: usize = "cell-".len() + 1 + 1 + 16;

/// `WIDEST` is the byte length of the longest root name `Scratch::under` makes, with a process ID of seven digits.
const WIDEST: usize = "cell-".len() + 7 + 1 + 16;

/// Below a directory path of `DEEP` bytes that ends in a name, a root with a `NARROWEST`-byte name has a 108-byte
/// state socket path, one byte over the 107 bytes `SocketAddr::from_pathname` takes.
const DEEP: usize = 107 - (1 + NARROWEST) - "/state/".len() - SOCKET.len() + 1;

/// Under a `ROOMLESS`-byte directory path ending in a name, a `NARROWEST`-byte root name leaves the root path at 106
/// bytes, so an entry of one byte below the root has a 108-byte path.
const ROOMLESS: usize = 107 - (1 + NARROWEST) - "/x".len() + 1;

/// `rooted` stands for a root with a `width`-byte name below `base` where a check reads the path's length alone.
fn rooted(base: &Path, width: usize) -> std::path::PathBuf {
    base.join("r".repeat(width))
}

/// Every root name at least `NARROWEST` bytes long under `deep(base)` puts the state socket path over the 107-byte
/// limit.
fn deep(base: &Path) -> std::path::PathBuf {
    padded(base, DEEP)
}

/// Each name that `padded` appends has at most `PADDED_NAME` bytes.
const PADDED_NAME: usize = 16;

/// `padded` appends at least one nonempty name. The result has `length` bytes, or the byte length of
/// `base.join("t")` when that is longer.
fn padded(base: &Path, length: usize) -> std::path::PathBuf {
    let mut path = base.join("t");
    while path.as_os_str().len() < length {
        let short = length - path.as_os_str().len();
        let name = path.file_name().map_or(0, |name| name.len());
        match name < PADDED_NAME - 1 || short == 1 {
            true => path.as_mut_os_string().push("t"),
            false => path.push("t"),
        }
    }
    path
}

fn made_private(base: &Path, below: &Path) {
    let mut level = base.to_owned();
    for name in below.strip_prefix(base).unwrap() {
        level.push(name);
        super::owner_tests::private(&level);
    }
}

#[test]
fn deep_adds_the_bytes_the_state_socket_s_limit_needs_in_short_names_and_one_name_at_least() {
    let long = Path::new("/").join("b".repeat(4000));
    for (base, added) in [
        (Path::new("/"), DEEP - 1),
        (Path::new("/a"), DEEP - 2),
        (long.as_path(), 2),
    ] {
        let deep = deep(base);
        let names: Vec<usize> = (deep.strip_prefix(base).unwrap().iter())
            .map(|name| name.len())
            .collect();
        let bytes = deep.as_os_str().len() - base.as_os_str().len();
        assert_eq!(bytes, added, "{}", base.display());
        let short = names.iter().all(|name| (1..=PADDED_NAME).contains(name));
        assert!(short, "{}: {names:?}", base.display());
        let roomless = state_socket_room(&rooted(&deep, NARROWEST)).is_err();
        assert!(roomless, "{}", base.display());
    }
}

#[test]
fn a_plain_root_is_kept_only_where_its_path_is_text_and_its_state_socket_fits() {
    use std::os::unix::ffi::OsStrExt;
    let scratch = private_scratch();
    let text = scratch.path().join("text");
    super::owner_tests::private(&text);
    assert!(plain_root_kept(&text), "premise: a text root is kept");
    let long = rooted(&deep(&text), NARROWEST);
    made_private(&text, &long);
    assert_eq!(
        chained(&long),
        Ok(()),
        "premise: the path rule passes the long root"
    );
    assert!(!plain_root_kept(&long), "a root without room goes on");
    let bytes = scratch
        .path()
        .join(std::ffi::OsStr::from_bytes(b"byte\xff"));
    if let Err(error) = std::fs::create_dir(&bytes) {
        eprintln!("skipped: a root outside UTF-8: its directory: {error}");
        return;
    }
    std::fs::set_permissions(&bytes, Permissions::from_mode(0o700)).unwrap();
    assert_eq!(state_socket_room(&bytes), Ok(()), "premise");
    assert!(!plain_root_kept(&bytes), "a root outside UTF-8 goes on");
    let base = scratch.path().parent().unwrap();
    let beside = || Ok(base.to_owned());
    let other = selected(Ok(Scratch::under(&bytes)), &[("beside", &beside)]);
    let other = other.expect("the next base takes the root");
    assert_eq!(other.path().parent(), Some(base));
    let none = Vec::<std::ffi::OsString>::new();
    assert_eq!(listed(&bytes), none, "the refused candidate is gone");
}

/// `root_widths` returns the shortest and the longest root name length that `Scratch::under` makes in this build.
/// The head form pads the process ID to seven digits, so every name is `WIDEST` bytes long. The start form writes
/// the ID unpadded, so a child's root name can be longer or shorter than the name of a root its parent made.
fn root_widths() -> (usize, usize) {
    match include_str!("binding.rs") == include_str!("binding_start.rs") {
        true => (NARROWEST, WIDEST),
        false => (WIDEST, WIDEST),
    }
}

/// `ByWidth` classifies a base by the child root widths it admits across the range from `root_widths`.
#[derive(Debug, PartialEq, Eq)]
enum ByWidth {
    Every,
    Refused(String),
    Partial(String),
}

impl std::fmt::Display for ByWidth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Every => f.write_str("admits a root of every width"),
            Self::Refused(why) => write!(f, "refuses a root of every width: {why}"),
            Self::Partial(why) => write!(f, "admits the roots of some widths alone: {why}"),
        }
    }
}

/// `by_width` classifies a base from `chain`, the verdict of the path rule on a root made there, and from the matrix
/// socket's room at the narrowest and the widest root. A refusal of the rule holds for every width. Where the rule
/// passes, it returns `Every` when the socket fits at the widest root, `Refused` when it exceeds the room at the
/// narrowest root, and `Partial` when the socket fits at the narrowest root and exceeds the room at the widest.
fn by_width(base: &Path, chain: Result<(), String>, widths: (usize, usize)) -> ByWidth {
    let (narrowest, widest) = widths;
    let room = |width| matrix_socket_room(&rooted(base, width));
    match (chain, room(narrowest), room(widest)) {
        (Err(why), _, _) | (Ok(()), Err(why), _) => ByWidth::Refused(why),
        (Ok(()), Ok(()), Ok(())) => ByWidth::Every,
        (Ok(()), Ok(()), Err(over)) => ByWidth::Partial(format!(
            "a root of {narrowest} bytes holds the socket and one of {widest} does not: {over}"
        )),
    }
}

fn probed(base: &Path) -> ByWidth {
    let candidate = match made(|| Scratch::under(base)) {
        Ok(candidate) => candidate,
        Err(why) => return ByWidth::Refused(why),
    };
    let root = candidate.path().to_owned();
    let (narrowest, widest) = root_widths();
    let width = root.file_name().map_or(0, |name| name.len());
    let named = (narrowest..=widest).contains(&width);
    assert!(
        named,
        "{}: a name outside {narrowest}..={widest}",
        root.display()
    );
    let chain = chained(&root).map_err(|why| format!("{}: {why}", root.display()));
    drop(candidate);
    let read = by_width(base, chain, (narrowest, widest));
    let left = root
        .symlink_metadata()
        .map(drop)
        .map_err(|error| error.kind());
    let gone = left == Err(std::io::ErrorKind::NotFound);
    assert!(gone, "the probe root {} stands: {left:?}", root.display());
    read
}

/// A 53-byte base holds the longest owner socket under a 27-byte root name and puts it one byte over the limit under
/// a 28-byte one. When a start-form parent's probe root is 27 bytes wide, a child whose process ID has one more digit
/// makes a 28-byte root, so the parent's probe holds for part of the start form's widths. In the head form every root
/// name is 29 bytes long, so the parent's verdict holds for every child.
#[test]
fn a_probe_root_with_room_stands_for_every_width_only_where_the_widest_root_has_room() {
    let edge = Path::new("/").join("b".repeat(52));
    assert_eq!(matrix_socket_room(&rooted(&edge, 27)), Ok(()), "premise");
    assert!(matrix_socket_room(&rooted(&edge, 28)).is_err(), "premise");
    let refused = || Err::<(), _>("refused".to_owned());
    let refusal = ByWidth::Refused("refused".to_owned());
    let (start, head) = ((NARROWEST, WIDEST), (WIDEST, WIDEST));
    let read = by_width(&edge, Ok(()), start);
    assert!(matches!(read, ByWidth::Partial(_)), "{read:?}");
    let read = by_width(&edge, Ok(()), head);
    assert!(matches!(read, ByWidth::Refused(_)), "{read:?}");
    let roomy = Path::new("/").join("b".repeat(50));
    assert_eq!(
        matrix_socket_room(&rooted(&roomy, WIDEST)),
        Ok(()),
        "premise"
    );
    let roomless = Path::new("/").join("b".repeat(57));
    assert!(
        matrix_socket_room(&rooted(&roomless, NARROWEST)).is_err(),
        "premise"
    );
    for widths in [start, head] {
        assert_eq!(
            by_width(&roomy, Ok(()), widths),
            ByWidth::Every,
            "{widths:?}"
        );
        let read = by_width(&roomless, Ok(()), widths);
        assert!(matches!(read, ByWidth::Refused(_)), "{widths:?}: {read:?}");
        for base in [&edge, &roomy, &roomless] {
            assert_eq!(by_width(base, refused(), widths), refusal, "{widths:?}");
        }
    }
}

/// `SOCKET_CASES` lists cases whose socket path or abstract socket name derives from a scratch root: a case binds or
/// dials a socket below the root, reads a state path below it through `Exercise::read`, or derives an abstract
/// socket name from it.
const SOCKET_CASES: [&str; 76] = [
    "channel_tests::a_client_of_another_session_starts_no_operation",
    "channel_tests::a_client_thread_fills_reads_and_invalidates_over_the_socket",
    "channel_tests::a_connect_dials_a_missing_or_stale_socket_again_until_its_limit",
    "channel_tests::a_connect_requires_a_socket_at_the_owner_s_name_and_dials_no_link_or_other_entry",
    "channel_tests::a_connect_to_a_full_backlog_ends_at_its_limit",
    "channel_tests::a_failed_receive_ends_the_remote_and_a_later_operation_writes_nothing",
    "channel_tests::a_fill_whose_owner_answers_another_identity_ends_with_the_identity_error_and_no_row",
    "channel_tests::a_fill_whose_owner_repeats_the_acknowledgment_of_id_0_appends_no_row_behind_the_first_request",
    "channel_tests::a_foreign_reply_is_an_identity_error_through_ops_and_call",
    "channel_tests::a_get_the_owner_judged_mismatched_ends_mismatched_at_the_remote_with_or_without_its_bytes",
    "channel_tests::a_largest_record_whose_reply_bound_overflows_is_refused_ahead_of_the_dial",
    "channel_tests::a_line_past_its_bound_with_no_line_feed_is_refused_at_once_and_the_failed_remote_closes_its_stream",
    "channel_tests::a_remote_read_the_owner_judged_no_hit_settles_mismatched_and_keeps_its_bytes_for_a_call",
    "channel_tests::a_reply_for_a_client_that_left_reaches_only_that_client",
    "channel_tests::a_reply_line_written_behind_an_answered_request_is_refused_ahead_of_the_next_send",
    "channel_tests::a_reply_of_a_kind_the_request_cannot_take_reads_error_through_ops_and_raw_through_call",
    "channel_tests::a_reply_of_its_own_id_past_the_limit_ends_the_remote",
    "channel_tests::a_reply_past_its_bound_or_of_two_lines_is_refused_where_it_ends_in_a_line_feed",
    "channel_tests::a_request_of_its_bound_is_served_and_one_past_it_ends_the_connection",
    "channel_tests::a_second_reply_line_behind_a_line_feed_at_the_block_s_last_byte_is_refused",
    "channel_tests::a_second_start_before_its_step_sends_nothing_and_a_later_call_reads_its_own_reply",
    "channel_tests::a_send_that_ends_part_written_ends_the_remote",
    "channel_tests::a_send_to_a_full_socket_completes_its_line_where_the_peer_drains_behind_a_timed_out_write",
    "channel_tests::a_send_to_a_full_socket_writes_again_behind_a_timed_out_write_and_the_reading_at_its_end_ends_it",
    "channel_tests::a_send_to_a_peer_that_left_ends_the_remote_with_the_channel_s_end_or_its_error",
    "channel_tests::a_server_s_drop_leaves_an_entry_that_took_its_socket_s_name",
    "channel_tests::a_socket_path_too_long_or_holding_a_nul_is_refused_before_a_dial",
    "channel_tests::a_socket_s_removal_leaves_every_entry_that_takes_its_name_behind_the_first_check",
    "channel_tests::a_step_past_its_limit_ends_the_remote_for_a_later_call",
    "channel_tests::adopt_takes_the_owner_s_session_from_the_session_check_and_holds_later_replies_to_it",
    "channel_tests::an_operation_on_a_silent_owner_ends_at_its_own_limit",
    "channel_tests::an_ops_request_and_a_later_call_carry_two_wire_ids_and_settle_returns_the_caller_s_tag",
    "channel_tests::an_owner_outside_the_host_s_time_namespace_answers_a_hit_whose_reading_the_client_drops",
    "channel_tests::bind_replaces_a_stale_socket_and_keeps_any_other_entry",
    "channel_tests::each_call_of_a_remote_carries_its_own_id_and_takes_the_reply_of_that_id_alone",
    "channel_tests::each_operation_of_a_remote_waits_its_own_span_from_its_start",
    "channel_tests::each_reply_to_a_get_and_to_a_write_ends_through_ops_by_its_outcome_version_and_bytes",
    "channel_tests::each_wait_of_a_remote_ends_at_its_limit",
    "channel_tests::socket_held_on_a_thread_with_a_descriptor_table_of_its_own_sets_the_mode_of_the_socket_it_opened",
    "channel_tests::the_session_check_is_answered_ahead_of_the_op_table_and_starts_no_operation",
    "channel_tests::the_session_check_s_request_and_answer_keep_their_bytes",
    "channel_tests::the_socket_s_mode_is_set_on_the_bound_socket_and_a_link_at_its_name_is_refused_unfollowed",
    "channel_tests::turn_returns_every_listener_error_but_an_empty_queue",
    "commands_tests::a_launch_over_a_reusable_binding_submits_its_unit_under_the_lifecycle_lock",
    "commands_tests::a_prelaunch_bind_refusal_frees_the_lifecycle_lock_ahead_of_a_stalled_diagnostic",
    "commands_tests::a_ready_record_whose_confirmation_fails_ends_the_owner_unless_the_confirmed_text_may_stand",
    "commands_tests::a_start_beside_a_held_lifecycle_lock_exits_2_ahead_of_its_listing_its_bind_and_any_record",
    "commands_tests::a_start_refused_for_its_reserve_frees_the_lifecycle_lock_ahead_of_a_stalled_diagnostic",
    "commands_tests::a_start_refused_under_the_lifecycle_lock_frees_it_ahead_of_a_stalled_diagnostic",
    "commands_tests::a_state_path_with_a_parent_step_is_refused_with_nothing_created",
    "commands_tests::an_event_variable_that_is_no_utf_8_text_is_refused_by_its_name_and_an_absent_one_is_plain",
    "commands_tests::answering_reads_a_listener_with_a_full_backlog_as_an_owner_while_its_queue_stays_full",
    "commands_tests::answering_reads_an_owner_only_where_one_listens_on_the_socket",
    "commands_tests::answering_refuses_an_entry_at_the_socket_s_name_that_is_no_socket",
    "commands_tests::check_behind_a_refused_open_reads_an_answering_owner_of_the_session_it_names",
    "commands_tests::each_command_forwards_the_process_s_own_identity_to_its_guard",
    "commands_tests::the_owner_unit_reads_the_starters_cycle_with_a_plain_event",
    "exercise_tests::a_checkpoint_at_its_deadline_on_an_unreadable_clock_or_past_the_clock_s_range_is_refused",
    "exercise_tests::a_class_the_storage_refuses_ends_serve_with_the_reader_cut",
    "exercise_tests::a_fill_in_flight_at_a_quarter_of_the_limit_cuts_the_tenure_behind_its_unproven_stop",
    "exercise_tests::a_fill_in_flight_under_an_unreadable_clock_or_a_deadline_past_the_clock_s_range_cuts_the_tenure",
    "exercise_tests::a_listener_error_cuts_serve_behind_its_stop",
    "exercise_tests::a_read_that_ends_in_the_drain_keeps_no_bytes_for_its_discarded_reply",
    "exercise_tests::a_stop_with_a_fill_in_flight_drains_it_into_a_clean_stop",
    "exercise_tests::a_turn_that_settles_the_last_operation_past_the_drain_s_deadline_ends_as_a_drain_cut",
    "exercise_tests::an_owner_s_tenure_on_a_stand_in_writes_the_names_its_reserve_lists",
    "exercise_tests::the_checkpoint_s_deadline_is_22_5_s_behind_the_stop_s_reading_under_a_limit_of_60_s",
    "extend_tests::a_begin_with_no_socket_address_or_a_timeout_under_a_microsecond_starts_no_asks",
    "extend_tests::a_case_that_fails_over_its_owner_tells_what_the_owner_wrote_to_its_error_stream",
    "extend_tests::a_first_ask_that_fails_is_counted_and_the_asks_go_on",
    "extend_tests::a_reader_that_panics_inside_the_launch_leaves_the_owner_killed_and_reaped",
    "extend_tests::a_refused_reader_of_the_owner_s_error_stream_kills_and_reaps_the_owner",
    "extend_tests::an_ask_reaches_an_abstract_socket_named_behind_an_at_sign",
    "extend_tests::an_owner_held_behind_an_unwritten_mark_outlives_a_failed_start_s_unwind_and_keeps_its_device",
    "extend_tests::an_owner_held_behind_an_unwritten_mark_outlives_the_stop_command_and_keeps_its_device",
    "extend_tests::the_asks_begin_at_once_repeat_each_period_and_end_with_the_value",
];

/// `HEAD_SOCKET_CASES` lists cases of the head form alone that bind a socket under a scratch root.
const HEAD_SOCKET_CASES: [&str; 3] = [
    "owner_tests::reach::a_read_step_failure_under_a_fill_s_outstanding_writes_closes_admission_and_settles_nothing",
    "owner_tests::reach::a_shard_record_that_does_not_decode_ends_the_exercise_loop_with_the_store_s_refusal",
    "owner_tests::reach::a_store_unavailable_for_the_closed_read_bound_ends_the_owner_s_serving_loop",
];

#[test]
fn each_case_that_binds_a_socket_below_its_scratch_passes_under_a_temporary_directory_without_room()
{
    const THREADS: usize = 1;
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let long = padded(scratch.path(), ROOMLESS);
    made_private(scratch.path(), &long);
    let entry = rooted(&long, NARROWEST).join("x");
    let premise = std::os::unix::net::SocketAddr::from_pathname(&entry).is_err();
    assert!(premise, "premise: {} leaves room", long.display());
    let executable = std::env::current_exe().unwrap();
    let beside = probed(executable.parent().unwrap());
    if beside != ByWidth::Every {
        let home = home_base(std::env::var_os("HOME").map(std::path::PathBuf::from));
        let home = home.map(|base| probed(&base));
        if home != Ok(ByWidth::Every) {
            let home = home.map_or_else(|why| why, |read| read.to_string());
            eprintln!("skipped: the socket cases: beside executable {beside}; under home {home}");
            return;
        }
    }
    let head_form = include_str!("binding.rs") != include_str!("binding_start.rs");
    let head = HEAD_SOCKET_CASES.into_iter().filter(|_| head_form);
    let cases: Vec<String> = (SOCKET_CASES.into_iter().chain(head))
        .map(|case| format!("storage::device::spdk::hardware_tests::cell::{case}"))
        .collect();
    let said = scratch.path().join("stderr");
    let mut child = super::tools_tests::fresh(&said);
    child.arg("--exact").args(&cases);
    child.arg(format!("--test-threads={THREADS}"));
    child.env("TMPDIR", &long).env_remove("RUST_TEST_NOCAPTURE");
    let rounds = u64::try_from(cases.len().div_ceil(THREADS)).unwrap();
    let limit = std::time::Duration::from_secs(rounds * CHILD_LIMIT_S + 30);
    let ran = super::units_tests::ran_within("the socket cases", child, true, limit);
    let said = super::tools_tests::error_stream(&said);
    let (status, printed) = ran.unwrap_or_else(|ran| panic!("{}\n{said}", String::from(ran)));
    let passed = format!(
        "test result: ok. {} passed; 0 failed; 0 ignored;",
        cases.len()
    );
    let passed = status.success() && printed.contains(&passed);
    assert!(passed, "{status:?}\n{printed}\n{said}");
}

#[test]
fn home_base_takes_a_private_tmp_below_an_absolute_home_directory_and_refuses_each_other_home() {
    use std::os::unix::fs::MetadataExt;
    let absolute = "HOME names no absolute directory";
    assert_eq!(home_base(None), Err(absolute.to_owned()));
    assert_eq!(home_base(Some("relative".into())), Err(absolute.to_owned()));
    let scratch = private_scratch();
    let root = std::fs::canonicalize(scratch.path()).unwrap();
    let root = root.as_path();
    let moded = |path: &Path, mode: u32| {
        std::fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    };
    let home = |name: &str, mode: u32| {
        let home = root.join(name);
        super::owner_tests::private(&home);
        moded(&home, mode);
        home
    };
    let stat = |path: &Path| {
        let meta = std::fs::symlink_metadata(path).unwrap();
        (meta.ino(), meta.mode() & 0o7777)
    };
    let refused = |home: &Path, why: &str| {
        let tmp = home.join(".tmp");
        let stood = std::fs::symlink_metadata(&tmp).is_ok().then(|| stat(&tmp));
        let read = home_base(Some(home.to_owned()));
        assert_eq!(read, Err(format!("{}{why}", tmp.display())));
        let left = std::fs::symlink_metadata(&tmp).is_ok().then(|| stat(&tmp));
        assert_eq!(left, stood, "{why}: the entry at .tmp stands as it stood");
    };
    let missing = root.join("missing");
    let why = home_base(Some(missing.clone())).unwrap_err();
    assert!(why.starts_with(missing.to_str().unwrap()), "{why}");
    assert_eq!(listed(root), Vec::<std::ffi::OsString>::new(), "{why}");
    let filed = home("filed", 0o700);
    std::fs::write(filed.join(".tmp"), b"kept").unwrap();
    refused(&filed, " is no directory");
    assert_eq!(std::fs::read(filed.join(".tmp")).unwrap(), b"kept");
    let fresh = home("fresh", 0o700);
    let made = home_base(Some(fresh.clone()));
    assert_eq!(made, Ok(fresh.join(".tmp")));
    assert_eq!(stat(&fresh.join(".tmp")).1, 0o700);
    drop(std::fs::File::create_new(fresh.join(".tmp/kept")).unwrap());
    assert_eq!(
        home_base(Some(fresh.clone())),
        made,
        "an existing base is taken"
    );
    assert_eq!(
        listed(&fresh.join(".tmp")),
        ["kept"],
        "and left as it stands"
    );
    let link = root.join("link");
    std::os::unix::fs::symlink("fresh", &link).unwrap();
    assert_eq!(home_base(Some(link.clone())), Ok(link.join(".tmp")));
    let open = home("open", 0o755);
    assert_eq!(home_base(Some(open.clone())), Ok(open.join(".tmp")));
    let sealed = home("sealed", 0o700);
    super::owner_tests::private(&sealed.join(".tmp"));
    moded(&sealed, 0o500);
    let read = home_base(Some(sealed.clone()));
    moded(&sealed, 0o300);
    let unlisted = home_base(Some(sealed.clone()));
    moded(&sealed, 0o700);
    assert_eq!(read, Ok(sealed.join(".tmp")), "a HOME no user can write");
    assert_eq!(unlisted, read, "a HOME its user can search and cannot list");
    let shared = home("shared", 0o1777);
    let why = home_base(Some(shared.clone())).unwrap_err();
    let chain = "the private-chain rule refuses";
    let ruled_out = format!(
        "{}: {chain} {}",
        shared.join(".tmp").display(),
        shared.display()
    );
    assert_eq!(why, ruled_out);
    assert_eq!(listed(&shared), Vec::<std::ffi::OsString>::new(), "{why}");
    let loose = home("loose", 0o700);
    super::owner_tests::private(&loose.join(".tmp"));
    drop(std::fs::File::create_new(loose.join(".tmp/kept")).unwrap());
    moded(&loose.join(".tmp"), 0o770);
    let ruled_out = format!(": {chain} {}", loose.join(".tmp").display());
    refused(&loose, &ruled_out);
    assert_eq!(listed(&loose.join(".tmp")), ["kept"]);
    let grouped = home("grouped", 0o700);
    super::owner_tests::private(&grouped.join(".tmp"));
    moded(&grouped.join(".tmp"), 0o2700);
    assert_eq!(stat(&grouped.join(".tmp")).1, 0o2700, "premise");
    refused(&grouped, " has the set-group-ID bit");
    let inheriting = home("inheriting", 0o2700);
    assert_eq!(stat(&inheriting).1, 0o2700, "premise");
    let bit = format!("{} has the set-group-ID bit", inheriting.display());
    assert_eq!(home_base(Some(inheriting.clone())), Err(bit));
    assert_eq!(listed(&inheriting), Vec::<std::ffi::OsString>::new());
    let raced = home("raced", 0o700);
    let twice = |tmp: &Path| tmp_made(tmp).and_then(|()| tmp_made(tmp));
    let taken = home_base_by(Some(raced.clone()), &twice);
    assert_eq!(taken, Ok(raced.join(".tmp")), "a .tmp another caller made");
    let calls = std::cell::Cell::new(0_u32);
    let linked = home("linked", 0o750);
    std::os::unix::fs::symlink(".", linked.join(".tmp")).unwrap();
    let uncalled = |_: &Path| -> std::io::Result<()> {
        calls.set(calls.get() + 1);
        Ok(())
    };
    let symbolic = |home: &Path| {
        Err(format!(
            "{} is a symbolic link",
            home.join(".tmp").display()
        ))
    };
    let read = home_base_by(Some(linked.clone()), &uncalled);
    assert_eq!(
        (read, calls.get()),
        (symbolic(&linked), 0),
        "the first read"
    );
    let target = std::fs::read_link(linked.join(".tmp")).unwrap();
    assert_eq!((target.as_path(), stat(&linked).1), (Path::new("."), 0o750));
    assert_eq!(listed(&linked), [".tmp"]);
    let planted = home("planted", 0o700);
    let plants = |tmp: &Path| {
        calls.set(calls.get() + 1);
        std::os::unix::fs::symlink(".", tmp)
    };
    let read = home_base_by(Some(planted.clone()), &plants);
    assert_eq!(
        (read, calls.get()),
        (symbolic(&planted), 1),
        "the second read"
    );
    let (leaving, left) = (home("leaving", 0o700), root.join("left"));
    let leaves = |tmp: &Path| {
        std::fs::rename(&leaving, &left)?;
        tmp_made(tmp)
    };
    let why = home_base_by(Some(leaving.clone()), &leaves).unwrap_err();
    assert!(why.starts_with(leaving.to_str().unwrap()), "{why}");
    let again = std::fs::symlink_metadata(&leaving).map(drop);
    let again = again.map_err(|error| error.kind());
    assert_eq!(
        again,
        Err(std::io::ErrorKind::NotFound),
        "HOME is not made again"
    );
    assert_eq!(listed(&left), [".tmp"], "the held directory takes the base");
    let (swapped, aside) = (home("swapped", 0o700), root.join("aside"));
    let swaps = |tmp: &Path| {
        std::fs::rename(&swapped, &aside)?;
        super::owner_tests::private(&swapped);
        super::owner_tests::private(&swapped.join(".tmp"));
        tmp_made(tmp)
    };
    let another = format!("{} names another directory", swapped.display());
    assert_eq!(home_base_by(Some(swapped.clone()), &swaps), Err(another));
}

#[test]
fn home_base_refuses_a_fifo_at_home_with_no_wait_for_its_writer() {
    const ID: &str = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "home_base_refuses_a_fifo_at_home_with_no_wait_for_its_writer",
    );
    super::tools_tests::in_a_child_this_process_reaps(ID, || {
        let scratch = Scratch::new();
        let home = scratch.path().join("home");
        super::inputs_tests::fifo(&home);
        let refused = format!("{} is no directory", home.display());
        assert_eq!(home_base(Some(home)), Err(refused));
    });
}

#[test]
fn home_base_refuses_the_home_directory_bound_at_its_own_tmp() {
    let id = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "home_base_refuses_the_home_directory_bound_at_its_own_tmp",
    );
    super::binding_tests::in_namespaces(id, "a bind mount of HOME at .tmp", || {
        use super::device_tests::{BuildScratch, bind, bind_admitted, unbind};
        bind_admitted()?;
        let scratch = BuildScratch::new();
        let home = scratch.path().join("home");
        let tmp = home.join(".tmp");
        super::owner_tests::private(&home);
        super::owner_tests::private(&tmp);
        bind(&home, &tmp).unwrap_or_else(|error| panic!("the bind mount: {error}"));
        let read = home_base(Some(home.clone()));
        unbind(&tmp).unwrap_or_else(|error| panic!("the unmount: {error}"));
        let itself = format!("{} is the home directory itself", tmp.display());
        assert_eq!(read, Err(itself));
        Ok(())
    });
}

#[test]
fn the_start_form_s_path_rule_refuses_an_owner_the_overflow_user_id_cannot_be_told_from() {
    use super::measure::owner_apart;
    assert!(owner_apart(1000, Some("65534\n")));
    let refused = [
        (65534, Some("65534\n")),
        (1000, Some("0\n")),
        (0, Some("0\n")),
        (1000, None),
        (1000, Some("65534")),
        (1000, Some("\n")),
        (1000, Some("+65534\n")),
        (1000, Some("4294967296\n")),
    ];
    for (owner, overflow) in refused {
        assert!(!owner_apart(owner, overflow), "{owner} {overflow:?}");
    }
    let start = include_str!("binding_start.rs");
    assert_eq!(start.matches("owner_ruled(owner)").count(), 3);
}

#[test]
fn a_private_scratch_candidate_the_admission_refuses_is_removed_with_its_tree_and_no_link_followed()
{
    let candidate = Scratch::new();
    let root = candidate.path().to_owned();
    std::fs::set_permissions(&root, Permissions::from_mode(0o770)).unwrap();
    let refused = || {
        let premise = "premise: the admission refuses the candidate";
        let why = admitted(candidate).err().expect(premise);
        assert!(why.starts_with(root.to_str().unwrap()), "{why}");
    };
    super::device_tests::unlinked(&root, refused);
}

#[test]
fn private_scratch_reserves_room_for_the_longest_matrix_socket() {
    use std::os::unix::net::SocketAddr;

    assert_eq!(matrix_socket_room(Path::new("/short")), Ok(()));
    let root = Path::new("/").join("x".repeat(87));
    assert!(SocketAddr::from_pathname(root.join("state").join(SOCKET)).is_ok());
    let why = matrix_socket_room(&root).expect_err("the longest matrix socket must fit");
    assert!(why.contains(MATRIX_PARENT_STEP), "{why}");

    // A socket address takes a path of 107 bytes. The longest matrix socket adds a separator, the parent step, a
    // separator and the socket's name to its root.
    let suffix = 1 + MATRIX_PARENT_STEP.len() + 1 + SOCKET.len();
    let rooted = |bytes: usize| Path::new("/").join("x".repeat(bytes - 1));
    let fits = rooted(107 - suffix);
    assert_eq!(matrix_socket_room(&fits), Ok(()), "a socket of 107 bytes");
    let over = rooted(108 - suffix);
    let longest = over.join(MATRIX_PARENT_STEP).join(SOCKET);
    assert_eq!(longest.as_os_str().len(), 108);
    let (cut, _) = SOCKET.split_at(SOCKET.len() - 1);
    let shorter = over.join(MATRIX_PARENT_STEP).join(cut);
    assert!(
        SocketAddr::from_pathname(&shorter).is_ok(),
        "the root has room for all but the last byte of the socket's name"
    );
    let why = matrix_socket_room(&over).expect_err("a socket of 108 bytes");
    assert!(why.contains(longest.to_str().unwrap()), "{why}");
}

#[test]
fn private_scratch_applies_state_path_admission_to_its_candidate() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let scratch = Scratch::new();
    for (name, reason) in [
        (OsStr::new("white space"), "no white space"),
        (OsStr::new("control\u{7f}"), "no control character"),
        (OsStr::from_bytes(b"non-utf8-\xff"), "UTF-8 text"),
    ] {
        let path = scratch.path().join(name);
        super::owner_tests::private(&path);
        let why = scratch_admitted(&path).expect_err("refuse the candidate at selection");
        assert!(why.contains(reason), "{path:?}: {why}");
    }
}

fn launchable() -> (Scratch, HashMap<String, String>) {
    launchable_in(state_scratch())
}

fn launchable_in(scratch: Scratch) -> (Scratch, HashMap<String, String>) {
    let (state, inputs) = (scratch.path().join("state"), scratch.path().join("inputs"));
    for dir in [&state, &inputs] {
        std::fs::create_dir(dir).unwrap();
        std::fs::set_permissions(dir, Permissions::from_mode(0o700)).unwrap();
    }
    let workload = include_str!("fixtures/workload.json");
    std::fs::write(inputs.join("workload.json"), workload).unwrap();
    let manifest = format!(
        "kernel=6.1.0-wc\nconfig_sha256={}\npatch=distribution-unpatched\n\
         module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n",
        "aa".repeat(32),
        "bb".repeat(32)
    );
    std::fs::write(inputs.join("wc"), manifest).unwrap();
    std::fs::set_permissions(inputs.join("wc"), Permissions::from_mode(0o600)).unwrap();
    let mut vars = vars(&state);
    for (short, name) in [("WORKLOAD", "workload.json"), ("WC_MANIFEST", "wc")] {
        let path = inputs.join(name).to_str().unwrap().to_owned();
        vars.insert(format!("KESTRIKE_CELL_{short}"), path);
    }
    (scratch, vars)
}

fn started_as<U: Units>(
    vars: &HashMap<String, String>,
    host: &super::binding::Host,
    units: U,
) -> (i32, u32, u32) {
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let (made, launched) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
    let exit = start_as(
        &var,
        (euid(), (0, host)),
        |_| {
            made.set(made.get() + 1);
            units
        },
        |_, _, _| {
            launched.set(launched.get() + 1);
            7
        },
    );
    (exit, made.get(), launched.get())
}

#[test]
fn host_pid_namespace_skip_keeps_the_four_caller_refusals() {
    let source = include_str!("commands_tests.rs");
    let body = |case| {
        let (_, body) = source.split_once(&format!("\nfn {case}() {{")).unwrap();
        let (body, _) = body.split_once("\n}\n").unwrap();
        crate::oracle::guard_tests::tokens(body).concat()
    };
    let skip = "ifhost.in_initial_pid_namespace().ok()!=Some(true){eprintln!(\"\");return;}";
    let matrix = body(
        "each_command_exits_2_ahead_of_any_unit_act_or_write_for_each_refused_caller_or_state_path",
    );
    let skipped = matrix.find(skip).unwrap();
    for row in [
        "refused(&state,(1000,&host),NOT_ROOT_WHY,",
        "refused(&state,(0,&foreign),NOT_HOST_PID_WHY,",
        "refused(&state,(0,&unread),NOT_HOST_PID_WHY,",
        "refused(&fresh,(1000,&host),NOT_ROOT_WHY,",
    ] {
        assert!(
            matrix[..skipped].contains(row),
            "PID namespace skip hides {row}"
        );
    }
    assert!(skipped < matrix.find("letrows=[").unwrap());
    let start =
        body("start_refuses_each_input_ahead_of_its_units_and_launches_behind_an_idle_cycle_alone");
    assert!(start.find(skip).unwrap() < start.find("private_scratch()").unwrap());
}

/// A case of this file that tests the host's PID namespace and ends outside it, and that selects a private scratch,
/// tests the namespace first: outside the host's namespace it ends before any scratch is selected. Three named
/// cases are the exceptions: they run rows on the scratch ahead of that test and select it first. The scan reads
/// the direct spelling of the test in each function's own body.
#[test]
fn the_pid_namespace_skip_stands_ahead_of_the_private_scratch_selection_at_every_site() {
    let source = include_str!("commands_tests.rs");
    let rows_ahead = [
        "a_parent_change_on_low_cpus",
        "a_parent_swap_on_low_cpus",
        "each_command_exits_2_ahead_of_any_unit_act_or_write_for_each_refused_caller_or_state_path",
    ];
    let mut sites = Vec::new();
    for item in source.split("\nfn ").skip(1) {
        let name = item.split(['(', '<']).next().unwrap();
        let body = item.split_once("\n}\n").map_or(item, |(body, _)| body);
        let body = crate::oracle::guard_tests::tokens(body).concat();
        let skip = body.find(".in_initial_pid_namespace().ok()!=Some(true){eprintln!(");
        if let (Some(skip), Some(selected)) = (skip, body.find("private_scratch()")) {
            assert_eq!(skip < selected, !rows_ahead.contains(&name), "{name}");
            sites.push(name);
        }
    }
    assert_eq!(sites.len(), 25, "{sites:?}");
    for name in rows_ahead {
        assert!(sites.contains(&name), "{name}");
    }
}

#[test]
fn start_refuses_each_input_ahead_of_its_units_and_launches_behind_an_idle_cycle_alone() {
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: start's rows need the host's PID namespace");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let (scratch, admitted) = launchable_in(private_scratch());
    let root = scratch.path();
    let (state, inputs) = (root.join("state"), root.join("inputs"));
    for name in ["workload.json", "wc"] {
        std::fs::copy(inputs.join(name), state.join(name)).unwrap();
    }
    std::fs::copy(inputs.join("wc"), inputs.join("shared")).unwrap();
    std::fs::set_permissions(inputs.join("shared"), Permissions::from_mode(0o660)).unwrap();
    let path = |path: std::path::PathBuf| path.to_str().unwrap().to_owned();
    let rows = [
        ("WORKLOAD", path(state.join("workload.json")), 0),
        ("WC_MANIFEST", path(state.join("wc")), 0),
        ("WC_MANIFEST", path(inputs.join("shared")), 1),
        ("WC_MANIFEST", path(inputs.join("absent")), 1),
        ("BYTES", "2147483648".to_owned(), 1),
        ("LIMIT_S", "159".to_owned(), 0),
        ("WORKLOAD", path(root.join("alias/workload.json")), 0),
    ];
    std::os::unix::fs::symlink(&inputs, state.join("cell-start.1.tmp")).unwrap();
    std::os::unix::fs::symlink(state.join("cell-start.1.tmp"), root.join("alias")).unwrap();
    let stood = held_tree(root);
    for (short, value, reads) in rows {
        let mut vars = admitted.clone();
        vars.insert(format!("KESTRIKE_CELL_{short}"), value.clone());
        let read = SNAPSHOTS.get();
        let refused = started_as(&vars, &host, Counted(0));
        assert_eq!(refused, (2, 0, 0), "{short}={value}");
        assert_eq!(
            SNAPSHOTS.get() - read,
            reads,
            "workload reads: {short}={value}"
        );
    }
    let live = Fake {
        live: vec![UNIT.to_owned()],
        stopped: Vec::new(),
        lingering: 0,
    };
    assert_eq!(started_as(&admitted, &host, live), (2, 1, 0), "a live unit");
    let unlisted = Unlisted::behind(0, &[]);
    let failed = started_as(&admitted, &host, unlisted);
    assert_eq!(failed, (1, 1, 0), "a failed listing");
    assert_eq!(started_as(&admitted, &host, Counted(0)), (7, 1, 1));
    assert_eq!(stood.after(), stood.before, "start_as writes nothing");
}

#[test]
fn starts_admission_refuses_a_record_above_its_last_start_and_a_start_of_another_run_unprobed() {
    let _quiet = super::binding::spawn_quiet();
    let unprobed = |_: &OwnerLock| -> Result<Device, String> {
        panic!("a refused start history probes no device")
    };
    let rows = [
        ("open", "cell-open.2 stands above the last start 1"),
        ("end", "cell-end.2 stands above the last start 1"),
        (
            "start",
            "cell-start.1 is of another form, run, cycle or ordinal",
        ),
    ];
    for (kind, why) in rows {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        if kind == "start" {
            let mut other = base.clone();
            other.run = "other-run".to_owned();
            let start = start_record(&other, 1, BOOT, (1, None, None), true);
            state::publish(
                &scratch.anchored(),
                &record_name("start", 1),
                start.as_bytes(),
            )
            .unwrap();
        } else {
            started(&scratch.anchored(), 1);
            state::publish(&scratch.anchored(), &record_name(kind, 2), b"{}\n").unwrap();
        }
        drop(OwnerLock::acquire(dir).unwrap());
        let stood = held_tree(dir);
        let (exit, refused) = admitted_start(&base, euid(), unprobed)
            .map(drop)
            .unwrap_err();
        assert_eq!(exit, 2, "{kind}: {refused}");
        assert!(refused.ends_with(why), "{kind}: {refused}");
        assert_eq!(
            stood.after(),
            stood.before,
            "{kind}: nothing claimed or written"
        );
    }
}

#[test]
fn starts_admission_through_the_device_probe_refuses_a_custody_mark_of_this_boot_alone() {
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    std::fs::create_dir(&dir).unwrap();
    std::fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
    let base = base(&dir);
    let root = scratch.path().join("host");
    let host = super::measure_steps_tests::made_host(&root, "i-0123456789abcdef0", BOOT);
    started(&scratch.held_at(&dir), 1);
    for name in ["cell-record", "cell-samples"] {
        std::fs::write(dir.join(name), b"an earlier measure's file\n").unwrap();
    }
    let admitted = || {
        let probe = |lock: &OwnerLock| super::measure::device(&base, &host, lock);
        let (exit, refused) = admitted_start(&base, euid(), probe).map(drop).unwrap_err();
        assert_eq!(exit, 2, "{refused}");
        refused
    };
    let unread = "KESTRIKE_CELL_DEVICE: the serial is unreadable";
    assert_eq!(admitted(), unread, "no mark");
    taken(&dir, 1, BOOT, true).unwrap();
    let stood = held_tree(&dir);
    let marked = admitted();
    assert!(marked.contains("reboot the host"), "{marked}");
    assert_eq!(stood.after(), stood.before, "a marked start writes nothing");
    assert!(mark_cleared(&dir, 1, Some(BOOT.to_owned())));
    assert_eq!(admitted(), unread, "behind a proven stop");
    super::measure::mark(&dir, EARLIER).unwrap();
    assert_eq!(admitted(), unread, "a mark of an earlier boot");
    for name in ["cell-record", "cell-samples"] {
        let kept = std::fs::read(dir.join(name)).unwrap();
        assert_eq!(kept, b"an earlier measure's file\n", "{name}");
    }
    assert!(!dir.join("cell-identity").exists(), "no identity claimed");
}

#[test]
fn stop_exits_1_beside_a_custody_mark_of_its_boot_and_0_behind_its_removal() {
    let _quiet = super::binding::spawn_quiet();
    for clean in [false, true] {
        let scratch = Scratch::new();
        let (dir, base) = (scratch.path(), base(scratch.path()));
        identified(&scratch.anchored());
        started(&scratch.anchored(), 1);
        if clean {
            let open = open_record(&base, 1, &opened(Opened::Warm));
            state::publish(
                &scratch.anchored(),
                &record_name("open", 1),
                open.as_bytes(),
            )
            .unwrap();
            let end = end_record(&base, 1, Ended::Clean);
            state::publish(&scratch.anchored(), &record_name("end", 1), end.as_bytes()).unwrap();
        }
        let stop = || {
            let mut units = Fake {
                live: Vec::new(),
                stopped: Vec::new(),
                lingering: 0,
            };
            let mut released = 0;
            let release = |_: &str, _| {
                released += 1;
                (true, None)
            };
            let exit = stop_run(
                &base,
                &directory_held(&base.state),
                &mut units,
                &mut counting(),
                || Ok(release),
                (Some(BOOT), false),
            );
            (exit, released)
        };
        assert_eq!(stop(), (0, 1), "clean {clean}: no mark");
        super::measure::mark(dir, BOOT).unwrap();
        for run in 0..2 {
            assert_eq!(stop(), (1, 1), "clean {clean}: stop {run} beside the mark");
        }
        super::measure::mark(dir, EARLIER).unwrap();
        assert_eq!(stop(), (0, 1), "clean {clean}: an earlier boot's mark");
        std::fs::remove_file(dir.join("cell-unstopped")).unwrap();
        assert_eq!(stop(), (0, 1), "clean {clean}: the mark removed");
    }
}

/// All five command entry points share `run`'s startup contract: `command` runs only after `limits_as_errors` and
/// `children_awaited` both return `Ok(())`.
#[test]
fn every_command_starts_behind_the_measure_commands_two_signal_dispositions() {
    let source = include_str!("commands.rs");
    let run = &source[source.find("\npub(crate) fn run(").unwrap()..];
    let run = &run[..run.find("\n}\n").unwrap()];
    let set = run
        .find("match limits_as_errors().and_then(|()| children_awaited()) {")
        .unwrap();
    let called = run.find("Ok(()) => command(").unwrap();
    assert!(set < called, "{run}");
    assert_eq!(run.matches("command(").count(), 1, "{run}");
    assert_eq!(source.matches("std::process::exit(").count(), 1);
    for case in ["owner", "start", "stop", "fill", "check"] {
        let call = format!("    run({case}_command);\n");
        assert_eq!(source.matches(&call).count(), 1, "{case}");
    }
}

/// The `ebs` binder selects `OWNER_CASE` with an empty set of unit variables. Under the owner lock, `Binder::admitted` must agree with `binding::admitted_volume` when both receive the same pair and serial and `None` for the record.
#[test]
fn the_ebs_owner_admits_through_the_binding_file_and_names_the_commands_owner_case() {
    use super::binding::{Binder, Check, Host, admitted_volume};
    use super::commands::Owner;
    use super::measure_steps_tests::freed;
    use super::units::OWNER_CASE;
    let scratch = Scratch::new();
    let state = scratch.path();
    let mappings = Record::sample();
    mappings.write(&scratch.held_at(state));
    let binder = Binder::new(Host::system(), state.to_owned());
    assert_eq!(binder.case(), OWNER_CASE);
    assert!(binder.passed().is_empty());
    let lock = freed(|| OwnerLock::acquire(state).map_err(|_| "the owner lock".to_owned()));
    let lock = lock.unwrap();
    let pair = mappings.pair();
    let (recorded, _) = mappings.standing(Check::Current).unwrap();
    let admitted = binder.admitted(&lock, pair, recorded.serial(), Some(&recorded));
    assert_eq!(admitted, Ok(recorded.clone()));
    for serial in [recorded.serial(), "vol0123456789abcdef9"] {
        let named = admitted_volume(&lock, pair, serial, None);
        assert_eq!(
            binder.admitted(&lock, pair, serial, None),
            named,
            "{serial}"
        );
    }
    let other = binder.admitted(&lock, pair, "vol0123456789abcdef9", None);
    assert!(other.is_err());
}

#[test]
fn the_ebs_owner_refuses_a_whole_record_at_another_address_and_leaves_the_record() {
    use super::binding::{Binder, Check, Host, moved};
    use super::commands::Owner;
    use super::measure_steps_tests::freed;
    let scratch = Scratch::new();
    let state = scratch.path();
    let mappings = Record::sample();
    mappings.write(&scratch.held_at(state));
    let path = super::binding::mappings_path(state);
    let before = std::fs::read(&path).unwrap();
    let binder = Binder::new(Host::system(), state.to_owned());
    let lock = freed(|| OwnerLock::acquire(state).map_err(|_| "the owner lock".to_owned()));
    let lock = lock.unwrap();
    let pair = mappings.pair();
    let (recorded, _) = mappings.standing(Check::Current).unwrap();
    let elsewhere = moved(&recorded, "0000:00:1e.0");
    assert_eq!(elsewhere.serial(), recorded.serial());
    assert_ne!(elsewhere, recorded);
    let refused = binder.admitted(&lock, pair, recorded.serial(), Some(&elsewhere));
    assert_eq!(
        refused.map_err(|refused| refused.code),
        Err("mappings-volume".to_owned())
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn the_tenure_hands_back_through_its_hand_with_the_admitted_record() {
    let source = include_str!("commands.rs");
    let tokens = |text: &str| crate::oracle::guard_tests::tokens(text).concat();
    let tenure = &source[source.find("\nfn tenure(").unwrap()..];
    let tenure = tokens(&tenure[..tenure.find("\n}\n").unwrap()]);
    let admitted = tenure
        .find("binder.admitted(&lock,(&instance,&boot),serial,None)")
        .unwrap();
    assert!(
        tenure
            .find("lethand=Hand{base,ordinal,serial,binder,")
            .unwrap()
            < admitted
    );
    assert_eq!(tenure.matches("hand.back(lock,None,false)").count(), 1);
    let hunk = |from: &str, to: &str| {
        let hunk = &tenure[tenure.find(from).unwrap()..];
        &hunk[..hunk.find(to).unwrap()]
    };
    let untaken = hunk("ifletErr(refused)=taken(", "letauthorities=");
    let unplaced = hunk("letarena=matchcell_arena(", "letguard=");
    let relinquished = concat!(
        "matchrelinquished(dir,(ordinal,&boot,hand.early),&refused,unbound(env))",
        "{true=>hand.back(lock,Some(&binding),false),false=>drop(lock),}returnfalse;}",
    );
    assert!(untaken.ends_with(relinquished), "{untaken}");
    let unbound = concat!(
        "Err(refused)=>{noted(&refusal(&refused.code));",
        "ifletErr(unfinished)=unbound(env){told(format_args!(\"\"));}",
        "hand.back(lock,Some(&binding),true);returnfalse;}};",
    );
    assert!(unplaced.ends_with(unbound), "{unplaced}");
    let (cleared, held) = (
        "hand.back(lock,Some(&binding),false)",
        "hand.back(lock,Some(&binding),true)",
    );
    for (hunk, flag, other) in [(untaken, cleared, held), (unplaced, held, cleared)] {
        assert_eq!(hunk.matches(flag).count(), 1, "{flag}: {hunk}");
        assert_eq!(hunk.matches(other).count(), 0, "{other}: {hunk}");
    }
    assert_eq!(tenure.matches("hand.back(").count(), 3, "{tenure}");
    assert_eq!(
        tenure
            .matches("hand.attached(binder.bound(dir,&binding,&boot,shape.cpus),&binding)")
            .count(),
        1
    );
    assert_eq!(
        tenure
            .matches("hand.parted(boot,&binding,stopped,(lock,until))")
            .count(),
        1
    );
    assert_eq!(tenure.matches("release").count(), 0, "{tenure}");
    let hand = &source[source.find("impl Hand<'_> {").unwrap()..];
    let hand = tokens(&hand[..hand.find("\n}\n").unwrap()]);
    let releases = [
        "(self.binder).release_under(lock,self.serial,whole,&span)",
        "self.back(lock,Some(binding),false)",
        "(self.binder).release_within(lock,self.serial,Some(binding),&left,&unended)",
    ];
    for release in releases {
        assert_eq!(hand.matches(release).count(), 1, "{release}");
    }
    assert_eq!(hand.matches("release_under").count(), 1, "{hand}");
    assert_eq!(hand.matches("release_within").count(), 1, "{hand}");
}

#[test]
fn start_makes_its_binder_ahead_of_any_write_and_hands_its_admitted_record_to_the_launch() {
    let source = include_str!("commands.rs");
    let tokens = |text: &str| crate::oracle::guard_tests::tokens(text).concat();
    let body = |from: &str| {
        let text = &source[source.find(from).unwrap()..];
        tokens(&text[..text.find("\n}\n").unwrap()])
    };
    let made = body("\npub(crate) fn start_by<");
    let made_at = |text: &str| {
        assert_eq!(made.matches(text).count(), 1, "{text}");
        made.find(text).unwrap()
    };
    let ahead = [
        "outside_state(&exercise.base.state,&given)?;",
        "reserved(&exercise.base.state,\"\",START_RESERVE)?;",
        "let(word,workload_sha256)=worded(&exercise)?;",
        "letheld=state_held(&exercise.base.state,owner)?;",
        "exercise.base.state=pinned(&held);",
        "letbinder=kind(binder(&exercise.base),Some(&word))?;",
        "Ok((exercise,manifest,binder,workload_sha256,held))",
        "Err(reason)=>returnusage(&reason),",
        "letmutunits=units(&exercise.base);",
        "idle(&mutunits,&exercise.base)",
        "launch(&exercise,&held,&manifest,&mutunits,&*binder,&workload_sha256,)",
    ];
    let places: Vec<usize> = ahead.iter().map(|text| made_at(text)).collect();
    assert!(
        places.windows(2).all(|pair| pair[0] < pair[1]),
        "{places:?}"
    );
    let from = "\npub(crate) fn launched(";
    let launched = &source[source.find(from).unwrap()..];
    let launched = &launched[..launched.find("\n}\n").unwrap()];
    let words = crate::oracle::guard_tests::tokens(launched);
    let uses = words.iter().filter(|&&word| word == "cycle").count();
    assert_eq!(uses, 9, "lifecycle lock uses: {launched}");
    let launched = words.concat();
    let at = |text: &str| {
        assert_eq!(launched.matches(text).count(), 1, "{text}");
        launched.find(text).unwrap()
    };
    let submit = "letunopened=submit_bound(var,binder,(base,ordinal,&executable,workload_sha256),&admitted,units,&clock_us,);";
    let report = "exit_told(unopened)";
    let release = launched.rfind("drop(cycle);").unwrap();
    assert!(
        at(submit) + submit.len() <= release && release < at(report),
        "the lifecycle lock spans submission and drops before the report: {launched}"
    );
    assert!(launched.ends_with(report), "{launched}");
    let order = [
        "letSome(executable)=spelled(std::env::current_exe())else{",
        "letlaunch=matchlaunch_of(held){",
        "lethanded=|serial:&str,whole:Option<&Recorded>|{window(&mutclock_us,base.limit_s).is_some_and(|limit|{released(binder,serial,whole,(&mutclock_us,limit),base.limit_s).0})};",
        "letwrote=held_to(device.step,device.bound.as_ref(),bound.as_ref().ok()).cloned();",
        "letrelease=|made:Option<&Recorded>|{lethand=|whole:Option<&Recorded>|handed(handed_serial(&device.serial,made),whole);held_or_kept(made.or(wrote.as_ref()),hand)};",
        "letadmitted=matchprelaunch(bound,custody,release){Ok(admitted)=>admitted,Err(reason)=>{drop(cycle);returnfailed(&reason);}};",
        submit,
    ];
    let places: Vec<usize> = order.iter().map(|text| at(text)).collect();
    assert!(
        places.windows(2).all(|pair| pair[0] < pair[1]),
        "{places:?}"
    );
    let submitted = body("\npub(crate) fn submitted(");
    for absent in ["run_words", "OWNER_CASE", "kind(binder("] {
        assert!(!launched.contains(absent), "{absent}");
        assert!(!submitted.contains(absent), "{absent}");
    }
    assert!(!submitted.contains("clock_us"), "{submitted}");
    let waited = "awaited((dir,base,ordinal),workload_sha256,units,clock)";
    assert_eq!(submitted.matches(waited).count(), 1, "{submitted}");
    assert_eq!(launched.matches("handed(").count(), 1, "{launched}");
    let started = body("\npub(crate) fn start_of(");
    let handed = "|exercise,held,manifest,units,binder,workload_sha256|{launched(var,held,binder,(exercise,manifest,workload_sha256),units,(clocks,host_time),(0,&host),)}";
    assert_eq!(started.matches(handed).count(), 1, "{started}");
    assert_eq!(started.matches("workload_sha256").count(), 2, "{started}");
    assert_eq!(launched.matches("workload_sha256").count(), 2, "{launched}");
    assert_eq!(
        submitted.matches("workload_sha256").count(),
        3,
        "{submitted}"
    );
    let passed = "letmutenv=unit_env(var,ordinal,workload_sha256);";
    assert_eq!(submitted.matches(passed).count(), 1, "{submitted}");
    for forwarded in [&made, &started, &launched, &submitted] {
        for read in [
            "snapshot(",
            "sha256_of(",
            "kinded(",
            ".loaded(",
            "admitted_workload(",
        ] {
            assert!(!forwarded.contains(read), "{read}: {forwarded}");
        }
    }
    for forwarded in [&started, &launched, &submitted] {
        assert!(!forwarded.contains("worded("), "{forwarded}");
    }
    assert_eq!(made.matches("worded(").count(), 1, "{made}");
    assert_eq!(made.matches("workload_sha256").count(), 4, "{made}");
    made_at("Ok((exercise,manifest,binder,workload_sha256,held))");
    made_at("let(exercise,manifest,binder,workload_sha256,held)=matchread{");
    let bound = [
        (
            &launched,
            "(exercise,manifest,workload_sha256):(&Exercise,&Manifest,&str),",
        ),
        (
            &submitted,
            "(base,ordinal,executable,workload_sha256):(&Base,u64,&str,&str),",
        ),
    ];
    for (span, binding) in bound {
        assert_eq!(span.matches(binding).count(), 1, "{binding}: {span}");
    }
    let worded = body("\nfn worded(");
    let once = concat!(
        "fnworded(exercise:&Exercise)->Result<(String,String),String>{",
        "letworkload=admitted_workload(exercise)?;",
        "let(word,_,_)=exercise.kinded(&workload,None)?;",
        "Ok((word,sha256_of(&workload)))",
    );
    assert_eq!(
        worded, once,
        "worded derives the kind and digest from one workload read"
    );
    assert_eq!(tokens(source).matches("Workload::parse(").count(), 0);
}

#[test]
fn stop_refuses_a_refused_caller_ahead_of_its_kind_s_factory_and_any_unit_act() {
    use super::binding::{Binder, Host};
    use super::commands::{Owner, stop_by};
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    let base = base(&state);
    let host = Host::system();
    let made = std::cell::Cell::new(0);
    let words = std::cell::RefCell::new(Vec::new());
    let kind = |binder: Binder, word: Option<&str>| -> Result<Box<dyn Owner>, String> {
        made.set(made.get() + 1);
        words.borrow_mut().push(word.map(str::to_owned));
        Ok(Box::new(binder))
    };
    let mut units = Counted(0);
    let exit = stop_by(
        &base,
        (euid(), (1000, &host)),
        &kind,
        &mut units,
        &mut stepping(100_000),
    );
    assert_eq!((exit, made.get(), units.0), (2, 0, 0));
    let listed = || -> Vec<_> {
        (std::fs::read_dir(&state).unwrap())
            .map(|entry| entry.unwrap().file_name())
            .collect()
    };
    assert!(listed().is_empty(), "a refused caller writes no file");
    let refusing = |_: Binder, word: Option<&str>| -> Result<Box<dyn Owner>, String> {
        made.set(made.get() + 1);
        words.borrow_mut().push(word.map(str::to_owned));
        Err("a refused kind".to_owned())
    };
    let admitted = ruled(&base, euid(), (0, &host));
    if let Err(why) = &admitted {
        eprintln!("skipped: the factory's refusal needs a caller the guard admits: {why}");
        return;
    }
    let readings = std::cell::Cell::new(0_u64);
    let mut clock = || {
        readings.set(readings.get() + 1);
        Some(readings.get() * 100_000)
    };
    let caller = (euid(), (0, &host));
    let exit = stop_by(&base, caller, &refusing, &mut units, &mut clock);
    let refused = (exit, made.get(), units.0, readings.get());
    assert_eq!(refused, (2, 1, 0, 0), "a kind refused at stop's first read");
    assert!(listed().is_empty(), "a refused kind takes no lock");
    let held = lifecycle(&state).unwrap();
    let exit = stop_by(&base, caller, &refusing, &mut units, &mut clock);
    let refused = (exit, made.get(), units.0, readings.get());
    assert_eq!(refused, (2, 2, 0, 0), "a refused kind beside a held lock");
    drop(held);
    assert_eq!(
        *words.borrow(),
        [None, None],
        "stop passes its factory no kind word"
    );
}

/// When a symlink loop makes the device directory unreadable, `stop_as` calls `kind` and uses `Units` for a separate state path. If the state path traverses the sibling `.device.staging.7` symlink, `stop_as` exits 2 before calling either factory.
#[test]
fn stop_goes_on_behind_an_unread_device_directory_and_refuses_a_staging_name_beside_it() {
    use super::binding::{Binder, Host};
    use super::commands::{Owner, stop_as};
    use super::inputs::Reader;
    use super::owner::{Overlap, overlap};
    struct Tallied<'c>(&'c std::cell::Cell<u32>);
    impl Units for Tallied<'_> {
        fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
            self.0.set(self.0.get() + 1);
            Ok(Vec::new())
        }

        fn stop(&mut self, _: &str, _: u64) -> Result<Stopped, String> {
            self.0.set(self.0.get() + 1);
            Ok(Stopped::Ended)
        }

        fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
            Ok(())
        }
    }
    let scratch = private_scratch();
    let root = scratch.path();
    let device = root.join("device");
    std::os::unix::fs::symlink(&device, &device).unwrap();
    let looping = std::fs::metadata(&device).unwrap_err().kind();
    let placed = |state: &Path| overlap(state, &device);
    let leading = root.join(".device.staging.7");
    std::os::unix::fs::symlink(root.join("elsewhere"), &leading).unwrap();
    let (apart, staged) = (root.join("state"), leading.join("state"));
    assert_eq!(placed(&apart), Overlap::DeviceUnread(looping), "premise");
    let host = Host::system();
    let stated = |state: &Path| {
        let mut vars = vars(state);
        vars.insert("KESTRIKE_CELL_LIMIT_S".to_owned(), "1".to_owned());
        vars
    };
    for state in [&apart, &root.join("elsewhere/state")] {
        std::fs::create_dir_all(state).unwrap();
        std::fs::set_permissions(state, Permissions::from_mode(0o700)).unwrap();
        let vars = stated(state);
        let reader = Reader(&|name| vars.get(name).map(std::ffi::OsString::from));
        let held = reader.stop_base_by(&placed).unwrap();
        if let Err(why) = ruled(&held, euid(), (0, &host)) {
            eprintln!("skipped: a stop past its guard needs a caller the guard admits: {why}");
            return;
        }
        let identity = super::record::identity(&held, SERIAL, "nvme1n1");
        state::publish(
            &scratch.held_at(state),
            super::record::IDENTITY,
            identity.as_bytes(),
        )
        .unwrap();
    }
    let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let (made, built, acts) = (
        std::cell::Cell::new(0),
        std::cell::Cell::new(0),
        std::cell::Cell::new(0),
    );
    let kind = |binder: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        made.set(made.get() + 1);
        let told = Told(binder, Ok(None), steps.clone(), Seams::default());
        Ok(Box::new(told))
    };
    let stop = |state: &Path| {
        let vars = stated(state);
        let units = |_: &super::inputs::Base| {
            built.set(built.get() + 1);
            Tallied(&acts)
        };
        let exit = stop_as(
            &|name| vars.get(name).map(std::ffi::OsString::from),
            &placed,
            (euid(), (0, &host)),
            &kind,
            units,
            &mut stepping(100_000),
        );
        (exit, made.take(), built.take(), acts.take() > 0)
    };
    assert_eq!(
        stop(&apart),
        (1, 2, 1, true),
        "an unread device directory: the stop ends its units, and no node returns inside the settle's window"
    );
    assert_eq!(
        stop(&staged),
        (2, 0, 0, false),
        "a linked staging name beside the unread device directory"
    );
}

#[test]
fn stop_settles_its_release_through_the_value_its_kind_s_factory_returns() {
    use super::binding::{Binder, Host};
    use super::commands::{Owner, stop_by};
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: stop's guard needs the host's PID namespace");
        return;
    }
    let scratch = private_scratch();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    let mut base = base(&state);
    base.limit_s = 1;
    if let Err(why) = ruled(&base, euid(), (0, &host)) {
        eprintln!("skipped: an accepted factory needs a caller the guard admits: {why}");
        return;
    }
    let identity = super::record::identity(&base, SERIAL, "nvme1n1");
    state::publish(
        &scratch.held_at(&state),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let words = std::cell::RefCell::new(Vec::new());
    let kind = |binder: Binder, word: Option<&str>| -> Result<Box<dyn Owner>, String> {
        words.borrow_mut().push(word.map(str::to_owned));
        Ok(Box::new(Told(
            binder,
            Ok(None),
            steps.clone(),
            Seams::default(),
        )))
    };
    let mut units = Counted(0);
    let exit = stop_by(
        &base,
        (euid(), (0, &host)),
        &kind,
        &mut units,
        &mut stepping(100_000),
    );
    let twice = [None, None];
    assert_eq!(*words.borrow(), twice, "a binder a read, with no kind word");
    assert!(units.0 > 0, "an accepted kind reaches the units");
    let read: &[&str] = match host.instance_and_boot() {
        Some(_) => &["state_dir", "held"],
        None => &["state_dir"],
    };
    let steps = steps.borrow();
    assert!(
        steps.starts_with(read),
        "the settle reads through the kind: {steps:?}"
    );
    let released = steps.iter().any(|step| step.starts_with("release"));
    assert!(!released, "no mapping stands: {steps:?}");
    assert_eq!(
        exit, 1,
        "no node of the fixture's serial returns inside the settle's window"
    );
}

#[test]
fn stop_releases_a_mapping_of_the_current_boot_on_the_value_its_kind_s_factory_returns() {
    use super::binding::{Binder, Host, mappings_path};
    use super::commands::{Owner, stop_by};
    let _quiet = super::binding::spawn_quiet();
    let system = Host::system();
    if system.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: stop's guard needs the host's PID namespace");
        return;
    }
    let scratch = private_scratch();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    let mut base = base(&state);
    base.limit_s = 1;
    if let Err(why) = ruled(&base, euid(), (0, &system)) {
        eprintln!("skipped: an accepted factory needs a caller the guard admits: {why}");
        return;
    }
    let (rooted, restored) = releasable_stop_fixture(&scratch, &base);
    let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let kind = |_: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        let binder = Binder::new(rooted.clone(), state.clone());
        Ok(Box::new(Told(
            binder,
            Ok(None),
            steps.clone(),
            Seams::default(),
        )))
    };
    let mut units = Counted(0);
    let exit = stop_by(
        &base,
        (euid(), (0, &system)),
        &kind,
        &mut units,
        &mut stepping(100_000),
    );
    let steps = steps.borrow();
    assert!(steps.starts_with(&["state_dir", "held"]), "{steps:?}");
    let releases = steps.iter().filter(|step| step.starts_with("release"));
    let releases: Vec<_> = releases.collect();
    assert_eq!(
        releases,
        [&"release_under whole"],
        "one release, on the kind"
    );
    assert!(!mappings_path(&state).exists(), "the record is released");
    assert_eq!(std::fs::read_to_string(restored).unwrap(), RESTORED);
    assert_eq!(
        exit, 1,
        "no node of the fixture's serial returns inside the settle's window"
    );
}

fn releasable_stop_fixture(
    scratch: &Scratch,
    base: &super::inputs::Base,
) -> (super::binding::Host, std::path::PathBuf) {
    use super::binding::held;
    use super::measure_steps_tests::made_host;
    let state = &base.state;
    let sample = Record::sample();
    let pair = sample.pair();
    let rooted = made_host(scratch.path(), pair.0, pair.1);
    sample.approved_on(&rooted).write(&scratch.held_at(state));
    let (record, current) = held(&locked(state), pair).unwrap().unwrap();
    assert!(current && record.serial() == SERIAL);
    planted(&rooted, "nvme1", record.bdf(), SERIAL, EBS);
    let restored = on_driver(&rooted, record.bdf(), "nvme");
    let identity = super::record::identity(base, SERIAL, "nvme1n1");
    state::publish(
        &scratch.held_at(state),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    (rooted, restored)
}

#[test]
fn stop_recovers_a_backspace_state_path_that_start_refuses() {
    stop_recovers_a_state_path_that_start_refuses("s\u{8}");
}

#[test]
fn stop_recovers_noncharacter_state_paths_that_start_refuses() {
    for leaf in ["s\u{fdd0}", "s\u{fffe}"] {
        stop_recovers_a_state_path_that_start_refuses(leaf);
    }
}

fn stop_recovers_a_state_path_that_start_refuses(leaf: &str) {
    use super::binding::{Binder, Host, mappings_path};
    use super::commands::{Owner, stop_by};
    let system = Host::system();
    if system.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the start and stop guards need the host's PID namespace");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let (scratch, mut vars) = launchable_in(private_scratch());
    assert_eq!(started_as(&vars, &system, Counted(0)), (7, 1, 1));
    let state = scratch.path().join(leaf);
    std::fs::rename(scratch.path().join("state"), &state).unwrap();
    vars.insert(
        "KESTRIKE_CELL_STATE".to_owned(),
        state.to_str().unwrap().to_owned(),
    );
    let stood = held_tree(scratch.path());
    let snapshots = SNAPSHOTS.get();
    assert_eq!(started_as(&vars, &system, Counted(0)), (2, 0, 0));
    assert_eq!(SNAPSHOTS.get(), snapshots, "start reads no workload");
    assert_eq!(stood.after(), stood.before, "start writes nothing");

    let mut base = base(&state);
    base.limit_s = 1;
    let (rooted, restored) = releasable_stop_fixture(&scratch, &base);
    let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let kind = |_: Binder, word: Option<&str>| -> Result<Box<dyn Owner>, String> {
        assert_eq!(word, None, "stop does not select by workload kind");
        let binder = Binder::new(rooted.clone(), state.clone());
        Ok(Box::new(Told(
            binder,
            Ok(None),
            steps.clone(),
            Seams::default(),
        )))
    };
    let unit = "made-run-1-4-1".to_owned();
    let mut units = Fake {
        live: vec![unit.clone()],
        stopped: Vec::new(),
        lingering: 0,
    };
    let exit = stop_by(
        &base,
        (euid(), (0, &system)),
        &kind,
        &mut units,
        &mut stepping(100_000),
    );
    assert_eq!(units.stopped, [unit], "stop ends the unit from the census");
    assert!(units.live.is_empty());
    let steps = steps.borrow();
    let releases = steps.iter().filter(|step| step.starts_with("release"));
    assert_eq!(releases.collect::<Vec<_>>(), [&"release_under whole"]);
    assert!(!mappings_path(&state).exists(), "stop releases the mapping");
    assert_eq!(std::fs::read_to_string(restored).unwrap(), RESTORED);
    assert_eq!(exit, 1, "the fixture has no returning block node");
}

#[test]
fn stop_s_release_polls_the_node_on_the_clock_stop_is_handed() {
    use super::binding::{Binder, Host, held, mappings_path};
    use super::commands::{Owner, stop_by};
    use super::measure_steps_tests::made_host;
    let _quiet = super::binding::spawn_quiet();
    let system = Host::system();
    if system.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: stop's guard needs the host's PID namespace");
        return;
    }
    let scratch = private_scratch();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    let mut base = base(&state);
    base.limit_s = 1;
    if let Err(why) = ruled(&base, euid(), (0, &system)) {
        eprintln!("skipped: an accepted factory needs a caller the guard admits: {why}");
        return;
    }
    let sample = Record::sample();
    let pair = sample.pair();
    let rooted = made_host(scratch.path(), pair.0, pair.1);
    sample.approved_on(&rooted).write(&scratch.held_at(&state));
    let (record, _) = held(&locked(&state), pair).unwrap().unwrap();
    planted(&rooted, "nvme1", record.bdf(), SERIAL, EBS);
    on_driver(&rooted, record.bdf(), "nvme");
    let identity = super::record::identity(&base, SERIAL, "nvme1n1");
    state::publish(
        &scratch.held_at(&state),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let steps = Steps::default();
    let kind = |_: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        let binder = Binder::new(rooted.clone(), state.clone());
        let seams = Seams {
            passed: &PAIRED,
            case: Some(PAIRED_CASE),
            ..Seams::default()
        };
        Ok(Box::new(Told(binder, Ok(None), steps.clone(), seams)))
    };
    let mut now = stepping(100_000);
    let mut clock = || {
        steps.borrow_mut().push("tick");
        now()
    };
    let exit = stop_by(
        &base,
        (euid(), (0, &system)),
        &kind,
        &mut Counted(0),
        &mut clock,
    );
    assert_eq!(exit, 1, "no node of the fixture's serial returns");
    assert!(!mappings_path(&state).exists(), "the record is released");
    let steps = steps.borrow();
    let at = steps.iter().position(|step| *step == "release_under whole");
    let behind = &steps[at.unwrap_or_else(|| panic!("{steps:?}"))..];
    let polled = behind.iter().filter(|step| **step == "tick").count();
    assert!(polled >= 2, "the release polls the handed clock: {steps:?}");
}

#[test]
fn a_failed_start_releases_through_unwound_alone_with_ceasing_s_result() {
    let source = include_str!("commands.rs");
    let tokens = |text: &str| crate::oracle::guard_tests::tokens(text).concat();
    let submitted = &source[source.find("\npub(crate) fn submitted(").unwrap()..];
    let submitted = tokens(&submitted[..submitted.find("\n}\n").unwrap()]);
    let launched =
        "letran=words.map_err(Unlaunched::Unstarted).and_then(|words|units.run(&words));";
    let behind = &submitted[submitted.find(launched).unwrap()..];
    let ends = "letErr(unopened)=write_open(opened)else{returnOk(());};";
    let unwinding = concat!(
        "letceasing=ceasing(ran.as_ref().err(),||{letlaunch=base.launch.as_ref();units.shows(&unit,&Reader(var).path(\"\")?,ordinal,launch)});",
        "letunwound=unwound(ceasing,(units,base,ordinal),&mut||clock(),release);",
        "Err(unopened.into_iter().chain(unwound.err()).collect())",
    );
    assert!(behind.ends_with(&format!("{ends}{unwinding}")), "{behind}");
    assert_eq!(behind.matches("release").count(), 1, "{behind}");
    assert_eq!(behind.matches("write_open(").count(), 1, "{behind}");
    let bound = &source[source.find("\npub(crate) fn submit_bound(").unwrap()..];
    let bound = tokens(&bound[..bound.find("\n}\n").unwrap()]);
    let passed = concat!(
        "letlimit_s=given.0.limit_s;",
        "letwrite_open=|opened|{letclock=&mut||clock();opened_by(opened,&mutPrintedWithin{clock,limit_s})};",
        "letrelease=|limit|{lettimed:Clock<'_>=(&mut||clock(),limit);released(binder,admitted.serial(),Some(admitted),timed,limit_s).0};",
        "submitted(var,binder,given,units,clock,write_open,release)",
    );
    assert!(bound.ends_with(passed), "{bound}");
    assert_eq!(behind.matches("return").count(), 1, "{behind}");
    assert_eq!(submitted.matches("told(").count(), 0, "{submitted}");
    let told = &source[source.find("\npub(crate) fn exit_told(").unwrap()..];
    let told = tokens(&told[..told.find("\n}\n").unwrap()]);
    let printing = concat!(
        "letErr(reasons)=unopenedelse{return0;};",
        "forwhyinreasons{told(format_args!(\"\"));}1",
    );
    assert!(told.ends_with(printing), "{told}");
    let prelaunch = &source[source.find("\npub(crate) fn prelaunch<").unwrap()..];
    let prelaunch = tokens(&prelaunch[..prelaunch.find("\n}\n").unwrap()]);
    let handing = concat!(
        "release(None);why}",
        "Err((why,standing))=>{let_=handed_back(standing,|wrote|Ok(release(wrote)));why}};",
        "Err(why)",
    );
    assert!(prelaunch.ends_with(handing), "{prelaunch}");
    assert_eq!(prelaunch.matches("told(").count(), 0, "{prelaunch}");

    let scratch = Scratch::new();
    let base = base(scratch.path());
    let mut unlisted = Unlisted::behind(0, &[]);
    let mut released = 0;
    let kept = unwound(
        Ok(Unit::Past),
        (&mut unlisted, &base, 1),
        &mut stepping(1_000),
        |_| {
            released += 1;
            true
        },
    );
    let why = kept.expect_err("a failed listing behind a launched unit");
    assert!(why.contains("systemctl list-units"), "{why}");
    assert!(why.contains("start releases nothing"), "{why}");
    assert_eq!((released, unlisted.stopped.len()), (0, 0));
}

struct Told<'h>(
    super::binding::Binder,
    Result<Option<String>, String>,
    std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>,
    Seams<'h>,
);

pub(super) struct Recording<'h> {
    pub(super) ran: Vec<Vec<String>>,
    shown: Vec<(String, std::path::PathBuf, u64)>,
    stopped: Vec<String>,
    journal: std::cell::RefCell<Vec<String>>,
    launch: &'h dyn Fn() -> Result<(), Unlaunched>,
    /// The environment a shown unit states, which `own_unit` then judges; with none, every shown unit is the start's own.
    environment: Option<String>,
}

impl<'h> Recording<'h> {
    pub(super) fn new(launch: &'h dyn Fn() -> Result<(), Unlaunched>) -> Self {
        Self {
            ran: Vec::new(),
            shown: Vec::new(),
            stopped: Vec::new(),
            journal: std::cell::RefCell::default(),
            launch,
            environment: None,
        }
    }
}

impl Units for Recording<'_> {
    fn active(&mut self, _: &str, limit: u64) -> Result<Vec<Live>, String> {
        self.journal.borrow_mut().push(format!("active {limit}"));
        Ok(Vec::new())
    }

    fn stop(&mut self, unit: &str, limit: u64) -> Result<Stopped, String> {
        self.journal.borrow_mut().push(format!("stop {limit}"));
        self.stopped.push(unit.to_owned());
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

impl super::units::Runner for Recording<'_> {
    fn run(&mut self, words: &[String]) -> Result<(), Unlaunched> {
        self.journal.borrow_mut().push("run".to_owned());
        self.ran.push(words.to_vec());
        (self.launch)()
    }

    fn deadline(&self) -> Result<u64, String> {
        self.journal.borrow_mut().push("deadline".to_owned());
        Ok(9 * 1_000_000)
    }

    fn shows(
        &mut self,
        unit: &str,
        state: &Path,
        ordinal: u64,
        launch: Option<&Launch>,
    ) -> Result<bool, String> {
        self.shown
            .push((unit.to_owned(), state.to_owned(), ordinal));
        Ok(match &self.environment {
            Some(environment) => own_unit(environment, state, ordinal, launch),
            None => true,
        })
    }
}

const PAIRED: [(&str, &str); 2] = [
    ("KESTRIKE_CELL_PAIRED_A", "first"),
    ("KESTRIKE_CELL_PAIRED_B", "second"),
];
const PAIRED_CASE: &str = "storage::paired::owner";
const EXECUTABLE: &str = "/opt/cell/cell-tests";
const LAUNCHED: &str = "made-run-1-4-1";

fn paired<'h>(
    bound: &Bound,
    steps: &std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>,
) -> Told<'h> {
    let seams = Seams {
        passed: &PAIRED,
        case: Some(PAIRED_CASE),
        ..Seams::default()
    };
    Told(bound.binder(), Ok(None), steps.clone(), seams)
}

type Steps = std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>;

fn launched_on<'h>(
    bound: &Bound,
    steps: &Steps,
    launch: &'h dyn Fn() -> Result<(), Unlaunched>,
    clock: &dyn Fn() -> Option<u64>,
) -> (i32, Recording<'h>) {
    let (unopened, units) = launched_under(bound, steps, launch, clock, |base| base);
    (exit_told(unopened), units)
}

/// `launched_under` submits the bound's unit under the base that `rebased` makes of the bound's own, and returns what `submit_bound` returned.
fn launched_under<'h>(
    bound: &Bound,
    steps: &Steps,
    launch: &'h dyn Fn() -> Result<(), Unlaunched>,
    clock: &dyn Fn() -> Option<u64>,
    rebased: impl FnOnce(super::inputs::Base) -> super::inputs::Base,
) -> (Result<(), Vec<String>>, Recording<'h>) {
    launched_shown(bound, steps, launch, clock, rebased, None)
}

/// `launched_shown` submits as [`launched_under`] does, over units whose shown unit states `environment`.
fn launched_shown<'h>(
    bound: &Bound,
    steps: &Steps,
    launch: &'h dyn Fn() -> Result<(), Unlaunched>,
    clock: &dyn Fn() -> Option<u64>,
    rebased: impl FnOnce(super::inputs::Base) -> super::inputs::Base,
    environment: Option<String>,
) -> (Result<(), Vec<String>>, Recording<'h>) {
    use super::commands::submit_bound;
    let (base, binding) = admitted_on(bound);
    let base = rebased(base);
    let vars = vars(&bound.state);
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let binder = paired(bound, steps);
    let mut units = Recording::new(launch);
    units.environment = environment;
    let snapshot = loaded_digest();
    let given = (&base, 1, EXECUTABLE, snapshot.as_str());
    let unopened = submit_bound(&var, &binder, given, &binding, &mut units, clock);
    (unopened, units)
}

/// A kind whose own variables hold the names of the launch data, whole and as the part of a name ahead of an `=`,
/// launches a unit with one ordinal and one workload digest, the ones `start` set, and with the kind's variables
/// of other names.
#[test]
fn a_kind_s_variables_replace_no_launch_data_of_start_in_the_unit_s_environment() {
    use super::commands::{kind_env, submit_bound};
    const UNSET: [&str; 5] = [
        "KESTRIKE_CELL_KEYS",
        "KESTRIKE_CELL_EVENT",
        "KESTRIKE_CELL_PEER_OPEN",
        "KESTRIKE_CELL_PEER_LEDGER",
        "KESTRIKE_CELL_ARM",
    ];
    const ALLOWANCE: &str = "KESTRIKE_ALLOW_NO_IOMMU";
    const LAUNCH_PAIR: [&str; 2] = ["KESTRIKE_CELL_LAUNCH", "KESTRIKE_CELL_STATE_ID"];
    const TAKEN: [(&str, &str); 19] = [
        (LAUNCH_PAIR[0], "fedcba9876543210fedcba9876543210"),
        (
            "KESTRIKE_CELL_LAUNCH=fedcba9876543210fedcba9876543210",
            "tail",
        ),
        (LAUNCH_PAIR[1], "1:1"),
        ("KESTRIKE_CELL_STATE_ID=1:1", "tail"),
        ("KESTRIKE_CELL_WORKLOAD_SHA256", "kind"),
        ("KESTRIKE_CELL_ORDINAL", "9"),
        ("KESTRIKE_CELL_WORKLOAD_SHA256=kind", "tail"),
        ("KESTRIKE_CELL_STATE", "/var/lib/kind"),
        (UNSET[0], "7"),
        ("KESTRIKE_CELL_KEYS=7", "tail"),
        (UNSET[1], "successor"),
        ("KESTRIKE_CELL_EVENT=successor", "tail"),
        (UNSET[2], "/var/lib/kind/open"),
        ("KESTRIKE_CELL_PEER_OPEN=/var/lib/kind/open", "tail"),
        (UNSET[3], "/var/lib/kind/ledger"),
        ("KESTRIKE_CELL_PEER_LEDGER=/var/lib/kind/ledger", "tail"),
        (ALLOWANCE, "1"),
        ("KESTRIKE_ALLOW_NO_IOMMU=1", "tail"),
        ("KESTRIKE_CELL_PAIRED_A", "first"),
    ];
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let (base, binding) = admitted_on(&bound);
    let vars = vars(&bound.state);
    let held: Vec<_> = UNSET.iter().filter_map(|name| vars.get(*name)).collect();
    assert!(held.is_empty(), "the starter sets none of {UNSET:?}");
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let seams = Seams {
        passed: &TAKEN,
        case: Some(PAIRED_CASE),
        ..Seams::default()
    };
    let binder = Told(bound.binder(), Ok(None), Steps::default(), seams);
    let launch = || Ok(());
    let mut units = Recording::new(&launch);
    let chosen = changed_digest();
    let given = (&base, 1, EXECUTABLE, chosen.as_str());
    let now = std::cell::Cell::new(0);
    let unopened = submit_bound(&var, &binder, given, &binding, &mut units, &|| {
        stepped(&now)
    });
    assert!(
        unopened.is_err(),
        "the wait ends with an absent open record"
    );
    let ahead = options(&units);
    let named = |name: &str| ahead.iter().filter(|word| word.starts_with(name)).count();
    let whole = |word: &str| ahead.iter().filter(|given| *given == word).count();
    let digest = format!("--setenv=KESTRIKE_CELL_WORKLOAD_SHA256={chosen}");
    assert_eq!(
        (
            named("--setenv=KESTRIKE_CELL_WORKLOAD_SHA256"),
            whole(&digest)
        ),
        (1, 1),
        "{ahead:?}"
    );
    let image = super::tools::built().unwrap();
    let image = format!("--setenv=KESTRIKE_CELL_IMAGE_SHA256={image}");
    assert_eq!(
        (named("--setenv=KESTRIKE_CELL_IMAGE_SHA256"), whole(&image)),
        (1, 1),
        "the SHA-256 of start's own executable: {ahead:?}"
    );
    assert_eq!(
        (
            named("--setenv=KESTRIKE_CELL_ORDINAL"),
            whole("--setenv=KESTRIKE_CELL_ORDINAL=1")
        ),
        (1, 1),
        "{ahead:?}"
    );
    let stated = format!("--setenv=KESTRIKE_CELL_STATE={}", bound.state.display());
    assert_eq!(
        (named("--setenv=KESTRIKE_CELL_STATE"), whole(&stated)),
        (1, 1),
        "{ahead:?}"
    );
    let allowed = usize::from(super::device::no_iommu_allowed());
    let counted = |name: &&str| named(&format!("--setenv={name}"));
    let words: Vec<usize> = UNSET.iter().chain([&ALLOWANCE]).map(counted).collect();
    assert_eq!(
        (words, whole("--setenv=KESTRIKE_ALLOW_NO_IOMMU=1")),
        (vec![0, 0, 0, 0, 0, allowed], allowed),
        "the unit's words of each name that the starter leaves unset, then of the allowance, which stands once \
         where the starter holds it: {ahead:?}"
    );
    let launched: Vec<usize> = LAUNCH_PAIR.iter().map(counted).collect();
    assert_eq!(
        (&base.launch, launched),
        (&None, vec![0, 0]),
        "a start with no launch sets neither variable of a launch: {ahead:?}"
    );
    assert_eq!(
        whole("--setenv=KESTRIKE_CELL_PAIRED_A=first"),
        1,
        "a variable of the kind's own name: {ahead:?}"
    );

    const OWNED: [&str; 18] = [
        "KESTRIKE_CELL_LAUNCH",
        "KESTRIKE_CELL_STATE_ID",
        "KESTRIKE_CELL_RUN",
        "KESTRIKE_CELL_CYCLE",
        "KESTRIKE_CELL_DEVICE",
        "KESTRIKE_CELL_BYTES",
        "KESTRIKE_CELL_STATE",
        "KESTRIKE_CELL_LIMIT_S",
        "KESTRIKE_CELL_WC_MANIFEST",
        "KESTRIKE_CELL_WORKLOAD",
        "KESTRIKE_CELL_SEED",
        "KESTRIKE_CELL_KEYS",
        "KESTRIKE_CELL_ORDINAL",
        "KESTRIKE_CELL_WORKLOAD_SHA256",
        "KESTRIKE_CELL_EVENT",
        "KESTRIKE_CELL_PEER_OPEN",
        "KESTRIKE_CELL_PEER_LEDGER",
        "KESTRIKE_ALLOW_NO_IOMMU",
    ];
    let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    for owned in OWNED {
        let near = [
            pair(&format!("{owned}_X"), "1"),
            pair(&owned[..owned.len() - 1], "2"),
            pair(&owned.to_lowercase(), "3"),
            pair("", "4"),
        ];
        let passed = vec![
            near[0].clone(),
            pair(owned, "kind"),
            near[1].clone(),
            pair(&format!("{owned}=kind"), "tail"),
            near[2].clone(),
            pair(&format!("{owned}="), ""),
            near[3].clone(),
        ];
        assert_eq!(
            kind_env(passed),
            near,
            "{owned}: the kind's other names, in the kind's order"
        );
    }
}

#[test]
fn start_unsets_in_the_unit_each_name_it_owns_and_leaves_unset() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    use super::commands::submit_bound;
    const UNSET: &str = "--property=UnsetEnvironment=";
    const WITHHELD: [&str; 7] = [
        "KESTRIKE_CELL_EVENT",
        "KESTRIKE_CELL_ARM",
        "KESTRIKE_CELL_PEER_OPEN",
        "KESTRIKE_CELL_PEER_LEDGER",
        "KESTRIKE_CELL_BOUNDARY",
        "KESTRIKE_CELL_LAUNCH",
        "KESTRIKE_CELL_STATE_ID",
    ];
    let _quiet = super::binding::spawn_quiet();
    let allowance = (!super::device::no_iommu_allowed()).then_some("KESTRIKE_ALLOW_NO_IOMMU");
    let launched_as = |change: &dyn Fn(&mut HashMap<String, OsString>),
                       (passed, reads): (&[(&str, &str)], &[&str])| {
        let bound = Bound::on("nvme");
        let (base, binding) = admitted_on(&bound);
        let starter = vars(&bound.state).into_iter();
        let mut vars: HashMap<_, _> = starter.map(|(name, value)| (name, value.into())).collect();
        change(&mut vars);
        let var = |name: &str| vars.get(name).cloned();
        let seams = Seams {
            passed,
            reads,
            case: Some(PAIRED_CASE),
            ..Seams::default()
        };
        let binder = Told(bound.binder(), Ok(None), Steps::default(), seams);
        let launch = || Ok(());
        let mut units = Recording::new(&launch);
        let digest = loaded_digest();
        let given = (&base, 1, EXECUTABLE, digest.as_str());
        let now = std::cell::Cell::new(0);
        let unopened = submit_bound(&var, &binder, given, &binding, &mut units, &|| {
            stepped(&now)
        });
        assert!(
            unopened.is_err(),
            "the wait ends with an absent open record"
        );
        options(&units)
    };
    let launched =
        |change: &dyn Fn(&mut HashMap<String, OsString>)| launched_as(change, (&PAIRED, &[]));
    let read_as = |ahead: &[String], unset: &[&str], passed: &[(&str, &str)], row: &str| {
        let mut named: Vec<_> = (ahead.iter())
            .filter_map(|word| word.strip_prefix(UNSET))
            .collect();
        named.sort_unstable();
        let owned = unset.iter().copied().chain(WITHHELD).chain(allowance);
        let mut owned: Vec<_> = owned.collect();
        owned.sort_unstable();
        assert_eq!(
            named, owned,
            "{row}: one property for each name that start owns and leaves unset: {ahead:?}"
        );
        let set = |name: &str| {
            let set = format!("--setenv={name}=");
            ahead.iter().any(|word| word.starts_with(&set))
        };
        let both: Vec<_> = named.iter().filter(|name| set(name)).collect();
        assert!(both.is_empty(), "{row}: {both:?} unset and set: {ahead:?}");
        for (name, value) in passed {
            let kind = format!("--setenv={name}={value}");
            let stands = ahead.iter().filter(|word| **word == kind).count();
            assert_eq!(stands, 1, "{row}: {kind}: {ahead:?}");
        }
    };
    let read = |ahead: &[String], unset: &[&str], row: &str| read_as(ahead, unset, &PAIRED, row);
    let whole = |ahead: &[String], word: &str| ahead.iter().filter(|given| *given == word).count();

    let ahead = launched(&|_| ());
    read(
        &ahead,
        &["KESTRIKE_CELL_KEYS"],
        "the key count left to its default",
    );

    let ahead = launched(&|vars| {
        vars.insert("KESTRIKE_CELL_KEYS".to_owned(), "7".into());
        vars.remove("KESTRIKE_CELL_SEED").unwrap();
    });
    read(&ahead, &["KESTRIKE_CELL_SEED"], "a key count and no seed");
    assert_eq!(
        whole(&ahead, "--setenv=KESTRIKE_CELL_KEYS=7"),
        1,
        "{ahead:?}"
    );

    let ahead = launched(&|vars| {
        let seed = OsString::from_vec(vec![0xff]);
        vars.insert("KESTRIKE_CELL_SEED".to_owned(), seed).unwrap();
    });
    let unset = ["KESTRIKE_CELL_KEYS", "KESTRIKE_CELL_SEED"];
    read(&ahead, &unset, "a seed that is no UTF-8 text");

    const VOLUME: &str = "KESTRIKE_CELL_VOLUME";
    const SERIAL: &str = "KESTRIKE_CELL_SERIAL";
    let reads = [VOLUME, SERIAL];
    let hdd = [(VOLUME, "vol0123456789abcdef0")];
    let ahead = launched_as(&|_| (), (&hdd, &reads));
    let unset = ["KESTRIKE_CELL_KEYS", SERIAL];
    read_as(
        &ahead,
        &unset,
        &hdd,
        "an hdd kind that reads the serial and passes none",
    );
    assert_eq!(whole(&ahead, &format!("{UNSET}{SERIAL}")), 1, "{ahead:?}");
    let serial = format!("--setenv={SERIAL}=");
    assert!(
        !ahead.iter().any(|word| word.starts_with(&serial)),
        "{ahead:?}"
    );

    let nvme = [(VOLUME, "kestrike-vol0123456789abcdef0"), (SERIAL, "S0123")];
    let ahead = launched_as(&|_| (), (&nvme, &reads));
    let unset = ["KESTRIKE_CELL_KEYS"];
    read_as(&ahead, &unset, &nvme, "an nvme kind that passes both names");
    for name in reads {
        assert_eq!(whole(&ahead, &format!("{UNSET}{name}")), 0, "{ahead:?}");
    }
    let source = include_str!("commands.rs");
    for spelled in ["VOLUME", "SERIAL"] {
        assert!(!source.contains(spelled), "commands.rs spells {spelled}");
    }
}

fn options(units: &Recording<'_>) -> Vec<String> {
    lane(&units.ran, PAIRED_CASE)
}

fn lane(ran: &[Vec<String>], case: &str) -> Vec<String> {
    let [words] = ran else {
        panic!("one run: {ran:?}")
    };
    let at = words.iter().position(|word| word == EXECUTABLE);
    let (ahead, lane) = words.split_at(at.unwrap_or_else(|| panic!("{words:?}")));
    let lane_words = [
        EXECUTABLE,
        "--exact",
        case,
        "--test-threads=1",
        "--ignored",
        "--nocapture",
    ];
    assert_eq!(lane, lane_words.map(str::to_owned), "{words:?}");
    let flags = ["--collect", "--quiet"];
    let options = ["--unit=", "--property=", "--setenv="];
    let known = |word: &String| {
        flags.contains(&word.as_str()) || options.iter().any(|option| word.starts_with(option))
    };
    assert!(ahead.iter().all(known), "{words:?}");
    ahead.to_vec()
}

/// A launch whose wait ends with an empty listing and an absent open record submits one unit with the kind's two
/// variables and the ordinal once each, and its unwind stops that unit. The starter forwards
/// `KESTRIKE_ALLOW_NO_IOMMU` to the unit exactly once if and only if its value is `1`.
#[test]
fn start_submits_one_unit_with_its_kind_s_variables_once_and_unwinds_that_unit() {
    const NO_IOMMU: &str = "KESTRIKE_CELL_CASE_NO_IOMMU_LAUNCH";
    let quiet = super::binding::spawn_quiet();
    if let Some(dir) = std::env::var_os(NO_IOMMU) {
        let bound = Bound::on("nvme");
        let now = std::cell::Cell::new(0);
        let (_, units) = launched_on(&bound, &Steps::default(), &|| Ok(()), &|| stepped(&now));
        let words = options(&units);
        assert!(words.iter().all(|word| !word.contains('\0')), "{words:?}");
        let options = words.join("\0");
        super::owner_tests::put(&Path::new(&dir).join("options"), options.as_bytes()).unwrap();
        return;
    }
    let bound = Bound::on("nvme");
    let steps = Steps::default();
    let launch = || Ok(());
    let now = std::cell::Cell::new(0);
    let (exit, units) = launched_on(&bound, &steps, &launch, &|| stepped(&now));
    assert_eq!(exit, 1, "the wait ends with an absent open record");
    let journal = units.journal.borrow().clone();
    let asked = [
        "run",
        "deadline",
        "active 9000000",
        "stop 4000000",
        "active 4000000",
    ];
    let asked = asked.map(str::to_owned);
    assert_eq!(journal, asked, "{journal:?}");
    let ahead = options(&units);
    let count = |word: &str| ahead.iter().filter(|given| *given == word).count();
    let named = |name: &str| ahead.iter().filter(|word| word.starts_with(name)).count();
    assert_eq!(named("--unit="), 1, "{ahead:?}");
    assert_eq!(count(&format!("--unit={LAUNCHED}")), 1, "{ahead:?}");
    // A base of no launch hands the unit no launch, so the starter's own two variables stay with the starter.
    let handed = launch_at(&bound.state)
        .unwrap()
        .passed()
        .map(|(name, _)| name);
    for name in &handed {
        assert_eq!(named(&format!("--setenv={name}=")), 0, "{ahead:?}");
    }
    let starter = vars(&bound.state).into_iter();
    let starter = starter.filter(|(name, _)| !handed.contains(name));
    let ordinal = ("KESTRIKE_CELL_ORDINAL".to_owned(), "1".to_owned());
    let chosen = ("KESTRIKE_CELL_WORKLOAD_SHA256".to_owned(), loaded_digest());
    let paired = PAIRED.map(|(name, value)| (name.to_owned(), value.to_owned()));
    for (name, value) in starter.chain([ordinal, chosen]).chain(paired) {
        assert_eq!(count(&format!("--setenv={name}={value}")), 1, "{ahead:?}");
        assert_eq!(named(&format!("--setenv={name}=")), 1, "{ahead:?}");
    }
    let stated = format!("--setenv=KESTRIKE_CELL_STATE={}", bound.state.display());
    assert_eq!(count(&stated), 1, "{ahead:?}");
    assert_eq!(named("--property=TimeoutStopSec="), 1, "{ahead:?}");
    assert_eq!(count("--property=TimeoutStopSec=1000ms"), 1, "{ahead:?}");
    let shown = [(LAUNCHED.to_owned(), bound.state.clone(), 1)];
    assert_eq!(units.shown, shown, "shows names the submitted unit");
    assert_eq!(
        units.stopped,
        [LAUNCHED],
        "the unwind stops the submitted unit"
    );
    assert_eq!(
        bound.record(),
        None,
        "the unwind released the admitted record"
    );
    let released = released_steps(&steps);
    assert_eq!(released, ["release_under whole"], "{:?}", steps.borrow());
    assert_eq!(
        now.get(),
        8_000_000,
        "the wait, the unwind and the release read the handed clock alone"
    );

    let bound = Bound::on("nvme");
    let steps = Steps::default();
    let (exit, units) = launched_on(&bound, &steps, &launch, &|| None);
    assert_eq!(exit, 1, "an unreadable clock");
    let stated = format!("--setenv=KESTRIKE_CELL_STATE={}", bound.state.display());
    let ahead = options(&units);
    assert_eq!(ahead.iter().filter(|word| **word == stated).count(), 1);
    assert_eq!(units.shown, [(LAUNCHED.to_owned(), bound.state.clone(), 1)]);
    assert!(units.stopped.is_empty(), "{:?}", units.stopped);
    assert!(released_steps(&steps).is_empty(), "{:?}", steps.borrow());
    assert!(
        bound.record().is_some(),
        "an unreadable clock releases nothing"
    );

    drop(quiet);
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "start_submits_one_unit_with_its_kind_s_variables_once_and_unwinds_that_unit",
    );
    for (allowed, entries) in [(None, 0), (Some("0"), 0), (Some("1"), 1)] {
        let scratch = Scratch::new();
        let ended = child_of(case, |child| {
            child.env(NO_IOMMU, scratch.path());
            child.env_remove("KESTRIKE_ALLOW_NO_IOMMU");
            if let Some(value) = allowed {
                child.env("KESTRIKE_ALLOW_NO_IOMMU", value);
            }
            child.stderr(std::process::Stdio::null());
        });
        let read = std::fs::read_to_string(scratch.path().join("options"));
        let ahead = read.unwrap_or_else(|error| panic!("{allowed:?}: {error}: {ended}"));
        let words: Vec<&str> = ahead.split('\0').collect();
        let count = |entry: &str| words.iter().filter(|word| word.starts_with(entry)).count();
        let whole = words
            .iter()
            .filter(|word| **word == "--setenv=KESTRIKE_ALLOW_NO_IOMMU=1");
        assert_eq!(whole.count(), entries, "{allowed:?}: {words:?}");
        let named = count("--setenv=KESTRIKE_ALLOW_NO_IOMMU=");
        assert_eq!(named, entries, "{allowed:?}: {words:?}");
        assert_eq!(count("--unit="), 1, "{allowed:?}: {words:?}");
        let unset = "--property=UnsetEnvironment=KESTRIKE_ALLOW_NO_IOMMU";
        let unset = words.iter().filter(|word| **word == unset);
        assert_eq!(unset.count(), 1 - entries, "{allowed:?}: {words:?}");
        let stated = words.iter().filter(|word| word.contains("ALLOW_NO_IOMMU"));
        assert_eq!(stated.count(), 1, "{allowed:?}: {words:?}");
        assert!(ended.success(), "{allowed:?}: {ended}");
    }
}

#[test]
fn start_accepts_an_open_record_read_ahead_of_the_runner_s_deadline_alone() {
    let _quiet = super::binding::spawn_quiet();
    for (from, accepted) in [(7_000_000, true), (8_000_000, false), (9_000_000, false)] {
        let bound = Bound::on("nvme");
        let steps = Steps::default();
        let (exit, shown, stopped) = owner_confirmed(&bound, &steps, &loaded_digest(), from);
        let released = released_steps(&steps);
        match accepted {
            true => {
                assert_eq!(exit, 0, "{from}");
                assert!(shown == 0 && stopped.is_empty(), "{from}");
                assert!(released.is_empty(), "{:?}", steps.borrow());
                assert!(bound.record().is_some(), "the owner keeps the record");
            }
            false => {
                assert_eq!(exit, 1, "the record stands at or past the deadline");
                assert_eq!(stopped, [LAUNCHED], "{from}");
                assert_eq!(released, ["release_under whole"], "{:?}", steps.borrow());
                assert_eq!(bound.record(), None, "{from}");
            }
        }
    }
}

fn owner_confirmed(
    bound: &Bound,
    steps: &Steps,
    loaded: &str,
    from: u64,
) -> (i32, usize, Vec<String>) {
    let now = std::cell::Cell::new(from);
    owner_confirmed_on(bound, steps, loaded, &|| stepped(&now))
}

fn owner_confirmed_on(
    bound: &Bound,
    steps: &Steps,
    loaded: &str,
    clock: &dyn Fn() -> Option<u64>,
) -> (i32, usize, Vec<String>) {
    let planted = || {
        let base = base(&bound.state);
        let ready = super::inputs::Base {
            state: bound.held(),
            ..base.clone()
        };
        readied(&ready, 1, loaded)?;
        let open = open_record(&base, 1, &opened(Opened::Warm));
        state::publish(&bound.held(), &record_name("open", 1), open.as_bytes())
    };
    let launch = || planted().map_err(|error| Unlaunched::Unknown(format!("{error:?}")));
    let (exit, units) = launched_on(bound, steps, &launch, clock);
    (exit, units.shown.len(), units.stopped)
}

pub(crate) const DIGEST_LAUNCH: &str = "KESTRIKE_CELL_CASE_DIGEST_LAUNCH";
pub(crate) const ENDED: &str = "ENDED";
const ERR_BYTES: u64 = 1 << 20;

struct Held(std::fs::File);

impl Held {
    fn of(scratch: &Scratch) -> Self {
        Self(directory_held(scratch.path()))
    }

    fn at(&self, name: &str) -> std::path::PathBuf {
        within(&self.0).join(name)
    }

    fn names(&self) -> Vec<String> {
        let listed = std::fs::read_dir(self.at(".")).unwrap();
        let name = |entry: std::io::Result<std::fs::DirEntry>| {
            let name = entry.unwrap().file_name();
            name.into_string().unwrap()
        };
        let mut names: Vec<String> = listed.map(name).collect();
        names.sort();
        names
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Planted {
    Nothing,
    /// The case plants a decoy `ended` file and renames an empty file over `err`.
    Decoys,
    /// The case moves the held directory aside, creates an empty directory at `scratch.path()`, and plants the `Decoys` files in the held directory.
    DecoysBehindASubstitute,
}

fn confirmed_in_child(case: &str, loaded: &str) -> Option<(String, String, String)> {
    confirmed_in_child_beside(case, loaded, Planted::Nothing)
}

fn digest_child_ended(loaded: &str, released: &dyn Fn()) -> String {
    digest_child_beside(loaded, released).0
}

/// The result line of a digest child, with the device and inode of the directory its bound fixture's scratch
/// stands in, read while the fixture stands.
fn digest_child_beside(loaded: &str, released: &dyn Fn()) -> (String, (u64, u64)) {
    use std::os::unix::fs::MetadataExt;
    let _quiet = super::binding::spawn_quiet();
    let (bound, steps) = (Bound::on("nvme"), Steps::default());
    let beside = bound.state.parent().and_then(Path::parent).unwrap();
    let beside = beside.metadata().unwrap();
    let (now, marked) = (std::cell::Cell::new(0), std::cell::Cell::new(false));
    let clock = || {
        if !marked.get() && !released_steps(&steps).is_empty() {
            marked.set(true);
            released();
        }
        stepped(&now)
    };
    let (exit, shown, stopped) = owner_confirmed_on(&bound, &steps, loaded, &clock);
    let released = released_steps(&steps);
    let standing = bound.record().is_some();
    let ended = format!("{exit} {shown} {stopped:?} {released:?} {standing}");
    (ended, (beside.dev(), beside.ino()))
}

#[test]
fn the_digest_child_marks_the_unwind_once_and_accepts_a_match_without_a_mark() {
    for (loaded, expected_exit, expected_calls) in
        [(loaded_digest(), "0", 0), (changed_digest(), "1", 1)]
    {
        let calls = std::cell::Cell::new(0);
        let ended = digest_child_ended(&loaded, &|| calls.set(calls.get() + 1));
        assert_eq!(ended.split_once(' ').unwrap().0, expected_exit, "{ended}");
        assert_eq!(calls.get(), expected_calls, "release callback: {ended}");
    }
}

fn read_kept_stream(mut kept: &std::fs::File) -> std::io::Result<String> {
    use std::io::{Error, ErrorKind, Read, Seek};

    kept.rewind()?;
    let mut bytes = Vec::new();
    kept.take(ERR_BYTES + 1).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap() > ERR_BYTES {
        return Err(Error::new(
            ErrorKind::InvalidData,
            format!("the kept stream exceeds {ERR_BYTES} bytes"),
        ));
    }
    String::from_utf8(bytes).map_err(|why| Error::new(ErrorKind::InvalidData, why))
}

#[test]
fn digest_capture_reads_at_most_one_byte_past_its_limit() {
    use std::io::{Seek, Write};

    let scratch = Scratch::new();
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(scratch.path().join("err"))
        .unwrap();
    let accepted = "x".repeat(usize::try_from(ERR_BYTES).unwrap());
    file.write_all(accepted.as_bytes()).unwrap();
    assert!(read_kept_stream(&file).unwrap() == accepted);
    file.write_all(&[0xff, 0xff]).unwrap();
    let why = read_kept_stream(&file).unwrap_err();
    assert_eq!(
        why.to_string(),
        format!("the kept stream exceeds {ERR_BYTES} bytes")
    );
    assert_eq!(
        file.stream_position().unwrap(),
        ERR_BYTES + 1,
        "read stops at the first byte over the limit"
    );
}

/// One `Held` descriptor anchors the creation of `err` and the decoys' installation, so both reach the held directory after its name moves. The case reads `ENDED` from the child's captured output and the error stream from `kept`, which refers to the created file after a decoy replaces `err`.
fn confirmed_in_child_beside(
    case: &str,
    loaded: &str,
    planted: Planted,
) -> Option<(String, String, String)> {
    if let Some(marker) = std::env::var_os(DIGEST_LAUNCH) {
        let root = Path::new(&marker);
        match root.is_absolute().then(|| root.symlink_metadata()) {
            Some(Ok(meta)) if meta.is_dir() => {}
            Some(Err(why)) => panic!("{DIGEST_LAUNCH}: inspect scratch directory {root:?}: {why}"),
            _ => panic!("{DIGEST_LAUNCH}: expected an absolute scratch directory, got {root:?}"),
        }
        use std::os::unix::fs::MetadataExt;
        assert_eq!(
            std::env::temp_dir(),
            root,
            "the digest child's temporary directory is the scratch its parent made for it"
        );
        let (ended, stood) = digest_child_beside(loaded, &|| ());
        let made = root.metadata().unwrap();
        assert_eq!(
            stood,
            (made.dev(), made.ino()),
            "the digest child's bound fixture stood in the scratch its parent made for it"
        );
        super::measure::tagged(&mut std::io::stdout().lock(), ENDED, &ended).unwrap();
        return None;
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let held = Held::of(&scratch);
    use super::device_tests::Substituted;
    let fixtures =
        (planted == Planted::DecoysBehindASubstitute).then(|| (Scratch::new(), Scratch::new()));
    let names = fixtures.as_ref();
    let names = names.map(|(aside, other)| (aside.path().join("held"), other.path()));
    let names = names.as_ref();
    let substituted = names.map(|(moved, with)| Substituted::new(scratch.path(), moved, with));
    let mut created = std::fs::OpenOptions::new();
    let created = created.read(true).write(true).create_new(true);
    let err = created.open(held.at("err")).unwrap();
    let kept = err.try_clone().unwrap();
    // The child's temporary directory is a scratch of this case's own that no row substitutes, so the child's
    // fixtures stand in a directory this case removes.
    let fixtures = Scratch::new();
    let (status, out) = child_read(
        case,
        |child| {
            child.env(DIGEST_LAUNCH, fixtures.path()).stderr(err);
            child.env("TMPDIR", fixtures.path());
        },
        true,
    );
    let left: Vec<std::ffi::OsString> = std::fs::read_dir(fixtures.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert!(
        left.is_empty(),
        "{case}: the child that ended with {status} left fixtures in its scratch: {left:?}"
    );
    if planted != Planted::Nothing {
        for (name, decoy) in [("ended", "0 0 [] [] true"), ("err", "")] {
            let made = held.at(&format!("{name}.decoy"));
            super::owner_tests::put(&made, decoy.as_bytes()).unwrap();
            std::fs::rename(made, held.at(name)).unwrap();
        }
        let stand = "the decoys stand in the held directory";
        assert_eq!(held.names(), ["ended", "err"], "{case}: {stand}");
    }
    if substituted.is_some() {
        let substitute = std::fs::read_dir(scratch.path()).unwrap().count();
        assert_eq!(substitute, 0, "{case}: the substitute stays empty");
    }
    let err = read_kept_stream(&kept).unwrap_or_else(|why| panic!("{case}: {why}"));
    assert!(status.success(), "{case}: {status}\n{err}");
    let [ended] = lines_of(&out, ENDED)[..] else {
        panic!("{case}: one {ENDED} line: {out}\n{err}")
    };
    Some((ended.to_owned(), out, err))
}

pub(crate) fn lines_of<'o>(out: &'o str, tag: &str) -> Vec<&'o str> {
    let prefix = format!("{tag} ");
    let lines = out.lines().filter_map(|line| line.strip_prefix(&prefix));
    lines.collect()
}

fn open_lines(out: &str) -> Vec<&str> {
    lines_of(out, "OPEN")
}

fn unwound_with_no_open_line((ended, out, err): &(String, String, String)) {
    let unwound = format!("1 1 [\"{LAUNCHED}\"] [\"release_under whole\"] false");
    assert_eq!(*ended, unwound, "{err}");
    assert_eq!(open_lines(out), Vec::<&str>::new(), "{out}");
    let named = "KESTRIKE_CELL_WORKLOAD: the owner of start 1 loaded another workload";
    assert_eq!(err.matches(named).count(), 1, "{err}");
}

fn changed_digest() -> String {
    let changed = include_str!("fixtures/workload.json").replace("[1, 3]", "[3, 1]");
    let loaded = super::tools::sha256_of(changed.as_bytes());
    assert_ne!(loaded, loaded_digest());
    loaded
}

#[test]
fn start_exits_1_with_no_open_line_where_its_owner_confirms_another_workload_than_start_read() {
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "start_exits_1_with_no_open_line_where_its_owner_confirms_another_workload_than_start_read",
    );
    let Some(read) = confirmed_in_child(case, &changed_digest()) else {
        return;
    };
    unwound_with_no_open_line(&read);
}

/// `FullOut` redirects standard output to a full pipe and keeps the read end open, so a write to descriptor 1
/// waits for room. Dropping `FullOut` restores the original standard output.
struct FullOut {
    first: std::os::fd::OwnedFd,
    _pipe: std::io::PipeReader,
}

impl FullOut {
    fn begin(case: &str) -> Self {
        use std::os::fd::{AsFd, AsRawFd};
        let (pipe, out) = std::io::pipe().unwrap();
        assert!(topped_up(case, &mut filler_of(&out)) > 0, "{case}");
        let first = std::io::stdout().as_fd().try_clone_to_owned().unwrap();
        // SAFETY: Both descriptors are open across the call, and `dup2` accesses only the descriptor table.
        let put = unsafe { libc::dup2(out.as_raw_fd(), libc::STDOUT_FILENO) };
        assert_eq!(put, libc::STDOUT_FILENO, "{case}: the full pipe's dup2");
        Self { first, _pipe: pipe }
    }
}

impl Drop for FullOut {
    fn drop(&mut self) {
        use std::os::fd::AsRawFd;
        // SAFETY: Both descriptors are open across the call, and `dup2` accesses only the descriptor table.
        let put = unsafe { libc::dup2(self.first.as_raw_fd(), libc::STDOUT_FILENO) };
        assert_eq!(put, libc::STDOUT_FILENO, "the first descriptor 1's dup2");
    }
}

/// When the `OPEN` write times out on a full pipe, the start command ends its unit, releases the device, and
/// exits with status 1. Standard output contains zero `OPEN` lines.
#[test]
fn a_start_whose_open_line_finds_standard_output_full_ends_its_unit_and_hands_the_device_back() {
    const FULL_OUT: &str = "KESTRIKE_CELL_CASE_FULL_OUT";
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_start_whose_open_line_finds_standard_output_full_ends_its_unit_and_hands_the_device_back",
    );
    if std::env::var_os(FULL_OUT).is_some() {
        let full = FullOut::begin(case);
        let ended = digest_child_ended(&loaded_digest(), &|| ());
        drop(full);
        super::measure::tagged(&mut std::io::stdout().lock(), ENDED, &ended).unwrap();
        return;
    }
    let (out, err) = full_out_child(case, FULL_OUT);
    let unwound = format!("1 1 [\"{LAUNCHED}\"] [\"release_under whole\"] false");
    assert_eq!(lines_of(&out, ENDED), [unwound.as_str()], "{out}\n{err}");
    assert_eq!(open_lines(&out), Vec::<&str>::new(), "{out}");
    assert_eq!(lines_of(&out, "RELEASE"), Vec::<&str>::new(), "{out}");
    assert_eq!(
        err.matches("cell: standard output: TimedOut").count(),
        2,
        "the OPEN line's write and the RELEASE line's: {err}"
    );
}

fn full_out_child(case: &str, name: &str) -> (String, String) {
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let err = std::fs::File::create_new(scratch.path().join("err")).unwrap();
    let kept = err.try_clone().unwrap();
    let (status, out) = child_read(
        case,
        |child| {
            child.env(name, "1").stderr(err);
        },
        true,
    );
    let err = read_kept_stream(&kept).unwrap_or_else(|why| panic!("{case}: {why}"));
    assert!(status.success(), "{case}: {status}\n{err}");
    for root in lines_of(&out, TAKEN) {
        println!("\n{TAKEN} {root}");
    }
    (out, err)
}

const STOP_SKIPPED: &str = "skipped: stop's release needs a caller the guard admits";
const TAKEN: &str = "TAKEN";

/// When stop's `RELEASE` write times out on a full pipe, `stop_by` returns 1 and the lifecycle lock is free. The kind's release runs once, the mappings record is gone, and standard output contains zero `RELEASE` lines.
#[test]
fn a_stop_whose_release_line_finds_standard_output_full_returns_with_the_lifecycle_lock_free() {
    use super::binding::{Binder, Host, mappings_path};
    use super::commands::{Owner, stop_by};
    const FULL_OUT: &str = "KESTRIKE_CELL_CASE_FULL_OUT_STOP";
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_stop_whose_release_line_finds_standard_output_full_returns_with_the_lifecycle_lock_free",
    );
    if std::env::var_os(FULL_OUT).is_some() {
        let _quiet = super::binding::spawn_quiet();
        let system = Host::system();
        let scratch = private_scratch();
        let root = scratch.path().to_str().unwrap();
        super::measure::tagged(&mut std::io::stdout().lock(), TAKEN, root).unwrap();
        let state = scratch.path().join("state");
        std::fs::create_dir(&state).unwrap();
        std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
        let mut base = base(&state);
        base.limit_s = 1;
        let admitted = system.in_initial_pid_namespace().ok() == Some(true)
            && ruled(&base, euid(), (0, &system)).is_ok();
        let ended = match admitted {
            false => "skipped".to_owned(),
            true => {
                let (rooted, _) = releasable_stop_fixture(&scratch, &base);
                let steps = Steps::default();
                let kind = |_: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
                    let binder = Binder::new(rooted.clone(), state.clone());
                    let told = Told(binder, Ok(None), steps.clone(), Seams::default());
                    Ok(Box::new(told))
                };
                let caller = (euid(), (0, &system));
                let mut units = Counted(0);
                let full = FullOut::begin(case);
                let exit = stop_by(&base, caller, &kind, &mut units, &mut stepping(100_000));
                drop(full);
                let free = lifecycle(&state).is_ok();
                let standing = mappings_path(&state).exists();
                format!("{exit} {:?} {standing} {free}", released_steps(&steps))
            }
        };
        super::measure::tagged(&mut std::io::stdout().lock(), ENDED, &ended).unwrap();
        return;
    }
    let (out, err) = full_out_child(case, FULL_OUT);
    if lines_of(&out, ENDED) == ["skipped"] {
        eprintln!("{STOP_SKIPPED}");
        return;
    }
    let stopped = "1 [\"release_under whole\"] false true";
    assert_eq!(lines_of(&out, ENDED), [stopped], "{out}\n{err}");
    assert_eq!(lines_of(&out, "RELEASE"), Vec::<&str>::new(), "{out}");
    assert_eq!(
        err.matches("cell: standard output: TimedOut").count(),
        1,
        "the RELEASE line's write: {err}"
    );
}

#[test]
fn a_start_whose_hand_back_ahead_of_its_launch_finds_standard_output_full_frees_the_lifecycle_lock()
{
    use super::binding::{Binder, INSTANCE, Manifest};
    const FULL_OUT: &str = "KESTRIKE_CELL_CASE_FULL_OUT_HAND_BACK";
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_start_whose_hand_back_ahead_of_its_launch_finds_standard_output_full_frees_the_lifecycle_lock",
    );
    if std::env::var_os(FULL_OUT).is_some() {
        let _quiet = super::binding::spawn_quiet();
        let (scratch, mut vars) = launchable_in(state_scratch());
        let root = scratch.path();
        let taken = root.to_str().unwrap();
        super::measure::tagged(&mut std::io::stdout().lock(), TAKEN, taken).unwrap();
        vars.insert("KESTRIKE_CELL_LIMIT_S".to_owned(), "1".to_owned());
        let host = super::measure_steps_tests::made_host(&root.join("host"), INSTANCE, BOOT);
        let (admitted, _) = Record::sample().standing(Check::Current).unwrap();
        planted(&host, "nvme1", admitted.bdf(), SERIAL, EBS);
        on_driver(&host, admitted.bdf(), "nvme");
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let exercise = Exercise::read(&var).unwrap();
        let manifest = Manifest::read(&exercise.base.wc_manifest, euid()).unwrap();
        let other = Record::sample().swapped(THIRD_SERIAL, REPLACED_AT);
        let (other, _) = other.standing(Check::Current).unwrap();
        let misbound = || Ok(Some(other.clone()));
        let seams = Seams {
            bind: Some(&misbound),
            ..Seams::default()
        };
        let binder = Binder::new(host.clone(), exercise.base.state.clone());
        let binder = Told(binder, Ok(None), Steps::default(), seams);
        let clocks = ((Some(1), None, None), true);
        let digest = loaded_digest();
        let inputs = (&exercise, &manifest, digest.as_str());
        let mut units = Marking(root, Vec::new());
        let caller = (euid(), &host);
        let held = state_held(&exercise.base.state, euid()).unwrap();
        let launched = super::commands::launched;
        let full = FullOut::begin(case);
        let exit = launched(&var, &held, &binder, inputs, &mut units, clocks, caller);
        drop(full);
        let free = lifecycle(&root.join("state")).is_ok();
        let ended = format!("{exit} {free}");
        super::measure::tagged(&mut std::io::stdout().lock(), ENDED, &ended).unwrap();
        return;
    }
    let (out, err) = full_out_child(case, FULL_OUT);
    assert_eq!(lines_of(&out, ENDED), ["1 true"], "{out}\n{err}");
    assert_eq!(lines_of(&out, "RELEASE"), Vec::<&str>::new(), "{out}");
    let misbound = "cell: bind: the bound volume is not the admitted controller and namespace";
    assert_eq!(err.matches(misbound).count(), 1, "{err}");
    assert_eq!(
        err.matches("cell: standard output: TimedOut").count(),
        1,
        "the RELEASE line's write: {err}"
    );
}

const PANICKED: &str = "KESTRIKE_CELL_CASE_PANIC_BEHIND_A_PRIVATE_SCRATCH";
const PLANTED_PANIC: &str = "a planted panic behind the private scratch's selection";
const FULL_OUT_STOP: &str =
    "a_stop_whose_release_line_finds_standard_output_full_returns_with_the_lifecycle_lock_free";
const FULL_OUT_HAND_BACK: &str = "a_start_whose_hand_back_ahead_of_its_launch_finds_standard_output_full_frees_the_lifecycle_lock";
const FULL_OUT_CASES: [&str; 3] = [
    "a_start_whose_open_line_finds_standard_output_full_ends_its_unit_and_hands_the_device_back",
    FULL_OUT_STOP,
    FULL_OUT_HAND_BACK,
];
const FULL_OUT_ROWS: &str =
    "each_full_out_case_passes_under_a_long_temporary_directory_and_leaves_no_root_under_home";

#[derive(Clone, Copy)]
enum Home<'a> {
    Inherited,
    Set(&'a Path),
    Unset,
}

#[derive(Clone, Copy)]
struct Row<'a> {
    label: &'a str,
    program: &'a Path,
    temporary: &'a Path,
    home: Home<'a>,
}

struct LongRows {
    scratch: Scratch,
    long: std::path::PathBuf,
    away: std::path::PathBuf,
    executable: std::path::PathBuf,
    beside: ByWidth,
    home: Result<std::path::PathBuf, String>,
    staged: Scratch,
    staging: std::path::PathBuf,
    linked: Result<std::path::PathBuf, String>,
    eligible: Result<bool, String>,
    runs: std::cell::Cell<u32>,
}

type Ran = (String, std::process::ExitStatus, String, String);

fn standing_home_base() -> Result<std::path::PathBuf, String> {
    let unmade = |_: &Path| Err(std::io::Error::other("the case makes no entry in HOME"));
    home_base_by(
        std::env::var_os("HOME").map(std::path::PathBuf::from),
        &unmade,
    )
}

fn directory_id(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.dev(), meta.ino()))
}

fn some_full_out_row_ran(ran: &[bool]) {
    let some = ran.contains(&true);
    assert!(some, "every row under the long TMPDIR was skipped");
}

#[test]
#[should_panic(expected = "every row under the long TMPDIR was skipped")]
fn a_full_out_matrix_whose_every_row_is_skipped_fails() {
    some_full_out_row_ran(&[false, false]);
}

impl LongRows {
    fn new() -> Self {
        let roomless = |base: &Path| matrix_socket_room(&rooted(base, NARROWEST)).is_err();
        let stateless = |base: &Path| state_socket_room(&rooted(base, NARROWEST)).is_err();
        let shortest = deep(Path::new("/"));
        assert!(
            roomless(&shortest) && stateless(&shortest),
            "premise: a root under {} has no room",
            shortest.display()
        );
        let scratch = Scratch::new();
        let long = deep(scratch.path());
        made_private(&scratch.anchored(), &scratch.held_at(&long));
        let premise = "premise: no root under the long TMPDIR has room";
        assert!(
            roomless(&long) && stateless(&long),
            "{premise}: {}",
            long.display()
        );
        let away = long.join("home");
        super::owner_tests::private(&scratch.held_at(&away));
        let executable = std::env::current_exe().unwrap();
        let beside = executable.parent().unwrap();
        let beside_read = probed(beside);
        let home = match beside_read {
            ByWidth::Every => standing_home_base(),
            _ => home_base(std::env::var_os("HOME").map(std::path::PathBuf::from)),
        };
        let home = home.and_then(|base| match probed(&base) {
            ByWidth::Every => Ok(base),
            read => Err(read.to_string()),
        });
        let staged = Scratch::under(beside);
        let staging = deep(staged.path());
        made_private(&staged.anchored(), &staged.held_at(&staging));
        assert!(roomless(&staging), "premise: {}", staging.display());
        let linked = staging.join("kestrike");
        let link = std::fs::hard_link(&executable, staged.held_at(&linked));
        let pid = super::binding::Host::system().in_initial_pid_namespace();
        Self {
            long,
            away,
            beside: beside_read,
            home,
            staging,
            linked: link.map(|()| linked).map_err(|why| why.to_string()),
            eligible: pid.map_err(|why| why.to_string()),
            runs: std::cell::Cell::new(0),
            executable,
            staged,
            scratch,
        }
    }

    fn left(&self, row: Row<'_>) -> Vec<std::ffi::OsString> {
        let rooted = |name: &std::ffi::OsString| name.as_encoded_bytes().starts_with(b"cell-");
        let mut left = listed(&self.scratch.held_at(row.temporary));
        left.retain(rooted);
        if row.program.parent() == Some(self.staging.as_path()) {
            let mut beside = listed(&self.staged.held_at(&self.staging));
            beside.retain(|name| name != "kestrike");
            left.extend(beside);
        }
        if let Home::Set(home) = row.home {
            let mut under = listed(home);
            let tmp = std::fs::symlink_metadata(home.join(".tmp"));
            let at = under.iter().position(|name| name == ".tmp");
            if let Some(at) = at.filter(|_| tmp.is_ok_and(|tmp| tmp.is_dir())) {
                under.remove(at);
                under.extend(listed(&home.join(".tmp")));
            }
            left.extend(under);
        }
        left
    }

    fn run(&self, row: Row<'_>, name: &str) -> Ran {
        self.runs.set(self.runs.get() + 1);
        let planted = name == FULL_OUT_ROWS;
        let capture = (self.scratch.path()).join(format!("err.{}", self.runs.get()));
        let err = std::fs::File::create_new(self.scratch.held_at(&capture)).unwrap();
        let kept = err.try_clone().unwrap();
        let limit_s = match planted {
            true => CHILD_LIMIT_S,
            false => CHILD_LIMIT_S + 30,
        };
        let set = move |child: &mut std::process::Command| {
            super::tools_tests::without_case_markers(child);
            child.env("TMPDIR", row.temporary).stderr(err);
            match row.home {
                Home::Inherited => {}
                Home::Set(home) => {
                    child.env("HOME", home);
                }
                Home::Unset => {
                    child.env_remove("HOME");
                }
            }
            if planted {
                child.env(PANICKED, "1");
            }
        };
        let case = format!("storage::device::spdk::hardware_tests::cell::commands_tests::{name}");
        let labelled = format!("{case} ({})", row.label);
        let held = self.scratch.held_at(row.temporary);
        let made = || {
            let named = directory_id(row.temporary);
            named.is_some() && named == directory_id(&held)
        };
        let moved = format!("{labelled}: {} left its name", row.temporary.display());
        assert!(made(), "{moved}");
        let (status, out) = child_read_by(row.program, (&case, &labelled), set, true, limit_s);
        assert!(made(), "{moved}");
        let err = read_kept_stream(&kept).unwrap_or_else(|why| panic!("{labelled}: {why}"));
        let none = Vec::<std::ffi::OsString>::new();
        let left = self.left(row);
        assert_eq!(left, none, "{labelled}: roots left\n{out}\n{err}");
        (labelled, status, out, err)
    }

    fn passes(&self, row: Row<'_>, name: &str) -> Ran {
        let (case, status, out, err) = self.run(row, name);
        assert!(status.success(), "{case}: {status}\n{out}\n{err}");
        assert!(out.contains("test result: ok. 1 passed;"), "{case}: {out}");
        let none = Vec::<&str>::new();
        assert_eq!(lines_of(&out, ENDED), none, "{case}: a worker's arm ran");
        (case, status, out, err)
    }

    fn took(case: &str, out: &str, base: Option<&Path>) {
        let [root] = lines_of(out, TAKEN)[..] else {
            panic!("{case}: one {TAKEN} line: {out}")
        };
        let root = Path::new(root);
        let on = base.is_none_or(|base| root.parent() == Some(base));
        assert!(on, "{case}: {} stands on {base:?}", root.display());
        let gone = root.symlink_metadata().map_err(|error| error.kind());
        let gone = gone.err() == Some(std::io::ErrorKind::NotFound);
        assert!(gone, "{case}: {} stands behind its case", root.display());
    }

    fn handed_back(&self, row: Row<'_>, base: Option<&Path>) {
        let (case, _, out, _) = self.passes(row, FULL_OUT_HAND_BACK);
        Self::took(&case, &out, base);
    }

    fn takes(&self, row: Row<'_>, base: &Path) {
        for name in FULL_OUT_CASES {
            let (case, _, out, err) = self.passes(row, name);
            if name != FULL_OUT_CASES[0] {
                Self::took(&case, &out, Some(base));
            }
            if name == FULL_OUT_STOP && err.contains(STOP_SKIPPED) {
                match &self.eligible {
                    Ok(false) => eprintln!("{STOP_SKIPPED}: {case}"),
                    Ok(true) => panic!("{case} skipped its stop: {err}"),
                    Err(why) => panic!("{case} skipped its stop, the PID namespace unread: {why}"),
                }
            }
        }
        let (case, status, out, err) = self.run(row, FULL_OUT_ROWS);
        let panicked = !status.success() && err.contains(PLANTED_PANIC);
        assert!(panicked, "{case}: {status}\n{out}\n{err}");
        Self::took(&case, &out, Some(base));
    }

    fn home_base(&self) -> Result<&Path, String> {
        self.home.as_deref().map_err(Clone::clone)
    }

    fn linked(&self) -> Result<&Path, String> {
        let unlinked = |why: &String| format!("no link of the executable: {why}");
        self.linked.as_deref().map_err(unlinked)
    }

    fn beside_or_home(&self) -> Result<&Path, String> {
        match (&self.beside, &self.home) {
            (ByWidth::Every, _) => Ok(self.executable.parent().unwrap()),
            (ByWidth::Refused(_), Ok(base)) => Ok(base),
            (read, Ok(_)) => Err(format!("beside executable {read}")),
            (read, Err(home)) => Err(format!("beside executable {read}; under home {home}")),
        }
    }

    fn the_executable(&self) -> Result<(), String> {
        let row = Row {
            label: "the executable",
            program: &self.executable,
            temporary: &self.long,
            home: Home::Inherited,
        };
        self.takes(row, self.beside_or_home()?);
        Ok(())
    }

    fn a_linked_executable_under_the_caller_s_home(&self) -> Result<(), String> {
        if matches!(self.beside, ByWidth::Refused(_)) {
            return Err("the executable's row shows the base under HOME".to_owned());
        }
        let row = Row {
            label: "a linked executable, the caller's HOME",
            program: self.linked()?,
            temporary: &self.long,
            home: Home::Inherited,
        };
        self.takes(row, self.home_base()?);
        Ok(())
    }

    fn a_linked_executable_under_the_case_s_home(&self) -> Result<(), String> {
        let program = self.linked()?;
        let own = super::device_tests::BuildScratch::made(self.home_base()?, "h");
        let base = home_base(Some(own.path().to_owned()));
        let base = base.unwrap_or_else(|why| panic!("the case's own HOME: {why}"));
        match probed(&base) {
            ByWidth::Every => {}
            read => return Err(read.to_string()),
        }
        let row = Row {
            label: "a linked executable, the case's HOME",
            program,
            temporary: &self.long,
            home: Home::Set(own.path()),
        };
        self.takes(row, &base);
        Ok(())
    }

    fn a_linked_executable_one_level_under_tmpdir(&self) -> Result<(), String> {
        let one = self.scratch.path();
        let nested = matrix_socket_room(&rooted(&rooted(one, NARROWEST), NARROWEST));
        match (nested, probed(one)) {
            (Err(_), ByWidth::Every) => {}
            (Ok(()), _) => return Err("a root two levels down has room".to_owned()),
            (_, read) => return Err(read.to_string()),
        }
        let row = Row {
            label: "a linked executable, TMPDIR one level",
            program: self.linked()?,
            temporary: one,
            home: Home::Set(&self.away),
        };
        self.takes(row, one);
        Ok(())
    }

    fn below_tmpdir(
        &self,
        name: &std::ffi::OsStr,
        mode: u32,
    ) -> Result<std::path::PathBuf, String> {
        let below = self.scratch.path().join(name);
        let held = self.scratch.held_at(&below);
        let made = std::fs::create_dir(&held);
        made.map_err(|why| format!("{}: {why}", below.display()))?;
        std::fs::set_permissions(&held, Permissions::from_mode(mode)).unwrap();
        Ok(below)
    }

    fn a_linked_executable_under_a_shared_tmpdir(&self) -> Result<(), String> {
        let program = self.linked()?;
        self.home_base()?;
        let width = self.scratch.path().as_os_str().len() + 1;
        let pad = 59_usize.checked_sub(width).filter(|pad| *pad > 0);
        let pad = pad.ok_or_else(|| format!("TMPDIR and a separator hold {width} bytes"))?;
        let shared = self.below_tmpdir("s".repeat(pad).as_ref(), 0o1777)?;
        let text = shared.to_str().ok_or("the shared TMPDIR is not UTF-8")?;
        let shared_by = format!("{text} is writable by another user");
        let refused = matches!(probed(&shared), ByWidth::Refused(why) if why.contains(&shared_by));
        assert!(refused, "premise: the path rule passes {text}");
        let state = state_socket_room(&rooted(&shared, WIDEST));
        assert_eq!(state, Ok(()), "premise: the state socket's room");
        let matrix = matrix_socket_room(&rooted(&shared, NARROWEST)).is_err();
        assert!(matrix, "premise: the matrix socket fits under {text}");
        let row = Row {
            label: "a linked executable, a shared TMPDIR",
            program,
            temporary: &shared,
            home: Home::Inherited,
        };
        self.handed_back(row, None);
        Ok(())
    }

    fn a_tmpdir_outside_utf_8(&self) -> Result<(), String> {
        use std::os::unix::ffi::OsStrExt;
        let base = self.beside_or_home()?;
        let bytes = self.below_tmpdir(std::ffi::OsStr::from_bytes(b"u\xff"), 0o700)?;
        state_socket_room(&rooted(&bytes, WIDEST))?;
        let row = Row {
            label: "the executable, a TMPDIR outside UTF-8",
            program: &self.executable,
            temporary: &bytes,
            home: Home::Inherited,
        };
        self.handed_back(row, Some(base));
        Ok(())
    }

    fn no_base(&self) -> Result<(), String> {
        let program = self.linked()?;
        let row = |home| Row {
            label: "a linked executable, no base",
            program,
            temporary: &self.long,
            home,
        };
        let temporary = format!(
            "no usable scratch directory: temporary {}/",
            self.long.display()
        );
        let executable = format!("; beside executable {}/", self.staging.display());
        let refusals = [
            (
                Home::Set(&self.away),
                format!("; under home {}", self.away.join(".tmp").display()),
            ),
            (
                Home::Unset,
                "; under home HOME names no absolute directory".to_owned(),
            ),
        ];
        for (home, refused) in refusals {
            let (case, status, out, err) = self.run(row(home), FULL_OUT_ROWS);
            let named = [temporary.as_str(), executable.as_str(), refused.as_str()];
            let refusal = !status.success() && named.iter().all(|part| err.contains(part));
            assert!(refusal, "{case}: {status}\n{out}\n{err}");
            assert_eq!(lines_of(&out, TAKEN), Vec::<&str>::new(), "{case}: {out}");
        }
        Ok(())
    }
}

#[test]
fn each_full_out_case_passes_under_a_long_temporary_directory_and_leaves_no_root_under_home() {
    if std::env::var_os(PANICKED).is_some() {
        let scratch = private_scratch();
        let root = scratch.path().to_str().unwrap();
        super::measure::tagged(&mut std::io::stdout().lock(), TAKEN, root).unwrap();
        panic!("{PLANTED_PANIC}");
    }
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let rows = LongRows::new();
    let text = match rows.executable.to_str() {
        Some(_) => Ok(()),
        None => Err("the test executable's path is not UTF-8".to_owned()),
    };
    let run = |label: &str, row: fn(&LongRows) -> Result<(), String>| {
        let ran = text.clone().and_then(|()| row(&rows));
        if let Err(why) = &ran {
            eprintln!("skipped: {label}: {why}");
        }
        ran.is_ok()
    };
    let long = [
        run("the executable", LongRows::the_executable),
        run(
            "a linked executable, the caller's HOME",
            LongRows::a_linked_executable_under_the_caller_s_home,
        ),
        run(
            "a linked executable, the case's HOME",
            LongRows::a_linked_executable_under_the_case_s_home,
        ),
    ];
    run(
        "a linked executable, TMPDIR one level",
        LongRows::a_linked_executable_one_level_under_tmpdir,
    );
    run(
        "a linked executable, a shared TMPDIR",
        LongRows::a_linked_executable_under_a_shared_tmpdir,
    );
    run(
        "the executable, a TMPDIR outside UTF-8",
        LongRows::a_tmpdir_outside_utf_8,
    );
    run("a linked executable, no base", LongRows::no_base);
    some_full_out_row_ran(&long);
}

#[test]
fn a_start_beside_a_held_lifecycle_lock_exits_2_ahead_of_its_listing_its_bind_and_any_record() {
    use super::binding::{Binder, INSTANCE, Manifest};
    let _quiet = super::binding::spawn_quiet();
    let (scratch, mut vars) = launchable();
    let (root, state) = (scratch.path(), scratch.path().join("state"));
    vars.insert("KESTRIKE_CELL_LIMIT_S".to_owned(), "1".to_owned());
    let host = super::measure_steps_tests::made_host(&root.join("host"), INSTANCE, BOOT);
    let (admitted, _) = Record::sample().standing(Check::Current).unwrap();
    planted(&host, "nvme1", admitted.bdf(), SERIAL, EBS);
    on_driver(&host, admitted.bdf(), "nvme");
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let exercise = Exercise::read(&var).unwrap();
    let manifest = Manifest::read(&exercise.base.wc_manifest, euid()).unwrap();
    let other = Record::sample().swapped(THIRD_SERIAL, REPLACED_AT);
    let (other, _) = other.standing(Check::Current).unwrap();
    let binds = std::cell::Cell::new(0_u32);
    let misbound = || {
        binds.set(binds.get() + 1);
        Ok(Some(other.clone()))
    };
    let seams = Seams {
        bind: Some(&misbound),
        ..Seams::default()
    };
    let binder = Binder::new(host.clone(), exercise.base.state.clone());
    let binder = Told(binder, Ok(None), Steps::default(), seams);
    let clocks = ((Some(1), None, None), true);
    let digest = loaded_digest();
    let inputs = (&exercise, &manifest, digest.as_str());
    let caller = (euid(), &host);
    let held = state_held(&exercise.base.state, euid()).unwrap();
    let launched = super::commands::launched;
    let mut units = Marking(root, Vec::new());
    let holder = lifecycle(&state).unwrap();
    let before = written(&state);
    let (returned, ended) = std::sync::mpsc::channel::<()>();
    let beside = std::thread::scope(|scope| {
        let kept = scope.spawn(move || {
            let ended = ended.recv_timeout(std::time::Duration::from_secs(30));
            drop(holder);
            ended.is_ok()
        });
        let exit = launched(&var, &held, &binder, inputs, &mut units, clocks, caller);
        let told = returned.send(()).is_ok();
        (exit, told && kept.join().unwrap())
    });
    let refused = (beside, binds.get(), root.join("held").exists());
    assert_eq!(refused, ((2, true), 0, false), "beside a held lock");
    assert_eq!(written(&state), before, "beside a held lock: no record");
    let exit = launched(&var, &held, &binder, inputs, &mut units, clocks, caller);
    let reached = (exit, binds.get(), root.join("held").exists());
    assert_eq!(reached, (1, 1, true), "the same start with the lock free");
}

/// A decoy `ended` file and an empty file renamed over `err`, both made after the child exits, leave the case's result unchanged.
#[test]
fn a_digest_case_reads_its_child_s_result_from_its_captured_output_and_the_descriptor_it_made() {
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_digest_case_reads_its_child_s_result_from_its_captured_output_and_the_descriptor_it_made",
    );
    let loaded = changed_digest();
    for planted in [
        Planted::Nothing,
        Planted::Decoys,
        Planted::DecoysBehindASubstitute,
    ] {
        let Some(read) = confirmed_in_child_beside(case, &loaded, planted) else {
            return;
        };
        unwound_with_no_open_line(&read);
    }
}

const RELEASED: &str = "RELEASED";

/// The child of `case` runs with a full pipe as stderr and a file this process created as stdout. The call returns the
/// child's stdout and stderr after the child exits successfully. A `RELEASED` line in that file marks the release while
/// the full pipe still blocks the diagnostic's write.
fn released_ahead_of_a_stalled_diagnostic(case: &str, env: (&str, &Path)) -> (String, String) {
    use std::io::{Read, Seek};
    let mut created = std::fs::OpenOptions::new();
    let created = created.read(true).append(true).create_new(true);
    let printed = created.open(env.1.join("out")).unwrap();
    // The poll reads through a second open of the created file, reached through the first descriptor in this
    // thread's table, so its rewinds move an offset of its own. `handed` shares the offset of the child's
    // standard output.
    let kept = std::fs::File::open(within(&printed)).unwrap();
    let handed = printed.try_clone().unwrap();
    let read = || {
        let (mut kept, mut text) = (&kept, String::new());
        kept.rewind()?;
        kept.take(ERR_BYTES).read_to_string(&mut text)?;
        Ok::<_, std::io::Error>(text)
    };
    let released = || match lines_of(&read()?, RELEASED).is_empty() {
        true => Err(std::io::Error::from(std::io::ErrorKind::NotFound)),
        false => Ok(()),
    };
    let (err, ended) = stalled_with(case, env, printed.into(), released);
    assert!(ended.success(), "{case}: {ended}");
    let out = read().unwrap();
    (&kept).rewind().unwrap();
    let written = u64::try_from(out.len()).unwrap();
    assert!(written > 0, "{case}: the child printed its marks");
    assert_eq!(
        (&handed).stream_position().unwrap(),
        written,
        "{case}: the poll's rewind leaves the offset of the child's output at its end"
    );
    (out, err)
}

const STALLED_MISMATCH: &str = "KESTRIKE_CELL_CASE_STALLED_MISMATCH";

#[test]
fn a_start_whose_owner_confirms_another_workload_unwinds_ahead_of_a_stalled_diagnostic() {
    if let Some(root) = stalled_child_root(STALLED_MISMATCH) {
        return stalled_mismatch_child(&root);
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_start_whose_owner_confirms_another_workload_unwinds_ahead_of_a_stalled_diagnostic",
    );
    let scratch = Scratch::new();
    let (out, err) =
        released_ahead_of_a_stalled_diagnostic(case, (STALLED_MISMATCH, scratch.path()));
    let late = "the volume's block node did not return inside the limit";
    let said = [
        format!("{late}; {late}"),
        "KESTRIKE_CELL_WORKLOAD: the owner of start 1 loaded another workload".to_owned(),
        format!("the release failed: start did not hand the device of the unit {LAUNCHED} back"),
    ];
    let said: String = said.iter().map(|line| format!("cell: {line}\n")).collect();
    assert_eq!(err, said);
    let unwound = format!("1 1 [\"{LAUNCHED}\"] [\"release_under whole\"] false");
    assert_eq!(lines_of(&out, ENDED), [unwound], "{out}");
    assert_eq!(lines_of(&out, RELEASED), ["whole"], "{out}");
    assert_eq!(open_lines(&out), Vec::<&str>::new(), "{out}");
}

fn stalled_mismatch_child(root: &Path) {
    super::owner_tests::put(&root.join("held"), b"").unwrap();
    let printed = |tag: &str, text: &str| {
        super::measure::tagged(&mut std::io::stdout().lock(), tag, text).unwrap();
    };
    let ended = digest_child_ended(&changed_digest(), &|| printed(RELEASED, "whole"));
    printed(ENDED, &ended);
    super::owner_tests::put(&root.join("ended"), b"").unwrap();
}

#[test]
fn a_start_that_cannot_launch_hands_its_volume_back_ahead_of_a_stalled_diagnostic() {
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_HAND_BACK";
    let rows = [
        ("custody", "cell-unstopped: Other"),
        ("refused", "bind: refused"),
    ];
    if let Some(root) = stalled_child_root(ROOT) {
        let unmarked = root.file_name() == Some(rows[0].0.as_ref());
        let why = rows[usize::from(!unmarked)].1.to_owned();
        let (bound, custody) = match unmarked {
            true => (Ok(()), Err(why)),
            false => (Err((why, Standing::Unrestored)), Ok(())),
        };
        let release = |wrote: Option<&Recorded>| {
            let whole = wrote.is_some().to_string();
            super::measure::tagged(&mut std::io::stdout().lock(), RELEASED, &whole).unwrap();
            true
        };
        super::owner_tests::put(&root.join("held"), b"").unwrap();
        let ended = prelaunch(bound, || custody, release).map_err(|why| exit_told(Err(vec![why])));
        super::measure::tagged(&mut std::io::stdout().lock(), ENDED, &format!("{ended:?}"))
            .unwrap();
        super::owner_tests::put(&root.join("ended"), b"").unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_start_that_cannot_launch_hands_its_volume_back_ahead_of_a_stalled_diagnostic",
    );
    let scratch = Scratch::new();
    for (row, why) in rows {
        let root = scratch.path().join(row);
        super::owner_tests::private(&root);
        let (out, err) = released_ahead_of_a_stalled_diagnostic(case, (ROOT, &root));
        assert_eq!(err, format!("cell: {why}\n"), "{row}");
        assert_eq!(lines_of(&out, RELEASED), ["false"], "{row}: {out}");
        assert_eq!(lines_of(&out, ENDED), ["Err(1)"], "{row}: {out}");
    }
}

const STALLED_PRELAUNCH: &str = "KESTRIKE_CELL_CASE_STALLED_PRELAUNCH";

#[test]
fn a_prelaunch_bind_refusal_frees_the_lifecycle_lock_ahead_of_a_stalled_diagnostic() {
    if let Some(root) = stalled_child_root(STALLED_PRELAUNCH) {
        return prelaunch_bind_refusal_child(&root);
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_prelaunch_bind_refusal_frees_the_lifecycle_lock_ahead_of_a_stalled_diagnostic",
    );
    let (scratch, _) = launchable();
    let root = scratch.path();
    let state = root.join("state");
    let (err, ended) = stalled(case, (STALLED_PRELAUNCH, root), || lifecycle(&state));
    assert!(ended.success(), "{ended}");
    assert_eq!(err, "cell: wc-manifest: Wc(Kernel)\n");
    assert_eq!(std::fs::read_to_string(root.join("ended")).unwrap(), "1");
    assert!(state.join(record_name("start", 1)).is_file());
    assert!(!super::binding::mappings_path(&state).exists());
}

fn prelaunch_bind_refusal_child(root: &Path) {
    use super::binding::{Binder, INSTANCE, Manifest};
    let host = super::measure_steps_tests::made_host(&root.join("host"), INSTANCE, BOOT);
    let bdf = Record::sample().standing(Check::Current).unwrap().0;
    planted(&host, "nvme1", bdf.bdf(), SERIAL, EBS);
    on_driver(&host, bdf.bdf(), "nvme");
    let vars = launch_vars(root);
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let exercise = Exercise::read(&var).unwrap();
    let manifest = Manifest::read(&exercise.base.wc_manifest, euid()).unwrap();
    let binder = Binder::new(host.clone(), exercise.base.state.clone());
    let clocks = ((Some(1), None, None), true);
    let digest = loaded_digest();
    let inputs = (&exercise, &manifest, digest.as_str());
    let caller = (euid(), &host);
    let held = state_held(&exercise.base.state, euid()).unwrap();
    let launched = super::commands::launched;
    let exit = launched(
        &var,
        &held,
        &binder,
        inputs,
        &mut Marking(root, Vec::new()),
        clocks,
        caller,
    );
    super::owner_tests::put(&root.join("ended"), exit.to_string().as_bytes()).unwrap();
}

#[test]
fn a_start_s_launch_opens_the_directory_start_holds_and_writes_its_start_record_there() {
    use super::binding::{Binder, Host, INSTANCE};
    use super::commands::{Owner, start_by};
    let system = Host::system();
    if system.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: start's guard needs the host's PID namespace");
        return;
    }
    let (scratch, vars) = launchable_in(private_scratch());
    let _quiet = super::binding::spawn_quiet();
    let (root, state) = (scratch.path(), scratch.path().join("state"));
    let host = super::measure_steps_tests::made_host(&root.join("host"), INSTANCE, BOOT);
    let bdf = Record::sample().standing(Check::Current).unwrap().0;
    planted(&host, "nvme1", bdf.bdf(), SERIAL, EBS);
    on_driver(&host, bdf.bdf(), "nvme");
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let kind = |binder: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        let state = binder.state_dir().to_owned();
        Ok(Box::new(Binder::new(host.clone(), state)))
    };
    let unit = || -> Result<(), Unlaunched> { panic!("a start refused at its bind ran a unit") };
    let mut handed = None;
    let exit = start_by(
        &var,
        (euid(), (0, &system)),
        &kind,
        |_| Recording::new(&unit),
        |exercise, held, manifest, units, binder, workload_sha256| {
            handed = Some(exercise.base.state.clone());
            let clocks = ((Some(1), None, None), true);
            let inputs = (exercise, manifest, workload_sha256);
            let launched = super::commands::launched;
            launched(&var, held, binder, inputs, units, clocks, (euid(), &host))
        },
    );
    let handed = handed.expect("start reaches its launch");
    assert!(handed.starts_with("/proc/thread-self/fd"), "{handed:?}");
    let recorded = state.join(record_name("start", 1)).is_file();
    assert_eq!(
        (exit, recorded),
        (1, true),
        "the launch's exit, and whether the held directory holds its start record"
    );
    assert!(!super::binding::mappings_path(&state).exists());
    assert!(lifecycle(&state).is_ok(), "the lifecycle lock is free");
}

#[test]
fn start_opens_where_its_owner_confirms_the_workload_start_read() {
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "start_opens_where_its_owner_confirms_the_workload_start_read",
    );
    let Some((ended, out, err)) = confirmed_in_child(case, &loaded_digest()) else {
        return;
    };
    assert_eq!(ended, "0 0 [] [] true", "{err}");
    let [line] = open_lines(&out)[..] else {
        panic!("one OPEN line: {out}")
    };
    let opening = Opening::parse(&format!("{line}\n"));
    assert_eq!(
        opening.map(|opening| opening.open),
        Some(Opened::Warm),
        "{line}"
    );
    assert!(!err.contains("loaded another workload"), "{err}");
}

/// A start makes a fresh launch from the directory it holds, hands its unit the launch's two variables, and waits on the records of that directory. Where the held directory is moved aside behind the launch and another stands at the path with an open and a ready record of this very launch, a start whose base spells the held directory reads no record of the replacement and ends with no open record, and the owner's entry at the path refuses the replacement by the handed identity. A base that spells the configured path reads the replacement's records, which is the reading the held directory excludes. With the records in the held directory the start opens.
#[test]
fn a_start_hands_its_unit_its_launch_and_waits_on_the_directory_it_holds() {
    use super::commands::{entered_state, launch_of, pinned};
    use super::inputs::Base;
    let _quiet = super::binding::spawn_quiet();
    for (held_base, swapped) in [(true, true), (false, true), (true, false)] {
        let bound = Bound::on("nvme");
        std::fs::set_permissions(&bound.state, Permissions::from_mode(0o700)).unwrap();
        let held = state_held(&bound.state, euid()).unwrap();
        let launch = launch_of(&held).unwrap();
        assert!(Launch::formed(&launch.id), "{launch:?}");
        let standing = launch_at(&bound.state).map(|launch| launch.state);
        assert_eq!(
            Some(launch.state),
            standing,
            "the held directory's identity"
        );
        let again = launch_of(&held).unwrap();
        assert_ne!(again.id, launch.id, "a fresh identifier for each launch");
        let state = match held_base {
            true => pinned(&held),
            false => bound.state.clone(),
        };
        let rebased = |plain: Base| Base {
            state,
            launch: Some(launch.clone()),
            ..plain
        };
        let aside = bound.state.with_file_name("aside");
        let owner = || {
            if swapped {
                std::fs::rename(&bound.state, &aside).unwrap();
                super::owner_tests::private(&bound.state);
            }
            let at_path = Base {
                launch: Some(launch.clone()),
                ..base(&bound.state)
            };
            let at = match swapped {
                true => bound.state.clone(),
                false => bound.held(),
            };
            let open = open_record(&at_path, 1, &opened(Opened::Warm));
            state::publish(&at, &record_name("open", 1), open.as_bytes()).unwrap();
            let ready = ready_record(&at_path, 1, &loaded_digest());
            state::publish(&at, &record_name("ready", 1), ready.as_bytes()).unwrap();
            Ok(())
        };
        let now = std::cell::Cell::new(0);
        let clock = || stepped(&now);
        let steps = Steps::default();
        let (unopened, units) = launched_under(&bound, &steps, &owner, &clock, rebased);
        let ahead = options(&units);
        for (name, value) in launch.passed() {
            let handed = format!("--setenv={name}={value}");
            let count = ahead.iter().filter(|word| **word == handed).count();
            assert_eq!(count, 1, "{ahead:?}");
        }
        match (held_base, swapped) {
            (true, true) => {
                let reasons = unopened.expect_err("a start read the replaced directory");
                assert_eq!(reasons[0], "the unit ended with no open record");
                let shown = [(LAUNCHED.to_owned(), bound.state.clone(), 1)];
                assert_eq!(units.shown, shown, "the unit is shown by the stated path");
                let refused = entered_state(&bound.state, euid(), &launch).unwrap_err();
                assert!(refused.starts_with("KESTRIKE_CELL_STATE_ID: "), "{refused}");
                assert!(entered_state(&aside, euid(), &launch).is_ok());
            }
            (false, true) | (true, false) => {
                assert_eq!(unopened, Ok(()), "{held_base} {swapped}");
                assert!(entered_state(&bound.state, euid(), &launch).is_ok() != swapped);
            }
            (false, false) => unreachable!("no such row"),
        }
    }
}

/// A start whose submission is refused takes the shown unit as its own only where the unit's environment states the start's launch beside its path and ordinal. A unit that another launch submitted under that path and ordinal, or one that states no launch, is no unit of this start: the unwind stops no unit and releases nothing. A unit that states the start's own launch is stopped and the release runs.
#[test]
fn a_refused_start_s_unwind_stops_the_shown_unit_of_its_own_launch_and_no_other_launch_s() {
    use std::os::unix::process::ExitStatusExt;
    let _quiet = super::binding::spawn_quiet();
    let refused = || {
        let status = std::process::ExitStatus::from_raw(1 << 8);
        Err(Unlaunched::Refused(status))
    };
    for (what, shown, own) in [
        ("the start's own launch", Some(LAUNCH), true),
        (
            "another launch",
            Some("fedcba9876543210fedcba9876543210"),
            false,
        ),
        ("no launch", None, false),
    ] {
        let bound = Bound::on("nvme");
        let launch = launch_at(&bound.state).unwrap();
        let mut environment = format!(
            "KESTRIKE_CELL_STATE={} KESTRIKE_CELL_ORDINAL=1",
            bound.state.display()
        );
        if let Some(id) = shown {
            let stated = Launch {
                id: id.to_owned(),
                state: launch.state,
            };
            for (name, value) in stated.passed() {
                environment.push_str(&format!(" {name}={value}"));
            }
        }
        let rebased = |plain: super::inputs::Base| super::inputs::Base {
            launch: Some(launch.clone()),
            ..plain
        };
        let (now, steps) = (std::cell::Cell::new(0), Steps::default());
        let clock = || stepped(&now);
        let (unopened, units) =
            launched_shown(&bound, &steps, &refused, &clock, rebased, Some(environment));
        let reasons = unopened.expect_err("a refused submission");
        assert_eq!(units.shown.len(), 1, "{what}: the unit is asked for once");
        let released = released_steps(&steps);
        let unshown = (reasons.iter()).any(|why| why.contains("is not shown as this start's"));
        match own {
            true => {
                assert_eq!(units.stopped, [LAUNCHED], "{what}: {reasons:?}");
                assert!(!released.is_empty() && !unshown, "{what}: {reasons:?}");
            }
            false => {
                assert!(units.stopped.is_empty(), "{what}: no unit is stopped");
                assert!(released.is_empty(), "{what}: nothing is released");
                assert!(unshown, "{what}: {reasons:?}");
            }
        }
    }
}

fn released_steps(steps: &std::rc::Rc<std::cell::RefCell<Vec<&'static str>>>) -> Vec<&'static str> {
    let steps = steps.borrow();
    let released = steps
        .iter()
        .filter(|step| step.starts_with("release") || step.starts_with("refused"));
    released.copied().collect()
}

#[test]
fn a_failed_launch_refuses_a_record_replaced_behind_its_admission() {
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::on("nvme");
    let steps = Steps::default();
    let swapped = std::cell::RefCell::new(None);
    let launch = || {
        swapped.replace(Some(replaced(&bound)));
        Err(Unlaunched::Unstarted("systemd-run: refused".to_owned()))
    };
    let now = std::cell::Cell::new(0);
    let (exit, units) = launched_on(&bound, &steps, &launch, &|| stepped(&now));
    assert_eq!(exit, 1);
    assert_eq!(units.ran.len(), 1);
    assert_eq!(
        *units.journal.borrow(),
        ["run"],
        "an unstarted launch asks no deadline"
    );
    assert!(units.shown.is_empty() && units.stopped.is_empty());
    let refused = ["release_under whole", "refused mappings-volume"];
    assert_eq!(released_steps(&steps), refused, "{:?}", steps.borrow());
    replacement_stands(&bound, swapped.take().unwrap());
}

pub(crate) fn replacement_stands(
    bound: &Bound,
    (replacement, moved): (Vec<u8>, std::path::PathBuf),
) {
    assert_eq!(bound.record(), Some(replacement), "the replacement stands");
    assert_eq!(std::fs::read_to_string(moved).unwrap(), UNRESTORED);
    let unrestored = (UNRESTORED.to_owned(), UNRESTORED.to_owned());
    assert_eq!(bound.overrides(), unrestored);
}

#[test]
fn an_unstarted_launch_releases_its_record_where_the_error_stream_is_a_full_device() {
    const FULL: &str = "KESTRIKE_CELL_CASE_FULL_LAUNCH";
    let quiet = super::binding::spawn_quiet();
    if let Some(dir) = std::env::var_os(FULL) {
        let bound = Bound::on("nvme");
        let steps = Steps::default();
        let launch = || Err(Unlaunched::Unstarted("systemd-run: refused".to_owned()));
        let now = std::cell::Cell::new(0);
        let (exit, units) = launched_on(&bound, &steps, &launch, &|| stepped(&now));
        let asked = (units.shown.len(), units.stopped.len());
        let ended = format!(
            "{exit} {asked:?} {:?} {}",
            released_steps(&steps),
            bound.record().is_none()
        );
        let mut opened = std::fs::OpenOptions::new();
        let mut file = (opened.write(true).create_new(true))
            .open(Path::new(&dir).join("ended"))
            .unwrap();
        std::io::Write::write_all(&mut file, ended.as_bytes()).unwrap();
        return;
    }
    drop(quiet);
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "an_unstarted_launch_releases_its_record_where_the_error_stream_is_a_full_device",
    );
    let ended = child_of(case, |child| {
        child.env(FULL, scratch.path()).stderr(full_device());
    });
    let read = std::fs::read_to_string(scratch.path().join("ended"));
    let unwound = "1 (0, 0) [\"release_under whole\"] true";
    assert_eq!(
        read.as_deref().ok(),
        Some(unwound),
        "the child's end: {ended}"
    );
    assert!(ended.success(), "{ended}");
    let source = include_str!("commands.rs");
    let body = |name: &str| {
        let from = &source[source.find(name).unwrap()..];
        &from[..from.find("\n}\n").unwrap()]
    };
    let spans = [
        "\npub(crate) fn settle_under(",
        "\npub(crate) fn released_by(",
        "\npub(crate) fn held_last<",
        "\npub(crate) fn prelaunch<",
        "\npub(crate) fn opened_by(",
        "\npub(crate) fn submit_bound(",
        "\npub(crate) fn submitted(",
        "\npub(crate) fn exit_told(",
    ];
    for span in spans.map(body) {
        let silent = ["prelaunch<", "opened_by(", "submit_bound(", "submitted("]
            .iter()
            .any(|name| span.starts_with(&format!("\npub(crate) fn {name}")));
        if silent {
            let words = crate::oracle::guard_tests::tokens(span);
            let diagnostics = words
                .windows(2)
                .filter(|pair| pair[1] == "(" && matches!(pair[0], "told" | "failed" | "usage"))
                .count();
            assert_eq!(diagnostics, 0, "a silent path routes a diagnostic: {span}");
        } else {
            assert!(span.contains("told(format_args!("), "{span}");
        }
        assert_eq!(
            span.matches("print!(").count() + span.matches("println!(").count(),
            0
        );
    }
    let printed = source.matches("eprint!(").count() + source.matches("eprintln!(").count();
    assert_eq!(
        printed, 0,
        "every diagnostic of the commands goes through told"
    );
}

pub(crate) fn owner_cleanup_premise() -> Result<(), String> {
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        return Err("the owner's rows need the host's PID namespace".to_owned());
    }
    on_two_low_cpus(|| ()).map_err(|premise| format!("the owner's rows: {premise}"))
}

#[test]
fn an_owner_s_cleanup_clears_its_mark_and_ends_1_where_the_error_stream_is_a_full_device() {
    const FULL: &str = "KESTRIKE_CELL_CASE_FULL_OWNER";
    let quiet = super::binding::spawn_quiet();
    if let Err(premise) = owner_cleanup_premise() {
        eprintln!("skipped: {premise}");
        return;
    }
    if let Some(dir) = std::env::var_os(FULL) {
        let ended = on_two_low_cpus(|| [true, false].map(owner_cleanup).join("\n")).unwrap();
        super::owner_tests::put(&Path::new(&dir).join("ended"), ended.as_bytes()).unwrap();
        return;
    }
    drop(quiet);
    assert_eq!(super::tools::children_awaited(), Ok(()));
    let scratch = Scratch::new();
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "an_owner_s_cleanup_clears_its_mark_and_ends_1_where_the_error_stream_is_a_full_device",
    );
    let ended = child_of(case, |child| {
        child.env(FULL, scratch.path()).stderr(full_device());
    });
    let read = std::fs::read_to_string(scratch.path().join("ended"));
    let cleaned = "1 1 (true, false, false) false true blocked true\n\
                   1 1 (true, false, false) false true failed true";
    assert_eq!(
        read.as_deref().ok(),
        Some(cleaned),
        "the child's end: {ended}"
    );
    assert!(ended.success(), "{ended}");
}

fn owner_cleanup(blocked_end: bool) -> String {
    const MARK: &str = "cell-unstopped";
    let host = super::binding::Host::system();
    let (scratch, mut vars) = launchable_in(private_scratch());
    let state = scratch.path().join("state");
    let base = {
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        super::inputs::Reader(&var).base().unwrap()
    };
    let identity = super::record::identity(&base, "vol-held", "nvme1n1");
    state::publish(
        &scratch.held_at(&state),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let start = start_record(&base, 1, BOOT, (1_000_000, None, None), true);
    state::publish(
        &scratch.held_at(&state),
        &record_name("start", 1),
        start.as_bytes(),
    )
    .unwrap();
    launch_data(&mut vars, include_bytes!("fixtures/workload.json"));
    let (took, end) = (record_name("took", 1), record_name("end", 1));
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let bound = Bound::on("nvme");
    let (pair, boot) = (bound.mappings.pair(), bound.mappings.pair().1);
    let binder = super::binding::Binder::new(bound.binder().host().clone(), state.clone());
    let now = std::cell::Cell::new(0);
    let stepped = || {
        now.set(now.get() + 40_000_000);
        Some(now.get())
    };
    let mut served = 0;
    let stands = |dir: &Path| match std::fs::symlink_metadata(dir.join(MARK)) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => panic!("{MARK}: {error}"),
    };
    let marks = std::cell::Cell::new((false, true, true));
    let exit = owner_as(&var, (euid(), (0, &host)), |exercise, ordinal, _, _| {
        served += 1;
        bound.mappings.write(&scratch.held_at(&state));
        let hand = Hand {
            base: &exercise.base,
            ordinal,
            serial: SERIAL,
            binder: &binder,
            early: true,
            clock: &stepped,
            read: &super::measure::kernel_node,
            wait: &crate::storage::device::spdk::hardware_tests::cell::measure::read_inline,
            stop_asked: &|| false,
            pause: &|delay, _| std::thread::sleep(delay),
        };
        owned(&exercise.base, ordinal, |lock| {
            let dir = exercise.base.state.as_path();
            for blocked in [&took, &end].into_iter().take(1 + usize::from(blocked_end)) {
                std::fs::create_dir(dir.join(blocked)).unwrap();
            }
            let admitted = super::binding::admitted_volume(&lock, pair, SERIAL, None).unwrap();
            let refused = taken(dir, ordinal, boot, true).unwrap_err();
            let written = std::fs::read(dir.join(MARK)).ok().as_deref() == Some(boot.as_bytes());
            let unbound = Err("the environment stayed up".to_owned());
            assert!(relinquished(dir, (ordinal, boot, true), &refused, unbound));
            let cleared = stands(dir);
            hand.back(lock, Some(&admitted), false);
            marks.set((written, cleared, stands(dir)));
            false
        })
    });
    let (mark, took, end) = (
        stands(&state),
        state.join(took).is_dir(),
        state.join(end).is_dir(),
    );
    let failed = end_record(&base, 1, Ended::Failed);
    let end = match (end, state::read(&state, &record_name("end", 1))) {
        (true, _) => "blocked",
        (false, Ok(Some(read))) if read == failed => "failed",
        _ => "other",
    };
    let released = (
        std::fs::read(super::binding::mappings_path(&state)).ok(),
        bound.overrides(),
    );
    let restored = released == (None, (RESTORED.to_owned(), UNRESTORED.to_owned()));
    let marks = marks.get();
    format!("{exit} {served} {marks:?} {mark} {took} {end} {restored}")
}

#[test]
fn start_spells_its_executable_as_the_path_s_utf_8_or_refuses_it() {
    use super::commands::spelled;
    use std::os::unix::ffi::OsStrExt;
    let unspelled = std::ffi::OsStr::from_bytes(b"/opt/\xff/cell-tests");
    assert_eq!(spelled(Ok(unspelled.into())), None);
    let replaced = "/opt/\u{fffd}/cell-tests";
    assert_eq!(spelled(Ok(replaced.into())).as_deref(), Some(replaced));
    assert_eq!(spelled(Err(std::io::ErrorKind::NotFound.into())), None);
    let source = include_str!("commands.rs");
    let launched = &source[source.find("\npub(crate) fn launched(").unwrap()..];
    let launched = &launched[..launched.find("\n}\n").unwrap()];
    let at = |text: &str| launched.find(text).unwrap();
    assert!(at("spelled(std::env::current_exe())") < at("launch_of(held)"));
}

/// `Told` calls `hook`, when present, after its binder's `Reads::held` returns, while the caller still holds the
/// owner lock.
#[derive(Default)]
struct Seams<'h> {
    hook: Option<&'h dyn Fn()>,
    released: Option<&'h dyn Fn()>,
    passed: &'h [(&'h str, &'h str)],
    reads: &'h [&'h str],
    case: Option<&'static str>,
    bind: Option<&'h dyn Fn() -> Result<Option<Recorded>, super::binding::Unbound>>,
    resolved: Option<&'h dyn Fn() -> Option<String>>,
    release: Option<&'h dyn Fn()>,
    stated: Option<&'h str>,
}

impl super::measure::Reads for Told<'_> {
    fn host(&self) -> &super::binding::Host {
        self.0.host()
    }

    fn held(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
    ) -> Result<Option<(super::binding::Recorded, bool)>, String> {
        self.2.borrow_mut().push("held");
        let held = super::measure::Reads::held(&self.0, lock, pair);
        if let Some(hook) = self.3.hook {
            hook();
        }
        held
    }

    fn resolved(&self, serial: &str) -> Result<super::binding::Resolved, String> {
        self.2.borrow_mut().push("resolved");
        if let Some(answer) = self.3.resolved.and_then(|resolved| resolved()) {
            return Err(answer);
        }
        super::measure::Reads::resolved(&self.0, serial)
    }
}

impl super::measure::Steps for Told<'_> {
    fn attached(&self, kind: &str) -> Result<(), String> {
        self.0.attached(kind)
    }

    fn state_dir(&self) -> &Path {
        self.2.borrow_mut().push("state_dir");
        super::measure::Steps::state_dir(&self.0)
    }

    fn bind(
        &self,
        serial: &str,
        manifest: &super::binding::Manifest,
        allow_no_iommu: bool,
    ) -> Result<Option<super::binding::Recorded>, super::binding::Unbound> {
        match self.3.bind {
            Some(bind) => bind(),
            None => super::measure::Steps::bind(&self.0, serial, manifest, allow_no_iommu),
        }
    }

    fn bound(
        &self,
        state: &Path,
        binding: &super::binding::Recorded,
        boot: &str,
        cpus: Option<super::owner::Cpus>,
    ) -> Result<(OwnerLock, crate::native::Environment), super::measure::Untenured> {
        self.0.bound(state, binding, boot, cpus)
    }

    fn release(
        &self,
        serial: &str,
        whole: Option<&super::binding::Recorded>,
        left: super::measure::Left<'_>,
    ) -> Result<super::binding::Recorded, String> {
        self.2.borrow_mut().push(match whole {
            Some(_) => "release whole",
            None => "release by serial",
        });
        if let Some(release) = self.3.release {
            release();
        }
        super::measure::Steps::release(&self.0, serial, whole, left)
    }
}

impl super::commands::Owner for Told<'_> {
    fn admitted(
        &self,
        lock: &OwnerLock,
        pair: (&str, &str),
        serial: &str,
        whole: Option<&super::binding::Recorded>,
    ) -> Result<super::binding::Recorded, super::owner::Refused> {
        self.0.admitted(lock, pair, serial, whole)
    }

    fn case(&self) -> &'static str {
        self.3.case.unwrap_or_else(|| self.0.case())
    }

    fn passed(&self) -> Vec<(String, String)> {
        let mut passed = self.0.passed();
        let own =
            (self.3.passed.iter()).map(|(name, value)| ((*name).to_owned(), (*value).to_owned()));
        passed.extend(own);
        passed
    }

    fn read_names(&self) -> Vec<String> {
        let mut reads = super::commands::Owner::read_names(&self.0);
        reads.extend(self.3.reads.iter().map(|name| (*name).to_owned()));
        reads
    }

    fn stated_volume(&self) -> Option<String> {
        self.3.stated.map(str::to_owned)
    }

    fn recorded_serial(&self) -> Result<Option<String>, String> {
        self.1.clone()
    }

    fn release_within(
        &self,
        lock: OwnerLock,
        serial: &str,
        whole: Option<&super::binding::Recorded>,
        left: super::measure::Left<'_>,
        ahead: super::measure::Ahead<'_>,
    ) -> Result<super::binding::Recorded, String> {
        self.2.borrow_mut().push(match whole {
            Some(_) => "release_under whole",
            None => "release_under by serial",
        });
        if let Some(release) = self.3.release {
            release();
        }
        let released =
            super::commands::Owner::release_within(&self.0, lock, serial, whole, left, ahead);
        if let Some(behind) = self.3.released {
            behind();
        }
        if released
            .as_ref()
            .is_err_and(|why| why.ends_with("the mappings file: mappings-volume"))
        {
            self.2.borrow_mut().push("refused mappings-volume");
        }
        released
    }

    fn waits_behind_its_bind(&self) -> bool {
        super::commands::Owner::waits_behind_its_bind(&self.0)
    }
}

#[test]
fn the_owner_reads_the_held_serial_through_its_kind_ahead_of_its_serve() {
    if let Err(premise) = on_two_low_cpus(the_owner_s_read_through_its_kind_on_low_cpus) {
        eprintln!("skipped: the owner's rows: {premise}");
    }
}

fn the_owner_s_read_through_its_kind_on_low_cpus() {
    use super::binding::{Binder, Host};
    use super::commands::{Kind, Owner, owner_by};
    const SERIAL: &str = "vol0123456789abcdef0";
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the owner's guard needs the host's PID namespace");
        return;
    }
    let scratch = private_scratch();
    let root = scratch.path();
    let state = root.join("state");
    std::fs::create_dir(&state).unwrap();
    std::fs::set_permissions(&state, Permissions::from_mode(0o700)).unwrap();
    let workload = root.join("workload.json");
    std::fs::write(&workload, include_str!("fixtures/workload.json")).unwrap();
    let mut vars = vars(&state);
    let workload = workload.to_str().unwrap().to_owned();
    vars.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), workload);
    launch_data(&mut vars, include_bytes!("fixtures/workload.json"));
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let held = super::inputs::Reader(&var).base().unwrap();
    let identity = super::record::identity(&held, SERIAL, "nvme1n1");
    state::publish(
        &scratch.held_at(&state),
        super::record::IDENTITY,
        identity.as_bytes(),
    )
    .unwrap();
    let start = start_record(&held, 1, BOOT, (1_000_000, None, None), true);
    state::publish(
        &scratch.held_at(&state),
        &record_name("start", 1),
        start.as_bytes(),
    )
    .unwrap();
    let made = std::cell::Cell::new(0);
    let run = |vars: &HashMap<String, String>, kind: Kind<'_>| {
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let before = tree(root);
        let mut seen = Vec::new();
        let exit = owner_by(&var, (euid(), (0, &host)), kind, |_, turn, _| {
            seen.push((turn.0, turn.1.0.to_owned()));
            0
        });
        assert_eq!(tree(root), before, "the owner's reads write nothing");
        (exit, seen)
    };
    let ebs = |binder: Binder, word: Option<&str>| -> Result<Box<dyn Owner>, String> {
        made.set(made.get() + 1);
        assert_eq!(
            word,
            Some("made-warm"),
            "the word of the snapshot that gives the shape"
        );
        Ok(Box::new(binder))
    };
    let told = |serial: Result<Option<&str>, &str>| {
        let serial = serial
            .map(|serial| serial.map(str::to_owned))
            .map_err(str::to_owned);
        move |binder: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
            Ok(Box::new(Told(
                binder,
                serial.clone(),
                Default::default(),
                Seams::default(),
            )))
        }
    };
    let reached = (0, vec![(1, SERIAL.to_owned())]);
    let refused = (2, Vec::new());
    assert_eq!(run(&vars, &ebs), reached, "no record");
    Record::sample().write(&scratch.held_at(&state));
    assert_eq!(run(&vars, &ebs), reached, "the volume's own record");
    assert_eq!(made.get(), 2);
    let other = Record::sample().swapped("vol0123456789abcdef1", "0000:00:1f.0");
    let mut others = vec![(other, "a record of another volume")];
    others.extend(
        (Record::sample().of_another_kind()).map(|record| (record, "a record of another kind")),
    );
    let mut leaf = vars.clone();
    leaf.insert("KESTRIKE_CELL_DEVICE".to_owned(), "/dev/nvme2n1".to_owned());
    for (record, row) in others {
        record.write(&scratch.held_at(&state));
        assert_eq!(run(&vars, &ebs), refused, "{row}");
        for admitted in [Some(SERIAL), None] {
            assert_eq!(run(&vars, &told(Ok(admitted))), reached, "{row}");
            assert_eq!(run(&leaf, &told(Ok(admitted))), reached, "{row}");
        }
        let named = told(Ok(Some("AWS1F2E3D4C5B6A7980")));
        assert_eq!(run(&vars, &named), refused, "{row}");
        assert_eq!(run(&vars, &told(Err("refused"))), refused, "{row}");
    }
    let refusing = |_: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        Err("a refused kind".to_owned())
    };
    Record::sample().write(&scratch.held_at(&state));
    assert_eq!(run(&vars, &refusing), refused);
    assert_eq!(
        run(&leaf, &ebs),
        reached,
        "the same volume under another node"
    );
}

#[test]
fn start_gives_its_factory_the_workload_s_kind_word_ahead_of_its_first_unit_act() {
    use super::binding::{Binder, Host};
    use super::commands::{Owner, start_by};
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: start's guard needs the host's PID namespace");
        return;
    }
    let (scratch, vars) = launchable_in(private_scratch());
    let root = scratch.path();
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let words = std::cell::RefCell::new(Vec::new());
    let made_of = std::cell::RefCell::new(Vec::<std::path::PathBuf>::new());
    let run = |refused: Option<&str>| {
        let stood = held_tree(root);
        let made = std::cell::Cell::new(0);
        let kind = |binder: Binder, word: Option<&str>| -> Result<Box<dyn Owner>, String> {
            words.borrow_mut().push(word.map(str::to_owned));
            made_of.borrow_mut().push(binder.state_dir().to_owned());
            match refused {
                Some(why) => Err(why.to_owned()),
                None => Ok(Box::new(binder)),
            }
        };
        let mut launched = Vec::new();
        let read = SNAPSHOTS.get();
        let exit = start_by(
            &var,
            (euid(), (0, &host)),
            &kind,
            |_| {
                made.set(made.get() + 1);
                Counted(0)
            },
            |exercise, _, _, units, binder, workload_sha256| {
                launched.push((units.0, binder.case(), workload_sha256.to_owned()));
                // The launch's base and the binder name one directory, spelled as the descriptor start holds.
                let made = made_of.borrow().last().cloned();
                assert_eq!(made.as_ref(), Some(&exercise.base.state));
                let held = std::fs::canonicalize(&exercise.base.state).unwrap();
                let stated = Path::new(&vars["KESTRIKE_CELL_STATE"]);
                assert_eq!(held, std::fs::canonicalize(stated).unwrap());
                0
            },
        );
        assert_eq!(stood.after(), stood.before, "start's reads write nothing");
        assert_eq!(SNAPSHOTS.get() - read, 1, "one read of the workload");
        (exit, made.get(), launched)
    };
    assert_eq!(run(Some("kind made-warm: refused")), (2, 0, Vec::new()));
    let case = super::units::OWNER_CASE;
    assert_eq!(run(None), (0, 1, vec![(1, case, loaded_digest())]));
    let word = Some("made-warm".to_owned());
    assert_eq!(*words.borrow(), [word.clone(), word]);
    // Start makes its binder of the directory it holds, spelled as a held descriptor, so its bind, its locks and
    // the unwind's release stay in that directory whatever the configured path names later.
    for made in made_of.borrow().iter() {
        assert!(
            made.starts_with("/proc/thread-self/fd"),
            "{}",
            made.display()
        );
    }
    assert_eq!(made_of.borrow().len(), 2);
}

/// `start_by` passes the owner returned by `kind` to the launch callback. `submitted` emits exactly one case argument immediately after `--exact`: `PAIRED_CASE` for the override or `OWNER_CASE` for the default.
#[test]
fn a_kind_whose_owner_names_its_own_case_launches_its_unit_on_that_case() {
    use super::binding::{Binder, Host};
    use super::commands::{Owner, start_by, submit_bound};
    use super::units::OWNER_CASE;
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: start's guard needs the host's PID namespace");
        return;
    }
    let (_scratch, vars) = launchable_in(private_scratch());
    let _quiet = super::binding::spawn_quiet();
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    for (named, case, other) in [
        (Some(PAIRED_CASE), PAIRED_CASE, OWNER_CASE),
        (None, OWNER_CASE, PAIRED_CASE),
    ] {
        let bound = Bound::on("nvme");
        let steps = Steps::default();
        let kind = |_: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
            let seams = Seams {
                case: named,
                ..Seams::default()
            };
            let told = Told(bound.binder(), Ok(None), steps.clone(), seams);
            Ok(Box::new(told))
        };
        let mut ran = Vec::new();
        let exit = start_by(
            &var,
            (euid(), (0, &host)),
            &kind,
            |_| Counted(0),
            |_, _, _, _, owner, workload_sha256| {
                let (base, binding) = admitted_on(&bound);
                let launch = || Ok(());
                let mut units = Recording::new(&launch);
                let now = std::cell::Cell::new(0);
                let given = (&base, 1, EXECUTABLE, workload_sha256);
                let clock = || stepped(&now);
                let unopened = submit_bound(&var, owner, given, &binding, &mut units, &clock);
                ran = units.ran;
                exit_told(unopened)
            },
        );
        assert_eq!(exit, 1, "{case}: the wait ends with an absent open record");
        lane(&ran, case);
        assert!(ran.iter().flatten().all(|word| word != other), "{ran:?}");
    }
}

#[test]
fn start_of_forwards_its_kind_to_start_by_and_its_binder_to_the_launch() {
    let source = include_str!("commands.rs");
    let start_of = &source[source.find("\npub(crate) fn start_of(").unwrap()..];
    let start_of = crate::oracle::guard_tests::tokens(&start_of[..start_of.find("\n}\n").unwrap()]);
    for (name, uses) in [("kind", 2), ("binder", 2)] {
        let count = start_of.iter().filter(|token| **token == name).count();
        assert_eq!(count, uses, "{name}: {start_of:?}");
    }
    let start_of = start_of.concat();
    let forwards = [
        "letvar:Var<'_>=&passed_once(var);letmicros=",
        "start_by(var,(0,(own_euid(),&host)),kind,",
        "|exercise,held,manifest,units,binder,workload_sha256|{launched(var,held,binder,(exercise,manifest,workload_sha256),units,",
    ];
    for forward in forwards {
        assert_eq!(start_of.matches(forward).count(), 1, "{start_of}");
    }
    assert_eq!(start_of.matches("Binder").count(), 0, "{start_of}");
    assert_eq!(start_of.matches("ebs").count(), 0, "{start_of}");
}

const STALLED_LOCKED: &str = "KESTRIKE_CELL_CASE_STALLED_LOCKED";
const OCCUPANT: &str = "occupant-1-1.service";

fn occupant() -> Vec<Live> {
    vec![Live {
        unit: OCCUPANT.to_owned(),
        state: None,
        named: true,
    }]
}

/// Each row's refusal is written under the lifecycle lock's hold: the cycle's listing shows a live unit, or a bind
/// is refused as unrestored with no record. The parent takes the lifecycle lock while a full pipe blocks the
/// child's diagnostic.
#[test]
fn a_start_refused_under_the_lifecycle_lock_frees_it_ahead_of_a_stalled_diagnostic() {
    use super::exercise::USAGE;
    if let Some(root) = stalled_child_root(STALLED_LOCKED) {
        return locked_refusal_child(&root);
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_start_refused_under_the_lifecycle_lock_frees_it_ahead_of_a_stalled_diagnostic",
    );
    let active = super::units::named(&occupant());
    let kept = "start holds no record of its bind: it handed nothing back, and the binding stands for stop";
    let rows = [
        (
            "unit",
            format!(
                "cell: the unit {active} is still active\n{USAGE}\ncell: refused with 2: the unit {active} is still active\n"
            ),
            "2",
        ),
        (
            "unrestored",
            format!("cell: {kept}\ncell: bind: refused\n"),
            "1",
        ),
    ];
    for (row, said, exit) in rows {
        let (scratch, _) = launchable();
        let root = scratch.path();
        let state = root.join("state");
        super::owner_tests::put(&root.join("row"), row.as_bytes()).unwrap();
        let (err, ended) = stalled(case, (STALLED_LOCKED, root), || lifecycle(&state));
        assert!(ended.success(), "{row}: {ended}");
        assert_eq!(err, said, "{row}");
        let read = std::fs::read_to_string(root.join("ended"));
        assert_eq!(read.as_deref().ok(), Some(exit), "{row}");
        assert!(!super::binding::mappings_path(&state).exists(), "{row}");
    }
}

/// `Spanned` reports an empty census and records, at `active`, `run`, `shows` and `stop`, whether the state
/// directory's lifecycle lock is held. With `opens` set, `run` publishes the ready and open records of the launch that
/// the unit's words state.
struct Spanned<'a> {
    state: &'a Path,
    opens: bool,
    held: Vec<(&'static str, bool)>,
    ran: Vec<Vec<String>>,
    stopped: Vec<String>,
}

impl Spanned<'_> {
    fn note(&mut self, call: &'static str) {
        let taken = lifecycle(self.state)
            .map(drop)
            .map_err(|error| error.kind());
        let held = taken == Err(std::io::ErrorKind::WouldBlock);
        self.held.push((call, held));
    }

    fn opened(&self, words: &[String]) -> std::io::Result<()> {
        use std::os::unix::fs::MetadataExt;
        let stated = |name: &str| {
            let set = format!("--setenv={}=", super::inputs::Reader::name(name));
            let value = words.iter().find_map(|word| word.strip_prefix(&set));
            value
                .map(str::to_owned)
                .ok_or_else(|| std::io::Error::other(set))
        };
        let meta = std::fs::metadata(self.state)?;
        let mut base = base(self.state);
        base.launch = Some(Launch {
            id: stated("LAUNCH")?,
            state: (meta.dev(), meta.ino()),
        });
        readied(&base, 1, &stated("WORKLOAD_SHA256")?)?;
        let open = open_record(&base, 1, &opened(Opened::Warm));
        state::publish(self.state, &record_name("open", 1), open.as_bytes())
    }
}

impl Units for Spanned<'_> {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        self.note("active");
        Ok(Vec::new())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        self.note("stop");
        self.stopped.push(unit.to_owned());
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

impl super::units::Runner for Spanned<'_> {
    fn run(&mut self, words: &[String]) -> Result<(), Unlaunched> {
        self.note("run");
        self.ran.push(words.to_vec());
        match self.opens {
            true => (self.opened(words)).map_err(|error| Unlaunched::Unknown(error.to_string())),
            false => Ok(()),
        }
    }

    fn deadline(&self) -> Result<u64, String> {
        let now = super::measure::clock_us().ok_or("the clock")?;
        Ok(now + CHILD_LIMIT_S * 1_000_000)
    }

    fn shows(&mut self, _: &str, _: &Path, _: u64, _: Option<&Launch>) -> Result<bool, String> {
        self.note("shows");
        Ok(true)
    }
}

/// `launched` holds the lifecycle lock at every call of its units and at the release: the census, the submission and,
/// where the unit leaves no open record, the unwind's stop. The lock is free when `launched` returns.
#[test]
fn a_launch_over_a_reusable_binding_submits_its_unit_under_the_lifecycle_lock() {
    use std::os::unix::fs::MetadataExt;
    let _quiet = super::binding::spawn_quiet();
    for (opens, exit) in [(true, 0), (false, 1)] {
        let bound = Bound::under(state_scratch(), "vfio-pci");
        let state = bound.state.as_path();
        std::fs::set_permissions(state, Permissions::from_mode(0o700)).unwrap();
        let mut vars = vars(state);
        vars.insert("KESTRIKE_CELL_DEVICE".to_owned(), "/dev/nvme7n1".to_owned());
        vars.insert("KESTRIKE_CELL_LIMIT_S".to_owned(), "1".to_owned());
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let exercise = Exercise::read(&var).unwrap();
        let identity = super::record::identity(&exercise.base, SERIAL, "nvme7n1");
        state::publish(state, super::record::IDENTITY, identity.as_bytes()).unwrap();
        let manifest = bound.mappings.manifest();
        let held_at_release = std::cell::RefCell::new(Vec::new());
        let probe = || {
            let taken = lifecycle(state).map(drop).map_err(|error| error.kind());
            let held = taken == Err(std::io::ErrorKind::WouldBlock);
            held_at_release.borrow_mut().push(held);
        };
        let seams = Seams {
            release: Some(&probe),
            ..Seams::default()
        };
        let steps = Steps::default();
        let binder = Told(bound.binder(), Ok(None), steps.clone(), seams);
        let host = bound.binder().host().clone();
        let mut units = Spanned {
            state,
            opens,
            held: Vec::new(),
            ran: Vec::new(),
            stopped: Vec::new(),
        };
        let digest = loaded_digest();
        let inputs = (&exercise, &manifest, digest.as_str());
        let clocks = ((Some(1), None, None), true);
        let held = state_held(state, euid()).unwrap();
        let launched = super::commands::launched;
        let caller = (euid(), &host);
        let ended = launched(&var, &held, &binder, inputs, &mut units, clocks, caller);
        assert_eq!(ended, exit, "opens {opens}: {:?}", units.held);
        let unit = super::units::unit_name(&exercise.base, 1);
        let [words] = &units.ran[..] else {
            panic!("opens {opens}: one submission: {:?}", units.ran)
        };
        assert!(words.contains(&format!("--unit={unit}")), "{words:?}");
        let meta = held.metadata().unwrap();
        let stated = format!(
            "--setenv=KESTRIKE_CELL_STATE_ID={}:{}",
            meta.dev(),
            meta.ino()
        );
        assert!(words.contains(&stated), "{stated}: {words:?}");
        let calls: Vec<&str> = units.held.iter().map(|(call, _)| *call).collect();
        let free: Vec<_> = units.held.iter().filter(|(_, held)| !held).collect();
        assert!(
            free.is_empty(),
            "opens {opens}: a call with the lock free: {free:?}"
        );
        assert_eq!(calls.first(), Some(&"active"), "the census: {calls:?}");
        let stopped: Vec<String> = (!opens).then_some(unit).into_iter().collect();
        assert_eq!(units.stopped, stopped, "opens {opens}");
        let released: Vec<bool> = (!opens).then_some(true).into_iter().collect();
        let probed = held_at_release.borrow().clone();
        assert_eq!(probed, released, "opens {opens}: the lock at each release");
        assert_eq!(released_steps(&steps).len(), released.len(), "{steps:?}");
        assert!(state.join(record_name("start", 1)).is_file());
        assert!(lifecycle(state).is_ok(), "opens {opens}: the lock is free");
    }
}

#[test]
fn a_start_whose_custody_mark_stands_behind_its_bind_s_read_submits_no_unit() {
    let _quiet = super::binding::spawn_quiet();
    let bound = Bound::under(state_scratch(), "vfio-pci");
    let state = bound.state.as_path();
    std::fs::set_permissions(state, Permissions::from_mode(0o700)).unwrap();
    let mut vars = vars(state);
    vars.insert("KESTRIKE_CELL_DEVICE".to_owned(), "/dev/nvme7n1".to_owned());
    vars.insert("KESTRIKE_CELL_LIMIT_S".to_owned(), "1".to_owned());
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let exercise = Exercise::read(&var).unwrap();
    let identity = super::record::identity(&exercise.base, SERIAL, "nvme7n1");
    state::publish(state, super::record::IDENTITY, identity.as_bytes()).unwrap();
    let manifest = bound.mappings.manifest();
    let host = bound.binder().host().clone();
    let boot = host.instance_and_boot().unwrap().1;
    let marks = std::cell::Cell::new(0);
    let hook = || {
        marks.set(marks.get() + 1);
        if marks.get() == 2 {
            super::measure::mark(state, &boot).unwrap();
        }
    };
    let seams = Seams {
        hook: Some(&hook),
        ..Seams::default()
    };
    let binder = Told(bound.binder(), Ok(None), Steps::default(), seams);
    let mut units = Spanned {
        state,
        opens: true,
        held: Vec::new(),
        ran: Vec::new(),
        stopped: Vec::new(),
    };
    let digest = loaded_digest();
    let inputs = (&exercise, &manifest, digest.as_str());
    let clocks = ((Some(1), None, None), true);
    let held = state_held(state, euid()).unwrap();
    let launched = super::commands::launched;
    let caller = (euid(), &host);
    let ended = launched(&var, &held, &binder, inputs, &mut units, clocks, caller);
    assert!(marks.get() >= 2, "the bind read the mappings record again");
    assert_eq!(ended, 1, "the custody check: {:?}", units.held);
    assert!(units.ran.is_empty(), "no unit: {:?}", units.ran);
    assert!(state.join(record_name("start", 1)).is_file());
    assert!(lifecycle(state).is_ok(), "the lock is free");
}

fn locked_refusal_child(root: &Path) {
    use super::binding::{Binder, INSTANCE, Manifest, Unbound};
    let host = super::measure_steps_tests::made_host(&root.join("host"), INSTANCE, BOOT);
    let bdf = Record::sample().standing(Check::Current).unwrap().0;
    planted(&host, "nvme1", bdf.bdf(), SERIAL, EBS);
    on_driver(&host, bdf.bdf(), "nvme");
    let vars = launch_vars(root);
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let exercise = Exercise::read(&var).unwrap();
    let manifest = Manifest::read(&exercise.base.wc_manifest, euid()).unwrap();
    let row = std::fs::read_to_string(root.join("row")).unwrap();
    let live = match row.as_str() {
        "unit" => occupant(),
        _ => Vec::new(),
    };
    let refused = || {
        Err(Unbound {
            why: "refused".to_owned(),
            unrestored: true,
            manifest: false,
        })
    };
    let seams = Seams {
        bind: (row == "unrestored").then_some(&refused),
        ..Seams::default()
    };
    let binder = Binder::new(host.clone(), exercise.base.state.clone());
    let binder = Told(binder, Ok(None), Steps::default(), seams);
    let clocks = ((Some(1), None, None), true);
    let digest = loaded_digest();
    let inputs = (&exercise, &manifest, digest.as_str());
    let mut units = Marking(root, live);
    let caller = (euid(), &host);
    let held = state_held(&exercise.base.state, euid()).unwrap();
    let launched = super::commands::launched;
    let exit = launched(&var, &held, &binder, inputs, &mut units, clocks, caller);
    super::owner_tests::put(&root.join("ended"), exit.to_string().as_bytes()).unwrap();
}

/// A fill, and a check that finds no ledger, exit 2 with no ledger and no pattern record added while another
/// command holds the lifecycle lock, and exit 1 where the lock's name holds a directory. A check over a standing
/// ledger adds no entry and takes no lock. Each runs to its end once the lock is free.
#[test]
fn a_fill_and_a_check_that_add_entries_beside_a_held_lifecycle_lock_are_refused() {
    let cell = Cell::new(Opened::Warm);
    let mut mem = Mem::new();
    mem.pattern = cell.exercise.loaded().unwrap().0;
    let held = lifecycle(cell.dir()).unwrap();
    let stood = held_tree(cell.dir());
    assert_eq!(cell.fill(&mut mem), 2, "a fill inside the span");
    assert_eq!(cell.connects.get(), 1, "the fill reached its connect");
    assert_eq!(stood.after(), stood.before, "the fill wrote nothing");
    assert_eq!(mem.asked, 0, "the fill sent no request");
    cell.pattern_published();
    let stood = held_tree(cell.dir());
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, out.as_str()), (2, ""), "a check with no ledger");
    assert_eq!(stood.after(), stood.before, "the check wrote nothing");
    assert_eq!(mem.asked, 0, "the check sent no request");
    drop(held);
    std::fs::remove_file(cell.dir().join(LIFECYCLE)).unwrap();
    std::fs::create_dir(cell.dir().join(LIFECYCLE)).unwrap();
    let stood = held_tree(cell.dir());
    assert_eq!(
        cell.fill(&mut mem),
        1,
        "a fill over a directory at the lock"
    );
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!((exit, out.as_str()), (1, ""), "a check over a directory");
    assert_eq!(stood.after(), stood.before, "neither wrote an entry");
    assert_eq!(mem.asked, 0, "neither sent a request");
    std::fs::remove_dir(cell.dir().join(LIFECYCLE)).unwrap();
    assert_eq!(cell.fill(&mut mem), 0, "a fill behind the span");
    assert!(cell.dir().join(LEDGER).is_file());
    let asked = mem.asked;
    let held = lifecycle(cell.dir()).unwrap();
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "a check over a standing ledger: {out}");
    assert!(mem.asked > asked, "the check sent its requests");
    drop(held);
}

/// `Probing` forwards each request to its `Mem` and takes the lifecycle lock inside the request.
struct Probing<'m>(&'m mut Mem, std::path::PathBuf, u32);

impl Call for &mut Probing<'_> {
    fn call(&mut self, request: Request) -> Result<Reply, String> {
        drop(lifecycle(&self.1).expect("the lifecycle lock is free inside a request"));
        self.2 += 1;
        (&mut *self.0).call(request)
    }
}

/// Fill holds the lifecycle lock while it creates the ledger, and a check that finds no ledger holds it while it
/// creates one. Both have dropped it by their first request, and a check's scan of a standing ledger runs with
/// the lock free.
#[test]
fn fill_and_check_hold_the_lifecycle_lock_through_the_ledger_s_creation_alone() {
    use super::binding::{RecordStep, SCRIPT, Script};
    use super::ledger::{SCANNED, WRITTEN};
    let probed = std::rc::Rc::new(std::cell::Cell::new(0));
    let probe = |cell: &Cell, free: bool| -> Box<dyn FnOnce()> {
        let (dir, probed) = (cell.dir().to_owned(), probed.clone());
        Box::new(move || {
            let taken = lifecycle(&dir).map(drop).map_err(|error| error.kind());
            let expected = match free {
                true => Ok(()),
                false => Err(std::io::ErrorKind::WouldBlock),
            };
            assert_eq!(
                taken, expected,
                "the lifecycle lock inside the ledger's step"
            );
            probed.set(probed.get() + 1);
        })
    };
    let check = |cell: &Cell, probing: &mut Probing<'_>| {
        let unprobed = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
        let dir = cell.dir().to_owned();
        let connect = move |_: &Exercise, _: &Pattern, _: &Opening| {
            drop(lifecycle(&dir).expect("the lifecycle lock is free at check's connect"));
            probing.2 += 1;
            Ok::<_, String>(probing)
        };
        let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
        let seen = seen("b1", true);
        checked(
            &cell.exercise,
            &seen,
            (unprobed, connect),
            &mut clock,
            &mut out,
            None,
        )
    };

    let cell = Cell::new(Opened::Warm);
    let mut mem = Mem::new();
    mem.pattern = cell.exercise.loaded().unwrap().0;
    let mut probing = Probing(&mut mem, cell.dir().to_owned(), 0);
    WRITTEN.set(Some(probe(&cell, false)));
    let published = std::rc::Rc::new(std::cell::Cell::new(0));
    let (dir, renamed) = (cell.dir().to_owned(), published.clone());
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::Rename {
                let taken = lifecycle(&dir).map(drop).map_err(|error| error.kind());
                let held = Err(std::io::ErrorKind::WouldBlock);
                assert_eq!(taken, held, "the lock at the pattern record's rename");
                renamed.set(renamed.get() + 1);
            }
        }),
    }));
    let call = &mut probing;
    let connect = move |_: &Exercise, _: &Pattern, _: &Opening| Ok::<_, String>(call);
    let ended = filled(&cell.exercise, connect);
    SCRIPT.take();
    assert_eq!(ended, 0);
    assert_eq!(
        probed.get(),
        1,
        "the fill created its ledger under the lock"
    );
    assert_eq!(
        published.get(),
        1,
        "the fill published its pattern record under the lock"
    );
    assert!(probing.2 > 0, "the fill's requests ran with the lock free");

    probing.2 = 0;
    SCANNED.set(Some(probe(&cell, true)));
    assert_eq!(check(&cell, &mut probing), 0);
    assert_eq!(probed.get(), 2, "the check scanned the standing ledger");
    assert!(
        probing.2 > 1,
        "the check's connect and its requests ran with the lock free"
    );
    drop(cell);

    let cell = Cell::new(Opened::Warm);
    cell.pattern_published();
    let mut mem = Mem::new();
    mem.pattern = cell.exercise.loaded().unwrap().0;
    let mut probing = Probing(&mut mem, cell.dir().to_owned(), 0);
    WRITTEN.set(Some(probe(&cell, false)));
    let exit = check(&cell, &mut probing);
    assert_eq!(
        probed.get(),
        3,
        "the check created its ledger under the lock: {exit}"
    );
    assert_eq!(exit, 0, "the check over its new ledger");
    assert!(
        probing.2 > 1,
        "the check's connect and a request ran with the lock free"
    );
    assert!(lifecycle(cell.dir()).is_ok(), "the check freed the lock");
}

mod lease_tests;

#[test]
fn the_lock_file_case_takes_its_lease_request_from_the_cell_s_own_directory() {
    let root = concat!("crate::", "lease");
    let source = include_str!("commands_tests.rs");
    assert!(!source.contains(root), "the cell's cases name {root}");
    let request = include_str!("commands_tests/lease_tests.rs");
    assert!(
        !request.contains("crate::"),
        "the request names an item of the crate"
    );
}

/// A lease on the lock file fails its nonblocking open with `EWOULDBLOCK` while the lock is free. `lifecycle` reports
/// that open as `ResourceBusy`, and a fill exits 1 with nothing added. A fill beside a held lock exits 2.
#[test]
fn a_lock_file_whose_open_would_block_is_an_open_error_and_no_held_lock() {
    use super::commands::roomed;
    use super::exercise::FILL_RESERVE;
    use std::io::ErrorKind;
    use std::os::fd::AsRawFd;
    let cell = Cell::new(Opened::Warm);
    let (dir, base) = (cell.dir(), &cell.exercise.base);
    let mut mem = Mem::new();
    mem.pattern = cell.exercise.loaded().unwrap().0;
    drop(lifecycle(dir).unwrap());
    let mut opened = std::fs::OpenOptions::new();
    let leased = opened.write(true).open(dir.join(LIFECYCLE)).unwrap();
    let fd = leased.as_raw_fd();
    let granted = lease_tests::granted(&leased, libc::F_WRLCK);
    let granted = granted.unwrap_or_else(|refused| panic!("the lock file's lease: {refused}"));
    if !granted {
        eprintln!("skipped: the file system gives no lease on the lock file");
        return;
    }
    let blocked = lifecycle(dir).map(drop).map_err(|error| error.kind());
    assert_eq!(blocked, Err(ErrorKind::ResourceBusy), "the leased open");
    let refused = roomed(base, "fill", FILL_RESERVE).map(drop);
    let named = format!("{LIFECYCLE}: ResourceBusy");
    assert_eq!(refused, Err((1, named)), "an open that would block");
    let listed = || {
        let names = std::fs::read_dir(dir).unwrap();
        let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let stood = listed();
    assert_eq!(cell.fill(&mut mem), 1, "a fill over the leased lock file");
    assert_eq!(listed(), stood, "the fill added no entry");
    assert_eq!(mem.asked, 0, "the fill sent no request");
    // SAFETY: `fd` is this test's open descriptor, and the command takes an integer argument.
    assert_eq!(
        unsafe { libc::fcntl(fd, libc::F_SETLEASE, libc::F_UNLCK) },
        0
    );
    drop(leased);
    let held = lifecycle(dir).unwrap();
    let busy = roomed(base, "fill", FILL_RESERVE).map(drop);
    assert_eq!(busy.map_err(|(exit, _)| exit), Err(2), "a held lock");
    assert_eq!(cell.fill(&mut mem), 2, "a fill beside a held lock");
    drop(held);
}

/// The fill's count under the lifecycle lock sees entries that arrive behind its preflight count: the fill exits 2
/// with no ledger and no pattern record, and its lock is free again.
#[test]
fn a_fill_whose_directory_grows_behind_its_preflight_is_refused_under_the_lifecycle_lock() {
    use super::exercise::{FILL_RESERVE, SCAN_ENTRIES};
    for (late, exit) in [(0, 0), (1, 2)] {
        let cell = Cell::new(Opened::Warm);
        let dir = cell.dir();
        let stood = counted(dir);
        for entry in stood..SCAN_ENTRIES - FILL_RESERVE {
            std::fs::File::create_new(dir.join(format!("foreign-{entry}"))).unwrap();
        }
        let mut mem = Mem::new();
        mem.pattern = cell.exercise.loaded().unwrap().0;
        let ended = filled(&cell.exercise, |_: &Exercise, _: &Pattern, _: &Opening| {
            for entry in 0..late {
                std::fs::File::create_new(dir.join(format!("foreign-late-{entry}"))).unwrap();
            }
            Ok::<_, String>(&mut mem)
        });
        let row = format!("entries behind the preflight: {late}");
        assert_eq!(ended, exit, "{row}");
        let wrote = dir.join(LEDGER).exists() || dir.join("cell-pattern").exists();
        assert_eq!(wrote, exit == 0, "{row}: the ledger and the pattern record");
        assert!(lifecycle(dir).is_ok(), "{row}: the lifecycle lock is free");
    }
}

/// Behind the link, a failed directory sync leaves the created file at the ledger's name with its durability
/// unknown, so check exits 1. A creation refused at the link, and a name taken between check's read of the ledger's
/// absence and its lock, exit 2 and the name keeps the entry that took it.
#[test]
fn a_check_whose_ledger_creation_fails_behind_its_link_exits_1_and_names_the_ledger() {
    use super::binding::{RecordStep, SCRIPT, Script, Scripted};
    use super::commands::{UNLEDGERED, ledgered};
    use super::ledger::{LEFT, WRITTEN};
    type Hook = Box<dyn FnOnce()>;
    let unsynced = || -> Hook {
        Box::new(|| {
            SCRIPT.set(Some(Script {
                outcomes: vec![(RecordStep::DirectorySync, Scripted::Errno(libc::EIO))],
                reached: vec![],
                observe: Box::new(|_| {}),
            }));
        })
    };
    let taken = |dir: &Path| -> Hook {
        let name = dir.join(LEDGER);
        Box::new(move || super::owner_tests::put(&name, b"another").unwrap())
    };
    let left = format!(
        "the ledger: InputOutputError; {LEFT}; the creation's outcome is unknown: the entry {LEDGER} may stand in the state directory"
    );
    let rows = [
        ("behind the link", 1, left.as_str()),
        ("at the link", 2, "the ledger: AlreadyExists"),
        (
            "behind check's read",
            2,
            "the ledger's name was taken behind check's read of its absence",
        ),
    ];
    for (row, exit, reason) in rows {
        let (linked, early) = (row != "behind check's read", row == "at the link");
        let hooked = |dir: &Path| match row {
            "behind the link" => WRITTEN.set(Some(unsynced())),
            "at the link" => WRITTEN.set(Some(taken(dir))),
            _ => {
                UNLEDGERED.set(Some(taken(dir)));
                WRITTEN.set(Some(Box::new(|| {})));
            }
        };
        let cell = Cell::new(Opened::Warm);
        cell.pattern_published();
        let dir = cell.dir();
        let workload = cell.exercise.snapshot().unwrap();
        let (pattern, _) = cell.exercise.shaped(&workload, None).unwrap();
        let (_, opening) = last_open(&cell.exercise, &workload).unwrap();
        hooked(dir);
        let refused = ledgered(&cell.exercise, &pattern, &opening, (None, None)).map(drop);
        let script = SCRIPT.take();
        assert_eq!(refused, Err((exit, reason.to_owned())), "{row}");
        let began = WRITTEN.take().is_none();
        assert_eq!(began, linked, "{row}: the creation began");
        let synced = script.is_some_and(|script| script.outcomes.is_empty());
        assert_eq!(synced, linked && !early, "{row}: the directory sync");
        let stands = std::fs::read(dir.join(LEDGER)).unwrap();
        let own = linked && !early;
        assert_eq!(stands != b"another", own, "{row}: the ledger's name");
        assert!(lifecycle(dir).is_ok(), "{row}: the lifecycle lock is free");
        drop(cell);

        let cell = Cell::new(Opened::Warm);
        cell.pattern_published();
        let mut mem = Mem::new();
        mem.pattern = cell.exercise.loaded().unwrap().0;
        hooked(cell.dir());
        let (ended, out) = cell.check(&seen("b1", true), Some(&mut mem));
        SCRIPT.take();
        WRITTEN.take();
        assert_eq!((ended, out.as_str()), (exit, ""), "{row}: check's exit");
        assert_eq!(mem.asked, 0, "{row}: check sent no request");
    }
    let unsettled = || super::ledger::FAULT.set(Some(super::ledger::Fault::Settle));
    let reached = || super::ledger::FAULT.take().is_none();
    let absent = |dir: &Path| {
        let entry = std::fs::symlink_metadata(dir.join(LEDGER)).map(drop);
        entry.map_err(|error| error.kind()) == Err(std::io::ErrorKind::NotFound)
    };
    let row = "ahead of the link";
    let cell = Cell::new(Opened::Warm);
    cell.pattern_published();
    let workload = cell.exercise.snapshot().unwrap();
    let (pattern, _) = cell.exercise.shaped(&workload, None).unwrap();
    let (_, opening) = last_open(&cell.exercise, &workload).unwrap();
    unsettled();
    let refused = ledgered(&cell.exercise, &pattern, &opening, (None, None)).map(drop);
    assert!(reached(), "{row}: the creation reached its header's sync");
    let unsynced = Err((2, "the ledger: InputOutputError".to_owned()));
    assert_eq!(refused, unsynced, "{row}");
    assert!(absent(cell.dir()), "{row}: the ledger's name");
    assert!(lifecycle(cell.dir()).is_ok(), "{row}: the lifecycle lock");
    drop(cell);
    let cell = Cell::new(Opened::Warm);
    cell.pattern_published();
    let mut mem = Mem::new();
    mem.pattern = cell.exercise.loaded().unwrap().0;
    unsettled();
    let (ended, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert!(
        reached(),
        "{row}: check's creation reached its header's sync"
    );
    assert_eq!((ended, out.as_str()), (2, ""), "{row}: check's exit");
    assert_eq!(mem.asked, 0, "{row}: check sent no request");
    assert!(absent(cell.dir()), "{row}: the ledger's name behind check");
    let usage = super::exercise::USAGE.split_whitespace();
    let usage = usage.collect::<Vec<_>>().join(" ");
    let ahead = "Where check's creation fails ahead of the link of the ledger's name, or at that link, check exits 2 and has added no ledger. Where it fails behind the link of the ledger's name, its outcome is unknown: check exits 1 and names the entry, which may stand.";
    assert_eq!(usage.matches(ahead).count(), 1, "{ahead}");
}

/// A stop of kind `ebs` exits 2 and stops no unit over a mappings file that reads whole and records a device of
/// another kind, whatever else the file records, or an `ebs` volume of another serial than the identity record's.
/// Over its own record, over a file that does not parse and over no record it ends the cycle's unit. The stop's
/// binder stands on a scratch host, so its release polls that host's block devices.
#[test]
fn an_ebs_stop_over_a_record_of_another_kind_or_volume_ends_no_unit() {
    use super::commands::{ebs_stop, stop_by};
    use super::inputs::Reader;
    use super::measure_steps_tests::made_host;
    let _quiet = super::binding::spawn_quiet();
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: stop's rows need the host's PID namespace");
        return;
    }
    let scratch = private_scratch();
    let state = scratch.path().join("state");
    super::owner_tests::private(&state);
    let pair = Record::sample();
    let (instance, boot) = pair.pair();
    let rooted = made_host(scratch.path(), instance, boot);
    let vars = vars(&state);
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let base = Reader(&var).base().unwrap();
    if let Err(why) = ruled(&base, euid(), (0, &host)) {
        eprintln!("skipped: stop's rows need a caller the guard admits: {why}");
        return;
    }
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    let other = Record::sample().of_another_kind();
    assert_eq!(other.is_some(), head, "the head form's record holds a kind");
    let identified = |serial: &'static str| identified_as(&base, serial);
    let formatted =
        |four: bool, record: Record, edit: Edit| formatted_as(&base, four, record, edit);
    let format_3 = |record: Record, edit: Edit| formatted(false, record, edit);
    let added = |line: &'static str| -> Edit { Box::new(move |text| format!("{text}{line}\n")) };
    let sample = Record::sample;
    let partial = [
        ("no boot line", set("boot=", None)),
        ("no instance line", set("instance=", None)),
        ("no line of the volume's address", set("nvme.bdf=", None)),
        ("an unknown key", added("other=1")),
        ("one line of an ENI", added("eni.id=eni-0123456789abcdef0")),
        ("a kind line", added("nvme.kind=ebs")),
    ];
    for (what, edit) in partial {
        for name in std::fs::read_dir(&state).unwrap() {
            std::fs::remove_file(name.unwrap().path()).unwrap();
        }
        format_3(sample(), edit)(&state);
        let read = super::binding::stop_serial(&state);
        assert_eq!(read, Ok(None), "a format 3 record with {what}");
        let binder = super::binding::Binder::new(rooted.clone(), state.clone());
        let admitted = ebs_stop(&var, binder).is_ok();
        assert!(admitted, "another volume's format 3 record with {what}");
    }
    let last = |key: &'static str, ending: &'static str| -> Edit {
        Box::new(move |text| {
            let (moved, kept): (Vec<&str>, Vec<&str>) =
                text.lines().partition(|line| line.starts_with(key));
            assert_eq!(moved.len(), 1, "{key}");
            format!("{}\n{}{ending}", kept.join("\n"), moved[0])
        })
    };
    let closed = |key: &'static str, ending: &'static str| -> Edit {
        Box::new(move |text| {
            let line = text.lines().find(|line| line.starts_with(key));
            let line = line.expect(key);
            let edited = text.replacen(&format!("{line}\n"), &format!("{line}{ending}"), 1);
            assert_ne!(edited, text, "{key}");
            edited
        })
    };
    let alone = || sample().without_volume().with_eni();
    let whole = || Ok(Some(sample_serial()));
    let refused = |why: &str| Err(why.to_owned());
    let same = || -> Edit { Box::new(str::to_owned) };
    type Read = Result<Option<String>, String>;
    let ended: Vec<(bool, &str, Record, Edit, Read)> = vec![
        (
            false,
            "a volume line at the file's end",
            sample(),
            last("nvme.capacity=", "\n"),
            whole(),
        ),
        (
            false,
            "a field that ends in a bare CR at the file's end",
            sample(),
            last("nvme.capacity=", "\r"),
            Ok(None),
        ),
        (
            false,
            "a field that ends in CR LF",
            sample(),
            closed("nvme.nsid=", "\r\n"),
            whole(),
        ),
        (
            false,
            "a field that ends in CR CR LF",
            sample(),
            closed("nvme.nsid=", "\r\r\n"),
            Ok(None),
        ),
        (false, "an ENI alone", alone(), same(), refused("an ENI")),
        (
            false,
            "an ENI alone with a blank last line",
            alone(),
            added(""),
            Ok(None),
        ),
        (true, "a volume alone", sample(), same(), whole()),
        (
            true,
            "a volume with an ENI",
            sample().with_eni(),
            same(),
            refused("an ENI"),
        ),
        (
            true,
            "another original driver",
            sample().restored_to("vfio-pci"),
            same(),
            refused("another driver"),
        ),
        (
            true,
            "a device of another kind",
            sample(),
            set("nvme.kind=", Some("nvme")),
            refused("another kind"),
        ),
        (
            true,
            "a serial of another volume ID",
            sample(),
            set("nvme.serial=", Some("vol0123456789abcdef7")),
            refused("another serial"),
        ),
        (true, "an ENI alone", alone(), same(), refused("an ENI")),
        (
            true,
            "no kind line",
            sample(),
            set("nvme.kind=", None),
            Ok(None),
        ),
        (
            true,
            "a kind that names no device",
            sample(),
            set("nvme.kind=", Some("disk")),
            Ok(None),
        ),
        (
            true,
            "a serial with a space",
            sample(),
            set("nvme.serial=", Some("vol 0")),
            Ok(None),
        ),
        (
            true,
            "a PCI pair in capitals",
            sample(),
            set("nvme.pci=", Some("1D0F:8061")),
            Ok(None),
        ),
        (
            true,
            "a second kind line",
            sample(),
            added("nvme.kind=ebs"),
            Ok(None),
        ),
        (
            true,
            "a kind line beside an ENI alone",
            alone(),
            added("nvme.kind=ebs"),
            Ok(None),
        ),
        (
            true,
            "a PCI pair that ends in a bare CR at the file's end",
            sample(),
            last("nvme.pci=", "\r"),
            Ok(None),
        ),
        (
            true,
            "a PCI pair at the file's end with no line feed",
            sample(),
            last("nvme.pci=", ""),
            whole(),
        ),
        (
            true,
            "a kind that ends in CR LF",
            sample(),
            closed("nvme.kind=", "\r\n"),
            whole(),
        ),
        (
            true,
            "a kind that ends in CR CR LF",
            sample(),
            closed("nvme.kind=", "\r\r\n"),
            Ok(None),
        ),
        (
            true,
            "an ENI alone with a blank last line",
            alone(),
            added(""),
            Ok(None),
        ),
    ];
    let mut differing = Vec::new();
    for (four, what, record, edit, expected) in ended {
        for name in std::fs::read_dir(&state).unwrap() {
            std::fs::remove_file(name.unwrap().path()).unwrap();
        }
        formatted(four, record, edit)(&state);
        let read = super::binding::stop_serial(&state);
        let binder = super::binding::Binder::new(rooted.clone(), state.clone());
        let admitted = ebs_stop(&var, binder).is_ok();
        let held = read == expected || (read.is_err() && expected.is_err());
        if !held || admitted != (expected == Ok(None)) {
            let format = if four { 4 } else { 3 };
            differing.push(format!(
                "format {format}, {what}: {read:?}, admitted {admitted}"
            ));
        }
    }
    assert!(differing.is_empty(), "{differing:#?}");
    for (what, plant, refused) in ebs_stop_rows(&base) {
        for name in std::fs::read_dir(&state).unwrap() {
            std::fs::remove_file(name.unwrap().path()).unwrap();
        }
        plant(&scratch.held_at(&state));
        let stood = held_tree(&state);
        let unit = super::units::unit_name(&base, 1);
        let mut units = Fake {
            live: vec![unit.clone()],
            stopped: Vec::new(),
            lingering: 0,
        };
        let caller = (euid(), (0, &host));
        let kind = |given: super::binding::Binder, word: Option<&str>| {
            assert_eq!(word, None, "stop is given no kind word");
            let own = super::measure::Reads::host(&given).sys() == host.sys();
            assert!(own, "{what}: stop hands its factory the host's binder");
            let binder = super::binding::Binder::new(rooted.clone(), state.clone());
            let owner = ebs_stop(&var, binder)?;
            let polled = owner.host().sys().starts_with(scratch.path());
            assert!(polled, "{what}: the stop polls the scratch host");
            Ok(owner)
        };
        let exit = stop_by(&base, caller, &kind, &mut units, &mut stepping(100_000));
        match refused {
            true => {
                assert_eq!((exit, units.stopped.len()), (2, 0), "{what}");
                assert_eq!(stood.after(), stood.before, "{what}");
            }
            false => assert_eq!((exit, &units.stopped), (1, &vec![unit]), "{what}"),
        }
    }
    let what = "another volume's record replaced behind the stop's read";
    for name in std::fs::read_dir(&state).unwrap() {
        std::fs::remove_file(name.unwrap().path()).unwrap();
    }
    identified("vol0123456789abcdef9")(&state);
    let replacement = Record::sample().with_eni();
    let asked = std::cell::Cell::new(0);
    let swapping = |name: &str| {
        if asked.replace(asked.get() + 1) == 0 {
            replacement.write(&state);
        }
        var(name)
    };
    let mut units = Fake {
        live: vec![super::units::unit_name(&base, 1)],
        stopped: Vec::new(),
        lingering: 0,
    };
    let kind = |_: super::binding::Binder, _: Option<&str>| {
        let binder = super::binding::Binder::new(rooted.clone(), state.clone());
        ebs_stop(&swapping, binder)
    };
    let caller = (euid(), (0, &host));
    let exit = stop_by(&base, caller, &kind, &mut units, &mut stepping(100_000));
    let standing = super::binding::stop_serial(&state);
    let eni = Err("the mappings file records an ENI".to_owned());
    assert_eq!(standing, eni, "{what}: the replacement stands");
    assert_eq!((exit, units.stopped.len()), (2, 0), "{what}");
    let own = Ok(Some(sample_serial()));
    let mut admitted = vec![("an unformed boot", "boot=", "", false)];
    admitted.push(("an unformed instance", "instance=", "i-0", false));
    admitted.push(("an unformed boot in the other format", "boot=", "", true));
    admitted.push((
        "an unformed instance in the other format",
        "instance=",
        "i-0",
        true,
    ));
    for (what, key, value, legacy) in admitted {
        for name in std::fs::read_dir(&state).unwrap() {
            std::fs::remove_file(name.unwrap().path()).unwrap();
        }
        identified("")(&state);
        if legacy {
            Record::sample().write_in_the_other_format(&state);
        }
        let path = super::binding::mappings_path(&state);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, lined(&text, key, Some(value))).unwrap();
        let refused = super::binding::recorded_serial(&state).unwrap_err();
        assert!(
            refused.starts_with("the mappings record"),
            "{what}: {refused}"
        );
        let exercised = super::binding::exercise_serial(&state);
        assert!(exercised.is_err(), "{what}: {exercised:?}");
        assert_eq!(super::binding::stop_serial(&state), own, "{what}");
        let binder = super::binding::Binder::new(rooted.clone(), state.clone());
        assert!(
            ebs_stop(&var, binder).is_ok(),
            "{what}: the identity's own record"
        );
    }
    for name in std::fs::read_dir(&state).unwrap() {
        std::fs::remove_file(name.unwrap().path()).unwrap();
    }
    identified("")(&state);
    Record::sample().write_in_the_other_format(&state);
    assert_eq!(super::binding::stop_serial(&state), own, "the other format");
    let binder = super::binding::Binder::new(rooted.clone(), state.clone());
    assert!(
        ebs_stop(&var, binder).is_ok(),
        "the identity's own record of the other format"
    );
}

#[test]
fn the_ebs_stop_takes_its_refusal_and_its_serial_from_one_call_of_the_reader() {
    let source = include_str!("commands.rs");
    let stop = &source[source.find("\npub(crate) fn stop_command(").unwrap()..];
    let stop = crate::oracle::guard_tests::tokens(&stop[..stop.find("\n}\n").unwrap()]).concat();
    assert!(
        stop.ends_with("{stop_of(var,&|binder,_|ebs_stop(var,binder))"),
        "{stop}"
    );
    let reread = &source[source.find("\npub(crate) fn ebs_stop(").unwrap()..];
    let reread =
        crate::oracle::guard_tests::tokens(&reread[..reread.find("\n}\n").unwrap()]).concat();
    assert!(
        reread.contains("letbase=Reader(var).stop_base()?;"),
        "the ebs stop reads its base as stop_as does, over an unread device directory: {reread}"
    );
    let once = "{letrecorded=super::binding::stop_serial(binder.state_dir())?;letbase=Reader(var)";
    assert_eq!(reread.matches(once).count(), 1, "{reread}");
    assert_eq!(reread.matches("super::binding::").count(), 1, "{reread}");
    let held = "letheld=identity_serial(binder.state_dir(),&base);";
    assert_eq!(reread.matches(held).count(), 1, "{reread}");
    assert_eq!(reread.matches("binder.").count(), 2, "{reread}");
    let stop = concat!(
        "(state: &Path) -> Result<Option<String>, String> {\n",
        "    let Some(mappings) = unlocked(state, read_whole)? else {\n",
        "        return Ok(None);\n",
        "    };\n",
        "    let (recorded, _) = standing(&mappings, Ok(()))?;\n",
        "    Ok(Some(recorded.serial().to_owned()))",
    );
    let whole = concat!(
        "(path: &Path) -> Result<Option<Mappings>, String> {\n",
        "    let Ok(bytes) = Mappings::read_bytes(path, FORMAT_3_BYTES, |_| true) else {\n",
        "        return Ok(None);\n",
        "    };\n",
        "    let Ok(text) = String::from_utf8(bytes) else {\n",
        "        return Ok(None);\n",
        "    };\n",
        "    match parsed(&text) {\n",
        "        Err(MappingsError::Version) => restated(&text),\n",
        "        read => Ok(read.ok()),\n",
        "    }",
    );
    let head = concat!(
        "(text: &str) -> Result<Mappings, MappingsError> {\n",
        "    Mappings::parsed(text)",
    );
    let start = concat!(
        "(text: &str) -> Result<Mappings, MappingsError> {\n",
        "    use std::io::Write;\n",
        "    let mut image = super::tools::anonymous(libc::MFD_CLOEXEC).map_err(MappingsError::Io)?;\n",
        "    (image.write_all(text.as_bytes())).map_err(MappingsError::Io)?;\n",
        "    Mappings::read(Path::new(&format!(\"/proc/self/fd/{}\", image.as_raw_fd())))",
    );
    let (active, kept) = (include_str!("binding.rs"), include_str!("binding_start.rs"));
    let head_form = active != kept;
    let forms = [
        (active, if head_form { head } else { start }),
        (kept, start),
    ];
    for (form, parsed) in forms {
        let body = |name: &str| {
            let body = &form[form.find(name).unwrap()..];
            body[..body.find("\n}\n").unwrap()].strip_prefix(name)
        };
        assert_eq!(body("\npub(crate) fn stop_serial"), Some(stop));
        assert_eq!(body("\nfn read_whole"), Some(whole));
        assert_eq!(body("\nfn parsed"), Some(parsed));
        assert_eq!(whole.matches("Mappings::read").count(), 1, "{whole}");
        assert_eq!(form.matches("read_whole").count(), 3, "two uses");
        let restated = body("\nfn restated").unwrap();
        assert_eq!(restated.matches("Mappings::").count(), 0, "{restated}");
        assert_eq!(restated.matches("path").count(), 0, "{restated}");
    }
    if head_form {
        let restated = &active[active.find("\nfn format_4_of(text: &str) -> ").unwrap()..];
        let restated = &restated[..restated.find("\n}\n").unwrap()];
        for opened in ["Mappings::", "fs::", "File", "path"] {
            assert_eq!(restated.matches(opened).count(), 0, "{opened}: {restated}");
        }
    }
}

type Plant = Box<dyn Fn(&Path)>;

type Edit = Box<dyn Fn(&str) -> String>;

/// The lines a plant replaces in a record's text, each a key with its `=` and the value it takes.
type Lines = &'static [(&'static str, &'static str)];

fn identified_as(base: &super::inputs::Base, serial: &'static str) -> Plant {
    let base = base.clone();
    Box::new(move |state| {
        Record::sample().write(state);
        let serial = match serial {
            "" => sample_serial(),
            other => other.to_owned(),
        };
        let identity = super::record::identity(&base, &serial, "nvme1n1");
        state::publish(state, super::record::IDENTITY, identity.as_bytes()).unwrap();
    })
}

fn lined(text: &str, key: &str, value: Option<&str>) -> String {
    let lines = (text.lines()).filter_map(|line| match (line.starts_with(key), value) {
        (true, Some(value)) => Some(format!("{key}{value}")),
        (true, None) => None,
        (false, _) => Some(line.to_owned()),
    });
    let lines: Vec<String> = lines.collect();
    assert_ne!(lines.join("\n"), text.trim_end(), "{key}");
    format!("{}\n", lines.join("\n"))
}

fn set(key: &'static str, value: Option<&'static str>) -> Edit {
    Box::new(move |text| lined(text, key, value))
}

/// The plant of `record`'s mappings alone, in format 4 where `four` holds and in format 3 else, with `edit`
/// applied to the text. It plants no identity record.
fn mapped_as(four: bool, record: Record, edit: Edit) -> Plant {
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    Box::new(move |state| {
        match four == head {
            true => record.write(state),
            false => record.write_in_the_other_format(state),
        }
        let path = super::binding::mappings_path(state);
        let text = std::fs::read_to_string(&path).unwrap();
        let version = if four { "format=4\n" } else { "format=3\n" };
        assert!(text.starts_with(version), "{text}");
        std::fs::write(&path, edit(&text)).unwrap();
    })
}

fn formatted_as(base: &super::inputs::Base, four: bool, record: Record, edit: Edit) -> Plant {
    let another = identified_as(base, "vol0123456789abcdef9");
    let mapped = mapped_as(four, record, edit);
    Box::new(move |state| {
        another(state);
        mapped(state);
    })
}

fn ebs_stop_rows(base: &super::inputs::Base) -> Vec<(&'static str, Plant, bool)> {
    let wrote = |record: Record| -> Plant { Box::new(move |state| record.write(state)) };
    let identified = |serial: &'static str| identified_as(base, serial);
    let torn: Plant = Box::new(|state| {
        std::fs::write(super::binding::mappings_path(state), b"{").unwrap();
    });
    let mut rows: Vec<(&str, Plant, bool)> = vec![
        ("a record of kind ebs", wrote(Record::sample()), false),
        (
            "an ebs record of another original driver",
            wrote(Record::sample().restored_to("vfio-pci")),
            true,
        ),
        (
            "an ebs record with an ENI",
            wrote(Record::sample().with_eni()),
            true,
        ),
        ("a file that does not parse", torn, false),
        ("no record", Box::new(|_| {}), false),
        ("an identity of the record's volume", identified(""), false),
        (
            "an identity of another volume",
            identified("vol0123456789abcdef9"),
            true,
        ),
    ];
    let relined = |key: &'static str, value: &'static str| -> Plant {
        let another = identified("vol0123456789abcdef9");
        Box::new(move |state| {
            another(state);
            let path = super::binding::mappings_path(state);
            let text = std::fs::read_to_string(&path).unwrap();
            std::fs::write(&path, lined(&text, key, Some(value))).unwrap();
        })
    };
    rows.push((
        "another volume's record with an unformed boot",
        relined("boot=", ""),
        true,
    ));
    rows.push((
        "another volume's record with an unformed instance",
        relined("instance=", "i-0"),
        true,
    ));
    {
        let another = identified("vol0123456789abcdef9");
        let legacy: Plant = Box::new(move |state| {
            another(state);
            Record::sample().write_in_the_other_format(state);
        });
        rows.push(("another volume's record of the other format", legacy, true));
    }
    let format_3 = |record: Record, edit: Edit| formatted_as(base, false, record, edit);
    let sample = Record::sample;
    rows.extend([
        (
            "another volume's format 3 record with an unformed boot",
            format_3(sample(), set("boot=", Some(""))),
            true,
        ),
        (
            "another volume's format 3 record with an unformed instance",
            format_3(sample(), set("instance=", Some("i-0"))),
            true,
        ),
        (
            "a format 3 record with an ENI",
            format_3(sample().with_eni(), Box::new(str::to_owned)),
            true,
        ),
        (
            "a format 3 record of another original driver",
            format_3(sample().restored_to("vfio-pci"), Box::new(str::to_owned)),
            true,
        ),
        (
            "a format 3 record of a volume with no volume ID",
            format_3(sample(), set("nvme.volume=", Some("disk0"))),
            true,
        ),
    ]);
    if let Some(other) = Record::sample().of_another_kind() {
        rows.push(("another kind with an ENI", wrote(other.with_eni()), true));
        let driven = other.restored_to("vfio-pci");
        rows.push(("another kind of another driver", wrote(driven), true));
        rows.push(("a record of another kind", wrote(other), true));
    }
    // An ENI record whose next hop names no single station reads whole in the stop's read, which takes a next
    // hop by its structure alone, so the stop refuses it for its ENI as the start form's reader does. Each
    // plant edits the text of a record the writer admits: the writer refuses such a next hop. Two plants hold
    // what still does not read whole: a next hop that is no address and MAC, and a record that lacks its MTU.
    // No plant writes an identity record, so the stop's one ground for a refusal is its read of the mappings
    // file, and each plant holds that read itself: the ENI's refusal, or no record.
    let hopped = |three: bool, hops: &'static str, whole: bool, refused: bool| -> Plant {
        Box::new(move |state| {
            let head = include_str!("binding.rs") != include_str!("binding_start.rs");
            let record = Record::sample().with_eni();
            match three && head {
                true => record.write_in_the_other_format(state),
                false => record.write(state),
            }
            let path = super::binding::mappings_path(state);
            let text = std::fs::read_to_string(&path).unwrap();
            let text = lined(&text, "eni.next_hops=", Some(hops));
            let text = match whole {
                true => text,
                false => lined(&text, "eni.mtu=", None),
            };
            std::fs::write(&path, text).unwrap();
            let read = super::binding::stop_serial(state);
            let expected = match refused {
                true => Err("the mappings file records an ENI".to_owned()),
                false => Ok(None),
            };
            assert_eq!(read, expected, "the stop's read with {hops}");
        })
    };
    let zero = "10.0.1.9@00:00:00:00:00:00";
    let group = "10.0.1.9@0b:00:00:00:01:00";
    let two = "10.0.1.9@0a:00:00:00:01:00;10.0.1.9@0a:00:00:00:01:02";
    let routed = "10.0.2.7@0a:00:00:00:01:00;10.0.3.8@0a:00:00:00:01:01";
    let row = |what: &'static str, three: bool, hops: &'static str, whole: bool, refused: bool| {
        (what, hopped(three, hops, whole, refused), refused)
    };
    rows.extend([
        row(
            "an ENI record with a next hop under the all-zero MAC",
            false,
            zero,
            true,
            true,
        ),
        row(
            "an ENI record with a next hop under a group MAC",
            false,
            group,
            true,
            true,
        ),
        row(
            "an ENI record with a peer address under two MACs",
            false,
            two,
            true,
            true,
        ),
        row(
            "an ENI record with two peers behind the router under two MACs",
            false,
            routed,
            true,
            true,
        ),
        row(
            "an ENI record with a next hop under a group MAC and no MTU",
            false,
            group,
            false,
            false,
        ),
        row(
            "an ENI record with a next hop that holds no MAC",
            false,
            "10.0.1.9@zz",
            true,
            false,
        ),
        row(
            "a format 3 record with an ENI and a next hop under the all-zero MAC",
            true,
            zero,
            true,
            true,
        ),
        row(
            "a format 3 record with an ENI and a next hop under a group MAC",
            true,
            group,
            true,
            true,
        ),
        row(
            "a format 3 record with an ENI and a peer address under two MACs",
            true,
            two,
            true,
            true,
        ),
    ]);
    // An ENI record whose own address is unspecified, multicast, a loopback address, the limited broadcast
    // address, outside its recorded subnet or none of the addresses it saves, or whose own
    // MAC names no single station, reads whole in the stop's read, which takes both fields by their structure
    // alone. So the stop refuses such a record for its ENI in either format, as it refuses the record of an
    // address inside its subnet and of a MAC that names one station beside them. Each plant replaces the lines
    // it names in a record the writer admits and holds the stop's own read to the ENI's refusal, which is
    // neither a refusal for the field nor the answer of a record that does not read. An address or a MAC that
    // does not parse leaves a record that does not read: the stop's read is no record, and the stop goes on.
    // No plant writes an identity record, so the stop's one ground for a refusal is its read of the mappings
    // file.
    let recorded = |four: bool, lines: Lines, refused: bool| -> Plant {
        let edit: Edit = Box::new(move |text| {
            let relined =
                |text: String, (key, value): &(&str, &str)| lined(&text, key, Some(value));
            lines.iter().fold(text.to_owned(), relined)
        });
        let plant = mapped_as(four, Record::sample().with_eni(), edit);
        Box::new(move |state| {
            plant(state);
            let read = super::binding::stop_serial(state);
            let expected = match refused {
                true => Err("the mappings file records an ENI".to_owned()),
                false => Ok(None),
            };
            let format = if four { 4 } else { 3 };
            assert_eq!(
                read, expected,
                "the stop's read of format {format} with {lines:?}"
            );
        })
    };
    let fields: [(&str, &str, Lines); 12] = [
        (
            "an ENI record at 0.0.0.0 in 0.0.0.0/24",
            "a format 3 record with an ENI at 0.0.0.0 in 0.0.0.0/24",
            &[("eni.ipv4=", "0.0.0.0"), ("eni.cidr=", "0.0.0.0/24")],
        ),
        (
            "an ENI record at 233.252.0.1 in 233.252.0.0/24",
            "a format 3 record with an ENI at 233.252.0.1 in 233.252.0.0/24",
            &[
                ("eni.ipv4=", "233.252.0.1"),
                ("eni.cidr=", "233.252.0.0/24"),
            ],
        ),
        (
            "an ENI record at 198.51.100.5 beside 192.0.2.0/24",
            "a format 3 record with an ENI at 198.51.100.5 beside 192.0.2.0/24",
            &[("eni.ipv4=", "198.51.100.5"), ("eni.cidr=", "192.0.2.0/24")],
        ),
        (
            "an ENI record at 192.0.2.5 in 192.0.2.0/24",
            "a format 3 record with an ENI at 192.0.2.5 in 192.0.2.0/24",
            &[("eni.ipv4=", "192.0.2.5"), ("eni.cidr=", "192.0.2.0/24")],
        ),
        (
            "an ENI record under the all-zero MAC",
            "a format 3 record with an ENI under the all-zero MAC",
            &[("eni.mac=", "00:00:00:00:00:00")],
        ),
        (
            "an ENI record under the group MAC 01:00:5e:90:10:01",
            "a format 3 record with an ENI under the group MAC 01:00:5e:90:10:01",
            &[("eni.mac=", "01:00:5e:90:10:01")],
        ),
        (
            "an ENI record under the broadcast MAC",
            "a format 3 record with an ENI under the broadcast MAC",
            &[("eni.mac=", "ff:ff:ff:ff:ff:ff")],
        ),
        (
            "an ENI record under the MAC 00:00:5e:00:53:01",
            "a format 3 record with an ENI under the MAC 00:00:5e:00:53:01",
            &[("eni.mac=", "00:00:5e:00:53:01")],
        ),
        (
            "an ENI record at 127.0.0.1 in 127.0.0.0/8",
            "a format 3 record with an ENI at 127.0.0.1 in 127.0.0.0/8",
            &[("eni.ipv4=", "127.0.0.1"), ("eni.cidr=", "127.0.0.0/8")],
        ),
        (
            "an ENI record at 255.255.255.255 in 255.255.255.0/24",
            "a format 3 record with an ENI at 255.255.255.255 in 255.255.255.0/24",
            &[
                ("eni.ipv4=", "255.255.255.255"),
                ("eni.cidr=", "255.255.255.0/24"),
            ],
        ),
        (
            "an ENI record at 10.0.1.6 beside its one saved address",
            "a format 3 record with an ENI at 10.0.1.6 beside its one saved address",
            &[("eni.ipv4=", "10.0.1.6")],
        ),
        (
            "an ENI record that saves no address",
            "a format 3 record with an ENI that saves no address",
            &[("eni.addresses=", "")],
        ),
    ];
    for (four, three, lines) in fields {
        rows.push((four, recorded(true, lines, true), true));
        rows.push((three, recorded(false, lines, true), true));
    }
    let unread: [(&str, &str, Lines); 2] = [
        (
            "an ENI record with an address of three octets",
            "a format 3 record with an ENI and an address of three octets",
            &[("eni.ipv4=", "10.0.1")],
        ),
        (
            "an ENI record with a MAC of two octets",
            "a format 3 record with an ENI and a MAC of two octets",
            &[("eni.mac=", "0a:11")],
        ),
    ];
    for (four, three, lines) in unread {
        rows.push((four, recorded(true, lines, false), false));
        rows.push((three, recorded(false, lines, false), false));
    }
    rows
}

struct Beside {
    state: std::path::PathBuf,
    record: Record,
    unit: String,
    frees: u64,
    leaves: bool,
    readings: u64,
    cycle: Option<std::fs::File>,
    bound: Option<Vec<u8>>,
    read: bool,
    stopped: Vec<String>,
}

impl Beside {
    const STEP_US: u64 = 20_000_000;

    fn begin(&mut self) {
        if let Ok(cycle) = lifecycle(&self.state) {
            self.record.write(&self.state);
            self.bound = std::fs::read(super::binding::mappings_path(&self.state)).ok();
            self.cycle = Some(cycle);
        }
    }

    fn read(&mut self) -> Option<u64> {
        self.readings += 1;
        if self.readings == 1 && self.bound.is_none() {
            self.begin();
        }
        if self.readings >= self.frees && self.cycle.take().is_some() && self.leaves {
            std::fs::remove_file(super::binding::mappings_path(&self.state)).unwrap();
        }
        Some(self.readings * Self::STEP_US)
    }

    fn locked_by_stop(&self) -> bool {
        let second = lifecycle(&self.state)
            .map(drop)
            .map_err(|error| error.kind());
        self.cycle.is_none() && second == Err(std::io::ErrorKind::WouldBlock)
    }

    fn admit(&mut self) {
        self.read |= self.locked_by_stop();
    }
}

struct Shown<'b>(&'b std::cell::RefCell<Beside>);

impl Units for Shown<'_> {
    fn active(&mut self, prefix: &str, _: u64) -> Result<Vec<Live>, String> {
        let start = self.0.borrow();
        assert!(
            start.read,
            "the kind's read under the lock precedes a listing"
        );
        assert!(
            start.locked_by_stop(),
            "stop lists the units under its lock"
        );
        let live = start.bound.is_some() && start.stopped.is_empty();
        assert!(start.unit.starts_with(prefix), "{prefix}");
        Ok(Vec::from_iter(live.then(|| Live {
            unit: start.unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        })))
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        let mut start = self.0.borrow_mut();
        assert!(start.read, "the kind's read under the lock precedes a stop");
        assert!(start.locked_by_stop(), "stop ends a unit under its lock");
        start.stopped.push(unit.to_owned());
        if !start.leaves {
            std::fs::remove_file(super::binding::mappings_path(&start.state)).unwrap();
        }
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        Ok(())
    }
}

struct BesideRow {
    kind: &'static str,
    record: Record,
    timing: &'static str,
    frees: u64,
    ahead: bool,
    exit: i32,
    ended: bool,
}

fn beside_rows(first_read: bool) -> Vec<BesideRow> {
    let other = Record::sample().of_another_kind();
    let kept = u64::MAX;
    let timings = [
        ("returned", 1),
        ("waits and returns", 6),
        ("keeps its lock", kept),
    ];
    let row = |kind, record: &Record, (timing, frees, ahead), (exit, ended)| BesideRow {
        kind,
        record: record.clone(),
        timing,
        frees,
        ahead,
        exit,
        ended,
    };
    let mut rows = Vec::new();
    for (timing, frees) in timings {
        let script = (timing, frees, false);
        if let Some(other) = &other {
            let exit = if frees == kept { 1 } else { 2 };
            rows.push(row("another kind", other, script, (exit, false)));
        }
        let own = Record::sample();
        rows.push(row("its own kind", &own, script, (1, frees != kept)));
    }
    if first_read {
        let script = ("stands ahead, and whose owner hands back", 6, true);
        if let Some(other) = &other {
            rows.push(row("another kind", other, script, (2, false)));
        }
        rows.push(row("its own kind", &Record::sample(), script, (1, true)));
    }
    rows
}

fn stopped_beside(
    state: &Path,
    unit: &str,
    rows: Vec<BesideRow>,
    stop: &dyn Fn(&std::cell::RefCell<Beside>) -> i32,
) {
    for scripted in rows {
        let (ahead, exit, ended) = (scripted.ahead, scripted.exit, scripted.ended);
        let row = format!("a start of {} that {}", scripted.kind, scripted.timing);
        for name in std::fs::read_dir(state).unwrap() {
            std::fs::remove_file(name.unwrap().path()).unwrap();
        }
        let start = std::cell::RefCell::new(Beside {
            state: state.to_owned(),
            record: scripted.record,
            unit: unit.to_owned(),
            frees: scripted.frees,
            leaves: ahead,
            readings: 0,
            cycle: None,
            bound: None,
            read: false,
            stopped: Vec::new(),
        });
        if ahead {
            start.borrow_mut().begin();
        }
        let got = stop(&start);
        let start = start.into_inner();
        let bound = start.bound.expect("the scripted start took the lock");
        let standing = std::fs::read(super::binding::mappings_path(state)).ok();
        match ended {
            true => {
                let one = vec![unit.to_owned()];
                assert_eq!((got, &start.stopped), (exit, &one), "{row}");
                assert_eq!(standing, None, "{row}: the ended owner handed back");
            }
            false => {
                assert_eq!((got, start.stopped.len()), (exit, 0), "{row}");
                assert_eq!(standing, Some(bound), "{row}: the start's record");
                let waited = start.readings > 0;
                assert_eq!(waited, !ahead, "{row}: the stop's wait");
            }
        }
    }
}

#[test]
fn a_stop_beside_a_start_of_another_kind_of_its_cycle_ends_no_unit_and_leaves_that_start_s_record()
{
    use super::commands::{ebs_stop, stop_by};
    use super::inputs::Reader;
    use super::measure_steps_tests::made_host;
    let _quiet = super::binding::spawn_quiet();
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: stop's rows need the host's PID namespace");
        return;
    }
    let scratch = private_scratch();
    let state = scratch.path().join("state");
    super::owner_tests::private(&state);
    let pair = Record::sample();
    let (instance, boot) = pair.pair();
    let rooted = made_host(scratch.path(), instance, boot);
    let vars = vars(&state);
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let base = Reader(&var).base().unwrap();
    if let Err(why) = ruled(&base, euid(), (0, &host)) {
        eprintln!("skipped: stop's rows need a caller the guard admits: {why}");
        return;
    }
    let head = include_str!("binding.rs") != include_str!("binding_start.rs");
    let other = Record::sample().of_another_kind();
    assert_eq!(other.is_some(), head, "the head form's record holds a kind");
    let unit = super::units::unit_name(&base, 1);
    let stop = |start: &std::cell::RefCell<Beside>| {
        let factory = |_: super::binding::Binder, word: Option<&str>| {
            assert_eq!(word, None, "stop is given no kind word");
            let binder = super::binding::Binder::new(rooted.clone(), state.clone());
            let owner = ebs_stop(&var, binder)?;
            start.borrow_mut().admit();
            Ok(owner)
        };
        let caller = (euid(), (0, &host));
        let mut units = Shown(start);
        let mut clock = || start.borrow_mut().read();
        stop_by(&base, caller, &factory, &mut units, &mut clock)
    };
    stopped_beside(&state, &unit, beside_rows(true), &stop);
}

#[test]
fn a_stop_s_read_under_the_lifecycle_lock_refuses_a_start_of_another_kind_on_every_host() {
    use super::commands::ebs_stop;
    use super::inputs::Reader;
    use super::measure_steps_tests::made_host;
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    super::owner_tests::private(&state);
    let pair = Record::sample();
    let (instance, boot) = pair.pair();
    let rooted = made_host(scratch.path(), instance, boot);
    let vars = vars(&state);
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let base = Reader(&var).base().unwrap();
    let unit = super::units::unit_name(&base, 1);
    let read = |start: Option<&std::cell::RefCell<Beside>>| {
        let binder = super::binding::Binder::new(rooted.clone(), state.clone());
        ebs_stop(&var, binder)?;
        if let Some(start) = start {
            start.borrow_mut().admit();
        }
        Ok(|_: &str, _: u64| (false, None))
    };
    let stop = |start: &std::cell::RefCell<Beside>| {
        let mut units = Shown(start);
        let mut clock = || start.borrow_mut().read();
        let own = || read(Some(start));
        stop_run(
            &base,
            &directory_held(&base.state),
            &mut units,
            &mut clock,
            own,
            (Some(BOOT), false),
        )
    };
    stopped_beside(&state, &unit, beside_rows(false), &stop);
    for (what, plant, refused) in ebs_stop_rows(&base) {
        for name in std::fs::read_dir(&state).unwrap() {
            std::fs::remove_file(name.unwrap().path()).unwrap();
        }
        plant(&scratch.held_at(&state));
        let record = || std::fs::read(super::binding::mappings_path(&state)).ok();
        let before = record();
        let mut units = Fake {
            live: vec![unit.clone()],
            stopped: Vec::new(),
            lingering: 0,
        };
        let exit = stop_run(
            &base,
            &directory_held(&base.state),
            &mut units,
            &mut stepping(100_000),
            || read(None),
            (Some(BOOT), false),
        );
        let stopped = usize::from(!refused);
        let exit_of = if refused { 2 } else { 1 };
        assert_eq!((exit, units.stopped.len()), (exit_of, stopped), "{what}");
        assert_eq!(record(), before, "{what}: the record's bytes");
    }
}

/// `start` reads its kind word through the workload file that `admitted_workload` opened. A parent that changes
/// between that open and the check of the standing entry ends start with exit 2 ahead of its binder and its units.
#[test]
fn start_refuses_a_workload_whose_parent_changes_between_its_check_and_its_read() {
    use super::binding::Binder;
    use super::commands::{Owner, start_by};
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: start's rows need the host's PID namespace");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let (scratch, vars) = launchable_in(private_scratch());
    let at = |name: &str| scratch.path().join(name);
    let first = include_str!("fixtures/workload.json");
    let second = first.replace("[1, 3]", "[3, 1]");
    std::fs::create_dir(at("other")).unwrap();
    std::fs::write(at("other").join("workload.json"), &second).unwrap();
    std::fs::copy(at("inputs").join("wc"), at("other").join("wc")).unwrap();
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let (made, listed, launched) = (
        std::cell::Cell::new(0),
        std::cell::Cell::new(0),
        std::cell::Cell::new(0),
    );
    let kind = |binder: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        made.set(made.get() + 1);
        Ok(Box::new(binder))
    };
    let start = || {
        start_by(
            &var,
            (euid(), (0, &host)),
            &kind,
            |_| {
                listed.set(listed.get() + 1);
                Counted(0)
            },
            |_, _, _, _, _, _| {
                launched.set(launched.get() + 1);
                7
            },
        )
    };
    let acts = || (made.get(), listed.get(), launched.get());
    let (inputs, other, aside) = (at("inputs"), at("other"), at("aside"));
    CHECKED.set(Some(Box::new(move || {
        std::fs::rename(&inputs, aside).unwrap();
        std::fs::rename(other, &inputs).unwrap();
    })));
    let stood = held_tree(&at("state"));
    let exit = start();
    let ran = CHECKED.take().is_none();
    assert!(ran, "the parent changed between start's check and its read");
    assert_eq!((exit, acts()), (2, (0, 0, 0)), "a parent that changed");
    assert_eq!(stood.after(), stood.before, "start wrote nothing");
    std::fs::rename(at("inputs"), at("other")).unwrap();
    std::fs::rename(at("aside"), at("inputs")).unwrap();
    assert_eq!((start(), acts()), (7, (1, 1, 1)), "a path that stays");
}

/// `start` reads the write-combining manifest through the directory its walk of the manifest's path reached. A link
/// on the path that is retargeted into the state directory behind that walk changes nothing of the read, and one
/// retargeted ahead of the walk is refused with exit 2.
#[test]
fn start_reads_its_manifest_through_the_directory_its_placement_walk_reached() {
    use super::binding::Binder;
    use super::commands::{Owner, start_by};
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: start's rows need the host's PID namespace");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let (scratch, mut vars) = launchable_in(private_scratch());
    let root = scratch.path().to_owned();
    let (state, inputs, linked) = (root.join("state"), root.join("inputs"), root.join("linked"));
    std::os::unix::fs::symlink(&inputs, &linked).unwrap();
    let named = linked.join("wc").to_str().unwrap().to_owned();
    vars.insert("KESTRIKE_CELL_WC_MANIFEST".to_owned(), named);
    let inside = state.join("kept");
    super::owner_tests::private(&inside);
    let outside = std::fs::read_to_string(inputs.join("wc")).unwrap();
    let swapped = outside.replace("6.1.0-wc", "6.1.1-wc");
    std::fs::write(inside.join("wc"), &swapped).unwrap();
    std::fs::set_permissions(inside.join("wc"), Permissions::from_mode(0o600)).unwrap();
    let digest = |text: &str| super::tools::sha256_of(text.as_bytes());
    let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
    let kind = |binder: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
        Ok(Box::new(binder))
    };
    let read = std::cell::RefCell::new(Vec::new());
    let start = || {
        start_by(
            &var,
            (euid(), (0, &host)),
            &kind,
            |_| Counted(0),
            |_, _, manifest, _, _, _| {
                read.borrow_mut().push(manifest.sha256().to_owned());
                7
            },
        )
    };
    for (step, what, exit, launched) in [
        (1, "behind the walk", 7, vec![digest(&outside)]),
        (0, "ahead of the walk", 2, Vec::new()),
    ] {
        let (link, target) = (linked.clone(), inside.clone());
        let retarget = move || {
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(&target, &link).unwrap();
        };
        CHECKED.set(Some(Box::new(move || {
            let mut steps: [Step; 2] = [None, None];
            steps[step] = Some(Box::new(retarget));
            STEPS.set(steps);
        })));
        let ended = start();
        let left = STEPS.take();
        assert!(
            CHECKED.take().is_none() && left.iter().all(Option::is_none),
            "{what}: the link was retargeted inside the manifest's walk"
        );
        let through = std::fs::read_to_string(linked.join("wc")).unwrap();
        assert_eq!(through, swapped, "{what}: the path names the state's copy");
        assert_eq!((ended, read.take()), (exit, launched), "{what}");
        std::fs::remove_file(&linked).unwrap();
        std::os::unix::fs::symlink(&inputs, &linked).unwrap();
    }
}

/// `start` exits 2 where the workload's path, the manifest's path or a variable of its binder holds a Unicode
/// noncharacter or a control character. It makes no unit and writes nothing.
#[test]
fn start_refuses_a_noncharacter_in_each_value_it_passes_to_its_unit() {
    use super::binding::Binder;
    use super::commands::{Owner, start_by};
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: start's rows need the host's PID namespace");
        return;
    }
    let _quiet = super::binding::spawn_quiet();
    let (scratch, admitted) = launchable_in(private_scratch());
    let root = scratch.path();
    let (odd, returned) = (root.join("in\u{fdd0}puts"), root.join("in\rputs"));
    for dir in [&odd, &returned] {
        std::fs::create_dir(dir).unwrap();
        for name in ["workload.json", "wc"] {
            std::fs::copy(root.join("inputs").join(name), dir.join(name)).unwrap();
        }
    }
    let path = |dir: &Path, name: &str| dir.join(name).to_str().unwrap().to_owned();
    const PASSED: &[(&str, &str)] = &[("KESTRIKE_CELL_VOLUME", "vol-\u{ffff}")];
    const DELETE: &[(&str, &str)] = &[("KESTRIKE_CELL_VOLUME", "vol-\u{7f}")];
    let rows = [
        ("WORKLOAD", Some(path(&odd, "workload.json")), &[][..], 0),
        ("WC_MANIFEST", Some(path(&odd, "wc")), &[][..], 0),
        ("VOLUME", None, PASSED, 1),
        (
            "WORKLOAD",
            Some(path(&returned, "workload.json")),
            &[][..],
            0,
        ),
        ("WC_MANIFEST", Some(path(&returned, "wc")), &[][..], 0),
        ("VOLUME", None, DELETE, 1),
    ];
    let stood = held_tree(root);
    for (short, value, passed, made) in rows {
        let mut vars = admitted.clone();
        if let Some(value) = value {
            vars.insert(format!("KESTRIKE_CELL_{short}"), value);
        }
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let (factories, acts) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
        let kind = |binder: Binder, _: Option<&str>| -> Result<Box<dyn Owner>, String> {
            factories.set(factories.get() + 1);
            let seams = Seams {
                passed,
                ..Seams::default()
            };
            Ok(Box::new(Told(binder, Ok(None), Steps::default(), seams)))
        };
        let exit = start_by(
            &var,
            (euid(), (0, &host)),
            &kind,
            |_| {
                acts.set(acts.get() + 1);
                Counted(0)
            },
            |_, _, _, _, _, _| {
                acts.set(acts.get() + 1);
                7
            },
        );
        assert_eq!((exit, factories.get(), acts.get()), (2, made, 0), "{short}");
    }
    assert_eq!(stood.after(), stood.before, "start wrote nothing");
    assert_eq!(started_as(&admitted, &host, Counted(0)), (7, 1, 1));
}

#[test]
fn a_passed_value_with_a_control_character_or_a_noncharacter_is_refused_by_its_name() {
    use super::commands::passable;
    let named = |value: &str| passable(&[("NAME".to_owned(), value.to_owned())]);
    for control in ["\r", "\u{1}", "\t", "\n", "\u{7f}", "\u{85}"] {
        let refused = Err("NAME: a value with no control character".to_owned());
        assert_eq!(named(&format!("a{control}b")), refused, "{control:?}");
    }
    for odd in ["\u{fdd0}", "\u{fdef}", "\u{fffe}", "\u{10ffff}"] {
        let refused = Err("NAME: a value with no Unicode noncharacter".to_owned());
        assert_eq!(named(&format!("a{odd}b")), refused, "{odd:?}");
    }
    assert_eq!(named("/a path/of-text.\u{e9}\u{fffd}"), Ok(()));
    let pair = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    let first = passable(&[pair("A", "plain"), pair("B", "b\u{fffe}"), pair("C", "c\r")]);
    assert_eq!(
        first,
        Err("B: a value with no Unicode noncharacter".to_owned())
    );
    let both = passable(&[pair("A", "a\u{fffe}\r")]);
    assert_eq!(both, Err("A: a value with no control character".to_owned()));
}

/// The owner thread queues diagnostics from lock acquisition through end-record publication.
/// The parent reads the stop and hand-back marks and the end record while the diagnostic pipe is full.
#[test]
fn an_owner_reaches_its_hand_back_and_its_end_record_ahead_of_a_stalled_diagnostic() {
    use super::binding::{RecordStep, Scripted};
    use super::commands::{Deferred, refusal, tended, told};
    use super::measure::Stopped::{Clean, Unproven};
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_OWNER";
    const UNREADIED: &str = "the ready record: InputOutputError";
    const UNPROVEN: &str = "a driver's stop is unproven";
    const UNASKED: &str = "the asks to extend the unit's stop timeout did not start: NotFound";
    const UNBOUND: &str = "the environment stayed up";
    const UNREAD_NODE: &str =
        "the volume's block node did not return by the end of the hand-back's limit";
    const HELD: &str =
        "the process keeps the owner lock and writes the mark again; ending it is a killed owner";
    if let Some(root) = stalled_child_root(ROOT) {
        let (root, owner) = (root.as_path(), root.join("owner"));
        let row = std::fs::read_to_string(root.join("row")).unwrap();
        super::owner_tests::private(&owner);
        let _quiet = super::binding::spawn_quiet();
        let bound = Bound::on("nvme");
        let (base, binding) = parting_on(&bound);
        let (binder, state) = (bound.binder(), bound.state.as_path());
        let (_, boot) = bound.mappings.pair();
        let now = std::cell::Cell::new(0);
        let hand = Hand {
            base: &base,
            ordinal: 1,
            serial: SERIAL,
            binder: &binder,
            early: false,
            clock: &|| stepped(&now),
            read: match row.as_str() {
                "untaken" => &super::measure::kernel_node,
                _ => &whole_node,
            },
            wait: &super::measure::read_inline,
            stop_asked: &|| false,
            pause: &|delay, _| std::thread::sleep(delay),
        };
        let shape = super::owner_tests::shape();
        let arena = shape.arena(crate::storage::test_platform::TestPlatform::heap(4096));
        let mut rig = super::sim::Sim::new(&arena, shape.bytes);
        super::owner::zero(&mut rig, &owner, &shape, &mut || Ok(())).unwrap();
        let storages = super::owner::Storages::default();
        if row == "unopened" {
            rig.grant = Some(4);
            rig.stop_refuses = true;
            rig.watch = Some(Box::new(|control| {
                if control.is_none() {
                    super::device::noted("unregister", &"retained");
                }
            }));
        }
        let put = |name: &str, text: &str| {
            super::owner_tests::put(&root.join(name), text.as_bytes()).unwrap();
        };
        put("state", state.to_str().unwrap());
        put("held", "");
        let untaken = |lock: OwnerLock| {
            std::fs::create_dir(state.join(record_name("took", 1))).unwrap();
            let refused = taken(state, 1, boot, false).unwrap_err();
            told(format_args!("{}", refused.why()));
            let noted = open_published(&base, 1, &refusal("custody"), &mut super::commands::put);
            assert!(noted, "the open record's refusal");
            let unbound = Err(UNBOUND.to_owned());
            assert!(relinquished(state, (1, boot, false), &refused, unbound));
            hand.back(lock, Some(&binding), false);
            put("stopped", "false false false");
            let (released, marked) = (bound.record().is_none(), custody_held(state, boot));
            put("parted", &format!("false {released} {marked}"));
            false
        };
        let exit = owned(&base, 1, |lock| {
            if row == "untaken" {
                return untaken(lock);
            }
            taken(state, 1, boot, false).unwrap();
            let attach = &mut || Ok(());
            let (record, tenure) = super::owner::open(&mut rig, &owner, &shape, &storages, attach);
            let unstopped = record.stop.as_deref() == Some("stop-driver");
            assert_eq!(
                (tenure.is_none(), unstopped, rig.stops),
                (
                    row == "unopened",
                    row == "unopened",
                    1 + u32::from(unstopped)
                ),
                "{row}: {record:?}"
            );
            let sync = RecordStep::DirectorySync;
            let outcomes = match row.as_str() {
                "clean" | "announced" | "unopened" => Vec::new(),
                _ => vec![(sync, Scripted::Pass), (sync, Scripted::Errno(libc::EIO))],
            };
            let announce = || announced(&base, 1, &record, &loaded_digest());
            let (noted, _) = super::owner_tests::scripted(outcomes, Box::new(|_| ()), announce);
            match row.as_str() {
                "clean" | "announced" | "unopened" => {
                    assert_eq!(
                        noted,
                        Ok(Deferred::default()),
                        "the ready record is confirmed"
                    );
                }
                _ => assert_eq!(
                    noted,
                    Err(Deferred(vec![UNREADIED.to_owned()])),
                    "the pending ready record is refused"
                ),
            }
            let attached = rig.attached();
            let served = tended(&mut rig, tenure, noted.is_ok(), |rig, tenure| {
                let clean = row == "clean";
                let read = if clean { "slow" } else { "failed" };
                super::device::noted("read-step", &read);
                let _ = super::owner::stop(rig, tenure);
                clean
            });
            put(
                "stopped",
                &format!("{attached} {served} {}", rig.attached()),
            );
            if row == "teardown" {
                super::device::noted("arena", &"stayed held");
            }
            let stop = match row.as_str() {
                "unproven" | "unmarked" | "unopened" => Unproven(UNPROVEN.to_owned()),
                _ => Clean,
            };
            let unwritten = match row.as_str() {
                "unmarked" => vec![(sync, Scripted::Errno(libc::EIO)); 2],
                _ => Vec::new(),
            };
            let part = || hand.parted(boot.to_owned(), &binding, stop, (lock, PARTING_END));
            let (parted, left) = super::owner_tests::scripted(unwritten, Box::new(|_| ()), part);
            let syncs = left.iter().filter(|(step, outcome)| {
                (*step, *outcome) == (sync, Some(Scripted::Errno(libc::EIO)))
            });
            let failed = match row.as_str() {
                "unmarked" => 2,
                _ => 0,
            };
            assert_eq!(syncs.count(), failed, "{row}: the mark's failed writes");
            let (released, marked) = (bound.record().is_none(), custody_held(state, boot));
            put("parted", &format!("{parted} {released} {marked}"));
            let (Ok(deferred) | Err(deferred)) = noted;
            deferred.tell();
            parted && served
        });
        put("ended", &exit.to_string());
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "an_owner_reaches_its_hand_back_and_its_end_record_ahead_of_a_stalled_diagnostic",
    );
    let refused = format!("cell: {UNREADIED}\n");
    let unwritten = "cell-unstopped: InputOutputError";
    let (stopped, unopened) = ("true false false", "false false false");
    let rows = [
        (
            "clean",
            ("true true false", "true true false", Ended::Clean),
            "measure: read-step: \"slow\"\n".to_owned(),
        ),
        (
            "refused",
            (stopped, "true true false", Ended::Failed),
            refused.to_owned(),
        ),
        (
            "teardown",
            (stopped, "true true false", Ended::Failed),
            format!("measure: arena: \"stayed held\"\n{refused}"),
        ),
        (
            "unproven",
            (stopped, "false false true", Ended::Failed),
            format!("cell: {UNPROVEN}\ncell: {UNASKED}\n{refused}"),
        ),
        (
            "unmarked",
            (stopped, "false false true", Ended::Failed),
            format!(
                "cell: {UNPROVEN}; {unwritten}\ncell: {UNASKED}\n{unwritten}: {HELD}\n{refused}"
            ),
        ),
        (
            "announced",
            (stopped, "true true false", Ended::Failed),
            "measure: read-step: \"failed\"\n".to_owned(),
        ),
        (
            "unopened",
            (unopened, "false false true", Ended::Failed),
            format!("measure: unregister: \"retained\"\ncell: {UNPROVEN}\ncell: {UNASKED}\n"),
        ),
        (
            "untaken",
            (unopened, "false true false", Ended::Failed),
            format!("cell: the took record: AlreadyExists\ncell: {UNBOUND}\ncell: {UNREAD_NODE}\n"),
        ),
    ];
    for (row, (stops, marks, end), said) in rows {
        let scratch = Scratch::new();
        let root = scratch.path();
        super::owner_tests::put(&root.join("row"), row.as_bytes()).unwrap();
        let (text, ended) = stalled(case, (ROOT, root), || {
            let read = |name: &str| state::read(root, name).map(Option::unwrap_or_default);
            let state = std::path::PathBuf::from(read("state")?);
            let published = end_record(&base(&state), 1, end);
            let record = state::read(&state, &record_name("end", 1))?;
            match (read("stopped")?, read("parted")?, record) {
                (stopped, parted, Some(record))
                    if stopped == stops && parted == marks && record == published =>
                {
                    Ok(())
                }
                read => Err(std::io::Error::other(format!(
                    "{row}: the stop's mark, the hand-back's mark and the end record read {read:?}"
                ))),
            }
        });
        assert_eq!(text, said, "{row}");
        assert!(ended.success(), "{row}: {ended}");
        let exit = std::fs::read_to_string(root.join("ended")).ok();
        let status = match end {
            Ended::Clean => "0",
            Ended::Failed => "1",
        };
        assert_eq!(exit.as_deref(), Some(status), "{row}: the owner's exit");
    }
    let source = include_str!("commands.rs");
    let body = |from: &str| {
        let text = &source[source.find(from).unwrap()..];
        &text[..text.find("\n}\n").unwrap()]
    };
    let owned = body("\npub(crate) fn owned<");
    let scope = [
        ") -> i32 {\n    let _said = super::said::Deferred::begin();\n",
        "OwnerLock::acquire(&base.state)",
        "entered(base, ordinal, lock)",
        "tenure(lock)",
        "end_published(base, ordinal, ended)",
        "Err(why) => failed(",
    ];
    for step in scope {
        assert_eq!(owned.matches(step).count(), 1, "{step}");
    }
    let places = scope.map(|step| owned.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
    assert_eq!(owned.matches("_said").count(), 1, "{owned}");
    let held = body("\npub(crate) fn owner_held<");
    assert_eq!(held.matches(" owned(base, ordinal, tenure)").count(), 1);
    assert_eq!(source.matches(" fn owned<").count(), 1, "commands.rs");
    assert_eq!(source.matches(" owned(").count(), 1, "commands.rs");
    let served = body("\nfn served(");
    assert_eq!(served.matches(" owner_held(&exercise.base, ").count(), 1);
    assert_eq!(source.matches(" fn owner_held<").count(), 1, "commands.rs");
    assert_eq!(source.matches(" owner_held(").count(), 1, "commands.rs");
    let tenure = body("\nfn tenure(");
    let order = [
        "open(&mut rig, dir, shape, &storages",
        "reported(&mut rig.started);",
        "announced_row(base, ordinal, row, workload_sha256)",
        "tended(&mut rig, tenure, noted.is_ok(), ",
        "hand.parted(boot, &binding, stopped, (lock, until))",
        "deferred.tell()",
    ];
    for step in order {
        assert_eq!(tenure.matches(step).count(), 1, "{step}");
    }
    let places = order.map(|step| tenure.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
    assert_eq!(tenure.matches("Deferred::begin").count(), 1, "{tenure}");
    let scopes = source.matches("let _said = super::said::Deferred::begin();");
    assert_eq!(scopes.count(), 3, "commands.rs");
    let outer = "    let said = super::said::Deferred::begin();\n";
    assert_eq!(held.matches(outer).count(), 1, "{held}");
    assert_eq!(source.matches("Deferred::begin").count(), 5, "commands.rs");
    assert_eq!(source.matches("flushed(").count(), 0, "commands.rs");
    let said = include_str!("said.rs");
    assert_eq!(said.matches("fn flushed(").count(), 0, "said.rs");
    assert_eq!(said.matches("QUEUED.take()").count(), 1, "said.rs");
    let dropped = &said[said.find("\nimpl Drop for Deferred {").unwrap()..];
    let dropped = &dropped[..dropped.find("\n}\n").unwrap()];
    assert!(dropped.contains("QUEUED.take()"), "{dropped}");
    let yielded = crate::oracle::guard_tests::tokens(body("\npub(crate) fn yielded(")).concat();
    let held = "ifkept!=marked{hold(dir);}";
    assert_eq!(yielded.matches(held).count(), 1, "{yielded}");
    let marking = yielded.find("custody_ended(dir,&boot,early,").unwrap();
    assert!(marking < yielded.find(held).unwrap(), "{yielded}");
}

/// A scope dropped during an unwind writes the queue. A nested scope declared behind an `AbortOnUnwind` guard drops
/// ahead of that guard, so the queued lines reach standard error before the abort.
#[test]
fn a_panic_in_a_guarded_span_writes_the_queued_lines_ahead_of_the_abort() {
    use super::commands::told;
    use std::os::unix::process::ExitStatusExt;
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_PANIC";
    const PANIC: &str = "the guarded span panics";
    if let Some(root) = stalled_child_root(ROOT) {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `none` lives through the call, which lowers this child's core limit ahead of its abort.
        let lowered = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const none) };
        assert_eq!(lowered, 0, "{}", std::io::Error::last_os_error());
        let _said = super::said::Deferred::begin();
        told(format_args!("queued ahead of the span"));
        super::owner_tests::put(&root.join("held"), b"").unwrap();
        let _guard = super::super::AbortOnUnwind;
        let _unwound = super::said::Deferred::begin();
        told(format_args!("queued inside the span"));
        panic!("{PANIC}");
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_panic_in_a_guarded_span_writes_the_queued_lines_ahead_of_the_abort",
    );
    let scratch = Scratch::new();
    let (text, ended) = stalled(case, (ROOT, scratch.path()), || Ok(()));
    assert_eq!(ended.signal(), Some(libc::SIGABRT), "{ended}\n{text}");
    assert_eq!(text.matches(PANIC).count(), 1, "{text}");
    let queued = "cell: queued ahead of the span\ncell: queued inside the span\n";
    assert!(text.ends_with(queued), "{text}");
    assert_eq!(text.matches("cell: queued").count(), 2, "{text}");
    let guarded =
        "\n    let guard = AbortOnUnwind;\n    let unwound = super::said::Deferred::begin();\n";
    let spans = [
        (
            include_str!("commands.rs"),
            "\nfn tenure(",
            "rig",
            "tended(&mut rig, ",
        ),
        (
            include_str!("measure.rs"),
            "\nfn driven<T>(",
            "bench",
            "run(&mut bench);\n",
        ),
    ];
    for (source, span, held, serving) in spans {
        let body = &source[source.find(span).unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        assert_eq!(body.matches(guarded).count(), 1, "{span}");
        assert_eq!(body.matches("AbortOnUnwind").count(), 1, "{span}");
        let ends = format!("\n    drop({held});\n    drop(unwound);\n    drop(guard);\n");
        assert_eq!(body.matches(&ends).count(), 1, "{span}");
        assert_eq!(body.matches(serving).count(), 1, "{span}");
        let places = [guarded, serving, &ends].map(|text| body.find(text));
        assert!(places.is_sorted(), "{span}: {places:?}");
    }
    super::binding::head_form! {
        let gated = include_str!("../gated/commands.rs");
        let body = &gated[gated.find("\nfn tenure(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let guarded = "\n    let guard = AbortOnUnwind;\n    let unwound = Deferred::begin();\n";
        assert_eq!(gated.matches("\nuse super::super::cell::said::Deferred;\n").count(), 1);
        let ends = "\n    drop(rig);\n    drop(unwound);\n    drop(guard);\n";
        for text in [guarded, ends, "AbortOnUnwind"] {
            assert_eq!(body.matches(text).count(), 1, "the gated tenure: {text}");
        }
        assert!(body.find(guarded).unwrap() < body.find(ends).unwrap());
    }
}

#[test]
fn an_unwinding_scope_s_write_waits_for_a_full_stream_no_longer_than_its_bound() {
    use super::said::{UNWIND_WAIT, written_until};
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::time::{Duration, Instant};
    const WAIT: Duration = Duration::from_millis(300);
    let case = "an unwinding scope's write";
    let lines = vec!["queued ahead of the span".to_owned(), "x".repeat(9_000)];
    let (mut pipe, out) = std::io::pipe().unwrap();
    let mut filling = filler_of(&out);
    let filler = topped_up(case, &mut filling);
    let fd = out.as_raw_fd();
    let (sent, returned) = std::sync::mpsc::channel();
    let queued = lines.clone();
    let writer = std::thread::spawn(move || {
        let began = Instant::now();
        let whole = written_until(fd, &queued, WAIT);
        let _ = sent.send((whole, began.elapsed()));
    });
    let stalled = returned.recv_timeout(WAIT + Duration::from_secs(20));
    let room = topped_up(case, &mut filling);
    let mut held = vec![0; filler + room];
    pipe.read_exact(&mut held).unwrap();
    writer.join().unwrap();
    let (whole, waited) = stalled.expect("the write of a full stream returns behind its bound");
    assert_eq!(
        (whole, room),
        (0, 0),
        "(the lines written, the room the call left)"
    );
    assert!(waited >= WAIT, "the call waited {waited:?} of {WAIT:?}");
    assert!(
        held.iter().all(|byte| *byte == 0),
        "the stream holds its filler alone"
    );

    const ROOMY: Duration = Duration::from_secs(40);
    let scratch = Scratch::new();
    let taking = scratch.path().join("taking");
    let sink = std::fs::File::create(&taking).unwrap();
    let began = Instant::now();
    let whole = written_until(sink.as_raw_fd(), &lines, ROOMY);
    assert_eq!(whole, 2, "a stream with room takes both lines");
    assert!(began.elapsed() < ROOMY / 2, "{:?}", began.elapsed());
    let text = format!("{}\n{}\n", lines[0], lines[1]);
    assert_eq!(std::fs::read_to_string(&taking).unwrap(), text);

    assert_eq!(UNWIND_WAIT, Duration::from_secs(1));
    let said = include_str!("said.rs");
    let bounded = "    let whole = written_until(libc::STDERR_FILENO, &lines, UNWIND_WAIT);\n";
    assert_eq!(said.matches(bounded).count(), 1, "{bounded}");
    let dropped = &said[said.find("\nimpl Drop for Deferred {").unwrap()..];
    let unwinding = dropped.find("let unwritten = unwound(lines);").unwrap();
    assert!(dropped.find("written(&line);").unwrap() < unwinding);
    assert_eq!(dropped.matches("unwound(").count(), 1);
}

#[test]
fn an_unwinding_scope_s_write_takes_no_wait_for_room_that_another_writer_took_behind_its_poll() {
    use super::said::{POLLED, written_until};
    use std::io::Read;
    use std::os::fd::AsRawFd;
    use std::time::{Duration, Instant};
    const WAIT: Duration = Duration::from_millis(300);
    let case = "a write behind a poll";
    let lines = vec!["queued ahead of the span".to_owned(), "x".repeat(9_000)];
    for free in [0_usize, 2] {
        let (mut pipe, out) = std::io::pipe().unwrap();
        let (fd, mut filling) = (out.as_raw_fd(), filler_of(&out));
        let (sent, returned) = std::sync::mpsc::channel();
        let queued = lines.clone();
        let writer = std::thread::spawn(move || {
            let polls = std::rc::Rc::new(std::cell::Cell::new(0_usize));
            let counted = polls.clone();
            let refill = move || {
                counted.set(counted.get() + 1);
                if counted.get() > free {
                    topped_up(case, &mut filling);
                }
            };
            POLLED.set(Some(Box::new(refill)));
            let began = Instant::now();
            let taken = written_until(fd, &queued, WAIT);
            let waited = began.elapsed();
            drop(POLLED.take());
            let _ = sent.send((taken, waited, polls.get()));
        });
        let ended = returned.recv_timeout(WAIT + Duration::from_secs(20));
        let mut held = Vec::new();
        let mut block = [0; 4096];
        while ended.is_err() && !writer.is_finished() {
            let read = pipe.read(&mut block).unwrap();
            held.extend_from_slice(&block[..read]);
        }
        writer.join().unwrap();
        drop(out);
        pipe.read_to_end(&mut held).unwrap();
        let (taken, waited, polls) = ended.expect("the write returns inside its bound");
        assert!(
            waited >= WAIT && polls > free,
            "{free}: {waited:?}, {polls} polls"
        );
        let head = match free {
            0 => String::new(),
            _ => format!("{}\n{}", lines[0], "x".repeat(libc::PIPE_BUF)),
        };
        assert_eq!(taken, free, "{free}: the lines written whole or in part");
        assert_eq!(held.get(..head.len()), Some(head.as_bytes()), "{free}");
        let filler = &held[head.len()..];
        assert!(
            !filler.is_empty() && filler.iter().all(|byte| *byte == 0),
            "{free}"
        );
    }
}

#[test]
fn an_unwinding_scope_s_write_to_a_terminal_takes_no_wait_for_room_another_writer_took_and_keeps_its_flags()
 {
    use super::said::{POLLED, written_until};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::fs::OpenOptionsExt;
    use std::time::{Duration, Instant};
    const WAIT: Duration = Duration::from_millis(300);
    // SAFETY: `posix_openpt` takes flags alone and returns a new descriptor or -1.
    let opened = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY) };
    if opened < 0 {
        println!("not run: this host gives no pseudoterminal");
        return;
    }
    // SAFETY: `opened` is an open descriptor that this value alone owns.
    let master = unsafe { OwnedFd::from_raw_fd(opened) };
    let mut name = [0; 64];
    // SAFETY: `master` stays open across the three calls, and `name` is writable for `name.len()` bytes.
    let named = unsafe {
        libc::grantpt(master.as_raw_fd()) == 0
            && libc::unlockpt(master.as_raw_fd()) == 0
            && libc::ptsname_r(master.as_raw_fd(), name.as_mut_ptr(), name.len()) == 0
    };
    assert!(named, "{}", std::io::Error::last_os_error());
    // SAFETY: a zero result of `ptsname_r` means it wrote a NUL-terminated name into `name`.
    let path = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) };
    let slave = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open(path.to_str().unwrap())
        .unwrap();
    let fd = slave.as_raw_fd();
    let byte = libc::iovec {
        iov_base: b"x".as_ptr().cast_mut().cast(),
        iov_len: 1,
    };
    // SAFETY: `byte` names one readable byte for the duration of the call.
    let probed = unsafe { libc::pwritev2(fd, &byte, 1, -1, libc::RWF_NOWAIT) };
    let refused = std::io::Error::last_os_error().raw_os_error();
    let reopened = (probed, refused) == (-1, Some(libc::EOPNOTSUPP));
    println!("this host's terminal refuses RWF_NOWAIT: {reopened}");
    // SAFETY: `F_GETFL` takes only the descriptor and command arguments.
    let flags = || unsafe { libc::fcntl(fd, libc::F_GETFL) };
    let stood = flags();
    assert_eq!(
        stood & libc::O_NONBLOCK,
        0,
        "premise: the stream waits for room"
    );
    let lines = vec!["queued ahead of the span".to_owned(), "x".repeat(9_000)];
    let mut filling = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(format!("/proc/self/fd/{fd}"))
        .unwrap();
    let (sent, returned) = std::sync::mpsc::channel();
    let queued = lines.clone();
    let writer = std::thread::spawn(move || {
        let polls = std::rc::Rc::new(std::cell::Cell::new(0_usize));
        let counted = polls.clone();
        let refill = move || {
            counted.set(counted.get() + 1);
            topped_up("a terminal behind a poll", &mut filling);
        };
        POLLED.set(Some(Box::new(refill)));
        let began = Instant::now();
        let taken = written_until(fd, &queued, WAIT);
        let waited = began.elapsed();
        drop(POLLED.take());
        let _ = sent.send((taken, waited, polls.get()));
    });
    let ended = returned.recv_timeout(WAIT + Duration::from_secs(20));
    if ended.is_err() {
        drop(master);
    }
    writer.join().unwrap();
    let (taken, waited, polls) =
        ended.expect("the write to a terminal with no room returns inside its bound");
    assert!(waited >= WAIT && polls > 0, "{waited:?}, {polls} polls");
    assert_eq!(
        taken, 0,
        "no line went out behind the room another writer took"
    );
    assert_eq!(
        flags(),
        stood,
        "the stream's own description keeps its flags"
    );
}

#[test]
fn an_unwinding_scope_s_write_to_a_file_that_refuses_the_flag_moves_the_stream_s_own_offset() {
    use super::said::{UNFLAGGED, written_until};
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::time::Duration;
    const ROOMY: Duration = Duration::from_secs(40);
    let lines = vec!["queued ahead of the span".to_owned(), "x".repeat(9_000)];
    let scratch = Scratch::new();
    let taking = scratch.path().join("taking");
    let mut sink = std::fs::File::create(&taking).unwrap();
    sink.write_all(b"written ahead of the unwind\n").unwrap();
    UNFLAGGED.set(true);
    let taken = written_until(sink.as_raw_fd(), &lines, ROOMY);
    let (near, far) = std::os::unix::net::UnixStream::pair().unwrap();
    let dropped = written_until(near.as_raw_fd(), &lines, ROOMY);
    UNFLAGGED.set(false);
    assert_eq!(taken, 2, "a regular file takes both lines");
    sink.write_all(b"written behind the unwind\n").unwrap();
    let text = format!(
        "written ahead of the unwind\n{}\n{}\nwritten behind the unwind\n",
        lines[0], lines[1]
    );
    let held = std::fs::read_to_string(&taking).unwrap();
    assert!(
        held == text,
        "the stream's next write stands behind the lines"
    );
    assert_eq!(dropped, 0, "a socket that refuses the flag takes no line");
    drop((near, far));
}

#[test]
fn a_nested_scope_dropped_in_a_caught_unwind_leaves_the_outer_queue_open() {
    use super::commands::told;
    use std::io::Write;
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_CAUGHT";
    if let Some(root) = stalled_child_root(ROOT) {
        let outer = super::said::Deferred::begin();
        told(format_args!("queued ahead of the unwind"));
        super::owner_tests::put(&root.join("held"), b"").unwrap();
        let caught = std::panic::catch_unwind(|| {
            let _nested = super::said::Deferred::begin();
            panic!("the nested scope unwinds");
        });
        assert!(caught.is_err(), "the nested scope's panic is caught");
        told(format_args!("queued behind the unwind"));
        drop(super::said::Deferred::begin());
        writeln!(std::io::stderr().lock(), "written with no queue").unwrap();
        drop(outer);
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_nested_scope_dropped_in_a_caught_unwind_leaves_the_outer_queue_open",
    );
    let scratch = Scratch::new();
    let (text, ended) = stalled(case, (ROOT, scratch.path()), || Ok(()));
    assert!(ended.success(), "{ended}\n{text}");
    let order = [
        "the nested scope unwinds\n",
        "cell: queued ahead of the unwind\n",
        "written with no queue\n",
        "cell: queued behind the unwind\n",
    ];
    for line in order {
        assert_eq!(text.matches(line).count(), 1, "{line}: {text}");
    }
    let places = order.map(|line| text.find(line).unwrap());
    assert!(places.is_sorted(), "{text}");
    assert!(text.ends_with(order[3]), "{text}");
}

/// `Unwinding::fmt` owns the nested `Deferred`, so the scope drops during the formatter's unwind.
struct Unwinding(std::cell::Cell<Option<super::said::Deferred>>, &'static str);

impl std::fmt::Display for Unwinding {
    fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let _scope = self.0.take();
        panic!("{}", self.1);
    }
}

/// `said` renders its line before it borrows the queue. A formatter that panics while it holds a nested scope drops
/// that scope during the unwind, and the scope's drop writes the queued lines ahead of the guard's abort.
#[test]
fn a_formatter_s_panic_in_a_guarded_span_writes_the_queued_lines_ahead_of_the_abort() {
    use super::commands::told;
    use super::said::Deferred;
    use std::os::unix::process::ExitStatusExt;
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_FORMATTER";
    const PANIC: &str = "the formatter panics";
    if let Some(root) = stalled_child_root(ROOT) {
        let none = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: `none` lives through the call, which lowers this child's core limit ahead of its abort.
        let lowered = unsafe { libc::setrlimit(libc::RLIMIT_CORE, &raw const none) };
        assert_eq!(lowered, 0, "{}", std::io::Error::last_os_error());
        let _said = Deferred::begin();
        told(format_args!("queued ahead of the span"));
        super::owner_tests::put(&root.join("held"), b"").unwrap();
        let _guard = super::super::AbortOnUnwind;
        let _unwound = Deferred::begin();
        let line = Unwinding(std::cell::Cell::new(Some(Deferred::begin())), PANIC);
        told(format_args!("{line}"));
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_formatter_s_panic_in_a_guarded_span_writes_the_queued_lines_ahead_of_the_abort",
    );
    let scratch = Scratch::new();
    let (text, ended) = stalled(case, (ROOT, scratch.path()), || Ok(()));
    assert_eq!(ended.signal(), Some(libc::SIGABRT), "{ended}\n{text}");
    assert!(text.ends_with("cell: queued ahead of the span\n"), "{text}");
    assert_eq!(text.matches("cell: ").count(), 1, "{text}");
    assert_eq!(text.matches(PANIC).count(), 1, "{text}");
    assert_eq!(text.matches("panicked at").count(), 1, "{text}");
}

/// The outer queue stays open where `catch_unwind` ends a formatter's panic outside `said`. The nested scope that the
/// formatter drops in its unwind writes the lines queued so far. A later line waits for the outer scope's drop, and a
/// nested scope that drops outside an unwind writes nothing.
#[test]
fn a_formatter_s_caught_panic_writes_the_queued_lines_and_leaves_the_outer_queue_open() {
    use super::commands::told;
    use super::said::Deferred;
    use std::io::Write;
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_FORMATTER_CAUGHT";
    const PANIC: &str = "the formatter panics and is caught";
    if let Some(root) = stalled_child_root(ROOT) {
        let outer = Deferred::begin();
        told(format_args!("queued ahead of the formatter"));
        super::owner_tests::put(&root.join("held"), b"").unwrap();
        let line = Unwinding(std::cell::Cell::new(Some(Deferred::begin())), PANIC);
        let told_line = std::panic::AssertUnwindSafe(|| told(format_args!("{line}")));
        let caught = std::panic::catch_unwind(told_line);
        assert!(caught.is_err(), "the formatter's panic is caught");
        told(format_args!("queued behind the formatter"));
        drop(Deferred::begin());
        writeln!(std::io::stderr().lock(), "written with no queue").unwrap();
        drop(outer);
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_formatter_s_caught_panic_writes_the_queued_lines_and_leaves_the_outer_queue_open",
    );
    let scratch = Scratch::new();
    let (text, ended) = stalled(case, (ROOT, scratch.path()), || Ok(()));
    assert!(ended.success(), "{ended}\n{text}");
    let order = [
        "the formatter panics and is caught\n",
        "cell: queued ahead of the formatter\n",
        "written with no queue\n",
        "cell: queued behind the formatter\n",
    ];
    for line in order {
        assert_eq!(text.matches(line).count(), 1, "{line}: {text}");
    }
    let places = order.map(|line| text.find(line).unwrap());
    assert!(places.is_sorted(), "{text}");
    assert!(text.ends_with(order[3]), "{text}");
    assert_eq!(text.matches("cell: ").count(), 2, "{text}");
    assert_eq!(text.matches("panicked at").count(), 1, "{text}");
}

#[test]
fn a_stop_mark_s_hold_under_no_scope_writes_the_mark_ahead_of_a_stalled_diagnostic() {
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_MARK";
    const MARK: &str = "cell-unstopped";
    if let Some(root) = stalled_child_root(ROOT) {
        let state = root.join("state");
        super::owner_tests::private(&state);
        let marker = state.join(MARK);
        std::fs::create_dir(&marker).unwrap();
        let pauses = std::cell::Cell::new(0);
        let pause = || {
            pauses.set(pauses.get() + 1);
            if pauses.get() == 2 {
                std::fs::remove_dir(&marker).unwrap();
            }
        };
        super::owner_tests::put(&root.join("held"), b"").unwrap();
        super::measure::mark_written(&state, || Some(BOOT.to_owned()), pause);
        let paused = pauses.get().to_string();
        super::owner_tests::put(&root.join("ended"), paused.as_bytes()).unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_stop_mark_s_hold_under_no_scope_writes_the_mark_ahead_of_a_stalled_diagnostic",
    );
    let scratch = Scratch::new();
    let root = scratch.path();
    let (text, ended) = stalled(case, (ROOT, root), || {
        match std::fs::read(root.join("state").join(MARK))? {
            mark if mark == BOOT.as_bytes() => Ok(()),
            mark => Err(std::io::Error::other(format!("the mark reads {mark:?}"))),
        }
    });
    let held =
        "the process keeps the owner lock and writes the mark again; ending it is a killed owner";
    assert_eq!(text, format!("{MARK}: InvalidData: {held}\n"));
    assert!(ended.success(), "{ended}");
    let paused = std::fs::read_to_string(root.join("ended")).ok();
    assert_eq!(
        paused.as_deref(),
        Some("2"),
        "a pause behind each failed write"
    );
    let source = include_str!("measure.rs");
    let written = &source[source.find("\npub(crate) fn mark_written(").unwrap()..];
    let written = &written[..written.find("\n}\n").unwrap()];
    let entry = ") {\n    let _said = super::said::Deferred::begin();\n";
    assert_eq!(written.matches(entry).count(), 1, "{written}");
    assert_eq!(written.matches("_said").count(), 1, "{written}");
}

/// The measure command's end with a writer whose reader has closed as its standard output, an error stream that
/// takes no byte and a stop mark whose first write fails: the failed print's line waits in the queue of
/// `finished_held` while the hold writes the mark again, and both lines are written at the return. The parent reads
/// the mark while the error pipe stays full.
#[test]
fn a_measure_command_s_failed_print_waits_behind_the_stop_mark_s_hold() {
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_PRINT";
    const MARK: &str = "cell-unstopped";
    if let Some(root) = stalled_child_root(ROOT) {
        let state = root.join("state");
        super::owner_tests::private(&state);
        let inputs = super::measure_tests::inputs(&state);
        let ended = super::record::Ended {
            exit: 0,
            measures: vec!["MEASURE one".to_owned()],
            record: serde_json::json!({ "exit": 0 }),
        };
        let (reader, mut out) = std::io::pipe().unwrap();
        drop(reader);
        let marker = state.join(MARK);
        std::fs::create_dir(&marker).unwrap();
        let hold = || {
            super::owner_tests::put(&root.join("held"), b"").unwrap();
            let pause = || std::fs::remove_dir(&marker).unwrap();
            super::measure::mark_written(&state, || Some(BOOT.to_owned()), pause);
        };
        let exit = super::measure::finished_held(&inputs, ended, false, &mut out, hold);
        super::owner_tests::put(&root.join("ended"), exit.to_string().as_bytes()).unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_measure_command_s_failed_print_waits_behind_the_stop_mark_s_hold",
    );
    let scratch = Scratch::new();
    let root = scratch.path();
    let (text, ended) = stalled(case, (ROOT, root), || {
        match std::fs::read(root.join("state").join(MARK))? {
            mark if mark == BOOT.as_bytes() => Ok(()),
            mark => Err(std::io::Error::other(format!("the mark reads {mark:?}"))),
        }
    });
    let held =
        "the process keeps the owner lock and writes the mark again; ending it is a killed owner";
    let said = format!("measure: standard output: BrokenPipe\n{MARK}: InvalidData: {held}\n");
    assert_eq!(text, said);
    assert!(ended.success(), "{ended}");
    let exit = std::fs::read_to_string(root.join("ended")).ok();
    assert_eq!(exit.as_deref(), Some("1"), "the failed print's exit");
    let source = include_str!("measure.rs");
    let body = |from: &str| {
        let text = &source[source.find(from).unwrap()..];
        &text[..text.find("\n}\n").unwrap()]
    };
    let closed = body("\npub(crate) fn finished_held(");
    let order = [
        ") -> i32 {\n    let _said = super::said::Deferred::begin();\n",
        "finished(inputs, ended, locked, out)",
        "hold();",
    ];
    let places = order.map(|step| closed.find(step).expect(step));
    assert!(places.is_sorted(), "{closed}");
    let finished = body("\npub(crate) fn finished(");
    assert_eq!(finished.matches("super::said::said(").count(), 1);
    assert_eq!(finished.matches("stderr").count(), 0, "{finished}");
    let command = body("\nunsafe fn measured(");
    assert_eq!(command.matches(" finished(").count(), 0, "{command}");
    assert_eq!(command.matches(" finished_held(&sealed_in, ").count(), 1);
}

#[test]
fn the_measure_command_holds_native_lines_until_its_queue_is_written() {
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_MEASURE";
    let parse = [
        ":parse_next_key: *ERROR*: Key without ':' or '=' separator\n",
        ":spdk_nvme_transport_id_parse: *ERROR*: Failed to parse transport ID\n",
    ];
    if include_str!("binding.rs") == include_str!("binding_start.rs") {
        return;
    }
    if let Some(root) = stalled_child_root(ROOT) {
        let exit = super::measure_tests::on_low_cpus(|| {
            let asked = std::cell::Cell::new(false);
            let var = |_: &str| {
                if !asked.replace(true) {
                    super::owner_tests::put(&root.join("held"), b"").unwrap();
                    let mut id = spdk_sys::spdk_nvme_transport_id::default();
                    let text = c"traddr".as_ptr();
                    // SAFETY: `id` is a writable transport ID, and the text is NUL-terminated and outlives the call.
                    let parse = || unsafe {
                        spdk_sys::spdk_nvme_transport_id_parse(&raw mut id, text)
                    } != 0;
                    let mut logged = std::iter::repeat_with(parse).take(NATIVE_PARSES);
                    let logged = logged.all(|refused| refused).to_string();
                    super::owner_tests::put(&root.join("logged"), logged.as_bytes()).unwrap();
                }
                None
            };
            unsafe { super::measure::command(&var, &|_| Err("the row names no kind".to_owned())) }
        });
        super::owner_tests::put(&root.join("ended"), exit.to_string().as_bytes()).unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "the_measure_command_holds_native_lines_until_its_queue_is_written",
    );
    let scratch = Scratch::new();
    let root = scratch.path();
    let (text, ended) = stalled(case, (ROOT, root), || {
        match state::read(root, "logged")?.as_deref() {
            Some("true") => Ok(()),
            mark => Err(std::io::Error::other(format!(
                "the refused parses' mark reads {mark:?}"
            ))),
        }
    });
    assert!(ended.success(), "{ended}");
    let exit = state::read(root, "ended").unwrap();
    assert_eq!(exit.as_deref(), Some("2"), "the command's exit");
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let first = lines.iter().position(|line| line.ends_with(parse[0]));
    let (queued, native) = lines.split_at(first.expect("a held line"));
    assert!(queued.concat().starts_with("measure: "), "{queued:?}");
    let (counted, held) = native.split_last().unwrap();
    let pairs = held.iter().zip(parse.iter().cycle());
    let whole = pairs.fold(true, |whole, (line, told)| {
        whole && line.starts_with('[') && line.ends_with(told)
    });
    assert!(whole, "the held lines are the library's, in order");
    let refused = counted.strip_prefix("cell: the held log's buffer refused ");
    let refused = refused.and_then(|count| count.strip_suffix(" lines\n")?.parse::<usize>().ok());
    let all = refused.and_then(|refused| refused.checked_add(held.len()));
    assert_eq!(all, Some(2 * NATIVE_PARSES), "{counted:?}");
}

/// The measure command's scope spans its tenures. `command` runs `measured` under `queued`, and the child runs a
/// tenure's end under `queued`: a failed step's line and a started driver's report, then `closed` behind an
/// unproven stop, the end's print and the hold. The lines wait in the queue while the stop mark is written, and the
/// parent reads the mark while the error pipe stays full. In the first row the tenure's close writes the mark. In
/// the second the mark's name holds a directory at the close and standard output refuses the print, so the hold
/// writes the mark, and the tenure's lines, the print's line and the hold's line leave the queue in that order.
#[test]
fn a_measure_command_s_tenure_lines_wait_behind_the_stop_mark_s_first_write() {
    use super::measure::Stopped;
    use crate::native::{DmaMode, DmaReport, IovaMode};
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_TENURE";
    const MARK: &str = "cell-unstopped";
    let report = DmaReport {
        iova_mode: IovaMode::Va,
        guest_iommu: true,
        vfio_no_iommu: Some(false),
        mode: DmaMode::Iommu,
        extent: 4 << 21,
        page_size: 2 << 20,
        mappings: 1,
        verified_pages: 4,
        physical_pages: 0,
        translated_bytes: 4 << 21,
    };
    let rows = [
        ("the tenure's close writes the mark", false),
        ("the hold writes the mark behind a refused print", true),
    ];
    if let Some(root) = stalled_child_root(ROOT) {
        let row = state::read(&root, "row").unwrap().unwrap();
        let (_, refused) = rows[row.parse::<usize>().unwrap()];
        let state = root.join("state");
        super::owner_tests::private(&state);
        let marker = state.join(MARK);
        if refused {
            std::fs::create_dir(&marker).unwrap();
        }
        let inputs = super::measure_tests::inputs(&state);
        let exit = super::measure::queued(|| {
            let custody = OwnerLock::acquire(&state).unwrap();
            super::owner_tests::put(&root.join("held"), b"").unwrap();
            super::device::noted("unregister", &"a registration stays");
            super::device::reported(&mut vec![report]);
            let unproven = Stopped::Unproven("a driver's stop is unproven".to_owned());
            let closed = super::measure::closed(&state, BOOT, false, (None, Ok(((), unproven))));
            assert!(
                matches!(closed, Ok(((), Stopped::Unproven(_)))),
                "{closed:?}"
            );
            let ended = super::record::Ended {
                exit: 0,
                measures: vec!["MEASURE one".to_owned()],
                record: serde_json::json!({ "exit": 0 }),
            };
            let (reader, mut out) = std::io::pipe().unwrap();
            let _read = (!refused).then_some(reader);
            let hold = || {
                let pause = || std::fs::remove_dir(&marker).unwrap();
                super::measure::mark_written(&state, || Some(BOOT.to_owned()), pause);
            };
            let exit = super::measure::finished_held(&inputs, ended, true, &mut out, hold);
            super::measure::parted(Some(custody), true);
            exit
        });
        super::owner_tests::put(&root.join("ended"), exit.to_string().as_bytes()).unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_measure_command_s_tenure_lines_wait_behind_the_stop_mark_s_first_write",
    );
    let held =
        "the process keeps the owner lock and writes the mark again; ending it is a killed owner";
    for (row, (what, refused)) in rows.iter().enumerate() {
        let scratch = Scratch::new();
        let root = scratch.path();
        super::owner_tests::put(&root.join("row"), row.to_string().as_bytes()).unwrap();
        let (text, ended) = stalled(case, (ROOT, root), || {
            match marked(&root.join("state"), Some(BOOT.as_bytes()))? {
                true => Ok(()),
                false => Err(std::io::Error::other("the stop mark holds other bytes")),
            }
        });
        let tenure = format!(
            "measure: unregister: \"a registration stays\"\nmeasure: startup: {report:?}\n"
        );
        let (end, exit) = match refused {
            true => (
                format!("measure: standard output: BrokenPipe\n{MARK}: InvalidData: {held}\n"),
                "1",
            ),
            false => (String::new(), "0"),
        };
        assert_eq!(text, format!("{tenure}{end}"), "{what}");
        assert!(ended.success(), "{what}: {ended}");
        let code = std::fs::read_to_string(root.join("ended")).ok();
        assert_eq!(code.as_deref(), Some(exit), "{what}: the command's exit");
    }
    let source = include_str!("measure.rs");
    let body = |from: &str| {
        let text = &source[source.find(from).unwrap()..];
        &text[..text.find("\n}\n").unwrap()]
    };
    let command = body("\npub(crate) unsafe fn command(");
    let comment = |line: &&str| line.trim_start().starts_with("//");
    let code: Vec<&str> = command.lines().filter(|line| !comment(line)).collect();
    let whole = concat!(
        "    kind: Kind<'_>,\n) -> i32 {\n    let held = unsafe { binding::HeldLog::begin() };\n",
        "    let exit = queued(|| unsafe { measured(var, kind) });\n    drop(held);\n    exit",
    );
    assert!(code.join("\n").ends_with(whole), "{command}");
    assert_eq!(command.lines().filter(comment).count(), 2, "{command}");
    let lines: Vec<&str> = command.lines().collect();
    let call = "    let held = unsafe { binding::HeldLog::begin() };";
    let at = lines.iter().position(|line| *line == call).unwrap();
    let note = at
        .checked_sub(1)
        .map(|above| lines[above])
        .unwrap_or_default();
    let exclusive = "exclusive access to SPDK's log callback and DPDK's log stream";
    assert!(
        note.starts_with("    // SAFETY: ") && note.contains(exclusive),
        "the note above the hold's unsafe call: {command}"
    );
    let queued = body("\npub(crate) fn queued<T>(");
    let scoped = ") -> T {\n    let _said = super::said::Deferred::begin();\n    run()";
    assert!(queued.ends_with(scoped), "{queued}");
    assert_eq!(source.matches("measured(").count(), 2, "measure.rs");
    assert_eq!(
        source.matches("\nunsafe fn measured(").count(),
        1,
        "measure.rs"
    );
    assert_eq!(source.matches("stderr").count(), 0, "measure.rs");
    let usage = body("\nfn usage(");
    let sent = "super::said::said(format_args!(\"measure: {why}\\n{USAGE}\"));";
    assert_eq!(usage.matches(sent).count(), 1, "{usage}");
}

/// `linked` names the unnamed file through the calling thread's own descriptor table. On a thread whose table is
/// private, the leader's table holds another file at the same descriptor number, and the linked name holds the
/// thread's file.
#[test]
fn an_unnamed_file_is_linked_through_the_calling_thread_s_descriptor_table() {
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let scratch = Scratch::new();
    let dir = scratch.path().to_owned();
    let (witness, target) = (dir.join("witness"), dir.join("target"));
    super::owner_tests::put(&witness, b"witness").unwrap();
    let (within, named) = (dir.clone(), target.clone());
    let linked = with_private_descriptor_table(&witness, move |number| {
        let mut opened = std::fs::OpenOptions::new();
        let unnamed = opened.write(true).mode(0o600).custom_flags(libc::O_TMPFILE);
        let mut file = unnamed.open(&within).unwrap();
        assert_eq!(
            file.as_raw_fd(),
            number,
            "the witness's number in this table"
        );
        std::io::Write::write_all(&mut file, b"unnamed").unwrap();
        super::ledger::linked(&file, &named).unwrap();
        file.metadata().unwrap().ino()
    });
    let Some(inode) = linked else {
        return;
    };
    assert_eq!(std::fs::read(&target).unwrap(), b"unnamed");
    assert_eq!(std::fs::metadata(&target).unwrap().ino(), inode);
    assert_eq!(std::fs::metadata(&witness).unwrap().nlink(), 1);
}

/// A stop over a mappings file of an earlier boot reads the block node and prints its label while a full pipe
/// blocks the diagnostic that names the earlier boot.
#[test]
fn a_stop_behind_a_mapping_of_an_earlier_boot_reads_the_node_ahead_of_a_stalled_diagnostic() {
    use super::binding::{Binder, Host};
    use super::commands::settled_on;
    use super::measure::Reads;
    const ROOT: &str = "KESTRIKE_CELL_CASE_STALLED_EARLIER_BOOT";
    if let Some(root) = stalled_child_root(ROOT) {
        let _quiet = super::binding::spawn_quiet();
        let dir = root.join("state");
        super::owner_tests::private(&dir);
        let base = base(&dir);
        Record::sample().write(&dir);
        let namespace = base.device.file_name().unwrap().to_str().unwrap();
        let identity = super::record::identity(&base, &sample_serial(), namespace);
        state::publish(&dir, super::record::IDENTITY, identity.as_bytes()).unwrap();
        let instance = Record::sample().pair().0.to_owned();
        let host = Host::rooted(&root.join("host"), &instance, BOOT);
        let binder = Binder::new(host, dir.clone());
        let mut units = Fake {
            live: Vec::new(),
            stopped: Vec::new(),
            lingering: 0,
        };
        let (mut clock, mut node_clock) = (counting(), counting());
        let read = |_: &dyn Reads, _: &str, _: &Recorded, _: &dyn Fn() -> bool| {
            Ok(Some("recorded".to_owned()))
        };
        let unread = |_: &dyn Reads, _: &str, _: &dyn Fn() -> bool| Some("ok".to_owned());
        let release = |serial: &str, limit| {
            let settled = settled_on(
                &binder,
                serial,
                None,
                (&mut node_clock, limit),
                (read, unread),
            );
            let mut out = std::io::stdout().lock();
            super::measure::tagged(&mut out, RELEASED, &settled.0.0).unwrap();
            released_by(settled, &mut Vec::new())
        };
        super::owner_tests::put(&root.join("held"), b"").unwrap();
        let exit = stop_run(
            &base,
            &directory_held(&base.state),
            &mut units,
            &mut clock,
            || Ok(release),
            (Some(BOOT), false),
        );
        super::owner_tests::put(&root.join("ended"), exit.to_string().as_bytes()).unwrap();
        return;
    }
    let case = concat!(
        "storage::device::spdk::hardware_tests::cell::commands_tests::",
        "a_stop_behind_a_mapping_of_an_earlier_boot_reads_the_node_ahead_of_a_stalled_diagnostic",
    );
    let scratch = Scratch::new();
    let (out, err) = released_ahead_of_a_stalled_diagnostic(case, (ROOT, scratch.path()));
    assert_eq!(lines_of(&out, RELEASED), ["ok"], "{out}");
    let earlier = "cell: the mappings file is of an earlier boot: stop reads the block node\n";
    assert_eq!(err, earlier);
    let exit = std::fs::read_to_string(scratch.path().join("ended"));
    assert_eq!(exit.as_deref().ok(), Some("0"));
}

#[test]
fn check_publishes_its_report_with_the_result_it_prints_and_under_cut_the_replacement_it_cannot_start()
 {
    let mut cell = Cell::new(Opened::Warm);
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");
    let [printed] = lines_of(&out, "RESULT")[..] else {
        panic!("one RESULT line: {out}");
    };
    let text = state::read(cell.dir(), &record_name("check", 1))
        .unwrap()
        .unwrap();
    let report: serde_json::Value = serde_json::from_str(text.strip_suffix('\n').unwrap()).unwrap();
    assert_eq!(format!("{report}\n"), text, "one canonical line");
    let base = &cell.exercise.base;
    let named = (
        &report["form"],
        &report["run"],
        &report["cycle"],
        &report["ordinal"],
        &report["arm"],
    );
    let expected = (
        &1.into(),
        &base.run.clone().into(),
        &base.cycle.into(),
        &1.into(),
        &"event".into(),
    );
    assert_eq!(named, expected, "{report}");
    let result: serde_json::Value = serde_json::from_str(printed).unwrap();
    assert_eq!(report["result"], result);
    assert_eq!(report["missed_fills"], 0, "{report}");
    assert_eq!(report.get("replacement"), None, "{report}");
    cell.exercise.event = Event::Cut;
    let cut = super::commands::check_report(&cell.exercise, 1, &result, 3);
    let cut: serde_json::Value = serde_json::from_str(cut.trim_end()).unwrap();
    assert_eq!(cut["missed_fills"], 3);
    let replacement = cut["replacement"].as_str().unwrap();
    assert!(
        replacement.contains("nothing on the cell could start a replacement"),
        "{replacement}"
    );
    for event in [Event::Replace, Event::Return, Event::Successor] {
        cell.exercise.event = event;
        let other = super::commands::check_report(&cell.exercise, 1, &result, 0);
        let other: serde_json::Value = serde_json::from_str(other.trim_end()).unwrap();
        assert_eq!(other.get("replacement"), None, "{event:?}: {other}");
    }
}

#[test]
fn a_check_whose_report_cannot_be_published_exits_1_and_prints_no_result() {
    let cell = Cell::new(Opened::Warm);
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    let taken = cell.dir().join(record_name("check", 1));
    std::fs::create_dir(&taken).unwrap();
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 1, "{out}");
    assert_eq!(lines_of(&out, "RESULT"), Vec::<&str>::new(), "{out}");
    assert_eq!(lines_of(&out, "CLOCK"), Vec::<&str>::new(), "{out}");
    assert!(taken.is_dir(), "the entry at the report's name stays");
    std::fs::remove_dir(&taken).unwrap();
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");
    assert_eq!(lines_of(&out, "RESULT").len(), 1, "{out}");
}

/// With no publisher, `check` writes its report itself under the final name, in the event arm and in the control
/// arm, and in the event arm under `cut`, whose report states the replacement member: the entry holds the bytes
/// that `check_report` builds for the judged start, the printed `RESULT` and the count of missed fills, and
/// names its arm.
#[test]
fn a_check_with_no_publisher_writes_the_report_s_bytes_under_the_final_name_in_each_arm() {
    use super::rules::Arm;
    let turns = [
        (Arm::Event, Event::Plain),
        (Arm::Control, Event::Plain),
        (Arm::Event, Event::Cut),
    ];
    for (arm, event) in turns {
        let mut cell = Cell::new(Opened::Warm);
        let mut mem = Mem::new();
        assert_eq!(cell.fill(&mut mem), 0);
        (cell.exercise.arm, cell.exercise.event) = (arm, event);
        if event == Event::Cut {
            // A check of a cut refuses a pattern line under the judged open's session, so the judged open is a
            // later session than the one that filled.
            let session = OWN + 2;
            let planted = OpenRecord {
                generation: Some(session >> 32),
                session: Some(session),
                ..opened(Opened::Warm)
            };
            let line = open_record(&cell.exercise.base, 1, &planted);
            state::publish(&cell.held(), &record_name("open", 1), line.as_bytes()).unwrap();
            mem.session = session;
        }
        let arm = format!("{} under {event:?}", arm.word());
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!(exit, 0, "{arm}: {out}");
        let result = tagged(&out, "RESULT").expect("a RESULT line");
        let built = super::commands::check_report(&cell.exercise, 1, &result, 0);
        let entry = state::read(cell.dir(), &record_name("check", 1)).unwrap();
        let entry = entry.expect("the check's own entry");
        assert_eq!(entry, built, "{arm}");
        let report: Value = serde_json::from_str(entry.trim_end()).unwrap();
        assert_eq!(report["arm"], cell.exercise.arm.word(), "{arm}: {report}");
        assert_eq!(
            report.get("replacement").is_some(),
            event == Event::Cut,
            "{arm}: the report states the replacement member under a cut alone: {report}"
        );
    }
}

/// A caller's publisher takes the place of the check's own publication, in the event arm and in the control arm,
/// and in the event arm under `cut`, whose report states the replacement member.
/// The check hands it the state directory, the record's name and the bytes it would have written, as a replacing
/// write, writes no entry under the final name, and prints and exits as a check with no publisher does. The
/// publisher's error is the publication's: exit 1 and no `RESULT`. A publisher serves the one call it is handed
/// to, so the next check with none writes its entry itself.
#[test]
fn a_check_hands_a_caller_s_publisher_the_name_and_the_bytes_and_writes_no_entry_under_the_final_name()
 {
    use super::rules::Arm;
    let turns = [
        (Arm::Event, Event::Plain),
        (Arm::Control, Event::Plain),
        (Arm::Event, Event::Cut),
    ];
    for (arm, event) in turns {
        let mut cell = Cell::new(Opened::Warm);
        let mut mem = Mem::new();
        assert_eq!(cell.fill(&mut mem), 0);
        (cell.exercise.arm, cell.exercise.event) = (arm, event);
        if event == Event::Cut {
            // A check of a cut refuses a pattern line under the judged open's session, so the judged open is a
            // later session than the one that filled.
            let session = OWN + 2;
            let planted = OpenRecord {
                generation: Some(session >> 32),
                session: Some(session),
                ..opened(Opened::Warm)
            };
            let line = open_record(&cell.exercise.base, 1, &planted);
            state::publish(&cell.held(), &record_name("open", 1), line.as_bytes()).unwrap();
            mem.session = session;
        }
        let arm = format!("{} under {event:?}", arm.word());
        let name = record_name("check", 1);
        let entry = || state::read(cell.dir(), &name).unwrap();
        let mut handed = Vec::new();
        let mut hold = |dir: &Path, name: &str, report: &[u8], form: Put| {
            handed.push((dir.to_owned(), name.to_owned(), report.to_vec(), form));
            Ok(())
        };
        let held = cell.check_through(&seen("b1", true), Some(&mut mem), Some(&mut hold));
        assert_eq!(entry(), None, "{arm}: no entry stands under the final name");
        let mut refuse = |_: &Path, _: &str, _: &[u8], _: Put| -> std::io::Result<()> {
            Err(std::io::ErrorKind::PermissionDenied.into())
        };
        let (exit, out) = cell.check_through(&seen("b1", true), Some(&mut mem), Some(&mut refuse));
        assert_eq!(
            exit, 1,
            "{arm}: a publisher's error is the publication's: {out}"
        );
        assert_eq!(lines_of(&out, "RESULT"), Vec::<&str>::new(), "{arm}: {out}");
        assert_eq!(lines_of(&out, "CLOCK"), Vec::<&str>::new(), "{arm}: {out}");
        assert_eq!(
            entry(),
            None,
            "{arm}: a refused publication writes no entry either"
        );
        let own = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!(own.0, 0, "{arm}: {}", own.1);
        assert_eq!(
            held, own,
            "{arm}: the exit, RESULT and CLOCK are those of a check with no publisher"
        );
        let written = entry().expect("the next check, with no publisher, writes its entry itself");
        let report: Value = serde_json::from_str(written.trim_end()).unwrap();
        assert_eq!(report["arm"], cell.exercise.arm.word(), "{arm}: {report}");
        assert_eq!(
            report.get("replacement").is_some(),
            event == Event::Cut,
            "{arm}: the report states the replacement member under a cut alone: {report}"
        );
        let dir = cell.exercise.base.state.clone();
        assert_eq!(
            handed,
            [(dir, name.clone(), written.into_bytes(), Put::Replacing)],
            "{arm}: one call, with the directory, the name and the bytes that the check writes under it"
        );
    }
}

#[test]
fn check_counts_missed_fills_at_each_key_s_first_read_ahead_of_its_refill() {
    let cell = Cell::new(Opened::Cold);
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    let filled = mem.held.len();
    assert!(filled > 0, "the pattern leaves a filled key");
    mem.held.clear();
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");
    assert_eq!(mem.held.len(), filled, "check refilled each missed key");
    let text = state::read(cell.dir(), &record_name("check", 1))
        .unwrap()
        .unwrap();
    let report: Value = serde_json::from_str(text.trim_end()).unwrap();
    assert_eq!(report["result"]["ok"], true, "{report}");
    assert_eq!(report["missed_fills"], filled, "{report}");
}

/// Under `cut`, the `event` arm rejects an open with a raised generation under rule 7. The `control` arm passes
/// that open with the RESULT of a rule 7 pass, so only the report's `arm` tells the two passes apart.
#[test]
fn check_s_report_names_its_arm_so_a_control_pass_of_a_cut_reads_apart_from_a_rule_7_pass() {
    let mut cell = Cell::new(Opened::Warm);
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    cell.exercise.event = Event::Cut;
    let judged = |cell: &Cell, mem: &mut Mem| -> Value {
        let (exit, out) = cell.check(&seen("b1", true), Some(mem));
        assert_eq!(exit, 0, "{out}");
        let text = state::read(cell.dir(), &record_name("check", 1))
            .unwrap()
            .unwrap();
        let report: Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!(Some(&report["result"]), tagged(&out, "RESULT").as_ref());
        report
    };
    let plant = |cell: &Cell, mem: &mut Mem, session: u64| {
        let planted = OpenRecord {
            generation: Some(session >> 32),
            session: Some(session),
            ..opened(Opened::Warm)
        };
        let line = open_record(&cell.exercise.base, 1, &planted);
        state::publish(&cell.held(), &record_name("open", 1), line.as_bytes()).unwrap();
        mem.session = session;
    };
    // A check of a cut refuses a pattern line under the judged open's session, so each judged open is a later
    // session than the one that filled.
    plant(&cell, &mut mem, OWN + 2);
    let passed = judged(&cell, &mut mem);
    plant(&cell, &mut mem, OWN + 2 + (1 << 32));
    let failed = judged(&cell, &mut mem);
    cell.exercise.arm = super::rules::Arm::Control;
    let control = judged(&cell, &mut mem);
    let read = |report: &Value| {
        let result = &report["result"];
        [&report["arm"], &result["ok"], &result["reason_code"]].map(Value::clone)
    };
    let expected: [[Value; 3]; 3] = [
        ["event".into(), true.into(), "Open".into()],
        ["event".into(), false.into(), "check:7".into()],
        ["control".into(), true.into(), "Open".into()],
    ];
    assert_eq!([read(&passed), read(&failed), read(&control)], expected);
    assert_eq!(passed["result"], control["result"], "one RESULT for both");
    let unarmed = |report: &Value| {
        let mut report = report.clone();
        report.as_object_mut().unwrap().remove("arm");
        report
    };
    assert_eq!(unarmed(&passed), unarmed(&control));
    assert_ne!(passed, control);
    for report in [&passed, &failed, &control] {
        let replacement = report["replacement"].as_str().unwrap();
        assert!(
            replacement.contains("nothing on the cell could start a replacement"),
            "{report}"
        );
    }
}

#[test]
fn check_publishes_its_report_in_the_directory_it_judged_where_another_directory_takes_its_path() {
    let cell = Cell::new(Opened::Warm);
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 0);
    let dir = cell.dir().to_path_buf();
    std::fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
    let judged = dir.with_file_name("judged");
    let listening = |_: &Path| -> Result<bool, String> { Ok(true) };
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let seen = seen("b1", true);
    let exercise = cell.exercise.clone();
    let exit = checked_held(
        exercise,
        euid(),
        &seen,
        (listening, |_: &Exercise, _: &Pattern, _: &Opening| {
            std::fs::rename(&dir, &judged).unwrap();
            std::fs::create_dir(&dir).unwrap();
            std::fs::set_permissions(&dir, Permissions::from_mode(0o700)).unwrap();
            let stand_in = cell.held_at(&dir);
            state::publish(&stand_in, &record_name("check", 1), b"another\n").unwrap();
            Ok::<_, String>(&mut mem)
        }),
        &mut clock,
        &mut out,
    );
    let out = String::from_utf8(out).unwrap();
    assert_eq!(exit, 0, "{out}");
    let report = state::read(&judged, &record_name("check", 1)).unwrap();
    assert!(report.is_some(), "the judged directory holds the report");
    let kept = state::read(&dir, &record_name("check", 1)).unwrap();
    assert_eq!(
        kept.as_deref(),
        Some("another\n"),
        "the substitute's report stays"
    );
    let source = include_str!("commands.rs");
    let body = |open: &str| {
        let from = &source[source.find(open).unwrap_or_else(|| panic!("{open}"))..];
        &from[..from.find("\n}\n").unwrap()]
    };
    let plain = body("\npub(crate) fn check_as<");
    assert_eq!(plain.matches("check_with(").count(), 1, "{plain}");
    assert_eq!(plain.matches("checked").count(), 0, "{plain}");
    let body = body("\npub(crate) fn check_with<");
    assert_eq!(
        body.matches("checked_held_with(exercise, owner, ").count(),
        1,
        "{body}"
    );
    assert_eq!(body.matches(" checked(").count(), 0, "{body}");
}

/// `gated_cell` is a `Cell` whose start 1 the cache's own owner opened: the open record carries the words `gated`
/// and `store` with the cache's open code, and the owner it returns answers each hit with version 0 and the bytes.
fn gated_cell(open: Opened) -> (Cell, Mem) {
    use super::exercise::composing;
    use super::rules::{Composition, OPENED_COLD, OPENED_WARM};
    let cell = Cell::new(open);
    let code = match open {
        Opened::Warm => OPENED_WARM,
        Opened::Cold => OPENED_COLD,
        Opened::Refused => "Exit::Stopped",
    };
    let record = OpenRecord {
        reason_code: code.to_owned(),
        owner_file: false,
        ..opened(open)
    };
    let _words = composing(Composition::Cache { named: None });
    let line = open_record(&cell.exercise.base, 1, &record);
    state::publish(&cell.held(), &record_name("open", 1), line.as_bytes()).unwrap();
    let mem = Mem {
        versioned: false,
        ..Mem::new()
    };
    (cell, mem)
}

/// The gated start's record of start 1, whole, with its first Publish committed and its cause word as the writer
/// classes the start: `cold-open` for a start whose store named no checkpoint, and `time-ceiling` for any other.
fn gated_start(cell: &Cell, named: bool) -> Value {
    let cause = match named {
        true => "time-ceiling",
        false => "cold-open",
    };
    serde_json::json!({
        "form": 1,
        "run": cell.exercise.base.run,
        "cycle": cell.exercise.base.cycle,
        "ordinal": 1,
        "owner": "gated",
        "why": "both owners stand",
        "checkpoint_named": named,
        "seeded": ["shard-0"],
        "played": ["attachment-listing"],
        "first_publish": {"cause": cause, "turn_us": 7},
        "seed": cell.exercise.seed,
        "keys": cell.exercise.keys,
    })
}

fn gated_noted(cell: &Cell, record: &Value) {
    let line = format!("{record}\n");
    state::publish(&cell.held(), &record_name("gated", 1), line.as_bytes()).unwrap();
}

fn check_reported(cell: &Cell) -> Value {
    let text = state::read(cell.dir(), &record_name("check", 1));
    serde_json::from_str(text.unwrap().unwrap().trim_end()).unwrap()
}

fn ledger_lines(cell: &Cell) -> usize {
    let held = Book::open(cell.dir(), &cell.exercise.header()).unwrap();
    held.map_or(0, |(ledger, _)| ledger.lines.len())
}

/// Under the words `gated` and `store` a hit carries version 0, and `check` gives it the issued version of its key
/// whose content its bytes equal. A warm open behind a named checkpoint then passes with each hit counted, bytes of
/// no issued version read `check:1`, and the report holds the RESULT that `check` prints. Under the fixture's
/// words the same version-0 hits stay unmatched.
#[test]
fn check_of_a_gated_open_matches_each_hit_s_bytes_and_publishes_the_judgment_it_prints() {
    let (cell, mut mem) = gated_cell(Opened::Warm);
    gated_noted(&cell, &gated_start(&cell, true));
    assert_eq!(cell.fill(&mut mem), 0);
    let judged = |cell: &Cell, mem: &mut Mem| {
        let (exit, out) = cell.check(&seen("b1", true), Some(mem));
        assert_eq!(exit, 0, "{out}");
        let result = tagged(&out, "RESULT").unwrap();
        let report = check_reported(cell);
        assert_eq!(report["result"], result, "{report}");
        assert_eq!(
            (&report["ordinal"], &report["missed_fills"]),
            (&1.into(), &0.into())
        );
        [
            &result["ok"],
            &result["reason_code"],
            &result["first_hit_ms"],
        ]
        .map(Value::clone)
    };
    let passed: [Value; 3] = [true.into(), "opened warm".into(), 2_000.into()];
    assert_eq!(judged(&cell, &mut mem), passed, "each hit at its last fill");
    let key = *mem.held.keys().min().unwrap();
    let issued = mem.held.insert(key, 99).unwrap();
    let unmatched = judged(&cell, &mut mem);
    assert_eq!(unmatched[..2], [Value::from(false), "check:1".into()]);
    mem.held.insert(key, issued);
    assert_eq!(judged(&cell, &mut mem), passed);

    let fixture = Cell::beside(Opened::Warm);
    let mut unversioned = Mem {
        versioned: false,
        ..Mem::new()
    };
    assert_eq!(fixture.fill(&mut unversioned), 0);
    let (exit, out) = fixture.check(&seen("b1", true), Some(&mut unversioned));
    assert_eq!(exit, 0, "{out}");
    let result = tagged(&out, "RESULT").unwrap();
    assert_eq!(result["reason_code"], "check:1", "{out}");
}

/// A gated cold open with no clean stop on record is a kill's next open. Where the start's record names no
/// checkpoint, rule 3 admits it: `check` refills each filled key that missed, appends each refill to the ledger
/// and passes. Where the record names a checkpoint a warm open was owed: `check` sends no refill, leaves the
/// ledger as it stood and reads `check:3`. The report counts the filled keys that missed in both.
#[test]
fn check_behind_a_kill_refills_a_gated_cold_open_unless_its_start_s_record_names_a_checkpoint() {
    for named in [false, true] {
        let (cell, mut mem) = gated_cell(Opened::Cold);
        gated_noted(&cell, &gated_start(&cell, named));
        assert_eq!(cell.fill(&mut mem), 0);
        let filled = mem.held.len();
        assert!(filled > 0, "the pattern leaves a filled key");
        mem.held.clear();
        let (written, asked) = (ledger_lines(&cell), mem.asked);
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!(exit, 0, "named {named}: {out}");
        let result = tagged(&out, "RESULT").unwrap();
        let report = check_reported(&cell);
        assert_eq!(report["result"], result, "named {named}");
        assert_eq!(report["missed_fills"], filled, "named {named}: {report}");
        let read = [&result["ok"], &result["reason_code"], &result["refill_s"]].map(Value::clone);
        let requests = mem.asked - asked;
        let observed = (read, mem.held.len(), ledger_lines(&cell), requests);
        let keys = KEYS as usize;
        let expected: ([Value; 3], usize, usize, usize) = match named {
            true => (
                [false.into(), "check:3".into(), Value::Null],
                0,
                written,
                keys,
            ),
            false => (
                [true.into(), "opened cold".into(), 2.0.into()],
                filled,
                written + filled,
                keys + 2 * filled,
            ),
        };
        assert_eq!(observed, expected, "named {named}: {out}");
    }
}

/// With no open record of the last start, `fill` and `check` exit 2 ahead of any connect, and their refusal names
/// the owner that the start's whole gated record names. A gated record that is not whole, or that names another
/// owner than the cache's own, names no owner: the refusal carries that record's own refusal.
#[test]
fn fill_and_check_name_the_owner_of_the_gated_start_s_record_where_the_last_start_left_no_open_record()
 {
    let cell = Cell::new(Opened::Warm).unannounced();
    let workload = cell.exercise.snapshot().unwrap();
    let refusal = |cell: &Cell| last_open(&cell.exercise, &workload).unwrap_err();
    let left = "the last start left no open record";
    assert_eq!(refusal(&cell), left);
    let mut record = gated_start(&cell, false);
    record["first_publish"] = Value::Null;
    gated_noted(&cell, &record);
    assert_eq!(
        refusal(&cell),
        format!("{left}; cell-gated.1 names the owner gated")
    );
    let before = tree(cell.dir());
    let mut mem = Mem::new();
    assert_eq!(cell.fill(&mut mem), 2);
    let probed = |_: &Path| -> Result<bool, String> { panic!("check probed the socket") };
    let dial = |_: &Exercise, _: &Pattern, _: &Opening| -> Result<&mut Mem, String> {
        panic!("check connected with no open record")
    };
    let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
    let seen = seen("b1", true);
    let exit = checked(
        &cell.exercise,
        &seen,
        (probed, dial),
        &mut clock,
        &mut out,
        None,
    );
    assert_eq!((exit, out.as_slice()), (2, &b""[..]));
    assert_eq!((cell.connects.get(), tree(cell.dir())), (0, before));
    let whole = format!("{record}\n");
    for (row, line, unread) in [
        (
            "no reason both owners stand",
            whole.replace("\"why\":\"both owners stand\"", "\"why\":\"\""),
            "cell-gated.1 lacks a member of its form or holds one outside it",
        ),
        (
            "the fixture's word",
            whole.replace("\"owner\":\"gated\"", "\"owner\":\"fixture\""),
            "cell-gated.1 names another owner than gated",
        ),
        (
            "a later start's record",
            whole.replace("\"ordinal\":1", "\"ordinal\":2"),
            "cell-gated.1 is of another form, run, cycle or ordinal",
        ),
    ] {
        assert_ne!(line, whole, "{row}");
        state::publish(&cell.held(), &record_name("gated", 1), line.as_bytes()).unwrap();
        assert_eq!(refusal(&cell), format!("{left}; {unread}"), "{row}");
    }
}

/// `check` judges a gated open by the gated start's record of the judged start, read whole. Beside a warm or cold
/// open it exits 2, ahead of any connect and with the state directory as it stood, where that record is absent,
/// lacks a member of its form, holds a member outside it, names another owner or names no committed first
/// Publish. Beside a refused open an absent record, or a whole one with no committed first Publish, is judged.
#[test]
fn check_of_a_gated_open_exits_2_unless_the_start_s_record_stands_whole_and_names_its_owner() {
    let members = [
        "form",
        "run",
        "cycle",
        "ordinal",
        "owner",
        "why",
        "checkpoint_named",
        "seeded",
        "played",
        "first_publish",
        "seed",
        "keys",
    ];
    let ceiling = |turn_us: Value| serde_json::json!({"cause": "time-ceiling", "turn_us": turn_us});
    let changed: [(&str, Value); 26] = [
        ("form", 2.into()),
        ("run", "made-run-2".into()),
        ("cycle", 5.into()),
        ("ordinal", 2.into()),
        ("owner", "fixture".into()),
        ("owner", 7.into()),
        ("why", "".into()),
        ("why", 7.into()),
        ("checkpoint_named", "true".into()),
        ("checkpoint_named", Value::Null),
        ("seeded", "shard-0".into()),
        ("seeded", serde_json::json!([1])),
        ("played", "attachment-listing".into()),
        ("played", serde_json::json!([1])),
        ("first_publish", serde_json::json!({})),
        ("first_publish", "time-ceiling".into()),
        (
            "first_publish",
            serde_json::json!({"cause": "another", "turn_us": 7}),
        ),
        (
            "first_publish",
            serde_json::json!({"cause": "time-ceiling"}),
        ),
        ("first_publish", ceiling((-1).into())),
        ("first_publish", ceiling(1.5.into())),
        ("seed", "11".into()),
        ("seed", (-1).into()),
        ("keys", 1.5.into()),
        ("keys", Value::Null),
        (
            "first_publish",
            serde_json::json!({"cause": "time-ceiling", "turn_us": 7, "at": 1}),
        ),
        ("extra", 1.into()),
    ];
    fn refused(cell: &Cell, mem: &mut Mem, row: &str) {
        let before = (tree(cell.dir()), mem.asked, cell.connects.get());
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut *mem));
        assert_eq!((exit, out.as_str()), (2, ""), "{row}");
        let after = (tree(cell.dir()), mem.asked, cell.connects.get());
        assert_eq!(after, before, "{row}");
    }
    fn judged(cell: &Cell, mem: &mut Mem, row: &str) -> Value {
        let (exit, out) = cell.check(&seen("b1", true), Some(mem));
        assert_eq!(exit, 0, "{row}: {out}");
        let result = tagged(&out, "RESULT").unwrap_or_else(|| panic!("{row}: {out}"));
        assert_eq!(check_reported(cell)["result"], result, "{row}");
        result["reason_code"].clone()
    }
    for open in [Opened::Warm, Opened::Cold, Opened::Refused] {
        let (cell, mut mem) = gated_cell(open);
        cell.pattern_published();
        let whole = gated_start(&cell, false);
        let line = |record: &Value| format!("{record}\n");
        let noted = |bytes: &[u8]| {
            state::publish(&cell.held(), &record_name("gated", 1), bytes).unwrap();
        };
        let accepted = open != Opened::Refused;
        let row = |what: &str| format!("{open:?}: {what}");
        match accepted {
            true => refused(&cell, &mut mem, &row("no gated start's record")),
            false => {
                let unrecorded = judged(&cell, &mut mem, &row("no gated start's record"));
                assert_eq!(unrecorded, "check:open");
            }
        }
        for member in members {
            let mut record = whole.clone();
            record.as_object_mut().unwrap().remove(member);
            noted(line(&record).as_bytes());
            refused(&cell, &mut mem, &row(&format!("no member {member}")));
        }
        for member in &members[4..] {
            let mut record = whole.clone();
            let stated = record.as_object_mut().unwrap();
            stated.remove(*member);
            stated.insert("extra".to_owned(), Value::Null);
            noted(line(&record).as_bytes());
            let what = format!("another member in the place of {member}");
            refused(&cell, &mut mem, &row(&what));
        }
        for (member, value) in &changed {
            let mut record = whole.clone();
            record[*member] = value.clone();
            noted(line(&record).as_bytes());
            refused(&cell, &mut mem, &row(&format!("{member} of {value}")));
        }
        let doubled = line(&whole).replacen("{\"", "{\"cycle\":4,\"", 1);
        for (what, text) in [
            ("no line feed", whole.to_string()),
            ("a second line", format!("{whole}\n{whole}\n")),
            ("a member stated twice", doubled),
        ] {
            noted(text.as_bytes());
            refused(&cell, &mut mem, &row(what));
        }
        let unread = serde_json::json!({"cause": "cold-open", "turn_us": null});
        for first in [Value::Null, ceiling(Value::Null), unread] {
            let mut record = whole.clone();
            record["first_publish"] = first.clone();
            noted(line(&record).as_bytes());
            let what = row(&format!("first_publish of {first}"));
            match accepted {
                true => refused(&cell, &mut mem, &what),
                false => assert_eq!(judged(&cell, &mut mem, &what), "check:open"),
            }
        }
        noted(line(&whole).as_bytes());
        let code = judged(&cell, &mut mem, &row("the whole record"));
        let expected = match open {
            Opened::Warm => "opened warm",
            Opened::Cold => "opened cold",
            Opened::Refused => "check:open",
        };
        assert_eq!(code, expected, "{open:?}");
    }
}

/// The parse of a gated open record leaves its checkpoint note unread. `judged_under` refuses a cold open whose
/// note is unread ahead of its first request, with the ledger as it stood, though the start's record would admit
/// the open. The same open read through `composed` is judged, with its refills.
#[test]
fn a_gated_open_whose_start_s_record_is_unread_is_refused_ahead_of_any_request() {
    use super::exercise::{Scene, composed, judged_under};
    use super::rules::{Arm, Composition};
    let (cell, mut mem) = gated_cell(Opened::Cold);
    gated_noted(&cell, &gated_start(&cell, false));
    assert_eq!(cell.fill(&mut mem), 0);
    let filled = mem.held.len();
    assert!(filled > 0, "the pattern leaves a filled key");
    mem.held.clear();
    let line = state::read(cell.dir(), &record_name("open", 1));
    let parsed = Opening::parse(&line.unwrap().unwrap()).unwrap();
    assert_eq!(parsed.composition, Composition::Cache { named: None });
    let (pattern, _) = cell.exercise.loaded().unwrap();
    let (written, asked) = (ledger_lines(&cell), mem.asked);
    let judged = |open: &Opening, mem: &mut Mem| {
        let (ledger, mut book) = Book::open(cell.dir(), &cell.exercise.header())
            .unwrap()
            .unwrap();
        let scene = Scene {
            pattern: &pattern,
            open,
            clean: false,
            event: Event::Plain,
            peer: None,
            start_us: None,
        };
        let mut call = mem;
        let mut clock = || Some(3_000_000);
        let held = (ledger, &mut book);
        judged_under(&scene, None, held, Some(&mut call), &mut clock, Arm::Event)
    };
    assert_eq!(
        judged(&parsed, &mut mem),
        Err("the judged open's gated start's record is unread".to_owned())
    );
    assert_eq!((mem.asked, mem.held.len()), (asked, 0), "no request");
    assert_eq!(ledger_lines(&cell), written, "the ledger as it stood");
    let stated = (cell.exercise.seed, cell.exercise.keys);
    let read = composed(cell.dir(), 1, parsed, &cell.exercise.base, stated).unwrap();
    assert_eq!(read.composition, Composition::Cache { named: Some(false) });
    let (result, missed, _) = judged(&read, &mut mem).unwrap();
    assert_eq!((&result["ok"], missed), (&Value::Bool(true), filled as u64));
    assert_eq!(
        (mem.held.len(), ledger_lines(&cell)),
        (filled, written + filled)
    );
}

/// An entry that another writer puts at the open record's name must keep its inode and bytes, whether it arrives
/// after the first write or during spare installation.
#[test]
fn a_publish_that_another_writer_s_entry_refused_gets_no_spare_and_no_removal() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let name = record_name("open", 1);
    let (mut writes, mut inode) = (Vec::new(), 0);
    let mut taken = |dir: &Path, name: &str, bytes: &[u8], form: Put| {
        writes.push((String::from_utf8_lossy(bytes).into_owned(), form));
        put(dir, name, bytes, form)?;
        let other = dir.join("another-writer");
        std::fs::write(&other, b"another writer's\n")?;
        inode = std::fs::metadata(&other)?.ino();
        std::fs::rename(&other, dir.join(name))?;
        Err(state::another(dir, name))
    };
    let mut notes = Vec::new();
    let lines = ("the line\n", "the spare\n");
    let refused = super::commands::published(dir, &name, lines, &mut taken, &mut notes);
    let refused = refused.expect_err("the first write ends on another writer's entry");
    assert!(state::replaced(&refused.error), "{refused:?}");
    assert_eq!((refused.spared, refused.foreign), (false, false));
    assert_eq!(writes, [("the line\n".to_owned(), Put::First)]);
    assert_eq!(
        notes,
        [format!("{name} holds another writer's entry, which stays")]
    );
    let entry = dir.join(&name);
    assert_eq!(std::fs::read(&entry).unwrap(), b"another writer's\n");
    assert_eq!(std::fs::metadata(&entry).unwrap().ino(), inode);

    let (mut writes, mut notes) = (Vec::new(), Vec::new());
    let mut failing = |_: &Path, _: &str, bytes: &[u8], form: Put| {
        writes.push((String::from_utf8_lossy(bytes).into_owned(), form));
        Err(std::io::Error::other("ahead of the link"))
    };
    let other = record_name("open", 2);
    let failed = super::commands::published(dir, &other, lines, &mut failing, &mut notes);
    let failed = failed.expect_err("the first write fails");
    assert!(!state::replaced(&failed.error), "{failed:?}");
    assert_eq!((failed.spared, failed.foreign), (true, false));
    assert_eq!(
        writes,
        [("the line\n".to_owned(), Put::First)],
        "the spare takes no publisher call"
    );
    assert_eq!(notes, [""; 0]);
    assert_eq!(
        state::read(dir, &other).unwrap().as_deref(),
        Some("the spare\n")
    );

    let third = record_name("open", 3);
    let entry = dir.join(&third);
    let planted = std::rc::Rc::new(std::cell::Cell::new(None));
    let (mut writes, mut notes) = (0, Vec::new());
    let mut spare_taken = |dir: &Path, name: &str, _: &[u8], _: Put| {
        writes += 1;
        let (seen, side, at) = (
            std::rc::Rc::clone(&planted),
            dir.join("another-writer"),
            dir.join(name),
        );
        state::PLACING.set(Some(Box::new(move || {
            std::fs::write(&side, b"another writer's\n").unwrap();
            seen.set(Some(std::fs::metadata(&side).unwrap().ino()));
            std::fs::rename(&side, &at).unwrap();
        })));
        Err(std::io::Error::other("ahead of the link"))
    };
    let failed = super::commands::published(dir, &third, lines, &mut spare_taken, &mut notes);
    assert!(
        state::PLACING.take().is_none(),
        "the arrival runs inside the spare's install"
    );
    let failed = failed.expect_err("the first write fails");
    assert!(!state::replaced(&failed.error), "{failed:?}");
    assert_eq!((failed.spared, failed.foreign), (false, true));
    assert_eq!(writes, 1, "the spare takes no publisher call");
    assert_eq!(
        notes,
        [format!(
            "{third} holds an entry of no confirmed publication, which stays"
        )]
    );
    assert_eq!(std::fs::read(&entry).unwrap(), b"another writer's\n");
    let kept = std::fs::metadata(&entry).unwrap().ino();
    assert_eq!(Some(kept), planted.get());
}

/// The removal of a took record behind a refused custody step removes the file whose bytes it read. Another
/// file with the same bytes that takes the name behind that read keeps its inode, and the custody mark this
/// call's attempt wrote is still cleared.
#[test]
fn a_took_record_s_removal_leaves_another_file_that_took_its_name_behind_the_read() {
    use std::os::unix::fs::MetadataExt;
    let scratch = Scratch::new();
    let dir = scratch.path();
    let took = record_name("took", 1);
    let line = super::commands::took_record(1, BOOT);
    super::measure::mark(dir, BOOT).unwrap();
    state::publish(&scratch.anchored(), &took, line.as_bytes()).unwrap();
    let (at, aside, text) = (dir.join(&took), dir.join("the-attempt-s-own"), line.clone());
    state::TAKING.with_borrow_mut(|hook| {
        *hook = Some(Box::new(move || {
            std::fs::rename(&at, &aside).unwrap();
            super::owner_tests::put(&at, text.as_bytes()).unwrap();
        }));
    });
    let unpublished = Untaken::Took("the took record: Other".to_owned());
    let cleared = relinquished(dir, (1, BOOT, true), &unpublished, Ok(()));
    let ran = state::TAKING.with_borrow_mut(|hook| hook.take().is_none());
    assert!(ran, "the removal reached the interval behind its read");
    let (planted, own) = (dir.join(&took), dir.join("the-attempt-s-own"));
    assert_ne!(
        std::fs::metadata(&planted).unwrap().ino(),
        std::fs::metadata(&own).unwrap().ino()
    );
    assert_eq!(
        state::read(dir, &took).unwrap(),
        Some(line),
        "the entry stays"
    );
    assert!(cleared && !custody_held(dir, BOOT), "the mark is cleared");
}

/// A took record's removal renames the record to `cell-took.<ordinal>.<pid>.aside` and unlinks it there. Where
/// that unlink fails, the record stays at the removal name, `relinquished` returns `false` and the custody mark
/// stands. `ordinals(dir, "took")` lists only canonical took-record names.
#[test]
fn a_took_record_whose_unlink_fails_stays_at_its_removal_name_and_the_scans_read_the_directory() {
    use super::binding::{RecordStep, Scripted};
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    started(&scratch.anchored(), 1);
    tenured(&scratch.anchored(), &base, 1);
    let (took, line) = (
        record_name("took", 1),
        super::commands::took_record(1, BOOT),
    );
    let unsynced = vec![
        (RecordStep::DirectorySync, Scripted::Pass),
        (RecordStep::DirectorySync, Scripted::Errno(libc::EIO)),
    ];
    let take = || taken(dir, 1, BOOT, true);
    let (refused, reached) = super::owner_tests::scripted(unsynced, Box::new(|_| {}), take);
    let refused = refused.expect_err("the took record's directory sync fails");
    assert!(
        matches!(refused, Untaken::Took(_)),
        "{refused:?}: {reached:?}"
    );
    let held = state::read(dir, &took).unwrap();
    assert_eq!(held.as_deref(), Some(line.as_str()), "the record stands");
    let open = open_record(&base, 1, &opened(Opened::Refused));
    state::publish(
        &scratch.anchored(),
        &record_name("open", 1),
        open.as_bytes(),
    )
    .unwrap();

    let kept = vec![(RecordStep::Unlink, Scripted::Errno(libc::EACCES))];
    let part = || relinquished(dir, (1, BOOT, true), &refused, Ok(()));
    let (cleared, reached) = super::owner_tests::scripted(kept, Box::new(|_| {}), part);
    let unlinks = reached.iter().filter(|(at, _)| *at == RecordStep::Unlink);
    let unlinks: Vec<_> = unlinks.map(|(_, outcome)| *outcome).collect();
    assert_eq!(
        unlinks,
        [Some(Scripted::Errno(libc::EACCES))],
        "{reached:?}"
    );
    assert!(!cleared && custody_held(dir, BOOT), "the mark stands");
    let at_name = std::fs::symlink_metadata(dir.join(&took)).map_err(|error| error.kind());
    assert_eq!(at_name.err(), Some(std::io::ErrorKind::NotFound));
    let aside = format!("{took}.{}.aside", std::process::id());
    let taken_aside = std::fs::read_to_string(dir.join(aside)).ok();
    assert_eq!(taken_aside, Some(line), "the record at its removal name");

    assert_eq!(super::units::none_above(dir, 1), Ok(()));
    let listed = super::exercise::ordinals(dir, "took").map_err(|error| error.kind());
    assert_eq!(listed, Ok(Vec::new()));
    assert_eq!(super::units::stop_exit(dir, &base, false), Ok(1));
    started(&scratch.anchored(), 2);
    let open = open_record(&base, 2, &opened(Opened::Cold));
    state::publish(
        &scratch.anchored(),
        &record_name("open", 2),
        open.as_bytes(),
    )
    .unwrap();
    let (second, _) = super::exercise::opening(dir, 2, &base).unwrap().unwrap();
    assert_eq!(super::exercise::clean(dir, 2, &second, &base), Ok(false));
}

/// The gated start's record states the seed and key count its owner sized and serves. `fill` and `check` under
/// another seed, or another key count, exit 2 ahead of their connect: `fill` leaves no pattern record and no
/// ledger, and `check` refuses though the cycle's pattern record names its own pair. The owner's pair passes.
#[test]
fn fill_and_check_refuse_another_seed_or_key_count_than_the_gated_start_s_record_states() {
    let (mut cell, mut mem) = gated_cell(Opened::Warm);
    gated_noted(&cell, &gated_start(&cell, true));
    let served = (cell.exercise.seed, cell.exercise.keys);
    for (row, seed, keys) in [
        ("another seed", served.0 + 1, served.1),
        ("another key count", served.0, served.1 + 1),
    ] {
        (cell.exercise.seed, cell.exercise.keys) = (seed, keys);
        cell.exercise
            .loaded()
            .expect("a pattern the workload admits");
        let workload = cell.exercise.snapshot().unwrap();
        let refused = last_open(&cell.exercise, &workload).unwrap_err();
        let stated = format!(
            "cell-gated.1 states seed {} and {} keys, another pattern than the command's",
            served.0, served.1
        );
        assert_eq!(refused, stated, "{row}");
        let before = tree(cell.dir());
        assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "{row}: fill");
        assert_eq!(
            (cell.connects.get(), tree(cell.dir())),
            (0, before),
            "{row}"
        );
        let pattern = cell.pattern_published();
        let before = tree(cell.dir());
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!((exit, out.as_str(), mem.asked), (2, "", 0), "{row}: check");
        assert_eq!(
            (cell.connects.get(), tree(cell.dir())),
            (0, before),
            "{row}"
        );
        assert!(!pattern.is_empty());
        std::fs::remove_file(cell.dir().join("cell-pattern")).unwrap();
    }
    (cell.exercise.seed, cell.exercise.keys) = served;
    assert_eq!(cell.fill(&mut mem), 0, "the owner's pair");
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");
    assert_eq!(tagged(&out, "RESULT").unwrap()["ok"], true, "{out}");
}

struct Homed {
    placed: super::units_tests::Placed,
    homes: Vec<(String, std::path::PathBuf)>,
}

impl Units for Homed {
    fn active(&mut self, prefix: &str, limit_us: u64) -> Result<Vec<Live>, String> {
        self.placed.active(prefix, limit_us)
    }

    fn stop(&mut self, unit: &str, limit_us: u64) -> Result<Stopped, String> {
        if let Some((_, home)) = self.homes.iter().find(|(homed, _)| homed == unit) {
            std::fs::remove_file(super::binding::mappings_path(home)).unwrap();
        }
        self.placed.stop(unit, limit_us)
    }

    fn launched_over(
        &mut self,
        unit: &str,
        state: (u64, u64),
        limit_us: u64,
    ) -> Result<(), String> {
        self.placed.launched_over(unit, state, limit_us)
    }
}

#[test]
fn a_stop_ends_the_units_of_its_own_state_directory_and_leaves_each_other_unit_running() {
    use super::binding::mappings_path;
    use super::units_tests::{Placed, UNSTATED, launched_at};
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let at = |name: &str| scratch.path().join(name);
    let (held, other, aside) = (at("held"), at("other"), at("aside"));
    let base = base(&held);
    let stride = base.limit_s * 1_000_000 / 16;
    let unit = |ordinal: u64| super::units::unit_name(&base, ordinal);
    let (own, foreign, unstated) = (unit(1), unit(2), unit(3));
    let record = Record::sample();
    let record = record.of_another_kind().unwrap_or(record);
    let rows: [(&str, &[&String], &[&String]); 5] = [
        ("its own unit", &[&own], &[&own]),
        ("another directory's unit", &[&foreign], &[]),
        ("a unit that states no directory", &[&unstated], &[]),
        ("all three", &[&foreign, &own, &unstated], &[&own]),
        ("no unit", &[], &[]),
    ];
    let run = |units: &mut Homed, identity: bool| {
        let mut released = 0;
        let release = |_: &str, _| {
            released += 1;
            (true, None)
        };
        let exit = stop_run(
            &base,
            &directory_held(&held),
            units,
            &mut stepping(stride),
            || Ok(release),
            (Some(BOOT), false),
        );
        assert_eq!(
            released,
            u32::from(identity),
            "the release of its own device"
        );
        exit
    };
    for identity in [true, false] {
        for (what, listed, ended) in rows {
            for dir in [&held, &other] {
                let _ = std::fs::remove_dir_all(dir);
                super::owner_tests::private(dir);
            }
            record.write(&other);
            let stood = std::fs::read(mappings_path(&other)).ok();
            if identity {
                identified(&held);
            }
            let launched = |unit: &String| match unit {
                unit if *unit == own => launched_at(held_id(&held)),
                unit if *unit == foreign => launched_at(held_id(&other)),
                _ => UNSTATED.to_owned(),
            };
            let live = listed
                .iter()
                .map(|unit| ((*unit).clone(), Ok(launched(unit))));
            let mut units = Homed {
                placed: Placed::of(live.collect()),
                homes: vec![(foreign.clone(), other.clone())],
            };
            let exit = run(&mut units, identity);
            let row = format!("{what}, identity {identity}");
            let ended: Vec<String> = ended.iter().map(|unit| (*unit).clone()).collect();
            assert_eq!(units.placed.stopped, ended, "{row}");
            let kept = std::fs::read(mappings_path(&other)).ok();
            assert_eq!(kept, stood, "{row}: the other directory's record");
            let exit_of = match (listed.is_empty(), identity) {
                (false, _) => 1,
                (true, true) => 0,
                (true, false) => 2,
            };
            assert_eq!(exit, exit_of, "{row}");
            let read: Vec<&String> = units.placed.read.iter().map(|(unit, _)| unit).collect();
            assert_eq!(read, listed, "{row}: one read of each listed unit");
            let held_id = held_id(&held);
            assert!(units.placed.read.iter().all(|(_, state)| *state == held_id));
            let listings = if listed.is_empty() { 1 } else { 2 };
            assert_eq!(units.placed.listings, listings, "{row}: the listings");
        }
    }

    let launched = launched_at(held_id(&held));
    std::fs::rename(&held, &aside).unwrap();
    super::owner_tests::private(&held);
    record.write(&aside);
    let stood = std::fs::read(mappings_path(&aside)).ok();
    let live = vec![(own.clone(), Ok(launched))];
    let mut units = Homed {
        placed: Placed::of(live),
        homes: vec![(own.clone(), aside.clone())],
    };
    assert_eq!(run(&mut units, false), 1, "a directory that took the path");
    assert_eq!(units.placed.stopped.len(), 0, "the former directory's unit");
    assert_eq!(
        units.placed.listings, 2,
        "the former directory's unit: the listings"
    );
    assert_eq!(std::fs::read(mappings_path(&aside)).ok(), stood);

    let live = [&foreign, &unstated].map(|unit| (unit.clone(), Ok(UNSTATED.to_owned())));
    let mut units = Placed::of(live.to_vec());
    let state = held_id(&held);
    let refused = stopped(&base, state, &mut units, &mut stepping(stride), |_| {
        (true, None)
    });
    let refusal = refused.unwrap_err();
    for unit in [&foreign, &unstated] {
        let named = format!("stop left the unit {unit} running: it states no ");
        assert_eq!(refusal.matches(&named).count(), 1, "{refusal}");
    }
    assert_eq!(units.listings, 2, "the refused units' listings");
}

struct Swapped {
    state: std::path::PathBuf,
    aside: std::path::PathBuf,
    record: Record,
    unit: String,
    launched: String,
    readings: u64,
    cycle: Option<std::fs::File>,
    bound: Option<Vec<u8>>,
    listings: u32,
    stopped: Vec<String>,
}

impl Swapped {
    fn read(&mut self) -> Option<u64> {
        self.readings += 1;
        match self.readings {
            1 => {
                self.cycle = Some(lifecycle(&self.state).expect("the start's lock"));
                self.record.write(&self.state);
                self.bound = std::fs::read(super::binding::mappings_path(&self.state)).ok();
            }
            2 => drop(self.cycle.take()),
            3 => {
                std::fs::rename(&self.state, &self.aside).unwrap();
                super::owner_tests::private(&self.state);
            }
            _ => {}
        }
        Some(self.readings * 20_000_000)
    }
}

struct Swapping<'s>(&'s std::cell::RefCell<Swapped>);

impl Units for Swapping<'_> {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        let mut start = self.0.borrow_mut();
        start.listings += 1;
        let live = start.bound.is_some() && start.stopped.is_empty();
        Ok(Vec::from_iter(live.then(|| Live {
            unit: start.unit.clone(),
            state: Some("active".to_owned()),
            named: true,
        })))
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        let mut start = self.0.borrow_mut();
        start.stopped.push(unit.to_owned());
        std::fs::remove_file(super::binding::mappings_path(&start.aside)).unwrap();
        Ok(Stopped::Ended)
    }

    fn launched_over(&mut self, _: &str, state: (u64, u64), _: u64) -> Result<(), String> {
        super::units::stated_over(&self.0.borrow().launched, state)
    }
}

#[test]
fn a_stop_reads_its_kind_in_the_directory_it_locked_where_another_takes_the_path_behind_the_lock() {
    use super::binding::mappings_path;
    use super::commands::{ebs_stop, stop_by};
    use super::inputs::Reader;
    use super::measure_steps_tests::made_host;
    let _quiet = super::binding::spawn_quiet();
    let host = super::binding::Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: stop's rows need the host's PID namespace");
        return;
    }
    let mut records = vec![("an ebs record with an ENI", Record::sample().with_eni())];
    if let Some(other) = Record::sample().of_another_kind() {
        records.push(("a record of another kind", other));
    }
    for (what, record) in records {
        let scratch = private_scratch();
        let (state, aside) = (scratch.path().join("state"), scratch.path().join("aside"));
        super::owner_tests::private(&state);
        let pair = Record::sample();
        let (instance, boot) = pair.pair();
        let rooted = made_host(scratch.path(), instance, boot);
        let vars = vars(&state);
        let var = |name: &str| vars.get(name).map(std::ffi::OsString::from);
        let base = Reader(&var).base().unwrap();
        if let Err(why) = ruled(&base, euid(), (0, &host)) {
            eprintln!("skipped: stop's rows need a caller the guard admits: {why}");
            return;
        }
        let start = std::cell::RefCell::new(Swapped {
            state: state.clone(),
            aside: aside.clone(),
            record,
            unit: super::units::unit_name(&base, 1),
            launched: super::units_tests::launched_at(held_id(&state)),
            readings: 0,
            cycle: None,
            bound: None,
            listings: 0,
            stopped: Vec::new(),
        });
        let reads = std::cell::Cell::new(0_u32);
        let factory = |given: super::binding::Binder, _: Option<&str>| {
            reads.set(reads.get() + 1);
            let dir = super::measure::Steps::state_dir(&given).to_owned();
            ebs_stop(&var, super::binding::Binder::new(rooted.clone(), dir))
        };
        let caller = (euid(), (0, &host));
        let mut clock = || start.borrow_mut().read();
        let exit = stop_by(&base, caller, &factory, &mut Swapping(&start), &mut clock);
        let start = start.into_inner();
        assert_eq!(
            start.readings, 3,
            "{what}: the path changed behind the lock"
        );
        assert_eq!(
            (exit, reads.get()),
            (2, 2),
            "{what}: the read under the lock"
        );
        assert_eq!((start.listings, start.stopped.len()), (0, 0), "{what}");
        let bound = start.bound.expect("the scripted start bound");
        let kept = std::fs::read(mappings_path(&aside)).ok();
        assert_eq!(kept, Some(bound), "{what}: the start's record");
        let taken = std::fs::read_dir(&state).unwrap().count();
        assert_eq!(taken, 0, "{what}: the directory that took the path");
    }
}

struct Measuring<'m> {
    attempt: &'m mut dyn FnMut(),
    listings: u32,
}

impl Units for Measuring<'_> {
    fn active(&mut self, _: &str, _: u64) -> Result<Vec<Live>, String> {
        self.listings += 1;
        if self.listings == 1 {
            (self.attempt)();
        }
        Ok(Vec::new())
    }

    fn stop(&mut self, unit: &str, _: u64) -> Result<Stopped, String> {
        panic!("a stop with no unit listed asked the stop of {unit}")
    }

    fn launched_over(&mut self, unit: &str, _: (u64, u64), _: u64) -> Result<(), String> {
        panic!("a stop with no unit listed read the launch of {unit}")
    }
}

#[test]
fn a_stop_s_release_takes_no_binding_that_a_measure_made_beside_it() {
    use super::binding::{Binder, mappings_path};
    use super::commands::{BUSY, released};
    use super::measure::admitted_alone;
    use super::measure_steps_tests::made_host;
    let _quiet = super::binding::spawn_quiet();
    for row in [
        "at the stop's listing",
        "ahead of the stop",
        "in its tenure",
    ] {
        let scratch = Scratch::new();
        let state = scratch.path().join("state");
        super::owner_tests::private(&state);
        let sample = Record::sample();
        let (instance, boot) = sample.pair();
        let rooted = made_host(scratch.path(), instance, boot);
        let base = base(&state);
        let serial = sample_serial();
        let identity = super::record::identity(&base, &serial, "nvme1n1");
        let held_state = scratch.held_at(&state);
        state::publish(&held_state, super::record::IDENTITY, identity.as_bytes()).unwrap();
        let record = || std::fs::read(mappings_path(&state)).ok();
        let (bound, refused) = (std::cell::RefCell::new(None), std::cell::RefCell::new(None));
        let held: std::cell::RefCell<Option<std::fs::File>> = std::cell::RefCell::new(None);
        let mut measure = || {
            let probed = |_: &OwnerLock| {
                Ok(Device {
                    serial: serial.clone(),
                    namespace: "nvme1n1".to_owned(),
                    size: base.bytes + 4096,
                    step: Binding::Bind,
                    bound: None,
                    resolved: None,
                    boot: boot.to_owned(),
                })
            };
            match admitted_alone(&base, euid(), probed) {
                Ok((cycle, admitted)) => {
                    drop(admitted);
                    sample.write(&state);
                    bound.replace(record());
                    held.replace(Some(cycle));
                }
                Err(why) => drop(refused.replace(Some(why))),
            }
        };
        let steps = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let binder = Binder::new(rooted.clone(), state.clone());
        let told = Told(binder, Ok(None), steps.clone(), Seams::default());
        let mut settling = stepping(20_000_000);
        let release = |serial: &str, limit: u64| {
            released(&told, serial, None, (&mut settling, limit), base.limit_s)
        };
        let stop = |units: &mut Measuring<'_>| {
            stop_run(
                &base,
                &directory_held(&state),
                units,
                &mut stepping(20_000_000),
                || Ok(release),
                (Some(boot), false),
            )
        };
        let released = || {
            let steps = steps.borrow();
            steps
                .iter()
                .filter(|step| step.starts_with("release"))
                .count()
        };
        let busy = format!("KESTRIKE_CELL_STATE: {BUSY}");
        let mut idle = || {};
        match row {
            "at the stop's listing" => {
                let mut units = Measuring {
                    attempt: &mut measure,
                    listings: 0,
                };
                let exit = stop(&mut units);
                assert_eq!((exit, units.listings, released()), (1, 1, 0), "{row}");
                assert_eq!(refused.take(), Some(busy), "{row}: under the stop's lock");
                assert_eq!(
                    (bound.take(), record()),
                    (None, None),
                    "{row}: no record made"
                );
                measure();
                let made = bound.take().expect("a measure behind the stop binds");
                assert_eq!(record(), Some(made), "{row}: the measure's record");
            }
            "ahead of the stop" => {
                measure();
                let made = bound.take().expect("a measure with the lock free binds");
                let mut units = Measuring {
                    attempt: &mut idle,
                    listings: 0,
                };
                let exit = stop(&mut units);
                assert_eq!((exit, units.listings, released()), (1, 0, 0), "{row}");
                assert_eq!(record(), Some(made), "{row}: the measure's record");
                assert!(steps.borrow().is_empty(), "{row}: {:?}", steps.borrow());
            }
            _ => {
                measure();
                let made = bound.take().expect("a measure with the lock free binds");
                let tenure = OwnerLock::acquire(&state).expect("the tenure's owner lock");
                drop(held.take());
                let mut units = Measuring {
                    attempt: &mut idle,
                    listings: 0,
                };
                let exit = stop(&mut units);
                assert_eq!((exit, units.listings, released()), (1, 1, 0), "{row}");
                assert_eq!(record(), Some(made), "{row}: the measure's record");
                drop(tenure);
            }
        }
        let second = lifecycle(&state).map(drop).map_err(|error| error.kind());
        let kept = held.borrow().is_some();
        let locked = second == Err(std::io::ErrorKind::WouldBlock);
        assert_eq!(locked, kept, "{row}: the measure's lifecycle lock");
    }
}

#[test]
fn a_cell_whose_root_names_another_directory_writes_its_records_into_the_state_directory_it_holds()
{
    let cell = Cell::beside(Opened::Cold);
    let root = cell.dir().parent().unwrap().to_owned();
    let held = super::device_tests::beside_a_substitute(&root, Path::new("state"), || {
        state::publish(&cell.held(), "cell-pattern", b"made\n").unwrap();
        std::fs::write(cell.held_at(&cell.dir().join("aside")), b"made").unwrap();
    });
    for name in ["cell-pattern", "aside"] {
        assert!(held.contains(&name.into()), "{name}: {held:?}");
    }
}

#[test]
fn fill_and_check_refuse_a_gated_successor_as_an_unsupported_input_ahead_of_any_connect() {
    use super::exercise::{composed, opening, successor_pattern};
    use super::ledger::Ledger;
    use super::rules::{Answer, Arm, Case, Composition, OPENED_WARM, Peer};
    let (mut cell, mut mem) = gated_cell(Opened::Warm);
    gated_noted(&cell, &gated_start(&cell, true));
    cell.pattern_published();
    let (base, header) = (cell.exercise.base.clone(), cell.exercise.header());
    gated_former(&mut cell);
    let peered = cell.exercise.peer.clone();
    mem.held.insert(0, 1);

    let (theirs, acknowledged) = peer(&cell.exercise).unwrap().unwrap();
    assert_eq!(
        (theirs.composition, theirs.open, theirs.session),
        (
            Composition::Cache { named: None },
            Opened::Warm,
            Some(FORMER)
        )
    );
    let fills: Vec<_> = (acknowledged.lines.iter())
        .map(|line| (line.op, line.key, line.version, line.session))
        .collect();
    assert_eq!(
        fills,
        [(Op::Fill, 0, 1, FORMER)],
        "the former's one acknowledged fill"
    );
    let (parsed, _) = opening(cell.dir(), 1, &base).unwrap().unwrap();
    let judged = composed(cell.dir(), 1, parsed, &base, (SEED, KEYS)).unwrap();
    let former = Peer {
        open: &theirs,
        ledger: &acknowledged,
        base: 1,
    };
    let (own, _) = cell.exercise.loaded().unwrap();
    let above = successor_pattern(own, &judged, Some(former)).unwrap();
    let unfilled = Ledger {
        header,
        lines: Vec::new(),
    };
    let mut answers = vec![Answer::Miss; KEYS as usize];
    answers[0] = Answer::hit(&above, 0, 1, &above.content(0, 1), None);
    let credited = Case {
        pattern: &above,
        ledger: &unfilled,
        open: &judged,
        clean: false,
        answers: &answers,
        event: Event::Successor,
        peer: Some(former),
        boundary: None,
    };
    assert_eq!(
        credited.verdict_under(Arm::Control),
        Ok(None),
        "rule 1 takes the hit at the former's version"
    );

    for arm in [Arm::Control, Arm::Event] {
        cell.exercise.arm = arm;
        let before = tree(cell.dir());
        let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
        assert_eq!(
            (exit, out.as_str(), mem.asked),
            (2, "", 0),
            "{arm:?}: check"
        );
        assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "{arm:?}: fill");
        assert_eq!(
            (cell.connects.get(), tree(cell.dir())),
            (0, before),
            "{arm:?}"
        );
    }
    let refusal = "KESTRIKE_CELL_EVENT: unsupported: successor under the gated owner";
    let unmarked = "KESTRIKE_CELL_BOUNDARY: unset: a successor under the gated owner is judged by its \
                    takeover boundary";
    let workload = cell.exercise.snapshot().unwrap();
    assert_eq!(
        last_open(&cell.exercise, &workload),
        Err(unmarked.to_owned())
    );
    let usage: Vec<&str> = super::exercise::USAGE.split_whitespace().collect();
    let stated = format!(
        "a successor's event arm reads check:6 wherever its check reaches rule 6 with no takeover \
         boundary; the gated start and the gated owner take no successor and exit 2 with `{refusal}`, the \
         gated start ahead of its launch and the gated owner ahead of its tenure record and every custody \
         step; fill and check behind a gated open record take a successor with the peer and the takeover \
         boundary, and exit 2 ahead of any connect where the boundary is unset, with `{unmarked}`"
    );
    assert!(usage.join(" ").contains(&stated), "the usage's peer lines");

    let mut fixture = Cell::beside(Opened::Warm);
    fixture.exercise.event = Event::Successor;
    fixture.exercise.peer = peered;
    let read = last_open(&fixture.exercise, &workload).map(|(last, open)| (last, open.composition));
    assert_eq!(
        read,
        Ok((1, Composition::Fixture)),
        "the fixture owner's successor"
    );

    cell.exercise.peer = None;
    for event in [Event::Replace, Event::Return, Event::Cut, Event::Plain] {
        cell.exercise.event = event;
        let read =
            last_open(&cell.exercise, &workload).map(|(last, open)| (last, open.composition));
        assert_eq!(
            read,
            Ok((1, Composition::Cache { named: Some(true) })),
            "{event:?}: the gated owner takes an event that carries no peer"
        );
    }
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");
    let result = tagged(&out, "RESULT").unwrap();
    assert_eq!(
        (&result["ok"], &result["reason_code"]),
        (&Value::Bool(true), &Value::from(OPENED_WARM)),
        "with no event the hit takes version 1: {out}"
    );
    assert_eq!(mem.asked, KEYS as usize, "check reads each key");

    mem.held.insert(0, 99);
    let (exit, out) = cell.check(&seen("b1", true), Some(&mut mem));
    assert_eq!(exit, 0, "{out}");
    let result = tagged(&out, "RESULT").unwrap();
    assert_eq!(
        (&result["ok"], &result["reason_code"]),
        (&Value::Bool(false), &Value::from("check:1")),
        "bytes of no issued version stay a hit of version 0: {out}"
    );
}

#[test]
fn fill_and_check_refuse_a_gated_successor_behind_each_gated_open_with_and_without_its_start_s_record()
 {
    use super::boundary::UNMARKED;
    use super::rules::Arm;
    for open in [Opened::Warm, Opened::Cold, Opened::Refused] {
        for noted in [false, true] {
            let (mut cell, mut mem) = gated_cell(open);
            if noted {
                gated_noted(&cell, &gated_start(&cell, true));
            }
            gated_former(&mut cell);
            let gated = cell.dir().join(record_name("gated", 1));
            assert_eq!(gated.exists(), noted, "{open:?}");
            let workload = cell.exercise.snapshot().unwrap();
            for arm in [Arm::Control, Arm::Event] {
                let row = format!("{open:?}, the gated start's record: {noted}, {arm:?}");
                cell.exercise.arm = arm;
                assert_eq!(
                    last_open(&cell.exercise, &workload),
                    Err(UNMARKED.to_owned()),
                    "{row}"
                );
                let before = tree(cell.dir());
                let (probes, connects) = (std::cell::Cell::new(0), std::cell::Cell::new(0));
                let listening = |_: &Path| -> Result<bool, String> {
                    probes.set(probes.get() + 1);
                    Ok(true)
                };
                let owner = &mut mem;
                let connect = |_: &Exercise, _: &Pattern, _: &Opening| {
                    connects.set(connects.get() + 1);
                    Ok::<_, String>(owner)
                };
                let (mut out, mut clock) = (Vec::new(), || Some(3_000_000));
                let seen = seen("b1", true);
                let seams = (listening, connect);
                let exit = checked(&cell.exercise, &seen, seams, &mut clock, &mut out, None);
                assert_eq!(
                    (exit, out.as_slice(), probes.get(), connects.get()),
                    (2, &b""[..], 0, 0),
                    "{row}: check"
                );
                assert_eq!((cell.fill(&mut mem), mem.asked), (2, 0), "{row}: fill");
                assert_eq!(
                    (cell.connects.get(), tree(cell.dir())),
                    (0, before),
                    "{row}"
                );
            }
        }
    }
}

fn gated_former(cell: &mut Cell) {
    use super::exercise::composing;
    use super::rules::{Composition, OPENED_WARM};
    let header = cell.exercise.header();
    succeeding(cell, &header, &[]);
    let (open, ledger) = cell.exercise.peer.clone().unwrap();
    let former = OpenRecord {
        reason_code: OPENED_WARM.to_owned(),
        owner_file: false,
        generation: Some(FORMER >> 32),
        session: Some(FORMER),
        ..opened(Opened::Warm)
    };
    let words = composing(Composition::Cache { named: None });
    let line = open_record(&cell.exercise.base, 1, &former);
    drop(words);
    let peer_dir = cell.held_at(open.parent().unwrap());
    state::publish(&peer_dir, "open", line.as_bytes()).unwrap();
    let (_, mut book) = Book::open(ledger.parent().unwrap(), &header)
        .unwrap()
        .unwrap();
    book.append(Op::Fill, 0, 1, FORMER).unwrap();
}

#[test]
fn judged_under_refuses_a_gated_scene_with_the_event_successor_or_a_peer_ahead_of_any_request() {
    use super::exercise::{
        GATED_SUCCESSOR, Scene, composed, judged_under, opening, successor_pattern,
    };
    use super::rules::{Arm, Composition, OPENED_WARM, Peer};
    let (mut cell, mut mem) = gated_cell(Opened::Warm);
    gated_noted(&cell, &gated_start(&cell, true));
    gated_former(&mut cell);
    mem.held.insert(0, 1);
    let (base, header) = (cell.exercise.base.clone(), cell.exercise.header());
    let (theirs, acknowledged) = peer(&cell.exercise).unwrap().unwrap();
    let (parsed, _) = opening(cell.dir(), 1, &base).unwrap().unwrap();
    let unread = parsed.clone();
    assert!(unread.unread(), "{unread:?}");
    let open = composed(cell.dir(), 1, parsed, &base, (SEED, KEYS)).unwrap();
    assert_eq!(open.composition, Composition::Cache { named: Some(true) });
    let former = Peer {
        open: &theirs,
        ledger: &acknowledged,
        base: 1,
    };
    let (own, _) = cell.exercise.loaded().unwrap();
    let above = successor_pattern(own.clone(), &open, Some(former)).unwrap();
    drop(Book::create(cell.dir(), &header).unwrap());
    let before = tree(cell.dir());
    type Shape<'p> = (Event, Option<Peer<'p>>, Arm);
    let judge = |pattern: &Pattern, open: &Opening, shape: Shape<'_>, mem: &mut Mem| {
        let (event, peer, arm) = shape;
        let (ledger, mut book) = Book::open(cell.dir(), &header).unwrap().unwrap();
        assert!(ledger.lines.is_empty(), "the local ledger holds no fill");
        let scene = Scene {
            pattern,
            open,
            clean: false,
            event,
            peer,
            start_us: None,
        };
        let mut call = mem;
        let mut clock = || Some(3_000_000);
        judged_under(
            &scene,
            None,
            (ledger, &mut book),
            Some(&mut call),
            &mut clock,
            arm,
        )
    };
    for arm in [Arm::Control, Arm::Event] {
        for (event, peer) in [
            (Event::Successor, Some(former)),
            (Event::Successor, None),
            (Event::Plain, Some(former)),
        ] {
            for judged in [&open, &unread] {
                let row = format!("{arm:?}, {event:?}, {peer:?}, {:?}", judged.composition);
                let refusal = match (event, peer) {
                    (Event::Successor, Some(_)) => super::boundary::UNMARKED,
                    _ => GATED_SUCCESSOR,
                };
                assert_eq!(
                    judge(&above, judged, (event, peer, arm), &mut mem),
                    Err(refusal.to_owned()),
                    "{row}"
                );
                assert_eq!((mem.asked, tree(cell.dir())), (0, before.clone()), "{row}");
            }
        }
    }
    let plain = (Event::Plain, None, Arm::Control);
    let (result, missed, _) = judge(&own, &open, plain, &mut mem).unwrap();
    assert_eq!(
        (&result["ok"], &result["reason_code"], missed),
        (&Value::Bool(true), &Value::from(OPENED_WARM), 0),
        "with no event and no peer the same owner is judged: {result}"
    );
    assert_eq!(mem.asked, KEYS as usize, "the judge reads each key");
    mem.held.insert(0, 99);
    let (result, ..) = judge(&own, &open, plain, &mut mem).unwrap();
    assert_eq!(
        (&result["ok"], &result["reason_code"]),
        (&Value::Bool(false), &Value::from("check:1")),
        "bytes of no issued version stay a hit of version 0: {result}"
    );
}

const WINDOW_ORIGIN_US: u64 = 5_000;
const WINDOW_END_US: u64 = WINDOW_ORIGIN_US + 1_000_000;

type Strained<'a> = super::owner_tests::Tight<'a, { super::owner_tests::WARM_STEPS - 1 }>;

type WindowedOpen<'s, 'a> = (
    OpenRecord,
    Option<super::owner::Tenure<'s, 'a, super::cap::Capped<crate::storage::device::sim::SimDisk>>>,
    usize,
);

fn window_readings(taken: usize, last: Option<u64>) -> Vec<Option<u64>> {
    let under = Some(WINDOW_ORIGIN_US + 1);
    let mut readings = vec![Some(WINDOW_ORIGIN_US)];
    readings.extend(std::iter::repeat_n(under, taken));
    readings.push(last);
    readings
}

/// The first reading starts the one-second window. The third tuple element counts clock calls. The clock panics if a call exhausts the script by requesting reading `readings.len() + 1`.
fn opened_in_window<'s, 'a>(
    rig: &mut Strained<'a>,
    dir: &Path,
    storages: &'s super::owner::Storages,
    readings: &[Option<u64>],
) -> WindowedOpen<'s, 'a> {
    let (opened, _) = opened_with_stop(rig, dir, storages, readings, (1, None));
    opened
}

fn opened_with_stop<'s, 'a>(
    rig: &mut Strained<'a>,
    dir: &Path,
    storages: &'s super::owner::Storages,
    readings: &[Option<u64>],
    (limit_s, stop_at): (u64, Option<usize>),
) -> (WindowedOpen<'s, 'a>, usize) {
    let asks = std::cell::Cell::new(0);
    let stop_asked = || {
        asks.set(asks.get() + 1);
        stop_at.is_some_and(|at| asks.get() >= at)
    };
    let mut calls = 0;
    let mut clock = || {
        calls += 1;
        let scripted = readings.get(calls - 1);
        *scripted.expect("a clock call behind the last scripted reading")
    };
    let mut windowed = super::commands::Windowed::of(&mut clock, limit_s, &stop_asked);
    let shape = super::owner_tests::shape();
    let (record, tenure) = super::owner::open(rig, dir, &shape, storages, &mut windowed);
    ((record, tenure, calls), asks.get())
}

#[test]
fn an_exercise_open_whose_warm_load_outlasts_the_rig_s_patience_inside_its_window_reads_warm() {
    use super::owner::{Storages, open, stop};
    use super::owner_tests::{WARM_STEPS, shape, stopped_clean};
    let arena = shape().arena(crate::storage::test_platform::TestPlatform::heap(4096));
    let patient = Scratch::new();
    let mut rig = Strained::over(stopped_clean(&arena, patient.path()));
    let storages = Storages::default();
    let closure = &mut || Ok(());
    let (record, tenure) = open(&mut rig, patient.path(), &shape(), &storages, closure);
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.fallback),
        (Opened::Cold, "Bootstrapping", true),
        "premise: the rig's patience ends this load's wait: {record:?}"
    );
    stop(&mut rig, tenure.unwrap()).unwrap();

    for last in [WINDOW_ORIGIN_US + 1, WINDOW_END_US - 1] {
        let scratch = Scratch::new();
        let mut rig = Strained::over(stopped_clean(&arena, scratch.path()));
        let storages = Storages::default();
        let readings = window_readings(WARM_STEPS - 1, Some(last));
        let (record, tenure, calls) =
            opened_in_window(&mut rig, scratch.path(), &storages, &readings);
        assert_eq!(
            (record.open, record.reason_code.as_str(), record.fallback),
            (Opened::Warm, "Open", false),
            "{last} {record:?}"
        );
        assert_eq!((rig.steps, calls), (WARM_STEPS, 1 + WARM_STEPS), "{last}");
        stop(&mut rig, tenure.unwrap()).unwrap();
    }
    let scratch = Scratch::new();
    let mut rig = Strained::over(stopped_clean(&arena, scratch.path()));
    let storages = Storages::default();
    let readings = window_readings(WARM_STEPS - 1, Some(WINDOW_END_US));
    let longer = (2, None);
    let ((record, tenure, _), _) =
        opened_with_stop(&mut rig, scratch.path(), &storages, &readings, longer);
    assert_eq!(
        (record.open, rig.steps),
        (Opened::Warm, WARM_STEPS),
        "a limit of two seconds covers the reading that ends a limit of one: {record:?}"
    );
    stop(&mut rig, tenure.unwrap()).unwrap();
    let source = include_str!("commands.rs");
    let tenure = &source[source.find("\nfn tenure(").unwrap()..];
    let tenure = &tenure[..tenure.find("\n}\n").unwrap()];
    let order = [
        "let mut clock = clock_us;",
        "let mut windowed = Windowed::of(&mut clock, base.limit_s, hand.stop_asked);",
        "let (record, tenure) = open(&mut rig, dir, shape, &storages, &mut windowed);",
    ];
    let places = order.map(|step| tenure.find(step).expect(step));
    assert!(places.is_sorted(), "{places:?}");
    let opens = tenure.matches("open(&mut rig, ").count();
    assert_eq!(opens, 1, "the tenure's one open takes these hooks");
}

#[test]
fn an_exercise_open_whose_window_ends_in_its_warm_wait_falls_back_cold_as_bootstrapping() {
    use super::owner::{Storages, stop};
    use super::owner_tests::{Seen, WARM_STEPS, shape, stopped_clean};
    let arena = shape().arena(crate::storage::test_platform::TestPlatform::heap(4096));
    let loading = [Seen::Latch, Seen::Poll { loading: true }];
    let usage: Vec<&str> = super::exercise::USAGE.split_whitespace().collect();
    let usage = usage.join(" ");
    for turn in [1, 2, WARM_STEPS] {
        for at in [WINDOW_END_US, WINDOW_END_US + 1] {
            let row = format!("turn {turn} at {at}");
            let scratch = Scratch::new();
            let mut rig = Strained::over(stopped_clean(&arena, scratch.path()));
            let storages = Storages::default();
            let readings = window_readings(turn - 1, Some(at));
            let (record, tenure, calls) =
                opened_in_window(&mut rig, scratch.path(), &storages, &readings);
            assert_eq!(
                (record.open, record.reason_code.as_str(), record.fallback),
                (Opened::Cold, "Bootstrapping", true),
                "{row} {record:?}"
            );
            assert_eq!(calls, 1 + turn, "{row}: the fallback reads no clock");
            let seen = rig.seen.take();
            let polls = 2 * (turn - 1);
            assert_eq!(seen[..polls], loading.repeat(turn - 1), "{row}");
            assert_eq!(seen[polls], Seen::Latch, "{row}");
            assert_ne!(seen[polls + 1], loading[1], "{row}");
            let tenure = tenure.unwrap_or_else(|| panic!("{row}: no tenure: {record:?}"));
            assert_eq!(record.session, Some(tenure.volume().session()), "{row}");
            let owner = state::read(scratch.path(), state::OWNER).unwrap();
            assert_eq!(owner, None, "{row}: the fallback retires the owner file");
            stop(&mut rig, tenure).unwrap();
            let code = &record.reason_code;
            let said = format!("attaches cold as the fallback with the reason {code}.");
            assert_eq!(usage.matches(&said).count(), 1, "{said}");
        }
    }
    for turn in [1, WARM_STEPS] {
        let row = format!("a refused stop behind the window's end at turn {turn}");
        let scratch = Scratch::new();
        let mut rig = Strained::over(stopped_clean(&arena, scratch.path()));
        let stops = rig.sim.stops;
        rig.sim.stop_refuses = true;
        let storages = Storages::default();
        let readings = window_readings(turn - 1, Some(WINDOW_END_US));
        let (record, tenure, calls) =
            opened_in_window(&mut rig, scratch.path(), &storages, &readings);
        assert!(tenure.is_none(), "{row}");
        assert_eq!(
            (record.open, record.reason_code.as_str(), record.fallback),
            (Opened::Refused, "Bootstrapping", false),
            "{row} {record:?}"
        );
        assert_eq!(record.stop.as_deref(), Some("stop-driver"), "{row}");
        assert_eq!(calls, 1 + turn, "{row}");
        let drivers = (rig.sim.attached(), rig.sim.stops - stops);
        assert_eq!(drivers, (false, 1), "{row}: no second attach");
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert!(owner.is_some(), "{row}: the owner file stands");
        let code = &record.reason_code;
        let said = format!(
            "reads refused with the reason {code} beside the failed stop step, and the owner file stands."
        );
        assert_eq!(usage.matches(&said).count(), 1, "{said}");
    }
}

#[test]
fn a_missing_reading_in_an_exercise_open_s_warm_wait_refuses_the_open_behind_the_warm_volume_s_shut()
 {
    use super::owner::{Cut, Storages, stop};
    use super::owner_tests::{Seen, WARM_STEPS, shape, stopped_clean};
    let arena = shape().arena(crate::storage::test_platform::TestPlatform::heap(4096));
    let loading = [Seen::Latch, Seen::Poll { loading: true }];
    let usage: Vec<&str> = super::exercise::USAGE.split_whitespace().collect();
    let usage = usage.join(" ");
    let unknown = [vec![None], vec![Some(u64::MAX)]];
    let turns = [1, 2, WARM_STEPS].map(|turn| (turn, window_readings(turn - 1, None)));
    let rows = unknown.into_iter().map(|readings| (1, readings));
    for (turn, readings) in rows.chain(turns) {
        for refused_stop in [false, true] {
            let row = format!("turn {turn}, {readings:?}, stop refused {refused_stop}");
            let scratch = Scratch::new();
            let mut rig = Strained::over(stopped_clean(&arena, scratch.path()));
            rig.sim.stop_refuses = refused_stop;
            let storages = Storages::default();
            let (record, tenure, calls) =
                opened_in_window(&mut rig, scratch.path(), &storages, &readings);
            assert!(tenure.is_none(), "{row}");
            assert_eq!(
                (record.open, record.reason_code.as_str(), record.fallback),
                (Opened::Refused, "warm-wait", false),
                "{row} {record:?}"
            );
            assert_eq!(record.cut, Some(Cut::new("clock")), "{row}");
            let stop_step = refused_stop.then_some("stop-driver");
            assert_eq!(record.stop.as_deref(), stop_step, "{row}");
            assert_eq!(calls, readings.len(), "{row}: no later reading");
            assert!(!rig.sim.attached(), "{row}: the warm volume's driver");
            let seen = rig.seen.take();
            let polls = 2 * (turn - 1);
            assert_eq!(seen[..polls], loading.repeat(turn - 1), "{row}");
            let later = seen[polls..].iter().any(|seen| loading.contains(seen));
            assert!(
                !later,
                "{row}: the cut stands ahead of its turn's latch read"
            );
            let owner = state::read(scratch.path(), state::OWNER).unwrap();
            assert!(owner.is_some(), "{row}: the owner file stands");
            let code = &record.reason_code;
            let said = format!("reads refused with the reason {code}, and the owner file stands.");
            assert_eq!(usage.matches(&said).count(), 1, "{said}");
            rig.sim.stop_refuses = false;
            let storages = Storages::default();
            let ample = window_readings(WARM_STEPS - 1, Some(WINDOW_ORIGIN_US + 1));
            let (record, tenure, _) = opened_in_window(&mut rig, scratch.path(), &storages, &ample);
            assert_eq!(record.open, Opened::Warm, "{row} {record:?}");
            stop(&mut rig, tenure.unwrap()).unwrap();
        }
    }
}

#[test]
fn a_stop_request_in_an_exercise_open_s_warm_wait_refuses_the_open_and_keeps_the_saved_state() {
    use super::owner::{Cut, Storages, stop};
    use super::owner_tests::{Seen, WARM_STEPS, shape, stopped_clean};
    let arena = shape().arena(crate::storage::test_platform::TestPlatform::heap(4096));
    let loading = [Seen::Latch, Seen::Poll { loading: true }];
    let asked = Some(Cut::new("stop-request"));
    let ample = window_readings(WARM_STEPS - 1, Some(WINDOW_ORIGIN_US + 1));
    for turn in [1, 2, WARM_STEPS] {
        let row = format!("a request read at turn {turn}");
        let scratch = Scratch::new();
        let mut rig = Strained::over(stopped_clean(&arena, scratch.path()));
        let stops = rig.sim.stops;
        let storages = Storages::default();
        let ((record, tenure, calls), asks) =
            opened_with_stop(&mut rig, scratch.path(), &storages, &ample, (1, Some(turn)));
        assert!(tenure.is_none(), "{row}");
        assert_eq!(
            (record.open, record.reason_code.as_str(), record.fallback),
            (Opened::Refused, "warm-wait", false),
            "{row} {record:?}"
        );
        assert_eq!(record.cut, asked, "{row}");
        assert_eq!(
            (calls, asks),
            (turn, turn),
            "{row}: that turn reads no clock"
        );
        let drivers = (rig.sim.attached(), rig.sim.stops - stops);
        assert_eq!(drivers, (false, 1), "{row}: the warm driver alone, stopped");
        let seen = rig.seen.take();
        let polls = 2 * (turn - 1);
        assert_eq!(seen[..polls], loading.repeat(turn - 1), "{row}");
        let later = seen[polls..].iter().any(|seen| loading.contains(seen));
        assert!(!later, "{row}: no poll behind the request");
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert!(owner.is_some(), "{row}: the owner file stands");
        let storages = Storages::default();
        let (record, tenure, _) = opened_in_window(&mut rig, scratch.path(), &storages, &ample);
        assert_eq!(record.open, Opened::Warm, "{row} {record:?}");
        stop(&mut rig, tenure.unwrap()).unwrap();
    }
    for turn in [1, WARM_STEPS] {
        let row = format!("a request read behind the window's end at turn {turn}");
        let scratch = Scratch::new();
        let mut rig = Strained::over(stopped_clean(&arena, scratch.path()));
        let stops = rig.sim.stops;
        let storages = Storages::default();
        let readings = window_readings(turn - 1, Some(WINDOW_END_US));
        let stop_at = (1, Some(turn + 1));
        let ((record, tenure, calls), asks) =
            opened_with_stop(&mut rig, scratch.path(), &storages, &readings, stop_at);
        assert!(tenure.is_none(), "{row}");
        assert_eq!(
            (record.open, record.reason_code.as_str(), record.fallback),
            (Opened::Refused, "attach", false),
            "{row} {record:?}"
        );
        assert_eq!(record.cut, asked, "{row}");
        assert_eq!((calls, asks), (1 + turn, turn + 1), "{row}");
        let drivers = (rig.sim.attached(), rig.sim.stops - stops);
        assert_eq!(drivers, (false, 1), "{row}: no cold attach");
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert!(owner.is_some(), "{row}: the owner file stands");
        let storages = Storages::default();
        let (record, tenure, _) = opened_in_window(&mut rig, scratch.path(), &storages, &ample);
        assert_eq!(record.open, Opened::Warm, "{row} {record:?}");
        stop(&mut rig, tenure.unwrap()).unwrap();
    }
    let usage: Vec<&str> = super::exercise::USAGE.split_whitespace().collect();
    let usage = usage.join(" ");
    let said = "starts no attach and reads refused, with the reason warm-wait in the wait and attach ahead of the fallback, and keeps the owner file.";
    assert_eq!(usage.matches(said).count(), 1, "{said}");
}

mod refused;
mod replaced;
mod takeover;

/// The three lines are written out here by hand, for the run `made-run-1` and cycle 4 of the base.
#[test]
fn an_owner_s_failed_end_record_states_the_cause_its_tenure_hands_and_every_other_end_reads_as_before()
 {
    use super::commands::Parted;
    let _quiet = super::binding::spawn_quiet();
    let scratch = Scratch::new();
    let (dir, base) = (scratch.path(), base(scratch.path()));
    let end = |ordinal: u64| state::read(dir, &record_name("end", ordinal)).unwrap();
    let failed = |ordinal: u64| {
        format!(
            "{{\"cycle\":4,\"form\":1,\"ordinal\":{ordinal},\"run\":\"made-run-1\",\"status\":1}}\n"
        )
    };
    let lost = "Exit::Rerun(ControllerEvent): DeviceRequest";
    let parted = |clean: bool, cause: &str| Parted {
        clean,
        cause: Some(cause.to_owned()),
    };
    started(&scratch.held_at(dir), 1);
    assert_eq!(owned(&base, 1, |_| parted(false, lost)), 1);
    let caused = concat!(
        "{\"cause\":\"Exit::Rerun(ControllerEvent): DeviceRequest\",\"cycle\":4,\"form\":1,\"ordinal\":1,",
        "\"run\":\"made-run-1\",\"status\":1}\n"
    );
    assert_eq!(end(1).as_deref(), Some(caused));
    assert_eq!(end_status(dir, 1, &base), Ok(Some(1)));

    started(&scratch.held_at(dir), 2);
    assert_eq!(owned(&base, 2, |_| false), 1);
    assert_eq!(end(2), Some(failed(2)), "a tenure that hands no cause");

    started(&scratch.held_at(dir), 3);
    assert_eq!(owned(&base, 3, |_| parted(false, &"c".repeat(257))), 1);
    assert_eq!(end(3), Some(failed(3)), "a cause above the record's bound");

    started(&scratch.held_at(dir), 4);
    assert_eq!(owned(&base, 4, |_| parted(false, "")), 1);
    assert_eq!(end(4), Some(failed(4)), "an empty cause");

    started(&scratch.held_at(dir), 5);
    let open = open_record(&base, 5, &opened(Opened::Warm));
    let exit = owned(&base, 5, |lock| {
        let held = scratch.held_at(dir);
        state::publish(&held, &record_name("open", 5), open.as_bytes()).unwrap();
        drop(lock);
        parted(true, lost)
    });
    let clean = "{\"cycle\":4,\"form\":1,\"ordinal\":5,\"run\":\"made-run-1\",\"status\":0}\n";
    assert_eq!(
        (exit, end(5).as_deref()),
        (0, Some(clean)),
        "a clean tenure states no cause"
    );
}
