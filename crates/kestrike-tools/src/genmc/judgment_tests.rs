use std::ffi::OsString;
use std::fs::{self, DirBuilder};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use super::{Evidence, Lane, derive, receipt as composed};
use crate::environ::Environ;
use crate::genmc::command::command;
use crate::genmc::identity::tests::{
    Ended, Places, RECORDED_GATE, RECORDED_RC11, RECORDED_SCRIPT, argument, at, bytes, denies,
    ended, entry_blob, environ_of, items, members, one_line, overlaid, panic_words, place,
    relative, separable, utf8,
};
use crate::genmc::refusal::Error;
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
    overlaid(members(at(head(), "top")), members(at(row, "edits")))
}

/// `Run` records a row's outcome: the exit and streams, the bytes of `report.json` and `receipt.json`
/// where each is a regular file, and whether the row's probe file stands.
struct Run {
    ended: Ended,
    report: Option<Vec<u8>>,
    receipt: Option<Vec<u8>>,
    probed: bool,
    kept: bool,
    top: PathBuf,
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

/// The spec of a link to `/dev/null`, which `placed` makes itself.
fn null_device() -> Value {
    let mut link = Object::new();
    link.insert("link", Value::String("/dev/null".into()));
    Value::Object(link)
}

fn placed(row: &Object, parent: Option<&Path>) -> Option<(Scratch, PathBuf, Places)> {
    let scratch = parent.map_or_else(
        || Scratch::new("genmc-judgment"),
        |parent| Scratch::under(parent, "genmc-judgment"),
    );
    let top = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let places = Places::new(&top);
    let mut denied = true;
    for (name, spec) in files(row) {
        let name = PathBuf::from(name.to_os().expect("a file name stands for bytes"));
        let path = top.join(relative(&name).expect("a recorded file name is relative"));
        if *spec == null_device() {
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path.parent().expect("a placed file has a parent"))
                .expect("the parents are made");
            std::os::unix::fs::symlink("/dev/null", &path).expect("the link is made");
            continue;
        }
        place(&path, spec, &places);
        denied &= denies(&path, spec);
    }
    denied.then_some((scratch, top, places))
}

/// `state_of` is the kind of entry `path` names without following a link: `absent` for `NotFound`
/// alone, and `unknown {error}` for any other lookup error.
fn state_of(path: &Path) -> String {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => "absent".to_owned(),
        Err(error) => format!("unknown {error}"),
        Ok(found) => format!("{:?}", found.file_type()),
    }
}

/// `targets_of` reads, ahead of the command, the target of each output slot of `evidence` that is a
/// link, by the path the link names.
fn targets_of(evidence: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    ["report.json", "receipt.json"]
        .into_iter()
        .filter_map(|name| fs::read_link(evidence.join(name)).ok())
        .map(|target| {
            let target = evidence.join(target);
            let bytes = fs::read(&target).ok();
            (target, bytes)
        })
        .collect()
}

