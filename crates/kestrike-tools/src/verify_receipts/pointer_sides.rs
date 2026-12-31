//! The two sides the pointer rule reads: the checkout's working tree, and a commit of its
//! repository read through [`git_read`], the Git reader of the contract comparison, which answers
//! nothing for a Git child that exits other than 0. A [`Side`] lends a regular file's bytes,
//! reached through no link and read under [`READ_LIMIT`]. A file of a commit is read as the one
//! blob its path names, by [`bound_blob`], and a file that the tree lists as a regular file and
//! Git cannot print is a crash, never an absence. A [`Tree`] is the working tree's side with the
//! reads that only a tree answers. Every Git child of the rule is asked of the checkout's own
//! repository alone: `Side::own` ends Git's search at the checkout's top for each of them.

use std::ffi::{CString, OsStr};
use std::fs::OpenOptions;
use std::io;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::contract::{LISTED_TWICE, bound_blob, confined, git_ended, git_read, try_held_json};
use super::fault::Fault;
use super::pointer::{SHOWN, shown};
use super::shared::{Crash, READ_LIMIT, bounded_read};
use crate::chaos_replay::opened_at;
use crate::environ::{Environ, set};
use crate::hit_gate::Refusal;
use crate::json::{Text, Value};
use crate::readiness::{Reached, open_beneath};
use crate::red_green::tree::blob_id;
use crate::research_artifacts::tree_entries;

/// The most bytes of a path the rule reads, which bounds every walk it starts. The bound is the
/// rule's own: a longer path names no file to it, whatever a tree lists there.
const PATH_MOST: usize = 4096;

/// `enclosed` holds for a name, as Git's bytes, that a walk takes below the checkout's top:
/// parts joined by `/`, none of them empty, `.`, `..` or the repository's own directory `.git`
/// in any case of its letters, and no more than [`PATH_MOST`] bytes. It asks nothing of the
/// name's spelling: a name with a control character or with bytes that are no UTF-8 is one.
fn enclosed(path: &[u8]) -> bool {
    let own = |part: &[u8]| part.eq_ignore_ascii_case(DOT_GIT);
    let part = |part: &[u8]| !matches!(part, b"" | b"." | b"..") && !own(part);
    let sized = !path.is_empty() && path.len() <= PATH_MOST;
    sized && path.split(|&byte| byte == b'/').all(part)
}

/// `below` holds for a path that names a file of the tree below the checkout's top in the
/// spelling a ledger writes: an [`enclosed`] name, which is text, with no control character.
pub(super) fn below(path: &str) -> bool {
    enclosed(path.as_bytes()) && !path.contains(char::is_control)
}

/// `plain` holds for a [`below`] path that is one word, so a judge, a line of the list and an
/// argument each name it in one spelling: it holds no white space.
pub(super) fn plain(path: &str) -> bool {
    below(path) && !path.contains(char::is_whitespace)
}

/// `folder` opens the directory that `path`, parts joined by `/`, names below `top`: `top`
/// itself, and each part on the descriptor of the directory above it with no link followed. No
/// directory of the path is resolved a second time, and no joined path is handed to the system,
/// whose limit on a path's length therefore binds no part of the walk.
///
/// # Errors
///
/// `folder` returns the error of the open that failed: `ENOENT` for a missing part, and
/// `ENOTDIR` or `ELOOP` for a part that is a file or a link.
fn folder(top: &Path, path: &[u8]) -> io::Result<OwnedFd> {
    let mut opening = OpenOptions::new();
    opening.read(true).custom_flags(libc::O_DIRECTORY);
    let mut at: OwnedFd = opening.open(top)?.into();
    for part in path.split(|&byte| byte == b'/') {
        let name = CString::new(part).map_err(|_| io::ErrorKind::InvalidInput)?;
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_DIRECTORY;
        at = opened_at(at.as_fd(), &name, flags)?;
    }
    Ok(at)
}

/// `through` is the path by which the system reaches `name` in the open directory `folder`
/// with no walk from the root: the process's own record of the descriptor, and the name behind
/// it.
pub(super) fn through(folder: &OwnedFd, name: &OsStr) -> std::path::PathBuf {
    Path::new("/proc/self/fd")
        .join(folder.as_raw_fd().to_string())
        .join(name)
}

/// `absent` holds for the error of a [`folder`] that found no directory at its path: nothing,
/// a file or a link.
fn absent(error: &io::Error) -> bool {
    let none = [libc::ENOENT, libc::ENOTDIR, libc::ELOOP];
    error
        .raw_os_error()
        .is_some_and(|code| none.contains(&code))
}

/// `spelled` is a name of one of Git's listings as a refusal shows it: [`shown`] for a name that
/// is UTF-8, and for any other the same quoted and cut form with each byte that is no printable
/// ASCII character as `\x` and its two digits. Either form holds no control character, and the
/// second is no lossy spelling of the name.
pub(super) fn spelled(name: &[u8]) -> String {
    if let Ok(name) = str::from_utf8(name) {
        return shown(name);
    }
    let cut = &name[..name.len().min(SHOWN)];
    match name.len() - cut.len() {
        0 => format!("\"{}\"", cut.escape_ascii()),
        more => format!("\"{}\" and {more} more bytes", cut.escape_ascii()),
    }
}

