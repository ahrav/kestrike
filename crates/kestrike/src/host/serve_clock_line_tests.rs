use std::io::{self, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::tests::{
    Wire, attachment, endpoint, inline, release, restarted_at, turns, warm_volume_with,
};
use super::{Attachment, Custody, Handover, Unbrought, bring_up};
use crate::exact_child::{self, ExactChild};
use crate::failover::records::{ShardRecord, VolumeRecord};
use crate::failover::report::alarm_tests::controls::{self, Twin};
use crate::failover::report::alarm_tests::{fired_on_entries, signal_on_entry};
use crate::failover::report::{ClockClass, Observed, RecoveryStatus, RefusedLoad, VolumeEntry};
use crate::failover::restart::tests::{host as a_host, volume_id};
use crate::failover::retire::Target;
use crate::failover::takeover::tests::holder_of;
use crate::host::fallback::Verdict;
use crate::host::link::tests::run;
use crate::host::link::{Incarnation, Link, Run, Status, StatusCell};
use crate::host::recover_tests::own_holds;
use crate::host::time_namespace::Source;
use crate::host::{Exit, HostGate};
use crate::storage::device::sim::Media;
use crate::storage::gate_fixture::{Control, Ticking, arena_with};
use crate::storage::portable::scripted::ScriptedClock;
use crate::storage::portable::{
    ClockContractFailure, ClockInput, ClockOther, ClockReason, PhysicalClock, ProviderCause,
    Reading, Trust, Untrusted,
};
use crate::storage::store::Key;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, shard};
use crate::storage::warm_sim::storage;
use crate::storage::{EngineBudget, LoadCause, LoadRefusal};

const IN_CHILD: &str = "host::serve::clock_line_tests::a_held_bring_up_in_a_child_process_leaves_its_line_in_the_parent_s_capture_behind_the_child_s_exit";
const RETURNED: &str = "the bring-up returned";
const KEYS: [&str; 12] = [
    "line",
    "shard",
    "volume",
    "generation",
    "owner",
    "attempts",
    "pid",
    "incarnation",
    "refusal",
    "cause",
    "reason",
    "sub_reason",
];

#[derive(Debug, PartialEq)]
struct Ended {
    exit: Option<Exit>,
    load: Option<RefusedLoad>,
    reason: Option<ClockReason>,
    /// The owner's own report entry at the bring-up's end, `None` where the owner holds no recorded view.
    owned: Option<VolumeEntry>,
    installed: u64,
    open: String,
    last: Option<Status>,
    unpublished: Option<Status>,
    withheld: Option<Status>,
    verdict: Option<Verdict>,
    renewed: Target,
}

type World = (Shared, Control, Media);

fn world(damaged: bool) -> World {
    let (store, media, _) = warm_volume_with(damaged);
    (store, own_holds(), media)
}

fn untrusted(cause: Untrusted) -> Box<dyn PhysicalClock> {
    reads(Reading::untrusted(cause))
}

fn reads(reading: Reading) -> Box<dyn PhysicalClock> {
    let (clock, script) = ScriptedClock::with_script();
    script.queue(&[reading]);
    clock
}

fn provider(cause: Untrusted) -> ClockReason {
    ClockReason::Other(ClockOther::Provider(
        ProviderCause::new(cause).expect("a provider cause"),
    ))
}

/// `incarnation` releases the restarted host's owner before returning.
fn incarnation(
    (store, registry, media): &World,
    physical: Box<dyn PhysicalClock>,
    run: Run,
    sink: &mut dyn Write,
) -> Ended {
    let link = Link::default();
    incarnation_on(
        (store, registry, media),
        physical,
        run,
        (sink, &link),
        false,
    )
}

fn incarnation_on(
    parts: (&Shared, &Control, &Media),
    physical: Box<dyn PhysicalClock>,
    run: Run,
    held: (&mut dyn Write, &Link),
    taken: bool,
) -> Ended {
    incarnation_named(parts, physical, run, held, taken, holder_of(a_host()))
}

