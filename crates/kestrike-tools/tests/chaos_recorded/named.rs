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
use std::path::Path;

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
                let stands = fs::read(root.join(path)).ok().map(|data| hexdigest(&data));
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

/// `tools_named` names the judge tools in the tree's ledger and in the receipts of each directory
/// under `chaos/receipts` except `fences`, and installs the sources of `chaos_judges` and
/// `chaos_harness`. It writes a changed run record under `chaos/runs` where [`receipt`] changes
/// the record's text, and in the receipts it replaces the digest of each run record it changed.
pub(super) fn tools_named(tree: &Tree) {
    let ledger = tree.root.join("chaos/ledger.json");
    let scripts = digests(&ledger);
    judges_named(tree);
    let tools = digests(&ledger);
    let mut rows: Vec<(String, String)> = scripts
        .into_iter()
        .filter_map(|(id, script)| Some((script, tools.get(&id)?.clone())))
        .collect();
    let mut records = Vec::new();
    for run in fs::read_dir(tree.root.join("chaos/runs")).expect("the runs list") {
        let path = run.expect("the runs list").path().join("run.json");
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let named = receipt(&text, &tree.root, &rows);
        if named != text {
            fs::write(&path, &named).expect("a run record is rewritten");
            records.push((hexdigest(text.as_bytes()), hexdigest(named.as_bytes())));
        }
    }
    rows.extend(records);
    let folder = tree.root.join("chaos/receipts");
    for run in fs::read_dir(&folder).expect("the receipts list") {
        let run = run.expect("the receipts list");
        if run.file_name() == "fences" || !run.path().is_dir() {
            continue;
        }
        for entry in fs::read_dir(run.path()).expect("a run's receipts list") {
            let path = entry.expect("a run's receipts list").path();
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
