//! Tests that a submit of the SPDK driver answers `Err` only for a command SPDK does not hold.
//!
//! The disk contract's I1: "An `Err` from a submit means the device never received the command and will
//! never touch its memory; the token is not outstanding. [...] If it returns `Err`, the obligation ends at
//! once."
//!
//! The tests run `SpdkDisk` over the scripted native layer of `disk_tests`. That layer never touches a
//! command's memory, so "the device never received the command" is read from the layer's own submit log:
//! SPDK holds a command when the native submit for it answered 0, and holds none when the driver made no
//! native submit or the native submit answered nonzero.
//!
//! Every submit goes through `submit`, which returns the driver's answer beside the results the native
//! layer logged during that call. `judge` then checks three things for each submit:
//!
//! - premise: the native layer logged the results the case scripts;
//! - I1: an `Err` has no native submit that answered 0;
//! - answer: the answer is the one the case expects.
//!
//! The tests, each run for a read and for a write:
//!
//! - `a_command_spdk_accepted_while_the_driver_turns_gone_answers_ok`: the native submit answers 0 while
//!   the controller's failure flag reads set after the call, and, on a second driver, while the command's
//!   own callback runs inside the accepted call. Each answers `Ok`, and the next submit refuses
//!   `DeviceGone` without a native submit, which shows that the call turned the driver gone.
//! - `every_refusal_names_a_command_spdk_does_not_hold`: an unverified range, a foreign range, a length
//!   past the transfer limit, a range past the capacity, a memory length other than the device's, the
//!   admission depth, SPDK's -ENOMEM, -EINVAL and -ENXIO, and a gone driver. A depth-1 driver accepts
//!   the retry after -ENOMEM, so the refused token is not outstanding.
//! - `a_command_a_healthy_controller_accepted_answers_ok_and_so_does_the_next`: the sibling. The same
//!   accepted submit with no failure flag and no inline callback answers `Ok` and leaves the driver
//!   running: the next submit is accepted too.
//!
//! Each test collects what it saw into plain values, lets its drivers go, and only then asserts.

use std::ptr::NonNull;

use super::super::disk::{CommandToken, Disk, DmaRange, RefusalReason, SubmitRefusal};
use super::super::geometry::DeviceRange;
use super::disk::SpdkDisk;
use super::disk_tests::{SCRIPT, Scripted, limits};

const PAGE: u32 = 4096;

/// The answer a case expects: `Ok`, or the refusal's reason and code.
type Expected = Result<(), (RefusalReason, Option<i32>)>;

/// One submit through the driver.
#[derive(Debug)]
struct Seen {
    case: String,
    /// The driver's answer.
    answer: Result<(), SubmitRefusal>,
    /// The results the native layer answered to the submits it logged during the call, each with
    /// whether the logged command was a write.
    native: Vec<(bool, i32)>,
    expected: Expected,
    /// The native results the case scripts for the call.
    scripted: Vec<i32>,
}

/// The first page is outside the range the driver verified; the second is the verified backing, and the bytes
/// behind it hold the longest range a case names from the backing's base.
struct Pages {
    foreign: NonNull<u8>,
    backing: NonNull<u8>,
}

/// Bytes a [`Pages`] lies over: the foreign page, then a transfer limit and one page.
fn backing() -> Vec<u8> {
    vec![0; (limits(2).transfer + 2 * PAGE) as usize]
}

impl Pages {
    fn over(bytes: &mut [u8]) -> Self {
        assert_eq!(
            bytes.len(),
            backing().len(),
            "premise: the allocation holds every range a case names"
        );
        let foreign = NonNull::from(bytes).cast::<u8>();
        // SAFETY: the second page starts `PAGE` bytes into the allocation, which is longer than that.
        let backing = unsafe { foreign.add(PAGE as usize) };
        Self { foreign, backing }
    }

    /// `len` bytes at the verified backing's base.
    fn inside(&self, len: u32) -> DmaRange {
        DmaRange::new(self.backing, 0, len)
    }

    /// One page below the verified backing.
    fn outside(&self) -> DmaRange {
        DmaRange::new(self.foreign, 0, PAGE)
    }
}

fn kind(write: bool) -> &'static str {
    if write { "write" } else { "read" }
}

/// A scripted driver of `depth` commands under a fresh script, with the backing page verified unless
/// `name` is "unverified".
fn driver(name: &str, write: bool, depth: u32, pages: &Pages) -> SpdkDisk<'static, Scripted> {
    SCRIPT.take();
    let address = format!("scripted:accepted-{name}-{}", kind(write));
    let mut disk = SpdkDisk::<Scripted>::scripted(&address, limits(depth));
    if name != "unverified" {
        disk.mark_verified(pages.inside(PAGE));
    }
    disk
}

