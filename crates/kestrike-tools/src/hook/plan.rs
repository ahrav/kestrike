//! [`Plan`] reads a push's ref lines one at a time and keeps, in first-seen order, each tip's checks, the
//! scan ranges, the tips whose chaos records are guarded, the commits the push may send under the record
//! directories, and the object ids the research-artifact scan reads.
//! It also keeps the base that each tip's admission names, which [`Plan::line`] reads for a line whose
//! checks hold `Check::Admit`.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;

use crate::environ::Environ;
use crate::git::{is_object_id, push_environ};
use crate::text::{Text, words};

use super::guard::{pushed_records, read_accounts, record_pathspecs, tip_records};
use super::reads::{
    Probe, Reads, admission_base, changes_ignore, chaos_entry, comparison_base, contract_paths,
    destination_refs, git, holds_check, holds_links_registry, links, null_id, remote_main_base,
    sent_commits, sources,
};
use super::table::{
    JUDGES_SOURCES, chaos_change, gameday_input, host_stop_input, host_stop_own, selection_input,
    suite_input, suite_own, tla_check_input, tla_check_own, validator_change,
};
use super::{Check, Failure, Held, Members, argument, checks_for, short};

/// The note of a ref line with no comparison base; `Display` writes
/// `<tip>: no comparison base; weakened-test scan skipped`, the tip cut to twelve code points.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped(Text);

impl fmt::Display for Skipped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: no comparison base; weakened-test scan skipped",
            short(&self.0)
        )
    }
}

/// The decisions for one push so far. Every Git read starts in [`push_environ`], built once at [`Plan::new`],
/// and the caller's probe runs once each read returns. `Debug` writes the decisions and leaves the
/// environment and the probe out.
pub struct Plan {
    environ: Environ,
    probe: Probe,
    tracked: Vec<OsString>,
    remote: bool,
    comparisons: HashMap<(Text, Check), Vec<Comparison>>,
    planned: Vec<(Text, Vec<Check>, Option<Text>)>,
    scans: Vec<(Text, Text)>,
    guarded: Vec<Text>,
    pushed: Vec<Text>,
    seen: HashSet<Text>,
    sent: Vec<Text>,
    sent_once: HashSet<Text>,
}

/// The destination ref and commit against which one selected chaos check runs.
#[derive(Clone, Debug)]
pub struct Comparison {
    pub reference: Text,
    pub base: Option<Text>,
    pub new_ref: bool,
}

impl fmt::Debug for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Plan")
            .field("tracked", &self.tracked)
            .field("remote", &self.remote)
            .field("planned", &self.planned)
            .field("comparisons", &self.comparisons)
            .field("scans", &self.scans)
            .field("guarded", &self.guarded)
            .field("pushed", &self.pushed)
            .field("sent", &self.sent)
            .finish_non_exhaustive()
    }
}

impl Plan {
    /// `new` starts the plan of a push to `destination`, the hook's first argument. A nonempty name reads
    /// `git remote` for the remotes whose refs [`destination_refs`] weighs. `probe` runs once each Git read
    /// of the plan returns, before the read's result is used, and an `Err` from it ends the read's step at
    /// once with [`Failure::Cancelled`] and its code.
    ///
    /// # Errors
    ///
    /// The read of `git remote` fails, or `probe` reports `Err` once it returns.
    pub fn new(destination: &OsStr, probe: Probe) -> Result<Self, Failure> {
        super::table::build_inputs()?;
        let environ = push_environ();
        let reads = Reads {
            environ: &environ,
            probe,
        };
        let name = Text::from_os(destination);
        let remotes: Vec<Text> = if name.is_empty() {
            Vec::new()
        } else {
            words(&git(reads, &["remote"])?).map(Text::from).collect()
        };
        let tracked: Vec<OsString> = destination_refs(&name, &remotes)
            .iter()
            .map(argument)
            .collect();
        let remote = !tracked.is_empty() && remotes.contains(&name);
        Ok(Self {
            environ,
            probe,
            tracked,
            remote,
            comparisons: HashMap::new(),
            planned: Vec::new(),
            scans: Vec::new(),
            guarded: Vec::new(),
            pushed: Vec::new(),
            seen: HashSet::new(),
            sent: Vec::new(),
            sent_once: HashSet::new(),
        })
    }

