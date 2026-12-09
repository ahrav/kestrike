//! `DOCUMENTS` lists each `*_recorded.json` file in `tests/chaos_recorded` with its pinned row
//! count. Each checkout file a base reads is the blob its file names, each script that stands in
//! the checkout is its pinned blob, and `Document::read` refuses a file with a missing row, a
//! missing output, another commit, another blob or zero rows.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::red_green::tree::blob_id;
use sha1::Sha1;

use super::support::{
    DOCUMENTS, Document, SCRIPTS, Tree, array, document, from_checkout, object, string, text_of,
    top,
};
use crate::pre_push_checks::push::fresh;
use crate::scratch_support::scratch_root;

#[test]
fn an_edit_through_a_link_or_a_parent_component_is_refused() {
    let (document, _) = document("harness_reach_recorded.json");
    let row = document
        .rows()
        .next()
        .expect("the probe's file holds a row");
    let parent = fs::canonicalize(scratch_root()).expect("the scratch root resolves");
    let outside = fresh(&parent, "chaos-recorded-outside-");
    let sentinel = outside.join("sentinel");
    fs::write(&sentinel, "kept").expect("the sentinel is written");
    let with = |edits: String| {
        let mut altered = row.clone();
        altered.insert("edits", json::parse(&edits).expect("the edits are JSON"));
        altered
    };
    let shown = outside.to_str().expect("the scratch path is UTF-8");
    assert!(
        !shown.contains(['"', '\\']),
        "the scratch path stands in a JSON string as it is"
    );
    let link = format!(r#"{{"path": "leak", "link": "{shown}"}}"#);
    let cases = [
        (
            with(format!(
                r#"[{link}, {{"path": "leak/sentinel", "text": "changed"}}]"#
            )),
            "passes through a link below the tree",
        ),
        (
            with(format!(
                r#"[{link}, {{"path": "leak/sentinel", "remove": true}}]"#
            )),
            "passes through a link below the tree",
        ),
        (
            with(String::from(
                r#"[{"path": "../beside", "text": "changed"}]"#,
            )),
            "names no entry below the tree",
        ),
    ];
    for (altered, message) in cases {
        let built = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            Tree::build(&document, &altered).root.clone()
        }));
        let payload = built.expect_err("the edit is refused");
        let said = payload
            .downcast_ref::<String>()
            .expect("a formatted message");
        assert!(said.contains(message), "{said}");
        let kept = fs::read_to_string(&sentinel).expect("the sentinel reads");
        assert_eq!(kept, "kept", "{message}");
    }
    fs::remove_dir_all(&outside).expect("the outside directory is removed");
}

#[test]
fn a_path_that_names_no_entry_below_the_tree_is_refused() {
    let (document, _) = document("harness_reach_recorded.json");
    let row = document
        .rows()
        .next()
        .expect("the probe's file holds a row");
    let tree = Tree::build(&document, row);
    assert_eq!(
        tree.below("chaos/ledger.json"),
        tree.root.join("chaos/ledger.json")
    );
    for path in [
        "",
        "/etc/hostname",
        "../beside",
        "chaos/../../beside",
        "./chaos",
    ] {
        let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| tree.below(path)));
        assert!(refused.is_err(), "{path:?}");
    }
}

/// Each recorded file must contain fewer than `BOUND` bytes.
const BOUND: usize = 4 << 20;

#[test]
fn the_list_names_each_recorded_file_of_the_directory() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/chaos_recorded");
    let mut found: Vec<String> = fs::read_dir(&directory)
        .expect("the case directory lists")
        .map(|entry| entry.expect("the case directory lists").file_name())
        .filter_map(|name| name.into_string().ok())
        .filter(|name| name.ends_with("_recorded.json"))
        .collect();
    found.sort();
    let mut listed: Vec<&str> = DOCUMENTS.iter().map(|(name, _, _)| *name).collect();
    listed.sort_unstable();
    assert_eq!(found, listed);
    for (name, text, _) in DOCUMENTS {
        assert!(text.len() < BOUND, "{name} holds {} bytes", text.len());
    }
}

#[test]
fn each_checkout_file_a_base_reads_is_the_blob_its_file_names() {
    let mut read = 0;
    for (name, _, _) in DOCUMENTS {
        let (document, _) = document(name);
        for (path, blob) in document.tree_files() {
            from_checkout(path, blob).unwrap_or_else(|why| panic!("{name}: {why}"));
            read += 1;
        }
    }
    assert!(read > 0, "the judges' bases read the stored runs");
    let wrong = "0000000000000000000000000000000000000000";
    let refused = from_checkout("chaos/runs/cluster-live/run.json", wrong);
    assert!(refused.is_err_and(|why| why.contains("is not the blob")));
}

#[test]
fn each_script_that_stands_is_its_pinned_blob() {
    for (path, blob) in SCRIPTS {
        match fs::read(top().join(path)) {
            Ok(data) => assert_eq!(blob_id::<Sha1>(&data), blob, "{path}"),
            Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::NotFound, "{path}"),
        }
    }
}

/// `altered` gives the text of the fence probe's recorded file with `change` applied to it.
fn altered(change: impl FnOnce(&mut Object)) -> String {
    let (_, text, _) = DOCUMENTS
        .iter()
        .find(|(name, _, _)| *name == "harness_reach_recorded.json")
        .expect("the list holds the probe's file");
    let Ok(Value::Object(mut value)) = json::parse(text) else {
        panic!("the probe's file is a JSON object");
    };
    change(&mut value);
    json::dump(&Value::Object(value))
}

