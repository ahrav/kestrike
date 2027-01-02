//! A push is refused for a row of a workload file that the pushed range itself left off its file. The step
//! compares each row of `inputs` of each workload file at a pushed tip with the file that it names, by the
//! comparison of the tool `workload-inputs`, and holds the table of later digests to the same comparison:
//! each line of the table is a row that states the digest its file has now.
//!
//! Where a range changes no list and no listed file, the step prints nothing. Otherwise a row that is off its
//! file passes where the table states the file's digest, and where the range's base or the tip's merge base
//! with `refs/remotes/origin/main` holds the same row off in the same way. No row passes by a base where the
//! table of either base states the row's file and the tip's does not: the range took that line out. A line of
//! the table that is off passes by a base alone. A list that does not read at the tip ends the push with
//! [`UNREAD`]; at a base it lets no row pass.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use crate::environ::Environ;
use crate::git::{self, GitError};
use crate::hook::{Failure, Plan, short};
use crate::python::hexdigest;
use crate::text::Text;
use crate::tools::no_python::{Entry, LISTING, Tree, entered_of, started};
use crate::tools::workload_inputs::{Off, Row, blob_at, formed, off, rows};

use super::{Exit, cancel, fail, figures, refused, say};

const WORKLOADS: &str = "verification/measurement/targets/workload-";

const TABLE: &str = "verification/measurement/targets/later-digests.tsv";

/// The exit code of a push whose tip holds a workload file or a table that does not read.
const UNREAD: Exit = 3;

const REMEDY: &str = "record the row in the same change where the kind's entry lets a row be recorded anew; \
                      where a seal holds the list, leave the list and state the file's new digest in \
                      `later-digests.tsv` in the same change";

/// What a commit holds: the entries of its tree, by its path the rows of each workload file and the lines of
/// the table, and each row that is off its file behind the path of its list. `off` is the reason where a list
/// or a listed file does not read.
struct Held {
    entries: Vec<Entry>,
    lists: BTreeMap<String, Vec<Row>>,
    off: Result<Vec<(String, Off)>, String>,
}

impl Held {
    fn rows(&self) -> impl Iterator<Item = (&str, &Row)> {
        let lists = self.lists.iter();
        lists.flat_map(|(list, rows)| rows.iter().map(move |row| (list.as_str(), row)))
    }

    /// `named` returns the rows of the workload files that name `path`.
    fn named(&self, path: &str) -> Vec<(&str, &Row)> {
        let names = |(list, row): &(&str, &Row)| *list != TABLE && row.path == path;
        self.rows().filter(names).collect()
    }

    /// `stated` returns the digest that the table states for `path`.
    fn stated(&self, path: &str) -> Option<&str> {
        let mut lines = self.lists.get(TABLE).into_iter().flatten();
        Some(lines.find(|row| row.path == path)?.sha256.as_str())
    }

    /// `behind` returns a row of a workload file that names `path` and is off.
    fn behind(&self, path: &str) -> Option<&Off> {
        let mut rows = self.off.iter().flatten();
        let (_, off) = rows.find(|(list, off)| *list != TABLE && off.row.path == path)?;
        Some(off)
    }

    /// `records` holds where `path` is off a row of a workload file and the table states its digest.
    fn records(&self, path: &str) -> bool {
        let found = self.behind(path).and_then(|off| off.found.as_deref());
        found.is_some() && found == self.stated(path)
    }
}

/// `table` reads the table of later digests: one line for a file, its path, a tab and its SHA-256, in the
/// order of the paths.
fn table(bytes: &[u8]) -> Result<Vec<Row>, String> {
    let text = std::str::from_utf8(bytes).map_err(|error| format!("no UTF-8: {error}"))?;
    let mut lines: Vec<Row> = Vec::new();
    for (at, line) in text.split_terminator('\n').enumerate() {
        let place = format!("line {}: ", at + 1);
        let (path, sha256) = line
            .split_once('\t')
            .ok_or_else(|| format!("{place}no tab stands between a path and a SHA-256"))?;
        match lines.last().map(|last| last.path.as_str().cmp(path)) {
            Some(Ordering::Equal) => return Err(format!("{place}a second line for {path:?}")),
            Some(Ordering::Greater) => {
                return Err(format!("{place}{path:?} is out of the order of the paths"));
            }
            _ => lines.push(formed(&place, path, sha256)?),
        }
    }
    Ok(lines)
}

