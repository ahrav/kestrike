//! The unused-device check retries when it finds the device unused and the
//! uevent count changes between loop readings, up to `UNUSED_TRIES` total
//! attempts. Scripted actions run at the check's steps on the checking
//! thread.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs::{self, File};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::rc::Rc;

use super::binder::{BindError, BindRequest, mappings_path};
use super::binder_tests::{ALLOWLISTED, new_binder, observed, untouched};
use super::fixture::{BDF, Fixture, VOLUME};
use super::identity::{IdentityError, UNUSED_TRIES};
use super::kind::DeviceRequest;
use super::replay_control::{Ahead, ahead_of};

const NAMESPACE: &str = "nvme1n1";
/// `SECOND_READING` fires before each try's second loop reading.
const SECOND_READING: &str = "secondLoops";
/// `NEXT_TRY` fires before each retry.
const NEXT_TRY: &str = "unusedAgain";
const STOCK: &str = "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\n";

type Step = (&'static str, Box<dyn FnOnce()>);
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
fn second_readings(fixture: &Rc<Fixture>, moved: u32) -> (VecDeque<Step>, Rc<Cell<u32>>) {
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

fn under<T>(steps: VecDeque<Step>, body: impl FnOnce() -> T) -> T {
    let slot = Slot::default();
    scripted(&slot, steps);
    let answer = body();
    let pending = slot.borrow_mut().take();
    drop(pending);
    answer
}

type Claimed = Result<(File, Box<Path>), IdentityError>;

fn claimed(fixture: &Fixture, steps: VecDeque<Step>) -> (u32, Claimed) {
    let asked = Cell::new(0);
    let check = || (fixture.host).check_unused_through(NAMESPACE, true, &asked);
    let answer = under(steps, check);
    (asked.get(), answer)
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
    asked: u32,
    untouched: bool,
    recorded: bool,
    driver: Option<String>,
}

fn bound(fixture: &Fixture, steps: VecDeque<Step>) -> Bound {
    let binder = new_binder(fixture);
    let manifest = Fixture::manifest_of(&binder.host);
    let request = BindRequest {
        device: Some(DeviceRequest::ebs(VOLUME)),
        eni: None,
        posture: ALLOWLISTED,
        wc: &manifest,
        others: &[],
    };
    let (answer, _, _, asked) = under(steps, || binder.bind_listed(&request));
    let answer = answer.map(drop).map_err(|refusal| format!("{refusal:?}"));
    Bound {
        answer,
        asked,
        untouched: untouched(&binder),
        recorded: mappings_path(&fixture.state_dir()).exists(),
        driver: observed(fixture, BDF).0,
    }
}

fn refused(answer: BindError, asked: u32) -> Bound {
    Bound {
        answer: Err(format!("{answer:?}")),
        asked,
        untouched: true,
        recorded: false,
        driver: Some("nvme".to_owned()),
    }
}

fn granted(asked: u32) -> Bound {
    Bound {
        answer: Ok(()),
        asked,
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
    const PASSTHRU: &str = "sys/kernel/config/nvmet/subsystems/nqn.2026-11.test:passthru/passthru";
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
    let bound_across = |resized: bool| {
        let fixture = Rc::new(Fixture::new(4096));
        let event = Rc::clone(&fixture);
        let mut steps: VecDeque<Step> = VecDeque::new();
        steps.push_back(("secondCapture", Box::new(|| ())));
        steps.push_back((
            SECOND_READING,
            Box::new(move || {
                if resized {
                    event.file("sys/class/nvme/nvme1/nvme1n1/size", "4096\n");
                }
                send_uevents(&event, 1);
            }),
        ));
        bound(&fixture, steps)
    };
    assert_eq!(
        bound_across(false),
        granted(1),
        "premise: the uevent alone is retried, and the bind moves the controller"
    );
    assert_eq!(
        bound_across(true),
        refused(BindError::Changed, 1),
        "a namespace whose size changed beside the uevent of a retried check"
    );
}

#[test]
fn a_retried_try_of_the_second_check_makes_its_closing_passes() {
    let fixture = Rc::new(Fixture::new(4096));
    let (moved, counted) = (Rc::clone(&fixture), Rc::clone(&fixture));
    let steps: [Step; 3] = [
        ("secondCapture", Box::new(|| ())),
        (SECOND_READING, Box::new(move || send_uevents(&moved, 1))),
        (
            NEXT_TRY,
            Box::new(move || counted.file("proc/stat", "cpu 1 2 3\n")),
        ),
    ];
    assert_eq!(
        bound(&fixture, steps.into()),
        refused(
            BindError::Identity(IdentityError::Unverifiable("rings-unread")),
            1
        ),
        "a retried try that read no count of entered tasks, which a closing pass alone reads"
    );
}

#[test]
fn the_retries_of_both_checks_of_a_bind_add_up() {
    let bound_across = |each: u32| {
        let fixture = Rc::new(Fixture::new(4096));
        let (first, first_read) = second_readings(&fixture, each);
        let (second, second_read) = second_readings(&fixture, each);
        let mut steps: VecDeque<Step> = first.into_iter().take(each as usize + 1).collect();
        steps.push_back(("secondCapture", Box::new(|| ())));
        steps.extend(second);
        (bound(&fixture, steps), first_read.get(), second_read.get())
    };
    assert_eq!(
        bound_across(1),
        (granted(2), 2, 2),
        "(the bind, the second loop readings of its first check, of its second)"
    );
    assert_eq!(
        bound_across(3),
        (granted(6), 4, 4),
        "(the bind, the second loop readings of its first check, of its second)"
    );
}
