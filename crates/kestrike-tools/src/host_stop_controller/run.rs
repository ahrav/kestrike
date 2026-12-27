//! The run's seven steps, the abort path, and the entry, which reads the catalog and the operator
//! file, runs `run`, `restore` or `seal`, and prints the line of a command that ends with exit 2: a
//! refusal, a signal or an unforeseen failure.
//!
//! Once `injection/` is made the run takes its lock and holds it to the run's end. A failure before
//! `roles.json` counts as written is a refusal: a run that holds the lock attempts the removal of
//! `injection/` and the evidence directory's sync before it frees the lock, and names the
//! directory as possibly standing where either fails or panics; a run that never took the lock
//! leaves `injection/` as it stands and names it. Once `roles.json` counts as written, every
//! end of steps 3 to 7 but the observation's enters the abort path, which attempts `abort.json`,
//! then `stopped.json` when the stop was shown and the abort mark counts as written, reads the
//! target's status once when a stop request may have left, and prints GD-2's restoration steps. A
//! panic between the roles mark's link and its write's return leaves `roles.json` uncounted. Where
//! `roles.json` still stands after that panic, the run ends in the refusal that names `injection/`
//! as possibly standing. Where the write had unlinked `roles.json` after a failed sync, the run
//! attempts to remove `injection/` while holding the lock.

use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use super::context::{Command, Context, Stream, beside, list_repr, pure, seconds};
use super::controller::{Controller, Kind, Preflight, ascii, window};
use super::fault::{Fault, Halt};
use crate::gameday::{FleetBounds, TBD, exact, roles_reach, shown};
use crate::host_stop::{
    DETAIL_MAX, Departure, Files, Links, LockError, Number, ProbeError, Run, SKEW_SECONDS, SPENT,
    STEPS_LINE, Seam, Step, USER_SHUTDOWN, USER_STOP, Unwritten, build_roles, check_run, encoded,
    gd2_of, in_memory, kept_outside, launch_time, lock, package_placed, posix_seconds, probe,
    publish, read_bytes, read_json, read_operator, read_snapshot, stands, steps_tail,
    sync_directory, within,
};
use crate::json::{Object, Value};
use crate::plants::files::strerror;
use crate::python::{repr, repr_float};
use crate::text::{Text, push_backslashed, text};

pub(super) const TOOL: &str = "host-stop-controller: ";

struct Place {
    root: PathBuf,
    held: File,
    approvals: File,
}

/// Runs `command` on `cx` and returns the exit code. For `run`: 0 for a run that ends with the
/// restoration pending, 1 for an abort, 2 for a refusal or a signal raised before the run starts to
/// make `injection/`. For `restore`:
/// 0 for a restoration written; 1 for a restoration not shown within its bound, cut by a signal in
/// the caller check or the poll, or unwritten, which can leave a linked mark standing or a mark
/// that may stand. `restore` also returns 1 if it writes a restoration after a seal required to
/// name that restoration ([`must_be_sealed`](crate::gameday::must_be_sealed)). The restoration
/// mark remains in place. For `seal`: 0 for a seal
/// written; 1 for a seal unwritten, left standing with its durability unknown, or left as a mark
/// that may stand; 2 for a signal
/// raised between the lock's take and the read that ends the seal's armed span, which follows the
/// last of the seal's checks and precedes the mark's write. Every
/// command returns 2 for a refusal and for an
/// unforeseen failure that reaches the entry, whose line names the marks the command counted. A
/// panic counts as an unforeseen failure, a panic inside the abort path itself included. The entry
/// leaves the record unarmed and unheld, with a stored signal still stored, after a panic as well.
///
/// When a signal ends the command with exit 2, `run` prints `signal <name> before any mark; nothing
/// written` and `seal` prints `signal <name> before the seal's mark; this seal wrote no
/// collected.json and the run's marks stand as they were`. A `collected.json` that an earlier seal
/// wrote keeps its bytes.
///
/// The library installs no signal handler. A process calls
/// [`install`](crate::host_stop::install) before it reads its arguments and passes in `cx` an unarmed,
/// unheld record over the same [`Delivered`](crate::host_stop::Delivered) the handlers store into. A
/// panic the entry catches has already passed the process's panic hook, which the process owns.
pub fn entry<S: Seam, F: Files>(command: &Command, cx: &mut Context<'_, S, F>) -> u8 {
    let (Command::Run { operator, .. }
    | Command::Watch { operator, .. }
    | Command::Restore { operator, .. }
    | Command::Seal { operator, .. }) = command;
    let mut written = Vec::new();
    let ended = caught(|| {
        let limit = cx.file_limit;
        let catalog = read_json(cx.catalog, &Text::from("the game-day catalog"), limit)?;
        let gd2 = gd2_of(&catalog)?;
        let operator = read_operator(operator, &gd2, limit)?;
        let mut controller = Controller::new(&mut *cx, &mut written, &operator, gd2);
        match command {
            Command::Run {
                package, evidence, ..
            } => controller.run(package, evidence),
            Command::Watch { evidence, .. } => controller.watch(evidence),
            Command::Restore {
                evidence, reviewed, ..
            } => controller.restore(evidence, reviewed.as_deref()),
            Command::Seal { evidence, .. } => controller.seal(evidence),
        }
    });
    cx.record.disarm();
    cx.record.end_hold();
    let halt = match ended {
        Ok(code) => return code,
        Err(halt) => halt,
    };
    let mut line = Text::from(TOOL);
    let unforeseen = |line: &mut Text, text: Text| {
        line.push_text(&text);
        if written.is_empty() {
            line.push_str("; nothing written");
        } else {
            let names: Vec<Text> = written.iter().map(|name| Text::from(*name)).collect();
            line.push_str(&format!("; marks written: {}", list_repr(&names)));
        }
    };
    match halt {
        Halt::Refused {
            sentence,
            may_stand,
        } => {
            line.push_str("refused: ");
            line.push_text(&sentence);
            if !may_stand {
                line.push_str("; nothing written");
            }
        }
        Halt::Interrupted(raised) => {
            let said = match command {
                Command::Seal { .. } => format!(
                    "signal {raised} before the seal's mark; this seal wrote no collected.json and \
                     the run's marks stand as they were"
                ),
                Command::Run { .. } | Command::Watch { .. } | Command::Restore { .. } => {
                    format!("signal {raised} before any mark; nothing written")
                }
            };
            line.push_str(&said);
        }
        halt => unforeseen(&mut line, halt_text(halt)),
    }
    cx.say(Stream::Err, &line);
    2
}

