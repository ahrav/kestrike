//! Each case lays a scratch checkout from the fixtures of `registry_recorded.json` and holds
//! [`registry_rows`] to the row's recorded result. The document's `recorded` member names the commit
//! whose registry check gave the rows, the blob of each file that check loaded there, and the
//! recorder's program whole; [`recording`] checks that member against the repository's objects.
//!
//! A change that departs by intent from a rule the recorded check held removes the rows that rule
//! decides in the same change and names them there with its reason; the repository's history keeps
//! the rows.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use super::*;
use crate::git::REPOSITORY_VARIABLES;
use crate::json;
use crate::paths::tests::Scratch;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("registry_recorded.json")).expect("the document is JSON")
});

/// The files the recorder of a document of this directory loads from the commit its head names.
pub(in crate::hardware_host) const LOADED: [&str; 3] = [
    "scripts/hardware-lane.py",
    "scripts/select-tests.py",
    "scripts/reproduce-test.py",
];

/// The members of a recorded document's head, in the document's order.
const HEAD: [&str; 7] = [
    "commit",
    "interpreter",
    "machine",
    "command",
    "blobs",
    "recorder",
    "in_source",
];

/// `recording` checks the head of a recorded document against Git blobs and the names of
/// `in_source`, the constants of expected values that the case's source holds. The head holds the
/// members of [`HEAD`] alone: a full commit name, the interpreter `3.9.25`, a machine, the command
/// that starts the recorder on that commit, the blob of each file of [`LOADED`], the recorder's
/// program, and under `in_source` one sentence for each name of `in_source`. Git reads each loaded
/// file at the commit without replacement objects, and the bytes it gives hash to the blob the head
/// names.
///
/// # Errors
///
/// `recording` returns `Err` with a message that identifies the first failed check.
pub(in crate::hardware_host) fn recording(head: &Value, in_source: &[&str]) -> Result<(), String> {
    let Value::Object(head) = head else {
        return Err("the head is no object".to_owned());
    };
    let names = |object: &Object| -> Vec<String> {
        object.iter().map(|(name, _)| name.to_string()).collect()
    };
    if names(head) != HEAD {
        return Err(format!("the head holds {:?}", names(head)));
    }
    let said = |name: &str| match head.get(name) {
        Some(Value::String(text)) => text.to_str().map(str::to_owned),
        _ => None,
    };
    let said = |name: &str| said(name).ok_or_else(|| format!("the head's {name} is no text"));
    let commit = said("commit")?;
    let hexadecimal = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if commit.len() != 40 || !commit.bytes().all(hexadecimal) {
        return Err(format!("{commit:?} is no full commit name"));
    }
    if said("interpreter")? != "3.9.25" {
        return Err(format!("the interpreter {:?}", said("interpreter")?));
    }
    if said("machine")?.is_empty() {
        return Err("the head names no machine".to_owned());
    }
    let start = format!("python3 -I -B <recorder> {commit} crates/kestrike-tools/src/");
    if !said("command")?.starts_with(&start) {
        return Err(format!("the command {:?}", said("command")?));
    }
    let recorder = said("recorder")?;
    if !recorder.contains("--no-replace-objects") || !recorder.contains(LOADED[0]) {
        return Err("the recorder's program names no loaded file".to_owned());
    }
    let Some(Value::Object(marks)) = head.get("in_source") else {
        return Err("the head's in_source is no object".to_owned());
    };
    let sentences = marks
        .iter()
        .all(|(_, mark)| matches!(mark, Value::String(mark) if !mark.is_empty()));
    if names(marks) != in_source || !sentences {
        return Err(format!("in_source holds {:?}", names(marks)));
    }
    let Some(Value::Object(blobs)) = head.get("blobs") else {
        return Err("the head's blobs are no object".to_owned());
    };
    if names(blobs) != LOADED {
        return Err(format!("the blobs are of {:?}", names(blobs)));
    }
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (path, blob) in blobs.iter() {
        let mut git = Command::new("git");
        git.arg("--no-replace-objects").arg("-C").arg(&top);
        git.args(["cat-file", "blob", &format!("{commit}:{path}")]);
        for variable in REPOSITORY_VARIABLES {
            git.env_remove(variable);
        }
        let read = git
            .stdin(Stdio::null())
            .output()
            .map_err(|error| format!("git: {error}"))?;
        if !read.status.success() {
            return Err(format!("the repository holds no {path} at {commit}"));
        }
        let found = crate::red_green::tree::blob_id::<sha1::Sha1>(&read.stdout);
        if !matches!(blob, Value::String(named) if *named == found.as_str()) {
            return Err(format!("{path} at {commit} is the blob {found}"));
        }
    }
    Ok(())
}

