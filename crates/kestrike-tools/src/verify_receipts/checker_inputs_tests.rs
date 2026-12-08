//! Each case plants a top level with the declarations and directories a job's inputs are read
//! from, and an executable script in the tools binary's place. The script writes the words it
//! received beside itself and prints the case's document.

use std::fs;
use std::io::Write;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::checker::{Checker, checker_declaration, checker_inputs, kani_declaration};
use super::starts::{Limit, Starts};
use crate::json;
use crate::paths::tests::Scratch;

const BRIEF: Limit = Limit::new(NonZeroU32::new(5).unwrap(), 1 << 16);

const JUDGE: &str = "#!/bin/sh\nprintf '[%s]' \"$@\" > \"$0.words\"\ncat \"$0.printed\"\n";

/// `executable` writes `text` through a child process, so the test process holds no descriptor
/// open for writing on a file that a parallel case's child could inherit while this case starts
/// it.
fn executable(path: &Path, text: &str) {
    let mut writer = Command::new("/bin/sh")
        .args(["-c", r#"cat > "$1" && chmod 755 "$1""#, "sh"])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .expect("the writer starts");
    let mut input = writer.stdin.take().expect("a pipe");
    input.write_all(text.as_bytes()).expect("the text is sent");
    drop(input);
    assert!(writer.wait().expect("the writer is reaped").success());
}

struct Checkout {
    scratch: Scratch,
    starts: Starts,
}

impl Checkout {
    fn new(name: &str, printed: &str) -> Self {
        let scratch = Scratch::new(name);
        let image = scratch.0.join("tools");
        executable(&image, JUDGE);
        fs::write(scratch.0.join("tools.printed"), printed).expect("the document");
        fs::create_dir(scratch.0.join("top")).expect("the top level");
        let starts = Starts::of(&image, &scratch.0.join("top"));
        Self { scratch, starts }
    }

    fn top(&self) -> PathBuf {
        self.scratch.0.join("top")
    }

    fn file(&self, below: &str, text: &str) {
        let path = self.top().join(below);
        fs::create_dir_all(path.parent().expect("a file below the top")).expect("its directory");
        fs::write(path, text).expect("the file is written");
    }

    /// `inputs` strips the checkout's top-level prefix from matching paths and displays other
    /// paths unchanged.
    fn inputs(&self, job: &str) -> Result<Vec<String>, String> {
        let checker = Checker::of(job).expect("a checker job");
        let inputs =
            checker_inputs(&self.starts, BRIEF, checker).map_err(|fault| fault.to_string())?;
        let shown = |path: &PathBuf| {
            let below = path.strip_prefix(self.top()).unwrap_or(path);
            below.display().to_string()
        };
        Ok(inputs.iter().map(shown).collect())
    }

    /// `started` returns the bracketed tool name and arguments after the first `[--]`. It
    /// returns an empty string if `tools.words` is unreadable or lacks `[--]`.
    fn started(&self) -> String {
        let words = fs::read_to_string(self.scratch.0.join("tools.words")).unwrap_or_default();
        words
            .split_once("[--]")
            .map_or(String::new(), |(_, tool)| tool.to_owned())
    }
}

#[test]
fn a_declaration_with_tests_binds_its_litmus_tests_in_sorted_order_with_no_start() {
    let checkout = Checkout::new("inputs-rc11", "");
    checkout.file(
        "verification/rc11/expected.json",
        r#"{"tests": {"b-late": "Never", "a-early": "Sometimes"}}"#,
    );
    assert_eq!(
        checkout.inputs("rc11"),
        Ok(vec![
            "verification/rc11/expected.json".to_owned(),
            "verification/rc11/litmus/a-early.litmus".to_owned(),
            "verification/rc11/litmus/b-late.litmus".to_owned(),
        ])
    );
    assert_eq!(checkout.started(), "");
}

fn owned(paths: &[&str]) -> Result<Vec<String>, String> {
    Ok(paths.iter().map(|path| (*path).to_owned()).collect())
}

#[test]
fn a_tag_comparison_lane_binds_its_declaration_and_the_two_scan_scripts_with_no_start() {
    let checkout = Checkout::new("inputs-tags", "");
    for job in ["tag-compare-x86-64", "tag-compare-aarch64"] {
        assert_eq!(
            checkout.inputs(job),
            owned(&[
                "verification/tag-compare/expected.json",
                "scripts/scan-tag-compare.py",
                "scripts/scan-barriers.py",
            ])
        );
    }
    assert_eq!(checkout.started(), "");
}

#[test]
fn a_tlc_lane_binds_its_declaration_and_the_model_files_under_tla_with_no_start() {
    let checkout = Checkout::new("inputs-tlc", "");
    for name in ["tla/Board.tla", "tla/Board.cfg", "tla/notes.txt"] {
        checkout.file(name, "");
    }
    assert_eq!(
        checkout.inputs("tlc"),
        owned(&[
            "verification/tlc/expected.json",
            "tla/Board.cfg",
            "tla/Board.tla",
            "tla/check.py",
        ])
    );
    assert_eq!(checkout.started(), "");
}

#[test]
fn a_declaration_without_tests_binds_the_recipe_the_sorted_patches_and_the_judge_s_sources() {
    let checkout = Checkout::new(
        "inputs-genmc",
        r#"["/elsewhere/kernel.rs", "crates/kestrike/src/index/scan.rs"]"#,
    );
    checkout.file("verification/genmc/expected.json", r#"{"package": "p"}"#);
    for name in ["0002-later.patch", "0001-first.patch", "notes.txt"] {
        checkout.file(&format!("verification/genmc/patches/{name}"), "");
    }
    assert_eq!(
        checkout.inputs("genmc"),
        owned(&[
            "verification/genmc/expected.json",
            "verification/rc11/expected.json",
            "verification/genmc/provision.sh",
            "verification/genmc/patches/0001-first.patch",
            "verification/genmc/patches/0002-later.patch",
            "/elsewhere/kernel.rs",
            "crates/kestrike/src/index/scan.rs",
        ])
    );
    assert_eq!(checkout.started(), "[judge-genmc][declared-sources]");
}

#[test]
fn the_verus_kani_and_quint_lanes_bind_the_list_their_judge_prints() {
    let checkout = Checkout::new("inputs-lists", r#"["Cargo.toml", "quint/board.qnt"]"#);
    for (job, started, declaration) in [
        ("verus", "[judge-verus][committed]", None),
        ("kani", "[judge-kani][committed]", None),
        (
            "quint",
            "[judge-quint][model-files]",
            Some("verification/quint/expected.json"),
        ),
    ] {
        let listed = ["Cargo.toml", "quint/board.qnt"];
        let expected: Vec<&str> = declaration.into_iter().chain(listed).collect();
        assert_eq!(checkout.inputs(job), owned(&expected), "{job}");
        assert_eq!(checkout.started(), started);
    }
}

#[test]
fn a_printed_list_other_than_one_array_of_nonempty_strings_is_a_crash() {
    for (printed, reason) in [
        (r#"{"paths": ["a"]}"#, "it holds no JSON array"),
        (r#"["a", 7]"#, "it holds 7"),
        (r#"["a", ""]"#, "it holds ''"),
        (r#"["a", ["b"]]"#, "it holds ['b']"),
        ("", "expected a value at byte 0"),
        ("a\nb\n", "expected a value at byte 0"),
    ] {
        let checkout = Checkout::new("inputs-planted", printed);
        assert_eq!(
            checkout.inputs("verus"),
            Err(format!(
                "Crash: judge-verus committed printed no list of paths: {reason}"
            )),
            "{printed}"
        );
    }
}

#[test]
fn a_declaration_that_cannot_name_its_tests_is_a_fault_of_its_class() {
    let class = |declaration: Option<&str>| {
        let checkout = Checkout::new("inputs-declaration", "[]");
        if let Some(declaration) = declaration {
            checkout.file("verification/rc11/expected.json", declaration);
        }
        let checker = Checker::of("rc11").expect("a checker job");
        checker_inputs(&checkout.starts, BRIEF, checker)
            .expect_err("the declaration is refused")
            .class()
    };
    assert_eq!(class(None), "Crash");
    assert_eq!(class(Some("{\"tests\": ")), "Crash");
    assert_eq!(class(Some("[\"tests\"]")), "TypeError");
    assert_eq!(class(Some("{\"tests\": 3}")), "TypeError");
    assert_eq!(class(Some("{\"tests\": [\"a\", 1]}")), "TypeError");
}

#[test]
fn the_kani_declaration_is_the_profiles_its_judge_prints() {
    let printed = r#"{"pr": ["bind::proofs::a"], "scheduled": []}"#;
    let checkout = Checkout::new("inputs-kani", printed);
    let declared = kani_declaration(&checkout.starts, BRIEF).expect("the profiles");
    assert_eq!(
        json::line(&declared),
        format!(r#"{{"profiles": {printed}}}"#)
    );
    assert_eq!(checkout.started(), "[judge-kani][profiles]");
    let kani = Checker::of("kani").expect("a checker job");
    assert_eq!(
        checker_declaration(&checkout.starts, BRIEF, kani),
        Ok(declared)
    );
    for planted in [r#"["pr"]"#, r#"{"pr": "a"}"#, r#"{"pr": ["a", 1]}"#] {
        let checkout = Checkout::new("inputs-kani-planted", planted);
        assert_eq!(
            kani_declaration(&checkout.starts, BRIEF).map_err(|crash| crash.to_string()),
            Err(
                "judge-kani profiles printed no profiles: it holds no object of string lists"
                    .to_owned()
            ),
            "{planted}"
        );
    }
}

#[test]
fn every_other_job_s_declaration_is_read_from_its_file_with_no_start() {
    let checkout = Checkout::new("inputs-declared", "");
    checkout.file("verification/tlc/expected.json", r#"{"profiles": {}}"#);
    let tlc = Checker::of("tlc").expect("a checker job");
    let declared = checker_declaration(&checkout.starts, BRIEF, tlc).expect("the declaration");
    assert_eq!(json::line(&declared), r#"{"profiles": {}}"#);
    assert_eq!(checkout.started(), "");
    let verus = Checker::of("verus").expect("a checker job");
    let unread = checker_declaration(&checkout.starts, BRIEF, verus).expect_err("no file");
    assert!(unread.to_string().starts_with("unreadable "), "{unread}");
}
