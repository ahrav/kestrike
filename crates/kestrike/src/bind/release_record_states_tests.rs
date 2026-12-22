//! `Binder::release` restores only from a regular record; for every other record state, it refuses release
//! without writing.

use std::cell::Cell;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, symlink};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{bind_eni, new_binder, not_utf8, observed};
use super::fixture::{ENI_BDF, FakeKernel, FakeMetadata, Fixture, make_fifo};
use super::lock::OwnerLock;
use super::mappings::{MAPPINGS_BYTES, MAPPINGS_NAME, Mappings, MappingsError};
use super::replay_control;

const RELEASE_BOUND: Duration = Duration::from_secs(10);
const SNAPSHOT_BYTES: u64 = MAPPINGS_BYTES + 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Planted {
    Record,
    Nothing,
    Directory,
    Fifo,
    LinkToRecord,
    LinkToNothing,
    PastTheBound,
    NotUtf8,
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
    Panicked,
}

#[derive(Debug, PartialEq, Eq)]
enum Target {
    BoundRecord,
    Absent,
    Other,
}

#[derive(Debug, PartialEq, Eq)]
enum Entry {
    Absent,
    File {
        as_planted: bool,
    },
    Directory,
    Fifo,
    Link {
        target_as_planted: bool,
        target: Target,
    },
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
struct Behind {
    logs: Logs,
    listing: Option<Vec<std::ffi::OsString>>,
    owner_lock_free: bool,
    owner_lock_at_the_read: Option<Result<(), ErrorKind>>,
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
    read_under_owner_lock: bool,
}

#[unit_fixture]
fn past_the_bound(record: &[u8]) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(record).ok()?;
    let short = u64::try_from(text.len()).ok()?;
    let padding = usize::try_from(MAPPINGS_BYTES.checked_add(1)?.checked_sub(short)?).ok()?;
    let subnet = text.lines().find(|line| line.starts_with("eni.subnet="))?;
    let longer = format!("{subnet}{}", "a".repeat(padding));
    Some(text.replacen(subnet, &longer, 1).into_bytes())
}

impl Planted {
    #[unit_fixture]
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
            Self::NotUtf8 => {
                let bytes = not_utf8(record)?;
                let written = fs::write(name, &bytes);
                return written.ok().map(|()| bytes);
            }
        };
        planted.ok().map(|()| record.to_vec())
    }

    #[unit_fixture]
    fn link_target(self, root: &Path) -> Option<PathBuf> {
        match self {
            Self::LinkToRecord => Some(root.join(KEPT)),
            Self::LinkToNothing => Some(root.join(MISSING)),
            _ => None,
        }
    }

    #[unit_fixture]
    fn pins_io_error(self) -> bool {
        matches!(self, Self::Fifo | Self::LinkToRecord)
    }
}

#[unit_fixture]
fn released(result: Result<(), BindError>, planted: Planted) -> Outcome {
    match result {
        Ok(()) => Outcome::Released,
        Err(BindError::Mappings(MappingsError::Io(error))) if planted.pins_io_error() => {
            Outcome::Io(error.kind(), error.raw_os_error())
        }
        Err(BindError::Mappings(error)) if !planted.pins_io_error() => {
            println!("row {planted:?}: refused with {error:?}");
            Outcome::MappingsUnasserted
        }
        Err(other) => Outcome::Other(format!("{other:?}")),
    }
}

