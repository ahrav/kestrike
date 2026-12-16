//! `kestrike-record` decodes the value a store item holds under its key and
//! exits 0, 1 or 2 by its documented contract. These tests spawn the built
//! binary through `CARGO_BIN_EXE_kestrike-record` and hand it values that
//! the crate's own encoders write.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]
#![allow(
    clippy::disallowed_methods,
    reason = "these integration tests launch the record decoder"
)]

use std::io::Write;
use std::num::{NonZeroU16, NonZeroU32};
use std::process::{Command, Output, Stdio};

use kestrike::failover::loss::{Phase, Receipt, Request};
use kestrike::failover::records::{
    CoveragePage, Host, Layout, Namespace, Reach, Record, ShardRecord, VolumeId,
};
use kestrike::failover::standbys::{Census, Zone};
use kestrike::net::ownership::{Shard, ShardGeneration};
use kestrike::storage::store::ITEM_LIMIT;

const USAGE: &str = "; give one key, as shard#<shard>";

/// Starts the decoder with `args` and `input` on its standard input. A
/// decoder that exits before it reads leaves the write an error, which the
/// case's own assertions on the output cover.
fn decode(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_kestrike-record"))
        .env_clear()
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let _ = stdin.write_all(input);
    drop(stdin);
    child.wait_with_output().unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn namespace() -> Namespace {
    Namespace::new([7; 16]).unwrap()
}

fn shard() -> Shard {
    Shard::new(7).unwrap()
}

fn shard_record() -> ShardRecord {
    ShardRecord {
        shard: shard(),
        generation: ShardGeneration::new(3).unwrap(),
        active: VolumeId::new("vol-0a").unwrap(),
        owner: Host::new(11).unwrap(),
        attempts: 4,
        spare: Some((VolumeId::new("vol-0b").unwrap(), Host::new(12).unwrap())),
        checkpoint: None,
        cut: 0,
        pages: NonZeroU16::new(2).unwrap(),
        page_cap: NonZeroU32::new(4096).unwrap(),
        namespace: namespace(),
        ancestry: Default::default(),
        standby: None,
        reach: Reach::Shared,
        label: None,
        binding: None,
    }
}

fn receipt() -> Receipt {
    Receipt {
        request: Request {
            namespace: namespace(),
            shard: shard(),
            generation: ShardGeneration::new(4).unwrap(),
        },
        layout: Layout {
            units: 64,
            slots: 3,
            slot_units: 3,
            entries: 64,
        },
        attempt: 2,
        phase: Phase::Created(VolumeId::new("vol-0c").unwrap()),
        held: true,
        released: false,
    }
}

fn page() -> CoveragePage {
    CoveragePage {
        fence: 0,
        saturated: false,
        entries: Vec::new(),
    }
}

/// A value that a record's encoder writes prints, under its key, as the
/// key's line and then every field of the record its decoder returns, with
/// exit 0 and nothing on standard error: a shard record, a replacement
/// receipt, a coverage page and a census.
#[test]
fn a_value_the_crate_encodes_prints_every_field_under_its_key() {
    let (record, receipt, page) = (shard_record(), receipt(), page());
    let census = Census::empty(Zone(3));
    // Premise: each value is one its own codec holds.
    assert_eq!(ShardRecord::decode(&record.encode()).ok(), Some(record));
    assert_eq!(
        Receipt::decode(&receipt.encode()).ok().as_ref(),
        Some(&receipt)
    );
    assert_eq!(
        CoveragePage::decode(&page.encode()).ok().as_ref(),
        Some(&page)
    );
    let cases = [
        (
            "shard#7",
            record.encode(),
            "key: shard#7\nshard: 7\ngeneration (g): 3\nactive: vol-0a\nowner: 11\n\
             attempts (E): 4\nspare: vol-0b on host 12\ncheckpoint: none\ncut: 0\npages: 2\n\
             page_cap: 4096\nnamespace: 07070707070707070707070707070707\n\
             ancestry: 0 suffixes\nstandby: none\nreach: Shared\nlabel: none\nbinding: none\n"
                .to_owned(),
        ),
        (
            "replacement#7",
            receipt.encode(),
            format!(
                "key: replacement#7\nshard: 7\ngeneration (g): 4\n\
                 namespace: 07070707070707070707070707070707\n\
                 layout: units 64 slots 3 slot_units 3 entries 64\nattempt: 2\n\
                 phase: Created vol-0c\nheld: true\nreleased: false\ntoken: {}\n",
                receipt.token()
            ),
        ),
        (
            "page#7#1",
            page.encode(),
            format!("key: page#7#1\n{page:#?}\n"),
        ),
        (
            "standbys#3",
            census.encode(),
            "key: standbys#3\nzone: 3\nentries: 0\n".to_owned(),
        ),
    ];
    for (key, value, printed) in cases {
        let output = decode(&[key], &value);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{key}: {}",
            text(&output.stderr)
        );
        assert_eq!(text(&output.stdout), printed, "{key}");
        assert!(output.stderr.is_empty(), "{key}: {}", text(&output.stderr));
    }
}