/// `read` reads each list from its bytes. A line of the table for a file that no workload file names is an
/// error.
fn read(blobs: BTreeMap<&str, Vec<u8>>) -> Result<BTreeMap<String, Vec<Row>>, String> {
    let mut lists = BTreeMap::new();
    for (path, bytes) in blobs {
        let read = if path == TABLE { table } else { rows };
        let rows = read(&bytes).map_err(|why| format!("{path}: {why}"))?;
        lists.insert(path.to_owned(), rows);
    }
    let workloads = lists.iter().filter(|(list, _)| *list != TABLE);
    let named: BTreeSet<&str> = workloads
        .flat_map(|(_, rows)| rows)
        .map(|row| &*row.path)
        .collect();
    let mut lines = lists.get(TABLE).into_iter().flatten();
    match lines.find(|line| !named.contains(&*line.path)) {
        Some(Row { path, .. }) => Err(format!("{TABLE}: no workload file names {path}")),
        None => Ok(lists),
    }
}

/// `blobs` reads each of `paths` at which `entries` holds a file. The inner error names a path at which they
/// hold a link or a submodule, or whose blob the object store lacks.
fn blobs<'a>(
    environ: &Environ,
    entries: &[Entry],
    paths: BTreeSet<&'a str>,
) -> Result<Result<BTreeMap<&'a str, Vec<u8>>, String>, Exit> {
    let id = |path| {
        Some(
            blob_at(entries, path)
                .transpose()?
                .map(|id| (path, id.to_owned())),
        )
    };
    let held: Result<Vec<_>, String> = paths.into_iter().filter_map(id).collect();
    let (paths, ids): (Vec<_>, Vec<_>) = match held {
        Ok(held) => held.into_iter().unzip(),
        Err(why) => return Ok(Err(why)),
    };
    let read = git::blob_bytes(environ, &ids);
    cancel::check()?;
    let read = read.map_err(|error| refused(&error.into()))?;
    let lacks = |path| format!("{path}: the object store lacks its blob");
    let paired = paths.into_iter().zip(read);
    Ok(paired
        .map(|(path, bytes)| Ok((path, bytes.ok_or_else(|| lacks(path))?)))
        .collect())
}

fn held(environ: &Environ, commit: &Text) -> Result<Held, Exit> {
    let start = |args: &[&str], piped: bool| started(environ, args, piped);
    let listed = entered_of(&start, Tree::Commit(&commit.to_string()), LISTING);
    cancel::check()?;
    let failed = |sentence| refused(&Failure::Git(GitError::Failed(sentence)));
    let entries = listed.map_err(failed)?;
    let list = |path: &&str| {
        let kind = path
            .strip_prefix(WORKLOADS)
            .and_then(|rest| rest.strip_suffix(".json"));
        *path == TABLE || kind.is_some_and(|kind| !kind.contains('/'))
    };
    let paths = entries
        .iter()
        .filter_map(|(path, _)| std::str::from_utf8(path).ok());
    let (lists, off) = match blobs(environ, &entries, paths.filter(list).collect())?.and_then(read)
    {
        Err(why) => (BTreeMap::new(), Err(why)),
        Ok(lists) => {
            let files = lists.values().flatten().map(|row| &*row.path).collect();
            let compared = blobs(environ, &entries, files)?.and_then(|files| {
                let mut all = Vec::new();
                for (list, rows) in &lists {
                    let off = off(rows, |path| {
                        Ok(files.get(path).map(|bytes| hexdigest(bytes)))
                    })?;
                    all.extend(off.into_iter().map(|off| (list.clone(), off)));
                }
                Ok(all)
            });
            (lists, compared)
        }
    };
    Ok(Held {
        entries,
        lists,
        off,
    })
}

