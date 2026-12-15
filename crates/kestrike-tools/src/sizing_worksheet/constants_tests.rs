use std::cell::{Cell, RefCell};
use std::ffi::{CString, OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock};

use super::{
    Constants, Entry, anchored, constant, crate_constants, declared, production, rust_constants,
    walked,
};
use crate::hit_gate::test_support::sparse;
use crate::hit_gate::{Kind, READ_LIMIT, Refusal};
use crate::json::{self, Integer, Object, Value};
use crate::measurement_frame::replay::replay;
use crate::measurement_frame::test_support::{items, members};
use crate::measurement_frame::tracked_tree::{git, repository, sources, starts};
use crate::measurement_frame::{Anchor, Sources, resolve};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::text::{Text, text};

/// `checked` returns the document whose first member `recorded` names the commit of 40 hexadecimal
/// digits, the interpreter's release and the commands that recorded it, and an error otherwise.
fn checked(document: Value) -> Result<Object, String> {
    let Value::Object(document) = document else {
        return Err("the recorded document is no object".to_owned());
    };
    let recorded = match document.iter().next() {
        Some((first, Value::Object(recorded))) if *first == "recorded" => recorded.clone(),
        _ => Object::new(),
    };
    let commit = |value: &Value| {
        matches!(value, Value::String(commit) if commit.len() == 40
            && commit.to_str().is_some_and(|commit| commit.bytes().all(|byte| byte.is_ascii_hexdigit())))
    };
    let filled = |value: &Value| matches!(value, Value::String(text) if !text.is_empty());
    let commands = |value: &Value| matches!(value, Value::Array(commands) if !commands.is_empty() && commands.iter().all(filled));
    for (key, held) in [
        ("commit", recorded.get("commit").is_some_and(commit)),
        ("python", recorded.get("python").is_some_and(filled)),
        ("commands", recorded.get("commands").is_some_and(commands)),
    ] {
        if !held {
            return Err(format!(
                "the recorded document's first member names no {key}"
            ));
        }
    }
    Ok(document)
}

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| {
    let document = json::parse_unique(include_str!("constants_recorded.json"))
        .expect("the recorded document is JSON");
    checked(document).unwrap_or_else(|problem| panic!("{problem}"))
});

fn word(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a recorded text is UTF-8"),
        other => panic!("a text, not {other:?}"),
    }
}

fn pairs<'v>(tree: &'v Object, key: &str) -> Vec<(&'v str, &'v str)> {
    tree.get(key)
        .map_or(&[][..], items)
        .iter()
        .map(|pair| match items(pair) {
            [first, second] => (word(first), word(second)),
            other => panic!("{key} holds pairs, not {other:?}"),
        })
        .collect()
}

fn names<'v>(tree: &'v Object, key: &str) -> Vec<&'v str> {
    tree.get(key)
        .map_or(&[][..], items)
        .iter()
        .map(word)
        .collect()
}

fn case(name: &str) -> &'static Object {
    items(DOCUMENT.get("cases").expect("the document holds its cases"))
        .iter()
        .map(members)
        .find(|case| word(case.get("name").expect("a case is named")) == name)
        .unwrap_or_else(|| panic!("the recorded cases hold {name}"))
}

fn tree(case: &'static Object, label: &str) -> &'static Object {
    items(case.get("trees").expect("a case holds its trees"))
        .iter()
        .map(members)
        .find(|tree| word(tree.get("label").expect("a tree is labelled")) == label)
        .unwrap_or_else(|| panic!("the case holds the tree {label}"))
}

/// One recorded tree in a scratch repository, with the replaying lister's stand-ins in a scratch
/// directory of their own, beside every recorded reply and the tree's own replies.
struct Planted {
    _tree: Scratch,
    _stand_ins: Scratch,
    root: PathBuf,
    cargo: PathBuf,
    log: PathBuf,
}

fn written(path: &Path, bytes: &[u8]) -> fs::File {
    fs::create_dir_all(path.parent().expect("a file has a directory"))
        .expect("the file's directory is made");
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    file.write_all(bytes).expect("the file is written");
    file
}

fn oversized(path: &Path) {
    over(path, READ_LIMIT);
}

fn over(path: &Path, limit: u64) {
    sparse(&written(path, b""), limit + 1);
}

fn replied(rows: &Path, root: &Path, path: &str, reply: &str) {
    fs::write(rows.join(digest(root, path)), reply).expect("the reply is written");
}

fn digest(root: &Path, path: &str) -> String {
    let data = fs::read(root.join(path)).expect("the replied file is read");
    hexdigest(String::from_utf8_lossy(&data).as_bytes())
}

fn plain(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(name) if name != ".git"))
}

/// `placed` returns an error unless each path the tree plants is [`plain`], stands once among the
/// tree's paths and has only directories as planted ancestors. `planted` calls `placed`
/// ahead of its first write, so each write lands inside the scratch repository. `planted`
/// replaces each `<root>` in a link target with the scratch repository path.
fn placed(tree: &Object) -> Result<(), String> {
    let firsts = |key: &str| pairs(tree, key).into_iter().map(|(path, _)| path);
    let directories = names(tree, "directories");
    let paths: Vec<&str> = firsts("files")
        .chain(firsts("untracked"))
        .chain(directories.iter().copied())
        .chain(firsts("links"))
        .chain(names(tree, "fifos"))
        .chain(names(tree, "oversized"))
        .collect();
    for (at, path) in paths.iter().enumerate() {
        if !plain(path) {
            return Err(format!(
                "a planted path is relative and of plain names, not {path:?}"
            ));
        }
        let same = |held: &&str| Path::new(held) == Path::new(path);
        if paths[..at].iter().any(same) {
            return Err(format!("a planted path stands once, not {path:?}"));
        }
        if paths.iter().any(|held| {
            !same(held) && Path::new(path).starts_with(held) && !directories.contains(held)
        }) {
            return Err(format!(
                "a planted path stands below a planted directory alone, not {path:?}"
            ));
        }
    }
    match firsts("replies").find(|path| !firsts("files").any(|file| file == *path)) {
        Some(path) => Err(format!("a reply answers a planted file, not {path:?}")),
        None => Ok(()),
    }
}

fn planted(tree: &Object) -> Planted {
    placed(tree).unwrap_or_else(|problem| panic!("{problem}"));
    let files: Vec<(&str, &[u8])> = pairs(tree, "files")
        .into_iter()
        .map(|(path, text)| (path, text.as_bytes()))
        .collect();
    let scratch = repository("constants", &files);
    let root = scratch.0.clone();
    let shown = root.to_str().expect("a scratch path is UTF-8").to_owned();
    for (path, text) in pairs(tree, "untracked") {
        written(&root.join(path), text.as_bytes());
    }
    for path in names(tree, "directories") {
        fs::create_dir_all(root.join(path)).expect("the directory is made");
    }
    for (link, target) in pairs(tree, "links") {
        symlink(target.replace("<root>", &shown), root.join(link)).expect("the link is made");
    }
    for fifo in names(tree, "fifos") {
        let path = CString::new(root.join(fifo).as_os_str().as_bytes())
            .expect("a scratch path holds no NUL");
        // SAFETY: `path` is a NUL-terminated string that outlives the call.
        let made = unsafe { libc::mkfifo(path.as_ptr(), 0o600) };
        assert_eq!(
            made,
            0,
            "the FIFO is made: {}",
            std::io::Error::last_os_error()
        );
    }
    for path in names(tree, "oversized") {
        oversized(&root.join(path));
    }
    let stand_ins = Scratch::new("constants-lister");
    let cargo = replay(&stand_ins.0);
    let rows = stand_ins.0.join("rust");
    for (member, suffix) in [("rows", ""), ("refused", ".refused")] {
        for (digest, reply) in members(
            DOCUMENT
                .get(member)
                .expect("the document holds its replies"),
        )
        .iter()
        {
            let digest = digest.to_string();
            assert!(
                digest.len() == 64
                    && digest
                        .bytes()
                        .all(|byte| b"0123456789abcdef".contains(&byte)),
                "a reply stands under a SHA-256 digest, not {digest:?}"
            );
            fs::write(rows.join(format!("{digest}{suffix}")), word(reply))
                .expect("the reply is written");
        }
    }
    for (path, reply) in pairs(tree, "replies") {
        replied(&rows, &root, path, reply);
    }
    Planted {
        _tree: scratch,
        _stand_ins: stand_ins,
        root,
        cargo,
        log: rows.join("listed.log"),
    }
}

impl Planted {
    fn sources(&self) -> Sources {
        sources(&self.root).with_cargo(self.cargo.clone().into())
    }

    fn path(&self, path: &str) -> Text {
        Text::from_os(self.root.join(path).as_os_str())
    }

    fn shown(&self, text: &Text) -> Value {
        let root = Text::from_os(self.root.as_os_str());
        Value::String(text.replace(&root, &Text::from("<root>")))
    }

    /// `starts` counts the lines of the replaying lister's log, one for each start.
    fn starts(&self) -> usize {
        starts(&self.log).len()
    }

    fn refusal(&self, refusal: &Refusal) -> Value {
        let mut answer = Object::new();
        match refusal.kind() {
            Kind::Refused => answer.insert("refused", self.shown(refusal.sentence())),
            Kind::Fault => answer.insert("fault", self.shown(refusal.sentence())),
        }
        Value::Object(answer)
    }

    /// `asked` returns the library's answer to `ask` in the form the recorder writes the
    /// script's: a number or null for `constant`, the pairs for `declared`, the file's table of
    /// production constants by name for `items`, and an object naming a refusal's sentence or a
    /// fault.
    fn asked(&self, sources: &mut Sources, constants: &mut Constants, ask: &Object) -> Value {
        if let Some(path) = ask.get("items") {
            let path = self.path(word(path));
            return match rust_constants(sources, constants, &path) {
                Ok(items) => {
                    let mut names: Vec<&Text> = items.keys().collect();
                    names.sort();
                    let table = names.into_iter().map(|name| {
                        let rows = items[name].iter().map(|item| {
                            let value = item.value.as_deref().cloned();
                            Value::Array(vec![
                                Value::String(item.symbol.clone()),
                                value.map_or(Value::Null, Value::String),
                            ])
                        });
                        Value::Array(vec![
                            Value::String(name.clone()),
                            Value::Array(rows.collect()),
                        ])
                    });
                    Value::Array(table.collect())
                }
                Err(refusal) => self.refusal(&refusal),
            };
        }
        let (call, query) = match (ask.get("constant"), ask.get("declared")) {
            (Some(query), None) => ("constant", query),
            (None, Some(query)) => ("declared", query),
            _ => panic!("an ask names one call: {ask:?}"),
        };
        let [path, name] = items(query) else {
            panic!("an ask names a path and a name: {ask:?}");
        };
        let (path, name) = (self.path(word(path)), Text::from(word(name)));
        if call == "constant" {
            return match constant(sources, constants, &path, &name) {
                Ok(Some(value)) => Value::Integer(
                    Integer::from_digits(false, &value.to_string())
                        .expect("a u128 is decimal digits"),
                ),
                Ok(None) => Value::Null,
                Err(refusal) => self.refusal(&refusal),
            };
        }
        match declared(sources, constants, &path, &name) {
            Ok(found) => Value::Array(
                found
                    .iter()
                    .map(|(file, value)| {
                        let value = value.clone().map_or(Value::Null, Value::String);
                        Value::Array(vec![self.shown(file), value])
                    })
                    .collect(),
            ),
            Err(refusal) => self.refusal(&refusal),
        }
    }
}

fn cut(answer: &Value, upto: Option<&str>) -> String {
    let dumped = json::dump(answer);
    let (Some(upto), Value::Object(refused)) = (upto, answer) else {
        return dumped;
    };
    let (key, sentence) = ["refused", "fault"]
        .into_iter()
        .find_map(|key| refused.get(key).map(|sentence| (key, word(sentence))))
        .expect("an ask cut through upto is refused or faults");
    let end = sentence
        .find(upto)
        .unwrap_or_else(|| panic!("{sentence:?} holds {upto:?}"));
    format!("{key}: {}", &sentence[..end + upto.len()])
}

/// `expected` returns the recorded `script` answer unless the ask supplies `library`. When
/// `library` is present, `expected` requires `differs` and asserts that the JSON dumps of `library`
/// and `script` differ. An ask without `library` holds a `script` that is a value, a list of
/// declarations or an object of the one member `refused`.
fn expected(ask: &Object) -> &Value {
    let script = ask
        .get("script")
        .expect("each ask holds the script's answer");
    match ask.get("library") {
        None => {
            assert!(
                !matches!(script, Value::Object(answer)
                    if answer.len() != 1 || answer.get("refused").is_none()),
                "an ask whose script raises states the library's answer: {ask:?}"
            );
            script
        }
        Some(library) => {
            assert!(
                matches!(ask.get("differs"), Some(Value::String(named)) if !named.is_empty()),
                "a library answer names its difference"
            );
            assert_ne!(json::dump(library), json::dump(script), "{ask:?}");
            library
        }
    }
}