/// `step`'s result, a panic folded into [`Halt::Fault`]. The panic's payload is dropped under a
/// catch of its own, and a panic of that drop is forgotten, so a payload whose destructor panics
/// ends here as the first panic's fault.
fn caught<T>(step: impl FnOnce() -> Result<T, Halt>) -> Result<T, Halt> {
    catch_unwind(AssertUnwindSafe(step)).unwrap_or_else(|payload| {
        let fault = Fault::panic(&*payload);
        if let Err(second) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
            std::mem::forget(second);
        }
        Err(Halt::Fault(fault))
    })
}

impl<S: Seam, F: Files> Controller<'_, '_, S, F> {
    /// The run's seven steps on a controller that has made no step; returns the exit code of a run
    /// whose `roles.json` counts as written, and the refusal, the signal or the failure of one that
    /// ends before it counts. A run that made `injection/` and ends before `roles.json` counts
    /// returns a refusal. While it holds the lock it attempts the removal of `injection/` and the
    /// evidence directory's sync; where either fails or panics, the refusal names the directory as
    /// possibly standing and its `may_stand` is set. A run that made `injection/` and never took
    /// the lock removes nothing and sets `may_stand` too. A run that ends before it makes
    /// `injection/` removes nothing. The run's first read of the record ends a hold an earlier run
    /// left. A panic before `injection/` is made, and one in the abort path outside its catches of
    /// a mark's write and of the status read, unwinds out of `run` and may leave the record armed
    /// or held; [`entry`] disarms it and ends the hold.
    ///
    /// # Errors
    ///
    /// [`Halt::Fault`] for a controller whose list of written marks is not empty.
    pub fn run(mut self, package: &Path, evidence: &OsStr) -> Result<u8, Halt> {
        if !self.written.is_empty() {
            return Err(Halt::order("a run starts with marks written"));
        }
        let (place, run, roles) = self.armed(|c| c.before_injection(package, evidence))?;
        let injection = beside(&place.root, "injection");
        let root = within(&place.held);
        let made = beside(&root, "injection");
        self.cx.record.hold();
        if let Err(error) = self.cx.files.mkdir(&made) {
            self.cx.record.end_hold();
            return Err(Halt::refused(text!(
                Text::from_os(injection.as_os_str()),
                " cannot be made: ",
                &strerror(&error),
            )));
        }
        self.injection = Some(injection.clone());
        let ended = caught(|| {
            let lock = lock(self.cx.files, &made)
                .map_err(|error| Fault::Refusal(lock_sentence(&injection, &error)))?;
            let kind = lock.file_system(self.cx.files);
            self.held = Some(lock);
            if let Some(sentence) = memory_refusal(&injection, kind, MARKS) {
                return Err(Halt::Fault(Fault::Refusal(sentence)));
            }
            self.spend(&place.approvals)?;
            self.inject(&root, &run, &roles)
        });
        self.cx.record.disarm();
        self.cx.record.end_hold();
        let mut may_stand = None;
        let (cause, guardrail, detail) = match ended {
            Ok(code) => return Ok(code),
            Err(Halt::Aborted(aborted)) => (
                aborted.cause(),
                aborted.guardrail().cloned(),
                aborted.detail().clone(),
            ),
            Err(Halt::Interrupted(raised)) => {
                ("signal", None, Text::from(format!("signal {raised}")))
            }
            Err(halt) => {
                if let Halt::Fault(Fault::MayStand(sentence)) = &halt {
                    may_stand = Some(sentence.clone());
                }
                ("exception", None, halt_text(halt))
            }
        };
        if self.written.contains(&"roles") {
            let code = self.abort(cause, guardrail, &detail, may_stand);
            self.held = None;
            return Ok(code);
        }
        let mut what = detail;
        what.push_str(" before roles.json stood; ");
        what.push_text(&Text::from_os(injection.as_os_str()));
        let Some(held) = self.held.take() else {
            what.push_str(
                " is left as it stands, since this run never held its lock: remove it before \
                 another run, once no run, watch, restore or seal holds it",
            );
            return Err(Halt::Refused {
                sentence: what,
                may_stand: true,
            });
        };
        let files = self.cx.files;
        let removed = caught(|| {
            Ok(files
                .rmdir(&made)
                .and_then(|()| sync_directory(files, &root)))
        });
        drop(held);
        let spent = self.spent.take();
        let failed = match removed {
            Ok(Ok(())) => {
                let removed = text!(what, " is removed");
                return Err(match spent {
                    Some(spent) => Halt::Refused {
                        sentence: text!(removed, spent),
                        may_stand: true,
                    },
                    None => Halt::refused(removed),
                });
            }
            Ok(Err(error)) => Text::from(strerror(&error)),
            Err(halt) => halt_text(halt),
        };
        Err(Halt::Refused {
            sentence: text!(
                what,
                " may stand, since its removal failed or is unsynced (",
                failed,
                "): remove it before another run",
                spent.unwrap_or_default(),
            ),
            may_stand: true,
        })
    }

