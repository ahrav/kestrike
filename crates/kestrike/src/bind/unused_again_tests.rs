//! The unused-device check retries when it finds the device unused and the
//! uevent count changes between loop readings or a process reading returns
//! `Unanswered::Listing`, up to `UNUSED_TRIES` total attempts.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::rc::Rc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use super::binder::{BindError, BindRequest, Binder, EniRequest, SESSION_SPAN, mappings_path};
use super::binder_tests::{ALLOWLISTED, PEERS, new_binder, observed, untouched};
use super::eni::EniError;
use super::entering_task_tests::{Step as Read, played};
use super::fixture::{
    BDF, ENI, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, hold_ring, ring_info,
};
use super::identity::{IdentityError, LISTING_PAUSE, UNUSED_TRIES, listed, ring_label, walk_label};
use super::kind::DeviceRequest;
use super::metadata::Metadata;
use super::reading_label_tests::LABELS;
use super::replay_control::{Ahead, ahead_of};
use super::rings::thread_listing_tests::unpaired;
use super::walk::Unanswered;
use crate::failover::admission::{IoCause, MetadataFault};

const NAMESPACE: &str = "nvme1n1";
/// `SECOND_READING` fires before each try's second loop reading.
pub(super) const SECOND_READING: &str = "secondLoops";
/// `NEXT_TRY` fires before each retry.
pub(super) const NEXT_TRY: &str = "unusedAgain";
/// `RING_ROUND` fires before each round of a ring run.
const RING_ROUND: &str = "ringRound";
/// `WALK_ROUND` fires before each round of the descriptor walk.
pub(super) const WALK_ROUND: &str = "walkRound";
/// A reading returns `Unanswered::Listing` after `ROUNDS` rounds that each
/// listed a new process.
pub(super) const ROUNDS: u32 = 16;
const STOCK: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";
const PASSTHRU: &str = "sys/kernel/config/nvmet/subsystems/nqn.2026-11.test:passthru/passthru";
const BACKSTORE: &str = "sys/kernel/config/target/core/fileio_0/image";
const LUN: &str = "sys/kernel/config/usb_gadget/g1/functions/mass_storage.usb0/lun.0/file";
const NO_IOMMU_MODE: &str = "sys/module/vfio/parameters/enable_unsafe_noiommu_mode";

pub(super) type Step = (&'static str, Box<dyn FnOnce()>);
type Slot = Rc<RefCell<Option<Ahead>>>;

/// `scripted` registers the next action after the current action returns.
fn scripted(slot: &Slot, mut steps: VecDeque<Step>) {
    let Some((phase, act)) = steps.pop_front() else {
        return;
    };
    let next = Rc::clone(slot);
    let ahead = ahead_of(phase, move || {
        act();
        scripted(&next, steps);
    });
    *slot.borrow_mut() = Some(ahead);
}

fn send_uevents(fixture: &Fixture, sent: u64) {
    let counter = fixture.host.sys.join("kernel/uevent_seqnum");
    let text = fs::read_to_string(&counter).unwrap();
    let read: u64 = text.trim().parse().unwrap();
    fs::write(&counter, format!("{}\n", read + sent)).unwrap();
}

/// The extra [`SECOND_READING`] step lets the counter detect an attempt
/// beyond `UNUSED_TRIES`.
pub(super) fn second_readings(
    fixture: &Rc<Fixture>,
    moved: u32,
) -> (VecDeque<Step>, Rc<Cell<u32>>) {
    let read = Rc::new(Cell::new(0));
    let steps = (0..=UNUSED_TRIES).map(|_| {
        let (fixture, read) = (Rc::clone(fixture), Rc::clone(&read));
        let act = move || {
            read.set(read.get() + 1);
            if read.get() <= moved {
                send_uevents(&fixture, 1);
            }
        };
        (SECOND_READING, Box::new(act) as Box<dyn FnOnce()>)
    });
    (steps.collect(), read)
}

pub(super) fn under<T>(steps: VecDeque<Step>, body: impl FnOnce() -> T) -> T {
    let slot = Slot::default();
    scripted(&slot, steps);
    let answer = body();
    let pending = slot.borrow_mut().take();
    drop(pending);
    answer
}

type Claimed = Result<(File, Box<Path>), IdentityError>;

/// The pauses of one check: for each, the retries recorded when the check
/// called it and the span it asked for.
type Pauses = Vec<(usize, Duration)>;

fn paused(fixture: &Fixture, steps: VecDeque<Step>) -> (Vec<&'static str>, Pauses, Claimed) {
    paused_as(fixture, steps, true)
}

fn paused_as(
    fixture: &Fixture,
    steps: VecDeque<Step>,
    passed: bool,
) -> (Vec<&'static str>, Pauses, Claimed) {
    let (asked, pauses) = (RefCell::new(Vec::new()), RefCell::new(Pauses::new()));
    let pause = |span| {
        pauses.borrow_mut().push((asked.borrow().len(), span));
        passed
    };
    let check = || (fixture.host).check_unused_through(NAMESPACE, true, &asked, &pause);
    let answer = under(steps, check);
    (asked.take(), pauses.take(), answer)
}

fn claimed(fixture: &Fixture, steps: VecDeque<Step>) -> (u32, Claimed) {
    let (asked, pauses, answer) = paused(fixture, steps);
    assert_eq!(
        (
            asked.iter().filter(|cause| **cause != "loops").count(),
            pauses
        ),
        (0, Pauses::new()),
        "premise: each retry follows a moved uevent count, and none pauses"
    );
    (u32::try_from(asked.len()).unwrap(), answer)
}

/// `rounds` steps at `phase`. Each step adds one to `ran` and enters one
/// process that holds a scratch file open.
fn entering(
    fixture: &Rc<Fixture>,
    phase: &'static str,
    rounds: u32,
    ran: &Rc<Cell<u32>>,
) -> Vec<Step> {
    let step = |_| {
        let (fixture, ran) = (Rc::clone(fixture), Rc::clone(ran));
        let act = move || {
            ran.set(ran.get() + 1);
            fixture.open(5000 + ran.get(), &fixture.root.join("var/held"));
        };
        (phase, Box::new(act) as Box<dyn FnOnce()>)
    };
    (0..rounds).map(step).collect()
}

fn checked(fixture: &Fixture, steps: VecDeque<Step>) -> (u32, Result<(), IdentityError>) {
    let (asked, answer) = claimed(fixture, steps);
    (asked, answer.map(drop))
}

fn file_of(claim: &File) -> (u64, u64) {
    let opened = claim.metadata().unwrap();
    (opened.dev(), opened.ino())
}

fn in_use() -> IdentityError {
    IdentityError::InUse(NAMESPACE.to_owned())
}

#[test]
fn a_uevent_in_the_first_try_alone_is_retried_and_granted_as_a_check_with_no_uevent() {
    let fixture = Rc::new(Fixture::new(4096));
    let (again, still) = claimed(&fixture, VecDeque::new());
    let (claim, node) = still.expect("premise: the check with no uevent grants");
    let still = (again, file_of(&claim), node);
    drop(claim);
    let (steps, read) = second_readings(&fixture, 1);
    let (again, moved) = claimed(&fixture, steps);
    let (claim, node) = moved.expect("the try behind the moved one grants");
    assert_eq!(
        (still.0, again, read.get()),
        (0, 1, 2),
        "(retries with no uevent, retries with one, second loop readings with one)"
    );
    assert_eq!(
        (file_of(&claim), node),
        (still.1, still.2),
        "the claim and its node are those of the check with no uevent"
    );
}

#[test]
fn a_uevent_in_every_try_refuses_after_exactly_four_whole_tries() {
    let fixture = Rc::new(Fixture::new(4096));
    let (steps, read) = second_readings(&fixture, u32::MAX);
    assert_eq!(
        (checked(&fixture, steps), read.get()),
        ((3, Err(IdentityError::Unverifiable("loops"))), 4),
        "((retries, answer), second loop readings)"
    );
    let (steps, read) = second_readings(&fixture, 3);
    assert_eq!(
        (checked(&fixture, steps), read.get()),
        ((3, Ok(())), 4),
        "((retries, answer), second loop readings): the fourth try is still a try"
    );
}

#[derive(Debug, PartialEq)]
struct Bound {
    answer: Result<(), String>,
    asked: Vec<&'static str>,
    paused: Duration,
    untouched: bool,
    recorded: bool,
    driver: Option<String>,
}

fn bound(fixture: &Fixture, steps: VecDeque<Step>) -> Bound {
    bound_on(fixture, steps, |_| ())
}

fn bound_on(
    fixture: &Fixture,
    steps: VecDeque<Step>,
    prepare: impl FnOnce(&Binder<FakeKernel>),
) -> Bound {
    let binder = new_binder(fixture);
    prepare(&binder);
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(VOLUME)),
        eni: None,
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    let began = binder.kernel.clock.get();
    let (answer, _, _, asked) = under(steps, || binder.bind_listed(&request));
    let answer = answer.map(drop).map_err(|refusal| format!("{refusal:?}"));
    Bound {
        answer,
        asked,
        paused: binder.kernel.clock.get() - began,
        untouched: untouched(&binder),
        recorded: mappings_path(&fixture.state_dir()).exists(),
        driver: observed(fixture, BDF).0,
    }
}

