//! `src/judge_tlc/replay_recorded.json` holds a corpus of invocations of `scripts/judge-tlc.py` at
//! [`BASE`] (blob [`BLOB`]): the calls of the script's `main` that its self-test made with the judge's
//! functions in place, the starters' invocations, and generated cases for the exits and refusals those
//! leave out. Each case holds the words, the tree under a scratch root the words name as `{root}`,
//! what the script printed and wrote there, and its exit status. [`replay`] runs each case through
//! the command that `scripts/tool.sh judge-tlc` executes, `<kestrike-tools> <top> judge-tlc <words>`
//! from the top, and compares standard output, standard error, the exit and every file written,
//! changed or removed.
//!
//! [`record`] and [`replay`] apply the same substitutions: `{root}` for the scratch root and `{top}`
//! for the top; `{sha256 <path>}` for the SHA-256 of each file whose bytes hold the root; and
//! `{sha256 top <path>}` for the digests of the files used only for their receipt digests
//! (`scripts/test-inventory.json`, `scripts/test-registry.json` and
//! `verification/obligations.json`). Both runs set `GIT_DIR` to a missing directory, so a judgment
//! without `--revision` records `null`, and clear environment variables whose names start with
//! `GITHUB_`.
//!
//! [`record`] regenerates the document from its stored cases. It exports `tla/`, `verification/` and
//! `scripts/` of [`BASE`] with `git --no-replace-objects archive`, checks the script's blob id, and
//! runs `python3 -B` on the exported script with `PYTHONDONTWRITEBYTECODE=1`. [`record`] trusts the
//! interpreter `python3` on the `PATH`, the Git object store and `tar`.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use kestrike_tools::json::{self, Object, Value};
use kestrike_tools::python::hexdigest;
use kestrike_tools::temp_dir::make_temp_dir;
use kestrike_tools::text::Text;

use super::fixture::{BINARY, checkout};
use crate::restart::bounded;
use crate::scratch_support::scratch_root;

const BASE: &str = "7592e8ab22ec6810fe3fce64e2ad1d23224842c1";
const BLOB: &str = "4a940ee07489e93260dc2eb86e57e3bb6dc0362b";
const SCRIPT: &str = "scripts/judge-tlc.py";
const DOCUMENT: &str = "src/judge_tlc/replay_recorded.json";
/// The receipt uses these files only for their SHA-256 digests.
const DIGESTED: [&str; 3] = [
    "scripts/test-inventory.json",
    "scripts/test-registry.json",
    "verification/obligations.json",
];
const WITHIN: Duration = Duration::from_secs(120);
/// `BUILD_WITHIN` bounds a launcher run that builds the tools binary first.
const BUILD_WITHIN: Duration = Duration::from_secs(1800);

#[derive(Clone, Debug, PartialEq)]
enum Entry {
    Dir(u32),
    File(u32, Arc<[u8]>),
    Link(Vec<u8>),
}

/// `Outcome` records the run's normalized exit status and streams and tracks each path under the
/// root that the run created, changed or removed, with its resulting `Entry` or `None` for a removal.
#[derive(Clone, Debug, PartialEq)]
struct Outcome {
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    written: BTreeMap<String, Option<Entry>>,
}

#[derive(Clone, Debug)]
struct Case {
    name: String,
    source: String,
    words: Vec<String>,
    tree: BTreeMap<String, Entry>,
    recorded: Option<Outcome>,
    difference: Option<Difference>,
}

/// `fields` names the case fields where the tool intentionally differs from the script; `reason`
/// explains why.
#[derive(Clone, Debug)]
struct Difference {
    fields: Vec<String>,
    reason: String,
}

fn bytes_of(value: &Value) -> Vec<u8> {
    match value {
        Value::String(text) => text.to_os().expect("a recorded text encodes").into_vec(),
        other => panic!("a text, not {other:?}"),
    }
}

fn text_of(bytes: &[u8]) -> Value {
    Value::String(Text::from_os(OsStr::from_bytes(bytes)))
}

fn member<'v>(object: &'v Object, key: &str) -> &'v Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the record holds {key}"))
}

/// `pieces` splits `bytes` after each line feed and ahead of each `{"case": `, and joins the pieces
/// into chunks that end ahead of each `{"case": `, where a piece's SHA-256 starts with a byte
/// divisible by 32, where a chunk reaches or exceeds 32 KiB at a piece boundary, or at the end of
/// `bytes`.
fn pieces(bytes: &[u8]) -> Vec<&[u8]> {
    const RESULT: &[u8] = b"{\"case\": ";
    let mut cuts = Vec::new();
    for at in 1..bytes.len() {
        if bytes[at - 1] == b'\n' || bytes[at..].starts_with(RESULT) {
            cuts.push(at);
        }
    }
    cuts.push(bytes.len());
    let (mut chunks, mut start, mut from) = (Vec::new(), 0, 0);
    for cut in cuts {
        let token = &bytes[from..cut];
        from = cut;
        let first = u8::from_str_radix(&hexdigest(token)[..2], 16).expect("hex");
        let result = bytes[cut..].starts_with(RESULT);
        if result || first.is_multiple_of(32) || cut - start >= 32 * 1024 || cut == bytes.len() {
            chunks.push(&bytes[start..cut]);
            start = cut;
        }
    }
    chunks
}

