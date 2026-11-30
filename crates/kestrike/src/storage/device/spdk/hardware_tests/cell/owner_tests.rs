//! The owner over the simulated disk: each state of the owner file, a refused session, an invalidation and zeroing.

use super::ops::{Class, Local, Op, Ops, Outcome, Request};
use super::owner::{
    OpenRecord, Opened, OwnerFile, Shape, Storages, Tenure, clean_stop, open, stop, zero,
};
use super::sim::Sim;
use super::state;
use crate::storage::owner_fixture::TestPlatform;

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

fn drive<'a>(
    rig: &mut Sim<'a>,
    dir: &std::path::Path,
    tenure: &mut Tenure<'_, 'a, <Sim<'a> as crate::storage::warm_cycle::Rig<'a>>::Disk>,
    requests: &[Request],
) -> Vec<Outcome> {
    let shape = shape();
    let mut ops = Local::new(
        rig,
        dir,
        tenure.storage,
        &mut tenure.volume,
        SEED,
        &shape.classes,
    )
    .expect("a reader");
    let mut outcomes = vec![None; requests.len()];
    let mut ended = Vec::new();
    for (id, request) in requests.iter().enumerate() {
        outcomes[id] = ops.start(id as u64, *request);
        for _ in 0..1 << 16 {
            if outcomes[id].is_some() {
                break;
            }
            ops.step(&mut ended);
            for (id, outcome) in ended.drain(..) {
                outcomes[id as usize] = Some(outcome);
            }
        }
    }
    assert_eq!(ops.in_flight(), 0, "{outcomes:?} {}", ops.describe());
    outcomes
        .into_iter()
        .map(|outcome| outcome.expect("ended"))
        .collect()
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

/// A warm tenure's fill is refused for the history a warm load requires, so the owner file stands and the next open is warm again; a cold tenure that opened beside a standing owner file removes it before its first acknowledgment, so the open behind that tenure finds no owner file and is cold.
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
    for _ in 0..2 {
        let storages = Storages::default();
        let (warm, mut tenure) = opened(&mut rig, scratch.path(), &storages);
        assert_eq!(warm.open, Opened::Warm);
        let refused = drive(&mut rig, scratch.path(), &mut tenure, &fresh);
        assert_eq!(refused, [Outcome::Refused]);
        assert!(state::read(scratch.path(), state::OWNER).unwrap().is_some());
        stop(&mut rig, tenure).unwrap();
    }

    rig.serial = "vol0another".to_owned();
    let storages = Storages::default();
    let (fallback, mut tenure) = opened(&mut rig, scratch.path(), &storages);
    assert_eq!((fallback.open, fallback.fallback), (Opened::Cold, true));
    let hit = drive(
        &mut rig,
        scratch.path(),
        &mut tenure,
        &[request(Op::Get, 0)],
    );
    assert_eq!(
        hit,
        [Outcome::Miss],
        "a cold open trusts nothing the device holds"
    );
    assert!(state::read(scratch.path(), state::OWNER).unwrap().is_some());
    let acked = drive(&mut rig, scratch.path(), &mut tenure, &fresh);
    assert_eq!(acked, [Outcome::Acked]);
    assert_eq!(state::read(scratch.path(), state::OWNER).unwrap(), None);
    stop(&mut rig, tenure).unwrap();

    rig.serial = file.serial;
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
        (file.line().replace("\"form\":1", "\"form\":2"), "OwnerFile"),
        (format!("{} ", file.line()), "OwnerFile"),
    ] {
        state::publish(scratch.path(), state::OWNER, text.as_bytes()).unwrap();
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
    assert!(rig.media.borrow()[..prefix].iter().any(|&byte| byte != 0));

    zero(&mut rig, scratch.path(), &shape()).unwrap();
    assert!(rig.media.borrow()[..prefix].iter().all(|&byte| byte == 0));
    assert!(rig.media.borrow()[prefix..].iter().any(|&byte| byte != 0));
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