/// The words of Git that list one path of a commit's tree with its size, the path read as it is
/// written and as no pattern.
const LISTING: [&str; 5] = ["--literal-pathspecs", "ls-tree", "-z", "-l", "--full-tree"];
/// The words ahead of each Git command of the frozen comparison: each path is read as it is
/// written, in the checkout's own work tree whatever the environment or the configuration names
/// as one, with no file-system monitor to vouch for a file, with names told apart by the case of
/// their letters whatever the repository's setting folds, and with no lock Git can do without.
/// The comparison asks that of Git and does not rest on it: a command may still refresh the
/// index's record of a file's size and times, and it writes no file of the tree.
const IN_TREE: [&str; 7] = [
    "--no-optional-locks",
    "--literal-pathspecs",
    "--work-tree=.",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.ignoreCase=false",
];
/// The words that name the tracked files a commit and the working tree hold otherwise, a
/// submodule's entry among them whatever the configuration says to leave out of a comparison.
const COMPARING: [&str; 5] = [
    "diff",
    "--name-only",
    "--no-renames",
    "-z",
    "--ignore-submodules=none",
];
/// The words that name the working tree's files Git does not track, ignored ones among them.
const UNTRACKED: [&str; 3] = ["ls-files", "-z", "--others"];
/// The words that list the tracked files, each as the index's mark, its mode, its id and its
/// stage, a tab and its name: the mark `H` for a file whose bytes a comparison reads, and
/// another letter for one it does not read.
const MARKED: [&str; 4] = ["ls-files", "-z", "-v", "-s"];
/// The mode of a submodule's entry, whose files no listing and no comparison of Git reads.
const SUBMODULE: &[u8] = b"160000";
/// The bytes of the longest target a link holds: the system's bound on a path counts the byte
/// that ends one. A blob of more bytes is the target of no link.
const TARGET_MOST: u64 = libc::PATH_MAX as u64 - 1;
/// How a submodule's entry is refused: one at or under a frozen path, and any one of a tree
/// that is compared whole.
const MODULE: &str = "is a submodule's entry, whose files no comparison reads";
/// How a file or a link is refused that a commit lists under a name the rule reads as no path.
const NO_PATH: &str =
    "stands under a name the rule reads as no path, so the rule cannot hold it to the base's entry";
/// The name of a repository's own directory, an entry of which no listing of Git names
/// wherever it stands, and how such an entry under a frozen path is refused.
const DOT_GIT: &[u8] = b".git";
const UNLISTED: &str =
    "is an entry named `.git`, which no listing of Git names and no comparison reads";
/// The opening of each variable by which the environment turns on a tracing of Git, and the
/// three targets of its second tracing, which the configuration can set as well and which the
/// value `0` turns off.
const TRACING: &str = "GIT_TRACE";
const TRACING_TARGETS: [&str; 3] = ["GIT_TRACE2", "GIT_TRACE2_EVENT", "GIT_TRACE2_PERF"];

#[derive(Clone, Copy)]
pub(super) struct Side<'a> {
    top: &'a Path,
    environ: &'a Environ,
    /// The commit this side reads, and `None` for the working tree.
    pub(super) commit: Option<&'a str>,
}

