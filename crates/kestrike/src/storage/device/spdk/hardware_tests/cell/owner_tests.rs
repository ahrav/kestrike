//! The owner over the simulated disk: each state of the owner file, a refused session, an invalidation and zeroing.

use super::cap::Capped;
use super::ops::{Class, Local, Op, Ops, Outcome, Request, content};
use super::owner::{
    OpenRecord, Opened, OwnerFile, Shape, Storages, Tenure, clean_stop, open, stop, zero,
};
use super::sim::Sim;
use super::state;
use crate::failover::records::NamedCheckpoint;
use crate::storage::device::sim::SimDisk;
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::warm_cycle::Captured;

pub(crate) struct Scratch(std::path::PathBuf);

impl Scratch {
    pub(crate) fn new() -> Self {
        Self(crate::scratch::own_dir(
            &std::env::temp_dir(),
            "cell",
            0o700,
        ))
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const SEED: u64 = 6;
const KEYS: u64 = 12;

pub(crate) fn shape() -> Shape {
    Shape {
        bytes: 64 << 20,
        keys: 24,
        classes: vec![
            Class {
                metadata: 64,
                body: 4096,
            },
            Class {
                metadata: 256,
                body: 200_000,
            },
        ],
        concurrency: 2,
    }
}

fn drive_under<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    tenure: &mut Tenure<'_, 'a, Capped<SimDisk>>,
    (seed, requests): (u64, &[Request]),
) -> Vec<Outcome> {
    drive_with(rig, dir, tenure, (seed, &shape().classes), requests)
}

fn drive_with<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    tenure: &mut Tenure<'_, 'a, Capped<SimDisk>>,
    (seed, classes): (u64, &[Class]),
    requests: &[Request],
) -> Vec<Outcome> {
    let mut ops = Local::new(rig, dir, tenure, seed, classes).expect("a reader");
    let mut outcomes = vec![None; requests.len()];
    let mut ended = Vec::new();
    for (id, request) in requests.iter().enumerate() {
        outcomes[id] = ops.start(id as u64, *request);
        for _ in 0..65536 {
            if outcomes[id].is_some() {
                break;
            }
            ops.step(&mut ended);
            for (id, outcome) in ended.drain(..) {
                let second = outcomes[id as usize].replace(outcome);
                assert_eq!(second, None, "operation {id} ended twice");
            }
        }
    }
    assert_eq!(ops.in_flight(), 0, "{outcomes:?}");
    (outcomes.into_iter())
        .map(|outcome| outcome.expect("ended"))
        .collect()
}

fn overlapped<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    tenure: &mut Tenure<'_, 'a, Capped<SimDisk>>,
    requests: &[Request],
) -> Vec<Outcome> {
    let shape = shape();
    let mut ops = Local::new(rig, dir, tenure, SEED, &shape.classes).expect("a reader");
    let mut outcomes: Vec<_> = (requests.iter().enumerate())
        .map(|(id, request)| ops.start(id as u64, *request))
        .collect();
    assert_eq!(ops.in_flight(), requests.len(), "{outcomes:?}");
    let mut ended = Vec::new();
    for _ in 0..65536 {
        if ops.in_flight() == 0 {
            break;
        }
        ops.step(&mut ended);
        for (id, outcome) in ended.drain(..) {
            let second = outcomes[id as usize].replace(outcome);
            assert_eq!(second, None, "operation {id} ended twice");
        }
    }
    (outcomes.into_iter())
        .map(|outcome| outcome.expect("ended"))
        .collect()
}

fn drive<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    tenure: &mut Tenure<'_, 'a, Capped<SimDisk>>,
    requests: &[Request],
) -> Vec<Outcome> {
    drive_under(rig, dir, tenure, (SEED, requests))
}

fn request(op: Op, key: u64) -> Request {
    Request {
        op,
        key,
        version: 1,
        class: (key % 2) as usize,
    }
}

fn all(op: Op) -> Vec<Request> {
    (0..KEYS).map(|key| request(op, key)).collect()
}