/// `chunks` maps chunk IDs to bytes; `files` maps file IDs to ordered lists of chunk IDs.
#[derive(Default)]
struct Chunks {
    chunks: BTreeMap<String, Vec<u8>>,
    files: BTreeMap<String, Value>,
}

impl Chunks {
    fn put(&mut self, bytes: &[u8]) -> Value {
        Value::Array(
            pieces(bytes)
                .into_iter()
                .map(|chunk| {
                    let id = hexdigest(chunk)[..16].to_owned();
                    self.chunks.insert(id.clone(), chunk.to_vec());
                    Value::String(Text::from(id.as_str()))
                })
                .collect(),
        )
    }

    fn put_file(&mut self, bytes: &[u8]) -> Value {
        let id = hexdigest(bytes)[..16].to_owned();
        if !self.files.contains_key(&id) {
            let ids = self.put(bytes);
            self.files.insert(id.clone(), ids);
        }
        Value::String(Text::from(id.as_str()))
    }

    /// `get` panics where `ids` is no list of texts or names a chunk the document lacks.
    fn get(&self, ids: &Value) -> Vec<u8> {
        let Value::Array(ids) = ids else {
            panic!("a list of chunk ids, not {ids:?}");
        };
        let mut bytes = Vec::new();
        for id in ids {
            let id = String::from_utf8(bytes_of(id)).expect("a chunk id is UTF-8");
            bytes.extend_from_slice(
                self.chunks
                    .get(&id)
                    .unwrap_or_else(|| panic!("the record holds the chunk {id}")),
            );
        }
        bytes
    }

    fn get_file(&self, id: &Value) -> Vec<u8> {
        let id = String::from_utf8(bytes_of(id)).expect("a file id is UTF-8");
        self.get(
            self.files
                .get(&id)
                .unwrap_or_else(|| panic!("the record holds the file {id}")),
        )
    }
}

fn int(value: &Value) -> u32 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("a small integer"),
        other => panic!("an integer, not {other:?}"),
    }
}

fn entry_of(value: &Value, chunks: &Chunks) -> Entry {
    let Value::Object(object) = value else {
        panic!("an entry object, not {value:?}");
    };
    match bytes_of(member(object, "kind")).as_slice() {
        b"dir" => Entry::Dir(int(member(object, "mode"))),
        b"file" => Entry::File(
            int(member(object, "mode")),
            chunks.get_file(member(object, "file")).into(),
        ),
        b"link" => Entry::Link(bytes_of(member(object, "target"))),
        other => panic!("an entry kind, not {other:?}"),
    }
}

fn entry_value(entry: &Entry, chunks: &mut Chunks) -> Value {
    let mut object = Object::new();
    let (kind, mode) = match entry {
        Entry::Dir(mode) => ("dir", Some(*mode)),
        Entry::File(mode, bytes) => {
            object.insert("file", chunks.put_file(bytes));
            ("file", Some(*mode))
        }
        Entry::Link(target) => {
            object.insert("target", text_of(target));
            ("link", None)
        }
    };
    object.insert("kind", Value::String(Text::from(kind)));
    if let Some(mode) = mode {
        object.insert("mode", Value::Integer(u64::from(mode).into()));
    }
    Value::Object(object)
}

#[derive(Clone, Copy)]
enum Program {
    Script,
    Tool,
    Launcher,
}

/// `walked` maps paths relative to `root` to entries. It classifies each entry with
/// `symlink_metadata`, reads file contents with `fs::read`, and records link targets with
/// `fs::read_link`.
fn walked(root: &Path) -> BTreeMap<String, Entry> {
    let mut found = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for item in fs::read_dir(&directory).expect("the directory lists") {
            let path = item.expect("the entry reads").path();
            let meta = fs::symlink_metadata(&path).expect("the entry stats");
            let name = path
                .strip_prefix(root)
                .expect("under the root")
                .to_str()
                .expect("a UTF-8 path")
                .to_owned();
            let mode = meta.mode() & 0o7777;
            let entry = if meta.file_type().is_symlink() {
                Entry::Link(
                    fs::read_link(&path)
                        .expect("the link reads")
                        .into_os_string()
                        .into_vec(),
                )
            } else if meta.is_dir() {
                pending.push(path.clone());
                Entry::Dir(mode)
            } else {
                Entry::File(mode, fs::read(&path).expect("the file reads").into())
            };
            found.insert(name, entry);
        }
    }
    found
}

fn replaced(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    if from.is_empty() {
        return bytes.to_vec();
    }
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at..].starts_with(from) {
            out.extend_from_slice(to);
            at += from.len();
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    out
}

/// `materialized` makes `tree` under `root` with `{root}` in file bytes and link targets read as the
/// root, in path order, so each directory precedes its children. `materialized` then sets file and
/// directory modes in reverse path order, so it sets each child's mode before its parent's.
fn materialized(tree: &BTreeMap<String, Entry>, root: &Path) {
    let actual = root.as_os_str().as_bytes();
    for (name, entry) in tree {
        let path = root.join(name);
        match entry {
            Entry::Dir(_) => DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .unwrap_or_else(|error| panic!("{name}: {error}")),
            Entry::File(_, bytes) => fs::write(&path, replaced(bytes, b"{root}", actual))
                .unwrap_or_else(|error| panic!("{name}: {error}")),
            Entry::Link(target) => symlink(
                OsStr::from_bytes(&replaced(target, b"{root}", actual)),
                &path,
            )
            .unwrap_or_else(|error| panic!("{name}: {error}")),
        }
    }
    for (name, entry) in tree.iter().rev() {
        if let Entry::Dir(mode) | Entry::File(mode, _) = entry {
            fs::set_permissions(root.join(name), fs::Permissions::from_mode(*mode))
                .unwrap_or_else(|error| panic!("{name}: {error}"));
        }
    }
}