fn check(planted: &Planted, sources: &mut Sources, constants: &mut Constants, ask: &Object) {
    let upto = ask.get("upto").map(word);
    let found = planted.asked(sources, constants, ask);
    assert_eq!(cut(&found, upto), cut(expected(ask), upto), "{ask:?}");
}

/// `answers` plants each tree of the recorded case `name` and asserts that each ask's answer equals
/// [`expected`], through the first `upto` for a cut refusal and in full otherwise. All asks of a
/// tree share one `Constants`, and each tree holds an ask. `answers` returns the total ask count.
fn answers(name: &str) -> usize {
    let case = case(name);
    let mut count = 0;
    for tree in items(case.get("trees").expect("a case holds its trees"))
        .iter()
        .map(members)
    {
        let planted = planted(tree);
        let mut sources = planted.sources();
        let mut constants = Constants::new();
        let asks = items(tree.get("asks").expect("a tree holds its asks"));
        assert!(!asks.is_empty(), "each tree of {name} holds an ask");
        for ask in asks.iter().map(members) {
            check(&planted, &mut sources, &mut constants, ask);
            count += 1;
        }
    }
    assert!(count > 0, "{name} holds a tree");
    count
}

fn file(tree: &'static Object, path: &str) -> &'static str {
    pairs(tree, "files")
        .into_iter()
        .find_map(|(held, text)| (held == path).then_some(text))
        .unwrap_or_else(|| panic!("the tree holds {path}"))
}

fn ask(tree: &'static Object, at: usize) -> &'static Object {
    members(&items(tree.get("asks").expect("a tree holds its asks"))[at])
}

#[test]
fn a_planted_path_is_relative_and_of_plain_names() {
    for path in [
        "crate/src/lib.rs",
        "crate/src/m\u{f3}dulo.rs",
        "crate/.hidden/x.rs",
    ] {
        assert!(plain(path), "{path}");
    }
    for path in [
        "",
        "/crate/src/lib.rs",
        "../lib.rs",
        "crate/../../lib.rs",
        ".git/config",
        "crate/.git/hooks/pre-commit",
    ] {
        assert!(!plain(path), "{path}");
    }
}

#[test]
fn a_tree_with_a_path_outside_the_scratch_repository_is_refused_before_a_write() {
    let tree = |members: &str| match json::parse(members).expect("the tree is JSON") {
        Value::Object(tree) => tree,
        other => panic!("a tree is an object, not {other:?}"),
    };
    let recorded = items(DOCUMENT.get("cases").expect("the document holds its cases"))
        .iter()
        .flat_map(|case| items(members(case).get("trees").expect("a case holds its trees")));
    for recorded in recorded {
        assert_eq!(placed(members(recorded)), Ok(()));
    }
    assert_eq!(
        placed(&tree(
            r#"{"files": [["a.rs", ""]], "links": [["l", "/t"]], "replies": [["a.rs", ""]]}"#
        )),
        Ok(())
    );
    for refused in [
        r#"{"files": [["../a.rs", ""]]}"#,
        r#"{"files": [["/a.rs", ""]]}"#,
        r#"{"files": [["a.rs", ""]], "untracked": [[".git/config", ""]]}"#,
        r#"{"files": [["a.rs", ""]], "directories": ["d/../.."]}"#,
        r#"{"files": [["a.rs", ""]], "fifos": [""]}"#,
        r#"{"files": [["a.rs", ""]], "links": [["../l", "a.rs"]]}"#,
        r#"{"files": [["a.rs", ""]], "links": [["l", "/t"]], "oversized": ["l/big.rs"]}"#,
        r#"{"files": [["a.rs", ""]], "links": [["l", "/t"]], "oversized": ["l"]}"#,
        r#"{"files": [["a.rs", ""], ["a.rs", ""]]}"#,
        r#"{"files": [["d/a.rs", ""], ["d//a.rs", ""]]}"#,
        r#"{"files": [["a.rs", ""], ["a.rs/b.rs", ""]]}"#,
        r#"{"files": [["a.rs", ""]], "replies": [["../a.rs", ""]]}"#,
    ] {
        assert!(placed(&tree(refused)).is_err(), "{refused}");
    }
    let outside = Scratch::new("constants-outside");
    let name = outside.0.file_name().expect("the directory is named");
    let name = name.to_str().expect("a scratch name is UTF-8");
    let escaping = tree(&format!(
        r#"{{"files": [["a.rs", ""]], "untracked": [["../{name}/planted.rs", ""]]}}"#
    ));
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| planted(&escaping)));
    assert!(refused.is_err(), "the tree is refused");
    assert_eq!(fs::read_dir(&outside.0).expect("lists").count(), 0);
    let inside = Scratch::new("constants-inside");
    written(&inside.0.join(format!("../{name}/planted.rs")), b"");
    assert_eq!(fs::read_dir(&outside.0).expect("lists").count(), 1);
}

#[test]
fn a_rust_constant_evaluates_from_its_file_or_reads_as_none() {
    assert_eq!(
        answers("a_rust_constant_evaluates_from_its_file_or_reads_as_none"),
        10
    );
}

#[test]
fn a_cast_keeps_a_value_its_integer_target_holds_and_reads_as_none_otherwise() {
    assert_eq!(
        answers("a_cast_keeps_a_value_its_integer_target_holds_and_reads_as_none_otherwise"),
        14
    );
}

#[test]
fn a_rust_constant_reads_production_declarations_alone() {
    assert_eq!(
        answers("a_rust_constant_reads_production_declarations_alone"),
        11
    );
}

#[test]
fn each_operator_gives_its_value_and_an_operator_outside_the_six_reads_none() {
    answers("each_operator_gives_its_value_and_an_operator_outside_the_six_reads_none");
}

#[test]
fn a_zero_divisor_reads_none_beside_a_nonzero_one() {
    answers("a_zero_divisor_reads_none_beside_a_nonzero_one");
}

#[test]
fn a_difference_below_zero_reads_none_and_so_does_a_sum_behind_it() {
    answers("a_difference_below_zero_reads_none_and_so_does_a_sum_behind_it");
}

#[test]
fn each_cast_keeps_its_largest_value_and_reads_none_one_above() {
    assert_eq!(
        answers("each_cast_keeps_its_largest_value_and_reads_none_one_above"),
        24
    );
}

#[test]
fn a_cast_to_a_type_outside_the_twelve_reads_none_beside_one_inside() {
    answers("a_cast_to_a_type_outside_the_twelve_reads_none_beside_one_inside");
}

#[test]
fn a_path_not_rooted_at_crate_reads_none_beside_one_that_is() {
    answers("a_path_not_rooted_at_crate_reads_none_beside_one_that_is");
}

/// `rooted` plants the recorded tree `rooted`, whose `crate/src/lib.rs` declares `MIDDLE` as
/// `crate::outer::inner::B`, applies `edits` to it and asks for `MIDDLE`.
fn rooted(edits: &[Edit]) -> (Planted, Result<Option<u128>, Refusal>) {
    let case = case("a_path_not_rooted_at_crate_reads_none_beside_one_that_is");
    let planted = planted(tree(case, "rooted"));
    edited(&planted, edits);
    let found = middle(&planted, "crate/src/lib.rs");
    (planted, found)
}

/// `edited` applies `edits` in order: it writes each file, making the file's directory where
/// needed, adds the file to the index and, if the edit includes a reply, stores the stand-in reply
/// under the file's bytes.
fn edited<P: AsRef<str>>(planted: &Planted, edits: &[(P, &[u8], Option<&str>)]) {
    let rows = planted
        .log
        .parent()
        .expect("the log stands beside the rows");
    for (path, bytes, reply) in edits {
        let path = path.as_ref();
        let file = planted.root.join(path);
        fs::create_dir_all(file.parent().expect("a file has a directory"))
            .expect("the file's directory is made");
        fs::write(file, bytes).expect("the file is written");
        git(&planted.root, &["add", "--", path]);
        if let Some(reply) = reply {
            replied(rows, &planted.root, path, reply);
        }
    }
}

/// `middle` asks a fresh `Sources` for `MIDDLE`, so the lookup starts every child anew.
fn middle(planted: &Planted, file: &str) -> Result<Option<u128>, Refusal> {
    middle_under(planted, &mut planted.sources(), file)
}

fn middle_under(
    planted: &Planted,
    sources: &mut Sources,
    file: &str,
) -> Result<Option<u128>, Refusal> {
    let (path, name) = (planted.path(file), Text::from("MIDDLE"));
    constant(sources, &mut Constants::new(), &path, &name)
}