fn opened<'s, 'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    storages: &'s Storages,
) -> (
    OpenRecord,
    Tenure<'s, 'a, super::cap::Capped<crate::storage::device::sim::SimDisk>>,
) {
    let (record, tenure) = open(rig, dir, &shape(), storages);
    (
        record.clone(),
        tenure.unwrap_or_else(|| panic!("{record:?}")),
    )
}

/// A device with no valid root formats and opens cold; behind fills and a clean stop the next open reads `warm` under a later session, serves every filled key its pattern's bytes and misses a key that was never filled, and the owner file stands because a read acknowledges nothing.
#[test]
fn a_clean_stop_opens_warm_and_serves_every_filled_key() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    let storages = Storages::default();
    let (first, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (first.open, first.reason_code.as_str()),
        (Opened::Cold, "Open")
    );
    assert!(!first.owner_file && !first.fallback);
    assert_eq!(first.generation, Some(3));
    assert_eq!(first.session.map(|session| session >> 32), Some(3));
    assert_eq!(
        first.json(),
        serde_json::json!({
            "open": "cold",
            "reason_code": "Open",
            "format_version": 0x8004,
            "generation": 3,
            "session": first.session,
            "owner_file": false,
            "fallback": null,
            "authority": "fixture",
            "coverage": "harness",
        })
    );
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    assert!(
        acked.iter().all(|&outcome| outcome == Outcome::Acked),
        "{acked:?}"
    );
    let file = clean_stop(&mut rig, scratch.path(), &shape(), tenure).unwrap();
    assert_eq!(
        (file.serial.as_str(), file.captured.entries),
        (super::sim::SERIAL, KEYS as usize)
    );
    let text = state::read(scratch.path(), state::OWNER).unwrap().unwrap();
    assert_eq!(OwnerFile::parse(&text), Some(file.clone()));

    let storages = Storages::default();
    let (second, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (second.open, second.reason_code.as_str()),
        (Opened::Warm, "Open")
    );
    assert!(second.owner_file && !second.fallback);
    assert!(second.session > Some(file.session));
    assert_eq!(
        second.json(),
        serde_json::json!({
            "open": "warm",
            "reason_code": "Open",
            "format_version": 0x8004,
            "generation": 3,
            "session": second.session,
            "owner_file": true,
            "fallback": null,
            "authority": "fixture",
            "coverage": "harness",
        })
    );
    let hits = drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Get));
    assert!(
        hits.iter().all(|&outcome| outcome == Outcome::Hit),
        "{hits:?}"
    );
    let missed = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Get, KEYS)],
    );
    assert_eq!(missed, [Outcome::Miss]);
    assert!(
        state::read(scratch.path(), state::OWNER).unwrap().is_some(),
        "reads acknowledge nothing, so the owner file stands"
    );
    stop(&mut rig, tenure).unwrap();
}

/// A cold open beside a standing owner file removes the file before it attaches, so the file is gone ahead of any acknowledgment. Behind that tenure's clean stop the opens are warm for as long as a tenure only reads; a warm tenure's fill is refused for the history a warm load requires, yet its start removes the owner file, so the open behind that tenure finds no owner file and is cold.
#[test]
fn a_tenure_dropped_behind_an_acknowledgment_opens_cold() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, scratch.path(), &shape(), tenure).unwrap();

    let fresh = [request(Op::Fill, KEYS)];
    rig.serial = "vol0another".to_owned();
    let storages = Storages::default();
    let (fallback, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!((fallback.open, fallback.fallback), (Opened::Cold, true));
    let missed = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Get, 0)],
    );
    assert_eq!(
        missed,
        [Outcome::Miss],
        "a cold open trusts nothing the device holds"
    );
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &fresh);
    assert_eq!(acked, [Outcome::Acked]);
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    let second = clean_stop(&mut rig, scratch.path(), &shape(), tenure).unwrap();
    assert!(second.session > file.session);

    for _ in 0..2 {
        let storages = Storages::default();
        let (warm, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        assert_eq!(warm.open, Opened::Warm);
        let hit = drive(
            &mut rig,
            scratch.path(),
            &mut tenure,
            &[request(Op::Get, KEYS)],
        );
        assert_eq!(hit, [Outcome::Hit]);
        assert!(state::read(scratch.path(), state::OWNER).unwrap().is_some());
        stop(&mut rig, tenure).unwrap();
    }
    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(warm.open, Opened::Warm);
    let refused = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Fill, KEYS + 1)],
    );
    assert_eq!(refused, [Outcome::Refused]);
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    stop(&mut rig, tenure).unwrap();

    let storages = Storages::default();
    let (cold, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (
            cold.open,
            cold.reason_code.as_str(),
            cold.owner_file,
            cold.fallback
        ),
        (Opened::Cold, "Open", false, false)
    );
    stop(&mut rig, tenure).unwrap();
}

