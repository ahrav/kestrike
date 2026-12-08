//! The subject list check uses one Git child's index listing, the list's bytes and the census of
//! tracked `.rs` files, each read from a tree.
//!
//! The reader opens each file once in nonblocking mode, checks that the descriptor refers to a
//! regular file, and reads from that descriptor until EOF. The open follows a symlink at the final
//! path component. The Git child starts in the tree root with the caller's environment minus all
//! `GIT_` variables, under `crate::restart::bounded` with a limit of [`LIMIT`].

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::mpsc;
use std::time::Duration;

use kestrike_tools::json::Value;
use kestrike_tools::text::Text;

use super::rule::{self, PROOF, Reading, SUBJECTS, UNLISTED};

const LIMIT: Duration = Duration::from_secs(120);

type Reader<'a> = dyn FnMut(&mut File, &mut [u8]) -> io::Result<usize> + 'a;

fn plain(file: &mut File, buffer: &mut [u8]) -> io::Result<usize> {
    file.read(buffer)
}

/// Each name identifies a tracked path as Git lists it.
#[derive(Debug)]
enum Refusal {
    /// Git's listing exited with a failure: its status and standard error.
    Listing(String),
    /// One of the two sentences of the index: [`rule::STRAY`] or [`UNLISTED`].
    Index(&'static str),
    NotOpened(Vec<u8>, io::Error),
    NotRegular(Vec<u8>),
    NotWhole(Vec<u8>, io::Error),
    /// If UTF-8 decoding fails, the message includes the list's path and the decoding error.
    NotUtf8(String),
    /// The tracked file mentions the proof attribute's path only outside lines that spell the
    /// attribute as the list's rule reads it.
    Unread(Vec<u8>),
}

fn shown(name: &[u8]) -> String {
    Text::from_os(OsStr::from_bytes(name)).repr()
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Listing(said) | Self::NotUtf8(said) => f.write_str(said),
            Self::Index(said) => f.write_str(said),
            Self::NotOpened(name, error) => {
                write!(f, "the tracked name {} is not opened: {error}", shown(name))
            }
            Self::NotRegular(name) => {
                write!(f, "the tracked name {} is no regular file", shown(name))
            }
            Self::NotWhole(name, error) => {
                write!(
                    f,
                    "the tracked name {} is not read whole: {error}",
                    shown(name)
                )
            }
            Self::Unread(name) => write!(
                f,
                "the tracked name {} names {PROOF} on no line that spells it `#[{PROOF}` or \
                 `#[cfg_attr(kani, {PROOF}`, the two spellings the list's rule reads",
                shown(name)
            ),
        }
    }
}

/// `regular_bytes` collects bytes from the regular file at `path` until `read` returns `Ok(0)`;
/// `regular_bytes` retries `ErrorKind::Interrupted`. `name` is the entry's tracked name.
///
/// # Errors
///
/// `regular_bytes` returns `NotOpened` if opening the file or reading its metadata fails,
/// `NotRegular` for a nonregular file, and `NotWhole` for a failed read other than
/// `Interrupted`, including `WouldBlock`.
fn regular_bytes(path: &Path, name: &[u8], read: &mut Reader<'_>) -> Result<Vec<u8>, Refusal> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path);
    let mut file = opened.map_err(|error| Refusal::NotOpened(name.to_vec(), error))?;
    let status = file
        .metadata()
        .map_err(|error| Refusal::NotOpened(name.to_vec(), error))?;
    if !status.is_file() {
        return Err(Refusal::NotRegular(name.to_vec()));
    }
    let mut bytes = Vec::new();
    let mut chunk = vec![0_u8; 1 << 16];
    loop {
        match read(&mut file, &mut chunk) {
            Ok(0) => return Ok(bytes),
            Ok(count) => bytes.extend_from_slice(&chunk[..count]),
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(Refusal::NotWhole(name.to_vec(), error)),
        }
    }
}

/// `list_text` decodes the list's bytes under `top` as strict UTF-8, keeping each line end and a
/// byte order mark.
fn list_text(top: &Path) -> Result<String, Refusal> {
    let path = top.join(SUBJECTS);
    let bytes = regular_bytes(&path, SUBJECTS.as_bytes(), &mut plain)?;
    String::from_utf8(bytes).map_err(|error| {
        let said = format!("{} is not UTF-8: {}", path.display(), error.utf8_error());
        Refusal::NotUtf8(said)
    })
}

