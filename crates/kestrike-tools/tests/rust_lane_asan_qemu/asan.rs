use std::ffi::OsString;
use std::fmt::Write;
use std::os::unix::fs::PermissionsExt;

use kestrike_tools::{python::hexdigest, qualified_envelope};

use super::fixture::{Fixture, refusal_codes, replaced, success};
use super::*;
use crate::pre_push_checks::push::Run;
use crate::restart::executable;
use crate::rust_lane::suite::body;

const SPDK: &str = "     Running unittests src/lib.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/spdk_sys-b25a6d8b23b3044e)";
const CACHE: &str = "     Running unittests src/lib.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/kestrike-9182b89a273caa7d)";
const NET: &str = "     Running src/net_unit.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/net_unit-64f1c9a2e07b35d8)";
const FAILOVER: &str = "     Running src/failover_unit.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/failover_unit-3c5d7e9f1a2b4c6d)";
const STORAGE: &str = "     Running src/storage_unit.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/storage_unit-5e7f9a1b3c5d7e9f)";
const CELL: &str = "     Running src/cell_unit.rs (/tmp/asan/x86_64-unknown-linux-gnu/debug/deps/cell_unit-7a9b1c3d5e7f9a1b)";
const CONTROL: &str = "shim_tests::a_one_byte_header_read_is_reported_at_the_shim_frame";
const GOLDEN: &str = "shim_tests::the_golden_header_checksums_to_its_published_value";
const FLAGS: &str = "-Zsanitizer=address -Cforce-frame-pointers=yes";
const OPTIONS: &str = "detect_leaks=0:allocator_may_return_null=1";
const ARCHIVE: &[u8] = b"!<arch>\n";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Pass,
    Unsanitized,
    MissingRuntime,
    UnusableSymbolizer,
    Uninstrumented,
    RefusedEnvelope,
    ReplacedRows,
    UnmeasuredThirdBuild,
    UnmeasuredFourthBuild,
    UnmeasuredFifthBuild,
    MissingControl,
    CutRun,
    FailedControl,
}

fn symbolizer(fx: &Fixture, usable: bool) {
    let version = if usable {
        "printf 'LLVM (http://llvm.org/):\\n  LLVM version 22.1.8\\n'; exit 0"
    } else {
        "echo 'stub: unusable' >&2; exit 1"
    };
    let stub =
        format!("#!/usr/bin/env bash\n[ \"$*\" != --version ] || {{ {version}; }}\nexit 1\n");
    executable(&fx.lane.bin().join("llvm-symbolizer"), &stub);
}

fn witness(required: &Value, target: &str) -> Vec<String> {
    strings(member(member(required, target), "modules"))
        .into_iter()
        .map(|module| format!("{module}::a_sanitized_witness"))
        .collect()
}

