//! `check` holds the committed inventory, registry and catalog to each other and to the sources under the
//! checkout's top. It loads the declared inventory and the registry at its baseline; a refusal of the load
//! is the one problem, since every rule reads what the load returns. Then each rule runs in the order of
//! [`RULES`] and returns its problems, a fault of a rule being the one problem `unexpected <words>`.
//!
//! The rules read the checkout's files whole, and the measure tick's rule starts `git ls-files` under
//! the top: the starter trusts the checkout it names.
//!
//! [`Keepers`] answers the receipt verifier's admission, from the lists and the source forms these
//! rules hold, which test targets of the kernel package keep a unit test.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::mem::take;
use std::num::NonZero;
use std::ops::Range;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::OpenOptionsExt;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};
use std::thread;

use regex::Regex;
use sha2::{Digest, Sha256};

use super::command::{
    STREAM_FAILED, TOOL, UNKNOWN_DAY, answered, day_of, load_documents, local_day, written,
};
use super::input::read_plain_walked;
use super::inventory::check_catalog;
use super::registry::QUARANTINE;
use super::samples::text_list;
use super::{Day, Error, READ_BYTES, Registry, cited_tests, policy_gaps};
use crate::args::{Kind, Opt, Prefixes, Reader};
use crate::classes::{SPACE, WORD, compiled};
use crate::control_text::cfg_value;
use crate::json::{self, Value};
use crate::python;
use crate::rust_tokens::{self, Bracket, Entry, Kind as Token, Tokens};
use crate::text::{Text, text};

const HELP: &str = concat!(
    "usage: select-tests check [-h]\n\n",
    "Check the committed inventory, registry and catalog against each other and\n",
    "against the crates' sources.\n\n",
    "Each problem is one line `select-tests: <problem>` on standard error, and a\n",
    "run with a problem exits 2. Behind the problems, each flaky-quarantine row of\n",
    "the registry that has a policy gap on the local day is one line\n",
    "`select-tests: policy gap: <cfg> <target>: <gap>` on standard error. Where the\n",
    "local day cannot be read and the registry holds such a row, the one gap line\n",
    "is `select-tests: policy gap: the local day is unknown`. A gap line leaves the\n",
    "exit as it is: a run with gap lines and no problem exits 0, and it passes. A\n",
    "run with no problem and no gap writes nothing and exits 0. A run whose write\n",
    "of these lines fails exits 120.\n\n",
    "optional arguments:\n",
    "  -h, --help  show this help message and exit\n",
);

const OPTIONS: [Opt; 1] = [Opt {
    names: &["-h", "--help"],
    kind: Kind::Help,
}];

/// The inputs every rule reads: the declared inventory and the registry as the selector loads them, and
/// the committed inventory and catalog as their files hold them.
pub(super) struct Loaded<'a> {
    pub top: &'a Path,
    pub declared: Value,
    pub registry: Registry,
    pub committed: Value,
    pub catalog: Value,
    pub exempt: Exempt,
    pub wraps: OnceCell<bool>,
    pub dropped: OnceCell<Vec<Dropped>>,
}

type Rule = fn(&Loaded) -> Result<Vec<Text>, Error>;

pub(super) const RULES: &[Rule] = &[
    registry_causes,
    miri_classes,
    put_census,
    cell_rows,
    torn_row_record,
    loom_keys,
    measure_tick,
    worker_witnesses,
    asan_entry,
    real_native_chain,
    native_chain_judges,
    net_unit_cited,
    failover_unit_cited,
    host_cited,
    outside_keepers,
    unread_modules,
    root_keeper,
    storage_unit_cited,
    cell_unit_cited,
    laid_roots,
    plant_targets,
    super::samples::sampled_rows,
    super::samples::sampled_runs,
    super::catalog_form::catalog_form,
];

pub(super) fn command(
    top: &Path,
    args: &[OsString],
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> u8 {
    let reader = Reader::new(
        "select-tests check",
        "usage: select-tests check [-h]",
        HELP,
        Prefixes::Select,
        &OPTIONS,
    );
    if let Err(exit) = answered(reader.parse(args), out, err) {
        return exit;
    }
    let (problems, gaps) = findings(top, day_of(&local_day()).ok());
    let code = if problems.is_empty() { 0 } else { 2 };
    let lines: String = problems
        .iter()
        .map(|problem| format!("{TOOL}: {problem}\n"))
        .chain(
            gaps.iter()
                .map(|gap| format!("{TOOL}: policy gap: {gap}\n")),
        )
        .collect();
    if lines.is_empty() {
        return 0;
    }
    written(err, &lines).map_or(STREAM_FAILED, |()| code)
}

pub(super) fn findings(top: &Path, day: Option<Day>) -> (Vec<Text>, Vec<Text>) {
    let loaded = match load(top) {
        Ok(loaded) => loaded,
        Err(error) => return (vec![problem_of(&error)], Vec::new()),
    };
    let mut problems = Vec::new();
    for rule in RULES {
        match rule(&loaded) {
            Ok(found) => problems.extend(found),
            Err(error) => {
                // Four rules read the placement sources, and each returns the fault of a failed read.
                let fault = problem_of(&error);
                if !problems.contains(&fault) {
                    problems.push(fault);
                }
            }
        }
    }
    let gaps = gaps(&loaded.registry, day, &mut problems);
    (problems, gaps)
}

fn gaps(registry: &Registry, day: Option<Day>, problems: &mut Vec<Text>) -> Vec<Text> {
    let mut gaps = Vec::new();
    let quarantined = |row: &&super::Row| row.class() == QUARANTINE;
    for row in registry.rows().iter().filter(quarantined) {
        let Some(day) = day else {
            return vec![Text::from(UNKNOWN_DAY)];
        };
        let super::Key { cfg, target, .. } = row.key();
        match policy_gaps([row], day) {
            Ok(found) => gaps.extend(
                found
                    .into_iter()
                    .map(|gap| text!(cfg, " ", target, ": ", gap)),
            ),
            Err(error) => problems.push(problem_of(&error)),
        }
    }
    gaps
}

fn problem_of(error: &Error) -> Text {
    match error {
        Error::Refused(refusal) => refusal.reason().clone(),
        Error::Fault(words) => text!("unexpected ", words),
    }
}

/// `load` reads the committed inventory, registry and catalog through [`read_plain_walked`], so a rule
/// judges each file's bytes with its control sequences as they stand.
fn load(top: &Path) -> Result<Loaded<'_>, Error> {
    let loaded = load_documents(top, read_plain_walked)?;
    check_catalog(&loaded.committed, &loaded.catalog)?;
    Ok(Loaded {
        top,
        declared: loaded.declared,
        registry: loaded.registry,
        committed: loaded.committed,
        catalog: loaded.catalog,
        exempt: Exempt::default(),
        wraps: OnceCell::new(),
        dropped: OnceCell::new(),
    })
}

fn document(path: &Path) -> Result<Value, Error> {
    let text = source(path)?;
    json::parse_unique(&text).map_err(|error| match error {
        json::UniqueError::Syntax(error) => {
            fault(format!("{}: {}", path.display(), error.reason()))
        }
        repeated @ json::UniqueError::Repeated(..) => {
            fault(format!("{}: {repeated}", path.display()))
        }
    })
}

pub(super) fn fault(words: String) -> Error {
    Error::Fault(Text::from(words))
}

/// `source` rejects a symbolic link in the final component of `path`. It reads the file once in
/// Python-style text mode: `\r\n` and `\r` become `\n`. It returns an `Error::Fault` that names `path`
/// where the open fails, the opened entry is no regular file, it holds more than `READ_BYTES` bytes or it
/// is no UTF-8.
pub(super) fn source(path: &Path) -> Result<String, Error> {
    Ok(crate::text::newlines(read(path)?))
}

fn rust_source(path: &Path) -> Result<String, Error> {
    let text = read(path)?;
    match crate::text::lone_return(&text) {
        Some(line) => Err(fault(format!(
            "{}: line {line}: {}",
            path.display(),
            crate::text::LONE_RETURN
        ))),
        None if text.contains('\r') => Ok(text.replace("\r\n", "\n")),
        None => Ok(text),
    }
}

/// `read` opens `path` once with `O_NOFOLLOW` and returns the bytes of a regular file as the UTF-8
/// they are, with no change to a line ending. It returns an `Error::Fault` that names `path` where
/// the open, the status or the read fails, the opened entry is no regular file, it holds more than
/// `READ_BYTES` bytes or it is no UTF-8.
pub(super) fn read(path: &Path) -> Result<String, Error> {
    let unread = |words: String| fault(format!("{}: {words}", path.display()));
    let mut file = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .map_err(|error| unread(error.to_string()))?;
    let status = file.metadata().map_err(|error| unread(error.to_string()))?;
    if !status.is_file() {
        return Err(unread("no regular file".to_owned()));
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| unread(error.to_string()))?;
    if bytes.len() as u64 > READ_BYTES {
        return Err(unread(format!("over {READ_BYTES} bytes")));
    }
    String::from_utf8(bytes).map_err(|error| unread(error.to_string()))
}

/// `at` returns `Some(value)` for an empty `path` and `None` where a lookup meets a missing key or a
/// value other than an object.
pub(super) fn at<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    path.iter().try_fold(value, |value, key| match value {
        Value::Object(object) => object.get(key),
        _ => None,
    })
}

/// `names` returns the array's UTF-8 strings in order, or an empty vector where `path` does not resolve
/// to an array.
pub(super) fn names(value: &Value, path: &[&str]) -> Vec<String> {
    match at(value, path) {
        Some(Value::Array(items)) => items.iter().filter_map(string).collect(),
        _ => Vec::new(),
    }
}

pub(super) fn string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => text.to_str().map(str::to_owned),
        _ => None,
    }
}

/// `shown` is a registry key's text, or, where it holds a lone surrogate, its `repr` less the two quotes:
/// each surrogate stands as a `\u` escape, so a `::` segment that holds one differs from every source
/// name.
fn shown(text: &Text) -> String {
    text.to_str().map_or_else(
        || {
            let quoted = text.repr();
            quoted[1..quoted.len() - 1].to_owned()
        },
        str::to_owned,
    )
}

fn rows<'a>(loaded: &'a Loaded) -> Vec<(String, String, String, &'a Value)> {
    loaded
        .registry
        .rows()
        .iter()
        .filter_map(|row| {
            let key = row.key();
            let cause = row.object().get("cause")?;
            Some((shown(&key.cfg), shown(&key.target), shown(&key.id), cause))
        })
        .collect()
}

fn list_repr(items: &[impl Clone + Into<Text>]) -> String {
    let items = items
        .iter()
        .map(|item| Value::String(item.clone().into()))
        .collect();
    python::repr(&Value::Array(items))
}

/// `unescaped` reads a Rust string literal's text as the rules compare it: each backslash with the
/// character behind it, a line feed excepted, stands for that character.
fn unescaped(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some(&next)) if next != '\n' => {
                out.push(next);
                chars.next();
            }
            _ => out.push(c),
        }
    }
    out
}

static IGNORE_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"#\[ignore{SPACE}*={SPACE}*"((?:[^"\\]|\\.)*)"\]{SPACE}*(?:#\[[^\]]*\]{SPACE}*)*(?:pub(?:\([^)]*\))?{SPACE}+)?(?:async{SPACE}+)?fn{SPACE}+({WORD}+)"#
    ))
});

static MIRI_IGNORE_ATTRIBUTE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"#\[cfg_attr\({SPACE}*miri,{SPACE}*ignore{SPACE}*={SPACE}*"((?:[^"\\]|\\.)*)"{SPACE}*,?{SPACE}*\)\]{SPACE}*(?:#\[[^\]]*\]{SPACE}*)*(?:pub(?:\([^)]*\))?{SPACE}+)?(?:async{SPACE}+)?fn{SPACE}+({WORD}+)"#
    ))
});

static MIRI_IGNORE: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r"cfg_attr\({SPACE}*miri,{SPACE}*ignore")));

/// `ignores` returns each `(fn name, cause)` pair that `pattern` finds in `text`, the cause unescaped.
fn ignores(pattern: &Regex, text: &str) -> Vec<(String, String)> {
    pattern
        .captures_iter(text)
        .map(|found| (found[2].to_owned(), unescaped(&found[1])))
        .collect()
}

/// `Cause` keeps a registry row's string cause as `Text` and any other JSON value in `Other` by its
/// `repr`; a source cause is always `Text`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Cause {
    Text(String),
    Other(String),
}

impl Cause {
    fn of(value: &Value) -> Self {
        match string(value) {
            Some(text) => Self::Text(text),
            None => Self::Other(python::repr(value)),
        }
    }

    fn shown(&self) -> String {
        match self {
            Self::Text(text) => Text::from(text.as_str()).repr(),
            Self::Other(repr) => repr.clone(),
        }
    }
}

type Pairs = BTreeMap<(String, Cause), usize>;

fn counted(pairs: impl IntoIterator<Item = (String, Cause)>) -> Pairs {
    let mut counts = Pairs::new();
    for pair in pairs {
        *counts.entry(pair).or_default() += 1;
    }
    counts
}

fn excess(more: &Pairs, less: &Pairs) -> Vec<(String, Cause)> {
    let mut found = Vec::new();
    for (pair, &count) in more {
        for _ in less.get(pair).copied().unwrap_or(0)..count {
            found.push(pair.clone());
        }
    }
    found
}

/// `listed` returns the entries of `directory` with each entry's own type, a link read as a link.
fn listed(directory: &Path) -> Result<Vec<(PathBuf, fs::FileType)>, Error> {
    let unread = |error: std::io::Error| fault(format!("{}: {error}", directory.display()));
    let mut found = Vec::new();
    for entry in fs::read_dir(directory).map_err(unread)? {
        let entry = entry.map_err(unread)?;
        let kind = entry.file_type().map_err(unread)?;
        found.push((entry.path(), kind));
    }
    Ok(found)
}

fn rust_file(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.as_encoded_bytes().ends_with(b".rs"))
}

/// `sources` returns the `.rs` paths under `top/crates`, sorted, skipping each entry named `target`.
fn sources(top: &Path) -> Result<Vec<PathBuf>, Error> {
    let mut found = Vec::new();
    let mut pending = vec![top.join("crates")];
    while let Some(directory) = pending.pop() {
        for (path, kind) in listed(&directory)? {
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            if kind.is_dir() {
                pending.push(path);
            } else if rust_file(&path) {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

fn last_segment(id: &str) -> String {
    id.rsplit("::").next().unwrap_or(id).to_owned()
}

/// `registry_causes` compares, as multisets of fn name and cause, the rows of `ordinary`, `loom` and
/// `asan` with the sources' `#[ignore = "..."]` attributes, and the rows of `miri` with the
/// interpreter's conditional ignore attributes plus each plain ignore that an `ordinary` row of
/// `kestrike` repeats, since the interpreter keeps that ignore. For a command registered under both
/// `cell_unit` and `kestrike`, the `kestrike` row represents the single source `#[ignore]` attribute.
fn registry_causes(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let mut problems = Vec::new();
    let (mut source_pairs, mut interpreted) = (Vec::new(), Vec::new());
    for path in sources(loaded.top)? {
        let text = source(&path)?;
        if text.contains("#[ignore") {
            source_pairs.extend(ignores(&IGNORE_ATTRIBUTE, &text));
        }
        if !text.contains("cfg_attr(") {
            continue;
        }
        let found = ignores(&MIRI_IGNORE_ATTRIBUTE, &text);
        if MIRI_IGNORE.find_iter(&text).count() != found.len() {
            let shown = path
                .strip_prefix(loaded.top)
                .unwrap_or(&path)
                .display()
                .to_string();
            problems.push(text!(
                shown,
                " carries cfg_attr",
                "(miri, ignore) attributes without cause text on a test fn"
            ));
        }
        interpreted.extend(found);
    }
    let rows = rows(loaded);
    let kestrike: BTreeSet<(String, Cause)> = rows
        .iter()
        .filter(|(cfg, target, ..)| *cfg == "ordinary" && *target == "kestrike")
        .map(|(_, _, id, cause)| (last_segment(id), Cause::of(cause)))
        .collect();
    let plain = counted(
        source_pairs
            .into_iter()
            .map(|(name, cause)| (name, Cause::Text(cause))),
    );
    let mut effective = counted(
        interpreted
            .into_iter()
            .map(|(name, cause)| (name, Cause::Text(cause))),
    );
    for (pair, count) in &plain {
        if kestrike.contains(pair) {
            *effective.entry(pair.clone()).or_default() += count;
        }
    }
    for (cfg, expected, cfgs) in [
        ("ordinary", &plain, &["ordinary", "loom", "asan"][..]),
        ("miri", &effective, &["miri"][..]),
    ] {
        let registered = counted(
            rows.iter()
                .filter(|(row_cfg, ..)| cfgs.contains(&row_cfg.as_str()))
                .filter(|(row_cfg, target, id, _)| {
                    !(row_cfg == "ordinary" && target == "cell_unit" && cell_command(id))
                })
                .map(|(_, _, id, cause)| (last_segment(id), Cause::of(cause))),
        );
        for (name, cause) in excess(&registered, expected) {
            let shown = cause.shown();
            problems.push(text!(
                cfg,
                ": the registry's cause ",
                shown,
                " of ",
                name,
                " repeats no source ignore attribute"
            ));
        }
        for (name, cause) in excess(expected, &registered) {
            let shown = cause.shown();
            problems.push(text!(
                cfg,
                ": the source ignore attribute of ",
                name,
                " with cause ",
                shown,
                " has no registry row"
            ));
        }
    }
    Ok(problems)
}

fn row_field(loaded: &Loaded, cfg: &str, target: &str, id: &str, field: &str) -> Option<Value> {
    loaded
        .registry
        .rows()
        .iter()
        .find(|row| row.key().cfg == cfg && row.key().target == target && row.key().id == id)
        .and_then(|row| row.object().get(field).cloned())
}

fn miri_classes(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let mut problems = Vec::new();
    for row in loaded.registry.rows() {
        if row.key().cfg != "miri" {
            continue;
        }
        let id = shown(&row.key().id);
        let cause = row.object().get("cause").cloned();
        let twin = |field: &str| {
            let rows = loaded.registry.rows().iter();
            rows.map(|other| (other.key(), other))
                .find(|(key, _)| {
                    key.cfg == "ordinary" && key.target == "kestrike" && key.id == row.key().id
                })
                .and_then(|(_, other)| other.object().get(field).cloned())
        };
        match twin("class") {
            Some(class) => {
                let ordinary_cause = twin("cause");
                if Some(Value::String(Text::from(row.class()))) != Some(class)
                    || cause != ordinary_cause
                {
                    problems.push(text!(
                        "the miri row ",
                        id.as_str(),
                        " takes another class or cause than its ordinary row"
                    ));
                }
            }
            None if !["interpreter-exclusion", "brittle-bound"].contains(&row.class()) => {
                let class = row.class();
                problems.push(text!(
                    "the miri row ",
                    id.as_str(),
                    " is ",
                    class,
                    ", not interpreter-exclusion or brittle-bound"
                ));
            }
            None => {}
        }
    }
    Ok(problems)
}

const PUT_SOURCES: [(&str, &str); 2] = [
    ("net::put_tests::", "net/put_tests.rs"),
    ("net::upload_tests::", "net/upload_tests.rs"),
];

pub(super) fn put_census_problems(
    registry: &[(String, Text, String, String)],
    sources: &[(&str, String)],
) -> Vec<String> {
    let mut rows: Vec<&(String, Text, String, String)> = registry
        .iter()
        .filter(|(cfg, id, ..)| {
            cfg == "ordinary"
                && sources
                    .iter()
                    .any(|(module, _)| id.starts_with(&(*module).into()))
        })
        .collect();
    rows.sort_by(|left, right| left.1.cmp(&right.1));
    let registered: Vec<Text> = rows.iter().map(|row| row.1.clone()).collect();
    let (mut problems, mut source) = (Vec::new(), Vec::new());
    for (module, text) in sources {
        let found = ignores(&IGNORE_ATTRIBUTE, text);
        if text.matches("#[ignore").count() != found.len() {
            problems.push(format!(
                "{module} carries an ignore attribute without cause text on a test fn"
            ));
        }
        source.extend(
            found
                .into_iter()
                .map(|(name, _)| Text::from(format!("{module}{name}"))),
        );
    }
    source.sort();
    if registered != source {
        problems.push(format!(
            "the registry {} and the source {} disagree",
            list_repr(&registered),
            list_repr(&source)
        ));
    }
    for (_, id, class, _) in rows {
        if class != "flaky-quarantine" {
            problems.push(format!(
                "{id} is {class}; an ignored PUT or upload test is flaky-quarantine so the nightly job repeats it"
            ));
        }
    }
    problems
}

fn put_census(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let registry: Vec<(String, Text, String, String)> = loaded
        .registry
        .rows()
        .iter()
        .map(|row| {
            let key = row.key();
            let part = |text: &Text| text.to_str().unwrap_or_default().to_owned();
            (
                part(&key.cfg),
                key.id.clone(),
                row.class().to_owned(),
                part(&key.target),
            )
        })
        .collect();
    let mut texts = Vec::new();
    for (module, path) in PUT_SOURCES {
        texts.push((
            module,
            source(&loaded.top.join("crates/kestrike/src").join(path))?,
        ));
    }
    Ok(put_census_problems(&registry, &texts)
        .into_iter()
        .map(Text::from)
        .collect())
}

const CELL: &str = "storage::device::spdk::hardware_tests::cell::";
const CELL_FILES: [(&str, &str); 5] = [
    ("measure", "measure.rs"),
    ("merge", "merge.rs"),
    ("commands", "commands.rs"),
    ("binding::kinds", "binding/kinds.rs"),
    (
        "plan_tests::composed::measure",
        "plan_tests/composed/measure.rs",
    ),
];

fn cell_cases() -> Vec<String> {
    let mut cases = vec![
        format!("{CELL}measure::measure"),
        format!("{CELL}measure::built_at_the_shipped_tick"),
        format!("{CELL}merge::merge"),
        format!("{CELL}plan_tests::composed::measure::measure"),
    ];
    cases.extend(
        ["owner", "start", "stop", "fill", "check"].map(|case| format!("{CELL}commands::{case}")),
    );
    cases.extend(
        ["measure", "owner", "start", "stop"].map(|case| format!("{CELL}binding::kinds::{case}")),
    );
    cases.extend(
        [
            "prepare", "start", "owner", "fill", "kill", "reuse", "check", "loop", "blank",
            "return",
        ]
        .map(|case| format!("{CELL}binding::kinds::gated_{case}")),
    );
    cases
}

fn cell_rows(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let required: BTreeSet<(String, String, String)> = cell_cases()
        .into_iter()
        .flat_map(|case| {
            [
                ("miri", "kestrike"),
                ("ordinary", "kestrike"),
                ("ordinary", "cell_unit"),
            ]
            .map(|(cfg, target)| (cfg.to_owned(), target.to_owned(), case.clone()))
        })
        .collect();
    let cell: Vec<_> = rows(loaded)
        .into_iter()
        .filter(|(_, _, id, _)| id.contains("::hardware_tests::cell::"))
        .collect();
    let listed: BTreeSet<(String, String, String)> = cell
        .iter()
        .map(|(cfg, target, id, _)| ((*cfg).to_owned(), (*target).to_owned(), (*id).to_owned()))
        .collect();
    let mut problems = Vec::new();
    for (cfg, target, id) in required.difference(&listed) {
        problems.push(text!(
            "the cell commands' registry lacks the ",
            cfg,
            " row of ",
            id,
            " in ",
            target
        ));
    }
    for (cfg, target, id) in listed.difference(&required) {
        problems.push(text!(
            "the cell commands' registry holds the ",
            cfg,
            " row of ",
            id,
            " in ",
            target,
            ", which is no cell command"
        ));
    }
    let directory = loaded
        .top
        .join("crates/kestrike/src/storage/device/spdk/hardware_tests/cell");
    for (cfg, target, id, cause) in &cell {
        let class = row_field(loaded, cfg, target, id, "class");
        if class != Some(Value::String(Text::from("cell-privileged"))) {
            problems.push(text!(
                "the cell commands' ",
                *cfg,
                " row of ",
                *id,
                " in ",
                *target,
                " is not cell-privileged"
            ));
        }
        let Some((module, name)) = id.get(CELL.len()..).and_then(|rest| rest.rsplit_once("::"))
        else {
            problems.push(text!(
                "the cell commands' ",
                *cfg,
                " row of ",
                *id,
                " in ",
                *target,
                " names no module"
            ));
            continue;
        };
        let Some((_, file)) = CELL_FILES.iter().find(|(held, _)| *held == module) else {
            problems.push(text!(
                "the cell commands' ",
                *cfg,
                " row of ",
                *id,
                " in ",
                *target,
                " names no module file"
            ));
            continue;
        };
        let text = source(&directory.join(file))?;
        let own: Vec<String> = ignores(&IGNORE_ATTRIBUTE, &text)
            .into_iter()
            .filter(|(found, _)| found == name)
            .map(|(_, cause)| cause)
            .collect();
        if own.len() != 1 || Cause::Text(own[0].clone()) != Cause::of(cause) {
            problems.push(text!(
                "the cell commands' ",
                *cfg,
                " row of ",
                *id,
                " in ",
                *target,
                " does not repeat its fn's one ignore cause"
            ));
        }
    }
    Ok(problems)
}

fn records<'a>(loaded: &'a Loaded) -> &'a [Value] {
    match at(&loaded.catalog, &["records"]) {
        Some(Value::Array(records)) => records,
        _ => &[],
    }
}

fn torn_row_record(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let case = "cycles::torn_row_units_expose_no_entry_on_seeds_1_8_and_11";
    let record = "warm-cycles-expose-no-entry-of-a-torn-row-unit";
    let mut problems = Vec::new();
    let one = strings_value(&[case]);
    let rows = match at(&loaded.declared, &["qualified", "long-run", "rows"]) {
        Some(Value::Array(rows)) => rows.as_slice(),
        _ => &[],
    };
    let row = rows
        .iter()
        .find(|row| at(row, &["id"]).and_then(string).as_deref() == Some("torn-row-units"));
    if row.is_none_or(|row| !same(at(row, &["tests"]), &one)) {
        problems.push(text!(
            "the row torn-row-units of the lane long-run holds other tests than ",
            case
        ));
    }
    let naming: Vec<&Value> = records(loaded)
        .iter()
        .filter(|item| {
            names(item, &["tests"]).iter().any(|test| test == case)
                || at(item, &["id"]).and_then(string).as_deref() == Some(record)
        })
        .collect();
    let alone = match naming.as_slice() {
        [item] => {
            at(item, &["id"]).and_then(string).as_deref() == Some(record)
                && at(item, &["job"]).and_then(string).as_deref() == Some("long-run")
                && same(at(item, &["tests"]), &one)
        }
        _ => false,
    };
    if !alone {
        problems.push(text!(
            "the catalog's records that name ",
            case,
            " are other than the one record ",
            record,
            " of the job long-run"
        ));
    }
    Ok(problems)
}

fn members(value: Option<&Value>) -> Option<Vec<(&Text, &Value)>> {
    match value {
        Some(Value::Object(object)) => {
            Some(object.iter().map(|(key, value)| (key, value)).collect())
        }
        _ => None,
    }
}

pub(super) fn entries<'a>(value: &'a Value, path: &[&str]) -> Vec<(&'a Text, &'a Value)> {
    members(at(value, path)).unwrap_or_default()
}

static MOD_OR_FN: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"(?:\A|[^\p{{L}}\p{{N}}_])(?:mod|fn){SPACE}+({WORD}+)"
    ))
});

fn names_of(top: &Path, krate: &str) -> Result<BTreeSet<String>, Error> {
    let root = top.join("crates").join(krate).join("src");
    let mut names = BTreeSet::new();
    let mut pending = vec![root.clone()];
    while let Some(directory) = pending.pop() {
        for (path, kind) in listed(&directory)? {
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            if !rust_file(&path) {
                continue;
            }
            let relative = path.strip_prefix(&root).unwrap_or(&path).with_extension("");
            names.extend(
                relative
                    .iter()
                    .map(|part| part.to_string_lossy().into_owned()),
            );
            let text = source(&path)?;
            names.extend(
                MOD_OR_FN
                    .captures_iter(&text)
                    .map(|found| found[1].to_owned()),
            );
        }
    }
    Ok(names)
}

fn loom_keys(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let mut problems = Vec::new();
    let mut held: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (module, declared) in entries(&loaded.declared, &["loom"]) {
        let module = module.to_str().unwrap_or_default();
        let target = at(declared, &["target"])
            .and_then(string)
            .unwrap_or_default();
        let crates: Vec<&Text> = entries(&loaded.declared, &["ordinary"])
            .into_iter()
            .filter(|(_, crate_entry)| names(crate_entry, &["targets"]).contains(&target))
            .map(|(name, _)| name)
            .collect();
        let [krate] = crates[..] else {
            problems.push(text!(
                "loom module ",
                module,
                "'s target ",
                target,
                " is held by ",
                crates.len().to_string(),
                " crates, not one"
            ));
            continue;
        };
        let krate = krate.to_str().unwrap_or_default().to_owned();
        if target != krate.replace('-', "_") {
            problems.push(text!(
                "loom module ",
                module,
                "'s target ",
                target,
                " is another target than the library's of crate ",
                krate.as_str(),
                ", which the Loom lane runs alone"
            ));
        }
        if !held.contains_key(&krate) {
            held.insert(krate.clone(), names_of(loaded.top, &krate)?);
        }
        let key = Text::from(format!("::{module}::"));
        for test in text_list(at(declared, &["tests"])) {
            if !text!("::", test).contains(&key) {
                problems.push(text!(
                    "loom module ",
                    module,
                    " declares ",
                    test,
                    ", which lies outside the module"
                ));
            }
        }
        let holders: Vec<String> = held[&krate]
            .iter()
            .filter(|name| name.contains(module))
            .cloned()
            .collect();
        if holders != [module] {
            problems.push(text!(
                "loom module ",
                module,
                "'s key is held by the names ",
                list_repr(&holders),
                " of crate ",
                krate.as_str()
            ));
        }
    }
    let crates: Vec<&String> = held.keys().collect();
    if crates != ["kept-threads", "kestrike"] {
        problems.push(text!(
            "the loom modules lie in crates ",
            list_repr(&crates.into_iter().cloned().collect::<Vec<_>>()),
            ", not kestrike and kept-threads"
        ));
    }
    Ok(problems)
}

const CELL_DIRECTORY: &str = "crates/kestrike/src/storage/device/spdk/hardware_tests/cell/";
/// The directory of the tool `baseline-executor`. Each file of it may name the measure tick's variable,
/// and its `environment.rs`, which sets the variable on the one build of a baseline's executor, must:
/// a setter that no longer names it would build that executor at the test build's tick.
const BASELINE_TOOL: &str = "crates/kestrike-tools/src/tools/baseline_executor/";
const WARM: &str = "crates/kestrike/src/storage/volume/warm.rs";

/// `tracked` lists Git-tracked paths under `top`. Git inherits the caller's environment except for
/// `GIT_` variables and reads global and system configuration from `/dev/null`, so only the checkout's
/// own configuration reaches the listing.
fn tracked(top: &Path) -> Result<Vec<OsString>, Error> {
    let mut environ: crate::environ::Environ = std::env::vars_os()
        .filter(|(name, _)| !name.to_string_lossy().starts_with("GIT_"))
        .collect();
    environ.push(("GIT_CONFIG_GLOBAL".into(), "/dev/null".into()));
    environ.push(("GIT_CONFIG_SYSTEM".into(), "/dev/null".into()));
    let args: [&std::ffi::OsStr; 4] = [
        "-C".as_ref(),
        top.as_os_str(),
        "ls-files".as_ref(),
        "-z".as_ref(),
    ];
    let environ = crate::tools::record_places::top::bounded(top, &environ).map_err(fault)?;
    let output = crate::git::output(&environ, &args)
        .map_err(|error| fault(format!("git ls-files: {error}")))?;
    if !output.status.success() {
        return Err(fault(format!("git ls-files exited {}", output.status)));
    }
    Ok(output
        .stdout
        .split(|&byte| byte == 0)
        .filter(|path| !path.is_empty())
        .map(|path| OsString::from_vec(path.to_vec()))
        .collect())
}

/// `regular_bytes` opens `path` once with `O_NOFOLLOW` and reads it whole where the opened entry is a
/// regular file. It returns `Ok(None)` for `NotFound`, `ENOTDIR`, `ELOOP`, an opened entry that is no
/// regular file, or a failed open where `symlink_metadata` shows an entry that is no regular file, such
/// as a socket; it returns `Err` for other I/O failures.
fn regular_bytes(path: &Path) -> Result<Option<Vec<u8>>, Error> {
    let unread = |error: std::io::Error| fault(format!("{}: {error}", path.display()));
    let opened = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let mut file = match opened {
        Ok(file) => file,
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                || matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOTDIR)) =>
        {
            return Ok(None);
        }
        Err(_) if fs::symlink_metadata(path).is_ok_and(|status| !status.is_file()) => {
            return Ok(None);
        }
        Err(error) => return Err(unread(error)),
    };
    if !file.metadata().map_err(unread)?.is_file() {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(unread)?;
    Ok(Some(bytes))
}

/// `measure_tick` joins the two parts of `MEASURE_NAME` at runtime, so `holders` matches only files
/// that contain the complete variable name.
const MEASURE_NAME: [&str; 2] = ["KESTRIKE_MEASURE_", "INSTALL_RUN"];

const MEASURE_CLEARING: [(&str, &[&str]); 1] = [(
    "scripts/rust-lane.sh",
    &[
        "unset -n {tick} && unset -v {tick} &&",
        "  [[ ! -R {tick} && -z ${{tick}+set} ]] || {",
        "  printf 'rust-lane.sh: {tick} does not unset, so a build the lane starts would take its install tick\\n' >&2 || :",
    ],
)];

const MEASURE_CLEARING_TEXTS: [&str; 3] = [
    "crates/kestrike-tools/tests/launcher.rs",
    "crates/kestrike-tools/tests/rust_lane_miri.rs",
    "docs/agents/tools.md",
];

/// `holders` returns each tracked regular file under `top` whose bytes hold `name`.
fn holders(top: &Path, name: &str) -> Result<BTreeSet<String>, Error> {
    let finder = regex::bytes::Regex::new(&regex::escape(name))
        .map_err(|error| fault(format!("{name}: {error}")))?;
    let mut found = BTreeSet::new();
    for path in tracked(top)? {
        let Some(bytes) = regular_bytes(&top.join(&path))? else {
            continue;
        };
        if finder.is_match(&bytes) {
            found.insert(path.to_string_lossy().into_owned());
        }
    }
    Ok(found)
}

fn measure_tick(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let name = MEASURE_NAME.concat();
    let found = holders(loaded.top, &name)?;
    let setting = measure_setters(loaded.top, &found, &name)?;
    let holding: Vec<String> = loaded
        .registry
        .rows()
        .iter()
        .filter(|row| json::line(&Value::Object(row.object().clone())).contains(&name))
        .map(|row| row.key().id.to_str().unwrap_or_default().to_owned())
        .collect();
    Ok(measure_problems(&found, &setting, &holding))
}

fn measure_setters(
    top: &Path,
    found: &BTreeSet<String>,
    name: &str,
) -> Result<BTreeSet<String>, Error> {
    let mut setting = BTreeSet::new();
    for (path, clearing) in MEASURE_CLEARING {
        if !found.contains(path) {
            continue;
        }
        let clearing: Vec<String> = clearing
            .iter()
            .map(|line| line.replace("{tick}", name))
            .collect();
        let sets = match regular_bytes(&top.join(path))? {
            Some(bytes) => {
                let mut joined = Vec::with_capacity(bytes.len());
                let mut at = 0;
                // One carriage return directly ahead of a line feed is part of that line's end, as a
                // checkout that converts line endings writes it. Any other is a byte of its line.
                while let Some(rest @ [byte, ..]) = bytes.get(at..) {
                    at += match rest {
                        [b'\\', b'\n', ..] => 2,
                        [b'\\', b'\r', b'\n', ..] => 3,
                        [b'\r', b'\n', ..] => 1,
                        _ => {
                            joined.push(*byte);
                            1
                        }
                    };
                }
                joined.split(|&byte| byte == b'\n').any(|line| {
                    line.windows(name.len()).any(|part| part == name.as_bytes())
                        && !clearing.iter().any(|kept| kept.as_bytes() == line)
                })
            }
            None => true,
        };
        if sets {
            setting.insert(path.to_owned());
        }
    }
    Ok(setting)
}

/// `measure_problems` judges the tracked paths `found` that name the measure tick's variable and the ids
/// of the registry rows `holding` it.
fn measure_problems(
    found: &BTreeSet<String>,
    setting: &BTreeSet<String>,
    holding: &[String],
) -> Vec<Text> {
    let mut problems = Vec::new();
    for path in found {
        if MEASURE_CLEARING.iter().any(|(clearer, _)| clearer == path) {
            if setting.contains(path) {
                problems.push(text!(
                    path.as_str(),
                    " names the measure tick's variable on a line outside the clearing lines the rule holds"
                ));
            }
        } else if path != WARM
            && path != "scripts/test-registry.json"
            && !path.starts_with(CELL_DIRECTORY)
            && !path.starts_with(BASELINE_TOOL)
            && !MEASURE_CLEARING_TEXTS.contains(&path.as_str())
        {
            problems.push(text!(
                path.as_str(),
                " names the measure tick's variable outside the seam, the rig, the baseline's tool, the registry and its clearing"
            ));
        }
    }
    for holder in [
        WARM.to_owned(),
        format!("{CELL_DIRECTORY}start-commit-recipe.md"),
        format!("{BASELINE_TOOL}environment.rs"),
    ] {
        if !found.contains(&holder) {
            problems.push(text!(
                holder,
                " no longer names the measure tick's variable"
            ));
        }
    }
    let probe = format!("{CELL}measure::built_at_the_shipped_tick");
    if holding != [probe.clone(), probe.clone(), probe.clone()] {
        problems.push(text!(
            "the registry rows that name the measure tick's variable are ",
            list_repr(holding),
            ", not the probe's three"
        ));
    }
    problems
}

fn worker_witnesses(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let text = source(&loaded.top.join("crates/kestrike/src/worker.rs"))?;
    let required = ["ordinary", "kestrike", "required", "sim_worker"];
    let mut problems = Vec::new();
    if !matches!(at(&loaded.declared, &required), Some(Value::Object(_))) {
        problems.push(Text::from(
            "the ordinary kestrike entry requires no sim_worker witnesses",
        ));
    }
    for module in text_list(at(
        &loaded.declared,
        &[&required[..], &["modules"]].concat(),
    )) {
        let spelled = module.to_str();
        if !spelled.is_some_and(|module| text.contains(&format!("\"{module}::"))) {
            problems.push(text!(
                "the required worker module ",
                module,
                " names no case of crates/kestrike/src/worker.rs"
            ));
        }
    }
    for test in text_list(at(&loaded.declared, &[&required[..], &["tests"]].concat())) {
        let spelled = test.to_str();
        if !spelled.is_some_and(|test| text.contains(&format!("\"{test}\""))) {
            problems.push(text!(
                "the required worker test ",
                test,
                " names no case of crates/kestrike/src/worker.rs"
            ));
        }
    }
    Ok(problems)
}

