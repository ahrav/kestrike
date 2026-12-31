//! The standing stall case's order, without a volume. The hardware tree's case that plants a stall ahead of a
//! stop's proof runs here over the scripted driver, through the one function both call, so an order that one
//! of them holds is the order of both: the worker of the case's watchdog is reserved ahead of the bind, a
//! witness that fails ends the case ahead of the stall, and the deadline begins at the stall's entry, behind
//! the lines the stop wrote ahead of it.

use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader, PipeReader, Read, Write};
use std::os::fd::AsFd;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::super::super::cell::tools::piped;
use super::custody::drained;
use crate::native::watchdog_tests::reserved_for;
use crate::native::{
    ArenaRegistration, ControllerSupervisor, Environment, Reserved, registration_tests,
};
use crate::storage::BufferArena;
use crate::storage::device::spdk::disk_tests::{SCRIPT, Scripted};
use crate::storage::device::spdk::hardware_tests::{
    SpdkTable, arena_on, script_disable, scripted_table, stall_escalates,
};
use crate::storage::owner_fixture::TestPlatform;

const TESTS: &str = "storage::device::spdk::hardware_tests::fence_premise::tests::stall";
/// The time a case's child has.
const DEADLINE: Duration = Duration::from_secs(60);
/// The endpoint the stand-in's supervisor asks its controller to contain.
const ENDPOINT: &str = "stall-stand-in";
/// The deadline of the stand-in's watchdog, on its scripted clock.
const STALL: Duration = Duration::from_millis(100);
/// The time the stand-in's controller waits for the case's line of its retained unregister before it answers
/// anyway, so a case that fails ahead of that line ends by its guard's abort and not at its child's deadline.
const ANSWER: Duration = Duration::from_secs(5);
/// What a child reports where the stall of its case is entered.
const STALL_ENTERED: &str = "the stall was entered";

/// The stand-in's bind: a detached environment and a heap arena.
pub(super) fn heap() -> (Environment, BufferArena<TestPlatform>) {
    (
        Environment::detached(),
        arena_on(TestPlatform::heap(4096), 16, 5),
    )
}

/// The stand-in's attach: the scripted driver's table over a ready registration, with two completion polls
/// that return nothing and a disable whose first register read proves it.
pub(super) fn attached<'a>(
    env: &'a Environment,
    arena: &'a BufferArena<TestPlatform>,
) -> (ArenaRegistration<'a>, SpdkTable<'a, 'a, Scripted>) {
    let registration = registration_tests::ready(env, arena);
    let (registration, table) = scripted_table(arena, registration, "scripted:stall-stand-in");
    script_disable(0);
    (registration, table)
}

/// [`attached`], with the eighth submit of the schedule lost behind its return: each submit reads the
/// controller's failure flag once behind its native call, and the eighth read finds it set. The driver is then
/// gone with all eight commands accepted, and the witness pick makes no native completion poll.
pub(super) fn losing<'a>(
    env: &'a Environment,
    arena: &'a BufferArena<TestPlatform>,
) -> (ArenaRegistration<'a>, SpdkTable<'a, 'a, Scripted>) {
    let attached = attached(env, arena);
    SCRIPT.with_borrow_mut(|script| {
        script.failed.extend([false; 7]);
        script.failed.push_back(true);
    });
    attached
}

/// A stall case whose watchdog cannot start its worker fails with nothing bound and no command dispatched.
/// The case reserves the worker ahead of its bind, so a thread the system refuses fails the case there: over
/// the stand-in, a reservation that answers an error unwinds with the bind not entered and no submit made. A
/// case that started the worker behind its dispatch would fail under its guard, by an abort with the commands
/// outstanding. The case runs in a child of its own, since such an abort ends the process.
#[test]
fn a_stall_case_whose_watchdog_cannot_start_fails_with_nothing_bound_and_nothing_dispatched() {
    let name =
        "a_stall_case_whose_watchdog_cannot_start_fails_with_nothing_bound_and_nothing_dispatched";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (_requests, controller) = std::io::pipe().unwrap();
        let (acks, _acknowledging) = std::io::pipe().unwrap();
        let supervisor = ControllerSupervisor::new(ENDPOINT, controller, BufReader::new(acks));
        let supervisor = Arc::new(supervisor.unwrap());
        let bound = Rc::new(Cell::new(false));
        let entered = Rc::clone(&bound);
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            stall_escalates(
                &supervisor,
                |_| Err(std::io::Error::other("no thread for the worker")),
                move || {
                    entered.set(true);
                    heap()
                },
                attached,
                Reserved::begin,
            );
        }));
        assert!(ran.is_err(), "a worker that cannot start fails the case");
        let submits = SCRIPT.with_borrow(|script| script.submits.len());
        assert_eq!(
            (bound.get(), submits),
            (false, 0),
            "the case entered its bind or dispatched a command ahead of the failure"
        );
    });
}

