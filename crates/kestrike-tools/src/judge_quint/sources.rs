//! [`sources`] checks that HEAD names the commit a Quint lane read, ahead of its scans and again
//! behind them, and that every file under [`BUILT`] matches that commit. The byte check hashes each
//! path's raw worktree bytes and compares the result with the blob ID for that path in the commit.

use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use sha1::Sha1;
use sha2::Sha256;

use super::models::MODELS;
use crate::environ::{self, Environ};
use crate::genmc::refusal::{Error, tool_failure};
use crate::git::{REPOSITORY_VARIABLES, git_spawned, is_object_id, without_pathspec_modes};
use crate::kani::top::{CEILING, LEVEL, below, ceiling};
use crate::ownership::PathError;
use crate::process::{Interrupt, captured_within, refuse_ignored_sigchld};
use crate::python::returncode;
use crate::red_green::tree::{
    EXECUTABLE, Entries, Entry, FILE, LINK, Malformed, SUBMODULE, blob_id, named_entries,
    tree_difference,
};
use crate::text::{Text, strip_str, text};

/// [`sources`] checks each of these checkout-relative pathspecs against the expected commit.
pub const BUILT: [&str; 20] = [
    "Cargo.toml",
    "crates/kestrike",
    "crates/spdk-sys",
    "crates/kestrike-tools",
    "crates/kept-threads",
    "crates/unit-test-attribute",
    "scripts/tool.sh",
    "Cargo.lock",
    ".cargo/config.toml",
    ".github/workflows/agent-checks.yml",
    "scripts/hardware-profiles.json",
    "scripts/recovery-package-lines.json",
    "scripts/test-inventory.json",
    "tla/Recovery.tla",
    "verification/obligations.json",
    "verification/pairs/model.pict",
    "verification/pairs/rows.tsv",
    MODELS,
    "tla/suffixAttempt",
    "tla/suffixClosed",
];

/// The path below the checkout's top that Cargo reads in place of `.cargo/config.toml`.
const UNBOUND_CONFIG: &str = ".cargo/config";

/// Each Git child of [`sources`] has 60 seconds to exit and close both streams, and a single built
/// file under another process's write lease has 60 seconds to open.
const GIT_LIMIT: Duration = Duration::from_secs(60);

/// In each listing Git ignores replace refs, bypasses the file system monitor, and matches paths
/// case-sensitively, so a worktree file `d/F` beside an index entry `d/f` lists on its own.
const LEAD: [&str; 5] = [
    "--no-replace-objects",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.ignoreCase=false",
];

const NAMED: &str = "the sources the Quint lane builds";

/// Under the C locale, `git show-ref --verify --hash HEAD` exits 128 with this one line on
/// standard error and leaves standard output empty when `HEAD` is unborn.
const UNRESOLVED: &[u8] = b"fatal: 'HEAD' - not a valid ref\n";

pub fn sources(top: &Path, revision: &OsStr, environ: &Environ) -> Result<(), Error> {
    sources_within(top, revision, environ, GIT_LIMIT)
}

/// The check reads, in order: HEAD, Git's status, the index tags, the commit's tree with the bytes
/// of each built file, and HEAD again. It refuses a HEAD that differs from `revision` at either
/// read, even when both commits have the same tree. The HEAD checks pass if HEAD names `revision`
/// at both reads, even if HEAD changes between them.
pub(super) fn sources_within(
    top: &Path,
    revision: &OsStr,
    environ: &Environ,
    limit: Duration,
) -> Result<(), Error> {
    let read = revision
        .to_str()
        .filter(|read| read.is_empty() || is_object_id(read))
        .ok_or_else(|| {
            tool_failure(format!(
                "--revision names no commit ID: {}",
                Text::from_os(revision).repr()
            ))
        })?;
    let own = own(environ);
    let git = Git::at(top, &own, limit)?;
    git.unmoved(read)?;
    match std::fs::symlink_metadata(top.join(UNBOUND_CONFIG)) {
        Ok(_) => {
            return Err(tool_failure(format!(
                "the tools' build would read {UNBOUND_CONFIG}, which the Quint identity leaves unbound"
            )));
        }
        Err(error) if missing(&error) => {}
        Err(error) => {
            return Err(tool_failure(format!(
                "{UNBOUND_CONFIG} could not be looked up: {error}"
            )));
        }
    }
    let status = [
        "status",
        "--porcelain",
        "-z",
        "--untracked-files=all",
        "--ignored=matching",
    ];
    let changed = git.listed(&status)?;
    if let Some(entry) = changed
        .split(|byte| *byte == 0)
        .find(|entry| !entry.is_empty())
    {
        return Err(tool_failure(format!(
            "{NAMED} differ from the commit: {}",
            shown(entry)
        )));
    }
    let tagged = git.listed(&["ls-files", "-v", "-z"])?;
    let skipped = tagged
        .split(|byte| *byte == 0)
        .find(|entry| !entry.is_empty() && !entry.starts_with(b"H "));
    if let Some(entry) = skipped {
        return Err(tool_failure(format!(
            "{NAMED} hold an index entry marked to be skipped: {}",
            shown(entry)
        )));
    }
    if let Some(path) = differing(top, &git.named(read)?, limit)? {
        return Err(tool_failure(format!(
            "{NAMED} differ from the commit's blobs: {}",
            shown(path.to_string().as_bytes())
        )));
    }
    git.unmoved(read)
}

