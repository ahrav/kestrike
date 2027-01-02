//! The stop's custody and the trial's credit, without hardware: what holds a case to its proven stop where an
//! output refuses a line or takes none, and what keeps a trial that the fence did not cover alone from reading
//! `counted`. The cases of a start that is not alone on one test thread, of the start's block of the file size
//! signal, of a side's line that its output does not take, of the stop's prints where standard error refuses
//! them, of the stop cases' schedule over the stall case's stand-in, of the holder's wait behind a meeting,
//! of a meeting that holds a controller's event or another ending that the fence did not give, of such an
//! ending on a write set up behind the meeting, and of a finish under a watchdog that expired.

use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::json;
use sha2::{Digest, Sha256};

use super::super::super::cell::tools::{hex, piped};
use super::super::LINE_BOUND;
use super::super::cases::{
    alone, finish, holder, issuer, own_key, restart, say_refused, start_alone,
};
use super::super::handoff::Handoff;
use super::super::pace::Pace;
use super::super::reading::Word;
use super::super::record::standard_output;
use super::super::reserve::STEP;
use super::super::session::{holding, pair, settle};
use super::super::stamp::Form;
use super::super::writer::Class;
use super::bringup::blocks_the_file_size_signal;
use super::refusals::at_descriptor_1;
use super::stall::{attached, heap, losing};
use super::{MS, PLAN, Rig, kept, status};
use crate::failover::evidence::{PREEMPT_ABORTED, RESERVATION_CONFLICT};
use crate::native::{Environment, Supervisor, Watchdog, registration_tests};
use crate::storage::device::sim::{Event, Fault, QuiesceMode, Stage};
use crate::storage::device::spdk::disk_tests::Scripted;
use crate::storage::device::spdk::hardware_tests::{
    AbortOnUnwind, READS, StopFailure, WRITES, arena_on, census, check_stopped, last_look, masks,
    script_disable, scripted, stop_ended, stop_outstanding, stop_over, witness,
};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    CommandToken, DeviceStatus, Failure, Operation, PoolKind, QuiesceProgress, Quiesced, Terminal,
};

const TESTS: &str = "storage::device::spdk::hardware_tests::fence_premise::tests::custody";
/// The time a case's child has.
const DEADLINE: Duration = Duration::from_secs(60);
/// The byte a case fills a pipe with.
const FILL: u8 = b'.';
/// A write fault as [`status`] takes it: status code 0x80 of status code type 2, the media and data
/// integrity errors, with the type above the code's eight bits. It is no generic status.
const WRITE_FAULT: u16 = (2 << 8) | 0x80;

/// The start's check takes a closed set of arguments. The hardware lane's command, the module text's and the
/// child helper's each start a case alone on one test thread. Every start that lacks `--exact`, lacks
/// `--test-threads=1` as one word, names no case or names two, or gives an argument outside the set is
/// refused with the arguments it gave: another count, the count as a word of its own, a count that
/// `RUST_TEST_THREADS` or libtest's default would give, an option the check does not know, beside a name or
/// in a name's place, whose value libtest would take from the next word, and a `--`.
#[test]
fn a_start_is_alone_only_with_exact_one_name_and_one_test_thread_and_no_other_argument() {
    let start =
        |words: &[&str]| -> Vec<String> { words.iter().map(|word| (*word).to_owned()).collect() };
    let taken = [
        &[
            "--exact",
            "a::case",
            "--test-threads=1",
            "--ignored",
            "--nocapture",
        ][..],
        &[
            "--ignored",
            "--exact",
            "a::case",
            "--test-threads=1",
            "--nocapture",
        ],
        &[
            "--exact",
            "a::case",
            "--include-ignored",
            "--test-threads=1",
            "--nocapture",
        ],
        &["--exact", "a::case", "--test-threads=1"],
    ];
    for words in taken {
        assert_eq!(alone(&start(words)), Ok(()), "{words:?}");
    }
    let refused = [
        &["--exact", "a::case", "--ignored"][..],
        &["--exact", "a::case", "--test-threads=2"],
        &["--exact", "a::case", "--test-threads", "1"],
        &["a::case", "--test-threads=1"],
        &["--exact", "--test-threads=1", "--ignored"],
        &["--exact", "a::case", "another::case", "--test-threads=1"],
        &[
            "--exact",
            "--test-threads=1",
            "--ignored",
            "--skip",
            "a::case",
        ],
        &[
            "--ignored",
            "--exact",
            "a::case",
            "--skip",
            "--test-threads=1",
        ],
        &["--test-threads=1", "--skip", "--exact", "a::case"],
        &["--exact", "a::case", "--", "--test-threads=1"],
        &["--exact", "a::case", "--test-threads=1", "--color=never"],
        // One option the check does not know, in the name's place: libtest would run every ignored case.
        &["--exact", "--test-threads=1", "--ignored", "--color=never"],
        &["--exact", "--test-threads=1", "--ignored", "-q"],
        &["--exact", "--test-threads=1", "--ignored", "--"],
        &["--exact", "--test-threads=1", "--skip=a::case"],
        // Behind `--skip` libtest reads the count as a filter: no case is named and no count is selected.
        &["--ignored", "--exact", "--skip", "--test-threads=1"],
    ];
    for words in refused {
        let refusal = alone(&start(words)).expect_err("a start outside the set is refused");
        let gave = format!("this start gave {:?}: nothing is attached", start(words));
        assert!(refusal.ends_with(&gave), "{refusal}");
    }
}

/// A start of a hardware case that is not alone in its process on one test thread is refused at the case's
/// first statement, with nothing attached. Each of the four cases runs in children of its own, each with
/// `KESTRIKE_MAPPINGS` taken out of its environment, so a child that passes the check ends at the binding
/// step's first line, the read of that variable, with nothing bound. A child that holds the variable all the
/// same, as one started by hand with the child's marker, ends at its own first assertion, ahead of the case.
/// Started as the child helper starts every
/// child, by its exact name alone and with `--test-threads=1`, a case passes the check: its standard error
/// names the variable and holds nothing of the refusal. Started through a shell that takes the thread count
/// out of the helper's command and `RUST_TEST_THREADS` out of its environment, which is a start under
/// libtest's default count, and started with a second name beside its own, a case is refused: its standard
/// error holds the refusal with what the start selected and nothing of the variable, so the check stands ahead
/// of the binding step.
#[test]
fn a_start_that_is_not_alone_on_one_test_thread_is_refused_with_nothing_attached() {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    const CASE: &str = "KESTRIKE_FENCE_STARTED_CASE";
    // Runs the helper's command with its thread count's argument left out.
    const DEFAULT_COUNT: &str = r#"for word do shift; [ "$word" = --test-threads=1 ] || set -- "$@" "$word"; done
exec env -u RUST_TEST_THREADS -u KESTRIKE_MAPPINGS "$@""#;
    // Runs the helper's command with a second name behind its own.
    const SECOND_NAME: &str = r#"exec env -u KESTRIKE_MAPPINGS "$@" another::case"#;
    let id = format!(
        "{TESTS}::a_start_that_is_not_alone_on_one_test_thread_is_refused_with_nothing_attached"
    );
    if is_child(&id) {
        report(&entered(&id));
        // A case's body binds the volume this variable names: the probe runs a body only without it.
        assert!(
            std::env::var_os("KESTRIKE_MAPPINGS").is_none(),
            "a child of the start's probe runs with the mappings variable taken out"
        );
        match std::env::var(CASE).as_deref() {
            Ok("holder") => holder(),
            Ok("issuer") => issuer(),
            Ok("restart") => restart(),
            Ok("own-key") => own_key(),
            other => panic!("the child names the case it starts: {other:?}"),
        }
        return;
    }
    // A child's end: whether its standard error holds the refusal with `shown` among the arguments it states,
    // and whether it names the variable the binding step reads first.
    let ended = |child: std::io::Result<ExactChild>, shown: &str| {
        let outcome = child
            .expect("the child starts")
            .finish(Instant::now() + DEADLINE);
        let Outcome::Failed { stdout, stderr, .. } = &outcome else {
            panic!("a hardware case fails with no mappings: {outcome:?}");
        };
        let entry = stdout.iter().any(|line| line.ends_with(&entered(&id)));
        assert!(entry, "the child ran the case's body: {outcome:?}");
        let refusal = |line: &String| line.contains("nothing is attached") && line.contains(shown);
        let bound = |line: &String| line.contains("KESTRIKE_MAPPINGS");
        (stderr.iter().any(refusal), stderr.iter().any(bound))
    };
    for case in ["holder", "issuer", "restart", "own-key"] {
        let named = [(CASE, OsStr::new(case))];
        let lone = ExactChild::spawn_under("env", &["-u", "KESTRIKE_MAPPINGS"], &id, &named);
        assert_eq!(
            ended(lone, ""),
            (false, true),
            "{case}: alone on one test thread passes the check"
        );
        let default = ExactChild::spawn_under("sh", &["-c", DEFAULT_COUNT, "sh"], &id, &named);
        assert_eq!(
            ended(default, "\"--exact\""),
            (true, false),
            "{case}: the default thread count is refused"
        );
        let second = ExactChild::spawn_under("sh", &["-c", SECOND_NAME, "sh"], &id, &named);
        assert_eq!(
            ended(second, "\"another::case\""),
            (true, false),
            "{case}: a second name is refused"
        );
    }
}

