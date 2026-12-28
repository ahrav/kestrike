//! A replay runs the rows of one recorded document through a [`Seam`] and compares each run with
//! the row's record: the exit status, the refusal's identity, both streams, and the entries of
//! the work directory the run made, changed or removed. [`replayed`] refuses a document with
//! another provenance, a listed row that is absent, a row with an incomplete result and a
//! document that lists no row, before it runs a row. Each row runs on a checkout and a work
//! directory written from the document under one scratch directory.

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};

use super::git::spawned;
use super::json::{self, Object, Value};
use super::python;

/// The way a replay starts the verifier.
pub(super) trait Seam {
    /// `scratch` makes a directory for one row and returns it with the value whose drop removes
    /// it.
    fn scratch(&self) -> (PathBuf, Box<dyn Any>);

    /// `run` runs the verifier with `args` for the checkout at `top` under the variables of
    /// `environ`, and returns its exit status, its standard output and its standard error.
    fn run(
        &self,
        top: &Path,
        args: &[OsString],
        environ: &[(OsString, OsString)],
    ) -> (u8, Vec<u8>, Vec<u8>);
}

/// `script` is the Git blob of the script that the recorded files of `command` name: one blob
/// for `aggregate`, whose rules for a barrier lane the event leaves out that blob holds, and
/// one for the four other commands.
pub(super) fn script(command: &str) -> &'static str {
    match command {
        "aggregate" => "19d8c302f538deab192d7d60ac96c3bc90c9bcc5",
        _ => "8e81b51a9c3a48c9a7abb0d99cc8cbbcd1fcef64",
    }
}

pub(super) const PYTHON: &str = "3.9.25";
/// The search path of every recorded run of the script.
const SEARCH: &str = "/usr/bin:/bin";
/// The whole environment of each Git command that makes a row's `base` commit, beside the
/// caller's `PATH`: the commit's identity and dates and two empty configuration files, so the
/// commit's id is the recorded one.
const AUTHOR: [(&str, &str); 8] = [
    ("GIT_AUTHOR_NAME", "replay"),
    ("GIT_AUTHOR_EMAIL", "replay@example.invalid"),
    ("GIT_COMMITTER_NAME", "replay"),
    ("GIT_COMMITTER_EMAIL", "replay@example.invalid"),
    ("GIT_AUTHOR_DATE", "2026-12-08T00:00:00Z"),
    ("GIT_COMMITTER_DATE", "2026-12-08T00:00:00Z"),
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_SYSTEM", "/dev/null"),
];

pub(super) fn document(text: &str) -> Value {
    json::parse(text).expect("a recorded file is JSON")
}

fn members<'a>(value: &'a Value, what: &str) -> Result<&'a Object, String> {
    match value {
        Value::Object(members) => Ok(members),
        _ => Err(format!("missing output: {what} is no object")),
    }
}

fn member<'a>(holder: &'a Object, name: &str, what: &str) -> Result<&'a Value, String> {
    holder
        .get(name)
        .ok_or_else(|| format!("missing output: {what} holds no {name}"))
}

fn text<'a>(value: &'a Value, what: &str) -> Result<&'a str, String> {
    match value {
        Value::String(text) => text
            .to_str()
            .ok_or_else(|| format!("missing output: {what} holds a surrogate")),
        _ => Err(format!("missing output: {what} is no text")),
    }
}

fn byte(value: &Value, what: &str) -> Result<u8, String> {
    match value {
        Value::Integer(number) => number.to_string().parse().ok(),
        _ => None,
    }
    .ok_or_else(|| format!("missing output: {what} holds a value that is no byte"))
}

/// The names a recorded text gives the two directories of a row's run.
const PLACES: [&str; 2] = ["{top}", "{work}"];

/// The two directories of one row's run. A recorded text names them `{top}` and `{work}`.
struct Places {
    top: PathBuf,
    work: PathBuf,
}

impl Places {
    /// `placed` is `text` with each place as its directory's path, the form an argument, a
    /// variable and a plain message hold.
    fn placed(&self, text: &str) -> String {
        let path = |path: &Path| path.to_str().expect("a scratch path is UTF-8").to_owned();
        text.replace(PLACES[0], &path(&self.top))
            .replace(PLACES[1], &path(&self.work))
    }

    /// `said` is the message `text` as a run in these directories words it. A pair of single
    /// quotes that a place opens holds a path the script and the tool write by Python's `repr`,
    /// so the pair and the text inside it become the `repr` of that text with its places. Every
    /// other place becomes its path.
    fn said(&self, text: &str) -> String {
        let (mut said, mut rest) = (String::new(), text);
        loop {
            let quoted = PLACES
                .iter()
                .filter_map(|place| rest.find(&format!("'{place}")))
                .min()
                .and_then(|open| Some((open, open + 1 + rest[open + 1..].find('\'')?)));
            let Some((open, close)) = quoted else {
                return said + &self.placed(rest);
            };
            let inside = self.placed(&rest[open + 1..close]);
            said += &self.placed(&rest[..open]);
            said += &python::repr_3_9(&Value::String(inside.as_str().into()));
            rest = &rest[close + 1..];
        }
    }

    /// `printed` is the recorded stream or file `text` as a run in these directories leaves it.
    /// In a text that is one JSON document each string that names a place is decoded, worded by
    /// [`Places::said`] and encoded as [`json::line`] encodes a string, the escapes of the
    /// report's writer. Every other text is worded by [`Places::said`] whole.
    ///
    /// # Errors
    ///
    /// A string of the document that names a place and holds a lone surrogate has no wording, and
    /// `printed` refuses it as an output of `what`.
    fn printed(&self, text: &str, what: &str) -> Result<String, String> {
        if json::parse(text).is_err() {
            return Ok(self.said(text));
        }
        let (mut printed, mut rest) = (String::new(), text);
        while let Some(open) = rest.find('"') {
            let mut close = open + 1;
            while rest.as_bytes()[close] != b'"' {
                close += if rest.as_bytes()[close] == b'\\' {
                    2
                } else {
                    1
                };
            }
            let string = &rest[open..=close];
            printed += &rest[..open];
            match json::parse(string) {
                Ok(Value::String(held)) if PLACES.iter().any(|place| string.contains(place)) => {
                    let held = held
                        .to_str()
                        .ok_or_else(|| format!("missing output: {what} holds a surrogate"))?;
                    printed += &json::line(&Value::String(self.said(held).as_str().into()));
                }
                _ => printed += string,
            }
            rest = &rest[close + 1..];
        }
        Ok(printed + rest)
    }

