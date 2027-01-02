use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::{Place, READS, Stopped, Tracked, Walk, parent_gates, spelled_gates, stopped_gates};
use crate::heap::{asked, limited};
use crate::hit_gate::{Kind, Refusal};
use crate::json::{Object, Value};
use crate::measurement_frame::Sources;
use crate::measurement_frame::replay::{manifest, recorded, replay};
use crate::measurement_frame::tracked_tree::{environ, git, output, sources, starts, tracked_tree};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::{Text, text, try_text};

#[derive(Debug, PartialEq, Eq)]
enum Outcome {
    Value(bool),
    Refused(Text),
    Raises(Text),
}

fn spec(name: &str) -> &'static Object {
    let Value::Array(cases) = recorded("parent_gates") else {
        panic!("the recorded cases are an array");
    };
    cases
        .iter()
        .find_map(|case| match case {
            Value::Object(case) if matches!(case.get("name"), Some(Value::String(given)) if *given == name) => {
                Some(case)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the recorded cases hold {name}"))
}

fn bytes(text: &Text) -> Vec<u8> {
    text.to_os().expect("a recorded path encodes").into_vec()
}

fn paths(case: &Object, key: &str) -> Vec<Vec<u8>> {
    match case.get(key) {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| match item {
                Value::String(path) => bytes(path),
                other => panic!("{key} holds texts, not {other:?}"),
            })
            .collect(),
        other => panic!("{key} is an array, not {other:?}"),
    }
}

fn content(value: &Value) -> Vec<u8> {
    match value {
        Value::String(text) => text.as_bytes().to_vec(),
        Value::Object(raw) => match raw.get("bytes") {
            Some(Value::Array(items)) => items
                .iter()
                .map(|item| match item {
                    Value::Integer(byte) => byte.to_string().parse().expect("a recorded byte fits"),
                    other => panic!("a byte, not {other:?}"),
                })
                .collect(),
            other => panic!("raw content holds bytes, not {other:?}"),
        },
        other => panic!("content is a text or bytes, not {other:?}"),
    }
}

fn os(path: &[u8]) -> PathBuf {
    PathBuf::from(std::ffi::OsString::from_vec(path.to_vec()))
}

struct Built {
    scratch: Scratch,
    root: PathBuf,
    sources: Sources,
    target: PathBuf,
    /// The target's text under the root, where the recorded target spells bytes as surrogate
    /// escapes that decode to other text.
    spelled: Option<Text>,
}

impl Built {
    /// `gated` asks the walk about the recorded target: by its path through `parent_gates`, or by
    /// its text through `spelled_gates` where the path's bytes decode to other text.
    fn gated(&mut self) -> Result<bool, Refusal> {
        match &self.spelled {
            Some(target) => spelled_gates(&mut self.sources, target),
            None => parent_gates(&mut self.sources, &self.target),
        }
    }
}

/// `confined` panics unless `path`, behind an optional `<above>/`, is relative and each of its
/// components is non-empty and other than `.`, `..` and `.git`. It also panics where the path
/// stands in the scratch directory, behind `<above>/` or as the case's `tree`, and its first
/// component is `cargo` or `rust`, the two directories of the stand-ins. The panic names the case
/// and `member`.
fn confined(name: &Text, member: &str, path: &[u8]) {
    let above = path.strip_prefix(b"<above>/");
    let mut parts = above.unwrap_or(path).split(|byte| *byte == b'/');
    let inside = parts
        .clone()
        .all(|part| !part.is_empty() && part != b"." && part != b".." && part != b".git");
    let first = parts.next().unwrap_or_default();
    let stand_in = (above.is_some() || member == "tree") && (first == b"cargo" || first == b"rust");
    assert!(
        inside && !stand_in,
        "{name}: {member} holds {:?}, which leaves the scratch tree or names a stand-in or `.git`",
        String::from_utf8_lossy(path)
    );
}

fn built(name: &str, files: &[(Vec<u8>, Vec<u8>)]) -> Built {
    built_from(spec(name), files)
}

/// `destinations` checks the `tree` of the recorded case `case`, each path of `files` and each
/// path of the case's `links`, `dirs`, `gone` and `modes` with [`confined`].
fn destinations(case: &Object, files: &[(Vec<u8>, Vec<u8>)]) {
    let Some(Value::String(name)) = case.get("name") else {
        panic!("a recorded case is named");
    };
    let Some(Value::String(tree)) = case.get("tree") else {
        panic!("tree is a text");
    };
    let Some(Value::Object(links)) = case.get("links") else {
        panic!("links is an object");
    };
    confined(name, "tree", &bytes(tree));
    for (path, _) in files {
        confined(name, "files", path);
    }
    for (link, _) in links.iter() {
        confined(name, "links", &bytes(link));
    }
    for member in ["dirs", "gone"] {
        for path in paths(case, member) {
            confined(name, member, &path);
        }
    }
    for (path, _) in modes(case) {
        confined(name, "modes", &path);
    }
}

/// `built_from` makes the scratch tree of the recorded case `case` with `files` as its files. It
/// runs [`destinations`] before it makes the scratch directory.
fn built_from(case: &Object, files: &[(Vec<u8>, Vec<u8>)]) -> Built {
    destinations(case, files);
    let Some(Value::String(tree)) = case.get("tree") else {
        panic!("tree is a text");
    };
    let Some(Value::Object(links)) = case.get("links") else {
        panic!("links is an object");
    };
    let scratch = Scratch::new("gates");
    let root = scratch.0.join(os(&bytes(tree)));
    fs::create_dir(&root).expect("the tree is made");
    let tools = replay(&scratch.0);
    let place = |path: &[u8]| {
        let place = match path.strip_prefix(b"<above>/") {
            Some(rest) => scratch.0.join(os(rest)),
            None => root.join(os(path)),
        };
        fs::create_dir_all(place.parent().expect("a file has a directory"))
            .expect("its directory is made");
        place
    };
    for (path, data) in files {
        fs::write(place(path), data).expect("the file is written");
    }
    for (link, target) in links.iter() {
        let Value::String(target) = target else {
            panic!("a link's target is a text");
        };
        symlink(os(&bytes(target)), place(&bytes(link))).expect("the link is made");
    }
    if !matches!(case.get("bare"), Some(Value::Bool(true))) {
        git(&root, &["init", "--quiet"]);
        let untracked = paths(case, "untracked");
        let mut added: Vec<Vec<u8>> = files.iter().map(|(path, _)| path.clone()).collect();
        added.extend(links.iter().map(|(link, _)| bytes(link)));
        added.retain(|path| !untracked.contains(path) && !path.starts_with(b"<above>/"));
        let add: Vec<PathBuf> = ["add", "--"]
            .map(PathBuf::from)
            .into_iter()
            .chain(added.iter().map(|path| os(path)))
            .collect();
        let done = output(&root, &environ(), &add);
        assert!(
            done.status.success(),
            "git add: {}",
            String::from_utf8_lossy(&done.stderr)
        );
    }
    for path in paths(case, "dirs") {
        let place = root.join(os(&path));
        fs::remove_file(&place).expect("the file is removed");
        fs::create_dir(&place).expect("the directory is made");
    }
    for path in paths(case, "gone") {
        fs::remove_file(root.join(os(&path))).expect("the file is removed");
    }
    for (path, mode) in modes(case) {
        fs::set_permissions(root.join(os(&path)), fs::Permissions::from_mode(mode))
            .expect("the mode is set");
    }
    let mut sources = sources(&root).with_cargo(tools.into_os_string());
    if let Some(Value::Integer(limit)) = case.get("limit") {
        sources = sources.with_blob_limit(limit.to_string().parse().expect("a limit fits"));
    }
    let Some(Value::String(target)) = case.get("target") else {
        panic!("target is a text");
    };
    let decoded = Text::from_os(os(&bytes(target)).as_os_str());
    let spelled = (decoded != *target).then(|| text!(&root, "/", target));
    let target = match bytes(target).strip_prefix(b"<above>/") {
        Some(rest) => scratch.0.join(os(rest)),
        None => root.join(os(&bytes(target))),
    };
    Built {
        scratch,
        root,
        sources,
        target,
        spelled,
    }
}

fn modes(case: &Object) -> Vec<(Vec<u8>, u32)> {
    let Some(Value::Object(modes)) = case.get("modes") else {
        panic!("modes is an object");
    };
    modes
        .iter()
        .map(|(path, mode)| match mode {
            Value::Integer(mode) => (bytes(path), mode.to_string().parse().expect("a mode fits")),
            other => panic!("a mode is an integer, not {other:?}"),
        })
        .collect()
}

fn recorded_files(name: &str) -> Vec<(Vec<u8>, Vec<u8>)> {
    let Some(Value::Array(files)) = spec(name).get("files") else {
        panic!("files is an array");
    };
    files
        .iter()
        .map(|file| match file {
            Value::Array(pair) => match &pair[..] {
                [Value::String(path), data] => (bytes(path), content(data)),
                other => panic!("a file is a path and its content, not {other:?}"),
            },
            other => panic!("a file is an array, not {other:?}"),
        })
        .collect()
}

fn position(bytes: &[u8], needle: &[u8]) -> Option<usize> {
    bytes
        .windows(needle.len())
        .position(|window| window == needle)
}

/// `unrooted` writes `<root>` in the place of `root` in `sentence`. Inside a path that
/// [`Text::repr`] rendered, it takes the root as `repr` escapes it and writes the path's two
/// quotes as apostrophes, so the result is the sentence of a root that needs no escape.
fn unrooted(sentence: &Text, root: &Text) -> Text {
    let token = Text::from("<root>");
    let quoted = root.repr();
    let (quote, inner) = (&quoted[..1], &quoted[1..quoted.len() - 1]);
    if quote == "'" && *root == inner {
        return sentence.replace(root, &token);
    }
    let open = Text::from(format!("{quote}{inner}"));
    let bytes = sentence.as_bytes();
    let mut plain = Text::new();
    let mut at = 0;
    while let Some(found) = position(&bytes[at..], open.as_bytes()) {
        let start = at + found;
        plain.push_range(sentence, at..start);
        plain.push_str("'<root>");
        let rest = start + open.as_bytes().len();
        let close = position(&bytes[rest..], quote.as_bytes())
            .expect("a rendered path closes its quote")
            + rest;
        plain.push_range(sentence, rest..close);
        plain.push_str("'");
        at = close + 1;
    }
    plain.push_range(sentence, at..bytes.len());
    plain.replace(root, &token)
}

fn outcome(found: Result<bool, Refusal>, root: &Path) -> Outcome {
    match found {
        Ok(gated) => Outcome::Value(gated),
        Err(refusal) => {
            let shown = Text::from_os(root.as_os_str());
            let sentence = unrooted(refusal.sentence(), &shown);
            match refusal.kind() {
                Kind::Refused => Outcome::Refused(sentence),
                Kind::Fault => Outcome::Raises(sentence),
            }
        }
    }
}

#[test]
fn a_root_whose_name_holds_quotes_gives_the_sentence_of_a_plain_root() {
    let recorded = recorded_answer("manifest_over_limit");
    assert_eq!(
        recorded,
        refused(
            "its manifest Cargo.toml: manifest PosixPath('<root>/Cargo.toml') exceeds 10 bytes"
        )
    );
    for root in [
        "/scratch/plain/tree",
        "/scratch/o'brien/tree",
        "/scratch/a \"quoted\" name/tree",
        "/scratch/it's \"q\\u/tree",
    ] {
        let path = Text::from(format!("{root}/Cargo.toml"));
        let refusal = Refusal::refused(text!(
            "its manifest Cargo.toml: manifest PosixPath(",
            path.repr(),
            ") exceeds 10 bytes"
        ));
        assert_eq!(outcome(Err(refusal), Path::new(root)), recorded, "{root}");
        let bare = Refusal::fault(text!(path, ": gone"));
        assert_eq!(
            outcome(Err(bare), Path::new(root)),
            Outcome::Raises(Text::from("<root>/Cargo.toml: gone")),
            "{root}"
        );
    }
}

struct Walked {
    found: Outcome,
    listed: Vec<String>,
    read: Vec<(Text, Text)>,
}

fn shown(found: Outcome, lister: &Path) -> Outcome {
    let lister = Text::from_os(lister.as_os_str());
    let token = Text::from("<lister>");
    match found {
        Outcome::Refused(sentence) => Outcome::Refused(sentence.replace(&lister, &token)),
        Outcome::Raises(sentence) => Outcome::Raises(sentence.replace(&lister, &token)),
        value => value,
    }
}

/// `traced` puts the walks under `root` under trace until [`reads_of`] takes their reads.
fn traced(root: &Path) {
    READS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(root.to_path_buf(), Vec::new());
}

/// `reads_of` ends the trace of `root` that [`traced`] began and returns its reads in order, each
/// as its path under `<root>` and what the read names.
fn reads_of(root: &Path) -> Vec<(Text, Text)> {
    let shown = Text::from_os(root.as_os_str());
    let reads = READS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(root)
        .expect("the root stands under trace");
    reads
        .into_iter()
        .map(|(path, what)| {
            let path = Text::from_os(path.as_os_str()).replace(&shown, &Text::from("<root>"));
            (path, Text::from(what))
        })
        .collect()
}

fn walked(name: &str, files: &[(Vec<u8>, Vec<u8>)], rows: &[(&[u8], &str)]) -> Walked {
    let mut built = built(name, files);
    traced(&built.root);
    for (source, reply) in rows {
        let digest = hexdigest(source);
        fs::write(built.scratch.0.join("rust").join(digest), reply).expect("the reply is written");
    }
    let found = built.gated();
    let found = shown(
        outcome(found, &built.root),
        &built.scratch.0.join("rust/replay"),
    );
    for (path, _) in modes(spec(name)) {
        fs::set_permissions(
            built.root.join(os(&path)),
            fs::Permissions::from_mode(0o700),
        )
        .expect("the mode is restored");
    }
    let listed = starts(&built.scratch.0.join("rust/listed.log"));
    let read = reads_of(&built.root);
    drop(built.scratch);
    Walked {
        found,
        listed,
        read,
    }
}

/// `Moved` describes a case whose answer or reads differ from the recording because the walk keeps
/// the first refusal above a file that declares its target and reads on. The recording holds a
/// run in which that refusal ends the walk that met it; the row gives the answer and the reads of
/// the walk that reads on. `value` is the walk's answer, and `None` where the
/// recorded answer stands. `reads` names each read in order by its path below the root, a manifest's
/// with `=manifest` behind it. `why` says what moved the case.
struct Moved {
    name: &'static str,
    value: Option<bool>,
    reads: &'static str,
    why: &'static str,
}

const MOVED: [Moved; 16] = [
    Moved {
        name: "parent_within_limit",
        value: None,
        reads: "src/lib.rs src/lib.rs",
        why: "`src/lib.rs` is declared by no file. The walk keeps that refusal and reads the files beside `src/a.rs`, `src/lib.rs` among them, ahead of giving it.",
    },
    Moved {
        name: "met_again_broken",
        value: None,
        reads: "d/main.rs d/main.rs",
        why: "`d/main.rs` is declared by no file but the target. The walk keeps that refusal and reads `d/main.rs` again as a file beside `d/lib.rs`.",
    },
    Moved {
        name: "met_again",
        value: None,
        reads: "d/main.rs d/main.rs",
        why: "`d/main.rs` is declared by no file but the target. The walk keeps that refusal and reads `d/main.rs` again as a file beside `d/lib.rs`.",
    },
    Moved {
        name: "met_again_beside",
        value: None,
        reads: "x/a/lib.rs x/a/lib.rs x/a/w.rs x/a/y.rs x/a/lib.rs x/a/w.rs x/a/lib.rs x/a/w.rs",
        why: "The walk keeps the refusal of `x/a/lib.rs` and reads the files beside `x/a/main.rs` behind it.",
    },
    Moved {
        name: "met_again_beside_refused",
        value: None,
        reads: "x/a/lib.rs x/a/lib.rs x/a/y.rs x/a/lib.rs x/a/lib.rs",
        why: "The walk keeps the refusal of `x/a/lib.rs` and reads the files beside `x/a/main.rs` behind it.",
    },
    Moved {
        name: "later_parent_walked",
        value: Some(false),
        reads: "src/lib.rs Cargo.toml=manifest src/main.rs Cargo.toml=manifest src/lib.rs src/lib.rs",
        why: "`src/main.rs` is declared by no file and its refusal is kept. The ungated `mod a;` of `src/lib.rs`, a crate root, places `src/a.rs`, so the answer is ungated; the reads stand.",
    },
    Moved {
        name: "met_again_third_visit",
        value: None,
        reads: "x/a/lib.rs x/a/lib.rs x/a/w.rs x/a/y.rs x/a/lib.rs x/a/w.rs x/a/z.rs x/a/lib.rs x/a/w.rs x/a/z.rs x/a/z.rs x/a/lib.rs x/a/w.rs x/a/y.rs x/a/lib.rs x/a/w.rs x/a/y.rs",
        why: "Each walk above a file beside the target keeps the refusal of `x/a/lib.rs` and reads the files beside its own target behind it.",
    },
    Moved {
        name: "met_again_behind_refused",
        value: None,
        reads: "d/lib.rs d/main.rs d/bad.rs d/c.rs d/lib.rs d/main.rs d/bad.rs d/bad.rs d/main.rs d/main.rs d/bad.rs d/lib.rs d/main.rs d/lib.rs d/main.rs",
        why: "Each walk keeps the refusal of an undeclared file above and reads the files beside its own target behind it, `d/bad.rs` among them.",
    },
    Moved {
        name: "ring",
        value: None,
        reads: "scratch/lib.rs scratch/lib.rs",
        why: "The walk keeps the refusal of `scratch/lib.rs` and reads it again as a file beside `scratch/main.rs`.",
    },
    Moved {
        name: "ring_without_lib_line",
        value: None,
        reads: "scratch/lib.rs scratch/lib.rs",
        why: "The walk keeps the refusal of `scratch/lib.rs` and reads it again as a file beside `scratch/main.rs`.",
    },
    Moved {
        name: "refused_beside_then_walk_above",
        value: None,
        reads: "p/d.rs p/d/bad.rs p/d/c.rs p/d.rs p/lib.rs p/lib.rs p/d/bad.rs",
        why: "The walk above `p/d/c.rs` keeps the refusal of `p/lib.rs` and reads the files beside `p/d.rs` and `p/d/c.rs` behind it.",
    },
    Moved {
        name: "ring_then_plain_directory_file",
        value: None,
        reads: "d/lib.rs d.rs d.rs d/lib.rs",
        why: "The walk above `d/lib.rs` keeps the refusal of `d.rs` and reads the files beside `d/lib.rs` and `d/main.rs` behind it.",
    },
    Moved {
        name: "ring_with_leaf_from_main",
        value: None,
        reads: "scratch/lib.rs scratch/leaf.rs scratch/leaf.rs scratch/lib.rs",
        why: "The walk keeps the refusal of `scratch/lib.rs` and reads the files beside `scratch/main.rs` behind it.",
    },
    Moved {
        name: "ring_with_leaf_from_leaf",
        value: None,
        reads: "scratch/lib.rs scratch/main.rs scratch/main.rs scratch/main.rs scratch/lib.rs scratch/main.rs",
        why: "The walks above `scratch/lib.rs` and `scratch/main.rs` each keep a refusal and read the files beside their targets behind it.",
    },
    Moved {
        name: "exclusive_cfg_chain_with_refused_walk",
        value: Some(false),
        reads: "src/a/main.rs src/a.rs src/a.rs src/lib.rs Cargo.toml=manifest",
        why: "`src/a/main.rs` is declared by no file and its refusal is kept. The ungated `mod x;` of `src/a.rs`, which the ungated `mod a;` of the crate root `src/lib.rs` declares, places `src/a/x.rs`, so the answer is ungated.",
    },
    Moved {
        name: "parent_of_declaring_file_refused_with_ungated_parent",
        value: Some(false),
        reads: "src/bin/tool/mod.rs src/bin.rs src/bin/tool/main.rs Cargo.toml=manifest",
        why: "The lister refuses `src/bin.rs`, the file above `src/bin/tool/mod.rs`, and the walk keeps that refusal of the walk above `src/bin/tool/mod.rs`. The ungated `mod a;` of the crate root `src/bin/tool/main.rs` places `src/bin/tool/a.rs`, so the answer is ungated.",
    },
];

/// The files whose sources a case of [`MOVED`] lists behind the recorded ones, in the order of
/// their first listing.
const LISTED_BEHIND: [(&str, &[&str]); 1] =
    [("exclusive_cfg_chain_with_refused_walk", &["src/lib.rs"])];

fn moved(name: &str) -> Option<&'static Moved> {
    MOVED.iter().find(|moved| moved.name == name)
}

