//! This module replays `replay_recorded.json` against the tool `judge-kani`.
//!
//! Each row records one Python judge invocation: its arguments, the entries that changed under
//! the case's directory (`base/`) and the checkout (`top/`) since the previous row in the same
//! case, the exit status, both streams and each entry the invocation changed.
//! [`replayed`] runs a case's rows in order in one scratch directory whose checkout holds the
//! head's `top` as one commit. For each row it applies the changes, runs the tool, and compares
//! the exit status, both streams and every entry that differs from the state ahead of the run. A
//! row of seam `library` runs [`command`] with the row's recorded clock readings. A row of seam
//! `command` starts `bash scripts/tool.sh judge-kani` in the case's checkout, whose
//! `scripts/tool.sh` [`Case::with_launcher`] wrote: it starts [`BUILT`], the binary that the
//! launcher of the crate's checkout built, with the case's checkout as its top.
//!
//! [`Places::expanded`] gives the marks `{base}`, `{top}`, `{revision}` and `{sha256 bN}` their
//! values in the scratch directory, and [`fits`] matches the clock marks of a `command` row.
//! [`stated`] turns a row's recorded result into the tool's side of each stated difference.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::OsString;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use crate::json::{self, Object, Value};
use crate::kani::EXPECTED;
use crate::kani::built::{LISTED, is_batch_record};
use crate::kani::command::command;
use crate::kani::judge::judge_sources;
use crate::kani::run::Clock;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::restart::{Holder, bounded, install_beside, passes_under, rerun, started_again};
use crate::stand_in::{assert_written, install};
use crate::tools::judge_kani::NAME;

const COMMIT: &str = "db18ff4326c17afd40a04306a15c3aaf24d5a175";
const SCRIPT: &str = "646590eec03f521ef7f496dc1bf937ece955fc7b";
/// `KIT_HOME` supplies the value of the mark `{kit}`.
const KIT_HOME: &str = "/home";

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("replay_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

type Checked<T> = Result<T, String>;

fn member<'a>(object: &'a Object, key: &str) -> Checked<&'a Value> {
    object
        .get(key)
        .ok_or_else(|| format!("the recorded object holds no {key}"))
}

fn object(value: &Value) -> Checked<&Object> {
    match value {
        Value::Object(members) => Ok(members),
        other => Err(format!("an object, not {other:?}")),
    }
}

fn text(value: &Value) -> Checked<&str> {
    match value {
        Value::String(text) => text
            .to_str()
            .ok_or_else(|| "a recorded text is UTF-8".to_owned()),
        other => Err(format!("a text, not {other:?}")),
    }
}

fn list(value: &Value) -> Checked<&[Value]> {
    match value {
        Value::Array(items) => Ok(items),
        other => Err(format!("a list, not {other:?}")),
    }
}

fn count(value: &Value) -> Checked<u32> {
    match value {
        Value::Integer(integer) => integer
            .to_string()
            .parse()
            .map_err(|error| format!("a count: {error}")),
        other => Err(format!("an integer, not {other:?}")),
    }
}

fn head() -> &'static Object {
    object(member(&RECORDED, "recorded").expect("the document has a head"))
        .expect("the head is an object")
}

fn rows() -> Vec<&'static Object> {
    list(member(&RECORDED, "rows").expect("the document has rows"))
        .expect("the rows are a list")
        .iter()
        .map(|row| object(row).expect("a row is an object"))
        .collect()
}

enum Content {
    Text(String),
    Latin1(String),
    Nested(usize),
}

/// `cut` rebuilds a text from `reference` and its recorded cuts: each cut removes `length`
/// characters of `reference` at the character offset `at` and puts its text there.
fn cut(reference: &str, cuts: &[Value]) -> Checked<String> {
    let characters: Vec<char> = reference.chars().collect();
    let (mut out, mut from) = (String::new(), 0usize);
    for one in cuts {
        let [at, length, put] = list(one)? else {
            return Err("a cut holds an offset, a length and a text".to_owned());
        };
        let (at, length) = (count(at)? as usize, count(length)? as usize);
        if at < from || at + length > characters.len() {
            return Err(format!("the cut at {at} lies outside its reference"));
        }
        out.extend(&characters[from..at]);
        out.push_str(text(put)?);
        from = at + length;
    }
    out.extend(&characters[from..]);
    Ok(out)
}

/// `LIBRARY` identifies the `--lib` transformation applied by [`library_form`].
const LIBRARY: u8 = 16;

const ARGUMENT_HEAD: &str = "cargo\nkani\n-p\nkestrike\n";
const SPOKEN: &str = "kani -p kestrike --exact";
const LISTED_HEAD: &str = "['cargo', 'kani', '-p', 'kestrike', ";

fn library_form(recorded: &str) -> Option<String> {
    let mut text = recorded.to_owned();
    if text.starts_with(ARGUMENT_HEAD) {
        text.insert_str(ARGUMENT_HEAD.len(), "--lib\n");
    }
    let text = text
        .replace(SPOKEN, "kani -p kestrike --lib --exact")
        .replace(LISTED_HEAD, "['cargo', 'kani', '-p', 'kestrike', '--lib', ");
    (text != recorded).then_some(text)
}

const KEYED: u8 = 17;

const ROOT_KEY: &str = "{\"standard-harnesses\": {\"crates/kestrike/src/lib.rs\": [";
const PROVED: [&str; 2] = [
    "crates/kestrike/src/net/geometry.rs",
    "crates/kestrike/src/net/ownership.rs",
];

fn keyed_form(recorded: &str) -> Option<String> {
    let names = recorded.strip_prefix(ROOT_KEY)?;
    let (first, others) = names.split_once(", ")?;
    let [one, other] = PROVED;
    Some(format!(
        "{{\"standard-harnesses\": {{\"{one}\": [{first}], \"{other}\": [{others}"
    ))
}

const NAMED: u8 = 19;

const PROOFS: [(&str, &str, &str); 2] = [
    (
        PROVED[0],
        "the_unit_is_a_page",
        "a_nomination_names_its_observation_target_and_follows_every_decline",
    ),
    (
        PROVED[1],
        "the_cap_holds",
        "a_gap_adds_no_failure_evidence_a_duplicate_changes_nothing_and_gray_exit_requires_progress",
    ),
];

fn named_form(path: &str, recorded: &str) -> Option<String> {
    let (_, from, to) = PROOFS.iter().find(|(source, _, _)| *source == path)?;
    let named = recorded.replace(&format!("fn {from}("), &format!("fn {to}("));
    (named != recorded).then_some(named)
}

const COUNTED: u8 = 21;

/// `counted_form` gives a recorded declaration the member `checks`, which holds for each of its harnesses
/// the count that each recorded result reports: 40, or one more than the harness's pin of unreachable checks
/// where that is larger. Another text has no such form.
fn counted_form(recorded: &str) -> Option<String> {
    let rest = recorded.strip_prefix('{')?;
    let declared = json::parse(recorded).ok()?;
    let declared = object(&declared).ok()?;
    let singles = object(declared.get("singles")?).ok()?;
    let mut names: BTreeSet<String> = singles.iter().map(|(name, _)| name.to_string()).collect();
    for (family, spec) in object(declared.get("families")?).ok()?.iter() {
        let spec = object(spec).ok()?;
        let module = text(spec.get("module")?).ok()?;
        for band in list(spec.get("bands")?).ok()? {
            let [lo, hi] = list(band).ok()? else {
                return None;
            };
            let (lo, hi) = (count(lo).ok()?, count(hi).ok()?);
            names.insert(format!("{module}::{family}_units_{lo}_{hi}"));
        }
    }
    let pins = declared.get("unreachable").map(object)?.ok()?;
    let reported = |name: &String| {
        let pin = pins.get(name.as_str()).map_or(Ok(0), count);
        Some(format!("\"{name}\": {}", 40.max(pin.ok()? + 1)))
    };
    let counts: Vec<String> = names.iter().map(reported).collect::<Option<_>>()?;
    Some(format!("{{\"checks\": {{{}}}, {rest}", counts.join(", ")))
}

const CAUSES: [(u8, u8); 4] = [(1, LIBRARY), (2, KEYED), (4, NAMED), (8, COUNTED)];

static BLOBS: LazyLock<HashMap<String, (Content, u8)>> = LazyLock::new(|| {
    let recorded = object(member(head(), "blobs").expect("the head holds the blobs"))
        .expect("the blobs are an object");
    let mut blobs = HashMap::new();
    for (name, spec) in recorded.iter() {
        let name = name.to_str().expect("a blob's name is UTF-8").to_owned();
        let content = match spec {
            Value::String(_) => Content::Text(text(spec).expect("a text").to_owned()),
            Value::Object(form) => {
                if let Some(of) = form.get("of") {
                    let reference = text(
                        member(recorded, text(of).expect("a blob's name")).expect("the reference"),
                    )
                    .expect("a cut text refers to a whole text");
                    let cuts = list(member(form, "cuts").expect("the cuts")).expect("a list");
                    Content::Text(cut(reference, cuts).expect("the cuts apply"))
                } else if let Some(latin) = form.get("latin1") {
                    Content::Latin1(text(latin).expect("a text").to_owned())
                } else {
                    let depth =
                        count(member(form, "nested").expect("a blob's form")).expect("a depth");
                    Content::Nested(depth as usize)
                }
            }
            other => panic!("a blob is a text or an object, not {other:?}"),
        };
        let formed = match &content {
            Content::Text(recorded) => {
                let mut forms = [
                    (library_form(recorded), 1),
                    (keyed_form(recorded), 2),
                    (counted_form(recorded), 8),
                ]
                .into_iter()
                .filter_map(|(formed, cause)| Some((formed?, cause)));
                let one = forms.next();
                assert!(forms.next().is_none(), "{name} takes two forms");
                one
            }
            _ => None,
        };
        blobs.insert(name, (content, formed));
    }
    redigested(&mut blobs);
    blobs
        .into_iter()
        .map(|(name, (content, formed))| match formed {
            Some((formed, causes)) => (name, (Content::Text(formed), causes)),
            None => (name, (content, 0)),
        })
        .collect()
});

