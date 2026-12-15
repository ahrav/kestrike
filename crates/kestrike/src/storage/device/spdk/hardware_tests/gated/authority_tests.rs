//! The `prepare` case's writer: what it lays, what it refuses, and what a gated open reads of it.

use std::os::unix::fs::PermissionsExt;

use super::super::cell::binding::{Host, OwnerLock};
use super::super::cell::commands::own_euid;
use super::super::cell::inputs::Reader;
use super::super::cell::owner::Opened;
use super::super::cell::rules::OPENED_FRESH;
use super::authority::{ATTACHMENT, INSTANCE, Unlaid, VOLUME, laid, prepared, record, stated};
use super::commands::{demanded, local_records};
use super::commands_tests::custody::Cycle;
use super::owner::Tenured;
use super::owner_tests::{Doubled, Run, rig, shape, tenured_by};
use crate::bind::FreshRecords;
use crate::bind::authority_tests::{Placement, Setup, owner_setup};
use crate::failover::evidence::Pair;
use crate::failover::record::LocalRecord;
use crate::failover::restart::{Local, LocalSource};
use crate::storage::gate_fixture;
use crate::storage::owner_fixture::TestPlatform;

fn sample() -> LocalRecord {
    crate::failover::fresh::tests::local_record()
}

/// A setup whose state directory holds no local record.
fn unlaid() -> Setup {
    let setup = owner_setup();
    std::fs::remove_file(setup.state.join("authority")).unwrap();
    assert_eq!(LocalSource::local(&setup.lock), Err(Local::Absent));
    setup
}

/// One gated tenure over `setup` that demands `pair` of the local record, read as the cell's tenure reads it:
/// under the sample binding and the pair's key.
fn opened(setup: &Setup, pair: Pair) -> Tenured {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    let local = FreshRecords {
        lock: &setup.lock,
        host: setup.host(),
        metadata: &Placement,
        binding: sample().binding().clone(),
        key: pair.key,
    };
    let run = Run {
        pair,
        local: Some(local),
        ..Run::of(1)
    };
    tenured_by(&mut rig, &mut Doubled::new(), setup, run)
}

/// A record laid under the pair a gated open demands reads back with its binding and that pair, and the open
/// passes its preflight: it opens cold over the empty store. The pair the case lays is one of the two rows.
#[test]
fn the_laid_record_reads_back_with_its_binding_and_pair_and_passes_the_gated_preflight() {
    for pair in [demanded(), Run::of(1).pair] {
        let mut setup = unlaid();
        let lay = record(sample().binding().clone(), pair);
        assert_eq!(laid(&mut setup.lock, &lay), Ok(()));
        let read = LocalSource::local(&setup.lock).unwrap();
        assert_eq!((read.binding(), read.pair()), (sample().binding(), pair));
        let tenured = opened(&setup, pair);
        assert_eq!(
            (tenured.open, tenured.code.as_str()),
            (Opened::Cold, OPENED_FRESH),
            "{tenured:?}"
        );
    }
}

