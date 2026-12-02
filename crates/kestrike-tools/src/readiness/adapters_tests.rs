use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{CString, OsString};
use std::fs::{self, DirBuilder, File};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::*;
use crate::acceptance::context_support;
use crate::environ::Environ;
use crate::hardware_lane;
use crate::hit_gate::Kind;
use crate::json;
use crate::measurement_frame::edits_support::{apply, string};
use crate::measurement_frame::test_support::{items, members};
use crate::paths::tests::Scratch;
use crate::readiness::guard_output;
use crate::readiness::record_support::{self, CONTEXT, admitted_rows};

const ROWS: &str = include_str!("adapters_recorded.json");
const ACCEPTANCE_CONTEXT: &str = include_str!("../acceptance/context_recorded.json");
const RELEASE: &str = "3.9.25";
const ACCEPTANCE: &str = "acceptance.py";
const HIT_GATE: &str = "hit-gate.py";

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    let rows = admitted_rows(ROWS, CONTEXT).unwrap_or_else(|why| panic!("{why}"));
    let named = members(rows.get("recorded").expect("the rows file holds recorded"));
    let digest = python::hexdigest(ACCEPTANCE_CONTEXT.as_bytes());
    for (key, expected) in [
        ("python", RELEASE),
        ("acceptance_context", "acceptance/context_recorded.json"),
        ("acceptance_context_sha256", digest.as_str()),
    ] {
        match named.get(key) {
            Some(Value::String(found)) if found.to_str() == Some(expected) => {}
            other => panic!("the rows file names another {key}: {other:?}"),
        }
    }
    rows
});

fn head(key: &str) -> &'static Value {
    members(
        RECORDED
            .get("recorded")
            .expect("the rows file holds recorded"),
    )
    .get(key)
    .unwrap_or_else(|| panic!("the rows file's head holds {key}"))
}

fn rows() -> impl Iterator<Item = &'static Object> {
    items(RECORDED.get("rows").expect("the rows file holds its rows"))
        .iter()
        .map(members)
}

fn plain(value: &Value) -> &str {
    string(value).to_str().expect("a recorded text is UTF-8")
}

fn field<'a>(row: &'a Object, key: &str) -> &'a Value {
    row.get(key)
        .unwrap_or_else(|| panic!("the row {:?} holds {key}", row.get("name")))
}

fn named(name: &str) -> &'static Object {
    rows()
        .find(|row| plain(field(row, "name")) == name)
        .unwrap_or_else(|| panic!("a row is named {name}"))
}

fn of_case(case: &str) -> Vec<&'static Object> {
    let found: Vec<_> = rows()
        .filter(|row| plain(field(row, "case")) == case)
        .collect();
    assert!(!found.is_empty(), "the case {case} holds rows");
    found
}

/// `mapped` applies `change` to every text and every object key of `value`.
fn mapped(value: &Value, change: &dyn Fn(&Text) -> Text) -> Value {
    match value {
        Value::String(text) => Value::String(change(text)),
        Value::Array(values) => {
            Value::Array(values.iter().map(|value| mapped(value, change)).collect())
        }
        Value::Object(members) => {
            let mut object = Object::new();
            for (key, value) in members.iter() {
                object.insert(change(key), mapped(value, change));
            }
            Value::Object(object)
        }
        other => other.clone(),
    }
}

fn shifted(value: &Value, from: &Text, to: &Text) -> Value {
    mapped(value, &|text| text.replace(from, to))
}

/// `swapped` replaces each text or key of `value` that is a key of `to` with its value there, so
/// a digest the recorder took of a file whose bytes name its own scratch root reads as the digest
/// of the case's file.
fn swapped(value: &Value, to: &BTreeMap<Text, Text>) -> Value {
    mapped(value, &|text| {
        to.get(text).cloned().unwrap_or_else(|| text.clone())
    })
}

fn put(path: &Path, bytes: &[u8]) {
    File::create_new(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap_or_else(|error| panic!("{} is written: {error}", path.display()));
}

/// `folder` makes a directory of mode 0700 under any umask.
fn folder(path: &Path) {
    DirBuilder::new()
        .mode(0o700)
        .create(path)
        .and_then(|()| fs::set_permissions(path, fs::Permissions::from_mode(0o700)))
        .unwrap_or_else(|error| panic!("{} is made: {error}", path.display()));
}

struct Modes(Vec<PathBuf>);

impl Drop for Modes {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
        }
    }
}

fn hex(value: &Value) -> Vec<u8> {
    plain(value)
        .as_bytes()
        .chunks(2)
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).expect("hex is ASCII"), 16)
                .expect("a recorded byte is two hexadecimal digits")
        })
        .collect()
}

fn integer(value: &Value) -> u32 {
    match value {
        Value::Integer(number) => number
            .to_string()
            .parse()
            .expect("a recorded mode is a u32"),
        other => panic!("a recorded mode is an integer, not {other:?}"),
    }
}

fn edited(base: &Value, steps: &Value) -> Value {
    let mut value = base.clone();
    apply(&mut value, steps);
    value
}