fn entered(row: &Object, parent: Option<&Path>) -> Option<Run> {
    let (scratch, top, places) = placed(row, parent)?;
    let evidence = top.join(utf8(at(row, "evidence")));
    let before = listing(&evidence).map(aside);
    let (state, targets) = (state_of(&evidence), targets_of(&evidence));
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
    if let Some(mask) = umask {
        let probe = top.join("umask-probe");
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o666 & !mask)
            .open(&probe)
            .expect("the probe is made");
        let reads = fs::File::open(&probe).is_ok();
        fs::remove_file(&probe).expect("the probe is removed");
        if reads {
            return None;
        }
    }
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
    let kept = before == after
        && state == state_of(&evidence)
        && targets
            .iter()
            .all(|(target, bytes)| fs::read(target).ok() == *bytes);
    Some(Run {
        ended,
        report: written(&evidence.join("report.json")),
        receipt: written(&evidence.join("receipt.json")),
        probed: top.join("started").exists(),
        kept,
        top,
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

fn swapped(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut rest = bytes;
    while let Some(at) = rest.windows(from.len()).position(|window| window == from) {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(to);
        rest = &rest[at + from.len()..];
    }
    out.extend_from_slice(rest);
    out
}

/// `reworded` holds where each end's standard error is one line `judge-genmc: <reason>` whose reason
/// starts with `kept`, and where the entry's exit, standard output and written files, with the JSON
/// string of its reason swapped for that of the recorded reason, equal the recorded ones byte for byte.
fn reworded(entry: &Outcome, recorded: &Outcome, kept: &str) -> bool {
    let reason = |stderr: &[u8]| {
        let line = std::str::from_utf8(stderr).ok()?;
        let reason = line.strip_prefix("judge-genmc: ")?.strip_suffix('\n')?;
        (reason.starts_with(kept) && !reason.contains('\n')).then(|| reason.to_owned())
    };
    let (Some(ours), Some(theirs)) = (reason(&entry.ended.stderr), reason(&recorded.ended.stderr))
    else {
        return false;
    };
    let literal = |text: &str| json::line(&Value::String(text.into())).into_bytes();
    let (ours, theirs) = (literal(&ours), literal(&theirs));
    let swap = |bytes: &[u8]| swapped(bytes, &ours, &theirs);
    entry.ended.exit == recorded.ended.exit
        && swap(&entry.ended.stdout) == recorded.ended.stdout
        && entry.report.as_deref().map(swap) == recorded.report
        && entry.receipt.as_deref().map(swap) == recorded.receipt
}
/// `form` writes `bytes` as the document records them: the top's path as `{top}`.
fn form(bytes: &[u8], places: &Places) -> Value {
    let top = places.top().as_os_str().as_bytes();
    crate::genmc::identity::tests::content(swapped(bytes, top, b"{top}"))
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
    crate::genmc::command::tests::seven(text.as_bytes())
}

/// `replay` holds the entry to the row's recorded end outside the row's stated difference and its
/// standard error to the row's `line` where it records one. It returns `Held` only where `run.kept`
/// holds and the row's `probed`, where present, equals `run.probed`.
fn replay(row: &Object, parent: Option<&Path>) -> Replayed {
    let name = utf8(at(row, "name"));
    let Some(run) = entered(row, parent) else {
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
        Some("w") => reworded(&entry, &recorded, &kept("kept")),
        Some("n" | "v" | "x") => {
            let stated = members(at(row, "entry"));
            let stated = self::recorded(stated, stated.get("inputs").map(members), places);
            entry == stated && entry != recorded
        }
        Some(other) => panic!("a stated difference of letter {other}"),
    };
    let line = match row.get("line") {
        Some(line) => {
            let line = places.expand(utf8(line).as_bytes(), false);
            entry.ended.stderr == crate::genmc::command::tests::seven(&line)
        }
        None => !matches!(row.get("differs").map(utf8), Some("t" | "w" | "o" | "p")),
    };
    // `at` panics where a row with a `probe` member holds no `probed`.
    let probed = if row.get("probe").is_some() {
        Some(at(row, "probed"))
    } else {
        row.get("probed")
    };
    let probed =
        probed.is_none_or(|probed| matches!(probed, Value::Bool(probed) if *probed == run.probed));
    if held && line && probed && run.kept {
        Replayed::Held
    } else {
        assert!(
            separable(&run.top),
            "the scratch top {} holds a ':', which splits a PATH entry, and the row {name} fails under \
             it; set TMPDIR to a directory whose path holds none",
            run.top.display()
        );
        Replayed::Failed(format!("{name}: {}", json::line(&formed(&run))))
    }
}

fn replayed(case: &str) {
    let named: Vec<&Object> = rows().filter(|row| utf8(at(row, "case")) == case).collect();
    assert!(!named.is_empty(), "the document records rows of {case}");
    let mut failed = Vec::new();
    for row in named {
        match replay(row, None) {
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

/// The recorded probe row replays as `Held`, which is the control arm. The same row with its
/// `probed` member removed panics in [`at`].
#[test]
#[should_panic(expected = "the object holds probed")]
fn a_probe_row_that_loses_its_probed_member_fails_the_replay() {
    let recorded = row("record-names-the-provisioned-genmc");
    assert!(recorded.get("probe").is_some(), "the row names its probe");
    assert!(
        matches!(replay(recorded, None), Replayed::Held),
        "the recorded row holds"
    );
    let mut lost = recorded.clone();
    lost.remove("probed")
        .expect("the row records whether its probe stood");
    replay(&lost, None);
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
const CENSUS: [(&str, usize); 9] = [
    ("-", 153),
    ("n", 1),
    ("o", 8),
    ("p", 5),
    ("t", 5),
    ("u", 9),
    ("v", 9),
    ("w", 16),
    ("x", 2),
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
    let edits: Vec<[&str; 2]> = items(at(head, "edits"))
        .iter()
        .map(|pair| match items(pair) {
            [from, to] => [utf8(from), utf8(to)],
            other => panic!("an edit is a pair, not {other:?}"),
        })
        .collect();
    assert_eq!(
        edits,
        [
            ["\n                      ", "\n                   "],
            ["judge-genmc.py", "judge-genmc"],
        ]
    );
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
        assert!(matches!(replay(row, None), Replayed::Held), "{name}");
    }
}

/// The identity check reads the recipe, and the receipt's inputs read it again to hash it, as the script
/// reads it twice: the receipt pairs the digest of a recipe changed between the reads with the credited
/// judgment.
#[test]
fn a_recipe_that_changes_between_its_check_and_its_digest_is_not_caught() {
    let row = row("credited");
    for changed in [false, true] {
        let (_scratch, top, places) =
            placed(row, None).expect("the credited row binds this process");
        let environ = environ_of(row, &places);
        let (toolchain, evidence) = (top.join("toolchain"), top.join("evidence"));
        let lane = Lane {
            top: &top,
            profile: "pr".as_ref(),
            toolchain: toolchain.as_os_str(),
            evidence: evidence.as_os_str(),
            environ: &environ,
            site: crate::genmc::evidence::Site::Lane,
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

#[test]
fn a_copy_below_another_repository_has_no_revision() {
    let repository = Scratch::new("genmc-copy");
    let copy = crate::kani::top::tests::copy_below_a_repository(&repository);
    let environ = crate::measurement_frame::tracked_tree::environ();
    let revision = |top: &Path| super::revision(top, &environ).expect("git runs");
    assert_eq!(revision(&copy), Value::Null);
    assert_ne!(revision(&repository.0), Value::Null);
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
        let package = top.join(utf8(at(&head_declaration(top), "package")));
        let line = falsifier_line(&package, utf8(at(members(declared), "file")), utf8(check));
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
    let mut argv = vec![base.join("toolchain/build/bin/genmc").display().to_string()];
    argv.extend(
        items(at(&declaration, "options"))
            .iter()
            .map(|option| utf8(option).to_owned()),
    );
    argv.extend([
        format!("--dump-error-graph={}", dot.display()),
        manifest.display().to_string(),
    ]);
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

fn falsifier_line(package: &Path, file: &str, message: &str) -> usize {
    let source = fs::read_to_string(package.join(file)).expect("the kernel reads");
    let source: Vec<&str> = source.lines().collect();
    let message = format!("c\"{message}\"");
    let carried = source
        .iter()
        .position(|text| text.contains(&message))
        .expect("the message stands in the file");
    1 + (0..=carried)
        .rev()
        .find(|at| source[*at].contains("check!("))
        .expect("a check invocation carries the message")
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
    let live = head_declaration(&top);
    record.insert("upstream", at(&live, "upstream").clone());
    let declared_rustc = members(at(&live, "rustc"));
    let field = |key: &str| utf8(at(declared_rustc, key)).to_owned();
    let (release, commit, llvm) = (field("release"), field("commit"), field("llvm"));
    let compiler = base.join("rust/sysroot/bin/rustc");
    let reported = format!(
        "#!/bin/sh\n[ \"$#\" = 1 ] && [ \"$1\" = -vV ] || exit 3\nprintf '%s\\n' 'rustc {release}' \
         'binary: rustc' 'commit-hash: {commit}' 'release: {release}' 'LLVM version: {llvm}'\n"
    );
    fs::remove_file(&compiler).expect("the placed compiler is removed");
    crate::fixtures::tests::script(&compiler, &reported);
    let Some(Value::Object(rustc)) = record.get_mut("rustc") else {
        panic!("the record holds its rustc");
    };
    for (key, value) in [("release", &release), ("commit", &commit), ("llvm", &llvm)] {
        rustc.insert(key, Value::String(value.as_str().into()));
    }
    rustc.insert(
        "sha256",
        Value::String(hexdigest(reported.as_bytes()).into()),
    );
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
    let line = falsifier_line(
        &package,
        utf8(at(wrap, "file")),
        utf8(&items(at(wrap, "checks"))[0]),
    );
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
        let (_scratch, top, places) =
            placed(row, None).expect("the credited row binds this process");
        let environ = environ_of(row, &places);
        let (toolchain, evidence) = (top.join("toolchain"), top.join("evidence"));
        let lane = Lane {
            top: &top,
            profile: "pr".as_ref(),
            toolchain: toolchain.as_os_str(),
            evidence: evidence.as_os_str(),
            environ: &environ,
            site: crate::genmc::evidence::Site::Lane,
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
        let (_scratch, top, places) = placed(row, None).expect("the row binds this process");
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

#[test]
fn the_document_names_the_blob_of_each_file_as_the_tree_holds_it() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scripts = members(at(head(), "scripts"));
    assert_eq!(scripts.iter().count(), 4);
    assert_eq!(utf8(at(scripts, "scripts/judge-genmc.py")), RECORDED_SCRIPT);
    assert_eq!(utf8(at(scripts, "scripts/judge-rc11.py")), RECORDED_RC11);
    assert_eq!(utf8(at(scripts, "scripts/hit-gate.py")), RECORDED_GATE);
    let name = "crates/kestrike-tools/src/genmc/identity_recorded.json";
    assert_eq!(
        utf8(at(scripts, name)),
        "2d36c6bfaefd6de7fd6c969fe12f72822a2fa792"
    );
    assert_eq!(
        entry_blob(&top, name),
        "250f308a504814d2fa98bb05f6b0ad554e7532ee",
        "{name} differs from the blob the rows ran beside {RECORDED_SCRIPT}: restore the file, or read \
         the change against the rows it touches and, where they still hold, pin its new blob in this \
         case, leaving the document's head as recorded"
    );
}

#[test]
fn a_judgment_top_with_a_colon_names_the_colon_where_a_row_fails_and_runs_a_row_that_reads_no_path()
{
    let scratch = Scratch::new("genmc-judgment-colon");
    let parent = scratch.0.join("a:b");
    DirBuilder::new()
        .mode(0o700)
        .create(&parent)
        .expect("the parent is made");
    assert!(matches!(
        replay(row("production-binding-weakened"), Some(&parent)),
        Replayed::Held
    ));
    let replayed = std::panic::catch_unwind(|| {
        matches!(replay(row("credited"), Some(&parent)), Replayed::Held)
    });
    assert!(panic_words(replayed).contains("holds a ':', which splits a PATH entry"));
}

#[test]
fn rows_that_start_children_replay_under_a_parent_with_a_space_quotes_and_a_dollar() {
    let scratch = Scratch::new("genmc-judgment-quoted");
    let parent = scratch.0.join("a b'\"$HOME");
    DirBuilder::new()
        .mode(0o700)
        .create(&parent)
        .expect("the parent is made");
    for name in [
        "record-names-another-genmc",
        "record-names-the-provisioned-genmc",
        "revision-from-git",
    ] {
        match replay(row(name), Some(&parent)) {
            Replayed::Held => {}
            Replayed::Failed(why) => panic!("{why}"),
            Replayed::Unreplayed(name) => panic!("{name} binds this process"),
        }
    }
}

fn private_directory(scratch: &Scratch, name: &str) -> PathBuf {
    let path = fs::canonicalize(&scratch.0)
        .expect("the scratch directory resolves")
        .join(name);
    DirBuilder::new()
        .mode(0o700)
        .create(&path)
        .expect("the directory is made");
    path
}

fn file_at(path: &Path, bytes: &[u8], mode: u32) {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the file is made");
    std::io::Write::write_all(&mut file, bytes).expect("the file is written");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("the mode is set");
}

fn rewritten_in_place(path: &Path, bytes: &[u8]) {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(path)
        .expect("the file opens");
    std::io::Write::write_all(&mut file, bytes).expect("the file is rewritten");
}

fn bytes_state(evidence: &Evidence, name: &str) -> &'static str {
    use super::{Bytes, Found};
    let key = evidence.key(name);
    match evidence.found.borrow().get(&key) {
        Some(Found::File(_, bytes) | Found::Special(bytes)) => match bytes {
            Bytes::Unread => "unread",
            Bytes::Read(..) => "read",
            Bytes::Released(_) => "released",
            Bytes::Failed(_) => "failed",
        },
        Some(_) => "no bytes",
        None => "not found",
    }
}

#[test]
fn an_evidence_directory_whose_canonical_path_does_not_resolve_ends_the_run() {
    let scratch = Scratch::new("genmc-judgment-unresolved");
    let locked = private_directory(&scratch, "locked");
    let evidence = locked.join("evidence");
    DirBuilder::new()
        .mode(0o700)
        .create(&evidence)
        .expect("the evidence directory is made");
    let outside = private_directory(&scratch, "outside");
    file_at(&outside.join("sb_sc.txt"), b"outside\n", 0o600);
    std::os::unix::fs::symlink(outside.join("sb_sc.txt"), evidence.join("genmc-sb_sc.txt"))
        .expect("the link is made");
    let held = fs::File::open(&evidence).expect("the evidence directory opens");
    let through = PathBuf::from(format!(
        "/proc/self/fd/{}",
        std::os::fd::AsRawFd::as_raw_fd(&held)
    ));
    let control = Evidence::new(through.as_os_str()).expect("a resolvable directory is taken");
    assert_eq!(
        control.refusal.as_deref(),
        Some("genmc-sb_sc.txt is a symbolic link out of the evidence directory")
    );
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let unresolved = Evidence::new(through.as_os_str());
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    if crate::ownership::real_uid() == 0 {
        println!("the mode of the locked directory does not bind this process");
        return;
    }
    match unresolved {
        Err(Error::Os(error)) => assert_eq!(error.raw_os_error(), Some(libc::EACCES), "{error}"),
        Err(error) => panic!("an operating-system error, not {error}"),
        Ok(_) => panic!("an evidence directory whose path does not resolve is refused"),
    }
}

#[test]
fn a_lookup_leaves_the_bytes_unread_until_a_rule_reads_them() {
    let scratch = Scratch::new("genmc-judgment-lazy");
    let evidence = private_directory(&scratch, "evidence");
    file_at(&evidence.join("genmc-a.argv"), b"x\n", 0o000);
    file_at(&evidence.join("genmc-a.dot"), b"", 0o000);
    file_at(
        &evidence.join("genmc-b.dot"),
        b"strict digraph {\n}\n",
        0o000,
    );
    let found = Evidence::new(evidence.as_os_str()).expect("the evidence lists");
    assert!(
        found
            .exists("genmc-a.argv")
            .expect("the entry is looked up")
    );
    assert!(
        found
            .is_file("genmc-a.argv")
            .expect("the entry is looked up")
    );
    assert_eq!(bytes_state(&found, "genmc-a.argv"), "unread");
    assert!(matches!(found.graph("genmc-a.dot"), Ok(None)));
    assert_eq!(bytes_state(&found, "genmc-a.dot"), "unread");
    if crate::ownership::real_uid() == 0 {
        println!("mode 0 does not bind this process");
        return;
    }
    assert!(matches!(found.graph("genmc-b.dot"), Err(Error::Os(_))));
    assert!(matches!(found.strict("genmc-a.argv"), Err(Error::Os(_))));
    assert_eq!(bytes_state(&found, "genmc-a.argv"), "failed");
}

#[test]
fn a_positive_case_s_graph_is_never_read_and_a_violation_s_is_released() {
    let row = row("credited");
    let (_scratch, top, places) = placed(row, None).expect("the credited row binds this process");
    let environ = environ_of(row, &places);
    let (toolchain, evidence) = (top.join("toolchain"), top.join("evidence"));
    file_at(
        &evidence.join("genmc-sb_sc.dot"),
        b"strict digraph {\n}\n",
        0o600,
    );
    let lane = Lane {
        top: &top,
        profile: "pr".as_ref(),
        toolchain: toolchain.as_os_str(),
        evidence: evidence.as_os_str(),
        environ: &environ,
        site: crate::genmc::evidence::Site::Lane,
    };
    let found = Evidence::new(lane.evidence).expect("the evidence lists");
    let ended = derive(&lane, &found).expect("the judgment ends");
    assert_eq!(ended.code, 0, "{:?}", ended.reason);
    assert_eq!(bytes_state(&found, "genmc-sb_sc.dot"), "unread");
    assert_eq!(bytes_state(&found, "genmc-wrap_falsifier.dot"), "released");
    assert_eq!(bytes_state(&found, "pins.txt"), "read");
}

#[test]
fn a_judgment_releases_the_bytes_of_a_case_output_that_is_a_fifo() {
    let row = row("credited");
    let (_scratch, top, places) = placed(row, None).expect("the credited row binds this process");
    let environ = environ_of(row, &places);
    let (toolchain, evidence) = (top.join("toolchain"), top.join("evidence"));
    let output = evidence.join("genmc-sb_sc.txt");
    let bytes = fs::read(&output).expect("the output reads");
    fs::remove_file(&output).expect("the output is removed");
    fifo_at(&output);
    let lane = Lane {
        top: &top,
        profile: "pr".as_ref(),
        toolchain: toolchain.as_os_str(),
        evidence: evidence.as_os_str(),
        environ: &environ,
        site: crate::genmc::evidence::Site::Lane,
    };
    let found = Evidence::new(lane.evidence).expect("the evidence lists");
    let writer = Fed::new(&output, bytes);
    let ended = derive(&lane, &found);
    writer.ended();
    let ended = ended.expect("the judgment ends");
    assert_eq!(ended.code, 0, "{:?}", ended.reason);
    assert_eq!(bytes_state(&found, "genmc-sb_sc.txt"), "released");
    assert_eq!(bytes_state(&found, "pins.txt"), "read");
}

#[test]
fn an_entry_that_a_later_case_leads_to_stays_held_across_the_cases_between() {
    let scratch = Scratch::new("genmc-judgment-midpoint");
    let evidence = private_directory(&scratch, "evidence");
    for name in ["a", "b"] {
        file_at(
            &evidence.join(format!("genmc-{name}.txt")),
            name.as_bytes(),
            0o600,
        );
    }
    fs::hard_link(evidence.join("genmc-a.txt"), evidence.join("genmc-c.txt"))
        .expect("the hard link is made");
    let found = Evidence::new(evidence.as_os_str()).expect("the evidence lists");
    let last = found.schedule(&[Some("a"), Some("b"), Some("c")]);
    let states = |found: &Evidence| {
        ["a", "b", "c"].map(|name| bytes_state(found, &format!("genmc-{name}.txt")))
    };
    found.strict("genmc-a.txt").expect("the output reads");
    found.judged(&last, 0, "a");
    assert_eq!(states(&found), ["read", "unread", "read"]);
    found.strict("genmc-b.txt").expect("the output reads");
    found.judged(&last, 1, "b");
    assert_eq!(states(&found), ["read", "released", "read"]);
    assert_eq!(found.strict("genmc-c.txt").expect("the alias reads"), "a");
    found.judged(&last, 2, "c");
    assert_eq!(states(&found), ["released", "released", "released"]);
}

/// `fifo_at` makes a FIFO of mode 0600 at `path`.
fn fifo_at(path: &Path) {
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("the path holds no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call, and `mkfifo` only reads it.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "mkfifo: {}", std::io::Error::last_os_error());
}

/// `Fed` writes its bytes into a FIFO once, on a thread that opens the FIFO for writing.
struct Fed {
    fifo: PathBuf,
    writer: std::thread::JoinHandle<()>,
}

impl Fed {
    fn new(fifo: &Path, bytes: Vec<u8>) -> Self {
        let path = fifo.to_owned();
        let writer = std::thread::spawn(move || {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .expect("the FIFO opens for writing");
            std::io::Write::write_all(&mut file, &bytes).expect("the FIFO is written");
        });
        Self {
            fifo: fifo.to_owned(),
            writer,
        }
    }

    /// `ended` opens the FIFO for reading without blocking, which lets a writer that no reader met
    /// open and write, and then waits for the writer.
    fn ended(self) {
        let opened = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&self.fifo)
            .expect("the FIFO opens for reading");
        self.writer.join().expect("the writer ends");
        drop(opened);
    }
}

#[test]
fn release_drops_the_bytes_of_a_fifo_and_a_later_read_is_refused() {
    let scratch = Scratch::new("genmc-judgment-fifo");
    let evidence = private_directory(&scratch, "evidence");
    let fifo = evidence.join("genmc-a.txt");
    fifo_at(&fifo);
    let found = Evidence::new(evidence.as_os_str()).expect("the evidence lists");
    let writer = Fed::new(&fifo, b"once\n".to_vec());
    let read = found.with_bytes("genmc-a.txt", <[u8]>::to_vec);
    writer.ended();
    assert_eq!(read.expect("the FIFO reads"), b"once\n");
    found.release("genmc-a.txt");
    assert_eq!(bytes_state(&found, "genmc-a.txt"), "released");
    let again = Fed::new(&fifo, b"again\n".to_vec());
    let read = found.with_bytes("genmc-a.txt", <[u8]>::to_vec);
    again.ended();
    match read {
        Err(Error::Refusal(refusal)) => assert_eq!(
            refusal.reason(),
            "genmc-a.txt was read after the judgment released its bytes"
        ),
        other => panic!("the refusal of a released read, not {other:?}"),
    }
}

#[test]
fn a_read_after_release_is_refused_and_the_digest_stays() {
    let scratch = Scratch::new("genmc-judgment-released");
    let evidence = private_directory(&scratch, "evidence");
    file_at(&evidence.join("genmc-a.txt"), b"judged\n", 0o600);
    let found = Evidence::new(evidence.as_os_str()).expect("the evidence lists");
    assert_eq!(
        found.strict("genmc-a.txt").expect("the file reads"),
        "judged\n"
    );
    found.release("genmc-a.txt");
    for read in [
        found.strict("genmc-a.txt").map(|_| ()),
        found.graph("genmc-a.txt").map(|_| ()),
    ] {
        match read {
            Err(Error::Refusal(refusal)) => assert_eq!(
                refusal.reason(),
                "genmc-a.txt was read after the judgment released its bytes"
            ),
            other => panic!("the refusal of a released read, not {other:?}"),
        }
    }
    assert_eq!(
        found.digest("genmc-a.txt").expect("the digest stays"),
        hexdigest(b"judged\n")
    );
}

#[test]
fn hard_links_and_inner_links_share_one_read_and_a_name_keeps_its_first_entry() {
    let scratch = Scratch::new("genmc-judgment-aliases");
    let evidence = private_directory(&scratch, "evidence");
    file_at(&evidence.join("genmc-a.txt"), b"one\n", 0o600);
    fs::hard_link(evidence.join("genmc-a.txt"), evidence.join("genmc-a.copy"))
        .expect("the hard link is made");
    std::os::unix::fs::symlink("genmc-a.txt", evidence.join("genmc-a.link"))
        .expect("the link is made");
    file_at(&evidence.join("genmc-b1"), b"first\n", 0o600);
    file_at(&evidence.join("genmc-b2"), b"second\n", 0o600);
    std::os::unix::fs::symlink("genmc-b1", evidence.join("genmc-b.link"))
        .expect("the link is made");
    let found = Evidence::new(evidence.as_os_str()).expect("the evidence lists");
    assert_eq!(
        found.strict("genmc-a.txt").expect("the file reads"),
        "one\n"
    );
    assert_eq!(
        found.strict("genmc-b.link").expect("the link reads"),
        "first\n"
    );
    rewritten_in_place(&evidence.join("genmc-a.txt"), b"two\n");
    fs::remove_file(evidence.join("genmc-b.link")).expect("the link is removed");
    std::os::unix::fs::symlink("genmc-b2", evidence.join("genmc-b.link"))
        .expect("the link is made");
    for name in ["genmc-a.txt", "genmc-a.copy", "genmc-a.link"] {
        assert_eq!(
            found.digest(name).expect("the digest"),
            hexdigest(b"one\n"),
            "{name}"
        );
    }
    assert_eq!(
        found.digest("genmc-b.link").expect("the digest"),
        hexdigest(b"first\n")
    );
    let unread = private_directory(&scratch, "unread");
    file_at(&unread.join("genmc-b1"), b"first\n", 0o600);
    file_at(&unread.join("genmc-b2"), b"second\n", 0o600);
    std::os::unix::fs::symlink("genmc-b1", unread.join("genmc-b.link")).expect("the link is made");
    let found = Evidence::new(unread.as_os_str()).expect("the evidence lists");
    assert_eq!(found.strict("genmc-b1").expect("the file reads"), "first\n");
    fs::remove_file(unread.join("genmc-b.link")).expect("the link is removed");
    std::os::unix::fs::symlink("genmc-b2", unread.join("genmc-b.link")).expect("the link is made");
    assert_eq!(
        found.strict("genmc-b.link").expect("the link reads"),
        "first\n"
    );
    assert_eq!(
        found.digest("genmc-b.link").expect("the digest"),
        hexdigest(b"first\n")
    );
}

#[test]
fn the_provisioned_record_shares_the_read_of_the_evidence_entry_it_leads_to() {
    let scratch = Scratch::new("genmc-judgment-provisioned");
    let evidence = private_directory(&scratch, "evidence");
    let toolchain = private_directory(&scratch, "toolchain");
    file_at(&evidence.join("identity.json"), b"{\"a\": 1}\n", 0o600);
    file_at(
        &evidence.join("genmc-provisioned.copy"),
        b"{\"b\": 1}\n",
        0o600,
    );
    fs::hard_link(
        evidence.join("genmc-provisioned.copy"),
        toolchain.join("identity.json"),
    )
    .expect("the hard link is made");
    file_at(&toolchain.join("other.json"), b"{\"c\": 1}\n", 0o600);
    let found = Evidence::new(evidence.as_os_str()).expect("the evidence lists");
    let record = found.record().expect("the record parses");
    rewritten_in_place(&evidence.join("identity.json"), b"{\"a\": 2}\n");
    let shared = found
        .provisioned(&evidence.join("identity.json"))
        .expect("the record is an entry of the evidence")
        .expect("the record parses");
    assert_eq!(json::line(&shared), json::line(&record));
    let provisioned = found
        .provisioned(&toolchain.join("identity.json"))
        .expect("the toolchain's record leads to an entry of the evidence")
        .expect("the record parses");
    rewritten_in_place(&evidence.join("genmc-provisioned.copy"), b"{\"b\": 2}\n");
    assert_eq!(json::line(&provisioned), r#"{"b": 1}"#);
    assert_eq!(
        found.digest("genmc-provisioned.copy").expect("the digest"),
        hexdigest(b"{\"b\": 1}\n")
    );
    assert!(found.provisioned(&toolchain.join("other.json")).is_none());
}

#[test]
fn two_names_of_one_fifo_are_each_read_on_their_own() {
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::time::{Duration, Instant};

    let scratch = Scratch::new("genmc-judgment-fifo-names");
    let evidence = private_directory(&scratch, "evidence");
    let first = evidence.join("genmc-a.exit");
    fifo_at(&first);
    fs::hard_link(&first, evidence.join("genmc-b.exit")).expect("the hard link is made");

    // A nonblocking writer can open as soon as any read end exists. Keep the fixture's read
    // end open across both passes so it can open each writer before judgment starts.
    let reader = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&first)
        .expect("the FIFO opens for reading");
    let queued_bytes = || {
        let mut count: libc::c_int = 0;
        // SAFETY: `reader` owns the open FIFO descriptor. `FIONREAD` writes one `c_int`
        // to `count`, which remains live throughout the call.
        let result = unsafe { libc::ioctl(reader.as_raw_fd(), libc::FIONREAD, &raw mut count) };
        assert_eq!(result, 0, "FIONREAD: {}", std::io::Error::last_os_error());
        count
    };
    let mut found = Evidence::new(evidence.as_os_str()).expect("the evidence lists");
    for (name, bytes) in [("genmc-a.exit", "0\n"), ("genmc-b.exit", "42\n")] {
        let mut writer = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(evidence.join(name))
            .expect("the FIFO opens for writing");
        writer
            .write_all(bytes.as_bytes())
            .expect("the FIFO is written");
        let judgment = std::thread::spawn(move || {
            let read = found.strict(name);
            (found, read)
        });
        // The judgment's blocking open needs a writer. Once it drains the payload, close the
        // writer so its read reaches EOF.
        let mut writer = Some(writer);
        let deadline = Instant::now() + Duration::from_secs(10);
        while !judgment.is_finished() && Instant::now() < deadline {
            if writer.is_some() && queued_bytes() == 0 {
                drop(writer.take());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        if !judgment.is_finished() {
            let stage = if writer.is_some() {
                "the payload to drain"
            } else {
                "the judgment to finish after draining the payload"
            };
            panic!("{name}: timed out waiting for {stage}");
        }
        let (next, read) = judgment
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic));
        assert_eq!(read.expect("the FIFO reads"), bytes, "{name}");
        found = next;
    }
    for name in ["genmc-a.exit", "genmc-b.exit"] {
        assert!(
            !found.is_file(name).expect("the entry is looked up"),
            "{name}"
        );
    }
}

#[test]
fn a_listing_or_a_lookup_refused_permission_gives_its_error() {
    let scratch = Scratch::new("genmc-judgment-listing");
    let listable = private_directory(&scratch, "listable");
    file_at(&listable.join("genmc-a.txt"), b"a\n", 0o600);
    let names = super::listing(&listable).expect("the directory lists");
    assert_eq!(names, [OsString::from("genmc-a.txt")]);
    let unlistable = private_directory(&scratch, "unlistable");
    file_at(&unlistable.join("genmc-a.txt"), b"a\n", 0o600);
    let closed = private_directory(&scratch, "closed");
    let inner = closed.join("inner");
    DirBuilder::new()
        .mode(0o700)
        .create(&inner)
        .expect("the directory is made");
    fs::set_permissions(&unlistable, fs::Permissions::from_mode(0o300)).expect("the mode is set");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let refused = super::listing(&unlistable);
    let failed = super::listing(&inner);
    fs::set_permissions(&unlistable, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    if crate::ownership::real_uid() == 0 {
        println!("the modes of the directories do not bind this process");
        return;
    }
    for refused in [refused, failed] {
        match refused {
            Err(Error::Os(error)) => {
                assert_eq!(error.raw_os_error(), Some(libc::EACCES), "{error}");
            }
            other => panic!("an operating-system error, not {other:?}"),
        }
    }
}

#[test]
fn patches_are_hashed_in_the_order_of_their_decoded_names() {
    let row = row("credited");
    let (_scratch, top, _places) = placed(row, None).expect("the credited row binds this process");
    let patches = top.join("verification/genmc/patches");
    DirBuilder::new()
        .mode(0o700)
        .create(patches.join("\u{e9}.patch"))
        .expect("the directory is made");
    std::os::unix::fs::symlink(
        top.join("gone"),
        patches.join(OsString::from_vec(b"\x80.patch".to_vec())),
    )
    .expect("the link is made");
    let found = Evidence::new(top.join("evidence").as_os_str()).expect("the evidence lists");
    match super::inputs(&top, &found) {
        Err(Error::Os(error)) => assert_eq!(error.raw_os_error(), Some(libc::EISDIR), "{error}"),
        other => panic!("the error of the first patch by its decoded name, not {other:?}"),
    }
}

#[test]
fn a_link_loop_is_its_own_class_and_other_walk_errors_stay_runtime_errors() {
    use crate::genmc::evidence::lookup_error;
    let scratch = Scratch::new("genmc-judgment-loop");
    let directory = private_directory(&scratch, "evidence");
    let looped = directory.join("looped");
    std::os::unix::fs::symlink(&looped, &looped).expect("the link is made");
    let walked = crate::genmc::evidence::resolved(&looped);
    assert!(matches!(walked, Err(Error::Loop(_))), "{walked:?}");
    let named = lookup_error(std::io::Error::other(format!(
        "symlink loop from {} nests directories more than 900 deep",
        directory.display()
    )));
    assert!(matches!(named, Error::Runtime(_)), "{named:?}");
    let ended = super::Ended::refused(named);
    assert_eq!(ended.code, 2);
    assert!(
        ended
            .reason
            .is_some_and(|reason| reason.starts_with("malformed evidence: symlink loop from "))
    );
}
