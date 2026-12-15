//! A row whose `judges` member says `tools` records the frozen validator on a tree that names the
//! judge scripts. The replay runs the validator's tool on the same tree with the judge tools
//! named. [`tools_named`] replaces each ledger and receipt judge script name with its
//! corresponding tool name, and plants the sources of `chaos_judges` and `chaos_harness` at their
//! paths.
//!
//! A receipt's `judge` and `harness` maps hold one member behind the rewrite, the judge's tool and
//! `chaos-run-scenario`. The member holds the digest the build compiled in where each digest of the
//! recorded map is the digest of its script in the tree, and the first other digest of the recorded
//! map where one differs. So a receipt whose script digest the row made wrong holds a wrong tool
//! digest. [`built`] translates a recorded script-mismatch diagnostic into the corresponding
//! tool-build diagnostic. An empty recorded output stays empty.

use std::fs;
use std::path::{Path, PathBuf};

use kestrike_tools::json::Object;
use kestrike_tools::judges::digest;
use kestrike_tools::python::hexdigest;
use kestrike_tools::tools::{chaos_reach_probe, chaos_run_scenario};

use super::command::{TOOLS, judges_named};
use super::support::{Tree, string};
use super::whole::digests;

/// `named` holds for a row the replay runs with the judge tools named in its tree.
pub(super) fn named(row: &Object) -> bool {
    row.get("judges").and_then(string) == Some("tools")
}

/// `pair` gives the name and the text of a line of the form `"name": "text"`, with or without a
/// comma behind it.
fn pair(member: &str) -> Option<(&str, &str)> {
    let (name, rest) = member.strip_prefix('"')?.split_once("\": \"")?;
    let (text, _) = rest.split_once('"')?;
    Some((name, text))
}

