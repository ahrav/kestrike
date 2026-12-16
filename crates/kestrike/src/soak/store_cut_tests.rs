//! Each case reconstructs a power-cut state from snapshots taken before and after one store operation, then calls
//! `volume_open` on that state.
//!
//! - SlotCut: a cut inside an exact-version write leaves the written slot with any leading part of its new bytes,
//!   beside the intact record. The open returns the record from before the write or the written one, under a
//!   session epoch above every epoch a run was given up to the write. Where the whole slot landed, the open
//!   returns the written record
//!   (`each_landing_of_a_slot_write_opens_on_the_record_before_or_behind_it_under_a_higher_session`).
//! - FirstRunCut: a cut behind each create of a first run, with or without the next file's staging file, leaves a
//!   store that the open completes
//!   (`a_first_run_cut_behind_each_create_opens_and_gives_the_first_session`).
//! - SETTLED-READ of the store: a hold's first read of a record file writes the slot it returns back once, with
//!   the same bytes, and a hold that created or wrote the file reads it with no write
//!   (`a_hold_s_first_read_of_a_record_writes_its_slot_back_once_with_the_same_bytes`).

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::super::*;
use super::{Held, lock, remove, state};
use crate::failover::records::LabelState;
use crate::storage::FormatId;

const VOLUME: &str = "vol-0a";

type Files = BTreeMap<String, Vec<u8>>;

type Named = (String, Vec<u8>);

/// The files a cut leaves, the name and bytes of the file the open stages next, and whether the bump's slot landed.
type Cut<'a> = (Vec<Named>, Option<(&'a str, &'a [u8])>, bool);

fn files(state: &Path) -> Files {
    fs::read_dir(state.join(STORE_DIR))
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            (name, fs::read(entry.path()).unwrap())
        })
        .collect()
}

