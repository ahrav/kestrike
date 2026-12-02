//! The cases hold [`source_text`], [`anchored_source`], [`check_action`], [`check_sections`] and
//! [`bound_sources`] to the results that `sources_recorded.json` records for each arrangement, over
//! scratch trees the cases build, with stand-ins for the Python command, Cargo and the lister.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::Seek;
use std::path::{Path, PathBuf};

use super::{
    Decoding, Sections, Seen, Steps, action_with, anchored, anchored_source, bound_sources,
    check_action, check_sections, read_limited, sections_with, source_text,
};
use crate::environ::{Environ, remove, set};
use crate::fixtures::tests::script;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::tracked_tree::{self, starts};
use crate::measurement_frame::{Sources, repository_path};
use crate::paths::tests::Scratch;
use crate::readiness::README;
use crate::readiness::documents_support;
use crate::readiness::documents_support::text as text_value;
use crate::text::{Text, is_line_break};

const RECORDED: &str = include_str!("sources_recorded.json");

static VALUES: std::sync::LazyLock<Object> = std::sync::LazyLock::new(|| {
    documents_support::admitted(RECORDED).unwrap_or_else(|why| panic!("{why}"))
});

/// `python` writes at `path` a stand-in for the frame's Python command. It appends `python` to `log`
/// as it starts, reads its standard input to the end, and prints `declared` and then each of
/// `declared` on a line of its own, as the frame's child prints a source's declarations, then exits 0.
pub(crate) fn python(path: &Path, log: &Path, declared: &[&str]) {
    let shown = log.to_str().expect("a scratch path is UTF-8");
    let reply: String = declared.iter().map(|line| format!("{line}\n")).collect();
    assert!(
        !format!("{shown}{reply}").contains(['\'', '\\']),
        "the stand-in's words need no escape"
    );
    script(
        path,
        &format!(
            "#!/bin/sh\necho python >> '{shown}'\n/usr/bin/cat > /dev/null\nprintf '%s' 'declared\n{reply}'\n"
        ),
    );
}

pub(crate) struct ModuleStandIns {
    pub(crate) cargo: OsString,
    pub(crate) python: OsString,
    pub(crate) log: PathBuf,
}

/// `module_stand_ins` writes the three stand-ins into `directory`, each appending its name to the log
/// there as it starts. `cargo` names `lister` as the built lister. `lister` prints a `module` row for each
/// line matching `^mod [a-z_]*;$`, `production` for the plain line and `gated` for the same line
/// prefixed with `#[cfg(test)] `, and a production `item` row for each line's head matching
/// `^pub [a-z]* [A-Za-z]*`. [`python`] creates the Python stand-in with `declared`.
pub(crate) fn module_stand_ins(directory: &Path, declared: &[&str]) -> ModuleStandIns {
    let (cargo, lister, python_path) = (
        directory.join("cargo"),
        directory.join("lister"),
        directory.join("python"),
    );
    let log = directory.join("starts.log");
    let (shown, logged) = (
        lister.to_str().expect("a scratch path is UTF-8"),
        log.to_str().expect("a scratch path is UTF-8"),
    );
    assert!(
        !format!("{shown}{logged}").contains(|c: char| {
            matches!(c, '"' | '\\' | '\'') || c.is_control() || is_line_break(u32::from(c))
        }),
        "the stand-ins' paths need no escape"
    );
    script(
        &cargo,
        &format!(
            "#!/bin/sh\necho cargo >> '{logged}'\necho '{{\"reason\":\"compiler-artifact\",\"target\":{{\"name\":\"source-anchors\"}},\"executable\":\"{shown}\"}}'\n"
        ),
    );
    script(
        &lister,
        &format!(
            "#!/bin/sh\necho lister >> '{logged}'\n/usr/bin/sed -n -e 's/^#\\[cfg(test)\\] mod \\([a-z_]*\\);$/gated\\tmodule\\tmod \\1/p' -e 's/^mod \\([a-z_]*\\);$/production\\tmodule\\tmod \\1/p' -e 's/^\\(pub [a-z]* [A-Za-z]*\\).*/production\\titem\\t\\1/p'\n"
        ),
    );
    python(&python_path, &log, declared);
    ModuleStandIns {
        cargo: cargo.into_os_string(),
        python: python_path.into_os_string(),
        log,
    }
}

/// `cleaned` builds the `Sources` of `root` under `environ` with the stand-ins' Cargo and Python, and
/// removes `PYTHONEXECUTABLE` and `__PYVENV_LAUNCHER__` from `environ`, because the frame refuses to
/// start Python where either is set.
fn cleaned(root: &Path, tools: &ModuleStandIns, mut environ: Environ) -> Sources {
    for name in ["PYTHONEXECUTABLE", "__PYVENV_LAUNCHER__"] {
        remove(&mut environ, name);
    }
    Sources::new(root.to_path_buf(), root.to_path_buf(), environ)
        .with_cargo(tools.cargo.clone())
        .with_python(tools.python.clone())
}

pub(crate) fn built(root: &Path, tools: &ModuleStandIns) -> Sources {
    cleaned(root, tools, tracked_tree::environ())
}

struct Row {
    name: &'static str,
    used: &'static str,
    case: Option<&'static str>,
    tree: &'static str,
    files: Option<&'static Object>,
    seam: Option<&'static Object>,
    args: &'static Object,
    pair: Option<&'static str>,
    result: &'static Value,
    differs: Option<&'static Value>,
    reads: Option<usize>,
}

const KEYS: [&str; 11] = [
    "name", "use", "case", "tree", "files", "seam", "args", "pair", "result", "differs", "reads",
];

fn object<'v>(value: Option<&'v Value>, what: &str) -> &'v Object {
    match value {
        Some(Value::Object(object)) => object,
        other => panic!("{what} is an object, not {other:?}"),
    }
}

fn word<'v>(value: Option<&'v Value>, what: &str) -> &'v str {
    documents_support::text_of(value).unwrap_or_else(|| panic!("{what} is a text"))
}

fn count(value: &Value) -> usize {
    match value {
        Value::Integer(count) => count.to_string().parse().expect("a count fits a usize"),
        other => panic!("a count is an integer, not {other:?}"),
    }
}

const SEAM_KEYS: [&str; 4] = ["limit", "reads", "source", "looks"];

/// `admitted_seam` panics if `seam` holds a key outside [`SEAM_KEYS`], if it holds `reads` without
/// `source`, or if `used` is other than `anchored_source`, `check_action` or `check_sections`.
fn admitted_seam(used: &str, seam: &Object) {
    assert!(
        ["anchored_source", "check_action", "check_sections"].contains(&used),
        "a seam on a row of {used}"
    );
    for (key, _) in seam.iter() {
        assert!(
            SEAM_KEYS.iter().any(|name| key == name),
            "the seam key {key:?}"
        );
    }
    assert!(
        seam.get("reads").is_none() || seam.get("source").is_some(),
        "a seam's reads name their source"
    );
}

const FRAME_REASON: &str = "a path to no file reads stale with the reason it does not resolve";
const ESCAPED_RUST: &str = "a Rust source below a folder spelled by escapes of its bytes";
const UNDECODED: &str = " does not decode as its language reads it";

/// `anchor_paths` collects the first element of each array in `args["anchors"]` whose first element
/// is text.
fn anchor_paths(args: &Object) -> Vec<&str> {
    let Some(Value::Array(anchors)) = args.get("anchors") else {
        return Vec::new();
    };
    anchors
        .iter()
        .filter_map(|anchor| match anchor {
            Value::Array(pair) => documents_support::text_of(pair.first()),
            _ => None,
        })
        .collect()
}

