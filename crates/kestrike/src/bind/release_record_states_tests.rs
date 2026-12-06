//! `Binder::release` restores only from a regular record; for every other record state, it refuses release
//! without writing.

use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, symlink};
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{bind_eni, new_binder, observed};
use super::fixture::{ENI_BDF, FakeKernel, FakeMetadata, Fixture, make_fifo};
use super::lock::OwnerLock;
use super::mappings::{MAPPINGS_BYTES, MAPPINGS_NAME, MappingsError};

const RELEASE_BOUND: Duration = Duration::from_secs(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Planted {
    Record,
    Nothing,
    Directory,
    Fifo,
    LinkToRecord,
    LinkToNothing,
    PastTheBound,
}

const KEPT: &str = "kept-record";
const MISSING: &str = "missing-record";

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Released,
    Io(ErrorKind, Option<i32>),
    MappingsUnasserted,
    Other(String),
    Expired,
    Disconnected,
    Panicked,
}

#[derive(Debug, PartialEq, Eq)]
enum Entry {
    Absent,
    File(bool),
    Directory,
    Fifo,
    Link(String, bool),
    Other,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Logs {
    writes: usize,
    runs: usize,
    solicits: usize,
    group_opens: usize,
}

#[derive(Debug, PartialEq, Eq)]
struct Premises {
    bound: bool,
    driver_before: Option<String>,
    planted: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Judged {
    released: Outcome,
    logs: Option<Logs>,
    driver: Option<String>,
    entry: Entry,
    listing_kept: bool,
    owner_lock_free: bool,
}

fn past_the_bound(record: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(record).ok()?;
    let short = u64::try_from(text.len()).ok()?;
    let padding = usize::try_from(MAPPINGS_BYTES.checked_add(1)?.checked_sub(short)?).ok()?;
    let subnet = text.lines().find(|line| line.starts_with("eni.subnet="))?;
    let longer = format!("{subnet}{}", "a".repeat(padding));
    Some(text.replacen(subnet, &longer, 1).into_bytes())
}

impl Planted {
    fn plant(self, name: &Path, root: &Path, record: &[u8]) -> Option<Vec<u8>> {
        let planted = match self {
            Self::Record => Ok(()),
            Self::Nothing => fs::remove_file(name),
            Self::Directory => fs::remove_file(name).and_then(|()| fs::create_dir(name)),
            Self::Fifo => {
                make_fifo(name);
                Ok(())
            }
            Self::LinkToRecord => {
                fs::rename(name, root.join(KEPT)).and_then(|()| symlink(root.join(KEPT), name))
            }
            Self::LinkToNothing => {
                fs::remove_file(name).and_then(|()| symlink(root.join(MISSING), name))
            }
            Self::PastTheBound => {
                let bytes = past_the_bound(record)?;
                let written = fs::write(name, &bytes);
                return written.ok().map(|()| bytes);
            }
        };
        planted.ok().map(|()| record.to_vec())
    }