/// `volume_open` requires mode `0600` for records and the watermark.
fn put(state: &Path, held: &Files) {
    use std::os::unix::fs::OpenOptionsExt;
    let store = state.join(STORE_DIR);
    for entry in fs::read_dir(&store).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    for (name, bytes) in held {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(store.join(name))
            .unwrap();
        std::io::Write::write_all(&mut file, bytes).unwrap();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    version: u64,
    epoch: u32,
    label: Option<LabelState>,
}

fn open(lock: &mut Held) -> Result<(Seen, Opened), String> {
    let opened = volume_open(lock, VOLUME, Reach::Instance)?;
    let read = opened.read.read();
    let seen = Seen {
        version: read.version().get(),
        epoch: opened.session.epoch().get(),
        label: read.value().label.map(|label| label.state),
    };
    Ok((seen, opened))
}

struct Step {
    what: &'static str,
    before: Files,
    behind: Files,
    version: u64,
    label: (Option<LabelState>, Option<LabelState>),
}

fn life(state: &Path, lock: &mut Held) -> (Files, u32, Vec<Step>) {
    let mut steps = Vec::new();
    let (first, opened) = open(lock).unwrap();
    let created = files(state);
    let Opened {
        session,
        mut client,
        read,
    } = opened;
    let id = FormatId([0x70; 16]);
    let mut enrolled = read.into_enrolled();
    let mut before = created.clone();
    for (what, wanted) in [
        ("the pending label", LabelState::Pending),
        ("the label's commit", LabelState::Committed),
    ] {
        let held = enrolled.read().value().label.map(|label| label.state);
        enrolled = match wanted {
            LabelState::Pending => client.label_pending(&enrolled, &session, id).unwrap(),
            LabelState::Committed => client.label_commit(&enrolled, &session, id).unwrap(),
        };
        let behind = files(state);
        steps.push(Step {
            what,
            before: std::mem::replace(&mut before, behind.clone()),
            behind,
            version: enrolled.read().version().get(),
            label: (held, Some(wanted)),
        });
    }
    drop(client);
    let (second, opened) = open(lock).unwrap();
    drop(opened);
    let behind = files(state);
    steps.push(Step {
        what: "the second run's bump",
        before,
        behind,
        version: second.version,
        label: (Some(LabelState::Committed), Some(LabelState::Committed)),
    });
    (created, first.epoch, steps)
}

/// The files a cut inside `step`'s write leaves, each with whether the written slot landed whole: the record
/// file with the first `n` bytes of its changed range new, beside the watermark from before the write, and the
/// whole slot beside the watermark from behind the write. `n` takes every length through the slot's head and
/// every eighth length behind it.
fn landings(step: &Step) -> Vec<(Files, bool)> {
    let name = "shard-1";
    let (before, behind) = (&step.before[name], &step.behind[name]);
    assert_eq!(
        before.len(),
        behind.len(),
        "{}: the record file's length",
        step.what
    );
    let differs = |at: &usize| before[*at] != behind[*at];
    let low = (0..before.len()).find(differs).expect("a changed byte");
    let high = (0..before.len()).rfind(differs).expect("a changed byte") + 1;
    let mut out = Vec::new();
    let span = high - low;
    for landed in (0..=span).filter(|n| *n <= 2 * SLOT_HEAD || n % 8 == 0 || *n == span) {
        let mut record = before.clone();
        record[low..low + landed].copy_from_slice(&behind[low..low + landed]);
        let mut held = step.before.clone();
        held.insert(name.to_owned(), record);
        out.push((held, landed == span));
    }
    out.push((step.behind.clone(), true));
    out
}

#[test]
fn each_landing_of_a_slot_write_opens_on_the_record_before_or_behind_it_under_a_higher_session() {
    let state = state("slot-cut");
    let mut lock = lock(&state);
    let (_, given, steps) = life(&state, &mut lock);
    let mut opens = 0;
    for step in &steps {
        let (mut kept, mut written) = (0, 0);
        for (held, whole) in landings(step) {
            put(&state, &held);
            let (seen, opened) = open(&mut lock)
                .unwrap_or_else(|refused| panic!("{}, whole={whole}: {refused}", step.what));
            drop(opened);
            opens += 1;
            let found = seen.version - 1;
            let label = if found == step.version {
                written += 1;
                step.label.1
            } else {
                kept += 1;
                step.label.0
            };
            assert!(
                (found == step.version || (!whole && found == step.version - 1))
                    && seen.label == label
                    && seen.epoch > given,
                "{}, whole={whole}: the open found version {found} of {} with {seen:?} behind epoch {given}",
                step.what,
                step.version
            );
        }
        assert!(
            kept > 0 && written > 0,
            "{}: {kept} landings kept the record and {written} held the written one",
            step.what
        );
    }
    assert!(opens > 300, "{opens} landings were opened");
    drop(lock);
    remove(&state);
}

#[test]
fn a_first_run_cut_behind_each_create_opens_and_gives_the_first_session() {
    let state = state("first-run-cut");
    let mut lock = lock(&state);
    let raised = std::rc::Rc::new(std::cell::RefCell::new(None));
    let (at_bump, watermark) = (
        std::rc::Rc::clone(&raised),
        state.join(STORE_DIR).join("watermark"),
    );
    LOADED.set(Some(Box::new(move || {
        *at_bump.borrow_mut() = Some(fs::read(&watermark).unwrap());
    })));
    let (created, given, _) = life(&state, &mut lock);
    let marked = raised.take().expect("the first bump's write ran the hook");
    let shard = &created["shard-1"];
    let len = u32::from_be_bytes(shard[8..12].try_into().unwrap()) as usize;
    let unmarked = Watermark::default().encode();
    let file = |name: &str, bytes: &[u8]| (name.to_owned(), bytes.to_vec());
    let page = file("page-1-0", &created["page-1-0"]);
    let first_slot = &shard[..SLOT_HEAD + len];
    // One cut behind each create and each write of the first open, in the order the open makes them.
    let cuts: [Cut<'_>; 7] = [
        (vec![], Some(("watermark.tmp", unmarked.as_slice())), false),
        (
            vec![file("watermark", &unmarked)],
            Some(("page-1-0.tmp", page.1.as_slice())),
            false,
        ),
        (
            vec![file("watermark", &unmarked), page.clone()],
            Some(("shard-1.tmp", first_slot)),
            false,
        ),
        (
            vec![
                file("watermark", &unmarked),
                page.clone(),
                file("shard-1", first_slot),
            ],
            None,
            false,
        ),
        (
            vec![
                file("watermark", &marked),
                page.clone(),
                file("shard-1", first_slot),
            ],
            None,
            false,
        ),
        (
            vec![
                file("watermark", &marked),
                page.clone(),
                file("shard-1", shard),
            ],
            None,
            true,
        ),
        (created.clone().into_iter().collect(), None, true),
    ];
    let mut opens = 0;
    for (at, (held, staged, bumped)) in cuts.iter().enumerate() {
        let staged_forms: Vec<Option<(&str, Vec<u8>)>> = match staged {
            None => vec![None],
            Some((name, bytes)) => vec![
                None,
                Some((*name, Vec::new())),
                Some((*name, bytes[..bytes.len() / 2].to_vec())),
                Some((*name, bytes.to_vec())),
            ],
        };
        for staged in staged_forms {
            let mut cut: Files = held.iter().cloned().collect();
            if let Some((name, bytes)) = &staged {
                cut.insert((*name).to_owned(), bytes.clone());
            }
            put(&state, &cut);
            let (seen, opened) = open(&mut lock)
                .unwrap_or_else(|refused| panic!("cut {at}, staged {staged:?}: {refused}"));
            drop(opened);
            opens += 1;
            let wanted = if *bumped { (3, given + 2) } else { (2, given) };
            let names: Vec<String> = files(&state).into_keys().collect();
            assert_eq!(
                ((seen.version, seen.epoch), names),
                (
                    wanted,
                    ["page-1-0", "shard-1", "watermark"]
                        .map(str::to_owned)
                        .to_vec()
                ),
                "cut {at}, staged {:?}",
                staged.as_ref().map(|(name, bytes)| (name, bytes.len()))
            );
        }
    }
    assert_eq!(opens, 16);
    drop(lock);
    remove(&state);
}

#[test]
fn a_hold_s_first_read_of_a_record_writes_its_slot_back_once_with_the_same_bytes() {
    let state = state("settled-read");
    let mut lock = lock(&state);
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let start = SETTLES.get();
    let (_, opened) = open(&mut lock).unwrap();
    let mut client = opened.client;
    for _ in 0..3 {
        client.read::<ShardRecord>(key).unwrap();
    }
    drop(client);
    let creating = SETTLES.get() - start;
    let (_, opened) = open(&mut lock).unwrap();
    let mut client = opened.client;
    for _ in 0..3 {
        client.read::<ShardRecord>(key).unwrap();
    }
    drop(client);
    let reopening = SETTLES.get() - start - creating;
    let held = files(&state);
    let (dir, owner) = store_dir(&lock).unwrap();
    let mut store = LocalStore { dir, owner };
    let first = store.read(&key).unwrap().expect("the shard record");
    let reading = SETTLES.get() - start - creating - reopening;
    let again = store.read(&key).unwrap().expect("the shard record");
    let rereading = SETTLES.get() - start - creating - reopening - reading;
    assert_eq!(
        (
            creating,
            reopening,
            reading,
            rereading,
            first == again,
            files(&state) == held
        ),
        (0, 1, 1, 0, true, true),
        "(write-backs of the hold that created the record, of the next hold's open and reads, of a third \
         hold's first read and of its second, the two reads agree, the store's bytes behind the write-back)"
    );
    drop(lock);
    remove(&state);
}
