use std::ffi::OsString;
use std::io::{self, Write};

use super::{BUFFERED, encoded, escapes, installed, rendered, settled, validate, written};
use crate::chaos_contract::{Arguments, run};
use crate::json::{self, Text, Value};
use crate::paths::tests::Scratch;

#[test]
fn the_claim_renders_from_the_project_file_as_it_stands_at_the_render() {
    let top = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let ledger = std::fs::read_to_string(top.join("chaos/ledger.json")).expect("the ledger");
    let Value::Object(doc) = json::parse(&ledger).expect("JSON") else {
        panic!("an object");
    };
    let first = std::fs::read_to_string(top.join("chaos/project.yaml")).expect("the project");
    let scratch = Scratch::new("chaos-contract-entry");
    let project = scratch.0.join("project.yaml");
    std::fs::write(&project, &first).expect("the first project text");
    let args = Arguments {
        project: Some(Text::from(project.to_str().expect("a UTF-8 path"))),
        ..Arguments::default()
    };
    let (checker, _) = validate(args, doc, &Vec::new()).expect("no refusal");
    let planted = "- The copy differs from production: a planted difference\n";
    let before = rendered(&checker).expect("a claim").to_string();
    assert!(!before.contains(planted));
    let key = "differs_from_production:\n";
    let second = first.replacen(key, &format!("{key}  - a planted difference\n"), 1);
    assert_ne!(second, first);
    std::fs::write(&project, second).expect("the second project text");
    assert!(
        rendered(&checker)
            .expect("a claim")
            .to_string()
            .contains(planted)
    );
    std::fs::remove_file(&project).expect("the project leaves");
    assert_eq!(
        rendered(&checker)
            .expect_err("no project")
            .line()
            .to_string(),
        format!(
            "validate_contract: the check itself failed and decided nothing: FileNotFoundError: \
             [Errno 2] No such file or directory: '{}'",
            project.display()
        )
    );
}

fn ended(args: &[&str]) -> (u8, String, String) {
    ended_in(args, &[])
}

fn ended_in(args: &[&str], environ: &[(&str, &str)]) -> (u8, String, String) {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let environ = environ
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run("validate_contract.py", &args, &environ, &mut out, &mut err);
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("UTF-8");
    (code, text(out), text(err))
}

/// A stream whose every write fails with the error number 28.
struct Full;

