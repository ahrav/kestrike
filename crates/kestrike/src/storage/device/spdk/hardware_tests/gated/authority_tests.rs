//! The `prepare` case's writer: what it lays, what it refuses, and what a gated open's preflight reads of it.

use super::super::cell::binding::{Host, OwnerLock};
use super::super::cell::commands::own_euid;
use super::super::cell::owner::Opened;
use super::super::cell::rules::OPENED_FRESH;
use super::authority::{ATTACHMENT, INSTANCE, Unlaid, VOLUME, laid, prepared, record};
use super::commands_tests::custody::Cycle;
use super::owner::Tenured;
use super::owner_tests::{Doubled, Run, rig, shape, tenured_by};
use crate::bind::authority_tests::{Setup, owner_setup};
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

fn opened(setup: &Setup) -> Tenured {
    let arena = shape().arena(TestPlatform::heap(4096));
    let (mut rig, _) = rig(&arena);
    tenured_by(&mut rig, &mut Doubled::new(), setup, Run::of(1))
}

/// A record laid under the pair a gated open demands reads back with its binding and that pair, and the open
/// passes its preflight: it opens cold over the empty store.
#[test]
fn the_laid_record_reads_back_with_its_binding_and_pair_and_passes_the_gated_preflight() {
    let mut setup = unlaid();
    let demanded = Run::of(1).pair;
    let lay = record(sample().binding().clone(), demanded).unwrap();
    assert_eq!(laid(&mut setup.lock, &lay), Ok(()));
    let read = LocalSource::local(&setup.lock).unwrap();
    assert_eq!(
        (read.binding(), read.pair()),
        (sample().binding(), demanded)
    );
    let tenured = opened(&setup);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Cold, OPENED_FRESH),
        "{tenured:?}"
    );
}

/// The control: a body that lays the record under another host ID than the open demands. The record reads, and the
/// preflight refuses the open as `pair`.
#[test]
fn a_record_laid_under_another_pair_is_refused_at_the_gated_preflight_as_pair() {
    let mut setup = unlaid();
    let demanded = Run::of(1).pair;
    let other = Pair {
        exhid: gate_fixture::foreign().exhid,
        key: demanded.key,
    };
    assert_ne!(other, demanded);
    let lay = record(sample().binding().clone(), other).unwrap();
    assert_eq!(laid(&mut setup.lock, &lay), Ok(()));
    assert_eq!(LocalSource::local(&setup.lock).unwrap().pair(), other);
    let tenured = opened(&setup);
    assert_eq!(
        (tenured.open, tenured.code.as_str()),
        (Opened::Refused, "pair"),
        "{tenured:?}"
    );
}

/// The writer lays once. A record that reads, and an entry the local source refuses, each stay byte for byte.
#[test]
fn a_standing_record_is_refused_and_left_byte_for_byte() {
    let other = Pair {
        exhid: gate_fixture::foreign().exhid,
        key: Run::of(1).pair.key,
    };
    let lay = record(sample().binding().clone(), other).unwrap();
    for planted in [None, Some(b"no record".as_slice())] {
        let mut setup = owner_setup();
        let path = setup.state.join("authority");
        if let Some(bytes) = planted {
            std::fs::write(&path, bytes).unwrap();
        }
        let stood = std::fs::read(&path).unwrap();
        let refused = laid(&mut setup.lock, &lay).unwrap_err();
        assert!(matches!(refused, Unlaid::Standing(_)), "{refused:?}");
        assert_eq!(std::fs::read(&path).unwrap(), stood, "{planted:?}");
    }
}

fn worded(cycle: &mut Cycle, words: [(&str, Option<&str>); 3]) {
    for (short, value) in words {
        let name = super::super::cell::inputs::Reader::name(short);
        match value {
            Some(value) => cycle.vars.insert(name, value.to_owned()),
            None => cycle.vars.remove(&name),
        };
    }
}