impl Moved {
    fn reads(&self) -> Vec<(Text, Text)> {
        self.reads
            .split(' ')
            .map(|read| {
                let (path, what) = read.split_once('=').unwrap_or((read, "source"));
                (text!("<root>/", path), Text::from(what))
            })
            .collect()
    }
}

/// The answer `name` gives: the one its row of [`MOVED`] states, or else the recorded one.
fn expected(name: &str) -> Outcome {
    if let Some(value) = moved(name).and_then(|moved| moved.value) {
        return Outcome::Value(value);
    }
    recorded_answer(name)
}

fn recorded_answer(name: &str) -> Outcome {
    let Some(Value::Object(expected)) = spec(name).get("expected") else {
        panic!("expected is an object");
    };
    recorded_outcome(expected)
}

/// The reads `name` makes: those its row of [`MOVED`] states, or else the recorded ones.
fn stated_reads(name: &str) -> Vec<(Text, Text)> {
    moved(name).map_or_else(|| recorded_reads(name), Moved::reads)
}

fn recorded_outcome(expected: &Object) -> Outcome {
    match (
        expected.get("value"),
        expected.get("refused"),
        expected.get("raises"),
    ) {
        (Some(Value::Bool(gated)), None, None) => Outcome::Value(*gated),
        (None, Some(Value::String(sentence)), None) => Outcome::Refused(sentence.clone()),
        (None, None, Some(Value::String(class))) => Outcome::Raises(class.clone()),
        other => panic!("an expected value, refusal or class, not {other:?}"),
    }
}

fn listed(name: &str) -> Vec<String> {
    let Some(Value::Array(digests)) = spec(name).get("listed") else {
        panic!("listed is an array");
    };
    digests
        .iter()
        .map(|digest| match digest {
            Value::String(digest) => digest.to_str().expect("a digest is ASCII").to_owned(),
            other => panic!("a digest is a text, not {other:?}"),
        })
        .collect()
}

fn recorded_reads(name: &str) -> Vec<(Text, Text)> {
    let Some(Value::Array(reads)) = spec(name).get("read") else {
        panic!("read is an array");
    };
    reads
        .iter()
        .map(|read| match read {
            Value::Array(pair) => match &pair[..] {
                [Value::String(path), Value::String(what)] => (path.clone(), what.clone()),
                other => panic!("a read is a path and its role, not {other:?}"),
            },
            other => panic!("a read is an array, not {other:?}"),
        })
        .collect()
}

fn first(mut listed: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    listed.retain(|digest| seen.insert(digest.clone()));
    listed
}

fn content_of<'f>(files: &'f [(Vec<u8>, Vec<u8>)], path: &str) -> &'f [u8] {
    match files.iter().find(|(file, _)| file == path.as_bytes()) {
        Some((_, content)) => content,
        None => panic!("the tree holds {path}"),
    }
}

/// `stated_listing` returns the recorded digests of `name`, then the digest of the source in
/// `files` of each path in the matching row of [`LISTED_BEHIND`].
fn stated_listing(name: &str, files: &[(Vec<u8>, Vec<u8>)]) -> Vec<String> {
    let mut digests = listed(name);
    let behind = LISTED_BEHIND.iter().find(|(case, _)| *case == name);
    for path in behind.map_or(&[][..], |(_, paths)| paths) {
        digests.push(hexdigest(content_of(files, path)));
    }
    digests
}

fn differing(name: &str) -> Outcome {
    let files = recorded_files(name);
    let walked = walked(name, &files, &[]);
    assert_eq!(
        first(walked.listed),
        stated_listing(name, &files),
        "the sources {name} lists"
    );
    assert_eq!(walked.read, stated_reads(name), "the files {name} reads");
    walked.found
}

fn agreed(name: &str) -> Outcome {
    let expected = expected(name);
    assert_eq!(differing(name), expected, "{name}");
    expected
}

fn contrast(changed: &str, taken: &str) {
    assert_ne!(agreed(changed), agreed(taken), "{changed} beside {taken}");
}

fn refused(sentence: &str) -> Outcome {
    Outcome::Refused(Text::from(sentence))
}

/// The rows whose recorded answer differs from the walk's. For `parent_lossy` the walk refuses the
/// parent module `src/lib.rs` because its bytes are invalid UTF-8, while the row records `false`.
const DIFFERENCES: [&str; 5] = [
    "not_below_root",
    "parent_unsearchable",
    "name_too_long",
    "unassigned_directory",
    "parent_lossy",
];

#[test]
fn every_recorded_case_outside_the_stated_differences_gives_the_recorded_answer() {
    let Value::Array(cases) = recorded("parent_gates") else {
        panic!("the recorded cases are an array");
    };
    let mut agreeing = 0;
    for case in cases {
        let Value::Object(case) = case else {
            panic!("a recorded case is an object");
        };
        let Some(Value::String(name)) = case.get("name") else {
            panic!("a recorded case is named");
        };
        let name = name.to_str().expect("a name is UTF-8");
        if !DIFFERENCES.contains(&name) && moved(name).is_none() {
            agreed(name);
            agreeing += 1;
        }
    }
    assert_eq!(agreeing, cases.len() - DIFFERENCES.len() - MOVED.len());
}

/// Each case of [`MOVED`] is a recorded case, differs from the recorded file in its answer or in
/// its reads, and gives the answer and the reads its row states.
#[test]
fn each_case_the_kept_refusal_moves_gives_its_stated_answer_and_reads() {
    for row in &MOVED {
        let answer = expected(row.name);
        assert!(
            answer != recorded_answer(row.name) || row.reads() != recorded_reads(row.name),
            "{} stands as recorded",
            row.name
        );
        assert_eq!(differing(row.name), answer, "{}: {}", row.name, row.why);
    }
    for (name, _) in &LISTED_BEHIND {
        assert!(moved(name).is_some(), "{name} is a row of MOVED");
    }
}

/// The lister's rows for each source of the trees of
/// [`a_line_that_places_a_file_decides_beside_a_file_above_that_no_file_declares`].
const PLACING_ROWS: [(&[u8], &str); 11] = [
    (b"pub mod part;\n", "production\tmodule\tpub mod part\n"),
    (b"mod part;\n", "production\tmodule\tmod part\n"),
    (b"pub fn real() {}\n", "production\titem\tpub fn real\n"),
    (b"pub mod main;\n", "production\tmodule\tpub mod main\n"),
    (b"pub mod sub;\n", "production\tmodule\tpub mod sub\n"),
    (
        b"mod lib;\npub fn real() {}\n",
        "production\tmodule\tmod lib\nproduction\titem\tpub fn real\n",
    ),
    (b"mod main;\n", "production\tmodule\tmod main\n"),
    (b"pub mod other;\n", "production\tmodule\tpub mod other\n"),
    (
        b"#[path = \"part.rs\"]\nmod p;\n",
        "production\titem\tmod p\nproduction\tpath\tmod p = part.rs\n",
    ),
    (b"#[cfg(test)]\nmod part;\n", "gated\tmodule\tmod part\n"),
    (
        b"#[cfg(test)]\npub mod main;\n",
        "gated\tmodule\tpub mod main\n",
    ),
];

/// The answer of the walk for `target` in a tracked tree of `files`, with the lister's replies of
/// [`PLACING_ROWS`].
fn placed(files: &[(&str, &str)], target: &str) -> Outcome {
    let files: Vec<(Vec<u8>, Vec<u8>)> = files
        .iter()
        .map(|(path, content)| (path.as_bytes().to_vec(), content.as_bytes().to_vec()))
        .collect();
    let mut built = built("plain_line", &files);
    for (source, reply) in PLACING_ROWS {
        let digest = hexdigest(String::from_utf8_lossy(source).as_bytes());
        fs::write(built.scratch.0.join("rust").join(digest), reply).expect("the reply is written");
    }
    built.target = built.root.join(target);
    let found = built.gated();
    shown(
        outcome(found, &built.root),
        &built.scratch.0.join("rust/replay"),
    )
}

