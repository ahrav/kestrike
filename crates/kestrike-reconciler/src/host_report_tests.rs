use kestrike::failover::records::VolumeState;
use kestrike::failover::report::{
    ClockClass, ClockTrust, Damage, Ended, EndedExit, Enumeration, Exit, ExitOperation, ExitStatus,
    Gauge, Health, Hold, HostReport, Metadata, Phase, Reader, RecordedRole, RecoveryCheck,
    RecoveryKind, RecoveryNext, RecoveryOutcome, Refusal, Registrants, ReportKey, Restart, Resume,
    StoreClass, VolumeEntry, Watermark, Withdrawal,
};
use kestrike::failover::retire::Stale;
use kestrike::failover::serving;
use kestrike::storage::{LoadCause, LoadRefusal, Readiness};
use serde_json::{Map, Value, json};

use super::view;

const CONTRACT: &str = include_str!("../../kestrike/src/failover/report/contract.json");

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

/// The contract's case `name` as its reader accepts it under the contract's report key.
fn accepted(contract: &Value, name: &str) -> HostReport {
    read(contract, sealed(contract, name))
}

fn sealed<'a>(contract: &'a Value, name: &str) -> &'a str {
    contract["cases"][name]["bytes"].as_str().unwrap()
}

fn read(contract: &Value, bytes: &str) -> HostReport {
    let key: [u8; 32] = unhex(contract["report_key"].as_str().unwrap())
        .try_into()
        .unwrap();
    Reader::default()
        .accept(&unhex(bytes), |_| Some(ReportKey(key)))
        .unwrap()
}

fn first(report: &mut HostReport) -> &mut VolumeEntry {
    &mut report.entries[0]
}

/// What the view prints at `pointer` with `set` given each of `variants` in turn, over a copy of `base`.
fn printed<T: Copy>(
    base: &HostReport,
    pointer: &str,
    variants: &[T],
    set: impl Fn(&mut HostReport, T),
) -> Value {
    let label = |variant: &T| {
        let mut report = base.clone();
        set(&mut report, *variant);
        let view = view(&report);
        let label = view.pointer(pointer);
        label
            .unwrap_or_else(|| panic!("the view holds no {pointer}"))
            .clone()
    };
    Value::Array(variants.iter().map(label).collect())
}

/// The variants named behind the type, in the order written: a row of a label table in the order of its codes.
macro_rules! variants {
    ($type:ty: $($variant:ident)+) => { [$(<$type>::$variant),+] };
}

/// The statuses of an exit in the order of their codes.
const EXITS: [ExitStatus; 17] = [
    ExitStatus::Received,
    ExitStatus::Draining,
    ExitStatus::Withdrawn,
    ExitStatus::Waiting,
    ExitStatus::Exited,
    ExitStatus::Resumed(Resume::Deadline),
    ExitStatus::Resumed(Resume::Cut),
    ExitStatus::Resumed(Resume::Standby),
    ExitStatus::Resumed(Resume::Store),
    ExitStatus::Restarting(Restart::Deadline),
    ExitStatus::Restarting(Restart::Refused(Stale::Target)),
    ExitStatus::Restarting(Restart::Refused(Stale::Volume)),
    ExitStatus::Restarting(Restart::Planned),
    ExitStatus::Restarting(Restart::TransferRefused),
    ExitStatus::Restarting(Restart::TransferUnknown),
    ExitStatus::Overtaken,
    ExitStatus::Resumed(Resume::Target),
];

#[test]
fn a_volume_of_two_owners_prints_both_readings_with_their_refused_gets_as_the_contract_s_case_gives_them()
 {
    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    let case = &contract["cases"]["volume-of-two-owners"]["report"];
    let printed = view(&accepted(&contract, "volume-of-two-owners"));
    let [second] = &printed["second_owners"].as_array().unwrap()[..] else {
        panic!("one second owner: {}", printed["second_owners"]);
    };
    let stated = &case["second_owners"][0];
    for name in ["entry", "ranges", "index"] {
        assert_eq!(second[name], stated[name], "{name}");
    }
    for (reading, stated) in [
        (&printed["entries"][0], &case["entries"][0]),
        (&second["reading"], &stated["reading"]),
    ] {
        assert_eq!(reading["get_refusals"], stated["get_refusals"]);
        for (name, value) in reading.as_object().unwrap() {
            assert_eq!(value, &stated[name], "{name}");
        }
    }
    let alone = view(&accepted(&contract, "owner-serving"));
    assert_eq!(alone["second_owners"], json!([]));
}