/// `census` returns `Text::from_os` names for `.rs` files in `names` under `top` whose contents
/// [`rule::reading`] classifies as `Harness` after lossy UTF-8 decoding. `census` skips entries
/// when [`regular_bytes`] returns `NotOpened` with `NotFound` or `NotADirectory`.
///
/// # Errors
///
/// `census` propagates the first other refusal from [`regular_bytes`] and returns `Unread` for a
/// text [`rule::reading`] classifies as `Unread`.
fn census(top: &Path, names: &[Vec<u8>], read: &mut Reader<'_>) -> Result<BTreeSet<Text>, Refusal> {
    let mut found = BTreeSet::new();
    for name in names.iter().filter(|name| name.ends_with(b".rs")) {
        let bytes = match regular_bytes(&top.join(OsStr::from_bytes(name)), name, read) {
            Err(Refusal::NotOpened(_, error))
                if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) =>
            {
                continue;
            }
            bytes => bytes?,
        };
        match rule::reading(&String::from_utf8_lossy(&bytes)) {
            Reading::Harness => {
                found.insert(Text::from_os(OsStr::from_bytes(name)));
            }
            Reading::Unread => return Err(Refusal::Unread(name.clone())),
            Reading::Plain => {}
        }
    }
    Ok(found)
}

/// `listing` gives the standard output of `git ls-files -s --debug -z`, started in `top`.
///
/// # Errors
///
/// `listing` returns `Listing` where Git exits with a failure.
///
/// # Panics
///
/// `listing` propagates panics from `crate::restart::bounded`, including when Git exceeds
/// [`LIMIT`].
fn listing(top: &Path, environment: &[(OsString, OsString)]) -> Result<Vec<u8>, Refusal> {
    let mut git = Command::new("git");
    git.args(["ls-files", "-s", "--debug", "-z"])
        .current_dir(top)
        .env_clear()
        .envs(
            environment
                .iter()
                .filter(|(name, _)| !name.as_bytes().starts_with(b"GIT_"))
                .cloned(),
        );
    let listed = crate::restart::bounded(git, LIMIT);
    if !listed.status.success() {
        let said = String::from_utf8_lossy(&listed.stderr);
        return Err(Refusal::Listing(format!(
            "git ls-files: {}: {said}",
            listed.status
        )));
    }
    Ok(listed.stdout)
}

struct Inputs {
    text: String,
    harness_files: BTreeSet<Text>,
    tracked: BTreeSet<Text>,
}

impl Inputs {
    fn faults(&self) -> Vec<Text> {
        rule::faults(&self.text, &self.harness_files, &self.tracked)
    }
}

/// `inputs` takes tracked names from `listed`, Git's index listing, and reads file contents under
/// `top`. `inputs` skips entries marked by `git add -N` when building `tracked` and selecting
/// files for `census`. The census reads through `read`.
///
/// # Errors
///
/// `inputs` returns `Index` if [`rule::entries`] rejects `listed` or if the retained entries lack
/// a stage-0 entry for `SUBJECTS` with a mode starting with `100`. `inputs` propagates errors from
/// [`list_text`] and [`census`].
fn inputs(top: &Path, listed: &[u8], read: &mut Reader<'_>) -> Result<Inputs, Refusal> {
    let entries = rule::entries(listed).map_err(Refusal::Index)?;
    let kept: Vec<&rule::Entry> = entries
        .iter()
        .filter(|entry| !entry.intent_to_add)
        .collect();
    if !kept.iter().any(|entry| {
        entry.name == SUBJECTS.as_bytes() && entry.mode.starts_with(b"100") && entry.stage == b'0'
    }) {
        return Err(Refusal::Index(UNLISTED));
    }
    let names: Vec<Vec<u8>> = kept.iter().map(|entry| entry.name.clone()).collect();
    let tracked = names
        .iter()
        .map(|name| Text::from_os(OsStr::from_bytes(name)));
    let tracked = tracked.collect();
    let text = list_text(top)?;
    let harness_files = census(top, &names, read)?;
    Ok(Inputs {
        text,
        harness_files,
        tracked,
    })
}

/// `top` returns the root of the checkout used to build the test executable.
fn top() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_subject_list_keys_each_harness_file_and_names_only_tracked_files() {
    let top = top();
    let environment: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let listed = listing(&top, &environment).unwrap_or_else(|refusal| panic!("{refusal}"));
    let read = inputs(&top, &listed, &mut plain).unwrap_or_else(|refusal| panic!("{refusal}"));
    assert!(
        !read.harness_files.is_empty(),
        "the census finds harness files"
    );
    assert_eq!(read.faults(), Vec::<Text>::new());
}

/// `Scratch` creates a uniquely named mode-0700 directory under the cases' scratch root. `Drop`
/// removes that directory and its contents.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let root = crate::scratch_support::scratch_root();
        let made = kestrike_tools::temp_dir::make_temp_dir("kani-subjects-", root);
        Self(made.expect("the scratch directory is made"))
    }

    fn write(&self, name: &[u8], bytes: &[u8]) {
        let path = self.0.join(OsStr::from_bytes(name));
        fs::write(&path, bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let removed = fs::remove_dir_all(&self.0);
        if !std::thread::panicking() {
            removed.expect("the case's scratch directory is removed");
        }
    }
}