fn rows(value: &mut Object) -> &mut Vec<Value> {
    match value.get_mut("rows") {
        Some(Value::Array(rows)) => rows,
        _ => panic!("the file holds its rows"),
    }
}

fn head(value: &mut Object) -> &mut Object {
    match value.get_mut("recorded") {
        Some(Value::Object(head)) => head,
        _ => panic!("the file holds its head"),
    }
}

#[test]
fn a_file_with_a_missing_row_a_missing_output_or_another_provenance_is_refused() {
    let name = "harness_reach_recorded.json";
    let pinned = 66;
    let refusal = |text: String, rows: usize| match Document::read(name, &text, rows) {
        Ok(_) => panic!("the altered file is read"),
        Err(why) => why,
    };
    assert!(Document::read(name, &altered(|_| {}), pinned).is_ok());
    let fewer = altered(|value| drop(rows(value).pop()));
    assert!(refusal(fewer, pinned).contains("holds 65 rows where 66 are pinned"));
    let none = altered(|value| rows(value).clear());
    assert!(refusal(none.clone(), pinned).contains("holds 0 rows where 66 are pinned"));
    assert!(refusal(none, 0).contains("holds 0 rows where 0 are pinned"));
    for output in ["stdout", "stderr", "exit", "written"] {
        let without = altered(|value| match rows(value).first_mut() {
            Some(Value::Object(row)) => drop(row.remove(output)),
            _ => panic!("a row is an object"),
        });
        let lacks = format!("lacks its {output}");
        assert!(refusal(without, pinned).contains(&lacks), "{output}");
    }
    let twice = altered(|value| {
        let first = rows(value)[0].clone();
        rows(value)[1] = first;
    });
    assert!(refusal(twice, pinned).contains("stands twice"));
    let commit = altered(|value| {
        let other = Value::String("0000000000000000000000000000000000000000".into());
        head(value).insert("commit", other);
    });
    assert!(refusal(commit, pinned).contains("names the commit"));
    let release = altered(|value| head(value).insert("python", Value::String("3.12.0".into())));
    assert!(refusal(release, pinned).contains("names Python"));
    let blob = altered(|value| match head(value).get_mut("blobs") {
        Some(Value::Object(blobs)) => {
            let other = Value::String("0000000000000000000000000000000000000000".into());
            blobs.insert("chaos/harness/reach.py", other);
        }
        _ => panic!("the head holds its blobs"),
    });
    assert!(refusal(blob, pinned).contains("at another blob"));
}

#[test]
fn an_embedded_text_of_another_blob_is_refused() {
    let (name, text, rows) = DOCUMENTS
        .iter()
        .find(|(name, _, _)| *name == "harness_run_recorded.json")
        .expect("the list holds the harness's file");
    let Ok(Value::Object(mut value)) = json::parse(text) else {
        panic!("the harness's file is a JSON object");
    };
    let Some(Value::Object(texts)) = value.get_mut("texts") else {
        panic!("the file holds its texts");
    };
    let Some(Value::Object(ledger)) = texts.get_mut("ledger") else {
        panic!("the file embeds the ledger");
    };
    ledger.insert("text", Value::String("{}\n".into()));
    let refused = Document::read(name, &json::dump(&Value::Object(value)), *rows);
    assert!(refused.is_err_and(|why| why.contains("is not the blob of chaos/ledger.json")));
}

/// Across all command files, each named script has a row it passes with exit 0 and a row it
/// refuses, each with the command line and the directory the script started in.
#[test]
fn each_command_file_holds_a_passing_and_a_refusing_row_of_each_script() {
    let mut scripts = BTreeMap::new();
    for (name, _, _) in DOCUMENTS {
        if !name.ends_with("_command_recorded.json") {
            continue;
        }
        let (document, _) = document(name);
        for row in document.rows() {
            let command = row.get("command").and_then(array).expect("a row's command");
            let words: Vec<&str> = command.iter().filter_map(string).collect();
            assert_eq!(words[..4], ["python3", "-I", "-B", text_of(row, "tool")]);
            assert_eq!(row.get("cwd").and_then(string), Some("<scratch>"));
            let passed =
                matches!(row.get("exit"), Some(Value::Integer(code)) if code.to_string() == "0");
            let kinds: &mut (usize, usize) =
                scripts.entry(text_of(row, "tool").to_owned()).or_default();
            if passed {
                kinds.0 += 1;
            } else {
                kinds.1 += 1;
            }
            assert!(row.get("env").is_none_or(|env| object(env).is_some()));
        }
    }
    let named: Vec<&str> = scripts.keys().map(String::as_str).collect();
    let owed: Vec<&str> = SCRIPTS
        .iter()
        .map(|(path, _)| *path)
        .filter(|path| !path.ends_with("common.py") && !path.ends_with("records.py"))
        .filter(|path| !path.ends_with("shared.py"))
        .collect();
    let mut owed = owed;
    owed.sort_unstable();
    assert_eq!(named, owed);
    for (script, (passing, refusing)) in scripts {
        assert!(
            passing > 0 && refusing > 0,
            "{script}: {passing} and {refusing}"
        );
    }
}