/// `head` returns the commit ID named by `HEAD` at `top`, or an empty string for an unborn `HEAD`.
pub(super) fn head(top: &Path, environ: &Environ) -> Result<String, Error> {
    Git::at(top, &own(environ), GIT_LIMIT)?.head()
}

/// A Git child that starts in `own(environ)` reads the repository it finds from its `-C` directory.
pub(crate) fn own(environ: &Environ) -> Environ {
    let mut own = without_pathspec_modes(environ.clone());
    for name in REPOSITORY_VARIABLES {
        environ::remove(&mut own, name);
    }
    environ::set(&mut own, "GIT_NO_LAZY_FETCH", "1".into());
    environ::set(&mut own, "GIT_ALLOW_PROTOCOL", OsString::new());
    own
}

fn missing(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ENOTDIR))
}

fn unread(error: PathError) -> Error {
    tool_failure(format!(
        "{NAMED} could not be compared with the commit's blobs: {error}"
    ))
}

fn looked_up(path: &Path) -> Result<Option<fs::Metadata>, Error> {
    match fs::symlink_metadata(path) {
        Ok(status) => Ok(Some(status)),
        Err(error) if missing(&error) => Ok(None),
        Err(error) => Err(unread(PathError::new(path, error))),
    }
}

/// `differing` compares the worktree state at each path in [`BUILT`] with `named`, the commit's
/// entries keyed relative to `top`, and returns the first path that differs.
fn differing(top: &Path, named: &Entries, limit: Duration) -> Result<Option<Text>, Error> {
    for built in BUILT {
        let full = top.join(built);
        let path = Text::from(built);
        if let Some(entry) = named.get(&path) {
            if blob_differs(&full, entry, limit)
                .map_err(|error| unread(PathError::new(&full, error)))?
            {
                return Ok(Some(path));
            }
            continue;
        }
        let inside = text!(built, "/");
        let inner: Entries = named
            .range(inside.clone()..)
            .take_while(|(key, _)| key.starts_with(&inside))
            .map(|(key, entry)| {
                let mut relative = Text::new();
                relative.push_range(key, inside.as_bytes().len()..key.as_bytes().len());
                (relative, entry.clone())
            })
            .collect();
        let status = looked_up(&full)?;
        if inner.is_empty() {
            if status.is_some() {
                return Ok(Some(path));
            }
            continue;
        }
        if !status.is_some_and(|status| status.is_dir()) {
            return Ok(Some(path));
        }
        if let Some((key, _)) = inner.iter().find(|(_, entry)| entry.mode == SUBMODULE) {
            return Ok(Some(text!(built, "/", key)));
        }
        // `tree_difference` excludes the path `.git` at the top of the tree it walks.
        if looked_up(&full.join(".git"))?.is_some() {
            return Ok(Some(text!(built, "/.git")));
        }
        if let Some(found) = tree_difference(&full, &inner).map_err(unread)? {
            return Ok(Some(if found == "." {
                path
            } else {
                text!(built, "/", found)
            }));
        }
    }
    Ok(None)
}

fn blob_differs(full: &Path, entry: &Entry, limit: Duration) -> io::Result<bool> {
    let Some(data) = worktree_bytes(full, entry, limit)? else {
        return Ok(true);
    };
    let id = if entry.id.len() == 40 {
        blob_id::<Sha1>(&data)
    } else {
        blob_id::<Sha256>(&data)
    };
    Ok(entry.id != id.as_str())
}