/// When `owner` and `kind` of `args` are text, `source_heads` returns the prefix `malformed runbook
/// index: <owner> is STALE: its <kind> source <path>` for each path of [`anchor_paths`]. Otherwise it
/// returns an empty vector.
fn source_heads(args: &Object) -> Vec<String> {
    let held = |key| documents_support::text_of(args.get(key));
    let (Some(owner), Some(kind)) = (held("owner"), held("kind")) else {
        return Vec::new();
    };
    anchor_paths(args)
        .into_iter()
        .map(|path| format!("malformed runbook index: {owner} is STALE: its {kind} source {path}"))
        .collect()
}

/// `declares` matches `sentence` against `<head> declares the encoding <name>, which this check does
/// not decode`. `<name>` must contain one or more ASCII letters, digits, hyphens, underscores or
/// periods.
fn declares(sentence: &str, head: &str) -> bool {
    sentence
        .strip_prefix(head)
        .and_then(|rest| rest.strip_prefix(" declares the encoding "))
        .and_then(|rest| rest.strip_suffix(", which this check does not decode"))
        .is_some_and(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|letter| letter.is_ascii_alphanumeric() || "-_.".contains(letter))
        })
}

/// `stated` returns true for these pairs of an override `differs` and a recorded `result`, each
/// an object of one member, where `name`, `used` and `args` are the row's:
///
/// - under `source_text`, a `codec` text beside a recorded boolean `value` or a raised
///   `UnicodeError`;
/// - under the row [`FRAME_REASON`] of `anchored_source`, two refusals equal up to their first `does
///   not resolve: `, where the recorded reason is `[Errno 2] <reason>: '<root>/<path>'`, `<reason>`
///   being the override's reason and `<path>` a path of [`anchor_paths`];
/// - under `anchored_source` in another row, a refusal that [`declares`] matches with a head of
///   [`source_heads`], beside a recorded `value`, a raised `UnicodeError`, or the refusal of that
///   head followed by [`UNDECODED`];
/// - under the row [`ESCAPED_RUST`] of `anchored_source`, a `value` beside a recorded refusal.
fn stated(name: &str, used: &str, args: &Object, differs: &Value, result: &Value) -> bool {
    let one = |outcome: &Value| {
        let Value::Object(outcome) = outcome else {
            return None;
        };
        let mut members = outcome.iter();
        match (members.next(), members.next()) {
            (Some((key, value)), None) => Some((key.to_string(), value.clone())),
            _ => None,
        }
    };
    let (Some((key, value)), Some((recorded, was))) = (one(differs), one(result)) else {
        return false;
    };
    let sentence = |value: &Value| match value {
        Value::String(sentence) => Some(sentence.to_string()),
        _ => None,
    };
    let raised = recorded == "raised" && sentence(&was).as_deref() == Some("UnicodeError");
    match (key.as_str(), recorded.as_str()) {
        ("codec", _) => {
            used == "source_text"
                && sentence(&value).is_some()
                && (raised || (recorded == "value" && matches!(was, Value::Bool(_))))
        }
        ("refused", _) if name == FRAME_REASON => {
            let parted = |value: &Value| {
                sentence(value).and_then(|sentence| {
                    sentence
                        .split_once("does not resolve: ")
                        .map(|(head, reason)| (head.to_owned(), reason.to_owned()))
                })
            };
            let (Some((head, reason)), Some((was_head, was_reason))) =
                (parted(&value), parted(&was))
            else {
                return false;
            };
            used == "anchored_source"
                && recorded == "refused"
                && head == was_head
                && anchor_paths(args)
                    .into_iter()
                    .any(|path| was_reason == format!("[Errno 2] {reason}: '<root>/{path}'"))
        }
        ("refused", _) => {
            used == "anchored_source"
                && sentence(&value).is_some_and(|sentence| {
                    source_heads(args).into_iter().any(|head| {
                        declares(&sentence, &head)
                            && match recorded.as_str() {
                                "value" => true,
                                "raised" => raised,
                                "refused" => {
                                    was == Value::String(format!("{head}{UNDECODED}").into())
                                }
                                _ => false,
                            }
                    })
                })
        }
        ("value", "refused") => name == ESCAPED_RUST && used == "anchored_source",
        _ => false,
    }
}

fn rows() -> Vec<Row> {
    let Some(Value::Array(rows)) = VALUES.get("rows") else {
        panic!("the values file holds an array rows");
    };
    let rows: Vec<Row> = rows
        .iter()
        .map(|row| {
            let row = object(Some(row), "a row");
            for (key, _) in row.iter() {
                assert!(KEYS.iter().any(|name| key == name), "the key {key:?}");
            }
            let name = word(row.get("name"), "a row's name");
            let used = word(row.get("use"), name);
            let seam = row.get("seam").map(|seam| object(Some(seam), name));
            if let Some(seam) = seam {
                admitted_seam(used, seam);
            }
            Row {
                name,
                used,
                case: row.get("case").map(|case| word(Some(case), name)),
                tree: word(row.get("tree"), name),
                files: row.get("files").map(|files| object(Some(files), name)),
                seam,
                args: object(row.get("args"), name),
                pair: row.get("pair").map(|pair| word(Some(pair), name)),
                result: row
                    .get("result")
                    .unwrap_or_else(|| panic!("{name} holds a result")),
                differs: row.get("differs"),
                reads: row.get("reads").map(count),
            }
        })
        .collect();
    let names: BTreeSet<&str> = rows.iter().map(|row| row.name).collect();
    assert_eq!(names.len(), rows.len(), "each row has a name of its own");
    rows
}

fn bytes_of(value: &Value) -> Vec<u8> {
    let Value::String(text) = value else {
        panic!("a file's bytes are a text, not {value:?}");
    };
    text.code_points()
        .map(|code| u8::try_from(code).expect("each code point of a file's text is a byte"))
        .collect()
}

/// `rooted` substitutes `root` for `<root>` in the string values of `value`. When `text.to_str()`
/// succeeds, `rooted` rewrites the first `PosixPath('<root><below>')` as `PosixPath(<repr>)`, where
/// `<repr>` is [`Text::repr`] of `root` followed by `<below>` as it stands.
fn rooted(value: &Value, root: &Path) -> Value {
    fn text_in(text: &Text, root: &Text) -> Text {
        let plain = |text: &Text| text.replace(&Text::from("<root>"), root);
        let parts = text.to_str().and_then(|text| {
            let (head, rest) = text.split_once("PosixPath('<root>")?;
            let (below, tail) = rest.split_once("')")?;
            Some((head, below, tail))
        });
        let Some((head, below, tail)) = parts else {
            return plain(text);
        };
        let mut path = root.clone();
        path.push_str(below);
        crate::text::text!(
            plain(&Text::from(head)),
            "PosixPath(",
            path.repr(),
            ")",
            plain(&Text::from(tail))
        )
    }
    fn rooted_in(value: &Value, root: &Text) -> Value {
        match value {
            Value::String(text) => Value::String(text_in(text, root)),
            Value::Array(items) => {
                Value::Array(items.iter().map(|item| rooted_in(item, root)).collect())
            }
            Value::Object(members) => {
                let mut held = Object::new();
                for (key, member) in members.iter() {
                    held.insert(key.clone(), rooted_in(member, root));
                }
                Value::Object(held)
            }
            other => other.clone(),
        }
    }
    rooted_in(value, &Text::from_os(root.as_os_str()))
}

struct Planted {
    scratch: Scratch,
    root: PathBuf,
    tools: ModuleStandIns,
}