/// `changed` returns each file that a list of `from` or of `tip` names and that the two hold with other
/// bytes, and `None` where no such file stands, the lists are the same and both commits read.
fn changed<'a>(from: &'a Held, tip: &'a Held) -> Option<BTreeSet<&'a str>> {
    let differ = |path: &&str| blob_at(&from.entries, path) != blob_at(&tip.entries, path);
    let listed = from.rows().chain(tip.rows()).map(|(_, row)| &*row.path);
    let files: BTreeSet<&str> = listed.filter(differ).collect();
    let mut lists = from.lists.keys().chain(tip.lists.keys());
    let read = from.off.is_ok() && tip.off.is_ok();
    let same = read && files.is_empty() && !lists.any(|list| differ(&&**list));
    (!same).then_some(files)
}

/// `end` says what states the digest of `path` at `tip`, a file that the range changed.
fn end(from: &Held, tip: &Held, path: &str) -> String {
    let (rows, line) = (tip.named(path), tip.stated(path));
    let end = match tip.behind(path) {
        Some(_) if tip.records(path) => return "stated in later-digests.tsv".to_owned(),
        Some(_) => return "off its row, and no line states it".to_owned(),
        None if rows.is_empty() => "named by no workload file any more",
        None if rows == from.named(path) => "back at its rows",
        None => "stated in its rows",
    };
    let line = match (from.stated(path), line) {
        (Some(_), None) => ", with its line gone",
        (_, Some(_)) => ", with its line left",
        (None, None) => "",
    };
    format!("{end}{line}")
}

fn told(line: &str) -> Result<(), Exit> {
    let said = say(&format!("pre-push: {line}"));
    cancel::check()?;
    said
}

/// `verdict` says why `listed`, a row that is off in `here`, passes. Its error is the word that refuses the
/// row and the cure: the line that the table lacks, where one can stand.
fn verdict(
    here: &Held,
    bases: &[(&Text, &Held)],
    listed: &(String, Off),
) -> Result<String, (String, String)> {
    let (list, off) = listed;
    let path = &*off.row.path;
    let records = |held: &Held| *list != TABLE && held.records(path);
    let same = |held: &Held| held.off.iter().flatten().any(|row| row == listed);
    if records(here) {
        return Ok("later-digests.tsv states it".to_owned());
    }
    let lost = bases.iter().find(|(_, held)| records(held));
    let word = match (lost, bases.iter().find(|(_, held)| same(held))) {
        (Some((base, _)), _) => format!("refused, since its line at {} is gone", short(base)),
        (None, Some((base, _))) => {
            let base = short(base);
            return Ok(format!("no record, and off in the same way at {base}"));
        }
        (None, None) => "refused".to_owned(),
    };
    let cure = match &off.found {
        Some(found) if here.behind(path).is_some() => format!("{path}\t{found}"),
        Some(_) => format!("pre-push: each row of {path} states its digest, so take its line out"),
        None => format!("pre-push: no line can state {path}, which is absent"),
    };
    Err((word, cure))
}

/// `unread` ends the push on `why`, which opens with the path of the file that does not read. It says so
/// where one of `bases` holds that file with the same fault, since then the range did not turn it.
fn unread(at: &str, here: &Held, bases: &[(&Text, &Held)], why: &str) -> Exit {
    let path = why.split(": ").next().unwrap_or_default();
    let same = |held: &Held| {
        let fault = held.off.as_ref().err().is_some_and(|other| other == why);
        fault && blob_at(&held.entries, path) == blob_at(&here.entries, path)
    };
    let aside = bases.iter().find(|(_, held)| same(held)).map(|(base, _)| {
        let base = short(base);
        format!("; the range did not turn this file, which {base} holds with the same fault")
    });
    let aside = aside.unwrap_or_default();
    fail(&format!("pre-push: {at}: {why}{aside}"), UNREAD)
}