fn place(at: &Path, name: &str, kind: &str, data: &Value) -> Option<Text> {
    let path = at.join(name);
    let bytes = match kind {
        "dir" => {
            folder(&path);
            return None;
        }
        "file" => hex(data),
        "json" => json::line(data).into_bytes(),
        "episode" => json::line(&edited(head("episode"), data)).into_bytes(),
        "lane" => json::line(&edited(head("lane"), data)).into_bytes(),
        "link" => {
            let target = string(data)
                .to_os()
                .expect("a recorded link target has bytes");
            symlink(target, &path)
                .unwrap_or_else(|error| panic!("{} is linked: {error}", path.display()));
            return None;
        }
        "fifo" => {
            let name =
                CString::new(path.as_os_str().as_bytes()).expect("a scratch path holds no NUL");
            // SAFETY: `name` is a NUL-terminated path that outlives the call.
            let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
            assert_eq!(made, 0, "{} is made a FIFO", path.display());
            return None;
        }
        "mode" => {
            fs::set_permissions(&path, fs::Permissions::from_mode(integer(data)))
                .unwrap_or_else(|error| panic!("{} takes its mode: {error}", path.display()));
            return None;
        }
        other => panic!("an entry of kind {other}"),
    };
    put(&path, &bytes);
    Some(Text::from(python::hexdigest(&bytes)))
}

fn pinned_bytes(context: &super::super::Context, key: &str) -> Vec<u8> {
    context
        .files
        .iter()
        .find(|(name, _)| *name == key)
        .and_then(|(_, data)| data.clone())
        .unwrap_or_else(|| panic!("the recorded context holds the file of {key}"))
}

fn set_pinned(context: &mut super::super::Context, key: &str, data: Option<Vec<u8>>) {
    let slot = context
        .files
        .iter_mut()
        .find(|(name, _)| *name == key)
        .unwrap_or_else(|| panic!("the recorded context holds the member {key}"));
    slot.1 = data;
}

/// `committed` holds the recorded context with the fault-injection profiles edited by `fis` and
/// the hardware manifest's bytes replaced as `manifest` gives them, beside the acceptance record
/// and the acceptance context the acceptance cases were recorded over, so the record's check
/// passes against that context.
fn committed(root: &Path, fis: Option<&Value>, manifest: Option<&Value>) -> Committed {
    let mut context = record_support::context(root.to_path_buf());
    if let Some(steps) = fis {
        apply(&mut context.fis, steps);
    }
    let recorded = pinned_bytes(&context, "hardware_profiles_sha256");
    let bytes = match manifest {
        None => recorded,
        Some(Value::String(_)) => hex(manifest.expect("a manifest stands")),
        Some(steps) => {
            let document = recovery_packages::parse(&recorded, &Text::from("hardware manifest"))
                .expect("the recorded manifest parses");
            json::line(&edited(&document, steps)).into_bytes()
        }
    };
    let document =
        recovery_packages::parse(&bytes, &Text::from("hardware manifest")).unwrap_or(Value::Null);
    set_pinned(&mut context, "hardware_profiles_sha256", Some(bytes));
    context.acceptance = Value::Object(context_support::record());
    Committed {
        context,
        acceptance_gates: Vec::new(),
        document,
        hit_gate_open: Vec::new(),
        quint_blocked: Value::Null,
        end_cases: Vec::new(),
        acceptance_ctx: context_support::context(),
        log: Value::Null,
    }
}

/// `owning` maps the acceptance judge's name to the digest the recorder's acceptance judgment
/// wrote as its `judge_sha256`, so a receipt built over that entry has the recorded bytes.
fn owning() -> Object {
    let mut owning = Object::new();
    owning.insert(ACCEPTANCE, head("acceptance_judge_sha256").clone());
    owning.insert(HIT_GATE, Value::String(Text::from("0".repeat(64))));
    owning
}

struct StandIn<'s> {
    asked: &'s RefCell<Vec<Value>>,
    credit: Option<Value>,
    raises: Option<Text>,
}

impl acceptance::Judges for StandIn<'_> {
    fn lane(
        &mut self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
    ) -> Result<Value, Refusal> {
        let module = module.map_or(Value::Null, |module| Value::String(module.clone()));
        self.asked.borrow_mut().push(Value::Array(vec![
            Value::String(job.clone()),
            module,
            Value::String(evidence.clone()),
            Value::String(revision.clone()),
        ]));
        match (&self.raises, &self.credit) {
            (Some(raises), _) => Err(Refusal::refused(raises.clone())),
            (None, Some(credit)) => Ok(credit.clone()),
            (None, None) => Err(Refusal::fault(Text::from("the row names no credit"))),
        }
    }

    fn package(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.asked.borrow_mut().push(Value::String(path.clone()));
        Err(Refusal::refused(Text::from(
            "the stand-in judges no package",
        )))
    }

    fn comparison(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.asked.borrow_mut().push(Value::String(path.clone()));
        Err(Refusal::refused(Text::from(
            "the stand-in judges no comparison",
        )))
    }

    fn sizing(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.asked.borrow_mut().push(Value::String(path.clone()));
        Err(Refusal::refused(Text::from(
            "the stand-in judges no sizing",
        )))
    }
}

fn sorted_texts(value: &Value) -> Value {
    let mut texts = text_list(value);
    texts.sort_by(|left, right| left.code_points().cmp(right.code_points()));
    Value::Array(texts.into_iter().map(Value::String).collect())
}

fn texts_of(paths: &std::collections::BTreeSet<PathBuf>) -> Value {
    let mut texts: Vec<Text> = paths
        .iter()
        .map(|path| Text::from_os(path.as_os_str()))
        .collect();
    texts.sort_by(|left, right| left.code_points().cmp(right.code_points()));
    Value::Array(texts.into_iter().map(Value::String).collect())
}

/// `entries` lists, sorted by path, each entry below `at` that [`listed`] reaches, with its kind
/// and a regular file's bytes, a link's target or a directory's mode. A case compares two such
/// listings to show the adapters left the tree as they found it.
fn entries(at: &Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    listed(at, &mut found);
    found.sort();
    found
}

