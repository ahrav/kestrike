//! The tests model a failed slot data sync that leaves the slot's pages clean.
//!
//! The model uses the store's slot hook to track each record file's device image:
//!
//! - A slot write that returned makes the pages covering the bytes it wrote dirty.
//! - A data sync that passes copies each dirty page of its file into the device image and leaves the page clean.
//! - An injected sync failure returns `EIO`, preserves the file's device image, and leaves its pages clean.
//! - A cut leaves each record file with the bytes of its device image, beside the watermark with the bytes it has
//!   in the store directory at that step.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::super::*;
use super::{Held, lock, owner, remove, state};
use crate::failover::attachments::InstanceId;
use crate::failover::records::{Execution, Label, LabelState, Record, TenureBinding};
use crate::storage::FormatId;

const VOLUME: &str = "vol-0a";
const RECORD: &str = "shard-1";
const PAGE: u64 = 4096;
const UNKNOWN: &str = "soak store: Unknown";
const REGRESSION: &str = "soak store: shard 1 fell below or reused the mark its watermark holds (Regression(Value(Shard(Shard(1))))); restore the soak store that last attached this volume, or bind a replacement volume into a new state directory";

thread_local! {
    static UNWRITTEN: Cell<bool> = const { Cell::new(false) };
    static SHORT: Cell<bool> = const { Cell::new(false) };
    static OTHER: Cell<bool> = const { Cell::new(false) };
    static BOUND: Cell<bool> = const { Cell::new(false) };
    static EMPTY: Cell<u32> = const { Cell::new(0) };
    static SKIPPED: Cell<bool> = const { Cell::new(false) };
}

pub(in crate::soak::store) fn returned(item: Item) -> Item {
    let shard = ShardRecord::decode(&item.value)
        .ok()
        .filter(|_| OTHER.get() || BOUND.get());
    let Some(mut shard) = shard else {
        return item;
    };
    if OTHER.get() {
        shard.label = Some(Label {
            state: LabelState::Pending,
            id: FormatId([0x72; 16]),
        });
    }
    if BOUND.get() {
        shard.binding = Some(TenureBinding {
            instance: InstanceId::new("i-0123456789abcdef0").unwrap(),
            execution: Execution::new(*b"incarn-7"),
        });
    }
    Item {
        version: item.version,
        value: shard.encode(),
    }
}

/// On the calling thread, `planted()` selects the negative control's sync-only `read_settled` path.
pub(in crate::soak::store) fn planted() -> bool {
    UNWRITTEN.get()
}

pub(in crate::soak::store) fn unsynced() -> bool {
    SKIPPED.get()
}

/// Under [`Plant::short`] on the calling thread, `shortened` returns the first `min(bytes.len(), PAGE as usize)`
/// bytes, which `write_slot` then writes after its slot hook heard the whole length.
pub(in crate::soak::store) fn shortened(bytes: &[u8]) -> &[u8] {
    if let Some(left) = EMPTY.get().checked_sub(1) {
        EMPTY.set(left);
        return &[];
    }
    match SHORT.get() {
        true => &bytes[..bytes.len().min(PAGE as usize)],
        false => bytes,
    }
}

struct Plant;

impl Plant {
    fn set() -> Self {
        UNWRITTEN.set(true);
        Self
    }

    fn short() -> Self {
        SHORT.set(true);
        Self
    }

    fn other() -> Self {
        OTHER.set(true);
        Self
    }

    fn bound() -> Self {
        BOUND.set(true);
        Self
    }

    fn empty() -> Self {
        EMPTY.set(1);
        Self
    }

    fn unsynced() -> Self {
        SKIPPED.set(true);
        Self
    }
}

impl Drop for Plant {
    fn drop(&mut self) {
        UNWRITTEN.set(false);
        SHORT.set(false);
        OTHER.set(false);
        BOUND.set(false);
        EMPTY.set(0);
        SKIPPED.set(false);
    }
}

fn unhooked() {
    drop(SLOT_STEPS.take());
    drop(SLOT_WROTE.take());
    drop(SLOT_SYNCED.take());
}

type Files = BTreeMap<String, Vec<u8>>;

struct Image {
    _file: File,
    device: Vec<u8>,
    /// Page numbers written since the file's last data sync.
    dirty: BTreeSet<u64>,
}

struct Model {
    store: PathBuf,
    /// Each image keeps its record file open, reserving the inode number for the image's lifetime.
    images: BTreeMap<u64, Image>,
    /// The record version whose slot write's data sync the model fails once.
    fails: Option<u64>,
    /// Each data sync the model failed, by the version it failed at.
    failed: Vec<u64>,
    heard: Vec<SlotStep>,
    /// While `Some`, the store directory's files ahead of each step heard.
    cuts: Option<Vec<Files>>,
}