fn refused(answer: BindError, asked: usize) -> Bound {
    Bound {
        answer: Err(format!("{answer:?}")),
        asked: vec!["loops"; asked],
        paused: Duration::ZERO,
        untouched: true,
        recorded: false,
        driver: Some("nvme".to_owned()),
    }
}

fn granted(asked: usize) -> Bound {
    Bound {
        answer: Ok(()),
        asked: vec!["loops"; asked],
        paused: Duration::ZERO,
        untouched: false,
        recorded: true,
        driver: Some("vfio-pci".to_owned()),
    }
}

type Start = fn(&Fixture);

#[test]
fn a_use_started_between_two_tries_refuses_the_bind_as_in_use() {
    let node = |fixture: &Fixture| fixture.host.dev.join(NAMESPACE);
    let uses: [(&str, Start, Option<IdentityError>); 4] = [
        ("no use", |_| (), None),
        (
            "a mount",
            |fixture| fixture.mounts(&format!("{STOCK}/dev/nvme1n1 /mnt xfs rw 0 0\n")),
            Some(in_use()),
        ),
        (
            "a loop device",
            |fixture| {
                fixture.loop_device("loop0", "/dev/nvme1n1");
                send_uevents(fixture, 1);
            },
            Some(in_use()),
        ),
        (
            "an open descriptor",
            |fixture| fixture.open(4242, &fixture.host.dev.join(NAMESPACE)),
            Some(in_use()),
        ),
    ];
    for ((name, start, refusal), second_check) in uses
        .into_iter()
        .flat_map(|row| [false, true].map(|second_check| (row.clone(), second_check)))
    {
        let fixture = Rc::new(Fixture::new(4096));
        assert!(node(&fixture).exists(), "premise: the namespace's node");
        let started = Rc::new(Cell::new(false));
        let (moved, used, flag) = (
            Rc::clone(&fixture),
            Rc::clone(&fixture),
            Rc::clone(&started),
        );
        let mut steps: VecDeque<Step> = VecDeque::new();
        if second_check {
            steps.push_back(("secondCapture", Box::new(|| ())));
        }
        steps.push_back((SECOND_READING, Box::new(move || send_uevents(&moved, 1))));
        steps.push_back((
            NEXT_TRY,
            Box::new(move || {
                start(&used);
                flag.set(true);
            }),
        ));
        let left = bound(&fixture, steps);
        let at = format!("{name}, in the bind's second check: {second_check}");
        assert!(started.get(), "premise: started between two tries: {at}");
        let expected = refusal.map_or_else(
            || granted(1),
            |refusal| refused(BindError::Identity(refusal), 1),
        );
        assert_eq!(left, expected, "{at}");
    }
}

#[test]
fn a_use_found_in_a_moved_try_is_in_use_with_no_retry() {
    let uses: [(&str, Start); 3] = [
        ("an open descriptor", |fixture| {
            fixture.open(4242, &fixture.host.dev.join(NAMESPACE));
        }),
        ("an open character node", |fixture| {
            let node = fixture.host.dev.join("ng1n1");
            fs::write(&node, "").unwrap();
            fixture.file("sys/class/nvme/nvme1/ng1n1/dev", "241:1\n");
            fixture.open(4242, &node);
        }),
        ("an enabled passthrough", |fixture| {
            fixture.file("dev/nvme1", "controller 1");
            fixture.file(&format!("{PASSTHRU}/device_path"), "/dev/nvme1\n");
            fixture.file(&format!("{PASSTHRU}/enable"), "1\n");
        }),
    ];
    for (name, start) in uses {
        let fixture = Rc::new(Fixture::new(4096));
        start(&fixture);
        let (steps, read) = second_readings(&fixture, u32::MAX);
        assert_eq!(
            (checked(&fixture, steps), read.get()),
            ((0, Err(in_use())), 1),
            "{name}: ((retries, answer), second loop readings)"
        );
    }
}

