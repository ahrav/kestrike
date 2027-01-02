use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io;
use std::num::NonZeroU64;
use std::os::fd::{AsFd, AsRawFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use kestrike::bind::HeldDirectory;
use kestrike::failover::loss::Phase;
use kestrike::failover::records::{Host, LayoutRefusal, VolumeId};
use kestrike::failover::report::ReportError;
use kestrike::failover::report::status::{
    CLASSES, Class, MAX_LEN, MAX_ROWS, SCHEMA, StatusKey, StatusWriter, StoreAlarm, ZonePart,
};
use kestrike::failover::retire::Target;
use kestrike::failover::standbys::{Closed, Need, Zone};
use kestrike::failover::zone_loop::config::{CapBelowShards, Controller, OwnerBounds, ZoneConfig};
use kestrike::failover::zone_loop::directory::{DirectoryRefusal, SuccessionRefusal};
use kestrike::failover::zone_loop::observe::{Completeness, Source};
use kestrike::failover::zone_loop::status::{
    Blocker, EnrollPhase, Holds, Limit, Moved, ShardState, ShardStatus, Unserved, VerdictCounts,
    ZoneStatus,
};
use kestrike::net::ownership::{Shard, ShardGeneration};
use kestrike::storage::store::StoreError;
use serde_json::{Value, json};

use super::{
    Context, DirectoryRead, Held, JSON, Run, SEALED, Unread, Unstamped, document, line, name,
    publish, published, sealed_stamp,
};
use crate::check;
use crate::directory::DirectoryError;
use crate::file::FileError;
use crate::fixture::Scratch;
use crate::part::view;
use crate::state::tests::{covered, in_a_mount_namespace};

fn row(shard: u32, state: ShardState, blocker: Option<Blocker>) -> ShardStatus {
    ShardStatus {
        shard: Shard::new(shard).unwrap(),
        state,
        blocker,
        limit: None,
        target: None,
        closed: None,
        exposure_us: None,
        overdue: false,
        unserved: None,
        moved: None,
    }
}

/// A class for each row of [`status`], in the rows' order. The writer prints the classes its context holds: the third
/// row's class, `Fresh`, is one that its state, `Replacing`, does not fix, and it stands ahead of `Silent` here and
/// behind it in the classes' declared order, so a writer that took a row's class from its state, or that sorted its
/// context's classes before it paired them, would print another.
static ROWS: [Class; 6] = [
    Class::Served,
    Class::Recovering,
    Class::Fresh,
    Class::Silent,
    Class::Silent,
    Class::Silent,
];

/// The name the writer prints for each class, in the order of `CLASSES`.
const NAMES: [&str; 7] = [
    "Served",
    "Recovering",
    "Withdrawn",
    "Blocked",
    "Silent",
    "Cold",
    "Fresh",
];

fn part() -> ZonePart {
    ZonePart {
        tick: 5,
        stale_serving: 3,
        ..ZonePart::blank(Zone(1))
    }
}

static RUNS: LazyLock<BTreeMap<u32, u64>> = LazyLock::new(|| {
    (1..=64)
        .map(|shard| (shard, u64::from(shard) + 10))
        .collect()
});

const INVOCATION: &str = "0123456789abcdef0123456789abcdef";
const DIRECTORY: &str = "/etc/kestrike-reconciler/directory.json";
const DEBT_MAX_US: u64 = 1_000_000_007;
const DETACH_SETTLE_US: u64 = 400_000_003;

fn zone_config() -> ZoneConfig {
    let owner = OwnerBounds {
        registrant_max: 8,
        retry_max: 2,
        window: 36,
        report_deadline: 10,
        report_period: 20,
        clock_error: 5,
    };
    let directory = PathBuf::from(DIRECTORY);
    let (zone, name) = (Zone(1), "us-east-1a".to_owned());
    let period_us = 10_000_000;
    let absent = Controller::Absent;
    let defaults = ZoneConfig::defaults(zone, name, 1, owner, directory, period_us, absent);
    ZoneConfig {
        debt_max_us: DEBT_MAX_US,
        detach_settle_us: DETACH_SETTLE_US,
        ..defaults
    }
}

static RUN: LazyLock<Run> = LazyLock::new(|| Run::of(&zone_config(), Some(OsStr::new(INVOCATION))));

const HELD_SHA256: &str = "7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a7a";
const READ_SHA256: &str = "8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b8b";

static HELD: LazyLock<Held> = LazyLock::new(|| Held {
    version: 7,
    sha256: HELD_SHA256.to_owned(),
});

/// A context for the six rows of [`status`].
fn context(alarm: StoreAlarm) -> Context<'static> {
    Context {
        zone: 1,
        alarm,
        run: &RUN,
        read: &DirectoryRead::Admitted(7),
        read_sha256: Some(HELD_SHA256),
        held: Some(&HELD),
        now_us: 90,
        ended_us: 140,
        tick_us: 50,
        wall_us: 1_000,
        classes: &ROWS,
        unread: &RUNS,
        fault: None,
    }
}

/// A zone with a shard in each state whose variant carries fields, and one blocked shard.
fn status() -> ZoneStatus {
    let host = Host::new(12).unwrap();
    let mut enrolling = row(
        2,
        ShardState::Enrolling {
            need: Need::Standby,
            phase: EnrollPhase::Reserved,
            host,
        },
        None,
    );
    enrolling.target = Some(Target {
        generation: ShardGeneration::new(3).unwrap(),
        owner: Host::new(11).unwrap(),
        attempts: 4,
    });
    enrolling.exposure_us = Some(70);
    enrolling.overdue = true;
    enrolling.unserved = Some(Unserved {
        counted_us: 1_083_000_001,
        past: true,
        judged: false,
    });
    enrolling.moved = Some(Moved {
        count: 2,
        last_us: 40,
    });
    ZoneStatus {
        shards: vec![
            row(1, ShardState::NoCandidate, Some(Blocker::CensusFull)),
            enrolling,
            row(
                3,
                ShardState::Replacing {
                    phase: Phase::Created(VolumeId::new("vol-0a").unwrap()),
                },
                None,
            ),
            row(4, ShardState::Unobserved(Source::Directory), None),
            row(
                5,
                ShardState::Unobserved(Source::Store(StoreError::Unavailable)),
                None,
            ),
            row(
                6,
                ShardState::Unobserved(Source::Succession(SuccessionRefusal::Departed(
                    Host::new(13).unwrap(),
                ))),
                None,
            ),
        ],
        census: Some(2),
        cap: 4,
        cap_below: Some(CapBelowShards { cap: 4, shards: 5 }),
        inflight: Some(1),
        holders: Some(vec![(Shard::new(2).unwrap(), host)]),
        holds: Holds {
            warm_up: true,
            zone_host: true,
            operator: false,
        },
        verdicts: Some(VerdictCounts {
            live: 1,
            lost: 3,
            conflict: 0,
            unknown: 2,
        }),
        complete: Completeness {
            reports: false,
            instances: true,
            volumes: false,
            store: true,
        },
        unnamed: None,
        unjudged: 0,
        gate: None,
        owed: 0,
        tick: 5,
        started_us: 10,
    }
}