/// Each `STATED` tuple holds a row's name, one string that joins the class and the message of the
/// exception the script raises on that row, and the library's sentence, in that order.
const STATED: [(&str, &str, &str); 4] = [
    (
        "a profile without roles",
        "KeyError: 'roles'",
        "the profile p holds no roles",
    ),
    (
        "a role without cases",
        "KeyError: 'cases'",
        "the role p/r holds no cases",
    ),
    (
        "a case without an id",
        "KeyError: 'id'",
        "a case of the role p/r holds no id",
    ),
    (
        "profiles that are a list",
        "AttributeError: 'list' object has no attribute 'values'",
        "the profiles is no object",
    ),
];

fn at<'a>(value: &'a Value, key: &str) -> &'a Value {
    match value {
        Value::Object(object) => object.get(key).unwrap_or_else(|| panic!("no member {key}")),
        _ => panic!("{key} is read of no object"),
    }
}

fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a text of the fixture is UTF-8"),
        other => panic!("{other:?} is no text"),
    }
}

fn rows() -> &'static [Value] {
    match at(&RECORDED, "rows") {
        Value::Array(rows) => rows,
        _ => panic!("the rows are an array"),
    }
}

fn fixture(name: &str) -> Value {
    at(at(&RECORDED, "fixtures"), name).clone()
}

fn written(path: &Path, bytes: &[u8]) {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .expect("the scratch file is new");
    file.write_all(bytes).expect("the scratch file is written");
}

fn case(id: &str) -> Value {
    let mut case = Object::new();
    case.insert("id", Value::String(Text::from(id)));
    Value::Object(case)
}

fn one(key: &str, value: Value) -> Value {
    let mut object = Object::new();
    object.insert(key, value);
    Value::Object(object)
}

fn profiles_of(edit: &str) -> Value {
    let mut profiles = fixture("profiles");
    let cases = || vec![case("h::one")];
    let with = |profiles: &mut Value, cases: Vec<Value>| {
        let Value::Object(top) = profiles else {
            panic!("the profiles are an object")
        };
        let role = one("cases", Value::Array(cases));
        top.insert("p", one("roles", one("r", role)));
    };
    let extra = |ids: &[&str]| ids.iter().copied().map(case).collect::<Vec<_>>();
    match edit {
        "committed" => {}
        "added" => with(
            &mut profiles,
            [cases(), extra(&["b::a_case_with_no_row"])].concat(),
        ),
        "dropped" => with(&mut profiles, Vec::new()),
        "both" => with(
            &mut profiles,
            extra(&["b::a_case_with_no_row", "A::a_case_with_no_row"]),
        ),
        "twice" => with(&mut profiles, [cases(), cases()].concat()),
        "another-cfg" => with(
            &mut profiles,
            [cases(), extra(&["h::another_cfg"])].concat(),
        ),
        "another-target" => with(
            &mut profiles,
            [cases(), extra(&["h::another_target"])].concat(),
        ),
        "another-class" => with(
            &mut profiles,
            [cases(), extra(&["h::another_class"])].concat(),
        ),
        "empty" => return Value::Object(Object::new()),
        "no-roles" => return one("p", Value::Object(Object::new())),
        "no-cases" => return one("p", one("roles", one("r", Value::Object(Object::new())))),
        "no-id" => {
            let role = one("cases", Value::Array(vec![Value::Object(Object::new())]));
            return one("p", one("roles", one("r", role)));
        }
        "list" => return Value::Array(Vec::new()),
        other => panic!("no profiles edit {other}"),
    }
    profiles
}

/// `laid` writes the registry and the catalog under `<scratch>/root`, and the inventory where the
/// row's `inventory` is null or `cut`. It returns `(root, given)`: `given` is `<scratch>/link`, a
/// symlink to `root`, where `link` is true, and `root` otherwise.
fn laid(scratch: &Scratch, row: &Value) -> (PathBuf, PathBuf) {
    let root = scratch.0.join("root");
    for directory in ["scripts", "verification"] {
        fs::create_dir_all(root.join(directory)).expect("the scratch directory is made");
    }
    let mut registry = fixture("registry");
    let Value::Object(document) = &mut registry else {
        panic!("the registry is an object")
    };
    match at(row, "registry") {
        Value::Null => {}
        edit if string(edit) == "baseline" => {
            document.insert("baseline", Value::String(Text::from("0".repeat(40))));
        }
        edit if string(edit) == "no-hardware" => {
            let Some(Value::Array(rows)) = document.get_mut("rows") else {
                panic!("the registry lists its rows")
            };
            rows.retain(|row| string(at(row, "class")) != CLASS);
        }
        edit => panic!("no registry edit {edit:?}"),
    }
    written(
        &root.join("scripts/test-registry.json"),
        json::text(&registry).as_bytes(),
    );
    written(
        &root.join("verification/obligations.json"),
        json::text(&fixture("catalog")).as_bytes(),
    );
    let inventory = root.join("scripts/test-inventory.json");
    match at(row, "inventory") {
        Value::Null => written(&inventory, json::text(&fixture("inventory")).as_bytes()),
        edit if string(edit) == "cut" => written(&inventory, b"{"),
        edit if string(edit) == "absent" => {}
        edit => panic!("no inventory edit {edit:?}"),
    }
    let given = match at(row, "link") {
        Value::Bool(true) => {
            let link = scratch.0.join("link");
            std::os::unix::fs::symlink(&root, &link).expect("the link is made");
            link
        }
        Value::Bool(false) => root.clone(),
        link => panic!("the row's link is {link:?}"),
    };
    (root, given)
}