fn removed(root: &Path) {
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let _ = fs::set_permissions(&directory, fs::Permissions::from_mode(0o700));
        for item in fs::read_dir(&directory).into_iter().flatten().flatten() {
            let path = item.path();
            if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
                pending.push(path);
            }
        }
    }
    fs::remove_dir_all(root).expect("the scratch root is removed");
}

/// `run` makes a scratch root, materializes `case`'s tree there, starts `program` from `top` with the
/// case's words, and returns the normalized outcome; it removes the root behind the run.
fn run(program: Program, top: &Path, case: &Case) -> Outcome {
    let root =
        make_temp_dir("judge-tlc-replay-", scratch_root()).expect("the scratch root is made");
    materialized(&case.tree, &root);
    let before = walked(&root);
    let actual = root.as_os_str().as_bytes().to_vec();
    let words: Vec<std::ffi::OsString> = case
        .words
        .iter()
        .map(|word| OsStr::from_bytes(&replaced(word.as_bytes(), b"{root}", &actual)).to_owned())
        .collect();
    let mut command = match program {
        Program::Script => {
            let mut command = Command::new("python3");
            command
                .arg("-B")
                .arg(top.join(SCRIPT))
                .env("PYTHONDONTWRITEBYTECODE", "1");
            command
        }
        Program::Tool => {
            let mut command = Command::new(BINARY);
            command.arg(top).arg("judge-tlc");
            command
        }
        Program::Launcher => {
            let mut command = Command::new("bash");
            command.arg(top.join("scripts/tool.sh")).arg("judge-tlc");
            command
        }
    };
    command
        .args(&words)
        .current_dir(top)
        .env("GIT_DIR", root.join(".no-git"));
    for (name, _) in std::env::vars_os() {
        if name.as_bytes().starts_with(b"GITHUB_") {
            command.env_remove(name);
        }
    }
    let output = bounded(
        command,
        if matches!(program, Program::Launcher) {
            BUILD_WITHIN
        } else {
            WITHIN
        },
    );
    let after = walked(&root);
    let mut swaps: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    for (name, entry) in before.iter().chain(after.iter()) {
        if let Entry::File(_, bytes) = entry
            && bytes
                .windows(actual.len())
                .any(|window| window == actual.as_slice())
        {
            swaps.push((
                hexdigest(bytes).into_bytes(),
                format!("{{sha256 {name}}}").into_bytes(),
            ));
        }
    }
    for name in DIGESTED {
        let bytes = fs::read(top.join(name)).expect("the top's file reads");
        swaps.push((
            hexdigest(&bytes).into_bytes(),
            format!("{{sha256 top {name}}}").into_bytes(),
        ));
    }
    swaps.push((actual.clone(), b"{root}".to_vec()));
    swaps.push((top.as_os_str().as_bytes().to_vec(), b"{top}".to_vec()));
    let normal = |bytes: &[u8]| {
        swaps.iter().fold(bytes.to_vec(), |bytes, (from, to)| {
            replaced(&bytes, from, to)
        })
    };
    let mut written = BTreeMap::new();
    for (name, entry) in &after {
        if before.get(name) != Some(entry) {
            let entry = match entry {
                Entry::File(mode, bytes) => Entry::File(*mode, normal(bytes).into()),
                Entry::Link(target) => Entry::Link(normal(target)),
                Entry::Dir(mode) => Entry::Dir(*mode),
            };
            written.insert(name.clone(), Some(entry));
        }
    }
    for name in before.keys().filter(|name| !after.contains_key(*name)) {
        written.insert(name.clone(), None);
    }
    removed(&root);
    Outcome {
        code: output.status.code(),
        stdout: normal(&output.stdout),
        stderr: normal(&output.stderr),
        written,
    }
}

fn texts(items: &[String]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String(Text::from(item.as_str())))
            .collect(),
    )
}

fn case_value(case: &Case, reference: &BTreeMap<String, Entry>, chunks: &mut Chunks) -> Value {
    let mut object = Object::new();
    object.insert("name", Value::String(Text::from(case.name.as_str())));
    object.insert("source", Value::String(Text::from(case.source.as_str())));
    object.insert("words", texts(&case.words));
    let mut set = Object::new();
    for (name, entry) in &case.tree {
        if reference.get(name) != Some(entry) {
            set.insert(name.as_str(), entry_value(entry, chunks));
        }
    }
    let unset: Vec<String> = reference
        .keys()
        .filter(|name| !case.tree.contains_key(*name))
        .cloned()
        .collect();
    let mut tree = Object::new();
    tree.insert("set", Value::Object(set));
    tree.insert("unset", texts(&unset));
    object.insert("tree", Value::Object(tree));
    let outcome = case.recorded.as_ref().expect("the case is recorded");
    object.insert(
        "code",
        outcome.code.map_or(Value::Null, |code| {
            Value::Integer(u64::try_from(code).expect("an exit status").into())
        }),
    );
    object.insert("stdout", chunks.put(&outcome.stdout));
    object.insert("stderr", chunks.put(&outcome.stderr));
    let mut written = Object::new();
    for (name, entry) in &outcome.written {
        let value = entry
            .as_ref()
            .map_or(Value::Null, |entry| entry_value(entry, chunks));
        written.insert(name.as_str(), value);
    }
    object.insert("written", Value::Object(written));
    object.insert(
        "difference",
        case.difference.as_ref().map_or(Value::Null, |difference| {
            let mut stated = Object::new();
            stated.insert("fields", texts(&difference.fields));
            stated.insert(
                "reason",
                Value::String(Text::from(difference.reason.as_str())),
            );
            Value::Object(stated)
        }),
    );
    Value::Object(object)
}

