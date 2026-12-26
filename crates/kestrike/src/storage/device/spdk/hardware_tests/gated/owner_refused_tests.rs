use super::super::owner_tests::{
    Doubled, PATTERN, Run, local_file, rig, shape, shard_record, tenured_by, widened,
};
use super::{
    AtomicBool, BOUNDS, Ending, HANDED, LANE_UNWOUND, Opened, Pattern, Put, Stopped, TestPlatform,
    VolumeRecord, commands, ended_of, refused, sizing,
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
use crate::host::{Exit, Rerun};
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
            Rerun::Records => "Exit::Rerun Records",
            Rerun::Unactivated => "Exit::Rerun Unactivated",
            Rerun::Withdrawn => "Exit::Rerun Withdrawn",
            Rerun::Planned => "Exit::Rerun Planned",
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

/// The preparation holds the volume record it surveys to the layout its seeded arm built the storage for. On an
/// empty store the tenure builds its storage for the sized layout, checks the pool on it and seeds the records;
/// the start record's publish that names the seeded records stands between the seed's write and the survey's read.
/// Inside that publish a second client of the store replaces the volume record with the layout of a longer
/// pattern: the same slots, slot size and entry cap and a larger prefix, which the layout check accepts. The
/// store's replace refuses a successor of another layout, so that client writes by the store's exact-version
/// write with no successor rule. The tenure ends refused `sizing-carried`, with both layouts in its reason, ahead
/// of every write of the fresh sequence: the shard record holds no attempt and the volume record no pair, no
/// driver started, and the host-local record's file stands as it stood.
///
/// The tenure runs under a stop request that stands from its start, which the preparation does not read. A
/// preparation that passes the replaced record leaves a tenure whose open is never accepted and that turns until
/// a stop: under the request such a tenure ends at once, and the assertions below judge its code and what its
/// sequence wrote.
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
    let longer = Pattern {
        fills: 100 - PATTERN.invalidations,
        ..PATTERN
    };
    let relaid = sizing::sized(&widened(&shape()), longer, &BOUNDS)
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
        let seeded = |start: serde_json::Value| {
            (start["seeded"].as_array()).is_some_and(|seeded| !seeded.is_empty())
        };
        if name.starts_with("cell-gated.") && serde_json::from_slice(bytes).is_ok_and(seeded) {
            replaced.get_or_init(|| {
                let mut client = client.lock().unwrap();
                let written = client.read_volume(volume).and_then(|read| {
                    let next = VolumeRecord {
                        layout: relaid,
                        ..read.value().clone()
                    };
                    client.replace_without_successor_rule(&read, next)
                });
                let written = written.map(|read| read.value().layout);
                written.map_err(|error| format!("{error:?}"))
            });
        }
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
    assert_eq!(
        replaced.into_inner(),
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
        "the refusal's code, and of the fresh sequence the shard record's attempts, the volume record's pairs, \
         the driver's starts, stops and containments, and a host-local record's file installed anew: \
         {tenured:?}"
    );
    assert_eq!(tenured.stopped, Stopped::Clean, "{tenured:?}");
    let reason = tenured.reason.as_deref().unwrap_or_default();
    assert!(
        reason.contains(&format!("{relaid:?}")) && reason.contains(&format!("{built:?}")),
        "the reason names the recorded layout and the built one: {tenured:?}"
    );
    assert_eq!(
        recorded.value().layout,
        relaid,
        "premise: the next start reads the larger prefix in the volume record"
    );
    let next = tenured_by(&mut rig, &mut Doubled::new(), &setup, Run::of(2));
    assert_eq!(
        (next.open, next.code.as_str(), &next.stopped),
        (Opened::Cold, "opened fresh", &Stopped::Clean),
        "the start that builds its storage from the record: {next:?}"
    );
}
