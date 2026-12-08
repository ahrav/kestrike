use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use super::{Evidence, Lane, derive, receipt as composed};
use crate::environ::Environ;
use crate::genmc::command::command;
use crate::genmc::identity::tests::{
    Ended, Places, RECORDED_SCRIPT, argument, at, bytes, denies, ended, entry_blob, items, members,
    one_line, place, relative, utf8,
};
use crate::json::{self, Object, Value};
use crate::paths::tests::{Scratch, private_dir};
use crate::python::hexdigest;
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("judgment_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

fn head() -> &'static Object {
    members(at(&RECORDED, "recorded"))
}

fn rows() -> impl Iterator<Item = &'static Object> {
    items(at(&RECORDED, "rows")).iter().map(members)
}

fn row(name: &str) -> &'static Object {
    rows()
        .find(|row| utf8(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the document records the row {name}"))
}

/// `files` is the shared top of the document with the row's edits: an edit replaces a file's spec, and
/// `null` removes the file.
fn files(row: &Object) -> Vec<(&Text, &Value)> {
    let mut files: Vec<(&Text, &Value)> = members(at(head(), "top"))
        .iter()
        .map(|(name, spec)| (name, spec))
        .collect();
    for (name, spec) in members(at(row, "edits")).iter() {
        files.retain(|(kept, _)| *kept != name);
        if !matches!(spec, Value::Null) {
            files.push((name, spec));
        }
    }
    files.sort_unstable_by(|left, right| left.0.cmp(right.0));
    files
}

/// `Run` records a row's outcome: the exit and streams, the bytes of `report.json` and `receipt.json`
/// where each is a regular file, and whether the row's probe file stands.
struct Run {
    ended: Ended,
    report: Option<Vec<u8>>,
    receipt: Option<Vec<u8>>,
    probed: bool,
    kept: bool,
    places: Places,
    _scratch: Scratch,
}

fn written(path: &Path) -> Option<Vec<u8>> {
    let status = fs::symlink_metadata(path).ok()?;
    status.is_file().then(|| {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .expect("the file's mode is set");
        fs::read(path).expect("the written file reads")
    })
}

/// `listing` is each entry under `directory` by its name's bytes, with a file's bytes, a link's target
/// or a directory's own listing. `listing` returns `None` where `fs::read_dir(directory)` fails.
fn listing(directory: &Path) -> Option<Vec<(Vec<u8>, String)>> {
    let entries = fs::read_dir(directory).ok()?;
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry.expect("the directory lists");
        let path = entry.path();
        let kind = fs::symlink_metadata(&path).expect("the entry has a status");
        let shown = if kind.is_symlink() {
            format!("link {:?}", fs::read_link(&path).expect("the link reads"))
        } else if kind.is_dir() {
            format!("directory {:?}", listing(&path))
        } else {
            format!("file {:?}", fs::read(&path).ok())
        };
        found.push((entry.file_name().into_vec(), shown));
    }
    found.sort_unstable();
    Some(found)
}

fn aside(listing: Vec<(Vec<u8>, String)>) -> Vec<(Vec<u8>, String)> {
    let outputs: [&[u8]; 2] = [b"report.json", b"receipt.json"];
    listing
        .into_iter()
        .filter(|(name, shown)| !(outputs.contains(&name.as_slice()) && shown.starts_with("file ")))
        .collect()
}

fn placed(row: &Object) -> Option<(Scratch, PathBuf, Places)> {
    let scratch = Scratch::new("genmc-judgment");
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let places = Places::new(&top);
    let mut denied = true;
    for (name, spec) in files(row) {
        let name = PathBuf::from(name.to_os().expect("a file name stands for bytes"));
        let path = top.join(relative(&name).expect("a recorded file name is relative"));
        place(&path, spec, &places);
        denied &= denies(&path, spec);
    }
    denied.then_some((scratch, top, places))
}

fn environ_of(row: &Object, places: &Places) -> Environ {
    members(at(row, "env"))
        .iter()
        .map(|(name, value)| {
            (
                OsString::from(name.to_str().expect("a name is UTF-8")),
                OsString::from_vec(places.expand(utf8(value).as_bytes(), false)),
            )
        })
        .collect()
}

fn entered(row: &Object) -> Option<Run> {
    let (scratch, top, places) = placed(row)?;
    let evidence = top.join(utf8(at(row, "evidence")));
    let before = listing(&evidence).map(aside);
    let args: Vec<OsString> = items(at(row, "args"))
        .iter()
        .map(|arg| OsString::from_vec(argument(arg, &places)))
        .collect();
    let environ = environ_of(row, &places);
    let run = || {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let exit = command(&top, &args, &environ, &mut stdout, &mut stderr);
        Ended {
            exit,
            stdout,
            stderr,
        }
    };
    let cwd = row.get("cwd").map(|cwd| {
        PathBuf::from(OsString::from_vec(
            places.expand(utf8(cwd).as_bytes(), false),
        ))
    });
    let umask = row.get("umask").map(|mask| {
        let Value::Integer(mask) = mask else {
            panic!("a row's umask is an integer");
        };
        mask.to_string()
            .parse::<libc::mode_t>()
            .expect("a umask fits")
    });
    let ended = if cwd.is_some() || umask.is_some() {
        let inside = || {
            // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds its
            // own working directory and umask.
            let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
            assert_eq!(unshared, 0, "{}", std::io::Error::last_os_error());
            if let Some(cwd) = &cwd {
                std::env::set_current_dir(cwd).expect("the thread enters its directory");
            }
            if let Some(mask) = umask {
                // SAFETY: `umask` takes no pointer and sets the mask of this thread's own `fs`.
                unsafe { libc::umask(mask) };
            }
            run()
        };
        std::thread::scope(|scope| scope.spawn(inside).join().expect("the command returns"))
    } else {
        run()
    };
    let after = listing(&evidence).map(aside);
    Some(Run {
        ended,
        report: written(&evidence.join("report.json")),
        receipt: written(&evidence.join("receipt.json")),
        probed: top.join("started").exists(),
        kept: before == after,
        places,
        _scratch: scratch,
    })
}