fn listed(at: &Path, found: &mut Vec<(PathBuf, String)>) {
    let Ok(listing) = fs::read_dir(at) else {
        return;
    };
    for entry in listing.flatten() {
        let path = entry.path();
        let (shown, below) = match fs::symlink_metadata(&path) {
            Ok(status) if status.is_symlink() => {
                (format!("link {:?}", fs::read_link(&path).ok()), false)
            }
            Ok(status) if status.is_file() => (format!("file {:?}", fs::read(&path).ok()), false),
            Ok(status) if status.is_dir() => {
                (format!("dir {:o}", status.permissions().mode()), true)
            }
            Ok(status) => (format!("special {:?}", status.file_type()), false),
            Err(error) => (format!("unread {:?}", error.kind()), false),
        };
        found.push((path.clone(), shown));
        if below {
            listed(&path, found);
        }
    }
}

/// `judged` holds `got` to the recorded outcome `expected`. With `differs`, a sentence agrees
/// with the recorded one through the first place `differs` ends in both. With `kind_stated`, a
/// recorded fault stands against the hardware lane's refusal of a malformed manifest.
fn judged(
    name: &str,
    call: &str,
    got: &Result<Value, Refusal>,
    expected: &Value,
    differs: Option<&Text>,
    kind_stated: bool,
) {
    let expected = members(expected);
    match (
        got,
        expected.get("value"),
        expected.get("refusal"),
        expected.get("fault"),
    ) {
        (Ok(value), Some(recorded), None, None) => {
            let mut value = value.clone();
            if call == "acceptance" {
                let Value::Object(result) = &mut value else {
                    panic!("{name}: the acceptance result is an object");
                };
                let receipt = result.get("receipt").expect("the result holds its receipt");
                assert_eq!(
                    receipt_member(receipt, "judge_sha256"),
                    expected
                        .get("judge_sha256")
                        .expect("the row records the judge digest"),
                    "{name}: the receipt's judge digest"
                );
                let digest = Value::String(Text::from(canonical(receipt)));
                result.insert("receipt", digest);
            }
            assert_eq!(&value, recorded, "{name}: the value");
        }
        (Err(refusal), None, Some(Value::String(recorded)), None) => {
            assert_eq!(
                refusal.kind(),
                Kind::Refused,
                "{name}: a refusal, not {refusal:?}"
            );
            let sentence = refusal.sentence();
            match differs {
                None => assert_eq!(sentence, recorded, "{name}: the sentence"),
                Some(differs) => {
                    let through = |text: &Text| {
                        let codes: Vec<u32> = text.code_points().collect();
                        let marker: Vec<u32> = differs.code_points().collect();
                        let at = codes
                            .windows(marker.len())
                            .position(|window| window == marker.as_slice())
                            .unwrap_or_else(|| panic!("{name}: {text:?} holds {differs:?}"));
                        codes[..at + marker.len()].to_vec()
                    };
                    assert_eq!(
                        through(sentence),
                        through(recorded),
                        "{name}: {sentence:?} against {recorded:?}"
                    );
                }
            }
        }
        (Err(refusal), None, None, Some(_)) if kind_stated => {
            assert_eq!(
                refusal.kind(),
                Kind::Refused,
                "{name}: the stated refusal, not {refusal:?}"
            );
            assert!(
                refusal.sentence().starts_with(&Text::from(
                    "the hardware lane refuses its manifest: malformed hardware manifest: "
                )),
                "{name}: {:?}",
                refusal.sentence()
            );
        }
        (Err(refusal), None, None, Some(_)) => {
            assert_eq!(
                refusal.kind(),
                Kind::Fault,
                "{name}: a fault, not {refusal:?}"
            );
        }
        (got, ..) => panic!("{name}: {got:?} against the recorded {expected:?}"),
    }
}

fn receipt_member<'v>(receipt: &'v Value, key: &str) -> &'v Value {
    members(receipt)
        .get(key)
        .unwrap_or_else(|| panic!("the receipt holds {key}"))
}

fn text_list(value: &Value) -> Vec<Text> {
    items(value)
        .iter()
        .map(|item| string(item).clone())
        .collect()
}

