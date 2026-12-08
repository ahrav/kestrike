#![cfg(target_os = "linux")]
//! These tests compare `quint-check cases` with `quint/check.py` run by the host's `python3`: the
//! listing equals the script's `cases()` member by member, and a case the script refuses ends the
//! listing with the script's sentence and exit 2.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use kestrike_tools::json::{self, Value};
use kestrike_tools::temp_dir::make_temp_dir;

use crate::scratch_support::scratch_root;

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");

/// The fields of the script's `Case`, in their order, then `inputs` and `module`.
const FIELDS: [&str; 18] = [
    "name",
    "command",
    "settings",
    "invariant",
    "temporal",
    "extra",
    "expected",
    "lasso",
    "family",
    "recipe",
    "mutations",
    "step",
    "trace",
    "depth",
    "after",
    "deadline",
    "inputs",
    "module",
];

const VARS: &str = "\
import importlib.util, json, pathlib, sys
path = pathlib.Path(sys.argv[1])
spec = importlib.util.spec_from_file_location('runner', path)
runner = sys.modules['runner'] = importlib.util.module_from_spec(spec)
spec.loader.exec_module(runner)
source = path.resolve().parent
def projected(case):
    if case.family != 'join':
        return None
    try:
        return runner.join_checks.projection(case)[1]['module']
    except ValueError:
        return None
listed = [{**vars(case), 'inputs': runner.inputs(case, source), 'module': projected(case)}
          for case in runner.cases()]
print(json.dumps(listed))
";

/// The line of `quint/check.py` that declares the case `progress`.
const PROGRESS: &str = "    yield Case(\"progress\", temporal=\"progress\")\n";

/// `PROGRESS` with a depth on a violation, which the script's `Case` refuses.
const REFUSED: &str =
    "    yield Case(\"progress\", temporal=\"progress\", depth=3, expected=\"violation\")\n";

fn tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("the checkout's top resolves")
}

/// `Scratch` owns a directory under the scratch root. On drop, `Scratch` attempts recursive removal
/// and ignores errors.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `copied` makes a scratch top whose `quint` holds a copy of each file of the checkout's `quint` and
/// whose `crates` links to the checkout's `crates`, where the script's replay inputs read their
/// committed traces.
fn copied() -> Scratch {
    let root = scratch_root()
        .canonicalize()
        .expect("the scratch root resolves");
    let top = Scratch(make_temp_dir("quint-cases-", &root).expect("the scratch directory is made"));
    fs::create_dir(top.0.join("quint")).expect("quint is made");
    std::os::unix::fs::symlink(tree().join("crates"), top.0.join("crates"))
        .expect("the link to the committed traces is made");
    for entry in fs::read_dir(tree().join("quint")).expect("quint reads") {
        let entry = entry.expect("the entry reads");
        if entry.file_type().expect("the entry's type reads").is_file() {
            fs::copy(entry.path(), top.0.join("quint").join(entry.file_name()))
                .expect("the file is copied");
        }
    }
    top
}

fn ran(command: &mut Command) -> Output {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("the command runs")
}

fn cases(top: &Path, operands: &[&str]) -> Output {
    ran(Command::new(BINARY)
        .arg(top)
        .args(["quint-check", "cases"])
        .args(operands))
}

fn array(text: &[u8]) -> Vec<Value> {
    let text = std::str::from_utf8(text).expect("the listing is text");
    match json::parse(text).expect("the listing parses") {
        Value::Array(cases) => cases,
        other => panic!("the listing is an array: {other:?}"),
    }
}

/// `VARS` reads each case's attributes by `vars(case)`, so a member that the listing drops, adds or
/// moves fails the key-list assertion for that case, and a value mismatch names the case and the
/// member.
#[test]
fn the_listing_holds_the_script_s_cases_member_by_member() {
    let listing = cases(&tree(), &[]);
    assert_eq!(listing.status.code(), Some(0), "{listing:?}");
    assert!(listing.stderr.is_empty(), "{listing:?}");
    let script = ran(Command::new("python3")
        .args(["-I", "-B", "-c", VARS])
        .arg(tree().join("quint/check.py")));
    assert_eq!(script.status.code(), Some(0), "{script:?}");
    let (listed, made) = (array(&listing.stdout), array(&script.stdout));
    assert_eq!(listed.len(), made.len());
    let modules = made
        .iter()
        .filter(
            |case| matches!(case, Value::Object(case) if case.get("module") != Some(&Value::Null)),
        )
        .count();
    assert!(modules > 0, "a join case names its projection module");
    for (at, (listed, made)) in listed.iter().zip(&made).enumerate() {
        let (Value::Object(listed), Value::Object(made)) = (listed, made) else {
            panic!("case {at} is an object on both sides");
        };
        let keys = |case: &json::Object| {
            case.iter()
                .map(|(key, _)| key.to_str().expect("a key is text").to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(listed), FIELDS, "case {at}");
        assert_eq!(keys(made), FIELDS, "case {at}");
        for field in FIELDS {
            assert_eq!(
                listed.get(field),
                made.get(field),
                "case {at}, {:?}, member {field}",
                made.get("name")
            );
        }
    }
}

#[test]
fn a_refused_case_ends_the_listing_with_the_script_s_sentence_and_exit_2() {
    let top = copied();
    let listing = cases(&top.0, &[]);
    assert_eq!(listing.status.code(), Some(0), "{listing:?}");
    let script = top.0.join("quint/check.py");
    let text = fs::read_to_string(&script).expect("the script reads");
    assert_eq!(text.matches(PROGRESS).count(), 1);
    fs::write(&script, text.replace(PROGRESS, REFUSED)).expect("the script is written");
    let sentence = "progress: a depth applies only to a passing check\n";
    let listing = cases(&top.0, &[]);
    assert_eq!(listing.status.code(), Some(2), "{listing:?}");
    assert!(listing.stdout.is_empty(), "{listing:?}");
    assert_eq!(String::from_utf8_lossy(&listing.stderr), sentence);
    let run = ran(Command::new("python3")
        .arg(&script)
        .args(["--quint", "quint"]));
    assert_eq!(run.status.code(), Some(1), "{run:?}");
    let error = String::from_utf8_lossy(&run.stderr);
    assert!(
        error.ends_with(&format!("\nValueError: {sentence}")),
        "{error}"
    );
}

#[test]
fn a_setting_that_inputs_refuses_ends_the_listing_with_the_script_s_sentence_and_exit_2() {
    let top = copied();
    let script = top.0.join("quint/check.py");
    let text = fs::read_to_string(&script).expect("the script reads");
    assert_eq!(text.matches(PROGRESS).count(), 1);
    let unknown =
        "    yield Case(\"progress\", temporal=\"progress\", settings={\"NOPE\": \"1\"})\n";
    fs::write(&script, text.replace(PROGRESS, unknown)).expect("the script is written");
    let listing = cases(&top.0, &[]);
    assert_eq!(listing.status.code(), Some(2), "{listing:?}");
    assert!(listing.stdout.is_empty(), "{listing:?}");
    assert_eq!(
        String::from_utf8_lossy(&listing.stderr),
        "progress: settings ['NOPE'] name no session constant\n"
    );
}

#[test]
fn an_operand_behind_cases_ends_2_with_one_line() {
    let listing = cases(&tree(), &["--case", "typecheck"]);
    assert_eq!(listing.status.code(), Some(2), "{listing:?}");
    assert!(listing.stdout.is_empty(), "{listing:?}");
    assert_eq!(
        String::from_utf8_lossy(&listing.stderr),
        "quint-check: error: cases takes no operands\n"
    );
}
