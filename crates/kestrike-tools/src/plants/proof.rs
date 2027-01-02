//! Steps 1 and 2 of a plant: the check that its patch applies in its worktree, and the proof's reruns on
//! the head and on the plant in the proof's worktree.
//!
//! The proof's worktree, `<work>/proof/tree`, holds the run's `Cargo.lock`, written by the run or
//! tracked by the head with the same bytes; the proof reruns use the target directory
//! `<work>/proof/target`, resolve from that lockfile and build at optimization level 1 over any level the
//! caller sets: at the dev profile's own level 0 a test program of the package holds more code than one
//! aarch64 call reaches. Each rerun starts the running image,
//! `/proc/self/exe`, as the tool `reproduce-test` with the proof's worktree as its top and its working
//! directory, so the reruns on the head and on every plant start one executable. The run judges a
//! rerun's exit of 0 or 1 with [`reported`] and [`RESULTS`](crate::red_green::runner::RESULTS). A
//! setup that fails, an apply or a
//! reset of the proof's
//! worktree that fails, and a rerun that leaves the tree without the run's lockfile are kept, so every
//! later plant reports that cause. The lockfile is checked after a rerun whose output is UTF-8 text; a
//! rerun that prints no UTF-8 text gets that no verdict first, and the next head rerun still starts.
//! When the tree lacks the run's lockfile once a plant's patch is applied, the run gives that plant
//! the patch's no verdict, skips the plant's own rerun and resets the tree; the next plant is judged
//! once the reset succeeds. A patch that changes a tracked lockfile causes that mismatch, as does an
//! earlier rerun that changed an untracked lockfile and printed no UTF-8 text.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use super::child::{Logged, logged};
use super::ending::{Halt, Step, Stopped};
use super::entry::Entry;
use super::git::{CallError, Done};
use super::proof_log::{HEAD_LABEL, PLANT_LABEL, ProofLog, named};
use super::record::{LIBRARY, Plant};
use super::rerun::{Rerun, judge_rerun};
use super::run::{Run, write_new};
use super::verdict::{Kind, NoVerdict};
use crate::red_green::runner::reported;
use crate::test_run::TOOL;
use crate::text::{Text, text};

/// The package of every proof rerun; the rerun's `--target` follows it.
pub(super) const PACKAGE: [&str; 2] = ["--package", "kestrike"];
/// The word of every proof rerun between its target and `--test`.
const ATTEMPTS: &str = "--attempts=1";
/// The program of every proof rerun, the running image.
const IMAGE: &str = "/proc/self/exe";

fn os(text: &Text) -> OsString {
    text.to_os()
        .expect("a checked record's text names no lone surrogate")
}

/// `joined` is the one word `NAME=VALUE`, which the tool reads as the option `NAME` with all of
/// `value`, a leading `-` included.
fn joined(name: &str, value: &OsStr) -> OsString {
    let mut word = OsString::from(name);
    word.push("=");
    word.push(value);
    word
}

/// A counted rerun: its exit, 0 or 1, and the record `reproduce-test` wrote of it, or the cause the run
/// gives for a record it cannot name.
pub(super) type Counted = (u8, Result<ProofLog, String>);

impl Run<'_> {
    fn proof_place(&self) -> PathBuf {
        self.work().join("proof")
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

    /// `setup` makes the proof's worktree and has [`Run::write_lock`] leave the run's `Cargo.lock` in it.
    /// A signal recorded by the end of the lock's write ends the run.
    fn setup(&mut self) -> Result<PathBuf, Step> {
        let place = self.proof_place();
        let tree = self.tree(&place, |why| {
            NoVerdict::plain(text!("the proof's worktree cannot be prepared: ", why))
        })?;
        self.write_lock(&tree, "the proof's worktree")?;
        self.interrupt.check()?;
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
    /// its exit, 0 or 1, once the tree holds the run's `Cargo.lock` and [`reported`] holds for that
    /// exit and the rerun's last line, with the record that [`named`] reads once from the rerun's
    /// directory or the cause it gives. The run reads the signal record after the rerun and after its
    /// judgment. `--test` and the proof stay two words, where every other option is one joined word,
    /// so the tool parses an option-like proof as an option and ends the rerun at its usage.
    ///
    /// # Errors
    ///
    /// `Stopped::NoVerdict` for the rerun's own endings and a last line that [`reported`] does not
    /// count; `Stopped::Halt` for a signal recorded before or during the rerun or its judgment, which
    /// ends the run once the child has ended, and for a SIGTERM or a wait after it that fails.
    fn proof(&self, tree: &Path, rerun: &(Text, Text), label: &str) -> Result<Counted, Stopped> {
        let (target, proof) = rerun;
        let place = self.proof_place();
        let (log, kept) = (place.join(label), place.join("artifacts").join(label));
        let argv = [
            OsString::from(IMAGE),
            tree.as_os_str().to_os_string(),
            OsString::from(TOOL),
            joined(PACKAGE[0], OsStr::new(PACKAGE[1])),
            joined("--target", &os(target)),
            OsString::from(ATTEMPTS),
            OsString::from("--test"),
            os(proof),
            joined("--artifacts", kept.as_os_str()),
        ];
        let env = self.cargo_env(
            &place.join("target"),
            Some(&tree.join("Cargo.lock")),
            &[("CARGO_PROFILE_DEV_OPT_LEVEL", OsStr::new("1"))],
        );
        let started = Logged {
            log: &log,
            argv: &argv,
            what: TOOL,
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
        let judged = judge_rerun(&rerun, reported);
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
