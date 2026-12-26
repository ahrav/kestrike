//! A scratch tree that satisfies the frame's source anchors and the worksheet's six structural
//! inputs, the stand-ins that replay the recorded replies for the tree's sources, and the readers of
//! the command's recorded document.

use std::collections::BTreeMap;
use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::json::{self, Object, Value};
use crate::measurement_frame::frame_support::{anchors, written as added};
use crate::measurement_frame::replay;
use crate::measurement_frame::sources_support::{self, Replayed, replayed, replies};
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::tracked_tree::{
    sources as tree_sources, starts as log_lines, tracked_tree,
};
use crate::measurement_frame::{Sources, VARIANT};
use crate::paths::plain;
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::sizing_worksheet::check_support::{self, word};
use crate::text::Text;

static RECORDED: LazyLock<Object> = LazyLock::new(|| {
    match json::parse_unique(include_str!("command_recorded.json"))
        .expect("the recorded document is JSON")
    {
        Value::Object(document) => document,
        other => panic!("the recorded document is an object, not {other:?}"),
    }
});

pub(crate) fn recorded(name: &str) -> &'static Value {
    RECORDED
        .get(name)
        .unwrap_or_else(|| panic!("the recorded document holds {name}"))
}

pub(crate) fn input(name: &str) -> &'static str {
    word(
        members(recorded("inputs"))
            .get(name)
            .unwrap_or_else(|| panic!("the recorded inputs hold {name}")),
    )
}

pub(crate) fn made(directory: &Path) {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(directory)
        .unwrap_or_else(|error| panic!("{}: {error}", directory.display()));
}

/// `below` panics unless `path` is nonempty, relative and free of `..` components. A planter calls
/// `below` on each recorded path before writing, so each path resolves beneath its fresh directory.
pub(crate) fn below(path: &str) {
    assert!(
        !path.is_empty() && plain(Path::new(path)).is_ok(),
        "{path:?} names a file below the tree"
    );
}

fn declared_as(symbol: &str) -> &'static str {
    if VARIANT.fullmatch(&Text::from(symbol)) {
        "variant"
    } else {
        "item"
    }
}

fn producers(frame: &Value) -> Vec<String> {
    let mut found = Vec::new();
    for section in ["fields", "stages", "calibration"] {
        let Some(Value::Object(terms)) = members(frame).get(section) else {
            continue;
        };
        for (_, term) in terms.iter() {
            let Some(Value::Object(sources)) = members(term).get("sources") else {
                continue;
            };
            for (_, source) in sources.iter() {
                let source = members(source);
                if source.get("kind").map(word) == Some("producer") {
                    let path = word(source.get("path").expect("a producer names its path"));
                    if !found.iter().any(|known| known == path) {
                        found.push(path.to_owned());
                    }
                }
            }
        }
    }
    found
}

fn refused_anywhere(digest: &str) -> bool {
    [
        replay::recorded("refused"),
        sources_support::recorded("refused"),
        check_support::recorded("refused"),
    ]
    .into_iter()
    .any(|refused| members(refused).get(digest).is_some())
}

fn rows_anywhere(digest: &str) -> bool {
    [
        replay::recorded("rows"),
        sources_support::recorded("rows"),
        check_support::recorded("replies"),
    ]
    .into_iter()
    .any(|rows| members(rows).get(digest).is_some())
}