type Edit = (&'static str, &'static [u8], Option<&'static str>);

const LAYOUT: &str = "crate/src/layout.rs";
const MARRED: Edit = ("crate/src/outer/mod.rs", b"pub mod inner;\n// \xff\n", None);
const SECOND: Edit = (
    LAYOUT,
    b"pub const A: usize = 4;\npub const B: usize = 7;\n",
    Some(
        "production\titem\tpub const A\nproduction\tvalue\tpub const A = 4\n\
         production\titem\tpub const B\nproduction\tvalue\tpub const B = 7\n",
    ),
);
const STRAY: &str = "crate/src/outer/main.rs";

fn refused_source(planted: &Planted, found: Result<Option<u128>, Refusal>) -> String {
    let refusal = found.expect_err("the lookup is refused");
    assert_eq!(refusal.kind(), Kind::Refused);
    word(&planted.shown(refusal.sentence())).to_owned()
}

/// `crate/src/outer/mod.rs` declares the module of `crate/src/outer/inner.rs`, the one file that
/// declares `B`. With the byte 0xFF in a comment of that parent, the crate scan for `B` refuses
/// the file at its byte 18, ahead of the walk above `inner.rs`: the sentence names the file as
/// the Rust source, where the walk's names a parent module. The recorded tree gives 9.
#[test]
fn a_crate_source_that_is_not_utf_8_refuses_a_lookup_across_the_crate() {
    assert_eq!(rooted(&[]).1, Ok(Some(9)));
    let (planted, found) = rooted(&[MARRED]);
    assert_eq!(
        refused_source(&planted, found),
        "Rust source <root>/crate/src/outer/mod.rs: the bytes are not UTF-8 from byte 18"
    );
}

/// With a second production declaration of `B` in `crate/src/layout.rs`, lookup returns `Ok(None)`.
/// With the byte 0xFF in `crate/src/outer/mod.rs`, the crate scan refuses that file before the
/// lookup counts the declarations of `B` and walks above `crate/src/outer/inner.rs`. The crate
/// scan also reads `crate/src/outer/main.rs`, a tracked file
/// outside the declared module tree: valid UTF-8 preserves `Ok(None)`, and with the byte 0xFF the
/// crate scan refuses it.
#[test]
fn a_crate_source_that_is_not_utf_8_refuses_a_name_with_a_second_declaration() {
    assert_eq!(rooted(&[SECOND]).1, Ok(None));
    let (planted, found) = rooted(&[SECOND, MARRED]);
    assert_eq!(
        refused_source(&planted, found),
        "Rust source <root>/crate/src/outer/mod.rs: the bytes are not UTF-8 from byte 18"
    );
    assert_eq!(
        rooted(&[SECOND, (STRAY, b"// stray\n", Some(""))]).1,
        Ok(None)
    );
    let (planted, found) = rooted(&[SECOND, (STRAY, b"// \xff\n", None)]);
    assert_eq!(
        refused_source(&planted, found),
        "Rust source <root>/crate/src/outer/main.rs: the bytes are not UTF-8 from byte 3"
    );
}

/// `rust_constants` checks UTF-8 before starting the stand-in, so invalid bytes in a trailing
/// comment cause a refusal at the first invalid byte.
#[test]
fn a_file_of_constants_that_is_not_utf_8_is_refused() {
    let case = case("a_path_not_rooted_at_crate_reads_none_beside_one_that_is");
    let listed = |bytes: Option<&[u8]>| {
        let planted = planted(tree(case, "rooted"));
        if let Some(bytes) = bytes {
            fs::write(planted.root.join(LAYOUT), bytes).expect("the file is rewritten");
        }
        let (mut sources, mut constants) = (planted.sources(), Constants::new());
        let found = rust_constants(&mut sources, &mut constants, &planted.path(LAYOUT));
        let found = found.map(|items| items.keys().cloned().collect::<Vec<Text>>());
        (
            planted.starts(),
            found.map_err(|refusal| planted.refusal(&refusal)),
        )
    };
    assert_eq!(listed(None), (1, Ok(vec![Text::from("A")])));
    let (starts, found) = listed(Some(b"pub const A: usize = 4;\n// \xff\n"));
    let sentence = "Rust source <root>/crate/src/layout.rs: the bytes are not UTF-8 from byte 27";
    let mut refused = Object::new();
    refused.insert("refused", Value::String(Text::from(sentence)));
    assert_eq!((starts, found), (0, Err(Value::Object(refused))));
}

#[test]
fn eight_declarations_on_a_path_give_a_value_and_nine_read_none() {
    answers("eight_declarations_on_a_path_give_a_value_and_nine_read_none");
}

#[test]
fn a_value_text_of_2048_code_points_reads_and_one_of_2049_does_not() {
    answers("a_value_text_of_2048_code_points_reads_and_one_of_2049_does_not");
}

#[test]
fn two_hundred_open_parentheses_read_and_two_hundred_and_one_do_not() {
    answers("two_hundred_open_parentheses_read_and_two_hundred_and_one_do_not");
}

#[test]
fn a_keyword_as_a_name_or_a_path_segment_reads_none_beside_another_word() {
    answers("a_keyword_as_a_name_or_a_path_segment_reads_none_beside_another_word");
}

#[test]
fn a_value_past_128_bits_reads_none_where_the_script_keeps_its_value() {
    answers("a_value_past_128_bits_reads_none_where_the_script_keeps_its_value");
}

#[test]
fn a_name_outside_ascii_reads_none_where_the_script_reads_its_constant() {
    answers("a_name_outside_ascii_reads_none_where_the_script_reads_its_constant");
}

#[test]
fn a_raw_identifier_reads_none_where_the_script_reads_the_name_r() {
    answers("a_raw_identifier_reads_none_where_the_script_reads_the_name_r");
}

#[test]
fn a_spelling_the_lister_never_writes_reads_none_where_the_script_evaluates_it() {
    answers("a_spelling_the_lister_never_writes_reads_none_where_the_script_evaluates_it");
}

#[test]
fn a_value_row_without_an_equals_sign_is_a_fault_beside_one_with_it() {
    answers("a_value_row_without_an_equals_sign_is_a_fault_beside_one_with_it");
}

#[test]
fn a_file_the_lister_refuses_is_refused_beside_one_it_lists() {
    answers("a_file_the_lister_refuses_is_refused_beside_one_it_lists");
}

#[test]
fn a_file_the_reader_refuses_is_refused_beside_one_it_reads() {
    answers("a_file_the_reader_refuses_is_refused_beside_one_it_reads");
}

#[test]
fn an_untracked_rust_file_counts_in_its_crate_table_beside_the_tree_without_it() {
    answers("an_untracked_rust_file_counts_in_its_crate_table_beside_the_tree_without_it");
}

#[test]
fn a_linked_directory_is_not_entered_beside_the_same_directory_unlinked() {
    answers("a_linked_directory_is_not_entered_beside_the_same_directory_unlinked");
}

#[test]
fn a_directory_named_like_a_rust_file_is_not_read_beside_a_file_of_that_name() {
    answers("a_directory_named_like_a_rust_file_is_not_read_beside_a_file_of_that_name");
}

#[test]
fn a_crate_file_the_reader_refuses_is_refused_beside_the_crate_without_it() {
    answers("a_crate_file_the_reader_refuses_is_refused_beside_the_crate_without_it");
}

#[test]
fn each_way_to_none_reads_none_beside_a_control_row_that_gives_a_value() {
    answers("each_way_to_none_reads_none_beside_a_control_row_that_gives_a_value");
}

#[test]
fn each_operand_is_evaluated_where_another_reads_none_and_a_raw_identifier_evaluates_none() {
    answers(
        "each_operand_is_evaluated_where_another_reads_none_and_a_raw_identifier_evaluates_none",
    );
}

#[test]
fn the_crate_table_finds_a_name_at_word_boundaries_behind_any_white_space() {
    answers("the_crate_table_finds_a_name_at_word_boundaries_behind_any_white_space");
}

#[test]
fn a_hidden_directory_counts_in_the_crate_table_and_a_linked_file_is_refused_beside_the_tree_without_them()
 {
    answers(
        "a_hidden_directory_counts_in_the_crate_table_and_a_linked_file_is_refused_beside_the_tree_without_them",
    );
}

#[test]
fn the_crate_is_the_nearest_directory_below_the_root_whose_manifest_is_a_regular_file() {
    answers("the_crate_is_the_nearest_directory_below_the_root_whose_manifest_is_a_regular_file");
}

#[test]
fn a_restricted_constant_is_read_and_an_item_of_another_kind_under_its_name_is_not() {
    answers("a_restricted_constant_is_read_and_an_item_of_another_kind_under_its_name_is_not");
}

#[test]
fn a_declaration_of_a_build_with_test_does_not_count_beside_the_file_without_it() {
    answers("a_declaration_of_a_build_with_test_does_not_count_beside_the_file_without_it");
}

#[test]
fn a_file_stands_once_under_a_name_its_text_holds_twice_beside_the_file_that_holds_it_once() {
    answers(
        "a_file_stands_once_under_a_name_its_text_holds_twice_beside_the_file_that_holds_it_once",
    );
}

#[test]
fn a_declaration_found_across_the_crate_is_evaluated_in_its_own_file() {
    answers("a_declaration_found_across_the_crate_is_evaluated_in_its_own_file");
}

#[test]
fn each_keyword_reads_none_as_a_name_and_as_a_path_segment_beside_another_word() {
    assert_eq!(
        answers("each_keyword_reads_none_as_a_name_and_as_a_path_segment_beside_another_word"),
        74
    );
}

#[test]
fn the_first_refusal_in_the_order_of_the_operands_and_of_the_files_is_returned() {
    answers("the_first_refusal_in_the_order_of_the_operands_and_of_the_files_is_returned");
}

#[test]
fn a_letter_assigned_after_unicode_13_is_no_word_character_as_the_script_reads_it() {
    assert_eq!(
        answers("a_letter_assigned_after_unicode_13_is_no_word_character_as_the_script_reads_it"),
        8
    );
}

#[test]
fn a_keyword_the_script_parses_ahead_of_an_operand_reads_none_where_the_script_evaluates_the_other()
{
    assert_eq!(
        answers(
            "a_keyword_the_script_parses_ahead_of_an_operand_reads_none_where_the_script_evaluates_the_other"
        ),
        6
    );
}

/// `none_in_refused` returns the names of the asks of the case's tree `refused` whose expected
/// answer is `null`, in the tree's order, and the count of the tree's asks.
fn none_in_refused(name: &str) -> (Vec<&'static str>, usize) {
    let refused = tree(case(name), "refused");
    let asks = items(refused.get("asks").expect("a tree holds its asks"));
    let none = asks
        .iter()
        .map(members)
        .filter(|ask| *expected(ask) == Value::Null)
        .map(|ask| {
            let [_, constant] = items(ask.get("constant").expect("an ask names a constant")) else {
                panic!("an ask names a path and a name: {ask:?}");
            };
            word(constant)
        })
        .collect();
    (none, asks.len())
}

/// In the tree `refused` the file `huge/big.rs` of the crate is over the read limit, so the
/// lookup of `crate::layout::B` across the crate refuses. A value text with a name that holds
/// U+30FB, U+FF65, U+200C or U+200D, a letter number or a letter that Unicode assigned after 13.0,
/// or a decimal digit assigned after it, gives `None`, ahead of that lookup or behind it: no
/// operand is evaluated. U+11DE0 stands in a bare name, in a path's segment and in a cast's
/// target. A name with U+00B7, U+0663, U+0301 or U+203F behind its first character returns the
/// lookup's refusal.
#[test]
fn a_name_outside_the_identifiers_of_python_3_9_reads_none_with_no_operand_evaluated() {
    let name = "a_name_outside_the_identifiers_of_python_3_9_reads_none_with_no_operand_evaluated";
    assert_eq!(answers(name), 38);
    let (none, asks) = none_in_refused(name);
    assert_eq!(
        none,
        [
            "BESIDE_MIDDLE_DOT",
            "BESIDE_HALFWIDTH_DOT",
            "BESIDE_NON_JOINER",
            "BESIDE_JOINER",
            "BESIDE_DIGIT_17",
            "BESIDE_DIGIT_15",
            "SEGMENT_DIGIT_17",
            "UNDER_DIGIT_17",
            "BESIDE_LETTER_NUMBER",
            "BESIDE_LETTER_NUMBER_16",
            "BESIDE_LETTER_17",
            "BEHIND_MIDDLE_DOT",
        ]
    );
    assert_eq!(asks, 19);
}

/// The tree's own reply stands in for the lister's: its value rows hold names that start with an
/// ASCII digit, U+00B7, U+0301, U+0663 or U+203F. Each gives `None` in the tree `refused`, where
/// the same code point after `A` propagates a refusal from the lookup of `crate::layout::B`. The
/// evaluator reads a run of ASCII digits as a number before that lookup.
#[test]
fn a_name_whose_first_character_starts_no_identifier_of_python_3_9_reads_none() {
    let name = "a_name_whose_first_character_starts_no_identifier_of_python_3_9_reads_none";
    assert_eq!(answers(name), 22);
    let (none, asks) = none_in_refused(name);
    assert_eq!(
        none,
        [
            "LEADS_ASCII_DIGIT",
            "LEADS_DOT",
            "LEADS_MARK",
            "LEADS_DIGIT_13",
            "LEADS_CONNECTOR",
        ]
    );
    assert_eq!(asks, 11);
    let read = tree(case(name), "read");
    assert_eq!(json::dump(expected(ask(read, 0))), "14\n");
}

fn shaped(name: &str, labels: [&str; 2]) {
    let held: Vec<(&str, usize)> = items(case(name).get("trees").expect("a case holds its trees"))
        .iter()
        .map(members)
        .map(|tree| {
            let label = word(tree.get("label").expect("a tree is labelled"));
            let asks = items(tree.get("asks").expect("a tree holds its asks"));
            (label, asks.len())
        })
        .collect();
    assert_eq!(held, labels.map(|label| (label, 1)), "{name}");
}

fn paired(name: &str, labels: [&str; 2]) {
    shaped(name, labels);
    assert_eq!(answers(name), 2, "{name}");
}

#[test]
fn the_crate_table_leaves_out_a_name_joined_to_const_beside_one_behind_white_space() {
    paired(
        "the_crate_table_leaves_out_a_name_joined_to_const_beside_one_behind_white_space",
        ["joined", "apart"],
    );
}

#[test]
fn a_later_file_s_refusal_is_returned_behind_two_declarations_beside_the_crate_without_it() {
    let name =
        "a_later_file_s_refusal_is_returned_behind_two_declarations_beside_the_crate_without_it";
    shaped(name, ["refused", "two"]);
    let (refused, two) = (tree(case(name), "refused"), tree(case(name), "two"));
    let control = planted(two);
    check(
        &control,
        &mut control.sources(),
        &mut Constants::new(),
        ask(two, 0),
    );
    let planted = planted(refused);
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    check(&planted, &mut sources, &mut constants, ask(refused, 0));
    let symbol = Text::from("pub const NAME");
    for file in ["crate/src/a.rs", "crate/src/b.rs"] {
        let key = (planted.path(file), symbol.clone());
        assert_eq!(
            constants.anchors.get(&key),
            Some(&Anchor::Production),
            "the declaration of {file} is accepted ahead of the refusal"
        );
    }
    assert_eq!(constants.anchors.len(), 3, "{:?}", constants.anchors);
}

#[test]
fn declarations_of_one_row_text_share_one_value_text_beside_two_of_equal_texts_that_do_not() {
    let case = case("each_way_to_none_reads_none_beside_a_control_row_that_gives_a_value");
    let planted = planted(tree(case, "nones"));
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    let path = planted.path("crate/src/lib.rs");
    let mut handles = |name: &str| -> Vec<Arc<Text>> {
        production(&mut sources, &mut constants, &path, &Text::from(name))
            .expect("the file lists")
            .into_iter()
            .map(|(_, value)| value.expect("the declaration has a value row"))
            .collect()
    };
    let twice = handles("TWICE");
    assert_eq!(twice.len(), 2, "{twice:?}");
    assert_eq!(*twice[0], "2");
    assert!(Arc::ptr_eq(&twice[0], &twice[1]), "{twice:?}");
    let again = handles("TWICE");
    assert!(Arc::ptr_eq(&twice[0], &again[1]), "{again:?}");
    let (once, bare) = (handles("ONCE"), handles("BARE"));
    assert_eq!((once.len(), bare.len()), (1, 1));
    assert_eq!(once[0], bare[0]);
    // `ONCE` and `BARE` have equal value texts under different row texts, so each holds its own
    // handle.
    assert!(!Arc::ptr_eq(&once[0], &bare[0]), "{once:?} {bare:?}");
}

#[test]
fn a_crate_table_keeps_its_first_answer_beside_a_fresh_value_that_reads_the_crate_again() {
    let case = case(
        "a_crate_table_keeps_its_first_answer_beside_a_fresh_value_that_reads_the_crate_again",
    );
    let (refused, read) = (tree(case, "refused"), tree(case, "read"));
    let planted = planted(read);
    let mut sources = planted.sources();
    let mut kept = Constants::new();
    check(&planted, &mut sources, &mut kept, ask(read, 0));
    check(
        &planted,
        &mut planted.sources(),
        &mut Constants::new(),
        ask(read, 1),
    );
    for path in names(refused, "oversized") {
        oversized(&planted.root.join(path));
    }
    check(&planted, &mut sources, &mut kept, ask(read, 0));
    let second = planted.asked(&mut sources, &mut kept, ask(read, 1));
    assert_eq!(
        json::dump(&second).trim_end(),
        "2",
        "the table kept under the crate's directory answers for a second file of the crate"
    );
    for at in [0, 1] {
        check(
            &planted,
            &mut sources,
            &mut Constants::new(),
            ask(refused, at),
        );
    }
}

#[test]
fn a_second_call_starts_no_lister_and_a_changed_file_keeps_its_first_answer() {
    let case = case("a_second_call_starts_no_lister_and_a_changed_file_keeps_its_first_answer");
    let (first, changed) = (tree(case, "first"), tree(case, "changed"));
    let planted = planted(first);
    let mut sources = planted.sources();
    let mut kept = Constants::new();
    check(&planted, &mut sources, &mut kept, ask(first, 0));
    let started = planted.starts();
    assert!(started > 0, "the first call starts the lister");
    let text = file(changed, "crate/src/lib.rs");
    fs::write(planted.root.join("crate/src/lib.rs"), text).expect("the file changes");
    check(&planted, &mut sources, &mut kept, ask(first, 0));
    assert_eq!(planted.starts(), started, "the kept table starts no lister");
    let mut fresh = Constants::new();
    check(&planted, &mut sources, &mut fresh, ask(changed, 0));
    assert_eq!(
        planted.starts(),
        started + 1,
        "a fresh value lists the changed file once"
    );
    check(&planted, &mut sources, &mut fresh, ask(changed, 1));
    check(&planted, &mut sources, &mut kept, ask(first, 1));
    let started = planted.starts();
    fs::remove_file(planted.root.join("crate/src/lib.rs")).expect("the file is removed");
    check(&planted, &mut sources, &mut kept, ask(first, 0));
    assert_eq!(planted.starts(), started, "the kept table starts no lister");
    let absent = constant(
        &mut sources,
        &mut Constants::new(),
        &planted.path("crate/src/lib.rs"),
        &Text::from("A"),
    );
    assert!(absent.is_err(), "a fresh value opens the removed file");
    // The `files` table caches B's first item, and the first lookup of B's anchor checks the edited
    // file: `gated` marks B `#[cfg(test)]`, so the lookup returns `Value::Null`; `changed` keeps B
    // a production declaration, so the lookup returns B's first value.
    for (second, expected) in [
        ("changed", ask(first, 1)),
        ("gated", ask(tree(case, "gated"), 1)),
    ] {
        let arm = self::planted(first);
        let mut sources = arm.sources();
        let mut kept = Constants::new();
        check(&arm, &mut sources, &mut kept, ask(first, 0));
        let text = file(tree(case, second), "crate/src/lib.rs");
        fs::write(arm.root.join("crate/src/lib.rs"), text).expect("the file changes");
        check(&arm, &mut sources, &mut kept, expected);
        let found = arm.asked(&mut sources, &mut kept, expected);
        assert_eq!(
            found == Value::Null,
            second == "gated",
            "{second}: {found:?}"
        );
        let mut fresh = Constants::new();
        check(&arm, &mut sources, &mut fresh, ask(tree(case, second), 0));
        check(&arm, &mut sources, &mut fresh, ask(tree(case, second), 1));
    }
}

#[test]
fn a_refusal_is_not_kept_and_the_file_read_after_it_gives_its_value() {
    let case = case("a_refusal_is_not_kept_and_the_file_read_after_it_gives_its_value");
    let (absent, present) = (tree(case, "absent"), tree(case, "present"));
    let planted = planted(absent);
    let mut sources = planted.sources();
    let mut constants = Constants::new();
    check(&planted, &mut sources, &mut constants, ask(absent, 0));
    let text = file(present, "crate/src/later.rs");
    written(&planted.root.join("crate/src/later.rs"), text.as_bytes());
    check(&planted, &mut sources, &mut constants, ask(present, 0));
}

#[test]
fn a_refused_crate_file_is_not_kept_and_the_crate_read_after_it_gives_its_value() {
    let case = case("a_crate_file_the_reader_refuses_is_refused_beside_the_crate_without_it");
    let (refused, read) = (tree(case, "refused"), tree(case, "read"));
    let planted = planted(refused);
    let mut sources = planted.sources();
    let mut constants = Constants::new();
    check(&planted, &mut sources, &mut constants, ask(refused, 0));
    for path in names(refused, "oversized") {
        fs::remove_file(planted.root.join(path)).expect("the file is removed");
    }
    check(&planted, &mut sources, &mut constants, ask(read, 0));
}

#[test]
fn a_fault_is_not_kept_and_the_file_listed_after_it_gives_its_value() {
    let case = case("a_value_row_without_an_equals_sign_is_a_fault_beside_one_with_it");
    let (without, with) = (tree(case, "without"), tree(case, "with"));
    let planted = planted(without);
    let mut constants = Constants::new();
    let failed = planted.asked(&mut planted.sources(), &mut constants, ask(without, 0));
    assert!(
        matches!(&failed, Value::Object(answer) if answer.get("fault").is_some()),
        "{failed:?}"
    );
    let rows = planted.log.parent().expect("the log stands in a directory");
    for (path, reply) in pairs(with, "replies") {
        replied(rows, &planted.root, path, reply);
    }
    check(
        &planted,
        &mut planted.sources(),
        &mut constants,
        ask(with, 0),
    );
}

#[test]
fn a_second_root_is_a_fault_beside_a_second_sources_over_the_same_root() {
    let case = case("a_second_root_is_a_fault_beside_a_second_sources_over_the_same_root");
    let (one, two) = (tree(case, "one"), tree(case, "two"));
    let (first, second) = (planted(one), planted(two));
    let mut constants = Constants::new();
    check(&first, &mut first.sources(), &mut constants, ask(one, 0));
    let started = first.starts();
    let path = second.path("crate/src/lib.rs");
    let fault = constant(
        &mut second.sources(),
        &mut constants,
        &path,
        &Text::from("A"),
    )
    .expect_err("a second root is refused");
    assert_eq!(fault.kind(), Kind::Fault, "{fault:?}");
    let named = |planted: &Planted| Text::from_os(planted.root.as_os_str()).repr();
    let crossed = |bound: &Planted, asked: &Planted| {
        text!(
            "the constants of the root ",
            named(bound),
            " are asked for under the root ",
            named(asked)
        )
    };
    assert_eq!(*fault.sentence(), crossed(&first, &second));
    let listed = declared(
        &mut second.sources(),
        &mut constants,
        &path,
        &Text::from("A"),
    )
    .expect_err("a second root is refused");
    assert_eq!(
        (listed.kind(), listed.sentence()),
        (Kind::Fault, &crossed(&first, &second))
    );
    let undeclared = Text::from("MISSING");
    let valued = constant(&mut second.sources(), &mut constants, &path, &undeclared);
    let paired = declared(&mut second.sources(), &mut constants, &path, &undeclared);
    let scanned = crate_constants(&mut second.sources(), &mut constants, &path);
    for refused in [valued.map(drop), paired.map(drop), scanned.map(drop)] {
        let fault = refused.expect_err("a second root is refused for a name the file lacks");
        assert_eq!(
            (fault.kind(), fault.sentence()),
            (Kind::Fault, &crossed(&first, &second))
        );
    }
    assert!(
        !constants.files.contains_key(&path),
        "{:?}",
        constants.files
    );
    assert_eq!(second.starts(), 0, "a refused root starts no lister");
    let mut mirrored = Constants::new();
    let bound = declared(
        &mut second.sources(),
        &mut mirrored,
        &path,
        &Text::from("A"),
    );
    assert_eq!(bound.map(|found| found.len()), Ok(1));
    let fault = constant(
        &mut first.sources(),
        &mut mirrored,
        &first.path("crate/src/lib.rs"),
        &Text::from("A"),
    )
    .expect_err("the root that declared bound is kept");
    assert_eq!(
        (fault.kind(), fault.sentence()),
        (Kind::Fault, &crossed(&second, &first))
    );
    check(&first, &mut first.sources(), &mut constants, ask(one, 0));
    assert_eq!(first.starts(), started, "the kept tables start no lister");
    check(
        &second,
        &mut second.sources(),
        &mut Constants::new(),
        ask(two, 0),
    );
}

#[test]
fn an_anchor_that_resolves_gives_no_problem_beside_one_that_does_not() {
    let case = case("a_rust_constant_evaluates_from_its_file_or_reads_as_none");
    let planted = planted(tree(case, "t768"));
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    let path = planted.path("crate/src/lib.rs");
    let resolved = anchored(
        &mut sources,
        &mut constants,
        &path,
        &Text::from("pub const A"),
    );
    assert_eq!(resolved, Ok(None));
    let missing = Text::from("pub const MISSING");
    let problem = anchored(&mut sources, &mut constants, &path, &missing)
        .expect("an anchor that does not resolve is no error")
        .expect("an undeclared symbol is a problem")
        .to_string();
    assert!(problem.contains("declares no"), "{problem}");
}

#[test]
fn an_anchor_under_a_second_root_is_a_fault_beside_the_same_anchor_under_a_fresh_value() {
    let case = case("a_second_root_is_a_fault_beside_a_second_sources_over_the_same_root");
    let (first, second) = (planted(tree(case, "one")), planted(tree(case, "two")));
    let symbol = Text::from("pub const A");
    let mut constants = Constants::new();
    let path = first.path("crate/src/lib.rs");
    let bound = anchored(&mut first.sources(), &mut constants, &path, &symbol);
    assert_eq!(bound, Ok(None));
    let fault = anchored(&mut second.sources(), &mut constants, &path, &symbol)
        .expect_err("a second root is refused for a key the table holds");
    let sentence = text!(
        "the constants of the root ",
        Text::from_os(first.root.as_os_str()).repr(),
        " are asked for under the root ",
        Text::from_os(second.root.as_os_str()).repr()
    );
    assert_eq!((fault.kind(), fault.sentence()), (Kind::Fault, &sentence));
    let kept = anchored(&mut first.sources(), &mut constants, &path, &symbol);
    assert_eq!(kept, Ok(None));
    let path = second.path("crate/src/lib.rs");
    let fault = anchored(&mut second.sources(), &mut constants, &path, &symbol)
        .expect_err("a second root is refused for a key the table lacks");
    assert_eq!((fault.kind(), fault.sentence()), (Kind::Fault, &sentence));
    let fresh = anchored(&mut second.sources(), &mut Constants::new(), &path, &symbol);
    assert_eq!(fresh, Ok(None));
}

#[test]
fn a_fault_of_an_anchor_s_check_is_not_kept_and_the_anchor_asked_after_it_gives_its_answer() {
    let case = case("a_second_root_is_a_fault_beside_a_second_sources_over_the_same_root");
    let planted = planted(tree(case, "one"));
    let rows = planted.log.parent().expect("the log stands in a directory");
    let file = "crate/src/lib.rs";
    let reply = rows.join(digest(&planted.root, file));
    let listed = fs::read_to_string(&reply).expect("the planted reply is read");
    fs::write(&reply, "neither\titem\tpub const A\n").expect("the reply is replaced");
    let path = planted.path(file);
    let (declared, missing) = (Text::from("pub const A"), Text::from("pub const MISSING"));
    let mut constants = Constants::new();
    for symbol in [&declared, &missing] {
        let fault = anchored(&mut planted.sources(), &mut constants, &path, symbol)
            .expect_err("a row of an unknown build is a fault");
        assert_eq!(fault.kind(), Kind::Fault, "{fault:?}");
        let sentence = fault.sentence().to_string();
        assert!(
            sentence.contains("neither production nor gated"),
            "{sentence}"
        );
    }
    assert!(constants.anchors.is_empty(), "{:?}", constants.anchors);
    fs::write(&reply, &listed).expect("the planted reply is put back");
    let resolved = anchored(&mut planted.sources(), &mut constants, &path, &declared);
    assert_eq!(resolved, Ok(None));
    let problem = anchored(&mut planted.sources(), &mut constants, &path, &missing)
        .expect("an anchor that does not resolve is no error")
        .expect("an undeclared symbol is a problem")
        .to_string();
    assert!(problem.contains("declares no"), "{problem}");
    assert_eq!(constants.anchors.len(), 2, "{:?}", constants.anchors);
}

#[test]
fn an_anchor_s_kept_problem_stands_behind_a_change_of_the_file_beside_a_fresh_value() {
    let case = case("a_second_call_starts_no_lister_and_a_changed_file_keeps_its_first_answer");
    let (gated, first) = (tree(case, "gated"), tree(case, "first"));
    let planted = planted(gated);
    let file = "crate/src/lib.rs";
    let (path, symbol) = (planted.path(file), Text::from("pub const B"));
    let mut kept = Constants::new();
    let problem = anchored(&mut planted.sources(), &mut kept, &path, &symbol)
        .expect("a gated declaration is no error");
    let shown = problem.as_ref().map(Text::to_string).unwrap_or_default();
    assert!(shown.contains("declares no"), "{problem:?}");
    fs::write(planted.root.join(file), self::file(first, file)).expect("the file changes");
    let again = anchored(&mut planted.sources(), &mut kept, &path, &symbol);
    assert_eq!(again, Ok(problem));
    let fresh = anchored(
        &mut planted.sources(),
        &mut Constants::new(),
        &path,
        &symbol,
    );
    assert_eq!(fresh, Ok(None));
}

#[test]
fn an_anchor_s_refused_read_is_kept_as_its_problem_behind_the_file_s_return_beside_a_fresh_value() {
    let case = case("a_second_root_is_a_fault_beside_a_second_sources_over_the_same_root");
    let one = tree(case, "one");
    let planted = planted(one);
    let file = "crate/src/lib.rs";
    let (path, symbol) = (planted.path(file), Text::from("pub const A"));
    let held = planted.root.join(file);
    let limit = 1 << 12;
    let limited = || planted.sources().with_blob_limit(limit);
    fs::remove_file(&held).expect("the file is removed");
    over(&held, limit);
    let mut kept = Constants::new();
    let problem =
        anchored(&mut limited(), &mut kept, &path, &symbol).expect("a refused read is no error");
    let shown = problem.as_ref().map(Text::to_string).unwrap_or_default();
    assert!(
        shown.ends_with(&format!("exceeds {limit} bytes")),
        "{problem:?}"
    );
    let mut anchor = Object::new();
    anchor.insert("path", Value::String(path.clone()));
    anchor.insert("symbol", Value::String(symbol.clone()));
    let direct = resolve(&mut limited(), &Value::Object(anchor), true, None, None);
    assert_eq!(direct.as_ref(), Ok(&problem));
    assert_eq!(planted.starts(), 0, "the refused read starts no lister");
    fs::remove_file(&held).expect("the oversized file is removed");
    written(&held, self::file(one, file).as_bytes());
    let again = anchored(&mut limited(), &mut kept, &path, &symbol);
    assert_eq!(again, Ok(problem));
    assert_eq!(planted.starts(), 0, "the kept problem starts no lister");
    let fresh = anchored(&mut limited(), &mut Constants::new(), &path, &symbol);
    assert_eq!(fresh, Ok(None));
}

#[test]
fn a_path_with_a_lone_surrogate_is_refused_beside_the_same_path_without_it() {
    let case = case("a_file_the_reader_refuses_is_refused_beside_one_it_reads");
    let reads = tree(case, "reads");
    let planted = planted(reads);
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    let mut path = planted.path("crate/src/lib");
    path.push_code_point(0xD800)
        .expect("a surrogate is a code point");
    path.push_str(".rs");
    let refusal = constant(&mut sources, &mut constants, &path, &Text::from("A"))
        .expect_err("a path that names no file is refused");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal:?}");
    let expected = text!(
        "Rust source ",
        path,
        ": Rust source ",
        path.repr(),
        " is unreadable: surrogates not allowed"
    );
    assert_eq!(*refusal.sentence(), expected);
    check(&planted, &mut sources, &mut constants, ask(reads, 3));
}