#[test]
fn the_document_renders_the_zone_status_states_and_blockers_by_name() {
    let status = status();
    let rendered = document(&status, &part(), &context(StoreAlarm::Clear));
    let empty = |shard: u32, state: &str, class: &str| json!({ "shard": shard, "state": state, "blocker": null, "limit": null, "closed": null, "target": null, "exposure_us": null, "overdue": false, "unserved_us": null, "unserved_past": false, "moved": null, "class": class });
    let mut no_candidate = empty(1, "NoCandidate", "Served");
    no_candidate["blocker"] = json!("CensusFull");
    let enrolling = json!({
        "shard": 2, "state": "Enrolling", "need": "Standby", "phase": "Reserved", "host": 12, "blocker": null,
        "limit": null, "closed": null,
        "target": { "generation": 3, "owner": 11, "attempts": 4 }, "exposure_us": 70, "overdue": true,
        "unserved_us": 1_083_000_001, "unserved_past": true,
        "moved": { "count": 2, "last_us": 40 },
        "class": "Recovering",
    });
    let mut replacing = empty(3, "Replacing", "Fresh");
    replacing["phase"] = json!("Created");
    replacing["volume"] = json!("vol-0a");
    let mut directory = empty(4, "Unobserved", "Silent");
    directory["source"] = json!("Directory");
    directory["error"] = Value::Null;
    directory["ticks"] = json!(14);
    let mut store = empty(5, "Unobserved", "Silent");
    store["source"] = json!("Store");
    store["error"] = json!("Unavailable");
    store["ticks"] = json!(15);
    let mut succession = empty(6, "Unobserved", "Silent");
    succession["source"] = json!("Succession");
    succession["error"] = json!("Departed(Host(13))");
    succession["ticks"] = json!(16);
    assert_eq!(
        rendered,
        json!({
            "format": 14, "status_schema": SCHEMA, "zone": 1, "tick": 5, "started_us": 10,
            "ended_us": 140, "overran": false,
            "observed_us": 90, "observed_at_us": 1_000,
            "run": {
                "invocation": INVOCATION, "directory": DIRECTORY,
                "debt_max_us": 1_000_000_007_u64, "detach_settle_us": 400_000_003,
            },
            "directory_version": 7, "directory_read": { "outcome": "admitted", "version": 7 },
            "directory_held": { "version": 7, "sha256": HELD_SHA256 },
            "client": "Admitted", "store_alarm": "Clear", "census": 2, "cap": 4,
            "cap_below": { "cap": 4, "shards": 5 }, "inflight": 1,
            "unit_holders": [{ "shard": 2, "host": 12 }], "owed": 0,
            "holds": { "warm_up": true, "zone_host": true, "operator": false },
            "verdicts": { "live": 1, "lost": 3, "conflict": 0, "unknown": 2 },
            "complete": { "reports": false, "instances": true, "volumes": false, "store": true },
            "unnamed_volumes": null,
            "gate": null,
            "shards": [no_candidate, enrolling, replacing, directory, store, succession],
            "part": view(&part()),
        })
    );
    assert_eq!(rendered["part"]["stale_serving"], json!(3));
    let withdrawn = document(&status, &part(), &context(StoreAlarm::Regression));
    assert_eq!(withdrawn["client"], json!("ClientWithdrawn"));
    assert_eq!(withdrawn["store_alarm"], json!("Regression"));
}

/// `run.invocation` prints the value if it consists of exactly 32 lowercase hexadecimal digits and `null` otherwise.
#[test]
fn the_run_member_holds_an_invocation_of_32_lowercase_hexadecimal_digits_and_null_for_any_other() {
    let member = |config: &ZoneConfig, invocation: Option<&OsStr>| {
        let run = Run::of(config, invocation);
        let context = Context {
            run: &run,
            ..context(StoreAlarm::Clear)
        };
        document(&status(), &part(), &context)["run"].take()
    };
    let config = zone_config();
    let invocation =
        |value: Option<&[u8]>| member(&config, value.map(OsStr::from_bytes))["invocation"].take();
    assert_eq!(invocation(Some(INVOCATION.as_bytes())), json!(INVOCATION));
    let malformed: [&[u8]; 7] = [
        b"0123456789abcdef0123456789abcde",
        b"0123456789abcdef0123456789abcdef0",
        b"0123456789ABCDEF0123456789ABCDEF",
        b"0123456789abcdef0123456789abcdeg",
        b"",
        b"0123456789abcdef0123456789abcde\n",
        b"0123456789abcdef0123456789abcd\xc3\x28",
    ];
    for value in malformed {
        assert_eq!(invocation(Some(value)), Value::Null, "{value:?}");
    }
    assert_eq!(invocation(None), Value::Null);
    let unspelled = ZoneConfig {
        directory: PathBuf::from(OsStr::from_bytes(b"/etc/\xff/directory.json")),
        ..zone_config()
    };
    assert_eq!(member(&unspelled, None)["directory"], Value::Null);
}

#[test]
fn directory_read_states_the_admitted_version_the_refusing_check_or_the_kind_of_the_failed_read() {
    let members = |read: &DirectoryRead| {
        let context = Context {
            read,
            read_sha256: Some(READ_SHA256),
            ..context(StoreAlarm::Clear)
        };
        let rendered = document(&status(), &part(), &context);
        let member = |name: &str| rendered.get(name).expect(name).clone();
        (member("directory_read"), member("directory_version"))
    };
    let refused = |check: &str| {
        let read = json!({ "outcome": "refused", "check": check, "sha256": READ_SHA256 });
        (read, Value::Null)
    };
    let host = Host::new(12).unwrap();
    let secret = "the report key of host 12: 1212".to_owned();
    let failures = [
        (DirectoryError::File(FileError::NotRegular), "NotRegular"),
        (DirectoryError::File(FileError::Owner), "Owner"),
        (DirectoryError::File(FileError::Writable), "Writable"),
        (DirectoryError::File(FileError::Shared), "Shared"),
        (
            DirectoryError::File(FileError::TooLarge(4 << 20)),
            "TooLarge(4194304)",
        ),
        (DirectoryError::Syntax(secret.clone()), "Syntax"),
        (DirectoryError::Format(1), "Format"),
        (DirectoryError::Value(secret), "Value"),
        (
            DirectoryError::Refused(DirectoryRefusal::MissingKey(host)),
            "MissingKey(Host(12))",
        ),
        (
            DirectoryError::Refused(DirectoryRefusal::Layout(
                Shard::new(3).unwrap(),
                LayoutRefusal::TooFewSlots { slots: 2 },
            )),
            "Layout(Shard(3), TooFewSlots { slots: 2 })",
        ),
    ];
    for (error, check) in failures {
        let unread = check::Unread::File(error);
        assert_eq!(
            members(&DirectoryRead::failed(&unread)),
            refused(check),
            "{unread:?}"
        );
    }
    let foreign = check::Unread::Zone {
        config: Zone(1),
        file: Zone(2),
    };
    assert_eq!(members(&DirectoryRead::failed(&foreign)), refused("Zone"));
    let denied = check::Unread::File(DirectoryError::File(FileError::Io(
        io::ErrorKind::PermissionDenied.into(),
    )));
    assert_eq!(
        members(&DirectoryRead::failed(&denied)),
        (
            json!({ "outcome": "unread", "kind": "PermissionDenied" }),
            Value::Null
        )
    );
    assert_eq!(
        members(&DirectoryRead::Admitted(9)),
        (json!({ "outcome": "admitted", "version": 9 }), json!(9))
    );
    let observed = |source| members(&DirectoryRead::observed(&Err(source)));
    assert_eq!(
        observed(Source::Succession(SuccessionRefusal::Departed(host))),
        (
            json!({ "outcome": "refused", "succession": "Departed(Host(12))", "sha256": READ_SHA256 }),
            Value::Null
        )
    );
    assert_eq!(observed(Source::Directory), refused("Directory"));
    assert_eq!(
        observed(Source::Store(StoreError::Unavailable)),
        (Value::Null, Value::Null)
    );
}

#[test]
fn directory_held_states_the_loop_s_version_and_digest_under_every_read_and_null_where_it_holds_none()
 {
    let member = |read: &DirectoryRead, read_sha256, held| {
        let context = Context {
            read,
            read_sha256,
            held,
            ..context(StoreAlarm::Clear)
        };
        let mut rendered = document(&status(), &part(), &context);
        (
            rendered["directory_read"].take(),
            rendered["directory_held"].take(),
        )
    };
    let loop_holds = json!({ "version": 7, "sha256": HELD_SHA256 });
    let host = Host::new(12).unwrap();
    let by_succession = DirectoryRead::Succession(SuccessionRefusal::Unretired(host));
    assert_eq!(
        member(&by_succession, Some(READ_SHA256), Some(&*HELD)),
        (
            json!({ "outcome": "refused", "succession": "Unretired(Host(12))", "sha256": READ_SHA256 }),
            loop_holds.clone()
        )
    );
    let ahead_of_the_read = DirectoryRead::Check("Owner".to_owned());
    assert_eq!(
        member(&ahead_of_the_read, None, Some(&*HELD)),
        (
            json!({ "outcome": "refused", "check": "Owner", "sha256": null }),
            loop_holds.clone()
        )
    );
    let unread = DirectoryRead::Unread(io::ErrorKind::NotFound);
    assert_eq!(
        member(&unread, None, Some(&*HELD)),
        (
            json!({ "outcome": "unread", "kind": "NotFound" }),
            loop_holds
        )
    );
    let first = DirectoryRead::Check("Syntax".to_owned());
    assert_eq!(
        member(&first, Some(READ_SHA256), None),
        (
            json!({ "outcome": "refused", "check": "Syntax", "sha256": READ_SHA256 }),
            Value::Null
        )
    );
}