fn text_list(value: &Value) -> Result<Vec<String>, String> {
    let Value::Array(items) = value else {
        return Err(format!("a list of texts, not {value:?}"));
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => Ok(text.to_string()),
            other => Err(format!("a text, not {other:?}")),
        })
        .collect()
}

/// `case_of` starts the case tree from `reference`. It removes `unset` paths before applying `set`,
/// so `set` wins on overlap. It requires the `words`, `code`, `stdout`, `stderr`, and `written`
/// fields.
fn case_of(
    value: &Value,
    reference: &BTreeMap<String, Entry>,
    chunks: &Chunks,
) -> Result<Case, String> {
    let Value::Object(object) = value else {
        return Err(format!("a case object, not {value:?}"));
    };
    let field = |key: &str| object.get(key).ok_or_else(|| format!("a case lacks {key}"));
    let name = String::from_utf8(bytes_of(field("name")?)).map_err(|error| error.to_string())?;
    let Value::Object(delta) = field("tree")? else {
        return Err(format!("{name}: the tree is no object"));
    };
    let Some(Value::Object(set)) = delta.get("set") else {
        return Err(format!("{name}: the tree lacks set"));
    };
    let mut tree = reference.clone();
    for path in text_list(delta.get("unset").ok_or("the tree lacks unset")?)? {
        tree.remove(&path);
    }
    for (path, entry) in set.iter() {
        tree.insert(path.to_string(), entry_of(entry, chunks));
    }
    let Value::Object(written) = field("written")? else {
        return Err(format!("{name}: the written files are no object"));
    };
    let code = match field("code")? {
        Value::Null => None,
        other => Some(i32::try_from(int(other)).map_err(|error| error.to_string())?),
    };
    let difference = match field("difference")? {
        Value::Null => None,
        Value::Object(stated) => Some(Difference {
            fields: text_list(stated.get("fields").ok_or("a difference lacks fields")?)?,
            reason: String::from_utf8(bytes_of(member(stated, "reason")))
                .map_err(|e| e.to_string())?,
        }),
        other => return Err(format!("{name}: a difference, not {other:?}")),
    };
    Ok(Case {
        source: String::from_utf8(bytes_of(field("source")?)).map_err(|e| e.to_string())?,
        words: text_list(field("words")?)?,
        tree,
        recorded: Some(Outcome {
            code,
            stdout: chunks.get(field("stdout")?),
            stderr: chunks.get(field("stderr")?),
            written: written
                .iter()
                .map(|(path, entry)| {
                    let entry = (!matches!(entry, Value::Null)).then(|| entry_of(entry, chunks));
                    (path.to_string(), entry)
                })
                .collect(),
        }),
        difference,
        name,
    })
}

struct Document {
    recorded: Object,
    cases: Vec<Case>,
    commands: Vec<Case>,
}

/// `admitted` reads a document and refuses one whose provenance names another commit or blob, whose
/// count differs from its cases, that holds no case, that repeats a name, or whose case lacks a field
/// or a chunk.
fn admitted(document: &Value) -> Result<Document, String> {
    let Value::Object(document) = document else {
        return Err("the document is no object".to_owned());
    };
    let part = |key: &str| {
        document
            .get(key)
            .ok_or_else(|| format!("the document lacks {key}"))
    };
    let Value::Object(recorded) = part("recorded")? else {
        return Err("recorded is no object".to_owned());
    };
    for (key, wanted) in [("commit", BASE), ("blob", BLOB), ("script", SCRIPT)] {
        let held = recorded.get(key).map(bytes_of).unwrap_or_default();
        if held != wanted.as_bytes() {
            return Err(format!(
                "recorded {key} is {:?}, not {wanted}",
                String::from_utf8_lossy(&held)
            ));
        }
    }
    let Value::Object(stored) = part("chunks")? else {
        return Err("chunks is no object".to_owned());
    };
    let Value::Object(files) = part("files")? else {
        return Err("files is no object".to_owned());
    };
    let chunks = Chunks {
        chunks: stored
            .iter()
            .map(|(id, text)| (id.to_string(), bytes_of(text)))
            .collect(),
        files: files
            .iter()
            .map(|(id, ids)| (id.to_string(), ids.clone()))
            .collect(),
    };
    let Value::Object(held) = part("reference")? else {
        return Err("reference is no object".to_owned());
    };
    let reference: BTreeMap<String, Entry> = held
        .iter()
        .map(|(path, entry)| (path.to_string(), entry_of(entry, &chunks)))
        .collect();
    let list = |key: &str| -> Result<Vec<Case>, String> {
        let Value::Array(items) = part(key)? else {
            return Err(format!("{key} is no list"));
        };
        items
            .iter()
            .map(|item| case_of(item, &reference, &chunks))
            .collect()
    };
    let (cases, commands) = (list("cases")?, list("commands")?);
    for (key, held) in [("count", cases.len()), ("commands_count", commands.len())] {
        if recorded.get(key).map(int) != Some(u32::try_from(held).expect("a count")) {
            return Err(format!("recorded {key} differs from the {held} rows"));
        }
        if held == 0 {
            return Err(format!("the document holds no row for {key}"));
        }
    }
    let mut names = std::collections::BTreeSet::new();
    if let Some(case) = cases
        .iter()
        .chain(&commands)
        .find(|case| !names.insert(case.name.clone()))
    {
        return Err(format!("the name {} repeats", case.name));
    }
    Ok(Document {
        recorded: recorded.clone(),
        cases,
        commands,
    })
}