#[test]
fn a_file_above_the_blob_limit_is_refused_beside_the_same_file_under_the_default_limit() {
    let case = case(
        "a_crate_table_keeps_its_first_answer_beside_a_fresh_value_that_reads_the_crate_again",
    );
    let read = tree(case, "read");
    let planted = planted(read);
    let path = planted.path("crate/src/lib.rs");
    let limit = u64::try_from(file(read, "crate/src/lib.rs").len()).expect("a length fits") - 1;
    let name = Text::from("A");
    let refusal = declared(
        &mut planted.sources().with_blob_limit(limit),
        &mut Constants::new(),
        &path,
        &name,
    )
    .expect_err("a file above the limit is refused");
    let sentence = text!(
        "Rust source ",
        path,
        ": Rust source ",
        path.repr(),
        " exceeds ",
        limit.to_string(),
        " bytes"
    );
    assert_eq!(
        (refusal.kind(), refusal.sentence()),
        (Kind::Refused, &sentence)
    );
    assert_eq!(planted.starts(), 0, "the refused read starts no lister");
    let found = declared(&mut planted.sources(), &mut Constants::new(), &path, &name);
    assert_eq!(found.map(|found| found.len()), Ok(1));
    assert!(
        planted.starts() > 0,
        "the read under the default limit starts the lister"
    );
}