fn page() -> DeviceRange {
    DeviceRange::new(0, PAGE).unwrap()
}

/// Submits one command through `disk` and records the answer beside the native layer's log of the call.
fn submit(
    seen: &mut Vec<Seen>,
    case: &str,
    disk: &mut SpdkDisk<'_, Scripted>,
    write: bool,
    (device, memory): (DeviceRange, DmaRange),
    expected: Expected,
    scripted: &[i32],
) {
    let token = CommandToken::from_raw(seen.len() as u64);
    let before = SCRIPT.with_borrow(|script| script.submits.len());
    // SAFETY: `memory` lies within the allocation behind `Pages`, which outlives the driver; the scripted
    // native layer records it as an opaque address and never touches its bytes, and the test forms no
    // reference to them. The case "a memory length other than the device's" leaves the equal-length
    // precondition unmet on purpose: `SpdkDisk` compares the two lengths ahead of every other use of
    // `memory` and refuses the pair, which is the answer the case pins.
    let answer = unsafe {
        if write {
            disk.submit_write(token, device, memory)
        } else {
            disk.submit_read(token, device, memory)
        }
    };
    let native = SCRIPT.with_borrow(|script| {
        script.submits[before..]
            .iter()
            .map(|submitted| (submitted.write, submitted.rc))
            .collect()
    });
    seen.push(Seen {
        case: format!("{case} ({})", kind(write)),
        answer,
        native,
        expected,
        scripted: scripted.to_vec(),
    });
}

#[unit_fixture]
/// What the submits in `seen` show against I1, as one line for each failed expectation.
fn judge(seen: &[Seen], write: bool) -> Vec<String> {
    let mut wrong = Vec::new();
    for one in seen {
        let Seen {
            case,
            answer,
            native,
            expected,
            scripted,
        } = one;
        let logged: Vec<(bool, i32)> = scripted.iter().map(|&rc| (write, rc)).collect();
        if *native != logged {
            wrong.push(format!(
                "premise: {case}: the native layer logged {native:?} (write, result), the case scripts \
                 {logged:?}"
            ));
        }
        if answer.is_err() && native.iter().any(|&(_, rc)| rc == 0) {
            wrong.push(format!(
                "I1: {case}: the submit answered {answer:?} for a command the native layer \
                 accepted (native results {native:?})"
            ));
        }
        let answered = answer.map_err(|refusal| (refusal.reason, refusal.code));
        if answered != *expected {
            wrong.push(format!(
                "answer: {case}: the submit answered {answered:?}, expected {expected:?}"
            ));
        }
    }
    wrong
}

const GONE: Expected = Err((RefusalReason::DeviceGone, None));

#[unit_fixture]
/// The submits of an accepted command during which the driver turns gone, and the submit after each.
fn turned_gone(write: bool) -> Vec<Seen> {
    let mut bytes = backing();
    let pages = Pages::over(&mut bytes);
    let mut seen = Vec::new();
    let command = (page(), pages.inside(PAGE));

    let mut flagged = driver("failure-flag", write, 2, &pages);
    SCRIPT.with_borrow_mut(|script| script.failed.push_back(true));
    let case = "accepted, the failure flag reads set after the call";
    submit(&mut seen, case, &mut flagged, write, command, Ok(()), &[0]);
    let case = "the submit after the failure flag";
    submit(&mut seen, case, &mut flagged, write, command, GONE, &[]);
    drop(flagged);

    let mut inline = driver("inline-callback", write, 2, &pages);
    SCRIPT.with_borrow_mut(|script| script.submit_inline = true);
    let case = "accepted, its callback ran inside the call";
    submit(&mut seen, case, &mut inline, write, command, Ok(()), &[0]);
    let case = "the submit after the inline callback";
    submit(&mut seen, case, &mut inline, write, command, GONE, &[]);
    drop(inline);
    seen
}