fn fifo(path: &Path) {
    let named = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("a path");
    // SAFETY: `mkfifo` reads the NUL-terminated `named`, which outlives the call.
    let made = unsafe { libc::mkfifo(named.as_ptr(), 0o600) };
    assert_eq!(
        made,
        0,
        "{}: {}",
        path.display(),
        io::Error::last_os_error()
    );
}

/// `promptly` runs `work` on a separate thread and panics if it receives no result within five
/// seconds. The timeout bounds the wait when a FIFO reader blocks until a writer connects.
fn promptly<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> T {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || send.send(work()));
    receive
        .recv_timeout(Duration::from_secs(5))
        .expect("the read ends within five seconds")
}

/// Each case gets a repository containing the committed files `a.txt`, the empty `e.txt`, and
/// `d/x.txt`. The fixture filters inherited `GIT_` variables and sets `HOME` and
/// `XDG_CONFIG_HOME` under the scratch directory. It sets `GIT_CONFIG_GLOBAL=/dev/null`,
/// `GIT_CONFIG_NOSYSTEM=1`, `GIT_ATTR_NOSYSTEM=1` and `GIT_TEMPLATE_DIR` to the empty string, and
/// [`Repository::run`] adds `commit.gpgsign=false` and `core.hooksPath=/dev/null`.
struct Repository {
    _scratch: Scratch,
    top: PathBuf,
    environment: Vec<(OsString, OsString)>,
}

impl Repository {
    fn new() -> Self {
        let scratch = Scratch::new();
        let top = scratch.0.join("repo");
        let home = scratch.0.join("home");
        for directory in [&top, &top.join("d"), &home] {
            fs::create_dir(directory).expect("the directory is made");
        }
        let mut environment: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(name, _)| !name.as_bytes().starts_with(b"GIT_"))
            .collect();
        set(
            &mut environment,
            [
                ("GIT_CONFIG_GLOBAL", OsString::from("/dev/null")),
                ("GIT_CONFIG_NOSYSTEM", OsString::from("1")),
                ("GIT_TEMPLATE_DIR", OsString::new()),
                ("GIT_ATTR_NOSYSTEM", OsString::from("1")),
                ("HOME", home.clone().into_os_string()),
                ("XDG_CONFIG_HOME", home.join(".config").into_os_string()),
            ],
        );
        let repository = Self {
            _scratch: scratch,
            top,
            environment,
        };
        repository.git(&["init", "-q"]);
        repository.git(&["config", "user.email", "test@example.invalid"]);
        repository.git(&["config", "user.name", "test"]);
        for (name, bytes) in [("a.txt", &b"a\n"[..]), ("e.txt", b""), ("d/x.txt", b"x\n")] {
            repository.write(name.as_bytes(), bytes);
        }
        repository.git(&["add", "."]);
        repository.git(&["commit", "-qm", "a"]);
        repository
    }

    fn path(&self, name: &[u8]) -> PathBuf {
        self.top.join(OsStr::from_bytes(name))
    }

    fn write(&self, name: &[u8], bytes: &[u8]) {
        let path = self.path(name);
        fs::write(&path, bytes).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    }

    fn run(&self, args: &[&str]) -> Output {
        let mut git = Command::new("git");
        git.args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .current_dir(&self.top)
        .env_clear()
        .envs(self.environment.iter().cloned());
        crate::restart::bounded(git, LIMIT)
    }

    fn git(&self, args: &[&str]) -> String {
        let output = self.run(args);
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn inputs(&self) -> Result<Inputs, Refusal> {
        inputs(
            &self.top,
            &listing(&self.top, &self.environment)?,
            &mut plain,
        )
    }
}

fn refused(read: Result<Inputs, Refusal>) -> String {
    match read {
        Ok(read) => panic!("the inputs read, with the text {:?}", read.text),
        Err(refusal) => refusal.to_string(),
    }
}

fn listed_name(name: &[u8]) -> Text {
    Text::from_os(OsStr::from_bytes(name))
}

/// The returned list yields no faults for the harness file `./here \xff.rs`.
fn passing() -> String {
    let mut table = kestrike_tools::json::Object::new();
    table.insert(listed_name(b"./here \xff.rs"), Value::Array(Vec::new()));
    let mut list = kestrike_tools::json::Object::new();
    list.insert("harnesses", Value::Object(table));
    rule::written(&Value::Object(list))
}