/// A file above the target that no file declares places nothing, and an ungated `mod` line of
/// another file above it places the target all the same, whichever of the two is read first:
/// `src/main.rs` without `autobins` behind the library root, and `src/sub/lib.rs`, which the target
/// itself declares, ahead of `src/sub.rs`. The refusal of the undeclared file is kept past the files
/// of the target's directory too: an ungated `#[path]` line of `src/other.rs`, which the library
/// root places, places the target. Where the other file gates its line, no line places the target,
/// and the refusal of the undeclared file stands. Of two undeclared files, the first read refuses
/// the target.
#[test]
fn a_line_that_places_a_file_decides_beside_a_file_above_that_no_file_declares() {
    let package = "[package]\nautobins = false\n";
    let part = [
        ("src/main.rs", "mod part;\n"),
        ("src/part.rs", "pub fn real() {}\n"),
    ];
    let sub = [
        ("Cargo.toml", ""),
        ("src/lib.rs", "pub mod sub;\n"),
        ("src/sub/main.rs", "mod lib;\npub fn real() {}\n"),
        ("src/sub/lib.rs", "mod main;\n"),
    ];
    let binary = refused("no `mod main;` line in src/lib.rs declares src/main.rs");
    let ring =
        refused("no `mod lib;` line in src/sub/main.rs or src/sub.rs declares src/sub/lib.rs");
    let first = refused("no `mod lib;` line in src/two/main.rs declares src/two/lib.rs");
    let with = |head: &[(&'static str, &'static str)], rest: &[(&'static str, &'static str)]| {
        [head, rest].concat()
    };
    let rows = [
        (
            with(
                &[("Cargo.toml", package), ("src/lib.rs", "pub mod part;\n")],
                &part,
            ),
            "src/part.rs",
            Outcome::Value(false),
        ),
        (
            with(&[("src/sub.rs", "pub mod main;\n")], &sub),
            "src/sub/main.rs",
            Outcome::Value(false),
        ),
        (
            with(
                &[
                    ("Cargo.toml", package),
                    ("src/lib.rs", "pub mod other;\n"),
                    ("src/other.rs", "#[path = \"part.rs\"]\nmod p;\n"),
                ],
                &part,
            ),
            "src/part.rs",
            Outcome::Value(false),
        ),
        (
            with(
                &[
                    ("Cargo.toml", package),
                    ("src/lib.rs", "#[cfg(test)]\nmod part;\n"),
                ],
                &part,
            ),
            "src/part.rs",
            binary,
        ),
        (
            with(&[("src/sub.rs", "#[cfg(test)]\npub mod main;\n")], &sub),
            "src/sub/main.rs",
            ring,
        ),
        (
            vec![
                ("Cargo.toml", ""),
                ("src/two/lib.rs", "mod part;\n"),
                ("src/two/main.rs", "mod part;\n"),
                ("src/two/part.rs", "pub fn real() {}\n"),
            ],
            "src/two/part.rs",
            first,
        ),
    ];
    for (files, target, expected) in rows {
        assert_eq!(placed(&files, target), expected, "{target} in {files:?}");
    }
}

#[test]
fn each_crate_root_answers_ungated_where_its_manifest_leaves_it_in_place() {
    contrast("lib_root", "lib_moved");
    contrast("main_root", "main_no_autobins");
    contrast("bin_file", "bin_file_no_autobins");
    contrast("bin_main", "bin_main_no_autobins");
    assert_eq!(agreed("main_own_name"), Outcome::Value(false));
    assert_ne!(agreed("lib_named_elsewhere"), Outcome::Value(false));
}

#[test]
fn a_dot_named_file_of_src_bin_is_a_root_only_where_a_binary_names_its_path() {
    contrast("bin_dot", "bin_dot_named");
    contrast("bin_dot_by_name", "bin_dot_named");
}

#[test]
fn a_named_binary_is_a_root_where_one_tracked_file_alone_matches_its_name() {
    contrast("bin_by_name_two", "bin_by_name_one");
    contrast("bin_by_name_two", "bin_by_name_untracked_second");
}

/// Each manifest turns automatic discovery off and names its binary without a `path`. Each row
/// covers both tracking conditions for the two matching files: when Git tracks only one, that file
/// answers ungated, and the walk gives the untracked file the same refusal it gets when both files
/// are tracked.
#[test]
fn with_autobins_off_an_inferred_place_is_a_root_only_where_it_is_the_one_tracked_place() {
    let above = |path: &str| {
        refused(&format!(
            "no file above {path} declares it, and it is no crate root"
        ))
    };
    let directory = refused("no `mod main;` line in src/bin/tool.rs declares src/bin/tool/main.rs");
    for (tracked, on_disk, both, refusal) in [
        (
            "inferred_tool_tracked",
            "inferred_tool_on_disk",
            "inferred_tool_both_main",
            directory,
        ),
        (
            "inferred_tool_main_tracked",
            "inferred_tool_main_on_disk",
            "inferred_tool_both_file",
            above("src/bin/tool.rs"),
        ),
        (
            "inferred_own_bin_tracked",
            "inferred_own_bin_on_disk",
            "inferred_own_both_main",
            above("src/main.rs"),
        ),
        (
            "inferred_own_main_tracked",
            "inferred_own_main_on_disk",
            "inferred_own_both_bin",
            above("src/bin/x.rs"),
        ),
    ] {
        assert_eq!(agreed(tracked), Outcome::Value(false), "{tracked}");
        assert_eq!(agreed(on_disk), refusal, "{on_disk}");
        assert_eq!(agreed(both), refusal, "{both}");
    }
    assert_eq!(
        agreed("inferred_tool_none_tracked"),
        above("src/bin/tool.rs")
    );
}

/// `src/main.rs` and `src/bin/x/main.rs` share a file name. `src/main.rs` is a root when Git tracks
/// it alone, and is refused when Git tracks `src/bin/x/main.rs` alone.
#[test]
fn a_tracked_place_is_counted_in_its_own_directory() {
    assert_eq!(agreed("inferred_same_name_tracked"), Outcome::Value(false));
    assert_eq!(
        agreed("inferred_same_name_other_tracked"),
        refused("no file above src/main.rs declares it, and it is no crate root")
    );
}

#[test]
fn a_package_that_is_no_table_leaves_no_binary_found_by_itself() {
    let undeclared = refused("no `mod main;` line in src/lib.rs declares src/main.rs");
    for kind in ["package_integer", "package_text", "package_array"] {
        assert_eq!(agreed(&format!("{kind}_main")), undeclared, "{kind}");
        assert_eq!(
            agreed(&format!("{kind}_bin_file")),
            refused("no file above src/bin/tool.rs declares it, and it is no crate root"),
            "{kind}"
        );
    }
    assert_eq!(agreed("package_absent_main"), Outcome::Value(false));
    assert_eq!(agreed("package_absent_bin_file"), Outcome::Value(false));
    assert_eq!(agreed("package_array_true_main"), undeclared);
    assert_eq!(agreed("package_table_true_main"), Outcome::Value(false));
    assert_eq!(
        agreed("package_integer_bin_file_named"),
        Outcome::Value(false)
    );
}

#[test]
fn a_binary_s_path_names_its_root_in_any_spelling() {
    contrast("bin_path_other", "bin_path_spelled");
}

#[test]
fn an_untracked_linked_or_directory_manifest_gives_no_root() {
    for name in ["manifest_untracked", "manifest_link", "manifest_directory"] {
        contrast(name, "lib_root");
    }
}

#[test]
fn a_manifest_over_the_read_limit_is_refused_with_its_place() {
    contrast("manifest_over_limit", "lib_root");
    assert_eq!(
        agreed("manifest_over_limit"),
        refused(
            "its manifest Cargo.toml: manifest PosixPath('<root>/Cargo.toml') exceeds 10 bytes"
        )
    );
    assert_eq!(agreed("manifest_lossy"), Outcome::Value(false));
}

#[test]
fn a_manifest_is_read_in_the_three_directories_above_the_target_s_alone() {
    contrast("manifest_fourth_above", "manifest_third_above");
}

#[test]
fn a_file_with_no_file_above_is_a_root_where_its_module_directory_holds_a_manifest() {
    contrast("no_file_above", "manifest_in_module_directory");
    contrast("no_manifest_beside", "manifest_beside");
}

#[test]
fn a_module_is_declared_by_mod_rs_the_directory_s_file_and_a_raw_identifier() {
    contrast("mod_rs", "mod_rs_gated");
    assert_eq!(agreed("directory_file"), Outcome::Value(false));
    assert_eq!(agreed("raw_identifier"), Outcome::Value(false));
    assert_eq!(agreed("public_line"), Outcome::Value(false));
}

#[test]
fn a_gated_line_or_a_gated_ancestor_gates_the_module() {
    contrast("gated_line", "plain_line");
    contrast("gated_ancestor", "directory_file");
}

#[test]
fn a_module_is_gated_only_where_every_declaring_line_gates_it() {
    contrast("two_lines_one_gated", "two_lines_both_gated");
}

#[test]
fn an_untracked_or_linked_file_above_declares_nothing() {
    contrast("parent_untracked", "plain_line");
    contrast("parent_link", "plain_line");
}

#[test]
fn a_file_above_that_cannot_be_read_or_listed_is_refused_with_its_place() {
    contrast("parent_over_limit", "parent_within_limit");
    contrast("parent_refused", "parent_within_limit");
}

/// A fault of a read above the target returns from the walk's wrapper as it came, with nothing
/// asked of the allocator. Under a limit that refuses every request, the worded fault of a refused
/// reservation and the marked fault each come back, for a file below the root and for the root
/// itself. A wrapper that looked up the place ahead of the fault's arm would end the test
/// executable at the join of the place's parts, and for the root at its `.`. A refusal of the
/// refused kind takes the prefix and the place.
#[test]
fn a_fault_returns_from_the_walk_s_wrapper_with_no_lookup_of_its_place() {
    let mut sources = sources(Path::new("/top"));
    let walk = Walk {
        sources: &mut sources,
        listed: std::sync::Arc::new(Tracked::new()),
        root: Place::new(&Text::from("/top")),
    };
    let below = Place::new(&Text::from("/top/crates/x/src/lib.rs"));
    let worded = Refusal::unreserved(try_text!(
        "source PosixPath('/top/crates/x/src/lib.rs') cannot be read: the bytes do not fit in \
         memory"
    ));
    assert!(!worded.is_unfit() && worded.found_no_room());
    for place in [&below, &walk.root] {
        for fault in [worded.clone(), Refusal::unfit()] {
            let kept = fault.clone();
            let wrapped = || walk.wrapped("its parent module ", place, fault);
            assert_eq!(limited(0, || asked(wrapped)), (kept, 0));
        }
    }
    let refused = Refusal::refused(Text::from("the bytes are not UTF-8 from byte 3"));
    assert_eq!(
        walk.wrapped("its parent module ", &below, refused),
        Refusal::refused(Text::from(
            "its parent module crates/x/src/lib.rs: the bytes are not UTF-8 from byte 3"
        ))
    );
}

#[test]
fn files_above_that_hold_no_declaring_line_are_refused_by_name() {
    contrast("no_line", "plain_line");
    assert_eq!(
        agreed("no_line_two_parents"),
        refused("no `mod a;` line in src/lib.rs or src/main.rs declares src/a.rs")
    );
}

#[test]
fn a_listing_refused_ahead_of_the_walk_is_the_answer() {
    contrast("no_repository", "lib_root");
}

#[test]
fn a_path_line_beside_the_target_places_it_in_either_spelling() {
    contrast("path_gated", "path_production");
    contrast("path_spelled", "path_spelled_production");
    contrast("path_other_file", "path_gated");
}

#[test]
fn a_target_named_mod_rs_is_placed_by_no_path_line() {
    contrast("path_beside_mod_rs", "path_beside_named");
}

#[test]
fn a_file_beside_is_read_only_where_it_is_tracked_and_a_regular_file() {
    for name in [
        "beside_untracked",
        "beside_link",
        "beside_directory",
        "beside_gone",
    ] {
        contrast(name, "beside_tracked");
    }
}

#[test]
fn a_file_beside_that_no_line_places_keeps_its_refusal_for_the_end() {
    contrast("beside_production", "beside_placed");
    assert_eq!(
        agreed("beside_production"),
        refused("no `mod side;` line in src/lib.rs declares src/side.rs")
    );
}

#[test]
fn a_file_beside_that_the_walk_came_through_is_passed_over() {
    assert_eq!(
        agreed("beside_walked"),
        refused("no `mod y;` line in src/lib.rs declares src/y.rs")
    );
}

#[test]
fn a_refused_file_beside_is_raised_only_where_no_line_answers_ungated() {
    contrast("beside_refused", "beside_refused_then_placed");
    assert_eq!(
        agreed("beside_refused_then_gated"),
        agreed("beside_refused")
    );
}

#[test]
fn the_files_beside_are_read_in_code_point_order_of_their_names() {
    let byte = Text::from_os(std::ffi::OsStr::from_bytes(b"\xff"));
    let sentence = crate::text::text!(
        "its parent module src/",
        byte,
        ".rs: source-anchors: the source does not parse as Rust: cannot parse string into token stream"
    );
    assert_eq!(agreed("beside_two_refused"), Outcome::Refused(sentence));
}

#[test]
fn a_file_beside_over_the_read_limit_is_refused_with_its_place() {
    contrast("beside_over_limit", "beside_within_limit");
}

#[test]
fn a_file_beside_with_no_match_of_pathed_is_never_listed() {
    assert_eq!(agreed("beside_unlisted"), Outcome::Value(true));
    assert_eq!(listed("beside_unlisted").len(), 1);
}

#[test]
fn a_letter_assigned_after_unicode_13_is_no_word_character_of_a_path_line() {
    assert_eq!(
        agreed("beside_later_letter"),
        refused("no `mod helper;` line in src/lib.rs declares src/helper.rs")
    );
    assert_eq!(agreed("beside_later_letter_ascii"), Outcome::Value(true));
}

