use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use super::{
    EXTENSION, SPELLED, TAG, linked_source, named, named_sources, production, source_files,
    urlsplit,
};
use crate::environ;
use crate::fixtures::tests::script;
use crate::hit_gate::Kind;
use crate::json::{Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::tracked_tree::{self, git, starts};
use crate::paths::tests::Scratch;
use crate::readiness::documents_support::{self, text, text_of};
use crate::text::Text;

const RECORDED: &str = include_str!("citations_recorded.json");
const FOLDER: &str = "docs/runbooks/failover";

static VALUES: LazyLock<Object> =
    LazyLock::new(|| documents_support::object(RECORDED).unwrap_or_else(|why| panic!("{why}")));

fn member(name: &str) -> &'static Value {
    VALUES
        .get(name)
        .unwrap_or_else(|| panic!("the values file holds {name}"))
}

fn texts(paths: &[Text]) -> Value {
    Value::Array(paths.iter().cloned().map(Value::String).collect())
}

fn optional(path: Option<String>) -> Value {
    path.map_or(Value::Null, |path| text(&path))
}

fn listing(value: &Value) -> BTreeMap<Text, Vec<Text>> {
    let Value::Object(listed) = value else {
        panic!("a listing is an object, not {value:?}");
    };
    listed
        .iter()
        .map(|(name, paths)| (name.clone(), strings(paths)))
        .collect()
}

fn strings(value: &Value) -> Vec<Text> {
    let Value::Array(items) = value else {
        panic!("a list of texts is an array, not {value:?}");
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => text.clone(),
            other => panic!("a listed path is a text, not {other:?}"),
        })
        .collect()
}

fn pair(value: &Value) -> (&Value, &Value) {
    match value {
        Value::Array(items) if items.len() == 2 => (&items[0], &items[1]),
        other => panic!("a pair is an array of two, not {other:?}"),
    }
}

#[test]
fn each_form_compiles() {
    for form in [&TAG, &EXTENSION, &SPELLED] {
        LazyLock::force(form);
    }
}

/// `evaluated` applies the function a row's `use` names to its input, the listing of
/// `named_sources` rows being the values file's member `listing`.
fn evaluated(used: &str, input: &str) -> Value {
    match used {
        "urlsplit" => optional(urlsplit(input)),
        "linked_source" => optional(linked_source(input, FOLDER).expect("the row's input decodes")),
        "named" => Value::Bool(named(input)),
        "tag" => text(&TAG.replace_all(input, "")),
        "extension" => Value::Bool(EXTENSION.is_match(input)),
        "named_sources" => texts(&named_sources(input, &listing(member("listing")))),
        other => panic!("no row uses {other}"),
    }
}

#[test]
fn each_recorded_row_gives_the_recorded_result_and_each_pair_differs_in_one_character() {
    let rows = documents_support::rows(&VALUES);
    assert!(rows.len() > 100, "the values file records its rows");
    for row in &rows {
        assert_eq!(
            &evaluated(row.used, row.input),
            row.result,
            "{} ({}) over {:?}",
            row.name,
            row.used,
            row.input
        );
    }
    assert!(documents_support::pairs_hold(&rows) > 40);
}

/// `cargo` and `python` are the commands a `Sources` names, and `cargo` reports the path of `lister`.
/// All three append their names to `log` as they start. `lister` prints a `module` row for each input
/// line that matches `mod [a-z_]*;` exactly, with an optional `#[cfg(test)] ` prefix: the prefix
/// selects `gated` and a bare declaration selects `production`. `python` exits 1.
struct StandIns {
    cargo: OsString,
    python: OsString,
    log: std::path::PathBuf,
}

