use std::fs::{self, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::{OpenOptionsExt, symlink};
use std::path::Path;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use super::binder::{BindError, Binder, mappings_path};
use super::binder_tests::{bind_eni, new_binder, observed};
use super::fixture::{ENI_BDF, FakeKernel, FakeMetadata, Fixture, make_fifo};
use super::lock::OwnerLock;
use super::mappings::{MAPPINGS_BYTES, MappingsError};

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
enum Released {
    Released,
    Io(ErrorKind, Option<i32>),
    Mappings,
    Other(String),
    Expired,
    Disconnected,
}

#[derive(Debug, PartialEq, Eq)]
enum Entry {
    Absent,
    File,
    Directory,
    Fifo,
    Link(String, bool),
    Other,
}

#[derive(Debug, PartialEq, Eq)]
struct Premises {
    bound: bool,
    driver_before: Option<String>,
    planted: bool,
}

#[derive(Debug, PartialEq, Eq)]
struct Judged {
    released: Released,
    logs: Option<[usize; 4]>,
    driver: Option<String>,
    entry: Entry,
    owner_lock_free: bool,
}

impl Planted {
    fn plant(self, name: &Path, root: &Path) -> bool {
        match self {
            Self::Record => true,
            Self::Nothing => fs::remove_file(name).is_ok(),
            Self::Directory => fs::remove_file(name)
                .and_then(|()| fs::create_dir(name))
                .is_ok(),
            Self::Fifo => {
                make_fifo(name);
                true
            }
            Self::LinkToRecord => fs::rename(name, root.join(KEPT))
                .and_then(|()| symlink(root.join(KEPT), name))
                .is_ok(),
            Self::LinkToNothing => fs::remove_file(name)
                .and_then(|()| symlink(root.join(MISSING), name))
                .is_ok(),
            Self::PastTheBound => {
                let past = usize::try_from(MAPPINGS_BYTES + 1).unwrap_or(usize::MAX);
                fs::write(name, vec![b'x'; past]).is_ok()
            }
        }
    }

    fn asserts_io(self) -> bool {
        matches!(self, Self::Fifo | Self::LinkToRecord)
    }
}

fn released(result: Result<(), BindError>, asserts_io: bool) -> Released {
    match result {
        Ok(()) => Released::Released,
        Err(BindError::Mappings(MappingsError::Io(error))) if asserts_io => {
            Released::Io(error.kind(), error.raw_os_error())
        }
        Err(BindError::Mappings(_)) if !asserts_io => Released::Mappings,
        Err(other) => Released::Other(format!("{other:?}")),
    }
}

fn release_within_bound(fixture: &Fixture, planted: Planted) -> (Released, Option<[usize; 4]>) {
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
        let logs = [
            kernel.writes.borrow().len(),
            kernel.runs.borrow().len(),
            kernel.solicits.borrow().len(),
            kernel.group_opens.borrow().len(),
        ];
        let _sent = done.send((result, logs));
    });
    let answer = answer.recv_timeout(RELEASE_BOUND);
    while answer.is_err() && planted == Planted::Fifo && !releaser.is_finished() {
        drop(
            OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(&name),
        );
        thread::sleep(Duration::from_millis(10));
    }
    let joined = releaser.join();
    match (answer, joined) {
        (Ok((result, logs)), Ok(())) => (result, Some(logs)),
        (Err(RecvTimeoutError::Timeout), _) => (Released::Expired, None),
        (Ok(_) | Err(RecvTimeoutError::Disconnected), _) => (Released::Disconnected, None),
    }
}

fn entry_at(name: &Path, bound: &[u8]) -> Entry {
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
        Entry::File
    } else if kind.is_dir() {
        Entry::Directory
    } else if std::os::unix::fs::FileTypeExt::is_fifo(&kind) {
        Entry::Fifo
    } else {
        Entry::Other
    }
}

fn release_with(planted: Planted) -> (Premises, Judged) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let bound = bind_eni(&binder, None, &FakeMetadata::new()).is_ok();
    drop(binder);
    let driver_before = observed(&fixture, ENI_BDF).0;
    let name = mappings_path(&fixture.state_dir());
    let record = fs::read(&name).unwrap_or_default();
    let planted_ok = planted.plant(&name, &fixture.root);
    let (released, logs) = release_within_bound(&fixture, planted);
    let judged = Judged {
        released,
        logs,
        driver: observed(&fixture, ENI_BDF).0,
        entry: entry_at(&name, &record),
        owner_lock_free: OwnerLock::acquire(&fixture.state_dir()).is_ok(),
    };
    let premises = Premises {
        bound,
        driver_before,
        planted: planted_ok,
    };
    drop(fixture);
    (premises, judged)
}

fn refused(released: Released, entry: Entry) -> Judged {
    Judged {
        released,
        logs: Some([0; 4]),
        driver: Some("vfio-pci".to_owned()),
        entry,
        owner_lock_free: true,
    }
}

#[test]
fn a_release_restores_only_from_a_regular_record_and_refuses_every_other_state_with_no_write() {
    let eloop = std::io::Error::from_raw_os_error(libc::ELOOP).kind();
    let released = Judged {
        released: Released::Released,
        logs: None,
        driver: Some("ena".to_owned()),
        entry: Entry::Absent,
        owner_lock_free: true,
    };
    let rows = [
        (Planted::Record, released),
        (Planted::Nothing, refused(Released::Mappings, Entry::Absent)),
        (
            Planted::Directory,
            refused(Released::Mappings, Entry::Directory),
        ),
        (
            Planted::Fifo,
            refused(Released::Io(ErrorKind::InvalidData, None), Entry::Fifo),
        ),
        (
            Planted::LinkToRecord,
            refused(
                Released::Io(eloop, Some(libc::ELOOP)),
                Entry::Link(KEPT.to_owned(), true),
            ),
        ),
        (
            Planted::LinkToNothing,
            refused(Released::Mappings, Entry::Link(MISSING.to_owned(), false)),
        ),
        (
            Planted::PastTheBound,
            refused(Released::Mappings, Entry::File),
        ),
    ];
    for (planted, expected) in rows {
        let (premises, mut judged) = release_with(planted);
        assert_eq!(
            premises,
            Premises {
                bound: true,
                driver_before: Some("vfio-pci".to_owned()),
                planted: true,
            },
            "premise ({planted:?}): the bind moved the ENI and the row planted its state"
        );
        if planted == Planted::Record {
            let writes = judged.logs.take().map(|logs| logs[0]);
            assert!(
                writes.is_some_and(|writes| writes > 0),
                "the control's release writes the ENI's driver files: {writes:?}"
            );
        }
        assert_eq!(
            judged, expected,
            "({planted:?}) the release answers inside {RELEASE_BOUND:?}: the control releases; every other state refuses with no write, keeps its entry and frees the owner lock"
        );
    }
}
