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