/// `planted` writes the files of the row's tree, with the row's overrides, under a fresh scratch
/// directory, tracks them with git, and writes the stand-ins beside the tree.
fn planted(row: &Row) -> Planted {
    let trees = object(VALUES.get("trees"), "the trees");
    let tree = object(trees.get(row.tree), row.tree);
    let mut files: BTreeMap<Text, &Value> = object(tree.get("files"), row.tree)
        .iter()
        .map(|(path, content)| (path.clone(), content))
        .collect();
    for (path, content) in row.files.into_iter().flat_map(Object::iter) {
        match content {
            Value::Null => files.remove(path),
            content => files.insert(path.clone(), content),
        };
    }
    let scratch = Scratch::new("sources");
    let root = scratch.0.join("tree");
    for (path, content) in files {
        let path = root.join(path.to_os().expect("a tree's path has an encoding"));
        fs::create_dir_all(path.parent().expect("a file has a directory"))
            .expect("the file's directory is made");
        match documents_support::text_of(Some(content)).and_then(|text| text.strip_prefix("<link:"))
        {
            Some(target) => std::os::unix::fs::symlink(target.trim_end_matches('>'), &path)
                .expect("the link is made"),
            None => fs::write(&path, bytes_of(content)).expect("the file is written"),
        }
    }
    tracked_tree::tracked_tree(&root);
    let Some(Value::Array(declared)) = tree.get("declared") else {
        panic!("the tree {} declares a list", row.tree);
    };
    let declared: Vec<&str> = declared
        .iter()
        .map(|line| word(Some(line), row.tree))
        .collect();
    let tools = module_stand_ins(&scratch.0, &declared);
    Planted {
        scratch,
        root,
        tools,
    }
}

fn number(number: usize) -> Value {
    Value::Integer(Integer::from(number))
}

fn sections_value(found: &Sections) -> Value {
    let mut members = Object::new();
    for (path, (digest, held, declared)) in found {
        let declared = declared
            .iter()
            .map(|(anchor, first, last, symbol)| {
                Value::Array(vec![
                    Value::String(anchor.clone()),
                    number(*first),
                    number(*last),
                    Value::String(symbol.clone()),
                ])
            })
            .collect();
        members.insert(
            path.clone(),
            Value::Array(vec![
                Value::String(digest.clone()),
                Value::Array(held.iter().copied().map(number).collect()),
                Value::Array(declared),
            ]),
        );
    }
    Value::Object(members)
}

fn bound_value(bound: Vec<super::Source>) -> Value {
    Value::Array(
        bound
            .into_iter()
            .map(|(path, pairs, digest)| {
                let pairs = pairs
                    .into_iter()
                    .map(|(anchor, symbol)| {
                        Value::Array(vec![Value::String(anchor), Value::String(symbol)])
                    })
                    .collect();
                Value::Array(vec![
                    Value::String(path),
                    Value::Array(pairs),
                    Value::String(digest),
                ])
            })
            .collect(),
    )
}

fn readme_of(value: Option<&Value>) -> Option<&str> {
    match value {
        Some(Value::Null) => None,
        other => Some(documents_support::text_of(other).expect("a README is a text or null")),
    }
}

fn member<'a>(args: &'a Object, key: &str) -> &'a Value {
    args.get(key)
        .unwrap_or_else(|| panic!("the arguments hold {key}"))
}

fn items<'a>(args: &'a Object, key: &str) -> &'a [Value] {
    match member(args, key) {
        Value::Array(items) => items,
        other => panic!("{key} is a list, not {other:?}"),
    }
}

/// `Seam` replaces the limit, the read of the seam's source and the path's first look, as the row's
/// `seam` names them, and counts the reads of that source.
struct Seam {
    limit: u64,
    versions: Vec<Vec<u8>>,
    source: Option<PathBuf>,
    looks: Option<&'static str>,
    reads: Cell<usize>,
    looked: Cell<usize>,
    first: std::cell::RefCell<Option<PathBuf>>,
    root: PathBuf,
}

impl Seam {
    fn new(seam: Option<&'static Object>, root: &Path) -> Self {
        let held = |key| seam.and_then(|seam| seam.get(key));
        Self {
            limit: held("limit").map_or(super::INPUT_LIMIT, |limit| {
                u64::try_from(count(limit)).expect("a limit fits a u64")
            }),
            versions: match held("reads") {
                Some(Value::Array(versions)) => versions.iter().map(bytes_of).collect(),
                None => Vec::new(),
                Some(other) => panic!("a seam's reads are a list, not {other:?}"),
            },
            source: held("source").map(|source| root.join(word(Some(source), "a source"))),
            looks: held("looks").map(|looks| word(Some(looks), "a look")),
            reads: Cell::new(0),
            looked: Cell::new(0),
            first: std::cell::RefCell::new(None),
            root: root.to_path_buf(),
        }
    }