    /// `environ` is the environment of the plan's Git reads, which the scan and the checks start in too.
    pub fn environ(&self) -> &Environ {
        &self.environ
    }

    /// `reads` makes the plan's Git reads in its environment, each followed by its probe.
    fn reads(&self) -> Reads<'_> {
        Reads {
            environ: &self.environ,
            probe: self.probe,
        }
    }

    /// `scans` are the (base, tip) pairs the weakened-test scan reads, in first-seen order, each once.
    pub fn scans(&self) -> &[(Text, Text)] {
        &self.scans
    }

    /// `sent` is each full object id the research-artifact scan reads, once by its text, in first-seen
    /// order over the push's lines: a commit that `git rev-list` lists for a line, or a line's tip as the
    /// line gives it where no bound names a commit and the tip has no parent, which can be a root commit,
    /// an annotated tag at one or an object that is no commit.
    pub fn sent(&self) -> &[Text] {
        &self.sent
    }

    /// `checks` returns each tip that needs a check, in first-seen order, with its checks in run order.
    pub fn checks(&self) -> Vec<(&Text, Vec<Check>)> {
        self.planned
            .iter()
            .filter(|(_, checks, _)| !checks.is_empty())
            .map(|(tip, checks, _)| {
                let mut ordered = checks.clone();
                ordered.sort_unstable();
                (tip, ordered)
            })
            .collect()
    }

    /// Each ref line that selected `check` for `tip`, in push order. A new ref names the
    /// merge base with `refs/remotes/origin/main`; an absent merge base leaves it unknown.
    pub fn comparisons(&self, tip: &Text, check: Check) -> &[Comparison] {
        self.comparisons
            .get(&(tip.clone(), check))
            .map_or(&[], Vec::as_slice)
    }

    /// `admission_base` returns the base that the admission of `tip` names, as the first line of `tip`
    /// whose checks hold `Check::Admit` read it. `admission_base` matches `tip` against the full
    /// lowercase object id that [`Plan::checks`] gives. `None` stands for a tip the plan holds no entry
    /// for, a tip whose checks hold no `Check::Admit`, or a first admitting line that read no base.
    pub fn admission_base(&self, tip: &Text) -> Option<&Text> {
        self.planned
            .iter()
            .find(|(planned, _, _)| planned == tip)
            .and_then(|(_, _, base)| base.as_ref())
    }

    /// `object_ids` reads the local and the remote object id of one ref line, as the hook's caller decoded
    /// it from its input, and `None` for a blank line. Each id is a full object id, 40 or 64 hexadecimal
    /// digits, returned in lowercase, the form Git writes, so one commit has one text as a tip, a scan
    /// range and a Git argument, and a field reaches Git as a revision alone. It starts no Git read.
    ///
    /// # Errors
    ///
    /// A line that is not blank and has other than four fields, or whose second or fourth field is no
    /// full object id, is [`Failure::Malformed`] with the line as given.
    pub fn object_ids(line: &OsStr) -> Result<Option<(Text, Text)>, Failure> {
        let text = Text::from_os(line);
        if text.strip().is_empty() {
            return Ok(None);
        }
        let id = |field: &Text| {
            field
                .to_str()
                .map(str::to_ascii_lowercase)
                .filter(|id| is_object_id(id))
                .map(Text::from)
        };
        let fields = text.split();
        let ids = match fields.as_slice() {
            [_, local, _, remote] => id(local).zip(id(remote)),
            _ => None,
        };
        ids.map(Some).ok_or(Failure::Malformed(text))
    }

    /// `line` adds one ref line, as the hook's caller decoded it from its input. A line with no comparison
    /// base gives `note` its [`Skipped`] note once the base and the links registry are read, before the
    /// line's later reads. Only a line whose own checks hold `Check::Admit` reads the admission's base,
    /// before its pushed commits. A line whose remote commit this clone lacks, at a tip that holds
    /// the ledger, selects the receipt replay, and the row's comparison refuses that commit as its
    /// base. At a tip without the ledger no row compares with the remote commit, so `line` refuses
    /// such a line itself, ahead of its later reads and of its note. Every other line with a
    /// base, at a tip that holds the ledger, whose changed files selected no receipt replay reads the entry at `chaos` of both trees, as
    /// [`chaos_differs`] states, and selects the replay where the two differ, as they do in a
    /// directory alone. A line that makes a new ref and still selected no receipt replay asks the
    /// remote `origin` for its `main` before the
    /// admission's base, as [`fresh_replay`] states, and selects the replay where that commit's
    /// merge base with the tip shows a chaos change or stays unknown. `line` reads the commits
    /// it sends last, in up to five Git reads. If any of these reads fails or refuses the line, `line` leaves the plan
    /// unchanged.
    ///
    /// # Errors
    ///
    /// A line [`Plan::object_ids`] refuses is [`Failure::Malformed`] before any Git read of the line
    /// starts, a failed read is its error, and a probe that reports `Err` once a read returns is
    /// [`Failure::Cancelled`]. An answer of `git merge-base` for `refs/remotes/origin/main`, a commit or
    /// no shared history, where the listing of refs under that name held no line equal to it, is
    /// [`Failure::Form`]. A `git ls-tree` listing of the entries at asked paths that exits 0 and holds a
    /// record of another form than a blob's, a tree's or a submodule's at one of those paths or below
    /// one, or two
    /// records for one asked path, is [`Failure::Form`] too. A line whose tip has a parent while no bound of its
    /// sent commits names a
    /// commit, a line that takes the push's sent commits past [`super::SENT_LIMIT`], each commit
    /// counted once, and a line whose remote commit this clone lacks while its tip holds no
    /// `chaos/ledger.json` is [`Failure::Refused`].
    pub fn line(&mut self, line: &OsStr, note: impl FnOnce(Skipped)) -> Result<(), Failure> {
        let Some((local, remote)) = Self::object_ids(line)? else {
            return Ok(());
        };
        if null_id(&local) {
            return Ok(());
        }
        let reads = self.reads();
        let base = comparison_base(reads, &local, &remote)?;
        let (ledger, frozen) = contract_paths(reads, &local)?;
        let unread = !null_id(&remote) && base.as_ref() != Some(&remote);
        if unread && !ledger {
            // No row of a tip without the ledger compares with the remote commit, so no read
            // of the push shows what the destination's tree holds there.
            let reference = &Text::from_os(line).split()[2];
            return Err(Failure::Refused(format!(
                "{local}: the commit it replaces at {reference} was not read: this clone lacks \
                 {remote}, which the destination holds there; fetch {reference} from the \
                 destination and push again"
            )));
        }
        let (mut checks, guard) = match &base {
            None => {
                let registry = holds_links_registry(reads, &local)?;
                note(Skipped(local.clone()));
                (reads.probe)().map_err(Failure::Cancelled)?;
                (unbased_checks(reads, &local, registry, ledger)?, true)
            }
            Some(base) => {
                let links = links(reads, &local)?;
                let paths = changed_paths(reads, base, &local)?;
                let affected = match frozen {
                    Some(frozen) => validator_change(&paths, &frozen)?,
                    None => false,
                };
                let checks = based_checks(
                    reads,
                    base,
                    &local,
                    &paths,
                    links.as_ref(),
                    affected,
                    ledger,
                )?;
                (checks, chaos_change(&paths))
            }
        };
        if unread {
            // The fallback diff cannot exclude a change to a chaos input at the missing remote
            // tip. The tip holds the ledger here, since a tip without it was refused above.
            for check in [Check::Contract, Check::Replay] {
                if !checks.contains(&check) {
                    checks.push(check);
                }
            }
            if !checks.contains(&Check::Judges) && holds_check(reads, &local, Check::Judges)? {
                checks.push(Check::Judges);
            }
        }
        if ledger
            && !checks.contains(&Check::Replay)
            && let Some(base) = &base
            && (chaos_differs(reads, base, &local)?
                || (null_id(&remote) && fresh_replay(reads, base, &local)?))
        {
            checks.push(Check::Replay);
        }
        let mut admitted = if checks.contains(&Check::Admit) {
            admission_base(reads, &local)?
        } else {
            None
        };
        let known = base.as_ref() == Some(&remote);
        let held = known.then_some(&remote);
        let commits = self.record_commits(&local, held)?;
        let sent = sent_commits(
            reads,
            &local,
            held,
            &self.tracked,
            self.remote,
            &self.sent_once,
        )?;
        let paired: Vec<_> = checks
            .iter()
            .copied()
            .filter(|check| matches!(check, Check::Contract | Check::Replay | Check::Judges))
            .collect();
        if !paired.is_empty() {
            let new_ref = null_id(&remote);
            let old = if new_ref {
                base.clone()
            } else {
                Some(remote.clone())
            };
            let reference = Text::from_os(line).split()[2].clone();
            for check in paired {
                self.comparisons
                    .entry((local.clone(), check))
                    .or_default()
                    .push(Comparison {
                        reference: reference.clone(),
                        base: old.clone(),
                        new_ref,
                    });
            }
        }
        if let Some(base) = base {
            let pair = (base, local.clone());
            if !self.scans.contains(&pair) {
                self.scans.push(pair);
            }
        }
        if guard && !self.guarded.contains(&local) {
            self.guarded.push(local.clone());
        }
        for commit in commits {
            if self.seen.insert(commit.clone()) {
                self.pushed.push(commit);
            }
        }
        for commit in sent {
            self.sent_once.insert(commit.clone());
            self.sent.push(commit);
        }
        let (_, planned, planned_base) =
            match self.planned.iter().position(|(tip, _, _)| *tip == local) {
                Some(at) => &mut self.planned[at],
                None => {
                    self.planned.push((local, Vec::new(), None));
                    self.planned.last_mut().expect("a tip was just added")
                }
            };
        for check in checks {
            if !planned.contains(&check) {
                if check == Check::Admit {
                    *planned_base = admitted.take();
                }
                planned.push(check);
            }
        }
        Ok(())
    }

    /// `record_commits` lists the commits under the record directories that `local` reaches and the
    /// destination is not known to hold: those the remote-tracking refs of the destination reach, and `held`
    /// and its ancestors, the remote commit of a line whose comparison base it is.
    fn record_commits(&self, local: &Text, held: Option<&Text>) -> Result<Vec<Text>, Failure> {
        let mut args = vec![
            OsString::from("rev-list"),
            "--full-history".into(),
            argument(local),
        ];
        if held.is_some() || !self.tracked.is_empty() {
            args.push("--not".into());
            args.extend(held.map(argument));
            args.extend(self.tracked.iter().cloned());
        }
        args.push("--".into());
        args.extend(record_pathspecs());
        Ok(words(&git(self.reads(), &args)?).map(Text::from).collect())
    }

    /// `guard` returns the chaos record guard's failures in order: each guarded tip's refused entries, then
    /// the refused records of the pushed commits, then each record read that holds what may be an AWS
    /// account number, is not JSON or cannot be read.
    ///
    /// # Errors
    ///
    /// A failed Git read, a tree entry or a raw diff record of another form than Git's manual gives, and a
    /// probe that reports `Err` once a read returns, which is [`Failure::Cancelled`].
    pub fn guard(&self) -> Result<Vec<String>, Failure> {
        let reads = self.reads();
        let mut failures = Vec::new();
        let mut records = Vec::new();
        for commit in &self.guarded {
            let (found, held) = tip_records(reads, commit)?;
            failures.extend(found);
            records.extend(held);
        }
        let (found, held) = pushed_records(reads, &self.pushed)?;
        failures.extend(found);
        records.extend(held);
        failures.extend(read_accounts(reads, &records)?);
        Ok(failures)
    }
}