#[test]
fn every_other_loops_refusal_stands_after_one_try() {
    let counter = |fixture: &Fixture| fixture.host.sys.join("kernel/uevent_seqnum");
    let backing = "sys/block/loop0/loop/backing_file";
    type Plant = Box<dyn Fn(&Fixture)>;
    let at_the_second_reading: [(&str, Plant); 7] = [
        (
            "an absent counter",
            Box::new(move |fixture| fs::remove_file(counter(fixture)).unwrap()),
        ),
        (
            "a counter that is no number",
            Box::new(move |fixture| fs::write(counter(fixture), "many\n").unwrap()),
        ),
        (
            "an unreadable listing",
            Box::new(|fixture| {
                let block = fixture.host.sys.join("block");
                fs::rename(&block, block.with_extension("aside")).unwrap();
                fs::write(&block, "").unwrap();
            }),
        ),
        (
            "an unreadable backing file",
            Box::new(move |fixture| fs::create_dir_all(fixture.root.join(backing)).unwrap()),
        ),
        (
            "a deleted backing file",
            Box::new(move |fixture| fixture.file(backing, "/var/disk.img (deleted)\n")),
        ),
        (
            "a backing path that names no node",
            Box::new(move |fixture| fixture.file(backing, "/var/none\n")),
        ),
        (
            "a backing path that names a directory",
            Box::new(move |fixture| fixture.file(backing, "/var\n")),
        ),
    ];
    let under_a_mount = ["sys/kernel/uevent_seqnum", "sys/block/loop0/loop"].map(|covered| {
        let plant = move |fixture: &Fixture| {
            if !fixture.root.join(covered).exists() {
                fs::create_dir_all(fixture.root.join(covered)).unwrap();
            }
            fixture.mounts(&format!("{STOCK}tmpfs /{covered} tmpfs rw 0 0\n"));
        };
        (covered, Box::new(plant) as Plant)
    });
    let rows = (at_the_second_reading.into_iter().map(|row| (row, true)))
        .chain(under_a_mount.into_iter().map(|row| (row, false)));
    for ((name, plant), second) in rows {
        let fixture = Rc::new(Fixture::new(4096));
        fixture.file("var/disk.img", "");
        let retried = Rc::new(Cell::new(false));
        let flag = Rc::clone(&retried);
        let mut steps: VecDeque<Step> = VecDeque::new();
        if second {
            let planted = Rc::clone(&fixture);
            steps.push_back((SECOND_READING, Box::new(move || plant(&planted))));
        } else {
            plant(&fixture);
        }
        steps.push_back((NEXT_TRY, Box::new(move || flag.set(true))));
        assert_eq!(
            (checked(&fixture, steps), retried.get()),
            ((0, Err(IdentityError::Unverifiable("loops"))), false),
            "{name}: ((retries, answer), whether a second try began)"
        );
    }
}

#[test]
fn a_uevent_in_the_second_check_is_retried_and_its_last_moved_try_removes_the_record() {
    let bound_across = |moved: u32| {
        let fixture = Rc::new(Fixture::new(4096));
        let record = mappings_path(&fixture.state_dir());
        let recorded = Rc::new(Cell::new(false));
        let seen = Rc::clone(&recorded);
        let (readings, read) = second_readings(&fixture, moved);
        let mut steps: VecDeque<Step> = VecDeque::new();
        steps.push_back(("secondCapture", Box::new(move || seen.set(record.exists()))));
        steps.extend(readings);
        let left = bound(&fixture, steps);
        assert!(
            recorded.get(),
            "premise: the record stands when the second check begins"
        );
        (left, read.get())
    };
    assert_eq!(
        bound_across(1),
        (granted(1), 2),
        "(the bind, the second check's second loop readings)"
    );
    assert_eq!(
        bound_across(u32::MAX),
        (
            refused(BindError::Identity(IdentityError::Unverifiable("loops")), 3),
            4
        ),
        "(the bind, the second check's second loop readings)"
    );
}

#[test]
fn a_retried_check_whose_request_resolves_to_another_controller_refuses_as_changed() {
    fn serial(name: &str) -> String {
        format!("sys/class/nvme/{name}/serial")
    }
    type Refusal = fn() -> Option<BindError>;
    let changes: [(&str, Start, Refusal); 4] = [
        ("the uevent alone", |_| (), || None),
        (
            "a namespace whose size changed",
            |fixture| fixture.file("sys/class/nvme/nvme1/nvme1n1/size", "4096\n"),
            || Some(BindError::Changed),
        ),
        (
            "two controllers that exchanged their serials",
            |fixture| {
                let read = |name| fs::read_to_string(fixture.root.join(serial(name))).unwrap();
                let (boot, volume) = (read("nvme0"), read("nvme1"));
                fixture.file(&serial("nvme0"), &volume);
                fixture.file(&serial("nvme1"), &boot);
            },
            || Some(BindError::Changed),
        ),
        (
            "a serial that is a directory",
            |fixture| {
                let serial = fixture.root.join(serial("nvme0"));
                fs::remove_file(&serial).unwrap();
                fs::create_dir(&serial).unwrap();
            },
            || Some(BindError::Identity(IdentityError::Attribute("serial"))),
        ),
    ];
    let checks = [(false, false), (true, false), (false, true)];
    for ((name, change, refusal), (second_check, posture)) in changes
        .into_iter()
        .flat_map(|row| checks.map(|check| (row, check)))
    {
        let fixture = Rc::new(Fixture::new(4096));
        let (event, captured) = (Rc::clone(&fixture), Rc::new(Cell::new(false)));
        let flag = Rc::clone(&captured);
        let mut steps: VecDeque<Step> = VecDeque::new();
        steps.push_back((
            SECOND_READING,
            Box::new(move || {
                change(&event);
                if posture {
                    event.file(NO_IOMMU_MODE, "N\n");
                }
                send_uevents(&event, 1);
            }),
        ));
        let capture: Step = ("secondCapture", Box::new(move || flag.set(true)));
        if second_check {
            steps.push_front(capture);
        } else {
            steps.push_back(capture);
        }
        let refusal = refusal().or(posture.then_some(BindError::Posture));
        let captures = second_check || refusal.is_none();
        let expected = refusal.map_or_else(|| granted(1), |refusal| refused(refusal, 1));
        assert_eq!(
            (bound(&fixture, steps), captured.get()),
            (expected, captures),
            "{name}, beside the uevent of a retried check, in the bind's second check: \
             {second_check}, with a posture that refuses from the same step: {posture}: (the \
             bind, whether its second capture began)"
        );
    }
}

/// The reading settles on the count behind the uevent, so the check makes
/// one try and records no retry.
#[test]
fn a_resize_beside_a_uevent_inside_one_loop_reading_of_the_second_check_refuses_as_changed() {
    let bound_across = |resized: bool| {
        let fixture = Fixture::new(4096);
        fixture.file("var/disk.img", "");
        fixture.loop_device("loop0", "/var/disk.img");
        let backing = fixture.root.join("sys/block/loop0/loop/backing_file");
        let record = mappings_path(&fixture.state_dir());
        let recorded = AtomicBool::new(false);
        let event = || {
            recorded.store(record.exists(), Ordering::SeqCst);
            if resized {
                fixture.file("sys/class/nvme/nvme1/nvme1n1/size", "4096\n");
            }
            send_uevents(&fixture, 1);
        };
        let text = "/var/disk.img\n";
        // The first check reads the backing file once in each loop reading.
        let steps = vec![
            Read::at(&backing, text, || ()),
            Read::at(&backing, text, || ()),
            Read::at(&backing, text, event),
        ];
        let (left, made) = played(steps, || bound(&fixture, VecDeque::new()));
        assert_eq!(
            (made, recorded.load(Ordering::SeqCst)),
            (3, true),
            "premise: the uevent fell at the second check's first read of the backing file"
        );
        left
    };
    assert_eq!(
        bound_across(false),
        granted(0),
        "premise: the uevent alone is retried by the reading's own pass, and the bind moves the \
         controller"
    );
    assert_eq!(
        bound_across(true),
        refused(BindError::Changed, 0),
        "a namespace whose size changed beside a uevent that no retry counts"
    );
}

/// Counts of entered tasks a closing check reads before the rounds of its
/// second ring reading have ended, while no count moves: two of the first
/// ring reading and two of the walk.
const COUNTS_BEFORE_SECOND_RING_READING: usize = 4;
/// Counts of entered tasks one whole closing check reads while no count
/// moves: two for each of its three readings.
const COUNTS_OF_A_CHECK: usize = 6;

