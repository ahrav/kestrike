//! The cases hold [`install_digest`] to the rows of `install_digest_recorded.json`, which records the
//! loaded script's digest or raised error for each tree, and [`Row`] reads the rows of all five functions
//! for the cases of `crate::rust_text` as well. Each row's tree stands under a scratch directory of its
//! own.

use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use sha1::Sha1;

#[cfg(target_os = "linux")]
use super::spelled_root;
use super::{
    BLOCK, DigestError, HASHERS, decoded, hashed, hashed_file, hashed_through, in_order,
    install_digest, opened,
};
use crate::fixtures::close;
use crate::genmc::case::tests::{in_time, socket_at};
use crate::genmc::sources::WALK_DEPTH;
use crate::json::{self, Object, Value};
use crate::paths::tests::Scratch;
use crate::red_green::tree::blob_id;
use crate::text::Text;

const RECORDED: &str = include_str!("install_digest_recorded.json");

const FUNCTIONS: [(&str, usize); 5] = [
    ("install_digest", 47),
    ("code_text", 44),
    ("masked_literals", 14),
    ("utf8_text", 19),
    ("source_text", 19),
];

/// The rows that carry the function's own value as `rust`, each a stated difference.
const OWN_VALUES: [(&str, &str); 20] = [
    ("install_digest", "a directory that may not be listed"),
    ("install_digest", "a root that may not be listed"),
    (
        "install_digest",
        "a root spelled with a trailing /. over a directory that may not be searched",
    ),
    (
        "install_digest",
        "a link whose target holds a component too long to look up",
    ),
    ("install_digest", "a socket that may not be read"),
    (
        "install_digest",
        "a root spelled with a trailing /. over a directory that may be neither listed nor searched",
    ),
    (
        "install_digest",
        "a root spelled with a trailing /. over an empty directory that may be listed and not searched",
    ),
    ("install_digest", "a FIFO that may not be read"),
    (
        "code_text",
        "a letter assigned after Unicode 13.0 ahead of r\"\\\" and a closed comment",
    ),
    (
        "code_text",
        "a letter assigned after Unicode 13.0 ahead of r\"\\\" and a quote behind a comment that never closes",
    ),
    (
        "code_text",
        "a letter assigned after Unicode 13.0 ahead of r#\"\" and a comment inside the raw string",
    ),
    (
        "masked_literals",
        "a letter assigned after Unicode 13.0 directly ahead of r\"",
    ),
    ("utf8_text", "a file spelled with a trailing slash"),
    ("utf8_text", "a file spelled with a trailing /."),
    ("utf8_text", "the empty path"),
    ("utf8_text", "a path that holds a NUL byte"),
    ("source_text", "a file spelled with a trailing slash"),
    ("source_text", "a file spelled with a trailing /."),
    ("source_text", "the empty path"),
    ("source_text", "a path that holds a NUL byte"),
];

/// The most bytes a recorded file's `repeat` may expand to.
const REPEATED: usize = 2 << 20;

/// The most bytes the files of one recorded tree may hold together.
const TREE_BYTES: usize = 4 << 20;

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
#[derive(Debug, PartialEq)]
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
    parsed(value).unwrap_or_else(|why| panic!("{value:?}: {why}"))
}

/// `parsed` reads a result that holds `value` alone, `waits` alone with the recorder's 10 seconds, or
/// `raises` and `words` with an optional `errno`.
fn parsed(value: &Value) -> Result<Recorded, String> {
    let Value::Object(result) = value else {
        return Err("a result is an object".to_owned());
    };
    let keys: Vec<&str> = result
        .iter()
        .map(|(key, _)| key.to_str().expect("a key is UTF-8"))
        .collect();
    let alone = |key: &str| keys == [key];
    if let Some(value) = result.get("value") {
        if !alone("value") {
            return Err(format!("a value stands alone, not beside {keys:?}"));
        }
        return Ok(match value {
            Value::Object(digest) => Recorded::Digest {
                sha256: text(digest.get("sha256").expect("a digest's sha256")).to_owned(),
                files: usize::try_from(number(digest.get("files").expect("a digest's files")))
                    .expect("a count is no negative"),
            },
            other => Recorded::Text(text(other).to_owned()),
        });
    }
    if let Some(waited) = result.get("waits") {
        return match waited {
            Value::Integer(seconds) if alone("waits") && seconds.to_string() == "10" => {
                Ok(Recorded::Waits)
            }
            other => Err(format!(
                "a wait is 10 seconds alone, not {other:?} in {keys:?}"
            )),
        };
    }
    let mut expected = vec!["raises", "words"];
    if result.get("errno").is_some() {
        expected.push("errno");
    }
    let mut sorted = keys.clone();
    sorted.sort_unstable();
    expected.sort_unstable();
    if sorted != expected {
        return Err(format!(
            "a raised error holds raises, words and errno, not {keys:?}"
        ));
    }
    Ok(Recorded::Raises {
        class: text(result.get("raises").expect("a raised class")).to_owned(),
        errno: result
            .get("errno")
            .map(|errno| i32::try_from(number(errno)).expect("an errno fits")),
        words: text(result.get("words").expect("a raised error's words")).to_owned(),
    })
}