/// Standard error as the stand-in's case reads it, from its own thread and from its controller's: a pipe's
/// reading end, which does not wait, and every byte read from it so far.
struct Seen(Mutex<(PipeReader, Vec<u8>)>);

impl Seen {
    /// Every byte standard error took so far, as text.
    fn text(&self) -> String {
        let mut seen = self.0.lock().unwrap();
        let more = drained(&seen.0);
        seen.1.extend(more);
        String::from_utf8(seen.1.clone()).expect("the case's lines are text")
    }
}

/// The stall case's watchdog begins its deadline at the stall's entry, behind the stop's lines ahead of it,
/// and the case escalates to its controller from inside the stall. The hardware tree's stall case runs over
/// the scripted driver with the schedule's eight commands, a watchdog on a scripted clock, standard error a
/// pipe the case reads, and a controller that the case plays on the supervisor's two pipes. Inside the
/// driver's disconnect, the call that starts the disable, standard error holds no byte. At the stall's entry
/// it holds the witness's line, the census line and the first stop call's, in that order, the deadline has
/// not begun and no request was made: lines that standard error took slowly spent none of the deadline. The
/// case then steps the clock past the deadline while the stall waits. The controller takes one request, with
/// those three lines on standard error by then, and answers it only once the case has said that its
/// unregister was retained for the watchdog; the drop of the watchdog, which joins its worker, returns behind
/// that answer, so the case's last line reads the acknowledgement. A case that began the deadline ahead of
/// the first stop call's lines would show fewer than the three lines where the deadline begins. The case runs
/// in a child of its own, whose standard error it repoints.
#[test]
fn the_stall_cases_deadline_begins_at_the_stalls_entry_and_its_request_falls_inside_the_stall() {
    let name = "the_stall_cases_deadline_begins_at_the_stalls_entry_and_its_request_falls_inside_the_stall";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (requests, controller) = std::io::pipe().unwrap();
        let (acks, mut acknowledging) = std::io::pipe().unwrap();
        let supervisor = ControllerSupervisor::new(ENDPOINT, controller, BufReader::new(acks));
        let supervisor = Arc::new(supervisor.unwrap());
        let (reader, writer) = piped().unwrap();
        let seen = Arc::new(Seen(Mutex::new((reader, Vec::new()))));
        // The controller: it takes the first request with what standard error holds then, answers it once the
        // case has said that its unregister was retained, and reads on to the end of the requests.
        let shown = Arc::clone(&seen);
        let controller = std::thread::spawn(move || {
            let mut requests = BufReader::new(requests);
            let (mut request, mut further) = (String::new(), String::new());
            requests.read_line(&mut request).unwrap();
            let at_request = shown.text();
            let start = Instant::now();
            while !shown.text().contains("retained after expiry: ") && start.elapsed() < ANSWER {
                std::thread::sleep(Duration::from_millis(1));
            }
            writeln!(acknowledging, "contained {ENDPOINT}").unwrap();
            requests.read_to_string(&mut further).unwrap();
            (request, at_request, further)
        });
        // The scripted clock of the watchdog, what standard error holds inside the disconnect, and, where the
        // deadline begins, what it holds, whether the deadline had begun and whether a request was made.
        let clock = Rc::new(RefCell::new(None));
        let at_disable = Rc::new(RefCell::new(None));
        let at_begin = Rc::new(RefCell::new(None));
        let (kept, ticking) = (Rc::clone(&clock), Rc::clone(&clock));
        let (disabling, beginning) = (Rc::clone(&at_disable), Rc::clone(&at_begin));
        let (stopping, entering, asked) =
            (Arc::clone(&seen), Arc::clone(&seen), supervisor.clone());
        let ran = crate::exact_child::on_standard_error(writer.as_fd(), || {
            stall_escalates(
                &supervisor,
                move |supervisor| {
                    let (reserved, scripted) = reserved_for(STALL, supervisor);
                    *kept.borrow_mut() = Some(scripted);
                    Ok(reserved)
                },
                heap,
                move |env, arena| {
                    let attached = attached(env, arena);
                    let disabled = move || *disabling.borrow_mut() = Some(stopping.text());
                    Scripted::on_disconnect(Box::new(disabled));
                    attached
                },
                move |reserved| {
                    let clock = ticking.borrow();
                    let clock = clock.as_ref().expect("the reservation kept its clock");
                    let entry = (entering.text(), clock.begun(), asked.requested());
                    crate::exact_child::report(&format!("where the deadline begins: {entry:?}"));
                    let watchdog = reserved.begin();
                    let expired = clock.pass();
                    *beginning.borrow_mut() = Some((entry, expired));
                    watchdog
                },
            );
        });
        ran.expect("the stall case runs to its end over the stand-in");
        drop(supervisor);
        let (request, at_request, further) = controller.join().unwrap();
        let opening = "outstanding before stop: accepted 8, staged 0, delivered 0\n\
                       census before stall: (8, 4, 4)\n\
                       first stop call: Draining { outstanding: 8 }\n";
        assert_eq!(
            at_disable.take().as_deref(),
            Some(""),
            "a line stands on standard error ahead of the call that starts the disable"
        );
        assert_eq!(
            at_begin.take(),
            Some(((opening.to_owned(), false, false), true)),
            "the deadline begins behind the stop's three lines, with no request made, and then expires"
        );
        assert_eq!(
            (request, further),
            (format!("contain {ENDPOINT}\n"), String::new()),
            "the controller took one request"
        );
        assert!(
            at_request.starts_with(opening),
            "the census stands on standard error at the request: {at_request}"
        );
        let said = seen.text();
        let order = [
            opening,
            "registers: CC 0x00000000 CSTS 0x00000000 proven true\n",
            "stalled until the request\n",
            "containment requests 1\n",
            "retained after expiry: ",
            "controller acknowledged true\n",
        ];
        let mut rest = said.as_str();
        for line in order {
            let at = rest.find(line);
            let at =
                at.unwrap_or_else(|| panic!("{line:?} is missing or out of its order: {said}"));
            rest = &rest[at + line.len()..];
        }
    });
}