#[test]
fn a_crate_file_above_the_blob_limit_is_refused_beside_the_crate_under_the_default_limit() {
    let case = case(
        "a_crate_table_keeps_its_first_answer_beside_a_fresh_value_that_reads_the_crate_again",
    );
    let read = tree(case, "read");
    let planted = planted(read);
    let limit = u64::try_from(file(read, "crate/src/lib.rs").len()).expect("a length fits");
    let wide = planted.root.join("crate/src/wide.rs");
    let mut filler = b"const WIDE".to_vec();
    filler.resize(usize::try_from(limit).expect("a limit fits") + 1, b'/');
    let handle = written(&wide, &filler);
    let path = planted.path("crate/src/lib.rs");
    let refusal = constant(
        &mut planted.sources().with_blob_limit(limit),
        &mut Constants::new(),
        &path,
        &Text::from("A"),
    )
    .expect_err("a crate file above the limit is refused");
    let sentence = text!(
        "Rust source PosixPath(",
        Text::from_os(wide.as_os_str()).repr(),
        ") exceeds ",
        limit.to_string(),
        " bytes"
    );
    assert_eq!(
        (refusal.kind(), refusal.sentence()),
        (Kind::Refused, &sentence)
    );
    let holding = |sources: &mut Sources| {
        let holders = crate_constants(sources, &mut Constants::new(), &path)
            .expect("the crate's files are read");
        holders.get(&Text::from("WIDE")).cloned()
    };
    let held = Some(vec![planted.path("crate/src/wide.rs")]);
    assert_eq!(holding(&mut planted.sources()), held);
    check(
        &planted,
        &mut planted.sources(),
        &mut Constants::new(),
        ask(read, 0),
    );
    handle
        .set_len(limit)
        .expect("the crate file shrinks to the limit");
    assert_eq!(holding(&mut planted.sources().with_blob_limit(limit)), held);
    check(
        &planted,
        &mut planted.sources().with_blob_limit(limit),
        &mut Constants::new(),
        ask(read, 0),
    );
}

#[test]
fn a_second_blob_limit_is_a_fault_over_warm_tables_beside_a_second_sources_of_the_first_limit() {
    let case = case(
        "a_crate_table_keeps_its_first_answer_beside_a_fresh_value_that_reads_the_crate_again",
    );
    let read = tree(case, "read");
    let planted = planted(read);
    let path = planted.path("crate/src/lib.rs");
    let (name, symbol) = (Text::from("A"), Text::from("pub const A"));
    let undeclared = Text::from("MISSING");
    let first = 1 << 12;
    let warm = || planted.sources().with_blob_limit(first);
    let mut constants = Constants::new();
    check(&planted, &mut warm(), &mut constants, ask(read, 0));
    assert!(
        constants
            .anchors
            .contains_key(&(path.clone(), symbol.clone()))
    );
    assert!(constants.files.contains_key(&path));
    assert_eq!(constants.crates.len(), 1);
    let started = planted.starts();
    over(&planted.root.join("crate/src/huge/big.rs"), first);
    let limit = u64::try_from(file(read, "crate/src/lib.rs").len()).expect("a length fits") - 1;
    let lowered = || planted.sources().with_blob_limit(limit);
    let crossed = |bound: u64, asked: u64| {
        text!(
            "the constants read under the blob limit ",
            bound.to_string(),
            " are asked for under the blob limit ",
            asked.to_string()
        )
    };
    let faults = [
        anchored(&mut lowered(), &mut constants, &path, &symbol).map(drop),
        declared(&mut lowered(), &mut constants, &path, &name).map(drop),
        declared(&mut lowered(), &mut constants, &path, &undeclared).map(drop),
        constant(&mut lowered(), &mut constants, &path, &name).map(drop),
        constant(&mut lowered(), &mut constants, &path, &undeclared).map(drop),
        rust_constants(&mut lowered(), &mut constants, &path).map(drop),
        crate_constants(&mut lowered(), &mut constants, &path).map(drop),
    ];
    for refused in faults {
        let fault = refused.expect_err("a second blob limit is refused over a warm table");
        assert_eq!(
            (fault.kind(), fault.sentence()),
            (Kind::Fault, &crossed(first, limit))
        );
    }
    let kept = anchored(&mut warm(), &mut constants, &path, &symbol);
    assert_eq!(kept, Ok(None));
    let paired = declared(&mut warm(), &mut constants, &path, &name);
    assert_eq!(paired.map(|found| found.len()), Ok(1));
    check(&planted, &mut warm(), &mut constants, ask(read, 0));
    assert_eq!(planted.starts(), started, "the kept tables start no lister");
    let mut cold = Constants::new();
    let bound = anchored(&mut warm(), &mut cold, &path, &symbol);
    assert_eq!(bound, Ok(None));
    let unread = [
        declared(&mut lowered(), &mut cold, &path, &name).map(drop),
        constant(&mut lowered(), &mut cold, &path, &name).map(drop),
    ];
    for refused in unread {
        let fault = refused.expect_err("a second blob limit is refused ahead of the file's read");
        assert_eq!(
            (fault.kind(), fault.sentence()),
            (Kind::Fault, &crossed(first, limit))
        );
    }
    assert!(cold.files.is_empty(), "{:?}", cold.files);
    let mut fresh = Constants::new();
    let refusal = constant(&mut lowered(), &mut fresh, &path, &name)
        .expect_err("a fresh value reads the file under the lower limit");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal:?}");
    let fault = constant(&mut warm(), &mut fresh, &path, &name)
        .expect_err("the limit of the first call is kept behind its refusal");
    assert_eq!(
        (fault.kind(), fault.sentence()),
        (Kind::Fault, &crossed(limit, first))
    );
    let fault = constant(&mut planted.sources(), &mut fresh, &path, &name)
        .expect_err("a Sources of the default limit is refused behind a named one");
    assert_eq!(
        (fault.kind(), fault.sentence()),
        (Kind::Fault, &crossed(limit, READ_LIMIT))
    );
    let mut unnamed = Constants::new();
    let bound = anchored(&mut planted.sources(), &mut unnamed, &path, &symbol);
    assert_eq!(bound, Ok(None));
    let fault = constant(&mut lowered(), &mut unnamed, &path, &name)
        .expect_err("a named limit is refused over a table read under the default one");
    assert_eq!(
        (fault.kind(), fault.sentence()),
        (Kind::Fault, &crossed(READ_LIMIT, limit))
    );
}

#[test]
fn a_document_without_its_recorder_is_refused_beside_the_recorded_one() {
    let recorded = json::parse_unique(include_str!("constants_recorded.json")).expect("JSON");
    assert!(checked(recorded.clone()).is_ok());
    let Value::Object(mut document) = recorded else {
        panic!("the recorded document is an object");
    };
    for key in ["commit", "python", "commands"] {
        let mut stripped = document.clone();
        let Some(Value::Object(fields)) = stripped.get_mut("recorded") else {
            panic!("the document records its recorder");
        };
        fields.remove(key);
        assert_eq!(
            checked(Value::Object(stripped)),
            Err(format!(
                "the recorded document's first member names no {key}"
            ))
        );
    }
    document.remove("recorded");
    assert!(checked(Value::Object(document)).is_err());
}

fn sorted(folder: &Path) -> io::Result<Vec<fs::DirEntry>> {
    let mut entries = super::listed(folder)?;
    entries.sort_by_key(fs::DirEntry::file_name);
    Ok(entries)
}

fn reversed(folder: &Path) -> io::Result<Vec<fs::DirEntry>> {
    let mut entries = sorted(folder)?;
    entries.reverse();
    Ok(entries)
}

