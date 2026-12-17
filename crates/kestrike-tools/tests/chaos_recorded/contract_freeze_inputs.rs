//! A changed Cargo input must appear in the freeze findings with its path and commit.

use super::{Scratch, Tree, fs, scratch_root};

/// `FROZEN_INPUTS` lists build-input entries from `frozen_paths` in the order of the fixture's
/// project file.
const FROZEN_INPUTS: [&str; 7] = [
    ".cargo/",
    ".github/workflows/agent-checks.yml",
    "Cargo.lock",
    "Cargo.toml",
    "crates/kestrike-tools/Cargo.toml",
    "crates/kestrike-tools/src/lib.rs",
    "scripts/tool.sh",
];

/// The commit of the fixture that `a_changed_build_input_is_reported_as_the_frozen_script_reports_it`
/// builds.
const FREEZE: &str = "c5d7af5236ba22b3fd1cda701ddb797c6e7753fb";

/// The standard output of `chaos/tools/validate_contract.py` at commit `7592e8ab22ec` for that
/// fixture, recorded under Python 3.9.25 started as `python3 -I -B`; the script wrote no byte to
/// standard error and returned 1.
const RECORDED: &str = "\
ledger: bad-schema: schema must be the integer 1
ledger: bad-schema: system must name the enrolled system
ledger: no-fences: fences must hold at least one row
ledger: no-invariants: invariants must hold at least one row
ledger: no-scenarios: scenarios must hold at least one row
excluded: bad-excluded: excluded is a list of entries, empty when no property was left out
project: no-scope: project.yaml needs at least one entry under scope
project: no-differences: project.yaml needs at least one entry under differs_from_production
project: no-tools: project.yaml needs at least one entry under tools
project: no-telemetry: project.yaml needs at least one entry under telemetry
project: no-budgets: project.yaml needs at least one entry under budgets
project: no-trusted-base: project.yaml needs at least one entry under trusted_base
project: policy-not-frozen: chaos/approval-policy.md must be listed under frozen_paths
.cargo/config: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
.cargo/config.toml: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
.github/workflows/agent-checks.yml: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
Cargo.lock: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
crates/kestrike-tools/src/lib.rs: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
crates/kestrike-tools/src/lib.rs/inner: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
scripts/tool.sh: frozen-path-changed: the file differs from c5d7af5236ba22b3fd1cda701ddb797c6e7753fb
";

#[test]
fn a_changed_build_input_is_reported_as_the_frozen_script_reports_it() {
    use std::ffi::OsString;
    use std::os::unix::fs::{PermissionsExt, symlink};
    let scratch = Tree(Scratch::within(scratch_root(), "chaos-contract-inputs"));
    let root = scratch.0.0.as_path();
    let write = |path: &str, bytes: &[u8]| {
        let at = root.join(path);
        fs::create_dir_all(at.parent().expect("a file has a directory")).expect("directories");
        fs::write(&at, bytes).unwrap_or_else(|error| panic!("{path}: {error}"));
        fs::set_permissions(&at, fs::Permissions::from_mode(0o644))
            .unwrap_or_else(|error| panic!("{path}: {error}"));
    };
    let project = fs::read_to_string(super::super::support::top().join("chaos/project.yaml"))
        .expect("the project file");
    let frozen = kestrike_tools::chaos_contract::yaml_list(&project.into(), "frozen_paths", None);
    let mut project = String::from("frozen_paths:\n");
    for entry in FROZEN_INPUTS {
        assert!(
            frozen.iter().any(|listed| listed.to_str() == Some(entry)),
            "{entry}: chaos/project.yaml freezes each entry of the fixture"
        );
        let path = if entry == ".cargo/" {
            ".cargo/config.toml"
        } else {
            entry
        };
        write(path, format!("{path}\n").as_bytes());
        project.push_str(&format!("  - {entry}\n"));
    }
    project.push_str("  - chaos/project.yaml\n");
    write("chaos/ledger.json", b"{}\n");
    write("chaos/project.yaml", project.as_bytes());
    let git = |words: &[&str]| {
        let output = std::process::Command::new("git")
            .args(words)
            .current_dir(root)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_AUTHOR_NAME", "fixture")
            .env("GIT_AUTHOR_EMAIL", "fixture@example.invalid")
            .env("GIT_COMMITTER_NAME", "fixture")
            .env("GIT_COMMITTER_EMAIL", "fixture@example.invalid")
            .env("GIT_AUTHOR_DATE", "2026-12-09T00:00:00+00:00")
            .env("GIT_COMMITTER_DATE", "2026-12-09T00:00:00+00:00")
            .output()
            .unwrap_or_else(|error| panic!("git {words:?}: {error}"));
        assert!(
            output.status.success(),
            "git {words:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).expect("git writes UTF-8")
    };
    git(&[
        "init",
        "-q",
        "-b",
        "main",
        "--object-format=sha1",
        "--template=",
    ]);
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "freeze"]);
    assert_eq!(
        git(&["rev-parse", "HEAD"]).trim_end(),
        FREEZE,
        "the fixture's commit is the one the frozen script read"
    );

    fs::remove_file(root.join(".cargo/config.toml")).expect("the configuration leaves");
    symlink("../Cargo.toml", root.join(".cargo/config.toml")).expect("a link");
    write(".cargo/config", b"legacy\n");
    write(".github/workflows/agent-checks.yml", b"another pin\n");
    fs::remove_file(root.join("Cargo.lock")).expect("the lock file leaves");
    fs::set_permissions(
        root.join("scripts/tool.sh"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("the launcher's mode changes");
    let library = "crates/kestrike-tools/src/lib.rs";
    fs::remove_file(root.join(library)).expect("the crate's root leaves");
    write(&format!("{library}/inner"), b"inner\n");

    let args: Vec<OsString> = vec![
        root.join("chaos/ledger.json").into(),
        "--root".into(),
        root.into(),
        "--project".into(),
        root.join("chaos/project.yaml").into(),
        "--freeze-commit".into(),
        FREEZE.into(),
    ];
    let environ = vec![(OsString::from("PATH"), OsString::from("/usr/bin:/bin"))];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = kestrike_tools::chaos_contract::entry::run(
        "chaos-validate-contract",
        &args,
        &environ,
        &mut out,
        &mut err,
    );
    assert_eq!(
        (
            String::from_utf8_lossy(&out).as_ref(),
            String::from_utf8_lossy(&err).as_ref(),
            code
        ),
        (RECORDED, "", 1)
    );
}