/// A report of schema 17 prints the gauge's two numbers, each from its own word of the wire, and the word of a gauge
/// with no reading where its writer states none. A report of schema 16 has no place for the gauge and prints no
/// member for it. The second and the third report are the contract's with the gauge written by hand as 2 of 3 and
/// as 2 of 4, and the last the contract's with the gauge's 17 bytes cut and the schema field written as 16;
/// `openssl` formed each tag under the contract's report key. A print that gives 3 for the limit received passes
/// the first two and fails at the third.
#[test]
fn a_report_of_schema_17_prints_the_declared_gauge_and_one_of_schema_16_no_member_for_it() {
    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    let mut report = accepted(&contract, "three-declarations");
    assert_eq!(report.schema, 17);
    let declared = |report: &HostReport| view(report)["detector"].get("declared").cloned();
    assert_eq!(declared(&report), Some(json!({ "used": 3, "limit": 3 })));
    let three_of_three = sealed(&contract, "three-declarations");
    for (gauge, tag, printed) in [
        (
            "0100000000000000020000000000000003",
            "e43e7d35073f08bf38fdcfdac54eecc9eefafe7733b450837079cf008c169408",
            json!({ "used": 2, "limit": 3 }),
        ),
        (
            "0100000000000000020000000000000004",
            "ed218fdb69096f9eee229fb447a1a4a585d3f9ba8ea6ec74ad6a47e8afc4554c",
            json!({ "used": 2, "limit": 4 }),
        ),
    ] {
        let unequal = [&three_of_three[..2 * (48 + 283)], gauge, tag].concat();
        assert_eq!(declared(&read(&contract, &unequal)), Some(printed));
    }
    report.host.detector.declared = Gauge::Unavailable;
    assert_eq!(declared(&report), Some(json!("unavailable")));
    let sixteen = [
        &three_of_three[..8],
        "0010",
        &three_of_three[12..2 * (48 + 283)],
        "157273197cf04f3e8a1f8354dc39f1fb0d9974cb3027ebd8e7a6e6f3f1571e7e",
    ]
    .concat();
    let earlier = read(&contract, &sixteen);
    assert_eq!((earlier.schema, declared(&earlier)), (16, None));
}

/// An entry prints each of its four counts of failed commands from the count's own field. The first entry states
/// more failed commands than a byte holds, 301 reads and 300 writes, beside the two bytes at 254, so a print that
/// gives a byte for a count in 32 bits, or one count for the other, fails. The second states the two bytes alone,
/// as an entry of an owner process at link version 13 does, and prints each count in 32 bits as `null`, so a print
/// that gives the byte where the count is absent fails.
#[test]
fn an_entry_prints_each_count_of_failed_commands_from_its_own_field() {
    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    let mut report = accepted(&contract, "owner-serving");
    let entry = first(&mut report);
    (entry.read_errors, entry.write_errors) = (Some(254), Some(254));
    (entry.read_failed, entry.write_failed) = (Some(301), Some(300));
    let counts = |report: &HostReport| {
        let entry = &view(report)["entries"][0];
        ["read_errors", "write_errors", "read_failed", "write_failed"]
            .map(|name| entry[name].clone())
    };
    assert_eq!(
        counts(&report),
        [json!(254), json!(254), json!(301), json!(300)]
    );
    let entry = first(&mut report);
    (entry.read_errors, entry.write_errors) = (Some(1), Some(2));
    (entry.read_failed, entry.write_failed) = (None, None);
    assert_eq!(
        counts(&report),
        [json!(1), json!(2), Value::Null, Value::Null]
    );
}