/// The inputs hold the list's bytes from the work tree, a tracked file the work tree lacks and a
/// name outside UTF-8, and leave out an entry `git add -N` made. The list as a FIFO or a
/// directory causes `inputs` to refuse the read. A conflict, removal from the index, addition with
/// `git add -N`, or a link entry also causes `inputs` to refuse the read. The listing parser
/// rejects extra bytes between records but accepts the record alone.
#[test]
fn the_subject_inputs_keep_the_list_bytes_and_a_tracked_file_the_work_tree_lacks() {
    let repository = Repository::new();
    let list = SUBJECTS.as_bytes();
    fs::create_dir_all(repository.path(b"verification/kani")).expect("the directory is made");
    repository.write(list, b"{\r\n \"harnesses\": {}\r\n}\r\n");
    let harness = format!("#[{PROOF}]\n");
    for name in [&b"gone.rs"[..], b"here \xff.rs"] {
        repository.write(name, harness.as_bytes());
    }
    repository.git(&["add", "."]);
    let staged = repository.git(&["ls-files", "-s", SUBJECTS]);
    assert_eq!(
        staged.split_whitespace().nth(1),
        Some(
            repository
                .git(&["hash-object", "--no-filters", SUBJECTS])
                .trim()
        ),
        "the index holds other bytes than the list's"
    );
    fs::remove_file(repository.path(b"gone.rs")).expect("the file is removed");
    repository.write(list, b"{\r\n \"harnesses\": {}\r\n}\n");
    repository.write(b"promised.rs", harness.as_bytes());
    repository.git(&["add", "-N", "promised.rs"]);
    let read = repository
        .inputs()
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(read.text, "{\r\n \"harnesses\": {}\r\n}\n");
    let odd = listed_name(b"here \xff.rs");
    assert_eq!(read.harness_files, BTreeSet::from([odd.clone()]));
    let mut tracked: BTreeSet<Text> = ["a.txt", "e.txt", "d/x.txt", "gone.rs", SUBJECTS]
        .into_iter()
        .map(Text::from)
        .collect();
    tracked.insert(odd);
    assert_eq!(read.tracked, tracked);
    repository.git(&["rm", "-q", "--cached", "promised.rs"]);
    fs::remove_file(repository.path(b"promised.rs")).expect("the file is removed");
    let passing = passing();
    repository.write(list, passing.as_bytes());
    assert_eq!(
        repository.inputs().map(|read| read.faults()).ok(),
        Some(Vec::new())
    );
    repository.write(list, ("\u{feff}".to_owned() + &passing).as_bytes());
    let read = repository
        .inputs()
        .unwrap_or_else(|refusal| panic!("{refusal}"));
    assert_eq!(read.faults(), [rule::NO_JSON]);
    let path = repository.path(list);
    let irregular = format!("the tracked name '{SUBJECTS}' is no regular file");
    fs::remove_file(&path).expect("the list is removed");
    fifo(&path);
    let (top, environment) = (repository.top.clone(), repository.environment.clone());
    let listed = listing(&top, &environment).unwrap_or_else(|refusal| panic!("{refusal}"));
    let read = promptly(move || {
        inputs(&top, &listed, &mut plain)
            .map(|_| ())
            .map_err(|refusal| refusal.to_string())
    });
    assert_eq!(read, Err(irregular.clone()));
    fs::remove_file(&path).expect("the FIFO is removed");
    fs::create_dir(&path).expect("the directory is made");
    assert_eq!(refused(repository.inputs()), irregular);
    fs::remove_dir(&path).expect("the directory is removed");
    repository.git(&["commit", "-qm", "list"]);
    repository.git(&["checkout", "-q", "-b", "other"]);
    repository.write(list, passing.as_bytes());
    repository.git(&["add", SUBJECTS]);
    repository.git(&["commit", "-qm", "other"]);
    repository.git(&["checkout", "-q", "-"]);
    repository.git(&["rm", "-q", SUBJECTS]);
    repository.git(&["commit", "-qm", "removed"]);
    assert!(!repository.run(&["merge", "-q", "other"]).status.success());
    let unmerged = repository.git(&["ls-files", "-u", SUBJECTS]);
    let stages: Vec<&str> = unmerged
        .lines()
        .filter_map(|line| line.split_whitespace().nth(2))
        .collect();
    assert_eq!(stages, ["1", "3"]);
    assert_eq!(fs::read_to_string(&path).ok(), Some(passing.clone()));
    assert_eq!(refused(repository.inputs()), UNLISTED);
    repository.git(&["rm", "-q", "--cached", SUBJECTS]);
    assert_eq!(refused(repository.inputs()), UNLISTED);
    repository.git(&["add", "-N", SUBJECTS]);
    let entry = repository.git(&["ls-files", "-s", SUBJECTS]);
    assert!(
        entry.starts_with("100644 ") && entry.contains(" 0\t"),
        "{entry:?}"
    );
    assert_eq!(fs::read_to_string(&path).ok(), Some(passing.clone()));
    assert_eq!(refused(repository.inputs()), UNLISTED);
    fs::rename(&path, repository.path(b"list.json")).expect("the list is moved");
    std::os::unix::fs::symlink("../../list.json", &path).expect("the link is made");
    repository.git(&["add", "."]);
    let linked = repository.run(&["ls-files", "-s", "--debug", "-z", SUBJECTS]);
    let linked = rule::entries(&linked.stdout).expect("the listing reads");
    assert!(
        matches!(&linked[..], [entry] if entry.mode == b"120000" && entry.stage == b'0' && !entry.intent_to_add),
        "{linked:?}"
    );
    assert_eq!(refused(repository.inputs()), UNLISTED);
    let mut record = b"100644 0a 0\t".to_vec();
    record.extend_from_slice(list);
    record.extend_from_slice(
        b"\0  ctime: 0:0\n  mtime: 0:0\n  dev: 0\tino: 0\n  uid: 0\tgid: 0\n  size: 0\tflags: 0\n",
    );
    let read = inputs(&repository.top, &record, &mut plain);
    assert_eq!(read.map(|read| read.text).ok(), Some(passing));
    let stray = [&record[..], b"stray\n", &record[..]].concat();
    assert_eq!(
        refused(inputs(&repository.top, &stray, &mut plain)),
        rule::STRAY
    );
}

