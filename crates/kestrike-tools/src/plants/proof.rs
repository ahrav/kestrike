//! Steps 1 and 2 of a plant: the check that its patch applies in its worktree, and the proof's reruns on
//! the head and on the plant in the proof's worktree.
//!
//! The proof's worktree, `<work>/proof/tree`, holds the run's `Cargo.lock`, written by the run or
//! tracked by the head with the same bytes; the proof reruns use the target directory
//! `<work>/proof/target`, resolve from that lockfile, and start the head's helper from
//! its copy under `<work>/proof/scripts/`, beside the copy of the selector, outside the tree a patch
//! changes. The verdict check is the staged helper's own: once the helpers are copied, and after each
//! rerun that exits 0 or 1, the run asks the helper, loaded from the bytes the setup read once; a
//! selector the helper loads by its path through `SourceFileLoader` comes from those bytes too, and
//! every other read of a staged file, each rerun's start of the helper by its name included, takes
//! the file as it stands. A setup that fails, an apply or a reset of the proof's
//! worktree that fails, and a rerun that leaves the tree without the run's lockfile are kept, so every
//! later plant reports that cause. The lockfile is checked after a rerun whose output is UTF-8 text; a
//! rerun that prints no UTF-8 text gets that no verdict first, and the next head rerun still starts.
//! When the tree lacks the run's lockfile once a plant's patch is applied, the run gives that plant
//! the patch's no verdict, skips the plant's own rerun and resets the tree; the next plant is judged
//! once the reset succeeds. A patch that changes a tracked lockfile causes that mismatch, as does an
//! earlier rerun that changed an untracked lockfile and printed no UTF-8 text.

use std::ffi::{OsStr, OsString};
use std::fs::{DirBuilder, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use super::child::{Logged, PYTHON, Staged, counts, logged, verdict_texts};
use super::ending::{Halt, Step, Stopped};
use super::entry::Entry;
use super::git::{CallError, Done};
use super::proof_log::{HEAD_LABEL, PLANT_LABEL, ProofLog, named};
use super::record::{LIBRARY, Plant};
use super::rerun::{HelperVerdict, Rerun, judge_rerun};
use super::run::{Judge, Run, write_new};
use super::verdict::{Kind, NoVerdict};
use crate::text::{Text, text};

/// The package of every proof rerun; the rerun's `--target` follows it.
pub(super) const PACKAGE: [&str; 2] = ["--package", "kestrike"];
/// The arguments of every proof rerun between its target and `--test`.
const ATTEMPTS: [&str; 2] = ["--attempts", "1"];
/// The head's helper and the selector it loads, copied out of the proof's worktree.
const HELPER: [&str; 2] = ["reproduce-test.py", "select-tests.py"];

fn os(text: &Text) -> OsString {
    text.to_os()
        .expect("a checked record's text names no lone surrogate")
}

/// The most bytes a copied helper may hold; the head's two helpers hold under 64 KiB each.
const HELPER_BOUND: u64 = 16 << 20;

/// A counted rerun: its exit, 0 or 1, and the helper's record of it, or the cause the run gives for
/// a record it cannot name.
pub(super) type Counted = (u8, Result<ProofLog, String>);

/// `copy` is [`copy_within`] under the bound the soft file size limit gives when `copy` starts.
fn copy(from: &Path, to: &Path) -> io::Result<Vec<u8>> {
    copy_within(from, to, size_bound()?)
}

/// `copy_within` opens `from` once, following links and waiting for no writer, refuses an opened file
/// that is no regular file (a named pipe, a device, a socket or a directory), judged on the opened
/// file, and reads through that descriptor at most one byte past [`HELPER_BOUND`] and at most `bound`
/// bytes, one byte past the soft file size limit. A read past [`HELPER_BOUND`] is refused first; a
/// read that filled `bound` is refused with `EFBIG` by that same bound, whatever the limit reads
/// later, so the bytes staged at `to` and returned are the whole source. A source refused by its kind
/// or by either bound leaves no file at `to`; a write that fails leaves what [`write_new`] leaves.
fn copy_within(from: &Path, to: &Path, bound: u64) -> io::Result<Vec<u8>> {
    let source = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(from)?;
    let kind = source.metadata()?.file_type();
    if kind.is_fifo() {
        return Err(io::Error::other(format!(
            "`{}` is a named pipe",
            from.display()
        )));
    }
    if !kind.is_file() {
        return Err(io::Error::other(format!(
            "`{}` is no regular file",
            from.display()
        )));
    }
    let mut bytes = Vec::new();
    source
        .take(bound.min(HELPER_BOUND + 1))
        .read_to_end(&mut bytes)?;
    let read = bytes.len() as u64;
    if read > HELPER_BOUND {
        return Err(io::Error::other(format!(
            "`{}` holds more than {HELPER_BOUND} bytes",
            from.display()
        )));
    }
    if read >= bound {
        return Err(io::Error::from_raw_os_error(libc::EFBIG));
    }
    write_new(to, &bytes)?;
    Ok(bytes)
}

/// `size_bound` is one byte past the soft file size limit, or `u64::MAX`, which no read fills, when the
/// limit is infinite.
fn size_bound() -> io::Result<u64> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which refers to a live local.
    if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) } != 0 {
        return Err(io::Error::last_os_error());
    }
    if limit.rlim_cur == libc::RLIM_INFINITY {
        return Ok(u64::MAX);
    }
    Ok(limit.rlim_cur.saturating_add(1))
}