    /// `ended`, or the signal a read of the record raises at the end of an armed span whose last
    /// read came before it: a refusal, a cause of the abort or the span's end then gives way to the
    /// signal, and a failure or a panic keeps its own end.
    pub(super) fn raised<T>(&mut self, ended: Result<T, Halt>) -> Result<T, Halt> {
        match ended {
            Ok(_) | Err(Halt::Refused { .. } | Halt::Aborted(_)) => {
                self.cx.record.read()?;
                ended
            }
            other => other,
        }
    }

    /// Steps 1 to 3 up to the making of `injection/`: the evidence root, the admitted package and
    /// the roles mark. A deadline that a check here finds passed is a refusal. The last check here
    /// follows the roles mark's encoding. The next deadline check precedes the first alarm read.
    fn before_injection(
        &mut self,
        package: &Path,
        evidence: &OsStr,
    ) -> Result<(Place, Run, Value), Halt> {
        self.cx.record.release()?;
        let at = self.monotonic();
        let start = self.wall();
        self.deadline = Some(at + seconds(self.operator.deadline_seconds()));
        let owed = self.gd2.entry().get("prerequisites");
        let met = matches!(owed, Some(Value::Array(owed)) if owed.iter().all(|text| {
            matches!(text, Value::String(text) if !text.to_string().contains(TBD))
        }));
        if !met {
            let shown = owed.map_or_else(|| "None".to_owned(), repr);
            return Err(Halt::refused(text!(format!(
                "GD-2's prerequisites are not all met, so the catalog blocks its execution: {shown}"
            ))));
        }
        let limit = self.cx.file_limit;
        let raw = read_bytes(package, &Text::from("the package"), limit)?;
        let Some(bounds) = FleetBounds::new(self.cx.top, limit) else {
            return Err(Halt::refused(text!(
                "the tree's top has a path no file can have"
            )));
        };
        let run = check_run(&raw, self.operator, Number::from(start), &bounds)?;
        self.instance = Some(run.instance().clone());
        let root = pure(evidence.as_bytes());
        let directory = !evidence.is_empty()
            && self
                .cx
                .files
                .lstat(&root)
                .is_ok_and(|found| found.file_type().is_dir());
        if !directory {
            return Err(Halt::refused(text!(
                Text::from_os(evidence).repr(),
                " is no directory",
            )));
        }
        let injection = beside(&root, "injection");
        match stands(self.cx.files, &injection) {
            Ok(false) => {}
            Ok(true) => {
                return Err(Halt::refused(text!(
                    Text::from_os(injection.as_os_str()),
                    " exists: a run's marks are written once",
                )));
            }
            Err(error) => {
                return Err(Halt::refused(text!(
                    Text::from_os(injection.as_os_str()),
                    " cannot be looked up, so whether a run's marks stand there is unknown: ",
                    &strerror(&error),
                )));
            }
        }
        let inputs = [
            (self.operator.path(), "the operator file"),
            (self.operator.snapshot(), "the snapshot"),
        ];
        kept_outside(&root, &inputs)?;
        package_placed(&root, package)?;
        probe(self.cx.files, &root).map_err(|error| probe_refusal(&root, &error))?;
        let files = self.cx.files;
        let (held, kind) = match files.open_directory(&root, Links::Refuse) {
            Ok(held) => {
                let kind = files.file_system(&held);
                (Some(held), kind)
            }
            Err(error) => (None, Err(error)),
        };
        if let Some(sentence) = memory_refusal(&root, kind, MARKS) {
            return Err(Halt::refused(sentence));
        }
        let held = held.expect("a file system's type is read from an open directory");
        let copy = beside(&root, "package.json");
        let read = beside(&within(&held), "package.json");
        if read_bytes(&read, &Text::from_os(copy.as_os_str()), limit)? != raw {
            return Err(Halt::refused(text!(
                Text::from_os(copy.as_os_str()),
                " holds other bytes than --package, so the judge would refuse the run's evidence",
            )));
        }
        let approvals = self.unspent(&root, &held)?;
        match self.before_roles(&run, (start, at)) {
            Err(Halt::Aborted(aborted)) => Err(Halt::refused(text!(
                aborted.detail(),
                " before injection/ was made",
            ))),
            Ok(roles) => {
                let place = Place {
                    root,
                    held,
                    approvals,
                };
                Ok((place, run, roles))
            }
            Err(other) => Err(other),
        }
    }