/// `run` makes the row's entries under its own folder of `root`, calls the adapters the row names
/// on one value over stand-ins that give the recorded answers, and holds each outcome, `seen`,
/// the stand-ins' calls, `trees`, `opened` and each output guard to the row. `owning` and `edit`
/// let a case change the owning map and the context; it returns each call's outcome.
fn run(
    row: &Object,
    root: &Path,
    owning: &Object,
    checked: bool,
    edit: impl FnOnce(&mut Committed),
) -> Vec<Result<Value, Refusal>> {
    let name = plain(field(row, "name")).to_owned();
    let cwd = std::env::current_dir().expect("the working directory resolves");
    for (at, spelled) in [(root, "scratch root"), (cwd.as_path(), "working directory")] {
        let at = Text::from_os(at.as_os_str());
        assert_eq!(
            Text::from(at.repr()),
            text!("'", at, "'"),
            "{name}: the rows write the {spelled} into quoted sentences as it stands"
        );
    }
    let rooted = shifted(
        &Value::Object(row.clone()),
        string(head("root")),
        &Text::from_os(root.as_os_str()),
    );
    let moved = shifted(
        &rooted,
        string(head("cwd")),
        &Text::from_os(cwd.as_os_str()),
    );
    let recorded_plant = items(field(row, "plant"));
    let row = members(&moved);
    let here = root.join(plain(field(row, "folder")));
    folder(&here);
    let mut digests = BTreeMap::new();
    let mut modes = Modes(Vec::new());
    for (entry, as_recorded) in items(field(row, "plant")).iter().zip(recorded_plant) {
        let entry = items(entry);
        let (entry_name, kind) = (plain(&entry[0]), plain(&entry[1]));
        if kind == "mode" {
            modes.0.push(here.join(entry_name));
        }
        let own = place(&here, entry_name, kind, &entry[2]);
        if let (Some(own), Some(Value::String(recorded))) = (own, entry.get(3)) {
            let names_root = json::line(&items(as_recorded)[2]).contains("{root}");
            if names_root {
                digests.insert(recorded.clone(), own);
            } else {
                assert_eq!(&own, recorded, "{name}: the bytes of {entry_name}");
            }
        }
    }
    let mut ctx = committed(root, row.get("fis"), row.get("manifest"));
    for key in row.get("pinned").map_or(&[][..], items) {
        set_pinned(&mut ctx.context, plain(key), None);
    }
    edit(&mut ctx);
    let asked = RefCell::new(Vec::new());
    let answers = RefCell::new(
        row.get("answers")
            .map_or(&[][..], items)
            .iter()
            .cloned()
            .collect::<VecDeque<_>>(),
    );
    let lane = |platforms: &Value,
                profile_name: &Text,
                profile: &Value,
                receipts: &[Value],
                sha: &Text,
                revision: &Text| {
        asked.borrow_mut().push(Value::Array(vec![
            Value::String(profile_name.clone()),
            Value::String(Text::from(canonical(profile))),
            Value::String(Text::from(canonical(platforms))),
            Value::Array(receipts.to_vec()),
            Value::String(sha.clone()),
            Value::String(revision.clone()),
        ]));
        let answer = answers
            .borrow_mut()
            .pop_front()
            .expect("the script's lane function was asked as often");
        match members(&answer).get("reasons") {
            Some(reasons) => Ok(text_list(reasons)),
            None => Err(string(
                members(&answer)
                    .get("error")
                    .expect("an answer is reasons or an error"),
            )
            .clone()),
        }
    };
    let registered = Cell::new(0_usize);
    let handed = RefCell::new(Vec::new());
    let refusals =
        RefCell::new(items(row.get("registry").unwrap_or(&Value::Array(Vec::new()))).to_vec());
    let registry = |profiles: &Value| {
        registered.set(registered.get() + 1);
        handed
            .borrow_mut()
            .push(Value::String(Text::from(canonical(profiles))));
        let mut refusals = refusals.borrow_mut();
        match (!refusals.is_empty()).then(|| refusals.remove(0)) {
            Some(Value::String(refusal)) => Err(hardware_lane::Error::Refused(refusal)),
            Some(Value::Object(failed)) => {
                Err(hardware_lane::Error::System(std::io::Error::other(
                    plain(
                        failed
                            .get("system")
                            .expect("a failed check names its error"),
                    )
                    .to_owned(),
                )))
            }
            _ => Ok(()),
        }
    };
    let accepted = RefCell::new(Vec::new());
    let credit = row.get("credit").cloned();
    let raises = row.get("raises").map(|raises| string(raises).clone());
    let (command, environ): (Vec<OsString>, Environ) = (Vec::new(), Vec::new());
    let before = entries(&here);
    let adapters = Adapters::new(&ctx, &lane, owning, HIT_GATE, &command, root, &environ);
    let mut judges = OwningJudges::new(
        adapters,
        &ctx,
        &lane,
        owning,
        ACCEPTANCE,
        |_, _| {
            Box::new(StandIn {
                asked: &accepted,
                credit,
                raises,
            })
        },
        &registry,
    );
    let differs = row.get("differs").map(string);
    let kind_stated = row
        .get("stated")
        .is_some_and(|stated| plain(stated) == "kind");
    let mut outcomes = Vec::new();
    for call in items(field(row, "calls")) {
        let call = members(call);
        let at = items(field(call, "call"));
        judges.forget();
        let kind = plain(&at[0]);
        let got = match kind {
            "fis" => Judges::fis(&mut judges, string(&at[1]), &at[2], string(&at[3])),
            "lane" => {
                let module = match &at[2] {
                    Value::String(module) => Some(module),
                    _ => None,
                };
                Judges::lane(
                    &mut judges,
                    string(&at[1]),
                    module,
                    string(&at[3]),
                    string(&at[4]),
                )
            }
            "acceptance" => Judges::acceptance(&mut judges, string(&at[1])),
            other => panic!("a call of {other}"),
        };
        if checked {
            judged(
                &name,
                kind,
                &got,
                &swapped(field(call, "expected"), &digests),
                differs,
                kind_stated,
            );
            assert_eq!(
                Value::Object(Judges::seen(&judges).clone()),
                swapped(field(call, "seen"), &digests),
                "{name}: seen"
            );
        }
        outcomes.push(got);
    }
    if !checked {
        return outcomes;
    }
    let after = entries(&here);
    drop(modes);
    assert_eq!(
        before, after,
        "{name}: the adapters change no entry of the case's tree"
    );
    let asked = Value::Array(asked.take());
    assert!(
        python::same(&asked, field(row, "asked")),
        "{name}: the lane function's calls: {asked:?}"
    );
    assert!(
        answers.borrow().is_empty(),
        "{name}: the lane function is asked as often as the script's"
    );
    assert_eq!(
        Value::Array(accepted.take()),
        *field(row, "accepted"),
        "{name}: the acceptance judges' calls"
    );
    let count = |value: &Value| match value {
        Value::Integer(count) => count.to_string().parse::<usize>().expect("a count"),
        other => panic!("a count, not {other:?}"),
    };
    assert_eq!(
        registered.get(),
        count(field(row, "registered")),
        "{name}: the registry's checks"
    );
    assert_eq!(
        Value::Array(handed.take()),
        *field(row, "handed"),
        "{name}: the profiles the registry's check is handed"
    );
    assert_eq!(
        texts_of(judges.adapters().trees()),
        sorted_texts(field(row, "trees")),
        "{name}: trees"
    );
    assert_eq!(
        texts_of(judges.adapters().opened()),
        sorted_texts(field(row, "opened")),
        "{name}: opened"
    );
    let here_text = Text::from_os(here.as_os_str());
    for guard in row.get("guards").map_or(&[][..], items) {
        let guard = items(guard);
        let output = string(&guard[0]).replace(&Text::from("{here}"), &here_text);
        let got = guard_output(&output, judges.adapters(), &[]).map(|()| Value::Null);
        judged(&name, "guard_output", &got, &guard[1], None, false);
    }
    outcomes
}