/// The submits the driver or the native layer refuses.
fn refused(write: bool) -> Vec<Seen> {
    use RefusalReason::{DeviceGone, InvalidRange, NotVerified, QueueFull};
    let mut bytes = backing();
    let pages = Pages::over(&mut bytes);
    let mut seen = Vec::new();
    let command = (page(), pages.inside(PAGE));
    let (transfer, capacity) = (limits(2).transfer, limits(2).capacity);

    let mut disk = driver("unverified", write, 2, &pages);
    let expected = Err((NotVerified, None));
    submit(
        &mut seen,
        "an unverified range",
        &mut disk,
        write,
        command,
        expected,
        &[],
    );
    drop(disk);

    let mut disk = driver("ranges", write, 2, &pages);
    let expected = Err((InvalidRange, None));
    let ranges = [
        ("a foreign range", (page(), pages.outside())),
        (
            "a length past the transfer limit",
            (
                DeviceRange::new(0, transfer + PAGE).unwrap(),
                pages.inside(transfer + PAGE),
            ),
        ),
        (
            "a range past the capacity",
            (
                DeviceRange::new(capacity - u64::from(PAGE), 2 * PAGE).unwrap(),
                pages.inside(2 * PAGE),
            ),
        ),
        (
            "a memory length other than the device's",
            (page(), pages.inside(2 * PAGE)),
        ),
    ];
    for (case, range) in ranges {
        submit(&mut seen, case, &mut disk, write, range, expected, &[]);
    }
    drop(disk);

    let mut disk = driver("depth", write, 1, &pages);
    let case = "the one command the depth admits";
    submit(&mut seen, case, &mut disk, write, command, Ok(()), &[0]);
    let expected = Err((QueueFull, None));
    let case = "a command past the admission depth";
    submit(&mut seen, case, &mut disk, write, command, expected, &[]);
    drop(disk);

    let mut disk = driver("enomem", write, 1, &pages);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENOMEM));
    let expected = Err((QueueFull, Some(libc::ENOMEM)));
    let case = "SPDK's -ENOMEM";
    submit(
        &mut seen,
        case,
        &mut disk,
        write,
        command,
        expected,
        &[-libc::ENOMEM],
    );
    let case = "the retry after -ENOMEM at depth 1";
    submit(&mut seen, case, &mut disk, write, command, Ok(()), &[0]);
    drop(disk);

    let mut disk = driver("einval", write, 2, &pages);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::EINVAL));
    let expected = Err((InvalidRange, Some(libc::EINVAL)));
    let case = "SPDK's -EINVAL";
    submit(
        &mut seen,
        case,
        &mut disk,
        write,
        command,
        expected,
        &[-libc::EINVAL],
    );
    drop(disk);

    let mut disk = driver("enxio", write, 2, &pages);
    SCRIPT.with_borrow_mut(|script| script.submit_rc.push_back(-libc::ENXIO));
    let expected = Err((DeviceGone, Some(libc::ENXIO)));
    let case = "SPDK's -ENXIO";
    submit(
        &mut seen,
        case,
        &mut disk,
        write,
        command,
        expected,
        &[-libc::ENXIO],
    );
    let case = "a gone driver";
    submit(&mut seen, case, &mut disk, write, command, expected, &[]);
    drop(disk);
    seen
}

#[unit_fixture]
/// The sibling's submits: an accepted command on a healthy controller, and the submit after it.
fn healthy(write: bool) -> Vec<Seen> {
    let mut bytes = backing();
    let pages = Pages::over(&mut bytes);
    let mut seen = Vec::new();
    let command = (page(), pages.inside(PAGE));

    let mut disk = driver("healthy", write, 2, &pages);
    let case = "accepted by a healthy controller";
    submit(&mut seen, case, &mut disk, write, command, Ok(()), &[0]);
    let case = "the submit after the healthy one";
    submit(&mut seen, case, &mut disk, write, command, Ok(()), &[0]);
    drop(disk);
    seen
}

#[unit_fixture]
/// Runs `cases` for a read and for a write and returns every failed expectation.
fn both(cases: fn(bool) -> Vec<Seen>) -> Vec<String> {
    [false, true]
        .into_iter()
        .flat_map(|write| judge(&cases(write), write))
        .collect()
}

/// I1: a command SPDK accepted is not answered `Err`, even when the call turned the driver gone.
#[test]
fn a_command_spdk_accepted_while_the_driver_turns_gone_answers_ok() {
    let wrong = both(turned_gone);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// I1: every `Err` is for a command the native layer does not hold.
#[test]
fn every_refusal_names_a_command_spdk_does_not_hold() {
    let wrong = both(refused);
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The sibling: the same accepted submit with no fault answers `Ok` and the driver keeps running.
#[test]
fn a_command_a_healthy_controller_accepted_answers_ok_and_so_does_the_next() {
    let wrong = both(healthy);
    assert!(wrong.is_empty(), "{wrong:#?}");
}
