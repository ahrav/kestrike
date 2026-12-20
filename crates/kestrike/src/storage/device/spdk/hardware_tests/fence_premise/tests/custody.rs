//! The stop's custody and the trial's credit, without hardware: what holds a case to its proven stop where an
//! output refuses a line or takes none, and what keeps a trial that the fence did not cover alone from reading
//! `counted`. The cases of a start that is not alone on one test thread, of a side's line that its output does
//! not take, of the stop's prints where standard error refuses them, of the holder's wait behind a meeting,
//! and of a meeting that holds a controller's event.

use std::cell::Cell;
use std::io::{Read, Write};
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::json;

use super::super::cases::{holder, issuer, restart};
use super::super::handoff::Handoff;
use super::super::pace::Pace;
use super::super::reading::Word;
use super::super::record::standard_output;
use super::super::session::{holding, pair, settle};
use super::refusals::at_descriptor_1;
use super::{MS, PLAN, Rig, kept, round, status};
use crate::failover::evidence::PREEMPT_ABORTED;
use crate::native::{Environment, registration_tests};
use crate::storage::device::sim::{Fault, QuiesceMode, Stage};
use crate::storage::device::spdk::hardware_tests::{
    arena_on, census, check_stopped, masks, script_disable, scripted, stop_outstanding, witness,
};
use crate::storage::owner_fixture::TestPlatform;

const TESTS: &str = "storage::device::spdk::hardware_tests::fence_premise::tests::custody";
/// The bound of one line, as the rig's texts state it: two seconds.
const BOUND: Duration = Duration::from_secs(2);
/// The time a case's child has.
const DEADLINE: Duration = Duration::from_secs(60);
/// The byte a case fills a pipe with.
const FILL: u8 = b'.';

/// A start of a hardware case that is not alone in its process on one test thread is refused at the case's
/// first statement, with nothing attached. Each of the three cases runs in children of its own, each with
/// `KESTRIKE_MAPPINGS` taken out of its environment, so a child that passes the check ends at the binding
/// step's first line, the read of that variable, with nothing bound. Started as the child helper starts every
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
        match std::env::var(CASE).as_deref() {
            Ok("holder") => holder(),
            Ok("issuer") => issuer(),
            Ok("restart") => restart(),
            other => panic!("the child names the case it starts: {other:?}"),
        }
        return;
    }
    // A child's end: whether its standard error holds the refusal with `selected`, and whether it names the
    // variable the binding step reads first.
    let ended = |child: std::io::Result<ExactChild>, selected: &str| {
        let outcome = child
            .expect("the child starts")
            .finish(Instant::now() + DEADLINE);
        let Outcome::Failed { stdout, stderr, .. } = &outcome else {
            panic!("a hardware case fails with no mappings: {outcome:?}");
        };
        let entry = stdout.iter().any(|line| line.ends_with(&entered(&id)));
        assert!(entry, "the child ran the case's body: {outcome:?}");
        let refusal =
            |line: &String| line.contains("nothing is attached") && line.contains(selected);
        let bound = |line: &String| line.contains("KESTRIKE_MAPPINGS");
        (stderr.iter().any(refusal), stderr.iter().any(bound))
    };
    for case in ["holder", "issuer", "restart"] {
        let named = [(CASE, case)];
        let alone = ExactChild::spawn_under("env", &["-u", "KESTRIKE_MAPPINGS"], &id, &named);
        assert_eq!(
            ended(alone, ""),
            (false, true),
            "{case}: alone on one test thread passes the check"
        );
        let default = ExactChild::spawn_under("sh", &["-c", DEFAULT_COUNT, "sh"], &id, &named);
        assert_eq!(
            ended(default, "test threads None"),
            (true, false),
            "{case}: the default thread count is refused"
        );
        let second = ExactChild::spawn_under("sh", &["-c", SECOND_NAME, "sh"], &id, &named);
        assert_eq!(
            ended(second, "another::case"),
            (true, false),
            "{case}: a second name is refused"
        );
    }
}