fn strings_value(items: &[&str]) -> Value {
    Value::Array(
        items
            .iter()
            .map(|item| Value::String(Text::from(*item)))
            .collect(),
    )
}

fn same(left: Option<&Value>, right: &Value) -> bool {
    left.is_some_and(|left| python::equal(left, right))
}

fn asan_entry(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let declared = &loaded.declared;
    let mut problems = Vec::new();
    let mut expect = |path: &[&str], want: Value, what: &str| {
        if !same(at(declared, path), &want) {
            problems.push(text!(
                "the asan entry's ",
                what,
                " are other than ",
                python::repr(&want)
            ));
        }
    };
    expect(
        &["asan", "targets"],
        strings_value(&[
            "spdk_sys",
            "kestrike",
            "net_unit",
            "failover_unit",
            "storage_unit",
            "cell_unit",
        ]),
        "targets",
    );
    expect(
        &["asan", "required", "kestrike", "modules"],
        strings_value(&["bind", "native", "index"]),
        "modules of kestrike",
    );
    let unit = |modules: &[&str]| {
        let mut object = crate::json::Object::new();
        object.insert("modules", strings_value(modules));
        object.insert("tests", Value::Array(Vec::new()));
        Value::Object(object)
    };
    expect(
        &["asan", "required", "net_unit"],
        unit(&["net"]),
        "witnesses of net_unit",
    );
    expect(
        &["asan", "required", "failover_unit"],
        unit(&[FAILOVER.module, HOST.module]),
        "witnesses of failover_unit",
    );
    expect(
        &["asan", "required", "storage_unit"],
        unit(&["storage"]),
        "witnesses of storage_unit",
    );
    let trees: Vec<&str> = CELL_UNIT.iter().map(|tree| tree.module).collect();
    expect(
        &["asan", "required", "cell_unit"],
        unit(&trees),
        "witnesses of cell_unit",
    );
    let shim = [
        "shim_tests::a_one_byte_header_read_is_reported_at_the_shim_frame",
        "shim_tests::the_golden_header_checksums_to_its_published_value",
    ];
    expect(
        &["asan", "required", "spdk_sys", "tests"],
        strings_value(&shim),
        "controls of spdk_sys",
    );
    let targets = names(declared, &["asan", "targets"]);
    let unit_tests = names(&loaded.committed, &["ordinary", "kestrike", "unit_tests"]);
    if targets.iter().skip(1).collect::<Vec<_>>() != unit_tests.iter().collect::<Vec<_>>() {
        problems.push(Text::from(
            "the asan entry's targets past spdk_sys are other than Kestrike's unit-test targets",
        ));
    }
    let mut ignored = crate::json::Object::new();
    ignored.insert("spdk_sys", strings_value(&[]));
    for target in targets.iter().skip(1).map(String::as_str) {
        let mut tests = names(declared, &["ordinary", "kestrike", "ignored", target]);
        tests.extend(
            rows(loaded)
                .into_iter()
                .filter(|(cfg, of, ..)| *cfg == "asan" && *of == target)
                .map(|(_, _, id, _)| id.to_owned()),
        );
        let tests: Vec<&str> = tests.iter().map(String::as_str).collect();
        ignored.insert(target, strings_value(&tests));
    }
    if !same(at(declared, &["asan", "ignored"]), &Value::Object(ignored)) {
        problems.push(Text::from("the asan entry ignores other tests than the ordinary and asan registry rows of its targets"));
    }
    let declarations = source(&loaded.top.join("crates/kestrike/src/mod.rs"))?;
    for module in names(declared, &["asan", "required", "kestrike", "modules"]) {
        if !declarations.contains(&format!("pub mod {module};")) {
            problems.push(text!(
                "the asan entry's module ",
                module,
                " is not declared in crates/kestrike/src/mod.rs"
            ));
        }
    }
    let shim_source = source(&loaded.top.join("crates/spdk-sys/src/shim_tests.rs"))?;
    for name in names(declared, &["asan", "required", "spdk_sys", "tests"]) {
        if !shim_source.contains(&format!("fn {}()", last_segment(&name))) {
            problems.push(text!(
                "the asan entry's control ",
                name,
                " is no fn of crates/spdk-sys/src/shim_tests.rs"
            ));
        }
    }
    Ok(problems)
}

const REAL: &str = "crates/kestrike/src/native/chain_tests/real.rs";
const REAL_PREFIX: &str = "native::chain_tests::real::";

static REAL_CASE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r#"#\[ignore{SPACE}*={SPACE}*"[^"]*"\]{SPACE}*fn ({WORD}+)\(\) \{{{SPACE}*run\("({WORD}+)"\);"#
    ))
});
static REAL_CALL: LazyLock<Regex> =
    LazyLock::new(|| compiled(&format!(r#"(?m)^{SPACE}*run\("({WORD}+)"\);"#)));

fn real_native_chain(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let text = source(&loaded.top.join(REAL))?;
    let cases: Vec<(String, String)> = REAL_CASE
        .captures_iter(&text)
        .map(|found| (found[1].to_owned(), found[2].to_owned()))
        .collect();
    let called: Vec<String> = REAL_CALL
        .captures_iter(&text)
        .map(|found| found[1].to_owned())
        .collect();
    let mut problems = Vec::new();
    if called.len() != 12 {
        problems.push(text!(
            REAL,
            " runs ",
            called.len().to_string(),
            " fresh children, not 12"
        ));
    }
    let ignored: Vec<String> = cases.iter().map(|(case, _)| case.clone()).collect();
    if ignored != called {
        problems.push(text!(
            "the ignored real cases ",
            list_repr(&ignored),
            " are other than the cases that run a child ",
            list_repr(&called)
        ));
    }
    for (case, name) in &cases {
        if case != name {
            problems.push(text!(
                "the real case ",
                case.as_str(),
                " runs ",
                name.as_str()
            ));
        }
    }
    let required = names(&loaded.declared, &["asan", "required", "kestrike", "tests"]);
    for case in &called {
        let id = format!("{REAL_PREFIX}{case}");
        match row_field(loaded, "asan", "kestrike", &id, "class") {
            None => problems.push(text!(
                "the real case ",
                id.as_str(),
                " has no asan row of kestrike"
            )),
            Some(class) if class != Value::String(Text::from("hardware-privileged")) => {
                problems.push(text!(
                    "the asan row of ",
                    id.as_str(),
                    " is not hardware-privileged"
                ));
            }
            Some(_) => {}
        }
        if required.contains(&id) {
            problems.push(text!("the asan entry requires the real case ", id.as_str()));
        }
    }
    Ok(problems)
}

const NATIVE_JUDGES: [&str; 4] = [
    "native::chain_tests::real::the_real_case_inventory_is_frozen",
    "native::chain_tests::real::the_native_judge_accepts_exact_boundaries_and_rejects_changed_custody",
    "native::chain_tests::real::the_native_judge_refuses_aggregate_completion_missing_boundaries_and_duplicates",
    "native::chain_tests::the_invalid_contract_judge_requires_a_fatal_asan_report_and_the_free_shim_frame",
];

fn native_chain_judges(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let required: Vec<Text> = text_list(at(
        &loaded.declared,
        &["asan", "required", "kestrike", "tests"],
    ))
    .into_iter()
    .filter(|name| name.starts_with(&Text::from("native::chain_tests::")))
    .collect();
    let mut problems = Vec::new();
    if required != NATIVE_JUDGES {
        problems.push(text!(
            "the asan entry requires the native-chain ids ",
            list_repr(&required),
            ", not the four judges"
        ));
    }
    let real = source(&loaded.top.join(REAL))?;
    let judges = source(&loaded.top.join("crates/kestrike/src/native/chain_tests.rs"))?;
    for name in &required {
        let Some(name) = name.to_str() else {
            problems.push(text!(
                "the native-chain judge ",
                name,
                " has no UTF-8 spelling"
            ));
            continue;
        };
        let text = if name.starts_with(REAL_PREFIX) {
            &real
        } else {
            &judges
        };
        if !text.contains(&format!("#[test]\nfn {}()", last_segment(name))) {
            problems.push(text!(
                "the native-chain judge ",
                name,
                " stands as no test fn in its source"
            ));
        }
    }
    Ok(problems)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Build {
    Ordinary,
    Loom,
}

/// `UnitTest` is one `macro_rules! unit_test` definition as [`unit_tests`] reads it.
struct UnitTest {
    /// The byte offset of the definition's `macro_rules` token.
    start: usize,
    /// The inline module that holds the definition, and `None` at the file's top level.
    module: Option<Rc<str>>,
    /// The build that compiles the definition, or the words of the form it breaks.
    form: Result<Build, &'static str>,
    /// A `mod` item stands above the definition in its scope.
    after_module: bool,
    /// An item that is or can emit a test stands above the definition in its scope: one under a
    /// test attribute ([`installs_test`]), or a macro call ([`calls_macro`]), whose expansion
    /// takes the `unit_test!` in scope above the definition.
    after_test: bool,
    /// The definition's rules as [`spelled`] joins their tokens, and empty for a refused form.
    rules: String,
}

/// `handing` returns the `rules` of a `unit_test!` that passes every test to the root macro `name`.
fn handing(name: &str) -> String {
    format!("($($test:tt)*)=>{{$crate::{name}!{{$($test)*}}}};")
}

fn word<'a>(text: &'a str, entry: &Entry) -> &'a str {
    match entry.kind() {
        Token::Group { .. } => "",
        _ => &text[entry.range()],
    }
}

const OTHER_ATTRIBUTE: &str = " stands under an attribute other than #[cfg(test)]";
const OTHER_MODULE: &str = " stands outside the file's top level and its top-level modules under #[cfg(test)] or #[cfg(all(test, loom))]";
const RAW: &str = " is written r#unit_test";
const SEVERAL: &str = " is one of several in its file";
const ELSEWHERE: &str = " hands its tests to another macro than library_unit_test!";
const OTHER_PLACE: &str = " stands in another module than the one whose tests it keeps";
const BEHIND: &str = " stands behind a module or a test of its module";
const BEHIND_TEST: &str = " stands behind a test of its module";
const OTHER_BUILD: &str =
    " stands in a module of another build than the one that compiles its tests";
const UNREAD_LINE: &str = " under attributes outside the forms this check reads";
const RAW_MOD: &str =
    " as the file of a mod r#mod that an inline module declares, a mount this check does not read";
const MACRO_CALL: &str =
    " below its unit_test!, which can declare a module this check does not read";
const RENAMED: &str = " under another name through #[path]";
const BELOW_PATH: &str = " below a #[path] attribute, a mount this check does not read";
const NO_FILE: &str = " by a mod line whose file does not exist";
const MACRO_MOUNT: &str = ", whose expansion can declare a module this check does not read";
const WRAPPED: &str = " inside a call that hands it to the unit_test! in scope there, so a unit target that keeps tests of the keeper drops the module";

fn misplaced(path: &str, words: &str) -> Text {
    text!("the unit_test! of ", path, words)
}

fn siblings(tokens: &Tokens, scope: Option<usize>) -> Vec<(usize, &Entry)> {
    tokens.direct_entries(scope).into_iter().flatten().collect()
}

fn bracketed(entries: &[(usize, &Entry)], place: usize, expected: Bracket) -> Option<usize> {
    entries
        .get(place)
        .and_then(|(index, entry)| match entry.kind() {
            Token::Group { bracket, .. } if *bracket == expected => Some(*index),
            _ => None,
        })
}

fn outer_groups(text: &str, entries: &[(usize, &Entry)], mut end: usize) -> Vec<usize> {
    let mut found = Vec::new();
    loop {
        let hash = end >= 2 && word(text, entries[end - 2].1) == "#";
        if let Some(group) =
            bracketed(entries, end.wrapping_sub(1), Bracket::Square).filter(|_| hash)
        {
            found.push(group);
            end -= 2;
        } else if end >= 1 && matches!(entries[end - 1].1.kind(), Token::DocComment) {
            end -= 1;
        } else {
            found.reverse();
            return found;
        }
    }
}

fn outer(tokens: &Tokens, text: &str, entries: &[(usize, &Entry)], end: usize) -> Vec<String> {
    outer_groups(text, entries, end)
        .into_iter()
        .map(|group| spelled(tokens, text, group))
        .collect()
}

/// `string_value` returns the text between the quotes of `literal` where it is a raw string, or a
/// plain string without a backslash, and `None` for every other token: the value of an escape is
/// left unread.
fn string_value(literal: &str) -> Option<&str> {
    match literal.strip_prefix('r') {
        Some(raw) => {
            let quoted = raw.trim_start_matches('#');
            let hashes = &raw[..raw.len() - quoted.len()];
            quoted
                .strip_prefix('"')?
                .strip_suffix(hashes)?
                .strip_suffix('"')
        }
        None => literal
            .strip_prefix('"')?
            .strip_suffix('"')
            .filter(|value| !value.contains('\\')),
    }
}

/// `path_values` returns one entry for each `path` that `attribute`, the tokens of one attribute,
/// installs: the attribute `path = "..."` itself, or each one in the payload of a `cfg_attr`,
/// directly or in another `cfg_attr`. An entry is the value [`string_value`] reads, and `None`
/// where the attribute has another shape or its value is unread.
fn path_values(tokens: &Tokens, text: &str, attribute: &[(usize, &Entry)]) -> Vec<Option<String>> {
    let name = attribute.first().map(|(_, entry)| unraw(word(text, entry)));
    match name {
        Some("path") => vec![match attribute {
            [_, (_, equals), (_, value)] if word(text, equals) == "=" => {
                string_value(word(text, value)).map(str::to_owned)
            }
            _ => None,
        }],
        Some("cfg_attr") if attribute.len() == 2 => bracketed(attribute, 1, Bracket::Parenthesis)
            .map_or(Vec::new(), |list| {
                siblings(tokens, Some(list))
                    .split(|(_, entry)| word(text, entry) == ",")
                    .skip(1)
                    .flat_map(|installed| path_values(tokens, text, installed))
                    .collect()
            }),
        _ => Vec::new(),
    }
}

/// `resolved` joins relative `path` to `base` lexically. Each leading `..` removes one component of
/// `base` or returns `None` if `base` has no components left. A `..` behind a name of `path`
/// returns `None`: the entry that name opens, which can be a link, decides where the `..` leads.
fn resolved(base: &str, path: &str) -> Option<String> {
    if path.starts_with('/') {
        return None;
    }
    let mut names: Vec<&str> = base.split('/').filter(|name| !name.is_empty()).collect();
    let mut named = false;
    for name in path.split('/') {
        match name {
            "" | "." => {}
            ".." if named => return None,
            ".." => {
                names.pop()?;
            }
            name => {
                names.push(name);
                named = true;
            }
        }
    }
    Some(names.join("/"))
}

fn spelled(tokens: &Tokens, text: &str, group: usize) -> String {
    let all = tokens.entries();
    let end = all[group].range().end;
    let mut pieces = Vec::new();
    for entry in all[group + 1..]
        .iter()
        .take_while(|entry| entry.range().start < end)
    {
        match entry.kind() {
            Token::Group { open, close, .. } => {
                pieces.push((*open, &text[*open..open + 1]));
                pieces.push((*close, &text[*close..close + 1]));
            }
            _ => pieces.push((entry.range().start, &text[entry.range()])),
        }
    }
    pieces.sort_by_key(|(at, _)| *at);
    pieces.into_iter().map(|(_, piece)| piece).collect()
}

/// `Line` is a `mod` item of a source file or of an inline module's body. `start` is the byte offset
/// of its `mod` token, and `name` is the module's name as [`listed_name`] gives it. `attributes`
/// stores each outer attribute's bracket contents as [`spelled`] joins their tokens. `file` is true
/// when the item ends in `;` and so declares a module file. `inner_gate` is true when an inline
/// module's body satisfies the [`inner_gate`] predicate. `inner` holds the `mod` items of an inline
/// module's body. `paths` holds the entries [`path_values`] gives for the item's outer attributes,
/// in their order, followed by those of the inner attributes of an inline module's body. `moved`
/// is true when the name of one of those attributes is `path` after [`unraw`]. `call` is the name
/// [`unlisted_call`] gives for an inline module's body. `wrapped` is true for the item that a call of
/// [`WRAPPER`] declares: `start` is then the offset of the call.
struct Line {
    start: usize,
    name: String,
    attributes: Vec<String>,
    paths: Vec<Option<String>>,
    moved: bool,
    file: bool,
    inner_gate: bool,
    call: Option<String>,
    listed: Vec<&'static str>,
    inner: Vec<Line>,
    wrapped: bool,
}

/// `NESTING` limits the group depth that [`tokens_of`] accepts.
const NESTING: usize = 128;

/// `tokens_of` returns a fault naming `path` and a line where `text` does not tokenize or holds a
/// group deeper than `NESTING`.
fn tokens_of(path: &Path, text: &str) -> Result<Tokens, Error> {
    let tokens = rust_tokens::read(text).map_err(|refusal| {
        fault(format!(
            "{}: line {}: {}",
            path.display(),
            refusal.line(),
            refusal.reason()
        ))
    })?;
    let mut ends: Vec<usize> = Vec::new();
    for entry in tokens.entries() {
        let range = entry.range();
        while ends.last().is_some_and(|end| *end <= range.start) {
            ends.pop();
        }
        if matches!(entry.kind(), Token::Group { .. }) {
            if ends.len() == NESTING {
                return Err(fault(format!(
                    "{}: line {}: its groups nest deeper than {NESTING}",
                    path.display(),
                    entry.line()
                )));
            }
            ends.push(range.end);
        }
    }
    Ok(tokens)
}

/// Given the index `place` of `mod`, `item_start` returns the index of the item's first token after
/// its outer attributes: `pub` for `pub` or `pub(...)`, else `unsafe`, else `mod`.
fn item_start(text: &str, entries: &[(usize, &Entry)], place: usize) -> usize {
    let is = |at: usize, expected: &str| {
        entries
            .get(at)
            .is_some_and(|(_, entry)| word(text, entry) == expected)
    };
    let start = if place >= 1 && is(place - 1, "unsafe") {
        place - 1
    } else {
        place
    };
    if start >= 1 && is(start - 1, "pub") {
        start - 1
    } else if start >= 2
        && is(start - 2, "pub")
        && bracketed(entries, start - 1, Bracket::Parenthesis).is_some()
    {
        start - 2
    } else {
        start
    }
}

/// `lines` returns the `mod` items of one scope and, where `wraps` is true, the item of each call that
/// [`wrapper_call`] reads, which stands as the same declaration would stand plain at that place.
fn lines(tokens: &Tokens, text: &str, scope: Option<usize>, wraps: bool) -> Vec<Line> {
    let entries = siblings(tokens, scope);
    let is = |place: usize, expected: &str| {
        entries
            .get(place)
            .is_some_and(|(_, entry)| word(text, entry) == expected)
    };
    let mut found = Vec::new();
    for place in 0..entries.len() {
        if is(place, "mod")
            && let Some((_, name)) = entries.get(place + 1)
            && matches!(name.kind(), Token::Ident { .. })
        {
            let body = bracketed(&entries, place + 2, Bracket::Brace);
            let inside = body.map(|body| siblings(tokens, Some(body)));
            let groups = outer_groups(text, &entries, item_start(text, &entries, place));
            let installing: Vec<Vec<(usize, &Entry)>> = groups
                .iter()
                .copied()
                .chain(inside.iter().flat_map(|inside| inner_groups(text, inside)))
                .map(|group| siblings(tokens, Some(group)))
                .collect();
            found.push(Line {
                start: entries[place].1.range().start,
                name: listed_name(word(text, name)),
                attributes: groups
                    .iter()
                    .filter(|group| !lint_level(tokens, text, **group))
                    .map(|group| spelled(tokens, text, *group))
                    .collect(),
                paths: installing
                    .iter()
                    .flat_map(|attribute| path_values(tokens, text, attribute))
                    .collect(),
                moved: installing.iter().any(|attribute| {
                    attribute
                        .first()
                        .is_some_and(|(_, first)| unraw(word(text, first)) == "path")
                }),
                file: is(place + 2, ";"),
                inner_gate: inside
                    .as_ref()
                    .is_some_and(|inside| inner_gate(tokens, text, inside)),
                call: inside
                    .as_ref()
                    .and_then(|inside| unlisted_call(tokens, text, inside, wraps)),
                listed: inside
                    .as_ref()
                    .map(|inside| listed_calls(tokens, text, inside))
                    .unwrap_or_default(),
                inner: body
                    .map(|body| lines(tokens, text, Some(body), wraps))
                    .unwrap_or_default(),
                wrapped: false,
            });
        } else if wraps && let Some(call) = wrapper_call(tokens, text, &entries, place) {
            found.push(Line {
                start: entries[place].1.range().start,
                name: listed_name(call.name),
                attributes: vec![call.attribute.to_owned()],
                paths: Vec::new(),
                moved: false,
                file: true,
                inner_gate: false,
                call: None,
                listed: Vec::new(),
                inner: Vec::new(),
                wrapped: true,
            });
        }
    }
    found
}

const LINT_LEVELS: [&str; 5] = ["allow", "expect", "warn", "deny", "forbid"];

fn lint_level(tokens: &Tokens, text: &str, group: usize) -> bool {
    let inside = siblings(tokens, Some(group));
    inside.len() == 2
        && LINT_LEVELS.contains(&word(text, inside[0].1))
        && bracketed(&inside, 1, Bracket::Parenthesis).is_some()
}

/// `plain_names` returns a fault that names `path` and the line of the first `mod` item among
/// `lines` and the inline modules below them whose name holds a character outside ASCII. The
/// compiler compares identifiers in Normalization Form C and this check compares their text, so it
/// reads a scope whose module names are ASCII and stops at any other.
fn plain_names(path: &Path, text: &str, lines: &[Line]) -> Result<(), Error> {
    fn first(lines: &[Line]) -> Option<&Line> {
        lines.iter().find_map(|line| {
            if line.name.is_ascii() {
                first(&line.inner)
            } else {
                Some(line)
            }
        })
    }
    match first(lines) {
        None => Ok(()),
        Some(line) => Err(outside_ascii(path, text, line.start, &line.name)),
    }
}

/// `outside_ascii` is the fault for the module `name` whose `mod` token stands at byte `at` of
/// `text`, the source of `path`.
fn outside_ascii(path: &Path, text: &str, at: usize, name: &str) -> Error {
    fault(format!(
        "{}: line {}: the module name {name} holds a character outside ASCII, and this check compares no normalized names",
        path.display(),
        1 + text[..at].matches('\n').count()
    ))
}

/// `calls_macro` is true where the token at `place` of `entries`, the tokens of one scope, names a
/// macro call that stands as an item: a name, `!` and a group, where the name's path opens the
/// scope or follows `;`, a braced group, an attribute or a doc comment. Such a call expands to
/// items this check does not read, a test or a `mod` item among them, save one of [`WRAPPER`] that
/// [`wrapper_call`] reads. The definition of a macro, `macro_rules! name { .. }`, has a name in the
/// group's place and is no call. A reserved word
/// other than `crate`, `self`, `super` and `Self` is no segment of the path, so the type macro of
/// a cast, `as ::a::ty!()`, is no call.
fn calls_macro(text: &str, entries: &[(usize, &Entry)], place: usize) -> bool {
    let named = |at: usize| matches!(entries[at].1.kind(), Token::Ident { .. });
    let is = |at: usize, expected: &str| word(text, entries[at].1) == expected;
    if !(named(place)
        && entries.len() > place + 2
        && is(place + 1, "!")
        && matches!(entries[place + 2].1.kind(), Token::Group { .. }))
    {
        return false;
    }
    let segment = |at: usize| named(at) && !RESERVED.contains(&word(text, entries[at].1));
    let mut start = place;
    while start >= 2 && is(start - 1, "::") && segment(start - 2) {
        start -= 2;
    }
    if start >= 1 && is(start - 1, "::") {
        start -= 1;
    }
    start == 0
        || is(start - 1, ";")
        || match entries[start - 1].1.kind() {
            Token::Group { bracket, .. } => {
                matches!(bracket, Bracket::Brace | Bracket::Square)
            }
            Token::DocComment => true,
            _ => false,
        }
}

/// [`unlisted_call`] treats a call to a macro in `ITEM_MACROS` as a possible module source only
/// when its arguments contain a `mod` token.
/// The second field of each entry lists the files of the cache crate that define a macro of the
/// name. The list of `thread_local`, the standard library's macro, is empty.
const ITEM_MACROS: [(&str, &[&str]); 4] = [
    ("thread_local", &[]),
    ("generated_corpus", &["crates/kestrike/src/sim/round.rs"]),
    (
        "labels",
        &[
            "crates/kestrike/src/failover/report.rs",
            "crates/kestrike/src/net/frame_seed_tests.rs",
            "crates/kestrike/src/storage/recovery/corruption_tests.rs",
        ],
    ),
    (
        "drawn_group_shards",
        &["crates/kestrike/src/net/tag_group_tests.rs"],
    ),
];

fn holds_mod(all: &[Entry], text: &str, group: usize) -> bool {
    let end = all[group].range().end;
    all[group + 1..]
        .iter()
        .take_while(|entry| entry.range().start < end)
        .any(|entry| word(text, entry) == "mod")
}

/// `WRAPPER` is the macro that hands the declaration of one test module to the `unit_test!` in scope at
/// its call. No reader takes a call by the name alone: [`wrapper_definitions`] holds what the name means
/// in the sources, and [`wrapper_call`] holds the one form of a call.
pub(crate) const WRAPPER: &str = "test_module";

/// The rules of [`WRAPPER`]'s one definition, as [`spelled`] joins their tokens: a call declares the one
/// module it names, in the worker's target and each that keeps the tests of the `unit_test!` in scope there.
const WRAPPER_RULES: &str = "($visibility:vismod$name:ident;)=>{unit_test!{#[cfg(any())]fndropped(){}$visibilitymod$name;}};";

/// `WRAPPER_LINES` is the subset of [`ORDINARY_LINES`] that a call of [`WRAPPER`] may carry: each form
/// holds in a test build alone and names no `loom`, since the module leaves the library's target.
const WRAPPER_LINES: [&str; 2] = [ORDINARY_LINES[0], ORDINARY_LINES[1]];

/// A call of [`WRAPPER`] in its one form: its attribute as [`spelled`] joins the tokens, the name of the
/// module it declares and the byte offset of its `mod`.
pub(crate) struct WrapperCall<'a> {
    attribute: &'static str,
    pub(crate) name: &'a str,
    pub(crate) keyword: usize,
}

/// `wrapper_call` reads the call of [`WRAPPER`] at `place` of `entries`, the tokens of one scope of
/// `text`, and returns `None` for a call of another form and for every other token. The call is an item
/// under one attribute, a form of [`WRAPPER_LINES`], and no doc comment of its own. It is written
/// `test_module! { VISIBILITY mod NAME; }` on one line with single spaces, the visibility and its space
/// left out where there is none. No formatter reads the tokens between a call's braces, so this form is
/// what holds their layout.
pub(crate) fn wrapper_call<'a>(
    tokens: &Tokens,
    text: &'a str,
    entries: &[(usize, &Entry)],
    place: usize,
) -> Option<WrapperCall<'a>> {
    if word(text, entries[place].1) != WRAPPER || !calls_macro(text, entries, place) {
        return None;
    }
    let [attribute] = outer_groups(text, entries, place)[..] else {
        return None;
    };
    let documented = |at: usize| {
        let text = word(text, entries[at].1);
        matches!(entries[at].1.kind(), Token::DocComment)
            && !["//!", "/*!"].iter().any(|inner| text.starts_with(inner))
    };
    if entries[place - 1].0 != attribute || (place > 2 && documented(place - 3)) {
        return None;
    }
    let attribute = spelled(tokens, text, attribute);
    let attribute = WRAPPER_LINES.into_iter().find(|line| *line == attribute)?;
    let inside = siblings(tokens, Some(entries[place + 2].0));
    let at = inside.len().checked_sub(3)?;
    let visible = match at {
        0 => String::new(),
        1 => "pub ".to_owned(),
        2 => {
            let path = siblings(tokens, Some(bracketed(&inside, 1, Bracket::Parenthesis)?));
            let spaced = path.iter().map(|(_, entry)| match word(text, entry) {
                "in" => "in ",
                part => part,
            });
            format!("pub({}) ", spaced.collect::<String>())
        }
        _ => return None,
    };
    let name = inside[at + 1].1;
    let call = &text[entries[place].1.range().start..entries[place + 2].1.range().end];
    let written = format!("{WRAPPER}! {{ {visible}mod {}; }}", word(text, name));
    (matches!(name.kind(), Token::Ident { .. }) && call == written).then(|| WrapperCall {
        attribute,
        name: word(text, name),
        keyword: inside[at].1.range().start,
    })
}

/// `wrapper_definitions` returns, for each `macro_rules!` definition of [`WRAPPER`] at any depth of
/// `text`, the byte offset of its name and whether it is the one form: an item of the file's top level
/// under `#[cfg(test)]` alone, in a file with no [`inner_gate`], with the rules [`WRAPPER_RULES`]. A second
/// definition can shadow the first at a call, so a caller takes a call only where the sources hold one.
pub(crate) fn wrapper_definitions(tokens: &Tokens, text: &str) -> Vec<(usize, bool)> {
    if !text.contains(WRAPPER) {
        return Vec::new();
    }
    let all = tokens.entries();
    let top = siblings(tokens, None);
    let gated = inner_gate(tokens, text, &top);
    (0..all.len())
        .filter(|at| word(text, &all[*at]) == "macro_rules")
        .filter_map(|at| definition(all, at, text).map(|(name, body)| (at, name, body)))
        .filter(|(_, name, _)| unraw(word(text, &all[*name])) == WRAPPER)
        .map(|(at, name, body)| {
            let place = top.iter().position(|(index, _)| *index == at);
            let held = !gated
                && place.is_some_and(|place| outer(tokens, text, &top, place) == ["cfg(test)"])
                && spelled(tokens, text, body) == WRAPPER_RULES;
            (all[name].range().start, held)
        })
        .collect()
}

/// `wrapper_held` is true where the sources below `source` define [`WRAPPER`] once, in their `mod.rs`
/// and in the form that [`wrapper_definitions`] holds. A source that does not read leaves the count
/// open, so the answer is then false. The walk passes over a link to a directory and a file whose name
/// does not end in `.rs`; [`unwalked`] refuses the tree where the crate loads a source that way.
fn wrapper_held(source: &Path) -> Result<bool, Error> {
    let root = source.join("mod.rs");
    if !read(&root).is_ok_and(|text| text.contains(WRAPPER)) {
        return Ok(false);
    }
    let mut found = Vec::new();
    let mut pending = vec![source.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for (path, kind) in listed(&directory)? {
            if kind.is_dir() {
                pending.push(path);
            } else if rust_file(&path) {
                let Ok(text) = read(&path) else {
                    return Ok(false);
                };
                if text.contains(WRAPPER) {
                    let Ok(tokens) = tokens_of(&path, &text) else {
                        return Ok(false);
                    };
                    let definitions = wrapper_definitions(&tokens, &text);
                    found.extend(definitions.iter().map(|(_, held)| *held && path == root));
                }
            }
        }
    }
    Ok(found == [true])
}

const UNCOUNTED: &str =
    ", which can define test_module! a second time where this check does not read it";

const MACRO_MOD: &str =
    " holds a mod among a macro's tokens, a module whose #[path] this check does not read";
const BODY_MOD: &str = " holds a mod in a body or a block, a module this check does not read";
const OTHER_WRAPPER: &str =
    " names test_module! other than to define it or to call it in the form this check reads";
const BORDER: [&str; 2] = [
    " holds a #[path] that leads into ",
    " from outside it or into src itself, a way to a keeper that this check does not walk: declare the module by its name, or put its file into a directory",
];
const ROOT_MACRO: &str = " defines a root macro in a form this check does not read, or gives one another name, so a module that test_module! hands on can stand under a #[path]";
const ROOT_NAME: &str = " names unit_test!, which the crate's mod.rs and its trees alone define, so a module that test_module! hands on can stand under a #[path]";

static DECLARING: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?-u:\b(?:mod|test_module)\b|unit_test\b)"));

/// `stray` gives the refusal of the first token of `text` that declares a module, or can, outside `lines`, the
/// items that [`lines`] reads there with `wraps` true: a `mod` that is the keyword of none of them, or the name
/// [`WRAPPER`] that heads none of its calls among them. The one held definition of [`WRAPPER`] stands with its
/// tokens. A macro defined by rules can make no keyword, so each module that one declares has its `mod` in a
/// source.
fn stray(tokens: &Tokens, text: &str, lines: &[Line]) -> Option<&'static str> {
    let all = tokens.entries();
    let (mut items, mut heads) = (BTreeSet::new(), BTreeSet::new());
    let mut pending: Vec<&Line> = lines.iter().collect();
    while let Some(line) = pending.pop() {
        let read = if line.wrapped { &mut heads } else { &mut items };
        read.insert(line.start);
        pending.extend(&line.inner);
    }
    let definitions = wrapper_definitions(tokens, text).into_iter();
    heads.extend(definitions.filter(|(_, held)| *held).map(|(name, _)| name));
    let headed = |group: usize| {
        let before = all[group.saturating_sub(2)..group].iter();
        let mut before = before.filter(|entry| entry.group() == all[group].group());
        before.any(|entry| heads.contains(&entry.range().start))
    };
    (0..all.len()).find_map(|at| {
        let start = all[at].range().start;
        let mut above = std::iter::successors(all[at].group(), |group| all[*group].group());
        match word(text, &all[at]) {
            "mod" if items.contains(&start) || above.any(headed) => None,
            "mod" if holder(all, at, text) == Holder::Open => Some(BODY_MOD),
            "mod" => Some(MACRO_MOD),
            name => (unraw(name) == WRAPPER && !heads.contains(&start)).then_some(OTHER_WRAPPER),
        }
    })
}

/// `tree_of` gives the directory of the innermost tree that holds `file`, a path below the crate's sources: one
/// of [`CENSUSED`], or a tree of `cell_unit`, which stands in `storage`.
fn tree_of(file: &str) -> Option<String> {
    let inner = CELL_UNIT.iter().map(|tree| tree.directory());
    let mut trees = inner.chain(CENSUSED.map(str::to_owned));
    trees.find(|tree| Path::new(file).starts_with(tree))
}

/// `crosses` gives each tree of [`tree_of`] into which a `path` value in `file` of the crate's sources, whose
/// items are `lines`, leads from outside it, and `net` for a value that leads into the sources' own directory,
/// where a `mod net` reads from `net`; the crate's `lib.rs` alone names `mod.rs` there, in no build. A test's
/// name opens with the tree that declares its module, and the lists give the test's target by that name, so a
/// file mounted from another tree would be judged by the lists of the wrong one. Where no source crosses, each
/// file of `net` that a `path` loads stands on a way from `net/mod.rs`: from every other directory a plain
/// `mod` leads further down alone.
fn crosses(source: &Path, file: &str, lines: &[Line]) -> Result<BTreeSet<String>, Error> {
    let own = tree_of(file);
    let mut found = BTreeSet::new();
    for (_, lines, joins, _) in scopes_in(source, file, true, lines)? {
        for line in lines {
            let values = line.paths.iter().flatten();
            for target in values.filter_map(|value| resolved(&joins, value)) {
                let top = if line.file { beside(&target) } else { &target }.is_empty();
                let root = file == "lib.rs" && line.attributes == ["cfg(any())", "path=\"mod.rs\""];
                let entered = tree_of(&target).filter(|tree| own.as_ref() != Some(tree));
                found.extend(entered.or_else(|| (top && !root).then(|| "net".to_owned())));
            }
        }
    }
    Ok(found)
}

/// `unwalked` returns the refusal of the first source below `source` that takes the crate past the walk of
/// [`wrapper_held`]: a link to a directory, or a `.rs` file for which [`loads_walked`] is false. A definition
/// there would shadow the one that the walk counts, at a call that the rules read as a declaration.
fn unwalked(source: &Path) -> Result<Option<Text>, Error> {
    let mut found = BTreeMap::new();
    let mut pending = vec![source.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for (path, kind) in listed(&directory)? {
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_symlink() && path.is_dir() {
                found.insert(path, " is a link to a directory");
            } else if rust_file(&path) {
                let text = rust_source(&path)?;
                let base = directory.strip_prefix(source).unwrap_or(&directory);
                if may_load(&text)
                    && !loads_walked(&tokens_of(&path, &text)?, &text, &base.to_string_lossy())
                {
                    found.insert(
                        path,
                        " loads a source that is no .rs file below the crate's src",
                    );
                }
            }
        }
    }
    Ok(found.pop_first().map(|(path, words)| {
        let shown = Path::new(SOURCE).join(path.strip_prefix(source).unwrap_or(&path));
        text!(shown.display().to_string(), words, UNCOUNTED)
    }))
}

/// The crate's roots, which alone define the root macros. A new root joins the list.
const ROOTS: &str = "lib.rs worker.rs net_unit.rs failover_unit.rs storage_unit.rs cell_unit.rs";

/// The rules of a root macro, as [`spelled`] joins their tokens: it drops what a `unit_test!` hands it, makes a
/// test of it or passes it on.
const ROOT_RULES: [&str; 3] = [
    "($($test:tt)*)=>{};",
    "($($test:tt)*)=>{#[::core::prelude::v1::test]$($test)*};",
    "($($test:tt)*)=>{$($test)*};",
];

/// `other_root_macro` gives the refusal of the first name of `text`, one of [`ROOTS`], that is `unit_test`, or
/// that ends in `_unit_test` and stands neither at a definition with one of [`ROOT_RULES`] nor alone in a `use`.
/// The `mod` that [`WRAPPER`] hands on goes through such macros, whose rules could put a `path` on it.
fn other_root_macro(tokens: &Tokens, text: &str) -> Option<&'static str> {
    let all = tokens.entries();
    let is = |at: Option<usize>, expected: &str| {
        let entry = at.and_then(|at| all.get(at));
        entry.is_some_and(|entry| word(text, entry) == expected)
    };
    let mut names = (0..all.len()).filter(|at| matches!(all[*at].kind(), Token::Ident { .. }));
    names.find_map(|name| {
        match unraw(word(text, &all[name])) {
            "unit_test" => return Some(ROOT_NAME),
            name if name.ends_with("_unit_test") => {}
            _ => return None,
        }
        let head = name.checked_sub(2);
        let head = head.filter(|head| is(Some(*head), "macro_rules"));
        let rules = head.and_then(|head| definition(all, head, text));
        let rules = rules.map(|(_, body)| spelled(tokens, text, body));
        let held = rules.is_some_and(|rules| ROOT_RULES.contains(&&*rules));
        let used = is(name.checked_sub(1), "use") && is(Some(name + 1), ";");
        (!held && !used).then_some(ROOT_MACRO)
    })
}