/// [`incarnation_on`] under a hand-over that names `holder`, where the cases' own names the session's volume.
fn incarnation_named(
    (store, registry, media): (&Shared, &Control, &Media),
    physical: Box<dyn PhysicalClock>,
    run: Run,
    (sink, link): (&mut dyn Write, &Link),
    taken: bool,
    holder: crate::failover::poll::Holder,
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
    let held = Handover {
        holder,
        shard: shard(),
        run,
        ended: None,
        status: &link.status,
        recovery: attempts,
        tries: 8,
        sink,
    };
    let taking = taken.then(|| link.status.hold());
    let brought = inline(|| {
        bring_up(
            (&HostGate::qualified(), &Source::INITIAL),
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
    drop(taking);
    let last = *link.status.hold();
    let (exit, load, verdict, unpublished, withheld, owner) = match brought {
        Ok(owner) => (
            None,
            None,
            None,
            None,
            None,
            Custody::Owner(Box::new(owner)),
        ),
        Err(unbrought) => {
            let load = unbrought.refused_load();
            let verdict = unbrought.verdict();
            let Unbrought {
                exit,
                custody,
                unpublished,
                withheld,
                ..
            } = *unbrought;
            let (unpublished, withheld) = (unpublished.map(|s| *s), withheld.map(|s| *s));
            (Some(exit), load, verdict, unpublished, withheld, custody)
        }
    };
    let mut owner = owner;
    let Custody::Owner(kept) = &mut owner else {
        panic!("the bring-up returns its owner");
    };
    let (warm, open) = (kept.recovery_report().warm, kept.open_reason().to_string());
    // The owner's entry needs a recorded view: the shard record and the active volume's record, read here.
    let mut reads = client(store);
    let shard = reads
        .read::<ShardRecord>(Key::Shard(shard()))
        .expect("the shard record");
    let active = shard.value().active;
    let volume = reads.read::<VolumeRecord>(Key::Volume(active));
    kept.observe_shard_view(active, Some(&shard), volume.ok().as_ref(), None, 0);
    let owned = kept.report_entry(0, &Observed::UNAVAILABLE);
    drop(release(owner, &control));
    Ended {
        exit,
        load,
        reason: warm.reason,
        owned,
        installed: warm.installed,
        open,
        last,
        unpublished,
        withheld,
        verdict,
        renewed,
    }
}

fn line(tenure: Target, (pid, incarnation): Run, reason: ClockReason) -> String {
    let values = [
        "held-load".to_owned(),
        shard().get().to_string(),
        volume_id().as_str().to_owned(),
        tenure.generation.get().to_string(),
        tenure.owner.get().to_string(),
        tenure.attempts.to_string(),
        pid.to_string(),
        incarnation.get().to_string(),
        "Unrestorable".to_owned(),
        "Clock".to_owned(),
    ];
    let fields = KEYS
        .iter()
        .zip(values)
        .map(|(key, value)| format!("{key}={value}"));
    format!("{} {reason}\n", fields.collect::<Vec<_>>().join(" "))
}

fn keys_in_order(written: &str) {
    let fields: Vec<(&str, &str)> = (written.trim_end_matches('\n').split(' '))
        .map(|field| field.split_once('=').expect("a key=value field"))
        .collect();
    let keys: Vec<&str> = fields.iter().map(|(key, _)| *key).collect();
    assert_eq!(keys, KEYS, "{written}");
    for (key, value) in fields {
        assert!(!value.is_empty() && !value.contains('='), "{key}={value}");
    }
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
        (Some(LoadRefusal::Unrestorable), Some(LoadCause::Clock))
    );
    assert_eq!(ended.reason, Some(reason));
    assert_eq!(
        ended.open,
        format!("LoadRefusal::Unrestorable cause=Clock {reason}")
    );
    let status = ended.last.or(ended.unpublished);
    let entry = (status.and_then(|status| status.entry)).expect("the final status's entry");
    assert_eq!(
        (entry.load_refusal, entry.load_cause),
        (Some(LoadRefusal::Unrestorable), Some(LoadCause::Clock))
    );
    entry
}

#[test]
fn a_bring_up_held_on_a_clock_refusal_leaves_one_complete_line_in_its_caller_s_sink_behind_the_teardown()
 {
    let past = Reading {
        earliest: 1_000_000_000,
        latest: 1_002_000_000,
        trust: Trust::Trusted,
    };
    let rows = [
        (
            untrusted(Untrusted::Missing),
            ClockReason::MissingInput(ClockInput::Segment),
            "reason=MissingInput sub_reason=Missing",
        ),
        (
            untrusted(Untrusted::UnorderedWriter),
            ClockReason::WriterOrder,
            "reason=WriterOrder sub_reason=UnorderedWriter",
        ),
        (
            untrusted(Untrusted::NoSnapshot),
            provider(Untrusted::NoSnapshot),
            "reason=Other sub_reason=NoSnapshot",
        ),
        (
            reads(past),
            ClockReason::Other(ClockOther::BackwardStep),
            "reason=Other sub_reason=BackwardStep",
        ),
    ];
    for (physical, reason, printed) in rows {
        let world = world(false);
        let run = run(2);
        let mut sink = Vec::new();
        let ended = incarnation(&world, physical, run, &mut sink);
        held_for_the_clock(&ended, reason);
        assert_eq!(
            ended.unpublished, None,
            "{reason}: the hand-over took the status"
        );
        let written = String::from_utf8(sink).expect("the line is text");
        assert_eq!(written, line(ended.renewed, run, reason), "{reason}");
        assert!(
            written.ends_with(&format!(" cause=Clock {printed}\n")),
            "{written}"
        );
        assert_eq!(written.matches('\n').count(), 1, "{reason}: one line");
        keys_in_order(&written);
    }
}

/// A bring-up held on a clock refusal under a hand-over that names another volume than its session leaves no
/// line and offers no final status. Each row restarts over the same records and holds on an absent clock
/// segment. Under the hand-over that names the session's volume, the control, the sink takes the one line and
/// the cell the final status. Under a hand-over whose holder stands on another volume the rise ends as the
/// control does, with the same exit, refused load, open reason and verdict of the fallback, while the sink
/// takes no byte, the cell holds no status, and none comes back unpublished or withheld: the line's `shard=` and
/// `volume=` are the hand-over's, and its `generation=`, `owner=` and `attempts=` the session's, so a line
/// under such a hand-over would name a volume that the session which refused never examined. A reader of the
/// stream finds the refusal in the open reason of the incarnation's end. An `ended_short` that writes the line
/// and builds the status under the hand-over's names as the caller gave them fails the second row.
#[test]
fn a_clock_refusal_under_a_hand_over_of_another_volume_leaves_no_line_and_no_final_status() {
    use crate::failover::records::VolumeId;
    use crate::failover::takeover::tests::holder_on;
    let reason = ClockReason::MissingInput(ClockInput::Segment);
    let own = holder_of(a_host());
    let other = holder_on(
        VolumeId::new("vol-0fedcba9876543210").unwrap(),
        own.host,
        own.instance,
    );
    assert_ne!(other.volume, own.volume, "premise: another volume");
    let mut ends = Vec::new();
    for (row, holder, offered) in [
        ("the session's volume", own, true),
        ("another volume", other, false),
    ] {
        let (store, registry, media) = world(false);
        let (run, link, mut sink) = (run(2), Link::default(), Vec::new());
        let physical = untrusted(Untrusted::Missing);
        let parts = (&store, &registry, &media);
        let ended = incarnation_named(parts, physical, run, (&mut sink, &link), false, holder);
        assert_eq!(
            ended.exit,
            Some(Exit::Held {
                recovery: ended.renewed
            }),
            "{row}"
        );
        assert_eq!(ended.reason, Some(reason), "{row}");
        let written = String::from_utf8(sink).expect("the line is text");
        let expected = match offered {
            true => line(ended.renewed, run, reason),
            false => String::new(),
        };
        assert_eq!(written, expected, "{row}: the sink");
        // A final status carries its exit's label; a status of the rise's progress carries none.
        let last = ended.last.filter(|status| status.ended.is_some());
        assert_eq!(
            (last.is_some(), ended.unpublished, ended.withheld),
            (offered, None, None),
            "{row}: the final status"
        );
        ends.push((ended.exit, ended.load, ended.open, ended.verdict));
    }
    assert_eq!(
        ends[0], ends[1],
        "the exit, the refused load, the open reason and the verdict are the same under each hand-over"
    );
}

/// A warm load the recovery clock refuses reports the class of its reason, for each of the four classes: an absent
/// segment reads `missing-input`, an unordered writer `writer-order`, a trusted reading with reversed bounds
/// `contract` and a provider cause of no class of its own `other`. The owner's own entry and the final entry of
/// the held bring-up both read the refusal `unrestorable`, the cause `clock` and that class; the held entry
/// encodes and decodes to itself; and the report that seals it is accepted, reads the cause at the row's signal
/// and fires `load-refused-clock` once. A producer that fills the class from another source than the load's
/// recorded reason, or leaves it out of either entry, fails the comparison for its class.
#[test]
fn a_clock_refusal_of_each_class_reads_its_class_in_the_owner_s_entry_and_in_the_sealed_held_entry()
{
    let reversed = Reading {
        earliest: 1_002_000_000,
        latest: 1_000_000_000,
        trust: Trust::Trusted,
    };
    let rows = [
        (
            untrusted(Untrusted::Missing),
            ClockReason::MissingInput(ClockInput::Segment),
            ClockClass::MissingInput,
        ),
        (
            untrusted(Untrusted::UnorderedWriter),
            ClockReason::WriterOrder,
            ClockClass::WriterOrder,
        ),
        (
            reads(reversed),
            ClockReason::Contract(ClockContractFailure::WidthExceeded),
            ClockClass::Contract,
        ),
        (
            untrusted(Untrusted::NoSnapshot),
            provider(Untrusted::NoSnapshot),
            ClockClass::Other,
        ),
    ];
    let clocked = |class| {
        (
            Some(LoadRefusal::Unrestorable),
            Some(LoadCause::Clock),
            Some(class),
        )
    };
    let labels = |entry: &VolumeEntry| (entry.load_refusal, entry.load_cause, entry.clock_class);
    for (physical, reason, class) in rows {
        let ended = incarnation(&world(false), physical, run(2), &mut Vec::new());
        let held = held_for_the_clock(&ended, reason);
        assert_eq!(ended.load.and_then(|load| load.class), Some(class));
        assert_eq!(labels(&held), clocked(class), "{reason}: the held entry");
        let owned = ended.owned.expect("the owner's own entry");
        assert_eq!(
            labels(&owned),
            clocked(class),
            "{reason}: the owner's entry"
        );
        let bytes = held.encode().expect("the held entry encodes");
        assert_eq!(VolumeEntry::decode(&bytes), Ok(held), "{reason}");
        assert_eq!(
            signal_on_entry("load-refused-clock", held),
            serde_json::json!("clock"),
            "{reason}: the sealed report is accepted and reads the cause"
        );
        assert_eq!(
            fired_on_entries("load-refused-clock", &[held]),
            1,
            "{reason}"
        );
    }
}

struct Watching<'c> {
    cell: &'c StatusCell,
    written: Vec<u8>,
    seen: Option<Option<Status>>,
    calls: usize,
}

impl Write for Watching<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.calls += 1;
        self.seen.get_or_insert(*self.cell.hold());
        self.written.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn the_line_is_written_ahead_of_the_hand_over_and_a_failed_hand_over_returns_the_same_status() {
    let reason = ClockReason::MissingInput(ClockInput::Segment);
    let run = run(2);
    let (store, registry, media) = world(false);
    let link = Link::default();
    let mut watching = Watching {
        cell: &link.status,
        written: Vec::new(),
        seen: None,
        calls: 0,
    };
    let parts = (&store, &registry, &media);
    let physical = untrusted(Untrusted::Missing);
    let handed = incarnation_on(parts, physical, run, (&mut watching, &link), false);
    held_for_the_clock(&handed, reason);
    assert_eq!(
        watching.seen,
        Some(None),
        "the cell holds no status at the write"
    );
    assert_eq!(watching.calls, 1, "one write call");
    assert_eq!((handed.last.is_some(), handed.unpublished), (true, None));
    let written = String::from_utf8(watching.written).expect("text");
    assert_eq!(written, line(handed.renewed, run, reason));
    let (store, registry, media) = world(false);
    let link = Link::default();
    let mut sink = Vec::new();
    let parts = (&store, &registry, &media);
    let physical = untrusted(Untrusted::Missing);
    let kept = incarnation_on(parts, physical, run, (&mut sink, &link), true);
    held_for_the_clock(&kept, reason);
    assert_eq!(kept.last, None, "every try of the hand-over was refused");
    assert_eq!(
        kept.unpublished, handed.last,
        "the same final status comes back unpublished"
    );
    assert_eq!(String::from_utf8(sink).expect("text"), written);
}

#[test]
fn a_held_bring_up_in_a_child_process_leaves_its_line_in_the_parent_s_capture_behind_the_child_s_exit()
 {
    let numbered = Incarnation::new(9).expect("a valid incarnation");
    let reason = ClockReason::MissingInput(ClockInput::Segment);
    if exact_child::is_child(IN_CHILD) {
        exact_child::report(&exact_child::entered(IN_CHILD));
        let run = (std::process::id(), numbered);
        let world = world(false);
        let ended = incarnation(
            &world,
            untrusted(Untrusted::Missing),
            run,
            &mut io::stderr(),
        );
        held_for_the_clock(&ended, reason);
        // The supervisor splits the capture at each line feed. The held line equals the parent's
        // expectation only where its own line feed separates it from this line.
        eprintln!("{RETURNED}");
        return;
    }
    let child = ExactChild::spawn(IN_CHILD, &[]).expect("the child starts");
    let run = (child.id(), numbered);
    let (outcome, stderr) = child.finish_observed(Instant::now() + Duration::from_secs(60));
    assert!(
        exact_child::credited(IN_CHILD, &outcome),
        "the child ran the case: {outcome:?}"
    );
    let returned = stderr.iter().position(|line| line == RETURNED);
    let ahead = returned.map(|returned| {
        (stderr.iter().take(returned).map(String::as_str))
            .filter(|line| line.starts_with("line=held-load "))
            .collect::<Vec<&str>>()
    });
    let world = world(false);
    let ended = incarnation(&world, untrusted(Untrusted::Missing), run, &mut Vec::new());
    assert_eq!(
        ahead,
        Some(vec![
            line(ended.renewed, run, reason).trim_end_matches('\n')
        ]),
        "one held line ahead of the child's closing line: {stderr:?}"
    );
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

struct Interrupting(usize);

impl Write for Interrupting {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        self.0 += 1;
        if self.0 > 64 {
            std::panic::resume_unwind(Box::new("the sink was called past its bound"));
        }
        Err(io::ErrorKind::Interrupted.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Short(Vec<u8>, usize);

impl Write for Short {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.1 += 1;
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

struct Unwinding(usize);

impl Write for Unwinding {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        self.0 += 1;
        std::panic::resume_unwind(Box::new("the sink unwinds"))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The payload of an error that counts its drops and unwinds as it drops.
#[derive(Debug)]
pub(crate) struct Dropping(pub(crate) Arc<AtomicUsize>);

impl std::fmt::Display for Dropping {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the sink's error")
    }
}

impl std::error::Error for Dropping {}

impl Drop for Dropping {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
        std::panic::resume_unwind(Box::new("the sink's error unwinds as it drops"));
    }
}

struct Erring(usize, Arc<AtomicUsize>);

impl Write for Erring {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        self.0 += 1;
        Err(io::Error::other(Dropping(Arc::clone(&self.1))))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_failing_sink_leaves_the_same_held_status_and_hand_over() {
    let reason = ClockReason::MissingInput(ClockInput::Segment);
    let run = run(2);
    let held = |sink: &mut dyn Write| {
        let world = world(false);
        incarnation(&world, untrusted(Untrusted::Missing), run, sink)
    };
    let mut kept = Vec::new();
    let expected = held(&mut kept);
    held_for_the_clock(&expected, reason);
    assert_eq!(
        expected.unpublished, None,
        "the baseline's hand-over took the status"
    );
    let whole = line(expected.renewed, run, reason);
    assert_eq!(String::from_utf8(kept).expect("text"), whole);
    let mut refusing = Refusing(0);
    assert_eq!(held(&mut refusing), expected, "a refusing sink");
    assert_eq!(refusing.0, 1, "one write, not tried again");
    let mut interrupting = Interrupting(0);
    assert_eq!(held(&mut interrupting), expected, "an interrupted sink");
    assert_eq!(interrupting.0, 1, "an interrupted write is not tried again");
    let mut short = Short(Vec::new(), 0);
    assert_eq!(
        held(&mut short),
        expected,
        "a sink that takes part of the line"
    );
    assert_eq!(
        (short.0.as_slice(), short.1),
        (&whole.as_bytes()[..7], 1),
        "the part it took, and no write for the rest"
    );
    let mut unwinding = Unwinding(0);
    assert_eq!(held(&mut unwinding), expected, "a sink that unwinds");
    assert_eq!(unwinding.0, 1, "an unwound write is not tried again");
    let mut erring = Erring(0, Arc::default());
    assert_eq!(
        held(&mut erring),
        expected,
        "a sink whose error unwinds as it drops"
    );
    assert_eq!(
        (erring.0, erring.1.load(Ordering::SeqCst)),
        (1, 1),
        "one write, and its error dropped inside the bring-up"
    );
}

#[test]
fn each_fresh_attach_records_its_own_reason_alone_and_a_clean_attach_writes_no_line() {
    let world = world(false);
    let run = run(2);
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
        let ended = incarnation(&world, physical, run, &mut sink);
        let written = String::from_utf8(sink).expect("text");
        match reason {
            Some(reason) => {
                held_for_the_clock(&ended, reason);
                assert_eq!(
                    ended.unpublished, None,
                    "{cause:?}: the hand-over took the status"
                );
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
    let world = world(true);
    let mut sink = Vec::new();
    let ended = incarnation(&world, untrusted(Untrusted::Missing), run(2), &mut sink);
    assert_eq!(
        ended.exit,
        Some(Exit::Held {
            recovery: ended.renewed
        })
    );
    let load = ended.load.expect("the refused load");
    assert_eq!(
        (load.refusal, load.cause, ended.reason),
        (Some(LoadRefusal::StaleWrite), Some(LoadCause::Saved), None)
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
    let run = run(2);
    let reason = ClockReason::MissingInput(ClockInput::Segment);
    let warm = world(false);
    let refused = || {
        let ended = incarnation(&warm, untrusted(Untrusted::Missing), run, &mut Vec::new());
        held_for_the_clock(&ended, reason)
    };
    let fault = refused();
    let saved = incarnation(
        &world(true),
        untrusted(Untrusted::Missing),
        run,
        &mut Vec::new(),
    );
    assert_eq!(saved.verdict, Some(Verdict::Drop), "the fallback covers it");
    let clean = (saved.withheld)
        .and_then(|status| status.entry)
        .expect("the final status the bring-up retained for the fallback");
    let labels = |entry: &VolumeEntry| (entry.load_refusal, entry.load_cause, entry.clock_class);
    let twin = Twin {
        fault: labels(&fault),
        clean: labels(&clean),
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
    let later = refused();
    let series = |entry: &VolumeEntry| (entry.shard, entry.volume);
    for (earlier, standing) in [(clean, "load-refused"), (fault, "both rows")] {
        assert_eq!(series(&earlier), series(&later), "{standing}: one series");
        assert!(
            earlier.tenure.is_some() && earlier.tenure < later.tenure,
            "{standing}: the later refusal stands at a later tenure"
        );
        assert_eq!(
            (
                fired_on_entries("load-refused", &[earlier, later]),
                fired_on_entries("load-refused-clock", &[earlier, later]),
            ),
            (1, 1),
            "{standing} standing from an earlier tenure: each row fires once across the tenure change"
        );
    }
}
