//! Runs the grace trace writer with `--seeds` against a stand-in `quint`.

use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::Output;

use kestrike_tools::json::{self, Value};

use crate::fixture_writers::{run, write_script};
use crate::paths::tests::Scratch;

/// Writes one state more than its `--max-steps`, each holding the `--seed` it was given.
const STAND_IN: &str = r##"#!/bin/sh
set -eu
while [ "$#" -gt 0 ]; do
  case "$1" in
    --seed) shift; seed=$1 ;;
    --max-steps) shift; steps=$1 ;;
    --out-itf) shift; out=$1 ;;
  esac
  shift
done
{ printf '{"#meta":{"format":"ITF"},"states":[{"seed":"%s"}' "$seed"
  for i in $(seq "$steps"); do printf ',{"seed":"%s"}' "$seed"; done
  printf ']}\n'; } > "$out"
"##;

fn write(quint: &Path, output: &Path, seeds: &[&str]) -> Output {
    let mut args = vec![
        OsStr::new("--quint"),
        quint.as_os_str(),
        OsStr::new("--output"),
        output.as_os_str(),
    ];
    args.extend(seeds.iter().map(OsStr::new));
    run("grace_fixtures", &args)
}

#[test]
fn a_seed_list_writes_one_recorded_trace_a_seed_and_no_recipe_s_trace() {
    let scratch = Scratch::new("grace-seeds");
    let (stub, output) = (scratch.0.join("quint"), scratch.0.join("out"));
    write_script(&stub, STAND_IN);
    let done = write(&stub, &output, &["--seeds=0x16a00,0xAB,0xffffffffffffffff"]);
    assert_eq!(done.status.code(), Some(0), "{done:?}");
    let mut written: Vec<String> = fs::read_dir(&output)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.ends_with(".itf.json"))
        .collect();
    written.sort_unstable();
    let expected = [
        ("seed_16a00.itf.json", "0x16a00"),
        ("seed_ab.itf.json", "0xab"),
        ("seed_ffffffffffffffff.itf.json", "0xffffffffffffffff"),
    ];
    assert_eq!(written, expected.map(|(name, _)| name));
    for (name, seed) in expected {
        let text = fs::read_to_string(output.join(name)).unwrap();
        let trace = json::parse_unique(&text).unwrap();
        let record = member(member(&trace, "#meta"), "grace");
        assert_eq!(
            member(record, "seed"),
            &Value::String(seed.into()),
            "{name}"
        );
        assert_eq!(
            member(record, "steps"),
            &Value::Integer(16u64.into()),
            "{name}"
        );
        assert_eq!(member(record, "recipe"), &Value::Array(vec![]), "{name}");
        let state = json::parse_unique(&format!("{{\"seed\":\"{seed}\"}}")).unwrap();
        assert_eq!(
            member(&trace, "states"),
            &Value::Array(vec![state; 17]),
            "{name}"
        );
    }
}

fn member<'a>(value: &'a Value, name: &str) -> &'a Value {
    let Value::Object(object) = value else {
        panic!("an object with {name}: {value:?}")
    };
    object
        .get(name)
        .unwrap_or_else(|| panic!("no {name}: {value:?}"))
}

#[test]
fn a_malformed_seed_list_is_refused_with_code_2_before_quint_starts() {
    for seeds in [
        &["--seeds="][..],
        &["--seeds=0x"],
        &["--seeds=16a00"],
        &["--seeds=0x+5"],
        &["--seeds=0x1,"],
        &["--seeds=0x1, 0x2"],
        &["--seeds=0x10000000000000000"],
        &["--seeds=0x1,0x01"],
        &["--seeds=0x1", "--seeds=0x2"],
        &["--seeds", "0x1"],
        &["--output", "--seeds=0x1, 0x2"],
        &["--seeds=0x1", "--output", "--seeds=0x2, 0x3"],
    ] {
        let scratch = Scratch::new("grace-seeds");
        let (stub, output) = (scratch.0.join("quint"), scratch.0.join("out"));
        write_script(&stub, STAND_IN);
        let done = write(&stub, &output, seeds);
        assert_eq!(done.status.code(), Some(2), "{seeds:?}: {done:?}");
        assert!(done.stdout.is_empty(), "{seeds:?}: {done:?}");
        assert!(!output.exists(), "{seeds:?}: the writer made its output");
    }
}