/// The rows recorded for `function`, in the document's order.
pub(crate) fn rows(function: &str) -> Vec<Row> {
    ROWS.iter()
        .filter(|row| row.get("function").map(text) == Some(function))
        .map(Row)
        .collect()
}

/// The bytes a row gives as a text of code points below 256, one byte each, or as `{"repeat": text,
/// "times": count}`. `bytes` refuses a result past `budget` bytes, and a `repeat` past [`REPEATED`].
fn bytes(value: &Value, budget: usize) -> Result<Vec<u8>, String> {
    let latin = |text: &Text| -> Result<Vec<u8>, String> {
        text.code_points()
            .map(|code| u8::try_from(code).map_err(|_| format!("{code} is no byte")))
            .collect()
    };
    match value {
        Value::String(data) if data.code_points().count() > budget => {
            Err(format!("the text passes the budget of {budget} bytes"))
        }
        Value::String(data) => latin(data),
        Value::Object(repeat) => {
            let (Some(Value::String(unit)), Some(Value::Integer(times)), 2) =
                (repeat.get("repeat"), repeat.get("times"), repeat.len())
            else {
                return Err(format!("{repeat:?} repeats a text a count of times"));
            };
            let unit = latin(unit)?;
            let times: usize = times
                .to_string()
                .parse()
                .map_err(|_| format!("{times:?} is no count"))?;
            match unit.len().checked_mul(times) {
                Some(total) if total <= REPEATED.min(budget) => Ok(unit.repeat(times)),
                total => Err(format!(
                    "{total:?} bytes pass the budget of {}",
                    REPEATED.min(budget)
                )),
            }
        }
        other => Err(format!("{other:?} gives bytes")),
    }
}

fn os_path(value: &Value) -> PathBuf {
    match value {
        Value::String(name) => PathBuf::from(name.to_os().expect("a name maps to bytes")),
        other => panic!("{other:?} is a name"),
    }
}

/// `mkfifo` runs `/usr/bin/mkfifo` with its standard streams on the null device, so the test run's
/// output holds the test executable's lines alone.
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

#[derive(Debug)]
enum Kind {
    Dir(u32),
    File(u32, Vec<u8>),
    Link(PathBuf),
    Socket(Option<u32>),
    Fifo(u32),
}

#[derive(Debug)]
struct Entry {
    name: PathBuf,
    kind: Kind,
}

fn mode(value: &Value) -> Result<u32, String> {
    match value {
        Value::Integer(mode) => mode
            .to_string()
            .parse::<u32>()
            .ok()
            .filter(|mode| mode & !0o7777 == 0)
            .ok_or_else(|| format!("{mode:?} is no mode")),
        other => Err(format!("{other:?} is no mode")),
    }
}

fn name(value: &Value) -> Result<PathBuf, String> {
    match value {
        Value::String(name) => name
            .to_os()
            .map(PathBuf::from)
            .ok_or_else(|| format!("{name:?} maps to no bytes")),
        other => Err(format!("{other:?} is no name")),
    }
}