/// An owner file of another serial, of another form or with a byte behind its line is never loaded: the open is cold, recorded as the harness's fallback under the refusing label, with the composition's words.
#[test]
fn an_owner_file_of_another_device_opens_cold_as_the_fallback() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, scratch.path(), &shape(), tenure).unwrap();
    for (text, label) in [
        (
            OwnerFile {
                serial: "vol0another".to_owned(),
                ..file.clone()
            }
            .line(),
            "Serial",
        ),
        (
            OwnerFile {
                session: u64::MAX,
                captured: Captured {
                    named: NamedCheckpoint {
                        session: u64::MAX,
                        ..file.captured.named
                    },
                    ..file.captured
                },
                ..file.clone()
            }
            .line(),
            "Session",
        ),
        (
            OwnerFile {
                session: file.session - 1,
                ..file.clone()
            }
            .line(),
            "OwnerFile",
        ),
        (file.line().replace("\"form\":1", "\"form\":2"), "OwnerFile"),
        (format!("{} ", file.line()), "OwnerFile"),
    ]
    .map(|(text, label)| (text.into_bytes(), label))
    .into_iter()
    .chain([(
        file.line().replace("vol", "v\u{0}l").into_bytes(),
        "OwnerFile",
    )]) {
        let text = if text.contains(&0) {
            text.iter()
                .map(|&byte| if byte == 0 { 0xff } else { byte })
                .collect()
        } else {
            text
        };
        state::publish(scratch.path(), state::OWNER, &text).unwrap();
        let storages = Storages::default();
        let (record, tenure) = opened(&mut rig, scratch.path(), &storages);
        assert_eq!(
            (
                record.open,
                record.reason_code.as_str(),
                record.owner_file,
                record.fallback
            ),
            (Opened::Cold, label, true, true)
        );
        let json = record.json();
        assert_eq!(
            (
                &json["open"],
                &json["fallback"],
                &json["authority"],
                &json["coverage"]
            ),
            (
                &"cold".into(),
                &"harness".into(),
                &"fixture".into(),
                &"harness".into()
            )
        );
        assert_eq!(json["format_version"], 0x8004);
        stop(&mut rig, tenure).unwrap();
    }
}

/// A session the store refuses reads `refused` with the code `store`, with no tenure and no byte written to the medium.
#[test]
fn a_refused_session_reads_refused_with_store() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    rig.store_refuses = true;
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape(), &storages);
    assert!(tenure.is_none());
    assert_eq!(
        (record.open, record.reason_code.as_str(), record.session),
        (Opened::Refused, "store", None)
    );
    assert!(rig.media.borrow().iter().all(|&byte| byte == 0));
}