/// `worktree_bytes` returns `None` where the worktree entry differs from `entry`'s mode in kind or in
/// the owner execute bit, when the worktree entry is missing, or where `entry`'s mode is outside the
/// file, executable and link modes.
fn worktree_bytes(full: &Path, entry: &Entry, limit: Duration) -> io::Result<Option<Vec<u8>>> {
    if entry.mode == LINK {
        return match fs::read_link(full) {
            Ok(target) => Ok(Some(target.into_os_string().into_vec())),
            Err(error) if error.raw_os_error() == Some(libc::EINVAL) || missing(&error) => Ok(None),
            Err(error) => Err(error),
        };
    }
    if entry.mode != FILE && entry.mode != EXECUTABLE {
        return Ok(None);
    }
    let executable = entry.mode == EXECUTABLE;
    let differs = |status: &fs::Metadata| {
        !status.file_type().is_file() || (status.permissions().mode() & 0o100 != 0) != executable
    };
    let open = |flags| {
        OpenOptions::new()
            .read(true)
            .custom_flags(flags | libc::O_NOFOLLOW | libc::O_NOCTTY)
            .open(full)
    };
    let mut file = match open(libc::O_NONBLOCK) {
        Ok(file) => file,
        Err(error) => match fs::symlink_metadata(full) {
            Ok(status) if differs(&status) => return Ok(None),
            Ok(_) if error.raw_os_error() == Some(libc::EWOULDBLOCK) => leased(&open, limit)?,
            Err(lookup) if missing(&lookup) => return Ok(None),
            _ => return Err(error),
        },
    };
    if differs(&file.metadata()?) {
        return Ok(None);
    }
    let mut data = Vec::new();
    file.read_to_end(&mut data)?;
    Ok(Some(data))
}

/// `leased` repeats the nonblocking open while it fails with `EWOULDBLOCK`, as it does while
/// another process holds a write lease on the file, and returns that error once `limit` has passed.
fn leased(
    open: &impl Fn(libc::c_int) -> io::Result<fs::File>,
    limit: Duration,
) -> io::Result<fs::File> {
    let began = Instant::now();
    loop {
        match open(libc::O_NONBLOCK) {
            Err(error)
                if error.raw_os_error() == Some(libc::EWOULDBLOCK) && began.elapsed() < limit =>
            {
                std::thread::sleep(Duration::from_millis(1));
            }
            opened => return opened,
        }
    }
}

/// A refusal that quotes an entry stays one line: the entry ends at its first line feed or
/// carriage return.
fn shown(entry: &[u8]) -> String {
    let line = entry
        .split(|byte| matches!(byte, b'\n' | b'\r'))
        .next()
        .unwrap_or_default();
    String::from_utf8_lossy(line).into_owned()
}

fn ended(output: &Output) -> String {
    let code = returncode(output.status);
    let said = String::from_utf8_lossy(&output.stderr);
    let words = strip_str(&said);
    if code < 0 {
        format!("git died with signal {}: {words}", code.unsigned_abs())
    } else {
        format!("git exited {code}: {words}")
    }
}

struct Git<'a> {
    top: &'a Path,
    environ: &'a Environ,
    /// The value of [`CEILING`] that ends each read's search for the repository at `top`.
    ceiling: Option<OsString>,
    limit: Duration,
}

impl<'a> Git<'a> {
    fn at(top: &'a Path, environ: &'a Environ, limit: Duration) -> Result<Self, Error> {
        Ok(Self {
            top,
            environ,
            ceiling: ceiling(top, environ).map_err(tool_failure)?,
            limit,
        })
    }

    fn unmoved(&self, read: &str) -> Result<(), Error> {
        let found = self.head()?;
        if found == read {
            return Ok(());
        }
        let commit = |id: &str| if id.is_empty() { "none" } else { id }.to_owned();
        Err(tool_failure(format!(
            "the checkout moved from the commit {} to the commit {} while the Quint lane ran",
            commit(read),
            commit(&found)
        )))
    }

    /// `head` reads the exact ref `HEAD` because revision lookup can resolve `HEAD` to a tag such as
    /// `refs/tags/HEAD` while HEAD is unborn. It returns the empty text for an unborn HEAD.
    /// `head` checks with `unborn()` only when `show-ref` exits 128 with empty stdout and stderr
    /// equal to [`UNRESOLVED`].
    fn head(&self) -> Result<String, Error> {
        let refused = |words: String| {
            tool_failure(format!(
                "git show-ref could not read the checkout's commit: {words}"
            ))
        };
        let exact = ["show-ref", "--verify", "--hash", "HEAD"];
        let output = self
            .captured(|git| {
                self.placed(git, &[], &exact, &[]);
                git.env("LC_ALL", "C");
            })
            .map_err(refused)?;
        if !output.status.success() {
            let unresolved = output.status.code() == Some(128)
                && output.stdout.is_empty()
                && output.stderr == UNRESOLVED;
            if unresolved && self.unborn().map_err(refused)? {
                return Ok(String::new());
            }
            return Err(refused(self.above().unwrap_or_else(|| ended(&output))));
        }
        let printed = String::from_utf8_lossy(&output.stdout);
        let Some(id) = printed.strip_suffix('\n').filter(|id| is_object_id(id)) else {
            return Err(refused(format!("git printed {printed:?}")));
        };
        // A ref can name a tag, a tree or a blob, and `show-ref` prints that object's ID.
        let typed = self
            .ran(&[], &["cat-file", "-t", id], &[])
            .map_err(refused)?;
        if !typed.status.success() {
            let end = ended(&typed);
            return Err(refused(format!(
                "the type of the object could not be read: {end}"
            )));
        }
        match typed.stdout.as_slice() {
            b"commit\n" => Ok(id.to_owned()),
            kind => Err(refused(format!(
                "HEAD names the {} {id}, and the Quint lane reads a commit",
                shown(kind)
            ))),
        }
    }