/// `other_unit_test` gives the problem of the `unit_test!` in `text`, the crate's `mod.rs` at `path`, whose items
/// are `lines`. A module with no nearer one hands the `mod` of a [`WRAPPER`] call to it, so the file holds one,
/// which passes its tokens to `library_unit_test!` as they are, and no module stands ahead of it, where another
/// macro could have the name.
fn other_unit_test(path: &Path, text: &str, lines: &[Line]) -> Result<Option<Text>, Error> {
    let shown = format!("{SOURCE}/mod.rs");
    let definitions = unit_tests(path, text)?;
    Ok(match root_marker(&shown, &definitions) {
        Err(problem) => Some(problem),
        Ok(marker) if marker.rules != handing("library_unit_test") => {
            Some(misplaced(&shown, ELSEWHERE))
        }
        Ok(marker) => (lines.iter().any(|line| line.start < marker.start))
            .then(|| text!(shown, " declares a module above its unit_test!")),
    })
}

/// `PerSource` holds what one step reads from the tokens of a source, for each source that the process gives the
/// step, so a process that checks one tree many times reads each source's tokens once. The step's result follows
/// from the source's text and its path below the sources, which are the key: the text by its SHA-256. The count of
/// distinct sources that the process reads bounds the size.
struct PerSource<T>(LazyLock<Mutex<Results<T>>>);

type Results<T> = HashMap<([u8; 32], PathBuf), Arc<OnceLock<Option<T>>>>;

impl<T: Clone> PerSource<T> {
    const fn new() -> Self {
        Self(LazyLock::new(Mutex::default))
    }

    /// `of` returns the result of `read` for the source `text` at `file`. The first caller for a source runs `read`,
    /// and a caller that asks for the same source meanwhile waits for it. A fault is not kept: it names the file by
    /// the caller's own path.
    fn of(&self, text: &str, file: &Path, read: impl Fn() -> Result<T, Error>) -> Result<T, Error> {
        let key = (Sha256::digest(text.as_bytes()).into(), file.to_path_buf());
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let result = Arc::clone(held.entry(key).or_default());
        drop(held);
        match result.get_or_init(|| read().ok()) {
            Some(found) => Ok(found.clone()),
            None => read(),
        }
    }
}

/// What [`unread_modules`] finds in each source, [`other_unit_test`]'s refusal left out. The trees that
/// [`crosses`] names follow from the source's text and its path below the sources alone, the key.
static UNREAD: PerSource<Vec<Text>> = PerSource::new();

/// What [`ended`] finds in each source.
static ENDED: PerSource<Ended> = PerSource::new();

/// What [`path_names`] gives for each source.
static MOUNTED: PerSource<Vec<String>> = PerSource::new();

/// What [`items`] gives for each source, without the wraps and with them.
static ITEMS: [PerSource<Arc<Items>>; 2] = [PerSource::new(), PerSource::new()];

/// `unread_modules` returns a problem for each source of the cache crate that declares a module where the check
/// reads none: by a token that [`stray`] finds, by a `path` that [`crosses`] the border of a tree, or through a
/// `unit_test!` or a root macro of another form ([`other_unit_test`], [`other_root_macro`]). As [`unwalked`]
/// does, it judges a tree that holds [`WRAPPER`]'s one definition.
fn unread_modules(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let source = loaded.top.join(SOURCE);
    let mut found = BTreeSet::new();
    let mut pending = Vec::from_iter(loaded.wraps()?.then_some(source.clone()));
    while let Some(directory) = pending.pop() {
        for (path, kind) in listed(&directory)? {
            if kind.is_dir() {
                pending.push(path);
            } else if rust_file(&path) {
                let text = rust_source(&path)?;
                if !DECLARING.is_match(&text) {
                    continue;
                }
                let below = path.strip_prefix(&source).unwrap_or(&path);
                let file = below.to_string_lossy();
                let words = UNREAD.of(&text, below, || {
                    let tokens = tokens_of(&path, &text)?;
                    let lines = lines(&tokens, &text, None, true);
                    let [ahead, behind] = BORDER;
                    let border = crosses(&source, &file, &lines)?.into_iter();
                    let border = border.map(|tree| text!(ahead, tree, behind));
                    let root = ROOTS.split(' ').find(|root| *root == file);
                    let root = root.and_then(|_| other_root_macro(&tokens, &text));
                    let words = stray(&tokens, &text, &lines).into_iter().chain(root);
                    Ok(words.map(Text::from).chain(border).collect())
                })?;
                let words = words.into_iter();
                found.extend(words.map(|words| text!(SOURCE, "/", file.as_ref(), words)));
                if file == "mod.rs" {
                    let tokens = tokens_of(&path, &text)?;
                    let lines = lines(&tokens, &text, None, true);
                    found.extend(other_unit_test(&path, &text, &lines)?);
                }
            }
        }
    }
    Ok(found.into_iter().collect())
}

impl Loaded<'_> {
    /// `wraps` is what [`wrapper_held`] finds in the cache crate's sources, read once.
    fn wraps(&self) -> Result<bool, Error> {
        let read = || wrapper_held(&self.top.join(SOURCE));
        let held = self.wraps.get().map_or_else(read, |held| Ok(*held))?;
        Ok(*self.wraps.get_or_init(|| held))
    }
}

/// `unlisted_call` returns the name of the first macro call among `entries` whose expansion can declare
/// a module: a call of a macro outside [`ITEM_MACROS`], or of one whose arguments hold a `mod` token.
/// Where `wraps` is true it passes over a call that [`wrapper_call`] reads, whose module [`lines`] gives.
fn unlisted_call(
    tokens: &Tokens,
    text: &str,
    entries: &[(usize, &Entry)],
    wraps: bool,
) -> Option<String> {
    let all = tokens.entries();
    (0..entries.len())
        .filter(|place| calls_macro(text, entries, *place))
        .filter(|place| !wraps || wrapper_call(tokens, text, entries, *place).is_none())
        .find(|place| {
            let called = unraw(word(text, entries[*place].1));
            !ITEM_MACROS.iter().any(|(name, _)| *name == called)
                || holds_mod(all, text, entries[place + 2].0)
        })
        .map(|place| word(text, entries[place].1).to_owned())
}

fn listed_calls(tokens: &Tokens, text: &str, entries: &[(usize, &Entry)]) -> Vec<&'static str> {
    let all = tokens.entries();
    let mut found = Vec::new();
    for place in (0..entries.len()).filter(|place| calls_macro(text, entries, *place)) {
        let called = unraw(word(text, entries[place].1));
        let listed = ITEM_MACROS.iter().find(|(name, _)| *name == called);
        if let Some((name, _)) = listed
            && !holds_mod(all, text, entries[place + 2].0)
            && !found.contains(name)
        {
            found.push(*name);
        }
    }
    found
}

const SOURCE: &str = "crates/kestrike/src";

/// `CITED_BYTES` limits how many bytes per file [`ended`] passes to the tokenizer.
const CITED_BYTES: usize = 8 << 20;

/// `definition` returns the indexes of the name and the body of the `macro_rules!` definition
/// that the token at `head` of `all` begins: `macro_rules`, `!`, an identifier and a group, the
/// four in one scope. Any other sequence behind `head` gives `None`.
fn definition(all: &[Entry], head: usize, text: &str) -> Option<(usize, usize)> {
    let scope = all[head].group();
    let within = |at: usize| all.get(at).filter(|entry| entry.group() == scope);
    let bang = within(head + 1).is_some_and(|entry| word(text, entry) == "!");
    let named = within(head + 2).is_some_and(|entry| matches!(entry.kind(), Token::Ident { .. }));
    let body = within(head + 3).is_some_and(|entry| matches!(entry.kind(), Token::Group { .. }));
    (bang && named && body).then_some((head + 2, head + 3))
}

/// `BODY_CALLS` lists the unqualified macro names that [`calls_outside`] accepts in a definition's
/// body.
const BODY_CALLS: [&str; 2] = ["assert", "stringify"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Holder {
    Open,
    Body,
    Arguments,
}

fn holder(all: &[Entry], at: usize, text: &str) -> Holder {
    let mut found = Holder::Open;
    let mut inner = all[at].group();
    while let Some(group) = inner {
        let outer = all[group].group();
        let before = |back: usize| {
            group
                .checked_sub(back)
                .map(|place| &all[place])
                .filter(|entry| entry.group() == outer)
        };
        let is = |back: usize, expected: &str| {
            before(back).is_some_and(|entry| unraw(word(text, entry)) == expected)
        };
        let named = before(1).is_some_and(|entry| matches!(entry.kind(), Token::Ident { .. }));
        if is(1, "!") {
            return Holder::Arguments;
        }
        if named && is(2, "!") && is(3, "macro_rules") {
            found = Holder::Body;
        }
        inner = outer;
    }
    found
}

/// `calls_outside` checks `!` followed by a group in the same scope at any depth within `body`. It
/// flags qualified names, unlisted names, and missing caller identifiers.
fn calls_outside(all: &[Entry], text: &str, body: usize) -> bool {
    let end = all[body].range().end;
    (body + 1..all.len())
        .take_while(|at| all[*at].range().start < end)
        .filter(|at| word(text, &all[*at]) == "!")
        .any(|at| {
            let scope = all[at].group();
            let beside = |place: Option<usize>| {
                place
                    .and_then(|place| all.get(place))
                    .filter(|entry| entry.group() == scope)
            };
            let grouped = beside(Some(at + 1)).is_some_and(|next| {
                matches!(next.kind(), Token::Group { .. }) || word(text, next) == "$"
            });
            let listed = beside(at.checked_sub(1)).is_some_and(|name| {
                matches!(name.kind(), Token::Ident { .. }) && BODY_CALLS.contains(&word(text, name))
            });
            let pathed = beside(at.checked_sub(2))
                .is_some_and(|sign| matches!(word(text, sign), "::" | "$"));
            grouped && (!listed || pathed)
        })
}

#[derive(Clone)]
struct Ended {
    every: bool,
    names: Vec<&'static str>,
}

fn mod_behind(tokens: &Tokens, text: &str, scope: Option<usize>, group: usize) -> Option<bool> {
    let entries = siblings(tokens, scope);
    let is = |place: usize, expected: &str| {
        entries
            .get(place)
            .is_some_and(|(_, entry)| word(text, entry) == expected)
    };
    let mut place = entries.iter().position(|(index, _)| *index == group)? + 1;
    loop {
        if is(place, "#") && bracketed(&entries, place + 1, Bracket::Square).is_some() {
            place += 2;
        } else if entries
            .get(place)
            .is_some_and(|(_, entry)| matches!(entry.kind(), Token::DocComment))
        {
            place += 1;
        } else {
            break;
        }
    }
    if is(place, "pub") {
        place += 1;
        place += usize::from(bracketed(&entries, place, Bracket::Parenthesis).is_some());
    }
    place += usize::from(is(place, "unsafe"));
    let named = entries
        .get(place + 1)
        .is_some_and(|(_, name)| matches!(name.kind(), Token::Ident { .. }));
    if !(is(place, "mod") && named) {
        return None;
    }
    if is(place + 2, ";") {
        Some(true)
    } else {
        bracketed(&entries, place + 2, Bracket::Brace).map(|_| false)
    }
}

/// `may_load` is false for a text in which [`loads_walked`] finds nothing to judge: one with no `include`,
/// and with no `path` whose next character behind white space is `=`, or `/`, which can open a comment.
fn may_load(text: &str) -> bool {
    let next = |rest: &str| rest.chars().find(|next| !rust_tokens::is_white(*next));
    let mut paths = text.split("path").skip(1);
    text.contains("include") || paths.any(|rest| matches!(next(rest), Some('=' | '/')))
}

/// `loads_walked` is true where each `#[path]` and each `include!` among the tokens of a file, whose directory
/// is `base` below the sources, a macro's tokens among them, names a `.rs` file below the sources by a plain
/// string, so a walk of those files reads what the file loads. A `#[path]` on an inline module, or an inner
/// one in it, names a directory and may hold no `..`, and neither may a value in a macro's body, which the
/// compiler reads from the file that calls the macro. An import of `include!` under another name leaves the
/// loads unread.
fn loads_walked(tokens: &Tokens, text: &str, base: &str) -> bool {
    let all = tokens.entries();
    let is = |at: usize, expected: &str| unraw(word(text, &all[at])) == expected;
    let within = |at: usize, value: Option<&str>, file: bool| {
        value.is_some_and(|value| {
            let named = !file || value.ends_with(".rs");
            let fixed = file && holder(all, at, text) != Holder::Body;
            let climbs = value.split('/').any(|name| name == "..");
            named && (fixed || !climbs) && resolved(base, value).is_some()
        })
    };
    (0..all.len()).all(|at| {
        let scope = all[at].group();
        let beside = |place: usize| all.get(place).filter(|entry| entry.group() == scope);
        if word(text, &all[at]) == "as" {
            let before = at.checked_sub(1).filter(|before| beside(*before).is_some());
            return !before.is_some_and(|before| is(before, "include"));
        }
        if word(text, &all[at]) != "#" && !is(at, "include") {
            return true;
        }
        let bang = beside(at + 1).is_some_and(|entry| word(text, entry) == "!");
        let group = at + 1 + usize::from(bang);
        let bracket = beside(group).and_then(|entry| match entry.kind() {
            Token::Group { bracket, .. } => Some(*bracket),
            _ => None,
        });
        match bracket {
            Some(_) if is(at, "include") => {
                let inside = siblings(tokens, Some(group));
                let named = match &inside[..] {
                    [(_, literal)] => string_value(word(text, literal)),
                    _ => None,
                };
                !bang || within(at, named, true)
            }
            Some(Bracket::Square) => {
                let inside = siblings(tokens, Some(group));
                let paths = path_values(tokens, text, &inside);
                let file = match paths.is_empty() || bang {
                    true => Some(false),
                    false => mod_behind(tokens, text, scope, group),
                };
                let top = bang && scope.is_none() && !paths.is_empty();
                let mut paths = paths.iter();
                !top && file.is_some_and(|file| paths.all(|path| within(at, path.as_deref(), file)))
            }
            _ => true,
        }
    })
}

fn ended(source: &Path, path: &Path) -> Result<Ended, Error> {
    let every = Ended {
        every: true,
        names: Vec::new(),
    };
    let long = |bytes: u64| usize::try_from(bytes).map_or(true, |bytes| bytes > CITED_BYTES);
    if fs::symlink_metadata(path).is_ok_and(|status| long(status.len())) {
        return Ok(every);
    }
    let text = read(path)?;
    if text.len() > CITED_BYTES || crate::text::lone_return(&text).is_some() {
        return Ok(every);
    }
    let text = if text.contains('\r') {
        text.replace("\r\n", "\n")
    } else {
        text
    };
    let below = path.strip_prefix(source).unwrap_or(path);
    ENDED.of(&text, below, || Ok(ended_in(source, path, &text)))
}

/// [`ended`] of `text`, which stands at `path` and ends each line in `\n`. It reads no file.
fn ended_in(source: &Path, path: &Path, text: &str) -> Ended {
    let every = Ended {
        every: true,
        names: Vec::new(),
    };
    let Ok(tokens) = tokens_of(path, text) else {
        return every;
    };
    let all = tokens.entries();
    let is = |at: usize, expected: &str| unraw(word(text, &all[at])) == expected;
    let shown = path
        .strip_prefix(source)
        .map(|below| Path::new(SOURCE).join(below));
    let cites = |files: &[&str]| {
        shown
            .as_ref()
            .is_ok_and(|shown| files.iter().any(|file| Path::new(file) == shown.as_path()))
    };
    let below = path.strip_prefix(source).ok().and_then(Path::parent);
    let base = below.map(Path::to_string_lossy).unwrap_or_default();
    if !loads_walked(&tokens, text, &base) {
        return every;
    }
    let mut names = Vec::new();
    for at in 0..all.len() {
        if is(at, "macro_rules") {
            let Some((named, body)) = definition(all, at, text) else {
                return every;
            };
            let held = holder(all, at, text);
            if held == Holder::Arguments || BODY_CALLS.iter().any(|call| is(named, call)) {
                return every;
            }
            for (name, files) in ITEM_MACROS {
                let unquiet = !cites(files)
                    || held == Holder::Body
                    || holds_mod(all, text, body)
                    || calls_outside(all, text, body);
                if is(named, name) && unquiet {
                    names.push(name);
                }
            }
        } else if word(text, &all[at]) == "as" {
            let next = all
                .get(at + 1)
                .filter(|next| next.group() == all[at].group());
            match next.map(|next| (next.kind(), word(text, next))) {
                Some((Token::Ident { .. }, _)) => {
                    if BODY_CALLS.iter().any(|call| is(at + 1, call)) {
                        return every;
                    }
                    let renamed = ITEM_MACROS.iter().map(|(name, _)| *name);
                    names.extend(renamed.filter(|name| is(at + 1, name)));
                }
                Some((Token::Group { .. }, _)) => {}
                Some((_, sign))
                    if sign.starts_with(['*', '&', '<', '!']) || sign.starts_with("::") => {}
                _ => return every,
            }
        }
    }
    Ended {
        every: false,
        names,
    }
}

const READERS: usize = 16;

fn readers(processors: usize, files: usize) -> usize {
    processors.min(READERS).min(files)
}

/// `exempt` pairs each `ITEM_MACROS` name whose exemption ended with the path that ended it.
fn exempt(source: &Path) -> Result<Vec<(&'static str, PathBuf)>, Error> {
    let shown = |path: &Path| Path::new(SOURCE).join(path.strip_prefix(source).unwrap_or(path));
    let every = |path: &Path| Ok(ITEM_MACROS.map(|(name, _)| (name, shown(path))).to_vec());
    let mut files = Vec::new();
    let mut pending = vec![source.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for (path, kind) in listed(&directory)? {
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_symlink() {
                return every(&path);
            } else if rust_file(&path) {
                if !kind.is_file() {
                    return every(&path);
                }
                files.push(path);
            }
        }
    }
    let next = AtomicUsize::new(0);
    let read = || {
        let mut found = Vec::new();
        while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
            match ended(source, path) {
                Ok(ended) if !ended.every && ended.names.is_empty() => {}
                read => found.push((path, read)),
            }
        }
        found
    };
    let workers = readers(
        thread::available_parallelism().map_or(1, NonZero::get),
        files.len(),
    );
    let mut found = thread::scope(|scope| {
        let spawned: Vec<_> = (1..workers)
            .filter_map(|_| thread::Builder::new().spawn_scoped(scope, read).ok())
            .collect();
        let mut found = read();
        for worker in spawned {
            found.extend(worker.join().unwrap_or_else(|panic| resume_unwind(panic)));
        }
        found
    });
    found.sort_by(|left, right| left.0.cmp(right.0));
    let mut closed: Vec<(&'static str, PathBuf)> = Vec::new();
    for (path, read) in found {
        let ended = read?;
        for (name, _) in ITEM_MACROS {
            let ends = ended.every || ended.names.contains(&name);
            if ends && !closed.iter().any(|(held, _)| *held == name) {
                closed.push((name, shown(path)));
            }
        }
        if ended.every {
            break;
        }
    }
    Ok(closed)
}

#[derive(Default)]
pub(super) struct Exempt {
    ended: OnceCell<Vec<(&'static str, PathBuf)>>,
}

impl Exempt {
    /// `ended` returns the path that [`exempt`] pairs with `name`, and `None` while `name` keeps
    /// its exemption.
    fn ended(&self, source: &Path, name: &str) -> Result<Option<&Path>, Error> {
        let ended = match self.ended.get() {
            Some(ended) => ended,
            None => {
                let read = exempt(source)?;
                self.ended.get_or_init(|| read)
            }
        };
        let found = ended.iter().find(|(held, _)| *held == name);
        Ok(found.map(|(_, file)| file.as_path()))
    }
}

/// `ORDINARY_LINES` identifies module files whose tests the ordinary build compiles. The ordinary build
/// accepts `cfg(any(test,feature="measure"))` because `test` alone satisfies the predicate.
const ORDINARY_LINES: [&str; 5] = [
    "cfg(test)",
    "cfg(all(test,target_os=\"linux\",target_pointer_width=\"64\"))",
    "cfg(all(test,not(loom),target_os=\"linux\",target_pointer_width=\"64\"))",
    "cfg(all(test,target_arch=\"aarch64\",target_os=\"linux\",not(miri),not(loom)))",
    "cfg(any(test,feature=\"measure\"))",
];

/// `LOOM_LINES` identifies module files that the Loom build alone compiles.
const LOOM_LINES: [&str; 2] = [
    "cfg(all(test,loom))",
    "cfg(all(test,loom,target_os=\"linux\",target_pointer_width=\"64\"))",
];

/// `HOLDER_LINES` identifies module files enabled in both production and test builds on 64-bit Linux
/// targets.
const HOLDER_LINES: [&str; 1] = ["cfg(all(target_os=\"linux\",target_pointer_width=\"64\"))"];

/// `ORDINARY_ALONE_LINES` is the ordinary-only subset of `ORDINARY_LINES`.
const ORDINARY_ALONE_LINES: [&str; 2] = [
    "cfg(all(test,not(loom),target_os=\"linux\",target_pointer_width=\"64\"))",
    "cfg(all(test,target_arch=\"aarch64\",target_os=\"linux\",not(miri),not(loom)))",
];

fn unraw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

/// `inner_groups` returns the bracket group of each inner attribute, `#![..]`, among `entries`,
/// the tokens of one scope.
fn inner_groups(text: &str, entries: &[(usize, &Entry)]) -> Vec<usize> {
    (0..entries.len())
        .filter(|place| {
            word(text, entries[*place].1) == "#"
                && entries
                    .get(place + 1)
                    .is_some_and(|(_, entry)| word(text, entry) == "!")
        })
        .filter_map(|place| bracketed(entries, place + 2, Bracket::Square))
        .collect()
}

/// `inner_gate` is true where `entries`, the tokens of a file's top level or of an inline module's
/// body, hold an inner attribute that decides the scope from the inside: one whose name starts
/// with `cfg`, which sets whether or how the scope builds; `macro_use`, which carries the scope's
/// macros, a `unit_test!` among them, into the scope around it; or one that installs a `path`,
/// which moves the files of the modules the scope declares.
fn inner_gate(tokens: &Tokens, text: &str, entries: &[(usize, &Entry)]) -> bool {
    inner_groups(text, entries).into_iter().any(|group| {
        let inside = siblings(tokens, Some(group));
        inside.first().is_some_and(|(_, first)| {
            let name = unraw(word(text, first));
            name.starts_with("cfg") || name == "macro_use"
        }) || !path_values(tokens, text, &inside).is_empty()
    })
}

/// `installs_test` is true where `attribute`, the tokens of one attribute, has the path `test` or a
/// path that ends in `::test`, with or without arguments, or is a `cfg_attr` with such an attribute
/// after its predicate, directly or in another `cfg_attr`. `installs_test` strips any `r#` prefix
/// from each path segment before matching.
fn installs_test(tokens: &Tokens, text: &str, attribute: &[(usize, &Entry)]) -> bool {
    let end = attribute
        .iter()
        .position(|(_, entry)| {
            matches!(entry.kind(), Token::Group { .. }) || word(text, entry) == "="
        })
        .unwrap_or(attribute.len());
    let path: String = attribute[..end]
        .iter()
        .map(|(_, entry)| unraw(word(text, entry)))
        .collect();
    if path == "cfg_attr" {
        return attribute.len() == end + 1
            && bracketed(attribute, end, Bracket::Parenthesis).is_some_and(|list| {
                siblings(tokens, Some(list))
                    .split(|(_, entry)| word(text, entry) == ",")
                    .skip(1)
                    .any(|installed| installs_test(tokens, text, installed))
            });
    }
    path == "test" || path.ends_with("::test")
}

const RESERVED: [&str; 48] = [
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "do", "dyn",
    "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl", "in", "let",
    "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref", "return",
    "static", "struct", "trait", "true", "try", "type", "typeof", "unsafe", "unsized", "use",
    "virtual", "where", "while", "yield",
];

/// `listed_name` normalizes a module name to libtest's spelling in listed test names.
fn listed_name(name: &str) -> String {
    let bare = name.strip_prefix("r#").unwrap_or(name);
    if RESERVED.contains(&bare) {
        format!("r#{bare}")
    } else {
        bare.to_owned()
    }
}

/// `inner_attribute_mark` is true where `text` can hold an inner attribute: a `#` whose next
/// character behind the lexer's white space ([`rust_tokens::is_white`]) is `!`, or `/`, which can
/// open a comment ahead of the `!`. [`gated_file`] tokenizes a file only where this holds.
fn inner_attribute_mark(text: &str) -> bool {
    text.match_indices('#').any(|(at, _)| {
        text[at + 1..]
            .chars()
            .find(|next| !rust_tokens::is_white(*next))
            .is_some_and(|next| matches!(next, '!' | '/'))
    })
}

/// `gated_file` is true where the top level of the file at `path` holds an inner attribute that
/// [`inner_gate`] counts, so the file's own text decides whether or how its module builds.
fn gated_file(path: &Path) -> Result<bool, Error> {
    let text = rust_source(path)?;
    if !inner_attribute_mark(&text) {
        return Ok(false);
    }
    let tokens = tokens_of(path, &text)?;
    Ok(inner_gate(&tokens, &text, &siblings(&tokens, None)))
}

enum Place {
    Top,
    Module(Rc<str>, Result<Build, &'static str>),
    Nested,
}

/// `names_unit_test` is true where `text` holds the two words every `macro_rules! unit_test`
/// definition is written with. A text without them defines no `unit_test!`, so its reader skips
/// the tokenizer.
fn names_unit_test(text: &str) -> bool {
    text.contains("macro_rules") && text.contains("unit_test")
}

/// `unit_tests` returns every `macro_rules! unit_test` definition in the tokens of `text`. Each
/// definition's `form` records whether the definition matches a recognized form: a bare or
/// `#[cfg(test)]` item of the file, or a bare item of a top-level module under `#[cfg(test)]` or
/// `#[cfg(all(test, loom))]`.
fn unit_tests(path: &Path, text: &str) -> Result<Vec<UnitTest>, Error> {
    if !names_unit_test(text) {
        return Ok(Vec::new());
    }
    let tokens = tokens_of(path, text)?;
    let top = siblings(&tokens, None);
    let top_cfg = inner_gate(&tokens, text, &top);
    let mut found = Vec::new();
    let mut scopes = vec![(None, Place::Top)];
    while let Some((scope, place_of)) = scopes.pop() {
        let entries = siblings(&tokens, scope);
        let is = |place: usize, expected: &str| {
            entries
                .get(place)
                .is_some_and(|(_, entry)| word(text, entry) == expected)
        };
        let (mut after_module, mut after_test) = (false, false);
        let mut scope_cfg = matches!(place_of, Place::Top).then_some(top_cfg);
        let mut bodies = BTreeMap::new();
        for (place, (index, entry)) in entries.iter().enumerate() {
            let raw = is(place + 2, "r#unit_test");
            if is(place, "macro_rules")
                && is(place + 1, "!")
                && (raw || is(place + 2, "unit_test"))
                && let Some((body, _)) = entries
                    .get(place + 3)
                    .filter(|(_, body)| matches!(body.kind(), Token::Group { .. }))
            {
                let attributes = outer(&tokens, text, &entries, place);
                let bare = attributes.is_empty();
                let form = match &place_of {
                    _ if raw => Err(RAW),
                    Place::Nested => Err(OTHER_MODULE),
                    _ if top_cfg
                        || *scope_cfg
                            .get_or_insert_with(|| inner_gate(&tokens, text, &entries)) =>
                    {
                        Err(OTHER_ATTRIBUTE)
                    }
                    Place::Top if bare || attributes == ["cfg(test)"] => Ok(Build::Ordinary),
                    Place::Module(_, build) if bare => *build,
                    _ => Err(OTHER_ATTRIBUTE),
                };
                let rules = if form.is_ok() {
                    spelled(&tokens, text, *body)
                } else {
                    String::new()
                };
                found.push(UnitTest {
                    start: entry.range().start,
                    module: match &place_of {
                        Place::Module(name, _) => Some(name.clone()),
                        _ => None,
                    },
                    form,
                    after_module,
                    after_test,
                    rules,
                });
            } else if is(place, "mod")
                && let Some((_, name)) = entries.get(place + 1)
                && matches!(name.kind(), Token::Ident { .. })
            {
                after_module = true;
                if let Some(body) = bracketed(&entries, place + 2, Bracket::Brace) {
                    let visible = item_start(text, &entries, place);
                    let inside = match &place_of {
                        Place::Top => {
                            let build = match outer(&tokens, text, &entries, visible)
                                .iter()
                                .map(String::as_str)
                                .collect::<Vec<_>>()[..]
                            {
                                ["cfg(test)"] => Ok(Build::Ordinary),
                                ["cfg(all(test,loom))"] => Ok(Build::Loom),
                                _ => Err(OTHER_MODULE),
                            };
                            let listed = listed_name(word(text, name));
                            if !listed.is_ascii() {
                                let at = entry.range().start;
                                return Err(outside_ascii(path, text, at, &listed));
                            }
                            Place::Module(listed.into(), build)
                        }
                        _ => Place::Nested,
                    };
                    bodies.insert(body, inside);
                }
            } else if calls_macro(text, &entries, place) {
                after_test = true;
            } else if matches!(entry.kind(), Token::Group { .. }) {
                scopes.push((Some(*index), bodies.remove(index).unwrap_or(Place::Nested)));
            } else if is(place, "#")
                && bracketed(&entries, place + 1, Bracket::Square).is_some_and(|group| {
                    installs_test(&tokens, text, &siblings(&tokens, Some(group)))
                })
            {
                after_test = true;
            }
        }
    }
    found.sort_by_key(|item| item.start);
    Ok(found)
}

/// `root_marker` requires `definitions` to hold exactly one `unit_test!` of `root`, at the file's top
/// level in the ordinary build. It returns that definition, or a problem naming the failed requirement.
fn root_marker<'a>(root: &str, definitions: &'a [UnitTest]) -> Result<&'a UnitTest, Text> {
    let definition = match definitions {
        [] => {
            return Err(text!(
                root,
                " defines no unit_test! of the modules declared below it"
            ));
        }
        [definition] => definition,
        _ => return Err(misplaced(root, SEVERAL)),
    };
    match definition.form {
        Ok(Build::Ordinary) if definition.module.is_none() => Ok(definition),
        Ok(_) => Err(misplaced(root, OTHER_MODULE)),
        Err(words) => Err(misplaced(root, words)),
    }
}

/// `keeper_refusals` returns the words of each keeper rule that `item` breaks, in the order the check
/// reports them. If `item.form` is `Err(words)`, `keeper_refusals` returns only `words`. `placed` is
/// true when the keeper stands in the module whose tests it keeps. `counted` is the build that compiles
/// the file's tests.
fn keeper_refusals(item: &UnitTest, placed: bool, counted: Build) -> Vec<&'static str> {
    let build = match item.form {
        Ok(build) => build,
        Err(words) => return vec![words],
    };
    [
        (item.rules != handing("library_unit_test"), ELSEWHERE),
        (!placed, OTHER_PLACE),
        (item.after_module || item.after_test, BEHIND),
        (item.module.is_some() && build != counted, OTHER_BUILD),
    ]
    .into_iter()
    .filter_map(|(broken, words)| broken.then_some(words))
    .collect()
}

const OTHER_COMMAND: &str = " hands its tests to another macro than command_unit_test!";
const MODULE_BELOW: &str =
    " stands above a mod item, whose tests the library's target and cell_unit would both build";
const CALL_BELOW: &str = " stands above an item macro call whose expansion can declare a module, whose tests the library's target and cell_unit would both build";
const ENDED_AT: &str = ", and the macro's exemption ended at ";
const CALL_ENDED: &str = ": the check then takes the call as one whose expansion can declare a module, whose tests the library's target and cell_unit would both build";
const MOUNT_ENDED: &str =
    ": the check then takes the call as one whose expansion can declare a module it does not read";

fn module_below(loaded: &Loaded, path: &Path, start: usize) -> Result<Option<Text>, Error> {
    let text = rust_source(path)?;
    let tokens = tokens_of(path, &text)?;
    let entries = siblings(&tokens, None);
    let first = entries
        .iter()
        .position(|(_, entry)| entry.range().start > start)
        .unwrap_or(entries.len());
    let below = &entries[first..];
    let declared = (0..below.len()).any(|place| {
        word(&text, below[place].1) == "mod"
            && below
                .get(place + 1)
                .is_some_and(|(_, name)| matches!(name.kind(), Token::Ident { .. }))
    });
    if declared {
        return Ok(Some(MODULE_BELOW.into()));
    }
    if unlisted_call(&tokens, &text, below, false).is_some() {
        return Ok(Some(CALL_BELOW.into()));
    }
    let source = loaded.top.join(SOURCE);
    for name in listed_calls(&tokens, &text, below) {
        if let Some(file) = loaded.exempt.ended(&source, name)? {
            let call = " stands above a call of the macro ";
            return Ok(Some(text!(call, name, ENDED_AT, file, CALL_ENDED)));
        }
    }
    Ok(None)
}

/// `command_refusals` returns the words of each rule of a command module that `item` breaks, in the order
/// the check reports them. Its caller passes an `item` whose form [`unit_tests`] accepts.
fn command_refusals(item: &UnitTest, counted: Build) -> Vec<&'static str> {
    [
        (item.rules != handing("command_unit_test"), OTHER_COMMAND),
        (item.module.is_some(), OTHER_PLACE),
        (item.after_test, BEHIND_TEST),
        (item.form != Ok(counted), OTHER_BUILD),
    ]
    .into_iter()
    .filter_map(|(broken, words)| broken.then_some(words))
    .collect()
}

fn declares_keeper(path: &str, name: &str, words: &str) -> Text {
    text!(path, " declares the keeper ", name, words)
}

fn holds_no_line(path: &str, name: &str) -> Text {
    text!(path, " holds no mod line of the keeper ", name)
}

fn root_refusals(shown: &str, root: &UnitTest, target: &str, modules_above: bool) -> Vec<Text> {
    let mut problems = Vec::new();
    if root.rules != handing(target) {
        problems.push(misplaced(
            shown,
            &format!(" hands its tests to another macro than {target}!"),
        ));
    }
    if root.after_module && !modules_above {
        problems.push(text!(shown, " declares a module above its unit_test!"));
    }
    if root.after_test {
        problems.push(misplaced(shown, BEHIND_TEST));
    }
    problems
}

const FAILOVER_LIBRARY: [(&str, &str); 7] = [
    (
        "creation_replay_tests.rs",
        "failover::reconcile_tests::creation_replay::",
    ),
    (
        "detect_route_replay_tests.rs",
        "failover::detect_route_replay_tests::",
    ),
    (
        "loss_replay_tests.rs",
        "failover::reconcile_tests::loss_replay::",
    ),
    (
        "planned/request_tests.rs",
        "failover::planned::request::tests::",
    ),
    ("report/sha256_tests.rs", "failover::report::sha256_tests::"),
    (
        "standbys_replay_tests.rs",
        "failover::reconcile_tests::standbys_replay::",
    ),
    ("tenure_replay_tests.rs", "failover::tenure_replay_tests::"),
];

const STORAGE_LIBRARY: [(&str, &str); 42] = [
    ("barrier_tests.rs", "storage::barrier_tests::"),
    ("capture_replay_tests.rs", "storage::capture_replay_tests::"),
    ("churn_tests.rs", "storage::churn_tests::"),
    (
        "coverage_replay_tests.rs",
        "storage::coverage_replay_tests::",
    ),
    ("credit_model.rs", "storage::credit_model::"),
    ("device/arena_tests.rs", "storage::device::arena_tests::"),
    ("device/nic_tests.rs", "storage::device::nic_tests::"),
    ("device/pool_tests.rs", "storage::device::pool_tests::"),
    (
        "device/spdk/hardware_tests.rs",
        "storage::device::spdk::hardware_tests::",
    ),
    (
        "device/spdk/staging_tests.rs",
        "storage::device::spdk::staging_tests::",
    ),
    (
        "device/spdk/statistics/statistics_model.rs",
        "storage::device::spdk::statistics::statistics_model::",
    ),
    (
        "displaced_replay_tests.rs",
        "storage::displaced_replay_tests::",
    ),
    ("durable_prefix_model.rs", "storage::durable_prefix_model::"),
    ("escrow_model.rs", "storage::escrow_model::"),
    ("failed_write_model.rs", "storage::failed_write_model::"),
    ("fill_model.rs", "storage::fill_model::"),
    ("gate.rs", "storage::gate::tests::"),
    ("grace_model.rs", "storage::grace_model::"),
    ("init.rs", "storage::init::tests::"),
    ("join_replay_tests.rs", "storage::join_replay_tests::"),
    ("keyops_replay_tests.rs", "storage::keyops_replay_tests::"),
    ("lease.rs", "storage::lease::tests::"),
    ("litmus_tests.rs", "storage::litmus_tests::"),
    ("lookup_model.rs", "storage::lookup_model::"),
    ("lookup_tests.rs", "storage::lookup_tests::"),
    ("parked_model.rs", "storage::parked_model::"),
    ("policy_model.rs", "storage::policy_model::"),
    (
        "portable/segment_v2_barrier_tests.rs",
        "storage::portable::segment_v2_barrier_tests::",
    ),
    (
        "portable/segment_v2_tests.rs",
        "storage::portable::segment_v2_tests::",
    ),
    ("prefix_replay_tests.rs", "storage::prefix_replay_tests::"),
    ("publication_model.rs", "storage::publication_model::"),
    ("publication_tests.rs", "storage::publication_tests::"),
    ("readiness.rs", "storage::readiness::authority_model::"),
    ("record/crc32c_tests.rs", "storage::record::crc32c_tests::"),
    ("suffix_replay_tests.rs", "storage::suffix_replay_tests::"),
    (
        "volume/helpers_model.rs",
        "storage::volume::helpers_model::",
    ),
    (
        "volume/hit_checks_model.rs",
        "storage::volume::hit_checks_model::",
    ),
    (
        "volume/lifecycle_tests.rs",
        "storage::volume::lifecycle_tests::",
    ),
    ("volume/warm_model.rs", "storage::volume::warm_model::"),
    ("weak_memory_tests.rs", "storage::weak_memory_tests::"),
    ("writable_model.rs", "storage::writable_model::"),
    ("writable_tests.rs", "storage::writable_tests::"),
];

/// `Split` partitions a kernel crate module's unit tests between the library and dedicated test
/// targets. `module` is the module's path as libtest lists it; its directory below
/// `crates/kestrike/src` holds the same names with `/` between them. In [`own_unit_tests`] order,
/// `library` pairs each module file that defines its own `unit_test!` with the test-name prefix
/// the library target keeps.
struct Split {
    module: &'static str,
    target: &'static str,
    library: &'static [(&'static str, &'static str)],
    loom: &'static [&'static str],
    /// `inner` lists the trees below `module` whose tests build in a target of their own.
    inner: &'static [&'static Split],
    /// `commands` marks a tree whose `library` files hand their tests to `command_unit_test!`.
    commands: bool,
}

const FAILOVER: Split = Split {
    module: "failover",
    target: "failover_unit",
    library: &FAILOVER_LIBRARY,
    loom: &[],
    inner: &[],
    commands: false,
};

/// `HOST` is the second tree of `failover_unit`: `crates/kestrike/src/host/mod.rs` hands the tests of
/// `host` to that target, and the one module of `host` that keeps its tests in the library's target is one that the
/// Loom build alone compiles.
const HOST: Split = Split {
    module: "host",
    target: "failover_unit",
    library: &[("link_model.rs", "host::link::link_model::")],
    loom: &["link_model.rs"],
    inner: &[],
    commands: false,
};