/// A row whose store error is `Unavailable` names the context's fault behind it, and no other row's `error`
/// changes: under a fault the `Unavailable` row reads `Unavailable(AccessDeniedException)`, a row whose store
/// error is `Absent`, the succession row and the directory row read as they do under no fault, and under no fault
/// the row reads `Unavailable` alone.
#[test]
fn an_unavailable_row_names_the_fault_its_context_holds_and_no_other_row_changes() {
    let mut status = status();
    status.shards[0] = row(
        1,
        ShardState::Unobserved(Source::Store(StoreError::Absent)),
        None,
    );
    let errors = |fault| {
        let context = Context {
            fault,
            ..context(StoreAlarm::Clear)
        };
        let rendered = document(&status, &part(), &context);
        let rows = rendered["shards"].as_array().unwrap();
        let errors: Vec<Value> = rows.iter().map(|row| row["error"].clone()).collect();
        errors
    };
    let rest = |unavailable: &str| {
        let departed = json!("Departed(Host(13))");
        let absent = json!("Absent");
        let unset = json!(null);
        [
            absent,
            unset.clone(),
            unset.clone(),
            unset,
            json!(unavailable),
            departed,
        ]
    };
    assert_eq!(errors(None), rest("Unavailable"));
    assert_eq!(
        errors(Some("AccessDeniedException")),
        rest("Unavailable(AccessDeniedException)")
    );
}

/// Each row's `class` is the class the context holds at the row's place, under its variant name. Seven rows of the
/// state `Initial`, which alone fixes the class `Fresh`, under a context with one of each class, print the seven
/// names in the classes' order: the context alone decides a row's class, and a writer that asked the row's state
/// first would print `Fresh` seven times.
#[test]
fn each_row_prints_the_class_its_context_holds_for_it_by_name() {
    let mut status = status();
    status.shards = (1..=7)
        .map(|shard| row(shard, ShardState::Initial, None))
        .collect();
    let context = Context {
        classes: CLASSES,
        ..context(StoreAlarm::Clear)
    };
    let rendered = document(&status, &part(), &context);
    let printed: Vec<&str> = (rendered["shards"].as_array().unwrap().iter())
        .map(|shard| shard["class"].as_str().unwrap())
        .collect();
    assert_eq!(printed, NAMES);
}

/// A row prints the class its context holds at the row's place, whatever state and blocker the row holds and
/// whatever its shard's number. One row of each state the survey gives, an unread row from each source among them,
/// under seven contexts that between them put each of the seven classes at each place: every row prints the class at
/// its place, by name. A writer that classed a row of some state itself, an unread row as `Silent` or an impaired
/// volume as `Blocked`, would print its own class for that row under six of the seven contexts. The rows' shards
/// number 2 and up and then 1, each row carrying the next place's number, so a writer that looked a class up by a
/// shard's number would print the next place's class. The seven contexts run once for each blocker and once with
/// none, the blockers moving one place a run, so each state meets each blocker and no blocker: a writer that classed
/// a row by its blocker, a held owner's row as `Blocked`, would print its own class for that row as well.
#[test]
fn a_row_of_each_state_prints_the_class_at_its_place_in_the_context() {
    let host = Host::new(12).unwrap();
    let enrolling = ShardState::Enrolling {
        need: Need::Standby,
        phase: EnrollPhase::Reserved,
        host,
    };
    let replacing = ShardState::Replacing {
        phase: Phase::Issued,
    };
    let departed = SuccessionRefusal::Departed(host);
    let states = [
        ShardState::Protected,
        ShardState::Initial,
        enrolling,
        ShardState::NoCandidate,
        ShardState::Closed,
        ShardState::StandbyUnknown,
        ShardState::StandbySilent,
        ShardState::StandbyUnhealthy,
        ShardState::OwnerUnknown,
        ShardState::VolumeImpaired,
        ShardState::LossUnconfirmed,
        replacing,
        ShardState::ReplacementHeld,
        ShardState::ReplacementExhausted,
        ShardState::RetirementRequested,
        ShardState::Unobserved(Source::Directory),
        ShardState::Unobserved(Source::Store(StoreError::Unavailable)),
        ShardState::Unobserved(Source::Succession(departed)),
    ];
    let mut status = status();
    let numbered = |place: usize| (place + 1) % states.len() + 1;
    let blockers: Vec<Option<Blocker>> = (std::iter::once(None))
        .chain(Blocker::ALL.map(Some))
        .collect();
    for run in 0..blockers.len() {
        let blocker = |place: usize| blockers[(place + run) % blockers.len()];
        status.shards = (states.iter().enumerate())
            .map(|(place, state)| row(numbered(place) as u32, *state, blocker(place)))
            .collect();
        for turn in 0..CLASSES.len() {
            let held = |place: usize| (place + turn) % CLASSES.len();
            let classes: Vec<Class> = (0..states.len())
                .map(|place| CLASSES[held(place)])
                .collect();
            let context = Context {
                classes: &classes,
                ..context(StoreAlarm::Clear)
            };
            let rendered = document(&status, &part(), &context);
            let rows = rendered["shards"].as_array().unwrap();
            assert_eq!(rows.len(), states.len());
            for (place, (row, state)) in rows.iter().zip(&states).enumerate() {
                let class = classes[place];
                let blocker = blocker(place);
                assert_eq!(row["shard"], json!(numbered(place)), "{state:?}");
                let printed = blocker.map(|blocker| format!("{blocker:?}"));
                assert_eq!(row["blocker"], json!(printed), "{state:?}");
                assert_eq!(
                    row["class"],
                    json!(NAMES[held(place)]),
                    "a {state:?} row with {blocker:?} under {class:?}"
                );
            }
        }
    }
}

/// The document prints every row of its status with the class its context holds for it, past the number of
/// exception rows a sealed zone part holds as well. Of two rows more than that number, every row holds `Silent`, a
/// class whose shard takes an exception row, but the first row behind the bound, which alone holds `Blocked`. Rows
/// of one age stand in a part by shard, so a part of these rows would leave that row out, and no row it kept would
/// hold its class. The document prints as many rows as the status holds, its rows of class `Blocked` are that one
/// shard, and every other row prints `Silent`. A writer that cut its rows at the sealed part's bound would drop the
/// blocked row and print a whole document, and a writer that kept a class for as many rows outside `Served` as a
/// part has room for, and printed `Served` on the rest, would print no `Blocked` row.
#[test]
fn a_blocked_row_past_the_sealed_part_s_row_bound_is_printed() {
    let rows = MAX_ROWS + 2;
    let mut status = status();
    status.shards = (1..=rows as u32)
        .map(|shard| row(shard, ShardState::Protected, None))
        .collect();
    let mut classes = vec![Class::Silent; rows];
    classes[MAX_ROWS] = Class::Blocked;
    let context = Context {
        classes: &classes,
        ..context(StoreAlarm::Clear)
    };
    let rendered = document(&status, &part(), &context);
    let printed = rendered["shards"].as_array().unwrap();
    assert_eq!(printed.len(), rows);
    let of = |class: &str| -> Vec<&Value> {
        (printed.iter())
            .filter(|row| row["class"] == json!(class))
            .map(|row| &row["shard"])
            .collect()
    };
    assert_eq!(of("Blocked"), [&json!(MAX_ROWS + 1)]);
    assert_eq!(of("Silent").len(), rows - 1);
}

