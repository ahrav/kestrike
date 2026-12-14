use std::io::{self, Write};
use std::process::{Command, Stdio};

use super::tests::{
    Wire, attachment, endpoint, inline, release, restarted_at, turns, warm_volume_with,
};
use super::{Attachment, Custody, Handover, Unbrought, bring_up};
use crate::failover::report::alarm_tests::controls::{self, Twin};
use crate::failover::report::alarm_tests::{fired_on_entries, signal_on_entry};
use crate::failover::report::{RecoveryStatus, RefusedLoad, VolumeEntry};
use crate::failover::restart::tests::{host as a_host, volume_id};
use crate::failover::retire::Target;
use crate::failover::takeover::tests::holder_of;
use crate::host::fallback::Verdict;
use crate::host::link::{Incarnation, Link, Run, Status};
use crate::host::recover_tests::own_holds;
use crate::host::{Exit, HostGate};
use crate::storage::device::sim::Media;
use crate::storage::gate_fixture::{Control, Ticking, arena_with};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::portable::{
    ClockInput, ClockOther, ClockReason, PhysicalClock, Reading, Untrusted,
};
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::shard;
use crate::storage::warm_sim::storage;
use crate::storage::{EngineBudget, LoadCause, LoadRefusal};

const CHILD: &str = "KESTRIKE_CLOCK_LINE_CHILD";
const IN_CHILD: &str = "host::serve::clock_line_tests::a_held_bring_up_in_a_child_process_leaves_its_line_in_the_parent_s_capture_behind_the_child_s_exit";

#[derive(Debug, PartialEq)]
struct Ended {
    exit: Option<Exit>,
    load: Option<RefusedLoad>,
    reason: Option<ClockReason>,
    installed: u64,
    open: String,
    last: Option<Status>,
    unpublished: Option<Status>,
    withheld: Option<Status>,
    verdict: Option<Verdict>,
    renewed: Target,
}

fn untrusted(cause: Untrusted) -> Box<dyn PhysicalClock> {
    let (clock, script) = ScriptedClock::with_script();
    script.queue(&[Reading::untrusted(cause)]);
    clock
}

/// `incarnation` releases the restarted host's owner before returning.
fn incarnation(
    (store, registry, media): (&Shared, &Control, &Media),
    physical: Box<dyn PhysicalClock>,
    run: Run,
    sink: &mut dyn Write,
) -> Ended {
    let (arena, clock) = (arena_with(16, 9), Ticking::default());
    let mut attempts = RecoveryStatus::NO_ATTEMPT;
    let marks = (&mut attempts, 0);
    let (tenure, control) = restarted_at((store, registry, media), &arena, &clock, marks);
    let renewed = tenure.authority.session().target();
    let volume_storage = storage(1);
    let wire = Wire::new();
    let receive = wire.pool();
    let mut budget = EngineBudget::new(1 << 26);
    let link = Link::default();
    let held = Handover {
        holder: holder_of(a_host()),
        shard: shard(),
        run,
        status: &link.status,
        recovery: attempts,
        tries: 8,
        sink,
    };
    let brought = inline(|| {
        bring_up(
            &HostGate::qualified(),
            tenure,
            Attachment {
                clock: physical,
                ..attachment(&volume_storage)
            },
            endpoint(&wire, &receive),
            &mut budget,
            None,
            turns(&control),
            held,
        )
    });
    let last = *link.status.hold();
    match brought {
        Ok(owner) => {
            let warm = owner.recovery_report().warm;
            let open = owner.open_reason().to_string();
            drop(release(Custody::Owner(Box::new(owner)), &control));
            Ended {
                exit: None,
                load: None,
                reason: warm.reason,
                installed: warm.installed,
                open,
                last,
                unpublished: None,
                withheld: None,
                verdict: None,
                renewed,
            }
        }
        Err(unbrought) => {
            let load = unbrought.refused_load();
            let Custody::Owner(owner) = &unbrought.custody else {
                panic!("the bring-up returns its owner");
            };
            let warm = owner.recovery_report().warm;
            let open = owner.open_reason().to_string();
            let verdict = unbrought.verdict();
            let Unbrought {
                exit,
                custody,
                unpublished,
                withheld,
                ..
            } = *unbrought;
            drop(release(custody, &control));
            Ended {
                exit: Some(exit),
                load,
                reason: warm.reason,
                installed: warm.installed,
                open,
                last,
                unpublished: unpublished.map(|status| *status),
                withheld: withheld.map(|status| *status),
                verdict,
                renewed,
            }
        }
    }
}

fn line(tenure: Target, (pid, incarnation): Run, reason: ClockReason) -> String {
    format!(
        "line=held-load shard={} volume={} generation={} owner={} attempts={} pid={pid} incarnation={} \
         refusal=Unrestorable cause=Clock {reason}\n",
        shard().get(),
        volume_id().as_str(),
        tenure.generation.get(),
        tenure.owner.get(),
        tenure.attempts,
        incarnation.get(),
    )
}