/// `GIT_DIR`, `GIT_INDEX_FILE` and `GIT_CONFIG` name a second repository, a configuration pair
/// points to an ignore file containing `*` and `Cargo.lock`, and `GIT_CONFIG_PARAMETERS` sets
/// `core.autocrlf=true`. `listing` preserves the second repository's configuration, index,
/// `HEAD`, and refs. With the same environment, `git ls-files -z` lists `kept.txt` from the
/// second repository. `GIT_CONFIG_COUNT=2` without a second key makes that Git fail and leaves
/// `listing` able to return the listing from `top`. A `git config` write under the planted
/// variables changes the state the case compares.
#[test]
fn the_listing_stands_apart_from_a_repository_the_environment_names() {
    let other = Repository::new();
    other.write(b"kept.txt", b"k\n");
    other.git(&["add", "."]);
    other.git(&["commit", "-qm", "k"]);
    let dot = other.top.join(".git");
    let state = || {
        let mut held: Vec<Vec<u8>> = ["config", "index", "HEAD"]
            .iter()
            .map(|name| fs::read(dot.join(name)).expect("the file reads"))
            .collect();
        held.push(other.git(&["for-each-ref"]).into_bytes());
        held
    };
    let before = state();
    let ignoring = Scratch::new();
    for directory in ["git", ".config/git"] {
        fs::create_dir_all(ignoring.0.join(directory)).expect("the directory is made");
        ignoring.write(format!("{directory}/ignore").as_bytes(), b"*\nCargo.lock\n");
        ignoring.write(format!("{directory}/attributes").as_bytes(), b"* text\n");
    }
    let tree = Repository::new();
    fs::create_dir_all(tree.path(b"verification/kani")).expect("the directory is made");
    let mut list = kestrike_tools::json::Object::new();
    list.insert(
        "harnesses",
        Value::Object(kestrike_tools::json::Object::new()),
    );
    tree.write(
        SUBJECTS.as_bytes(),
        rule::written(&Value::Object(list)).as_bytes(),
    );
    tree.git(&["add", "."]);
    let mut planted = tree.environment.clone();
    set(
        &mut planted,
        [
            ("GIT_DIR", dot.clone().into_os_string()),
            ("GIT_INDEX_FILE", dot.join("index").into_os_string()),
            ("GIT_CONFIG", dot.join("config").into_os_string()),
            ("GIT_CONFIG_COUNT", OsString::from("1")),
            ("GIT_CONFIG_KEY_0", OsString::from("core.excludesFile")),
            (
                "GIT_CONFIG_VALUE_0",
                ignoring.0.join("git/ignore").into_os_string(),
            ),
            (
                "GIT_CONFIG_PARAMETERS",
                OsString::from("'core.autocrlf=true'"),
            ),
            ("XDG_CONFIG_HOME", ignoring.0.clone().into_os_string()),
            ("HOME", ignoring.0.clone().into_os_string()),
        ],
    );
    let listed = listing(&tree.top, &planted).unwrap_or_else(|refusal| panic!("{refusal}"));
    let read = inputs(&tree.top, &listed, &mut plain).unwrap_or_else(|refusal| panic!("{refusal}"));
    let tracked: BTreeSet<Text> = ["a.txt", "e.txt", "d/x.txt", SUBJECTS]
        .into_iter()
        .map(Text::from)
        .collect();
    assert_eq!(read.tracked, tracked);
    assert_eq!(read.faults(), Vec::<Text>::new());
    assert_eq!(state(), before);
    let kept = |args: &[&str], environment: &[(OsString, OsString)]| {
        let mut kept = Command::new("git");
        kept.args(args)
            .current_dir(&tree.top)
            .env_clear()
            .envs(environment.iter().cloned());
        crate::restart::bounded(kept, LIMIT)
    };
    let listed = kept(&["ls-files", "-z"], &planted);
    assert!(
        listed.status.success(),
        "{}",
        String::from_utf8_lossy(&listed.stderr)
    );
    assert!(
        listed
            .stdout
            .split(|&byte| byte == 0)
            .any(|name| name == b"kept.txt")
    );
    let mut unkeyed = planted.clone();
    set(&mut unkeyed, [("GIT_CONFIG_COUNT", OsString::from("2"))]);
    assert!(listing(&tree.top, &unkeyed).is_ok());
    assert!(!kept(&["ls-files", "-z"], &unkeyed).status.success());
    let written = kept(&["config", "kani.planted", "yes"], &planted);
    assert!(
        written.status.success(),
        "{}",
        String::from_utf8_lossy(&written.stderr)
    );
    assert_ne!(state(), before);
}