fn checked(row: &Value) -> (PathBuf, Result<Object, hardware_lane::Error>, Scratch) {
    let scratch = Scratch::new("registry-rows");
    let (root, given) = laid(&scratch, row);
    let profiles = profiles_of(string(at(row, "profiles")));
    (root, registry_rows(&given, &profiles), scratch)
}

const CENSUS: [(&str, usize); 3] = [("fault", 4), ("refused", 13), ("rows", 3)];

const MERGE_BASE: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";

#[test]
fn each_recorded_row_holds_outside_the_stated_differences() {
    let mut stated = 0;
    let mut census = BTreeMap::new();
    for row in rows() {
        let name = string(at(row, "name"));
        let (root, found, _scratch) = checked(row);
        let Value::Object(result) = at(row, "result") else {
            panic!("{name}: the result is an object")
        };
        assert_eq!(result.len(), 1, "{name}: one result");
        let expand = |text: &Value| string(text).replace("{root}", root.to_str().expect("UTF-8"));
        let (kind, recorded) = result.iter().next().expect("one member");
        *census
            .entry(kind.to_str().expect("UTF-8").to_owned())
            .or_insert(0) += 1;
        match (found, (kind, recorded)) {
            (Ok(found), (kind, Value::Object(recorded))) if *kind == "rows" => {
                assert_eq!(&found, recorded, "{name}");
            }
            (Err(hardware_lane::Error::Refused(sentence)), (kind, recorded))
                if *kind == "refused" =>
            {
                let recorded = expand(recorded);
                match READER.iter().find(|(row, _, _)| *row == name) {
                    Some((_, lane, tool)) => {
                        stated += 1;
                        let (head, reason) = recorded
                            .split_once("test-inventory.json: ")
                            .expect("the recorded sentence names the inventory");
                        assert!(reason.starts_with(lane), "{name}: {reason}");
                        let whole = format!("{head}test-inventory.json: {tool}");
                        assert_eq!(sentence, Text::from(whole), "{name}");
                    }
                    None => assert_eq!(sentence, Text::from(recorded), "{name}"),
                }
            }
            (Err(hardware_lane::Error::System(error)), (kind, fault)) if *kind == "fault" => {
                stated += 1;
                let (_, raised, tool) = STATED
                    .iter()
                    .find(|(row, _, _)| *row == name)
                    .unwrap_or_else(|| panic!("{name}: no stated sentence"));
                assert_eq!(string(fault), *raised, "{name}: the script's exception");
                assert_eq!(error.to_string(), *tool, "{name}");
            }
            (found, recorded) => panic!("{name}: {found:?}, recorded {recorded:?}"),
        }
    }
    assert_eq!(stated, STATED.len() + READER.len());
    let census: Vec<(&str, usize)> = census
        .iter()
        .map(|(kind, count)| (kind.as_str(), *count))
        .collect();
    assert_eq!(census, CENSUS, "the rows of each kind");
}

#[test]
fn the_head_names_the_commit_and_the_blob_of_each_file_the_recorder_loaded() {
    let head = at(&RECORDED, "recorded");
    recording(head, &["STATED", "READER"]).expect("the head holds");
    assert_eq!(string(at(head, "commit")), MERGE_BASE);
}