/// The document pairs rows with classes by place, and panics on a context whose class count differs from the
/// status's row count, fewer or more: such a pairing would name for a shard a class the tick counted for another.
/// The panic is the count check's own, by its message, so a pairing that ran past a short list does not pass for it.
#[test]
fn a_context_with_another_count_of_classes_than_rows_is_refused() {
    let status = status();
    for count in [5, 7] {
        let classes = vec![Class::Silent; count];
        let context = Context {
            classes: &classes,
            ..context(StoreAlarm::Clear)
        };
        let refused =
            std::panic::catch_unwind(|| document(&status, &part(), &context)).unwrap_err();
        let message = (refused.downcast_ref::<String>().map(String::as_str))
            .or_else(|| refused.downcast_ref::<&str>().copied())
            .unwrap_or_default();
        assert!(
            message.contains("the context holds one class for each row of the status"),
            "{count} classes for six rows: {message}"
        );
    }
}

#[test]
fn an_unobserved_row_counts_its_consecutive_ticks_whatever_its_source_and_a_read_ends_the_run() {
    let unread = |source| ShardState::Unobserved(source);
    let store = Source::Store(StoreError::Unavailable);
    let refused = Source::Succession(SuccessionRefusal::Version);
    let ticks: [(u64, [ShardState; 2]); 7] = [
        (1, [unread(store), ShardState::Protected]),
        (2, [unread(refused), unread(store)]),
        (3, [unread(Source::Directory), unread(store)]),
        (3, [unread(store), unread(store)]),
        (4, [ShardState::Protected, unread(store)]),
        (5, [unread(store), unread(store)]),
        (1, [unread(store), unread(store)]),
    ];
    let expected: [&[(u32, u64)]; 7] = [
        &[(1, 1)],
        &[(1, 2), (2, 1)],
        &[(1, 3), (2, 2)],
        &[(1, 3), (2, 2)],
        &[(2, 3)],
        &[(1, 1), (2, 4)],
        &[(1, 2), (2, 5)],
    ];
    let mut runs = Unread::default();
    for (step, ((tick, states), expected)) in ticks.into_iter().zip(expected).enumerate() {
        let mut status = status();
        status.tick = tick;
        status.shards = vec![row(1, states[0], None), row(2, states[1], None)];
        let counted: Vec<(u32, u64)> = (runs.count(&status).iter())
            .map(|(shard, run)| (*shard, *run))
            .collect();
        assert_eq!(counted, expected, "step {step}");
    }
}

#[test]
fn a_row_in_another_state_prints_no_ticks_and_an_unobserved_row_with_no_count_is_refused() {
    let mut status = status();
    status.shards.truncate(4);
    let none = BTreeMap::new();
    let context = Context {
        classes: &ROWS[..4],
        unread: &none,
        ..context(StoreAlarm::Clear)
    };
    let refused = std::panic::catch_unwind(|| document(&status, &part(), &context)).unwrap_err();
    let message = (refused.downcast_ref::<String>().map(String::as_str))
        .or_else(|| refused.downcast_ref::<&str>().copied())
        .unwrap_or_default();
    assert!(
        message.contains("the context holds a count for each Unobserved row"),
        "{message}"
    );
    status.shards.truncate(3);
    let context = Context {
        classes: &ROWS[..3],
        ..context
    };
    let rendered = document(&status, &part(), &context);
    for row in rendered["shards"].as_array().unwrap() {
        assert_eq!(row.get("ticks"), None, "{row}");
    }
}

#[test]
fn a_part_of_another_zone_or_tick_than_the_status_is_refused() {
    let status = status();
    let other_zone = ZonePart {
        tick: 5,
        ..ZonePart::blank(Zone(2))
    };
    let other_tick = ZonePart {
        tick: 6,
        ..ZonePart::blank(Zone(1))
    };
    for part in [other_zone, other_tick] {
        let context = context(StoreAlarm::Clear);
        let refused = std::panic::catch_unwind(|| document(&status, &part, &context)).unwrap_err();
        let message = (refused.downcast_ref::<String>().map(String::as_str))
            .or_else(|| refused.downcast_ref::<&str>().copied())
            .unwrap_or_default();
        assert!(
            message.contains("the part is the zone part of the status's tick"),
            "zone {} tick {}: {message}",
            part.zone.0,
            part.tick
        );
    }
}

/// A tick whose `ZoneStatus` holds no in-flight count and no verdict counts writes `null` for each, so a reader
/// tells a tick that formed no host verdicts from one that counted no host in any class.
#[test]
fn absent_inflight_and_verdicts_are_null_and_zero_counts_are_counts() {
    let mut status = status();
    status.inflight = None;
    status.verdicts = None;
    let absent = document(&status, &part(), &context(StoreAlarm::Clear));
    assert_eq!(absent["inflight"], Value::Null);
    assert_eq!(absent["verdicts"], Value::Null);
    status.inflight = Some(0);
    status.verdicts = Some(VerdictCounts::default());
    let zero = document(&status, &part(), &context(StoreAlarm::Clear));
    assert_eq!(zero["inflight"], json!(0));
    assert_eq!(
        zero["verdicts"],
        json!({ "live": 0, "lost": 0, "conflict": 0, "unknown": 0 })
    );
}

/// A shard the plan reads closed names the bound its active volume stands at, under the cause's variant name, for
/// each cause; a shard with no cause writes `null`.
#[test]
fn a_closed_shard_names_its_cause_and_a_shard_without_one_writes_null() {
    let causes = [
        (Closed::LiveCap, "LiveCap"),
        (Closed::EntryCap, "EntryCap"),
        (Closed::PairCap, "PairCap"),
        (Closed::OwnEntry, "OwnEntry"),
        (Closed::KeyTaken, "KeyTaken"),
    ];
    for (cause, text) in causes {
        let mut status = status();
        let mut closed = row(1, ShardState::Closed, Some(Blocker::AttachClosed));
        closed.closed = Some(cause);
        status.shards = vec![closed, row(2, ShardState::Protected, None)];
        let context = Context {
            classes: &ROWS[..2],
            ..context(StoreAlarm::Clear)
        };
        let rendered = document(&status, &part(), &context);
        let shards = &rendered["shards"];
        assert_eq!(
            (&shards[0]["state"], &shards[0]["closed"]),
            (&json!("Closed"), &json!(text))
        );
        assert_eq!(shards[1]["closed"], Value::Null);
    }
}

/// The zone's count of unnamed volumes is the survey's count, zero included, and `null` on a tick whose
/// `ZoneStatus` holds none, so a reader tells a tick that counted no such volume from one whose count did not read.
#[test]
fn the_unnamed_count_is_a_count_and_null_when_the_tick_holds_none() {
    let mut status = status();
    for (unnamed, rendered) in [
        (None, Value::Null),
        (Some(0), json!(0)),
        (Some(2), json!(2)),
    ] {
        status.unnamed = unnamed;
        let document = document(&status, &part(), &context(StoreAlarm::Clear));
        assert_eq!(document["unnamed_volumes"], rendered, "{unnamed:?}");
    }
}

/// The refusal of a `Succession` shard is its `SuccessionRefusal` variant with the host it names, for each variant.
#[test]
fn a_succession_shard_names_its_refusal_as_its_error() {
    let host = Host::new(13).unwrap();
    let refusals = [
        (SuccessionRefusal::Zone, "Zone"),
        (SuccessionRefusal::Version, "Version"),
        (SuccessionRefusal::Departed(host), "Departed(Host(13))"),
        (SuccessionRefusal::Unretired(host), "Unretired(Host(13))"),
        (SuccessionRefusal::Reassigned(host), "Reassigned(Host(13))"),
        (SuccessionRefusal::Rezoned(host), "Rezoned(Host(13))"),
    ];
    for (refusal, text) in refusals {
        let mut status = status();
        status.shards = vec![row(
            1,
            ShardState::Unobserved(Source::Succession(refusal)),
            None,
        )];
        let context = Context {
            classes: &ROWS[..1],
            ..context(StoreAlarm::Clear)
        };
        let rendered = document(&status, &part(), &context);
        let shard = &rendered["shards"][0];
        assert_eq!(
            (&shard["state"], &shard["source"], &shard["error"]),
            (&json!("Unobserved"), &json!("Succession"), &json!(text))
        );
    }
}