/// The start of a case blocks the file size signal on the case's thread, behind its binding step. A child of
/// its own, which the child helper starts alone on one test thread, takes the signal's block off its thread and
/// runs the cases' one start with a stand-in for the binding step. The stand-in runs with the signal still
/// unblocked, so the block stands behind the binding, and behind the start the thread blocks the signal: while
/// it stays blocked, a line past the file size limit is a refused write, and the signal is not delivered. The
/// case reads the thread's mask and writes no such line. A start that left the block out would return with the
/// signal unblocked, and at its default action such a line ends the process.
#[test]
fn the_start_of_a_case_blocks_the_file_size_signal_behind_its_binding_step() {
    let name = "the_start_of_a_case_blocks_the_file_size_signal_behind_its_binding_step";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let signal = crate::net::serving::only(libc::SIGXFSZ);
        // SAFETY: `signal` is an initialized set, a null old mask is valid, and the call changes the mask of
        // this thread alone, which holds no pending signal.
        let unblocked =
            unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &signal, std::ptr::null_mut()) };
        assert_eq!(unblocked, 0);
        let blocked_at_the_binding = start_alone(blocks_the_file_size_signal);
        assert!(
            !blocked_at_the_binding,
            "the binding step runs ahead of the signal's block"
        );
        assert!(
            blocks_the_file_size_signal(),
            "the start left the signal blocked on the case's thread"
        );
    });
}

/// A pipe at its capacity whose reading end stays open and unread, and the count of bytes it holds: its writing
/// end takes no byte and returns no error. The pipe is filled through a second, non-blocking opening of its
/// writing end, so the end a case hands on stays a blocking one; its reading end does not wait.
pub(super) fn pipe_at_capacity() -> (std::io::PipeReader, std::io::PipeWriter, usize) {
    let (reader, writer) = piped().unwrap();
    let again = format!("/proc/self/fd/{}", writer.as_raw_fd());
    let mut filling = std::fs::OpenOptions::new();
    filling.write(true).custom_flags(libc::O_NONBLOCK);
    let (mut filling, mut filled) = (filling.open(again).unwrap(), 0);
    // Whole pages first, then single bytes: the pipe then has room for no write at all.
    for piece in [&[FILL; 4096][..], &[FILL][..]] {
        let full = loop {
            match filling.write(piece) {
                Ok(taken) => filled += taken,
                Err(error) => break error.kind(),
            }
        };
        assert_eq!(full, std::io::ErrorKind::WouldBlock);
    }
    (reader, writer, filled)
}

/// Takes every byte the pipe of [`pipe_at_capacity`] holds, through its reading end, which does not wait.
pub(super) fn drained(mut reader: &std::io::PipeReader) -> Vec<u8> {
    let mut bytes = Vec::new();
    let ended = reader.read_to_end(&mut bytes);
    let ended = ended.expect_err("a pipe whose writing end is open has no end");
    assert_eq!(ended.kind(), std::io::ErrorKind::WouldBlock);
    bytes
}

/// A side whose output takes no line latches the refusal within the bound and still reaches its stop, with a
/// write outstanding. The side's
/// output is opened as the case on the bound volume opens it, a duplicate of descriptor 1, which here is a pipe
/// at its capacity with its reading end open and unread: a write to it neither returns nor fails. The holder's
/// first line, its `READY`, is given up no sooner than the bound and within three bounds, and latched as the
/// output's refusal with the bound in its
/// words; the trial fails with that refusal and holds no meeting. The device keeps the trial's second write, so
/// the loop hands the trial on for the stop, at once behind the collection's thirty seconds on the clock the
/// case steps: a trial with no meeting waits for no window. The stop's quiesce then runs the driver's stop,
/// which resets the controller and ends the kept write with no status: the quiesce is proven, the device shows
/// the stop, the table gives its driver back, the record's file takes the line ahead of the stop, the trial's
/// line with the kept write's row without an end, and the end, and the side
/// says nothing more and ends at a status other than 0. The pipe holds no byte of the side. The case runs in a
/// child of its own, which reserves the
/// process-wide descriptor.
#[test]
fn a_side_whose_output_takes_no_line_latches_the_refusal_within_the_bound_and_reaches_its_stop() {
    let name = "a_side_whose_output_takes_no_line_latches_the_refusal_within_the_bound_and_reaches_its_stop";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (rig, [holder, _]) = Rig::new();
        let mut table = rig.table(holder, 2);
        let (device, mut kept) = (rig.pace.devices[0].clone(), false);
        *rig.pace.script.borrow_mut() = Box::new(move |_| {
            if let Some(&second) = device.ready(Stage::Execute).get(1).filter(|_| !kept) {
                device.hold(second);
                kept = true;
            }
        });
        let (reader, writer, filled) = pipe_at_capacity();
        let ended = at_descriptor_1(Some(writer.as_fd()), || {
            let output = standard_output().expect("descriptor 1 is duplicated");
            let mut side = rig.side_saying(1, 9, PLAN, Box::new(output));
            let saying = Instant::now();
            let owed = holding(&mut side, &mut table, &rig.arenas[0], 2, pair(2));
            let (waited, returned) = (saying.elapsed(), rig.pace.now());
            assert!(owed.is_some(), "the kept write's terminal is owed");
            rig.pace.devices[0].set_quiesce(QuiesceMode::Reset);
            let quiesced = settle(&mut side, &mut table, owed, 50 * MS);
            let clean = side.end();
            let refused = side.record.refused().map(str::to_owned);
            (waited, returned, quiesced, clean, refused)
        });
        let (waited, returned, quiesced, clean, refused) = ended;
        let refused = refused.expect("an output that takes no line is a refused line");
        let output = refused.starts_with("the side's output refused a line of ");
        let late = format!(": the write did not end within {LINE_BOUND:?}");
        assert!(output && refused.ends_with(&late), "{refused}");
        assert!(
            waited >= LINE_BOUND && waited < 3 * LINE_BOUND,
            "the line is given up at its bound: {waited:?}"
        );
        assert!(
            returned < STEP + 1_000 * MS,
            "a trial with no meeting is followed by the stop at once: {returned}"
        );
        assert_eq!((quiesced.is_some(), clean), (true, false));
        let stopped = rig.pace.devices[0].events().contains(&Event::Stopped);
        assert!(stopped, "the stop's quiesce ran the driver's stop");
        assert!(table.release_idle().is_ok(), "the side reached its stop");
        let (_, lines) = rig.record("holder");
        let [_, ahead, line, end] = lines.as_slice() else {
            panic!("a header, the line ahead of the stop, the trial and the end: {lines:?}");
        };
        assert_eq!(
            (&line["word"], &line["fault"], &line["writes"]["fence_met"]),
            (&json!("failure"), &json!(refused), &json!(null))
        );
        assert_eq!(ahead["ahead_of_stop"]["fault"], json!(refused));
        let rows = line["writes"]["rows"].as_array().expect("the writes' rows");
        let unended = |row: &&serde_json::Value| row[4] == json!("in-flight") && row[6].is_null();
        assert_eq!(
            rows.iter().filter(unended).count(),
            1,
            "the kept write's row has no end: {rows:?}"
        );
        assert!(end["end"]["clocks"].is_object(), "{end}");
        let taken = drained(&reader);
        assert_eq!(
            taken,
            vec![FILL; filled],
            "the pipe took no byte of the side"
        );
    });
}

/// The outstanding-stop witness returns where standard error refuses its line, and the stop behind it is
/// proven. Over the scripted driver with the schedule's eight commands dispatched, standard error is a device
/// that refuses every write: the witness returns its count of eight with its line kept for the first stop
/// call, and the stop that follows gives that refused line up, writes no line behind it, certifies the disable
/// and ends each command
/// once. An unwind there would end the process with the commands outstanding.
/// The case runs in a child of its own, whose standard error it repoints.
#[test]
fn the_witness_returns_where_standard_error_refuses_its_line_and_the_stop_is_proven() {
    let name = "the_witness_returns_where_standard_error_refuses_its_line_and_the_stop_is_proven";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let registration = registration_tests::ready(&env, &arena);
        let address = "scripted:witness-refused-diagnostics";
        let (_registration, mut table, tokens) = scripted(&arena, registration, address);
        script_disable(1);
        let mut out = Vec::with_capacity(tokens.len());
        let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
        let full = full.expect("the device that refuses every write");
        let refusal = (&full).write(b".").map_err(|refusal| refusal.kind());
        assert_eq!(
            refusal,
            Err(std::io::ErrorKind::StorageFull),
            "the full device refuses a write"
        );
        let ran = crate::exact_child::on_standard_error(full.as_fd(), || {
            let witnessed = witness(&mut table, &mut out);
            let stopped = stop_outstanding(&mut table, &arena, &mut out, || true);
            (witnessed, stopped)
        });
        let (witnessed, stopped) =
            ran.expect("neither the witness nor the stop unwinds on a refused line");
        assert_eq!(witnessed, Ok(8));
        let stopped = stopped.expect("the stop is proven");
        check_stopped(&stopped, &tokens);
        drop(out);
        assert_eq!(census(&table, &arena), (0, 0, 0));
    });
}

