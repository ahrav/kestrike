//! The `prepare` case's writer: what it lays, what it refuses, and what a gated open reads of it.

use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use super::super::cell::binding::{Host, OwnerLock, RecordStep, SCRIPT, Script, Scripted};
use super::super::cell::commands::{own_euid, ruled_by};
use super::super::cell::inputs::{Reader, placed};
use super::super::cell::owner::{Opened, Overlap};
use super::super::cell::rules::OPENED_FRESH;
use super::authority::{
    ATTACHMENT, Assigned, INSTANCE, QUIET, Unlaid, VOLUME, ZONE, assigned, based, held_by,
    held_synced, holder_synced, inputs, inputs_for, laid, locked, locked_by, prepared, prepared_as,
    prepared_by, reason, record, stated, stated_by, unlocked, zoned,
};
use super::commands::local_records;
use super::commands_tests::custody::Cycle;
use super::instant_tests::heard;
use super::owner::Tenured;
use super::owner_tests::{Doubled, Run, entry as device, rig, shape, tenured_by};
use crate::bind::authority_tests::{Placement, Setup, owner_records, owner_setup};
use crate::bind::fixture::{Live, in_own_working_directory};
use crate::bind::{DeviceKind, FreshRecords, Mappings, STAGING_SUFFIX, identity_reach};
use crate::failover::admission::AdmissionError;
use crate::failover::evidence::Pair;
use crate::failover::fresh::LocalRecords;
use crate::failover::record::{LocalRecord, RecordError};
use crate::failover::records::Reach;
use crate::failover::restart::{Local, LocalSource};
use crate::storage::gate_fixture;
use crate::storage::owner_fixture::TestPlatform;

fn sample() -> LocalRecord {
    crate::failover::fresh::tests::local_record()
}

/// The pair a gated open demands, as the gate fixture states it: the cases compare with this value and hand
/// the code under test no pair.
fn own() -> Pair {
    gate_fixture::own()
}

/// A pair that differs from the demanded one in its host ID alone.
fn hosted() -> Pair {
    Pair {
        exhid: gate_fixture::foreign().exhid,
        key: own().key,
    }
}

/// A setup whose state directory holds no local record.
fn unlaid() -> Setup {
    let setup = owner_setup();
    std::fs::remove_file(setup.state.join("authority")).unwrap();
    assert_eq!(LocalSource::local(&setup.lock), Err(Local::Absent));
    setup
}

/// One gated tenure over `setup` that demands `pair` of the local record. Its local source refuses a record of
/// another binding than the sample's, or of another incarnation than the pair's key.
fn opened(setup: &Setup, pair: Pair) -> Tenured {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let local = FreshRecords {
        key: pair.key,
        ..owner_records(setup)
    };
    let run = Run {
        pair,
        local: Some(local),
        ..Run::of(1)
    };
    tenured_by(&mut rig, &mut Doubled::new(), setup, run)
}

/// The device, the inode, the mode and the length of the entry `path` names, read without following a link.
fn entry(path: &Path) -> (u64, u64, u32, u64) {
    let meta = std::fs::symlink_metadata(path).unwrap();
    (meta.dev(), meta.ino(), meta.mode(), meta.len())
}

fn scripted(step: RecordStep) {
    SCRIPT.set(Some(Script {
        outcomes: vec![(step, Scripted::Errno(libc::EIO))],
        reached: Vec::new(),
        observe: Box::new(|_| {}),
    }));
}

/// Whether the step [`scripted`] named was reached and took its failure.
fn taken_failure() -> bool {
    let script = SCRIPT.take().expect("the script the case set");
    script.outcomes.is_empty()
}

/// A record laid under the pair a gated open demands reads back with its binding and that pair, under mode 0600,
/// and the open passes its preflight: it opens cold over the empty store.
#[test]
fn the_laid_record_reads_back_with_its_binding_and_pair_and_passes_the_gated_preflight() {
    let mut setup = unlaid();
    let lay = record(sample().binding().clone(), own());
    assert_eq!(laid(&mut setup.lock, &lay), Ok(()));
    let read = LocalSource::local(&setup.lock).unwrap();
    assert_eq!((read.binding(), read.pair()), (sample().binding(), own()));
    assert_eq!(entry(&setup.state.join("authority")).2 & 0o7777, 0o600);
    let tenured = opened(&setup, own());
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, OPENED_FRESH),
        "{tenured:?}"
    );
}

/// The control: a record laid under another host ID than the open demands. The record reads, and the preflight
/// refuses the open as `pair` ahead of the start's own record.
#[test]
fn a_record_laid_under_another_pair_is_refused_at_the_gated_preflight_as_pair() {
    let mut setup = unlaid();
    assert_ne!(hosted(), own());
    let lay = record(sample().binding().clone(), hosted());
    assert_eq!(laid(&mut setup.lock, &lay), Ok(()));
    assert_eq!(LocalSource::local(&setup.lock).unwrap().pair(), hosted());
    let tenured = opened(&setup, own());
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "pair"),
        "{tenured:?}"
    );
    assert!(
        !setup.state.join("cell-gated.1").exists(),
        "the preflight refuses ahead of the start's record"
    );
}