/// In a cold tenure an acknowledged invalidation makes the next get of its key miss while another key still hits; zeroing then removes the owner file and the soak store's directory and leaves every metadata unit zero and the payload as it was, so the next open formats.
#[test]
fn an_invalidation_is_acknowledged_and_zeroing_leaves_no_saved_state() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let read = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[
            request(Op::Invalidate, 3),
            request(Op::Get, 3),
            request(Op::Get, 4),
        ],
    );
    assert_eq!(read, [Outcome::Acked, Outcome::Miss, Outcome::Hit]);
    clean_stop(&mut rig, scratch.path(), &shape(), tenure).unwrap();
    let store = scratch.path().join(crate::soak::STORE_DIR);
    std::fs::create_dir(&store).unwrap();
    std::fs::write(store.join("watermark"), b"x").unwrap();
    let prefix = shape().layout().unwrap().units as usize * crate::storage::IO_UNIT;
    let marked = prefix + 4 * crate::storage::IO_UNIT;
    rig.media.borrow_mut()[..marked].fill(0xA5);
    let payload = rig.media.borrow()[prefix..].to_vec();

    let whole = rig.media.borrow().to_vec();
    for bytes in [prefix as u64, prefix as u64 + 1, 0] {
        let short = Shape { bytes, ..shape() };
        assert!(zero(&mut rig, scratch.path(), &short).is_err(), "{bytes}");
        assert!(rig.media.borrow()[..] == whole[..], "{bytes}");
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert!(owner.is_some() && store.is_dir(), "{bytes}");
    }

    zero(&mut rig, scratch.path(), &shape()).unwrap();
    assert!(rig.media.borrow()[..prefix].iter().all(|&byte| byte == 0));
    assert!(rig.media.borrow()[prefix..] == payload[..]);
    let removed = scratch.path().join("soak-store.removed");
    assert!(!removed.exists());
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    assert!(!store.exists());
    let storages = Storages::default();
    let (record, tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(
        (record.open, record.owner_file, record.fallback),
        (Opened::Cold, false, false)
    );
    stop(&mut rig, tenure).unwrap();
}

/// `zero` removes a leftover `soak-store.removed` directory with its entries, beside a live store and alone. A regular file at either store path makes `zero` return an error and leaves the file's contents intact.
#[test]
fn zeroing_removes_a_leftover_store_and_refuses_a_regular_file_at_a_store_path() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let store = scratch.path().join(crate::soak::STORE_DIR);
    let removed = scratch.path().join("soak-store.removed");
    for dir in [&store, &removed] {
        std::fs::create_dir(dir).unwrap();
        std::fs::write(dir.join("watermark"), b"x").unwrap();
    }
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    assert!(!store.exists() && !removed.exists());

    std::fs::create_dir(&removed).unwrap();
    std::fs::write(removed.join("watermark"), b"x").unwrap();
    zero(&mut rig, scratch.path(), &shape()).unwrap();
    assert!(!removed.exists());

    std::fs::write(&store, b"kept").unwrap();
    let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
    assert_eq!(cut.what, "soak-store is no directory");
    assert_eq!(std::fs::read(&store).unwrap(), b"kept");
    std::fs::remove_file(&store).unwrap();
    std::fs::write(&removed, b"kept").unwrap();
    let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
    assert_eq!(cut.what, "the removed soak-store is no directory");
    assert_eq!(std::fs::read(&removed).unwrap(), b"kept");
}

#[test]
fn the_owner_file_line_of_a_fixed_value_is_one_literal() {
    let session = (3 << 32) + 2;
    let file = OwnerFile {
        serial: "vol0simulated".to_owned(),
        session,
        captured: Captured {
            named: NamedCheckpoint {
                slot: 1,
                session,
                capture: 1,
                units: 2,
            },
            entries: 12,
        },
    };
    let line = concat!(
        r#"{"checkpoint":"captured slot 1 session 12884901890 capture 1 units 2 entries 12","#,
        r#""form":1,"serial":"vol0simulated","session":12884901890}"#,
        "\n"
    );
    assert_eq!(file.line(), line);
    assert_eq!(OwnerFile::parse(line), Some(file));
}

/// For the 61-byte cases tested, changing only the seed, key, or version, or swapping key and version, changes the first eight bytes. For `(6, 3, 1)`, the 61-byte pattern matches the first 61 bytes of the 64-byte pattern.
#[test]
fn the_pattern_changes_with_each_of_seed_key_and_version() {
    let base = content(6, 3, 1, 61);
    assert_eq!(base.len(), 61);
    assert_eq!(base, content(6, 3, 1, 61));
    for (seed, key, version) in [(7, 3, 1), (6, 4, 1), (6, 3, 2), (6, 1, 3)] {
        let other = content(seed, key, version, 61);
        assert_ne!(other, base, "{seed} {key} {version}");
        assert_ne!(other[..8], base[..8], "{seed} {key} {version}");
    }
    assert_eq!(content(6, 3, 1, 64)[..61], base[..]);
    assert!(content(6, 3, 1, 0).is_empty());
}