/// With a standard error that takes every line, the witness and the stop print their lines in their order,
/// each whole on that stream. Over the scripted driver with the schedule's eight commands dispatched, whose
/// disable reads unproven once ahead of its proving read, standard error is a pipe the case reads behind the
/// stop: it holds the witness's line, the first stop call's, one line of the registers for each of the two
/// reads, and the stop's returns, and nothing else. The case runs in a child of its own, whose standard error
/// it repoints.
#[test]
fn the_witness_and_the_stop_print_their_lines_in_order_where_standard_error_takes_them() {
    let name =
        "the_witness_and_the_stop_print_their_lines_in_order_where_standard_error_takes_them";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let registration = registration_tests::ready(&env, &arena);
        let address = "scripted:stop-read-diagnostics";
        let (_registration, mut table, tokens) = scripted(&arena, registration, address);
        script_disable(1);
        let mut out = Vec::with_capacity(tokens.len());
        let (mut reader, writer) = std::io::pipe().unwrap();
        let ran = crate::exact_child::on_standard_error(writer.as_fd(), || {
            let witnessed = witness(&mut table, &mut out);
            let stopped = stop_outstanding(&mut table, &arena, &mut out, || true);
            (witnessed, stopped.map(drop))
        });
        drop(writer);
        let (witnessed, stopped) = ran.expect("neither the witness nor the stop unwinds");
        assert_eq!((witnessed, stopped), (Ok(8), Ok(())));
        let mut printed = String::new();
        reader.read_to_string(&mut printed).unwrap();
        let (enabled, _) = masks();
        let (reads, writes) = tokens.split_at(4);
        let expected = format!(
            "outstanding before stop: accepted 8, staged 0, delivered 0\n\
             first stop call: Draining {{ outstanding: 8 }}\n\
             registers: CC {enabled:#010x} CSTS 0x00000000 proven false\n\
             registers: CC 0x00000000 CSTS 0x00000000 proven true\n\
             returns after stop: completed [], quiesced reads {reads:?}, writes of unknown outcome \
             {writes:?}\n"
        );
        assert_eq!(printed, expected);
    });
}

/// No line of the witness stands on standard error ahead of the first stop call. Between the witness pick and
/// the first stop call the driver holds accepted commands without staged terminals, and a write there, which
/// its stream can hold for the bound of a line, would give a device that holds them that time to end them
/// ahead of the disable. Over the
/// scripted driver with the schedule's eight commands dispatched, standard error is a pipe whose reading end
/// does not wait: behind the witness's return the pipe holds no byte, inside the driver's disconnect, the
/// call of the first stop call that starts the disable, it still holds none, and behind the stop it opens
/// with the
/// witness's line and the first stop call's, in that order, so the stop wrote the witness's line behind the
/// call that starts the disable. A stop that wrote the kept line as it began, ahead of that call, would leave
/// the same bytes behind it and is told apart inside the disconnect alone. The case runs in a child of its
/// own, whose standard error it repoints.
#[test]
fn the_witness_writes_no_line_ahead_of_the_first_stop_call_which_prints_it_first() {
    let name = "the_witness_writes_no_line_ahead_of_the_first_stop_call_which_prints_it_first";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let registration = registration_tests::ready(&env, &arena);
        let address = "scripted:witness-line-behind-the-first-stop-call";
        let (_registration, mut table, tokens) = scripted(&arena, registration, address);
        script_disable(1);
        let mut out = Vec::with_capacity(tokens.len());
        let (reader, writer) = piped().unwrap();
        // What standard error holds inside the disconnect, read through a second handle of the reading end.
        let at_disable = Rc::new(RefCell::new(None));
        let (seen, pipe) = (Rc::clone(&at_disable), reader.try_clone().unwrap());
        let ran = crate::exact_child::on_standard_error(writer.as_fd(), || {
            let witnessed = witness(&mut table, &mut out);
            let ahead = drained(&reader);
            Scripted::on_disconnect(Box::new(move || *seen.borrow_mut() = Some(drained(&pipe))));
            let stopped = stop_outstanding(&mut table, &arena, &mut out, || true);
            (witnessed, ahead, stopped.map(drop))
        });
        let (witnessed, ahead, stopped) = ran.expect("neither the witness nor the stop unwinds");
        assert_eq!((witnessed, stopped), (Ok(8), Ok(())));
        assert_eq!(
            String::from_utf8(ahead).unwrap(),
            "",
            "a line stands on standard error between the witness's pick and the first stop call"
        );
        let at_disable = at_disable.take().expect("the stop called the disconnect");
        assert_eq!(
            String::from_utf8(at_disable).unwrap(),
            "",
            "a line stands on standard error ahead of the call that starts the disable"
        );
        let printed = String::from_utf8(drained(&reader)).unwrap();
        let opening = "outstanding before stop: accepted 8, staged 0, delivered 0\n\
                       first stop call: Draining { outstanding: 8 }\n";
        assert!(printed.starts_with(opening), "{printed}");
    });
}

/// The stop case's lines behind its witness stand behind the start of the disable. The three hardware stop
/// cases and the held-stop case run one schedule, which runs here with no hold over the stall case's stand-in
/// with the schedule's eight commands. With no hold the schedule keeps its line of the witness's count and its
/// census line for the first stop call, as the witness keeps its own: between the witness pick and the first
/// stop call the driver holds accepted commands without staged terminals. Under a hold the line of the
/// schedule's watch stands ahead of the stop and writes the kept lines with it, while SPDK withholds the
/// commands. Standard error is a pipe whose reading end does not wait.
/// Inside the driver's disconnect, the call of the first stop call that starts the disable, it holds the eight
/// evidence lines that the schedule wrote ahead of the pick, one for each command, and no further byte. Behind
/// the stop, the bytes that followed open with the witness's line, the schedule's line of the witness's count,
/// the census line and the first stop call's, in the order of their calls. A schedule that wrote its line of
/// the count where it took the witness would show that line inside the disconnect, behind the witness's. The
/// case runs in a child of its own, whose standard error it repoints.
#[test]
fn the_stop_case_writes_its_line_of_the_witnessed_count_behind_the_start_of_the_disable() {
    let name =
        "the_stop_case_writes_its_line_of_the_witnessed_count_behind_the_start_of_the_disable";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (env, arena) = heap();
        let (reader, writer) = piped().unwrap();
        // What standard error holds inside the disconnect, read through a second handle of the reading end.
        let at_disable = Rc::new(RefCell::new(None));
        let (seen, pipe) = (Rc::clone(&at_disable), reader.try_clone().unwrap());
        let ran = crate::exact_child::on_standard_error(writer.as_fd(), || {
            let attach = || {
                let attached = attached(&env, &arena);
                let disabled = move || *seen.borrow_mut() = Some(drained(&pipe));
                Scripted::on_disconnect(Box::new(disabled));
                attached
            };
            stop_over(&arena, attach, (READS, WRITES), None)
        });
        ran.expect("the stop case runs to its end over the stand-in");
        let at_disable = at_disable.take().expect("the stop called the disconnect");
        let at_disable = String::from_utf8(at_disable).unwrap();
        let evidence = at_disable
            .lines()
            .filter(|line| line.starts_with("evidence before stop: "))
            .count();
        assert_eq!(
            (evidence, at_disable.lines().count()),
            (8, 8),
            "a line stands on standard error between the witness's pick and the call that starts the \
             disable: {at_disable}"
        );
        let printed = String::from_utf8(drained(&reader)).unwrap();
        let opening = "outstanding before stop: accepted 8, staged 0, delivered 0\n\
                       outstanding before stop: 8 accepted without a staged terminal; room and no loss ahead \
                       of the pick, the pick reported drained, nothing delivered and no loss behind it\n\
                       census before stop: (8, 4, 4)\n\
                       first stop call: Draining { outstanding: 8 }\n";
        assert!(printed.starts_with(opening), "{printed}");
    });
}

/// A stop case whose witness fails ends by its guard's abort ahead of the stop. A child runs the stop cases'
/// schedule over the stall case's stand-in with the schedule's eighth submit lost behind its return: the driver
/// is gone with all eight commands accepted, the witness fails on the loss and writes its line at once, and the
/// case unwinds there, under its guard. The child ends by the guard's abort with the witness's line on its
/// standard error and no line of a first stop call. A schedule that went on behind a failed witness would stop
/// the commands, with that line written.
#[test]
fn a_stop_case_whose_witness_fails_ends_by_its_guards_abort_ahead_of_the_stop() {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    let id = format!(
        "{TESTS}::a_stop_case_whose_witness_fails_ends_by_its_guards_abort_ahead_of_the_stop"
    );
    if is_child(&id) {
        report(&entered(&id));
        let (env, arena) = heap();
        stop_over(&arena, || losing(&env, &arena), (READS, WRITES), None);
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
        "the child ran the stop case to its witness, which failed and wrote its line: {outcome:?}"
    );
    assert!(
        !stderr
            .iter()
            .any(|line| line.starts_with("first stop call: ")),
        "the stop case went on to its stop behind its failed witness: {outcome:?}"
    );
}