/// `Outcome` holds an observed or a recorded end of a row.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    ended: Ended,
    report: Option<Vec<u8>>,
    receipt: Option<Vec<u8>>,
}

fn digested(value: &Value, top: &Path) -> Value {
    match value {
        Value::String(text) => match text.to_str().and_then(|text| text.strip_prefix("{sha256 ")) {
            Some(path) => {
                let path = path
                    .strip_suffix('}')
                    .expect("a digest's placeholder ends in a brace");
                let digest = fs::read(top.join(path)).map_or_else(
                    |error| format!("{path} does not read: {error}"),
                    |bytes| hexdigest(&bytes),
                );
                Value::String(digest.into())
            }
            None => value.clone(),
        },
        other => other.clone(),
    }
}

/// `receipt` rebuilds the recorded receipt's `inputs` from the document's shared inputs: it removes the
/// row's `missing` keys, applies its `changed` entries, and replaces each `{sha256 <path>}` value with
/// the SHA-256 digest of the file under `places.top()`.
fn receipt(recorded: &Value, inputs: &Object, places: &Places) -> Option<Vec<u8>> {
    if matches!(recorded, Value::Null) {
        return None;
    }
    let text = String::from_utf8(bytes(recorded, places, true)).expect("a receipt is UTF-8");
    let Value::Object(mut receipt) = json::parse(&text).expect("a receipt is JSON") else {
        panic!("a receipt is an object");
    };
    let mut layout = json::indented_by_nonfinite(&Value::Object(receipt.clone()), 2);
    layout.push('\n');
    assert_eq!(
        layout, text,
        "the crate writes the recorded receipt's bytes"
    );
    let mut shared = members(at(head(), "inputs")).clone();
    for missing in items(at(inputs, "missing")) {
        shared = shared.without(utf8(missing));
    }
    for (name, digest) in members(at(inputs, "changed")).iter() {
        shared.insert(name.clone(), digest.clone());
    }
    let mut digests = Object::new();
    for (name, digest) in shared.iter() {
        digests.insert(name.clone(), digested(digest, places.top()));
    }
    receipt.insert("inputs", Value::Object(digests));
    let mut text = json::indented_by_nonfinite(&Value::Object(receipt), 2);
    text.push('\n');
    Some(text.into_bytes())
}

fn recorded(outcome: &Object, inputs: Option<&Object>, places: &Places) -> Outcome {
    let written = members(at(outcome, "written"));
    let report = match at(written, "report.json") {
        Value::Null => None,
        report => Some(bytes(report, places, true)),
    };
    let receipt = inputs.and_then(|inputs| receipt(at(written, "receipt.json"), inputs, places));
    Outcome {
        ended: ended(outcome, places),
        report,
        receipt,
    }
}

/// `blanked` sets each reason of `value` that starts with `kept` to the empty text: the member `reason`
/// of a report, and the members `detail` and `selection.reason` of a receipt. It returns `None` where a
/// reason that is text starts otherwise.
fn blanked(value: &mut Value, kept: &str) -> Option<()> {
    let Value::Object(members) = value else {
        return Some(());
    };
    for key in ["reason", "detail", "selection"] {
        match members.get_mut(key) {
            Some(Value::String(reason)) => {
                if !reason.to_str()?.starts_with(kept) {
                    return None;
                }
                *reason = Text::from("");
            }
            Some(selection @ Value::Object(_)) => blanked(selection, kept)?,
            _ => {}
        }
    }
    Some(())
}

fn blanked_json(text: &[u8], kept: &str, line: bool) -> Option<Vec<u8>> {
    let mut value = json::parse(std::str::from_utf8(text).ok()?).ok()?;
    blanked(&mut value, kept)?;
    let mut text = if line {
        json::line_sorted(&value)
    } else {
        json::indented_by_nonfinite(&value, 2)
    };
    text.push('\n');
    Some(text.into_bytes())
}

/// `worded` returns `outcome` with `ended.stderr` cleared where it is empty or one line that starts
/// with `judge-genmc: ` and `kept`, and with the reasons that start with `kept` blanked in
/// `ended.stdout`, the report and the receipt.
fn worded(outcome: &Outcome, kept: &str) -> Option<Outcome> {
    let line = format!("judge-genmc: {kept}");
    let stderr = &outcome.ended.stderr;
    if !stderr.is_empty() && !one_line(stderr, line.as_bytes()) {
        return None;
    }
    let stdout = &outcome.ended.stdout;
    let stdout = if stdout.is_empty() {
        Vec::new()
    } else {
        blanked_json(stdout, kept, true)?
    };
    let report = match &outcome.report {
        Some(report) => Some(blanked_json(report, kept, false)?),
        None => None,
    };
    let receipt = match &outcome.receipt {
        Some(receipt) => Some(blanked_json(receipt, kept, false)?),
        None => None,
    };
    Some(Outcome {
        ended: Ended {
            exit: outcome.ended.exit,
            stdout,
            stderr: Vec::new(),
        },
        report,
        receipt,
    })
}