    fn lend<R>(&self, call: impl FnOnce(&Steps<'_>) -> R) -> R {
        let read = |file, at: &Path, what: &Text, limit| self.read(file, at, what, limit);
        let locate = |root: &Path, path: &Text| self.locate(root, path);
        call(&Steps {
            limit: self.limit,
            read: &read,
            locate: &locate,
        })
    }

    fn read(&self, file: fs::File, at: &Path, what: &Text, limit: u64) -> Result<Vec<u8>, Refusal> {
        let data = read_limited(file, at, what, limit)?;
        if let (Some(other), Some(first)) = (self.looks, self.first.borrow().as_deref())
            && first == at
            && !first.ends_with(other)
        {
            fs::remove_file(first).expect("the first look's file is removed");
            std::os::unix::fs::symlink(self.root.join(other), first).expect("the link is made");
        }
        if self.source.as_deref() != Some(at) {
            return Ok(data);
        }
        self.reads.set(self.reads.get() + 1);
        Ok(self
            .versions
            .get(self.reads.get() - 1)
            .cloned()
            .unwrap_or(data))
    }

    fn locate(&self, root: &Path, path: &Text) -> Result<PathBuf, Text> {
        self.looked.set(self.looked.get() + 1);
        match (self.looks, self.looked.get()) {
            (Some("missed"), 1) => Err(crate::text::text!("path ", path, " does not resolve")),
            (Some("missing"), 1) => Ok(root.join(path.to_os().expect("a path has an encoding"))),
            (Some(_), 1) => {
                let found = repository_path(root, path);
                *self.first.borrow_mut() = found.as_ref().ok().cloned();
                found
            }
            _ => repository_path(root, path),
        }
    }
}

/// `evaluated` calls the row's function over the tree at `root` and returns its value as the values
/// file writes it, with the count of reads of the seam's source. For `anchored_source`,
/// `check_action` and `check_sections`, a row with a seam calls the private form under the seam's
/// steps.
fn evaluated(row: &Row, root: &Path, sources: &mut Sources) -> (Result<Value, Refusal>, usize) {
    let seam = Seam::new(row.seam, root);
    let Value::Object(args) = rooted(&Value::Object(row.args.clone()), root) else {
        unreachable!("a rooted object is an object");
    };
    let mut seen = Seen::default();
    let result = seam.lend(|steps| match row.used {
        "anchored_source" => {
            let owner = Text::from(word(Some(member(row.args, "owner")), row.name));
            let kind = word(Some(member(row.args, "kind")), row.name);
            items(&args, "anchors")
                .iter()
                .map(|pair| {
                    let Value::Array(pair) = pair else {
                        panic!("an anchor is a pair");
                    };
                    let [path, symbol] = pair.as_slice() else {
                        panic!("an anchor is a pair, not {pair:?}");
                    };
                    let data = if row.seam.is_some() {
                        anchored(&owner, kind, path, symbol, &mut seen, sources, steps)
                    } else {
                        anchored_source(&owner, kind, path, symbol, &mut seen, sources)
                    }?;
                    Ok(Value::String(Text::from(crate::python::hexdigest(&data))))
                })
                .collect::<Result<Vec<_>, Refusal>>()
                .map(Value::Array)
        }
        "check_action" => {
            let name = Text::from(word(Some(member(row.args, "name")), row.name));
            let verified = match member(&args, "verified") {
                Value::Bool(verified) => *verified,
                other => panic!("{}: verified is a boolean, not {other:?}", row.name),
            };
            items(&args, "actions")
                .iter()
                .map(|action| {
                    let action = object(Some(action), "an action");
                    let found = if row.seam.is_some() {
                        action_with(&name, action, verified, &mut seen, sources, steps)
                    } else {
                        check_action(&name, action, verified, &mut seen, sources)
                    }?;
                    Ok(found.map_or(Value::Null, Value::String))
                })
                .collect::<Result<Vec<_>, Refusal>>()
                .map(Value::Array)
        }
        "check_sections" => {
            let (sections, readme) = (member(&args, "sections"), readme_of(args.get("readme")));
            if row.seam.is_some() {
                sections_with(sections, readme, &mut seen, sources, steps)
            } else {
                check_sections(sections, readme, &mut seen, sources)
            }
            .map(|found| sections_value(&found))
        }
        "bound_sources" => {
            let readme = readme_of(args.get("readme"));
            let found_readme = args
                .get("found_readme")
                .map_or(readme, |found| readme_of(Some(found)));
            check_sections(member(&args, "sections"), found_readme, &mut seen, sources).map(
                |found| {
                    let cited: BTreeSet<String> = items(&args, "cited")
                        .iter()
                        .map(|anchor| word(Some(anchor), "a cited anchor").to_owned())
                        .collect();
                    bound_value(bound_sources(&cited, readme, &found))
                },
            )
        }
        other => panic!("no tree row uses {other}"),
    });
    (result, seam.reads.get())
}

fn decoding(row: &Row) -> Value {
    let path = Text::from(word(Some(member(row.args, "path")), row.name));
    match source_text(&path, &bytes_of(member(row.args, "data"))) {
        Decoding::Decodes => Value::Bool(true),
        Decoding::Undecodable => Value::Bool(false),
        Decoding::Codec(name) => Value::String(name),
    }
}

/// `expected` is the outcome the row's function owes: the row's stated difference where it holds one,
/// and the row's recorded `result` otherwise, with `<root>` read as `root`.
fn expected(row: &Row, root: &Path) -> (&'static str, Value) {
    let Value::Object(outcome) = rooted(row.differs.unwrap_or(row.result), root) else {
        panic!("{}: an outcome is an object", row.name);
    };
    let mut members = outcome.into_members();
    let (Some((key, value)), None) = (members.next(), members.next()) else {
        panic!("{}: an outcome holds one member", row.name);
    };
    let key = match key.to_str() {
        Some("value") => "value",
        Some("refused") => "refused",
        Some("raised") => "raised",
        Some("codec") => "codec",
        other => panic!("{}: the outcome {other:?}", row.name),
    };
    (key, value)
}

fn holds(row: &Row, root: &Path, got: &Result<Value, Refusal>) {
    let (key, value) = expected(row, root);
    match (key, got) {
        ("value", Ok(got)) => assert!(
            crate::python::equal(got, &value),
            "{}: {got:?} against {value:?}",
            row.name
        ),
        ("refused", Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Refused, "{}", row.name);
            assert_eq!(
                &Value::String(refusal.sentence().clone()),
                &value,
                "{}",
                row.name
            );
        }
        ("raised", Err(refusal)) => {
            assert_eq!(refusal.kind(), Kind::Fault, "{}: {refusal:?}", row.name)
        }
        (key, got) => panic!("{}: {got:?} where the outcome is {key} {value:?}", row.name),
    }
}

fn checked(rows: &[&Row]) {
    let mut trees: BTreeMap<String, Planted> = BTreeMap::new();
    for row in rows {
        if row.used == "source_text" {
            let (key, value) = expected(row, Path::new("/"));
            let key = if key == "codec" { "value" } else { key };
            assert_eq!(key, "value", "{}", row.name);
            assert_eq!(decoding(row), value, "{}", row.name);
            continue;
        }
        let planted = trees
            .entry(match row.seam.and_then(|seam| seam.get("looks")) {
                Some(_) => row.name.to_owned(),
                None => format!("{} {:?}", row.tree, row.files),
            })
            .or_insert_with(|| planted(row));
        let mut sources = built(&planted.root, &planted.tools);
        let (got, reads) = evaluated(row, &planted.root, &mut sources);
        holds(row, &planted.root, &got);
        assert_eq!(row.reads.unwrap_or(reads), reads, "{}", row.name);
    }
}

fn named<'r>(rows: &'r [Row], name: &str) -> &'r Row {
    rows.iter()
        .find(|row| row.name == name)
        .unwrap_or_else(|| panic!("the values file holds the row {name}"))
}

fn case_rows(case: &str, count: usize) {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.case == Some(case)).collect();
    assert_eq!(held.len(), count, "{case}");
    checked(&held);
}

/// The control uses separate logs to identify which Python executable `Sources` starts.
#[test]
fn the_stand_ins_start_where_the_sources_name_the_commands() {
    let rows = rows();
    let row = named(
        &rows,
        "a production source gives the bytes its anchor resolves in",
    );
    let planted = planted(row);
    let mut sources = built(&planted.root, &planted.tools);
    assert_eq!(sources.python(), planted.tools.python.as_os_str());
    assert_eq!(sources.cargo(), planted.tools.cargo.as_os_str());
    let owner = Text::from("runbook demo");
    let mut seen = Seen::default();
    let python_anchor = (text_value("scripts/tool.py"), text_value("def check"));
    let rust_anchor = (
        text_value("crates/x/src/store.rs"),
        text_value("pub fn text"),
    );
    for (path, symbol) in [&python_anchor, &rust_anchor] {
        anchored_source(&owner, "action", path, symbol, &mut seen, &mut sources)
            .expect("the anchor resolves");
    }
    let logged = starts(&planted.tools.log);
    assert_eq!(logged.first().map(String::as_str), Some("python"));
    assert_eq!(logged.iter().filter(|start| *start == "python").count(), 1);
    assert!(logged.iter().any(|start| start == "cargo"), "{logged:?}");
    assert!(logged.iter().any(|start| start == "lister"), "{logged:?}");
    assert!(
        logged
            .iter()
            .all(|start| ["python", "cargo", "lister"].contains(&start.as_str())),
        "{logged:?}"
    );
    let other = planted.scratch.0.join("other");
    fs::create_dir(&other).expect("the other stand-in's directory is made");
    let other_log = other.join("starts.log");
    python(&other.join("python"), &other_log, &["def check"]);
    let mut elsewhere =
        built(&planted.root, &planted.tools).with_python(other.join("python").into_os_string());
    let (path, symbol) = &python_anchor;
    anchored_source(
        &owner,
        "action",
        path,
        symbol,
        &mut Seen::default(),
        &mut elsewhere,
    )
    .expect("the anchor resolves under the other stand-in");
    assert_eq!(starts(&other_log), ["python"]);
    assert_eq!(starts(&planted.tools.log), logged);
}