/// `changed_paths` lists the paths that differ between `base` and `local`, each named from the top level.
fn changed_paths(reads: Reads<'_>, base: &Text, local: &Text) -> Result<Vec<String>, Failure> {
    let listed = git(
        reads,
        &[
            OsString::from("diff"),
            "--no-renames".into(),
            "--no-relative".into(),
            "--ignore-submodules=none".into(),
            "--name-only".into(),
            "-z".into(),
            argument(base),
            argument(local),
        ],
    )?;
    Ok(listed
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect())
}

/// `chaos_differs` holds where the trees of `base` and `local` hold different entries at `chaos`,
/// by [`chaos_entry`]: another kind of entry, another object id, or an entry in one tree alone.
/// The paths of [`changed_paths`] name files, so they leave out a directory that one tree holds
/// with no file below it, and the entry's object id covers it.
fn chaos_differs(reads: Reads<'_>, base: &Text, local: &Text) -> Result<bool, Failure> {
    Ok(chaos_entry(reads, base)? != chaos_entry(reads, local)?)
}

/// `fresh_replay` holds where the replay's row is needed at the base the remote gives a new ref
/// now, while `base`, the merge base with this clone's record of `origin/main`, selected none.
/// It asks [`remote_main_base`] for the merge base of `local` and the remote's `main`. Where
/// that commit is `base` the record is fresh and the row stays unselected. Where it is another
/// commit, the row is selected when [`chaos_differs`] holds for it and `local`. Where it is
/// unknown the row is selected. The selected row then refuses its comparison
/// with `base`, which the hook reads against the remote again before the base's replay.
fn fresh_replay(reads: Reads<'_>, base: &Text, local: &Text) -> Result<bool, Failure> {
    Ok(match remote_main_base(reads, local)? {
        Some(fresh) if fresh == *base => false,
        Some(fresh) => chaos_differs(reads, &fresh, local)?,
        None => true,
    })
}