const MARKS: [&str; 5] = ["{base}", "{top}", "{kit}", "{revision}", "{sha256 "];

type Formed = Option<(String, u8)>;

fn changed_digests(blobs: &HashMap<String, (Content, Formed)>) -> BTreeMap<String, (String, u8)> {
    let top = object(member(head(), "top").expect("the head holds the checkout"))
        .expect("the checkout is an object");
    let sources = PROOFS.iter().map(|(source, _, _)| {
        let recorded = text(member(top, source).expect("the head holds the source"))
            .expect("a source is a text");
        let named = named_form(source, recorded).expect("the source spells its proof");
        let digests = (hexdigest(named.as_bytes()), 4);
        (hexdigest(recorded.as_bytes()), digests)
    });
    let declared = text(member(top, EXPECTED).expect("the head holds the declaration"))
        .expect("the declaration is a text");
    let counted = counted_form(declared).expect("the declaration names its harnesses");
    let declared = (
        hexdigest(declared.as_bytes()),
        (hexdigest(counted.as_bytes()), 8),
    );
    blobs
        .values()
        .filter_map(|(content, formed)| match (content, formed) {
            (Content::Text(recorded), Some((formed, causes)))
                if !MARKS.iter().any(|mark| recorded.contains(mark)) =>
            {
                let digests = (hexdigest(formed.as_bytes()), *causes);
                Some((hexdigest(recorded.as_bytes()), digests))
            }
            _ => None,
        })
        .chain(sources)
        .chain([declared])
        .collect()
}

fn redigested(blobs: &mut HashMap<String, (Content, Formed)>) {
    let mapped = changed_digests(blobs);
    for (content, formed) in blobs.values_mut() {
        let Content::Text(recorded) = content else {
            continue;
        };
        let (mut text, mut causes) = formed.clone().unwrap_or_else(|| (recorded.clone(), 0));
        for (from, (to, cause)) in &mapped {
            if text.contains(from.as_str()) {
                text = text.replace(from, to);
                causes |= cause;
            }
        }
        *formed = (text != *recorded).then_some((text, causes));
    }
    assert_eq!(
        changed_digests(blobs),
        mapped,
        "one pass over the digests leaves the map of changed digests as the pass found it"
    );
}

/// `Places` supplies the values of the marks `{base}`, `{top}` and `{revision}` in one case's
/// scratch directory. [`KIT_HOME`] supplies the value of `{kit}`.
struct Places {
    base: String,
    top: String,
    revision: String,
    causes: Cell<u8>,
}

impl Places {
    fn at(base: String, top: String, revision: String) -> Self {
        Self {
            base,
            top,
            revision,
            causes: Cell::new(0),
        }
    }

    fn blob(&self, name: &str) -> Checked<&'static Content> {
        let (content, causes) = BLOBS
            .get(name)
            .ok_or_else(|| format!("the document holds no blob {name}"))?;
        self.causes.set(self.causes.get() | causes);
        Ok(content)
    }

    fn expanded(&self, marked: &str) -> Checked<String> {
        let mut out = String::with_capacity(marked.len());
        let mut rest = marked;
        while let Some(at) = rest.find('{') {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            if let Some(after) = rest.strip_prefix("{base}") {
                out.push_str(&self.base);
                rest = after;
            } else if let Some(after) = rest.strip_prefix("{top}") {
                out.push_str(&self.top);
                rest = after;
            } else if let Some(after) = rest.strip_prefix("{kit}") {
                out.push_str(KIT_HOME);
                rest = after;
            } else if let Some(after) = rest.strip_prefix("{revision}") {
                out.push_str(&self.revision);
                rest = after;
            } else if let Some(after) = rest.strip_prefix("{sha256 ") {
                let end = after.find('}').ok_or("a digest mark has no end")?;
                out.push_str(&hexdigest(&self.bytes(self.blob(&after[..end])?)?));
                rest = &after[end + 1..];
            } else {
                out.push('{');
                rest = &rest[1..];
            }
        }
        out.push_str(rest);
        Ok(out)
    }

    fn bytes(&self, content: &Content) -> Checked<Vec<u8>> {
        match content {
            Content::Text(marked) => Ok(self.expanded(marked)?.into_bytes()),
            Content::Latin1(marked) => self
                .expanded(marked)?
                .chars()
                .map(|character| {
                    u8::try_from(u32::from(character))
                        .map_err(|_| format!("{character:?} stands for no byte"))
                })
                .collect(),
            Content::Nested(depth) => Ok(["[".repeat(*depth), "]".repeat(*depth)]
                .concat()
                .into_bytes()),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Entry {
    File { mode: u32, bytes: Vec<u8> },
    Link(Vec<u8>),
    Directory,
}

impl std::fmt::Debug for Entry {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File { mode, bytes } => {
                let shown = String::from_utf8_lossy(bytes);
                write!(
                    out,
                    "a file of mode {mode:o} and {} bytes: {shown}",
                    bytes.len()
                )
            }
            Self::Link(target) => write!(out, "a link to {}", String::from_utf8_lossy(target)),
            Self::Directory => write!(out, "a directory"),
        }
    }
}

type State = BTreeMap<String, Entry>;

/// `walk` records the entries below `folder` in `state` under `label` and stores each link's
/// target bytes. Row states exclude `top/.git` and `top/crates/kestrike-tools`, so `walk` skips
/// both subtrees.
fn walk(folder: &Path, label: &str, state: &mut State) {
    for entry in fs::read_dir(folder).expect("the directory lists") {
        let entry = entry.expect("the directory lists");
        let name = entry.file_name().into_string().expect("a UTF-8 name");
        let key = format!("{label}/{name}");
        if key == "top/.git" || key == "top/crates/kestrike-tools" {
            continue;
        }
        let path = entry.path();
        let status = fs::symlink_metadata(&path).expect("the entry has a status");
        if status.file_type().is_symlink() {
            let target = fs::read_link(&path).expect("the link reads");
            state.insert(key, Entry::Link(target.into_os_string().into_vec()));
        } else if status.is_dir() {
            walk(&path, &key, state);
            state.insert(key, Entry::Directory);
        } else {
            assert!(status.is_file(), "{} is a special file", path.display());
            let mode = status.permissions().mode() & 0o7777;
            let bytes = fs::read(&path).expect("the file reads");
            state.insert(key, Entry::File { mode, bytes });
        }
    }
}

fn scanned(places: &Places) -> State {
    let mut state = State::new();
    for (label, root) in [("base", &places.base), ("top", &places.top)] {
        if fs::symlink_metadata(root).is_ok() {
            walk(Path::new(root), label, &mut state);
            state.insert(label.to_owned(), Entry::Directory);
        }
    }
    state
}

fn entry_of(spec: &Value, places: &Places) -> Checked<Option<Entry>> {
    let file = |name: &Value, mode: u32| -> Checked<Option<Entry>> {
        let bytes = places.bytes(places.blob(text(name)?)?)?;
        Ok(Some(Entry::File { mode, bytes }))
    };
    match spec {
        Value::Null => Ok(None),
        Value::String(_) => file(spec, 0o644),
        Value::Object(form) => {
            if let Some(target) = form.get("link") {
                Ok(Some(Entry::Link(
                    places.expanded(text(target)?)?.into_bytes(),
                )))
            } else if form.get("directory").is_some() {
                Ok(Some(Entry::Directory))
            } else {
                file(member(form, "blob")?, count(member(form, "mode")?)?)
            }
        }
        other => Err(format!("an entry's form, not {other:?}")),
    }
}

fn entries(recorded: &Value, places: &Places) -> Checked<BTreeMap<String, Option<Entry>>> {
    object(recorded)?
        .iter()
        .map(|(key, spec)| {
            let key = key.to_str().ok_or("an entry's name is UTF-8")?;
            let key = key.replace("{kit}", KIT_HOME);
            Ok((key, entry_of(spec, places)?))
        })
        .collect()
}

fn path_of(places: &Places, key: &str) -> PathBuf {
    let (label, below) = key.split_once('/').unwrap_or((key, ""));
    let root = if label == "base" {
        &places.base
    } else {
        &places.top
    };
    Path::new(root).join(below)
}

type Writer<'a> = &'a mut dyn FnMut(&Path, &[u8], u32) -> io::Result<()>;

/// `placed` applies a row's changes: it removes each entry recorded as null, a directory's
/// entries before the directory, then makes each recorded entry, a directory before its entries.
/// It writes a file with an execute bit through `writer`.
fn placed(edits: &BTreeMap<String, Option<Entry>>, places: &Places, writer: Writer<'_>) {
    let present = |path: &Path| fs::symlink_metadata(path).ok();
    for (key, _) in edits.iter().rev().filter(|(_, entry)| entry.is_none()) {
        let path = path_of(places, key);
        let status = present(&path).unwrap_or_else(|| panic!("{key} stands ahead of its removal"));
        if status.is_dir() {
            fs::remove_dir(&path).expect("the directory is removed");
        } else {
            fs::remove_file(&path).expect("the entry is removed");
        }
    }
    for (key, entry) in edits {
        let path = path_of(places, key);
        let Some(entry) = entry else { continue };
        let found = present(&path);
        let stands = match &found {
            Some(status) if status.is_dir() && *entry == Entry::Directory => true,
            Some(status) if status.is_dir() => {
                fs::remove_dir(&path).expect("the directory is replaced");
                false
            }
            Some(_) if matches!(entry, Entry::File { mode, .. } if mode & 0o111 != 0) => false,
            Some(_) => {
                fs::remove_file(&path).expect("the entry is replaced");
                false
            }
            None => false,
        };
        match entry {
            Entry::Directory => {
                if !stands {
                    DirBuilder::new()
                        .mode(0o700)
                        .create(&path)
                        .expect("the directory is made");
                }
            }
            Entry::Link(target) => {
                symlink(OsString::from_vec(target.clone()), &path).expect("the link is made");
            }
            Entry::File { mode, bytes } if mode & 0o111 != 0 => {
                assert_written(&path, writer(&path, bytes, *mode));
            }
            Entry::File { mode, bytes } => {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&path)
                    .unwrap_or_else(|error| panic!("{key}: {error}"));
                file.write_all(bytes).expect("the file is written");
                file.set_permissions(fs::Permissions::from_mode(*mode))
                    .expect("the mode is set");
            }
        }
    }
}