#[test]
fn each_row_gives_the_script_s_recorded_result_or_its_stated_difference() {
    let rows = rows();
    assert_eq!(rows.len(), 244);
    assert_eq!(rows.iter().filter(|row| row.differs.is_some()).count(), 28);
    for row in &rows {
        if let Some(differs) = row.differs {
            assert!(
                stated(row.name, row.used, row.args, differs, row.result),
                "{}",
                row.name
            );
        }
    }
    checked(&rows.iter().collect::<Vec<_>>());
}

fn same(left: Option<&Value>, right: Option<&Value>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => crate::python::equal(left, right),
        (left, right) => left.is_none() && right.is_none(),
    }
}

fn wrapped(object: Option<&Object>) -> Option<Value> {
    object.map(|object| Value::Object(object.clone()))
}

#[test]
fn each_pair_differs_from_its_row_in_one_input_and_in_its_outcome() {
    let rows = rows();
    let mut paired = 0;
    for row in &rows {
        let Some(pair) = row.pair else { continue };
        let control = named(&rows, pair);
        assert_eq!(row.used, control.used, "{}", row.name);
        let keys: BTreeSet<&Text> = row
            .args
            .iter()
            .chain(control.args.iter())
            .map(|(key, _)| key)
            .collect();
        let arguments = keys
            .into_iter()
            .filter(|key| !same(row.args.get_text(key), control.args.get_text(key)))
            .count();
        let settings = [
            (row.tree != control.tree),
            !same(wrapped(row.files).as_ref(), wrapped(control.files).as_ref()),
            !same(wrapped(row.seam).as_ref(), wrapped(control.seam).as_ref()),
        ];
        let differing = arguments + settings.into_iter().filter(|differs| *differs).count();
        assert_eq!(differing, 1, "{} against {pair}", row.name);
        let (key, value) = expected(row, Path::new("/"));
        let (other_key, other_value) = expected(control, Path::new("/"));
        assert!(
            key != other_key || !crate::python::equal(&value, &other_value),
            "{} gives the outcome of {pair}",
            row.name
        );
        paired += 1;
    }
    assert_eq!(paired, 146);
}

const SITES: [(&str, &str); 16] = [
    (
        "is not its source's repository-relative path",
        "another spelling of the path is refused",
    ),
    (
        "is no file in its own spelling",
        "an entry the walk finds absent is no file",
    ),
    (
        "does not resolve as production code",
        "an unresolved symbol reads stale with the anchor named",
    ),
    (
        "does not decode as its language reads it",
        "a Python source that is no UTF-8 does not decode",
    ),
    (
        "sha256 is neither null nor a SHA-256",
        "a digest that is no SHA-256 is refused",
    ),
    (
        "is verified without the sha256",
        "a verified action without a digest is refused",
    ),
    (
        "the sections are no list of",
        "a list that is no list is refused",
    ),
    (
        "repeats in the sections list",
        "a section listed twice is refused",
    ),
    (
        "which is absent",
        "a list beside an absent README is refused",
    ),
    (
        "does not hold",
        "a listed section the README does not hold is refused",
    ),
    (
        "cannot place in a build",
        "a Rust source the module tree does not place is refused",
    ),
    (
        "which git does not track",
        "a link to an untracked source is refused",
    ),
    (
        "does not read in full",
        "a citing line outside plain text is refused",
    ),
    (
        "names more than one production source",
        "a tail two production sources share is refused",
    ),
    (
        "which cites no such source",
        "a listed source its section does not cite is refused",
    ),
    (
        "anchors for no section that holds the line",
        "a list of the first section leaves the store citation unanchored",
    ),
];

fn sentence(row: &Row) -> Option<String> {
    match expected(row, Path::new("/")) {
        ("refused", Value::String(sentence)) => Some(sentence.to_string()),
        _ => None,
    }
}

#[test]
fn each_rule_fires_alone_in_a_row_beside_its_control() {
    let rows = rows();
    let mut held = Vec::new();
    for (words, name) in SITES {
        let row = named(&rows, name);
        let fired = sentence(row).unwrap_or_else(|| panic!("{name} is refused"));
        for (other, _) in SITES {
            assert_eq!(fired.contains(other), other == words, "{name}: {other}");
        }
        let control = named(
            &rows,
            row.pair.unwrap_or_else(|| panic!("{name} has a control")),
        );
        assert!(
            sentence(control).is_none_or(|sentence| !sentence.contains(words)),
            "{name}"
        );
        held.push(row);
        held.push(control);
    }
    checked(&held);
}

#[test]
fn a_source_a_readme_section_cites_is_anchored_in_the_sections_list_and_bound_by_a_linking_entry() {
    let rows = rows();
    let listed = named(
        &rows,
        "a list that anchors each cited source under its section",
    );
    let readme = readme_of(listed.args.get("readme")).expect("the case's README is a text");
    assert!(super::sectioned(readme));
    case_rows(
        "a_source_a_readme_section_cites_is_anchored_in_the_sections_list_and_bound_by_a_linking_entry",
        29,
    );
}

#[test]
fn an_action_source_changed_after_its_digest_reads_stale() {
    case_rows("an_action_source_changed_after_its_digest_reads_stale", 3);
}

#[test]
fn an_action_source_decodes_as_its_language_reads_it() {
    case_rows("an_action_source_decodes_as_its_language_reads_it", 7);
}

#[test]
fn an_action_source_over_the_input_limit_is_refused_before_its_read() {
    case_rows(
        "an_action_source_over_the_input_limit_is_refused_before_its_read",
        2,
    );
}

/// The public `anchored_source`, `check_action` and `check_sections` read a source of exactly
/// `INPUT_LIMIT` bytes and refuse one of `INPUT_LIMIT + 1` bytes. Each call uses a fresh `Seen` to
/// test the default limit independently.
#[test]
fn the_public_anchor_holds_a_source_to_the_input_limit() {
    let planted = base_planted();
    let (path, symbol) = (
        text_value("crates/x/src/store.rs"),
        text_value("pub fn text"),
    );
    let head = b"pub fn text() {}\n";
    let limit = usize::try_from(super::INPUT_LIMIT).expect("the limit fits a usize");
    let owner = Text::from("runbook demo");
    let file = planted.root.join("crates/x/src/store.rs");
    let action = object_of(&[
        ("path", path.clone()),
        ("symbol", symbol.clone()),
        ("sha256", Value::Null),
    ]);
    let listed = Value::Array(vec![Value::Object(object_of(&[
        ("anchor", text_value("")),
        (
            "sources",
            Value::Array(vec![Value::Object(object_of(&[
                ("path", path.clone()),
                ("symbol", symbol.clone()),
            ]))]),
        ),
    ]))]);
    let readme = "See `crates/x/src/store.rs`.\n";
    let section = format!("{README} section ''");
    for size in [limit, limit + 1] {
        let mut data = head.to_vec();
        data.resize(size, b'\n');
        fs::write(&file, &data).expect("the source is written");
        let sources = || built(&planted.root, &planted.tools);
        let anchor = anchored_source(
            &owner,
            "action",
            &path,
            &symbol,
            &mut Seen::default(),
            &mut sources(),
        );
        let checked = check_action(
            &Text::from("demo"),
            &action,
            false,
            &mut Seen::default(),
            &mut sources(),
        );
        let found = check_sections(&listed, Some(readme), &mut Seen::default(), &mut sources());
        if size == limit {
            assert_eq!(anchor.expect("a source at the limit is read").len(), limit);
            assert_eq!(checked.expect("the action reads the source"), None);
            let found = found.expect("the section reads the source");
            assert_eq!(
                found[&Text::from("crates/x/src/store.rs")].0,
                Text::from(crate::python::hexdigest(&data).as_str())
            );
        } else {
            for (got, what) in [
                (anchor.map(|_| ()), "runbook demo action source"),
                (checked.map(|_| ()), "runbook demo action source"),
                (found.map(|_| ()), &format!("{section} source source")),
            ] {
                let refusal = got.expect_err("a source over the limit is refused");
                assert_eq!(refusal.kind(), Kind::Refused);
                assert_eq!(
                    refusal.sentence().to_string(),
                    format!(
                        "{what} PosixPath({}) exceeds {limit} bytes",
                        Text::from_os(file.as_os_str()).repr()
                    )
                );
            }
        }
    }
}