/// Each label field, set to each variant its table holds, prints the label the contract's table lists at that
/// variant's place, and the tables are the contract's 25. A row lists its variants in the order of their
/// codes, so a label that names another variant, and a variant with no label of its own, fails its row.
/// The status and the withdrawal of an ended exit print by the tables of `exit` and `withdrawal` as well.
/// `LoadCause::Later` has no code: the encoder writes no such entry, so no accepted report holds it.
#[test]
fn each_label_field_prints_each_variant_as_the_contract_s_table_lists_it() {
    let contract: Value = serde_json::from_str(CONTRACT).unwrap();
    let base = &accepted(&contract, "owner-serving");
    let operation = ExitOperation::new([7; 16]).unwrap();
    let mut tables = Map::new();
    let mut row = |name: &str, labels: Value| {
        assert!(tables.insert(name.to_owned(), labels).is_none(), "{name}");
    };

    let labels = variants![Health: Healthy Unhealthy];
    row(
        "health",
        printed(base, "/health", &labels, |r, v| r.host.health = Some(v)),
    );
    let labels = variants![ClockTrust: Trusted Untrusted];
    let set = |r: &mut HostReport, v| r.host.detector.clock = Some(v);
    row("clock", printed(base, "/detector/clock", &labels, set));
    let labels = variants![RecordedRole: Owner Standby Replacement Unrecorded];
    row(
        "role",
        printed(base, "/entries/0/role", &labels, |r, v| {
            first(r).role = Some(v)
        }),
    );
    let labels = variants![VolumeState: Provisioning Fresh Active Retired Deleted];
    let set = |r: &mut HostReport, v| first(r).volume_state = Some(v);
    row(
        "volume_state",
        printed(base, "/entries/0/volume_state", &labels, set),
    );
    let labels = variants![serving::State: PreBoundary Recovering Serving Withdrawn Closed];
    let set = |r: &mut HostReport, v| first(r).serving = Some(v);
    row("serving", printed(base, "/entries/0/serving", &labels, set));
    let withdrawals = variants![Withdrawal: Report RecordedHolder Unheld Conflict PreemptAborted ForceDetach
        Attachment Modification RestartCheck ActivationRecord Exhausted Planned Flipped NewerFence
        LaterTenure Regression Unverified HolderVolume Suspend];
    let set = |r: &mut HostReport, v| first(r).withdrawal = Some(v);
    row(
        "withdrawal",
        printed(base, "/entries/0/withdrawal", &withdrawals, set),
    );
    let labels = variants![Refusal: Admission ReportMalformed ReportTimeout ForeignLower ForeignEqual
        ForeignHigher Conflict PreemptAborted OwnHostId Clock Boundary];
    let set = |r: &mut HostReport, v| first(r).refusal = Some(v);
    row("refusal", printed(base, "/entries/0/refusal", &labels, set));
    let labels = variants![Enumeration: Unavailable Matches Missing Foreign Duplicate Unlisted];
    let set = |r: &mut HostReport, v| first(r).enumeration = v;
    row(
        "enumeration",
        printed(base, "/entries/0/enumeration", &labels, set),
    );
    let labels = variants![Watermark: Unavailable Clear Regression Log Checkpoint Namespace];
    let set = |r: &mut HostReport, v| first(r).watermark = v;
    row(
        "watermark",
        printed(base, "/entries/0/watermark", &labels, set),
    );
    let set = |r: &mut HostReport, status| first(r).exit = Some(Exit { operation, status });
    row("exit", printed(base, "/entries/0/exit/status", &EXITS, set));
    // An ended exit prints a status and a withdrawal of its own, by the tables of `exit` and `withdrawal`: each
    // status and each withdrawal prints there the label its table lists, and an ended exit that names no
    // withdrawal prints `null`. The case's own ended exit reads `restarting-planned` and `planned`, so a view
    // that printed a fixed label at either place fails here.
    let ended = (base.entries[0].ended_exit).expect("the case holds an ended exit");
    let set = |r: &mut HostReport, status| {
        let exit = Exit { operation, status };
        first(r).ended_exit = Some(EndedExit { exit, ..ended });
    };
    let pointer = "/entries/0/ended_exit/status";
    assert_eq!(
        printed(base, pointer, &EXITS, set),
        contract["labels"]["exit"]
    );
    let set = |r: &mut HostReport, withdrawal| {
        first(r).ended_exit = Some(EndedExit {
            withdrawal,
            ..ended
        });
    };
    let pointer = "/entries/0/ended_exit/withdrawal";
    let named = withdrawals.map(Some);
    assert_eq!(
        printed(base, pointer, &named, set),
        contract["labels"]["withdrawal"]
    );
    assert_eq!(printed(base, pointer, &[None], set), json!([null]));
    let labels = variants![Registrants: Sole Recorded Excess Unreadable ReservationType DuplicateOwnRecord
        ForeignHolder ForeignRegistrant NotHolder EndedRegistrant];
    let set = |r: &mut HostReport, v| first(r).registrants = Some(v);
    row(
        "registrants",
        printed(base, "/entries/0/registrants", &labels, set),
    );
    let labels = variants![Hold: Clear Held Pending Superseded];
    row(
        "hold",
        printed(base, "/entries/0/hold", &labels, |r, v| {
            first(r).hold = Some(v)
        }),
    );
    let labels = variants![Readiness: Detached Loading Loaded Replaying Live Withheld Closed];
    let set = |r: &mut HostReport, v| first(r).readiness = Some(v);
    row(
        "readiness",
        printed(base, "/entries/0/readiness", &labels, set),
    );
    let labels = variants![Metadata: Bootstrapping Unformatted Open SlotUnreadable Unsupported
        FormatMismatch TiedRoots StaleSession Unfenced EntropyUnavailable MetadataFailed Collided
        Unloadable ForeignFormat OtherDevice BlankDevice];
    let set = |r: &mut HostReport, v| first(r).metadata = Some(v);
    row(
        "metadata",
        printed(base, "/entries/0/metadata", &labels, set),
    );
    let labels = variants![LoadRefusal: Limits Memory Bounds Key Slot Overlap Units Entries StaleWrite
        Unreadable Unrestorable OtherEncoding];
    let set = |r: &mut HostReport, v| first(r).load_refusal = Some(v);
    row(
        "load_refusal",
        printed(base, "/entries/0/load_refusal", &labels, set),
    );
    let labels = variants![LoadCause: Saved Limit Clock];
    let set = |r: &mut HostReport, v| first(r).load_cause = Some(v);
    row(
        "load_cause",
        printed(base, "/entries/0/load_cause", &labels, set),
    );
    let labels = variants![ClockClass: MissingInput WriterOrder Contract Other];
    let set = |r: &mut HostReport, v| first(r).clock_class = Some(v);
    row(
        "clock_class",
        printed(base, "/entries/0/clock_class", &labels, set),
    );
    let labels = variants![RecoveryKind: Restart Takeover Fresh Lineage];
    let set = |r: &mut HostReport, v| first(r).recovery.kind = Some(v);
    row(
        "recovery.kind",
        printed(base, "/entries/0/recovery/kind", &labels, set),
    );
    let labels = variants![RecoveryOutcome: Running Completed Refused];
    let set = |r: &mut HostReport, v| first(r).recovery.outcome = Some(v);
    row(
        "recovery.outcome",
        printed(base, "/entries/0/recovery/outcome", &labels, set),
    );
    let labels = variants![RecoveryCheck: Records Deposed RecordedHolder Unheld Fresh Volume Exhausted
        SuffixOnly Local Driver Ready HostId FirstReport NotHolding Unobserved Bump Preempt SecondReport
        NotSole Coverage Stale Restart Predecessor TakeOver Unparsed Holder Register SecondUnparsed
        Superseded Origin Persist EnrollWrite EnrollRefused Acquire Report Hold Write Read Activation
        Confirm Named Fencing Fence UnresolvedPage Release Retention Unfenced Window
        GeometryMismatch];
    let set = |r: &mut HostReport, v| first(r).recovery.check = Some(v);
    row(
        "recovery.check",
        printed(base, "/entries/0/recovery/check", &labels, set),
    );
    let labels = variants![RecoveryNext: Flip Hold Restart Stop];
    let set = |r: &mut HostReport, v| first(r).recovery.next = Some(v);
    row(
        "recovery.next",
        printed(base, "/entries/0/recovery/next", &labels, set),
    );
    let labels = variants![StoreClass: Unavailable Refused Unknown Absent Codec Successor Flip Stale
        AttemptsExhausted Regression Withdrawn Namespace Log];
    let set = |r: &mut HostReport, v| first(r).recovery.store = Some(v);
    row(
        "recovery.store",
        printed(base, "/entries/0/recovery/store", &labels, set),
    );
    let labels =
        variants![Phase: Starting Recovering Held Standby Serving Withdrawn Closing Parked];
    row(
        "phase",
        printed(base, "/entries/0/phase", &labels, |r, v| {
            first(r).phase = Some(v)
        }),
    );
    let labels = variants![Ended: Stopped Rerun Held Deposed Retire Refused Retired Fault RoleChanged
        Takeover];
    row(
        "ended",
        printed(base, "/entries/0/ended", &labels, |r, v| {
            first(r).ended = Some(v)
        }),
    );
    let labels = variants![Damage: Header Chunk Content Units Unread];
    let set = |r: &mut HostReport, v| {
        let kept = first(r).retention.as_mut();
        kept.expect("the case holds a retention").first_damage = Some(v);
    };
    let pointer = "/entries/0/retention/first_damage";
    row(
        "retention.first_damage",
        printed(base, pointer, &labels, set),
    );

    assert_eq!(tables.len(), 25);
    assert_eq!(Value::Object(tables), contract["labels"]);
}