/// `range` prints each row that is off at `tip` and each listed file that the range changed. It returns each
/// row that refuses the push with its cure. A tip with no `base` has no range, so no file counts as changed.
fn range(
    environ: &Environ,
    base: Option<&Text>,
    tip: &Text,
) -> Result<Vec<(String, String)>, Exit> {
    let at = short(tip);
    let here = held(environ, tip)?;
    let from = base.map(|base| held(environ, base)).transpose()?;
    let changed = from.as_ref().map(|from| changed(from, &here));
    if changed == Some(None) {
        return Ok(Vec::new());
    }
    let fork = figures::main_fork(environ, tip);
    cancel::check()?;
    let fork = fork
        .map_err(|failure| refused(&failure))?
        .filter(|fork| Some(fork) != base);
    let forked = fork.as_ref().map(|fork| held(environ, fork)).transpose()?;
    let based = base.zip(from.as_ref()).into_iter();
    let bases: Vec<_> = based.chain(fork.as_ref().zip(forked.as_ref())).collect();
    let rows = here.off.as_ref();
    let rows = rows.map_err(|why| unread(&at, &here, &bases, why))?;
    for (base, held) in &bases {
        if let Err(why) = &held.off {
            told(&format!("{at}: no row passes by {}: {why}", short(base)))?;
        }
    }
    let mut refusals = Vec::new();
    for listed in rows {
        let said = format!("{}: {}", listed.0, listed.1);
        let end = verdict(&here, &bases, listed).unwrap_or_else(|(word, cure)| {
            refusals.push((said.clone(), cure));
            word
        });
        told(&format!("{at}: {said}: {end}"))?;
    }
    if let (Some(from), Some(Some(paths))) = (&from, changed) {
        for path in paths {
            let end = end(from, &here, path);
            told(&format!("{at}: {path} changed in the range: {end}"))?;
        }
    }
    Ok(refusals)
}

/// `judged` compares the lists of each pushed range. It returns the failures, one for each row that refuses
/// the push, and the lines that stand behind them. `unbased` holds the tip of each ref line that has no
/// comparison base.
pub(super) fn judged(plan: &Plan, unbased: &[Text]) -> Result<(Vec<String>, Vec<String>), Exit> {
    let based = plan.scans().iter().map(|(base, tip)| (Some(base), tip));
    let mut refusals = Vec::new();
    for (base, tip) in based.chain(unbased.iter().map(|tip| (None, tip))) {
        refusals.extend(range(plan.environ(), base, tip)?);
    }
    let (failures, cures): (Vec<String>, BTreeSet<String>) = refusals.into_iter().unzip();
    let remedy = failures.first().map(|_| format!("pre-push: {REMEDY}"));
    Ok((failures, remedy.into_iter().chain(cures).collect()))
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    /// The command that prints the lines which the table of a commit lacks: this case at that commit.
    const COMMAND: &str = "cargo test -p kestrike-tools --lib -- the_checkout_s_table_states";

    /// The table of the commit that the checkout stands at states each listed file that is off a row, each
    /// at the digest that the file has. A failure prints what the push prints: the cure and each missing line.
    #[test]
    fn the_checkout_s_table_states_each_listed_file_that_is_off_a_row() {
        let _unsignalled = super::super::unsignalled();
        let environ = git::push_environ();
        let head = git::git(&environ, &["rev-parse", "HEAD"]).expect("the checkout has a commit");
        let held = held(&environ, &Text::from(head.trim())).expect("Git reads the commit");
        let off = held.off.as_ref().expect("each list and each file reads");
        let refused = off.iter().filter_map(|row| verdict(&held, &[], row).err());
        let cures: BTreeSet<String> = refused.map(|(_, cure)| cure).collect();
        let lines: Vec<String> = cures.into_iter().collect();
        assert!(
            lines.is_empty(),
            "{REMEDY}\n{}\nprinted by: {COMMAND}",
            lines.join("\n")
        );
        assert!(held.lists.len() > 1, "the commit holds the lists");
    }
}