/// The writer lays once. A record that reads, an entry that decodes as no record, an entry of another mode than
/// the local source reads and a link that names no entry each read as their own refusal, and each stays as it
/// stood: the same entry, of the same mode and bytes.
#[test]
fn a_standing_entry_is_refused_as_what_it_is_and_left_as_it_stood() {
    let lay = record(sample().binding().clone(), hosted());
    let invalid = format!("{:?}", Local::Invalid(RecordError::Length));
    let unreadable = format!("{:?}", Local::Unreadable);
    let rows: [(Option<&[u8]>, u32, &str); 3] = [
        (None, 0o600, "a record that reads"),
        (Some(b"no record"), 0o600, invalid.as_str()),
        (None, 0o644, unreadable.as_str()),
    ];
    for (planted, mode, found) in rows {
        let mut setup = owner_setup();
        let path = setup.state.join("authority");
        if let Some(bytes) = planted {
            std::fs::write(&path, bytes).unwrap();
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        let stood = (entry(&path), std::fs::read(&path).unwrap());
        let refused = laid(&mut setup.lock, &lay);
        let row = format!("{planted:?} {mode:o}");
        assert_eq!(refused, Err(Unlaid::Standing(found.to_owned())), "{row}");
        assert_eq!(
            (entry(&path), std::fs::read(&path).unwrap()),
            stood,
            "{row}"
        );
    }
    let mut setup = unlaid();
    let path = setup.state.join("authority");
    let target = setup.state.join("no-such-entry");
    std::os::unix::fs::symlink(&target, &path).unwrap();
    let stood = entry(&path);
    let refused = laid(&mut setup.lock, &lay);
    assert_eq!(
        refused,
        Err(Unlaid::Standing(unreadable)),
        "a dangling link"
    );
    assert_eq!(
        (entry(&path), std::fs::read_link(&path).unwrap()),
        (stood, target.clone())
    );
    assert!(std::fs::symlink_metadata(&target).is_err());
}

/// Two refusals that leave the state directory with no record: a state directory the local record's check
/// refuses reads as `Directory`, and a record the repository's writer cannot encode as `Unwritten` with the
/// codec's refusal, which the writer returns ahead of its first file.
#[test]
fn a_refused_directory_and_an_unencodable_record_read_as_themselves_and_lay_nothing() {
    let mut setup = unlaid();
    let path = setup.state.join("authority");
    let lay = record(sample().binding().clone(), own());
    std::fs::set_permissions(&setup.state, std::fs::Permissions::from_mode(0o750)).unwrap();
    let refused = laid(&mut setup.lock, &lay).unwrap_err();
    assert!(matches!(refused, Unlaid::Directory(_)), "{refused:?}");
    std::fs::set_permissions(&setup.state, std::fs::Permissions::from_mode(0o700)).unwrap();
    let spaced = crate::failover::record::Binding {
        attachment: "two words".to_owned(),
        ..sample().binding().clone()
    };
    let refused = laid(&mut setup.lock, &record(spaced, own()));
    let codec = "RecordCodec(Field)".to_owned();
    assert_eq!(refused, Err(Unlaid::Unwritten(codec)));
    assert!(!path.exists());
}

/// A write step that fails reads as `Unwritten`. Ahead of the rename it leaves no entry. Behind the rename the
/// entry stands and reads, and the next lay refuses it as standing and leaves it as it stood.
#[test]
fn a_failed_write_step_reads_as_unwritten_and_an_entry_behind_the_rename_stands() {
    let rows = [
        (RecordStep::Create, false),
        (RecordStep::FileSync, false),
        (RecordStep::Rename, false),
        (RecordStep::DirectoryOpen, true),
        (RecordStep::DirectorySync, true),
    ];
    for (step, stands) in rows {
        let mut setup = unlaid();
        let path = setup.state.join("authority");
        let lay = record(sample().binding().clone(), own());
        scripted(step);
        let refused = laid(&mut setup.lock, &lay);
        assert!(taken_failure(), "{step:?}: the lay reaches the step");
        let cause = match stands {
            true => "input/output error",
            false => "Input/output error (os error 5)",
        };
        let durable = format!("DurableWrite(authority: write: {cause})");
        assert_eq!(refused, Err(Unlaid::Unwritten(durable)), "{step:?}");
        assert_eq!(path.exists(), stands, "{step:?}");
        if stands {
            assert_eq!(LocalSource::local(&setup.lock).as_ref(), Ok(&lay));
            let stood = entry(&path);
            let standing = Unlaid::Standing("a record that reads".to_owned());
            assert_eq!(laid(&mut setup.lock, &lay), Err(standing), "{step:?}");
            assert_eq!(entry(&path), stood, "{step:?}");
        }
    }
}

#[test]
fn a_record_laid_under_a_mask_that_clears_an_owner_bit_reads_back_at_mode_0600_and_stands() {
    in_own_working_directory(|| {
        let mut setup = unlaid();
        let path = setup.state.join("authority");
        let lay = record(sample().binding().clone(), own());
        // SAFETY: `umask` takes no pointer and cannot fail. `in_own_working_directory` gave this thread file
        // system attributes of its own, so the mask changes for this thread alone.
        let inherited = unsafe { libc::umask(0o277) };
        let first = laid(&mut setup.lock, &lay);
        // SAFETY: as above; the call puts the thread's first mask back.
        unsafe { libc::umask(inherited) };
        assert_eq!(first, Ok(()));
        assert_eq!(entry(&path).2 & 0o7777, 0o600);
        let stood = entry(&path);
        let again = laid(&mut setup.lock, &lay);
        let standing = Unlaid::Standing("a record that reads".to_owned());
        assert_eq!(again, Err(standing));
        assert_eq!(entry(&path), stood);
    });
}

/// The second control of the read-back: a retained refusal of the record's binding that outlived the directory's
/// last record. The local source reports the record absent, the writer lays it, and the source then refuses it
/// as retained, as a gated open would. The lay reads `Unread`; with no such marker the same lay passes.
#[test]
fn a_record_laid_beside_a_retained_refusal_of_its_binding_reads_unread() {
    let mut setup = unlaid();
    let lay = record(sample().binding().clone(), own());
    let mut retaining = FreshRecords {
        key: own().key,
        ..owner_records(&setup)
    };
    retaining.retain_refusal(&lay).unwrap();
    assert_eq!(LocalSource::local(&setup.lock), Err(Local::Absent));
    let refused = laid(&mut setup.lock, &lay);
    let retained = format!("{:?}", Local::Retained);
    assert_eq!(refused, Err(Unlaid::Unread(retained)));
    assert!(setup.state.join("authority").exists());
}

fn worded(cycle: &mut Cycle, words: &[(&str, Option<&str>)]) {
    for (short, value) in words {
        let name = Reader::name(short);
        match value {
            Some(value) => cycle.vars.insert(name, (*value).to_owned()),
            None => cycle.vars.remove(&name),
        };
    }
}

/// Hands `cycle` the case's three words.
fn handed(cycle: &mut Cycle, [instance, volume, attachment]: [&str; 3]) {
    let words = [
        (INSTANCE, Some(instance)),
        (VOLUME, Some(volume)),
        (ATTACHMENT, Some(attachment)),
    ];
    worded(cycle, &words);
}

/// The instance and the volume of the cycle's mappings file, with an attachment: the words a cell hands the case.
fn taken() -> [String; 3] {
    let mappings = crate::bind::mappings_tests::sample(None);
    let volume = mappings.nvme.expect("the sample records a volume").volume;
    [mappings.instance, volume, "attach-1".to_owned()]
}

/// Leaves `cycle` as a wipe leaves a cell ahead of `prepare`: the case's four variables and no other, and a
/// state directory with no mappings file.
fn wiped(cycle: &mut Cycle) {
    let read = ["STATE", INSTANCE, VOLUME, ATTACHMENT].map(Reader::name);
    cycle.vars.retain(|name, _| read.contains(name));
    std::fs::remove_file(cycle.state.join("mappings")).unwrap();
    let left = std::fs::read_dir(&cycle.state).unwrap().count();
    assert_eq!(left, 0, "premise: the state directory holds no entry");
}

/// Puts the cycle's mappings file back, as the first `start` writes it behind `prepare`.
fn mapped(cycle: &Cycle) {
    let mappings = crate::bind::mappings_tests::sample(None);
    mappings.write(&cycle.state.join("mappings")).unwrap();
}

/// `local` reads the state directory's record as the gated tenure's local source reads it: under the binding of
/// the locked mappings file and the incarnation of the demanded pair's key.
fn local(cycle: &Cycle) -> Result<LocalRecord, Local> {
    let lock = OwnerLock::acquire(&cycle.state).unwrap();
    let fresh = local_records(&lock.0, &cycle.records(&cycle.host.0));
    LocalSource::local(&fresh)
}

/// The three words and the pair of `record`.
fn words_of(record: &LocalRecord) -> ([&str; 3], Pair) {
    let binding = record.binding();
    let words = [&binding.instance, &binding.volume, &binding.attachment];
    (words.map(String::as_str), record.pair())
}

/// Holds `state` as the command does behind the cell's rule, under the cell's own classifier.
fn held(state: &Path) -> std::fs::File {
    held_by(state, own_euid(), &placed).unwrap()
}

/// A writer that tries the owner lock of `state` at each write, as another command of the cell would while the
/// case reports, and keeps what it is handed.
struct Locking<'s> {
    state: &'s Path,
    took: Vec<bool>,
    line: Vec<u8>,
}

impl std::io::Write for Locking<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.took.push(OwnerLock::acquire(self.state).is_ok());
        self.line.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A word the command cannot take ends the command with 2 and names its variable: a word that is unset or