#[test]
fn an_action_names_its_source_by_its_repository_relative_path() {
    case_rows(
        "an_action_names_its_source_by_its_repository_relative_path",
        3,
    );
}

#[test]
fn the_anchor_and_the_digest_judge_the_one_read_of_the_action_source() {
    case_rows(
        "the_anchor_and_the_digest_judge_the_one_read_of_the_action_source",
        3,
    );
}

#[test]
fn an_action_source_the_first_look_missed_is_never_read_for_its_anchor() {
    case_rows(
        "an_action_source_the_first_look_missed_is_never_read_for_its_anchor",
        3,
    );
    let rows = rows();
    let row = named(&rows, "a source is judged at the place of the first look");
    let planted = planted(row);
    let (got, _) = evaluated(
        row,
        &planted.root,
        &mut built(&planted.root, &planted.tools),
    );
    holds(row, &planted.root, &got);
    let moved = fs::symlink_metadata(planted.root.join("scripts/test-tool.py"))
        .expect("the moved path stands");
    assert!(moved.file_type().is_symlink());
}

#[test]
fn an_unresolved_action_anchor_reads_stale_with_the_anchor_named() {
    case_rows(
        "an_unresolved_action_anchor_reads_stale_with_the_anchor_named",
        1,
    );
}

#[test]
fn an_action_anchor_in_test_code_reads_stale() {
    case_rows("an_action_anchor_in_test_code_reads_stale", 1);
}

/// The anchor held twice starts the Python stand-in once; its control, a second symbol of the same
/// source, starts it twice. Both read the source once. With a fresh `Seen` for each call, the held
/// anchor triggers one source read per call.
#[test]
fn an_anchor_held_twice_is_read_once_and_resolved_once() {
    let rows = rows();
    for (name, resolves) in [
        ("an anchor held twice gives one read and one resolve", 1),
        ("two anchors of one source judge one read", 2),
    ] {
        let row = named(&rows, name);
        let planted = planted(row);
        let mut sources = built(&planted.root, &planted.tools);
        let (got, reads) = evaluated(row, &planted.root, &mut sources);
        holds(row, &planted.root, &got);
        assert_eq!((row.reads, reads), (Some(1), 1), "{name}");
        assert_eq!(
            starts(&planted.tools.log),
            vec!["python"; resolves],
            "{name}"
        );
    }
    let row = named(&rows, "an anchor held twice gives one read and one resolve");
    let planted = planted(row);
    let mut sources = built(&planted.root, &planted.tools);
    let seam = Seam::new(row.seam, &planted.root);
    let (owner, path, symbol) = (
        Text::from("runbook demo"),
        text_value("scripts/tool.py"),
        text_value("def check"),
    );
    seam.lend(|steps| {
        for _ in 0..2 {
            let mut seen = Seen::default();
            anchored(
                &owner,
                "action",
                &path,
                &symbol,
                &mut seen,
                &mut sources,
                steps,
            )
            .expect("the anchor resolves");
        }
    });
    assert_eq!(seam.reads.get(), 2);
    assert_eq!(starts(&planted.tools.log), ["python", "python"]);
}

#[test]
fn the_recorded_readme_is_checked_with_an_empty_list_and_the_committed_list() {
    let rows = rows();
    let held: Vec<&Row> = rows.iter().filter(|row| row.tree == "documented").collect();
    assert_eq!(held.len(), 2);
    for row in &held {
        assert_eq!(
            readme_of(row.args.get("readme")),
            Some(documents_support::document(README)),
            "{}",
            row.name
        );
    }
    checked(&held);
}

#[test]
fn each_recorded_fault_passes_on_beside_its_control() {
    let rows = rows();
    let mut held = Vec::new();
    for row in &rows {
        if row.differs.is_none() && expected(row, Path::new("/")).0 == "raised" {
            held.push(row);
            held.push(named(&rows, row.pair.expect("a fault's row has a control")));
        }
    }
    assert_eq!(held.len(), 8);
    checked(&held);
    for key in ["path", "symbol", "sha256"] {
        let row = named(&rows, &format!("an action without its {key} is a fault"));
        let planted = planted(row);
        let (got, _) = evaluated(
            row,
            &planted.root,
            &mut built(&planted.root, &planted.tools),
        );
        let refusal = got.expect_err("an action without a member is a fault");
        assert_eq!(
            refusal.sentence().to_string(),
            format!("the action of runbook demo holds no {key}")
        );
    }
    let row = named(&rows, "a fault of the citations' decoding passes on");
    let planted = planted(row);
    let (got, _) = evaluated(
        row,
        &planted.root,
        &mut built(&planted.root, &planted.tools),
    );
    let readme = readme_of(row.args.get("readme")).expect("the row's README is a text");
    let anchored = [
        Text::from("crates/kestrike/src/storage/store/dynamo.rs"),
        Text::from("scripts/hit-gate.py"),
    ];
    let direct = super::source_citations(
        readme,
        &anchored,
        "docs/runbooks/failover",
        &mut built(&planted.root, &planted.tools),
    )
    .expect_err("the decoding faults");
    let refusal = got.expect_err("the decoding's fault passes on");
    assert_eq!(
        (refusal.kind(), refusal.sentence()),
        (direct.kind(), direct.sentence())
    );
}

fn base_planted() -> Planted {
    planted(named(
        &rows(),
        "a production source gives the bytes its anchor resolves in",
    ))
}

#[test]
fn a_fault_of_the_read_passes_on_unchanged() {
    let planted = base_planted();
    let (path, symbol) = (text_value("scripts/tool.py"), text_value("def check"));
    let owner = Text::from("runbook demo");
    let faulted = |_: fs::File, _: &Path, _: &Text, _: u64| -> Result<Vec<u8>, Refusal> {
        Err(Refusal::fault(Text::from("the read fails")))
    };
    for (read, outcome) in [
        (
            &faulted as super::Read<'_>,
            Err((Kind::Fault, "the read fails".to_owned())),
        ),
        (&read_limited, Ok(())),
    ] {
        let steps = Steps {
            limit: super::INPUT_LIMIT,
            read,
            locate: &repository_path,
        };
        let mut sources = built(&planted.root, &planted.tools);
        let got = anchored(
            &owner,
            "action",
            &path,
            &symbol,
            &mut Seen::default(),
            &mut sources,
            &steps,
        );
        let got = got
            .map(|_| ())
            .map_err(|refusal| (refusal.kind(), refusal.sentence().to_string()));
        assert_eq!(got, outcome);
    }
}

