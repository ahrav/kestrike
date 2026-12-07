//! The cases hold [`install_digest`] to the rows of `install_digest_recorded.json`, which records the
//! loaded script's digest or raised error for each tree, and [`Row`] reads the rows of all five functions
//! for the cases of `crate::rust_text` as well. Each row's tree stands under a scratch directory of its
//! own.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use sha1::Sha1;

use super::{BLOCK, DigestError, HASHERS, hashed, hashed_file, install_digest};
use crate::genmc::case::tests::{in_time, socket_at};
use crate::genmc::sources::WALK_DEPTH;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::text::Text;

const RECORDED: &str = include_str!("install_digest_recorded.json");

const FUNCTIONS: [(&str, usize); 5] = [
    ("install_digest", 39),
    ("code_text", 42),
    ("masked_literals", 14),
    ("utf8_text", 18),
    ("source_text", 18),
];

/// The rows that carry the function's own value as `rust`, each a stated difference.
const OWN_VALUES: [(&str, &str); 4] = [
    (
        "install_digest",
        "a link whose target holds a component too long to look up",
    ),
    ("install_digest", "a socket that may not be read"),
    (
        "code_text",
        "a letter assigned after Unicode 13.0 ahead of r\"\\\" and a closed comment",
    ),
    (
        "masked_literals",
        "a letter assigned after Unicode 13.0 directly ahead of r\"",
    ),
];

fn head() -> Object {
    match json::parse_unique(
        RECORDED
            .lines()
            .next()
            .expect("the document opens with its head"),
    ) {
        Ok(Value::Object(mut line)) => match line.remove("recorded") {
            Some(Value::Object(head)) => head,
            other => panic!("the head line holds the recording: {other:?}"),
        },
        other => panic!("the head line is one JSON object: {other:?}"),
    }
}

/// The rows behind the document's head line, each a JSON object of one line.
static ROWS: LazyLock<Vec<Object>> = LazyLock::new(|| {
    RECORDED
        .lines()
        .skip(1)
        .map(|line| match json::parse_unique(line) {
            Ok(Value::Object(row)) => row,
            other => panic!("a row is one JSON object: {other:?}"),
        })
        .collect()
});

/// What a row records the script to end in, or what the function gives where the row carries `rust`.
#[derive(Debug)]
pub(crate) enum Recorded {
    Text(String),
    Digest {
        sha256: String,
        files: usize,
    },
    Raises {
        class: String,
        errno: Option<i32>,
        words: String,
    },
    Waits,
}

pub(crate) struct Row(&'static Object);

fn text(value: &Value) -> &str {
    match value {
        Value::String(text) => text.to_str().expect("the field is UTF-8"),
        other => panic!("{other:?} is a string"),
    }
}

fn number(value: &Value) -> i64 {
    match value {
        Value::Integer(integer) => integer.to_string().parse().expect("the integer fits"),
        other => panic!("{other:?} is an integer"),
    }
}

fn recorded(value: &Value) -> Recorded {
    let Value::Object(result) = value else {
        panic!("{value:?} is a result object");
    };
    if let Some(value) = result.get("value") {
        return match value {
            Value::Object(digest) => Recorded::Digest {
                sha256: text(digest.get("sha256").expect("a digest's sha256")).to_owned(),
                files: usize::try_from(number(digest.get("files").expect("a digest's files")))
                    .expect("a count is no negative"),
            },
            other => Recorded::Text(text(other).to_owned()),
        };
    }
    if result.get("waits").is_some() {
        return Recorded::Waits;
    }
    Recorded::Raises {
        class: text(result.get("raises").expect("a raised class")).to_owned(),
        errno: result
            .get("errno")
            .map(|errno| i32::try_from(number(errno)).expect("an errno fits")),
        words: text(result.get("words").expect("a raised error's words")).to_owned(),
    }
}

/// The rows recorded for `function`, in the document's order.
pub(crate) fn rows(function: &str) -> Vec<Row> {
    ROWS.iter()
        .filter(|row| row.get("function").map(text) == Some(function))
        .map(Row)
        .collect()
}

/// The bytes a row gives as a text of code points below 256, one byte each, or as `{"repeat": text,
/// "times": count}`.
fn bytes(value: &Value) -> Vec<u8> {
    let latin = |text: &Text| -> Vec<u8> {
        text.code_points()
            .map(|code| u8::try_from(code).expect("a byte is a code point below 256"))
            .collect()
    };
    match value {
        Value::String(data) => latin(data),
        Value::Object(repeat) => {
            let Some(Value::String(unit)) = repeat.get("repeat") else {
                panic!("{repeat:?} repeats a text");
            };
            let times = usize::try_from(number(repeat.get("times").expect("a count")))
                .expect("a count is no negative");
            latin(unit).repeat(times)
        }
        other => panic!("{other:?} gives bytes"),
    }
}

fn os_path(value: &Value) -> PathBuf {
    match value {
        Value::String(name) => PathBuf::from(name.to_os().expect("a name maps to bytes")),
        other => panic!("{other:?} is a name"),
    }
}

fn mkfifo(path: &Path) {
    let made = Command::new("/usr/bin/mkfifo")
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("mkfifo starts");
    assert!(made.success(), "mkfifo makes {}", path.display());
}

/// A row's tree under a scratch directory of mode 0700. On drop, `Tree` tries mode 0700 on each
/// directory a case built ahead of the scratch directory's removal, so the removal can enter it.
pub(crate) struct Tree {
    scratch: Scratch,
    directories: Vec<PathBuf>,
}

impl Tree {
    pub(crate) fn root(&self) -> &Path {
        &self.scratch.0
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        for directory in &self.directories {
            let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o700));
        }
    }
}