const CASES: [&str; 17] = [
    "a_fault_injection_episode_binds_to_its_lane_receipt",
    "a_held_episode_bound_to_its_lane_receipt_verifies_through_the_adapter",
    "a_held_episode_verifies_only_under_the_fault_window_its_lane_receipt_witnesses",
    "each_refusal_of_the_episode_and_its_lane_receipt_fires_alone",
    "each_drift_sentence_fires_alone_and_all_five_in_order",
    "each_fault_of_the_episode_reading_beside_its_control",
    "the_episode_is_judged_under_the_pinned_manifest_bytes_the_hardware_lane_checks",
    "a_lane_receipt_of_another_revision_is_hashed_and_not_credited",
    "a_lane_receipt_of_the_revision_is_credited_by_the_acceptance_lane_runner_and_keeps_its_revision",
    "a_lane_tree_with_a_link_or_a_receipt_naming_no_revision_is_refused",
    "a_lane_path_that_loops_or_a_tree_that_cannot_be_listed_is_refused",
    "each_refusal_of_the_lane_tree_fires_alone",
    "the_real_acceptance_and_hit_gate_judges_grade_a_bare_input",
    "a_lane_path_of_the_acceptance_inputs_that_loops_is_refused_evidence_and_the_receipt_is_built",
    "an_output_naming_a_file_or_a_lane_tree_a_judge_read_is_refused",
    "an_output_naming_a_committed_input_or_a_file_the_acceptance_inputs_name_is_refused",
    "acceptance_inputs_naming_files_off_their_type_reach_the_acceptance_judge",
];

fn judge_case(case: &str) {
    assert!(CASES.contains(&case), "{case} stands in CASES");
    let root = Scratch::new("readiness-adapters");
    let owning = owning();
    // SAFETY: `geteuid` reads the process's effective user id and has no precondition.
    let superuser = unsafe { libc::geteuid() } == 0;
    for row in of_case(case) {
        let moded = items(field(row, "plant"))
            .iter()
            .any(|entry| plain(&items(entry)[1]) == "mode");
        if moded && superuser {
            eprintln!(
                "{}: skipped, the superuser lists and reads entries of any mode",
                plain(field(row, "name"))
            );
            continue;
        }
        let outcomes = run(row, &root.0, &owning, true, |_| {});
        if plain(field(row, "name")) == "a lane tree with a sealed directory" {
            let refusal = outcomes[0]
                .as_ref()
                .expect_err("a sealed directory is refused");
            assert!(
                refusal
                    .sentence()
                    .ends_with(&Text::from("Permission denied (os error 13)")),
                "{:?}",
                refusal.sentence()
            );
        }
    }
}

#[test]
fn a_fault_injection_episode_binds_to_its_lane_receipt() {
    judge_case("a_fault_injection_episode_binds_to_its_lane_receipt");
}

#[test]
fn a_held_episode_bound_to_its_lane_receipt_verifies_through_the_adapter() {
    judge_case("a_held_episode_bound_to_its_lane_receipt_verifies_through_the_adapter");
}

#[test]
fn a_held_episode_verifies_only_under_the_fault_window_its_lane_receipt_witnesses() {
    judge_case("a_held_episode_verifies_only_under_the_fault_window_its_lane_receipt_witnesses");
}

#[test]
fn each_refusal_of_the_episode_and_its_lane_receipt_fires_alone() {
    judge_case("each_refusal_of_the_episode_and_its_lane_receipt_fires_alone");
}

#[test]
fn each_drift_sentence_fires_alone_and_all_five_in_order() {
    judge_case("each_drift_sentence_fires_alone_and_all_five_in_order");
}

#[test]
fn each_fault_of_the_episode_reading_beside_its_control() {
    judge_case("each_fault_of_the_episode_reading_beside_its_control");
}

#[test]
fn the_episode_is_judged_under_the_pinned_manifest_bytes_the_hardware_lane_checks() {
    judge_case("the_episode_is_judged_under_the_pinned_manifest_bytes_the_hardware_lane_checks");
}

#[test]
fn a_lane_receipt_of_another_revision_is_hashed_and_not_credited() {
    judge_case("a_lane_receipt_of_another_revision_is_hashed_and_not_credited");
}

#[test]
fn a_lane_receipt_of_the_revision_is_credited_by_the_acceptance_lane_runner_and_keeps_its_revision()
{
    judge_case(
        "a_lane_receipt_of_the_revision_is_credited_by_the_acceptance_lane_runner_and_keeps_its_revision",
    );
}

#[test]
fn a_lane_tree_with_a_link_or_a_receipt_naming_no_revision_is_refused() {
    judge_case("a_lane_tree_with_a_link_or_a_receipt_naming_no_revision_is_refused");
}

#[test]
fn a_lane_path_that_loops_or_a_tree_that_cannot_be_listed_is_refused() {
    judge_case("a_lane_path_that_loops_or_a_tree_that_cannot_be_listed_is_refused");
}