const STORAGE_LOOM: [&str; 16] = [
    "credit_model.rs",
    "device/spdk/statistics/statistics_model.rs",
    "durable_prefix_model.rs",
    "escrow_model.rs",
    "failed_write_model.rs",
    "fill_model.rs",
    "grace_model.rs",
    "lookup_model.rs",
    "parked_model.rs",
    "policy_model.rs",
    "publication_model.rs",
    "readiness.rs",
    "volume/helpers_model.rs",
    "volume/hit_checks_model.rs",
    "volume/warm_model.rs",
    "writable_model.rs",
];

const STORAGE: Split = Split {
    module: "storage",
    target: "storage_unit",
    library: &STORAGE_LIBRARY,
    loom: &STORAGE_LOOM,
    inner: &CELL_UNIT,
    commands: false,
};

/// `split_of` is the tree whose lists judge `name`, a name of the lane script or the keyops driver:
/// [`HOST`] for a name below `host`, and [`STORAGE`] for every other.
fn split_of(name: &Text) -> &'static Split {
    if name.starts_with(&HOST.prefixes().module) {
        &HOST
    } else {
        &STORAGE
    }
}

const CELL_LIBRARY: [(&str, &str); 5] = [
    (
        "binding/kinds.rs",
        "storage::device::spdk::hardware_tests::cell::binding::kinds::",
    ),
    (
        "commands.rs",
        "storage::device::spdk::hardware_tests::cell::commands::",
    ),
    (
        "measure.rs",
        "storage::device::spdk::hardware_tests::cell::measure::",
    ),
    (
        "merge.rs",
        "storage::device::spdk::hardware_tests::cell::merge::",
    ),
    (
        "plan_tests/composed/measure.rs",
        "storage::device::spdk::hardware_tests::cell::plan_tests::composed::measure::",
    ),
];

const GATED_LIBRARY: [(&str, &str); 3] = [
    (
        "commands.rs",
        "storage::device::spdk::hardware_tests::gated::commands::",
    ),
    (
        "crash.rs",
        "storage::device::spdk::hardware_tests::gated::crash::",
    ),
    (
        "late_completion/mod.rs",
        "storage::device::spdk::hardware_tests::gated::late_completion::",
    ),
];

const CELL_TREE: Split = Split {
    module: "storage::device::spdk::hardware_tests::cell",
    target: "cell_unit",
    library: &CELL_LIBRARY,
    loom: &[],
    inner: &[],
    commands: true,
};

const GATED_TREE: Split = Split {
    module: "storage::device::spdk::hardware_tests::gated",
    target: "cell_unit",
    library: &GATED_LIBRARY,
    loom: &[],
    inner: &[],
    commands: true,
};

const BATCH_LIBRARY: [(&str, &str); 2] = [
    (
        "judged.rs",
        "storage::device::spdk::hardware_tests::batch::judged::",
    ),
    (
        "measure.rs",
        "storage::device::spdk::hardware_tests::batch::measure::",
    ),
];

const BATCH_TREE: Split = Split {
    module: "storage::device::spdk::hardware_tests::batch",
    target: "cell_unit",
    library: &BATCH_LIBRARY,
    loom: &[],
    inner: &[],
    commands: true,
};

const CELL_UNIT: [&Split; 3] = [&BATCH_TREE, &CELL_TREE, &GATED_TREE];

fn stem(file: &str) -> &str {
    let module = file.strip_suffix(".rs").unwrap_or(file);
    module.strip_suffix("/mod").unwrap_or(module)
}

/// `listed_path` returns the module path that libtest lists for `file` when `mod` items use Rust's
/// default file lookup.
fn listed_path(file: &str) -> String {
    let names: Vec<String> = stem(file).split('/').map(listed_name).collect();
    names.join("::")
}

/// `TestPrefixes` answers which target builds a test of a split's module, from the split's lists alone:
/// the one statement of that rule, which [`Split::routing`], [`Split::built`],
/// [`failover_unit_cited`], [`plant_targets`] and [`Keepers::kept`] ask.
struct TestPrefixes {
    /// The module's name followed by `::`.
    module: Text,
    /// The name prefixes of the tests the library target keeps.
    library: Vec<Text>,
    /// When `commands` is true, each `library` prefix keeps only its module's direct tests.
    commands: bool,
}

fn direct(name: &str, prefix: &str) -> bool {
    name.strip_prefix(prefix)
        .is_some_and(|rest| !rest.is_empty() && !rest.contains("::"))
}

impl TestPrefixes {
    fn kept(&self, name: &Text) -> bool {
        self.library.iter().any(|kept| {
            if !self.commands {
                return name.starts_with(kept);
            }
            match (name.to_str(), kept.to_str()) {
                (Some(name), Some(kept)) => direct(name, kept),
                _ => false,
            }
        })
    }

    /// Within `module`, the library target builds the tests `kept` selects. `builds` returns true
    /// for the remaining tests, which the dedicated target builds.
    fn builds(&self, name: &Text) -> bool {
        name.starts_with(&self.module) && !self.kept(name)
    }

    /// Whether the tree's own target builds `name`, a test of the tree: each test of a tree
    /// of commands, whose `mod.rs` hands its tests to the tree's own root macro and whose
    /// `library` files hand theirs to one that the library's root and the tree's own both
    /// expand to the test; and of any other tree each test that [`Self::builds`] selects.
    fn own(&self, name: &Text) -> bool {
        self.commands || self.builds(name)
    }

    fn names_tree(&self, name: &Text) -> bool {
        text!(name, "::") == self.module
    }

    fn library_lacks(&self, module: &Text) -> bool {
        let below = text!(module, "::");
        if self.commands {
            return below.starts_with(&self.module);
        }
        below.starts_with(&self.module)
            && !self
                .library
                .iter()
                .any(|kept| kept.starts_with(&below) || below.starts_with(kept))
    }
}

/// `Routing` groups problems found by [`Split::routing`] with the test names and prefixes used to
/// validate the dedicated target's inventory entry.
struct Routing {
    problems: Vec<Text>,
    prefixes: TestPrefixes,
    /// The tests the workspace job's records cite, through a record's tests or a control, less
    /// each one that a required target of another ordinary crate lists: the candidates of the
    /// routing to the kernel crate's targets. A member is no test that is known to exist or to
    /// build.
    cited: BTreeSet<Text>,
    /// The dedicated target's `tests` list in the committed inventory.
    declared: Vec<Text>,
}

impl Routing {
    fn builds(&self, name: &Text) -> bool {
        self.prefixes.builds(name)
    }

    fn library_lacks(&self, module: &Text) -> bool {
        self.prefixes.library_lacks(module)
    }
}

/// `Built` names the targets of the kernel package that build a test in a lane outside Loom. It is
/// what [`Split::built`] reads from the trees' lists.
struct Built {
    /// The module of the innermost tree that holds the name.
    module: &'static str,
    /// The name by which a keeper that the ordinary build compiles keeps it in the library's
    /// target: the name itself or, for a filter that is such a keeper's module whole, the name
    /// closed with `::`. A filter in a tree of commands holds none: the lists name the files of
    /// commands and cannot tell a command's name from a module that its file declares, so such a
    /// filter answers for no keeper.
    kept: Option<Text>,
    /// True where the library's target builds the name: where such a keeper keeps it and, for a
    /// filter, where such a keeper keeps a test below it.
    library: bool,
    /// The dedicated targets that build the name or, for a filter, a test below it.
    targets: Vec<&'static str>,
}

fn other_build(counted: Build) -> &'static str {
    match counted {
        Build::Ordinary => " for the Loom build alone, and the ordinary build compiles its tests",
        Build::Loom => " for the ordinary build, and the Loom build alone compiles its tests",
    }
}

/// A `LineRule` returns `None` for accepted attribute forms of a `mod` item and a diagnostic for
/// every other form.
type LineRule<'a> = &'a dyn Fn(&[String]) -> Option<&'static str>;

/// `directory` holds the module's `mod.rs`, and `shown` is that directory below
/// the checkout's top with a closing `/`.
/// `own` judges the
/// outer attributes of that file's own `mod` item where the item mounts the file of its module
/// by name. `above` judges the outer attributes of each `mod` item above that one. `beside`
/// judges the outer attributes the file's own item carries beside the `#[path]` that mounts the
/// file.
struct Tree<'a> {
    directory: &'a Path,
    shown: &'a str,
    above: LineRule<'a>,
    own: LineRule<'a>,
    beside: LineRule<'a>,
}

enum Mount {
    /// `Absent` means the chain ends above the file: a link holds zero declarations of the next
    /// segment, declares the file's own module inline, carries a `path` above the last link, or
    /// names a module whose file does not exist. `Absent` holds the diagnostic of the first
    /// failing link from the tree's `mod.rs`.
    Absent(Text),
    /// `Declared` holds `None` where each link is one `mod` item that the tree's `above` or `own`
    /// admits and that its outer attributes alone gate. Otherwise it holds the diagnostic of the
    /// first failing link from the tree's `mod.rs`.
    Declared(Option<Text>),
}

struct Items {
    /// `inner_gate` records whether the file's top level holds an inner attribute that
    /// [`inner_gate`] counts.
    inner_gate: bool,
    inner_path: bool,
    call: Option<String>,
    listed: Vec<&'static str>,
    lines: Vec<Line>,
}

/// `Parents` keeps each file that the chains of one rule read. `wraps` is [`Loaded::wraps`].
#[derive(Default)]
struct Parents {
    wraps: bool,
    files: BTreeMap<PathBuf, Arc<Items>>,
}

impl Parents {
    fn new() -> Self {
        Self::default()
    }

    fn of(loaded: &Loaded) -> Result<Self, Error> {
        let mut parents = Self::new();
        parents.wraps = loaded.wraps()?;
        Ok(parents)
    }
}

/// `parent_file` names the file, relative to `directory`, that declares the modules below `above`,
/// a module path relative to `directory` with `/` between its segments: `mod.rs` for an empty
/// `above`, `<above>/mod.rs` if that file exists, and `<above>.rs` otherwise.
fn parent_file(directory: &Path, above: &str) -> Result<PathBuf, Error> {
    if above.is_empty() {
        return Ok(PathBuf::from("mod.rs"));
    }
    let nested = Path::new(above).join("mod.rs");
    let path = directory.join(&nested);
    match fs::symlink_metadata(&path) {
        Ok(status) if status.is_file() => Ok(nested),
        Ok(_) => Ok(PathBuf::from(format!("{above}.rs"))),
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ENOTDIR) =>
        {
            Ok(PathBuf::from(format!("{above}.rs")))
        }
        Err(error) => Err(fault(format!("{}: {error}", path.display()))),
    }
}

fn cached<'a>(directory: &Path, file: &Path, parents: &'a mut Parents) -> Result<&'a Items, Error> {
    let wraps = parents.wraps;
    Ok(match parents.files.entry(directory.join(file)) {
        std::collections::btree_map::Entry::Occupied(held) => held.into_mut(),
        std::collections::btree_map::Entry::Vacant(place) => {
            let text = rust_source(place.key())?;
            let read = || items(place.key(), &text, wraps).map(Arc::new);
            let items = ITEMS[usize::from(wraps)].of(&text, file, read)?;
            place.insert(items)
        }
    })
}

/// The [`Items`] of `text`, which stands at `path`. It reads no file.
fn items(path: &Path, text: &str, wraps: bool) -> Result<Items, Error> {
    let tokens = tokens_of(path, text)?;
    let lines = lines(&tokens, text, None, wraps);
    plain_names(path, text, &lines)?;
    let top = siblings(&tokens, None);
    let inner: Vec<Vec<(usize, &Entry)>> = inner_groups(text, &top)
        .into_iter()
        .map(|group| siblings(&tokens, Some(group)))
        .collect();
    Ok(Items {
        inner_gate: inner_gate(&tokens, text, &top),
        inner_path: inner
            .iter()
            .any(|attribute| !path_values(&tokens, text, attribute).is_empty()),
        call: unlisted_call(&tokens, text, &top, wraps),
        listed: listed_calls(&tokens, text, &top),
        lines,
    })
}

/// `Declaration` is what [`declaration`] finds for one module name among the `mod` items of one
/// scope, each item's name compared without its `r#`. It reads the `path` values of every file
/// `mod` item of another name first, each joined to the scope's directory by [`resolved`], so a
/// second mount of the module's files outranks the count of the items of the name.
enum Declaration {
    /// No item has the name.
    Absent,
    /// A file `mod` item of another name mounts one of the module's files through `#[path]`.
    Renamed,
    /// A file `mod` item of another name carries a `path` whose value is unread or leaves the
    /// tree, so the scope can mount the module's file under another name.
    Unread,
    /// The item at this index is the one item of the name.
    One(usize),
    /// Two or more items have the name.
    Several,
}

fn unread_path(shown: &str, name: &str) -> Text {
    text!(
        shown,
        " holds a #[path] attribute this check cannot resolve, so it reads no mount of the keeper ",
        name
    )
}

fn default_files(module: &str) -> [String; 2] {
    [format!("{module}.rs"), format!("{module}/mod.rs")]
}

/// `lines` contains the `mod` items from a single scope. `base` is the directory that the
/// scope's `path` values join, and `files` holds the files that count as the module's own.
fn declaration(lines: &[Line], name: &str, base: &str, files: &[String]) -> Declaration {
    let mut renamed = false;
    for line in lines
        .iter()
        .filter(|line| line.file && unraw(&line.name) != name)
    {
        for path in &line.paths {
            match path.as_deref().and_then(|path| resolved(base, path)) {
                None => return Declaration::Unread,
                Some(file) => renamed |= files.contains(&file),
            }
        }
    }
    if renamed {
        return Declaration::Renamed;
    }
    let mut named: Vec<usize> = (0..lines.len())
        .filter(|at| unraw(&lines[*at].name) == name)
        .collect();
    if named.len() > 1 {
        named.retain(|at| lines[*at].attributes != ["cfg(not(test))"]);
    }
    match named[..] {
        [] => Declaration::Absent,
        [at] => Declaration::One(at),
        _ => Declaration::Several,
    }
}

fn ordinary_line(attributes: &[String]) -> Option<&'static str> {
    match attributes {
        [one] if ORDINARY_LINES.contains(&one.as_str()) => None,
        [one] if LOOM_LINES.contains(&one.as_str()) => Some(other_build(Build::Ordinary)),
        _ => Some(UNREAD_LINE),
    }
}

fn net_line(attributes: &[String]) -> Option<&'static str> {
    match attributes {
        [] => None,
        _ => ordinary_line(attributes),
    }
}

fn failover_line(attributes: &[String]) -> Option<&'static str> {
    match attributes {
        [one] if HOLDER_LINES.contains(&one.as_str()) => None,
        _ => net_line(attributes),
    }
}

const OTHER_FILE: &str = " without one #[path] this check resolves to the keeper's file";
const OTHER_SPELLING: &str = " names a module in another spelling than libtest lists";

/// `path_mount` checks the keeper's `mod` item when `file` has a nonstandard module path. It
/// returns `beside`'s judgment of the item's other attributes where exactly one attribute is a
/// `#[path]` attribute and `line.paths` contains exactly one entry, `Some(path)`, with `path`
/// resolving to `file` relative to `base`. Any `..` component disqualifies the mount even when
/// `resolved(base, path)` yields `file`. So does a final component that is empty or `.`: such a
/// path names `file` as a directory.
fn path_mount(line: &Line, base: &str, file: &str, beside: LineRule<'_>) -> Option<&'static str> {
    let others: Vec<String> = line
        .attributes
        .iter()
        .filter(|attribute| !attribute.starts_with("path="))
        .cloned()
        .collect();
    let plain = |path: &str| {
        !path.split('/').any(|name| name == "..")
            && !matches!(path.rsplit('/').next(), Some("" | "."))
    };
    let mounts = others.len() + 1 == line.attributes.len()
        && matches!(&line.paths[..], [Some(path)] if plain(path) && resolved(base, path).as_deref() == Some(file));
    if mounts {
        beside(&others)
    } else {
        Some(OTHER_FILE)
    }
}

/// `chain` reads the `mod` items from the tree's `mod.rs` down to `file`, a path below the tree's
/// directory. `module` gives the slash-separated module path of `file` relative to the tree's
/// module, and `chain` reads one item for each segment. A file `mod` line leads to the declarations
/// of the module's file, an inline module to the `mod` items of its body. `chain` returns
/// `Mount::Absent` for a link with zero declarations of its segment and for a final inline module. A link
/// that a call of [`WRAPPER`] declares is broken: the targets that drop the call drop the keeper.
/// A link above the last that carries a `path` loads its module from that path, and a file `mod`
/// line with a missing module file ends the chain at that link. `chain` returns `Mount::Absent`
/// in both cases.
/// An inline module with an inner `cfg` breaks its link, and so does a file whose top level holds
/// one. For each remaining nonfinal link, `tree.above` checks the attributes. For a remaining final
/// file declaration, `tree.own` checks them when `file` equals `{module}.rs` or `{module}/mod.rs`,
/// and [`path_mount`] checks the item for every other `file`. `chain` keeps the first broken link's
/// diagnostic and reads the deeper links.
/// A segment that [`declaration`] finds as `Renamed`, `Unread` or `Several` ends the read at its
/// link: `chain` returns `Mount::Declared` with the first broken link's diagnostic.
fn chain(tree: &Tree, module: &str, file: &str, parents: &mut Parents) -> Result<Mount, Error> {
    let segments: Vec<&str> = module.split('/').collect();
    let (mut parent, mut inline): (PathBuf, Vec<usize>) = (PathBuf::from("mod.rs"), Vec::new());
    let mut failed = None;
    let own = [file.to_owned()];
    let mut end = 0;
    for (depth, name) in segments.iter().enumerate() {
        let above = &module[..end];
        end += name.len() + usize::from(depth > 0);
        let reached = &module[..end];
        let shown = || format!("{}{}", tree.shown, parent.display());
        let keeper = |words: &str| declares_keeper(&shown(), name, words);
        let absent = || holds_no_line(&shown(), name);
        let items = cached(tree.directory, &parent, parents)?;
        let gated = inline.is_empty() && items.inner_gate;
        let mut lines = &items.lines[..];
        for at in &inline {
            lines = &lines[*at].inner;
        }
        let base = if inline.is_empty() {
            parent
                .parent()
                .map(Path::to_string_lossy)
                .unwrap_or_default()
        } else {
            above.into()
        };
        let last = depth + 1 == segments.len();
        let defaults = default_files(reached);
        let by_name = defaults.iter().any(|named| named == file);
        let files: &[String] = if last && !by_name { &own } else { &defaults };
        let at = match declaration(lines, name, &base, files) {
            Declaration::Absent => return Ok(Mount::Absent(failed.unwrap_or_else(absent))),
            Declaration::Renamed => {
                let renamed = keeper(RENAMED);
                return Ok(Mount::Declared(failed.or(Some(renamed))));
            }
            Declaration::Unread => {
                return Ok(Mount::Declared(
                    failed.or(Some(unread_path(&shown(), name))),
                ));
            }
            Declaration::Several => {
                let several = keeper(" in several mod lines");
                return Ok(Mount::Declared(failed.or(Some(several))));
            }
            Declaration::One(at) => at,
        };
        let line = &lines[at];
        if last && !line.file {
            return Ok(Mount::Absent(failed.unwrap_or_else(absent)));
        }
        if !last && !line.paths.is_empty() {
            return Ok(Mount::Absent(failed.unwrap_or_else(|| keeper(UNREAD_LINE))));
        }
        let refused = if line.wrapped {
            Some(WRAPPED)
        } else if gated || line.inner_gate {
            Some(UNREAD_LINE)
        } else if !last {
            (tree.above)(&line.attributes)
        } else if by_name {
            (tree.own)(&line.attributes)
        } else {
            path_mount(line, &base, file, tree.beside)
        };
        if let Some(words) = refused {
            failed.get_or_insert_with(|| keeper(words));
        }
        if !line.file {
            inline.push(at);
        } else if !last {
            let next = parent_file(tree.directory, reached)?;
            let path = tree.directory.join(&next);
            if !parents.files.contains_key(&path) && !stands(&path)? {
                return Ok(Mount::Absent(failed.unwrap_or_else(|| keeper(NO_FILE))));
            }
            parent = next;
            inline.clear();
        }
    }
    Ok(Mount::Declared(failed))
}

/// `root_link` returns the problem of the link above each chain of `tree`, one of [`CENSUSED`]: its declaration
/// in the crate's `mod.rs`, which every target of the crate includes. A call of [`WRAPPER`] there is the problem
/// also where a plain declaration under another `cfg` stands beside it. A plain one alone is held to the forms
/// of [`failover_line`]. A root with no line of the tree's name gives this check nothing to judge. A split of
/// another name hangs on the link of the tree that it stands in.
fn root_link(loaded: &Loaded, tree: &str) -> Result<Option<Text>, Error> {
    let source = loaded.top.join(SOURCE);
    if !CENSUSED.contains(&tree) || !stands(&source.join("mod.rs"))? {
        return Ok(None);
    }
    let mut parents = Parents::of(loaded)?;
    let lines = &cached(&source, Path::new("mod.rs"), &mut parents)?.lines;
    let held = lines.iter().filter(|line| unraw(&line.name) == tree);
    let words = match held.collect::<Vec<_>>()[..] {
        [] => None,
        ref held if held.iter().any(|line| line.wrapped) => Some(WRAPPED),
        [line] if line.file && !line.moved => failover_line(&line.attributes),
        _ => Some(UNREAD_LINE),
    };
    Ok(words.map(|words| declares_keeper(&format!("{SOURCE}/mod.rs"), tree, words)))
}

fn stands(path: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                || error.raw_os_error() == Some(libc::ENOTDIR) =>
        {
            Ok(false)
        }
        Err(error) => Err(fault(format!("{}: {error}", path.display()))),
    }
}

/// `may_keep` is false where the file at `path` reads and [`names_unit_test`] rules its text out.
/// A file that does not read may keep: its reader then reports the fault.
fn may_keep(path: &Path) -> bool {
    read(path).map_or(true, |text| names_unit_test(&text))
}

/// `Loads` is what [`loads`] finds. `again` holds each file that a `path` attribute names or that a module
/// behind one loads, with the first file that declares it and the words of its refusal.
#[derive(Default)]
struct Loads {
    files: BTreeMap<String, (String, &'static str)>,
    again: BTreeMap<String, (String, &'static str)>,
    unread: Option<String>,
    calls: BTreeSet<(String, String, String, bool)>,
    walked: BTreeSet<(String, String, bool)>,
}

impl Loads {
    fn load(&mut self, target: String, file: &str, words: &'static str, behind: bool) {
        let again = behind.then_some(&mut self.again);
        for held in again.into_iter().chain([&mut self.files]) {
            let before = held.get(&target);
            if before.is_none_or(|(held, _)| file < held.as_str()) {
                held.insert(target.clone(), (file.to_owned(), words));
            }
        }
    }
}

fn beside(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(above, _)| above)
}

const SCOPE_VISITS: usize = 4096;
const EXPANSIONS: usize = 65_536;
const WALK_BYTES: usize = 1 << 26;

/// `Walk` counts what a walk of inline modules takes: the scopes and the items of one file, and the bytes of
/// the module paths that the whole walk builds.
#[derive(Default)]
struct Walk {
    visits: usize,
    expansions: usize,
    bytes: usize,
}

impl Walk {
    /// `visit` counts one more scope of `file` below `directory`, whose items are `lines` and whose paths take
    /// `bytes` ([`copied`]). It is a fault that names the file where the walk passes a bound.
    fn visit(
        &mut self,
        directory: &Path,
        file: &str,
        lines: &[Line],
        bytes: usize,
    ) -> Result<(), Error> {
        let paths: usize = lines.iter().map(|line| line.paths.len()).sum();
        self.visits += 1;
        self.expansions = (self.expansions.saturating_add(lines.len())).saturating_add(paths);
        self.bytes = self.bytes.saturating_add(bytes);
        let over = if self.visits > SCOPE_VISITS {
            format!(
                "the path attributes of its inline modules give more than {SCOPE_VISITS} scopes to walk"
            )
        } else if self.expansions > EXPANSIONS {
            format!(
                "the scopes of its inline modules give more than {EXPANSIONS} mod items and paths to walk"
            )
        } else if self.bytes > WALK_BYTES {
            format!("the walk of its tree builds more than {WALK_BYTES} bytes of module paths")
        } else {
            return Ok(());
        };
        Err(fault(format!("{}: {over}", directory.join(file).display())))
    }
}

/// `copied` returns an upper bound on the bytes of the module paths that [`loads`] builds for one
/// scope: the call records, each item's path below `named`, each `path` value joined to `joins`,
/// and the default files of each item, with the copies of `file` beside them and the copies the
/// walk keeps of each file it visits.
fn copied(lines: &[Line], calls: &[&str], file: &str, joins: &str, named: &str) -> usize {
    let sum = |parts: &[usize]| {
        parts
            .iter()
            .fold(0_usize, |sum, part| sum.saturating_add(*part))
    };
    let mut bytes = 0_usize;
    for name in calls {
        let record = sum(&[named.len(), joins.len(), file.len(), file.len()]);
        bytes = sum(&[bytes, record, name.len(), name.len()]);
    }
    for line in lines {
        let below = sum(&[named.len(), 1, line.name.len()]);
        let defaults = sum(&[below.saturating_mul(10), 30, file.len(), file.len()]);
        bytes = sum(&[bytes, below, defaults]);
        for path in &line.paths {
            let target = sum(&[joins.len(), 1, path.as_deref().map_or(0, str::len)]);
            bytes = sum(&[bytes, target.saturating_mul(5), file.len()]);
        }
    }
    bytes
}

/// Files of one directory, each with the module path at which its declaration stands.
type Starts = Vec<(String, String)>;

/// `loaded_file` is the file below `directory` that a `path` value of a scope at `joins` names, also where the
/// value climbs out of `directory` and back in, and `None` where it ends outside.
fn loaded_file(directory: &Path, joins: &str, path: &str) -> Option<String> {
    resolved(joins, path).or_else(|| {
        let from =
            |below: &str, path: &str| resolved(&directory.join(below).to_string_lossy(), path);
        let (target, top) = (from(joins, path)?, from("", "")?);
        let below = Path::new(&target).strip_prefix(top).ok()?;
        Some(below.to_string_lossy().into_owned())
    })
}

/// `loads` walks the module files that the `starts` reach. Each file and each scope of the walk carries whether
/// a `path` attribute stands on its way.
fn loads(directory: &Path, starts: Starts, parents: &mut Parents) -> Result<Loads, Error> {
    let mut found = Loads::default();
    let plain = |(file, named)| (file, named, false);
    let mut pending: Vec<_> = starts.into_iter().map(plain).collect();
    let mut walk = Walk::default();
    while let Some((file, named, behind)) = pending.pop() {
        let place = (file.clone(), named.clone(), behind);
        if !stands(&directory.join(&file))? || !found.walked.insert(place) {
            continue;
        }
        let items = cached(directory, Path::new(&file), parents)?;
        if items.inner_path && found.unread.as_ref().is_none_or(|held| file < *held) {
            found.unread = Some(file.clone());
        }
        let own = beside(&file).to_owned();
        let top = (&items.lines[..], &items.call, &items.listed);
        let mut scopes = vec![(top, own, named, behind)];
        (walk.visits, walk.expansions) = (0, 0);
        while let Some(((lines, call, listed), joins, named, behind)) = scopes.pop() {
            let names: Vec<&str> = (call.iter().map(String::as_str))
                .chain(listed.iter().copied())
                .collect();
            let bytes = copied(lines, &names, &file, &joins, &named);
            walk.visit(directory, &file, lines, bytes)?;
            let calls = call
                .iter()
                .map(|name| (name.clone(), false))
                .chain(listed.iter().map(|name| ((*name).to_owned(), true)));
            for (name, listed) in calls {
                found
                    .calls
                    .insert((named.clone(), file.clone(), name.clone(), listed));
                if joins != named {
                    found
                        .calls
                        .insert((joins.clone(), file.clone(), name, listed));
                }
            }
            for line in lines {
                let name = unraw(&line.name);
                let below = if named.is_empty() {
                    name.to_owned()
                } else {
                    format!("{named}/{name}")
                };
                let mut targets = Vec::new();
                for path in &line.paths {
                    let target = path.as_deref();
                    match target.and_then(|path| loaded_file(directory, &joins, path)) {
                        Some(target) => targets.push(target),
                        None if found.unread.as_ref().is_none_or(|held| file < *held) => {
                            found.unread = Some(file.clone());
                        }
                        None => {}
                    }
                }
                if line.file {
                    for target in targets {
                        found.load(target.clone(), &file, RENAMED, true);
                        let own = beside(&target).to_owned();
                        pending.push((target, own, true));
                    }
                    if !line.moved {
                        let [flat, nested] = default_files(&below);
                        let words = if name == "mod" { RAW_MOD } else { BELOW_PATH };
                        found.load(flat.clone(), &file, words, behind);
                        found.load(nested.clone(), &file, BELOW_PATH, behind);
                        pending.push((flat, below.clone(), behind));
                        pending.push((nested, below, behind));
                    }
                } else {
                    let inside = (&line.inner[..], &line.call, &line.listed);
                    for target in targets {
                        scopes.push((inside, target.clone(), target, true));
                    }
                    if !line.moved {
                        scopes.push((inside, below.clone(), below, behind));
                    }
                }
            }
        }
    }
    Ok(found)
}

/// One wrapped declaration that the check refuses for what stands below it: the file under the crate's
/// sources that holds it, whether it is the link that [`root_link`] judges, the refusal, and the keepers that
/// the walk below it reaches.
pub(super) struct Dropped {
    file: String,
    link: bool,
    problem: Text,
    keepers: Vec<String>,
}

const UNFOLLOWED: &str = " inside a call of test_module!, and below it ";

impl Dropped {
    fn in_tree(&self, tree: &str) -> bool {
        Path::new(&self.file).starts_with(tree)
    }
}

/// One scope of [`scopes_in`]: whether it is the top, its items, and the directories from which a `path` value
/// and a file module load there.
type Scope<'a> = (bool, &'a [Line], String, String);

/// `scopes_in` gives each scope of `file` whose items are `lines`, the file's top and the body of each inline
/// module. A file not named `mod.rs` loads from the directory of its stem where its name mounts it, and from
/// its own where `own` is true: where a `#[path]` can mount it, or where it can be a crate's root. A `#[path]`
/// on an inline module at the top of a file counts from the file's own directory in each case. The bounds of
/// [`Walk`] hold for the file, below `source`.
fn scopes_in<'a>(
    source: &Path,
    file: &str,
    own: bool,
    lines: &'a [Line],
) -> Result<Vec<Scope<'a>>, Error> {
    let module = Path::new(file).file_name() == Some("mod.rs".as_ref());
    let bases = [
        (own || module).then(|| beside(file)),
        (!module).then(|| stem(file)),
    ];
    let top = |base: &str| (true, lines, beside(file).to_owned(), base.to_owned());
    let mut pending: Vec<_> = bases.into_iter().flatten().map(top).collect();
    let mut found = Vec::new();
    let mut walk = Walk::default();
    while let Some((top, lines, joins, base)) = pending.pop() {
        walk.visit(source, file, lines, copied(lines, &[], file, &joins, &base))?;
        for line in lines.iter().filter(|line| !line.file) {
            let below = resolved(&base, unraw(&line.name)).unwrap_or_default();
            let paths = line.paths.iter().flatten();
            let moved = paths.filter_map(|path| resolved(&joins, path));
            let bases = moved.chain((!line.moved).then_some(below));
            pending.extend(bases.map(|base| (false, &line.inner[..], base.clone(), base)));
        }
        found.push((top, lines, joins, base));
    }
    Ok(found)
}

/// `wraps_in` gives each declaration that a call of [`WRAPPER`] holds in `file` of `source`, in an inline
/// module as at the top: its name, whether it stands at the top, and each file at which its module can stand
/// with the module's path, by the directories of [`scopes_in`].
fn wraps_in(
    source: &Path,
    file: &str,
    own: bool,
    parents: &mut Parents,
) -> Result<Vec<(String, bool, Starts)>, Error> {
    let items = cached(source, Path::new(file), parents)?;
    let mut found: BTreeMap<(usize, String, bool), Starts> = BTreeMap::new();
    for (top, lines, _, base) in scopes_in(source, file, own, &items.lines)? {
        for line in lines.iter().filter(|line| line.wrapped) {
            let name = unraw(&line.name);
            let below = resolved(&base, name).unwrap_or_default();
            let files = default_files(&below).map(|file| (file, below.clone()));
            let held = found.entry((line.start, name.to_owned(), top)).or_default();
            held.extend(files);
        }
    }
    Ok(found
        .into_iter()
        .map(|((_, name, top), files)| (name, top, files))
        .collect())
}

/// `open_call` gives the name of the first macro call that stands as an item of the file at `path`, at its top
/// level or in an inline module, and whose expansion can load a module: not one that [`wrapper_call`] reads,
/// nor one of [`ITEM_MACROS`] or of a macro that the file defines ahead of it with no macro call in the body.
/// That definition stands in the call's own scope under no attribute, and no `mod` stands ahead of the call: a
/// module under `macro_use` can put another macro in its place, by its own file too. Such a call counts too where a
/// `mod` stands among its arguments, and one of the file's own macros where a macro call does.
fn open_call(path: &Path) -> Result<Option<String>, Error> {
    let text = rust_source(path)?;
    let tokens = tokens_of(path, &text)?;
    let all = tokens.entries();
    let quiet = |called: &str, entries: &[(usize, &Entry)], place: usize| {
        let defined = |head: usize| {
            let named = |(name, _): &(usize, usize)| unraw(word(&text, &all[*name])) == called;
            let head = Some(head).filter(|at| word(&text, &all[*at]) == "macro_rules");
            head.and_then(|at| definition(all, at, &text)).filter(named)
        };
        let loads = |body: usize| holds_mod(all, &text, body) || calls_outside(all, &text, body);
        let bare = (0..place).filter(|at| outer_groups(&text, entries, *at).is_empty());
        bare.into_iter().any(|at| defined(entries[at].0).is_some())
            && (0..entries[place].0).all(|at| {
                word(&text, &all[at]) != "mod" && defined(at).is_none_or(|(_, body)| !loads(body))
            })
    };
    let mut scopes = vec![None];
    while let Some(scope) = scopes.pop() {
        let entries = siblings(&tokens, scope);
        for place in 0..entries.len() {
            if calls_macro(&text, &entries, place) {
                let called = unraw(word(&text, entries[place].1));
                // [`names_root`] refuses a file that calls a root macro by its name.
                let known = called.ends_with("_unit_test")
                    || ITEM_MACROS.iter().any(|(name, _)| *name == called);
                let inside = entries[place + 2].0;
                let pathed = place > 0 && word(&text, entries[place - 1].1) == "::";
                let own =
                    !pathed && quiet(called, &entries, place) && !calls_outside(all, &text, inside);
                let loads = holds_mod(all, &text, inside) || !known && !own;
                if loads && wrapper_call(&tokens, &text, &entries, place).is_none() {
                    return Ok(Some(called.to_owned()));
                }
            } else if word(&text, entries[place].1) == "mod" {
                scopes.extend(bracketed(&entries, place + 2, Bracket::Brace).map(Some));
            }
        }
    }
    Ok(None)
}

impl Loaded<'_> {
    /// `dropped` follows the modules below each wrapped declaration of the crate, once a run: by file, by inline
    /// module and by `#[path]`, whatever `cfg` stands on the way, within the bounds of [`loads`]. A target
    /// that drops the wrap drops each of them, so the declaration is refused where one defines a `unit_test!` of
    /// its own, also where that keeper's own chain stands plain elsewhere, and where a macro call on the way can
    /// load a file that this check does not follow. [`unwalked`] refuses a `#[path]` that does not resolve.
    fn dropped(&self) -> Result<&[Dropped], Error> {
        if let Some(held) = self.dropped.get() {
            return Ok(held);
        }
        let source = self.top.join(SOURCE);
        let mut parents = Parents::of(self)?;
        let (mut files, mut found) = (Vec::new(), Vec::new());
        // The last component of each value that a `path` attribute installs in the crate's sources.
        let mut mounted = BTreeSet::new();
        let mut pending: Vec<PathBuf> = parents.wraps.then(|| source.clone()).into_iter().collect();
        while let Some(directory) = pending.pop() {
            for (path, kind) in listed(&directory)? {
                if kind.is_dir() {
                    pending.push(path);
                } else if rust_file(&path)
                    && let Ok(text) = read(&path)
                {
                    // A `#[path]` whose value ends otherwise mounts no file that [`unwalked`] passes.
                    if ["path", ".rs\""].iter().all(|word| text.contains(word)) {
                        mounted.extend(mounted_names(&path, &text)?);
                    }
                    if text.contains(WRAPPER) {
                        let file = path.strip_prefix(&source).unwrap_or(&path);
                        files.push(file.to_string_lossy().into_owned());
                    }
                }
            }
        }
        files.sort();
        for file in files {
            let shown = format!("{SOURCE}/{file}");
            let own = file
                .rsplit('/')
                .next()
                .is_some_and(|name| name == file || mounted.contains(name));
            for (name, top, starts) in wraps_in(&source, &file, own, &mut parents)? {
                let below = loads(&source, starts, &mut parents)?;
                let mut keepers = Vec::new();
                for (walked, ..) in &below.walked {
                    let path = source.join(walked);
                    if may_keep(&path) && !unit_tests(&path, &rust_source(&path)?)?.is_empty() {
                        keepers.push(walked.clone());
                    }
                }
                let mut unread = None;
                for (_, holder, called, listed) in &below.calls {
                    let open = match listed {
                        true => (self.exempt.ended(&source, called)?).map(|_| called.clone()),
                        false => open_call(&source.join(holder))?,
                    };
                    if let Some(open) = open.filter(|_| unread.is_none()) {
                        unread = Some(text!(
                            SOURCE,
                            "/",
                            holder,
                            " calls the macro ",
                            open,
                            MACRO_MOUNT
                        ));
                    }
                }
                let problem = match (keepers.is_empty(), unread) {
                    (false, _) => declares_keeper(&shown, &name, WRAPPED),
                    (true, Some(unread)) => {
                        text!(shown, " declares the module ", name, UNFOLLOWED, unread)
                    }
                    (true, None) => continue,
                };
                let file = file.clone();
                // [`root_link`] reads the top level of the crate's `mod.rs` alone.
                let link = top && file == "mod.rs" && CENSUSED.contains(&&*name);
                found.push(Dropped {
                    file,
                    link,
                    problem,
                    keepers,
                });
            }
        }
        Ok(self.dropped.get_or_init(|| found))
    }

    /// `dropped_in` gives the refusals of [`Loaded::dropped`] for a keeper below a wrap in the files below `tree`
    /// that no problem of `held` ends with already, as one of the keeper's own chain does.
    fn dropped_in(&self, tree: &str, held: &[Text]) -> Result<Vec<Text>, Error> {
        let wraps = self.dropped()?.iter();
        let here = wraps.filter(|wrap| wrap.in_tree(tree) && !wrap.keepers.is_empty());
        let new = here.filter(|wrap| !held.iter().any(|held| held.ends_with(&wrap.problem)));
        Ok(new.map(|wrap| wrap.problem.clone()).collect())
    }
}