/// A ring registers the namespace behind the rounds of the retried try's
/// second ring reading, where a closing pass of that reading alone reads
/// the ring's table again.
#[test]
fn a_retried_try_of_the_second_check_makes_its_closing_passes() {
    let fixture = Rc::new(Fixture::new(4096));
    hold_ring(&fixture, "4242", 5, &ring_info(&[]));
    let stat = fixture.host.proc.join("stat");
    let (host, moved) = (&*fixture, Rc::clone(&fixture));
    let unmoved = COUNTS_OF_A_CHECK + COUNTS_BEFORE_SECOND_RING_READING;
    let mut reads: Vec<Read<'_>> = (0..unmoved)
        .map(|_| Read::at(&stat, "processes 1\n", || ()))
        .collect();
    reads.push(Read::at(&stat, "processes 1\n", || {
        host.file("proc/4242/fdinfo/5", &ring_info(&[NAMESPACE]));
    }));
    let steps: [Step; 2] = [
        ("secondCapture", Box::new(|| ())),
        (SECOND_READING, Box::new(move || send_uevents(&moved, 1))),
    ];
    let (left, made) = played(reads, || bound(&fixture, steps.into()));
    assert_eq!(
        made,
        unmoved + 1,
        "premise: the ring registered the namespace at the retried try's fifth count"
    );
    assert_eq!(
        left,
        refused(BindError::Identity(in_use()), 1),
        "a use that a closing pass of the retried try alone reads"
    );
}

/// The mappings record stands through the bind's second check alone, so
/// each second loop reading counts under the check that made it.
#[test]
fn the_retries_of_both_checks_of_a_bind_add_up() {
    let bound_across = |each: u32| {
        let fixture = Rc::new(Fixture::new(4096));
        let record = mappings_path(&fixture.state_dir());
        let readings = Rc::new(Cell::new([0u32; 2]));
        let step = |_| {
            let (fixture, readings) = (Rc::clone(&fixture), Rc::clone(&readings));
            let record = record.clone();
            let act = move || {
                let mut read = readings.get();
                let check = usize::from(record.exists());
                read[check] += 1;
                readings.set(read);
                if read[check] <= each {
                    send_uevents(&fixture, 1);
                }
            };
            (SECOND_READING, Box::new(act) as Box<dyn FnOnce()>)
        };
        let steps = (0..2 * (UNUSED_TRIES + 1)).map(step).collect();
        (bound(&fixture, steps), readings.get())
    };
    assert_eq!(
        bound_across(1),
        (granted(2), [2, 2]),
        "(the bind, the second loop readings of its first check and of its second)"
    );
    assert_eq!(
        bound_across(3),
        (granted(6), [4, 4]),
        "(the bind, the second loop readings of its first check and of its second)"
    );
}

/// The steps of one try that ends on a listing: `(phase, rounds)` in the
/// order the try reaches them.
pub(super) type Listing = &'static [(&'static str, u32)];

/// A try's two ring readings each end on a listing.
pub(super) const RINGS: Listing = &[(RING_ROUND, 2 * ROUNDS)];
/// A try's walk ends on a listing.
pub(super) const WALK: Listing = &[(WALK_ROUND, ROUNDS)];
/// A try's second ring reading alone ends on a listing: the walk's first
/// round lists one new process and its later rounds none.
const SECOND_RINGS: Listing = &[(WALK_ROUND, 1), (RING_ROUND, ROUNDS)];

pub(super) fn listing_tries(
    fixture: &Rc<Fixture>,
    listing: Listing,
    tries: u32,
) -> (VecDeque<Step>, Rc<Cell<u32>>) {
    let ran = Rc::new(Cell::new(0));
    let steps = (0..tries)
        .flat_map(|_| listing)
        .flat_map(|(phase, rounds)| entering(fixture, phase, *rounds, &ran));
    (steps.collect(), ran)
}

#[test]
fn a_listing_in_the_first_try_alone_is_retried_behind_one_pause_and_granted_as_a_check_with_no_start()
 {
    assert_eq!(
        LISTING_PAUSE,
        Duration::from_secs(10),
        "the pause the tool's help states"
    );
    let rows: [(&str, Listing); 4] = [
        ("rings-listing", RINGS),
        ("processes-listing", WALK),
        (
            "rings-listing",
            &[(RING_ROUND, ROUNDS), (WALK_ROUND, ROUNDS)],
        ),
        ("rings-listing", SECOND_RINGS),
    ];
    for (label, listing) in rows {
        let fixture = Rc::new(Fixture::new(4096));
        let (again, pauses, still) = paused(&fixture, VecDeque::new());
        let (claim, node) = still.expect("premise: the check with no start grants");
        assert_eq!((again, pauses), (Vec::new(), Pauses::new()), "premise");
        let still = (file_of(&claim), node);
        drop(claim);
        let (steps, ran) = listing_tries(&fixture, listing, 1);
        let rounds: u32 = listing.iter().map(|(_, rounds)| rounds).sum();
        let (again, pauses, moved) = paused(&fixture, steps);
        let (claim, node) = moved.expect("the try behind the listing grants");
        assert_eq!(
            (again, pauses, ran.get()),
            (vec![label], vec![(0, LISTING_PAUSE)], rounds),
            "{listing:?}: (retries, pauses, rounds that listed a new process)"
        );
        assert_eq!(
            (file_of(&claim), node),
            still,
            "{listing:?}: the claim and its node are those of the check with no start"
        );
    }
}

#[test]
fn a_listing_in_every_try_refuses_after_exactly_four_whole_tries_and_three_pauses() {
    for (label, listing) in [("rings-listing", RINGS), ("processes-listing", WALK)] {
        let rounds = listing[0].1;
        let pauses: Pauses = (0..3).map(|asked| (asked, LISTING_PAUSE)).collect();
        let fixture = Rc::new(Fixture::new(4096));
        let (steps, ran) = listing_tries(&fixture, listing, UNUSED_TRIES + 1);
        let (again, paused_at, answer) = paused(&fixture, steps);
        assert_eq!(
            (again, paused_at, answer.map(drop), ran.get()),
            (
                vec![label; 3],
                pauses.clone(),
                Err(IdentityError::Unverifiable(label)),
                4 * rounds
            ),
            "(retries, pauses, answer, rounds that listed a new process)"
        );
        let fixture = Rc::new(Fixture::new(4096));
        let (steps, ran) = listing_tries(&fixture, listing, 3);
        let (again, paused_at, answer) = paused(&fixture, steps);
        assert_eq!(
            (again, paused_at, answer.map(drop), ran.get()),
            (vec![label; 3], pauses, Ok(()), 3 * rounds),
            "(retries, pauses, answer, rounds): the fourth try is still a try"
        );
    }
}