/// `spied` walks `root`, each directory's entries sorted by name, with a kind query that returns
/// the error `code` at the `at`th entry
/// it is asked for in `target`, counted from 0, and the entry's own kind everywhere else. It
/// returns the walk's entries, or the walk's fault,
/// beside the names the walk asked for in `target`, in the order of its asks.
fn spied(root: &Path, target: &Path, planted: Option<(usize, i32)>) -> (Walked, Vec<OsString>) {
    let asked = RefCell::new(Vec::new());
    let kind = |entry: &fs::DirEntry| {
        if entry.path().parent() != Some(target) {
            return entry.file_type();
        }
        let mut asked = asked.borrow_mut();
        asked.push(entry.file_name());
        match planted {
            Some((at, code)) if asked.len() == at + 1 => Err(io::Error::from_raw_os_error(code)),
            _ => entry.file_type(),
        }
    };
    let found = walked(root, sorted, kind, fs::metadata);
    (found, asked.into_inner())
}

type Walked = Result<Vec<(Vec<Text>, PathBuf, Entry)>, Refusal>;

/// `named` returns the joined names of the entries the walk marks [`Entry::Source`].
fn named(found: Walked) -> Result<Vec<String>, Refusal> {
    found.map(|found| marked(&found, Entry::Source))
}

type Marks = Vec<(String, Entry)>;

type Lister = fn(&Path) -> io::Result<Vec<fs::DirEntry>>;

/// `parted` returns the joined names of the entries the walk marks [`Entry::Source`], beside the
/// joined names of every other entry with its mark. Both lists preserve the order in `found`.
fn parted(found: Walked) -> Result<(Vec<String>, Marks), Refusal> {
    let found = found?;
    let others = found
        .iter()
        .filter(|(_, _, entry)| *entry != Entry::Source)
        .map(|(names, _, entry)| (Text::join("/", names).to_string(), *entry))
        .collect();
    Ok((marked(&found, Entry::Source), others))
}

fn marked(found: &[(Vec<Text>, PathBuf, Entry)], kind: Entry) -> Vec<String> {
    found
        .iter()
        .filter(|(_, _, entry)| *entry == kind)
        .map(|(names, _, _)| Text::join("/", names).to_string())
        .collect()
}

#[test]
fn a_denied_kind_query_marks_its_entry_and_the_walk_reads_on_beside_an_ignored_error_and_a_fault() {
    let scratch = Scratch::new("constants-walk");
    let root = scratch.0.join("crate");
    written(&root.join("lib.rs"), b"");
    let sides = ["one", "two"];
    for side in sides {
        for own in ["aa_own.rs", "zz_own.rs"] {
            written(&root.join(side).join(own), b"");
        }
        for name in ["d1", "d2", "d3"] {
            written(&root.join(side).join(name).join("deep/inner.rs"), b"");
        }
        symlink("absent", root.join(side).join("gone.rs")).expect("the dangling link is made");
    }
    let first = RefCell::new(None);
    let kind = |entry: &fs::DirEntry| {
        let parent = entry.path().parent().map(Path::to_path_buf);
        let side = sides
            .into_iter()
            .find(|side| parent == Some(root.join(side)));
        if first.borrow().is_none() {
            *first.borrow_mut() = side;
        }
        entry.file_type()
    };
    let every = walked(&root, sorted, kind, fs::metadata).expect("every kind is read");
    assert_eq!(every.len(), 11, "{every:?}");
    let walked_first = first.into_inner().expect("the walk lists a side");
    let pending = if walked_first == "one" { "two" } else { "one" };
    let target = root.join(walked_first);
    let expected = |entered: &[&OsString]| {
        let mut files = vec!["lib.rs".to_owned()];
        for side in sides {
            files.push(format!("{side}/aa_own.rs"));
            files.push(format!("{side}/zz_own.rs"));
        }
        for name in ["d1", "d2", "d3"] {
            files.push(format!("{pending}/{name}/deep/inner.rs"));
            if entered.iter().any(|entered| *entered == name) {
                files.push(format!("{walked_first}/{name}/deep/inner.rs"));
            }
        }
        files.sort();
        files
    };
    let order = ["aa_own.rs", "d1", "d2", "d3", "gone.rs", "zz_own.rs"];
    for at in 0..order.len() {
        let passed = [libc::ENOENT, libc::ENOTDIR, libc::EBADF, libc::ELOOP];
        for code in [libc::EACCES, libc::EPERM].into_iter().chain(passed) {
            let (found, asked) = spied(&root, &target, Some((at, code)));
            assert_eq!(asked, order, "{code}");
            let others: Vec<&OsString> = asked[..at].iter().chain(&asked[at + 1..]).collect();
            let marks: Marks = if passed.contains(&code) {
                Vec::new()
            } else {
                let denied = format!("{walked_first}/{}", order[at]);
                vec![(denied, Entry::Denied("kind", code))]
            };
            let read = Ok((expected(&others), marks));
            assert_eq!(parted(found), read, "{code}: {asked:?}");
        }
        let (found, asked) = spied(&root, &target, Some((at, libc::EIO)));
        assert_eq!(asked, order[..=at]);
        let fault = found.expect_err("an error outside the denied and the ignored ones is a fault");
        let sentence = text!(
            Text::from_os(target.join(&asked[at]).as_os_str()).repr(),
            ": ",
            io::Error::from_raw_os_error(libc::EIO).to_string()
        );
        assert_eq!((fault.kind(), fault.sentence()), (Kind::Fault, &sentence));
    }
}

/// The walk takes next the directory it found last, so of two faults in sibling directories it
/// returns the later sibling's; a fault in the earlier sibling alone shows that the walk reaches it.
/// The walk is depth first: a fault in a directory below the later sibling comes ahead of the
/// earlier sibling's.
#[test]
fn of_two_faults_in_sibling_directories_the_walk_returns_that_of_the_one_it_found_last() {
    let scratch = Scratch::new("constants-walk");
    let root = scratch.0.join("crate");
    written(&root.join("lib.rs"), b"");
    for side in ["a", "b", "b/c"] {
        written(&root.join(side).join("x"), b"");
    }
    let fault_of = |list: fn(&Path) -> io::Result<Vec<fs::DirEntry>>, faulting: &[&str]| {
        let faulting: Vec<PathBuf> = faulting.iter().map(|side| root.join(side)).collect();
        walked(
            &root,
            list,
            |entry| {
                let parent = entry.path().parent().map(Path::to_path_buf);
                if entry.file_name() == "x"
                    && parent.is_some_and(|parent| faulting.contains(&parent))
                {
                    return Err(io::Error::from_raw_os_error(libc::EIO));
                }
                entry.file_type()
            },
            fs::metadata,
        )
        .expect_err("a kind query that fails with EIO is a fault")
    };
    let sentence = |side: &str| {
        text!(
            Text::from_os(root.join(side).join("x").as_os_str()).repr(),
            ": ",
            io::Error::from_raw_os_error(libc::EIO).to_string()
        )
    };
    assert_eq!(fault_of(sorted, &["a", "b"]).sentence(), &sentence("b"));
    assert_eq!(fault_of(reversed, &["a", "b"]).sentence(), &sentence("a"));
    assert_eq!(fault_of(sorted, &["a"]).sentence(), &sentence("a"));
    assert_eq!(fault_of(sorted, &["a", "b/c"]).sentence(), &sentence("b/c"));
}

/// `a_dir` sorts ahead of `lib.rs` and of the link `long.rs`, whose target's name is too long
/// for a status. With the kind of `a_dir` denied the walk still tests `lib.rs` for a regular
/// file, and it asks the status of `long.rs`, which is its fault. With the kind of `long.rs`
/// itself denied, the walk proceeds directly to the regular-file test of `long.rs`, which
/// fails: the fault carries that test's sentence, which holds the path unquoted.
#[test]
fn a_rust_name_behind_a_refused_kind_query_is_still_tested_beside_the_tree_without_it() {
    let scratch = Scratch::new("constants-walk");
    let root = scratch.0.join("crate");
    written(&root.join("lib.rs"), b"");
    written(&root.join("a_dir/inner.rs"), b"");
    let (found, asked) = spied(&root, &root, Some((0, libc::EACCES)));
    assert_eq!(asked, ["a_dir", "lib.rs"]);
    let denied = ("a_dir".to_owned(), Entry::Denied("kind", libc::EACCES));
    assert_eq!(parted(found), Ok((vec!["lib.rs".to_owned()], vec![denied])));
    let own = unnamed(&root.join("long.rs"));
    let (found, asked) = spied(&root, &root, Some((0, libc::EACCES)));
    assert_eq!(asked, ["a_dir", "lib.rs", "long.rs"]);
    assert_eq!(faulted(found), own);
    let (found, asked) = spied(&root, &root, Some((2, libc::EACCES)));
    assert_eq!(asked, ["a_dir", "lib.rs", "long.rs"]);
    let tested = format!(
        "{}: {}",
        Text::from_os(root.join("long.rs").as_os_str()),
        io::Error::from_raw_os_error(libc::ENAMETOOLONG)
    );
    assert_eq!(faulted(found), (Kind::Fault, Text::from(tested)));
}

fn unnamed(link: &Path) -> (Kind, Text) {
    symlink("x".repeat(300), link).expect("the link is made");
    let status = fs::metadata(link)
        .map(drop)
        .map_err(|error| error.raw_os_error());
    assert_eq!(
        status,
        Err(Some(libc::ENAMETOOLONG)),
        "the file system of the temporary directory refuses a name of 300 bytes"
    );
    queried(link, libc::ENAMETOOLONG)
}

fn queried(path: &Path, code: i32) -> (Kind, Text) {
    let sentence = text!(
        Text::from_os(path.as_os_str()).repr(),
        ": ",
        io::Error::from_raw_os_error(code).to_string()
    );
    (Kind::Fault, sentence)
}

fn faulted<T: std::fmt::Debug>(found: Result<T, Refusal>) -> (Kind, Text) {
    let fault = found.expect_err("the walk returns a fault");
    (fault.kind(), fault.sentence().clone())
}

/// `denied` returns the scan's refusal sentence for `held` after `query` fails with `code`.
fn denied(held: &Path, query: &str, code: i32) -> Text {
    text!(
        "Rust source ",
        Text::from_os(held.as_os_str()),
        ": the entry's ",
        query,
        " is denied, and the scan of a crate reads every entry below the crate's directory: ",
        io::Error::from_raw_os_error(code).to_string()
    )
}

/// The planted error answers the first listing of the target alone, and a later listing of it
/// succeeds, so a walk that lists a denied directory again returns the directory's files; the
/// case requires exactly one listing of `target`.
#[test]
fn a_denied_listing_marks_its_directory_beside_a_listing_that_faults_and_one_that_is_read() {
    let scratch = Scratch::new("constants-walk");
    let root = scratch.0.join("crate");
    let every = [
        "a/inner.rs",
        "b/deep/inner.rs",
        "b/inner.rs",
        "c/inner.rs",
        "lib.rs",
    ]
    .map(str::to_owned);
    for file in &every {
        written(&root.join(file), b"");
    }
    let run = |target: &Path, code: Option<i32>| {
        let listings = Cell::new(0);
        let list = |folder: &Path| {
            if folder == target {
                listings.set(listings.get() + 1);
            }
            match code {
                Some(code) if folder == target && listings.get() == 1 => {
                    Err(io::Error::from_raw_os_error(code))
                }
                _ => sorted(folder),
            }
        };
        let found = parted(walked(&root, list, fs::DirEntry::file_type, fs::metadata));
        assert_eq!(listings.get(), 1, "{target:?} {code:?}");
        found
    };
    assert_eq!(run(&root.join("b"), None), Ok((every.to_vec(), Vec::new())));
    let beside = ["a/inner.rs", "c/inner.rs", "lib.rs"].map(str::to_owned);
    for code in [libc::EACCES, libc::EPERM] {
        let denied = |name: &str| vec![(name.to_owned(), Entry::Denied("listing", code))];
        let below = Ok((beside.to_vec(), denied("b")));
        assert_eq!(run(&root.join("b"), Some(code)), below, "{code}");
        let own = Ok((Vec::new(), denied("")));
        assert_eq!(run(&root, Some(code)), own, "{code}");
    }
    for target in [root.join("b"), root.clone()] {
        for code in [libc::ENOENT, libc::ENOTDIR, libc::EIO] {
            assert_eq!(faulted(run(&target, Some(code))), queried(&target, code));
        }
    }
}