fn path_mounted(
    exempt: &Exempt,
    directory: &Path,
    unreached: Vec<(String, Text)>,
    loads: &Loads,
) -> Result<Vec<(String, Vec<UnitTest>, Text)>, Error> {
    let source = directory.parent().unwrap_or(directory);
    let mut found = Vec::new();
    for (file, link) in unreached {
        let name = stem(&file).rsplit('/').next().unwrap_or_default();
        let problem = if let Some((parent, words)) = loads.files.get(&file) {
            declares_keeper(&format!("{NET}{parent}"), name, words)
        } else if let Some(parent) = &loads.unread {
            unread_path(&format!("{NET}{parent}"), name)
        } else {
            let mut call: Option<(&String, &String, Option<&Path>)> = None;
            for (scope, holder, called, listed) in &loads.calls {
                let reaches = scope.is_empty()
                    || file
                        .strip_prefix(scope.as_str())
                        .is_some_and(|rest| rest.starts_with('/'));
                if !reaches || call.is_some_and(|held| (held.0, held.1) <= (holder, called)) {
                    continue;
                }
                let ended = match listed {
                    true => exempt.ended(source, called)?,
                    false => None,
                };
                if *listed && ended.is_none() {
                    continue;
                }
                call = Some((holder, called, ended));
            }
            match call {
                Some((holder, called, ended)) => text!(
                    NET,
                    holder,
                    " calls the macro ",
                    called,
                    " beside or above the keeper ",
                    name,
                    ended.map_or_else(
                        || Text::from(MACRO_MOUNT),
                        |file| text!(ENDED_AT, file, MOUNT_ENDED)
                    )
                ),
                None => text!(
                    "the keeper ",
                    NET,
                    file,
                    " has no mount this check reads: ",
                    link
                ),
            }
        };
        let path = directory.join(&file);
        let items = unit_tests(&path, &rust_source(&path)?)?;
        if !items.is_empty() {
            found.push((file, items, problem));
        }
    }
    Ok(found)
}

impl Split {
    fn directory(&self) -> String {
        self.module.replace("::", "/")
    }

    fn below(&self, outer: &Split) -> Option<String> {
        let rest = self.module.strip_prefix(outer.module)?;
        Some(rest.strip_prefix("::")?.replace("::", "/"))
    }

    fn holds(&self, outer: &Split, file: &str) -> bool {
        self.below(outer)
            .is_some_and(|below| Path::new(file).starts_with(below))
    }

    fn mount(&self, outer: &Split, loaded: &Loaded) -> Result<Option<Text>, Error> {
        let shown = format!("crates/kestrike/src/{}/", outer.directory());
        let Some(module) = self.below(outer) else {
            return Ok(Some(text!(
                "the tree ",
                self.module,
                " stands outside ",
                outer.module
            )));
        };
        let directory = loaded.top.join(SOURCE).join(outer.directory());
        let file = format!("{module}/mod.rs");
        let bare = |attributes: &[String]| match attributes {
            [] => None,
            _ => Some(UNREAD_LINE),
        };
        let tree = Tree {
            directory: &directory,
            shown: &shown,
            above: &failover_line,
            own: &net_line,
            beside: &bare,
        };
        let problem = match chain(&tree, &module, &file, &mut Parents::of(loaded)?)? {
            Mount::Absent(problem) => Some(problem),
            Mount::Declared(problem) => problem,
        };
        let root = format!("{}/{file}", outer.directory());
        let reaches = |wrap: &&Dropped| !wrap.link && wrap.keepers.contains(&root);
        let again = loaded.dropped()?.iter().find(reaches);
        let named = |words: &str, problem: Text| text!("the tree ", shown, file, words, problem);
        let unread = problem.map(|problem| named(" has no mount this check reads: ", problem));
        Ok(unread
            .or_else(|| again.map(|wrap| named(" is mounted again where ", wrap.problem.clone()))))
    }

    fn prefixes(&self) -> TestPrefixes {
        TestPrefixes {
            module: text!(self.module, "::"),
            library: self
                .library
                .iter()
                .map(|(_, prefix)| Text::from(*prefix))
                .collect(),
            commands: self.commands,
        }
    }

    /// The prefixes of the tree with the keepers alone that the ordinary build compiles.
    fn ordinary(&self) -> TestPrefixes {
        let compiled = |(file, _): &&(&str, &str)| self.counted(file) == Build::Ordinary;
        let keepers = self.library.iter().filter(compiled);
        TestPrefixes {
            library: keepers.map(|(_, prefix)| Text::from(*prefix)).collect(),
            ..self.prefixes()
        }
    }

    /// `held` names the tests of the split's module in its target: the target alone where the
    /// module gives the target its name, as `failover` gives `failover_unit` its name, and the
    /// module with the target for a further tree of that target.
    fn held(&self) -> String {
        if self.target.strip_suffix("_unit") == Some(self.module) {
            self.target.to_owned()
        } else {
            format!("{} in {}", self.module, self.target)
        }
    }

    fn counted(&self, file: &str) -> Build {
        if self.loom.contains(&file) {
            Build::Loom
        } else {
            Build::Ordinary
        }
    }

    /// `built` returns the targets that build `name` in a lane outside Loom: a test of this tree,
    /// or, where `exact` is false, a filter, which this check reads as selecting each test whose
    /// name it opens; the test executable selects each test whose name holds it. The
    /// innermost tree that holds the name answers, from its own lists. The library's target builds
    /// what a keeper of the ordinary build keeps, and for a filter what such a keeper keeps below
    /// it; a keeper that the Loom build alone compiles builds in no target of such a lane. The
    /// tree's own target builds each test of a tree of commands and, of any other tree, each test
    /// that no keeper keeps. For a filter, the target of each inner tree below it builds a test as
    /// well. A filter that is a keeper's module whole, without the closing `::`, is judged as
    /// that module's filter. Any other filter that ends inside a
    /// module's name is judged by its text: the lists name no module that a target builds, so the
    /// tree's own target counts as building a test below it. For the same reason a filter above
    /// a keeper counts as built by the tree's own target, also where each test below it is the
    /// keeper's, and a name one segment below a file of commands counts as a command of that
    /// file, also where it is a module that the file declares. A filter in that place is placed
    /// in the library's target and kept by no keeper: it stands merely above whatever opens with
    /// it, and the lists show no command among that. [`opened`] asks the sources what these
    /// readings leave open. A filter that is an inner tree's module whole is that tree's: each
    /// test it opens stands there.
    fn built(&self, name: &Text, exact: bool) -> Built {
        let holds = |tree: &&&Split| {
            let prefixes = tree.prefixes();
            name.starts_with(&prefixes.module) || (!exact && prefixes.names_tree(name))
        };
        if let Some(tree) = self.inner.iter().find(holds) {
            return tree.built(name, exact);
        }
        let every = self.prefixes();
        let ordinary = self.ordinary();
        let above = |keeper: &Text| !exact && keeper.starts_with(name);
        let module = text!(name, "::");
        let whole = !exact && every.library.contains(&module);
        let judged = if whole { &module } else { name };
        let keeps = ordinary.kept(judged);
        let kept = (keeps && (exact || !self.commands)).then(|| judged.clone());
        let mut targets = Vec::new();
        if every.own(judged) {
            targets.push(self.target);
        }
        if !exact {
            let below = |tree: &&&Split| tree.prefixes().module.starts_with(name);
            targets.extend(self.inner.iter().filter(below).map(|tree| tree.target));
            targets.dedup();
        }
        Built {
            module: self.module,
            library: keeps || ordinary.library.iter().any(above),
            kept,
            targets,
        }
    }

    /// `loom_alone` is true where `name` stands below this tree's module and [`Self::built`] gives no target
    /// that builds it in a lane outside Loom: the Loom build alone compiles the test `name` or, where
    /// `exact` is false, each test below the module `name`. It is false for the tree's own module, which
    /// holds tests of the tree's own target.
    fn loom_alone(&self, name: &Text, exact: bool) -> bool {
        if !name.starts_with(&self.prefixes().module) {
            return false;
        }
        let built = self.built(name, exact);
        !built.library && built.targets.is_empty()
    }

    /// [`chain`] checks `mod` declarations starting at the split's `mod.rs`. `chained` passes
    /// `chain` the stem of `file` by default. When `prefix` has the form
    /// `<self.module>::<below>::` and starts outside the stem's module path, `chained` passes
    /// `below` with `::` replaced by `/`. When `chain` returns a diagnostic, `chained` prefixes it
    /// with the keeper path.
    fn chained(
        &self,
        directory: &Path,
        file: &str,
        prefix: &str,
        parents: &mut Parents,
    ) -> Result<Option<Text>, Error> {
        let shown = format!("crates/kestrike/src/{}/", self.directory());
        let counted = self.counted(file);
        let whole = format!("{}::{}::", self.module, listed_path(file));
        let inside = prefix != whole;
        let (reads, other): (&[&str], &[&str]) = match counted {
            _ if inside => (&HOLDER_LINES, &[]),
            Build::Ordinary => (&ORDINARY_LINES, &LOOM_LINES),
            Build::Loom => (&LOOM_LINES, &ORDINARY_LINES),
        };
        let own = |attributes: &[String]| match attributes {
            [] if inside || self.commands => None,
            [one] if reads.contains(&one.as_str()) => None,
            [one] if other.contains(&one.as_str()) => Some(other_build(counted)),
            _ => Some(UNREAD_LINE),
        };
        let beside = |attributes: &[String]| match (counted, attributes) {
            (Build::Ordinary, _) => failover_line(attributes),
            (Build::Loom, [one]) if LOOM_LINES.contains(&one.as_str()) => None,
            (Build::Loom, []) => Some(other_build(counted)),
            (Build::Loom, [one]) if ORDINARY_LINES.contains(&one.as_str()) => {
                Some(other_build(counted))
            }
            (Build::Loom, _) => Some(UNREAD_LINE),
        };
        let above = |attributes: &[String]| match (counted, attributes) {
            (Build::Loom, [one]) if LOOM_LINES.contains(&one.as_str()) => None,
            (Build::Loom, [one]) if ORDINARY_ALONE_LINES.contains(&one.as_str()) => {
                Some(other_build(counted))
            }
            _ => failover_line(attributes),
        };
        let tree = Tree {
            directory,
            shown: &shown,
            above: &above,
            own: &own,
            beside: &beside,
        };
        let below = prefix
            .strip_prefix(self.module)
            .and_then(|below| below.strip_prefix("::"))
            .and_then(|below| below.strip_suffix("::"))
            .filter(|_| !prefix.starts_with(&whole));
        let module = below.map_or_else(
            || stem(file).to_owned(),
            |below| below.split("::").map(unraw).collect::<Vec<_>>().join("/"),
        );
        let problem = match chain(&tree, &module, file, parents)? {
            Mount::Absent(problem) => Some(problem),
            Mount::Declared(problem) => problem,
        };
        Ok(problem.map(|problem| {
            text!(
                "the keeper ",
                shown,
                file,
                " has no mount this check reads: ",
                problem
            )
        }))
    }

    /// The problems of the tree's `unit_test!` definitions, or the one problem of a `mod.rs`
    /// whose own definition no rule reads. The sources below `loaded.top` decide the first two
    /// rules, and the third judges the names of `placed`, so an empty `placed` gives it
    /// nothing to refuse:
    ///
    /// - `mod.rs` passes its tests to the dedicated target's macro and places its `unit_test!`
    ///   before all module declarations.
    /// - The files that define a `unit_test!` of their own are the `library` files, each in a
    ///   form this check reads.
    /// - A test in `placed.named` under a keeper that the Loom build alone compiles, or that keeper's
    ///   module whole without its closing `::`, is one that a `loom` entry of the kernel library names
    ///   and no source outside Loom places.
    fn forms(&self, loaded: &Loaded, placed: &Placed) -> Result<Result<Vec<Text>, Text>, Error> {
        let (named, loom, outside) = (&placed.named, &placed.loom, &placed.outside);
        let directory = loaded
            .top
            .join("crates/kestrike/src")
            .join(self.directory());
        let root = directory.join("mod.rs");
        let text = rust_source(&root)?;
        let definitions = unit_tests(&root, &text)?;
        let (module, target) = (self.module, self.target);
        let shown_root = format!("crates/kestrike/src/{}/mod.rs", self.directory());
        let marker = match root_marker(&shown_root, &definitions) {
            Ok(marker) => marker,
            Err(problem) => return Ok(Err(problem)),
        };
        let mut problems = root_refusals(&shown_root, marker, &format!("{target}_test"), false);
        problems.extend(root_link(loaded, module)?);
        let Census { own, unread } = own_unit_tests(&directory, |file| {
            Ok(!self.inner.iter().any(|tree| tree.holds(self, file)))
        })?;
        let below_inner = |file: &str| {
            self.inner
                .iter()
                .any(|tree| tree.holds(self, file) && tree.below(self).as_deref() != Some(file))
        };
        // The comparison with the keeper list below reports a listed file that lost its `unit_test!`.
        let lost = |file: &str| {
            self.library.iter().any(|(kept, _)| *kept == file)
                && !own.iter().any(|(held, _)| held == file)
        };
        let shown_here = |(file, words): &&(String, &str)| {
            !below_inner(file) && !(*words == FORWARDED && lost(file))
        };
        for (file, words) in unread.iter().filter(shown_here) {
            let shown = format!("crates/kestrike/src/{}/{file}", self.directory());
            problems.push(text!(shown, *words));
        }
        let mut parents = Parents::of(loaded)?;
        for (file, prefix) in self.library {
            if own.iter().any(|(held, _)| held == file)
                && let Some(problem) = self.chained(&directory, file, prefix, &mut parents)?
            {
                problems.push(problem);
            }
        }
        let files: Vec<&str> = own.iter().map(|(file, _)| file.as_str()).collect();
        let expected: Vec<&str> = self.library.iter().map(|(file, _)| *file).collect();
        if files != expected {
            problems.push(text!(
                "the modules of ",
                module,
                " that define their own unit_test! are ",
                list_repr(&files),
                ", not ",
                list_repr(&expected)
            ));
        }
        for (file, items) in &own {
            let shown = format!("crates/kestrike/src/{}/{file}", self.directory());
            let of_file = |words: &str| misplaced(&shown, words);
            let [item] = &items[..] else {
                problems.push(of_file(SEVERAL));
                continue;
            };
            if let Err(words) = item.form {
                problems.push(of_file(words));
                continue;
            }
            let Some((_, prefix)) = self.library.iter().find(|(kept, _)| kept == file) else {
                continue;
            };
            let own = listed_path(file);
            if prefix
                .split("::")
                .any(|segment| listed_name(unraw(segment)) != segment)
            {
                problems.push(text!("the prefix ", *prefix, " of ", shown, OTHER_SPELLING));
            }
            let placed = item
                .module
                .as_ref()
                .is_none_or(|name| *prefix == format!("{module}::{own}::{name}::"));
            let counted = self.counted(file);
            let refusals = if self.commands {
                command_refusals(item, counted)
            } else {
                keeper_refusals(item, placed, counted)
            };
            problems.extend(refusals.into_iter().map(of_file));
            if self.commands
                && let Some(words) = module_below(loaded, &directory.join(file), item.start)?
            {
                problems.push(text!("the unit_test! of ", shown, words));
            }
            if counted == Build::Loom {
                let prefix = Text::from(*prefix);
                let refused = |test: &&Text| {
                    text!(test, "::").starts_with(&prefix)
                        && (!loom.contains(*test) || outside.contains(*test))
                };
                for test in named.iter().filter(refused) {
                    problems.push(text!(
                        "the test ",
                        test,
                        " of ",
                        module,
                        " that a lane runs in the library's target by name builds there in the Loom build alone"
                    ));
                }
            }
        }
        Ok(Ok(problems))
    }

    /// The routing of the tree's tests, with the problems of [`Self::forms`] and of the
    /// names that lanes and the inventory hold:
    ///
    /// - Each module test in `placed.named`, the names a lane selects in the library target, starts
    ///   with a `library` prefix.
    /// - Each `library` prefix starts a test in `placed.named` that the library target builds.
    /// - Each cited test that the dedicated target builds stands in that target's list.
    fn routing(&self, loaded: &Loaded, placed: &Placed) -> Result<Result<Routing, Text>, Error> {
        let problems = match self.forms(loaded, placed)? {
            Ok(problems) => problems,
            Err(problem) => return Ok(Err(problem)),
        };
        let (named, module, target) = (&placed.named, self.module, self.target);
        let mut routing = Routing {
            problems,
            prefixes: self.prefixes(),
            cited: cited(loaded),
            declared: text_list(at(
                &loaded.committed,
                &["ordinary", "kestrike", "required", target, "tests"],
            )),
        };
        let named: Vec<&Text> = named
            .iter()
            .filter(|test| test.starts_with(&routing.prefixes.module))
            .collect();
        let mut problems = Vec::new();
        // [`Self::forms`] judges the module of a keeper that the Loom build alone compiles, which no
        // target of another build holds.
        let loom_module = |test: &Text| {
            let module = text!(test, "::");
            self.library
                .iter()
                .any(|(file, prefix)| self.counted(file) == Build::Loom && module == *prefix)
        };
        let moved = |test: &&&Text| routing.builds(test) && !loom_module(test);
        for test in named.iter().filter(moved) {
            problems.push(text!(
                "the test ",
                *test,
                " of ",
                module,
                " that a lane runs in the library's target by name builds in ",
                target
            ));
        }
        for prefix in &routing.prefixes.library {
            if !named
                .iter()
                .any(|test| test.starts_with(prefix) && !routing.builds(test))
            {
                problems.push(text!(
                    "the module ",
                    *prefix,
                    " of ",
                    module,
                    " keeps its tests in the library's target and no lane names one there"
                ));
            }
        }
        let moved: Vec<&Text> = routing
            .cited
            .iter()
            .filter(|test| routing.builds(test))
            .collect();
        let listed: BTreeSet<&Text> = routing.declared.iter().collect();
        for test in moved.iter().filter(|test| !listed.contains(*test)) {
            problems.push(text!(
                "the cited test ",
                *test,
                " of ",
                target,
                " is missing from ",
                target,
                "'s tests in scripts/test-inventory.json"
            ));
        }
        routing.problems.extend(problems);
        let dropped = loaded.dropped_in(&self.directory(), &routing.problems)?;
        routing.problems.extend(dropped);
        Ok(Ok(routing))
    }
}

const NET: &str = "crates/kestrike/src/net/";

/// `calls_below` returns a problem for each macro call that stands as an item of `text`'s top level
/// below `definition`: its expansion can declare a module this check does not read. Where `wraps` is true,
/// a call that [`wrapper_call`] reads is none of them: it declares the one module that [`lines`] gives.
fn calls_below(
    shown: &str,
    text: &str,
    tokens: &Tokens,
    definition: &UnitTest,
    wraps: bool,
) -> Vec<Text> {
    let top = siblings(tokens, None);
    let mut problems = Vec::new();
    for place in 0..top.len() {
        let name = top[place].1;
        let read = wraps && wrapper_call(tokens, text, &top, place).is_some();
        if name.range().start > definition.start && calls_macro(text, &top, place) && !read {
            problems.push(text!(
                shown,
                " calls the macro ",
                word(text, name),
                MACRO_CALL
            ));
        }
    }
    problems
}

/// `sides` returns the `mod` items of the top level of the file at `path`, those above `definition`
/// and those below it.
fn sides(
    path: &Path,
    text: &str,
    tokens: &Tokens,
    definition: &UnitTest,
    wraps: bool,
) -> Result<(Vec<Line>, Vec<Line>), Error> {
    let all = lines(tokens, text, None, wraps);
    plain_names(path, text, &all)?;
    Ok(all
        .into_iter()
        .partition(|line| line.start < definition.start))
}

/// `read_line` is true where this check reads `line`, a `mod` item of a file in `directory`, as one
/// that declares its module in the ordinary build: the item carries no attribute or one of
/// `ORDINARY_LINES`, an inline module's body holds no inner `cfg`, and neither does the file of a
/// file module.
fn read_line(directory: &Path, line: &Line) -> Result<bool, Error> {
    let read = !line.inner_gate
        && match &line.attributes[..] {
            [] => true,
            [one] => ORDINARY_LINES.contains(&one.as_str()),
            _ => false,
        };
    if read && line.file {
        let file = parent_file(directory, unraw(&line.name))?;
        return Ok(!gated_file(&directory.join(file))?);
    }
    Ok(read)
}

/// `mounted_names` gives the last component of each value that a `path` attribute among the tokens of `text`
/// installs, as [`path_values`] reads it. A text in which [`may_load`] finds nothing to read gives none, and
/// neither does one that does not lex.
fn mounted_names(path: &Path, text: &str) -> Result<Vec<String>, Error> {
    if !may_load(text) {
        return Ok(Vec::new());
    }
    // The names follow from the text alone, so no path stands in the key.
    MOUNTED.of(text, Path::new(""), || Ok(path_names(path, text)))
}

/// [`mounted_names`] of a text that it reads.
fn path_names(path: &Path, text: &str) -> Vec<String> {
    let Ok(tokens) = tokens_of(path, text) else {
        return Vec::new();
    };
    let square = |entry: &Entry| match entry.kind() {
        Token::Group { bracket, .. } => *bracket == Bracket::Square,
        _ => false,
    };
    let entries = tokens.entries().iter().enumerate();
    let groups = entries.filter(|(_, entry)| square(entry));
    let values = groups.flat_map(|(group, _)| {
        let attribute = siblings(&tokens, Some(group));
        path_values(&tokens, text, &attribute)
    });
    let last = |value: String| value.rsplit('/').next().unwrap_or_default().to_owned();
    values.flatten().map(last).collect()
}

/// `declares` is true where a `mod` item among `lines`, or in an inline module below them, has one of `names`.
fn declares(lines: &[Line], names: &BTreeSet<&str>) -> bool {
    let mut lines = lines.iter();
    lines.any(|line| names.contains(unraw(&line.name)) || declares(&line.inner, names))
}

/// `net_library` produces a `NetLibrary` only when `root_marker` accepts the `unit_test!` of
/// `net/mod.rs`. `kept` holds the name prefixes of the `net` tests that build in the library's target,
/// and retains accepted prefixes even when `problems` contains refusals.
struct NetLibrary {
    kept: BTreeSet<String>,
    problems: Vec<Text>,
}

/// `net_library` returns the prefixes of the `net` modules whose tests build in the library's target,
/// with one problem per refusal reason, or a single problem from `root_marker` if it rejects
/// `net/mod.rs`. A module that `net/mod.rs` declares above its `unit_test!`, with no attribute or one
/// of `ORDINARY_LINES` and no inner `cfg`, has a prefix. For such a declaration, a module of the same
/// name below `unit_test!` produces a problem instead of a prefix. `own_unit_tests` reads the keepers of a
/// candidate `.rs` file under `net` only where [`chain`] returns `Declared` for it. Such a file
/// whose one `unit_test!` [`unit_tests`] and [`keeper_refusals`] accept, and for which [`chain`]
/// returns `Declared(None)`, has the prefix of the module that holds the definition.
fn net_library(loaded: &Loaded) -> Result<Result<NetLibrary, Text>, Error> {
    let directory = loaded.top.join(NET);
    let root = directory.join("mod.rs");
    let text = rust_source(&root)?;
    let definitions = unit_tests(&root, &text)?;
    let shown_root = format!("{NET}mod.rs");
    let definition = match root_marker(&shown_root, &definitions) {
        Ok(definition) => definition,
        Err(problem) => return Ok(Err(problem)),
    };
    let mut problems = root_refusals(&shown_root, definition, "net_unit_test", true);
    problems.extend(root_link(loaded, "net")?);
    let tokens = tokens_of(&root, &text)?;
    let wraps = loaded.wraps()?;
    problems.extend(calls_below(&shown_root, &text, &tokens, definition, wraps));
    let mut kept = BTreeSet::new();
    let (above, below) = sides(&root, &text, &tokens, definition, wraps)?;
    for line in &above {
        let read = read_line(&directory, line)?;
        let module = text!(shown_root, " declares the module ", line.name);
        if !read {
            problems.push(text!(module, " above its unit_test!", UNREAD_LINE));
        } else if below.iter().any(|other| other.name == line.name) {
            problems.push(text!(module, " both above and below its unit_test!"));
        } else {
            kept.insert(format!("net::{}::", line.name));
        }
    }
    let (mut parents, mut chains) = (Parents::of(loaded)?, BTreeMap::new());
    let mut unreached = Vec::new();
    let last = |path: &str| path.rsplit('/').next().unwrap_or_default().to_owned();
    let mut paths = mounted_names(&root, &text)?;
    let mut files = vec!["mod.rs".to_owned()];
    let tree = Tree {
        directory: &directory,
        shown: NET,
        above: &net_line,
        own: &net_line,
        beside: &net_line,
    };
    let Census { mut own, unread } = own_unit_tests(&directory, |file| {
        let path = directory.join(file);
        if let Ok(text) = read(&path) {
            paths.extend(mounted_names(&path, &text)?);
        }
        files.push(file.to_owned());
        if !may_keep(&path) {
            return Ok(false);
        }
        Ok(match chain(&tree, stem(file), file, &mut parents)? {
            Mount::Absent(link) => {
                unreached.push((file.to_owned(), link));
                false
            }
            Mount::Declared(problem) => {
                chains.extend(problem.map(|problem| (file.to_owned(), problem)));
                true
            }
        })
    })?;
    // The last `path` attribute on the way to a keeper names the keeper's file, a directory above it by an inline
    // module, or a file that declares the next name on the keeper's path. A value that ends in `.` can be each.
    let held = own.iter().flat_map(|(file, _)| file.split('/'));
    let names: BTreeSet<&str> = held.map(stem).collect();
    let leads = |path: &String| ["", "."].contains(&&**path) || names.contains(stem(path));
    let mut again = paths.iter().any(leads);
    for file in files.iter().filter(|file| paths.contains(&last(file))) {
        let items = cached(&directory, Path::new(file), &mut parents)?;
        again |= declares(&items.lines, &names);
    }
    let loads = if again || !unreached.is_empty() {
        let root = ("mod.rs".to_owned(), String::new());
        loads(&directory, vec![root], &mut parents)?
    } else {
        Loads::default()
    };
    for (file, _) in &own {
        if let Some((parent, words)) = loads.again.get(file) {
            let parent = format!("{NET}{parent}");
            let again = declares_keeper(&parent, &last(stem(file)), words);
            chains.entry(file.clone()).or_insert(again);
        }
    }
    let mounted = path_mounted(&loaded.exempt, &directory, unreached, &loads)?;
    for (file, items, problem) in mounted {
        chains.insert(file.clone(), problem);
        own.push((file, items));
    }
    own.sort_by(|left, right| left.0.cmp(&right.0));
    for (file, items) in own {
        let shown = format!("{NET}{file}");
        let own = listed_path(&file);
        let [item] = &items[..] else {
            problems.push(misplaced(&shown, SEVERAL));
            continue;
        };
        let in_own_module = true;
        let mut refused: Vec<Text> = keeper_refusals(item, in_own_module, Build::Ordinary)
            .into_iter()
            .map(|words| misplaced(&shown, words))
            .collect();
        refused.extend(chains.remove(&file));
        if refused.is_empty() {
            kept.insert(match &item.module {
                Some(name) => format!("net::{own}::{name}::"),
                None => format!("net::{own}::"),
            });
        }
        problems.extend(refused);
    }
    for (file, words) in unread {
        problems.push(text!(NET, file, words));
    }
    let dropped = loaded.dropped_in("net", &problems)?;
    problems.extend(dropped);
    Ok(Ok(NetLibrary { kept, problems }))
}

/// `cited` returns the tests the workspace job's records cite, less each one that a required target
/// of another crate than the kernel's lists: such a test is that crate's, whatever its name starts
/// with, and takes no part in the routing to the kernel crate's targets. The set holds routing
/// candidates: it reads the catalog and the committed inventory, and no source.
fn cited(loaded: &Loaded) -> BTreeSet<Text> {
    let elsewhere: BTreeSet<Text> = entries(&loaded.committed, &["ordinary"])
        .into_iter()
        .filter(|(krate, _)| **krate != "kestrike")
        .flat_map(|(_, entry)| entries(entry, &["required"]))
        .flat_map(|(_, witnesses)| text_list(at(witnesses, &["tests"])))
        .collect();
    records(loaded)
        .iter()
        .filter(|record| at(record, &["job"]).and_then(string).as_deref() == Some("workspace"))
        .flat_map(cited_tests)
        .filter(|test| !elsewhere.contains(test))
        .collect()
}

fn net_unit_cited(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let NetLibrary { kept, mut problems } = match net_library(loaded)? {
        Ok(found) => found,
        Err(problem) => return Ok(vec![problem]),
    };
    if !kept.contains("net::client::") {
        problems.push(Text::from(
            "the net modules that stay in the library's target leave out net::client",
        ));
    }
    let moved: Vec<Text> = cited(loaded)
        .into_iter()
        .filter(|test| {
            test.starts_with(&Text::from("net::"))
                && !kept
                    .iter()
                    .any(|prefix| test.starts_with(&Text::from(prefix.as_str())))
        })
        .collect();
    if moved.is_empty() {
        problems.push(Text::from(
            "no test of net_unit is cited by a record of the workspace job",
        ));
    }
    let declared = text_list(at(
        &loaded.committed,
        &["ordinary", "kestrike", "required", "net_unit", "tests"],
    ));
    for test in moved.iter().filter(|test| !declared.contains(test)) {
        problems.push(text!(
            "the cited test ",
            test,
            " of net_unit is missing from net_unit's tests in scripts/test-inventory.json"
        ));
    }
    Ok(problems)
}

const LINKED: &str = " is a symbolic link, an entry whose target this check leaves unread";
const OTHER_NAME: &str = " holds the words of a unit_test! definition under a name that does not end in .rs, a file this check leaves unread";
const DIRECT: &str = " holds a name that ends in _unit_test, as each root macro's does, other than through $crate, or names unit_test! other than to define or call it: a test handed on by such a name can go to another target than the one of the unit_test! in scope";

/// The words for a body of another macro than `unit_test!` that names a root macro through `$crate`.
const FORWARDED: &str = " names a root macro in the body of a macro other than unit_test!: a test that it hands on goes to that root macro's target, whatever the unit_test! in scope says";

/// `names_root` gives the refusal of the file at `path`: [`DIRECT`] where an identifier ends in `_unit_test`,
/// as the name of each root macro does, with no `$crate::` ahead of it, or is a `unit_test` that neither names
/// a definition which [`definition`] reads nor heads a call outside another macro's arguments, as in an import
/// that renames it or in the tokens of which a macro makes a definition, also in
/// a file that defines the macro; and [`FORWARDED`] where a name behind `$crate::` stands outside the body of
/// a `unit_test!` definition, the one form that [`unit_tests`] reads. A text that is no Rust is a fault in a
/// `.rs` file alone, and groups that nest too deep are one in any file.
fn names_root(path: &Path) -> Result<Option<&'static str>, Error> {
    let text = read(path).unwrap_or_default();
    let prose = || !rust_file(path) && rust_tokens::read(&text).is_err();
    if !text.contains("unit_test") || prose() {
        return Ok(None);
    }
    let refused = |fault| rust_source(path).err().unwrap_or(fault);
    let tokens = tokens_of(path, &text).map_err(refused)?;
    let all = tokens.entries();
    let word_at = |at: usize| all.get(at).map_or("", |entry| word(&text, entry));
    let definitions: Vec<(usize, usize)> = (0..all.len())
        .filter(|at| word_at(*at) == "macro_rules")
        .filter_map(|at| definition(all, at, &text))
        .filter(|(name, _)| unraw(word_at(*name)) == "unit_test")
        .collect();
    let mut forwarded = None;
    for at in (0..all.len()).filter(|at| matches!(all[*at].kind(), Token::Ident { .. })) {
        let name = unraw(word_at(at));
        let ahead = [3, 2, 1].map(|back| word_at(at.wrapping_sub(back)));
        let root = name.ends_with("_unit_test");
        let defined = || definitions.iter().any(|(name, _)| *name == at);
        let called = || word_at(at + 1) == "!" && holder(all, at, &text) != Holder::Arguments;
        if root && ahead != ["$", "crate", "::"] || name == "unit_test" && !defined() && !called() {
            return Ok(Some(DIRECT));
        }
        let start = all[at].range().start;
        let within = |(_, body): &(usize, usize)| all[*body].range().contains(&start);
        if root && !definitions.iter().any(within) {
            forwarded = Some(FORWARDED);
        }
    }
    Ok(forwarded)
}

struct Census {
    own: Vec<(String, Vec<UnitTest>)>,
    unread: Vec<(String, &'static str)>,
}

fn marked(path: &Path) -> Result<bool, Error> {
    let unread = |words: String| fault(format!("{}: {words}", path.display()));
    let opened = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path);
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(unread(error.to_string())),
    };
    let status = file.metadata().map_err(|error| unread(error.to_string()))?;
    if !status.is_file() {
        return Err(unread("no regular file".to_owned()));
    }
    if status.len() > READ_BYTES {
        return Err(unread(format!("over {READ_BYTES} bytes")));
    }
    marked_in(file, path)
}

fn marked_in(source: impl Read, path: &Path) -> Result<bool, Error> {
    let unread = |words: String| fault(format!("{}: {words}", path.display()));
    let mut bytes = Vec::new();
    source
        .take(READ_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| unread(error.to_string()))?;
    if bytes.len() as u64 > READ_BYTES {
        return Err(unread(format!("over {READ_BYTES} bytes")));
    }
    Ok(std::str::from_utf8(&bytes).is_ok_and(names_unit_test))
}

fn own_unit_tests(
    directory: &Path,
    mut mounted: impl FnMut(&str) -> Result<bool, Error>,
) -> Result<Census, Error> {
    let (mut own, mut unread) = (Vec::new(), Vec::new());
    let mut pending = vec![directory.to_path_buf()];
    while let Some(at_directory) = pending.pop() {
        for (path, kind) in listed(&at_directory)? {
            if kind.is_dir() {
                pending.push(path);
                continue;
            }
            let file = path.strip_prefix(directory).unwrap_or(&path);
            let file = file.to_string_lossy().into_owned();
            if let Some(words) = names_root(&path)? {
                unread.push((file.clone(), words));
            }
            if rust_file(&path) {
                if path != directory.join("mod.rs") && mounted(&file)? {
                    let items = unit_tests(&path, &rust_source(&path)?)?;
                    if !items.is_empty() {
                        own.push((file, items));
                    }
                }
            } else if kind.is_symlink() {
                unread.push((file, LINKED));
            } else if kind.is_file() && marked(&path)? {
                unread.push((file, OTHER_NAME));
            }
        }
    }
    own.sort_by(|left, right| left.0.cmp(&right.0));
    unread.sort();
    Ok(Census { own, unread })
}

/// `library_named` returns the test names selected for the kernel library's test target: `ordinary`
/// registry row IDs and test names from `qualified` lanes that name the target.
fn library_named(loaded: &Loaded) -> BTreeSet<Text> {
    let mut named: BTreeSet<Text> = loaded
        .registry
        .rows()
        .iter()
        .map(|row| row.key())
        .filter(|key| key.cfg == "ordinary" && key.target == "kestrike")
        .map(|key| key.id.clone())
        .collect();
    for (_, lane) in entries(&loaded.committed, &["qualified"]) {
        if at(lane, &["target"]).and_then(string).as_deref() == Some("kestrike")
            && let Some(Value::Array(lane_rows)) = at(lane, &["rows"])
        {
            named.extend(
                lane_rows
                    .iter()
                    .flat_map(|row| text_list(at(row, &["tests"]))),
            );
        }
    }
    named
}

/// `loom_named` returns the tests of the inventory's `loom` entries whose target is the kernel
/// library: the names the kernel library's Loom build holds. A `loom` entry of another crate's
/// target names no test of the kernel crate, so it places none in the kernel library's target and
/// answers for none that a lane runs there.
fn loom_named(loaded: &Loaded) -> BTreeSet<Text> {
    entries(&loaded.committed, &["loom"])
        .into_iter()
        .filter(|(_, entry)| at(entry, &["target"]).and_then(string).as_deref() == Some("kestrike"))
        .flat_map(|(_, entry)| text_list(at(entry, &["tests"])))
        .collect()
}

fn failover_unit_cited(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let routing = match FAILOVER.routing(loaded, &library_placed(loaded)?)? {
        Ok(routing) => routing,
        Err(problem) => return Ok(vec![problem]),
    };
    let host = HOST.prefixes();
    let tree = std::slice::from_ref(&routing);
    let uncited: Vec<Text> = uncited(&FAILOVER.held(), tree).into_iter().collect();
    let entry = entry_problems(FAILOVER.target, &routing, |test| {
        routing.builds(test) || host.builds(test)
    });
    let bound = bound_rows(loaded, &FAILOVER, tree);
    let listed = library_lists(loaded, &FAILOVER, tree);
    Ok([routing.problems, uncited, entry, bound, listed].concat())
}

fn routed(
    loaded: &Loaded,
    trees: &[&Split],
    placed: &Placed,
) -> Result<(Vec<Text>, Vec<Routing>), Error> {
    let mut problems = Vec::new();
    let mut routings = Vec::new();
    for tree in trees {
        match tree.routing(loaded, placed)? {
            Ok(mut routing) => {
                problems.append(&mut routing.problems);
                routings.push(routing);
            }
            Err(problem) => problems.push(problem),
        }
    }
    Ok((problems, routings))
}

fn uncited(target: &str, routings: &[Routing]) -> Option<Text> {
    let cited = routings.iter().any(|routing| {
        routing
            .cited
            .iter()
            .any(|test| routings.iter().any(|tree| tree.builds(test)))
    });
    (!cited).then(|| {
        text!(
            "no test of ",
            target,
            " is cited by a record of the workspace job"
        )
    })
}

fn entry_problems(target: &str, routing: &Routing, builds: impl Fn(&Text) -> bool) -> Vec<Text> {
    let mut problems = Vec::new();
    for test in &routing.declared {
        if !builds(test) {
            problems.push(text!(
                target,
                "'s tests in scripts/test-inventory.json name ",
                test,
                ", which the target does not build"
            ));
        } else if !routing.cited.contains(test) {
            problems.push(text!(
                target,
                "'s tests in scripts/test-inventory.json hold ",
                test,
                ", which no record of the workspace job cites"
            ));
        }
    }
    problems
}