/// For a tip with no comparison base, `unbased_checks` always includes `Admit` and `Reconcile`, behind
/// `SelectTests` where `holds_check` returns true for it. It includes `Links` when `registry` is true,
/// or the tip holds the links tool. `registry` is true when the tip contains an entry at `LINKS_REGISTRY`
/// or a symlink at an ancestor of `LINKS_REGISTRY`. It includes each of
/// `LinksSelfTest`, `Judges`, `Gameday`, `HostStop`, `Suite` and `TlaCheck` when `holds_check` returns
/// true for that check. When `holds_check` returns true for `Contract`, `unbased_checks` includes
/// `Contract` followed immediately by `Replay`.
fn unbased_checks(
    reads: Reads<'_>,
    local: &Text,
    registry: bool,
    ledger: bool,
) -> Result<Vec<Check>, Failure> {
    let mut checks = Vec::new();
    if holds_check(reads, local, Check::SelectTests)? {
        checks.push(Check::SelectTests);
    }
    if holds_check(reads, local, Check::Admit)? {
        checks.push(Check::Admit);
    }
    checks.push(Check::Reconcile);
    if registry || holds_check(reads, local, Check::Links)? {
        checks.push(Check::Links);
    }
    if holds_check(reads, local, Check::LinksSelfTest)? {
        checks.push(Check::LinksSelfTest);
    }
    if ledger {
        checks.extend([Check::Contract, Check::Replay]);
    }
    for check in [
        Check::Judges,
        Check::Gameday,
        Check::HostStop,
        Check::Suite,
        Check::TlaCheck,
    ] {
        if holds_check(reads, local, check)? {
            checks.push(check);
        }
    }
    Ok(checks)
}