#[test]
fn each_refusal_of_the_lane_tree_fires_alone() {
    judge_case("each_refusal_of_the_lane_tree_fires_alone");
}

#[test]
fn the_real_acceptance_and_hit_gate_judges_grade_a_bare_input() {
    judge_case("the_real_acceptance_and_hit_gate_judges_grade_a_bare_input");
}

#[test]
fn a_lane_path_of_the_acceptance_inputs_that_loops_is_refused_evidence_and_the_receipt_is_built() {
    judge_case(
        "a_lane_path_of_the_acceptance_inputs_that_loops_is_refused_evidence_and_the_receipt_is_built",
    );
}

#[test]
fn an_output_naming_a_file_or_a_lane_tree_a_judge_read_is_refused() {
    judge_case("an_output_naming_a_file_or_a_lane_tree_a_judge_read_is_refused");
}

#[test]
fn an_output_naming_a_committed_input_or_a_file_the_acceptance_inputs_name_is_refused() {
    assert_eq!(
        acceptance::INPUT_KEYS,
        ["comparisons", "lanes", "packages", "revision", "sizing"],
        "a new key of the acceptance inputs can name evidence that OwningJudges::acceptance \
         records for guard_output"
    );
    judge_case(
        "an_output_naming_a_committed_input_or_a_file_the_acceptance_inputs_name_is_refused",
    );
}

#[test]
fn acceptance_inputs_naming_files_off_their_type_reach_the_acceptance_judge() {
    judge_case("acceptance_inputs_naming_files_off_their_type_reach_the_acceptance_judge");
}

fn value_of(outcome: &Result<Value, Refusal>) -> &Object {
    match outcome {
        Ok(value) => members(value),
        Err(refusal) => panic!("a value, not {refusal:?}"),
    }
}

fn kind_of(outcome: &Result<Value, Refusal>) -> Kind {
    match outcome {
        Ok(value) => panic!("a refusal, not {value:?}"),
        Err(refusal) => refusal.kind(),
    }
}

#[test]
fn the_acceptance_receipt_carries_the_owning_maps_entry_as_its_judge_digest() {
    let root = Scratch::new("readiness-adapters");
    let bare = named("a bare acceptance input");
    let recorded = owning();
    let control = run(bare, &root.0, &recorded, true, |_| {});
    let receipt = value_of(&control[0]).get("receipt").expect("a receipt");
    assert_eq!(
        receipt_member(receipt, "judge_sha256"),
        recorded.get(ACCEPTANCE).expect("an entry")
    );
    let mut other = recorded.clone();
    other.insert(ACCEPTANCE, Value::String(Text::from("e".repeat(64))));
    let fresh = Scratch::new("readiness-adapters");
    let moved = run(bare, &fresh.0, &other, false, |_| {});
    let receipt = value_of(&moved[0]).get("receipt").expect("a receipt");
    assert_eq!(
        receipt_member(receipt, "judge_sha256"),
        &Value::String(Text::from("e".repeat(64)))
    );
    let identity = |outcome: &Result<Value, Refusal>| {
        members(value_of(outcome).get("identity").expect("an identity"))
            .get("receipt_sha256")
            .cloned()
    };
    assert_ne!(
        identity(&control[0]),
        identity(&moved[0]),
        "the receipt's digest covers its judge digest"
    );
    let mut absent = recorded.clone();
    absent.remove(ACCEPTANCE);
    let lacking = Scratch::new("readiness-adapters");
    let faulted = run(bare, &lacking.0, &absent, false, |_| {});
    assert_eq!(
        kind_of(&faulted[0]),
        Kind::Fault,
        "an owning map without the acceptance judge's entry"
    );
}

fn unlaned(
    _: &Value,
    _: &Text,
    _: &Value,
    _: &[Value],
    _: &Text,
    _: &Text,
) -> Result<Vec<Text>, Text> {
    Err(Text::from("the lane function judges no call of this case"))
}

fn admits(_: &Value) -> Result<(), hardware_lane::Error> {
    Ok(())
}

#[test]
fn of_two_offending_entries_the_first_by_name_is_named() {
    for (folders, planted, named_entry) in [
        (&[][..], &["b-pipe"][..], "b-pipe"),
        (&[], &["b-pipe", "a-link"], "a-link"),
        (&[], &["a-link", "b-pipe"], "a-link"),
        (&[], &["c-link", "b-pipe"], "b-pipe"),
        (&["a", "b"], &["b/y-pipe", "a/x-link"], "a/x-link"),
        (
            &["a", "a/s", "b"],
            &["b/y-pipe", "a/s/x-link"],
            "a/s/x-link",
        ),
    ] {
        let root = Scratch::new("readiness-adapters");
        let tree = root.0.join("lane");
        folder(&tree);
        for below in folders {
            folder(&tree.join(below));
        }
        for entry in planted {
            if entry.ends_with("link") {
                place(
                    &tree,
                    entry,
                    "link",
                    &Value::String(Text::from_os(root.0.as_os_str())),
                );
            } else {
                place(&tree, entry, "fifo", &Value::Null);
            }
        }
        let ctx = committed(&root.0, None, None);
        let owning = owning();
        let (command, environ): (Vec<OsString>, Environ) = (Vec::new(), Vec::new());
        let accepted = RefCell::new(Vec::new());
        let adapters = Adapters::new(
            &ctx, &unlaned, &owning, HIT_GATE, &command, &root.0, &environ,
        );
        let mut judges = OwningJudges::new(
            adapters,
            &ctx,
            &unlaned,
            &owning,
            ACCEPTANCE,
            |_, _| {
                Box::new(StandIn {
                    asked: &accepted,
                    credit: None,
                    raises: None,
                })
            },
            &admits,
        );
        let evidence = Text::from_os(tree.as_os_str());
        let refused = judges
            .lane(
                &Text::from("workspace"),
                None,
                &evidence,
                &Text::from("c".repeat(40)),
            )
            .expect_err("a tree with a link or a FIFO is refused");
        assert_eq!(
            refused.sentence(),
            &text!(
                "lane evidence ",
                evidence.repr(),
                " holds ",
                Text::from(named_entry).repr(),
                ", a symbolic link or special file"
            ),
            "{planted:?}"
        );
    }
}

