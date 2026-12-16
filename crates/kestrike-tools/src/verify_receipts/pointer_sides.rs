//! The two sides the pointer rule reads: the checkout's working tree, and a commit of its
//! repository read through [`git_read`], the Git reader of the contract comparison, which answers
//! nothing for a Git child that exits other than 0. A [`Side`] lends a regular file's bytes,
//! reached through no link and read under [`READ_LIMIT`]. A file of a commit that the tree lists
//! as a regular file and Git cannot print is a crash, never an absence. A [`Tree`] is the working
//! tree's side with the reads that only a tree answers.

use std::ffi::OsStr;
use std::path::Path;

use super::contract::{git_read, held_json, listed_blob};
use super::fault::Fault;
use super::shared::{Crash, READ_LIMIT, bounded_read};
use crate::environ::Environ;
use crate::hit_gate::Refusal;
use crate::json::{Text, Value};
use crate::readiness::{Reached, open_beneath};
use crate::research_artifacts::tree_entries;

/// `plain` holds for a path below the checkout's top in its one spelling: parts joined by `/`,
/// none of them empty, `.` or `..`, and no white space or control character.
pub(super) fn plain(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(|c: char| c.is_whitespace() || c.is_control())
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

/// The words of Git that list one path of a commit's tree with its size, the path read as it is
/// written and as no pattern.
const LISTING: [&str; 5] = ["--literal-pathspecs", "ls-tree", "-z", "-l", "--full-tree"];
/// The words of Git that name the tracked files a commit and the working tree hold otherwise,
/// each path read as it is written, in the checkout's own work tree whatever the environment or
/// the configuration names as one.
const COMPARING: [&str; 7] = [
    "--no-optional-locks",
    "--literal-pathspecs",
    "--work-tree=.",
    "diff",
    "--name-only",
    "--no-renames",
    "-z",
];

#[derive(Clone, Copy)]
pub(super) struct Side<'a> {
    top: &'a Path,
    environ: &'a Environ,
    /// The commit this side reads, and `None` for the working tree.
    commit: Option<&'a str>,
}

impl Side<'_> {
    fn git(&self, words: &[&str]) -> Result<Option<Vec<u8>>, Fault> {
        let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
        Ok(git_read(self.top, self.environ, &words)?)
    }

    /// `file` returns the bytes of the regular file at `path`, a [`plain`] path: a commit's blob
    /// under mode `100`, or the working tree's file where no link stands on its path, opened by
    /// [`open_beneath`]. It returns `None` where the side holds no such file: nothing, a
    /// directory or a link.
    ///
    /// # Errors
    ///
    /// `file` returns a crash where Git cannot list the commit's tree, where the tree lists a
    /// regular file with no size or past [`READ_LIMIT`], and where Git cannot print the blob; and
    /// the fault of a working-tree read the system refuses or that passes [`READ_LIMIT`].
    pub(super) fn file(&self, path: &str) -> Result<Option<Vec<u8>>, Fault> {
        if !plain(path) {
            return Ok(None);
        }
        let unread =
            |at: &str, cause: &str| Crash::new(Text::from(format!("unreadable {path}{at}{cause}")));
        let Some(commit) = self.commit else {
            let reached = open_beneath(self.top, &Text::from(path))
                .map_err(|refused: Refusal| unread(": ", &refused.to_string()))?;
            let Reached::Opened(file, named) = reached else {
                return Ok(None);
            };
            let read = bounded_read(file, READ_LIMIT);
            return read
                .map(Some)
                .map_err(|unread| Fault::unread(&named, &unread));
        };
        let at = format!(" at {commit}");
        let unlisted = || unread(&at, "");
        let listing = [&LISTING[..], &[commit, "--", path]].concat();
        let entries = tree_entries(&self.git(&listing)?.ok_or_else(unlisted)?);
        let listed = entries.iter().find(|entry| entry.path == path.as_bytes());
        let Some(entry) = listed.filter(|entry| entry.regular) else {
            return Ok(None);
        };
        let blob = listed_blob(entry).map_err(|cause| unread(&at, &format!(": {cause}")))?;
        let blob = str::from_utf8(blob).map_err(|_| unlisted())?;
        let printed = self.git(&["cat-file", "blob", blob])?;
        Ok(Some(printed.ok_or_else(unlisted)?))
    }

    /// `json` reads the file at `path` through [`held_json`], and returns `None` for a file the
    /// side lacks and for one that is no UTF-8 or no strict JSON.
    pub(super) fn json(&self, path: &str) -> Result<Option<Value>, Fault> {
        Ok(self.file(path)?.and_then(|bytes| held_json(&bytes).ok()))
    }

    /// `changed` returns the first file at or under one of `paths` that Git's comparison of this
    /// side's commit with the working tree names: a tracked file whose content or mode differs,
    /// or that one of the two lacks. The working tree's own side names none. Git compares what
    /// its index tracks: a file it does not track yet is none of them, nor is one the index marks
    /// as unchanged or skipped, which a fresh checkout holds none of. The comparison takes no
    /// lock and writes no index.
    ///
    /// # Errors
    ///
    /// `changed` returns a crash where Git cannot make the comparison.
    pub(super) fn changed(&self, paths: &[String]) -> Result<Option<String>, Fault> {
        let Some(commit) = self.commit else {
            return Ok(None);
        };
        let mut words = COMPARING.to_vec();
        words.extend([commit, "--"]);
        words.extend(paths.iter().map(String::as_str));
        let unread = || Crash::new(Text::from(format!("git diff cannot compare with {commit}")));
        let printed = self.git(&words)?.ok_or_else(unread)?;
        let first = printed.split(|&byte| byte == 0).next().unwrap_or_default();
        Ok((!first.is_empty()).then(|| String::from_utf8_lossy(first).into_owned()))
    }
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

    /// `reached` is the side of `commit`, an object id in 40 digits, where it names a commit the
    /// checkout's `HEAD` reaches, and `None` for any other id, an annotated tag's among them.
    pub(super) fn reached(self, commit: &'a str) -> Result<Option<Side<'a>>, Fault> {
        let kind = self.side.git(&["cat-file", "-t", commit])?;
        let reached = kind.as_deref().map(<[u8]>::trim_ascii) == Some(b"commit")
            && (self
                .side
                .git(&["merge-base", "--is-ancestor", commit, "HEAD"])?)
            .is_some();
        Ok(reached.then(|| self.at(commit)))
    }

    /// `holds` tells whether the tree holds an entry of any kind at `path`, by the walk that
    /// [`Side::file`] reads a file with: every end of it but a missing entry is an entry, a
    /// link, a path through a file and a name the system refuses among them.
    pub(super) fn holds(&self, path: &str) -> bool {
        let reached = open_beneath(self.side.top, &Text::from(path));
        !matches!(reached, Ok(Reached::Absent))
    }
}
