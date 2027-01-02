//! `workload-inputs WORKLOAD` checks each `inputs` row against the checkout: the SHA-256 of the
//! file at the row's `path` must match the row's `sha256`. The tool reads each file once and
//! refuses a symbolic link at a component of the row's `path`.
//! `workload-inputs --commit COMMIT WORKLOAD` reads the workload file and each row's file from
//! the tree of the commit `COMMIT`.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::os::fd::AsFd;
use std::path::Path;
use std::process::Stdio;

use crate::git::{REPOSITORY_VARIABLES, caller_environ, git_spawned};
use crate::json::{self, Value};
#[cfg(target_os = "linux")]
use crate::process::refuse_ignored_sigchld;
use crate::python::hexdigest;
use crate::stream::{catch_file_size_signal, emit};
use crate::tools::no_python::{
    Entry, LISTING, SETS, STORED, Start, Tree, entered_of, is_object_id, output, output_of,
};
use crate::tools::record_places::resolved;
use crate::verify_receipts::walk::{self, Unopened};
use crate::verify_receipts::{Link, bounded_read, open_nowait};

pub const NAME: &str = "workload-inputs";

pub const USAGE: &str = "usage: workload-inputs WORKLOAD
       workload-inputs --commit COMMIT WORKLOAD
Checks each row of the member inputs of the workload file WORKLOAD against the checkout the
tool is started for. A row is an object of the two members path and sha256: a path of the
checkout in normal components from its top, and the SHA-256 of that file in 64 lowercase
hexadecimal digits. The tool reads each file once, with no symbolic link followed at a
component of the row's path, and prints one line for each row whose file holds another digest
or is absent:
  PATH: the file holds SHA256, and the row states SHA256
  PATH: no file stands at the path
Exit 0 with no line where every row's file holds its digest. Exit 1 with the lines. Exit 2 with
this text on standard error and nothing on standard output for a usage fault. Exit 2 with one
line on standard error and nothing on standard output for a top that is no directory; for a
workload file of more than 1048576 bytes or one that is no JSON object with an inputs array of
such rows, an object key written twice, a constant outside JSON and a path stated twice among
them; and for a file whose read fails, one that is no regular file or holds
more than 67108864 bytes among them.
With --commit, COMMIT is the full object id of a commit in the repository Git finds from the
checkout, and WORKLOAD is the workload file's path from the top of that commit's tree. The tool
reads the workload file and each row's file from the commit's tree, through one listing of the
tree and one read of each blob, and reads no file of the working tree. A link or a submodule
at a row's path or at WORKLOAD exits 2. So do a listing of more than 67108864 bytes, a listed
object that Git states as no blob, and a path for which Git's own lookup in the commit fails or
gives another object than the listing: a tree entry whose own name holds a slash lists as a
path below a directory, and the lookup finds no object there.
A seal takes its rows at the commit it is made from: check a seal with --commit and that
commit. Without --commit a pass holds for the working tree while no other process changes it,
and it shows nothing of a commit. A pass in either form says nothing of a file that no row
names.";

const WORKLOAD_MAX_BYTES: u64 = 1 << 20;
const INPUT_MAX_BYTES: u64 = 1 << 26;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) path: String,
    pub(super) sha256: String,
}

/// A row that is off its file. `found` is the file's digest, and `None` where no file stands at
/// the row's path. `Display` writes the tool's line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Off {
    pub(super) row: Row,
    pub(super) found: Option<String>,
}

impl fmt::Display for Off {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Row { path, sha256 } = &self.row;
        match &self.found {
            None => write!(f, "{path}: no file stands at the path"),
            Some(found) => write!(
                f,
                "{path}: the file holds {found}, and the row states {sha256}"
            ),
        }
    }
}

