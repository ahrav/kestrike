use std::ffi::OsString;

use crate::chaos_contract::run;

fn ended(args: &[&str]) -> (u8, String, String) {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(
        "validate_contract.py",
        &args,
        &Vec::new(),
        &mut out,
        &mut err,
    );
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
    (code, text(out), text(err))
}

#[test]
fn the_second_option_of_an_exclusive_pair_is_refused_by_its_name() {
    let (code, out, err) = ended(&["l.json", "--frozen", "f", "--freeze-commit", "c"]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(
        err.ends_with(
            "validate_contract.py: error: argument --freeze-commit: not allowed with argument --frozen\n"
        ),
        "{err}"
    );
    let (code, _, err) = ended(&["--check-claim=x", "--cl", "l.json"]);
    assert_eq!(code, 2);
    assert!(
        err.ends_with("error: argument --claim: not allowed with argument --check-claim\n"),
        "{err}"
    );
    let (code, _, err) = ended(&["--frozen", "f", "--freeze-commit", "c"]);
    assert_eq!(code, 2);
    assert!(
        err.ends_with("argument --freeze-commit: not allowed with argument --frozen\n"),
        "{err}"
    );
}

#[test]
fn a_freeze_commit_is_refused_before_any_read_unless_it_is_a_full_id() {
    let short = [
        "missing.json",
        "--root",
        ".",
        "--project",
        "p",
        "--freeze-commit",
        "abc",
    ];
    let (code, _, err) = ended(&short);
    assert_eq!(code, 2);
    assert!(
        err.starts_with(
            "validate_contract: --freeze-commit takes the full id of the freeze commit"
        ),
        "{err}"
    );
    let full = "a".repeat(40);
    let (code, _, err) = ended(&["missing.json", "--freeze-commit", &full]);
    assert_eq!(code, 2);
    assert_eq!(
        err,
        "validate_contract: --freeze-commit needs --root and --project: the frozen paths are read from the project file\n"
    );
}

#[test]
fn an_exclusive_pair_is_refused_in_either_order_and_ahead_of_an_unknown_argument() {
    for (args, line) in [
        (
            &["l.json", "--freeze-commit", "c", "--frozen", "f"][..],
            "argument --frozen: not allowed with argument --freeze-commit\n",
        ),
        (
            &["l.json", "--claim", "--check-claim", "x"][..],
            "argument --check-claim: not allowed with argument --claim\n",
        ),
        (
            &["l.json", "--claim", "--check-claim", "x", "--bogus"][..],
            "argument --check-claim: not allowed with argument --claim\n",
        ),
    ] {
        let (code, out, err) = ended(args);
        assert_eq!((code, out.as_str()), (2, ""), "{args:?}");
        assert!(
            err.ends_with(&format!("validate_contract.py: error: {line}")),
            "{err}"
        );
    }
}

#[test]
fn help_wins_over_an_exclusive_pair_only_ahead_of_its_second_option() {
    for help in ["-h", "-hh", "--help", "--he"] {
        let (code, out, err) = ended(&["l.json", "--frozen", "f", help, "--freeze-commit", "c"]);
        assert_eq!((code, err.as_str()), (0, ""), "{help}");
        assert!(out.starts_with("usage: validate_contract.py [-h]"), "{out}");
        let (code, out, err) = ended(&["l.json", "--frozen", "f", "--freeze-commit", "c", help]);
        assert_eq!((code, out.as_str()), (2, ""), "{help}");
        assert!(
            err.ends_with("error: argument --freeze-commit: not allowed with argument --frozen\n"),
            "{err}"
        );
    }
    let (code, out, err) = ended(&["l.json", "--check-claim", "x", "--claim", "-h"]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(
        err.ends_with("error: argument --claim: not allowed with argument --check-claim\n"),
        "{err}"
    );
    let (code, out, err) = ended(&["l.json", "--check-claim", "x", "-h", "--claim"]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(out.starts_with("usage: validate_contract.py [-h]"), "{out}");
}

#[test]
fn a_quoted_late_phrase_leaves_the_readers_own_refusal_in_place() {
    let quoted = "--claim=: error: unrecognized arguments";
    let (code, out, err) = ended(&["l.json", "--check-claim", "x", quoted]);
    assert_eq!((code, out.as_str()), (2, ""));
    assert!(err.contains("ignored explicit argument"), "{err}");
    assert!(!err.contains("not allowed with"), "{err}");
}

#[test]
fn an_attached_double_dash_value_reads_as_an_absent_option() {
    for option in ["--check-claim=--", "--freeze-commit=--", "--fre=--"] {
        let (code, out, err) = ended(&["missing.json", option]);
        assert_eq!((code, out.as_str()), (2, ""), "{option}");
        assert!(
            err.starts_with("validate_contract: cannot read missing.json"),
            "{option}: {err}"
        );
    }
    let (code, _, err) = ended(&["missing.json", "--frozen=--", "--freeze-commit", "c"]);
    assert_eq!(code, 2);
    assert!(
        err.ends_with("argument --freeze-commit: not allowed with argument --frozen\n"),
        "{err}"
    );
}

#[test]
fn a_full_commit_id_passes_the_syntax_check_and_other_spellings_are_refused() {
    let ended_with = |commit: &str| {
        ended(&[
            "missing.json",
            "--root",
            ".",
            "--project",
            "p",
            "--freeze-commit",
            commit,
        ])
    };
    let refused = "validate_contract: --freeze-commit takes the full id of the freeze commit";
    for commit in [
        "a".repeat(40),
        "b".repeat(64),
        format!("{}\n", "c".repeat(40)),
    ] {
        let (code, _, err) = ended_with(&commit);
        assert_eq!(code, 2);
        assert!(
            err.starts_with("validate_contract: cannot read missing.json"),
            "{commit:?}: {err}"
        );
    }
    for commit in [
        "a".repeat(39),
        "a".repeat(41),
        "A".repeat(40),
        format!("{}\n\n", "a".repeat(40)),
    ] {
        let (code, _, err) = ended_with(&commit);
        assert_eq!(code, 2);
        assert!(err.starts_with(refused), "{commit:?}: {err}");
    }
}