/// outside its variable's rule, a state path whose socket path has no room, and an overlap check that cannot
/// read the device directory. So does a caller that is not root, and one that is root where the host's PID
/// namespace does not read. Each leaves the state directory with no record and no lock file, and a refused word
/// ends 2 beside a held owner lock as well. The words a cell hands the case give the demanded pair's record of
/// them.
#[test]
fn prepare_refuses_a_word_it_cannot_take_ahead_of_the_owner_lock() {
    let _live = Live::enter();
    let host = Host::system();
    let mut cycle = Cycle::new();
    let words = taken();
    let [instance, volume, attachment] = words.each_ref().map(String::as_str);
    let long = "a".repeat(64);
    let refused = [
        (INSTANCE, [None, Some(volume), Some(attachment)]),
        (VOLUME, [Some(instance), None, Some(attachment)]),
        (ATTACHMENT, [Some(instance), Some(volume), None]),
        (INSTANCE, [Some("i-12"), Some(volume), Some(attachment)]),
        (
            INSTANCE,
            [Some("I-0123456789ABCDEF0"), Some(volume), Some(attachment)],
        ),
        (
            VOLUME,
            [
                Some(instance),
                Some("vol0123456789abcdef0"),
                Some(attachment),
            ],
        ),
        (VOLUME, [Some(instance), Some("vol-"), Some(attachment)]),
        (ATTACHMENT, [Some(instance), Some(volume), Some("")]),
        (
            ATTACHMENT,
            [Some(instance), Some(volume), Some("two words")],
        ),
        (
            ATTACHMENT,
            [Some(instance), Some(volume), Some(long.as_str())],
        ),
    ];
    let entries = ["authority", "bind.lock"].map(|name| cycle.state.join(name));
    let untouched = || entries.iter().all(|entry| !entry.exists());
    let mut out = Vec::new();
    let text = inputs();
    for (named, row) in refused {
        let words = [(INSTANCE, row[0]), (VOLUME, row[1]), (ATTACHMENT, row[2])];
        worded(&mut cycle, &words);
        let why = stated(&cycle.var()).unwrap_err();
        let name = Reader::name(named);
        let given = words.iter().find(|(short, _)| *short == named);
        match given.and_then(|(_, word)| *word) {
            None => assert_eq!(why, format!("{name} is not set"), "{row:?}"),
            Some(_) => assert!(
                why.starts_with(&name) && text.contains(&why),
                "{row:?}: the case's own text states the rule of {why}"
            ),
        }
        let root = (own_euid(), (0, &host));
        assert_eq!(prepared(&cycle.var(), root, &mut out), 2, "{row:?}");
        assert!(untouched(), "{row:?}");
    }
    handed(&mut cycle, [instance, volume, attachment]);
    let (state, lay) = stated(&cycle.var()).unwrap();
    assert_eq!(state, cycle.state);
    assert_eq!(words_of(&lay), ([instance, volume, attachment], own()));
    let unread = |_: &Path| Overlap::DeviceUnread(std::io::ErrorKind::PermissionDenied);
    assert_eq!(
        stated_by(&cycle.var(), &unread),
        Err("device-directory view PermissionDenied".to_owned())
    );
    let root = (own_euid(), (0, &host));
    let stated_name = Reader::name("STATE");
    let given = cycle.vars.remove(&stated_name).unwrap();
    let unset = format!("{stated_name} is not set");
    assert_eq!(stated(&cycle.var()), Err(unset));
    assert_eq!(prepared(&cycle.var(), root, &mut out), 2, "no state word");
    // `<state>/owner.sock` fits a Unix socket address at 107 bytes and not at 108.
    let room = cycle.state.parent().unwrap().to_owned();
    let spelled = room.as_os_str().len() + 1;
    assert!(spelled < 96, "premise: the fixture leaves a name its room");
    for (length, fits) in [(96, true), (97, false)] {
        let deep = room.join("s".repeat(length - spelled));
        std::fs::create_dir(&deep).unwrap();
        std::fs::set_permissions(&deep, std::fs::Permissions::from_mode(0o700)).unwrap();
        (cycle.vars).insert(stated_name.clone(), deep.to_str().unwrap().to_owned());
        let read = stated(&cycle.var()).map(|(state, _)| state);
        let expected = if fits {
            Ok(deep.clone())
        } else {
            let rule = "a directory whose owner.sock path fits a Unix socket address: that path is 108 bytes, and an address takes at most 107 bytes with no NUL byte";
            Err(format!("{stated_name}: {}: {rule}", deep.display()))
        };
        assert_eq!(read, expected, "{length}");
        if !fits {
            assert_eq!(prepared(&cycle.var(), root, &mut out), 2, "{length}");
            assert_eq!(std::fs::read_dir(&deep).unwrap().count(), 0, "{length}");
        }
    }
    cycle.vars.insert(stated_name, given);
    let unprivileged = (own_euid(), (1000, &host));
    assert_eq!(prepared(&cycle.var(), unprivileged, &mut out), 2);
    // The cycle's host gives no PID namespace to read, in whatever namespace the case runs.
    assert!(cycle.host.in_initial_pid_namespace().is_err());
    let outside = (own_euid(), (0, &cycle.host));
    assert_eq!(prepared(&cycle.var(), outside, &mut out), 2);
    assert!(untouched() && out.is_empty());
    let held = OwnerLock::acquire(&cycle.state).unwrap();
    worded(&mut cycle, &[(ATTACHMENT, Some("two words"))]);
    let behind = prepared(&cycle.var(), root, &mut out);
    assert_eq!(behind, 2, "a refused word ends 2 beside a held lock");
    drop(held);
}

/// Behind its admission the command lays the record of its words once, in a state directory as a wipe leaves
/// it, and prints its line with the owner lock released. It ends 1 beside a held lock, beside a directory the
/// local record's check refuses and beside the record it laid, which stays as it stood, whether the later words
/// are the same or others. The gated tenure's local source then reads the record with the demanded pair.
#[test]
fn the_admitted_command_lays_its_record_once_and_the_tenure_s_local_source_reads_it() {
    let _live = Live::enter();
    let mut cycle = Cycle::new();
    let words = taken();
    let [instance, volume, attachment] = words.each_ref().map(String::as_str);
    handed(&mut cycle, [instance, volume, attachment]);
    wiped(&mut cycle);
    let (state, lay) = stated(&cycle.var()).unwrap();
    let path = cycle.state.join("authority");
    let dir = held(&state);
    let mut out = Locking {
        state: &state,
        took: Vec::new(),
        line: Vec::new(),
    };
    let holder = OwnerLock::acquire(&cycle.state).unwrap();
    assert_eq!(locked(&dir, &lay, &mut out), 1, "a held lock");
    drop(holder);
    std::fs::set_permissions(&cycle.state, std::fs::Permissions::from_mode(0o750)).unwrap();
    assert_eq!(locked(&dir, &lay, &mut out), 1, "a refused directory");
    std::fs::set_permissions(&cycle.state, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(!path.exists() && out.line.is_empty(), "no record, no line");
    assert_eq!(locked(&dir, &lay, &mut out), 0);
    assert_eq!(out.took, [true], "the lock is free while the line prints");
    assert!(!cycle.state.join("mappings").exists());
    let printed = out.line.clone();
    let line = std::str::from_utf8(&printed).unwrap();
    let object = line.strip_prefix("\nAUTHORITY ").unwrap();
    let object = object.strip_suffix('\n').unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(object).unwrap(),
        serde_json::json!({"instance": instance, "volume": volume, "attachment": attachment})
    );
    let stood = entry(&path);
    mapped(&cycle);
    let read = local(&cycle).unwrap();
    assert_eq!(words_of(&read), ([instance, volume, attachment], own()));
    for later in ["attach-later", attachment] {
        worded(&mut cycle, &[(ATTACHMENT, Some(later))]);
        let (state, lay) = stated(&cycle.var()).unwrap();
        assert_eq!(locked(&held(&state), &lay, &mut out), 1, "{later}");
        assert_eq!(entry(&path), stood, "{later}");
    }
    assert_eq!(out.line, printed, "one line, of the one record laid");
}

/// What a failure behind the write leaves. A line that does not print, and a directory sync that fails behind
/// the writer's rename, each end the command with 1 beside the record it laid, which the tenure's local source
/// reads; a later prepare of the cycle ends 1 beside that record and prints nothing.
#[test]
fn a_failure_behind_the_write_ends_1_beside_the_record_and_a_later_prepare_ends_1() {
    let _live = Live::enter();
    let words = taken();
    let words = words.each_ref().map(String::as_str);
    for unsynced in [false, true] {
        let mut cycle = Cycle::new();
        handed(&mut cycle, words);
        let (state, lay) = stated(&cycle.var()).unwrap();
        let dir = held(&state);
        let mut out = Vec::new();
        if unsynced {
            scripted(RecordStep::DirectorySync);
            assert_eq!(locked(&dir, &lay, &mut out), 1);
            assert!(taken_failure(), "the write reaches its directory sync");
        } else {
            let mut full: &mut [u8] = &mut [];
            assert_eq!(locked(&dir, &lay, &mut full), 1);
        }
        assert_eq!(local(&cycle).as_ref(), Ok(&lay), "{unsynced}");
        assert_eq!(locked(&dir, &lay, &mut out), 1, "{unsynced}");
        assert!(out.is_empty(), "{unsynced}");
    }
}