const RECORDS: u8 = 18;

const READ: [&str; 6] = [
    "crates/kestrike/src/lib.rs",
    "crates/kestrike/src/net/geometry.rs",
    "crates/kestrike/src/net/mod.rs",
    "crates/kestrike/src/net/ownership.rs",
    "crates/kestrike/src/plain.rs",
    "crates/spdk-sys/src/lib.rs",
];

fn evidence_of(places: &Places) -> PathBuf {
    Path::new(&places.base).join("evidence")
}

fn held(evidence: &Path) -> Vec<String> {
    let Ok(listed) = fs::read_dir(evidence) else {
        return Vec::new();
    };
    listed
        .map(|entry| entry.expect("the evidence lists").file_name())
        .filter_map(|name| name.into_string().ok())
        .collect()
}

fn names_record(name: &str) -> bool {
    name == LISTED || is_batch_record(name)
}

fn unrecorded(places: &Places) {
    let evidence = evidence_of(places);
    let real = fs::symlink_metadata(&evidence).is_ok_and(|status| status.is_dir());
    for name in held(&evidence)
        .iter()
        .filter(|name| real && names_record(name))
    {
        fs::remove_file(evidence.join(name)).expect("the record is removed");
    }
}

fn rerecorded(places: &Places) {
    let evidence = evidence_of(places);
    if !fs::symlink_metadata(&evidence).is_ok_and(|status| status.is_dir()) {
        return;
    }
    let mut listing = vec!["ls-files", "-z", "--"];
    listing.extend(READ);
    let tracked = git(&places.top, &listing);
    let spelled = |path: &str| path.replace(' ', "\\ ");
    let mut record = format!(
        "{}:",
        spelled(&format!(
            "{}/kani-target/kani/host/debug/libkestrike.rlib",
            places.base
        ))
    );
    for path in tracked.split('\0').filter(|path| !path.is_empty()) {
        record.push(' ');
        record.push_str(&spelled(&format!("{}/{path}", places.top)));
    }
    record.push('\n');
    let names = held(&evidence);
    let batches = names
        .iter()
        .filter_map(|name| name.strip_suffix(".txt"))
        .map(|stem| format!("{stem}.d"))
        .filter(|name| is_batch_record(name));
    for name in std::iter::once(LISTED.to_owned()).chain(batches) {
        fs::write(evidence.join(name), &record).expect("the record is written");
    }
}

fn bound(receipt: &str, name: &str, digest: &str) -> Checked<String> {
    let opening = "\n  \"inputs\": {\n";
    let begin = receipt
        .find(opening)
        .ok_or("the recorded receipt holds no inputs")?
        + opening.len();
    let mut at = begin;
    let mut last = None;
    for line in receipt[begin..].split_inclusive('\n') {
        let Some(key) = line
            .strip_prefix("    \"")
            .and_then(|rest| rest.split_once("\": "))
            .map(|(key, _)| key)
        else {
            break;
        };
        if key > name {
            let entry = format!("    \"{name}\": \"{digest}\",\n");
            return Ok(format!("{}{entry}{}", &receipt[..at], &receipt[at..]));
        }
        last = Some(at + line.trim_end_matches('\n').len());
        at += line.len();
    }
    let Some(last) = last else {
        return Err("the recorded receipt binds no input".to_owned());
    };
    let entry = format!(",\n    \"{name}\": \"{digest}\"");
    Ok(format!("{}{entry}{}", &receipt[..last], &receipt[last..]))
}

fn git(top: &str, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(top)
        .args(args)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", top)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "replay")
        .env("GIT_AUTHOR_EMAIL", "replay@example.invalid")
        .env("GIT_COMMITTER_NAME", "replay")
        .env("GIT_COMMITTER_EMAIL", "replay@example.invalid")
        .output()
        .expect("git starts");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("git's output is UTF-8")
}

/// `Case` owns one case's scratch directory: `top`, a checkout that holds the head's `top` as
/// one commit with the judge's hashed sources beside it as untracked files, and the path `base`,
/// which the first row's changes make. The scratch path holds ASCII letters, digits, spaces,
/// `/`, `.`, `_` and `-` alone: each of them reads the same as a byte, inside a JSON string and
/// inside a quoted path, the forms in which a recorded text holds a mark.
struct Case {
    places: Places,
    _scratch: Scratch,
}

impl Case {
    fn new() -> Self {
        let scratch = Scratch::new("kani-replay");
        let root = scratch.0.to_str().expect("a UTF-8 scratch path").to_owned();
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b" /._-".contains(&byte);
        assert!(
            root.bytes().all(plain),
            "the scratch directory {root} holds a byte that a JSON text or a quoted path writes in \
             another form; set TMPDIR to a path of ASCII letters, digits, spaces, '.', '_' and '-'"
        );
        let top = format!("{root}/top");
        let files =
            object(member(head(), "top").expect("the head holds the checkout")).expect("an object");
        for (name, content) in files.iter() {
            let path = Path::new(&top).join(name.to_str().expect("a UTF-8 path"));
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path.parent().expect("a file has a parent"))
                .expect("the parents are made");
            let recorded = text(content).expect("a text");
            let name = name.to_str().expect("a UTF-8 path");
            let formed = if name == EXPECTED {
                counted_form(recorded)
            } else {
                named_form(name, recorded)
            };
            fs::write(&path, formed.as_deref().unwrap_or(recorded)).expect("the file is written");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("the mode is set");
        }
        let crate_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        git(&top, &["init", "-q", "-b", "fixture"]);
        git(&top, &["add", "--", "."]);
        git(
            &top,
            &[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "fixture",
            ],
        );
        let revision = git(&top, &["rev-parse", "HEAD"]).trim().to_owned();
        for source in judge_sources() {
            let path = Path::new(&top).join(&source);
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(path.parent().expect("a source has a parent"))
                .expect("the parents are made");
            fs::copy(crate_root.join(&source), &path).expect("the judge's source is copied");
        }
        let places = Places::at(format!("{root}/base"), top, revision);
        Self {
            places,
            _scratch: scratch,
        }
    }

    /// `with_launcher` creates `scripts/tool.sh` in the case's checkout as an untracked file that
    /// starts [`BUILT`] with the checkout path first, followed by the caller's arguments, so the
    /// tool judges the case's checkout.
    fn with_launcher(self) -> Self {
        let path = Path::new(&self.places.top).join(LAUNCHER);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path.parent().expect("the launcher has a parent"))
            .expect("the launcher's directory is made");
        let binary = BUILT.to_str().expect("the built binary's path is UTF-8");
        let text = format!(
            "#!/usr/bin/env bash\nexec {} {} \"$@\"\n",
            quoted(binary),
            quoted(&self.places.top)
        );
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o755)
            .open(&path)
            .expect("the launcher is created");
        file.write_all(text.as_bytes())
            .expect("the launcher is written");
        self
    }
}

const LAUNCHER: &str = "scripts/tool.sh";

/// The timeout covers the entire launcher invocation, including the build.
const BUILT_WITHIN: Duration = Duration::from_secs(1800);