#[test]
fn a_fault_of_resolve_passes_on_unchanged() {
    let planted = base_planted();
    let (path, symbol) = (text_value("scripts/tool.py"), text_value("def check"));
    let owner = Text::from("runbook demo");
    let absent = planted.scratch.0.join("absent");
    let mut missing = built(&planted.root, &planted.tools).with_python(absent.into_os_string());
    let refusal = anchored_source(
        &owner,
        "action",
        &path,
        &symbol,
        &mut Seen::default(),
        &mut missing,
    )
    .expect_err("an absent Python command is a fault");
    assert_eq!(refusal.kind(), Kind::Fault, "{refusal:?}");
    let mut anchor = Object::new();
    anchor.insert("path", path.clone());
    anchor.insert("symbol", symbol.clone());
    let data = fs::read(planted.root.join("scripts/tool.py")).expect("the source reads");
    let target = planted.root.join("scripts/tool.py");
    let direct = crate::measurement_frame::resolve(
        &mut built(&planted.root, &planted.tools)
            .with_python(planted.scratch.0.join("absent").into_os_string()),
        &Value::Object(anchor),
        true,
        Some(&data),
        Some(&target),
    )
    .expect_err("resolve faults");
    assert_eq!(refusal.sentence(), direct.sentence());
    let mut present = built(&planted.root, &planted.tools);
    anchored_source(
        &owner,
        "action",
        &path,
        &symbol,
        &mut Seen::default(),
        &mut present,
    )
    .expect("the stand-in resolves the anchor");
}

#[test]
fn the_listing_s_refusal_passes_on_as_its_owner_words_it() {
    let rows = rows();
    let row = named(
        &rows,
        "a list that anchors each cited source under its section",
    );
    let tracked = planted(row);
    let untracked = Scratch::new("sources-untracked");
    let root = untracked.0.join("tree");
    fs::create_dir(&root).expect("the untracked tree is made");
    for path in [
        "scripts/hit-gate.py",
        "crates/kestrike/src/storage/store/dynamo.rs",
    ] {
        let from = tracked.root.join(path);
        let to = root.join(path);
        fs::create_dir_all(to.parent().expect("a file has a directory"))
            .expect("the directory is made");
        fs::copy(&from, &to).expect("the source is copied");
    }
    let tools = module_stand_ins(&untracked.0, &["def read_open"]);
    let readme = readme_of(row.args.get("readme")).expect("the case's README is a text");
    let sections = member(row.args, "sections");
    let Value::Array(listed) = sections else {
        panic!("the sections are a list");
    };
    let top = Value::Array(listed[..1].to_vec());
    let refusal = check_sections(
        &top,
        Some(readme),
        &mut Seen::default(),
        &mut built(&root, &tools),
    )
    .expect_err("an untracked tree has no listing");
    let direct = super::source_citations(
        readme,
        &[Text::from("scripts/hit-gate.py")],
        "docs/runbooks/failover",
        &mut built(&root, &tools),
    )
    .expect_err("an untracked tree has no listing");
    assert_eq!(refusal.kind(), Kind::Refused);
    assert_eq!(refusal.sentence(), direct.sentence());
    assert!(
        refusal
            .sentence()
            .to_string()
            .starts_with("the tracked files cannot be listed")
    );
    let listed = check_sections(
        &top,
        Some(readme),
        &mut Seen::default(),
        &mut built(&tracked.root, &tracked.tools),
    )
    .expect_err("the tracked tree's README cites the store source no section anchors");
    assert!(
        listed
            .sentence()
            .to_string()
            .starts_with("malformed runbook index")
    );
}

fn object_of(members: &[(&str, Value)]) -> Object {
    let mut object = Object::new();
    for (key, value) in members {
        object.insert(*key, value.clone());
    }
    object
}

#[test]
fn a_seam_outside_its_form_fails_the_case() {
    let source = text_value("scripts/tool.py");
    let counted = object_of(&[("reads", Value::Array(Vec::new())), ("source", source)]);
    admitted_seam("anchored_source", &counted);
    admitted_seam("check_sections", &object_of(&[("limit", number(1))]));
    for (used, seam) in [
        ("anchored_source", object_of(&[("limti", number(1))])),
        (
            "check_action",
            object_of(&[("reads", Value::Array(Vec::new()))]),
        ),
        ("bound_sources", counted.clone()),
        ("source_text", object_of(&[("limit", number(1))])),
    ] {
        let failed = std::panic::catch_unwind(|| admitted_seam(used, &seam));
        assert!(failed.is_err(), "{used} {seam:?}");
    }
}

/// Each rejected case has an accepted case whose guard inputs match except for one.
#[test]
fn a_difference_outside_the_stated_ones_fails_the_guard() {
    let outcome = |key: &str, value: Value| Value::Object(object_of(&[(key, value)]));
    let refused = |sentence: String| outcome("refused", text_value(&sentence));
    let args = object_of(&[
        ("owner", text_value("runbook demo")),
        ("kind", text_value("action")),
        (
            "anchors",
            Value::Array(vec![Value::Array(vec![
                text_value("scripts/x.py"),
                text_value("def check"),
            ])]),
        ),
    ]);
    let head = "malformed runbook index: runbook demo is STALE: its action";
    let digests = outcome("value", Value::Array(Vec::new()));
    let decodes = outcome("value", Value::Bool(true));
    let error = outcome("raised", text_value("UnicodeError"));
    let other_error = outcome("raised", text_value("ValueError"));
    let codec = outcome("codec", text_value("latin-1"));
    let words = "declares the encoding latin-1, which this check does not decode";
    let encoding = refused(format!("{head} source scripts/x.py {words}"));
    let elsewhere = refused(format!("{head} source scripts/y.py {words}"));
    let longer = refused(format!("{head} source scripts/x.py {words} here"));
    let undecoded = refused(format!("{head} source scripts/x.py{UNDECODED}"));
    let anchor = format!(
        "{head} anchor scripts/x.py 'def check' does not resolve as production code: path \
         scripts/x.py does not resolve: "
    );
    let system = "No such file or directory";
    let missing = refused(format!("{anchor}[Errno 2] {system}: '<root>/scripts/x.py'"));
    let unnumbered = refused(format!("{anchor}{system}: '<root>/scripts/x.py'"));
    let reason = refused(format!("{anchor}{system}"));
    let changed = refused(format!("{anchor}Permission denied"));
    let other = refused(format!("{}{system}", anchor.replace("demo", "other")));
    for (name, used, differs, recorded, held) in [
        ("a row", "source_text", &codec, &decodes, true),
        ("a row", "source_text", &codec, &error, true),
        ("a row", "source_text", &codec, &other_error, false),
        ("a row", "source_text", &codec, &digests, false),
        ("a row", "source_text", &codec, &undecoded, false),
        ("a row", "anchored_source", &codec, &decodes, false),
        ("a row", "anchored_source", &encoding, &digests, true),
        ("a row", "anchored_source", &encoding, &undecoded, true),
        ("a row", "anchored_source", &encoding, &error, true),
        ("a row", "anchored_source", &encoding, &other_error, false),
        ("a row", "anchored_source", &encoding, &missing, false),
        ("a row", "anchored_source", &elsewhere, &digests, false),
        ("a row", "anchored_source", &elsewhere, &undecoded, false),
        ("a row", "anchored_source", &longer, &digests, false),
        ("a row", "check_sections", &encoding, &digests, false),
        (FRAME_REASON, "anchored_source", &reason, &missing, true),
        (FRAME_REASON, "anchored_source", &changed, &missing, false),
        (FRAME_REASON, "anchored_source", &other, &missing, false),
        (FRAME_REASON, "anchored_source", &reason, &unnumbered, false),
        (FRAME_REASON, "anchored_source", &reason, &digests, false),
        (FRAME_REASON, "check_action", &reason, &missing, false),
        (FRAME_REASON, "anchored_source", &digests, &missing, false),
        (ESCAPED_RUST, "anchored_source", &digests, &missing, true),
        (ESCAPED_RUST, "anchored_source", &digests, &digests, false),
        ("a row", "anchored_source", &digests, &missing, false),
    ] {
        assert_eq!(
            stated(name, used, &args, differs, recorded),
            held,
            "{name} {used} {differs:?} {recorded:?}"
        );
    }
}