/// The trace holds the queries the walk makes through its three seams. The regular-file test of
/// a `.rs` name asks the file system itself, so with a status error planted at `mid/alias.rs`
/// that test still reads the link's target: the walk returns the link as denied and as a source.
#[test]
fn a_link_whose_target_s_status_is_denied_is_marked_and_the_walk_reads_on_beside_a_link_whose_target_is_read()
 {
    let scratch = Scratch::new("constants-walk");
    let root = scratch.0.join("crate");
    for file in [
        "lib.rs",
        "mid/one/d.rs",
        "mid/two/b.rs",
        "mid/zz_own.rs",
        "next/after.rs",
    ] {
        written(&root.join(file), b"");
    }
    symlink("zz_own.rs", root.join("mid/alias.rs")).expect("the link is made");
    symlink("one", root.join("mid/side")).expect("the link is made");
    symlink("one", root.join("mid/tail")).expect("the link is made");
    let run = |turned: bool, target: &str, code: Option<i32>| {
        let trace = RefCell::new(Vec::new());
        let note = |what: &str, path: &Path| {
            let below = path
                .strip_prefix(&root)
                .expect("the walk asks below its root");
            trace
                .borrow_mut()
                .push(format!("{what} {}", below.display()));
        };
        let list = |folder: &Path| {
            note("list", folder);
            if turned && folder == root.join("mid") {
                reversed(folder)
            } else {
                sorted(folder)
            }
        };
        let kind = |entry: &fs::DirEntry| {
            note("kind", &entry.path());
            entry.file_type()
        };
        let status = |path: PathBuf| {
            note("status", &path);
            match code {
                Some(code) if path == root.join(target) => Err(io::Error::from_raw_os_error(code)),
                _ => fs::metadata(&path),
            }
        };
        let found = parted(walked(&root, list, kind, status));
        (found, trace.into_inner())
    };
    let files =
        |names: &[&str]| -> Vec<String> { names.iter().map(|name| (*name).to_owned()).collect() };
    let every = files(&[
        "lib.rs",
        "mid/alias.rs",
        "mid/one/d.rs",
        "mid/two/b.rs",
        "mid/zz_own.rs",
        "next/after.rs",
    ]);
    let above = [
        "list ",
        "kind lib.rs",
        "kind mid",
        "kind next",
        "list next",
        "kind next/after.rs",
        "list mid",
    ];
    let kinds = [
        "kind mid/alias.rs",
        "kind mid/one",
        "kind mid/side",
        "kind mid/tail",
        "kind mid/two",
        "kind mid/zz_own.rs",
    ];
    let first = ["status mid/alias.rs"];
    let ahead = ["status mid/side"];
    let behind = ["status mid/tail", "list mid/two", "kind mid/two/b.rs"];
    let entered = ["list mid/one", "kind mid/one/d.rs"];
    let whole = files(&[&above[..], &kinds, &first, &ahead, &behind, &entered].concat());
    assert!(fs::metadata(root.join("mid/side")).is_ok_and(|status| status.is_dir()));
    let marks = |marks: &[(&str, Entry)]| -> Marks {
        let named = |(name, entry): &(&str, Entry)| ((*name).to_owned(), *entry);
        marks.iter().map(named).collect()
    };
    let (side, tail) = (("mid/side", Entry::Linked), ("mid/tail", Entry::Linked));
    let read = (Ok((every.clone(), marks(&[side, tail]))), whole.clone());
    assert_eq!(run(false, "mid/side", None), read);
    for code in [libc::EACCES, libc::EPERM] {
        let denied = Entry::Denied("status", code);
        let found = Ok((every.clone(), marks(&[("mid/side", denied), tail])));
        assert_eq!(
            run(false, "mid/side", Some(code)),
            (found.clone(), whole.clone()),
            "{code}"
        );
        let aliased = Ok((
            every.clone(),
            marks(&[("mid/alias.rs", denied), side, tail]),
        ));
        assert_eq!(
            run(false, "mid/alias.rs", Some(code)),
            (aliased, whole.clone()),
            "{code}"
        );
        let turned = [
            "kind mid/zz_own.rs",
            "kind mid/two",
            "kind mid/tail",
            "kind mid/side",
            "kind mid/one",
            "kind mid/alias.rs",
            "status mid/tail",
            "status mid/side",
            "status mid/alias.rs",
            "list mid/one",
            "kind mid/one/d.rs",
            "list mid/two",
            "kind mid/two/b.rs",
        ];
        let trace = files(&[&above[..], &turned].concat());
        assert_eq!(run(true, "mid/side", Some(code)), (found, trace), "{code}");
    }
    for code in [libc::ENOENT, libc::ENOTDIR, libc::EBADF, libc::ELOOP] {
        assert_eq!(
            run(false, "mid/side", Some(code)),
            (Ok((every.clone(), marks(&[tail]))), whole.clone()),
            "{code}"
        );
    }
    for code in [libc::EIO, libc::ENAMETOOLONG] {
        let (found, trace) = run(false, "mid/side", Some(code));
        assert_eq!(faulted(found), queried(&root.join("mid/side"), code));
        assert_eq!(
            trace,
            [&above[..], &kinds, &first, &ahead].concat(),
            "{code}"
        );
        let (found, trace) = run(false, "mid/alias.rs", Some(code));
        assert_eq!(faulted(found), queried(&root.join("mid/alias.rs"), code));
        assert_eq!(trace, [&above[..], &kinds, &first].concat(), "{code}");
    }
}

/// Another thread can close a descriptor between the listing and its status, which then fails.
fn holding(folder: &Path) -> usize {
    let own = fs::metadata(folder).expect("the directory has a status");
    fs::read_dir("/proc/self/fd")
        .expect("the descriptors list")
        .flatten()
        .filter_map(|descriptor| fs::metadata(descriptor.path()).ok())
        .filter(|status| (status.dev(), status.ino()) == (own.dev(), own.ino()))
        .count()
}

#[test]
fn a_link_s_status_is_asked_with_its_directory_closed_beside_the_directory_held_by_a_listing() {
    let scratch = Scratch::new("constants-walk");
    let root = scratch.0.join("crate");
    written(&root.join("lib.rs"), b"");
    written(&root.join("sub/inner.rs"), b"");
    symlink("lib.rs", root.join("alias.rs")).expect("the link is made");
    symlink("inner.rs", root.join("sub/alias.rs")).expect("the link is made");
    let run = || {
        let open = RefCell::new(Vec::new());
        let status = |path: PathBuf| {
            let folder = path.parent().expect("a link stands in a directory");
            open.borrow_mut().push((path.clone(), holding(folder)));
            fs::metadata(&path)
        };
        let found = named(walked(&root, sorted, fs::DirEntry::file_type, status));
        (found, open.into_inner())
    };
    let every = ["alias.rs", "lib.rs", "sub/alias.rs", "sub/inner.rs"].map(str::to_owned);
    let links = [root.join("alias.rs"), root.join("sub/alias.rs")];
    let asked = |open: usize| links.clone().map(|link| (link, open)).to_vec();
    assert_eq!(run(), (Ok(every.to_vec()), asked(0)));
    let held =
        [&root, &root.join("sub")].map(|folder| sorted(folder).expect("the directory lists"));
    assert!(held.iter().all(|entries| !entries.is_empty()));
    assert_eq!(run(), (Ok(every.to_vec()), asked(1)));
}

/// The test denies the status query for the link `a` and injects a second error at the kind
/// query for `b` or the status query for the link `c`. The sorted listing puts both after `a`,
/// and the reversed listing puts both before `a`. In either order, the walk returns a fault for
/// `EIO`, records each denial as a separate mark, and passes over `ENOENT`. The walk enters `d`,
/// which the sorted listing puts after every injected error.
#[test]
fn a_second_error_behind_a_denial_is_read_as_one_ahead_of_it_in_either_listing_order() {
    let scratch = Scratch::new("constants-walk");
    let root = scratch.0.join("crate");
    written(&root.join("lib.rs"), b"");
    written(&root.join("b/inner.rs"), b"");
    written(&root.join("d/inner.rs"), b"");
    symlink("lib.rs", root.join("a")).expect("the link is made");
    symlink("lib.rs", root.join("c")).expect("the link is made");
    let run = |list: Lister, first: Option<i32>, second: Option<(&str, i32)>| {
        let planted = |query: &str, path: &Path, name: &str| match second {
            Some((asked, code)) if asked == query && path == root.join(name) => Some(code),
            _ => None,
        };
        let kind = |entry: &fs::DirEntry| match planted("kind", &entry.path(), "b") {
            Some(code) => Err(io::Error::from_raw_os_error(code)),
            None => entry.file_type(),
        };
        let status = |path: PathBuf| {
            let denied = first.filter(|_| path == root.join("a"));
            match denied.or(planted("status", &path, "c")) {
                Some(code) => Err(io::Error::from_raw_os_error(code)),
                None => fs::metadata(path),
            }
        };
        parted(walked(&root, list, kind, status))
    };
    let all =
        |names: &[&str]| -> Vec<String> { names.iter().map(|name| (*name).to_owned()).collect() };
    let every = all(&["b/inner.rs", "d/inner.rs", "lib.rs"]);
    let beside = all(&["d/inner.rs", "lib.rs"]);
    let mark =
        |name: &str, query: &'static str, code: i32| (name.to_owned(), Entry::Denied(query, code));
    for list in [sorted, reversed] {
        assert_eq!(run(list, None, None), Ok((every.clone(), Vec::new())));
        let fault = queried(&root.join("b"), libc::EIO);
        assert_eq!(faulted(run(list, None, Some(("kind", libc::EIO)))), fault);
        for code in [libc::EACCES, libc::EPERM] {
            let first = mark("a", "status", code);
            let alone = Ok((every.clone(), vec![first.clone()]));
            assert_eq!(run(list, Some(code), None), alone, "{code}");
            for (query, name) in [("kind", "b"), ("status", "c")] {
                let files = if query == "kind" { &beside } else { &every };
                let found = run(list, Some(code), Some((query, libc::EIO)));
                let fault = queried(&root.join(name), libc::EIO);
                assert_eq!(faulted(found), fault, "{code} {query}");
                for again in [libc::EACCES, libc::EPERM] {
                    let found = run(list, Some(code), Some((query, again)));
                    let marks = vec![first.clone(), mark(name, query, again)];
                    assert_eq!(found, Ok((files.clone(), marks)), "{code} {query} {again}");
                }
                let found = run(list, Some(code), Some((query, libc::ENOENT)));
                let marks = vec![first.clone()];
                assert_eq!(found, Ok((files.clone(), marks)), "{code} {query}");
            }
        }
    }
}

#[test]
fn a_link_into_a_directory_that_cannot_be_searched_and_a_directory_that_cannot_be_listed_refuse_the_scan_beside_the_directories_opened()
 {
    let scratch = Scratch::new("constants-walk");
    let root = scratch.0.join("crate");
    let every = [
        "lib.rs",
        "mid/one/d.rs",
        "mid/shut/in.rs",
        "mid/two/b.rs",
        "next/after.rs",
    ];
    for file in every {
        written(&root.join(file), b"");
    }
    written(&root.join("Cargo.toml"), b"");
    let locked = scratch.0.join("locked");
    written(&locked.join("inside/in.rs"), b"");
    let link = root.join("mid/side");
    symlink("../../locked/inside", &link).expect("the link is made");
    for (name, target, code) in [
        ("below", "../lib.rs/x", libc::ENOTDIR),
        ("loop", "loop", libc::ELOOP),
    ] {
        let passed = root.join("mid").join(name);
        symlink(target, &passed).expect("the link is made");
        let status = fs::metadata(&passed).map(drop);
        assert_eq!(
            status.map_err(|error| error.raw_os_error()),
            Err(Some(code))
        );
    }
    let walk = || parted(walked(&root, sorted, fs::DirEntry::file_type, fs::metadata));
    let table = || {
        let path = Text::from_os(root.join("lib.rs").as_os_str());
        crate_constants(&mut sources(&scratch.0), &mut Constants::new(), &path)
    };
    assert!(fs::metadata(&link).is_ok_and(|status| status.is_dir()));
    let linked = vec![("mid/side".to_owned(), Entry::Linked)];
    assert_eq!(walk(), Ok((every.map(str::to_owned).to_vec(), linked)));
    let shut = root.join("mid/shut");
    let mode = |mode| {
        for folder in [&locked, &shut] {
            fs::set_permissions(folder, fs::Permissions::from_mode(mode)).expect("the mode is set");
        }
    };
    mode(0o000);
    let refused = |error: io::Error| error.kind() == io::ErrorKind::PermissionDenied;
    let unsearched = fs::metadata(&link).is_err_and(refused);
    let unlisted = fs::read_dir(&shut).is_err_and(refused);
    let found = walk();
    let sealed = table();
    mode(0o700);
    if !(unsearched && unlisted) {
        eprintln!(
            "a_link_into_a_directory_that_cannot_be_searched_and_a_directory_that_cannot_be_listed_refuse_the_scan_beside_the_directories_opened: this process searches or lists a mode-000 directory; the refusal is not checked"
        );
    }
    let expected: Vec<String> = every
        .into_iter()
        .filter(|file| !(unlisted && *file == "mid/shut/in.rs"))
        .map(str::to_owned)
        .collect();
    let marks: Marks = [
        (unlisted, "mid/shut", Entry::Denied("listing", libc::EACCES)),
        (
            unsearched,
            "mid/side",
            Entry::Denied("status", libc::EACCES),
        ),
        (!unsearched, "mid/side", Entry::Linked),
    ]
    .into_iter()
    .filter(|(held, _, _)| *held)
    .map(|(_, name, entry)| (name.to_owned(), entry))
    .collect();
    assert_eq!(found, Ok((expected, marks)));
    let entered = text!(
        "Rust source ",
        Text::from_os(link.as_os_str()),
        ": the entry is a symbolic link to a directory, and the scan of a crate descends \
         directories alone"
    );
    let stopped = |table: Result<Arc<super::Holders>, Refusal>, sentence: &Text| {
        let refusal = table.expect_err("the scan refuses the entry");
        assert_eq!(
            (refusal.kind(), refusal.sentence()),
            (Kind::Refused, sentence)
        );
    };
    if unlisted {
        stopped(sealed, &denied(&shut, "listing", libc::EACCES));
    } else if unsearched {
        stopped(sealed, &denied(&link, "status", libc::EACCES));
    } else {
        stopped(sealed, &entered);
    }
    stopped(table(), &entered);
    symlink("mid/one", root.join("across")).expect("the link is made");
    let long = root.join("next/long");
    symlink("x".repeat(300), &long).expect("the link is made");
    let status = fs::metadata(&long).map(drop);
    assert_eq!(
        status.map_err(|error| error.raw_os_error()),
        Err(Some(libc::ENAMETOOLONG)),
        "the file system of the temporary directory refuses a name of 300 bytes"
    );
    assert_eq!(faulted(walk()), queried(&long, libc::ENAMETOOLONG));
    assert_eq!(faulted(table()), queried(&long, libc::ENAMETOOLONG));
}