fn document_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(DOCUMENT)
}

fn parsed_document() -> Value {
    let text = fs::read_to_string(document_path()).expect("the document reads");
    json::parse(&text).expect("the document is JSON")
}

/// `Shared` pairs the document's parsed value with what [`admitted`] gives for that value.
struct Shared {
    parsed: Value,
    admitted: Result<Document, String>,
}

/// `shared` reads, parses and admits the document once for the test process. Each replay case borrows
/// the one value, so the cases share one copy of the parsed document and of each recorded file's bytes.
fn shared() -> &'static Shared {
    static READ: OnceLock<Shared> = OnceLock::new();
    READ.get_or_init(|| {
        let parsed = parsed_document();
        let admitted = admitted(&parsed);
        Shared { parsed, admitted }
    })
}

/// `shared_document` panics with the refusal where [`admitted`] refuses the document.
fn shared_document() -> &'static Document {
    shared()
        .admitted
        .as_ref()
        .expect("the document is admitted")
}

/// `written_document` lays the document out one member per line: `recorded`, each case, each
/// command and each chunk.
fn written_document(recorded: &Object, cases: &[Case], commands: &[Case]) -> String {
    let mut chunks = Chunks::default();
    let mut out = format!(
        "{{\n\"recorded\": {},\n",
        json::line(&Value::Object(recorded.clone()))
    );
    let reference = cases
        .first()
        .map(|case| case.tree.clone())
        .unwrap_or_default();
    let mut held = Object::new();
    for (name, entry) in &reference {
        held.insert(name.as_str(), entry_value(entry, &mut chunks));
    }
    out.push_str(&format!(
        "\"reference\": {},\n",
        json::line(&Value::Object(held))
    ));
    for (key, rows) in [("cases", cases), ("commands", commands)] {
        let lines: Vec<String> = rows
            .iter()
            .map(|case| json::line(&case_value(case, &reference, &mut chunks)))
            .collect();
        out.push_str(&format!("\"{key}\": [\n{}\n],\n", lines.join(",\n")));
    }
    let lines: Vec<String> = chunks
        .files
        .iter()
        .map(|(id, ids)| format!("\"{id}\": {}", json::line(ids)))
        .collect();
    out.push_str(&format!("\"files\": {{\n{}\n}},\n", lines.join(",\n")));
    let lines: Vec<String> = chunks
        .chunks
        .iter()
        .map(|(id, bytes)| format!("\"{id}\": {}", json::line(&text_of(bytes))))
        .collect();
    out.push_str(&format!("\"chunks\": {{\n{}\n}}\n}}\n", lines.join(",\n")));
    out
}

/// `corpus` reads the cases of a corpus file: a list `cases` of objects with `name`, `source`, `words`
/// and `tree`. Each file entry names a member of `blobs`. Each blob object supplies bytes through its
/// `text` field or, when `text` is absent, through its `hex` field.
fn corpus(path: &Path) -> Vec<Case> {
    let Value::Object(corpus) = json::parse(&fs::read_to_string(path).expect("the corpus reads"))
        .expect("the corpus is JSON")
    else {
        panic!("the corpus is an object");
    };
    let Value::Object(blobs) = member(&corpus, "blobs") else {
        panic!("blobs is an object");
    };
    let blob = |id: &Value| -> Vec<u8> {
        let Value::Object(held) = member(blobs, &String::from_utf8(bytes_of(id)).expect("an id"))
        else {
            panic!("a blob is an object");
        };
        match (held.get("text"), held.get("hex")) {
            (Some(text), _) => bytes_of(text),
            (None, Some(hex)) => {
                let hex = bytes_of(hex);
                (0..hex.len() / 2)
                    .map(|at| {
                        let pair = std::str::from_utf8(&hex[2 * at..2 * at + 2]).expect("hex");
                        u8::from_str_radix(pair, 16).expect("hex")
                    })
                    .collect()
            }
            _ => panic!("a blob holds text or hex"),
        }
    };
    let Value::Array(cases) = member(&corpus, "cases") else {
        panic!("cases is a list");
    };
    cases
        .iter()
        .map(|case| {
            let Value::Object(case) = case else {
                panic!("a case is an object");
            };
            let Value::Array(entries) = member(case, "tree") else {
                panic!("a tree is a list");
            };
            let tree = entries
                .iter()
                .filter_map(|entry| {
                    let Value::Object(entry) = entry else {
                        panic!("an entry is an object");
                    };
                    let path = String::from_utf8(bytes_of(member(entry, "path"))).expect("a path");
                    let made = match bytes_of(member(entry, "kind")).as_slice() {
                        b"dir" => Entry::Dir(int(member(entry, "mode"))),
                        b"file" => Entry::File(
                            int(member(entry, "mode")),
                            blob(member(entry, "blob")).into(),
                        ),
                        b"link" => Entry::Link(bytes_of(member(entry, "target"))),
                        _ => return None,
                    };
                    Some((path, made))
                })
                .collect();
            Case {
                name: String::from_utf8(bytes_of(member(case, "name"))).expect("a name"),
                source: String::from_utf8(bytes_of(member(case, "source"))).expect("a source"),
                words: text_list(member(case, "words")).expect("the words"),
                tree,
                recorded: None,
                difference: None,
            }
        })
        .collect()
}