/// The twin of the side's case at descriptor 2: a witness and a stop whose standard error takes no line spend
/// one bound together, and the stop is proven. Over the scripted driver the disable reads unproven eight times
/// ahead of its proving read, so twelve lines are due: the witness's, the first stop call's, one of the
/// registers for each of the nine reads, and the stop's returns. Standard error is a pipe at its capacity with
/// its reading end open and unread, where a write neither returns nor fails. The witness's line, which the
/// first stop call writes, is given up at
/// its bound, and behind it the thread writes none: the witness returns its count, the stop is proven within
/// three bounds, where a bound for each line would be twelve, each command ends once, and the pipe holds no
/// byte of a diagnostic. A line written with no bound, the witness's or one of the stop's, would hold the case
/// to its child's deadline. The latch is the thread's and outlasts the stop: with standard error then pointed
/// at a pipe that takes every line, a second stop call of the thread, which finds the driver stopped and so
/// has its first stop call's line to print, writes no byte and spends no bound. A latch that each stop set
/// anew would print that line. The case runs in a child of its own, whose standard error it repoints.
#[test]
fn a_stop_whose_standard_error_takes_no_line_spends_one_bound_and_is_proven() {
    let name = "a_stop_whose_standard_error_takes_no_line_spends_one_bound_and_is_proven";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let registration = registration_tests::ready(&env, &arena);
        let address = "scripted:stop-unread-diagnostics";
        let (_registration, mut table, tokens) = scripted(&arena, registration, address);
        script_disable(8);
        let mut out = Vec::with_capacity(tokens.len());
        let (reader, writer, filled) = pipe_at_capacity();
        let stopping = Instant::now();
        let ran = crate::exact_child::on_standard_error(writer.as_fd(), || {
            let witnessed = witness(&mut table, &mut out);
            let stopped = stop_outstanding(&mut table, &arena, &mut out, || true);
            (witnessed, stopped)
        });
        let spent = stopping.elapsed();
        let (witnessed, stopped) =
            ran.expect("the witness and the stop return where standard error takes no line");
        assert_eq!(witnessed, Ok(8));
        let stopped = stopped.expect("the stop is proven");
        check_stopped(&stopped, &tokens);
        assert_eq!(
            stopped.reports.len(),
            9,
            "eight unproven reads and the proof"
        );
        assert!(
            spent >= LINE_BOUND && spent < 3 * LINE_BOUND,
            "one line is given up at its bound and none is written behind it: {spent:?}"
        );
        drop(out);
        assert_eq!(census(&table, &arena), (0, 0, 0));
        let taken = drained(&reader);
        assert_eq!(
            taken,
            vec![FILL; filled],
            "the pipe took no byte of the stop"
        );
        // A later stop of the thread, with a standard error that takes every line.
        let (later, taking) = piped().unwrap();
        let (again, mut none) = (Instant::now(), Vec::new());
        let ran = crate::exact_child::on_standard_error(taking.as_fd(), || {
            stop_outstanding(&mut table, &arena, &mut none, || true).map(drop)
        });
        let stopped = QuiesceProgress::Quiesced(Quiesced::DeviceStopped);
        assert_eq!(
            ran.expect("a later stop returns"),
            Err(StopFailure::NotDraining(stopped))
        );
        assert!(
            drained(&later).is_empty() && again.elapsed() < LINE_BOUND,
            "a later stop of the thread writes no line behind the one that standard error did not take"
        );
    });
}

/// The line a side's record refused, which a case on the bound volume says on standard error behind its stop,
/// is given up at the bound of a line where standard error takes nothing. Standard error is a pipe at its
/// capacity with its reading end open and unread, where a write neither returns nor fails: the call returns no
/// sooner than one bound and within three, the pipe holds no byte of the line, and a second refused line of
/// the thread, behind the one that standard error did not take, costs no further bound. A line written with
/// no bound would hold the case to its child's deadline: on the bound volume it stands under the stop's
/// watchdog, or ahead of the restart form's park. The case runs in a child of its own, whose standard error
/// it repoints.
#[test]
fn a_refused_line_said_behind_the_stop_is_given_up_at_its_bound_where_standard_error_takes_none() {
    let name = "a_refused_line_said_behind_the_stop_is_given_up_at_its_bound_where_standard_error_takes_none";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (reader, writer, filled) = pipe_at_capacity();
        let saying = Instant::now();
        let ran = crate::exact_child::on_standard_error(writer.as_fd(), || {
            say_refused(Some("the record's file refused a line".to_owned()));
            let first = saying.elapsed();
            say_refused(Some("the side's output refused a line".to_owned()));
            (first, saying.elapsed())
        });
        let (first, both) =
            ran.expect("a refused line that standard error does not take is given up");
        assert!(
            first >= LINE_BOUND && both < 3 * LINE_BOUND,
            "the line is given up at its bound: {first:?}, then {both:?}"
        );
        assert!(
            both - first < LINE_BOUND,
            "no line is written behind the one that standard error did not take: {first:?}, then {both:?}"
        );
        let taken = drained(&reader);
        assert_eq!(
            taken,
            vec![FILL; filled],
            "the pipe took no byte of the line"
        );
    });
}

/// The time the supervisor of the finish case's watchdog waits in its containment.
const CONTAINMENT: Duration = Duration::from_millis(500);
/// What that supervisor reports as its containment returns.
const CONTAINED: &str = "the supervisor's containment returned";

/// The supervisor of the finish case's watchdog. Its containment waits, as the park of a stop's watchdog does
/// for good, and reports its return.
struct Waits;

impl Supervisor for Waits {
    fn contain(&self) {
        std::thread::sleep(CONTAINMENT);
        crate::exact_child::report(CONTAINED);
    }
}

/// A finish under a watchdog that expired joins the watchdog's supervisor ahead of the guard's abort. The
/// holder's, the issuer's and the own key's case finish their environment under the watchdog their stop
/// returned, and the restart's form under the one its last stop returned, whose
/// supervisor parks where it expires: the case then ends in that park, with its driver stopped and detached.
/// A child runs the cases' finish over a stand-in environment, which makes no native call, under a watchdog
/// that has expired and whose supervisor waits half a second in its containment and then reports its return.
/// The finish returns its refusal, the drop of the watchdog waits for the containment, and only then does the
/// refusal unwind under the guard: the child ends by the guard's abort with the supervisor's report on its
/// output. A finish that unwrapped its result with the watchdog still held would abort inside the
/// containment's wait, with no such report, where a case on the bound volume would be killed ahead of its
/// park.
#[test]
fn a_finish_under_an_expired_watchdog_joins_its_supervisor_ahead_of_the_guards_abort() {
    use crate::exact_child::{ExactChild, Outcome, entered, is_child, report};
    let id = format!(
        "{TESTS}::a_finish_under_an_expired_watchdog_joins_its_supervisor_ahead_of_the_guards_abort"
    );
    if is_child(&id) {
        report(&entered(&id));
        let watchdog = Watchdog::arm(Duration::from_millis(1), Arc::new(Waits)).unwrap();
        while !watchdog.due() {
            std::thread::yield_now();
        }
        finish(Environment::detached(), watchdog, AbortOnUnwind, true);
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
        panic!("an expired finish unwinds under the guard, which aborts: {outcome:?}");
    };
    let entry = stdout.iter().any(|line| line.ends_with(&entered(&id)));
    let expired = stderr.iter().any(|line| line.contains("Expired"));
    assert!(
        *signal == libc::SIGABRT && entry && expired,
        "the child ran the finish, which refused an expired watchdog: {outcome:?}"
    );
    assert!(
        stdout.iter().any(|line| line.ends_with(CONTAINED)),
        "the guard's abort came ahead of the join of the watchdog's supervisor: {outcome:?}"
    );
}

/// How a holder's trial that holds a meeting leaves the holder's loop ahead of the look for the issuer's word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leave {
    /// The record's file refuses the trial's line.
    Refused,
    /// The trial reads `landing`, a word that stops the run.
    Stops,
    /// A command of the table is still owed its terminal.
    Owed,
}

/// The window of a holder that leaves its loop early: longer than the collection's thirty seconds, so the
/// wait of the window and five seconds ends behind a trial whose collection passed its deadline.
const WINDOW: u64 = 60_000 * MS;

/// What a holder that left its loop early showed.
struct Left {
    /// The stepped clock when the fence was scripted; the meeting stands no sooner.
    fenced: u64,
    /// The stepped clock when the holder's loop returned; its stop begins no sooner.
    began: u64,
    /// Whether the loop kept the trial back for the stop, a command of the table still owed its terminal.
    owed: bool,
    /// Whether the record's file held the trial's line ahead of the stop, `ahead_of_stop`, inside the wait:
    /// thirty-five seconds behind the fence, behind the collection's thirty.
    ahead: bool,
    /// The lines the side said through its end, and the lines of its record that its file took.
    said: String,
    lines: Vec<serde_json::Value>,
}