/// `off` returns each of `rows` whose `sha256` is not what `digest` gives for its path, in the
/// order of `rows`. `digest` gives `None` where no file stands at the path.
pub(super) fn off(
    rows: &[Row],
    mut digest: impl FnMut(&str) -> Result<Option<String>, String>,
) -> Result<Vec<Off>, String> {
    let mut off = Vec::new();
    for row in rows {
        let found = digest(&row.path)?;
        if found.as_ref() != Some(&row.sha256) {
            let row = row.clone();
            off.push(Off { row, found });
        }
    }
    Ok(off)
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
    formed(&format!("inputs[{at}]."), &path, &sha256)
}

/// `formed` checks the form of a row; `place` opens the refusal and says where the row stands.
pub(super) fn formed(place: &str, path: &str, sha256: &str) -> Result<Row, String> {
    let normal = |part: &str| !matches!(part, "" | "." | "..");
    if !path.split('/').all(normal) || path.chars().any(char::is_control) {
        return Err(format!(
            "{place}path {path:?} is no path of normal components below the top"
        ));
    }
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    if sha256.len() != 64 || !sha256.bytes().all(hex) {
        return Err(format!(
            "{place}sha256 {sha256:?} is no SHA-256 of 64 lowercase hexadecimal digits"
        ));
    }
    let (path, sha256) = (path.to_owned(), sha256.to_owned());
    Ok(Row { path, sha256 })
}

pub(super) fn rows(workload: &[u8]) -> Result<Vec<Row>, String> {
    let text = std::str::from_utf8(workload)
        .map_err(|error| format!("the workload file is no UTF-8: {error}"))?;
    let document = json::parse_unique(text)
        .map_err(|error| format!("the workload file is no JSON of single keys: {error}"))?;
    crate::measure::reader::parse(workload).map_err(|fault| {
        format!("the workload file is no JSON the measuring tools read: {fault}")
    })?;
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
    let off = off(rows, |path| {
        let unread = |reason: String| format!("{path}: {reason}");
        let file = match walk::open(top, Path::new(path), false, &mut |_| {}) {
            Ok(file) => file,
            Err(Unopened::System(error))
                if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR)) =>
            {
                return Ok(None);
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
        Ok(Some(hexdigest(&bytes)))
    })?;
    Ok(off.iter().map(Off::to_string).collect())
}

pub(super) fn judged(top: &Path, workload: &Path) -> Result<Vec<String>, String> {
    let rooted = std::fs::metadata(top).map(|status| status.is_dir());
    if !matches!(rooted, Ok(true)) {
        return Err(format!(
            "the top {} is no directory that reads",
            top.display()
        ));
    }
    let named = |reason: String| format!("{}: {reason}", workload.display());
    let file = open_nowait(workload, Link::Followed).map_err(|error| named(error.to_string()))?;
    let bytes =
        bounded_read(file, WORKLOAD_MAX_BYTES).map_err(|refused| named(refused.to_string()))?;
    differing(top, &rows(&bytes).map_err(named)?)
}

/// `blob_at` returns the object id that the listing of a commit holds at `path`, and `None` where
/// it holds no entry there. A link or a submodule at `path` is an error.
pub(super) fn blob_at<'a>(listed: &'a [Entry], path: &str) -> Result<Option<&'a str>, String> {
    let at = listed.binary_search_by(|(kept, _)| kept.as_slice().cmp(path.as_bytes()));
    let Ok(at) = at else {
        return Ok(None);
    };
    match listed[at].1.as_deref().map(std::str::from_utf8) {
        Some(Ok(blob)) => Ok(Some(blob)),
        _ => Err(format!(
            "{path}: the commit holds no regular file at the path"
        )),
    }
}

pub(super) fn committed(start: Start<'_>, id: &str, workload: &str) -> Result<Vec<String>, String> {
    committed_of(start, id, workload, LISTING)
}

