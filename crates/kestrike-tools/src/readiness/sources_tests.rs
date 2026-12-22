//! The cases hold [`source_text`], [`anchored_source`], [`check_action`], [`check_sections`] and
//! [`bound_sources`] to the results that `sources_recorded.json` records for each arrangement, over
//! scratch trees the cases build, with stand-ins for the Python command, Cargo and the lister.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::{
    Decoding, Sections, Seen, Steps, action_with, anchored, anchored_source, bound_sources,
    check_action, check_sections, read_limited, sections_with, source_text,
};
use crate::environ::{Environ, remove, set};
use crate::fixtures::tests::script;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::tracked_tree::{self, starts};
use crate::measurement_frame::{Sources, repository_path};
use crate::paths::tests::Scratch;
use crate::readiness::README;
use crate::readiness::documents_support;
use crate::readiness::documents_support::text as text_value;
use crate::readiness::reads::walked;
use crate::text::Text;

const RECORDED: &str = include_str!("sources_recorded.json");

static VALUES: std::sync::LazyLock<Object> = std::sync::LazyLock::new(|| {
    documents_support::admitted(RECORDED).unwrap_or_else(|why| panic!("{why}"))
});

/// `side_file` creates the file `name` beside `path` with `bytes`. Where a file of that name stands
/// there, `side_file` panics unless it holds `bytes`.
fn side_file(path: &Path, name: &str, bytes: &[u8]) {
    let at = path
        .parent()
        .expect("a stand-in has a directory")
        .join(name);
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&at)
    {
        Ok(mut file) => file.write_all(bytes).expect("the side file is written"),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => assert_eq!(
            fs::read(&at).expect("the side file reads"),
            bytes,
            "another stand-in keeps {}",
            at.display()
        ),
        Err(error) => panic!("{}: {error}", at.display()),
    }
}

/// `stand_in` writes a shell script at `path` that reads the log's path from `<name>.log` in its
/// invocation path's directory, appends `name` as a line to that log, and runs `body`, in which
/// `$here` is that directory. The script exits with status 97 ahead of `body` where it cannot read
/// `<name>.log` or append to the log. [`side_file`] writes `<name>.log` beside `path` with the bytes
/// of `log`, so two stand-ins of one name in one directory keep one log. The script's text holds
/// `name`, a word of ASCII letters, digits and hyphens, and `body`.
pub(crate) fn stand_in(path: &Path, name: &str, log: &Path, body: &str) {
    assert!(
        name.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-'),
        "the stand-in's name {name:?} is a word"
    );
    side_file(path, &format!("{name}.log"), log.as_os_str().as_bytes());
    script(
        path,
        &format!(
            "#!/bin/sh\nhere=${{0%/*}}\nlog=$(/usr/bin/cat \"$here/{name}.log\" && echo .) || exit 97\necho {name} >> \"${{log%.}}\" || exit 97\n{body}"
        ),
    );
}

/// `python` writes at `path` a stand-in for the frame's Python command. It appends `python` to `log`
/// as it starts, reads its standard input to the end, and prints `declared` and then each of
/// `declared` on a line of its own, as the frame's child prints a source's declarations, then exits 0.
/// [`side_file`] writes the reply to `python.reply` beside `path`, so the Python stand-ins of one
/// directory give one reply.
pub(crate) fn python(path: &Path, log: &Path, declared: &[&str]) {
    let reply: String = declared.iter().map(|line| format!("{line}\n")).collect();
    side_file(
        path,
        "python.reply",
        format!("declared\n{reply}").as_bytes(),
    );
    stand_in(
        path,
        "python",
        log,
        "/usr/bin/cat > /dev/null\n/usr/bin/cat \"$here/python.reply\"\n",
    );
}

pub(crate) struct ModuleStandIns {
    pub(crate) cargo: OsString,
    pub(crate) python: OsString,
    pub(crate) log: PathBuf,
}

/// `module_stand_ins` writes the three stand-ins into `directory`, each appending its name to the log
/// there as it starts. `cargo` prints a build artifact from `cargo.reply`, whose `executable` field
/// holds `lister`'s path as a JSON string. `lister` prints a `module` row for each line matching
/// `^mod <name>;$`, `production` for the plain line and `gated` for the same line prefixed with
/// `#[cfg(test)] `, where `<name>` holds lowercase ASCII letters, underscores and bytes outside
/// ASCII, and a production `item` row for each line's head matching `^pub [a-z]* [A-Za-z]*`. It
/// unsets `POSIXLY_CORRECT` so `sed` interprets `\x80-\xff` as the byte range 0x80 through 0xff.
/// [`python`] creates the Python stand-in with `declared`.
pub(crate) fn module_stand_ins(directory: &Path, declared: &[&str]) -> ModuleStandIns {
    let (cargo, lister, python_path) = (
        directory.join("cargo"),
        directory.join("lister"),
        directory.join("python"),
    );
    let log = directory.join("starts.log");
    let mut target = Object::new();
    target.insert("name", text_value("source-anchors"));
    let mut artifact = Object::new();
    artifact.insert("reason", text_value("compiler-artifact"));
    artifact.insert("target", Value::Object(target));
    artifact.insert(
        "executable",
        Value::String(Text::from_os(lister.as_os_str())),
    );
    fs::write(
        directory.join("cargo.reply"),
        json::dump(&Value::Object(artifact)),
    )
    .expect("the reply is written");
    stand_in(
        &cargo,
        "cargo",
        &log,
        "/usr/bin/cat \"$here/cargo.reply\"\n",
    );
    stand_in(
        &lister,
        "lister",
        &log,
        "unset POSIXLY_CORRECT\nLC_ALL=C /usr/bin/sed -n -e 's/^#\\[cfg(test)\\] mod \\([a-z_\\x80-\\xff]*\\);$/gated\\tmodule\\tmod \\1/p' -e 's/^mod \\([a-z_\\x80-\\xff]*\\);$/production\\tmodule\\tmod \\1/p' -e 's/^\\(pub [a-z]* [A-Za-z]*\\).*/production\\titem\\t\\1/p'\n",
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
/// start Python when either variable is nonempty.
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
/// not decode` and returns `<name>`, which contains one or more ASCII letters, digits, hyphens,
/// underscores or periods.
fn declares<'s>(sentence: &'s str, head: &str) -> Option<&'s str> {
    sentence
        .strip_prefix(head)
        .and_then(|rest| rest.strip_prefix(" declares the encoding "))
        .and_then(|rest| rest.strip_suffix(", which this check does not decode"))
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|letter| letter.is_ascii_alphanumeric() || "-_.".contains(letter))
        })
}

