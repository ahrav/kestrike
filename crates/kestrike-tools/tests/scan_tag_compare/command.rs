//! The command-level replay starts the launcher, `bash <root>/scripts/tool.sh scan-tag-compare <words>`,
//! on a passing and a refusing case of each subcommand that `COMMANDS` names, from the record that
//! `replay` reads, and checks its standard output, standard error, exit code and written files as
//! `replay` checks the binary's. Each case's top holds a copy of `scripts/tool.sh` under `root/`, beside
//! `.github/workflows/agent-checks.yml`, `Cargo.lock` and a source file, as `tests/launcher.rs` lays out
//! the launcher's tree. A stand-in `rustup` under `home/launcher/bin`, first on `PATH`, names the pinned
//! toolchain and the path to the stand-in `cargo`. The stand-in `rustc` shares `cargo`'s directory. The
//! case places the built binary at the path the launcher starts,
//! `root/target/tools/<host>/debug/kestrike-tools`, and the stand-in `cargo` exits at once with status 0.

use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::Path;

use kestrike_tools::json::{Object, Value};

use super::replay::{BINARY, list, mismatches, outputs, ran, staged, text};

const HOST: &str = "stand-in-host";

/// Each subcommand with the names of its passing and its refusing recorded case.
const COMMANDS: [(&str, &str, &str); 5] = [
    ("limits", "limits", "limits-extra"),
    ("select", "select", "select-none"),
    (
        "identity",
        "identity",
        "identity-without-CARGO_PROFILE_RELEASE_LTO",
    ),
    ("scan", "scan-aarch64-credited", "scan-machine-40"),
    ("judge", "judge-aarch64-head", "callers-101"),
];

fn placed(path: &Path, contents: &str, mode: u32) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path.parent().expect("a parent"))
        .expect("the directory is made");
    fs::write(path, contents).expect("the file is written");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode is set");
}

/// `launcher` lays the launcher's tree and its stand-ins into the case's top and places the built
/// binary where the launcher starts it.
fn launcher(top: &Path) {
    let root = top.join("root");
    let stand_ins = top.join("home/launcher");
    let at = stand_ins.to_str().expect("a UTF-8 path");
    let tool =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/tool.sh"))
            .expect("the launcher is read");
    placed(&root.join("scripts/tool.sh"), &tool, 0o600);
    placed(
        &root.join(".github/workflows/agent-checks.yml"),
        "name: checks\nenv:\n  STABLE: \"1.99.0\"\njobs:\n  run: rustup toolchain install \"$STABLE\"\n",
        0o600,
    );
    placed(&root.join("Cargo.lock"), "# the lock file\n", 0o600);
    placed(
        &root.join("crates/kestrike-tools/src/main.rs"),
        "fn main() {}\n",
        0o600,
    );
    placed(
        &stand_ins.join("bin/rustup"),
        &format!(
            "#!/bin/sh\ncase \"$1 $2\" in\n'show ') printf 'Default host: {HOST}\\nrustup home:  {at}\\n' ;;\n\
             'toolchain list') printf '1.99.0-{HOST} (default)\\n' ;;\n\
             'which --toolchain') printf '%s\\n' '{at}/toolchain/bin/cargo' ;;\n*) exit 3 ;;\nesac\n"
        ),
        0o700,
    );
    placed(
        &stand_ins.join("toolchain/bin/cargo"),
        "#!/bin/sh\nexit 0\n",
        0o700,
    );
    placed(
        &stand_ins.join("toolchain/bin/rustc"),
        "#!/bin/sh\necho 'rustc 1.99.0 (stand-in)'\n",
        0o700,
    );
    let binary = root.join(format!("target/tools/{HOST}/debug/kestrike-tools"));
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(binary.parent().expect("a parent"))
        .expect("the build directory is made");
    fs::hard_link(BINARY, &binary)
        .or_else(|_| fs::copy(BINARY, &binary).map(drop))
        .expect("the binary is placed");
}

fn named<'a>(document: &'a Object, name: &str) -> &'a Object {
    list(document, "cases")
        .iter()
        .find_map(|case| match case {
            Value::Object(case) if text(case, "name") == name => Some(case),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the record holds the case {name}"))
}

#[test]
fn the_launcher_replays_a_passing_and_a_refusing_case_of_each_subcommand() {
    let document = super::replay::document();
    let root = super::replay::replay_root();
    let mut failed = Vec::new();
    for (subcommand, passing, refusing) in COMMANDS {
        let (passed, refused) = (named(document, passing), named(document, refusing));
        assert_eq!(
            (text(passed, "exit"), text(refused, "exit") == "0"),
            ("0", false),
            "{subcommand}: the passing case exits 0 and the refusing case does not"
        );
        for case in [passed, refused] {
            assert_eq!(
                list(case, "args").first(),
                Some(&Value::String(subcommand.into()))
            );
            let mut launched = case.clone();
            let mut env = super::replay::object(case, "env").clone();
            env.insert(
                "PATH",
                Value::String("{top}/home/launcher/bin:/usr/bin:/bin".into()),
            );
            launched.insert("env", Value::Object(env));
            let top = staged(&root, &launched);
            launcher(&top.0);
            let leading = [
                top.0.join("root/scripts/tool.sh").into_os_string(),
                OsString::from("scan-tag-compare"),
            ];
            let run = ran("/bin/bash", &leading, &launched, &top.0);
            let (written, _) = outputs(&launched, &top.0);
            let found = mismatches(case, &run, &written);
            if !found.is_empty() {
                failed.push(format!("{}: {}", text(case, "name"), found.join("; ")));
            }
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