/// The command writes over no `authority` entry that takes the record's name between its look and its
/// publish. The step script's observer stands in for a writer that holds no owner lock: at the rename step
/// that finds the record's staging entry standing, which lies behind the look that read the name free and
/// ahead of the publish, it writes an entry through `std::fs`. The command then ends 1 and prints nothing,
/// the entry holds the planted bytes under the planted inode, the write ends at that rename and no staging
/// entry stands. Each form of the command is a row: the three-word form, and the single-host form, which
/// lays `host.key` and `assignment` ahead of the record. In each row the command tells the refusal on its
/// standard error in the words of an entry that stood at the publish, with the wipe's words the reasons
/// share: a command that reported the writer's refusal of a taken name as its general write error would end
/// with the same status, the same empty output and the same directory, and tell other words. The case holds
/// both forms of the command to the outcome of an entry planted behind the look; the observer runs ahead of
/// the publish's closure, so which system call publishes is read from the source and not from this case.
/// The commands run in a child whose standard error the case reads.
#[test]
fn an_entry_placed_between_the_look_and_the_publish_stays_byte_for_byte_and_prepare_ends_1() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::authority_tests::an_entry_placed_between_the_look_and_the_publish_stays_byte_for_byte_and_prepare_ends_1",
        std::time::Duration::from_secs(120),
        each_form_ended_beside_an_entry_placed_at_its_publish,
    );
}

fn each_form_ended_beside_an_entry_placed_at_its_publish() {
    const PLANTED: &[u8] = b"an entry of another writer";
    let _live = Live::enter();
    let words = taken();
    let signed = Assigned::new("us-east-1a".to_owned(), Reach::Instance).unwrap();
    let ended = [None, Some((&signed, &KEYS[0]))].map(|signing| {
        let mut cycle = Cycle::new();
        handed(&mut cycle, words.each_ref().map(String::as_str));
        wiped(&mut cycle);
        let (state, lay) = stated(&cycle.var()).unwrap();
        let dir = held(&state);
        let path = state.join("authority");
        let staging = state.join(format!("authority{STAGING_SUFFIX}"));
        let planted = std::rc::Rc::new(std::cell::Cell::new(None));
        let (at, seen) = (path.clone(), planted.clone());
        SCRIPT.set(Some(Script {
            outcomes: Vec::new(),
            reached: Vec::new(),
            observe: Box::new(move |step| {
                if step == RecordStep::Rename && staging.exists() {
                    std::fs::write(&at, PLANTED).unwrap();
                    seen.set(Some(entry(&at)));
                }
            }),
        }));
        let mut out = Vec::new();
        let (status, told) = heard(|| locked_by(&dir, (&lay, signing), &mut out));
        let script = SCRIPT.take().expect("the script the case set");
        let stands =
            planted.get() == Some(entry(&path)) && std::fs::read(&path).unwrap() == PLANTED;
        let names = std::fs::read_dir(&state).unwrap();
        let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        let printed = String::from_utf8(out).unwrap();
        (
            (status, told),
            stands,
            names,
            printed,
            script.reached.last().copied(),
        )
    });
    let names = |names: &[&str]| -> Vec<_> { names.iter().map(std::ffi::OsString::from).collect() };
    let rename = Some((RecordStep::Rename, None));
    let single = ["assignment", "authority", "bind.lock", "host.key"];
    let refused = || {
        let told = format!(
            "cell: the state directory's authority record does not read as absent (an entry that stood at \
             the publish): prepare lays one once in a cycle, behind a wipe, which runs only {QUIET}\n"
        );
        (Some(1), told)
    };
    let expected = [
        (
            refused(),
            true,
            names(&["authority", "bind.lock"]),
            String::new(),
            rename,
        ),
        (refused(), true, names(&single), String::new(), rename),
    ];
    assert_eq!(
        ended, expected,
        "for each form of the command: its status and what it told, whether the planted bytes stand under \
         the planted inode, the state directory's names, what it printed, and the last step its write reached"
    );
}

/// The single-host command holds the state directory to the local record's check again ahead of the record's
/// write, behind its writes of `host.key` and `assignment`. The step script's observer stands in for a writer
/// that holds no owner lock: at the rename step that finds the assignment's staging entry standing, which lies
/// behind the look that admitted the directory and ahead of the record's write, it sets the state directory
/// to mode 0750, which that check refuses. The command then ends 1, tells the refused directory as the
/// record's write names it, with the wipe's words the reasons share, and prints nothing. It makes no third
/// file: its write reaches two creations, and the directory holds the lock file and the two other files, with
/// no entry under the record's name or its staging name. A command that checked the directory at its look
/// alone writes and syncs the record there and refuses only its read back, with the record left standing. The
/// command runs in a child whose standard error the case reads.
#[test]
fn a_directory_refused_behind_the_two_other_writes_ends_prepare_1_ahead_of_the_record_s_write() {
    crate::exact_child::run(
        "storage::device::spdk::hardware_tests::gated::authority_tests::a_directory_refused_behind_the_two_other_writes_ends_prepare_1_ahead_of_the_record_s_write",
        std::time::Duration::from_secs(120),
        || {
            let _live = Live::enter();
            let words = taken();
            let signed = Assigned::new("us-east-1a".to_owned(), Reach::Instance).unwrap();
            let mut cycle = Cycle::new();
            handed(&mut cycle, words.each_ref().map(String::as_str));
            wiped(&mut cycle);
            let (state, lay) = stated(&cycle.var()).unwrap();
            let dir = held(&state);
            let staging = state.join(format!("assignment{STAGING_SUFFIX}"));
            let held_state = state.clone();
            SCRIPT.set(Some(Script {
                outcomes: Vec::new(),
                reached: Vec::new(),
                observe: Box::new(move |step| {
                    if step == RecordStep::Rename && staging.exists() {
                        let mode = std::fs::Permissions::from_mode(0o750);
                        std::fs::set_permissions(&held_state, mode).unwrap();
                    }
                }),
            }));
            let mut out = Vec::new();
            let signing = Some((&signed, &KEYS[0]));
            let (status, told) = heard(|| locked_by(&dir, (&lay, signing), &mut out));
            let script = SCRIPT.take().expect("the script the case set");
            let creations = script.reached.iter();
            let creations = creations.filter(|(step, _)| *step == RecordStep::Create);
            let names = std::fs::read_dir(&state).unwrap();
            let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            let ended = (
                status,
                told,
                entry(&state).2 & 0o7777,
                creations.count(),
                names,
                String::from_utf8(out).unwrap(),
            );
            let reason = format!(
                "cell: the authority record: StateDirectory; its entry may stand, and a wipe removes it, only \
                 {QUIET}\n"
            );
            let others = ["assignment", "bind.lock", "host.key"].map(std::ffi::OsString::from);
            let expected = (Some(1), reason, 0o750, 2, others.to_vec(), String::new());
            assert_eq!(
                ended, expected,
                "the command's status, what it told, the state directory's mode, the creations its write \
                 reached, the state directory's names, and what it printed"
            );
        },
    );
}

/// The controls of the tenure's reading: a record laid for another volume, or for another instance, than the
/// mappings file records is laid, and the tenure's local source refuses it as `Binding`, which a gated open
/// reports as `local`.
#[test]
fn a_record_laid_for_another_volume_or_instance_is_refused_by_the_tenure_s_local_source() {
    let _live = Live::enter();
    let words = taken();
    let [instance, volume, attachment] = words.each_ref().map(String::as_str);
    let others = [
        (instance, "vol-0fffffffffffffff0"),
        ("i-0fffffffffffffff0", volume),
    ];
    for (instance, volume) in others {
        let mut cycle = Cycle::new();
        handed(&mut cycle, [instance, volume, attachment]);
        let (state, lay) = stated(&cycle.var()).unwrap();
        assert_eq!(locked(&held(&state), &lay, &mut Vec::new()), 0);
        assert_eq!(local(&cycle), Err(Local::Binding), "{instance} {volume}");
    }
}

