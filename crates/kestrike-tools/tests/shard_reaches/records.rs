//! Malformed shard values cannot inherit the shared reach of an older format.

use super::vectors::record;
use super::{HEADER, item, page, refusal, run, single};

#[test]
fn every_shard_key_needs_binary_value_bytes() {
    for val in [
        "",
        r#", "val":{"S":"not a blob"}"#,
        r#", "val":{"B":""}"#,
        r#", "val":{"B":"...."}"#,
    ] {
        let bad = format!(r#"{{"pk":{{"S":"shard#8"}}{val}}}"#);
        let pages = page("null", None, &[&bad, &item("shard#7", &record(2, 0))]);
        let capture = format!("{HEADER}{pages}");
        refusal(&capture, 6, "no value bytes: shard#8");
        let rows = String::from_utf8(run(&capture).stdout).unwrap();
        assert_eq!(
            rows.lines()
                .filter(|row| row.starts_with("key=shard#"))
                .count(),
            2
        );
    }
}

fn refused_base64_tail(ending: &str) {
    let b = record(2, 0);
    let encoded = super::base64(&b);
    let digits = encoded.strip_suffix("AA==").unwrap();
    let row = item("shard#7", &b).replace(&encoded, &format!("{digits}{ending}"));
    refusal(
        &format!("{HEADER}{}", page("null", None, &[&row])),
        6,
        "no value bytes: shard#7",
    );
}

#[test]
fn base64_requires_whole_padded_groups() {
    for tail in ["AA", "AA==="] {
        refused_base64_tail(tail);
    }
}

#[test]
fn base64_rejects_a_sign_outside_its_alphabet() {
    refused_base64_tail("-A==");
}

#[test]
fn base64_rejects_nonzero_bits_after_the_last_byte() {
    refused_base64_tail("AB==");
}

#[test]
fn only_the_shard_magic_selects_a_record() {
    let mut b = record(2, 0);
    b[..4].copy_from_slice(b"VOLR");
    refusal(&single("shard#7", &b), 7, "bad magic: shard#7");
}

#[test]
fn a_known_length_cannot_select_an_unknown_format() {
    let mut b = record(3, 0);
    b[4..6].copy_from_slice(&258u16.to_be_bytes());
    refusal(&single("shard#7", &b), 8, "unknown format 258: shard#7");
}

#[test]
fn each_format_requires_its_exact_length() {
    for v in 2..=7 {
        let b = record(v, 1);
        for len in [
            4,
            b.len() - 1,
            b.len() + 1,
            if b.len() == 259 { 267 } else { 259 },
        ] {
            let mut wrong = b.clone();
            wrong.resize(len, 0);
            refusal(&single("shard#7", &wrong), 9, "wrong length: shard#7");
        }
    }
}

#[test]
fn a_shard_number_is_nonzero_and_matches_its_canonical_key() {
    for key in ["shard#8", "shard#07", "shard#+7", "shard#"] {
        refusal(&single(key, &record(2, 0)), 10, "key/shard mismatch");
    }
    let mut large = record(2, 0);
    large[6..10].copy_from_slice(&[1, 2, 3, 4]);
    let out = run(&single("shard#16909060", &large));
    assert_eq!(out.status.code(), Some(0));
    assert!(
        String::from_utf8(out.stdout)
            .unwrap()
            .contains("key=shard#16909060 shard=16909060 ")
    );
    refusal(&single("shard#4", &large), 10, "key/shard mismatch");
    let mut zero = record(2, 0);
    zero[9] = 0;
    refusal(&single("shard#0", &zero), 10, "key/shard mismatch");
}

#[test]
fn a_reach_byte_is_never_defaulted_to_shared() {
    for format in [4, 7] {
        for byte in [0, 3, 255] {
            refusal(
                &single("shard#7", &record(format, byte)),
                11,
                &format!("unknown reach {byte}: shard#7"),
            );
        }
    }
}

#[test]
fn a_single_host_does_not_hide_the_later_rows() {
    let mut b = record(2, 0);
    b[9] = 8;
    let rows = page(
        "null",
        None,
        &[&item("shard#7", &record(4, 2)), &item("shard#8", &b)],
    );
    let capture = format!("{HEADER}{rows}");
    refusal(&capture, 1, "single-host reach: shard#7 attached");
    assert!(
        String::from_utf8(run(&capture).stdout)
            .unwrap()
            .contains("key=shard#8 shard=8 format=2 reach=shared ")
    );
}
#[test]
fn the_last_diagnostic_keeps_the_fault_and_every_observed_single_host_reach() {
    let attached = item("shard#7", &record(4, 2));
    let mut instance = record(7, 1);
    instance[9] = 8;
    let later = item("shard#8", &instance);
    let broken = item("shard#9", b"SHRD");
    let first = page("null", Some("next"), &[&broken, &attached]);
    let last = page(r#""next""#, None, &[&later]);
    for (text, code, reason) in [
        (format!("{HEADER}{first}{last}"), 9, "wrong length: shard#9"),
        (
            format!("{HEADER}{first}froze here\n{last}"),
            4,
            "cut or malformed capture",
        ),
        (
            format!("{HEADER}{first}{}", last.replace("\"next\"", "\"gap\"")),
            5,
            "page chain",
        ),
    ] {
        let out = run(&text);
        let err = String::from_utf8(out.stderr).unwrap();
        assert_eq!(out.status.code(), Some(code), "{err}");
        let line = err.lines().last().unwrap();
        assert!(
            line.contains(reason)
                && line.contains("single-host reach: shard#7 attached; single-host count: 2"),
            "{line}"
        );
    }
    let mismatched = single("shard#6", &record(4, 1));
    refusal(
        &mismatched,
        10,
        "single-host reach: shard#6 instance; single-host count: 1",
    );
}