/// A run of one trial of the holder at depth two, under a window of [`WINDOW`], through its loop, its stop and
/// its end. Past the twentieth millisecond the fence is scripted as the device's answers, and from then on the
/// issuer's word on the trial, which reads `counted`, stands in the record directory. For [`Leave::Refused`]
/// both writes end with the preempt's abort status, and the record's file refuses every line from the run's
/// start. For the two other leaves the first write ends with that status and the second with success in one
/// poll, so the round that meets the fence sets one write up behind it. For [`Leave::Stops`] the double serves
/// that write, and the trial reads `landing`. For [`Leave::Owed`] the device keeps it past the collection's
/// thirty seconds, and the controller's reset then proves the stop. Thirty-five seconds behind the fence, so
/// inside the wait of each leave, the run reads the record's file for the trial's line ahead of the stop.
fn left(leave: Leave) -> Left {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, (WINDOW, PLAN.1));
    let mut table = rig.table(holder, 2);
    let mut entries = std::fs::read_dir(&rig.dir).unwrap();
    let record = entries.next().expect("the side's record").unwrap().path();
    if leave == Leave::Refused {
        side.record.file = std::fs::File::open("/dev/null").unwrap();
    }
    let word = Handoff {
        trial: 0,
        seed: 9,
        holders: vec![side.nonce],
        issuer: 0x15,
        read: Word::Counted,
    };
    let file = rig.dir.join(Handoff::file_name(word.issuer, 0));
    let (device, fenced) = (rig.pace.devices[0].clone(), Rc::new(Cell::new(None)));
    let (at, mut held) = (Rc::clone(&fenced), None);
    let ahead = Rc::new(Cell::new(false));
    let looked = Rc::clone(&ahead);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let ready = device.ready(Stage::Execute);
        if at
            .get()
            .is_some_and(|fenced| now == fenced + STEP + 5_000 * MS)
        {
            let text = std::fs::read_to_string(&record).unwrap();
            let line = |line: &str| line.starts_with("{\"ahead_of_stop\":");
            looked.set(text.lines().any(line));
        }
        match (at.get(), held) {
            (None, _) if now > 20 * MS && ready.len() == 2 => {
                let aborted = match leave {
                    Leave::Refused => &ready[..],
                    Leave::Stops | Leave::Owed => &ready[..1],
                };
                for write in aborted {
                    device.fault(*write, Fault::Status(status(PREEMPT_ABORTED)));
                }
                std::fs::write(&file, format!("{}\n", word.line())).unwrap();
                at.set(Some(now));
            }
            (Some(_), None) if leave == Leave::Owed => {
                held = ready.first().copied();
                held.iter().for_each(|write| device.hold(*write));
            }
            _ => {}
        }
    });
    let owed = holding(&mut side, &mut table, &rig.arenas[0], 2, pair(2));
    let (began, kept_back) = (rig.pace.now(), owed.is_some());
    rig.pace.devices[0].set_quiesce(QuiesceMode::Reset);
    assert!(settle(&mut side, &mut table, owed, 50 * MS).is_some());
    assert!(
        !side.end(),
        "a trial that left the loop early ends its side unclean"
    );
    Left {
        fenced: fenced.get().expect("the fence was scripted"),
        began,
        owed: kept_back,
        ahead: ahead.get(),
        said: rig.said(),
        lines: rig.record("holder").1,
    }
}

/// A holder whose last trial holds a meeting begins its stop no sooner than the window and five seconds behind
/// that meeting, also where it leaves its loop early. The stop writes a controller disable, and inside the
/// issuer's window that would be a second act on the write attempts the fence is to end. A holder whose
/// record's file refuses the trial's line, and one whose trial ends with a write still owed its terminal,
/// each leave the loop at the end of that wait, on the clock the case steps, and so behind a meeting and not
/// behind the writer's deadline; the second is kept back for the stop, the first is not. The trial that is
/// kept back stands in the record's file, as its line ahead of the stop, while the holder still waits: a loop
/// that wrote that line behind its wait would leave a holder that ends inside the wait no line of the trial.
#[test]
fn a_holder_that_leaves_its_loop_behind_a_meeting_begins_its_stop_no_sooner_than_its_wait() {
    for leave in [Leave::Refused, Leave::Owed] {
        let ended = left(leave);
        assert_eq!(ended.owed, leave == Leave::Owed, "{leave:?}");
        assert_eq!(
            ended.began - ended.fenced,
            WINDOW + 5_000 * MS,
            "{leave:?}: the stop began behind the fence by this, and not by the wait"
        );
        assert_eq!(
            ended.ahead,
            leave == Leave::Owed,
            "{leave:?}: the line ahead of the stop stands in the record inside the wait"
        );
    }
}

/// A holder whose trial holds no meeting goes on to its stop at once. The side's output refuses the trial's
/// `READY`, so the trial fails ahead of any fence, and the device serves both of its writes: the loop records
/// the trial, which reads `failure` and holds no meeting, and returns well inside a second on the clock the
/// case steps, under a window of a minute. The wait of the window and five seconds stands behind a meeting
/// alone: a holder that kept it behind every last trial would hold its driver, with nothing to wait for,
/// that long ahead of its stop.
#[test]
fn a_holder_whose_trial_holds_no_meeting_goes_on_to_its_stop_at_once() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, (WINDOW, PLAN.1));
    let mut table = rig.table(holder, 2);
    rig.lines.1.set(Some("READY"));
    let owed = holding(&mut side, &mut table, &rig.arenas[0], 2, pair(2));
    let returned = rig.pace.now();
    assert!(
        owed.is_none(),
        "every command of the trial has its terminal"
    );
    let (_, lines) = rig.record("holder");
    let [_, line] = lines.as_slice() else {
        panic!("a header and the trial's line: {lines:?}");
    };
    assert_eq!(
        (&line["word"], &line["writes"]["fence_met"]),
        (&json!("failure"), &json!(null))
    );
    assert!(
        returned < 1_000 * MS,
        "a trial with no meeting is followed by the stop at once: {returned}"
    );
}

/// The planted history of the holder's wait: no trial that the issuer counted has a stop of the holder inside
/// its window. The issuer's word on the trial reads `counted` and stands from the fence on, as an issuer leaves
/// it whose fence completed and whose window's scans found no landing: by the issuer's record alone the trial
/// counts. The holder leaves its loop early behind the meeting in each of its three ways, by a line its
/// record's file refused, by a word that stops the run and by a write still owed its terminal. In each the
/// holder begins its stop, whose quiesce writes the controller disable, no sooner than the window and five
/// seconds behind the fence, so behind the window the issuer scanned, on the one clock the case steps; and the
/// holder's own side reads no counted trial: it says no `TRIAL` that reads `counted`, each `RESULT` it says and
/// each end line its record took count none, and the side ends at a status other than 0. With the wait taken
/// out of either leave of the holder's loop, a disable stands inside a window whose trial the issuer counted.
#[test]
fn no_trial_the_issuer_counted_has_a_stop_of_the_holder_inside_its_window() {
    for leave in [Leave::Refused, Leave::Stops, Leave::Owed] {
        let ended = left(leave);
        assert_eq!(
            ended.began - ended.fenced,
            WINDOW + 5_000 * MS,
            "{leave:?}: the stop began behind the fence by this, and not by the wait: inside the issuer's window"
        );
        let said: Vec<&str> = ended.said.lines().collect();
        let counted = |line: &&str| line.starts_with("TRIAL other-keys 0 counted");
        assert!(!said.iter().any(counted), "{leave:?}: {said:?}");
        let results = said.iter().filter(|line| line.starts_with("RESULT "));
        let none = |line: &&str| line.starts_with("RESULT other-keys counted=0 ");
        assert!(results.clone().all(none), "{leave:?}: {said:?}");
        assert_eq!(results.count(), usize::from(leave != Leave::Refused));
        let ends = ended.lines.iter().filter(|line| line["end"].is_object());
        let counts: Vec<_> = ends.map(|line| line["counts"][0].clone()).collect();
        let expected = vec![json!("counted=0"); usize::from(leave != Leave::Refused)];
        assert_eq!(counts, expected, "{leave:?}");
    }
}

/// A meeting whose writes in flight hold one that a controller's event ended is not counted, also beside a
/// write that the fence aborted. Of three writes behind the side's `READY`, two end with the preempt's abort
/// status and one with an abort request, generic code 0x07, or with a submission queue's deletion, generic
/// code 0x08, all in one poll: something beside the fence acted on the trial's writes, so the trial reads
/// `apart`, and its meeting counts the event apart from the two aborts and from any other status. That holds
/// with the event's terminal behind the first abort in the poll and with it ahead: one poll's terminals share
/// one reading of the clock, so their order shows no order in time.
#[test]
fn a_meeting_that_holds_a_controllers_event_beside_an_aborted_write_is_not_counted() {
    let orders = |event| {
        [
            [PREEMPT_ABORTED, event, PREEMPT_ABORTED],
            [event, PREEMPT_ABORTED, PREEMPT_ABORTED],
        ]
    };
    for ends in [0x07, 0x08].into_iter().flat_map(orders) {
        let (rig, [holder, _]) = Rig::new();
        let mut side = rig.side(1, 9, PLAN);
        let (mut table, device) = (rig.table(holder, 3), &rig.pace.devices[0]);
        let (mut trial, mut writer, tokens) = kept(&rig, &mut side, &mut table, (0, 3));
        // Posted in this order, so the poll returns the terminals in it.
        for (token, end) in tokens.iter().zip(ends) {
            device.fault(*token, Fault::Status(status(end)));
            device.release(*token);
            device.post(*token);
        }
        let rounded = writer.round(&mut table, &rig.arenas[0], &rig.pace);
        rounded.unwrap();
        assert!(writer.tokens().is_empty(), "every terminal is collected");
        let met = writer.met.map(|met| (met.in_flight, met.ready));
        assert_eq!(met, Some((3, true)), "{ends:?}");
        trial.writes = Some(writer);
        assert_eq!(side.record.trial(&trial), Word::Apart, "{ends:?}");
        assert!(side.end(), "an apart trial ends the side at status 0");
        let (_, lines) = rig.record("holder");
        let endings =
            json!({"aborted": 2, "conflict": 0, "event": 1, "none": 0, "other": 0, "success": 0});
        assert_eq!(lines[1]["writes"]["fence_met"]["endings"], endings);
        assert_eq!(
            lines[2]["counts"],
            json!(["counted=0", "apart=1", "landing=0", "failure=0"])
        );
    }
}