/// `quoted` writes `word` as one word of a shell command.
fn quoted(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// `BUILT` holds the path of the binary built by the launcher of the crate's checkout. Its first
/// use starts `bash scripts/tool.sh judge-kani -h` in that checkout, which builds the binary
/// under `target/tools` from the checkout's sources, and takes the one
/// `<host>/debug/kestrike-tools` there.
///
/// # Panics
///
/// Initialization panics if the launcher fails or the build directory holds no such binary or
/// more than one.
static BUILT: LazyLock<PathBuf> = LazyLock::new(|| {
    let checkout = fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .expect("the crate's checkout resolves");
    let mut launcher = Command::new("bash");
    launcher
        .arg(checkout.join(LAUNCHER))
        .args([NAME, "-h"])
        .current_dir(&checkout);
    let output = bounded(launcher, BUILT_WITHIN);
    assert!(
        output.status.success(),
        "the checkout's launcher ended with {}: {}",
        output.status,
        shown(&output.stderr)
    );
    let built: Vec<PathBuf> = fs::read_dir(checkout.join("target/tools"))
        .expect("the launcher's build directory lists")
        .map(|entry| entry.expect("the launcher's build directory lists").path())
        .map(|host| host.join("debug/kestrike-tools"))
        .filter(|binary| binary.is_file())
        .collect();
    match built.as_slice() {
        [binary] => binary.clone(),
        other => panic!("the launcher's build directory holds the binaries {other:?}"),
    }
});

/// `Readings` hands the tool a row's recorded clock readings in order and returns an error for a
/// reading past the recorded ones.
#[derive(Default)]
struct Readings {
    monotonic: RefCell<VecDeque<f64>>,
    time: RefCell<VecDeque<f64>>,
    invocation: RefCell<VecDeque<String>>,
}

fn next<T>(queue: &RefCell<VecDeque<T>>, what: &str) -> io::Result<T> {
    queue
        .borrow_mut()
        .pop_front()
        .ok_or_else(|| io::Error::other(format!("the row records no further {what} reading")))
}

impl Clock for Readings {
    fn monotonic(&self) -> io::Result<f64> {
        next(&self.monotonic, "monotonic")
    }

    fn time(&self) -> io::Result<f64> {
        next(&self.time, "time")
    }

    fn invocation(&self) -> io::Result<String> {
        next(&self.invocation, "invocation")
    }
}

impl Readings {
    fn of(row: &Object) -> Checked<Self> {
        let readings = Self::default();
        let Some(clock) = row.get("clock") else {
            return Ok(readings);
        };
        let clock = object(clock)?;
        let seconds = |key: &str| -> Checked<VecDeque<f64>> {
            list(member(clock, key)?)?
                .iter()
                .map(|value| match value {
                    Value::Float(seconds) => Ok(*seconds),
                    other => Err(format!("a clock reading is a float, not {other:?}")),
                })
                .collect()
        };
        *readings.monotonic.borrow_mut() = seconds("monotonic")?;
        *readings.time.borrow_mut() = seconds("time")?;
        for id in list(member(clock, "invocation")?)? {
            readings
                .invocation
                .borrow_mut()
                .push_back(text(id)?.to_owned());
        }
        Ok(readings)
    }

    fn left(&self) -> usize {
        self.monotonic.borrow().len() + self.time.borrow().len() + self.invocation.borrow().len()
    }
}

struct Ended {
    exit: u32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn words(row: &Object, places: &Places) -> Checked<Vec<OsString>> {
    list(member(row, "args")?)?
        .iter()
        .map(|word| Ok(OsString::from(places.expanded(text(word)?)?)))
        .collect()
}

fn ran_in_the_library(row: &Object, places: &Places) -> Checked<Ended> {
    let readings = Readings::of(row)?;
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let exit = command(
        Path::new(&places.top),
        &words(row, places)?,
        &readings,
        &mut stdout,
        &mut stderr,
    );
    if readings.left() != 0 {
        return Err(format!(
            "the tool left {} recorded clock readings unread",
            readings.left()
        ));
    }
    Ok(Ended {
        exit: u32::from(exit),
        stdout,
        stderr,
    })
}

/// `ran_at_the_command_line` starts `bash <top>/scripts/tool.sh judge-kani` with the row's words
/// in the row's working directory, with the caller's environment and an empty standard input,
/// and returns the child's status and the bytes of its two streams.
fn ran_at_the_command_line(row: &Object, places: &Places) -> Checked<Ended> {
    if !text(member(row, "stdin")?)?.is_empty() {
        return Err("the row records bytes of standard input".to_owned());
    }
    let mut started = Command::new("bash");
    started
        .arg(Path::new(&places.top).join(LAUNCHER))
        .arg(NAME)
        .args(words(row, places)?)
        .current_dir(places.expanded(text(member(row, "cwd")?)?)?);
    let output = bounded(started, Duration::from_secs(120));
    let exit = output
        .status
        .code()
        .ok_or_else(|| format!("the tool ended by a signal: {}", output.status))?;
    Ok(Ended {
        exit: u32::try_from(exit).map_err(|error| format!("the exit status {exit}: {error}"))?,
        stdout: output.stdout,
        stderr: output.stderr,
    })
}

/// `taken_by` returns how many leading bytes of `found` a clock mark of a `command` row takes:
/// unsigned ASCII digits with a nonempty fractional part and an optional lowercase `e` exponent
/// for `{float}`, exactly 32 consecutive `[0-9a-f]` bytes for `{hex32}`, a decimal count for
/// `{count}` and a count with three decimals for `{seconds}`; 0 where `found` starts with no such
/// value.
fn taken_by(mark: &str, found: &str) -> usize {
    let digits = |text: &str| text.bytes().take_while(u8::is_ascii_digit).count();
    let whole = digits(found);
    let decimals = found[whole..].strip_prefix('.').map_or(0, digits);
    match mark {
        "{count}" => whole,
        "{seconds}" if whole > 0 && decimals == 3 => whole + 4,
        "{float}" if whole > 0 && decimals > 0 => {
            let end = whole + 1 + decimals;
            let exponent = found[end..].strip_prefix("e").map_or(0, |rest| {
                let sign = usize::from(rest.starts_with(['+', '-']));
                let power = digits(&rest[sign..]);
                if power > 0 { 1 + sign + power } else { 0 }
            });
            end + exponent
        }
        "{hex32}" => {
            let hex = found
                .bytes()
                .take_while(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte))
                .count();
            if hex == 32 { 32 } else { 0 }
        }
        _ => 0,
    }
}

const CLOCK_MARKS: [&str; 4] = ["{float}", "{hex32}", "{count}", "{seconds}"];

/// `fits` is true where `found` equals `wanted` with each clock mark of `wanted` replaced by the
/// nonempty prefix of the remaining input that [`taken_by`] takes for that mark, from left to
/// right.
fn fits(wanted: &str, found: &str) -> bool {
    let next = CLOCK_MARKS
        .iter()
        .filter_map(|mark| wanted.find(mark).map(|at| (at, *mark)))
        .min();
    let Some((at, mark)) = next else {
        return wanted == found;
    };
    let Some(rest) = found.strip_prefix(&wanted[..at]) else {
        return false;
    };
    let taken = taken_by(mark, rest);
    taken > 0 && fits(&wanted[at + mark.len()..], &rest[taken..])
}

fn same(wanted: &[u8], found: &[u8]) -> bool {
    wanted == found
        || matches!((std::str::from_utf8(wanted), std::str::from_utf8(found)), (Ok(wanted), Ok(found)) if fits(wanted, found))
}

struct Expected {
    exit: u32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    written: BTreeMap<String, Option<Entry>>,
}

fn recorded(row: &Object, places: &Places) -> Checked<Expected> {
    Ok(Expected {
        exit: count(member(row, "exit")?)?,
        stdout: places.bytes(places.blob(text(member(row, "stdout")?)?)?)?,
        stderr: places.bytes(places.blob(text(member(row, "stderr")?)?)?)?,
        written: entries(member(row, "written")?, places)?,
    })
}

fn changed(before: &State, after: &State) -> BTreeMap<String, Option<Entry>> {
    let mut changes: BTreeMap<String, Option<Entry>> = before
        .keys()
        .filter(|key| !after.contains_key(*key))
        .map(|key| (key.clone(), None))
        .collect();
    for (key, entry) in after {
        if before.get(key) != Some(entry) {
            changes.insert(key.clone(), Some(entry.clone()));
        }
    }
    changes
}

fn shown(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

const CONDITIONED: u8 = 20;
const SECOND_ARM: (&str, &str) = (
    "compare-without.json`, then `",
    "compare-without.json` and, where that run's status is outside 125, 129, 130, 137 and 143, `",
);

const USAGE: u8 = 14;
const USAGE_EDITS: [(&str, &str); 3] = [
    ("\n                     ", "\n                  "),
    ("judge-kani.py", "judge-kani"),
    (
        "compare,bands}",
        "compare,bands,profiles,evidence-files,committed,derive,counts}",
    ),
];
const DEEP: &str = "RecursionError('maximum recursion depth exceeded while decoding a JSON array from a unicode string')";
const READER: &str = "RecursionError('nesting deeper than the reader takes at byte 1000')";
const JSON_CASE: &str =
    "test_evidence_json_of_another_shape_or_nested_past_the_parser_is_refused_with_a_report";
const RECORD_CASE: &str =
    "test_record_refuses_a_record_or_option_it_cannot_judge_and_leaves_the_record";
const INVENTORY_CASE: &str =
    "test_the_inventory_command_refuses_a_listing_of_another_shape_or_with_a_contract_harness";

/// `WORDS` gives, for stated difference 1, each row's exception text as the Python file wrote it
/// and the tool's text in its place: a case, the row's numbers in it, and the two texts.
const WORDS: [(&str, &[u32], &str, &str); 7] = [
    (
        "command_bands",
        &[2],
        "AttributeError(\"'int' object has no attribute 'items'\")",
        "TypeError(\"the declaration's families is no object\")",
    ),
    (
        JSON_CASE,
        &[2],
        "AttributeError(\"'list' object has no attribute 'get'\")",
        "TypeError('the member version of a value that is no object')",
    ),
    (
        JSON_CASE,
        &[3],
        "AttributeError(\"'int' object has no attribute 'startswith'\")",
        "TypeError(\"the identity's version is no string\")",
    ),
    (JSON_CASE, &[7, 14], DEEP, READER),
    (
        JSON_CASE,
        &[22],
        DEEP,
        "nesting deeper than the reader takes at byte 1000",
    ),
    (RECORD_CASE, &[46, 47, 48, 49], DEEP, READER),
    (INVENTORY_CASE, &[17], DEEP, READER),
];

fn escaped(plain: &str) -> String {
    plain.replace('\\', "\\\\").replace('"', "\\\"")
}

const STARTS: [(&str, &str); 1] = [(
    "`judge-kani.py compare`",
    "`bash scripts/tool.sh judge-kani compare`",
)];

const WRITER: u8 = 15;

/// `writer_words` gives the tool's side of stated difference 15 for a recorded standard error
/// of the form `judge-kani: [Errno N] WORDS: 'DIRECTORY/.NAME.{sibling}'`, where `{sibling}`
/// stands for the eight random characters of the writer's temporary file: the tool names
/// `DIRECTORY/NAME` and the step that failed. It returns `None` for a text of another form.
fn writer_words(recorded: &str) -> Option<String> {
    let rest = recorded.strip_prefix("judge-kani: [Errno ")?;
    let (_, rest) = rest.split_once("] ")?;
    let (words, rest) = rest.split_once(": '")?;
    let path = rest.strip_suffix(".{sibling}'\n")?;
    let (directory, name) = path.rsplit_once("/.")?;
    Some(format!(
        "judge-kani: --output '{directory}/{name}' is not written: the sibling's create: {words}\n"
    ))
}

/// `os_words` rewrites `[Errno N] WORDS: 'PATH'` as `PATH: WORDS (os error N)`, the tool's side
/// of stated difference 2, from the start of `recorded` up to the first `[Errno ` of another
/// form, and returns `None` where it rewrites nothing. Behind `unreadable PATH: ` with the same
/// path it writes `WORDS (os error N)` alone.
fn os_words(recorded: &str) -> Option<String> {
    let (mut out, mut rest, mut rewritten) = (String::new(), recorded, false);
    while let Some(at) = rest.find("[Errno ") {
        let parsed = (|| {
            let (number, after) = rest[at + 7..].split_once("] ")?;
            let (words, after) = after.split_once(": '")?;
            let (path, after) = after.split_once('\'')?;
            let plain = number.bytes().all(|byte| byte.is_ascii_digit())
                && !words.contains('\n')
                && !path.contains('\n');
            plain.then_some((number, words, path, after))
        })();
        let Some((number, words, path, after)) = parsed else {
            break;
        };
        out.push_str(&rest[..at]);
        if !out.ends_with(&format!("unreadable {path}: ")) {
            out.push_str(&format!("{path}: "));
        }
        out.push_str(&format!("{words} (os error {number})"));
        (rest, rewritten) = (after, true);
    }
    out.push_str(rest);
    rewritten.then_some(out)
}

const REPORT: &str = "base/evidence/report.json";
const RECEIPT: &str = "base/evidence/receipt.json";

/// `stated` turns a row's recorded result into the result the tool gives and returns it with
/// the numbers of the stated differences the row takes, in rising order.
///
/// 14: the tool's usage refusal names the program `judge-kani` and lists the four document
/// commands and `counts`.
/// 2: the tool formats an operating-system error as `PATH: WORDS (os error N)`.
/// 1: for each matching [`WORDS`] row, `stated` replaces the row's third field with its fourth
/// in plain and in JSON-escaped text.
/// 4: the tool's receipt binds each hashed source of the judge ahead of the compiled packages.
/// 3: the tool names its own start in each text of [`STARTS`].
/// 15: [`writer_words`] gives the tool's sentence for a file the writer cannot create.
/// 16: `LIBRARY` identifies the `--lib` transformation applied by [`library_form`].
/// 17: [`keyed_form`] splits the `crates/kestrike/src/lib.rs` listing between the two file keys
/// in [`PROVED`]: the first harness under `PROVED[0]`, the rest under `PROVED[1]`.
/// 21: [`counted_form`] gives each recorded declaration its counts of checks.
///
/// `stated` also sets three values of the run: the byte position in a recorded `pins.txt` UTF-8
/// decoding error on byte `0xff` becomes the position of the first byte `0xff` in that file; each
/// `GITHUB_RUN_ID`, `GITHUB_RUN_ATTEMPT` and `GITHUB_JOB` value present in the process
/// environment supplies the corresponding entry of the receipt's `ci`; and the receipt's digest of
/// a report that `stated` changed becomes the digest of the changed report.
fn stated(
    row: &Object,
    places: &Places,
    before: &State,
    recorded: Expected,
    causes: u8,
) -> Checked<(Expected, Vec<u8>)> {
    let name = text(member(row, "name")?)?;
    let (case, number) = name
        .rsplit_once('/')
        .ok_or("a row's name ends in its number")?;
    let number: u32 = number.parse().map_err(|error| format!("{name}: {error}"))?;
    let mut taken = Vec::new();
    let mut edits: Vec<(String, String)> = Vec::new();
    let stderr = shown(&recorded.stderr);
    if stderr.starts_with("usage: judge-kani.py ") {
        taken.push(USAGE);
        edits.extend(
            USAGE_EDITS
                .iter()
                .map(|(from, to)| ((*from).to_owned(), (*to).to_owned())),
        );
    }
    for (_, _, from, to) in WORDS
        .iter()
        .filter(|(of, numbers, _, _)| *of == case && numbers.contains(&number))
    {
        taken.push(1);
        edits.push(((*from).to_owned(), (*to).to_owned()));
        edits.push((escaped(from), escaped(to)));
    }
    let pins = Path::new(&places.base).join("evidence/pins.txt");
    if let Some((_, rest)) = shown(&recorded.stdout)
        .split_once("pins.txt is not UTF-8: 'utf-8' codec can't decode byte 0xff in position ")
    {
        let position: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let bytes = fs::read(&pins).map_err(|error| format!("{}: {error}", pins.display()))?;
        let at = bytes
            .iter()
            .position(|&byte| byte == 0xff)
            .ok_or("pins.txt holds no byte 0xff")?;
        edits.push((
            format!("in position {position}:"),
            format!("in position {at}:"),
        ));
    }
    let mut differs_in_words = false;
    let mut renamed = false;
    let mut conditioned = false;
    let mut turned = |bytes: &[u8]| -> Vec<u8> {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return bytes.to_vec();
        };
        let mut text = text.to_owned();
        for (from, to) in &edits {
            text = text.replace(from, to);
        }
        for (from, to) in STARTS {
            if text.contains(from) {
                renamed = true;
                text = text.replace(from, to);
            }
        }
        if text.contains(SECOND_ARM.0) {
            conditioned = true;
            text = text.replace(SECOND_ARM.0, SECOND_ARM.1);
        }
        if let Some(rewritten) = os_words(&text) {
            differs_in_words = true;
            text = rewritten;
        }
        text.into_bytes()
    };
    let mut expected = Expected {
        exit: recorded.exit,
        stdout: turned(&recorded.stdout),
        stderr: match writer_words(&stderr) {
            Some(words) => {
                taken.push(WRITER);
                words.into_bytes()
            }
            None => turned(&recorded.stderr),
        },
        written: BTreeMap::new(),
    };
    let mut report = None;
    for (key, entry) in &recorded.written {
        let entry = match entry {
            Some(Entry::File { mode, bytes }) => {
                let turned = turned(bytes);
                if key == REPORT && turned != *bytes {
                    report = Some((hexdigest(bytes), hexdigest(&turned)));
                }
                Some(Entry::File {
                    mode: *mode,
                    bytes: turned,
                })
            }
            other => other.clone(),
        };
        expected.written.insert(key.clone(), entry);
    }
    if text(&list(member(row, "args")?)?[0])? == "bands" {
        for (key, entry) in before
            .iter()
            .filter(|(key, _)| key.ends_with("_kani_bands.rs"))
        {
            let Entry::File { mode, bytes } = entry else {
                continue;
            };
            let kept = match expected.written.get(key) {
                Some(Some(Entry::File { bytes, .. })) => bytes.clone(),
                Some(_) => continue,
                None => bytes.clone(),
            };
            let turned = turned(&kept);
            if turned != *bytes {
                expected.written.insert(
                    key.clone(),
                    Some(Entry::File {
                        mode: *mode,
                        bytes: turned,
                    }),
                );
            }
        }
    }
    if differs_in_words {
        taken.push(2);
    }
    if renamed {
        taken.push(3);
    }
    if conditioned {
        taken.push(CONDITIONED);
    }
    if let Some(Some(Entry::File { bytes, .. })) = expected.written.get_mut(RECEIPT) {
        let mut receipt = shown(bytes);
        if let Some((from, to)) = &report {
            receipt = receipt.replace(from, to);
        }
        for variable in ["GITHUB_JOB", "GITHUB_RUN_ATTEMPT", "GITHUB_RUN_ID"] {
            if let Some(value) = std::env::var_os(variable) {
                let value = json::line(&Value::String(crate::text::Text::from_os(&value)));
                receipt = receipt.replace(
                    &format!("\"{variable}\": null"),
                    &format!("\"{variable}\": {value}"),
                );
            }
        }
        let at = receipt
            .find("\n    \"crates/kestrike/")
            .ok_or("the recorded receipt binds no file of the compiled package")?;
        let mut sources = judge_sources();
        sources.sort_unstable();
        let mut lines = String::new();
        for source in sources {
            let path = Path::new(&places.top).join(&source);
            let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            lines.push_str(&format!("\n    \"{source}\": \"{}\",", hexdigest(&bytes)));
        }
        receipt.insert_str(at, &lines);
        for (key, entry) in before {
            let Some(name) = key.strip_prefix("base/evidence/") else {
                continue;
            };
            if let (true, Entry::File { bytes, .. }) = (names_record(name), entry) {
                receipt = bound(&receipt, name, &hexdigest(bytes))?;
                taken.push(RECORDS);
            }
        }
        *bytes = receipt.into_bytes();
        taken.push(4);
    }
    for (bit, number) in CAUSES {
        if causes & bit != 0 {
            taken.push(number);
        }
    }
    taken.sort_unstable();
    taken.dedup();
    Ok((expected, taken))
}

/// `first_difference` shows the first line at which `found` and `wanted` differ, as each holds it.
fn first_difference(found: &[u8], wanted: &[u8]) -> String {
    let (found, wanted) = (shown(found), shown(wanted));
    let (mut left, mut right) = (found.lines(), wanted.lines());
    let mut number = 1;
    loop {
        match (left.next(), right.next()) {
            (Some(one), Some(other)) if one == other => number += 1,
            (one, other) => {
                return format!(
                    "line {number} is\n{}\nrecorded\n{}",
                    one.unwrap_or("<no line>"),
                    other.unwrap_or("<no line>")
                );
            }
        }
    }
}

fn compared(
    expected: &Expected,
    ended: &Ended,
    written: &BTreeMap<String, Option<Entry>>,
) -> Checked<()> {
    if ended.exit != expected.exit {
        return Err(format!(
            "the exit status is {}, recorded {}; standard error: {}",
            ended.exit,
            expected.exit,
            shown(&ended.stderr)
        ));
    }
    for (stream, found, wanted) in [
        ("standard output", &ended.stdout, &expected.stdout),
        ("standard error", &ended.stderr, &expected.stderr),
    ] {
        if !same(wanted, found) {
            return Err(format!("{stream}: {}", first_difference(found, wanted)));
        }
    }
    for key in written.keys().chain(expected.written.keys()) {
        let (found, wanted) = (written.get(key), expected.written.get(key));
        if found == wanted {
            continue;
        }
        return Err(match (found, wanted) {
            (
                Some(Some(Entry::File { mode, bytes })),
                Some(Some(Entry::File {
                    mode: kept,
                    bytes: recorded,
                })),
            ) if mode == kept => {
                if same(recorded, bytes) {
                    continue;
                }
                format!(
                    "the run left {key} of {} bytes, recorded {}: {}",
                    bytes.len(),
                    recorded.len(),
                    first_difference(bytes, recorded)
                )
            }
            _ => format!("the run left {key} as\n{found:?}\nrecorded\n{wanted:?}"),
        });
    }
    Ok(())
}

fn row_replayed(row: &Object, places: &Places) -> Checked<Vec<u8>> {
    places.causes.set(0);
    if text(member(row, "script")?)? != SCRIPT {
        return Err(format!(
            "the row was recorded from another blob than {SCRIPT}"
        ));
    }
    unrecorded(places);
    placed(
        &entries(member(row, "edits")?, places)?,
        places,
        &mut |path, bytes, mode| install(path, bytes, mode, |_| {}),
    );
    if let Some(added) = row.get("add") {
        for path in list(added)? {
            git(&places.top, &["add", "--", text(path)?]);
        }
    }
    rerecorded(places);
    let before = scanned(places);
    let ended = match text(member(row, "seam")?)? {
        "library" => ran_in_the_library(row, places)?,
        "command" => ran_at_the_command_line(row, places)?,
        other => return Err(format!("no runner takes the seam {other}")),
    };
    let written = changed(&before, &scanned(places));
    let recorded = recorded(row, places)?;
    let (expected, taken) = stated(row, places, &before, recorded, places.causes.get())?;
    compared(&expected, &ended, &written)?;
    Ok(taken)
}

type Tally = (usize, Vec<(u8, usize)>);

fn case_rows(case: &str) -> Vec<&'static Object> {
    rows()
        .into_iter()
        .filter(|row| row.get("case").and_then(|name| text(name).ok()) == Some(case))
        .collect()
}