/// `declared_codec` returns the coding name that the Python source `source` at `path` declares. It
/// checks paths ending in `.py` and returns `None` for other paths. A line declares a name where it
/// opens, behind spaces, tabs and form feeds, with a comment that holds `coding:` or `coding=` and
/// then, past spaces and tabs, a run of ASCII letters, digits, hyphens, underscores and periods.
/// `declared_codec` checks the second line if, after trimming leading spaces, tabs and form feeds,
/// the first line is empty, starts with `\r`, or starts with `#` and yields no name. It returns
/// `None` if a line it checks contains invalid UTF-8.
fn declared_codec(path: &str, source: &[u8]) -> Option<String> {
    let read = |line: &[u8]| {
        let line = std::str::from_utf8(line).ok()?;
        let body = line.trim_start_matches([' ', '\t', '\x0c']);
        let Some(mut rest) = body.strip_prefix('#') else {
            return Some((body.is_empty() || body.starts_with('\r'), None));
        };
        while let Some(at) = rest.find("coding") {
            rest = &rest[at + "coding".len()..];
            let name: String = rest
                .strip_prefix([':', '='])
                .unwrap_or_default()
                .trim_start_matches([' ', '\t'])
                .chars()
                .take_while(|letter| letter.is_ascii_alphanumeric() || "-_.".contains(*letter))
                .collect();
            if !name.is_empty() {
                return Some((false, Some(name)));
            }
        }
        Some((true, None))
    };
    let mut lines = source.split(|&byte| byte == b'\n');
    let (goes_on, name) = path
        .ends_with(".py")
        .then(|| lines.next().and_then(read))??;
    if goes_on {
        lines.next().and_then(read)?.1
    } else {
        name
    }
}

/// `stated` returns true for these pairs of an override `differs` and a recorded `result`, each
/// an object of one member, where `name`, `used` and `args` are the row's and `source` gives the
/// bytes of the row's tree at a path:
///
/// - under `source_text`, a `codec` text that is the [`declared_codec`] of the row's `path` and
///   `data`, beside a recorded boolean `value` or a raised `UnicodeError`;
/// - under the row [`FRAME_REASON`] of `anchored_source`, two refusals equal up to their first `does
///   not resolve: `, where the recorded reason is `[Errno 2] <reason>: '<root>/<path>'`, `<reason>`
///   being the override's reason and `<path>` a path of [`anchor_paths`];
/// - under `anchored_source` in another row, a refusal that [`declares`] matches with a head of
///   [`source_heads`] and the [`declared_codec`] of that head's source, beside a recorded `value` of
///   that source's digest alone, a raised `UnicodeError`, or the refusal of that head followed by
///   [`UNDECODED`].
fn stated(
    name: &str,
    used: &str,
    args: &Object,
    differs: &Value,
    result: &Value,
    source: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> bool {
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
            let declared = match (args.get("path"), args.get("data")) {
                (Some(Value::String(path)), Some(data @ Value::String(_))) => path
                    .to_str()
                    .and_then(|path| declared_codec(path, &bytes_of(data))),
                _ => None,
            };
            used == "source_text"
                && declared.is_some()
                && sentence(&value) == declared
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
                    let heads = anchor_paths(args).into_iter().zip(source_heads(args));
                    heads.into_iter().any(|(path, head)| {
                        let Some(bytes) = source(path) else {
                            return false;
                        };
                        let Some(codec) = declared_codec(path, &bytes) else {
                            return false;
                        };
                        let digest = Value::String(crate::python::hexdigest(&bytes).into());
                        declares(&sentence, &head) == Some(codec.as_str())
                            && match recorded.as_str() {
                                "value" => was == Value::Array(vec![digest]),
                                "raised" => raised,
                                "refused" => {
                                    was == Value::String(format!("{head}{UNDECODED}").into())
                                }
                                _ => false,
                            }
                    })
                })
        }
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

