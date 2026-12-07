//! The cases hold [`install_digest`] to the rows of `install_digest_recorded.json`, which records the
//! loaded script's digest or raised error for each tree, and [`Row`] reads the rows of all five functions
//! for the cases of `crate::rust_text` as well. Each row's tree stands under a scratch directory of its
//! own.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use sha1::Sha1;

use super::{BLOCK, DigestError, hashed_file, install_digest};
use crate::genmc::sources::WALK_DEPTH;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::text::Text;

const RECORDED: &str = include_str!("install_digest_recorded.json");

const FUNCTIONS: [(&str, usize); 5] = [
    ("install_digest", 27),
    ("code_text", 40),
    ("masked_literals", 14),
    ("utf8_text", 15),
    ("source_text", 15),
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

    /// What the function gives: the row's `rust` value where the lexers differ, else the script's.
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
                    DirBuilder::new()
                        .mode(0o700)
                        .create(&path)
                        .expect("the directory is made");
                    tree.directories.push(path.clone());
                    modes.push((path, mode.expect("a directory's mode")));
                }
                "file" => {
                    let mut file = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&path)
                        .expect("the file is made");
                    file.write_all(&bytes(data.expect("a file's bytes")))
                        .expect("the file is written");
                    modes.push((path, mode.expect("a file's mode")));
                }
                "link" => symlink(os_path(data.expect("a link's target")), &path)
                    .expect("the link is made"),
                "socket" => drop(UnixListener::bind(&path).expect("the socket is bound")),
                "fifo" => {
                    let made = Command::new("/usr/bin/mkfifo")
                        .arg(&path)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status()
                        .expect("mkfifo starts");
                    assert!(made.success(), "mkfifo makes {}", path.display());
                    modes.push((path, mode.expect("a FIFO's mode")));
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
        match (row.script(), found) {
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
                Err(DigestError::Entry { path, error }),
            ) => {
                blamed(row, tree.root(), &path, &error, errno, &words);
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
            }
            (Recorded::Waits, Err(DigestError::Entry { path, error })) => {
                assert_eq!(error.raw_os_error(), Some(libc::ENXIO), "{}", row.name());
                assert_eq!(path, root.join("fifo"), "{}", row.name());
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
            "a FIFO"
        ]
    );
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
/// the descriptor a FIFO. When `real_uid()` returns 0, the case returns before the mode-0 paths.
#[test]
fn an_entry_lstat_names_no_regular_file_is_refused_before_its_open() {
    let scratch = Scratch::new("install-digest");
    let mut block = vec![0; BLOCK];
    let file = scratch.0.join("file");
    fs::write(&file, "x\n").expect("the file is written");
    let (executable, sha256) = hashed_file(&file, true, &mut block).expect("the file hashes");
    assert!(!executable);
    assert_eq!(sha256, crate::python::hexdigest(b"x\n"));
    let fifo = |name: &str| {
        let path = scratch.0.join(name);
        let made = Command::new("/usr/bin/mkfifo")
            .arg(&path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("mkfifo starts");
        assert!(made.success());
        path
    };
    let open = fifo("open");
    let found = hashed_file(&open, true, &mut block).expect_err("fstat decides");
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
        Err(DigestError::Entry { path, error }) => {
            assert_eq!(
                (path, error.raw_os_error()),
                (closed.clone(), Some(libc::ENXIO))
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

#[test]
fn the_empty_path_digests_the_working_directory() {
    let digest = install_digest(Path::new("")).expect("the working directory digests");
    assert!(digest.files() > 0);
    assert_ne!(digest.sha256(), crate::python::hexdigest(b""));
}