/// The command lays the fixture pair's record of its three words once, exits 1 beside a standing record or a held
/// lock, and exits 2 with nothing written for a word the record cannot hold.
#[test]
fn prepare_lays_the_fixture_pair_s_record_once_and_refuses_a_word_it_cannot_take() {
    let host = Host::system();
    if host.in_initial_pid_namespace().ok() != Some(true) {
        eprintln!("skipped: the command's rows need the host's PID namespace");
        return;
    }
    let mut cycle = Cycle::new();
    let caller = (own_euid(), (0, &host));
    let own = gate_fixture::own();
    let binding = sample().binding().clone();
    let (instance, volume, attachment) = (
        binding.instance.as_str(),
        binding.volume.as_str(),
        binding.attachment.as_str(),
    );
    let long = "a".repeat(64);
    let refused = [
        (None, Some(volume), Some(attachment)),
        (Some(instance), None, Some(attachment)),
        (Some(instance), Some(volume), None),
        (Some("i-12"), Some(volume), Some(attachment)),
        (Some("I-0123456789ABCDEF0"), Some(volume), Some(attachment)),
        (
            Some(instance),
            Some("vol0123456789abcdef0"),
            Some(attachment),
        ),
        (Some(instance), Some("vol-"), Some(attachment)),
        (Some(instance), Some(volume), Some("")),
        (Some(instance), Some(volume), Some("two words")),
        (Some(instance), Some(volume), Some(long.as_str())),
    ];
    let path = cycle.state.join("authority");
    let mut out = Vec::new();
    for row in refused {
        worded(
            &mut cycle,
            [(INSTANCE, row.0), (VOLUME, row.1), (ATTACHMENT, row.2)],
        );
        assert_eq!(prepared(&cycle.var(), caller, own, &mut out), 2, "{row:?}");
        assert!(!path.exists(), "{row:?}");
    }
    let taken = [
        (INSTANCE, Some(instance)),
        (VOLUME, Some(volume)),
        (ATTACHMENT, Some(attachment)),
    ];
    worded(&mut cycle, taken);
    let held = OwnerLock::acquire(&cycle.state).unwrap();
    assert_eq!(
        prepared(&cycle.var(), caller, own, &mut out),
        1,
        "a held lock"
    );
    assert!(!path.exists());
    drop(held);
    assert!(out.is_empty(), "no line without a record laid");
    assert_eq!(prepared(&cycle.var(), caller, own, &mut out), 0);
    let printed = format!(
        "\nAUTHORITY {{\"attachment\":\"{attachment}\",\"instance\":\"{instance}\",\"volume\":\"{volume}\"}}\n"
    );
    assert_eq!(String::from_utf8(out.clone()).unwrap(), printed);
    let laid = std::fs::read(&path).unwrap();
    let lock = OwnerLock::acquire(&cycle.state).unwrap();
    let read = LocalSource::local(&lock.0).unwrap();
    assert_eq!((read.binding(), read.pair()), (&binding, own));
    drop(lock);
    worded(&mut cycle, [(ATTACHMENT, Some("attach-later")); 3]);
    assert_eq!(
        prepared(&cycle.var(), caller, own, &mut out),
        1,
        "a standing record"
    );
    assert_eq!(std::fs::read(&path).unwrap(), laid);
    let state = super::super::cell::inputs::Reader::name("STATE");
    cycle.vars.remove(&state);
    assert_eq!(
        prepared(&cycle.var(), caller, own, &mut out),
        2,
        "no state word"
    );
    assert_eq!(
        String::from_utf8(out).unwrap(),
        printed,
        "one line, of the one record laid"
    );
}

/// The case lays the pair the gated owner's tenure demands: both name the fixture's own pair.
#[test]
fn the_case_lays_the_pair_the_gated_tenure_demands() {
    let fixture = "crate::storage::gate_fixture::own()";
    let case = include_str!("authority.rs");
    let body = &case[case.find("\npub(super) fn prepare_command(").unwrap()..];
    assert_eq!(body.matches(fixture).count(), 1, "{body}");
    let owner = include_str!("commands.rs");
    let tenure = &owner[owner.find("\nfn tenure(").unwrap()..];
    let tenure = &tenure[..tenure.find("\n}\n").unwrap()];
    let demanded = format!("pair: {fixture},");
    assert_eq!(tenure.matches(&demanded).count(), 2, "{tenure}");
}