/// `form` writes `bytes` as the document records them: the top's path as `{top}`.
fn form(bytes: &[u8], places: &Places) -> Value {
    let top = places.top().as_os_str().as_bytes();
    let mut out = Vec::new();
    let mut rest = bytes;
    while let Some(at) = rest.windows(top.len()).position(|window| window == top) {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(b"{top}");
        rest = &rest[at + top.len()..];
    }
    out.extend_from_slice(rest);
    crate::genmc::identity::tests::content(out)
}

fn formed(run: &Run) -> Value {
    let places = &run.places;
    let mut entry = Object::new();
    entry.insert("exit", Value::Integer(u64::from(run.ended.exit).into()));
    entry.insert("stdout", form(&run.ended.stdout, places));
    entry.insert("stderr", form(&run.ended.stderr, places));
    let mut written = Object::new();
    written.insert(
        "report.json",
        run.report
            .as_deref()
            .map_or(Value::Null, |report| form(report, places)),
    );
    let mut inputs = Object::new();
    let receipt = run.receipt.as_deref().map_or(Value::Null, |receipt| {
        let Value::Object(mut receipt) =
            json::parse(std::str::from_utf8(receipt).expect("UTF-8")).expect("JSON")
        else {
            panic!("a receipt is an object");
        };
        let shared = members(at(head(), "inputs"));
        let top = places.top().as_os_str().as_bytes();
        let mut changed = Object::new();
        let Some(Value::Object(found)) = receipt.get("inputs") else {
            panic!("a receipt holds its inputs");
        };
        for (name, digest) in found.iter() {
            let named = name.to_str().expect("an input's name is UTF-8");
            let path = if named.contains('/') {
                named.to_owned()
            } else {
                format!("evidence/{named}")
            };
            let bytes = fs::read(places.top().join(&path)).unwrap_or_default();
            let placed =
                named == "report.json" || bytes.windows(top.len()).any(|window| window == top);
            let digest = if placed {
                Value::String(format!("{{sha256 {path}}}").into())
            } else {
                digest.clone()
            };
            if shared.get(named) != Some(&digest) {
                changed.insert(name.clone(), digest);
            }
        }
        let missing = shared
            .iter()
            .filter(|(name, _)| found.get_text(name).is_none());
        let missing = missing
            .map(|(name, _)| Value::String(name.clone()))
            .collect();
        inputs.insert("changed", Value::Object(changed));
        inputs.insert("missing", Value::Array(missing));
        receipt.insert("inputs", Value::String("{inputs}".into()));
        let mut text = json::indented_by_nonfinite(&Value::Object(receipt), 2);
        text.push('\n');
        form(text.as_bytes(), places)
    });
    written.insert("receipt.json", receipt);
    entry.insert("written", Value::Object(written));
    entry.insert("inputs", Value::Object(inputs));
    Value::Object(entry)
}

enum Replayed {
    Held,
    Failed(String),
    Unreplayed(String),
}

/// `edited_here` applies the edits of this document's head, which rename the program in the recorded
/// usage text.
fn edited_here(text: &[u8]) -> Vec<u8> {
    let mut text = String::from_utf8(text.to_vec()).expect("a usage text is UTF-8");
    for edit in items(at(head(), "edits")) {
        let pair = items(edit);
        text = text.replace(utf8(&pair[0]), utf8(&pair[1]));
    }
    text.into_bytes()
}

/// `replay` holds the entry to the row's recorded end outside the row's stated difference and its
/// standard error to the row's `line` where it records one. It returns `Held` only where `run.kept`
/// holds and the row's `probed`, where present, equals `run.probed`.
fn replay(row: &Object) -> Replayed {
    let name = utf8(at(row, "name"));
    let Some(run) = entered(row) else {
        return Replayed::Unreplayed(name.to_owned());
    };
    let places = &run.places;
    let entry = Outcome {
        ended: Ended {
            exit: run.ended.exit,
            stdout: run.ended.stdout.clone(),
            stderr: run.ended.stderr.clone(),
        },
        report: run.report.clone(),
        receipt: run.receipt.clone(),
    };
    let recorded = recorded(row, row.get("inputs").map(members), places);
    let kept = |key: &str| {
        String::from_utf8(places.expand(utf8(at(row, key)).as_bytes(), false)).expect("UTF-8")
    };
    let held = match row.get("differs").map(utf8) {
        None => entry == recorded,
        Some("u") => {
            let edited = Ended {
                exit: recorded.ended.exit,
                stdout: edited_here(&recorded.ended.stdout),
                stderr: edited_here(&recorded.ended.stderr),
            };
            entry.ended == edited && entry.report.is_none() && entry.receipt.is_none()
        }
        Some("t") => {
            recorded.ended.exit == 1
                && recorded.ended.stderr.starts_with(b"Traceback")
                && entry.ended.exit == 1
                && entry.ended.stdout == recorded.ended.stdout
                && one_line(&entry.ended.stderr, b"judge-genmc: ")
                && (entry.report.as_ref(), entry.receipt.as_ref())
                    == (recorded.report.as_ref(), recorded.receipt.as_ref())
        }
        Some("p" | "o") => {
            let stated = kept("kept");
            entry.ended.exit == recorded.ended.exit
                && entry.ended.stdout == recorded.ended.stdout
                && recorded.ended.stderr.starts_with(stated.as_bytes())
                && one_line(&entry.ended.stderr, stated.as_bytes())
                && entry.ended.stderr != recorded.ended.stderr
                && (entry.report.as_ref(), entry.receipt.as_ref())
                    == (recorded.report.as_ref(), recorded.receipt.as_ref())
        }
        Some("w") => {
            let stated = kept("kept");
            let (one, other) = (worded(&entry, &stated), worded(&recorded, &stated));
            one.is_some() && one == other
        }
        Some("v") => {
            let stated = members(at(row, "entry"));
            let stated = self::recorded(stated, stated.get("inputs").map(members), places);
            entry == stated && entry != recorded
        }
        Some(other) => panic!("a stated difference of letter {other}"),
    };
    let line = row
        .get("line")
        .is_none_or(|line| entry.ended.stderr == places.expand(utf8(line).as_bytes(), false));
    let probed = row
        .get("probed")
        .is_none_or(|probed| matches!(probed, Value::Bool(probed) if *probed == run.probed));
    if held && line && probed && run.kept {
        Replayed::Held
    } else {
        Replayed::Failed(format!("{name}: {}", json::line(&formed(&run))))
    }
}

