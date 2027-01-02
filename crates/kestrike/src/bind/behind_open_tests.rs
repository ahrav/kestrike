//! When a read returns `NotFound` after a successful open, the lookup reports `ErrorKind::Other` with the read
//! operation and opened object.

use std::cell::RefCell;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::marker::PhantomData;
use std::rc::Rc;

use super::authority_tests::{
    hold_files, hold_path, owner_records, owner_setup, unwritten, unwritten_by,
};
use super::behind_open::{BehindOpen, STAND_IN_READ};
use super::binder::{BindError, mappings_path};
use super::binder_tests::{new_binder, observed, request, untouched};
use super::fixture::{ENI_BDF, FakeMetadata, Fixture, owner_dir, record_at};
use super::held_directory::HeldDirectory;
use super::mappings::{MAPPINGS_BYTES, MAPPINGS_NAME, Mappings, MappingsError};
use super::record_step::{RecordStep, SCRIPT, Script, Scripted};
use crate::failover::admission::{AdmissionError, IoCause, LocalEntry, LocalStep};
use crate::failover::record::{LocalRecord, RecordError};
use crate::failover::restart::Local;
use crate::failover::single_reach::{HoldRecords, HoldSource};

/// The operation of one read, the opened object as displayed, and whether the stand-in failed the read.
type Ask = (&'static str, String, bool);

/// Dropping `StandIn` clears the calling thread's stand-in reader.
#[must_use]
pub(super) struct StandIn {
    asked: Rc<RefCell<Vec<Ask>>>,
    thread: PhantomData<*const ()>,
}

impl StandIn {
    /// `nth` counts from zero among this thread's reads of `operation` through the object displayed as
    /// `opened`. The stand-in returns `Some(libc::ENOENT)` for that read and `None` for every other call.
    pub(super) fn not_found(operation: &'static str, opened: &str, nth: usize) -> Self {
        assert!(
            STAND_IN_READ.with_borrow(Option::is_none),
            "a thread holds one stand-in reader at a time"
        );
        let asked = Rc::new(RefCell::new(Vec::<Ask>::new()));
        let (seen, opened) = (Rc::clone(&asked), opened.to_owned());
        STAND_IN_READ.set(Some(Box::new(move |at, through| {
            let through = through.to_string();
            let mut seen = seen.borrow_mut();
            let earlier = seen
                .iter()
                .filter(|(asked, object, _)| *asked == at && *object == through)
                .count();
            let failed = at == operation && through == opened && earlier == nth;
            seen.push((at, through, failed));
            failed.then_some(libc::ENOENT)
        })));
        Self {
            asked,
            thread: PhantomData,
        }
    }

    pub(super) fn asked_of(&self, opened: &str) -> Vec<(&'static str, bool)> {
        let asked = self.asked.borrow();
        let of = asked.iter().filter(|(_, object, _)| object == opened);
        of.map(|(operation, _, failed)| (*operation, *failed))
            .collect()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        let cleared = STAND_IN_READ.try_with(|reader| reader.replace(None));
        drop(cleared);
    }
}

/// The error's kind, then the operation, the opened object and the errno that its [`BehindOpen`] holds.
type Cause = (io::ErrorKind, Option<(&'static str, String, Option<i32>)>);

fn cause(error: &io::Error) -> Cause {
    let behind = BehindOpen::of(error).map(|behind| {
        (
            behind.operation,
            behind.opened.clone(),
            behind.source.raw_os_error(),
        )
    });
    (error.kind(), behind)
}

fn behind(operation: &'static str, opened: &str) -> Cause {
    let read = (operation, opened.to_owned(), Some(libc::ENOENT));
    (io::ErrorKind::Other, Some(read))
}

fn scratch(name: &str) -> std::path::PathBuf {
    crate::scratch::own_dir(
        &super::fixture::disk_temp_base(),
        &format!("behind-{name}"),
        0o700,
    )
}

#[test]
fn a_held_directory_lookup_returns_not_found_for_an_absent_entry_alone() {
    use std::os::fd::AsRawFd;
    let dir = scratch("lookup");
    fs::write(dir.join("record"), b"kept").unwrap();
    let held = HeldDirectory::open(&dir).unwrap();
    let file = fs::File::open(dir.join("record")).unwrap();
    let (record, absent) = (OsStr::new("record"), OsStr::new("absent"));
    type Lookup<'a> = (&'static str, Box<dyn Fn(&OsStr) -> io::Result<()> + 'a>);
    let lookups: [Lookup<'_>; 3] = [
        (
            "link_metadata",
            Box::new(|name| held.link_metadata(name).map(drop)),
        ),
        (
            "target_metadata",
            Box::new(|name| held.target_metadata(name).map(drop)),
        ),
        ("links", Box::new(|name| held.links(name, &file).map(drop))),
    ];
    let mut seen = Vec::new();
    for (lookup, run) in &lookups {
        let control = run(absent).map_err(|error| cause(&error));
        let stand_in = StandIn::not_found("fstat", "record", 0);
        let refused = run(record).map_err(|error| cause(&error));
        let asked = stand_in.asked_of("record");
        drop(stand_in);
        let plain = run(record).map_err(|error| cause(&error));
        seen.push((*lookup, control, asked, refused, plain));
    }
    drop(lookups);
    let descriptor = format!("descriptor {}", file.as_raw_fd());
    let stand_in = StandIn::not_found("fstat", &descriptor, 0);
    let compared = held.links(record, &file).map_err(|error| cause(&error));
    let asked = (stand_in.asked_of("record"), stand_in.asked_of(&descriptor));
    drop(stand_in);
    fs::remove_dir_all(dir).unwrap();
    let wanted = ["link_metadata", "target_metadata", "links"].map(|lookup| {
        (
            lookup,
            Err((io::ErrorKind::NotFound, None)),
            vec![("fstat", true)],
            Err(behind("fstat", "record")),
            Ok(()),
        )
    });
    assert_eq!(
        seen, wanted,
        "(lookup, a name with no entry, the reads asked of `record`, the lookup under the stand-in, the lookup \
         with no stand-in)"
    );
    assert_eq!(
        (asked, compared),
        (
            (vec![("fstat", false)], vec![("fstat", true)]),
            Err(behind("fstat", &descriptor))
        ),
        "((the reads asked of `record`, the reads asked of the compared file), `links` under a stand-in that \
         fails the compared file's `fstat`)"
    );
}

#[test]
fn a_record_reader_reports_a_not_found_behind_its_open_with_the_read_and_the_opened_file() {
    use std::os::fd::AsRawFd;
    let dir = scratch("reader");
    let path = dir.join("record");
    fs::write(&path, b"kept").unwrap();
    let held = HeldDirectory::open(&dir).unwrap();
    let shown = path.display().to_string();
    let refused = |read: io::Result<Vec<u8>>| read.map_err(|error| cause(&error));
    let (mut seen, mut wanted) = (Vec::new(), Vec::new());
    for (operation, nth) in [("fstat", 0), ("fstat", 1), ("read", 0)] {
        let stand_in = StandIn::not_found(operation, &shown, nth);
        let by_path = refused(Mappings::read_bytes(&path, MAPPINGS_BYTES, |_| true));
        drop(stand_in);
        let stand_in = StandIn::not_found(operation, "record", nth);
        let name = OsStr::new("record");
        let by_name = refused(Mappings::read_bytes_in(&held, name, MAPPINGS_BYTES, |_| {
            true
        }));
        drop(stand_in);
        let file = fs::File::open(&path).unwrap();
        let descriptor = format!("descriptor {}", file.as_raw_fd());
        let stand_in = StandIn::not_found(operation, &descriptor, 0);
        let by_descriptor = refused(Mappings::read_opened(&file, MAPPINGS_BYTES, |_| true));
        drop(stand_in);
        seen.push(((operation, nth), by_path, by_name, by_descriptor));
        wanted.push((
            (operation, nth),
            Err(behind(operation, &shown)),
            Err(behind(operation, "record")),
            Err(behind(operation, &descriptor)),
        ));
    }
    let absent = refused(Mappings::read_bytes(
        &dir.join("absent"),
        MAPPINGS_BYTES,
        |_| true,
    ));
    let plain = refused(Mappings::read_bytes(&path, MAPPINGS_BYTES, |_| true));
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        seen, wanted,
        "((the failed read, its count among the reads of the name: the pin's `fstat` is 0 and the reopened \
         file's is 1), the reader by path, the reader by a held directory's entry, the reader of an opened file \
         at its first read)"
    );
    assert_eq!(
        (absent, plain),
        (Err((io::ErrorKind::NotFound, None)), Ok(b"kept".to_vec())),
        "the controls: (a path with no entry, the record with no stand-in)"
    );
}

#[test]
fn a_failed_metadata_read_of_a_record_s_comparison_with_its_pin_reads_as_invalid_data_with_that_read_s_error()
 {
    use super::held_directory::{Misplaced, UNALIASED};
    let dir = scratch("compared");
    let path = dir.join("record");
    fs::write(&path, b"kept").unwrap();
    let held = HeldDirectory::open(&dir).unwrap();
    let shown = path.display().to_string();
    let unread = |read: io::Result<Vec<u8>>| {
        read.map_err(|error| {
            let held = match Misplaced::of(&error) {
                Some(Misplaced::Unread(name, read)) => Some((name.clone(), read.raw_os_error())),
                _ => None,
            };
            (error.kind(), held, BehindOpen::of(&error).is_some())
        })
    };
    let (mut seen, mut wanted) = (Vec::new(), Vec::new());
    for first in [true, false] {
        let stand_in = StandIn::not_found("fstat", &shown, usize::MAX);
        UNALIASED.set(Some((first, libc::ENOENT)));
        let by_path = unread(Mappings::read_bytes(&path, MAPPINGS_BYTES, |_| true));
        let asked = stand_in.asked_of(&shown);
        drop(stand_in);
        let left = UNALIASED.take();
        UNALIASED.set(Some((first, libc::ENOENT)));
        let name = OsStr::new("record");
        let by_name = unread(Mappings::read_bytes_in(&held, name, MAPPINGS_BYTES, |_| {
            true
        }));
        seen.push((first, (asked, left), by_path, by_name));
        let entry = (std::ffi::OsString::from("record"), Some(libc::ENOENT));
        let refused = Err((io::ErrorKind::InvalidData, Some(entry), false));
        wanted.push((
            first,
            (vec![("fstat", false)], None),
            refused.clone(),
            refused,
        ));
    }
    let plain = unread(Mappings::read_bytes(&path, MAPPINGS_BYTES, |_| true));
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        seen, wanted,
        "(the failed read is the reopened file's for true and the pin's for false, premise (the reads the \
         stand-in was asked of the path, the failure left unspent), the reader by path, the reader by a held \
         directory's entry): each holds (the error's kind, the entry and the errno of its `Misplaced::Unread`, \
         whether it holds a `BehindOpen`)"
    );
    assert_eq!(
        plain,
        Ok(b"kept".to_vec()),
        "the control: the record with no failed read"
    );
}

fn refusal<T>(result: &Result<T, BindError>) -> Result<Cause, String> {
    match result {
        Ok(_) => Err("Ok".to_owned()),
        Err(BindError::Mappings(MappingsError::Io(error))) => Ok(cause(error)),
        Err(other) => Err(format!("{other:?}")),
    }
}

fn bind_eni_beside(
    fixture: &Fixture,
    binder: &super::binder::Binder<super::fixture::FakeKernel>,
    others: &[std::path::PathBuf],
) -> Result<Mappings, BindError> {
    let manifest = Fixture::manifest_of(&fixture.host);
    let metadata = FakeMetadata::new();
    binder.bind(&request(false, true, &metadata, &manifest, others))
}

#[test]
fn a_bind_refuses_where_the_metadata_read_of_its_own_record_answers_not_found() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let record = mappings_path(&fixture.state_dir());
    let planted = b"format=4\n".to_vec();
    fs::write(&record, &planted).unwrap();
    let control = bind_eni_beside(&fixture, &binder, &[]);
    let control = (
        matches!(control, Err(BindError::AlreadyBound { .. })),
        untouched(&binder),
    );
    let stand_in = StandIn::not_found("fstat", MAPPINGS_NAME, 0);
    let result = bind_eni_beside(&fixture, &binder, &[]);
    let asked = stand_in.asked_of(MAPPINGS_NAME);
    let failed = asked.iter().position(|(_, failed)| *failed);
    drop(stand_in);
    let seen = (
        refusal(&result),
        untouched(&binder),
        fs::read(&record).ok(),
        observed(&fixture, ENI_BDF).0,
    );
    if result.is_ok() {
        drop(binder.release(&[]));
    }
    assert_eq!(
        (control, asked.first().copied(), failed),
        ((true, true), Some(("fstat", true)), Some(0)),
        "premise: ((the bind with no stand-in refuses with AlreadyBound, no driver write), the first read \
         asked of the record's name, the place of the failed read among them)"
    );
    assert_eq!(
        seen,
        (
            Ok(behind("fstat", MAPPINGS_NAME)),
            true,
            Some(planted),
            Some("ena".to_owned())
        ),
        "(refusal, no driver write, the record's bytes, ENI driver)"
    );
}