/// The command holds the state directory behind the cell's rule and takes its lock, writes and reads back
/// inside that one. Here the rule admits the path and the hold opens it, and the path's last name then becomes
/// a link to a second private directory, which a lock taken by the path's name would follow. The record and the
/// lock file stand in the held directory, and the link's target holds no entry. The hold itself refuses the
/// link and a directory of another owner or mode, and it hands the classifier the opened directory, whose
/// refusal ends the hold.
#[test]
fn prepare_locks_and_lays_in_the_directory_it_holds_whatever_its_path_names_behind_the_rule() {
    let _live = Live::enter();
    let mut cycle = Cycle::new();
    let words = taken();
    handed(&mut cycle, words.each_ref().map(String::as_str));
    wiped(&mut cycle);
    let (state, lay) = stated(&cycle.var()).unwrap();
    let admitted = ruled_by(&based(state.clone()), own_euid());
    assert_eq!(admitted, Ok(()), "premise: the rule admits the path");
    let dir = held(&state);
    let room = state.parent().unwrap();
    let (moved, other) = (room.join("moved"), room.join("other"));
    std::fs::rename(&state, &moved).unwrap();
    std::fs::create_dir(&other).unwrap();
    std::fs::set_permissions(&other, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::os::unix::fs::symlink(&other, &state).unwrap();
    let mut out = Vec::new();
    assert_eq!(locked(&dir, &lay, &mut out), 0);
    assert!(out.starts_with(b"\nAUTHORITY "), "{out:?}");
    let entries = |dir: &Path| {
        let names = std::fs::read_dir(dir).unwrap();
        let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
        names.sort();
        names
    };
    assert_eq!(entries(&moved), ["authority", "bind.lock"]);
    assert!(
        entries(&other).is_empty(),
        "the link's target holds no entry"
    );
    drop(dir);
    let stated_name = Reader::name("STATE");
    let linked = held_by(&state, own_euid(), &placed).unwrap_err();
    assert!(linked.starts_with(&stated_name), "a link: {linked}");
    let owned = held_by(&moved, own_euid() + 1, &placed).unwrap_err();
    assert!(owned.contains("the command's user owns"), "{owned}");
    std::fs::set_permissions(&moved, std::fs::Permissions::from_mode(0o750)).unwrap();
    let moded = held_by(&moved, own_euid(), &placed).unwrap_err();
    assert!(moded.contains("mode 0700"), "{moded}");
    std::fs::set_permissions(&moved, std::fs::Permissions::from_mode(0o700)).unwrap();
    let asked = std::cell::RefCell::new(Vec::new());
    let classified = |verdict: Overlap| {
        let classifier = |path: &Path| {
            asked
                .borrow_mut()
                .push(std::fs::canonicalize(path).unwrap());
            verdict
        };
        held_by(&moved, own_euid(), &classifier).map(drop)
    };
    assert_eq!(classified(Overlap::Apart), Ok(()));
    let apart = "a directory apart from the device directory /var/lib/kestrike-cell: none at, inside or holding it";
    let overlapping = format!("{stated_name}: {}: {apart}", moved.display());
    assert_eq!(classified(Overlap::Overlapping), Err(overlapping));
    let unread = Overlap::StateUnread(std::io::ErrorKind::PermissionDenied);
    let unresolved = format!(
        "{stated_name}: {}: a path that resolves: the read gave PermissionDenied",
        moved.display()
    );
    assert_eq!(classified(unread), Err(unresolved));
    let unread = Overlap::DeviceUnread(std::io::ErrorKind::PermissionDenied);
    let view = "device-directory view PermissionDenied".to_owned();
    assert_eq!(classified(unread), Err(view));
    let opened = std::fs::canonicalize(&moved).unwrap();
    assert_eq!(*asked.borrow(), vec![opened; 4], "the opened directory");
}

/// The hold reads the rule again from the directory it opened. Here the rule admits a path below a private
/// directory, which then becomes a link to a directory that another user can write, so the open lands in a
/// directory the rule never read. The hold refuses it by the opened directory's own path, ahead of the owner
/// lock, and the directory the link leads to takes no lock file.
#[test]
fn the_hold_refuses_a_directory_that_a_retargeted_link_above_the_last_name_leads_to_outside_the_rule()
 {
    let cycle = Cycle::new();
    let room = cycle.state.parent().unwrap();
    let made = |dir: &Path, mode: u32| {
        std::fs::create_dir(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let (via, shared) = (room.join("via"), room.join("shared"));
    let path = via.join("state");
    made(&via, 0o700);
    made(&path, 0o700);
    let admitted = ruled_by(&based(path.clone()), own_euid());
    assert_eq!(admitted, Ok(()), "premise: the rule admits the path");
    drop(held(&path));
    std::fs::remove_dir(&path).unwrap();
    std::fs::remove_dir(&via).unwrap();
    made(&shared, 0o777);
    made(&shared.join("state"), 0o700);
    std::os::unix::fs::symlink(&shared, &via).unwrap();
    let refused = held_by(&path, own_euid(), &placed).unwrap_err();
    let writable = std::fs::canonicalize(&shared).unwrap();
    let named = Reader::name("STATE");
    assert_eq!(
        refused,
        format!(
            "{named}: {} is writable by another user",
            writable.display()
        )
    );
    let left = std::fs::read_dir(shared.join("state")).unwrap().count();
    assert_eq!(left, 0, "the opened directory takes no lock file");
}

/// The hold hands the classifier the directory it opened, and not the path it was given. Here the classifier,
/// when the hold asks it, first moves the state directory away and puts another private directory at its name,
/// and then reads which directory the path it was handed names: apart for the moved one, overlapping for the
/// one at the name. The hold stands, on the directory it opened. A hold that classified the state path as given
/// would have the directory at the name judged, and would end refused.
#[test]
fn the_hold_classifies_the_directory_it_opened_whatever_its_path_names_by_then() {
    let cycle = Cycle::new();
    let state = cycle.state.clone();
    let moved = state.parent().unwrap().join("moved");
    let swapped = std::cell::Cell::new(false);
    let classifier = |path: &Path| {
        if !swapped.replace(true) {
            std::fs::rename(&state, &moved).unwrap();
            std::fs::create_dir(&state).unwrap();
            std::fs::set_permissions(&state, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let named = std::fs::canonicalize(path).unwrap();
        match named == std::fs::canonicalize(&moved).unwrap() {
            true => Overlap::Apart,
            false => Overlap::Overlapping,
        }
    };
    let held = held_by(&state, own_euid(), &classifier);
    assert!(swapped.get(), "premise: the hold asked the classifier");
    let held = held.expect("the hold classifies the directory it opened");
    let identity = |meta: std::fs::Metadata| (meta.dev(), meta.ino());
    let opened = identity(held.metadata().unwrap());
    assert_eq!(opened, identity(std::fs::metadata(&moved).unwrap()));
    assert_ne!(opened, identity(std::fs::metadata(&state).unwrap()));
}

/// The hold reads the rule's place again from the directory it opened. Here the path leads through a link above
/// its last name into a private directory under `/run`, where the rule admits no state directory. The hold
/// refuses it by the opened directory's own path, in the rule's words, and the opened directory takes no lock
/// file. The case takes the first place under `/run` that gives it a directory: the user's runtime directory,
/// its parent, or `/run` itself; where none does, it says so and ends.
#[test]
fn the_hold_refuses_a_directory_under_run_that_a_link_above_the_last_name_leads_to() {
    let cycle = Cycle::new();
    let room = cycle.state.parent().unwrap();
    let made = |dir: &Path| {
        std::fs::create_dir(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    };
    let name = room.file_name().unwrap().to_str().unwrap();
    let name = format!("kestrike-gated-hold-{name}");
    let places = [
        format!("/run/user/{}", own_euid()).as_str(),
        "/run/user",
        "/run",
    ]
    .map(|place| Path::new(place).join(&name));
    let Some(under) = places.iter().find(|dir| made(dir).is_ok()) else {
        eprintln!("skipped: no place under /run takes a directory of the case's");
        return;
    };
    let via = room.join("via");
    let linked = made(&under.join("state")).and_then(|()| std::os::unix::fs::symlink(under, &via));
    let refused = linked.map(|()| held_by(&via.join("state"), own_euid(), &placed).map(drop));
    let left = std::fs::read_dir(under.join("state")).map(Iterator::count);
    std::fs::remove_dir_all(under).unwrap();
    let named = Reader::name("STATE");
    assert_eq!(
        refused.unwrap(),
        Err(format!("{named}: a directory outside /run"))
    );
    assert_eq!(left.unwrap(), 0, "the opened directory takes no lock file");
}

/// The hold syncs last, and by the names of the directory it opened. Here the path leads through a link above
/// its last name into one private directory, and the classifier, which the hold asks behind its open, retargets
/// that link to a second one. The hold asks the classifier ahead of every sync. The directories it then syncs
/// hold the names of the directory it opened, the link's first target among them, and the second target, which
/// the path as configured reaches by then, is none of them. A hold that the classifier refuses syncs nothing.
#[test]
fn the_hold_syncs_behind_its_checks_the_holders_of_the_directory_it_opened() {
    let cycle = Cycle::new();
    let room = cycle.state.parent().unwrap();
    let made = |dir: &Path| {
        std::fs::create_dir(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    };
    let (first, second, via) = (room.join("first"), room.join("second"), room.join("via"));
    for target in [&first, &second] {
        made(target);
        made(&target.join("state"));
    }
    let led = |target: &Path| {
        let _ = std::fs::remove_file(&via);
        std::os::unix::fs::symlink(target, &via).unwrap();
    };
    led(&first);
    let path = via.join("state");
    // `None` for the classifier's call, and the holder for each sync, in their order.
    let seen = std::cell::RefCell::new(Vec::new());
    let retargeting = |_: &Path| {
        seen.borrow_mut().push(None);
        led(&second);
        Overlap::Apart
    };
    let mut sync = |holder: &Path| {
        seen.borrow_mut().push(Some(holder.to_owned()));
        holder_synced(holder)
    };
    let held = held_synced(&path, own_euid(), &retargeting, &mut sync).unwrap();
    let order = seen.take();
    assert_eq!(order.first(), Some(&None), "the checks precede every sync");
    let holders: Vec<_> = order.into_iter().flatten().collect();
    let own = |dir: &Path| std::fs::canonicalize(dir).unwrap();
    assert!(
        holders.contains(&own(&first)) && holders.contains(&own(room)),
        "the opened directory's own names: {holders:?}"
    );
    assert!(
        !holders.contains(&own(&second)),
        "no name the path came to reach: {holders:?}"
    );
    let identity = |meta: std::fs::Metadata| (meta.dev(), meta.ino());
    let opened = identity(std::fs::metadata(first.join("state")).unwrap());
    assert_eq!(identity(held.metadata().unwrap()), opened);
    led(&first);
    let refusing = |_: &Path| Overlap::Overlapping;
    let refused = held_synced(&path, own_euid(), &refusing, &mut sync).map(drop);
    let apart = "a directory apart from the device directory /var/lib/kestrike-cell: none at, inside or holding it";
    let overlapping = format!("KESTRIKE_CELL_STATE: {}: {apart}", path.display());
    assert_eq!(refused, Err(overlapping));
    assert_eq!(seen.take(), Vec::new(), "a refused hold syncs nothing");
}

/// The sync of a holder opens a directory alone and waits on nothing: a FIFO at a holder's name, which an open
/// for reading waits on until a writer comes, is refused at once as no directory, and so is a regular file. The
/// case asks on a thread of its own and waits a bound for the answer, so a sync that waits fails the case and
/// does not hold it. A link to a directory at a holder's name is refused too: the sync follows none.
#[test]
fn the_sync_of_a_holder_refuses_a_fifo_at_its_name_and_waits_on_none() {
    let dir = crate::scratch::own_dir(&crate::bind::fixture::temp_base(), "gated-authority", 0o700);
    // The entries below are laid and opened by name: the directory's base is one no other user can rename in.
    let base = crate::scratch::checked(dir.parent().unwrap(), own_euid());
    assert!(base.is_ok(), "the fixture's base: {base:?}");
    let (fifo, file) = (dir.join("fifo"), dir.join("file"));
    let name = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
    // SAFETY: `name` is a NUL-terminated path that lives across the call, which keeps no pointer to it.
    let created = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(created, 0, "{:?}", std::io::Error::last_os_error());
    std::fs::write(&file, b"").unwrap();
    for entry in [fifo, file] {
        let (answers, answer) = std::sync::mpsc::channel();
        let at = entry.clone();
        std::thread::spawn(move || {
            let synced = holder_synced(&at).map_err(|error| error.kind());
            let _ = answers.send(synced);
        });
        let synced = answer.recv_timeout(std::time::Duration::from_secs(20));
        let synced = synced.unwrap_or_else(|_| panic!("the sync waits on {entry:?}"));
        assert_eq!(synced, Err(std::io::ErrorKind::NotADirectory), "{entry:?}");
    }
    assert_eq!(holder_synced(&dir).map_err(|error| error.kind()), Ok(()));
    let link = dir.join("link");
    std::os::unix::fs::symlink(&dir, &link).unwrap();
    assert!(
        holder_synced(&link).is_err(),
        "a link to a directory at a holder's name is not followed"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The hold reads the route of the path as configured again behind its open. Here the path leads through a
/// link that stands in a directory another user can write, into a private directory whose own path passes
/// every check. The hold refuses the route by the directory that holds the link, syncs nothing, and the
/// directory the link leads to takes no lock file. That directory, named by its own path, is held.
#[test]
fn the_hold_refuses_a_route_another_user_can_retarget_into_a_private_directory() {
    let cycle = Cycle::new();
    let room = cycle.state.parent().unwrap();
    let made = |dir: &Path, mode: u32| {
        std::fs::create_dir(dir).unwrap();
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let (shared, private) = (room.join("shared"), room.join("private"));
    made(&shared, 0o777);
    made(&private, 0o700);
    made(&private.join("state"), 0o700);
    std::os::unix::fs::symlink(&private, shared.join("via")).unwrap();
    let path = shared.join("via/state");
    let mut synced = Vec::new();
    let mut sync = |holder: &Path| {
        synced.push(holder.to_owned());
        Ok(())
    };
    let refused = held_synced(&path, own_euid(), &placed, &mut sync).map(drop);
    let named = Reader::name("STATE");
    assert_eq!(
        refused,
        Err(format!(
            "{named}: {} is writable by another user",
            shared.display()
        ))
    );
    assert_eq!(synced, Vec::<std::path::PathBuf>::new(), "no sync");
    let left = std::fs::read_dir(private.join("state")).unwrap().count();
    assert_eq!(left, 0, "the opened directory takes no lock file");
    let own = held_by(&private.join("state"), own_euid(), &placed);
    assert!(own.is_ok(), "by its own path: {own:?}");
}

/// An exit of 1 sends the cell to a wipe only with what the wipe waits for, which this case states in words of
/// its own and not through the constant the reasons share: no command or owner uses the state directory, the
/// device of an earlier cycle is confirmed handed back, by a `stop` that ended with 0 or by a directory with no
/// mappings record, and a custody mark of this boot is answered by a reboot or by a `start` whose owner makes
/// the proof of a quiet controller, and cleared by no wipe. Each reason
/// of a refused lay that names a wipe ends with all of it, and the guide states all of it for the step `wipe`
/// and again where it sends an exit of 1 to that step. The words for a held owner lock name the holder, send the
/// cell to the cell's `stop` for an owner, name no kill, and tell the cell to wipe nothing while the lock is
/// held; the guide says the same.
#[test]
fn an_exit_of_1_names_a_wipe_only_with_what_the_wipe_waits_for_and_none_beside_a_held_lock() {
    let holder = unlocked(std::io::ErrorKind::WouldBlock);
    assert!(
        holder.starts_with("the owner lock: WouldBlock: ")
            && holder.contains("holds the state directory")
            && holder.contains("end the owner with the cell's stop")
            && !holder.contains("kill")
            && holder.ends_with("wipe nothing while it holds"),
        "{holder}"
    );
    let denied = unlocked(std::io::ErrorKind::PermissionDenied);
    assert_eq!(denied, "the owner lock: PermissionDenied");
    let waits = "only once no command or owner still uses the state directory and the device of an earlier \
                 cycle is confirmed handed back, by a stop of the cell that ended with 0 or by a directory \
                 that holds no mappings record; a custody mark of this boot is no wipe's to clear, and the \
                 cell answers it with a reboot or with a start whose owner makes the proof of a quiet \
                 controller";
    let causes = [
        Unlaid::Directory,
        Unlaid::Standing,
        Unlaid::Unwritten,
        Unlaid::Unread,
    ];
    let reasons = causes.map(|cause| reason(&cause("found".to_owned())));
    let wiping: Vec<_> = (reasons.iter())
        .filter(|reason| reason.contains("wipe"))
        .collect();
    assert_eq!(wiping.len(), 3, "{reasons:?}");
    for reason in wiping {
        assert!(reason.ends_with(waits), "{reason}");
    }
    assert_eq!(format!("only {QUIET}"), waits, "the reasons' shared words");
    let guide = include_str!("guide.md").replace('`', "");
    let guide = guide.split_whitespace().collect::<Vec<_>>().join(" ");
    let sentences = [
        format!("It runs {waits}."),
        format!("On an exit of 1 the cell cuts the cycle. It begins the next at wipe {waits}."),
        "A directory that no cycle has bound holds no mappings record and stays open to a wipe."
            .to_owned(),
        "a stop whose release did not free the device ends with 1 behind its unit's end and keeps the \
         mappings record for its next run"
            .to_owned(),
        "where a custody mark of this boot holds stop at 1 it first reboots the host, or runs a start whose \
         owner makes that proof"
            .to_owned(),
        "stop's handback of the device is another act than release".to_owned(),
        "Do not advance to release or wipe. Wait for the owner to exit and confirm handback; if it is killed, reboot the host before the next start.".to_owned(),
        "the owner lock: WouldBlock, shows a command or an owner that holds the directory: the cell \
         waits for that command, or ends that owner with the cell's stop, and wipes nothing while it \
         holds."
            .to_owned(),
    ];
    for sentence in sentences {
        assert!(guide.contains(&sentence), "the guide states: {sentence}");
    }
    assert!(
        !guide.contains("ends that holder"),
        "the guide ends no holder but by the cell's stop"
    );
}

/// The whole command refuses a directory that its hold refuses, where the case runs in the host's PID
/// namespace. The classifier reads the state path apart as the words give it, and overlapping for the directory
/// the hold opened, as it would read a path that came to name a place in the device directory behind the
/// rule's read. The command ends 2 with no entry written and no line. A command that held the directory by its
/// owner and mode alone would lay the record and end 0, as the same words do here under the cell's classifier.
#[test]
fn prepare_ends_2_with_nothing_written_where_its_hold_refuses_the_directory_it_opened() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    let _live = Live::enter();
    let mut cycle = Cycle::new();
    let words = taken();
    handed(&mut cycle, words.each_ref().map(String::as_str));
    wiped(&mut cycle);
    let given = cycle.state.clone();
    let asked = std::cell::RefCell::new(Vec::new());
    let classifier = |path: &Path| {
        let names = std::fs::canonicalize(path).ok();
        asked.borrow_mut().push((path.to_owned(), names));
        match path == given {
            true => Overlap::Apart,
            false => Overlap::Overlapping,
        }
    };
    let mut out = Vec::new();
    let root = (own_euid(), (0, &host));
    assert_eq!(prepared_by(&cycle.var(), root, &mut out, &classifier), 2);
    let left = std::fs::read_dir(&cycle.state).unwrap().count();
    assert!(left == 0 && out.is_empty(), "no entry and no line");
    let asked = asked.into_inner();
    let own = std::fs::canonicalize(&given).ok();
    assert_eq!(
        asked.len(),
        2,
        "the words' path, then the hold's: {asked:?}"
    );
    assert_eq!(asked[0], (given.clone(), own.clone()));
    assert_ne!(
        asked[1].0, given,
        "the hold asks by the directory it opened"
    );
    assert_eq!(asked[1].1, own, "which is the state directory");
    assert_eq!(prepared_by(&cycle.var(), root, &mut out, &placed), 0);
    assert!(out.starts_with(b"\nAUTHORITY "), "{out:?}");
}

/// The whole command, where the case runs in the host's PID namespace: for a state directory of another owner
/// than the cell's rule demands it ends 2 with nothing written, and for an admitted caller it lays the demanded
/// pair's record in a state directory as a wipe leaves it, prints its line, and ends 1 at its second run.
#[test]
fn prepare_lays_the_record_for_an_admitted_caller_and_refuses_another_owner_s_directory() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    let _live = Live::enter();
    let mut cycle = Cycle::new();
    let words = taken();
    handed(&mut cycle, words.each_ref().map(String::as_str));
    wiped(&mut cycle);
    let mut out = Vec::new();
    let another = (own_euid() + 1, (0, &host));
    assert_eq!(prepared(&cycle.var(), another, &mut out), 2);
    let left = std::fs::read_dir(&cycle.state).unwrap().count();
    assert!(left == 0 && out.is_empty(), "another owner's directory");
    let root = (own_euid(), (0, &host));
    assert_eq!(prepared(&cycle.var(), root, &mut out), 0);
    assert!(out.starts_with(b"\nAUTHORITY "), "{out:?}");
    let printed = out.clone();
    mapped(&cycle);
    assert_eq!(local(&cycle).map(|record| record.pair()), Ok(own()));
    assert_eq!(prepared(&cycle.var(), root, &mut out), 1, "a second run");
    assert_eq!(out, printed);
}

/// The command hands the cell's rule a `Base` whose members but the state path are placeholders. The rule reads
/// the state path alone: `ruled` and `ruled_by` pass their base on whole, and each member that
/// `state_path_ruled` names is `state`.
#[test]
fn the_cell_s_state_rule_reads_no_member_of_its_base_but_the_state_path() {
    let source = include_str!("../cell/commands.rs");
    let body = |opening: &str| {
        let (_, body) = source.split_once(opening).unwrap();
        let (body, _) = body.split_once("\n}\n").unwrap();
        body.split_whitespace().collect::<String>()
    };
    let rule = body("\nfn state_path_ruled(");
    let members = rule.matches("base.").count();
    assert!(members > 0, "{rule}");
    assert_eq!(members, rule.matches("base.state").count(), "{rule}");
    for opening in ["\npub(crate) fn ruled_by(", "\npub(crate) fn ruled("] {
        let passed = body(opening);
        assert!(passed.contains("(base,owner"), "{passed}");
        assert!(!passed.contains("base."), "{passed}");
    }
}

#[test]
fn the_successor_s_prepare_lays_the_record_under_the_key_of_the_second_attach_entry() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    let _live = Live::enter();
    let mut cycle = Cycle::new();
    let words = taken();
    handed(&mut cycle, words.each_ref().map(String::as_str));
    wiped(&mut cycle);
    let mut out = Vec::new();
    let root = (own_euid(), (0, &host));
    let prepared = super::successor::prepared_by;
    assert_eq!(prepared(&cycle.var(), root, &mut out, &placed), 0);
    assert!(out.starts_with(b"\nAUTHORITY "), "{out:?}");
    mapped(&cycle);
    let lock = OwnerLock::acquire(&cycle.state).unwrap();
    let laid = LocalSource::local(&lock.0).unwrap();
    drop(lock);
    assert_eq!(laid.pair().exhid.bytes(), [2; 16]);
    assert_eq!(
        Some(laid.pair().key),
        crate::failover::records::attachment_key(1)
    );
    assert_eq!(laid.binding().instance, words[0]);
    assert_eq!(
        local(&cycle),
        Err(Local::Binding),
        "the gated owner's own source refuses the successor's key"
    );
    assert_eq!(
        prepared(&cycle.var(), root, &mut out, &placed),
        1,
        "a second run"
    );
}

const KEYS: [[u8; 32]; 2] = [[7; 32], [9; 32]];

fn wiped_for(kind: DeviceKind) -> Setup {
    let setup = unlaid();
    for name in ["host.key", "assignment"] {
        std::fs::remove_file(setup.state.join(name)).unwrap();
    }
    let mappings = Mappings {
        nvme: Some(device(kind)),
        ..crate::bind::mappings_tests::sample(None)
    };
    mappings.write(&setup.state.join("mappings")).unwrap();
    setup
}

/// `signed_for` states the zone that `Placement` answers, under the reach of `kind`'s mapped identity.
fn signed_for(kind: DeviceKind) -> Assigned {
    let mapped = device(kind);
    let reach = identity_reach(mapped.kind, mapped.pci);
    Assigned::new("us-east-1a".to_owned(), reach).expect("a zone under a single-host reach")
}

fn files(setup: &Setup) -> [std::path::PathBuf; 3] {
    ["host.key", "assignment", "authority"].map(|name| setup.state.join(name))
}

/// A reader must see `authority` only after both `host.key` and `assignment` are in place.
#[test]
fn a_single_host_prepare_cut_between_two_writes_lays_all_three_files_at_its_next_run() {
    for (kind, cut) in [
        (DeviceKind::Nvme, 2),
        (DeviceKind::Nvme, 3),
        (DeviceKind::Hdd, 2),
        (DeviceKind::Hdd, 3),
    ] {
        let row = format!("{kind:?}, a cut at write {cut}");
        let mut setup = wiped_for(kind);
        let lay = record(sample().binding().clone(), own());
        let signed = signed_for(kind);
        let mut outcomes = vec![(RecordStep::Create, Scripted::Pass); cut - 1];
        outcomes.push((RecordStep::Create, Scripted::Errno(libc::EIO)));
        SCRIPT.set(Some(Script {
            outcomes,
            reached: Vec::new(),
            observe: Box::new(|_| {}),
        }));
        let ended = assigned(&mut setup.lock, &lay, (&signed, &KEYS[0]));
        assert!(taken_failure(), "{row}: the run reaches the write");
        match cut {
            2 => assert!(
                matches!(&ended, Err(Unlaid::Unassigned(what)) if what.starts_with("assignment: ")),
                "{row}: {ended:?}"
            ),
            _ => assert_eq!(
                ended,
                Err(Unlaid::Unwritten(
                    "DurableWrite(authority: write: Input/output error (os error 5))".to_owned()
                ))
            ),
        }
        assert!(!setup.state.join("authority").exists(), "{row}");
        let tenured = opened(&setup, own());
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Refused, "local"),
            "{row}: {tenured:?}"
        );
        assert_eq!(
            assigned(&mut setup.lock, &lay, (&signed, &KEYS[1])),
            Ok(()),
            "{row}"
        );
        let files = files(&setup);
        let owner = std::fs::metadata(&setup.state).unwrap().uid();
        for file in &files {
            let meta = std::fs::symlink_metadata(file).unwrap();
            assert_eq!(
                (meta.mode() & 0o7777, meta.uid()),
                (0o600, owner),
                "{row}: {file:?}"
            );
        }
        assert_eq!(std::fs::read(&files[0]).unwrap(), KEYS[1], "{row}");
        let admitted = setup.lock.prepare_authority(setup.host(), &Placement);
        assert_eq!(
            admitted.map(|authority| authority.pair()),
            Ok(own()),
            "{row}"
        );
        let stood = files
            .each_ref()
            .map(|file| (entry(file), std::fs::read(file).unwrap()));
        let again = assigned(&mut setup.lock, &lay, (&signed, &KEYS[0]));
        let standing = Unlaid::Standing("a record that reads".to_owned());
        assert_eq!(again, Err(standing), "{row}");
        let stands = files
            .each_ref()
            .map(|file| (entry(file), std::fs::read(file).unwrap()));
        assert_eq!(stands, stood, "{row}");
    }
}

#[test]
fn the_laid_assignment_names_the_binding_the_zone_and_incarnation_1_and_states_an_attached_volume_kept()
 {
    let lay = record(sample().binding().clone(), own());
    let rows = [
        (DeviceKind::Nvme, Reach::Instance, None),
        (DeviceKind::Hdd, Reach::Attached, Some(false)),
        (DeviceKind::Ebs, Reach::Shared, Some(false)),
    ];
    for (kind, reach, kept) in rows {
        let mut setup = wiped_for(kind);
        let signed = signed_for(kind);
        let stated = Assigned::new("us-east-1a".to_owned(), reach);
        assert_eq!(Some(&signed), stated.as_ref(), "{kind:?}: premise");
        assert_eq!(assigned(&mut setup.lock, &lay, (&signed, &KEYS[0])), Ok(()));
        let verified = setup.lock.verified_assignment().unwrap();
        let read = verified.fields();
        let binding = sample().binding().clone();
        assert_eq!(
            (&read.instance, &read.volume, &read.attachment),
            (&binding.instance, &binding.volume, &binding.attachment),
            "{kind:?}"
        );
        assert_eq!(
            (read.az.as_str(), read.incarnation.get()),
            ("us-east-1a", 1)
        );
        assert_eq!(read.delete_on_termination, kept, "{kind:?}");
        let admitted = setup.lock.prepare_authority(setup.host(), &Placement);
        assert_eq!(
            admitted.map(|authority| authority.pair()),
            Ok(own()),
            "{kind:?}"
        );
    }
    let refused = [
        (
            DeviceKind::Hdd,
            Assigned::new("us-east-1a".to_owned(), Reach::Instance),
            AdmissionError::DeleteOnTermination,
        ),
        (
            DeviceKind::Nvme,
            Assigned::new("us-east-1b".to_owned(), Reach::Instance),
            AdmissionError::Az,
        ),
    ];
    for (kind, signed, refusal) in refused {
        let signed = signed.expect("a zone under a single-host reach");
        let mut setup = wiped_for(kind);
        assert_eq!(assigned(&mut setup.lock, &lay, (&signed, &KEYS[0])), Ok(()));
        let admitted = setup.lock.prepare_authority(setup.host(), &Placement);
        assert_eq!(admitted.map(drop), Err(refusal), "{kind:?}");
    }
}

#[test]
fn the_single_host_command_reads_the_zone_ahead_of_its_lock_and_prints_what_it_signed() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    let _live = Live::enter();
    let words = taken();
    let [instance, volume, attachment] = words.each_ref().map(String::as_str);
    let root = (own_euid(), (0, &host));
    let keys = KEYS.map(|key| move || Some(key));
    let undrawn = || None;
    let rows = [
        (Reach::Attached, "false, stated and not read"),
        (Reach::Instance, "unstated"),
    ];
    for (reach, stated) in rows {
        let mut cycle = Cycle::new();
        handed(&mut cycle, [instance, volume, attachment]);
        wiped(&mut cycle);
        let entries = |cycle: &Cycle| {
            let names = std::fs::read_dir(&cycle.state).unwrap();
            let mut names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            names
        };
        let mut out = Vec::new();
        for zone in [None, Some(""), Some("US-EAST-1A"), Some("us east")] {
            worded(&mut cycle, &[(ZONE, zone)]);
            let refused = zoned(&cycle.var(), reach).unwrap_err();
            assert!(
                refused.starts_with(&Reader::name(ZONE)),
                "{zone:?}: {refused}"
            );
            let single = Some((reach, &keys[0] as &dyn Fn() -> Option<[u8; 32]>));
            let exit = prepared_as(&cycle.var(), single, root, &mut out, &placed);
            assert_eq!(exit, 2, "{zone:?}");
            assert!(entries(&cycle).is_empty() && out.is_empty(), "{zone:?}");
        }
        worded(&mut cycle, &[(ZONE, Some("us-east-1a"))]);
        let single = Some((reach, &undrawn as &dyn Fn() -> Option<[u8; 32]>));
        let exit = prepared_as(&cycle.var(), single, root, &mut out, &placed);
        assert_eq!(exit, 1, "{reach:?}: a key that does not draw");
        assert!(entries(&cycle).is_empty() && out.is_empty(), "{reach:?}");
        let single = Some((reach, &keys[0] as &dyn Fn() -> Option<[u8; 32]>));
        let exit = prepared_as(&cycle.var(), single, root, &mut out, &placed);
        assert_eq!(exit, 0, "{reach:?}");
        assert_eq!(
            entries(&cycle),
            ["assignment", "authority", "bind.lock", "host.key"],
            "{reach:?}"
        );
        let line = std::str::from_utf8(&out).unwrap();
        let object = line.strip_prefix("\nAUTHORITY ").unwrap();
        let object = object.strip_suffix('\n').unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(object).unwrap(),
            serde_json::json!({
                "instance": instance,
                "volume": volume,
                "attachment": attachment,
                "zone": "us-east-1a",
                "delete_on_termination": stated,
            }),
            "{reach:?}"
        );
        let names = ["host.key", "assignment", "authority"];
        let read = |cycle: &Cycle| names.map(|name| std::fs::read(cycle.state.join(name)).unwrap());
        let (stood, printed) = (read(&cycle), out.clone());
        assert_eq!(stood[0], KEYS[0], "{reach:?}");
        let single = Some((reach, &keys[1] as &dyn Fn() -> Option<[u8; 32]>));
        let exit = prepared_as(&cycle.var(), single, root, &mut out, &placed);
        assert_eq!(exit, 1, "{reach:?}: a second run");
        assert_eq!((read(&cycle), &out), (stood, &printed), "{reach:?}");
    }
    for reach in [Reach::Shared, Reach::Instance] {
        assert_eq!(Assigned::new("US-EAST-1A".to_owned(), reach), None);
    }
    let (single, shared) = (inputs_for(true), inputs());
    let zone = Reader::name(ZONE);
    assert!(single.contains(&zone) && single.contains("four variables"));
    assert!(!shared.contains(&zone) && shared.contains("three variables"));
}