/// [`Split::routing`] holds `host`, the second tree of `failover_unit`, to that target as it holds
/// `failover` to it: `host/mod.rs` hands its tests to `failover_unit_test!` by one
/// `unit_test!` ahead of its module declarations, the one file of `host` that defines a `unit_test!` of its
/// own is a model that the Loom build alone compiles, and `failover_unit`'s entry of the committed
/// inventory lists each test of `host` that a
/// record of the workspace job cites. The rule refuses a test of `host` among the names of
/// [`library_placed`], in a registry row that binds it to the library's target and in the
/// library's lists of the inventory. [`failover_unit_cited`] holds the entry's names to the two
/// trees, and [`storage_unit_cited`] reports the records whose shape [`library_placed`] does not
/// read and the names that [`place`] refuses by itself, and judges the barrier scan's callers, so
/// this rule takes the names alone.
fn host_cited(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let routing = match HOST.routing(loaded, &library_placed(loaded)?)? {
        Ok(routing) => routing,
        Err(problem) => return Ok(vec![problem]),
    };
    let tree = std::slice::from_ref(&routing);
    let uncited: Vec<Text> = uncited(&HOST.held(), tree).into_iter().collect();
    let bound = bound_rows(loaded, &HOST, tree);
    let listed = library_lists(loaded, &HOST, tree);
    Ok([routing.problems, uncited, bound, listed].concat())
}

const CENSUSED: [&str; 4] = ["failover", "host", "net", "storage"];
const OUTSIDE: &str = " defines a unit_test! outside failover, host, net and storage, the trees whose keepers this check reads";

fn outside_keepers(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let source = loaded.top.join(SOURCE);
    let mut files = Vec::new();
    let mut pending = vec![source.clone()];
    while let Some(directory) = pending.pop() {
        for (path, kind) in listed(&directory)? {
            let tree = directory == source
                && CENSUSED
                    .iter()
                    .any(|name| path.file_name().is_some_and(|last| last == *name));
            if kind.is_dir() && !tree {
                pending.push(path);
            } else if kind.is_file() {
                files.push(path);
            }
        }
    }
    files.sort();
    let mut problems = Vec::new();
    // [`ROOTS`] define the root macros. `marked` gives the fault of a file that no reader opens.
    for path in files {
        let shown = path.strip_prefix(loaded.top).unwrap_or(&path);
        let file = path.strip_prefix(&source).unwrap_or(&path);
        let root = ROOTS.split(' ').any(|root| file == Path::new(root));
        if !root && let Some(words) = names_root(&path)? {
            problems.push(text!(shown.display().to_string(), words));
        }
        let other = !rust_file(file) && marked(&path).map(|_| true)?;
        if other || file == Path::new("mod.rs") || !may_keep(&path) {
            continue;
        }
        if !unit_tests(&path, &rust_source(&path)?)?.is_empty() {
            problems.push(text!(shown.display().to_string(), OUTSIDE));
        }
    }
    if loaded.wraps()? {
        problems.extend(unwalked(&source)?);
    }
    // The rule of a tree reports a keeper below a wrap in its files, and the one of its own link.
    let told = |wrap: &Dropped| {
        let tree = CENSUSED.iter().any(|tree| wrap.in_tree(tree));
        wrap.link || tree && !wrap.keepers.is_empty()
    };
    let untold = loaded.dropped()?.iter().filter(|wrap| !told(wrap));
    problems.extend(untold.map(|wrap| wrap.problem.clone()));
    Ok(problems)
}

const CARRIED: &str = " under macro_use, which carries a unit_test! the module defines over the modules declared below it";
const INNER: &str = " holds an inner cfg, macro_use or path attribute at its top level, which this rule does not read and which can carry the tree's unit_test! over the modules declared below the tree";

/// The problems of the crate's own `unit_test!`, which decides for each test outside the four
/// trees, by what this rule reads. The source root's `mod.rs` holds exactly one definition, at
/// the file's top level in the ordinary build, that hands its tests to `library_unit_test!`; no
/// `mod` item of its top level stands under `macro_use`, which carries a module's macros out of
/// it and over the modules declared below; no item macro call stands below the definition, since
/// its expansion is not read, but a call of `test_module!` in its one form while the crate holds
/// that macro, which declares the one module that [`lines`] gives; and no tree's `mod.rs`
/// holds, at its top level, an inner attribute
/// that [`inner_gate`] counts, a `macro_use` among them, which carries the tree's definition out
/// the same way. [`unread_modules`] holds the same definition while the crate holds the wrap's
/// macro, and this rule holds it for the admission, which reads this rule alone. The rule does
/// not ask what stands above the root's definition: a tree declared there decides by its own
/// definition; any other module or test there, a module of `net` above that tree's own
/// definition among them, has no `unit_test!` in scope, and the build fails at its first test.
/// An inner `macro_use` in another file outside the trees stays unread: [`outside_keepers`]
/// lets no such file hold a definition, and the attribute carries one only where a macro's
/// expansion or a `path` to a tree's file puts one there.
fn root_keeper(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let source = loaded.top.join(SOURCE);
    let root = source.join("mod.rs");
    let shown = format!("{SOURCE}/mod.rs");
    let text = rust_source(&root)?;
    let tokens = tokens_of(&root, &text)?;
    let definitions = unit_tests(&root, &text)?;
    let wraps = loaded.wraps()?;
    let mut problems = match root_marker(&shown, &definitions) {
        Ok(definition) if definition.rules == handing("library_unit_test") => {
            calls_below(&shown, &text, &tokens, definition, wraps)
        }
        Ok(_) => vec![misplaced(&shown, ELSEWHERE)],
        Err(problem) => vec![problem],
    };
    for line in lines(&tokens, &text, None, wraps) {
        if line
            .attributes
            .iter()
            .any(|held| held.contains("macro_use"))
        {
            problems.push(text!(shown, " declares the module ", line.name, CARRIED));
        }
    }
    for tree in CENSUSED {
        let file = source.join(tree).join("mod.rs");
        if stands(&file)? && gated_file(&file)? {
            problems.push(text!(SOURCE, "/", tree, "/mod.rs", INNER));
        }
    }
    Ok(problems)
}

const HARDWARE_PROFILES: &str = "scripts/hardware-profiles.json";

/// `hardware_cases` returns the test IDs the hardware runner starts in the library target's executable:
/// the `id` of each case under `profiles.*.roles.*.cases` and each package's `case`.
fn hardware_cases(top: &Path) -> Result<(Vec<Text>, Vec<Text>), Error> {
    let manifest = document(&top.join(HARDWARE_PROFILES))?;
    let (mut cases, mut problems) = (Vec::new(), Vec::new());
    let profiles = members(at(&manifest, &["profiles"]));
    if profiles.is_none() {
        problems.push(text!(HARDWARE_PROFILES, " holds no object of profiles"));
    }
    for (profile, body) in profiles.into_iter().flatten() {
        let Some(roles) = members(at(body, &["roles"])) else {
            problems.push(text!(
                "the profile ",
                profile,
                " of ",
                HARDWARE_PROFILES,
                " holds no object of roles"
            ));
            continue;
        };
        for (role, body) in roles {
            let of_role = || {
                text!(
                    "the role ",
                    role,
                    " of the profile ",
                    profile,
                    " of ",
                    HARDWARE_PROFILES
                )
            };
            let Some(Value::Array(listed)) = at(body, &["cases"]) else {
                problems.push(text!(of_role(), " holds no list of cases"));
                continue;
            };
            if listed.is_empty() {
                problems.push(text!(of_role(), " holds an empty list of cases"));
            }
            for case in listed {
                match at(case, &["id"]) {
                    Some(Value::String(id)) => cases.push(id.clone()),
                    _ => problems.push(text!(of_role(), " holds a case whose id is no text")),
                }
            }
        }
    }
    let packages = members(at(&manifest, &["packages", "packages"]));
    if packages.is_none() {
        problems.push(text!(HARDWARE_PROFILES, " holds no object of packages"));
    }
    for (package, body) in packages.into_iter().flatten() {
        match at(body, &["case"]) {
            Some(Value::String(case)) => cases.push(case.clone()),
            _ => problems.push(text!(
                "the package ",
                package,
                " of ",
                HARDWARE_PROFILES,
                " names a case that is no text"
            )),
        }
    }
    Ok((cases, problems))
}

const LANE_SCRIPT: &str = "scripts/rust-lane.sh";

const KEYOPS_DRIVER: &str = "crates/kestrike-tools/src/quint_check/keyops.rs";

const BARRIERS: &str = "verification/barriers/expected.json";

const ORDERINGS: &str = "verification/orderings/expected.json";

/// `continuing` returns the ranges of a bracketed class of the characters that continue a Rust
/// identifier: `XID_Continue` by `unicode_ident`, the table the crate's Rust token reader takes an
/// identifier's characters from, with `_` and each character that starts an identifier among
/// them. The `regex` crate as this crate builds it holds no class of that property.
fn continuing() -> String {
    let mut ranges: Vec<(char, char)> = Vec::new();
    for character in
        ('\0'..=char::MAX).filter(|character| unicode_ident::is_xid_continue(*character))
    {
        match ranges.last_mut() {
            Some((_, last)) if u32::from(*last) + 1 == u32::from(character) => *last = character,
            _ => ranges.push((character, character)),
        }
    }
    ranges
        .iter()
        .map(|(first, last)| {
            format!(
                r"\x{{{:x}}}-\x{{{:x}}}",
                u32::from(*first),
                u32::from(*last)
            )
        })
        .collect()
}

/// Group 1 of `PLACED_TEST` captures a path whose first segment is `storage` or `host`, the trees
/// whose rules read the names of [`script_names`]. Its left edge and its segments follow Rust's
/// identifier rule by [`continuing`]: a path starts at the text's start or behind a character that
/// is no `:` and continues no identifier, and a segment is one or more characters that continue
/// one, behind an optional `r#`. A path is captured at every depth: the root filter `storage::` or
/// `host::`, a module, a module filter that ends in `::`, a test directly under the tree and every
/// longer name. [`script_names`] leaves out a path that [`documented`] holds.
static PLACED_TEST: LazyLock<Regex> = LazyLock::new(|| {
    let word = continuing();
    let segment = format!("(?:r#)?[{word}]+");
    compiled(&format!(
        r"(?:^|[^:{word}])((?:storage|host)::(?:{segment}(?:::{segment})*(?:::)?)?)"
    ))
});

/// `placed_tests` returns the paths that [`PLACED_TEST`] captures in `text`.
fn placed_tests(text: &str) -> impl Iterator<Item = regex::Match<'_>> {
    let paths = PLACED_TEST.captures_iter(text);
    paths.filter_map(|found| found.get(1))
}

/// `DOC_NAME` matches the text of a one-word line ahead of a path where the line can be an entry of
/// a list of documentation cases: the list's name and `=(` where the line opens the list, one
/// opening quote, and the head of rustdoc's name of such a case, which is a file's path that ends
/// in an identifier's character and `.rs`, then ` - `.
static DOC_NAME: LazyLock<Regex> = LazyLock::new(|| {
    let word = continuing();
    compiled(&format!(
        r#"^(?:[0-9A-Za-z_]+=\()?(?:'[^']*|"[^"]*)[{word}]\.rs - $"#
    ))
});

/// `DOC_COUNT` matches the text behind the path of such an entry: a colon, a count in digits, the
/// closing quote, and the list's `)` where the line closes the list.
static DOC_COUNT: LazyLock<Regex> = LazyLock::new(|| compiled(r#"^:[0-9]+['"]\)?$"#));

/// `CARGO_LIST` matches the text between the parentheses of an array that holds a Cargo command up to
/// its word `cargo`. Group 1 is an `env` that opens it, and group 2 the operands ahead of the
/// command's word, in the order in which `env` reads them: first any options `-u NAME`, and behind
/// them words `"$NAME"` and assignments of a name or of `"$NAME"`. `env` ends its options at the
/// first operand that is none, so behind an assignment it takes `-u` for the command's name.
/// At the end stands `cargo`, `cargo` with a
/// toolchain word of the form `"+$NAME"`, or `"${NAME[@]}"`, whose name is group 3.
static CARGO_LIST: LazyLock<Regex> = LazyLock::new(|| {
    let name = "[0-9A-Za-z_]+";
    compiled(&format!(
        r#"^\s*(env\s+)?((?:-u\s+{name}\s+)*(?:(?:"\${name}"|{name}=(?:{name}|"\${name}"))\s+)*)(?:cargo(?:\s+"\+\${name}")?|"\$\{{({name})\[@\]\}}")\s*$"#
    ))
});

/// `assignment` is the pattern of an assignment to a variable of `names`, one name or several with `|`
/// between them, or to an element of it, at a line's start or behind a blank or an operator. Group 1
/// is the name, group 2 an element's subscript, group 3 the `+` of an addition and group 4, behind a
/// `=`, the `(` that opens a list or nothing. An element's subscript is read with one pair of
/// brackets inside it, as in `NAME[${#NAME[@]}]=`. A `[` behind the name that opens no such subscript
/// ahead of the `=` matches as well, with no `+`: what the pattern cannot read counts as an
/// assignment with `=`.
fn assignment(names: &str) -> String {
    format!(r"(?:^|[\s;&|(])({names})(\[(?:[^\[\]]|\[[^\]]*\])*\])?(\+?)(?:=(\(?)|\[)")
}

/// `ASSIGNED` matches an assignment to a variable of [`DECLARED`], by [`assignment`].
static ASSIGNED: LazyLock<Regex> = LazyLock::new(|| {
    let names = DECLARED.map(|row| row.0);
    compiled(&assignment(&names.join("|")))
});

/// `adds` is true where `found`, a match of [`assignment`], adds to its variable and leaves what the
/// variable held: a `+=` with no subscript, which for `list`, a variable that its lane reads as a
/// list, opens a list with `(`. Every other match puts a value in the place of one that stood. A
/// `+=` to one element adds to that element's text, and Bash takes a `+=` of a plain value to a
/// list for its first element, so of `NAME=(a b)` and `NAME+=x` it keeps `ax` and `b`.
fn adds(found: &regex::Captures<'_>, list: bool) -> bool {
    let opened = found.get(4).is_some_and(|open| !open.is_empty());
    found.get(2).is_none() && &found[3] == "+" && (opened || !list)
}

/// `holds_cargo` is true where the array `name` of `script`, the code of the lane script's lines, holds
/// a Cargo command up to its word `cargo`, so that each word behind the array is one of Cargo's own. The
/// script assigns the array once, by a bare `NAME=(` and a list that [`CARGO_LIST`] matches, and so each
/// array that such a list ends in. The one place that [`assignment`] finds for the name is that form:
/// an element's assignment, an addition and a `[` that the pattern does not read are places as well,
/// and none of them makes the array a command, so text as `NAME[(cargo)]` is no list of it.
/// Operands ahead of `cargo` are `env`'s: a list holds them only behind an `env` of its own
/// or of a list that ends in it, since Bash takes an expanded `NAME=VALUE` that opens a command for the
/// command's name. A variable that a list names is not followed, and no command that fills an array
/// otherwise, as `read -a`, is seen. The pattern reads the code as text, so it takes a `NAME=(` inside
/// quotes for an assignment too.
fn holds_cargo(script: &str, name: &str) -> bool {
    let (mut name, mut seen, mut env) = (name, BTreeSet::new(), false);
    while seen.insert(name) {
        let assigned = compiled(&format!(r"{}(?:([^()]*)\))?", assignment(name)));
        let mut places = assigned.captures_iter(script);
        let (Some(place), None) = (places.next(), places.next()) else {
            return false;
        };
        let bare = place.get(2).is_none() && place[3].is_empty();
        let opened = place.get(4).is_some_and(|open| !open.is_empty());
        let list = place.get(5).filter(|_| bare && opened);
        let Some(list) = list.and_then(|list| CARGO_LIST.captures(list.as_str())) else {
            return false;
        };
        env |= list.get(1).is_some();
        if !env && !list[2].is_empty() {
            return false;
        }
        let Some(inner) = list.get(3) else {
            return true;
        };
        name = inner.as_str();
    }
    false
}

/// `documented` is true where `path`, a path of [`PLACED_TEST`] in `code`, the code of a line of
/// `script`, the code of the lane script's lines, that [`shell_words`] splits into `words`, names a
/// documentation case, which
/// rustdoc builds from the library's sources and none of the package's unit and integration test
/// targets holds. It holds the whole line to one of two forms, takes each word by its bytes in the
/// code, its quotes among them, and is false on every other line, where [`script_names`] judges
/// the path as any other.
/// - The lane's step of a Cargo command that runs such cases alone, with the path behind `--doc`.
///   Its words are, in this order: `step`, a name, `deadline` and a limit; the command's word,
///   which is `cargo`, `cargo` with a toolchain word of the form `"+$NIGHTLY"` behind it, or an
///   array of the form `"${lab_rustdoc[@]}"` that [`holds_cargo`]; `test`; any plain words; `--doc`,
///   ahead of which no
///   word of the line is `--` or `--doc`; and words to the line's end, the path in one of them.
///   Each word but the array and the toolchain word is plain: every character of it is a letter, a
///   digit or one of `_:-.=/+,@`. The form does not ask which option takes the path, as
///   `--target-dir` behind `--doc` takes a directory: `--doc` is Cargo's own option there, so Cargo
///   hands no word of the command to the package's unit and integration test targets, and no name
///   that a lane runs there is left unread.
/// - A literal entry of a list: one quoted text that [`DOC_NAME`] and [`DOC_COUNT`] match around
///   the path. It stands on its line alone, or with the list's name and `=(` glued ahead of it,
///   `)` glued behind it, or both. Any name of a list is taken. The word holds no character that
///   [`shell_words`] marks but those parentheses, so a bare `$` in double quotes, which expands
///   nothing, takes the form from it as an expansion does.
///
/// A line with the text `--lib` in its code has neither form: Cargo runs no command that takes
/// `--doc` beside that option. Both forms err toward reading the path: the author of a line that
/// is refused wrongly sees it, and nobody sees one that passes wrongly. But for the array in a
/// step's command the function judges a line by its text alone, so two limits stand:
/// - It sees nothing that passes between two lines through a variable, an array or a function:
///   neither what another line puts into one that this line uses, nor what a later line takes from
///   this one, as by `$_` behind a step or by a cut of an entry's text.
/// - A command continued over two physical lines is two lines to it, and so is a list, a quote or
///   a here-document that an earlier line opens: a line inside one is judged as if it stood alone.
fn documented(script: &str, code: &str, words: &[Word], path: &regex::Match<'_>) -> bool {
    if code.contains("--lib") {
        return false;
    }
    if let [entry] = words {
        return DOC_NAME.is_match(&code[entry.range.start..path.start()])
            && DOC_COUNT.is_match(&code[path.end()..entry.range.end])
            && entry.shell.trim_matches(['(', ')']).is_empty();
    }
    let written: Vec<&str> = (words.iter().map(|word| &code[word.range.clone()])).collect();
    let Some(doc) = (written.iter()).position(|word| matches!(*word, "--" | "--doc")) else {
        return false;
    };
    let (["step", name, "deadline", limit, command @ ..], ["--doc", filters @ ..]) =
        written.split_at(doc)
    else {
        return false;
    };
    fn named<'a>(word: &'a str, opening: &str, closing: &str) -> Option<&'a str> {
        let name = (word.strip_prefix(opening)).and_then(|name| name.strip_suffix(closing))?;
        let letter = |character: char| character.is_ascii_alphanumeric() || character == '_';
        (!name.is_empty() && name.chars().all(letter)).then_some(name)
    }
    let toolchain = |word: &str| named(word, "\"+$", "\"").is_some();
    let array =
        |word: &str| named(word, "\"${", "[@]}\"").is_some_and(|name| holds_cargo(script, name));
    let options = match command {
        ["cargo", "test", options @ ..] => options,
        ["cargo", word, "test", options @ ..] if toolchain(word) => options,
        [word, "test", options @ ..] if array(word) => options,
        _ => return false,
    };
    let plain = |character: char| character.is_alphanumeric() || "_:-.=/+,@".contains(character);
    let mut plainly = [name, limit].into_iter().chain(options).chain(filters);
    words[doc].range.end <= path.start() && plainly.all(|word| word.chars().all(plain))
}

/// `TEST_PATHS` lists the attribute paths that make a `fn` of the cache crate a test: the crate's
/// own `test` attribute, which its sources name bare, and the built-in one by its two full paths.
const TEST_PATHS: [&str; 3] = ["test", "core::prelude::v1::test", "std::prelude::v1::test"];

/// `test_path` is true where `attribute`, the tokens of one attribute, is a path alone that
/// `TEST_PATHS` lists: names with `::` between them, with or without a leading `::` and with or
/// without `r#` on a name. An attribute with arguments or a value is a form this reader leaves
/// unread, and a path of another crate or tool that ends in `test` is no test attribute.
fn test_path(text: &str, attribute: &[(usize, &Entry)]) -> bool {
    let segments = match attribute {
        [(_, first), rest @ ..] if word(text, first) == "::" => rest,
        all => all,
    };
    let shaped = segments.len() % 2 == 1
        && segments.iter().enumerate().all(|(at, (_, entry))| {
            if at % 2 == 0 {
                matches!(entry.kind(), Token::Ident { .. })
            } else {
                word(text, entry) == "::"
            }
        });
    let path: String = segments
        .iter()
        .map(|(_, entry)| unraw(word(text, entry)))
        .collect();
    shaped && TEST_PATHS.contains(&path.as_str())
}

/// `keeper_test` is true where `caller` names a test fn of a storage keeper: a prefix of
/// `STORAGE_LIBRARY` and the name, as libtest lists it, of the one `fn` of that name at the top
/// level of the keeper's file or, for a prefix that ends in a module of that file, in the body of
/// the file's one `mod` item of that name. The `fn` stands under a test attribute
/// ([`test_path`]) and under no attribute whose name starts with `cfg`. Where the scope holds a
/// second `fn` of the name, the file a second `mod` item of the name, or the `fn` a `cfg`, the
/// attributes decide what builds, and this reader evaluates none, so the caller is no test.
fn keeper_test(top: &Path, caller: &Text) -> Result<bool, Error> {
    let Some(caller) = caller.to_str() else {
        return Ok(false);
    };
    let Some((file, prefix)) = STORAGE_LIBRARY
        .iter()
        .find(|(_, prefix)| caller.starts_with(prefix))
    else {
        return Ok(false);
    };
    kept_test(top, file, prefix, &caller[prefix.len()..])
}

fn kept_test(top: &Path, file: &str, prefix: &str, name: &str) -> Result<bool, Error> {
    let bare = unraw(name);
    if bare.is_empty()
        || !bare
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        || listed_name(bare) != name
    {
        return Ok(false);
    }
    let path = top.join("crates/kestrike/src/storage").join(file);
    let text = rust_source(&path)?;
    let tokens = tokens_of(&path, &text)?;
    let own = format!("storage::{}::", listed_path(file));
    let Some(inside) = prefix.strip_prefix(own.as_str()) else {
        return Ok(false);
    };
    let mut entries = siblings(&tokens, None);
    if let Some(module) = inside.strip_suffix("::").map(unraw) {
        let mut items = (0..entries.len()).filter(|place| {
            word(&text, entries[*place].1) == "mod"
                && entries
                    .get(place + 1)
                    .is_some_and(|(_, entry)| unraw(word(&text, entry)) == module)
        });
        let (Some(place), None) = (items.next(), items.next()) else {
            return Ok(false);
        };
        let Some(body) = bracketed(&entries, place + 2, Bracket::Brace) else {
            return Ok(false);
        };
        entries = siblings(&tokens, Some(body));
    }
    let mut named = functions(&tokens, &text, &entries)
        .into_iter()
        .filter(|function| function.name == name);
    let (Some(function), None) = (named.next(), named.next()) else {
        return Ok(false);
    };
    Ok(function.is_test(&text))
}

/// `Function` is one `fn` of a scope: its name as libtest lists it, and the tokens of each of its
/// outer attributes.
struct Function<'a> {
    name: String,
    attributes: Vec<Vec<(usize, &'a Entry)>>,
}

impl Function<'_> {
    /// Whether the `fn` stands under a test attribute ([`test_path`]) and under no attribute whose
    /// name starts with `cfg`.
    fn is_test(&self, text: &str) -> bool {
        let gated = |attribute: &Vec<(usize, &Entry)>| {
            attribute
                .first()
                .is_some_and(|(_, first)| unraw(word(text, first)).starts_with("cfg"))
        };
        !self.attributes.iter().any(gated)
            && self
                .attributes
                .iter()
                .any(|attribute| test_path(text, attribute))
    }

    /// Whether some attribute is or can install a test attribute of any path ([`installs_test`]).
    fn may_be_test(&self, tokens: &Tokens, text: &str) -> bool {
        self.attributes
            .iter()
            .any(|attribute| installs_test(tokens, text, attribute))
    }
}

/// `functions` returns each `fn` that stands as an item among `entries`, the tokens of one scope.
fn functions<'a>(
    tokens: &'a Tokens,
    text: &str,
    entries: &[(usize, &'a Entry)],
) -> Vec<Function<'a>> {
    let is = |place: usize, expected: &str| {
        entries
            .get(place)
            .is_some_and(|(_, entry)| word(text, entry) == expected)
    };
    let named = |place: usize| {
        let (_, name) = entries.get(place + 1).filter(|_| is(place, "fn"))?;
        matches!(name.kind(), Token::Ident { .. }).then(|| (place, listed_name(word(text, name))))
    };
    (0..entries.len())
        .filter_map(named)
        .map(|(place, name)| {
            let mut start = place;
            while start > 0 {
                let before = entries[start - 1].1;
                let qualifier = matches!(
                    word(text, before),
                    "pub" | "const" | "async" | "unsafe" | "extern"
                ) || matches!(before.kind(), Token::Literal { .. })
                    || (start >= 2
                        && is(start - 2, "pub")
                        && bracketed(entries, start - 1, Bracket::Parenthesis).is_some());
                if !qualifier {
                    break;
                }
                start -= 1;
            }
            let attributes = outer_groups(text, entries, start)
                .into_iter()
                .map(|group| siblings(tokens, Some(group)))
                .collect();
            Function { name, attributes }
        })
        .collect()
}

/// `may_make_test` is true where a macro call that stands as an item among `entries`, the tokens of
/// one scope, can give the scope a test that this check does not read. Three calls give none where
/// their arguments hold no test attribute and no attribute that a macro's variable names:
/// - one that [`wrapper_call`] reads, whose module [`lines`] gives;
/// - one of the standard library's macros in [`ITEM_MACROS`] while the crate defines none of its name;
/// - one by its bare name of a macro that the file defines ahead of it in a scope around it, where
///   the arguments and each definition of the name in the file hold no macro call ([`calls_outside`])
///   and no such attribute.
fn may_make_test(
    loaded: &Loaded,
    tokens: &Tokens,
    text: &str,
    entries: &[(usize, &Entry)],
) -> Result<bool, Error> {
    let all = tokens.entries();
    let is = |at: usize, expected: &str| word(text, &all[at]) == expected;
    let attributed = |group: usize| {
        let end = all[group].range().end;
        (group + 1..all.len())
            .take_while(|at| all[*at].range().start < end)
            .filter(|at| is(at - 1, "#"))
            .map(|at| siblings(tokens, Some(at)))
            .any(|attribute| {
                let variable = |(_, first): &(usize, &Entry)| word(text, first) == "$";
                attribute.first().is_some_and(variable) || installs_test(tokens, text, &attribute)
            })
    };
    let quiet = |group: usize| !calls_outside(all, text, group) && !attributed(group);
    for place in (0..entries.len()).filter(|place| calls_macro(text, entries, *place)) {
        let (called, inside) = (unraw(word(text, entries[place].1)), entries[place + 2].0);
        if loaded.wraps()? && wrapper_call(tokens, text, entries, place).is_some() {
            continue;
        }
        let standard = |(name, files): &(&str, &[&str])| *name == called && files.is_empty();
        if ITEM_MACROS.iter().any(standard)
            && !attributed(inside)
            && (loaded.exempt.ended(&loaded.top.join(SOURCE), called)?).is_none()
        {
            continue;
        }
        let mut bodies = (0..all.len())
            .filter(|at| is(*at, "macro_rules"))
            .filter_map(|at| definition(all, at, text).map(|(name, body)| (at, name, body)))
            .filter(|(_, name, _)| unraw(word(text, &all[*name])) == called)
            .peekable();
        // A definition reaches a call behind it in its own scope and in each scope inside that one.
        let call = entries[place].0;
        let around = |scope: Option<usize>| {
            let above = |group: &Option<usize>| group.map(|group| all[group].group());
            std::iter::successors(Some(all[call].group()), above).any(|group| group == scope)
        };
        let pathed = place > 0 && word(text, entries[place - 1].1) == "::";
        let reached = |(at, ..): &(usize, usize, usize)| *at < call && around(all[*at].group());
        let defined = !pathed && bodies.peek().is_some_and(reached);
        if !(defined && quiet(inside) && bodies.all(|(_, _, body)| quiet(body))) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `leads` returns where the module of `line` goes on, an item of a scope whose `path` values join `joins`
/// and whose file modules load from `base`: the module's file, and none for an inline module, with the
/// directory from which its own file modules load. It is `None` for each form of a `mod` item that
/// [`opened`] leaves unread.
fn leads(
    source: &Path,
    line: &Line,
    joins: &str,
    base: &str,
) -> Result<Option<(Option<String>, String)>, Error> {
    let mut gates = line
        .attributes
        .iter()
        .filter(|attribute| !attribute.starts_with("path="));
    let read = match (gates.next(), gates.next()) {
        (None, _) => true,
        (Some(gate), None) => (ORDINARY_LINES.iter().chain(&HOLDER_LINES)).any(|line| line == gate),
        _ => false,
    };
    if !read || line.inner_gate {
        return Ok(None);
    }
    let own = format!("{base}/{}", unraw(&line.name));
    match &line.paths[..] {
        [] if line.moved => {}
        [] if !line.file => return Ok(Some((None, own))),
        [] => {
            for file in default_files(&own) {
                if stands(&source.join(&file))? {
                    return Ok(Some((Some(file), own)));
                }
            }
        }
        [Some(path)] => {
            return Ok(resolved(joins, path).map(|target| {
                if line.file {
                    let own = beside(&target).to_owned();
                    (Some(target), own)
                } else {
                    (None, target)
                }
            }));
        }
        _ => {}
    }
    Ok(None)
}

/// The library's target as a refusal names it.
const IN_LIBRARY: &str = "the library's target";

/// What [`opened`] finds at or below a filter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opened {
    /// A test that one of the targets asked builds.
    Test,
    /// No such test, and every module at or below the filter was read whole.
    Nothing,
    /// No such test, and a form that this check does not read, which can hold one.
    Unread,
}

/// `opened` asks the sources whether one of the targets `asked` builds, in a lane outside Loom, a test
/// of `tree` whose name opens with `filter`. It follows the `mod` items from the tree's `mod.rs` down
/// along the filter, each as [`lines`] reads it and through the `#[path]` that mounts its file, joins
/// their names to each test's name as libtest lists it, and takes the test's targets by that name
/// from the trees' lists ([`Split::built`]). It ends at the first such test.
///
/// It leaves unread, at each place where the lists give one of the targets asked a test:
/// - a `mod` item under attributes outside [`ORDINARY_LINES`], [`LOOM_LINES`] and [`HOLDER_LINES`] or
///   under a `path` that names no one file below the crate's sources, one whose file does not stand,
///   does not read or mounts itself again, and a file or an inline module that an [`inner_gate`]
///   decides. A module of [`LOOM_LINES`] holds no test of such a lane and is passed over;
/// - a `fn` under an attribute that is or can install a test attribute, where [`Function::is_test`]
///   takes none: one behind a `cfg` or a `cfg_attr`, or under another crate's test attribute;
/// - a macro call that [`may_make_test`]. Where the filter goes on into a module that the call's
///   scope declares by a `mod` item, the call stands above the filter and leaves nothing unread.
///
/// # Errors
///
/// The faults of [`Loaded::wraps`] and of [`Exempt::ended`], and the bounds of [`Walk`].
fn opened(loaded: &Loaded, tree: &Split, filter: &str, asked: &[&str]) -> Result<Opened, Error> {
    let source = loaded.top.join(SOURCE);
    let wraps = loaded.wraps()?;
    let asks = |name: &str, exact: bool| {
        let built = tree.built(&Text::from(name), exact);
        (built.library && asked.contains(&IN_LIBRARY))
            || built.targets.iter().any(|target| asked.contains(target))
    };
    let mut found = Opened::Nothing;
    let mut walk = Walk::default();
    let root = format!("{}/mod.rs", tree.directory());
    let mut files = vec![(root, tree.directory(), tree.module.to_owned(), Vec::new())];
    while let Some((file, base, module, mut way)) = files.pop() {
        let path = source.join(&file);
        let read = rust_source(&path).and_then(|text| Ok((tokens_of(&path, &text)?, text)));
        let Ok((tokens, text)) = read else {
            found = Opened::Unread;
            continue;
        };
        if inner_gate(&tokens, &text, &siblings(&tokens, None)) {
            found = Opened::Unread;
            continue;
        }
        (walk.visits, walk.expansions) = (0, 0);
        way.push(file.clone());
        let mut scopes = vec![(None, beside(&file).to_owned(), base, module)];
        while let Some((scope, joins, base, module)) = scopes.pop() {
            let entries = siblings(&tokens, scope);
            let lines = lines(&tokens, &text, scope, wraps);
            walk.visit(
                &source,
                &file,
                &lines,
                copied(&lines, &[], &file, &joins, &module),
            )?;
            for function in functions(&tokens, &text, &entries) {
                let name = format!("{module}::{}", function.name);
                if !name.starts_with(filter)
                    || !function.may_be_test(&tokens, &text)
                    || !asks(&name, true)
                {
                    continue;
                }
                if function.is_test(&text) {
                    return Ok(Opened::Test);
                }
                found = Opened::Unread;
            }
            let mut inside = false;
            for line in &lines {
                let named = format!("{module}::{}", line.name);
                let below = format!("{named}::");
                let along = filter.starts_with(&below);
                inside |= along;
                let loom = LOOM_LINES
                    .iter()
                    .any(|gate| line.attributes.iter().any(|held| held == gate));
                if loom || !(along || (below.starts_with(filter) && asks(&below, false))) {
                    continue;
                }
                match leads(&source, line, &joins, &base)? {
                    None => found = Opened::Unread,
                    Some((Some(file), _)) if way.contains(&file) => found = Opened::Unread,
                    Some((Some(file), base)) => files.push((file, base, named, way.clone())),
                    Some((None, base)) => {
                        let at = |place: &usize| entries[*place].1.range().start == line.start;
                        let body = (0..entries.len())
                            .find(at)
                            .and_then(|place| bracketed(&entries, place + 2, Bracket::Brace));
                        scopes.extend(body.map(|body| (Some(body), base.clone(), base, named)));
                    }
                }
            }
            if !inside
                && asks(&format!("{module}::"), false)
                && may_make_test(loaded, &tokens, &text, &entries)?
            {
                found = Opened::Unread;
            }
        }
    }
    Ok(found)
}

/// `shell_code` returns the part of `line`, one line of a shell script, ahead of its comment: the
/// text up to the first `#` that starts a shell word outside quotes and outside a parameter
/// expansion, or the whole line. A `#` starts a word at the line's start and behind a blank or one
/// of `;`, `&`, `|`, `<` and `>`. A `#` inside a word, as in `r#type` or `$#`, behind a
/// parenthesis, between `${` and the `}` that closes it and inside single or double quotes starts
/// no comment. Where
/// the forms part, the reader keeps the rest of the line as code: Bash takes a `#` directly
/// behind the `)` of a subshell as a comment and one behind the `)` of a substitution as text, and
/// the reader keeps both. A backslash outside single quotes takes the character behind it as text.
/// The reader judges each line alone: it follows no quote that an earlier line opened and no
/// here-document.
///
/// Once a line has shown the reader one of these forms, no `#` starts a comment for it to the line's
/// end, so a path of a real comment there is read as well:
/// - the unquoted text `=~`, whose pattern can hold a `|` ahead of a `#` as text;
/// - an unquoted `(` directly behind `?`, `*`, `+`, `@` or `!`, which opens a group of an extended
///   pattern that can hold the same;
/// - a backquote outside single quotes and a `$(` inside double quotes, whose command can hold a
///   comment or quotes of its own;
/// - a quote that opens as `$'`, inside which a backslash can escape the closing quote;
/// - a quote that opens or closes between `${` and its `}`, where a `}` in quotes closes nothing;
/// - an unquoted `[` directly behind a letter, a digit or `_`, which opens a subscript that can hold
///   a blank ahead of a `#`.
///
/// The offset beside the code is that of the first `#` that the reader keeps and that Bash can take
/// for a comment's start: one behind a blank, an operator, a parenthesis or a backquote, outside the
/// quotes of a
/// line that has shown none of those forms. It is the code's length where no such `#` stands.
fn shell_code(line: &str) -> (&str, usize) {
    let (mut quote, mut escaped, mut word_start) = (None, false, true);
    let (mut dollar, mut expansions, mut unfollowed) = (false, 0_usize, false);
    let mut kept = line.len();
    for (at, character) in line.char_indices() {
        if escaped {
            (escaped, word_start, dollar) = (false, false, false);
            continue;
        }
        unfollowed |= match (quote, character) {
            (None, '~') => line[..at].ends_with('='),
            (None, '(') => line[..at].ends_with(['?', '*', '+', '@', '!']),
            (None, '[') => {
                line[..at].ends_with(|last: char| last.is_ascii_alphanumeric() || last == '_')
            }
            (_, '\'' | '"') if expansions > 0 => true,
            (None, '\'') | (Some('"'), '(') => dollar,
            (None | Some('"'), '`') => true,
            _ => false,
        };
        let opens = [' ', '\t', ';', '&', '|', '<', '>', '(', ')', '`'];
        if character == '#' && (quote.is_none() || unfollowed) && line[..at].ends_with(opens) {
            kept = kept.min(at);
        }
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (Some('\''), _) => {}
            (_, '\\') => escaped = true,
            (_, '{') if dollar || expansions > 0 => expansions += 1,
            (_, '}') if expansions > 0 => expansions -= 1,
            (None, '\'' | '"') => quote = Some(character),
            (None, '#') if word_start && expansions == 0 && !unfollowed => {
                return (&line[..at], kept.min(at));
            }
            _ => {}
        }
        dollar = character == '$' && quote != Some('\'');
        word_start = quote.is_none()
            && !escaped
            && matches!(character, ' ' | '\t' | ';' | '&' | '|' | '<' | '>');
    }
    (line, kept)
}

/// `Word` is one word of a shell line's code as [`shell_words`] splits it.
struct Word {
    /// The word's bytes in the code, its quotes and backslashes among them.
    range: Range<usize>,
    /// The word's text with its quotes and backslashes taken off, which is the word that Bash
    /// hands on where it holds no expansion; an expansion stays in the text as it is written,
    /// and `shell` marks it. Inside double
    /// quotes a backslash stays where it stands ahead of another character than `$`, a backquote,
    /// `"` and `\`, as Bash keeps it there.
    text: String,
    /// Each character that makes the word more than text: `$` and a backquote outside single
    /// quotes, one of `;&|<>()` outside quotes, one of `{}*?[~` outside quotes, which can open a
    /// brace, pathname or tilde expansion, and a quote or a backslash that the line leaves open.
    /// The reader follows no expansion, so it marks each such character, also in a word that
    /// Bash would leave as it stands.
    shell: String,
    /// The offset in the code of each character of `shell`, and the word's end for a quote or a
    /// backslash that the line leaves open.
    marks: Vec<usize>,
}

