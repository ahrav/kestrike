//! Each case lays a scratch checkout from the fixtures of `registry_recorded.json` and holds
//! [`registry_rows`] to the row's recorded result. The rows come from the registry check of the
//! Python hardware lane at the commit and blobs the document's `recorded` member names.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use super::*;
use crate::json;
use crate::paths::tests::Scratch;

static RECORDED: LazyLock<Value> = LazyLock::new(|| {
    json::parse_unique(include_str!("registry_recorded.json")).expect("the document is JSON")
});

/// `STATED` maps row names to the library's messages where Python reports an interpreter exception.
const STATED: [(&str, &str); 4] = [
    ("a profile without roles", "the profile p holds no roles"),
    ("a role without cases", "the role p/r holds no cases"),
    ("a case without an id", "a case of the role p/r holds no id"),
    ("profiles that are a list", "the profiles is no object"),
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
        _ => {
            let Some(Value::Array(rows)) = document.get_mut("rows") else {
                panic!("the registry lists its rows")
            };
            rows.retain(|row| string(at(row, "class")) != CLASS);
        }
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
        _ => {}
    }
    let given = if matches!(at(row, "link"), Value::Bool(true)) {
        let link = scratch.0.join("link");
        std::os::unix::fs::symlink(&root, &link).expect("the link is made");
        link
    } else {
        root.clone()
    };
    (root, given)
}

fn checked(row: &Value) -> (PathBuf, Result<Object, hardware_lane::Error>, Scratch) {
    let scratch = Scratch::new("registry-rows");
    let (root, given) = laid(&scratch, row);
    let profiles = profiles_of(string(at(row, "profiles")));
    (root, registry_rows(&given, &profiles), scratch)
}

#[test]
fn each_recorded_row_holds_outside_the_stated_differences() {
    assert_eq!(rows().len(), 17);
    let mut stated = 0;
    for row in rows() {
        let name = string(at(row, "name"));
        let (root, found, _scratch) = checked(row);
        let Value::Object(result) = at(row, "result") else {
            panic!("{name}: the result is an object")
        };
        let expand = |text: &Value| string(text).replace("{root}", root.to_str().expect("UTF-8"));
        match (found, result.iter().next().expect("one member")) {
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
            (Err(hardware_lane::Error::System(error)), (kind, _)) if *kind == "fault" => {
                stated += 1;
                let (_, tool) = STATED
                    .iter()
                    .find(|(row, _)| *row == name)
                    .unwrap_or_else(|| panic!("{name}: no stated sentence"));
                assert_eq!(error.to_string(), *tool, "{name}");
            }
            (found, recorded) => panic!("{name}: {found:?}, recorded {recorded:?}"),
        }
    }
    assert_eq!(stated, STATED.len() + READER.len());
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