/// A pipe at its capacity whose reading end stays open and unread, and the count of bytes it holds: its writing
/// end takes no byte and returns no error. The pipe is filled through a second, non-blocking opening of its
/// writing end, so the end a case hands on stays a blocking one.
fn pipe_at_capacity() -> (std::io::PipeReader, std::io::PipeWriter, usize) {
    let (reader, writer) = std::io::pipe().unwrap();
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

/// Takes every byte `reader`'s pipe holds, through a second, non-blocking opening of its reading end.
fn drained(reader: &std::io::PipeReader) -> Vec<u8> {
    let again = format!("/proc/self/fd/{}", reader.as_raw_fd());
    let mut draining = std::fs::OpenOptions::new();
    draining.read(true).custom_flags(libc::O_NONBLOCK);
    let (mut draining, mut bytes) = (draining.open(again).unwrap(), Vec::new());
    let ended = draining.read_to_end(&mut bytes);
    let ended = ended.expect_err("a pipe whose writing end is open has no end");
    assert_eq!(ended.kind(), std::io::ErrorKind::WouldBlock);
    bytes
}

/// A side whose output takes no line latches the refusal within the bound and still reaches its stop. The side's
/// output is opened as the case on the bound volume opens it, a duplicate of descriptor 1, which here is a pipe
/// at its capacity with its reading end open and unread: a write to it neither returns nor fails. The holder's
/// first line, its `READY`, is given up at the bound and latched as the output's refusal with the bound in its
/// words; the trial fails with that refusal, the record's file takes the trial's line and the end, the side
/// says nothing more and ends at a status other than 0, the stop's quiesce is proven and the table gives its
/// driver back. The pipe holds no byte of the side. The case runs in a child of its own, which reserves the
/// process-wide descriptor.
#[test]
fn a_side_whose_output_takes_no_line_latches_the_refusal_within_the_bound_and_reaches_its_stop() {
    let name = "a_side_whose_output_takes_no_line_latches_the_refusal_within_the_bound_and_reaches_its_stop";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (rig, [holder, _]) = Rig::new();
        let mut table = rig.table(holder, 2);
        let (reader, writer, filled) = pipe_at_capacity();
        let ended = at_descriptor_1(Some(writer.as_fd()), || {
            let output = standard_output().expect("descriptor 1 is duplicated");
            let mut side = rig.side_saying(1, 9, PLAN, Box::new(output));
            let saying = Instant::now();
            let owed = holding(&mut side, &mut table, &rig.arenas[0], 2, pair(2));
            let waited = saying.elapsed();
            assert!(
                owed.is_none(),
                "every command of the trial has its terminal"
            );
            let quiesced = settle(&mut side, &mut table, None, 50 * MS);
            let clean = side.end();
            let refused = side.record.refused().map(str::to_owned);
            (waited, quiesced, clean, refused)
        });
        let (waited, quiesced, clean, refused) = ended;
        let refused = refused.expect("an output that takes no line is a refused line");
        let output = refused.starts_with("the side's output refused a line of ");
        assert!(
            output && refused.ends_with(": the write did not end within 2s"),
            "{refused}"
        );
        assert!(
            waited >= BOUND && waited < 3 * BOUND,
            "the line is given up at its bound: {waited:?}"
        );
        assert_eq!((quiesced, clean), (Some(0), false));
        assert!(table.release_idle().is_ok(), "the side reached its stop");
        let (_, lines) = rig.record("holder");
        let [_, line, end] = lines.as_slice() else {
            panic!("a header, the trial's line and the end: {lines:?}");
        };
        assert_eq!(
            (&line["word"], &line["fault"]),
            (&json!("failure"), &json!(refused))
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
/// that refuses every write: the witness's line is a write whose refusal is dropped, so the witness returns
/// its count of eight, and the stop that follows, each of whose lines is refused the same way, certifies the
/// disable and ends each command once. An unwind there would end the process with the commands outstanding.
/// The case runs in a child of its own, whose standard error it repoints.
#[test]
fn the_witness_returns_where_standard_error_refuses_its_line_and_the_stop_is_proven() {
    let name = "the_witness_returns_where_standard_error_refuses_its_line_and_the_stop_is_proven";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let mut registration = registration_tests::ready(&env, &arena);
        let address = "scripted:witness-refused-diagnostics";
        let (mut table, tokens) = scripted(&arena, &mut registration, address);
        script_disable(1);
        let mut out = Vec::with_capacity(tokens.len());
        let full = std::fs::OpenOptions::new().write(true).open("/dev/full");
        let full = full.expect("the device that refuses every write");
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
        let mut registration = registration_tests::ready(&env, &arena);
        let address = "scripted:stop-read-diagnostics";
        let (mut table, tokens) = scripted(&arena, &mut registration, address);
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

/// The twin of the side's case at descriptor 2: a stop whose standard error takes no line spends one bound and
/// is proven. Over the scripted driver the disable reads unproven eight times ahead of its proving read, so
/// eleven of the stop's lines are due: the first stop call's, one of the registers for each of the nine
/// reads, and the stop's returns. Standard error is a pipe at its capacity with its reading end open and
/// unread, where a write neither returns nor fails. The first stop call's line is given up at its bound, and
/// behind it the stop writes none: the stop is proven within three bounds, where a bound for each line would
/// be twenty-two seconds, each command ends once, and the pipe holds no byte of a diagnostic. The witness is
/// taken ahead of the repointing. The case runs in a child of its own, whose standard error it repoints.
#[test]
fn a_stop_whose_standard_error_takes_no_line_spends_one_bound_and_is_proven() {
    let name = "a_stop_whose_standard_error_takes_no_line_spends_one_bound_and_is_proven";
    crate::exact_child::run(&format!("{TESTS}::{name}"), DEADLINE, || {
        let (env, arena) = (
            Environment::detached(),
            arena_on(TestPlatform::heap(4096), 16, 5),
        );
        let mut registration = registration_tests::ready(&env, &arena);
        let address = "scripted:stop-unread-diagnostics";
        let (mut table, tokens) = scripted(&arena, &mut registration, address);
        script_disable(8);
        let mut out = Vec::with_capacity(tokens.len());
        assert_eq!(witness(&mut table, &mut out), Ok(8));
        let (reader, writer, filled) = pipe_at_capacity();
        let stopping = Instant::now();
        let ran = crate::exact_child::on_standard_error(writer.as_fd(), || {
            stop_outstanding(&mut table, &arena, &mut out, || true)
        });
        let spent = stopping.elapsed();
        let stopped = ran.expect("the stop returns where standard error takes no line");
        let stopped = stopped.expect("the stop is proven");
        check_stopped(&stopped, &tokens);
        assert_eq!(
            stopped.reports.len(),
            9,
            "eight unproven reads and the proof"
        );
        assert!(
            spent >= BOUND && spent < 3 * BOUND,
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
    });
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
/// thirty seconds, and the controller's reset then proves the stop.
fn left(leave: Leave) -> Left {
    let (rig, [holder, _]) = Rig::new();
    let mut side = rig.side(1, 9, (WINDOW, PLAN.1));
    let mut table = rig.table(holder, 2);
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
    let (at, mut kept) = (Rc::clone(&fenced), None);
    *rig.pace.script.borrow_mut() = Box::new(move |now| {
        let ready = device.ready(Stage::Execute);
        match (at.get(), kept) {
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
                kept = ready.first().copied();
                kept.iter().for_each(|write| device.hold(*write));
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
        said: rig.said(),
        lines: rig.record("holder").1,
    }
}

/// A holder whose last trial holds a meeting begins its stop no sooner than the window and five seconds behind
/// that meeting, also where it leaves its loop early. The stop writes a controller disable, and inside the
/// issuer's window that would be a second act on the write attempts the fence is to end. A holder whose
/// record's file refuses the trial's line, and one whose trial ends with a write still owed its terminal,
/// each leave the loop no sooner than that wait; the second is kept back for the stop, the first is not.
#[test]
fn a_holder_that_leaves_its_loop_behind_a_meeting_begins_its_stop_no_sooner_than_its_wait() {
    for leave in [Leave::Refused, Leave::Owed] {
        let left = left(leave);
        assert_eq!(left.owed, leave == Leave::Owed, "{leave:?}");
        assert!(
            left.began >= left.fenced + WINDOW + 5_000 * MS,
            "{leave:?}: the stop began {} ns behind the fence",
            left.began - left.fenced
        );
    }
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
        let left = left(leave);
        assert!(
            left.began >= left.fenced + WINDOW + 5_000 * MS,
            "{leave:?}: the stop began {} ns behind the fence, inside the issuer's window",
            left.began - left.fenced
        );
        let said: Vec<&str> = left.said.lines().collect();
        let counted = |line: &&str| line.starts_with("TRIAL other-keys 0 counted");
        assert!(!said.iter().any(counted), "{leave:?}: {said:?}");
        let results = said.iter().filter(|line| line.starts_with("RESULT "));
        let none = |line: &&str| line.starts_with("RESULT other-keys counted=0 ");
        assert!(results.clone().all(none), "{leave:?}: {said:?}");
        assert_eq!(results.count(), usize::from(leave != Leave::Refused));
        let ends = left.lines.iter().filter(|line| line["end"].is_object());
        let counts: Vec<_> = ends.map(|line| line["counts"][0].clone()).collect();
        let expected = vec![json!("counted=0"); usize::from(leave != Leave::Refused)];
        assert_eq!(counts, expected, "{leave:?}");
    }
}

/// A meeting whose writes in flight hold one that a controller's event ended is not counted, also beside a
/// write that the fence aborted. Of three writes behind the side's `READY`, the first and the third end with
/// the preempt's abort status and the second with an abort request, generic code 0x07, or with a submission
/// queue's deletion, generic code 0x08: something beside the fence acted on the trial's writes, so the trial
/// reads `apart`, and its meeting counts the event apart from the two aborts and from any other status.
#[test]
fn a_meeting_that_holds_a_controllers_event_beside_an_aborted_write_is_not_counted() {
    for event in [0x07, 0x08] {
        let (rig, [holder, _]) = Rig::new();
        let mut side = rig.side(1, 9, PLAN);
        let (mut table, device) = (rig.table(holder, 3), &rig.pace.devices[0]);
        let (mut trial, mut writer, tokens) = kept(&rig, &mut side, &mut table, (0, 3));
        for (token, end) in tokens.iter().zip([PREEMPT_ABORTED, event, PREEMPT_ABORTED]) {
            device.fault(*token, Fault::Status(status(end)));
            device.release(*token);
        }
        round(&rig, &mut writer, &mut table);
        assert!(writer.tokens().is_empty(), "every terminal is collected");
        let met = writer.met.map(|met| (met.in_flight, met.ready));
        assert_eq!(met, Some((3, true)), "the abort status deposes");
        trial.writes = Some(writer);
        assert_eq!(side.record.trial(&trial), Word::Apart, "{event:#04x}");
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

/// The planted history of a controller's event: a trial whose writes the fence did not end alone reads no
/// counted trial, through the holder's loop, its record and its `RESULT`. Past the twentieth millisecond the
/// holder's three writes at the device end in one poll: the first and the third with the preempt's abort
/// status, and the second with a submission queue's deletion, generic code 0x08. The issuer's word on the
/// trial reads `counted` and stands from the fence on, so by the issuer's record alone the trial counts. The
/// holder's trial reads `apart`: its line counts the event apart from the two aborts, its `TRIAL` line says
/// `apart`, the record's end and `RESULT` count no counted trial and one apart, and the side ends at status 0
/// behind the issuer's word, as a side with an apart trial does. With the event's count taken out of the
/// reading, the two aborts alone would count the trial.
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
    let (_, lines) = rig.record("holder");
    let [_, line, found, end] = lines.as_slice() else {
        panic!("a header, one trial, the word ahead of the stop and an end: {lines:?}");
    };
    let met = &line["writes"]["fence_met"];
    let endings =
        json!({"aborted": 2, "conflict": 0, "event": 1, "none": 0, "other": 0, "success": 0});
    assert_eq!(
        (&line["word"], &met["in_flight"], &met["endings"]),
        (&json!("apart"), &json!(3), &endings),
        "a controller's event beside the fence's aborts"
    );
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
    let trial = said.contains("\nTRIAL other-keys 0 apart writes=");
    let result = said.contains("\nRESULT other-keys counted=0 apart=1 landing=0 failure=0 ");
    assert!(trial && result, "{said}");
}