/// Each overlapping get completes under its own id: a key filled under `SEED` yields `Outcome::Hit`, and a key filled under `SEED ^ 1` yields `Outcome::Error`, in either request order.
#[test]
fn operations_in_flight_together_each_end_once_under_their_own_id() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    let fills = [request(Op::Fill, 0), request(Op::Fill, 1)];
    let acked = overlapped(&mut rig, scratch.path(), &mut tenure, &fills);
    assert_eq!(acked, [Outcome::Acked, Outcome::Acked]);
    let foreign = [request(Op::Fill, 2)];
    let acked = drive_under(&mut rig, scratch.path(), &mut tenure, (SEED ^ 1, &foreign));
    assert_eq!(acked, [Outcome::Acked]);
    for (gets, outcomes) in [
        ([2, 1], [Outcome::Error, Outcome::Hit]),
        ([0, 2], [Outcome::Hit, Outcome::Error]),
    ] {
        let gets = gets.map(|key| request(Op::Get, key));
        let read = overlapped(&mut rig, scratch.path(), &mut tenure, &gets);
        assert_eq!(read, outcomes);
    }
    stop(&mut rig, tenure).unwrap();
}

/// A clean stop omits the invalidated key from the capture, so the next warm tenure misses that key and serves its neighbor. The warm tenure acknowledges invalidation of an absent key and removes the owner file. It refuses invalidation of the loaded neighbor and continues to serve it.
#[test]
fn a_warm_open_behind_an_acknowledged_invalidation_misses_its_key() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let ahead = [request(Op::Get, 3), request(Op::Invalidate, 3)];
    let read = drive(&mut rig, scratch.path(), &mut tenure, &ahead);
    assert_eq!(read, [Outcome::Hit, Outcome::Acked]);
    let file = clean_stop(&mut rig, scratch.path(), &shape(), tenure).unwrap();
    assert_eq!(file.captured.entries, KEYS as usize - 1);

    let storages = Storages::default();
    let (warm, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(warm.open, Opened::Warm);
    let behind = [request(Op::Get, 3), request(Op::Get, 4)];
    let read = drive(&mut rig, scratch.path(), &mut tenure, &behind);
    assert_eq!(read, [Outcome::Miss, Outcome::Hit]);
    assert!(state::read(scratch.path(), state::OWNER).unwrap().is_some());
    let absent = [request(Op::Invalidate, KEYS + 5)];
    let read = drive(&mut rig, scratch.path(), &mut tenure, &absent);
    assert_eq!(read, [Outcome::Acked]);
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    let held = [request(Op::Invalidate, 4), request(Op::Get, 4)];
    let read = drive(&mut rig, scratch.path(), &mut tenure, &held);
    assert_eq!(read, [Outcome::Refused, Outcome::Hit]);
    stop(&mut rig, tenure).unwrap();
}