/// A `Replacing` shard names its phase, and its volume once the phase holds one: `Open` and `Issued` write a `null`
/// volume.
#[test]
fn a_replacing_shard_names_its_phase_and_a_null_volume_before_one_is_created() {
    let phases = [
        (Phase::Open, "Open", Value::Null),
        (Phase::Issued, "Issued", Value::Null),
        (
            Phase::Created(VolumeId::new("vol-0b").unwrap()),
            "Created",
            json!("vol-0b"),
        ),
    ];
    for (phase, label, volume) in phases {
        let mut status = status();
        status.shards = vec![row(1, ShardState::Replacing { phase }, None)];
        let context = Context {
            classes: &ROWS[..1],
            ..context(StoreAlarm::Clear)
        };
        let rendered = document(&status, &part(), &context);
        let shard = &rendered["shards"][0];
        assert_eq!(
            (&shard["state"], &shard["phase"], &shard["volume"]),
            (&json!("Replacing"), &json!(label), &volume)
        );
    }
}

/// `overran` is true exactly when the tick's duration, `ended_us - observed_us`, passes `tick_us`: a tick that
/// lasts exactly `tick_us` did not overrun.
#[test]
fn overran_is_true_only_past_the_tick_period() {
    let status = status();
    for (ended_us, overran) in [(90, false), (140, false), (141, true), (1_000, true)] {
        let context = Context {
            ended_us,
            ..context(StoreAlarm::Clear)
        };
        let rendered = document(&status, &part(), &context);
        assert_eq!(rendered["ended_us"], json!(ended_us));
        assert_eq!(rendered["overran"], json!(overran), "ended at {ended_us}");
        assert_eq!(context.duration_us(), ended_us - 90);
    }
}

#[test]
fn the_line_counts_states_and_blockers_and_names_the_holds_sources_and_client() {
    let status = status();
    assert_eq!(
        line(&status, &context(StoreAlarm::Clear)),
        "tick=5 zone=1 shards=6 states=Enrolling:1,NoCandidate:1,Replacing:1,Unobserved:3 \
         blockers=CensusFull:1 limits=- census=2 cap=4 inflight=1 owed=0 holds=warm_up,zone_host \
         complete=instances,store client=Admitted"
    );
    let mut empty = status;
    empty.shards.clear();
    empty.census = None;
    empty.inflight = None;
    empty.holds.warm_up = false;
    empty.holds.zone_host = false;
    empty.complete = Completeness::default();
    assert_eq!(
        line(&empty, &context(StoreAlarm::Log)),
        "tick=5 zone=1 shards=0 states=- blockers=- limits=- census=- cap=4 inflight=unread owed=0 holds=- \
         complete=- client=ClientWithdrawn(Log)"
    );
}

#[test]
fn a_tick_with_an_owed_abandon_prints_one_and_the_next_tick_with_none_prints_zero() {
    let printed = |tick: u64, owed: usize| {
        let base = status();
        let status = ZoneStatus { tick, owed, ..base };
        let part = ZonePart { tick, ..part() };
        let context = context(StoreAlarm::Clear);
        let document = document(&status, &part, &context);
        let line = line(&status, &context);
        let fields: Vec<String> = (line.split(' '))
            .filter_map(|field| field.strip_prefix("owed="))
            .map(str::to_owned)
            .collect();
        (document["owed"].clone(), fields)
    };
    assert_eq!(printed(5, 1), (json!(1), vec!["1".to_owned()]));
    assert_eq!(printed(6, 0), (json!(0), vec!["0".to_owned()]));
}

#[test]
fn a_tick_whose_survey_read_no_directory_prints_the_owed_count_its_status_holds() {
    let base = status();
    let status = ZoneStatus {
        shards: vec![
            row(4, ShardState::Unobserved(Source::Directory), None),
            row(5, ShardState::Unobserved(Source::Directory), None),
        ],
        census: None,
        inflight: None,
        holders: None,
        verdicts: None,
        complete: Completeness::default(),
        owed: 2,
        ..base
    };
    let context = Context {
        read: &DirectoryRead::Unread(std::io::ErrorKind::NotFound),
        classes: &ROWS[3..5],
        ..context(StoreAlarm::Clear)
    };
    let rendered = document(&status, &part(), &context);
    for unread in [
        "census",
        "inflight",
        "unit_holders",
        "verdicts",
        "directory_version",
    ] {
        assert_eq!(rendered[unread], Value::Null, "{unread}");
    }
    assert_eq!(rendered["owed"], json!(2));
    let line = line(&status, &context);
    assert!(
        line.contains(" census=- cap=4 inflight=unread owed=2 holds="),
        "{line}"
    );
}

/// The fixture places shard 7 before shard 4 to verify that `document` preserves `status.holders` order.
#[test]
fn a_waiting_row_names_its_limit_and_the_document_lists_the_unit_holders_in_the_status_s_order() {
    let host = |number| Host::new(number).unwrap();
    let enrolling = |shard: u32, phase, limit| {
        let need = Need::Standby;
        let host = host(12);
        let state = ShardState::Enrolling { need, phase, host };
        ShardStatus {
            limit,
            ..row(shard, state, None)
        }
    };
    let (window, units) = (Limit::AttachStartsPerWindow, Limit::EnrollInflightMax);
    let mut status = status();
    status.shards = vec![
        enrolling(1, EnrollPhase::Unreserved, Some(window)),
        enrolling(2, EnrollPhase::Unreserved, Some(units)),
        enrolling(3, EnrollPhase::Reserved, Some(units)),
        enrolling(4, EnrollPhase::Unreserved, None),
    ];
    let unit = |shard: u32, number| (Shard::new(shard).unwrap(), host(number));
    status.holders = Some(vec![unit(7, 14), unit(4, 12)]);
    let context = Context {
        classes: &ROWS[..4],
        ..context(StoreAlarm::Clear)
    };
    let rendered = document(&status, &part(), &context);
    let rows = rendered["shards"].as_array().unwrap();
    let limits: Vec<&Value> = rows.iter().map(|row| &row["limit"]).collect();
    let (window, units) = (json!("AttachStartsPerWindow"), json!("EnrollInflightMax"));
    assert_eq!(limits, [&window, &units, &units, &Value::Null]);
    assert_eq!(
        rendered["unit_holders"],
        json!([{ "shard": 7, "host": 14 }, { "shard": 4, "host": 12 }])
    );
    let printed = line(&status, &context);
    let counted = " blockers=- limits=AttachStartsPerWindow:1,EnrollInflightMax:2 census=2 ";
    assert!(printed.contains(counted), "{printed}");
    status.holders = None;
    let unread = document(&status, &part(), &context);
    assert_eq!(unread["unit_holders"], Value::Null);
}

/// The line counts every shard a blocker holds and lists the blockers by name, and names the operator hold and the
/// report source when they are set.
#[test]
fn the_line_counts_each_blocker_and_names_every_hold_and_source() {
    let mut status = status();
    status.shards = vec![
        row(1, ShardState::NoCandidate, Some(Blocker::CensusFull)),
        row(2, ShardState::NoCandidate, Some(Blocker::CensusFull)),
        row(3, ShardState::OwnerUnknown, Some(Blocker::OwnerNotReady)),
        row(4, ShardState::Protected, None),
    ];
    status.holds.operator = true;
    status.complete = Completeness {
        reports: true,
        instances: true,
        volumes: true,
        store: true,
    };
    assert_eq!(
        line(&status, &context(StoreAlarm::Clear)),
        "tick=5 zone=1 shards=4 states=NoCandidate:2,OwnerUnknown:1,Protected:1 \
         blockers=CensusFull:2,OwnerNotReady:1 limits=- census=2 cap=4 inflight=1 owed=0 \
         holds=warm_up,zone_host,operator complete=reports,instances,volumes,store client=Admitted"
    );
}