fn held_for_the_clock(ended: &Ended, reason: ClockReason) -> VolumeEntry {
    assert_eq!(
        ended.exit,
        Some(Exit::Held {
            recovery: ended.renewed
        })
    );
    let load = ended.load.expect("the refused load");
    assert_eq!(
        (load.refusal, load.cause),
        (LoadRefusal::Unrestorable, Some(LoadCause::Clock))
    );
    assert_eq!(ended.reason, Some(reason));
    assert_eq!(
        ended.open,
        format!("LoadRefusal::Unrestorable cause=Clock {reason}")
    );
    assert_eq!(ended.unpublished, None, "the hand-over took the status");
    let entry = (ended.last)
        .and_then(|status| status.entry)
        .expect("the handed-over final status's entry");
    assert_eq!(
        (entry.load_refusal, entry.load_cause),
        (Some(LoadRefusal::Unrestorable), Some(LoadCause::Clock))
    );
    entry
}

#[test]
fn a_bring_up_held_on_a_clock_refusal_leaves_one_complete_line_in_its_caller_s_sink_behind_the_teardown()
 {
    let rows = [
        (
            Untrusted::Missing,
            ClockReason::MissingInput(ClockInput::Segment),
        ),
        (Untrusted::UnorderedWriter, ClockReason::WriterOrder),
        (
            Untrusted::NoSnapshot,
            ClockReason::Other(ClockOther::Provider(Untrusted::NoSnapshot)),
        ),
    ];
    for (cause, reason) in rows {
        let (store, media, _) = warm_volume_with(false);
        let registry = own_holds();
        let run = crate::host::link::tests::run(2);
        let mut sink = Vec::new();
        let ended = incarnation(
            (&store, &registry, &media),
            untrusted(cause),
            run,
            &mut sink,
        );
        held_for_the_clock(&ended, reason);
        let written = String::from_utf8(sink).expect("the line is text");
        assert_eq!(written, line(ended.renewed, run, reason), "{cause:?}");
        assert_eq!(written.matches('\n').count(), 1, "{cause:?}: one line");
    }
}

#[test]
fn a_held_bring_up_in_a_child_process_leaves_its_line_in_the_parent_s_capture_behind_the_child_s_exit()
 {
    let numbered = Incarnation::new(9).expect("a valid incarnation");
    let reason = ClockReason::MissingInput(ClockInput::Segment);
    if std::env::var_os(CHILD).is_some() {
        let (store, media, _) = warm_volume_with(false);
        let registry = own_holds();
        let run = (std::process::id(), numbered);
        let world = (&store, &registry, &media);
        let ended = incarnation(world, untrusted(Untrusted::Missing), run, &mut io::stderr());
        held_for_the_clock(&ended, reason);
        return;
    }
    let spawning = crate::bind::fixture::spawn_quiet();
    let child = Command::new(std::env::current_exe().expect("the test executable"))
        .args(["--exact", IN_CHILD, "--test-threads=1", "--nocapture"])
        .env(CHILD, "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the child starts");
    drop(spawning);
    let run = (child.id(), numbered);
    let (store, media, _) = warm_volume_with(false);
    let registry = own_holds();
    let mut here = Vec::new();
    let ended = incarnation(
        (&store, &registry, &media),
        untrusted(Untrusted::Missing),
        run,
        &mut here,
    );
    let expected = line(ended.renewed, run, reason);
    assert_eq!(String::from_utf8(here).expect("text"), expected);
    let output = child.wait_with_output().expect("the child's exit");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{:?}: {stdout}", output.status);
    assert!(
        stdout.contains(&format!("test {IN_CHILD} ... ok")),
        "the child ran the case: {stdout}"
    );
    let stderr = String::from_utf8(output.stderr).expect("the child's standard error is text");
    let lines: Vec<&str> = (stderr.split_inclusive('\n'))
        .filter(|line| line.starts_with("line=held-load "))
        .collect();
    assert_eq!(lines, [expected.as_str()], "{stderr}");
}

struct Refusing(usize);