fn bytes_of(file: &File) -> Vec<u8> {
    let mut bytes = vec![0; usize::try_from(file.metadata().unwrap().len()).unwrap()];
    file.read_exact_at(&mut bytes, 0).unwrap();
    bytes
}

pub(super) fn record_of(file: &File) -> Option<Item> {
    let held = |at| read_slot(file, at).unwrap();
    let slots = [0, SECOND].into_iter().filter_map(held);
    slots.reduce(|kept, item| match item.version > kept.version {
        true => item,
        false => kept,
    })
}

fn version_of(file: &File) -> u64 {
    record_of(file).map_or(0, |item| item.version.get())
}

impl Model {
    fn over(store: &Path) -> Rc<RefCell<Self>> {
        let model = Rc::new(RefCell::new(Self {
            store: store.to_owned(),
            images: BTreeMap::new(),
            fails: None,
            failed: Vec::new(),
            heard: Vec::new(),
            cuts: None,
        }));
        let hears = Rc::clone(&model);
        SLOT_STEPS.set(Some(Box::new(move |file, step| {
            hears.borrow_mut().hear(file, step)
        })));
        let writes = Rc::clone(&model);
        SLOT_WROTE.set(Some(Box::new(move |file, at, len| {
            writes.borrow_mut().wrote(file, at, len);
        })));
        let syncs = Rc::clone(&model);
        SLOT_SYNCED.set(Some(Box::new(move |file| {
            syncs.borrow_mut().synced(file);
        })));
        model
    }

    fn synced(&mut self, file: &File) {
        let image = self.images.get_mut(&file.metadata().unwrap().ino());
        let image = image.expect("the slot hook heard the sync ahead of it");
        let bytes = bytes_of(file);
        for page in std::mem::take(&mut image.dirty) {
            let from = usize::try_from(page * PAGE).unwrap().min(bytes.len());
            let to = (from + PAGE as usize).min(bytes.len());
            if image.device.len() < to {
                image.device.resize(to, 0);
            }
            image.device[from..to].copy_from_slice(&bytes[from..to]);
        }
    }

    fn wrote(&mut self, file: &File, at: u64, len: usize) {
        let image = self.images.get_mut(&file.metadata().unwrap().ino());
        let image = image.expect("the slot hook heard the write ahead of it");
        if let Some(last) = u64::try_from(len).unwrap().checked_sub(1) {
            image.dirty.extend(at / PAGE..=(at + last) / PAGE);
        }
    }

    fn hear(&mut self, file: &File, step: SlotStep) -> io::Result<()> {
        let cut = self.cut();
        if let Some(cuts) = &mut self.cuts {
            cuts.push(cut);
        }
        self.heard.push(step);
        let image = self
            .images
            .entry(file.metadata().unwrap().ino())
            .or_insert_with(|| Image {
                _file: file.try_clone().unwrap(),
                device: bytes_of(file),
                dirty: BTreeSet::new(),
            });
        match step {
            SlotStep::Write { .. } => {}
            SlotStep::Sync => {
                let version = version_of(file);
                if !image.dirty.is_empty() && self.fails == Some(version) {
                    image.dirty.clear();
                    self.fails = None;
                    self.failed.push(version);
                    return Err(io::Error::from_raw_os_error(libc::EIO));
                }
            }
        }
        Ok(())
    }

    /// A cut captures the store's file names and modeled contents before `hear` applies the incoming `SlotStep`.
    fn cut(&self) -> Files {
        fs::read_dir(&self.store)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let name = entry.file_name().into_string().unwrap();
                let bytes = match self.images.get(&entry.metadata().unwrap().ino()) {
                    Some(image) => image.device.clone(),
                    None => fs::read(entry.path()).unwrap(),
                };
                (name, bytes)
            })
            .collect()
    }
}

fn put(store: &Path, held: &Files) {
    for entry in fs::read_dir(store).unwrap() {
        fs::remove_file(entry.unwrap().path()).unwrap();
    }
    for (name, bytes) in held {
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(store.join(name))
            .unwrap();
        file.write_all_at(bytes, 0).unwrap();
    }
}

fn open(lock: &mut Held, reach: Reach) -> Result<Opened, String> {
    volume_open(lock, VOLUME, reach)
}

