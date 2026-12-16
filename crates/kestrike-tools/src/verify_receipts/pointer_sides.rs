//! The two sides the pointer rule reads: the checkout's working tree, and a commit of its
//! repository read through [`git_read`], the Git reader of the contract comparison, which answers
//! nothing for a Git child that exits other than 0. A [`Side`] lends a regular file's bytes,
//! reached through no link and read under [`READ_LIMIT`]. A file of a commit is read as the one
//! blob its path names, by [`bound_blob`], and a file that the tree lists as a regular file and
//! Git cannot print is a crash, never an absence. A [`Tree`] is the working tree's side with the
//! reads that only a tree answers. The commit a check names is judged in the checkout's own
//! repository alone: [`Tree::reached`] ends Git's search at the checkout's top.

use std::ffi::OsStr;
use std::path::Path;

use super::contract::{LISTED_TWICE, bound_blob, git_ended, git_read, held_json};
use super::fault::Fault;
use super::shared::{Crash, READ_LIMIT, bounded_read};
use crate::environ::{Environ, remove, set};
use crate::git::{REPOSITORY_VARIABLES, without_pathspec_modes};
use crate::hit_gate::Refusal;
use crate::json::{Text, Value};
use crate::kani::top::{CEILING, LEVEL, ceiling};
use crate::readiness::{Reached, open_beneath};
use crate::research_artifacts::tree_entries;

/// The most bytes of a path the rule reads, which bounds every walk it starts. The bound is the
/// rule's own: a longer path names no file to it, whatever a tree lists there.
const PATH_MOST: usize = 4096;

/// `below` holds for a path that names a file of the tree below the checkout's top: parts joined
/// by `/`, none of them empty, `.`, `..` or the repository's own directory `.git` in any case of
/// its letters, no control character, and no more than [`PATH_MOST`] bytes.
pub(super) fn below(path: &str) -> bool {
    let part = |part: &str| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git");
    let sized = !path.is_empty() && path.len() <= PATH_MOST;
    sized && !path.contains(char::is_control) && path.split('/').all(part)
}

/// `plain` holds for a [`below`] path that is one word, so a judge, a line of the list and an
/// argument each name it in one spelling: it holds no white space.
pub(super) fn plain(path: &str) -> bool {
    below(path) && !path.contains(char::is_whitespace)
}

/// `confined` is `environ` with Git's search for a repository ended at `top`, so a checkout that
/// holds no repository of its own is read through none that stands above it, and without the
/// variables that set Git's pathspec mode, which Git refuses beside the literal mode the rule's
/// children ask for. Where the directory above `top` holds a colon, which the variable that ends
/// the search cannot state, Git is asked which repository it finds from `top`, and the search
/// stays open where that repository's top level is `top` itself.
///
/// # Errors
///
/// `confined` returns a crash where `top` does not resolve, and where the directory above it
/// holds a colon and Git finds no repository whose top level is `top`.
fn confined(top: &Path, environ: &Environ) -> Result<Environ, Fault> {
    let mut given = without_pathspec_modes(environ.clone());
    match ceiling(top, environ) {
        Ok(Some(value)) => set(&mut given, CEILING, value),
        Ok(None) => (),
        Err(reason) => {
            let mut found = given.clone();
            for name in REPOSITORY_VARIABLES {
                remove(&mut found, name);
            }
            let level = git_ended(top, &found, &LEVEL.map(OsStr::new))?;
            if !level.status.success() || crate::kani::top::below(top, &level).is_some() {
                return Err(Crash::new(Text::from(reason)).into());
            }
        }
    }
    Ok(given)
}

/// The words of Git that list one path of a commit's tree with its size, the path read as it is
/// written and as no pattern.
const LISTING: [&str; 5] = ["--literal-pathspecs", "ls-tree", "-z", "-l", "--full-tree"];
/// The words ahead of each Git command of the frozen comparison: each path is read as it is
/// written, in the checkout's own work tree whatever the environment or the configuration names
/// as one, with no file-system monitor to vouch for a file, and with no lock Git can do without.
/// The comparison asks that of Git and does not rest on it: a command may still refresh the
/// index's record of a file's size and times, and it writes no file of the tree.
const IN_TREE: [&str; 5] = [
    "--no-optional-locks",
    "--literal-pathspecs",
    "--work-tree=.",
    "-c",
    "core.fsmonitor=false",
];
/// The words that name the tracked files a commit and the working tree hold otherwise.
const COMPARING: [&str; 4] = ["diff", "--name-only", "--no-renames", "-z"];
/// The words that name the working tree's files Git does not track, ignored ones among them.
const UNTRACKED: [&str; 3] = ["ls-files", "-z", "--others"];
/// The words that list the tracked files with the index's mark ahead of each: `H` for a file
/// whose bytes a comparison reads, and another letter for one it does not read.
const MARKED: [&str; 3] = ["ls-files", "-z", "-v"];

#[derive(Clone, Copy)]
pub(super) struct Side<'a> {
    top: &'a Path,
    environ: &'a Environ,
    /// The commit this side reads, and `None` for the working tree.
    commit: Option<&'a str>,
}