impl Row {
    pub(crate) fn name(&self) -> &'static str {
        text(self.0.get("name").expect("a row's name"))
    }

    pub(crate) fn text(&self, key: &str) -> &str {
        text(
            self.0
                .get(key)
                .unwrap_or_else(|| panic!("{} holds {key}", self.name())),
        )
    }

    /// The row's field `key` as a path, a byte outside UTF-8 written as its surrogate.
    pub(crate) fn path(&self, key: &str) -> PathBuf {
        os_path(
            self.0
                .get(key)
                .unwrap_or_else(|| panic!("{} holds {key}", self.name())),
        )
    }

    pub(crate) fn script(&self) -> Recorded {
        recorded(self.0.get("result").expect("a row's result"))
    }

    /// `expected` returns the row's `rust` value for a row of [`OWN_VALUES`], otherwise the script's.
    pub(crate) fn expected(&self) -> Recorded {
        recorded(
            self.0
                .get("rust")
                .or(self.0.get("result"))
                .expect("a row's result"),
        )
    }

    pub(crate) fn differs(&self) -> Option<&str> {
        self.0.get("differs").map(text)
    }

    /// Whether an entry of the tree sets a mode that leaves its owner unable to read it, or to list
    /// and search it where it is a directory: such a row ends otherwise under the root user.
    pub(crate) fn needs_permissions(&self) -> bool {
        self.entries()
            .iter()
            .any(|(_, kind, mode, _)| match (kind.as_str(), mode) {
                ("dir", Some(mode)) => mode & 0o500 != 0o500,
                ("file", Some(mode)) => mode & 0o400 == 0,
                _ => false,
            })
    }

    pub(crate) fn skipped_as_root(&self) -> bool {
        crate::ownership::real_uid() == 0 && self.needs_permissions()
    }

    fn entries(&self) -> Vec<(PathBuf, String, Option<u32>, Option<&Value>)> {
        let Some(Value::Array(tree)) = self.0.get("tree") else {
            panic!("{} holds a tree", self.name());
        };
        tree.iter()
            .map(|entry| {
                let Value::Array(fields) = entry else {
                    panic!("{entry:?} is an entry");
                };
                assert_eq!(
                    fields.len(),
                    4,
                    "{entry:?} holds a name, a kind, a mode and data"
                );
                let mode = match &fields[2] {
                    Value::Null => None,
                    mode => Some(u32::try_from(number(mode)).expect("a mode fits")),
                };
                let data = (!matches!(fields[3], Value::Null)).then_some(&fields[3]);
                (os_path(&fields[0]), text(&fields[1]).to_owned(), mode, data)
            })
            .collect()
    }

    pub(crate) fn build(&self) -> Tree {
        let mut tree = Tree {
            scratch: Scratch::new("install-digest"),
            directories: Vec::new(),
        };
        let mut modes = Vec::new();
        for (name, kind, mode, data) in self.entries() {
            let path = tree.root().join(name);
            match kind.as_str() {
                "dir" => {
                    let mode = mode.expect("a directory's mode");
                    DirBuilder::new()
                        .mode(0o700)
                        .create(&path)
                        .expect("the directory is made");
                    tree.directories.push(path.clone());
                    modes.push((path, mode));
                }
                "file" => {
                    let (mode, data) =
                        (mode.expect("a file's mode"), data.expect("a file's bytes"));
                    let mut file = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&path)
                        .expect("the file is made");
                    file.write_all(&bytes(data)).expect("the file is written");
                    modes.push((path, mode));
                }
                "link" => symlink(os_path(data.expect("a link's target")), &path)
                    .expect("the link is made"),
                "socket" => {
                    socket_at(&path);
                    if let Some(mode) = mode {
                        modes.push((path, mode));
                    }
                }
                "fifo" => {
                    let mode = mode.expect("a FIFO's mode");
                    mkfifo(&path);
                    modes.push((path, mode));
                }
                other => panic!("{other} is a kind of entry"),
            }
        }
        for (path, mode) in modes.into_iter().rev() {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("the mode is set");
        }
        tree
    }
}