/// The read step renames another file over the opened leaf before it reads the descriptor it was
/// given, so the anchor holds the opened file's bytes while the path names the other file's.
#[test]
fn the_anchor_holds_the_bytes_of_the_file_the_walk_opened() {
    let planted = base_planted();
    let (path, symbol) = (
        text_value("crates/x/src/store.rs"),
        text_value("pub fn text"),
    );
    let file = planted.root.join("crates/x/src/store.rs");
    let original = fs::read(&file).expect("the source reads");
    let mut later = original.clone();
    later.extend_from_slice(b"// A later line.\n");
    let replacement = planted.scratch.0.join("replacement.rs");
    fs::write(&replacement, &later).expect("the replacement is written");
    let swapped = |opened: fs::File, at: &Path, what: &Text, limit| {
        fs::rename(&replacement, at).expect("the replacement takes the leaf's name");
        read_limited(opened, at, what, limit)
    };
    let steps = Steps {
        limit: super::INPUT_LIMIT,
        read: &swapped,
        locate: &repository_path,
    };
    let data = anchored(
        &Text::from("runbook demo"),
        "action",
        &path,
        &symbol,
        &mut Seen::default(),
        &mut built(&planted.root, &planted.tools),
        &steps,
    )
    .expect("the anchor resolves in the opened file's bytes");
    assert_eq!(&*data, original.as_slice());
    assert_eq!(fs::read(&file).expect("the path reads"), later);
}

#[test]
fn one_seen_holds_a_source_across_actions_and_sections() {
    let rows = rows();
    let row = named(
        &rows,
        "a list that anchors each cited source under its section",
    );
    let planted = planted(row);
    let readme = readme_of(row.args.get("readme")).expect("the case's README is a text");
    let sections = member(row.args, "sections");
    let path = "crates/kestrike/src/storage/store/dynamo.rs";
    let file = planted.root.join(path);
    let first = fs::read(&file).expect("the source reads");
    let digest = crate::python::hexdigest(&first);
    let action = object_of(&[
        ("path", text_value(path)),
        ("symbol", text_value("pub fn text")),
        ("sha256", text_value(&digest)),
    ]);
    let name = Text::from("demo");
    let mut sources = built(&planted.root, &planted.tools);
    let mut seen = Seen::default();
    let clean = check_action(&name, &action, true, &mut seen, &mut sources);
    assert_eq!(clean.expect("the action is checked"), None);
    let mut later = first.clone();
    later.extend_from_slice(b"// A later line.\n");
    fs::write(&file, &later).expect("the source changes");
    let held = check_action(&name, &action, true, &mut seen, &mut sources);
    assert_eq!(held.expect("the action is checked again"), None);
    let found = check_sections(sections, Some(readme), &mut seen, &mut sources)
        .expect("the sections are checked");
    assert_eq!(found[&Text::from(path)].0, Text::from(digest.as_str()));
    let stale = check_action(&name, &action, true, &mut Seen::default(), &mut sources);
    assert_eq!(
        stale.expect("a fresh check reads the changed source"),
        Some(Text::from(format!(
            "runbook demo is STALE: its action source {path} changed after its sha256 was recorded"
        )))
    );
    let fresh = check_sections(sections, Some(readme), &mut Seen::default(), &mut sources)
        .expect("the sections are checked afresh");
    assert_eq!(
        fresh[&Text::from(path)].0,
        Text::from(crate::python::hexdigest(&later).as_str())
    );
}

/// The duplicate `twin` shares `opened`'s offset, so `twin.stream_position()` reports how many bytes
/// `read_limited` read from the descriptor. The read step receives each file the walk opens for an
/// anchor, so `handed` counts those files.
#[test]
fn a_refused_size_reads_no_byte_and_a_missed_look_opens_no_leaf() {
    let planted = base_planted();
    let (path, symbol) = (
        text_value("crates/x/src/store.rs"),
        text_value("pub fn text"),
    );
    let owner = Text::from("runbook demo");
    let file = planted.root.join("crates/x/src/store.rs");
    let size = fs::metadata(&file).expect("the source has a status").len();
    let handed = Cell::new(0_usize);
    let offset = Cell::new(None);
    let observed = |opened: fs::File, at: &Path, what: &Text, limit| {
        handed.set(handed.get() + 1);
        let mut twin = opened.try_clone().expect("the descriptor is duplicated");
        let got = read_limited(opened, at, what, limit);
        offset.set(Some(twin.stream_position().expect("the offset reads")));
        got
    };
    let check = |limit, locate: super::Locate<'_>| {
        handed.set(0);
        offset.set(None);
        anchored(
            &owner,
            "action",
            &path,
            &symbol,
            &mut Seen::default(),
            &mut built(&planted.root, &planted.tools),
            &Steps {
                limit,
                read: &observed,
                locate,
            },
        )
        .map(|_| ())
        .map_err(|refusal| refusal.sentence().to_string())
    };
    for (limit, read) in [(size, true), (size - 1, false)] {
        let got = check(limit, &repository_path);
        let refused = format!(
            "runbook demo action source PosixPath({}) exceeds {limit} bytes",
            Text::from_os(file.as_os_str()).repr()
        );
        assert_eq!(got, if read { Ok(()) } else { Err(refused) });
        assert_eq!(offset.get(), Some(if read { size } else { 0 }));
    }
    let missed =
        |_: &Path, named: &Text| Err(crate::text::text!("path ", named, " does not resolve"));
    for (locate, opened) in [(&missed as super::Locate<'_>, 0), (&repository_path, 1)] {
        let got = check(super::INPUT_LIMIT, locate);
        assert_eq!(got.is_ok(), opened == 1, "{got:?}");
        assert_eq!(handed.get(), opened);
    }
}

/// The control arm keeps the launcher variable that [`cleaned`] removes, so the frame faults before
/// the Python stand-in starts.
#[test]
fn the_cleaned_sources_start_python_under_a_set_launcher_variable() {
    let planted = base_planted();
    let (path, symbol) = (text_value("scripts/tool.py"), text_value("def check"));
    let owner = Text::from("runbook demo");
    let log = &planted.tools.log;
    for name in ["PYTHONEXECUTABLE", "__PYVENV_LAUNCHER__"] {
        let mut environ = tracked_tree::environ();
        set(&mut environ, name, OsString::from("/usr/bin/false"));
        let before = starts(log).len();
        let mut kept = Sources::new(planted.root.clone(), planted.root.clone(), environ.clone())
            .with_cargo(planted.tools.cargo.clone())
            .with_python(planted.tools.python.clone());
        let refusal = anchored_source(
            &owner,
            "action",
            &path,
            &symbol,
            &mut Seen::default(),
            &mut kept,
        )
        .expect_err("the frame refuses a set launcher variable");
        assert_eq!(refusal.kind(), Kind::Fault, "{refusal:?}");
        assert_eq!(starts(log).len(), before, "{name}");
        anchored_source(
            &owner,
            "action",
            &path,
            &symbol,
            &mut Seen::default(),
            &mut cleaned(&planted.root, &planted.tools, environ),
        )
        .expect("the cleaned sources resolve the anchor");
        assert_eq!(starts(log)[before..], ["python"], "{name}");
    }
}