impl Word {
    /// `closes` is true where the word's last character is one of `operators`, outside quotes and
    /// behind no backslash.
    fn closes(&self, operators: &[char]) -> bool {
        self.shell.ends_with(operators) && self.marks.last() == Some(&(self.range.end - 1))
    }
}

/// `shell_words` splits `code`, the code of one line of a shell script, at each blank that stands
/// outside quotes and behind no backslash. It follows quotes and backslashes as [`shell_code`]
/// does, and judges the line alone.
fn shell_words(code: &str) -> Vec<Word> {
    let mut words = Vec::new();
    let mut open: Option<Word> = None;
    let (mut quote, mut escaped) = (None, false);
    for (at, character) in code.char_indices() {
        if quote.is_none() && !escaped && matches!(character, ' ' | '\t') {
            words.extend(open.take());
            continue;
        }
        let word = open.get_or_insert_with(|| Word {
            range: at..at,
            text: String::new(),
            shell: String::new(),
            marks: Vec::new(),
        });
        word.range.end = at + character.len_utf8();
        match (quote, character) {
            _ if escaped => {
                escaped = false;
                if quote == Some('"') && !"$`\"\\".contains(character) {
                    word.text.push('\\');
                }
                word.text.push(character);
            }
            (Some(closing), _) if character == closing => quote = None,
            (Some('\''), _) => word.text.push(character),
            (_, '\\') => escaped = true,
            (None, '\'' | '"') => quote = Some(character),
            _ => {
                let unquoted = quote.is_none() && ";&|<>(){}*?[~".contains(character);
                if unquoted || "$`".contains(character) {
                    word.shell.push(character);
                    word.marks.push(at);
                }
                word.text.push(character);
            }
        }
    }
    if let Some(word) = &mut open
        && (quote.is_some() || escaped)
    {
        word.shell.push(quote.unwrap_or('\\'));
        word.marks.push(word.range.end);
    }
    words.extend(open);
    words
}

/// `Reach` is what the script readers take of the command that a name stands in.
#[derive(Clone, PartialEq)]
enum Reach {
    /// A command of another package than the kernel crate's, which places no test of that crate.
    Elsewhere,
    /// A command of the kernel package. `library` is true where it selects the library's target,
    /// `tests` holds each test target that it names, and `every` is true where it selects every
    /// test target of the package.
    Kernel {
        library: bool,
        tests: Vec<String>,
        every: bool,
    },
    /// A search of the report of a test that the library's executable runs. The step hands the
    /// name to no test command: the name is held to the library's target as a filter and stands
    /// for no test that a lane runs.
    Searched,
    /// No command: neither [`DECLARED`], the keyops driver's constant nor a Cargo test command
    /// explains where the name stands.
    Unread,
}

impl Reach {
    /// The reach of a row of [`DECLARED`] or of the replay constant: a command of the kernel
    /// package that selects the library's target and each of `tests`, or [`Reach::Searched`]
    /// where `tests` is [`SEARCHED`] alone.
    fn library(tests: &[&str]) -> Self {
        if tests == [SEARCHED] {
            return Self::Searched;
        }
        let tests = tests.iter().map(|test| (*test).to_owned()).collect();
        Self::Kernel {
            library: true,
            tests,
            every: false,
        }
    }
}

/// `ScriptName` is one path of the lane script or the keyops driver as [`script_names`] reads it.
struct ScriptName {
    /// The file that holds the path, below the checkout's top.
    file: &'static str,
    name: Text,
    /// True where the name is read as a test's whole name: its command takes it under `--exact`,
    /// or its row of [`DECLARED`] says so. A name that is not exact is a filter, which this check
    /// reads as selecting each test whose name it opens.
    exact: bool,
    reach: Reach,
    /// [`CargoTest::ignored`] of the Cargo test command that the name is a word of or that its row of
    /// [`DECLARED`] names, `Some(true)` for
    /// the keyops driver's replay constant, and `None` for every other name.
    ignored: Option<bool>,
}

/// A row of [`DECLARED`]: the declaration's name, the test targets that its command selects beside
/// the library's target, or [`SEARCHED`] alone where the step hands the name to no test command,
/// whether each name is a test's whole name, one that the command takes
/// under `--exact` or one whose own line the step requires of a run's output, whether the
/// declaration is a list in parentheses, where the step reads its value as an array, or one
/// plain word, the lane whose step reads the declaration, and [`CargoTest::ignored`] of the command
/// that runs the names, which is `None` where no command does.
type Declared = (
    &'static str,
    &'static [&'static str],
    bool,
    bool,
    &'static str,
    Option<bool>,
);

/// `SEARCHED` stands in a row of [`DECLARED`] in the place of its test targets, and is no target:
/// the step searches a report for the row's name and hands the name to no test command.
const SEARCHED: &str = "a report";

/// `DECLARED` is the table of the lane script's declarations whose names the reader takes. The
/// command of each row but the frame's is one of the kernel package that selects the library's
/// target.
/// - `TSAN_FILTERS` holds the filters of the ThreadSanitizer step's run, a command of the
///   library's target and `storage_unit`.
/// - `TSAN_POSITIVE` is the test whose passing line the step requires of that run's output.
/// - `TSAN_CONTROL` is the control. It stands on that run behind `--skip`, where it selects
///   nothing, and the step runs it under `--exact` in the library's executable alone.
/// - `TSAN_FRAME` opens the frame that the step requires of the control's report. The step
///   searches that report for it and hands it to no test command, so it stands as a filter on
///   the control's executable and answers for no keeper.
/// - `LITMUS_TESTS` holds the litmus step's loops. A command of the library's target runs the first
///   field of each entry under `--ignored` and `--exact`, and the step reads the rest of the entry as
///   a label.
///
/// The run of the filters and the control's own hold neither `--ignored` nor `--include-ignored`.
///
/// A row gives its command to a path that is an element's [`first_field`] and to no other. The table
/// holds no row for a target that the lane script hands no name to.
const DECLARED: [Declared; 5] = [
    (
        FILTERS,
        &["storage_unit", "cell_unit"],
        false,
        true,
        "tsan",
        Some(false),
    ),
    (
        POSITIVE,
        &["storage_unit", "cell_unit"],
        true,
        false,
        "tsan",
        Some(false),
    ),
    (CONTROL, &[], true, false, "tsan", Some(false)),
    ("TSAN_FRAME", &[SEARCHED], false, false, "tsan", None),
    (LITMUS, &[], true, true, "litmus", Some(true)),
];

/// The lane script's list of the filters of its ThreadSanitizer step's run, as a row of [`DECLARED`]
/// names it.
const FILTERS: &str = "TSAN_FILTERS";

/// The lane script's name of the test whose passing line the ThreadSanitizer step requires of that
/// run's output.
const POSITIVE: &str = "TSAN_POSITIVE";

/// The lane script's name of the ThreadSanitizer step's control, which stands on the run of the
/// filters behind `--skip`.
const CONTROL: &str = "TSAN_CONTROL";

/// The lane script's list of its litmus step's loops, as a row of [`DECLARED`] names it.
const LITMUS: &str = "LITMUS_TESTS";

/// `element` returns the place, in the text of `word`, of what the lane hands on of that word, a word
/// of the declaration of `row`. The word that opens a declaration holds the row's name and `=`, or
/// `=(` or `+=(` of a list, ahead of its element, and the one that closes a list holds a `)` behind
/// it: neither is text of the element.
fn element(row: &Declared, word: &Word) -> Range<usize> {
    let opening = if row.3 { "=(" } else { "=" };
    let opens = !row.3 || word.shell.starts_with('(');
    let value = word.text.strip_prefix(row.0).filter(|_| opens);
    let value = value.and_then(|value| value.trim_start_matches('+').strip_prefix(opening));
    let start = word.text.len() - value.map_or(word.text.len(), str::len);
    let closes = word.shell.ends_with(')') && word.text[start..].ends_with(')');
    start..word.text.len() - usize::from(closes)
}

/// `first_field` is true where `path`, a path in the text of `word`, is what the lane hands on of that
/// word, an element of the declaration of `row`. The path opens the [`element`], and the element ends
/// behind it. Of an entry of [`LITMUS`] the lane takes `${entry%% *}`, the entry's text ahead of its
/// first space, so there a space can follow the path as well.
fn first_field(row: &Declared, word: &Word, path: &regex::Match<'_>) -> bool {
    let element = element(row, word);
    let label = row.0 == LITMUS && word.text[path.end()..].starts_with(' ');
    path.start() == element.start && (path.end() == element.end || label)
}

/// `REPLAY` names the constant of the keyops driver whose value the driver's replay runs: a
/// command of the kernel package that selects the library's target and takes the whole value as
/// one name under `--exact`.
const REPLAY: &str = "REPLAY_TEST";

/// `assigns` is true where `word`, a word of `code`, is an assignment that is text alone: a name,
/// `=` or `+=`, and a value with no mark of [`Word::shell`].
fn assigns(code: &str, word: &Word) -> bool {
    let (name, _) = code[word.range.clone()].split_once('=').unwrap_or_default();
    let name = name.strip_suffix('+').unwrap_or(name);
    let plain = |character: char| character.is_ascii_alphanumeric() || character == '_';
    let named = name.chars().all(plain) && name.starts_with(|first: char| !first.is_ascii_digit());
    named && word.shell.is_empty()
}

/// `keeps` is true where Bash keeps a list's assignment by `behind`, the code of its line behind the
/// closing `)`. Nothing is glued to the `)` but a blank or an operator. Behind it stand, in any
/// order, assignments of text alone and redirections by `<`, `>` or `>>` of a file that is text
/// alone, and then the line's end, a `;`, or `&&` or `||` with a command on the line, with no
/// single `&` and no open quote or backslash behind it and with no `&&`, `||` or `|` at the line's end.
///
/// Every other form gives the assignment away: a single `&` or `|` puts it into a subshell, also
/// where the `&` ends a list of commands that `&&` and `||` join, a command's word takes it for
/// that command alone, and text glued to the `)` makes the whole word no list. An operator at the
/// line's end takes the next line into the list of commands, and the function reads no `&` there. The
/// function also
/// answers no for forms that Bash keeps and that it does not tell apart, as a redirection by `&>` or
/// `2>&1` and one with an operator glued behind its file.
fn keeps(behind: &str) -> bool {
    if !behind.is_empty() && !behind.starts_with([' ', '\t', ';', '&', '|', '<', '>']) {
        return false;
    }
    let words = shell_words(behind);
    let joined = words.last().is_some_and(|last| last.closes(&['&', '|']));
    let mut rest = words.iter();
    while let Some(word) = rest.next() {
        let written = &behind[word.range.clone()];
        let redirection = written.trim_start_matches(|digit: char| digit.is_ascii_digit());
        let file = redirection.trim_start_matches(['<', '>']);
        let operator = &redirection[..redirection.len() - file.len()];
        if ["<", ">", ">>"].contains(&operator) && word.shell == operator {
            if file.is_empty() && rest.next().is_none_or(|file| !file.shell.is_empty()) {
                return false;
            }
        } else if written.starts_with("&&") || written.starts_with("||") {
            let alone = |word: &Word| {
                word.shell
                    .replace("&&", "")
                    .contains(['&', '\\', '\'', '"'])
            };
            let command = written.len() > 2 || rest.len() > 0;
            return command && !joined && !alone(word) && !rest.any(alone);
        } else if !assigns(behind, word) {
            return written.starts_with(';');
        }
    }
    true
}

/// `Listing` is a declaration of a row of [`DECLARED`] in the lane script, as [`declared`] reads it.
struct Listing {
    row: Declared,
    /// The place, a line's index and an offset in its code, at which the words end that can be
    /// elements of the declaration.
    end: (usize, usize),
    /// The index of the declaration's last line, and `None` for a list whose close the reader does not
    /// see.
    close: Option<usize>,
    /// True where Bash keeps the assignment, which for a list is judged at its close.
    kept: bool,
}

/// `LaneLine` is one line of the lane script: its code and the offset in it of the first `#` kept, as
/// [`shell_code`] gives them, and the code's words.
type LaneLine<'a> = (&'a str, usize, Vec<Word>);

/// `declared` returns the declaration that the line at `place` of `lines`, the lines of the lane
/// script, opens. A declaration is an assignment in the form of its row, with the row's name as the
/// line's first word. [`script_names`]
/// asks whether the lane reads it where it stands.
/// - A row of one plain word takes `=` and a word that is text alone, with no expansion, no
///   operator, no parenthesis and no quote left open, and every later word of the line is an
///   assignment that is text alone. Ahead of a command's word Bash sets the value for that
///   command alone; a later assignment that holds an operator or an expansion leaves the line
///   unread as well, also where Bash would keep the values, since the reader does not tell
///   those forms apart.
/// - A row of a list takes `=` or `+=` and a value that opens with `(`. The list runs to the `)` that
///   closes this parenthesis, on that line or a later one, and [`keeps`] judges what stands behind
///   it: where Bash keeps no such assignment, no element of any of its lines counts. The reader cuts
///   no word and follows no expansion: a word that holds another mark than that `)`, an operator, a
///   `$`, a backquote, a parenthesis or a brace or glob character, ends the elements ahead of itself,
///   so each path of that word and behind it stands in no declaration, also an element with more than
///   the `)` glued behind it, as in `NAME);`, which Bash keeps. A list whose close the reader does
///   not see holds no element: one that the script's end leaves open, and one with a line ahead of its
///   close that leaves a quote or a backslash open or holds a `#` that can be text or a comment's
///   start, none of which the reader follows.
///
/// Any other form of a row's name declares nothing.
fn declared(lines: &[LaneLine<'_>], place: usize) -> Option<Listing> {
    let (code, _, words) = &lines[place];
    let first = words.first()?;
    let assigned = &code[first.range.clone()];
    let (row, value) = DECLARED.iter().find_map(|row| {
        let rest = assigned.strip_prefix(row.0)?;
        let added = rest.strip_prefix("+=").filter(|_| row.3);
        let value = added.or_else(|| rest.strip_prefix('='))?;
        Some((*row, value))
    })?;
    if value.starts_with('(') != row.3 {
        return None;
    }
    let listing = |end, close, kept| Listing {
        row,
        end,
        close,
        kept,
    };
    if !row.3 {
        let alone = first.shell.is_empty() && words[1..].iter().all(|word| assigns(code, word));
        return alone.then(|| listing((place, first.range.end), Some(place), true));
    }
    let (mut depth, mut end) = (0_usize, None);
    let unseen = || Some(listing((place, 0), None, false));
    for (line, (code, kept, words)) in lines.iter().enumerate().skip(place) {
        if *kept < code.len() {
            return unseen();
        }
        for word in words {
            let opening = word.shell.strip_prefix('(').filter(|_| depth == 0);
            let marks = opening.unwrap_or(&word.shell);
            if marks == ")" {
                end.get_or_insert((line, word.range.end));
            } else if !marks.is_empty() {
                end.get_or_insert((line, word.range.start));
            }
            for (mark, at) in word.shell.chars().zip(&word.marks) {
                match mark {
                    '(' => depth += 1,
                    ')' if depth == 1 => {
                        return end.map(|end| listing(end, Some(line), keeps(&code[at + 1..])));
                    }
                    ')' => depth -= 1,
                    '\\' | '\'' | '"' => return unseen(),
                    _ => {}
                }
            }
        }
    }
    unseen()
}

/// `CargoTest` is a Cargo test command that [`cargo_test`] read. `names` is the index of the
/// first word behind the command's `--`, and the count of the line's words where it holds none.
#[derive(PartialEq)]
struct CargoTest {
    reach: Reach,
    exact: bool,
    names: usize,
    /// The values of the command's `--skip` options.
    skips: Vec<String>,
    /// Which tests the command runs of the ones its names select, by the sources' `#[ignore]`
    /// attributes: `Some(false)` for the tests without one, where the command holds neither
    /// `--ignored` nor `--include-ignored`, `Some(true)` for the tests with one, behind
    /// `--ignored`, and `None` for both, behind `--include-ignored`.
    ignored: Option<bool>,
}

impl CargoTest {
    /// `leaves_out` is true where a `--skip` of the command leaves out what `name`, a name of the
    /// command, selects: under `--exact` the test whose name equals the skip's value, and else each
    /// test whose name holds it. A name with no `--exact` is asked by the name under which a keeper
    /// keeps it ([`Built::kept`]), which closes a filter that is a keeper's module whole with `::`,
    /// and as it stands where no keeper keeps it: a filter that ends inside a module's name opens
    /// tests whose names do not hold it closed, so a skip that the closed form alone holds leaves
    /// none of them out.
    fn leaves_out(&self, name: &str) -> bool {
        let filter = Text::from(name);
        let kept = split_of(&filter).built(&filter, false).kept;
        let asked = kept.unwrap_or(filter);
        let left = |skip: &String| {
            if self.exact {
                skip == name
            } else {
                asked.contains(&Text::from(skip.as_str()))
            }
        };
        self.skips.iter().any(left)
    }
}

/// `JOINED` lists the long options of `cargo test` that take a value, which one word can hold behind
/// `=`, but for the ones that [`cargo_test`] reads or refuses by name.
const JOINED: [&str; 10] = [
    "--bin",
    "--example",
    "--bench",
    "--exclude",
    "--features",
    "--jobs",
    "--profile",
    "--target-dir",
    "--message-format",
    "--color",
];

/// `VALUED` lists the options of the test executable that take the next word as their value where
/// the option's own word holds no `=`.
const VALUED: [&str; 6] = [
    "--skip",
    "--logfile",
    "--test-threads",
    "--color",
    "--format",
    "--shuffle-seed",
];

/// `BUILD_FLAGS` ends the name of each variable from which Cargo takes flags for the compiler:
/// `RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `CARGO_BUILD_RUSTFLAGS` and
/// `CARGO_TARGET_<TRIPLE>_RUSTFLAGS`.
const BUILD_FLAGS: &str = "RUSTFLAGS";

/// `flagged` is true where the text of `word` assigns a variable of [`BUILD_FLAGS`], with `=` or
/// `+=`: as an assignment of its line, as an operand of `env`, and as the operand of a command that
/// sets it for the commands behind it, as `export`.
fn flagged(word: &Word) -> bool {
    let name = word.text.split_once('=').map(|(name, _)| name);
    name.is_some_and(|name| name.trim_end_matches('+').ends_with(BUILD_FLAGS))
}

/// `unpassed` is true where `ahead`, words of `code`, one line's code, hold a command that Bash never
/// passes: `false` ahead of a `&&`, or `true` or `:` ahead of a `||`. The command is the first word
/// that is no assignment between that operator and the `;`, `&` or `|` ahead of it, whatever
/// operands it has, and a `&` or `|` of a redirection, as in `2>&1`, ends no command. The function
/// knows these three words alone and follows no group: it answers yes for the whole line, also where
/// a later `;` or operator of the other kind lets Bash reach the words behind it, and no for a
/// command that fails or passes always under another name, as `! true` and `exit`.
fn unpassed(code: &str, ahead: &[Word]) -> bool {
    let marks = ahead
        .iter()
        .flat_map(|word| word.shell.chars().zip(word.marks.iter().copied()));
    let marks: Vec<(char, usize)> = marks
        .filter(|(mark, at)| {
            let redirects = code[..*at].ends_with(['<', '>']) || code[at + 1..].starts_with('>');
            *mark == ';' || (matches!(mark, '&' | '|') && !redirects)
        })
        .collect();
    let (mut start, mut at) = (0, 0);
    while let Some((mark, place)) = marks.get(at).copied() {
        let doubled = mark != ';' && marks.get(at + 1) == Some(&(mark, place + 1));
        if doubled {
            let command = &code[start..place];
            let words = shell_words(command);
            let named = words.iter().find(|word| !assigns(command, word));
            let name = named.map_or("", |word| word.text.as_str());
            if (mark == '&' && name == "false") || (mark == '|' && matches!(name, "true" | ":")) {
                return true;
            }
        }
        at += 1 + usize::from(doubled);
        start = place + 1 + usize::from(doubled);
    }
    false
}

/// `runs` is true where Bash runs the command behind `ahead`, the words of `code`, one line's code,
/// ahead of it. It reads the words behind the last one that ends another command, which ends in `;`,
/// `&` or `|` and in no redirection's `<&`, `>&` or `>|`. Each of them
/// is text alone. They stand in this order, and each part can be left out: assignments;
/// the lane script's `step` or `judged` with a name; its `deadline` with a limit; and `env` with
/// operands in the order in which `env` reads them, first options `-u NAME` and behind them
/// assignments. `env` ends its options at the first assignment and takes a `-u` behind one for the
/// command's name. Every other word, as `printf` and `echo`,
/// takes the command for its own operands, or runs it in a form that the lane script does not use, as
/// `exec` and `then`: the function answers no for both. It answers no as well for two lines that
/// leave the build or the run other than [`cargo_test`] reads them: one with a word ahead of the
/// command that is [`flagged`], which builds the crate with other flags than the ones whose lists
/// judge the name, and one that is [`unpassed`]. It judges the line alone, so it sees no
/// command that an earlier line leaves open and no flag that an earlier line exports.
fn runs(code: &str, ahead: &[Word]) -> bool {
    let ends = |word: &Word| {
        let redirection = ["<&", ">&", ">|"]
            .iter()
            .any(|open| word.shell.ends_with(open));
        word.closes(&[';', '&', '|']) && !redirection
    };
    if unpassed(code, ahead) || ahead.iter().any(flagged) {
        return false;
    }
    let own = ahead.iter().rposition(ends);
    let own = &ahead[own.map_or(0, |at| at + 1)..];
    let mut rest = own.iter().peekable();
    while rest.next_if(|word| assigns(code, word)).is_some() {}
    for starts in [&["step", "judged"][..], &["deadline"]] {
        let start = rest.next_if(|word| starts.contains(&word.text.as_str()));
        if start.is_some() && rest.next().is_none() {
            return false;
        }
    }
    if rest.next_if(|word| word.text == "env").is_some() {
        while rest.next_if(|word| word.text == "-u").is_some() {
            if rest.next().is_none() {
                return false;
            }
        }
        while rest.next_if(|word| assigns(code, word)).is_some() {}
    }
    rest.next().is_none() && own.iter().all(|word| word.shell.is_empty())
}

/// `cargo_test` reads `words`, the words of `code`, one line's code, as a Cargo test command that is
/// written out on the line, and returns `None` for any other line. The command starts at the
/// first word `cargo`, and the words ahead of it are ones that run it, by [`runs`]. The word `test`
/// stands directly
/// behind that word, or behind one toolchain word, which opens with `+`: where another word
/// stands between them, `cargo` can be an operand of the command the shell runs, as in
/// `env -u cargo -u test`, and the reader takes no command. Every word from `cargo` on is text
/// alone: a word that holds a brace, `*`, `?`, `[` or `~` outside quotes, which Bash can expand
/// into other words, leaves the command unread as `$`, a backquote, an operator and a quote or a
/// backslash that the line leaves open do: the reader joins no lines. One `-p` or
/// `--package` names a package by a plain name, which opens with no `-`: Cargo refuses a flag in the
/// place of a value. Cargo reads a package from `-pNAME` and from a
/// group of short options that ends in `p` as well, as in `-qp NAME`, where the options ahead of
/// `p` are of `q`, `r` and `v`, which take no value: the reader takes no command with such a
/// word, so it counts no package short. A command with `--workspace` or
/// `--all` tests
/// every package whatever `-p` names, and behind a second `--` the test executable takes each
/// word as a filter, an option's name among them: the reader takes neither command. A command
/// with `--no-run` ahead of its `--` builds the test executables and runs none, and one with
/// Cargo's `--help` there, or with `-h` alone or behind `q`, `r` and `v` in a group of short
/// options, prints Cargo's usage. Behind its `--`,
/// `--list` prints the tests' names, `--bench` runs benchmarks in the tests' place, and `--help`,
/// `--h`, `-h` or a group of short options that holds `h` prints the test executable's usage.
/// Behind `-Z`, `--Z` or a group of short options that holds `Z` the test executable of a stable
/// toolchain ends with an error, whatever the value. One of a nightly toolchain runs its tests under
/// `-Z unstable-options`, and the reader, which keeps no toolchain of a command, refuses that as
/// well. The reader takes none of these commands, so a
/// line that runs no test explains no name and stands for no keeper's run. A command with
/// `--config`, `--target` or `--manifest-path` builds with other settings, for another target
/// or from another workspace than the one whose lists judge the name: the reader takes no such
/// command. Nor does it take one with Cargo's `-Z` ahead of the `--`, as a word of its own with
/// its value as the next word, glued to its value, or behind `q`, `r` and `v` in a group of
/// short options: an unstable flag builds with other settings than the ones whose lists judge
/// the name, and `-Z help` prints the flags and runs no test. Behind the
/// command's `--` an option of [`VALUED`] takes the next word as its value, whatever that word
/// is: the reader takes no command in which such an option is the last word, where the test executable
/// ends with an error, or stands directly ahead of a word that
/// opens with `-`, so it reads no option's value as `--skip` or `--exact`. The value of
/// `--test-threads`, the next word or one joined with `=`, is a positive number as the test
/// executable parses one: for every other value, as `auto` and `0`, it ends with an error and runs
/// no test, so the reader takes no such command. Each other name keeps
/// its own judgment, which [`script_names`] makes. The names of a command of the kernel package with
/// a `--skip` and no `--exact` are
/// [`Reach::Unread`]: the skip can leave out each test that such a name opens.
/// The test executable reads a skip from one word `--skip=VALUE` as well, and the reader
/// compares no such value with a name: it takes no command in which a word behind the `--`
/// opens with `--skip=`, so a line whose command can leave out the name it holds stands for no
/// keeper's run. The test executable refuses `--ignored` beside `--include-ignored` and runs no
/// test: the reader takes no such command. Cargo refuses a value joined to a long option that takes
/// none, as in `--tests=NAME`, and the test executable does, as in `--exact=NAME`: neither runs a
/// test, so the reader takes no command with such a word, which it knows by the option's absence from
/// [`JOINED`] and from [`VALUED`]. The command
/// selects the library's target by `--lib`, by `--benches` or by naming no target, a test target
/// by a `--test` of its own, and the library's target with every test target of the package by
/// `--tests` or by `--all-targets`. Under `--benches` Cargo runs the library's test executable
/// while the `[lib]` table of the package's manifest does not set `bench` to `false`, and it runs
/// no test target. Cargo runs documentation cases alone under `--doc` and refuses that option beside
/// any other that selects a target: the reader takes no command with `--doc` and one that selects the
/// library's target or a test target. A `--test` value is read without its quotes and names a
/// target by a plain name, as `-p` names a package: the reader takes no command with another value,
/// such as a
/// pattern, since it lists no test targets of a package that a pattern could match. The reader
/// lists no default targets of a package: on a command that names
/// no target, a name that another unit-test target alone builds is refused, though Cargo would
/// run it there.
fn cargo_test(code: &str, words: &[Word]) -> Option<CargoTest> {
    let cargo = words.iter().position(|word| word.text == "cargo")?;
    if !runs(code, &words[..cargo]) || words[cargo..].iter().any(|word| !word.shell.is_empty()) {
        return None;
    }
    let toolchain = |word: &Word| word.text.starts_with('+');
    let test = cargo + 1 + usize::from(words.get(cargo + 1).is_some_and(toolchain));
    if words.get(test).is_none_or(|word| word.text != "test") {
        return None;
    }
    let (mut packages, mut tests) = (Vec::new(), Vec::new());
    let (mut library, mut every, mut others) = (false, false, false);
    let mut documentation = false;
    let mut names = words.len();
    let plain = |name: &str| {
        let part = |character: char| character.is_ascii_alphanumeric() || "-_".contains(character);
        !name.is_empty() && !name.starts_with('-') && name.chars().all(part)
    };
    let mut rest = (test + 1..words.len()).map(|at| (at, words[at].text.as_str()));
    while let Some((at, word)) = rest.next() {
        let (option, value) = word
            .split_once('=')
            .map_or((word, None), |(option, value)| {
                (option, Some(value.to_owned()))
            });
        match option {
            "--" if value.is_some() => return None,
            "--" => {
                names = at + 1;
                break;
            }
            "-p" | "--package" | "--test" => {
                let value = value.or_else(|| rest.next().map(|(_, next)| next.to_owned()))?;
                if !plain(&value) {
                    return None;
                }
                if option == "--test" {
                    tests.push(value);
                } else {
                    packages.push(value);
                }
            }
            long if value.is_some() && long.starts_with("--") && !JOINED.contains(&long) => {
                return None;
            }
            "--lib" | "--benches" => library = true,
            "--tests" | "--all-targets" => every = true,
            "--workspace" | "--all" => return None,
            "--no-run" | "--help" => return None,
            "--config" | "--target" | "--manifest-path" => return None,
            "--doc" => documentation = true,
            "--bins" | "--bin" | "--examples" | "--example" | "--bench" => others = true,
            glued
                if glued.strip_prefix('-').is_some_and(|flags| {
                    flags
                        .trim_start_matches(['q', 'r', 'v'])
                        .starts_with(['p', 'h', 'Z'])
                }) =>
            {
                return None;
            }
            _ => {}
        }
    }
    let [package] = &packages[..] else {
        return None;
    };
    if documentation && (library || every || !tests.is_empty()) {
        return None;
    }
    if words[names..].iter().any(|word| word.text == "--") {
        return None;
    }
    let unrun = |word: &Word| {
        let text = word.text.as_str();
        let group = text.starts_with('-') && !text.starts_with("--") && text.contains(['h', 'Z']);
        matches!(text, "--list" | "--bench" | "--help" | "--h" | "--Z") || group
    };
    if words[names..].iter().any(unrun) {
        return None;
    }
    let valued = |word: &Word| VALUED.contains(&word.text.as_str());
    let taken = |pair: &[Word]| valued(&pair[0]) && pair[1].text.starts_with('-');
    if words[names..].windows(2).any(taken) || words[names..].last().is_some_and(valued) {
        return None;
    }
    let behind = &words[names..];
    let joined = behind
        .iter()
        .filter_map(|word| word.text.strip_prefix("--test-threads="));
    let apart = behind.windows(2);
    let apart = apart.filter(|pair| pair[0].text == "--test-threads");
    let mut threads = joined.chain(apart.map(|pair| pair[1].text.as_str()));
    if !threads.all(|count| count.parse::<NonZero<usize>>().is_ok()) {
        return None;
    }
    let exact = words[names..].iter().any(|word| word.text == "--exact");
    let skips = words[names..].windows(2);
    let skips = skips.filter(|pair| pair[0].text == "--skip");
    let skips: Vec<String> = skips.map(|pair| pair[1].text.clone()).collect();
    let joined = |word: &Word| {
        let option = word.text.split_once('=').map(|(option, _)| option);
        option.is_some_and(|option| {
            option == "--skip" || (option.starts_with("--") && !VALUED.contains(&option))
        })
    };
    if words[names..].iter().any(joined) {
        return None;
    }
    let flagged = |flag: &str| words[names..].iter().any(|word| word.text == flag);
    let ignored = match (flagged("--ignored"), flagged("--include-ignored")) {
        (true, true) => return None,
        (alone, false) => Some(alone),
        (false, true) => None,
    };
    let reach = if package == "kestrike" && !skips.is_empty() && !exact {
        Reach::Unread
    } else if package == "kestrike" {
        let library = library || every || (tests.is_empty() && !others && !documentation);
        Reach::Kernel {
            library,
            tests,
            every,
        }
    } else {
        Reach::Elsewhere
    };
    Some(CargoTest {
        reach,
        exact,
        names,
        skips,
        ignored,
    })
}

/// `script_names` returns each path that [`PLACED_TEST`] captures in a word of the lane script, outside
/// the comment of each line by [`shell_code`], and in the string literals of the keyops driver, with
/// what the reader takes of the path's command. It searches each word of the lane script by its text,
/// which is the word that Bash hands on, so quotes and backslashes that split a path hide no part of
/// it. In a word that holds a `$` or a backquote an expansion can hide in the text a path that the
/// word's bytes show, as in `$X'host::exit_tests::'`: there each path of the bytes that the text
/// lacks counts once as well. The reader follows no expansion, so a path that an escape in `$'...'`
/// spells is not found. Of
/// the lane script it returns no path that [`documented`] holds to a documentation case: a path
/// behind `--doc` on a line of the lane's `step` form, and the path of a literal entry of a list.
/// That function judges each line by its text, and of the rest of the script the one assignment of an
/// array in a step's command, so two limits stand: what else passes between two
/// lines through a variable, an array or a function, and a command, a list, a quote or a here-document
/// that goes on over two physical lines. The reader reads the lane script through [`read`] and ends a
/// line at a line feed.
/// In a script
/// whose every line feed has a carriage return directly ahead of it, as a checkout that converts
/// line endings writes it, that carriage return is part of the line's end, and the line's
/// readers get the line without it. There the reader parts from Bash, which keeps that carriage
/// return in the line. Glued behind a list's closing `)` or in a command's last word, it leaves
/// Bash no list and another word, where the reader takes the list and the word without it;
/// behind a backslash it is the text that the backslash takes for Bash, where the reader takes
/// the backslash as left open. The reader does not tell a script that a checkout converted from
/// one that its commit holds with CR LF at every line, and reads both so. Every other carriage
/// return is a character of its line, where it closes no quote and a `#` behind it starts no
/// comment: one inside a line, a second one ahead of the line feed, one at the script's end with
/// no line feed behind it, and each one of a script in which a line feed has none ahead of it.
///
/// A path of the lane script takes its command from one of two places, asked in this order: the
/// row of [`DECLARED`] whose declaration holds the path ([`declared`]), and the Cargo test command
/// written out on the path's line, read by [`cargo_test`], where the path is a whole word behind
/// the command's `--`. A row gives its command to an element's [`first_field`] alone, and any other
/// path of its declaration is [`Reach::Unread`], one in the form of a documentation case's entry
/// among them: the lane hands on the element's text, which is no test's name. Each name of a command
/// is judged by its own place: a whole word directly behind `--skip` is a name
/// the command leaves out, and the reader returns no path for it, nor for a name that a `--skip` of its
/// command leaves out ([`CargoTest::leaves_out`]); a whole word directly behind another option of
/// [`VALUED`] is that option's value and [`Reach::Unread`]. A string of the keyops driver
/// takes its command where it is the value of the constant [`REPLAY`], written
/// `const REPLAY_TEST: &str =` at the file's top level with a `;` behind the string, and where the
/// path is the string's whole content: the executable finds no test by a text that holds more than
/// its name. The replay's command passes `--ignored`, so the name is held to the ignored tests.
/// Every other path is [`Reach::Unread`].
///
/// A declaration counts only where Bash keeps it and its lane reads it. Each path of a list that
/// [`declared`] finds given away at its close is [`Reach::Unread`], and a list whose close it does not
/// see is one of the problems returned beside the names. No line of a list ahead of the one that
/// closes it is read as a command, whether Bash keeps the list or not: its words are elements, which
/// Bash does not run. Where the close is not seen, no later line of the script is read as a command or
/// a declaration. The script dispatches a lane by the first
/// line whose first two words are the lane's name closed with `)` and that name, as `tsan) tsan ;;`. A
/// declaration behind that line, one in a script with no such line, and an assignment with `=` behind
/// an earlier one of the same name are refused: each gives one problem,
/// and each path of it, on every line of a list, is [`Reach::Unread`]. The assignments are counted by
/// [`ASSIGNED`] in the code of each line outside the lists, so a `=` is refused also where
/// [`declared`] takes no declaration from it, and so is each assignment behind an earlier one that
/// does not add to its variable as a whole ([`adds`]): one to an element, with `=` or `+=`, and a `+=`
/// of a plain value to a list. The reader
/// sees no function and no compound command around a declaration, and no value that `unset`, `read`
/// or a name reference changes.
///
/// The positive case is held to the run that has to pass it. The step hands the elements of
/// [`FILTERS`] to that run as filters and the value of [`CONTROL`] behind `--skip`, with no `--exact`,
/// so the run holds a test whose name holds a filter's text and does not hold the skip's. A name of
/// [`POSITIVE`] that holds no element of a declaration of the filters that counts, or that holds the
/// value of such a declaration of the control, is returned as no name and is one of the problems. An
/// element with no text is no filter to the reader, and it reads no element that a declaration does
/// not count, as one behind an expansion.
///
/// A string of the driver is searched by its value, each escape and each continued line taken by
/// [`cfg_value`]. A `concat!` of literals there ([`joined`]) is a fault: each of its pieces would be
/// judged as a name of its own.
fn script_names(top: &Path) -> Result<(Vec<ScriptName>, Vec<Text>), Error> {
    let (mut names, mut problems) = (Vec::new(), Vec::new());
    let (mut filters, mut skips, mut positives) = (Vec::new(), Vec::new(), Vec::new());
    let mut listing: Option<Listing> = None;
    let mut assigned = BTreeSet::new();
    let script = read(&top.join(LANE_SCRIPT))?;
    let crlf = script
        .match_indices('\n')
        .all(|(at, _)| script[..at].ends_with('\r'));
    let lines = script.split(if crlf { "\r\n" } else { "\n" });
    let lines: Vec<LaneLine<'_>> = lines
        .map(|line| {
            let (code, kept) = shell_code(line);
            (code, kept, shell_words(code))
        })
        .collect();
    let shell: Vec<&str> = lines.iter().map(|(code, ..)| *code).collect();
    let shell = shell.join("\n");
    let dispatch = |lane: &str| {
        let arm = format!("{lane})");
        lines.iter().position(|(_, _, words)| {
            matches!(&words[..], [first, second, ..] if first.text == arm && second.text == lane)
        })
    };
    for (place, (code, kept, words)) in lines.iter().enumerate() {
        let ended = |found: &Listing| found.close.is_some_and(|close| close < place);
        let begins = listing.as_ref().is_none_or(ended);
        if begins {
            listing = declared(&lines, place);
        }
        // The line of a list's close can hold an assignment behind it, and the lines ahead of that one
        // hold elements alone.
        let mut again = BTreeSet::new();
        let closes = |found: &Listing| found.close == Some(place);
        if begins || listing.as_ref().is_some_and(closes) {
            for found in ASSIGNED.captures_iter(code) {
                let name = found.get(1).map_or("", |name| name.as_str());
                let list = DECLARED.iter().any(|row| row.0 == name && row.3);
                if !assigned.insert(name) && !adds(&found, list) {
                    again.insert(name);
                }
            }
        }
        // A list that Bash gives away is no declaration, so no lane is asked for it.
        let opened = |found: &&mut Listing| begins && (found.kept || found.close.is_none());
        if let Some(found) = listing.as_mut().filter(opened) {
            let name = found.row.0;
            let why = match dispatch(found.row.4) {
                None => Some(" and holds no line that dispatches its lane"),
                Some(line) if line < place => Some(" behind the line that dispatches its lane"),
                _ if again.contains(name) => Some(" a second time with ="),
                _ => None,
            };
            found.kept &= why.is_none();
            again.retain(|other| why.is_none() || *other != name);
            problems.extend(why.map(|why| text!(LANE_SCRIPT, " declares ", name, why)));
            if found.close.is_none() {
                let unseen = " and shows this check no close of it";
                problems.push(text!(LANE_SCRIPT, " opens the list ", name, unseen));
            }
        }
        let twice = |name| text!(LANE_SCRIPT, " declares ", name, " a second time with =");
        problems.extend(again.into_iter().map(twice));
        // Bash can take a `#` that [`shell_code`] keeps for a comment's start or for text, so a
        // command and its names are taken ahead of it alone, and only where the words behind it
        // change nothing of the command, as a `--skip` among them would. Bash runs no line of a
        // list ahead of the one that closes it.
        let ahead = words.partition_point(|word| word.range.end <= *kept);
        let open = |found: &Listing| found.close.is_none_or(|close| place < close);
        let inside = listing.as_ref().is_some_and(open);
        let command = cargo_test(code, &words[..ahead]).filter(|_| !inside);
        let command = command.filter(|command| cargo_test(code, words).as_ref() == Some(command));
        let written: Vec<_> = placed_tests(code).collect();
        for (at, word) in words.iter().enumerate() {
            let spot = (place, word.range.end);
            let listed = listing.as_ref().filter(|found| spot <= found.end);
            if let Some(found) = listed.filter(|found| found.kept) {
                let handed = &word.text[element(&found.row, word)];
                match found.row.0 {
                    FILTERS if !handed.is_empty() => filters.push(Text::from(handed)),
                    CONTROL => skips.push(Text::from(handed)),
                    _ => {}
                }
            }
            let own = || {
                let inside = |path: &&regex::Match<'_>| word.range.contains(&path.start());
                written.iter().filter(inside)
            };
            let mut paths: Vec<_> = placed_tests(&word.text).collect();
            if word.shell.contains(['$', '`']) {
                for path in own() {
                    if paths.iter().all(|read| read.as_str() != path.as_str()) {
                        paths.push(*path);
                    }
                }
            }
            for path in paths {
                let same = |case: &&regex::Match<'_>| case.as_str() == path.as_str();
                let case = own()
                    .filter(same)
                    .any(|case| documented(&shell, code, words, case));
                let named = command.as_ref().filter(|command| {
                    let whole = (command.names..ahead).contains(&at) && word.text == path.as_str();
                    let option = |before: &str| before != "--skip" && VALUED.contains(&before);
                    whole && !option(&words[at - 1].text)
                });
                let (reach, exact, ignored) = match (listed, named) {
                    (None, _) if case => continue,
                    (Some(found), _) if found.kept && first_field(&found.row, word, &path) => {
                        if found.row.0 == POSITIVE {
                            positives.push(names.len());
                        }
                        (Reach::library(found.row.1), found.row.2, found.row.5)
                    }
                    (_, Some(command))
                        if words[at - 1].text == "--skip" || command.leaves_out(path.as_str()) =>
                    {
                        continue;
                    }
                    (_, Some(command)) => (command.reach.clone(), command.exact, command.ignored),
                    _ => (Reach::Unread, false, None),
                };
                names.push(ScriptName {
                    file: LANE_SCRIPT,
                    name: Text::from(path.as_str()),
                    exact,
                    reach,
                    ignored,
                });
            }
        }
    }
    // The run of the filters holds the positive case only where a filter takes it and the skip of the
    // control leaves it in, and the step requires the case's passing line of that run.
    for at in positives.into_iter().rev() {
        let holds = |part: &Text| names[at].name.contains(part);
        let why = if skips.iter().any(holds) {
            text!(", and the skip of ", CONTROL, " leaves it out")
        } else if filters.iter().any(holds) {
            continue;
        } else {
            text!(", and no filter of ", FILTERS, " takes it")
        };
        let name = names.remove(at).name;
        let unrun = ": the step's run holds no test of that name";
        problems.push(text!(
            LANE_SCRIPT,
            " declares ",
            name,
            " as ",
            POSITIVE,
            why,
            unrun
        ));
    }
    let path = top.join(KEYOPS_DRIVER);
    let driver = rust_source(&path)?;
    let tokens = tokens_of(&path, &driver)?;
    let top_level = siblings(&tokens, None);
    if let Some(call) = joined(tokens.entries(), &driver) {
        return Err(fault(format!(
            "{}: line {}: a concat! joins literals to a text that this check does not read",
            path.display(),
            call.line()
        )));
    }
    let declaration = ["const", REPLAY, ":", "&", "str", "="];
    for entry in tokens.entries() {
        let Token::Literal {
            content: Some(content),
            ..
        } = entry.kind()
        else {
            continue;
        };
        let ahead = entry.place().checked_sub(declaration.len());
        let behind = top_level.get(entry.place() + 1);
        let replay = entry.group().is_none()
            && behind.is_some_and(|(_, next)| word(&driver, next) == ";")
            && ahead.is_some_and(|ahead| {
                top_level[ahead..entry.place()]
                    .iter()
                    .map(|(_, before)| word(&driver, before))
                    .eq(declaration)
            });
        // The marks of a byte or a C string stand ahead of its quote. A literal that has no value as a
        // string is searched as it is written.
        let value = cfg_value(word(&driver, entry).trim_start_matches(['b', 'c']));
        let value = value.unwrap_or_else(|| driver[content.clone()].to_owned());
        for found in PLACED_TEST.captures_iter(&value) {
            let whole = replay && found[1] == value;
            names.push(ScriptName {
                file: KEYOPS_DRIVER,
                name: Text::from(&found[1]),
                exact: whole,
                reach: if whole {
                    Reach::library(&[])
                } else {
                    Reach::Unread
                },
                ignored: whole.then_some(true),
            });
        }
    }
    Ok((names, problems))
}

/// `joined` returns the name of the first `concat!` among `all`, the tokens of `text`, whose arguments
/// hold a quoted literal at any depth.
fn joined<'a>(all: &'a [Entry], text: &str) -> Option<&'a Entry> {
    let quoted = |entry: &Entry| {
        matches!(
            entry.kind(),
            Token::Literal {
                content: Some(_),
                ..
            }
        )
    };
    let mut calls = all.windows(3).enumerate().filter(|(_, call)| {
        unraw(word(text, &call[0])) == "concat"
            && word(text, &call[1]) == "!"
            && matches!(call[2].kind(), Token::Group { .. })
    });
    let call = calls.find(|(at, call)| {
        let end = call[2].range().end;
        let mut inside = all[at + 3..].iter();
        inside.any(|entry| entry.range().start < end && quoted(entry))
    });
    call.map(|(_, call)| &call[0])
}