impl Side<'_> {
    /// `own` is the environment of each Git child of the rule: the side's, [`confined`] to the
    /// checkout's top, so the rule reads no commit, no list and no ledger of a repository that
    /// stands above a checkout with none of its own.
    fn own(&self) -> Result<Environ, Fault> {
        confined(self.top, self.environ)
    }

    /// `unindexed` is [`Side::own`] with the repository's own index in the place of one that the
    /// environment names.
    fn unindexed(&self) -> Result<Environ, Fault> {
        let mut own = self.own()?;
        crate::environ::remove(&mut own, "GIT_INDEX_FILE");
        Ok(own)
    }

    fn git(&self, words: &[&str]) -> Result<Option<Vec<u8>>, Fault> {
        let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        Ok(git_read(self.top, &self.own()?, &words)?)
    }

    /// `answer` is what Git says to a question it answers by its exit status: its output for
    /// exit 0 and `None` for exit 1.
    ///
    /// # Errors
    ///
    /// `answer` returns a crash for any other end, a repository Git cannot read among them, so
    /// that a failed question is never read as the answer no.
    fn answer(&self, words: &[&str]) -> Result<Option<Vec<u8>>, Fault> {
        let asked: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        let done = git_ended(self.top, &self.own()?, &asked)?;
        match done.status.code() {
            Some(0) => Ok(Some(done.stdout)),
            Some(1) => Ok(None),
            _ => {
                let said = String::from_utf8_lossy(&done.stderr);
                let said = said.lines().next().unwrap_or_default();
                let word = words.first().copied().unwrap_or_default();
                let sentence = format!("git {word} cannot answer: {said}");
                Err(Crash::new(Text::from(sentence)).into())
            }
        }
    }

    /// `walked` is what the walk of [`open_beneath`] reaches in the working tree at `path`, a
    /// name as its bytes. The walk is handed those bytes and no other spelling of the name:
    /// a byte that is no UTF-8 goes as the code point that stands for it and that the walk
    /// encodes back to it. A name is escaped only where a crash shows it.
    fn walked(&self, path: &[u8]) -> Result<Reached, Fault> {
        let reached = open_beneath(self.top, &Text::from_os(OsStr::from_bytes(path)));
        Ok(reached.map_err(|refused: Refusal| {
            let named = str::from_utf8(path).map_or_else(|_| spelled(path), str::to_owned);
            Crash::new(Text::from(format!("unreadable {named}: {refused}")))
        })?)
    }

    /// `unlisted` names an entry named `.git` that stands in a directory of the working tree at
    /// or under one of `paths`, by its path below the top: of several, the least path, so that
    /// the name is no matter of the order in which a file system lists a directory. Git's
    /// listings pass over an
    /// entry of that name wherever it stands, a file as a directory, so the untracked listing
    /// names none. Each directory is opened by [`folder`], through no link, and asked for its
    /// entries' names alone: the entry itself is not opened, and a link to a directory is no
    /// directory of the walk.
    ///
    /// # Errors
    ///
    /// `unlisted` returns a crash for a directory it cannot open or list, and for one whose
    /// path holds more than [`PATH_MOST`] bytes: a walk that stops short shows no entry.
    fn unlisted(&self, paths: &[&str]) -> Result<Option<Vec<u8>>, Fault> {
        let unread = |path: &[u8], error: &dyn std::fmt::Display| {
            let sentence = format!("unreadable directory {}: {error}", spelled(path));
            Fault::from(Crash::new(Text::from(sentence)))
        };
        let mut pending: Vec<Vec<u8>> = paths.iter().map(|path| path.as_bytes().into()).collect();
        let mut least: Option<Vec<u8>> = None;
        while let Some(path) = pending.pop() {
            let opened = match folder(self.top, &path) {
                Ok(opened) => opened,
                Err(error) if absent(&error) => continue,
                Err(error) => return Err(unread(&path, &error)),
            };
            let listed = std::fs::read_dir(through(&opened, OsStr::new(".")));
            for entry in listed.map_err(|error| unread(&path, &error))? {
                let entry = entry.map_err(|error| unread(&path, &error))?;
                let name = entry.file_name();
                let below = [&path[..], b"/", name.as_bytes()].concat();
                if name.as_bytes() == DOT_GIT {
                    if least.as_ref().is_none_or(|least| below < *least) {
                        least = Some(below);
                    }
                    continue;
                }
                let kind = entry.file_type().map_err(|error| unread(&below, &error))?;
                if kind.is_dir() {
                    if below.len() > PATH_MOST {
                        return Err(unread(&below, &"its path is longer than the rule reads"));
                    }
                    pending.push(below);
                }
            }
        }
        Ok(least)
    }

    /// `file` returns the bytes of the regular file at `path`, a [`below`] path: a commit's blob
    /// under mode `100`, or the working tree's file where no link stands on its path, opened by
    /// [`open_beneath`]. It returns `None` where the side holds no such file: nothing, a
    /// directory, a link, or in the working tree an entry the system refuses to open.
    ///
    /// # Errors
    ///
    /// `file` returns a crash where Git cannot list the commit's tree, where the tree lists the
    /// path twice, and where [`bound_blob`] refuses the listed entry or Git cannot print it; and
    /// the fault of a working-tree read that fails or that passes [`READ_LIMIT`].
    pub(super) fn file(&self, path: &str) -> Result<Option<Vec<u8>>, Fault> {
        if !below(path) {
            return Ok(None);
        }
        let Some(commit) = self.commit else {
            return Ok(self.working(path.as_bytes())?.map(|(bytes, _)| bytes));
        };
        let unread =
            |cause: &str| Crash::new(Text::from(format!("unreadable {path} at {commit}{cause}")));
        let listing = [&LISTING[..], &[commit, "--", path]].concat();
        let entries = tree_entries(&self.git(&listing)?.ok_or_else(|| unread(""))?);
        let mut listed = entries.iter().filter(|entry| entry.path == path.as_bytes());
        let Some(entry) = listed.next() else {
            return Ok(None);
        };
        if listed.next().is_some() {
            return Err(unread(&format!(": {LISTED_TWICE}")).into());
        }
        if !entry.regular {
            return Ok(None);
        }
        let blob = bound_blob(self.top, &self.own()?, commit, path, entry)?;
        Ok(Some(blob))
    }

    /// `regulars` returns the raw path of each regular file directly in `directory` of this
    /// side's commit, and no path for the working tree's side.
    ///
    /// # Errors
    ///
    /// `regulars` returns a crash where Git cannot list the directory, and where the tree
    /// lists a path twice.
    pub(super) fn regulars(&self, directory: &str) -> Result<Vec<Vec<u8>>, Fault> {
        let Some(commit) = self.commit else {
            return Ok(Vec::new());
        };
        let unread = |cause: &str| {
            Crash::new(Text::from(format!(
                "unreadable {directory} at {commit}{cause}"
            )))
        };
        let below = format!("{directory}/");
        let listing = [&LISTING[..], &[commit, "--", &below]].concat();
        let entries = tree_entries(&self.git(&listing)?.ok_or_else(|| unread(""))?);
        let mut paths: Vec<&[u8]> = entries.iter().map(|entry| &entry.path[..]).collect();
        paths.sort_unstable();
        if paths.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(unread(&format!(": {LISTED_TWICE}")).into());
        }
        let regular = entries.into_iter().filter(|entry| entry.regular);
        Ok(regular.map(|entry| entry.path).collect())
    }

    /// `working` is the bytes of the working tree's regular file at `path`, an [`enclosed`] name
    /// as its bytes, with whether its owner may execute it, both of the one descriptor that the
    /// walk of [`open_beneath`] opens through no link; and `None` where no such file stands
    /// there.
    ///
    /// # Errors
    ///
    /// `working` returns the fault of a status or a read that fails or that passes
    /// [`READ_LIMIT`].
    fn working(&self, path: &[u8]) -> Result<Option<(Vec<u8>, bool)>, Fault> {
        use std::os::unix::fs::PermissionsExt;
        let Reached::Opened(file, named) = self.walked(path)? else {
            return Ok(None);
        };
        let status = file
            .metadata()
            .map_err(|error| Fault::system(&named, &error))?;
        let runs = status.permissions().mode() & 0o100 != 0;
        let read = bounded_read(file, READ_LIMIT);
        read.map(|bytes| Some((bytes, runs)))
            .map_err(|unread| Fault::unread(&named, &unread))
    }

    /// `parsed` reads `bytes`, the bytes of the file at `path` of this side, through
    /// [`try_held_json`], in one parse: the document, or the reason the bytes are none.
    ///
    /// # Errors
    ///
    /// `parsed` returns a crash where the parser's allocator refuses a reservation. Such a read
    /// says nothing of what the file holds, so no caller reads it as a document the side lacks:
    /// a credit stands outside a comparison only where its ledger or its registry is truly
    /// absent.
    pub(super) fn parsed(&self, path: &str, bytes: &[u8]) -> Result<Result<Value, String>, Fault> {
        try_held_json(bytes).map_err(|unfit| {
            let place = match self.commit {
                Some(commit) => format!("at {commit}"),
                None => "in the working tree".to_owned(),
            };
            Crash::new(Text::from(format!("unreadable {path} {place}: {unfit}"))).into()
        })
    }

    /// `json` reads the file at `path` through [`Side::parsed`], and returns `None` for a file
    /// the side lacks and for one that is no UTF-8 or no strict JSON.
    ///
    /// # Errors
    ///
    /// `json` returns the crash of [`Side::file`] and of [`Side::parsed`].
    pub(super) fn json(&self, path: &str) -> Result<Option<Value>, Fault> {
        match self.file(path)? {
            Some(bytes) => Ok(self.parsed(path, &bytes)?.ok()),
            None => Ok(None),
        }
    }

    /// `changed` names the first file that the working tree does not hold as this side's commit
    /// holds it, by its name as a refusal shows it ([`spelled`]), among the files at or under
    /// one of `entries`, the frozen paths as they are
    /// written, with how: a tracked file whose content or mode differs or that one of the two
    /// lacks, by Git's comparison of the commit with the working tree; a file of the working
    /// tree that Git does not track, an ignored one among them; an entry named `.git` in a
    /// directory there, which Git's listings pass over, by the rule's own walk of the
    /// directories ([`Side::unlisted`]); a submodule's entry, whose files
    /// Git lists and compares nowhere; and a tracked file that the index marks as unchanged,
    /// skipped or unmerged, whose bytes that comparison does not read, by the repository's own
    /// index. An entry that ends in `/` holds the files under its directory alone, and any other
    /// entry the file of its name and the files under it; a submodule's entry, which stands in
    /// a directory's place, is held by an entry that ends in `/` at the directory's own name as
    /// well, in the index and in the commit's tree. Behind those answers each regular file
    /// that the commit's tree lists there is held to its bytes and its execute bit: the id its
    /// entry lists, which is the digest of the blob as Git stores it, against the digest of the
    /// working file's bytes by [`stored_as`], through no index, no filter and no conversion of
    /// the checkout, and the mode of its entry against the working file's
    /// owner's execute bit, both of one descriptor, so a file the working tree lacks, holds as
    /// a link or as no regular file, or holds with other bytes or another execute bit is named
    /// whatever Git's comparison makes of it and whatever the repository is set to read of a
    /// mode. The listing is the one Git child of that comparison, however many files it lists:
    /// no object is read for a file, so the comparison's time does not grow by a child for each
    /// file a project freezes. An entry the commit lists as a link is held to its target: the
    /// blob's bytes, read
    /// once, against the target of the link that stands at the name. A file or a link that the
    /// commit lists there under a name the rule reads as no path, one that is no UTF-8 or is
    /// not [`below`], is named as one the rule cannot compare: the rule opens no file by
    /// another spelling of such a name and leaves none to Git's comparison, which the index
    /// can blind. A submodule's entry that the commit's tree lists at or under a frozen path is
    /// named as one, whether or not the index still holds it. The working tree's own side names
    /// none. An entry that is no
    /// file and no directory, which Git lists nowhere, is none it names.
    ///
    /// # Errors
    ///
    /// `changed` returns a crash where Git cannot make the comparison or one of the listings,
    /// where a listing ends well and warns of an entry it could not read: such a listing is
    /// no whole one, and its silence shows no file; a trace of Git is no such warning, since
    /// the listings' children are started with Git's tracing off; a crash for a listed file or
    /// link whose
    /// record gives no id; and the fault of [`Side::working`] for a file whose bytes and
    /// execute bit are compared.
    pub(super) fn changed(
        &self,
        entries: &[String],
    ) -> Result<Option<(String, &'static str)>, Fault> {
        let Some(commit) = self.commit else {
            return Ok(None);
        };
        let own = self.unindexed()?;
        // The two listings read their own error stream as a warning of an entry they could not
        // read, so their children write no trace of Git there: each variable of Git's tracing
        // leaves their environment, and the three targets of its second tracing are set off,
        // which a target of the configuration does not override.
        let mut silent = own.clone();
        silent.retain(|(name, _)| !name.as_bytes().starts_with(TRACING.as_bytes()));
        for name in TRACING_TARGETS {
            set(&mut silent, name, "0".into());
        }
        let paths = entries
            .iter()
            .map(|entry| entry.strip_suffix('/').unwrap_or(entry));
        let paths: Vec<&str> = paths.collect();
        let asked = |command: &[&str]| -> Result<Vec<u8>, Fault> {
            let words = [&IN_TREE[..], command, &["--"], &paths].concat();
            let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
            let listing = command[0] == UNTRACKED[0];
            let done = git_ended(self.top, if listing { &silent } else { &own }, &words)?;
            let warned = listing && !done.stderr.is_empty();
            if !done.status.success() || warned {
                let said = String::from_utf8_lossy(&done.stderr);
                let said = said.lines().next().unwrap_or_default();
                let unread = format!("git {} cannot compare with {commit}: {said}", command[0]);
                return Err(Crash::new(Text::from(unread)).into());
            }
            Ok(done.stdout)
        };
        let covered = |name: &[u8]| {
            entries.iter().any(|entry| {
                let rest = name.strip_prefix(entry.as_bytes());
                rest.is_some_and(|rest| entry.ends_with('/') || matches!(rest, [] | [b'/', ..]))
            })
        };
        // A submodule's entry stands in a directory's place, so an entry written for a
        // directory covers it at the directory's own name as well, where a file or a link of
        // that name is no file under the directory.
        let module_covered = |name: &[u8]| {
            let at = |entry: &String| entry.strip_suffix('/').map(str::as_bytes) == Some(name);
            covered(name) || entries.iter().any(at)
        };
        type Judged<'e> = Option<(&'e [u8], &'static str)>;
        let first = |printed: &[u8], judged: &dyn Fn(&[u8]) -> Judged| {
            let entries = printed.split(|&byte| byte == 0);
            let mut named = entries.filter_map(judged);
            let found = named.find(|(name, _)| !name.is_empty());
            found.map(|(name, how)| (spelled(name), how))
        };
        let differing = asked(&[&COMPARING[..], &[commit]].concat())?;
        if let Some(found) = first(&differing, &|file| {
            covered(file).then_some((file, "differs from the base"))
        }) {
            return Ok(Some(found));
        }
        let untracked = asked(&UNTRACKED)?;
        if let Some(found) = first(&untracked, &|file| {
            covered(file).then_some((file, "is a file Git does not track"))
        }) {
            return Ok(Some(found));
        }
        if let Some(found) = self.unlisted(&paths)? {
            return Ok(Some((spelled(&found), UNLISTED)));
        }
        let marked = first(&asked(&MARKED)?, &|entry| {
            let at = entry.iter().position(|&byte| byte == b'\t')?;
            let (stated, file) = (&entry[..at], &entry[at + 1..]);
            if stated
                .get(2..)
                .is_some_and(|mode| mode.starts_with(SUBMODULE))
            {
                return module_covered(file).then_some((file, MODULE));
            }
            let how = "stands in the index as unchanged, skipped or unmerged, so its bytes are not compared";
            (covered(file) && !stated.starts_with(b"H ")).then_some((file, how))
        });
        if marked.is_some() {
            return Ok(marked);
        }
        // Behind Git's three answers, each regular file that the commit's tree lists at or under
        // an entry is held to the id its entry lists, the digest of its blob's bytes as Git
        // stores them, by the digest of the working file's bytes as the rule reads a file,
        // through no index, no filter and no conversion, and to its entry's execute bit by the
        // working file's owner's. Under a frozen path a name is held to the spelling a ledger
        // writes, so one of another spelling is named as one the rule cannot compare.
        let spelt = |name: &[u8]| str::from_utf8(name).is_ok_and(below);
        self.held_entries(&paths, &covered, &module_covered, &spelt, Stands::Stored)
    }

    /// `held_entries` names the first entry that the tree of `commit` lists at or under one of
    /// `paths`, each entry of the tree where `paths` is empty, that `covered` takes and that
    /// the directory at the side's top does not hold as the entry lists it, with how: a
    /// regular file by the digest of its bytes and its owner's execute bit, both of one
    /// descriptor opened through no link, against the entry's id and mode; a link by its
    /// target, read in the link's own directory, which [`folder`] opens through no link,
    /// against the blob's bytes, and unread where the entry lists more bytes than
    /// [`TARGET_MOST`]; a name that is not [`enclosed`] or that `spelt` does not take as one
    /// the rule cannot compare; and a submodule's entry that `module_covered` takes as one.
    /// A name goes through each walk as the bytes the tree lists, whatever its spelling, and
    /// is escaped only where it is named. It reads no index and applies no filter and no
    /// conversion of the checkout, but for a file under [`Stands::CheckedOut`] whose bytes are not the
    /// blob's own, and a file that the commit does not name is none it reads. The working tree's own
    /// side names none.
    ///
    /// # Errors
    ///
    /// `held_entries` returns a crash where Git cannot list the tree or a listed file or link
    /// gives no id, and the fault of [`Side::working`] for a file it compares.
    fn held_entries(
        &self,
        paths: &[&str],
        covered: &dyn Fn(&[u8]) -> bool,
        module_covered: &dyn Fn(&[u8]) -> bool,
        spelt: &dyn Fn(&[u8]) -> bool,
        stands: Stands,
    ) -> Result<Option<(String, &'static str)>, Fault> {
        let Some(commit) = self.commit else {
            return Ok(None);
        };
        let own = &self.unindexed()?;
        let listing = [
            &LISTING[..2],
            &["-r"],
            &LISTING[2..],
            &[commit, "--"],
            paths,
        ]
        .concat();
        let listing: Vec<&OsStr> = listing.iter().map(OsStr::new).collect();
        let unlisted = || Crash::new(Text::from(format!("unreadable frozen files of {commit}")));
        let printed = git_read(self.top, own, &listing)?.ok_or_else(unlisted)?;
        let records = printed.split(|&byte| byte == 0);
        let records = records.filter(|record| !record.is_empty());
        let tree = Side {
            commit: None,
            ..*self
        };
        for (record, entry) in records.zip(&tree_entries(&printed)) {
            // The coverage is read of the entry's bytes as the tree lists them, ahead of any
            // reading of the name as a path, and by the entry's kind: a submodule's entry of the
            // base is refused at a directory entry's own name as well, whatever the index holds
            // there now.
            if record.starts_with(SUBMODULE) && module_covered(&entry.path) {
                return Ok(Some((spelled(&entry.path), MODULE)));
            }
            let link = record.starts_with(b"120000");
            let name = &entry.path[..];
            if !(entry.regular || link) || !covered(name) {
                continue;
            }
            if !(enclosed(name) && spelt(name)) {
                return Ok(Some((spelled(name), NO_PATH)));
            }
            if link {
                // A blob of more bytes than a link's target holds is no link of the working
                // tree, whatever stands at the name: the entry is named by its listed size,
                // ahead of any read of the blob.
                if entry.size.is_some_and(|size| size > TARGET_MOST) {
                    let how = "is listed as a link to a target of more bytes than a link holds, so the working tree holds no such link";
                    return Ok(Some((spelled(name), how)));
                }
                // The base's blob of a link is its target's text, read once and against the
                // target of the link the working tree holds at the name. That link is read in
                // its own directory, opened by `folder` through no link, so a link that stands
                // for a directory above the name lends it no target.
                let id = entry.id.as_deref().ok_or_else(unlisted)?;
                let printing = ["cat-file", "blob"].map(OsStr::new);
                let printing = [&printing[..], &[OsStr::from_bytes(id)]].concat();
                let stored = git_read(self.top, own, &printing)?.ok_or_else(unlisted)?;
                let held = match name.iter().rposition(|&byte| byte == b'/') {
                    Some(cut) => folder(self.top, &name[..cut]).and_then(|above| {
                        std::fs::read_link(through(&above, OsStr::from_bytes(&name[cut + 1..])))
                    }),
                    None => std::fs::read_link(self.top.join(OsStr::from_bytes(name))),
                };
                if !held.is_ok_and(|target| target.as_os_str().as_bytes() == stored) {
                    let how = "is not the link the base holds: the working tree lacks it, holds no link there, or holds a link to another target";
                    return Ok(Some((spelled(name), how)));
                }
                continue;
            }
            let listed = entry.id.as_deref().ok_or_else(unlisted)?;
            let ran = record.starts_with(b"100755");
            let held = tree.working(name)?.filter(|(_, runs)| *runs == ran);
            let whole = match &held {
                Some((bytes, _)) if stored_as(listed, bytes) => true,
                Some(_) if stands == Stands::CheckedOut => {
                    // Git's own reading of the file, through the conversions that its attributes
                    // give the path, is the blob that a commit of it would store.
                    let asked = [OsStr::new("hash-object"), OsStr::new("--")];
                    let asked = [&asked[..], &[OsStr::from_bytes(name)]].concat();
                    let id = git_read(self.top, own, &asked)?;
                    id.is_some_and(|id| id.trim_ascii_end() == listed)
                }
                _ => false,
            };
            if !whole {
                let how = "is not held with the bytes and the execute bit of the base's entry: the working tree lacks it, holds no regular file there, or holds other bytes or another execute bit";
                return Ok(Some((spelled(name), how)));
            }
        }
        Ok(None)
    }

    /// `departs` names the first entry of the side's commit that the directory at the side's
    /// top does not hold as the commit lists it, by [`Side::held_entries`] over the commit's
    /// whole tree: each file's bytes, kind and execute bit, each link's target, whatever Git's
    /// status makes of them through a filter, a mode setting or the index's record of a
    /// file's size and times. Each name goes through the comparison's walks as the bytes the
    /// commit lists, apart from the spelling a ledger writes: an entry whose name holds a
    /// control character or bytes that are no UTF-8 is compared as any other and never passed
    /// over. Beside the name stands, for an entry that the comparison does not read, why, and
    /// nothing for an entry that the directory holds otherwise. A submodule's entry is one it
    /// does not read, wherever the commit lists it and whatever the directory holds there:
    /// its files stand in a repository of their own, so the comparison holds none of them to
    /// the commit. A file or a link that the commit lists under a name that is not
    /// [`enclosed`] is another: no walk below the top takes such a name, so the directory's
    /// file is not said to differ. A file the commit does not name is passed over, so a
    /// build's output in the directory is none it names. The working tree's own side names
    /// none. `stands` says how the caller takes a file that a checkout converts, and a submodule's
    /// entry.
    ///
    /// # Errors
    ///
    /// `departs` returns the errors of [`Side::held_entries`].
    pub(super) fn departs(
        &self,
        stands: Stands,
    ) -> Result<Option<(String, Option<&'static str>)>, Fault> {
        let each = |_: &[u8]| true;
        let module = |_: &[u8]| stands == Stands::Stored;
        let whole = self.held_entries(&[], &each, &module, &each, stands)?;
        let unread = |how: &'static str| [MODULE, NO_PATH].contains(&how).then_some(how);
        Ok(whole.map(|(file, how)| (file, unread(how))))
    }
}