/// `side` and `odd.rs` link to a directory, `file` to a regular file, `null.rs` to a character
/// device and `gone` to nothing. The walk marks the two links to a directory in either listing
/// order. A status of `side` that fails with `ENOENT`, `ENOTDIR`, `EBADF` or `ELOOP` leaves
/// `side` unmarked. For `EACCES` or `EPERM` the walk returns `side` as denied and reads
/// `real` in either listing order.
#[test]
fn a_link_is_marked_where_its_status_is_a_directory_beside_each_other_status_of_a_link() {
    let scratch = Scratch::new("constants-walk");
    let root = scratch.0.join("crate");
    written(&root.join("lib.rs"), b"");
    written(&root.join("real/inner.rs"), b"");
    for (link, target) in [
        ("side", "real"),
        ("odd.rs", "real"),
        ("file", "lib.rs"),
        ("null.rs", "/dev/null"),
        ("gone", "absent"),
    ] {
        symlink(target, root.join(link)).expect("the link is made");
    }
    let device = fs::metadata(root.join("null.rs")).expect("the device has a status");
    assert!(!device.is_dir() && !device.is_file(), "{device:?}");
    let run = |list: Lister, code: Option<i32>| {
        let status = |path: PathBuf| match code {
            Some(code) if path == root.join("side") => Err(io::Error::from_raw_os_error(code)),
            _ => fs::metadata(&path),
        };
        parted(walked(&root, list, fs::DirEntry::file_type, status))
    };
    let files = ["lib.rs", "real/inner.rs"].map(str::to_owned).to_vec();
    let odd = ("odd.rs".to_owned(), Entry::Linked);
    let read = |side: Option<Entry>| {
        let side = side.map(|entry| ("side".to_owned(), entry));
        let marks: Marks = [Some(odd.clone()), side].into_iter().flatten().collect();
        Ok((files.clone(), marks))
    };
    for list in [sorted, reversed] {
        assert_eq!(run(list, None), read(Some(Entry::Linked)));
        for code in [libc::ENOENT, libc::ENOTDIR, libc::EBADF, libc::ELOOP] {
            assert_eq!(run(list, Some(code)), read(None), "{code}");
        }
        let fault = queried(&root.join("side"), libc::EIO);
        assert_eq!(faulted(run(list, Some(libc::EIO))), fault);
        for code in [libc::EACCES, libc::EPERM] {
            let denied = Entry::Denied("status", code);
            assert_eq!(run(list, Some(code)), read(Some(denied)), "{code}");
        }
    }
}

#[test]
fn a_name_outside_utf_8_is_returned_by_its_components_and_named_in_a_fault_beside_the_tree_without_the_fault()
 {
    let scratch = Scratch::new("constants-walk");
    let root = scratch.0.join("crate");
    let odd = OsStr::from_bytes(b"d\xff");
    let folder = root.join(odd).join("deep");
    written(&folder.join("inner.rs"), b"");
    let walk = || walked(&root, sorted, fs::DirEntry::file_type, fs::metadata);
    let names = vec![
        Text::from_os(odd),
        Text::from("deep"),
        Text::from("inner.rs"),
    ];
    assert_eq!(
        walk(),
        Ok(vec![(names, folder.join("inner.rs"), Entry::Source)])
    );
    let fault = unnamed(&folder.join("long.rs"));
    let (found, asked) = spied(&root, &folder, Some((0, libc::EACCES)));
    assert_eq!(asked, ["inner.rs", "long.rs"]);
    assert_eq!(faulted(found), fault);
}

#[test]
fn a_file_s_table_holds_the_item_of_an_earlier_letter_and_leaves_out_one_assigned_after_unicode_13()
{
    assert_eq!(
        answers(
            "a_file_s_table_holds_the_item_of_an_earlier_letter_and_leaves_out_one_assigned_after_unicode_13"
        ),
        1
    );
}

#[test]
fn a_kept_crate_table_answers_for_a_second_name_beside_a_fresh_value_that_reads_the_crate_again() {
    let case = case(
        "a_kept_crate_table_answers_for_a_second_name_beside_a_fresh_value_that_reads_the_crate_again",
    );
    let (read, refused) = (tree(case, "read"), tree(case, "refused"));
    let planted = planted(read);
    let mut sources = planted.sources();
    let mut kept = Constants::new();
    check(&planted, &mut sources, &mut kept, ask(read, 0));
    let spare = planted.root.join("crate/src/spare.rs");
    assert!(spare.is_file(), "the first ask scanned {}", spare.display());
    fs::write(&spare, "pub const D: usize = 5;\n").expect("the scanned file changes");
    for path in names(refused, "oversized") {
        oversized(&planted.root.join(path));
    }
    let second = planted.asked(&mut sources, &mut kept, ask(read, 1));
    assert_eq!(
        json::dump(&second),
        json::dump(expected(ask(read, 1))),
        "the table kept ahead of the refused file answers for a name the first ask did not look up"
    );
    for at in [0, 1] {
        check(
            &planted,
            &mut sources,
            &mut Constants::new(),
            ask(refused, at),
        );
    }
}

#[test]
fn a_refusal_of_the_ninth_lookup_is_returned_beside_the_crate_that_reads_none_there() {
    let name = "a_refusal_of_the_ninth_lookup_is_returned_beside_the_crate_that_reads_none_there";
    assert_eq!(answers(name), 6);
    let ninth = |label: &str| json::dump(expected(ask(tree(case(name), label), 0)));
    assert!(ninth("refused").contains("big.rs"), "{}", ninth("refused"));
    assert!(
        ninth("unlisted").contains("layout.rs"),
        "{}",
        ninth("unlisted")
    );
    assert_eq!(ninth("read").trim_end(), "null");
}

#[test]
fn a_second_root_or_blob_limit_is_a_fault_ahead_of_a_cold_crate_table_s_reads_and_with_no_crate_above_the_path()
 {
    let case = case(
        "a_crate_table_keeps_its_first_answer_beside_a_fresh_value_that_reads_the_crate_again",
    );
    let read = tree(case, "read");
    let (planted, other) = (planted(read), self::planted(read));
    let file = "crate/src/lib.rs";
    let (path, symbol) = (planted.path(file), Text::from("pub const A"));
    let loose = planted.path("loose.rs");
    let long = format!("crate/{}/lib.rs", "x".repeat(4096));
    let first = 1 << 12;
    let limit = u64::try_from(self::file(read, file).len()).expect("a length fits") - 1;
    let warm = || planted.sources().with_blob_limit(first);
    let lowered = || planted.sources().with_blob_limit(limit);
    let elsewhere = || other.sources().with_blob_limit(first);
    let mut cold = Constants::new();
    let bound = anchored(&mut warm(), &mut cold, &path, &symbol);
    assert_eq!(bound, Ok(None));
    assert!(cold.crates.is_empty(), "{:?}", cold.crates);
    for tree in [&planted, &other] {
        over(&tree.root.join("crate/src/huge/big.rs"), first);
    }
    let limits = text!(
        "the constants read under the blob limit ",
        first.to_string(),
        " are asked for under the blob limit ",
        limit.to_string()
    );
    let roots = text!(
        "the constants of the root ",
        Text::from_os(planted.root.as_os_str()).repr(),
        " are asked for under the root ",
        Text::from_os(other.root.as_os_str()).repr()
    );
    let faults = [
        (crate_constants(&mut lowered(), &mut cold, &path), &limits),
        (crate_constants(&mut lowered(), &mut cold, &loose), &limits),
        (
            crate_constants(&mut elsewhere(), &mut cold, &other.path(file)),
            &roots,
        ),
        (
            crate_constants(&mut elsewhere(), &mut cold, &other.path("loose.rs")),
            &roots,
        ),
        (
            crate_constants(&mut lowered(), &mut cold, &planted.path(&long)),
            &limits,
        ),
        (
            crate_constants(&mut elsewhere(), &mut cold, &other.path(&long)),
            &roots,
        ),
    ];
    for (refused, sentence) in faults {
        let fault = refused.expect_err("a second root or blob limit is refused");
        assert_eq!((fault.kind(), fault.sentence()), (Kind::Fault, sentence));
    }
    assert!(cold.crates.is_empty(), "{:?}", cold.crates);
    // Under the bound root and blob limit, the crate's reads reach the planted file and refuse it,
    // and a path with no crate above it has an empty table.
    let refusal = crate_constants(&mut warm(), &mut cold, &path)
        .expect_err("the crate's reads refuse the planted file");
    assert_eq!(refusal.kind(), Kind::Refused, "{refusal:?}");
    let empty = crate_constants(&mut warm(), &mut cold, &loose);
    assert_eq!(empty.map(|holders| holders.len()), Ok(0));
    let fault = crate_constants(&mut warm(), &mut cold, &planted.path(&long))
        .expect_err("the status of a manifest below an overlong name is a fault");
    let manifest = planted.root.join(&long).with_file_name("Cargo.toml");
    let sentence = text!(
        Text::from_os(manifest.as_os_str()),
        ": ",
        io::Error::from_raw_os_error(libc::ENAMETOOLONG).to_string()
    );
    assert_eq!((fault.kind(), fault.sentence()), (Kind::Fault, &sentence));
}

#[test]
fn many_declarations_of_each_of_three_long_value_texts_share_one_copy_of_each_text() {
    let case = case("a_second_root_is_a_fault_beside_a_second_sources_over_the_same_root");
    let planted = planted(tree(case, "one"));
    let rows = planted.log.parent().expect("the log stands in a directory");
    let file = "crate/src/lib.rs";
    fs::write(planted.root.join(file), "many declarations\n").expect("the file changes");
    let texts = [("LONG_A", "7"), ("LONG_B", "8"), ("LONG_C", "9")];
    let mut reply = String::new();
    for (name, digit) in texts {
        for _ in 0..40 {
            reply += &format!("production\titem\tpub const {name}\n");
        }
        let long = digit.repeat(2048);
        reply += &format!("production\tvalue\tpub const {name} = {long}\n");
    }
    replied(rows, &planted.root, file, &reply);
    let (mut sources, mut constants) = (planted.sources(), Constants::new());
    let path = planted.path(file);
    for (name, digit) in texts {
        let found = production(&mut sources, &mut constants, &path, &Text::from(name))
            .expect("the file lists");
        assert_eq!(found.len(), 40, "{name}");
        let handles: Vec<Arc<Text>> = found
            .into_iter()
            .map(|(_, value)| value.expect("the declaration has a value row"))
            .collect();
        assert_eq!(*handles[0], digit.repeat(2048).as_str());
        assert!(
            handles
                .iter()
                .all(|handle| Arc::ptr_eq(handle, &handles[0])),
            "{name}"
        );
    }
}

#[path = "constants_walk_tests.rs"]
mod walk;
