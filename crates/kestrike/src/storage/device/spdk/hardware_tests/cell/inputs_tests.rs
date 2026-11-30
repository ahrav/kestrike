//! `Inputs::read` stores the value it validated for each variable.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use super::inputs::{Inputs, Workload};
use super::measure::checked;
use super::measure_tests::{WORKLOAD, variables};
use super::owner_tests::Scratch;

fn fifo(path: &Path) {
    let name = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: `name` is a NUL-terminated string that outlives the call.
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
}

fn admitted(scratch: &Scratch) -> HashMap<String, String> {
    let mut whole = variables(&scratch.path().join("state"));
    let workload = scratch.path().join("workload.json");
    std::fs::write(&workload, WORKLOAD).unwrap();
    let workload = workload.to_str().unwrap().to_owned();
    whole.insert("KESTRIKE_CELL_WORKLOAD".to_owned(), workload);
    whole
}

fn refusal(whole: &HashMap<String, String>, changes: &[(&str, &str)]) -> Option<String> {
    let mut changed = whole.clone();
    for (name, value) in changes {
        changed.insert(format!("KESTRIKE_CELL_{name}"), (*value).to_owned());
    }
    checked(&|name| changed.get(name).cloned()).err()
}

/// Before state directory creation, `checked` reports which variable points to a FIFO or a file larger than 1 MiB.
#[test]
fn a_special_or_oversized_input_file_is_refused_before_any_effect() {
    let scratch = Scratch::new();
    let whole = admitted(&scratch);
    assert!(refusal(&whole, &[]).is_none());
    let at = |name: &str| scratch.path().join(name).to_str().unwrap().to_owned();
    fifo(Path::new(&at("fifo")));
    let padded = |bytes: usize| format!("{WORKLOAD}{}", " ".repeat(bytes - WORKLOAD.len()));
    std::fs::write(at("long"), padded((1 << 20) + 1)).unwrap();
    std::fs::write(at("full"), padded(1 << 20)).unwrap();
    assert!(refusal(&whole, &[("WORKLOAD", &at("full"))]).is_none());
    for (name, special, long) in [
        (
            "WORKLOAD",
            vec![("WORKLOAD", at("fifo"))],
            vec![("WORKLOAD", at("long"))],
        ),
        (
            "TARGETS",
            vec![("CLASS", "candidate".to_owned()), ("TARGETS", at("fifo"))],
            vec![("CLASS", "candidate".to_owned()), ("TARGETS", at("long"))],
        ),
    ] {
        let changes = |pairs: &[(&'static str, String)]| {
            let pairs: Vec<(&str, &str)> = pairs
                .iter()
                .map(|(name, value)| (*name, value.as_str()))
                .collect();
            refusal(&whole, &pairs)
        };
        let named = Some(format!("KESTRIKE_CELL_{name}"));
        assert_eq!(changes(&special), named);
        assert_eq!(changes(&long), named);
    }
    let targets = [("CLASS", "candidate"), ("TARGETS", &at("workload.json"))];
    assert!(refusal(&whole, &targets).is_none());
    assert!(!scratch.path().join("state").exists());
}

/// `Inputs::read` looks each variable up once. If the provider returns a malformed `KESTRIKE_CELL_DEVICE` or `KESTRIKE_CELL_TARGETS` value on the first lookup, `Inputs::read` returns `Err` with that variable's name.
#[test]
fn each_variable_is_read_once() {
    let scratch = Scratch::new();
    let mut whole = variables(scratch.path());
    whole.insert("KESTRIKE_CELL_CLASS".to_owned(), "candidate".to_owned());
    whole.insert("KESTRIKE_CELL_TARGETS".to_owned(), "/t.json".to_owned());
    let lookups = RefCell::new(HashMap::<String, u32>::new());
    let counted = |name: &str| {
        *lookups.borrow_mut().entry(name.to_owned()).or_default() += 1;
        whole.get(name).cloned()
    };
    let read = Inputs::read(&counted).unwrap();
    assert_eq!(read.device.to_str(), Some("/dev/nvme1n1"));
    assert_eq!(read.targets, Some("/t.json".into()));
    let lookups = lookups.into_inner();
    assert_eq!(lookups.len(), whole.len());
    assert!(lookups.values().all(|&count| count == 1), "{lookups:?}");

    for (name, first) in [
        ("KESTRIKE_CELL_DEVICE", "/dev/../etc/passwd"),
        ("KESTRIKE_CELL_TARGETS", "relative.json"),
    ] {
        let asked = RefCell::new(0);
        let changing = |asked_name: &str| {
            if asked_name != name {
                return whole.get(asked_name).cloned();
            }
            *asked.borrow_mut() += 1;
            match *asked.borrow() {
                1 => Some(first.to_owned()),
                _ => whole.get(asked_name).cloned(),
            }
        };
        assert_eq!(Inputs::read(&changing), Err(name.to_owned()));
    }
}

fn changed(from: &str, to: &str) -> String {
    assert_eq!(WORKLOAD.matches(from).count(), 1, "{from}");
    WORKLOAD.replacen(from, to, 1)
}

fn refused(from: &str, to: &str) -> String {
    Workload::parse(changed(from, to).as_bytes()).unwrap_err()
}

const ZEROS: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[test]
fn a_workload_file_reads_in_each_form_the_tape_generator_reads() {
    let row = format!("{{\"path\":\"a.rs\",\"sha256\":\"{ZEROS}\"}}");
    let other = format!(
        "{{\"sha256\":\"{}\",\"path\":\"b\"}}",
        "0123456789abcdef".repeat(4)
    );
    let long_kind = format!("\"kind\":\"{}\"", "a-0".repeat(10) + "zz");
    for (from, to) in [
        ("\"kind\":\"made\"", "\"kind\":\"ebs-gp3-1\""),
        ("\"kind\":\"made\"", long_kind.as_str()),
        ("\"kind\":\"made\"", "\"kind\":\"m\\u0061de\""),
        ("\"kind\":", " \"kind\"\t:\r\n"),
        ("\"inputs\":[]", &format!("\"inputs\":[{row},{other}]")),
        ("\"weights\":[0,1]", "\"weights\":[4294967295,1]"),
        (
            "\"large_object_bytes\":1048576",
            "\"large_object_bytes\":4096",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":4294967296",
        ),
        ("\"concurrency\":2", "\"concurrency\":1024"),
        (
            "\"requests_per_second\":3",
            "\"requests_per_second\":1000000",
        ),
        ("\"miss_share\":0.25", "\"miss_share\":0"),
        ("\"miss_share\":0.25", "\"miss_share\":0.0"),
        ("\"miss_share\":0.25", "\"miss_share\":0.250"),
        ("\"miss_share\":0.25", "\"miss_share\":0.999999999"),
        ("\"raw_flush\":false", "\"raw_flush\":true"),
        ("\"refill_cap_s\":60", "\"refill_cap_s\":86400"),
        ("\"seeds\":[6,5]", "\"seeds\":[0,16777215]"),
    ] {
        let read = Workload::parse(changed(from, to).as_bytes());
        assert!(read.is_ok(), "{to}: {read:?}");
    }
    let read = Workload::parse(changed("\"kind\":\"made\"", "\"kind\":\"m\\u0061de\"").as_bytes());
    assert_eq!(read.unwrap().kind, "made");
}

#[test]
fn a_workload_file_the_tape_generator_refuses_is_refused_by_its_key() {
    let row = |path: &str, digest: &str| format!("{{\"path\":\"{path}\",\"sha256\":\"{digest}\"}}");
    let rows = |rows: &[String]| format!("\"inputs\":[{}]", rows.join(","));
    let upper = ZEROS.replacen('0', "A", 1);
    let many = format!("\"object_bytes\":[{}]", vec!["4096"; 65].join(","));
    let kind = |kind: &str| format!("\"kind\":{kind}");
    let cases: Vec<(&str, String, &str)> = vec![
        (
            "\"kind\":\"made\"",
            kind("\"\""),
            "kind: is not 1 to 32 bytes",
        ),
        (
            "\"kind\":\"made\"",
            kind("\"Made\""),
            "kind: is not 1 to 32 bytes",
        ),
        (
            "\"kind\":\"made\"",
            kind("\"made up\""),
            "kind: is not 1 to 32 bytes",
        ),
        (
            "\"kind\":\"made\"",
            kind("\"made\\\"\""),
            "kind: is not 1 to 32 bytes",
        ),
        (
            "\"kind\":\"made\"",
            kind(&format!("\"{}\"", "a".repeat(33))),
            "kind: is not 1 to 32 bytes",
        ),
        ("\"kind\":\"made\"", kind("7"), "kind: is not a string"),
        (
            "\"inputs\":[]",
            "\"inputs\":{}".to_owned(),
            "inputs: is not an array",
        ),
        (
            "\"inputs\":[]",
            "\"inputs\":[1]".to_owned(),
            "inputs[0]: is not an object",
        ),
        (
            "\"inputs\":[]",
            "\"inputs\":[{\"path\":\"a\"}]".to_owned(),
            "inputs[0].sha256: the key is missing",
        ),
        (
            "\"inputs\":[]",
            rows(&[row("", ZEROS)]),
            "inputs[0].path: is empty",
        ),
        (
            "\"inputs\":[]",
            rows(&[row("a", ZEROS), row("a", ZEROS)]),
            "inputs[1].path: repeats",
        ),
        (
            "\"inputs\":[]",
            rows(&[row("a", &upper)]),
            "inputs[0].sha256: is not 64 lowercase",
        ),
        (
            "\"inputs\":[]",
            rows(&[row("a", &ZEROS[1..])]),
            "inputs[0].sha256: is not 64 lowercase",
        ),
        (
            "\"inputs\":[]",
            "\"inputs\":[{\"path\":\"a\",\"sha256\":7}]".to_owned(),
            "inputs[0].sha256: is not a string",
        ),
        (
            "\"inputs\":[]",
            "\"inputs\":[{\"path\":\"a\",\"size\":7}]".to_owned(),
            "inputs[0].size: the key is unknown",
        ),
        (
            "\"object_bytes\":[4096,1048576]",
            "\"object_bytes\":[]".to_owned(),
            "sizes.object_bytes: is not 1 to 64 items",
        ),
        (
            "\"object_bytes\":[4096,1048576]",
            many,
            "sizes.object_bytes: is not 1 to 64 items",
        ),
        (
            "\"object_bytes\":[4096,1048576]",
            "\"object_bytes\":[0,1048576]".to_owned(),
            "sizes.object_bytes[0]: is not an integer from 1",
        ),
        (
            "\"metadata_bytes\":[64,256]",
            "\"metadata_bytes\":[64]".to_owned(),
            "sizes.metadata_bytes: differs in length",
        ),
        (
            "\"weights\":[0,1]",
            "\"weights\":[1]".to_owned(),
            "sizes.weights: differs in length",
        ),
        (
            "\"weights\":[0,1]",
            "\"weights\":[0,0]".to_owned(),
            "sizes.weights: do not sum",
        ),
        (
            "\"weights\":[0,1]",
            "\"weights\":[4294967296,1]".to_owned(),
            "sizes.weights: do not sum",
        ),
        (
            "\"weights\":[0,1]",
            "\"weights\":[18446744073709551615,18446744073709551615]".to_owned(),
            "sizes.weights: do not sum",
        ),
        (
            "\"large_object_bytes\":1048576",
            "\"large_object_bytes\":8192".to_owned(),
            "sizes.large_object_bytes: is none of sizes.object_bytes",
        ),
        (
            "\"large_object_bytes\":1048576",
            "\"large_object_bytes\":0".to_owned(),
            "sizes.large_object_bytes: is not an integer from 1",
        ),
        (
            "\"volume_gib\":1",
            "\"volume_gib\":0".to_owned(),
            "sizes.volume_gib: is not an integer from 1",
        ),
        (
            "\"volume_gib\":1",
            "\"volume_gib\":1048576".to_owned(),
            "sizes.volume_gib: is not an integer from 1 to 1048575",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":0".to_owned(),
            "sizes.population_objects: is not an integer",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":4294967297".to_owned(),
            "sizes.population_objects: is not an integer",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":8.0".to_owned(),
            "sizes.population_objects: is not an integer",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":8e0".to_owned(),
            "sizes.population_objects: is not an integer",
        ),
        (
            "\"population_objects\":8",
            "\"population_objects\":-0".to_owned(),
            "sizes.population_objects: is not an integer",
        ),
        (
            "\"keys\":\"uniform\"",
            "\"keys\":\"zipf\"".to_owned(),
            "sizes.keys: names a distribution other than uniform",
        ),
        (
            "\"keys\":\"uniform\"",
            "\"keys\":1".to_owned(),
            "sizes.keys: is not a string",
        ),
        (
            "\"concurrency\":2",
            "\"concurrency\":0".to_owned(),
            "rates.concurrency: is not an integer from 1 to 1024",
        ),
        (
            "\"concurrency\":2",
            "\"concurrency\":1025".to_owned(),
            "rates.concurrency: is not an integer from 1 to 1024",
        ),
        (
            "\"requests_per_second\":3",
            "\"requests_per_second\":1000001".to_owned(),
            "rates.requests_per_second: is not an integer",
        ),
        (
            "\"raw_flush\":false",
            "\"raw_flush\":0".to_owned(),
            "rates.raw_flush: is not a boolean",
        ),
        (
            "\"steady_s\":2",
            "\"steady_s\":0".to_owned(),
            "durations.steady_s: is not an integer from 1 to 86400",
        ),
        (
            "\"saturation_s\":1",
            "\"saturation_s\":86401".to_owned(),
            "durations.saturation_s: is not an integer",
        ),
        (
            "\"restart_span_s\":3",
            "\"restart_span_s\":0".to_owned(),
            "durations.restart_span_s: is not an integer",
        ),
        (
            "\"refill_cap_s\":60",
            "\"refill_cap_s\":86401".to_owned(),
            "durations.refill_cap_s: is not an integer",
        ),
        (
            "\"seeds\":[6,5]",
            "\"seeds\":[]".to_owned(),
            "seeds: is empty",
        ),
        (
            "\"seeds\":[6,5]",
            "\"seeds\":[6,6]".to_owned(),
            "seeds[1]: repeats an earlier item",
        ),
        (
            "\"seeds\":[6,5]",
            "\"seeds\":[16777216]".to_owned(),
            "seeds[0]: is not an integer from 0 to 16777215",
        ),
        (
            "\"seeds\":[6,5]",
            "\"seeds\":6".to_owned(),
            "seeds: is not an array",
        ),
        (
            "\"metadata_bytes\":[64,256]",
            "\"metadata_bytes\":[64,1072693249]".to_owned(),
            "sizes.metadata_bytes: with its class's object_bytes",
        ),
        (
            "\"kind\":\"made\",",
            "\"kind\":\"made\",\"extra\":1,".to_owned(),
            "extra: the key is unknown",
        ),
        (
            "\"kind\":\"made\",",
            "\"kind\":\"made\",\"kind\":\"made\",".to_owned(),
            "byte 15: the key \"kind\" repeats",
        ),
        (
            ",\"seeds\":[6,5]",
            String::new(),
            "seeds: the key is missing",
        ),
        ("\"seeds\":[6,5]}", "\"seeds\":[6,5]} x".to_owned(), "byte "),
        (
            "\"seeds\":[6,5]}",
            "\"seeds\":[[[[[[[[6]]]]]]]]}".to_owned(),
            "byte ",
        ),
        ("\"seeds\":[6,5]", "\"seeds\":[06]".to_owned(), "byte "),
        (
            "\"seeds\":[6,5]",
            "\"seeds\":[18446744073709551616]".to_owned(),
            "byte ",
        ),
    ];
    for (from, to, refusal) in cases {
        let read = refused(from, &to);
        assert!(read.starts_with(refusal), "{to}: {read}");
    }
    for share in [
        "1",
        "1.0",
        "0.5e0",
        "2.5e-1",
        "-0.5",
        "-0",
        "0.1234567890",
        "\"0.25\"",
        "0.25000000000000000001",
        "true",
    ] {
        let read = refused("\"miss_share\":0.25", &format!("\"miss_share\":{share}"));
        assert!(
            read.starts_with("rates.miss_share: is not a decimal"),
            "{share}: {read}"
        );
    }
    assert!(
        Workload::parse(b"\xff")
            .unwrap_err()
            .starts_with("byte 0: invalid UTF-8")
    );
    assert!(
        Workload::parse(b"[]")
            .unwrap_err()
            .starts_with("is not an object")
    );
}