/// `unquoted` reads the Python string literal that opens `text`, in the form `repr` writes one: a
/// quote sign, then each character as itself or as one of the escapes `\\`, `\'`, `\"`, `\t`, `\n`,
/// `\r`, `\xXX`, `\uXXXX` and `\UXXXXXXXX`, to the same quote sign. It returns the string the
/// literal spells with the text behind the closing quote.
fn unquoted(text: &str) -> Option<(Text, &str)> {
    let mut read = text.char_indices();
    let (_, quote) = read.next().filter(|(_, sign)| matches!(sign, '\'' | '"'))?;
    let mut spelled = Text::new();
    while let Some((at, letter)) = read.next() {
        if letter == quote {
            return Some((spelled, &text[at + 1..]));
        }
        if letter != '\\' {
            spelled.push_code_point(u32::from(letter))?;
            continue;
        }
        let (_, escape) = read.next()?;
        let code = match escape {
            '\\' | '\'' | '"' => u32::from(escape),
            't' => 9,
            'n' => 10,
            'r' => 13,
            'x' | 'u' | 'U' => {
                let width = match escape {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let digits: String = read.by_ref().take(width).map(|(_, digit)| digit).collect();
                let hex =
                    digits.len() == width && digits.bytes().all(|digit| digit.is_ascii_hexdigit());
                u32::from_str_radix(&digits, 16).ok().filter(|_| hex)?
            }
            _ => return None,
        };
        spelled.push_code_point(code)?;
    }
    None
}

/// `respelled` substitutes `to` for `from` in `text`. When `text.to_str()` succeeds, the first
/// `PosixPath(` immediately precedes a literal that is the [`Text::repr`] of the path [`unquoted`]
/// decodes it to, and `)` immediately follows the literal, `respelled` rewrites that literal as
/// the repr of that path with `to` for `from`.
pub(crate) fn respelled(text: &Text, from: &Text, to: &Text) -> Text {
    let plain = |text: &Text| text.replace(from, to);
    let parts = text.to_str().and_then(|text| {
        let (head, rest) = text.split_once("PosixPath(")?;
        let (path, tail) = unquoted(rest)?;
        let literal = &rest[..rest.len() - tail.len()];
        let tail = tail.strip_prefix(')')?;
        (literal == path.repr()).then_some((head, path, tail))
    });
    let Some((head, path, tail)) = parts else {
        return plain(text);
    };
    crate::text::text!(
        plain(&Text::from(head)),
        "PosixPath(",
        plain(&path).repr(),
        ")",
        plain(&Text::from(tail))
    )
}

/// `rooted` gives each string value of `value` as [`respelled`] writes it with `root` for `<root>`.
fn rooted(value: &Value, root: &Path) -> Value {
    fn rooted_in(value: &Value, root: &Text) -> Value {
        match value {
            Value::String(text) => Value::String(respelled(text, &Text::from("<root>"), root)),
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
    planted_in(row, Scratch::new("sources"))
}

/// `tree_files` returns the files of the row's tree with the row's overrides, by path.
fn tree_files(row: &Row) -> BTreeMap<Text, &'static Value> {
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
    files
}

/// `planted_in` plants as [`planted`] does, in the directory `scratch`.
fn planted_in(row: &Row, scratch: Scratch) -> Planted {
    let trees = object(VALUES.get("trees"), "the trees");
    let tree = object(trees.get(row.tree), row.tree);
    let files = tree_files(row);
    let root = scratch.0.join("tree");
    for (path, content) in files {
        let below = PathBuf::from(path.to_os().expect("a tree's path has an encoding"));
        assert!(
            below
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
            "the tree's path {path:?} holds names alone"
        );
        let path = root.join(below);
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
            walk: super::STEPS.walk,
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

/// `evaluated` calls the row's function over the tree at `root` with a fresh `Seen` and returns its
/// value as the values file writes it, with the count of reads of the seam's source. A row with a
/// seam runs under the seam's steps.
fn evaluated(row: &Row, root: &Path, sources: &mut Sources) -> (Result<Value, Refusal>, usize) {
    let seam = Seam::new(row.seam, root);
    let seen = &mut Seen::default();
    let result = evaluated_with(row, root, sources, seen, row.seam.map(|_| &seam));
    (result, seam.reads.get())
}

/// `evaluated_with` calls the row's function over the tree at `root` with the caller's `seen` and
/// returns its value as the values file writes it. Under a `seam`, `anchored_source`, `check_action`
/// and `check_sections` rows dispatch directly to their private functions with the seam's steps.
fn evaluated_with(
    row: &Row,
    root: &Path,
    sources: &mut Sources,
    seen: &mut Seen,
    seam: Option<&Seam>,
) -> Result<Value, Refusal> {
    let Value::Object(args) = rooted(&Value::Object(row.args.clone()), root) else {
        unreachable!("a rooted object is an object");
    };
    match seam {
        Some(seam) => seam.lend(|steps| called(row, &args, sources, seen, Some(steps))),
        None => called(row, &args, sources, seen, None),
    }
}

fn called(
    row: &Row,
    args: &Object,
    sources: &mut Sources,
    seen: &mut Seen,
    steps: Option<&Steps<'_>>,
) -> Result<Value, Refusal> {
    match row.used {
        "anchored_source" => {
            let owner = Text::from(word(Some(member(row.args, "owner")), row.name));
            let kind = word(Some(member(row.args, "kind")), row.name);
            items(args, "anchors")
                .iter()
                .map(|pair| {
                    let Value::Array(pair) = pair else {
                        panic!("an anchor is a pair");
                    };
                    let [path, symbol] = pair.as_slice() else {
                        panic!("an anchor is a pair, not {pair:?}");
                    };
                    let data = match steps {
                        Some(steps) => anchored(&owner, kind, path, symbol, seen, sources, steps),
                        None => anchored_source(&owner, kind, path, symbol, seen, sources),
                    }?;
                    Ok(Value::String(Text::from(crate::python::hexdigest(&data))))
                })
                .collect::<Result<Vec<_>, Refusal>>()
                .map(Value::Array)
        }
        "check_action" => {
            let name = Text::from(word(Some(member(row.args, "name")), row.name));
            let verified = match member(args, "verified") {
                Value::Bool(verified) => *verified,
                other => panic!("{}: verified is a boolean, not {other:?}", row.name),
            };
            items(args, "actions")
                .iter()
                .map(|action| {
                    let action = object(Some(action), "an action");
                    let found = match steps {
                        Some(steps) => action_with(&name, action, verified, seen, sources, steps),
                        None => check_action(&name, action, verified, seen, sources),
                    }?;
                    Ok(found.map_or(Value::Null, Value::String))
                })
                .collect::<Result<Vec<_>, Refusal>>()
                .map(Value::Array)
        }
        "check_sections" => {
            let (sections, readme) = (member(args, "sections"), readme_of(args.get("readme")));
            match steps {
                Some(steps) => sections_with(sections, readme, seen, sources, steps),
                None => check_sections(sections, readme, seen, sources),
            }
            .map(|found| sections_value(&found))
        }
        "bound_sources" => {
            let readme = readme_of(args.get("readme"));
            let found_readme = args
                .get("found_readme")
                .map_or(readme, |found| readme_of(Some(found)));
            check_sections(member(args, "sections"), found_readme, seen, sources).map(|found| {
                let cited: BTreeSet<String> = items(args, "cited")
                    .iter()
                    .map(|anchor| word(Some(anchor), "a cited anchor").to_owned())
                    .collect();
                bound_value(bound_sources(&cited, readme, &found))
            })
        }
        other => panic!("no tree row uses {other}"),
    }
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
    assert_eq!(sources.python(), Some(planted.tools.python.as_os_str()));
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
    assert_eq!(rows.len(), 269);
    assert_eq!(rows.iter().filter(|row| row.differs.is_some()).count(), 27);
    for row in &rows {
        if let Some(differs) = row.differs {
            let files = tree_files(row);
            let source = |path: &str| files.get(&Text::from(path)).map(|file| bytes_of(file));
            assert!(
                stated(row.name, row.used, row.args, differs, row.result, &source),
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
    assert_eq!(paired, 159);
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
    let direct = crate::readiness::source_citations(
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
            walk: super::STEPS.walk,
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
    let target = Text::from_os(planted.root.join("scripts/tool.py").as_os_str());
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
    let direct = crate::readiness::source_citations(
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
    let anchored_at = |path: &str| {
        object_of(&[
            ("owner", text_value("runbook demo")),
            ("kind", text_value("action")),
            (
                "anchors",
                Value::Array(vec![Value::Array(vec![
                    text_value(path),
                    text_value("def check"),
                ])]),
            ),
        ])
    };
    let args = anchored_at("scripts/x.py");
    let head = "malformed runbook index: runbook demo is STALE: its action";
    let coded = b"# coding: latin-1\ndef check():\n    return 1\n";
    let (behind, literal) = ("x = 1\n# coding: latin-1\n", "x = 'coding: latin-1'\n");
    let source = |path: &str| match path {
        "scripts/x.py" | "scripts/x.rs" => Some(coded.to_vec()),
        "scripts/behind.py" => Some(behind.as_bytes().to_vec()),
        "scripts/literal.py" => Some(literal.as_bytes().to_vec()),
        _ => None,
    };
    let digest = |bytes: &[u8]| {
        outcome(
            "value",
            Value::Array(vec![text_value(&crate::python::hexdigest(bytes))]),
        )
    };
    let (digests, other_digests) = (digest(coded), digest(b""));
    let text_at = |path: &str, data: &str| {
        object_of(&[("path", text_value(path)), ("data", text_value(data))])
    };
    let text_args = text_at("a.py", "# coding: latin-1\n");
    let decodes = outcome("value", Value::Bool(true));
    let error = outcome("raised", text_value("UnicodeError"));
    let other_error = outcome("raised", text_value("ValueError"));
    let codec = outcome("codec", text_value("latin-1"));
    let other_codec = outcome("codec", text_value("latin-2"));
    let words = "declares the encoding latin-1, which this check does not decode";
    let encoding = refused(format!("{head} source scripts/x.py {words}"));
    let other_encoding = refused(format!(
        "{head} source scripts/x.py {}",
        words.replace("latin-1", "latin-2")
    ));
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
    type Arms<'a> = &'a [(&'a Value, &'a Value, bool)];
    let texts: Arms<'_> = &[
        (&codec, &decodes, true),
        (&codec, &error, true),
        (&other_codec, &decodes, false),
        (&codec, &other_error, false),
        (&codec, &digests, false),
        (&codec, &undecoded, false),
    ];
    let unstated_codec: Arms<'_> = &[(&codec, &decodes, false)];
    let encodings: Arms<'_> = &[
        (&encoding, &digests, true),
        (&encoding, &undecoded, true),
        (&encoding, &error, true),
        (&other_encoding, &digests, false),
        (&encoding, &other_digests, false),
        (&encoding, &other_error, false),
        (&encoding, &missing, false),
        (&elsewhere, &digests, false),
        (&elsewhere, &undecoded, false),
        (&longer, &digests, false),
        (&digests, &missing, false),
    ];
    let unstated_encoding: Arms<'_> = &[(&encoding, &digests, false)];
    let reasons: Arms<'_> = &[
        (&reason, &missing, true),
        (&changed, &missing, false),
        (&other, &missing, false),
        (&reason, &unnumbered, false),
        (&reason, &digests, false),
        (&digests, &missing, false),
    ];
    let unstated_reason: Arms<'_> = &[(&reason, &missing, false)];
    for (name, used, args, arms) in [
        ("a row", "source_text", &text_args, texts),
        ("a row", "source_text", &args, unstated_codec),
        ("a row", "anchored_source", &text_args, unstated_codec),
        ("a row", "anchored_source", &args, encodings),
        ("a row", "check_sections", &args, unstated_encoding),
        (FRAME_REASON, "anchored_source", &args, reasons),
        (FRAME_REASON, "check_action", &args, unstated_reason),
    ] {
        for &(differs, recorded, held) in arms {
            assert_eq!(
                stated(name, used, args, differs, recorded, &source),
                held,
                "{name} {used} {differs:?} {recorded:?}"
            );
        }
    }
    for (path, bytes) in [
        ("scripts/x.rs", coded.as_slice()),
        ("scripts/behind.py", behind.as_bytes()),
        ("scripts/literal.py", literal.as_bytes()),
    ] {
        let (args, encoding) = (
            anchored_at(path),
            refused(format!("{head} source {path} {words}")),
        );
        assert!(
            !stated(
                "a row",
                "anchored_source",
                &args,
                &encoding,
                &digest(bytes),
                &source
            ),
            "{path}"
        );
    }
    for (path, data) in [
        ("a.rs", "# coding: latin-1\n"),
        ("a.py", behind),
        ("a.py", literal),
    ] {
        let args = text_at(path, data);
        assert!(
            !stated("a row", "source_text", &args, &codec, &decodes, &source),
            "{path} {data:?}"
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
        walk: super::STEPS.walk,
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

/// `returned` reads the calling thread's `rchar` from `/proc/thread-self/io`: the count that a Linux
/// kernel built with task I/O accounting (`CONFIG_TASK_XACCT`) keeps of the bytes that read calls
/// have returned to the thread. It returns that count with the length of the text it read, which
/// the kernel adds to the count once this read returns.
fn returned() -> (u64, u64) {
    const COUNTERS: &str = "/proc/thread-self/io";
    let counters = fs::read_to_string(COUNTERS).unwrap_or_else(|error| {
        panic!("{COUNTERS} reads on a Linux kernel with CONFIG_TASK_XACCT: {error}")
    });
    let count = counters
        .lines()
        .find_map(|line| line.strip_prefix("rchar: "))
        .and_then(|count| count.parse().ok())
        .unwrap_or_else(|| {
            panic!("{COUNTERS} holds rchar on a kernel with CONFIG_TASK_XACCT: {counters:?}")
        });
    let length = u64::try_from(counters.len()).expect("a length fits a u64");
    (count, length)
}

/// The walk step runs the walk of [`open_beneath`] and keeps each name that walk is about to open
/// for the anchor's own path, so `opened` is that walk's trace. The walk step reads the thread's
/// count of returned bytes ahead of the walk, and the read step reads it again behind
/// `read_limited`, so `read` holds the bytes that read calls returned to the thread from the walk's
/// start to the read's end. Each arm runs twice and holds the lower count, since the allocator reads
/// one kernel setting once in a process, when a thread's heap first shrinks.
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
    let opened = std::cell::RefCell::new(Vec::new());
    let walk_start = Cell::new(None);
    let read = Cell::new(None);
    let counted = |root: &Path, path: &Text| {
        let keep = |name: &Path| opened.borrow_mut().push(name.to_path_buf());
        walk_start.set(Some(returned()));
        walked(root, path, &keep, &fs::File::metadata)
    };
    let observed = |opened: fs::File, at: &Path, what: &Text, limit| {
        let got = read_limited(opened, at, what, limit);
        let (count, _) = returned();
        let (start, length) = walk_start.get().expect("the walk starts ahead of the read");
        read.set(Some(count - start - length));
        got
    };
    let once = |limit, locate: super::Locate<'_>| {
        opened.borrow_mut().clear();
        walk_start.set(None);
        read.set(None);
        let got = anchored(
            &owner,
            "action",
            &path,
            &symbol,
            &mut Seen::default(),
            &mut built(&planted.root, &planted.tools),
            &Steps {
                limit,
                walk: &counted,
                read: &observed,
                locate,
            },
        );
        let got = got
            .map(|_| ())
            .map_err(|refusal| refusal.sentence().to_string());
        (got, opened.borrow().clone(), read.get())
    };
    let check = |limit, locate: super::Locate<'_>| {
        let (got, trace, count) = once(limit, locate);
        let (again, same_trace, second) = once(limit, locate);
        assert_eq!((&got, &trace), (&again, &same_trace));
        (got, trace, count.min(second))
    };
    let names: Vec<PathBuf> = [planted.root.as_path()]
        .into_iter()
        .chain(["crates", "x", "src", "store.rs"].map(Path::new))
        .map(Path::to_path_buf)
        .collect();
    for (limit, whole) in [(size, true), (size - 1, false)] {
        let (got, trace, count) = check(limit, &repository_path);
        let refused = format!(
            "runbook demo action source PosixPath({}) exceeds {limit} bytes",
            Text::from_os(file.as_os_str()).repr()
        );
        assert_eq!(got, if whole { Ok(()) } else { Err(refused) });
        assert_eq!(count, Some(if whole { size } else { 0 }));
        assert_eq!(trace, names);
    }
    let rows = rows();
    let unread = named(
        &rows,
        "a source the first look missed is judged in no bytes",
    );
    let missed =
        |_: &Path, named: &Text| Err(crate::text::text!("path ", named, " does not resolve"));
    let (got, trace, count) = check(super::INPUT_LIMIT, &missed);
    assert_eq!(got.err(), sentence(unread), "{}", unread.name);
    assert_eq!((trace.len(), count), (0, None));
    let (got, trace, count) = check(super::INPUT_LIMIT, &repository_path);
    assert_eq!((got, trace, count), (Ok(()), names, Some(size)));
}

/// Each arm starts from an environment that holds neither launcher variable. The frame faults
/// before the Python stand-in starts where one variable is nonempty. It starts the stand-in where
/// neither is set, where one is empty, and where [`cleaned`] removes a nonempty one.
#[test]
fn the_cleaned_sources_start_python_under_a_set_launcher_variable() {
    let planted = base_planted();
    let (path, symbol) = (text_value("scripts/tool.py"), text_value("def check"));
    let owner = Text::from("runbook demo");
    let log = &planted.tools.log;
    let launchers = ["PYTHONEXECUTABLE", "__PYVENV_LAUNCHER__"];
    let mut bare = tracked_tree::environ();
    for name in launchers {
        remove(&mut bare, name);
    }
    let kept = |environ: Environ| {
        Sources::new(planted.root.clone(), planted.root.clone(), environ)
            .with_cargo(planted.tools.cargo.clone())
            .with_python(planted.tools.python.clone())
    };
    let anchor = |mut sources: Sources| {
        let seen = &mut Seen::default();
        anchored_source(&owner, "action", &path, &symbol, seen, &mut sources)
    };
    let starts_python = |sources: Sources, arm: &str| {
        let before = starts(log).len();
        anchor(sources).unwrap_or_else(|refusal| panic!("{arm}: {refusal:?}"));
        assert_eq!(starts(log)[before..], ["python"], "{arm}");
    };
    starts_python(kept(bare.clone()), "neither variable is set");
    for name in launchers {
        let mut environ = bare.clone();
        set(&mut environ, name, OsString::from("/usr/bin/false"));
        let before = starts(log).len();
        let refusal = anchor(kept(environ.clone()))
            .expect_err("the frame refuses a nonempty launcher variable");
        assert_eq!(refusal.kind(), Kind::Fault, "{refusal:?}");
        assert_eq!(
            refusal.sentence(),
            &crate::text::text!(
                "`",
                Text::from_os(&planted.tools.python),
                "` did not run: the environment sets ",
                name
            )
        );
        assert_eq!(starts(log).len(), before, "{name}");
        starts_python(cleaned(&planted.root, &planted.tools, environ), name);
        let mut empty = bare.clone();
        set(&mut empty, name, OsString::new());
        starts_python(kept(empty), &format!("{name} is empty"));
    }
}

/// The action and each section name one file by different symbols, so the section's anchor finds no
/// resolved anchor in `Seen` and takes the file's bytes from the read `Seen` holds for the path. The
/// second section's symbol is absent from the file, so its refusal shows that the held bytes are
/// judged for the section's own symbol. The control gives the section a fresh `Seen`, so the section
/// reads the file again.
#[test]
fn one_seen_reads_a_file_once_for_an_action_and_a_section_of_another_symbol() {
    let rows = rows();
    let acted = named(
        &rows,
        "an action whose source a section anchors by another symbol is clean",
    );
    let sectioned = named(
        &rows,
        "a section that anchors an action's source by another symbol reads it",
    );
    let unresolved = named(
        &rows,
        "a listed declaration that does not resolve is refused",
    );
    let action = object(items(acted.args, "actions").first(), "an action");
    let anchor = |key: &str| crate::python::str_of(member(action, key));
    for row in [sectioned, unresolved] {
        assert_eq!(row.tree, acted.tree, "{}", row.name);
        assert!(row.files.is_none() && acted.files.is_none(), "{}", row.name);
        let symbols: Vec<Text> = items(row.args, "sections")
            .iter()
            .flat_map(|section| items(object(Some(section), "a section"), "sources"))
            .map(|source| object(Some(source), "a source"))
            .filter(|source| crate::python::str_of(member(source, "path")) == anchor("path"))
            .map(|source| crate::python::str_of(member(source, "symbol")))
            .collect();
        assert_eq!(symbols.len(), 1, "{}: {symbols:?}", row.name);
        assert_ne!(symbols[0], anchor("symbol"), "{}", row.name);
    }
    let planted = planted(acted);
    for (section, shared, reads) in [
        (sectioned, true, 1),
        (unresolved, true, 1),
        (sectioned, false, 2),
    ] {
        let seam = Seam::new(acted.seam, &planted.root);
        let mut sources = built(&planted.root, &planted.tools);
        let mut seen = Seen::default();
        let root = &planted.root;
        let checked = evaluated_with(acted, root, &mut sources, &mut seen, Some(&seam));
        holds(acted, root, &checked);
        assert_eq!(seam.reads.get(), 1);
        if !shared {
            seen = Seen::default();
        }
        let found = evaluated_with(section, root, &mut sources, &mut seen, Some(&seam));
        holds(section, root, &found);
        assert_eq!(
            seam.reads.get(),
            reads,
            "{}, one Seen: {shared}",
            section.name
        );
    }
}

/// Each list of line numbers that a recorded row of `check_sections` gives is in ascending order,
/// the order in which [`bound_sources`] searches a source's lines. The case that runs every row
/// compares the library's lists with these place by place.
#[test]
fn check_sections_gives_each_source_its_lines_in_ascending_order() {
    let rows = rows();
    let (mut lists, mut longest) = (0, 0);
    for row in rows.iter().filter(|row| row.used == "check_sections") {
        let ("value", Value::Object(found)) = expected(row, Path::new("/")) else {
            continue;
        };
        for (path, source) in found.iter() {
            let Value::Array(parts) = source else {
                panic!("{}: {path:?} holds {source:?}", row.name);
            };
            let Some(Value::Array(lines)) = parts.get(1) else {
                panic!("{}: {path:?} holds {parts:?}", row.name);
            };
            let lines: Vec<usize> = lines.iter().map(count).collect();
            assert!(
                lines.windows(2).all(|pair| pair[0] < pair[1]),
                "{}: {path:?} holds {lines:?}",
                row.name
            );
            lists += 1;
            longest = longest.max(lines.len());
        }
    }
    assert!(lists > 0 && longest > 2, "{lists} lists, {longest} lines");
}

/// Python's `repr` uses double quotes for a name containing an apostrophe and single quotes when the
/// name contains both quote characters. `rooted` and `respelled` round-trip paths with `repr`
/// escapes. `rooted` uses plain text replacement for `<root>` in noncanonical path literals.
#[test]
fn a_recorded_path_is_read_back_before_it_is_written_under_the_root() {
    let placeholder = Text::from("<root>");
    for root in ["/scratch/plain", "/scratch/dev's \\ here"] {
        for (recorded, name) in [
            ("PosixPath('<root>/store.rs')", "store.rs"),
            ("PosixPath(\"<root>/it's\\\\here.rs\")", "it's\\here.rs"),
            (
                "PosixPath('<root>/it\\'s\\\\\"here\".rs')",
                "it's\\\"here\".rs",
            ),
            (
                "PosixPath('<root>/a\\tb\\nc\\rd\\xa0e\\u2028f\\U000e0001.rs')",
                "a\tb\nc\rd\u{a0}e\u{2028}f\u{e0001}.rs",
            ),
        ] {
            let sentence = format!("a source {recorded} exceeds 5 bytes of <root>");
            let path = Text::from_os(Path::new(root).join(name).as_os_str());
            let under = format!(
                "a source PosixPath({}) exceeds 5 bytes of {root}",
                path.repr()
            );
            assert_eq!(
                rooted(&text_value(&sentence), Path::new(root)),
                text_value(&under),
                "{recorded} under {root}"
            );
            assert_eq!(
                respelled(&Text::from(under.as_str()), &Text::from(root), &placeholder),
                Text::from(sentence.as_str()),
                "{recorded} back from {root}"
            );
        }
        for kept in [
            "PosixPath(\"<root>/store.rs\")",
            "PosixPath('<root>/\\u+073tore.rs')",
            "PosixPath('<root>/it\\\"s.rs')",
            "PosixPath('<root>/store.rs'",
        ] {
            assert_eq!(
                rooted(&text_value(kept), Path::new(root)),
                text_value(&kept.replace("<root>", root)),
                "{kept} under {root}"
            );
        }
    }
    let spelled = |text: &str| unquoted(text).map(|(spelled, tail)| (spelled, tail.to_owned()));
    assert_eq!(
        spelled("'a\\\"b' tail"),
        Some((Text::from("a\"b"), " tail".to_owned()))
    );
    for cut in ["'\\u+073'", "'\\x4'", "'\\q'", "'open", "open'"] {
        assert_eq!(spelled(cut), None, "{cut}");
    }
}

#[test]
fn the_stand_ins_start_below_a_directory_whose_name_holds_quote_signs() {
    let rows = rows();
    let row = named(
        &rows,
        "a list that anchors each cited source under its section",
    );
    let scratch = Scratch::new("sources-named");
    for name in ["plain", "dev's \"scratch\" \\ here"] {
        let parent = scratch.0.join(name);
        fs::create_dir(&parent).expect("the named directory is made");
        let planted = planted_in(row, Scratch::under(&parent, "sources"));
        assert!(planted.root.starts_with(&parent));
        assert!(planted.tools.log.starts_with(&parent));
        let mut sources = built(&planted.root, &planted.tools);
        let (got, _) = evaluated(row, &planted.root, &mut sources);
        holds(row, &planted.root, &got);
        let logged = starts(&planted.tools.log);
        for stand_in in ["python", "cargo", "lister"] {
            assert!(
                logged.iter().any(|start| start == stand_in),
                "{name}: {stand_in} among {logged:?}"
            );
        }
    }
}

#[test]
fn the_lister_stand_in_reads_a_name_outside_ascii_under_posixly_correct() {
    let rows = rows();
    let row = named(
        &rows,
        "a Rust source whose name is no ASCII and that a mod line declares resolves",
    );
    let planted = planted(row);
    for value in [None, Some("1")] {
        let mut environ = tracked_tree::environ();
        remove(&mut environ, "POSIXLY_CORRECT");
        if let Some(value) = value {
            set(&mut environ, "POSIXLY_CORRECT", OsString::from(value));
        }
        let mut sources = cleaned(&planted.root, &planted.tools, environ);
        let (got, _) = evaluated(row, &planted.root, &mut sources);
        holds(row, &planted.root, &got);
    }
}

/// A stand-in whose `<name>.log` is missing or whose log is a directory exits with status 97 before
/// executing its body. For the same directory and name, `stand_in` accepts the original log path and
/// panics on a different one.
#[test]
fn a_stand_in_that_cannot_log_its_start_runs_no_body() {
    let scratch = Scratch::new("sources-stand-in");
    let (tool, log) = (scratch.0.join("tool"), scratch.0.join("starts.log"));
    let ran = |path: &Path| {
        let output = std::process::Command::new(path)
            .stdin(std::process::Stdio::null())
            .output()
            .expect("the stand-in starts");
        let printed = String::from_utf8(output.stdout).expect("the stand-in prints UTF-8");
        (output.status.code(), printed)
    };
    stand_in(&tool, "tool", &log, "echo ran\n");
    assert_eq!(ran(&tool), (Some(0), "ran\n".to_owned()));
    assert_eq!(starts(&log), ["tool"]);
    stand_in(&tool, "tool", &log, "echo ran\n");
    let other = scratch.0.join("other.log");
    let second = std::panic::catch_unwind(|| stand_in(&tool, "tool", &other, "echo ran\n"));
    assert!(second.is_err(), "one name keeps one log in a directory");
    let blocked = scratch.0.join("blocked");
    stand_in(&blocked, "blocked", &scratch.0, "echo ran\n");
    assert_eq!(ran(&blocked), (Some(97), String::new()));
    fs::remove_file(scratch.0.join("tool.log")).expect("the log's path is removed");
    assert_eq!(ran(&tool), (Some(97), String::new()));
    assert_eq!(starts(&log), ["tool"]);
}

/// A requirement of the README's check that one reading alone meets stays unmet. The README leads
/// with a code span ahead of an anchor, so its visible lines handle fences only with the span taken
/// out, and the check reads it twice. Its first section cites its anchored file inside a fenced
/// block alone. With the path spelled with emphasis marks, the reading of every line as plain text
/// cites the file and the reading with fences, which takes the fenced line as written, cites none:
/// the sections list then anchors a source that the section does not cite. With the path as the
/// `id` of a leading anchor it is the other way round, and the list is refused as well. With the
/// path as written in the fence, both readings cite it and the list holds.
#[test]
fn a_listed_source_that_one_reading_alone_cites_is_refused() {
    let rows = rows();
    let row = named(
        &rows,
        "a list that anchors each cited source under its section",
    );
    let planted = planted(row);
    let readme = readme_of(row.args.get("readme")).expect("the row's README is a text");
    let cited = "The check is `scripts/hit-gate.py`.";
    assert_eq!(readme.matches(cited).count(), 1);
    let fenced = |path: &str| {
        let block = format!("`x`<a id=\"t\"></a>\n\n~~~\n{path}\n~~~");
        readme.replace(cited, &block)
    };
    let checked = |readme: &str| {
        check_sections(
            member(row.args, "sections"),
            Some(readme),
            &mut Seen::default(),
            &mut built(&planted.root, &planted.tools),
        )
    };
    let held = checked(&fenced("scripts/hit-gate.py")).expect("both readings cite the file");
    assert!(held.contains_key(&Text::from("scripts/hit-gate.py")));
    // The first path is cited by the plain reading alone, the second by the reading with fences alone:
    // the `id` of a leading anchor is taken out ahead of the plain reading's match.
    for path in [
        "scripts/hit-*gate*.py",
        "<a id=\"scripts/hit-gate.py\"></a>",
    ] {
        let refusal = checked(&fenced(path)).expect_err("one reading cites none");
        assert_eq!(
            refusal.sentence().to_string(),
            "malformed runbook index: the sections list anchors scripts/hit-gate.py for section \
             'runbooks' of docs/runbooks/failover/README.md, which cites no such source",
            "{path}"
        );
    }
}

/// `check_sections` scans both readings before binding the plain reading and then the reading with
/// fences. The replacement citation starts with a code span followed by an anchor, so each README
/// here has two readings.
///
/// In the first text both bindings refuse. A code span stands between the fenced line's closing
/// bracket and its colon, so removing the span produces `]:` and the plain reading leaves the line
/// unread. The reading with fences takes the line as written, which holds no path of two
/// components, so the listed source has no citation in its section. In the second text, binding
/// the plain reading reports the missing citation, since it takes the leading anchor's `id` out,
/// and the reading with fences cites a path that names two production sources. `check_sections`
/// refuses each text with the plain reading's sentence.
///
/// The file's whole path behind the label gives the unread line's sentence, and the path spelled
/// with emphasis marks gives the missing citation's. In the last text both readings pass and cite
/// the file on different lines, and `check_sections` returns the plain reading's lines.
#[test]
fn a_readme_that_both_readings_refuse_is_refused_with_the_first_reading_s_sentence() {
    let rows = rows();
    let row = named(
        &rows,
        "a list that anchors each cited source under its section",
    );
    let planted = planted(row);
    let readme = readme_of(row.args.get("readme")).expect("the row's README is a text");
    let cited = "The check is `scripts/hit-gate.py`.";
    assert_eq!(readme.matches(cited).count(), 1);
    let at = readme[..readme.find(cited).expect("the README holds the line")]
        .matches('\n')
        .count();
    let fenced = |line: &str| {
        let block = format!("`x`<a id=\"t\"></a>\n\n~~~\n{line}\n~~~");
        readme.replace(cited, &block)
    };
    let refusal = |readme: &str| {
        let refusal = check_sections(
            member(row.args, "sections"),
            Some(readme),
            &mut Seen::default(),
            &mut built(&planted.root, &planted.tools),
        )
        .expect_err("a reading refuses");
        assert_eq!(refusal.kind(), Kind::Refused, "{readme:?}");
        refusal.sentence().to_string()
    };
    let unread = format!(
        "malformed runbook index: {README} names a source file on a line this check does not read \
         in full (line {}): a line that names a `.rs` or `.py` file keeps to plain text",
        at + 4
    );
    let uncited = format!(
        "malformed runbook index: the sections list anchors scripts/hit-gate.py for section \
         'runbooks' of {README}, which cites no such source"
    );
    let both = fenced("Step [2]`x`: run hit-gate.py.");
    let gate = Text::from("scripts/hit-gate.py");
    let folder = README.rsplit_once('/').expect("the README has a folder").0;
    let anchored = [
        Text::from("crates/kestrike/src/storage/store/dynamo.rs"),
        gate.clone(),
    ];
    let mut sources = built(&planted.root, &planted.tools);
    let mut readings = |readme: &str| {
        let (plain, with_fences) =
            crate::readiness::source_readings(readme, &anchored, folder, &mut sources)
                .expect("the README is read");
        (plain, with_fences.expect("the README has a second reading"))
    };
    let lines_of = |read: &crate::readiness::Citations| -> BTreeSet<usize> {
        let cites = read.found.values().filter(|(path, _)| *path == gate);
        cites.flat_map(|(_, held)| held.iter().copied()).collect()
    };
    let (plain, with_fences) = readings(&both);
    assert_eq!(plain.unread, [at + 4]);
    assert_eq!(with_fences.unread, [0usize; 0]);
    assert_eq!(lines_of(&with_fences), BTreeSet::new());
    assert_eq!(refusal(&both), unread);
    let inverse = fenced("<a id=\"src/config.rs\"></a>");
    let (plain, with_fences) = readings(&inverse);
    let passed = crate::readiness::Citations {
        found: plain.found.clone(),
        ..Default::default()
    };
    assert_eq!(plain, passed);
    assert_eq!(lines_of(&plain), BTreeSet::new());
    assert_eq!(with_fences.shared, ["src/config.rs"]);
    assert_eq!(refusal(&inverse), uncited);
    assert_eq!(
        refusal(&fenced("Step [2]`x`: run scripts/hit-gate.py.")),
        unread
    );
    assert_eq!(refusal(&fenced("Run scripts/hit-*gate*.py.")), uncited);
    let passing = fenced("scripts/hit-gate.py\nscripts/hit-*gate*.py");
    let (plain, with_fences) = readings(&passing);
    assert_eq!(lines_of(&plain), BTreeSet::from([at + 3, at + 4]));
    assert_eq!(lines_of(&with_fences), BTreeSet::from([at + 3]));
    let held = check_sections(
        member(row.args, "sections"),
        Some(&passing),
        &mut Seen::default(),
        &mut built(&planted.root, &planted.tools),
    )
    .expect("both readings pass");
    assert_eq!(held[&gate].1, [at + 3, at + 4]);
}

/// A README whose anchor stands behind a leading code span forms sections only with the span taken
/// out. Its listed sections are then held to their extents as well as to the whole text: a source
/// that another section alone cites leaves its section's requirement unmet, in a fenced block and
/// outside one, and a section name the README lacks is refused. A list that names the citing section
/// holds, and the sections returned span the whole README, as [`bound_sources`] reads them for a
/// README outside the form.
#[test]
fn a_readme_that_forms_sections_only_with_a_span_taken_out_is_held_to_their_extents() {
    let rows = rows();
    let row = named(
        &rows,
        "a list that anchors each cited source under its section",
    );
    let planted = planted(row);
    let path = "scripts/hit-gate.py";
    let listed = |anchor: &str| {
        json::parse(&format!(
            "[{{\"anchor\": \"{anchor}\", \"sources\": [{{\"path\": \"{path}\", \"symbol\": \"def read_open\"}}]}}]"
        ))
        .expect("the list parses")
    };
    let checked = |anchor: &str, readme: &str| {
        check_sections(
            &listed(anchor),
            Some(readme),
            &mut Seen::default(),
            &mut built(&planted.root, &planted.tools),
        )
    };
    let led = "`x`<a id=\"t\"></a>";
    let fence = format!("~~~\n{path}\nscripts/hit-*gate*.py\n~~~");
    let lines = format!("{path}\nscripts/hit-*gate*.py");
    let unmet = |anchor: &str| {
        format!(
            "malformed runbook index: the sections list anchors {path} for section '{anchor}' of \
             {README}, which cites no such source"
        )
    };
    // Under section B a fence holds the path and the path with emphasis marks; then the fence with
    // the path alone, and the two lines outside a fence. Under section A a fence holds the path
    // with emphasis marks and the path as the `id` of a leading anchor, ahead of a bare heading B;
    // then the path's one line in the fence's place.
    let ided = format!("~~~\nscripts/hit-*gate*.py\n<a id=\"{path}\"></a>\n~~~");
    let refusals = [
        ("a", format!("# A\n\n{led}\n\n# B\n\n{fence}\n")),
        ("a", format!("# A\n\n{led}\n\n# B\n\n~~~\n{path}\n~~~\n")),
        ("a", format!("# A\n\n{led}\n\n# B\n\n{lines}\n")),
        ("b", format!("# A\n\n{led}\n\n{ided}\n\n# B\n")),
        ("b", format!("# A\n\n{led}\n\n{path}\n\n# B\n")),
    ];
    for (anchor, readme) in &refusals {
        let refusal = checked(anchor, readme).expect_err("another section alone cites the source");
        assert_eq!(refusal.sentence().to_string(), unmet(anchor), "{readme:?}");
    }
    let third = |first: &str| {
        format!("# Runbooks\n\n{first}\n\n## Gate\n\nStep one.\n\n## Other\n\nRun {path}.\n")
    };
    let refusal = checked("gate", &third(led)).expect_err("the other section cites the source");
    assert_eq!(refusal.sentence().to_string(), unmet("gate"));
    let refusal = checked("nowhere", &third(led)).expect_err("the README holds no such section");
    assert_eq!(
        refusal.sentence().to_string(),
        format!(
            "malformed runbook index: the sections list names sections ['nowhere'], which {README} \
             does not hold"
        )
    );
    // The control: the citing section is the listed one. Behind the span the README is one span
    // for the sections returned; with the anchor leading its line it is in form, and the section
    // keeps its extent.
    for (first, span) in [(led, (0, 12)), ("<a id=\"t\"></a>", (8, 12))] {
        let held = checked("other", &third(first)).expect("the listed section cites the source");
        let (_, cited, declared) = &held[&Text::from(path)];
        assert_eq!(cited, &[10], "{first}");
        let found: Vec<(&str, usize, usize)> = declared
            .iter()
            .map(|(anchor, first, last, _)| {
                (anchor.to_str().expect("an anchor is UTF-8"), *first, *last)
            })
            .collect();
        assert_eq!(found, [("other", span.0, span.1)], "{first}");
    }
}