/// Each state's name is its variant's name as `ZoneStatus` spells it, the leading identifier of its `Debug` form.
#[test]
fn every_state_is_named_by_its_variant() {
    let host = Host::new(12).unwrap();
    let states = [
        ShardState::Protected,
        ShardState::Initial,
        ShardState::Enrolling {
            need: Need::Fresh,
            phase: EnrollPhase::Attached,
            host,
        },
        ShardState::NoCandidate,
        ShardState::Closed,
        ShardState::StandbyUnknown,
        ShardState::StandbySilent,
        ShardState::StandbyUnhealthy,
        ShardState::OwnerUnknown,
        ShardState::VolumeImpaired,
        ShardState::LossUnconfirmed,
        ShardState::Replacing { phase: Phase::Open },
        ShardState::ReplacementHeld,
        ShardState::ReplacementExhausted,
        ShardState::RetirementRequested,
        ShardState::Unobserved(Source::Store(StoreError::Unavailable)),
    ];
    for state in states {
        let debug = format!("{state:?}");
        let variant = debug
            .split(|c: char| !c.is_ascii_alphanumeric())
            .next()
            .unwrap();
        assert_eq!(name(&state), variant, "{debug}");
    }
}

fn open(path: &Path) -> HeldDirectory {
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(path)
        .unwrap();
    HeldDirectory::duplicate(directory.as_fd()).unwrap()
}

fn tick_of(path: &Path) -> Value {
    serde_json::from_slice::<Value>(&fs::read(path).unwrap()).unwrap()["tick"].clone()
}

/// A tick whose seal failed removes the previous tick's sealed status, so none outlives its tick's document. A
/// later tick without a seal finds no sealed status to remove and still replaces the document.
#[test]
fn a_failed_seal_removes_the_previous_sealed_status() {
    let scratch = Scratch::new("publish");
    let directory = open(scratch.path());
    let sealed = scratch.path().join(SEALED);
    publish(&directory, &json!({ "tick": 1 }), Some(b"sealed")).unwrap();
    assert_eq!(fs::read(&sealed).unwrap(), b"sealed");
    publish(&directory, &json!({ "tick": 2 }), None).unwrap();
    assert!(!sealed.exists());
    assert_eq!(tick_of(&scratch.path().join(JSON)), json!(2));
    publish(&directory, &json!({ "tick": 3 }), None).unwrap();
    assert!(!sealed.exists());
    assert_eq!(tick_of(&scratch.path().join(JSON)), json!(3));
}

#[test]
fn a_publish_that_fails_to_stage_leaves_the_previous_files() {
    let scratch = Scratch::new("publish-blocked");
    let directory = open(scratch.path());
    publish(&directory, &json!({ "tick": 1 }), Some(b"sealed-1")).unwrap();
    for name in [JSON, SEALED] {
        let staged = scratch.path().join(format!(".{name}.staged"));
        fs::create_dir(&staged).unwrap();
        let error = publish(&directory, &json!({ "tick": 2 }), Some(b"sealed-2")).unwrap_err();
        assert!(
            error.to_string().starts_with(&format!("{name}: ")),
            "{error}"
        );
        assert_eq!(tick_of(&scratch.path().join(JSON)), json!(1));
        assert_eq!(fs::read(scratch.path().join(SEALED)).unwrap(), b"sealed-1");
        fs::remove_dir(&staged).unwrap();
    }
}

/// Each directory sync of a publish answers with success, and what is asked behind it fails: the file of the rename, or
/// the directory where a tick with no seal removed the old one. The publish is unconfirmed in that file's name. Behind
/// the first of the two the old document still stands, and behind the second the new one does. A publish that takes the
/// directory's answer alone succeeds.
#[test]
fn a_publish_whose_file_fails_behind_its_directory_s_sync_is_unconfirmed_in_that_file_s_name() {
    let seal = Some(&b"sealed-2"[..]);
    for (seal, failing, name, tick) in [
        (seal, 1, SEALED, 1),
        (seal, 2, JSON, 2),
        (None, 1, SEALED, 1),
    ] {
        for errno in [libc::ENOSPC, libc::EIO] {
            let scratch = Scratch::new("publish-unconfirmed");
            let directory = open(scratch.path());
            publish(&directory, &json!({ "tick": 1 }), Some(b"sealed-1")).unwrap();
            let mut calls = 0;
            let mut lost = |_: &fs::File| {
                calls += 1;
                match calls == failing {
                    true => Err(io::Error::from_raw_os_error(errno)),
                    false => Ok(()),
                }
            };
            let document = json!({ "tick": 2 });
            let published = published(&directory, &document, seal, &mut lost);
            let error = published.unwrap_err();
            let told = format!("{name}: {}", io::Error::from_raw_os_error(errno));
            assert_eq!(error.to_string(), told);
            assert_eq!(tick_of(&scratch.path().join(JSON)), json!(tick));
            let stands = fs::read(scratch.path().join(SEALED)).ok();
            assert_eq!(stands.as_deref(), seal);
        }
    }
}

/// `publish` installs the sealed status before the document. A directory at `status.sealed` fails the seal's rename
/// and its removal, and each failed publish leaves `status.json` at the previous tick.
#[test]
fn a_publish_that_fails_at_the_sealed_status_leaves_the_previous_document() {
    let scratch = Scratch::new("publish-order");
    let directory = open(scratch.path());
    publish(&directory, &json!({ "tick": 1 }), Some(b"sealed-1")).unwrap();
    let sealed = scratch.path().join(SEALED);
    fs::remove_file(&sealed).unwrap();
    fs::create_dir(&sealed).unwrap();
    for seal in [Some(b"sealed-2".as_slice()), None] {
        let error = publish(&directory, &json!({ "tick": 2 }), seal).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::IsADirectory, "{error}");
        assert!(
            error.to_string().starts_with(&format!("{SEALED}: ")),
            "{error}"
        );
        assert_eq!(tick_of(&scratch.path().join(JSON)), json!(1));
    }
}

/// `publish` syncs the directory after it installs or removes the sealed status and before it renames the
/// document. `publish` can create, rename, and remove entries relative to an `O_PATH` directory descriptor, but
/// `fsync` on that descriptor fails with `EBADF`. The publish returns that error under the sealed status's name
/// and leaves `status.json` at the previous tick. The setting of a time fails on that descriptor as well, so a tick
/// with no seal would give the same answer with the sync's error passed over: the second run shows that nothing is
/// asked behind a sync that failed.
#[test]
fn a_publish_whose_directory_sync_fails_behind_the_sealed_status_leaves_the_previous_document() {
    let scratch = Scratch::new("publish-unsynced");
    publish(
        &open(scratch.path()),
        &json!({ "tick": 1 }),
        Some(b"sealed-1"),
    )
    .unwrap();
    let path_only = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
        .open(scratch.path())
        .unwrap();
    let directory = HeldDirectory::duplicate(path_only.as_fd()).unwrap();
    let sealed = scratch.path().join(SEALED);
    for seal in [Some(b"sealed-2".as_slice()), None] {
        let error = publish(&directory, &json!({ "tick": 2 }), seal).unwrap_err();
        let text = error.to_string();
        assert!(text.starts_with(&format!("{SEALED}: ")), "{text}");
        assert!(text.contains("Bad file descriptor"), "{text}");
        assert_eq!(fs::read(&sealed).ok().as_deref(), seal);
        assert_eq!(tick_of(&scratch.path().join(JSON)), json!(1));
        let mut asked = 0;
        let mut follows = |_: &fs::File| {
            asked += 1;
            Ok(())
        };
        let error = published(&directory, &json!({ "tick": 2 }), seal, &mut follows);
        assert_eq!(error.unwrap_err().to_string(), text);
        assert_eq!(asked, 0, "nothing is asked behind a sync that failed");
    }
}

