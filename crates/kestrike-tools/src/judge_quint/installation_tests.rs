//! The cases hold [`check_identity`] to a small registry and an identity record that passes it, each
//! edited one member at a time, [`trees`] to two staged trees, and the committed lockfile to the
//! registry and to the floors of its flagged packages.

use std::fs;
use std::io;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use super::architecture::X86_64;
use super::installation::{self, REGISTRY, architecture, check_identity, trees, trees_by};
use super::models::{JUDGE, with_judge};
use crate::genmc::case::tests::socket_at;
use crate::genmc::refusal::{Code, Error};
use crate::install_digest::install_digest;
use crate::json::{self, Object, Value};
use crate::ownership::real_uid;
use crate::paths::tests::Scratch;
use crate::python::{equal, hexdigest};
use crate::text::Text;

fn get<'a>(object: &'a Object, key: &str) -> &'a Value {
    object.get(key).unwrap_or_else(|| {
        panic!(
            "no member {key} in {}",
            json::line(&Value::Object(object.clone()))
        )
    })
}

fn string(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("a UTF-8 text"),
        other => panic!("{other:?} is no text"),
    }
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

fn members(pairs: Vec<(&str, Value)>) -> Value {
    let mut object = Object::new();
    for (key, value) in pairs {
        object.insert(key, value);
    }
    Value::Object(object)
}

fn parsed(text: &str) -> Object {
    match json::parse(text) {
        Ok(Value::Object(object)) => object,
        other => panic!("{text} is no JSON object: {other:?}"),
    }
}

const DECLARED: &str = r#"{"java": {"version": "21.0.1", "install": "aa"}, "node": {"version": "v24", "install": "bb"}, "apalache": {"version": "0.62.1", "install": "cc"}, "quint": {"version": "0.33.0", "install": "dd"}}"#;
const RECORD: &str = r#"{"java": {"version": "openjdk \"21.0.1\" LTS", "install": {"sha256": "aa", "files": 3}}, "node": {"version": "v24", "install": {"sha256": "bb"}}, "apalache": {"install": {"sha256": "cc"}}, "quint": {"version": "0.33.0", "apalache": "0.62.1", "install": {"sha256": "dd"}}, "models": {"quint/a.qnt": "11", "quint/b.qnt": "22"}}"#;
const LISTED: &str = r#"{"quint/a.qnt": "11", "quint/b.qnt": "22"}"#;

/// The error's class and its text, where a refusal is a tool failure.
fn worded(error: &Error) -> String {
    let class = match error {
        Error::Refusal(refusal) => {
            assert_eq!(refusal.code(), Code::ToolFailure, "{refusal:?}");
            "refused"
        }
        Error::Key(_) => "key",
        Error::Type(_) => "type",
        Error::Value(_) => "value",
        Error::Os(_) => "os",
        other => panic!("another class: {other:?}"),
    };
    format!("{class}: {error}")
}

/// `checked` holds the record of the JSON text `record` to the registry `declared` and the listing
/// [`LISTED`]. A record whose `models` are an object takes the digest of the judge beside them, as the
/// identity writes it.
fn checked(declared: &str, record: &str) -> Result<(), String> {
    let mut record = parsed(record);
    if let Some(Value::Object(models)) = record.get("models") {
        let models = with_judge(models);
        record.insert("models", Value::Object(models));
    }
    let listing = parsed(LISTED);
    check_identity(&parsed(declared), &record, Ok(&listing)).map_err(|error| worded(&error))
}

/// `replaced` is `text` with its one `from` as `to`.
fn replaced(text: &str, from: &str, to: &str) -> String {
    assert_eq!(text.matches(from).count(), 1, "{from}");
    text.replace(from, to)
}

fn refuses(rows: &[(&str, &str, &str)]) {
    for (from, to, reason) in rows {
        let ended = checked(DECLARED, &replaced(RECORD, from, to));
        assert_eq!(ended, Err((*reason).to_owned()), "{to}");
    }
}

const JAVA: &str = r#""version": "openjdk \"21.0.1\" LTS""#;
const CHANGED: &str =
    "refused: the model, runner or replay source changed since the identity was taken";