#[test]
fn a_bind_refuses_where_a_read_of_another_owner_s_record_answers_not_found_behind_its_open() {
    type Row = (
        &'static str,
        bool,
        Option<&'static str>,
        (&'static str, usize),
    );
    let rows: [Row; 4] = [
        ("the first lookup", true, Some("consultRead"), ("fstat", 0)),
        (
            "the confirming lookup",
            false,
            Some("confirmAbsent"),
            ("fstat", 0),
        ),
        ("the read's metadata", true, None, ("fstat", 1)),
        ("the read's content", true, None, ("read", 0)),
    ];
    let (mut seen, mut wanted) = (Vec::new(), Vec::new());
    for (row, stands, phase, (operation, nth)) in rows {
        let fixture = Fixture::new(4096);
        let binder = new_binder(&fixture);
        let other = fixture.root.join("owner-2");
        owner_dir(&other).unwrap();
        let record = mappings_path(&other);
        if stands {
            record_at(&record, "format=4\n").unwrap();
        }
        let acted = Rc::new(std::cell::Cell::new(0_usize));
        let ahead = phase.map(|phase| {
            let (counted, name) = (Rc::clone(&acted), record.clone());
            super::replay_control::ahead_of(phase, move || {
                counted.set(counted.get() + 1);
                let changed = match stands {
                    true => fs::remove_file(&name),
                    false => record_at(&name, "format=4\n"),
                };
                changed.unwrap();
            })
        });
        let stand_in = StandIn::not_found(operation, MAPPINGS_NAME, nth);
        let result = bind_eni_beside(&fixture, &binder, std::slice::from_ref(&other));
        let asked = stand_in.asked_of(MAPPINGS_NAME);
        drop(stand_in);
        drop(ahead);
        let recorded = mappings_path(&fixture.state_dir()).exists();
        let driver = observed(&fixture, ENI_BDF).0;
        let outcome = (refusal(&result), untouched(&binder), recorded, driver);
        if recorded {
            drop(binder.release(&[]));
        }
        let failed = asked.iter().filter(|(_, failed)| *failed).count();
        let last = asked.last().copied();
        seen.push((row, (acted.get(), failed, last), outcome));
        wanted.push((
            row,
            (usize::from(phase.is_some()), 1, Some((operation, true))),
            (
                Ok(behind(operation, MAPPINGS_NAME)),
                true,
                false,
                Some("ena".to_owned()),
            ),
        ));
    }
    assert_eq!(
        seen, wanted,
        "(the read that answers NotFound behind its open, premise (the act's runs, the reads the stand-in \
         failed, the last read asked of the record's name), (refusal, no driver write, recorded, ENI driver))"
    );
}

#[test]
fn a_local_record_whose_metadata_read_answers_not_found_behind_its_open_reads_as_unreadable() {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let control = (setup.lock.held(&own), setup.lock.release_held(&own));
    let stand_in = StandIn::not_found("fstat", super::authority::AUTHORITY_NAME, 0);
    let held = setup.lock.held(&own);
    let asked = stand_in.asked_of(super::authority::AUTHORITY_NAME);
    drop(stand_in);
    let stand_in = StandIn::not_found("fstat", super::authority::AUTHORITY_NAME, 0);
    let released = setup.lock.release_held(&own);
    drop(stand_in);
    assert_eq!(
        (control, asked),
        ((Ok(false), Ok(())), vec![("fstat", true)]),
        "premise: ((the hold's read, its release) with no stand-in, the reads asked of the record's name)"
    );
    assert_eq!(
        (held, released),
        (
            Err(Local::Unreadable),
            Err(AdmissionError::RecordCodec(RecordError::Length))
        ),
        "(the hold's read, its release): a record whose open succeeds is no absent record"
    );
}

#[test]
fn a_hold_whose_probe_answers_not_found_behind_its_open_neither_reads_as_absent_nor_releases() {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let path = hold_path(&setup, &own);
    let name = path.file_name().unwrap().to_str().unwrap().to_owned();
    let mut local = owner_records(&setup);
    local.hold(&own).unwrap();
    let bytes = fs::read(&path).unwrap();
    let stand_in = StandIn::not_found("fstat", &name, 0);
    let held = setup.lock.held(&own);
    let asked = stand_in.asked_of(&name);
    drop(stand_in);
    let stand_in = StandIn::not_found("fstat", &name, 0);
    let released = setup.lock.release_held(&own);
    drop(stand_in);
    let stands = (
        hold_files(&setup),
        fs::read(&path).ok() == Some(bytes),
        setup.lock.held(&own),
    );
    let removed = (setup.lock.release_held(&own), hold_files(&setup));
    assert_eq!(
        (asked, removed),
        (vec![("fstat", true)], (Ok(()), 0)),
        "premise: (the reads asked of the hold's name, (a release with no stand-in, the hold files it leaves))"
    );
    assert_eq!(
        (held, released, stands),
        (
            Err(Local::Unreadable),
            Err(unwritten_by(
                LocalEntry::Unconfirmed,
                LocalStep::Removal,
                IoCause::Kind(io::ErrorKind::Other)
            )),
            (1, true, Ok(true))
        ),
        "(the hold's read, its release, (hold files, the hold keeps its bytes, the read with no stand-in))"
    );
}

#[test]
fn a_release_whose_second_probe_answers_not_found_behind_its_open_writes_no_standing_hold_over() {
    let setup = owner_setup();
    let own = crate::failover::fresh::tests::local_record();
    let path = hold_path(&setup, &own);
    let name = path.file_name().unwrap().to_str().unwrap().to_owned();
    let mut local = owner_records(&setup);
    local.hold(&own).unwrap();
    let planted = [0x5a; 64];
    fs::write(&path, planted).unwrap();
    SCRIPT.set(Some(Script {
        outcomes: vec![(RecordStep::Unlink, Scripted::Errno(libc::EIO))],
        reached: vec![],
        observe: Box::new(|_| {}),
    }));
    let stand_in = StandIn::not_found("fstat", &name, 1);
    let released = setup.lock.release_held(&own);
    let asked = stand_in.asked_of(&name);
    let asked = asked[..asked.len().min(2)].to_vec();
    drop(stand_in);
    let script = SCRIPT.take().unwrap();
    let steps: Vec<_> = script
        .reached
        .into_iter()
        .map(|reached| reached.0)
        .collect();
    let write_back = steps.iter().position(|at| *at == RecordStep::Create);
    let write_back = write_back.map(|at| steps[at..].to_vec());
    let stands = (fs::read(&path).ok(), hold_files(&setup));
    let decodes = LocalRecord::decode(&planted).is_ok();
    let removed = (setup.lock.release_held(&own), hold_files(&setup));
    assert_eq!(
        (script.outcomes.len(), asked, decodes, removed),
        (
            0,
            vec![("fstat", false), ("fstat", true)],
            false,
            (Ok(()), 0)
        ),
        "premise: (scripted outcomes left, the first two reads asked of the hold's name, the planted bytes \
         decode, (a release with no stand-in, the hold files it leaves))"
    );
    assert_eq!(
        (released, write_back, stands),
        (
            Err(unwritten(
                LocalEntry::Unconfirmed,
                LocalStep::Removal,
                libc::EIO
            )),
            Some(vec![RecordStep::Create]),
            (Some(planted.to_vec()), 1)
        ),
        "(the release, the steps from the write-back's create, (the entry's bytes, hold files)): the exclusive \
         create fails at the entry that stands"
    );
}

#[test]
fn the_overflow_user_id_read_reports_a_not_found_behind_its_pin_as_an_error_of_the_read() {
    let dir = scratch("overflow");
    let file = dir.join("overflowuid");
    fs::write(&file, "65534\n").unwrap();
    let shown = file.display().to_string();
    let kind = |read: io::Result<u32>| read.map_err(|error| error.kind());
    let control = kind(super::lock::overflow_uid_at(&file));
    let absent = kind(super::lock::overflow_uid_at(&dir.join("absent")));
    let stand_in = StandIn::not_found("fstat", &shown, 0);
    let behind = kind(super::lock::overflow_uid_at(&file));
    let asked = stand_in.asked_of(&shown);
    drop(stand_in);
    let stand_in = StandIn::not_found("read", &shown, 0);
    let behind_read = kind(super::lock::overflow_uid_at(&file));
    let asked_read = stand_in.asked_of(&shown);
    drop(stand_in);
    fs::remove_dir_all(dir).unwrap();
    assert_eq!(
        (control, absent, behind, asked, behind_read, asked_read),
        (
            Ok(65534),
            Err(io::ErrorKind::NotFound),
            Err(io::ErrorKind::Other),
            vec![("fstat", true)],
            Err(io::ErrorKind::Other),
            vec![("fstat", false), ("read", true)]
        ),
        "(the read of a regular file, of an absent path, of the file where the pin's `fstat` answers `ENOENT`, \
         the reads the stand-in was asked for the file, the read of the file where the data read answers \
         `ENOENT`, the reads the stand-in was asked for the file)"
    );
}