fn life(lock: &mut Held, reach: Reach) -> Result<(), String> {
    let Opened {
        session,
        mut client,
        read,
        ..
    } = open(lock, reach)?;
    if reach != Reach::Shared {
        let failed = |error: StoreError| format!("soak store: {error:?}");
        let id = FormatId([0x70; 16]);
        let pending = client
            .label_pending(&read.into_enrolled(), &session, id)
            .map_err(failed)?;
        client
            .label_commit(&pending, &session, id)
            .map_err(failed)?;
    }
    drop(client);
    open(lock, reach)?;
    open(lock, reach).map(drop)
}

/// [`life`] writes these record versions to slots for each reach.
const LIVES: [(Reach, std::ops::RangeInclusive<u64>); 3] = [
    (Reach::Instance, 2..=6),
    (Reach::Attached, 2..=6),
    (Reach::Shared, 2..=4),
];

fn relabel(record: &Path, version: u64) {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(record)
        .unwrap();
    for at in [0, SECOND] {
        let held = read_slot(&file, at).unwrap();
        let Some(mut item) = held.filter(|item| item.version.get() == version) else {
            continue;
        };
        let mut shard = ShardRecord::decode(&item.value).unwrap();
        shard.label = Some(Label {
            state: LabelState::Pending,
            id: FormatId([0x71; 16]),
        });
        item.value = shard.encode();
        file.write_all_at(&slot(at, &item), at).unwrap();
    }
}

/// `unheld` fails the data sync of the slot write of `version` in a [`life`] on `reach` and runs the next open. It
/// returns one line for each cut of that open whose watermark marks a version above the device image's, or whose
/// store the following open refuses, or whose device image holds at `version` another item than the record file
/// held in the page cache behind the failed sync. It returns one more line for each open whose returned record
/// differs from the bump of the record it read: the next open against the record file behind the failed sync, and
/// each cut's open against the cut's device image. With [`Altered::Relabelled`], each cut's record at `version`
/// first takes another label under the same version. With [`Altered::Returned`], the next open and each cut's open
/// run under [`Plant::other`].
/// With [`Altered::Bound`], the same opens run under [`Plant::bound`]. With [`Altered::Empty`], the next open runs
/// under [`Plant::empty`], which drops every byte of the first slot write.
fn unheld(reach: Reach, version: u64, altered: Altered) -> Vec<String> {
    let state = state("failed-sync");
    let store = state.join(STORE_DIR);
    let mut lock = lock(&state);
    let model = Model::over(&store);
    model.borrow_mut().fails = Some(version);
    let ended = life(&mut lock, reach).unwrap_err();
    assert_eq!(
        (ended.starts_with(UNKNOWN), model.borrow().failed.clone()),
        (true, vec![version]),
        "premise: the write of version {version} ends unknown at its failed data sync"
    );
    let failed = record_of(&File::open(store.join(RECORD)).unwrap());
    let failed = failed.expect("premise: the record file holds a record behind the failed sync");
    assert_eq!(
        failed.version.get(),
        version,
        "premise: the page cache holds the record at version {version} behind the failed sync"
    );
    model.borrow_mut().cuts = Some(Vec::new());
    let plant = match altered {
        Altered::Returned => Some(Plant::other()),
        Altered::Bound => Some(Plant::bound()),
        Altered::Empty => Some(Plant::empty()),
        Altered::Unsynced => Some(Plant::unsynced()),
        Altered::Unaltered | Altered::Relabelled => None,
    };
    let next = open(&mut lock, reach).map(|opened| opened.read.read().clone());
    let mut cuts = model.borrow_mut().cuts.take().unwrap();
    cuts.push(model.borrow().cut());
    unhooked();
    let next = next.expect("premise: the run behind the failed sync opens");
    cuts.dedup();
    let shard = Shard::new(SHARD).unwrap();
    let (mut found, mut marks) = (Vec::new(), BTreeSet::new());
    if !bumps(&next, &failed) {
        found.push(format!(
            "the open behind the failed sync returned another record than the bump of the record the file held: {next:?}"
        ));
    }
    for (at, cut) in cuts.iter().enumerate() {
        put(&store, cut);
        if altered == Altered::Relabelled {
            relabel(&store.join(RECORD), version);
        }
        let marked = Watermark::decode(&cut["watermark"])
            .unwrap()
            .shard_mark(shard)
            .map_or(0, |(version, _)| version.get());
        let device = record_of(&File::open(store.join(RECORD)).unwrap());
        let held = device.as_ref().map_or(0, |item| item.version.get());
        let other = held == version && device.as_ref() != Some(&failed);
        marks.insert(marked);
        let returned = open(&mut lock, reach).map(|opened| opened.read.read().clone());
        let reopened = returned.as_ref().map(drop).map_err(String::clone);
        if marked > held || reopened.is_err() {
            found.push(format!(
                "cut {at}: the watermark marks version {marked} and the device holds version {held}; the next open: {reopened:?}"
            ));
        } else if other {
            found.push(format!(
                "cut {at}: the device holds another item at version {version} than the record file held behind the failed sync; the next open: {reopened:?}"
            ));
        }
        let bumped = returned.is_ok_and(|read| device.is_some_and(|held| bumps(&read, &held)));
        if reopened.is_ok() && !bumped {
            found.push(format!(
                "cut {at}: the open returned another record than the bump of the record the device image holds"
            ));
        }
    }
    drop(plant);
    assert!(
        marks.contains(&version),
        "premise: a cut follows the raise of the mark to version {version}: {marks:?}"
    );
    drop(lock);
    remove(&state);
    found
}

