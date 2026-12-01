//! The cases hold [`source_text`], [`anchored_source`], [`check_action`], [`check_sections`] and
//! [`bound_sources`] to the results that `sources_recorded.json` records for each arrangement, over
//! scratch trees the cases build, with stand-ins for the Python command, Cargo and the lister.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use super::{
    Decoding, Sections, Seen, Steps, action_with, anchored, anchored_source, bound_sources,
    check_action, check_sections, read_limited, sections_with, source_text,
};
use crate::environ::remove;
use crate::fixtures::tests::script;
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::tracked_tree::{self, starts};
use crate::measurement_frame::{Sources, repository_path};
use crate::paths::tests::Scratch;
use crate::readiness::README;
use crate::readiness::documents_support;
use crate::readiness::documents_support::text as text_value;
use crate::text::Text;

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
        !format!("{shown}{logged}")
            .contains(|c: char| matches!(c, '"' | '\\' | '\'') || c.is_control()),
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

/// `sourced` removes `PYTHONEXECUTABLE` and `__PYVENV_LAUNCHER__` from the `Sources` environment,
/// because the frame refuses to start Python where the host sets either of them.
fn sourced(root: &Path, tools: &ModuleStandIns, python: OsString) -> Sources {
    let mut environ = tracked_tree::environ();
    for name in ["PYTHONEXECUTABLE", "__PYVENV_LAUNCHER__"] {
        remove(&mut environ, name);
    }
    Sources::new(root.to_path_buf(), root.to_path_buf(), environ)
        .with_cargo(tools.cargo.clone())
        .with_python(python)
}

fn built(root: &Path, tools: &ModuleStandIns) -> Sources {
    sourced(root, tools, tools.python.clone())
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
            Row {
                name,
                used: word(row.get("use"), name),
                case: row.get("case").map(|case| word(Some(case), name)),
                tree: word(row.get("tree"), name),
                files: row.get("files").map(|files| object(Some(files), name)),
                seam: row.get("seam").map(|seam| object(Some(seam), name)),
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

fn rooted(value: &Value, root: &Path) -> Value {
    fn rooted_in(value: &Value, root: &Text) -> Value {
        match value {
            Value::String(text) => Value::String(text.replace(&Text::from("<root>"), root)),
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
    let (read, locate) = (
        |file, at: &Path, what: &Text, limit| seam.read(file, at, what, limit),
        |root: &Path, path: &Text| seam.locate(root, path),
    );
    let steps = &Steps {
        limit: seam.limit,
        read: &read,
        locate: &locate,
    };
    let Value::Object(args) = rooted(&Value::Object(row.args.clone()), root) else {
        unreachable!("a rooted object is an object");
    };
    let mut seen = Seen::default();
    let result = match row.used {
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
    };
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
    let mut elsewhere = sourced(
        &planted.root,
        &planted.tools,
        other.join("python").into_os_string(),
    );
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
    assert_eq!(rows.len(), 223);
    assert_eq!(rows.iter().filter(|row| row.differs.is_some()).count(), 27);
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
    assert_eq!(paired, 134);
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

/// The public `anchored_source` reads a source of exactly `INPUT_LIMIT` bytes and refuses one of
/// `INPUT_LIMIT + 1` bytes. Each call uses a fresh `Seen` to test the default limit independently.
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
    for size in [limit, limit + 1] {
        let mut data = head.to_vec();
        data.resize(size, b'\n');
        fs::write(&file, &data).expect("the source is written");
        let got = anchored_source(
            &owner,
            "action",
            &path,
            &symbol,
            &mut Seen::default(),
            &mut built(&planted.root, &planted.tools),
        );
        if size == limit {
            assert_eq!(got.expect("a source at the limit is read").len(), limit);
        } else {
            let refusal = got.expect_err("a source over the limit is refused");
            assert_eq!(refusal.kind(), Kind::Refused);
            assert!(
                refusal
                    .sentence()
                    .to_string()
                    .ends_with(&format!("exceeds {limit} bytes")),
                "{refusal:?}"
            );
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
    let (read, locate) = (
        |file, at: &Path, what: &Text, limit| seam.read(file, at, what, limit),
        |root: &Path, path: &Text| seam.locate(root, path),
    );
    let steps = Steps {
        limit: seam.limit,
        read: &read,
        locate: &locate,
    };
    let (owner, path, symbol) = (
        Text::from("runbook demo"),
        text_value("scripts/tool.py"),
        text_value("def check"),
    );
    for _ in 0..2 {
        let mut seen = Seen::default();
        anchored(
            &owner,
            "action",
            &path,
            &symbol,
            &mut seen,
            &mut sources,
            &steps,
        )
        .expect("the anchor resolves");
    }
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