    fn unspent(&self, root: &Path, held: &File) -> Result<File, Halt> {
        let (named, spent) = self.approved();
        let files = self.cx.files;
        let directory = self.operator.directory();
        let approvals = files
            .open_directory(directory, Links::Refuse)
            .map_err(|error| {
                Halt::refused(text!(
                    Text::from_os(directory.as_os_str()),
                    ", the operator file's directory, cannot be opened, so whether the approval \
                     is spent is unknown: ",
                    &strerror(&error),
                ))
            })?;
        let kind = files.file_system(&approvals);
        if let Some(sentence) = memory_refusal(directory, kind, SPENT_MARK) {
            return Err(Halt::refused(sentence));
        }
        let through = within(&approvals);
        probe(files, &through).map_err(|error| probe_refusal(directory, &error))?;
        let entry = |path: &Path| {
            let name = path.file_name().expect("an approved name is one component");
            through.join(name)
        };
        let same = match (held.metadata(), files.lstat(&entry(&named))) {
            (Ok(given), Ok(approved)) => {
                (given.dev(), given.ino()) == (approved.dev(), approved.ino())
            }
            _ => false,
        };
        if !same {
            return Err(Halt::refused(text!(
                "the approval names the evidence directory ",
                Text::from_os(named.as_os_str()),
                ", and ",
                Text::from_os(root.as_os_str()),
                " is no such directory or another one",
            )));
        }
        match stands(files, &entry(&spent)) {
            Ok(false) => Ok(approvals),
            Ok(true) => Err(Halt::refused(spent_sentence(&spent))),
            Err(error) => Err(Halt::refused(text!(
                Text::from_os(spent.as_os_str()),
                " cannot be looked up, so whether the approval is spent is unknown: ",
                &strerror(&error),
            ))),
        }
    }

    /// `approved` returns the approved evidence directory and the spent mark's path, both in the
    /// operator file's directory.
    fn approved(&self) -> (PathBuf, PathBuf) {
        let name = self.operator.approval().evidence();
        let name = name.to_str().expect("an approved evidence name is ASCII");
        let directory = self.operator.directory();
        (
            beside(directory, name),
            beside(directory, &format!("{name}{SPENT}")),
        )
    }

    fn spend(&mut self, approvals: &File) -> Result<(), Halt> {
        let (_, spent) = self.approved();
        let approval = self.operator.approval();
        let mut mark = Object::new();
        for (key, value) in [
            ("approver", approval.approver()),
            ("package_sha256", approval.package_sha256()),
            ("instance", approval.instance()),
            ("not_after", approval.not_after()),
            ("evidence", approval.evidence()),
        ] {
            mark.insert(key, Value::String(value.clone()));
        }
        mark.insert("time", Value::Float(self.wall()));
        let what = Text::from_os(spent.as_os_str());
        let data = encoded(&Value::Object(mark), &what, self.cx.mark_bound())
            .map_err(|refusal| Fault::Refusal(refusal.message().clone()))?;
        let name = spent.file_name().expect("a spent mark has a name");
        let clause = |stands: &str| {
            text!(
                "; the approval ",
                stands,
                &what,
                ", and where that mark stands another run needs the owner's new approval",
            )
        };
        self.spent = Some(clause("may be spent by "));
        let written = publish(self.cx.files, &within(approvals), name, &data);
        self.spent = match &written {
            Ok(()) => Some(clause("is spent by ")),
            Err(Unwritten::Failed { .. } | Unwritten::Stalled | Unwritten::Removed { .. }) => None,
            Err(
                Unwritten::MayStand { .. }
                | Unwritten::RemovalUnsynced { .. }
                | Unwritten::Stands { .. },
            ) => Some(clause("may be spent by ")),
        };
        match written {
            Ok(()) => Ok(()),
            Err(Unwritten::Failed {
                step: Step::Link,
                error,
            }) if error.raw_os_error() == Some(libc::EEXIST) => {
                Err(Halt::Fault(Fault::Refusal(spent_sentence(&spent))))
            }
            Err(unwritten) => Err(Halt::Fault(Fault::Refusal(text!(
                "the approval's spent mark ",
                what,
                " is not known to stand synced, so no run starts under the approval: ",
                unwritten.sentence(&spent),
            )))),
        }
    }