/// The recorded bytes decode to the recorded text with the recorded count of U+FFFD. `src/lib.rs` of
/// the row `parent_lossy` holds those bytes from its byte 10. The row records the value `false` for
/// its tree, but the walk refuses the parent module: the walk stops after reading only
/// `src/lib.rs`, before the lister starts. With the bytes of `src/lib.rs` replaced by their decoded
/// text, the walk gives the row's value, listing and reads. The offset counts bytes from the start
/// of the file: the row's bytes give byte 10, a two-byte character ahead of a sequence cut short by
/// the file's end gives byte 12, and a byte order mark ahead of the byte 0xFF gives byte 3.
#[test]
fn a_file_above_that_is_not_utf_8_is_refused_and_its_tree_with_the_decoded_text_answers() {
    let Value::Object(lossy) = recorded("lossy") else {
        panic!("the recorded decoding is an object");
    };
    let raw = content(recorded("lossy"));
    let decoded = String::from_utf8_lossy(&raw);
    let Some(count) = lossy.get("replacements") else {
        panic!("the count is recorded");
    };
    assert_eq!(
        Value::Integer(decoded.matches('\u{fffd}').count().into()),
        *count
    );
    assert_eq!(
        Some(&Value::String(Text::from(decoded.into_owned()))),
        lossy.get("text")
    );
    let name = "parent_lossy";
    assert_eq!(expected(name), Outcome::Value(false));
    let files = recorded_files(name);
    let parent = (
        b"src/lib.rs".to_vec(),
        [&b"mod a;\n// "[..], &raw, b"\n"].concat(),
    );
    assert_eq!(files[1], parent);
    let only_parent = [(Text::from("<root>/src/lib.rs"), Text::from("source"))];
    let mut replaced = files.clone();
    replaced[1].1 = String::from_utf8_lossy(&parent.1).into_owned().into_bytes();
    assert_ne!(replaced[1], parent);
    let control = walked(name, &replaced, &[]);
    assert_eq!(control.found, Outcome::Value(false));
    assert_eq!(control.listed, listed(name));
    assert_eq!(listed(name).len(), 1);
    assert_eq!(control.read, recorded_reads(name));
    for (content, offset) in [
        (&parent.1[..], 10),
        (&b"mod a;\n// \xc3\xa9\xe2\x82"[..], 12),
        (&b"\xef\xbb\xbf\xff"[..], 3),
    ] {
        let mut cut = files.clone();
        cut[1].1 = content.to_vec();
        let refusal = walked(name, &cut, &[]);
        let sentence =
            format!("its parent module src/lib.rs: the bytes are not UTF-8 from byte {offset}");
        assert_eq!(refusal.found, refused(&sentence));
        assert_eq!(refusal.listed, Vec::<String>::new());
        assert_eq!(refusal.read, only_parent);
    }
}

/// The lister refuses `src/lib.rs` and `src/main.rs` of the row `two_parents_refused`, which both
/// stand above the target. The walk answers with the refusal of `src/lib.rs`, the file it reads
/// first: the lister's refusal with the byte 0xFF in `src/main.rs`, and the refusal of the bytes
/// with the byte 0xFF in `src/lib.rs`.
#[test]
fn the_first_file_above_is_the_refusal_whichever_of_the_two_is_not_utf_8() {
    let name = "two_parents_refused";
    let files = recorded_files(name);
    assert_eq!(files[0].0, b"src/lib.rs");
    assert_eq!(files[1].0, b"src/main.rs");
    let with = |at: usize| {
        let mut files = files.clone();
        files[at].1 = b"mod a;\n\xff\n".to_vec();
        files
    };
    let later = walked(name, &with(1), &[]);
    assert_eq!(later.found, agreed(name));
    assert_eq!(later.listed, listed(name));
    assert_eq!(later.read, recorded_reads(name));
    let earlier = walked(name, &with(0), &[]);
    assert_eq!(
        earlier.found,
        refused("its parent module src/lib.rs: the bytes are not UTF-8 from byte 7")
    );
    assert_eq!(earlier.listed, Vec::<String>::new());
    assert_eq!(earlier.read, recorded_reads(name));
    assert_eq!(recorded_reads(name).len(), 1);
}

fn marred(name: &str, at: usize, path: &str, content: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut files = recorded_files(name);
    assert_eq!(files[at], (path.as_bytes().to_vec(), content.to_vec()));
    files[at].1[10] = 0xff;
    files
}

/// `src/bad.rs` stands beside the target of the row `beside_parses_gated`. With the byte 0xFF
/// between `path` and `=`, `PATHED` matches bytes past the UTF-8 prefix of `src/bad.rs`. The walk
/// refuses `src/bad.rs` at byte 7 after one start of the lister, for `src/lib.rs`, and its last
/// read is `src/bad.rs`. With `patx` in place of `path` in the same bytes, `PATHED` matches
/// nothing, and the walk reads `src/bad.rs`, leaves it undecoded and answers gated as the row's
/// own tree does.
#[test]
fn a_file_beside_that_is_not_utf_8_is_refused_only_where_pathed_matches_it() {
    let name = "beside_parses_gated";
    let files = recorded_files(name);
    let parsed = b"// path = nothing\nfn f() {}\n";
    assert_eq!(files[2], (b"src/bad.rs".to_vec(), parsed.to_vec()));
    let with = |content: &[u8]| {
        let mut files = files.clone();
        files[2].1 = content.to_vec();
        walked(name, &files, &[])
    };
    let matched = with(b"// path\xff= nothing\nfn f() {}\n");
    assert_eq!(
        matched.found,
        refused("its parent module src/bad.rs: the bytes are not UTF-8 from byte 7")
    );
    assert_eq!(matched.listed, listed(name)[..1]);
    assert_eq!(matched.read, recorded_reads(name)[..2]);
    let unmatched = with(b"// patx\xff= nothing\nfn f() {}\n");
    assert_eq!(unmatched.found, agreed(name));
    assert_eq!(unmatched.found, Outcome::Value(true));
    assert_eq!(unmatched.listed, listed(name)[..1]);
    assert_eq!(unmatched.read, recorded_reads(name));
    assert_eq!(listed(name).len(), 2);
}

/// The walk decodes a file beside that `PATHED` matches before it reads a line of that file, and
/// invalid UTF-8 in a `PATHED` match ends the walk before the next sibling. In the
/// row `beside_placed`, `src/side.rs` places the target by an ungated line. `src/bad.rs` stands
/// ahead of `src/side.rs` with the same line and a comment. `src/zz.rs` stands behind both, and
/// the stand-in lists it as a row of two fields, which is a fault of the lister. With the comment
/// in UTF-8, the line of `src/bad.rs` leads the walk above `src/bad.rs` to `src/zz.rs`, and the
/// walk ends with the fault. With the byte 0xFF in the comment, the walk refuses `src/bad.rs` at
/// byte 38 after one start of the lister, for `src/lib.rs`, whether the line of `src/side.rs` is
/// ungated or gated.
#[test]
fn a_file_beside_that_is_not_utf_8_ends_the_walk_ahead_of_every_later_file_beside() {
    let name = "beside_placed";
    let mut files = recorded_files(name);
    let line = b"#[path = \"helper.rs\"]\nmod support;\n";
    assert_eq!(files[3], (b"src/side.rs".to_vec(), line.to_vec()));
    let decoded = [&line[..], "// \u{fffd}\n".as_bytes()].concat();
    let marred = [&line[..], b"// \xff\n"].concat();
    let unlisted = b"// path = nothing\n";
    files.push((b"src/zz.rs".to_vec(), unlisted.to_vec()));
    let rows = [
        (
            &decoded[..],
            "production\titem\tmod support\nproduction\tpath\tmod support = helper.rs\n",
        ),
        (&unlisted[..], "production\tmodule\n"),
    ];
    let with = |beside: &[u8], side: &[u8]| {
        let mut files = files.clone();
        files[3].1 = side.to_vec();
        files.push((b"src/bad.rs".to_vec(), beside.to_vec()));
        walked(name, &files, &rows)
    };
    assert_eq!(
        with(&decoded, line).found,
        Outcome::Raises(Text::from(
            "`<lister>` listed a row of 2 fields: 'production\\tmodule'"
        ))
    );
    let reads = [
        (Text::from("<root>/src/lib.rs"), Text::from("source")),
        (Text::from("<root>/src/bad.rs"), Text::from("source")),
    ];
    for side in [&line[..], &[&b"#[cfg(test)]\n"[..], line].concat()] {
        let ended = with(&marred, side);
        assert_eq!(
            ended.found,
            refused("its parent module src/bad.rs: the bytes are not UTF-8 from byte 38")
        );
        assert_eq!(ended.listed, listed(name)[..1]);
        assert_eq!(ended.read, reads);
    }
}

/// `src/first.rs` and `src/side.rs` each hold the ungated line that names the target, and
/// `src/lib.rs` declares `side` alone. The walk above `src/first.rs` scans the files beside
/// `src/first.rs` and meets `src/zz.rs`, which `PATHED` matches. With `src/zz.rs` in UTF-8, the
/// walk above `src/first.rs` ends undeclared and `src/side.rs` answers ungated. With the byte 0xFF
/// in `src/zz.rs`, the target's walk rejects `src/zz.rs` at byte 21.
#[test]
fn a_file_beside_a_file_beside_that_is_not_utf_8_ends_the_walk_ahead_of_a_later_ungated_line() {
    let name = "beside_placed";
    let mut files = recorded_files(name);
    let line = files[3].1.clone();
    files.push((b"src/first.rs".to_vec(), line));
    let listed = b"// path = nothing\n// x\n";
    let with = |last: &[u8]| {
        let mut files = files.clone();
        files.push((b"src/zz.rs".to_vec(), last.to_vec()));
        walked(name, &files, &[(&listed[..], "")]).found
    };
    assert_eq!(with(listed), Outcome::Value(false));
    assert_eq!(
        with(b"// path = nothing\n// \xff\n"),
        refused("its parent module src/zz.rs: the bytes are not UTF-8 from byte 21")
    );
}

/// `src/mod.rs` declares `first`, and `lib.rs` beside the manifest declares `src`, so the walk
/// above `src/first.rs` reaches the manifest-level `lib.rs` through `src/mod.rs`. With
/// `lib.rs` in UTF-8, `src/first.rs` places the target ungated. With the byte 0xFF in `lib.rs`,
/// the target's walk rejects `lib.rs` at byte 12; `src/side.rs` behind
/// `src/first.rs` would answer ungated.
#[test]
fn a_file_above_a_file_beside_that_is_not_utf_8_ends_the_walk_ahead_of_a_later_ungated_line() {
    let name = "beside_placed";
    let mut files = recorded_files(name);
    let line = files[3].1.clone();
    files.push((b"src/first.rs".to_vec(), line));
    files.push((b"src/mod.rs".to_vec(), b"mod first;\n".to_vec()));
    let listed = b"mod src;\n// x\n";
    let rows = [
        (&b"mod first;\n"[..], "production\tmodule\tmod first\n"),
        (&listed[..], "production\tmodule\tmod src\n"),
    ];
    let with = |above: &[u8]| {
        let mut files = files.clone();
        files.push((b"lib.rs".to_vec(), above.to_vec()));
        walked(name, &files, &rows).found
    };
    assert_eq!(with(listed), Outcome::Value(false));
    assert_eq!(
        with(b"mod src;\n// \xff\n"),
        refused("its parent module lib.rs: the bytes are not UTF-8 from byte 12")
    );
}

/// `src/mod.rs` and `src/lib.rs` each hold the ungated line that declares the target, and the walk
/// reads `src/mod.rs` first. The walk above `src/mod.rs` decodes `lib.rs` beside the manifest, which
/// declares nothing. With `lib.rs` in UTF-8, the walk above `src/mod.rs` ends undeclared, the walk
/// keeps that refusal, and `src/lib.rs`, the library root, answers ungated. With the byte 0xFF in
/// `lib.rs`, the target's walk rejects `lib.rs` at byte 3 and leaves `src/lib.rs` unread.
#[test]
fn a_file_above_a_declaring_file_that_is_not_utf_8_ends_the_walk_ahead_of_a_later_ungated_line() {
    let name = "plain_line";
    let mut files = recorded_files(name);
    assert_eq!(files[1], (b"src/lib.rs".to_vec(), b"mod a;\n".to_vec()));
    files.push((b"src/mod.rs".to_vec(), b"mod a;\n".to_vec()));
    let plain = b"// x\n";
    let with = |above: &[u8]| {
        let mut files = files.clone();
        files.push((b"lib.rs".to_vec(), above.to_vec()));
        walked(name, &files, &[(&plain[..], "")])
    };
    let read = |walk: &Walked, path: &str| walk.read.iter().any(|(file, _)| *file == path);
    let placed = with(plain);
    assert_eq!(placed.found, Outcome::Value(false));
    assert!(read(&placed, "<root>/lib.rs") && read(&placed, "<root>/src/lib.rs"));
    let ended = with(b"// \xff\n");
    assert_eq!(
        ended.found,
        refused("its parent module lib.rs: the bytes are not UTF-8 from byte 3")
    );
    assert!(read(&ended, "<root>/lib.rs") && !read(&ended, "<root>/src/lib.rs"));
}

#[test]
fn a_file_beside_that_is_not_utf_8_is_the_answer_behind_a_kept_refusal_and_ahead_of_a_later_one() {
    let unparsed = b"// path = nothing\nfn (\n";
    let name = "beside_same_refused_twice";
    assert_eq!(
        agreed(name),
        refused(
            "its parent module src/b1.rs: source-anchors: the source does not parse as Rust: cannot parse string into token stream"
        )
    );
    let later = walked(name, &marred(name, 3, "src/b2.rs", unparsed), &[]);
    assert_eq!(
        later.found,
        refused("its parent module src/b2.rs: the bytes are not UTF-8 from byte 10")
    );
    assert_eq!(later.listed, listed(name));
    assert_eq!(later.read, recorded_reads(name)[..3]);
    let earlier = walked(name, &marred(name, 2, "src/b1.rs", unparsed), &[]);
    assert_eq!(
        earlier.found,
        refused("its parent module src/b1.rs: the bytes are not UTF-8 from byte 10")
    );
    assert_eq!(earlier.listed, listed(name)[..1]);
    assert_eq!(earlier.read, recorded_reads(name)[..2]);
}

/// The stand-in matches the full marked input and returns the rows recorded for the unmarked input.
#[test]
fn a_byte_order_mark_of_a_file_above_reaches_the_lister_with_the_text() {
    let name = "plain_line";
    let mut files = recorded_files(name);
    assert_eq!(files[1], (b"src/lib.rs".to_vec(), b"mod a;\n".to_vec()));
    let marked = "\u{feff}mod a;\n";
    files[1].1 = marked.as_bytes().to_vec();
    let rows = reply("mod a;\n").to_str().expect("recorded rows are UTF-8");
    let walk = walked(name, &files, &[(marked.as_bytes(), rows)]);
    assert_eq!(walk.found, agreed(name));
    assert_eq!(walk.listed, [hexdigest(marked.as_bytes())]);
    assert_eq!(walk.read, recorded_reads(name));
}