fn stand_ins(directory: &Path) -> StandIns {
    let (cargo, lister, python) = (
        directory.join("cargo"),
        directory.join("lister"),
        directory.join("python"),
    );
    let log = directory.join("starts.log");
    let (shown, logged) = (
        lister.to_str().expect("a scratch path is UTF-8"),
        log.to_str().expect("a scratch path is UTF-8"),
    );
    assert!(
        !format!("{shown}{logged}").contains(['"', '\\', '\'']),
        "the stand-ins' paths need no escape"
    );
    script(
        &cargo,
        &format!(
            "#!/bin/sh\necho cargo >> '{logged}'\necho '{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"source-anchors\"}},\"executable\":\"{shown}\"}}'\n"
        ),
    );
    script(
        &lister,
        &format!(
            "#!/bin/sh\necho lister >> '{logged}'\n/usr/bin/sed -n -e 's/^#\\[cfg(test)\\] mod \\([a-z_]*\\);$/gated\\tmodule\\tmod \\1/p' -e 's/^mod \\([a-z_]*\\);$/production\\tmodule\\tmod \\1/p'\n"
        ),
    );
    script(
        &python,
        &format!("#!/bin/sh\necho python >> '{logged}'\nexit 1\n"),
    );
    StandIns {
        cargo: cargo.into_os_string(),
        python: python.into_os_string(),
        log,
    }
}

fn built(root: &Path, tools: &StandIns) -> Sources {
    tracked_tree::sources(root)
        .with_cargo(tools.cargo.clone())
        .with_python(tools.python.clone())
}

fn tree(scratch: &Scratch, files: &[(&str, &str)]) -> std::path::PathBuf {
    let root = scratch.0.join("tree");
    for (path, content) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the file's directory is made");
        fs::write(&path, content).expect("the file is written");
    }
    root
}

/// The inventory matches the recorded listing under the default, glob, literal and case-insensitive
/// pathspec modes, and each recorded citation names the recorded files. An untracked file that ends in
/// a cited tail changes no citation's reading.
#[test]
fn the_source_inventory_holds_the_files_git_tracks() {
    let Value::Object(inventory) = member("inventory") else {
        panic!("the inventory is an object");
    };
    let field = |name: &str| {
        inventory
            .get(name)
            .unwrap_or_else(|| panic!("the inventory holds {name}"))
    };
    let scratch = Scratch::new("citations-inventory");
    let files: Vec<Text> = strings(field("files"));
    let files: Vec<(&str, &str)> = files
        .iter()
        .map(|path| (path.to_str().expect("a recorded path is UTF-8"), ""))
        .collect();
    let root = tree(&scratch, &files);
    git(&root, &["init", "--quiet"]);
    let added = strings(field("added"));
    let mut args = vec!["add"];
    args.extend(
        added
            .iter()
            .map(|path| path.to_str().expect("a pathspec is UTF-8")),
    );
    git(&root, &args);
    let tools = stand_ins(&scratch.0);
    let listed = listing(field("listed"));
    assert!(root.join("crates/x/src/pkg/tool.py").is_file());
    for mode in [
        None,
        Some("GIT_GLOB_PATHSPECS"),
        Some("GIT_LITERAL_PATHSPECS"),
        Some("GIT_ICASE_PATHSPECS"),
    ] {
        let mut environ = tracked_tree::environ();
        if let Some(mode) = mode {
            environ::set(&mut environ, mode, "1".into());
        }
        let mut sources = Sources::new(root.clone(), root.clone(), environ)
            .with_cargo(tools.cargo.clone())
            .with_python(tools.python.clone());
        assert_eq!(
            source_files(&mut sources).expect("the tree lists"),
            listed,
            "{mode:?}"
        );
    }
    let Value::Array(named) = field("named") else {
        panic!("the named lists are an array");
    };
    for row in named {
        let (cite, expected) = pair(row);
        let cite = text_of(Some(cite)).expect("a citation is a text");
        assert_eq!(&texts(&named_sources(cite, &listed)), expected, "{cite}");
    }
    let Value::Array(both) = field("both") else {
        panic!("the lists over both are an array");
    };
    for row in both {
        let Value::Array(parts) = row else {
            panic!("a row over both is an array");
        };
        let [paths, cite, expected] = &parts[..] else {
            panic!("a row over both holds a listing, a citation and a list");
        };
        let listed = BTreeMap::from([(Text::from("readiness.py"), strings(paths))]);
        let cite = text_of(Some(cite)).expect("a citation is a text");
        assert_eq!(&texts(&named_sources(cite, &listed)), expected, "{cite}");
    }
    assert_eq!(named.len() + both.len(), 30);
    assert_eq!(starts(&tools.log), Vec::<String>::new());
}