fn set<const N: usize>(environment: &mut Vec<(OsString, OsString)>, pairs: [(&str, OsString); N]) {
    for (name, value) in pairs {
        environment.retain(|(held, _)| held != name);
        environment.push((OsString::from(name), value));
    }
}

#[test]
fn a_failed_listing_is_refused_with_git_s_words() {
    let scratch = Scratch::new();
    scratch.write(b".git", b"gitdir: /nonexistent/kani-subjects\n");
    let environment: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    match listing(&scratch.0, &environment) {
        Err(refusal @ Refusal::Listing(_)) => {
            assert!(
                refusal.to_string().starts_with("git ls-files: "),
                "{refusal}"
            );
        }
        other => panic!("the listing reads: {other:?}"),
    }
}

fn proof_text(line: &str) -> String {
    line.replace("{}", PROOF)
}

fn census_refusal(top: &Path, name: &[u8], read: &mut Reader<'_>) -> Refusal {
    match census(top, &[name.to_vec()], read) {
        Ok(found) => panic!("{} reads as {found:?}", shown(name)),
        Err(refusal) => refusal,
    }
}

/// `census` selects six files, including matches inside a string and a comment; two files contain
/// the same attribute line. `census` returns `Refusal::Unread` for a negated or compound
/// `cfg_attr` condition, a match after `kani::unwind(8)`, an imported `proof`, or a prose mention
/// of `PROOF`, and for a tab after `cfg_attr(kani,` or on either side of `::` in the attribute's
/// path. A line break between `kani` and `::proof` makes `census` treat the line-broken attribute
/// as `Reading::Plain`. `census` returns `Refusal::NotOpened` for a symlink loop, rejects
/// directories and FIFOs with `.rs` names and opens the FIFO in nonblocking mode. `census` reads
/// the entire file across eight-byte reads and retries reads that return
/// `ErrorKind::Interrupted`. `census` reports `WouldBlock` whether the first read fails or an
/// earlier read returned bytes.
#[test]
fn the_harness_census_takes_each_tracked_rust_file_whose_text_holds_the_attribute() {
    let scratch = Scratch::new();
    let texts: [(&[u8], &str); 9] = [
        (b"a.rs", "#[{}]\n"),
        (b"b.rs", "#[cfg_attr(kani,{})]\n"),
        (b"c.rs", "\"#[cfg_attr(kani,   {})]\"\n"),
        (b"e.txt", "#[{}]\n"),
        (b"untracked.rs", "#[{}]\n"),
        (b"f.rs", "// #[{}]\n"),
        (b"g.rs", "#[{}_for_contract(f)]\n"),
        (b"\xc3\xa9\xff.rs", "#[{}]\n"),
        (b"plain.rs", "fn proof() -> u8 { 0 }\n"),
    ];
    for (name, line) in texts {
        scratch.write(name, proof_text(line).as_bytes());
    }
    let mut names: Vec<Vec<u8>> = texts
        .iter()
        .map(|(name, _)| name.to_vec())
        .filter(|name| name != b"untracked.rs")
        .collect();
    names.extend([b"gone.rs".to_vec(), b"e.txt/x.rs".to_vec()]);
    let found =
        census(&scratch.0, &names, &mut plain).unwrap_or_else(|refusal| panic!("{refusal}"));
    let taken: BTreeSet<Text> = [
        &b"a.rs"[..],
        b"b.rs",
        b"c.rs",
        b"f.rs",
        b"g.rs",
        b"\xc3\xa9\xff.rs",
    ]
    .into_iter()
    .map(listed_name)
    .collect();
    assert_eq!(found, taken);
    for (name, text) in [
        ("negated.rs", proof_text("#[cfg_attr(not(kani), {})]\n")),
        (
            "second.rs",
            proof_text("#[cfg_attr(kani, kani::unwind(8), {})]\n"),
        ),
        (
            "compound.rs",
            proof_text("#[cfg_attr(all(kani, test), {})]\n"),
        ),
        (
            "imported.rs",
            "use kani {} proof;\n#[proof]\nfn f() {}\n".replacen("{}", "::", 1),
        ),
        ("named.rs", proof_text("// A harness carries {}.\n")),
        ("tabbed.rs", proof_text("#[cfg_attr(kani,\t{})]\n")),
        ("blanks.rs", "// kani\t{}\tproof\n".replacen("{}", "::", 1)),
    ] {
        scratch.write(name.as_bytes(), text.as_bytes());
        let refusal = census_refusal(&scratch.0, name.as_bytes(), &mut plain);
        assert!(
            matches!(&refusal, Refusal::Unread(held) if held == name.as_bytes()),
            "{refusal}"
        );
        let said = format!("the tracked name '{name}' names {PROOF} on no line that spells it");
        assert!(refusal.to_string().starts_with(&said), "{refusal}");
    }
    let broken = format!("kani\n{}proof\n", "::");
    scratch.write(b"broken.rs", broken.as_bytes());
    let found = census(&scratch.0, &[b"broken.rs".to_vec()], &mut plain);
    assert_eq!(found.ok(), Some(BTreeSet::new()));
    std::os::unix::fs::symlink("loop.rs", scratch.0.join("loop.rs")).expect("the link is made");
    let refusal = census_refusal(&scratch.0, b"loop.rs", &mut plain);
    assert!(
        matches!(&refusal, Refusal::NotOpened(_, error) if error.raw_os_error() == Some(libc::ELOOP)),
        "{refusal}"
    );
    let said = "the tracked name 'loop.rs' is not opened: ";
    assert!(refusal.to_string().starts_with(said), "{refusal}");
    fs::create_dir(scratch.0.join("dir.rs")).expect("the directory is made");
    let refusal = census_refusal(&scratch.0, b"dir.rs", &mut plain);
    assert_eq!(
        refusal.to_string(),
        "the tracked name 'dir.rs' is no regular file"
    );
    fifo(&scratch.0.join("pipe.rs"));
    let top = scratch.0.clone();
    let refusal = promptly(move || census_refusal(&top, b"pipe.rs", &mut plain).to_string());
    assert_eq!(refusal, "the tracked name 'pipe.rs' is no regular file");
    scratch.write(b"late.rs", proof_text("fn f() {}\n#[{}]\n").as_bytes());
    let mut reads = 0;
    let mut short = |file: &mut File, buffer: &mut [u8]| {
        reads += 1;
        let end = buffer.len().min(8);
        file.read(&mut buffer[..end])
    };
    let found = census(&scratch.0, &[b"late.rs".to_vec()], &mut short);
    assert_eq!(found.ok(), Some(BTreeSet::from([Text::from("late.rs")])));
    assert!(reads > 3, "{reads}");
    let mut interrupted = false;
    let mut once = |file: &mut File, buffer: &mut [u8]| {
        if !interrupted {
            interrupted = true;
            return Err(io::Error::from(ErrorKind::Interrupted));
        }
        file.read(buffer)
    };
    let found = census(&scratch.0, &[b"late.rs".to_vec()], &mut once);
    assert_eq!(found.ok(), Some(BTreeSet::from([Text::from("late.rs")])));
    for blocks_at in [1, 2] {
        let mut calls = 0;
        let mut blocking = |file: &mut File, buffer: &mut [u8]| {
            calls += 1;
            if calls == blocks_at {
                return Err(io::Error::new(
                    ErrorKind::WouldBlock,
                    "the read would block",
                ));
            }
            file.read(buffer)
        };
        let refusal = census_refusal(&scratch.0, b"a.rs", &mut blocking);
        let said = "the tracked name 'a.rs' is not read whole: ";
        assert!(refusal.to_string().starts_with(said), "{refusal}");
        assert!(
            matches!(&refusal, Refusal::NotWhole(_, error) if error.kind() == ErrorKind::WouldBlock),
            "{refusal}"
        );
    }
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("a hexadecimal byte"))
        .collect()
}