/// A value that is not the record its key names exits 1 and prints no
/// field: a record of another shard or zone names both keys, and a value of
/// another kind or a value cut short names the decoder's refusal.
#[test]
fn a_value_of_another_name_or_another_kind_exits_1_and_prints_no_field() {
    let record = shard_record().encode();
    let cases: [(&str, Vec<u8>, &str); 5] = [
        (
            "shard#8",
            record.clone(),
            "is the record of shard#7, not of shard#8",
        ),
        (
            "replacement#8",
            receipt().encode(),
            "is the record of replacement#7, not of replacement#8",
        ),
        (
            "standbys#4",
            Census::empty(Zone(3)).encode(),
            "is the record of standbys#3, not of standbys#4",
        ),
        (
            "replacement#7",
            record.clone(),
            "do not decode as the record of replacement#7",
        ),
        (
            "shard#7",
            record[..record.len() - 1].to_vec(),
            "do not decode as the record of shard#7: Length",
        ),
    ];
    for (key, value, refusal) in cases {
        let output = decode(&[key], &value);
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{key}: {stderr}");
        assert!(stderr.contains(refusal), "{key}: {stderr}");
        assert!(output.stdout.is_empty(), "{key}: {}", text(&output.stdout));
    }
}

/// A command line or an input the decoder refuses exits 2 with the usage
/// line and prints no field: no key, two keys, a key of no kind, a key whose
/// number has a leading zero, is zero or is absent, an empty input, and an
/// input one byte longer than the store's limit.
#[test]
fn a_refused_key_or_input_exits_2_with_the_usage_line() {
    let record = shard_record().encode();
    let long = vec![0; ITEM_LIMIT + 1];
    let cases: [(&[&str], &[u8]); 9] = [
        (&[], &record),
        (&["shard#7", "shard#7"], &record),
        (&["bogus#7"], &record),
        (&["shard#07"], &record),
        (&["shard#0"], &record),
        (&["shard#"], &record),
        (&["page#7"], &record),
        (&["shard#7"], &[]),
        (&["shard#7"], &long),
    ];
    for (args, input) in cases {
        let output = decode(args, input);
        let stderr = text(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(stderr.contains(USAGE), "{args:?}: {stderr}");
        assert!(output.stdout.is_empty(), "{args:?}");
    }
}

/// `--help` and `-h` print the usage and the exit statuses on standard
/// output and exit 0 with nothing on standard error.
#[test]
fn help_prints_the_usage_and_the_exit_statuses() {
    for flag in ["--help", "-h"] {
        let output = decode(&[flag], &[]);
        let stdout = text(&output.stdout);
        assert_eq!(output.status.code(), Some(0), "{flag}");
        assert!(output.stderr.is_empty(), "{flag}");
        for line in ["kestrike-record <key> < value", "It exits 0 where"] {
            assert!(stdout.contains(line), "{flag}: {line} in {stdout}");
        }
    }
}
