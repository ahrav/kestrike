//! Each case plants a top level with the declarations and directories a job's inputs are read
//! from, and an executable script in the tools binary's place. The script writes the words it
//! received beside itself and prints the case's document.

use std::fs;
use std::num::NonZeroU32;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::checker::{
    Checker, CheckerJudges, checker_declaration, checker_inputs, kani_declaration,
};
use super::credit::CheckerAnswers;
use super::starts::{Limit, Starts};
use super::test_support::{ROOM, WIDE, no_room, wide};
use crate::heap::{limited, refusals};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;

const BRIEF: Limit = Limit::new(NonZeroU32::new(5).unwrap(), 1 << 16);

const JUDGE: &str = "#!/bin/sh\nprintf '[%s]' \"$@\" > \"$0.words\"\ncat \"$0.printed\"\n";

use crate::stand_in::executable;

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

    fn evidence(&self) -> PathBuf {
        self.scratch.0.join("evidence")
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
        let inputs = checker_inputs(&self.starts, BRIEF, checker, &self.evidence())
            .map_err(|fault| fault.to_string())?;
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
fn a_tag_comparison_lane_binds_its_declaration_alone_with_no_start() {
    let checkout = Checkout::new("inputs-tags", "");
    for job in ["tag-compare-x86-64", "tag-compare-aarch64"] {
        assert_eq!(
            checkout.inputs(job),
            owned(&["verification/tag-compare/expected.json"])
        );
    }
    assert_eq!(checkout.started(), "");
}

/// The runner's sources are the files the build digests for the judge `tla_check`, in the digest's
/// order, each below the package's directory.
#[test]
fn a_tlc_lane_binds_its_declaration_its_models_and_the_runner_s_sources_with_no_start() {
    let checkout = Checkout::new("inputs-tlc", "");
    for name in ["tla/Board.tla", "tla/Board.cfg", "tla/notes.txt"] {
        checkout.file(name, "");
    }
    let sources = crate::judges::files("tla_check").expect("the build digests the runner");
    assert!(sources.contains(&"src/tla_check/mod.rs"), "{sources:?}");
    let mut expected: Vec<String> = [
        "verification/tlc/expected.json",
        "tla/Board.cfg",
        "tla/Board.tla",
    ]
    .map(str::to_owned)
    .to_vec();
    expected.extend(
        sources
            .iter()
            .map(|path| format!("crates/kestrike-tools/{path}")),
    );
    assert_eq!(checkout.inputs("tlc"), Ok(expected));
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
fn a_patch_or_a_tla_directory_that_refuses_its_listing_is_a_fault() {
    if crate::ownership::real_uid() == 0 {
        println!("the modes of the directories do not bind this process");
        return;
    }
    let checkout = Checkout::new("inputs-refused", "[]");
    checkout.file("verification/genmc/expected.json", r#"{"package": "p"}"#);
    checkout.file("verification/genmc/patches/0001-first.patch", "");
    checkout.file("tla/Board.tla", "");
    for (job, refused) in [("genmc", "verification/genmc/patches"), ("tlc", "tla")] {
        let directory = checkout.top().join(refused);
        let mode = |mode| {
            fs::set_permissions(&directory, fs::Permissions::from_mode(mode)).expect("the mode");
        };
        assert!(checkout.inputs(job).is_ok(), "{job}");
        mode(0o311);
        let ended = checkout.inputs(job);
        mode(0o700);
        let fault = ended.expect_err(job);
        let shown = directory.display().to_string();
        assert!(
            fault.contains("Permission denied") && fault.contains(&shown),
            "{job}: {fault}"
        );
    }
}

#[test]
fn the_verus_kani_and_quint_lanes_bind_the_list_their_judge_prints() {
    let array = Checkout::new("inputs-lists", r#"["Cargo.toml", "quint/board.qnt"]"#);
    let lines = Checkout::new("inputs-lines", "Cargo.toml\nquint/board.qnt\n");
    let kani = format!(
        "[judge-kani][committed][--evidence={}]",
        array.evidence().display()
    );
    for (checkout, job, started, declaration) in [
        (&array, "verus", "[judge-verus][committed]", &[][..]),
        (&array, "kani", kani.as_str(), &[]),
        (
            &lines,
            "quint",
            "[judge-quint][model-files]",
            &[
                "verification/quint/expected.json",
                "verification/tlc/expected.json",
            ],
        ),
    ] {
        let listed = ["Cargo.toml", "quint/board.qnt"];
        let expected = [declaration, &listed[..]].concat();
        assert_eq!(checkout.inputs(job), owned(&expected), "{job}");
        assert_eq!(checkout.started(), started);
    }
}

/// The Quint judge prints one repository path a line, each ended by a line feed. Each refusal
/// writes the first 200 code points of the output as Python 3.9 writes a text.
#[test]
fn a_quint_listing_other_than_distinct_repository_paths_each_ended_by_a_line_feed_is_a_crash() {
    let long = format!("{}\n\n", "a".repeat(250));
    for (printed, shown) in [
        ("", "''"),
        ("\n", r"'\n'"),
        ("quint/board.qnt", "'quint/board.qnt'"),
        ("a\nb", r"'a\nb'"),
        ("a\n\nb\n", r"'a\n\nb\n'"),
        ("a\nb\na\n", r"'a\nb\na\n'"),
        ("/etc/passwd\n", r"'/etc/passwd\n'"),
        ("a/../b\n", r"'a/../b\n'"),
        ("./a\n", r"'./a\n'"),
        ("a//b\n", r"'a//b\n'"),
        ("a/\n", r"'a/\n'"),
        (" \n", r"' \n'"),
        (long.as_str(), &format!("'{}'", "a".repeat(200))),
    ] {
        let checkout = Checkout::new("inputs-quint-planted", printed);
        assert_eq!(
            checkout.inputs("quint"),
            Err(format!(
                "Crash: judge-quint model-files printed {shown}, which is no list of repository \
                 paths"
            )),
            "{printed:?}"
        );
    }
    let checkout = Checkout::new("inputs-quint-bytes", "");
    fs::write(
        checkout.scratch.0.join("tools.printed"),
        b"quint/\xff.qnt\n",
    )
    .expect("the bytes");
    let refusal = checkout
        .inputs("quint")
        .expect_err("the listing is no UTF-8");
    assert!(
        refusal.starts_with("Crash: judge-quint model-files printed no UTF-8: "),
        "{refusal}"
    );
}

/// A listing's paths are joined to the top level as printed, a name with a space or a carriage
/// return included, and one path may be a prefix of another.
#[test]
fn a_quint_listing_s_paths_are_bound_as_printed() {
    let checkout = Checkout::new("inputs-quint-names", "a b\na\r\na/b\n...\n");
    assert_eq!(
        checkout.inputs("quint"),
        owned(&[
            "verification/quint/expected.json",
            "verification/tlc/expected.json",
            "a b",
            "a\r",
            "a/b",
            "..."
        ])
    );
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
        checker_inputs(&checkout.starts, BRIEF, checker, &checkout.evidence())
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

fn parsed(text: &str) -> Value {
    json::parse(text).expect("the case's JSON")
}

fn names(answer: Result<Vec<Value>, super::fault::Fault>) -> Result<String, String> {
    answer
        .map(|names| json::line(&Value::Array(names)))
        .map_err(|fault| fault.to_string())
}

#[test]
fn the_cases_of_a_genmc_profile_come_from_the_declaration_with_no_start() {
    let checkout = Checkout::new("answers-genmc", "");
    let mut judges = CheckerJudges::new(&checkout.starts, BRIEF);
    let expected = parsed(r#"{"profiles": {"pr": ["b", "a"], "scheduled": ["c"]}}"#);
    let mut cases = |module: &str| names(judges.profile_cases("genmc", &expected, &module.into()));
    assert_eq!(cases("scheduled"), Ok(r#"["a", "b", "c"]"#.to_owned()));
    assert_eq!(
        cases("nightly"),
        Err("Crash: profile 'nightly' is not declared".to_owned())
    );
    assert_eq!(checkout.started(), "");
}

#[test]
fn the_cases_of_a_kani_profile_and_kani_s_evidence_files_are_the_judge_s_lines() {
    let checkout = Checkout::new("answers-lines", "bind::proofs::one\nbind::proofs::two\n");
    let mut judges = CheckerJudges::new(&checkout.starts, BRIEF);
    let listed = Ok(r#"["bind::proofs::one", "bind::proofs::two"]"#.to_owned());
    let (unread, module) = (Value::Null, Text::from("scheduled"));
    assert_eq!(
        names(judges.profile_cases("kani", &unread, &module)),
        listed
    );
    assert_eq!(
        checkout.started(),
        "[judge-kani][cases][--profile=scheduled]"
    );
    assert_eq!(names(judges.evidence_files(&module)), listed);
    assert_eq!(
        checkout.started(),
        "[judge-kani][evidence-files][--profile=scheduled]"
    );
}

/// The cases of a TLC profile are the one JSON array of strings `judge-tlc profile-cases` prints,
/// started under the bounds of a `judge-tlc` start whatever the judges' own limit. Lines of
/// names, an array with a member that is no string and an object are each a crash.
#[test]
fn the_cases_of_a_tlc_profile_are_the_array_its_judge_prints() {
    let answer = |printed: &str| {
        let checkout = Checkout::new("answers-tlc", printed);
        let mut judges = CheckerJudges::new(&checkout.starts, BRIEF);
        let cases = judges.profile_cases("tlc", &Value::Null, &Text::from("scheduled"));
        (names(cases), checkout.started())
    };
    let started = "[judge-tlc][profile-cases][--profile=scheduled]".to_owned();
    let listed = r#"["Device", "Lifecycle"]"#;
    assert_eq!(
        answer(&format!("{listed}\n")),
        (Ok(listed.to_owned()), started.clone())
    );
    assert_eq!(answer("[]\n"), (Ok("[]".to_owned()), started.clone()));
    let refused = Err("Crash: judge-tlc profile-cases printed no array of strings".to_owned());
    for printed in ["Device\nLifecycle\n", "[\"Device\", 7]\n", "{}\n", ""] {
        assert_eq!(
            answer(printed),
            (refused.clone(), started.clone()),
            "{printed}"
        );
    }
}

#[test]
fn printed_lines_other_than_distinct_nonempty_names_that_each_end_in_a_line_feed_are_a_crash() {
    let answer = |printed: &str| {
        let checkout = Checkout::new("answers-planted", printed);
        let mut judges = CheckerJudges::new(&checkout.starts, BRIEF);
        names(judges.profile_cases("kani", &Value::Null, &Text::from("pr")))
    };
    let refused = |reason: &str| {
        Err(format!(
            "Crash: judge-kani cases printed no lines of names: {reason}"
        ))
    };
    assert_eq!(answer(""), Ok("[]".to_owned()));
    assert_eq!(answer("a\nb"), refused("its last line has no line feed"));
    assert_eq!(answer("a\n\nb\n"), refused("it holds an empty line"));
    assert_eq!(answer("\n"), refused("it holds an empty line"));
    assert_eq!(answer("a\nb\na\n"), refused("it holds the line 'a' twice"));
}

#[test]
fn a_job_with_no_profiles_and_a_job_that_is_no_checker_are_refused_with_no_start() {
    let checkout = Checkout::new("answers-refused", "a\n");
    let mut judges = CheckerJudges::new(&checkout.starts, BRIEF);
    assert_eq!(
        names(judges.profile_cases("rc11", &Value::Null, &Text::from("pr"))),
        Err("KeyError: 'rc11'".to_owned())
    );
    let undeclared = judges.declaration("workspace").expect_err("no checker job");
    assert_eq!(undeclared.to_string(), "KeyError: 'workspace'");
    assert_eq!(checkout.started(), "");
}

/// A valid list that a judge prints whose parse finds no room is a crash of the read, which
/// names the start and the reservation, and not a judge that printed another document: the
/// paths of `judge-verus committed`, the profiles of `judge-kani profiles` and the cases of
/// `judge-tlc profile-cases`. Under the thread's limit the reader is refused the one
/// reservation of the list's wide array, and with the limit lifted the same output is the
/// list. The control of each is an output that is no JSON ahead of its wide array, which is
/// the judge's own crash under the limit, on no refused request, and without it. Each crash
/// of the read carries the mark of a refused reservation (`found_no_room`) through the
/// reader that asked, and each control's carries none; a start that builds its crash with no
/// mark, and a reader that words the crash again without it, fail.
#[test]
fn a_printed_list_whose_parse_finds_no_room_is_a_crash_of_the_read_and_no_other_list() {
    const AMPLE: Limit = Limit::new(NonZeroU32::new(5).unwrap(), 1 << 17);
    type Answer = fn(&Starts) -> Result<usize, (String, bool)>;
    let paths: Answer = |starts| {
        let verus = Checker::of("verus").expect("a checker job");
        let inputs = checker_inputs(starts, AMPLE, verus, Path::new("evidence"));
        inputs
            .map(|inputs| inputs.len())
            .map_err(|fault| (fault.to_string(), fault.found_no_room()))
    };
    let profiles: Answer = |starts| {
        let declared = kani_declaration(starts, AMPLE);
        declared
            .map(|_| 1)
            .map_err(|crash| (format!("Crash: {crash}"), crash.found_no_room()))
    };
    let cases: Answer = |starts| {
        let mut judges = CheckerJudges::new(starts, AMPLE);
        let cases = judges.profile_cases("tlc", &Value::Null, &Text::from("scheduled"));
        cases
            .map(|cases| cases.len())
            .map_err(|fault| (fault.to_string(), fault.found_no_room()))
    };
    let list = |first: &str| wide(first, r#""a""#);
    let object = |first: &str| format!(r#"{{"pr": {}}}"#, wide(first, r#""a""#));
    let no_json = "holds NaN, which is no JSON value";
    type Read = (Result<usize, (String, bool)>, usize);
    let held = |answer: Answer, document: &dyn Fn(&str) -> String| -> [Read; 4] {
        let checkout = Checkout::new("inputs-no-room", &document(r#""a""#));
        let under = refusals(|| limited(ROOM, || answer(&checkout.starts)));
        let lifted = refusals(|| answer(&checkout.starts));
        let checkout = Checkout::new("inputs-no-room-blamed", &document("NaN"));
        let blamed = refusals(|| limited(ROOM, || answer(&checkout.starts)));
        [under, lifted, blamed, refusals(|| answer(&checkout.starts))]
    };
    let wanted = |started: &str, valid: String, count: usize, blamed: &str| -> [Read; 4] {
        let room = no_room(&valid);
        let fault = format!("Crash: {started} printed an output whose read found no room: {room}");
        let blamed = Err((format!("Crash: {blamed}"), false));
        [
            (Err((fault, true)), 1),
            (Ok(count), 0),
            (blamed.clone(), 0),
            (blamed, 0),
        ]
    };
    let found = [
        held(paths, &list),
        held(profiles, &object),
        held(cases, &list),
    ];
    let valid = r#""a""#;
    let expected = [
        wanted(
            "judge-verus committed",
            list(valid),
            WIDE,
            &format!("judge-verus committed printed no list of paths: {no_json}"),
        ),
        wanted(
            "judge-kani profiles",
            object(valid),
            1,
            &format!("judge-kani profiles printed no profiles: {no_json}"),
        ),
        wanted(
            "judge-tlc profile-cases --profile=scheduled",
            list(valid),
            WIDE,
            "judge-tlc profile-cases printed no array of strings",
        ),
    ];
    assert_eq!(found, expected);
}