/// A write of the meeting that ended with any status other than success, the preempt's abort or a
/// reservation conflict takes the trial's credit, also beside a write that the fence aborted. The holder has
/// said `READY` in an earlier round and keeps two writes at the device. The fence aborts the first, generic
/// code 0x1b, and the second takes an ending of its own: the controller's abort for a power loss
/// notification, generic code 0x05, a data transfer error, generic code 0x04, an internal error, generic
/// code 0x06, or a write fault, which is no generic status. The status type reads no controller's event from
/// any of the four. Each stands in three places: behind the fence's abort in the meeting's poll, ahead of it
/// in that poll, and in a later poll. In each the meeting holds both writes and counts one under `aborted`
/// and one under `other`, and the trial reads `apart`. The controls are the endings that leave the credit.
/// Where the fence's abort ends the second write as well, or a reservation conflict does, in each of the
/// three places, and where the device serves it in a later poll, the trial reads `counted`; a conflict that
/// stands first in the poll is where the fence meets the writer, and its meeting holds the aborted write
/// alone. A later poll reads the clock a turn behind the meeting's, so the second write's end stands behind
/// the meeting's time there and at it in the meeting's own poll. Each kept write's row keeps the status that
/// ended it as the device gave it, the first the fence's abort and the second its own ending, and the side
/// says one `TRIAL` line and one `RESULT` with the word its record read. A reading that took its statuses
/// from a list would count a history whose status the list lacks, on its one aborted write, and a meeting
/// that left out a terminal ahead of the first refused completion would hold one write where the other
/// ending stands ahead.
#[test]
fn a_meeting_that_holds_another_ending_beside_an_aborted_write_is_not_counted() {
    // The write fault's raw word: status code 0x80 under status code type 2, so no generic status.
    assert_eq!(status(WRITE_FAULT), DeviceStatus::Nvme(0x0500));
    let fence = Some(PREEMPT_ABORTED);
    // The second write's ending by its name: its status as `status` takes it, or none where the device
    // serves the write.
    let ends = [
        ("power loss abort", Some(0x05)),
        ("transfer error", Some(0x04)),
        ("internal error", Some(0x06)),
        ("write fault", Some(WRITE_FAULT)),
        ("fence's abort", fence),
        ("conflict", Some(RESERVATION_CONFLICT)),
        ("success", None),
    ];
    // Each history by its ending and its place: the trial's word, the meeting's count in flight, and its
    // endings under `aborted`, `conflict`, `other` and `success`.
    let expected = [
        ("power loss abort", "behind", "apart", 2, [1, 0, 1, 0]),
        ("power loss abort", "ahead", "apart", 2, [1, 0, 1, 0]),
        ("power loss abort", "later", "apart", 2, [1, 0, 1, 0]),
        ("transfer error", "behind", "apart", 2, [1, 0, 1, 0]),
        ("transfer error", "ahead", "apart", 2, [1, 0, 1, 0]),
        ("transfer error", "later", "apart", 2, [1, 0, 1, 0]),
        ("internal error", "behind", "apart", 2, [1, 0, 1, 0]),
        ("internal error", "ahead", "apart", 2, [1, 0, 1, 0]),
        ("internal error", "later", "apart", 2, [1, 0, 1, 0]),
        ("write fault", "behind", "apart", 2, [1, 0, 1, 0]),
        ("write fault", "ahead", "apart", 2, [1, 0, 1, 0]),
        ("write fault", "later", "apart", 2, [1, 0, 1, 0]),
        ("fence's abort", "behind", "counted", 2, [2, 0, 0, 0]),
        ("fence's abort", "ahead", "counted", 2, [2, 0, 0, 0]),
        ("fence's abort", "later", "counted", 2, [2, 0, 0, 0]),
        ("conflict", "behind", "counted", 2, [1, 1, 0, 0]),
        ("conflict", "ahead", "counted", 1, [1, 0, 0, 0]),
        ("conflict", "later", "counted", 2, [1, 1, 0, 0]),
        ("success", "later", "counted", 2, [1, 0, 0, 1]),
    ];
    let mut read = Vec::new();
    for (name, end) in ends {
        // The polls of each place, each terminal as its write and that write's ending.
        let places = [
            ("behind", vec![vec![(0, fence), (1, end)]]),
            ("ahead", vec![vec![(1, end), (0, fence)]]),
            ("later", vec![vec![(0, fence)], vec![(1, end)]]),
        ];
        // A success in the meeting's poll is replaced behind the meeting, and the double would serve the
        // replacement, which is a landing: the control of a success takes the later poll alone.
        let places = places.into_iter();
        for (place, polls) in places.filter(|(place, _)| end.is_some() || *place == "later") {
            let (rig, [holder, _]) = Rig::new();
            let mut side = rig.side(1, 9, PLAN);
            let (mut table, device) = (rig.table(holder, 2), &rig.pace.devices[0]);
            let (mut trial, mut writer, tokens) = kept(&rig, &mut side, &mut table, (0, 2));
            // The kept writes stand at the device in the order of their sequence numbers.
            let flying = writer.writes.iter().filter(|write| write.end.is_none());
            let flying: Vec<usize> = flying.map(|write| write.sequence as usize).collect();
            let [first, second] = flying[..] else {
                panic!("two kept writes: {flying:?}");
            };
            for (later, poll) in polls.into_iter().enumerate() {
                // A later poll reads the clock a turn behind the meeting's; its write is still kept.
                if later > 0 {
                    rig.pace.turn();
                }
                // Posted in this order, so the poll returns the terminals in it.
                for (write, end) in poll {
                    if let Some(code) = end {
                        device.fault(tokens[write], Fault::Status(status(code)));
                    }
                    device.release(tokens[write]);
                    device.post(tokens[write]);
                }
                let rounded = writer.round(&mut table, &rig.arenas[0], &rig.pace);
                rounded.unwrap();
            }
            assert!(writer.tokens().is_empty(), "every terminal is collected");
            trial.writes = Some(writer);
            let word = side.record.trial(&trial);
            assert!(side.end(), "such a trial ends the side at status 0");
            let (_, lines) = rig.record("holder");
            let (met, rows) = (
                &lines[1]["writes"]["fence_met"],
                &lines[1]["writes"]["rows"],
            );
            let count = |ending: &str| met["endings"][ending].as_u64().expect("a count");
            assert_eq!(
                (&met["ready_ahead"], count("event"), count("none")),
                (&json!(true), 0, 0),
                "{name}, {place}"
            );
            // The double's success status stands as it prints, where the device served the second write.
            let given = |ending: Option<u16>| match ending {
                Some(code) => json!(format!("{:?}", status(code))),
                None => json!("Nvme(1)"),
            };
            assert_eq!(
                (&rows[first][5], &rows[second][5]),
                (&given(fence), &given(end)),
                "{name}, {place}: {rows}"
            );
            // The second write ended at the meeting's reading in the meeting's own poll and behind it in a
            // later poll.
            let at = met["at"].as_u64().expect("the meeting's time");
            let ended = rows[second][6].as_u64().expect("the second write's end");
            let behind = ended.checked_sub(at).expect("no end ahead of the meeting");
            assert_eq!(behind > 0, place == "later", "{name}, {place}: {rows}");
            let said = rig.said();
            let trials: Vec<&str> = said
                .lines()
                .filter(|line| line.starts_with("TRIAL "))
                .collect();
            let results: Vec<&str> = said
                .lines()
                .filter(|line| line.starts_with("RESULT "))
                .collect();
            let counted = usize::from(word == Word::Counted);
            let trial = format!("TRIAL other-keys 0 {} writes=", word.name());
            let result = format!(
                "RESULT other-keys counted={counted} apart={} landing=0 failure=0 ",
                1 - counted
            );
            assert!(
                matches!(trials[..], [line] if line.starts_with(&trial)),
                "{name}, {place}: {said}"
            );
            assert!(
                matches!(results[..], [line] if line.starts_with(&result)),
                "{name}, {place}: {said}"
            );
            let in_flight = met["in_flight"].as_u64().expect("the meeting's count");
            let counts = ["aborted", "conflict", "other", "success"].map(count);
            read.push((name, place, word.name(), in_flight, counts));
        }
    }
    assert_eq!(read, expected);
}

