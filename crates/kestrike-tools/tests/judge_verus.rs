#![cfg(target_os = "linux")]
//! The tools binary runs `judge-verus` on a scratch top that holds the smallest Verus tree the
//! reconciliation accepts.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use kestrike_tools::temp_dir::make_temp_dir;

use crate::pre_push_checks::push::{
    VERUS_DECLARATION, VERUS_INVENTORY, VERUS_PACKAGE, VERUS_SOURCE, verus_inventory,
};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = scratch_root()
            .canonicalize()
            .expect("the scratch root resolves");
        Self(make_temp_dir("judge-verus-", &root).expect("the scratch directory is made"))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn placed(top: &Path, files: &[(&str, &str)]) {
    for (name, content) in files {
        let path = top.join(name);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path.parent().expect("a file has a parent"))
            .expect("the parents are made");
        fs::write(path, content).expect("the file is written");
    }
}

fn ran(top: &Path, args: &[&str]) -> Output {
    Command::new(BINARY)
        .arg(top)
        .arg("judge-verus")
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .expect("the binary starts")
}

#[test]
fn a_start_of_the_cut_script_exits_1_with_the_line_that_names_the_tool() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/judge-verus.py");
    if !script.is_file() {
        return;
    }
    let output = Command::new("python3")
        .args(["-I", "-B"])
        .arg(&script)
        .arg("reconcile")
        .stdin(Stdio::null())
        .output()
        .expect("python3 starts");
    assert_eq!(
        shown(&output),
        (
            Some(1),
            String::new(),
            "judge-verus: this file holds functions other judges load; start bash scripts/tool.sh \
             judge-verus\n"
                .to_owned()
        )
    );
}

fn shown(output: &Output) -> (Option<i32>, String, String) {
    let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).expect("the tool writes UTF-8");
    (
        output.status.code(),
        text(&output.stdout),
        text(&output.stderr),
    )
}

/// A matching inventory gives exit 0 and the matching line on standard output; an inventory with a
/// stale digest of the same tree gives exit 2 and the refusal on standard error; and a word outside the
/// accepted `judge-verus` commands gives exit 2, with the usage text followed by an invalid-choice
/// error on standard error.
#[test]
fn the_binary_reconciles_a_matching_tree_and_refuses_a_stale_digest_and_an_unknown_word() {
    let scratch = Scratch::new();
    let top = &scratch.0;
    placed(
        top,
        &[
            ("verification/verus/expected.json", VERUS_DECLARATION),
            (VERUS_INVENTORY, &verus_inventory(b"v\n")),
            (VERUS_PACKAGE, ""),
            (VERUS_SOURCE, "v\n"),
        ],
    );
    assert_eq!(
        shown(&ran(top, &["reconcile"])),
        (
            Some(0),
            "judge-verus: the trust inventory matches its sources\n".to_owned(),
            String::new()
        )
    );
    placed(top, &[(VERUS_SOURCE, "edited\n")]);
    assert_eq!(
        shown(&ran(top, &["reconcile"])),
        (
            Some(2),
            String::new(),
            format!(
                "judge-verus: inventory source {VERUS_SOURCE} changed since its digest was reviewed\n"
            )
        )
    );
    let (code, stdout, stderr) = shown(&ran(top, &["listing"]));
    assert_eq!((code, stdout.as_str()), (Some(2), ""));
    assert!(stderr.starts_with("usage: judge-verus "), "{stderr}");
    assert!(
        stderr.contains("judge-verus: error: argument command: invalid choice: 'listing' "),
        "{stderr}"
    );
}