fn blamed(row: &Row, root: &Path, path: &Path, error: &io::Error, errno: i32, words: &str) {
    let relative = path
        .strip_prefix(root)
        .expect("the entry stands under the scratch root");
    let named = format!(": '<root>/{}'", Text::from_os(relative.as_os_str()));
    assert!(
        words.ends_with(&named),
        "{}: the script names {words}, the function {}",
        row.name(),
        path.display()
    );
    assert_eq!(error.raw_os_error(), Some(errno), "{}: {error}", row.name());
}

#[test]
fn each_recorded_tree_digests_as_the_script_digests_it() {
    let rows = rows("install_digest");
    for row in rows.iter().filter(|row| !row.skipped_as_root()) {
        let tree = row.build();
        let root = tree.root().join(row.path("root"));
        let found = install_digest(&root);
        let shown = found.as_ref().err().map(ToString::to_string);
        match (row.expected(), found) {
            (Recorded::Digest { sha256, files }, Ok(digest)) => {
                assert_eq!(
                    (digest.sha256(), digest.files()),
                    (sha256.as_str(), files),
                    "{}",
                    row.name()
                );
            }
            (
                Recorded::Raises {
                    errno: Some(errno),
                    words,
                    ..
                },
                Err(DigestError::Entry(error)),
            ) => {
                blamed(row, tree.root(), error.path(), error.error(), errno, &words);
                let prefix = format!("{}: ", Text::from_os(error.path().as_os_str()));
                assert!(
                    shown.is_some_and(|shown| shown.starts_with(&prefix)),
                    "{}",
                    row.name()
                );
            }
            (Recorded::Raises { class, .. }, Err(DigestError::NameNotUtf8 { path }))
                if class == "UnicodeEncodeError" =>
            {
                let outside =
                    |part: &Path| std::str::from_utf8(part.as_os_str().as_bytes()).is_err();
                let target = fs::read_link(&path).ok();
                assert!(
                    outside(&path) || target.as_deref().is_some_and(outside),
                    "{}: {}",
                    row.name(),
                    path.display()
                );
                let sentence = format!(
                    "the manifest line of {} is not UTF-8",
                    Text::from_os(path.as_os_str())
                );
                assert_eq!(shown, Some(sentence), "{}", row.name());
            }
            (Recorded::Waits, Err(DigestError::Entry(error))) => {
                assert_eq!(
                    error.error().raw_os_error(),
                    Some(libc::ENXIO),
                    "{}",
                    row.name()
                );
                assert_eq!(error.path(), root.join("fifo"), "{}", row.name());
            }
            (script, found) => panic!(
                "{}: the script ends in {script:?}, the function in {found:?}",
                row.name()
            ),
        }
    }
}

#[test]
fn the_document_holds_the_rows_of_the_five_functions_and_no_other() {
    for row in ROWS.iter() {
        let function = row.get("function").map(text);
        assert!(
            FUNCTIONS.iter().any(|&(name, _)| Some(name) == function),
            "{function:?}"
        );
    }
    for (function, count) in FUNCTIONS {
        assert_eq!(rows(function).len(), count, "{function}");
    }
    let differing: Vec<&str> = rows("install_digest")
        .iter()
        .filter(|row| {
            row.differs()
                .is_some_and(|why| !why.starts_with("the words"))
        })
        .map(Row::name)
        .collect();
    assert_eq!(
        differing,
        [
            "a name outside UTF-8",
            "a link target outside UTF-8",
            "a socket",
            "a FIFO",
            "a link whose target holds a component too long to look up",
            "a socket that may not be read",
        ]
    );
    let own: Vec<(&str, &str)> = ROWS
        .iter()
        .filter(|row| row.get("rust").is_some())
        .map(|row| {
            let named = |key| text(row.get(key).expect("a row's function and name"));
            (named("function"), named("name"))
        })
        .collect();
    assert_eq!(own, OWN_VALUES);
    for (function, name) in OWN_VALUES {
        let row = rows(function)
            .into_iter()
            .find(|row| row.name() == name)
            .expect("the row stands");
        assert!(row.differs().is_some(), "{name}");
    }
}