#[derive(Clone, Copy, PartialEq)]
enum Altered {
    Unaltered,
    Relabelled,
    Returned,
    Bound,
    Empty,
    Unsynced,
}

/// `bumps` holds when `opened` stands one version above `read` and equals `read`'s shard record with `E` raised by
/// one. The expected record keeps `read`'s binding, as the plain bump of the open does.
fn bumps(opened: &crate::storage::store::Read<ShardRecord>, read: &Item) -> bool {
    let Ok(held) = ShardRecord::decode(&read.value) else {
        return false;
    };
    let bumped = ShardRecord {
        attempts: held.attempts + 1,
        ..held
    };
    Some(opened.version()) == read.version.next() && *opened.value() == bumped
}

/// After a slot write's data sync fails, the watermark at each cut of the next run stays at or below the record
/// version in the device image, and the open over the cut accepts the store.
#[test]
fn each_cut_behind_a_failed_slot_sync_leaves_a_mark_the_device_holds_and_opens_again() {
    let mut found = Vec::new();
    for (reach, versions) in LIVES {
        for version in versions {
            let cuts = unheld(reach, version, Altered::Unaltered);
            let named = |cut| format!("{reach:?}, the write of version {version}, {cut}");
            found.extend(cuts.into_iter().map(named));
        }
    }
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn negative_control_a_store_that_skips_its_data_sync_marks_a_version_the_device_lacks() {
    for (reach, versions) in LIVES {
        for version in versions {
            let found = unheld(reach, version, Altered::Unsynced);
            let wanted = format!(
                "the watermark marks version {} and the device holds version {version}; the next open: Err({REGRESSION:?})",
                version + 1
            );
            assert!(
                found.iter().any(|cut| cut.ends_with(&wanted)),
                "{reach:?}, the write of version {version}: {found:?}"
            );
        }
    }
}

/// Negative control: `Plant::set()` makes `read_settled` treat a record-file sync as sufficient to settle the read.
#[test]
fn negative_control_a_settling_read_that_only_syncs_marks_a_version_the_device_lacks() {
    for (reach, versions) in LIVES {
        for version in versions {
            let _plant = Plant::set();
            let found = unheld(reach, version, Altered::Unaltered);
            let wanted = format!(
                "the watermark marks version {version} and the device holds version {}; the next open: Err({REGRESSION:?})",
                version - 1
            );
            assert!(
                found.iter().any(|cut| cut.ends_with(&wanted)),
                "{reach:?}, the write of version {version}: {found:?}"
            );
        }
    }
}

/// Negative control: a cut whose record carries another label at the failed version passes the version comparison
/// and the next open, so only the item comparison of `unheld` reports it.
#[test]
fn negative_control_a_cut_that_holds_another_label_at_the_failed_version_is_reported_by_its_item() {
    let found = unheld(Reach::Instance, 3, Altered::Relabelled);
    let wanted = "the device holds another item at version 3 than the record file held behind the failed sync; the next open: Ok(())";
    assert!(
        !found.is_empty() && found.iter().all(|cut| cut.ends_with(wanted)),
        "{found:?}"
    );
}

#[test]
fn negative_control_a_read_that_returns_another_payload_than_the_slot_it_wrote_back_is_reported_by_the_open()
 {
    let found = unheld(Reach::Instance, 3, Altered::Returned);
    let wanted = "the open behind the failed sync returned another record than the bump of the record the file held";
    assert!(
        found.iter().any(|line| line.starts_with(wanted)),
        "{found:?}"
    );
}

#[test]
fn negative_control_a_read_that_returns_another_binding_at_the_same_version_is_reported_by_the_open()
 {
    let found = unheld(Reach::Instance, 3, Altered::Bound);
    let wanted = "the open behind the failed sync returned another record than the bump of the record the file held";
    assert!(
        found.iter().any(|line| line.starts_with(wanted)),
        "{found:?}"
    );
}

#[test]
fn negative_control_a_slot_write_that_writes_no_byte_marks_a_version_the_device_lacks() {
    let found = unheld(Reach::Instance, 3, Altered::Empty);
    let wanted = format!(
        "the watermark marks version 4 and the device holds version 3; the next open: Err({REGRESSION:?})"
    );
    assert!(found.iter().any(|cut| cut.ends_with(&wanted)), "{found:?}");
}

/// A store value's first read of a record replaces the record's file with a synced copy. The first read after a
/// write returned `Unknown` or `NotCommitted`, or after a read failed, writes the current slot back once. A read
/// after the store's own committed write, and each repeated read, runs one sync.
#[test]
fn a_store_renews_a_record_on_its_first_read_and_writes_a_slot_back_behind_each_write_or_read_that_failed()
 {
    let state = state("settled-read");
    let image = super::state("settled-read-device");
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let model = Model::over(&state);
    let heard = || std::mem::take(&mut model.borrow_mut().heard);
    let told = |item: Item| (item.version.get(), String::from_utf8(item.value).unwrap());
    let device = || {
        put(&image, &model.borrow().cut());
        record_of(&File::open(image.join(RECORD)).unwrap()).map(told)
    };
    let value = |text: &str| text.as_bytes().to_vec();
    let exact = |expect: u64, text: &str| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: value(text),
    };
    let (sync, len) = (SlotStep::Sync, SLOT_HEAD + 3);
    let wrote = |at| SlotStep::Write { at, len };
    let read = |store: &mut LocalStore| store.read(&key).map(|item| item.map(told));
    let mut seen = Vec::new();

    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let created = store.write(&key, &Write::Create(value("one")));
    seen.push(("create", format!("{created:?}"), heard()));
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));
    let written = store.write(&key, &exact(1, "two"));
    seen.push(("write", format!("{written:?}"), heard()));
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));

    let first = File::open(state.join(RECORD)).unwrap();
    let held = bytes_of(&first);
    drop(store);
    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    seen.push(("first read", format!("{:?}", read(&mut store)), heard()));
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));
    let rewritten =
        fs::read(state.join(RECORD)).unwrap() == held && first.metadata().unwrap().nlink() == 0;

    model.borrow_mut().fails = Some(3);
    let unknown = store.write(&key, &exact(2, "six"));
    seen.push(("failed sync", format!("{unknown:?}"), heard()));
    let before = device();
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));
    let behind = device();
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));

    let refused = store.write(&key, &exact(1, "ten"));
    seen.push(("refused", format!("{refused:?}"), heard()));
    model.borrow_mut().fails = Some(3);
    seen.push(("failed read", format!("{:?}", read(&mut store)), heard()));
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));

    model.borrow_mut().fails = Some(4);
    let unknown = store.write(&key, &exact(3, "abc"));
    seen.push(("failed sync", format!("{unknown:?}"), heard()));
    let unread = store.write(&key, &exact(4, "xyz"));
    seen.push(("unread base", format!("{unread:?}"), heard()));
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));

    let (record, aside) = (state.join(RECORD), state.join("aside"));
    fs::hard_link(&record, &aside).unwrap();
    seen.push(("linked read", format!("{:?}", read(&mut store)), heard()));
    fs::remove_file(&aside).unwrap();
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));
    fs::rename(&record, &aside).unwrap();
    seen.push(("absent read", format!("{:?}", read(&mut store)), heard()));
    fs::rename(&aside, &record).unwrap();
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));
    seen.push(("read", format!("{:?}", read(&mut store)), heard()));
    unhooked();

    let text = |outcome: &str| outcome.to_owned();
    let held = |version: u64, value: &str| Some((version, value.to_owned()));
    let got = |version, value| format!("{:?}", Ok::<_, Unavailable>(held(version, value)));
    assert_eq!(
        seen,
        [
            ("create", text("Committed(Version(1))"), vec![]),
            ("read", got(1, "one"), vec![sync]),
            (
                "write",
                text("Committed(Version(2))"),
                vec![sync, wrote(SECOND), sync]
            ),
            ("read", got(2, "two"), vec![sync]),
            ("first read", got(2, "two"), vec![sync]),
            ("read", got(2, "two"), vec![sync]),
            ("failed sync", text("Unknown"), vec![sync, wrote(0), sync]),
            ("read", got(3, "six"), vec![sync, wrote(0), sync]),
            ("read", got(3, "six"), vec![sync]),
            ("refused", text("NotCommitted(Condition)"), vec![sync]),
            (
                "failed read",
                text("Err(Unavailable)"),
                vec![sync, wrote(0), sync]
            ),
            ("read", got(3, "six"), vec![sync, wrote(0), sync]),
            ("read", got(3, "six"), vec![sync]),
            (
                "failed sync",
                text("Unknown"),
                vec![sync, wrote(SECOND), sync]
            ),
            (
                "unread base",
                text("Committed(Version(5))"),
                vec![sync, wrote(SECOND), sync, wrote(0), sync]
            ),
            ("read", got(5, "xyz"), vec![sync]),
            ("linked read", text("Err(Unavailable)"), vec![]),
            ("read", got(5, "xyz"), vec![sync, wrote(0), sync]),
            ("read", got(5, "xyz"), vec![sync]),
            ("absent read", text("Ok(None)"), vec![]),
            ("read", got(5, "xyz"), vec![sync, wrote(0), sync]),
            ("read", got(5, "xyz"), vec![sync]),
        ]
    );
    assert_eq!(
        (rewritten, before, behind, model.borrow().failed.clone()),
        (true, held(2, "two"), held(3, "six"), vec![3, 3, 4]),
        "(whether the first read put another file of the same bytes at the record's name, the device image's record before and behind the \
         read that follows the failed sync, the syncs the model failed)"
    );
    remove(&image);
    remove(&state);
}

