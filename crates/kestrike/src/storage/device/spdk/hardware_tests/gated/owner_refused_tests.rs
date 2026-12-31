use super::super::owner_tests::{
    Doubled, PATTERN, Run, local_file, rig, shape, shard_record, tenured_by, widened,
};
use super::{
    AtomicBool, AttachmentEvent, BOUNDS, Client, ERA, Ending, EventKind, HANDED, LANE_UNWOUND,
    Opened, Pattern, Put, Stopped, Store, TestPlatform, VolumeId, VolumeRecord, WatermarkLog,
    commands, ended_of, refused, sizing,
};
use crate::bind::authority_tests::owner_setup;
use crate::failover::report::Phase;
use crate::failover::restart::tests::volume_id;
use crate::failover::retire::Target;
use crate::host::cause::Cause;
use crate::host::exit_tests::RERUNS;
use crate::host::fallback::Fallback;
use crate::host::incarnation::Fell;
use crate::host::link::Status;
use crate::host::time_namespace::Refused;
use crate::host::{Exit, Rerun};
use crate::storage::store::Read;
use crate::storage::store_tests::shard;
use crate::storage::{AttachError, LoadCause, LoadRefusal, OpenReason};

/// The ending [`refused`] makes of a bring-up that ended short with `exit` and `cause`, behind a fallback that
/// kept the checkpoint and a clean stop.
fn short(exit: Exit, cause: Cause) -> Ending {
    let kept = Some(Fell::Back(Fallback::Kept));
    refused((&exit, cause, None), (None, Ok(())), (kept, None, None))
}

/// The exit of a bring-up held on a refused load, at the `(g, owner, E)` its tenure was acquired at.
fn held() -> Exit {
    let recovery = Target {
        generation: crate::net::ownership::ShardGeneration::new(1).unwrap(),
        owner: crate::failover::records::Host::new(7).unwrap(),
        attempts: 4,
    };
    Exit::Held { recovery }
}

/// A bring-up whose volume attach refused ends coded by its fault, with the fault's text as its reason, though it
/// carries the attach error as its cause. A bring-up held on a refused load is coded by its open reason, with its
/// exit's code as its reason.
#[test]
fn a_refused_volume_attach_is_coded_by_its_fault_and_a_held_load_by_its_open_reason() {
    let fault = "volume attach: Closed";
    let attach = Cause::Open(OpenReason::Attach(AttachError::Closed));
    let ending = short(Exit::Fault(fault.to_owned()), attach);
    assert_eq!(
        (ending.code.as_str(), ending.reason.as_deref()),
        ("Exit::Fault", Some(fault))
    );
    assert!(matches!(ending.stopped, Stopped::Clean));

    let load = OpenReason::Caused(LoadRefusal::StaleWrite, LoadCause::Saved);
    let ending = short(held(), Cause::Open(load));
    assert_eq!(
        (ending.code.as_str(), ending.reason.as_deref()),
        ("LoadRefusal::StaleWrite cause=Saved", Some("Exit::Held"))
    );
}

#[test]
fn an_incarnation_its_time_namespace_check_refused_is_coded_by_the_refusal_s_text_with_its_exit() {
    let refusal = Refused::Unverified {
        kind: std::io::ErrorKind::PermissionDenied,
    };
    let ended = |exit: Exit| {
        let cause = Cause::TimeNamespace(refusal);
        refused((&exit, cause, None), (None, Ok(())), (None, None, None))
    };
    let text = "time_namespace::Refused::Unverified kind=PermissionDenied path=/proc/thread-self/ns rule=ONE-TIME-NAMESPACE";
    let ending = ended(Exit::Rerun(Rerun::TimeNamespace));
    assert_eq!(
        (ending.code.as_str(), ending.reason.as_deref()),
        (text, Some("Exit::Rerun(TimeNamespace)"))
    );
    assert!(matches!(ending.stopped, Stopped::Clean));
    let ending = ended(Exit::Rerun(Rerun::Unwound));
    assert_eq!(
        (ending.code.as_str(), ending.reason.as_deref()),
        (text, Some("Exit::Rerun(Unwound)"))
    );
    let ending = ended(Exit::Fault("lane".to_owned()));
    assert_eq!(
        (ending.code.as_str(), ending.reason.as_deref()),
        (text, Some("lane"))
    );
}