impl Side<'_> {
    /// `own` is the environment of each Git child of the rule: the side's, [`confined`] to the
    /// checkout's top, so the rule reads no commit, no list and no ledger of a repository that
    /// stands above a checkout with none of its own.
    fn own(&self) -> Result<Environ, Fault> {
        confined(self.top, self.environ)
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

    /// `walked` is what the walk of [`open_beneath`] reaches at `path` in the working tree.
    fn walked(&self, path: &str) -> Result<Reached, Fault> {
        let reached = open_beneath(self.top, &Text::from(path));
        Ok(reached.map_err(|refused: Refusal| {
            Crash::new(Text::from(format!("unreadable {path}: {refused}")))
        })?)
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
            let Reached::Opened(file, named) = self.walked(path)? else {
                return Ok(None);
            };
            let read = bounded_read(file, READ_LIMIT);
            return read
                .map(Some)
                .map_err(|unread| Fault::unread(&named, &unread));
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

    /// `json` reads the file at `path` through [`held_json`], and returns `None` for a file the
    /// side lacks and for one that is no UTF-8 or no strict JSON.
    pub(super) fn json(&self, path: &str) -> Result<Option<Value>, Fault> {
        Ok(self.file(path)?.and_then(|bytes| held_json(&bytes).ok()))
    }

    /// `changed` names the first file at or under one of `paths` that the working tree does not
    /// hold as this side's commit holds it, with how: a tracked file whose content or mode
    /// differs or that one of the two lacks, by Git's comparison of the commit with the working
    /// tree; a file of the working tree that Git does not track, an ignored one among them; and
    /// a tracked file that the index marks as unchanged, skipped or unmerged, whose bytes that
    /// comparison does not read, by the repository's own index. The working tree's own side names
    /// none. A difference that a conversion of the checkout hides from Git is none it names.
    ///
    /// # Errors
    ///
    /// `changed` returns a crash where Git cannot make the comparison or one of the listings.
    pub(super) fn changed(&self, paths: &[&str]) -> Result<Option<(String, &'static str)>, Fault> {
        let Some(commit) = self.commit else {
            return Ok(None);
        };
        let mut own = self.own()?;
        crate::environ::remove(&mut own, "GIT_INDEX_FILE");
        let asked = |command: &[&str]| -> Result<Vec<u8>, Fault> {
            let words = [&IN_TREE[..], command, &["--"], paths].concat();
            let words: Vec<&OsStr> = words.iter().map(OsStr::new).collect();
            let unread = format!("git {} cannot compare with {commit}", command[0]);
            let printed = git_read(self.top, &own, &words)?;
            Ok(printed.ok_or_else(|| Crash::new(Text::from(unread)))?)
        };
        let named = |entry: &[u8]| String::from_utf8_lossy(entry).into_owned();
        let first = |printed: &[u8], held: &dyn Fn(&[u8]) -> bool| {
            let mut entries = printed.split(|&byte| byte == 0);
            entries
                .find(|entry| !entry.is_empty() && held(entry))
                .map(named)
        };
        let differing = asked(&[&COMPARING[..], &[commit]].concat())?;
        if let Some(file) = first(&differing, &|_| true) {
            return Ok(Some((file, "differs from the base")));
        }
        if let Some(file) = first(&asked(&UNTRACKED)?, &|_| true) {
            return Ok(Some((file, "is a file Git does not track")));
        }
        let marked = first(&asked(&MARKED)?, &|entry| !entry.starts_with(b"H "));
        Ok(marked.map(|entry| {
            let file = entry.get(2..).unwrap_or_default().to_owned();
            let how = "stands in the index as unchanged, skipped or unmerged, so its bytes are not compared";
            (file, how)
        }))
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

    /// `reached` is the side of `commit`, an object id in 40 digits, where it is the whole id of a
    /// commit the checkout's `HEAD` reaches, and `None` for any other id: an id the repository
    /// lacks, an annotated tag's, and a part of an id where the repository's ids hold more
    /// digits. Git resolves the text as a commit, and only an answer that repeats the text is the
    /// commit it names. Both questions are asked of the checkout's own repository, as every Git
    /// child of the rule is, so no repository above it vouches for the commit.
    ///
    /// # Errors
    ///
    /// `reached` returns the crash of a question Git cannot answer, and of a checkout whose top
    /// cannot end Git's search.
    pub(super) fn reached(self, commit: &'a str) -> Result<Option<Side<'a>>, Fault> {
        let own = self.side;
        let named = format!("{commit}^{{commit}}");
        let resolving = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &named,
        ];
        let resolved = own.answer(&resolving)?;
        let whole = resolved.as_deref().map(<[u8]>::trim_ascii) == Some(commit.as_bytes());
        let reached =
            whole && (own.answer(&["merge-base", "--is-ancestor", commit, "HEAD"])?).is_some();
        Ok(reached.then(|| self.at(commit)))
    }

    /// `regular` tells whether the tree holds a regular file at `path`, reached through no link,
    /// by the walk that [`Side::file`] reads a file with. It reads none of the file's bytes.
    pub(super) fn regular(&self, path: &str) -> Result<bool, Fault> {
        Ok(below(path) && matches!(self.side.walked(path)?, Reached::Opened(..)))
    }

    /// The checkout's top.
    pub(super) fn top(&self) -> &'a Path {
        self.side.top
    }

    /// `holds` tells whether the tree holds an entry of any kind at `path`, by the walk that
    /// [`Side::file`] reads a file with: every end of it but a missing entry is an entry, a
    /// link, a path through a file and a name the system refuses among them.
    pub(super) fn holds(&self, path: &str) -> bool {
        let reached = open_beneath(self.side.top, &Text::from(path));
        !matches!(reached, Ok(Reached::Absent))
    }
}