    /// The caller, the snapshot and the declared set's status, then the roles mark and its bytes.
    fn before_roles(&mut self, run: &Run, origin: (f64, f64)) -> Result<Value, Halt> {
        self.require_caller()?;
        let at = self.monotonic();
        let now = self.wall();
        let limit = self.cx.file_limit;
        let snapshot = read_snapshot(
            self.operator,
            run.package(),
            run.names(),
            Number::from(now),
            limit,
        )?;
        let bound = seconds(self.operator.snapshot_max_age_seconds());
        let fresh_until = at + seconds(snapshot.oldest()) + bound - now;
        self.preflight = Some(Preflight::new(
            run.package().clone(),
            snapshot.cut(),
            snapshot.oldest(),
            origin,
            fresh_until,
        ));
        let states = match self.statuses(self.operator.instances(), None) {
            Err(Halt::Failed(failed)) => {
                return Err(Halt::refused(text!(
                    "the declared instances' status is unknown: ",
                    failed.sentence(),
                )));
            }
            other => other?,
        };
        let open: Vec<&Text> = states
            .iter()
            .filter(|(_, status)| *status.state() != "running")
            .map(|(instance, _)| instance)
            .collect();
        if !open.is_empty() {
            return Err(Halt::refused(text!(format!(
                "declared instances {} are not running: a run is left open",
                list_repr(open)
            ))));
        }
        let roles = build_roles(
            run.package(),
            run.names(),
            run.package_sha256(),
            snapshot.records(),
            snapshot.reports(),
            &states,
            snapshot.cut(),
        )?;
        encoded(
            &roles,
            &Text::from("injection/roles.json"),
            self.cx.mark_bound(),
        )?;
        self.within_deadline()?;
        Ok(roles)
    }

    /// Steps 3 to 7 once `injection/` stands under `root`, armed until the observation ends; the hold
    /// `run` starts before making `injection/` ends with the roles' write, and `stopped.json` is
    /// written unarmed.
    fn inject(&mut self, root: &Path, run: &Run, roles: &Value) -> Result<u8, Halt> {
        let stopped = self.armed(|c| c.observed(root, run, roles))?;
        self.mark("stopped", &stopped)?;
        let end = exact(member(member_object(run.package(), "run"), "end"))
            .expect("the package check admitted the run window's end");
        let error = exact(member(run.package(), "clock_error_seconds"))
            .expect("the package check admitted the clock error");
        let margin = exact(&Number::from(2 * SKEW_SECONDS + 1).value()).expect("an integer");
        let bound = &(&end + &margin) + &error;
        let ahead = start_words(bound.nearest() - self.wall(), &shown(&bound));
        let mut line = Text::from(TOOL);
        line.push_text(run.instance());
        line.push_str(&format!(
            " stopped and observed for {} s; the restoration is pending, and from here no \
             command reads the alarms: run watch now, which reads the target's state, and no \
             alarm, to the run window's end; where an alarm fires, end watch and follow GD-2's \
             restoration steps before any start; {ahead}",
            self.operator.observe_seconds()
        ));
        self.cx.say(Stream::Out, &line);
        Ok(0)
    }

    fn observed(&mut self, root: &Path, run: &Run, roles: &Value) -> Result<Value, Halt> {
        sync_directory(self.cx.files, root).map_err(|error| Fault::os(&error))?;
        self.mark("roles", roles)?;
        let Value::Object(marked) = roles else {
            unreachable!("the roles mark is an object")
        };
        let unmet = roles_reach(marked, run.package());
        if !unmet.is_empty() {
            return Err(Halt::aborted("reach", None, Text::join("; ", &unmet)));
        }
        self.quiet(None)?;
        let request_at = self.monotonic();
        let effect = seconds(self.operator.effect_timeout_seconds());
        let (requested, checked_at) = self.ready()?;
        self.requested = Some((requested, checked_at));
        let mut request = Object::new();
        request.insert("instance", Value::String(run.instance().clone()));
        request.insert("time", Value::Float(requested));
        request.insert("identity", Value::String(self.operator.identity().clone()));
        let request = Value::Object(request);
        self.mark("stop", &request)?;
        self.stop(request_at + effect / 2.0)?;
        let stopped = self.await_stop(&request, request_at + effect)?;
        self.cx.record.read()?;
        self.shown = Some(stopped.clone());
        let end = self.monotonic() + seconds(self.operator.observe_seconds());
        loop {
            self.pause(end)?;
            let started = self.monotonic();
            self.quiet(None)?;
            if started >= end {
                return Ok(stopped);
            }
        }
    }

    /// Reads the alarms and checks the stop may leave again once `stop.json` stands, then sends the
    /// stop request once, cut at `until`. A request that never left, one refused before its launch
    /// for no time left, aborts with cause `stop-not-shown`; one that counts as sent keeps its
    /// failure for the polls to decide.
    fn stop(&mut self, until: f64) -> Result<(), Halt> {
        self.quiet(None)?;
        self.ready()?;
        let instance = self
            .instance
            .clone()
            .expect("the preflight read the target");
        let argv = ["ec2", "stop-instances", "--instance-ids", ascii(&instance)];
        match self.aws(&argv, Some(until), Kind::Stop) {
            Ok(_) => Ok(()),
            Err(Halt::Failed(failed)) if !self.sent => {
                let mut detail = Text::from("the stop request never left: ");
                detail.push_text(&failed.sentence());
                Err(Halt::aborted("stop-not-shown", None, detail))
            }
            Err(Halt::Failed(failed)) => {
                let mut line = Text::from(TOOL);
                line.push_str("the stop request's outcome is unknown: ");
                line.push_text(&failed.sentence());
                line.push_str("; the polls decide");
                self.cx.say(Stream::Out, &line);
                Ok(())
            }
            Err(other) => Err(other),
        }
    }

