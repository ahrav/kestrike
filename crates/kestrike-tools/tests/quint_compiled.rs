#![cfg(target_os = "linux")]
//! `quint-check compiled` holds the TLA+ texts under `tla/` to what Quint and Apalache's jar hand it. The
//! stand-ins `quint` and `jar` hand out copies of the checkout's own files, so an unchanged copy passes and a
//! copy with one byte changed is named. No case starts Quint: the lane's run does.

use std::fs;
use std::path::Path;
use std::process::Command;

use crate::paths::tests::Scratch;
use crate::pre_push_checks::push::top;
use crate::restart::executable;

const TEXTS: [(&str, &str); 2] = [
    ("tla/suffixClosed", "suffixClosed.tla"),
    ("tla/suffixAttempt", "suffixCase.tla"),
];

/// Quint writes the module between lines of the server that it starts.
const QUINT: &str = r#"#!/bin/bash
printf '%s\n' "$*" | sed 's/localhost:[0-9]*/localhost:PORT/' >> "$STUB_STARTS"
while [ "$1" != --main ]; do shift; done
echo 'Output directory: /elsewhere'
cat "$STUB_TEXTS/$2.tla" || exit 3
echo 'It took me 0 days'
"#;

const JAR: &str = r#"#!/bin/bash
[ "$1 $2" = '--extract --file' ] || exit 4
case "$3" in "$QUINT_HOME"/apalache-dist-*/apalache/lib/apalache.jar) ;; *) exit 5 ;; esac
mkdir -p tla2sany/StandardModules
for name in "${@:4}"; do cp "$STUB_TEXTS/${name##*/}" "$name" || exit 6; done
"#;

/// Runs the tool with the stand-ins behind `change`, which gets the directory of the copies, and returns the
/// exit status, both streams and the command lines that `quint` was started with.
fn compared(change: impl FnOnce(&Path)) -> (Option<i32>, String, String) {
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
    change(&texts);
    executable(&bin.join("quint"), QUINT);
    executable(&bin.join("jar"), JAR);
    let mut path = bin.clone().into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").expect("PATH is set"));
    let output = Command::new(env!("CARGO_BIN_EXE_kestrike-tools"))
        .arg(top())
        .args(["quint-check", "compiled", "--quint"])
        .arg(bin.join("quint"))
        .arg("--output")
        .arg(root.join("made"))
        .env("PATH", path)
        .env("QUINT_HOME", root.join("home"))
        .env("STUB_TEXTS", &texts)
        .env("STUB_STARTS", &starts)
        .output()
        .expect("the tool starts");
    let made = root.join("made");
    let said = String::from_utf8(output.stderr).expect("UTF-8 text");
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");
    (
        output.status.code(),
        said.replace(made.to_str().expect("a UTF-8 path"), "MADE"),
        fs::read_to_string(&starts).unwrap_or_default(),
    )
}

/// The jar's `Variants.tla` links a code review where the committed copy names it, so the first case hands out
/// the link.
#[test]
fn the_committed_texts_pass_where_quint_and_the_jar_hand_out_the_same_bytes() {
    let starts = "compile --target tlaplus --main suffixClosed --server-endpoint localhost:PORT suffix.qnt\n\
                  compile --target tlaplus --main suffixCase --invariant \
                  StaleAttemptServesNoHit,neverRecoveredOldBytesRefused --server-endpoint localhost:PORT \
                  case.qnt\n";
    let expected = (Some(0), String::new(), starts.to_owned());
    let linked = |texts: &Path| {
        let copy = texts.join("Variants.tla");
        let text = fs::read_to_string(&copy).expect("the copy is read");
        let link = ["https://github.com/tlaplus/tlaplus/pull", "12"].join("/");
        let own = text.replace("[a code review of the TLA+ tools]", &link);
        assert_ne!(own, text, "premise: the committed copy names the review");
        fs::write(&copy, own).expect("the copy is changed");
    };
    assert_eq!(compared(linked), expected);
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
    ];
    for (name, old, new, held) in rows {
        let (code, err, _) = compared(|texts| {
            let copy = texts.join(name);
            let text = fs::read_to_string(&copy).expect("the copy is read");
            fs::write(&copy, text.replacen(old, new, 1)).expect("the copy is changed");
        });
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
    let empty =
        "quint-check compiled: MADE/suffixClosed/quint.txt: Quint wrote no module suffixClosed\n";
    let (code, err, _) = compared(|texts| {
        fs::write(texts.join("suffixClosed.tla"), "").expect("the copy is emptied");
    });
    assert_eq!((code, err.as_str()), (Some(1), empty));
    let (code, err, _) = compared(|texts| {
        fs::remove_file(texts.join("suffixClosed.tla")).expect("the copy is removed");
    });
    assert_eq!(code, Some(1));
    assert!(err.ends_with("/quint ended with exit status: 3\n"), "{err}");
}