const PLACED: &[(&str, &str)] = &[
    ("crates/x/Cargo.toml", "[package]\nname = \"x\"\n"),
    (
        "crates/x/src/lib.rs",
        "mod placed;\n#[cfg(test)] mod gated;\n",
    ),
    ("crates/x/src/placed.rs", ""),
    ("crates/x/src/gated.rs", ""),
    ("crates/x/src/placed_tests.rs", ""),
    ("crates/x/native/loose.rs", ""),
    ("scripts/tool.py", ""),
];

fn placed(path: &str) -> (Result<bool, (Kind, String)>, Vec<String>) {
    let scratch = Scratch::new("citations-production");
    let root = tree(&scratch, PLACED);
    tracked_tree::tracked_tree(&root);
    let tools = stand_ins(&scratch.0);
    let mut sources = built(&root, &tools);
    let found = production(&Text::from(path), &mut sources)
        .map_err(|refusal| (refusal.kind(), refusal.sentence().to_string()));
    (found, starts(&tools.log))
}

/// A Rust file is production code where an ungated `mod` line of a crate root places it; a file with
/// a `_tests.rs` suffix or a `#[cfg(test)]` module declaration counts as test code. The stand-ins for
/// Cargo and the lister start, in that order, for both `placed.rs` and `gated.rs`. Every other case
/// leaves the start log empty.
#[test]
fn production_reads_the_path_and_then_the_module_tree() {
    let lister = vec!["cargo".to_owned(), "lister".to_owned()];
    assert_eq!(placed("crates/x/src/placed.rs"), (Ok(true), lister.clone()));
    assert_eq!(placed("crates/x/src/gated.rs"), (Ok(false), lister.clone()));
    assert_eq!(placed("crates/x/src/lib.rs"), (Ok(true), Vec::new()));
    assert_eq!(
        placed("crates/x/src/placed_tests.rs"),
        (Ok(false), Vec::new())
    );
    assert_eq!(placed("scripts/tool.py"), (Ok(true), Vec::new()));
    assert_eq!(placed("scripts/test-tool.py"), (Ok(false), Vec::new()));
    assert_eq!(
        placed("crates/x/native/loose.rs"),
        (
            Err((
                Kind::Refused,
                "no file above crates/x/native/loose.rs declares it, and it is no crate root"
                    .to_owned()
            )),
            Vec::new()
        )
    );
    assert_eq!(
        placed(""),
        (
            Err((
                Kind::Fault,
                "a path of no component names no file".to_owned()
            )),
            Vec::new()
        )
    );
}

/// The Python stand-in logs its start when it runs, so the empty logs of the other cases show that
/// the Python command did not start.
#[test]
fn the_python_stand_in_logs_its_start() {
    let scratch = Scratch::new("citations-python");
    let tools = stand_ins(&scratch.0);
    let status = Command::new(&tools.python)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the stand-in starts");
    assert_eq!(status.code(), Some(1));
    assert_eq!(starts(&tools.log), ["python"]);
}

#[test]
fn linked_source_passes_on_the_fault_of_a_decimal_reference_past_the_digits_limit() {
    let reference = |digits: usize| format!("x&#{}46;py", "0".repeat(digits - 2));
    assert_eq!(
        linked_source(&reference(4300), FOLDER).expect("4,300 digits decode"),
        Some(format!("{FOLDER}/x.py"))
    );
    let fault = linked_source(&reference(4301), FOLDER).expect_err("4,301 digits fault");
    assert_eq!(fault.kind(), Kind::Fault);
}

#[test]
fn a_citation_longer_than_every_listed_path_names_none() {
    let long = format!("{}/tool.py", "d".repeat(100_000));
    let listed = |path: &str| BTreeMap::from([(Text::from("tool.py"), vec![Text::from(path)])]);
    assert_eq!(
        named_sources(&long, &listed("scripts/tool.py")),
        Vec::<Text>::new()
    );
    assert_eq!(
        named_sources(&long, &listed(&long)),
        vec![Text::from(long.as_str())]
    );
}
