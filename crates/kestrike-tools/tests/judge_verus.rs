#![cfg(target_os = "linux")]
//! The tools binary runs `judge-verus` on a scratch top that holds the smallest Verus tree the
//! reconciliation accepts.

use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use crate::paths::tests::Scratch;
use crate::pre_push_checks::push::{
    VERUS_DECLARATION, VERUS_INVENTORY, VERUS_PACKAGE, VERUS_SOURCE, verus_inventory,
};
use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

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
    let scratch = Scratch::within(scratch_root(), "judge-verus");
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

const OWNERS: &str = "verus! {

pub open spec fn valid(units: int) -> bool { units >= 0 }

pub fn claim(start: u64, n: u64) -> (end: u64)
    requires valid(n as int), start + n <= u64::MAX,
    ensures end == start + n,
{
    start + n
}

}
";

/// The digest of `statements`, each given by its tokens with a blank between two.
fn digest(statements: &[&str]) -> String {
    let lines = |statement: &&str| statement.replace(' ', "\n") + "\n\n";
    kestrike_tools::python::hexdigest(statements.iter().map(lines).collect::<String>().as_bytes())
}

/// A scratch top whose package declares `claim` in `owners`, with the digest of its statement in the inventory and that of
/// the JSON text `"s"`, the sentence that the declaration gives it.
fn credited() -> Scratch {
    let scratch = Scratch::within(scratch_root(), "judge-verus-theorem");
    let digest = digest(&[
        "pub fn claim ( start : u64 , n : u64 ) -> ( end : u64 ) requires valid ( n as int ) , \
         start + n <= u64 :: MAX , ensures end == start + n ,",
        "pub open spec fn valid ( units : int ) -> bool { units >= 0 }",
    ]);
    let words = "0f4657778ae14ff7aeeb2c2190ede79099aa9c4e8a9e54829462f0e92af659e5";
    let recorded = format!(
        r#"{{"theorems": {{"owners::claim": {{"words": "{words}", "digest": "{digest}"}}}}, "#
    );
    let declaration =
        VERUS_DECLARATION.replace(r#""tests": {}"#, r#""tests": {"owners::claim": "s"}"#);
    placed(
        &scratch.0,
        &[
            ("verification/verus/expected.json", &declaration),
            (
                VERUS_INVENTORY,
                &verus_inventory(b"v\n").replacen('{', &recorded, 1),
            ),
            (VERUS_PACKAGE, "pub mod owners;\n"),
            ("verification/verus/src/owners.rs", OWNERS),
            (VERUS_SOURCE, "v\n"),
        ],
    );
    scratch
}

/// A theorem that promises nothing under the name that the declaration credits is refused. The verifier passes such a
/// function, and a renewed digest of the whole file names no theorem.
#[test]
fn a_theorem_emptied_under_its_name_is_refused() {
    let scratch = credited();
    let top = &scratch.0;
    let owners = "verification/verus/src/owners.rs";
    assert_eq!(shown(&ran(top, &["reconcile"])).0, Some(0));
    placed(
        top,
        &[(
            owners,
            &OWNERS.replace("    ensures end == start + n,\n", ""),
        )],
    );
    let (code, stdout, stderr) = shown(&ran(top, &["reconcile"]));
    assert_eq!((code, stdout.as_str()), (Some(2), ""), "{stderr}");
    assert!(
        stderr.starts_with("judge-verus: theorem owners::claim: "),
        "{stderr}"
    );
}

/// Each entry records the digest of the statement as it stands, for a theorem that the declaration credits, with the
/// whole reading of a change or none of it.
#[test]
fn an_entry_of_a_theorem_that_records_less_or_more_is_refused() {
    let scratch = credited();
    let top = &scratch.0;
    let inventory = fs::read_to_string(top.join(VERUS_INVENTORY)).expect("the inventory");
    let (ahead, behind) = inventory.split_once(r#", "digest": ""#).expect("the entry");
    let (digest, behind) = behind.split_once('"').expect("the digest");
    let was = "0".repeat(64);
    let whole = format!(
        r#""digest": "{digest}", "reader": "r", "read": "2027-01-01", "says": "The same.", "was": "{was}""#
    );
    let rows = [
        (whole.clone(), None),
        (String::new(), Some("no entry records its digest; ")),
        (
            format!(r#""digest": "{was}""#),
            Some("its text, or one that it reaches by name, changed; "),
        ),
        (
            whole.replace(r#", "says": "The same.""#, ""),
            Some("the entry holds no whole reading: "),
        ),
        (
            format!(r#""digest": "{digest}", "file": "f""#),
            Some("the entry holds a member beside "),
        ),
    ];
    for (entry, refusal) in rows {
        let laid = if entry.is_empty() { "" } else { ", " };
        placed(
            top,
            &[(VERUS_INVENTORY, &[ahead, laid, &entry, behind].concat())],
        );
        let (code, _, stderr) = shown(&ran(top, &["reconcile"]));
        let named = refusal.map(|refusal| format!("judge-verus: theorem owners::claim: {refusal}"));
        assert_eq!(
            code,
            Some(if named.is_some() { 2 } else { 0 }),
            "{entry}: {stderr}"
        );
        assert!(
            stderr.starts_with(named.as_deref().unwrap_or_default()),
            "{entry}: {stderr}"
        );
    }
    placed(
        top,
        &[(
            VERUS_INVENTORY,
            &inventory.replace("owners::claim", "owners::other"),
        )],
    );
    let (_, _, stderr) = shown(&ran(top, &["reconcile"]));
    let (first, second) = stderr.split_once('\n').expect("two lines");
    assert_eq!(
        first,
        "judge-verus: theorem owners::other: the entry names nothing that is cited"
    );
    assert!(
        second.starts_with("theorem owners::claim: no entry records its digest"),
        "{second}"
    );
}

/// The sentence that the declaration gives a theorem is what a record credits, so a theorem whose sentence says more
/// than it did keeps no entry of the old one.
#[test]
fn a_theorem_whose_sentence_changes_behind_its_entry_is_refused() {
    let scratch = credited();
    let top = &scratch.0;
    let declaration = "verification/verus/expected.json";
    let held = fs::read_to_string(top.join(declaration)).expect("the declaration");
    let other = held.replace(r#""owners::claim": "s""#, r#""owners::claim": "more""#);
    placed(top, &[(declaration, &other)]);
    let (code, _, stderr) = shown(&ran(top, &["reconcile"]));
    assert_eq!(code, Some(2), "{stderr}");
    let named = "judge-verus: theorem owners::claim: the words that cite it changed; ";
    assert!(stderr.starts_with(named), "{stderr}");
}