/// In `ring`, `scratch/lib.rs` and `scratch/main.rs` declare each other. The walk above
/// `scratch/main.rs` reads `scratch/lib.rs` and keeps its refusal as undeclared, reads it once more
/// as a file beside the target, and gives the kept refusal. Removing `mod lib;`
/// from `scratch/main.rs` preserves that refusal; removing `mod main;` from `scratch/lib.rs` makes
/// the walk report `scratch/main.rs` as undeclared instead.
#[test]
fn a_file_above_that_the_walk_came_through_is_passed() {
    let through = refused("no `mod lib;` line in scratch/main.rs declares scratch/lib.rs");
    assert_eq!(agreed("ring"), through);
    let above = (Text::from("<root>/scratch/lib.rs"), Text::from("source"));
    assert_eq!(stated_reads("ring"), [above.clone(), above]);
    assert_eq!(agreed("ring_without_lib_line"), through);
    assert_eq!(
        agreed("ring_without_main_line"),
        refused("no `mod main;` line in scratch/lib.rs declares scratch/main.rs")
    );
    let through = refused("no `mod main;` line in d/lib.rs declares d/main.rs");
    assert_eq!(agreed("met_again"), through);
    assert_eq!(agreed("met_again_broken"), through);
}

/// A walk records its reads only under a root that a case put under trace. The walk of the tree
/// `ring` with no trace leaves `READS` with no entry for its root, and the same walk behind
/// `traced`, the control, gives its two reads of `scratch/lib.rs`. A `Walk::read` that entered the
/// root of every walk would keep the reads of each walk of the test process, and fails the first
/// assertion.
#[test]
fn a_walk_under_a_root_with_no_trace_leaves_no_entry_in_the_trace() {
    let through = refused("no `mod lib;` line in scratch/main.rs declares scratch/lib.rs");
    let mut built = built("ring", &recorded_files("ring"));
    let found = outcome(built.gated(), &built.root);
    let entered = READS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .contains_key(&built.root);
    assert!(!entered, "an untraced root holds no entry");
    assert_eq!(found, through);
    traced(&built.root);
    assert_eq!(outcome(built.gated(), &built.root), through);
    let above = (Text::from("<root>/scratch/lib.rs"), Text::from("source"));
    assert_eq!(reads_of(&built.root), [above.clone(), above]);
}

/// `d/lib.rs` has two files above it: `d/main.rs`, which the walk came through, and `d.rs`. The
/// walk skips `d/main.rs` and reads `d.rs`. A gated `mod lib;` in `d.rs` gates `d/lib.rs`; the
/// plain fixture yields an undeclared-module refusal.
#[test]
fn the_walk_reads_the_files_above_behind_one_it_came_through() {
    assert_eq!(
        agreed("ring_then_gated_directory_file"),
        Outcome::Value(true)
    );
    assert_eq!(
        agreed("ring_then_plain_directory_file"),
        refused("no `mod lib;` line in d/main.rs or d.rs declares d/lib.rs")
    );
}

/// `scratch/lib.rs` declares `scratch/main.rs` and `scratch/leaf.rs`, and `scratch/main.rs`
/// declares `scratch/lib.rs`. On the trail from `scratch/main.rs`, the walk skips
/// `scratch/main.rs` above `scratch/lib.rs`; on the trail from `scratch/leaf.rs`, the walk reads
/// `scratch/main.rs` above `scratch/lib.rs` and continues above `scratch/main.rs`.
#[test]
fn a_file_above_is_passed_only_on_the_trail_that_holds_it() {
    assert_eq!(
        agreed("ring_with_leaf_from_main"),
        refused("no `mod lib;` line in scratch/main.rs declares scratch/lib.rs")
    );
    assert_eq!(
        agreed("ring_with_leaf_from_leaf"),
        refused("no `mod main;` line in scratch/lib.rs declares scratch/main.rs")
    );
    let read = |name: &str| {
        stated_reads(name)
            .iter()
            .any(|(path, _)| *path == "<root>/scratch/main.rs")
    };
    assert!(!read("ring_with_leaf_from_main"));
    assert!(read("ring_with_leaf_from_leaf"));
}

#[test]
fn a_target_outside_the_root_is_a_fault() {
    assert_eq!(
        expected("not_below_root"),
        Outcome::Raises(Text::from("ValueError"))
    );
    let mut built = built("not_below_root", &recorded_files("not_below_root"));
    traced(&built.root);
    let found = parent_gates(&mut built.sources, &built.target);
    let target = Text::from_os(built.target.as_os_str()).repr();
    let root = Text::from_os(built.root.as_os_str()).repr();
    assert_eq!(
        outcome(found, Path::new("/nowhere")),
        Outcome::Raises(Text::from(format!("{target} is not below the root {root}")))
    );
    let log = first(starts(&built.scratch.0.join("rust/listed.log")));
    assert_eq!(log, listed("not_below_root"));
    assert_eq!(reads_of(&built.root), recorded_reads("not_below_root"));
    assert_eq!(
        agreed("not_below_root_inside"),
        refused("no file above a.rs declares it, and it is no crate root")
    );
    assert_eq!(
        agreed("dotdot_target"),
        refused("no file above ../outside/a.rs declares it, and it is no crate root")
    );
}

#[test]
fn a_file_beside_whose_source_does_not_parse_is_refused_with_its_place() {
    contrast("beside_refused", "beside_parses");
}

#[test]
fn the_crate_roots_are_tried_in_each_directory_above_in_turn() {
    contrast(
        "rooted_second_directory_no_autobins",
        "rooted_second_directory",
    );
}

#[test]
fn a_manifest_above_the_root_gives_no_crate_root() {
    contrast("manifest_above_root", "manifest_inside_root");
}

#[test]
fn a_target_named_mod_rs_is_refused_by_its_directory_s_name() {
    assert_eq!(
        agreed("mod_rs_no_line"),
        refused("no `mod a;` line in src/lib.rs declares src/a/mod.rs")
    );
}

#[test]
fn the_first_file_above_that_cannot_be_listed_is_the_refusal() {
    assert_eq!(
        agreed("two_parents_refused"),
        refused(
            "its parent module src/lib.rs: source-anchors: the source does not parse as Rust: cannot parse string into token stream"
        )
    );
}

#[test]
fn a_name_that_holds_a_nul_byte_names_no_file() {
    assert_eq!(
        agreed("nul_directory"),
        refused("no file above src/d\0/a.rs declares it, and it is no crate root")
    );
    assert_eq!(agreed("nul_free_directory"), Outcome::Value(false));
}

#[test]
fn a_file_above_whose_status_cannot_be_read_is_a_fault() {
    // SAFETY: `geteuid` takes no argument and returns the effective user id of the process.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    assert_eq!(
        expected("parent_unsearchable"),
        Outcome::Raises(Text::from("PermissionError"))
    );
    let found = differing("parent_unsearchable");
    let Outcome::Raises(sentence) = found else {
        panic!("an unsearchable directory above faults, not {found:?}");
    };
    let prefix = Text::from("'<root>/src/a/mod.rs': Permission denied");
    assert!(sentence.starts_with(&prefix), "{sentence:?}");
    assert_eq!(agreed("parent_searchable"), Outcome::Value(false));
}

#[test]
fn a_fault_of_the_lister_passes_through_unwrapped() {
    let broken = "production\tmodule\n";
    let sentence = Outcome::Raises(Text::from(
        "`<lister>` listed a row of 2 fields: 'production\\tmodule'",
    ));
    let files = recorded_files("plain_line");
    let found = walked("plain_line", &files, &[(b"mod a;\n", broken)]).found;
    assert_eq!(found, sentence);
    assert_eq!(agreed("plain_line"), Outcome::Value(false));
    let files = recorded_files("beside_refused_then_placed");
    let source = b"// path = nothing\nfn (\n";
    let found = walked("beside_refused_then_placed", &files, &[(source, broken)]).found;
    assert_eq!(found, sentence);
    assert_eq!(agreed("beside_refused_then_placed"), Outcome::Value(false));
}

#[test]
fn a_file_above_reached_through_a_file_beside_is_passed_where_the_walk_came_through_it() {
    let through = refused("no `mod lib;` line in x/a/main.rs declares x/a/lib.rs");
    for name in [
        "met_again_beside",
        "met_again_beside_refused",
        "met_again_third_visit",
    ] {
        assert_eq!(agreed(name), through, "{name}");
    }
    assert_eq!(
        agreed("met_again_behind_refused"),
        refused(
            "its parent module d/bad.rs: source-anchors: the source does not parse as Rust: cannot parse string into token stream"
        )
    );
}

#[test]
fn a_crate_root_s_path_has_the_forms_the_interpreter_matched() {
    let Value::Array(forms) = recorded("crate_root_forms") else {
        panic!("the recorded forms are an array");
    };
    for form in forms {
        let Value::Array(pair) = form else {
            panic!("a form is a pair");
        };
        let [Value::String(inner), Value::Bool(root)] = &pair[..] else {
            panic!("a form is a path and a boolean");
        };
        assert_eq!(super::is_crate_root(inner.as_bytes()), *root, "{inner:?}");
    }
}

/// The walk matches `mod r#type;` in `src/lib.rs` to the tracked path `src/r#type.rs` and returns
/// `Outcome::Value(false)`.
#[test]
fn a_raw_module_line_declares_the_file_that_spells_its_prefix() {
    assert_eq!(agreed("raw_identifier_literal"), Outcome::Value(false));
}

/// With `[lib] path = "src/other.rs"`, the walk returns `Outcome::Value(true)` for `src/other.rs`
/// through the gated `mod other;` of `src/main.rs`.
#[test]
fn a_library_outside_the_default_paths_is_walked_as_a_module() {
    assert_eq!(agreed("lib_path_outside_layout"), Outcome::Value(true));
    assert_eq!(
        agreed("lib_path_outside_layout_no_line"),
        refused("no `mod other;` line in src/main.rs declares src/other.rs")
    );
}

/// With the library moved, the walk returns `Outcome::Value(true)` for `src/lib.rs` whether or not
/// a `[[bin]]` names that path.
#[test]
fn a_binary_at_the_library_s_default_path_is_no_root() {
    assert_eq!(agreed("bin_path_lib_rs"), Outcome::Value(true));
    assert_eq!(agreed("bin_path_lib_rs_without_bin"), Outcome::Value(true));
}

/// The walk counts the plain `mod a;` of `src/sub/lib.rs` for `src/sub/a.rs` and returns
/// `Outcome::Value(false)`.
#[test]
fn a_lib_rs_that_is_no_crate_root_counts_as_its_sibling_s_parent() {
    assert_eq!(agreed("nested_lib_sibling"), Outcome::Value(false));
}

/// The walk refuses `src/bin/part.rs` where its one `#[path]` line is gated, and returns
/// `Outcome::Value(false)` where that line is ungated.
#[test]
fn a_gated_path_line_beside_a_file_with_no_file_above_is_refused() {
    contrast("path_gated_no_file_above", "path_production_no_file_above");
    assert_eq!(
        agreed("path_gated_no_file_above"),
        refused("no file above src/bin/part.rs declares it, and it is no crate root")
    );
}

/// The walk skips the plain `mod shared;` of `src/bin/tool.rs` and returns `Outcome::Value(true)`
/// from the gated line of `src/bin/main.rs`.
#[test]
fn a_plain_module_line_of_a_binary_root_beside_counts_for_nothing() {
    assert_eq!(agreed("sibling_bin_plain_mod"), Outcome::Value(true));
}

/// The walk skips `#[path = "sub/x.rs"]` in `src/lib.rs` and returns `Outcome::Value(true)` for
/// `src/sub/x.rs`.
#[test]
fn a_path_line_in_a_file_of_another_directory_counts_for_nothing() {
    assert_eq!(agreed("path_other_directory"), Outcome::Value(true));
}

/// Under `autolib = false` the walk returns `Outcome::Value(false)` for `src/lib.rs`.
#[test]
fn autolib_false_leaves_the_library_s_root_in_place() {
    assert_eq!(agreed("autolib_false"), Outcome::Value(false));
}

/// The walk counts the index entry of the removed `src/bin/tool/main.rs` as a place of `tool`.
#[test]
fn a_tracked_place_gone_from_the_tree_counts_for_a_binary_s_name() {
    contrast("bin_by_name_second_gone", "bin_by_name_second_absent");
}

/// The walk returns `Outcome::Value(false)` for `orphan.rs` beside the tracked `Cargo.toml`.
#[test]
fn a_file_beside_a_manifest_with_no_file_above_answers_not_gated() {
    assert_eq!(agreed("orphan_beside_manifest"), Outcome::Value(false));
}

/// The walk skips a `#[path]` line whose module name holds U+0301 and returns
/// `Outcome::Value(true)`; with the name `xy` it returns `Outcome::Value(false)`.
#[test]
fn a_path_line_whose_name_holds_a_combining_mark_declares_nothing() {
    contrast("path_mark_name", "path_mark_name_ascii");
}

#[test]
fn two_lines_of_one_parent_and_files_that_name_each_other_give_the_recorded_answers() {
    assert_eq!(agreed("duplicate_rows"), Outcome::Value(false));
    assert_eq!(
        agreed("mutual_paths"),
        refused("no `mod z;` line in src/lib.rs declares src/z.rs")
    );
}

const PATHLINE: &str = "#[path = \"helper.rs\"]\nmod support;\n";