/// The ending of a refused open whose code is its exit's is coded by the rerun's kind, for each kind of the table
/// the exit's cases keep by hand, so that code tells one rerun from another. An ending that another value codes
/// keeps the kind elsewhere: a fallen bring-up is coded by its open reason and carries the exit's code as its
/// reason, and a failed record write is coded as a fault. The codes are written by hand, and the match on the
/// kind is exhaustive, so a kind with no code stops the build.
#[test]
fn a_rerun_is_coded_by_its_kind_for_every_kind_of_the_exit_s_table() {
    for kind in RERUNS {
        let code = match kind {
            Rerun::ControllerEvent => "Exit::Rerun ControllerEvent",
            Rerun::Metadata => "Exit::Rerun Metadata",
            Rerun::PortClosed => "Exit::Rerun PortClosed",
            Rerun::RecordedHolder => "Exit::Rerun RecordedHolder",
            Rerun::Poisoned => "Exit::Rerun Poisoned",
            Rerun::Unwound => "Exit::Rerun Unwound",
            Rerun::Takeover => "Exit::Rerun Takeover",
            Rerun::RoleChanged => "Exit::Rerun RoleChanged",
            Rerun::RoleUnsettled => "Exit::Rerun RoleUnsettled",
            Rerun::Records => "Exit::Rerun Records",
            Rerun::Unactivated => "Exit::Rerun Unactivated",
            Rerun::Withdrawn => "Exit::Rerun Withdrawn",
            Rerun::Planned => "Exit::Rerun Planned",
            Rerun::TimeNamespace => "Exit::Rerun TimeNamespace",
            Rerun::Cleared => "Exit::Rerun Cleared",
        };
        let exit = Exit::Rerun(kind);
        let cause = Cause::Exit(exit.clone());
        let ending = refused((&exit, cause, None), (None, Ok(())), (None, None, None));
        assert_eq!(
            (ending.code.as_str(), ending.reason.as_deref()),
            (code, None),
            "{kind:?}"
        );
    }
}

/// A held bring-up's final status counts as published only where the tenure's take from its link's cell returned
/// it, and that status goes to [`HANDED`]. A status the incarnation returned unpublished, and a hand-over whose
/// take returned nothing, each record the final status as unpublished and leave [`HANDED`] as it was.
#[test]
fn a_final_status_reads_published_only_where_the_tenure_took_it_from_the_cell() {
    let status = Status::idle(
        shard(),
        volume_id(),
        crate::host::link::tests::run(2),
        Phase::Held,
    );
    let load = || {
        Cause::Open(OpenReason::Caused(
            LoadRefusal::StaleWrite,
            LoadCause::Saved,
        ))
    };
    let ended = |unpublished: Option<Box<Status>>, taken: Option<Option<Status>>| {
        let kept = Some(Fell::Back(Fallback::Kept));
        refused(
            (&held(), load(), None),
            (None, Ok(())),
            (kept, unpublished, taken),
        )
    };
    let unpublished = Some("final status unpublished");
    HANDED.set(None);
    let ending = ended(Some(Box::new(status)), None);
    assert_eq!(ending.record.as_deref(), unpublished);
    let ending = ended(None, Some(None));
    assert_eq!(ending.record.as_deref(), unpublished);
    assert_eq!(HANDED.take(), None);

    let ending = ended(None, Some(Some(status)));
    assert_eq!(ending.record, None);
    assert_eq!(HANDED.take(), Some(status));
}

