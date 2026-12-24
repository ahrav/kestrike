//! `workload-inputs WORKLOAD` checks each `inputs` row against the checkout: the SHA-256 of the
//! file at the row's `path` must match the row's `sha256`. The tool reads each file once and
//! refuses a symbolic link at a component of the row's `path`.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd;
use std::path::Path;

use crate::json::{self, Value};
use crate::python::hexdigest;
use crate::stream::{catch_file_size_signal, emit};
use crate::verify_receipts::walk::{self, Unopened};
use crate::verify_receipts::{Link, bounded_read, open_nowait};

pub const NAME: &str = "workload-inputs";

pub const USAGE: &str = "usage: workload-inputs WORKLOAD
Checks each row of the member inputs of the workload file WORKLOAD against the checkout the
tool is started for. A row is an object of the two members path and sha256: a path of the
checkout in normal components from its top, and the SHA-256 of that file in 64 lowercase
hexadecimal digits. The tool reads each file once, with no symbolic link followed at a
component of the row's path, and prints one line for each row whose file holds another digest
or is absent:
  PATH: the file holds SHA256, and the row states SHA256
  PATH: no file stands at the path
Exit 0 with no line where every row's file holds its digest. Exit 1 with the lines. Exit 2 with
one line on standard error and none on standard output for a usage fault; for a workload file of
more than 1048576 bytes or one that is no JSON object with an inputs array of such rows, an
object key written twice and a path stated twice among them; and for a file whose read fails,
one that is no regular file or holds more than 67108864 bytes among them.
A seal takes its rows at the commit it is made from: start the tool in a checkout of that
commit. A pass holds for a tree that no other process changes during the run, and it says
nothing of a file that no row names.";

const WORKLOAD_MAX_BYTES: u64 = 1 << 20;
const INPUT_MAX_BYTES: u64 = 1 << 26;

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Row {
    path: String,
    sha256: String,
}

fn stated(at: usize, item: &Value) -> Result<Row, String> {
    let form = || format!("inputs[{at}] is no object of the two strings path and sha256");
    let Value::Object(row) = item else {
        return Err(form());
    };
    let text = |name: &str| match row.get(name) {
        Some(Value::String(text)) => text.to_str().map(str::to_owned),
        _ => None,
    };
    let (Some(path), Some(sha256), 2) = (text("path"), text("sha256"), row.len()) else {
        return Err(form());
    };
    let normal = |part: &str| !matches!(part, "" | "." | "..");
    if !path.split('/').all(normal) || path.chars().any(char::is_control) {
        return Err(format!(
            "inputs[{at}].path {path:?} is no path of normal components below the top"
        ));
    }
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if sha256.len() != 64 || !sha256.bytes().all(hex) {
        return Err(format!(
            "inputs[{at}].sha256 {sha256:?} is no SHA-256 of 64 lowercase hexadecimal digits"
        ));
    }
    Ok(Row { path, sha256 })
}

pub(super) fn rows(workload: &[u8]) -> Result<Vec<Row>, String> {
    let text = std::str::from_utf8(workload)
        .map_err(|error| format!("the workload file is no UTF-8: {error}"))?;
    let document = json::parse_unique(text)
        .map_err(|error| format!("the workload file is no JSON of single keys: {error}"))?;
    let Value::Object(members) = document else {
        return Err("the workload file holds no JSON object".to_owned());
    };
    let Some(Value::Array(items)) = members.get("inputs") else {
        return Err("the workload file holds no array inputs".to_owned());
    };
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for (at, item) in items.iter().enumerate() {
        let row = stated(at, item)?;
        if !seen.insert(row.path.clone()) {
            return Err(format!("inputs states the path {:?} twice", row.path));
        }
        rows.push(row);
    }
    Ok(rows)
}

pub(super) fn differing(top: &Path, rows: &[Row]) -> Result<Vec<String>, String> {
    let mut lines = Vec::new();
    for Row { path, sha256 } in rows {
        let unread = |reason: String| format!("{path}: {reason}");
        let file = match walk::open(top, Path::new(path), false, &mut |_| {}) {
            Ok(file) => file,
            Err(Unopened::System(error))
                if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) =>
            {
                lines.push(format!("{path}: no file stands at the path"));
                continue;
            }
            Err(Unopened::Linked(reached)) => {
                return Err(unread(format!("{reached:?} is a symbolic link")));
            }
            Err(Unopened::Unnamed) => {
                return Err(unread("the path names no file below the top".to_owned()));
            }
            Err(Unopened::System(error) | Unopened::Status(error) | Unopened::Reopened(error)) => {
                return Err(unread(error.to_string()));
            }
        };
        let bytes =
            bounded_read(file, INPUT_MAX_BYTES).map_err(|refused| unread(refused.to_string()))?;
        let found = hexdigest(&bytes);
        if found != *sha256 {
            lines.push(format!(
                "{path}: the file holds {found}, and the row states {sha256}"
            ));
        }
    }
    Ok(lines)
}

pub(super) fn judged(top: &Path, workload: &Path) -> Result<Vec<String>, String> {
    let named = |reason: String| format!("{}: {reason}", workload.display());
    let file = open_nowait(workload, Link::Followed).map_err(|error| named(error.to_string()))?;
    let bytes =
        bounded_read(file, WORKLOAD_MAX_BYTES).map_err(|refused| named(refused.to_string()))?;
    differing(top, &rows(&bytes).map_err(named)?)
}

fn said(why: &str) -> u8 {
    let _ = emit(io::stderr().as_fd(), &format!("{NAME}: {why}\n"));
    2
}

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        return said(&format!("SIGXFSZ cannot be caught: {error}"));
    }
    let [workload] = args else {
        return said(USAGE);
    };
    match judged(top, Path::new(workload)) {
        Ok(lines) if lines.is_empty() => 0,
        Ok(lines) => match emit(io::stdout().as_fd(), &(lines.join("\n") + "\n")) {
            Ok(()) => 1,
            Err(error) => said(&format!("standard output: {error}")),
        },
        Err(why) => said(&crate::text::escaped(&why)),
    }
}