fn tree_entries(tree: &Value) -> Result<Vec<Entry>, String> {
    let Value::Array(tree) = tree else {
        return Err(format!("{tree:?} is no tree"));
    };
    let mut entries: Vec<Entry> = Vec::new();
    let mut total = 0usize;
    for entry in tree {
        let Value::Array(fields) = entry else {
            return Err(format!("{entry:?} is no entry"));
        };
        let [spelled, kind, held, data] = fields.as_slice() else {
            return Err(format!(
                "{entry:?} holds other than a name, a kind, a mode and data"
            ));
        };
        let path = name(spelled)?;
        let normal = !path.as_os_str().is_empty()
            && !path.as_os_str().as_bytes().contains(&0)
            && path
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
        if !normal || path.components().collect::<PathBuf>().as_os_str() != path.as_os_str() {
            return Err(format!(
                "{} is no relative name of normal parts",
                path.display()
            ));
        }
        if entries.iter().any(|known| known.name == path) {
            return Err(format!("{} stands twice", path.display()));
        }
        let parent = path.parent().unwrap_or(Path::new(""));
        let placed = parent.as_os_str().is_empty()
            || entries
                .iter()
                .any(|known| known.name == parent && matches!(known.kind, Kind::Dir(_)));
        if !placed {
            return Err(format!(
                "{} stands in no directory of the tree",
                path.display()
            ));
        }
        let null = |value: &Value| matches!(value, Value::Null);
        let Value::String(kind) = kind else {
            return Err(format!("{kind:?} is no kind"));
        };
        let kind = match (kind.to_str(), null(held), null(data)) {
            (Some("dir"), false, true) => Kind::Dir(mode(held)?),
            (Some("file"), false, false) => {
                let data = bytes(data, TREE_BYTES - total)?;
                total += data.len();
                Kind::File(mode(held)?, data)
            }
            (Some("link"), true, false) => {
                let target = name(data)?;
                let bytes = target.as_os_str().as_bytes();
                if bytes.is_empty() || bytes.contains(&0) {
                    return Err(format!("{target:?} is no link target"));
                }
                Kind::Link(target)
            }
            (Some("socket"), unset, true) => {
                Kind::Socket(if unset { None } else { Some(mode(held)?) })
            }
            (Some("fifo"), false, true) => Kind::Fifo(mode(held)?),
            _ => return Err(format!("{entry:?} is no entry of a known kind")),
        };
        if matches!(kind, Kind::Socket(_))
            && entries.iter().any(|known| known.name == parent.join("s"))
        {
            return Err(format!("{} binds where an entry s stands", path.display()));
        }
        entries.push(Entry { name: path, kind });
    }
    Ok(entries)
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
    /// and search it where it is a directory. The row's recorded result rests on the kernel's refusal
    /// under that mode, which [`refused_a_read`] probes for this process.
    pub(crate) fn needs_permissions(&self) -> bool {
        self.entries().iter().any(|entry| match entry.kind {
            Kind::Dir(mode) => mode & 0o500 != 0o500,
            Kind::File(mode, _) | Kind::Fifo(mode) | Kind::Socket(Some(mode)) => mode & 0o400 == 0,
            Kind::Link(_) | Kind::Socket(None) => false,
        })
    }

    fn entries(&self) -> Vec<Entry> {
        let tree = self
            .0
            .get("tree")
            .unwrap_or_else(|| panic!("{} holds a tree", self.name()));
        tree_entries(tree).unwrap_or_else(|why| panic!("{}: {why}", self.name()))
    }

    /// `build` validates the whole tree with [`tree_entries`] before it makes the scratch directory.
    pub(crate) fn build(&self) -> Tree {
        let entries = self.entries();
        let mut tree = Tree {
            scratch: Scratch::new("install-digest"),
            directories: Vec::new(),
        };
        let mut modes = Vec::new();
        for Entry { name, kind } in entries {
            let path = tree.root().join(name);
            match kind {
                Kind::Dir(mode) => {
                    DirBuilder::new()
                        .mode(0o700)
                        .create(&path)
                        .expect("the directory is made");
                    tree.directories.push(path.clone());
                    modes.push((path, mode));
                }
                Kind::File(mode, data) => {
                    let mut file = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&path)
                        .expect("the file is made");
                    file.write_all(&data).expect("the file is written");
                    modes.push((path, mode));
                }
                Kind::Link(target) => symlink(target, &path).expect("the link is made"),
                Kind::Socket(mode) => {
                    socket_at(&path);
                    if let Some(mode) = mode {
                        modes.push((path, mode));
                    }
                }
                Kind::Fifo(mode) => {
                    mkfifo(&path);
                    modes.push((path, mode));
                }
            }
        }
        for (path, mode) in modes.into_iter().rev() {
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).expect("the mode is set");
        }
        tree
    }
}

fn blamed(row: &Row, root: &Path, path: &Path, error: &io::Error, errno: i32, words: &str) {
    let mut prefix = root.as_os_str().as_bytes().to_vec();
    prefix.push(b'/');
    let relative = path
        .as_os_str()
        .as_bytes()
        .strip_prefix(prefix.as_slice())
        .expect("the entry stands under the scratch root");
    let named = format!(
        ": '<root>/{}'",
        Text::from_os(std::ffi::OsStr::from_bytes(relative))
    );
    assert!(
        words.ends_with(&named),
        "{}: the script names {words}, the function {}",
        row.name(),
        path.display()
    );
    assert_eq!(error.raw_os_error(), Some(errno), "{}: {error}", row.name());
}