    /// `stopped.json`'s value once a status read dated from the request to the run window's end
    /// reads `stopped` and the target's record then shows this request, both by `until`; else the
    /// abort with cause `stop-not-shown`, naming the last read. The first poll runs at once. The
    /// request's time and the run window's end are wall readings; `until` is a monotonic reading.
    ///
    /// # Errors
    ///
    /// [`Halt::Aborted`] with cause `stop-not-shown` as above, `guardrail` from an alarm read, or
    /// `deadline` from any call of the polls; [`Halt::Interrupted`] for a signal; [`Halt::Fault`]
    /// with an order fault when no preflight or no target is set, before any call, or when a poll
    /// pauses with no deadline set. A target comes from the run's first step alone, so a
    /// controller that has not taken that step reaches the order fault.
    ///
    /// # Panics
    ///
    /// A `request` that is no object with a numeric `time`, or a preflight package with no run window
    /// whose `start` and `end` are numbers.
    pub fn await_stop(&mut self, request: &Value, until: f64) -> Result<Value, Halt> {
        let Some(preflight) = self.preflight.as_ref() else {
            return Err(Halt::order(
                "the stop is awaited before the run's preflight",
            ));
        };
        let Some(instance) = self.instance.clone() else {
            return Err(Halt::order(
                "the stop is awaited before the run's target is read",
            ));
        };
        let run_end = window(preflight.package(), "run").1;
        let requested = member(member_object_of(request), "time");
        let requested = Number::of(requested).expect("the request's time is a number");
        let mut seen = Text::from("no status read was made");
        let mut first = true;
        loop {
            if !first {
                self.pause(until)?;
            }
            first = false;
            if self.monotonic() >= until {
                break;
            }
            let read = self.quiet(Some(until)).and_then(|()| {
                let instances = [instance.clone()];
                self.statuses(&instances, Some(until))
            });
            let state = match read {
                Err(Halt::Failed(failed)) => {
                    seen = Text::from("a read failed: ");
                    seen.push_text(&failed.sentence());
                    continue;
                }
                Err(other) => return Err(other),
                Ok(states) => states
                    .get(&instance)
                    .expect("the statuses name the target")
                    .state()
                    .clone(),
            };
            let at = self.wall();
            seen = Text::from("the target reads ");
            seen.push_text(&state);
            if state != "stopped" {
                continue;
            }
            let reading = Number::from(at);
            if !(requested <= reading && reading < run_end) {
                seen = Text::from(format!(
                    "the target reads stopped at {}, outside [the stop request, the run window's end)",
                    repr_float(at)
                ));
                continue;
            }
            let record = match self.instance_record(&instance, Some(until)) {
                Err(Halt::Failed(failed)) => {
                    seen = Text::from("the target reads stopped and its record is unread: ");
                    seen.push_text(&failed.sentence());
                    continue;
                }
                other => other?,
            };
            if self.monotonic() > until {
                seen = Text::from(
                    "the target reads stopped and its record answered past the effect timeout",
                );
                break;
            }
            if self.confirms(&record, seconds(requested)) {
                let last_launch = match launch_time(record.launch()) {
                    Ok(last_launch) => last_launch,
                    Err(failed) => {
                        seen =
                            Text::from("the target reads stopped and its record dates no launch: ");
                        seen.push_text(&failed.sentence());
                        continue;
                    }
                };
                let mut stopped = Object::new();
                stopped.insert("instance", Value::String(instance.clone()));
                stopped.insert("state", Value::String(Text::from("stopped")));
                stopped.insert("time", Value::Float(at));
                stopped.insert("request", request.clone());
                stopped.insert("launch", last_launch.value());
                return Ok(Value::Object(stopped));
            }
            seen = Text::from("the target reads stopped and its record ");
            seen.push_str(&repr(&record.to_value()));
            seen.push_str(" does not show the request");
        }
        let mut detail = Text::from(format!(
            "the stop was not shown within {} s: ",
            self.operator.effect_timeout_seconds()
        ));
        detail.push_text(&seen);
        Err(Halt::aborted("stop-not-shown", None, detail))
    }