    /// An unborn HEAD names a ref that `git show-ref --exists` reports as missing.
    fn unborn(&self) -> Result<bool, String> {
        let named = self.ran(&[], &["symbolic-ref", "--quiet", "HEAD"], &[])?;
        let target = named
            .stdout
            .strip_suffix(b"\n")
            .filter(|target| target.starts_with(b"refs/") && !target.contains(&b'\n'));
        let Some(target) = target.filter(|_| named.status.success() && named.stderr.is_empty())
        else {
            return Ok(false);
        };
        let exists = self.about(&["show-ref", "--exists"], target)?;
        if exists.status.code() != Some(2) || !exists.stdout.is_empty() {
            return Ok(false);
        }
        let listed = self.about(&["for-each-ref", "--format=%(refname)"], target)?;
        Ok(listed.status.success()
            && listed.stderr.is_empty()
            && listed
                .stdout
                .split(|byte| *byte == b'\n')
                .all(|name| name != target))
    }

    /// Git ref names can contain non-UTF-8 bytes; `about` preserves the bytes Git printed.
    fn about(&self, words: &[&str], name: &[u8]) -> Result<Output, String> {
        self.captured(|git| {
            self.placed(git, &[], words, &[]);
            git.arg(OsStr::from_bytes(name));
        })
    }

    fn listed(&self, words: &[&str]) -> Result<Vec<u8>, Error> {
        let refused =
            |said: String| tool_failure(format!("git {} could not list {NAMED}: {said}", words[0]));
        let mut paths = vec!["--"];
        paths.extend(BUILT);
        let output = self.ran(&LEAD, words, &paths).map_err(refused)?;
        if output.status.success() && !output.stderr.is_empty() {
            Err(refused(format!(
                "git exited 0 and said: {}",
                shown(strip_str(&String::from_utf8_lossy(&output.stderr)).as_bytes())
            )))
        } else if output.status.success() {
            Ok(output.stdout)
        } else {
            Err(refused(ended(&output)))
        }
    }

    fn named(&self, revision: &str) -> Result<Entries, Error> {
        if revision.is_empty() {
            return Ok(Entries::new());
        }
        let listing = self.listed(&["ls-tree", "-r", "-z", "--full-tree", revision])?;
        named_entries(&listing).map_err(|Malformed(record)| {
            tool_failure(format!(
                "git ls-tree printed a record that names no entry: {}",
                shown(&record)
            ))
        })
    }

    /// `-C top --work-tree=.` pins Git's work tree to `top`, overriding `core.worktree`, and the
    /// ceiling ends Git's search for the repository at `top`.
    fn ran(&self, lead: &[&str], words: &[&str], paths: &[&str]) -> Result<Output, String> {
        self.captured(|git| self.placed(git, lead, words, paths))
    }

    fn placed(&self, git: &mut Command, lead: &[&str], words: &[&str], paths: &[&str]) {
        git.args(lead)
            .arg("-C")
            .arg(self.top)
            .arg("--work-tree=.")
            .args(words)
            .args(paths);
        if let Some(ceiling) = &self.ceiling {
            git.env(CEILING, ceiling);
        }
    }

    /// `above` asks Git for the top level of the repository it finds from `top` in the checks'
    /// environment, and returns the refusal of [`below`] for a top level other than `top`.
    fn above(&self) -> Option<String> {
        let found = self.captured(|git| {
            git.arg("-C").arg(self.top).args(LEVEL);
        });
        below(self.top, &found.ok()?)
    }

    /// `captured` rejects an ignored SIGCHLD before it starts Git: under that disposition the
    /// kernel reaps Git before the capture can collect its exit status.
    fn captured(&self, mut set: impl FnMut(&mut Command)) -> Result<Output, String> {
        refuse_ignored_sigchld()?;
        let child = git_spawned(self.environ, |git| {
            set(git);
            git.stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            Ok(())
        })
        .map_err(|error: io::Error| format!("git did not start: {error}"))?;
        match captured_within(child, self.limit, &Interrupt::new()) {
            Ok(Ok(Some(output))) => Ok(output),
            Ok(Ok(None)) => Err(format!(
                "git did not end within {} seconds",
                self.limit.as_secs_f64()
            )),
            Ok(Err(error)) => Err(format!("its capture failed: {error}")),
            Err(stop) => Err(format!("signal {} interrupted it", stop.0)),
        }
    }
}