fn chained(beside: bool, count: usize) -> (Vec<(String, &'static str)>, String) {
    let mut files = vec![("Cargo.toml".to_owned(), "[package]\nname = \"p\"\n")];
    let mut directory = "src".to_owned();
    if !beside {
        let mut paths = vec!["src/lib.rs".to_owned()];
        for _ in 1..count {
            paths.push(format!("{directory}/a.rs"));
            directory.push_str("/a");
        }
        let target = paths[paths.len() - 1].clone();
        for (at, path) in paths.into_iter().enumerate() {
            files.push((path, if at + 1 == count { "" } else { "mod a;\n" }));
        }
        return (files, target);
    }
    let (levels, name) = (
        (count - 2) / 2,
        if count.is_multiple_of(2) {
            "y.rs"
        } else {
            "helper.rs"
        },
    );
    files.push(("src/lib.rs".to_owned(), "mod y;\n"));
    for level in 0..=levels {
        files.push((format!("{directory}/y.rs"), PATHLINE));
        if level < levels || name == "helper.rs" {
            files.push((format!("{directory}/helper.rs"), "mod y;\n"));
        }
        if level < levels {
            directory.push_str("/helper");
        }
    }
    (files, format!("{directory}/{name}"))
}

struct Chain {
    found: Outcome,
    read: Vec<(Text, Text)>,
    target: String,
}

fn chain(beside: bool, count: usize) -> Chain {
    let scratch = Scratch::new("gates");
    let root = scratch.0.join("tree");
    fs::create_dir(&root).expect("the tree is made");
    let tools = replay(&scratch.0);
    let (files, target) = chained(beside, count);
    let mut directories = std::collections::BTreeSet::new();
    for (path, data) in &files {
        let place = root.join(path);
        let directory = place.parent().expect("a file has a directory");
        fs::create_dir_all(directory).expect("its directory is made");
        for above in directory.ancestors().take_while(|above| *above != root) {
            if !directories.insert(above.to_path_buf()) {
                break;
            }
        }
        fs::write(&place, data).expect("the file is written");
    }
    tracked_tree(&root);
    let mut sources = sources(&root).with_cargo(tools.into_os_string());
    traced(&root);
    let found = outcome(parent_gates(&mut sources, &root.join(&target)), &root);
    let read = reads_of(&root);
    fs::remove_dir_all(root.join(".git")).expect("the index is removed");
    for (path, _) in &files {
        fs::remove_file(root.join(path)).expect("the file is removed");
    }
    let mut directories: Vec<PathBuf> = directories.into_iter().collect();
    directories.sort_by_key(|directory| std::cmp::Reverse(directory.components().count()));
    for directory in directories {
        fs::remove_dir(&directory).expect("the directory is removed");
    }
    Chain {
        found,
        read,
        target,
    }
}

/// One recorded chain: its count of files, the recorded outcome, and the count and the digest of
/// the recorded reads. The digest is the SHA-256 of the reads, each as its path, a tab, its role
/// and a line feed.
struct Depth {
    count: usize,
    script: Outcome,
    reads: usize,
    digest: String,
}

fn depths(kind: &str) -> Vec<Depth> {
    let rows = |member: &str| {
        let Value::Object(depth) = recorded(member) else {
            panic!("the recorded {member} is an object");
        };
        let Some(Value::Array(rows)) = depth.get(kind) else {
            panic!("the recorded {member} holds {kind}");
        };
        rows
    };
    let number = |value: &Value| match value {
        Value::Integer(number) => number.to_string().parse().expect("a count fits"),
        other => panic!("a count is an integer, not {other:?}"),
    };
    let (outcomes, reads) = (rows("depth"), rows("depth_read"));
    assert_eq!(outcomes.len(), reads.len());
    outcomes
        .iter()
        .zip(reads)
        .map(|pair| match pair {
            (Value::Array(outcome), Value::Array(read)) => match (&outcome[..], &read[..]) {
                ([count, Value::Object(found)], [same, reads, Value::String(digest)]) => {
                    assert_eq!(count, same);
                    Depth {
                        count: number(count),
                        script: recorded_outcome(found),
                        reads: number(reads),
                        digest: digest.to_str().expect("a digest is ASCII").to_owned(),
                    }
                }
                other => panic!("a depth is a count with an outcome and with reads, not {other:?}"),
            },
            other => panic!("a depth is two arrays, not {other:?}"),
        })
        .collect()
}

/// The recorded chains that end in an answer, by their counts of files, and for each other
/// recorded chain its count of files, the count of the walk's reads and the walk's last read.
struct Stops {
    answered: &'static [usize],
    past: [(usize, usize, &'static str); 3],
}

fn deepest_walks(beside: bool, stops: &Stops) {
    let recorded = depths(if beside { "beside" } else { "above" });
    let counts: Vec<usize> = recorded.iter().map(|depth| depth.count).collect();
    let stated = stops.answered.iter().copied();
    let stated: Vec<usize> = stated
        .chain(stops.past.iter().map(|(count, _, _)| *count))
        .collect();
    assert_eq!(counts, stated);
    let mut answered: Vec<(usize, Vec<(Text, Text)>)> = Vec::new();
    let mut past = Vec::new();
    for depth in recorded {
        let count = depth.count;
        let walk = chain(beside, count);
        let lines = |reads: &[(Text, Text)]| {
            let lines: Vec<Text> = reads
                .iter()
                .map(|(path, what)| text!(path, "\t", what, "\n"))
                .collect();
            hexdigest(Text::join("", &lines).as_bytes())
        };
        assert!(walk.read.len() >= depth.reads, "{count}");
        assert_eq!(lines(&walk.read[..depth.reads]), depth.digest, "{count}");
        if matches!(depth.script, Outcome::Value(_)) {
            assert_eq!(walk.found, depth.script, "{count}");
            assert_eq!(walk.read.len(), depth.reads, "{count}");
            answered.push((count, walk.read));
            continue;
        }
        assert_eq!(
            depth.script,
            Outcome::Raises(Text::from("RecursionError")),
            "{count}"
        );
        let (_, shorter) = answered
            .iter()
            .rfind(|(short, _)| !beside || short % 2 == count % 2)
            .expect("a shorter chain of the same shape was answered");
        let tail = if count <= 512 {
            assert_eq!(walk.found, Outcome::Value(false), "{count}");
            &shorter[..]
        } else {
            let fault = format!("the walk above {} is deeper than 512 modules", walk.target);
            assert_eq!(walk.found, Outcome::Raises(Text::from(fault)), "{count}");
            &shorter[..shorter.len() - 1]
        };
        assert!(walk.read.ends_with(tail), "{count}");
        let last = walk.read.last().expect("the walk reads a file");
        past.push((count, walk.read.len(), last.0.clone()));
    }
    let answered: Vec<usize> = answered.iter().map(|(count, _)| *count).collect();
    assert_eq!(answered, stops.answered);
    let stated: Vec<(usize, usize, Text)> = stops
        .past
        .iter()
        .map(|(count, reads, last)| (*count, *reads, text!("<root>/", *last)))
        .collect();
    assert_eq!(past, stated);
}

#[test]
fn a_walk_of_512_modules_answers_and_one_of_513_is_a_fault() {
    let stops = Stops {
        answered: &[492],
        past: [
            (493, 493, "Cargo.toml"),
            (512, 512, "Cargo.toml"),
            (513, 512, "src/lib.rs"),
        ],
    };
    deepest_walks(false, &stops);
}

#[test]
fn a_walk_through_files_beside_has_the_same_bound() {
    let stops = Stops {
        answered: &[491, 492],
        past: [
            (493, 740, "Cargo.toml"),
            (512, 768, "Cargo.toml"),
            (513, 769, "src/lib.rs"),
        ],
    };
    deepest_walks(true, &stops);
}

#[test]
fn a_refused_source_listed_twice_gives_the_first_refusal() {
    let expected = agreed("beside_same_refused_twice");
    let log = walked(
        "beside_same_refused_twice",
        &recorded_files("beside_same_refused_twice"),
        &[],
    )
    .listed;
    assert_eq!(log.len(), 3, "{log:?}");
    assert_eq!(log[1], log[2]);
    assert!(matches!(expected, Outcome::Refused(_)));
}

#[test]
fn a_manifest_above_a_target_of_no_crate_root_s_form_is_never_read() {
    contrast("manifest_over_limit_no_root_form", "manifest_over_limit");
    assert_eq!(
        agreed("manifest_over_limit_no_root_form"),
        refused("no file above src/a/b.rs declares it, and it is no crate root")
    );
}

#[test]
fn every_parent_is_walked_after_a_production_line() {
    assert_eq!(agreed("two_lines_production_first"), Outcome::Value(false));
    assert!(matches!(
        agreed("two_lines_production_first_refused"),
        Outcome::Refused(_)
    ));
    assert_eq!(agreed("later_parent_walked"), Outcome::Value(false));
    assert!(
        stated_reads("later_parent_walked")
            .iter()
            .any(|(path, _)| *path == "<root>/src/main.rs")
    );
}

#[test]
fn a_refusal_of_a_walk_beside_waits_for_a_later_production_line() {
    assert_eq!(
        agreed("beside_walk_refused_then_placed"),
        Outcome::Value(false)
    );
}

#[test]
fn a_file_beside_that_matches_pathed_is_listed() {
    assert_eq!(agreed("beside_listed"), Outcome::Value(true));
    assert_eq!(listed("beside_listed").len(), 2);
    assert_eq!(listed("beside_unlisted").len(), 1);
}

#[test]
fn the_nearest_manifest_above_is_read_first_and_alone_where_it_places_a_root() {
    assert!(matches!(
        agreed("nested_manifest_near_over_limit"),
        Outcome::Refused(_)
    ));
    assert_eq!(
        agreed("nested_manifest_far_over_limit"),
        Outcome::Value(false)
    );
}

#[test]
fn a_declaring_line_is_a_plain_or_public_line_of_the_exact_name() {
    assert_eq!(agreed("pub_line"), Outcome::Value(false));
    assert_eq!(
        agreed("near_miss_name"),
        refused("no `mod a;` line in src/lib.rs declares src/a.rs")
    );
    assert_eq!(agreed("near_miss_beside_gated"), Outcome::Value(true));
    assert_eq!(
        agreed("inline_module"),
        refused("no `mod a;` line in src/lib.rs declares src/a.rs")
    );
}

#[test]
fn a_named_binary_s_root_is_one_of_its_own_places() {
    contrast("bin_by_name_other_file", "bin_by_name_own_file");
}

#[test]
fn the_walk_beside_stops_at_its_answer_and_reads_rust_files_alone() {
    assert_eq!(agreed("beside_after_deciding"), Outcome::Value(false));
    assert_eq!(agreed("beside_text_ahead"), Outcome::Value(true));
    assert_eq!(listed("beside_text_ahead").len(), 1);
}

#[test]
fn the_directory_file_is_read_after_lib_rs() {
    let Outcome::Refused(sentence) = agreed("directory_file_after_lib") else {
        panic!("the unparsable lib.rs is refused");
    };
    assert!(sentence.starts_with(&Text::from("its parent module src/a/lib.rs: ")));
}

#[test]
fn a_crate_root_answers_ungated_ahead_of_its_parent_s_gated_line() {
    contrast(
        "root_gated_by_its_own_parent",
        "root_gated_by_its_own_parent_no_autobins",
    );
    assert!(listed("root_gated_by_its_own_parent").is_empty());
}

#[test]
fn every_declaring_row_of_one_file_counts() {
    contrast("one_parent_gated_then_production", "one_parent_gated_twice");
    contrast("beside_gated_then_production", "beside_gated_twice");
}

#[test]
fn a_path_line_counts_with_its_scope_and_raw_name_and_names_a_file_by_its_whole_path() {
    assert_eq!(agreed("path_scoped_raw"), Outcome::Value(true));
    contrast("path_with_directory", "path_gated");
}

#[test]
fn a_mod_rs_target_with_no_file_above_reads_its_module_directory_s_manifest() {
    contrast("mod_rs_manifest_in_module_directory", "mod_rs_no_manifest");
    contrast(
        "mod_rs_manifest_beside",
        "mod_rs_manifest_in_module_directory",
    );
    assert!(listed("mod_rs_manifest_beside").is_empty());
}

#[test]
fn a_name_past_the_system_s_limit_is_a_fault() {
    assert_eq!(
        expected("name_too_long"),
        Outcome::Raises(Text::from("OSError"))
    );
    let Outcome::Raises(sentence) = differing("name_too_long") else {
        panic!("a name past the limit faults");
    };
    let prefix = format!(
        "'<root>/src/{}/mod.rs': File name too long",
        "d".repeat(300)
    );
    assert!(sentence.starts_with(&Text::from(prefix)), "{sentence:?}");
    assert_eq!(agreed("nul_free_directory"), Outcome::Value(false));
}

#[test]
fn each_read_refusal_falls_alone_beside_a_walk_that_answers() {
    for (refused_arm, taken, answer) in [
        (
            "parent_over_limit_rooted",
            "parent_within_limit_rooted",
            false,
        ),
        ("beside_over_limit_gated", "beside_within_limit_gated", true),
        ("beside_refused_gated", "beside_parses_gated", true),
        ("parent_parse_refused_rooted", "parent_parses_rooted", false),
    ] {
        assert!(
            matches!(agreed(refused_arm), Outcome::Refused(_)),
            "{refused_arm}"
        );
        assert_eq!(agreed(taken), Outcome::Value(answer), "{taken}");
    }
}

#[test]
fn a_path_attribute_under_cfg_attr_places_nothing() {
    assert_eq!(agreed("cfg_attr_path"), Outcome::Value(true));
    assert_eq!(
        agreed("cfg_attr_path_plain"),
        refused("no `mod side;` line in src/lib.rs declares src/side.rs")
    );
    let (under, plain) = ("cfg_attr_path_declared", "cfg_attr_path_declared_plain");
    let (files, control) = (recorded_files(under), recorded_files(plain));
    let declared = (
        b"src/lib.rs".to_vec(),
        b"#[cfg(test)]\nmod helper;\nmod side;\n".to_vec(),
    );
    assert_eq!((&files[1], &control[1]), (&declared, &declared));
    assert_eq!(files[3].0, b"src/side.rs");
    assert_eq!(
        control[3],
        (b"src/side.rs".to_vec(), PATHLINE.as_bytes().to_vec())
    );
    assert_eq!((&files[..3], files.len()), (&control[..3], 4));
    let under_attribute = "#[cfg_attr(feature = \"x\", path = \"helper.rs\")]\nmod support;\n";
    assert_eq!(
        files[3],
        (b"src/side.rs".to_vec(), under_attribute.as_bytes().to_vec())
    );
    assert_eq!(*reply(under_attribute), "production\titem\tmod support\n");
    assert_eq!(
        *reply(PATHLINE),
        "production\titem\tmod support\nproduction\tpath\tmod support = helper.rs\n"
    );
    assert_eq!(agreed(under), Outcome::Value(true));
    assert_eq!(agreed(plain), Outcome::Value(false));
}

#[test]
fn each_declaring_line_is_judged_by_the_build_of_its_own_row() {
    let (chain, kept) = (
        "exclusive_cfg_chain",
        "exclusive_cfg_chain_with_refused_walk",
    );
    let mut files = recorded_files(chain);
    assert_eq!(
        files[1..3],
        [
            (b"src/lib.rs".to_vec(), b"#[cfg(unix)]\nmod a;\n".to_vec()),
            (
                b"src/a.rs".to_vec(),
                b"#[cfg(not(unix))]\nmod x;\n".to_vec()
            ),
        ]
    );
    assert_eq!(
        *reply("#[cfg(unix)]\nmod a;\n"),
        "production\tmodule\tmod a\n"
    );
    assert_eq!(
        *reply("#[cfg(not(unix))]\nmod x;\n"),
        "production\tmodule\tmod x\n"
    );
    assert_eq!(agreed(chain), Outcome::Value(false));
    files.push((b"src/a/main.rs".to_vec(), b"mod x;\n".to_vec()));
    assert_eq!(recorded_files(kept), files);
    assert_eq!(
        recorded_answer(kept),
        refused("no `mod main;` line in src/a.rs declares src/a/main.rs")
    );
    assert_eq!(agreed(kept), Outcome::Value(false));
}

#[test]
fn a_file_above_that_cannot_be_listed_refuses_at_once_and_a_refused_walk_above_one_is_read_past() {
    let (direct, above) = (
        "direct_parent_refused_with_ungated_parent",
        "parent_of_declaring_file_refused_with_ungated_parent",
    );
    let unparsed =
        "source-anchors: the source does not parse as Rust: cannot parse string into token stream";
    let read = |path: &str| (text!("<root>/", path), Text::from("source"));
    let (files, moved) = (recorded_files(direct), recorded_files(above));
    let file = |files: &[(Vec<u8>, Vec<u8>)], path: &str| {
        String::from_utf8(content_of(files, path).to_vec()).expect("UTF-8")
    };
    assert_eq!(file(&files, "src/bin.rs"), "mod tool;\n");
    assert_eq!(file(&files, "src/bin/tool/mod.rs"), "mod a;\nfn (\n");
    assert_eq!(file(&moved, "src/bin.rs"), "mod tool;\nfn (\n");
    assert_eq!(file(&moved, "src/bin/tool/mod.rs"), "mod a;\n");
    for tree in [&files, &moved] {
        assert_eq!(file(tree, "src/bin/tool/main.rs"), "mod a;\n");
        assert_eq!(tree.len(), 5);
    }
    assert_eq!(
        agreed(direct),
        refused(&format!(
            "its parent module src/bin/tool/mod.rs: {unparsed}"
        ))
    );
    assert_eq!(stated_reads(direct), [read("src/bin/tool/mod.rs")]);
    assert_eq!(
        recorded_answer(above),
        refused(&format!("its parent module src/bin.rs: {unparsed}"))
    );
    assert_eq!(agreed(above), Outcome::Value(false));
    let walk = walked(above, &moved, &[]);
    assert_eq!(walk.found, Outcome::Value(false));
    assert_eq!(
        walk.read[..3],
        [
            read("src/bin/tool/mod.rs"),
            read("src/bin.rs"),
            read("src/bin/tool/main.rs")
        ]
    );
}

#[test]
fn a_workspace_manifest_with_no_package_leaves_src_lib_rs_a_root() {
    assert_eq!(agreed("virtual_workspace"), Outcome::Value(false));
    assert_eq!(
        agreed("virtual_workspace_moved"),
        refused("no file above src/lib.rs declares it, and it is no crate root")
    );
}

/// `without_autobins` holds the row `kept` to `manifest` and `target`, and the row `control` to the
/// same tree with `autobins = false` ahead of the manifest's `[[bin]]`. The walk answers ungated
/// for `kept` with the manifest as its one read, and gated for `control`.
fn without_autobins(kept: &str, control: &str, manifest: &str, target: &str) {
    for name in [kept, control] {
        assert_eq!(
            spec(name).get("target"),
            Some(&Value::String(Text::from(target))),
            "{name}"
        );
    }
    let (files, twin) = (recorded_files(kept), recorded_files(control));
    assert_eq!(
        files[0],
        (b"Cargo.toml".to_vec(), manifest.as_bytes().to_vec())
    );
    assert_eq!(files[1..], twin[1..]);
    let binary = "[[bin]]\n";
    assert_eq!(manifest.matches(binary).count(), 1, "{manifest}");
    assert!(!manifest.contains("autobins"), "{manifest}");
    let off = manifest.replacen(binary, &format!("autobins = false\n{binary}"), 1);
    assert_eq!(twin[0], (b"Cargo.toml".to_vec(), off.into_bytes()));
    assert_eq!(agreed(kept), Outcome::Value(false));
    assert_eq!(
        recorded_reads(kept),
        [(Text::from("<root>/Cargo.toml"), Text::from("manifest"))]
    );
    assert_eq!(agreed(control), Outcome::Value(true));
}

#[test]
fn an_absent_autobins_finds_binaries_in_a_package_of_edition_2015_that_lists_a_binary() {
    without_autobins(
        "autobins_absent_edition_2015",
        "autobins_false_edition_2015",
        "[package]\nname = \"p\"\nedition = \"2015\"\n[[bin]]\nname = \"selected\"\npath = \"src/bin/selected.rs\"\n",
        "src/bin/helper.rs",
    );
}

/// The walk recognizes `src/bin/tool.rs` as an inferred binary root after reading only
/// `Cargo.toml`, whose one `[[bin]]` has the name `tool` and the path `src/bin/real.rs`. With
/// `autobins = false`, `src/bin/tool.rs` takes the gate on `mod tool;` in `src/bin/main.rs`.
#[test]
fn a_file_of_src_bin_is_a_root_though_an_explicit_binary_takes_its_name() {
    without_autobins(
        "inferred_name_taken",
        "inferred_name_taken_no_autobins",
        "[package]\nname = \"p\"\n[[bin]]\nname = \"tool\"\npath = \"src/bin/real.rs\"\n",
        "src/bin/tool.rs",
    );
}

#[test]
fn a_file_of_src_bin_whose_name_is_not_utf_8_is_a_root() {
    let (file, directory, elsewhere) = (
        "bin_file_name_no_utf8",
        "bin_directory_name_no_utf8",
        "file_name_no_utf8_elsewhere",
    );
    for name in [directory, elsewhere] {
        assert_eq!(spec(name).get("files"), spec(file).get("files"), "{name}");
    }
    let target = |name: &str| match spec(name).get("target") {
        Some(Value::String(target)) => bytes(target),
        other => panic!("the target of {name} is a text, not {other:?}"),
    };
    assert_eq!(target(file), b"src/bin/\xff.rs");
    assert_eq!(target(directory), b"src/bin/\xff/main.rs");
    assert_eq!(target(elsewhere), b"other/\xff.rs");
    assert_eq!(agreed(file), Outcome::Value(false));
    assert_eq!(agreed(directory), Outcome::Value(false));
    let byte = Text::from_os(std::ffi::OsStr::from_bytes(b"\xff"));
    let sentence = text!(
        "no file above other/",
        byte,
        ".rs declares it, and it is no crate root"
    );
    assert_eq!(agreed(elsewhere), Outcome::Refused(sentence));
}

#[test]
fn a_file_beside_is_read_only_while_every_line_above_gates_the_target() {
    contrast("gated_then_beside_refused", "placed_then_beside_refused");
    assert_eq!(agreed("placed_then_beside_refused"), Outcome::Value(false));
}

#[test]
fn the_manifest_of_the_module_directory_is_held_and_never_read() {
    assert_eq!(agreed("module_manifest_over_limit"), Outcome::Value(false));
    assert!(recorded_reads("module_manifest_over_limit").is_empty());
    contrast("module_manifest_untracked", "manifest_in_module_directory");
    assert_eq!(agreed("module_manifest_gated_beside"), Outcome::Value(true));
}

/// `rust_declarations` returns a fault when the reply for `p/lib.rs` holds a two-field row.
#[test]
fn a_fault_inside_a_walk_beside_passes_ahead_of_a_kept_refusal() {
    let name = "refused_beside_then_walk_above";
    assert_eq!(
        agreed(name),
        refused(
            "its parent module p/d/bad.rs: source-anchors: the source does not parse as Rust: cannot parse string into token stream"
        )
    );
    let broken = [(&b"mod d;\n"[..], "production\tmodule\n")];
    assert_eq!(
        walked(name, &recorded_files(name), &broken).found,
        Outcome::Raises(Text::from(
            "`<lister>` listed a row of 2 fields: 'production\\tmodule'"
        ))
    );
}

/// `src/bin/tool/mod.rs` and `src/bin/tool/main.rs` each declare the target, and the walk above
/// `src/bin/tool/mod.rs` lists `src/bin.rs`. A refusal of that listing is kept and the walk reads
/// `src/bin/tool/main.rs`; a row of two fields for the same source is a fault of the lister, and
/// the walk ends with `src/bin.rs` as its last read.
///
/// In the second tree the walk above `d/mod.rs` takes the status of the file named for the
/// directory above `d`. With a directory name three bytes short of the scratch directory's limit
/// for a name, that file's name has the limit's length and is absent: the walk above `d/mod.rs` is
/// refused and the walk reads `d/main.rs`. With a name two bytes short, the file's name is one byte
/// past the limit and its status is a fault, and the walk ends with `d/mod.rs` as its one read.
#[test]
fn a_fault_of_the_walk_above_a_declaring_file_ends_the_walk_where_a_refusal_is_read_past() {
    let name = "parent_of_declaring_file_refused_with_ungated_parent";
    let files = recorded_files(name);
    let unparsed = b"mod tool;\nfn (\n";
    assert!(files.contains(&(b"src/bin.rs".to_vec(), unparsed.to_vec())));
    let kept = walked(name, &files, &[]);
    assert_eq!(kept.found, Outcome::Value(false));
    assert_eq!(kept.read, stated_reads(name));
    let last = (Text::from("<root>/src/bin.rs"), Text::from("source"));
    assert_eq!(kept.read[1], last);
    assert_eq!(kept.read.len(), 4);
    let started = [hexdigest(b"mod a;\n"), hexdigest(unparsed)];
    assert_eq!(kept.listed, started);
    let faulted = walked(name, &files, &[(&unparsed[..], "production\tmodule\n")]);
    assert_eq!(
        faulted.found,
        Outcome::Raises(Text::from(
            "`<lister>` listed a row of 2 fields: 'production\\tmodule'"
        ))
    );
    assert_eq!(faulted.read, kept.read[..2]);
    assert_eq!(faulted.listed, started);

    let above = |length: usize| {
        let long = "d".repeat(length);
        let files: Vec<(Vec<u8>, Vec<u8>)> = [
            ("mod.rs", "mod a;\n"),
            ("main.rs", "mod a;\n"),
            ("a.rs", ""),
        ]
        .into_iter()
        .map(|(file, content)| {
            let path = format!("src/{long}/d/{file}");
            (path.into_bytes(), content.as_bytes().to_vec())
        })
        .collect();
        let mut built = built("plain_line", &files);
        built.target = built.root.join(format!("src/{long}/d/a.rs"));
        traced(&built.root);
        let found = outcome(built.gated(), &built.root);
        (found, reads_of(&built.root), long)
    };
    let read = |long: &str, file: &str| {
        (
            Text::from(format!("<root>/src/{long}/d/{file}")),
            Text::from("source"),
        )
    };
    let limit = {
        let scratch = Scratch::new("gates-limit");
        let path = std::ffi::CString::new(scratch.0.as_os_str().as_bytes())
            .expect("a scratch path holds no NUL");
        // SAFETY: `path` is a NUL-terminated string that outlives the call, and `pathconf` reads
        // it.
        let limit = unsafe { libc::pathconf(path.as_ptr(), libc::_PC_NAME_MAX) };
        usize::try_from(limit).expect("the scratch directory states its limit for a name")
    };
    let (found, reads, long) = above(limit - 3);
    assert_eq!(
        found,
        refused(&format!(
            "no file above src/{long}/d/mod.rs declares it, and it is no crate root"
        ))
    );
    assert_eq!(reads[..2], [read(&long, "mod.rs"), read(&long, "main.rs")]);
    let (found, reads, long) = above(limit - 2);
    let Outcome::Raises(sentence) = found else {
        panic!("a name one byte past the limit faults, not {found:?}");
    };
    let prefix = format!("'<root>/src/{long}.rs': File name too long");
    assert!(sentence.starts_with(&Text::from(prefix)), "{sentence:?}");
    assert_eq!(reads, [read(&long, "mod.rs")]);
}

fn reply(source: &str) -> &'static Text {
    let Value::Object(rows) = recorded("rows") else {
        panic!("the recorded rows are an object");
    };
    match rows.get(&hexdigest(source.as_bytes())) {
        Some(Value::String(reply)) => reply,
        other => panic!("the lister's rows for {source:?} are a text, not {other:?}"),
    }
}

/// The recorded rows of the lister classify `mod both;` as a `production` `item` when
/// `cfg_attr(unix, path = …)` appears alone or alongside `cfg_attr(test, path = …)`, so the walk
/// refuses the named file as undeclared.
#[test]
fn a_file_named_by_one_path_under_another_option_and_one_under_test_is_undeclared() {
    let unix = |file: &str| format!("#[cfg_attr(unix, path = \"{file}\")]\n");
    let test = |file: &str| format!("#[cfg_attr(test, path = \"{file}\")]\n");
    for (suffix, file, taken) in [("", "both.rs", false), ("_other_file", "part.rs", true)] {
        let stem = file.strip_suffix(".rs").expect("a Rust file");
        let undeclared = refused(&format!(
            "no `mod {stem};` line in src/lib.rs declares src/{file}"
        ));
        let item = "production\titem\tmod both\n";
        assert_eq!(
            *reply(&format!("{}{}mod both;\n", unix(file), test(file))),
            item
        );
        assert_eq!(*reply(&format!("{}mod both;\n", unix(file))), item);
        assert_eq!(
            *reply(&format!("{}mod both;\n", test(file))),
            format!("production\tmodule\tmod both\ngated\tpath\tmod both = {file}\n").as_str()
        );
        assert_eq!(
            agreed(&format!("path_option_and_test{suffix}")),
            undeclared,
            "{file}"
        );
        assert_eq!(
            agreed(&format!("path_option_alone{suffix}")),
            undeclared,
            "{file}"
        );
        assert_eq!(
            agreed(&format!("path_test_alone{suffix}")),
            Outcome::Value(taken),
            "{file}"
        );
    }
}

/// In the undeclared module `src/alone.rs`, a gated `#[path]` settles `src/probe_part.rs`
/// immediately. An ungated `#[path]` requires the walk to resolve `src/alone.rs` first, and that
/// walk's refusal is the answer for `src/probe_part.rs` and for `src/lone_part.rs`.
#[test]
fn a_gated_path_line_settles_its_file_with_no_walk_above_the_line_s_file() {
    let undeclared = refused("no `mod alone;` line in src/lib.rs declares src/alone.rs");
    assert_eq!(
        agreed("gated_path_line_in_undeclared_file"),
        Outcome::Value(true)
    );
    assert_eq!(agreed("ungated_path_line_in_undeclared_file"), undeclared);
    assert_eq!(agreed("plain_path_line_in_undeclared_file"), undeclared);
}

#[test]
fn the_files_above_are_mod_rs_lib_rs_main_rs_and_the_directory_s_file_in_that_order() {
    assert_eq!(
        agreed("four_parents"),
        refused(
            "no `mod b;` line in src/a/mod.rs or src/a/lib.rs or src/a/main.rs or src/a.rs declares src/a/b.rs"
        )
    );
    assert_eq!(listed("four_parents").len(), 4);
}

#[test]
fn a_module_s_name_is_its_file_name_up_to_the_last_dot_of_a_suffix() {
    for (name, sentence) in [
        (
            "stem_two_dots",
            "no `mod a.b;` line in src/lib.rs declares src/a.b.rs",
        ),
        (
            "stem_leading_dot",
            "no `mod .rs;` line in src/lib.rs declares src/.rs",
        ),
        (
            "stem_trailing_dot",
            "no `mod a.;` line in src/lib.rs declares src/a.",
        ),
        (
            "stem_one_dot",
            "no `mod ab;` line in src/lib.rs declares src/ab.rs",
        ),
    ] {
        assert_eq!(agreed(name), refused(sentence), "{name}");
    }
}

#[test]
fn a_code_point_unassigned_in_unicode_13_stands_as_itself_inside_a_path_s_repr() {
    assert_eq!(
        expected("unassigned_directory"),
        refused(
            "its parent module \u{378}/src/lib.rs: source PosixPath('<root>/\\u0378/src/lib.rs') exceeds 10 bytes"
        )
    );
    assert_eq!(
        differing("unassigned_directory"),
        refused(
            "its parent module \u{378}/src/lib.rs: source PosixPath('<root>/\u{378}/src/lib.rs') exceeds 10 bytes"
        )
    );
    assert_eq!(
        agreed("assigned_directory"),
        refused(
            "its parent module x/src/lib.rs: source PosixPath('<root>/x/src/lib.rs') exceeds 10 bytes"
        )
    );
}

/// Each escaped row shares its tree with a plain row, and its target encodes to the plain target's
/// bytes, which decode to the plain target's text. The plain row answers ungated. The walk refuses
/// the escaped target text with a sentence that quotes the escaped spelling.
#[test]
fn a_target_that_spells_a_tracked_name_as_escapes_matches_no_tracked_name() {
    let text = |name: &str, key: &str| match spec(name).get(key) {
        Some(Value::String(text)) => text.clone(),
        other => panic!("{key} of {name} is a text, not {other:?}"),
    };
    for (escaped, plain) in [
        ("escaped_folder", "plain_folder"),
        ("escaped_file_name", "plain_file_name"),
        ("escaped_module_folder", "plain_module_folder"),
        ("escaped_path_row", "plain_path_row"),
        ("escaped_bin_path", "plain_bin_path"),
        ("escaped_bin_name", "plain_bin_name"),
    ] {
        assert_eq!(spec(escaped).get("files"), spec(plain).get("files"));
        let (spelled, decoded) = (text(escaped, "target"), text(plain, "target"));
        assert_ne!(spelled, decoded, "{escaped} spells its target otherwise");
        assert_eq!(bytes(&spelled), bytes(&decoded), "both name one file");
        assert_eq!(Text::from_os(os(&bytes(&spelled)).as_os_str()), decoded);
        assert_eq!(agreed(plain), Outcome::Value(false), "{plain}");
        let Outcome::Refused(sentence) = agreed(escaped) else {
            panic!("{escaped} is refused");
        };
        assert!(sentence.contains(&spelled), "{sentence:?}");
        assert!(!sentence.contains(&decoded), "{sentence:?}");
        if escaped == "escaped_folder" {
            let above = text!(
                "no file above ",
                &spelled,
                " declares it, and it is no crate root"
            );
            assert_eq!(sentence, above);
        }
    }
    assert!(recorded_reads("escaped_folder").is_empty());
    let beside = |name: &str, file: &str| {
        recorded_reads(name)
            .iter()
            .any(|(path, _)| bytes(path).ends_with(file.as_bytes()))
    };
    for (escaped, plain, file) in [
        ("escaped_file_name", "plain_file_name", "/src/st\u{e9}r.rs"),
        ("escaped_path_row", "plain_path_row", "/src/st\u{e9}r.rs"),
        ("escaped_bin_path", "plain_bin_path", "/src/bin/\u{e9}.rs"),
        ("escaped_bin_name", "plain_bin_name", "/src/bin/\u{e9}.rs"),
    ] {
        assert!(
            beside(escaped, file),
            "{escaped} reads {file} as a file beside"
        );
        assert!(!beside(plain, file), "{plain}");
    }
    assert_eq!(
        agreed("escaped_bin_file"),
        Outcome::Value(false),
        "a file of src/bin is a root by its place, whatever its name's spelling"
    );
}

/// For a walk that ends without an answer, `stopped` returns whether the ending is
/// `Stopped::Absent`, beside the refusal the ending holds.
fn stopped(name: &str) -> Result<bool, (bool, Outcome)> {
    stopped_in(name, &recorded_files(name))
}

/// `stopped_in` is [`stopped`] for the case `name` with `files` as its tracked tree.
fn stopped_in(name: &str, files: &[(Vec<u8>, Vec<u8>)]) -> Result<bool, (bool, Outcome)> {
    let mut built = built(name, files);
    let target = Text::from_os(built.target.as_os_str());
    let found = stopped_gates(&mut built.sources, &target);
    found.map_err(|stopped| {
        let absent = matches!(stopped, Stopped::Absent(_));
        (absent, outcome(Err(stopped.refusal()), &built.root))
    })
}

/// In `plain_line`, `mod a;` in `src/lib.rs` makes `src/a.rs` ungated.
#[test]
fn a_target_that_no_line_of_the_files_above_declares_ends_the_walk_as_absent() {
    for name in ["no_line", "no_line_two_parents"] {
        assert_eq!(stopped(name), Err((true, expected(name))), "{name}");
    }
    assert_eq!(
        expected("no_line"),
        refused("no `mod a;` line in src/lib.rs declares src/a.rs")
    );
    assert_eq!(stopped("plain_line"), Ok(false));
}

/// In `manifest_in_module_directory`, a tracked `src/Cargo.toml` makes `src/a.rs` a root.
#[test]
fn a_target_with_no_file_above_and_no_manifest_ends_the_walk_as_absent() {
    let name = "no_file_above";
    assert_eq!(stopped(name), Err((true, expected(name))));
    assert_eq!(
        expected(name),
        refused("no file above src/a.rs declares it, and it is no crate root")
    );
    assert_eq!(stopped("manifest_in_module_directory"), Ok(false));
}

/// The target's walk classifies nested absences and listing failures as `Other`.
/// `parent_within_limit` returns an absence end of the walk above a file that declares the target,
/// and `beside_production` one of the walk above a file beside it. In `parent_refused`, the lister
/// cannot parse `src/lib.rs`. In `no_repository`, `git ls-files` exits with status 128 outside a
/// Git repository. In `later_parent_walked` the walk above `src/main.rs`, which declares the
/// target, ends at an absence: the walk keeps that refusal and reads on, and the ungated line of
/// `src/lib.rs` answers ungated. With that line gated, and with `src/lib.rs` empty, the walk finds
/// no ungated placement and the kept refusal is its answer, as `Other`. The fourth tree of
/// [`a_line_that_places_a_file_decides_beside_a_file_above_that_no_file_declares`] is the same
/// arrangement with the gated line and holds the kept sentence.
#[test]
fn a_refusal_from_a_walk_above_or_beside_the_target_ends_the_walk_as_other() {
    for name in [
        "parent_within_limit",
        "beside_production",
        "parent_refused",
        "no_repository",
    ] {
        assert_eq!(stopped(name), Err((false, expected(name))), "{name}");
    }
    assert_eq!(
        expected("parent_within_limit"),
        refused("no file above src/lib.rs declares it, and it is no crate root")
    );
    let name = "later_parent_walked";
    assert_eq!(stopped(name), Ok(false));
    let files = recorded_files(name);
    assert_eq!(files[1], (b"src/lib.rs".to_vec(), b"mod a;\n".to_vec()));
    for line in [&b"#[cfg(test)]\nmod a;\n"[..], b""] {
        let mut files = files.clone();
        files[1].1 = line.to_vec();
        let kept = refused("no `mod main;` line in src/lib.rs declares src/main.rs");
        assert_eq!(stopped_in(name, &files), Err((false, kept)));
    }
}

/// The manifest of `nested_manifest_moved` is the text of the manifest row `deepest_tree`: a `lib`
/// whose `path` is an integer, and under `at` 80 nested inline tables that each hold one key of 80
/// parts. The walk reads it for `src/lib.rs` and refuses the file. Without the `lib` line the same
/// nesting leaves `src/lib.rs` the library's root, and the walk answers ungated. With `0x` in the
/// place of the innermost integer of that second manifest the walk refuses the file again.
#[test]
fn a_manifest_of_80_nested_tables_with_keys_of_80_parts_is_decoded_behind_the_walk_s_read() {
    let (root, moved, leaf) = (
        "nested_manifest_root",
        "nested_manifest_moved",
        "nested_manifest_invalid_leaf",
    );
    let nested = manifest("deepest_tree").0.as_bytes().to_vec();
    let mut files = recorded_files(moved);
    assert_eq!(files[0], (b"Cargo.toml".to_vec(), nested.clone()));
    let line = b"lib = { path = 1 }\n";
    files[0].1 = nested.strip_prefix(line).expect("a lib line").to_vec();
    assert_eq!(recorded_files(root), files);
    let text = String::from_utf8(files[0].1.clone()).expect("the manifest is UTF-8");
    assert_eq!(text.matches(" = 1 }").count(), 1);
    files[0].1 = text.replacen(" = 1 }", " = 0x }", 1).into_bytes();
    assert_eq!(recorded_files(leaf), files);
    let read = [(Text::from("<root>/Cargo.toml"), Text::from("manifest"))];
    for name in [root, moved, leaf] {
        assert_eq!(recorded_reads(name), read, "{name}");
    }
    assert_eq!(agreed(root), Outcome::Value(false));
    for name in [moved, leaf] {
        assert_eq!(
            agreed(name),
            refused("no file above src/lib.rs declares it, and it is no crate root"),
            "{name}"
        );
    }
}

#[test]
fn a_walk_of_more_than_512_entries_on_a_trail_of_two_files_answers() {
    let name = "wide_path_rows";
    let files = recorded_files(name);
    let lines = String::from_utf8(content_of(&files, "d/lib.rs").to_vec()).expect("UTF-8");
    assert_eq!(lines.matches("#[path = \"x.rs\"]\nmod m").count(), 513);
    assert_eq!(agreed(name), Outcome::Value(false));
    let reads = recorded_reads(name);
    let probe = (Text::from("<root>/d/probe.rs"), Text::from("source"));
    assert_eq!(reads.iter().filter(|read| **read == probe).count(), 513);
    assert_eq!(reads.len(), 515);
}

#[test]
fn a_recorded_path_that_leaves_the_scratch_tree_is_refused_ahead_of_any_change() {
    let sentinel = Scratch::new("gates-sentinel");
    let kept = sentinel.0.join("kept");
    fs::write(&kept, b"kept\n").expect("the sentinel is written");
    let mode = |path: &Path| {
        let status = fs::symlink_metadata(path).expect("the sentinel stands");
        status.permissions().mode()
    };
    let before = mode(&kept);
    let absolute = Text::from_os(kept.as_os_str());
    let plain = spec("plain_line");
    let files = recorded_files("plain_line");
    let text = |path: &Text| Value::String(path.clone());
    let mut refusals = 0;
    let digest = hexdigest(b"mod a;\n");
    for path in [
        absolute,
        Text::from("../escaped"),
        Text::from("src/../../escaped"),
        Text::from("<above>/../escaped"),
        Text::from("src//a.rs"),
        Text::from("./a.rs"),
        Text::new(),
        Text::from("<above>/cargo/cargo"),
        Text::from(format!("<above>/rust/{digest}")),
        Text::from(".git"),
        Text::from("<above>/.git"),
        Text::from("src/.git/config"),
    ] {
        let mut held = Object::new();
        held.insert(path.clone(), Value::Integer(0_u64.into()));
        let mut linked = Object::new();
        linked.insert(path.clone(), Value::String(Text::from("target")));
        let mut planted = files.clone();
        planted.push((bytes(&path), b"planted\n".to_vec()));
        let members = [
            ("tree", text(&path), None),
            ("files", Value::Null, Some(&planted)),
            ("links", Value::Object(linked), None),
            ("dirs", Value::Array(vec![text(&path)]), None),
            ("gone", Value::Array(vec![text(&path)]), None),
            ("modes", Value::Object(held), None),
        ];
        for (member, value, given) in members {
            let mut case = plain.clone();
            if given.is_none() {
                case.insert(member, value);
            }
            let given = given.unwrap_or(&files);
            let caught = std::panic::catch_unwind(|| built_from(&case, given).root);
            let payload = caught.expect_err("a path that leaves the tree panics");
            let message = payload.downcast_ref::<String>().expect("a message");
            let prefix = format!("plain_line: {member} holds ");
            assert!(message.starts_with(&prefix), "{message}");
            refusals += 1;
            assert_eq!(fs::read(&kept).expect("the sentinel stands"), b"kept\n");
            assert_eq!(mode(&kept), before, "{member}");
            let names: Vec<_> = fs::read_dir(&sentinel.0)
                .expect("the sentinel's directory is listed")
                .map(|entry| entry.expect("an entry").file_name())
                .collect();
            assert_eq!(names, ["kept"], "{member}");
        }
    }
    assert_eq!(refusals, 72);
    let Value::Array(cases) = recorded("parent_gates") else {
        panic!("the recorded cases are an array");
    };
    for case in cases {
        let Value::Object(case) = case else {
            panic!("a recorded case is an object");
        };
        let Some(Value::String(name)) = case.get("name") else {
            panic!("a recorded case is named");
        };
        destinations(
            case,
            &recorded_files(name.to_str().expect("a name is UTF-8")),
        );
    }
    assert_eq!(cases.len(), 237);
    assert!(built_from(plain, &files).root.is_dir());
}