#[test]
fn a_link_at_a_staged_name_keeps_its_target_bytes() {
    let scratch = Scratch::new("publish-links");
    let directory = open(scratch.path());
    let sentinel = scratch.write("sentinel", "sentinel");
    let staged = |name: &str| scratch.path().join(format!(".{name}.staged"));
    let links: [fn(&Path, &Path) -> std::io::Result<()>; 2] = [
        |from, to| std::os::unix::fs::symlink(from, to),
        |from, to| fs::hard_link(from, to),
    ];
    for (tick, [json_link, sealed_link]) in [(1, [links[0], links[1]]), (2, [links[1], links[0]])] {
        json_link(&sentinel, &staged(JSON)).unwrap();
        sealed_link(&sentinel, &staged(SEALED)).unwrap();
        let sealed = format!("sealed-{tick}");
        publish(
            &directory,
            &json!({ "tick": tick }),
            Some(sealed.as_bytes()),
        )
        .unwrap();
        assert_eq!(fs::read(&sentinel).unwrap(), b"sentinel");
        for name in [JSON, SEALED] {
            let meta = fs::symlink_metadata(scratch.path().join(name)).unwrap();
            assert!(meta.is_file(), "{name}");
            assert_eq!(meta.permissions().mode() & 0o777, 0o600, "{name}");
        }
        assert_eq!(tick_of(&scratch.path().join(JSON)), json!(tick));
        assert_eq!(
            fs::read(scratch.path().join(SEALED)).unwrap(),
            sealed.as_bytes()
        );
    }
}

#[test]
fn a_sealed_stamp_is_read_only_from_a_private_file_that_verifies_under_the_writer_and_key() {
    const STAMP_US: u64 = 1_750_000_000_000_000;
    let scratch = Scratch::new("sealed-stamp");
    let directory = open(scratch.path());
    let (writer, key) = (Host::new(900).unwrap(), StatusKey::derive(&[0x99; 32]));
    let stamp = |writer, key| sealed_stamp(&directory, writer, key);
    assert!(matches!(stamp(writer, key), Err(Unstamped::Absent)));
    let mut sealer = StatusWriter::new(writer, key, NonZeroU64::MIN).unwrap();
    let sealed = sealer.seal(&[ZonePart::blank(Zone(1))], STAMP_US, 0);
    let sealed = sealed.unwrap();
    publish(&directory, &json!({ "tick": 5 }), Some(&sealed)).unwrap();
    assert_eq!(stamp(writer, key).unwrap(), STAMP_US);
    let refused = |read: Result<u64, Unstamped>| match read {
        Err(Unstamped::Refused(error)) => error,
        other => panic!("{other:?}"),
    };
    let other = Host::new(901).unwrap();
    assert_eq!(refused(stamp(other, key)), ReportError::Writer);
    let another = StatusKey::derive(&[0x98; 32]);
    assert_eq!(refused(stamp(writer, another)), ReportError::Tag);
    let path = scratch.path().join(SEALED);
    let mut changed = sealed.clone();
    changed[45] ^= 1;
    fs::write(&path, &changed).unwrap();
    assert_eq!(refused(stamp(writer, key)), ReportError::Tag);
    fs::write(&path, vec![0; MAX_LEN]).unwrap();
    assert_eq!(refused(stamp(writer, key)), ReportError::Magic);
    let unread = |read: Result<u64, Unstamped>| match read {
        Err(Unstamped::Unread(error)) => error.to_string(),
        other => panic!("{other:?}"),
    };
    fs::write(&path, vec![0; MAX_LEN + 1]).unwrap();
    let longer = format!("larger than {MAX_LEN} bytes");
    assert_eq!(unread(stamp(writer, key)), longer);
    fs::write(&path, &sealed).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
    let shared =
        "a key file must belong to this process's user and grant no group or other permission";
    assert_eq!(unread(stamp(writer, key)), shared);
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(unread(stamp(writer, key)), "not a regular file");
}

/// `files` panics if `directory` contains a subdirectory.
fn files(directory: &Path) -> BTreeMap<String, Vec<u8>> {
    let names = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name());
    names
        .map(|name| {
            let bytes = fs::read(directory.join(&name)).unwrap();
            (name.to_string_lossy().into_owned(), bytes)
        })
        .collect()
}