/// SETTLED-READ tracks each key's settled slot independently.
/// A failed data sync of one record leaves that record unsettled across a read and a committed write of another record.
/// A cut of the device right behind the other record's answered write holds that write.
#[test]
fn a_record_behind_a_failed_sync_is_written_back_behind_a_read_and_a_write_of_another_record() {
    let state = state("settled-read-two-keys");
    let image = super::state("settled-read-two-keys-device");
    let [failed, other] = [SHARD, SHARD + 1].map(|shard| Key::Shard(Shard::new(shard).unwrap()));
    let model = Model::over(&state);
    let heard = || std::mem::take(&mut model.borrow_mut().heard);
    let told = |item: Item| (item.version.get(), String::from_utf8(item.value).unwrap());
    let device = || {
        put(&image, &model.borrow().cut());
        [&failed, &other].map(|key| {
            let file = File::open(image.join(record_name(key))).unwrap();
            record_of(&file).map(told)
        })
    };
    let exact = |expect: u64, text: &str| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: text.as_bytes().to_vec(),
    };
    let (sync, len) = (SlotStep::Sync, SLOT_HEAD + 3);
    let wrote = |at| SlotStep::Write { at, len };
    let read = |store: &mut LocalStore, key| store.read(key).map(|item| item.map(told));
    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    for key in [&failed, &other] {
        let made = [
            store.write(key, &Write::Create(b"one".to_vec())),
            store.write(key, &exact(1, "two")),
        ];
        assert_eq!(
            made.map(|outcome| format!("{outcome:?}")),
            ["Committed(Version(1))", "Committed(Version(2))"],
            "premise: each record stands at version 2 in its second slot"
        );
    }
    drop(heard());
    let mut seen = Vec::new();
    model.borrow_mut().fails = Some(3);
    let unknown = store.write(&failed, &exact(2, "six"));
    seen.push(("failed sync", format!("{unknown:?}"), heard()));
    let read_other = read(&mut store, &other);
    seen.push((
        "the other record's read",
        format!("{read_other:?}"),
        heard(),
    ));
    let written = store.write(&other, &exact(2, "abc"));
    seen.push(("the other record's write", format!("{written:?}"), heard()));
    let before = device();
    let read_failed = read(&mut store, &failed);
    seen.push(("read", format!("{read_failed:?}"), heard()));
    let behind = device();
    let read_again = read(&mut store, &failed);
    seen.push(("read", format!("{read_again:?}"), heard()));
    unhooked();

    let text = |outcome: &str| outcome.to_owned();
    let held = |version: u64, value: &str| Some((version, value.to_owned()));
    let got = |version, value| format!("{:?}", Ok::<_, Unavailable>(held(version, value)));
    assert_eq!(
        seen,
        [
            ("failed sync", text("Unknown"), vec![sync, wrote(0), sync]),
            ("the other record's read", got(2, "two"), vec![sync]),
            (
                "the other record's write",
                text("Committed(Version(3))"),
                vec![sync, wrote(0), sync]
            ),
            ("read", got(3, "six"), vec![sync, wrote(0), sync]),
            ("read", got(3, "six"), vec![sync]),
        ]
    );
    assert_eq!(
        (before, behind, model.borrow().failed.clone()),
        (
            [held(2, "two"), held(3, "abc")],
            [held(3, "six"), held(3, "abc")],
            vec![3]
        ),
        "(the device image's records of the failed write and of the other record, right behind the other's \
         answered write and behind the failed one's next read; the syncs the model failed)"
    );
    remove(&image);
    remove(&state);
}