/// `exported` writes `tla/`, `verification/` and `scripts/` of [`BASE`] under a new scratch top. It
/// panics before creating the scratch directory if `BASE:SCRIPT` resolves to a blob ID other than
/// [`BLOB`].
fn exported() -> PathBuf {
    let top = &checkout().top;
    let git = |words: &[&str]| {
        let output = bounded(
            {
                let mut command = Command::new("git");
                command
                    .arg("--no-replace-objects")
                    .arg("-C")
                    .arg(top)
                    .args(words);
                command
            },
            WITHIN,
        );
        assert!(
            output.status.success(),
            "git {words:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let blob = git(&["rev-parse", &format!("{BASE}:{SCRIPT}")]);
    assert_eq!(
        String::from_utf8_lossy(&blob).trim(),
        BLOB,
        "the script's blob at the base"
    );
    let scratch = make_temp_dir("judge-tlc-base-", scratch_root()).expect("the scratch is made");
    let archive = scratch.join("base.tar");
    let archive_word = archive.to_str().expect("a UTF-8 path").to_owned();
    git(&[
        "archive",
        "-o",
        &archive_word,
        BASE,
        "tla",
        "verification",
        "scripts",
    ]);
    let exported = scratch.join("top");
    DirBuilder::new()
        .mode(0o700)
        .create(&exported)
        .expect("the top is made");
    let mut tar = Command::new("tar");
    tar.arg("-xf").arg(&archive).arg("-C").arg(&exported);
    assert!(
        bounded(tar, WITHIN).status.success(),
        "tar extracts the base"
    );
    exported
}

/// The corpus cases the launcher replay copies: a passing and a refusing run of each word that
/// `scripts/tool.sh judge-tlc` serves for the lane and the script served on its command line.
const COMMANDS: [&str; 6] = [
    "lane: identity with the pinned JDK's java and the jar",
    "generated: identity with a jar that is no zip",
    "lane: judge --profile pr with no --revision, as the lane starts it",
    "generated: judge on an empty evidence directory",
    "JudgeTlc.test_pins_prints_the_committed_entry_of_each_case_of_the_run#0",
    "JudgeTlc.test_pins_prints_no_entry_for_a_run_the_judge_refuses#0",
];

/// `compared` names each of the exit, standard output, standard error and the written files where
/// `got` differs from the case's record, leaving out the fields the case's stated difference names;
/// `None` where none differs.
fn compared(case: &Case, got: &Outcome) -> Option<String> {
    let held = case.recorded.as_ref().expect("the case is recorded");
    let stated: &[String] = case
        .difference
        .as_ref()
        .map_or(&[], |difference| &difference.fields);
    let mut differing = Vec::new();
    let shown = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    if held.code != got.code && !stated.iter().any(|field| field == "code") {
        differing.push(format!("exit {:?}, recorded {:?}", got.code, held.code));
    }
    for (field, recorded, ran) in [
        ("stdout", &held.stdout, &got.stdout),
        ("stderr", &held.stderr, &got.stderr),
    ] {
        if recorded != ran && !stated.iter().any(|name| name == field) {
            differing.push(format!(
                "{field} {:?}, recorded {:?}",
                shown(ran),
                shown(recorded)
            ));
        }
    }
    if held.written != got.written && !stated.iter().any(|field| field == "written") {
        let names: Vec<&String> = held
            .written
            .keys()
            .chain(got.written.keys())
            .filter(|name| held.written.get(*name) != got.written.get(*name))
            .collect();
        differing.push(format!("written files differ at {names:?}"));
    }
    (!differing.is_empty()).then(|| format!("{}: {}", case.name, differing.join("; ")))
}

fn python_release() -> String {
    let mut command = Command::new("python3");
    command.arg("--version");
    let output = bounded(command, WITHIN);
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

/// `record` runs the exported script on each case and writes the document. It reads the cases from
/// the corpus file `JUDGE_TLC_REPLAY_CORPUS` names, else from the document; each case keeps the
/// stated difference the document holds under its name. When `JUDGE_TLC_REPLAY_CORPUS` is set, the
/// launcher cases copy the corpus's cases [`COMMANDS`] names.
#[test]
#[ignore = "records src/judge_tlc/replay_recorded.json from the script at BASE"]
fn record() {
    let held = fs::metadata(document_path())
        .is_ok()
        .then(|| admitted(&parsed_document()).expect("the held document is admitted"));
    let stated: BTreeMap<String, Difference> = held
        .iter()
        .flat_map(|document| document.cases.iter().chain(&document.commands))
        .filter_map(|case| Some((case.name.clone(), case.difference.clone()?)))
        .collect();
    let (mut cases, mut commands) = match std::env::var_os("JUDGE_TLC_REPLAY_CORPUS") {
        Some(path) => {
            let cases = corpus(Path::new(&path));
            let commands = COMMANDS
                .iter()
                .map(|name| {
                    let mut case = cases
                        .iter()
                        .find(|case| case.name == *name)
                        .unwrap_or_else(|| panic!("the corpus holds {name}"))
                        .clone();
                    case.name = format!("command: {}", case.name);
                    case
                })
                .collect();
            (cases, commands)
        }
        None => {
            let document = held.expect("a document or a corpus");
            (document.cases, document.commands)
        }
    };
    let top = exported();
    for case in cases.iter_mut().chain(commands.iter_mut()) {
        case.recorded = Some(run(Program::Script, &top, case));
        case.difference = stated.get(&case.name).cloned();
    }
    removed(top.parent().expect("the export's scratch"));
    let mut recorded = Object::new();
    let text = |words: &str| Value::String(Text::from(words));
    recorded.insert("commit", text(BASE));
    recorded.insert("blob", text(BLOB));
    recorded.insert("script", text(SCRIPT));
    let mut blobs = Object::new();
    blobs.insert(SCRIPT, text(BLOB));
    recorded.insert("blobs", Value::Object(blobs));
    recorded.insert("python", text(&python_release()));
    recorded.insert(
        "command",
        text("cargo test -p kestrike-tools --test tools -- judge_tlc::replay::record --ignored --exact, with JUDGE_TLC_REPLAY_CORPUS naming a corpus file to record one"),
    );
    recorded.insert("count", Value::Integer(cases.len().into()));
    recorded.insert("commands_count", Value::Integer(commands.len().into()));
    let mut sources = Object::new();
    for source in ["self-test", "starter", "generated"] {
        let count = cases.iter().filter(|case| case.source == source).count();
        sources.insert(source, Value::Integer(count.into()));
    }
    recorded.insert("sources", Value::Object(sources));
    fs::write(
        document_path(),
        written_document(&recorded, &cases, &commands),
    )
    .expect("the document is written");
}

/// Translate the frozen runner's command and source pins while retaining the recorded verdicts.
fn native_runner(case: &Case, runner: &str, sources: &[(String, String)]) -> Case {
    const SCRIPT_DIGEST: &[u8] =
        b"b41841928e2e371ae679c3b9077cfcf5585c085513b2b4fb1f85569e7aa8c017";
    let mut case = case.clone();
    let identity = |bytes: &[u8]| {
        let bytes = replaced(bytes, b"\"check.py\":", b"\"tla_check\":");
        replaced(&bytes, SCRIPT_DIGEST, runner.as_bytes())
    };
    if let Some(Entry::File(_, bytes)) = case.tree.get_mut("evidence/tlc.argv") {
        let legacy = b"/usr/bin/python3\ntla/check.py\n";
        if let Some(args) = bytes.strip_prefix(legacy) {
            *bytes = [b"/usr/bin/bash\nscripts/tool.sh\ntla-check\n", args]
                .concat()
                .into();
        }
    }
    let identity_pin =
        if let Some(Entry::File(_, bytes)) = case.tree.get_mut("evidence/identity.json") {
            *bytes = identity(bytes).into();
            if bytes
                .windows(b"{root}".len())
                .any(|piece| piece == b"{root}")
            {
                Some("{sha256 evidence/identity.json}".to_owned())
            } else {
                Some(hexdigest(bytes))
            }
        } else {
            None
        };
    let command_words = |bytes: &[u8]| {
        let bytes = replaced(
            bytes,
            b"'/usr/bin/python3', 'tla/check.py'",
            b"'/usr/bin/bash', 'scripts/tool.sh', 'tla-check'",
        );
        replaced(
            &bytes,
            b"not python3 tla/check.py --jar",
            b"not bash scripts/tool.sh tla-check --jar",
        )
    };
    let outcome = case.recorded.as_mut().expect("the outcome is recorded");
    outcome.stdout = command_words(&outcome.stdout);
    outcome.stderr = command_words(&outcome.stderr);
    for (path, entry) in &mut outcome.written {
        let Some(Entry::File(_, bytes)) = entry else {
            continue;
        };
        if path.ends_with("/identity.json") {
            *bytes = identity(bytes).into();
        } else if path.ends_with("/pins.txt") && case.words[0] == "identity" {
            let pins = replaced(
                bytes,
                b"- tla/check.py sha256 ",
                b"- crates/kestrike-tools/src/tla_check sha256 ",
            );
            *bytes = replaced(&pins, SCRIPT_DIGEST, runner.as_bytes()).into();
        } else if path.ends_with("/report.json") {
            *bytes = command_words(bytes).into();
        } else if path.ends_with("/receipt.json") {
            let translated = command_words(bytes);
            let Value::Object(mut receipt) =
                json::parse(std::str::from_utf8(&translated).expect("the receipt is UTF-8"))
                    .expect("the recorded receipt is JSON")
            else {
                panic!("the receipt is an object")
            };
            let Some(Value::Object(inputs)) = receipt.get_mut("inputs") else {
                panic!("the receipt has inputs")
            };
            if inputs.remove("tla/check.py").is_some() {
                for (path, digest) in sources {
                    inputs.insert(path.as_str(), Value::String(digest.as_str().into()));
                }
            }
            if inputs.get("identity.json").is_some() {
                let digest = identity_pin
                    .as_deref()
                    .expect("the receipt binds an identity");
                inputs.insert("identity.json", Value::String(digest.into()));
            }
            *bytes = (json::indented_by_nonfinite(&Value::Object(receipt), 2) + "\n")
                .into_bytes()
                .into();
        }
    }
    case
}

fn runner_sources(top: &Path) -> Vec<(String, String)> {
    kestrike_tools::judges::files("tla_check")
        .expect("the runner has sources")
        .iter()
        .map(|path| {
            let path = format!("crates/kestrike-tools/{path}");
            let digest = hexdigest(&fs::read(top.join(&path)).expect("the source reads"));
            (path, digest)
        })
        .collect()
}

fn replayed(program: Program, cases: &[Case]) -> (Vec<String>, usize) {
    let top = &checkout().top;
    let runner = kestrike_tools::judges::digest("tla_check").expect("the runner is enrolled");
    let sources = runner_sources(top);
    let mut differing = Vec::new();
    for case in cases {
        let case = native_runner(case, runner, &sources);
        if let Some(line) = compared(&case, &run(program, top, &case)) {
            differing.push(line);
        }
    }
    (differing, cases.len())
}

#[test]
fn the_tool_gives_each_recorded_case_the_script_s_streams_exit_and_files() {
    let document = shared_document();
    let Value::Object(sources) = member(&document.recorded, "sources") else {
        panic!("the record counts its sources");
    };
    let counted: u32 = sources.iter().map(|(_, count)| int(count)).sum();
    assert_eq!(usize::try_from(counted).ok(), Some(document.cases.len()));
    let (differing, ran) = replayed(Program::Tool, &document.cases);
    assert!(ran > 0, "the replay runs no case");
    assert!(
        differing.is_empty(),
        "{} of {ran} differ:\n{}",
        differing.len(),
        differing.join("\n")
    );
}

#[test]
fn the_launcher_gives_each_recorded_command_the_script_s_streams_exit_and_files() {
    let document = shared_document();
    let (differing, ran) = replayed(Program::Launcher, &document.commands);
    assert!(ran > 0, "the replay runs no command");
    assert!(
        differing.is_empty(),
        "{} of {ran} differ:\n{}",
        differing.len(),
        differing.join("\n")
    );
}

#[test]
fn a_changed_verdict_or_a_removed_refusal_fails_the_replay() {
    let document = shared_document();
    let top = &checkout().top;
    let code = |case: &&Case| case.recorded.as_ref().and_then(|outcome| outcome.code);
    let credited = document
        .cases
        .iter()
        .find(|case| code(case) == Some(0) && case.difference.is_none())
        .expect("a credited case");
    let refusing = document
        .cases
        .iter()
        .find(|case| code(case) == Some(1) && case.difference.is_none())
        .expect("a refusing case");
    let runner = kestrike_tools::judges::digest("tla_check").expect("the runner is enrolled");
    let sources = runner_sources(top);
    for case in [credited, refusing] {
        let mut changed = native_runner(case, runner, &sources);
        let got = run(Program::Tool, top, &changed);
        assert_eq!(compared(&changed, &got), None, "{}", case.name);
        let outcome = changed.recorded.as_mut().expect("recorded");
        if outcome.code == Some(0) {
            outcome.code = Some(1);
        } else {
            outcome.stderr.clear();
        }
        assert!(compared(&changed, &got).is_some(), "{}", case.name);
    }
}

#[test]
fn the_document_is_refused_without_a_row_an_output_its_provenance_or_a_case() {
    let document = &shared().parsed;
    assert!(admitted(document).is_ok());
    let edited = |edit: &dyn Fn(&mut Object)| {
        let mut copy = document.clone();
        let Value::Object(object) = &mut copy else {
            panic!("the document is an object");
        };
        edit(object);
        admitted(&copy).err()
    };
    let cases = |object: &mut Object| -> Vec<Value> {
        match object.get("cases") {
            Some(Value::Array(items)) => items.clone(),
            _ => panic!("the cases are a list"),
        }
    };
    type Edit<'a> = &'a dyn Fn(&mut Object);
    let rows: [(&str, Edit<'_>, &str); 5] = [
        (
            "a missing row",
            &|object| {
                let mut items = cases(object);
                items.pop();
                object.insert("cases", Value::Array(items));
            },
            "recorded count differs",
        ),
        (
            "a missing output",
            &|object| {
                let mut items = cases(object);
                if let Some(Value::Object(case)) = items.first_mut() {
                    case.remove("stdout");
                }
                object.insert("cases", Value::Array(items));
            },
            "a case lacks stdout",
        ),
        (
            "another blob",
            &|object| {
                if let Some(Value::Object(recorded)) = object.get_mut("recorded") {
                    recorded.insert("blob", Value::String(Text::from(BASE)));
                }
            },
            "recorded blob",
        ),
        (
            "another commit",
            &|object| {
                if let Some(Value::Object(recorded)) = object.get_mut("recorded") {
                    recorded.insert("commit", Value::String(Text::from(BLOB)));
                }
            },
            "recorded commit",
        ),
        (
            "no case",
            &|object| {
                object.insert("cases", Value::Array(Vec::new()));
                if let Some(Value::Object(recorded)) = object.get_mut("recorded") {
                    recorded.insert("count", Value::Integer(0u64.into()));
                }
            },
            "no row",
        ),
    ];
    for (label, edit, words) in rows {
        let refusal = edited(edit).unwrap_or_else(|| panic!("{label} is refused"));
        assert!(refusal.contains(words), "{label}: {refusal}");
    }
}
