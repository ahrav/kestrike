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
use crate::measurement_frame::sources_support::{self, Replayed, replayed};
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
/// lack, `one_tree_under` plants a file and a reply; for an anchor path the recorded files hold, it
/// appends the anchor's missing symbols to that file's recorded reply.
pub(crate) fn one_tree_under(frame: &Value) -> OneTree {
    let mut files: Vec<(String, String)> = items(check_support::recorded("files"))
        .iter()
        .map(|pair| match items(pair) {
            [path, text] => (word(path).to_owned(), word(text).to_owned()),
            other => panic!("a file is a path and a text, not {other:?}"),
        })
        .collect();
    let mut rust: BTreeMap<String, String> = members(check_support::recorded("replies"))
        .iter()
        .map(|(digest, reply)| (digest.to_string(), word(reply).to_owned()))
        .collect();
    let mut python = BTreeMap::new();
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
        assert!(
            !path.is_empty() && plain(Path::new(&path)).is_ok(),
            "{path:?} names a file below the tree"
        );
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
        framed.push(digest.clone());
        if path.ends_with(".py") {
            let mut rows = String::from("declared\n");
            for symbol in &symbols {
                rows.push_str(symbol);
                rows.push('\n');
            }
            python.insert(digest, rows);
        } else {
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
    let scratch = Scratch::new("worksheet-command");
    let root = scratch.0.join("tree");
    made(&root);
    let stand_ins = replayed(&scratch.0);
    let mut replied = Vec::new();
    for (folder, written) in [("rust", &rust), ("python", &python)] {
        for (digest, rows) in written {
            assert!(
                !refused_anywhere(digest),
                "{digest} stands as rows and as refused"
            );
            reply(&scratch.0.join(folder).join(digest), rows);
            replied.push(digest.clone());
        }
    }
    for (digest, text) in members(check_support::recorded("refused")).iter() {
        let digest = digest.to_string();
        assert!(
            !rows_anywhere(&digest),
            "{digest} stands as refused and as rows"
        );
        reply(
            &scratch.0.join("rust").join(format!("{digest}.refused")),
            word(text),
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
        tree_sources(&self.root)
            .with_cargo(self.stand_ins.cargo.clone().into_os_string())
            .with_python(self.stand_ins.python.clone().into_os_string())
    }

    pub(crate) fn unread(&self) -> Vec<String> {
        let listed: Vec<String> = [&self.stand_ins.rust_log, &self.stand_ins.python_log]
            .into_iter()
            .flat_map(|log| log_lines(log))
            .collect();
        self.replied
            .iter()
            .filter(|digest| !listed.contains(digest))
            .cloned()
            .collect()
    }
}