/// A space in a link's name or target falls on a field boundary of the manifest, so the two recorded
/// trees give the same line and the same digest in the script and in [`install_digest`].
#[test]
fn two_trees_whose_manifest_lines_read_alike_share_a_digest() {
    let digests: Vec<_> = rows("install_digest")
        .into_iter()
        .filter(|row| ["a link c to a b", "a link b c to a"].contains(&row.name()))
        .map(|row| {
            let Recorded::Digest { sha256, .. } = row.script() else {
                panic!("{}: the script digests the tree", row.name());
            };
            let tree = row.build();
            let found =
                install_digest(&tree.root().join(row.path("root"))).expect("the tree digests");
            assert_eq!(found.sha256(), sha256, "{}", row.name());
            sha256
        })
        .collect();
    assert_eq!(digests.len(), 2);
    assert_eq!(digests[0], digests[1]);
}

/// The case fails where a file's Git blob id differs from the one the head names, and returns at the
/// first file the checkout lacks.
#[test]
fn the_document_names_the_blobs_of_the_scripts_it_was_recorded_from() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let head = head();
    for (key, path) in [
        ("script", "scripts/judge-verus.py"),
        ("rc11", "scripts/judge-rc11.py"),
    ] {
        let bytes = match fs::read(top.join(path)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(error) => panic!("{path}: {error}"),
        };
        assert_eq!(
            text(head.get(key).expect("the head names the blob")),
            blob_id::<Sha1>(&bytes),
            "{path}"
        );
    }
}

/// With `false`, `hashed_file` returns `ENXIO` for a file of mode 0, whose open fails with `EACCES`, so
/// the refusal comes ahead of any open; with `true`, the same file's open fails with `EACCES`. A FIFO of
/// mode 0 under a root digests to `ENXIO`, so `install_digest` passes `false` for it; `true` for that FIFO
/// gives `EACCES`. Passed `true` for a FIFO it may open, `hashed_file` returns `ENXIO` once `fstat` names
/// the descriptor a FIFO, within the ten seconds of `in_time`; passed `true` for a link to a readable
/// file, its open fails with `ELOOP`. When `real_uid()` returns 0, the case returns before the mode-0
/// paths.
#[test]
fn an_entry_lstat_names_no_regular_file_is_refused_before_its_open() {
    let scratch = Scratch::new("install-digest");
    let mut block = vec![0; BLOCK];
    let file = scratch.0.join("file");
    fs::write(&file, "x\n").expect("the file is written");
    let (executable, sha256) = hashed_file(&file, true, &mut block).expect("the file hashes");
    assert!(!executable);
    assert_eq!(sha256, crate::python::hexdigest(b"x\n"));
    let link = scratch.0.join("link");
    symlink("file", &link).expect("the link is made");
    let followed = hashed_file(&link, true, &mut block).expect_err("the open follows no link");
    assert_eq!(followed.raw_os_error(), Some(libc::ELOOP));
    let fifo = |name: &str| {
        let path = scratch.0.join(name);
        mkfifo(&path);
        path
    };
    let open = fifo("open");
    let found =
        in_time(move || hashed_file(&open, true, &mut vec![0; BLOCK])).expect_err("fstat decides");
    assert_eq!(found.raw_os_error(), Some(libc::ENXIO));
    if crate::ownership::real_uid() == 0 {
        return;
    }
    fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let refused = hashed_file(&file, false, &mut block).expect_err("the kind decides");
    assert_eq!(refused.raw_os_error(), Some(libc::ENXIO));
    let opened = hashed_file(&file, true, &mut block).expect_err("the open is refused");
    assert_eq!(opened.raw_os_error(), Some(libc::EACCES));
    let tree = scratch.0.join("tree");
    DirBuilder::new()
        .mode(0o700)
        .create(&tree)
        .expect("the tree is made");
    let closed = fifo("tree/closed");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    match install_digest(&tree) {
        Err(DigestError::Entry(error)) => {
            assert_eq!(
                (error.path(), error.error().raw_os_error()),
                (closed.as_path(), Some(libc::ENXIO))
            );
        }
        other => panic!("{other:?}"),
    }
    let tried = hashed_file(&closed, true, &mut block).expect_err("the open is refused");
    assert_eq!(tried.raw_os_error(), Some(libc::EACCES));
}