const LONG: usize = 2 * PAGE as usize;

fn long_value(seed: usize) -> Vec<u8> {
    (0..LONG).map(|at| ((at * 7 + seed) % 251) as u8).collect()
}

/// The record of a device image, and whether the image equals the record file byte for byte.
type Imaged = (Option<Item>, bool);

type Stepped = (Result<Option<Item>, Unavailable>, Vec<SlotStep>);

/// `long_slot` writes version 3 into a slot of three pages with its data sync failed and reads the record. It
/// returns the pre-read `Imaged` snapshot, the read result and its slot steps, and the post-read `Imaged`
/// snapshot. With `short`, the read runs under [`Plant::short`].
fn long_slot(name: &str, short: bool) -> (Imaged, Stepped, Imaged) {
    let state = state(name);
    let image = super::state(&format!("{name}-device"));
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let model = Model::over(&state);
    let heard = || std::mem::take(&mut model.borrow_mut().heard);
    let device = || {
        let cut = model.borrow().cut();
        put(&image, &cut);
        let record = record_of(&File::open(image.join(RECORD)).unwrap());
        (record, cut[RECORD] == fs::read(state.join(RECORD)).unwrap())
    };
    let exact = |expect: u64, value: Vec<u8>| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value,
    };
    let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
    let written = [
        store.write(&key, &Write::Create(long_value(1))),
        store.write(&key, &exact(1, b"two".to_vec())),
    ];
    model.borrow_mut().fails = Some(3);
    let unknown = store.write(&key, &exact(2, long_value(2)));
    assert_eq!(
        (
            written.map(|outcome| format!("{outcome:?}")),
            unknown,
            heard()
        ),
        (
            ["Committed(Version(1))", "Committed(Version(2))"].map(str::to_owned),
            Outcome::Unknown,
            vec![
                SlotStep::Sync,
                SlotStep::Write {
                    at: SECOND,
                    len: SLOT_HEAD + 3
                },
                SlotStep::Sync,
                SlotStep::Sync,
                SlotStep::Write {
                    at: 0,
                    len: SLOT_HEAD + LONG
                },
                SlotStep::Sync
            ]
        ),
        "premise: a slot of three pages at offset 0 holds version 1, and the write of version 3 over it ends \
         unknown at its failed data sync"
    );
    let before = device();
    let plant = short.then(Plant::short);
    let read = (store.read(&key), heard());
    drop(plant);
    let behind = device();
    unhooked();
    drop(store);
    remove(&image);
    remove(&state);
    (before, read, behind)
}