/// `receipt` gives a receipt's `text` with the judge's tool in its command, one member in its
/// `judge` and `harness` maps, and each digest in `rows`, of a row or a run record under the
/// scripts' names, replaced by the corresponding digest under the tools' names.
fn receipt(text: &str, root: &Path, rows: &[(String, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut judge = None;
    let mut lines = text.split_inclusive('\n');
    while let Some(line) = lines.next() {
        let member = line.trim_start_matches(' ');
        let indent = &line[..line.len() - member.len()];
        let script = TOOLS.iter().find(|(script, _)| {
            script.starts_with("chaos/judges/") && member == format!("\"{script}\",\n")
        });
        let block = match member {
            "\"harness\": {\n" => Some(("chaos_harness", chaos_run_scenario::NAME)),
            "\"judge\": {\n" => Some((
                "chaos_judges",
                judge.expect("a receipt names its judge ahead of the judge's digests"),
            )),
            _ => None,
        };
        if let Some((_, tool)) = script {
            judge = Some(*tool);
            out.push_str(&format!("{indent}\"{tool}\",\n"));
        } else if let Some((library, tool)) = block {
            let mut other = None;
            for inner in lines.by_ref() {
                if inner.trim_start_matches(' ').starts_with('}') {
                    let compiled = digest(library).expect("the build hashes the library");
                    let held = other.unwrap_or(compiled);
                    out.push_str(&format!("{line}{indent}  \"{tool}\": \"{held}\"\n{inner}"));
                    break;
                }
                let (path, said) = pair(inner.trim_start_matches(' '))
                    .expect("a digest map holds a path and a digest on each line");
                let stands = (Tree::plain(path) && kind(&root.join(path)).1)
                    .then(|| fs::read(root.join(path)).ok())
                    .flatten()
                    .map(|data| hexdigest(&data));
                if stands.as_deref() != Some(said) && other.is_none() {
                    other = Some(said);
                }
            }
        } else {
            out.push_str(line);
        }
    }
    for (script, tool) in rows {
        out = out.replace(script, tool);
    }
    out
}

/// `kind` gives whether the entry at `path` is a directory and whether it is a regular file. It
/// classifies the final path component itself, so a symbolic link yields `(false, false)`, as an
/// absent entry does.
///
/// # Panics
///
/// `kind` panics if `fs::symlink_metadata` returns an error other than `ErrorKind::NotFound` or
/// `ErrorKind::NotADirectory`.
fn kind(path: &Path) -> (bool, bool) {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    match fs::symlink_metadata(path) {
        Ok(status) => (status.is_dir(), status.is_file()),
        Err(error) if matches!(error.kind(), NotFound | NotADirectory) => (false, false),
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

/// `tools_named` names the judge tools in the tree's ledger and in the receipts of each directory
/// under `chaos/receipts` except `fences`, and installs the sources of `chaos_judges` and
/// `chaos_harness`. It writes a changed run record under `chaos/runs` where [`receipt`] changes
/// the record's text, and in the receipts it replaces the digest of each run record it changed.
/// It rewrites regular files in directories alone: a link or another entry at `chaos/runs`, at
/// `chaos/receipts`, at a run's directory or at a file remains unchanged.
pub(super) fn tools_named(tree: &Tree) {
    let ledger = tree.root.join("chaos/ledger.json");
    let scripts = digests(&ledger);
    judges_named(tree);
    let tools = digests(&ledger);
    let mut rows: Vec<(String, String)> = scripts
        .into_iter()
        .filter_map(|(id, script)| Some((script, tools.get(&id)?.clone())))
        .collect();
    let listed = |folder: PathBuf| -> Vec<PathBuf> {
        if !kind(&folder).0 {
            return Vec::new();
        }
        let entries = fs::read_dir(&folder).expect("a directory of the tree lists");
        let path = |entry: std::io::Result<fs::DirEntry>| entry.expect("an entry lists").path();
        entries.map(path).collect()
    };
    let mut records = Vec::new();
    for run in listed(tree.root.join("chaos/runs")) {
        let path = run.join("run.json");
        if !kind(&run).0 || !kind(&path).1 {
            continue;
        }
        let text = fs::read_to_string(&path).expect("a run record reads");
        let named = receipt(&text, &tree.root, &rows);
        if named != text {
            fs::write(&path, &named).expect("a run record is rewritten");
            records.push((hexdigest(text.as_bytes()), hexdigest(named.as_bytes())));
        }
    }
    rows.extend(records);
    for run in listed(tree.root.join("chaos/receipts")) {
        if run.file_name().is_some_and(|name| name == "fences") || !kind(&run).0 {
            continue;
        }
        for path in listed(run) {
            if !kind(&path).1 {
                continue;
            }
            let text = fs::read_to_string(&path).expect("a receipt reads");
            fs::write(&path, receipt(&text, &tree.root, &rows)).expect("a receipt is rewritten");
        }
    }
    tree.sources("chaos_judges");
    tree.sources("chaos_harness");
}

/// `built` gives the text the tool owes for the validator's `recorded` text: where the script
/// reports that a judge's or the harness's script differs from the file that produced the receipt,
/// the validator tool reports that the corresponding judge or harness tool differs from the build
/// that produced the receipt.
pub(super) fn built(recorded: &str) -> String {
    let harness = [
        ("chaos/harness/run_scenario.py", chaos_run_scenario::NAME),
        ("chaos/harness/reach.py", chaos_reach_probe::NAME),
    ];
    let mut owed = recorded.to_owned();
    for (script, tool) in TOOLS.iter().chain(&harness) {
        owed = owed.replace(
            &format!("{script} differs from the file that produced it"),
            &format!("{tool} differs from the build that produced it"),
        );
    }
    owed
}

#[test]
fn four_rows_ask_for_the_named_tools_and_the_wrong_judge_digest_owes_the_tool_s_build() {
    use super::support::{document, text_of};

    let (document, _) = document("contract_command_recorded.json");
    let asking: Vec<&str> = document
        .rows()
        .filter(|row| named(row))
        .map(|row| text_of(row, "id"))
        .collect();
    assert_eq!(
        asking,
        [
            "judges-named.sound",
            "judges-named.judge-digest-wrong",
            "judges-named.harness-digest-wrong",
            "judges-named.judge-digest-wrong-no-root",
        ]
    );
    let wrong = document
        .rows()
        .find(|row| text_of(row, "id") == "judges-named.judge-digest-wrong")
        .expect("the file holds the row of the wrong judge digest");
    let recorded = text_of(wrong, "stdout");
    assert!(
        recorded
            .ends_with("chaos/judges/core/validity.py differs from the file that produced it\n")
    );
    assert!(
        built(recorded).ends_with("chaos-judge-validity differs from the build that produced it\n")
    );
}

#[test]
fn a_linked_run_and_a_fifo_among_the_receipts_stay_and_each_receipt_is_rewritten_once() {
    use kestrike_tools::json;

    use super::support::{document, text_of};

    let (document, _) = document("contract_command_recorded.json");
    let row = document
        .rows()
        .find(|row| text_of(row, "id") == "judges-named.sound")
        .expect("the validator's file holds the sound row of the named judges");
    let receipt = "chaos/receipts/upload-live/ks-upload-no-fault.json";
    let plain = Tree::build(&document, row);
    tools_named(&plain);
    let owed = fs::read_to_string(plain.root.join(receipt)).expect("the receipt reads");
    let tool = super::command::TOOLS
        .iter()
        .find(|(script, _)| *script == "chaos/judges/core/validity.py")
        .expect("the validity judge has a tool")
        .1;
    assert_eq!(owed.matches(&format!("\"{tool}\"")).count(), 2, "{owed}");
    let mut linked = row.clone();
    let edits = r#"[{"path": "chaos/receipts/linked", "link": "upload-live"},
        {"path": "chaos/runs/linked", "link": "upload-live"},
        {"path": "chaos/receipts/upload-live/waits.json", "fifo": true}]"#;
    linked.insert("edits", json::parse(edits).expect("the edits are JSON"));
    let tree = Tree::build(&document, &linked);
    tools_named(&tree);
    let gave = fs::read_to_string(tree.root.join(receipt)).expect("the receipt reads");
    assert_eq!(gave, owed);
    for link in ["chaos/receipts/linked", "chaos/runs/linked"] {
        let to = fs::read_link(tree.root.join(link)).expect("the link stays");
        assert_eq!(to, Path::new("upload-live"), "{link}");
    }
    assert_eq!(
        kind(&tree.root.join("chaos/receipts/upload-live/waits.json")),
        (false, false)
    );
}