#[test]
fn a_mixed_run_of_causes_refuses_after_four_tries_and_pauses_behind_a_listing_alone() {
    let fixture = Rc::new(Fixture::new(4096));
    let (ran, fifth) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
    let uevent = || {
        let moved = Rc::clone(&fixture);
        let act = Box::new(move || send_uevents(&moved, 1)) as Box<dyn FnOnce()>;
        (SECOND_READING, act)
    };
    let flag = Rc::clone(&fifth);
    let mut steps: VecDeque<Step> = VecDeque::new();
    steps.push_back(uevent());
    steps.extend(entering(&fixture, RING_ROUND, 2 * ROUNDS, &ran));
    // The next uevent waits here, behind the second try's own loop reading.
    steps.push_back((NEXT_TRY, Box::new(|| ())));
    steps.push_back(uevent());
    steps.extend(entering(&fixture, WALK_ROUND, ROUNDS, &ran));
    steps.push_back((NEXT_TRY, Box::new(move || flag.set(true))));
    let (again, pauses, answer) = paused(&fixture, steps);
    assert_eq!(
        (again, pauses, answer.map(drop), ran.get(), fifth.get()),
        (
            vec!["loops", "rings-listing", "loops"],
            vec![(1, LISTING_PAUSE)],
            Err(IdentityError::Unverifiable("processes-listing")),
            3 * ROUNDS,
            false
        ),
        "(retries, pauses, answer, rounds that listed a new process, a fifth try began)"
    );
}

#[test]
fn a_try_with_a_listing_and_a_moved_count_is_retried_as_a_listing() {
    let fixture = Rc::new(Fixture::new(4096));
    let (ran, moved) = (Rc::new(Cell::new(0)), Rc::clone(&fixture));
    let mut steps: VecDeque<Step> = entering(&fixture, RING_ROUND, 2 * ROUNDS, &ran).into();
    steps.push_back((SECOND_READING, Box::new(move || send_uevents(&moved, 1))));
    let (again, pauses, answer) = paused(&fixture, steps);
    assert_eq!(
        (again, pauses, answer.map(drop), ran.get()),
        (
            vec!["rings-listing"],
            vec![(0, LISTING_PAUSE)],
            Ok(()),
            2 * ROUNDS
        ),
        "(retries, pauses, answer, rounds that listed a new process)"
    );
}

#[test]
fn a_use_found_in_a_try_whose_listing_never_settled_is_in_use_with_no_retry() {
    let character = |fixture: &Fixture| {
        let node = fixture.host.dev.join("ng1n1");
        fs::write(&node, "").unwrap();
        fixture.file("sys/class/nvme/nvme1/ng1n1/dev", "241:1\n");
        node
    };
    let passthrough = |fixture: &Fixture| {
        fixture.file("dev/nvme1", "controller 1");
        fixture.file(&format!("{PASSTHRU}/device_path"), "/dev/nvme1\n");
        fixture.file(&format!("{PASSTHRU}/enable"), "1\n");
    };
    type Plant = Box<dyn Fn(&Fixture)>;
    let unverifiable = |what| Err(IdentityError::Unverifiable(what));
    let refused_ahead: [(&str, Plant, Listing, Result<(), IdentityError>); 3] = [
        (
            "an enabled passthrough",
            Box::new(passthrough),
            RINGS,
            Err(in_use()),
        ),
        (
            "a file backstore over another node, beside an enabled passthrough",
            Box::new(move |fixture| {
                passthrough(fixture);
                fixture.file("var/disk.img", "");
                fixture.file("dev/nvme1n10", "");
                fixture.file(&format!("{BACKSTORE}/udev_path"), "/var/disk.img\n");
                fixture.file(
                    &format!("{BACKSTORE}/info"),
                    "File: /dev/nvme1n10  Size: 1\n",
                );
            }),
            RINGS,
            unverifiable("targets"),
        ),
        (
            "a gadget LUN over another file, beside an enabled passthrough",
            Box::new(move |fixture| {
                passthrough(fixture);
                fixture.file("var/disk.img", "");
                fixture.file(LUN, "/var/disk.img\n");
            }),
            RINGS,
            unverifiable("gadgets"),
        ),
    ];
    let uses: [(&str, Plant, Listing); 9] = [
        (
            "a mount",
            Box::new(|fixture| fixture.mounts(&format!("{STOCK}/dev/nvme1n1 /mnt xfs rw 0 0\n"))),
            RINGS,
        ),
        (
            "a loop device",
            Box::new(|fixture| fixture.loop_device("loop0", "/dev/nvme1n1")),
            RINGS,
        ),
        (
            "an open descriptor, which the walk finds",
            Box::new(|fixture| fixture.open(4242, &fixture.host.dev.join(NAMESPACE))),
            RINGS,
        ),
        (
            "a registered file, which a ring reading finds",
            Box::new(|fixture| hold_ring(fixture, "4242", 5, &ring_info(&[NAMESPACE]))),
            WALK,
        ),
        (
            "an open character node, which the walk finds",
            Box::new(move |fixture| {
                let node = character(fixture);
                fixture.open(4242, &node);
            }),
            RINGS,
        ),
        (
            "an open descriptor, which only a walk that ends on a listing finds",
            Box::new(|fixture| fixture.open(4242, &fixture.host.dev.join(NAMESPACE))),
            WALK,
        ),
        (
            "an open character node, which only a walk that ends on a listing finds",
            Box::new(move |fixture| {
                let node = character(fixture);
                fixture.open(4242, &node);
            }),
            WALK,
        ),
        (
            "a registered file, which only ring readings that end on a listing find",
            Box::new(|fixture| hold_ring(fixture, "4242", 5, &ring_info(&[NAMESPACE]))),
            RINGS,
        ),
        (
            "a registered character node, which only ring readings that end on a listing find",
            Box::new(move |fixture| {
                character(fixture);
                hold_ring(fixture, "4242", 5, &ring_info(&["ng1n1"]));
            }),
            RINGS,
        ),
    ];
    let uses = (uses.into_iter())
        .map(|(name, start, listing)| (name, start, listing, Err(in_use())))
        .chain(refused_ahead);
    for (name, start, listing, refusal) in uses {
        let fixture = Rc::new(Fixture::new(4096));
        start(&fixture);
        let (steps, ran) = listing_tries(&fixture, listing, UNUSED_TRIES + 1);
        let (again, pauses, answer) = paused(&fixture, steps);
        assert_eq!(
            (again, pauses, answer.map(drop), ran.get()),
            (Vec::new(), Pauses::new(), refusal, listing[0].1),
            "{name}: (retries, pauses, answer, rounds that listed a new process)"
        );
    }
}

#[test]
fn a_descriptor_opened_between_a_listing_try_and_the_next_refuses_the_bind_as_in_use() {
    for (opens, second_check) in [(false, false), (false, true), (true, false), (true, true)] {
        let fixture = Rc::new(Fixture::new(4096));
        let (ran, started) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
        let (used, flag) = (Rc::clone(&fixture), Rc::clone(&started));
        let mut steps: VecDeque<Step> = VecDeque::new();
        if second_check {
            steps.push_back(("secondCapture", Box::new(|| ())));
        }
        steps.extend(entering(&fixture, RING_ROUND, 2 * ROUNDS, &ran));
        steps.push_back((
            NEXT_TRY,
            Box::new(move || {
                if opens {
                    used.open(4242, &used.host.dev.join(NAMESPACE));
                }
                flag.set(true);
            }),
        ));
        let left = bound(&fixture, steps);
        let at = format!("opened: {opens}, in the bind's second check: {second_check}");
        assert!(started.get(), "premise: a second try began: {at}");
        let answer = if opens {
            refused(BindError::Identity(in_use()), 0)
        } else {
            granted(0)
        };
        let expected = Bound {
            asked: vec!["rings-listing"],
            paused: LISTING_PAUSE,
            ..answer
        };
        assert_eq!((left, ran.get()), (expected, 2 * ROUNDS), "{at}");
    }
}