#[test]
fn a_read_writes_back_every_page_of_a_slot_whose_sync_failed() {
    let item = |version: u64, value: Vec<u8>| Item {
        version: Version::new(version).unwrap(),
        value,
    };
    let long = SlotStep::Write {
        at: 0,
        len: SLOT_HEAD + LONG,
    };
    assert_eq!(
        long_slot("two-page-slot", false),
        (
            (Some(item(2, b"two".to_vec())), false),
            (
                Ok(Some(item(3, long_value(2)))),
                vec![SlotStep::Sync, long, SlotStep::Sync]
            ),
            (Some(item(3, long_value(2))), true)
        ),
        "the record of the device image, and whether the image equals the record file byte for byte, before \
         and behind the read that follows the failed sync, with the read and its slot steps"
    );
}

#[test]
fn negative_control_a_write_back_of_a_slot_s_first_page_alone_leaves_the_device_image_without_the_record()
 {
    let item = |version: u64, value: Vec<u8>| Item {
        version: Version::new(version).unwrap(),
        value,
    };
    let long = SlotStep::Write {
        at: 0,
        len: SLOT_HEAD + LONG,
    };
    let (_, read, behind) = long_slot("short-write-back", true);
    assert_eq!(
        (read, behind),
        (
            (
                Ok(Some(item(3, long_value(2)))),
                vec![SlotStep::Sync, long, SlotStep::Sync]
            ),
            (Some(item(2, b"two".to_vec())), false)
        ),
        "the device image lacks the record the read returned: under the plant, the read with the slot steps \
         its hook heard, and behind it the record of the device image with whether the image equals the record \
         file byte for byte"
    );
}

