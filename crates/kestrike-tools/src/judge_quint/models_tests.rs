use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::Duration;

use sha1::Sha1;

use super::models::digests_by;
use super::{Listing, MODELS, WRITER, judge_files, model_digests, model_files};
use crate::environ::Environ;
use crate::genmc::refusal::Error;
use crate::git::{caller_environ, git_spawned};
use crate::json::{self, Object, Value};
use crate::kani::{COMPILED, MANIFESTS};
use crate::paths::tests::Scratch;
use crate::process::{self, Interrupt};
use crate::python::hexdigest;
use crate::red_green::tree::blob_id;
use crate::text::Text;

const RECORDED: &str = include_str!("models_recorded.json");
/// The bound on each Git start of a case: `git init` and `git add` of a few files.
const GIT_LIMIT: Duration = Duration::from_secs(30);

static DOCUMENT: LazyLock<Object> = LazyLock::new(|| match json::parse_unique(RECORDED) {
    Ok(Value::Object(document)) => document,
    other => panic!("the recorded document is no JSON object: {other:?}"),
});

fn get<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the member {key} stands"))
}

fn text(value: &Value) -> &Text {
    match value {
        Value::String(text) => text,
        other => panic!("{other:?} is no text"),
    }
}

fn string(value: &Value) -> &str {
    text(value).to_str().expect("the text holds no surrogate")
}

fn object(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is no object"),
    }
}

fn array(value: &Value) -> &[Value] {
    match value {
        Value::Array(items) => items,
        other => panic!("{other:?} is no array"),
    }
}

fn integer(value: &Value) -> String {
    match value {
        Value::Integer(integer) => integer.to_string(),
        other => panic!("{other:?} is no integer"),
    }
}

fn rows() -> impl Iterator<Item = &'static Object> {
    array(get(&DOCUMENT, "rows")).iter().map(object)
}

fn row(name: &str) -> &'static Object {
    rows()
        .find(|row| string(get(row, "name")) == name)
        .unwrap_or_else(|| panic!("the row {name} stands"))
}

fn os(value: &Value) -> OsString {
    text(value).to_os().expect("a path the recorder made")
}

/// `plain` requires nonempty, NUL-free relative path components and rejects `.`, `..`, and paths at
/// or below any entry in `links`.
fn plain(name: &OsStr, links: &[OsString]) {
    assert!(
        name.as_bytes()
            .split(|&byte| byte == b'/')
            .all(|part| !matches!(part, b"" | b"." | b"..") && !part.contains(&0)),
        "{name:?} is no relative path of plain names"
    );
    assert!(
        links.iter().all(|link| !Path::new(name).starts_with(link)),
        "{name:?} stands at or below a link"
    );
}

/// `within` holds where the relative `target` of a link at the plain path `below`, read name by name
/// from the link's directory with each `..` taking one name off, stays at or below the directory
/// that `below` is relative to.
fn within(below: &Path, target: &Path) -> bool {
    let mut depth = below
        .parent()
        .map_or(0, |parent| parent.components().count());
    for part in target.components() {
        match part {
            std::path::Component::Normal(_) => depth += 1,
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => match depth.checked_sub(1) {
                Some(less) => depth = less,
                None => return false,
            },
            std::path::Component::RootDir | std::path::Component::Prefix(_) => return false,
        }
    }
    true
}

/// `build` makes each entry of `tree` below `top` and returns the names of the links it made.
fn build(top: &Path, tree: &Value) -> Vec<OsString> {
    let mut links = Vec::new();
    for entry in array(tree) {
        let [name, kind, mode, data] = array(entry) else {
            panic!("{entry:?} has four members");
        };
        let name = os(name);
        plain(&name, &links);
        let path = top.join(&name);
        match string(kind) {
            "dir" => DirBuilder::new()
                .mode(0o700)
                .create(&path)
                .expect("the directory is made"),
            "file" => {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .mode(0o600)
                    .open(&path)
                    .expect("the file is made");
                file.write_all(text(data).as_bytes())
                    .expect("the file is written");
            }
            "link" => {
                assert!(mode == &Value::Null, "{name:?} is a link with a mode");
                let target = os(data);
                assert!(
                    within(Path::new(&name), Path::new(&target)),
                    "{name:?} links to {target:?} outside the top"
                );
                symlink(&target, &path).expect("the link is made");
                links.push(name);
            }
            other => panic!("the kind {other}"),
        }
        if let Value::Integer(mode) = mode {
            let mode: u32 = mode.to_string().parse().expect("a mode");
            fs::set_permissions(&path, Permissions::from_mode(mode)).expect("the mode is set");
        }
    }
    links
}