impl Run<'_> {
    fn proof_place(&self) -> PathBuf {
        self.work().join("proof")
    }

    fn helper(&self) -> PathBuf {
        self.proof_place().join("scripts").join(HELPER[0])
    }

    fn selector(&self) -> PathBuf {
        self.proof_place().join("scripts").join(HELPER[1])
    }

    /// `applies` adds the plant's worktree, stages the patch bytes read at the start in the plant's
    /// directory and checks them with `git apply --check --index`. It returns the worktree once they
    /// apply, and `None` once Git refuses them (exit 1), which settles the plant as `does not apply`.
    pub(super) fn applies(
        &mut self,
        plant: &Plant,
        entry: &mut Entry,
    ) -> Result<Option<PathBuf>, Step> {
        let place = self.place(plant.id());
        let tree = self.tree(&place, NoVerdict::failed)?;
        let patch = place.join("plant.patch");
        write_new(&patch, plant.patch())
            .map_err(|error| NoVerdict::unreadable(&patch, &error, self.work()))?;
        let args = [
            OsStr::new("apply"),
            OsStr::new("--check"),
            OsStr::new("--index"),
            patch.as_os_str(),
        ];
        let checked = self.git(&tree, &args)?;
        if checked.code == 1 {
            let reason = Text::from(checked.stderr.as_str())
                .strip()
                .splitlines()
                .into_iter()
                .next()
                .unwrap_or_else(|| Text::from("git apply --check failed"));
            entry.does_not_apply(reason);
            return Ok(None);
        }
        let _ = checked.checked()?;
        Ok(Some(tree))
    }

    /// `setup` makes the proof's worktree, has [`Run::write_lock`] leave the run's `Cargo.lock` in it,
    /// copies the head's helpers out of
    /// it and asks the staged helper for its verdict texts. A signal recorded before the question starts
    /// no question, and one recorded during it ends the run after it.
    fn setup(&mut self) -> Result<PathBuf, Step> {
        let place = self.proof_place();
        let tree = self.tree(&place, |why| {
            NoVerdict::plain(text!("the proof's worktree cannot be prepared: ", why))
        })?;
        self.write_lock(&tree, "the proof's worktree")?;
        let scripts = place.join("scripts");
        DirBuilder::new().create(&scripts).map_err(|error| {
            NoVerdict::plain(text!(
                "the proof's worktree cannot be prepared: ",
                super::files::strerror(&error)
            ))
        })?;
        let copied = |name: &str| {
            copy(&tree.join("scripts").join(name), &scripts.join(name)).map_err(|error| {
                NoVerdict::plain(text!(
                    "the head's scripts/",
                    name,
                    " cannot be copied: ",
                    super::files::strerror(&error)
                ))
            })
        };
        let (helper, selector) = (copied(HELPER[0])?, copied(HELPER[1])?);
        self.interrupt.check()?;
        let paths = (self.helper(), self.selector());
        let staged = Staged {
            env: self.inputs.env(),
            dir: &place,
            helper: (&paths.0, &helper),
            selector: (&paths.1, &selector),
        };
        let answer = verdict_texts(&staged, self.interrupt);
        self.interrupt.check()?;
        match answer {
            Ok(results) => {
                self.judge = Some(Judge {
                    helper,
                    selector,
                    results,
                });
            }
            Err(why) => {
                return Err(Step::NoVerdict(NoVerdict::plain(text!(
                    "the head's scripts/",
                    HELPER[0],
                    " gives no verdict check: ",
                    why
                ))));
            }
        }
        Ok(tree)
    }

    /// `prove_head` prepares the proof's worktree and reruns each of `proofs`, a test target with a
    /// proof each, on the head, so the head builds each named target once. A setup that fails is kept
    /// for every plant. A head rerun that fails is kept for its proof; one whose tests of a target do
    /// not build fails every proof of that target not yet rerun with that reason, since no test id
    /// changes the target's build, and the proofs of the other targets still rerun; one that leaves
    /// the tree without the run's lockfile ends the head's reruns and is kept for every plant.
    ///
    /// # Errors
    ///
    /// The run ended.
    pub(super) fn prove_head(&mut self, proofs: &[(Text, Text)]) -> Result<(), Halt> {
        let tree = match self.setup() {
            Ok(tree) => tree,
            Err(Step::Halt(halt)) => return Err(halt),
            Err(Step::NoVerdict(ending)) => {
                self.proof_failure = Some(ending);
                return Ok(());
            }
            Err(Step::Git(failed)) => {
                let log = self.keep_git_error(&self.proof_place(), &failed);
                self.proof_failure = Some(NoVerdict::plain(text!(
                    "the proof's worktree: ",
                    failed.shown(),
                    "; its error is in ",
                    log
                )));
                return Ok(());
            }
        };
        self.proof_tree = Some(tree.clone());
        for (number, proof) in proofs.iter().enumerate() {
            if self.on_head.iter().any(|(rerun, _)| rerun == proof) {
                continue;
            }
            match self.proof(&tree, proof, &format!("{HEAD_LABEL}{number}")) {
                Ok(counted) => self.on_head.push((proof.clone(), Ok(counted))),
                Err(Stopped::NoVerdict(ending)) if ending.kind() == Kind::Relocked => {
                    self.proof_failure = Some(ending);
                    return Ok(());
                }
                Err(Stopped::NoVerdict(ending)) if ending.kind() == Kind::Unbuilt => {
                    let target = &proof.0;
                    let named = if *target == LIBRARY {
                        Text::from("library tests")
                    } else {
                        text!("tests of the target ", target)
                    };
                    let shared = NoVerdict::plain(text!(
                        "the head's ",
                        named,
                        " do not build, so no proof reruns on the head: ",
                        ending.reason()
                    ));
                    for later in proofs[number..].iter().filter(|later| later.0 == *target) {
                        self.on_head.push((later.clone(), Err(shared.clone())));
                    }
                }
                Err(Stopped::NoVerdict(ending)) => self.on_head.push((proof.clone(), Err(ending))),
                Err(Stopped::Halt(halt)) => return Err(halt),
            }
        }
        Ok(())
    }

    /// `proof` reruns the proof of `rerun` in its test target, in the proof's worktree `tree` as it
    /// stands, logged as `label`, and returns
    /// its exit, 0 or 1, once the tree holds the run's `Cargo.lock` and the staged helper counts the
    /// rerun's last line beside that exit, with the record the helper left under the rerun's
    /// directory, which [`named`] reads once. The run reads the signal record after the rerun, just before
    /// the helper's question starts and after it ends.
    ///
    /// # Errors
    ///
    /// `Stopped::NoVerdict` for the rerun's own endings and a question that gives no answer;
    /// `Stopped::Halt` for a signal recorded before or during the rerun or the question, which ends the
    /// run once the child has ended, and for a SIGTERM or a wait after it that fails.
    fn proof(&self, tree: &Path, rerun: &(Text, Text), label: &str) -> Result<Counted, Stopped> {
        let (target, proof) = rerun;
        let place = self.proof_place();
        let (log, kept) = (place.join(label), place.join("artifacts").join(label));
        let mut argv = vec![OsString::from(PYTHON), self.helper().into_os_string()];
        argv.extend(PACKAGE.map(OsString::from));
        argv.extend([OsString::from("--target"), os(target)]);
        argv.extend(ATTEMPTS.map(OsString::from));
        argv.extend([
            OsString::from("--test"),
            os(proof),
            OsString::from("--artifacts"),
        ]);
        argv.push(kept.clone().into_os_string());
        let env = self.cargo_env(&place.join("target"), Some(&tree.join("Cargo.lock")), &[]);
        let started = Logged {
            log: &log,
            argv: &argv,
            what: HELPER[0],
            cwd: Some(tree),
            env: &env,
            session: true,
            work: self.work(),
        };
        let (code, out) = logged(&started, self.interrupt)?;
        self.interrupt.check()?;
        let rerun = Rerun {
            proof,
            log: self.in_work(&log),
            kept: self.in_work(&kept),
            holds_lock: self.holds_lock(tree),
            code,
            out: &out,
        };
        let judge = self
            .judge
            .as_ref()
            .expect("a rerun follows the helper's setup");
        let paths = (self.helper(), self.selector());
        let staged = Staged {
            env: self.inputs.env(),
            dir: &place,
            helper: (&paths.0, &judge.helper),
            selector: (&paths.1, &judge.selector),
        };
        let judged = judge_rerun(&rerun, |code, line| {
            let expected = judge.results[usize::from(code == 1)].clone();
            match counts(&staged, code, line, self.interrupt) {
                Ok(true) => Ok(HelperVerdict::Counted),
                Ok(false) => Ok(HelperVerdict::Uncounted { expected }),
                Err(why) => Err(text!(
                    "the head's verdict check failed on the rerun of the proof ",
                    proof,
                    ": ",
                    why
                )),
            }
        });
        self.interrupt.check()?;
        Ok((judged?, named(self.work(), &kept)))
    }

    /// `reset` is `git reset --hard --quiet` of the proof's worktree.
    fn reset(&self, tree: &Path) -> Result<Done<String>, CallError> {
        let args = ["reset", "--hard", "--quiet"].map(OsStr::new);
        self.git(tree, &args).and_then(Done::checked)
    }

    /// `live` returns the proof's counted reruns on the head and on the plant. It applies the staged
    /// `plant.patch`, as read at apply time, to the proof's worktree and reruns the proof when the
    /// tree still holds the root `Cargo.lock` of the run. When the patched tree no longer holds it,
    /// `live` skips the plant's rerun and gives that plant alone the patch's no verdict. Once the
    /// rerun or the lockfile check has given the plant its ending, `live` resets the tree. `live`
    /// records a proof failure for every later plant when an apply or a reset returns an error other
    /// than `CallError::Interrupted`, or when the lockfile check behind a rerun with UTF-8 output
    /// finds the tree without the run's lockfile. A failed reset outranks the rerun's ending and the
    /// patch's no verdict.
    pub(super) fn live(&mut self, plant: &Plant) -> Result<(Counted, Counted), Step> {
        if let Some(failure) = &self.proof_failure {
            return Err(failure.clone().into());
        }
        let head = match self
            .on_head
            .iter()
            .find(|(rerun, _)| *rerun == plant.rerun())
        {
            Some((_, Ok(counted))) => counted.clone(),
            Some((_, Err(ending))) => return Err(ending.clone().into()),
            None => unreachable!("the head reran every applying plant's proof"),
        };
        let tree = self
            .proof_tree
            .clone()
            .expect("a head rerun stands in the proof's worktree");
        let patch = self.place(plant.id()).join("plant.patch");
        let args = [
            OsStr::new("apply"),
            OsStr::new("--index"),
            patch.as_os_str(),
        ];
        let broken = |error: CallError, run: &mut Self| {
            if !matches!(error, CallError::Interrupted(_)) {
                run.proof_failure = Some(NoVerdict::plain(text!(
                    "the proof's worktree is no longer the head's tree: ",
                    error.to_string(),
                    " at the plant ",
                    plant.id()
                )));
            }
            Step::from(error)
        };
        if let Err(error) = self.git(&tree, &args).and_then(Done::checked) {
            return Err(broken(error, self));
        }
        let planted = if self.holds_lock(&tree) {
            self.proof(
                &tree,
                &plant.rerun(),
                &text!(PLANT_LABEL, plant.id()).to_string(),
            )
        } else {
            Err(NoVerdict::plain(text!(
                "the patch of the plant ",
                plant.id(),
                " changes the run's Cargo.lock"
            ))
            .into())
        };
        if let Err(Stopped::Halt(halt)) = planted {
            return Err(halt.into());
        }
        if let Err(error) = self.reset(&tree) {
            return Err(broken(error, self));
        }
        match planted {
            Ok(counted) => Ok((head, counted)),
            Err(Stopped::NoVerdict(ending)) if ending.kind() == Kind::Relocked => {
                self.proof_failure = Some(ending.clone());
                Err(ending.into())
            }
            Err(ending) => Err(ending.into()),
        }
    }
}

#[cfg(test)]
#[path = "proof_tests.rs"]
mod tests;