/// `based_checks` calls `holds_check` for a check only when `paths` holds a change to that check's
/// inputs.
fn based_checks(
    reads: Reads<'_>,
    base: &Text,
    local: &Text,
    paths: &[String],
    links: Option<&Members>,
    validator_changed: bool,
    ledger: bool,
) -> Result<Vec<Check>, Failure> {
    let changed = |list: &[&str]| paths.iter().any(|path| list.contains(&path.as_str()));
    let any = |test: fn(&str) -> bool| paths.iter().any(|path| test(path));
    let sources = sources(reads, local)?;
    let ignore_changed = changes_ignore(reads, base, local, paths)?;
    let selected = ignore_changed || any(selection_input);
    let held = Held {
        contract: ledger,
        select_tests: selected && holds_check(reads, local, Check::SelectTests)?,
        admit: selected && holds_check(reads, local, Check::Admit)?,
        judges: (validator_changed || changed(&JUDGES_SOURCES))
            && holds_check(reads, local, Check::Judges)?,
        replay: chaos_change(paths) && ledger,
        gameday: any(gameday_input) && holds_check(reads, local, Check::Gameday)?,
        host_stop: !any(host_stop_own)
            && any(host_stop_input)
            && holds_check(reads, local, Check::HostStop)?,
        suite: !any(suite_own) && any(suite_input) && holds_check(reads, local, Check::Suite)?,
        tla_check: !any(tla_check_own)
            && any(tla_check_input)
            && holds_check(reads, local, Check::TlaCheck)?,
    };
    Ok(checks_for(
        paths,
        sources.as_ref(),
        links,
        ignore_changed,
        validator_changed,
        held,
    ))
}