/// Whether the kernel refuses this process the open of a file of mode 0, probed on a file the call
/// creates in a scratch directory of its own. A process that holds `CAP_DAC_OVERRIDE` or
/// `CAP_DAC_READ_SEARCH` opens that file, whatever its user ID; the call then prints why its caller
/// passes over the rows and arms whose result rests on a refused read.
pub(crate) fn refused_a_read() -> bool {
    let scratch = Scratch::new("install-digest");
    let probe = scratch.0.join("probe");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o000)
        .open(&probe)
        .expect("the probe is made");
    let refused = fs::File::open(&probe).is_err();
    if !refused {
        eprintln!(
            "a file of mode 0 opens for this process, so the rows and arms that need a refused read are passed over"
        );
    }
    refused
}

#[test]
fn each_recorded_tree_digests_as_the_script_digests_it() {
    let rows = rows("install_digest");
    let refused = refused_a_read();
    for row in rows
        .iter()
        .filter(|row| refused || !row.needs_permissions())
    {
        let tree = row.build();
        let root = tree.root().join(row.path("root"));
        let found = if matches!(row.script(), Recorded::Waits) {
            let owned = root.clone();
            in_time(move || install_digest(&owned))
        } else {
            install_digest(&root)
        };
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
            (
                Recorded::Raises {
                    errno: Some(errno),
                    words,
                    ..
                },
                Err(DigestError::Walk { root, error }),
            ) => blamed(row, tree.root(), &root, &error, errno, &words),
            (Recorded::Raises { class, .. }, Err(DigestError::NameNotUtf8 { path }))
                if class == "UnicodeEncodeError" =>
            {
                let outside =
                    |part: &Path| std::str::from_utf8(part.as_os_str().as_bytes()).is_err();
                let walked = row.path("root");
                let mut named: Vec<PathBuf> = row
                    .entries()
                    .into_iter()
                    .filter(|entry| {
                        entry.name.starts_with(&walked) && !matches!(entry.kind, Kind::Dir(_))
                    })
                    .filter(|entry| {
                        outside(&entry.name)
                            || matches!(&entry.kind, Kind::Link(target) if outside(target))
                    })
                    .map(|entry| entry.name)
                    .collect();
                named.sort_by_cached_key(|name| decoded(name));
                let expected = tree
                    .root()
                    .join(named.first().expect("the row names a line outside UTF-8"));
                assert_eq!(path.as_os_str(), expected.as_os_str(), "{}", row.name());
                let sentence = format!(
                    "the manifest line of {} is not UTF-8",
                    Text::from_os(expected.as_os_str())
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
            "a directory that may not be listed",
            "a root that may not be listed",
            "a name outside UTF-8",
            "a link target outside UTF-8",
            "a socket",
            "a FIFO",
            "a root spelled with a trailing /. over a directory that may not be searched",
            "a link whose target holds a component too long to look up",
            "a socket that may not be read",
            "a root spelled with a trailing /. over a directory that may be neither listed nor searched",
            "a root spelled with a trailing /. over an empty directory that may be listed and not searched",
            "a FIFO that may not be read",
            "a file under a directory named outside UTF-8",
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
        assert_ne!(contract(&row.script()), contract(&row.expected()), "{name}");
    }
}

/// `contract` keeps the parts of a result a stated difference names: the value, the errno with the
/// entry the words blame, or the class and words of an error without an errno.
fn contract(recorded: &Recorded) -> String {
    match recorded {
        Recorded::Raises {
            errno: Some(errno),
            words,
            ..
        } => {
            let (_, blamed) = words.rsplit_once(": '").expect("the words blame a path");
            format!("errno {errno} at {blamed}")
        }
        other => format!("{other:?}"),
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

/// The head names a blob under `script` and under `rc11`. The case fails where the Git blob id of
/// `scripts/judge-rc11.py` differs from the one the head names, and returns where the checkout lacks
/// that file.
#[test]
fn the_document_names_the_blobs_of_the_scripts_it_was_recorded_from() {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let head = head();
    assert_eq!(
        text(head.get("script").expect("the head names the blob")).len(),
        40
    );
    let path = "scripts/judge-rc11.py";
    let bytes = match fs::read(top.join(path)) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => panic!("{path}: {error}"),
    };
    let recorded = text(head.get("rc11").expect("the head names the blob"));
    assert_eq!(recorded, blob_id::<Sha1>(&bytes), "{path}");
}

/// With `false`, `hashed_file` returns `ENXIO` for a file of mode 0, whose open fails with `EACCES`, so
/// the refusal comes ahead of any open; with `true`, the same file's open fails with `EACCES`. A FIFO of
/// mode 0 under a root digests to `ENXIO`, so `install_digest` passes `false` for it; `true` for that FIFO
/// gives `EACCES`. Passed `true` for a FIFO it may open, `hashed_file` returns `ENXIO` once `fstat` names
/// the descriptor a FIFO, within the ten seconds of `in_time`; passed `true` for a link to a readable
/// file, its open fails with `ELOOP`. Where [`refused_a_read`] finds a file of mode 0 open, the case
/// returns before the mode-0 paths.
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
    let unopened = hashed_through(
        &file,
        false,
        &mut block,
        |_| -> io::Result<fs::File> { panic!("an entry lstat names no regular file is opened") },
        close,
    );
    assert_eq!(
        unopened.expect_err("the kind decides").raw_os_error(),
        Some(libc::ENXIO)
    );
    let open = fifo("open");
    let found =
        in_time(move || hashed_file(&open, true, &mut vec![0; BLOCK])).expect_err("fstat decides");
    assert_eq!(found.raw_os_error(), Some(libc::ENXIO));
    if !refused_a_read() {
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

/// The empty path selects `.`, as Python's `Path("")` reads it, and every other spelling stands as
/// given. Both `""` and `.` produce the SHA-256 of a manifest whose path field is `a`.
#[cfg(target_os = "linux")]
#[test]
fn the_empty_path_digests_the_working_directory() {
    for (spelled, walked) in [
        ("", "."),
        (".", "."),
        ("tree", "tree"),
        ("tree/", "tree/"),
        ("tree/.", "tree/."),
    ] {
        assert_eq!(
            spelled_root(Path::new(spelled)).as_os_str().as_bytes(),
            walked.as_bytes(),
            "{spelled:?}"
        );
    }
    let scratch = Scratch::new("install-digest");
    fs::write(scratch.0.join("a"), "a\n").expect("the file is written");
    let manifest = format!("- {} a\n", crate::python::hexdigest(b"a\n"));
    let expected = crate::python::hexdigest(manifest.as_bytes());
    let found = within(&scratch.0, || {
        ["", "."].map(|spelled| install_digest(Path::new(spelled)).expect("the tree digests"))
    });
    for digest in found {
        assert_eq!((digest.sha256(), digest.files()), (expected.as_str(), 1));
    }
}

/// `within` runs `call` on a thread whose working directory is `directory`, which leaves the test
/// process's own working directory as it is.
#[cfg(target_os = "linux")]
fn within<T: Send>(directory: &Path, call: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                // SAFETY: `unshare(CLONE_FS)` takes no pointer; on success the calling thread holds
                // its own working directory.
                let unshared = unsafe { libc::unshare(libc::CLONE_FS) };
                assert_eq!(unshared, 0, "{}", io::Error::last_os_error());
                std::env::set_current_dir(directory).expect("the thread enters its directory");
                call()
            })
            .join()
            .expect("the thread's call returns")
    })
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
/// directory the user may not search keeps its line and its siblings' lines in the digest. Siblings
/// made before and after the link leave one behind it in creation order and in its reverse. The case
/// returns where [`refused_a_read`] finds a file of mode 0 open, since such a process passes the
/// directory's search permission.
#[test]
fn a_link_into_a_directory_that_may_not_be_searched_keeps_its_siblings() {
    if !refused_a_read() {
        return;
    }
    let scratch = Scratch::new("install-digest");
    let closed = scratch.0.join("closed");
    let tree = scratch.0.join("tree");
    let make = |directory: &Path| {
        DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .expect("the directory is made");
    };
    make(&closed);
    make(&tree);
    let sibling = |name: &str| {
        make(&tree.join(name));
        fs::write(tree.join(name).join("f"), "f\n").expect("the file is written");
    };
    for name in ["a0", "a1", "a2", "a3"] {
        sibling(name);
    }
    symlink("../closed/x", tree.join("l")).expect("the link is made");
    for name in ["z0", "z1", "z2", "z3"] {
        sibling(name);
    }
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).expect("the mode is set");
    let found = install_digest(&tree);
    fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    let line = |name: &str| format!("- {} {name}/f\n", crate::python::hexdigest(b"f\n"));
    let mut manifest: String = ["a0", "a1", "a2", "a3"].map(line).concat();
    manifest.push_str("link ../closed/x l\n");
    manifest.push_str(&["z0", "z1", "z2", "z3"].map(line).concat());
    let digest = found.expect("the tree digests");
    assert_eq!(
        (digest.sha256(), digest.files()),
        (crate::python::hexdigest(manifest.as_bytes()).as_str(), 8)
    );
}