    fn bytes(&self, value: &Value, what: &str) -> Result<Vec<u8>, String> {
        match value {
            Value::Array(bytes) => bytes.iter().map(|value| byte(value, what)).collect(),
            other => Ok(self.printed(text(other, what)?, what)?.into_bytes()),
        }
    }
}

/// One entry of a planted or written tree: a file's bytes, a symbolic link's target, an empty
/// directory, or an entry of another type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Entry {
    File(Vec<u8>),
    Link(PathBuf),
    Directory,
    Special,
}

/// The entries under one directory by their path below it. An empty directory's name ends in `/`.
pub(super) type Tree = BTreeMap<String, Entry>;

/// `linked` returns `Ok(true)` where the last part of `path` is itself a symbolic link and
/// `Ok(false)` where that part is missing or has another type. It hands on every other error of
/// the status read.
fn linked(path: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(status) => Ok(status.file_type().is_symlink()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// `plant` writes each member of `files` below `root`: a text or an array of bytes as a file, an
/// object as the symbolic link to its `link`, a name that ends in `/` as a directory, and `null`
/// as the removal of the entry. `plant` requires a name of one part or more, each a plain name
/// (`Component::Normal`), none of them the repository's own `.git` in any case of its letters:
/// the harness alone writes a repository's own entries, so no recorded name turns a Git command
/// of a fixture to a repository outside the scratch checkout. It rejects a member where a
/// directory of its name below `root` is a
/// symbolic link, before any write or removal for that member. A file, a link or a directory
/// replaces a symbolic link at its own path, leaving the link's target unchanged.
pub(super) fn plant(root: &Path, files: &Object) -> Result<(), String> {
    for (name, value) in files.iter() {
        let name = name.to_str().ok_or("a planted name holds a surrogate")?;
        let parts: Vec<_> = Path::new(name).components().collect();
        let inside = parts
            .iter()
            .all(|part| matches!(part, std::path::Component::Normal(_)));
        let Some((last, directories)) = parts.split_last().filter(|_| inside) else {
            return Err(format!("{name:?} names no place below its directory"));
        };
        let own = |part: &std::path::Component| part.as_os_str().eq_ignore_ascii_case(".git");
        if parts.iter().any(own) {
            return Err(format!(
                "{name:?} names an entry of the repository's own directory"
            ));
        }
        let failed = |error: std::io::Error| format!("{name} cannot be planted: {error}");
        let mut path = root.to_path_buf();
        for directory in directories {
            path.push(directory);
            if linked(&path).map_err(failed)? {
                let link = path.strip_prefix(root).unwrap_or(&path).display();
                return Err(format!("{name} lies below the symbolic link {link}"));
            }
        }
        path.push(last);
        if matches!(value, Value::Null) {
            match fs::symlink_metadata(&path) {
                Ok(status) if status.is_dir() => fs::remove_dir_all(&path).map_err(failed)?,
                Ok(_) => fs::remove_file(&path).map_err(failed)?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(failed(error)),
            }
            continue;
        }
        if linked(&path).map_err(failed)? {
            fs::remove_file(&path).map_err(failed)?;
        }
        if name.ends_with('/') {
            fs::create_dir_all(&path).map_err(failed)?;
            continue;
        }
        fs::create_dir_all(path.parent().expect("a planted path has a parent")).map_err(failed)?;
        match value {
            Value::Object(link) => {
                symlink(text(member(link, "link", name)?, name)?, &path).map_err(failed)?;
            }
            Value::Array(bytes) => {
                let bytes: Vec<u8> = bytes
                    .iter()
                    .map(|value| byte(value, name))
                    .collect::<Result<_, _>>()?;
                fs::write(&path, bytes).map_err(failed)?;
            }
            other => fs::write(&path, text(other, name)?).map_err(failed)?,
        }
    }
    Ok(())
}

/// `planted` writes one entry below `top` through [`plant`]: a text or an array of bytes as a
/// file, an object as the symbolic link to its `link` and `null` as a removal. That writer
/// refuses a path below a symbolic link and replaces a link at the path itself, so no write of
/// a fixture or of a case leaves the scratch directory.
pub(super) fn planted(top: &Path, path: &str, value: Value) {
    let mut files = Object::new();
    files.insert(path, value);
    plant(top, &files).unwrap_or_else(|refused| panic!("{refused}"));
}

/// `beneath` is the place of `path` below `top`, reached through no symbolic link, so a fixture
/// or an edit of a case reads and opens no file outside the scratch directory, as [`planted`]
/// writes none there. A link at the path itself is refused where `whole` holds; an edit that
/// removes or replaces the entry at the path takes a link there as that entry.
pub(super) fn beneath(top: &Path, path: &str, whole: bool) -> PathBuf {
    let parts: Vec<_> = Path::new(path).components().collect();
    let mut place = top.to_path_buf();
    for (at, part) in parts.iter().enumerate() {
        let named = matches!(part, std::path::Component::Normal(_));
        assert!(named, "{path} names no place below its directory");
        place.push(part);
        let status = fs::symlink_metadata(&place);
        let linked = status.is_ok_and(|status| status.file_type().is_symlink());
        let taken = at + 1 == parts.len() && !whole;
        assert!(
            !linked || taken,
            "{path} is reached through the symbolic link {}",
            place.display()
        );
    }
    place
}

/// `snapshot` reads every entry below `root` but the repository directory `.git` at its top.
/// A name that is UTF-8 is the entry's key as it stands; a name that is not is held by its
/// bytes in their escaped form, so that such an entry is one of the snapshot as every other.
pub(super) fn snapshot(root: &Path) -> Tree {
    fn walk(root: &Path, at: &Path, tree: &mut Tree) {
        let below = |path: &Path| {
            let name = path
                .strip_prefix(root)
                .expect("an entry lies below the root");
            match name.to_str() {
                Some(name) => name.to_owned(),
                None => name.as_os_str().as_bytes().escape_ascii().to_string(),
            }
        };
        let mut empty = true;
        for entry in fs::read_dir(at).expect("a scratch directory lists") {
            let entry = entry.expect("a scratch directory lists");
            let (path, kind) = (
                entry.path(),
                entry.file_type().expect("an entry has a type"),
            );
            empty = false;
            let found = if kind.is_symlink() {
                Entry::Link(fs::read_link(&path).expect("a link reads"))
            } else if kind.is_dir() {
                if at != root || entry.file_name() != ".git" {
                    walk(root, &path, tree);
                }
                continue;
            } else if kind.is_file() {
                Entry::File(fs::read(&path).expect("a file reads"))
            } else {
                Entry::Special
            };
            tree.insert(below(&path), found);
        }
        if empty && at != root {
            tree.insert(below(at) + "/", Entry::Directory);
        }
    }
    let mut tree = Tree::new();
    walk(root, root, &mut tree);
    tree
}

/// `git` runs `git -C <top> <words>` under [`AUTHOR`] and the caller's `PATH` alone and returns
/// its standard output, so a commit's id is a function of the files it holds.
pub(super) fn git(top: &Path, words: &[&str]) -> Result<Vec<u8>, String> {
    let search = std::env::var_os("PATH").unwrap_or_else(|| SEARCH.into());
    let mut environ: Vec<(OsString, OsString)> = vec![("PATH".into(), search)];
    environ.extend(AUTHOR.map(|(name, value)| (name.into(), value.into())));
    let run = spawned(&environ, "git", |git| {
        git.args(["-c", "maintenance.auto=false", "-C"]);
        git.arg(top).args(words);
        git.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .and_then(Child::wait_with_output)
    .map_err(|error| format!("git {} cannot start: {error}", words[0]))?;
    if !run.status.success() {
        let said = String::from_utf8_lossy(&run.stderr);
        return Err(format!(
            "git {} ended with {}: {said}",
            words[0], run.status
        ));
    }
    Ok(run.stdout)
}

/// `committed` makes `top` a repository whose one commit holds the files that stand in it, on the
/// branch `replay` and under the name `origin/main`. The repository names its objects by SHA-1
/// and starts from an empty template.
pub(super) fn committed(top: &Path) -> Result<(), String> {
    for words in [
        &[
            "init",
            "-q",
            "-b",
            "replay",
            "--object-format=sha1",
            "--template=",
        ][..],
        &["add", "-A"],
        &["commit", "-q", "-m", "the base"],
        &["update-ref", "refs/remotes/origin/main", "HEAD"],
    ] {
        git(top, words)?;
    }
    Ok(())
}

/// What one run left: its exit status, its two streams, each entry of the work directory it made
/// or changed, and each it removed.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    code: u8,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    written: Tree,
    removed: Vec<String>,
}

/// `recorded` reads one recorded result, which must hold its `code`, `stdout`, `stderr` and
/// `written` members.
fn recorded(result: &Value, places: &Places, what: &str) -> Result<Outcome, String> {
    let result = members(result, what)?;
    let mut written = Tree::new();
    for (name, value) in members(member(result, "written", what)?, what)?.iter() {
        let name = name.to_str().ok_or("a written name holds a surrogate")?;
        let entry = match value {
            _ if name.ends_with('/') => Entry::Directory,
            Value::Object(link) => {
                Entry::Link(PathBuf::from(text(member(link, "link", what)?, what)?))
            }
            other => Entry::File(places.bytes(other, what)?),
        };
        written.insert(name.to_owned(), entry);
    }
    let removed = match result.get("removed") {
        Some(Value::Array(names)) => names
            .iter()
            .map(|name| text(name, what).map(str::to_owned))
            .collect::<Result<_, _>>()?,
        Some(_) => {
            return Err(format!(
                "missing output: {what} lists its removed entries in no array"
            ));
        }
        None => Vec::new(),
    };
    Ok(Outcome {
        code: byte(member(result, "code", what)?, what)?,
        stdout: places.bytes(member(result, "stdout", what)?, what)?,
        stderr: places.bytes(member(result, "stderr", what)?, what)?,
        written,
        removed,
    })
}

/// `expected` is the result a run of `row` must equal: the script's, or the tool's of a `stated`
/// difference. A stated difference names itself, differs from the script's result, and keeps
/// every nonzero exit of the script nonzero.
fn expected(row: &Object, places: &Places, name: &str) -> Result<Outcome, String> {
    let script = recorded(member(row, "script", name)?, places, name)?;
    let Some(stated) = row.get("stated") else {
        return Ok(script);
    };
    let stated = members(stated, name)?;
    if text(member(stated, "difference", name)?, name)?.is_empty() {
        return Err(format!("missing output: {name} names no difference"));
    }
    let tool = recorded(member(stated, "tool", name)?, places, name)?;
    if tool == script {
        return Err(format!(
            "{name} states a difference between two equal results"
        ));
    }
    if script.code != 0 && tool.code == 0 {
        return Err(format!(
            "{name} states a difference that turns a refusal into a pass"
        ));
    }
    Ok(tool)
}

/// `identity` is what a report on standard output says of its verdict: its code, whether it
/// credits, each refusal's code and record in order, and the class of its crash. A standard
/// output that is no report with a `refusals` array has none.
fn identity(stdout: &[u8]) -> Option<String> {
    let Value::Object(report) = json::parse(std::str::from_utf8(stdout).ok()?).ok()? else {
        return None;
    };
    let Value::Array(refusals) = report.get("refusals")? else {
        return None;
    };
    let shown = |holder: &Object, name: &str| {
        holder
            .get(name)
            .map_or_else(|| "absent".to_owned(), json::line)
    };
    let refusals: Vec<String> = refusals
        .iter()
        .map(|refusal| match refusal {
            Value::Object(refusal) => {
                format!("{} of {}", shown(refusal, "code"), shown(refusal, "record"))
            }
            other => json::line(other),
        })
        .collect();
    let crash = match report.get("crash") {
        Some(Value::String(crash)) => crash
            .to_str()
            .and_then(|crash| crash.split(':').next())
            .map(str::to_owned),
        _ => None,
    };
    Some(format!(
        "code {}, credited {}, refusals [{}], crash {crash:?}",
        shown(&report, "code"),
        shown(&report, "credited"),
        refusals.join("; ")
    ))
}

/// `differing` names the first part in which `ran` differs from `recorded`, in the order exit
/// status, refusal identity, standard output, standard error, written entries, removed entries.
fn differing(name: &str, ran: &Outcome, recorded: &Outcome) -> Result<(), String> {
    let shown = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    if ran.code != recorded.code {
        return Err(format!(
            "{name}: the exit status is {}, recorded {}; standard error {:?}",
            ran.code,
            recorded.code,
            shown(&ran.stderr)
        ));
    }
    let (found, held) = (identity(&ran.stdout), identity(&recorded.stdout));
    if found != held {
        return Err(format!(
            "{name}: the refusal's identity is {found:?}, recorded {held:?}"
        ));
    }
    for (stream, ran, recorded) in [
        ("output", &ran.stdout, &recorded.stdout),
        ("error", &ran.stderr, &recorded.stderr),
    ] {
        if ran != recorded {
            return Err(format!(
                "{name}: the standard {stream} is {:?}, recorded {:?}",
                shown(ran),
                shown(recorded)
            ));
        }
    }
    if ran.written != recorded.written {
        let names = |tree: &Tree| tree.keys().cloned().collect::<Vec<_>>();
        let changed: Vec<&String> = ran
            .written
            .iter()
            .filter(|(name, entry)| recorded.written.get(*name) != Some(entry))
            .map(|(name, _)| name)
            .collect();
        return Err(format!(
            "{name}: the run wrote {:?}, recorded {:?}; other bytes in {changed:?}",
            names(&ran.written),
            names(&recorded.written)
        ));
    }
    if ran.removed != recorded.removed {
        return Err(format!(
            "{name}: the run removed {:?}, recorded {:?}",
            ran.removed, recorded.removed
        ));
    }
    Ok(())
}

/// `manifests` writes a package manifest for each crate directory of `top` that holds
/// `src/lib.rs` and no `Cargo.toml`. The frozen script read no manifest, so a recorded checkout
/// holds none, and the verifier reads a record of a lane that runs one crate's library from
/// that library by the crate's manifest. [`ran`] writes the files behind a row's base commit, so
/// each commit id of a recorded result is that of the recorded files alone.
///
/// `manifests` checks the file type of `crates`, each crate entry, its `src`, and its
/// `src/lib.rs`, using each entry's own metadata. A crate qualifies when its entry and `src`
/// are directories and `src/lib.rs` is a regular file. If any of the four entries is a
/// symbolic link, `manifests` reports its path relative to `top` and ends: a manifest for that
/// crate could land outside the checkout if `crates` or the crate entry redirected creation.
/// Exclusive creation preserves every existing `Cargo.toml` entry, including a dangling
/// symbolic link.
///
/// # Errors
///
/// `manifests` returns an error that names the path for a symbolic link at `crates`, at a
/// crate's name, at the crate's `src` or at the crate's `src/lib.rs`, and for a metadata error
/// other than `NotFound` on one of those paths. On a creation error other than `AlreadyExists`,
/// or on a write error, `manifests` reports the crate's name. It also returns an error for a
/// crate name outside UTF-8. On a `read_dir` error for `crates`, or an error on one of the
/// listing's entries, `manifests` reports `crates`. If `crates` is missing, `manifests` returns
/// `Ok(())`.
pub(crate) fn manifests(top: &Path) -> Result<(), String> {
    let own = |path: &Path| {
        let place = path.strip_prefix(top).unwrap_or(path).display();
        match fs::symlink_metadata(path) {
            Ok(status) if status.file_type().is_symlink() => Err(format!(
                "{place} is a symbolic link, and a manifest is written for no crate behind one"
            )),
            Ok(status) => Ok(Some(status.file_type())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(format!("{place} cannot be read: {error}")),
        }
    };
    let directory = |path: &Path| Ok::<_, String>(own(path)?.is_some_and(|kind| kind.is_dir()));
    let crates = top.join("crates");
    if own(&crates)?.is_none() {
        return Ok(());
    }
    let unlisted = |error: std::io::Error| format!("crates cannot be listed: {error}");
    for entry in fs::read_dir(&crates).map_err(unlisted)? {
        let entry = entry.map_err(unlisted)?;
        let package = entry.path();
        let source = package.join("src");
        if !(directory(&package)? && directory(&source)?) {
            continue;
        }
        if !own(&source.join("lib.rs"))?.is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_str().ok_or("a crate's name is no text")?;
        let text =
            format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n");
        let failed =
            |error: std::io::Error| format!("the manifest of {name} cannot be written: {error}");
        match fs::File::create_new(package.join("Cargo.toml")) {
            Ok(mut manifest) => manifest.write_all(text.as_bytes()).map_err(failed)?,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(failed(error)),
        }
    }
    Ok(())
}

/// `member_planted` plants the files that the member `name` of `holder` holds, where it holds
/// one, below `root`.
fn member_planted(root: &Path, holder: &Object, name: &str, what: &str) -> Result<(), String> {
    match holder.get(name) {
        Some(files) => plant(root, members(files, what)?),
        None => Ok(()),
    }
}

/// The revision that every recorded evidence directory's receipt names.
const RAN_AT: &str = "0123456789abcdef0123456789abcdef01234567\n";

fn committed_runs(work: &Path, row: &Object) -> std::io::Result<()> {
    let Some(Value::Object(files)) = row.get("work") else {
        return Ok(());
    };
    for (path, _) in files.iter() {
        let named = path.to_str().and_then(|path| path.rsplit_once('/'));
        if let Some((evidence, name)) = named
            && !name.is_empty()
        {
            fs::write(work.join(evidence).join("commit.txt"), RAN_AT)?;
        }
    }
    Ok(())
}

/// `ran` writes the document's checkout with the row's `files` over it, the row's `work` beside
/// it, and runs the row's `args` through the seam under the row's `env`, `PATH` as [`SEARCH`]
/// and the row's `results` as `RESULTS`. A row with a `base` member first commits the checkout
/// with the `base` files over it and then writes the checkout's files again, so a `base` file
/// that replaced a file of the checkout stands in that commit alone. A crate of the checkout
/// that holds a library root and no manifest gets one by [`manifests`], behind that commit. A
/// run that changes the
/// checkout triggers an error.
fn ran(
    seam: &dyn Seam,
    checkout: &Object,
    row: &Object,
    name: &str,
) -> Result<(Outcome, Outcome), String> {
    let (scratch, _removed) = seam.scratch();
    let places = Places {
        top: scratch.join("checkout"),
        work: scratch.join("work"),
    };
    for directory in [&places.top, &places.work] {
        fs::create_dir(directory)
            .map_err(|error| format!("{name}: no scratch directory: {error}"))?;
    }
    plant(&places.top, checkout)?;
    if row.get("base").is_some() {
        member_planted(&places.top, row, "base", name)?;
        committed(&places.top)?;
        plant(&places.top, checkout)?;
    }
    member_planted(&places.top, row, "files", name)?;
    manifests(&places.top).map_err(|error| format!("{name}: {error}"))?;
    member_planted(&places.work, row, "work", name)?;
    committed_runs(&places.work, row).map_err(|error| format!("{name}: {error}"))?;
    let (held, before) = (snapshot(&places.top), snapshot(&places.work));
    let mut environ: Vec<(OsString, OsString)> = vec![("PATH".into(), SEARCH.into())];
    if let Some(env) = row.get("env") {
        for (variable, value) in members(env, name)?.iter() {
            let variable = variable
                .to_str()
                .ok_or("a variable's name holds a surrogate")?;
            environ.push((variable.into(), places.placed(text(value, name)?).into()));
        }
    }
    if let Some(results) = row.get("results") {
        let results = match results {
            Value::Array(bytes) => bytes
                .iter()
                .map(|value| byte(value, name))
                .collect::<Result<_, _>>()?,
            other => text(other, name)?.as_bytes().to_vec(),
        };
        environ.push(("RESULTS".into(), OsString::from_vec(results)));
    }
    let Value::Array(args) = member(row, "args", name)? else {
        return Err(format!("missing output: {name} holds its args in no array"));
    };
    let args: Vec<OsString> = args
        .iter()
        .map(|arg| text(arg, name).map(|arg| places.placed(arg).into()))
        .collect::<Result<_, _>>()?;
    let (code, stdout, stderr) = seam.run(&places.top, &args, &environ);
    let after = snapshot(&places.work);
    if snapshot(&places.top) != held {
        return Err(format!("{name}: the run changed the checkout"));
    }
    let outcome = Outcome {
        code,
        stdout,
        stderr,
        written: after
            .iter()
            .filter(|(entry, found)| before.get(*entry) != Some(found))
            .map(|(entry, found)| (entry.clone(), found.clone()))
            .collect(),
        removed: before
            .keys()
            .filter(|entry| !after.contains_key(*entry))
            .cloned()
            .collect(),
    };
    Ok((outcome, expected(row, &places, name)?))
}

/// `replayed` runs each row that `document` lists for `command` and returns their count.
///
/// # Errors
///
/// Before any run, `replayed` refuses a document whose header names another command, script blob
/// or interpreter (`wrong provenance`), that lists no row (`no case`), that lists a row it does
/// not hold (`missing row`) or holds one it does not list, and a row whose recorded result lacks
/// a member (`missing output`). A row whose files cannot be written, or whose run changes the
/// checkout, ends the replay at that row. After the runs `replayed` returns one line for each
/// row whose run differs from its record.
pub(super) fn replayed(seam: &dyn Seam, command: &str, document: &Value) -> Result<usize, String> {
    let document = members(document, "the document")?;
    let header = members(member(document, "recorded", "the document")?, "the header")?;
    let pins = [
        ("command", command),
        ("script", script(command)),
        ("python", PYTHON),
    ];
    for (name, pinned) in pins {
        let found = header.get(name).map(json::line).unwrap_or_default();
        if found != format!("\"{pinned}\"") {
            return Err(format!(
                "wrong provenance: {name} is {found}, not {pinned:?}"
            ));
        }
    }
    let checkout = members(
        member(document, "checkout", "the document")?,
        "the checkout",
    )?;
    let (Value::Array(listed), Value::Array(rows)) = (
        member(header, "rows", "the header")?,
        member(document, "rows", "the document")?,
    ) else {
        return Err("missing output: the rows stand in no array".into());
    };
    if listed.is_empty() {
        return Err("no case: the document lists no row".into());
    }
    let mut held = BTreeMap::new();
    for row in rows {
        let row = members(row, "a row")?;
        let name = text(member(row, "name", "a row")?, "a row's name")?;
        if held.insert(name, row).is_some() {
            return Err(format!("the row {name} stands twice"));
        }
    }
    let mut names = BTreeSet::new();
    for name in listed {
        let name = text(name, "a listed name")?;
        if !held.contains_key(name) {
            return Err(format!("missing row: {name}"));
        }
        if !names.insert(name) {
            return Err(format!("the row {name} is listed twice"));
        }
    }
    if let Some(unlisted) = held.keys().find(|name| !names.contains(*name)) {
        return Err(format!("the row {unlisted} is not listed"));
    }
    let nowhere = Places {
        top: PathBuf::from("{top}"),
        work: PathBuf::from("{work}"),
    };
    for (name, row) in &held {
        expected(row, &nowhere, name)?;
    }
    let mut differences = Vec::new();
    for (name, row) in &held {
        let (outcome, recorded) = ran(seam, checkout, row, name)?;
        if let Err(difference) = differing(name, &outcome, &recorded) {
            differences.push(difference);
        }
    }
    if differences.is_empty() {
        Ok(held.len())
    } else {
        Err(differences.join("\n"))
    }
}

/// `single` is `document` with the row `name` alone, listed alone, after `edit` changed the
/// result its run must equal.
fn single(document: &Value, name: &str, edit: impl FnOnce(&mut Object)) -> Value {
    let Value::Object(mut document) = document.clone() else {
        panic!("a recorded file holds an object");
    };
    let Some(Value::Array(rows)) = document.get("rows") else {
        panic!("a recorded file holds its rows");
    };
    let mut row = rows
        .iter()
        .find(|row| matches!(row, Value::Object(row) if row.get("name") == Some(&Value::String(name.into()))))
        .unwrap_or_else(|| panic!("the recorded file holds the row {name}"))
        .clone();
    let Value::Object(held) = &mut row else {
        panic!("a row is an object");
    };
    let result = match held.get_mut("stated") {
        Some(Value::Object(stated)) => stated.get_mut("tool"),
        _ => held.get_mut("script"),
    };
    let Some(Value::Object(result)) = result else {
        panic!("the row {name} holds its result");
    };
    edit(result);
    document.insert("rows", Value::Array(vec![row]));
    let Some(Value::Object(header)) = document.get_mut("recorded") else {
        panic!("a recorded file holds its header");
    };
    header.insert("rows", Value::Array(vec![Value::String(name.into())]));
    Value::Object(document)
}

/// `control` is the replay's negative control on the refusing row `name`: the row passes as
/// recorded, a recorded exit status of 0 fails it at the exit status, and a recorded report
/// with its refusals removed, or its crash where it holds no refusal, fails it at the refusal's
/// identity.
pub(super) fn control(seam: &dyn Seam, command: &str, recorded: &str, name: &str) {
    let recorded = document(recorded);
    assert_eq!(
        replayed(seam, command, &single(&recorded, name, |_| {})),
        Ok(1)
    );
    let passing = single(&recorded, name, |result| {
        assert_ne!(
            result.get("code"),
            Some(&Value::Integer(0u64.into())),
            "{name} refuses"
        );
        result.insert("code", Value::Integer(0u64.into()));
    });
    let failure = replayed(seam, command, &passing).unwrap_err();
    assert!(
        failure.starts_with(&format!("{name}: the exit status is ")),
        "{failure}"
    );
    let emptied = single(&recorded, name, |result| {
        let Some(Value::String(stdout)) = result.get("stdout") else {
            panic!("{name} holds its standard output");
        };
        let report = json::parse(stdout.to_str().expect("the report is UTF-8"));
        let Ok(Value::Object(mut report)) = report else {
            panic!("{name} prints a report");
        };
        if matches!(report.get("refusals"), Some(Value::Array(refusals)) if !refusals.is_empty()) {
            report.insert("refusals", Value::Array(Vec::new()));
        } else {
            report
                .remove("crash")
                .unwrap_or_else(|| panic!("{name} holds a refusal or a crash"));
        }
        let stdout = json::line_sorted(&Value::Object(report)) + "\n";
        result.insert("stdout", Value::String(stdout.into()));
    });
    let failure = replayed(seam, command, &emptied).unwrap_err();
    assert!(
        failure.starts_with(&format!("{name}: the refusal's identity is ")),
        "{failure}"
    );
}

/// `tampered` is the document `recorded` after `edit` changed it.
fn tampered(recorded: &str, edit: impl FnOnce(&mut Object)) -> Value {
    let Value::Object(mut document) = document(recorded) else {
        panic!("a recorded file holds an object");
    };
    edit(&mut document);
    Value::Object(document)
}

fn header(document: &mut Object) -> &mut Object {
    match document.get_mut("recorded") {
        Some(Value::Object(header)) => header,
        _ => panic!("a recorded file holds its header"),
    }
}

fn rows(document: &mut Object) -> &mut Vec<Value> {
    match document.get_mut("rows") {
        Some(Value::Array(rows)) => rows,
        _ => panic!("a recorded file holds its rows"),
    }
}

/// `refused_stated` is the first row of `document` that states a difference from a nonzero exit
/// of the script.
fn refused_stated(document: &mut Object) -> &mut Object {
    let refuses = |row: &Object| {
        let code = match row.get("script") {
            Some(Value::Object(script)) => script.get("code").map(json::line),
            _ => None,
        };
        row.get("stated").is_some() && code.is_some_and(|code| code != "0")
    };
    rows(document)
        .iter_mut()
        .find_map(|row| match row {
            Value::Object(row) if refuses(row) => Some(row),
            _ => None,
        })
        .expect("the document states a difference on a refusing row")
}

/// `refusing` holds that [`replayed`] refuses each form of `recorded`, a document of `command`,
/// that it cannot vouch for: another script blob, interpreter or command, a listed row that is
/// absent, a row that is not listed, a result without one of its four members, a stated
/// difference between equal results or from a refusal to a pass, and no row.
pub(super) fn refusing(seam: &dyn Seam, command: &str, recorded: &str) {
    let tampered = |edit: &dyn Fn(&mut Object)| tampered(recorded, edit);
    let Value::Object(mut first) = document(recorded) else {
        panic!("a recorded file holds an object");
    };
    let first = match rows(&mut first).first() {
        Some(Value::Object(row)) => json::line(row.get("name").expect("a row holds its name")),
        _ => panic!("a recorded file holds a row"),
    };
    let first = first.trim_matches('"');
    let refused = |document: Value| replayed(seam, command, &document).unwrap_err();
    let blob = "0".repeat(40);
    let other_script = tampered(&|document| {
        header(document).insert("script", Value::String(blob.as_str().into()))
    });
    assert_eq!(
        refused(other_script),
        format!(
            "wrong provenance: script is \"{blob}\", not {:?}",
            script(command)
        )
    );
    let other_python =
        tampered(&|document| header(document).insert("python", Value::String("3.12.1".into())));
    assert_eq!(
        refused(other_python),
        format!("wrong provenance: python is \"3.12.1\", not {PYTHON:?}")
    );
    let unnamed = tampered(&|document| {
        header(document).remove("script");
    });
    assert_eq!(
        refused(unnamed),
        format!("wrong provenance: script is , not {:?}", script(command))
    );
    assert_eq!(
        replayed(seam, "another", &document(recorded)).unwrap_err(),
        format!("wrong provenance: command is \"{command}\", not \"another\"")
    );
    let dropped = tampered(&|document| {
        rows(document).pop();
    });
    assert!(refused(dropped).starts_with("missing row: "));
    let unlisted = tampered(&|document| {
        let mut extra = rows(document)[0].clone();
        if let Value::Object(extra) = &mut extra {
            extra.insert("name", Value::String("a row of no list".into()));
        }
        rows(document).push(extra);
    });
    assert_eq!(refused(unlisted), "the row a row of no list is not listed");
    for output in ["code", "stdout", "stderr", "written"] {
        let cut = tampered(&|document| {
            let Some(Value::Object(row)) = rows(document).first_mut() else {
                panic!("a row is an object");
            };
            let Some(Value::Object(script)) = row.get_mut("script") else {
                panic!("a row holds the script's result");
            };
            script.remove(output).expect("the result holds each output");
        });
        assert!(
            refused(cut).starts_with(&format!("missing output: {first} holds no {output}")),
            "{output}"
        );
    }
    let surrogate = tampered(&|document| {
        let Some(Value::Object(row)) = rows(document).first_mut() else {
            panic!("a row is an object");
        };
        let Some(Value::Object(script)) = row.get_mut("script") else {
            panic!("a row holds the script's result");
        };
        let report = r#"{"crash": "\ud800 {top}"}"#;
        script.insert("stdout", Value::String(report.into()));
    });
    assert_eq!(
        refused(surrogate),
        format!("missing output: {first} holds a surrogate")
    );
    let equal = tampered(&|document| {
        let row = refused_stated(document);
        let script = row
            .get("script")
            .expect("a row holds the script's result")
            .clone();
        let Some(Value::Object(stated)) = row.get_mut("stated") else {
            panic!("a stated difference is an object");
        };
        stated.insert("tool", script);
    });
    assert!(refused(equal).ends_with(" states a difference between two equal results"));
    let passing = tampered(&|document| {
        let Some(Value::Object(stated)) = refused_stated(document).get_mut("stated") else {
            panic!("a stated difference is an object");
        };
        let Some(Value::Object(tool)) = stated.get_mut("tool") else {
            panic!("a stated difference holds the tool's result");
        };
        tool.insert("code", Value::Integer(0u64.into()));
    });
    assert!(refused(passing).ends_with(" states a difference that turns a refusal into a pass"));
    let empty = tampered(&|document| {
        rows(document).clear();
        header(document).insert("rows", Value::Array(Vec::new()));
    });
    assert_eq!(refused(empty), "no case: the document lists no row");
}

/// `link` is the member that [`plant`] writes as a symbolic link to `target`.
fn link(target: &Path) -> Value {
    let mut link = Object::new();
    let target = target.to_str().expect("a scratch path is UTF-8");
    link.insert("link", Value::String(target.into()));
    Value::Object(link)
}

/// `planting` holds that [`plant`] keeps each write and each removal below its root. A replay of
/// `recorded`, a document of `command`, whose checkout holds a symbolic link to a directory
/// beside the root and a member below that link ends at that member. With the link planted, a
/// file, a directory, a link and a removal named below it each fail. After each of these the
/// directory beside the root holds its one file with that file's bytes. A file, a directory and
/// a second link planted at a name a link holds each replace that link, and the first link's
/// target keeps its bytes. A name of zero parts fails and the root stays. The link at such a
/// name is written by [`planted`] and found by [`beneath`], which takes a link at the path
/// itself as the entry there.
pub(super) fn planting(seam: &dyn Seam, command: &str, recorded: &str) {
    let (scratch, _removed) = seam.scratch();
    let (root, outside) = (scratch.join("root"), scratch.join("outside"));
    for directory in [&root, &outside] {
        fs::create_dir(directory).expect("the directory is made");
    }
    let kept = outside.join("kept");
    fs::write(&kept, "kept").expect("the file beside the root is written");
    let tried = |name: &str, value: Value| {
        let mut files = Object::new();
        files.insert(name, value);
        plant(&root, &files)
    };
    let untouched = || {
        let held: Vec<_> = fs::read_dir(&outside)
            .expect("the directory beside the root lists")
            .map(|entry| entry.expect("the directory lists").file_name())
            .collect();
        assert_eq!(held, ["kept"]);
        assert_eq!(fs::read(&kept).expect("the file reads"), b"kept");
    };
    let pair = tampered(recorded, |document| {
        let Some(Value::Object(checkout)) = document.get_mut("checkout") else {
            panic!("a recorded file holds its checkout");
        };
        checkout.insert("out", link(&outside));
        checkout.insert("out/planted", Value::String("text".into()));
    });
    assert_eq!(
        replayed(seam, command, &pair),
        Err("out/planted lies below the symbolic link out".to_owned())
    );
    untouched();
    assert_eq!(tried("out", link(&outside)), Ok(()));
    for (name, value) in [
        ("out/planted", Value::String("text".into())),
        ("out/kept", Value::String("text".into())),
        ("out/bytes", Value::Array(vec![Value::Integer(7u64.into())])),
        ("out/made/", Value::String(String::new().into())),
        ("out/made/planted", Value::String("text".into())),
        ("out/linked", link(&root)),
        ("out/kept", Value::Null),
    ] {
        assert_eq!(
            tried(name, value),
            Err(format!("{name} lies below the symbolic link out")),
        );
        untouched();
    }
    for (name, value) in [
        ("file", Value::String("text".into())),
        ("directory/", Value::String(String::new().into())),
        ("link", link(&root)),
    ] {
        let held = name.trim_end_matches('/');
        planted(&root, held, link(&kept));
        let path = beneath(&root, held, false);
        assert_eq!(fs::read_link(&path).expect("the link reads"), kept);
        assert_eq!(tried(name, value), Ok(()), "{name}");
        untouched();
        let status = fs::symlink_metadata(&path).expect("the entry has a status");
        match name {
            "file" => assert_eq!(fs::read(&path).expect("the file reads"), b"text"),
            "directory/" => assert!(status.is_dir(), "{name}"),
            _ => assert_eq!(fs::read_link(&path).expect("the link reads"), root),
        }
        assert_eq!(status.file_type().is_symlink(), name == "link", "{name}");
    }
    assert_eq!(
        tried("", Value::Null),
        Err("\"\" names no place below its directory".to_owned())
    );
    assert!(root.is_dir());
}

/// [`manifests`] creates a missing `Cargo.toml` for a crate with a library root and keeps the
/// bytes of an existing one. A second call preserves the checkout. [`manifests`] skips regular
/// files in `crates`, a directory without `src` and a crate without `src/lib.rs`. If `crates`,
/// `crates/<crate>`, `src`, or `src/lib.rs` on the crate path is a symbolic link, [`manifests`]
/// reports the link's checkout-relative path. [`manifests`] preserves a dangling `Cargo.toml`
/// symlink. Each call preserves the contents of `outside`.
pub(super) fn manifesting(seam: &dyn Seam) {
    let (scratch, _removed) = seam.scratch();
    let text = |text: &str| Value::String(text.into());
    let checkout = |name: &str, files: &[(&str, Value)]| {
        let top = scratch.join(name);
        fs::create_dir(&top).expect("the directory is made");
        let mut planted = Object::new();
        for (name, value) in files {
            planted.insert(*name, value.clone());
        }
        plant(&top, &planted).expect("the files are planted");
        top
    };
    let outside = checkout("outside", &[("crates/behind/src/lib.rs", text(""))]);
    let held = snapshot(&outside);
    let plain = checkout(
        "plain",
        &[
            ("crates/made/src/lib.rs", text("")),
            ("crates/kept/src/lib.rs", text("")),
            ("crates/kept/Cargo.toml", text("own\n")),
            ("crates/rootless/src/main.rs", text("")),
            ("crates/sourceless/notes", text("")),
            ("crates/notes", text("")),
        ],
    );
    let mut expected = snapshot(&plain);
    let manifest = "[package]\nname = \"made\"\nversion = \"0.0.0\"\nedition = \"2024\"\n";
    expected.insert(
        "crates/made/Cargo.toml".to_owned(),
        Entry::File(manifest.into()),
    );
    for _ in 0..2 {
        assert_eq!(manifests(&plain), Ok(()));
        assert_eq!(snapshot(&plain), expected);
    }
    let behind = outside.join("crates/behind");
    for (name, linked, target) in [
        ("linked-crates", "crates", outside.join("crates")),
        ("linked-crate", "crates/behind", behind.clone()),
        ("linked-source", "crates/behind/src", behind.join("src")),
        (
            "linked-root",
            "crates/behind/src/lib.rs",
            behind.join("src/lib.rs"),
        ),
    ] {
        let top = checkout(name, &[(linked, link(&target))]);
        let planted = snapshot(&top);
        let refused = manifests(&top);
        assert_eq!(snapshot(&outside), held, "{linked}");
        assert_eq!(snapshot(&top), planted, "{linked}");
        assert_eq!(
            refused,
            Err(format!(
                "{linked} is a symbolic link, and a manifest is written for no crate behind one"
            )),
        );
    }
    let dangling = checkout(
        "dangling",
        &[
            ("crates/made/src/lib.rs", text("")),
            ("crates/made/Cargo.toml", link(&outside.join("absent.toml"))),
        ],
    );
    let planted = snapshot(&dangling);
    let passed = manifests(&dangling);
    assert_eq!(snapshot(&outside), held);
    assert_eq!(snapshot(&dangling), planted);
    assert_eq!(passed, Ok(()));
}

/// If `crates` is missing, [`manifests`] returns `Ok(())`. If `crates` is a regular file, or a
/// directory this process lacks permission to list, [`manifests`] reports `crates`.
pub(super) fn scanning(seam: &dyn Seam) {
    let (scratch, _removed) = seam.scratch();
    let top = scratch.join("checkout");
    fs::create_dir(&top).expect("the directory is made");
    assert_eq!(manifests(&top), Ok(()));
    assert_eq!(snapshot(&top), Tree::new());
    let unlisted = |found: Result<(), String>| {
        let named = matches!(&found, Err(error) if error.starts_with("crates cannot be listed: "));
        assert!(named, "{found:?}");
    };
    let crates = top.join("crates");
    fs::write(&crates, "").expect("the file is written");
    unlisted(manifests(&top));
    fs::remove_file(&crates).expect("the file is removed");
    let mut files = Object::new();
    files.insert(
        "crates/made/src/lib.rs",
        Value::String(String::new().into()),
    );
    plant(&top, &files).expect("the files are planted");
    let planted = snapshot(&top);
    let mode = |mode| {
        fs::set_permissions(&crates, fs::Permissions::from_mode(mode)).expect("the mode is set");
    };
    mode(0o000);
    let closed = fs::read_dir(&crates).is_err();
    let found = manifests(&top);
    mode(0o700);
    if closed {
        unlisted(found);
        assert_eq!(snapshot(&top), planted);
    } else {
        eprintln!("this process passes permission checks, so no denial is exercised");
    }
    assert_eq!(manifests(&top), Ok(()));
    assert!(top.join("crates/made/Cargo.toml").is_file());
}

/// A seam whose rows run in a directory of the given name, made in a scratch directory of the
/// seam it wraps.
struct Named<'a>(&'a dyn Seam, &'a str);

impl Seam for Named<'_> {
    fn scratch(&self) -> (PathBuf, Box<dyn Any>) {
        let (made, removed) = self.0.scratch();
        let named = made.join(self.1);
        fs::create_dir(&named).expect("the named directory is made");
        (named, removed)
    }

    fn run(
        &self,
        top: &Path,
        args: &[OsString],
        environ: &[(OsString, OsString)],
    ) -> (u8, Vec<u8>, Vec<u8>) {
        self.0.run(top, args, environ)
    }
}

/// `escaping` holds that the `rows` rows of `recorded`, a document of `command`, replay in a
/// directory whose name holds characters a JSON report escapes and a Python `repr` escapes or
/// chooses its quotes by: a double quote alone, a single quote alone, and both quotes with a
/// backslash, the delete character and letters past U+007F inside and past the basic plane.
pub(super) fn escaping(seam: &dyn Seam, command: &str, recorded: &str, rows: usize) {
    for name in [
        "a \"double\" quote",
        "a 'single' quote",
        "both \" and ' \\ \u{7f} \u{e9} \u{1f600}",
    ] {
        let replay = replayed(&Named(seam, name), command, &document(recorded));
        assert_eq!(replay, Ok(rows), "{name:?}");
    }
}