fn texts(value: Option<&Value>) -> Option<Vec<Text>> {
    let Some(Value::Array(items)) = value else {
        return None;
    };
    items
        .iter()
        .map(|item| match item {
            Value::String(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// `ordering_tests` returns the tests named by the lane entries of the orderings record, each with
/// whether its entry's `lane` is `loom`. It reads
/// `test` from each entry of a row's `twin` and `tests` from each entry of `kill`, `survives.passed`
/// and `unrun.needs`. A list, entry, `test` or `tests` of another shape gives `None`.
fn ordering_tests(record: &Value) -> Option<Vec<(bool, Text)>> {
    let Some(Value::Array(rows)) = at(record, &["rows"]) else {
        return None;
    };
    let mut tests = Vec::new();
    for row in rows {
        if !matches!(row, Value::Object(_)) {
            return None;
        }
        for (disposition, list) in [
            ("twin", None),
            ("kill", None),
            ("survives", Some("passed")),
            ("unrun", Some("needs")),
        ] {
            let entries = match (at(row, &[disposition]), list) {
                (None, _) => continue,
                (Some(Value::Array(entries)), None) => entries,
                (Some(held), Some(list)) => match at(held, &[list]) {
                    Some(Value::Array(entries)) => entries,
                    _ => return None,
                },
                (Some(_), None) => return None,
            };
            for entry in entries {
                let Value::Object(entry) = entry else {
                    return None;
                };
                let loom =
                    matches!(entry.get("lane"), Some(Value::String(lane)) if *lane == "loom");
                if disposition == "twin" {
                    match entry.get("test") {
                        Some(Value::String(test)) => tests.push((loom, test.clone())),
                        _ => return None,
                    }
                } else {
                    let named = texts(entry.get("tests"))?;
                    tests.extend(named.into_iter().map(|test| (loom, test)));
                }
            }
        }
    }
    Some(tests)
}

const STORAGE_WITNESSES: [&str; 2] = ["storage", "storage::oracle_custody_tests"];

/// `Placed` is what [`library_placed`] reads.
#[derive(Default)]
struct Placed {
    /// The names a lane, a record or a hardware profile places in the library's test target.
    named: BTreeSet<Text>,
    /// The names of `named` that a source outside Loom places: every source of `named` but the
    /// inventory's `loom` entries and the orderings record's entries of the lane `loom`. The
    /// lists that [`library_lists`] reads and the registry's rows that [`bound_rows`] reads are
    /// no source of `named`, so a test there that the Loom build alone compiles takes no refusal
    /// by this set: those two functions refuse it, each in the sources it reads.
    outside: BTreeSet<Text>,
    /// The names of [`loom_named`].
    loom: BTreeSet<Text>,
    /// The problem of each record whose shape the reading does not take, and of each name of the
    /// lane script or the keyops driver that [`place`] refuses by itself.
    shapes: Vec<Text>,
    /// The callers of the barrier scan's record, for the rule that judges them.
    callers: Vec<Text>,
}

/// `place` judges `script`, one name of the lane script or the keyops driver, by the targets that
/// its command selects, in a lane outside Loom. A name on a command of another package places
/// nothing. A name of the kernel package is placed where a selected target builds it by
/// [`Split::built`], and it is refused where none does. A command of every test target selects
/// each dedicated target that the trees name.
/// - Placed in the library's target, a name that a keeper keeps joins `outside`, where it answers
///   for its keeper, a filter that is a keeper's module whole joins it closed with `::`, and a
///   filter above the keepers or in a tree of commands joins nothing. A name that the step searches a report for
///   ([`Reach::Searched`]) is held to the library's target the same way and joins nothing: no
///   test command takes it, so it answers for no keeper.
/// - Refused on a command that selects the library's target, the name joins `outside`, and the
///   rule of its tree refuses it as a placement in that target.
/// - Refused on a command that does not select the library's target, the name is a problem of
///   `shapes` that names the targets the command selects and the ones that build the name.
///
/// A name that no command explains is a problem of `shapes` in words of its own and nothing else: it
/// joins no set that a tree's rule reads, whichever target builds it, since its line selects no
/// target.
///
/// A name of the kernel package that ends in `::` where its command takes a test's whole name is
/// a problem of `shapes` ahead of every other judgment of such a name: no test's name ends so,
/// and the trees' lists would read it by its module's prefix.
///
/// The lists name no module and no test, so `place` asks [`opened`] of each filter that a command or
/// a declaration explains and that the lists place: for the library's target where they place the
/// filter there, and for each dedicated target of the command that they name. Where none of these
/// builds a test that the filter opens, the filter is a problem of `shapes` and answers for no
/// keeper. A filter with a form below it that `opened` leaves unread keeps the lists' judgment.
///
/// A name of the kernel package whose command, a Cargo test command, the one of a row of
/// [`DECLARED`] or the replay's, runs no test of it by the
/// tests' `#[ignore]` attributes is a problem of `shapes` behind that one and ahead of every
/// placement: such a line passes and runs nothing. `ignored` holds the tests that carry the
/// attribute, the ids of the registry's `ordinary` rows. On a command that runs no ignored test
/// the name is refused where it is the whole name of one; a filter that opens ignored tests
/// alone is not read so, since no list names the other tests of its module. On a command of
/// `--ignored` the name is refused where no ignored test has that name, under `--exact`, or
/// holds it.
///
/// # Errors
///
/// The faults of [`opened`].
fn place(
    loaded: &Loaded,
    script: ScriptName,
    ignored: &BTreeSet<Text>,
    outside: &mut BTreeSet<Text>,
    shapes: &mut Vec<Text>,
) -> Result<(), Error> {
    let searched = matches!(script.reach, Reach::Searched);
    let ran = matches!(script.reach, Reach::Kernel { library: true, .. });
    let name = script.name;
    let (selected, tests, every) = match script.reach {
        Reach::Elsewhere => return Ok(()),
        Reach::Kernel {
            library,
            tests,
            every,
        } => (library, tests, every),
        Reach::Searched => (true, Vec::new(), false),
        Reach::Unread => {
            shapes.push(text!(
                script.file,
                " names ",
                name,
                " outside a Cargo test command and a declaration that this check reads"
            ));
            return Ok(());
        }
    };
    if script.exact && name.ends_with(&Text::from("::")) {
        shapes.push(text!(
            script.file,
            " names the filter ",
            name,
            " where its command takes a test's whole name"
        ));
        return Ok(());
    }
    let held = |id: &Text| *id == name || (!script.exact && id.contains(&name));
    let unrun = match script.ignored {
        Some(true) if !ignored.iter().any(held) => {
            Some(("the ignored tests alone", "no ignored test has that name"))
        }
        Some(false) if ignored.contains(&name) => {
            Some(("no ignored test", "the name is an ignored test's"))
        }
        _ => None,
    };
    if let Some((runs, stands)) = unrun {
        shapes.push(text!(
            script.file,
            " names ",
            name,
            " on a command that runs ",
            runs,
            ", and ",
            stands,
            ": the command runs no test of it"
        ));
        return Ok(());
    }
    let tree = split_of(&name);
    let held = tree.built(&name, script.exact);
    let mut asked = Vec::from_iter((selected && held.library).then_some(IN_LIBRARY));
    let runs = |target: &&&str| every || tests.iter().any(|test| test == **target);
    asked.extend(held.targets.iter().filter(runs));
    let dedicated = asked.iter().any(|target| *target != IN_LIBRARY);
    let own = |inner: &&&Split| {
        let prefixes = inner.prefixes();
        prefixes.names_tree(&name) || (name.starts_with(&prefixes.module) && !prefixes.kept(&name))
    };
    if let Some(inner) = tree.inner.iter().find(own).filter(|_| ran && !dedicated) {
        shapes.push(text!(
            "the test ",
            name,
            " of ",
            inner.module,
            " that a lane runs in the library's target by name builds in ",
            inner.target
        ));
        return Ok(());
    }
    if !searched
        && !script.exact
        && !asked.is_empty()
        && let Some(filter) = name.to_str()
        && opened(loaded, tree, filter, &asked)? == Opened::Nothing
    {
        shapes.push(text!(
            script.file,
            " names the filter ",
            name,
            ", which opens no test of ",
            asked.join(" and ")
        ));
        return Ok(());
    }
    if selected && held.library {
        if let Some(kept) = held.kept.filter(|_| !searched) {
            outside.insert(kept);
        }
    } else if selected && !dedicated {
        outside.insert(name);
    } else if !dedicated {
        let mut builders = Vec::from_iter(held.library.then_some(IN_LIBRARY));
        builders.extend(held.targets);
        let or = |listed: &[&str], none: &str| match listed {
            [] => none.to_owned(),
            _ => listed.join(" and "),
        };
        let ran: Vec<&str> = tests.iter().map(String::as_str).collect();
        shapes.push(text!(
            "the test ",
            name,
            " of ",
            held.module,
            " that a lane runs in ",
            or(&ran, "no test target"),
            " by name builds in ",
            or(&builders, LOOM_ALONE)
        ));
    }
    Ok(())
}

/// `library_placed` returns the names a lane, a record or a hardware profile places in the kernel
/// library's test target: the names of [`library_named`] and of [`loom_named`], the tests of the
/// inventory's `miri` entry with its controls and of `miri_sweep`,
/// the cases of the hardware profiles, the callers of the barrier scan's record, the tests of the
/// orderings record and the names of `storage` and of `host` that [`place`] takes from the lane
/// script and the keyops driver, less the paths of the lane script that [`documented`] holds to a
/// documentation case.
fn library_placed(loaded: &Loaded) -> Result<Placed, Error> {
    let inventory = &loaded.committed;
    let loom = loom_named(loaded);
    let mut named = loom.clone();
    let mut outside = library_named(loaded);
    let mut shapes = Vec::new();
    let mut callers = Vec::new();
    outside.extend(text_list(at(inventory, &["miri", "tests"])));
    match at(inventory, &["miri", "controls"]) {
        Some(Value::Array(controls)) => {
            if controls.is_empty() {
                shapes.push(Text::from(
                    "miri in scripts/test-inventory.json holds an empty list of controls",
                ));
            }
            for control in controls {
                if !matches!(at(control, &["diagnostic"]), Some(Value::String(_))) {
                    shapes.push(Text::from(
                        "a control of miri in scripts/test-inventory.json names a diagnostic that is no text",
                    ));
                }
                match at(control, &["test"]) {
                    Some(Value::String(test)) => {
                        outside.insert(test.clone());
                    }
                    _ => shapes.push(Text::from(
                        "a control of miri in scripts/test-inventory.json names a test that is no text",
                    )),
                }
            }
        }
        _ => shapes.push(Text::from(
            "miri in scripts/test-inventory.json holds no list of controls",
        )),
    }
    outside.extend(text_list(at(inventory, &["miri_sweep", "tests"])));
    let (cases, misshaped) = hardware_cases(loaded.top)?;
    outside.extend(cases);
    shapes.extend(misshaped);
    match texts(at(&document(&loaded.top.join(BARRIERS))?, &["callers"])) {
        Some(listed) => {
            outside.extend(listed.iter().cloned());
            callers = listed;
        }
        None => shapes.push(text!(BARRIERS, " holds no list of callers that are text")),
    }
    match ordering_tests(&document(&loaded.top.join(ORDERINGS))?) {
        Some(tests) => {
            for (of_loom, test) in tests {
                if of_loom {
                    named.insert(test);
                } else {
                    outside.insert(test);
                }
            }
        }
        None => shapes.push(text!(
            ORDERINGS,
            " holds no list of rows whose lane entries name their tests as text"
        )),
    }
    let ignored: BTreeSet<Text> = (loaded.registry.rows().iter())
        .map(|row| row.key())
        .filter(|key| key.cfg == "ordinary")
        .map(|key| key.id.clone())
        .collect();
    let (scripts, misplaced) = script_names(loaded.top)?;
    for script in scripts {
        place(loaded, script, &ignored, &mut outside, &mut shapes)?;
    }
    shapes.extend(misplaced);
    named.extend(outside.iter().cloned());
    Ok(Placed {
        named,
        outside,
        loom,
        shapes,
        callers,
    })
}

/// `LOOM_ALONE` stands in a problem in the place of the target that builds a name, where
/// [`Split::built`] gives no target of a lane outside Loom.
const LOOM_ALONE: &str = "the Loom build alone";

/// `bound_rows` reports each registry row outside `ordinary` that binds a test to `kestrike` when
/// any routing in `routings` builds the test, or when the Loom build alone compiles it by `tree`.
/// A `loom` row names its module as its target, so none binds a test to `kestrike`.
fn bound_rows(loaded: &Loaded, tree: &Split, routings: &[Routing]) -> Vec<Text> {
    let mut problems = Vec::new();
    for key in loaded.registry.rows().iter().map(|row| row.key()) {
        if key.cfg == "ordinary" || key.target != "kestrike" {
            continue;
        }
        let builder = if routings.iter().any(|routing| routing.builds(&key.id)) {
            tree.target
        } else if tree.loom_alone(&key.id, true) {
            LOOM_ALONE
        } else {
            continue;
        };
        problems.push(text!(
            "the registry's ",
            key.cfg,
            " row of ",
            key.id,
            " binds a test of ",
            builder,
            " to the library's target"
        ));
    }
    problems
}

/// `library_lists` reports each name of the library's `tests`, `modules` and ASan `tests` when any
/// routing in `routings` builds the name, or when the Loom build alone compiles by `tree` the test
/// or each test below the module: no lane of these lists runs that build. A module is reported as well
/// where the library keeps no test below it but a Loom keeper's.
fn library_lists(loaded: &Loaded, tree: &Split, routings: &[Routing]) -> Vec<Text> {
    let library = [
        (
            "the library's tests",
            &["ordinary", "kestrike", "required", "kestrike", "tests"][..],
        ),
        (
            "the library's modules",
            &["ordinary", "kestrike", "required", "kestrike", "modules"],
        ),
        (
            "the library's asan tests",
            &["asan", "required", "kestrike", "tests"],
        ),
    ];
    let ordinary = tree.ordinary();
    let mut problems = Vec::new();
    for (list, path) in library {
        let holder = if path[0] == "asan" {
            &loaded.declared
        } else {
            &loaded.committed
        };
        for name in text_list(at(holder, path)) {
            let modules = path.last() == Some(&"modules");
            let moved = if modules {
                routings.iter().any(|routing| routing.library_lacks(&name))
            } else {
                routings.iter().any(|routing| {
                    let command = routing.prefixes.commands && routing.prefixes.kept(&name);
                    routing.builds(&name) || routing.prefixes.names_tree(&name) || command
                })
            };
            let builder = if moved {
                tree.target
            } else if tree.loom_alone(&name, !modules) {
                LOOM_ALONE
            } else if modules && ordinary.library_lacks(&name) {
                tree.target
            } else {
                continue;
            };
            problems.push(text!(
                list,
                " in scripts/test-inventory.json name ",
                name,
                ", which ",
                builder,
                " builds"
            ));
        }
    }
    problems
}

/// [`Split::routing`] checks `storage` routing for every library test named by a lane, record, or
/// hardware profile. The rule also requires each library-target registry row, `storage_unit`'s
/// inventory entry and the library's entry to name only tests their own target builds, and
/// `storage_unit`'s entry to hold a test beyond the cited ones.
fn storage_unit_cited(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let inventory = &loaded.committed;
    let mut placed = library_placed(loaded)?;
    for caller in &placed.callers {
        if !keeper_test(loaded.top, caller)? {
            placed.shapes.push(text!(
                BARRIERS,
                " names the caller ",
                caller.repr(),
                ", which is no test of a module that keeps its tests in the library's target"
            ));
        }
    }
    let routing = match STORAGE.routing(loaded, &placed)? {
        Ok(routing) => routing,
        Err(problem) => return Ok(vec![problem]),
    };
    let mut problems = bound_rows(loaded, &STORAGE, std::slice::from_ref(&routing));
    let entry = [
        "ordinary",
        "kestrike",
        "required",
        "storage_unit",
        "modules",
    ];
    let modules = text_list(at(inventory, &entry));
    if modules != STORAGE_WITNESSES {
        problems.push(text!(
            "storage_unit's modules in scripts/test-inventory.json are ",
            list_repr(&modules),
            ", not ",
            list_repr(&STORAGE_WITNESSES)
        ));
    }
    for test in routing.declared.iter().filter(|test| !routing.builds(test)) {
        problems.push(text!(
            "storage_unit's tests in scripts/test-inventory.json name ",
            test,
            ", which the target does not build"
        ));
    }
    if routing
        .declared
        .iter()
        .all(|test| routing.cited.contains(test))
    {
        problems.push(Text::from(
            "storage_unit's tests in scripts/test-inventory.json hold no test beside the ones a record of the workspace job cites",
        ));
    }
    problems.extend(library_lists(
        loaded,
        &STORAGE,
        std::slice::from_ref(&routing),
    ));
    let uncited = uncited("storage_unit", std::slice::from_ref(&routing));
    let uncited: Vec<Text> = uncited.into_iter().collect();
    Ok([routing.problems, uncited, placed.shapes, problems].concat())
}

fn cell_unit_cited(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let inventory = &loaded.committed;
    let placed = library_placed(loaded)?;
    let mut problems = Vec::new();
    for tree in CELL_UNIT {
        problems.extend(tree.mount(&STORAGE, loaded)?);
    }
    let (found, routings) = routed(loaded, &CELL_UNIT, &placed)?;
    problems.extend(found);
    let [first, ..] = &routings[..] else {
        return Ok(problems);
    };
    if routings.len() != CELL_UNIT.len() {
        return Ok(problems);
    }
    problems.extend(uncited("cell_unit", &routings));
    problems.extend(entry_problems("cell_unit", first, |test| {
        routings.iter().any(|routing| routing.builds(test))
    }));
    problems.extend(twin_problems(loaded));
    let entry = ["ordinary", "kestrike", "required", "cell_unit", "modules"];
    let modules = text_list(at(inventory, &entry));
    let witnesses: Vec<&str> = CELL_UNIT.iter().map(|tree| tree.module).collect();
    if modules != witnesses {
        problems.push(text!(
            "cell_unit's modules in scripts/test-inventory.json are ",
            list_repr(&modules),
            ", not ",
            list_repr(&witnesses)
        ));
    }
    problems.extend(bound_rows(loaded, CELL_UNIT[0], &routings));
    problems.extend(library_lists(loaded, CELL_UNIT[0], &routings));
    Ok(problems)
}

/// `LAID` lists the directories below `crates/kestrike/src` whose files are laid over the tree of the start
/// commit, where the baseline executor of the device kind `io2` is built.
const LAID: [&str; 1] = ["storage/device/spdk/hardware_tests/io2"];

/// `LIBRARY_BESIDE` lists the directories below `crates/kestrike/src` beside the trees of `cell_unit` whose
/// tests build in the library's target.
const LIBRARY_BESIDE: [&str; 2] = [
    "storage/device/spdk/hardware_tests/io2_ceiling",
    "storage/device/spdk/hardware_tests/io2_journal",
];

/// [`laid_roots`] uses each directory list's paired string as the diagnostic suffix for that list.
const LAID_TREES: [(&[&str], &str); 2] = [
    (
        &LAID,
        "!, which the start tree its module is laid over does not define",
    ),
    (
        &LIBRARY_BESIDE,
        "!, a root macro of cell_unit, and its module's tests build in the library's target",
    ),
];

/// `LATER_ROOTS` names the root macros of `cell_unit` that [`laid_roots`] reports.
const LATER_ROOTS: [&str; 2] = ["cell_unit_test", "command_unit_test"];

/// `laid_roots` reports each Rust file below a directory of [`LAID`] or of [`LIBRARY_BESIDE`] that holds a
/// name of [`LATER_ROOTS`] as an identifier token. A laid file compiles over the start commit's tree with
/// the root macros that tree defines, and a file of [`LIBRARY_BESIDE`] builds its tests in the library's
/// target.
fn laid_roots(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let source = loaded.top.join("crates/kestrike/src");
    let mut files = Vec::new();
    let mut pending: Vec<(PathBuf, &str)> = LAID_TREES
        .iter()
        .flat_map(|(trees, reason)| trees.iter().map(|tree| (source.join(tree), *reason)))
        .collect();
    while let Some((directory, reason)) = pending.pop() {
        for (path, kind) in listed(&directory)? {
            if kind.is_dir() {
                pending.push((path, reason));
            } else if rust_file(&path) {
                files.push((path, reason));
            }
        }
    }
    files.sort();
    let mut problems = Vec::new();
    for (path, reason) in files {
        let text = rust_source(&path)?;
        if !LATER_ROOTS.iter().any(|name| text.contains(name)) {
            continue;
        }
        let tokens = tokens_of(&path, &text)?;
        let shown = path.strip_prefix(loaded.top).unwrap_or(&path);
        for name in LATER_ROOTS {
            let named = tokens.entries().iter().any(|entry| {
                matches!(entry.kind(), Token::Ident { .. }) && unraw(word(&text, entry)) == name
            });
            if named {
                problems.push(text!(shown.display().to_string(), " names ", name, reason));
            }
        }
    }
    Ok(problems)
}

/// The kernel package and the test target of its library, which the inventory lists under
/// the package's name.
const LIBRARY: &str = "kestrike";

/// The declaration by which a root of the kernel package brings in the attribute that hands
/// each test function to the `unit_test!` in scope. [`Keepers::kept`] looks for it in the
/// root file's own text and in no file the root includes: the lane text's case
/// `each_unit_test_of_the_kestrike_builds_in_exactly_one_target` holds the library's root
/// and the root of each harnessed target of the package's sources to that line.
const ATTRIBUTE: &str = "extern crate unit_test_attribute";

/// What [`Keepers::kept`] answers for a unit test that a root declares.
pub(crate) enum Kept {
    /// The root brings in no unit-test attribute: the test is a standard `#[test]` of the
    /// target that compiles the root, and no `unit_test!` hands it elsewhere.
    Plain,
    /// The targets whose builds keep the test, the library's by the package's name.
    In(Vec<&'static str>),
    /// Why no target is proved to keep the test: the first problem that the rules
    /// [`Keepers`] names report for the sources outside the trees or for the test's tree, or
    /// that the root stands outside `crates/kestrike/src` and brings in the attribute, where
    /// no rule of this check reads.
    Unread(Text),
}

/// `Keepers` answers which test targets of the kernel package keep a unit test that one of
/// the package's roots declares, by the lists and the source forms that the rules of this
/// check hold the package to: [`root_keeper`] for the one definition of the source root's
/// `mod.rs`, which decides for each test outside the trees, and [`outside_keepers`] for a
/// definition in any other file outside the trees, which can stand above a test of any module;
/// [`net_library`] for `net`; and for each tree of a dedicated target [`Split::forms`] and
/// [`Loaded::dropped_in`], with [`Split::mount`] for a tree of `cell_unit`. It calls them on a
/// record whose documents are empty
/// ([`Loaded::of_sources`]): each reads the crate's sources alone, and a rule that read the
/// inventory, the registry or the catalog would find nothing there and refuse nothing by it.
/// For a test of a root of the package's `src` that brings in
/// the attribute, it reads the sources outside the trees at the first such test and a tree
/// at the first such test asked below it, reads no tree while the sources outside the trees
/// have a problem, and keeps each answer; for any other root it reads the root's own text
/// alone. The first read of a
/// tree of commands also reads every source of the package once, for the macros that
/// [`module_below`] exempts.
///
/// `kept` answers by the test's name, so a file that defines a `unit_test!` and is mounted
/// at a second place is answered there by the place and not by its definition; the check
/// refuses a `path` that names the keeper's own file, in any file of `net` and in the scope
/// that declares the keeper; elsewhere the build
/// refuses it where the file's own `super::` paths do not resolve at the second place, and
/// clippy's lint `duplicate_mod`, which the `workspace` lane's step `clippy` runs with
/// warnings denied, refuses a file loaded as two modules.
#[derive(Default)]
pub(crate) struct Keepers {
    /// What one tree's read keeps for the next: the macros that [`module_below`] exempts, and
    /// what [`Loaded::wraps`] and [`Loaded::dropped`] find in the crate's sources.
    sources: (Exempt, OnceCell<bool>, OnceCell<Vec<Dropped>>),
    /// Whether each root asked brings in the unit-test attribute, read once.
    attributed: BTreeMap<PathBuf, bool>,
    /// The first problem of each tree read, by the tree's module: `net` for the tree of
    /// `net_unit`, and the empty name for the sources outside every tree.
    read: BTreeMap<&'static str, Option<Text>>,
    /// The prefixes of the `net` tests that the library's target keeps.
    net: BTreeSet<String>,
}

impl<'a> Loaded<'a> {
    /// `of_sources` is the record of the crate's sources below `top` alone, which [`Keepers`]
    /// reads through: its two inventories, its registry and its catalog are empty, and `kept`
    /// is what earlier reads of the same sources kept. The rules that [`Keepers::kept`] calls
    /// read the sources and no document; a rule that reads a document finds none in this
    /// record and refuses nothing by one.
    fn of_sources(top: &'a Path, kept: (Exempt, OnceCell<bool>, OnceCell<Vec<Dropped>>)) -> Self {
        let (exempt, wraps, dropped) = kept;
        Self {
            top,
            declared: Value::Null,
            registry: Registry::default(),
            committed: Value::Null,
            catalog: Value::Null,
            exempt,
            wraps,
            dropped,
        }
    }
}

impl Keepers {
    /// `kept` answers for the unit test `name` that the root at `root`, a path from `top`,
    /// declares.
    ///
    /// # Errors
    ///
    /// The faults of the root's read and of the source reads of the rules that [`Keepers`]
    /// names.
    pub(crate) fn kept(&mut self, top: &Path, root: &Path, name: &Text) -> Result<Kept, Error> {
        let attributed = match self.attributed.get(root) {
            Some(attributed) => *attributed,
            None => {
                let path = top.join(root);
                let text = crate::control_text::lexed(rust_source(&path)?, &path)
                    .map_err(|error| fault(error.to_string()))?;
                let found = crate::rust_text::code(&text).contains(ATTRIBUTE);
                self.attributed.insert(root.to_owned(), found);
                found
            }
        };
        if !attributed {
            return Ok(Kept::Plain);
        }
        if root.parent() != Some(Path::new(SOURCE)) {
            let outside = " brings in the unit-test attribute outside crates/kestrike/src, \
                           the one tree whose unit_test! definitions this check reads";
            return Ok(Kept::Unread(text!(root.display().to_string(), outside)));
        }
        let mut trees = (CELL_UNIT.iter().copied()).chain([&FAILOVER, &HOST, &STORAGE]);
        let tree = trees.find(|tree| name.starts_with(&tree.prefixes().module));
        let net = tree.is_none() && name.starts_with(&Text::from("net::"));
        let module = tree.map_or(if net { "net" } else { "" }, |tree| tree.module);
        for key in ["", module] {
            if !self.read.contains_key(key) {
                let loaded = Loaded::of_sources(top, take(&mut self.sources));
                let problems = match tree {
                    _ if key.is_empty() => {
                        let mut problems = root_keeper(&loaded)?;
                        problems.extend(outside_keepers(&loaded)?);
                        problems
                    }
                    Some(tree) => {
                        // No lane's names are judged here, so the rule of `forms` that
                        // reads them has none to refuse.
                        let forms = tree.forms(&loaded, &Placed::default())?;
                        let mut problems = forms.unwrap_or_else(|problem| vec![problem]);
                        let dropped = loaded.dropped_in(&tree.directory(), &problems)?;
                        problems.extend(dropped);
                        if tree.below(&STORAGE).is_some() {
                            problems.extend(tree.mount(&STORAGE, &loaded)?);
                        }
                        problems
                    }
                    None => match net_library(&loaded)? {
                        Ok(library) => {
                            self.net = library.kept;
                            library.problems
                        }
                        Err(problem) => vec![problem],
                    },
                };
                self.sources = (loaded.exempt, loaded.wraps, loaded.dropped);
                self.read.insert(key, problems.into_iter().next());
            }
            if let Some(problem) = &self.read[key] {
                return Ok(Kept::Unread(problem.clone()));
            }
        }
        let opens = |kept: &String| name.starts_with(&Text::from(kept.as_str()));
        let mut targets = Vec::new();
        match tree {
            Some(tree) => {
                let prefixes = tree.prefixes();
                if prefixes.kept(name) {
                    targets.push(LIBRARY);
                }
                if prefixes.own(name) {
                    targets.push(tree.target);
                }
            }
            None if net && !self.net.iter().any(opens) => targets.push("net_unit"),
            None => targets.push(LIBRARY),
        }
        Ok(Kept::In(targets))
    }
}

fn cell_command(id: &str) -> bool {
    CELL_UNIT
        .iter()
        .flat_map(|tree| tree.library)
        .any(|(_, prefix)| direct(id, prefix))
}

fn twin_problems(loaded: &Loaded) -> Vec<Text> {
    let commands = |target: &str| -> BTreeSet<(String, Option<String>, Cause)> {
        rows(loaded)
            .into_iter()
            .filter(|(cfg, held, id, _)| cfg == "ordinary" && held == target && cell_command(id))
            .map(|(cfg, held, id, cause)| {
                let class = row_field(loaded, &cfg, &held, &id, "class");
                (id, class.as_ref().and_then(string), Cause::of(cause))
            })
            .collect()
    };
    let (library, target) = (commands("kestrike"), commands("cell_unit"));
    let mut problems = Vec::new();
    for (id, ..) in library.difference(&target) {
        problems.push(text!(
            "the registry's ordinary row of ",
            id,
            " in kestrike has no row of its class and cause in cell_unit"
        ));
    }
    for (id, ..) in target.difference(&library) {
        problems.push(text!(
            "the registry's ordinary row of ",
            id,
            " in cell_unit has no row of its class and cause in kestrike"
        ));
    }
    problems
}

fn plant_targets(loaded: &Loaded) -> Result<Vec<Text>, Error> {
    let kept = match net_library(loaded)? {
        Ok(library) => library.kept,
        Err(problem) => return Ok(vec![problem]),
    };
    let splits: Vec<_> = (CELL_UNIT.iter().copied())
        .chain([&FAILOVER, &HOST, &STORAGE])
        .map(|split| (split.target, split.prefixes()))
        .collect();
    let builds_in = |proof: &str| -> Option<&'static str> {
        let name = Text::from(proof);
        if let Some((target, _)) = splits.iter().find(|(_, prefixes)| prefixes.builds(&name)) {
            return Some(target);
        }
        let moved =
            proof.starts_with("net::") && !kept.iter().any(|prefix| proof.starts_with(prefix));
        moved.then_some("net_unit")
    };
    let store = loaded.top.join("verification/plants");
    let mut records = Vec::new();
    let mut problems = Vec::new();
    for (directory, _) in listed(&store)? {
        let path = directory.join("plant.json");
        match fs::symlink_metadata(&path) {
            Ok(_) => records.push(path),
            Err(error)
                if error.kind() == std::io::ErrorKind::NotFound
                    || error.raw_os_error() == Some(libc::ENOTDIR) => {}
            Err(error) => problems.push(text!(
                "the plant record ",
                path.display().to_string(),
                " cannot be read: ",
                error.to_string()
            )),
        }
    }
    records.sort();
    if records.is_empty() {
        problems.push(Text::from("verification/plants holds no plant record"));
    }
    if builds_in("net::put_tests::a_put") != Some("net_unit") {
        problems.push(Text::from(
            "net::put_tests builds in another target than net_unit by crates/kestrike/src/net/mod.rs",
        ));
    }
    if builds_in("storage::hit_tests::a_hit") != Some("storage_unit")
        || builds_in("storage::publication_tests::a_publication").is_some()
    {
        problems.push(Text::from(
            "storage::hit_tests or storage::publication_tests builds in another target than its own by crates/kestrike/src/storage",
        ));
    }
    let mut net = false;
    for path in &records {
        let name = path
            .parent()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let plant = match json::parse_unique(&source(path)?) {
            Ok(plant) => plant,
            Err(json::UniqueError::Repeated(member, _)) => {
                problems.push(text!(
                    "the plant ",
                    name,
                    " holds the member ",
                    member,
                    " twice"
                ));
                continue;
            }
            Err(json::UniqueError::Syntax(error)) => {
                return Err(fault(format!("{}: {}", path.display(), error.reason())));
            }
        };
        let (Value::Object(_), Some(proof)) = (&plant, at(&plant, &["proof"]).and_then(string))
        else {
            problems.push(text!("the plant ", name, " holds no proof"));
            continue;
        };
        let target = match at(&plant, &["target"]) {
            None => None,
            Some(value) => match string(value) {
                Some(target) => Some(target),
                None => {
                    problems.push(text!("the plant ", name, " names a target that is no text"));
                    continue;
                }
            },
        };
        let builds = builds_in(&proof);
        net |= proof.starts_with("net::");
        if target.as_deref() != builds {
            problems.push(text!(
                "the plant ",
                name,
                " names another test target than the one that builds its proof ",
                proof
            ));
        }
    }
    if !net {
        problems.push(Text::from("the store holds no proof of net"));
    }
    Ok(problems)
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
