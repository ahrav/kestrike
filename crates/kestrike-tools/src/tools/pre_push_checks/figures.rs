//! Each pushed tip whose pages changed is judged against its fork from `refs/remotes/origin/main`, so the
//! scan also covers pages that earlier pushes of the branch changed. A push publishes every commit it sends:
//! each other sent commit that changes a page is judged for the text that the tip no longer holds.

use std::ffi::OsString;
use std::io;
use std::os::fd::AsFd;

use crate::environ::Environ;
use crate::git::{self, GitError};
use crate::hook::{Failure, Plan, argument, short};
use crate::text::Text;
use crate::tools::no_python::{output, started};
use crate::tools::scan_document_figures::{NAME, Range, scan};

use super::{Exit, cancel, say};

const MAIN: &str = "refs/remotes/origin/main";

const PAGES: &str = ":(top)docs";

/// A ref line of the push: its comparison base and its tip.
struct Line<'a> {
    base: Option<&'a Text>,
    tip: &'a Text,
}

/// The commits of one scan. `at` is the commit that the scan judges in the place of `tip`.
#[derive(PartialEq, Eq)]
struct Scanned {
    base: Option<Text>,
    tip: Text,
    at: Option<Text>,
}

impl Scanned {
    fn judged(&self) -> &Text {
        self.at.as_ref().unwrap_or(&self.tip)
    }

    /// `options` writes the scan's base, and its tip where `ends` holds or the scan judges another commit,
    /// with each id as `written` gives it.
    fn options(&self, ends: bool, written: impl Fn(&Text) -> String) -> String {
        let mut options = String::new();
        if let Some(base) = &self.base {
            options.push_str(&format!(" --base {}", written(base)));
        }
        if ends || self.at.is_some() {
            options.push_str(&format!(" --head {}", written(&self.tip)));
        }
        if let Some(at) = &self.at {
            options.push_str(&format!(" --at {}", written(at)));
        }
        options
    }
}

/// `read` returns what Git writes for `args`. It is an error where Git writes an `error:` or `fatal:` line,
/// also behind exit 0, so a listing that Git cut short never reads as one with no page.
fn read(environ: &Environ, args: &[&str]) -> Result<String, Failure> {
    let start = |args: &[&str], piped: bool| started(environ, args, piped);
    let failed = |sentence| Failure::Git(GitError::Failed(sentence));
    let listed = output(&start, args).map_err(failed)?;
    Ok(String::from_utf8_lossy(&listed).into_owned())
}

fn changes_pages(environ: &Environ, base: &Text, tip: &Text) -> Result<bool, Failure> {
    let listed = read(
        environ,
        &[
            "diff",
            "--no-renames",
            "--no-relative",
            "--ignore-submodules=none",
            "--name-only",
            "-z",
            &base.to_string(),
            &tip.to_string(),
            "--",
            PAGES,
        ],
    )?;
    Ok(!listed.is_empty())
}

/// `main_fork` returns the merge base of `refs/remotes/origin/main` and `tip`. It returns `None` in a clone that
/// lists no ref of that full name and where the two share no history.
pub(super) fn main_fork(environ: &Environ, tip: &Text) -> Result<Option<Text>, Failure> {
    let listed = read(environ, &["for-each-ref", "--format=%(refname)", MAIN])?;
    if !listed.lines().any(|name| name == MAIN) {
        return Ok(None);
    }
    let fork = git::merge_base(environ, OsString::from(MAIN), argument(tip))?;
    Ok(fork.as_deref().map(Text::from))
}

/// `passing` returns the commits below the tip of `line` that the push sends and that change a page, also one
/// that an earlier line sends: a line's fork decides which figures are free, and two lines can have two forks.
fn passing(plan: &Plan, line: &Line<'_>) -> Result<Vec<Text>, Failure> {
    let (tip, base) = (line.tip.to_string(), line.base.map(Text::to_string));
    let mut args = vec!["rev-list", "--full-history", &tip];
    if let Some(base) = &base {
        args.extend(["--not", base]);
    }
    args.extend(["--", PAGES]);
    Ok(read(plan.environ(), &args)?
        .split_whitespace()
        .map(Text::from)
        .filter(|commit| commit != line.tip && plan.sent().contains(commit))
        .collect())
}

fn scans(plan: &Plan, line: &Line<'_>) -> Result<Vec<Scanned>, Failure> {
    let environ = plan.environ();
    let probe = || cancel::check().map_err(Failure::Cancelled);
    let changed = match line.base {
        Some(base) => changes_pages(environ, base, line.tip)?,
        None => true,
    };
    probe()?;
    let passing = passing(plan, line)?;
    probe()?;
    if !changed && passing.is_empty() {
        return Ok(Vec::new());
    }
    let base = match line.base {
        Some(base) => Some(main_fork(environ, line.tip)?.unwrap_or_else(|| base.clone())),
        None => None,
    };
    let scanned = |at| Scanned {
        base: base.clone(),
        tip: line.tip.clone(),
        at,
    };
    let tip = changed.then(|| scanned(None));
    Ok(tip
        .into_iter()
        .chain(passing.into_iter().map(|at| scanned(Some(at))))
        .collect())
}

/// `failures` scans the pages of every ref line of `plan`. `unbased` holds the tip of each line that has no
/// comparison base; [`Plan::scans`] holds the pair of every other line.
pub(super) fn failures(plan: &Plan, unbased: &[Text]) -> Result<Vec<String>, Exit> {
    let based = plan.scans().iter().map(|(base, tip)| Line {
        base: Some(base),
        tip,
    });
    let unbased = unbased.iter().map(|tip| Line { base: None, tip });
    let mut failures = Vec::new();
    let mut judged: Vec<Scanned> = Vec::new();
    for line in based.chain(unbased) {
        let planned = scans(plan, &line);
        cancel::check()?;
        for scanned in planned.map_err(|failure| super::refused(&failure))? {
            if judged.contains(&scanned) {
                continue;
            }
            let said = say(&format!(
                "pre-push: {}: tool.sh {NAME}{}",
                short(scanned.judged()),
                scanned.options(false, short)
            ));
            cancel::check()?;
            said?;
            let ids = (
                scanned.base.as_ref().map(argument),
                argument(&scanned.tip),
                scanned.at.as_ref().map(argument),
            );
            let range = Range {
                base: ids.0.as_deref(),
                head: &ids.1,
                at: ids.2.as_deref(),
            };
            let code = scan(plan.environ(), &range, io::stderr().as_fd());
            cancel::check()?;
            if code != 0 {
                failures.push(format!(
                    "scripts/tool.sh {NAME}{}",
                    scanned.options(true, Text::to_string)
                ));
            }
            judged.push(scanned);
        }
    }
    Ok(failures)
}