/// The control: a record laid under another host ID than the open demands. The record reads, and the preflight
/// refuses the open as `pair` ahead of the start's own record.
#[test]
fn a_record_laid_under_another_pair_is_refused_at_the_gated_preflight_as_pair() {
    let mut setup = unlaid();
    let other = Pair {
        exhid: gate_fixture::foreign().exhid,
        key: demanded().key,
    };
    assert_ne!(other, demanded());
    let lay = record(sample().binding().clone(), other);
    assert_eq!(laid(&mut setup.lock, &lay), Ok(()));
    assert_eq!(LocalSource::local(&setup.lock).unwrap().pair(), other);
    let tenured = opened(&setup, demanded());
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

/// The writer lays once. A record that reads, an entry that decodes as no record and an entry the local source
/// cannot read each stay byte for byte.
#[test]
fn a_standing_record_is_refused_and_left_byte_for_byte() {
    let other = Pair {
        exhid: gate_fixture::foreign().exhid,
        key: demanded().key,
    };
    let lay = record(sample().binding().clone(), other);
    let rows: [(Option<&[u8]>, u32); 3] =
        [(None, 0o600), (Some(b"no record"), 0o600), (None, 0o644)];
    for (planted, mode) in rows {
        let mut setup = owner_setup();
        let path = setup.state.join("authority");
        if let Some(bytes) = planted {
            std::fs::write(&path, bytes).unwrap();
        }
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        let stood = std::fs::read(&path).unwrap();
        let refused = laid(&mut setup.lock, &lay).unwrap_err();
        assert!(matches!(refused, Unlaid::Standing(_)), "{refused:?}");
        assert_eq!(std::fs::read(&path).unwrap(), stood, "{planted:?} {mode:o}");
    }
}

/// The writer's two other refusals leave the state directory with no record: a state directory the local record's
/// check refuses reads as `Directory`, and a record the repository's writer cannot encode as `Unwritten`.
#[test]
fn a_refused_directory_and_a_refused_write_read_as_themselves_and_lay_nothing() {
    let mut setup = unlaid();
    let path = setup.state.join("authority");
    let lay = record(sample().binding().clone(), demanded());
    std::fs::set_permissions(&setup.state, std::fs::Permissions::from_mode(0o750)).unwrap();
    let refused = laid(&mut setup.lock, &lay).unwrap_err();
    assert!(matches!(refused, Unlaid::Directory(_)), "{refused:?}");
    std::fs::set_permissions(&setup.state, std::fs::Permissions::from_mode(0o700)).unwrap();
    let spaced = crate::failover::record::Binding {
        attachment: "two words".to_owned(),
        ..sample().binding().clone()
    };
    let refused = laid(&mut setup.lock, &record(spaced, demanded())).unwrap_err();
    assert!(matches!(refused, Unlaid::Unwritten(_)), "{refused:?}");
    assert!(!path.exists());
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

/// The instance and the volume of the cycle's mappings file, with an attachment: the words a cell hands the case.
fn taken() -> [String; 3] {
    let mappings = crate::bind::mappings_tests::sample(None);
    let volume = mappings.nvme.expect("the sample records a volume").volume;
    [mappings.instance, volume, "attach-1".to_owned()]
}

/// `local` reads the state directory's record as the gated tenure's local source reads it: under the binding of
/// the locked mappings file and the demanded pair's key.
fn local(cycle: &Cycle) -> Result<LocalRecord, Local> {
    let lock = OwnerLock::acquire(&cycle.state).unwrap();
    let fresh = local_records(&lock.0, &cycle.records(&cycle.host.0));
    LocalSource::local(&fresh)
}

/// A writer that refuses each write, as a closed standard output does.
struct Closed;

impl std::io::Write for Closed {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(std::io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A word the command cannot take, unset or of a form the record cannot hold, ends the command with 2 and names
/// its variable, beside a held owner lock as well. It leaves the state directory with no record and no lock file,
/// as a caller that is not root does.
#[test]
fn prepare_refuses_a_word_it_cannot_take_ahead_of_the_owner_lock() {
    let host = Host::system();
    let mut cycle = Cycle::new();
    let own = demanded();
    let [instance, volume, attachment] = taken();
    let (instance, volume, attachment) = (instance.as_str(), volume.as_str(), attachment.as_str());
    let long = "a".repeat(64);
    let refused = [
        (INSTANCE, (None, Some(volume), Some(attachment))),
        (VOLUME, (Some(instance), None, Some(attachment))),
        (ATTACHMENT, (Some(instance), Some(volume), None)),
        (INSTANCE, (Some("i-12"), Some(volume), Some(attachment))),
        (
            INSTANCE,
            (Some("I-0123456789ABCDEF0"), Some(volume), Some(attachment)),
        ),
        (
            VOLUME,
            (
                Some(instance),
                Some("vol0123456789abcdef0"),
                Some(attachment),
            ),
        ),
        (VOLUME, (Some(instance), Some("vol-"), Some(attachment))),
        (ATTACHMENT, (Some(instance), Some(volume), Some(""))),
        (
            ATTACHMENT,
            (Some(instance), Some(volume), Some("two words")),
        ),
        (
            ATTACHMENT,
            (Some(instance), Some(volume), Some(long.as_str())),
        ),
    ];
    let entries = ["authority", "bind.lock"].map(|name| cycle.state.join(name));
    let untouched = || entries.iter().all(|entry| !entry.exists());
    let mut out = Vec::new();
    for (named, row) in refused {
        let words = [(INSTANCE, row.0), (VOLUME, row.1), (ATTACHMENT, row.2)];
        worded(&mut cycle, &words);
        let why = stated(&cycle.var(), own).unwrap_err();
        assert!(why.starts_with(&Reader::name(named)), "{row:?}: {why}");
        let root = (own_euid(), (0, &host));
        assert_eq!(prepared(&cycle.var(), root, own, &mut out), 2, "{row:?}");
        assert!(untouched(), "{row:?}");
    }
    let words = [
        (INSTANCE, Some(instance)),
        (VOLUME, Some(volume)),
        (ATTACHMENT, Some(attachment)),
    ];
    worded(&mut cycle, &words);
    assert!(stated(&cycle.var(), own).is_ok());
    let unprivileged = (own_euid(), (1000, &host));
    assert_eq!(prepared(&cycle.var(), unprivileged, own, &mut out), 2);
    assert!(untouched() && out.is_empty());
    let held = OwnerLock::acquire(&cycle.state).unwrap();
    worded(&mut cycle, &[(ATTACHMENT, Some("two words"))]);
    let root = (own_euid(), (0, &host));
    let behind = prepared(&cycle.var(), root, own, &mut out);
    assert_eq!(behind, 2, "a refused word ends 2 beside a held lock");
    drop(held);
}

/// The command lays the demanded pair's record of its three words once and prints its line. It exits 1 beside a
/// held lock and beside a standing record, which stays byte for byte, and 2 for a state directory of another
/// owner. The gated tenure's local source then reads the record under the mappings file's binding.
#[test]
fn prepare_lays_the_demanded_pair_s_record_once_and_the_tenure_s_local_source_reads_it() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    let mut cycle = Cycle::new();
    let (root, own) = ((own_euid(), (0, &host)), demanded());
    let [instance, volume, attachment] = taken();
    let words = [
        (INSTANCE, Some(instance.as_str())),
        (VOLUME, Some(volume.as_str())),
        (ATTACHMENT, Some(attachment.as_str())),
    ];
    worded(&mut cycle, &words);
    let path = cycle.state.join("authority");
    let mut out = Vec::new();
    let another = (own_euid() + 1, (0, &host));
    assert_eq!(
        prepared(&cycle.var(), another, own, &mut out),
        2,
        "another owner's directory"
    );
    let held = OwnerLock::acquire(&cycle.state).unwrap();
    assert_eq!(
        prepared(&cycle.var(), root, own, &mut out),
        1,
        "a held lock"
    );
    drop(held);
    assert!(
        !path.exists() && out.is_empty(),
        "no record and no line yet"
    );
    assert_eq!(prepared(&cycle.var(), root, own, &mut out), 0);
    let printed = format!(
        "\nAUTHORITY {{\"attachment\":\"{attachment}\",\"instance\":\"{instance}\",\"volume\":\"{volume}\"}}\n"
    );
    assert_eq!(String::from_utf8(out.clone()).unwrap(), printed);
    let laid = std::fs::read(&path).unwrap();
    let read = local(&cycle).unwrap();
    let binding = read.binding();
    assert_eq!(
        (
            binding.instance.as_str(),
            binding.volume.as_str(),
            binding.attachment.as_str()
        ),
        (instance.as_str(), volume.as_str(), attachment.as_str())
    );
    assert_eq!(read.pair(), own);
    worded(&mut cycle, &[(ATTACHMENT, Some("attach-later"))]);
    assert_eq!(
        prepared(&cycle.var(), root, own, &mut out),
        1,
        "a standing record"
    );
    assert_eq!(std::fs::read(&path).unwrap(), laid);
    worded(&mut cycle, &[(ATTACHMENT, Some(attachment.as_str()))]);
    assert_eq!(
        prepared(&cycle.var(), root, own, &mut out),
        1,
        "the record it laid"
    );
    assert_eq!(std::fs::read(&path).unwrap(), laid);
    cycle.vars.remove(&Reader::name("STATE"));
    assert_eq!(
        prepared(&cycle.var(), root, own, &mut out),
        2,
        "no state word"
    );
    assert_eq!(
        String::from_utf8(out).unwrap(),
        printed,
        "one line, of the one record laid"
    );
}

/// The controls of the tenure's reading: a record laid for another volume, or for another instance, than the
/// mappings file records is laid, and the tenure's local source refuses it as `Binding`, which a gated open
/// reports as `local`. A line that does not print ends the command with 1 beside the record it laid.
#[test]
fn a_record_laid_for_another_volume_or_instance_is_refused_by_the_tenure_s_local_source() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    let [instance, volume, attachment] = taken();
    let root = (own_euid(), (0, &host));
    let others = [
        (instance.as_str(), "vol-0fffffffffffffff0"),
        ("i-0fffffffffffffff0", volume.as_str()),
    ];
    for (instance, volume) in others {
        let mut cycle = Cycle::new();
        let words = [
            (INSTANCE, Some(instance)),
            (VOLUME, Some(volume)),
            (ATTACHMENT, Some(attachment.as_str())),
        ];
        worded(&mut cycle, &words);
        let mut out = Vec::new();
        assert_eq!(prepared(&cycle.var(), root, demanded(), &mut out), 0);
        assert_eq!(local(&cycle), Err(Local::Binding), "{instance} {volume}");
    }
    let mut cycle = Cycle::new();
    let words = [
        (INSTANCE, Some(instance.as_str())),
        (VOLUME, Some(volume.as_str())),
        (ATTACHMENT, Some(attachment.as_str())),
    ];
    worded(&mut cycle, &words);
    assert_eq!(prepared(&cycle.var(), root, demanded(), &mut Closed), 1);
    assert_eq!(local(&cycle).map(|record| record.pair()), Ok(demanded()));
}