fn paths(count: usize) -> Vec<PathBuf> {
    (0..count).map(|n| PathBuf::from(format!("f{n}"))).collect()
}

fn waited(seconds: u64, until: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    while !until() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

#[test]
fn the_lowest_failing_index_is_returned_whichever_failure_ends_first() {
    let paths = paths(2);
    let files: Vec<(&Path, bool)> = paths.iter().map(|path| (path.as_path(), true)).collect();
    let later = AtomicUsize::new(0);
    let started = AtomicUsize::new(0);
    let found = hashed(&files, |path, _, _| {
        started.fetch_add(1, Ordering::SeqCst);
        if path == Path::new("f1") {
            later.store(1, Ordering::SeqCst);
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        waited(1, || started.load(Ordering::SeqCst) == 2);
        if started.load(Ordering::SeqCst) == 2 {
            waited(10, || later.load(Ordering::SeqCst) == 1);
        }
        Err(io::Error::from_raw_os_error(libc::EACCES))
    });
    assert_eq!(
        later.load(Ordering::SeqCst),
        usize::from(started.load(Ordering::SeqCst) == 2),
        "f1 hashes exactly where a second call starts"
    );
    match found {
        Err(DigestError::Entry(error)) => assert_eq!(
            (error.path(), error.error().raw_os_error()),
            (Path::new("f0"), Some(libc::EACCES))
        ),
        other => panic!("{other:?}"),
    }
}

/// The case supplies fixed result orders to `in_order`, so its assertions are independent of worker
/// scheduling.
#[test]
fn the_error_of_the_lowest_index_is_chosen_from_results_in_any_order() {
    let paths = paths(3);
    let files: Vec<(&Path, bool)> = paths.iter().map(|path| (path.as_path(), true)).collect();
    let failed = |errno| Err(io::Error::from_raw_os_error(errno));
    let hash = |name: &str| Ok((false, name.to_owned()));
    match in_order(
        &files,
        vec![
            (2, failed(libc::EIO)),
            (1, failed(libc::EACCES)),
            (0, hash("h0")),
        ],
    ) {
        Err(DigestError::Entry(error)) => assert_eq!(
            (error.path(), error.error().raw_os_error()),
            (Path::new("f1"), Some(libc::EACCES))
        ),
        other => panic!("{other:?}"),
    }
    let hashes = in_order(
        &files,
        vec![(2, hash("h2")), (0, hash("h0")), (1, hash("h1"))],
    )
    .expect("every result is a hash");
    let names: Vec<&str> = hashes.iter().map(|(_, name)| name.as_str()).collect();
    assert_eq!(names, ["h0", "h1", "h2"]);
}

#[test]
fn one_thread_s_failure_ends_the_taking_on_every_thread() {
    let paths = paths(64);
    let files: Vec<(&Path, bool)> = paths.iter().map(|path| (path.as_path(), true)).collect();
    let calls = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let found = hashed(&files, |path, _, _| {
        calls.fetch_add(1, Ordering::SeqCst);
        if path == Path::new("f0") {
            waited(1, || calls.load(Ordering::SeqCst) == HASHERS);
            failed.store(1, Ordering::SeqCst);
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
        if failed.load(Ordering::SeqCst) == 1 {
            std::thread::sleep(std::time::Duration::from_secs(1));
        } else {
            waited(10, || failed.load(Ordering::SeqCst) == 1);
        }
        Ok((false, String::new()))
    });
    assert!(matches!(found, Err(DigestError::Entry(_))), "{found:?}");
    let made = calls.load(Ordering::SeqCst);
    assert!(made < files.len(), "{made}");
}

#[test]
fn a_tree_with_a_name_outside_utf8_orders_its_entries_component_by_component() {
    let scratch = Scratch::new("install-digest");
    let tree = scratch.0.join("tree");
    for directory in [tree.clone(), tree.join("a")] {
        DirBuilder::new()
            .mode(0o700)
            .create(&directory)
            .expect("the directory is made");
    }
    let inner = tree.join(std::ffi::OsStr::from_bytes(b"a/\xff"));
    socket_at(&inner);
    socket_at(&tree.join(std::ffi::OsStr::from_bytes(b"a-b\xff")));
    match install_digest(&tree) {
        Err(DigestError::Entry(error)) => assert_eq!(
            (error.path().as_os_str(), error.error().raw_os_error()),
            (inner.as_os_str(), Some(libc::ENXIO))
        ),
        other => panic!("{other:?}"),
    }
}

/// The peak of calls running at once stays at most eight, the calling thread's among them; a peak of
/// one, a serial run, also meets the bound.
#[test]
fn at_most_eight_files_hash_at_once() {
    assert_eq!(HASHERS, 8);
    let paths = paths(48);
    let files: Vec<(&Path, bool)> = paths.iter().map(|path| (path.as_path(), true)).collect();
    let running = AtomicUsize::new(0);
    let peak = AtomicUsize::new(0);
    hashed(&files, |_, _, _| {
        let now = running.fetch_add(1, Ordering::SeqCst) + 1;
        peak.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(5));
        running.fetch_sub(1, Ordering::SeqCst);
        Ok((false, String::new()))
    })
    .expect("every file hashes");
    let peak = peak.load(Ordering::SeqCst);
    assert!((1..=8).contains(&peak), "{peak}");
}

#[test]
fn an_open_that_would_block_is_made_again_where_lstat_still_names_a_regular_file() {
    let scratch = Scratch::new("install-digest");
    let file = scratch.0.join("file");
    fs::write(&file, "x\n").expect("the file is written");
    let fifo = scratch.0.join("fifo");
    mkfifo(&fifo);
    let absent = scratch.0.join("absent");
    let mut block = vec![0; BLOCK];
    let retried = std::sync::Mutex::new(Vec::new());
    let mut tried = |path: &Path| {
        let flags = std::sync::Mutex::new(Vec::new());
        let found = hashed_through(
            path,
            true,
            &mut block,
            |given| {
                flags.lock().expect("the flags lock").push(given);
                if given & libc::O_NONBLOCK != 0 {
                    Err(io::Error::from_raw_os_error(libc::EWOULDBLOCK))
                } else if path == file {
                    let file = opened(path, given)?;
                    // SAFETY: `fcntl` with `F_GETFL` takes no pointer and reads the status flags of
                    // the descriptor `file` holds open for this call.
                    let status = unsafe {
                        libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(&file), libc::F_GETFL)
                    };
                    retried.lock().expect("the status lock").push(status);
                    Ok(file)
                } else {
                    Err(io::Error::from_raw_os_error(libc::EPROTO))
                }
            },
            close,
        );
        (found, flags.into_inner().expect("the flags lock"))
    };
    let (found, flags) = tried(&file);
    let (_, sha256) = found.expect("the file hashes");
    assert_eq!(sha256, crate::python::hexdigest(b"x\n"));
    let status = retried.lock().expect("the status lock").clone();
    assert!(
        matches!(status.as_slice(), [status] if *status >= 0 && status & libc::O_NONBLOCK == 0),
        "{status:?}"
    );
    assert_eq!(flags, [libc::O_NONBLOCK, 0]);
    let (found, flags) = tried(&fifo);
    assert_eq!(
        found.expect_err("the FIFO is refused").raw_os_error(),
        Some(libc::ENXIO)
    );
    assert_eq!(flags, [libc::O_NONBLOCK]);
    let (found, flags) = tried(&absent);
    assert_eq!(
        found.expect_err("the first error stands").raw_os_error(),
        Some(libc::EWOULDBLOCK)
    );
    assert_eq!(flags, [libc::O_NONBLOCK]);
}

#[test]
fn a_failed_close_behind_a_full_read_ends_the_entry() {
    let scratch = Scratch::new("install-digest");
    let file = scratch.0.join("file");
    fs::write(&file, "x\n").expect("the file is written");
    let failing =
        |opened: fs::File| close(opened).and(Err(io::Error::from_raw_os_error(libc::EIO)));
    let files = [(file.as_path(), true)];
    match hashed(&files, |path, regular, block| {
        hashed_through(path, regular, block, |flags| opened(path, flags), failing)
    }) {
        Err(DigestError::Entry(error)) => assert_eq!(
            (error.path(), error.error().raw_os_error()),
            (file.as_path(), Some(libc::EIO))
        ),
        other => panic!("{other:?}"),
    }
    let write_only = |_| OpenOptions::new().write(true).open(&file);
    let unread = hashed_through(&file, true, &mut vec![0; BLOCK], write_only, failing)
        .expect_err("the close fails");
    assert_eq!(unread.raw_os_error(), Some(libc::EIO));
    let unread = hashed_through(&file, true, &mut vec![0; BLOCK], write_only, close)
        .expect_err("the read fails");
    assert_eq!(unread.raw_os_error(), Some(libc::EBADF));
    let hashes = hashed(&files, hashed_file).expect("the file hashes");
    assert_eq!(hashes[0].1, crate::python::hexdigest(b"x\n"));
}

fn parsed_json(text: &str) -> Value {
    json::parse_unique(text).expect("the text is JSON")
}

#[test]
fn a_recorded_result_holds_one_outcome_and_a_wait_of_ten_seconds() {
    for refused in [
        r#"{"value": "x", "waits": 10}"#,
        r#"{"value": "x", "raises": "OSError", "words": "w"}"#,
        r#"{"waits": null}"#,
        r#"{"waits": 9}"#,
        r#"{"waits": 10, "raises": "OSError", "words": "w"}"#,
        r#"{"raises": "OSError"}"#,
        r#"{"raises": "OSError", "words": "w", "returns": 1}"#,
    ] {
        assert!(parsed(&parsed_json(refused)).is_err(), "{refused}");
    }
    assert_eq!(
        parsed(&parsed_json(r#"{"waits": 10}"#)),
        Ok(Recorded::Waits)
    );
    assert_eq!(
        parsed(&parsed_json(
            r#"{"raises": "OSError", "errno": 6, "words": "w"}"#
        )),
        Ok(Recorded::Raises {
            class: "OSError".to_owned(),
            errno: Some(6),
            words: "w".to_owned()
        })
    );
}

#[test]
fn a_tree_with_a_malformed_later_entry_is_refused_before_any_entry_is_made() {
    let valid = r#"["tree", "dir", 493, null]"#;
    for later in [
        r#"["../outside", "file", 420, "x"]"#,
        r#"["/outside", "file", 420, "x"]"#,
        r#"["tree/./a", "file", 420, "x"]"#,
        r#"["tree", "file", 420, "x"]"#,
        r#"["absent/a", "file", 420, "x"]"#,
        r#"["tree/a", "file", 4096, "x"]"#,
        r#"["tree/a", "file", null, "x"]"#,
        r#"["tree/a", "door", 420, null]"#,
        r#"["tree/a", "file", 420, "x", 1]"#,
        r#"["tree/a", "file", 420, {"repeat": "ab", "times": 18446744073709551615}]"#,
        r#"["tree/a", "file", 420, {"repeat": "a", "times": 2097153}]"#,
        r#"["tree/a", "file", 420, "\u0100"]"#,
        r#"["", "file", 420, "x"]"#,
        r#"["tree/a\u0000b", "file", 420, "x"]"#,
        r#"["tree/l", "link", null, ""]"#,
        r#"["tree/l", "link", null, "a\u0000b"]"#,
    ] {
        let tree = parsed_json(&format!("[{valid}, {later}]"));
        assert!(tree_entries(&tree).is_err(), "{later}");
    }
    let wide = r#"{"repeat": "a", "times": 2097152}"#;
    let over = parsed_json(&format!(
        "[{valid}, [\"tree/a\", \"file\", 420, {wide}], [\"tree/b\", \"file\", 420, {wide}], \
         [\"tree/c\", \"file\", 420, \"x\"]]"
    ));
    assert!(
        tree_entries(&over).is_err(),
        "a tree past {TREE_BYTES} bytes"
    );
    let exact = parsed_json(&format!(
        "[{valid}, [\"tree/a\", \"file\", 420, {wide}], [\"tree/b\", \"file\", 420, {wide}]]"
    ));
    let taken = tree_entries(&exact).expect("a tree of exactly the bound is taken");
    let held: usize = taken
        .iter()
        .map(|entry| match &entry.kind {
            Kind::File(_, bytes) => bytes.len(),
            _ => 0,
        })
        .sum();
    assert_eq!(held, TREE_BYTES);
    let pairs = [
        r#"["tree/a", "file", 420, "x"], ["tree/a", "socket", null, null]"#,
        r#"["tree/s", "file", 420, "x"], ["tree/sock", "socket", null, null]"#,
        r#"["tree/l", "link", null, ".."], ["tree/l/a", "file", 420, "x"]"#,
    ];
    for pair in pairs {
        let tree = parsed_json(&format!("[{valid}, {pair}]"));
        assert!(tree_entries(&tree).is_err(), "{pair}");
    }
    let control = parsed_json(&format!(
        "[{valid}, {}]",
        [
            r#"["tree/s", "socket", 0, null]"#,
            r#"["tree/l", "link", null, "../outside"]"#,
            r#"["tree/big", "file", 0, {"repeat": "a", "times": 2097152}]"#,
            r#"["tree/f", "fifo", 384, null]"#,
        ]
        .join(", ")
    ));
    let entries = tree_entries(&control).expect("the control tree reads");
    assert_eq!(entries.len(), 5);
}