#[unit_fixture]
fn release_within_bound(fixture: &Fixture, planted: Planted) -> (Outcome, Option<Behind>) {
    let (host, state_dir) = (fixture.host.clone(), fixture.state_dir());
    let name = mappings_path(&state_dir);
    let (done, answer) = mpsc::channel();
    let releaser = thread::spawn(move || {
        let kernel = FakeKernel::new(&host);
        let binder = Binder {
            host,
            kernel,
            state_dir,
        };
        let at_the_read = Rc::new(Cell::new(None));
        let (tried, dir) = (Rc::clone(&at_the_read), binder.state_dir.clone());
        let ahead = replay_control::ahead_of("readRecord", move || {
            let lock = OwnerLock::acquire(&dir);
            tried.set(Some(lock.map(drop).map_err(|error| error.kind())));
        });
        let raw = binder.release(&[]);
        drop(ahead);
        let listing = listing(&binder.state_dir);
        let owner_lock_free = OwnerLock::acquire(&binder.state_dir).is_ok();
        let kernel = &binder.kernel;
        let logs = Logs {
            writes: kernel.writes.borrow().len(),
            runs: kernel.runs.borrow().len(),
            solicits: kernel.solicits.borrow().len(),
            group_opens: kernel.group_opens.borrow().len(),
        };
        let behind = Behind {
            logs,
            listing,
            owner_lock_free,
            owner_lock_at_the_read: at_the_read.get(),
        };
        let _sent = done.send((raw, behind));
    });
    let answer = answer.recv_timeout(RELEASE_BOUND);
    if matches!(answer, Err(RecvTimeoutError::Timeout)) {
        let _written = writeln!(
            std::io::stderr(),
            "row {planted:?}: no answer within {RELEASE_BOUND:?}; joining its release"
        );
    }
    if answer.is_err() && planted == Planted::Fifo {
        // A writer's open of the FIFO ends a reader's blocking open of it, so the join below returns.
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
    let joined = releaser.join();
    match (answer, joined) {
        (Ok((raw, behind)), Ok(())) => (released(raw, planted), Some(behind)),
        (Err(RecvTimeoutError::Timeout), _) => (Outcome::Expired, None),
        _ => (Outcome::Panicked, None),
    }
}

fn snapshot(path: &Path) -> Option<Vec<u8>> {
    Mappings::read_bytes(path, SNAPSHOT_BYTES, |_| true).ok()
}

#[unit_fixture]
fn target_at(target: &Path, bound: &[u8]) -> Target {
    match fs::symlink_metadata(target) {
        Err(error) if error.kind() == ErrorKind::NotFound => Target::Absent,
        Ok(meta) if meta.is_file() && snapshot(target).as_deref() == Some(bound) => {
            Target::BoundRecord
        }
        _ => Target::Other,
    }
}

#[unit_fixture]
fn entry_at(name: &Path, planted: &[u8], bound: &[u8], planted_target: Option<&Path>) -> Entry {
    let meta = match fs::symlink_metadata(name) {
        Ok(meta) => meta,
        Err(error) if error.kind() == ErrorKind::NotFound => return Entry::Absent,
        Err(_) => return Entry::Other,
    };
    let kind = meta.file_type();
    if kind.is_symlink() {
        let target = fs::read_link(name).ok();
        return Entry::Link {
            target_as_planted: planted_target.is_some()
                && target.as_deref().map(Path::as_os_str) == planted_target.map(Path::as_os_str),
            target: planted_target.map_or(Target::Other, |target| target_at(target, bound)),
        };
    }
    if kind.is_file() {
        Entry::File {
            as_planted: snapshot(name).as_deref() == Some(planted),
        }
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

#[unit_fixture]
fn release_with(planted: Planted) -> (Premises, Judged) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let bound = bind_eni(&binder, None, &FakeMetadata::new()).is_ok();
    drop(binder);
    let state_dir = fixture.state_dir();
    let name = mappings_path(&state_dir);
    let record = snapshot(&name);
    let planted_bytes =
        (record.as_deref()).and_then(|record| planted.plant(&name, &fixture.root, record));
    let record = record.unwrap_or_default();
    let planted_target = planted.link_target(&fixture.root);
    let before = listing(&state_dir);
    let driver_before = observed(&fixture, ENI_BDF).0;
    let (released, behind) = if bound && planted_bytes.is_some() {
        release_within_bound(&fixture, planted)
    } else {
        (
            Outcome::Other("not run: the row's premises are unformed".to_owned()),
            None,
        )
    };
    let judged = Judged {
        released,
        logs: behind.as_ref().map(|behind| behind.logs),
        driver: observed(&fixture, ENI_BDF).0,
        entry: entry_at(
            &name,
            planted_bytes.as_deref().unwrap_or_default(),
            &record,
            planted_target.as_deref(),
        ),
        listing_kept: before.is_some()
            && behind.as_ref().map(|behind| &behind.listing) == Some(&before),
        read_under_owner_lock: behind
            .as_ref()
            .and_then(|behind| behind.owner_lock_at_the_read)
            == Some(Err(ErrorKind::WouldBlock)),
        owner_lock_free: behind.is_some_and(|behind| behind.owner_lock_free),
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
        read_under_owner_lock: true,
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
                Entry::Link {
                    target_as_planted: true,
                    target: Target::BoundRecord,
                },
            )),
        ),
        (
            Planted::LinkToNothing,
            Some(refused(
                unasserted(),
                Entry::Link {
                    target_as_planted: true,
                    target: Target::Absent,
                },
            )),
        ),
        (
            Planted::PastTheBound,
            Some(refused(unasserted(), Entry::File { as_planted: true })),
        ),
        (
            Planted::NotUtf8,
            Some(refused(unasserted(), Entry::File { as_planted: true })),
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
            println!("row {planted:?}: {:?}", judged.released);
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
        "each row answers inside {RELEASE_BOUND:?}, its read made under the owner lock: the control releases the ENI to ena and removes the record; every other state refuses with no write, keeps its entry and frees the owner lock; (row, judged, expected or None for the control): {missed:#?}"
    );
}

#[unit_fixture]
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
        && judged.read_under_owner_lock
}
