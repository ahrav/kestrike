//! The gate's self-test under Python 3.9.25 (`python3 -I`) supplies the expected values for fields that
//! `filled` sets and for the constants. The committed manifest supplies the expected values for all
//! remaining fields.

use std::fs::{self, File};
use std::process::{Command, Stdio};

use super::{CAMPAIGN, CANDIDATE, DIGEST, MAIN, SEED, document, filled, sparse};
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::restart::{Start, started_again};

/// The `/`-joined path of each member `filled` sets, with its value as `json.dumps` writes it.
#[rustfmt::skip]
const SET: [(&str, &str); 6] = [
    ("platforms/x86_64-nitro-ebs/supported", "true"),
    ("qualification/offered_rate", "2000"),
    ("qualification/build_environment", r#"{"CARGO_PROFILE_DEV_OPT_LEVEL": "3"}"#),
    ("qualification/protocol", r#"{"null_blocks": 2, "blocks": 2, "repeats": 1, "requests": 25000, "max_lag_us": 1000, "position_hits": 1000, "max_non_hits": 100, "band_coverage": 0.5, "tolerance_ms": {"p90": 0.05, "p99": 0.2}}"#),
    ("qualification/recovery/n_max", "268435456"),
    ("qualification/preservation/qualified", "true"),
];

fn at<'a>(value: &'a mut Value, path: &str) -> &'a mut Value {
    path.split('/').fold(value, |value, key| match value {
        Value::Object(object) => object
            .get_mut(key)
            .unwrap_or_else(|| panic!("{path} stands")),
        other => panic!("{path} reads an object, not {other:?}"),
    })
}

/// `filled` sets each recorded member to its recorded value in place, removes `blocked` from each
/// workload, and leaves every other member of the committed manifest as it stands.
#[test]
fn the_support_holds_the_self_tests_values() {
    let found = filled();
    let mut expected = document();
    for (path, value) in SET {
        *at(&mut expected, path) = json::parse(value).expect("a recorded value is JSON");
    }
    let Value::Object(workloads) = at(&mut expected, "qualification/workloads") else {
        panic!("the workloads are an object");
    };
    let names: Vec<String> = workloads
        .iter()
        .map(|(name, _)| name.to_str().expect("a name is UTF-8").to_owned())
        .collect();
    for name in names {
        let Some(Value::Object(workload)) = workloads.get_mut(&name) else {
            panic!("workload {name} is an object");
        };
        workload
            .remove("blocked")
            .unwrap_or_else(|| panic!("workload {name} is blocked"));
    }
    assert_eq!(found, expected);
    for (path, value) in SET {
        let mut found = found.clone();
        assert_eq!(json::line(at(&mut found, path)), value, "{path}");
    }
    let hashed = hexdigest(format!("{DIGEST}/{MAIN}/{CANDIDATE}").as_bytes());
    assert_eq!(
        SEED,
        u64::from_str_radix(&hashed[..16], 16).expect("hex digits")
    );
    assert_eq!(CAMPAIGN, format!("hit-gate-{SEED:016x}"));
}

const SPARSE_CHILD: &str = "KESTRIKE_TOOLS_HIT_GATE_SPARSE_CHILD";
const SPARSE_CASE: &str =
    "sparse_fails_its_case_where_the_soft_file_size_limit_is_below_the_length";

/// The soft file-size limit is process-wide, so the case runs again in a child that `/bin/sh`
/// starts after `ulimit -S -f 8`, which bounds a file at 4096 or 8192 bytes by the shell's block.
/// There `sparse` gives a file 512 bytes and panics for a megabyte before it extends the second
/// file: the child's case fails with exit code 101, where SIGXFSZ would end the child by a signal.
#[test]
fn sparse_fails_its_case_where_the_soft_file_size_limit_is_below_the_length() {
    if started_again(SPARSE_CHILD).is_some() {
        sparse(&File::create_new("under").expect("the file is made"), 512);
        sparse(
            &File::create_new("past").expect("the file is made"),
            1 << 20,
        );
        return;
    }
    let scratch = Scratch::new("sparse-limit");
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg("ulimit -S -f 8 && exec \"$0\" --exact --test-threads=1 \"$1\"")
        .arg(std::env::current_exe().expect("the test executable resolves"))
        .arg(format!("hit_gate::test_support::tests::{SPARSE_CASE}"))
        .current_dir(&scratch.0)
        .stdin(Stdio::null());
    let start = Start::of(&mut command, SPARSE_CHILD);
    let output = command.output().expect("the child runs");
    let shown = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(output.status.code(), Some(101), "{shown}");
    assert!(
        shown.contains("soft file-size limit (RLIMIT_FSIZE) admits a file of 1048576 bytes"),
        "{shown}"
    );
    start.expect_taken();
    let length = |name: &str| fs::metadata(scratch.0.join(name)).map(|status| status.len());
    assert_eq!(length("under").expect("the first file stands"), 512);
    assert_eq!(length("past").expect("the second file stands"), 0);
}

#[cfg(target_os = "linux")]
#[test]
fn the_sparse_child_case_runs_only_with_the_token_of_its_start() {
    crate::restart::runs_its_own_rows(module_path!(), SPARSE_CASE, SPARSE_CHILD, &[], 1);
}