impl Write for Full {
    fn write(&mut self, _: &[u8]) -> io::Result<usize> {
        Err(io::Error::from_raw_os_error(28))
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const REQUIRED: &str =
    "validate_contract.py: error: the following arguments are required: ledger\n";

#[test]
fn the_usage_wraps_at_the_columns_of_the_environment() {
    let pad = " ".repeat(28);
    let narrow = "usage: validate_contract.py\n       [-h]\n       [--root ROOT]\n       [--project PROJECT]\n       \
                  [--receipts RECEIPTS]\n       [--build BUILD]\n       [--freeze-commit FULL-ID | --frozen FROZEN]\n       \
                  [--claim | --check-claim FILE]\n       ledger\n";
    let default = format!(
        "usage: validate_contract.py [-h] [--root ROOT] [--project PROJECT]\n{pad}[--receipts RECEIPTS] [--build BUILD]\n\
         {pad}[--freeze-commit FULL-ID | --frozen FROZEN]\n{pad}[--claim | --check-claim FILE]\n{pad}ledger\n"
    );
    for (columns, usage) in [
        ("20", narrow.to_owned()),
        (
            "40",
            format!(
                "usage: validate_contract.py [-h]\n{pad}[--root ROOT]\n{pad}[--project PROJECT]\n{pad}[--receipts RECEIPTS]\n\
                 {pad}[--build BUILD]\n{pad}[--freeze-commit FULL-ID | --frozen FROZEN]\n{pad}[--claim | --check-claim FILE]\n\
                 {pad}ledger\n"
            ),
        ),
        (
            "60",
            format!(
                "usage: validate_contract.py [-h] [--root ROOT]\n{pad}[--project PROJECT]\n{pad}[--receipts RECEIPTS]\n\
                 {pad}[--build BUILD]\n{pad}[--freeze-commit FULL-ID | --frozen FROZEN]\n{pad}[--claim | --check-claim FILE]\n\
                 {pad}ledger\n"
            ),
        ),
        (
            "100",
            format!(
                "usage: validate_contract.py [-h] [--root ROOT] [--project PROJECT] [--receipts RECEIPTS]\n\
                 {pad}[--build BUILD] [--freeze-commit FULL-ID | --frozen FROZEN]\n{pad}[--claim | --check-claim FILE]\n\
                 {pad}ledger\n"
            ),
        ),
        (
            "200",
            "usage: validate_contract.py [-h] [--root ROOT] [--project PROJECT] [--receipts RECEIPTS] [--build BUILD] \
             [--freeze-commit FULL-ID | --frozen FROZEN] [--claim | --check-claim FILE] ledger\n"
                .to_owned(),
        ),
        ("x", default.clone()),
        ("0", default.clone()),
    ] {
        let (code, out, err) = ended_in(&[], &[("COLUMNS", columns)]);
        assert_eq!((code, out.as_str()), (2, ""), "{columns}");
        assert_eq!(err, format!("{usage}{REQUIRED}"), "{columns}");
    }
    let (_, _, err) = ended(&[]);
    assert_eq!(err, format!("{default}{REQUIRED}"));
}

const HELP_AT_80: &str = r"usage: validate_contract.py [-h] [--root ROOT] [--project PROJECT]
                            [--receipts RECEIPTS] [--build BUILD]
                            [--freeze-commit FULL-ID | --frozen FROZEN]
                            [--claim | --check-claim FILE]
                            ledger

Validate a chaos campaign contract and render its readiness claim.

positional arguments:
  ledger

optional arguments:
  -h, --help            show this help message and exit
  --root ROOT           repository root: check judge scripts, receipt digests
                        and frozen paths against the tree
  --project PROJECT     chaos/project.yaml
  --receipts RECEIPTS   directory of judge and probe receipts: check every
                        status against them
  --build BUILD         full digest of the build now on the copy, as the
                        harness records it: a status about another build is a
                        finding

freeze:
  --freeze-commit FULL-ID
                        compare rows and frozen paths with this commit, which
                        the owner names by its full id
  --frozen FROZEN       compare rows with a saved copy of the frozen ledger

claim:
  --claim               print READINESS.md for a valid contract
  --check-claim FILE    report a READINESS.md that differs from what --claim
                        prints
";

const HELP_AT_10: &str = r"usage: validate_contract.py
       [-h]
       [--root ROOT]
       [--project PROJECT]
       [--receipts RECEIPTS]
       [--build BUILD]
       [--freeze-commit FULL-ID | --frozen FROZEN]
       [--claim | --check-claim FILE]
       ledger

Validate a
chaos
campaign
contract
and render
its
readiness
claim.

positional arguments:
  ledger

optional arguments:
  -h, --help
    show this
    help
    message and
    exit
  --root ROOT
    repository
    root: check
    judge
    scripts,
    receipt
    digests and
    frozen
    paths
    against the
    tree
  --project PROJECT
    chaos/proje
    ct.yaml
  --receipts RECEIPTS
    directory
    of judge
    and probe
    receipts:
    check every
    status
    against
    them
  --build BUILD
    full digest
    of the
    build now
    on the
    copy, as
    the harness
    records it:
    a status
    about
    another
    build is a
    finding

freeze:
  --freeze-commit FULL-ID
    compare
    rows and
    frozen
    paths with
    this
    commit,
    which the
    owner names
    by its full
    id
  --frozen FROZEN
    compare
    rows with a
    saved copy
    of the
    frozen
    ledger

claim:
  --claim
    print READI
    NESS.md for
    a valid
    contract
  --check-claim FILE
    report a RE
    ADINESS.md
    that
    differs
    from what
    --claim
    prints
";

#[test]
fn the_help_at_the_default_width_and_at_ten_columns_is_python_s() {
    let (code, out, err) = ended_in(&["-h"], &[]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(out, HELP_AT_80);
    let (code, out, err) = ended_in(&["-h"], &[("COLUMNS", "10")]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(out, HELP_AT_10);
}

#[test]
fn the_help_wraps_at_thirty_columns() {
    let (code, out, err) = ended_in(&["-h"], &[("COLUMNS", "30")]);
    assert_eq!((code, err.as_str()), (0, ""));
    let recorded = "usage: validate_contract.py\n       [-h] [--root ROOT]\n       [--project PROJECT]\n       \
                    [--receipts RECEIPTS]\n       [--build BUILD]\n       [--freeze-commit FULL-ID | --frozen FROZEN]\n       \
                    [--claim | --check-claim FILE]\n       ledger\n\nValidate a chaos campaign\ncontract and render its\n\
                    readiness claim.\n\npositional arguments:\n  ledger\n\noptional arguments:\n  -h, --help\n        show this help\n        \
                    message and exit\n  --root ROOT\n        repository root:\n        check judge scripts,\n        receipt digests and\n        \
                    frozen paths against\n        the tree\n  --project PROJECT\n        chaos/project.yaml\n  --receipts RECEIPTS\n        \
                    directory of judge\n        and probe receipts:\n        check every status\n        against them\n  --build BUILD\n        \
                    full digest of the\n        build now on the\n        copy, as the harness\n        records it: a status\n        \
                    about another build\n        is a finding\n\nfreeze:\n  --freeze-commit FULL-ID\n        compare rows and\n        \
                    frozen paths with\n        this commit, which\n        the owner names by\n        its full id\n  --frozen FROZEN\n        \
                    compare rows with a\n        saved copy of the\n        frozen ledger\n\nclaim:\n  --claim\n        print READINESS.md\n        \
                    for a valid contract\n  --check-claim FILE\n        report a\n        READINESS.md that\n        differs from what\n        \
                    --claim prints\n";
    assert_eq!(out, recorded);
}

#[test]
fn an_exclusive_pair_is_refused_at_its_place_in_the_command_line() {
    let decided = "validate_contract: the check itself failed and decided nothing: IndexError: string index out of range\n";
    for (args, line) in [
        (
            &["--frozen", "f", "--freeze-commit"][..],
            "validate_contract.py: error: argument --freeze-commit: expected one argument\n",
        ),
        (
            &["--frozen", "f", "--freeze-commit", "c", "--root"][..],
            "validate_contract.py: error: argument --freeze-commit: not allowed with argument --frozen\n",
        ),
        (
            &["--check-claim", "x", "--claim=y"][..],
            "validate_contract.py: error: argument --claim: ignored explicit argument 'y'\n",
        ),
        (
            &["--frozen", "f", "--fr", "--freeze-commit", "c"][..],
            "validate_contract.py: error: ambiguous option: --fr could match --freeze-commit, --frozen\n",
        ),
        (
            &["--claim", "--root", "--che", "x"][..],
            "validate_contract.py: error: argument --root: expected one argument\n",
        ),
        (
            &["--frozen", "f", "--", "--freeze-commit", "c"][..],
            "validate_contract.py: error: unrecognized arguments: c\n",
        ),
        (
            &["--free", "c", "--froz", "f", "--bogus"][..],
            "validate_contract.py: error: argument --frozen: not allowed with argument --freeze-commit\n",
        ),
        (
            &["--cl", "--che=x"][..],
            "validate_contract.py: error: argument --check-claim: not allowed with argument --claim\n",
        ),
        (
            &["-h=", "--frozen", "f", "--freeze-commit", "c"][..],
            decided,
        ),
        (&["-h="][..], decided),
        (&["-h=", "l.json"][..], decided),
        (
            &["--frozen", "f", "--freeze-commit", "c", "-h="][..],
            "validate_contract.py: error: argument --freeze-commit: not allowed with argument --frozen\n",
        ),
        (
            &["--help=", "-h="][..],
            "validate_contract.py: error: argument -h/--help: ignored explicit argument ''\n",
        ),
        (
            &["-hh="][..],
            "validate_contract.py: error: argument -h/--help: ignored explicit argument '='\n",
        ),
        (
            &["--claim=\u{323b0}"][..],
            "validate_contract.py: error: argument --claim: ignored explicit argument '\\U000323b0'\n",
        ),
        (
            &["--help=\u{378}x"][..],
            "validate_contract.py: error: argument -h/--help: ignored explicit argument '\\u0378x'\n",
        ),
    ] {
        let (code, out, err) = ended(args);
        assert_eq!((code, out.as_str()), (2, ""), "{args:?}");
        let last = err.split_inclusive('\n').next_back().unwrap_or_default();
        assert_eq!(last, line, "{args:?}");
        assert_eq!(err.starts_with("usage: "), line != decided, "{args:?}");
    }
}

#[test]
fn a_failed_write_ends_as_the_script_does_by_its_length() {
    let ignored = "Exception ignored in: <_io.TextIOWrapper name='<stdout>' mode='w' encoding='utf-8'>\n\
                   OSError: [Errno 28] No space left on device\n";
    let mut err = Vec::new();
    let code = run(
        "validate_contract.py",
        &[OsString::from("-h")],
        &Vec::new(),
        &mut Full,
        &mut err,
    );
    assert_eq!(
        (code, String::from_utf8(err).expect("UTF-8").as_str()),
        (120, ignored)
    );
    let mut err = Vec::new();
    let short = vec![b'a'; BUFFERED - 1];
    assert_eq!(written(&mut Full, &mut err, &short, 1).ok(), Some(120));
    assert_eq!(String::from_utf8(err).expect("UTF-8"), ignored);
    let mut err = Vec::new();
    let refusal = written(&mut Full, &mut err, &vec![b'a'; BUFFERED], 1).expect_err("refused");
    assert_eq!(
        refusal.line().to_string(),
        "validate_contract: the check itself failed and decided nothing: OSError: [Errno 28] No space left on device"
    );
    assert!(err.is_empty());
    let code = run(
        "validate_contract.py",
        &[],
        &Vec::new(),
        &mut Vec::new(),
        &mut Full,
    );
    assert_eq!(code, 120);
}

#[test]
fn a_claim_with_a_surrogate_is_written_or_refused_by_the_locale() {
    let claim = |codes: &[u32]| {
        let opening = "# Readiness claim: K".chars().map(u32::from);
        Text::from_code_points(opening.chain(codes.iter().copied()).chain([u32::from('S')]))
            .expect("code points")
    };
    let refused = |codes: &[u32], escapes: bool| {
        let refusal = encoded(&claim(codes), escapes).expect_err("refused");
        refusal.line().to_string()
    };
    let lead = "validate_contract: the check itself failed and decided nothing: UnicodeEncodeError: 'utf-8' codec can't encode";
    assert_eq!(
        encoded(&claim(&[0xDC80]), true).ok(),
        Some(b"# Readiness claim: K\x80S".to_vec())
    );
    assert_eq!(
        refused(&[0xDC80], false),
        format!("{lead} character '\\udc80' in position 20: surrogates not allowed")
    );
    for escapes in [true, false] {
        assert_eq!(
            refused(&[0xD800], escapes),
            format!("{lead} character '\\ud800' in position 20: surrogates not allowed")
        );
    }
    assert_eq!(
        refused(&[0xDC80, 0xD800], true),
        format!("{lead} character '\\ud800' in position 21: surrogates not allowed")
    );
    assert_eq!(
        refused(&[0xDC80, 0xD800], false),
        format!("{lead} characters in position 20-21: surrogates not allowed")
    );
    let environ = |pairs: &[(&str, &str)]| {
        pairs
            .iter()
            .map(|(name, value)| (OsString::from(name), OsString::from(value)))
            .collect()
    };
    for (pairs, escaping) in [
        (&[][..], true),
        (&[("LC_ALL", "C.UTF-8")][..], true),
        (&[("LC_ALL", "C")][..], true),
        (&[("LC_ALL", "POSIX")][..], true),
        (&[("LC_ALL", "xx_YY.UTF-8")][..], true),
        (&[("LANG", "xx_YY.UTF-8")][..], true),
        (&[("LC_ALL", "C"), ("LANG", "en_US.UTF-8")][..], true),
        (
            &[("LC_ALL", ""), ("LC_CTYPE", "C"), ("LANG", "en_US.UTF-8")][..],
            true,
        ),
    ] {
        assert_eq!(escapes(&environ(pairs)), escaping, "{pairs:?}");
    }
    let named =
        |name: &str, installed: bool| settled(Some(std::ffi::OsStr::new(name)), |_| installed);
    for name in ["en_US.UTF-8", "C.UTF8", "en_US.ISO-8859-1"] {
        assert!(!named(name, true), "{name}");
        assert!(named(name, false), "{name}");
    }
    for name in ["C", "POSIX", "C.UTF-8", "C.utf8", "UTF-8"] {
        assert!(named(name, true), "{name}");
    }
    assert!(settled(None, |_| true));
    assert!(!installed(std::ffi::OsStr::new("xx_YY.UTF-8")));
    assert!(installed(std::ffi::OsStr::new("C")));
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