/// An ending beside the fence on a write set up behind the meeting is not read: it stands in that write's
/// row alone. The holder has said `READY` in an earlier round and keeps two writes at the device. One poll
/// returns the fence's abort for the first and then a success for the second, so the meeting holds both,
/// and its round sets up one write in the served unit, behind the meeting. The device ends that write with
/// a data transfer error, generic code 0x04, which is no success and does not depose. The meeting still
/// counts one write under `aborted`, one under `success` and none under `other`, the device served no write
/// behind it, and the trial reads `counted`, in its saved line as well; the one row at or behind the
/// meeting's `behind` reads `failed` with that status. A reading that took the credit for such an ending on
/// any write of the trial, and not on the meeting's writes alone, would read `apart`.
#[test]
fn an_ending_beside_the_fence_on_a_write_set_up_behind_the_meeting_is_not_read() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, device) = (rig.table(holder, 2), &rig.pace.devices[0]);
    let (mut trial, mut writer, tokens) = kept(&rig, &mut side, &mut table, (0, 2));
    device.fault(tokens[0], Fault::Status(status(PREEMPT_ABORTED)));
    // Posted in this order, so the poll returns the fence's abort and then the success.
    for token in &tokens {
        device.release(*token);
        device.post(*token);
    }
    let rounded = writer.round(&mut table, &rig.arenas[0], &rig.pace);
    rounded.unwrap();
    // The meeting's round replaced the success it took, and the device ends that write with the error.
    let replaced = device.ready(Stage::Execute);
    let [replacement] = replaced[..] else {
        panic!("one write set up behind the meeting: {replaced:?}");
    };
    device.fault(replacement, Fault::Status(status(0x04)));
    super::drained(&rig, &mut side, &mut table, &mut writer);
    trial.writes = Some(writer);
    assert_eq!(side.record.trial(&trial), Word::Counted);
    assert!(side.end(), "a counted trial ends the side at status 0");
    let (_, lines) = rig.record("holder");
    let (met, writes) = (&lines[1]["writes"]["fence_met"], &lines[1]["writes"]);
    let endings =
        json!({"aborted": 1, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 1});
    assert_eq!(
        (&lines[1]["word"], &met["in_flight"], &met["endings"]),
        (&json!("counted"), &json!(2), &endings)
    );
    assert_eq!(writes["served_behind"], json!(null));
    let behind = met["behind"]
        .as_u64()
        .expect("the first write behind the meeting");
    let rows = writes["rows"].as_array().expect("the trial's rows");
    let set_up_behind: Vec<_> = rows[behind as usize..]
        .iter()
        .map(|row| (&row[4], &row[5]))
        .collect();
    assert_eq!(
        set_up_behind,
        [(&json!("failed"), &json!("Nvme(8)"))],
        "{rows:?}"
    );
}

/// The planted history of a controller's event: a trial whose writes the fence did not end alone reads no
/// counted trial, through the holder's loop, its record and its `RESULT`. Past the twentieth millisecond the
/// holder's three writes at the device end in one poll: the first and the third with the preempt's abort
/// status, and the second with a submission queue's deletion, generic code 0x08. The issuer's word on the
/// trial reads `counted` and stands from the fence on, so by the issuer's record alone the trial counts. The
/// holder's trial reads `apart`: its line counts the event apart from the two aborts, the side says one `TRIAL`
/// line, which says `apart`, and one `RESULT`, which counts no counted trial and one apart and names the
/// SHA-256 of the record's bytes as the case read them, the record's end counts the same, and the side ends at
/// status 0
/// behind the issuer's word, as a side with an apart trial does. With the event's count taken out of the
/// reading, the two aborts alone would count the trial; a side that also said a `TRIAL` line that reads
/// `counted`, or a `RESULT` over other bytes than the record's, would pass a check for the right lines alone.
#[test]
fn a_trial_whose_write_a_controllers_event_ended_beside_the_fence_reads_no_counted_trial() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 3);
    let word = Handoff {
        trial: 0,
        seed: 9,
        holders: vec![side.nonce],
        issuer: 0x15,
        read: Word::Counted,
    };
    let file = rig.dir.join(Handoff::file_name(word.issuer, 0));
    let (device, mut fenced) = (rig.pace.devices[0].clone(), false);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let ready = device.ready(Stage::Execute);
        if now > 20 * MS && !fenced && ready.len() == 3 {
            fenced = true;
            // Posted in this order, so the first abort is where the fence meets the writer and both other
            // writes are in flight there.
            for (write, end) in ready.iter().zip([PREEMPT_ABORTED, 0x08, PREEMPT_ABORTED]) {
                device.fault(*write, Fault::Status(status(end)));
                device.post(*write);
            }
            std::fs::write(&file, format!("{}\n", word.line())).unwrap();
        }
    });
    let owed = holding(&mut side, &mut table, &rig.arenas[0], 3, pair(2));
    assert!(
        owed.is_none(),
        "every command of the trial has its terminal"
    );
    assert_eq!(settle(&mut side, &mut table, None, 50 * MS), Some(0));
    assert!(side.end(), "an apart trial ends the side at status 0");
    let (text, lines) = rig.record("holder");
    let [_, line, found, end] = lines.as_slice() else {
        panic!("a header, one trial, the word ahead of the stop and an end: {lines:?}");
    };
    let met = &line["writes"]["fence_met"];
    let endings =
        json!({"aborted": 2, "conflict": 0, "event": 1, "none": 0, "other": 0, "success": 0});
    assert_eq!(
        (&line["word"], &met["in_flight"], &met["ready_ahead"]),
        (&json!("apart"), &json!(3), &json!(true)),
        "a controller's event beside the fence's aborts"
    );
    assert_eq!(met["endings"], endings);
    let counted = found["word_ahead_of_stop"]["word"].as_str();
    assert!(
        counted.is_some_and(|word| word.ends_with(" read=counted")),
        "{found}"
    );
    assert_eq!(
        end["counts"],
        json!(["counted=0", "apart=1", "landing=0", "failure=0"])
    );
    let said = rig.said();
    let trials: Vec<&str> = said
        .lines()
        .filter(|line| line.starts_with("TRIAL "))
        .collect();
    let results: Vec<&str> = said
        .lines()
        .filter(|line| line.starts_with("RESULT "))
        .collect();
    assert!(
        matches!(trials[..], [said] if said.starts_with("TRIAL other-keys 0 apart writes=")),
        "the side says one `TRIAL` line, which reads `apart`: {said}"
    );
    let digest = hex(&Sha256::digest(text.as_bytes()));
    let counts = "counted=0 apart=1 landing=0 failure=0";
    let result = format!("RESULT other-keys {counts} record-sha256={digest}");
    assert_eq!(
        results,
        [result.as_str()],
        "the side says one `RESULT`, over the record the case read: {said}"
    );
}

/// In the restart's form the meeting is the earlier incarnation's disable, and a write that something
/// beside the fence ended in the stop's first poll takes the trial's credit, though the disable's census
/// does not hold it. Of two kept writes, the trial's third and fourth, the stop ends the fourth, which has
/// no end and is the form's witness, and the stop's first poll returns the third as ended, at the stop's own
/// reading of the clock: by a controller's event, an abort request, generic code 0x07, or a submission
/// queue's deletion, generic code 0x08, or with another status that is no success and that the fence did
/// not give, the abort for a power loss notification, generic code 0x05, a data transfer error, generic
/// code 0x04, an internal error, generic code 0x06, or a write fault, which is no generic status. That
/// write ended ahead of the disable: the meeting holds the witness alone, with nothing under `event` or
/// under `other`, the returned write's row reads `failed` with its status, and the writer's veto names it
/// by its sequence number, 2. The trial reads `apart`, where the witness alone would count it. A disable
/// that took its statuses from a list would hold no veto for a status the list lacks, and the trial would
/// read `counted`; one that counted the returned write would hold two writes in flight.
#[test]
fn an_ending_beside_the_fence_in_the_restarts_first_stop_poll_is_the_disables_veto() {
    // The ending of the write the stop's first poll returns, by its name and its status.
    let ends = [
        ("abort request", 0x07),
        ("queue deletion", 0x08),
        ("power loss abort", 0x05),
        ("transfer error", 0x04),
        ("internal error", 0x06),
        ("write fault", WRITE_FAULT),
    ];
    let mut read = Vec::new();
    for (name, end) in ends {
        let (rig, [holder, _]) = Rig::new();
        let mut side = rig.side(1, 9, PLAN);
        side.form = Form::Restart;
        let mut table = rig.table(holder, 2);
        let (mut trial, mut writer, _) = kept(&rig, &mut side, &mut table, (0, 2));
        let buffer = || rig.arenas[0].acquire(PoolKind::ReceiveWrite).unwrap();
        let [ended, stopped] = writer.tokens()[..] else {
            panic!("two kept writes");
        };
        let terminals = vec![
            Terminal::Quiesced {
                token: stopped,
                op: Operation::Write,
                buffer: buffer(),
            },
            Terminal::Failed {
                token: ended,
                op: Operation::Write,
                buffer: buffer(),
                status: status(end),
                failure: Failure::Device,
            },
        ];
        writer.stopped(terminals, 50 * MS).unwrap();
        let met = writer.met.expect("the disable meets the writer");
        let endings = writer.endings();
        let returned = &writer.writes[2];
        let row = (returned.class(), returned.end.map(|(_, status)| status));
        let veto = writer.veto.clone();
        trial.writes = Some(writer);
        let held = (met.in_flight, endings.none, (endings.event, endings.other));
        read.push((name, met.ready, held, (veto, row), trial.word()));
    }
    // The meeting holds the witness alone, with no end; the returned write is the veto, and its row keeps
    // its status.
    let expected = ends.map(|(name, end)| {
        let vetoed = (vec![2], (Class::Failed, Some(status(end))));
        (name, true, (1, 1, (0, 0)), vetoed, Word::Apart)
    });
    assert_eq!(read, expected);
}