pub(super) fn committed_of(
    start: Start<'_>,
    id: &str,
    workload: &str,
    listing: u64,
) -> Result<Vec<String>, String> {
    if !is_object_id(id.as_bytes()) {
        return Err(format!("{id:?} is no full object id"));
    }
    let peeled = format!("{id}^{{commit}}");
    let reply = output(
        start,
        &["rev-parse", "--verify", "--end-of-options", &peeled],
    )
    .map_err(|told| format!("the object store holds no commit {id}: {told}"))?;
    if reply.strip_suffix(b"\n") != Some(id.as_bytes()) {
        return Err(format!("{id} is the id of no commit"));
    }
    let listed = entered_of(start, Tree::Commit(id), listing)?;
    let blob = |path: &str, most: u64| -> Result<Option<Vec<u8>>, String> {
        let Some(blob) = blob_at(&listed, path)? else {
            return Ok(None);
        };
        resolved(start, id, path, blob)?;
        let kind = output(start, &["cat-file", "-t", blob])?;
        if kind != b"blob\n" {
            return Err(format!(
                "{path}: the object that the commit lists at the path is no blob"
            ));
        }
        let stated = output(start, &["cat-file", "-s", blob])?;
        let size = stated
            .strip_suffix(b"\n")
            .filter(|size| !size.is_empty() && size.iter().all(u8::is_ascii_digit))
            .and_then(|size| std::str::from_utf8(size).ok()?.parse::<u64>().ok())
            .ok_or_else(|| format!("{path}: git cat-file -s states no size of the file"))?;
        if size > most {
            return Err(format!("{path}: the file holds more than {most} bytes"));
        }
        let bytes = output_of(start, &["cat-file", "blob", blob], size)?;
        match u64::try_from(bytes.len()).ok() == Some(size) {
            true => Ok(Some(bytes)),
            false => Err(format!(
                "{path}: git cat-file blob gives {} bytes of a file of {size}",
                bytes.len()
            )),
        }
    };
    let bytes = blob(workload, WORKLOAD_MAX_BYTES)?
        .ok_or_else(|| format!("{workload}: the commit {id} holds no file at the path"))?;
    let rows = rows(&bytes).map_err(|reason| format!("{workload}: {reason}"))?;
    let off = off(&rows, |path| {
        Ok(blob(path, INPUT_MAX_BYTES)?.map(|bytes| hexdigest(&bytes)))
    })?;
    Ok(off.iter().map(Off::to_string).collect())
}

fn at_commit(top: &Path, id: &str, workload: &str) -> Result<Vec<String>, String> {
    #[cfg(target_os = "linux")]
    refuse_ignored_sigchld()?;
    let mut environ = caller_environ();
    environ.retain(|(name, _)| !name.as_encoded_bytes().starts_with(b"GIT_TRACE"));
    let start = |args: &[&str], piped: bool| {
        git_spawned(&environ, |git| {
            let input = if piped { Stdio::piped() } else { Stdio::null() };
            git.args(STORED)
                .args(args)
                .envs(SETS)
                .current_dir(top)
                .stdin(input)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            for name in REPOSITORY_VARIABLES {
                git.env_remove(name);
            }
            git.env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES");
            Ok(())
        })
    };
    committed(&start, id, workload)
}

fn said(why: &str) -> u8 {
    let _ = emit(io::stderr().as_fd(), &format!("{NAME}: {why}\n"));
    2
}

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    if let Err(error) = catch_file_size_signal() {
        return said(&format!("SIGXFSZ cannot be caught: {error}"));
    }
    let found = match args {
        [workload] => judged(top, Path::new(workload)),
        [flag, id, workload] if flag == "--commit" => match (id.to_str(), workload.to_str()) {
            (Some(id), Some(workload)) => at_commit(top, id, workload),
            _ => Err("COMMIT and WORKLOAD are UTF-8 with --commit".to_owned()),
        },
        _ => return said(USAGE),
    };
    match found {
        Ok(lines) if lines.is_empty() => 0,
        Ok(lines) => match emit(io::stdout().as_fd(), &(lines.join("\n") + "\n")) {
            Ok(()) => 1,
            Err(error) => said(&format!("standard output: {error}")),
        },
        Err(why) => said(&crate::text::escaped(&why)),
    }
}