/// Two values whose acceptance records differ in their pinned bytes alone each build their
/// acceptance judges over their own acceptance context and log, and each receipt names its own
/// record's digest.
#[test]
fn the_acceptance_judges_are_built_over_the_committed_values_own_context() {
    let root = Scratch::new("readiness-adapters");
    let inputs = root.0.join("acc.json");
    put(
        &inputs,
        br#"{"revision": "cccccccccccccccccccccccccccccccccccccccc"}"#,
    );
    let first = committed(&root.0, None, None);
    let mut second = committed(&root.0, None, None);
    let mut bytes = pinned_bytes(&second.context, "acceptance_sha256");
    bytes.push(b'\n');
    set_pinned(&mut second.context, "acceptance_sha256", Some(bytes));
    let digests: Vec<Text> = [&first, &second]
        .iter()
        .map(|ctx| {
            Text::from(python::hexdigest(&pinned_bytes(
                &ctx.context,
                "acceptance_sha256",
            )))
        })
        .collect();
    assert_ne!(digests[0], digests[1]);
    let owning = owning();
    let (command, environ): (Vec<OsString>, Environ) = (Vec::new(), Vec::new());
    for (at, ctx) in [&first, &second].into_iter().enumerate() {
        let handed = RefCell::new(Vec::new());
        let accepted = RefCell::new(Vec::new());
        let adapters = Adapters::new(
            ctx, &unlaned, &owning, HIT_GATE, &command, &root.0, &environ,
        );
        let mut judges = OwningJudges::new(
            adapters,
            ctx,
            &unlaned,
            &owning,
            ACCEPTANCE,
            |context, log| {
                handed
                    .borrow_mut()
                    .push((std::ptr::from_ref(context), std::ptr::from_ref(log)));
                Box::new(StandIn {
                    asked: &accepted,
                    credit: None,
                    raises: None,
                })
            },
            &admits,
        );
        assert_eq!(
            handed.borrow().as_slice(),
            &[(
                std::ptr::from_ref(&ctx.acceptance_ctx),
                std::ptr::from_ref(&ctx.log)
            )],
            "value {at}: the builder is handed that value's acceptance context and log, once"
        );
        let result = judges
            .acceptance(&Text::from_os(inputs.as_os_str()))
            .expect("a bare input is judged");
        let receipt = members(&result).get("receipt").expect("a receipt");
        assert_eq!(
            receipt_member(receipt, "record_sha256"),
            &Value::String(digests[at].clone()),
            "value {at}: the receipt names its own record's digest"
        );
        assert_ne!(
            receipt_member(receipt, "record_sha256"),
            &Value::String(digests[1 - at].clone())
        );
        assert!(
            accepted.borrow().is_empty(),
            "a bare input calls no acceptance judge"
        );
    }
}