#[test]
fn every_other_cause_of_a_process_reading_refuses_after_one_try_with_no_pause() {
    let unlisted = ring_info(&["a", "b"]).replace("    0: a\n    1: b\n", "");
    type Plant = Box<dyn Fn(&Fixture)>;
    let rows: [(&str, Plant); 6] = [
        (
            "rings-unread",
            Box::new(|fixture| {
                fixture.process(55);
                fixture.file("proc/55/fd", "");
            }),
        ),
        (
            "rings-reads",
            Box::new(move |fixture| hold_ring(fixture, "4242", 5, &unlisted)),
        ),
        (
            "rings-passes",
            Box::new(|fixture| {
                hold_ring(fixture, "4242", 5, &ring_info(&["a"]));
                fs::remove_file(fixture.root.join("proc/4242/fdinfo/5")).unwrap();
            }),
        ),
        ("rings-threads", Box::new(unpaired)),
        (
            "processes-unread",
            Box::new(|fixture| {
                fixture.process(56);
                let table = fixture.host.proc.join("56/fd");
                fs::create_dir_all(&table).unwrap();
                std::os::unix::fs::symlink("3", table.join("3")).unwrap();
            }),
        ),
        (
            "processes-capability",
            Box::new(|fixture| {
                fixture.file(
                    "proc/self/status",
                    "Name:\ttest\nCapEff:\t000001fffff7ffff\n",
                );
            }),
        ),
    ];
    for (label, plant) in rows {
        let fixture = Rc::new(Fixture::new(4096));
        plant(&fixture);
        let retried = Rc::new(Cell::new(false));
        let flag = Rc::clone(&retried);
        let steps: [Step; 1] = [(NEXT_TRY, Box::new(move || flag.set(true)))];
        let (again, pauses, answer) = paused(&fixture, steps.into());
        assert_eq!(
            (again, pauses, answer.map(drop), retried.get()),
            (
                Vec::new(),
                Pauses::new(),
                Err(IdentityError::Unverifiable(label)),
                false
            ),
            "(retries, pauses, answer, whether a second try began)"
        );
    }
}

#[test]
fn another_cause_behind_a_reading_that_ended_on_a_listing_refuses_under_its_own_label() {
    let fixture = Rc::new(Fixture::new(4096));
    fixture.process(56);
    let table = fixture.host.proc.join("56/fd");
    fs::create_dir_all(&table).unwrap();
    std::os::unix::fs::symlink("3", table.join("3")).unwrap();
    let ran = Rc::new(Cell::new(0));
    let steps = entering(&fixture, RING_ROUND, ROUNDS, &ran);
    let (again, pauses, answer) = paused(&fixture, steps.into());
    assert_eq!(
        (again, pauses, answer.map(drop), ran.get()),
        (
            Vec::new(),
            Pauses::new(),
            Err(IdentityError::Unverifiable("processes-unread")),
            ROUNDS
        ),
        "(retries, pauses, answer, rounds of the first ring reading that listed a new process)"
    );
}