/// When the volume refuses a warm load, the harness opens a second session cold and retains the load's label: `Unloadable` for a multi-extent object, `Installed` when the owner file counts one more entry than the checkpoint. The fallback removes the owner file, misses the saved key, and acknowledges a new fill.
#[test]
fn a_refused_warm_load_opens_cold_under_the_next_session_as_the_fallback() {
    let wide = Shape {
        classes: vec![Class {
            metadata: 256,
            body: 300_000,
        }],
        ..shape()
    };
    let wide_fill = Request {
        class: 0,
        ..request(Op::Fill, 0)
    };
    let wide_get = Request {
        op: Op::Get,
        ..wide_fill
    };
    let more = |file: &OwnerFile| {
        let mut file = file.clone();
        file.captured.entries += 1;
        file
    };
    for (shape, requests, label) in [
        (wide, vec![wide_fill, wide_get], "Unloadable"),
        (shape(), all(Op::Fill), "Installed"),
    ] {
        let scratch = Scratch::new();
        let arena = shape.arena(TestPlatform::heap(4096));
        let mut rig = Sim::new(&arena, shape.bytes);
        let dir = scratch.path();
        let run = (SEED, &shape.classes[..]);
        let storages = Storages::default();
        let (_, tenure) = open(&mut rig, scratch.path(), &shape, &storages);
        let mut tenure = tenure.unwrap();
        let filled = drive_with(&mut rig, dir, &mut tenure, run, &requests);
        assert_eq!(filled[0], Outcome::Acked, "{label}");
        let file = clean_stop(&mut rig, scratch.path(), &shape, tenure).unwrap();
        if label == "Installed" {
            let line = more(&file).line();
            state::publish(scratch.path(), state::OWNER, line.as_bytes()).unwrap();
        }

        let storages = Storages::default();
        let (record, tenure) = open(&mut rig, scratch.path(), &shape, &storages);
        let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
        assert_eq!(
            (
                record.open,
                record.reason_code.as_str(),
                record.owner_file,
                record.fallback
            ),
            (Opened::Cold, label, true, true)
        );
        assert_eq!(record.session, Some(tenure.volume.session()));
        assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
        let get = Request {
            op: Op::Get,
            ..requests[0]
        };
        let again = [get, requests[0], get];
        let read = drive_with(&mut rig, dir, &mut tenure, run, &again);
        assert_eq!(
            read,
            [Outcome::Miss, Outcome::Acked, Outcome::Hit],
            "{label}"
        );
        stop(&mut rig, tenure).unwrap();

        let storages = Storages::default();
        let (next, tenure) = open(&mut rig, scratch.path(), &shape, &storages);
        let one = next.session.unwrap() - record.session.unwrap();
        assert_eq!(record.session.unwrap() - file.session, 2 * one, "{label}");
        stop(&mut rig, tenure.unwrap()).unwrap();
    }
}

/// A get counts as a hit only with the pattern's bytes: the same records read under another seed each read `error`, and so does each get once every payload byte on the medium is flipped.
#[test]
fn a_get_of_other_bytes_or_of_a_damaged_record_reads_error() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let gets = all(Op::Get);
    let hits = drive(&mut rig, scratch.path(), &mut tenure, &gets);
    assert!(hits.iter().all(|&outcome| outcome == Outcome::Hit));
    let newer = Request {
        version: 2,
        ..request(Op::Fill, 0)
    };
    let replaced = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[newer, request(Op::Get, 0)],
    );
    assert_eq!(replaced, [Outcome::Acked, Outcome::Hit]);
    let other = drive_under(&mut rig, scratch.path(), &mut tenure, (SEED ^ 1, &gets));
    assert!(
        other.iter().all(|&outcome| outcome == Outcome::Error),
        "{other:?}"
    );
    let prefix = shape().layout().unwrap().units as usize * crate::storage::IO_UNIT;
    for byte in &mut rig.media.borrow_mut()[prefix..shape().bytes as usize] {
        *byte ^= 0xFF;
    }
    let damaged = drive(&mut rig, scratch.path(), &mut tenure, &gets);
    assert!(
        damaged.iter().all(|&outcome| outcome == Outcome::Error),
        "{damaged:?}"
    );
    stop(&mut rig, tenure).unwrap();
}

/// An owner file's name that holds a directory reads `refused` with the code `owner-file`, with no tenure and no byte written; a failed read is never taken for an absent file. Once the name is free the open is cold with the file's removal already done.
#[test]
fn an_owner_file_that_cannot_be_read_or_removed_refuses_the_open() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let entry = scratch.path().join(state::OWNER);
    std::fs::create_dir(&entry).unwrap();
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape(), &storages);
    assert!(tenure.is_none());
    assert_eq!(
        (record.open, record.reason_code.as_str()),
        (Opened::Refused, "owner-file")
    );
    assert!(entry.is_dir());
    assert!(rig.media.borrow().iter().all(|&byte| byte == 0));
    std::fs::remove_dir(&entry).unwrap();
    let storages = Storages::default();
    let (record, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!(record.open, Opened::Cold);
    assert!(tenure.marks.retired);
    let acked = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Fill, 0)],
    );
    assert_eq!(acked, [Outcome::Acked]);
    stop(&mut rig, tenure).unwrap();
}

