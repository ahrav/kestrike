//! The replay holds the tool `judge-rc11` to what `scripts/judge-rc11.py` gave on the rows of
//! `replay_recorded.json`. A recorder kept outside the tree wrote each row from one run of the script
//! at the commit and the blob the document's head names: the arguments, the environment, the input
//! files, the exit status, both streams and each file the run wrote or removed.
//!
//! A library row runs [`command`] on a scratch top made from the document: the head's declaration,
//! litmus files and three catalog files, with the row's edits. A command row starts
//! `bash scripts/tool.sh judge-rc11 ...` on the checkout, whose declaration and litmus files the head
//! names by their SHA-256. Each row's work directory holds the evidence the row names, and the replay
//! compares the exit status, standard output, standard error and the whole work directory after the
//! run with the row.
//!
//! The document writes three things in place of bytes: `{top}` for the top's path, `{work}` for the
//! work directory's path, and `{sha256 top <path>}` or `{sha256 work <path>}` for a receipt's digest of
//! a file whose bytes hold one of those paths, or of a catalog file of the checkout in a command row.
//!
//! [`DIFFERENCES`] lists each row with an expected mismatch between the script and the tool, with
//! the script's words and the tool's; every other row compares byte for byte.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use super::command::command;
use super::test_support::checkout;
use crate::environ::Environ;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::process::{Interrupt, captured_within};
use crate::python::hexdigest;
use crate::restart::{Holder, install_beside};
use crate::stand_in::{assert_written, install};

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("replay_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

/// The commit of `main` the rows were recorded at.
const COMMIT: &str = "adfcc54988a85e8ee29c842a6f4edcae1a692f75";

/// The blob of `scripts/judge-rc11.py` at [`COMMIT`].
const SCRIPT: &str = "760007728e15658de02779c576dee08de4b85a9a";

/// The rows of each kind: those that run [`command`] and those that start the launcher.
const CENSUS: [(&str, usize, usize); 9] = [
    ("judge", 41, 0),
    ("identity", 2, 2),
    ("relation", 134, 0),
    ("root", 6, 0),
    ("lane", 2, 0),
    ("control", 41, 0),
    ("options", 1, 0),
    ("boundary", 19, 0),
    ("command", 0, 6),
];

/// The members every row holds.
const MEMBERS: [&str; 15] = [
    "name", "kind", "case", "recorded", "seam", "base", "top", "work", "args", "env", "cwd",
    "exit", "stdout", "stderr", "after",
];

/// The judge reads each of these variables. A command row's child receives one of them only from
/// the row's `env`.
const CLEARED: [&str; 4] = [
    "HERDLIB",
    "GITHUB_RUN_ID",
    "GITHUB_RUN_ATTEMPT",
    "GITHUB_JOB",
];

/// The limit of one start of the launcher, which builds the tool on its first start.
const STARTED_WITHIN: Duration = Duration::from_secs(1800);

fn items(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("an array, not {other:?}"),
    }
}

fn members(value: &Value) -> &Object {
    match value {
        Value::Object(members) => members,
        other => panic!("an object, not {other:?}"),
    }
}

fn at<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the object holds {key}"))
}

fn utf8(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a string, not {other:?}"),
    }
}

fn head() -> &'static Object {
    members(at(&RECORDED, "recorded"))
}

fn rows() -> &'static [Value] {
    items(at(&RECORDED, "rows"))
}

fn row(name: &str) -> &'static Object {
    rows()
        .iter()
        .map(members)
        .find(|row| utf8(at(row, "name")) == name)
        .unwrap_or_else(|| panic!("the document records the row {name}"))
}