/// `Moving`, `Descriptors` and `Walker` have no row in the case above, so
/// this case holds the rule for every cause of both readings.
#[test]
fn a_reading_s_listing_alone_is_kept_for_the_try_and_each_other_cause_is_its_refusal() {
    let causes = LABELS.map(|(cause, ..)| cause);
    let labels: [fn(Unanswered) -> &'static str; 2] = [ring_label, walk_label];
    for (label, cause) in labels
        .into_iter()
        .flat_map(|label| causes.map(|cause| (label, cause)))
    {
        let kept = Cell::new(None);
        let read = listed(Err::<Vec<u8>, _>(cause), label, &kept);
        let expected = match cause {
            Unanswered::Listing => (Ok(Vec::new()), Some(label(cause))),
            _ => (Err(IdentityError::Unverifiable(label(cause))), None),
        };
        assert_eq!((read, kept.get()), expected, "{cause:?}");
    }
    let kept = Cell::new(None);
    let found = listed(Ok(vec![7]), ring_label, &kept);
    assert_eq!(
        (found, kept.get()),
        (Ok(vec![7]), None),
        "an answered reading"
    );
    for label in [walk_label, ring_label] {
        let _empty = listed(Err::<Vec<u8>, _>(Unanswered::Listing), label, &kept);
    }
    assert_eq!(
        kept.get(),
        Some("processes-listing"),
        "the first listing's label"
    );
}

#[test]
fn a_listing_in_the_second_check_is_retried_and_its_last_listing_try_removes_the_record() {
    let bound_across = |tries: u32| {
        let fixture = Rc::new(Fixture::new(4096));
        let record = mappings_path(&fixture.state_dir());
        let recorded = Rc::new(Cell::new(false));
        let seen = Rc::clone(&recorded);
        let (listings, ran) = listing_tries(&fixture, RINGS, tries);
        let mut steps: VecDeque<Step> = VecDeque::new();
        steps.push_back(("secondCapture", Box::new(move || seen.set(record.exists()))));
        steps.extend(listings);
        let left = bound(&fixture, steps);
        assert!(
            recorded.get(),
            "premise: the record stands when the second check begins"
        );
        (left, ran.get())
    };
    let retried = |answer: Bound, retries: u32| Bound {
        asked: vec!["rings-listing"; retries as usize],
        paused: LISTING_PAUSE * retries,
        ..answer
    };
    assert_eq!(
        bound_across(1),
        (retried(granted(0), 1), 2 * ROUNDS),
        "(the bind, the second check's rounds that listed a new process)"
    );
    let refusal = BindError::Identity(IdentityError::Unverifiable("rings-listing"));
    assert_eq!(
        bound_across(UNUSED_TRIES + 1),
        (retried(refused(refusal, 0), 3), 8 * ROUNDS),
        "(the bind, the second check's rounds that listed a new process)"
    );
}

#[test]
fn a_pause_that_did_not_pass_refuses_under_the_listing_s_label_with_no_further_try() {
    for (label, listing) in [("rings-listing", RINGS), ("processes-listing", WALK)] {
        for passed in [true, false] {
            let fixture = Rc::new(Fixture::new(4096));
            let (mut steps, ran) = listing_tries(&fixture, listing, 1);
            let retried = Rc::new(Cell::new(false));
            let flag = Rc::clone(&retried);
            steps.push_back((NEXT_TRY, Box::new(move || flag.set(true))));
            let (again, pauses, answer) = paused_as(&fixture, steps, passed);
            let expected = if passed {
                (vec![label], Ok(()), true)
            } else {
                (Vec::new(), Err(IdentityError::Unverifiable(label)), false)
            };
            assert_eq!(
                (again, answer.map(drop), retried.get()),
                expected,
                "{label}, the pause passed: {passed}: (retries, answer, a second try began)"
            );
            assert_eq!(
                (pauses, ran.get()),
                (vec![(0, Duration::from_secs(10))], listing[0].1),
                "{label}, the pause passed: {passed}: (pauses, rounds that listed a new process)"
            );
        }
    }
}

#[test]
fn a_kernel_whose_wait_ends_at_once_refuses_the_bind_under_the_listing_s_label() {
    let rows = [(false, false), (false, true), (true, false), (true, true)];
    for (ends_early, second_check) in rows {
        let fixture = Rc::new(Fixture::new(4096));
        let (ran, retried) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
        let flag = Rc::clone(&retried);
        let mut steps: VecDeque<Step> = VecDeque::new();
        if second_check {
            steps.push_back(("secondCapture", Box::new(|| ())));
        }
        steps.extend(entering(&fixture, RING_ROUND, 2 * ROUNDS, &ran));
        steps.push_back((NEXT_TRY, Box::new(move || flag.set(true))));
        let left = bound_on(&fixture, steps, |binder| {
            binder.kernel.settle_ends_early.set(ends_early);
        });
        let expected = if ends_early {
            let refusal = IdentityError::Unverifiable("rings-listing");
            refused(BindError::Identity(refusal), 0)
        } else {
            Bound {
                asked: vec!["rings-listing"],
                paused: Duration::from_secs(10),
                ..granted(0)
            }
        };
        assert_eq!(
            (left, retried.get(), ran.get()),
            (expected, !ends_early, 2 * ROUNDS),
            "the wait ends at once: {ends_early}, in the bind's second check: {second_check}: \
             (the bind, a second try began, rounds that listed a new process)"
        );
    }
}

struct Sessions {
    inner: FakeMetadata,
    asked: Mutex<Vec<Instant>>,
    ends: Mutex<Instant>,
    ended: AtomicBool,
    opened: AtomicU32,
    refuses: bool,
}

impl Metadata for Sessions {
    fn get(&self, path: &str) -> io::Result<String> {
        if self.ended.load(Ordering::SeqCst) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.inner.get(path)
    }

    fn cover(&self, until: Instant) -> io::Result<()> {
        self.asked.lock().unwrap().push(until);
        let mut ends = self.ends.lock().unwrap();
        if *ends >= until {
            return Ok(());
        }
        if self.refuses {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.opened.fetch_add(1, Ordering::SeqCst);
        self.ended.store(false, Ordering::SeqCst);
        *ends = until + Duration::from_secs(3600);
        Ok(())
    }
}

#[test]
fn a_session_that_ends_before_the_eni_s_second_check_is_opened_again_ahead_of_the_first_driver_write()
 {
    const HOUR: Duration = Duration::from_secs(3600);
    const SHORT: Duration = Duration::from_secs(5);
    assert!(SHORT < LISTING_PAUSE && LISTING_PAUSE + SESSION_SPAN < HOUR);
    let silent = MetadataFault::NoAnswer(IoCause::Kind(io::ErrorKind::TimedOut));
    let token = || BindError::Eni(EniError::Metadata("api/token".to_owned(), silent));
    type Expected = (Option<BindError>, u32);
    let rows: [(&str, bool, Duration, bool, Expected); 6] = [
        (
            "a session that outlasts the bind",
            true,
            HOUR,
            false,
            (None, 0),
        ),
        (
            "a session that ends inside the listing pause",
            true,
            SHORT,
            false,
            (None, 1),
        ),
        (
            "a session that ends there, and a refused request for a new one",
            true,
            SHORT,
            true,
            (Some(token()), 0),
        ),
        (
            "the ENI alone, with a session that outlasts the bind",
            false,
            HOUR,
            false,
            (None, 0),
        ),
        (
            "the ENI alone, with a session that ends between its two checks",
            false,
            SHORT,
            false,
            (None, 1),
        ),
        (
            "the ENI alone, with such a session and a refused request for a new one",
            false,
            SHORT,
            true,
            (Some(token()), 0),
        ),
    ];
    for (name, volume, left, refuses, (refusal, opened)) in rows {
        let fixture = Rc::new(Fixture::new(4096));
        let binder = new_binder(&fixture);
        let began = binder.kernel.clock.get();
        let sessions = Rc::new(Sessions {
            inner: FakeMetadata::new(),
            asked: Mutex::new(Vec::new()),
            ends: Mutex::new(began + left),
            ended: AtomicBool::new(false),
            opened: AtomicU32::new(0),
            refuses,
        });
        let ran = Rc::new(Cell::new(0));
        let end = |at: &'static str| {
            let ending = Rc::clone(&sessions);
            let act = move || ending.ended.store(left < HOUR, Ordering::SeqCst);
            (at, Box::new(act) as Box<dyn FnOnce()>)
        };
        let mut steps: VecDeque<Step> = VecDeque::new();
        if volume {
            steps.push_back(("secondCapture", Box::new(|| ())));
            steps.extend(entering(&fixture, RING_ROUND, 2 * ROUNDS, &ran));
            steps.push_back(end(NEXT_TRY));
        } else {
            steps.push_back(end("resolveHops"));
        }
        let manifest = Fixture::manifest_of(&binder.host);
        let request = BindRequest {
            device: volume.then(|| DeviceRequest::ebs(VOLUME)),
            eni: Some(EniRequest {
                id: ENI,
                peers: &PEERS,
                metadata: &*sessions,
            }),
            posture: ALLOWLISTED,
            wc: &manifest,
            others: &[],
        };
        let (answer, _, _, asked) = under(steps, || binder.bind_listed(&request));
        let answer = answer.map(drop).map_err(|refusal| format!("{refusal:?}"));
        assert_eq!(
            (asked.len(), ran.get()),
            if volume { (1, 2 * ROUNDS) } else { (0, 0) },
            "premise: {name}: (checks made again, rounds that listed a new process)"
        );
        let waited = if volume {
            Duration::from_secs(10)
        } else {
            Duration::ZERO
        };
        assert_eq!(
            *sessions.asked.lock().unwrap(),
            [began + waited + Duration::from_secs(300)],
            "{name}: the instants the bind asked its session to last until"
        );
        let moved = refusal.is_none();
        let driver = |kernel: &str| Some(if moved { "vfio-pci" } else { kernel }.to_owned());
        assert_eq!(
            (
                answer,
                sessions.opened.load(Ordering::SeqCst),
                sessions.ended.load(Ordering::SeqCst),
                untouched(&binder),
                mappings_path(&fixture.state_dir()).exists(),
                volume.then(|| observed(&fixture, BDF).0),
                observed(&fixture, ENI_BDF).0,
            ),
            (
                refusal.map_or(Ok(()), |refusal| Err(format!("{refusal:?}"))),
                opened,
                refuses,
                !moved,
                moved,
                volume.then(|| driver("nvme")),
                driver("ena"),
            ),
            "{name}: (the bind, sessions opened, the session in hand has ended, no driver write, \
             the record, the controller's driver, the ENI's driver)"
        );
    }
}

#[test]
fn a_controller_whose_function_left_behind_a_check_s_grant_refuses_as_not_found() {
    for second_check in [false, true] {
        let fixture = Rc::new(Fixture::new(4096));
        let gone = Rc::clone(&fixture);
        let mut steps: VecDeque<Step> = VecDeque::new();
        if second_check {
            steps.push_back(("secondCapture", Box::new(|| ())));
        }
        steps.push_back((
            SECOND_READING,
            Box::new(move || {
                fs::remove_dir_all(gone.host.pci(BDF)).unwrap();
                fs::remove_dir_all(gone.host.sys.join("class/nvme/nvme1")).unwrap();
            }),
        ));
        let left = bound(&fixture, steps);
        let expected = Bound {
            driver: None,
            ..refused(BindError::Identity(IdentityError::NotFound), 0)
        };
        assert_eq!(left, expected, "in the bind's second check: {second_check}");
    }
}

#[test]
fn a_resize_beside_a_uevent_inside_one_loop_reading_of_the_first_check_refuses_ahead_of_the_record()
{
    let bound_across = |resized: bool| {
        let fixture = Fixture::new(4096);
        fixture.file("var/disk.img", "");
        fixture.loop_device("loop0", "/var/disk.img");
        let backing = fixture.root.join("sys/block/loop0/loop/backing_file");
        let event = || {
            if resized {
                fixture.file("sys/class/nvme/nvme1/nvme1n1/size", "4096\n");
            }
            send_uevents(&fixture, 1);
        };
        let published = Rc::new(Cell::new(false));
        let flag = Rc::clone(&published);
        let steps: [Step; 1] = [("publish", Box::new(move || flag.set(true)))];
        let reads = vec![Read::at(&backing, "/var/disk.img\n", event)];
        let (left, made) = played(reads, || bound(&fixture, steps.into()));
        assert_eq!(
            made, 1,
            "premise: the uevent fell at the first check's first read of the backing file"
        );
        (left, published.get())
    };
    assert_eq!(
        bound_across(false),
        (granted(0), true),
        "premise: the uevent alone is retried by the reading's own pass, and the bind writes its \
         record and moves the controller"
    );
    assert_eq!(
        bound_across(true),
        (refused(BindError::Changed, 0), false),
        "a namespace whose size changed beside a uevent that no retry counts: (the bind, whether \
         it wrote its record)"
    );
}

#[test]
fn a_uevent_in_every_try_of_a_bind_s_first_check_refuses_as_loops_behind_exactly_four_loop_readings()
 {
    let fixture = Rc::new(Fixture::new(4096));
    let record = mappings_path(&fixture.state_dir());
    let recorded = Rc::new(RefCell::new(Vec::new()));
    let step = |_| {
        let (moved, seen, record) = (Rc::clone(&fixture), Rc::clone(&recorded), record.clone());
        let act = move || {
            seen.borrow_mut().push(record.exists());
            send_uevents(&moved, 1);
        };
        (SECOND_READING, Box::new(act) as Box<dyn FnOnce()>)
    };
    let steps = (0..=UNUSED_TRIES).map(step).collect();
    let refusal = BindError::Identity(IdentityError::Unverifiable("loops"));
    assert_eq!(
        (bound(&fixture, steps), recorded.take()),
        (refused(refusal, 3), vec![false; 4]),
        "(the bind, for each second loop reading whether the bind's record stood)"
    );
}

#[test]
fn the_causes_of_both_checks_of_a_bind_are_printed_in_the_order_of_their_tries() {
    let fixture = Rc::new(Fixture::new(4096));
    let ran = Rc::new(Cell::new(0));
    let uevent = || {
        let moved = Rc::clone(&fixture);
        let act = Box::new(move || send_uevents(&moved, 1)) as Box<dyn FnOnce()>;
        (SECOND_READING, act)
    };
    let mut steps: VecDeque<Step> = VecDeque::new();
    steps.push_back(uevent());
    steps.extend(entering(&fixture, RING_ROUND, 2 * ROUNDS, &ran));
    steps.push_back(("secondCapture", Box::new(|| ())));
    steps.extend(entering(&fixture, WALK_ROUND, ROUNDS, &ran));
    steps.push_back((NEXT_TRY, Box::new(|| ())));
    steps.push_back(uevent());
    let left = bound(&fixture, steps);
    let lines: Vec<String> = (1..)
        .zip(&left.asked)
        .map(|(count, cause)| {
            format!("kestrike-bind: identity: asked again what={cause} count={count}")
        })
        .collect();
    assert_eq!(
        lines,
        [
            "kestrike-bind: identity: asked again what=loops count=1",
            "kestrike-bind: identity: asked again what=rings-listing count=2",
            "kestrike-bind: identity: asked again what=processes-listing count=3",
            "kestrike-bind: identity: asked again what=loops count=4",
        ],
        "the lines of a bind whose first check met a uevent and then a ring listing, and whose \
         second check met a walk's listing and then a uevent"
    );
    assert_eq!(
        (left.answer, left.paused, left.driver, ran.get()),
        (
            Ok(()),
            Duration::from_secs(20),
            Some("vfio-pci".to_owned()),
            3 * ROUNDS
        ),
        "(the bind, its pauses, the controller's driver, rounds that listed a new process)"
    );
}

#[test]
fn the_pause_behind_a_listing_ends_ahead_of_the_next_try() {
    let fixture = Rc::new(Fixture::new(4096));
    let acts = Rc::new(RefCell::new(Vec::new()));
    let (mut steps, _) = listing_tries(&fixture, RINGS, 1);
    for (phase, act) in [
        (NEXT_TRY, "the next try begins"),
        (RING_ROUND, "its first ring round"),
    ] {
        let log = Rc::clone(&acts);
        steps.push_back((phase, Box::new(move || log.borrow_mut().push(act))));
    }
    let asked = RefCell::new(Vec::new());
    let pause = |span| {
        acts.borrow_mut().push("the pause");
        span == Duration::from_secs(10)
    };
    let check = || (fixture.host).check_unused_through(NAMESPACE, true, &asked, &pause);
    let answer = under(steps, check);
    assert_eq!(
        (answer.map(drop), acts.take()),
        (
            Ok(()),
            vec!["the pause", "the next try begins", "its first ring round"]
        ),
        "(the check, its acts behind the try that ended on a listing, in their order)"
    );
}

const COUNTS_OF_A_RINGS_LISTING_TRY: usize = 2;

#[test]
fn a_try_made_again_behind_a_listing_in_the_second_check_makes_its_closing_passes() {
    let fixture = Rc::new(Fixture::new(4096));
    hold_ring(&fixture, "4242", 5, &ring_info(&[]));
    let stat = fixture.host.proc.join("stat");
    let host = &*fixture;
    let unmoved = COUNTS_OF_A_RINGS_LISTING_TRY + COUNTS_BEFORE_SECOND_RING_READING;
    let mut reads: Vec<Read<'_>> = (0..unmoved)
        .map(|_| Read::at(&stat, "processes 1\n", || ()))
        .collect();
    reads.push(Read::at(&stat, "processes 1\n", || {
        host.file("proc/4242/fdinfo/5", &ring_info(&[NAMESPACE]));
    }));
    let (listings, ran) = listing_tries(&fixture, RINGS, 1);
    let mut steps: VecDeque<Step> = VecDeque::new();
    steps.push_back(("secondCapture", Box::new(|| ())));
    steps.extend(listings);
    let (left, made) = played(reads, || bound(&fixture, steps));
    assert_eq!(
        (made, ran.get()),
        (unmoved + 1, 2 * ROUNDS),
        "premise: the ring registered the namespace at the fifth count of the try made again \
         behind the listing"
    );
    let expected = Bound {
        asked: vec!["rings-listing"],
        paused: Duration::from_secs(10),
        ..refused(BindError::Identity(in_use()), 0)
    };
    assert_eq!(
        left, expected,
        "a use that a closing pass of the try made again alone reads"
    );
}