/// `RLIMIT_NOFILE` belongs to the process, so the case runs alone in a process of this test binary.
/// The case closes descriptor 0 and sets `RLIMIT_NOFILE` to the lowest free descriptor above 2. Descriptor 0 alone is
/// free then, and a duplicate takes none below 3. A tick with a seal fails for its second staged file ahead of its
/// first change, so the old seal and the old document stand. A tick with no seal takes that one descriptor for the
/// document's staged file and no other, so it succeeds.
///
/// With the limit one higher two are free, of which a duplicate takes the upper alone. A tick with a seal takes both
/// for its two staged files, and each stays open until it is asked behind its directory's sync, so a duplicate for
/// that sync fails with `EMFILE`.
#[test]
fn a_publish_syncs_the_held_directory_where_no_descriptor_is_free_for_a_duplicate() {
    const ID: &str = "status::tests::a_publish_syncs_the_held_directory_where_no_descriptor_is_free_for_a_duplicate";
    const MARK: &str = "KESTRIKE_RECONCILER_FULL_TABLE_CASE";
    if std::env::var(MARK).ok().as_deref() != Some(ID) {
        crate::fixture_tests::run_alone(
            std::process::Command::new("timeout")
                .args(["--kill-after=5s", "90s"])
                .arg(std::env::current_exe().expect("the test executable has a path"))
                .env(MARK, ID),
            ID,
        );
        return;
    }
    let scratch = Scratch::new("publish-full-table");
    let directory = open(scratch.path());
    publish(&directory, &json!({ "tick": 1 }), Some(b"sealed-1")).unwrap();
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` is writable for one `rlimit`.
    assert_eq!(
        unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) },
        0
    );
    let free = directory.as_fd().try_clone_to_owned().unwrap();
    let upper = libc::rlim_t::try_from(free.as_raw_fd()).unwrap();
    let [one, two] = [upper, upper + 1].map(|rlim_cur| libc::rlimit { rlim_cur, ..limit });
    drop(free);
    // SAFETY: The isolated case has exclusive use of descriptor 0 and releases it for the staged file.
    assert_eq!(unsafe { libc::close(0) }, 0);
    // SAFETY: `one` is one initialized `rlimit`, and the lowered limit stays inside this one-case process.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &one) }, 0);
    let [refused, unsealed] = [Some(&b"sealed-2"[..]), None].map(|sealed| {
        let answer = publish(&directory, &json!({ "tick": 2 }), sealed);
        let between = [JSON, SEALED].map(|name| fs::read(scratch.path().join(name)).ok());
        (answer.map_err(|error| error.to_string()), between)
    });
    // SAFETY: `two` is one initialized `rlimit`, and it stays inside this one-case process as well.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &two) }, 0);
    let duplicates = [(); 2].map(|()| directory.as_fd().try_clone_to_owned());
    let duplicates = duplicates.map(|made| made.map(drop).map_err(|error| error.raw_os_error()));
    let published = publish(&directory, &json!({ "tick": 2 }), Some(b"sealed-2"));
    // SAFETY: `limit` is one initialized `rlimit`.
    assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) }, 0);
    let emfile = io::Error::from_raw_os_error(libc::EMFILE);
    let [former, next] =
        [1, 2].map(|tick| Some(format!("{{\n  \"tick\": {tick}\n}}\n").into_bytes()));
    assert_eq!(
        refused,
        (
            Err(format!("{SEALED}: {emfile}")),
            [former, Some(b"sealed-1".to_vec())]
        ),
        "(a tick with a seal and one free descriptor: its answer, the document and the seal)"
    );
    assert_eq!(
        unsealed,
        (Ok(()), [next, None]),
        "the same of a tick with no seal"
    );
    assert_eq!(
        duplicates,
        [Ok(()), Err(Some(libc::EMFILE))],
        "premise: one descriptor is free for a duplicate, and a second duplicate finds none"
    );
    assert_eq!(
        (
            published.map_err(|error| error.to_string()),
            files(scratch.path())
        ),
        (
            Ok(()),
            BTreeMap::from([
                (JSON.to_owned(), b"{\n  \"tick\": 2\n}\n".to_vec()),
                (SEALED.to_owned(), b"sealed-2".to_vec())
            ])
        )
    );
}

#[test]
fn a_publish_under_a_covered_descriptor_directory_stages_and_renames_in_the_held_directory() {
    const ID: &str = "status::tests::a_publish_under_a_covered_descriptor_directory_stages_and_renames_in_the_held_directory";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Scratch::new("covered-publish");
    let [state, decoy] = ["state", "decoy"].map(|name| scratch.path().join(name));
    for path in [&state, &decoy] {
        fs::create_dir(path).unwrap();
    }
    let directory = open(&state);
    let Some(_cover) = covered(directory.as_fd(), &decoy) else {
        return;
    };
    let published = publish(&directory, &json!({ "tick": 1 }), Some(b"sealed-1"));
    let document = b"{\n  \"tick\": 1\n}\n".to_vec();
    assert_eq!(
        (
            published.map_err(|error| error.to_string()),
            files(&state),
            files(&decoy)
        ),
        (
            Ok(()),
            BTreeMap::from([
                (JSON.to_owned(), document),
                (SEALED.to_owned(), b"sealed-1".to_vec())
            ]),
            BTreeMap::new()
        ),
        "(a publish with a seal, the held directory's files, the files of the directory the descriptor's \
         path leads to)"
    );
    println!("body ran {ID}");
}

#[test]
fn a_publish_with_no_seal_under_a_covered_descriptor_directory_unlinks_in_the_held_directory() {
    const ID: &str = "status::tests::a_publish_with_no_seal_under_a_covered_descriptor_directory_unlinks_in_the_held_directory";
    if !in_a_mount_namespace(ID) {
        return;
    }
    let scratch = Scratch::new("covered-unlink");
    let [state, decoy] = ["state", "decoy"].map(|name| scratch.path().join(name));
    for path in [&state, &decoy] {
        fs::create_dir(path).unwrap();
        fs::write(path.join(".status.json.staged"), b"a stage a run left").unwrap();
        fs::write(path.join(SEALED), b"sealed-0").unwrap();
    }
    let kept = files(&decoy);
    let directory = open(&state);
    let Some(_cover) = covered(directory.as_fd(), &decoy) else {
        return;
    };
    let published = publish(&directory, &json!({ "tick": 2 }), None);
    let document = b"{\n  \"tick\": 2\n}\n".to_vec();
    assert_eq!(
        (
            published.map_err(|error| error.to_string()),
            files(&state),
            files(&decoy)
        ),
        (Ok(()), BTreeMap::from([(JSON.to_owned(), document)]), kept),
        "(a publish with no seal over a left stage and an earlier seal, the held directory's files, the \
         files of the directory the descriptor's path leads to)"
    );
    println!("body ran {ID}");
}
#[test]
fn the_gate_renders_each_reading_of_its_tick_and_null_without_one() {
    use kestrike::failover::report::ExitOperation;
    use kestrike::failover::rollout::{Abandoned, GateReading, Installed, Reason, State};
    use kestrike::failover::zone_loop::directory::Color;
    let idle = GateReading {
        state: State::Idle,
        reason: None,
        hold_alarm: false,
        unreleased: 0,
        transfers: 0,
        moves: 0,
        rebuilt: true,
        halt: None,
        abandoned: Vec::new(),
        abandoned_omitted: 0,
        abandoned_rows: 0,
        release: None,
    };
    let row = |byte: u8, exiting| Abandoned {
        id: ExitOperation::new([byte; 16]).unwrap(),
        host: Host::new(2).unwrap(),
        shard: Shard::new(7).unwrap(),
        generation: ShardGeneration::new(3).unwrap(),
        attempts: 4,
        exiting,
    };
    let held = GateReading {
        state: State::Held,
        reason: Some(Reason::Rebuilding),
        hold_alarm: true,
        unreleased: 3,
        transfers: 2,
        moves: 1,
        rebuilt: false,
        halt: Some(Reason::Takeover),
        abandoned: vec![
            row(0xAB, Some(true)),
            row(0x01, None),
            Abandoned {
                id: ExitOperation::new(core::array::from_fn(|at| at as u8 + 1)).unwrap(),
                ..row(0x7F, Some(false))
            },
        ],
        abandoned_omitted: 5,
        abandoned_rows: 8,
        release: Some(Installed {
            release: 9_007_199_254_740_993,
            target: [0x1E; 32],
            until_us: u64::MAX,
            on_target: None,
            canary_released: true,
            color: Color(u16::MAX),
            done: vec![Color(7), Color(0)],
        }),
    };
    let abandoned = |id: &str, exiting: Value| json!({ "id": id, "host": 2, "shard": 7, "generation": 3, "attempts": 4, "exiting": exiting });
    let mut status = status();
    for (gate, rendered) in [
        (None, Value::Null),
        (
            Some(idle),
            json!({
                "state": "Idle", "reason": null, "hold_alarm": false, "unreleased": 0, "transfers": 0, "moves": 0,
                "rebuilt": true, "halt": null, "abandoned": [], "abandoned_omitted": 0, "abandoned_rows": 0,
                "rows_max": 4096, "release": null,
            }),
        ),
        (
            Some(held),
            json!({
                "state": "Held", "reason": "Rebuilding", "hold_alarm": true, "unreleased": 3, "transfers": 2, "moves": 1,
                "rebuilt": false, "halt": "Takeover",
                "abandoned": [
                    abandoned("abababababababababababababababab", json!(true)),
                    abandoned("01010101010101010101010101010101", Value::Null),
                    abandoned("0102030405060708090a0b0c0d0e0f10", json!(false)),
                ],
                "abandoned_omitted": 5,
                "abandoned_rows": 8,
                "rows_max": 4096,
                "release": {
                    "id": "9007199254740993", "target": "1e".repeat(32), "until_us": 18_446_744_073_709_551_615_u64,
                    "on_target": null, "canary_released": true, "color": 65535, "done": [7, 0],
                },
            }),
        ),
    ] {
        status.gate = gate.clone();
        let document = document(&status, &part(), &context(StoreAlarm::Clear));
        assert_eq!(document["gate"], rendered, "{gate:?}");
    }
}

/// The service's sources and the `verdict` command's open no deploy phase and call no actuation step: the binary
/// surveys and reads only.
#[test]
fn the_service_opens_no_deploy_phase_and_calls_no_actuation() {
    let mut directories = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
    let mut calls = Vec::new();
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(&directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                directories.push(path);
                continue;
            }
            let name = entry.file_name().into_string().unwrap();
            if !name.ends_with(".rs") || name == "fixture.rs" || name.ends_with("_tests.rs") {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            for call in ["actuate", "open_deploy", "rebuild_deploy", "command"] {
                for form in [format!(".{call}"), format!("::{call}")] {
                    let names = text.match_indices(&form).any(|(at, found)| {
                        let rest = &text[at + found.len()..];
                        !rest.starts_with(|next: char| next.is_alphanumeric() || next == '_')
                    });
                    if names {
                        calls.push((path.clone(), form));
                    }
                }
            }
        }
    }
    calls.sort();
    assert!(
        calls.is_empty(),
        "{calls:?}: each source of the service that opens or rebuilds a deploy phase, queues a command of the \
         deploy gate or calls an actuation, with the call. A service that makes one of these calls holds three \
         parts, which the entry of docs/DECISIONS.md under \"Failover rollout\" on the first shipped service \
         that opens a deploy phase states, and which docs/agents/deploy-controller.md takes up under its \
         conditions 1 and 2. First, each admitted action stands in the store ahead of its send, where a \
         successor reads it (condition 2). Second, the store holds one record for each zone with the start \
         time of its open deploy phase, each phase reads it ahead of each send, and a phase that reads a later \
         start than its own sends nothing (condition 1). Third, the fleet harness runs two reconcilers of one \
         zone and holds two histories as cases that fail without the first two parts: two gates of one zone, \
         and a successor whose log is short of an action whose copy left."
    );
}