#[test]
fn a_list_read_back_from_a_file_keeps_its_bytes_and_its_faults() {
    let scratch = Scratch::new();
    fs::create_dir_all(scratch.0.join("verification/kani")).expect("the directory is made");
    let mut read = 0;
    for row in rule::rows()
        .iter()
        .filter(|row| rule::member(row, "bytes").is_some())
    {
        let name = rule::string(row, "name");
        scratch.write(
            SUBJECTS.as_bytes(),
            &unhex(rule::utf8(rule::string(row, "bytes"))),
        );
        if rule::member(row, "refusal").is_some() {
            let words = format!("<root>/{SUBJECTS} is not UTF-8: ");
            let recorded = rule::utf8(rule::string(row, "refusal"));
            assert!(recorded.starts_with(&words), "{recorded}");
            let said = list_text(&scratch.0).map_err(|refusal| refusal.to_string());
            let words = format!("{}/{SUBJECTS} is not UTF-8: ", scratch.0.display());
            assert!(
                said.as_ref().is_err_and(|said| said.starts_with(&words)),
                "{said:?}"
            );
        } else {
            let text = list_text(&scratch.0).unwrap_or_else(|refusal| panic!("{refusal}"));
            assert_eq!(text, rule::utf8(rule::string(row, "text")), "{name:?}");
            let harness: BTreeSet<Text> = rule::strings(row, "harness_files").into_iter().collect();
            let tracked: BTreeSet<Text> = rule::strings(row, "tracked").into_iter().collect();
            assert_eq!(
                rule::faults(&text, &harness, &tracked),
                rule::strings(row, "faults"),
                "{name:?}"
            );
        }
        read += 1;
    }
    assert_eq!(read, 5);
}