#[test]
fn a_head_of_another_commit_blob_interpreter_or_member_is_refused() {
    let head = at(&RECORDED, "recorded");
    let edited = |edit: &dyn Fn(&mut Object)| {
        let Value::Object(mut head) = head.clone() else {
            panic!("the head is an object")
        };
        edit(&mut head);
        recording(&Value::Object(head), &["STATED", "READER"])
    };
    let text = |text: &str| Value::String(Text::from(text));
    let blob = |edit: &dyn Fn(&mut Object)| {
        edited(&|head| match head.get_mut("blobs") {
            Some(Value::Object(blobs)) => edit(blobs),
            _ => panic!("the blobs are an object"),
        })
    };
    let zeros = "0".repeat(40);
    let elsewhere = |head: &mut Object| {
        let Some(Value::String(command)) = head.get("command") else {
            panic!("the command is a text")
        };
        let command = command.to_str().expect("UTF-8").replace(MERGE_BASE, &zeros);
        head.insert("command", text(&command));
        head.insert("commit", text(&zeros));
    };
    let refusals = [
        (
            edited(&elsewhere),
            "the repository holds no scripts/hardware-lane.py at 0000",
        ),
        (
            edited(&|head| *head.get_mut("commit").expect("a commit") = text("7592e8ab22ec")),
            "is no full commit name",
        ),
        (
            edited(&|head| *head.get_mut("interpreter").expect("a release") = text("3.9.24")),
            "the interpreter",
        ),
        (
            edited(&|head| *head.get_mut("recorder").expect("a program") = text("")),
            "the recorder's program",
        ),
        (
            edited(&|head| drop(head.remove("recorder"))),
            "the head holds",
        ),
        (
            edited(&|head| drop(head.remove("in_source"))),
            "the head holds",
        ),
        (
            edited(&|head| head.insert("note", text("a member the head does not hold"))),
            "the head holds",
        ),
        (
            blob(&|blobs| *blobs.get_mut(LOADED[0]).expect("a blob") = text(&"1".repeat(40))),
            "is the blob 1e353d5d2597a7036225570dbe0c15c9662eb969",
        ),
        (
            blob(&|blobs| drop(blobs.remove(LOADED[2]))),
            "the blobs are of",
        ),
        (recording(head, &["STATED"]), "in_source holds"),
    ];
    for (refusal, words) in refusals {
        let sentence = refusal.expect_err(words);
        assert!(sentence.contains(words), "{sentence}");
    }
}

const READER: [(&str, &str, &str); 3] = [
    (
        "an inventory that is no JSON",
        "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
        "expected a key at byte 1",
    ),
    (
        "an inventory that is absent",
        "[Errno 2] No such file or directory: '",
        "No such file or directory (os error 2)",
    ),
    (
        "an unreadable inventory under a root reached through a link",
        "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
        "expected a key at byte 1",
    ),
];

#[test]
fn the_check_calls_each_loader_once_with_the_resolved_paths() {
    let scratch = Scratch::new("registry-calls");
    let (root, given) = laid(&scratch, rows().last().expect("a row"));
    assert_ne!(root, given, "the last row is reached through a link");
    let (mut inventories, mut registries) = (Vec::new(), Vec::new());
    let baseline = string(at(&fixture("inventory"), "baseline")).to_owned();
    let found = rows_through(
        &given,
        &profiles_of("committed"),
        |inventory, registry, catalog| {
            inventories.push([
                inventory.to_owned(),
                registry.to_owned(),
                catalog.to_owned(),
            ]);
            Ok(fixture("inventory"))
        },
        |registry, named| {
            registries.push((registry.to_owned(), named.to_owned()));
            load_registry(registry, named)
        },
    );
    assert_eq!(found.expect("admitted").len(), 2);
    let scripts = root.join("scripts");
    assert_eq!(
        inventories,
        [[
            scripts.join("test-inventory.json"),
            scripts.join("test-registry.json"),
            root.join("verification/obligations.json"),
        ]]
    );
    assert_eq!(registries, [(scripts.join("test-registry.json"), baseline)]);
}

#[test]
fn a_link_at_a_file_s_last_component_is_refused() {
    for path in [
        "scripts/test-inventory.json",
        "scripts/test-registry.json",
        "verification/obligations.json",
    ] {
        let scratch = Scratch::new("registry-link");
        let (root, _) = laid(&scratch, &rows()[0]);
        let profiles = profiles_of("committed");
        registry_rows(&root, &profiles).expect("the files reached by name are admitted");
        let moved = scratch.0.join("moved.json");
        fs::rename(root.join(path), &moved).expect("the file is moved");
        std::os::unix::fs::symlink(&moved, root.join(path)).expect("the link is made");
        let Err(hardware_lane::Error::Refused(sentence)) = registry_rows(&root, &profiles) else {
            panic!("{path}: a link is admitted")
        };
        let sentence = sentence.to_string();
        assert!(
            sentence.starts_with("the registry was refused: unreadable input "),
            "{path}: {sentence}"
        );
    }
}