impl Write for Refusing {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        self.0 += 1;
        Err(io::Error::other("the sink refuses"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Short(Vec<u8>);

impl Write for Short {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !self.0.is_empty() {
            return Err(io::Error::other("the sink is full"));
        }
        let taken = bytes.len().min(7);
        self.0.extend_from_slice(&bytes[..taken]);
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Unwinding;

impl Write for Unwinding {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        std::panic::resume_unwind(Box::new("the sink unwinds"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_failing_sink_leaves_the_same_held_status_and_hand_over() {
    let reason = ClockReason::MissingInput(ClockInput::Segment);
    let run = crate::host::link::tests::run(2);
    let held = |sink: &mut dyn Write| {
        let (store, media, _) = warm_volume_with(false);
        let registry = own_holds();
        let world = (&store, &registry, &media);
        incarnation(world, untrusted(Untrusted::Missing), run, sink)
    };
    let mut kept = Vec::new();
    let expected = held(&mut kept);
    held_for_the_clock(&expected, reason);
    let whole = line(expected.renewed, run, reason);
    assert_eq!(String::from_utf8(kept).expect("text"), whole);
    let mut refusing = Refusing(0);
    assert_eq!(held(&mut refusing), expected, "a refusing sink");
    assert_eq!(refusing.0, 1, "one write, not tried again");
    let mut short = Short(Vec::new());
    assert_eq!(
        held(&mut short),
        expected,
        "a sink that takes part of the line"
    );
    assert_eq!(short.0, whole.as_bytes()[..7], "the part it took");
    assert_eq!(held(&mut Unwinding), expected, "a sink that unwinds");
}

#[test]
fn each_fresh_attach_records_its_own_reason_alone_and_a_clean_attach_writes_no_line() {
    let (store, media, _) = warm_volume_with(false);
    let registry = own_holds();
    let world = (&store, &registry, &media);
    let run = crate::host::link::tests::run(2);
    let rows = [
        (
            Some(Untrusted::Missing),
            Some(ClockReason::MissingInput(ClockInput::Segment)),
        ),
        (
            Some(Untrusted::UnorderedWriter),
            Some(ClockReason::WriterOrder),
        ),
        (None, None),
    ];
    for (cause, reason) in rows {
        let physical = cause.map_or_else(ScriptedClock::trusted, untrusted);
        let mut sink = Vec::new();
        let ended = incarnation(world, physical, run, &mut sink);
        let written = String::from_utf8(sink).expect("text");
        match reason {
            Some(reason) => {
                held_for_the_clock(&ended, reason);
                assert_eq!(written, line(ended.renewed, run, reason), "{cause:?}");
            }
            None => {
                assert_eq!(
                    (ended.exit, ended.reason, ended.open.as_str()),
                    (None, None, "MetadataOutcome::Open")
                );
                assert!(ended.installed > 0, "the clean attach restored its pairs");
                assert_eq!(written, "", "a clean attach writes no line");
            }
        }
    }
}

#[test]
fn an_earlier_refusal_of_another_cause_under_an_untrusted_clock_records_no_reason_and_writes_no_line()
 {
    let (store, media, _) = warm_volume_with(true);
    let registry = own_holds();
    let mut sink = Vec::new();
    let run = crate::host::link::tests::run(2);
    let world = (&store, &registry, &media);
    let ended = incarnation(world, untrusted(Untrusted::Missing), run, &mut sink);
    assert_eq!(
        ended.exit,
        Some(Exit::Held {
            recovery: ended.renewed
        })
    );
    let load = ended.load.expect("the refused load");
    assert_eq!(
        (load.refusal, load.cause, ended.reason),
        (LoadRefusal::StaleWrite, Some(LoadCause::Saved), None)
    );
    assert_eq!(ended.open, "LoadRefusal::StaleWrite cause=Saved");
    assert!(
        sink.is_empty(),
        "the caller's sink is empty behind the teardown"
    );
}

#[test]
fn both_rows_fire_once_on_a_clock_refusal_s_held_entry_and_the_clock_row_stays_silent_for_another_cause()
 {
    let world = |damaged| {
        let (store, media, _) = warm_volume_with(damaged);
        (store, own_holds(), media)
    };
    let run = crate::host::link::tests::run(2);
    let (store, registry, media) = world(false);
    let reason = ClockReason::MissingInput(ClockInput::Segment);
    let clocked = incarnation(
        (&store, &registry, &media),
        untrusted(Untrusted::Missing),
        run,
        &mut Vec::new(),
    );
    let fault = held_for_the_clock(&clocked, reason);
    let (store, registry, media) = world(true);
    let saved = incarnation(
        (&store, &registry, &media),
        untrusted(Untrusted::Missing),
        run,
        &mut Vec::new(),
    );
    assert_eq!(saved.verdict, Some(Verdict::Drop), "the fallback covers it");
    let clean = (saved.withheld)
        .and_then(|status| status.entry)
        .expect("the final status the bring-up retained for the fallback");
    let pair = |entry: &VolumeEntry| (entry.load_refusal, entry.load_cause);
    let twin = Twin {
        fault: pair(&fault),
        clean: pair(&clean),
    };
    assert_eq!(twin, controls::load_refused_clock());
    assert_eq!(fired_on_entries("load-refused", &[fault]), 1);
    assert_eq!(fired_on_entries("load-refused-clock", &[fault]), 1);
    assert_eq!(
        signal_on_entry("load-refused-clock", fault),
        serde_json::json!("clock")
    );
    assert_eq!(fired_on_entries("load-refused", &[clean]), 1);
    assert_eq!(fired_on_entries("load-refused-clock", &[clean]), 0);
}