    fn asserts_io(self) -> bool {
        matches!(self, Self::Fifo | Self::LinkToRecord)
    }
}

fn released(result: Result<(), BindError>, asserts_io: bool) -> Outcome {
    match result {
        Ok(()) => Outcome::Released,
        Err(BindError::Mappings(MappingsError::Io(error))) if asserts_io => {
            Outcome::Io(error.kind(), error.raw_os_error())
        }
        Err(BindError::Mappings(_)) if !asserts_io => Outcome::MappingsUnasserted,
        Err(other) => Outcome::Other(format!("{other:?}")),
    }
}

fn release_within_bound(fixture: &Fixture, planted: Planted) -> (Outcome, Option<Logs>) {
    let (host, state_dir) = (fixture.host.clone(), fixture.state_dir());
    let name = mappings_path(&state_dir);
    let asserts_io = planted.asserts_io();
    let (done, answer) = mpsc::channel();
    let releaser = thread::spawn(move || {
        let kernel = FakeKernel::new(&host);
        let binder = Binder {
            host,
            kernel,
            state_dir,
        };
        let result = released(binder.release(&[]), asserts_io);
        let kernel = &binder.kernel;
        let logs = Logs {
            writes: kernel.writes.borrow().len(),
            runs: kernel.runs.borrow().len(),
            solicits: kernel.solicits.borrow().len(),
            group_opens: kernel.group_opens.borrow().len(),
        };
        let _sent = done.send((result, logs));
    });
    let answer = answer.recv_timeout(RELEASE_BOUND);
    if answer.is_err() && planted == Planted::Fifo {
        while !releaser.is_finished() {
            drop(
                OpenOptions::new()
                    .write(true)
                    .custom_flags(libc::O_NONBLOCK)
                    .open(&name),
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    if matches!(answer, Err(RecvTimeoutError::Timeout)) && planted != Planted::Fifo {
        eprintln!("row {planted:?}: no answer within {RELEASE_BOUND:?}; joining its release");
    }
    let joined = releaser.join();
    match (answer, joined) {
        (Ok((result, logs)), Ok(())) => (result, Some(logs)),
        (Err(RecvTimeoutError::Timeout), _) => (Outcome::Expired, None),
        (_, Err(_)) => (Outcome::Panicked, None),
        (Err(RecvTimeoutError::Disconnected), Ok(())) => (Outcome::Disconnected, None),
    }
}

fn entry_at(name: &Path, planted: &[u8], bound: &[u8]) -> Entry {
    let meta = match fs::symlink_metadata(name) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => return Entry::Absent,
        Err(_) => return Entry::Other,
    };
    let kind = meta.file_type();
    if kind.is_symlink() {
        let target = fs::read_link(name).unwrap_or_default();
        let holds = fs::read(&target).is_ok_and(|bytes| bytes == bound);
        let target = target
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        return Entry::Link(target.unwrap_or_default(), holds);
    }
    if kind.is_file() {
        Entry::File(fs::read(name).is_ok_and(|bytes| bytes == planted))
    } else if kind.is_dir() {
        Entry::Directory
    } else if kind.is_fifo() {
        Entry::Fifo
    } else {
        Entry::Other
    }
}

fn listing(state_dir: &Path) -> Option<Vec<std::ffi::OsString>> {
    let mut names = fs::read_dir(state_dir)
        .ok()?
        .map(|entry| entry.map(|entry| entry.file_name()))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    names.retain(|name| name.as_os_str() != MAPPINGS_NAME);
    names.sort();
    Some(names)
}

fn release_with(planted: Planted) -> (Premises, Judged) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let bound = bind_eni(&binder, None, &FakeMetadata::new()).is_ok();
    drop(binder);
    let driver_before = observed(&fixture, ENI_BDF).0;
    let state_dir = fixture.state_dir();
    let name = mappings_path(&state_dir);
    let record = fs::read(&name).unwrap_or_default();
    let planted_bytes = planted.plant(&name, &fixture.root, &record);
    let before = listing(&state_dir);
    let (released, logs) = release_within_bound(&fixture, planted);
    let after = listing(&state_dir);
    let judged = Judged {
        released,
        logs,
        driver: observed(&fixture, ENI_BDF).0,
        entry: entry_at(&name, planted_bytes.as_deref().unwrap_or_default(), &record),
        listing_kept: before.is_some() && before == after,
        owner_lock_free: OwnerLock::acquire(&state_dir).is_ok(),
    };
    let premises = Premises {
        bound,
        driver_before,
        planted: planted_bytes.is_some(),
    };
    drop(fixture);
    (premises, judged)
}

fn refused(released: Outcome, entry: Entry) -> Judged {
    Judged {
        released,
        logs: Some(Logs::default()),
        driver: Some("vfio-pci".to_owned()),
        entry,
        listing_kept: true,
        owner_lock_free: true,
    }
}

#[test]
fn a_release_restores_only_from_a_regular_record_and_refuses_every_other_state_with_no_write() {
    let eloop = std::io::Error::from_raw_os_error(libc::ELOOP).kind();
    let unasserted = || Outcome::MappingsUnasserted;
    let rows = [
        (Planted::Record, None),
        (Planted::Nothing, Some(refused(unasserted(), Entry::Absent))),
        (
            Planted::Directory,
            Some(refused(unasserted(), Entry::Directory)),
        ),
        (
            Planted::Fifo,
            Some(refused(
                Outcome::Io(ErrorKind::InvalidData, None),
                Entry::Fifo,
            )),
        ),
        (
            Planted::LinkToRecord,
            Some(refused(
                Outcome::Io(eloop, Some(libc::ELOOP)),
                Entry::Link(KEPT.to_owned(), true),
            )),
        ),
        (
            Planted::LinkToNothing,
            Some(refused(
                unasserted(),
                Entry::Link(MISSING.to_owned(), false),
            )),
        ),
        (
            Planted::PastTheBound,
            Some(refused(unasserted(), Entry::File(true))),
        ),
    ];
    let formed = Premises {
        bound: true,
        driver_before: Some("vfio-pci".to_owned()),
        planted: true,
    };
    let ran: Vec<_> = rows
        .into_iter()
        .map(|(planted, expected)| {
            let (premises, judged) = release_with(planted);
            (planted, premises, judged, expected)
        })
        .collect();
    let unformed: Vec<_> = (ran.iter())
        .filter(|(_, premises, ..)| *premises != formed)
        .map(|(planted, premises, ..)| (planted, premises))
        .collect();
    assert!(
        unformed.is_empty(),
        "premise: the bind moved the ENI and each row planted its state: {unformed:#?}"
    );
    let missed: Vec<_> = (ran.iter())
        .filter(|(_, _, judged, expected)| match expected {
            Some(expected) => judged != expected,
            None => !released_the_eni(judged),
        })
        .map(|(planted, _, judged, expected)| (planted, judged, expected))
        .collect();
    assert!(
        missed.is_empty(),
        "each row answers inside {RELEASE_BOUND:?}: the control releases the ENI to ena and removes the record; every other state refuses with no write, keeps its entry and frees the owner lock; (row, judged, expected or None for the control): {missed:#?}"
    );
}

fn released_the_eni(judged: &Judged) -> bool {
    let logs = judged.logs.unwrap_or_default();
    judged.released == Outcome::Released
        && logs.writes > 0
        && logs.runs > 0
        && logs.group_opens > 0
        && judged.driver.as_deref() == Some("ena")
        && judged.entry == Entry::Absent
        && judged.listing_kept
        && judged.owner_lock_free
}