fn replayed(case: &str) {
    let named: Vec<&Object> = rows().filter(|row| utf8(at(row, "case")) == case).collect();
    assert!(!named.is_empty(), "the document records rows of {case}");
    let mut failed = Vec::new();
    for row in named {
        match replay(row) {
            Replayed::Held => {}
            Replayed::Failed(why) => failed.push(why),
            Replayed::Unreplayed(name) => {
                let root = crate::ownership::real_uid() == 0;
                assert!(root, "the row {name} binds no planted mode outside root");
                println!(
                    "the row {name} is not replayed: its planted modes do not bind this process"
                );
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} rows fail:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

#[test]
fn a_case_manifest_named_through_a_symlinked_checkout_is_the_cases_own() {
    replayed("test_a_case_manifest_named_through_a_symlinked_checkout_is_the_cases_own");
}

#[test]
fn evidence_named_by_a_relative_path_is_judged_as_the_lane_recorded_it() {
    replayed("test_evidence_named_by_a_relative_path_is_judged_as_the_lane_recorded_it");
}

#[test]
fn complete_matching_runs_credit_every_case() {
    replayed("test_complete_matching_runs_credit_every_case");
}

#[test]
fn each_unusable_or_mismatched_run_is_refused() {
    replayed("test_each_unusable_or_mismatched_run_is_refused");
}

#[test]
fn a_pr_run_never_stands_in_for_the_scheduled_domain() {
    replayed("test_a_pr_run_never_stands_in_for_the_scheduled_domain");
}

#[test]
fn a_graph_from_another_run_is_refused() {
    replayed("test_a_graph_from_another_run_is_refused");
}

#[test]
fn thread_ends_and_blocked_joins_take_no_graph_node() {
    replayed("test_thread_ends_and_blocked_joins_take_no_graph_node");
}

#[test]
fn a_grace_control_credits_either_pinned_reader_check() {
    replayed("test_a_grace_control_credits_either_pinned_reader_check");
}

#[test]
fn drift_refuses_as_its_own_class_before_any_case_is_adjudicated() {
    replayed("test_drift_refuses_as_its_own_class_before_any_case_is_adjudicated");
}

#[test]
fn a_declared_file_with_a_lone_carriage_return_is_refused_beside_its_line_feed_and_crlf_controls() {
    replayed(
        "test_a_declared_file_with_a_lone_carriage_return_is_refused_beside_its_line_feed_and_crlf_controls",
    );
}

#[test]
fn another_command_environment_or_case_set_is_refused() {
    replayed("test_another_command_environment_or_case_set_is_refused");
}

#[test]
fn an_evidence_path_the_judge_cannot_read_is_refused_with_a_report() {
    replayed("test_an_evidence_path_the_judge_cannot_read_is_refused_with_a_report");
}

#[test]
fn a_receipt_input_the_judge_cannot_read_exits_2_without_a_report() {
    replayed("test_a_receipt_input_the_judge_cannot_read_exits_2_without_a_report");
}

#[test]
fn pins_outside_utf8_are_recorded_with_replacement_characters_and_refused() {
    replayed("test_pins_outside_utf8_are_recorded_with_replacement_characters_and_refused");
}

#[test]
fn cargo_configuration_that_shapes_the_build_is_refused() {
    replayed("test_cargo_configuration_that_shapes_the_build_is_refused");
}

#[test]
fn only_the_repository_lse_target_table_is_admitted() {
    replayed("test_only_the_repository_lse_target_table_is_admitted");
}

#[test]
fn pins_that_contradict_the_identity_are_refused_on_and_off_the_host() {
    replayed("test_pins_that_contradict_the_identity_are_refused_on_and_off_the_host");
}

#[test]
fn a_judgment_on_the_host_runs_and_hashes_only_the_provisioned_toolchain() {
    replayed("test_a_judgment_on_the_host_runs_and_hashes_only_the_provisioned_toolchain");
}

#[test]
fn the_judged_identity_must_still_match_the_declaration() {
    replayed("test_the_judged_identity_must_still_match_the_declaration");
}

#[test]
fn the_entry_holds_every_composed_row() {
    replayed("composed");
}

/// `CENSUS` gives the count of rows of each stated difference; `-` counts the rows with none.
const CENSUS: [(&str, usize); 7] = [
    ("-", 143),
    ("o", 6),
    ("p", 5),
    ("t", 5),
    ("u", 9),
    ("v", 6),
    ("w", 12),
];

const REFUSED: [&str; 2] = [
    " is a symbolic link out of the evidence directory",
    "the evidence holds an entry whose name is no UTF-8",
];

#[test]
fn the_document_names_its_recording_and_each_row_its_case_and_defect() {
    let head = head();
    assert_eq!(utf8(at(head, "commit")).len(), 40);
    assert_eq!(utf8(at(head, "release")), "3.9.25");
    assert_eq!(utf8(at(head, "locale")), "en_US.UTF-8");
    assert!(utf8(at(head, "command")).contains("--no-replace-objects"));
    let differs = members(at(head, "differs"));
    let cases: Vec<&str> = rows().map(|row| utf8(at(row, "case"))).collect();
    let mut census: Vec<(&str, usize)> = CENSUS.iter().map(|(letter, _)| (*letter, 0)).collect();
    let mut names = Vec::new();
    for row in rows() {
        let letter = row.get("differs").map_or("-", utf8);
        if letter != "-" {
            assert!(differs.get(letter).is_some(), "{letter:?}");
        }
        if letter == "v" {
            let stderr = utf8(at(members(at(row, "entry")), "stderr"));
            assert!(
                REFUSED.iter().any(|refused| stderr.contains(refused)),
                "{stderr}"
            );
        }
        census
            .iter_mut()
            .find(|(known, _)| *known == letter)
            .unwrap_or_else(|| panic!("a letter of the census, not {letter}"))
            .1 += 1;
        assert!(!utf8(at(row, "defect")).is_empty(), "{row:?}");
        names.push(utf8(at(row, "name")));
    }
    assert_eq!(census, CENSUS);
    assert_eq!(
        cases.iter().filter(|case| **case != "composed").count(),
        112
    );
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "each row has a name of its own");
}

#[test]
fn every_control_is_rejected_with_the_scripts_code_and_nothing_executed() {
    for (name, code) in [
        ("violation-passes", 1),
        ("positive-exits-42", 1),
        ("graph-of-another-case", 2),
        ("kernel-binding-weakened", 2),
        ("production-binding-weakened", 2),
    ] {
        let row = row(name);
        assert_eq!(
            u8::try_from(crate::genmc::identity::tests::count(at(row, "exit"))).ok(),
            Some(code),
            "{name}"
        );
        let receipt = utf8(at(members(at(row, "written")), "receipt.json"));
        let receipt = json::parse(receipt).expect("a receipt is JSON");
        assert_eq!(
            at(members(&receipt), "executed"),
            &Value::Array(Vec::new()),
            "{name}"
        );
        assert!(matches!(replay(row), Replayed::Held), "{name}");
    }
}

/// The identity check reads the recipe, and the receipt's inputs read it again to hash it, as the script
/// reads it twice: the receipt pairs the digest of a recipe changed between the reads with the credited
/// judgment.
#[test]
fn a_recipe_that_changes_between_its_check_and_its_digest_is_not_caught() {
    let row = row("credited");
    for changed in [false, true] {
        let (_scratch, top, places) = placed(row).expect("the credited row binds this process");
        let environ = environ_of(row, &places);
        let (toolchain, evidence) = (top.join("toolchain"), top.join("evidence"));
        let lane = Lane {
            top: &top,
            profile: "pr".as_ref(),
            toolchain: toolchain.as_os_str(),
            evidence: evidence.as_os_str(),
            environ: &environ,
        };
        let found = Evidence::new(lane.evidence).expect("the evidence lists");
        let ended = derive(&lane, &found).expect("the judgment ends");
        assert_eq!(ended.code, 0, "{:?}", ended.reason);
        let recipe = top.join("verification/genmc/provision.sh");
        let checked = fs::read(&recipe).expect("the recipe reads");
        if changed {
            fs::write(&recipe, b"#!/usr/bin/env bash\necho another\n")
                .expect("the recipe is rewritten");
        }
        let receipt =
            composed(&lane, &found, &Value::Null, &ended).expect("the receipt is composed");
        let inputs = members(at(&receipt, "inputs"));
        let digest = utf8(at(inputs, "verification/genmc/provision.sh"));
        assert_eq!(
            digest,
            hexdigest(&fs::read(&recipe).expect("the recipe reads"))
        );
        assert_eq!(digest == hexdigest(&checked), !changed);
    }
}

fn git(directory: &Path, args: &[&str], environ: &Environ) -> String {
    let output = Command::new("/usr/bin/git")
        .arg("-C")
        .arg(directory)
        .args(args)
        .env_clear()
        .envs(environ.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::null())
        .output()
        .expect("git starts");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("git prints UTF-8")
}

/// The revision is the object id of the commit that `HEAD` names, and `null` for a directory that
/// Git finds in no repository; `GIT_CEILING_DIRECTORIES` holds Git's search inside the scratch
/// directory.
#[test]
fn revision_names_the_commit_head_names_and_null_outside_a_repository() {
    let scratch = Scratch::new("genmc-revision");
    let root = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let (repository, outside) = (root.join("repository"), root.join("outside"));
    let unborn = root.join("unborn");
    for directory in [&repository, &outside, &unborn] {
        private_dir(directory).expect("the directory is made");
    }
    let environ: Environ = [
        ("PATH", OsString::from("/usr/bin:/bin")),
        ("HOME", root.clone().into_os_string()),
        ("GIT_CEILING_DIRECTORIES", root.clone().into_os_string()),
        ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
    ]
    .into_iter()
    .map(|(name, value)| (OsString::from(name), value))
    .collect();
    git(&repository, &["init", "-q"], &environ);
    git(&unborn, &["init", "-q"], &environ);
    let commit = [
        "-c",
        "user.name=judge",
        "-c",
        "user.email=judge@example.invalid",
    ];
    git(
        &repository,
        &[
            &commit[..],
            &["commit", "-q", "--allow-empty", "-m", "first"],
        ]
        .concat(),
        &environ,
    );
    let head = git(&repository, &["rev-parse", "HEAD"], &environ);
    let revision = super::revision(&repository, &environ).expect("git runs");
    assert_eq!(revision, Value::String(head.trim().into()));
    assert_eq!(
        super::revision(&outside, &environ).expect("git runs"),
        Value::Null
    );
    assert_eq!(
        super::revision(&unborn, &environ).expect("git runs"),
        Value::Null
    );
}

fn written_file(path: &Path, text: &str) {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made");
    std::io::Write::write_all(&mut file, text.as_bytes()).expect("the file is written");
}

fn run_of(case: &str, declared: &Value, top: &Path, base: &Path) -> Vec<(String, String)> {
    let evidence = base.join("evidence");
    let positive = utf8(at(members(declared), "expect")) == "positive";
    let head =
        "GenMC v0.19.0 (LLVM 22.1.8)\n*** Compilation complete.\n*** Transformation complete.\n";
    let mut files = Vec::new();
    if positive {
        let text = "*** Verification complete.\nNo errors were detected.\nNumber of complete executions explored: 3\n";
        files.push(("txt", format!("{head}{text}Total wall-clock time: 0.49s\n")));
        files.push(("exit", "0\n".to_owned()));
    } else {
        let check = &items(at(members(declared), "checks"))[0];
        let line = crate::genmc::case::check_line(top, declared, check)
            .expect("the check stands on one line");
        let file = crate::paths::name(utf8(at(members(declared), "file"))).to_owned();
        let text = format!(
            "{head}Error: Safety violation!\nEvent (0, 4) in graph:\n<-1, 0>:\n\t(0, 4): ERROR {file}:{line}\n\
             *** Verification unsuccesful.\nNumber of complete executions explored: 0\nTotal wall-clock time: 0.44s\n"
        );
        let node = format!(
            "\t\"(0, 4)\" [label=<ERROR <FONT COLOR=\"gray\"> {file}:{line}</FONT>>, tooltip=\"(0, 4)\"]"
        );
        files.push(("dot", format!("strict digraph {{\n{node}\n}}\n")));
        files.push(("txt", text));
        files.push(("exit", "42\n".to_owned()));
    }
    if let Some(Value::Array(called)) = members(declared).get("intrinsics") {
        let called: Vec<&str> = called.iter().map(utf8).collect();
        files.push(("intrinsics", format!("{}\n", called.join("\n"))));
    }
    let declaration = head_declaration(top);
    let package = utf8(at(&declaration, "package"));
    let manifest = top
        .join(Path::new(package).parent().expect("a package has a parent"))
        .join(format!("run-{case}/Cargo.toml"));
    let dot = evidence.join(format!("genmc-{case}.dot"));
    let argv = [
        base.join("toolchain/build/bin/genmc").display().to_string(),
        "-rc11".to_owned(),
        "--disable-estimation".to_owned(),
        format!("--dump-error-graph={}", dot.display()),
        manifest.display().to_string(),
    ];
    files.push(("argv", format!("{}\n", argv.join("\n"))));
    let rustc = base.join("rust/sysroot/bin/rustc");
    files.push((
        "env",
        format!(
            "CASE={case}\nRUSTUP_TOOLCHAIN=nightly-2026-07-27\nRUSTC={}\nRUSTC_WRAPPER=\nRUSTC_WORKSPACE_WRAPPER=\n",
            rustc.display()
        ),
    ));
    files
        .into_iter()
        .map(|(kind, text)| (format!("genmc-{case}.{kind}"), text))
        .collect()
}

fn head_declaration(top: &Path) -> Object {
    let text = fs::read_to_string(top.join("verification/genmc/expected.json"))
        .expect("the declaration reads");
    match json::parse(&text).expect("the declaration is JSON") {
        Value::Object(declared) => declared,
        other => panic!("the declaration is an object, not {other:?}"),
    }
}

#[test]
fn complete_matching_runs_credit_every_case_of_the_checkouts_own_top() {
    let top = fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .expect("the checkout resolves");
    let scratch = Scratch::new("genmc-checkout");
    let base = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let places = Places::new(&base);
    for (name, spec) in members(at(head(), "top")).iter() {
        let name = name.to_str().expect("a file name is UTF-8");
        if [
            "toolchain/build/",
            "toolchain/genmc-std/",
            "bin/",
            "rust/",
            "lib64/",
        ]
        .iter()
        .any(|at| name.starts_with(at))
        {
            place(&base.join(name), spec, &places);
        }
    }
    let record = bytes(
        at(members(at(head(), "top")), "evidence/identity.json"),
        &places,
        true,
    );
    let Value::Object(mut record) =
        json::parse(std::str::from_utf8(&record).expect("UTF-8")).expect("JSON")
    else {
        panic!("the record is an object");
    };
    let mut patches: Vec<PathBuf> = fs::read_dir(top.join("verification/genmc/patches"))
        .expect("the patches list")
        .map(|entry| entry.expect("the patches list").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "patch")
        })
        .collect();
    patches.sort_unstable();
    let mut digests = Object::new();
    for path in patches {
        let name = path
            .file_name()
            .expect("a patch has a name")
            .to_str()
            .expect("UTF-8");
        digests.insert(
            name,
            Value::String(hexdigest(&fs::read(&path).expect("the patch reads")).into()),
        );
    }
    record.insert("patches", Value::Object(digests));
    let recipe = fs::read(top.join("verification/genmc/provision.sh")).expect("the recipe reads");
    record.insert("recipe", Value::String(hexdigest(&recipe).into()));
    let record = Value::Object(record);
    let mut identity = json::indented_by_nonfinite(&record, 2);
    identity.push('\n');
    let mut pins = Text::join(
        "\n",
        &crate::genmc::identity::pin_lines(&record).expect("the record pins"),
    );
    pins.push_str("\n");
    let evidence = base.join("evidence");
    written_file(&base.join("toolchain/identity.json"), &identity);
    let environ = environ_of(row("credited"), &places);
    let wrote: Vec<OsString> = vec![
        "identity".into(),
        "--toolchain".into(),
        base.join("toolchain").into_os_string(),
        "--evidence".into(),
        evidence.clone().into_os_string(),
    ];
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(&top, &wrote, &environ, &mut stdout, &mut stderr);
    assert_eq!(
        (exit, String::from_utf8_lossy(&stderr).into_owned()),
        (0, String::new())
    );
    assert_eq!(
        fs::read_to_string(evidence.join("identity.json")).expect("the identity reads"),
        identity
    );
    assert_eq!(
        fs::read_to_string(evidence.join("pins.txt")).expect("the pins read"),
        pins.to_str().expect("the pins are UTF-8")
    );
    written_file(&evidence.join("cargo-config.json"), "{}\n");
    let declared = Value::Object(head_declaration(&top));
    let mut names: Vec<Value> =
        items(at(members(at(members(&declared), "profiles")), "pr")).to_vec();
    names.sort_unstable_by(|one, other| utf8(one).cmp(utf8(other)));
    names.dedup();
    for name in &names {
        let case = utf8(name);
        for (file, text) in run_of(
            case,
            at(members(at(members(&declared), "cases")), case),
            &top,
            &base,
        ) {
            written_file(&evidence.join(file), &text);
        }
    }
    let args: Vec<OsString> = ["judge", "--profile", "pr", "--toolchain"]
        .into_iter()
        .map(OsString::from)
        .chain([
            base.join("toolchain").into_os_string(),
            "--evidence".into(),
            evidence.clone().into_os_string(),
        ])
        .chain(["--revision".into(), "0".repeat(40).into()])
        .collect();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(&top, &args, &environ, &mut stdout, &mut stderr);
    assert_eq!(
        (exit, String::from_utf8_lossy(&stderr).into_owned()),
        (0, String::new())
    );
    let read = |name: &str| {
        json::parse(&fs::read_to_string(evidence.join(name)).expect("the file reads"))
            .expect("JSON")
    };
    let (report, receipt) = (read("report.json"), read("receipt.json"));
    let cases = members(at(members(&report), "cases"));
    let wrap = at(members(&declared), "cases");
    let wrap = members(at(members(wrap), "wrap_falsifier"));
    let package = top.join(utf8(at(members(&declared), "package")));
    let source = fs::read_to_string(package.join(utf8(at(wrap, "file")))).expect("the file reads");
    let source: Vec<&str> = source.lines().collect();
    let message = format!("c\"{}\"", utf8(&items(at(wrap, "checks"))[0]));
    let carried = source
        .iter()
        .position(|text| text.contains(&message))
        .expect("the message stands in the file");
    let line = 1
        + (0..=carried)
            .rev()
            .find(|at| source[*at].contains("check!("))
            .expect("a check invocation carries the message");
    assert_eq!(
        json::line_sorted(at(cases, "wrap_falsifier")),
        format!(r#"{{"at": "qualification.rs:{line}", "executions": 0, "result": "violation"}}"#)
    );
    assert_eq!(
        json::line_sorted(at(cases, "sb_sc")),
        r#"{"executions": 3, "result": "positive"}"#
    );
    assert!(cases.get("grace2-seq").is_none());
    let receipt = members(&receipt);
    assert_eq!(utf8(at(receipt, "completion")), "completed");
    assert_eq!(utf8(at(receipt, "module")), "pr");
    assert_eq!(at(receipt, "executed"), &Value::Array(names.clone()));
    let inputs = members(at(receipt, "inputs"));
    let mut wanted = vec![
        "verification/genmc/expected.json".to_owned(),
        "verification/genmc/provision.sh".to_owned(),
        "verification/genmc/packages/kernels/src/qualification.rs".to_owned(),
    ];
    for module in [
        "storage/credit",
        "storage/grace",
        "storage/word",
        "index/sequence",
        "storage/register",
    ]
    .into_iter()
    .chain([
        "storage/release",
        "storage/slot",
        "storage/reserve",
        "storage/config",
    ]) {
        wanted.push(format!("crates/kestrike/src/{module}.rs"));
    }
    wanted.extend(
        items(at(members(&declared), "transcribed"))
            .iter()
            .map(|path| utf8(path).to_owned()),
    );
    let absent: Vec<&String> = wanted
        .iter()
        .filter(|name| inputs.get(name).is_none())
        .collect();
    assert!(absent.is_empty(), "{absent:?}");
    let moved = |name: &str| {
        let path = evidence.join(name);
        let text = fs::read_to_string(&path).expect("the run reads");
        let at = format!("qualification.rs:{line}");
        fs::write(
            &path,
            text.replace(&at, &format!("qualification.rs:{}", line + 1)),
        )
        .expect("the run is rewritten");
    };
    moved("genmc-wrap_falsifier.txt");
    moved("genmc-wrap_falsifier.dot");
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(&top, &args, &environ, &mut stdout, &mut stderr);
    assert_eq!(exit, 1, "{}", String::from_utf8_lossy(&stderr));
    let (report, receipt) = (read("report.json"), read("receipt.json"));
    assert_eq!(utf8(at(members(&report), "verdict")), "outcome mismatch");
    assert_eq!(at(members(&receipt), "executed"), &Value::Array(Vec::new()));
}

/// Rewriting `genmc-sb_sc.txt` and `pins.txt` behind the judgment keeps the judged digests and
/// provenance in the receipt.
#[test]
fn the_receipt_hashes_the_evidence_bytes_the_judgment_read() {
    let row = row("credited");
    for rewritten in [false, true] {
        let (_scratch, top, places) = placed(row).expect("the credited row binds this process");
        let environ = environ_of(row, &places);
        let (toolchain, evidence) = (top.join("toolchain"), top.join("evidence"));
        let lane = Lane {
            top: &top,
            profile: "pr".as_ref(),
            toolchain: toolchain.as_os_str(),
            evidence: evidence.as_os_str(),
            environ: &environ,
        };
        let found = Evidence::new(lane.evidence).expect("the evidence lists");
        let ended = derive(&lane, &found).expect("the judgment ends");
        assert_eq!(ended.code, 0, "{:?}", ended.reason);
        let (output, pins) = (evidence.join("genmc-sb_sc.txt"), evidence.join("pins.txt"));
        let judged = [&output, &pins].map(|path| fs::read(path).expect("the evidence reads"));
        if rewritten {
            for path in [&output, &pins] {
                fs::write(path, b"- rewritten\n").expect("the evidence is rewritten");
            }
        }
        let receipt =
            composed(&lane, &found, &Value::Null, &ended).expect("the receipt is composed");
        let inputs = members(at(&receipt, "inputs"));
        for (name, bytes) in ["genmc-sb_sc.txt", "pins.txt"].into_iter().zip(&judged) {
            assert_eq!(utf8(at(inputs, name)), hexdigest(bytes), "{name}");
        }
        let provenance = json::line(at(members(at(&receipt, "tool")), "provenance"));
        let pins = String::from_utf8_lossy(&judged[1]).into_owned();
        let lines = Text::from(pins.as_str()).strip().splitlines();
        let wanted = Value::Array(lines.into_iter().map(Value::String).collect());
        assert_eq!(provenance, json::line(&wanted));
    }
}

/// `Failing` accepts up to `room` bytes across its writes and refuses each write behind them.
struct Failing {
    room: usize,
}

impl std::io::Write for Failing {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let taken = self.room.min(bytes.len());
        self.room -= taken;
        if taken == 0 {
            return Err(std::io::Error::other("the stream is closed"));
        }
        Ok(taken)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A stream failure ends the command with 120 and leaves `report.json` and `receipt.json` written,
/// whether the stream refused the report's line, took part of it, or refused the reason.
#[test]
fn a_failed_write_of_the_report_or_its_reason_ends_with_120() {
    for (name, room, refusing_err) in [
        ("credited", 0, false),
        ("credited", 3, false),
        ("positive-exits-42", usize::MAX, true),
    ] {
        let row = row(name);
        let (_scratch, top, places) = placed(row).expect("the row binds this process");
        let environ = environ_of(row, &places);
        let args: Vec<OsString> = items(at(row, "args"))
            .iter()
            .map(|arg| OsString::from_vec(argument(arg, &places)))
            .collect();
        let (mut out, mut err) = (Failing { room }, Vec::new());
        let exit = if refusing_err {
            command(
                &top,
                &args,
                &environ,
                &mut Vec::new(),
                &mut Failing { room: 0 },
            )
        } else {
            command(&top, &args, &environ, &mut out, &mut err)
        };
        assert_eq!(exit, 120, "{name} {room}");
        for file in ["report.json", "receipt.json"] {
            assert!(top.join("evidence").join(file).is_file(), "{name} {file}");
        }
    }
}

#[test]
fn each_python_case_of_the_document_has_its_rust_case() {
    let mut cases: Vec<&str> = rows().map(|row| utf8(at(row, "case"))).collect();
    cases.sort_unstable();
    cases.dedup();
    let source: String = include_str!("judgment_tests.rs")
        .split_whitespace()
        .collect();
    for case in cases {
        let call = format!("replayed(\"{case}\"");
        assert_eq!(source.matches(&call).count(), 1, "{case}");
    }
}

/// The document's head names [`RECORDED_SCRIPT`] for `scripts/judge-genmc.py`, and each other file the
/// recorder loaded must hash in the working tree to the Git blob id the head names for it. While the
/// working tree holds `scripts/judge-genmc.py`, its entry must hash to [`CUT_SCRIPT`].
#[test]
fn the_document_names_the_blob_of_each_file_as_the_tree_holds_it() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scripts = members(at(head(), "scripts"));
    assert_eq!(scripts.iter().count(), 4);
    assert_eq!(utf8(at(scripts, "scripts/judge-genmc.py")), RECORDED_SCRIPT);
    for name in [
        "scripts/judge-rc11.py",
        "scripts/hit-gate.py",
        "crates/kestrike-tools/src/genmc/identity_recorded.json",
    ] {
        assert_eq!(
            entry_blob(&top, name),
            utf8(at(scripts, name)),
            "{name} differs from the blob the rows ran beside {RECORDED_SCRIPT}: restore the file, or read \
             the change against the rows it touches and, where they still hold, pin its new blob in this \
             case as CUT_SCRIPT pins the cut script, leaving the document's head as recorded"
        );
    }
    match fs::symlink_metadata(top.join("scripts/judge-genmc.py")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        _ => assert_eq!(
            entry_blob(&top, "scripts/judge-genmc.py"),
            CUT_SCRIPT,
            "scripts/judge-genmc.py changed: read each changed function against the Rust module its row \
             of Rules held twice in docs/agents/tools.md names, then name the new blob in CUT_SCRIPT"
        ),
    }
}

/// `CUT_SCRIPT` is the working-tree SHA-1 blob ID of `scripts/judge-genmc.py`, which defines the functions
/// that the receipt verifier and the Kani judge load.
const CUT_SCRIPT: &str = "3b72527d75b8a1e557b2df80c02e0bb3eceebcc8";