#[test]
fn the_other_calls_are_the_first_adapters() {
    let root = Scratch::new("readiness-adapters");
    let record = root.0.join("gd.json");
    put(&record, br#"{"id": "GD-9", "date": "2026-11-20"}"#);
    let rehearsal = root.0.join("rehearsal.txt");
    put(&rehearsal, b"walked\n");
    let campaign = root.0.join("hit.json");
    put(&campaign, b"[]");
    let ctx = committed(&root.0, None, None);
    let owning = owning();
    let (command, environ): (Vec<OsString>, Environ) = (Vec::new(), Vec::new());
    let accepted = RefCell::new(Vec::new());
    let mut first = Adapters::new(
        &ctx, &unlaned, &owning, HIT_GATE, &command, &root.0, &environ,
    );
    let mut owning_judges = OwningJudges::new(
        Adapters::new(
            &ctx, &unlaned, &owning, HIT_GATE, &command, &root.0, &environ,
        ),
        &ctx,
        &unlaned,
        &owning,
        ACCEPTANCE,
        |_, _| {
            Box::new(StandIn {
                asked: &accepted,
                credit: None,
                raises: None,
            })
        },
        &admits,
    );
    let judges: &mut dyn Judges = &mut owning_judges;
    let texts = |path: &Path| Text::from_os(path.as_os_str());
    assert_eq!(
        format!("{:?}", judges.gameday(&texts(&record))),
        format!("{:?}", first.gameday(&texts(&record)))
    );
    assert_eq!(
        format!("{:?}", judges.rehearsal(&texts(&rehearsal))),
        format!("{:?}", first.rehearsal(&texts(&rehearsal)))
    );
    assert_eq!(
        format!("{:?}", judges.hit_gate(&texts(&campaign))),
        format!("{:?}", first.hit_gate(&texts(&campaign)))
    );
    assert_ne!(
        format!("{:?}", judges.gameday(&texts(&record))),
        format!("{:?}", judges.rehearsal(&texts(&record))),
        "the two reads give two results over one file"
    );
    assert_eq!(judges.seen(), first.seen());
    assert_eq!(judges.seen().len(), 3);
    judges.forget();
    assert!(judges.seen().is_empty());
    let absent = texts(&root.0.join("absent"));
    for evidence in [None, Some(&absent)] {
        assert_eq!(
            format!("{:?}", judges.rerun(evidence)),
            format!("{:?}", first.rerun(evidence))
        );
    }
    assert!(accepted.borrow().is_empty());
    assert_eq!(owning_judges.adapters().trees(), first.trees());
    assert_eq!(
        owning_judges.adapters().trees().len(),
        1,
        "the rerun records the named tree"
    );
}

#[test]
fn the_tree_listing_sees_an_entry_added_between_two_reads() {
    let root = Scratch::new("readiness-adapters");
    let tree = root.0.join("lane");
    folder(&tree);
    let before = entries(&root.0);
    assert_eq!(before, entries(&root.0), "two listings of one tree agree");
    put(&tree.join("added.json"), b"{}");
    assert_ne!(
        before,
        entries(&root.0),
        "a listing holds an entry added below the root"
    );
}

#[test]
fn the_tree_listing_sees_a_file_rewritten_in_place() {
    let root = Scratch::new("readiness-adapters");
    let file = root.0.join("receipt.json");
    put(&file, b"{}");
    let before = entries(&root.0);
    assert_eq!(before, entries(&root.0), "two listings of one tree agree");
    fs::write(&file, b"[]").expect("the file is rewritten");
    assert_ne!(before, entries(&root.0), "a listing holds a file's bytes");
}

#[test]
fn each_row_belongs_to_a_running_case_and_each_control_gives_another_value() {
    let mut names = std::collections::BTreeSet::new();
    for row in rows() {
        let name = plain(field(row, "name"));
        assert!(names.insert(name), "the row {name} is named once");
        assert!(
            CASES.contains(&plain(field(row, "case"))),
            "{name}: its case runs"
        );
    }
    for case in CASES {
        of_case(case);
    }
    let last = |row: &Object| {
        field(
            members(items(field(row, "calls")).last().expect("a row calls")),
            "expected",
        )
        .clone()
    };
    for row in rows() {
        let Some(control) = row.get("control") else {
            continue;
        };
        let name = plain(field(row, "name"));
        let theirs = last(named(plain(control)));
        assert!(
            members(&theirs).get("value").is_some(),
            "{name}: its control gives a value"
        );
        assert_ne!(
            theirs,
            last(row),
            "{name}: its control gives another outcome"
        );
    }
}

#[test]
fn the_manifest_is_kept_after_its_first_admission_and_checked_again_after_a_refusal() {
    let root = Scratch::new("readiness-adapters");
    let ctx = committed(&root.0, None, None);
    let owning = owning();
    let (command, environ): (Vec<OsString>, Environ) = (Vec::new(), Vec::new());
    let accepted = RefCell::new(Vec::new());
    let checks = Cell::new(0_usize);
    let registry = |_: &Value| {
        checks.set(checks.get() + 1);
        if checks.get() == 1 {
            Err(hardware_lane::Error::Refused(Text::from(
                "the registry differs",
            )))
        } else {
            Ok(())
        }
    };
    let mut judges = OwningJudges::new(
        Adapters::new(
            &ctx, &unlaned, &owning, HIT_GATE, &command, &root.0, &environ,
        ),
        &ctx,
        &unlaned,
        &owning,
        ACCEPTANCE,
        |_, _| {
            Box::new(StandIn {
                asked: &accepted,
                credit: None,
                raises: None,
            })
        },
        &registry,
    );
    let refused = judges
        .manifest()
        .map(|_| ())
        .expect_err("the registry refuses");
    assert_eq!(refused.kind(), Kind::Refused);
    assert_eq!(
        refused.sentence(),
        &Text::from("the hardware lane refuses its manifest: the registry differs")
    );
    let document = recovery_packages::parse(
        &pinned_bytes(&ctx.context, "hardware_profiles_sha256"),
        &Text::from("hardware manifest"),
    )
    .expect("the recorded manifest parses");
    let platforms = Value::Object(
        hardware_lane::check_manifest(&document)
            .expect("the recorded manifest passes")
            .clone(),
    );
    let profiles = members(&document)
        .get("profiles")
        .expect("the manifest holds profiles");
    for call in 0..2 {
        let (kept_platforms, kept_profiles, sha256) =
            judges.manifest().expect("the registry admits");
        assert_eq!(kept_platforms, &platforms, "call {call}: the platform rows");
        assert_eq!(
            &Value::Object(kept_profiles.clone()),
            profiles,
            "call {call}: the profiles"
        );
        assert_eq!(
            &Value::String(sha256.clone()),
            head("manifest_sha256"),
            "call {call}: the manifest's digest"
        );
    }
    assert_eq!(
        checks.get(),
        2,
        "the refused call and the first admitted call check the registry"
    );
    assert!(accepted.borrow().is_empty());
}

#[test]
fn a_pinned_key_held_twice_is_a_fault() {
    let owning = owning();
    for (row, key) in [
        ("a bare acceptance input", "acceptance_sha256"),
        (
            "a manifest the hardware lane admits, judged twice",
            "hardware_profiles_sha256",
        ),
        ("an episode read whole", "fis_profiles_sha256"),
    ] {
        let control = Scratch::new("readiness-adapters");
        for outcome in run(named(row), &control.0, &owning, false, |_| {}) {
            assert!(outcome.is_ok(), "{row}: the control is judged: {outcome:?}");
        }
        for first in [true, false] {
            let root = Scratch::new("readiness-adapters");
            let outcomes = run(named(row), &root.0, &owning, false, |ctx| {
                let slot = (key, Some(b"{}".to_vec()));
                if first {
                    ctx.context.files.insert(0, slot);
                } else {
                    ctx.context.files.push(slot);
                }
            });
            for outcome in &outcomes {
                assert_eq!(kind_of(outcome), Kind::Fault, "{row}: {key} held twice");
            }
        }
    }
}