/// `git` runs `git -C <top> <args>` in `environ` under [`GIT_LIMIT`] and holds it to exit 0; the
/// capture kills and reaps a Git that runs past the bound.
fn git(top: &Path, environ: &Environ, args: &[&OsStr]) {
    let child = git_spawned(environ, |git| {
        git.arg("-C")
            .arg(top)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .expect("git starts");
    let output = process::captured_within(child, GIT_LIMIT, &Interrupt::new())
        .expect("no signal is recorded")
        .expect("the capture ends")
        .expect("git ends within the bound");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

struct Built {
    top: PathBuf,
    environ: Environ,
    closed: Vec<PathBuf>,
    _scratch: Scratch,
}

impl Drop for Built {
    fn drop(&mut self) {
        for path in &self.closed {
            let _ = fs::set_permissions(path, Permissions::from_mode(0o700));
        }
    }
}

fn listed(row: &Object, key: &str) -> Vec<OsString> {
    array(get(row, key)).iter().map(os).collect()
}

fn built(row: &Object) -> Built {
    let scratch = Scratch::new("models");
    let top = scratch.0.join("top");
    DirBuilder::new()
        .mode(0o700)
        .create(&top)
        .expect("the top is made");
    let links = build(&top, get(row, "tree"));
    let mut environ: Environ = vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("GIT_CEILING_DIRECTORIES".into(), scratch.0.clone().into()),
    ];
    let state = string(get(row, "git"));
    if state != "no repository" {
        git(&top, &environ, &[OsStr::new("init"), OsStr::new("-q")]);
        let tracked = listed(row, "tracked");
        if !tracked.is_empty() {
            let mut args = vec![OsStr::new("add"), OsStr::new("--")];
            args.extend(tracked.iter().map(OsString::as_os_str));
            git(&top, &environ, &args);
        }
    }
    for path in listed(row, "deleted") {
        plain(&path, &links);
        fs::remove_file(top.join(path)).expect("the tracked file is removed");
    }
    let closed: Vec<PathBuf> = listed(row, "closed")
        .into_iter()
        .map(|path| {
            plain(&path, &links);
            let path = top.join(path);
            let kind = fs::symlink_metadata(&path).expect("the closed entry stands");
            assert!(!kind.file_type().is_symlink(), "{path:?} is a link");
            path
        })
        .collect();
    for path in &closed {
        fs::set_permissions(path, Permissions::from_mode(0o000)).expect("the entry is closed");
    }
    if state == "absent" {
        let empty = top.join("nogit");
        DirBuilder::new()
            .mode(0o700)
            .create(&empty)
            .expect("the directory is made");
        environ[0].1 = empty.into();
    }
    Built {
        top,
        environ,
        closed,
        _scratch: scratch,
    }
}

#[derive(Debug, PartialEq)]
enum Ended {
    Listed(Vec<Text>),
    Digested(Vec<(Text, Text)>),
    Refused(u8, String),
    Os(Option<i32>),
    Other(String),
}

fn ended(error: &Error, top: &Path) -> Ended {
    match error {
        Error::Refusal(refusal) => Ended::Refused(
            refusal.code().exit(),
            refusal
                .reason()
                .replace(top.to_str().expect("a UTF-8 scratch path"), "<top>"),
        ),
        Error::Os(error) => Ended::Os(error.raw_os_error()),
        other => Ended::Other(format!("{other:?}")),
    }
}

/// `held` checks `actual` against `expected`. Where `lead` is `Some(prefix)`, the recorded and the
/// actual refusal words must both start with `prefix`; where it is `None`, they must match exactly.
fn held(expected: &Value, actual: &Ended, lead: Option<&str>, name: &str) {
    let expected = object(expected);
    if let Some(value) = expected.get("value") {
        let wanted = match value {
            Value::Array(items) => {
                Ended::Listed(items.iter().map(|item| text(item).clone()).collect())
            }
            Value::Object(map) => Ended::Digested(
                map.iter()
                    .map(|(key, digest)| (key.clone(), text(digest).clone()))
                    .collect(),
            ),
            other => panic!("{name}: the value {other:?}"),
        };
        assert_eq!(*actual, wanted, "{name}");
    } else if let Some(errno) = expected.get("errno") {
        let errno: i32 = integer(errno).parse().expect("an errno");
        assert_eq!(*actual, Ended::Os(Some(errno)), "{name}");
    } else {
        assert_eq!(string(get(expected, "raises")), "Refusal", "{name}");
        let Ended::Refused(code, words) = actual else {
            panic!("{name}: {actual:?} is no refusal");
        };
        assert_eq!(code.to_string(), integer(get(expected, "code")), "{name}");
        let recorded = string(get(expected, "words"));
        match lead {
            Some(lead) => {
                assert!(recorded.starts_with(lead), "{name}: {recorded}");
                assert!(words.starts_with(lead), "{name}: {words}");
            }
            None => assert_eq!(words, recorded, "{name}"),
        }
    }
}

fn digested(listing: &Listing, top: &Path) -> Ended {
    match listing.digests() {
        Ok(map) => Ended::Digested(
            map.iter()
                .map(|(key, digest)| (key.clone(), text(digest).clone()))
                .collect(),
        ),
        Err(error) => ended(&error, top),
    }
}

/// `replay` builds the row's tree and checks `model_files` against `files` and `model_digests`
/// against `digests`. When present, `rust_files` overrides `files` and `rust` overrides `digests`
/// independently.
fn replay(row: &Object) {
    let name = string(get(row, "name"));
    if !array(get(row, "closed")).is_empty() && crate::ownership::real_uid() == 0 {
        eprintln!("{name}: skipped, since root reads a closed entry");
        return;
    }
    let built = built(row);
    let top = built.top.as_path();
    let lead = row.get("lead").map(string);
    let files = model_files(top, &built.environ);
    let listing = match &files {
        Ok(files) => Ended::Listed(
            files
                .iter()
                .map(|path| Text::from_os(path.as_os_str()))
                .collect(),
        ),
        Err(error) => ended(error, top),
    };
    let expected = row.get("rust_files").unwrap_or_else(|| get(row, "files"));
    held(expected, &listing, lead, name);
    let digests = match &files {
        Ok(files) => digested(&model_digests(top, files), top),
        Err(error) => ended(error, top),
    };
    let expected = row.get("rust").unwrap_or_else(|| get(row, "digests"));
    held(expected, &digests, lead, name);
}

fn replayed(names: &[&str]) {
    for name in names {
        replay(row(name));
    }
}

const SUFFIX: [&str; 5] = [
    "a quint directory with b.py, a.qnt, A.qnt, a hidden .c.py and names that end otherwise",
    "a directory named x.py under quint",
    "a model in a directory below quint",
    "a dangling link d.py under quint",
    "a link under quint to a file beside it",
];
const QUINT_ORDER: [&str; 3] = [
    "a checkout's layout: models, scripts and the two crates' tracked files",
    "a quint directory with b.py, a.qnt, A.qnt, a hidden .c.py and names that end otherwise",
    "names outside ASCII under quint",
];
const UNLISTED: [&str; 5] = [
    "an absent quint",
    "a quint that is a file",
    "a quint that is a dangling link",
    "a quint that may not be listed",
    "a quint that is a link to a directory",
];
const TRACKED_ORDER: [&str; 5] = [
    "tracked files a/b, a-b/c, a.b and a ahead of each other by components",
    "an untracked file beside tracked ones",
    "a tracked file outside the two crates",
    "the two crate manifests untracked, with no tracked file",
    "a tracked file with a space and a line feed in its name",
];
const REFUSED_LISTINGS: [&str; 3] = [
    "a Git that cannot start",
    "a top that is no repository, so Git exits other than 0",
    "a tracked name that is no UTF-8",
];
const FAILED_READS: [&str; 9] = [
    "a tracked file deleted from the worktree",
    "an absent workspace manifest",
    "a model that may not be read",
    "a tracked file that may not be read",
    "a directory named x.py under quint",
    "a dangling link d.py under quint",
    "a link under quint to a file beside it",
    "a tracked link to a file",
    "a quint that is a link to a directory",
];
/// `DIFFERING` names the rows whose `differs` member gives how their results differ from the
/// script's.
const DIFFERING: [&str; 13] = [
    "the two crate manifests untracked, with no tracked file",
    "a directory named x.py under quint",
    "a quint that is a link to a directory",
    "a dangling link d.py under quint",
    "a link under quint to a file beside it",
    "a model that may not be read",
    "a tracked file deleted from the worktree",
    "an absent workspace manifest",
    "a Git that cannot start",
    "a top that is no repository, so Git exits other than 0",
    "a tracked name that is no UTF-8",
    "a tracked link to a file",
    "a tracked file that may not be read",
];

#[test]
fn the_suffix_rule_lists_each_qnt_and_py_entry_directly_under_quint_of_any_kind() {
    replayed(&SUFFIX);
}

#[test]
fn the_quint_files_sort_by_name_ahead_of_the_manifests() {
    replayed(&QUINT_ORDER);
}

#[test]
fn a_quint_that_lists_as_no_directory_gives_no_entry() {
    replayed(&UNLISTED);
}

#[test]
fn the_manifests_stand_first_then_the_tracked_files_sorted_by_components() {
    replayed(&TRACKED_ORDER);
}

#[test]
fn a_listing_git_refuses_is_a_tool_failure_under_the_listings_lead() {
    replayed(&REFUSED_LISTINGS);
}

#[test]
fn a_failed_read_ends_the_digests_with_the_error_of_read_below() {
    replayed(&FAILED_READS);
}

#[test]
fn every_row_is_replayed_and_the_marked_rows_are_the_stated_differences() {
    let mut named: Vec<&str> = [
        &SUFFIX[..],
        &QUINT_ORDER,
        &UNLISTED,
        &TRACKED_ORDER,
        &REFUSED_LISTINGS,
        &FAILED_READS,
    ]
    .concat();
    named.push(DOUBLED);
    named.sort_unstable();
    named.dedup();
    let mut all: Vec<&str> = rows().map(|row| string(get(row, "name"))).collect();
    all.sort_unstable();
    assert_eq!(named, all);
    let mut marked: Vec<&str> = rows()
        .filter(|row| row.get("differs").is_some())
        .map(|row| string(get(row, "name")))
        .collect();
    marked.sort_unstable();
    let mut differing = DIFFERING.to_vec();
    differing.sort_unstable();
    assert_eq!(marked, differing);
}

const DOUBLED: &str = "a checkout's layout: models, scripts and the two crates' tracked files";

/// Each digest is the SHA-256 of the file's bytes.
#[test]
fn a_doubled_path_has_one_entry_whose_digest_is_of_its_bytes() {
    replay(row(DOUBLED));
    let built = built(row(DOUBLED));
    let files = model_files(&built.top, &built.environ).expect("the tree lists");
    for manifest in &MANIFESTS[1..] {
        let count = files
            .iter()
            .filter(|path| path == &Path::new(manifest))
            .count();
        assert_eq!(count, 2, "{manifest}");
    }
    let listing = model_digests(&built.top, &files);
    let mut distinct = files.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(listing.entries().count(), distinct.len());
    for (name, digest) in listing.entries() {
        let bytes =
            fs::read(built.top.join(name.to_os().expect("a listed path"))).expect("the file reads");
        assert_eq!(
            digest.expect("the read succeeds"),
            hexdigest(&bytes),
            "{name}"
        );
    }
}

fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn born_models() -> Vec<String> {
    let list = include_str!("../../tests/quint_starts/born_in_rust.json");
    let list = json::parse_unique(list).expect("the list is JSON");
    let families = array(get(object(&list), "families")).iter();
    let models = families.flat_map(|family| array(get(object(family), "models")));
    models.map(|model| string(model).to_owned()).collect()
}

/// `tracked` returns what `git ls-files -z` lists for `roots` of the checkout, sorted.
fn tracked(roots: &[&str]) -> Vec<PathBuf> {
    let child = git_spawned(&caller_environ(), |git| {
        git.arg("-C")
            .arg(checkout())
            .args(["ls-files", "-z", "--"])
            .args(roots)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        Ok(())
    })
    .expect("git starts");
    let output = process::captured_within(child, GIT_LIMIT, &Interrupt::new())
        .expect("no signal is recorded")
        .expect("the capture ends")
        .expect("git ends within the bound");
    assert!(output.status.success());
    let mut names: Vec<PathBuf> = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(|name| PathBuf::from(OsStr::from_bytes(name)))
        .collect();
    names.sort();
    names
}

#[test]
fn the_checkout_lists_every_model_under_quint_the_manifests_and_the_tracked_files() {
    let top = checkout();
    let files = model_files(&top, &caller_environ()).expect("the checkout lists");
    let mut quint: Vec<PathBuf> = fs::read_dir(top.join(MODELS))
        .expect("quint lists")
        .map(|entry| entry.expect("quint lists").file_name())
        .filter(|name| {
            let name = name.as_bytes();
            name.ends_with(b".qnt") || name.ends_with(b".py")
        })
        .map(|name| Path::new(MODELS).join(name))
        .collect();
    quint.sort_by_cached_key(|path| Text::from_os(path.as_os_str()));
    let born = born_models();
    assert_eq!(quint.len(), 47 + born.len());
    for model in &born {
        assert!(quint.contains(&Path::new(MODELS).join(model)), "{model}");
    }
    assert!(
        quint
            .iter()
            .all(|path| path.extension() == Some(OsStr::new("qnt")))
    );
    assert!(quint.iter().any(|path| path.ends_with("detect.qnt")));
    let mut wanted = quint;
    wanted.extend(MANIFESTS.iter().map(PathBuf::from));
    let roots: Vec<&str> = COMPILED.iter().chain(&WRITER).copied().collect();
    wanted.extend(tracked(&roots));
    assert_eq!(files, wanted);
    for bound in [
        "crates/kestrike-tools/Cargo.toml",
        "crates/kept-threads/Cargo.toml",
        "crates/unit-test-attribute/src/lib.rs",
        "scripts/tool.sh",
        "Cargo.lock",
        ".cargo/config.toml",
        ".github/workflows/agent-checks.yml",
    ] {
        assert!(files.contains(&PathBuf::from(bound)), "{bound}");
    }
    for fixture in ["incident.itf.json", "conflict_ab.itf.json"] {
        let path = Path::new("crates/kestrike/src/failover/detect_route_fixtures").join(fixture);
        assert!(files.contains(&path), "{}", path.display());
    }
    let digests = model_digests(&top, &files)
        .digests()
        .expect("each listed file reads");
    let mut distinct = files.clone();
    distinct.sort();
    distinct.dedup();
    assert_eq!(digests.len(), distinct.len());
}

/// The listing keeps each failed read's error beside the digests of the reads that succeed, and
/// `digests` returns the first failure in the listing's order.
#[test]
fn the_listing_keeps_each_failed_read_and_digests_returns_the_first() {
    let scratch = Scratch::new("models");
    let top = scratch.0.as_path();
    build(
        top,
        &json::parse(
            r#"[["a", "file", 420, "a\n"], ["d", "dir", 493, null], ["z", "file", 420, "z\n"]]"#,
        )
        .expect("a tree"),
    );
    let files: Vec<PathBuf> = ["a", "missing", "d", "z", "a"].map(PathBuf::from).to_vec();
    let listing = model_digests(top, &files);
    let entries: Vec<(String, Ended)> = listing
        .entries()
        .map(|(name, read)| {
            let read = match read {
                Ok(digest) => Ended::Listed(vec![Text::from(digest)]),
                Err(error) => ended(error, top),
            };
            (name.to_string(), read)
        })
        .collect();
    let digest = |bytes: &[u8]| Ended::Listed(vec![Text::from(hexdigest(bytes).as_str())]);
    assert_eq!(
        entries,
        [
            ("a".to_owned(), digest(b"a\n")),
            ("missing".to_owned(), Ended::Os(Some(libc::ENOENT))),
            (
                "d".to_owned(),
                Ended::Refused(2, "d is no regular file".to_owned())
            ),
            ("z".to_owned(), digest(b"z\n")),
        ]
    );
    assert_eq!(digested(&listing, top), Ended::Os(Some(libc::ENOENT)));
    assert_eq!(digested(&listing, top), Ended::Os(Some(libc::ENOENT)));
    let read = model_digests(top, &files[3..]);
    assert_eq!(
        digested(&read, top),
        Ended::Digested(vec![
            (Text::from("z"), Text::from(hexdigest(b"z\n").as_str())),
            (Text::from("a"), Text::from(hexdigest(b"a\n").as_str())),
        ])
    );
}

#[test]
fn the_recorded_blobs_of_the_script_and_its_loaded_judges_are_the_blobs_in_the_tree() {
    let blobs = object(get(object(get(&DOCUMENT, "recorded")), "blobs"));
    let named: Vec<&str> = blobs
        .iter()
        .map(|(path, _)| path.to_str().expect("a UTF-8 path"))
        .collect();
    assert_eq!(
        named,
        [
            "scripts/judge-quint.py",
            "scripts/judge-verus.py",
            "scripts/judge-rc11.py"
        ]
    );
    for path in named {
        let script = match fs::read(checkout().join(path)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => panic!("{path}: {error}"),
        };
        assert_eq!(string(get(blobs, path)), blob_id::<Sha1>(&script), "{path}");
    }
}

const SOURCE: &str = "crates/kestrike/lib.rs";

/// Tracking [`SOURCE`] satisfies `compiled_sources`' requirement that `git ls-files` list a file
/// of a compiled package.
fn composed(entries: &str) -> Object {
    match json::parse(&format!(
        r#"{{"name": "composed", "tree": [["crates", "dir", null, null], ["crates/kestrike", "dir", null, null], ["{SOURCE}", "file", null, "\n"], {entries}], "git": "repository", "tracked": ["{SOURCE}"], "deleted": [], "closed": []}}"#
    )) {
        Ok(Value::Object(row)) => row,
        other => panic!("{other:?} is no row"),
    }
}

/// The standalone byte `0x80` decodes to U+DC80, which sorts after `é` (U+00E9), where its byte
/// sorts ahead of the bytes `0xC3 0xA9` that spell `é`.
#[test]
fn the_quint_names_sort_by_code_point_with_each_undecodable_byte_as_its_surrogate() {
    let built = built(&composed(r#"["quint", "dir", null, null]"#));
    let quint = built.top.join(MODELS);
    for name in [&b"\x80.qnt"[..], "\u{e9}.qnt".as_bytes(), b"a.py"] {
        fs::write(quint.join(OsStr::from_bytes(name)), b"m\n").expect("the model is written");
    }
    let files = model_files(&built.top, &built.environ).expect("the tree lists");
    let quint: Vec<&[u8]> = files[..3]
        .iter()
        .map(|path| path.as_os_str().as_bytes())
        .collect();
    assert_eq!(
        quint,
        [
            &b"quint/a.py"[..],
            "quint/\u{e9}.qnt".as_bytes(),
            b"quint/\x80.qnt"
        ]
    );
    let listing = model_digests(&built.top, &files);
    let names: Vec<&Text> = listing.entries().take(3).map(|(name, _)| name).collect();
    let wanted: Vec<Text> = files[..3]
        .iter()
        .map(|path| Text::from_os(path.as_os_str()))
        .collect();
    assert_eq!(names, wanted.iter().collect::<Vec<_>>());
}

/// A `quint` that is a link to itself fails its lookup with `ELOOP`, which lists no model; the
/// control, a `quint` directory holding one model, lists it.
#[test]
fn a_quint_that_is_a_link_loop_lists_no_model() {
    let looped = built(&composed(r#"["quint", "link", null, "quint"]"#));
    let files = model_files(&looped.top, &looped.environ).expect("the tree lists");
    let compiled: Vec<PathBuf> = MANIFESTS
        .iter()
        .chain(&[SOURCE])
        .map(PathBuf::from)
        .collect();
    assert_eq!(files, compiled);
    let held = built(&composed(
        r#"["quint", "dir", null, null], ["quint/a.qnt", "file", null, "m\n"]"#,
    ));
    let files = model_files(&held.top, &held.environ).expect("the tree lists");
    assert_eq!(files[0], Path::new("quint/a.qnt"));
}

/// The reader returns success on a retry, so a second read of `missing` would replace its initial
/// `ENOENT`.
#[test]
fn each_distinct_path_is_read_once_in_the_order_of_its_first_place() {
    let files: Vec<PathBuf> = ["a", "missing", "a", "missing", "z"]
        .map(PathBuf::from)
        .to_vec();
    let mut asked: Vec<PathBuf> = Vec::new();
    let listing = digests_by(&files, &mut |path| {
        let again = asked.iter().any(|seen| seen == path);
        asked.push(path.to_path_buf());
        match (path.to_str(), again) {
            (_, true) => Ok("read again".to_owned()),
            (Some("missing"), false) => {
                Err(Error::Os(std::io::Error::from_raw_os_error(libc::ENOENT)))
            }
            (_, false) => Ok(format!("first read of {}", path.display())),
        }
    });
    assert_eq!(asked, ["a", "missing", "z"].map(PathBuf::from));
    let entries: Vec<(String, Result<String, Option<i32>>)> = listing
        .entries()
        .map(|(name, read)| {
            let read = read.map(str::to_owned).map_err(|error| match error {
                Error::Os(error) => error.raw_os_error(),
                other => panic!("{other:?}"),
            });
            (name.to_string(), read)
        })
        .collect();
    assert_eq!(
        entries,
        [
            ("a".to_owned(), Ok("first read of a".to_owned())),
            ("missing".to_owned(), Err(Some(libc::ENOENT))),
            ("z".to_owned(), Ok("first read of z".to_owned())),
        ]
    );
}

/// `holds` answers for a name whose read gave a digest and for one whose read failed, and for no
/// other name; the listing of the checkout holds each source of the judge, so the receipt takes
/// each from the listing's one read and its own loop over those sources reads none of them.
#[test]
fn the_listing_holds_each_name_it_read_and_each_source_of_the_judge_on_the_checkout() {
    let files = [PathBuf::from("a"), PathBuf::from("missing")];
    let listing = digests_by(&files, &mut |path| match path.to_str() {
        Some("missing") => Err(Error::Os(std::io::Error::from_raw_os_error(libc::ENOENT))),
        _ => Ok("read".to_owned()),
    });
    let held: Vec<bool> = ["a", "missing", "z", "a/b", ""]
        .iter()
        .map(|name| listing.holds(&Text::from(*name)))
        .collect();
    assert_eq!(held, [true, true, false, false, false]);
    let top = checkout();
    let files = model_files(&top, &caller_environ()).expect("the checkout lists");
    let listing = digests_by(&files, &mut |_| Ok(String::new()));
    let sources = judge_files();
    assert!(sources.len() > 1);
    for path in sources {
        let name = Text::from_os(path.as_os_str());
        assert!(listing.holds(&name), "{name}");
    }
}

/// A failed reservation carries a kind and no system error code; `digests` gives it back with
/// that kind and its words.
#[test]
fn a_failed_reservation_is_rebuilt_with_its_kind_and_words() {
    let listing = digests_by(&[PathBuf::from("a")], &mut |_| {
        Err(Error::Os(std::io::Error::new(
            std::io::ErrorKind::OutOfMemory,
            "the buffer cannot be reserved",
        )))
    });
    for _ in 0..2 {
        match listing.digests() {
            Err(Error::Os(error)) => {
                assert_eq!(error.kind(), std::io::ErrorKind::OutOfMemory);
                assert_eq!(error.raw_os_error(), None);
                assert_eq!(error.to_string(), "the buffer cannot be reserved");
            }
            other => panic!("{other:?} is no rebuilt reservation"),
        }
    }
}

#[test]
#[should_panic(expected = "stands at or below a link")]
fn a_fixture_entry_below_a_link_is_refused_before_it_is_made() {
    let scratch = Scratch::new("models");
    build(
        &scratch.0,
        &json::parse(r#"[["out", "link", null, "elsewhere"], ["out/x", "file", null, "x"]]"#)
            .expect("a tree"),
    );
}

#[test]
#[should_panic(expected = "outside the top")]
fn a_fixture_link_out_of_the_top_is_refused_before_it_is_made() {
    let scratch = Scratch::new("models");
    build(
        &scratch.0,
        &json::parse(r#"[["a/out", "link", null, "../../x"]]"#).expect("a tree"),
    );
}

#[test]
#[should_panic(expected = "is no relative path of plain names")]
fn a_fixture_entry_that_climbs_out_is_refused_before_it_is_made() {
    let scratch = Scratch::new("models");
    build(
        &scratch.0,
        &json::parse(r#"[["../x", "file", null, "x"]]"#).expect("a tree"),
    );
}