/// How the entries of a commit stand in a directory in which nothing has changed them.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stands {
    /// As the commit stores them. A submodule's entry is one that no comparison reads.
    Stored,
    /// As a checkout leaves them: a file's bytes can be the blob's as the attributes of the path
    /// convert them, and a submodule's entry, whose files no checkout of the commit writes, is passed
    /// over. A checkout under a clean or a smudge filter is not judged by it: a file that the filter
    /// left unconverted passes, and one that a smudge filter alone wrote is refused. This repository's
    /// attributes set no filter.
    CheckedOut,
}

/// How a worktree has left the commit that it was added at.
pub(crate) enum Departure {
    /// Its `HEAD` names the commit of this id.
    Head(String),
    /// It holds the file of this name otherwise than the commit lists it.
    Entry(String),
    /// The commit lists the entry of this name, which no comparison reads, for this reason.
    Unread(String, &'static str),
}

/// `departure` compares the worktree at `tree` with `commit`, the one that its caller names for what
/// runs there: the commit of its `HEAD`, and each entry of the commit by [`Side::departs`], as
/// `stands` says that they stood ahead of the caller's first child there. `commit` can be the id of
/// an annotated tag, which stands for the commit that it leads to. It is asked behind a child that
/// ran in the tree, or beside one that may still run, ahead of a judgment that names the commit. A
/// child that changes `HEAD` or a tracked file and puts it back ahead of the question is not seen.
///
/// # Errors
///
/// Git cannot read the tree's `HEAD` or the commit, and the errors of [`Side::departs`].
pub(crate) fn departure(
    tree: &Path,
    environ: &Environ,
    commit: &str,
    stands: Stands,
) -> Result<Option<Departure>, Fault> {
    let side = Tree::new(tree, environ).at(commit);
    let unread = || Fault::new("Refusal", "git rev-parse HEAD failed");
    let named = side.git(&["rev-parse", "HEAD", &format!("{commit}^{{commit}}")])?;
    let named = String::from_utf8_lossy(&named.ok_or_else(unread)?).into_owned();
    let (head, commit) = named.split_once('\n').ok_or_else(unread)?;
    if head != commit.trim_end() {
        return Ok(Some(Departure::Head(head.to_owned())));
    }
    Ok(side.departs(stands)?.map(|(file, unread)| match unread {
        Some(why) => Departure::Unread(file, why),
        None => Departure::Entry(file),
    }))
}

/// `stored_as` tells whether `bytes` are the content of the blob that a tree lists under `id`.
/// Git names a blob by the digest of its header and its content, SHA-1 in 40 hexadecimal digits
/// and SHA-256 in 64, so bytes with the listed id are the bytes Git stores, whether or not the
/// repository holds the object, and no Git child reads it. An id of another length is no id of
/// a blob, and no bytes are stored under it.
fn stored_as(id: &[u8], bytes: &[u8]) -> bool {
    let digest = match id.len() {
        40 => blob_id::<sha1::Sha1>(bytes),
        64 => blob_id::<sha2::Sha256>(bytes),
        _ => return false,
    };
    digest.as_bytes() == id
}

/// The working tree of a checkout: its [`Side`], and what only a tree is asked.
#[derive(Clone, Copy)]
pub(super) struct Tree<'a> {
    pub side: Side<'a>,
}

