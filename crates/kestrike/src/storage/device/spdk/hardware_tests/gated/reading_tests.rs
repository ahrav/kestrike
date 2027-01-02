//! The reading: the replay of a writes record, the one read function, the report and its facts, and both roads
//! behind a tenure the simulated disk's kill cut, with the planted lost write as the control.

use std::cell::{Cell, RefCell};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::cell::binding::{
    Binder, Host, Manifest, RecordStep, SCRIPT, Script, Scripted, Unbound,
};
use super::super::cell::commands::{own_euid, taken as custody_taken};
use super::super::cell::exercise::{fill, last_start, record_name, start_record, tenure_record};
use super::super::cell::inputs::Base;
use super::super::cell::measure::{Steps, Stopped, marked, tagged};
use super::super::cell::owner::Opened;
use super::super::cell::rules::{Arm, Event};
use super::super::cell::sim::{CYCLE, RUN, Sim};
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::check::{READING_TAG, Witness, check_by, filed};
use super::commands::{
    Cased, Records, Worded, admitted, counted, local_records, recorded, start_under, worded,
};
use super::commands_tests::custody::Cycle;
use super::commands_tests::{
    Lingering, Raised, SECOND_BOOT, UNBOUNDED_US, acts, awaiting, judge, killed, rebooted, served,
};
use super::hold::{
    self, Armed, Arming, Header, PIECE, Recording, TRIP, Tenure, Trip, WRITES, Writes,
};
use super::instant::Instant;
use super::instants::Given;
use super::owner::{BOUNDS, Inside, Tenured};
use super::owner_tests::{
    Doubled, Paced, PacedTicks, Run, rig, shape, shard_record, tenured_by, widened,
};
use super::reading::{
    self, Beneath, CLASSES, Driven, Failed, Found, Gate, Judged, Medium, Observed, Open, Owed,
    Prebind, READING, Report, Retained, Road, Settled, Start, UNHELD, UNREAD, UNSTORED, Under,
    Unpublished, Untaken, Wait, alike, compared, compared_with, direct, launched, node, observed,
    refusal, replay, replay_within, replayed, standing, standing_within, timed,
};
use super::sizing;
use crate::bind::DeviceKind;
use crate::bind::authority_tests::{Setup, marker_path, owner_records, owner_setup};
use crate::failover::record::LocalRecord;
use crate::failover::records::{FIRST_SLOT_UNIT, Layout, ROOT_UNITS, VolumeRecord};
use crate::failover::restart::{Local, LocalSource};
use crate::storage::device::identify_fixture;
use crate::storage::device::sim::{Fault as DeviceFault, QuiesceMode, SimControl, Unwind};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::store::Key;
use crate::storage::volume_fixture::{arena_with, attached, config_for};
use crate::storage::{
    AttachFacts, BufferArena, CommandToken, CompletionSink, DeviceRange, DeviceStatus, Disk,
    Operation, PersistenceProfile, PoolKind, QuiesceStatus, RefusalReason, SubmitRefusal,
    TransferLimits,
};

const UNIT: u64 = PIECE as u64;
const HELD: Instant = Instant::SegmentWrite;
const SERIAL: &str = "vol0123456789abcdef0";
const NODE: &str = "nvme1n1";

fn header(ordinal: u64) -> Header {
    Header {
        run: RUN.to_owned(),
        cycle: CYCLE,
        ordinal,
        started: launch(ordinal),
        instant: HELD,
    }
}

/// The facts of the cases' writing attach: the EBS volume of the cache's own Identify fixture, 512-byte
/// sectors with a unit of 32 sectors (16,384 bytes), a granularity of 8 (one piece) and no stripe. The
/// attach's line, its profile's summary and [`qualified`] all come from this one value.
fn facts() -> AttachFacts {
    identify_fixture::facts(identify_fixture::EBS)
}

/// The profile the cache derives for [`facts`].
fn profile() -> PersistenceProfile {
    PersistenceProfile::derive(&facts()).expect("the fixture's facts support a profile")
}

/// The line of the cases' writing attach as the attach numbered `number` of a record: its facts, whole, and
/// the summary of the profile the cache derives from them, as the wrapper states both.
fn attach_at(number: u64) -> Value {
    hold::attached(number, Some(&facts()))
}

/// The line of the cases' writing attach as a record's first attach.
fn attach() -> Value {
    attach_at(0)
}

/// The line of an attach whose driver stated no facts, as the attach numbered `number` of a record.
fn bare_attach(number: u64) -> Value {
    hold::attached(number, None)
}

/// The summary of the profile that [`attach`] states, as a replay and a report repeat it.
fn attached_profile() -> Value {
    hold::summary(Some(&profile()))
}

/// The facts of an attach under `kind`: the cases' volume with an atomic unit of one piece and a
/// largest command of `pieces` pieces, over a namespace that states `boundary`. The driver of the
/// kind `hdd` sends a write above its largest command as parts where the namespace states no
/// boundary, and no other kind's driver does. The profile these facts derive qualifies a write of one
/// piece and no longer one, so a write that such an attach cuts is not qualified, and a part of one
/// piece is one qualified command.
fn cutting_facts(kind: DeviceKind, pieces: u32, boundary: u32) -> AttachFacts {
    let command = pieces * PIECE as u32;
    let fields = identify_fixture::Fields {
        nawupf: 7,
        nabspf: 7,
        vendor: Some((7, 7, 7)),
        limits: TransferLimits {
            namespace_max: command,
            boundary,
            command,
        },
        ..identify_fixture::EBS
    };
    AttachFacts {
        kind,
        ..identify_fixture::facts(fields)
    }
}

/// The facts of an `hdd` attach that cuts a write above `pieces` pieces ([`cutting_facts`]).
fn cutting(pieces: u32) -> AttachFacts {
    cutting_facts(DeviceKind::Hdd, pieces, 0)
}

/// The line of the attach of `facts` as the attach numbered 1 of a record, behind the cases' own.
fn second_attach(facts: &AttachFacts) -> Value {
    hold::attached(1, Some(facts))
}

/// The line of the write numbered `number` that the attach numbered 1 passed on, with the `qualified`
/// that the profile of `facts`, that attach's facts, gives for its range.
fn write_by(facts: &AttachFacts, number: u64, start: u64, bytes: &[u8]) -> Value {
    let range = u32::try_from(bytes.len()).ok();
    let range = range.and_then(|len| DeviceRange::new(start, len).ok());
    let profile = PersistenceProfile::derive(facts).ok();
    let qualified = (range.zip(profile)).is_some_and(|(range, profile)| profile.qualifies(range));
    let mut line = write(number, start, bytes);
    (line["attach"], line["qualified"]) = (json!(1), json!(qualified));
    line
}

/// The bytes of a writes record of the start 1: its header, the line of the cases' one attach, as the
/// wrapper states it ahead of every line of its driver's, and `lines`, each whole. A case's first line is the
/// record's third.
fn record(lines: &[Value]) -> Vec<u8> {
    let mut text = header(1).line();
    text.push_str(&format!("{}\n", attach()));
    for line in lines {
        text.push_str(&format!("{line}\n"));
    }
    text.into_bytes()
}

/// The line in which a record states the regions its hold was armed by, the first byte of the delta
/// region and of the payload, under the cases' instant: the record's first line behind its header.
/// With `behind` it is the line of a point's arming, whose hold waits for a publication.
fn armed(regions: (u64, u64), behind: bool) -> Value {
    let mut armed = json!({ "instant": HELD.name(), "delta": regions.0, "payload": regions.1 });
    if behind {
        armed["behind"] = json!("publication");
    }
    json!({ "armed": armed })
}

/// [`record`] of a tenure that armed its hold by `regions`, with a point where `behind` is set: the
/// line that states them stands behind the header, ahead of the attach's line, so a case's first line
/// is the record's fourth.
fn record_armed(regions: (u64, u64), behind: bool, lines: &[Value]) -> Vec<u8> {
    let text = String::from_utf8(record(lines)).unwrap();
    let (head, rest) = text.split_once('\n').expect("the header's line");
    format!("{head}\n{}\n{rest}", armed(regions, behind)).into_bytes()
}

/// [`record_armed`] by a tenure with no point.
fn record_under(regions: (u64, u64), lines: &[Value]) -> Vec<u8> {
    record_armed(regions, false, lines)
}

/// [`record_armed`] by a tenure whose point armed its hold behind a publication.
fn record_pointed(regions: (u64, u64), lines: &[Value]) -> Vec<u8> {
    record_armed(regions, true, lines)
}

/// What the replay gives of [`record_pointed`]: whether the record reads as a point's, and the
/// publications it counts ahead of its hold.
fn pointed(regions: (u64, u64), lines: &[Value]) -> Result<(bool, Option<u64>), String> {
    let counted = replay(&record_pointed(regions, lines));
    counted.map(|replay| (replay.pointed, replay.published))
}

/// What the profile of the cases' writing attach gives for a write of `len` bytes at `start`, by the cache's
/// own rule over the profile derived from [`facts`]: it qualifies one, two or four pieces at a start that
/// is a multiple of the length, and no write of a part of a piece.
fn qualified(start: u64, len: u64) -> bool {
    let range = u32::try_from(len).ok();
    let range = range.and_then(|len| DeviceRange::new(start, len).ok());
    range.is_some_and(|range| profile().qualifies(range))
}

/// The line of the write numbered `number`, passed on by the cases' one attach, with the `qualified` that
/// attach's profile gives for its range.
fn write(number: u64, start: u64, bytes: &[u8]) -> Value {
    let digests: Vec<String> = bytes.chunks(PIECE).map(sha256_of).collect();
    let qualified = qualified(start, bytes.len() as u64);
    json!({
        "write": number, "attach": 0, "start": start, "len": bytes.len(), "sha256": digests,
        "qualified": qualified,
    })
}

fn completed(number: u64, ok: bool) -> Value {
    json!({ "completed": number, "status": { "nvme": u16::from(!ok) << 1 }, "ok": ok })
}

/// The lines of the write numbered `number`, of one piece at `unit`, and of its whole completion.
/// The piece's bytes are the write's number.
fn completed_at(number: u64, unit: u64) -> Vec<Value> {
    vec![
        write(number, unit * UNIT, &piece(number as u8)),
        completed(number, true),
    ]
}

fn refused(number: u64) -> Value {
    json!({ "refused": number, "reason": "QueueFull" })
}

fn piece(fill: u8) -> Vec<u8> {
    vec![fill; PIECE]
}

/// The first byte at which a state of a fill holds a write: the checkpoint slots begin there, behind the
/// root area and the activation record's unit. The cases' holds under such a state stand at or past it.
const FILL: u64 = FIRST_SLOT_UNIT * UNIT;

/// The regions of the cases' records that state a hold by hand: no checkpoint slot and no delta block,
/// so the delta region is empty and the payload begins at [`FILL`]. A write at or past that byte is a
/// payload write of such a tenure.
const PAYLOAD_AT_FILL: (u64, u64) = (FILL, FILL);

/// A medium's bytes: `head` from byte 0, `behind` from the byte `at` on, and bytes of another content
/// between the two.
fn medium_with(head: &[u8], at: u64, behind: &[u8]) -> Vec<u8> {
    let mut bytes = head.to_vec();
    assert!(bytes.len() <= at as usize, "the head ends ahead of {at}");
    bytes.resize(at as usize, 0xee);
    bytes.extend_from_slice(behind);
    bytes
}

/// The piece of `bytes` at `start` as the line of the write numbered `write` states it.
fn stated_as(write: u64, start: u64, bytes: &[u8]) -> Settled {
    Settled {
        write,
        start,
        len: bytes.len() as u32,
        sha256: sha256_of(bytes),
    }
}

/// An attach's line states the attach's number in the record's order, the facts the driver stated at the
/// attach, whole, and the summary of the profile the cache derives from them. The replay derives that profile
/// again from the facts, through the cache's own constructors, and takes no summary on the line's word: it
/// hands the summaries on in their order, null for an attach whose driver stated no facts and for one whose
/// facts support no profile, and a reading's report repeats them as they stand. A record settles the same
/// pieces with further attaches' lines and without. A line whose summary is not the summary of what its facts
/// derive refuses the replay, and so does a line out of the record's numbering, one whose facts lack a member,
/// hold one more, hold a structure that is not whole or state a rule of no name, and a summary beside no
/// facts. A report that states a profile of another form is no report's line.
#[test]
fn the_replay_derives_each_attach_s_profile_from_its_facts_and_takes_no_summary_on_the_line_s_word()
{
    // Facts that support no profile: the fixture's volume with a volatile write cache.
    let cached = identify_fixture::facts(identify_fixture::Fields {
        vwc: 1,
        ..identify_fixture::EBS
    });
    assert!(PersistenceProfile::derive(&cached).is_err(), "the premise");
    let attaches = [hold::attached(1, Some(&cached)), bare_attach(2)];
    assert_eq!(attaches[0]["profile"], Value::Null, "no profile to state");
    assert!(attaches[0]["facts"].is_object() && attaches[1]["facts"].is_null());
    let writes = [
        write(0, 0, &piece(7)),
        completed(0, true),
        write(1, UNIT, &piece(8)),
    ];
    let lines = [&attaches[..1], &writes[..2], &attaches[1..], &writes[2..]].concat();
    let stated = replay(&record(&lines)).unwrap();
    let fixture = attached_profile();
    assert!(fixture.is_object(), "the cases' attach has a profile");
    assert_eq!(
        attach()["profile"],
        fixture,
        "as the wrapper's line states it"
    );
    assert_eq!(stated.profiles, [fixture.clone(), Value::Null, Value::Null]);
    let plain = replay(&record(&writes)).unwrap();
    let one = std::slice::from_ref(&fixture);
    assert_eq!(plain.profiles, one, "the cases' one attach");
    assert_eq!(
        (stated.judged(), stated.unjudged),
        (plain.judged(), plain.unjudged),
        "an attach's line settles nothing"
    );
    let scratch = Scratch::new();
    tenured(scratch.path(), 1);
    started(scratch.path(), 2);
    std::fs::write(scratch.path().join(WRITES), record(&lines)).unwrap();
    let read = |judged: &[Judged]| observed(&mut Stored::of(&piece(7)), judged);
    let report = taken(scratch.path(), &start(2), Road::Kernel, read).unwrap();
    assert_eq!(report.profiles, [fixture.clone(), Value::Null, Value::Null]);
    assert_eq!(standing(scratch.path()), Ok(Some(report.clone())));
    let line: Value = serde_json::from_str(report.line().trim_end()).unwrap();
    assert_eq!(
        line["profiles"],
        json!([fixture, null, null]),
        "as they stand"
    );
    assert_eq!(report.fact(&start(2), Some((1, 1))), None);
    // The line is far inside the bound of a line of the record.
    let cost = attach().to_string().len();
    assert!((16_384..20_000).contains(&cost), "{cost} bytes");
    // Each plant is the record's second attach, so its number is 1 where the plant is not the number.
    let second = attach_at(1);
    let altered = |path: &[&str], value: Value| {
        let mut line = second.clone();
        let (last, ahead) = path.split_last().unwrap();
        let mut at = &mut line;
        for name in ahead {
            at = &mut at[*name];
        }
        at[*last] = value;
        line
    };
    let without = |path: &[&str]| {
        let mut line = second.clone();
        let (last, ahead) = path.split_last().unwrap();
        let mut at = &mut line;
        for name in ahead {
            at = &mut at[*name];
        }
        at.as_object_mut().unwrap().remove(*last);
        line
    };
    let structure = second["facts"]["namespace"].as_str().unwrap();
    // NTWPU, the vendor's unit, at the namespace structure's bytes 640 and 641: another unit than the
    // summary states.
    let mut other_unit = structure.to_owned();
    other_unit.replace_range(1280..1282, "07");
    assert_ne!(other_unit, structure, "the premise");
    let plants = [
        (
            "the number of the first attach",
            altered(&["attach"], json!(0)),
        ),
        ("a number past the next", altered(&["attach"], json!(2))),
        (
            "a summary of another unit than the facts derive",
            altered(&["profile", "unit"], json!(8)),
        ),
        (
            "a summary of null beside facts that derive a profile",
            altered(&["profile"], Value::Null),
        ),
        (
            "a summary beside no facts",
            altered(&["facts"], Value::Null),
        ),
        (
            "facts of another unit than the summary states",
            altered(&["facts", "namespace"], json!(other_unit)),
        ),
        (
            "a structure cut short",
            altered(&["facts", "controller"], json!(&structure[..8190])),
        ),
        (
            "a structure in uppercase",
            altered(&["facts", "namespace"], json!(structure.to_uppercase())),
        ),
        ("facts with no capacity", without(&["facts", "capacity"])),
        (
            "facts with a member more",
            altered(&["facts", "kept"], json!(1)),
        ),
        (
            "a rule of no name",
            altered(&["facts", "block_write"], json!("Atomic")),
        ),
        (
            "a sector size past its field",
            altered(&["facts", "sector_size"], json!(u64::MAX)),
        ),
        ("a line with a member more", altered(&["kept"], json!(1))),
        ("a line with no summary", without(&["profile"])),
    ];
    assert_eq!(
        replay(&record(std::slice::from_ref(&second))).map(|replay| replay.profiles.len()),
        Ok(2),
        "the line the plants alter replays"
    );
    for (what, line) in plants {
        let refused = replayed(&record(&[line])).unwrap_err();
        assert!(refused.contains("line 3 of"), "{what}: {refused}");
    }
    let other = Report {
        profiles: vec![json!(7)],
        ..report
    };
    assert_eq!(
        Report::parse(&other.line()),
        None,
        "a report of another form"
    );
}

/// A piece that the completed write numbered `write` settles with `bytes`, under no later write. The
/// most bytes a write names there are that write's.
fn settled_as(write: u64, start: u64, bytes: &[u8]) -> Judged {
    Judged {
        start,
        settled: Some(stated_as(write, start, bytes)),
        later: Vec::new(),
        whole: false,
        unqualified: false,
        due: None,
        named: bytes.len() as u32,
        held: None,
    }
}

/// The replay settles a piece with the digest of the last write over it whose completion states a whole
/// transfer, also over a piece an earlier write left open. A write with no recorded terminal leaves a settled
/// piece under it settled and adds its own digest to what the piece may read as, and so does a qualified
/// write whose completion's `ok` is false; over a piece no completed write stands under
/// either settles nothing, and the piece is counted as unjudged. A write the device refused changes no piece. A
/// write's last shorter piece has its own digest. A torn last line reads as absent, at every cut inside it.
#[test]
fn the_replay_settles_a_piece_by_the_last_write_that_completed_whole_over_it() {
    let tail = vec![9; PIECE + 512];
    let lines = [
        write(0, 0, &[piece(1), piece(2)].concat()),
        completed(0, true),
        json!({ "read": { "start": 0, "len": 4096 } }),
        write(1, UNIT, &piece(3)),
        completed(1, true),
        write(2, 2 * UNIT, &piece(4)),
        completed(2, true),
        write(3, 2 * UNIT, &piece(5)),
        refused(3),
        write(4, 3 * UNIT, &piece(6)),
        completed(4, true),
        write(5, 3 * UNIT, &piece(7)),
        write(6, 0, &piece(8)),
        json!({ "completed": 6, "status": { "kernel": 0 }, "ok": false }),
        write(7, 4 * UNIT, &piece(10)),
        write(8, 4 * UNIT, &piece(11)),
        completed(8, true),
        write(9, 5 * UNIT, &tail),
        completed(9, true),
    ];
    let (stated, settled, unjudged) = replayed(&record(&lines)).unwrap();
    assert_eq!((stated, unjudged), (header(1), 0));
    let under = Judged {
        later: vec![stated_as(5, 3 * UNIT, &piece(7))],
        whole: true,
        ..settled_as(4, 3 * UNIT, &piece(6))
    };
    let ended = Judged {
        later: vec![stated_as(6, 0, &piece(8))],
        whole: true,
        ..settled_as(0, 0, &piece(1))
    };
    let held = [
        ended,
        settled_as(1, UNIT, &piece(3)),
        settled_as(2, 2 * UNIT, &piece(4)),
        under,
        settled_as(8, 4 * UNIT, &piece(11)),
        settled_as(9, 5 * UNIT, &tail[..PIECE]),
        settled_as(9, 6 * UNIT, &tail[PIECE..]),
    ];
    assert_eq!(settled, held);
    let (whole, ahead) = (record(&lines), record(&lines[..lines.len() - 1]));
    for cut in ahead.len()..whole.len() {
        let (_, torn, unjudged) = replayed(&whole[..cut]).unwrap();
        assert_eq!(torn, held[..5], "a last line cut at byte {cut}");
        assert_eq!(unjudged, 2, "the pieces under the last write alone");
    }
    assert_eq!(replayed(&record(&[])), Ok((header(1), Vec::new(), 0)));
}

/// A whole line that is no line of the record's table refuses the replay, and so does a line that states a
/// write out of the tenure's numbering or a second fate of one write, and a completion whose `ok` is not what
/// its status states for its write's length. A first line that is no header does too.
#[test]
fn a_whole_line_that_is_no_line_of_the_record_refuses_the_replay() {
    let stated = write(0, 0, &piece(7));
    let altered = |member: &str, value: Value| {
        let mut line = stated.clone();
        line[member] = value;
        line
    };
    let whole = [stated.clone(), completed(0, true)];
    let plants = [
        ("an object of no line", vec![json!({ "held": 0 })]),
        ("a line that is no object", vec![json!([0])]),
        (
            "a write with a member more",
            vec![altered("kept", json!(true))],
        ),
        (
            "a write out of the numbering",
            vec![altered("write", json!(1))],
        ),
        ("a start off a piece", vec![altered("start", json!(512))]),
        ("a length of nothing", vec![altered("len", json!(0))]),
        ("a length off a sector", vec![altered("len", json!(100))]),
        ("a digest too few", vec![altered("len", json!(2 * PIECE))]),
        (
            "a digest of another form",
            vec![altered("sha256", json!(["00"]))],
        ),
        ("a completion of no write", vec![completed(0, true)]),
        (
            "a second completion",
            [&whole[..], &[completed(0, false)]].concat(),
        ),
        (
            "a status of no device",
            vec![
                stated.clone(),
                json!({ "completed": 0, "status": {}, "ok": true }),
            ],
        ),
        (
            "a whole transfer stated as failed",
            vec![
                stated.clone(),
                json!({ "completed": 0, "status": { "nvme": 0 }, "ok": false }),
            ],
        ),
        (
            "a failed transfer stated as whole",
            vec![
                stated.clone(),
                json!({ "completed": 0, "status": { "nvme": 2 }, "ok": true }),
            ],
        ),
        (
            "a kernel result of the write's length stated as failed",
            vec![
                stated.clone(),
                json!({ "completed": 0, "status": { "kernel": PIECE }, "ok": false }),
            ],
        ),
        (
            "a short kernel result stated as whole",
            vec![
                stated.clone(),
                json!({ "completed": 0, "status": { "kernel": 512 }, "ok": true }),
            ],
        ),
        (
            "a status past the device's field",
            vec![
                stated.clone(),
                json!({ "completed": 0, "status": { "nvme": 65536 }, "ok": true }),
            ],
        ),
        (
            "a status below the device's field",
            vec![
                stated.clone(),
                json!({ "completed": 0, "status": { "nvme": -1 }, "ok": false }),
            ],
        ),
        (
            "a kernel result past its field",
            vec![
                stated.clone(),
                json!({ "completed": 0, "status": { "kernel": 1_u64 << 31 }, "ok": false }),
            ],
        ),
        (
            "a kernel result below its field",
            vec![
                stated.clone(),
                json!({ "completed": 0, "status": { "kernel": -(1_i64 << 31) - 1 }, "ok": false }),
            ],
        ),
        (
            "a refusal by no name of the driver's",
            vec![stated.clone(), json!({ "refused": 0, "reason": "Full" })],
        ),
        (
            "a read off a unit",
            vec![json!({ "read": { "start": 512, "len": PIECE } })],
        ),
        (
            "a read of a length off a sector",
            vec![json!({ "read": { "start": 0, "len": 100 } })],
        ),
        (
            "a read of a length past the device's field",
            vec![json!({ "read": { "start": 0, "len": 1_u64 << 32 } })],
        ),
        (
            "a read of no range",
            vec![json!({ "read": { "start": 0 } })],
        ),
        (
            "a read of no length",
            vec![json!({ "read": { "start": 0, "len": 0 } })],
        ),
        (
            "a read that starts past the root area",
            vec![json!({ "read": { "start": ROOT_UNITS * UNIT, "len": PIECE } })],
        ),
    ];
    for (what, lines) in plants {
        let refused = replayed(&record(&lines)).unwrap_err();
        let line = lines.len() + 2;
        assert!(
            refused.contains(&format!("line {line} of {WRITES} is no line of the record")),
            "{what}: {refused}"
        );
    }
    let mut unparsed = record(&whole);
    unparsed.extend_from_slice(b"no line\n");
    assert!(replayed(&unparsed).unwrap_err().contains("line 5"));
    // A refusal behind its write's completion is refused by its place, with its own reason.
    let late = [&whole[..], &[refused(0)]].concat();
    let refused_late = replayed(&record(&late)).unwrap_err();
    let place =
        format!("line 5 of {WRITES} states the refusal of a write whose line is not the line");
    assert!(refused_late.contains(&place), "{refused_late}");
    // The reader knows each refusal of the driver by the name the wrapper states it by.
    let next = |reason| match reason {
        RefusalReason::QueueFull => RefusalReason::InvalidRange,
        RefusalReason::InvalidRange => RefusalReason::DeviceGone,
        RefusalReason::DeviceGone => RefusalReason::NotVerified,
        RefusalReason::NotVerified => RefusalReason::Unsupported,
        RefusalReason::Unsupported => RefusalReason::QueueFull,
    };
    let mut reason = RefusalReason::QueueFull;
    for _ in 0..5 {
        assert_eq!(refusal(&format!("{reason:?}")), Some(reason));
        reason = next(reason);
    }
    assert_eq!(reason, RefusalReason::QueueFull, "every refusal once");
    // A whole line that is not the one text of its value is no line of the record: a member stated twice, in
    // the line's object or in an object inside it, and a space the wrapper does not write.
    let twice = format!("{}\n", write(1, UNIT, &piece(8)));
    let twice = twice.replacen("\"start\":", "\"start\":4096,\"start\":", 1);
    assert_eq!(twice.matches("\"start\":").count(), 2, "{twice}");
    for respelled in [
        "{\"completed\":0,\"completed\":0,\"ok\":true,\"status\":{\"nvme\":0}}\n",
        "{\"completed\": 0,\"ok\":true,\"status\":{\"nvme\":0}}\n",
        "{\"completed\":0,\"ok\":true,\"ok\":true,\"status\":{\"nvme\":0}}\n",
        "{\"completed\":0,\"ok\":true,\"status\":{\"nvme\":0,\"nvme\":0}}\n",
        "{\"read\":{\"len\":4096,\"start\":0,\"start\":0}}\n",
        twice.as_str(),
    ] {
        let mut bytes = record(std::slice::from_ref(&stated));
        bytes.extend_from_slice(respelled.as_bytes());
        let refused = replayed(&bytes).unwrap_err();
        assert!(refused.contains("line 4"), "{respelled}: {refused}");
    }
    let shorter = [&whole[..], &[write(1, 0, &[1; 512]), completed(1, true)]].concat();
    let refused = replayed(&record(&shorter)).unwrap_err();
    assert!(
        refused.contains("a shorter piece over a settled one"),
        "{refused}"
    );
    let flying = [&whole[..], &[write(1, 0, &[1; 512])]].concat();
    let refused = replayed(&record(&flying)).unwrap_err();
    assert!(
        refused.contains("a shorter piece over a settled one"),
        "a shorter write the device may have taken: {refused}"
    );
    // A shorter write that failed leaves the settled write's remaining bytes under no digest as well: opened,
    // the piece would pass them unread. A write that fails over the whole piece, and that the profile does
    // not qualify, opens it.
    let failed = [&flying[..], &[completed(1, false)]].concat();
    let refused = replayed(&record(&failed)).unwrap_err();
    assert!(
        refused.contains("a shorter piece over a settled one"),
        "a shorter write that failed: {refused}"
    );
    let plain = write(2, 0, &pieces_of(9, 3));
    assert_eq!(plain["qualified"], json!(false), "no unit of the profile");
    let opened = [&failed[..], &[plain, completed(2, false)]].concat();
    let (_, open, unjudged) = replayed(&record(&opened)).unwrap();
    assert_eq!(
        (open, unjudged),
        (Vec::new(), 3),
        "a write that failed over the whole piece opens it, with its two further pieces"
    );
    // A shorter piece over a longer settled one refuses the replay only while no digest holds the piece's
    // remaining bytes. A later write that completes whole over the piece settles it again; a second shorter
    // one and a whole one with no recorded terminal do not.
    let covered = [&shorter[..], &[write(2, 0, &piece(9)), completed(2, true)]].concat();
    let (_, judged, _) = replayed(&record(&covered)).unwrap();
    assert_eq!(
        judged,
        [settled_as(2, 0, &piece(9))],
        "a whole write over it"
    );
    let again = [&shorter[..], &[write(2, 0, &[2; 512]), completed(2, true)]].concat();
    let unresolved = [&shorter[..], &[write(2, 0, &piece(9))]].concat();
    for (what, lines) in [
        ("a second shorter write", again),
        ("a whole write with no terminal", unresolved),
    ] {
        let refused = replayed(&record(&lines)).unwrap_err();
        assert!(
            refused.contains("a shorter piece over a settled one"),
            "{what}: {refused}"
        );
    }
    // A whole line past the bound of one line is refused ahead of its decode, by its length.
    let mut oversized = record(&whole);
    oversized.extend_from_slice(format!("[{}0]\n", "0,".repeat(600_000)).as_bytes());
    let refused = replayed(&oversized).unwrap_err();
    assert!(
        refused.contains(&format!("line 5 of {WRITES} passes")),
        "{refused}"
    );
    let longer = [
        write(0, 0, &[1; 512]),
        completed(0, true),
        write(1, 0, &piece(7)),
    ];
    let either = Judged {
        later: vec![stated_as(1, 0, &piece(7))],
        whole: true,
        named: PIECE as u32,
        ..settled_as(0, 0, &[1; 512])
    };
    let over = replayed(&record(&longer)).unwrap().1;
    assert_eq!(
        over,
        [either],
        "a longer write in flight over a shorter settled piece"
    );
    let line = header(1).line();
    for headless in ["", "{}\n", line.trim_end()] {
        let refused = replayed(headless.as_bytes()).unwrap_err();
        assert!(refused.contains("no header"), "{headless:?}: {refused}");
    }
}

/// The line of the completion of the write numbered `number` with the status `unsent`: the device took
/// only a prefix of the transfer's parts, which is a failed completion whatever the write's length.
fn unsent(number: u64) -> Value {
    json!({ "completed": number, "status": { "unsent": true }, "ok": false })
}

/// A completion's status has three forms, and `{"unsent": true}` is the third: the driver sent a prefix
/// of the write's parts and withheld the rest. A record with such a line among whole ones replays to its
/// end and counts the line as a failed completion. A write of three pieces that ended so over three
/// settled pieces opens the two ahead of its last, which leave the compared pieces and are counted as
/// unjudged, and leaves its last piece under the image that the completed write settled there: no part
/// of the write reached that piece. The same record with a failed `nvme` status in that place opens all
/// three. A write that completes whole behind the line settles its piece.
///
/// The status stands only for a write that went out as more than one part. The write of those rows is
/// one of an `hdd` attach whose largest command is one piece, over a namespace with no boundary: the
/// driver of that kind sends a longer write as parts. A write of one piece or less goes out as one
/// part, which the driver sends or refuses, so it has no completion of that status: a line that states
/// one, for a write of one block and for a write of one piece, refuses the replay, where the same line
/// for a write of two pieces replays.
///
/// A write that its attach's driver sends as one command has no such completion either, by the kind,
/// the largest command and the boundary that the attach's line states. The line refuses the replay
/// for a write of two pieces on the cases' `ebs` attach, whose largest command is 64 pieces; on an
/// `ebs` and on an `nvme` attach whose largest command is one piece, since neither kind's driver cuts
/// a write; on an `hdd` attach over a namespace that states a boundary; and on an `hdd` attach whose
/// largest command is two pieces, where a write of three pieces replays. On an `hdd` attach whose
/// largest command is 64 pieces the driver's own part is 65,536 bytes: the line refuses the replay for
/// a write of 16 pieces and replays for one of 17. A reader that took the line for a write that went
/// out whole would let a write that the driver cannot have cut short excuse what its range holds.
///
/// A status of `unsent` classifies as failed for every length, so the same line with `ok` true refuses
/// the replay. So does an `unsent` that is not true and a status that holds a second member. The
/// reader of a status gives the third form as [`DeviceStatus::Unsent`] itself, and no status of
/// another form for it.
///
/// A landed hold's line states the status of a whole transfer. Under `segment-landed`, a record of the
/// landed write and its hold's line replays where that status is the kernel's count of the write's
/// bytes, and the same record with the one status changed to `unsent` does not.
#[test]
fn a_completion_that_states_unsent_is_taken_in_that_one_form_and_for_a_write_that_can_be_cut() {
    let read = |status: Value| reading::status_stated(&status);
    assert_eq!(
        read(json!({ "unsent": true })),
        Some(DeviceStatus::Unsent),
        "the third form"
    );
    assert_eq!(read(json!({ "nvme": 2 })), Some(DeviceStatus::Nvme(2)));
    assert_eq!(
        read(json!({ "kernel": -1 })),
        Some(DeviceStatus::Kernel(-1))
    );
    assert_eq!(read(json!({ "unsent": false })), None);
    assert_eq!(read(json!({ "unsent": true, "kernel": -1 })), None);
    let cut = cutting(1);
    let three = write_by(&cut, 4, 4 * UNIT, &pieces_of(0x40, 3));
    let premise = qualified(UNIT, UNIT)
        && !qualified(4 * UNIT, 3 * UNIT)
        && three["qualified"] == json!(false);
    assert!(premise, "one piece is qualified, and three are not");
    let ended = |failed: &dyn Fn(u64) -> Value| {
        record(&[
            second_attach(&cut),
            write(0, 0, &piece(1)),
            completed(0, true),
            write(1, UNIT, &piece(2)),
            completed(1, true),
            write(2, UNIT, &piece(3)),
            completed(2, false),
            write(3, 4 * UNIT, &pieces_of(0x30, 3)),
            completed(3, true),
            three.clone(),
            failed(4),
            write(5, 2 * UNIT, &piece(6)),
            completed(5, true),
        ])
    };
    let either = Judged {
        later: vec![stated_as(2, UNIT, &piece(3))],
        whole: true,
        ..settled_as(1, UNIT, &piece(2))
    };
    let compared = vec![
        settled_as(0, 0, &piece(1)),
        either,
        settled_as(5, 2 * UNIT, &piece(6)),
    ];
    let failed = |number: u64| completed(number, false);
    let opened = Ok((header(1), compared.clone(), 3));
    assert_eq!(replayed(&ended(&failed)), opened, "a failed nvme status");
    // The last piece of the write that ended `unsent` stands as the completed write under it left it.
    let kept = [compared, vec![settled_as(3, 6 * UNIT, &piece(0x32))]].concat();
    let counted = Ok((header(1), kept, 2));
    assert_eq!(replayed(&ended(&unsent)), counted, "an unsent completion");
    let stated = write(0, FILL, &piece(7));
    let landed = Instant::SegmentLanded;
    let held = |status: Value| {
        let held = json!({ "held": {
            "instant": HELD.name(), "kept": false, "start": FILL, "len": PIECE, "status": status,
        } });
        let lines = [stated.clone(), held];
        let text = String::from_utf8(record_under(PAYLOAD_AT_FILL, &lines)).unwrap();
        replayed(text.replace(HELD.name(), landed.name()).as_bytes())
    };
    let whole = held(json!({ "kernel": PIECE }));
    assert_eq!(
        whole.map(|(of, ..)| of.instant),
        Ok(landed),
        "a whole transfer"
    );
    let no_line = |line: u64| format!("line {line} of {WRITES} is no line of the record");
    let withheld = held(json!({ "unsent": true })).unwrap_err();
    assert!(withheld.contains(&no_line(5)), "a landed hold: {withheld}");
    // A write of two pieces that the cutting attach passed on, and its completion: the record's lines
    // 4 to 6, behind the header, the arming's line and the cases' own attach.
    let completion = |status: Value, ok: bool| {
        let lines = [
            second_attach(&cut),
            write_by(&cut, 0, FILL, &pieces_of(7, 2)),
            json!({ "completed": 0, "status": status, "ok": ok }),
        ];
        replayed(&record_under(PAYLOAD_AT_FILL, &lines)).map(|(_, _, unjudged)| unjudged)
    };
    let taken = completion(json!({ "unsent": true }), false);
    assert_eq!(taken, Ok(2), "the third form, with `ok` false");
    let outside = [
        (
            "an unsent completion stated as whole",
            completion(json!({ "unsent": true }), true),
        ),
        (
            "an unsent that is false",
            completion(json!({ "unsent": false }), false),
        ),
        (
            "an unsent that is no boolean",
            completion(json!({ "unsent": 1 }), false),
        ),
        (
            "an unsent beside a raw status word",
            completion(json!({ "nvme": 2, "unsent": true }), false),
        ),
        (
            "an unsent beside a member of no form",
            completion(json!({ "unsent": true, "withheld": 1 }), false),
        ),
    ];
    for (what, replayed) in outside {
        let refused = replayed.unwrap_err();
        assert!(refused.contains(&no_line(6)), "{what}: {refused}");
    }
    // The line for a write of `bytes` that the attach of `facts` passed on: the pieces the replay
    // leaves unjudged, or `None` where the line refuses the replay.
    let cut_short = |facts: &AttachFacts, bytes: &[u8]| {
        let lines = [
            second_attach(facts),
            write_by(facts, 0, FILL, bytes),
            unsent(0),
        ];
        match replayed(&record_under(PAYLOAD_AT_FILL, &lines)) {
            Ok((_, _, unjudged)) => Some(unjudged),
            Err(refused) => {
                assert!(refused.contains(&no_line(6)), "{refused}");
                None
            }
        }
    };
    let (ebs, nvme, hdd) = (DeviceKind::Ebs, DeviceKind::Nvme, DeviceKind::Hdd);
    let rows = [
        ("one block", cutting(1), vec![7; 512], None),
        ("one piece", cutting(1), piece(7), None),
        ("two pieces", cutting(1), pieces_of(7, 2), Some(2)),
        (
            "two pieces on an ebs attach of that command",
            cutting_facts(ebs, 1, 0),
            pieces_of(7, 2),
            None,
        ),
        (
            "two pieces on an nvme attach of that command",
            cutting_facts(nvme, 1, 0),
            pieces_of(7, 2),
            None,
        ),
        (
            "two pieces over a namespace that states a boundary",
            cutting_facts(hdd, 1, 16),
            pieces_of(7, 2),
            None,
        ),
        (
            "two pieces, a largest command of two",
            cutting(2),
            pieces_of(7, 2),
            None,
        ),
        (
            "three pieces, a largest command of two",
            cutting(2),
            pieces_of(7, 3),
            Some(3),
        ),
        (
            "16 pieces, a largest command of 64",
            cutting(64),
            pieces_of(7, 16),
            None,
        ),
        (
            "17 pieces, a largest command of 64",
            cutting(64),
            pieces_of(7, 17),
            Some(17),
        ),
    ];
    let mut wrong = Vec::new();
    for (what, facts, bytes, unjudged) in rows {
        let replayed = cut_short(&facts, &bytes);
        if replayed != unjudged {
            wrong.push(format!("{what}: {replayed:?}, not {unjudged:?}"));
        }
    }
    // The cases' own attach, of the kind `ebs` with a largest command of 64 pieces.
    let whole = [write(0, FILL, &pieces_of(7, 2)), unsent(0)];
    if let Ok((.., unjudged)) = replayed(&record_under(PAYLOAD_AT_FILL, &whole)) {
        wrong.push(format!("two pieces on the cases' ebs attach: {unjudged}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The guide's table of the record states a completion's line in one row, and that row shows the
/// three forms of the line's status, each as the object that a line holds. The usage text names the
/// three in its one sentence on that line. Each form of the guide's row is one that the reader takes,
/// with a number in the place of `n`.
#[test]
fn the_usage_text_and_the_guide_name_the_three_forms_of_a_completion_s_status() {
    let completion = "| a write's completion handed to the cache |";
    let rows: Vec<&str> = include_str!("guide.md")
        .lines()
        .filter(|line| line.starts_with(completion))
        .collect();
    assert_eq!(rows.len(), 1, "one row states a completion's line");
    for form in ["{\"nvme\": n}", "{\"kernel\": n}", "{\"unsent\": true}"] {
        assert!(rows[0].contains(&format!("`{form}`")), "the row: {form}");
        let stated: Value = serde_json::from_str(&form.replace(": n}", ": 2}")).unwrap();
        let read = reading::status_stated(&stated);
        assert!(read.is_some(), "the reader: {form}");
    }
    let usage: Vec<&str> = super::instant::WORDS.split_whitespace().collect();
    let usage = usage.join(" ");
    let status = "A completion's line states the device's status";
    let sentences: Vec<&str> = usage
        .split(". ")
        .filter(|sentence| sentence.starts_with(status))
        .collect();
    assert_eq!(sentences.len(), 1, "one sentence on the status: {usage}");
    let words: Vec<&str> = sentences[0]
        .split(|letter: char| !letter.is_ascii_alphanumeric())
        .collect();
    for spelling in ["nvme", "kernel", "unsent"] {
        assert!(words.contains(&spelling), "the usage text: {spelling}");
    }
}

/// An `unsent` completion ahead of a hold counts as a failed `nvme` completion in its place does, by
/// each rule of the replay that counts the writes ahead of a hold: its write is one a driver took,
/// and its completion is no whole transfer. Each such row states one record twice, with the failed
/// completion in one form and in the other, and holds both to the one answer. The write is of two
/// pieces, on an `hdd` attach whose largest command is one piece, which cuts it.
///
/// The rule of the hold's first write, under regions that begin the delta region at unit 21 and the
/// payload at unit 32, for a kept segment at unit 52: a payload write at unit 36 that failed is a write a
/// driver took, so the hold of a later payload write is none and the record does not replay; a write of
/// the delta region at unit 24 that failed is none the state names, and the record replays with its
/// hold.
///
/// The writes a driver took. A payload write of two pieces at unit 40 that failed, in either form, is
/// one a driver took: a kept header at unit 36 and a kept suffix block at unit 22 each replay behind
/// it. Where the driver refused that payload write, the header and the block are writes that their
/// hold passes on, and neither record replays. A replay that took a write that ended `unsent` for one
/// that no driver took would refuse two records that it has to take.
///
/// The count of the publications ahead of a point's hold, a kept segment at unit 44: a block at unit 22
/// behind a payload write at unit 40 is a publication only where its completion states a whole
/// transfer. Where that one block failed with an `nvme` status, the hold waited for no publication and
/// the record does not replay. Where it failed and a second block, at unit 23 behind a payload write at
/// unit 41, completed whole, the record counts one publication. A block is one unit, which no driver
/// cuts, so no run leaves a block whose completion states `unsent`: that line is none of the record's,
/// and the record does not replay. The payload write that feeds a block counts from its accepted
/// submit: behind a payload write of two pieces at unit 40 that failed, in either form, a block at
/// unit 22 that completed whole is a publication, and behind one that the driver refused it is none.
///
/// The proof that a start was cut at its point's hold reads that count and the hold's line, and no
/// image of the record's pieces. Over the record of the fed publication, with the kept segment at
/// unit 44 and that hold's trip record, it gives the hold and one publication for the `unsent`
/// status as for the `nvme` one, and no proof where the payload write was refused.
///
/// What the writes ahead left under a landed hold's piece. A qualified write of the one piece that
/// failed with an `nvme` status over a settled piece and states that piece's image again leaves the
/// image, and one that states other bytes leaves no one image. The landed write there is a header's:
/// a payload write one unit above it completed just ahead of it, so it is the first payload write
/// that starts below the one before it. A write of two pieces that ended `unsent` leaves the settled
/// image under its last piece, which no part of it reached, whatever bytes it states there, and no
/// one image under its first piece, whose part the device may have failed. The landed write there is
/// a suffix block's at unit 22, behind a completed payload write. A replay that opened the last piece
/// too would hold the read at the hold to no image there.
#[test]
fn an_unsent_completion_ahead_of_a_hold_counts_as_a_failed_one_and_leaves_its_last_piece_as_it_stood()
 {
    let failed = |number: u64| completed(number, false);
    let turned_down = |number: u64| refused(number);
    let forms: [(&str, &dyn Fn(u64) -> Value); 2] = [("unsent", &unsent), ("nvme", &failed)];
    let regions = (21 * UNIT, 32 * UNIT);
    let cut = cutting(1);
    let kept = |unit: u64| {
        json!({ "held": {
            "instant": HELD.name(), "kept": true, "start": unit * UNIT, "len": PIECE,
            "status": null,
        } })
    };
    let parked = |unit: u64| reading::Parked {
        instant: HELD,
        kept: true,
        start: unit * UNIT,
        len: PIECE as u32,
    };
    // A write of two pieces at `unit` that the cutting attach passed on, with its terminal.
    let two = |unit: u64, ended: &dyn Fn(u64) -> Value| {
        vec![
            second_attach(&cut),
            write_by(&cut, 0, unit * UNIT, &pieces_of(4, 2)),
            ended(0),
        ]
    };
    for (form, ended) in forms {
        // The rule of the hold's first write.
        let ahead = |unit: u64| {
            let lines = [two(unit, ended), vec![kept(52)]].concat();
            replay(&record_under(regions, &lines)).map(|replay| replay.parked)
        };
        let refused = ahead(36).unwrap_err();
        let not_first = "is not the first its state names";
        assert!(refused.contains(not_first), "{form}: {refused}");
        assert_eq!(ahead(24), Ok(Some(parked(52))), "{form}: a delta block");
    }
    // The writes a driver took: the payload write at unit 40, ahead of a kept header and of a kept
    // suffix block.
    let turned: [(&str, &dyn Fn(u64) -> Value); 3] =
        [forms[0], forms[1], ("refused", &turned_down)];
    let passed_on = "a hold that keeps its write passes such a write on";
    for (instant, unit) in [(Instant::HeaderWrite, 36), (Instant::SuffixWrite, 22)] {
        for (form, ended) in turned {
            let lines = [two(40, ended), vec![kept(unit)]].concat();
            let text = String::from_utf8(record_under(regions, &lines)).unwrap();
            let replayed = replay(text.replace(HELD.name(), instant.name()).as_bytes());
            let held = replayed.map(|replay| replay.parked.map(|hold| hold.start));
            let what = format!("{}: {form}", instant.name());
            match form {
                "refused" => {
                    let why = held.expect_err(&what);
                    assert!(why.contains(passed_on), "{what}: {why}");
                }
                _ => assert_eq!(held, Ok(Some(unit * UNIT)), "{what}"),
            }
        }
    }
    // The count of the publications ahead of a point's hold.
    let fed = [write(0, 40 * UNIT, &piece(1)), completed(0, true)];
    let block = [write(1, 22 * UNIT, &piece(2)), failed(1)];
    let unpublished = pointed(regions, &[&fed[..], &block, &[kept(44)]].concat()).unwrap_err();
    let none = "is not the first its state names behind a publication";
    assert!(unpublished.contains(none), "{unpublished}");
    let again = [
        write(2, 41 * UNIT, &piece(3)),
        completed(2, true),
        write(3, 23 * UNIT, &piece(4)),
        completed(3, true),
    ];
    let once = pointed(regions, &[&fed[..], &block, &again, &[kept(44)]].concat());
    assert_eq!(once, Ok((true, Some(1))), "one publication");
    // The header, the arming's line, the attach's line and the fill's two lines stand ahead of the block's.
    let uncut = [write(1, 22 * UNIT, &piece(2)), unsent(1)];
    let no_line = format!("line 7 of {WRITES} is no line of the record");
    let refused = pointed(regions, &[&fed[..], &uncut, &[kept(44)]].concat()).unwrap_err();
    assert!(refused.contains(&no_line), "a block cut short: {refused}");
    // The publication that the payload write of two pieces feeds, and the proof of a start that was
    // cut at its point's hold.
    let published = [write(1, 22 * UNIT, &piece(2)), completed(1, true)];
    for (form, ended) in turned {
        let ahead = [two(40, ended), published.to_vec()].concat();
        let counted = pointed(regions, &[&ahead[..], &[kept(44)]].concat());
        let scratch = Scratch::new();
        let dir = scratch.path();
        tenured(dir, 1);
        started(dir, 2);
        let stated = record_pointed(regions, &ahead);
        held_within(dir, HELD, stated, (44 * UNIT, &piece(5), &piece(7)));
        let judged = Base {
            bytes: u64::MAX,
            ..base(dir)
        };
        let proof = super::point::met(dir, (&judged, 2), (1, HELD));
        let met = proof.map(|met| (met.kept, met.start, met.len, met.published));
        match form {
            "refused" => {
                let why = counted.expect_err("a block that no payload write fed");
                assert!(why.contains(none), "{form}: {why}");
                let why = met.expect_err("no proof of a hold behind no publication");
                assert!(why.contains(none), "{form}: {why}");
            }
            _ => {
                assert_eq!(counted, Ok((true, Some(1))), "{form}: one publication");
                let hold = (true, 44 * UNIT, PIECE as u32, 1);
                assert_eq!(met, Ok(hold), "{form}: the proof of the cut start");
            }
        }
    }
    // What the writes ahead left under a landed hold's piece: a qualified write that failed.
    let (landed, at) = (Instant::HeaderLanded, FILL);
    assert!(
        qualified(at, UNIT),
        "premise: a write of the one piece is qualified"
    );
    let stood = |over: &[u8]| {
        let held = json!({ "held": {
            "instant": landed.name(), "kept": false, "start": at, "len": PIECE,
            "status": { "kernel": PIECE },
        } });
        let lines = [
            write(0, at, &piece(5)),
            completed(0, true),
            write(1, at, over),
            failed(1),
            write(2, at + UNIT, &piece(8)),
            completed(2, true),
            write(3, at, &piece(7)),
            held,
        ];
        let text = String::from_utf8(record_under(PAYLOAD_AT_FILL, &lines)).unwrap();
        let record = text.replace(HELD.name(), landed.name());
        replay(record.as_bytes()).map(|replay| replay.stood)
    };
    let image = Beneath::Image(stated_as(0, at, &piece(5)));
    assert_eq!(stood(&piece(5)), Ok(vec![image]), "the image again");
    let other = stood(&piece(9));
    assert_eq!(other, Ok(vec![Beneath::Unstated]), "other bytes");
    // And a write that ended `unsent`, over the held piece with its last piece and with its first.
    let (landed, at) = (Instant::SuffixLanded, 22 * UNIT);
    let cut_short_at = |start: u64| {
        let held = json!({ "held": {
            "instant": landed.name(), "kept": false, "start": at, "len": PIECE,
            "status": { "kernel": PIECE },
        } });
        let lines = [
            second_attach(&cut),
            write(0, at, &piece(5)),
            completed(0, true),
            write_by(&cut, 1, start, &pieces_of(0x60, 2)),
            unsent(1),
            write(2, 40 * UNIT, &piece(8)),
            completed(2, true),
            write(3, at, &piece(7)),
            held,
        ];
        let text = String::from_utf8(record_under(regions, &lines)).unwrap();
        let record = text.replace(HELD.name(), landed.name());
        replay(record.as_bytes()).map(|replay| replay.stood)
    };
    let image = Beneath::Image(stated_as(0, at, &piece(5)));
    let last = cut_short_at(at - UNIT);
    assert_eq!(last, Ok(vec![image]), "under the last piece");
    let first = cut_short_at(at);
    assert_eq!(first, Ok(vec![Beneath::Unstated]), "under the first piece");
}

/// A last line with no line feed is an append that the tenure's end cut, and reads as absent. The wrapper
/// appends no line of more than its bound, so the longest torn line it can leave is one of the bound's bytes
/// with its line feed missing: a tail of that length reads as absent, and the record replays as its whole
/// lines state.
#[test]
fn a_torn_tail_inside_the_bound_of_a_line_reads_as_absent() {
    let whole = [write(0, 0, &piece(7)), completed(0, true)];
    let mut torn = record(&whole);
    torn.extend_from_slice(&vec![b'x'; hold::LINE_LIMIT]);
    let (stated, judged, unjudged) = replayed(&torn).unwrap();
    assert_eq!((stated, unjudged), (header(1), 0));
    assert_eq!(judged, [settled_as(0, 0, &piece(7))]);
}

/// A tail with no line feed that is longer than a line the wrapper appends is no torn line of its own: the
/// record does not replay. Taken as absent, a header and such a tail would replay to no piece, and a passing
/// result of the cell would stand with nothing read.
#[test]
fn a_tail_past_the_bound_of_a_line_with_no_line_feed_refuses_the_replay() {
    let whole = [write(0, 0, &piece(7)), completed(0, true)];
    for (lines, line) in [(&whole[..], 5), (&[][..], 3)] {
        let mut past = record(lines);
        past.extend_from_slice(&vec![b'x'; hold::LINE_LIMIT + 1]);
        let refused = replayed(&past).unwrap_err();
        let stated = format!("line {line} of {WRITES} passes");
        assert!(
            refused.contains(&stated) && refused.contains("with no line feed"),
            "{refused}"
        );
    }
}

/// The replay tests its budget ahead of what a line would add. What it retains is taken up to the budget's
/// last piece and last attach; the first line past either is refused from its parsed count of digests, or
/// from its being an attach's line, and the counts of what is retained stay as they were: no vector grew for
/// the refused line. A line that adds nothing is still taken at the full budget, and a line of no form of the
/// record inside the budget is refused as that. A write that a later line states the driver refused gives
/// its charge back: it changes no piece, and the replay keeps none of its digests.
#[test]
fn the_first_line_past_the_replay_s_budget_is_refused_with_nothing_grown() {
    let budget = (4, 2, 3);
    let inside = |first: u64| {
        [
            attach_at(first),
            write(0, 0, &pieces_of(1, 3)),
            attach_at(first + 1),
            write(1, 4 * UNIT, &piece(9)),
        ]
    };
    let mut retained = Retained::default();
    for line in &inside(0) {
        assert_eq!(retained.take(line, budget), Ok(()), "{line}");
    }
    let full = retained.counts();
    assert_eq!(full, (2, 2, 4), "two writes, two attaches, four digests");
    let rows = [
        ("a write of one piece", write(2, 8 * UNIT, &piece(7))),
        ("a write of many pieces", write(2, 0, &pieces_of(0, 64))),
        ("an attach", attach_at(2)),
    ];
    for (what, past) in rows {
        assert_eq!(retained.take(&past, budget), Err(Untaken::Over), "{what}");
        assert_eq!(retained.counts(), full, "{what}: nothing grew");
    }
    // A write the driver refused changes no piece: its line, just behind the write's, gives the budget the
    // charge of its digests back, and a write of as many pieces is taken again.
    assert_eq!(retained.take(&refused(1), budget), Ok(()));
    assert_eq!(
        retained.counts(),
        (2, 2, 3),
        "the refused write keeps no digest"
    );
    let fits = retained.take(&write(2, 8 * UNIT, &piece(7)), budget);
    let full = retained.counts();
    assert_eq!((fits, full), (Ok(()), (3, 2, 4)), "a piece again");
    // A line that adds nothing is still taken at the full budget, and one of no form is refused as that.
    assert_eq!(retained.take(&completed(0, true), budget), Ok(()));
    let formless = retained.take(&json!({ "held": 0 }), budget);
    assert_eq!(formless, Err(Untaken::Formless));
    assert_eq!(retained.counts(), full);
    // The same lines through the replay, behind the fixture record's own attach: inside the budget they
    // replay, and a line more is the refusal.
    let budget = (4, 3, 3);
    let inside = inside(1);
    let whole = replay_within(&record(&inside), budget).unwrap();
    assert_eq!(whole.profiles.len(), 3);
    let more = [&inside[..], &[write(2, 8 * UNIT, &piece(7))]].concat();
    let refused = replay_within(&record(&more), budget).err();
    let refused = refused.expect("a piece past the budget");
    assert!(refused.contains("more than 4 pieces"), "{refused}");
    // The budget counts the digests the replay retains and not the distinct pieces they lie over: two
    // outstanding writes of one piece at one place pass a budget of one piece.
    let twice = [write(0, 0, &piece(1)), write(1, 0, &piece(2))];
    let once = replay_within(&record(&twice[..1]), (1, 1, 2)).unwrap();
    assert_eq!(once.plan.len(), 1);
    let refused = replay_within(&record(&twice), (1, 1, 2)).err();
    let refused = refused.expect("two digests over one piece");
    assert!(refused.contains("more than 1 pieces"), "{refused}");
}

/// A write's `qualified` is what the profile derived from its attach's facts gives for its range, and the
/// replay takes the line's word in neither direction. The record is one attach of 512-byte sectors and a
/// unit of 32 sectors, two completed writes of one piece each, and one write of two pieces over both with no
/// terminal, which the profile qualifies. The medium holds the first piece as it stood and the second as the
/// later write's: a torn unit. With the line stating `qualified` true, as the wrapper states it, the check
/// reads `check:completed-write`. With the same line stating false, the two pieces would each pass alone, as
/// it stood or as the later write's: the record does not replay and the check reads `check:reading`. The
/// reverse is refused as well: a write of three pieces, which the profile does not qualify, stated as
/// qualified, would be compared as a unit that no profile states.
#[test]
fn a_write_s_qualified_is_what_its_attach_s_facts_derive_and_a_flag_that_differs_refuses_the_replay()
 {
    let (first, second, unit) = (piece(0x11), piece(0x12), pieces_of(0x21, 2));
    assert!(qualified(0, unit.len() as u64), "the premise");
    let lines = |flag: bool| {
        let mut over = write(2, 0, &unit);
        over["qualified"] = json!(flag);
        [
            write(0, 0, &first),
            completed(0, true),
            write(1, UNIT, &second),
            completed(1, true),
            over,
        ]
    };
    let torn = [&first[..], &unit[PIECE..]].concat();
    let laid = |lines: &[Value]| {
        let scratch = Scratch::new();
        tenured(scratch.path(), 1);
        started(scratch.path(), 2);
        std::fs::write(scratch.path().join(WRITES), record(lines)).unwrap();
        scratch
    };
    let scratch = laid(&lines(true));
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &torn), None);
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNSTORED),
        "the flag the profile gives: one unit, torn: {report:?}"
    );
    let scratch = laid(&lines(false));
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &torn), None);
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNREAD),
        "the flag against the profile: {report:?}"
    );
    assert_eq!((report.writer, report.observed.read), (None, 0));
    let why = report.observed.unread.expect("the record does not replay");
    let rule = "line 7 of cell-writes states a write as qualified, or as not, against the profile";
    assert!(why.contains(rule), "{why}");
    // The reverse: three pieces, which the profile does not qualify, stated as qualified.
    let three = pieces_of(0x31, 3);
    assert!(!qualified(0, three.len() as u64), "the premise");
    let honest = [write(0, 0, &three)];
    assert!(
        replayed(&record(&honest)).is_ok(),
        "as the wrapper states it"
    );
    let mut claimed = write(0, 0, &three);
    claimed["qualified"] = json!(true);
    let scratch = laid(std::slice::from_ref(&claimed));
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &three), None);
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNREAD),
        "a flag of true that no profile gives: {report:?}"
    );
    let why = report.observed.unread.expect("the record does not replay");
    let rule = "line 3 of cell-writes states a write as qualified, or as not, against the profile";
    assert!(why.contains(rule), "{why}");

    let budget = (8, 2, 8);
    let mut retained = Retained::default();
    assert_eq!(retained.take(&attach(), budget), Ok(()));
    assert_eq!(
        retained.take(&claimed, budget),
        Err(Untaken::Misqualified),
        "by its own name"
    );
    assert_eq!(retained.counts(), (0, 1, 0), "nothing retained of it");
}

/// A write's line is the wrapper's only where it names an attach whose line stands ahead of it and states
/// the facts of that attach: the replay derives the write's qualification from those facts and from nothing
/// else. A write that names no attach, one that names an attach past the last, one ahead of its attach's
/// line, and one whose attach's line states no facts do not replay, each with its reason, whatever
/// `qualified` the write states; an attach's line whose facts hold too little to derive a profile, a
/// structure cut short among them, is no line of the record. Facts that support no profile qualify no
/// write: a write stated as not qualified under them replays, and one stated as qualified does not. A
/// read's line is the wrapper's only behind an attach's line too. A record with a write under an attach of
/// no facts reads `check:reading`.
#[test]
fn a_write_that_names_no_attach_or_an_attach_of_too_little_to_derive_a_profile_does_not_replay() {
    let bare = |lines: &[Value]| {
        let mut text = header(1).line();
        for line in lines {
            text.push_str(&format!("{line}\n"));
        }
        text.into_bytes()
    };
    let (unit, plain) = (write(0, 0, &piece(7)), write(0, 0, &pieces_of(1, 3)));
    let stated = |line: &Value| line["qualified"].as_bool().unwrap();
    assert!(
        stated(&unit) && !stated(&plain),
        "one qualified write and one that is not"
    );
    let naming = |line: &Value, attach: Value| {
        let mut line = line.clone();
        line["attach"] = attach;
        line
    };
    let unnamed = |line: &Value| {
        let mut line = line.clone();
        line.as_object_mut().unwrap().remove("attach");
        line
    };
    let unstated = |line: &Value| {
        let mut line = line.clone();
        line["qualified"] = json!(false);
        line
    };
    let cached = identify_fixture::facts(identify_fixture::Fields {
        vwc: 1,
        ..identify_fixture::EBS
    });
    assert!(PersistenceProfile::derive(&cached).is_err(), "the premise");
    let profileless = hold::attached(0, Some(&cached));
    let mut short = attach();
    let cut = short["facts"]["namespace"].as_str().unwrap()[..4096].to_owned();
    short["facts"]["namespace"] = json!(cut);
    let read = json!({ "read": { "start": 0, "len": 4096 } });
    let unattached = "states a write that names no attach's line ahead of it";
    let unevidenced = "states a write of an attach whose line states no facts";
    let misqualified = "states a write as qualified, or as not, against the profile";
    let formless = "is no line of the record";
    let refused = [
        (
            "a write with no attach ahead of it",
            vec![plain.clone()],
            2,
            unattached,
        ),
        (
            "a qualified write with none",
            vec![unit.clone()],
            2,
            unattached,
        ),
        (
            "a write ahead of its attach's line",
            vec![unit.clone(), attach()],
            2,
            unattached,
        ),
        (
            "a write that names no attach",
            vec![attach(), unnamed(&unit)],
            3,
            unattached,
        ),
        (
            "a write that names an attach past the last",
            vec![attach(), naming(&unit, json!(1))],
            3,
            unattached,
        ),
        (
            "a write that names an attach by no number",
            vec![attach(), naming(&unit, json!("0"))],
            3,
            unattached,
        ),
        (
            "a write of an attach whose driver stated no facts",
            vec![bare_attach(0), unstated(&unit)],
            3,
            unevidenced,
        ),
        (
            "a qualified write of such an attach",
            vec![bare_attach(0), unit.clone()],
            3,
            unevidenced,
        ),
        (
            "a write that names the attach of no facts beside one of facts",
            vec![attach(), bare_attach(1), naming(&unstated(&unit), json!(1))],
            4,
            unevidenced,
        ),
        (
            "an attach whose facts hold a structure cut short",
            vec![short, unstated(&unit)],
            2,
            formless,
        ),
        (
            "a qualified write under facts that support no profile",
            vec![profileless.clone(), unit.clone()],
            3,
            misqualified,
        ),
        (
            "a read ahead of any attach",
            vec![read.clone()],
            2,
            unattached,
        ),
    ];
    for (what, lines, line, rule) in refused {
        let refused = replayed(&bare(&lines)).unwrap_err();
        let stated = format!("line {line} of cell-writes {rule}");
        assert!(refused.contains(&stated), "{what}: {refused}");
    }
    let taken = [
        (
            "a qualified write behind its attach",
            vec![attach(), unit.clone(), completed(0, true)],
            1,
        ),
        (
            "a write stated as not qualified under facts that support no profile",
            vec![profileless, unstated(&unit), completed(0, true)],
            1,
        ),
        (
            "a write that names the first of two attaches",
            vec![attach(), bare_attach(1), unit.clone(), completed(0, true)],
            1,
        ),
        (
            "a read behind an attach",
            vec![attach(), read, plain, completed(0, true)],
            3,
        ),
    ];
    for (what, lines, pieces) in taken {
        let (_, judged, _) = replayed(&bare(&lines)).unwrap_or_else(|why| panic!("{what}: {why}"));
        assert_eq!(judged.len(), pieces, "{what}");
    }
    // Through a reading and the check: a record whose write stands under an attach of no facts, read over
    // a device that holds the write's bytes.
    let scratch = Scratch::new();
    tenured(scratch.path(), 1);
    started(scratch.path(), 2);
    let unfounded = bare(&[bare_attach(0), unstated(&unit), completed(0, true)]);
    std::fs::write(scratch.path().join(WRITES), &unfounded).unwrap();
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &piece(7)), None);
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNREAD),
        "a write under an attach of no facts: {report:?}"
    );
    let why = report.observed.unread.expect("the record does not replay");
    assert!(why.contains(unevidenced), "{why}");
}

/// A hold's line and the line of an arming's end are the wrapper's only behind an attach's line, as a
/// read's line is: the wrapper states each at a command of a driver whose attach it stated first. A
/// record of a header and a kept hold's line, with no attach's line, beside the trip record of that hold
/// states a hold that no driver of the record made. The replay refuses it with the refusal it gives a
/// read with no attach's line ahead of it, and refuses an `unheld` line there the same way. The reading
/// then states no unit, over a medium that holds the unit as the trip record states it, and the check
/// reads `check:reading`. With the attach's line ahead of the hold's, the same hold replays, its unit
/// reads as it stood and the check passes.
#[test]
fn a_hold_s_line_and_an_arming_s_end_with_no_attach_s_line_ahead_refuse_the_replay_as_a_read_does()
{
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let at = (FIRST_SLOT_UNIT + 3) * UNIT;
    let medium = vec![0x5a; at as usize + PIECE];
    let bare = |line: &Value| format!("{}{line}\n", header(1).line()).into_bytes();
    let read = json!({ "read": { "start": 0, "len": 4096 } });
    let unattached = replay(&bare(&read)).err().expect("a read with no attach");
    assert!(
        unattached.contains("line 2 of cell-writes") && unattached.contains("no attach's line"),
        "{unattached}"
    );
    std::fs::write(dir.join(WRITES), header(1).line()).unwrap();
    let trip = kept_beside(dir, &medium, at);
    let stated = std::fs::read(dir.join(WRITES)).unwrap();
    let mut behind = lines_behind(dir);
    let held = behind.pop().expect("the hold's line");
    // A tenure that held states its hold's regions behind its header, which needs no attach ahead.
    assert_eq!(behind, [armed(PAYLOAD_AT_FILL, false)], "the regions' line");
    let third = unattached.replace("line 2 of", "line 3 of");
    let refused = replay(&stated).err();
    assert_eq!(refused.as_ref(), Some(&third), "a hold's line");
    let alone = replay(&bare(&held)).err();
    assert_eq!(alone.as_ref(), Some(&unattached), "with no regions' line");
    let ended = replay(&bare(&unheld_at(at))).err();
    assert_eq!(ended.as_ref(), Some(&unattached), "an arming's end");
    let budget = (usize::MAX, usize::MAX, usize::MAX);
    for line in [&read, &held, &unheld_at(at)] {
        let taken = Retained::default().take(line, budget);
        assert_eq!(taken, Err(Untaken::Unattached), "{line}");
    }
    let stored = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
    let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
    assert_eq!(report.held, None, "no unit of a hold no driver made");
    assert_eq!(report.observed.unread, Some(third));
    let cell = passing_cell();
    assert_eq!(verdict(&checked(dir, None, &cell).0), (false, UNREAD));
    // The control: the same hold behind the attach's line of the driver that made it.
    std::fs::write(dir.join(WRITES), record(&[])).unwrap();
    assert_eq!(kept_beside(dir, &medium, at), trip, "the same hold");
    let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
    let unit = report.held.expect("the held unit");
    assert_eq!((unit.whole, report.observed.unread), ("old", None));
    assert_eq!(verdict(&checked(dir, None, &cell).0), (true, "Warm"));
}

/// A refusal's line is the wrapper's only just behind the line of the write it names: the wrapper states a
/// refusal behind the driver's answer to the submit, with no line between. A refusal that names an earlier
/// write, one with no recorded terminal among them, does not replay: taken, it would take out of the plan
/// the pieces of a write the device may hold. The record is a completed write of one piece, a write over
/// it with no terminal, a further completed write elsewhere, and then a refusal of the write in flight. The
/// device holds the write in flight at the first piece, which the record admits; with the late refusal
/// taken, the reading would hold the piece to the completed write alone and read a lost write there.
#[test]
fn a_refusal_s_line_is_taken_only_just_behind_the_line_of_the_write_it_names() {
    let (stood, flying, other) = (piece(0x41), piece(0x42), piece(0x43));
    let lines = [
        write(0, 0, &stood),
        completed(0, true),
        write(1, 0, &flying),
        write(2, UNIT, &other),
        completed(2, true),
    ];
    let image = [&flying[..], &other[..]].concat();
    let laid = |lines: &[Value]| {
        let scratch = Scratch::new();
        tenured(scratch.path(), 1);
        started(scratch.path(), 2);
        std::fs::write(scratch.path().join(WRITES), record(lines)).unwrap();
        scratch
    };
    let scratch = laid(&lines);
    let (report, verdict) = read_back(scratch.path(), (0, &image), None);
    assert_eq!(
        verdict,
        (false, UNHELD.to_owned()),
        "the write in flight landed: {report:?}"
    );
    let late = [&lines[..], &[refused(1)]].concat();
    let scratch = laid(&late);
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &image), None);
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNREAD),
        "a refusal of a write stated three lines ahead: {report:?}"
    );
    let why = report.observed.unread.expect("the record does not replay");
    let rule =
        "line 8 of cell-writes states the refusal of a write whose line is not the line just";
    assert!(why.contains(rule), "{why}");
    let rows = [
        (
            "a refusal behind the completion of its write",
            vec![write(0, 0, &stood), completed(0, true), refused(0)],
        ),
        (
            "a refusal of the write ahead of the last",
            vec![write(0, 0, &stood), write(1, UNIT, &other), refused(0)],
        ),
        (
            "a second refusal of one write",
            vec![write(0, 0, &stood), refused(0), refused(0)],
        ),
        (
            "a refusal of a write not yet stated",
            vec![write(0, 0, &stood), refused(1)],
        ),
        ("a refusal with no write", vec![refused(0)]),
    ];
    for (what, lines) in rows {
        let refused = replayed(&record(&lines)).unwrap_err();
        assert!(
            refused.contains("states the refusal of a write whose line"),
            "{what}: {refused}"
        );
    }
    let prompt = [
        write(0, 0, &stood),
        refused(0),
        write(1, 0, &flying),
        completed(1, true),
    ];
    let (_, judged, _) = replayed(&record(&prompt)).unwrap();
    assert_eq!(
        judged,
        [settled_as(1, 0, &flying)],
        "a refusal just behind its write"
    );
    let mut retained = Retained::default();
    let budget = (8, 1, 8);
    for line in [attach(), write(0, 0, &stood), write(1, UNIT, &other)] {
        assert_eq!(retained.take(&line, budget), Ok(()));
    }
    assert_eq!(retained.take(&refused(0), budget), Err(Untaken::Late));
    assert_eq!(retained.counts(), (2, 1, 2), "nothing let go");
}

/// A medium of bytes for the read function. `short` cuts the read of the unit at its offset to its count, and
/// `refused` gives no read of the unit at its offset.
struct Stored {
    bytes: Vec<u8>,
    short: Option<(u64, usize)>,
    refused: Option<u64>,
}

impl Stored {
    /// A medium that holds `bytes` and, past them, bytes of another content up to a whole unit.
    fn of(bytes: &[u8]) -> Self {
        let mut bytes = bytes.to_vec();
        bytes.resize(bytes.len().next_multiple_of(PIECE), 0xee);
        Self {
            bytes,
            short: None,
            refused: None,
        }
    }
}

impl Medium for Stored {
    /// A unit past the medium's bytes reads whole, as bytes of another content.
    fn read(&mut self, start: u64, into: &mut [u8; PIECE]) -> Result<usize, String> {
        if self.refused == Some(start) {
            return Err("Other errno 52".to_owned());
        }
        let from = start as usize;
        match self.bytes.get(from..from + PIECE) {
            Some(unit) => into.copy_from_slice(unit),
            None => into.fill(0xee),
        }
        Ok(match self.short {
            Some((at, count)) if at == start => count,
            _ => PIECE,
        })
    }
}

/// ONE-READ: the read function holds each settled piece to its digest. A piece that reads whole with other
/// bytes and a piece that reads short each fail, the first of them standing; a unit the medium gives no read
/// of ends the reads, with the reason. A write's last shorter piece is judged by its own bytes.
#[test]
fn the_read_function_holds_each_settled_piece_to_its_digest_and_a_short_read_as_not_stored() {
    let bytes: Vec<u8> = (0..4 * PIECE + 512)
        .map(|at| (at / PIECE) as u8 + 1)
        .collect();
    let lines = [write(0, 0, &bytes), completed(0, true)];
    let (_, settled, _) = replayed(&record(&lines)).unwrap();
    assert_eq!(settled.len(), 5);
    let whole = Observed {
        read: 5,
        touched: 0,
        neither: 0,
        failed: None,
        unread: None,
        seen: Vec::new(),
    };
    let read = observed(&mut Stored::of(&bytes), &settled);
    assert_eq!(unseen(&read), whole);
    // Each read leaves the bytes it gave and their digest at the piece's one admitted length, and the
    // comparison of the plan with those reads is the verdict the reads gave.
    let kept: Vec<(u64, u32, usize)> = (read.seen.iter())
        .map(|seen| (seen.start, seen.given, seen.images.len()))
        .collect();
    let each = |at: u64| (at * UNIT, PIECE as u32, 1);
    assert_eq!(kept, [each(0), each(1), each(2), each(3), each(4)]);
    assert_eq!(read.seen[4].images[0].0, 512, "the shorter piece's length");
    assert_eq!(compared_with(&settled, &read.seen), whole);
    let failed = |start: u64, len: u32, given: u32| {
        let write = 0;
        Some(Failed {
            write,
            start,
            len,
            given,
        })
    };
    let (unit, third) = (PIECE as u32, 2 * UNIT);
    let mut lost = bytes.clone();
    lost[2 * PIECE] ^= 1;
    lost[4 * PIECE + 511] ^= 1;
    let other = observed(&mut Stored::of(&lost), &settled);
    assert_eq!(other.failed, failed(third, unit, unit), "the first failure");
    assert_eq!((other.read, other.unread), (5, None));
    let mut tail = bytes.clone();
    tail[4 * PIECE + 511] ^= 1;
    let other = observed(&mut Stored::of(&tail), &settled);
    assert_eq!(
        other.failed,
        failed(4 * UNIT, 512, 512),
        "the shorter piece"
    );
    let mut short = Stored::of(&bytes);
    short.short = Some((third, PIECE - 1));
    let cut = observed(&mut short, &settled);
    assert_eq!(cut.failed, failed(third, unit, unit - 1), "a short read");
    let mut refused = Stored::of(&lost);
    refused.refused = Some(3 * UNIT);
    let ended = observed(&mut refused, &settled);
    assert_eq!((ended.read, ended.failed), (3, failed(third, unit, unit)));
    let unread = ended.unread.expect("the reads ended");
    assert!(
        unread.contains("the piece at byte 12288: Other errno 52"),
        "{unread}"
    );
}

fn start(ordinal: u64) -> Start {
    Start {
        run: RUN.to_owned(),
        cycle: CYCLE,
        ordinal,
    }
}

/// The reading of the start `by` through `road` over the record of `dir`, under no cap of the exercise's
/// bytes: what the cases of the replay, of the read function and of the publish hand [`reading::taken`].
fn taken(
    dir: &Path,
    by: &Start,
    road: Road,
    read: impl FnOnce(&[Judged]) -> Observed,
) -> Result<Report, Unpublished> {
    let cap = u64::MAX;
    let under = Under {
        by,
        road,
        cap,
        stated: None,
        trip: None,
        launch: launched(dir, by.ordinal),
    };
    reading::taken(dir, &under, read)
}

/// A report of the start 2 through the kernel's node over the record of nine settled pieces: `read` of them
/// read, with the first failed piece and the reason the reads ended. It keeps the reads a road leaves of
/// the first `read` pieces over a medium that holds each write's bytes and gives, at the failed piece, the
/// bytes that piece states it was given.
fn observing(read: u64, failed: Option<Failed>, unread: Option<&str>) -> Report {
    let unread = unread.map(str::to_owned);
    let plan = replay(&nine_pieces()).unwrap().plan;
    let image: Vec<u8> = (0..9).flat_map(piece).collect();
    let mut medium = Stored::of(&image);
    medium.short = (failed.as_ref()).map(|failed| (failed.start, failed.given as usize));
    let seen = observed(&mut medium, &plan[..read as usize]).seen;
    Report {
        by: start(2),
        started: Some(launch(2)),
        road: Road::Kernel,
        writer: Some(1),
        writes: Some(sha256_of(&nine_pieces())),
        due: 9,
        settled: 9,
        unjudged: 0,
        overlapped: 0,
        whole: Vec::new(),
        by_piece: Vec::new(),
        same: Vec::new(),
        profiles: vec![attached_profile()],
        trip: reading::Lodged::Absent,
        held: None,
        observed: Observed {
            read,
            touched: 0,
            neither: 0,
            failed,
            unread,
            seen,
        },
    }
}

/// The counts and the failed piece of `observed` with the reads it keeps left out: what a case holds a
/// reading's verdict to where it writes that verdict by hand.
fn unseen(observed: &Observed) -> Observed {
    Observed {
        seen: Vec::new(),
        ..observed.clone()
    }
}

/// `report` with the reads it keeps left out: what its line alone states.
fn lined(report: &Report) -> Report {
    Report {
        observed: unseen(&report.observed),
        ..report.clone()
    }
}

fn whole_report() -> Report {
    observing(9, None, None)
}

/// What the writes record of the reports above states when a check replays it: the start 1, nine pieces.
const DECLARED: Option<(u64, u64)> = Some((1, 9));

/// The reports a reading can leave beside the whole one, each with the fact it fails for the start 2.
fn failing_reports() -> Vec<(&'static str, Report, &'static str)> {
    let whole = whole_report();
    let by = |by: Start| Report {
        by,
        ..whole.clone()
    };
    let lost = || {
        Some(Failed {
            write: 5,
            start: 5 * UNIT,
            len: PIECE as u32,
            given: 0,
        })
    };
    let refused = Some("the piece at byte 0: Other errno 52");
    let (other_cycle, other_run) = (CYCLE + 1, "another-run".to_owned());
    let unreplayed = Report {
        writer: None,
        writes: None,
        ..whole.clone()
    };
    vec![
        ("a lost piece", observing(9, lost(), None), UNSTORED),
        (
            "a lost piece, then a refused read",
            observing(6, lost(), refused),
            UNSTORED,
        ),
        ("a refused read", observing(4, None, refused), UNREAD),
        (
            "fewer pieces read than settled",
            observing(8, None, None),
            UNREAD,
        ),
        ("a record that did not replay", unreplayed, UNREAD),
        ("another start's reading", by(start(1)), UNREAD),
        (
            "another cycle's reading",
            by(Start {
                cycle: other_cycle,
                ..start(2)
            }),
            UNREAD,
        ),
        (
            "another run's reading",
            by(Start {
                run: other_run,
                ..start(2)
            }),
            UNREAD,
        ),
    ]
}

/// NEVER-UNREAD: a report passes only for its own start, of its run and cycle, with a record that replayed
/// and every settled piece read back, and only beside a writes record that states the report's start and
/// count of settled pieces. Each report is one line that reads back only as its writer wrote it.
#[test]
fn a_report_passes_only_its_own_start_with_every_settled_piece_read_back() {
    let whole = whole_report();
    assert_eq!(whole.fact(&start(2), DECLARED), None);
    for other in [None, Some((1, 8)), Some((2, 9))] {
        assert_eq!(whole.fact(&start(2), other), Some(UNREAD), "{other:?}");
        let lost = &failing_reports()[0].1;
        assert_eq!(lost.fact(&start(2), other), Some(UNREAD), "{other:?}");
    }
    let stated: Value = serde_json::from_str(whole.line().trim_end()).unwrap();
    let record = sha256_of(&nine_pieces());
    let members = json!({
        "record": "cell-reading", "form": 2, "run": RUN, "cycle": CYCLE, "ordinal": 2,
        "started": launch(2),
        "authority": "gated", "coverage": "store", "road": "kernel", "writer": 1, "writes": record,
        "due": 9, "settled": 9, "unjudged": 0, "overlapped": 0, "whole": [], "by_piece": [], "same": [],
        "profiles": [attached_profile()],
        "read": 9, "touched": 0,
        "neither": 0, "failed": null, "unread": null, "held": null, "trip": null,
    });
    assert_eq!(stated, members, "the report's members");
    let lost: Value = serde_json::from_str(failing_reports()[0].1.line().trim_end()).unwrap();
    let piece = json!({ "write": 5, "start": 5 * UNIT, "len": PIECE, "given": 0 });
    assert_eq!(lost["failed"], piece, "a failed piece's members");
    let attached = Report {
        road: Road::Attach,
        ..whole.clone()
    };
    assert_eq!(Report::parse(&attached.line()), Some(lined(&attached)));
    assert_eq!(Report::read(&attached.filed()), Some(attached));
    assert_eq!(Report::parse(&whole.line()), Some(lined(&whole)));
    assert_eq!(Report::read(&whole.filed()), Some(whole.clone()));
    // The check judges a report by the reads it keeps, over its own replay of the record: the whole report
    // passes, each failing one reads its fact, and the whole report's line with no read kept, which is
    // all a report written by hand states, passes nothing.
    let replayed = replay(&nine_pieces()).unwrap();
    assert_eq!(whole.judged(&start(2), &replayed), None);
    assert_eq!(whole.observed.seen.len(), 9, "a read kept for each piece");
    let by_hand = lined(&whole);
    assert_eq!(by_hand.fact(&start(2), DECLARED), None, "by its line alone");
    assert_eq!(by_hand.judged(&start(2), &replayed), Some(UNREAD));
    for (what, report, fact) in failing_reports() {
        assert_eq!(report.fact(&start(2), DECLARED), Some(fact), "{what}");
        assert_eq!(report.judged(&start(2), &replayed), Some(fact), "{what}");
        assert_eq!(
            Report::parse(&report.line()),
            Some(lined(&report)),
            "{what}"
        );
        assert_eq!(Report::read(&report.filed()), Some(report), "{what}");
    }
    let line = whole.line();
    let altered = [
        ("\"form\":2", "\"form\":1"),
        (READING, "cell-other"),
        ("\"kernel\"", "\"wire\""),
        ("\"settled\":9", "\"settled\":\"9\""),
        ("\"gated\"", "\"fixture\""),
        (record.as_str(), "00"),
        ("{\"authority\"", "{\"held\":null,\"authority\""),
        ("\n", ""),
    ];
    for (from, to) in altered {
        assert_eq!(line.matches(from).count(), 1, "{from}");
        assert_eq!(Report::parse(&line.replacen(from, to, 1)), None, "{to}");
    }
    // The report's file is the line and, behind it, a line that counts the kept reads and binds them to
    // the start record and the writes record the report's line states, then a line a read. Each plant is no
    // report's file.
    let filed = whole.filed();
    let kept = format!(
        "{}\n",
        json!({ "kept": 9, "started": launch(2), "writes": record })
    );
    assert_eq!(
        filed.matches(&kept).count(),
        1,
        "the line of the kept reads"
    );
    let first = whole.observed.seen[0].images[0].1.clone();
    let plants = [
        ("no line of kept reads", line.clone()),
        (
            "a count of one read more",
            filed.replacen("\"kept\":9", "\"kept\":10", 1),
        ),
        (
            "a count of one read fewer",
            filed.replacen("\"kept\":9", "\"kept\":8", 1),
        ),
        (
            "reads bound to another start record",
            filed.replacen(&kept, &kept.replacen(&launch(2), &launch(1), 1), 1),
        ),
        (
            "reads bound to another writes record",
            filed.replacen(&kept, &kept.replacen(&record, &launch(1), 1), 1),
        ),
        (
            "a read's line with a member more",
            filed.replacen(&format!("{{\"4096\":\"{first}\"}}]"), "{},0]", 1),
        ),
        ("a last line with no line feed", filed.trim_end().to_owned()),
        ("a line behind the last read", format!("{filed}{{}}\n")),
        (
            "a read's digest at a length that is no number",
            filed.replacen(
                &format!("{{\"4096\":\"{first}"),
                &format!("{{\"x\":\"{first}"),
                1,
            ),
        ),
        (
            "a read's digest of another form",
            filed.replacen(&format!("\"{first}\"}}]"), "\"00\"}]", 1),
        ),
    ];
    for (what, text) in plants {
        assert_ne!(text, filed, "{what}: the premise");
        assert_eq!(Report::read(&text), None, "{what}");
    }
}

/// A directory of the case's own under the temporary base that no user but root and the case's own can rename
/// an entry of, removed with its entries at the drop. This `Scratch` stays apart from the tools crate's checked
/// helper: that helper is test-build code of the tools crate, and this crate has no dependency edge to it.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new() -> Self {
        Self::under(&crate::bind::fixture::temp_base())
    }

    /// A scratch directory of the case's own under `base`, of mode 0700 exactly. A directory made under a
    /// set-group-ID base takes that bit whatever mode its `mkdir` names, and the cell admits a state
    /// directory of exactly 0700, so the mode is set behind the `mkdir`.
    fn under(base: &Path) -> Self {
        let dir = crate::scratch::own_dir(base, "gated-reading", 0o700);
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The cases write and read their fixtures by name under their scratch directory. Its mode keeps other users
/// out of its entries, and nothing keeps them from renaming the directory itself unless its base does: the
/// scratch stands under a base that the check of a scratch base admits for the case's user, whatever the
/// temporary directory of the environment is.
#[test]
fn the_cases_scratch_stands_under_a_base_no_other_user_can_rename_in() {
    let scratch = Scratch::new();
    let base = scratch.path().parent().expect("the scratch's base");
    let checked = crate::scratch::checked(base, own_euid());
    assert!(checked.is_ok(), "{base:?}: {checked:?}");
}

fn base(state: &Path) -> Base {
    Base {
        run: RUN.to_owned(),
        cycle: CYCLE,
        ..super::authority::based(state.to_path_buf())
    }
}

/// Publishes the record a start of `ordinal` leaves in `state` ahead of its bind.
fn started(state: &Path, ordinal: u64) {
    let record = start_record(&base(state), ordinal, SECOND_BOOT, (1, None, None), true);
    state::publish(state, &record_name("start", ordinal), record.as_bytes()).unwrap();
}

/// The digest of the start record that [`started`] publishes for the start `ordinal`, in any directory: the
/// record states the run, the cycle, the ordinal, the boot and the clock readings.
fn launch(ordinal: u64) -> String {
    let record = start_record(
        &base(Path::new("/")),
        ordinal,
        SECOND_BOOT,
        (1, None, None),
        true,
    );
    sha256_of(record.as_bytes())
}

/// Publishes the records the start `ordinal` leaves of a tenure it entered: its start record and its tenure
/// record, which a later command holds the writes record's writer to.
fn tenured(state: &Path, ordinal: u64) {
    started(state, ordinal);
    let entered = tenure_record(&base(state), ordinal);
    state::publish(state, &record_name("tenure", ordinal), entered.as_bytes()).unwrap();
}

/// The words of a gated command over `state` with the held instant, under `arm` or with no arm's word.
fn words<'s>(state: &'s Path, arm: Option<&'static str>) -> impl Fn(&str) -> Option<OsString> + 's {
    move |name| {
        let value = match name {
            "KESTRIKE_CELL_STATE" => state.to_str()?.to_owned(),
            "KESTRIKE_CELL_RUN" => RUN.to_owned(),
            "KESTRIKE_CELL_CYCLE" => CYCLE.to_string(),
            "KESTRIKE_CELL_INSTANT" => HELD.name().to_owned(),
            "KESTRIKE_CELL_ARM" => arm?.to_owned(),
            _ => return None,
        };
        Some(OsString::from(value))
    }
}

/// What the gated check prints for a passing result of the cell's over a reading that stands whole where the
/// cycle's first tenure held no unit, as the records of these cases state none: every fact of the reading
/// passes, and the held unit's fact, which stands behind them, fails. A reading that fails a fact of its own
/// reads that fact's code in this one's place.
const WHOLE: (bool, &str) = (false, UNHELD);

/// A result of the cell's check that passes, with the open record's format version as the number it holds.
fn passing_cell() -> Value {
    json!({
        "ok": true, "open": "warm", "reason_code": "Warm",
        "format_version": crate::storage::recovery::BLOCK_VERSION,
        "first_hit_ms": null, "refill_s": null,
    })
}

/// Publishes in `state` the report the cell's check leaves of the start `ordinal` of `(run, cycle)` with the
/// result `cell`.
fn check_reported_of(state: &Path, (run, cycle): (&str, u64), ordinal: u64, cell: &Value) {
    let report = json!({
        "form": 1, "run": run, "cycle": cycle, "ordinal": ordinal, "arm": "event",
        "result": cell, "missed_fills": 0,
    });
    let name = record_name("check", ordinal);
    state::publish(state, &name, format!("{report}\n").as_bytes()).unwrap();
}

/// Publishes in `state` the report the cell's check leaves of the start `ordinal` with the result `cell`.
fn check_reported(state: &Path, ordinal: u64, cell: &Value) {
    check_reported_of(state, (RUN, CYCLE), ordinal, cell);
}

/// A stand-in for the cell's check over `state` whose result is `cell`: as the cell's check does, it publishes
/// the check report of the directory's last start ahead of its two lines, and ends 0. Its invocation judges
/// `state`, and notes it so, as the seams of the cell's own check do.
fn celled<'c>(state: &'c Path, cell: &'c Value) -> impl FnOnce(&mut Vec<u8>, &Witness) -> i32 + 'c {
    move |printed, seen| {
        seen.note(state);
        check_reported(state, last_start(state).unwrap(), cell);
        tagged(printed, "RESULT", &cell.to_string()).unwrap();
        tagged(printed, "CLOCK", "{\"source\":\"none\"}").unwrap();
        0
    }
}

/// `checked` runs the gated check over [`celled`], the cell's result `cell`, under the words of `state`, and
/// returns the one `RESULT` object it printed with the tags of its lines in their order.
fn checked(state: &Path, arm: Option<&'static str>, cell: &Value) -> (Value, Vec<String>) {
    let var = words(state, arm);
    let mut out = Vec::new();
    let ended = check_by(&var, own_euid(), celled(state, cell), &mut out);
    assert_eq!(ended, 0);
    lines_of(out)
}

/// The one `RESULT` object among the lines `out` that a gated check printed, held to the cell's six members
/// with the format version as text, with the tags of the lines in their order.
fn lines_of(out: Vec<u8>) -> (Value, Vec<String>) {
    let text = String::from_utf8(out).unwrap();
    let lines: Vec<(&str, &str)> = (text.lines())
        .filter_map(|line| line.split_once(' '))
        .collect();
    let results: Vec<&str> = (lines.iter())
        .filter(|(tag, _)| *tag == "RESULT")
        .map(|(_, text)| *text)
        .collect();
    assert_eq!(results.len(), 1, "one RESULT line: {text}");
    let result: Value = serde_json::from_str(results[0]).unwrap();
    let mut members: Vec<&str> = result
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    members.sort_unstable();
    let six = [
        "first_hit_ms",
        "format_version",
        "ok",
        "open",
        "reason_code",
        "refill_s",
    ];
    assert_eq!(members, six, "the cell's six members and no other");
    let version = crate::storage::recovery::BLOCK_VERSION.to_string();
    assert_eq!(result["format_version"], json!(version), "as text");
    let tags = lines.iter().map(|(tag, _)| (*tag).to_owned()).collect();
    (result, tags)
}

fn verdict(result: &Value) -> (bool, &str) {
    let (ok, reason) = (&result["ok"], &result["reason_code"]);
    (ok.as_bool().unwrap(), reason.as_str().unwrap())
}

/// The writes record of the start 1 that the reports of [`observing`] state: nine whole writes of one piece.
fn nine_pieces() -> Vec<u8> {
    let lines: Vec<Value> = (0..9)
        .flat_map(|number| {
            [
                write(number, number * UNIT, &piece(number as u8)),
                completed(number, true),
            ]
        })
        .collect();
    record(&lines)
}

/// NEVER-UNREAD at the check: under an instant the gated check passes the cell's passing result only beside
/// the whole report of the start it judges and the writes record that report states. No report, an entry that
/// is no report, a record that states another count, a report that states of its record what the check's
/// replay of it does not give, and each failing report print the fact with `ok` false. A
/// reading over a writes record that is missing, of another cycle, does not replay, or stands behind a later
/// start's tenure leaves a report that states why and reads `check:reading`. Words that name no cycle read the
/// same. Under the control arm the check prints the cell's verdict beside any of them and no `READING` line.
#[test]
fn a_reading_that_is_missing_foreign_or_unreadable_reads_check_reading_and_never_passes() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    std::fs::write(dir.join(WRITES), nine_pieces()).unwrap();
    let cell = passing_cell();
    let reads = |what: &str, fact: &str, reported: bool| {
        let (result, tags) = checked(dir, None, &cell);
        assert_eq!(verdict(&result), (false, fact), "{what}");
        let lines: &[&str] = match reported {
            true => &["RESULT", "CLOCK", READING_TAG],
            false => &["RESULT", "CLOCK"],
        };
        assert_eq!(tags, lines, "{what}");
        let (control, tags) = checked(dir, Some("control"), &cell);
        assert_eq!(verdict(&control), (true, "Warm"), "{what}: the cell's");
        assert_eq!(tags, ["RESULT", "CLOCK"], "{what}");
    };
    reads("no report", UNREAD, false);
    for (what, report, fact) in failing_reports() {
        state::publish(dir, READING, report.filed().as_bytes()).unwrap();
        reads(what, fact, true);
    }
    let whole = whole_report().filed();
    let line = whole_report().line();
    // The report's line with no reads kept behind it is no report: the check takes no line's word.
    let doubled = format!("{whole}{whole}");
    for unparsed in [
        "",
        "{}\n",
        whole.trim_end(),
        doubled.as_str(),
        line.as_str(),
    ] {
        state::publish(dir, READING, unparsed.as_bytes()).unwrap();
        reads("an entry that is no report", UNREAD, false);
    }
    state::publish(dir, READING, whole.as_bytes()).unwrap();
    let (result, tags) = checked(dir, None, &cell);
    assert_eq!(verdict(&result), WHOLE, "the whole report");
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
    // The report states of its record what the check's own replay of that record gives. The record of nine
    // completed writes has no piece under a later write, no piece left unjudged and no attach's line, so a
    // report that reads every piece and states one of them is no report of its reading: `check:reading`.
    let stated = whole_report();
    let neither = Observed {
        neither: 1,
        ..stated.observed.clone()
    };
    let contradicting = [
        (
            "a piece read as neither image where no write lies over one",
            Report {
                unjudged: 1,
                observed: neither,
                ..stated.clone()
            },
        ),
        (
            "a piece left unjudged",
            Report {
                unjudged: 1,
                ..stated.clone()
            },
        ),
        (
            "a piece under two unresolved writes",
            Report {
                overlapped: 1,
                ..stated.clone()
            },
        ),
        (
            "a write compared whole",
            Report {
                whole: vec![8],
                ..stated.clone()
            },
        ),
        (
            "a write compared by piece",
            Report {
                by_piece: vec![8],
                ..stated.clone()
            },
        ),
        (
            "a write compared over one image",
            Report {
                same: vec![8],
                ..stated.clone()
            },
        ),
        (
            "an attach's profile",
            Report {
                profiles: vec![Value::Null],
                ..stated.clone()
            },
        ),
    ];
    for (what, report) in contradicting {
        assert_eq!(report.fact(&start(2), DECLARED), None, "{what}: by itself");
        state::publish(dir, READING, report.filed().as_bytes()).unwrap();
        reads(what, UNREAD, true);
    }
    state::publish(dir, READING, whole.as_bytes()).unwrap();
    // A report is one start's own: beside a start record of the same ordinal that another start left, the
    // whole report reads `check:reading`.
    let another = start_record(&base(dir), 2, SECOND_BOOT, (2, None, None), true);
    state::publish(dir, &record_name("start", 2), another.as_bytes()).unwrap();
    reads(
        "a report of another start of the same ordinal",
        UNREAD,
        true,
    );
    started(dir, 2);
    // The check admits the record as a start does: of a writer that left its start record and its tenure
    // record, of the run and the cycle. Without either, without both, and beside a tenure record of another
    // cycle at the writer's name, the whole report reads `check:reading`.
    std::fs::remove_file(dir.join(record_name("tenure", 1))).unwrap();
    reads("a record whose writer left no tenure record", UNREAD, true);
    std::fs::remove_file(dir.join(record_name("start", 1))).unwrap();
    reads("a record whose writer left neither record", UNREAD, true);
    tenured(dir, 1);
    std::fs::remove_file(dir.join(record_name("start", 1))).unwrap();
    reads("a record whose writer left no start record", UNREAD, true);
    let elsewhere = Base {
        cycle: CYCLE + 1,
        ..base(dir)
    };
    started(dir, 1);
    let entered = tenure_record(&elsewhere, 1);
    state::publish(dir, &record_name("tenure", 1), entered.as_bytes()).unwrap();
    reads(
        "a record whose writer's tenure record is another cycle's",
        UNREAD,
        true,
    );
    tenured(dir, 1);
    let (result, _) = checked(dir, None, &cell);
    assert_eq!(verdict(&result), WHOLE, "the whole report again");
    let cycleless = |name: &str| match name {
        "KESTRIKE_CELL_CYCLE" => None,
        name => words(dir, None)(name),
    };
    let mut out = Vec::new();
    let ended = check_by(&cycleless, own_euid(), celled(dir, &cell), &mut out);
    assert_eq!(ended, 0);
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("\"reason_code\":\"check:reading\""), "{text}");
    assert!(
        !text.contains(READING_TAG),
        "no cycle names no report: {text}"
    );
    // The check's words name the instant it judges: beside a record of another instant, which a start under
    // those words refuses, the whole report reads `check:reading`.
    let other = Instant::HeaderWrite;
    let reworded = |name: &str| match name {
        "KESTRIKE_CELL_INSTANT" => Some(OsString::from(other.name())),
        name => words(dir, None)(name),
    };
    let mut out = Vec::new();
    let ended = check_by(&reworded, own_euid(), celled(dir, &cell), &mut out);
    assert_eq!(ended, 0);
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains("\"reason_code\":\"check:reading\"") && text.contains(READING_TAG),
        "a record of another instant than the check's word: {text}"
    );
    let unread =
        |_: &[Judged]| -> Observed { panic!("a record that does not replay has no piece") };
    let foreign = Header {
        cycle: CYCLE + 1,
        ..header(1)
    };
    let mut unreplayed = record(&[]);
    unreplayed.extend_from_slice(b"{\"held\":0}\n");
    let own = header(2).line().into_bytes();
    let eight = nine_pieces();
    let eight = eight[..eight.len() - completed(8, true).to_string().len() - 1].to_vec();
    std::fs::write(dir.join(WRITES), &eight).unwrap();
    reads("a record that states another count", UNREAD, true);
    let other: Vec<Value> = (0..9)
        .flat_map(|number| {
            let fill = number as u8 + u8::from(number == 8);
            [
                write(number, number * UNIT, &piece(fill)),
                completed(number, true),
            ]
        })
        .collect();
    std::fs::write(dir.join(WRITES), record(&other)).unwrap();
    reads(
        "a record of the same start and count that states other bytes",
        UNREAD,
        true,
    );
    let moved: Vec<Value> = (0..9)
        .flat_map(|number| {
            let at = number + u64::from(number == 8);
            [
                write(number, at * UNIT, &piece(number as u8)),
                completed(number, true),
            ]
        })
        .collect();
    std::fs::write(dir.join(WRITES), record(&moved)).unwrap();
    reads(
        "a record of the same start and count that states one write at another place",
        UNREAD,
        true,
    );
    std::fs::remove_file(dir.join(WRITES)).unwrap();
    let records = [
        ("no record", None, "no cell-writes stands"),
        (
            "another cycle's record",
            Some(foreign.line().into_bytes()),
            "is of run",
        ),
        (
            "a record that does not replay",
            Some(unreplayed),
            "is no line of the record",
        ),
        (
            "a record of the reading's own start",
            Some(own),
            "does not follow closely",
        ),
        (
            "a record in which a failed write's shorter piece lies over a settled one",
            Some(record(&[
                write(0, 0, &piece(7)),
                completed(0, true),
                write(1, 0, &[1; 512]),
                completed(1, false),
            ])),
            "a shorter piece over a settled one",
        ),
    ];
    for (what, planted, why) in records {
        match planted {
            Some(bytes) => std::fs::write(dir.join(WRITES), bytes).unwrap(),
            None => assert!(!dir.join(WRITES).exists()),
        }
        let report = taken(dir, &start(2), Road::Kernel, unread).unwrap();
        assert_eq!((report.writer, report.settled), (None, 0), "{what}");
        let stated = report.observed.unread.expect("the reason");
        assert!(stated.contains(why), "{what}: {stated}");
        reads(what, UNREAD, true);
    }
    std::fs::write(dir.join(WRITES), nine_pieces()).unwrap();
    started(dir, 3);
    let stored: Vec<u8> = (0..9).flat_map(piece).collect();
    let reread = |settled: &[Judged]| observed(&mut Stored::of(&stored), settled);
    let retried = taken(dir, &start(3), Road::Kernel, reread).unwrap();
    assert_eq!((retried.writer, retried.observed.read), (Some(1), 9));
    let (result, _) = checked(dir, None, &cell);
    assert_eq!(verdict(&result), WHOLE, "behind a start with no tenure");
    let entered = tenure_record(&base(dir), 2);
    state::publish(dir, &record_name("tenure", 2), entered.as_bytes()).unwrap();
    let late = taken(dir, &start(3), Road::Kernel, unread).unwrap();
    let stated = late.observed.unread.expect("the reason");
    assert!(
        stated.contains("the start 2 entered a tenure behind the record"),
        "{stated}"
    );
    reads("a reading behind a later start's tenure", UNREAD, true);
    let failed = json!({
        "ok": false, "open": "warm", "reason_code": "check:3", "format_version": 7,
        "first_hit_ms": null, "refill_s": null,
    });
    let (var, mut out) = (words(dir, None), Vec::new());
    let ended = check_by(&var, own_euid(), celled(dir, &failed), &mut out);
    assert_eq!(ended, 0);
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains("\"reason_code\":\"check:3\"") && text.contains("\"format_version\":\"7\""),
        "the cell's own failure stands ahead of the reading's: {text}"
    );
}

/// Two things over one directory behind a writes record that opens with no header. First a refusal: the
/// cycle's second start refuses the record as its input, its kind's refusal ends the start with 2 ahead of
/// its launch, and the start draws no ordinal and leaves no report. Then the check's printing under a result
/// the case supplies: where the cell's check prints a passing result over that directory, the gated check
/// prints it with `ok` false and `check:reading`, and no `READING` line, so a start that refused its record
/// never reads as a pass. The case supplies the cell's result and its check report by hand. It claims no
/// sequence that a killed cycle reaches by itself: behind the refusal no owner serves, and the cell's own
/// check over such a directory is the cell's to judge. The start's own command runs where the case stands in
/// the host's PID namespace; elsewhere
/// the cell's start ends ahead of its kind, and the case holds the kind's refusal, which that command turns
/// into its exit.
#[test]
fn a_start_that_an_unreadable_header_refuses_leaves_no_report_and_the_check_reads_check_reading() {
    let mut cycle = Cycle::new();
    cycle.manifested();
    cycle.started(1);
    let base = cycle.base();
    let entered = tenure_record(&base, 1);
    state::publish(&cycle.state, &record_name("tenure", 1), entered.as_bytes()).unwrap();
    (cycle.vars).insert("KESTRIKE_CELL_INSTANT".to_owned(), HELD.name().to_owned());
    let host = Host::system();
    let cell = passing_cell();
    let whole = header(1).line();
    for planted in ["", "{}\n", "no header\n", whole.trim_end()] {
        std::fs::write(cycle.state.join(WRITES), planted).unwrap();
        if host.in_initial_pid_namespace().ok() == Some(true) {
            let launched = Cell::new(0);
            let exit = start_under(
                &cycle.var(),
                (own_euid(), (0, &host)),
                |_| Lingering {
                    ran: Vec::new(),
                    stopped: Vec::new(),
                    unit: String::new(),
                },
                |_, _, _, _, _, _| {
                    launched.set(launched.get() + 1);
                    7
                },
            );
            assert_eq!((exit, launched.get()), (2, 0), "{planted:?}: the start");
        } else {
            eprintln!("outside the host's PID namespace: the refusal comes from the start's kind");
        }
        let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
        let refused = worded(&cycle.var(), Cased(binder, Given::default())).err();
        let refused = refused.expect("the start's kind refuses the record");
        let why = format!("{WRITES} opens with no header of the record");
        assert!(
            refused.contains(&why) && refused.ends_with(super::instant::WORDS),
            "{planted:?}: {refused}"
        );
        assert_eq!(
            last_start(&cycle.state).unwrap(),
            1,
            "{planted:?}: no ordinal"
        );
        assert_eq!(standing(&cycle.state), Ok(None), "{planted:?}: no report");
        let stand_in = |printed: &mut Vec<u8>, seen: &Witness| {
            seen.note(&cycle.state);
            check_reported_of(&cycle.state, (&base.run, base.cycle), 1, &cell);
            tagged(printed, "RESULT", &cell.to_string()).unwrap();
            tagged(printed, "CLOCK", "{\"source\":\"none\"}").unwrap();
            0
        };
        let mut out = Vec::new();
        let ended = check_by(&cycle.var(), own_euid(), stand_in, &mut out);
        assert_eq!(ended, 0, "{planted:?}");
        let (result, tags) = lines_of(out);
        assert_eq!(
            verdict(&result),
            (false, UNREAD),
            "{planted:?}: never a pass"
        );
        assert_eq!(tags, ["RESULT", "CLOCK"], "{planted:?}");
    }
    // The control of the check's half: with the record away, the same check under the control arm prints the
    // cell's verdict, so the code above is the reading's.
    let control = |name: &str| match name {
        "KESTRIKE_CELL_ARM" => Some(OsString::from("control")),
        name => cycle.var()(name),
    };
    let stand_in = |printed: &mut Vec<u8>, _: &Witness| {
        tagged(printed, "RESULT", &cell.to_string()).unwrap();
        tagged(printed, "CLOCK", "{}").unwrap();
        0
    };
    let mut out = Vec::new();
    assert_eq!(check_by(&control, own_euid(), stand_in, &mut out), 0);
    assert_eq!(verdict(&lines_of(out).0), (true, "Warm"));
}

/// Makes at `path` a state directory as the cell's commands admit one: of mode 0700.
fn state_dir(path: &Path) {
    std::fs::create_dir(path).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
}

/// Lays at `path` a state directory of mode 0700 with what a cycle's second start leaves ahead of a check: the
/// records of the start 1 and its tenure, the record of the start 2, the writes record of nine pieces and,
/// where one is given, the reading's report.
fn evidenced(path: &Path, report: Option<&Report>) {
    state_dir(path);
    tenured(path, 1);
    started(path, 2);
    std::fs::write(path.join(WRITES), nine_pieces()).unwrap();
    if let Some(report) = report {
        state::publish(path, READING, report.filed().as_bytes()).unwrap();
    }
}

/// ONE-DIRECTORY: the check under an instant judges the reading of the directory it held ahead of the cell's
/// check, for the start that stood last there, and only beside the report the cell's check left of that start
/// in that directory with the result it printed. A path that names another directory behind the cell's check
/// credits nothing of that directory: the held one's missing report reads `check:reading` and its failing one
/// its own fact, beside a replacement that passes by itself. A cell's check that judged another directory than
/// the held one, a start that stands behind the held one, another start's record at the held start's ordinal,
/// a check report that an earlier check left, and one
/// of another result, start or run each read `check:reading` beside a whole report. So does a directory the
/// cell's rule does not admit: of another mode, or named through a link. The cell's own text is held to what
/// the tie reads of it: the report's members and its publish ahead of the `RESULT` line.
#[test]
fn the_check_judges_the_directory_and_the_start_it_held_ahead_of_the_cell_s_check() {
    let (cell, whole) = (passing_cell(), whole_report());
    let (unread, passed) = ((false, UNREAD), WHOLE);
    let reported = ["RESULT", "CLOCK", READING_TAG];
    let ran = |path: &Path, stand_in: &dyn Fn(&mut Vec<u8>, &Witness) -> i32| {
        let (var, mut out) = (words(path, None), Vec::new());
        assert_eq!(check_by(&var, own_euid(), stand_in, &mut out), 0);
        let text = String::from_utf8(out.clone()).unwrap();
        let (result, tags) = lines_of(out);
        (
            verdict(&result).0,
            result["reason_code"].clone(),
            tags,
            text,
        )
    };
    let read =
        |ran: &(bool, Value, Vec<String>, String)| (ran.0, ran.1.as_str().unwrap().to_owned());
    let lost = failing_reports()
        .into_iter()
        .find(|(_, _, fact)| *fact == UNSTORED)
        .map(|(_, report, _)| report)
        .expect("a report of a lost piece");
    for original in [None, Some(&lost)] {
        let root = Scratch::new();
        let (path, other) = (root.path().join("state"), root.path().join("other"));
        evidenced(&path, original);
        evidenced(&other, Some(&whole));
        let behind = |printed: &mut Vec<u8>, seen: &Witness| {
            let ended = celled(&path, &cell)(printed, seen);
            std::fs::rename(&path, root.path().join("aside")).unwrap();
            std::fs::rename(&other, &path).unwrap();
            ended
        };
        let swapped = ran(&path, &behind);
        let (fact, tags): (_, &[&str]) = match original {
            None => (UNREAD, &reported[..2]),
            Some(_) => (UNSTORED, &reported),
        };
        assert_eq!(read(&swapped), (false, fact.to_owned()), "{}", swapped.3);
        assert_eq!(swapped.2, tags, "the held directory's own lines");
        if let Some(lost) = original {
            let line = format!("{READING_TAG} {}", lost.line().trim_end());
            assert!(swapped.3.contains(&line), "the held report: {}", swapped.3);
        }
        let (alone, tags) = checked(&path, None, &cell);
        assert_eq!(
            verdict(&alone),
            passed,
            "the replacement, checked by itself"
        );
        assert_eq!(tags, reported);
    }

    let root = Scratch::new();
    let (path, other) = (root.path().join("state"), root.path().join("other"));
    evidenced(&path, Some(&whole));
    evidenced(&other, Some(&whole));
    let (first, tags) = checked(&path, None, &cell);
    assert_eq!(verdict(&first), passed);
    assert_eq!(tags, reported);
    let (again, _) = checked(&path, None, &cell);
    assert_eq!(
        verdict(&again),
        passed,
        "each check leaves a report of its own"
    );
    let ahead = |printed: &mut Vec<u8>, seen: &Witness| {
        std::fs::rename(&path, root.path().join("aside")).unwrap();
        std::fs::rename(&other, &path).unwrap();
        celled(&path, &cell)(printed, seen)
    };
    let elsewhere = ran(&path, &ahead);
    assert_eq!(
        read(&elsewhere),
        (false, UNREAD.to_owned()),
        "{}",
        elsewhere.3
    );
    assert_eq!(
        elsewhere.2,
        reported[..2],
        "the cell judged another directory"
    );

    let root = Scratch::new();
    let path = root.path().join("state");
    evidenced(&path, Some(&whole));
    // Each of these stand-ins judges the held directory, as its note states, so that what fails the tie is
    // the check report it leaves there, or the one it does not.
    let printing = |printed: &mut Vec<u8>, seen: &Witness| {
        seen.note(&path);
        tagged(printed, "RESULT", &cell.to_string()).unwrap();
        tagged(printed, "CLOCK", "{}").unwrap();
        0
    };
    let failed = json!({
        "ok": false, "open": "warm", "reason_code": "check:3",
        "format_version": crate::storage::recovery::BLOCK_VERSION,
        "first_hit_ms": null, "refill_s": null,
    });
    // A report written at the judged start's name since the hold, with the printed result, that states
    // another run, cycle or start than the held ones: each of the tie's comparisons has a row of its own.
    let misstated = |run: &'static str, cycle: u64, ordinal: u64| {
        let (path, cell) = (path.clone(), cell.clone());
        move |printed: &mut Vec<u8>, seen: &Witness| {
            seen.note(&path);
            let report = json!({
                "form": 1, "run": run, "cycle": cycle, "ordinal": ordinal, "arm": "event",
                "result": cell, "missed_fills": 0,
            });
            let line = format!("{report}\n");
            state::publish(&path, &record_name("check", 2), line.as_bytes()).unwrap();
            tagged(printed, "RESULT", &cell.to_string()).unwrap();
            tagged(printed, "CLOCK", "{}").unwrap();
            0
        }
    };
    let (another_run, another_cycle, another_start) = (
        misstated("another", CYCLE, 2),
        misstated(RUN, CYCLE + 1, 2),
        misstated(RUN, CYCLE, 1),
    );
    type StandIn<'s> = &'s dyn Fn(&mut Vec<u8>, &Witness) -> i32;
    let later = |printed: &mut Vec<u8>, seen: &Witness| {
        let ended = celled(&path, &cell)(printed, seen);
        started(&path, 3);
        ended
    };
    let untied: [(&str, bool, StandIn<'_>); 8] = [
        ("no check report", false, &printing),
        (
            "a check report of another result",
            false,
            &|printed, seen| {
                check_reported(&path, 2, &failed);
                printing(printed, seen)
            },
        ),
        (
            "a check report at another start's name",
            false,
            &|printed, seen| {
                check_reported(&path, 1, &cell);
                printing(printed, seen)
            },
        ),
        (
            "a check report that states another run",
            false,
            &another_run,
        ),
        (
            "a check report that states another cycle",
            false,
            &another_cycle,
        ),
        (
            "a check report that states another start",
            false,
            &another_start,
        ),
        ("the report an earlier check left", true, &printing),
        ("a start behind the judged one", false, &later),
    ];
    for (what, checked_first, stand_in) in untied {
        if checked_first {
            assert_eq!(verdict(&checked(&path, None, &cell).0), passed, "{what}");
        }
        let untied = ran(&path, stand_in);
        assert_eq!(
            read(&untied),
            (false, UNREAD.to_owned()),
            "{what}: {}",
            untied.3
        );
        assert_eq!(untied.2, reported[..2], "{what}: no report is credited");
    }
    let (later, tags) = checked(&path, None, &cell);
    assert_eq!(verdict(&later), unread, "the start 3 made no reading");
    assert_eq!(tags, reported, "the tie stands for the start 3");
    std::fs::remove_file(path.join(record_name("start", 3))).unwrap();
    assert_eq!(verdict(&checked(&path, None, &cell).0), passed);

    // The tie holds the start by its record's digest. Behind the cell's check of the held start, another
    // start's record stands at the same ordinal beside a whole report that states that record's digest: the
    // directory then passes a check by itself, and the check that held the first start credits nothing of it.
    let another = start_record(&base(&path), 2, SECOND_BOOT, (2, None, None), true);
    let its_report = Report {
        started: Some(sha256_of(another.as_bytes())),
        ..whole.clone()
    };
    let replaced = |printed: &mut Vec<u8>, seen: &Witness| {
        let ended = celled(&path, &cell)(printed, seen);
        state::publish(&path, &record_name("start", 2), another.as_bytes()).unwrap();
        state::publish(&path, READING, its_report.filed().as_bytes()).unwrap();
        ended
    };
    let other_start = ran(&path, &replaced);
    assert_eq!(
        read(&other_start),
        (false, UNREAD.to_owned()),
        "another start at the held ordinal: {}",
        other_start.3
    );
    assert_eq!(other_start.2, reported[..2], "no report is credited");
    assert_eq!(
        verdict(&checked(&path, None, &cell).0),
        passed,
        "the other start, checked by itself"
    );
    started(&path, 2);
    state::publish(&path, READING, whole.filed().as_bytes()).unwrap();
    assert_eq!(verdict(&checked(&path, None, &cell).0), passed);
    // A lookup of the check report's name that fails states nothing of the name: only an entry that does not
    // stand is an absent report, so a hold whose lookup failed ties nothing.
    let absent = filed(&path, 9);
    assert!(matches!(absent, Ok(None)), "no entry: {absent:?}");
    let stands = filed(&path, 2);
    assert!(matches!(stands, Ok(Some(_))), "a report: {stands:?}");
    let under_a_file = filed(&path.join(record_name("check", 2)), 2);
    assert!(
        under_a_file.is_err(),
        "a lookup that fails: {under_a_file:?}"
    );

    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let open = ran(&path, &|printed, seen| celled(&path, &cell)(printed, seen));
    assert_eq!(
        read(&open),
        (false, UNREAD.to_owned()),
        "a directory of another mode"
    );
    assert_eq!(open.2, reported[..2]);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    let link = root.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let linked = ran(&link, &|printed, seen| celled(&path, &cell)(printed, seen));
    assert_eq!(
        read(&linked),
        (false, UNREAD.to_owned()),
        "a link to the directory"
    );
    assert_eq!(linked.2, reported[..2]);
    assert_eq!(verdict(&checked(&path, None, &cell).0), passed);

    let source = include_str!("../cell/commands.rs");
    let body = |open: &str| {
        let from = &source[source.find(open).unwrap_or_else(|| panic!("{open}"))..];
        &from[..from.find("\n}\n").unwrap()]
    };
    let report = body("\npub(crate) fn check_report(");
    let members = [
        "\"run\": exercise.base.run,",
        "\"cycle\": exercise.base.cycle,",
        "\"ordinal\": ordinal,",
        "\"result\": result,",
    ];
    for member in members {
        assert_eq!(report.matches(member).count(), 1, "{member}: {report}");
    }
    let check = body("\npub(crate) fn checked<");
    let steps = [
        "let (last, opening) = last_open(exercise, &workload)?;",
        "let report = check_report(exercise, last, &result, unanswered);",
        "state::publish(dir, &record_name(\"check\", last), report.as_bytes())",
        "tagged(out, \"RESULT\", &result.to_string())",
    ];
    let places = steps.map(|step| check.find(step).unwrap_or_else(|| panic!("{step}")));
    assert!(
        places.is_sorted(),
        "the report stands ahead of the line: {places:?}"
    );
    let last = body("\npub(crate) fn last_open(");
    assert_eq!(last.matches("last_start(dir)").count(), 1, "{last}");
    let held = body("\nfn checked_held_with<");
    let admitted = "state_held(&exercise.base.state, owner)";
    assert_eq!(held.matches(admitted).count(), 1, "{held}");
    let plain = body("\npub(crate) fn checked_held<");
    assert_eq!(plain.matches("checked_held_with(").count(), 1, "{plain}");
}

/// The bounds of a record's replay, and its empty edge. A record replays for a reader up to 64 starts on and
/// for none further. A record of another run, an entry at the record's name that is no regular file, and a
/// tenure record between the two starts that is not the run's and cycle's each leave a report that states no
/// record and reads `check:reading`. A record that settles no piece asks the reader for nothing and leaves a
/// report of no piece, which the check passes. A cell's output that holds no `RESULT` line ends the check 1
/// with nothing printed.
#[test]
fn a_record_replays_inside_its_bounds_and_one_that_settles_no_piece_passes_with_nothing_read() {
    let unread = |_: &[Judged]| -> Observed { panic!("no piece is read") };
    let laid = |bytes: Option<Vec<u8>>, reader: u64| {
        let scratch = Scratch::new();
        tenured(scratch.path(), 1);
        started(scratch.path(), reader);
        if let Some(bytes) = bytes {
            std::fs::write(scratch.path().join(WRITES), bytes).unwrap();
        }
        scratch
    };
    let stored: Vec<u8> = (0..9).flat_map(piece).collect();
    let read = |settled: &[Judged]| observed(&mut Stored::of(&stored), settled);
    let near = laid(Some(nine_pieces()), 65);
    let report = taken(near.path(), &start(65), Road::Kernel, read).unwrap();
    let whole = (report.writer, report.observed.read);
    assert_eq!(whole, (Some(1), 9), "a reader 64 starts on");
    let refused = |what: &str, scratch: &Scratch, reader: u64, why: &str| {
        let report = taken(scratch.path(), &start(reader), Road::Kernel, unread).unwrap();
        let stated = (report.writer, &report.writes, report.settled);
        assert_eq!(stated, (None, &None, 0), "{what}");
        let reason = report.observed.unread.expect("the reason");
        assert!(reason.contains(why), "{what}: {reason}");
        let (result, _) = checked(scratch.path(), None, &passing_cell());
        assert_eq!(verdict(&result), (false, UNREAD), "{what}");
    };
    let far = laid(Some(nine_pieces()), 66);
    refused("a reader 65 starts on", &far, 66, "does not follow closely");
    let other_run = Header {
        run: "another-run".to_owned(),
        ..header(1)
    };
    let run = laid(Some(other_run.line().into_bytes()), 2);
    refused("another run's record", &run, 2, "is of run another-run");
    let entry = laid(None, 2);
    std::fs::create_dir(entry.path().join(WRITES)).unwrap();
    refused(
        "a directory at the record's name",
        &entry,
        2,
        "does not read",
    );
    let between = laid(Some(nine_pieces()), 3);
    let foreign = Base {
        cycle: CYCLE + 1,
        ..base(between.path())
    };
    let entered = tenure_record(&foreign, 2);
    let name = record_name("tenure", 2);
    state::publish(between.path(), &name, entered.as_bytes()).unwrap();
    let why = format!("{name} is no record of this run, cycle and ordinal");
    refused(
        "another cycle's tenure record between the starts",
        &between,
        3,
        &why,
    );

    let empty = laid(Some(record(&[])), 2);
    let report = taken(empty.path(), &start(2), Road::Kernel, unread).unwrap();
    let stated = (report.writer, report.settled, &report.observed);
    assert_eq!(stated, (Some(1), 0, &Observed::default()));
    let (result, tags) = checked(empty.path(), None, &passing_cell());
    assert_eq!(verdict(&result), WHOLE, "no completed write to judge");
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
    let (var, mut out) = (words(empty.path(), None), Vec::new());
    let lineless = |printed: &mut Vec<u8>, _: &Witness| {
        printed.extend_from_slice(b"CLOCK {}\n");
        0
    };
    let lineless = check_by(&var, own_euid(), lineless, &mut out);
    assert_eq!((lineless, out.is_empty()), (1, true), "no RESULT line");
}

/// The check ties its judgment to the directory and the start that the cell's own invocation was seen to
/// judge. A report at the held start's name, written since the hold with the printed result, shows only that
/// some check wrote there: here the cell's check judges another directory, as its seams note, while a second
/// writer leaves such a report in the held one. The held directory's whole reading is credited nothing, and
/// the check reads `check:reading`. So does a cell's check that notes nothing, and one whose seams note two
/// directories. The same stand-in that judges the held directory passes.
#[test]
fn a_check_report_another_writer_left_ties_nothing_where_the_cell_s_check_judged_elsewhere() {
    let (cell, whole) = (passing_cell(), whole_report());
    let root = Scratch::new();
    let (path, other) = (root.path().join("state"), root.path().join("other"));
    evidenced(&path, Some(&whole));
    evidenced(&other, Some(&whole));
    let ran = |noted: &[&Path]| {
        let stand_in = |printed: &mut Vec<u8>, seen: &Witness| {
            for dir in noted {
                seen.note(dir);
            }
            // The report a second check of the held directory leaves: its start, the printed result.
            check_reported(&path, 2, &cell);
            tagged(printed, "RESULT", &cell.to_string()).unwrap();
            tagged(printed, "CLOCK", "{}").unwrap();
            0
        };
        let (var, mut out) = (words(&path, None), Vec::new());
        assert_eq!(check_by(&var, own_euid(), stand_in, &mut out), 0);
        let (result, tags) = lines_of(out);
        let (ok, reason) = verdict(&result);
        (ok, reason.to_owned(), tags)
    };
    let unread = (false, UNREAD.to_owned());
    let (ok, reason, tags) = ran(&[&other]);
    assert_eq!(
        (ok, reason),
        unread,
        "the cell's check judged another directory"
    );
    assert_eq!(tags, ["RESULT", "CLOCK"], "no report is credited");
    let (ok, reason, _) = ran(&[]);
    assert_eq!((ok, reason), unread, "a cell's check that noted nothing");
    let (ok, reason, _) = ran(&[&path, &other]);
    assert_eq!((ok, reason), unread, "seams that note two directories");
    let (ok, reason, tags) = ran(&[&path]);
    assert_eq!((ok, reason.as_str()), WHOLE, "the held directory");
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
}

/// READ-FIRST, the synced act: a reading reads its pieces ahead of its one publish, whose file is synced ahead
/// of its rename and whose directory is synced behind it. A reader that looks at each of those steps finds no
/// report up to the rename and the whole one from the directory's sync on. A reading whose publish fails, at
/// its file's sync or at its directory's, leaves no report, an earlier one neither, and the check then reads
/// `check:reading`: a report stands only where it was synced ahead of the cache's open. Where the removal of
/// the name fails as well, the entry that stays is one the reading cut to no byte: no report, and no pass.
#[test]
fn a_report_stands_only_behind_its_file_s_sync_and_a_reading_that_cannot_sync_leaves_none() {
    let scratch = Scratch::new();
    let dir = scratch.path().to_path_buf();
    tenured(&dir, 1);
    started(&dir, 2);
    let bytes = piece(3);
    let lines = [write(0, 0, &bytes), completed(0, true)];
    std::fs::write(dir.join(WRITES), record(&lines)).unwrap();
    let scripted = |outcomes: Vec<(RecordStep, Scripted)>| {
        let (seen, looked) = (Rc::new(RefCell::new(Vec::new())), dir.clone());
        let (noted, ahead) = (Rc::clone(&seen), Rc::clone(&seen));
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                let stands = standing(&looked).map(|report| report.is_some());
                noted.borrow_mut().push((step, stands));
            }),
        }));
        let read = |settled: &[Judged]| {
            assert!(ahead.borrow().is_empty(), "the reads precede the publish");
            observed(&mut Stored::of(&bytes), settled)
        };
        let taken = taken(&dir, &start(2), Road::Kernel, read);
        SCRIPT.take();
        drop(ahead);
        (taken, Rc::try_unwrap(seen).unwrap().into_inner())
    };
    let (unsynced, _) = scripted(vec![(RecordStep::FileSync, Scripted::Errno(libc::EIO))]);
    assert!(unsynced.is_err(), "the file's sync failed");
    assert_eq!(standing(&dir), Ok(None), "no report stands");
    let (result, _) = checked(&dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD));
    let (whole, seen) = scripted(Vec::new());
    let whole = whole.unwrap();
    let fact = whole.fact(&start(2), Some((1, 1)));
    assert_eq!((whole.settled, whole.observed.read, fact), (1, 1, None));
    let at = |step: RecordStep| {
        let found: Vec<usize> = (0..seen.len()).filter(|at| seen[*at].0 == step).collect();
        assert_eq!(found.len(), 1, "{step:?} once: {seen:?}");
        found[0]
    };
    let (synced, renamed, directory) = (
        at(RecordStep::FileSync),
        at(RecordStep::Rename),
        at(RecordStep::DirectorySync),
    );
    assert!(synced < renamed && renamed < directory, "{seen:?}");
    let absent = seen[..=renamed]
        .iter()
        .all(|(_, stands)| *stands == Ok(false));
    assert!(absent, "no report up to the rename: {seen:?}");
    assert_eq!(seen[directory].1, Ok(true), "{seen:?}");
    let (unsynced, _) = scripted(vec![(RecordStep::FileSync, Scripted::Errno(libc::EIO))]);
    assert!(unsynced.is_err());
    assert_eq!(
        standing(&dir),
        Ok(None),
        "the earlier report does not stand in the failed one's place"
    );
    let (unsynced, _) = scripted(vec![(
        RecordStep::DirectorySync,
        Scripted::Errno(libc::EIO),
    )]);
    assert!(unsynced.is_err(), "the directory's sync failed");
    assert_eq!(
        standing(&dir),
        Ok(None),
        "a report whose entry did not sync does not stand"
    );
    let (result, tags) = checked(&dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD));
    assert_eq!(tags, ["RESULT", "CLOCK"]);
    // The removal can fail as the publish did. The reading cuts the entry at the name to no byte ahead of the
    // removal, so the entry that stays there is no report: the check reads `check:reading` over it, where the
    // whole report that the failed publish had renamed into place would pass with no proof of a publish.
    let (stuck, _) = scripted(vec![
        (RecordStep::DirectorySync, Scripted::Errno(libc::EIO)),
        (RecordStep::Unlink, Scripted::Errno(libc::EACCES)),
    ]);
    let stuck = stuck.expect_err("the directory's sync failed");
    let kept = stuck.removed.as_ref().map_err(io::Error::kind);
    assert_eq!(kept, Err(io::ErrorKind::PermissionDenied), "{stuck:?}");
    let (result, tags) = checked(&dir, None, &passing_cell());
    assert_eq!(
        verdict(&result),
        (false, UNREAD),
        "the entry whose removal failed is refused"
    );
    assert_eq!(tags, ["RESULT", "CLOCK"]);
    let entry = std::fs::read(dir.join(READING)).expect("the entry whose removal failed");
    assert_eq!(entry.len(), 0, "cut to no byte");
    assert!(standing(&dir).is_err(), "an entry that is no report");
    let (whole, _) = scripted(Vec::new());
    assert_eq!(standing(&dir), Ok(Some(whole.unwrap())));
}

/// Where the reading can neither cut the entry at the report's name nor remove it, an entry may stand that no
/// publish proved, and the start goes no further: its bind step refuses with the reading's reason, ahead of
/// the binder's own bind. The publish here fails at its directory's sync, with the report renamed into place;
/// a directory then stands at the name, which no write opens, and the removal fails at its unlink. A reading
/// that publishes leaves the bind step to the binder, which refuses a scratch host for its own reason.
#[test]
fn a_report_that_can_be_neither_cut_nor_removed_refuses_the_start_s_bind_step() {
    let scratch = Scratch::new();
    let (host, state) = (hosted(&scratch), scratch.path().join("state"));
    state_dir(&state);
    let bytes = piece(3);
    let lines = [write(0, 0, &bytes), completed(0, true)];
    std::fs::write(state.join(WRITES), record(&lines)).unwrap();
    tenured(&state, 1);
    started(&state, 2);
    let bind = || {
        let binder = Binder::new(host.clone(), state.clone());
        let node = prebind(&host, &bytes, Fault::None);
        let worded = Worded(
            Cased(binder, Given::default()),
            Armed::Later(HELD, 1),
            Some(node),
            super::clock::Provider::Scripted,
        );
        unbound_free(&worded, &manifest(&scratch))
    };
    let plain = bind();
    assert!(!plain.why.contains(READING), "the binder's own: {plain:?}");
    let whole = standing(&state).unwrap().expect("the start's report");
    assert_eq!(whole.fact(&start(2), Some((1, 1))), None);
    let entry = state.join(READING);
    let mut swapped = false;
    SCRIPT.set(Some(Script {
        outcomes: vec![
            (RecordStep::DirectorySync, Scripted::Errno(libc::EIO)),
            (RecordStep::Unlink, Scripted::Errno(libc::EACCES)),
        ],
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::DirectorySync && !swapped {
                swapped = true;
                std::fs::remove_file(&entry).unwrap();
                std::fs::create_dir(&entry).unwrap();
            }
        }),
    }));
    let refused = bind();
    SCRIPT.take();
    assert!(
        refused.why.contains(READING) && refused.why.contains("neither cut to no byte nor removed"),
        "the reading's reason refuses the bind step: {refused:?}"
    );
    assert_eq!((refused.unrestored, refused.manifest), (false, false));
    assert!(
        standing(&state).is_err(),
        "the entry that stands is no report"
    );
}

/// A removal of the report's name counts as done only behind the sync of its directory. The publish here
/// fails at its directory's sync, with the report renamed into place, and the removal behind it unlinks the
/// entry and then fails its own sync of the directory with the error of an absent entry. That error is no
/// removal done: the reading's error holds it as the failed removal it is, so its told line claims none.
#[test]
fn a_removal_whose_directory_sync_fails_is_a_failed_removal_whatever_its_error() {
    let scratch = Scratch::new();
    let dir = scratch.path().to_path_buf();
    tenured(&dir, 1);
    started(&dir, 2);
    let bytes = piece(3);
    let lines = [write(0, 0, &bytes), completed(0, true)];
    std::fs::write(dir.join(WRITES), record(&lines)).unwrap();
    SCRIPT.set(Some(Script {
        outcomes: vec![
            (RecordStep::DirectorySync, Scripted::Errno(libc::EIO)),
            (RecordStep::DirectorySync, Scripted::Errno(libc::ENOENT)),
        ],
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
    let read = |settled: &[Judged]| observed(&mut Stored::of(&bytes), settled);
    let taken = taken(&dir, &start(2), Road::Kernel, read);
    let script = SCRIPT.take().expect("the script");
    let syncs = (script.reached.iter())
        .filter(|(step, outcome)| *step == RecordStep::DirectorySync && outcome.is_some());
    assert_eq!(syncs.count(), 2, "the publish's sync and the removal's");
    let unlinked = (script.reached.iter()).any(|(step, _)| *step == RecordStep::Unlink);
    assert!(unlinked, "the removal unlinked the entry ahead of its sync");
    let unpublished = taken.expect_err("the directory's sync failed");
    let removed = unpublished.removed.as_ref().map_err(io::Error::kind);
    assert_eq!(
        removed,
        Err(io::ErrorKind::NotFound),
        "a removal no sync confirmed is no removal done: {unpublished:?}"
    );
}

/// A report that its readers cannot read back is none. The start's owner and the check read `cell-reading`
/// through the cell's reader of a record's text, which takes 1 MiB; the report repeats each attach's profile,
/// so a record of many attaches gives a longer line. The reading publishes no such report: its error names the
/// two counts, the name is taken away, an earlier report with it, and the check reads `check:reading`. The
/// same record with fewer attaches publishes its report. A report past the bound that holds a failed piece is
/// published cut to the bound, its lists left out and the piece kept, and the check reads
/// `check:completed-write` from it: a piece that read with other bytes is not told as a reading left unmade.
/// The check takes a cut report's failed piece from the reads it keeps: a line that names another piece still
/// reads `check:completed-write`, and a cut report over reads that show no failed piece reads
/// `check:reading`.
#[test]
fn a_report_past_the_bytes_its_readers_take_is_not_published() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let bytes = piece(3);
    // Each attach's line states the fixture's facts, so its summary is some hundred bytes of the report.
    let attach = attach();
    let numbered = |number: u64| {
        let mut line = attach.clone();
        line["attach"] = json!(number);
        line
    };
    let recorded = |attaches: usize| {
        let mut lines: Vec<Value> = (1..=attaches as u64).map(numbered).collect();
        lines.extend([write(0, 0, &bytes), completed(0, true)]);
        std::fs::write(dir.join(WRITES), record(&lines)).unwrap();
    };
    let read = |settled: &[Judged]| observed(&mut Stored::of(&bytes), settled);
    recorded(100);
    let short = taken(dir, &start(2), Road::Kernel, read).unwrap();
    assert_eq!((short.profiles.len(), short.observed.read), (101, 1));
    assert_eq!(standing(dir), Ok(Some(short)));
    recorded(9_000);
    let refused = taken(dir, &start(2), Road::Kernel, read).expect_err("a line past the limit");
    let why = refused.publish.to_string();
    assert!(why.contains("passes the 1048576 its readers take"), "{why}");
    assert!(refused.removed.is_ok(), "{refused:?}");
    assert_eq!(
        standing(dir),
        Ok(None),
        "neither the long report nor the earlier one"
    );
    let (result, tags) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD));
    assert_eq!(tags, ["RESULT", "CLOCK"]);
    // The same record over a medium that holds other bytes at the piece. The reading observed a failed
    // piece, and its report passes the bound as before: it is published cut to the bound, with its lists
    // left out and the piece kept, and the check reads the piece's failure, not a reading left unmade.
    let other = piece(0x77);
    let wrong = |settled: &[Judged]| observed(&mut Stored::of(&other), settled);
    let cut = taken(dir, &start(2), Road::Kernel, wrong);
    let (result, tags) = checked(dir, None, &passing_cell());
    assert_eq!(
        verdict(&result),
        (false, UNSTORED),
        "a piece that read with other bytes, in a report past the bound: {cut:?}"
    );
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
    let cut = cut.expect("the report cut to the bound");
    assert_eq!(standing(dir), Ok(Some(cut.clone())), "as it was published");
    assert!(cut.line().len() < 2048, "inside the bound: {}", cut.line());
    let lists = (&cut.whole, &cut.by_piece, &cut.same, cut.profiles.len());
    assert_eq!(lists, (&Vec::new(), &Vec::new(), &Vec::new(), 0));
    let counts = (cut.writer, cut.settled, cut.observed.read);
    assert_eq!(counts, (Some(1), 1, 1), "the counts stay");
    let failed = cut.observed.failed.clone().expect("the failed piece stays");
    assert_eq!((failed.write, failed.start, failed.given), (0, 0, 4096));
    let why = cut.observed.unread.as_deref().expect("the cut is stated");
    assert!(
        why.starts_with("the report's lists of compared writes and of profiles are cut"),
        "{why}"
    );
    // The check takes the failed piece from the reads the report keeps, whatever piece its line names: a
    // cut report whose line names another piece still reads the kept reads' failure.
    let elsewhere = Report {
        observed: Observed {
            failed: Some(Failed {
                start: UNIT,
                ..failed
            }),
            ..cut.observed.clone()
        },
        ..cut.clone()
    };
    state::publish(dir, READING, elsewhere.filed().as_bytes()).unwrap();
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(
        verdict(&result),
        (false, UNSTORED),
        "the kept reads' failed piece"
    );
    // A cut report passes by no test: over reads that show no failed piece, its line's failed piece is not
    // the comparison's, and the check reads a reading that does not stand.
    let plan = replay(&std::fs::read(dir.join(WRITES)).unwrap())
        .unwrap()
        .plan;
    let unfailed = Report {
        observed: Observed {
            seen: observed(&mut Stored::of(&bytes), &plan).seen,
            ..cut.observed.clone()
        },
        ..cut
    };
    state::publish(dir, READING, unfailed.filed().as_bytes()).unwrap();
    let (result, _) = checked(dir, None, &passing_cell());
    let read = "a cut report over reads that show no failed piece";
    assert_eq!(verdict(&result), (false, UNREAD), "{read}");
}

/// The replay retains a digest for each piece of each write line and each attach's profile, and holds both to
/// a budget: a record that states more of either does not replay, with its reason, as a line past its bound
/// does not, so a record of many small lines ends in a refusal. The budget is counted as the lines are taken:
/// a record inside it by its last line replays, and one piece or one attach more refuses it. The replay's own
/// budget of attaches is held with a record of one attach more, which a reading then leaves unread and the
/// check reads as `check:reading`.
#[test]
fn a_record_past_the_replay_s_budget_of_pieces_or_attaches_does_not_replay() {
    let lines = [
        write(0, 0, &pieces_of(1, 2)),
        completed(0, true),
        write(1, 2 * UNIT, &piece(9)),
        completed(1, true),
    ];
    let judged = |budget| replay_within(&record(&lines), budget).map(|replay| replay.compared);
    assert_eq!(
        judged((3, 1, 2)),
        Ok(3),
        "three pieces inside a budget of three"
    );
    let past = judged((2, 1, 2)).expect_err("a third piece past a budget of two");
    assert!(past.contains("more than 2 pieces of writes"), "{past}");
    // The fixture record states its own attach ahead of a case's lines, so `count` more make one more.
    let bare = |count: usize| -> Vec<Value> { (1..=count as u64).map(bare_attach).collect() };
    let attached = |count: usize, budget| {
        let record = record(&bare(count));
        replay_within(&record, budget).map(|replay| replay.profiles.len())
    };
    assert_eq!(attached(1, (0, 2, 0)), Ok(2));
    let past = attached(1, (0, 1, 0)).expect_err("a second attach past a budget of one");
    assert!(past.contains("or 1 attaches"), "{past}");
    let most = 1 << 16;
    let whole = record(&bare(most - 1));
    assert_eq!(replay(&whole).map(|replay| replay.profiles.len()), Ok(most));
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    std::fs::write(dir.join(WRITES), record(&bare(most))).unwrap();
    let unread =
        |_: &[Judged]| -> Observed { panic!("a record that does not replay has no piece") };
    let report = taken(dir, &start(2), Road::Kernel, unread).unwrap();
    let why = report.observed.unread.as_deref().expect("the reason");
    assert!(why.contains("or 65536 attaches"), "{why}");
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD));
}

/// The bytes of `pieces` pieces, each filled with its own byte from `first` on.
fn pieces_of(first: u8, pieces: u8) -> Vec<u8> {
    (0..pieces).flat_map(|at| piece(first + at)).collect()
}

/// One row of a read-back: what it shows, the record's lines, the image the medium holds, and the first piece
/// that fails, by its write and its place, or none.
type ReadBack<'r> = (&'r str, &'r [Value], &'r [u8], Option<(u64, u64)>);

/// `read_back` makes the reading of the start 2 in `dir` over a medium that holds `image` from the byte `from`
/// on and gives no read of the unit at `refused`, and returns its report with the gated check's verdict.
fn read_back(
    dir: &Path,
    (from, image): (u64, &[u8]),
    refused: Option<u64>,
) -> (Report, (bool, String)) {
    let mut medium = Stored::of(&[&vec![0xee; from as usize][..], image].concat());
    medium.refused = refused;
    let read = |judged: &[Judged]| observed(&mut medium, judged);
    let report = taken(dir, &start(2), Road::Kernel, read).unwrap();
    let (result, _) = checked(dir, None, &passing_cell());
    let (ok, reason) = verdict(&result);
    (report, (ok, reason.to_owned()))
}

/// A completed write under a later write with no seen terminal is read back and judged. The later write here is
/// one the profile qualifies, over the completed write's range, so its four pieces are one unit.
/// The unit passes as the completed write's bytes whole and as the later write's bytes whole. It reads
/// `check:completed-write` as a third image, and as a mix of pieces that each read as one of the two writes'.
/// A piece of the unit that the medium gives no read of reads `check:reading`, whichever write's bytes the
/// others hold. The controls: a later write the device refused at its submission leaves the completed write's
/// bytes alone admissible, and one whose completion the device stated requires the later write's bytes. A
/// later write of the same bytes whose completion states a failure is judged as the one with no terminal is:
/// whole as either, and as no third image and no mix.
#[test]
fn a_completed_write_under_a_write_with_no_seen_terminal_reads_back_whole_as_either_and_as_no_third()
 {
    let at = 4 * UNIT;
    let (a, b) = (pieces_of(0x10, 4), pieces_of(0x20, 4));
    assert!(
        qualified(at, a.len() as u64),
        "a write the profile qualifies"
    );
    let mut third = a.clone();
    third[2 * PIECE] ^= 1;
    let mixed = |first: &[u8], last: &[u8]| [&first[..2 * PIECE], &last[2 * PIECE..]].concat();
    let (b_then_a, a_then_b) = (mixed(&b, &a), mixed(&a, &b));
    let mut b_then_third = b.clone();
    b_then_third[PIECE] ^= 1;
    let flying = vec![write(0, at, &a), completed(0, true), write(1, at, &b)];
    let unsent = [&flying[..], &[refused(1)]].concat();
    let landed = [&flying[..], &[completed(1, true)]].concat();
    let ended = [&flying[..], &[completed(1, false)]].concat();
    let rows: [ReadBack<'_>; 14] = [
        ("no terminal: the completed write whole", &flying, &a, None),
        ("no terminal: the later write whole", &flying, &b, None),
        (
            "no terminal: a third image",
            &flying,
            &third,
            Some((0, at + 2 * UNIT)),
        ),
        (
            "no terminal: the later write's first pieces, the completed write's last",
            &flying,
            &b_then_a,
            Some((0, at)),
        ),
        (
            "no terminal: the completed write's first pieces, the later write's last",
            &flying,
            &a_then_b,
            Some((0, at + 2 * UNIT)),
        ),
        ("refused: the completed write", &unsent, &a, None),
        ("refused: the later write", &unsent, &b, Some((0, at))),
        ("stated complete: the later write", &landed, &b, None),
        (
            "stated complete: the completed write",
            &landed,
            &a,
            Some((1, at)),
        ),
        ("stated failed: the completed write whole", &ended, &a, None),
        ("stated failed: the later write whole", &ended, &b, None),
        (
            "stated failed: a third image",
            &ended,
            &third,
            Some((0, at + 2 * UNIT)),
        ),
        (
            "stated failed: the later write's first pieces, the completed write's last",
            &ended,
            &b_then_a,
            Some((0, at)),
        ),
        (
            "no terminal: the later write's first piece, then a third image",
            &flying,
            &b_then_third,
            Some((0, at + UNIT)),
        ),
    ];
    let laid = |lines: &[Value]| {
        let scratch = Scratch::new();
        tenured(scratch.path(), 1);
        started(scratch.path(), 2);
        std::fs::write(scratch.path().join(WRITES), record(lines)).unwrap();
        scratch
    };
    for (what, lines, image, fails) in rows {
        let scratch = laid(lines);
        let (report, (ok, reason)) = read_back(scratch.path(), (at, image), None);
        let read = (report.settled, report.observed.read);
        assert_eq!(read, (4, 4), "{what}: each piece of the unit is read");
        let failed = (report.observed.failed.as_ref()).map(|piece| (piece.write, piece.start));
        assert_eq!(failed, fails, "{what}");
        let verdict = match fails {
            None => WHOLE,
            Some(_) => (false, UNSTORED),
        };
        assert_eq!((ok, reason.as_str()), verdict, "{what}");
    }
    for (what, image) in [("the completed write", &a[..]), ("the later write", &b[..])] {
        let scratch = laid(&flying);
        let unread = Some(at + 2 * UNIT);
        let (report, (ok, reason)) = read_back(scratch.path(), (at, image), unread);
        assert_eq!((report.settled, report.observed.read), (4, 2), "{what}");
        assert_eq!(report.observed.failed, None, "{what}");
        assert_eq!(
            (ok, reason.as_str()),
            (false, UNREAD),
            "an unread piece: {what}"
        );
    }
}

/// A write whose completion states `unsent` went out as parts, in order from its start, each but the
/// last a whole number of pieces, and the driver withheld one part or more behind the parts it sent.
/// So no part of the write reached its last piece: that piece keeps the image it stood as and is held
/// to that image alone. The line states neither how many parts went out nor what came of each, so a
/// piece ahead of the last is read and judged by nothing, and for that reason the gated check gives
/// the cycle no pass: it prints `ok` false with `check:unsent-write`.
///
/// Each row lays a record under regions that begin the delta region at unit 21 and the payload at
/// unit 32, with a kept segment at unit 44 as its hold, the trip record of that hold, a medium that
/// holds the held unit as it stood, and a passing result of the cell's own check. So the hold is good
/// and the cell is green. Each row is judged twice: as it stands, and with a failed `nvme` status in
/// the one `unsent` line's place. A failed write that the profile does not qualify opens each of its
/// pieces, so that second record passes, and the `unsent` line alone is the reason that the first
/// does not.
///
/// The write that ends `unsent` lies over a completed write of the same pieces, and both are of an
/// `hdd` attach, whose driver cuts a write above its largest command:
///
/// - Two pieces on an attach whose largest command is one piece: two parts, each one command that the
///   profile qualifies. A third image in the first piece is one that no history gives: whatever came
///   of the first part, its piece holds the first write's bytes or the second's. It earns no pass,
///   and neither does a first part that landed, nor a medium that no part changed.
/// - Four pieces on an attach whose largest command is two pieces: two parts of two pieces. The
///   medium holds the second write's first part, a third image in the third piece and the first
///   write's fourth: the first write's third piece is lost inside a part that never went out. It
///   earns no pass.
/// - A last piece that reads as neither write's, and one that reads as the second write's own, fail
///   as a completed write that the device lost: `check:completed-write`.
/// - A third write completes over the whole range of the write that ended `unsent`, and the medium
///   holds the third write's bytes. The record still states a write that the check did not judge.
///
/// A fact that fails ahead of this one keeps its own code: with a completed write elsewhere that
/// reads with other bytes the check reads `check:completed-write`, and with a held unit that reads as
/// the held write's it reads `check:held-unit`. A result of the cell's check that fails keeps its own
/// reason.
///
/// An earlier qualified write with no terminal over the last piece keeps its unit: the `unsent`
/// write takes nothing out from under it there, the record replays, and the unit is judged whole. A
/// mix of its two images reads `check:completed-write`, and each image whole earns no pass.
#[test]
fn an_unsent_write_s_last_piece_is_held_to_the_image_it_stood_as_and_the_pieces_ahead_of_it_to_none()
 {
    let regions = (21 * UNIT, 32 * UNIT);
    let (held_at, old, new) = (44 * UNIT, piece(5), piece(7));
    let (a, b, third) = (pieces_of(0x10, 4), pieces_of(0x20, 4), piece(0x77));
    let at = 12 * UNIT;
    let (one, two) = (cutting(1), cutting(2));
    let stated = |facts: &AttachFacts, count: usize| {
        write_by(facts, 0, at, &a[..count * PIECE])["qualified"].as_bool()
    };
    let premise = [
        stated(&one, 1),
        stated(&one, 2),
        stated(&two, 2),
        stated(&two, 4),
    ];
    let expected = [Some(true), Some(false), Some(false), Some(false)];
    assert_eq!(premise, expected, "one piece is one qualified command");
    // A write of `count` pieces that the attach of `facts` completes, and a second write of them
    // that ends `unsent`.
    let rewritten = |facts: &AttachFacts, count: usize| {
        vec![
            second_attach(facts),
            write_by(facts, 0, at, &a[..count * PIECE]),
            completed(0, true),
            write_by(facts, 1, at, &b[..count * PIECE]),
            unsent(1),
        ]
    };
    // The same record with a failed `nvme` status in the `unsent` line's place.
    let failed = |lines: &[Value]| -> Vec<Value> {
        let ended = |line: &Value| match line["status"]["unsent"].is_boolean() {
            true => completed(line["completed"].as_u64().unwrap(), false),
            false => line.clone(),
        };
        lines.iter().map(ended).collect()
    };
    // A medium that holds each image of `laid` at its byte, and the held unit as `unit`.
    let medium = |laid: &[(u64, &[u8])], unit: &[u8]| {
        let mut bytes = vec![0xee; (held_at + UNIT) as usize];
        for (at, image) in laid.iter().chain(&[(held_at, unit)]) {
            bytes[*at as usize..][..image.len()].copy_from_slice(image);
        }
        bytes
    };
    // The reading of the start 2 over `medium`, and the gated check's verdict over the result `cell`.
    let judged = |lines: &[Value], medium: &[u8], cell: &Value| {
        let scratch = Scratch::new();
        let dir = scratch.path();
        tenured(dir, 1);
        started(dir, 2);
        held_within(
            dir,
            HELD,
            record_under(regions, lines),
            (held_at, &old, &new),
        );
        let stored = |settled: &[Judged]| observed(&mut Stored::of(medium), settled);
        let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
        let (result, _) = checked(dir, None, cell);
        let (ok, reason) = verdict(&result);
        (report, (ok, reason.to_owned()))
    };
    let (pass, no_pass) = ((true, "Warm"), (false, "check:unsent-write"));
    let (lost, unheld) = ((false, "check:completed-write"), (false, "check:held-unit"));
    let last = (at + UNIT, &a[PIECE..2 * PIECE]);
    let over = pieces_of(0x30, 2);
    let settled_over = [write_by(&one, 2, at, &over), completed(2, true)];
    let elsewhere = [write(2, 16 * UNIT, &piece(9)), completed(2, true)];
    // A row: what it shows, the record's lines, the medium, the check's two verdicts, and the piece
    // that the reading of the record as it stands fails, by its write and its start, or none.
    type Row<'r> = (
        &'r str,
        Vec<Value>,
        Vec<u8>,
        [(bool, &'static str); 2],
        Option<(u64, u64)>,
    );
    let rows: [Row<'_>; 9] = [
        (
            "a third image in the first piece, whose part is one qualified command",
            rewritten(&one, 2),
            medium(&[(at, &third[..]), last], &old),
            [no_pass, pass],
            None,
        ),
        (
            "a first part that landed",
            rewritten(&one, 2),
            medium(&[(at, &b[..PIECE]), last], &old),
            [no_pass, pass],
            None,
        ),
        (
            "a medium that no part changed",
            rewritten(&one, 2),
            medium(&[(at, &a[..2 * PIECE])], &old),
            [no_pass, pass],
            None,
        ),
        (
            "a settled image lost inside a withheld part of two pieces",
            rewritten(&two, 4),
            medium(
                &[
                    (at, &b[..2 * PIECE]),
                    (at + 2 * UNIT, &third[..]),
                    (at + 3 * UNIT, &a[3 * PIECE..]),
                ],
                &old,
            ),
            [no_pass, pass],
            None,
        ),
        (
            "a last piece that holds neither image",
            rewritten(&one, 2),
            medium(&[(at, &b[..PIECE]), (at + UNIT, &third[..])], &old),
            [lost, pass],
            Some((0, at + UNIT)),
        ),
        (
            "a last piece that holds the second write's own",
            rewritten(&one, 2),
            medium(&[(at, &b[..2 * PIECE])], &old),
            [lost, pass],
            Some((0, at + UNIT)),
        ),
        (
            "a later write completed over the whole range",
            [&rewritten(&one, 2)[..], &settled_over].concat(),
            medium(&[(at, &over[..])], &old),
            [no_pass, pass],
            None,
        ),
        (
            "a completed write elsewhere that reads with other bytes",
            [&rewritten(&one, 2)[..], &elsewhere].concat(),
            medium(&[(at, &third[..]), last], &old),
            [lost, lost],
            Some((2, 16 * UNIT)),
        ),
        (
            "a held unit that reads as the held write's",
            rewritten(&one, 2),
            medium(&[(at, &third[..]), last], &new),
            [unheld, unheld],
            None,
        ),
    ];
    let mut wrong = Vec::new();
    for (what, lines, medium, [withheld, by_device], fails) in &rows {
        let (report, (ok, reason)) = judged(lines, medium, &passing_cell());
        if (ok, reason.as_str()) != *withheld {
            wrong.push(format!("unsent: {what}: ok {ok} with {reason}"));
        }
        let found = (report.observed.failed.as_ref()).map(|piece| (piece.write, piece.start));
        if found != *fails {
            wrong.push(format!("unsent: {what}: the failed piece {found:?}"));
        }
        // Of a write of two pieces with no other write behind it, the last piece is compared and the
        // piece ahead of it is read and judged by nothing, whatever the medium holds.
        let read = (report.settled, report.unjudged, report.observed.touched);
        if *lines == rewritten(&one, 2) && read != (1, 1, 1) {
            wrong.push(format!("unsent: {what}: the pieces {read:?}"));
        }
        // The reading replayed the record to its end, and where it fails no piece it read each piece
        // its plan names.
        assert_eq!(report.writer, Some(1), "{what}: the record replays");
        if *withheld == no_pass {
            assert_eq!(report.observed.unread, None, "{what}");
        }
        let (_, (ok, reason)) = judged(&failed(lines), medium, &passing_cell());
        if (ok, reason.as_str()) != *by_device {
            wrong.push(format!("nvme: {what}: ok {ok} with {reason}"));
        }
    }
    // An earlier qualified write with no terminal over the pieces at units 4 and 5, and a write
    // of the units 3 and 4 that ended `unsent`.
    let aligned = 4 * UNIT;
    assert!(
        qualified(aligned, 2 * UNIT),
        "premise: two pieces at a multiple of their length"
    );
    let (stood, q) = (&a[..2 * PIECE], pieces_of(0x40, 2));
    let under = [
        second_attach(&one),
        write(0, aligned, stood),
        completed(0, true),
        write(1, aligned, &q),
        write_by(&one, 2, 3 * UNIT, &b[..2 * PIECE]),
        unsent(2),
    ];
    let unit = |at: usize| Judged {
        later: vec![stated_as(
            1,
            aligned + (at * PIECE) as u64,
            &q[at * PIECE..][..PIECE],
        )],
        whole: true,
        ..settled_as(
            0,
            aligned + (at * PIECE) as u64,
            &stood[at * PIECE..][..PIECE],
        )
    };
    let replayed_as = replayed(&record(&under));
    if replayed_as != Ok((header(1), vec![unit(0), unit(1)], 1)) {
        let plan = replayed_as.map(|(_, plan, unjudged)| (plan.len(), unjudged));
        wrong.push(format!("an earlier unit does not stand whole: {plan:?}"));
    }
    let mixed = [&stood[..PIECE], &q[PIECE..]].concat();
    for (what, image, printed, fails) in [
        ("the earlier write landed", &q[..], no_pass, None),
        ("the earlier write did not land", stood, no_pass, None),
        (
            "a mix of the two",
            &mixed[..],
            lost,
            Some((0, aligned + UNIT)),
        ),
    ] {
        let laid = medium(&[(aligned, image)], &old);
        let (report, (ok, reason)) = judged(&under, &laid, &passing_cell());
        if (ok, reason.as_str()) != printed {
            wrong.push(format!("an earlier unit: {what}: ok {ok} with {reason}"));
        }
        let found = (report.observed.failed.as_ref()).map(|piece| (piece.write, piece.start));
        if found != fails {
            wrong.push(format!(
                "an earlier unit: {what}: the failed piece {found:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let (_, lines, medium, ..) = &rows[0];
    let failing = json!({
        "ok": false, "open": "warm", "reason_code": "check:3",
        "format_version": crate::storage::recovery::BLOCK_VERSION,
        "first_hit_ms": null, "refill_s": null,
    });
    let (_, (ok, reason)) = judged(lines, medium, &failing);
    assert_eq!(
        (ok, reason.as_str()),
        (false, "check:3"),
        "the cell's reason"
    );
}

/// A completed write that is shorter than the piece of an unresolved write it replaces leaves the rest of
/// that piece under no digest, and the device may hold it: a qualified write lands whole or not at all. The
/// record here is a completed write of one piece at byte 0, a qualified write of two pieces at 0 whose
/// completion states a failure, and a completed write of 512 bytes at the second piece. The medium holds the
/// qualified write's first piece, so that write landed, the 512 bytes behind it, and other bytes than the
/// qualified write's in the rest of the second piece. Read at 512 bytes, the second piece would pass with
/// 3,584 bytes of a landed unit unread: the record does not replay, the reading states nothing read, and the
/// check reads `check:reading`. A later write that completes over the whole piece settles that piece again;
/// the qualified write then still lacks a piece of its unit, and the record replays once a write completes
/// over its other piece too. Under a write that is no unit, the write over the whole piece is enough. A
/// second shorter write settles nothing.
#[test]
fn a_completed_write_shorter_than_the_unresolved_piece_it_replaces_refuses_the_replay() {
    let (stood, unit, short) = (piece(0xa1), pieces_of(0xb0, 2), [0xc3_u8; 512]);
    assert!(
        qualified(0, unit.len() as u64),
        "a write the profile qualifies"
    );
    let lines = [
        write(0, 0, &stood),
        completed(0, true),
        write(1, 0, &unit),
        completed(1, false),
        write(2, UNIT, &short),
        completed(2, true),
    ];
    let scratch = Scratch::new();
    tenured(scratch.path(), 1);
    started(scratch.path(), 2);
    std::fs::write(scratch.path().join(WRITES), record(&lines)).unwrap();
    let image = [&unit[..PIECE], &short[..], &[0xee; PIECE - 512][..]].concat();
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &image), None);
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNREAD),
        "a landed unit's piece with 3,584 of its bytes unread: {report:?}"
    );
    assert_eq!((report.writer, report.observed.read), (None, 0));
    let why = report.observed.unread.unwrap();
    assert!(why.contains("a shorter piece over a settled one"), "{why}");
    let refused = replayed(&record(&lines)).unwrap_err();
    assert!(
        refused.contains("a shorter piece over a settled one"),
        "{refused}"
    );
    // A later write that completes over the whole piece settles that piece again. The qualified write is
    // still unresolved at its first piece with its second replaced, so the record does not replay until a
    // write completes over the first piece too.
    let whole = piece(0xd4);
    let covered = [&lines[..], &[write(3, UNIT, &whole), completed(3, true)]].concat();
    let refused = replayed(&record(&covered)).unwrap_err();
    let part = "a write over part of a qualified write that is not resolved";
    assert!(refused.contains(part), "{refused}");
    let again = piece(0xd5);
    let both = [&covered[..], &[write(4, 0, &again), completed(4, true)]].concat();
    let (_, judged, unjudged) = replayed(&record(&both)).unwrap();
    assert_eq!(
        (judged, unjudged),
        (
            vec![settled_as(4, 0, &again), settled_as(3, UNIT, &whole)],
            0
        ),
        "writes that complete over both pieces settle them again"
    );
    // Under a write with no recorded terminal that the profile does not qualify, which is no unit, the
    // shorter piece alone refuses the record, and a write that completes over the whole piece settles it
    // again: the first piece is judged alone, as it stood or as the unresolved write's. The write here is
    // of two pieces at a start that is no multiple of its length.
    let loose = write(1, UNIT, &unit);
    assert_eq!(loose["qualified"], json!(false), "no unit of the profile");
    let flying = [
        write(0, UNIT, &stood),
        completed(0, true),
        loose,
        write(2, 2 * UNIT, &short),
        completed(2, true),
    ];
    let refused = replayed(&record(&flying)).unwrap_err();
    assert!(
        refused.contains("a shorter piece over a settled one"),
        "{refused}"
    );
    let covered = [
        &flying[..],
        &[write(3, 2 * UNIT, &whole), completed(3, true)],
    ]
    .concat();
    let (_, judged, unjudged) = replayed(&record(&covered)).unwrap();
    let first = Judged {
        later: vec![stated_as(1, UNIT, &unit[..PIECE])],
        unqualified: true,
        ..settled_as(0, UNIT, &stood)
    };
    assert_eq!(
        (judged, unjudged),
        (vec![first, settled_as(3, 2 * UNIT, &whole)], 0),
        "a write that completes over the whole piece settles it again"
    );
    let second = [
        &flying[..],
        &[write(3, 2 * UNIT, &[2; 512]), completed(3, true)],
    ]
    .concat();
    let refused = replayed(&record(&second)).unwrap_err();
    assert!(
        refused.contains("a shorter piece over a settled one"),
        "a second shorter write: {refused}"
    );
}

/// A piece under two unresolved writes that each state the image the piece stood as is the record's to say:
/// whichever of them the device took, and in whatever order, the piece holds that image. The record is a
/// completed write of one piece, a qualified write of the same bytes whose completion states a failure, and
/// a qualified retry of them cut ahead of its terminal. The two are identical writes and so one unit, whose
/// old and new image are one. The reading reads the piece and holds it to that
/// image: a device that holds other bytes there reads `check:completed-write`, and one that holds the image
/// passes with the piece read and none counted apart. Where the retry states another
/// image, the two are qualified writes of this one piece that are no one unit: the piece is compared with
/// the set of the image it stood as and theirs, and never read with no image. A device that holds the image
/// it stood as, or the retry's, passes; one that holds a third image reads `check:completed-write`.
#[test]
fn a_piece_under_two_unresolved_writes_of_the_image_it_stood_as_is_read_and_held_to_it() {
    let stood = piece(0x5a);
    assert!(qualified(0, UNIT), "a write the profile qualifies");
    let lines = [
        write(0, 0, &stood),
        completed(0, true),
        write(1, 0, &stood),
        completed(1, false),
        write(2, 0, &stood),
    ];
    let laid = |lines: &[Value]| {
        let scratch = Scratch::new();
        tenured(scratch.path(), 1);
        started(scratch.path(), 2);
        std::fs::write(scratch.path().join(WRITES), record(lines)).unwrap();
        scratch
    };
    let scratch = laid(&lines);
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &piece(0x77)), None);
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNSTORED),
        "other bytes than the one image the record admits: {report:?}"
    );
    let failed = (report.observed.failed.as_ref()).map(|piece| (piece.write, piece.start));
    assert_eq!(failed, Some((0, 0)));
    let scratch = laid(&lines);
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &stood), None);
    assert_eq!((ok, reason.as_str()), WHOLE, "the one image");
    let counts = (report.settled, report.observed.read, report.unjudged);
    assert_eq!(
        (counts, report.overlapped),
        ((1, 1, 0), 0),
        "read, and not counted apart"
    );
    assert_eq!((report.whole, report.by_piece), (vec![1, 2], Vec::new()));
    assert_eq!(report.same, [1, 2], "one image, old and new");
    let stated = replay(&record(&lines)).unwrap();
    let held = Judged {
        later: vec![stated_as(1, 0, &stood), stated_as(2, 0, &stood)],
        whole: true,
        ..settled_as(0, 0, &stood)
    };
    assert_eq!(
        (stated.judged().to_vec(), stated.unjudged, stated.overlapped),
        (vec![held], 0, 0)
    );
    // A retry of another image: two qualified writes of this one piece that are no one unit. The piece is
    // compared with the set of the three images, and is no piece with no image.
    let retried = piece(0x5b);
    let differing = [&lines[..4], &[write(2, 0, &retried)]].concat();
    let stated = replay(&record(&differing)).unwrap();
    let counts = (stated.compared, stated.unjudged, stated.overlapped);
    assert_eq!(counts, (1, 0, 0), "another image stays in the plan");
    let set = Judged {
        later: vec![stated_as(1, 0, &stood), stated_as(2, 0, &retried)],
        ..settled_as(0, 0, &stood)
    };
    assert_eq!(stated.judged(), [set]);
    let rows = [
        ("the image it stood as", stood.clone(), WHOLE),
        ("the retry's image", retried, WHOLE),
        ("a third image", piece(0x77), (false, UNSTORED)),
    ];
    for (what, held, verdict) in rows {
        let scratch = laid(&differing);
        let (report, (ok, reason)) = read_back(scratch.path(), (0, &held), None);
        assert_eq!((ok, reason.as_str()), verdict, "{what}: {report:?}");
        let counts = (report.settled, report.observed.read, report.overlapped);
        assert_eq!(counts, (1, 1, 0), "{what}");
        assert_eq!((report.whole, report.by_piece), (Vec::new(), vec![1, 2]));
    }
}

/// A write that completes over one piece of an unresolved qualified write takes the evidence of that write's
/// landing with it. The record is a completed write of two pieces, a qualified write of two pieces over them
/// whose completion states a failure, and a completed write over the first piece. Compared alone, the second
/// piece would pass as it stood or as the qualified write's. The medium holds the last write at the first
/// piece and, at the second, the bytes the device held ahead of the first write, which the qualified write
/// states again: the completed first write is lost there, and the piece reads as the qualified write landed.
/// The record does not replay, the reading states nothing read, and the check reads `check:reading`. A write
/// that completes over the second piece as well settles both again.
#[test]
fn a_completed_write_over_part_of_an_unresolved_qualified_write_refuses_the_replay() {
    let (old, first) = (piece(0xa5), pieces_of(0x10, 2));
    let unit = [piece(0x21), old.clone()].concat();
    assert!(
        qualified(0, unit.len() as u64),
        "a write the profile qualifies"
    );
    let last = piece(0x33);
    let lines = [
        write(0, 0, &first),
        completed(0, true),
        write(1, 0, &unit),
        completed(1, false),
        write(2, 0, &last),
        completed(2, true),
    ];
    let scratch = Scratch::new();
    tenured(scratch.path(), 1);
    started(scratch.path(), 2);
    std::fs::write(scratch.path().join(WRITES), record(&lines)).unwrap();
    let image = [&last[..], &old[..]].concat();
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &image), None);
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNREAD),
        "the first write lost at the second piece: {report:?}"
    );
    assert_eq!((report.writer, report.observed.read), (None, 0));
    let why = report.observed.unread.unwrap();
    let part = "a write over part of a qualified write that is not resolved";
    assert!(why.contains(part), "{why}");
    let whole = piece(0x44);
    let again = [&lines[..], &[write(3, UNIT, &whole), completed(3, true)]].concat();
    let (_, judged, unjudged) = replayed(&record(&again)).unwrap();
    assert_eq!(
        (judged, unjudged),
        (
            vec![settled_as(2, 0, &last), settled_as(3, UNIT, &whole)],
            0
        ),
        "a write that completes over the remaining piece settles it again"
    );
}

/// A short read under a longer image, through a road to the check. A completed write of 512 bytes stands
/// under a later write's whole piece with no recorded terminal. The node gives the 512 bytes that stood and
/// no more: the read is short of the longest image the record admits, the report states the piece failed at
/// that image's length with the bytes given, and the check reads `check:completed-write`. The same medium
/// read whole passes.
#[test]
fn a_short_read_under_a_longer_image_reads_check_completed_write_through_a_road() {
    let (old, later) = ([0x11_u8; 512], piece(0x22));
    let lines = [write(0, 0, &old), completed(0, true), write(1, 0, &later)];
    let laid = || {
        let scratch = Scratch::new();
        tenured(scratch.path(), 1);
        started(scratch.path(), 2);
        std::fs::write(scratch.path().join(WRITES), record(&lines)).unwrap();
        scratch
    };
    let stood = [&old[..], &[0xee; PIECE - 512][..]].concat();
    let scratch = laid();
    let mut medium = Stored::of(&stood);
    medium.short = Some((0, 512));
    let read = |judged: &[Judged]| observed(&mut medium, judged);
    let report = taken(scratch.path(), &start(2), Road::Kernel, read).unwrap();
    let failed = report.observed.failed.clone().expect("a short read");
    let stated = (failed.write, failed.start, failed.len, failed.given);
    assert_eq!(stated, (0, 0, PIECE as u32, 512));
    let (result, tags) = checked(scratch.path(), None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNSTORED));
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
    let scratch = laid();
    let (whole, (ok, reason)) = read_back(scratch.path(), (0, &stood), None);
    assert_eq!((ok, reason.as_str()), WHOLE, "{whole:?}");
}

/// A report that counts a piece read as neither image is one the check's replay agrees with. A write of
/// three pieces that the profile does not qualify stands with no recorded terminal over a completed write,
/// and the medium holds a third image at one piece: the reading counts the piece as read as neither image and
/// among the unjudged, and the check passes the report. A report that counts more such pieces than the
/// pieces it read hold under a write the profile does not qualify is no report of that record.
#[test]
fn a_report_with_a_piece_read_as_neither_image_agrees_with_the_check_s_replay() {
    let (stood, flying) = (pieces_of(0x10, 3), pieces_of(0x20, 3));
    let lines = [
        write(0, 0, &stood),
        completed(0, true),
        write(1, 0, &flying),
    ];
    assert_eq!(
        lines[2]["qualified"],
        json!(false),
        "no unit of the profile"
    );
    let scratch = Scratch::new();
    tenured(scratch.path(), 1);
    started(scratch.path(), 2);
    std::fs::write(scratch.path().join(WRITES), record(&lines)).unwrap();
    let mut third = stood.clone();
    third[PIECE] ^= 1;
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &third), None);
    let counts = (
        report.observed.read,
        report.observed.neither,
        report.unjudged,
    );
    assert_eq!(counts, (3, 1, 1), "{report:?}");
    assert_eq!((ok, reason.as_str()), WHOLE, "a consistent report");
    let more = Report {
        unjudged: 4,
        observed: Observed {
            neither: 4,
            ..report.observed.clone()
        },
        ..report
    };
    state::publish(scratch.path(), READING, more.filed().as_bytes()).unwrap();
    let (result, _) = checked(scratch.path(), None, &passing_cell());
    assert_eq!(
        verdict(&result),
        (false, UNREAD),
        "more than the pieces read hold"
    );
}

/// Every piece the record names under a write the device took or may have taken is read, also where the
/// record holds no image of it. The record here is a completed write of two pieces and, behind it, one
/// qualified write of four pieces with no recorded terminal on a range that no completed write stands under:
/// the ordinary shape of a fill's first write at a cut. The reading compares the two settled pieces and reads
/// the four others, which it judges by nothing. Where the medium gives no read of the range's first piece,
/// or a short one, the reading is left unmade: its report states the piece unread and the check reads
/// `check:reading`. Read whole, the four pieces fail nothing whatever they hold, and the report counts them as
/// read and not compared. A record with no such write has no such piece, and its report says so.
#[test]
fn a_first_write_to_fresh_space_with_no_terminal_is_read_and_judged_by_nothing() {
    let (stood, fresh) = (pieces_of(0x10, 2), pieces_of(0x40, 4));
    let at = 4 * UNIT;
    assert!(
        qualified(at, fresh.len() as u64),
        "a write the profile qualifies"
    );
    let settled = [write(0, 0, &stood), completed(0, true)];
    let lines = [&settled[..], &[write(1, at, &fresh)]].concat();
    let laid = |lines: &[Value]| {
        let scratch = Scratch::new();
        tenured(scratch.path(), 1);
        started(scratch.path(), 2);
        std::fs::write(scratch.path().join(WRITES), record(lines)).unwrap();
        scratch
    };
    let counted = |report: &Report| {
        let line: Value = serde_json::from_str(report.line().trim_end()).unwrap();
        let count = |member: &str| line[member].as_u64();
        ["due", "settled", "read", "touched", "unjudged"].map(count)
    };
    // Any bytes at the fresh range: the image holds the settled pieces and nothing of the write in flight.
    let scratch = laid(&lines);
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &stood), Some(at));
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNREAD),
        "no read of the first piece of a write in flight on fresh space: {report:?}"
    );
    let why = report
        .observed
        .unread
        .clone()
        .expect("the piece is stated unread");
    assert!(why.contains(&format!("the piece at byte {at}")), "{why}");
    assert_eq!(
        counted(&report),
        [Some(6), Some(2), Some(2), Some(0), Some(4)],
        "six pieces due, the two compared ones read"
    );
    // A short read of such a piece is no read of it either.
    let scratch = laid(&lines);
    let mut medium = Stored::of(&stood);
    medium.short = Some((at, PIECE - 1));
    let read = |judged: &[Judged]| observed(&mut medium, judged);
    let short = taken(scratch.path(), &start(2), Road::Kernel, read).unwrap();
    let (result, _) = checked(scratch.path(), None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD), "a short read: {short:?}");
    // The first control: the reads given. The four pieces are read and compared with nothing.
    let scratch = laid(&lines);
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &stood), None);
    assert_eq!((ok, reason.as_str()), WHOLE, "{report:?}");
    assert_eq!(
        counted(&report),
        [Some(6), Some(2), Some(2), Some(4), Some(4)],
        "four pieces read and not compared"
    );
    assert_eq!(report.observed.failed, None);
    // The second control: a record with no write in flight on fresh space holds no such piece.
    let scratch = laid(&settled);
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &stood), None);
    assert_eq!((ok, reason.as_str()), WHOLE, "{report:?}");
    assert_eq!(
        counted(&report),
        [Some(2), Some(2), Some(2), Some(0), Some(0)],
        "no piece that the record holds no image of"
    );
}

/// One row of a write with no recorded terminal over a completed write of the same range: what it shows, the
/// range's start, the completed write's bytes, the later write's and the image the medium holds, the first
/// piece that fails, by its write and its place, or none, and the count of the pieces that read as neither
/// image and are not judged.
type Landed<'r> = (&'r str, u64, [&'r [u8]; 3], Option<(u64, u64)>, u64);

/// The rule that judges a write with no recorded terminal is the profile's of the attach that passed it on, and
/// no length of a buffer. A write of 16,384 bytes that starts half its length off a multiple of it is not
/// qualified: it is judged piece by piece, so its first half as the write's beside its second half as it
/// stood passes. The same write at a multiple of its length is qualified and compared whole: the same mix
/// reads `check:completed-write`. A write of 12,288 bytes is no unit at any start and is judged by piece.
///
/// A third image at a settled piece follows the same line. Under the write the profile does not qualify, which
/// may leave arbitrary bytes in its range, it fails nothing: the piece is counted as unjudged, in the report's
/// `unjudged` and `neither`, and the check passes. Under the qualified write it reads `check:completed-write`,
/// as a mix does. A short read of such a piece is no image, and fails under either; a read is short where it
/// gives fewer bytes than the longest image the record admits for the piece.
#[test]
fn a_write_with_no_recorded_terminal_is_compared_whole_only_where_the_profile_qualifies_it() {
    let laid = |lines: &[Value]| {
        let scratch = Scratch::new();
        tenured(scratch.path(), 1);
        started(scratch.path(), 2);
        std::fs::write(scratch.path().join(WRITES), record(lines)).unwrap();
        scratch
    };
    let (a, b) = (pieces_of(0x10, 4), pieces_of(0x20, 4));
    let half = [&b[..2 * PIECE], &a[2 * PIECE..]].concat();
    let (off, on) = (73_728, 65_536);
    let (c, d) = (pieces_of(0x30, 3), pieces_of(0x40, 3));
    let third = [&d[..PIECE], &c[PIECE..]].concat();
    let mut other = half.clone();
    other[3 * PIECE] ^= 1;
    let mut two_other = other.clone();
    two_other[0] ^= 1;
    let mut neither = third.clone();
    neither[2 * PIECE + 7] ^= 1;
    let rows: [Landed<'_>; 7] = [
        (
            "16,384 bytes at byte 73,728, the first half landed",
            off,
            [&a, &b, &half],
            None,
            0,
        ),
        (
            "16,384 bytes at byte 65,536, the first half landed",
            on,
            [&a, &b, &half],
            Some((0, on)),
            0,
        ),
        (
            "12,288 bytes at byte 0, the first piece landed",
            0,
            [&c, &d, &third],
            None,
            0,
        ),
        (
            "16,384 bytes at byte 73,728, a third image at the last piece",
            off,
            [&a, &b, &other],
            None,
            1,
        ),
        (
            "16,384 bytes at byte 73,728, a third image at two pieces",
            off,
            [&a, &b, &two_other],
            None,
            2,
        ),
        (
            "16,384 bytes at byte 65,536, a third image at the last piece",
            on,
            [&a, &b, &other],
            Some((0, on)),
            0,
        ),
        (
            "12,288 bytes at byte 0, a third image at the last piece",
            0,
            [&c, &d, &neither],
            None,
            1,
        ),
    ];
    for (what, at, [under, over, image], fails, unjudged) in rows {
        let lines = [write(0, at, under), completed(0, true), write(1, at, over)];
        let scratch = laid(&lines);
        let (report, (ok, reason)) = read_back(scratch.path(), (at, image), None);
        let pieces = (under.len() / PIECE) as u64;
        let read = (report.settled, report.observed.read);
        assert_eq!(read, (pieces, pieces), "{what}");
        let failed = (report.observed.failed.as_ref()).map(|piece| (piece.write, piece.start));
        assert_eq!(failed, fails, "{what}");
        let counted = (report.unjudged, report.observed.neither);
        assert_eq!(counted, (unjudged, unjudged), "{what}: unjudged");
        assert_eq!(standing(scratch.path()), Ok(Some(report.clone())), "{what}");
        let verdict = match fails {
            None => WHOLE,
            Some(_) => (false, UNSTORED),
        };
        assert_eq!((ok, reason.as_str()), verdict, "{what}");
        // The report says which rule judged the write with no recorded terminal, and lists the two apart.
        let rules = match qualified(at, over.len() as u64) {
            true => (vec![1], Vec::new()),
            false => (Vec::new(), vec![1]),
        };
        assert_eq!((report.whole, report.by_piece), rules, "{what}");
    }
    // A short read is no image: it fails under the write the profile does not qualify as under the qualified
    // one, and is not counted as unjudged.
    for at in [off, on] {
        let lines = [write(0, at, &a), completed(0, true), write(1, at, &b)];
        let (_, judged, _) = replayed(&record(&lines)).unwrap();
        let unqualified = !qualified(at, b.len() as u64);
        let flagged = judged.iter().all(|piece| piece.unqualified == unqualified);
        assert!(judged.len() == 4 && flagged, "{at}: {judged:?}");
        let mut short = Stored::of(&[&vec![0xee; at as usize][..], &a[..]].concat());
        short.short = Some((at + UNIT, PIECE - 1));
        let cut = observed(&mut short, &judged);
        let failed = cut
            .failed
            .map(|piece| (piece.write, piece.start, piece.given));
        let given = (PIECE - 1) as u32;
        assert_eq!(
            (cut.neither, failed),
            (0, Some((0, at + UNIT, given))),
            "{at}"
        );
    }
    // A read is short of a piece where it gives fewer bytes than the longest image the record admits there.
    // Over a completed write of 512 bytes, a later write's whole piece with no recorded terminal admits 4,096:
    // a read that gives the 512 bytes that stood, or one byte less than the piece of either image, is short.
    // It fails under the qualified write, of one piece, as under the one of three pieces, which the profile
    // does not qualify, and is not counted as unjudged. The whole piece passes as either image.
    for (later, whole) in [(&b[..PIECE], true), (&d[..], false)] {
        let old = &a[..512];
        let lines = [write(0, on, old), completed(0, true), write(1, on, later)];
        let (_, judged, _) = replayed(&record(&lines)).unwrap();
        let first = &judged[0];
        let lens = (
            first.settled.as_ref().map(|piece| piece.len),
            first.later[0].len,
        );
        assert_eq!(lens, (Some(512), PIECE as u32), "{whole}: {judged:?}");
        assert_eq!(
            (first.whole, first.unqualified),
            (whole, !whole),
            "{judged:?}"
        );
        let ahead = vec![0xee; on as usize];
        let stood = [&ahead[..], old, &vec![0xee; later.len() - 512][..]].concat();
        let landed = [&ahead[..], later].concat();
        let rows = [
            ("the bytes that stood, and no more", &stood, 512, true),
            ("as it stood, a byte short", &stood, PIECE - 1, true),
            (
                "as the later write's, a byte short",
                &landed,
                PIECE - 1,
                true,
            ),
            ("as it stood, whole", &stood, PIECE, false),
            ("as the later write's, whole", &landed, PIECE, false),
        ];
        for (what, image, given, fails) in rows {
            let mut medium = Stored::of(image);
            medium.short = (given < PIECE).then_some((on, given));
            let cut = observed(&mut medium, &judged);
            let failed =
                (cut.failed).map(|piece| (piece.write, piece.start, piece.len, piece.given));
            let short = fails.then_some((0, on, PIECE as u32, given as u32));
            assert_eq!((cut.neither, failed), (0, short), "{whole}: {what}");
        }
    }
}

/// What the replay admits beside the one unit. A write with no seen terminal that is longer than the judged
/// unit is judged at each settled piece alone: a mix of the two writes' pieces passes, and a third image at a
/// piece fails nothing and is counted, since the profile does not qualify the write. A piece under two
/// unresolved writes of which one is not qualified has no image: the reading reads it behind the compared
/// pieces and judges it by nothing, whatever it holds and whether or not a completed write
/// stands under it, and the replay and the report count it apart from the unjudged pieces; the unqualified
/// write's other pieces are judged one by one. A qualified write of more than one piece over settled pieces
/// that shares a piece with another unresolved write of another image is no such write: its unit cannot be
/// judged whole, and the record does not replay. A unit's pieces that no completed write stands under are read with it: they pass with any
/// bytes beside the settled pieces as they stood, and must read as the later write's beside settled pieces
/// that do. A write with no seen terminal over no settled piece settles nothing, and its pieces are read and
/// judged by nothing.
#[test]
fn a_longer_write_and_two_writes_with_no_seen_terminal_are_judged_at_each_settled_piece_alone() {
    let read = |lines: &[Value], image: &[u8]| {
        let (_, judged, _) = replayed(&record(lines)).unwrap();
        let observed = observed(&mut Stored::of(image), &judged);
        assert_eq!(observed.unread, None);
        assert_eq!(observed.read, judged.len() as u64, "each piece is read");
        (
            judged,
            observed.failed.map(|piece| (piece.write, piece.start)),
        )
    };
    let (a, b) = (pieces_of(0x10, 8), pieces_of(0x20, 8));
    assert!(
        !qualified(0, a.len() as u64),
        "a write the profile does not qualify"
    );
    let longer = [write(0, 0, &a), completed(0, true), write(1, 0, &b)];
    let alternating: Vec<u8> = (0..8)
        .flat_map(|at| match at % 2 {
            0 => piece(0x10 + at),
            _ => piece(0x20 + at),
        })
        .collect();
    let (judged, failed) = read(&longer, &alternating);
    let alone = |piece: &Judged| {
        !piece.whole && piece.unqualified && piece.settled.is_some() && piece.later.len() == 1
    };
    assert!(judged.len() == 8 && judged.iter().all(alone), "{judged:?}");
    assert_eq!(
        failed, None,
        "a longer write's pieces are judged one by one"
    );
    let mut third = alternating.clone();
    third[5 * PIECE] ^= 1;
    assert_eq!(
        read(&longer, &third).1,
        None,
        "a third image under a write the profile does not qualify fails nothing"
    );
    let (_, pieces, _) = replayed(&record(&longer)).unwrap();
    let counted = observed(&mut Stored::of(&third), &pieces);
    assert_eq!((counted.read, counted.neither), (8, 1), "and is counted");

    let (a, b) = (pieces_of(0x10, 4), pieces_of(0x20, 4));
    let last = piece(0x33);
    // A qualified write of four pieces over settled pieces that shares its last piece with another
    // unresolved write of another image cannot be judged whole: the shared piece may hold the other
    // write's bytes whether or not the unit landed. The record does not replay.
    let split = [
        write(0, 0, &a),
        completed(0, true),
        write(1, 0, &b),
        write(2, 3 * UNIT, &last),
    ];
    assert_eq!(split[2]["qualified"], json!(true), "a unit of the profile");
    let refused = replayed(&record(&split)).unwrap_err();
    let shares = "a qualified write of more than one piece that is not resolved and shares a piece";
    assert!(refused.contains(shares), "{refused}");
    // The same under a longer write that the profile does not qualify, which is no unit: the last piece
    // lies under both writes, one of them not qualified, so it has no image, leaves the pieces the reading
    // compares and is counted apart. The first write's other pieces are judged one by one.
    let (a3, b3) = (pieces_of(0x10, 3), pieces_of(0x20, 3));
    let two = [
        write(0, 0, &a3),
        completed(0, true),
        write(1, 0, &b3),
        write(2, 2 * UNIT, &last),
    ];
    assert_eq!(two[2]["qualified"], json!(false), "no unit of the profile");
    let image = [&b3[..PIECE], &a3[PIECE..2 * PIECE], &last[..]].concat();
    let (judged, failed) = read(&two, &image);
    let starts: Vec<u64> = judged.iter().map(|piece| piece.start).collect();
    assert_eq!(starts, [0, UNIT], "the shared piece is not compared");
    let alone = |piece: &Judged| !piece.whole && piece.later.len() == 1;
    assert!(judged.iter().all(alone), "{judged:?}");
    let stated = replay(&record(&two)).unwrap();
    assert_eq!(
        (stated.unjudged, stated.overlapped),
        (0, 1),
        "counted apart"
    );
    let shared: Vec<u64> = stated.touched().iter().map(|piece| piece.start).collect();
    assert_eq!(shared, [2 * UNIT], "read behind the compared pieces");
    assert_eq!(compared(&judged), (Vec::new(), vec![1]));
    assert_eq!(failed, None, "each piece reads as one of its writes'");
    for (what, held) in [
        ("the first later write's", &b3[2 * PIECE..]),
        ("the completed write's", &a3[2 * PIECE..]),
        ("a third image", &piece(0x44)[..]),
    ] {
        let image = [&image[..2 * PIECE], held].concat();
        let plan = replay(&record(&two)).unwrap().plan;
        let all = observed(&mut Stored::of(&image), &plan);
        let counts = (all.read, all.touched, all.failed, all.unread);
        assert_eq!(counts, (2, 1, None, None), "the shared piece holds {what}");
    }
    // The same piece with no completed write under it is counted the same way, and not as unjudged.
    let bare = [write(0, 0, &last), write(1, 0, &piece(0x34))];
    let stated = replay(&record(&bare)).unwrap();
    let counts = (stated.compared, stated.unjudged, stated.overlapped);
    assert_eq!(
        counts,
        (0, 0, 1),
        "two unresolved writes over a piece no write settled"
    );
    // The report states the count in a member of its own, beside the pieces it read, and the told line
    // counts it.
    let scratch = Scratch::new();
    tenured(scratch.path(), 1);
    started(scratch.path(), 2);
    std::fs::write(scratch.path().join(WRITES), record(&two)).unwrap();
    let (report, (ok, reason)) = read_back(scratch.path(), (0, &image[..]), None);
    let counts = (report.settled, report.observed.read, report.unjudged);
    assert_eq!((counts, report.overlapped), ((2, 2, 0), 1));
    assert_eq!((ok, reason.as_str()), WHOLE, "no trial, no failure");
    let line: Value = serde_json::from_str(report.line().trim_end()).unwrap();
    assert_eq!(line["overlapped"], json!(1));
    let told = "{overlapped} pieces under two unresolved writes, judged by nothing; \\";
    assert_eq!(include_str!("reading.rs").matches(told).count(), 1);

    let under = pieces_of(0x10, 2);
    let partly = [write(0, 0, &under), completed(0, true), write(1, 0, &b)];
    let other = pieces_of(0x50, 2);
    let rows = [
        (
            "as it stood, with any bytes behind",
            [&under[..], &other[..]].concat(),
            None,
        ),
        ("the later write whole", b.clone(), None),
        (
            "as it stood, with the later write's last pieces",
            [&under[..], &b[2 * PIECE..]].concat(),
            None,
        ),
        (
            "the later write's first pieces, other bytes behind",
            [&b[..2 * PIECE], &other[..]].concat(),
            Some((0, 0)),
        ),
    ];
    for (what, image, fails) in rows {
        let (judged, failed) = read(&partly, &image);
        let unsettled = judged
            .iter()
            .filter(|piece| piece.settled.is_none())
            .count();
        assert!(judged.iter().all(|piece| piece.whole), "{what}: {judged:?}");
        assert_eq!((judged.len(), unsettled), (4, 2), "{what}");
        assert_eq!(failed, fails, "{what}");
    }
    // A read that gives no whole piece is no read of it, also where no completed write stands under the
    // piece: the unit's third piece read short fails beside settled pieces that read as they stood.
    let (_, judged, _) = replayed(&record(&partly)).unwrap();
    for given in [0, PIECE - 1] {
        let mut short = Stored::of(&[&under[..], &other[..]].concat());
        short.short = Some((2 * UNIT, given));
        let cut = observed(&mut short, &judged);
        let failed = Failed {
            write: 1,
            start: 2 * UNIT,
            len: PIECE as u32,
            given: given as u32,
        };
        assert_eq!((cut.read, cut.failed), (4, Some(failed)), "{given} bytes");
    }
    let fresh = [write(0, 0, &a)];
    let (_, judged, unjudged) = replayed(&record(&fresh)).unwrap();
    assert_eq!((judged, unjudged), (Vec::new(), 4), "no piece to read");

    // A write that completes over one piece of an unresolved qualified write takes that piece out from under
    // the write. The write lands whole or not at all, and the reading tells which by all of its pieces
    // together, so with one replaced the record does not replay. Writes that complete over each remaining
    // piece of the write settle them again.
    let over = piece(0x66);
    let landed = [
        write(0, 0, &a),
        completed(0, true),
        write(1, 0, &b),
        write(2, 0, &over),
        completed(2, true),
    ];
    let refused = replayed(&record(&landed)).unwrap_err();
    let part = "a write over part of a qualified write that is not resolved";
    assert!(refused.contains(part), "{refused}");
    let rest = pieces_of(0x70, 3);
    let again = [&landed[..], &[write(3, UNIT, &rest), completed(3, true)]].concat();
    let (_, judged, unjudged) = replayed(&record(&again)).unwrap();
    let plain = judged.iter().all(|piece| piece.later.is_empty());
    assert!(judged.len() == 4 && plain && unjudged == 0, "{judged:?}");

    // A qualified write whose completion states a failure is unresolved as a write with no recorded terminal
    // is. Here it shares its piece with such a write, a qualified one of four pieces over settled pieces:
    // that write's unit cannot be judged whole, and the record does not replay. Judged one by one, the
    // write's other pieces would pass a torn unit: the second as the write's, the third and fourth as they
    // stood.
    let ended = [&landed[..4], &[completed(2, false)]].concat();
    let refused = replayed(&record(&ended)).unwrap_err();
    assert!(refused.contains(shares), "{refused}");

    // A longer write whose completion states a failure opens its pieces: the record says nothing of which of
    // its bytes the device holds, so each is read and judged by nothing, and counted as unjudged.
    let (long, torn) = (pieces_of(0x10, 8), pieces_of(0x20, 8));
    let opened = [
        write(0, 0, &long),
        completed(0, true),
        write(1, 0, &torn),
        completed(1, false),
    ];
    let (_, judged, unjudged) = replayed(&record(&opened)).unwrap();
    assert_eq!((judged, unjudged), (Vec::new(), 8), "a longer failed write");
}

/// The byte the medium holds in the payload area ahead of the cycle's first tenure.
const OLD: u8 = 0xa5;

/// The layout that the record of the fixture's volume states. The payload follows the layout's units, the
/// metadata prefix, which holds the root area, the activation record, the checkpoint slots and, behind the
/// slots, the delta region, where a mutation suffix goes.
fn recorded_layout(setup: &Setup) -> Layout {
    let shard = shard_record(setup);
    let (mut client, _) = crate::soak::gated_client(&setup.lock).unwrap();
    let volume = client
        .read::<VolumeRecord>(Key::Volume(shard.active))
        .unwrap();
    volume.value().layout
}

/// Where a piece lies by a volume's layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Region {
    /// The root slots and the activation record.
    Root,
    /// A checkpoint slot.
    Checkpoint,
    /// The delta region behind the slots, where a mutation suffix goes.
    Suffix,
    /// Behind the metadata prefix.
    Payload,
}

/// `region` is where the piece at byte `start` lies by `layout`.
fn region(layout: &Layout, start: u64) -> Region {
    let (units, slots) = ({ layout.units }, u64::from(layout.slots));
    let slotted = FIRST_SLOT_UNIT + slots * u64::from(layout.slot_units);
    match start / UNIT {
        unit if unit < FIRST_SLOT_UNIT => Region::Root,
        unit if unit < slotted => Region::Checkpoint,
        unit if unit < units => Region::Suffix,
        _ => Region::Payload,
    }
}

/// `interrupted` runs one cycle over the simulated disk as far as its interruption: a medium that reads other
/// than zero in the payload area, the cycle's first tenure recorded under an instant, filled and cut by
/// a kill, and the custody mark and the start record of a second start in a second boot. It returns the pieces
/// the tenure's record settles, with the tenure's adapter, whose reservations the next tenure finds standing.
///
/// The payload's first byte is the layout's: the owner sizes the layout from the rig's shape and the fill's
/// pattern ahead of its first write, the medium is seeded from the byte behind that layout's units, and the
/// layout the volume's record states behind the tenure is held to it. The fixture's witness counts the
/// payload pieces by the recorded layout; a piece of a checkpoint slot or of the delta region is none.
fn interrupted<'a>(setup: &Setup, rig: &mut Sim<'a>) -> (Vec<Judged>, Doubled) {
    let sized = sizing::sized(&widened(&shape()), counted(&acts()), &BOUNDS).unwrap();
    let payload = { sized.layout.units } * UNIT;
    rig.media.borrow_mut()[payload as usize..].fill(OLD);
    tenured(&setup.state, 1);
    let writes = Writes::begin(&setup.state, &header(1)).unwrap();
    let mut recording = Recording::new(Doubled::new(), writes);
    let first = killed(setup, rig, &mut recording, false);
    assert_eq!(first.tenured.open, Opened::Cold, "{:?}", first.tenured);
    assert!(!recording.latched(), "the record holds each line");
    restarted(&setup.state);
    let layout = recorded_layout(setup);
    assert_eq!(layout, sized.layout, "the layout the medium was seeded by");
    let record = std::fs::read(setup.state.join(WRITES)).unwrap();
    let (_, settled, _) = replayed(&record).unwrap();
    let payload = (settled.iter()).filter(|piece| region(&layout, piece.start) == Region::Payload);
    assert!(
        payload.count() > 8,
        "the fill's writes settle payload pieces"
    );
    (settled, recording.into_inner())
}

/// The interrupted fixture's witness is of payload pieces alone, by the layout the volume's record states. The
/// tenure's first publish names a checkpoint whose header unit lies in a slot of the metadata prefix and is
/// settled, and the record settles pieces of the slots and of the delta region beside the payload's: a bound
/// taken behind the root area and the activation record would count all three as payload. The three are
/// counted apart here, and the payload's count is the count of the pieces behind the layout's units.
#[test]
fn the_fill_witness_counts_only_pieces_beyond_the_recorded_metadata_prefix() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (pieces, _) = interrupted(&setup, &mut rig);
    let layout = recorded_layout(&setup);
    let behind_prefix = { layout.units } * UNIT;
    let named = shard_record(&setup)
        .checkpoint
        .expect("the fixture reached its first publish");
    let header = layout.prefix_unit(named.slot, 0).unwrap() * UNIT;
    assert!(
        header < behind_prefix,
        "the named header lies in the prefix"
    );
    let settled_at =
        |start: u64| (pieces.iter()).any(|piece| piece.start == start && piece.settled.is_some());
    assert!(
        settled_at(header),
        "the named checkpoint's header is settled"
    );
    assert_eq!(region(&layout, header), Region::Checkpoint);
    let placed = |place: Region| {
        let there = (pieces.iter()).filter(|piece| region(&layout, piece.start) == place);
        there.count()
    };
    let (checkpoint, suffix, payload) = (
        placed(Region::Checkpoint),
        placed(Region::Suffix),
        placed(Region::Payload),
    );
    assert!(
        checkpoint > 0 && payload > 8,
        "{checkpoint} {suffix} {payload}"
    );
    let behind_activation = (pieces.iter()).filter(|piece| piece.start >= FIRST_SLOT_UNIT * UNIT);
    assert_eq!(
        behind_activation.count(),
        checkpoint + suffix + payload,
        "the pieces behind the activation record are the slots', the delta region's and the payload's"
    );
    let beyond = (pieces.iter()).filter(|piece| piece.start >= behind_prefix);
    assert_eq!(
        beyond.count(),
        payload,
        "the payload's pieces lie behind the prefix"
    );
    assert_eq!(
        placed(Region::Root) + checkpoint + suffix + payload,
        pieces.len()
    );
}

/// A whole comparison can hold the device to one image. The capture of a checkpoint writes a unit again where
/// its read-back gave other bytes than it wrote, and the bytes of that second write are the first's. The
/// wrapper states both writes, and a record that ends in the second write's line has that write compared
/// whole, since the profile qualifies it, over a piece whose old and new digest are equal: the device as it
/// stood and the device with the second write landed both pass, a third image fails, and the comparison tells
/// the two apart by nothing. The replay lists such a write apart ([`alike`]). With a second write of other
/// bytes, laid at the driver's own surface as a control, the two images differ and the list is empty.
#[test]
fn a_whole_comparison_can_have_only_one_distinct_image_after_a_checkpoint_retry() {
    use crate::storage::checkpoint::{Checkpoint, PossiblyNamed, StagedCheckpoint};
    use crate::storage::device::BlockWrite;
    use crate::storage::{CommandTable, Crc32c, EngineBudget, Terminal};

    for same in [false, true] {
        let scratch = Scratch::new();
        let begun = Writes::begin(scratch.path(), &header(1)).unwrap();
        let writes = Rc::new(RefCell::new(begun));
        let (disk, control) = attached(config_for(7));
        let arena = arena_with(4, 4);
        let held = hold::HoldAt::new(disk, Rc::clone(&writes));
        let mut table = CommandTable::new(held, &arena, 4, &mut EngineBudget::unlimited())
            .unwrap_or_else(|(error, _)| panic!("{error:?}"));
        let ck = Checkpoint {
            shard: crate::storage::store_tests::shard(),
            session: crate::storage::checkpoint::tests::SESSION,
            capture: 1,
        };
        let layout = crate::storage::warm_sim::layout();
        let mut set = PossiblyNamed::new((ck.shard, ck.session), layout, None);
        let mut stage = StagedCheckpoint::new(
            (Crc32c::detect(), BlockWrite::Atomic),
            &mut set,
            (ck, &[]),
            &EngineBudget::unlimited(),
        )
        .unwrap();
        assert_eq!(stage.units().len(), 1);
        let slot = stage.slot();
        let at = layout.prefix_unit(slot, 0).unwrap() * UNIT;
        let range = DeviceRange::new(at, PIECE as u32).unwrap();
        let bytes = stage.units()[0].to_vec();
        let buffer = |image: &[u8]| {
            let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            buffer.bytes_mut()[..PIECE].copy_from_slice(image);
            buffer
        };
        let mut out = Vec::with_capacity(4);
        stage.wrote(0);
        assert!(table.submit_write(buffer(&bytes), range).is_ok());
        control.tick(64);
        table.poll(&mut out);
        assert!(matches!(out.pop(), Some(Terminal::Written { .. })));
        let log = || std::fs::read(scratch.path().join(WRITES)).unwrap();
        let after_write = log();
        let unit = arena.acquire(PoolKind::ReadResponse).unwrap();
        let read = table.submit_read(unit, range).unwrap();
        control.fault(read, DeviceFault::CorruptSuccess);
        control.tick(64);
        table.poll(&mut out);
        let Some(Terminal::Read { done, .. }) = out.pop() else {
            panic!("the read completed")
        };
        stage.read_back((slot, 0), (&done.bytes()[..PIECE]).try_into().unwrap());
        drop(done);
        assert!(!stage.unit_verified(0), "the read-back gave other bytes");
        assert_eq!(control.device(at as usize, PIECE), bytes);
        assert_eq!(after_write, log(), "the read-back left no line");
        // The capture's second write holds the unit's own bytes. The control's holds one other byte, which no
        // capture writes: it shows that the list follows the digests.
        let mut later = stage.units()[0].to_vec();
        if !same {
            later[0] ^= 1;
        }
        stage.wrote(0);
        let pending = table.submit_write(buffer(&later), range).unwrap();
        let prefix = log();
        let (_, judged, unjudged) = replayed(&prefix).unwrap();
        assert_eq!((judged.len(), unjudged), (1, 0));
        assert_eq!(compared(&judged), (vec![1], vec![]));
        let one_image = match same {
            true => vec![1],
            false => Vec::new(),
        };
        assert_eq!(alike(&judged), one_image, "{same}");
        let before = control.device(0, range.end() as usize);
        assert_eq!(&before[at as usize..], &bytes);
        control.execute(pending);
        let after = control.device(0, range.end() as usize);
        assert_eq!(&after[at as usize..], &later);
        assert_eq!(before == after, same);
        assert_eq!(prefix, log(), "a write the device took leaves no line");
        let piece = &judged[0];
        let old = &piece.settled.as_ref().unwrap().sha256;
        assert_eq!(old == &piece.later[0].sha256, same);
        for image in [&before, &after] {
            let seen = observed(&mut Stored::of(image), &judged);
            assert_eq!((seen.read, seen.failed, seen.unread), (1, None, None));
        }
        let mut third = after;
        third[range.end() as usize - 1] ^= 1;
        let failed = observed(&mut Stored::of(&third), &judged).failed;
        assert!(failed.is_some(), "a third image fails under either");
        control.post(pending);
        table.poll(&mut out);
        assert!(matches!(out.pop(), Some(Terminal::Written { token, .. }) if token == pending));
        let accepted = (
            control.accepted(Operation::Write),
            control.accepted(Operation::Read),
        );
        assert_eq!(accepted, (2, 1));
        assert!(!writes.borrow().latched());
        stage.abandon(&mut set);
    }
}

/// What the double of the kernel's node is, and what it does with its reads.
#[derive(Clone, Copy, PartialEq)]
enum Fault {
    None,
    /// The read of the unit at this byte is one byte short.
    Short(u64),
    /// Every read is refused, as a reservation conflict is.
    Refused,
    /// The node does not open.
    Absent,
    /// The opened file is no block device.
    Regular,
    /// The opened device has other numbers than the namespace's.
    Renumbered,
    /// Each read waits until the double is dropped.
    Held,
    /// The host's entry of the node's serial holds a blank ahead of the volume's serial: by the cell's reading
    /// of a device's identity, which takes off the field's line feed and trailing blanks alone, another serial.
    Blanked,
    /// The entry holds a tab behind the volume's serial: no blank, so another serial.
    Tabbed,
    /// The entry ends in two line feeds: the reading takes off one, so another serial.
    Doubled,
    /// The entry holds blanks behind the volume's serial, which the reading takes off: the volume's serial.
    Padded,
}

fn hosted(scratch: &Scratch) -> Host {
    hosted_at(scratch.path())
}

/// The host of a case whose scratch directory is `dir`: its entries stand under `dir`'s `host`.
fn hosted_at(dir: &Path) -> Host {
    let mappings = crate::bind::mappings_tests::sample(None);
    let root = dir.join("host");
    Host::rooted(&root, &mappings.instance, &mappings.boot)
}

/// What the kernel answers a direct read whose unit is not one aligned piece at a piece's offset: the node's
/// doubles refuse such a read as the node would.
fn direct_unit(into: &[u8], start: u64) -> io::Result<()> {
    let aligned = (into.len(), into.as_ptr().align_offset(PIECE)) == (PIECE, 0);
    match aligned && start.is_multiple_of(UNIT) {
        true => Ok(()),
        false => Err(io::Error::from_raw_os_error(libc::EINVAL)),
    }
}

/// The reading opens the kernel's node as the cell's own read of it does: the two openers hold the same open
/// and the same two members of the opened file, by their text, and the reading's refuses a link at the node's
/// name.
#[test]
fn the_reading_opens_the_kernel_s_node_as_the_cell_s_own_read_does() {
    let open = concat!(
        "        .read(true)\n",
        "        .custom_flags(libc::O_DIRECT | libc::O_NOFOLLOW | libc::O_NONBLOCK)\n",
        "        .open(path)",
    );
    let members = concat!(
        "        rdev: meta.rdev(),\n",
        "        block: meta.file_type().is_block_device(),\n",
    );
    let body = |source: &'static str, name: &str| {
        let opener = format!("fn {name}(path: &Path)");
        let body = &source[source.find(&opener).expect("the opener")..];
        &body[..body.find("\n}\n").unwrap()]
    };
    let cell = body(include_str!("../cell/measure.rs"), "node_opened");
    let own = body(include_str!("reading.rs"), "direct");
    for opener in [cell, own] {
        assert!(
            opener.contains(open) && opener.contains(members),
            "{opener}"
        );
    }
    let scratch = Scratch::new();
    let (target, link) = (scratch.path().join("target"), scratch.path().join("link"));
    std::fs::write(&target, [0; PIECE]).unwrap();
    std::os::unix::fs::symlink(&target, &link).unwrap();
    // The refusal is the one the open gives for a link at its last name, ahead of any open of the target.
    let refused = direct(&link).err().and_then(|error| error.raw_os_error());
    assert_eq!(refused, Some(libc::ELOOP), "a link at the node's name");
}

/// `prebind` is a start's reading through a double of the kernel's node over a copy of `medium`, with the
/// entries of `host` that name the node as the block device of the volume's serial.
fn prebind(host: &Host, medium: &[u8], fault: Fault) -> Prebind {
    prebind_asked(host, medium, fault).0
}

/// [`prebind`], with the start of each read the node's double was asked for, in the order of the asking.
fn prebind_asked(host: &Host, medium: &[u8], fault: Fault) -> (Prebind, Arc<Mutex<Vec<u64>>>) {
    let entry = host.sys().join("block").join(NODE);
    let device = host.sys().join("dev/block/259:1/device");
    // The other numbers a renumbered node gives name a device of the same serial, so that row is refused by
    // the numbers alone.
    let other = host.sys().join("dev/block/259:2/device");
    let blanked = format!(" {SERIAL}\n");
    let (tabbed, doubled) = (format!("{SERIAL}\t\n"), format!("{SERIAL}\n\n"));
    let padded = format!("{SERIAL}   \n");
    let own = match fault {
        Fault::Blanked => blanked.as_str(),
        Fault::Tabbed => tabbed.as_str(),
        Fault::Doubled => doubled.as_str(),
        Fault::Padded => padded.as_str(),
        _ => SERIAL,
    };
    let named = [
        (&entry, "dev", "259:1\n"),
        (&device, "serial", own),
        (&other, "serial", SERIAL),
    ];
    for (dir, name, text) in named {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
    }
    let medium = Arc::new(medium.to_vec());
    let holds = Mutex::new(Vec::new());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let starts = Arc::clone(&asked);
    let (entering, entered) = mpsc::channel::<()>();
    let open: Open = Arc::new(move |path: &Path| {
        assert!(path.ends_with(NODE), "{path:?}");
        if fault == Fault::Absent {
            return Err(io::ErrorKind::NotFound.into());
        }
        let medium = Arc::clone(&medium);
        let starts = Arc::clone(&starts);
        let entering = entering.clone();
        let (hold, held) = mpsc::channel::<()>();
        holds.lock().unwrap().push(hold);
        Ok(Found {
            rdev: libc::makedev(259, 1 + u32::from(fault == Fault::Renumbered)),
            block: fault != Fault::Regular,
            read: Box::new(move |into, start| {
                starts.lock().unwrap().push(start);
                direct_unit(into, start)?;
                if fault == Fault::Held {
                    // The start's wait ends behind this word, so the thread stands inside its read then.
                    let _ = entering.send(());
                    let _ = held.recv();
                }
                if matches!(fault, Fault::Refused | Fault::Held) {
                    return Err(io::Error::from_raw_os_error(libc::EBADE));
                }
                let from = start as usize;
                into.copy_from_slice(&medium[from..from + into.len()]);
                Ok(into.len() - usize::from(fault == Fault::Short(start)))
            }),
        })
    });
    let bound = match fault {
        Fault::Held => Duration::from_millis(80),
        _ => Duration::from_secs(60),
    };
    // A held read's start waits by no clock: the first part of its wait ends, with no answer, once the
    // reading's thread stands inside its read, and the second at once. So the thread holds its admission
    // at the end of the wait however late it was scheduled. A thread that never enters its read fails
    // the case at the watch's end.
    let (entered, first) = (Mutex::new(entered), AtomicBool::new(true));
    let held: Wait = Arc::new(move |_, _| {
        if first.swap(false, Ordering::SeqCst) {
            let watch = Duration::from_secs(20);
            let inside = entered.lock().unwrap().recv_timeout(watch);
            inside.expect("the reading's thread enters its read");
        }
        None
    });
    let wait = match fault {
        Fault::Held => held,
        _ => Arc::new(timed),
    };
    let prebind = Prebind {
        run: RUN.to_owned(),
        cycle: CYCLE,
        namespace: NODE.to_owned(),
        bytes: u64::MAX,
        bound,
        open,
        wait,
    };
    (prebind, asked)
}

/// The reading holds its reads through the kernel's node, and the lines of the record it replays, to the
/// bytes the exercise's words admit. The node by itself gives a read of a piece only where the piece ends
/// inside the cap, and asks its file for no other: the rows keep the starts the file was asked, and a piece
/// at a start other than 0 that ends past the cap is asked of nothing, so a guard behind the file's read
/// would show. A record with a line past the cap is none the wrapper stated, and does not replay for the
/// reading: a completed write there, a read there, and a write with no terminal that crosses the cap, which
/// would excuse a lost completed write under it inside the cap. The report states the line, the node is
/// asked for nothing, and the fact is `check:reading`. Under a cap that holds the same lines the record is
/// read.
#[test]
fn a_read_or_a_record_s_line_past_the_exercise_s_bytes_is_refused_and_asks_the_node_for_nothing() {
    let scratch = Scratch::new();
    let (host, state) = (hosted(&scratch), scratch.path().join("state"));
    state_dir(&state);
    let bytes = pieces_of(0x30, 3);
    let (fixture, asked) = prebind_asked(&host, &bytes, Fault::None);
    let issued = || std::mem::take(&mut *asked.lock().unwrap());
    let mut unit = Box::new([0_u8; PIECE]);
    let rows = [
        ("the first of two pieces", 2 * UNIT, 0, true),
        ("the second, to the cap's last byte", 2 * UNIT, UNIT, true),
        ("a piece behind the cap", 2 * UNIT, 2 * UNIT, false),
        ("the second piece under a cap of one", UNIT, UNIT, false),
        (
            "a piece that ends one byte past the cap",
            2 * UNIT - 1,
            UNIT,
            false,
        ),
        (
            "a piece whose end does not fit",
            u64::MAX,
            u64::MAX - UNIT + 1,
            false,
        ),
    ];
    for (what, cap, start, inside) in rows {
        let opened = node(&host, NODE, (SERIAL, cap), Arc::clone(&fixture.open));
        let mut opened = opened.unwrap_or_else(|why| panic!("{what}: {why}"));
        let given = opened.read(start, &mut unit);
        assert_eq!(given.is_ok(), inside, "{what}: {given:?}");
        let expected = match inside {
            true => vec![start],
            false => Vec::new(),
        };
        assert_eq!(issued(), expected, "{what}: the starts the file was asked");
        match given {
            Ok(given) => {
                let held = &bytes[start as usize..][..PIECE];
                assert_eq!((given, &unit[..]), (PIECE, held), "{what}");
            }
            Err(why) => assert!(why.contains("past the"), "{what}: {why}"),
        }
    }
    tenured(&state, 1);
    started(&state, 2);
    let inside = [
        write(0, 0, &bytes[..PIECE]),
        completed(0, true),
        write(1, UNIT, &bytes[PIECE..2 * PIECE]),
        completed(1, true),
    ];
    let crossing = write(2, UNIT, &pieces_of(0x40, 2));
    assert_eq!(
        crossing["qualified"],
        json!(false),
        "no unit of the profile"
    );
    let rows = [
        (
            "a completed write past the bytes",
            vec![write(2, 2 * UNIT, &bytes[2 * PIECE..]), completed(2, true)],
            "line 7 of cell-writes states the byte 12288",
        ),
        (
            "a write with no terminal that crosses the cap",
            vec![crossing],
            "line 7 of cell-writes states the byte 12288",
        ),
        (
            "a read past the bytes",
            vec![json!({ "read": { "start": 0, "len": 3 * UNIT } })],
            "line 7 of cell-writes states the byte 12288",
        ),
    ];
    // The medium holds other bytes than the completed write's at the second piece: a lost completed write.
    let lost = [&bytes[..PIECE], &piece(0xee)[..], &bytes[2 * PIECE..]].concat();
    for (what, past, line) in rows {
        let lines = [&inside[..], &past[..]].concat();
        std::fs::write(state.join(WRITES), record(&lines)).unwrap();
        let (fixture, asked) = prebind_asked(&host, &lost, Fault::None);
        let capped = Prebind {
            bytes: 2 * UNIT,
            ..fixture
        };
        let refused = read_free(&capped, &host, &state, SERIAL);
        assert_eq!(refused, None, "{what}: the reading under the narrow cap");
        let report = standing(&state).unwrap().expect("the start's report");
        let why = report.observed.unread.clone().unwrap_or_default();
        assert!(
            why.contains(line) && why.contains("past the 8192 bytes of the exercise"),
            "{what}: {report:?}"
        );
        assert_eq!((report.writer, report.observed.read), (None, 0), "{what}");
        assert_eq!(*asked.lock().unwrap(), Vec::<u64>::new(), "{what}");
        let declared = replay(&record(&lines)).unwrap().compared as u64;
        let fact = report.fact(&start(2), Some((1, declared)));
        assert_eq!(fact, Some(UNREAD), "{what}");
        // Under a cap that holds the line the record replays, and the lost write is read as it is.
        let (fixture, asked) = prebind_asked(&host, &lost, Fault::None);
        let wider = Prebind {
            bytes: 3 * UNIT,
            ..fixture
        };
        let refused = read_free(&wider, &host, &state, SERIAL);
        assert_eq!(refused, None, "{what}: the reading under the wider cap");
        let report = standing(&state).unwrap().expect("the start's report");
        assert_eq!(report.writer, Some(1), "{what}: {report:?}");
        assert_eq!(asked.lock().unwrap()[..2], [0, UNIT], "{what}");
    }
    // The cap is a whole count of pieces: the cell's reader of the variable, through which every start
    // admits its bytes and the start's kind reads the cap, refuses a count that is no multiple of 4096.
    for (bytes, taken) in [
        ("8192", true),
        ("8191", false),
        ("4095", false),
        ("0", false),
    ] {
        let var = |name: &str| (name == "KESTRIKE_CELL_BYTES").then(|| OsString::from(bytes));
        let read = super::super::cell::inputs::Reader(&var).bytes();
        assert_eq!(read.is_ok(), taken, "{bytes}: {read:?}");
    }
}

/// A write-combining manifest a bind step admits, read from a file of the case's own.
fn manifest(scratch: &Scratch) -> Manifest {
    let text = format!(
        "kernel=6.1.0-wc\nconfig_sha256={}\npatch=distribution-unpatched\n\
         module=vfio_pci:/lib/modules/6.1.0-wc/extra/vfio-pci.ko:{}:4C1D2E3F4A5B6C7D8E9F0A1\n",
        "aa".repeat(32),
        "bb".repeat(32)
    );
    let path = scratch.path().join("wc");
    std::fs::write(&path, text).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    manifest_of(scratch.path())
}

/// The manifest that [`manifest`] wrote in the scratch directory `dir`, read again.
fn manifest_of(dir: &Path) -> Manifest {
    let path = dir.join("wc");
    let owner = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(&path).unwrap());
    Manifest::read(&path, owner).unwrap()
}

/// `bound` runs the bind step of a start that found the cycle's record of the start 1: the reading through
/// `prebind`, where one is given, then the binder's own bind. It returns that bind's refusal: a host under a
/// scratch root binds nothing. A refusal that names the state directory's admission is waited out
/// ([`unbound_free`]).
fn bound(setup: &Setup, scratch: &Scratch, host: &Host, prebind: Option<Prebind>) -> Unbound {
    let binder = Binder::new(host.clone(), setup.state.clone());
    let cased = Worded(
        Cased(binder, Given::default()),
        Armed::Later(HELD, 1),
        prebind,
        super::clock::Provider::Scripted,
    );
    unbound_free(&cased, &manifest(scratch))
}

/// `read_free` makes the reading of `prebind` over `state` behind an earlier reading or bind step of the
/// same directory, whose admission can still be held: by the earlier reading's thread, until it has let its
/// node go, and for a moment behind the release, by a child that another thread of the test's process
/// forked while the admission's file stood open, until that child's exec. A reading that finds the
/// admission held is refused with no report written. The case waits that refusal out, for twenty seconds
/// at most, and returns what the reading it then made returned: a caller holds the return, so a wait that
/// ran out fails its case at the bound with the admission's denial named, and passes on no report that an
/// earlier reading left. The wait is for a held admission alone ([`contended`]): a denial that states an
/// exclusion that cannot be established is returned at once.
#[must_use = "a wait that ran out returns the admission's denial, and the report that stands is an earlier reading's"]
fn read_free(prebind: &Prebind, host: &Host, state: &Path, serial: &str) -> Option<String> {
    let until = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let refused = prebind.read(host, state, serial);
        let held = refused.as_deref().is_some_and(contended);
        if !held || std::time::Instant::now() >= until {
            return refused;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether `why` is the denial of [`reading::Admission::taken`] for an admission another holder has: the
/// lock's name, which every denial of the take carries, with the words of a held lock. The take's other
/// denials state an exclusion that cannot be established, which no wait lifts.
fn contended(why: &str) -> bool {
    why.contains(ADMISSION) && why.contains(CONTENDED)
}

/// `unbound_free` runs the bind step of `step`, the owner object of a gated start of any kind, behind an
/// earlier reading or bind step of the same state directory and returns its refusal: a host under a scratch
/// root binds nothing. A bind step that finds the directory's admission held, as [`read_free`] says it can
/// be, makes no reading and does not enter the binder. The case waits that refusal out, for twenty seconds
/// at most, and waits out no other denial of the admission ([`contended`]).
fn unbound_free<S: Steps + ?Sized>(step: &S, manifest: &Manifest) -> Unbound {
    let until = std::time::Instant::now() + Duration::from_secs(20);
    loop {
        let bound = Steps::bind(step, SERIAL, manifest, false);
        let unbound = bound.expect_err("a scratch host binds nothing");
        if !contended(&unbound.why) || std::time::Instant::now() >= until {
            return unbound;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The whole report of the start 2 by `road` over the record that stands in `dir`, which settles `settled`.
fn whole_of(dir: &Path, settled: &[Judged], road: Road) -> Report {
    let count = settled.len() as u64;
    let record = std::fs::read(dir.join(WRITES)).unwrap();
    let stated = replay(&record).unwrap();
    let touched = stated.touched().len() as u64;
    let (whole, by_piece) = compared(settled);
    Report {
        by: start(2),
        started: launched(dir, 2),
        road,
        writer: Some(1),
        writes: Some(sha256_of(&record)),
        due: count + touched,
        settled: count,
        unjudged: stated.unjudged,
        overlapped: stated.overlapped,
        whole,
        by_piece,
        same: alike(settled),
        profiles: stated.profiles,
        trip: reading::Lodged::Absent,
        held: None,
        observed: Observed {
            read: count,
            touched,
            neither: 0,
            failed: None,
            unread: None,
            seen: Vec::new(),
        },
    }
}

/// Behind a tenure a kill cut, over a medium that reads other than zero, the next start reads every settled
/// piece back through the kernel's node ahead of its bind, whose outcome the reading leaves as it is, and its
/// owner runs unrecorded and owes no reading. The gated check then passes the verdict of the cell's judgment
/// over the second tenure: one `RESULT` line of the cell's six members with `ok` true, the `CLOCK` line and
/// the report as one `READING` line. The check passes a cycle only where a unit was held and reads as its
/// hold requires, and this tenure ran with no hold armed. So the case plants a kept hold behind the kill,
/// its line and its trip record, at a piece inside the exercise's bytes that no write of the tenure named,
/// and makes the start's reading again, under the cap the tenure's driver stood under. The planted hold
/// stands for a kept one and is none the wrapper reached: the case of the nine states
/// ([`each_state_holds_its_write_behind_its_trip_record_and_reads_as_its_hold_requires`]) holds those.
#[test]
fn behind_a_killed_tenure_the_next_start_reads_each_settled_piece_back_and_check_passes() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (settled, mut doubled) = interrupted(&setup, &mut rig);
    let scratch = Scratch::new();
    let host = hosted(&scratch);
    let medium = rig.media.borrow().clone();
    let unread = bound(&setup, &scratch, &host, None);
    assert_eq!(standing(&setup.state), Ok(None), "no reading, no report");
    // The node's reads end inside the bytes the tenure's driver stood under, as a start's do.
    let capped = || Prebind {
        bytes: rig.bytes,
        ..prebind(&host, &medium, Fault::None)
    };
    assert_eq!(bound(&setup, &scratch, &host, Some(capped())), unread);
    let report = standing(&setup.state).unwrap().expect("the start's report");
    assert_eq!(
        lined(&report),
        whole_of(&setup.state, &settled, Road::Kernel)
    );
    let kept = report.observed.seen.len() as u64;
    assert_eq!(
        kept, report.due,
        "a read kept for each piece the record has the reading read"
    );
    // The report repeats what the recorded tenure's attach lines state of the profile: the simulated disk's.
    let simulated = json!({
        "sector": 512, "unit": 8, "granularity": 1, "boundary": null, "vendor_boundary": null,
        "stripe": 0,
    });
    let attaches = report.profiles.len();
    assert!(attaches > 0, "a line behind each attach");
    assert_eq!(report.profiles, vec![simulated; attaches]);
    let source = include_str!("commands.rs");
    let worded_bind = &source[source
        .find("\nimpl<B: Cast> Steps for Worded<B> {")
        .unwrap()..];
    let bind = &worded_bind[worded_bind.find("\n    fn bind(\n").unwrap()..];
    let bind = &bind[..bind.find("\n    }\n").unwrap()];
    let admission = bind.find("self.0.admission()?").expect("the admission");
    let read = bind.find("ahead.read_under(").expect("the reading");
    let driver = (bind.find(".bind_under(&admission")).expect("the binder's bind");
    assert!(
        admission < read && read < driver,
        "the admission stands ahead of the reading, and the reading ahead of the bind: {bind}"
    );
    let arming = recorded(&base(&setup.state), 2, Armed::Later(HELD, 1)).unwrap();
    assert!(matches!(arming, Arming::Plain), "nothing is left to read");
    // The tenure ran with no hold armed. A kept hold is planted behind the kill to stand for one: its line
    // and its trip record, at the last piece inside the exercise's bytes, which no write of the tenure
    // named and which reads as it stood. The start's reading is made again beside the trip record.
    let planted = rig.bytes - UNIT;
    let record = std::fs::read(setup.state.join(WRITES)).unwrap();
    let named = replay(&record).unwrap().plan;
    let untouched = named.iter().all(|piece| piece.start != planted);
    assert!(untouched, "no write of the tenure names the planted piece");
    // The planted hold is a segment's, the tenure's first payload write: the regions planted with it
    // begin the payload at the planted piece, so each write the tenure completed is one ahead of it.
    armed_beside(&setup.state, (FILL, planted));
    kept_beside(&setup.state, &medium, planted);
    assert_eq!(bound(&setup, &scratch, &host, Some(capped())), unread);
    let report = standing(&setup.state).unwrap().expect("the start's report");
    let read = (report.held.map(|unit| unit.whole), report.observed.unread);
    assert_eq!(read, (Some("old"), None), "the planted unit, as it stood");
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let dir = setup.state.clone();
    let (second, judged) = served(&setup, &mut rig, &mut doubled, |call, open| {
        judge(&dir, call, open, (Event::Plain, Arm::Event))
    });
    assert_ne!(second.open, Opened::Refused, "{second:?}");
    let (cell, _) = judged.unwrap();
    assert_eq!(cell["ok"], true, "the cell's verdict: {cell}");
    let (result, tags) = checked(&dir, None, &cell);
    let reason = cell["reason_code"].as_str().unwrap();
    assert_eq!(verdict(&result), (true, reason));
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
}

/// `filled_afresh` adds one more completed payload write to the interrupted tenure's record and medium, on the
/// first two units of the payload that no write of the record settled, and returns the pieces the record then
/// settles. The tenure's own last fills take units that earlier removals gave back, so a record cut behind one of
/// their lines still compares those units under the earlier write.
fn filled_afresh(setup: &Setup, rig: &mut Sim<'_>, settled: &[Judged]) -> Vec<Judged> {
    let path = setup.state.join(WRITES);
    let mut text = std::fs::read_to_string(&path).unwrap();
    let lines: Vec<Value> = (text.lines())
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let number = lines.iter().filter_map(|line| line["write"].as_u64()).max();
    let number = number.expect("the tenure's writes") + 1;
    let two_units = |line: &&Value| line["len"] == 2 * PIECE && line["write"].is_u64();
    let mut line = (lines.iter().rfind(two_units))
        .expect("a write of two units")
        .clone();
    let len = 2 * PIECE as u64;
    let payload = ({ recorded_layout(setup).units } * UNIT).next_multiple_of(len);
    let taken = |start: u64| {
        (settled.iter()).any(|piece| piece.start < start + len && start < piece.start + UNIT)
    };
    let start = (payload..rig.bytes)
        .step_by(len as usize)
        .find(|start| !taken(*start))
        .expect("two units that no write settled");
    let bytes = [piece(0x5c), piece(0x5d)].concat();
    let stated = write(number, start, &bytes);
    for field in ["write", "start", "sha256"] {
        line[field] = stated[field].clone();
    }
    text.push_str(&format!("{line}\n{}\n", completed(number, true)));
    std::fs::write(&path, &text).unwrap();
    rig.media.borrow_mut()[start as usize..][..bytes.len()].copy_from_slice(&bytes);
    replayed(text.as_bytes()).unwrap().1
}

/// The control of the completed writes: with one completed write's old bytes put back on the medium, the
/// reading names that write's first lost piece and the check reads `check:completed-write`. A short read of
/// a piece the medium holds reads the same. A write that a cut behind its line left open is not judged: with
/// the record cut behind that write's line, the reading passes over the same lost bytes.
#[test]
fn a_planted_lost_completed_write_and_a_short_read_each_read_check_completed_write() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (settled, _) = interrupted(&setup, &mut rig);
    let settled = filled_afresh(&setup, &mut rig, &settled);
    let (scratch, dir) = (Scratch::new(), setup.state.as_path());
    let host = hosted(&scratch);
    let wrote = |piece: &Judged| piece.settled.as_ref().map(|settled| settled.write);
    let last = settled.iter().filter_map(wrote).max().unwrap();
    let lost: Vec<&Settled> = (settled.iter())
        .filter_map(|piece| piece.settled.as_ref())
        .filter(|piece| piece.write == last)
        .collect();
    let first = lost[0];
    let layout = recorded_layout(&setup);
    let payload = (lost.iter()).all(|piece| region(&layout, piece.start) == Region::Payload);
    assert!(payload, "a payload write, by the recorded layout: {lost:?}");
    let held = rig.media.borrow().clone();
    let mut planted = held.clone();
    for piece in &lost {
        planted[piece.start as usize..][..piece.len as usize].fill(OLD);
    }
    assert_ne!(planted, held, "the write's bytes are other than the old");
    let failed = |given: u32| {
        Some(Failed {
            write: first.write,
            start: first.start,
            len: first.len,
            given,
        })
    };
    let declared = Some((1, settled.len() as u64));
    let short = Fault::Short(first.start);
    let rows = [
        ("a lost write", &planted, Fault::None, first.len),
        ("a short read", &held, short, first.len - 1),
    ];
    for (what, medium, fault, given) in rows {
        bound(&setup, &scratch, &host, Some(prebind(&host, medium, fault)));
        let report = standing(dir).unwrap().expect("the start's report");
        let observed = &report.observed;
        assert_eq!(observed.failed, failed(given), "{what}");
        assert_eq!(
            (observed.read, &observed.unread),
            (settled.len() as u64, &None)
        );
        let (result, _) = checked(dir, None, &passing_cell());
        assert_eq!(verdict(&result), (false, "check:completed-write"), "{what}");
        assert_eq!(report.fact(&start(2), declared), Some(UNSTORED), "{what}");
        let arming = recorded(&base(dir), 2, Armed::Later(HELD, 1)).unwrap();
        assert!(
            matches!(arming, Arming::Plain),
            "{what}: a failed piece is read"
        );
        // The report's line alone is replaced by one that states a whole reading, consistent with itself
        // and with the record, and the reads the reading kept are left as they stand. The check compares
        // those reads with its own replay again and reads the lost write, whatever the line states.
        let passing = Report {
            observed: Observed {
                failed: None,
                ..report.observed.clone()
            },
            ..report.clone()
        };
        assert_eq!(
            passing.fact(&start(2), declared),
            None,
            "{what}: by its line"
        );
        state::publish(dir, READING, passing.filed().as_bytes()).unwrap();
        assert_eq!(
            standing(dir),
            Ok(Some(passing)),
            "{what}: as it was rewritten"
        );
        let (result, _) = checked(dir, None, &passing_cell());
        assert_eq!(
            verdict(&result),
            (false, "check:completed-write"),
            "{what}: a passing line over the reads of a lost write"
        );
        // The same line with no read kept behind it, and with the reads of the other pieces alone: no
        // report, and a reading that does not stand.
        state::publish(dir, READING, lined(&report).filed().as_bytes()).unwrap();
        let (result, _) = checked(dir, None, &passing_cell());
        assert_eq!(verdict(&result), (false, UNREAD), "{what}: no read kept");
    }
    let text = std::fs::read_to_string(dir.join(WRITES)).unwrap();
    let line = (text.split_inclusive('\n'))
        .filter(|line| line.starts_with("{\"attach\":"))
        .find(|line| line.contains(&format!("\"write\":{last}}}")))
        .expect("the lost write's line");
    let cut = text.find(line).unwrap() + line.len();
    std::fs::write(dir.join(WRITES), &text[..cut]).unwrap();
    let (_, open, _) = replayed(&text.as_bytes()[..cut]).unwrap();
    assert!(open.len() < settled.len() && open.iter().all(|piece| wrote(piece) < Some(last)));
    bound(
        &setup,
        &scratch,
        &host,
        Some(prebind(&host, &planted, Fault::None)),
    );
    let stands = standing(dir).unwrap().expect("the start's report");
    assert_eq!(lined(&stands), whole_of(dir, &open, Road::Kernel));
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), WHOLE, "an open write is not judged");
}

/// The first road's refusals: a node that does not open, is no block device, has other numbers or another
/// serial than the volume's, refuses its reads or gives no answer inside the bound leaves a report that states
/// the reason with no piece read. Each reads `check:reading` and leaves the reading owed to the start's owner.
/// A piece that ends past the bytes the exercise's words admit gets no read through the node.
/// A start whose own record does not stand writes no report, a report that another start of the same ordinal
/// left owes nothing, and a whole reading owes nothing.
#[test]
fn a_node_that_is_not_the_volume_s_or_gives_no_read_leaves_the_reading_unread_and_owed() {
    let scratch = Scratch::new();
    let (host, state) = (hosted(&scratch), scratch.path().join("state"));
    state_dir(&state);
    let bytes = piece(3);
    let lines = [write(0, 0, &bytes), completed(0, true)];
    std::fs::write(state.join(WRITES), record(&lines)).unwrap();
    prebind(&host, &bytes, Fault::None).read(&host, &state, SERIAL);
    assert_eq!(standing(&state), Ok(None), "no start record, no reader");
    tenured(&state, 1);
    started(&state, 2);
    let numbered = "no block device of the namespace's numbers and the volume's serial";
    let rows = [
        (
            "a node that does not open",
            Fault::Absent,
            SERIAL,
            "does not open: NotFound",
        ),
        ("a regular file", Fault::Regular, SERIAL, numbered),
        ("other numbers", Fault::Renumbered, SERIAL, numbered),
        ("another serial", Fault::None, "vol-of-another", numbered),
        ("a serial behind a blank", Fault::Blanked, SERIAL, numbered),
        ("a serial ahead of a tab", Fault::Tabbed, SERIAL, numbered),
        (
            "a serial ahead of two line feeds",
            Fault::Doubled,
            SERIAL,
            numbered,
        ),
        (
            "a refused read",
            Fault::Refused,
            SERIAL,
            "the piece at byte 0: Uncategorized errno",
        ),
        (
            "a read that gives no answer",
            Fault::Held,
            SERIAL,
            "gave no answer inside 70 ms",
        ),
    ];
    let owes = || {
        matches!(
            recorded(&base(&state), 2, Armed::Later(HELD, 1)),
            Ok(Arming::Owed(_))
        )
    };
    // Each row's reading stands behind an earlier reading of the directory and waits a held admission out.
    // A reading returns no refusal but the last row's, whose thread stands inside its read at the end of
    // the start's wait and still holds its admission to the node: no row returns the directory's denial,
    // behind which no report is written and the report that stands is the row's before.
    for (what, fault, serial, why) in rows {
        let refused = read_free(&prebind(&host, &bytes, fault), &host, &state, serial);
        let own = |why: &String| why.contains("still holds its admission") && !contended(why);
        match fault {
            Fault::Held => assert!(refused.as_ref().is_some_and(own), "{what}: {refused:?}"),
            _ => assert_eq!(refused, None, "{what}"),
        }
        let report = standing(&state).unwrap().expect("the start's report");
        let read = (report.road, report.settled, report.observed.read);
        assert_eq!(read, (Road::Kernel, 1, 0), "{what}");
        assert_eq!(report.observed.failed, None, "{what}");
        let stated = report.observed.unread.as_deref().expect("the reason");
        assert!(stated.contains(why), "{what}: {stated}");
        assert_eq!(report.fact(&start(2), Some((1, 1))), Some(UNREAD), "{what}");
        assert!(owes(), "{what}");
    }
    // The exercise's commands touch the device inside the bytes its words admit, and so does the reading. A
    // record whose lines lie inside them is read whole. One byte fewer, and the write's line states a byte
    // past them: it is none the wrapper stated, the record does not replay for the reading, and the node is
    // asked for nothing. The last row's thread stood inside a read until its double went, and it holds the
    // state directory's admission until it has let the node go: the next reading waits that refusal out.
    for (cap, read) in [(UNIT, 1), (UNIT - 1, 0)] {
        let capped = Prebind {
            bytes: cap,
            ..prebind(&host, &bytes, Fault::None)
        };
        let refused = read_free(&capped, &host, &state, SERIAL);
        assert_eq!(refused, None, "{cap}");
        let report = standing(&state).unwrap().expect("the start's report");
        assert_eq!(report.observed.read, read, "{cap}");
        let why = report.observed.unread.as_deref();
        let past = "states the byte 4096, past the 4095 bytes of the exercise";
        let past = why.is_some_and(|why| why.contains(past));
        assert_eq!(past, read == 0, "{cap}: {why:?}");
        assert_eq!(report.writer.is_some(), read == 1, "{cap}");
    }
    // The last row's report states no record: its own did not replay. It owes no second road, which would
    // be held to no record.
    assert!(!owes(), "a report that states no record");
    // A refused read's report is the start 2's own, with its record stated and its pieces unread. A start of
    // the same ordinal whose record states another clock reading is another start: the report owes it nothing.
    let refused = read_free(
        &prebind(&host, &bytes, Fault::Refused),
        &host,
        &state,
        SERIAL,
    );
    assert_eq!(refused, None, "the reading of a refused read");
    let another = start_record(&base(&state), 2, SECOND_BOOT, (2, None, None), true);
    state::publish(&state, &record_name("start", 2), another.as_bytes()).unwrap();
    assert!(!owes(), "a report another start of the same ordinal left");
    started(&state, 2);
    assert!(owes(), "the report of the start whose record stands");
    let refused = read_free(&prebind(&host, &bytes, Fault::None), &host, &state, SERIAL);
    assert_eq!(refused, None, "the whole reading");
    let whole = standing(&state).unwrap().expect("the start's report");
    assert_eq!(whole.fact(&start(2), Some((1, 1))), None);
    assert!(!owes(), "a whole reading owes nothing");
    // Blanks behind the serial are the field's padding, which the cell's reading of an identity takes off:
    // the node is the volume's, and the reading is whole.
    let refused = read_free(
        &prebind(&host, &bytes, Fault::Padded),
        &host,
        &state,
        SERIAL,
    );
    assert_eq!(refused, None, "the reading behind a padded serial");
    let padded = standing(&state).unwrap().expect("the start's report");
    assert_eq!(padded.fact(&start(2), Some((1, 1))), None, "{padded:?}");
}

/// What the node's double does with the read of the second of its three pieces, and how the start's wait ends.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Second {
    /// The read is refused.
    Refused,
    /// The read stays outstanding until the case lets it go, past both parts of the start's wait.
    Outstanding,
    /// The read is under way when the start's wait for the reads ends, and returns behind the stop, inside the
    /// part of the wait that is the thread's: a reading that is slow but moving.
    Slow,
    /// Every read is given whole, and the start's wait for the reads ends with no answer once they have ended.
    Late,
}

/// What a case holds of a node's double: the sender that lets the outstanding read go, the receiver that reads
/// as disconnected once the reading's thread has ended its reads and let the node go, and the starts of the
/// reads the node was asked for.
struct Asked {
    release: mpsc::Sender<()>,
    ended: mpsc::Receiver<()>,
    starts: Arc<Mutex<Vec<u64>>>,
}

/// `three_pieces` is a start's reading of three pieces through a double of the kernel's node over `medium`,
/// whose read of the second piece does as `second` says. For an outstanding and for a slow read the start's
/// wait is a seam of the case: its first part ends, with no answer, once the reads have observed the first
/// piece and the second read is under way. Behind the stop an outstanding read stays as it is, so the wait's
/// second part ends with no answer too, and that read, let go by the case, reads whole; a slow read is let go
/// there, reads whole, and the wait's second part takes the thread's answer. For a late answer the wait's
/// first part ends, with no answer, once the reading's thread has let the node go, which stands behind its
/// last observation and ahead of its answer, and the second part takes that answer.
fn three_pieces(host: &Host, medium: &[u8], second: Second) -> (Prebind, Asked) {
    let (reached, outstanding) = mpsc::channel::<()>();
    let (release, released) = mpsc::channel::<()>();
    let (reading, ended) = mpsc::channel::<()>();
    let (going, gone) = mpsc::channel::<()>();
    let starts = Arc::new(Mutex::new(Vec::new()));
    let (medium, asked) = (Arc::new(medium.to_vec()), Arc::clone(&starts));
    let held = Mutex::new(Some((reached, released, reading, going)));
    let open: Open = Arc::new(move |_: &Path| {
        let (medium, asked) = (Arc::clone(&medium), Arc::clone(&asked));
        let (reached, released, reading, going) = held.lock().unwrap().take().expect("one open");
        Ok(Found {
            rdev: libc::makedev(259, 1),
            block: true,
            read: Box::new(move |into, start| {
                // The reader holds these senders until the node is let go, behind the last read.
                let _held_until_the_node_goes = (&reading, &going);
                asked.lock().unwrap().push(start);
                direct_unit(into, start)?;
                if start == UNIT && second == Second::Refused {
                    return Err(io::Error::from_raw_os_error(libc::EBADE));
                }
                if start == UNIT && matches!(second, Second::Outstanding | Second::Slow) {
                    reached.send(()).unwrap();
                    let _ = released.recv();
                }
                let from = start as usize;
                into.copy_from_slice(&medium[from..from + into.len()]);
                Ok(into.len())
            }),
        })
    });
    let (outstanding, gone) = (Mutex::new(outstanding), Mutex::new(gone));
    // The wait's seam is called once for the node's reads and, behind a wait that ended with no answer, once
    // more for the thread's answer behind the stop.
    let first = std::sync::atomic::AtomicBool::new(true);
    let reads = move || first.swap(false, std::sync::atomic::Ordering::SeqCst);
    let letting = Mutex::new(release.clone());
    let patience = Duration::from_secs(20);
    let wait: Wait = match second {
        Second::Refused => Arc::new(timed),
        Second::Outstanding => Arc::new(move |_, _| {
            if reads() {
                outstanding.lock().unwrap().recv().unwrap();
            }
            None
        }),
        Second::Slow => Arc::new(move |answer, _| {
            if reads() {
                outstanding.lock().unwrap().recv().unwrap();
                return None;
            }
            letting.lock().unwrap().send(()).unwrap();
            timed(answer, patience)
        }),
        Second::Late => Arc::new(move |answer, _| {
            if reads() {
                let _ = gone.lock().unwrap().recv();
                return None;
            }
            timed(answer, patience)
        }),
    };
    let prebind = Prebind {
        open,
        wait,
        ..prebind(host, &[], Fault::None)
    };
    let asked = Asked {
        release,
        ended,
        starts,
    };
    (prebind, asked)
}

/// The end of a start's wait erases nothing its reads observed, and ends the reads. The node's double reads
/// three pieces, the first with other bytes than its write's. Whether the second read is refused or stays
/// outstanding past the wait's end, the report keeps the first piece as failed, the check reads
/// `check:completed-write`, and the start's owner owes no reading through its driver, so no whole second
/// reading takes the failure's place; the read let go behind the wait's end, which then reads whole, changes no
/// report and is the last: the node is asked for no third piece and let go. The control: with the first piece
/// read back whole, the same wait's end leaves the reading owed, and a whole reading through the second road
/// then passes the check. Reads that had observed every piece when the wait ended with no answer are a whole
/// reading. A wait that ends while the node opens begins no read of it.
///
/// The wait has two parts. A read that is under way when the wait for the reads ends and returns behind the
/// stop is a reading that is slow but moving: the start waits for the thread's answer, so the node's double is
/// let go by the time the reading returns to the bind step, the report holds the thread's own observation up
/// to the stop, the second piece among it, and its reason names no held node. A read that stays outstanding
/// past both parts leaves the node held when the reading returns, and the report says the thread may hold it.
#[test]
fn a_piece_that_read_with_other_bytes_stays_failed_past_a_refused_read_and_past_the_wait_s_end() {
    let bytes = [piece(3), piece(4), piece(5)].concat();
    let lines = [write(0, 0, &bytes), completed(0, true)];
    let mut other = bytes.clone();
    other[0] ^= 1;
    let failed = Failed {
        write: 0,
        start: 0,
        len: PIECE as u32,
        given: PIECE as u32,
    };
    let held = "it may hold the node";
    let rows = [
        (
            Second::Refused,
            &other,
            Some(UNSTORED),
            "the piece at byte 4096: Uncategorized errno",
        ),
        (Second::Outstanding, &other, Some(UNSTORED), held),
        (Second::Outstanding, &bytes, Some(UNREAD), held),
        (
            Second::Slow,
            &other,
            Some(UNSTORED),
            "gave no answer inside",
        ),
        (Second::Slow, &bytes, Some(UNREAD), "gave no answer inside"),
    ];
    let laid = || {
        let scratch = Scratch::new();
        let (host, state) = (hosted(&scratch), scratch.path().join("state"));
        state_dir(&state);
        tenured(&state, 1);
        started(&state, 2);
        std::fs::write(state.join(WRITES), record(&lines)).unwrap();
        (scratch, host, state)
    };
    let owes = |state: &Path| {
        matches!(
            recorded(&base(state), 2, Armed::Later(HELD, 1)),
            Ok(Arming::Owed(_))
        )
    };
    for (second, medium, fact, why) in rows {
        let (_scratch, host, state) = laid();
        let lost = fact == Some(UNSTORED);
        let (reading, asked) = three_pieces(&host, medium, second);
        reading.read(&host, &state, SERIAL);
        // What stands when the reading returns to the bind step: a slow read's thread has let the node go, an
        // outstanding read's thread holds it, and a refused read's has answered.
        let let_go = asked.ended.try_recv();
        let (slow, gone) = (second == Second::Slow, mpsc::TryRecvError::Disconnected);
        match second {
            Second::Outstanding => assert_eq!(let_go, Err(mpsc::TryRecvError::Empty), "{lost}"),
            _ => assert_eq!(let_go, Err(gone), "{second:?}, {lost}: ahead of the bind"),
        }
        let report = standing(&state).unwrap().expect("the start's report");
        let read = (report.road, report.settled, report.observed.read);
        let observed_pieces = 1 + u64::from(slow);
        assert_eq!(
            read,
            (Road::Kernel, 3, observed_pieces),
            "{second:?}, {lost}"
        );
        let stated = report.observed.unread.as_deref().expect("the reason");
        assert!(stated.contains(why), "{second:?}, {lost}: {stated}");
        assert!(!slow || !stated.contains(held), "{lost}: {stated}");
        let kept = lost.then(|| failed.clone());
        assert_eq!(report.observed.failed, kept, "{second:?}, {lost}");
        assert_eq!(report.fact(&start(2), Some((1, 3))), fact, "{second:?}");
        let (result, _) = checked(&state, None, &passing_cell());
        assert_eq!(verdict(&result), (false, fact.unwrap()), "{second:?}");
        assert_eq!(owes(&state), !lost, "a failed piece owes no second reading");
        drop(asked.release);
        // The reading's thread ends its reads behind the read let go, and the report stands as it stood.
        let ended = asked.ended.recv_timeout(Duration::from_secs(20));
        assert_eq!(
            ended,
            Err(mpsc::RecvTimeoutError::Disconnected),
            "{second:?}"
        );
        assert_eq!(standing(&state), Ok(Some(report)), "{second:?}, {lost}");
        let starts = asked.starts.lock().unwrap().clone();
        assert_eq!(
            starts,
            [0, UNIT],
            "{second:?}, {lost}: no read behind the wait"
        );
        if lost {
            continue;
        }
        let whole = |settled: &[Judged]| observed(&mut Stored::of(&bytes), settled);
        let second_road = taken(&state, &start(2), Road::Attach, whole).unwrap();
        assert_eq!(second_road.fact(&start(2), Some((1, 3))), None);
        let (result, _) = checked(&state, None, &passing_cell());
        assert_eq!(verdict(&result), WHOLE, "the whole fallback");
    }
    let (_scratch, host, state) = laid();
    let (reading, asked) = three_pieces(&host, &bytes, Second::Late);
    reading.read(&host, &state, SERIAL);
    let report = standing(&state).unwrap().expect("the start's report");
    let every = Observed {
        read: 3,
        touched: 0,
        neither: 0,
        failed: None,
        unread: None,
        seen: Vec::new(),
    };
    assert_eq!(unseen(&report.observed), every, "every piece was observed");
    assert_eq!(report.fact(&start(2), Some((1, 3))), None);
    assert!(!owes(&state), "a whole reading owes nothing");
    assert_eq!(*asked.starts.lock().unwrap(), [0, UNIT, 2 * UNIT]);
    // A wait that ends while the node opens begins no read: the open's double returns only behind the wait's
    // end, and the node is let go unread.
    let (_scratch, host, state) = laid();
    let (opening, opened) = mpsc::channel::<()>();
    let (waited, after) = mpsc::channel::<()>();
    let (going, gone) = mpsc::channel::<()>();
    let starts = Arc::new(Mutex::new(Vec::new()));
    let asked = Arc::clone(&starts);
    let held = Mutex::new(Some((opening, after, going)));
    let open: Open = Arc::new(move |_: &Path| {
        let (opening, after, going) = held.lock().unwrap().take().expect("one open");
        opening.send(()).unwrap();
        let _ = after.recv();
        let asked = Arc::clone(&asked);
        Ok(Found {
            rdev: libc::makedev(259, 1),
            block: true,
            read: Box::new(move |into, start| {
                let _held_until_the_node_goes = &going;
                asked.lock().unwrap().push(start);
                direct_unit(into, start)?;
                into.fill(0);
                Ok(into.len())
            }),
        })
    });
    let opened = Mutex::new(opened);
    let first = std::sync::atomic::AtomicBool::new(true);
    let wait: Wait = Arc::new(move |_, _| {
        if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
            opened.lock().unwrap().recv().unwrap();
        }
        None
    });
    let reading = Prebind {
        open,
        wait,
        ..prebind(&host, &[], Fault::None)
    };
    reading.read(&host, &state, SERIAL);
    drop(waited);
    let gone = gone.recv_timeout(Duration::from_secs(20));
    assert_eq!(gone, Err(mpsc::RecvTimeoutError::Disconnected));
    assert!(
        starts.lock().unwrap().is_empty(),
        "no read behind a wait that ended in the open"
    );
    let report = standing(&state).unwrap().expect("the start's report");
    assert_eq!(report.observed.read, 0, "nothing was read");
    assert_eq!(report.fact(&start(2), Some((1, 3))), Some(UNREAD));
}

/// The start and its reading's thread share one admission to the kernel's node. The gate admits a thread
/// ahead of its close and none behind it, and the close finds an admission that is out. So a thread that was
/// let through and then stood still, here inside its open of the node, keeps the bind from starting: at the
/// end of the start's wait the admission is still out, the bind step refuses with the reading's reason, ahead
/// of the binder's own bind, and the report states that the thread may hold the node. Let go behind that, the
/// open returns to a closed gate: the thread asks the node for no read and lets it go. While the thread
/// stands there it holds the state directory's admission too: a second bind step of the same process, on
/// another thread, is refused ahead of the binder, and behind the node's release one enters it.
#[test]
fn a_reading_s_thread_that_still_holds_its_admission_keeps_the_bind_from_starting() {
    let gate = Gate::default();
    assert!(gate.open() && !gate.out(), "a new gate");
    assert!(gate.admit() && gate.out(), "admitted ahead of the close");
    gate.close();
    assert!(
        !gate.open() && gate.out(),
        "the close finds the admission out"
    );
    gate.release();
    assert!(!gate.out(), "given back");
    assert!(
        !gate.admit() && !gate.out(),
        "behind the close, no admission"
    );

    let scratch = Scratch::new();
    let (host, state) = (hosted(&scratch), scratch.path().join("state"));
    state_dir(&state);
    let bytes = piece(3);
    let lines = [write(0, 0, &bytes), completed(0, true)];
    std::fs::write(state.join(WRITES), record(&lines)).unwrap();
    tenured(&state, 1);
    started(&state, 2);
    // The node's double: its open stands still, behind the thread's admission, until the case lets it go.
    let (entered, opening) = mpsc::channel::<()>();
    let (release, released) = mpsc::channel::<()>();
    let (going, gone) = mpsc::channel::<()>();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let (medium, starts) = (Arc::new(bytes.clone()), Arc::clone(&asked));
    let held = Mutex::new(Some((entered, released, going)));
    let open: Open = Arc::new(move |_: &Path| {
        let (entered, released, going) = held.lock().unwrap().take().expect("one open");
        entered.send(()).unwrap();
        let _ = released.recv();
        let (medium, starts) = (Arc::clone(&medium), Arc::clone(&starts));
        Ok(Found {
            rdev: libc::makedev(259, 1),
            block: true,
            read: Box::new(move |into, start| {
                let _held_until_the_node_goes = &going;
                starts.lock().unwrap().push(start);
                direct_unit(into, start)?;
                let from = start as usize;
                into.copy_from_slice(&medium[from..from + into.len()]);
                Ok(into.len())
            }),
        })
    });
    // The wait's first part ends, with no answer, once the thread stands in its open; the second ends with
    // none at once.
    let opening = Mutex::new(opening);
    let first = std::sync::atomic::AtomicBool::new(true);
    let wait: Wait = Arc::new(move |_, _| {
        if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
            opening.lock().unwrap().recv().unwrap();
        }
        None
    });
    let node = Prebind {
        open,
        wait,
        ..prebind(&host, &[], Fault::None)
    };
    let binder = Binder::new(host.clone(), state.clone());
    let worded = Worded(
        Cased(binder, Given::default()),
        Armed::Later(HELD, 1),
        Some(node),
        super::clock::Provider::Scripted,
    );
    let bound = Steps::bind(&worded, SERIAL, &manifest(&scratch), false);
    let refused = bound.expect_err("a scratch host binds nothing");
    assert!(
        refused.why.contains(READING) && refused.why.contains("still holds its admission"),
        "the bind step refuses beside a thread that may yet open the node: {refused:?}"
    );
    let report = standing(&state).unwrap().expect("the start's report");
    let why = report.observed.unread.as_deref().expect("the reason");
    assert!(why.contains("it may hold the node"), "{why}");
    assert_eq!(report.observed.read, 0);
    // The state directory's admission is still the thread's. A second bind step of this process, on
    // another thread and with no reading, is refused ahead of the binder, as another process's is: the
    // lock is the file's open description's, and each take opens the file anew.
    let lock = state.join(super::super::cell::exercise::OWNER_LOCK);
    let plain = || {
        let binder = Binder::new(host.clone(), state.clone());
        let worded = Worded(
            Cased(binder, Given::default()),
            Armed::First(HELD),
            None,
            super::clock::Provider::Scripted,
        );
        let bound = Steps::bind(&worded, SERIAL, &manifest_of(scratch.path()), false);
        bound.expect_err("a scratch host binds nothing").why
    };
    let beside = std::thread::scope(|scope| scope.spawn(plain).join().unwrap());
    assert_eq!(
        (beside.contains(ADMISSION), lock.exists()),
        (true, false),
        "whether the admission refused a second thread's bind step beside the reading's thread, and \
         whether that bind entered the binder: {beside}"
    );
    release.send(()).unwrap();
    let let_go = gone.recv_timeout(Duration::from_secs(20));
    assert_eq!(
        let_go,
        Err(mpsc::RecvTimeoutError::Disconnected),
        "the thread lets the node go"
    );
    let none: Vec<u64> = Vec::new();
    assert_eq!(*asked.lock().unwrap(), none, "no read behind the close");
    // Behind the node the thread gives the admission up, and a bind step of this process enters the binder.
    let until = std::time::Instant::now() + Duration::from_secs(20);
    let behind = loop {
        let why = plain();
        if !why.contains(ADMISSION) || std::time::Instant::now() >= until {
            break why;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert_eq!(
        (behind.contains(ADMISSION), lock.exists()),
        (false, true),
        "behind the node's release: {behind}"
    );
}

const ADMISSION_CASE: &str = "storage::device::spdk::hardware_tests::gated::reading_tests::\
                              a_retry_start_does_not_enter_the_binder_beside_an_earlier_start_s_reader_that_holds_the_node";
/// The variable that names, for a child of [`ADMISSION_CASE`], the case's directory: the host's root, the
/// manifest, the state directories and the marks stand under it.
const ADMISSION_DIR: &str = "KESTRIKE_GATED_ADMISSION_DIR";
/// The variable that names what a child of [`ADMISSION_CASE`] is: the `earlier` start, whose reading's
/// thread stays inside a read of the node, a `retry` that finds the cycle's record, or a `plain` start,
/// which makes no reading.
const ADMISSION_ROLE: &str = "KESTRIKE_GATED_ADMISSION_ROLE";
/// The variable that names the state directory of a child of [`ADMISSION_CASE`], under the case's directory.
const ADMISSION_STATE: &str = "KESTRIKE_GATED_ADMISSION_STATE";
/// The variable that names the mark a child of [`ADMISSION_CASE`] leaves of its bind step.
const ADMISSION_MARK: &str = "KESTRIKE_GATED_ADMISSION_MARK";
/// The name of the file whose lock is the state directory's admission, as a refusal names it.
const ADMISSION: &str = "cell-node.lock";
/// What a denial of the admission states where another holder has it, and no other denial of the take.
const CONTENDED: &str = "another start's reading or bind holds the state directory's admission";

/// Writes the mark `name` in `marks` in one rename, so that its reader finds it whole or not at all.
fn mark(marks: &Path, name: &str, text: &str) {
    let staged = marks.join(format!("{name}.staged"));
    std::fs::write(&staged, text).unwrap();
    std::fs::rename(staged, marks.join(name)).unwrap();
}

/// Waits up to two minutes for the mark `name` in `marks` and returns its text.
fn mark_of(marks: &Path, name: &str) -> String {
    let until = std::time::Instant::now() + Duration::from_secs(120);
    loop {
        if let Ok(text) = std::fs::read_to_string(marks.join(name)) {
            return text;
        }
        assert!(std::time::Instant::now() < until, "no mark {name}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What the mark of a start's bind step states: whether the start took the cell's lifecycle lock, whether
/// its bind entered the binder, the count of the reads its reading asked the node for, and the reason its
/// bind step gave.
fn bind_step(marks: &Path, name: &str) -> (bool, bool, usize, String) {
    let text = mark_of(marks, name);
    let (facts, why) = text.split_once('\n').expect("the facts and the reason");
    let facts: Vec<&str> = facts.split(' ').collect();
    let [lifecycle, entered, reads] = facts.as_slice() else {
        panic!("three facts: {text}");
    };
    (
        *lifecycle == "true",
        *entered == "true",
        reads.parse().unwrap(),
        why.to_owned(),
    )
}

/// Leaves a mark where it is dropped: the double of the node holds one, so the mark stands once the
/// reading's thread has let the node go.
struct Gone(std::path::PathBuf, String);

impl Drop for Gone {
    fn drop(&mut self) {
        mark(&self.0, &self.1, "");
    }
}

/// One start's bind step, in a child of [`ADMISSION_CASE`] under the case's directory `dir`. The start
/// holds the cell's lifecycle lock across its bind step and gives it up behind it, as the cell's launch
/// does, and then leaves its mark: whether it took that lock, whether its bind entered the binder, the
/// reads its reading asked the node for, and the bind step's reason. The binder is the cell's own over a
/// scratch host, which binds nothing; its bind's first step takes the owner lock, which creates
/// `bind.lock` in a state directory that holds none, so that entry is the binder's entry.
///
/// The `earlier` start's node stands still inside its first read until the case lets it go, and the
/// start's wait ends once the thread stands there: its bind step refuses beside the thread, and the
/// process then stays, as a start does whose told line blocks, until the case ends it.
fn admission_child(dir: &Path) {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name}"));
    let (role, state, name) = (
        var(ADMISSION_ROLE),
        var(ADMISSION_STATE),
        var(ADMISSION_MARK),
    );
    let (marks, host, bytes) = (dir.join("marks"), hosted_at(dir), piece(3));
    let released = marks.join(format!("release.{state}"));
    let state_name = state.clone();
    let state = dir.join(state);
    let cycle = super::super::cell::commands::lifecycle(&state);
    let lifecycle = cycle.is_ok();
    let (armed, node, asked) = match role.as_str() {
        "earlier" => {
            let (entered, reading) = mpsc::channel::<()>();
            let (medium, at) = (Arc::new(bytes.clone()), marks.clone());
            let open: Open = Arc::new(move |_: &Path| {
                let (medium, entered) = (Arc::clone(&medium), entered.clone());
                let gone = Gone(at.clone(), format!("gone.{state_name}"));
                let released = released.clone();
                Ok(Found {
                    rdev: libc::makedev(259, 1),
                    block: true,
                    read: Box::new(move |into, start| {
                        let _held_until_the_node_goes = &gone;
                        direct_unit(into, start)?;
                        let _ = entered.send(());
                        while !released.exists() {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        let from = start as usize;
                        into.copy_from_slice(&medium[from..from + into.len()]);
                        Ok(into.len())
                    }),
                })
            });
            // The wait's first part ends, with no answer, once the thread stands in its read; the second
            // ends with none at once.
            let reading = Mutex::new(reading);
            let first = std::sync::atomic::AtomicBool::new(true);
            let wait: Wait = Arc::new(move |_, _| {
                if first.swap(false, std::sync::atomic::Ordering::SeqCst) {
                    reading.lock().unwrap().recv().unwrap();
                }
                None
            });
            let node = Prebind {
                run: RUN.to_owned(),
                cycle: CYCLE,
                namespace: NODE.to_owned(),
                bytes: u64::MAX,
                bound: Duration::from_secs(60),
                open,
                wait,
            };
            (Armed::Later(HELD, 1), Some(node), Arc::default())
        }
        "retry" => {
            let (node, asked) = prebind_asked(&host, &bytes, Fault::None);
            (Armed::Later(HELD, 1), Some(node), asked)
        }
        "plain" => (Armed::First(HELD), None, Arc::default()),
        role => panic!("the role {role}"),
    };
    let binder = Binder::new(host.clone(), state.clone());
    let worded = Worded(
        Cased(binder, Given::default()),
        armed,
        node,
        super::clock::Provider::Scripted,
    );
    let bound = Steps::bind(&worded, SERIAL, &manifest_of(dir), false);
    drop(cycle);
    let why = bound.expect_err("a scratch host binds nothing").why;
    let entered = state
        .join(super::super::cell::exercise::OWNER_LOCK)
        .exists();
    let reads = asked.lock().unwrap().len();
    mark(
        &marks,
        &name,
        &format!("{lifecycle} {entered} {reads}\n{why}"),
    );
    if role == "earlier" {
        mark_of(&marks, &format!("exit.{name}"));
    }
}

/// The admission to the kernel's node and to the driver bind is the state directory's, across its starts,
/// and the kernel's to release. Two start processes run here, each a child of this case, over one state
/// directory, a double of the node and the cell's binder over a scratch host. The earlier start's reading
/// is admitted and stands inside a read of the node; its wait ends, its bind step refuses beside its own
/// thread, it gives the cell's lifecycle lock up and stays, as a start does whose told line blocks. A
/// retry with the same writes record takes the lifecycle lock and is refused at its bind step with the
/// admission's reason: its reading asks the node for nothing and writes no report, and its bind does not
/// enter the binder, whose first step would leave `bind.lock` in the state directory. A start that makes
/// no reading is refused there as well. Behind the node's release, with the earlier process still there,
/// the admission bars no retry: the retry reads, enters the binder and gets the binder's own refusal of a
/// scratch host, so every other check of the bind applies. In a second state directory the earlier
/// start's process is killed with its thread inside the read, and the retry behind its death enters the
/// binder as well.
#[test]
fn a_retry_start_does_not_enter_the_binder_beside_an_earlier_start_s_reader_that_holds_the_node() {
    if crate::exact_child::is_child(ADMISSION_CASE) {
        let dir = std::env::var_os(ADMISSION_DIR).expect("the case's directory");
        return admission_child(Path::new(&dir));
    }
    let scratch = Scratch::new();
    let dir = scratch.path();
    let marks = dir.join("marks");
    std::fs::create_dir(&marks).unwrap();
    let (host, bytes) = (hosted(&scratch), piece(3));
    // The host's entries of the node and the manifest are laid once, ahead of every start.
    drop(prebind(&host, &bytes, Fault::None));
    manifest(&scratch);
    let lines = [write(0, 0, &bytes), completed(0, true)];
    for state in ["state", "second"] {
        let state = dir.join(state);
        state_dir(&state);
        std::fs::write(state.join(WRITES), record(&lines)).unwrap();
        tenured(&state, 1);
        started(&state, 2);
    }
    let spawned = |role: &str, state: &str, name: &str| {
        let env = [
            (ADMISSION_DIR, dir.as_os_str()),
            (ADMISSION_ROLE, OsStr::new(role)),
            (ADMISSION_STATE, OsStr::new(state)),
            (ADMISSION_MARK, OsStr::new(name)),
        ];
        crate::exact_child::ExactChild::spawn(ADMISSION_CASE, &env).unwrap()
    };
    let deadline = || std::time::Instant::now() + Duration::from_secs(120);
    // A start that runs to its end: its bind step's mark, behind the child's own end.
    let start = |role: &str, state: &str, name: &str| {
        let outcome = spawned(role, state, name).finish(deadline());
        let completed = matches!(outcome, crate::exact_child::Outcome::Completed { .. });
        assert!(completed, "{name}: {outcome:?}");
        bind_step(&marks, name)
    };
    let first = dir.join("state");
    // A retry behind a release: the earlier reading's thread gives the admission up just behind the node,
    // so the retry is made again, for twenty seconds at most, while the admission is held. Another denial
    // of the admission is one no wait lifts, and is the retry's answer at once.
    let behind = |state: &str, name: &str| {
        let until = std::time::Instant::now() + Duration::from_secs(20);
        let mut attempt = 0;
        loop {
            let step = start("retry", state, &format!("{name}.{attempt}"));
            if !contended(&step.3) || std::time::Instant::now() >= until {
                break step;
            }
            attempt += 1;
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    // The earlier start: its bind step refused beside its own reading's thread, and it gave the lifecycle
    // lock up. Its thread stands inside its read of the node.
    let earlier = spawned("earlier", "state", "earlier");
    let (lifecycle, entered, _, why) = bind_step(&marks, "earlier");
    assert!(
        lifecycle && !entered && why.contains("still holds its admission"),
        "the earlier start's own bind step refuses: {why}"
    );
    let left = standing(&first)
        .unwrap()
        .expect("the earlier start's report");

    let (lifecycle, entered, reads, why) = start("retry", "state", "retry");
    assert!(lifecycle, "the earlier start gave the lifecycle lock up");
    assert_eq!(
        (entered, reads),
        (false, 0),
        "whether the retry's bind entered the binder, and the reads its reading asked the node for, \
         beside the earlier start's reader: {why}"
    );
    assert!(contended(&why), "{why}");
    assert_eq!(
        standing(&first),
        Ok(Some(left)),
        "the retry wrote no report"
    );
    let (_, entered, _, why) = start("plain", "state", "plain");
    assert!(
        !entered && contended(&why),
        "a bind with no reading takes the admission too: {why}"
    );

    // Behind the node's release, with the earlier process still there, the admission bars no retry.
    mark(&marks, "release.state", "");
    mark_of(&marks, "gone.state");
    let (lifecycle, entered, reads, why) = behind("state", "released");
    assert_eq!(
        (lifecycle, entered, reads),
        (true, true, 1),
        "behind the node's release: {why}"
    );
    assert!(!why.contains(ADMISSION), "the binder's own refusal: {why}");
    mark(&marks, "exit.earlier", "");
    let outcome = earlier.finish(deadline());
    let completed = matches!(outcome, crate::exact_child::Outcome::Completed { .. });
    assert!(completed, "the earlier start ends: {outcome:?}");

    // Behind the earlier process's death, its thread still inside the read, the kernel has let the
    // admission go.
    let second = spawned("earlier", "second", "second");
    let (_, entered, _, why) = bind_step(&marks, "second");
    assert!(
        !entered && why.contains("still holds its admission"),
        "{why}"
    );
    let (_, entered, reads, why) = start("retry", "second", "beside");
    assert_eq!(
        (entered, reads),
        (false, 0),
        "beside the live reader: {why}"
    );
    drop(second.kill());
    assert!(
        !marks.join("gone.second").exists(),
        "the thread stood in the read"
    );
    let (lifecycle, entered, reads, why) = behind("second", "dead");
    assert_eq!(
        (lifecycle, entered, reads),
        (true, true, 1),
        "behind the earlier process's death: {why}"
    );
    assert!(!why.contains(ADMISSION), "the binder's own refusal: {why}");
}

/// A start's kind builds the reading for a start that finds its cycle's record, and for no other. With no
/// instant, and as the cycle's first start under one, its bind step leaves no report. Beside the record of an
/// earlier start it reads through the kernel's node of the device its words name, which a host with no such
/// node refuses, and the report states it.
#[test]
fn a_start_s_kind_reads_at_its_bind_step_only_beside_its_cycle_s_writes_record() {
    let (scratch, mut cycle) = (Scratch::new(), Cycle::new());
    let state = cycle.state.clone();
    let bind = |cycle: &Cycle| {
        let binder = Binder::new(cycle.host.clone(), cycle.state.clone());
        let owner = worded(&cycle.var(), Cased(binder, Given::default())).unwrap();
        // Each bind step takes the state directory's admission, and the case makes three over one
        // directory: a step straight behind another waits a held admission out, so the third makes its
        // reading and is not denied by the admission in its place.
        let unbound = unbound_free(&*owner, &manifest(&scratch));
        assert!(!contended(&unbound.why), "{}", unbound.why);
    };
    cycle.started(1);
    bind(&cycle);
    assert_eq!(standing(&state), Ok(None), "no instant");
    (cycle.vars).insert("KESTRIKE_CELL_INSTANT".to_owned(), HELD.name().to_owned());
    bind(&cycle);
    assert_eq!(standing(&state), Ok(None), "the cycle's first start");
    let base = cycle.base();
    let stated = Header {
        run: base.run.clone(),
        cycle: base.cycle,
        started: launched(&state, 1).expect("the record of the start 1"),
        ..header(1)
    };
    let lines = [attach(), write(0, 0, &piece(3)), completed(0, true)];
    let lines: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(state.join(WRITES), format!("{}{lines}", stated.line())).unwrap();
    let entered = tenure_record(&base, 1);
    state::publish(&state, &record_name("tenure", 1), entered.as_bytes()).unwrap();
    cycle.started(2);
    bind(&cycle);
    let report = standing(&state).unwrap().expect("the start's report");
    let by = Start {
        run: base.run,
        cycle: base.cycle,
        ordinal: 2,
    };
    assert_eq!(
        (&report.by, report.road, report.writer),
        (&by, Road::Kernel, Some(1))
    );
    assert_eq!((report.settled, report.observed.read), (1, 0));
    let unread = report.observed.unread.expect("the node's refusal");
    assert!(
        unread.contains("the node nvme1n1 does not open: NotFound"),
        "{unread}"
    );
}

/// The start reads the count of the device's bytes once, and every later reader of the variable in the
/// command gets that value: the cell's admission of the count and the cap of the reading at the bind step
/// are one. The provider here answers the count the cycle's words state at its first call and one piece
/// fewer at each later one, and the record's last write ends at the count's last byte. The start admits
/// the first answer, its reading replays the record under that count and has the piece at the cap to read,
/// and the provider was asked once; a start that asked again would bound its reading one piece short and
/// refuse the record's line. The cell's start runs only in the host's PID namespace; elsewhere it ends
/// ahead of its kind and the case holds nothing.
#[test]
fn the_start_reads_its_bytes_once_and_bounds_its_reading_by_the_count_it_admitted() {
    let mut cycle = Cycle::new();
    cycle.manifested();
    cycle.started(1);
    let base = cycle.base();
    let entered = tenure_record(&base, 1);
    state::publish(&cycle.state, &record_name("tenure", 1), entered.as_bytes()).unwrap();
    (cycle.vars).insert("KESTRIKE_CELL_INSTANT".to_owned(), HELD.name().to_owned());
    let stated = Header {
        run: base.run.clone(),
        cycle: base.cycle,
        started: launched(&cycle.state, 1).expect("the record of the start 1"),
        ..header(1)
    };
    let admitted = base.bytes;
    let lines = [
        attach(),
        write(0, admitted - UNIT, &piece(3)),
        completed(0, true),
    ];
    let lines: String = lines.iter().map(|line| format!("{line}\n")).collect();
    std::fs::write(
        cycle.state.join(WRITES),
        format!("{}{lines}", stated.line()),
    )
    .unwrap();
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("outside the host's PID namespace: the cell's start ends ahead of its kind");
        return;
    }
    let (asked, given) = (Cell::new(0_u32), cycle.var());
    let changing = |name: &str| match name {
        "KESTRIKE_CELL_BYTES" => {
            asked.set(asked.get() + 1);
            let count = match asked.get() {
                1 => admitted,
                _ => admitted - UNIT,
            };
            Some(OsString::from(count.to_string()))
        }
        name => given(name),
    };
    let launched = Cell::new(None);
    let exit = start_under(
        &changing,
        (own_euid(), (0, &host)),
        |_| Lingering {
            ran: Vec::new(),
            stopped: Vec::new(),
            unit: String::new(),
        },
        |exercise, _, manifest, _, binder, _| {
            // The cell's launch publishes the start's record ahead of its bind step; so does this one.
            let record = start_record(&base, 2, SECOND_BOOT, (1, None, None), true);
            let name = record_name("start", 2);
            state::publish(&exercise.base.state, &name, record.as_bytes()).unwrap();
            let bound = binder.bind(SERIAL, manifest, false);
            launched.set(Some((exercise.base.bytes, bound.is_err())));
            7
        },
    );
    assert_eq!(exit, 7, "the start ran to its launch");
    let launched = launched.into_inner();
    assert_eq!(
        launched,
        Some((admitted, true)),
        "the count the start admits"
    );
    let report = standing(&cycle.state).unwrap();
    let report = report.expect("the report of the start's bind step");
    assert_eq!(
        (report.writer, report.settled),
        (Some(1), 1),
        "the piece at the admitted cap is one the reading has to read: {report:?}"
    );
    assert_eq!(asked.get(), 1, "the provider is asked for the count once");
}

/// A tenure of the simulated rig through the helper the gated owner's cases run.
pub(super) struct By<'s>(pub(super) &'s Setup, pub(super) Run<'s>);

impl<'a> Tenure<'a, Sim<'a>> for By<'_> {
    fn over<W: Inside<'a, Sim<'a>>>(self, rig: &mut Sim<'a>, inside: &mut W) -> Tenured {
        tenured_by(rig, inside, self.0, self.1)
    }
}

/// `owing` runs a cycle over the simulated disk as far as the owner of its second start that owes the reading:
/// a first tenure over `arena` that a kill cut, and the second start's reading at its bind step through a
/// kernel node that refuses each read. It returns a second boot's rig over `fresh`, the first tenure's
/// adapter, the reading the owner of the start 2 owes, and the pieces the record settles.
fn owing<'a>(
    setup: &Setup,
    arena: &BufferArena<TestPlatform>,
    fresh: &'a BufferArena<TestPlatform>,
) -> (Sim<'a>, Doubled, Owed, Vec<Judged>) {
    let (mut rig, _) = rig(arena);
    let (settled, doubled) = interrupted(setup, &mut rig);
    let scratch = Scratch::new();
    let host = hosted(&scratch);
    let medium = rig.media.borrow().clone();
    let refusing = prebind(&host, &medium, Fault::Refused);
    bound(setup, &scratch, &host, Some(refusing));
    let owed = recorded(&base(&setup.state), 2, Armed::Later(HELD, 1));
    let Ok(Arming::Owed(owed)) = owed else {
        panic!("the owner of the start 2 owes the reading");
    };
    (rebooted(&rig, fresh), doubled, owed, settled)
}

/// READ-FIRST on the second road: where the kernel's node refuses its reads, the start's report states it and
/// reads `check:reading`, and the start's owner owes the reading. Its tenure reads every settled piece through
/// the driver it attached, ahead of that driver's first write, and the whole report stands when the cache
/// opens. A reading neither road gives never passes.
#[test]
fn a_refused_kernel_read_takes_the_road_through_the_driver_the_owner_attached() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let fresh = shape().arena(TestPlatform::heap(4096));
    let (mut rig, doubled, mut owed, settled) = owing(&setup, &arena, &fresh);
    let dir = setup.state.as_path();
    let refused = standing(dir).unwrap().expect("the start's report");
    assert_eq!((refused.road, refused.observed.read), (Road::Kernel, 0));
    assert_eq!(refused.settled, settled.len() as u64);
    let why = refused.observed.unread.as_deref().expect("the refusal");
    assert!(why.contains(&format!("errno {}", libc::EBADE)), "{why}");
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD), "neither road has read");
    let other = recorded(&base(dir), 3, Armed::Later(HELD, 1));
    assert_eq!(
        other.err().map(|refused| refused.code),
        Some("reading".to_owned()),
        "another start's owner finds no report of its own start and runs no tenure"
    );
    let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
    let (attached, ticked) = (Rc::clone(&devices), Rc::clone(&devices));
    rig.watch = Some(Box::new(move |control| {
        attached.borrow_mut().extend(control.cloned());
    }));
    let (turns, written) = (Rc::new(Cell::new(0_u32)), Rc::new(Cell::new(0_usize)));
    let (turned, early) = (Rc::clone(&turns), Rc::clone(&written));
    owed.turn = Box::new(move || {
        turned.set(turned.get() + 1);
        for control in ticked.borrow().iter() {
            early.set(early.get() + control.accepted(Operation::Write));
            control.tick(u32::MAX);
        }
    });
    let at_open = RefCell::new(None);
    let opened = |setup: &Setup| {
        *at_open.borrow_mut() = standing(&setup.state).ok().flatten();
    };
    let run = Run {
        opened: &opened,
        pattern: super::commands::counted(&acts()),
        ..Run::of(2)
    };
    let arming = Arming::Owed(owed);
    let (second, latched) = hold::tenured(&mut rig, doubled, arming, By(&setup, run));
    assert_ne!(second.open, Opened::Refused, "{second:?}");
    assert_eq!((&second.stopped, latched), (&Stopped::Clean, false));
    let whole = whole_of(dir, &settled, Road::Attach);
    let stands = standing(dir).unwrap().expect("the owner's report");
    assert_eq!(lined(&stands), whole);
    assert_eq!(
        stands.observed.seen.len() as u64,
        stands.due,
        "its reads kept"
    );
    let at_open = at_open.into_inner();
    assert_eq!(
        at_open.as_ref().map(lined),
        Some(whole),
        "at the cache's open"
    );
    assert!(turns.get() > 0, "the reads waited on the device");
    assert_eq!(
        written.get(),
        0,
        "no write of the start ahead of its reading"
    );
    let later: usize = (devices.borrow().iter())
        .map(|control| control.accepted(Operation::Write))
        .sum();
    assert!(later > 0, "the tenure wrote behind its reading");
    let (result, tags) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), WHOLE);
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
    let arming = recorded(&base(dir), 2, Armed::Later(HELD, 1)).unwrap();
    assert!(
        matches!(arming, Arming::Plain),
        "a whole reading is made once"
    );
}

/// What a tenure of [`owned`] ran under.
#[derive(Debug, PartialEq)]
enum Ran {
    Plain,
    Recorded,
    Owed,
}

/// `owned` is the owner of the start `ordinal` as its command composes it, over the simulated rig: its
/// admission under the instant's word and the word of `arm`, its adapter's selection, and the tenure
/// under that adapter over `rig` with the adapter of `doubled`. It returns what the tenure ran under, or
/// the refusal of the admission or of the selection, behind which no tenure runs, with what the rig's
/// devices saw: the drivers the rig handed out, the calls those drivers received, and the reads and
/// writes their devices accepted.
fn owned(
    setup: &Setup,
    rig: &mut Sim<'_>,
    doubled: &mut Option<Doubled>,
    (ordinal, arm): (u64, Option<&'static str>),
) -> (Result<Ran, String>, [usize; 3]) {
    let dir = setup.state.as_path();
    let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
    let (attached, ticked) = (Rc::clone(&devices), Rc::clone(&devices));
    rig.watch = Some(Box::new(move |control| {
        attached.borrow_mut().extend(control.cloned());
    }));
    let var = words(dir, arm);
    let armed = admitted(&var, &base(dir), ordinal);
    let arming = armed
        .and_then(|armed| recorded(&base(dir), ordinal, armed).map_err(|refused| refused.code));
    let ran = arming.map(|arming| {
        let (ran, arming) = match arming {
            Arming::Plain => (Ran::Plain, Arming::Plain),
            Arming::Recorded(writes) => (Ran::Recorded, Arming::Recorded(writes)),
            Arming::Owed(mut owed) => {
                // A read the road issues completes once the simulated devices turn.
                owed.turn = Box::new(move || {
                    for control in ticked.borrow().iter() {
                        control.tick(u32::MAX);
                    }
                });
                (Ran::Owed, Arming::Owed(owed))
            }
        };
        let run = Run {
            pattern: counted(&acts()),
            ..Run::of(ordinal)
        };
        let inside = doubled.take().expect("an adapter for the tenure");
        let (tenured, latched) = hold::tenured(rig, inside, arming, By(setup, run));
        assert_ne!(tenured.open, Opened::Refused, "{tenured:?}");
        assert!(!latched, "{tenured:?}");
        ran
    });
    rig.watch = None;
    let devices = devices.borrow();
    let calls = devices.iter().map(SimControl::driver_calls).sum();
    let commands = (devices.iter())
        .map(|control| control.accepted(Operation::Read) + control.accepted(Operation::Write))
        .sum();
    (ran, [devices.len(), calls, commands])
}

/// READ-FIRST at the owner: a later tenure beside the cycle's writes record runs only behind a report of
/// its own start. The cycle here holds the record of a first tenure that a kill cut and the record of a
/// second start that made no reading, as a start does that read its words beside no writes record and
/// launched its owner behind another start's whole tenure, or that reused a standing bind. The owner of
/// that start is refused at its admission, with the report that does not stand named in the refusal, and
/// the rig hands out no driver: no call reaches a driver and no device accepts a read or a write. So is
/// the owner beside a report that is none of its start's: of another run, of another cycle, of another
/// start's ordinal, one that states another start record's digest, and an entry that is no report. The
/// check over that cycle reads `check:reading` beside a passing cell. Behind the report of its own start,
/// which leaves the driver nothing to read, the same owner runs its tenure through the plain adapter.
#[test]
fn a_later_owner_with_no_report_of_its_own_start_is_refused_ahead_of_its_first_device_command() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (_, doubled) = interrupted(&setup, &mut rig);
    let dir = setup.state.as_path();
    let scratch = Scratch::new();
    let host = hosted(&scratch);
    let medium = rig.media.borrow().clone();
    let fresh = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &fresh);
    let mut doubled = Some(doubled);
    let mut refused = |what: &str, named: &str| {
        let (ran, seen) = owned(&setup, &mut rig, &mut doubled, (2, None));
        assert_eq!(
            (ran.as_ref().ok(), seen),
            (None, [0, 0, 0]),
            "{what}: what the tenure ran under, and the drivers, driver calls and device commands"
        );
        let why = ran.unwrap_err();
        let told =
            format!("{WRITES} stands and no {READING} of this owner's start 2 does: {named}");
        assert!(
            why.contains(&told) && why.ends_with(super::instant::WORDS),
            "{what}: {why}"
        );
    };
    assert_eq!(standing(dir), Ok(None), "the start made no reading");
    refused("the journal and no report", &format!("no {READING} stands"));
    // The start's own reading, made as its bind step makes it, is the report the foreign ones are cut from.
    let node = prebind(&host, &medium, Fault::None);
    bound(&setup, &scratch, &host, Some(node));
    let own = standing(dir).unwrap().expect("the start's report");
    assert_eq!(
        (&own.by, own.started.as_ref()),
        (&start(2), Some(&launch(2)))
    );
    let of = |by: Start| Report { by, ..own.clone() };
    let another = Report {
        started: Some(sha256_of(b"another start that drew the ordinal 2")),
        ..own.clone()
    };
    let run = Start {
        run: "another-run".to_owned(),
        ..start(2)
    };
    let cycle = Start {
        cycle: CYCLE + 1,
        ..start(2)
    };
    let stale = [
        (
            "a report of another run",
            of(run),
            format!("{READING} is of run another-run, cycle {CYCLE} and the start 2"),
        ),
        (
            "a report of another cycle",
            of(cycle),
            format!(
                "{READING} is of run {RUN}, cycle {} and the start 2",
                CYCLE + 1
            ),
        ),
        (
            "the report of an earlier start",
            of(start(1)),
            format!("{READING} is of run {RUN}, cycle {CYCLE} and the start 1"),
        ),
        (
            "a report that states another start record",
            another,
            format!("{READING} does not state the start record that stands for the start 2"),
        ),
    ];
    for (what, report, named) in &stale {
        state::publish(dir, READING, report.filed().as_bytes()).unwrap();
        assert_eq!(standing(dir), Ok(Some(report.clone())), "{what}");
        refused(what, named);
    }
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(
        verdict(&result),
        (false, UNREAD),
        "no pass beside a report that is none of the start's"
    );
    std::fs::write(dir.join(READING), b"").unwrap();
    refused(
        "an entry that is no report",
        &format!("{READING} is no report of a reading"),
    );
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(
        verdict(&result),
        (false, UNREAD),
        "no pass beside no report"
    );
    // The control: the report of the owner's own start, which left nothing unread.
    state::publish(dir, READING, own.filed().as_bytes()).unwrap();
    let (ran, [drivers, calls, commands]) = owned(&setup, &mut rig, &mut doubled, (2, None));
    assert_eq!(
        ran,
        Ok(Ran::Plain),
        "nothing is left for the driver to read"
    );
    assert!(
        drivers > 0 && calls > 0 && commands > 0,
        "the tenure ran: {drivers} drivers, {calls} calls, {commands} commands"
    );
}

/// The owner's admission leaves the tenures that need no report of their start as they were. The cycle's
/// first tenure under an instant, beside no writes record, begins the record and runs under the recording
/// wrapper. Under the control arm the owner reads no instant and no report: beside the record of a killed
/// first tenure and no report of its start, its tenure runs through the plain adapter. And a later tenure
/// whose start's report through the kernel's node left every piece unread runs behind the reading it
/// owes through its driver, whose whole report then stands.
#[test]
fn the_owner_s_admission_passes_a_first_tenure_the_control_arm_and_a_tenure_that_owes_its_reading()
{
    let ran = |ran: (Result<Ran, String>, [usize; 3]), under: Ran| {
        let (ran, [drivers, calls, commands]) = ran;
        assert_eq!(ran, Ok(under));
        assert!(
            drivers > 0 && calls > 0 && commands > 0,
            "the tenure ran: {drivers} drivers, {calls} calls, {commands} commands"
        );
    };
    let first = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut first_rig, _) = rig(&arena);
    started(&first.state, 1);
    let mut inside = Some(Doubled::new());
    ran(
        owned(&first, &mut first_rig, &mut inside, (1, None)),
        Ran::Recorded,
    );
    assert!(first.state.join(WRITES).exists(), "the record is begun");
    for refusing in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let (settled, doubled) = interrupted(&setup, &mut rig);
        let dir = setup.state.as_path();
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut second = rebooted(&rig, &fresh);
        let mut doubled = Some(doubled);
        if !refusing {
            assert_eq!(standing(dir), Ok(None), "no report of the start");
            let control = owned(&setup, &mut second, &mut doubled, (2, Some("control")));
            ran(control, Ran::Plain);
            assert_eq!(standing(dir), Ok(None), "the control arm reads nothing");
            continue;
        }
        let scratch = Scratch::new();
        let host = hosted(&scratch);
        let medium = rig.media.borrow().clone();
        let node = prebind(&host, &medium, Fault::Refused);
        bound(&setup, &scratch, &host, Some(node));
        let kernel = standing(dir).unwrap().expect("the start's report");
        assert_eq!((kernel.road, kernel.observed.read), (Road::Kernel, 0));
        ran(
            owned(&setup, &mut second, &mut doubled, (2, None)),
            Ran::Owed,
        );
        let stands = standing(dir).unwrap().expect("the owner's report");
        assert_eq!(lined(&stands), whole_of(dir, &settled, Road::Attach));
        let (result, _) = checked(dir, None, &passing_cell());
        assert_eq!(verdict(&result), WHOLE);
    }
}

/// The attached road holds the record's lines to the bytes its driver stands under, the cap of the owner's
/// driver. The record here ends in a read's line that states one piece past that capacity. The kernel road of
/// the case stands under no cap and its node refuses each read, so the reading is owed; the owner's tenure
/// then refuses the record, its report states the line and no piece read, and the check reads
/// `check:reading`.
#[test]
fn the_attached_road_refuses_a_record_with_a_line_past_the_capacity_of_the_owner_s_driver() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let fresh = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let (_, doubled) = interrupted(&setup, &mut rig);
    let dir = setup.state.as_path();
    let cap = rig.bytes;
    let past = json!({ "read": { "start": 0, "len": cap + UNIT } });
    let mut record = std::fs::read(dir.join(WRITES)).unwrap();
    record.extend_from_slice(format!("{past}\n").as_bytes());
    std::fs::write(dir.join(WRITES), &record).unwrap();
    let scratch = Scratch::new();
    let host = hosted(&scratch);
    let medium = rig.media.borrow().clone();
    let refusing = prebind(&host, &medium, Fault::Refused);
    bound(&setup, &scratch, &host, Some(refusing));
    let kernel = standing(dir).unwrap().expect("the start's report");
    assert_eq!((kernel.road, kernel.writer), (Road::Kernel, Some(1)));
    let Ok(Arming::Owed(mut owed)) = recorded(&base(dir), 2, Armed::Later(HELD, 1)) else {
        panic!("the owner of the start 2 owes the reading");
    };
    let mut rig = rebooted(&rig, &fresh);
    // A read that the road did issue completes: the simulated devices turn between two looks for it.
    let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
    let (attached, ticked) = (Rc::clone(&devices), Rc::clone(&devices));
    rig.watch = Some(Box::new(move |control| {
        attached.borrow_mut().extend(control.cloned());
    }));
    owed.turn = Box::new(move || {
        for control in ticked.borrow().iter() {
            control.tick(u32::MAX);
        }
    });
    let run = Run {
        pattern: super::commands::counted(&acts()),
        ..Run::of(2)
    };
    let arming = Arming::Owed(owed);
    let (second, _) = hold::tenured(&mut rig, doubled, arming, By(&setup, run));
    assert_ne!(second.open, Opened::Refused, "{second:?}");
    let report = standing(dir).unwrap().expect("the attached road's report");
    let read = (report.road, report.writer, report.observed.read);
    assert_eq!(read, (Road::Attach, None, 0), "{report:?}");
    let why = report.observed.unread.as_deref().expect("the reason");
    let stated = format!("past the {cap} bytes of the exercise");
    assert!(why.contains(&stated), "{why}");
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD));
}

/// The attached road reads the writes record the kernel road's report states, and no other. No command of
/// the cell writes the record between a start's bind step and its owner's adapter, so a record that
/// changed between the two roads is none the second road may read in the first one's place. The record
/// here is cut back to its header and its attach line behind the kernel road's report, which states every
/// piece unread. Cut ahead of the owner's look at what it owes, the owner owes no reading through its
/// driver: the kernel road's report stands as it was and the tenure publishes no report over it. Cut behind
/// that look, the reading through the driver refuses the record and its report states why, with no piece
/// read. Either way the check reads `check:reading`. Read through the driver, the cut record would settle
/// nothing, and its report of no piece to read would pass.
#[test]
fn a_record_cut_back_between_the_two_roads_leaves_the_kernel_road_s_report_and_no_passing_one() {
    for behind in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let fresh = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let (settled, doubled) = interrupted(&setup, &mut rig);
        let dir = setup.state.as_path();
        let scratch = Scratch::new();
        let host = hosted(&scratch);
        let medium = rig.media.borrow().clone();
        let refusing = prebind(&host, &medium, Fault::Refused);
        bound(&setup, &scratch, &host, Some(refusing));
        let kernel = standing(dir).unwrap().expect("the start's report");
        let unread = (kernel.road, kernel.settled, kernel.observed.read);
        assert_eq!(unread, (Road::Kernel, settled.len() as u64, 0));
        let owes = |dir: &Path| recorded(&base(dir), 2, Armed::Later(HELD, 1)).unwrap();
        let ahead = owes(dir);
        assert!(matches!(ahead, Arming::Owed(_)), "the reading is owed");
        // The record's first two lines: its header and the line of its one attach.
        let whole = std::fs::read(dir.join(WRITES)).unwrap();
        let kept: Vec<&[u8]> = (whole.split_inclusive(|byte| *byte == b'\n'))
            .take(2)
            .collect();
        let cut = kept.concat();
        let stated = replay(&cut).unwrap();
        let counts = (stated.compared, stated.profiles.len());
        assert_eq!(counts, (0, 1), "a header and an attach line settle nothing");
        std::fs::write(dir.join(WRITES), &cut).unwrap();
        let arming = match behind {
            true => ahead,
            false => owes(dir),
        };
        let mut rig = rebooted(&rig, &fresh);
        let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
        let (attached, ticked) = (Rc::clone(&devices), Rc::clone(&devices));
        rig.watch = Some(Box::new(move |control| {
            attached.borrow_mut().extend(control.cloned());
        }));
        let arming = match arming {
            Arming::Owed(mut owed) => {
                owed.turn = Box::new(move || {
                    for control in ticked.borrow().iter() {
                        control.tick(u32::MAX);
                    }
                });
                Arming::Owed(owed)
            }
            other => other,
        };
        let run = Run {
            pattern: super::commands::counted(&acts()),
            ..Run::of(2)
        };
        let (second, _) = hold::tenured(&mut rig, doubled, arming, By(&setup, run));
        assert_ne!(second.open, Opened::Refused, "{second:?}");
        let stands = standing(dir).unwrap().expect("a report");
        match behind {
            false => assert_eq!(
                stands, kernel,
                "the kernel road's report stands, with its pieces unread"
            ),
            true => {
                let read = (stands.road, stands.writer, stands.observed.read);
                assert_eq!(read, (Road::Attach, None, 0), "{stands:?}");
                let why = stands.observed.unread.as_deref().expect("the reason");
                let other = "is not the record the start's reading through the kernel's node";
                assert!(why.contains(other), "{why}");
            }
        }
        let (result, _) = checked(dir, None, &passing_cell());
        let cut = match behind {
            true => "behind the owner's look",
            false => "ahead of it",
        };
        assert_eq!(verdict(&result), (false, UNREAD), "cut {cut}");
    }
}

/// The report through the driver states the start record the owner admitted when it found the reading owed,
/// and no record put at the ordinal behind that. Here another start's record, of the same ordinal and
/// another clock reading, replaces the start's own between the owner's look and the reads through the
/// driver. The reads are those of the start whose record the owner admitted: the report states that record's
/// digest, the record that stands is another's, and the check reads `check:reading`. A report stamped from
/// the record that stands at its publish would credit one start's reads to the other, and pass.
#[test]
fn the_attached_road_s_report_states_the_start_record_the_owner_admitted_and_no_later_one() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let fresh = shape().arena(TestPlatform::heap(4096));
    let (mut rig, doubled, mut owed, settled) = owing(&setup, &arena, &fresh);
    let dir = setup.state.as_path();
    let admitted = launched(dir, 2).expect("the start's record");
    let another = start_record(&base(dir), 2, SECOND_BOOT, (2, None, None), true);
    state::publish(dir, &record_name("start", 2), another.as_bytes()).unwrap();
    let swapped = launched(dir, 2).expect("the other start's record");
    assert_ne!(admitted, swapped, "another start of the same ordinal");
    let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
    let (attached, ticked) = (Rc::clone(&devices), Rc::clone(&devices));
    rig.watch = Some(Box::new(move |control| {
        attached.borrow_mut().extend(control.cloned());
    }));
    owed.turn = Box::new(move || {
        for control in ticked.borrow().iter() {
            control.tick(u32::MAX);
        }
    });
    let run = Run {
        pattern: super::commands::counted(&acts()),
        ..Run::of(2)
    };
    let arming = Arming::Owed(owed);
    let (second, _) = hold::tenured(&mut rig, doubled, arming, By(&setup, run));
    assert_ne!(second.open, Opened::Refused, "{second:?}");
    let report = standing(dir).unwrap().expect("the attached road's report");
    let read = (report.road, report.observed.read);
    assert_eq!(read, (Road::Attach, settled.len() as u64), "{report:?}");
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(
        verdict(&result),
        (false, UNREAD),
        "one start's reads are no reading of another: the report states {:?}, the record that \
         stands is {swapped}",
        report.started
    );
    assert_eq!(report.started, Some(admitted), "the admitted record");
}

const UNWOUND: &str = "storage::device::spdk::hardware_tests::gated::reading_tests::\
                       a_reading_that_unwinds_under_the_owner_s_guard_ends_the_process_ahead_of_a_second_read";
/// The variable that names, for the child of [`UNWOUND`], the directory it leaves its marks in.
const UNWOUND_MARKS: &str = "KESTRIKE_GATED_READING_MARKS";

/// The owner's adapter makes its reading under a guard that ends the process where the reading unwinds: a read
/// may then be with the device, so no caller that contains the unwind may submit to that driver again. The
/// case runs itself in a child. There the owner of the start 2 owes the reading, and its turn between two
/// looks for the first read's completion marks the count of reads the device took and panics. Around the
/// tenure the child contains unwinds, as a caller could. Behind a contained one it marks that and goes on as
/// such a caller would: it runs the owner's tenure again, whose reading reads through a driver it attaches,
/// and the turn of that reading marks the count of reads the device has taken by then. The child ends by the
/// abort's signal behind one panic, the turn's, with one read with the device at the unwind and with neither
/// later mark: no caller came back from the unwind, and the device took no second read.
#[test]
fn a_reading_that_unwinds_under_the_owner_s_guard_ends_the_process_ahead_of_a_second_read() {
    if !crate::exact_child::is_child(UNWOUND) {
        let marks = Scratch::new();
        let env = [(UNWOUND_MARKS, marks.path().as_os_str())];
        let child = crate::exact_child::ExactChild::spawn(UNWOUND, &env).unwrap();
        let outcome = child.finish(std::time::Instant::now() + Duration::from_secs(120));
        let crate::exact_child::Outcome::Crashed { signal, stderr, .. } = &outcome else {
            panic!("the child did not end by a signal: {outcome:?}");
        };
        assert_eq!(*signal, libc::SIGABRT, "the guard's abort: {stderr:?}");
        // The guard aborts with no word of its own. One panic, the turn's, stands in the child's error stream:
        // a second one, as of a destructor that panics during the unwind, would abort the process without it.
        let panics: Vec<&String> = (stderr.iter())
            .filter(|line| line.contains("panicked"))
            .collect();
        let one = matches!(panics.as_slice(), [turn] if turn.contains("panicked at"));
        assert!(one, "one panic ahead of the abort: {stderr:?}");
        let unwinds = "the reading's turn unwinds with its read outstanding";
        assert!(
            stderr.iter().any(|line| line.contains(unwinds)),
            "{stderr:?}"
        );
        let mark = |name: &str| std::fs::read_to_string(marks.path().join(name)).ok();
        assert_eq!(
            mark("outstanding").as_deref(),
            Some("1"),
            "one read was with the device when the reading unwound: {stderr:?}"
        );
        assert_eq!(
            mark("contained"),
            None,
            "no caller came back from the unwind"
        );
        assert_eq!(mark("second"), None, "the device took no second read");
        return;
    }
    let marks = std::env::var_os(UNWOUND_MARKS).expect("the parent's directory");
    let marks = std::path::PathBuf::from(marks);
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let fresh = shape().arena(TestPlatform::heap(4096));
    let (mut rig, doubled, mut owed, _) = owing(&setup, &arena, &fresh);
    let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
    let (attached, asked) = (Rc::clone(&devices), Rc::clone(&devices));
    rig.watch = Some(Box::new(move |control| {
        attached.borrow_mut().extend(control.cloned());
    }));
    let reads = move || -> usize {
        (asked.borrow().iter())
            .map(|control| control.accepted(Operation::Read))
            .sum()
    };
    let (at_turn, taken_then) = (marks.join("outstanding"), reads.clone());
    owed.turn = Box::new(move || {
        std::fs::write(&at_turn, taken_then().to_string()).unwrap();
        panic!("the reading's turn unwinds with its read outstanding");
    });
    let run = || Run {
        pattern: super::commands::counted(&acts()),
        ..Run::of(2)
    };
    let tenure = || hold::tenured(&mut rig, doubled, Arming::Owed(owed), By(&setup, run()));
    let contained = std::panic::catch_unwind(std::panic::AssertUnwindSafe(tenure));
    // Reached only where nothing ended the process: a caller that contained the unwind goes on, and its
    // tenure's reading submits to a driver again. Its turn marks the reads the device has taken by then.
    std::fs::write(marks.join("contained"), contained.is_err().to_string()).unwrap();
    let owed = recorded(&base(&setup.state), 2, Armed::Later(HELD, 1));
    let Ok(Arming::Owed(mut again)) = owed else {
        std::fs::write(marks.join("second"), "no reading is owed").unwrap();
        return;
    };
    let (at_turn, ticked) = (marks.join("second"), Rc::clone(&devices));
    again.turn = Box::new(move || {
        std::fs::write(&at_turn, reads().to_string()).unwrap();
        for control in ticked.borrow().iter() {
            control.tick(u32::MAX);
        }
    });
    let tenure = || {
        hold::tenured(
            &mut rig,
            Doubled::new(),
            Arming::Owed(again),
            By(&setup, run()),
        )
    };
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(tenure));
}

/// The second road's read of one unit through a driver. A whole read gives the device's bytes. A read the
/// driver refuses, one the device fails and one it cuts short give the reason or the count, and each ended
/// read returns its buffer to the pool. A read that unwinds with its command outstanding keeps the buffer out
/// of the pool, where the device may still write it, and refuses every later read. A device whose blocks do not
/// divide a piece is read by nothing, and a driver handed over with a command outstanding ends the read by a
/// panic at that command's completion.
#[test]
fn a_read_through_the_driver_gives_its_unit_or_its_refusal_and_keeps_an_outstanding_buffer() {
    let (mut disk, control) = attached(config_for(41));
    let arena = arena_with(1, 1);
    let unit = piece(7);
    control.write_device(2 * PIECE, &unit);
    let free = || arena.report(PoolKind::Maintenance).free;
    let before = free();
    let faulted = Cell::new(None::<DeviceFault>);
    let turn = || {
        if let Some(fault) = faulted.take() {
            control.fault(CommandToken::from_raw(0), fault);
        }
        control.tick(u32::MAX);
    };
    let mut into = Box::new([0_u8; PIECE]);
    // SAFETY: the attached driver holds no command, and nothing but the value submits to it while it lives.
    let mut driven = unsafe { Driven::over(&mut disk, &arena, &turn) };
    assert_eq!(driven.read(2 * UNIT, &mut into), Ok(PIECE));
    assert_eq!(into[..], unit[..], "the device's unit");
    control.refuse_next(SubmitRefusal {
        reason: RefusalReason::QueueFull,
        code: None,
    });
    let refused = driven.read(2 * UNIT, &mut into).unwrap_err();
    assert!(refused.contains("refused the read: QueueFull"), "{refused}");
    faulted.set(Some(DeviceFault::Status(DeviceStatus::Nvme(2))));
    let failed = driven.read(2 * UNIT, &mut into).unwrap_err();
    assert!(failed.contains("the device failed the read"), "{failed}");
    faulted.set(Some(DeviceFault::Short { units: 0 }));
    assert_eq!(driven.read(2 * UNIT, &mut into), Ok(0), "a short read");
    assert!(driven.read(512, &mut into).is_err(), "a start off a unit");
    let (mut odd, odd_control) = crate::storage::device::sim::sim(config_for(42));
    odd_control.set_block_size(8192);
    // SAFETY: the driver holds no command, and the value submits none to a device of these blocks.
    let mut blocked = unsafe { Driven::over(&mut odd, &arena, &turn) };
    let blocks = blocked.read(0, &mut into).unwrap_err();
    assert!(
        blocks.contains("8192-byte blocks reads no whole piece"),
        "{blocks}"
    );
    assert_eq!(free(), before, "each ended read returned its buffer");
    let unwinding = || panic!("a turn that unwinds");
    // SAFETY: each earlier read ended at its picked completion, so the driver holds no command. Behind the
    // read that unwinds, the case submits nothing to the driver and proves its stop ahead of the arena's drop.
    let mut driven = unsafe { Driven::over(&mut disk, &arena, &unwinding) };
    let read = std::panic::AssertUnwindSafe(|| driven.read(2 * UNIT, &mut into));
    assert!(std::panic::catch_unwind(read).is_err(), "the turn unwound");
    assert_eq!(control.outstanding(), 1, "the read is outstanding");
    assert_eq!(free(), before - 1, "its buffer stays out of the pool");
    let reads = control.accepted(Operation::Read);
    let again = driven.read(2 * UNIT, &mut into).unwrap_err();
    assert!(
        again.contains("an earlier read of the reading is outstanding"),
        "{again}"
    );
    assert_eq!(
        control.accepted(Operation::Read),
        reads,
        "no read behind the unwound one"
    );
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(disk.quiesce(), QuiesceStatus::Stopped);
    let (mut busy, busy_control) = attached(config_for(43));
    let pool = arena_with(1, 1);
    let other = pool.acquire(PoolKind::ReadResponse).unwrap();
    let memory = other.range(PIECE as u32).unwrap();
    let range = DeviceRange::new(0, PIECE as u32).unwrap();
    // SAFETY: the simulated device reaches the buffer only on this thread inside driver and control calls, and the buffer outlives the last pick.
    unsafe { busy.submit_read(CommandToken::from_raw(9), range, memory) }.unwrap();
    let ticking = || busy_control.tick(u32::MAX);
    // SAFETY: the driver's one command holds another token than the reading's. Behind the read that unwinds,
    // the case submits nothing to the driver and proves its stop ahead of the arena's drop.
    let mut driven = unsafe { Driven::over(&mut busy, &pool, &ticking) };
    let read = std::panic::AssertUnwindSafe(|| driven.read(2 * UNIT, &mut into));
    let unwound = std::panic::catch_unwind(read).unwrap_err();
    let said = unwound.downcast_ref::<&str>().copied().unwrap_or_default();
    assert!(
        said.contains("a command the reading did not submit"),
        "{said}"
    );
    busy_control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(busy.quiesce(), QuiesceStatus::Stopped);
    // The owner's adapter ends the process where a read through its driver unwinds, so nothing submits to that
    // driver behind such a read and its arena is never unmapped under the read's buffer.
    let source = include_str!("reading.rs");
    let wrap = &source[source.find("\n    fn wrap(").unwrap()..];
    let wrap = &wrap[..wrap.find("\n    }\n").unwrap()];
    let guard = wrap.find("let guard = AbortOnUnwind;");
    let reading = wrap.find("taken(&owed.dir");
    let ended = wrap.find("drop(guard);");
    assert!(
        guard.is_some() && guard < reading && reading < ended,
        "the reading stands under the guard: {wrap}"
    );
}

/// The writes record is bound to the start that created it: its header states the digest of that start's own
/// record. Beside another start's record at the writer's ordinal, which a start behind a wipe that left the
/// writes record would leave there, the record is no standing start's. The admission of a start and of an
/// owner refuses it, no reading replays it, and the check reads `check:reading` beside the whole report an
/// earlier reading left and beside the report of a reading made then. With the creating start's record back,
/// each of the three passes again.
#[test]
fn a_writes_record_is_held_to_the_start_record_of_the_start_that_created_it() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    std::fs::write(dir.join(WRITES), nine_pieces()).unwrap();
    state::publish(dir, READING, whole_report().filed().as_bytes()).unwrap();
    let (cell, later) = (passing_cell(), Armed::Later(HELD, 1));
    let stored: Vec<u8> = (0..9).flat_map(piece).collect();
    let admitted = || super::commands::written(later, &base(dir));
    let read = || {
        let reread = |settled: &[Judged]| observed(&mut Stored::of(&stored), settled);
        taken(dir, &start(2), Road::Kernel, reread).unwrap()
    };
    let check = || {
        let (result, _) = checked(dir, None, &cell);
        (result["ok"].clone(), result["reason_code"].clone())
    };
    let passed = (json!(false), json!(UNHELD));
    assert_eq!(admitted(), Ok(later), "the start that created the record");
    assert_eq!(check(), passed, "the start that created the record");
    // Another start that drew the ordinal 1: the same run, cycle and boot, and other clock readings.
    let another = start_record(&base(dir), 1, SECOND_BOOT, (2, None, None), true);
    state::publish(dir, &record_name("start", 1), another.as_bytes()).unwrap();
    let refused = admitted().expect_err("another start's record at the writer's ordinal");
    assert!(
        refused.contains("another start created it") && refused.ends_with(super::instant::WORDS),
        "{refused}"
    );
    let unread = (json!(false), json!(UNREAD));
    assert_eq!(check(), unread, "beside the report an earlier reading left");
    let report = read();
    assert_eq!((report.writer, report.settled), (None, 0), "no replay");
    let why = report.observed.unread.expect("the reason");
    assert!(why.contains("another start created it"), "{why}");
    assert_eq!(check(), unread, "beside the report of a reading made then");
    started(dir, 1);
    assert_eq!(admitted(), Ok(later), "the creating start's record again");
    let report = read();
    assert_eq!((report.writer, report.observed.read), (Some(1), 9));
    assert_eq!(check(), passed, "the creating start's record again");
}

/// The writes record's writer is the cycle's first tenure, and the cell's tenure records are the evidence of
/// which tenure that is. Where no record stands behind a start that entered a tenure, the record that tenure
/// began is lost or was never begun, and the two are not told apart: the admission of a later start and of
/// its owner begins no record in its place and is refused. So is it beside a tenure record there of another
/// cycle, which states a tenure this cycle cannot place. The cycle's first start, with no tenure below it,
/// is admitted, and so is a later start behind starts that entered none.
#[test]
fn a_start_behind_an_entered_tenure_with_no_writes_record_begins_none() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    started(dir, 1);
    started(dir, 2);
    let first = Armed::First(HELD);
    let by_owner = |ordinal: u64| super::commands::earlier(first, &base(dir), ordinal);
    let by_start = || super::commands::written(first, &base(dir));
    assert_eq!(by_owner(2), Ok(first), "behind a start that entered none");
    assert_eq!(by_start(), Ok(first), "behind starts that entered none");
    // The start 1 entered its tenure, and no writes record stands.
    tenured(dir, 1);
    let lost = "no cell-writes stands and the start 1 entered a tenure of this cycle";
    let refused = by_owner(2).expect_err("the owner of a start behind an entered tenure");
    assert!(
        refused.contains(lost) && refused.ends_with(super::instant::WORDS),
        "{refused}"
    );
    let refused = by_start().expect_err("a start behind an entered tenure");
    assert!(
        refused.contains(lost) && refused.ends_with(super::instant::WORDS),
        "{refused}"
    );
    for (armed, variable) in [
        (first, "KESTRIKE_CELL_INSTANT"),
        (Armed::Pointed(HELD), "KESTRIKE_CELL_POINT"),
    ] {
        let base = base(dir);
        let by_owner = super::commands::earlier(armed, &base, 2);
        for refused in [by_owner, super::commands::written(armed, &base)] {
            let refused = refused.expect_err("behind an entered tenure");
            let named = format!("{variable}: {lost}");
            assert!(refused.starts_with(&named), "{variable}: {refused}");
        }
    }
    assert_eq!(by_owner(1), Ok(first), "the cycle's first start itself");
    let elsewhere = Base {
        cycle: CYCLE + 1,
        ..base(dir)
    };
    let foreign = tenure_record(&elsewhere, 1);
    state::publish(dir, &record_name("tenure", 1), foreign.as_bytes()).unwrap();
    for refused in [by_owner(2), by_start()] {
        let refused = refused.expect_err("another cycle's tenure record below the start");
        assert!(
            refused.contains("a tenure record this cycle cannot place"),
            "{refused}"
        );
    }
}

/// A writes record whose writer stands behind an earlier entered tenure is not the cycle's first tenure's:
/// it states the later tenure's writes alone, over a device that may hold the earlier tenure's. No reading
/// replays it, though every piece it states reads back, and the check reads `check:reading` beside it. The
/// control: with no tenure ahead of its writer the same record replays, every piece is read and the check
/// passes.
#[test]
fn a_writes_record_whose_writer_stands_behind_an_entered_tenure_is_not_replayed() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    // The start 1 entered its tenure; the start 2 entered its own and left the record; the start 3 reads.
    tenured(dir, 1);
    tenured(dir, 2);
    started(dir, 3);
    let lines = (0..9).flat_map(|number| {
        [
            write(number, number * UNIT, &piece(number as u8)),
            completed(number, true),
        ]
    });
    let lines = std::iter::once(attach()).chain(lines);
    let lines: String = lines.map(|line| format!("{line}\n")).collect();
    std::fs::write(dir.join(WRITES), format!("{}{lines}", header(2).line())).unwrap();
    let stored: Vec<u8> = (0..9).flat_map(piece).collect();
    let read = || {
        let reread = |settled: &[Judged]| observed(&mut Stored::of(&stored), settled);
        taken(dir, &start(3), Road::Kernel, reread).unwrap()
    };
    let check = || {
        let (result, _) = checked(dir, None, &passing_cell());
        (result["ok"].clone(), result["reason_code"].clone())
    };
    let report = read();
    assert_eq!(
        (report.writer, report.settled, report.observed.read),
        (None, 0, 0),
        "no replay behind the start 1's tenure"
    );
    let why = report.observed.unread.expect("the reason");
    assert!(
        why.contains("the start 1 entered a tenure ahead of the start 2"),
        "{why}"
    );
    assert_eq!(check(), (json!(false), json!(UNREAD)));
    // The control: the start 1 entered no tenure, so the start 2 is the cycle's first tenure.
    std::fs::remove_file(dir.join(record_name("tenure", 1))).unwrap();
    let report = read();
    assert_eq!((report.writer, report.observed.read), (Some(2), 9));
    assert_eq!(check(), (json!(false), json!(UNHELD)));
}

/// A shorter completed write at a piece of an unresolved qualified write that no completed write stood
/// under takes that write's image of the piece with it. The record is a completed write of one piece over
/// the second piece, a qualified write of two pieces over both with no terminal, or with a completion that
/// states a failure, and a completed write of 512 bytes at the first piece. Compared alone, the second piece
/// would pass as it stood or as the qualified write's. The medium holds the last write's bytes at the first
/// piece and, at the second, the bytes the device held ahead of the first write, which the qualified write
/// states again: the completed first write is lost, and the piece reads as if the qualified write landed.
/// The record does not replay, the reading states nothing read and the check reads `check:reading`. The
/// same record with the last write over the whole first piece does not replay either.
#[test]
fn a_shorter_completed_write_at_a_fresh_piece_of_an_unresolved_unit_refuses_the_replay() {
    let (old, fresh, short) = (piece(0xa5), piece(0x21), [0xc3_u8; 512]);
    let unit = [&fresh[..], &old[..]].concat();
    assert!(
        qualified(0, unit.len() as u64),
        "a write the profile qualifies"
    );
    let stood = piece(0x5a);
    for terminal in [None, Some(completed(1, false))] {
        let mut lines = vec![
            write(0, UNIT, &stood),
            completed(0, true),
            write(1, 0, &unit),
        ];
        lines.extend(terminal.clone());
        lines.extend([write(2, 0, &short), completed(2, true)]);
        let scratch = Scratch::new();
        tenured(scratch.path(), 1);
        started(scratch.path(), 2);
        std::fs::write(scratch.path().join(WRITES), record(&lines)).unwrap();
        let image = [&short[..], &[0xee; PIECE - 512][..], &old[..]].concat();
        let (report, (ok, reason)) = read_back(scratch.path(), (0, &image), None);
        assert_eq!(
            (ok, reason.as_str()),
            (false, UNREAD),
            "the first write lost under the unit, terminal {terminal:?}: {report:?}"
        );
        assert_eq!((report.writer, report.observed.read), (None, 0));
        let why = report.observed.unread.unwrap();
        assert!(why.contains("a shorter piece over a settled one"), "{why}");
        // The last write as a whole piece: the unit's first piece is replaced, its second still unresolved.
        let whole = piece(0x33);
        let len = lines.len();
        lines[len - 2] = write(2, 0, &whole);
        let refused = replayed(&record(&lines)).unwrap_err();
        let part = "a write over part of a qualified write that is not resolved";
        assert!(refused.contains(part), "terminal {terminal:?}: {refused}");
    }
}

/// A write the driver refused keeps no charge on the replay's budget, however often the cache staged it
/// again: the wrapper states every attempt and its refusal, and the record of a tenure whose driver refused
/// one write many times replays inside a budget of that one write's pieces. A write with no refusal keeps
/// its charge.
#[test]
fn a_write_the_driver_refused_many_times_charges_the_replay_s_budget_once() {
    let bytes = pieces_of(0x40, 4);
    let attempts = 64_u64;
    let staged = (0..attempts).flat_map(|number| [write(number, 0, &bytes), refused(number)]);
    let taken = [write(attempts, 0, &bytes), completed(attempts, true)];
    let lines: Vec<Value> = staged.chain(taken).collect();
    // The fixture record states one attach; the budget holds the four pieces of one write, that attach and
    // the entries of the 65 write lines.
    let replay = replay_within(&record(&lines), (4, 1, 65));
    let replay = replay.unwrap_or_else(|why| panic!("{attempts} refused attempts: {why}"));
    let settled: Vec<Judged> = (bytes.chunks(PIECE).enumerate())
        .map(|(index, piece)| settled_as(attempts, index as u64 * UNIT, piece))
        .collect();
    assert_eq!(replay.judged(), settled, "the write the device took");
    // A write that was not refused keeps its charge: two outstanding writes of four pieces pass the budget.
    let both = [write(0, 0, &bytes), write(1, 4 * UNIT, &bytes)];
    let refused = replay_within(&record(&both), (4, 1, 65)).err();
    let refused = refused.expect("eight pieces under a budget of four");
    assert!(refused.contains("more than 4 pieces"), "{refused}");
}

/// The replay retains an entry for each write line, whatever the write's fate: a write the driver refused
/// gives the charge of its digests back and keeps its entry, since a later line names a write by its number.
/// So the count of write lines is a budget of its own beside the digests' and the attaches': a record of
/// writes that the driver each refused stays inside any budget of digests, and the first write line past
/// the budget of writes is refused with nothing grown, as a line past either other budget is. A line that
/// adds no write is still taken at the full budget. Through the replay, a record of as many write lines as
/// the budget replays, one more refuses it with the reason, and completed writes count as refused ones do.
#[test]
fn the_first_write_line_past_the_replay_s_budget_of_writes_is_refused_whatever_the_writes_fates() {
    let budget = (1, 1, 3);
    let bytes = piece(0x40);
    let mut retained = Retained::default();
    assert_eq!(retained.take(&attach(), budget), Ok(()));
    for number in 0..3 {
        let staged = retained.take(&write(number, 0, &bytes), budget);
        assert_eq!(staged, Ok(()), "the write {number}");
        let refusal = retained.take(&refused(number), budget);
        assert_eq!(refusal, Ok(()), "the refusal of the write {number}");
    }
    let full = retained.counts();
    assert_eq!(full, (3, 1, 0), "three refused writes' entries, no digest");
    let past = retained.take(&write(3, 0, &bytes), budget);
    assert_eq!(
        past,
        Err(Untaken::Over),
        "the fourth write line, inside the budget of digests"
    );
    assert_eq!(retained.counts(), full, "nothing grew");
    let read = json!({ "read": { "start": 0, "len": PIECE } });
    assert_eq!(retained.take(&read, budget), Ok(()), "a line of no write");
    assert_eq!(retained.counts(), full);
    // The same lines through the replay, behind the fixture record's one attach.
    let staged = |attempts: u64| -> Vec<Value> {
        let pairs = (0..attempts).flat_map(|number| [write(number, 0, &bytes), refused(number)]);
        pairs.collect()
    };
    let inside = replay_within(&record(&staged(3)), budget).unwrap();
    assert_eq!((inside.compared, inside.touched().len()), (0, 0));
    let over = replay_within(&record(&staged(4)), budget).err();
    let over = over.expect("a fourth write line past a budget of three");
    assert!(over.contains("more than 3 writes"), "{over}");
    let landed = [
        write(0, 0, &bytes),
        completed(0, true),
        write(1, 0, &bytes),
        completed(1, true),
    ];
    let over = replay_within(&record(&landed), (2, 1, 1)).err();
    let over = over.expect("a second completed write past a budget of one write line");
    assert!(over.contains("more than 1 writes"), "{over}");
}

/// The cases' scratch directory is of mode 0700 exactly under a base that has the set-group-ID bit, where a
/// `mkdir` of mode 0700 leaves a directory of mode 02700: the cell admits a state directory of exactly 0700,
/// and a case that hands its scratch directory to the check as the state directory would fail there.
#[test]
fn a_scratch_directory_under_a_set_group_id_base_is_of_mode_0700_exactly() {
    let outer = Scratch::new();
    let base = outer.path().join("base");
    std::fs::create_dir(&base).unwrap();
    std::fs::set_permissions(&base, std::fs::Permissions::from_mode(0o2700)).unwrap();
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(&base), 0o2700, "the base keeps its set-group-ID bit");
    let scratch = Scratch::under(&base);
    assert_eq!(mode(scratch.path()), 0o700, "the cell admits 0700 alone");
    // The check admits the scratch itself as a state directory: a reading laid there passes.
    let bytes = piece(7);
    let lines = [write(0, 0, &bytes), completed(0, true)];
    tenured(scratch.path(), 1);
    started(scratch.path(), 2);
    std::fs::write(scratch.path().join(WRITES), record(&lines)).unwrap();
    let (_, (ok, reason)) = read_back(scratch.path(), (0, &bytes), None);
    assert_eq!((ok, reason.as_str()), WHOLE);
}

/// A report's failed piece is one of the pieces it states read: the reads take the replay's plan in its
/// order, so a report that counts four pieces read and states the sixth as failed is no report of a reading
/// of the record, and neither is one whose failed piece is no piece of the plan. The check reads
/// `check:reading` beside each, and `check:completed-write` beside a report whose failed piece is among
/// the pieces it counts read.
#[test]
fn a_failed_piece_outside_the_pieces_a_report_states_read_is_no_report_of_the_record() {
    let failed = |piece: u64| Failed {
        write: piece,
        start: piece * UNIT,
        len: PIECE as u32,
        given: 0,
    };
    let (fifth, seventh) = (
        Some("the piece at byte 16384: Other errno 52"),
        Some("the piece at byte 24576: Other errno 52"),
    );
    let nowhere = Failed {
        start: 9 * UNIT,
        ..failed(8)
    };
    let rows = [
        ("the fourth of four read", 4, failed(3), fifth, UNSTORED),
        ("the sixth, with four read", 4, failed(5), fifth, UNREAD),
        ("the sixth of six read", 6, failed(5), seventh, UNSTORED),
        ("the last of nine read", 9, failed(8), None, UNSTORED),
        (
            "a piece of no plan, with nine read",
            9,
            nowhere,
            None,
            UNREAD,
        ),
    ];
    for (what, read, failed, unread, fact) in rows {
        let scratch = Scratch::new();
        let dir = &scratch.path().join("state");
        evidenced(dir, Some(&observing(read, Some(failed), unread)));
        let (result, _) = checked(dir, None, &passing_cell());
        assert_eq!(verdict(&result), (false, fact), "{what}");
    }
}

/// `judged_over` lays `lines` as the writes record of the start 1 in a scratch directory of its own, makes
/// the reading of the start 2 over a medium that holds `image` from byte 0 and gives only `count` bytes of
/// the unit at `start` where `short` states them, and returns its report with the gated check's verdict.
fn judged_over(
    lines: &[Value],
    image: &[u8],
    short: Option<(u64, usize)>,
) -> (Report, (bool, String)) {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    std::fs::write(dir.join(WRITES), record(lines)).unwrap();
    let mut medium = Stored::of(image);
    medium.short = short;
    let read = |plan: &[Judged]| observed(&mut medium, plan);
    let report = taken(dir, &start(2), Road::Kernel, read).unwrap();
    let (result, _) = checked(dir, None, &passing_cell());
    let (ok, reason) = verdict(&result);
    (report, (ok, reason.to_owned()))
}

/// The words of the refusal of a qualified write's unit that cannot be judged whole for a shared piece.
const SHARES: &str =
    "a qualified write of more than one piece that is not resolved and shares a piece";

/// An unresolved qualified write of more than one piece that stands over a settled piece and shares a piece
/// with another unresolved write of another image cannot be judged whole: the shared piece may hold the
/// other write's bytes whether or not the unit landed. The record is a completed write of one piece over
/// the second piece, a qualified write of two pieces over both with no terminal, or with a completion that
/// states a failure, whose second piece states the bytes the device held ahead of the first write, and a
/// last unresolved write over the first piece: 512 bytes with no terminal, a whole qualified piece with no
/// terminal, or that piece with a completion that states a failure. The medium holds the last write's bytes
/// at the first piece and the old bytes at the second: the completed first write is lost there. Judged
/// alone, the second piece would pass as the qualified write's image with nothing that shows the unit
/// landed. The record does not replay, the reading states nothing read with the rule named, and the check
/// reads `check:reading`.
#[test]
fn a_qualified_write_over_settled_pieces_that_shares_a_piece_with_another_unresolved_write_refuses_the_replay()
 {
    let (old, fresh, short, whole) = (piece(0xa5), piece(0x21), [0xc3_u8; 512], piece(0x33));
    let unit = [&fresh[..], &old[..]].concat();
    assert!(qualified(0, unit.len() as u64), "the premise");
    let stood = piece(0x5a);
    let partly = [&short[..], &[0xee; PIECE - 512][..]].concat();
    for terminal in [None, Some(completed(1, false))] {
        let lasts = [
            (
                "512 bytes with no terminal",
                vec![write(2, 0, &short)],
                &partly,
            ),
            (
                "a whole qualified piece with no terminal",
                vec![write(2, 0, &whole)],
                &whole,
            ),
            (
                "a whole qualified piece with a failed completion",
                vec![write(2, 0, &whole), completed(2, false)],
                &whole,
            ),
        ];
        for (what, last, first) in lasts {
            let mut lines = vec![
                write(0, UNIT, &stood),
                completed(0, true),
                write(1, 0, &unit),
            ];
            lines.extend(terminal.clone());
            lines.extend(last);
            let image = [&first[..], &old[..]].concat();
            let (report, (ok, reason)) = judged_over(&lines, &image, None);
            assert_eq!(
                (ok, reason.as_str()),
                (false, UNREAD),
                "the first write lost beside the unit, terminal {terminal:?}, {what}: {report:?}"
            );
            assert_eq!((report.writer, report.observed.read), (None, 0), "{what}");
            let why = report.observed.unread.unwrap();
            assert!(why.contains(SHARES), "{what}: {why}");
        }
    }
    // The qualified write over no settled piece is judged nowhere, so nothing is to refuse: its pieces
    // and the shared one are read and judged by nothing.
    let fresh_lines = [write(0, 0, &unit), write(1, 0, &whole)];
    let stated = replay(&record(&fresh_lines)).unwrap();
    let counts = (stated.compared, stated.unjudged, stated.overlapped);
    assert_eq!(counts, (0, 1, 1), "no settled piece under the unit");
}

/// A piece under two unresolved qualified writes that both state one new image over a completed one has
/// two images, the one it stood as and theirs, and is never read with no image. The record is a completed
/// write of one piece, a qualified write of other bytes there whose completion states a failure, and its
/// retry with no terminal. The two are identical writes and one unit. A device that holds the image the
/// piece stood as passes, one that holds the retried image passes, and one that holds a third image reads
/// `check:completed-write`.
#[test]
fn a_piece_under_two_qualified_writes_of_one_new_image_reads_as_it_stood_or_as_theirs_and_as_no_third()
 {
    let (stood, retried, third) = (piece(0x61), piece(0x62), piece(0x63));
    let lines = [
        write(0, 0, &stood),
        completed(0, true),
        write(1, 0, &retried),
        completed(1, false),
        write(2, 0, &retried),
    ];
    assert_eq!(lines[2]["qualified"], json!(true), "the premise");
    let rows = [
        ("the image it stood as", &stood, WHOLE),
        ("the retried image", &retried, WHOLE),
        ("a third image", &third, (false, UNSTORED)),
    ];
    for (what, held, verdict) in rows {
        let (report, (ok, reason)) = judged_over(&lines, held, None);
        assert_eq!((ok, reason.as_str()), verdict, "{what}: {report:?}");
        let counts = (report.settled, report.observed.read, report.overlapped);
        assert_eq!(counts, (1, 1, 0), "{what}: compared, and not counted apart");
        assert_eq!((&report.whole, &report.same), (&vec![1, 2], &Vec::new()));
    }
}

/// Unresolved qualified writes that are identical, by their start, their length and their digests, are one
/// unit: a failed write and its retry. The unit landed where one of them did, so the pieces read all as
/// they stood or all as the writes'. The record is a completed write of two pieces, a qualified write of
/// two other pieces over them whose completion states a failure, and its retry with no terminal. All old
/// and all new pass; either mix reads `check:completed-write`. A retry that differs in one piece is no
/// identical write: the two share their pieces, and the record does not replay.
#[test]
fn a_failed_qualified_write_and_its_identical_retry_are_judged_as_one_unit() {
    let (old, new) = (pieces_of(0x10, 2), pieces_of(0x20, 2));
    let lines = [
        write(0, 0, &old),
        completed(0, true),
        write(1, 0, &new),
        completed(1, false),
        write(2, 0, &new),
    ];
    assert_eq!(lines[2]["qualified"], json!(true), "the premise");
    let mixed = [&new[..PIECE], &old[PIECE..]].concat();
    let other = [&old[..PIECE], &new[PIECE..]].concat();
    let rows = [
        ("all as they stood", &old, WHOLE),
        ("all as the writes'", &new, WHOLE),
        ("the first piece new", &mixed, (false, UNSTORED)),
        ("the second piece new", &other, (false, UNSTORED)),
    ];
    for (what, held, verdict) in rows {
        let (report, (ok, reason)) = judged_over(&lines, held, None);
        assert_eq!((ok, reason.as_str()), verdict, "{what}: {report:?}");
        let counts = (report.settled, report.observed.read, report.overlapped);
        assert_eq!(counts, (2, 2, 0), "{what}");
        assert_eq!(report.whole, [1, 2], "{what}: one unit of both writes");
    }
    let differing = [&new[..PIECE], &piece(0x77)[..]].concat();
    let unlike = [&lines[..4], &[write(2, 0, &differing)]].concat();
    let refused = replayed(&record(&unlike)).unwrap_err();
    assert!(refused.contains(SHARES), "{refused}");
}

/// The facts of a second attach whose profile qualifies a write of 6,144 bytes: a unit of 12 sectors at a
/// granularity of 3.
fn odd_facts() -> AttachFacts {
    identify_fixture::facts(identify_fixture::Fields {
        awupf: 11,
        nsfeat: 0,
        nawupf: 0,
        nabo: 0,
        nabspf: 0,
        vendor: Some((11, 2, 0)),
        ..identify_fixture::EBS
    })
}

/// The shorter last piece of an unresolved qualified write lies under that write as its other pieces do: a
/// later write over that piece takes it out from under the write, and the record does not replay while
/// another piece of the write is unresolved. The record is a completed write of two pieces, a qualified
/// write of 6,144 bytes over them whose completion states a failure and whose first piece states the bytes
/// that stood ahead of the first write, and a later write over the second piece: one that completes whole,
/// or one of three pieces, which the profile does not qualify, that fails and opens it. The device holds
/// the old bytes at the first piece: the completed first write is lost there. With the tail out from under
/// it, the qualified write's first piece would pass alone as that write's image. The record does not
/// replay and the check reads `check:reading`.
#[test]
fn a_later_write_over_the_shorter_last_piece_of_an_unresolved_qualified_write_refuses_the_replay() {
    let odd = PersistenceProfile::derive(&odd_facts()).expect("the second attach's profile");
    let (first, old, tail) = (pieces_of(0x10, 2), piece(0xa5), [0x2b_u8; 2048]);
    let unit = [&old[..], &tail[..]].concat();
    let range = DeviceRange::new(0, unit.len() as u32).unwrap();
    assert!(odd.qualifies(range), "a unit of the second attach");
    let digests: Vec<String> = unit.chunks(PIECE).map(sha256_of).collect();
    let over = json!({
        "write": 1, "attach": 1, "start": 0, "len": unit.len(), "sha256": digests,
        "qualified": true,
    });
    let whole = piece(0x33);
    let (three, part) = (pieces_of(0x40, 3), "a write over part of a qualified write");
    let lasts = [
        (
            "a write that completes whole over the tail's piece",
            vec![write(2, UNIT, &whole), completed(2, true)],
        ),
        (
            "an unqualified write that fails over the tail's piece",
            vec![write(2, UNIT, &three), completed(2, false)],
        ),
    ];
    for (what, last) in lasts {
        let mut lines = vec![
            hold::attached(1, Some(&odd_facts())),
            write(0, 0, &first),
            completed(0, true),
            over.clone(),
            completed(1, false),
        ];
        lines.extend(last);
        let image = [&old[..], &whole[..], &three[PIECE..]].concat();
        let (report, (ok, reason)) = judged_over(&lines, &image, None);
        assert_eq!(
            (ok, reason.as_str()),
            (false, UNREAD),
            "the first write lost at the first piece, {what}: {report:?}"
        );
        let why = report.observed.unread.unwrap();
        assert!(why.contains(part), "{what}: {why}");
    }
    // The same qualified write with no later write over its tail does not replay either, for the tail
    // itself: the settled write's bytes behind it lie under no digest.
    let alone = [
        hold::attached(1, Some(&odd_facts())),
        write(0, 0, &first),
        completed(0, true),
        over,
        completed(1, false),
    ];
    let refused = replayed(&record(&alone)).unwrap_err();
    assert!(
        refused.contains("a shorter piece over a settled one"),
        "{refused}"
    );
}

/// An unresolved qualified write keeps its unit beside a piece it shares with another unresolved write
/// where every write over that piece states the image it stood as: the piece holds that image under every
/// order of landing, and tells nothing of either write. The record is a completed write of four pieces, a
/// qualified write over them whose completion states a failure and whose last piece states the bytes that
/// stood, and a qualified write of those bytes at the last piece whose completion states a failure. All
/// old and all new pass; the first piece new beside the second and third as they stood is a torn unit and
/// reads `check:completed-write`. A second record: two completed writes of one piece, a qualified write
/// of four pieces over both with no terminal whose first piece states what stood and whose second states
/// the bytes the device held ahead of the second completed write, and a qualified write of the first
/// piece's bytes there. A device that holds the old bytes at the second piece and other bytes behind did
/// not take the unit and lost the second completed write: `check:completed-write`.
#[test]
fn a_qualified_write_keeps_its_unit_beside_a_piece_shared_with_a_write_of_the_image_it_stood_as() {
    let (old, new) = (pieces_of(0x10, 4), pieces_of(0x20, 3));
    let last = &old[3 * PIECE..];
    let unit = [&new[..], last].concat();
    let lines = [
        write(0, 0, &old),
        completed(0, true),
        write(1, 0, &unit),
        completed(1, false),
        write(2, 3 * UNIT, last),
        completed(2, false),
    ];
    let qualified_lines = (&lines[2]["qualified"], &lines[4]["qualified"]);
    assert_eq!(qualified_lines, (&json!(true), &json!(true)), "the premise");
    let mixed = [&new[..PIECE], &old[PIECE..]].concat();
    let rows = [
        ("all as they stood", &old, WHOLE),
        ("all as the write's", &unit, WHOLE),
        ("the first piece new alone", &mixed, (false, UNSTORED)),
    ];
    for (what, held, verdict) in rows {
        let (report, (ok, reason)) = judged_over(&lines, held, None);
        assert_eq!((ok, reason.as_str()), verdict, "{what}: {report:?}");
        let counts = (report.settled, report.observed.read, report.overlapped);
        assert_eq!(counts, (4, 4, 0), "{what}");
        let lists = (&report.whole, &report.by_piece);
        assert_eq!(
            lists,
            (&vec![1], &vec![1, 2]),
            "{what}: the unit, and the shared piece"
        );
    }
    let (first, second, before) = (piece(0x51), piece(0x52), piece(0xa5));
    let over = [&first[..], &before[..], &pieces_of(0x60, 2)[..]].concat();
    let lost = [
        write(0, 0, &first),
        completed(0, true),
        write(1, UNIT, &second),
        completed(1, true),
        write(2, 0, &over),
        write(3, 0, &first),
    ];
    assert_eq!(lost[4]["qualified"], json!(true), "the premise");
    let image = [&first[..], &before[..], &pieces_of(0x70, 2)[..]].concat();
    let (report, (ok, reason)) = judged_over(&lost, &image, None);
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNSTORED),
        "the second completed write lost beside a unit that did not land: {report:?}"
    );
    let failed = report.observed.failed.expect("the second piece");
    assert_eq!((failed.write, failed.start), (1, UNIT));
    let landed = judged_over(&lost, &over, None).1;
    assert_eq!(landed, (false, UNHELD.to_owned()), "the unit landed");
}

/// Every piece of the plan is due at the most bytes a write of the record named there, and a read that gives
/// fewer is no read of it, also where a shorter completed write gives the piece an image. The record is
/// a write of three pieces, which the profile does not qualify, whose completion states a failure, and a
/// completed write of 512 bytes at the first piece. A road that gives the 512 right bytes of that piece and
/// no more leaves the reading unmade, as it does with no completed write there: `check:reading`, with the
/// two counts in the reason. The same road read whole passes. Where two writes name a piece with no image,
/// the greater count is due, whichever came last.
#[test]
fn a_read_short_of_the_most_bytes_a_write_named_at_a_piece_is_no_read_of_it() {
    let (failed, prefix) = (pieces_of(0x30, 3), [0x5c_u8; 512]);
    assert!(!qualified(0, failed.len() as u64), "the premise");
    let image = [&prefix[..], &failed[512..]].concat();
    let opened = [write(0, 0, &failed), completed(0, false)];
    let lines = [&opened[..], &[write(1, 0, &prefix), completed(1, true)]].concat();
    let stated = replay(&record(&lines)).unwrap();
    let due: Vec<(u64, u32)> = (stated.plan.iter())
        .map(|piece| (piece.start, piece.named))
        .collect();
    let whole = PIECE as u32;
    assert_eq!(due, [(0, whole), (UNIT, whole), (2 * UNIT, whole)]);
    assert_eq!(
        stated.compared, 1,
        "the first piece has an image of 512 bytes"
    );
    let names = "a read of 512 of the 4096 bytes the record names there";
    for (what, lines) in [
        ("behind a completed write of 512 bytes", &lines[..]),
        ("with no completed write", &opened[..]),
    ] {
        let (report, (ok, reason)) = judged_over(lines, &image, Some((0, 512)));
        assert_eq!(
            (ok, reason.as_str()),
            (false, UNREAD),
            "a road that gives the first 512 bytes alone, {what}: {report:?}"
        );
        assert_eq!(report.observed.failed, None, "{what}");
        let why = report.observed.unread.unwrap();
        assert!(why.contains(names), "{what}: {why}");
        let read_whole = judged_over(lines, &image, None).1;
        assert_eq!(read_whole, (false, UNHELD.to_owned()), "{what}, read whole");
    }
    // The bytes right as far as the image goes and wrong inside it: the image's failure, not a reading
    // left unmade.
    let wrong = [&[0x5d_u8; 512][..], &failed[512..]].concat();
    let (report, (ok, reason)) = judged_over(&lines, &wrong, Some((0, 512)));
    assert_eq!((ok, reason.as_str()), (false, UNSTORED), "{report:?}");
    // Two writes name a piece no completed write stands under, the longer one first.
    let named = [write(0, 0, &piece(0x71)), write(1, 0, &prefix)];
    let stated = replay(&record(&named)).unwrap();
    let due: Vec<Option<u32>> = stated.plan.iter().map(|piece| piece.due).collect();
    assert_eq!(due, [Some(whole)], "the greatest count a write named");
    for given in [512, 2048, PIECE - 1] {
        let (report, (ok, reason)) = judged_over(&named, &image, Some((0, given)));
        assert_eq!((ok, reason.as_str()), (false, UNREAD), "{given} bytes");
        let why = report.observed.unread.unwrap();
        let names = format!("a read of {given} of the 4096 bytes the record names there");
        assert!(why.contains(&names), "{why}");
    }
    let read_whole = judged_over(&named, &image, None).1;
    assert_eq!(read_whole, (false, UNHELD.to_owned()));
}

/// The plan reads the pieces it compares ahead of the pieces the record holds no image of, so a piece of
/// no image that the road does not give whole ends the reads behind every comparison. The record is a
/// write of three pieces with no terminal over space no write settled, which has no image, and a completed
/// write of one piece behind them. The road gives half of the first piece, and the device holds other
/// bytes than the completed write's: the reading finds the lost write, states the short read as what ended
/// it, and the check reads `check:completed-write` and no reading left unmade.
#[test]
fn a_lost_completed_write_is_found_ahead_of_a_piece_of_no_image_that_reads_short() {
    let (flying, stood) = (pieces_of(0x30, 3), piece(0x44));
    let lines = [
        write(0, 0, &flying),
        write(1, 3 * UNIT, &stood),
        completed(1, true),
    ];
    let stated = replay(&record(&lines)).unwrap();
    let order: Vec<u64> = stated.plan.iter().map(|piece| piece.start).collect();
    assert_eq!(
        order,
        [3 * UNIT, 0, UNIT, 2 * UNIT],
        "the compared piece first"
    );
    assert_eq!((stated.compared, stated.touched().len()), (1, 3));
    let image = [&flying[..], &piece(0x45)[..]].concat();
    let (report, (ok, reason)) = judged_over(&lines, &image, Some((0, 2048)));
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNSTORED),
        "a lost write behind a piece that reads short: {report:?}"
    );
    let observed = report.observed;
    let failed = observed.failed.expect("the completed write's piece");
    assert_eq!((failed.write, failed.start), (1, 3 * UNIT));
    assert_eq!((observed.read, observed.touched), (1, 0));
    let why = observed.unread.expect("the short read ended the reads");
    assert!(why.contains("a read of 2048 of the 4096 bytes"), "{why}");
}

/// A write that the profile does not qualify and that fails over a piece of an unresolved qualified write
/// opens that piece and takes it out from under the write, as a write that completes over it does. The
/// record is a completed write of two pieces, a qualified write of two pieces over them with no terminal,
/// and a write of three pieces from the second piece on whose completion states a failure. With its second
/// piece opened, the qualified write's first piece would pass alone as that write's image. The record does
/// not replay and the check reads `check:reading`.
#[test]
fn an_unqualified_write_that_fails_over_a_piece_of_an_unresolved_qualified_write_refuses_the_replay()
 {
    let (old, new, three) = (pieces_of(0x10, 2), pieces_of(0x20, 2), pieces_of(0x40, 3));
    let lines = [
        write(0, 0, &old),
        completed(0, true),
        write(1, 0, &new),
        write(2, UNIT, &three),
        completed(2, false),
    ];
    let flags = (&lines[2]["qualified"], &lines[3]["qualified"]);
    assert_eq!(flags, (&json!(true), &json!(false)), "the premise");
    let image = [&new[..PIECE], &three[..]].concat();
    let (report, (ok, reason)) = judged_over(&lines, &image, None);
    assert_eq!(
        (ok, reason.as_str()),
        (false, UNREAD),
        "a unit with one piece opened: {report:?}"
    );
    let why = report.observed.unread.unwrap();
    let part = "a write over part of a qualified write that is not resolved";
    assert!(why.contains(part), "{why}");
}

/// READ-FIRST, the cut: behind a failed publish the reading cuts what it opened at the report's name only
/// where that is a regular file the name holds alone. A report that an operator kept by a hard link outside
/// the state directory is one file under two names, and a cut through the report's name would empty the kept
/// copy. The publish here fails at its file's sync, ahead of its rename, so the entry at the name is the
/// earlier reading's report, which the kept name holds too: the kept copy keeps its bytes, the cut is told
/// as not made, the name comes away and the check reads `check:reading`. Where the removal fails as well,
/// the entry stays uncut at the name with no proof of a publish, and the reading's error states that an
/// entry may stand, by which the start goes no further.
#[test]
fn a_failed_publish_cuts_no_report_that_another_name_holds_too() {
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    state_dir(&dir);
    tenured(&dir, 1);
    started(&dir, 2);
    let bytes = piece(3);
    let lines = [write(0, 0, &bytes), completed(0, true)];
    std::fs::write(dir.join(WRITES), record(&lines)).unwrap();
    let read = |settled: &[Judged]| observed(&mut Stored::of(&bytes), settled);
    let failing = |outcomes: Vec<(RecordStep, Scripted)>| {
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let taken = taken(&dir, &start(2), Road::Kernel, read);
        SCRIPT.take();
        taken.expect_err("the publish failed")
    };
    let earlier = taken(&dir, &start(2), Road::Kernel, read).unwrap();
    let kept = scratch.path().join("kept-reading");
    std::fs::hard_link(dir.join(READING), &kept).unwrap();
    let unsynced = failing(vec![(RecordStep::FileSync, Scripted::Errno(libc::EIO))]);
    assert_eq!(
        std::fs::read_to_string(&kept).unwrap(),
        earlier.filed(),
        "the report kept by a hard link keeps its bytes: {unsynced:?}"
    );
    let cut = unsynced.voided.as_ref().map_err(io::Error::kind);
    assert_eq!(cut, Err(io::ErrorKind::InvalidInput), "{unsynced:?}");
    assert!(unsynced.removed.is_ok(), "{unsynced:?}");
    assert!(!unsynced.stands(), "the name came away: {unsynced:?}");
    assert_eq!(standing(&dir), Ok(None), "no report stands at the name");
    let (result, tags) = checked(&dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD));
    assert_eq!(tags, ["RESULT", "CLOCK"]);
    // The kept report at the name again, and a removal that fails behind the publish: the entry stays as it
    // stood, uncut, and the reading's error states that an entry may stand.
    std::fs::hard_link(&kept, dir.join(READING)).unwrap();
    let stuck = failing(vec![
        (RecordStep::FileSync, Scripted::Errno(libc::EIO)),
        (RecordStep::Unlink, Scripted::Errno(libc::EACCES)),
    ]);
    let (cut, removed) = (
        stuck.voided.as_ref().map_err(io::Error::kind),
        stuck.removed.as_ref().map_err(io::Error::kind),
    );
    assert_eq!(cut, Err(io::ErrorKind::InvalidInput), "{stuck:?}");
    assert_eq!(removed, Err(io::ErrorKind::PermissionDenied), "{stuck:?}");
    assert!(stuck.stands(), "an entry may stand: {stuck:?}");
    for name in [kept.clone(), dir.join(READING)] {
        let held = std::fs::read_to_string(&name).unwrap();
        assert_eq!(held, earlier.filed(), "{name:?} keeps its bytes");
    }
    // The control: the same failures over a report that the name holds alone cut it to no byte.
    std::fs::remove_file(&kept).unwrap();
    let alone = failing(vec![
        (RecordStep::FileSync, Scripted::Errno(libc::EIO)),
        (RecordStep::Unlink, Scripted::Errno(libc::EACCES)),
    ]);
    assert!(alone.voided.is_ok() && !alone.stands(), "{alone:?}");
    let entry = std::fs::read(dir.join(READING)).expect("the entry whose removal failed");
    assert_eq!(entry.len(), 0, "cut to no byte");
}

/// One reader takes a record's header, under the bound of a line, and each reader of a record's bytes uses
/// it: the replay, and the owner's look at the record a report states ([`reading::owed`]). A record whose
/// first line passes that bound gives neither a header, and neither decodes the line. The owner's look is
/// measured by what its thread allocates: a decode of a line allocates at least the line's bytes, and the
/// look at a record whose first line passes the bound allocates no more than the look at a record of as
/// many bytes whose first line is three bytes and no header. The first line here is a header's with one
/// member more, of twice the bound.
#[test]
fn a_first_line_past_the_bound_of_a_line_is_decoded_by_no_reader_of_the_record() {
    let scratch = Scratch::new();
    let dir = scratch.path().join("state");
    let unread = observing(4, None, Some("the piece at byte 16384: Other errno 52"));
    evidenced(&dir, Some(&unread));
    let owed = reading::owed(&dir, &start(2));
    assert!(owed.is_some(), "beside the record the report states");
    let pad = 2 * hold::LINE_LIMIT;
    let member = format!("{{\"pad\":\"{}\",", "a".repeat(pad));
    let long = header(1).line().replacen('{', &member, 1).into_bytes();
    assert!(long.ends_with(b"}\n") && !long[..hold::LINE_LIMIT].contains(&b'\n'));
    let short = [b"{}\n".as_slice(), &vec![b'a'; long.len() - 3]].concat();
    let looked = |record: &[u8]| {
        std::fs::write(dir.join(WRITES), record).unwrap();
        let before = crate::instrument::allocated_bytes();
        let owed = reading::owed(&dir, &start(2));
        let allocated = crate::instrument::allocated_bytes().wrapping_sub(before);
        assert!(
            owed.is_none(),
            "a record with no header is none a report states"
        );
        allocated
    };
    let (bounded, passing) = (looked(&short), looked(&long));
    assert!(
        passing < bounded + hold::LINE_LIMIT,
        "the look decodes no first line past the bound: it allocated {passing} bytes, and {bounded} over \
         a record of as many bytes with a short first line"
    );
    let before = crate::instrument::allocated_bytes();
    let replayed = replay(&long).map(|replay| replay.header);
    let allocated = crate::instrument::allocated_bytes().wrapping_sub(before);
    let refused = format!("{WRITES} opens with no header of the record");
    assert_eq!(replayed, Err(refused), "the replay refuses the record");
    assert!(
        allocated < hold::LINE_LIMIT,
        "the replay: {allocated} bytes"
    );
    // Both take the header through the one reader, and neither decodes a first line by itself.
    let source = include_str!("reading.rs");
    assert_eq!(source.matches("Header::parse(").count(), 0, "one reader");
    for reader in ["\npub(crate) fn replay_within(", "\nfn recorded_as("] {
        let body = &source[source.find(reader).unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        assert_eq!(body.matches("Header::of(").count(), 1, "{reader}: {body}");
    }
}

/// The cell's owner writes its open, ready, took and end records of a start only behind that start's tenure
/// record, a gated owner twelve more: its endings record, its recording disk's five, its instant, loaded, successor,
/// returned and gated records and its record of its last status; and the fixture owner one more, its hold record.
/// No other command writes them. So one of them that stands at an earlier start with no tenure record is what is
/// left of a tenure whose own record is gone, and the first-tenure rule takes it as an entered tenure: the device
/// may hold that tenure's writes. For each of the seventeen, standing alone, those of the gated owner and the fixture
/// owner as an empty entry, and the status and hold records as one that ends in a cut line too: a start and an
/// owner that find no writes record begin none behind it; a record whose writer stands behind it is
/// not replayed; and neither is a record with such a start between its writer and the reading. Each control
/// is the same history with the entry away, which is admitted and replays: every fact of the reading passes, and the
/// check then fails on the held unit alone, since these records state no hold ([`WHOLE`]).
#[test]
fn an_owner_s_record_that_stands_with_no_tenure_record_is_an_entered_tenure() {
    use super::super::cell::commands::{refusal as refused_open, took_record};
    use super::super::cell::exercise::{Ended, end_record, open_record};
    use super::super::cell::units::ready_record;
    const ROWS: usize = 19;
    let left = |dir: &Path, ordinal: u64| -> [(&str, String); ROWS] {
        let base = base(dir);
        [
            ("open", open_record(&base, ordinal, &refused_open("host"))),
            ("ready", ready_record(&base, ordinal, &"ab".repeat(32))),
            ("took", took_record(ordinal, SECOND_BOOT)),
            ("end", end_record(&base, ordinal, Ended::Failed)),
            ("endings", String::new()),
            ("pending", String::new()),
            ("fence", String::new()),
            ("overwrite", String::new()),
            ("readback", String::new()),
            ("late", String::new()),
            ("instant", String::new()),
            ("loaded", String::new()),
            ("successor", String::new()),
            ("returned", String::new()),
            ("gated", String::new()),
            ("status", String::new()),
            ("status", "{\"form\":1,\"run\":\"made".to_owned()),
            ("hold", String::new()),
            ("hold", "{\"form\":1,\"run\":\"made".to_owned()),
        ]
    };
    let stored: Vec<u8> = (0..9).flat_map(piece).collect();
    let read = |dir: &Path| {
        let reread = |settled: &[Judged]| observed(&mut Stored::of(&stored), settled);
        taken(dir, &start(3), Road::Kernel, reread).unwrap()
    };
    let check = |dir: &Path| {
        let (result, _) = checked(dir, None, &passing_cell());
        (result["ok"].clone(), result["reason_code"].clone())
    };
    let (whole, unread) = (
        (json!(WHOLE.0), json!(WHOLE.1)),
        (json!(false), json!(UNREAD)),
    );
    let first = Armed::First(HELD);
    for at in 0..ROWS {
        // The start 1 left one record of its owner's and no tenure record; the start 2 finds no writes record.
        let scratch = Scratch::new();
        let dir = scratch.path();
        started(dir, 1);
        started(dir, 2);
        let (kind, line) = left(dir, 1)[at].clone();
        let entry = dir.join(record_name(kind, 1));
        let by_owner = || super::commands::earlier(first, &base(dir), 2);
        let by_start = || super::commands::written(first, &base(dir));
        assert_eq!(
            by_owner(),
            Ok(first),
            "{kind}: behind a start that left none"
        );
        assert_eq!(
            by_start(),
            Ok(first),
            "{kind}: behind starts that left none"
        );
        state::publish(dir, &record_name(kind, 1), line.as_bytes()).unwrap();
        let lost = "no cell-writes stands and the start 1 entered a tenure of this cycle";
        for refused in [by_owner(), by_start()] {
            let refused = refused.expect_err("behind an owner's record of an earlier start");
            assert!(
                refused.contains(lost) && refused.ends_with(super::instant::WORDS),
                "{kind}: {refused}"
            );
        }
        // The start 2 entered its tenure and left the writes record; the start 3 reads.
        tenured(dir, 2);
        started(dir, 3);
        let lines = (0..9).flat_map(|number| {
            [
                write(number, number * UNIT, &piece(number as u8)),
                completed(number, true),
            ]
        });
        let lines = std::iter::once(attach()).chain(lines);
        let lines: String = lines.map(|line| format!("{line}\n")).collect();
        std::fs::write(dir.join(WRITES), format!("{}{lines}", header(2).line())).unwrap();
        let report = read(dir);
        let counts = (report.writer, report.settled, report.observed.read);
        assert_eq!(counts, (None, 0, 0), "{kind}: no replay behind the start 1");
        let why = report.observed.unread.expect("the reason");
        let ahead = "the start 1 entered a tenure ahead of the start 2";
        assert!(why.contains(ahead), "{kind}: {why}");
        assert_eq!(check(dir), unread, "{kind}");
        std::fs::remove_file(&entry).unwrap();
        let report = read(dir);
        assert_eq!(
            (report.writer, report.observed.read),
            (Some(2), 9),
            "{kind}"
        );
        assert_eq!(check(dir), whole, "{kind}: with the entry away");
        // The start 1 entered its tenure and left the writes record; the start 2 left one record of its
        // owner's and no tenure record; the start 3 reads.
        let scratch = Scratch::new();
        let dir = scratch.path();
        tenured(dir, 1);
        started(dir, 2);
        started(dir, 3);
        std::fs::write(dir.join(WRITES), nine_pieces()).unwrap();
        let (_, line) = left(dir, 2)[at].clone();
        state::publish(dir, &record_name(kind, 2), line.as_bytes()).unwrap();
        let report = read(dir);
        let counts = (report.writer, report.settled, report.observed.read);
        assert_eq!(counts, (None, 0, 0), "{kind}: no replay behind the start 2");
        let why = report.observed.unread.expect("the reason");
        let behind = "the start 2 entered a tenure behind the record";
        assert!(why.contains(behind), "{kind}: {why}");
        assert_eq!(check(dir), unread, "{kind}");
        std::fs::remove_file(dir.join(record_name(kind, 2))).unwrap();
        let report = read(dir);
        assert_eq!(
            (report.writer, report.observed.read),
            (Some(1), 9),
            "{kind}"
        );
        assert_eq!(check(dir), whole, "{kind}: with the entry away");
    }
}

/// ONE-ARM: a gated command observes the arm's word once and hands its two readers the one value. The
/// provider here answers one arm at its first call and the other at each later one. Through the check's
/// composition, the cell's check reads the arm from the words it is handed, as the cell's reader of an
/// exercise does, and gets the arm the case judged by: under a first answer of `control` the case reads no
/// reading and prints the verdict a control check gave, and under a first answer of `event` it judges the
/// reading beside an event check's verdict; the provider is asked once either way. A check that asked again
/// would print, with no `READING` line, the passing verdict that the cell's check gave under the event arm.
/// The start and the owner observe the word in their one composition, behind the crash's read and ahead of
/// the cell's command, whose reader of the exercise and whose kind's reader then take the one value.
#[test]
fn a_gated_command_reads_the_arm_once_for_the_cell_s_reader_and_its_own() {
    use super::super::cell::commands::Var;
    use super::super::cell::inputs::Reader;
    use super::check::check_under;
    let (cell, whole) = (passing_cell(), whole_report());
    let root = Scratch::new();
    let path = root.path().join("state");
    evidenced(&path, Some(&whole));
    let given = words(&path, None);
    let changing = |asked: &Cell<u32>, first: &str, later: &str, name: &str| match name {
        "KESTRIKE_CELL_ARM" => {
            asked.set(asked.get() + 1);
            let word = if asked.get() == 1 { first } else { later };
            Some(OsString::from(word))
        }
        name => given(name),
    };
    let rows: [(&str, &str, Arm, &[&str]); 2] = [
        ("control", "event", Arm::Control, &["RESULT", "CLOCK"]),
        (
            "event",
            "control",
            Arm::Event,
            &["RESULT", "CLOCK", READING_TAG],
        ),
    ];
    for (first, later, arm, tags) in rows {
        let (asked, read) = (Cell::new(0), Cell::new(None));
        let var = |name: &str| changing(&asked, first, later, name);
        let stand_in = |var: Var<'_>, printed: &mut Vec<u8>, seen: &Witness| {
            // As the cell's reader of an exercise reads the arm, from the words the check hands it.
            let word = Reader(var).set("ARM").unwrap();
            read.set(Arm::parse(word.as_deref()));
            celled(&path, &cell)(printed, seen)
        };
        let mut out = Vec::new();
        let ended = check_under(&var, own_euid(), stand_in, &mut out);
        assert_eq!(ended, 0, "{first} first");
        let (result, printed) = lines_of(out);
        assert_eq!(
            read.get(),
            Some(arm),
            "{first} first: the arm the cell's check read"
        );
        assert_eq!(asked.get(), 1, "{first} first: the arm is asked for once");
        // Under the control arm the check reads no reading and prints the cell's own verdict.
        let printed_as = if arm == Arm::Control {
            (true, "Warm")
        } else {
            WHOLE
        };
        assert_eq!(verdict(&result), printed_as, "{first} first");
        assert_eq!(printed, tags, "{first} first: the lines of that arm");
    }
    let asked = Cell::new(0);
    let var = |name: &str| changing(&asked, "control", "event", name);
    let seen = super::instant::once(&var, Reader::name(super::instant::ARM));
    let named = super::instant::named(&seen);
    assert_eq!(named, Ok(None), "the writes record's reader: control");
    let word = Reader(&seen).set("ARM").unwrap();
    let exercised = Arm::parse(word.as_deref());
    assert_eq!(exercised, Some(Arm::Control), "the cell's reader");
    assert_eq!(asked.get(), 1, "one observation serves both readers");
    let source = include_str!("commands.rs");
    let composed = [
        ("pub(crate) fn owner_under(", "commands::owner_by("),
        ("pub(crate) fn start_kinded<", "commands::start_by("),
    ];
    for (command, cell_s) in composed {
        let (_, body) = source.split_once(command).unwrap();
        let (body, _) = body.split_once("\n}\n").unwrap();
        let steps = [
            "Given::launching(&instant::crash_words(var))",
            "let var: Var<'_> = &instant::once(var, Reader::name(instant::ARM));",
            cell_s,
        ];
        let places = steps.map(|step| body.find(step).unwrap_or_else(|| panic!("{step}")));
        assert!(places.is_sorted(), "{command}: {places:?}");
        let observed = body.matches("Reader::name(instant::ARM)").count();
        assert_eq!(observed, 1, "{command}: one observation of the arm");
    }
}

/// The attached road is owed only by a report that states the record its reading replayed. The kernel road
/// here meets a record that ends in a whole line that is no line of its table: the record does not replay,
/// and the report states the reason and no record. The record is then cut back to its header and its attach
/// line, which replay and settle nothing, ahead of the owner's look at what it owes or behind it. Either way
/// the owner owes no reading through its driver: its tenure publishes no report, the kernel road's refusal
/// stands as it was, and the check reads `check:reading`. Owed with no record to be held to, the reading
/// through the driver would replay the cut record, and its report of no piece to read would pass.
#[test]
fn a_record_cut_back_behind_a_kernel_replay_that_failed_leaves_the_refusal_and_no_passing_report() {
    for behind in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let fresh = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let (_, doubled) = interrupted(&setup, &mut rig);
        let dir = setup.state.as_path();
        let whole = std::fs::read(dir.join(WRITES)).unwrap();
        assert!(whole.ends_with(b"\n"), "the tenure's record ends whole");
        let formless = format!("{}\n", json!({ "held": 0 }));
        let unreplayed = [whole.as_slice(), formless.as_bytes()].concat();
        std::fs::write(dir.join(WRITES), &unreplayed).unwrap();
        let scratch = Scratch::new();
        let host = hosted(&scratch);
        let medium = rig.media.borrow().clone();
        let refusing = prebind(&host, &medium, Fault::Refused);
        bound(&setup, &scratch, &host, Some(refusing));
        let kernel = standing(dir).unwrap().expect("the start's report");
        let stated = (kernel.road, kernel.writer, kernel.writes.as_deref());
        assert_eq!(stated, (Road::Kernel, None, None), "{kernel:?}");
        let why = kernel.observed.unread.as_deref().expect("the refusal");
        assert!(why.contains("is no line of the record"), "{why}");
        let owes = |dir: &Path| recorded(&base(dir), 2, Armed::Later(HELD, 1)).unwrap();
        let ahead = owes(dir);
        // The record's first two lines: its header and the line of its one attach.
        let kept: Vec<&[u8]> = (whole.split_inclusive(|byte| *byte == b'\n'))
            .take(2)
            .collect();
        let cut = kept.concat();
        let replays = replay(&cut).unwrap();
        let counts = (replays.compared, replays.profiles.len());
        assert_eq!(counts, (0, 1), "a header and an attach line settle nothing");
        std::fs::write(dir.join(WRITES), &cut).unwrap();
        let arming = match behind {
            true => ahead,
            false => owes(dir),
        };
        let owed = matches!(arming, Arming::Owed(_));
        let mut rig = rebooted(&rig, &fresh);
        let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
        let (attached, ticked) = (Rc::clone(&devices), Rc::clone(&devices));
        rig.watch = Some(Box::new(move |control| {
            attached.borrow_mut().extend(control.cloned());
        }));
        let arming = match arming {
            Arming::Owed(mut owed) => {
                owed.turn = Box::new(move || {
                    for control in ticked.borrow().iter() {
                        control.tick(u32::MAX);
                    }
                });
                Arming::Owed(owed)
            }
            other => other,
        };
        let run = Run {
            pattern: super::commands::counted(&acts()),
            ..Run::of(2)
        };
        let (second, _) = hold::tenured(&mut rig, doubled, arming, By(&setup, run));
        assert_ne!(second.open, Opened::Refused, "{second:?}");
        let cut = match behind {
            true => "behind the owner's look",
            false => "ahead of it",
        };
        let stands = standing(dir).unwrap().expect("a report");
        let (result, _) = checked(dir, None, &passing_cell());
        assert_eq!(
            verdict(&result),
            (false, UNREAD),
            "cut {cut}: no passing report stands in the place of the kernel road's refusal: {stands:?}"
        );
        assert_eq!(stands, kernel, "cut {cut}: the refusal stands as it was");
        assert!(!owed, "cut {cut}: a report that states no record owes none");
    }
}

/// The start reads its reading's admission once, at the end of its wait: ahead of its look at what the
/// reading's thread noted and ahead of the report's publish. The thread here stands inside the read of its
/// second piece when both parts of the start's wait end with no answer. The case lets that read go inside
/// the report's publish, at the first step of it, and holds the publish there until the thread has ended:
/// the read gave the piece with other bytes than its write's, and the thread noted the failed piece, let
/// the node go and gave its admission back, each ahead of the publish's end. The report holds what the
/// reads had observed when the wait ended, one piece and none failed, with the reason that the thread may
/// hold the node, and the reading refuses the bind by the admission that was out then. A start that read
/// the admission behind the publish would find it given back: its bind would go on beside a report with
/// no failed piece, which leaves the reading owed to the start's owner.
#[test]
fn a_read_that_returns_inside_the_publish_refuses_the_bind_by_the_admission_at_the_wait_s_end() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let bytes = [piece(3), piece(4), piece(5)].concat();
    let lines = [write(0, 0, &bytes), completed(0, true)];
    let mut other = bytes.clone();
    other[PIECE] ^= 1;
    let scratch = Scratch::new();
    let (host, state) = (hosted(&scratch), scratch.path().join("state"));
    state_dir(&state);
    tenured(&state, 1);
    started(&state, 2);
    std::fs::write(state.join(WRITES), record(&lines)).unwrap();
    let (reading, asked) = three_pieces(&host, &other, Second::Outstanding);
    // The reading's thread names itself at its open of the node, by its entry among the process's tasks:
    // the entry goes with the thread, behind the thread's release of its admission and its answer.
    let (naming, named) = mpsc::channel();
    let (opening, naming) = (Arc::clone(&reading.open), Mutex::new(naming));
    let open: Open = Arc::new(move |path: &Path| {
        let own = std::fs::read_link("/proc/thread-self").ok();
        let entry = own.map(|own| Path::new("/proc").join(own));
        naming.lock().unwrap().send(entry).unwrap();
        opening(path)
    });
    // The count of the parts of the start's wait that have ended.
    let parts = Arc::new(AtomicUsize::new(0));
    let (waiting, ended) = (Arc::clone(&reading.wait), Arc::clone(&parts));
    let wait: Wait = Arc::new(move |answer: &mpsc::Receiver<Observed>, bound: Duration| {
        let answered = waiting(answer, bound);
        ended.fetch_add(1, Ordering::SeqCst);
        answered
    });
    let reading = Prebind {
        open,
        wait,
        ..reading
    };
    let Asked {
        release,
        ended: node,
        starts,
    } = asked;
    // What the publish's first step found and did: the parts of the wait that had ended, whether the node
    // was let go behind the read it let go, and whether the thread ended.
    let stepped = Rc::new(Cell::new(None));
    let (at_step, mut held) = (Rc::clone(&stepped), Some((release, node, named)));
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |_| {
            let Some((release, node, named)) = held.take() else {
                return;
            };
            let patience = Duration::from_secs(20);
            let waited = parts.load(Ordering::SeqCst);
            release.send(()).unwrap();
            let let_go = node.recv_timeout(patience) == Err(mpsc::RecvTimeoutError::Disconnected);
            let entry = named.recv_timeout(patience).ok().flatten();
            let until = std::time::Instant::now() + patience;
            let gone = entry.is_some_and(|entry| {
                while entry.exists() && std::time::Instant::now() < until {
                    std::thread::yield_now();
                }
                !entry.exists()
            });
            at_step.set(Some((waited, let_go, gone)));
        }),
    }));
    let refused = reading.read(&host, &state, SERIAL);
    let script = SCRIPT.take().expect("the script");
    assert!(!script.reached.is_empty(), "the report's publish ran");
    assert_eq!(
        stepped.get(),
        Some((2, true, true)),
        "inside the publish, behind both parts of the wait, the read returned and the thread ended"
    );
    assert_eq!(
        *starts.lock().unwrap(),
        [0, UNIT],
        "no read behind the wait"
    );
    let report = standing(&state).unwrap().expect("the start's report");
    let observed = (report.observed.read, report.observed.failed.clone());
    assert_eq!(
        observed,
        (1, None),
        "what the reads had observed by the wait's end"
    );
    let why = report.observed.unread.as_deref().expect("the reason");
    assert!(why.contains("it may hold the node"), "{why}");
    let refused = refused.expect(
        "the bind goes on beside a report that holds no failed piece, and the thread's last read \
         observed one",
    );
    assert!(
        refused.contains(READING) && refused.contains("still holds its admission"),
        "the admission that was out at the end of the wait refuses the bind: {refused}"
    );
    let (result, _) = checked(&state, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD));
}

/// The reading's thread notes each read it made, the read that ends its reads among them, ahead of
/// giving its admission back, so a start whose wait ends with no answer and finds the admission given
/// back holds in the note what the thread read last. A landed hold over fresh space names a piece that
/// the record's plan names too, with no image. The node gives that piece one byte short: no read of the
/// plan's piece, which ends the reads, and a read of the held unit's piece, which reads torn. The case's
/// wait takes the thread's answer off the channel in its first part and hands the start none in either:
/// for the start, the wait ended behind the thread's release of its admission and ahead of its answer.
/// The report states the unit with its short read as torn and the reads' own reason, the bind is not
/// refused, and the start's owner owes no reading through its driver, which would ask the device for
/// the piece again and put what it then gave in the short read's place.
#[test]
fn a_short_read_that_ends_the_reads_is_noted_ahead_of_the_thread_s_release_and_is_not_read_again() {
    let landed = Instant::SegmentLanded;
    let (at, new) = ((FIRST_SLOT_UNIT + 3) * UNIT, piece(7));
    let lines = [
        write(0, 0, &piece(3)),
        completed(0, true),
        write(1, at, &new),
    ];
    let scratch = Scratch::new();
    let (host, state) = (hosted(&scratch), scratch.path().join("state"));
    state_dir(&state);
    tenured(&state, 1);
    started(&state, 2);
    let trip = held_under(&state, landed, &lines, (at, &piece(0xee), &new));
    let mut medium = vec![0xee; at as usize + PIECE];
    medium[..PIECE].copy_from_slice(&piece(3));
    medium[at as usize..].copy_from_slice(&new);
    let (reading, asked) = prebind_asked(&host, &medium, Fault::Short(at));
    let first = AtomicBool::new(true);
    let wait: Wait = Arc::new(move |answer: &mpsc::Receiver<Observed>, _| {
        if first.swap(false, Ordering::SeqCst) {
            // The thread answers behind its release, so the answer taken here shows the admission
            // given back; the start is handed none.
            let answered = answer.recv_timeout(Duration::from_secs(20));
            assert!(answered.is_ok(), "the reading's thread answers");
        }
        None
    });
    let reading = Prebind { wait, ..reading };
    let refused = reading.read(&host, &state, SERIAL);
    assert_eq!(refused, None, "the admission was given back");
    assert_eq!(*asked.lock().unwrap(), [0, at], "each piece is asked once");
    let report = standing(&state).unwrap().expect("the start's report");
    let short = reading::Seen {
        start: at,
        given: PIECE as u32 - 1,
        images: Vec::new(),
    };
    let unit = report.held.clone();
    let unit = unit.expect("the note holds the short read of the unit's piece");
    assert_eq!(unit.trip, sha256_of(trip.line().as_bytes()));
    assert_eq!((unit.seen, unit.pieces), (vec![short], vec!["torn"]));
    let why = report.observed.unread.as_deref().expect("the reason");
    assert!(why.contains("a read of 4095 of the 4096 bytes"), "{why}");
    assert_eq!((report.observed.read, report.observed.seen.len()), (1, 2));
    let arming = recorded(&base(&state), 2, Armed::Later(landed, 1));
    assert!(
        matches!(arming, Ok(Arming::Plain)),
        "the owner's driver reads the piece again"
    );
    let (result, _) = checked_at(&state, landed, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD));
}

const UNPROVEN_END: &str = "storage::device::spdk::hardware_tests::gated::reading_tests::\
                            a_report_through_the_driver_that_is_neither_cut_nor_removed_ends_the_owner_behind_its_told_line";
/// The variable that names, for the child of [`UNPROVEN_END`], the directory it leaves its marks in.
const UNPROVEN_MARKS: &str = "KESTRIKE_GATED_READING_UNPROVEN_MARKS";

/// On the attached road a report that did not publish and could be neither cut nor removed ends the owner's
/// process ahead of the cache's open, behind the reading's line of the three failures. The owner's command
/// holds a scope of the cell's lines around its tenure, which queues each line until the tenure's end; the
/// case holds that by the command's text, and runs itself in a child that runs the owner's tenure of the
/// start 2 under such a scope. There the reading through the driver reads its pieces, its publish fails at
/// its directory's sync with the report renamed into place, a directory then stands at the name, which no
/// write opens, and the removal fails at its unlink. The child ends by the abort's signal behind one panic,
/// the stop's, and its error stream holds the reading's told line whole: the three failures and the entry
/// to remove. The cache did not open, and no caller came back from the stop. An owner that ended with the
/// line still in the queue would leave its operator the stop's words and none of the failures.
#[test]
fn a_report_through_the_driver_that_is_neither_cut_nor_removed_ends_the_owner_behind_its_told_line()
{
    if !crate::exact_child::is_child(UNPROVEN_END) {
        // The scope the owner's command holds: the cell's owner entry opens with it, and the gated owner's
        // command runs its tenure through that entry.
        let cell = include_str!("../cell/commands.rs");
        let owned = &cell[cell.find("\npub(crate) fn owned<").expect("the entry")..];
        let owned = &owned[..owned.find("\n}\n").unwrap()];
        let scope = "-> i32 {\n    let _said = super::said::Deferred::begin();\n";
        assert_eq!(owned.matches(scope).count(), 1, "{owned}");
        let gated = include_str!("commands.rs");
        assert!(
            gated.contains(" = commands::owner_held("),
            "the gated owner's tenure"
        );
        let held = &cell[cell.find("\npub(crate) fn owner_held<").expect("the hold")..];
        let held = &held[..held.find("\n}\n").unwrap()];
        assert!(
            held.contains("\n    let exit = owned(base, ordinal, step, tenure);\n"),
            "the hold runs the tenure through the owner entry: {held}"
        );
        let marks = Scratch::new();
        let env = [(UNPROVEN_MARKS, marks.path().as_os_str())];
        let child = crate::exact_child::ExactChild::spawn(UNPROVEN_END, &env).unwrap();
        let outcome = child.finish(std::time::Instant::now() + Duration::from_secs(120));
        let crate::exact_child::Outcome::Crashed { signal, stderr, .. } = &outcome else {
            panic!("the child did not end by a signal: {outcome:?}");
        };
        assert_eq!(*signal, libc::SIGABRT, "the guard's abort: {stderr:?}");
        let mark = |name: &str| std::fs::read_to_string(marks.path().join(name)).ok();
        assert_eq!(
            mark("swapped").as_deref(),
            Some(""),
            "the publish failed at its directory's sync, the report renamed into place: {stderr:?}"
        );
        let panics: Vec<&String> = (stderr.iter())
            .filter(|line| line.contains("panicked"))
            .collect();
        let one = matches!(panics.as_slice(), [stop] if stop.contains("panicked at"));
        assert!(one, "one panic ahead of the abort: {stderr:?}");
        let stop = "could be neither cut to no byte nor removed";
        assert!(stderr.iter().any(|line| line.contains(stop)), "{stderr:?}");
        let told: Vec<&String> = (stderr.iter())
            .filter(|line| line.contains("cell-reading did not publish"))
            .collect();
        let [line] = told.as_slice() else {
            panic!(
                "the reading's line of the failed publication stands once in the owner's error \
                 stream: {stderr:?}"
            );
        };
        let parts = [
            "cell: cell-reading did not publish: ",
            "the entry at its name could not be cut to no byte: IsADirectory",
            "the removal of the name failed too: PermissionDenied",
            "the start goes no further",
        ];
        for part in parts {
            assert!(line.contains(part), "{part}: {line}");
        }
        let remove = "Remove cell-reading from the state directory ahead of the next start";
        assert!(line.ends_with(remove), "the line stands whole: {line}");
        assert_eq!(mark("opened"), None, "the cache did not open");
        assert_eq!(mark("returned"), None, "no caller came back from the stop");
        return;
    }
    let marks = std::env::var_os(UNPROVEN_MARKS).expect("the parent's directory");
    let marks = std::path::PathBuf::from(marks);
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let fresh = shape().arena(TestPlatform::heap(4096));
    let (mut rig, doubled, mut owed, _) = owing(&setup, &arena, &fresh);
    let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
    let (attached, ticked) = (Rc::clone(&devices), Rc::clone(&devices));
    rig.watch = Some(Box::new(move |control| {
        attached.borrow_mut().extend(control.cloned());
    }));
    // The reading's first turn, with its first read outstanding, scripts the publish that follows the reads:
    // no other record is published on this thread between the two.
    let (entry, at_sync) = (setup.state.join(READING), marks.join("swapped"));
    let scripted = Cell::new(false);
    owed.turn = Box::new(move || {
        if !scripted.replace(true) {
            let (entry, at_sync) = (entry.clone(), at_sync.clone());
            let mut swapped = false;
            SCRIPT.set(Some(Script {
                outcomes: vec![
                    (RecordStep::DirectorySync, Scripted::Errno(libc::EIO)),
                    (RecordStep::Unlink, Scripted::Errno(libc::EACCES)),
                ],
                reached: Vec::new(),
                observe: Box::new(move |step| {
                    if step == RecordStep::DirectorySync && !swapped {
                        swapped = true;
                        std::fs::remove_file(&entry).unwrap();
                        std::fs::create_dir(&entry).unwrap();
                        std::fs::write(&at_sync, "").unwrap();
                    }
                }),
            }));
        }
        for control in ticked.borrow().iter() {
            control.tick(u32::MAX);
        }
    });
    let at_open = marks.join("opened");
    let opened = move |_: &Setup| std::fs::write(&at_open, "").unwrap();
    let run = Run {
        opened: &opened,
        pattern: super::commands::counted(&acts()),
        ..Run::of(2)
    };
    // The scope the owner's command holds around its tenure: each line of the cell waits in its queue.
    let said = super::super::cell::said::Deferred::begin();
    let tenure = || hold::tenured(&mut rig, doubled, Arming::Owed(owed), By(&setup, run));
    let contained = std::panic::catch_unwind(std::panic::AssertUnwindSafe(tenure));
    // Reached only where nothing ended the process.
    std::fs::write(marks.join("returned"), contained.is_err().to_string()).unwrap();
    drop(said);
}

/// A report cut to its readers' bound states none of its four lists, whatever each held: the writes
/// compared whole, those of them over one image, those compared by piece, and the attaches' profiles. The
/// record here gives the uncut report a write in each of the first three: over two settled pieces stand two
/// qualified writes with no terminal, one of other bytes and one of the bytes its piece stood as, and over a
/// third an unqualified one. Its many attaches carry the report's line past the bound, and the medium holds
/// other bytes at the first piece, so the report is published cut. Each list of the cut report is empty, as
/// it was published; its `unread` opens with the words that state the cut; its counts, its record and its
/// failed piece stay; and the check reads `check:completed-write` from it. A cut that left one of the lists
/// in place would publish a report that is no cut one.
#[test]
fn a_report_cut_to_its_readers_bound_states_none_of_the_four_lists_it_held() {
    let _memory = crate::host::plan::tests::holding_mib(560);
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let (stood, third) = ([piece(3), piece(4)].concat(), piece(5));
    // Each attach's line states the fixture's facts, so its summary is some hundred bytes of the report.
    let attach = attach();
    let numbered = |number: u64| {
        let mut line = attach.clone();
        line["attach"] = json!(number);
        line
    };
    let mut lines: Vec<Value> = (1..=9_000).map(numbered).collect();
    lines.extend([
        write(0, 0, &stood),
        completed(0, true),
        // Two qualified writes with no terminal, each one piece: other bytes, and the bytes that stood.
        write(1, 0, &piece(6)),
        write(2, UNIT, &piece(4)),
        write(3, 2 * UNIT, &third),
        completed(3, true),
        // Three pieces are no unit of the profile: the write is compared at its one settled piece alone.
        write(4, 2 * UNIT, &pieces_of(7, 3)),
    ]);
    let stated = record(&lines);
    std::fs::write(dir.join(WRITES), &stated).unwrap();
    let replayed = replay(&stated).unwrap();
    let (whole, by_piece) = compared(replayed.judged());
    let same = alike(replayed.judged());
    assert_eq!(
        (&whole[..], &by_piece[..], &same[..]),
        (&[1, 2][..], &[4][..], &[2][..]),
        "the uncut report states a write in each list"
    );
    assert_eq!(replayed.profiles.len(), 9_001, "and each attach's profile");
    // The medium holds other bytes at the first piece, which the write 1 covers as one unit: neither image.
    let medium = [piece(0x77), piece(4), third].concat();
    let wrong = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
    let cut = taken(dir, &start(2), Road::Kernel, wrong).expect("the report cut to the bound");
    assert_eq!(standing(dir), Ok(Some(cut.clone())), "as it was published");
    assert_eq!(
        cut.observed.seen.len(),
        5,
        "with a read kept for each piece"
    );
    let none: &[u64] = &[];
    assert_eq!(cut.whole, none, "the writes compared whole");
    assert_eq!(cut.same, none, "those of them over one image");
    assert_eq!(cut.by_piece, none, "the writes compared by piece");
    assert_eq!(cut.profiles.len(), 0, "the attaches' profiles");
    let line: Value = serde_json::from_str(cut.line().trim_end()).unwrap();
    for list in ["whole", "same", "by_piece", "profiles"] {
        assert_eq!(line[list], json!([]), "{list}, in the report's line");
    }
    let why = cut.observed.unread.as_deref().expect("the cut is stated");
    assert!(
        why.starts_with("the report's lists of compared writes and of profiles are cut: "),
        "{why}"
    );
    let counts = (cut.writer, cut.due, cut.settled, cut.unjudged);
    assert_eq!(counts, (Some(1), 5, 3, 2), "the counts stay");
    assert_eq!(cut.writes, Some(sha256_of(&stated)), "and the record");
    let read = (cut.observed.read, cut.observed.touched);
    assert_eq!(read, (3, 2), "every piece was read");
    let failed = cut.observed.failed.clone().expect("the failed piece stays");
    assert_eq!((failed.start, failed.given), (0, PIECE as u32));
    let (result, tags) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNSTORED), "{cut:?}");
    assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
}

/// The check holds a report's line to the comparison of the reads the report keeps with the check's own
/// replay of the record: the counts of the pieces read, of those read with no image and of those read as
/// neither image, and the failed piece, are the comparison's or the reading does not stand. The record has a
/// mixed plan: two completed writes of one piece each, which the reading compares, and behind them a write
/// of three pieces with no terminal over space no write settled, which has no image. The reading over a
/// medium that holds the completed writes passes, and each line written over its kept reads that states
/// another count, a failed piece, or fewer or other reads than its counts, reads `check:reading`. Over a
/// medium that lost the second completed write, the kept reads show the failed piece: the check reads
/// `check:completed-write` for the reading's own line, for a line that states a whole reading, and for a
/// line that names another piece.
#[test]
fn a_report_s_counts_and_failed_piece_are_held_to_the_comparison_of_its_kept_reads() {
    let (first, second, flying) = (piece(0x11), piece(0x12), pieces_of(0x30, 3));
    let lines = [
        write(0, 0, &first),
        completed(0, true),
        write(1, UNIT, &second),
        completed(1, true),
        write(2, 2 * UNIT, &flying),
    ];
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    std::fs::write(dir.join(WRITES), record(&lines)).unwrap();
    let reading = |image: &[u8]| {
        let read = |plan: &[Judged]| observed(&mut Stored::of(image), plan);
        taken(dir, &start(2), Road::Kernel, read).unwrap()
    };
    let judged = |report: &Report| {
        state::publish(dir, READING, report.filed().as_bytes()).unwrap();
        let (result, _) = checked(dir, None, &passing_cell());
        let (ok, reason) = verdict(&result);
        (ok, reason.to_owned())
    };
    let image = [&first[..], &second[..], &flying[..]].concat();
    let whole = reading(&image);
    let counts = (whole.settled, whole.due, whole.unjudged);
    assert_eq!(
        counts,
        (2, 5, 3),
        "two compared pieces, three with no image"
    );
    let read = (whole.observed.read, whole.observed.touched);
    assert_eq!((read, whole.observed.seen.len()), ((2, 3), 5));
    assert_eq!(
        judged(&whole),
        (false, UNHELD.to_owned()),
        "as the reading left it"
    );
    let stated = |observed: Observed| Report {
        observed,
        ..whole.clone()
    };
    let kept = &whole.observed;
    let failed = Some(Failed {
        write: 1,
        start: UNIT,
        len: PIECE as u32,
        given: PIECE as u32,
    });
    let mut scant = kept.seen.clone();
    scant[3].given = 100;
    let mut foreign = kept.seen.clone();
    foreign[1].start = 7 * UNIT;
    let mut past = kept.seen.clone();
    past.push(kept.seen[4].clone());
    let rows = [
        (
            "one compared piece fewer than the reads show",
            stated(Observed {
                read: 1,
                ..kept.clone()
            }),
        ),
        (
            "one piece of no image fewer than the reads show",
            stated(Observed {
                touched: 2,
                ..kept.clone()
            }),
        ),
        (
            "a failed piece that the reads do not show",
            stated(Observed {
                failed: failed.clone(),
                ..kept.clone()
            }),
        ),
        (
            "a piece read as neither image where the reads show none",
            Report {
                unjudged: 4,
                ..stated(Observed {
                    neither: 1,
                    ..kept.clone()
                })
            },
        ),
        (
            "the reads of four pieces under counts of five",
            stated(Observed {
                seen: kept.seen[..4].to_vec(),
                ..kept.clone()
            }),
        ),
        (
            "a read short of the bytes a write named, with no reason stated",
            stated(Observed {
                seen: scant,
                ..kept.clone()
            }),
        ),
        (
            "a read of a piece the plan does not hold at its place",
            stated(Observed {
                seen: foreign,
                ..kept.clone()
            }),
        ),
        (
            "a read past the plan's last piece",
            stated(Observed {
                seen: past,
                ..kept.clone()
            }),
        ),
    ];
    for (what, report) in rows {
        assert_eq!(judged(&report), (false, UNREAD.to_owned()), "{what}");
    }
    // A medium that lost the second completed write: the reads show it, whatever the line states.
    let lost = [&first[..], &piece(0xa5)[..], &flying[..]].concat();
    let found = reading(&lost);
    assert_eq!(found.observed.failed, failed, "the reading's own line");
    let unstored = (false, UNSTORED.to_owned());
    assert_eq!(judged(&found), unstored, "as the reading left it");
    let passing = Report {
        observed: Observed {
            failed: None,
            ..found.observed.clone()
        },
        ..found.clone()
    };
    assert_eq!(passing.fact(&start(2), Some((1, 2))), None, "by its line");
    assert_eq!(
        judged(&passing),
        unstored,
        "a line that states a whole reading"
    );
    let elsewhere = Report {
        observed: Observed {
            failed: Some(Failed {
                write: 0,
                start: 0,
                len: PIECE as u32,
                given: PIECE as u32,
            }),
            ..found.observed.clone()
        },
        ..found.clone()
    };
    assert_eq!(
        judged(&elsewhere),
        unstored,
        "a line that names another piece"
    );
    // The same reads beside a line of the whole reading: the line's reads are of the other medium.
    let swapped = stated(found.observed.clone());
    assert_eq!(
        judged(&swapped),
        unstored,
        "the lost write's reads under the whole line"
    );
    // The comparison by itself: reads of another piece, and reads past the plan, end it with the reason.
    let plan = replay(&record(&lines)).unwrap().plan;
    let own = compared_with(&plan, &kept.seen);
    assert_eq!(
        own,
        unseen(kept),
        "the reading's counts are the comparison's"
    );
    let mut other = kept.seen.clone();
    other[1].start = 7 * UNIT;
    let ended = compared_with(&plan, &other);
    let why = ended.unread.expect("a read of another piece");
    assert!(why.contains("is none of the piece at byte 4096"), "{why}");
    assert_eq!(
        (ended.read, ended.touched),
        (1, 0),
        "the reads ahead of it stand"
    );
}

/// The report's file is read under the reading's own bound, and its first line, the report's, under the
/// bound of a record's text. The reader takes one byte more than the bound and no further: an entry past
/// the bound is no report, also where the bytes inside the bound read as a report's file, and the check
/// reads `check:reading` over an entry past the reading's own bound of 128 MiB. A reading writes no such
/// file, since the reads it keeps are at most as many as the digests a replay retains.
#[test]
fn an_entry_past_the_bound_of_the_report_s_file_is_no_report() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    std::fs::write(dir.join(WRITES), nine_pieces()).unwrap();
    let (whole, filed) = (whole_report(), whole_report().filed());
    state::publish(dir, READING, filed.as_bytes()).unwrap();
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), WHOLE, "the whole report");
    // Under a bound of the file's own length the report reads, and under one byte fewer it does not.
    let own = filed.len();
    assert_eq!(standing_within(dir, own), Ok(Some(whole.clone())));
    let refused = standing_within(dir, own - 1).expect_err("one byte past the bound");
    assert!(refused.contains("is no report of a reading"), "{refused}");
    // An entry whose bytes inside the bound, and the one more the reader takes, are a report's file, with
    // more behind them: the head reads as a report, and the entry is none.
    let longer = format!("{filed}{}", "x".repeat(64));
    state::publish(dir, READING, longer.as_bytes()).unwrap();
    let refused = standing_within(dir, own - 1).expect_err("a report's file and more behind it");
    assert!(refused.contains("is no report of a reading"), "{refused}");
    // The reading's own bound: the report's file with zero bytes behind it, as a hole, one byte past it.
    state::publish(dir, READING, filed.as_bytes()).unwrap();
    let entry = || {
        let open = std::fs::OpenOptions::new()
            .write(true)
            .open(dir.join(READING));
        open.unwrap()
    };
    entry().set_len((128 << 20) + 1).unwrap();
    let refused = standing(dir).expect_err("an entry past the bound");
    assert!(refused.contains("is no report of a reading"), "{refused}");
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD));
    entry().set_len(own as u64).unwrap();
    assert_eq!(standing(dir), Ok(Some(whole)), "cut back to its own length");
}

/// What the park of a held tenure found: the trip record that stood, the lines of the writes record behind
/// its header, the medium's bytes, the count of the commands the tenure's devices had accepted and the
/// names of the state directory's entries.
struct AtPark {
    trip: Option<Trip>,
    lines: Vec<Value>,
    medium: Vec<u8>,
    accepted: u64,
    entries: Vec<String>,
}

/// A cycle's first tenure as [`hung`] ran it: its outcome, what its park found, or `None` where no hold
/// stood, the medium ahead of the tenure, the count of the commands the devices had accepted when the
/// tenure ended, and the tenure's adapter, whose reservations the next tenure finds standing.
struct Hung {
    tenured: Tenured,
    at_park: Option<AtPark>,
    before: Vec<u8>,
    accepted: u64,
    doubled: Doubled,
}

/// The lines of the writes record of `dir` behind its header, each whole. The record is read through the
/// cell's bounded reader, which follows no link at the name, waits on no pipe and takes no byte past the
/// bound: an entry that is no regular file, and one past the bound, fail the case.
fn lines_behind(dir: &Path) -> Vec<Value> {
    let limit = 64 << 20;
    let record = state::read_bounded(dir, WRITES, limit).unwrap();
    let record = record.expect("the writes record");
    assert!(record.len() <= limit, "a writes record of {limit} bytes");
    let text = String::from_utf8(record).unwrap();
    let lines = text.lines().skip(1);
    lines
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The names of the entries of `dir`, in their order.
fn entries_of(dir: &Path) -> Vec<String> {
    let named = |entry: io::Result<std::fs::DirEntry>| entry.unwrap().file_name().into_string();
    let mut names: Vec<String> = (std::fs::read_dir(dir).unwrap())
        .map(|entry| named(entry).unwrap())
        .collect();
    names.sort();
    names
}

/// `hung` runs the cycle's first tenure over the simulated disk, recorded under `instant`, with the hold
/// of that instant armed where `armed`, over a medium that reads other than zero in the payload area. A
/// state of a fill is reached by the cell's fill of the cases' pattern, on a client's thread; a state of
/// the open needs none. The park notes what it finds and raises the tenure's stop, as a case's park does,
/// and the read at the hold turns the simulated devices. A client that unwinds fails the case, and so
/// does a fill that ends short with no hold standing: a fill ends short only where the park raised the
/// tenure's stop under it, so a tenure that held nothing filled whole.
fn hung(setup: &Setup, rig: &mut Sim<'_>, instant: Instant, armed: bool) -> Hung {
    hung_by(setup, rig, instant, (armed, false))
}

fn hung_by(
    setup: &Setup,
    rig: &mut Sim<'_>,
    instant: Instant,
    (armed, pointed): (bool, bool),
) -> Hung {
    let acts = acts();
    let sized = sizing::sized(&widened(&shape()), counted(&acts), &BOUNDS).unwrap();
    rig.media.borrow_mut()[({ sized.layout.units } * UNIT) as usize..].fill(OLD);
    let before = rig.media.borrow().clone();
    tenured(&setup.state, 1);
    let stated = Header {
        instant,
        ..header(1)
    };
    let mut writes = Writes::begin(&setup.state, &stated).unwrap();
    let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
    let attached = Rc::clone(&devices);
    rig.watch = Some(Box::new(move |control| {
        attached.borrow_mut().extend(control.cloned());
    }));
    let counted_by = Rc::clone(&devices);
    let accepted = move || -> u64 {
        let devices = counted_by.borrow();
        devices.iter().map(|device| device.capture().accepted).sum()
    };
    let stop = Arc::new(AtomicBool::new(false));
    let found = Rc::new(RefCell::new(None));
    if armed {
        let (dir, media) = (setup.state.clone(), Rc::clone(&rig.media));
        let (raised, at_park, count) = (Arc::clone(&stop), Rc::clone(&found), accepted.clone());
        let park = Box::new(move || {
            *at_park.borrow_mut() = Some(AtPark {
                trip: Trip::standing(&dir).unwrap(),
                lines: lines_behind(&dir),
                medium: media.borrow().clone(),
                accepted: count(),
                entries: entries_of(&dir),
            });
            raised.store(true, Ordering::Release);
        });
        let ticked = Rc::clone(&devices);
        if pointed {
            writes.pointed();
        }
        let hold = writes.arm(&sized.layout, park).expect("a record's hold");
        hold.turn = Box::new(move || {
            (ticked.borrow().iter()).for_each(|device| device.tick(u32::MAX));
        });
        assert!(writes.regioned(), "the line of the hold's regions");
    }
    let mut recording = Recording::new(Doubled::new(), writes);
    let (pattern, dir) = (counted(&acts), setup.state.clone());
    let ended = AtomicBool::new(false);
    super::ops::PLANT.with(|planted| planted.borrow_mut().wait_us = Some(UNBOUNDED_US));
    let (tenured, filled) = std::thread::scope(|threads| {
        let client = (!instant.opens()).then(|| {
            threads.spawn(|| {
                let _stop = Raised(&stop);
                let mut remote = awaiting(&dir, &ended)?;
                let opened = super::commands_tests::opening(&dir, 1);
                let session = opened.session.ok_or("no session")?;
                let ledger = super::commands_tests::header();
                fill(&mut remote, &dir, (&ledger, session), &acts)
            })
        });
        let turns = PacedTicks::default();
        let run = Run {
            pattern,
            stop: Some(&stop),
            stops_at_open: instant.opens(),
            patience_us: 200_000,
            serving_clock: &Paced::open,
            ticks_ns: &|| turns.read(),
            ..Run::of(1)
        };
        let tenured = {
            let _ended = Raised(&ended);
            tenured_by(rig, &mut recording, setup, run)
        };
        let filled = client.map(|client| client.join().expect("the client's thread"));
        (tenured, filled)
    });
    super::ops::PLANT.with(|planted| planted.borrow_mut().wait_us = None);
    assert!(!recording.latched(), "{tenured:?}");
    let at_park = found.borrow_mut().take();
    if let Some(Err(why)) = filled {
        assert!(
            at_park.is_some(),
            "a fill that ended short, and no hold: {why}"
        );
    }
    Hung {
        tenured,
        at_park,
        before,
        accepted: accepted(),
        doubled: recording.into_inner(),
    }
}

/// The custody mark and the start record of the cycle's second start, in a second boot.
fn restarted(state: &Path) {
    marked(state, SECOND_BOOT).unwrap();
    custody_taken(state, 2, SECOND_BOOT, true).unwrap();
    started(state, 2);
}

/// [`checked`] under no arm's word, with `instant` as the instant's word.
fn checked_at(state: &Path, instant: Instant, cell: &Value) -> (Value, Vec<String>) {
    let held = words(state, None);
    let var = |name: &str| match name {
        "KESTRIKE_CELL_INSTANT" => Some(OsString::from(instant.name())),
        name => held(name),
    };
    let mut out = Vec::new();
    let ended = check_by(&var, own_euid(), celled(state, cell), &mut out);
    assert_eq!(ended, 0);
    lines_of(out)
}

/// The first fact that fails `report` for the start 2 over the writes record and the trip record of `dir`:
/// the verdict the gated check prints behind its own tie, by the one function that composes it.
fn fact_of(dir: &Path, report: &Report) -> Option<&'static str> {
    let replay = reading::record(dir, &start(2), u64::MAX).unwrap();
    report.verdict(&start(2), dir, &replay)
}

/// The hold and the held unit's verdict over the simulated disk, a row for each of the nine states. The
/// tenure's hold takes the state's own write, by the regions of the tenure's layout. A `-write` state
/// keeps it from the device, which then holds what the read at the hold gave. A `-landed` state passes it
/// on and withholds its completion: the record's last write is the held one, with no completion's line,
/// and the device holds its bytes. The park finds the trip record standing behind the hold's line, the
/// record's last, and behind the park the devices accept no command, the medium changes in no byte and
/// the record gains no line. The cycle's second start arms nothing and reads the unit. As the
/// interruption left it, the unit reads as its hold requires, and the check passes. With the unit's
/// other image and with a torn unit planted, the check reads `check:held-unit`. The check's own command
/// prints the verdict for the eight states of this kind, which refuses `root-slot-landed`; each row is
/// held to the report's facts.
#[test]
fn each_state_holds_its_write_behind_its_trip_record_and_reads_as_its_hold_requires() {
    let _memory = crate::host::plan::tests::holding_mib(690);
    let sized = sizing::sized(&widened(&shape()), counted(&acts()), &BOUNDS).unwrap();
    let digests = |bytes: &[u8]| -> Vec<String> { bytes.chunks(PIECE).map(sha256_of).collect() };
    let [old, new, torn] = CLASSES;
    for instant in Instant::ALL {
        let name = instant.name();
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let hung = hung(&setup, &mut rig, instant, true);
        let dir = setup.state.as_path();
        let at_park = (hung.at_park).unwrap_or_else(|| panic!("{name}: {:?}", hung.tenured));
        let trip = at_park.trip.clone().expect("the trip record at the park");
        let place = match name.split_once('-').map(|(write, _)| write) {
            Some("activation" | "root") => Region::Root,
            Some("suffix") => Region::Suffix,
            _ => Region::Payload,
        };
        let placed = (trip.kept, region(&sized.layout, trip.start));
        assert_eq!(placed, (name.ends_with("-write"), place), "{name}");
        let activation = trip.start == ROOT_UNITS * UNIT;
        assert_eq!(activation, instant == Instant::ActivationWrite, "{name}");
        let tenure = Header {
            instant,
            ..header(1)
        };
        assert_eq!(trip.of, tenure, "{name}");
        // The trip record stands behind the hold's line, which is the record's last.
        let last = &at_park.lines.last().expect("the hold's line")["held"];
        let stated = (
            last["instant"].as_str(),
            last["kept"].as_bool(),
            last["start"].as_u64(),
            last["len"].as_u64(),
        );
        let held = (
            Some(name),
            Some(trip.kept),
            Some(trip.start),
            Some(u64::from(trip.len)),
        );
        assert_eq!(stated, held, "{name}");
        assert_eq!(last["status"].is_null(), trip.kept, "{name}: {last}");
        // Behind the park no command reaches the medium and the record takes no line.
        assert_eq!(hung.accepted, at_park.accepted, "{name}: a command");
        assert!(*rig.media.borrow() == at_park.medium, "{name}: the medium");
        assert_eq!(lines_behind(dir), at_park.lines, "{name}: a line");
        // A landed write is the record's last, with no completion; a kept one has no line.
        let passed = at_park
            .lines
            .iter()
            .rev()
            .find(|line| line.get("write").is_some());
        let completed = |number: &Value| {
            let ended = |line: &Value| line.get("completed") == Some(number);
            at_park.lines.iter().any(ended)
        };
        let landed =
            passed.is_some_and(|line| line["start"] == trip.start && !completed(&line["write"]));
        assert_eq!(landed, !trip.kept, "{name}: the record's last write");
        let range = trip.start as usize..(trip.start + u64::from(trip.len)) as usize;
        let (required, other) = if trip.kept { (old, new) } else { (new, old) };
        let image = if trip.kept { &trip.old } else { &trip.new };
        assert_eq!(&digests(&at_park.medium[range.clone()]), image, "{name}");
        assert_eq!(digests(&hung.before[range.clone()]), trip.old, "{name}");
        assert_ne!(trip.old, trip.new, "{name}: two images");
        restarted(dir);
        // One arming a cycle: beside both records the second start arms a later tenure, which records
        // nothing and holds nothing.
        let again = hold::armed(Some(instant), dir, (RUN, CYCLE));
        assert_eq!(again, Ok(Armed::Later(instant, 1)), "{name}");
        // The unit's other image. A landed unit's is what its range held ahead of the tenure. A kept
        // write's bytes never leave the wrapper, so that row plants bytes of the case's own and states
        // their digests in the trip record as the write's.
        let mut imaged = at_park.medium.clone();
        let restated = match trip.kept {
            true => {
                imaged[range.clone()].fill(0x5a);
                Trip {
                    new: digests(&imaged[range.clone()]),
                    ..trip.clone()
                }
            }
            false => {
                imaged[range.clone()].copy_from_slice(&hung.before[range.clone()]);
                trip.clone()
            }
        };
        let mut split = at_park.medium.clone();
        split[range.start..range.start + PIECE / 2].fill(0xee);
        let rows = [
            (
                "as the interruption left it",
                &at_park.medium,
                &trip,
                required,
            ),
            ("the unit's other image", &imaged, &restated, other),
            ("a torn unit", &split, &trip, torn),
        ];
        let (scratch, cell) = (Scratch::new(), passing_cell());
        let host = hosted(&scratch);
        for (what, medium, stated, class) in rows {
            state::publish(dir, TRIP, stated.line().as_bytes()).unwrap();
            let node = prebind(&host, medium, Fault::None);
            bound(&setup, &scratch, &host, Some(node));
            let report = standing(dir).unwrap().expect("the start's report");
            let read = report.held.as_ref().map(|unit| unit.whole);
            assert_eq!(read, Some(class), "{name}: {what}: {:?}", report.held);
            let fact = (class != required).then_some(UNHELD);
            assert_eq!(fact_of(dir, &report), fact, "{name}: {what}");
            let owed = recorded(&base(dir), 2, Armed::Later(instant, 1));
            assert!(matches!(owed, Ok(Arming::Plain)), "{name}: {what}");
            if instant != Instant::RootSlotLanded {
                let (result, _) = checked_at(dir, instant, &cell);
                let printed = (fact.is_none(), fact.unwrap_or("Warm"));
                assert_eq!(verdict(&result), printed, "{name}: {what}");
            }
        }
    }
}

/// The control of the held unit: a hold that is skipped. The tenure runs recorded under its instant with
/// no hold armed, fills and ends, and leaves no trip record. The second start's reading passes every
/// completed write and states no unit, and the check reads `check:held-unit`: an instant that held
/// nothing is no pass.
#[test]
fn a_skipped_hold_leaves_no_trip_record_and_reads_check_held_unit() {
    let setup = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let hung = hung(&setup, &mut rig, HELD, false);
    let dir = setup.state.as_path();
    assert!(hung.at_park.is_none(), "{:?}", hung.tenured);
    assert_eq!(Trip::standing(dir), Ok(None), "no hold, no trip record");
    // The tenure reached the state its instant names: it stated a write into the payload, the first of
    // which the hold would have taken.
    let sized = sizing::sized(&widened(&shape()), counted(&acts()), &BOUNDS).unwrap();
    let payload = |line: &Value| {
        let start = line.get("write").and(line["start"].as_u64());
        start.is_some_and(|start| region(&sized.layout, start) == Region::Payload)
    };
    let reached = lines_behind(dir).iter().any(payload);
    assert!(reached, "a write into the payload, which the hold skipped");
    restarted(dir);
    let (scratch, medium) = (Scratch::new(), rig.media.borrow().clone());
    let host = hosted(&scratch);
    bound(
        &setup,
        &scratch,
        &host,
        Some(prebind(&host, &medium, Fault::None)),
    );
    let report = standing(dir).unwrap().expect("the start's report");
    let replay = reading::record(dir, &start(2), u64::MAX).unwrap();
    assert_eq!(report.judged(&start(2), &replay), None, "{report:?}");
    assert!(report.settled > 8 && report.held.is_none(), "{report:?}");
    assert_eq!(fact_of(dir, &report), Some(UNHELD));
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, "check:held-unit"));
}

/// The open the cache gives behind each state whose hold stands in the cycle's first start, and whether
/// the cell's rules as they stand pass it: both cycles over the simulated disk, through the second
/// start's reading, its tenure, the cell's judgment and the gated check. A unit's park never returns;
/// the case's does, and the tenure it returns into leaves a refused open record. To reproduce the held
/// unit's state at the park, the case removes the refused open record in both cycles and the
/// retained-refusal marker in the `activation-write` cycle.
///
/// Behind `root-slot-write` and behind `activation-write` the second start opens cold, the cell's
/// judgment passes it, and the check passes with the held unit read as it stood.
#[test]
fn each_cycle_held_in_its_first_start_runs_through_its_second_start_and_the_check() {
    for instant in [Instant::RootSlotWrite, Instant::ActivationWrite] {
        let name = instant.name();
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let hung = hung(&setup, &mut rig, instant, true);
        let dir = setup.state.clone();
        let at_park =
            (hung.at_park.as_ref()).unwrap_or_else(|| panic!("{name}: {:?}", hung.tenured));
        assert_eq!(hung.tenured.open, Opened::Refused, "{name}: no open");
        for behind in ["open", "status"] {
            std::fs::remove_file(dir.join(record_name(behind, 1))).unwrap();
        }
        // At `activation-write`, the unit remains parked before its tenure writes the retained-refusal
        // marker. When the case's park returns, the tenure adds the refused open record and that marker.
        let refusal = |entry: &String| entry.starts_with("authority-refused-");
        assert!(!at_park.entries.iter().any(refusal), "{name}: at the park");
        if instant == Instant::ActivationWrite {
            let stood = owner_records(&setup);
            let records = Records {
                host: stood.host,
                metadata: stood.metadata,
                successor: None,
            };
            assert_eq!(
                LocalSource::local(&local_records(&setup.lock, &records)),
                Err(Local::Retained),
                "the commands' local source over the marker of the returned tenure's refusal"
            );
            let stored = std::fs::read(dir.join("authority")).unwrap();
            let record = LocalRecord::decode(&stored).unwrap();
            std::fs::remove_file(marker_path(&setup, &record)).unwrap();
        }
        assert_eq!(entries_of(&dir), at_park.entries, "{name}: behind the park");
        restarted(&dir);
        let (scratch, medium) = (Scratch::new(), rig.media.borrow().clone());
        let host = hosted(&scratch);
        let node = prebind(&host, &medium, Fault::None);
        bound(&setup, &scratch, &host, Some(node));
        let report = standing(&dir).unwrap().expect("the start's report");
        let read = report.held.as_ref().map(|unit| unit.whole);
        assert_eq!(
            (read, fact_of(&dir, &report)),
            (Some("old"), None),
            "{name}"
        );
        let fresh = shape().arena(TestPlatform::heap(4096));
        let mut rig = rebooted(&rig, &fresh);
        let mut doubled = hung.doubled;
        let event = (Event::Plain, Arm::Event);
        let (second, judged) = served(&setup, &mut rig, &mut doubled, |call, open| {
            judge(&dir, call, open, event)
        });
        assert_eq!(second.open, Opened::Cold, "{second:?}");
        let (cell, _) = judged.unwrap();
        let (result, tags) = checked_at(&dir, instant, &cell);
        assert_eq!(verdict(&result), (true, "opened cold"), "{cell}");
        assert_eq!(tags, ["RESULT", "CLOCK", READING_TAG]);
    }
}

/// `armed_beside` lays, behind the header of the writes record of `dir` and under the header's instant,
/// the line in which a tenure states the regions its hold was armed by, the first byte of the delta
/// region and of the payload.
fn armed_beside(dir: &Path, (delta, payload): (u64, u64)) {
    let whole = std::fs::read(dir.join(WRITES)).unwrap();
    let of = Header::of(&whole).expect("the writes record's header");
    let text = String::from_utf8(whole).expect("the record's text");
    let (head, behind) = text.split_once('\n').expect("the header's line");
    let armed = json!({ "armed": {
        "instant": of.instant.name(), "delta": delta, "payload": payload,
    } });
    std::fs::write(dir.join(WRITES), format!("{head}\n{armed}\n{behind}")).unwrap();
}

/// `held_beside` states a hold of the `len` bytes at `start`, kept or landed, as the last line of the
/// writes record of `dir`, and returns that hold's trip record with no digest yet. One descriptor reads
/// the record's header and takes the hold's line, opened with no link followed and no wait on a pipe, so
/// the file whose header was read is the file that is appended to, whatever the name holds by then.
/// A tenure that held states, behind its record's header, the regions its hold was armed by: where the
/// record states none there, the line of [`PAYLOAD_AT_FILL`] is laid behind the header, under the
/// header's instant, so the hold's line is then one line further on.
fn held_beside(dir: &Path, kept: bool, (start, len): (u64, u32)) -> Trip {
    use std::io::{Read as _, Write as _};
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut record = (std::fs::OpenOptions::new().read(true).append(true))
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(dir.join(WRITES))
        .unwrap();
    assert!(record.metadata().unwrap().is_file(), "a regular file");
    let mut whole = Vec::new();
    (&record).read_to_end(&mut whole).unwrap();
    let of = Header::of(&whole).expect("the writes record's header");
    let text = String::from_utf8(whole).expect("the record's text");
    let (head, behind) = text.split_once('\n').expect("the header's line");
    if !behind.starts_with("{\"armed\":") {
        let (delta, payload) = PAYLOAD_AT_FILL;
        let armed = json!({ "armed": {
            "instant": of.instant.name(), "delta": delta, "payload": payload,
        } });
        // The descriptor appends: behind the cut to no byte, the record is written again from its head.
        record.set_len(0).unwrap();
        write!(record, "{head}\n{armed}\n{behind}").unwrap();
    }
    let status = (!kept).then(|| json!({ "kernel": len }));
    let held = json!({ "held": {
        "instant": of.instant.name(), "kept": kept, "start": start, "len": len, "status": status,
    } });
    writeln!(record, "{held}").unwrap();
    let (old, new) = (Vec::new(), Vec::new());
    Trip {
        of,
        kept,
        start,
        len,
        old,
        new,
        prefixes: Vec::new(),
        removed: Vec::new(),
    }
}

/// `kept_beside` states a kept hold of the piece at `start` as the last line of the writes record of `dir`
/// and publishes the trip record of that hold: the piece's old image is what `medium` holds there, and its
/// new image is another. A recorded tenure that a kill cut is so one whose hold stood when the kill came.
fn kept_beside(dir: &Path, medium: &[u8], start: u64) -> Trip {
    let trip = Trip {
        old: vec![sha256_of(&medium[start as usize..][..PIECE])],
        new: vec![sha256_of(b"the held write's bytes")],
        ..held_beside(dir, true, (start, PIECE as u32))
    };
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    trip
}

/// A unit of several pieces is judged piece by piece, behind the completed writes. Over a hold of two
/// pieces, kept and landed, whose first piece a completed write settled, each piece is read as it stood,
/// as the held write's and as a third image. The reading states each piece's class, and the check passes
/// only a kept unit whose pieces both read old and a landed one whose pieces both read new: every other
/// row reads `check:held-unit`, a unit of one old and one new piece among them, and a first piece that
/// fails the completed write's comparison too. With a completed write lost outside the unit as well, the
/// check reads `check:completed-write`. A piece whose two images are one reads as its hold requires, and
/// a unit whose every piece is such reads `check:held-unit`. The hold is a header's, which a completed
/// write under the unit does not contradict: the held write starts below the payload write before it.
#[test]
fn a_unit_of_two_pieces_passes_only_where_each_piece_reads_as_its_hold_requires() {
    let images = [pieces_of(5, 2), pieces_of(7, 2), pieces_of(9, 2)];
    let digests = |image: &[u8]| -> Vec<String> { image.chunks(PIECE).map(sha256_of).collect() };
    let (at, held) = (FILL, "check:held-unit");
    for instant in [Instant::HeaderWrite, Instant::HeaderLanded] {
        let (scratch, kept) = (Scratch::new(), instant.keeps());
        let dir = scratch.path();
        tenured(dir, 1);
        started(dir, 2);
        let (stood, lost) = (
            write(0, at, &images[0][..PIECE]),
            write(1, at + 2 * UNIT, &piece(3)),
        );
        // The record of the tenure whose hold took the write of `new`: a landed write has its line, with no
        // terminal, and a kept one has none. The cases' record states `HELD` as its instant; this
        // record's tenure holds the row's.
        let laid = |new: &[u8]| {
            let lines = [
                stood.clone(),
                completed(0, true),
                lost.clone(),
                completed(1, true),
                write(2, at, new),
            ];
            let text = String::from_utf8(record(&lines[..4 + usize::from(!kept)])).unwrap();
            std::fs::write(dir.join(WRITES), text.replace(HELD.name(), instant.name())).unwrap();
            held_beside(dir, kept, (at, 2 * PIECE as u32))
        };
        let judged = |[old, new, unit]: [&[u8]; 3], last: u8| {
            let hold = laid(new);
            let prefixes = match kept {
                true => Vec::new(),
                false => Trip::prefixes(old),
            };
            let (old, new) = (digests(old), digests(new));
            let trip = Trip {
                old,
                new,
                prefixes,
                ..hold
            };
            state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
            let medium = medium_with(&[], at, &[unit, &piece(last)[..]].concat());
            let stored = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
            let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
            let unit = report.held.clone().expect("the held unit");
            let result = checked_at(dir, instant, &passing_cell()).0;
            let (ok, code) = verdict(&result);
            (unit.pieces, (unit.whole, unit.same), (ok, code.to_owned()))
        };
        let read = |ok: bool| (ok, if ok { "Warm" } else { held }.to_owned());
        for (first, second) in (0..3).flat_map(|first| (0..3).map(move |second| (first, second))) {
            let unit = [&images[first][..PIECE], &images[second][PIECE..]].concat();
            let (pieces, whole, verdict) = judged([&images[0], &images[1], &unit], 3);
            let class = if first == second {
                CLASSES[first]
            } else {
                "torn"
            };
            let row = format!("{}: {first} {second}", instant.name());
            assert_eq!(pieces, [CLASSES[first], CLASSES[second]], "{row}");
            assert_eq!(whole, (class, false), "{row}");
            assert_eq!(verdict, read(class == CLASSES[usize::from(!kept)]), "{row}");
            let (.., beside) = judged([&images[0], &images[1], &unit], 0x77);
            assert_eq!(beside, (false, "check:completed-write".to_owned()), "{row}");
        }
        let mixed = [&images[0][..PIECE], &images[1][PIECE..]].concat();
        let required = if kept { &mixed } else { &images[1] };
        let (pieces, _, verdict) = judged([&mixed, &images[1], required], 3);
        let class = CLASSES[usize::from(!kept)];
        assert_eq!(
            (pieces, verdict),
            (vec![class; 2], read(true)),
            "one image at a piece"
        );
        // The other image, read whole, reads as that image and no torn unit: the piece that is one in
        // both keeps the label its hold requires, and the unit's class is taken from what the reads gave.
        let other = if kept { &images[1] } else { &mixed };
        let (pieces, whole, verdict) = judged([&mixed, &images[1], other], 3);
        let opposite = CLASSES[usize::from(kept)];
        assert_eq!(pieces, [opposite, class], "the other image, whole");
        assert_eq!(
            (whole, verdict),
            ((opposite, false), read(false)),
            "the other image, whole"
        );
        // The reading says so itself: the unit reads whole as its hold requires, with `same` set, and is
        // no torn unit.
        let (_, (whole, same), ended) = judged([&images[0], &images[0], &images[0]], 3);
        assert_eq!((whole, same), (class, true), "one image at every piece");
        assert_eq!(ended, read(false), "one image at every piece");
    }
}

/// The trip record is taken only as the hold of the tenure the writes record states, beside that record's
/// last line, and the report's unit only as the reading of that trip record. Over a record of one
/// completed write and a kept hold of the piece behind it: a medium that holds both reads whole and
/// passes. A trip record of another start, one that states another hold than the record's last line, a
/// trip record that is gone behind the reading, an entry that is no trip record and a report whose line
/// states another class than its kept reads give each read `check:reading`. A line behind the hold's line
/// refuses the record, and a held range past the exercise's bytes does. A commanded start refuses a trip
/// record beside no writes record and one of another tenure.
#[test]
fn a_trip_record_is_taken_only_as_the_hold_the_writes_record_states_last() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let medium = medium_with(&piece(3), FILL, &piece(4));
    let lines = [write(0, 0, &piece(3)), completed(0, true)];
    std::fs::write(dir.join(WRITES), record(&lines)).unwrap();
    let trip = kept_beside(dir, &medium, FILL);
    let stored = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
    let read = || taken(dir, &start(2), Road::Kernel, stored).unwrap();
    let whole = read();
    let unit = whole.held.clone().expect("the held unit");
    assert_eq!((unit.whole, &unit.pieces[..]), ("old", &["old"][..]));
    assert_eq!((whole.settled, whole.observed.read), (1, 1), "{whole:?}");
    assert_eq!(fact_of(dir, &whole), None);
    let cell = passing_cell();
    assert_eq!(verdict(&checked(dir, None, &cell).0), (true, "Warm"));
    let own = trip.line();
    let restated = |trip: &Trip| state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    // The report as the reading left it, published again ahead of the check's command: each fact of its
    // own passes, so a code that the check prints for it is the held unit's.
    let own_facts = |report: &Report| {
        let replay = reading::record(dir, &start(2), u64::MAX).unwrap();
        report.judged(&start(2), &replay)
    };
    assert_eq!(own_facts(&whole), None);
    let printed = |report: &Report| {
        state::publish(dir, READING, report.filed().as_bytes()).unwrap();
        let (result, _) = checked(dir, None, &cell);
        let (ok, code) = verdict(&result);
        (ok, code.to_owned())
    };
    let unread = (false, UNREAD.to_owned());
    let another = Trip {
        of: Header {
            ordinal: 3,
            ..trip.of.clone()
        },
        ..trip.clone()
    };
    let elsewhere = Trip {
        start: trip.start + UNIT,
        ..trip.clone()
    };
    for (what, stated) in [("another start's", &another), ("another hold", &elsewhere)] {
        restated(stated);
        assert_eq!(
            fact_of(dir, &whole),
            Some(UNREAD),
            "{what}, behind the reading"
        );
        assert_eq!(printed(&whole), unread, "{what}, behind the reading");
        let unmade = read();
        let why = unmade.observed.unread.clone().expect("the reason");
        assert!(unmade.held.is_none() && why.contains(TRIP), "{what}: {why}");
        assert_eq!(
            verdict(&checked(dir, None, &cell).0),
            (false, UNREAD),
            "{what}"
        );
        let armed = hold::armed(Some(HELD), dir, (RUN, CYCLE));
        assert_eq!(
            armed.is_err(),
            what == "another start's",
            "{what}: {armed:?}"
        );
    }
    let landed = own.replace("\"kept\":true", "\"kept\":false");
    assert_eq!(Trip::parse(&landed), None, "a kept state's write as landed");
    std::fs::write(dir.join(TRIP), "{}\n").unwrap();
    assert_eq!(fact_of(dir, &whole), Some(UNREAD), "no trip record's line");
    assert_eq!(printed(&whole), unread, "no trip record's line");
    assert!(hold::armed(Some(HELD), dir, (RUN, CYCLE)).is_err());
    std::fs::remove_file(dir.join(TRIP)).unwrap();
    assert_eq!(
        fact_of(dir, &whole),
        Some(UNREAD),
        "a unit and no trip record"
    );
    assert_eq!(printed(&whole), unread, "a unit and no trip record");
    std::fs::write(dir.join(TRIP), &own).unwrap();
    assert_eq!(fact_of(dir, &whole), None, "the trip record again");
    let passed = (true, "Warm".to_owned());
    assert_eq!(printed(&whole), passed, "the trip record again");
    // The line's class is held to what the kept reads give against the trip record's digests.
    let relabeled = Report {
        held: Some(reading::Unit {
            pieces: vec!["new"],
            whole: "new",
            ..unit
        }),
        ..whole.clone()
    };
    assert_eq!(Report::read(&relabeled.filed()), Some(relabeled.clone()));
    assert_eq!(
        fact_of(dir, &relabeled),
        Some(UNREAD),
        "a class the reads do not give"
    );
    assert_eq!(own_facts(&relabeled), None, "the reading's own facts pass");
    assert_eq!(printed(&relabeled), unread, "a class the reads do not give");
    // A line behind the hold's line is none of the wrapper's, and the cap holds the held range too.
    let kept = std::fs::read(dir.join(WRITES)).unwrap();
    let behind = [
        &kept[..],
        format!("{}\n", write(1, FILL + UNIT, &piece(5))).as_bytes(),
    ]
    .concat();
    let refused = replay(&behind).err().expect("a line behind the hold's");
    assert!(
        refused.contains("line 7") && refused.contains("is no line of the record"),
        "{refused}"
    );
    let capped = reading::record(dir, &start(2), FILL + UNIT - 1);
    let capped = capped.err().expect("a held range past the cap");
    let past = format!("states the byte {}", FILL + UNIT);
    assert!(capped.contains(&past), "{capped}");
    // A commanded start arms beside a trip record only as the hold of the tenure the record states.
    std::fs::remove_file(dir.join(WRITES)).unwrap();
    let alone = hold::armed(Some(HELD), dir, (RUN, CYCLE)).unwrap_err();
    assert!(
        alone.contains("cell-trip stands and no cell-writes does"),
        "{alone}"
    );
}

/// The attached road reads the unit of the entry the kernel road found at the trip record's name, and of
/// no other. The cycle's first start is held under `root-slot-write`; the second start's node gives no
/// read, so its report states every piece unread and no unit. Behind it another trip record takes the
/// name, of the same tenure and the same hold, with another image of the held write. Put there ahead of
/// the owner's look at what it owes, the owner owes no reading through its driver and the kernel road's
/// report stands as it was. Put there behind that look, the reading through the driver refuses the entry
/// and its report states why, with no piece read. Either way the check reads `check:reading`. Read
/// through the driver, the unit would be judged by a record the first road never saw, and pass. The
/// kernel road's report states the entry it found by the digest of its bytes.
#[test]
fn a_trip_record_put_at_its_name_between_the_two_roads_is_none_the_second_road_reads_by() {
    let instant = Instant::RootSlotWrite;
    for behind in [false, true] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let fresh = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let hung = hung(&setup, &mut rig, instant, true);
        let dir = setup.state.as_path();
        assert!(hung.at_park.is_some(), "{:?}", hung.tenured);
        std::fs::remove_file(dir.join(record_name("open", 1))).unwrap();
        restarted(dir);
        let scratch = Scratch::new();
        let host = hosted(&scratch);
        let medium = rig.media.borrow().clone();
        let refusing = prebind(&host, &medium, Fault::Refused);
        bound(&setup, &scratch, &host, Some(refusing));
        let kernel = standing(dir).unwrap().expect("the start's report");
        let unread = (kernel.road, kernel.observed.read, kernel.held.is_none());
        assert_eq!(unread, (Road::Kernel, 0, true), "{kernel:?}");
        let owes = |dir: &Path| recorded(&base(dir), 2, Armed::Later(instant, 1)).unwrap();
        let ahead = owes(dir);
        assert!(matches!(ahead, Arming::Owed(_)), "the reading is owed");
        // Another record of the same tenure and the same hold, whose held write has another image.
        let first = Trip::standing(dir)
            .unwrap()
            .expect("the hold's trip record");
        let image = |_: &String| sha256_of(b"another image of the held write");
        let other = Trip {
            new: first.new.iter().map(image).collect(),
            ..first.clone()
        };
        state::publish(dir, TRIP, other.line().as_bytes()).unwrap();
        let arming = match behind {
            true => ahead,
            false => owes(dir),
        };
        let mut rig = rebooted(&rig, &fresh);
        let devices: Rc<RefCell<Vec<SimControl>>> = Rc::default();
        let (attached, ticked) = (Rc::clone(&devices), Rc::clone(&devices));
        rig.watch = Some(Box::new(move |control| {
            attached.borrow_mut().extend(control.cloned());
        }));
        let arming = match arming {
            Arming::Owed(mut owed) => {
                owed.turn = Box::new(move || {
                    for control in ticked.borrow().iter() {
                        control.tick(u32::MAX);
                    }
                });
                Arming::Owed(owed)
            }
            other => other,
        };
        let run = Run {
            pattern: super::commands::counted(&acts()),
            ..Run::of(2)
        };
        let (second, _) = hold::tenured(&mut rig, hung.doubled, arming, By(&setup, run));
        assert_ne!(second.open, Opened::Refused, "{second:?}");
        let put = match behind {
            true => "behind the owner's look",
            false => "ahead of it",
        };
        let (result, _) = checked_at(dir, instant, &passing_cell());
        assert_eq!(verdict(&result), (false, UNREAD), "put there {put}");
        let stands = standing(dir).unwrap().expect("a report");
        match behind {
            false => assert_eq!(stands, kernel, "the kernel road's report stands"),
            true => {
                let read = (stands.road, stands.observed.read, stands.held.is_none());
                assert_eq!(read, (Road::Attach, 0, true), "{stands:?}");
                let why = stands.observed.unread.as_deref().expect("the reason");
                let other = "is not the entry the start's reading through the kernel's node found";
                assert!(why.contains(other), "{why}");
            }
        }
        let found = format!(r#""trip":"{}""#, sha256_of(first.line().as_bytes()));
        assert!(kernel.line().contains(&found), "{}", kernel.line());
    }
}

/// A cycle held at `activation-write` in a state directory that holds no entry of an earlier cycle, over
/// the device as an earlier cycle left it: that cycle activated the volume, formatted the head and was
/// held in its fill. Cycles after the state-directory wipe share a session. The fixture clears the earlier
/// cycle's roots before starting the later cycle. With `other`, unit 8 holds zeros ahead of the later cycle.
/// `activated_again` returns the later cycle's trip record, the second start's reading of the held unit,
/// and the reading's optional failing fact.
fn activated_again(other: bool) -> (Trip, reading::Unit, Option<&'static str>) {
    use crate::failover::records::ACTIVATION_UNIT;
    let earlier = owner_setup();
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let first = hung(&earlier, &mut rig, Instant::SegmentWrite, true);
    assert_eq!(first.tenured.open, Opened::Cold, "{:?}", first.tenured);
    let wiped = owner_setup();
    let again = shape().arena(TestPlatform::heap(4096));
    let mut rig = rebooted(&rig, &again);
    let at = (ACTIVATION_UNIT * UNIT) as usize;
    rig.media.borrow_mut()[..at].fill(0);
    if other {
        rig.media.borrow_mut()[at..at + PIECE].fill(0);
    }
    let held = hung(&wiped, &mut rig, Instant::ActivationWrite, true);
    let trip = held.at_park.and_then(|park| park.trip);
    let trip = trip.expect("the hold's trip record");
    let dir = wiped.state.clone();
    std::fs::remove_file(dir.join(record_name("open", 1))).unwrap();
    restarted(&dir);
    let (scratch, medium) = (Scratch::new(), rig.media.borrow().clone());
    let host = hosted(&scratch);
    let node = prebind(&host, &medium, Fault::None);
    bound(&wiped, &scratch, &host, Some(node));
    let report = standing(&dir).unwrap().expect("the start's report");
    let fact = fact_of(&dir, &report);
    (trip, report.held.expect("the held unit"), fact)
}

/// The activation record states the volume and the session and nothing of a cycle, so over a unit 8 that
/// an earlier cycle activated, a cycle of `activation-write` holds a write of the bytes the unit already
/// holds. The trip record's two images are one, the reading's unit says so in `same`, and the reading
/// fails as `check:held-unit`: such a unit shows neither a kept write nor a landed one.
#[test]
fn a_cycle_at_activation_write_over_the_record_an_earlier_cycle_left_holds_one_image_and_fails() {
    let _memory = crate::host::plan::tests::holding_mib(440);
    let (trip, unit, fact) = activated_again(false);
    assert_eq!((trip.start, trip.len), (8 * UNIT, PIECE as u32));
    assert_eq!(
        trip.old, trip.new,
        "the unit holds the record this cycle writes"
    );
    assert_eq!((unit.whole, unit.same), ("old", true));
    assert_eq!(fact, Some("check:held-unit"));
}

/// Over a unit 8 that holds other bytes ahead of the cycle, here zeros, the same cycle holds two images:
/// the unit reads as the kept write's hold requires, `same` is false and the reading states no failing
/// fact. The activation admits the unit whatever it holds: it writes the record and reads its own bytes
/// back.
#[test]
fn a_cycle_at_activation_write_over_a_unit_of_other_bytes_reads_as_its_hold_requires() {
    let _memory = crate::host::plan::tests::holding_mib(440);
    let (trip, unit, fact) = activated_again(true);
    assert_eq!((trip.start, trip.len), (8 * UNIT, PIECE as u32));
    assert_ne!(
        trip.old, trip.new,
        "the unit held other bytes than the record"
    );
    assert_eq!((unit.whole, unit.same), ("old", false));
    assert_eq!(fact, None);
}

#[test]
fn a_start_past_its_activation_refuses_an_earlier_cycle_s_roots_and_formats_over_zeros() {
    let _memory = crate::host::plan::tests::holding_mib(560);
    let stale = "MetadataOutcome::StaleSession";
    // The device as an earlier cycle left it: one held at its first payload write, and one held at a
    // suffix block that landed, with that cycle's trip record.
    let left_by = |ahead: Instant| {
        let earlier = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let first = hung(&earlier, &mut rig, ahead, true);
        assert_eq!(first.tenured.open, Opened::Cold, "{:?}", first.tenured);
        let medium = rig.media.borrow().clone();
        (medium, first.at_park.and_then(|park| park.trip))
    };
    let (formatted, _) = left_by(Instant::SegmentWrite);
    let (landed, block) = left_by(Instant::SuffixLanded);
    let rows = [
        (&formatted, Instant::RootSlotWrite, 0..0, true),
        (&formatted, Instant::RootSlotWrite, 8..9, true),
        (&formatted, Instant::RootSlotWrite, 0..8, false),
        (&formatted, Instant::SegmentWrite, 0..8, false),
    ];
    for (medium, instant, zeros, refused) in rows {
        let row = format!("{} over units {zeros:?} of zeros", instant.name());
        let wiped = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        rig.media.borrow_mut().clone_from(medium);
        let (from, to) = ((zeros.start * UNIT) as usize, (zeros.end * UNIT) as usize);
        rig.media.borrow_mut()[from..to].fill(0);
        let held = hung(&wiped, &mut rig, instant, true);
        let trip = held.at_park.and_then(|park| park.trip);
        if refused {
            let ended = (held.tenured.open, held.tenured.code.as_str());
            assert_eq!(ended, (Opened::Refused, stale), "{row}");
            assert_eq!(trip, None, "{row}: no write of the state's");
            continue;
        }
        let trip = trip.expect("the hold's trip record");
        assert_ne!(trip.old, trip.new, "{row}: two images");
        if !instant.opens() {
            assert_eq!(held.tenured.open, Opened::Cold, "{row}");
        }
    }
    let left = block.expect("the earlier cycle's trip record");
    let start_over = |medium: &[u8], instant: Instant| {
        let wiped = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        rig.media.borrow_mut().clone_from_slice(medium);
        rig.media.borrow_mut()[..(8 * UNIT) as usize].fill(0);
        let held = hung(&wiped, &mut rig, instant, true);
        let medium = rig.media.borrow().clone();
        (
            held.tenured,
            held.at_park.and_then(|park| park.trip),
            medium,
        )
    };
    let (ended, trip, zeroed) = start_over(&landed, Instant::RootSlotWrite);
    assert_eq!(trip, None, "the start that zeroed a unit writes no root");
    assert_eq!(
        (ended.open, ended.code.as_str(), ended.reason.as_deref()),
        (Opened::Refused, "Exit::Rerun Cleared", None),
        "{ended:?}"
    );
    let block = left.start as usize..left.start as usize + left.len as usize;
    assert!(
        zeroed[block.clone()].iter().all(|&byte| byte == 0),
        "the start zeroed the earlier cycle's landed block"
    );
    let layout = shape().layout().expect("the shape lays out");
    let (prefix, region) = (
        layout.units as usize,
        (layout.units - crate::failover::records::delta_blocks(&layout)) as usize,
    );
    let units = landed
        .as_chunks::<{ UNIT as usize }>()
        .0
        .iter()
        .zip(zeroed.as_chunks::<{ UNIT as usize }>().0);
    let changed: Vec<usize> = (0..prefix)
        .zip(units)
        .filter_map(|(unit, (before, after))| (before != after).then_some(unit))
        .filter(|unit| *unit > 8)
        .collect();
    let at = block.start / UNIT as usize;
    let zero = |unit: &usize| {
        let at = unit * UNIT as usize;
        *unit >= region && zeroed[at..at + UNIT as usize].iter().all(|&byte| byte == 0)
    };
    assert!(
        changed.contains(&at) && changed.iter().all(zero),
        "in the metadata prefix behind its activation unit the start changed units {changed:?}: \
         each is a unit of the delta region, from unit {region}, that reads zero"
    );
    let (_, trip, _) = start_over(&zeroed, Instant::SuffixWrite);
    let trip = trip.expect("the next start's hold");
    assert_eq!((left.start, left.len), (trip.start, trip.len));
    // SHA-256 of 4,096 zero bytes.
    let zeros = "ad7facb2586fc6e966c004d7d1d16b024f5805ff7cb47c7a85dabd8b48892ca7";
    assert_eq!(
        trip.old,
        [zeros],
        "the next start's block is held over zeros"
    );
    assert_ne!(trip.old, trip.new, "two images");
}

/// The line of an arming that ended with no hold at the write of the piece at `start`.
fn unheld_at(start: u64) -> Value {
    json!({ "unheld": {
        "instant": HELD.name(), "start": start, "len": PIECE,
        "why": "the driver refused the read: QueueFull",
    } })
}

/// A tenure has one arming, and an `unheld` line states that it ended with no hold. The tenure runs on
/// behind that line, so its writes, completions, refusals and reads still replay. A second `unheld` line
/// and a hold's line behind it are none of the wrapper's, which has no hold left to state: the record does
/// not replay. Over a medium that holds the unit as the hold's line and a trip record of that hold
/// require, such a record reads `check:reading`.
#[test]
fn a_hold_s_line_behind_an_arming_that_ended_with_no_hold_refuses_the_replay() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let medium = medium_with(&piece(3), FILL, &piece(4));
    let ended = [write(0, 0, &piece(3)), completed(0, true), unheld_at(UNIT)];
    let ran_on = [
        &ended[..],
        &[
            write(1, 2 * UNIT, &piece(5)),
            completed(1, true),
            json!({ "read": { "start": 0, "len": PIECE } }),
            write(2, 2 * UNIT, &piece(6)),
            refused(2),
        ],
    ]
    .concat();
    let (_, judged, _) = replayed(&record(&ran_on)).unwrap();
    let settled = [
        settled_as(0, 0, &piece(3)),
        settled_as(1, 2 * UNIT, &piece(5)),
    ];
    assert_eq!(judged, settled, "the tenure runs on behind the line");
    let sixth = format!("line 6 of {WRITES} is no line of the record");
    // The hold's line behind the arming's end, with the trip record of that hold beside it. The record
    // of a tenure that held states its hold's regions behind its header, so the line is its seventh.
    let seventh = sixth.replace("line 6 of", "line 7 of");
    std::fs::write(dir.join(WRITES), record(&ended)).unwrap();
    kept_beside(dir, &medium, FILL);
    let stored = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
    let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD), "{report:?}");
    let why = report.observed.unread.clone().unwrap_or_default();
    assert!(
        report.held.is_none() && why.contains(&seventh),
        "{report:?}"
    );
    let twice = [&ended[..], &[unheld_at(UNIT)]].concat();
    let refused_twice = replayed(&record(&twice)).unwrap_err();
    assert!(refused_twice.contains(&sixth), "{refused_twice}");
}

/// The wrapper latches the record with its hold's line and begins no append behind it. So bytes behind a
/// whole hold's line are no torn append of the wrapper's: one byte, the head of a line and a whole line
/// there each refuse the replay, and the reading reads `check:reading`. A record that ends at the hold's
/// line feed replays. A hold's line cut inside it reads as absent, as any torn last line does, and so
/// does a torn line behind an `unheld` line, where the record was still written.
#[test]
fn bytes_behind_a_whole_hold_s_line_refuse_the_replay() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let medium = medium_with(&piece(3), FILL, &piece(4));
    let lines = [write(0, 0, &piece(3)), completed(0, true)];
    std::fs::write(dir.join(WRITES), record(&lines)).unwrap();
    kept_beside(dir, &medium, FILL);
    let held = std::fs::read(dir.join(WRITES)).unwrap();
    let parked = replay(&held).unwrap().parked;
    assert!(parked.is_some(), "the record ends at its hold's line");
    let whole = format!("{}\n", write(1, 2 * UNIT, &piece(5)));
    for behind in ["x", "{\"write\":1,", whole.as_str()] {
        let longer = [&held[..], behind.as_bytes()].concat();
        let refused = replay(&longer).err().expect("bytes behind the hold's line");
        assert!(refused.contains("line 7"), "{behind:?}: {refused}");
    }
    std::fs::write(dir.join(WRITES), [&held[..], b"x"].concat()).unwrap();
    let stored = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
    let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
    let why = report.observed.unread.clone().unwrap_or_default();
    assert!(report.held.is_none() && why.contains("line 7"), "{why}");
    let (result, _) = checked(dir, None, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD));
    for cut in [held.len() - 1, held.len() - 9] {
        let torn = replay(&held[..cut]).unwrap();
        assert!(torn.parked.is_none(), "a hold's line cut at {cut}");
        assert_eq!(torn.plan, [settled_as(0, 0, &piece(3))]);
    }
    let ended = [&lines[..], &[unheld_at(UNIT)]].concat();
    let written = [&record(&ended)[..], b"{\"write\":1,"].concat();
    let ran_on = replay(&written).unwrap();
    assert_eq!(ran_on.plan, [settled_as(0, 0, &piece(3))]);
}

/// The cap of the exercise's bytes holds the range that the line of an arming that ended with no hold
/// states, as it holds a write's, a read's and a hold's: the wrapper stood under the cap, which refuses a
/// command past it ahead of its line. A record with such a line whose range ends past the cap, one that
/// starts at the cap among them, does not replay for a reading under that cap, and the check reads
/// `check:reading`. One whose range ends at the cap's last byte replays, and the cycle reads
/// `check:held-unit`, as a cycle that held no unit does.
#[test]
fn the_line_of_an_arming_that_ended_past_the_exercise_s_bytes_refuses_the_record() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let (medium, cap, by) = ([piece(3), piece(4)].concat(), 2 * UNIT, start(2));
    let rows = [
        ("a range that ends at the cap", UNIT, None),
        ("a range that starts at the cap", cap, Some(3 * UNIT)),
        ("a range behind the cap", 2 * cap, Some(5 * UNIT)),
    ];
    for (what, at, past) in rows {
        let lines = [write(0, 0, &piece(3)), completed(0, true), unheld_at(at)];
        std::fs::write(dir.join(WRITES), record(&lines)).unwrap();
        let capped = reading::record(dir, &by, cap).err();
        let under = Under {
            by: &by,
            road: Road::Kernel,
            cap,
            stated: None,
            trip: None,
            launch: launched(dir, 2),
        };
        let stored = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
        let report = reading::taken(dir, &under, stored).unwrap();
        let (result, _) = checked(dir, None, &passing_cell());
        let stated = past.map(|end| {
            format!(
                "line 5 of {WRITES} states the byte {end}, past the {cap} bytes of the exercise"
            )
        });
        assert_eq!(capped, stated, "{what}");
        assert_eq!(report.observed.unread, stated, "{what}");
        let read = if past.is_some() { UNREAD } else { UNHELD };
        assert_eq!(verdict(&result), (false, read), "{what}");
    }
}

/// The wrapper appends a hold's line ahead of the trip record of that hold. A writes record that ends in
/// a hold's line beside no trip record is so a hold whose trip record did not publish or is gone, and no
/// cycle that held no unit: the reading states the reason and no unit, and the check reads
/// `check:reading`, whether the trip record went behind the reading or was gone ahead of it. The
/// completed write reads whole in both, and with the trip record back the cycle passes.
#[test]
fn a_hold_s_line_beside_no_trip_record_reads_check_reading() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let medium = medium_with(&piece(3), FILL, &piece(4));
    let lines = [write(0, 0, &piece(3)), completed(0, true)];
    std::fs::write(dir.join(WRITES), record(&lines)).unwrap();
    let trip = kept_beside(dir, &medium, FILL);
    let stored = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
    let read = || taken(dir, &start(2), Road::Kernel, stored).unwrap();
    let printed = || {
        let (result, _) = checked(dir, None, &passing_cell());
        let (ok, code) = verdict(&result);
        (ok, code.to_owned())
    };
    read();
    assert_eq!(printed(), (true, "Warm".to_owned()));
    std::fs::remove_file(dir.join(TRIP)).unwrap();
    let gone = (false, UNREAD.to_owned());
    assert_eq!(printed(), gone, "gone behind the reading");
    let unmade = read();
    let why = unmade.observed.unread.clone().unwrap_or_default();
    assert_eq!(printed(), gone, "gone ahead of the reading: {why}");
    assert!(unmade.held.is_none() && why.contains(TRIP), "{why}");
    let completed = (unmade.observed.read, unmade.observed.failed.clone());
    assert_eq!(completed, (1, None), "the completed write reads whole");
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    read();
    assert_eq!(
        printed(),
        (true, "Warm".to_owned()),
        "the trip record again"
    );
}

/// A landed hold is the hold of one write of the record: the wrapper stated that write, passed it on and
/// withheld its completion, so the last write the record states at the hold's range has no terminal, and
/// its digests are the trip record's new image. Over fresh space, where the record holds no image the
/// unit's pieces are compared with, and over a medium that holds the unit as the hold requires, the check
/// passes only that record. A record with no write of the range, one whose write of it completed, failed
/// or was refused, one whose write states other bytes than the trip record, and one that states a later
/// write of the range each read `check:reading`. So does the first row's record with its hold inside the
/// root area, at byte 8,192, where no write of a fill's state starts: its trip record is none. So do a
/// record with a later, longer write at the held start and one with a later write that starts inside a
/// held range of three pieces, on a cell that passes but for the hold's line: the last write over a
/// byte of the range is not the held one. A later write that begins where the range ends or ends where
/// it begins, and an earlier completed write over the range, leave the hold as it is. Whether a record
/// with such an earlier write replays is the state's rule, by the regions the record states: with the
/// payload from the held start the earlier write is one of the delta region and the cell passes, and
/// with the payload from the fill's first byte it was the tenure's first payload write, which the
/// replay refuses for that rule and not at the hold's line.
#[test]
fn a_landed_hold_is_bound_to_the_write_of_its_range_that_the_record_states_last() {
    let landed = Instant::SegmentLanded;
    let (at, new) = (FILL, piece(7));
    let held = |at: u64| write(1, at, &new);
    let rows = [
        ("the write with no terminal", at, vec![held(at)], true),
        ("no write of the range", at, Vec::new(), false),
        (
            "a write of another range",
            at,
            vec![write(1, at + UNIT, &new)],
            false,
        ),
        (
            "a write that completed",
            at,
            vec![held(at), completed(1, true)],
            false,
        ),
        (
            "a write whose completion states a failure",
            at,
            vec![held(at), completed(1, false)],
            false,
        ),
        (
            "a write the driver refused",
            at,
            vec![held(at), refused(1)],
            false,
        ),
        (
            "a write of other bytes",
            at,
            vec![write(1, at, &piece(9))],
            false,
        ),
        (
            "a later write of the range",
            at,
            vec![held(at), write(2, at, &new), completed(2, true)],
            false,
        ),
        (
            "a later write of the range that the driver refused",
            at,
            vec![held(at), write(2, at, &new), refused(2)],
            false,
        ),
        (
            "the write with no terminal, inside the root area",
            2 * UNIT,
            vec![held(2 * UNIT)],
            false,
        ),
    ];
    // The reading and the check's verdict over a record of `behind` and a landed hold of `lent` at `at`,
    // with its trip record, where the record states `regions` as those its hold was armed by and the
    // medium holds `lent` at `at` and `beyond` behind it.
    let judged_under =
        |regions: (u64, u64), at: u64, lent: &[u8], behind: &[Value], beyond: &[u8]| {
            let medium = medium_with(&piece(3), at, &[lent, beyond].concat());
            let scratch = Scratch::new();
            let dir = scratch.path();
            tenured(dir, 1);
            started(dir, 2);
            let lines = [&[write(0, 0, &piece(3)), completed(0, true)][..], behind].concat();
            let text = String::from_utf8(record_under(regions, &lines)).unwrap();
            std::fs::write(dir.join(WRITES), text.replace(HELD.name(), landed.name())).unwrap();
            let trip = Trip {
                old: vec![sha256_of(&piece(0xee)); lent.len().div_ceil(PIECE)],
                new: lent.chunks(PIECE).map(sha256_of).collect(),
                prefixes: Trip::prefixes(&vec![0xee; lent.len()]),
                ..held_beside(dir, false, (at, lent.len() as u32))
            };
            state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
            let stored = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
            let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
            let (result, _) = checked_at(dir, landed, &passing_cell());
            let (ok, code) = verdict(&result);
            (report, (ok, code.to_owned()))
        };
    let judged = |at: u64, lent: &[u8], behind: &[Value], beyond: &[u8]| {
        judged_under(PAYLOAD_AT_FILL, at, lent, behind, beyond)
    };
    let read = |passes: bool| match passes {
        true => (true, "Warm".to_owned()),
        false => (false, UNREAD.to_owned()),
    };
    for (what, at, behind, passes) in rows {
        let (report, printed) = judged(at, &new, &behind, &[]);
        let why = &report.observed.unread;
        assert_eq!(printed, read(passes), "{what}: {why:?}");
        assert_eq!(report.held.is_some(), passes, "{what}: {why:?}");
        // A hold of a fill's state inside the root area is of a write below the payload the record
        // states: the record does not replay, and the reading states that refusal and takes no trip
        // record.
        let outside = (why.as_deref()).is_some_and(|why| why.contains("lies outside the region"));
        assert_eq!(outside, at < FILL, "{what}: {why:?}");
    }
    // The held write is the last the record states over a byte of the hold's range. A later write that
    // meets the range at another start or length could have left the bytes the held unit reads as: each
    // row's later write states the held bytes where the two meet, so the cell passes but for the hold's
    // line. A later write that shares only an end of the range, and an earlier one over it, change
    // nothing.
    let (above, three) = (piece(8), pieces_of(0x40, 3));
    let (longer, filler) = ([&new[..], &above].concat(), vec![0xee; 2 * PIECE]);
    let wide = write(1, at, &three);
    assert_eq!(wide["qualified"], json!(false), "premise: {wide}");
    let done = |line: Value| [line, completed(2, true)];
    let rows = [
        (
            "a longer write at the held start",
            &new,
            [&[held(at)][..], &done(write(2, at, &longer))].concat(),
            &above,
            false,
        ),
        (
            "a write that starts inside a held range of three pieces",
            &three,
            [
                &[wide][..],
                &done(write(2, at + UNIT, &three[PIECE..][..PIECE])),
            ]
            .concat(),
            &Vec::new(),
            false,
        ),
        (
            "a write that begins where the held range ends",
            &new,
            [&[held(at)][..], &done(write(2, at + UNIT, &above))].concat(),
            &above,
            true,
        ),
        (
            "a write that ends where the held range begins",
            &new,
            [&[held(at)][..], &done(write(2, at - UNIT, &piece(0xee)))].concat(),
            &Vec::new(),
            true,
        ),
        (
            "a write that starts below the held range and ends inside it",
            &new,
            [
                &[held(at)][..],
                &done(write(2, at - UNIT, &[&piece(0xee)[..], &new[..]].concat())),
            ]
            .concat(),
            &Vec::new(),
            false,
        ),
        (
            "an earlier completed write over the held range",
            &new,
            vec![
                write(1, at - UNIT, &filler),
                completed(1, true),
                write(2, at, &new),
            ],
            &Vec::new(),
            true,
        ),
    ];
    // What each row reads as: the check's verdict, whether the reading credits a unit, and whether the
    // replay refused the record at the hold's line.
    let (mut read_as, mut required) = (Vec::new(), Vec::new());
    for (what, lent, behind, beyond, passes) in rows {
        let (report, printed) = judged(at, lent, &behind, beyond);
        let why = report.observed.unread.clone().unwrap_or_default();
        let at_the_hold = why.contains("over a byte of its range is none of that range");
        read_as.push((what, printed, report.held.is_some(), at_the_hold));
        required.push((what, read(passes), passes, !passes));
    }
    assert_eq!(read_as, required);
    // An earlier completed write over the range is no later write over it, wherever it begins, and the
    // hold's line is taken. Whether such a record replays is then the state's rule, by the regions the
    // record states. Where they begin the payload at the held start, an earlier write that begins below
    // it is one of the delta region, and the cell passes. Where they begin the payload at or below
    // that write's start, it was the tenure's first payload write: the replay refuses the record for
    // the state's rule, and not at the hold's line.
    let high = at + 2 * UNIT;
    let earlier = [
        write(1, high - UNIT, &filler),
        completed(1, true),
        write(2, high, &new),
    ];
    let (report, printed) = judged_under((FILL, high), high, &new, &earlier, &[]);
    let why = &report.observed.unread;
    assert_eq!(
        (printed, report.held.is_some()),
        (read(true), true),
        "{why:?}"
    );
    let (report, printed) = judged_under(PAYLOAD_AT_FILL, high, &new, &earlier, &[]);
    let why = report.observed.unread.clone().unwrap_or_default();
    assert_eq!(
        (printed, report.held.is_some()),
        (read(false), false),
        "{why}"
    );
    let by_the_rule = why.contains("is not the first its state names");
    let at_the_hold = why.contains("over a byte of its range is none of that range");
    assert!(by_the_rule && !at_the_hold, "{why}");
}

/// A hold's write is the first its state names, so a record whose own lines state, ahead of the held
/// write, a write that the state names ahead of it is no history of a hold. Under
/// `segment-landed`, over a medium that holds the held write's bytes and beside a trip record that
/// matches the hold's line and the write's digests: behind a write at the held place that completed,
/// whole or as a failure, the reading replays no record and states no unit, and the check reads
/// `check:reading`. That write was the tenure's first payload write, or the held place is no payload.
/// The same write refused by the driver, or stated with no terminal, refuses the record as well: the
/// wrapper's hold took that write at its submit, so a refusal of it ended the arming, and while it has
/// no terminal the hold waits for its completion and takes no write behind it. No run of the wrapper
/// leaves a landed hold of a later write there, and a replay that asked its hold of the completed
/// writes alone would state the cycle's held unit from a hold that the record does not show.
///
/// The tenure's regions tell a payload write from one of the delta region, and the record states them.
/// A completed write at unit 36 stands ahead of a held segment at unit 52, kept and landed. Where the
/// record states the payload from unit 32, the write at 36 was a payload write and the hold of a later
/// one is none: the reading replays no record and the check reads `check:reading`. Where the record
/// states the payload from unit 48, the write at 36 was a delta block's and the cell passes. The
/// wrapper, armed by a layout of 48 units, states those regions, passes the write at 36 on and holds
/// the one at 52.
#[test]
fn a_hold_behind_a_completed_write_that_its_state_names_ahead_of_it_is_no_history_of_a_hold() {
    let landed = Instant::SegmentLanded;
    let (at, old, new) = (FILL, piece(5), piece(7));
    let not_first = "is not the first its state names";
    let settled = [write(0, 0, &piece(3)), completed(0, true)];
    let image = medium_with(&piece(3), at, &new);
    let rows = [
        ("a write that completed", vec![completed(1, true)]),
        ("a write the device failed", vec![completed(1, false)]),
        ("a write the driver refused", vec![refused(1)]),
        ("a write with no terminal", Vec::new()),
    ];
    for (what, ended) in rows {
        let scratch = Scratch::new();
        let dir = scratch.path();
        tenured(dir, 1);
        started(dir, 2);
        let earlier = [write(1, at, &old)];
        let lines = [&settled[..], &earlier, &ended, &[write(2, at, &new)]].concat();
        held_under(dir, landed, &lines, (at, &old, &new));
        let stored = |settled: &[Judged]| observed(&mut Stored::of(&image), settled);
        let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
        let (result, _) = checked_at(dir, landed, &passing_cell());
        let why = report.observed.unread.clone().unwrap_or_default();
        assert_eq!(verdict(&result), (false, UNREAD), "{what}: {why}");
        let replayed = (report.writer.is_some(), report.held.is_some());
        assert_eq!(replayed, (false, false), "{what}: {why}");
        assert!(why.contains(not_first), "{what}: {why}");
    }
    // The pair that only the tenure's regions tell apart: a completed write at unit 36 ahead of a held
    // segment at unit 52. A tenure whose record states its payload from unit 32 wrote a payload write
    // at 36, and its hold of a later one is none. A tenure whose record states its payload from unit
    // 48 wrote a delta block at 36, and its first payload write is the one at 52.
    let (earlier, held_at) = (36 * UNIT, 52 * UNIT);
    let (at_32, at_48) = ((21 * UNIT, 32 * UNIT), (21 * UNIT, 48 * UNIT));
    let judged = |instant: Instant, regions: (u64, u64)| {
        let scratch = Scratch::new();
        let dir = scratch.path();
        tenured(dir, 1);
        started(dir, 2);
        let landing = (!instant.keeps()).then(|| write(2, held_at, &new));
        let ahead = [
            &settled[..],
            &[write(1, earlier, &piece(4)), completed(1, true)],
        ]
        .concat();
        let lines: Vec<Value> = ahead.into_iter().chain(landing).collect();
        held_within(
            dir,
            instant,
            record_under(regions, &lines),
            (held_at, &old, &new),
        );
        // The medium holds each completed write, and the held unit as its hold requires.
        let unit = if instant.keeps() { &old } else { &new };
        let mut image = medium_with(&piece(3), earlier, &piece(4));
        image.resize(held_at as usize, 0xee);
        image.extend_from_slice(unit);
        let stored = |settled: &[Judged]| observed(&mut Stored::of(&image), settled);
        let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
        let (result, _) = checked_at(dir, instant, &passing_cell());
        let (ok, code) = verdict(&result);
        let why = report.observed.unread.clone().unwrap_or_default();
        let read = (report.writer.is_some(), report.held.is_some());
        (read, (ok, code.to_owned()), why.contains(not_first))
    };
    let refused = ((false, false), (false, UNREAD.to_owned()), true);
    let passed = ((true, true), (true, "Warm".to_owned()), false);
    for instant in [Instant::SegmentLanded, Instant::SegmentWrite] {
        let name = instant.name();
        assert_eq!(judged(instant, at_32), refused, "{name}: payload from 32");
        assert_eq!(judged(instant, at_48), passed, "{name}: payload from 48");
    }
    // The same two writes through the wrapper, whose hold is armed by a layout of 48 units and whose
    // record states that hold's regions: the write at 36 passes on unheld, and the one at 52 is held.
    let prefix_of_48 = Layout {
        units: 48,
        ..DELTA_AT_21
    };
    let script = [Lent::at(earlier, &piece(4)), Lent::at(held_at, &new)];
    let tenure = landed_under(&prefix_of_48, landed, &script, None);
    assert_eq!(
        tenure.printed,
        (true, "Warm".to_owned()),
        "the first segment"
    );
    let stated = &tenure.lines[0]["armed"];
    let edges = (stated["delta"].as_u64(), stated["payload"].as_u64());
    assert_eq!(
        edges,
        (Some(at_48.0), Some(at_48.1)),
        "the record's regions"
    );
    assert_eq!(stated["instant"], json!(landed.name()), "under its instant");
    assert_eq!((tenure.trip.start, tenure.handed), (held_at, vec![1, 0, 0]));
}

/// A hold that keeps its write takes the write at its submit, ahead of the write's line and of the
/// driver. So a record with no point states, ahead of such a hold's line, no write that the hold's
/// state names, whatever came of that write: under `activation-write` no write of the activation
/// record's shape, and under `root-slot-write` no write of a root slot's shape. Each row lays a held
/// line and a trip record that match, over a medium that holds the unit as it stood. Behind an earlier
/// write of the held shape that the driver refused, and behind one with no terminal, the reading
/// replays no record and states no unit, its reason says that a hold that keeps its write takes such a
/// write ahead of its line, and the check reads `check:reading`. Behind an earlier write
/// of another shape, refused or with no terminal, the cell passes: a root slot's write ahead of the
/// held activation record, and the activation record's ahead of a held root slot.
#[test]
fn a_kept_hold_behind_a_refused_or_unterminated_write_of_its_shape_is_no_history_of_a_hold() {
    use crate::failover::records::ACTIVATION_UNIT;
    let not_first = "is not the first its state names";
    let kept_ahead = "a hold that keeps its write takes such a write ahead of its line";
    let (old, new) = (piece(5), piece(7));
    let settled = [write(0, FILL, &piece(3)), completed(0, true)];
    // The medium holds each unit below the settled write's as a held unit stood.
    let image = [old.repeat(FIRST_SLOT_UNIT as usize), piece(3)].concat();
    let (activation, slot_a, slot_b) = (ACTIVATION_UNIT * UNIT, 0, UNIT);
    let rows = [
        (Instant::ActivationWrite, activation, activation, slot_a),
        (Instant::RootSlotWrite, slot_a, slot_b, activation),
    ];
    for (instant, held_at, shaped, other) in rows {
        let name = instant.name();
        for (at, passes) in [(shaped, false), (other, true)] {
            let terminals = [("refused", vec![refused(1)]), ("no terminal", Vec::new())];
            for (terminal, ended) in terminals {
                let scratch = Scratch::new();
                let dir = scratch.path();
                tenured(dir, 1);
                started(dir, 2);
                let earlier = [write(1, at, &piece(4))];
                let lines = [&settled[..], &earlier, &ended].concat();
                held_under(dir, instant, &lines, (held_at, &old, &new));
                let stored = |settled: &[Judged]| observed(&mut Stored::of(&image), settled);
                let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
                let (result, _) = checked_at(dir, instant, &passing_cell());
                let printed = if passes {
                    (true, "Warm")
                } else {
                    (false, UNREAD)
                };
                let why = report.observed.unread.clone().unwrap_or_default();
                let what = format!("{name}: a write at byte {at}, {terminal}");
                assert_eq!(verdict(&result), printed, "{what}: {why}");
                let replayed = (report.writer.is_some(), report.held.is_some());
                assert_eq!(replayed, (passes, passes), "{what}: {why}");
                let named = why.contains(not_first) && why.contains(kept_ahead);
                assert_eq!(named, !passes, "{what}: {why}");
            }
        }
    }
}

/// The same rule holds a kept segment, a kept header and a kept suffix block, under regions that begin
/// the delta region at unit 21 and the payload at unit 32: a hold of `segment-write`, `header-write`
/// or `suffix-write` takes each write of its kind at the write's submit, so no line of such a write
/// stands ahead of its line. A payload write ahead of a held segment, a payload write that starts
/// below a completed payload write before it ahead of a held header, and a unit of the delta region
/// behind a completed payload write ahead of a held suffix block each refuse the record where the
/// driver refused that write and where it has no terminal. A write of another kind in that place,
/// refused or with no terminal, refuses nothing.
///
/// A hold that lands its write is asked at each submit too. A landed
/// segment's hold takes the tenure's first payload write at that write's submit: where the driver
/// refused that write the arming ended there, and where the write has no terminal the hold waits for
/// its completion and takes no other. So a refused payload write and one with no terminal ahead of a
/// landed segment each refuse the record, which no run of the wrapper leaves, and a refused write of
/// the delta region, or one with no terminal, refuses nothing: a segment's state names none. A
/// replay that asked a landed hold of the writes with a completion's line alone would take a hold
/// behind a refused write that the wrapper's hold had taken.
#[test]
fn a_kept_fill_s_hold_is_refused_behind_each_write_of_its_kind_whatever_the_write_s_terminal() {
    let not_first = "is not the first its state names";
    let regions = (21 * UNIT, 32 * UNIT);
    let held = |instant: Instant, unit: u64| {
        let kept = instant.keeps();
        let status = (!kept).then(|| json!({ "kernel": PIECE }));
        json!({ "held": {
            "instant": instant.name(), "kept": kept, "start": unit * UNIT, "len": PIECE,
            "status": status,
        } })
    };
    // Whether the record of `ahead`, then the write at `earlier` with its terminal, then the hold of
    // `instant` at `unit` replays, for a refused write and for one with no terminal.
    let replays = |instant: Instant, ahead: &[Value], earlier: u64, unit: u64| {
        let stated = |line: &&Value| line.get("write").is_some();
        let number = ahead.iter().filter(stated).count() as u64;
        let terminals = [vec![refused(number)], Vec::new()];
        terminals.map(|ended| {
            let written = [write(number, earlier * UNIT, &piece(9))];
            let landing = (!instant.keeps()).then(|| write(number + 1, unit * UNIT, &piece(7)));
            let lines: Vec<Value> = (ahead.iter().cloned())
                .chain(written)
                .chain(ended)
                .chain(landing)
                .chain([held(instant, unit)])
                .collect();
            let text = String::from_utf8(record_under(regions, &lines)).unwrap();
            let refused = replay(text.replace(HELD.name(), instant.name()).as_bytes()).err();
            assert!(
                refused.as_ref().is_none_or(|why| why.contains(not_first)),
                "{refused:?}"
            );
            refused.is_none()
        })
    };
    let (segment, header, suffix) = (
        Instant::SegmentWrite,
        Instant::HeaderWrite,
        Instant::SuffixWrite,
    );
    let rows = [
        (
            "a payload write ahead of the kept segment",
            (segment, Vec::new(), 36, 52),
            false,
        ),
        (
            "a write of the delta region ahead of the kept segment",
            (segment, Vec::new(), 24, 52),
            true,
        ),
        (
            "a payload write below the completed one before it, ahead of the header",
            (header, completed_at(0, 40), 38, 36),
            false,
        ),
        (
            "a payload write past the completed one before it, ahead of the header",
            (header, completed_at(0, 40), 44, 36),
            true,
        ),
        (
            "a unit of the delta region behind a completed payload write, ahead of the block",
            (suffix, completed_at(0, 40), 24, 22),
            false,
        ),
        (
            "a unit of the checkpoint slots behind a completed payload write, ahead of the block",
            (suffix, completed_at(0, 40), 12, 22),
            true,
        ),
        (
            "a payload write ahead of the landed segment",
            (Instant::SegmentLanded, Vec::new(), 36, 52),
            false,
        ),
        (
            "a write of the delta region ahead of the landed segment",
            (Instant::SegmentLanded, Vec::new(), 24, 52),
            true,
        ),
    ];
    for (what, (instant, ahead, earlier, unit), replayed) in rows {
        let both = replays(instant, &ahead, earlier, unit);
        assert_eq!(both, [replayed; 2], "{what}: refused, and no terminal");
    }
}

/// A point's hold takes the first write its state names behind a publication, at that write's submit
/// and ahead of the driver. Under regions that begin the delta region at unit 21 and the payload at
/// unit 32, a payload write at unit 40 and its block at unit 22 complete, which is one publication,
/// and the record's last line states the kept segment at unit 44. A payload write at unit 48 ahead
/// of that line is one the point's hold had taken: the record does not replay where the driver
/// refused that write, which the hold kept from the driver, and where the write has no terminal.
/// A write of the delta region at unit 24 in that place is none a segment's state names, and the
/// record counts its one publication, refused or with no terminal. A replay that left a refused
/// write out ahead of its count would credit the point behind a write that the hold had taken. The
/// payload write that feeds a publication's block need not have completed: the block's whole
/// completion is the publication.
#[test]
fn a_point_s_hold_is_refused_behind_a_write_its_state_names_whatever_the_write_s_terminal() {
    let regions = (21 * UNIT, 32 * UNIT);
    let kept = json!({ "held": {
        "instant": HELD.name(), "kept": true, "start": 44 * UNIT, "len": PIECE, "status": null,
    } });
    // A publication, then a write at `unit` with the terminal `ended`, then the kept segment.
    let behind_a_publication = |unit: u64, ended: Vec<Value>| {
        let later = vec![write(2, unit * UNIT, &piece(9))];
        let hold = vec![kept.clone()];
        pointed(
            regions,
            &[completed_at(0, 40), completed_at(1, 22), later, ended, hold].concat(),
        )
    };
    let none = "is not the first its state names behind a publication";
    for (terminal, ended) in [("refused", vec![refused(2)]), ("no terminal", Vec::new())] {
        let taken = behind_a_publication(48, ended.clone()).unwrap_err();
        assert!(taken.contains(none), "a payload write, {terminal}: {taken}");
        let counted = behind_a_publication(24, ended);
        let once = Ok((true, Some(1)));
        assert_eq!(counted, once, "a write of the delta region, {terminal}");
    }
    // The publication's own payload write with no terminal, and its block completed whole.
    let fed = vec![write(0, 40 * UNIT, &piece(9))];
    let counted = pointed(
        regions,
        &[fed, completed_at(1, 22), vec![kept.clone()]].concat(),
    );
    assert_eq!(
        counted,
        Ok((true, Some(1))),
        "a block fed by a write with no terminal"
    );
}

/// A kept hold with no point is replayed as the wrapper's hold ran, so a write that the driver refused
/// and a write with no terminal are told apart. Ahead of such a hold's line a write with no terminal
/// is one a driver took, which the hold counted at its accepted submit, and a refused write reached no
/// device and counts for nothing. The regions begin the delta region at unit 21 and the payload at
/// unit 32.
///
/// Behind a payload write at unit 40 with no terminal, a refused payload write at unit 38 is one a
/// kept header's hold had taken, and a refused unit of the delta region at unit 24 is one a kept
/// suffix block's hold had taken: neither record replays, and the reason says that such a hold takes
/// the write ahead of its line. So it is with a completed payload write at unit 44 behind one at unit
/// 50 with no terminal, ahead of a kept header. Behind the payload write with no terminal alone, the
/// header at unit 36 and the block at unit 22 replay: the write ahead need not have completed. Where
/// the driver refused that payload write, where none stands ahead, and where the one ahead starts at
/// the header's own start, the wrapper's hold passes the held write on, and the record does not
/// replay; its reason says so. The hold passes on a write of another shape than its state's too:
/// under `activation-write` the record's own unit replays and the unit behind it does not, and under
/// `root-slot-write` a unit at byte 0 replays and a unit at unit 5, which is no slot's start, does
/// not.
#[test]
fn a_kept_hold_counts_a_write_with_no_terminal_as_one_a_driver_took_and_a_refused_one_as_none() {
    use crate::failover::records::ACTIVATION_UNIT;
    let regions = (21 * UNIT, 32 * UNIT);
    let not_first = "is not the first its state names";
    let taken_ahead = "a hold that keeps its write takes such a write ahead of its line";
    let passed_on = "a hold that keeps its write passes such a write on";
    let flying = |number: u64, unit: u64| vec![write(number, unit * UNIT, &piece(9))];
    let turned_down =
        |number: u64, unit: u64| vec![write(number, unit * UNIT, &piece(4)), refused(number)];
    let (header, suffix) = (Instant::HeaderWrite, Instant::SuffixWrite);
    let rows = [
        (
            "a refused payload write below a fill with no terminal, ahead of the header",
            (header, [flying(0, 40), turned_down(1, 38)].concat(), 36),
            Some(taken_ahead),
        ),
        (
            "a refused unit of the delta region behind a fill with no terminal, ahead of the block",
            (suffix, [flying(0, 40), turned_down(1, 24)].concat(), 22),
            Some(taken_ahead),
        ),
        (
            "a completed payload write below a fill with no terminal, ahead of the header",
            (
                header,
                [completed_at(0, 40), flying(1, 50), completed_at(2, 44)].concat(),
                36,
            ),
            Some(taken_ahead),
        ),
        (
            "a header below a fill with no terminal",
            (header, flying(0, 40), 36),
            None,
        ),
        (
            "a block behind a fill with no terminal",
            (suffix, flying(0, 40), 22),
            None,
        ),
        (
            "a header below a refused fill",
            (header, turned_down(0, 40), 36),
            Some(passed_on),
        ),
        (
            "a block behind a refused fill",
            (suffix, turned_down(0, 40), 22),
            Some(passed_on),
        ),
        (
            "a header behind no payload write",
            (header, Vec::new(), 36),
            Some(passed_on),
        ),
        (
            "a block behind no payload write",
            (suffix, Vec::new(), 22),
            Some(passed_on),
        ),
        (
            "a header at the start of the payload write before it",
            (header, completed_at(0, 36), 36),
            Some(passed_on),
        ),
        (
            "the activation record's own unit",
            (Instant::ActivationWrite, Vec::new(), ACTIVATION_UNIT),
            None,
        ),
        (
            "the unit behind the activation record's",
            (Instant::ActivationWrite, Vec::new(), ACTIVATION_UNIT + 1),
            Some(passed_on),
        ),
        (
            "a first root slot at byte 0",
            (Instant::RootSlotWrite, Vec::new(), 0),
            None,
        ),
        (
            "a unit in the root area that is no slot's start",
            (Instant::RootSlotWrite, Vec::new(), 5),
            Some(passed_on),
        ),
    ];
    for (what, (instant, ahead, unit), refusal) in rows {
        let held = json!({ "held": {
            "instant": HELD.name(), "kept": true, "start": unit * UNIT, "len": PIECE,
            "status": null,
        } });
        let lines = [&ahead[..], &[held]].concat();
        let text = String::from_utf8(record_under(regions, &lines)).unwrap();
        let replayed = replay(text.replace(HELD.name(), instant.name()).as_bytes());
        let parked = replayed.map(|replay| replay.parked.map(|hold| hold.start));
        match refusal {
            None => assert_eq!(parked, Ok(Some(unit * UNIT)), "{what}"),
            Some(reason) => {
                let why = parked.expect_err(what);
                let named = why.contains(not_first) && why.contains(reason);
                assert!(named, "{what}: {why}");
            }
        }
    }
}

/// The wrapper ends its arming where an earlier write over the range of the write its hold takes is
/// still with a driver. A driver lets go of a write by its refusal, by its completion, whose line the
/// wrapper states ahead of handing it on, or by its proven stop, behind which it takes no write and
/// reports no completion. So a record shows such a write in two forms, and the replay refuses its
/// hold for each. The regions begin the delta region at unit 21 and the payload at unit 32; each
/// record states a payload write at unit 36, a payload write at unit 40 that completes, and the hold
/// of a header at unit 36.
///
/// A landed header, whose write has a line. The completion of the first write at unit 36 behind the
/// held write's line: that write was with its driver at the hold, since no stop leaves a completion.
/// The record does not replay, and the same lines with that completion ahead of the held write's
/// line do. The first write with no terminal under the held write's attach, behind an attach that
/// passed nothing on: the driver that took the held write had not stopped, and the record does not
/// replay. The same write under an earlier attach than the held write's replays: a proven stop of
/// that driver lets go of its write with no line.
///
/// A kept header, whose write has no line and names no attach. The first write with no terminal
/// refuses the hold in a record of one attach. Behind a second attach the record does not say which
/// driver made the hold, so it replays, whichever attach passed that write on: the overlap is not
/// proven there.
#[test]
fn a_hold_over_a_write_that_was_with_a_driver_at_the_hold_is_no_history_of_a_hold() {
    let regions = (21 * UNIT, 32 * UNIT);
    let (at, above) = (36 * UNIT, 40 * UNIT);
    let by = |attach: u64, mut line: Value| {
        line["attach"] = json!(attach);
        line
    };
    let held = |instant: Instant| {
        let kept = instant.keeps();
        let status = (!kept).then(|| json!({ "kernel": PIECE }));
        json!({ "held": {
            "instant": instant.name(), "kept": kept, "start": at, "len": PIECE, "status": status,
        } })
    };
    let (landed, kept) = (Instant::HeaderLanded, Instant::HeaderWrite);
    let (first, fill) = (write(0, at, &piece(1)), write(1, above, &piece(2)));
    let landing = write(2, at, &piece(3));
    let behind = "whose completion's line stands behind the held write's line";
    let flying = "over a write with no terminal";
    type Row<'r> = (&'r str, Instant, Vec<Value>, Option<&'r str>);
    let rows: [Row<'_>; 8] = [
        (
            "a completion behind the held write's line",
            landed,
            vec![
                first.clone(),
                fill.clone(),
                completed(1, true),
                landing.clone(),
                completed(0, true),
            ],
            Some(behind),
        ),
        (
            "a failed completion behind the held write's line",
            landed,
            vec![
                first.clone(),
                fill.clone(),
                completed(1, true),
                landing.clone(),
                completed(0, false),
            ],
            Some(behind),
        ),
        (
            "that completion ahead of the held write's line",
            landed,
            vec![
                first.clone(),
                fill.clone(),
                completed(1, true),
                completed(0, true),
                landing.clone(),
            ],
            None,
        ),
        (
            "no terminal, under the held write's attach behind an unused one",
            landed,
            vec![
                attach_at(1),
                by(1, first.clone()),
                by(1, fill.clone()),
                completed(1, true),
                by(1, landing.clone()),
            ],
            Some(flying),
        ),
        (
            "no terminal, under an earlier attach than the held write's",
            landed,
            vec![
                first.clone(),
                attach_at(1),
                by(1, fill.clone()),
                completed(1, true),
                by(1, landing.clone()),
            ],
            None,
        ),
        (
            "a kept hold: no terminal, in a record of one attach",
            kept,
            vec![first.clone(), fill.clone(), completed(1, true)],
            Some(flying),
        ),
        (
            "a kept hold: no terminal under the first of two attaches",
            kept,
            vec![
                first.clone(),
                attach_at(1),
                by(1, fill.clone()),
                completed(1, true),
            ],
            None,
        ),
        (
            "a kept hold: no terminal under the second of two attaches",
            kept,
            vec![
                attach_at(1),
                by(1, first.clone()),
                by(1, fill.clone()),
                completed(1, true),
            ],
            None,
        ),
    ];
    let mut wrong = Vec::new();
    for (what, instant, ahead, refusal) in rows {
        let lines = [&ahead[..], &[held(instant)]].concat();
        let text = String::from_utf8(record_under(regions, &lines)).unwrap();
        let replayed = replay(text.replace(HELD.name(), instant.name()).as_bytes());
        let parked = replayed.map(|replay| replay.parked.map(|hold| (hold.kept, hold.start)));
        let held = match (&parked, refusal) {
            (Ok(hold), None) => *hold == Some((instant.keeps(), at)),
            (Err(why), Some(reason)) => why.contains(reason),
            _ => false,
        };
        if !held {
            wrong.push(format!("{what}: {parked:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A hold's line states the hold of its record's own tenure: the header's instant, and whether that
/// instant keeps its write. The replay refuses a line that states another, ahead of any use of the
/// hold. Under `segment-write`, a record of the first payload write with no terminal and a `held`
/// line of that range whose `kept` is false, with a whole transfer's status: taken, the replay would
/// take the write's line for the held write and hold it to the kept state's rule. Under
/// `segment-landed`, a `held` line whose `kept` is true. Under `segment-write`, a kept `held` line
/// that names `header-write`. Each names a hold that the header's tenure did not arm, and the line
/// that agrees with the header replays.
///
/// The line of an arming names a state that its kind has: an instant where it states no `behind`,
/// and a point where it states one. `checkpoint-write` is a point's state and no instant, and
/// `activation-write` an instant and no point: a record that arms the first with no `behind`, or the
/// second behind a publication, does not replay, and each replays the other way round. A name of no
/// state is no line of the record.
#[test]
fn a_hold_s_line_and_an_arming_s_line_agree_with_the_record_s_header() {
    let regions = (21 * UNIT, 32 * UNIT);
    let at = 44 * UNIT;
    let held = |instant: &str, kept: bool| {
        let status = (!kept).then(|| json!({ "kernel": PIECE }));
        json!({ "held": {
            "instant": instant, "kept": kept, "start": at, "len": PIECE, "status": status,
        } })
    };
    let landing = write(0, at, &piece(7));
    let (kept, landed) = (Instant::SegmentWrite, Instant::SegmentLanded);
    // The record of the header's instant `of`, with `lines` behind its attach's line.
    let under = |of: Instant, lines: &[Value]| {
        let text = String::from_utf8(record_under(regions, lines)).unwrap();
        let header = HELD.name();
        // The header's line and the arming's line name the cases' instant; a hold's line names its own.
        let (head, behind) = text.split_at(text.find("{\"attach\"").expect("the attach's line"));
        let stated = format!("{}{behind}", head.replace(header, of.name()));
        replay(stated.as_bytes()).map(|replay| replay.parked.map(|hold| (hold.kept, hold.start)))
    };
    let another = "states a hold of another instant than the header";
    let rows = [
        (
            "a landed line under a state that keeps its write",
            (kept, vec![landing.clone(), held(kept.name(), false)]),
            Some(another),
        ),
        (
            "a kept line under a state that lands its write",
            (landed, vec![held(landed.name(), true)]),
            Some(another),
        ),
        (
            "a kept line that names another state that keeps its write",
            (kept, vec![held(Instant::HeaderWrite.name(), true)]),
            Some(another),
        ),
        (
            "the kept state's own line",
            (kept, vec![held(kept.name(), true)]),
            None,
        ),
        (
            "the landed state's own line",
            (landed, vec![landing.clone(), held(landed.name(), false)]),
            None,
        ),
    ];
    let mut wrong = Vec::new();
    for (what, (of, lines), refusal) in rows {
        let parked = under(of, &lines);
        let held = match (&parked, refusal) {
            (Ok(hold), None) => *hold == Some((of.keeps(), at)),
            (Err(why), Some(reason)) => why.contains(reason),
            _ => false,
        };
        if !held {
            wrong.push(format!("{what}: {parked:?}"));
        }
    }
    // The arming's line, with no `behind` and with one, under a state of each list and of neither:
    // the line names `name`, and the header names it too where `of` is set.
    let armed_as = |name: &str, behind: bool, of: bool| {
        let stated = match behind {
            true => record_pointed(regions, &[]),
            false => record_under(regions, &[]),
        };
        let text = String::from_utf8(stated).unwrap();
        let (head, lines) = text.split_once('\n').expect("the header's line");
        let head = match of {
            true => head.replace(HELD.name(), name),
            false => head.to_owned(),
        };
        let lines = lines.replacen(HELD.name(), name, 1);
        replay(format!("{head}\n{lines}").as_bytes()).map(|replay| replay.pointed)
    };
    let (point, instant) = (
        Instant::CheckpointWrite.name(),
        Instant::ActivationWrite.name(),
    );
    let arming = "states the regions of an arming";
    let no_line = format!("line 2 of {WRITES} is no line of the record");
    let arms = [
        ("an instant", armed_as(instant, false, true), Ok(false)),
        ("a point", armed_as(point, true, true), Ok(true)),
        (
            "a point's state with no `behind`",
            armed_as(point, false, true),
            Err(arming),
        ),
        (
            "an instant behind a publication",
            armed_as(instant, true, true),
            Err(arming),
        ),
        (
            "a name of no state",
            armed_as("segment-held", false, false),
            Err(&no_line[..]),
        ),
        (
            "a name of no state behind a publication",
            armed_as("segment-held", true, false),
            Err(&no_line[..]),
        ),
    ];
    for (what, replayed, expected) in arms {
        let held = match (&replayed, expected) {
            (Ok(pointed), Ok(behind)) => *pointed == behind,
            (Err(why), Err(reason)) => why.contains(reason),
            _ => false,
        };
        if !held {
            wrong.push(format!("{what}: {replayed:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The gated check receives the refusal once the cell's own check has returned. Under
/// `header-write` and the same regions the record states a write of two pieces at unit 12, below the
/// delta region, that the device failed; a payload write at unit 40 with no terminal; and the kept
/// header at unit 36. Its trip record matches, the medium holds the unit as it stood, and the cell's
/// own check passed. That record is one the wrapper writes, and the gated check passes it. With a
/// refused payload write at
/// unit 38 ahead of the hold's line, the wrapper's hold had taken that write: the reading replays no
/// record and states no unit, and the check reads `check:reading`.
///
/// The check refuses that record by its own replay, whatever report stands beside it. The refused
/// write changes no piece, so the plan of the changed record is the plan of the passing one. The
/// passing row's report, with the reads it keeps, is laid beside the changed record and states that
/// record by the digest of its bytes: every count and every read of it holds against the changed
/// record, and the check reads `check:reading` all the same. The same report laid beside the record
/// that it was made from passes, so the hold's rule alone is the reason. A check that took the
/// report's word for the record where its own replay refuses would pass the changed one.
#[test]
fn a_kept_header_behind_a_refused_write_its_hold_had_taken_reads_check_reading() {
    let regions = (21 * UNIT, 32 * UNIT);
    let instant = Instant::HeaderWrite;
    let not_first = "is not the first its state names";
    let taken_ahead = "a hold that keeps its write takes such a write ahead of its line";
    let (old, new, at) = (piece(5), piece(7), 36 * UNIT);
    let failed = [
        write(0, 12 * UNIT, &pieces_of(0x40, 2)),
        completed(0, false),
    ];
    let flying = [write(1, 40 * UNIT, &piece(9))];
    let turned_down = [write(2, 38 * UNIT, &piece(4)), refused(2)];
    // The medium holds the held unit as it stood, and bytes of another content around it.
    let image = medium_with(&[], at, &old);
    let laid = |dir: &Path, between: &[Value]| {
        tenured(dir, 1);
        started(dir, 2);
        let lines = [&failed[..], &flying, between].concat();
        held_within(
            dir,
            instant,
            record_under(regions, &lines),
            (at, &old, &new),
        );
    };
    let mut whole = None;
    for (between, passes) in [(&[][..], true), (&turned_down[..], false)] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        laid(dir, between);
        let stored = |settled: &[Judged]| observed(&mut Stored::of(&image), settled);
        let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
        let (result, _) = checked_at(dir, instant, &passing_cell());
        let why = report.observed.unread.clone().unwrap_or_default();
        let printed = if passes {
            (true, "Warm")
        } else {
            (false, "check:reading")
        };
        assert_eq!(verdict(&result), printed, "{why}");
        let replayed = (report.writer.is_some(), report.held.is_some());
        assert_eq!(replayed, (passes, passes), "{why}");
        let named = why.contains(not_first) && why.contains(taken_ahead);
        assert_eq!(named, !passes, "{why}");
        if passes {
            whole = Some(report);
        }
    }
    // The passing row's report beside each record, bound to it by the digest of the record's bytes.
    let whole = whole.expect("the passing row's report");
    for (what, between, printed) in [
        ("the record it was made from", &[][..], (true, "Warm")),
        (
            "the changed record",
            &turned_down[..],
            (false, "check:reading"),
        ),
    ] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        laid(dir, between);
        let record = std::fs::read(dir.join(WRITES)).unwrap();
        let bound = Report {
            writes: Some(sha256_of(&record)),
            ..whole.clone()
        };
        state::publish(dir, READING, bound.filed().as_bytes()).unwrap();
        let (result, _) = checked_at(dir, instant, &passing_cell());
        assert_eq!(verdict(&result), printed, "the report beside {what}");
    }
}

/// The rows of the replay's rule, state by state, over records that state the regions their holds were
/// armed by: the delta region from unit 21 and the payload from unit 32. A hold is refused behind a
/// completed write that its state names ahead of it: an activation record's or a first root slot's
/// write of the state's shape; a root slot's write at the held start, or two at two starts, of the held
/// write's width; a payload write ahead of a held segment, at whatever start; a payload write that
/// starts below the one before it, ahead of a held header; and a unit of the delta region behind a
/// payload write, ahead of a held suffix block, at whatever start. Ahead of a kept suffix block that
/// unit refuses the hold behind a payload write with no terminal too: a driver took that write, so
/// the wrapper's hold had taken the unit. A hold of a write that lies elsewhere
/// than its state names its write under those regions is refused whatever stands ahead of it: a
/// segment or a header below the payload, and a suffix block below the delta region or past its end.
/// What keeps its answer: the other
/// root slot behind a first slot's write that was submitted twice, a segment behind writes of the
/// delta region, a header that is the first payload write below the one before it, and a suffix block
/// over a unit that a write ahead of the fill settled.
///
/// A hold that lands its write is replayed as the wrapper's hold ran, as a hold that keeps its write
/// is: the wrapper counts a write from its driver's acceptance of the submit, ahead of any
/// completion, and asks its hold at each submit and at the held write's own. So a header below a
/// fill with no terminal and a block behind one replay, and a header or a block behind a refused
/// fill or behind no payload write, and the other slot's write behind no first slot's, do not: the
/// wrapper's hold takes no such write. A completed payload write below a fill with no terminal is
/// one a header's hold had taken. And a refused write of one unit at the byte of its own length,
/// behind a first slot's write of three units with no terminal and a completed write of one unit
/// at byte 0, is none the other slot's hold had taken, since the first slot a driver took is three
/// units wide: the hold of the write of three units behind it replays. A replay that counted the
/// completed writes alone would find the first slot one unit wide, and refuse that record for the
/// refused write. A record of a hold that states no regions does
/// not replay, and neither does one whose line of them stands behind another line, names another
/// instant than its header, states an edge that is no unit's first byte or states the payload's edge
/// below the delta region's. Neither does one whose line of them states the delta region below the
/// first checkpoint slot, holds a fourth member or names no state. The delta region's first byte is read from the record: a unit behind a
/// payload write that one record's regions place in the delta region and another's in the checkpoint
/// slots refuses a later held suffix block under the first alone.
#[test]
fn the_replay_holds_a_hold_to_the_first_write_its_state_names_under_the_record_s_regions() {
    use crate::failover::records::ACTIVATION_UNIT;
    let not_first = "is not the first its state names";
    let regions = (21 * UNIT, 32 * UNIT);
    // The lines of a record whose lines `ahead` stand ahead of a hold of `instant` at `held`.
    let held = |instant: Instant, ahead: &[Value], (start, len): (u64, usize)| {
        let kept = instant.keeps();
        let status = (!kept).then(|| json!({ "kernel": len }));
        let hold = json!({ "held": {
            "instant": HELD.name(), "kept": kept, "start": start, "len": len, "status": status,
        } });
        let stated = |line: &&Value| line.get("write").is_some();
        let next = ahead.iter().filter(stated).count() as u64;
        let landing = (!kept).then(|| write(next, start, &vec![0x77; len]));
        let lines = ahead.iter().cloned().chain(landing).chain([hold]);
        lines.collect::<Vec<_>>()
    };
    // Why the record `stated` under the cases' instant does not replay under `instant`, or `None`.
    let refusal = |instant: Instant, stated: Vec<u8>| {
        let text = String::from_utf8(stated).unwrap();
        replay(text.replace(HELD.name(), instant.name()).as_bytes()).err()
    };
    let replays = |instant: Instant, ahead: &[Value], at: (u64, usize)| {
        let refused = refusal(instant, record_under(regions, &held(instant, ahead, at)));
        assert!(
            refused.as_ref().is_none_or(|why| why.contains(not_first)),
            "{refused:?}"
        );
        refused.is_none()
    };
    let (activation, one) = (ACTIVATION_UNIT, PIECE);
    // Two units at the byte of their own length: a root slot's shape, of another width than a unit.
    let wider = vec![write(1, 2 * UNIT, &pieces_of(2, 2)), completed(1, true)];
    let rows = [
        (
            "an activation record's write ahead of the held one",
            Instant::ActivationWrite,
            completed_at(0, activation),
            activation,
            false,
        ),
        (
            "a root slot's write ahead of the activation record's",
            Instant::ActivationWrite,
            completed_at(0, 0),
            activation,
            true,
        ),
        (
            "a root slot's write ahead of the first slot's",
            Instant::RootSlotWrite,
            completed_at(0, 0),
            1,
            false,
        ),
        (
            "the first slot's write twice, then the other slot's",
            Instant::RootSlotLanded,
            [completed_at(0, 0), completed_at(1, 0)].concat(),
            1,
            true,
        ),
        (
            "slot B's write, then slot A's",
            Instant::RootSlotLanded,
            completed_at(0, 1),
            0,
            true,
        ),
        (
            "both slots' writes ahead of the held one",
            Instant::RootSlotLanded,
            [completed_at(0, 0), completed_at(1, 1)].concat(),
            0,
            false,
        ),
        (
            "a root slot's write at the held start",
            Instant::RootSlotLanded,
            completed_at(0, 1),
            1,
            false,
        ),
        (
            "a root slot's write of another width between the two slots' writes",
            Instant::RootSlotLanded,
            [completed_at(0, 0), wider].concat(),
            1,
            true,
        ),
        (
            "a payload write past the held segment",
            Instant::SegmentWrite,
            completed_at(0, 56),
            52,
            false,
        ),
        (
            "a payload write below the held segment",
            Instant::SegmentLanded,
            completed_at(0, 36),
            52,
            false,
        ),
        (
            "a write at the payload's first unit, below the held segment",
            Instant::SegmentWrite,
            completed_at(0, 32),
            52,
            false,
        ),
        (
            "writes of the checkpoint slots and the delta region ahead of the held segment",
            Instant::SegmentLanded,
            [
                completed_at(0, 12),
                completed_at(1, 24),
                completed_at(2, 31),
            ]
            .concat(),
            52,
            true,
        ),
        (
            "a header that is the first payload write below the one before it",
            Instant::HeaderLanded,
            [completed_at(0, 36), completed_at(1, 40)].concat(),
            36,
            true,
        ),
        (
            "a descent of payload writes below the held header's start",
            Instant::HeaderLanded,
            [
                completed_at(0, 40),
                completed_at(1, 36),
                completed_at(2, 60),
            ]
            .concat(),
            52,
            false,
        ),
        (
            "a suffix block over a unit written ahead of the fill",
            Instant::SuffixLanded,
            [completed_at(0, 22), completed_at(1, 40)].concat(),
            22,
            true,
        ),
        (
            "a unit of the delta region behind the fill, at another start than the held one",
            Instant::SuffixWrite,
            [completed_at(0, 40), completed_at(1, 24)].concat(),
            22,
            false,
        ),
        (
            "a unit of the delta region behind a fill with no terminal, ahead of the kept block",
            Instant::SuffixWrite,
            [vec![write(0, 40 * UNIT, &piece(9))], completed_at(1, 24)].concat(),
            22,
            false,
        ),
        (
            "a held segment below the payload's first unit",
            Instant::SegmentWrite,
            completed_at(0, 12),
            31,
            false,
        ),
        (
            "a held header below the payload's first unit",
            Instant::HeaderLanded,
            [completed_at(0, 36), completed_at(1, 40)].concat(),
            31,
            false,
        ),
        (
            "a held suffix block below the delta region's first unit",
            Instant::SuffixWrite,
            completed_at(0, 40),
            20,
            false,
        ),
        (
            "a held suffix block at the payload's first unit",
            Instant::SuffixLanded,
            completed_at(0, 40),
            32,
            false,
        ),
    ];
    for (what, instant, ahead, unit, replayed) in rows {
        let at = (unit * UNIT, one);
        assert_eq!(replays(instant, &ahead, at), replayed, "{what}");
    }
    // A hold that lands its write, asked as the wrapper's hold ran: of each write ahead at its
    // submit, with each write a driver took counted from that submit, and of its own write.
    let flying = |number: u64, unit: u64| vec![write(number, unit * UNIT, &piece(9))];
    let turned_down =
        |number: u64, unit: u64| vec![write(number, unit * UNIT, &piece(4)), refused(number)];
    let completed_ahead = "a write stated ahead of it, with its completion, is one the state names";
    let not_taken = "a hold that lands its write takes no such write";
    // A first slot's write of three units with no terminal, a completed write of one unit at its
    // start, and a refused write of one unit at the byte of its own length.
    let wide_first = [
        vec![write(0, 0, &pieces_of(1, 3))],
        completed_at(1, 0),
        turned_down(2, 1),
    ]
    .concat();
    let landed = [
        (
            "a header below a fill with no terminal",
            Instant::HeaderLanded,
            flying(0, 40),
            (36 * UNIT, one),
            None,
        ),
        (
            "a header below a refused fill",
            Instant::HeaderLanded,
            turned_down(0, 40),
            (36 * UNIT, one),
            Some(not_taken),
        ),
        (
            "a header behind no payload write",
            Instant::HeaderLanded,
            Vec::new(),
            (36 * UNIT, one),
            Some(not_taken),
        ),
        (
            "a completed payload write below a fill with no terminal, ahead of the header",
            Instant::HeaderLanded,
            [completed_at(0, 40), flying(1, 50), completed_at(2, 44)].concat(),
            (36 * UNIT, one),
            Some(completed_ahead),
        ),
        (
            "a block behind a fill with no terminal",
            Instant::SuffixLanded,
            flying(0, 40),
            (22 * UNIT, one),
            None,
        ),
        (
            "a block behind no payload write",
            Instant::SuffixLanded,
            Vec::new(),
            (22 * UNIT, one),
            Some(not_taken),
        ),
        (
            "the other slot's write behind no first slot's",
            Instant::RootSlotLanded,
            Vec::new(),
            (UNIT, one),
            Some(not_taken),
        ),
        (
            "a refused slot's write of another width than the first slot's, which has no terminal",
            Instant::RootSlotLanded,
            wide_first,
            (3 * UNIT, 3 * one),
            None,
        ),
    ];
    for (what, instant, ahead, at, reason) in landed {
        let refused = refusal(instant, record_under(regions, &held(instant, &ahead, at)));
        match reason {
            None => assert_eq!(refused, None, "{what}"),
            Some(reason) => {
                let why = refused.unwrap_or_default();
                let named = why.contains(not_first) && why.contains(reason);
                assert!(named, "{what}: {why}");
            }
        }
    }
    // The line of the regions itself. A record of a hold with none does not replay; with it, the same
    // record does. Neither does a record whose line stands behind its attach's line, names another
    // instant than its header, or states an edge that is no unit's first byte.
    let lines = held(HELD, &completed_at(0, 0), (52 * UNIT, one));
    let why = |stated: Vec<u8>| refusal(HELD, stated).unwrap_or_default();
    assert_eq!(why(record_under(regions, &lines)), "", "the regions' line");
    let none = why(record(&lines));
    assert!(none.contains("no line of the regions"), "{none}");
    let behind = [&[armed(regions, false)][..], &lines].concat();
    let misplaced = why(record(&behind));
    assert!(misplaced.contains("line 3"), "{misplaced}");
    let other = json!({ "armed": {
        "instant": Instant::HeaderWrite.name(), "delta": regions.0, "payload": regions.1,
    } });
    let text = String::from_utf8(record(&lines)).unwrap();
    let (head, rest) = text.split_once('\n').unwrap();
    let another = why(format!("{head}\n{other}\n{rest}").into_bytes());
    assert!(
        another.contains("line 2") && another.contains("another instant"),
        "{another}"
    );
    let off = why(record_under((regions.0 + 1, regions.1), &lines));
    assert!(
        off.contains("line 2") && off.contains("is no line of the record"),
        "{off}"
    );
    // The line's other refusals of form, each of a line that is whole but for the one thing.
    let stating = |line: &Value| {
        let text = String::from_utf8(record(&lines)).unwrap();
        let (head, rest) = text.split_once('\n').unwrap();
        why(format!("{head}\n{line}\n{rest}").into_bytes())
    };
    let (mut fourth, mut nameless) = (armed(regions, false), armed(regions, false));
    fourth["armed"]["more"] = json!(0);
    nameless["armed"]["instant"] = json!("no-state");
    let below = (FIRST_SLOT_UNIT - 1) * UNIT;
    let formless = [
        (
            "a payload's edge off a unit",
            why(record_under((regions.0, regions.1 + 1), &lines)),
        ),
        (
            "a delta region below the first checkpoint slot",
            why(record_under((below, regions.1), &lines)),
        ),
        ("a fourth member", stating(&fourth)),
        ("an instant of no name", stating(&nameless)),
    ];
    for (what, refused) in formless {
        let no_line = refused.contains("is no line of the record");
        assert!(refused.contains("line 2") && no_line, "{what}: {refused}");
    }
    // Two edges of units' first bytes, the payload's below the delta region's: regions of no layout.
    let inverted = why(record_under((regions.1, regions.0), &lines));
    assert!(
        inverted.contains("line 2") && inverted.contains("is no line of the record"),
        "{inverted}"
    );
    // The delta region is the record's own. A unit at 22 behind a payload write is a suffix block's
    // where the record states the delta region from unit 21, and the hold of a later block is none.
    // Where the record states it from unit 25, that unit is a checkpoint slot's, and the held block
    // behind it is the first its state names.
    let (suffix, block) = (Instant::SuffixWrite, (26 * UNIT, one));
    let below = held(
        suffix,
        &[completed_at(0, 40), completed_at(1, 22)].concat(),
        block,
    );
    let from = |delta: u64| refusal(suffix, record_under((delta * UNIT, regions.1), &below));
    let named = from(21).unwrap_or_default();
    assert!(named.contains(not_first), "from unit 21: {named}");
    assert_eq!(from(25), None, "the delta region from unit 25");
}

/// How the publish of a case's trip record ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Published {
    /// Each step passes, and the mark of the pending publish comes away.
    Confirmed,
    /// The trip record's directory sync fails behind its rename, and so does each step that would take
    /// the record away: the cut, over an entry that gained a second name, and the name's unlink.
    Stranded,
    /// The wrapper goes no further behind the trip record's rename, as an owner whose process ends
    /// between that rename and the publish's return.
    Cut,
}

/// A trip record is a hold's only where its publish is confirmed. The first tenure of a cycle under
/// `segment-write` runs through the wrapper over the simulated disk: a write of the delta region
/// completes, and the tenure's first payload write is held and kept. Where the trip record's publish
/// returns, the mark of the pending publish is gone, the cycle's second start and its owner are
/// admitted, the reading states the held unit and the check passes. Where the publish fails behind its
/// rename and neither the cut nor the removal takes the record away, and where the wrapper goes no
/// further behind the rename, the whole trip record stands beside the mark: on tenure records and a
/// medium that are otherwise those of the passing cycle, and with no look at an error stream, the start
/// and the owner are refused, the reading states no unit and its reason, and the check reads
/// `check:reading`. It reads so beside a report that matches the trip record as well: with the mark
/// set aside the same directory passes, and with the mark back the check refuses the report that
/// reading left.
#[test]
fn a_trip_record_beside_the_mark_of_a_pending_publish_is_refused_by_each_of_its_readers() {
    use super::hold::{PENDING, pending};
    let eio = Scripted::Errno(libc::EIO);
    let (sync, pass) = (RecordStep::DirectorySync, Scripted::Pass);
    let lent = [piece(0xa1), piece(0xf1)];
    let arena = arena_with(4, lent.len() as u32);
    let buffers: Vec<_> = (lent.iter())
        .map(|bytes| {
            let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            buffer.bytes_mut()[..PIECE].copy_from_slice(bytes);
            buffer
        })
        .collect();
    for ended in [Published::Confirmed, Published::Stranded, Published::Cut] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        tenured(dir, 1);
        let mut writes = Writes::begin(dir, &header(1)).unwrap();
        let (disk, control) = attached(config_for(29));
        let (device, parks) = (control.clone(), Rc::new(Cell::new(0_u32)));
        let parked = Rc::clone(&parks);
        let park = Box::new(move || parked.set(parked.get() + 1));
        let hold = writes.arm(&DELTA_AT_21, park).expect("a hold");
        hold.turn = Box::new(move || device.tick(64));
        assert!(writes.regioned(), "the line of the hold's regions");
        let mut held = hold::HoldAt::new(disk, Rc::new(RefCell::new(writes)));
        let submit = |held: &mut hold::HoldAt<_>, number: usize, unit: u64| {
            let token = CommandToken::from_raw(number as u64 + 1);
            let range = DeviceRange::new(unit * UNIT, UNIT as u32).unwrap();
            let memory = buffers[number].range(UNIT as u32).unwrap();
            // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop the row proves.
            unsafe { held.submit_write(token, range, memory) }
        };
        assert_eq!(submit(&mut held, 0, 21), Ok(()), "{ended:?}");
        control.tick(64);
        let mut done = Vec::with_capacity(4);
        held.pick_completions(&mut CompletionSink::new(&mut done, 4));
        assert_eq!(done.len(), 1, "{ended:?}: the first write's completion");
        // The script stands behind the first write, so its steps are the hold's publish: behind the
        // mark's install, whose directory sync passes, the trip record's own directory sync is the
        // first behind its rename.
        let (entry, other) = (dir.join(TRIP), dir.join("kept-by-another-name"));
        let outcomes = match ended {
            Published::Stranded => vec![(sync, pass), (sync, eio), (RecordStep::Unlink, eio)],
            Published::Confirmed | Published::Cut => Vec::new(),
        };
        let mut renamed = false;
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(move |step| {
                let behind = step == sync && std::mem::take(&mut renamed);
                renamed |= step == RecordStep::Rename;
                match ended {
                    Published::Stranded if behind => std::fs::hard_link(&entry, &other).unwrap(),
                    Published::Cut if behind => std::panic::panic_any("the owner ends here"),
                    _ => {}
                }
            }),
        }));
        let kept =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| submit(&mut held, 1, 32)));
        let reached = SCRIPT.take().expect("the script this row set").reached;
        let renamed = reached.contains(&(RecordStep::Rename, None));
        assert!(renamed, "premise: the trip record's rename: {reached:?}");
        let confirmed = ended == Published::Confirmed;
        assert_eq!(kept.is_err(), ended == Published::Cut, "{ended:?}");
        assert_eq!(parks.get(), u32::from(confirmed), "{ended:?}: the park");
        assert_eq!(pending(dir), Ok(!confirmed), "{ended:?}: the mark");
        let whole = std::fs::read_to_string(dir.join(TRIP)).unwrap();
        assert!(Trip::parse(&whole).is_some(), "{ended:?}: the trip record");
        control.set_quiesce(QuiesceMode::Reset);
        assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
        let medium = control.shared_media().borrow().clone();
        started(dir, 2);
        // The readers of the trip record, each fresh: the start's and the owner's admission, the
        // reading of the start 2 and the check.
        let var = words(dir, None);
        let admissions = || {
            let start = super::commands::arms(&var, dir, (RUN, CYCLE));
            (start, admitted(&var, &base(dir), 2))
        };
        let read = || {
            let stored = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
            taken(dir, &start(2), Road::Kernel, stored).unwrap()
        };
        let check = || {
            let (result, _) = checked(dir, None, &passing_cell());
            let (ok, code) = verdict(&result);
            (ok, code.to_owned())
        };
        let (later, passed) = (Ok(Armed::Later(HELD, 1)), (true, "Warm".to_owned()));
        if confirmed {
            let unit = read().held.expect("the held unit");
            assert_eq!((unit.whole, unit.same), ("old", false));
            assert_eq!(admissions(), (later.clone(), later), "a confirmed publish");
            assert_eq!(check(), passed, "a confirmed publish");
            continue;
        }
        let refused = |admission: Result<Armed, String>| {
            let why = admission.expect_err("a trip record beside the mark");
            why.contains(PENDING) && why.ends_with(super::instant::WORDS)
        };
        let (start, owner) = admissions();
        assert!(
            refused(start) && refused(owner),
            "{ended:?}: the admissions"
        );
        let unread = (false, UNREAD.to_owned());
        let report = read();
        let why = report.observed.unread.clone().unwrap_or_default();
        assert!(
            report.held.is_none() && why.contains(PENDING),
            "{ended:?}: {why}"
        );
        assert_eq!(
            report.observed.failed, None,
            "{ended:?}: the completed write reads whole"
        );
        assert_eq!(
            check(),
            unread,
            "{ended:?}: beside the report of that reading"
        );
        // With the mark set aside the directory is a passing cycle's, and its reading leaves a report
        // that matches the trip record. With the mark back, the check refuses that report.
        let aside = dir.join("the-mark-set-aside");
        std::fs::rename(dir.join(PENDING), &aside).unwrap();
        let unit = read().held.expect("the held unit");
        assert_eq!((unit.whole, unit.same), ("old", false), "{ended:?}");
        assert_eq!(admissions(), (later.clone(), later), "{ended:?}: no mark");
        assert_eq!(check(), passed, "{ended:?}: no mark");
        std::fs::rename(&aside, dir.join(PENDING)).unwrap();
        assert_eq!(check(), unread, "{ended:?}: beside a matching report");
        let (start, owner) = admissions();
        assert!(
            refused(start) && refused(owner),
            "{ended:?}: the mark again"
        );
    }
}

/// One write of a tenure that a case drives through the wrapper over the simulated disk: the bytes it
/// lends at the byte `at`, the fault the device answers it with, and whether the device keeps the write
/// back until every write of the script was submitted.
struct Lent {
    at: u64,
    bytes: Vec<u8>,
    fault: Option<DeviceFault>,
    kept_back: bool,
}

impl Lent {
    /// A write of `bytes` at `at` that the device takes and answers at once.
    fn at(at: u64, bytes: &[u8]) -> Self {
        Self {
            at,
            bytes: bytes.to_vec(),
            fault: None,
            kept_back: false,
        }
    }
}

/// What a scripted tenure under a landed state left, and what the cycle's second start and its check
/// read of it ([`landed_behind`]).
struct LandedTenure {
    /// The lines of the writes record behind its header.
    lines: Vec<Value>,
    /// The count of completions the wrapper handed on behind each write, and behind the script's end.
    handed: Vec<usize>,
    trip: Trip,
    /// The medium behind the driver's stop.
    medium: Vec<u8>,
    report: Report,
    /// The check's `ok` and reason code, and the verdict of the report over the check's own replay.
    printed: (bool, String),
    fact: Option<&'static str>,
    /// `scratch` holds state records for the tenure, the second start, and the check.
    scratch: Scratch,
}

/// The layout of the cases that drive a tenure under a suffix's state: the delta region begins at unit 21
/// and the payload at unit 32.
const DELTA_AT_21: Layout = Layout {
    units: 32,
    slots: 3,
    slot_units: 4,
    entries: 1,
};

/// `landed_behind` runs the first tenure of a cycle under `instant`, a landed state, through the wrapper
/// over the simulated disk, its hold armed by [`DELTA_AT_21`] ([`landed_under`]).
fn landed_behind(
    instant: Instant,
    script: &[Lent],
    lose: Option<(usize, u64, &[u8])>,
) -> LandedTenure {
    landed_under(&DELTA_AT_21, instant, script, lose)
}

/// `landed_under` runs the first tenure of a cycle under `instant`, a landed state, through the wrapper
/// over the simulated disk, with its hold armed by `layout` and the record stating that hold's regions:
/// it submits the writes of `script` in their order, each under a token and from
/// a buffer of its own, and has the device answer each and the wrapper pick behind it. A write the
/// script keeps back stays with the device until the last write was submitted, so a later write's
/// completion is stated ahead of its own. Ahead of the write numbered `lose.0` the medium is given
/// `lose.2` at the byte `lose.1`, as a device that lost what a completed write left there; under the
/// number behind the script's last write the medium is given them behind the driver's stop, as a unit
/// that the cycle's end left torn. Behind the
/// driver's stop the cycle's second start reads the medium and the check judges the reading.
fn landed_under(
    layout: &Layout,
    instant: Instant,
    script: &[Lent],
    lose: Option<(usize, u64, &[u8])>,
) -> LandedTenure {
    let arena = arena_with(4, script.len() as u32);
    let buffers: Vec<_> = (script.iter())
        .map(|lent| {
            let mut buffer = arena.acquire(PoolKind::ReceiveWrite).unwrap();
            buffer.bytes_mut()[..lent.bytes.len()].copy_from_slice(&lent.bytes);
            buffer
        })
        .collect();
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    let begun = Header {
        instant,
        ..header(1)
    };
    let mut writes = Writes::begin(dir, &begun).unwrap();
    let (disk, control) = attached(config_for(29));
    let device = control.clone();
    let hold = writes.arm(layout, Box::new(|| {})).expect("a hold");
    hold.turn = Box::new(move || device.tick(64));
    assert!(writes.regioned(), "the line of the hold's regions");
    let mut held = hold::HoldAt::new(disk, Rc::new(RefCell::new(writes)));
    let media = control.shared_media();
    let picked = |held: &mut hold::HoldAt<_>| {
        control.tick(64);
        let mut done = Vec::with_capacity(4);
        held.pick_completions(&mut CompletionSink::new(&mut done, 4));
        done.len()
    };
    let (mut handed, mut back) = (Vec::new(), Vec::new());
    for (number, (lent, buffer)) in script.iter().zip(&buffers).enumerate() {
        if let Some((_, at, bytes)) = lose.filter(|(ahead, ..)| *ahead == number) {
            media.borrow_mut()[at as usize..][..bytes.len()].copy_from_slice(bytes);
        }
        let token = CommandToken::from_raw(number as u64 + 1);
        let len = lent.bytes.len() as u32;
        let range = DeviceRange::new(lent.at, len).unwrap();
        let memory = buffer.range(len).unwrap();
        // SAFETY: the simulated device reaches a buffer only on this thread inside driver and control calls, each write has a buffer of its own, and the buffers, declared ahead of the driver, stand until the stop this function proves.
        let submitted = unsafe { held.submit_write(token, range, memory) };
        assert_eq!(submitted, Ok(()), "write {number}");
        if let Some(fault) = lent.fault {
            control.fault(token, fault);
        }
        if lent.kept_back {
            control.hold(token);
            back.push(token);
        }
        handed.push(picked(&mut held));
    }
    for token in back {
        control.release(token);
    }
    handed.push(picked(&mut held));
    let trip = Trip::standing(dir)
        .unwrap()
        .expect("the hold's trip record");
    control.set_quiesce(QuiesceMode::Reset);
    assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
    if let Some((_, at, bytes)) = lose.filter(|(ahead, ..)| *ahead == script.len()) {
        media.borrow_mut()[at as usize..][..bytes.len()].copy_from_slice(bytes);
    }
    let medium = media.borrow().clone();
    started(dir, 2);
    let stored = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
    let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
    let (result, _) = checked_at(dir, instant, &passing_cell());
    let (ok, code) = verdict(&result);
    let record = std::fs::read_to_string(dir.join(WRITES)).unwrap();
    let lines = record.lines().skip(1).map(serde_json::from_str);
    LandedTenure {
        lines: lines.collect::<Result<_, _>>().unwrap(),
        handed,
        trip,
        fact: fact_of(dir, &report),
        printed: (ok, code.to_owned()),
        report,
        medium,
        scratch,
    }
}

/// The read at a landed hold is held to the writes the record states ahead of the held write. A tenure
/// under `suffix-landed` writes, through the wrapper over the simulated disk, the delta region's first
/// unit, a payload unit and the delta region's first unit again: the first two complete, and the third
/// is held, lands and has its completion withheld. The medium then reads back as the held write's bytes
/// there, so the unit reads whole as its hold requires and each piece of the plan reads as an image the
/// record admits. Where the medium held the first write's bytes at the hold, the trip record's old image
/// is that write's and the check passes. Where the medium lost them between that write's completion and
/// the hold, the trip record states the other bytes the wrapper's read gave: the reading states the
/// first write's piece as failed, and the check reads `check:completed-write`.
#[test]
fn a_completed_write_lost_ahead_of_a_landed_hold_reads_check_completed_write_behind_the_landing() {
    let (suffix, fill) = (21 * UNIT, 32 * UNIT);
    let (lent, other) = ([piece(0xa1), piece(0xf1), piece(0xb2)], piece(0xc3));
    let script = [suffix, fill, suffix];
    let script: Vec<Lent> = (script.iter().zip(&lent))
        .map(|(at, bytes)| Lent::at(*at, bytes))
        .collect();
    for lost in [true, false] {
        // The medium loses the first write's bytes behind its completion and ahead of the hold.
        let lose = lost.then_some((2, suffix, &other[..]));
        let landed = landed_behind(Instant::SuffixLanded, &script, lose);
        assert_eq!(landed.handed, [1, 1, 0, 0], "lost: {lost}");
        let stood = if lost { &other } else { &lent[0] };
        let old = [sha256_of(stood)];
        assert_eq!(landed.trip.old, old, "what the read at the hold gave");
        let new = [sha256_of(&lent[2])];
        assert_eq!(landed.trip.new, new, "the held write's bytes");
        let place = suffix as usize..suffix as usize + PIECE;
        assert_eq!(landed.medium[place], lent[2][..], "the held write landed");
        let report = &landed.report;
        let unit = report.held.clone().expect("the held unit");
        assert_eq!((unit.whole, unit.same), ("new", false), "lost: {lost}");
        let read = (report.observed.read, report.observed.unread.clone());
        assert_eq!(read, (report.settled, None), "each piece of the plan read");
        let printed = if lost {
            (false, UNSTORED)
        } else {
            (true, "Warm")
        };
        let (ok, code) = &landed.printed;
        assert_eq!((*ok, code.as_str()), printed, "lost: {lost}");
        assert_eq!(landed.fact, lost.then_some(UNSTORED));
        let failed = lost.then_some(Failed {
            write: 0,
            start: suffix,
            len: PIECE as u32,
            given: PIECE as u32,
        });
        assert_eq!(report.observed.failed, failed, "lost: {lost}");
    }
}

/// A completed write shorter than the held piece is held to the read at the hold at its own length. A
/// tenure under `suffix-landed` completes a write of 512 bytes at the delta region's first unit and a
/// payload write, and then a write of the whole unit there is held and lands. The trip record states,
/// beside the unit's old image, the digest of the unit's first bytes at each multiple of 512 below its
/// length, as the read at the hold gave them. Where the medium lost the first sector between the first
/// write's completion and the hold, the reading states that write's piece of 512 bytes as failed and
/// the check reads `check:completed-write`, though the unit reads whole as the held write's; where the
/// medium held it, the check passes. The record the wrapper published states form 2, and that record
/// with its form alone changed to 1 is no trip record. The same hold stated as a line of form 1, which
/// holds no such
/// digests, is no trip record: its parse, a start, the reading and the check refuse it.
#[test]
fn a_shorter_completed_write_lost_ahead_of_a_landed_hold_reads_check_completed_write_at_its_length()
{
    let (suffix, fill) = (21 * UNIT, 32 * UNIT);
    let (sector, other) = (piece(0xa1)[..512].to_vec(), piece(0xc3)[..512].to_vec());
    let (payload, last) = (piece(0xf1), piece(0xb2));
    let script = [
        Lent::at(suffix, &sector),
        Lent::at(fill, &payload),
        Lent::at(suffix, &last),
    ];
    for lost in [true, false] {
        let lose = lost.then_some((2, suffix, &other[..]));
        let tenure = landed_behind(Instant::SuffixLanded, &script, lose);
        assert_eq!(tenure.handed, [1, 1, 0, 0], "lost: {lost}");
        let new = [sha256_of(&last)];
        assert_eq!(tenure.trip.new, new, "the held write's bytes");
        let stood = if lost { &other } else { &sector };
        let shortest = hold::Prefix {
            offset: 0,
            len: 512,
            sha256: sha256_of(stood),
        };
        let prefixes = &tenure.trip.prefixes;
        assert_eq!(prefixes.len(), 7, "one piece of 4,096 bytes");
        assert_eq!(prefixes[0], shortest, "the read at the hold, at 512 bytes");
        let place = suffix as usize..suffix as usize + PIECE;
        assert_eq!(tenure.medium[place], last[..], "the held write landed");
        let report = &tenure.report;
        let unit = report.held.clone().expect("the held unit");
        assert_eq!((unit.whole, unit.same), ("new", false), "lost: {lost}");
        let read = (report.observed.read, report.observed.unread.clone());
        assert_eq!(read, (report.settled, None), "each piece of the plan read");
        let (ok, code) = &tenure.printed;
        let gave = (
            report.observed.failed.clone(),
            (*ok, code.as_str()),
            tenure.fact,
        );
        let failed = Failed {
            write: 0,
            start: suffix,
            len: 512,
            given: 512,
        };
        let due = if lost {
            (Some(failed), (false, UNSTORED), Some(UNSTORED))
        } else {
            (None, (true, "Warm"), None)
        };
        assert_eq!(gave, due, "lost: {lost}");
        if lost {
            continue;
        }
        let (dir, landed) = (tenure.scratch.path(), Instant::SuffixLanded);
        // The record the wrapper published states form 2 by its figure, and the same record with
        // the form alone changed is none.
        let published = std::fs::read_to_string(dir.join(TRIP)).unwrap();
        assert!(Trip::parse(&published).is_some(), "premise: {published}");
        let mut stated: Value = serde_json::from_str(published.trim_end()).unwrap();
        assert_eq!(stated["form"], json!(2), "the published record's form");
        stated["form"] = json!(1);
        let whole = format!("{stated}\n");
        assert_eq!(Trip::parse(&whole), None, "form 1 and whole otherwise");
        let members = stated.as_object_mut().expect("the trip record's members");
        assert!(members.remove("prefixes").is_some(), "premise");
        let first = format!("{stated}\n");
        assert_eq!(Trip::parse(&first), None, "a line of form 1");
        std::fs::write(dir.join(TRIP), &first).unwrap();
        assert_eq!(fact_of(dir, report), Some(UNREAD), "form 1");
        let (result, _) = checked_at(dir, landed, &passing_cell());
        assert_eq!(verdict(&result), (false, UNREAD), "form 1: the check");
        let armed = hold::armed(Some(landed), dir, (RUN, CYCLE));
        assert!(armed.is_err(), "form 1: a start: {armed:?}");
        let stored = |settled: &[Judged]| observed(&mut Stored::of(&tenure.medium), settled);
        let unmade = taken(dir, &start(2), Road::Kernel, stored).unwrap();
        let why = unmade.observed.unread.clone().unwrap_or_default();
        let refused = why.contains("is no record of a hold");
        assert!(unmade.held.is_none() && refused, "form 1: a reading: {why}");
        let (result, _) = checked_at(dir, landed, &passing_cell());
        assert_eq!(verdict(&result), (false, UNREAD), "form 1: its check");
    }
}

/// A qualified write lands whole or not at all, so one that states the image a completed write left
/// leaves that image whether it landed or not, and the read at a landed hold is still held to it. A
/// tenure under `suffix-landed` writes the delta region's first unit, which completes, and the same
/// bytes there again in a write the profile qualifies and the device fails, then a payload unit, and
/// then the unit again with other bytes, which is held and lands. Where the medium lost the completed
/// write's bytes ahead of the hold, the reading states that write's piece as failed and the check reads
/// `check:completed-write`, though the unit reads whole as the held write's; where the medium held them,
/// the check passes. A record's replay keeps the image under a rewrite with no terminal as well, and
/// keeps none under a rewrite that states other bytes. A write with no terminal lies under a landed
/// hold only where a second driver made the hold, behind a stop of the first that let go of the
/// write: the records of those rows state a second attach behind that write, whose driver passes the
/// later writes on.
#[test]
fn a_failed_qualified_rewrite_of_the_settled_image_leaves_the_read_at_a_landed_hold_held_to_it() {
    let (suffix, fill) = (21 * UNIT, 32 * UNIT);
    let (first, payload, last) = (piece(0xa1), piece(0xf1), piece(0xb2));
    let other = piece(0xc3);
    let failed = DeviceFault::Status(DeviceStatus::Kernel(-5));
    let script = [
        Lent::at(suffix, &first),
        Lent {
            fault: Some(failed),
            ..Lent::at(suffix, &first)
        },
        Lent::at(fill, &payload),
        Lent::at(suffix, &last),
    ];
    for lost in [true, false] {
        let lose = lost.then_some((3, suffix, &other[..]));
        let landed = landed_behind(Instant::SuffixLanded, &script, lose);
        assert_eq!(landed.handed, [1, 1, 1, 0, 0], "lost: {lost}");
        let lines = &landed.lines;
        let rewrite = lines.iter().find(|line| line["write"] == json!(1));
        let rewrite = rewrite.expect("the rewrite's line");
        assert_eq!(rewrite["qualified"], json!(true), "premise: {rewrite}");
        let failure = lines.iter().find(|line| line["completed"] == json!(1));
        let failure = failure.expect("the line of the rewrite's completion");
        assert_eq!(failure["ok"], json!(false), "premise: {failure}");
        let stood = if lost { &other } else { &first };
        let old = [sha256_of(stood)];
        assert_eq!(landed.trip.old, old, "what the read at the hold gave");
        let place = suffix as usize..suffix as usize + PIECE;
        assert_eq!(landed.medium[place], last[..], "the held write landed");
        let report = &landed.report;
        let unit = report.held.clone().expect("the held unit");
        assert_eq!((unit.whole, unit.same), ("new", false), "lost: {lost}");
        let failed = lost.then_some(Failed {
            write: 0,
            start: suffix,
            len: PIECE as u32,
            given: PIECE as u32,
        });
        assert_eq!(report.observed.failed, failed, "lost: {lost}");
        let printed = if lost {
            (false, UNSTORED)
        } else {
            (true, "Warm")
        };
        let (ok, code) = &landed.printed;
        assert_eq!((*ok, code.as_str()), printed, "lost: {lost}");
        assert_eq!(landed.fact, lost.then_some(UNSTORED), "lost: {lost}");
    }
    // The replay alone, over a landed hold of the delta region's unit at `FILL` behind a completed write
    // of it and a payload write: what the writes ahead of the held write leave there as one image. The
    // lines of `between` stand ahead of the payload write, and the driver of the attach numbered `by`
    // passes that write and the held one on.
    let (at, far, old) = (FILL, FILL + 64 * UNIT, piece(5));
    let stood = |between: &[Value], by: u64| {
        let ahead = [write(0, at, &old), completed(0, true)];
        let stated = |line: &&Value| line.get("write").is_some();
        let next = 1 + between.iter().filter(stated).count() as u64;
        let held = json!({ "held": {
            "instant": HELD.name(), "kept": false, "start": at, "len": PIECE,
            "status": { "kernel": PIECE },
        } });
        let passed = |number: u64, start: u64, bytes: &[u8]| {
            let mut line = write(number, start, bytes);
            line["attach"] = json!(by);
            line
        };
        let behind = [
            passed(next, far, &piece(9)),
            completed(next, true),
            passed(next + 1, at, &piece(7)),
            held,
        ];
        let stated = record_under((at, far), &[&ahead[..], between, &behind].concat());
        let text = String::from_utf8(stated).unwrap();
        let landed = text.replace(HELD.name(), Instant::SuffixLanded.name());
        let stood = replay(landed.as_bytes()).unwrap().stood;
        let digest = |image: Beneath| match image {
            Beneath::Image(image) => Some(image.sha256),
            _ => None,
        };
        stood.into_iter().map(digest).collect::<Vec<_>>()
    };
    let kept = vec![Some(sha256_of(&old))];
    assert_eq!(stood(&[], 0), kept, "no later write");
    let again = write(1, at, &old);
    assert_eq!(again["qualified"], json!(true), "premise: {again}");
    let failed = [again.clone(), completed(1, false)];
    assert_eq!(stood(&failed, 0), kept, "a failed rewrite");
    let unanswered = [again.clone(), attach_at(1)];
    assert_eq!(stood(&unanswered, 1), kept, "a rewrite with no terminal");
    let another = [write(1, at, &piece(6)), completed(1, false)];
    assert_eq!(stood(&another, 0), [None], "a failed write of other bytes");
    // A write of three pieces is none the attach's profile qualifies: with no terminal it may have left
    // any bytes, also where its piece there states the settled image.
    let wide = write(1, at, &[old.clone(), piece(1), piece(2)].concat());
    assert_eq!(wide["qualified"], json!(false), "premise: {wide}");
    let let_go = [wide, attach_at(1)];
    assert_eq!(stood(&let_go, 1), [None], "a write that is not qualified");
}

/// The read at a landed hold is held to what the writes ahead of the held write left at the held
/// pieces, whatever those writes left elsewhere. A tenure under `suffix-landed` writes the delta
/// region's first unit, which completes, and at another unit of that region a whole unit and then its
/// first 512 bytes, which leaves that unit's remaining bytes under no digest: the writes ahead of the
/// held write settle no plan. Behind a payload write the first unit's next write is held and lands, and
/// while the device keeps it back a whole write settles the other unit again, so the record replays.
/// Where the medium lost the first write's bytes ahead of the hold, the reading states that write's
/// piece as failed and the check reads `check:completed-write`; where it held them, the check passes.
/// Both units read back as their last writes left them.
#[test]
fn a_fault_elsewhere_that_a_later_write_repairs_leaves_the_read_at_a_landed_hold_held_to_its_piece()
{
    let landed = Instant::SuffixLanded;
    let (suffix, beside, fill) = (21 * UNIT, 23 * UNIT, 32 * UNIT);
    let (first, last, other) = (piece(0xa1), piece(0xb2), piece(0xc3));
    let (whole, repair) = (piece(0xd4), piece(0xe5));
    let script = [
        Lent::at(suffix, &first),
        Lent::at(beside, &whole),
        Lent::at(beside, &piece(0x66)[..512]),
        Lent::at(fill, &piece(0xf1)),
        Lent {
            kept_back: true,
            ..Lent::at(suffix, &last)
        },
        Lent::at(beside, &repair),
    ];
    for lost in [true, false] {
        let lose = lost.then_some((4, suffix, &other[..]));
        let tenure = landed_behind(landed, &script, lose);
        assert_eq!(tenure.handed, [1, 1, 1, 1, 0, 1, 0], "lost: {lost}");
        // The lines ahead of the held write's, replayed alone, settle no plan.
        let begun = Header {
            instant: landed,
            ..header(1)
        };
        let held = |line: &Value| line["write"] == json!(4);
        let held = tenure.lines.iter().position(held).expect("the held write");
        let ahead = tenure.lines[..held].iter();
        let ahead: String = ahead.map(|line| format!("{line}\n")).collect();
        let unsettled = replay(format!("{}{ahead}", begun.line()).as_bytes()).err();
        let unsettled = unsettled.unwrap_or_default();
        let part = unsettled.contains("a shorter piece over a settled one");
        assert!(part, "premise: {unsettled}");
        let stood = if lost { &other } else { &first };
        let old = [sha256_of(stood)];
        assert_eq!(tenure.trip.old, old, "what the read at the hold gave");
        let unit = |at: u64| &tenure.medium[at as usize..][..PIECE];
        assert_eq!(unit(suffix), &last[..], "the held write landed");
        assert_eq!(unit(beside), &repair[..], "the repair landed");
        let report = &tenure.report;
        let read = (report.observed.read, report.observed.unread.clone());
        assert_eq!(read, (report.settled, None), "the whole record replays");
        let held = report.held.clone().expect("the held unit");
        assert_eq!((held.whole, held.same), ("new", false), "lost: {lost}");
        let failed = lost.then_some(Failed {
            write: 0,
            start: suffix,
            len: PIECE as u32,
            given: PIECE as u32,
        });
        assert_eq!(report.observed.failed, failed, "lost: {lost}");
        let printed = if lost {
            (false, UNSTORED)
        } else {
            (true, "Warm")
        };
        let (ok, code) = &tenure.printed;
        assert_eq!((*ok, code.as_str()), printed, "lost: {lost}");
        assert_eq!(tenure.fact, lost.then_some(UNSTORED), "lost: {lost}");
    }
}

/// A token submitted again over a write whose submit unwound latches the record, so no check passes
/// behind it. A tenure under `segment-landed` completes a write of the delta region's unit 21, passes
/// its first payload write on as the held one, and then submits unit 21 again with the bytes the unit
/// held ahead of the tenure, in a write whose submit unwinds in the driver: its line stays with no
/// terminal, since the driver may hold it. Where that write's token is then submitted again, for a read
/// elsewhere, the record latches: the read is refused ahead of the device, the held write's completion
/// leaves no hold's line and no trip record, and the check reads `check:held-unit`, also over a medium
/// that lost the completed write and holds the unit's earlier bytes, which the record still admits as
/// the unwound write's. Where the token stays free, the hold stands and the check passes with the
/// completed write's bytes in the unit.
#[test]
fn a_token_reused_over_a_write_whose_submit_unwound_latches_the_record_and_passes_no_check() {
    let landed = Instant::SegmentLanded;
    let (delta, payload, elsewhere) = (21 * UNIT, 32 * UNIT, 44 * UNIT);
    let unit = |start: u64| DeviceRange::new(start, UNIT as u32).unwrap();
    let gone = SubmitRefusal {
        reason: RefusalReason::DeviceGone,
        code: None,
    };
    let arena = arena_with(1, 3);
    let mut buffers: Vec<_> = (0..3)
        .map(|_| arena.acquire(PoolKind::ReceiveWrite).unwrap())
        .collect();
    let read = arena.acquire(PoolKind::ReadResponse).unwrap();
    for reused in [true, false] {
        let scratch = Scratch::new();
        let dir = scratch.path();
        tenured(dir, 1);
        let begun = Header {
            instant: landed,
            ..header(1)
        };
        let mut writes = Writes::begin(dir, &begun).unwrap();
        let (disk, control) = attached(config_for(29));
        let (device, parks) = (control.clone(), Rc::new(Cell::new(0_u32)));
        let parked = Rc::clone(&parks);
        let park = Box::new(move || parked.set(parked.get() + 1));
        let hold = writes.arm(&DELTA_AT_21, park).expect("a hold");
        hold.turn = Box::new(move || device.tick(64));
        assert!(writes.regioned(), "the line of the hold's regions");
        let writes = Rc::new(RefCell::new(writes));
        let mut held = hold::HoldAt::new(disk, Rc::clone(&writes));
        let media = control.shared_media();
        let place = delta as usize..delta as usize + PIECE;
        let earlier = media.borrow()[place.clone()].to_vec();
        let lent = [piece(0xa1), earlier.clone(), piece(0xb2)];
        assert_ne!(lent[0], earlier, "the first write changes the unit");
        for (buffer, bytes) in buffers.iter_mut().zip(&lent) {
            buffer.bytes_mut()[..PIECE].copy_from_slice(bytes);
        }
        let memory = |at: usize| buffers[at].range(UNIT as u32).unwrap();
        let token = CommandToken::from_raw;
        let mut done = Vec::with_capacity(4);
        // SAFETY: The simulated device accesses buffers only during driver and control calls on this thread. Each write uses a distinct buffer that outlives `held`.
        let first = unsafe { held.submit_write(token(1), unit(delta), memory(0)) };
        assert_eq!(first, Ok(()), "the first write of the delta unit");
        control.tick(64);
        held.pick_completions(&mut CompletionSink::new(&mut done, 4));
        assert_eq!(done.len(), 1, "the first write completes");
        // SAFETY: As for the first write.
        let landing = unsafe { held.submit_write(token(3), unit(payload), memory(2)) };
        assert_eq!(landing, Ok(()), "the hold passes the payload write on");
        control.unwind_next(Some(Unwind::Submit));
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: As for the first write.
            unsafe { held.submit_write(token(2), unit(delta), memory(1)) }
        }));
        assert!(unwound.is_err(), "the second write of the delta unit");
        let calls = control.driver_calls();
        let again = reused.then(|| {
            let memory = read.range(UNIT as u32).unwrap();
            // SAFETY: As for the first write, with the read's own buffer.
            unsafe { held.submit_read(token(2), unit(elsewhere), memory) }
        });
        // The wrapper refuses the reused token's read ahead of the device: the driver saw no call of
        // it, and the pick behind it hands on no completion of it.
        let reached = control.driver_calls() - calls;
        assert_eq!(reached, 0, "reused: {reused}: no call of the driver");
        control.tick(64);
        held.pick_completions(&mut CompletionSink::new(&mut done, 4));
        assert_eq!(done.len(), 1, "reused: {reused}: no further completion");
        if reused {
            media.borrow_mut()[place.clone()].copy_from_slice(&earlier);
        }
        control.set_quiesce(QuiesceMode::Reset);
        assert_eq!(held.quiesce(), QuiesceStatus::Stopped);
        let stands = {
            let record = writes.borrow();
            (record.latched(), record.parked(), parks.get())
        };
        let lines = lines_behind(dir);
        let ended = |line: &Value| line.get("completed").or(line.get("refused")).cloned();
        let ended: Vec<Value> = lines.iter().filter_map(ended).collect();
        assert_eq!(ended, [json!(0)], "reused: {reused}: {lines:?}");
        let held_lines = lines.iter().filter(|line| line.get("held").is_some());
        let hold = (held_lines.count(), Trip::standing(dir).unwrap().is_some());
        let medium = media.borrow().clone();
        started(dir, 2);
        let stored = |settled: &[Judged]| observed(&mut Stored::of(&medium), settled);
        let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
        let (result, _) = checked_at(dir, landed, &passing_cell());
        let printed = if reused {
            (false, UNHELD)
        } else {
            (true, "Warm")
        };
        let stood = !reused;
        assert_eq!(verdict(&result), printed, "reused: {reused}");
        let refused = reused.then_some(Err(gone));
        assert_eq!(again, refused, "reused: {reused}: the read");
        let latch = (true, stood, u32::from(stood));
        assert_eq!(stands, latch, "reused: {reused}: the latch");
        assert_eq!(hold, (usize::from(stood), stood), "reused: {reused}");
        let fact = reused.then_some(UNHELD);
        assert_eq!(fact_of(dir, &report), fact, "reused: {reused}");
    }
}

/// The replay states, for each piece of a landed hold's write, what the writes ahead of that write left
/// there. Under a held write of three pieces these are: the piece of a completed write of the held
/// piece's length; the piece of a completed write of 512 bytes, which is shorter than the held piece
/// and stated at its own length; and fresh space, of which the record states no image. A completed
/// write of 512 bytes under a write with no recorded terminal that states other bytes is no piece of
/// the second kind: the record states no one image of a piece under such a write, whatever stands
/// under that. That record is of two attaches: a write with no terminal lies under a hold only where
/// a second driver made the hold, behind a stop of the first that let go of the write. The hold is a
/// header's: in each record a payload write one unit above the held write's
/// start completed ahead of it, so the held write is the first payload write that starts below the
/// one before it, and the record states the regions its hold was armed by.
#[test]
fn the_replay_states_what_the_writes_ahead_left_under_each_piece_of_a_landed_hold() {
    let (landed, at, short) = (Instant::HeaderLanded, FILL, [5; 512]);
    // What the replay states under the landed hold of `len` bytes at `at` that ends the record of `lines`.
    let stood = |lines: &[Value], len: usize| {
        let held = json!({ "held": {
            "instant": landed.name(), "kept": false, "start": at, "len": len,
            "status": { "kernel": len },
        } });
        let stated = record_under(PAYLOAD_AT_FILL, &[lines, &[held]].concat());
        let text = String::from_utf8(stated).unwrap();
        let record = text.replace(HELD.name(), landed.name());
        replay(record.as_bytes()).unwrap().stood
    };
    let three = [
        write(0, at, &piece(5)),
        completed(0, true),
        write(1, at + UNIT, &short),
        completed(1, true),
        write(2, at, &pieces_of(7, 3)),
    ];
    let whole = Beneath::Image(stated_as(0, at, &piece(5)));
    assert_eq!(
        stood(&three, 3 * PIECE),
        [
            whole,
            Beneath::Image(stated_as(1, at + UNIT, &short)),
            Beneath::Unstated
        ]
    );
    let by_second = |mut line: Value| {
        line["attach"] = json!(1);
        line
    };
    let unresolved = [
        write(0, at, &short),
        completed(0, true),
        write(1, at, &piece(9)),
        attach_at(1),
        by_second(write(2, at + UNIT, &piece(8))),
        completed(2, true),
        by_second(write(3, at, &piece(7))),
    ];
    assert_eq!(stood(&unresolved, PIECE), [Beneath::Unstated]);
}

/// A landed unit that reads torn over a shorter completed write that stood at the hold is the held
/// unit's failure. A tenure under `suffix-landed` completes a write of 512 bytes at the delta region's
/// first unit and a payload write, and a write of the whole unit there is then held and lands; nothing
/// is lost ahead of the hold, so the
/// trip record's digest at 512 bytes is the first write's. Behind the driver's stop the unit's first
/// half reads as other bytes than either image's, so the unit reads torn. The plan's piece there admits
/// the first write's sector and the held write's unit, and the read gives neither: the reading states
/// the piece as failed. That comparison fails by the held unit alone, since the held write lies over
/// the sector, and the check reads `check:held-unit`, not a loss of the completed write.
#[test]
fn a_landed_unit_that_reads_torn_over_a_shorter_completed_write_reads_check_held_unit() {
    let (suffix, fill) = (21 * UNIT, 32 * UNIT);
    let (sector, torn) = (piece(0xa1)[..512].to_vec(), vec![0xc3; PIECE / 2]);
    let (payload, last) = (piece(0xf1), piece(0xb2));
    let script = [
        Lent::at(suffix, &sector),
        Lent::at(fill, &payload),
        Lent::at(suffix, &last),
    ];
    let behind = Some((script.len(), suffix, &torn[..]));
    let tenure = landed_behind(Instant::SuffixLanded, &script, behind);
    assert_eq!(tenure.handed, [1, 1, 0, 0]);
    let stood = &tenure.trip.prefixes[0];
    let stood = (stood.offset, stood.len, &stood.sha256);
    assert_eq!(stood, (0, 512, &sha256_of(&sector)), "at the hold");
    let place = suffix as usize..suffix as usize + PIECE;
    let read = [&torn[..], &last[PIECE / 2..]].concat();
    assert_eq!(tenure.medium[place], read[..], "the unit behind the stop");
    let report = &tenure.report;
    let unit = report.held.clone().expect("the held unit");
    assert_eq!((unit.whole, unit.same), ("torn", false));
    let failed = report.observed.failed.as_ref().map(|piece| piece.start);
    assert_eq!(failed, Some(suffix), "the plan's piece under the unit");
    assert_eq!(tenure.printed, (false, UNHELD.to_owned()));
    assert_eq!(tenure.fact, Some(UNHELD));
}

/// A medium for the cases of a piece that the record's plan and the held unit both name: it gives `first`
/// at the first read of the unit at `at` and the bytes it holds at each later read of it, and keeps the
/// start of each read it was asked for.
struct Turned {
    stored: Stored,
    at: u64,
    first: Option<Vec<u8>>,
    asked: Vec<u64>,
}

impl Medium for Turned {
    fn read(&mut self, start: u64, into: &mut [u8; PIECE]) -> Result<usize, String> {
        self.asked.push(start);
        let given = self.stored.read(start, into)?;
        if let Some(first) = self.first.take_if(|_| start == self.at) {
            into.copy_from_slice(&first);
        }
        Ok(given)
    }
}

/// The record of the start 1 under `instant`, with `lines` behind its attach's line and the hold of the
/// `len` bytes at `start` as its last line, and the trip record of that hold with `old` and `new` as its
/// two images, both published in `dir`.
fn held_under(dir: &Path, instant: Instant, lines: &[Value], held: (u64, &[u8], &[u8])) -> Trip {
    held_within(dir, instant, record(lines), held)
}

/// [`held_under`] over the record `stated`, which may state the regions its hold was armed by
/// ([`record_under`]); a record that states none gets those of [`held_beside`].
fn held_within(
    dir: &Path,
    instant: Instant,
    stated: Vec<u8>,
    (start, old, new): (u64, &[u8], &[u8]),
) -> Trip {
    let digests = |image: &[u8]| -> Vec<String> { image.chunks(PIECE).map(sha256_of).collect() };
    let text = String::from_utf8(stated).unwrap();
    std::fs::write(dir.join(WRITES), text.replace(HELD.name(), instant.name())).unwrap();
    let prefixes = match instant.keeps() {
        true => Vec::new(),
        false => Trip::prefixes(old),
    };
    let trip = Trip {
        old: digests(old),
        new: digests(new),
        prefixes,
        ..held_beside(dir, instant.keeps(), (start, new.len() as u32))
    };
    state::publish(dir, TRIP, trip.line().as_bytes()).unwrap();
    trip
}

/// A piece that the record's plan and the held unit both name is asked of the road once, and the plan's
/// comparison and the unit's class are both taken from that one read. Read twice, a piece that gave one
/// image at the first read and another at the second would pass both, each by a read of its own: a landed
/// write's piece that read as it stood for the plan and as the write's for the unit, over fresh space and
/// over a settled piece, and a kept write's piece over a piece the record holds no image of that read as
/// neither image for the plan and as it stood for the unit. Each reads `check:held-unit` by its one read.
/// A landed write of four pieces takes four reads, and passes where they give the write's bytes. A report
/// whose two lists state other reads of one piece is none of a reading's, and reads `check:reading`.
/// The landed write over a settled piece is a header's: a payload write behind the piece completed
/// ahead of it, and the held write starts below that one. The kept write is a header's too: a
/// qualified write of its piece failed over fresh space, which leaves the record no one image of the
/// piece and no write of it with a driver, and a payload write one unit above completed just ahead
/// of the held write, which starts below that one.
#[test]
fn a_piece_of_the_plan_and_of_the_held_unit_is_read_once_and_judged_by_that_read() {
    let (at, old, new) = (FILL, piece(5), piece(7));
    let (landed, kept) = (Instant::SegmentLanded, Instant::HeaderWrite);
    let (header, above) = (Instant::HeaderLanded, piece(8));
    let fresh = vec![write(1, at, &new)];
    let over = vec![
        write(1, at, &old),
        completed(1, true),
        write(2, at + UNIT, &above),
        completed(2, true),
        write(3, at, &new),
    ];
    assert!(
        qualified(at, UNIT),
        "premise: a write of the one piece is qualified"
    );
    let open = vec![
        write(1, at, &piece(9)),
        completed(1, false),
        write(2, at + UNIT, &above),
        completed(2, true),
    ];
    let rows = [
        ("a landed write to fresh space", landed, fresh, &new, &old),
        (
            "a landed write over a settled piece",
            header,
            over.clone(),
            &new,
            &old,
        ),
        (
            "a kept write over a piece of no image",
            kept,
            open,
            &old,
            &piece(0x11),
        ),
    ];
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let settled = [write(0, 0, &piece(3)), completed(0, true)];
    for (what, instant, behind, holds, first) in rows {
        let lines = [&settled[..], &behind].concat();
        held_under(dir, instant, &lines, (at, &old, &new));
        let image = medium_with(&piece(3), at, &[&holds[..], &above[..]].concat());
        let mut medium = Turned {
            stored: Stored::of(&image),
            at,
            first: Some(first.clone()),
            asked: Vec::new(),
        };
        let turned = |settled: &[Judged]| observed(&mut medium, settled);
        let report = taken(dir, &start(2), Road::Kernel, turned).unwrap();
        let (result, _) = checked_at(dir, instant, &passing_cell());
        assert_eq!(verdict(&result), (false, UNHELD), "{what}");
        let unit = report.held.expect("the held unit");
        let class = if instant.keeps() { "torn" } else { "old" };
        assert_eq!(unit.whole, class, "{what}");
        let asked = medium.asked.iter().filter(|start| **start == at);
        assert_eq!(asked.count(), 1, "{what}: {:?}", medium.asked);
    }
    // Four pieces of a landed write: four reads, and the settled piece's.
    let (far, four) = (FILL + 4 * UNIT, pieces_of(0x20, 4));
    let lines = [&settled[..], &[write(1, far, &four)]].concat();
    held_under(dir, landed, &lines, (far, &pieces_of(0x30, 4), &four));
    let image = medium_with(&piece(3), far, &four);
    let mut medium = Turned {
        stored: Stored::of(&image),
        at: far,
        first: None,
        asked: Vec::new(),
    };
    let turned = |settled: &[Judged]| observed(&mut medium, settled);
    let report = taken(dir, &start(2), Road::Kernel, turned).unwrap();
    let (result, _) = checked_at(dir, landed, &passing_cell());
    assert_eq!(verdict(&result), (true, "Warm"), "{report:?}");
    let starts = [0, far, far + UNIT, far + 2 * UNIT, far + 3 * UNIT];
    assert_eq!(medium.asked, starts, "one read a piece");
    // A report that keeps, for the plan, a read of a piece with other bytes than its read of that piece
    // for the unit: each list passes by itself.
    let lines = [&settled[..], &over].concat();
    held_under(dir, header, &lines, (at, &old, &new));
    let image = medium_with(&piece(3), at, &[&new[..], &above[..]].concat());
    let stored = |settled: &[Judged]| observed(&mut Stored::of(&image), settled);
    let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
    let (result, _) = checked_at(dir, header, &passing_cell());
    assert_eq!(verdict(&result), (true, "Warm"), "{report:?}");
    let mut restated = report.clone();
    let shared = (restated.observed.seen.iter_mut()).find(|seen| seen.start == at);
    shared.expect("the plan's read of the piece").images = vec![(PIECE as u32, sha256_of(&old))];
    assert_eq!(Report::read(&restated.filed()), Some(restated.clone()));
    state::publish(dir, READING, restated.filed().as_bytes()).unwrap();
    let (result, _) = checked_at(dir, header, &passing_cell());
    assert_eq!(verdict(&result), (false, UNREAD), "two reads of one piece");
}

/// A held unit that the road read in part stays in the report with the pieces it read: what each read
/// gave and the class it read as. The reading is unmade, and the check reads `check:reading`. Over a kept
/// unit of two pieces whose second piece the medium refuses: a first piece that read short, as the
/// write's image or as neither stands in the report as it read, and the owner's road owes no second
/// reading, which would put its own report in the place of that piece. A first piece that read as it
/// stood shows nothing against the hold, and the owner's road still owes the reading.
#[test]
fn a_held_piece_that_read_against_its_hold_stays_in_the_report_past_a_refused_read() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let (at, old, new) = (FILL, pieces_of(5, 2), pieces_of(7, 2));
    let lines = [write(0, 0, &piece(3)), completed(0, true)];
    held_under(dir, HELD, &lines, (at, &old, &new));
    let image = |unit: &[u8]| medium_with(&piece(3), at, unit);
    let read = |unit: &[u8], short: Option<usize>| {
        let mut medium = Stored::of(&image(unit));
        medium.short = short.map(|given| (at, given));
        medium.refused = Some(at + UNIT);
        let stored = |settled: &[Judged]| observed(&mut medium, settled);
        let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
        let (result, _) = checked(dir, None, &passing_cell());
        assert_eq!(verdict(&result), (false, UNREAD), "{report:?}");
        let unread = report.observed.unread.is_some() && report.observed.failed.is_none();
        assert!(unread, "{report:?}");
        let unit = report
            .held
            .map(|unit| (unit.pieces, unit.whole, unit.seen[0].given));
        (unit, reading::owed(dir, &start(2)).is_some())
    };
    let whole = PIECE as u32;
    let rows = [
        ("a short read", old.clone(), Some(PIECE - 1), "torn"),
        ("the write's image", new.clone(), None, "new"),
        ("neither image", pieces_of(0x11, 2), None, "torn"),
    ];
    for (what, unit, short, class) in rows {
        let given = short.map_or(whole, |given| given as u32);
        let kept = Some((vec![class], "torn", given));
        assert_eq!(read(&unit, short), (kept, false), "{what}");
    }
    let kept = Some((vec!["old"], "torn", whole));
    assert_eq!(read(&old, None), (kept, true), "a piece as it stood");
}

/// A held piece that the road gave fewer bytes of than the piece holds reads as neither image, whatever
/// the bytes it gave: the report keeps the count of the read with no digest, the piece and the unit read
/// torn, and the check reads `check:held-unit`. A held piece that the road gave no read of leaves the
/// reading unmade: the report states the reason and the piece that was read, and the check reads
/// `check:reading`. The unit is a kept one of two pieces that no write of the record names, over a medium
/// that holds it as it stood, so each fault falls on a read made for the unit alone.
#[test]
fn a_short_read_of_a_held_piece_reads_torn_and_a_refused_one_leaves_the_reading_unmade() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let (at, old, new) = (FILL, pieces_of(5, 2), pieces_of(7, 2));
    let lines = [write(0, 0, &piece(3)), completed(0, true)];
    held_under(dir, HELD, &lines, (at, &old, &new));
    let image = medium_with(&piece(3), at, &old);
    let read = |short: Option<(u64, usize)>, refused: Option<u64>| {
        let mut medium = Stored::of(&image);
        (medium.short, medium.refused) = (short, refused);
        let stored = |settled: &[Judged]| observed(&mut medium, settled);
        let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
        let (result, _) = checked(dir, None, &passing_cell());
        let (ok, code) = verdict(&result);
        let unit = report.held.clone().expect("the held unit");
        let last = unit.seen.last().expect("a read of the unit").clone();
        let classes = (unit.pieces, unit.whole);
        (classes, last, report.observed, (ok, code.to_owned()))
    };
    let (classes, last, observed, printed) = read(None, None);
    assert_eq!(classes, (vec!["old", "old"], "old"));
    assert_eq!((last.given, last.images.len()), (PIECE as u32, 1));
    assert_eq!((observed.read, observed.unread), (1, None));
    assert_eq!(printed, (true, "Warm".to_owned()));
    let (classes, last, observed, printed) = read(Some((at + UNIT, PIECE - 1)), None);
    assert_eq!(classes, (vec!["old", "torn"], "torn"), "a short read");
    assert_eq!((last.given, last.images.len()), (PIECE as u32 - 1, 0));
    assert_eq!((observed.read, observed.unread), (1, None));
    assert_eq!(printed, (false, UNHELD.to_owned()), "a short read");
    let (classes, last, observed, printed) = read(None, Some(at + UNIT));
    assert_eq!(classes, (vec!["old"], "torn"), "a refused read");
    assert_eq!((last.start, last.given), (at, PIECE as u32));
    let why = observed.unread.unwrap_or_default();
    let second = format!("the piece at byte {}", at + UNIT);
    assert!(why.contains(&second), "{why}");
    assert_eq!(printed, (false, UNREAD.to_owned()), "a refused read");
}

/// What a case does to one kept read of a report it states again.
type Altering<'a> = &'a dyn Fn(&mut reading::Seen);

/// A read the report keeps is held to what one read of its piece leaves: a count of at most one read's
/// bytes, and one digest at each length of an image the record admits for the piece that the count
/// reached, and at no other. The report's reader takes no read with a count past one read's bytes or
/// with a digest at no byte or past its count. The check, with the plan at hand, reads `check:reading`
/// for a read that lacks a digest it reached and for one with a digest at another length. Without the
/// first rule a settled piece under an unresolved write that the profile does not qualify would count as
/// read as neither image, and pass, by a read that states no bytes at all. The held unit's reads are
/// held to the same rules.
#[test]
fn a_kept_read_that_no_read_of_its_piece_leaves_is_none_of_a_report_s() {
    let (stood, flying) = (pieces_of(0x10, 3), pieces_of(0x20, 3));
    let lines = [
        write(0, 0, &stood),
        completed(0, true),
        write(1, 0, &flying),
    ];
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    std::fs::write(dir.join(WRITES), record(&lines)).unwrap();
    let mut third = stood.clone();
    third[PIECE] ^= 1;
    let (report, (ok, reason)) = read_back(dir, (0, &third), None);
    assert_eq!(report.observed.neither, 1, "{report:?}");
    assert_eq!((ok, reason.as_str()), WHOLE, "a third image, read whole");
    let judged = |report: &Report| {
        state::publish(dir, READING, report.filed().as_bytes()).unwrap();
        let (result, _) = checked(dir, None, &passing_cell());
        let (ok, reason) = verdict(&result);
        (ok, reason.to_owned())
    };
    let unread = (false, UNREAD.to_owned());
    let altered = |at: usize, alter: Altering<'_>| {
        let mut altered = report.clone();
        alter(&mut altered.observed.seen[at]);
        altered
    };
    // The piece that read as neither image, with its digest left out: the form of a read that reached no
    // image, over a count that reached one.
    let silent = altered(1, &|seen| seen.images.clear());
    assert_eq!(Report::read(&silent.filed()), Some(silent.clone()));
    assert_eq!(
        judged(&silent),
        unread,
        "no digest at a length the read reached"
    );
    let sector = (512, sha256_of(&stood[..512]));
    let extra = altered(0, &|seen| seen.images.insert(0, sector.clone()));
    assert_eq!(Report::read(&extra.filed()), Some(extra.clone()));
    assert_eq!(
        judged(&extra),
        unread,
        "a digest at a length the record does not admit"
    );
    let none = (0, sha256_of(b""));
    let formless: [(&str, Altering<'_>); 3] = [
        ("a count past one read's bytes", &|seen| seen.given += 1),
        ("a digest past the count", &|seen| seen.given -= 1),
        ("a digest at no byte", &|seen| {
            seen.images.insert(0, none.clone())
        }),
    ];
    for (what, alter) in formless {
        let odd = altered(0, alter);
        assert_eq!(Report::read(&odd.filed()), None, "{what}");
        assert_eq!(judged(&odd), unread, "{what}");
    }
    // The same rules over the reads of a held unit: a kept piece that no write of the record names.
    let (at, old, new) = (FILL, piece(5), piece(7));
    held_under(dir, HELD, &lines, (at, &old, &new));
    let image = medium_with(&stood, at, &old);
    let (report, (ok, reason)) = read_back(dir, (0, &image), None);
    assert_eq!((ok, reason.as_str()), (true, "Warm"), "{report:?}");
    let unit = report.held.clone().expect("the held unit");
    let restated = |alter: Altering<'_>, class: &'static str| {
        let mut seen = unit.seen.clone();
        alter(&mut seen[0]);
        Report {
            held: Some(reading::Unit {
                seen,
                pieces: vec![class],
                whole: class,
                ..unit.clone()
            }),
            ..report.clone()
        }
    };
    let silent = restated(&|seen| seen.images.clear(), "torn");
    assert_eq!(Report::read(&silent.filed()), Some(silent.clone()));
    assert_eq!(judged(&silent), unread, "a held read with no digest");
    let extra = restated(&|seen| seen.images.insert(0, sector.clone()), "old");
    assert_eq!(Report::read(&extra.filed()), Some(extra.clone()));
    assert_eq!(judged(&extra), unread, "a held read with a digest more");
    let long = restated(&|seen| seen.given += 1, "old");
    assert_eq!(
        Report::read(&long.filed()),
        None,
        "a held read past one read"
    );
    assert_eq!(judged(&long), unread, "a held read past one read");
}

/// A failure of the completed writes reads `check:held-unit` only where it is the held unit's alone: the
/// unit does not read as its hold requires, and the comparison passes once each piece of the unit is
/// taken as that hold requires. A kept unit over a settled piece that reads as neither image is such a
/// failure. Three are not, and keep `check:completed-write`. A hold of one sector over a settled piece of
/// a whole unit: the trip record says nothing of the piece's bytes behind the sector. A completed write
/// that was lost under the unit ahead of the hold: the piece reads as the hold recorded it, which is not
/// what the write settled, while another piece of the unit is torn. And a qualified write with no
/// terminal that lies across the unit's end and reads as a mix of its two images, beside a piece of the
/// unit that reads as neither; that record states a second attach behind the write, since a hold
/// stands over a write with no terminal only where a second driver made it behind a stop of the first.
/// Each hold is a header's, kept: the held write starts below a payload
/// write that completed ahead of it, which a completed write under the unit does not contradict.
#[test]
fn a_completed_write_s_failure_is_the_held_unit_s_only_where_the_unit_as_required_passes() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    tenured(dir, 1);
    started(dir, 2);
    let header = Instant::HeaderWrite;
    let first = [write(0, 0, &piece(3)), completed(0, true)];
    // The cases' pieces stand behind the checkpoint slots' first unit, at a start that the profile
    // qualifies a write of two pieces at. A payload write two units behind them completed ahead of
    // each hold, and the medium holds its bytes.
    let (one, two) = (FILL + 2 * UNIT, FILL + 3 * UNIT);
    let (above, last) = (two + 2 * UNIT, piece(2));
    let laid = |behind: &[&[u8]]| {
        let mut medium = medium_with(&piece(3), one, &behind.concat());
        assert!(
            medium.len() <= above as usize,
            "the pieces end ahead of {above}"
        );
        medium.resize(above as usize, 0xee);
        medium.extend_from_slice(&last);
        medium
    };
    let settled = [
        write(1, two, &piece(5)),
        completed(1, true),
        write(2, above, &last),
        completed(2, true),
    ];
    let lines = [&first[..], &settled].concat();
    let read = |medium: &[u8]| {
        let stored = |settled: &[Judged]| observed(&mut Stored::of(medium), settled);
        let report = taken(dir, &start(2), Road::Kernel, stored).unwrap();
        let (result, _) = checked_at(dir, header, &passing_cell());
        let (ok, code) = verdict(&result);
        let unit = report.held.expect("the held unit");
        (unit.pieces, (ok, code.to_owned()))
    };
    let (held, stored) = ((false, UNHELD.to_owned()), (false, UNSTORED.to_owned()));
    let neither = laid(&[&piece(0xee), &piece(0x11)]);
    held_under(dir, header, &lines, (two, &piece(5), &piece(7)));
    assert_eq!(read(&neither), (vec!["torn"], held), "a unit that is torn");
    // One sector of the settled piece is held, and the piece reads as other bytes throughout.
    held_under(
        dir,
        header,
        &lines,
        (two, &piece(5)[..512], &piece(7)[..512]),
    );
    assert_eq!(read(&neither), (vec!["torn"], stored.clone()), "a sector");
    // The first piece of the unit reads as the hold recorded it, which the completed write did not
    // settle, and the second is torn.
    let recorded = [piece(6), piece(8)].concat();
    held_under(dir, header, &lines, (two, &recorded, &pieces_of(0x40, 2)));
    let lost = laid(&[&piece(0xee), &piece(6), &piece(0x11)]);
    let classes = vec!["old", "torn"];
    assert_eq!(read(&lost), (classes, stored.clone()), "a lost write");
    // The unit covers the first two of the cases' pieces. A qualified write over the second and the
    // third has no terminal: the piece inside the unit reads as it stood and the one outside as the
    // write's, and the unit's first piece reads as neither image.
    let (stood, flying) = (pieces_of(0x50, 2), pieces_of(0x60, 2));
    let across = [
        write(1, one, &piece(4)),
        completed(1, true),
        write(2, two, &stood),
        completed(2, true),
        write(3, two, &flying),
    ];
    assert_eq!(
        across[4]["qualified"],
        json!(true),
        "one unit of the profile"
    );
    let lines = [&first[..], &across, &[attach_at(1)]].concat();
    let unit = [&piece(4)[..], &stood[..PIECE]].concat();
    held_under(dir, header, &lines, (one, &unit, &pieces_of(0x70, 2)));
    let mixed = laid(&[&piece(0x11), &stood[..PIECE], &flying[PIECE..]]);
    assert_eq!(read(&mixed), (vec!["torn", "old"], stored), "a mix across");
}

#[test]
fn the_check_of_the_reading_and_a_later_start_take_a_cycle_by_the_variable_that_armed_it() {
    let instant = Instant::SuffixWrite;
    let named = |variable: &'static str| {
        move |name: &str| (name == variable).then(|| OsString::from(instant.name()))
    };
    let (by_point, by_state) = (named("KESTRIKE_CELL_POINT"), named("KESTRIKE_CELL_INSTANT"));
    for pointed in [true, false] {
        let setup = owner_setup();
        let arena = shape().arena(TestPlatform::heap(4096));
        let (mut rig, _) = rig(&arena);
        let hung = hung_by(&setup, &mut rig, instant, (true, pointed));
        let dir = setup.state.as_path();
        let at_park = (hung.at_park).unwrap_or_else(|| panic!("{:?}", hung.tenured));
        restarted(dir);
        let (scratch, cell) = (Scratch::new(), passing_cell());
        let host = hosted(&scratch);
        let node = prebind(&host, &at_park.medium, Fault::None);
        bound(&setup, &scratch, &host, Some(node));
        let report = standing(dir).unwrap().expect("the start's report");
        let replay = reading::record(dir, &start(2), u64::MAX).unwrap();
        assert_eq!(replay.published.is_some(), pointed, "the arming's line");
        let whole = report.verdict(&start(2), dir, &replay);
        assert_eq!(whole, None, "the reading stands whole: {report:?}");
        let (result, _) = checked_at(dir, instant, &cell);
        let printed = match pointed {
            true => (false, "check:reading"),
            false => (true, "Warm"),
        };
        assert_eq!(verdict(&result), printed, "armed by a point: {pointed}");
        let later = Ok(Armed::Later(instant, 1));
        let arms = |var: super::super::cell::commands::Var<'_>| {
            super::commands::arms(var, dir, (RUN, CYCLE))
        };
        let (own, other) = match pointed {
            true => (arms(&by_point), arms(&by_state)),
            false => (arms(&by_state), arms(&by_point)),
        };
        assert_eq!(own, later, "armed by a point: {pointed}");
        let refused = other.unwrap_err();
        assert!(refused.contains("both starts of a cycle"), "{refused}");
        let (armer, command) = match pointed {
            true => ("KESTRIKE_CELL_POINT", "KESTRIKE_CELL_INSTANT"),
            false => ("KESTRIKE_CELL_INSTANT", "KESTRIKE_CELL_POINT"),
        };
        assert!(
            refused.starts_with(&format!("{command}: ")),
            "the variable this command names: {refused}"
        );
        let (armed, base) = (Armed::Later(instant, 1), base(dir));
        let read = super::commands::read_first(armed, &base, 2);
        assert_eq!(read, Ok(armed), "control: the report of the start 2");
        let held = super::commands::written(armed, &base);
        assert_eq!(held, Ok(armed), "control: both records of the start 1");
        let unread = super::commands::read_first(armed, &base, 3);
        std::fs::remove_file(dir.join(record_name("tenure", 1))).unwrap();
        let by_owner = super::commands::earlier(armed, &base, 2);
        for refused in [unread, by_owner, super::commands::written(armed, &base)] {
            let refused =
                refused.expect_err("no report of the start 3, no tenure record of the start 1");
            assert!(
                refused.starts_with(&format!("{armer}: ")),
                "armed by a point: {pointed}: {refused}"
            );
        }
    }
}