/// `admitted` checks the head's commit and script blob, then each row's members of [`MEMBERS`] and
/// its own commit and blob, then the count of rows of each kind and seam against [`CENSUS`], then
/// that each row has a name of its own. It returns the first fault.
fn admitted(head: &Object, rows: &[Value]) -> Result<(), String> {
    let blob = head
        .get("scripts")
        .and_then(|scripts| members(scripts).get("scripts/judge-rc11.py"));
    if head.get("commit").map(utf8) != Some(COMMIT) || blob.map(utf8) != Some(SCRIPT) {
        return Err("the head names another commit or another blob of the script".to_owned());
    }
    let mut found: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut names = Vec::new();
    for row in rows.iter().map(members) {
        let name = row.get("name").map_or("a row without a name", utf8);
        for member in MEMBERS {
            if row.get(member).is_none() {
                return Err(format!("{name} lacks its {member}"));
            }
        }
        let recorded = members(at(row, "recorded"));
        if recorded.get("commit").map(utf8) != Some(COMMIT)
            || recorded.get("script").map(utf8) != Some(SCRIPT)
        {
            return Err(format!("{name} was recorded at another commit or blob"));
        }
        *found
            .entry((utf8(at(row, "kind")), utf8(at(row, "seam"))))
            .or_insert(0) += 1;
        names.push(name);
    }
    for (kind, library, launched) in CENSUS {
        for (seam, pinned) in [("library", library), ("command", launched)] {
            let rows = found.remove(&(kind, seam)).unwrap_or(0);
            if rows != pinned {
                return Err(format!(
                    "{rows} {seam} rows of the kind {kind}, not {pinned}"
                ));
            }
        }
    }
    if let Some(((kind, seam), _)) = found.first_key_value() {
        return Err(format!(
            "rows of the kind {kind} and the seam {seam}, which the census lacks"
        ));
    }
    let listed = names.len();
    names.sort_unstable();
    names.dedup();
    if names.len() != listed {
        return Err("two rows share a name".to_owned());
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Entry {
    /// An empty directory.
    Directory,
    File(Vec<u8>),
    /// A regular file whose mode denies its owner the read.
    Denied,
    /// An entry of another type, or a file whose read failed, with its description.
    Other(String),
}

/// Paths relative to one root map to entries and their optional recorded modes.
type Tree = BTreeMap<String, (Entry, Option<u32>)>;

/// The directories that `{top}` and `{work}` stand for in one row's run.
struct Places {
    top: PathBuf,
    work: PathBuf,
}

impl Places {
    fn expand(&self, text: &str) -> String {
        text.replace("{top}", plain(&self.top))
            .replace("{work}", plain(&self.work))
    }
}

/// A path of ASCII letters, digits, spaces, `/`, `.`, `_` and `-` reads the same as bytes, inside a
/// JSON string and inside Python's `repr`, the three places a row holds a placeholder.
///
/// # Panics
///
/// `plain` panics if `path` is empty or contains any other byte.
fn plain(path: &Path) -> &str {
    let text = path.to_str().unwrap_or_default();
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || b" /._-".contains(&byte);
    assert!(
        !text.is_empty() && text.bytes().all(plain),
        "the replay needs a temporary directory and a checkout whose paths hold ASCII letters, \
         digits, spaces, '/', '.', '_' and '-' alone, and {} holds another byte",
        path.display()
    );
    text
}

fn unhex(digits: &str) -> Vec<u8> {
    let pairs = digits.as_bytes().chunks(2);
    pairs
        .map(|pair| {
            let pair = std::str::from_utf8(pair).expect("hexadecimal digits are ASCII");
            u8::from_str_radix(pair, 16).expect("a recorded byte is two hexadecimal digits")
        })
        .collect()
}

/// `form` reads one recorded file form: a text, `{"hex": ...}` for bytes outside UTF-8, either under
/// `{"mode": ..., ...}`, or `{"directory": true}`.
fn form(spec: &Value, places: &Places) -> (Entry, Option<u32>) {
    match spec {
        Value::String(_) => (Entry::File(places.expand(utf8(spec)).into_bytes()), None),
        Value::Object(form) if form.get("directory").is_some() => (Entry::Directory, None),
        Value::Object(form) => {
            let bytes = match form.get("hex") {
                Some(digits) => unhex(utf8(digits)),
                None => places.expand(utf8(at(form, "text"))).into_bytes(),
            };
            let mode = form.get("mode").map(|mode| match mode {
                Value::Integer(mode) => mode.to_string().parse().expect("a mode fits a u32"),
                other => panic!("a mode, not {other:?}"),
            });
            (Entry::File(bytes), mode)
        }
        other => panic!("a file form, not {other:?}"),
    }
}

fn file(spec: &Value, places: &Places) -> Vec<u8> {
    match form(spec, places).0 {
        Entry::File(bytes) => bytes,
        other => panic!("a file, not {other:?}"),
    }
}

fn overlay(tree: &mut Tree, edits: &Object, places: &Places) {
    for (name, spec) in edits.iter() {
        let name = name.to_str().expect("a recorded file name is UTF-8");
        if *spec == Value::Null {
            tree.remove(name);
        } else {
            tree.insert(name.to_owned(), form(spec, places));
        }
    }
}

/// A `Writer` writes a new file with an execute bit: it takes the file's path, bytes and mode.
type Writer<'a> = &'a mut dyn FnMut(&Path, &[u8], u32) -> io::Result<()>;

/// `place` is [`place_with`] with the stand-in writer as its writer.
fn place(root: &Path, tree: &Tree) {
    place_with(root, tree, &mut |path, bytes, mode| {
        install(path, bytes, mode, |_| {})
    });
}

/// `place_beside` is [`place_with`] with a writer that calls `beside` once for each file it
/// writes, while the stand-in writer's child stands stopped with the staged file open for writing.
fn place_beside(root: &Path, tree: &Tree, beside: &mut dyn FnMut()) {
    place_with(root, tree, &mut |path, bytes, mode| {
        install_beside(path, bytes, mode, &mut *beside)
    });
}

/// `place_with` creates entries under `root`. It hands each file whose recorded mode holds an
/// execute bit to `writer`, which leaves the file with that mode. It writes every other file
/// itself: it creates the file exclusively with mode `0o644` subject to the umask, then applies any
/// recorded mode after writing.
///
/// A row starts the executable it places. A child that another thread of this process forks keeps
/// each descriptor this process holds until the child's own `exec`, and the kernel refuses the
/// start of a file that is open for writing with `ETXTBSY`. The stand-in writer's child holds the
/// only descriptor for writing the file it stages, so this process holds none at any fork.
///
/// # Panics
///
/// `place_with` panics if `Path::components()` yields a component other than
/// `Component::Normal` for a name, if an entry stands at the path of a file with an execute bit, or
/// if `writer` returns an error.
fn place_with(root: &Path, tree: &Tree, writer: Writer<'_>) {
    for (name, (entry, mode)) in tree {
        let inside = Path::new(name)
            .components()
            .all(|step| matches!(step, std::path::Component::Normal(_)));
        assert!(inside, "the recorded name {name} stays under its root");
        let path = root.join(name);
        let directory = match entry {
            Entry::Directory => path.as_path(),
            _ => path.parent().expect("a joined path has a parent"),
        };
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .expect("the directories are made");
        let Entry::File(bytes) = entry else { continue };
        match mode {
            Some(mode) if mode & 0o111 != 0 => {
                let found = fs::symlink_metadata(&path).map_err(|error| error.kind());
                assert_eq!(
                    found.err(),
                    Some(ErrorKind::NotFound),
                    "the recorded name {name} is new under its root"
                );
                assert_written(&path, writer(&path, bytes, *mode));
            }
            _ => {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o644)
                    .open(&path)
                    .expect("the file is created");
                file.write_all(bytes).expect("the file is written");
                if let Some(mode) = mode {
                    let mode = fs::Permissions::from_mode(*mode);
                    file.set_permissions(mode).expect("the mode is set");
                }
            }
        }
    }
}

/// `listing` maps paths relative to `root` to entries for files, empty directories and entries of
/// other types.
fn listing(root: &Path) -> BTreeMap<String, Entry> {
    let mut found = BTreeMap::new();
    let mut pending = vec![PathBuf::new()];
    while let Some(relative) = pending.pop() {
        let mut held = 0;
        for entry in fs::read_dir(root.join(&relative)).expect("the directory lists") {
            let entry = entry.expect("the directory lists");
            held += 1;
            let name = relative.join(entry.file_name());
            let kind = entry.file_type().expect("the entry has a type");
            if kind.is_dir() {
                pending.push(name);
                continue;
            }
            let shown = if kind.is_file() {
                match fs::read(root.join(&name)) {
                    Ok(bytes) => Entry::File(bytes),
                    Err(error) if error.kind() == ErrorKind::PermissionDenied => Entry::Denied,
                    Err(error) => Entry::Other(error.to_string()),
                }
            } else {
                Entry::Other(format!("{kind:?}"))
            };
            found.insert(name.to_string_lossy().into_owned(), shown);
        }
        if held == 0 && relative.as_os_str() != "" {
            found.insert(relative.to_string_lossy().into_owned(), Entry::Directory);
        }
    }
    found
}

/// The row records `script`; `tool` supplies its replacement.
struct Difference {
    row: &'static str,
    number: u8,
    script: &'static str,
    tool: &'static str,
}

/// The usage block and the program's name as the script prints them ahead of an argument fault.
const SCRIPT_USAGE: &str = "usage: judge-rc11.py [-h] [--herd7 HERD7] [--libdir LIBDIR]\n                     \
     [--evidence EVIDENCE] [--revision REVISION]\n                     \
     {options,identity,judge}\njudge-rc11.py: error: ";

/// The usage block and the program's name as the tool prints them ahead of an argument fault.
const TOOL_USAGE: &str = "usage: judge-rc11 [-h] [--herd7 HERD7] [--libdir LIBDIR]\n                  \
     [--evidence EVIDENCE] [--revision REVISION]\n                  \
     {options,identity,judge,derive}\njudge-rc11: error: ";

/// `number` identifies the difference category: 1 the usage block and the program's name, 2 the
/// text behind `malformed evidence: `, 3 the decoder's words for bytes outside UTF-8, 4 the writer's
/// display of a path, 8 the reader's words for a text that is no JSON.
const DIFFERENCES: [Difference; 10] = [
    Difference {
        row: "judge-12",
        number: 4,
        script: "--output PosixPath('{work}/evidence/report.json') names",
        tool: "--output '{work}/evidence/report.json' names",
    },
    Difference {
        row: "judge-13",
        number: 2,
        script: "AttributeError(\"'list' object has no attribute 'get'\")",
        tool: "TypeError('the member version of a value that is no object')",
    },
    Difference {
        row: "judge-14",
        number: 2,
        script: "AttributeError(\"'int' object has no attribute 'startswith'\")",
        tool: "TypeError('the recorded version is no string')",
    },
    Difference {
        row: "judge-15",
        number: 2,
        script: "RecursionError('maximum recursion depth exceeded while decoding a JSON array from \
                 a unicode string')",
        tool: "RecursionError('nesting deeper than the reader takes at byte 1000')",
    },
    Difference {
        row: "relation-096",
        number: 3,
        script: "'utf-8' codec can't decode byte 0xff in position 0: invalid start byte",
        tool: "invalid utf-8 sequence of 1 bytes from index 0",
    },
    Difference {
        row: "boundary-identity-no-json",
        number: 8,
        script: "Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",
        tool: "expected a key at byte 1",
    },
    Difference {
        row: "boundary-receipt-directory",
        number: 4,
        script: "--output PosixPath('{work}/evidence/receipt.json') names",
        tool: "--output '{work}/evidence/receipt.json' names",
    },
    Difference {
        row: "boundary-judge-without-evidence",
        number: 1,
        script: SCRIPT_USAGE,
        tool: TOOL_USAGE,
    },
    Difference {
        row: "boundary-identity-without-herd7",
        number: 1,
        script: SCRIPT_USAGE,
        tool: TOOL_USAGE,
    },
    Difference {
        row: "command-options-refused",
        number: 1,
        script: SCRIPT_USAGE,
        tool: TOOL_USAGE,
    },
];

fn swapped(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    assert!(!from.is_empty(), "a replaced text holds a byte");
    let mut out = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(at) = rest.windows(from.len()).position(|window| window == from) {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(to);
        rest = &rest[at + from.len()..];
    }
    out.extend_from_slice(rest);
    out
}

fn escaped(text: &str) -> String {
    let line = json::line(&Value::String(text.into()));
    line[1..line.len() - 1].to_owned()
}

/// `told` replaces the script's words of each of the row's [`DIFFERENCES`] with the tool's, as plain
/// text and as the inside of a JSON string.
fn told(name: &str, places: &Places, mut bytes: Vec<u8>) -> Vec<u8> {
    for difference in DIFFERENCES.iter().filter(|stated| stated.row == name) {
        let script = places.expand(difference.script);
        let tool = places.expand(difference.tool);
        bytes = swapped(&bytes, script.as_bytes(), tool.as_bytes());
        let (quoted, tool) = (escaped(&script), escaped(&tool));
        if quoted != script {
            bytes = swapped(&bytes, quoted.as_bytes(), tool.as_bytes());
        }
    }
    bytes
}

/// For valid UTF-8 input, `bound` replaces `{sha256 work <path>}` with the digest of the file bytes
/// in `work`, and `{sha256 top <path>}` with the digest of the file under `places.top`. It returns
/// invalid UTF-8 input unchanged.
fn bound(text: &[u8], work: &BTreeMap<String, Entry>, places: &Places) -> Vec<u8> {
    let Ok(text) = std::str::from_utf8(text) else {
        return text.to_vec();
    };
    let mut out = String::new();
    let mut rest = text;
    while let Some((ahead, behind)) = rest.split_once("{sha256 ") {
        let (named, behind) = behind.split_once('}').expect("a digest's form closes");
        let digest = match named.split_once(' ').expect("a digest's form names a root") {
            ("work", path) => match work.get(path) {
                Some(Entry::File(bytes)) => hexdigest(bytes),
                other => panic!("{path} is a file of the work directory, not {other:?}"),
            },
            ("top", path) => {
                hexdigest(&fs::read(places.top.join(path)).expect("the top's file reads"))
            }
            (root, _) => panic!("a digest's form names top or work, not {root}"),
        };
        out.push_str(ahead);
        out.push_str(&digest);
        rest = behind;
    }
    out.push_str(rest);
    out.into_bytes()
}

struct Outcome {
    exit: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    work: BTreeMap<String, Entry>,
}

/// `expected` builds the outcome the row records for a run on the placed `work`, with the tool's
/// words in the place of the script's for the row's [`DIFFERENCES`]. The receipt comes last: it takes
/// the digests of the files as expected, and where a difference changed a file, that file's digest.
fn expected(row: &Object, places: &Places, work: &Tree) -> Outcome {
    let name = utf8(at(row, "name"));
    let mut tree: BTreeMap<String, Entry> = work
        .iter()
        .map(|(path, (entry, mode))| {
            let denied = mode.is_some_and(|mode| mode & 0o400 == 0);
            let entry = if denied { Entry::Denied } else { entry.clone() };
            (path.clone(), entry)
        })
        .collect();
    let mut digests: Vec<(String, String)> = Vec::new();
    for receipts in [false, true] {
        for (path, spec) in members(at(row, "after")).iter() {
            let path = path.to_str().expect("a recorded file name is UTF-8");
            if path.ends_with("receipt.json") != receipts {
                continue;
            }
            if *spec == Value::Null {
                tree.remove(path);
                continue;
            }
            let entry = match form(spec, places).0 {
                Entry::File(bytes) => {
                    let mut script = bound(&bytes, &tree, places);
                    for (from, to) in &digests {
                        script = swapped(&script, from.as_bytes(), to.as_bytes());
                    }
                    let tool = told(name, places, script.clone());
                    if tool != script {
                        digests.push((hexdigest(&script), hexdigest(&tool)));
                    }
                    Entry::File(tool)
                }
                entry => entry,
            };
            tree.insert(path.to_owned(), entry);
        }
    }
    let exit = match at(row, "exit") {
        Value::Integer(exit) => exit.to_string().parse().expect("an exit status fits"),
        other => panic!("an exit status, not {other:?}"),
    };
    Outcome {
        exit,
        stdout: told(name, places, file(at(row, "stdout"), places)),
        stderr: told(name, places, file(at(row, "stderr"), places)),
        work: tree,
    }
}

/// `around` decodes up to 120 bytes before `at` and up to 200 bytes starting at `at`, replacing
/// invalid UTF-8 with U+FFFD. Callers must ensure `at <= bytes.len()`.
fn around(bytes: &[u8], at: usize) -> String {
    let from = at.saturating_sub(120);
    let to = bytes.len().min(at.saturating_add(200));
    String::from_utf8_lossy(&bytes[from..to]).into_owned()
}

fn unlike(script: &[u8], tool: &[u8]) -> String {
    let at = script
        .iter()
        .zip(tool)
        .position(|(script, tool)| script != tool)
        .unwrap_or(script.len().min(tool.len()));
    format!(
        "at byte {at} the tool gives {:?} where the script gives {:?}",
        around(tool, at),
        around(script, at)
    )
}

/// `departure` names the first part of `ran` that differs from `script`: the exit status, standard
/// output, standard error, then the first entry of the work directory by its path.
fn departure(script: &Outcome, ran: &Outcome) -> Option<String> {
    if script.exit != ran.exit {
        return Some(format!(
            "exit {} where the script's is {}, with standard error {:?}",
            ran.exit,
            script.exit,
            around(&ran.stderr, 0)
        ));
    }
    let streams = [
        ("standard output", &script.stdout, &ran.stdout),
        ("standard error", &script.stderr, &ran.stderr),
    ];
    for (stream, script, tool) in streams {
        if script != tool {
            return Some(format!("{stream}: {}", unlike(script, tool)));
        }
    }
    let paths: std::collections::BTreeSet<&String> =
        script.work.keys().chain(ran.work.keys()).collect();
    for path in paths {
        match (script.work.get(path), ran.work.get(path)) {
            (script, tool) if script == tool => {}
            (Some(Entry::File(script)), Some(Entry::File(tool))) => {
                return Some(format!("{path}: {}", unlike(script, tool)));
            }
            (script, tool) => {
                let kind = |entry: Option<&Entry>| match entry {
                    None => "no entry".to_owned(),
                    Some(Entry::File(_)) => "a file".to_owned(),
                    Some(other) => format!("{other:?}"),
                };
                return Some(format!(
                    "{path}: the tool leaves {} where the script leaves {}",
                    kind(tool),
                    kind(script)
                ));
            }
        }
    }
    None
}

/// `launched` starts `bash <top>/scripts/tool.sh judge-rc11 <args>` in `cwd` with the caller's
/// environment less [`CLEARED`] and with `environ` set, and returns its exit status and streams.
fn launched(
    top: &Path,
    args: &[OsString],
    environ: &Environ,
    cwd: &Path,
) -> (i32, Vec<u8>, Vec<u8>) {
    let mut launcher = Command::new("bash");
    launcher
        .arg(top.join("scripts/tool.sh"))
        .arg("judge-rc11")
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for name in CLEARED {
        launcher.env_remove(name);
    }
    launcher.envs(environ.iter().map(|(name, value)| (name, value)));
    let child = launcher.spawn().expect("bash starts");
    let output = captured_within(child, STARTED_WITHIN, &Interrupt::new())
        .expect("the replay records no signal")
        .expect("the launcher's streams read and its exit is known")
        .expect("the launcher ends within its limit");
    let exit = output.status.code().expect("the tool ends with a status");
    (exit, output.stdout, output.stderr)
}

#[derive(Debug)]
enum Replay {
    Held,
    /// A superuser replay skips the row when a work entry's mode lacks the owner-read bit (`0o400`).
    PassedOver,
    Differs(String),
}

fn superuser() -> bool {
    // SAFETY: `geteuid` takes no argument and cannot fail.
    unsafe { libc::geteuid() == 0 }
}

/// `replayed` creates `work` under a scratch directory, uses a scratch `top` for library rows or the
/// checkout for command rows, runs the tool at the row's seam and compares what the run leaves with
/// the row.
fn replayed(row: &Object) -> Replay {
    let name = utf8(at(row, "name"));
    let scratch = Scratch::new("rc11-replay");
    let root = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let library = match utf8(at(row, "seam")) {
        "library" => true,
        "command" => false,
        other => panic!("{name} names the seam {other}"),
    };
    let top = if library {
        root.join("top")
    } else {
        fs::canonicalize(checkout()).expect("the checkout resolves")
    };
    let places = Places {
        top,
        work: root.join("work"),
    };
    let mut files = Tree::new();
    if library {
        overlay(&mut files, members(at(head(), "top")), &places);
        overlay(&mut files, members(at(row, "top")), &places);
        place(&places.top, &files);
    } else {
        assert!(
            members(at(row, "top")).is_empty(),
            "{name} edits the checkout"
        );
    }
    let mut work = Tree::new();
    if let base @ Value::String(_) = at(row, "base") {
        let bases = members(at(head(), "evidence"));
        overlay(&mut work, members(at(bases, utf8(base))), &places);
    }
    overlay(&mut work, members(at(row, "work")), &places);
    DirBuilder::new()
        .mode(0o700)
        .create(&places.work)
        .expect("the work directory is made");
    place(&places.work, &work);
    let denies = |(_, mode): &(Entry, Option<u32>)| mode.is_some_and(|mode| mode & 0o400 == 0);
    if superuser() && work.values().any(denies) {
        return Replay::PassedOver;
    }
    let script = expected(row, &places, &work);
    let before = library.then(|| listing(&places.top));
    let args: Vec<OsString> = items(at(row, "args"))
        .iter()
        .map(|arg| places.expand(utf8(arg)).into())
        .collect();
    let environ: Environ = members(at(row, "env"))
        .iter()
        .map(|(name, value)| {
            let name = name.to_str().expect("a variable's name is UTF-8");
            (name.into(), places.expand(utf8(value)).into())
        })
        .collect();
    let (exit, stdout, stderr) = if library {
        assert_eq!(*at(row, "cwd"), Value::Null, "{name} names a directory");
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let exit = command(&places.top, &args, &environ, &mut stdout, &mut stderr);
        (i32::from(exit), stdout, stderr)
    } else {
        let cwd = places.expand(utf8(at(row, "cwd")));
        launched(&places.top, &args, &environ, Path::new(&cwd))
    };
    let ran = Outcome {
        exit,
        stdout,
        stderr,
        work: listing(&places.work),
    };
    if let Some(text) = departure(&script, &ran) {
        return Replay::Differs(format!("{name}: {text}"));
    }
    if before.is_some_and(|before| before != listing(&places.top)) {
        return Replay::Differs(format!("{name}: the run changed its top"));
    }
    Replay::Held
}

/// `held` replays each row of `kind` at one seam and panics with every departure. The rows that ran
/// and the rows passed over for the superuser add up to the [`CENSUS`] count for that kind and seam.
fn held(kind: &str, library: bool) {
    let seam = if library { "library" } else { "command" };
    let pinned = CENSUS
        .iter()
        .find(|(name, _, _)| *name == kind)
        .map(|(_, library_rows, launched)| if library { *library_rows } else { *launched })
        .expect("the census names the kind");
    let (mut ran, mut passed, mut departures) = (0, 0, Vec::new());
    for row in rows().iter().map(members) {
        if utf8(at(row, "kind")) != kind || utf8(at(row, "seam")) != seam {
            continue;
        }
        match replayed(row) {
            Replay::Held => ran += 1,
            Replay::PassedOver => passed += 1,
            Replay::Differs(text) => departures.push(text),
        }
    }
    assert!(
        departures.is_empty(),
        "{} rows depart from the script:\n{}",
        departures.len(),
        departures.join("\n\n")
    );
    assert!(passed == 0 || superuser(), "{passed} rows were passed over");
    assert!(ran > 0, "no {seam} row of the kind {kind} ran");
    assert_eq!(ran + passed, pinned, "the {seam} rows of the kind {kind}");
}

#[test]
fn the_document_is_of_the_recorded_commit_and_holds_every_row() {
    assert_eq!(admitted(head(), rows()), Ok(()));
    let total: usize = CENSUS
        .iter()
        .map(|(_, library, launched)| library + launched)
        .sum();
    assert_eq!(rows().len(), total);
    match fs::read(checkout().join("scripts/judge-rc11.py")) {
        Ok(bytes) => assert_eq!(
            crate::red_green::tree::blob_id::<sha1::Sha1>(&bytes),
            SCRIPT,
            "the tree's script is another blob than the rows were recorded from"
        ),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => panic!("scripts/judge-rc11.py: {error}"),
    }
}

#[test]
fn a_missing_row_a_missing_output_and_another_provenance_are_refused() {
    let all = rows();
    assert!(admitted(head(), &all[1..]).is_err());
    assert!(admitted(head(), &[]).is_err());
    for member in ["exit", "stdout", "stderr", "after"] {
        let mut rows = all.to_vec();
        rows[0] = Value::Object(members(&all[0]).without(member));
        assert_eq!(
            admitted(head(), &rows),
            Err(format!(
                "{} lacks its {member}",
                utf8(at(members(&all[0]), "name"))
            ))
        );
    }
    for member in ["commit", "script"] {
        let mut recorded = members(at(members(&all[0]), "recorded")).clone();
        recorded.insert(member, Value::String("0".repeat(40).into()));
        let mut row = members(&all[0]).clone();
        row.insert("recorded", Value::Object(recorded));
        let mut rows = all.to_vec();
        rows[0] = Value::Object(row);
        assert!(admitted(head(), &rows).is_err(), "{member}");
    }
    let mut other = head().clone();
    other.insert("commit", Value::String("0".repeat(40).into()));
    assert!(admitted(&other, all).is_err());
    let mut scripts = members(at(head(), "scripts")).clone();
    scripts.insert(
        "scripts/judge-rc11.py",
        Value::String("0".repeat(40).into()),
    );
    let mut other = head().clone();
    other.insert("scripts", Value::Object(scripts));
    assert!(admitted(&other, all).is_err());
}

#[test]
fn each_stated_difference_stands_in_its_row_s_recorded_standard_error() {
    for difference in &DIFFERENCES {
        let stderr = utf8(at(row(difference.row), "stderr"));
        assert!(stderr.contains(difference.script), "{}", difference.row);
        assert!(!stderr.contains(difference.tool), "{}", difference.row);
        assert!(
            [1, 2, 3, 4, 8].contains(&difference.number),
            "{}",
            difference.row
        );
    }
}

#[test]
fn the_self_test_s_evidence_directories_replay() {
    held("judge", true);
}

#[test]
fn the_self_test_s_identity_starts_replay() {
    held("identity", true);
}

#[test]
fn the_self_test_s_relation_plants_replay() {
    held("relation", true);
}

#[test]
fn a_declaration_root_that_is_no_object_replays() {
    held("root", true);
}

#[test]
fn the_lane_s_evidence_replays() {
    held("lane", true);
}

#[test]
fn each_test_answering_against_its_declaration_replays() {
    held("control", true);
}

#[test]
fn the_declared_options_replay() {
    held("options", true);
}

#[test]
fn the_boundary_rows_replay() {
    held("boundary", true);
}

/// The command rows run on the checkout's declaration and litmus files, so the case first holds
/// those files to the digests the head recorded.
#[test]
fn the_command_rows_replay_through_the_launcher() {
    let top = checkout();
    let recorded = members(at(head(), "checkout"));
    for (path, digest) in recorded.iter() {
        let path = path.to_str().expect("a recorded file name is UTF-8");
        let bytes = fs::read(top.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
        assert_eq!(
            hexdigest(&bytes),
            utf8(digest),
            "{path} is another file than the command rows were recorded on; record the rows again \
             with the script's blob of the recorded commit"
        );
    }
    let litmus = fs::read_dir(top.join(super::LITMUS)).expect("the litmus directory lists");
    assert_eq!(
        litmus.count() + 1,
        recorded.len(),
        "the litmus directory's entries"
    );
    held("identity", false);
    held("command", false);
}

fn credited() -> &'static Object {
    rows()
        .iter()
        .map(members)
        .find(|row| utf8(at(row, "case")) == "test_matching_complete_results_credit_every_test")
        .expect("the document records the credited evidence")
}

#[test]
fn an_altered_verdict_fails_the_replay() {
    let stdout = utf8(at(credited(), "stdout"));
    let verdict = "\"verdict\": \"credited\"";
    assert_eq!(stdout.matches(verdict).count(), 1);
    let mut altered = credited().clone();
    let other = stdout.replace(verdict, "\"verdict\": \"outcome mismatch\"");
    altered.insert("stdout", Value::String(other.into()));
    match replayed(&altered) {
        Replay::Differs(text) => assert!(text.contains("standard output"), "{text}"),
        other => panic!("an altered verdict {other:?}"),
    }
    let mut altered = credited().clone();
    altered.insert("exit", at(row("boundary-widened-options"), "exit").clone());
    match replayed(&altered) {
        Replay::Differs(text) => assert!(text.contains("exit 0 where the script's is 2"), "{text}"),
        other => panic!("an altered exit status {other:?}"),
    }
}

#[test]
fn a_removed_refusal_fails_the_replay() {
    let refused = row("boundary-widened-options");
    assert!(utf8(at(refused, "stderr")).contains("widen or skip checks"));
    let mut altered = refused.clone();
    altered.insert("stderr", Value::String("".into()));
    match replayed(&altered) {
        Replay::Differs(text) => assert!(text.contains("standard error"), "{text}"),
        other => panic!("a removed refusal {other:?}"),
    }
    let mut altered = refused.clone();
    for member in ["exit", "stdout", "stderr", "after"] {
        altered.insert(member, at(credited(), member).clone());
    }
    match replayed(&altered) {
        Replay::Differs(text) => assert!(text.contains("exit 2 where the script's is 0"), "{text}"),
        other => panic!("a refusal replaced by a credit {other:?}"),
    }
}

#[test]
fn a_removed_written_file_fails_the_replay() {
    let mut altered = credited().clone();
    let after = members(at(credited(), "after")).without("evidence/receipt.json");
    assert_eq!(after.len() + 1, members(at(credited(), "after")).len());
    altered.insert("after", Value::Object(after));
    match replayed(&altered) {
        Replay::Differs(text) => assert!(text.contains("evidence/receipt.json"), "{text}"),
        other => panic!("a removed file {other:?}"),
    }
}

#[test]
fn a_path_with_a_space_is_plain() {
    assert_eq!(plain(Path::new("/scratch dir/top")), "/scratch dir/top");
    let quoted = std::panic::catch_unwind(|| plain(Path::new("/scratch'dir/top")).len());
    assert!(quoted.is_err(), "a quote is outside the alphabet");
}

/// A child that this process forks while it holds a file open for writing keeps that descriptor
/// until the child ends, and the kernel refuses the start of a file that is open for writing with
/// `ETXTBSY`. The case forks a child during the write of a placed file with an execute bit and
/// starts the file while the child lives. The start succeeds only where this process held no
/// descriptor for writing the file at the fork.
#[test]
fn a_placed_executable_starts_while_a_child_forked_during_its_write_lives() {
    let scratch = Scratch::new("rc11-replay-writer");
    let file = |text: &str, mode| (Entry::File(text.as_bytes().to_vec()), mode);
    let tree = Tree::from([
        (
            "bin/stand-in".to_owned(),
            file("#!/bin/sh\nexit 7\n", Some(0o755)),
        ),
        ("bin/unread".to_owned(), file("unread", Some(0o200))),
        ("text".to_owned(), file("text", None)),
    ]);
    let mut held = Vec::new();
    place_beside(&scratch.0, &tree, &mut || held.push(Holder::forked()));
    let stand_in = scratch.0.join("bin/stand-in");
    let started = Command::new(&stand_in).stdin(Stdio::null()).status();
    assert_eq!(
        held.len(),
        1,
        "the one file with an execute bit forks one child"
    );
    for holder in held {
        holder.released();
    }
    let started = started
        .map(|status| status.code())
        .map_err(|error| error.raw_os_error());
    assert_eq!(started, Ok(Some(7)), "ETXTBSY is error {}", libc::ETXTBSY);
    let mode = |name: &str| {
        let found = fs::symlink_metadata(scratch.0.join(name)).expect("the entry stands");
        assert!(found.is_file(), "{name}");
        found.permissions().mode() & 0o7777
    };
    assert_eq!(mode("bin/stand-in"), 0o755);
    assert_eq!(mode("bin/unread"), 0o200);
    assert_eq!(mode("text") & 0o111, 0);
    assert_eq!(
        fs::read(&stand_in).expect("the file reads"),
        b"#!/bin/sh\nexit 7\n"
    );
}
