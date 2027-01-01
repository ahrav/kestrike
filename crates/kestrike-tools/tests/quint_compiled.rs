#![cfg(target_os = "linux")]
//! `quint-check compiled` holds the TLA+ texts under `tla/` to what Quint and Apalache's jar hand it. The
//! stand-ins `quint` and `jar` hand out copies of the checkout's own files, [`LINK`] put back into the jar's
//! `Variants.tla`, so an unchanged copy passes and a copy with one byte changed is named. No case starts Quint:
//! the lane's run does.

use std::fs;
use std::path::Path;
use std::process::Command;

use kestrike_tools::json;

use crate::paths::tests::Scratch;
use crate::pre_push_checks::push::top;
use crate::restart::executable;
use crate::rust_lane::receipt::{member, string};

const TOOL: &str = "quint-check compiled";

const TEXTS: [(&str, &str); 2] = [
    ("tla/suffixClosed", "suffixClosed.tla"),
    ("tla/suffixAttempt", "suffixCase.tla"),
];

/// What the committed `Variants.tla` holds in the place of the jar's link to a code review, and such a link up to
/// its number.
const NAMED: &str = "[a code review of the TLA+ tools; this line was changed here]";
const LINK: &str = "https://github.com/tlaplus/tlaplus/pull/";

/// Quint writes the module between lines of the server that it starts.
const QUINT: &str = r#"#!/bin/bash
printf '%s\n' "$*" | sed 's/localhost:[0-9]*/localhost:PORT/' >> "$STUB_STARTS"
while [ $# -gt 0 ] && [ "$1" != --main ]; do shift; done
echo 'Output directory: /elsewhere'
cat "$STUB_TEXTS/$2.tla" || exit 3
echo 'It took me 0 days'
"#;

const JAR: &str = r#"#!/bin/bash
[ "$1 $2" = '--extract --file' ] || exit 4
[ "$3" = "$STUB_JAR" ] || exit 5
mkdir -p tla2sany/StandardModules
for name in "${@:4}"; do cp "$STUB_TEXTS/${name##*/}" "$name" || exit 6; done
"#;

/// The jar's path below `QUINT_HOME`, with the version of Apalache that the checkout declares. Quint has another
/// one there, so a jar named by the version of Quint is refused by the stand-in.
fn declared_jar() -> String {
    let file = top().join("verification/quint/expected.json");
    let registry = fs::read_to_string(file).expect("the registry is read");
    let registry = json::parse(&registry).expect("the registry is JSON");
    let [apalache, quint] =
        ["apalache", "quint"].map(|tool| string(member(member(&registry, tool), "version")));
    assert_ne!(apalache, quint, "premise: the two tools have two versions");
    format!("apalache-dist-{apalache}/apalache/lib/apalache.jar")
}

/// The text of the copy `file` with its first `old` as `new`.
fn swap(file: &Path, old: &str, new: &str) {
    let text = fs::read_to_string(file).expect("the copy is read");
    assert!(text.contains(old), "premise: the copy holds {old:?}");
    fs::write(file, text.replacen(old, new, 1)).expect("the copy is changed");
}

/// Runs the tool with the stand-ins behind `change`, which gets the directory of the copies, and returns the
/// exit status, both streams and the command lines that `quint` was started with. `MADE` stands for the output
/// directory in both forms that the tool writes: escaped in a failure's path, as it displays in the line of a
/// file that differs.
fn compared(change: impl FnOnce(&Path)) -> (Option<i32>, String, String) {
    compared_by(false, change)
}

/// [`compared`] with `--quint` as the stand-in's path, or as its `bare` name, which `PATH` finds.
fn compared_by(bare: bool, change: impl FnOnce(&Path)) -> (Option<i32>, String, String) {
    let scratch = Scratch::new("quint-compiled");
    let root = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let [texts, bin, starts] = ["texts", "bin", "starts"].map(|name| root.join(name));
    fs::create_dir(&texts).expect("the copies' directory is made");
    fs::create_dir(&bin).expect("the stand-ins' directory is made");
    for (directory, module) in TEXTS {
        for name in [module, "Apalache.tla", "Variants.tla"] {
            let held = top().join(directory).join(name);
            fs::copy(held, texts.join(name)).expect("the committed file is copied");
        }
    }
    swap(&texts.join("Variants.tla"), NAMED, &format!("{LINK}12"));
    change(&texts);
    executable(&bin.join("quint"), QUINT);
    executable(&bin.join("jar"), JAR);
    let mut path = bin.clone().into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").expect("PATH is set"));
    let output = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"))
        .arg(top())
        .args(["quint-check", "compiled", "--quint"])
        .arg(if bare {
            "quint".into()
        } else {
            bin.join("quint")
        })
        .arg("--output")
        .arg(root.join("made"))
        .env("PATH", path)
        .env("QUINT_HOME", root.join("home"))
        .env("STUB_JAR", root.join("home").join(declared_jar()))
        .env("STUB_TEXTS", &texts)
        .env("STUB_STARTS", &starts)
        .output()
        .expect("the tool starts");
    let made = root.join("made");
    let escaped = format!("{made:?}");
    let said = String::from_utf8(output.stderr).expect("UTF-8 text");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    (
        output.status.code(),
        said.replace(escaped.trim_matches('"'), "MADE")
            .replace(made.to_str().expect("a UTF-8 path"), "MADE"),
        fs::read_to_string(&starts).unwrap_or_default(),
    )
}

#[test]
fn the_committed_texts_pass_where_quint_and_the_jar_hand_out_the_same_bytes() {
    let starts = "compile --target tlaplus --main suffixClosed --server-endpoint localhost:PORT suffix.qnt\n\
                  compile --target tlaplus --main suffixCase --invariant \
                  StaleAttemptServesNoHit,neverRecoveredOldBytesRefused --server-endpoint localhost:PORT \
                  case.qnt\n";
    let expected = (Some(0), String::new(), starts.to_owned());
    assert_eq!(compared(|_| ()), expected);
    assert_eq!(compared_by(true, |_| ()), expected, "by its bare name");
}

#[test]
fn a_file_that_differs_in_one_byte_is_named_with_its_first_line_that_differs() {
    let line_of = |file: &Path, words: &str| {
        let text = fs::read_to_string(file).expect("the committed file is read");
        let line = text.lines().position(|line| line.contains(words));
        line.expect("the file holds the words") + 1
    };
    let [closed, attempt] = TEXTS.map(|(directory, _)| directory);
    let rows = [
        (
            "suffixClosed.tla",
            "BOUND == 12",
            "BOUND == 13",
            vec![(closed, "suffixClosed")],
        ),
        (
            "suffixCase.tla",
            "BOUND == 18",
            "BOUND == 17",
            vec![(attempt, "suffixCase")],
        ),
        (
            "Apalache.tla",
            "__x := __e == __x = __e",
            "__x := __e == __x # __e",
            vec![(closed, "suffixClosed"), (attempt, "suffixCase")],
        ),
        (
            "Variants.tla",
            "[ t \\in { __tagName } |-> __value ]",
            "[ t \\in { __tagName } |-> __tagName ]",
            vec![(closed, "suffixClosed"), (attempt, "suffixCase")],
        ),
    ];
    for (name, old, new, held) in rows {
        let (code, err, _) = compared(|texts| swap(&texts.join(name), old, new));
        let lines: String = held
            .into_iter()
            .map(|(directory, main)| {
                let line = line_of(&top().join(directory).join(name), old);
                format!("{directory}/{name}: line {line} differs from the text made again, MADE/{main}/{name}\n")
            })
            .collect();
        assert_eq!((code, err), (Some(1), lines), "{name}");
    }
}

#[test]
fn a_start_that_fails_or_prints_no_module_is_no_pass() {
    let removed = |texts: &Path, name: &str| {
        fs::remove_file(texts.join(name)).expect("the copy is removed");
    };
    let (code, err, _) = compared(|texts| {
        fs::write(texts.join("suffixClosed.tla"), "").expect("the copy is emptied");
    });
    let empty = "\"MADE/suffixClosed/quint.txt\": Quint wrote no module suffixClosed";
    assert_eq!((code, err), (Some(1), format!("{TOOL}: {empty}\n")));
    let (code, err, _) = compared(|texts| removed(texts, "suffixClosed.tla"));
    assert_eq!(code, Some(1));
    assert!(err.ends_with("/quint ended with exit status: 3\n"), "{err}");
    let (code, err, starts) = compared(|texts| removed(texts, "Apalache.tla"));
    assert_eq!((code, starts), (Some(1), String::new()));
    let extractor = format!("{TOOL}: jar ended with exit status: 6\n");
    assert!(err.ends_with(&extractor), "{err}");
}

/// A compile of the second text that fails hides no difference of the first.
#[test]
fn a_difference_is_named_ahead_of_a_later_failure() {
    let (code, err, _) = compared(|texts| {
        swap(
            &texts.join("suffixClosed.tla"),
            "BOUND == 12",
            "BOUND == 13",
        );
        fs::remove_file(texts.join("suffixCase.tla")).expect("the copy is removed");
    });
    assert_eq!(code, Some(1));
    let (differs, failed) = err.split_once('\n').expect("two lines");
    assert!(
        differs.starts_with("tla/suffixClosed/suffixClosed.tla: line "),
        "{err}"
    );
    assert!(
        failed.ends_with("/quint ended with exit status: 3\n"),
        "{err}"
    );
}

/// The byte comparison holds no configuration: each searches the whole machine for its one invariant.
#[test]
fn each_configuration_searches_the_whole_machine_for_its_one_invariant() {
    for (file, invariant) in [
        ("suffixClosed/suffixClosed", "ClosedReleaseUnclaimed"),
        ("suffixClosed/Witness", "neverClosedReleaseRecovered"),
        (
            "suffixAttempt/suffixCase",
            "suffixCase_attempt_StaleAttemptServesNoHit",
        ),
        (
            "suffixAttempt/Witness",
            "suffixCase_attempt_neverRecoveredOldBytesRefused",
        ),
    ] {
        let held = fs::read_to_string(top().join(format!("tla/{file}.cfg")));
        let whole =
            format!("INIT q_init\nNEXT q_step\nINVARIANT {invariant}\nCHECK_DEADLOCK FALSE\n");
        assert_eq!(held.expect("the configuration is read"), whole, "{file}");
    }
}

/// Quint and `jar` start in a directory of the tool's, where a relative `QUINT_HOME` names another place, and a
/// relative `--quint` another program.
#[test]
fn a_relative_quint_home_or_program_is_refused_ahead_of_each_start() {
    for (home, quint, reason) in [
        ("home", "/absent", "QUINT_HOME is no absolute path"),
        ("/absent", "bin/quint", "--quint is a relative path"),
    ] {
        let scratch = Scratch::new("quint-compiled-relative");
        let output = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"))
            .arg(top())
            .args(["quint-check", "compiled", "--quint", quint, "--output"])
            .arg(scratch.0.join("made"))
            .env("QUINT_HOME", home)
            .output()
            .expect("the tool starts");
        let said = String::from_utf8_lossy(&output.stderr);
        let refusal = format!("{TOOL}: {reason}\n");
        assert_eq!((output.status.code(), &*said), (Some(1), &*refusal));
    }
}

/// The version makes a part of the jar's path. A lone surrogate written there as its escape would name another
/// path, and the tool would start `jar` on it.
#[test]
fn a_version_of_apalache_with_a_lone_surrogate_is_refused_ahead_of_each_start() {
    let scratch = Scratch::new("quint-compiled-version");
    let registry = "verification/quint/expected.json";
    let file = scratch.0.join(registry);
    fs::create_dir_all(file.parent().expect("the registry's directory")).expect("it is made");
    fs::write(&file, r#"{"apalache": {"version": "0.62.1\ud800"}}"#).expect("the registry");
    let output = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"))
        .arg(&scratch.0)
        .args(["quint-check", "compiled", "--quint", "/absent", "--output"])
        .arg(scratch.0.join("made"))
        .env("QUINT_HOME", "/absent")
        .output()
        .expect("the tool starts");
    let said = String::from_utf8_lossy(&output.stderr);
    let refusal = format!("{registry} declares no version of apalache as a string\n");
    assert_eq!(output.status.code(), Some(1), "{said}");
    assert!(said.ends_with(&refusal), "{said}");
}

/// The committed copy differs from the jar's module in one line that the tool expects. A module with no such
/// line, with two, or with no number behind the link is another module than the one the copy was made from.
#[test]
fn a_module_that_links_its_code_review_not_exactly_once_is_no_pass() {
    let link = format!("{LINK}12");
    let twice = format!("{link}\n    \\* See the discussion in {link}");
    for other in ["another text", LINK, &twice] {
        let (code, err, starts) = compared(|texts| swap(&texts.join("Variants.tla"), &link, other));
        let reason = "\"MADE/suffixClosed/tla2sany/StandardModules/Variants.tla\": the module holds its line \
                      that links a code review not exactly once";
        let expected = (Some(1), format!("{TOOL}: {reason}\n"), String::new());
        assert_eq!((code, err, starts), expected, "{other:?}");
    }
}