/// An accepted tenure whose store lane's end unwound never reads as a clean one: its end names the lane, alone
/// behind a stop request and behind the exit's detail and a failed clock otherwise. A lane that ended leaves the
/// end as the exit and the clock make it.
#[test]
fn an_accepted_tenure_whose_store_lane_s_end_unwound_is_no_clean_tenure() {
    assert_eq!(ended_of(&Exit::Stopped, false, false), None);
    assert_eq!(
        ended_of(&Exit::Stopped, false, true).as_deref(),
        Some(LANE_UNWOUND)
    );
    let both = ended_of(&Exit::Deposed, true, true);
    assert_eq!(both, Some(format!("clock, Exit::Deposed; {LANE_UNWOUND}")));
    assert_eq!(
        ended_of(&Exit::Deposed, false, false).as_deref(),
        Some("Exit::Deposed")
    );
}

/// What the publisher of a replaced-record case does ahead of the default publish. The start record's publish
/// that names the seeded records stands behind the seed's write and ahead of the preparation's next read of the
/// volume record. On that publish `client`, a second client of the store, replaces the record of `volume` once
/// with what `next` makes of the record it reads, by `replace_without_successor_rule`, which holds the
/// replacement to no successor rule. `replaced` keeps what that write returned.
fn replace_behind_the_seed<S: Store, L: WatermarkLog>(
    (name, bytes): (&str, &[u8]),
    (client, volume): (&std::sync::Mutex<Client<S, L>>, VolumeId),
    replaced: &std::sync::OnceLock<Result<Read<VolumeRecord>, String>>,
    next: impl FnOnce(&VolumeRecord) -> VolumeRecord,
) {
    let seeded = |start: serde_json::Value| {
        (start["seeded"].as_array()).is_some_and(|seeded| !seeded.is_empty())
    };
    if name.starts_with("cell-gated.") && serde_json::from_slice(bytes).is_ok_and(seeded) {
        replaced.get_or_init(|| {
            let mut client = client.lock().unwrap();
            let written = client.read_volume(volume).and_then(|read| {
                let next = next(read.value());
                client.replace_without_successor_rule(&read, next)
            });
            written.map_err(|error| format!("{error:?}"))
        });
    }
}