/// A refused attach reads `refused` with the refusing error's variant name, and two `Local`s over one tenure each acknowledge an invalidation, since the feed position belongs to the tenure.
#[test]
fn a_refused_attach_names_the_refusing_error_and_two_seams_share_one_feed() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    rig.bytes += 1;
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &shape(), &storages);
    assert!(tenure.is_none());
    assert_eq!(
        (record.open, record.reason_code.as_str()),
        (Opened::Refused, "Unaligned")
    );
    rig.bytes -= 1;
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    for key in [1, 2] {
        let invalidated = [request(Op::Invalidate, key), request(Op::Get, key)];
        let read = drive(&mut rig, scratch.path(), &mut tenure, &invalidated);
        assert_eq!(read, [Outcome::Acked, Outcome::Miss], "key {key}");
    }
    assert_eq!(tenure.marks.feed, 2);
    stop(&mut rig, tenure).unwrap();
}

/// Zeroing preserves the medium, the owner file and the soak store when it rejects a driver for a capacity mismatch.
#[test]
fn zeroing_refuses_a_driver_of_another_capacity_with_nothing_changed() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    clean_stop(&mut rig, scratch.path(), &shape(), tenure).unwrap();
    let store = scratch.path().join(crate::soak::STORE_DIR);
    std::fs::create_dir(&store).unwrap();
    let whole = rig.media.borrow().to_vec();
    let unit = crate::storage::IO_UNIT as u64;
    for bytes in [unit, shape().bytes + unit] {
        rig.bytes = bytes;
        let cut = zero(&mut rig, scratch.path(), &shape()).unwrap_err();
        assert_eq!(cut.what, format!("capacity {bytes}"));
        assert!(rig.media.borrow()[..] == whole[..], "{bytes}");
        let owner = state::read(scratch.path(), state::OWNER).unwrap();
        assert!(owner.is_some() && store.is_dir(), "{bytes}");
    }
}

fn together<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    tenure: &mut Tenure<'_, 'a, Capped<SimDisk>>,
    (shape, requests): (&Shape, &[Request]),
) -> Vec<Outcome> {
    let mut ops = Local::new(rig, dir, tenure, SEED, &shape.classes).expect("a reader");
    let mut outcomes: Vec<_> = (requests.iter().enumerate())
        .map(|(id, request)| ops.start(id as u64, *request))
        .collect();
    assert_eq!(outcomes, vec![None; requests.len()]);
    let mut ended = Vec::new();
    for _ in 0..65536 {
        if ops.in_flight() == 0 {
            break;
        }
        ops.step(&mut ended);
        for (id, outcome) in ended.drain(..) {
            assert_eq!(outcomes[id as usize].replace(outcome), None, "id {id}");
        }
    }
    (outcomes.into_iter())
        .map(|outcome| outcome.expect("ended"))
        .collect()
}

#[test]
fn a_tenure_holds_as_many_fills_in_flight_as_its_concurrency() {
    let wide = Shape {
        concurrency: 8,
        ..shape()
    };
    let scratch = Scratch::new();
    let arena = wide.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, wide.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &wide, &storages);
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fills: Vec<_> = (0..8).map(|key| request(Op::Fill, key)).collect();
    let acked = together(&mut rig, scratch.path(), &mut tenure, (&wide, &fills));
    assert_eq!(acked, [Outcome::Acked; 8]);
    let gets = [request(Op::Get, 1); 8];
    let hits = together(&mut rig, scratch.path(), &mut tenure, (&wide, &gets));
    assert_eq!(hits, [Outcome::Hit; 8]);
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn a_fill_that_failed_returns_its_record_at_the_next_poll() {
    let narrow = Shape { keys: 2, ..shape() };
    let scratch = Scratch::new();
    let arena = narrow.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, narrow.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &narrow, &storages);
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fills: Vec<_> = (0..12).map(|key| request(Op::Fill, key)).collect();
    let ended = drive(&mut rig, scratch.path(), &mut tenure, &fills);
    let refused = ended.iter().filter(|&&outcome| outcome == Outcome::Refused);
    assert!(refused.count() > narrow.concurrency as usize, "{ended:?}");
    assert!(ended.contains(&Outcome::Acked), "{ended:?}");
    let mut ops = Local::new(&mut rig, scratch.path(), &mut tenure, SEED, &narrow.classes).unwrap();
    ops.step(&mut Vec::new());
    drop(ops);
    for key in 20..20 + u64::from(narrow.concurrency) {
        let granted = tenure.storage.begin_fill(
            &super::ops::key_bytes(key),
            crate::storage::CacheVersion(1),
            super::ops::TRIES,
            &mut super::ops::budget(),
        );
        assert!(granted.is_ok(), "key {key}: {:?}", granted.err());
    }
    stop(&mut rig, tenure).unwrap();
}