/// The java version is a substring of the reported text, between double quotes, or an element of a
/// reported list; every other value agrees by equality.
#[test]
fn a_record_that_matches_the_registry_passes() {
    assert_eq!(checked(DECLARED, RECORD), Ok(()));
    for (from, to) in [
        (JAVA, r#""version": ["x", "\"21.0.1\""]"#),
        (JAVA, r#""version": {"\"21.0.1\"": null}"#),
        (
            r#""quint/a.qnt": "11", "quint/b.qnt": "22""#,
            r#""quint/b.qnt": "22", "quint/a.qnt": "11""#,
        ),
    ] {
        assert_eq!(
            checked(DECLARED, &replaced(RECORD, from, to)),
            Ok(()),
            "{to}"
        );
    }
    let numbers = replaced(DECLARED, r#""install": "cc""#, r#""install": 7"#);
    let record = replaced(RECORD, r#""sha256": "cc""#, r#""sha256": 7.0"#);
    assert_eq!(checked(&numbers, &record), Ok(()));
}

#[test]
fn each_tool_or_tree_other_than_the_declared_one_is_refused() {
    let jdk = "refused: the JDK install tree differs from the declared sha256 aa";
    let quint = "refused: quint '0.33.0' or its node_modules tree differs from the declared 0.33.0 \
                 install";
    refuses(&[
        (
            JAVA,
            r#""version": "openjdk \"21.0.12\"""#,
            r#"refused: java reports 'openjdk "21.0.12"', declared 21.0.1"#,
        ),
        (
            JAVA,
            r#""version": ["21.0.1"]"#,
            "refused: java reports ['21.0.1'], declared 21.0.1",
        ),
        (r#""sha256": "aa""#, r#""sha256": "ab""#, jdk),
        (r#"{"sha256": "aa", "files": 3}"#, r#"{"files": 3}"#, jdk),
        (r#"{"sha256": "aa", "files": 3}"#, "[]", jdk),
        (r#"{"sha256": "aa", "files": 3}"#, "0", jdk),
        (
            r#""version": "v24""#,
            r#""version": "v18""#,
            "refused: node reports 'v18', declared v24",
        ),
        (
            r#""sha256": "bb""#,
            r#""sha256": "aa""#,
            "refused: the Node.js install tree differs from the declared sha256 bb",
        ),
        (
            r#""apalache": {"install": {"sha256": "cc"}}"#,
            r#""apalache": {}"#,
            "refused: the Apalache install tree differs from the declared sha256 cc",
        ),
        (
            r#""version": "0.33.0""#,
            r#""version": "0.32.0""#,
            "refused: quint '0.32.0' or its node_modules tree differs from the declared 0.33.0 install",
        ),
        (r#""sha256": "dd""#, r#""sha256": "aa""#, quint),
        (
            r#""apalache": "0.62.1""#,
            r#""apalache": "0.61.0""#,
            "refused: quint launches Apalache '0.61.0', declared 0.62.1",
        ),
        (r#""quint/a.qnt": "11""#, r#""quint/a.qnt": "12""#, CHANGED),
        (r#""quint/a.qnt": "11", "#, "", CHANGED),
        (
            r#""quint/a.qnt": "11""#,
            r#""quint/a.qnt": "11", "x": "1""#,
            CHANGED,
        ),
        (
            r#"{"quint/a.qnt": "11", "quint/b.qnt": "22"}"#,
            "null",
            CHANGED,
        ),
    ]);
    let numbers = replaced(DECLARED, r#""install": "cc""#, r#""install": 7"#);
    let reason = "refused: the Apalache install tree differs from the declared sha256 7";
    assert_eq!(checked(&numbers, RECORD), Err(reason.into()));
}

/// The digest of the judge's own sources stands in the record beside the listed files.
#[test]
fn a_record_without_the_judge_s_digest_or_with_another_is_refused() {
    let (declared, listing, record) = (parsed(DECLARED), parsed(LISTED), parsed(RECORD));
    let mut other = record.clone();
    let mut models = listing.clone();
    models.insert(JUDGE, Value::String("0".repeat(64).into()));
    other.insert("models", Value::Object(models));
    for record in [&record, &other] {
        let ended = check_identity(&declared, record, Ok(&listing));
        assert_eq!(ended.map_err(|error| worded(&error)), Err(CHANGED.into()));
    }
}

/// A version is read from an empty object where the record lacks its tool, and a tree from the
/// record's member itself.
#[test]
fn an_absent_tool_has_no_version_and_an_absent_member_is_a_key_error() {
    let java = r#""java": {"version": "openjdk \"21.0.1\" LTS", "install": {"sha256": "aa", "files": 3}}, "#;
    let node = r#""node": {"version": "v24", "install": {"sha256": "bb"}}, "#;
    let apalache = r#""apalache": {"install": {"sha256": "cc"}}, "#;
    let quint =
        r#""quint": {"version": "0.33.0", "apalache": "0.62.1", "install": {"sha256": "dd"}}, "#;
    refuses(&[
        (java, "", "refused: java reports None, declared 21.0.1"),
        (node, "", "refused: node reports None, declared v24"),
        (apalache, "", "key: 'apalache'"),
        (
            quint,
            "",
            "refused: quint None or its node_modules tree differs from the declared 0.33.0 install",
        ),
        (
            r#""apalache": "0.62.1", "#,
            "",
            "refused: quint launches Apalache None, declared 0.62.1",
        ),
    ]);
    let bare = DECLARED.replace("v24", "null").replace(r#""null""#, "null");
    assert_eq!(
        checked(&bare, &replaced(RECORD, node, "")),
        Err("key: 'node'".into())
    );
    for (from, to, key) in [
        (
            r#""java": {"version": "21.0.1", "install": "aa"}, "#,
            "",
            "'java'",
        ),
        (r#", "install": "aa""#, "", "'install'"),
        (r#""version": "v24", "#, "", "'version'"),
        (r#", "install": "bb""#, "", "'install'"),
        (
            r#", "quint": {"version": "0.33.0", "install": "dd"}"#,
            "",
            "'quint'",
        ),
        (r#""version": "0.62.1", "#, "", "'version'"),
    ] {
        let ended = checked(&replaced(DECLARED, from, to), RECORD);
        assert_eq!(ended, Err(format!("key: {key}")), "{from}");
    }
}

#[test]
fn a_member_read_from_a_value_of_another_type_is_a_type_error() {
    for (from, to) in [
        (JAVA, r#""version": null"#),
        (JAVA, r#""version": 21"#),
        (JAVA, r#""version": true"#),
        (r#"{"sha256": "aa", "files": 3}"#, r#""aa""#),
        (r#"{"sha256": "aa", "files": 3}"#, "[1]"),
        (r#"{"version": "v24", "install": {"sha256": "bb"}}"#, "[]"),
        (r#"{"install": {"sha256": "cc"}}"#, r#""cc""#),
    ] {
        let ended = checked(DECLARED, &replaced(RECORD, from, to)).unwrap_err();
        assert!(ended.starts_with("type: "), "{to}: {ended}");
    }
    let ended = checked(r#"{"java": []}"#, RECORD).unwrap_err();
    assert!(ended.starts_with("type: "), "{ended}");
}

/// The checks run in this order: java's version, its tree, node's version, its tree, Apalache's tree,
/// quint's version and tree, the Apalache it launches, the models. Each step here repairs the first
/// breach of the step before it.
#[test]
fn the_first_of_the_breaches_ends_the_check() {
    let breaches = [
        (JAVA, r#""version": "v""#, "java reports 'v'"),
        (r#""sha256": "aa""#, r#""sha256": "x""#, "the JDK install"),
        (
            r#""version": "v24""#,
            r#""version": "v""#,
            "node reports 'v'",
        ),
        (
            r#""sha256": "bb""#,
            r#""sha256": "x""#,
            "the Node.js install",
        ),
        (
            r#""sha256": "cc""#,
            r#""sha256": "x""#,
            "the Apalache install",
        ),
        (
            r#""version": "0.33.0""#,
            r#""version": "v""#,
            "quint 'v' or",
        ),
        (
            r#""apalache": "0.62.1""#,
            r#""apalache": "v""#,
            "quint launches Apalache 'v'",
        ),
        (
            r#""quint/a.qnt": "11""#,
            r#""quint/a.qnt": "x""#,
            "the model, runner",
        ),
    ];
    for at in 0..breaches.len() {
        let breached =
            |record: String, (from, to, _): &(&str, &str, &str)| replaced(&record, from, to);
        let record = breaches[at..].iter().fold(RECORD.to_owned(), breached);
        let ended = checked(DECLARED, &record).unwrap_err();
        let lead = format!("refused: {}", breaches[at].2);
        assert!(ended.starts_with(&lead), "{ended}");
    }
}

#[test]
fn a_failed_listing_comes_back_as_the_caller_gave_it_behind_every_earlier_check() {
    let ended = |record: &str| {
        let failure = Error::Os(io::Error::other("the listing's own failure"));
        let ended = check_identity(&parsed(DECLARED), &parsed(record), Err(failure));
        worded(&ended.expect_err("an error"))
    };
    assert_eq!(ended(RECORD), "os: the listing's own failure");
    let breached = replaced(RECORD, r#""apalache": "0.62.1""#, r#""apalache": "0.61.0""#);
    let reason = "refused: quint launches Apalache '0.61.0', declared 0.62.1";
    assert_eq!(ended(&breached), reason);
}

fn registered(scratch: &Path, text: &str) {
    let path = scratch.join(REGISTRY);
    fs::create_dir_all(path.parent().expect("a directory above the registry"))
        .expect("the registry's directory is made");
    fs::write(path, text).expect("the registry is written");
}

/// A scratch top with a staged `node` tree of one executable and one link to it, a staged `modules`
/// tree of one plain file, and the digest of each tree's manifest.
fn staged() -> (Scratch, [String; 2]) {
    let scratch = Scratch::new("judge-quint-installation");
    for (root, file, mode) in [("node", "run", 0o755), ("modules", "data", 0o644)] {
        fs::create_dir(scratch.0.join(root)).expect("the root is made");
        let path = scratch.0.join(root).join(file);
        fs::write(&path, root).expect("the file is written");
        let mode = fs::Permissions::from_mode(mode);
        fs::set_permissions(path, mode).expect("the mode is set");
    }
    symlink("run", scratch.0.join("node/through")).expect("the link is made");
    let sha = |text: &str| hexdigest(text.as_bytes());
    let node = format!("x {} run\nlink run through\n", sha("node"));
    let modules = format!("- {} data\n", sha("modules"));
    (scratch, [sha(&node), sha(&modules)])
}

fn staged_trees(scratch: &Path) -> Result<(), String> {
    let ended = trees(
        scratch,
        X86_64,
        &scratch.join("node"),
        &scratch.join("modules"),
    );
    ended.map_err(|error| {
        let top = scratch.to_str().expect("a UTF-8 path");
        worded(&error).replace(top, "{top}")
    })
}

fn declares(node: &str, modules: &str) -> String {
    format!(r#"{{"node": {{"install": {node}}}, "quint": {{"install": {modules}}}}}"#)
}

/// A root that stands as no directory, or not at all, digests as an empty tree.
#[test]
fn staged_trees_are_held_to_the_declared_digests_of_their_manifests() {
    let (scratch, [node, modules]) = staged();
    let quoted = |digest: &str| format!("\"{digest}\"");
    let other = "0".repeat(64);
    for (declared, ended) in [
        ([&node, &modules], Ok(())),
        (
            [&other, &other],
            Err(format!(
                "refused: the staged node tree digests to {node}, declared {other}"
            )),
        ),
        (
            [&node, &other],
            Err(format!(
                "refused: the staged node_modules tree digests to {modules}, declared {other}"
            )),
        ),
    ] {
        registered(
            &scratch.0,
            &declares(&quoted(declared[0]), &quoted(declared[1])),
        );
        assert_eq!(staged_trees(&scratch.0), ended);
    }
    let none = hexdigest(b"");
    fs::remove_dir_all(scratch.0.join("node")).expect("the tree leaves");
    registered(&scratch.0, &declares(&quoted(&none), &quoted(&modules)));
    assert_eq!(staged_trees(&scratch.0), Ok(()));
    for (declared, written) in [
        ("null", "None"),
        ("7", "7"),
        (r#"{"sha256": 1}"#, "{'sha256': 1}"),
    ] {
        registered(&scratch.0, &declares(declared, "null"));
        let reason = format!("refused: the staged node tree digests to {none}, declared {written}");
        assert_eq!(staged_trees(&scratch.0), Err(reason));
    }
}

#[test]
fn a_registry_that_is_unreadable_or_declares_no_install_is_a_tool_failure() {
    let (scratch, _) = staged();
    let unreadable = "refused: unreadable {top}/verification/quint/expected.json: ";
    let absent = format!("{unreadable}No such file or directory (os error 2)");
    assert_eq!(staged_trees(&scratch.0), Err(absent));
    for (registry, reason) in [
        ("[]", "the JSON root is not an object"),
        (r#"{"node": 1, "node": 1}"#, "the object repeats ['node']"),
    ] {
        registered(&scratch.0, registry);
        assert_eq!(
            staged_trees(&scratch.0),
            Err(format!("{unreadable}{reason}"))
        );
    }
    let lead = "refused: {top}/verification/quint/expected.json declares no node or quint install \
                digest: ";
    for (registry, reason) in [
        ("{}", "'node'"),
        (r#"{"node": {}, "quint": {"install": "m"}}"#, "'install'"),
        (r#"{"node": {"install": "n"}}"#, "'quint'"),
        (r#"{"node": {"install": "n"}, "quint": {}}"#, "'install'"),
        (
            r#"{"node": "n", "quint": {"install": "m"}}"#,
            "the member install of a value that is no object",
        ),
        (
            r#"{"node": {"install": "n"}, "quint": null}"#,
            "the member install of a value that is no object",
        ),
    ] {
        registered(&scratch.0, registry);
        assert_eq!(
            staged_trees(&scratch.0),
            Err(format!("{lead}{reason}")),
            "{registry}"
        );
    }
}

#[test]
fn a_tree_that_cannot_be_digested_is_an_error_that_names_its_entry() {
    let (scratch, _) = staged();
    registered(&scratch.0, &declares("null", "null"));
    let entry = scratch.0.join("node/entry");
    socket_at(&entry);
    let ended = staged_trees(&scratch.0).unwrap_err();
    assert!(
        ended.starts_with("os: ") && ended.contains("{top}/node/entry"),
        "{ended}"
    );
    fs::remove_file(&entry).expect("the socket leaves");
    if real_uid() != 0 {
        fs::write(&entry, "shut").expect("the file is written");
        let shut = fs::Permissions::from_mode(0o0);
        fs::set_permissions(&entry, shut).expect("the mode is set");
        let ended = trees(
            &scratch.0,
            X86_64,
            &scratch.0.join("node"),
            &scratch.0.join("modules"),
        );
        match ended {
            Err(Error::Os(error)) => assert_eq!(error.kind(), io::ErrorKind::PermissionDenied),
            other => panic!("{other:?}"),
        }
        fs::remove_file(&entry).expect("the file leaves");
    }
    let raw = std::os::unix::ffi::OsStrExt::from_bytes(b"raw\xff");
    let raw: &std::ffi::OsStr = raw;
    fs::write(scratch.0.join("node").join(raw), "").expect("the file is written");
    let ended = staged_trees(&scratch.0).unwrap_err();
    assert!(ended.starts_with("value: "), "{ended}");
}

#[test]
fn trees_digests_the_node_tree_then_the_modules_tree_each_once_behind_both_declarations() {
    let declared = |node: &str, modules: &str| {
        format!(r#"{{"node": {{"install": "{node}"}}, "quint": {{"install": "{modules}"}}}}"#)
    };
    let cases = [
        (r#"{"node": {"install": "n"}}"#.to_owned(), vec![]),
        (declared("other", "m"), vec!["node"]),
        (declared("n", "other"), vec!["node", "modules"]),
        (declared("n", "m"), vec!["node", "modules"]),
    ];
    for (registry, wanted) in cases {
        let scratch = Scratch::new("judge-quint-installation");
        let scratch = scratch.0.as_path();
        registered(scratch, &registry);
        let mut digested = Vec::new();
        let found = trees_by(
            scratch,
            X86_64,
            &scratch.join("node/./"),
            &scratch.join("modules"),
            |root| {
                digested.push(root.to_path_buf());
                Ok(if root.ends_with("node") { "n" } else { "m" }.to_owned())
            },
        );
        let wanted: Vec<PathBuf> = wanted.iter().map(|name| scratch.join(name)).collect();
        assert_eq!(digested, wanted, "{registry}");
        assert_eq!(
            found.is_ok(),
            wanted.len() == 2 && registry.contains("\"m\""),
            "{registry}"
        );
    }
}

fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read_tree_json(below: &str) -> Object {
    let text =
        fs::read_to_string(top().join(below)).unwrap_or_else(|error| panic!("{below}: {error}"));
    match json::parse(&text) {
        Ok(Value::Object(object)) => object,
        other => panic!("{below} is no JSON object: {other:?}"),
    }
}

#[test]
fn the_lockfile_pins_every_dependency_and_quint_to_the_declared_archive() {
    let manifest = read_tree_json("verification/quint/package.json");
    let lock = read_tree_json("verification/quint/package-lock.json");
    let registry = read_tree_json("verification/quint/expected.json");
    let dependencies = get(&manifest, "dependencies");
    let archive = || Value::String(Text::from("file:quint.tgz"));
    assert!(equal(
        dependencies,
        &members(vec![("@informalsystems/quint", archive())])
    ));
    let packages = object(get(&lock, "packages"));
    assert!(equal(
        get(object(get(packages, "")), "dependencies"),
        dependencies
    ));
    let quint = object(get(packages, "node_modules/@informalsystems/quint"));
    assert!(equal(
        get(quint, "version"),
        get(object(get(&registry, "quint")), "version")
    ));
    assert!(equal(get(quint, "resolved"), &archive()));
    for (name, entry) in packages.iter().filter(|(name, _)| !name.is_empty()) {
        let entry = object(entry);
        let empty = Text::new();
        let field = |key: &str| match entry.get(key) {
            Some(Value::String(text)) => text,
            Some(other) => panic!("{name}: {key} {other:?} is no text"),
            None => &empty,
        };
        assert!(
            field("integrity").starts_with(&Text::from("sha512-")),
            "{name}: {entry:?}"
        );
        assert!(
            ["https://registry.npmjs.org/", "file:quint.tgz"]
                .iter()
                .any(|prefix| field("resolved").starts_with(&Text::from(*prefix))),
            "{name}: {entry:?}"
        );
    }
}

/// The Quint release that [`FLAGGED`]'s overrides were decided on.
const QUINT: &str = "0.33.0";

/// A flagged package, the first release outside its advisories' ranges, and, where an override lifts
/// it there, the range that Quint [`QUINT`] declares for it.
type Flagged = (&'static str, &'static str, Option<&'static str>);

const FLAGGED: [Flagged; 3] = [
    ("adm-zip", "0.6.1", Some("^0.5.16")),
    ("tar", "8.0.2", Some("^7.5.13")),
    ("cross-spawn", "7.1.1", None),
];

/// `release` returns `Some([major, minor, patch])` for exactly three dot-separated ASCII
/// decimal fields that each fit in `u64` and carry no leading zero. Every other input yields
/// `None`.
fn release(version: &str) -> Option<[u64; 3]> {
    let number = |part: &str| {
        let digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
        let plain = part == "0" || !part.starts_with('0');
        (digits && plain)
            .then(|| part.parse::<u64>().ok())
            .flatten()
    };
    let mut parts = version.split('.').map(number);
    let numbers = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(numbers)
}

fn stated(version: &str) -> [u64; 3] {
    release(version).unwrap_or_else(|| panic!("{version} is no major.minor.patch release"))
}

/// The package a lock entry installs: its `name`, which npm writes where the directory bears
/// another name, and otherwise the path behind the last `node_modules/`.
fn installed<'a>(path: &'a str, entry: &'a Object) -> &'a str {
    match entry.get("name") {
        Some(name) => string(name),
        None => path
            .rsplit_once("node_modules/")
            .map_or(path, |(_, name)| name),
    }
}

/// Refuses a flagged package with no locked copy, a copy below its floor, and a copy whose
/// `resolved` is another archive than its version's on the registry.
fn check_floors(packages: &Object) -> Result<(), String> {
    for (package, floor, _) in FLAGGED {
        let least = stated(floor);
        let archives = format!("https://registry.npmjs.org/{package}/-/{package}-");
        let mut found = false;
        for (path, entry) in packages.iter() {
            let path = path.to_str().expect("a UTF-8 path");
            let entry = object(entry);
            let from = match entry.get("resolved") {
                Some(Value::String(text)) => text.to_str().unwrap_or_default(),
                _ => "",
            };
            let copy = installed(path, entry) == package || from.starts_with(&archives);
            if path.is_empty() || !copy {
                continue;
            }
            found = true;
            let version = string(get(entry, "version"));
            let Some(held) = release(version) else {
                return Err(format!(
                    "{path}: {package} {version} is no major.minor.patch release"
                ));
            };
            if held < least {
                return Err(format!("{path}: {version}"));
            }
            let resolved = string(get(entry, "resolved"));
            if resolved != archive(package, version) {
                return Err(format!("{path}: {version} from {resolved}"));
            }
        }
        if !found {
            return Err(format!("no {package}"));
        }
    }
    Ok(())
}

fn archive(package: &str, version: &str) -> String {
    format!("https://registry.npmjs.org/{package}/-/{package}-{version}.tgz")
}

/// Refuses another Quint release than [`QUINT`], overrides other than `flagged`'s, a declared range
/// other than the row's, and a row whose range admits no release below the floor.
fn check_overrides(flagged: &[Flagged], manifest: &Object, quint: &Object) -> Result<(), String> {
    let version = string(get(quint, "version"));
    if version != QUINT {
        return Err(format!("Quint {version}"));
    }
    let lifted = || {
        flagged
            .iter()
            .filter_map(|(package, floor, range)| range.map(|range| (*package, *floor, range)))
    };
    let decided = lifted().map(|(package, floor, _)| (package, text_value(&format!("^{floor}"))));
    let decided = members(decided.collect());
    let none = members(Vec::new());
    let overrides = manifest.get("overrides").unwrap_or(&none);
    if !equal(overrides, &decided) {
        return Err(format!("overrides {}", json::line(overrides)));
    }
    for (package, floor, range) in lifted() {
        let declared = string(get(object(get(quint, "dependencies")), package));
        if declared != range {
            return Err(format!("Quint declares {package} {declared}"));
        }
        let base = range
            .strip_prefix('^')
            .unwrap_or_else(|| panic!("{package}: {range} is no caret range"));
        if stated(base) >= stated(floor) {
            return Err(format!("{package}: {range} needs no override"));
        }
    }
    Ok(())
}

fn text_value(text: &str) -> Value {
    Value::String(Text::from(text))
}

fn locked_packages() -> Object {
    let lock = read_tree_json("verification/quint/package-lock.json");
    object(get(&lock, "packages")).clone()
}

fn locked_quint() -> Object {
    object(get(
        &locked_packages(),
        "node_modules/@informalsystems/quint",
    ))
    .clone()
}

#[test]
fn the_lockfile_holds_each_flagged_package_at_or_above_its_fixed_release() {
    assert_eq!(check_floors(&locked_packages()), Ok(()));
}

#[test]
fn a_locked_copy_below_its_floor_is_refused_at_its_path() {
    let entry = |package: &str, version: &str| {
        vec![
            ("version", text_value(version)),
            ("resolved", text_value(&archive(package, version))),
        ]
    };
    let named = |package: &str, version: &str| {
        let mut entry = entry(package, version);
        entry.push(("name", text_value(package)));
        entry
    };
    let nested = "node_modules/@informalsystems/quint/node_modules/tar";
    let relabeled = vec![
        ("version", text_value("8.1.12")),
        ("resolved", text_value(&archive("tar", "7.5.22"))),
    ];
    let relabeled_fault = format!("node_modules/tar: 8.1.12 from {}", archive("tar", "7.5.22"));
    let planted = [
        (
            "node_modules/adm-zip",
            entry("adm-zip", "0.5.18"),
            "node_modules/adm-zip: 0.5.18",
        ),
        (
            "node_modules/tar",
            entry("tar", "7.5.22"),
            "node_modules/tar: 7.5.22",
        ),
        (
            "node_modules/cross-spawn",
            entry("cross-spawn", "7.1.0"),
            "node_modules/cross-spawn: 7.1.0",
        ),
        (
            nested,
            entry("tar", "7.5.22"),
            "node_modules/@informalsystems/quint/node_modules/tar: 7.5.22",
        ),
        (
            "node_modules/unpack",
            named("tar", "7.5.22"),
            "node_modules/unpack: 7.5.22",
        ),
        ("node_modules/tar", relabeled, relabeled_fault.as_str()),
    ];
    for (path, entry, fault) in planted {
        let mut packages = locked_packages();
        packages.insert(path, members(entry));
        assert_eq!(check_floors(&packages), Err(fault.to_owned()));
    }

    let mut packages = locked_packages();
    packages.insert(nested, members(entry("tar", "10.0.0")));
    packages.insert(
        "node_modules/other/node_modules/tar",
        members(named("other", "1.0.0")),
    );
    assert_eq!(check_floors(&packages), Ok(()));
    packages.remove("node_modules/cross-spawn");
    assert_eq!(check_floors(&packages), Err("no cross-spawn".to_owned()));
}

#[test]
fn a_locked_copy_whose_name_states_another_package_is_held_by_its_archive() {
    let relabeled = |version: &str| {
        members(vec![
            ("name", text_value("other")),
            ("version", text_value(version)),
            ("resolved", text_value(&archive("tar", version))),
        ])
    };
    for path in ["node_modules/tar", "node_modules/unpack"] {
        let mut packages = locked_packages();
        packages.insert(path, relabeled("7.5.22"));
        let below = format!("{path}: 7.5.22");
        assert_eq!(check_floors(&packages), Err(below), "{path}");
        packages.insert(path, relabeled("10.0.0"));
        assert_eq!(check_floors(&packages), Ok(()), "{path}");
    }
}

#[test]
fn a_locked_version_with_a_prerelease_part_is_refused_by_package_and_version() {
    for version in [
        "8.0.2-beta.1",
        "8.0",
        "8.0.2.1",
        "8.0.+2",
        "v8.0.2",
        "",
        "8.00.2",
        "08.0.2",
    ] {
        let mut packages = locked_packages();
        let entry = vec![
            ("version", text_value(version)),
            ("resolved", text_value(&archive("tar", version))),
        ];
        packages.insert("node_modules/tar", members(entry));
        let refused = format!("node_modules/tar: tar {version} is no major.minor.patch release");
        assert_eq!(check_floors(&packages), Err(refused), "{version}");
    }
    assert_eq!(release("8.0.2"), Some([8, 0, 2]));
    assert_eq!(release("18446744073709551616.0.0"), None);
}

#[test]
fn each_override_stands_beside_the_range_the_locked_quint_declares() {
    let manifest = read_tree_json("verification/quint/package.json");
    assert_eq!(
        check_overrides(&FLAGGED, &manifest, &locked_quint()),
        Ok(())
    );
}

#[test]
fn an_override_outside_its_decision_is_refused() {
    let manifest = read_tree_json("verification/quint/package.json");
    let with_overrides = |pairs: Vec<(&str, &str)>| {
        let mut manifest = manifest.clone();
        let pairs = pairs
            .into_iter()
            .map(|(name, range)| (name, text_value(range)));
        manifest.insert("overrides", members(pairs.collect()));
        manifest
    };
    let with_tar = |range: &str| {
        let mut quint = locked_quint();
        let mut dependencies = object(get(&quint, "dependencies")).clone();
        dependencies.insert("tar", text_value(range));
        quint.insert("dependencies", Value::Object(dependencies));
        quint
    };
    let refused = |flagged: &[Flagged], manifest: &Object, quint: &Object, fault: &str| {
        let result = check_overrides(flagged, manifest, quint);
        assert_eq!(result, Err(fault.to_owned()));
    };
    let quint = locked_quint();

    let mut moved = quint.clone();
    moved.insert("version", text_value("0.34.0"));
    refused(&FLAGGED, &manifest, &moved, "Quint 0.34.0");

    let lowered = with_overrides(vec![("adm-zip", "^0.6.1"), ("tar", "^8.0.0")]);
    let fault = r#"overrides {"adm-zip": "^0.6.1", "tar": "^8.0.0"}"#;
    refused(&FLAGGED, &lowered, &quint, fault);
    refused(
        &FLAGGED,
        &manifest.without("overrides"),
        &quint,
        "overrides {}",
    );

    let fault = "Quint declares tar ^8.0.2";
    refused(&FLAGGED, &manifest, &with_tar("^8.0.2"), fault);

    let tar = |range| [FLAGGED[0], ("tar", "8.0.2", Some(range))];
    let fault = "tar: ^8.0.2 needs no override";
    refused(&tar("^8.0.2"), &manifest, &with_tar("^8.0.2"), fault);
    let admits_lower = check_overrides(&tar("^8.0.0"), &manifest, &with_tar("^8.0.0"));
    assert_eq!(admits_lower, Ok(()));

    let retired = [("tar", "8.0.2", None)];
    let bare = manifest.without("overrides");
    assert_eq!(check_overrides(&retired, &bare, &quint), Ok(()));
}

#[test]
fn installed_refuses_each_tool_tree_with_a_directory_it_cannot_list() {
    let scratch = Scratch::new("judge-quint-installed");
    let at = |name: &str| scratch.0.join(name);
    let tools = ["java", "node", "apalache", "quint"];
    let declared = tools.map(|tool| {
        fs::create_dir(at(tool)).expect("the tree is made");
        fs::write(at(tool).join("tool"), tool).expect("the tree's file is written");
        let found = install_digest(&at(tool)).expect("the tree digests");
        format!(r#""{tool}": {{"install": "{}"}}"#, found.sha256())
    });
    fs::create_dir_all(at("verification/quint")).expect("the registry's directory is made");
    let registry = format!("{{{}}}", declared.join(", "));
    fs::write(at("verification/quint/expected.json"), registry).expect("the registry is written");
    let roots = tools.map(at);
    let checked = || {
        let [java, node, apalache, quint] = &roots;
        let trees: [(&str, &Path); 4] = [
            ("java", java),
            ("node", node),
            ("apalache", apalache),
            ("quint", quint),
        ];
        installation::installed(&scratch.0, X86_64, trees).map_err(|error| error.to_string())
    };
    assert_eq!(checked(), Ok(()));
    for (tool, root) in tools.iter().zip(&roots) {
        let closed = root.join("closed");
        fs::create_dir(&closed).expect("the directory is made");
        fs::write(closed.join("added"), "unread\n").expect("the added file is written");
        fs::set_permissions(&closed, PermissionsExt::from_mode(0o311)).expect("the mode is set");
        let refused = checked();
        fs::set_permissions(&closed, PermissionsExt::from_mode(0o700)).expect("the mode is set");
        let refused = refused.expect_err("an unlisted directory");
        assert!(refused.contains("Permission denied"), "{tool}: {refused}");
        assert!(
            refused.contains(&format!("{tool}/closed")),
            "{tool}: {refused}"
        );
        fs::remove_dir_all(&closed).expect("the directory leaves");
    }
}

/// [`DECLARED`] with a JDK and a Node.js for aarch64 beside those of x86-64.
fn both() -> String {
    let java = replaced(
        DECLARED,
        r#""install": "aa"}"#,
        r#""install": "aa", "aarch64": {"install": "a6"}}"#,
    );
    replaced(
        &java,
        r#""install": "bb"}"#,
        r#""install": "bb", "aarch64": {"install": "b6"}}"#,
    )
}

/// A record passes with the two trees of one architecture, and no record passes with one tree of
/// each, whichever of them is the other architecture's.
#[test]
fn a_record_has_the_jdk_and_the_node_js_of_one_architecture() {
    let of = |java: &str, node: &str| {
        let java = replaced(
            RECORD,
            r#""sha256": "aa""#,
            &format!(r#""sha256": "{java}""#),
        );
        replaced(
            &java,
            r#""sha256": "bb""#,
            &format!(r#""sha256": "{node}""#),
        )
    };
    let node = |sum: &str| {
        format!("refused: the Node.js install tree differs from the declared sha256 {sum}")
    };
    for (java, other, ended) in [
        ("aa", "bb", Ok(())),
        ("a6", "b6", Ok(())),
        ("aa", "b6", Err(node("bb"))),
        ("a6", "bb", Err(node("b6"))),
        (
            "ab",
            "bb",
            Err(
                "refused: the JDK install tree is neither of the declared ones: sha256 aa for x86_64 and a6 for aarch64"
                    .to_owned(),
            ),
        ),
    ] {
        assert_eq!(checked(&both(), &of(java, other)), ended, "{java} {other}");
    }
    let unnamed = checked(DECLARED, &of("a6", "b6"));
    assert!(unnamed.is_err(), "a registry with no archive for aarch64");
    for (record, name) in [(of("aa", "bb"), "x86_64"), (of("a6", "b6"), "aarch64")] {
        let named = architecture(&parsed(&both()), &parsed(&record));
        assert_eq!(named.expect("an architecture"), name);
    }
}

/// An installed tree and a staged one are held to the digest of the host's architecture: the tree of
/// the other one is refused, and so is a host of a third, by its name and ahead of any tree's digest.
#[test]
fn a_tree_is_held_to_the_digest_of_the_host_s_own_architecture() {
    let scratch = Scratch::new("judge-quint-architecture");
    let at = |name: &str| scratch.0.join(name);
    let digest = |name: &str| {
        fs::create_dir(at(name)).expect("the tree is made");
        fs::write(at(name).join("tool"), name).expect("the tree's file is written");
        let found = install_digest(&at(name)).expect("the tree digests");
        found.sha256().to_owned()
    };
    let [java, node, java_arm, node_arm, apalache, quint] =
        ["java", "node", "java-arm", "node-arm", "apalache", "quint"].map(digest);
    registered(
        &scratch.0,
        &format!(
            r#"{{"java": {{"install": "{java}", "aarch64": {{"install": "{java_arm}"}}}}, "node": {{"install": "{node}", "aarch64": {{"install": "{node_arm}"}}}}, "apalache": {{"install": "{apalache}"}}, "quint": {{"install": "{quint}"}}}}"#
        ),
    );
    let held = |architecture: &str, java: &str, node: &str| {
        let [java, node, apalache, quint] = [java, node, "apalache", "quint"].map(at);
        let staged = trees(&scratch.0, architecture, &node, &quint);
        let tools: [(&str, &Path); 4] = [
            ("java", &java),
            ("node", &node),
            ("apalache", &apalache),
            ("quint", &quint),
        ];
        let installed = installation::installed(&scratch.0, architecture, tools);
        [staged, installed].map(|ended| ended.map_err(|error| error.to_string()))
    };
    assert_eq!(held("x86_64", "java", "node"), [Ok(()), Ok(())]);
    assert_eq!(held("aarch64", "java-arm", "node-arm"), [Ok(()), Ok(())]);
    for (architecture, java, node, declared) in [
        ("x86_64", "java", "node-arm", &node),
        ("aarch64", "java-arm", "node", &node_arm),
    ] {
        for ended in held(architecture, java, node) {
            let refused = ended.expect_err("the other architecture's Node.js");
            assert!(
                refused.ends_with(&format!("declared {declared}")),
                "{refused}"
            );
        }
    }
    let third = "the pinned tools are declared for x86_64 and aarch64, and this host is riscv64";
    for ended in held("riscv64", "java", "node") {
        assert_eq!(ended, Err(third.to_owned()));
    }
    let counted = std::cell::Cell::new(0);
    let ended = trees_by(&scratch.0, "riscv64", &at("node"), &at("quint"), |_| {
        counted.set(counted.get() + 1);
        Ok(node.clone())
    });
    assert_eq!(
        ended.map_err(|error| error.to_string()),
        Err(third.to_owned())
    );
    assert_eq!(counted.get(), 0, "a tree was read");
    for ended in held("riscv64", "absent", "absent") {
        assert_eq!(ended, Err(third.to_owned()), "a tree was read");
    }
}