/// A stall case whose witness fails ends by its guard's abort ahead of the stall, with nothing of the stall
/// begun. A child runs the hardware tree's stall case over the stand-in with the schedule's eighth submit lost
/// behind its return, so the driver is gone with all eight commands accepted and the witness fails on the loss.
/// The failed witness writes its line at once and the case unwinds there, under its guard: the child ends by
/// the guard's abort with the witness's line on its standard error, with no census line, which the case keeps
/// for the first stop call, and with no report of the stall's entry, where the case's deadline would begin. A
/// case that went on behind a failed witness would stop the commands, with its census line written, and enter
/// the stall.
#[test]
fn a_stall_case_whose_witness_fails_ends_by_its_guards_abort_ahead_of_the_stall() {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    let id = format!(
        "{TESTS}::a_stall_case_whose_witness_fails_ends_by_its_guards_abort_ahead_of_the_stall"
    );
    if is_child(&id) {
        report(&entered(&id));
        let (_requests, controller) = std::io::pipe().unwrap();
        let (acks, _acknowledging) = std::io::pipe().unwrap();
        let supervisor = ControllerSupervisor::new(ENDPOINT, controller, BufReader::new(acks));
        let supervisor = Arc::new(supervisor.unwrap());
        stall_escalates(
            &supervisor,
            |supervisor| Ok(reserved_for(STALL, supervisor).0),
            heap,
            losing,
            |reserved| {
                report(STALL_ENTERED);
                reserved.begin()
            },
        );
        return;
    }
    let child = ExactChild::spawn(&id, &[]).expect("the child starts");
    let outcome = child.finish(Instant::now() + DEADLINE);
    let Outcome::Crashed {
        signal,
        stdout,
        stderr,
    } = &outcome
    else {
        panic!("a failed witness unwinds under the guard, which aborts: {outcome:?}");
    };
    let entry = stdout.iter().any(|line| line.ends_with(&entered(&id)));
    let witnessed = "outstanding before stop: accepted 8, staged 0, delivered 0";
    let witnessed = stderr.iter().any(|line| line == witnessed);
    assert!(
        *signal == libc::SIGABRT && entry && witnessed,
        "the child ran the stall case to its witness, which failed and wrote its line: {outcome:?}"
    );
    let census = stderr
        .iter()
        .any(|line| line.starts_with("census before stall: "));
    let stalled = stdout.iter().any(|line| line.ends_with(STALL_ENTERED));
    assert!(
        !census && !stalled,
        "the stall case went on behind its failed witness: {outcome:?}"
    );
}