#[test]
fn directories_nested_past_the_walk_s_depth_end_the_digest_with_the_root_named() {
    let nested = |levels: usize| {
        let scratch = Scratch::new("install-digest");
        let mut deep = scratch.0.clone();
        for _ in 0..levels {
            deep.push("d");
        }
        fs::create_dir_all(&deep).expect("the nested directories are made");
        let found = install_digest(&scratch.0);
        while deep != scratch.0 {
            fs::remove_dir(&deep).expect("the nested directory is removed");
            deep.pop();
        }
        (scratch, found)
    };
    let (scratch, found) = nested(WALK_DEPTH + 1);
    match found {
        Err(error @ DigestError::Walk { .. }) => {
            let shown = error.to_string();
            let named = format!("walking {}: ", Text::from_os(scratch.0.as_os_str()));
            assert!(shown.starts_with(&named), "{shown}");
            assert!(
                shown.ends_with(&format!("nests directories more than {WALK_DEPTH} deep")),
                "{shown}"
            );
        }
        other => panic!("{other:?}"),
    }
    let (_, found) = nested(WALK_DEPTH);
    let digest = found.expect("a walk reads its deepest directory");
    assert_eq!(digest.files(), 0);
}

/// The empty path, `.` and the working directory's own path name one tree, and the manifest's paths
/// are relative to the root, so the three digests agree.
#[test]
fn the_empty_path_digests_the_working_directory() {
    let working = std::env::current_dir().expect("the working directory is named");
    let digest = install_digest(Path::new("")).expect("the working directory digests");
    assert_eq!(
        install_digest(Path::new(".")).expect("the working directory digests"),
        digest
    );
    assert_eq!(
        install_digest(&working).expect("the working directory digests"),
        digest
    );
}

/// The first failure moves the counter past the last index. Across all threads, the failing hash runs
/// between 1 and `HASHERS` times; the control's hash succeeds and runs once for each of the 64 files.
#[test]
fn a_failed_hash_ends_the_taking_of_further_files() {
    let paths: Vec<PathBuf> = (0..64).map(|n| PathBuf::from(format!("f{n}"))).collect();
    let files: Vec<(&Path, bool)> = paths.iter().map(|path| (path.as_path(), true)).collect();
    let calls = AtomicUsize::new(0);
    let found = hashed(&files, |_, _, _| {
        calls.fetch_add(1, Ordering::Relaxed);
        Err(io::Error::from_raw_os_error(libc::EIO))
    });
    match found {
        Err(DigestError::Entry(error)) => assert_eq!(error.path(), Path::new("f0")),
        other => panic!("{other:?}"),
    }
    let failed = calls.swap(0, Ordering::Relaxed);
    assert!((1..=HASHERS).contains(&failed), "{failed}");
    let hashes = hashed(&files, |_, _, _| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok((false, String::new()))
    })
    .expect("every file hashes");
    assert_eq!((hashes.len(), calls.load(Ordering::Relaxed)), (64, 64));
}

/// The manifest records `link <target> <path>` with the target from `readlink`, so a link into a
/// directory the user may not search keeps its line and its sibling's line in the digest. The case
/// returns where `real_uid()` returns 0.
#[test]
fn a_link_into_a_directory_that_may_not_be_searched_keeps_its_siblings() {
    if crate::ownership::real_uid() == 0 {
        return;
    }
    let scratch = Scratch::new("install-digest");
    let closed = scratch.0.join("closed");
    let tree = scratch.0.join("tree");
    for directory in [&closed, &tree, &tree.join("z")] {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .expect("the directory is made");
    }
    fs::write(tree.join("z/f"), "f\n").expect("the file is written");
    symlink("../closed/x", tree.join("l")).expect("the link is made");
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let found = install_digest(&tree);
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    let manifest = format!(
        "link ../closed/x l\n- {} z/f\n",
        crate::python::hexdigest(b"f\n")
    );
    let digest = found.expect("the tree digests");
    assert_eq!(
        (digest.sha256(), digest.files()),
        (crate::python::hexdigest(manifest.as_bytes()).as_str(), 1)
    );
}

/// The case takes a write lease on a file of the tree. The digest's open breaks the lease, waits until
/// the lease thread releases it, and gives the digest of the tree without the lease. Where the kernel or
/// the filesystem refuses the lease, the case returns.
#[cfg(target_os = "linux")]
#[test]
fn a_file_under_a_write_lease_digests_once_the_lease_breaks() {
    use crate::red_green::evidence::tests::Lease;
    let scratch = Scratch::new("install-digest");
    let leased = scratch.0.join("leased");
    fs::write(&leased, "l\n").expect("the file is written");
    let free = install_digest(&scratch.0).expect("the tree digests");
    let Some(lease) = Lease::take(&leased) else {
        return;
    };
    let found = install_digest(&scratch.0);
    assert!(lease.broken(), "the digest's open breaks the lease");
    assert_eq!(found.expect("the tree digests"), free);
}