/// `reply` writes `text` at `path`, or asserts that the entry `replayed` wrote there holds `text`.
fn reply(path: &Path, text: &str) {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file
            .write_all(text.as_bytes())
            .expect("the reply is written"),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => assert_eq!(
            std::fs::read_to_string(path).expect("the reply reads"),
            text,
            "the recordings give one reply for {}",
            path.display()
        ),
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

pub(crate) struct OneTree {
    _scratch: Scratch,
    pub(crate) root: PathBuf,
    pub(crate) stand_ins: Replayed,
    replied: Vec<String>,
    pub(crate) framed: Vec<String>,
}

pub(crate) fn one_tree() -> OneTree {
    one_tree_under(&json::parse_unique(input("frame")).expect("the recorded frame is JSON"))
}

/// `one_tree_under` builds the recorded tree for the producers and anchors of `frame`, where
/// [`one_tree`] passes the recorded frame. For each anchor path of `frame` that the recorded files
/// lack, `one_tree_under` plants a file and, unless the path ends in `.py`, a reply; for an anchor
/// path the recorded files hold, it appends the anchor's missing symbols to that file's recorded
/// reply. It writes each recorded reply and refusal to a file named by its key beside the
/// replaying lister, and reads the two members through [`replies`], which holds each key to a
/// SHA-256 digest. `one_tree_under` calls [`below`] on each anchor path and each recorded file path
/// before it creates the scratch directory.
pub(crate) fn one_tree_under(frame: &Value) -> OneTree {
    one_tree_of(frame, None)
}

/// `one_tree_for` builds the tree of [`one_tree_under`] and plants each structural input of
/// `worksheet` whose path the tree lacks.
pub(crate) fn one_tree_for(frame: &Value, worksheet: &Value) -> OneTree {
    one_tree_of(frame, Some(worksheet))
}

/// `declared` appends `mod <stem>;` to `directory/mod.rs` and records the corresponding reply row
/// in `rust` under the updated file's digest. Where `files` lacks that module file, `declared` adds
/// it and declares it in the directory above.
fn declared(
    files: &mut Vec<(String, String)>,
    rust: &mut BTreeMap<String, String>,
    directory: &Path,
    stem: &str,
) {
    let module = directory.join("mod.rs");
    let line = format!("mod {stem}");
    let at = files
        .iter()
        .position(|(known, _)| Path::new(known) == module);
    let (before, rows) = match at {
        Some(at) => {
            let before = files[at].1.clone();
            let rows = rust
                .remove(&hexdigest(before.as_bytes()))
                .expect("the module file has its recorded reply");
            (before, rows)
        }
        None => (String::new(), String::new()),
    };
    let after = format!("{before}{line};\n");
    rust.insert(
        hexdigest(after.as_bytes()),
        format!("{rows}production\tmodule\t{line}\n"),
    );
    match at {
        Some(at) => files[at].1 = after,
        None => {
            let path = module.to_str().expect("a planted path is UTF-8").to_owned();
            files.push((path, after));
            let above = directory.parent().expect("a module has a directory above");
            let name = directory
                .file_name()
                .and_then(|name| name.to_str())
                .expect("a module's directory is named in UTF-8");
            declared(files, rust, above, name);
        }
    }
}

fn planted_structural(
    files: &mut Vec<(String, String)>,
    rust: &mut BTreeMap<String, String>,
    worksheet: &Value,
) {
    let inputs = members(
        members(worksheet)
            .get("inputs")
            .expect("the worksheet holds its inputs"),
    );
    for (_, input) in inputs.iter() {
        let input = members(input);
        if input.get("kind").map(word) != Some("structural") {
            continue;
        }
        let path = word(
            input
                .get("path")
                .expect("a structural input names its path"),
        );
        if files.iter().any(|(known, _)| known == path) {
            continue;
        }
        let symbol = word(
            input
                .get("symbol")
                .expect("a structural input names its symbol"),
        );
        let value = json::text(
            input
                .get("value")
                .expect("a structural input holds its value"),
        );
        let content = format!("{symbol}: u128 = {value};\n");
        rust.insert(
            hexdigest(content.as_bytes()),
            format!("production\titem\t{symbol}\nproduction\tvalue\t{symbol} = {value}\n"),
        );
        let place = Path::new(path);
        let stem = place
            .file_stem()
            .and_then(|stem| stem.to_str())
            .expect("a structural input's file is named in UTF-8");
        let directory = place.parent().expect("a structural input has a directory");
        files.push((path.to_owned(), content));
        declared(files, rust, directory, stem);
    }
}

fn one_tree_of(frame: &Value, worksheet: Option<&Value>) -> OneTree {
    let recorded_replies = |member: &str| {
        replies(check_support::recorded(member), member)
            .into_iter()
            .map(|(digest, text)| {
                let text = text.to_str().expect("a recorded reply is UTF-8");
                (digest.to_string(), text)
            })
    };
    let mut files: Vec<(String, String)> = items(check_support::recorded("files"))
        .iter()
        .map(|pair| match items(pair) {
            [path, text] => (word(path).to_owned(), word(text).to_owned()),
            other => panic!("a file is a path and a text, not {other:?}"),
        })
        .collect();
    let mut rust: BTreeMap<String, String> = recorded_replies("replies")
        .map(|(digest, text)| (digest, text.to_owned()))
        .collect();
    if let Some(worksheet) = worksheet {
        planted_structural(&mut files, &mut rust, worksheet);
    }
    let mut framed = Vec::new();
    let held = |files: &[(String, String)], path: &Path| {
        files.iter().any(|(known, _)| Path::new(known) == path)
    };
    for path in producers(frame) {
        let place = Path::new(&path);
        let parent = place.with_file_name("mod.rs");
        let Some(at) = files
            .iter()
            .position(|(known, _)| Path::new(known) == parent)
        else {
            continue;
        };
        let stem = place
            .file_stem()
            .and_then(|stem| stem.to_str())
            .expect("a producer's name is UTF-8");
        let line = format!("pub mod {stem}");
        if files[at].1.lines().any(|known| known == format!("{line};")) {
            continue;
        }
        let before = files[at].1.clone();
        let rows = rust
            .remove(&hexdigest(before.as_bytes()))
            .expect("the parent module has its recorded reply");
        let after = format!("{before}{line};\n");
        framed.retain(|digest| *digest != hexdigest(before.as_bytes()));
        framed.push(hexdigest(after.as_bytes()));
        rust.insert(
            hexdigest(after.as_bytes()),
            format!("{rows}production\tmodule\t{line}\n"),
        );
        files[at].1 = after;
    }
    let mut manifests = Vec::new();
    for (path, symbols) in anchors(frame) {
        below(&path);
        if let Some((_, text)) = files
            .iter()
            .find(|(known, _)| Path::new(known) == Path::new(&path))
        {
            framed.push(hexdigest(text.as_bytes()));
            let rows = rust
                .get_mut(&hexdigest(text.as_bytes()))
                .expect("the recorded tree's file has its reply");
            for symbol in &symbols {
                if !rows
                    .lines()
                    .any(|row| row.split('\t').nth(2) == Some(symbol))
                {
                    rows.push_str(&format!("production\t{}\t{symbol}\n", declared_as(symbol)));
                }
            }
            continue;
        }
        let mut content = format!("{path}\n");
        for symbol in &symbols {
            content.push_str(symbol);
            content.push('\n');
        }
        let digest = hexdigest(content.as_bytes());
        if !path.ends_with(".py") {
            framed.push(digest.clone());
            let mut rows = String::new();
            for symbol in &symbols {
                rows.push_str(&format!("production\t{}\t{symbol}\n", declared_as(symbol)));
            }
            rust.insert(digest, rows);
            let directory = Path::new(&path)
                .parent()
                .expect("an anchor has a directory");
            let named = directory.with_extension("rs");
            let parented = ["mod.rs", "lib.rs", "main.rs"]
                .iter()
                .any(|name| held(&files, &directory.join(name)))
                || held(&files, &named);
            let manifest = directory.join("Cargo.toml");
            if !parented && !manifests.contains(&manifest) {
                manifests.push(manifest);
            }
        }
        files.push((path, content));
    }
    for (path, _) in &files {
        below(path);
    }
    let scratch = Scratch::new("worksheet-command");
    let root = scratch.0.join("tree");
    made(&root);
    let stand_ins = replayed(&scratch.0);
    let mut replied = Vec::new();
    for (digest, rows) in &rust {
        assert!(
            !refused_anywhere(digest),
            "{digest} stands as rows and as refused"
        );
        reply(&scratch.0.join("rust").join(digest), rows);
        replied.push(digest.clone());
    }
    for (digest, text) in recorded_replies("refused") {
        assert!(
            !rows_anywhere(&digest),
            "{digest} stands as refused and as rows"
        );
        reply(
            &scratch.0.join("rust").join(format!("{digest}.refused")),
            text,
        );
    }
    for manifest in &manifests {
        added(&root.join(manifest), b"[package]\nname = \"tree\"\n");
    }
    for (path, text) in &files {
        added(&root.join(path), text.as_bytes());
    }
    tracked_tree(&root);
    OneTree {
        _scratch: scratch,
        root,
        stand_ins,
        replied,
        framed,
    }
}

impl OneTree {
    pub(crate) fn sources(&self) -> Sources {
        tree_sources(&self.root).with_cargo(self.stand_ins.cargo.clone().into_os_string())
    }

    pub(crate) fn unread(&self) -> Vec<String> {
        let listed = log_lines(&self.stand_ins.rust_log);
        self.replied
            .iter()
            .filter(|digest| !listed.contains(digest))
            .cloned()
            .collect()
    }
}