fn suite(fx: &Fixture, case: Case) {
    let inventory = parsed(&file(top().join(INVENTORY)));
    let registry = parsed(&file(top().join("scripts/test-registry.json")));
    let required = member(member(&inventory, "asan"), "required");
    let mut spdk = if case == Case::MissingControl {
        vec![GOLDEN]
    } else {
        strings(member(member(required, "spdk_sys"), "tests"))
    };
    spdk.push("registry_tests::a_registry_probe");
    let cache = witness(required, "kestrike");
    let mut cache_cases: Vec<_> = cache.iter().map(String::as_str).collect();
    cache_cases.extend(strings(member(member(required, "kestrike"), "tests")));
    let net = witness(required, "net_unit");
    let failover = witness(required, "failover_unit");
    let storage = witness(required, "storage_unit");
    let cell = witness(required, "cell_unit");
    let configs = ["ordinary", "asan"];
    let sections = [
        (SPDK, spdk, vec![]),
        (CACHE, cache_cases, ignored(&registry, "kestrike", &configs)),
        (
            NET,
            net.iter().map(String::as_str).collect(),
            ignored(&registry, "net_unit", &configs),
        ),
        (
            FAILOVER,
            failover.iter().map(String::as_str).collect(),
            ignored(&registry, "failover_unit", &configs),
        ),
        (
            STORAGE,
            storage.iter().map(String::as_str).collect(),
            ignored(&registry, "storage_unit", &configs),
        ),
        (
            CELL,
            cell.iter().map(String::as_str).collect(),
            ignored(&registry, "cell_unit", &configs),
        ),
    ];
    let all: Vec<_> = sections
        .iter()
        .map(|(header, names, skipped)| {
            (
                *header,
                names.iter().chain(skipped).copied().collect::<Vec<_>>(),
            )
        })
        .collect();
    let all: Vec<_> = all
        .iter()
        .map(|(header, names)| (*header, names.as_slice()))
        .collect();
    let ignores: Vec<_> = sections
        .iter()
        .map(|(header, _, skipped)| (*header, skipped.as_slice()))
        .collect();
    fx.write("stub-list.txt", listing(&all));
    fx.write("stub-ignored.txt", listing(&ignores));
    let mut run = String::new();
    for (header, names, skipped) in &sections {
        writeln!(
            run,
            "{header}\n\nrunning {} tests",
            names.len().checked_add(skipped.len()).unwrap()
        )
        .unwrap();
        let mut failures = 0;
        for name in names {
            let failed = case == Case::FailedControl && *name == CONTROL;
            failures += usize::from(failed);
            writeln!(
                run,
                "test {name} ... {}",
                if failed { "FAILED" } else { "ok" }
            )
            .unwrap();
        }
        for name in skipped {
            writeln!(run, "test {name} ... ignored, needs hardware").unwrap();
        }
        writeln!(run, "\ntest result: {}. {} passed; {failures} failed; {} ignored; 0 measured; 0 filtered out; finished in 0.53s",
            if failures == 0 { "ok" } else { "FAILED" }, names.len().checked_sub(failures).unwrap(), skipped.len()).unwrap();
    }
    fx.write("stub-run.txt", run);
}

fn run(fx: &Fixture, case: Case) -> (Run, Value) {
    let env = setup(fx, case);
    attempt(fx, &env, case == Case::Pass)
}