    /// Whether the record shows the stop: a user's shutdown whose transition second lies whole in
    /// the stop call's window, from [`SKEW_SECONDS`] before its launch to [`SKEW_SECONDS`] after its
    /// return, each end the request's wall reading plus the monotonic time since the request.
    fn confirms(&self, record: &crate::host_stop::InstanceRecord, requested: f64) -> bool {
        let transition = record.transition().to_str().unwrap_or_default();
        let Some(found) = USER_STOP.captures(transition) else {
            return false;
        };
        if *record.state() != "stopped" || record.code().is_none_or(|code| *code != USER_SHUTDOWN) {
            return false;
        }
        let second = found
            .get(1)
            .expect("the pattern captures the second")
            .as_str();
        let Some(at) = posix_seconds(second) else {
            return false;
        };
        let (Some(launched), Some(returned), Some((_, checked_at))) =
            (self.launched, self.returned, self.requested)
        else {
            return false;
        };
        let skew = SKEW_SECONDS as f64;
        let lower = requested + (launched - checked_at) - skew;
        let upper = requested + (returned - checked_at) + skew;
        lower <= at as f64 && (at + 1) as f64 <= upper
    }

    /// The abort path, unarmed and with no deadline: `abort.json` with each lone surrogate of the
    /// detail written as the six characters `\udXXX` and the detail then cut at [`DETAIL_MAX`]
    /// characters ahead of the steps' digest, then `stopped.json` when the stop was shown and the
    /// abort mark counts as written, one status read of the target when a request may have left, and
    /// GD-2's restoration steps. The detail can hold text of a reply or a path, and a text with a
    /// lone surrogate has no UTF-8 form, which the mark's layout requires; the cut can end inside an
    /// escape. The escape reads at most [`DETAIL_MAX`] code points of the detail. It makes no call
    /// that changes an instance; returns 1.
    fn abort(
        &mut self,
        cause: &'static str,
        guardrail: Option<Text>,
        detail: &Text,
        may_stand: Option<Text>,
    ) -> u8 {
        self.deadline = None;
        let mut text = if !self.sent {
            Text::from(Departure::Unsent.opening())
        } else if self.answered {
            Text::from(Departure::Answered.opening())
        } else {
            let mut text = Text::from(Departure::Unknown.opening());
            if let Some(failure) = &self.stop_failure {
                text.push_str(": ");
                text.push_text(failure);
            }
            text
        };
        if !detail.is_empty() {
            text.push_str("; ");
            text.push_text(detail);
        }
        let steps = self.gd2.steps();
        let tail = steps_tail(steps);
        let time = self.abort_time();
        let kept = DETAIL_MAX.saturating_sub(tail.chars().count());
        // Each code point is written as one character or more, so the first `kept` characters of
        // the escaped text come from its first `kept` code points.
        let mut escaped = String::new();
        for code in text.code_points().take(kept) {
            push_backslashed(code, &mut escaped);
        }
        let mut cut: String = escaped.chars().take(kept).collect();
        cut.push_str(&tail);
        let cut = Text::from(cut);
        let mut mark = Object::new();
        mark.insert("cause", Value::String(Text::from(cause)));
        mark.insert(
            "guardrail",
            guardrail.clone().map_or(Value::Null, Value::String),
        );
        mark.insert("time", Value::Float(time));
        mark.insert("detail", Value::String(cut.clone()));
        let mark = Value::Object(mark);
        if let Some(line) = self.abort_mark("abort", &mark) {
            self.cx.say(Stream::Err, &line);
        }
        let mut retried = None;
        if let Some(shown) = self.shown.clone()
            && self.written.contains(&"abort")
            && !self.written.contains(&"stopped")
        {
            retried = self.abort_mark("stopped", &shown);
        }
        // The abort mark caps its detail at `DETAIL_MAX` characters, which a long evidence path
        // can reach inside the sentence, so standard error takes the sentence whole.
        if let Some(sentence) = may_stand {
            self.cx.say(Stream::Err, &text!(TOOL, sentence));
        }
        if let Some(line) = retried {
            self.cx.say(Stream::Err, &line);
        }
        let mut line = Text::from(format!("{TOOL}aborted on {cause}"));
        if let Some(guardrail) = &guardrail {
            line.push_str(" (");
            line.push_text(guardrail);
            line.push_str(")");
        }
        line.push_str(": ");
        line.push_text(&cut);
        self.cx.say(Stream::Out, &line);
        if self.sent {
            let instance = self.instance.clone().expect("a request names the target");
            let read = caught(|| {
                let states = self.statuses(std::slice::from_ref(&instance), None)?;
                let status = states.get(&instance).expect("the statuses name the target");
                let line = Text::from(format!(
                    "{TOOL}the target reads {}",
                    repr(&status.to_value())
                ));
                self.cx.say(Stream::Out, &line);
                Ok(())
            });
            if let Err(halt) = read {
                let line = text!(TOOL, "the target's state is unknown: ", halt_text(halt));
                self.cx.say(Stream::Out, &line);
            }
        }
        self.cx
            .say(Stream::Out, &Text::from(format!("{STEPS_LINE}{steps}")));
        let next = if !self.written.contains(&"stop") {
            "this run counts no stop.json as written, and restore refuses evidence without one, \
             so no restore follows these steps unless stop.json stands"
        } else if self.written.contains(&"abort") {
            "once these steps are done, run restore --reviewed with the operator's record of \
             them; restore without --reviewed prints that record's form, or the reason it admits \
             no record"
        } else {
            "once these steps are done, run restore, which reads the marks that stand: it asks \
             for --reviewed where the abort mark stands, and records nothing where neither that \
             mark nor the stopped mark stands"
        };
        self.cx.say(Stream::Out, &text!(TOOL, next));
        1
    }
}