/// The preparation holds the volume record it surveys to the layout its seeded arm built the storage for. On an
/// empty store the tenure builds its storage for the sized layout, checks the pool on it and seeds the records;
/// the start record's publish that names the seeded records stands between the seed's write and the survey's read.
/// Inside that publish a second client replaces the volume record with the layout of a larger pattern, which the
/// layout check accepts. `Client::replace` refuses a successor of another layout, so that client writes by
/// `replace_without_successor_rule`. The tenure ends refused `sizing-carried` ahead of every write of the fresh
/// sequence.
///
/// The tenure runs under a stop request that stands from its start; the preparation runs the same under it. The
/// request withdraws the bring-up of a tenure that went on over the replaced record, behind its sequence's
/// writes, so the assertions below judge its code and what it wrote. With the request clear, its duties stop its
/// open and it turns until its stop is raised.
///
/// The refusal is the seeding tenure's alone. The next start over the store that tenure left reads the shard
/// record, seeds nothing and builds its storage from the volume record, whose larger prefix the layout check
/// accepts: it opens fresh.
#[test]
fn a_volume_record_replaced_between_the_seed_and_the_survey_is_refused_ahead_of_the_fresh_sequence()
{
    let setup = owner_setup();
    let built = sizing::sized(&widened(&shape()), PATTERN, &BOUNDS)
        .unwrap()
        .layout;
    let larger = Pattern {
        fills: 100 - PATTERN.invalidations,
        ..PATTERN
    };
    let relaid = sizing::sized(&widened(&shape()), larger, &BOUNDS)
        .unwrap()
        .layout;
    assert!(
        relaid.units > built.units && sizing::carried(&relaid, &built).is_ok(),
        "premise: the layout check accepts the replacing layout, whose prefix is larger"
    );
    let volume = volume_id();
    let (client, _) = crate::soak::gated_client(&setup.lock).unwrap();
    let client = std::sync::Mutex::new(client);
    let replaced = std::sync::OnceLock::new();
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        replace_behind_the_seed((name, bytes), (&client, volume), &replaced, |seeded| {
            VolumeRecord {
                layout: relaid,
                ..seeded.clone()
            }
        });
        commands::put(dir, name, bytes, form)
    };
    let local = local_file(&setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let requested = AtomicBool::new(true);
    let run = Run {
        publish: &publish,
        requested: Some(&requested),
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    let written = replaced.into_inner();
    assert_eq!(
        written.map(|written| written.map(|read| read.value().layout)),
        Some(Ok(relaid)),
        "premise: the volume record was replaced behind the seed's write: {tenured:?}"
    );
    let mut client = client.into_inner().unwrap();
    let recorded = client.read_volume(volume).unwrap();
    let wrote = (
        shard_record(&setup).attempts,
        recorded.value().pairs.len(),
        (drivers.get(), rig.stops, rig.contained),
        local_file(&setup) != local,
    );
    assert_eq!(
        (tenured.open, tenured.code.as_str(), wrote),
        (Opened::Refused, "sizing-carried", (0, 0, (0, 0, 0), false)),
        "the open and its code, then the fresh sequence's writes: the shard record's attempts, the volume \
         record's pairs, the driver's starts, stops and containments, and the host-local record's file installed \
         anew: {tenured:?}"
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let reason = tenured.reason.as_deref().unwrap_or_default();
    assert!(
        reason.contains("seeded")
            && reason.contains(&format!("{relaid:?}"))
            && reason.contains(&format!("{built:?}")),
        "the refusal's own reason names the recorded layout and the built one: {tenured:?}"
    );
    assert_eq!(
        recorded.value().layout,
        relaid,
        "premise: the refused tenure left the larger prefix in the volume record"
    );
    // A client that lives hands the next client of its directory the store it holds, as that store stands in
    // memory. The second client ends here, so the next start opens the file store anew.
    drop(client);
    let next = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(2));
    assert_eq!(
        (next.open, next.code.as_str(), &next.stopped),
        (Opened::Cold, "opened fresh", &Stopped::Clean),
        "the next start builds its storage from the record and opens fresh: {next:?}"
    );
}

/// The rig binds this host's instance to the attach its tenure seeded and to no other. Inside the start record's
/// publish that names the seeded records, a second client replaces the volume record with one whose one event is
/// another host's live attach with no instance, under the layout that stood. The rig's read for its binding
/// write returns that record, and a write of this host's instance into its first event would bind the instance
/// to the other host's attach. The tenure ends refused `store` with no write: the volume record reads as the
/// second client wrote it, at that write's version, and the fresh sequence wrote nothing.
///
/// The tenure runs under a stop request that stands from its start, the bound of a tenure that went on over the
/// replaced record. The assertions read the preparation's own refusal, which such a tenure does not give.
#[test]
fn a_volume_record_replaced_behind_the_seed_with_another_host_s_attach_is_refused_with_no_write() {
    let setup = owner_setup();
    let volume = volume_id();
    let (client, (_, host, _)) = crate::soak::gated_client(&setup.lock).unwrap();
    let unbound = AttachmentEvent {
        seq: 0,
        kind: EventKind::Attach,
        host: crate::failover::records::Host::new(host.get() + 1).unwrap(),
        era: ERA,
        instance: None,
    };
    let client = std::sync::Mutex::new(client);
    let replaced = std::sync::OnceLock::new();
    let publish = |dir: &std::path::Path, name: &str, bytes: &[u8], form: Put| {
        replace_behind_the_seed((name, bytes), (&client, volume), &replaced, |seeded| {
            VolumeRecord {
                events: vec![unbound],
                ..seeded.clone()
            }
        });
        commands::put(dir, name, bytes, form)
    };
    let local = local_file(&setup);
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, drivers) = rig(&arena);
    let requested = AtomicBool::new(true);
    let run = Run {
        publish: &publish,
        requested: Some(&requested),
        ..Run::of(1)
    };
    let tenured = tenured_by(&mut rig, &mut Doubled::new(), &setup, run);
    let Some(Ok(written)) = replaced.into_inner() else {
        panic!("premise: the volume record was replaced behind the seed's write: {tenured:?}");
    };
    assert_eq!(
        written.value().live(unbound.host),
        Some(unbound.seq),
        "premise: the replacing record's one event is the other host's live attach"
    );
    let mut client = client.into_inner().unwrap();
    let recorded = client.read_volume(volume).unwrap();
    assert_eq!(
        recorded, written,
        "the volume record stands as the second client wrote it, at that write's version: {tenured:?}"
    );
    let wrote = (
        shard_record(&setup).attempts,
        (drivers.get(), rig.stops, rig.contained),
        local_file(&setup) != local,
    );
    assert_eq!(
        (tenured.open, tenured.code.as_str(), wrote),
        (Opened::Refused, "store", (0, (0, 0, 0), false)),
        "the open and its code, then the fresh sequence's writes: the shard record's attempts, the driver's \
         starts, stops and containments, and the host-local record's file installed anew: {tenured:?}"
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let reason = tenured.reason.as_deref().unwrap_or_default();
    assert!(
        reason.contains("expected") && reason.contains(&format!("{unbound:?}")),
        "the refusal's own reason names the event the record holds: {tenured:?}"
    );
}

#[test]
fn a_tenure_that_lost_its_device_on_the_request_for_it_states_the_cause_the_takeover_s_check_passes_a_former_by()
 {
    use super::super::super::cell::boundary::LOST_DEVICE;
    use super::super::commands::cause;
    use crate::host::exit::Rerun;
    use crate::storage::ControllerEvent;
    let request = Some(ControllerEvent::DeviceRequest);
    let lost = Exit::Rerun(Rerun::ControllerEvent);
    let words = ended_of(&lost, false, false);
    assert_eq!(words.as_deref(), Some("Exit::Rerun(ControllerEvent)"));
    assert_eq!(LOST_DEVICE, "Exit::Rerun(ControllerEvent): DeviceRequest");
    assert_eq!(
        cause(words.as_deref(), request, false).as_deref(),
        Some(LOST_DEVICE)
    );
    assert_eq!(
        cause(words.as_deref(), None, false).as_deref(),
        Some("Exit::Rerun(ControllerEvent)"),
        "a driver that did not come back to its halt states no kind"
    );
    assert_eq!(
        cause(words.as_deref(), request, true).as_deref(),
        Some("Exit::Rerun(ControllerEvent): DeviceRequest; a stop was requested"),
        "a stop that was requested ahead of the device's loss"
    );
    assert_eq!(
        cause(words.as_deref(), None, true).as_deref(),
        Some("Exit::Rerun(ControllerEvent); a stop was requested")
    );
    for stop_requested in [false, true] {
        let clean = ended_of(&Exit::Stopped, false, false);
        assert_eq!(
            cause(clean.as_deref(), request, stop_requested),
            None,
            "a clean stop states no cause"
        );
    }
    for (clock_failed, lane_unwound) in [(true, false), (false, true), (true, true)] {
        let ended = ended_of(&lost, clock_failed, lane_unwound);
        let stated = cause(ended.as_deref(), request, false);
        assert!(
            stated.as_deref().is_some_and(|cause| cause != LOST_DEVICE),
            "{stated:?}"
        );
    }
    for other in [
        Exit::Rerun(Rerun::Unwound),
        Exit::Rerun(Rerun::Metadata),
        Exit::Rerun(Rerun::RecordedHolder),
        Exit::Deposed,
        Exit::Retired,
        Exit::Stopped,
    ] {
        let ended = ended_of(&other, false, false);
        assert_ne!(
            cause(ended.as_deref(), request, false).as_deref(),
            Some(LOST_DEVICE),
            "{other:?}"
        );
    }
}

#[test]
fn the_end_record_states_the_kind_of_the_controller_event_its_owner_s_driver_held_at_the_halt() {
    use std::ptr::NonNull;

    use super::super::super::cell::boundary::LOST_DEVICE;
    use super::super::super::cell::commands::{Parted, owned};
    use super::super::super::cell::device::{halted_event, held};
    use super::super::super::cell::exercise::{ended, record_name, start_record};
    use super::super::super::cell::state;
    use super::super::commands::{Owned, Road, cause};
    use super::super::commands_tests::{FIRST_BOOT, based};
    use crate::host::exit::Rerun;
    use crate::storage::device::spdk::disk::{PICKS_PER_REMOVAL_READ, SpdkDisk};
    use crate::storage::device::spdk::disk_tests::{
        Kind, SCRIPT, Scripted, limits, refuse_submit_as_gone, submit_kind,
    };
    use crate::storage::{Completion, CompletionSink, ControllerEvent, Disk, DmaRange};

    fn picked(disk: &mut SpdkDisk<'_, Scripted>, picks: u32) {
        let mut out: Vec<Completion> = Vec::with_capacity(1);
        for _ in 0..picks {
            disk.pick_completions(&mut CompletionSink::new(&mut out, 1));
        }
    }
    fn completed(disk: &mut SpdkDisk<'_, Scripted>, code: u16) {
        SCRIPT.with_borrow_mut(|script| script.status.push_back(code << 1));
        let mut page = [0u8; 4096];
        disk.mark_verified(DmaRange::new(NonNull::from(&mut page).cast(), 0, 4096));
        assert_eq!(submit_kind(disk, Kind::Read, 0, &mut page), Ok(()));
        picked(disk, 1);
    }
    type Raise = fn(&mut SpdkDisk<'_, Scripted>);
    let rows: [(ControllerEvent, Raise, &str); 4] = [
        (
            ControllerEvent::Reset,
            refuse_submit_as_gone,
            "Exit::Rerun(ControllerEvent): Reset",
        ),
        (
            ControllerEvent::Abort,
            |disk| completed(disk, 0x07),
            "Exit::Rerun(ControllerEvent): Abort",
        ),
        (
            ControllerEvent::QueueDelete,
            |disk| completed(disk, 0x08),
            "Exit::Rerun(ControllerEvent): QueueDelete",
        ),
        (
            ControllerEvent::DeviceRequest,
            |disk| {
                SCRIPT.with_borrow_mut(|script| script.requested = true);
                picked(disk, PICKS_PER_REMOVAL_READ);
            },
            "Exit::Rerun(ControllerEvent): DeviceRequest",
        ),
    ];
    let state = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "gated-kinds", 0o700);
    let (dir, base) = (state.as_path(), based(&state));
    let _quiet = super::super::super::cell::binding::spawn_quiet();
    let words = ended_of(&Exit::Rerun(Rerun::ControllerEvent), false, false);
    for (ordinal, (kind, raise, expected)) in (1..).zip(rows) {
        // A new `ControllerEvent` variant fails the build until the match covers it.
        match kind {
            ControllerEvent::Reset
            | ControllerEvent::Abort
            | ControllerEvent::QueueDelete
            | ControllerEvent::DeviceRequest => {}
        }
        SCRIPT.take();
        let mut disk =
            SpdkDisk::<Scripted>::scripted(&format!("scripted:kind-{ordinal}"), limits(4));
        raise(&mut disk);
        assert_eq!(disk.controller_event(), Some(kind), "premise: {kind:?}");
        held(&disk);
        let mut road = Owned::default();
        road.caused(cause(words.as_deref(), halted_event(), false));
        let start = start_record(&base, ordinal, FIRST_BOOT, (1, None, None), true);
        let name = record_name("start", ordinal);
        state::publish(dir, &name, start.as_bytes()).unwrap();
        let parted = Parted {
            clean: false,
            cause: road.0,
        };
        assert_eq!(owned(&base, ordinal, None, |_| parted), 1, "{kind:?}");
        let stated = ended(dir, ordinal, &base).unwrap().map(|(cause, ..)| cause);
        assert_eq!(stated, Some(Some(expected.to_owned())), "{kind:?}");
        assert_eq!(
            expected == LOST_DEVICE,
            kind == ControllerEvent::DeviceRequest,
            "{kind:?}: the request for the device alone is the cause the check passes"
        );
    }
    let _ = std::fs::remove_dir_all(&state);
}