/// Where a refused completion meets a restart's writer in the stop's first poll, the meeting is that
/// completion's and the disable takes no veto. A writer that was ready in an earlier round holds two kept
/// writes, the trial's third and fourth, and the stop's first poll returns both, at the stop's own reading
/// of the clock: the third with a data transfer error, generic code 0x04, and then the fourth with a
/// reservation conflict. The conflict is the first refused completion, so it is where the fence meets the
/// writer, and the third write ended beside the fence in the meeting's own poll: the meeting counts it as
/// in flight, under `other`, with nothing under `none` or under `event`, and its row reads `in-flight` with
/// its status. The fourth write's row reads `failed` with the conflict's status, since the device refused
/// it. The veto is empty: the meeting already holds the write that a disable's veto would name. The stop
/// returns its error of a refused completion ahead of the disable. A stop that took the first poll's marks
/// as its veto here as well would name the third write, by its sequence number, 2, in the veto beside the
/// meeting's count.
#[test]
fn a_refused_completion_in_the_restarts_stop_counts_its_polls_failure_and_leaves_the_veto_empty() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    side.form = Form::Restart;
    let mut table = rig.table(holder, 2);
    let (_, mut writer, _) = kept(&rig, &mut side, &mut table, (0, 2));
    let buffer = || rig.arenas[0].acquire(PoolKind::ReceiveWrite).unwrap();
    let [failed, refused] = writer.tokens()[..] else {
        panic!("two kept writes");
    };
    let (error, conflict) = (status(0x04), status(RESERVATION_CONFLICT));
    let terminals = vec![
        Terminal::Failed {
            token: failed,
            op: Operation::Write,
            buffer: buffer(),
            status: error,
            failure: Failure::Device,
        },
        Terminal::Failed {
            token: refused,
            op: Operation::Write,
            buffer: buffer(),
            status: conflict,
            failure: Failure::Deposed,
        },
    ];
    let fault = writer.stopped(terminals, 50 * MS);
    let met = writer.met.expect("the refused completion meets the writer");
    let endings = writer.endings();
    let held = (met.in_flight, endings.other, (endings.none, endings.event));
    let row = |at: usize| {
        let write = &writer.writes[at];
        (write.class(), write.end.map(|(_, status)| status))
    };
    // The error of the stop, the veto, the meeting's count in flight with its endings under `other` and
    // under `none` and `event`, and the class and the status of the third and of the fourth write's row.
    let read = (fault, writer.veto.clone(), held, [row(2), row(3)]);
    let refusal = "a refused completion met the writer ahead of its disable".to_owned();
    let rows = [
        (Class::InFlight, Some(error)),
        (Class::Failed, Some(conflict)),
    ];
    assert_eq!(read, (Err(refusal), Vec::new(), (1, 1, (0, 0)), rows));
}

/// A controller's event of an earlier poll is not read into the meeting, also where that poll and the
/// meeting's read the same time. Of three writes behind the side's `READY`, one ends with an abort request,
/// generic code 0x07, in a poll of its own, and the round sets a write up in its place; with the clock not
/// stepped, the next poll ends the two others with the preempt's abort status. The meeting counts the writes
/// in flight at its own poll, the two the fence aborted and the one set up in the first one's place, and no
/// event: the first write had its terminal ahead of the meeting and stands in its own row with its status. A
/// meeting that took every event at an equal reading of the clock would count four writes in flight and one
/// event, and the trial would read `apart`.
#[test]
fn a_controllers_event_of_an_earlier_poll_at_the_same_reading_is_not_in_the_meeting() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let (mut table, device) = (rig.table(holder, 3), &rig.pace.devices[0]);
    let (mut trial, mut writer, tokens) = kept(&rig, &mut side, &mut table, (0, 3));
    let end = |token: CommandToken, code: u16| {
        device.fault(token, Fault::Status(status(code)));
        device.release(token);
        device.post(token);
    };
    let reading = rig.pace.now();
    end(tokens[0], 0x07);
    let rounded = writer.round(&mut table, &rig.arenas[0], &rig.pace);
    rounded.unwrap();
    assert!(writer.met.is_none(), "an event alone meets no fence");
    end(tokens[1], PREEMPT_ABORTED);
    end(tokens[2], PREEMPT_ABORTED);
    let rounded = writer.round(&mut table, &rig.arenas[0], &rig.pace);
    rounded.unwrap();
    assert_eq!(rig.pace.now(), reading, "both polls read one time");
    let met = writer.met.map(|met| (met.at, met.in_flight, met.ready));
    assert_eq!(
        met,
        Some((reading, 3, true)),
        "the meeting counts the writes in flight at its own poll"
    );
    let endings = writer.endings();
    assert_eq!((endings.aborted, endings.event, endings.none), (2, 0, 1));
    trial.writes = Some(writer);
    assert_eq!(trial.word(), Word::Counted);
}

/// A controller's event of an earlier poll of the stop is not in a meeting at the stop. A holder's trial that
/// no fence met keeps two writes at the device past its collection, so the stop is owed both. Inside the stop
/// the device ends the first with an abort request, generic code 0x07, and a turn later the second with the
/// preempt's abort status: two calls of the stop's quiesce, so two polls. The second is where the fence meets
/// the writer, and its meeting holds the one write in flight there, which the fence aborted, and no event:
/// the first write had its terminal a poll earlier and stands in its own row with its status. A stop whose
/// polls were not told apart would count two writes in flight and one event.
#[test]
fn a_controllers_event_of_an_earlier_poll_of_the_stop_is_not_in_a_meeting_at_the_stop() {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, PLAN);
    let mut table = rig.table(holder, 2);
    let (device, stopping) = (rig.pace.devices[0].clone(), Rc::new(Cell::new(None)));
    let (since, mut kept) = (Rc::clone(&stopping), Vec::new());
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        if kept.is_empty() {
            kept = device.ready(Stage::Execute);
            kept.iter().for_each(|write| device.hold(*write));
        }
        // One write's end a turn of the stop: the event, then the fence's abort.
        for (write, end) in kept.iter().zip([0x07, PREEMPT_ABORTED]) {
            let turn = if end == 0x07 { MS } else { 2 * MS };
            if since.get().is_some_and(|stopping| now == stopping + turn) {
                device.fault(*write, Fault::Status(status(end)));
                device.release(*write);
            }
        }
    });
    let owed = holding(&mut side, &mut table, &rig.arenas[0], 2, pair(2));
    let unmet = |writer: &super::super::writer::Writer| writer.met.is_none();
    let writer = owed.as_ref().and_then(|trial| trial.writes.as_ref());
    assert!(
        writer.is_some_and(unmet) && table.report().pending == 2,
        "the stop is owed two writes that no fence met"
    );
    stopping.set(Some(rig.pace.now()));
    let quiesced = settle(&mut side, &mut table, owed, 50 * MS);
    assert!(quiesced.is_some(), "both writes ended inside the stop");
    let (_, lines) = rig.record("holder");
    let [_, _, line] = lines.as_slice() else {
        panic!("a header, the line ahead of the stop and the trial: {lines:?}");
    };
    let met = &line["writes"]["fence_met"];
    let endings =
        json!({"aborted": 1, "conflict": 0, "event": 0, "none": 0, "other": 0, "success": 0});
    assert_eq!(
        (&met["in_flight"], &met["endings"]),
        (&json!(1), &endings),
        "the meeting at the stop holds its own poll's write alone"
    );
    let rows = line["writes"]["rows"].as_array().expect("the writes' rows");
    let event = json!(format!("{:?}", status(0x07)));
    let earlier = |row: &&serde_json::Value| row[4] == json!("failed") && row[5] == event;
    assert_eq!(rows.iter().filter(earlier).count(), 1, "{rows:?}");
}

/// The last look at a stop's watchdog reads the clock, and a stop that ran to its end behind its deadline reads
/// as a failure that is kept. Each watchdog stands on a scripted clock that crossed its deadline while its worker
/// decided nothing, as where the deadline passes inside a stop's last native call. The last look latches that
/// expiry and returns it, and the supervisor is asked to contain once. A stop that returned such a watchdog
/// reads as a failure behind its proven disable, which is kept, and the supervisor is asked once more. The
/// control is a watchdog whose clock did not cross: the look ends it clean, a stop that returned it reads as
/// clean, and neither asks a containment. A drop in the look's place ends a crossed deadline with no reading
/// of the clock: no failure is returned and no containment is asked.
#[test]
fn a_stops_watchdog_takes_a_last_look_that_reads_a_deadline_passed_with_no_decision() {
    use crate::native::Asked;
    use crate::native::watchdog_tests::scripted as on_a_scripted_clock;
    let asked = Arc::new(Asked::default());
    let crossed = || {
        let (watchdog, clock) = on_a_scripted_clock(asked.clone());
        clock.cross();
        assert!(
            !watchdog.expired(),
            "the premise: the worker decided nothing"
        );
        watchdog
    };
    let expired = "the teardown outlived its watchdog's deadline";
    assert_eq!(last_look(crossed()), Err(expired.to_owned()));
    assert_eq!(asked.requests(), 1, "the look's expiry is contained");
    let Err(stopped) = stop_ended(Ok(crossed())) else {
        panic!("a stop that ran to its end behind its deadline is a failure");
    };
    let behind = "behind the proven disable, the teardown outlived its watchdog's deadline";
    assert_eq!((stopped.words.as_str(), stopped.kept), (behind, true));
    assert_eq!(asked.requests(), 2, "the stop's expiry is contained");
    let (inside, _clock) = on_a_scripted_clock(asked.clone());
    assert_eq!(last_look(inside), Ok(()));
    let (inside, _clock) = on_a_scripted_clock(asked.clone());
    assert!(stop_ended(Ok(inside)).is_ok());
    assert_eq!(
        asked.requests(),
        2,
        "a deadline that did not pass asks no containment"
    );
}