impl<S: Seam, F: Files> Controller<'_, '_, S, F> {
    fn abort_time(&self) -> f64 {
        let wall = self.wall();
        match self.requested {
            Some((requested, checked_at)) => wall.max(requested + (self.monotonic() - checked_at)),
            None => wall,
        }
    }

    /// Writes the mark `name` in the abort path, and returns the line for standard error that says it
    /// stands with its durability unknown, may stand or is unwritten when the write fails or
    /// panics. For a mark absent from `self.written`, the line says `may stand` if this write or
    /// an earlier write of the same mark in this run ended with a link of unknown outcome. A write
    /// that panics inside its hold leaves the record unheld.
    fn abort_mark(&mut self, name: &'static str, value: &Value) -> Option<Text> {
        let wrote = caught(|| self.mark(name, value));
        self.cx.record.end_hold();
        let halt = wrote.err()?;
        let standing = if self.written.contains(&name) {
            "stands with its durability unknown"
        } else if self.may_stand.contains(&name) {
            "may stand"
        } else {
            "is unwritten"
        };
        let failed = halt_text(halt);
        let mut line = Text::from(format!("{TOOL}{name}.json {standing}: "));
        line.push_text(&failed);
        Some(line)
    }
}

/// The `<class>: <message>` text of a step's end that the abort path reports.
fn halt_text(halt: Halt) -> Text {
    match halt {
        Halt::Refused { sentence, .. } => Fault::Refusal(sentence).text(),
        Halt::Aborted(aborted) => text!("Aborted: ", aborted.detail()),
        Halt::Interrupted(raised) => Text::from(format!("Interrupted: {raised}")),
        Halt::Failed(failed) => text!("CallFailed: ", failed.sentence()),
        Halt::Fault(fault) => fault.text(),
    }
}

fn spent_sentence(spent: &Path) -> Text {
    text!(
        "the approval admits no run: an entry stands at ",
        Text::from_os(spent.as_os_str()),
        ", the name of its spent mark, and a run needs the owner's new approval, which names \
         another evidence directory",
    )
}

pub(super) fn lock_sentence(directory: &Path, error: &LockError) -> Text {
    let mut sentence = Text::from_os(directory.as_os_str());
    match error {
        LockError::Open(error) => {
            sentence.push_str(&format!(" cannot be opened: {}", strerror(error)));
        }
        LockError::Taken(error) => sentence.push_str(&format!(
            " is held by a run, watch, restore or seal that has not ended: {}",
            strerror(error)
        )),
    }
    sentence
}

pub(super) fn probe_refusal(root: &Path, error: &ProbeError) -> Halt {
    match error {
        ProbeError::Unnamed(error) => Halt::refused(text!(
            Text::from_os(root.as_os_str()),
            " takes no unnamed file, so no mark can be written there: ",
            &strerror(error),
        )),
        ProbeError::Unresolved(resolved) => Halt::refused(text!(
            Text::from_os(resolved.as_os_str()),
            " does not resolve, so no unnamed file in ",
            Text::from_os(root.as_os_str()),
            " can be linked to a mark's name",
        )),
    }
}

const MARKS: (&str, &str) = ("the run's marks", "the evidence directory");
const SPENT_MARK: (&str, &str) = ("the approval's spent mark", "the operator file's directory");

fn memory_refusal(
    directory: &Path,
    kind: io::Result<u32>,
    (lost, kept): (&str, &str),
) -> Option<Text> {
    match kind.map(in_memory) {
        Ok(None) => None,
        Ok(Some(name)) => Some(text!(
            Text::from_os(directory.as_os_str()),
            " is on ",
            name,
            ", which keeps its files in memory, so a restart of the host would lose ",
            lost,
            "; keep ",
            kept,
            " on a disk file system",
        )),
        Err(error) => Some(text!(
            Text::from_os(directory.as_os_str()),
            "'s file system cannot be read, so whether ",
            lost,
            " would hold across a restart of the host is unknown: ",
            &strerror(&error),
        )),
    }
}

fn start_words(left: f64, late: &str) -> String {
    let bound = format!(
        "A start before {late} may end the judge's observation before the run window's end"
    );
    let start = "start the instance and run restore once watch has exited 0";
    let wait = left.ceil();
    if wait.is_finite() && wait >= 1.0 {
        format!(
            "{start} and {wait:.0} s have passed. {bound}. The wait counts from this line on \
             this host's wall clock, and the bound is a POSIX second on that clock"
        )
    } else {
        format!("{start}. {bound}")
    }
}

fn member<'v>(object: &'v Object, key: &str) -> &'v Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the checked value holds {key}"))
}

fn member_object<'v>(object: &'v Object, key: &str) -> &'v Object {
    member_object_of(member(object, key))
}

fn member_object_of(value: &Value) -> &Object {
    match value {
        Value::Object(object) => object,
        other => panic!("{other:?} is the object the checks admitted"),
    }
}