/// `held_block` cuts from `script` the lines from the one line that starts with `head` through each
/// following line that is blank or indented deeper than `head`, trailing blank lines dropped, and
/// gives `None` where no line starts with `head`.
///
/// # Panics
///
/// `held_block` panics where two lines start with `head`.
fn held_block(script: &str, head: &str) -> Option<String> {
    let lines: Vec<&str> = script.split('\n').collect();
    let starts: Vec<usize> = (0..lines.len())
        .filter(|&at| lines[at].starts_with(head))
        .collect();
    assert!(starts.len() <= 1, "{head:?} starts the lines {starts:?}");
    let start = *starts.first()?;
    let mut end = start + 1;
    while end < lines.len() && (lines[end].trim().is_empty() || depth(lines[end]) > depth(head)) {
        end += 1;
    }
    while end > start + 1 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    Some(lines[start..end].join("\n"))
}

fn depth(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

fn held_digest(texts: &[&str]) -> String {
    let bytes: Vec<u8> = texts
        .iter()
        .flat_map(|text| text.bytes().chain(*b"\n"))
        .collect();
    kestrike_tools::python::hexdigest(&bytes)
}

/// `held_standing` is `Ok` where no held head starts a line of `script`, and where every held head
/// does and the digest of the texts cut there equals `recorded`.
///
/// # Errors
///
/// `held_standing` returns `Err` if only some held heads match or if all match and the extracted
/// texts give another digest.
fn held_standing(script: &str, held: &[(String, String)], recorded: &str) -> Result<(), String> {
    let standing: Vec<Option<String>> = held
        .iter()
        .map(|(head, _)| held_block(script, head))
        .collect();
    if standing.iter().all(Option::is_none) {
        return Ok(());
    }
    let Some(texts) = standing.into_iter().collect::<Option<Vec<String>>>() else {
        return Err("the script holds some held texts and lacks others".to_owned());
    };
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    match held_digest(&texts) {
        digest if digest == recorded => Ok(()),
        digest => Err(format!(
            "the held texts give {digest}, where {recorded} is recorded"
        )),
    }
}

#[test]
fn each_held_text_of_the_self_test_stands_as_recorded_or_has_left_it() {
    let held: Vec<(String, String)> = match rule::member(rule::head(), "held") {
        Some(Value::Array(items)) => items
            .iter()
            .map(|item| {
                let field = |key| rule::utf8(rule::string(item, key)).to_owned();
                (field("head"), field("text"))
            })
            .collect(),
        other => panic!("held is a list, not {other:?}"),
    };
    assert!(held.iter().any(|(head, _)| head == "def subject_faults("));
    let texts: Vec<&str> = held.iter().map(|(_, text)| text.as_str()).collect();
    let recorded = rule::utf8(rule::string(rule::head(), "held_sha256"));
    assert_eq!(held_digest(&texts), recorded);
    for (head, text) in &held {
        assert_eq!(held_block(text, head).as_ref(), Some(text), "{head:?}");
    }
    let whole = texts.join("\n\n\n");
    assert_eq!(held_standing(&whole, &held, recorded), Ok(()));
    assert_eq!(held_standing("", &held, recorded), Ok(()));
    let changed = whole.replacen("is no harness file", "is not a harness file", 1);
    assert_ne!(changed, whole);
    assert!(held_standing(&changed, &held, recorded).is_err());
    let short: Vec<&str> = texts
        .iter()
        .copied()
        .filter(|text| !text.starts_with("def subject_text("))
        .collect();
    assert_eq!(short.len() + 1, texts.len());
    assert!(held_standing(&short.join("\n\n\n"), &held, recorded).is_err());
    match fs::read_to_string(top().join("scripts/test-judge-kani.py")) {
        Ok(script) => assert_eq!(held_standing(&script, &held, recorded), Ok(())),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => panic!("scripts/test-judge-kani.py: {error}"),
    }
}