fn setup(fx: &Fixture, case: Case) -> [(&'static str, OsString); 9] {
    let sanitized = case != Case::Unsanitized;
    fx.native(sanitized, sanitized && case != Case::Uninstrumented);
    if case != Case::MissingRuntime {
        fx.write(&fx.runtime(), ARCHIVE);
    }
    if case == Case::RefusedEnvelope {
        std::fs::set_permissions(
            fx.lane.path(&fx.runtime()),
            std::fs::Permissions::from_mode(0o000),
        )
        .unwrap();
    }
    let unmeasured = match case {
        Case::UnmeasuredThirdBuild => Some("build_failover_seconds"),
        Case::UnmeasuredFourthBuild => Some("build_storage_seconds"),
        Case::UnmeasuredFifthBuild => Some("build_cell_seconds"),
        _ => None,
    };
    if let Some(figure) = unmeasured {
        let measurement = "top/verification/asan/measurement.json";
        let Value::Object(mut record) = parsed(&fx.lane.read(measurement)) else {
            panic!("the ASan measurement is an object");
        };
        assert!(record.remove(figure).is_some());
        let (parent, name) = fx
            .lane
            .tree()
            .parent(Path::new(measurement), false)
            .unwrap();
        parent
            .replace(&name, json::line(&Value::Object(record)).as_bytes())
            .unwrap();
    }
    suite(fx, case);
    symbolizer(fx, case != Case::UnusableSymbolizer);
    if case == Case::ReplacedRows {
        let other = format!("{}Archive: {}  libother.a\n", fx.rows(), "0".repeat(64));
        fx.replace_rows_before("qualified-envelope asan", &other);
    }
    let code = match case {
        Case::CutRun => "143",
        Case::FailedControl => "101",
        _ => "0",
    };
    [
        ("STUB_LIST", fx.lane.path("stub-list.txt").into()),
        ("STUB_IGNORED", fx.lane.path("stub-ignored.txt").into()),
        ("STUB_RUN", fx.lane.path("stub-run.txt").into()),
        ("STUB_RUN_EXIT", code.into()),
        ("STUB_ENV", fx.lane.path("cargo-calls.txt").into()),
        ("STUB_ENV_DUMP", fx.lane.path("cargo-env.txt").into()),
        ("STUB_SYSROOT", fx.lane.path("sysroot").into()),
        ("GITHUB_RUN_ATTEMPT", "3".into()),
        ("GITHUB_RUN_ID", "70".into()),
    ]
}

fn attempt(fx: &Fixture, env: &[(&'static str, OsString)], credited: bool) -> (Run, Value) {
    let mut command = fx.command(&["asan"]);
    // The workspace lane exports both profile values to this test's process. The command removes
    // the inherited pair, so the values the stand-in Cargo dumps are the lane's own export.
    command
        .env_remove("CARGO_PROFILE_DEV_OPT_LEVEL")
        .env_remove("CARGO_PROFILE_DEV_DEBUG")
        .envs(env.iter().cloned());
    let lane = fx.lane.run_within(command, TWO_MINUTES);
    let credit = fx.credit("asan", i32::from(!credited), env);
    (lane, credit)
}

#[test]
fn the_asan_lane_credits_the_qualified_domain_from_its_envelope_and_controls() {
    let fx = Fixture::new();
    let (lane, credit) = run(&fx, Case::Pass);
    success(&lane);
    refusal_codes(&credit, &[], "ASan pass");
    // The credit lists the lane's records in the catalog's order; the lane's two ids are compared
    // in the order of their bytes.
    let mut credited = strings(member(&credit, "obligations"));
    credited.sort_unstable();
    assert_eq!(
        credited,
        [
            "dpdk-chain-judges-refuse-changed-custody",
            "mc-log-capture-lifetime"
        ]
    );
    let receipt = parsed(&fx.lane.read("evidence/receipt.json"));
    let envelope = member(&receipt, "qualified");
    assert_eq!(
        ["domain", "attempt", "run", "sanitizer", "target"].map(|name| string(envelope, name)),
        ["asan", "3", "70", "address", TARGET]
    );
    let install = string(envelope, "install");
    assert_eq!(install, format!("{GENERATED}/installs/{PORTABLE}-asan"));
    let record = file(top().join(install));
    contains(
        &record,
        &format!("Header digest: {}\n", string(envelope, "header_digest")),
    );
    let output = Regex::new("(?m)^Output: ([0-9a-f]{16})$")
        .unwrap()
        .captures(&record)
        .unwrap();
    assert_eq!(
        string(envelope, "generated"),
        format!("{GENERATED}/outputs/{}", &output[1])
    );
    let bindings = file(
        top()
            .join(string(envelope, "generated"))
            .join("bindings.rs"),
    );
    contains(
        &bindings,
        &format!(
            "// Generator digest: {}\n",
            string(envelope, "generator_digest")
        ),
    );
    contains(
        &bindings,
        &format!("// {}\n", string(envelope, "generator")),
    );
    assert!(
        Regex::new("^(GCC|clang)")
            .unwrap()
            .is_match(string(member(envelope, "native"), "compilers"))
    );
    assert_eq!(
        [
            string(member(envelope, "native"), "archives_sha256"),
            string(member(&receipt, "inputs"), "native-archive-rows.txt"),
        ],
        [fx.rows_digest(), fx.rows_digest()]
    );
    assert_eq!(
        string(member(envelope, "native"), "archives"),
        fx.archives_digest()
    );
    assert!(
        matches!(&credit, Value::Object(credit) if credit.get("unprotected").is_none()),
        "{credit:?}"
    );
    let runtime = member(envelope, "runtime");
    assert_eq!(string(runtime, "sha256"), hexdigest(ARCHIVE));
    assert_eq!(
        [string(runtime, "rustc"), string(runtime, "llvm")],
        ["rustc nightly-2026-07-27 (stub)", "22.1.8"]
    );
    let deadlines = member(envelope, "deadlines");
    assert_eq!(
        [
            number(deadlines, "build_minutes"),
            number(deadlines, "run_minutes")
        ],
        [83, 531]
    );
    let inventory = parsed(&file(top().join(INVENTORY)));
    let required = member(member(&inventory, "asan"), "required");
    let count = array(member(member(required, "kestrike"), "tests")).len();
    let native = count.checked_add(1).unwrap();
    let targets = member(member(&receipt, "bounds"), "targets");
    for (target, expected) in [
        (
            "kestrike",
            format!("{{\"bind\":1,\"index\":1,\"native\":{native}}}"),
        ),
        ("net_unit", "{\"net\":1}".into()),
        ("failover_unit", "{\"failover\":1,\"host\":1}".into()),
        ("storage_unit", "{\"storage\":1}".into()),
        (
            "cell_unit",
            "{\"storage::device::spdk::hardware_tests::batch\":1,\
             \"storage::device::spdk::hardware_tests::cell\":1,\
             \"storage::device::spdk::hardware_tests::gated\":1}"
                .into(),
        ),
    ] {
        assert_eq!(
            member(
                member(member(targets, target), "witnesses"),
                "executed_modules"
            ),
            &parsed(&expected)
        );
    }
    assert_eq!(string(&receipt, "completion"), "completed");
    assert_eq!(string(member(&receipt, "selection"), "cfg"), "asan");
    assert_eq!(
        number(&receipt, "executions"),
        count.checked_add(13).unwrap()
    );
    member(member(&receipt, "inputs"), "qualified.json");
    assert_commands_and_summary(&fx, &lane, targets, count);
}

fn assert_commands_and_summary(fx: &Fixture, lane: &Run, targets: &Value, count: usize) {
    let calls = fx.lane.read("cargo-calls.txt");
    let sanitized = "+nightly-2026-07-27 test --locked -Zbuild-std --target x86_64-unknown-linux-gnu -p spdk-sys -p kestrike";
    let units = "--lib --test net_unit --test failover_unit --test storage_unit --test cell_unit";
    let test_calls: Vec<_> = calls
        .lines()
        .filter(|call| call.contains(" test --locked -Zbuild-std "))
        .map(|call| call.strip_prefix("encoded unset ").unwrap_or(call))
        .collect();
    assert_eq!(
        test_calls,
        [
            format!("{sanitized} --jobs 2 --lib --no-run"),
            format!("{sanitized} --jobs 2 --test net_unit --no-run"),
            format!("{sanitized} --jobs 2 --test failover_unit --no-run"),
            format!("{sanitized} --jobs 2 --test storage_unit --no-run"),
            format!("{sanitized} --jobs 2 --test cell_unit --no-run"),
            format!("{sanitized} {units} -- --list"),
            format!("{sanitized} {units} -- --list --ignored"),
            format!("{sanitized} {units} --no-fail-fast"),
        ],
        "{calls}"
    );
    assert!(
        calls.lines().all(|call| call.starts_with("encoded unset ")),
        "{calls}"
    );
    let deadlines = Regex::new(r"(?m)^(build\S*) took \d+ s of its (\d+m) deadline$").unwrap();
    assert_eq!(
        deadlines
            .captures_iter(&lane.stdout)
            .map(|found| found.extract::<2>().1)
            .collect::<Vec<_>>(),
        [
            ["build", "83m"],
            ["build-net", "83m"],
            ["build-failover", "65m"],
            ["build-storage", "50m"],
            ["build-cell", "54m"]
        ],
        "{}",
        lane.stdout
    );
    let dump = fx.lane.read("cargo-env.txt");
    for (name, expected) in [
        ("RUSTFLAGS", FLAGS),
        ("ASAN_OPTIONS", OPTIONS),
        ("RUST_MIN_STACK", "16777216"),
        ("CARGO_PROFILE_DEV_OPT_LEVEL", "1"),
        ("CARGO_PROFILE_DEV_DEBUG", "line-tables-only"),
    ] {
        let actual = dump
            .lines()
            .filter_map(|line| line.split_once('='))
            .find(|(key, _)| *key == name);
        assert_eq!(actual, Some((name, expected)));
    }
    let pins = fx.lane.read("evidence/pins.txt");
    contains(
        &pins,
        &format!("RUSTFLAGS={FLAGS}; ASAN_OPTIONS={OPTIONS}\n"),
    );
    contains(
        &pins,
        &format!(
            "- llvm-symbolizer {}; LLVM (http://llvm.org/): LLVM version 22.1.8\n",
            fx.lane.path("bin/llvm-symbolizer").display()
        ),
    );
    let replay = fx.lane.read("evidence/replay.txt");
    contains(
        &replay,
        "RUST_MIN_STACK=16777216 CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only SPDK_PKG_CONFIG_PATH=",
    );
    contains(
        &replay,
        &format!("ASAN_OPTIONS={OPTIONS} cargo +nightly-2026-07-27 test --locked -Zbuild-std"),
    );
    let summary = fx.summarized("asan");
    for line in [
        "### Address-sanitized library tests: selection credited".to_owned(),
        format!(
            "- kestrike: {} executed, {} ignored",
            count.checked_add(3).unwrap(),
            number(member(targets, "kestrike"), "observed_ignored")
        ),
        format!(
            "attributed per module: bind 1, index 1, native {}",
            count.checked_add(1).unwrap()
        ),
        format!(
            "- net_unit: 1 executed, {} ignored",
            number(member(targets, "net_unit"), "observed_ignored")
        ),
        "attributed per module: net 1".to_owned(),
        format!(
            "- failover_unit: 2 executed, {} ignored",
            number(member(targets, "failover_unit"), "observed_ignored")
        ),
        "attributed per module: failover 1, host 1".to_owned(),
        format!(
            "- storage_unit: 1 executed, {} ignored",
            number(member(targets, "storage_unit"), "observed_ignored")
        ),
        "attributed per module: storage 1".to_owned(),
        format!(
            "- cell_unit: 3 executed, {} ignored",
            number(member(targets, "cell_unit"), "observed_ignored")
        ),
        "attributed per module: storage::device::spdk::hardware_tests::batch 1, \
         storage::device::spdk::hardware_tests::cell 1, \
         storage::device::spdk::hardware_tests::gated 1"
            .to_owned(),
        format!("- spdk_sys: 3 executed, 0 ignored; controls \u{60}{CONTROL}\u{60}"),
        format!("- attempt 3; target {TARGET}; sanitizer address"),
        "- leak detection off".to_owned(),
    ] {
        contains(&summary, &line);
    }
}

#[test]
fn the_asan_lane_on_an_aarch64_host_builds_for_it_with_lse_and_its_own_install_record() {
    let fx = Fixture::on("aarch64");
    let (lane, credit) = run(&fx, Case::Pass);
    success(&lane);
    refusal_codes(&credit, &[], "ASan pass on aarch64");
    let flags = format!("{FLAGS} -Ctarget-feature=+lse");
    let receipt = parsed(&fx.lane.read("evidence/receipt.json"));
    let envelope = member(&receipt, "qualified");
    assert_eq!(
        ["target", "install", "rustflags"].map(|name| string(envelope, name)),
        [
            "aarch64-unknown-linux-gnu",
            &format!("{GENERATED}/installs/{BUILT}-asan"),
            &flags
        ]
    );
    let calls = fx.lane.read("cargo-calls.txt");
    let targets: Vec<_> = calls
        .lines()
        .filter_map(|call| call.split_once(" --target "))
        .map(|(_, rest)| rest.split(' ').next().unwrap())
        .collect();
    assert_eq!(targets, ["aarch64-unknown-linux-gnu"; 8], "{calls}");
    let dump = fx.lane.read("cargo-env.txt");
    assert!(
        dump.lines()
            .any(|line| line == format!("RUSTFLAGS={flags}")),
        "{dump}"
    );
}

/// A credit reports these refusal codes when the lane stops before the envelope check.
const EARLY: [&str; 5] = [
    "tool-failure",
    "missing-provenance",
    "zero-executions",
    "unqualified",
    "missing-result",
];
/// A credit reports these refusal codes when the lane stops at or after the envelope check and
/// before the run.
const MID: [&str; 4] = [
    "tool-failure",
    "zero-executions",
    "unqualified",
    "missing-result",
];
const REFUSED_ENVELOPE: &str = "the qualified envelope was refused";

fn root() -> bool {
    // SAFETY: `geteuid` takes no argument and always succeeds.
    unsafe { libc::geteuid() == 0 }
}

fn refuses(case: Case, failure: &str, codes: &[&str]) {
    use Case::*;
    // `RefusedEnvelope` requires a read-permission failure, and root can read the mode-000 runtime
    // archive.
    if case == RefusedEnvelope && root() {
        eprintln!(
            "skipped: root reads the runtime archive of mode 000, so the envelope is accepted"
        );
        return;
    }
    let fx = Fixture::new();
    let (lane, credit) = run(&fx, case);
    assert_ne!(lane.code, Some(0), "{failure}: {lane:?}");
    refusal_codes(&credit, codes, failure);
    if case == ReplacedRows {
        let other = fx.lane.read("other-rows.txt");
        contains(
            &lane.stderr,
            &format!(
                "qualified-envelope: the archive rows in {} have the SHA-256 {}, and the run measured {}\n",
                fx.lane.path("evidence/native-archive-rows.txt").display(),
                hexdigest(other.as_bytes()),
                fx.rows_digest()
            ),
        );
    }
    if fx.lane.path("evidence/failure.txt").try_exists().unwrap() {
        contains(&fx.lane.read("evidence/failure.txt"), failure);
    }
    if !matches!(case, MissingControl | CutRun | FailedControl) {
        assert!(
            !fx.lane.path("evidence/list.txt").try_exists().unwrap(),
            "the refusal came before any build"
        );
        assert!(
            !std::fs::read_dir(fx.lane.path("evidence"))
                .unwrap()
                .any(|entry| {
                    let name = entry.unwrap().file_name();
                    name.to_str()
                        .is_some_and(|name| name.starts_with("build") && name.ends_with(".txt"))
                }),
            "no build step ran"
        );
    }
    if matches!(
        case,
        RefusedEnvelope
            | ReplacedRows
            | UnmeasuredThirdBuild
            | UnmeasuredFourthBuild
            | UnmeasuredFifthBuild
    ) {
        contains(&fx.lane.read("evidence/failure.txt"), failure);
        assert!(
            !fx.lane
                .path("evidence/qualified.json")
                .try_exists()
                .unwrap()
        );
        assert_eq!(
            member(&parsed(&fx.lane.read("evidence/receipt.json")), "qualified"),
            &Value::Null
        );
    }
}

#[test]
fn the_asan_lane_refuses_an_unsanitized_install_a_missing_runtime_a_refused_envelope_a_missing_control_and_a_cut_run()
 {
    use Case::*;
    for (case, failure, codes) in [
        (Unsanitized, "links no -lasan", EARLY.as_slice()),
        (MissingRuntime, "no address sanitizer runtime", &EARLY),
        (
            UnusableSymbolizer,
            "llvm-symbolizer --version failed",
            &EARLY,
        ),
        (Uninstrumented, "references no __asan_init", &EARLY),
        (RefusedEnvelope, REFUSED_ENVELOPE, &MID),
        (
            UnmeasuredThirdBuild,
            "the sanitized build of failover_unit has no measured deadline",
            &MID,
        ),
        (
            UnmeasuredFourthBuild,
            "the sanitized build of storage_unit has no measured deadline",
            &MID,
        ),
        (
            UnmeasuredFifthBuild,
            "the sanitized build of cell_unit has no measured deadline",
            &MID,
        ),
        (MissingControl, "select-tests listing", &MID),
        (CutRun, "run", &["timeout"]),
        (
            FailedControl,
            "run",
            &[
                "selection-refused",
                "raw-failed",
                "unqualified",
                "missing-result",
            ],
        ),
    ] {
        refuses(case, failure, codes);
    }
}

#[test]
fn the_asan_envelope_is_refused_over_rows_replaced_behind_the_lane_s_measurement() {
    refuses(Case::ReplacedRows, REFUSED_ENVELOPE, &MID);
}

/// The case replaces a row of `native-archive-rows.txt` and the envelope's `archives_sha256`
/// together after the lane ends. The verifier checks the envelope's `archives_sha256` against
/// the lane's `- measured archives_sha256` line in `pins.txt` and refuses the replaced pair.
#[test]
fn the_verifier_refuses_asan_rows_and_an_envelope_replaced_together_behind_the_lane_s_line() {
    let fx = Fixture::new();
    let env = setup(&fx, Case::Pass);
    let (lane, credit) = attempt(&fx, &env, true);
    success(&lane);
    refusal_codes(&credit, &[], "ASan pass");
    let named = fx.rows_digest();
    let line =
        format!("- measured archives_sha256 {named}: the SHA-256 of the install's archive rows\n");
    let pins = fx.lane.read("evidence/pins.txt");
    assert!(pins.ends_with(&line), "{pins}");
    assert_eq!(
        pins.matches("- measured archives_sha256 ").count(),
        1,
        "{pins}"
    );
    let rows = fx.lane.path("evidence/native-archive-rows.txt");
    let measured = fx.lane.read("evidence/native-archive-rows.txt");
    assert_eq!(hexdigest(measured.as_bytes()), named);
    let row = measured
        .lines()
        .find(|row| row.ends_with("  librte_eal.a"))
        .expect("the rows hold the row of librte_eal.a");
    let other = measured.replacen(
        row,
        &format!("Archive: {}  librte_eal.a", "0".repeat(64)),
        1,
    );
    let moved = hexdigest(other.as_bytes());
    assert_ne!(moved, named);
    replaced(&rows, other.as_bytes());
    let envelope = fx.lane.path("evidence/qualified.json");
    let written = fx.lane.read("evidence/qualified.json");
    contains(
        &written,
        &format!("    \"archives_sha256\": \"{named}\",\n"),
    );
    replaced(&envelope, written.replacen(&named, &moved, 1).as_bytes());
    let reasons = |credit: &Value| -> Vec<String> {
        array(member(credit, "refusals"))
            .iter()
            .map(|row| string(row, "reason").to_owned())
            .collect()
    };
    let credit = fx.credit("asan", 1, &env);
    assert_eq!(
        reasons(&credit),
        [format!(
            "the envelope names archives_sha256 {moved}, and the receipt's tool.provenance states another line for the lane's measured archives_sha256"
        )]
    );
    replaced(
        &fx.lane.path("evidence/pins.txt"),
        pins.replacen(&line, "", 1).as_bytes(),
    );
    let credit = fx.credit("asan", 0, &env);
    refusal_codes(&credit, &[], "evidence written before the line");
}

/// The lane must stop if `lane-read measured-rows` refuses the rows file or fails to start. The
/// lane stops before it appends a `- measured archives_sha256` line to `pins.txt` and before it
/// writes its envelope.
#[test]
fn the_asan_lane_ends_where_measured_rows_refuses_the_rows_or_its_start_fails() {
    let fx = Fixture::new();
    let env = setup(&fx, Case::Pass);
    let other = format!("{}Archive: {}  libother.a\n", fx.rows(), "0".repeat(64));
    fx.replace_rows_before("lane-read measured-rows", &other);
    let (lane, _) = attempt(&fx, &env, false);
    assert_eq!(lane.code, Some(1), "{lane:?}");
    assert_eq!(
        fx.lane.read("evidence/failure.txt"),
        format!(
            "the install's archive rows were refused: the archive rows in {} have the SHA-256 {}, and the run measured {}\n",
            fx.lane.path("evidence/native-archive-rows.txt").display(),
            hexdigest(other.as_bytes()),
            fx.rows_digest()
        )
    );
    let unwritten = |fx: &Fixture, case: &str| {
        let pins = fx.lane.read("evidence/pins.txt");
        assert!(
            !pins.contains("- measured archives_sha256 "),
            "{case}: {pins}"
        );
        assert!(
            !fx.lane
                .path("evidence/qualified.json")
                .try_exists()
                .unwrap(),
            "{case}: the lane wrote an envelope"
        );
    };
    unwritten(&fx, "refused rows");
    for code in [126, 127] {
        let fx = Fixture::new();
        let env = setup(&fx, Case::Pass);
        let launcher = fx.root.join("scripts/tool.sh");
        let refusal = format!(
            "[ \"$1 ${{2-}}\" != 'lane-read measured-rows' ] || {{ echo 'tool.sh: refused' >&2; exit {code}; }}\nexec "
        );
        replaced(
            &launcher,
            file(&launcher).replacen("exec ", &refusal, 1).as_bytes(),
        );
        let (lane, _) = attempt(&fx, &env, false);
        assert_eq!(lane.code, Some(1), "{code}: {lane:?}");
        assert_eq!(
            fx.lane.read("evidence/failure.txt"),
            format!(
                "lane-read measured-rows ended with status {code} and judged no archive rows of the install\n"
            ),
            "{code}"
        );
        unwritten(&fx, "a failed start");
    }
}

#[test]
fn an_asan_attempt_carries_no_file_of_the_attempt_before_it() {
    let fx = Fixture::new();
    let env = setup(&fx, Case::Pass);
    let (lane, credit) = attempt(&fx, &env, true);
    success(&lane);
    refusal_codes(&credit, &[], "the first attempt");
    std::fs::remove_file(fx.lane.path(&fx.runtime())).expect("the runtime is removed");
    let (lane, credit) = attempt(&fx, &env, false);
    assert_eq!(lane.code, Some(1), "{lane:?}");
    refusal_codes(&credit, &EARLY, "a refused attempt behind a credited one");
    contains(
        &fx.lane.read("evidence/failure.txt"),
        "no address sanitizer runtime",
    );
    assert!(
        !fx.lane
            .path("evidence/qualified.json")
            .try_exists()
            .unwrap(),
        "the refused attempt wrote no envelope"
    );
    assert_eq!(
        member(&parsed(&fx.lane.read("evidence/receipt.json")), "qualified"),
        &Value::Null
    );
    fx.write(&fx.runtime(), ARCHIVE);
    let (lane, credit) = attempt(&fx, &env, true);
    success(&lane);
    refusal_codes(&credit, &[], "a good attempt behind a refused one");
}

#[test]
fn cancelled_asan_step_leaves_no_process() {
    let fx = Fixture::new();
    fx.native(true, true);
    fx.write(&fx.runtime(), ARCHIVE);
    symbolizer(&fx, true);
    let pins = fx.cancel("asan", &[("STUB_SYSROOT", fx.lane.path("sysroot").into())]);
    contains(&pins, &format!("RUSTFLAGS={FLAGS}"));
}

#[test]
fn the_asan_step_budget_holds_the_builds_the_listings_and_the_run() {
    let script = file(top().join(SCRIPT));
    let lane = body(&script, "asan");
    let [build, list, run] = ["BUILD", "LIST", "RUN"].map(|name| minutes(&script, "ASAN", name));
    let builds = Regex::new("\\n  step (\\S+) deadline \"\\$\\{(\\w+)\\}m\" ").unwrap();
    assert_eq!(
        builds
            .captures_iter(lane)
            .map(|m| m.extract::<2>().1)
            .collect::<Vec<_>>(),
        [
            ["build", "ASAN_BUILD_MINUTES"],
            ["build-net", "ASAN_BUILD_MINUTES"],
            ["build-failover", "failover"],
            ["build-storage", "storage"],
            ["build-cell", "cell"],
        ]
    );
    let envelope = lane
        .find("\n  envelope=$(bash scripts/tool.sh qualified-envelope asan ")
        .unwrap();
    let mut measured = Vec::new();
    for (name, step) in [
        ("failover", "build-failover"),
        ("storage", "build-storage"),
        ("cell", "build-cell"),
    ] {
        let read = format!(
            "\n  {name}=$(bash scripts/tool.sh qualified-envelope minutes asan {step}) \\\n    || fail \""
        );
        assert_eq!(
            lane.matches(&read).count(),
            1,
            "the lane reads the minutes of {step} from the measurement, or fails"
        );
        assert!(
            lane.find(&read).unwrap() < envelope,
            "a lane without the figure of {step} stops ahead of its envelope"
        );
        assert_eq!(
            Regex::new(&format!(r"\b{name}="))
                .unwrap()
                .find_iter(lane)
                .count(),
            1
        );
        let mut out = Vec::new();
        let mut err = Vec::new();
        let argv = ["minutes", "asan", step].map(OsString::from);
        let context = qualified_envelope::Run {
            attempt: None,
            id: None,
        };
        assert_eq!(
            qualified_envelope::command(&argv, top(), &context, &mut out, &mut err),
            0,
            "the step's budget stands on no measure of {step}: {}",
            String::from_utf8_lossy(&err)
        );
        measured.push(
            std::str::from_utf8(&out)
                .unwrap()
                .trim()
                .parse::<u64>()
                .unwrap(),
        );
    }
    let [failover, storage, cell] = measured[..] else {
        panic!("three measured deadlines");
    };
    contains(lane, "\n  LIST=(deadline \"${ASAN_LIST_MINUTES}m\" ");
    assert!(
        lane.ends_with("\n  judge \"${ASAN_RUN_MINUTES}m\" --cfg asan"),
        "{lane}"
    );
    assert_eq!(
        Regex::new(r"\bdeadline ").unwrap().find_iter(lane).count(),
        6
    );
    let nested = [build, build, failover, storage, cell, list, list, run];
    let total = nested.into_iter().try_fold(5u64, u64::checked_add).unwrap();
    let jobs = workflow_jobs(&read(WORKFLOW));
    let budgets: Vec<u64> = Regex::new(r"--kill-after=\d+s (\d+)m")
        .unwrap()
        .captures_iter(jobs.get("asan"))
        .map(|m| m[1].parse().unwrap())
        .collect();
    assert!(
        budgets[1] >= total,
        "step budgets {budgets:?}; nested deadlines {nested:?}"
    );
}
