//! The command judges a saved table reading, not a live store. Cases start it with no other program on PATH.

mod capture;
#[cfg(target_os = "linux")]
mod collection;
mod process;
mod records;
mod vectors;

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

use crate::paths::tests::Scratch;
use crate::review_workflow::base64;
use crate::scratch_support::scratch_root;

const TOOL: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const HEADER: &str = "{\"region\":\"us-east-1\",\"table\":\"zone-table\"}\n";

fn tool(path: &Path) -> Command {
    let mut cmd = Command::new(TOOL);
    cmd.args([".", "shard-reaches"]).arg(path).env_clear();
    cmd.env("PATH", "");
    cmd
}

fn run(text: &str) -> Output {
    let scratch = Scratch::within(scratch_root(), "shard-reaches");
    let path = scratch.0.join("capture");
    fs::write(&path, text).unwrap();
    let out = tool(&path).current_dir(&scratch.0).output().unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
    assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 1);
    out
}

fn item(key: &str, bytes: &[u8]) -> String {
    let b64 = base64(bytes);
    format!(r#"{{"pk":{{"S":"{key}"}},"val":{{"B":"{b64}"}}}}"#)
}

fn page(input: &str, out: Option<&str>, items: &[&str]) -> String {
    let next = out.map_or_else(String::new, |s| format!(r#", "NextToken":"{s}""#));
    let count = items.len();
    let rows = items.join(",");
    format!("{{\"input\":{input},\"count\":{count},\"reply\":{{\"Items\":[{rows}]{next}}}}}\n")
}

fn single(key: &str, bytes: &[u8]) -> String {
    format!("{HEADER}{}", page("null", None, &[&item(key, bytes)]))
}

fn refusal(text: &str, code: i32, reason: &str) {
    let output = run(text);
    let diagnostic = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.code(), Some(code), "{diagnostic}");
    assert!(
        diagnostic.lines().last().unwrap_or("").contains(reason),
        "wanted {reason:?} on the last line of {diagnostic:?}"
    );
}