impl<'a> Tree<'a> {
    /// The working tree under `top`.
    pub(super) fn new(top: &'a Path, environ: &'a Environ) -> Self {
        let commit = None;
        let side = Side {
            top,
            environ,
            commit,
        };
        Self { side }
    }

    /// The side of `commit` in the tree's repository.
    pub(super) fn at(self, commit: &'a str) -> Side<'a> {
        let commit = Some(commit);
        Side {
            commit,
            ..self.side
        }
    }

    /// `commits` tells whether `id`, an object id in 40 digits, is the whole id of a commit of
    /// the checkout's repository: Git resolves the text as a commit, and only an answer that
    /// repeats the text is the commit it names.
    ///
    /// # Errors
    ///
    /// `commits` returns the crash of a question Git cannot answer.
    pub(super) fn commits(self, id: &str) -> Result<bool, Fault> {
        let named = format!("{id}^{{commit}}");
        let resolving = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &named,
        ];
        let resolved = self.side.answer(&resolving)?;
        Ok(resolved.as_deref().map(<[u8]>::trim_ascii) == Some(id.as_bytes()))
    }

    /// `reached` is the side of `commit`, an object id in 40 digits, where it is the whole id of a
    /// commit, by [`Tree::commits`], that the checkout's `HEAD` reaches, and `None` for any other
    /// id: an id the repository
    /// lacks, an annotated tag's, and a part of an id where the repository's ids hold more
    /// digits. Both questions are asked of the checkout's own repository, as every Git
    /// child of the rule is, so no repository above it vouches for the commit.
    ///
    /// # Errors
    ///
    /// `reached` returns the crash of a question Git cannot answer, and of a checkout whose top
    /// cannot end Git's search.
    pub(super) fn reached(self, commit: &'a str) -> Result<Option<Side<'a>>, Fault> {
        let asked = ["merge-base", "--is-ancestor", commit, "HEAD"];
        let reached = self.commits(commit)? && self.side.answer(&asked)?.is_some();
        Ok(reached.then(|| self.at(commit)))
    }

    /// `regular` tells whether the tree holds a regular file at `path`, reached through no link,
    /// by the walk that [`Side::file`] reads a file with. It reads none of the file's bytes.
    pub(super) fn regular(&self, path: &str) -> Result<bool, Fault> {
        Ok(below(path) && matches!(self.side.walked(path.as_bytes())?, Reached::Opened(..)))
    }

    /// `holds` tells whether the tree holds an entry of any kind at `path`, by the walk that
    /// [`Side::file`] reads a file with: every end of it but a missing entry is an entry, a
    /// link, a path through a file and a name the system refuses among them.
    pub(super) fn holds(&self, path: &str) -> bool {
        let reached = open_beneath(self.side.top, &Text::from(path));
        !matches!(reached, Ok(Reached::Absent))
    }

    /// `listed` returns each direct entry's raw name bytes and regular-file flag in bytewise
    /// name order. A symlink's flag is false even when its target is a regular file.
    ///
    /// # Errors
    ///
    /// `listed` returns a crash for a directory it cannot open or list.
    pub(super) fn listed(&self, directory: &str) -> Result<Vec<(Vec<u8>, bool)>, Fault> {
        let unread = |error: &io::Error| {
            let sentence = format!("unreadable directory {}: {error}", shown(directory));
            Fault::from(Crash::new(Text::from(sentence)))
        };
        let opened = folder(self.side.top, directory.as_bytes()).map_err(|error| unread(&error))?;
        let listed = std::fs::read_dir(through(&opened, OsStr::new(".")));
        let mut found = Vec::new();
        for entry in listed.map_err(|error| unread(&error))? {
            let entry = entry.map_err(|error| unread(&error))?;
            let regular = entry.file_type().map_err(|error| unread(&error))?.is_file();
            found.push((entry.file_name().into_vec(), regular));
        }
        found.sort();
        Ok(found)
    }

    /// `irregular` names the first entry directly in `directory`, by the order of the names,
    /// whose name ends in `suffix` and that is no regular file: a link, whatever it leads to,
    /// a directory or a special file. The directory is opened by [`folder`], through no link,
    /// and each entry is judged by its kind in that directory's listing, unopened, so a
    /// program that is about to read such files by their paths is known to read no link.
    ///
    /// # Errors
    ///
    /// `irregular` returns a crash for a directory it cannot open or list.
    pub(super) fn irregular(&self, directory: &str, suffix: &str) -> Result<Option<String>, Fault> {
        let listed = self.listed(directory)?;
        let found = listed
            .iter()
            .find(|(name, regular)| !regular && name.ends_with(suffix.as_bytes()));
        Ok(found.map(|(name, _)| spelled(&[directory.as_bytes(), b"/", name].concat())))
    }
}