#[test]
fn an_owner_file_longer_than_the_bound_opens_cold_as_the_fallback() {
    let scratch = Scratch::new();
    let arena = shape().arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, shape().bytes);
    let storages = Storages::default();
    let (_, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    drive(&mut rig, scratch.path(), &mut tenure, &all(Op::Fill));
    let file = clean_stop(&mut rig, scratch.path(), &shape(), tenure).unwrap();
    let pad = state::OWNER_LIMIT - file.line().len();
    for (extra, expected) in [
        (0, (Opened::Warm, "Open", false)),
        (1, (Opened::Cold, "OwnerFile", true)),
    ] {
        rig.serial = format!("{}{}", super::sim::SERIAL, "a".repeat(pad + extra));
        let line = OwnerFile {
            serial: rig.serial.clone(),
            ..file.clone()
        }
        .line();
        assert_eq!(line.len(), state::OWNER_LIMIT + extra);
        state::publish(scratch.path(), state::OWNER, line.as_bytes()).unwrap();
        let storages = Storages::default();
        let (record, tenure) = opened(&mut rig, scratch.path(), &storages);
        assert_eq!(
            (record.open, record.reason_code.as_str(), record.fallback),
            expected
        );
        stop(&mut rig, tenure).unwrap();
    }
}

#[test]
fn a_tenure_fills_as_many_objects_above_one_extent_as_its_shape_counts() {
    let body = crate::storage::EXTENT_PAYLOAD as usize;
    let large = Shape {
        bytes: 320 << 20,
        keys: 1100,
        classes: vec![Class { metadata: 64, body }],
        concurrency: 2,
    };
    assert_eq!(large.large_objects(), Ok(1101));
    let scratch = Scratch::new();
    let arena = large.arena(TestPlatform::heap(4096));
    let mut rig = Sim::new(&arena, large.bytes);
    let storages = Storages::default();
    let (record, tenure) = open(&mut rig, scratch.path(), &large, &storages);
    let mut tenure = tenure.unwrap_or_else(|| panic!("{record:?}"));
    let fills: Vec<_> = (0..1100)
        .map(|key| Request {
            class: 0,
            ..request(Op::Fill, key)
        })
        .collect();
    let mut ops = Local::new(&mut rig, scratch.path(), &mut tenure, SEED, &large.classes).unwrap();
    let mut ended = Vec::new();
    for (id, fill) in fills.iter().enumerate() {
        let mut outcome = ops.start(id as u64, *fill);
        while outcome.is_none() {
            ops.step(&mut ended);
            outcome = ended.pop().map(|(_, outcome)| outcome);
        }
        assert_eq!(outcome, Some(Outcome::Acked), "fill {id}");
    }
    drop(ops);
    stop(&mut rig, tenure).unwrap();
    let one = Shape {
        classes: vec![Class {
            metadata: 64,
            body: body - 64,
        }],
        ..large.clone()
    };
    assert_eq!(one.large_objects(), Ok(0));
    let short = Shape {
        bytes: 64 << 20,
        ..large
    };
    let prefix = short.layout().unwrap().units * crate::storage::IO_UNIT as u64;
    let held = (short.bytes - prefix) / crate::storage::EXTENT_PAYLOAD;
    assert!(held < 1101);
    assert_eq!(short.large_objects(), Ok(held));
}