#[test]
fn a_slot_left_unsynced_reaches_the_device_through_the_directory_s_one_store_value() {
    let key = Key::Shard(Shard::new(SHARD).unwrap());
    let item = |version: u64, text: &str| Item {
        version: Version::new(version).unwrap(),
        value: text.as_bytes().to_vec(),
    };
    let exact = |expect: u64, text: &str| Write::Exact {
        expect: Version::new(expect).unwrap(),
        value: text.as_bytes().to_vec(),
    };
    let (sync, len) = (SlotStep::Sync, SLOT_HEAD + 3);
    let wrote = |at| SlotStep::Write { at, len };
    let mut seen = Vec::new();
    for (left, through) in [
        ("failed sync", "read"),
        ("failed sync", "write"),
        ("outside", "read"),
        ("outside", "write"),
    ] {
        let named = format!("unsynced-{}-{through}", left.replace(' ', "-"));
        let state = state(&named);
        let image = super::state(&format!("{named}-device"));
        let model = Model::over(&state);
        let heard = || std::mem::take(&mut model.borrow_mut().heard);
        let device = |cut: &Files| {
            put(&image, cut);
            record_of(&File::open(image.join(RECORD)).unwrap())
        };
        let mut store = LocalStore::over(HeldDir::open(&state).unwrap(), owner()).unwrap();
        let settled = [
            store.write(&key, &Write::Create(b"one".to_vec())),
            store.write(&key, &exact(1, "two")),
        ];
        let read = store.read(&key);
        let unsynced = match left {
            "failed sync" => {
                model.borrow_mut().fails = Some(3);
                format!("{:?}", store.write(&key, &exact(2, "six")))
            }
            _ => {
                let record = fs::OpenOptions::new().write(true).open(state.join(RECORD));
                let written = record.unwrap().write_all_at(&slot(0, &item(3, "six")), 0);
                format!("{written:?}")
            }
        };
        assert_eq!(
            (settled.map(|outcome| format!("{outcome:?}")), read),
            (
                ["Committed(Version(1))", "Committed(Version(2))"].map(str::to_owned),
                Ok(Some(item(2, "two")))
            ),
            "{left}, {through}: premise: the store holds version 2 settled"
        );
        let refused = super::second(&state) == super::taken(&state);
        heard();
        let before = device(&model.borrow().cut());
        model.borrow_mut().cuts = Some(Vec::new());
        let taken = match through {
            "read" => format!("{:?}", store.read(&key)),
            _ => format!("{:?}", store.write(&key, &exact(3, "ten"))),
        };
        let cuts = model.borrow_mut().cuts.take().unwrap();
        let steps = heard();
        let other = steps.iter().position(|step| *step == wrote(SECOND));
        let overwritten = other.map(|step| device(&cuts[step]));
        let behind = device(&model.borrow().cut());
        let again = (store.read(&key), heard());
        unhooked();
        let calls = (unsynced, refused, taken, steps);
        seen.push((left, through, calls, before, overwritten, behind, again));
        remove(&image);
        remove(&state);
    }
    let (two, six, ten) = (item(2, "two"), item(3, "six"), item(4, "ten"));
    let got = |item: &Item| format!("{:?}", Ok::<_, Unavailable>(Some(item.clone())));
    let (unknown, raw) = ("Unknown".to_owned(), "Ok(())".to_owned());
    let committed = "Committed(Version(4))".to_owned();
    let back = vec![sync, wrote(0), sync];
    let rebased = vec![sync, wrote(0), sync, wrote(SECOND), sync];
    let read_behind = (Ok(Some(six.clone())), vec![sync]);
    let write_behind = (Ok(Some(ten.clone())), vec![sync]);
    assert_eq!(
        seen,
        [
            (
                "failed sync",
                "read",
                (unknown.clone(), true, got(&six), back.clone()),
                Some(two.clone()),
                None,
                Some(six.clone()),
                read_behind.clone()
            ),
            (
                "failed sync",
                "write",
                (unknown, true, committed.clone(), rebased.clone()),
                Some(two.clone()),
                Some(Some(six.clone())),
                Some(ten.clone()),
                write_behind.clone()
            ),
            (
                "outside",
                "read",
                (raw.clone(), true, got(&six), back.clone()),
                Some(two.clone()),
                None,
                Some(six.clone()),
                read_behind
            ),
            (
                "outside",
                "write",
                (raw, true, committed, rebased),
                Some(two),
                Some(Some(six)),
                Some(ten),
                write_behind
            ),
        ],
        "a version 3 whose slot the device lacks, left by the store's own write with a failed data sync or \
         written into the file outside the store's calls, and taken through the store's read or its exact \
         write: how the slot was left, whether a second store value is refused then, the call, its slot steps, \
         the record of the device image before the call, at the write of the other slot and behind the call, \
         and the next read with its steps"
    );
}