/// `masked` runs `work` on a thread of its own. The thread takes a file system context of its
/// own, which holds its umask, and sets that umask to `mask`, so `work` and each child it starts
/// run under `mask` whatever the test process's umask is. A panic of `work` resumes on the
/// caller.
fn masked<T: Send>(mask: libc::mode_t, work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        let run = || {
            // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
            // its own umask.
            let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
            assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
            // SAFETY: `umask` takes no pointer and sets the mask of this thread's context.
            unsafe { libc::umask(mask) };
            work()
        };
        let ended = scope.spawn(run).join();
        ended.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

const ALONE: &str = "KANI_REPLAY_ALONE";

/// `alone` returns true in the process that replays the case `name`. In the process the test
/// run started, the parent clears inherited `GIT_*` variables from the child environment, sets
/// `GIT_CONFIG_GLOBAL=/dev/null` and `GIT_CONFIG_NOSYSTEM=1` there, reruns only `name` and
/// returns false once that child has passed. The rows of both seams start Git in the child's
/// environment.
fn alone(name: &str) -> bool {
    if started_again(ALONE).is_some() {
        return true;
    }
    let mut again = Command::new(std::env::current_exe().expect("the test executable"));
    for (variable, _) in std::env::vars_os() {
        if variable.as_encoded_bytes().starts_with(b"GIT_") {
            again.env_remove(variable);
        }
    }
    again
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1");
    rerun(again, module_path!(), name, ALONE);
    false
}

/// `replayed` runs `rows` in order in one new scratch directory, under a umask of 022, and
/// returns `(rows.len(), counts)`, where `counts` lists `(number, occurrences)` pairs in
/// ascending order of the numbers returned by `row_replayed`. It
/// returns an error for an empty list, for a row whose name differs from `{case}/{n}`, where
/// `n` is its one-based position, or for the first row that [`row_replayed`] rejects. If any row
/// has the seam `command`, [`Case::with_launcher`] creates the launcher in that directory's
/// checkout ahead of the first row.
fn replayed(case: &str, rows: &[&Object]) -> Checked<Tally> {
    masked(0o022, || replayed_here(case, rows))
}

fn replayed_here(case: &str, rows: &[&Object]) -> Checked<Tally> {
    if rows.is_empty() {
        return Err(format!("the document holds no row of {case}"));
    }
    let launched =
        |row: &&Object| row.get("seam").and_then(|seam| text(seam).ok()) == Some("command");
    let held = if rows.iter().any(launched) {
        Case::new().with_launcher()
    } else {
        Case::new()
    };
    let mut taken: BTreeMap<u8, usize> = BTreeMap::new();
    for (at, row) in rows.iter().enumerate() {
        let name = text(member(row, "name")?)?;
        if name != format!("{case}/{}", at + 1) {
            return Err(format!("row {} of {case} is {name}", at + 1));
        }
        for number in row_replayed(row, &held.places).map_err(|error| format!("{name}: {error}"))? {
            *taken.entry(number).or_default() += 1;
        }
    }
    Ok((rows.len(), taken.into_iter().collect()))
}

type Listed = (&'static str, usize, &'static [(u8, usize)]);

const COMMAND_CASES: [Listed; 9] = [
    ("command_arguments", 2, &[(21, 1)]),
    ("command_bands", 2, &[(1, 1)]),
    ("command_batches", 2, &[]),
    ("command_cases", 2, &[]),
    ("command_compare", 3, &[(16, 2)]),
    ("command_identity", 2, &[]),
    ("command_inventory", 2, &[(16, 1), (17, 1)]),
    (
        "command_judge",
        5,
        &[(4, 4), (16, 4), (17, 4), (18, 4), (19, 4), (21, 4)],
    ),
    ("command_record", 10, &[(16, 3), (17, 1)]),
];

const COMMAND_CASE: &str = "the_tool_started_by_its_command_line_gives_each_recorded_result";

#[test]
fn the_tool_started_by_its_command_line_gives_each_recorded_result() {
    LazyLock::force(&BUILT);
    if !alone(COMMAND_CASE) {
        return;
    }
    let found: Vec<(&str, Checked<Tally>)> = COMMAND_CASES
        .iter()
        .map(|(case, _, _)| (*case, replayed(case, &case_rows(case))))
        .collect();
    let listed: Vec<(&str, Checked<Tally>)> = COMMAND_CASES
        .iter()
        .map(|(case, count, taken)| (*case, Ok((*count, taken.to_vec()))))
        .collect();
    assert_eq!(found, listed);
}

/// A row of seam `command` whose recorded exit status or standard output is another row's fails
/// the replay at that row with the status or the line the started tool gave.
#[test]
fn a_command_row_whose_recorded_result_is_altered_fails_the_replay() {
    LazyLock::force(&BUILT);
    if !alone("a_command_row_whose_recorded_result_is_altered_fails_the_replay") {
        return;
    }
    let case = "command_cases";
    let rows = case_rows(case);
    let (printed, refused) = (rows[0], rows[1]);
    assert_eq!(text(member(printed, "seam").unwrap()), Ok("command"));
    assert_eq!(count(member(printed, "exit").unwrap()), Ok(0));
    let exit = with(printed, &[("exit", member(refused, "exit").unwrap())]);
    let error = refusal(replayed(case, &[&exit, refused]));
    assert!(
        error.starts_with(&format!("{case}/1: the exit status is 0, recorded 2")),
        "{error}"
    );
    let stdout = with(printed, &[("stdout", member(refused, "stdout").unwrap())]);
    let error = refusal(replayed(case, &[&stdout, refused]));
    assert!(
        error.starts_with(&format!("{case}/1: standard output: line 1 is")),
        "{error}"
    );
}

/// `replays` makes one test for each listed case of seam `library`: the case's rows replay, in
/// their count, and the stated differences they take are the listed numbers, each with the count
/// of rows that take it. [`LIBRARY_CASES`] lists the same cases with their counts.
macro_rules! replays {
    ($($name:ident: $case:literal, $count:literal, [$(($number:literal, $rows:literal)),*];)*) => {
        const LIBRARY_CASES: &[(&str, usize)] = &[$(($case, $count)),*];
        $(
            #[test]
            fn $name() {
                if !alone(stringify!($name)) {
                    return;
                }
                assert_eq!(replayed($case, &case_rows($case)), Ok(($count, vec![$(($number, $rows)),*])));
            }
        )*
    };
}

replays! {
    rows_of_a_budget_of_a_profiles_summed_weight_runs_it_as_one_batch_in_the_one_file_form: "test_a_budget_of_a_profiles_summed_weight_runs_it_as_one_batch_in_the_one_file_form", 1, [];
    rows_of_a_changed_or_other_kani_installation_is_refused: "test_a_changed_or_other_kani_installation_is_refused", 8, [(4, 6), (16, 6), (17, 6), (18, 6), (19, 6), (21, 6)];
    rows_of_a_judgment_on_the_host_hashes_only_the_provisioned_install: "test_a_judgment_on_the_host_hashes_only_the_provisioned_install", 2, [(14, 1), (16, 1), (17, 1)];
    rows_of_a_package_whose_harnesses_differ_from_the_declaration_is_refused: "test_a_package_whose_harnesses_differ_from_the_declaration_is_refused", 3, [(4, 2), (16, 2), (17, 2), (18, 2), (19, 2), (21, 2)];
    rows_of_a_pr_profile_of_two_batches_is_judged_batch_by_batch_and_its_receipt_binds_both: "test_a_pr_profile_of_two_batches_is_judged_batch_by_batch_and_its_receipt_binds_both", 1, [];
    rows_of_a_pr_run_never_stands_in_for_the_scheduled_domain: "test_a_pr_run_never_stands_in_for_the_scheduled_domain", 5, [(4, 4), (16, 4), (17, 4), (18, 4), (19, 4), (21, 4)];
    rows_of_a_profile_of_several_batches_credits_only_when_every_batch_credits_alone: "test_a_profile_of_several_batches_credits_only_when_every_batch_credits_alone", 88, [(4, 87), (16, 86), (17, 87), (18, 87), (19, 87), (21, 87)];
    rows_of_an_unreadable_listing_or_source_refuses_with_a_report_and_an_uncredited_receipt: "test_an_unreadable_listing_or_source_refuses_with_a_report_and_an_uncredited_receipt", 1, [];
    rows_of_cargo_configuration_that_shapes_the_build_is_refused: "test_cargo_configuration_that_shapes_the_build_is_refused", 9, [(4, 8), (16, 8), (17, 8), (18, 8), (19, 8), (21, 8)];
    rows_of_cases_prints_each_profiles_harnesses_in_order: "test_cases_prints_each_profiles_harnesses_in_order", 2, [];
    rows_of_complete_runs_credit_the_profile: "test_complete_runs_credit_the_profile", 2, [(4, 1), (16, 1), (17, 1), (18, 1), (19, 1), (21, 1)];
    rows_of_each_profile_runs_in_the_declared_batches_of_its_sorted_harnesses: "test_each_profile_runs_in_the_declared_batches_of_its_sorted_harnesses", 1, [];
    rows_of_each_unusable_or_mismatched_run_is_refused: "test_each_unusable_or_mismatched_run_is_refused", 61, [(4, 60), (16, 60), (17, 60), (18, 60), (19, 60), (21, 60)];
    rows_of_evidence_json_of_another_shape_or_nested_past_the_parser_is_refused_with_a_report: "test_evidence_json_of_another_shape_or_nested_past_the_parser_is_refused_with_a_report", 23, [(1, 5), (4, 22), (16, 22), (17, 15), (18, 22), (19, 22), (21, 22)];
    rows_of_evidence_judged_away_from_its_host_reads_no_install: "test_evidence_judged_away_from_its_host_reads_no_install", 2, [(4, 1), (16, 1), (17, 1), (18, 1), (19, 1), (21, 1)];
    rows_of_evidence_without_the_pins_or_lock_file_a_receipt_binds_is_refused: "test_evidence_without_the_pins_or_lock_file_a_receipt_binds_is_refused", 7, [(4, 6), (16, 6), (17, 6), (18, 6), (19, 6), (21, 6)];
    rows_of_only_the_repository_lse_target_table_is_admitted: "test_only_the_repository_lse_target_table_is_admitted", 19, [(4, 18), (16, 18), (17, 18), (18, 18), (19, 18), (21, 18)];
    rows_of_pins_that_contradict_the_identity_are_refused_on_and_off_the_host: "test_pins_that_contradict_the_identity_are_refused_on_and_off_the_host", 2, [(4, 1), (16, 1), (17, 1), (18, 1), (19, 1), (21, 1)];
    rows_of_record_refuses_a_record_or_option_it_cannot_judge_and_leaves_the_record: "test_record_refuses_a_record_or_option_it_cannot_judge_and_leaves_the_record", 73, [(1, 4)];
    rows_of_the_comparison_accepts_only_a_dropped_successful_unwinding_assertion: "test_the_comparison_accepts_only_a_dropped_successful_unwinding_assertion", 18, [(16, 4)];
    rows_of_the_comparison_reads_the_two_runs_the_lane_recorded: "test_the_comparison_reads_the_two_runs_the_lane_recorded", 17, [(2, 1), (16, 14)];
    rows_of_the_cut_follows_the_weights_and_a_run_of_another_cut_is_refused: "test_the_cut_follows_the_weights_and_a_run_of_another_cut_is_refused", 1, [];
    rows_of_the_inventory_command_refuses_a_listing_of_another_shape_or_with_a_contract_harness: "test_the_inventory_command_refuses_a_listing_of_another_shape_or_with_a_contract_harness", 24, [(1, 1), (14, 4), (16, 1), (17, 10)];
    rows_of_the_judgment_refuses_a_kani_use_the_source_rule_refuses: "test_the_judgment_refuses_a_kani_use_the_source_rule_refuses", 1, [];
    rows_of_the_judgment_takes_the_cbmc_version_from_the_identified_kani: "test_the_judgment_takes_the_cbmc_version_from_the_identified_kani", 8, [(4, 4), (16, 4), (17, 4), (18, 4), (19, 4), (21, 4)];
    rows_of_the_pr_profile_keeps_its_declared_files_and_its_receipt_shape: "test_the_pr_profile_keeps_its_declared_files_and_its_receipt_shape", 2, [(4, 1), (16, 1), (17, 1), (18, 1), (19, 1), (21, 1)];
    rows_of_boundary_a_manifest_that_configures_kani: "boundary_a_manifest_that_configures_kani", 3, [(4, 2), (16, 2), (17, 2), (18, 2), (19, 2), (21, 2)];
    rows_of_boundary_a_kani_name_outside_the_source_rule: "boundary_a_kani_name_outside_the_source_rule", 4, [(4, 3), (16, 3), (17, 3), (18, 3), (19, 3), (21, 3)];
    rows_of_boundary_a_declaration_the_loader_refuses: "boundary_a_declaration_the_loader_refuses", 9, [(3, 1), (16, 2), (17, 1), (20, 1), (21, 3)];
    rows_of_boundary_an_installation_identity_refuses: "boundary_an_installation_identity_refuses", 4, [];
    rows_of_boundary_an_identity_the_judgment_refuses: "boundary_an_identity_the_judgment_refuses", 6, [(4, 5), (16, 5), (17, 5), (18, 5), (19, 5), (21, 5)];
    rows_of_boundary_the_lane_runs_its_commands_in_order: "boundary_the_lane_runs_its_commands_in_order", 33, [(4, 3), (16, 16), (17, 4), (18, 3), (19, 3), (21, 3)];
    rows_of_boundary_an_evidence_directory_that_is_absent: "boundary_an_evidence_directory_that_is_absent", 5, [(2, 3), (15, 1)];
}

/// The head names the commit and the blob of the Python file that the rows were recorded from,
/// every row names that blob, and the rows' cases with their counts are the listed ones, so a row
/// or a case that leaves the document fails this case as well as its own.
#[test]
fn the_document_names_its_recording_and_holds_the_listed_cases() {
    let recorded_text = include_str!("replay_recorded.json");
    for local in ["/home/", "/data/", "amzn2023"] {
        assert_eq!(
            recorded_text.find(local),
            None,
            "the byte offset of {local} in the recording"
        );
    }
    assert_eq!(text(member(head(), "commit").unwrap()), Ok(COMMIT));
    let scripts = object(member(head(), "scripts").unwrap()).unwrap();
    assert_eq!(
        text(member(scripts, "scripts/judge-kani.py").unwrap()),
        Ok(SCRIPT)
    );
    let mut held: BTreeMap<&str, usize> = BTreeMap::new();
    for row in rows() {
        assert_eq!(text(member(row, "script").unwrap()), Ok(SCRIPT));
        *held
            .entry(text(member(row, "case").unwrap()).unwrap())
            .or_default() += 1;
    }
    let listed: BTreeMap<&str, usize> = LIBRARY_CASES
        .iter()
        .copied()
        .chain(COMMAND_CASES.iter().map(|(case, count, _)| (*case, *count)))
        .collect();
    assert_eq!(held, listed);
    assert_eq!(held.values().sum::<usize>(), 475);
}

fn with(row: &Object, changes: &[(&str, &Value)]) -> Object {
    let mut altered = row.clone();
    for (key, value) in changes {
        altered.insert(*key, (*value).clone());
    }
    altered
}

fn refusal(replayed: Checked<Tally>) -> String {
    replayed.expect_err("the altered rows replay")
}

#[test]
fn the_runner_refuses_no_rows_a_missing_row_a_missing_output_and_another_provenance() {
    if !alone("the_runner_refuses_no_rows_a_missing_row_a_missing_output_and_another_provenance") {
        return;
    }
    let case = "test_cases_prints_each_profiles_harnesses_in_order";
    let rows = case_rows(case);
    assert_eq!(replayed(case, &rows), Ok((2, Vec::new())));
    assert_eq!(
        refusal(replayed(case, &[])),
        format!("the document holds no row of {case}")
    );
    assert_eq!(
        refusal(replayed(case, &rows[1..])),
        format!("row 1 of {case} is {case}/2")
    );
    let mut silent = rows[0].clone();
    silent.remove("stderr");
    assert_eq!(
        refusal(replayed(case, &[&silent, rows[1]])),
        format!("{case}/1: the recorded object holds no stderr")
    );
    let other = Value::String("0".repeat(40).into());
    let foreign = with(rows[0], &[("script", &other)]);
    assert_eq!(
        refusal(replayed(case, &[&foreign, rows[1]])),
        format!("{case}/1: the row was recorded from another blob than {SCRIPT}")
    );
}

#[test]
fn a_row_whose_recorded_verdict_is_altered_fails_the_replay() {
    if !alone("a_row_whose_recorded_verdict_is_altered_fails_the_replay") {
        return;
    }
    let case = "boundary_an_identity_the_judgment_refuses";
    let rows = case_rows(case);
    let (refused, credited) = (rows[1], rows[5]);
    assert_eq!(count(member(credited, "exit").unwrap()), Ok(0));
    let two = json::parse("2").expect("a number");
    let mut altered = rows.clone();
    let exit = with(credited, &[("exit", &two)]);
    altered[5] = &exit;
    let error = refusal(replayed(case, &altered));
    assert!(
        error.starts_with(&format!("{case}/6: the exit status is 0, recorded 2")),
        "{error}"
    );
    let verdict = with(credited, &[("stdout", member(refused, "stdout").unwrap())]);
    altered[5] = &verdict;
    let error = refusal(replayed(case, &altered));
    assert!(
        error.starts_with(&format!("{case}/6: standard output: line 1 is")),
        "{error}"
    );
}

/// A refusing row whose recorded result is replaced by the crediting result of the same evidence
/// fails the replay at that row: the tool still refuses.
#[test]
fn a_row_whose_recorded_refusal_is_removed_fails_the_replay() {
    if !alone("a_row_whose_recorded_refusal_is_removed_fails_the_replay") {
        return;
    }
    let case = "boundary_an_identity_the_judgment_refuses";
    let rows = case_rows(case);
    let (refused, credited) = (rows[1], rows[5]);
    assert_eq!(count(member(refused, "exit").unwrap()), Ok(2));
    let changes: Vec<(&str, &Value)> = ["exit", "stdout", "stderr", "written"]
        .into_iter()
        .map(|key| (key, member(credited, key).unwrap()))
        .collect();
    let removed = with(refused, &changes);
    let error = refusal(replayed(case, &[rows[0], &removed]));
    assert!(
        error.starts_with(&format!("{case}/2: the exit status is 2, recorded 0")),
        "{error}"
    );
}

/// The tool writes its documents with the mode its umask leaves, and the rows record the modes
/// of a umask of 022. A caller under a umask of 077 replays the same rows.
#[test]
fn the_rows_replay_under_a_caller_whose_umask_is_077() {
    LazyLock::force(&BUILT);
    if !alone("the_rows_replay_under_a_caller_whose_umask_is_077") {
        return;
    }
    let cases: [Listed; 2] = [
        (
            "test_complete_runs_credit_the_profile",
            2,
            &[(4, 1), (16, 1), (17, 1), (18, 1), (19, 1), (21, 1)],
        ),
        (
            "command_judge",
            5,
            &[(4, 4), (16, 4), (17, 4), (18, 4), (19, 4), (21, 4)],
        ),
    ];
    for (case, count, taken) in cases {
        let found = masked(0o077, || replayed(case, &case_rows(case)));
        assert_eq!(found, Ok((count, taken.to_vec())), "{case}");
    }
}

#[test]
fn an_executable_entry_starts_while_a_child_forked_during_its_write_lives() {
    let scratch = Scratch::new("kani-replay-writer");
    let root = scratch.0.to_str().expect("a UTF-8 scratch path");
    let places = Places::at(format!("{root}/base"), format!("{root}/top"), String::new());
    let script = Entry::File {
        mode: 0o755,
        bytes: b"#!/bin/sh\nexit 7\n".to_vec(),
    };
    let edits = BTreeMap::from([
        ("base".to_owned(), Some(Entry::Directory)),
        ("base/stand-in".to_owned(), Some(script)),
    ]);
    let mut held = Vec::new();
    placed(&edits, &places, &mut |path, bytes, mode| {
        install_beside(path, bytes, mode, || held.push(Holder::forked()))
    });
    let started = Command::new(format!("{root}/base/stand-in"))
        .stdin(Stdio::null())
        .status();
    assert_eq!(held.len(), 1, "the entry's write forks one holder");
    for holder in held {
        holder.released();
    }
    assert_eq!(started.map(|status| status.code()).ok(), Some(Some(7)));
}

/// A `GIT_DIR` in the test run's environment names another repository to each Git child that
/// inherits it. [`alone`] removes `GIT_DIR` from the environment before rerunning each case.
#[test]
fn a_git_dir_of_the_runner_reaches_no_row() {
    LazyLock::force(&BUILT);
    for name in ["rows_of_complete_runs_credit_the_profile", COMMAND_CASE] {
        passes_under(
            module_path!(),
            name,
            &["GIT_DIR=/nonexistent/elsewhere.git"],
        );
    }
}

#[test]
fn the_rows_replay_below_a_temporary_directory_whose_name_holds_a_space() {
    LazyLock::force(&BUILT);
    let scratch = Scratch::new("kani-replay-space");
    let spaced = scratch.0.join("a b");
    DirBuilder::new()
        .mode(0o700)
        .create(&spaced)
        .expect("the directory is made");
    let setting = format!("TMPDIR={}", spaced.display());
    for name in ["rows_of_complete_runs_credit_the_profile", COMMAND_CASE] {
        passes_under(module_path!(), name, &[&setting]);
    }
}

#[test]
fn stated_takes_each_difference_of_a_blob_from_its_caller_and_a_place_notes_the_causes_of_each_blob_read()
 {
    let places = Places::at("/base".to_owned(), "/top".to_owned(), "0".repeat(40));
    let named = |wanted: u8| {
        let mut names = BLOBS.iter().filter(|(_, (_, causes))| *causes == wanted);
        names.next().map(|(name, _)| name.as_str())
    };
    let kept = named(0).expect("a blob no form changes");
    let (argued, listed) = (named(1).expect("a command"), named(2).expect("a listing"));
    places.blob(kept).unwrap();
    assert_eq!(places.causes.get(), 0, "{kept}");
    places.blob(argued).unwrap();
    assert_eq!(places.causes.get(), 1, "{argued}");
    places.blob(kept).unwrap();
    assert_eq!(places.causes.get(), 1, "{kept}");
    places.blob(listed).unwrap();
    assert_eq!(places.causes.get(), 3, "{listed}");
    assert!(
        named(15).is_some(),
        "a receipt binds a command, a listing, the two proof sources and the declaration"
    );
    let rows = case_rows("command_arguments");
    let row = rows.first().expect("a row");
    for (causes, expected) in [
        (0, &[][..]),
        (1, &[LIBRARY][..]),
        (2, &[KEYED][..]),
        (3, &[LIBRARY, KEYED][..]),
        (4, &[NAMED][..]),
        (7, &[LIBRARY, KEYED, NAMED][..]),
        (8, &[COUNTED][..]),
    ] {
        let recorded = recorded(row, &places).unwrap();
        let (_, taken) = stated(row, &places, &State::new(), recorded, causes).unwrap();
        assert_eq!(taken, expected, "{causes}");
    }
}

#[test]
fn a_recorded_listing_under_the_library_s_root_takes_the_two_proved_sources_as_its_keys() {
    let recorded = format!("{ROOT_KEY}\"a::one\", \"b::two\", \"c::three\"]}}}}");
    let [one, other] = PROVED;
    assert_eq!(
        keyed_form(&recorded),
        Some(format!(
            "{{\"standard-harnesses\": {{\"{one}\": [\"a::one\"], \"{other}\": [\"b::two\", \
             \"c::three\"]}}}}"
        ))
    );
    for kept in [
        "{\"standard-harnesses\": {\"f\": [\"extra::proof\"]}}",
        "{\"standard-harnesses\": []}",
    ] {
        assert_eq!(keyed_form(kept), None, "{kept}");
    }
    let top = object(member(head(), "top").unwrap()).unwrap();
    let mut proved: Vec<&str> = top
        .iter()
        .filter(|(_, content)| {
            text(content).is_ok_and(|content| content.contains(concat!("kani", "::", "proof")))
        })
        .map(|(name, _)| name.to_str().expect("a UTF-8 path"))
        .collect();
    proved.sort_unstable();
    assert_eq!(proved, PROVED);
}

#[test]
fn the_replay_names_each_fixture_proof_after_a_harness_the_keyed_listing_holds_under_its_source() {
    let top = object(member(head(), "top").unwrap()).unwrap();
    let listings: Vec<Value> = BLOBS
        .values()
        .filter_map(|(content, causes)| match content {
            Content::Text(listing) if causes & 2 != 0 && listing.starts_with('{') => {
                json::parse_unique(listing).ok()
            }
            _ => None,
        })
        .collect();
    assert!(!listings.is_empty(), "the document holds a keyed listing");
    for (source, from, to) in PROOFS {
        let recorded = text(member(top, source).unwrap()).unwrap();
        assert_eq!(recorded.matches(concat!("kani", "::", "proof")).count(), 1);
        assert_eq!(recorded.matches(&format!("fn {from}(")).count(), 1);
        let named = named_form(source, recorded).expect("the source is renamed");
        assert_eq!(named, recorded.replace(from, to));
        let held = listings.iter().filter(|listing| {
            let files = object(listing)
                .and_then(|listing| member(listing, "standard-harnesses"))
                .and_then(object);
            files.is_ok_and(|files| {
                files.get(source).is_some_and(|names| {
                    list(names).is_ok_and(|names| {
                        names.iter().any(|name| {
                            text(name).is_ok_and(|name| name.rsplit("::").next() == Some(to))
                        })
                    })
                })
            })
        });
        assert!(held.count() >= 10, "{source}: {to}");
    }
    assert_eq!(
        named_form("crates/kestrike/src/lib.rs", "fn the_cap_holds() {}"),
        None
    );
}
