//! [`episode`] runs one FIS episode to its exit code: the run and its completion under an armed
//! signal record, cleanup under a disarmed record, then the custody marker's step, the receipt and
//! the verdict's two lines.
//!
//! `episode` reads signals from the [`Delivered`] store alone. The caller installs the handlers
//! that deliver SIGTERM and SIGINT into that store before the call. `episode` takes a stored
//! signal during the run, before and after cleanup, after the marker's step and after each successful receipt
//! write short of the third. A signal that the store still holds when `episode` returns is the
//! caller's to act on.
//!
//! A signal taken during the run ends the run, and cleanup follows. The section keeps its first
//! failure, so a failure that a cleanup step recorded before `episode` took a signal stays
//! `first_failure` and the interruption sets the status and the exit code alone.
//!
//! The exit code is 4 while the host stays held: the case exited 4, the section holds
//! `custody_unknown`, or the marker could not be written or removed. Otherwise the code is 5 for an
//! interrupted episode, and otherwise 0 for the verdict `HELD`, 1 for `DISPROVEN` or
//! `INCONCLUSIVE` and 2 for any other verdict.
//!
//! A section that holds `nan` or an infinity has no JSON form. `episode` then attempts to remove
//! the receipt's file and names the failure on `err`. A failed removal can leave a receipt that an
//! earlier write of the same call installed. When the write to `err` fails, `episode` returns that
//! error. Otherwise the failure becomes `first_failure` if the section holds none, and `episode`
//! returns the section's exit code. An error from writing the verdict's lines can follow a
//! written receipt.

use std::any::Any;
use std::fs;
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::episode::{Episode, Invocation, Stopped};
use super::error::Error;
use super::failure::{Failure, SystemError};
use super::marker::{Moment, Progress, Unremoved};
use super::operator::Operator;
use super::profiles::Manifest;
use super::seam::{Case, Seam};
use super::section::{Section, Status, Verdict};
use super::whole::{parent, sync, write_file};
use crate::hardware_lane::{HELD, INTERRUPTED};
use crate::host_stop::{Delivered, Files, Interrupted, Record, Signal};
use crate::json::{self, Integer, Value};
use crate::python::{equal, say, str_of, truthy};
use crate::text::{Text, text};

/// One write, then one for each of two signals of different numbers.
const WRITES: usize = 3;

#[derive(Clone, Debug)]
enum Fault {
    Failed(Failure),
    Panicked(Text),
}

impl Fault {
    fn classed(&self) -> Text {
        match self {
            Self::Failed(failure) => failure.classed(),
            Self::Panicked(classed) => classed.clone(),
        }
    }
}

/// If dropping `payload` panics, `panicked` forgets the second payload and returns the text of the
/// first.
fn panicked(payload: Box<dyn Any + Send>) -> Text {
    let classed = crate::host_stop_controller::Fault::panic(payload.as_ref()).text();
    if let Err(second) = catch_unwind(AssertUnwindSafe(|| drop(payload))) {
        std::mem::forget(second);
    }
    classed
}

/// When `step` panics, `caught` ends the hold on `record` before it reads the panic's payload.
fn caught<T>(record: &mut Record<'_>, step: impl FnOnce(&mut Record<'_>) -> T) -> Result<T, Fault> {
    match catch_unwind(AssertUnwindSafe(|| step(record))) {
        Ok(result) => Ok(result),
        Err(payload) => {
            record.end_hold();
            Err(Fault::Panicked(panicked(payload)))
        }
    }
}

fn halted<E: Into<Halt>>(caught: Result<Result<(), E>, Fault>) -> Result<(), Halt> {
    caught.map_err(Halt::Fault)?.map_err(Into::into)
}

fn take(record: &mut Record<'_>) -> Option<Signal> {
    record.arm();
    match record.read() {
        Err(Interrupted(signal)) => Some(signal),
        Ok(()) => {
            record.disarm();
            None
        }
    }
}

struct Closing<'e, 'a, C> {
    episode: &'e mut Episode<'a, C>,
    interrupted: bool,
}

impl<C: Case> Closing<'_, '_, C> {
    fn interruption(&mut self, signal: Signal, during: &str) {
        self.interrupted = true;
        let reason = text!(
            "the controller was interrupted by signal ",
            Text::from(signal.number().to_string()),
            during
        );
        self.episode
            .section
            .fail(Verdict::Inconclusive, reason, None);
        self.episode.section.set_status(Status::ControllerLost);
    }

    fn late(&mut self, record: &mut Record<'_>) {
        if let Some(signal) = take(record) {
            self.interruption(signal, " during cleanup");
        }
    }

    fn ended(
        &mut self,
        record: &mut Record<'_>,
        result: Result<(), Halt>,
    ) -> Result<bool, Stopped> {
        let stored = record.read().err();
        if let Some(Interrupted(signal)) = stored {
            self.interruption(signal, "");
        }
        let section = &mut self.episode.section;
        match result {
            Ok(()) => return Ok(stored.is_none()),
            Err(Halt::Bound(error)) if stored.is_none() => return Err(Stopped::Bound(error)),
            Err(Halt::Bound(_)) => {}
            Err(Halt::Escaped(failure)) if stored.is_none() => {
                return Err(Stopped::Failed(failure));
            }
            Err(Halt::Escaped(_)) => {}
            Err(Halt::Interrupted(signal)) => self.interruption(signal, ""),
            Err(Halt::Rejected(sentence)) => section.fail(Verdict::Invalid, sentence, None),
            Err(Halt::Fault(fault)) => {
                section.fail(
                    Verdict::Inconclusive,
                    text!("the controller failed: ", fault.classed()),
                    Some(Status::ControllerLost),
                );
                let episode = &mut *self.episode;
                if matches!(fault, Fault::Panicked(_))
                    && episode.case_log.is_some()
                    && episode.case.is_none()
                {
                    let reason = "the case's start panicked; it may still hold the devices";
                    episode.insert("custody_unknown", Value::String(Text::from(reason)));
                }
            }
        }
        Ok(false)
    }

    fn run<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
    ) -> Result<(), Stopped> {
        record.arm();
        let episode = &mut *self.episode;
        let ran = halted(caught(record, |record| episode.run(seam, files, record)));
        if !self.ended(record, ran)? {
            return Ok(());
        }
        let episode = &mut *self.episode;
        let completed = halted(caught(record, |record| {
            episode.complete(seam, files, record)
        }));
        self.ended(record, completed)?;
        Ok(())
    }

    fn clean<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
    ) -> Result<(), Stopped> {
        self.late(record);
        debug_assert!(!record.is_armed());
        let interrupted = self.interrupted;
        let episode = &mut *self.episode;
        let cleaned = caught(record, |record| {
            episode.cleanup(seam, files, record, interrupted)
        })
        .and_then(|result| result.map_err(Fault::Failed));
        self.late(record);
        let Err(fault) = cleaned else {
            return Ok(());
        };
        self.escaped(&fault);
        match fault {
            Fault::Failed(failure @ Failure::Overflow(_)) => Err(Stopped::Failed(failure)),
            _ => Ok(()),
        }
    }

    fn escaped(&mut self, fault: &Fault) {
        let episode = &mut *self.episode;
        let progress = episode.progress();
        unconfirmed(&mut episode.section, &progress, fault.classed());
        // A panic or an overflow left cleanup with steps unrun, so behind the arming the fault's
        // end is unconfirmed whatever the steps that ran recorded.
        let cut = matches!(
            fault,
            Fault::Panicked(_) | Fault::Failed(Failure::Overflow(_))
        );
        if cut && progress.lost_creation.is_some() {
            episode.insert("fault_end_unconfirmed", Value::Bool(true));
        }
        let settled =
            episode.section.contains("case_exit") || episode.section.contains("custody_unknown");
        let reason = match episode.case.as_mut().map(look) {
            None => None,
            Some(None) => Some(Text::from(
                "cleanup failed before the case ended; it may still hold the devices",
            )),
            Some(Some(_)) if settled => None,
            Some(Some(code)) if code < 0 => Some(text!(
                "cleanup failed and the lane's supervisor died by signal ",
                Text::from(code.unsigned_abs().to_string()),
                "; its case group may still hold the devices"
            )),
            Some(Some(code)) if code == i32::from(HELD) => {
                Some(Text::from("cleanup failed and the case left custody held"))
            }
            Some(Some(_)) => None,
        };
        if let Some(reason) = reason {
            episode.insert("custody_unknown", Value::String(reason));
        }
    }

    /// Whether the section holds a doubt that the final marker names: a fault whose end is
    /// unconfirmed, or a case whose custody is unknown.
    fn doubt(&self) -> bool {
        let section = &self.episode.section;
        section.get("fault_end_unconfirmed").is_some_and(truthy)
            || section.contains("custody_unknown")
    }

    fn mark(&mut self, files: &impl Files, record: &mut Record<'_>) -> Result<(), Failure> {
        let episode = &mut *self.episode;
        let progress = episode.progress();
        let note = "after the episode";
        let section = &mut episode.section;
        episode
            .marker
            .write(files, record, section, &progress, note, None, Moment::Final)
    }

    /// `hold` handles the final marker when an error ends the episode before its receipt. `hold`
    /// attempts the write when `fault_end_unconfirmed` is truthy or when `custody_unknown` is
    /// present and `lstat` reports `NotFound`. With no
    /// doubt, the marker that stands stays as it is. A marker that cannot be written is named on
    /// `err`, the one record of it on this path.
    ///
    /// The step leaves a marker at least as strong as the arming marker whose write returned. An
    /// overflow that leaves cleanup behind the arming has recorded the fault's end as unconfirmed,
    /// so the final marker is durable, as the arming marker was, and names the template while its
    /// deletion is unconfirmed. When `fault_end_unconfirmed` is truthy, `hold` attempts the final
    /// marker's write.
    ///
    /// When the section contains `custody_unknown` and `fault_end_unconfirmed` is falsy, `hold`
    /// checks the marker path with `lstat` before the write. If `lstat` reports `NotFound`, `hold`
    /// attempts to write the final marker. If an entry stands at the path and
    /// `progress().lost_creation` is set, `hold` keeps that entry, which the run wrote as its
    /// arming marker. If an entry stands and `progress().lost_creation` is `None`, `hold` leaves
    /// the entry unchanged and names it on `err`. If `lstat` fails with another error, `hold`
    /// names the error on `err` and returns before the marker write.
    fn hold(&mut self, files: &impl Files, record: &mut Record<'_>, err: &mut dyn Write) {
        debug_assert!(!record.is_armed());
        if !self.doubt() {
            return;
        }
        let section = &self.episode.section;
        let fault = section.get("fault_end_unconfirmed").is_some_and(truthy);
        let armed = self.episode.progress().lost_creation.is_some();
        let marker = &self.episode.marker;
        let shown = marker.shown().clone();
        if !fault {
            let kept = match files.lstat(marker.path()) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => Some(SystemError::of(&error, &[marker.path()]).to_string()),
                Ok(_) if armed => return,
                Ok(_) => Some("an entry stands at the marker's name".to_owned()),
            };
            if let Some(reason) = kept {
                let _ = writeln!(err, "quarantine marker unwritten: {shown}: {reason}");
                return;
            }
        }
        if let Err(failure) = self.mark(files, record) {
            let _ = writeln!(err, "quarantine marker unwritten: {shown}: {failure}");
        }
    }

    fn settle(&mut self, files: &impl Files, record: &mut Record<'_>) -> Result<bool, Stopped> {
        debug_assert!(!record.is_armed());
        let mut quarantined = true;
        if self.doubt() {
            match self.mark(files, record) {
                Ok(()) => {}
                Err(Failure::System(error)) => {
                    let unwritten = text!("unwritten: ", error.to_string());
                    self.episode.insert("quarantine", Value::String(unwritten));
                    quarantined = false;
                }
                Err(
                    other @ (Failure::Unreadable(_)
                    | Failure::Refused(_)
                    | Failure::Overflow(_)
                    | Failure::Value(_)
                    | Failure::Interrupted(_)),
                ) => return Err(Stopped::Failed(other)),
            }
        } else {
            let episode = &mut *self.episode;
            match episode.marker.remove(files, &mut episode.section) {
                Ok(()) => {}
                Err(Unremoved::Removal(error)) => {
                    let stays = text!(episode.marker.shown(), " stays: ", error.to_string());
                    episode.insert("quarantine", Value::String(stays));
                    quarantined = false;
                }
                Err(Unremoved::Check(error)) => {
                    return Err(Stopped::Failed(Failure::System(error)));
                }
            }
        }
        self.late(record);
        Ok(quarantined)
    }

    fn receipt(
        &mut self,
        files: &impl Files,
        record: &mut Record<'_>,
        err: &mut dyn Write,
    ) -> io::Result<bool> {
        debug_assert!(!record.is_armed());
        let path = self.episode.receipt.clone();
        let mut taken: Option<Signal> = None;
        for write in 1..=WRITES {
            let written = match json::indented(&self.episode.section.receipt()) {
                Ok(mut text) => {
                    text.push('\n');
                    write_file(files, record, &path, &text).map_err(|error| error.to_string())
                }
                Err(refused) => Err(refused.to_string()),
            };
            if let Err(error) = written {
                self.unwritten(files, err, &error)?;
                return Ok(false);
            }
            if write == WRITES {
                break;
            }
            match take(record) {
                Some(signal) if taken != Some(signal) => {
                    taken = Some(signal);
                    self.interruption(signal, " during cleanup");
                }
                _ => break,
            }
        }
        Ok(true)
    }

    fn unwritten(
        &mut self,
        files: &impl Files,
        err: &mut dyn Write,
        error: &str,
    ) -> io::Result<()> {
        let path = &self.episode.receipt;
        if fs::remove_file(path).is_ok() {
            let _ = sync(files, &parent(path));
        }
        let shown = Text::from_os(path.as_os_str());
        writeln!(err, "receipt unwritten: {shown}: {error}")?;
        let reason = text!(
            "the receipt ",
            shown,
            " could not be written: ",
            error.to_string()
        );
        self.episode
            .section
            .fail(Verdict::Inconclusive, reason, None);
        Ok(())
    }

    /// `lines` writes the verdict's line to `out` in one write through [`say`], and the receipt's
    /// line to `err` where `written` is set. `say` escapes each code point of U+0000 to U+001F,
    /// U+007F to U+009F, U+2028 and U+2029 as Python's `repr` does and writes each surrogate as
    /// `\udXXX`, the surrogate that stands for a byte that is no UTF-8 among them, so the verdict's
    /// line is one line whatever a name, a path or a text of the first failure holds.
    fn lines(
        &self,
        name: &Text,
        written: bool,
        mut out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> io::Result<()> {
        let section = &self.episode.section;
        let verdict = section.get("verdict").map(str_of).unwrap_or_default();
        let mut line = text!(name, ": ", verdict);
        if verdict != "HELD" {
            line.push_str(": ");
            line.push_text(
                &section
                    .get("first_failure")
                    .map_or_else(|| Text::from("None"), str_of),
            );
        }
        say(&mut out, &line)?;
        if written {
            writeln!(
                err,
                "receipt: {}",
                Text::from_os(self.episode.receipt.as_os_str())
            )?;
        }
        Ok(())
    }

    fn code(&self, quarantined: bool) -> u8 {
        let section = &self.episode.section;
        let held = Value::Integer(Integer::from(u64::from(HELD)));
        let case_held = section
            .get("case_exit")
            .is_some_and(|code| equal(code, &held));
        if case_held || section.contains("custody_unknown") || !quarantined {
            return HELD;
        }
        if self.interrupted {
            return INTERRUPTED;
        }
        match section.get("verdict") {
            Some(Value::String(verdict)) if *verdict == "HELD" => 0,
            Some(Value::String(verdict))
                if *verdict == "DISPROVEN" || *verdict == "INCONCLUSIVE" =>
            {
                1
            }
            _ => 2,
        }
    }
}

/// `look` returns `Some(code)` when `Case::ended` reports an exit code. It returns `None` when the
/// case is running or `Case::ended` returns an error or panics.
fn look<C: Case>(case: &mut C) -> Option<i32> {
    match catch_unwind(AssertUnwindSafe(|| case.ended().ok().flatten())) {
        Ok(code) => code,
        Err(payload) => {
            panicked(payload);
            None
        }
    }
}

fn unconfirmed(section: &mut Section, progress: &Progress, classed: Text) {
    let set = |section: &mut Section, key: &str, value: Value| {
        section
            .insert(key, value)
            .expect("the close-out's keys are none the rules own");
    };
    let reason = text!("cleanup failed: ", classed);
    section.fail(Verdict::Inconclusive, reason, None);
    section.set_status(Status::ControllerLost);
    set(section, "cleanup_failure", Value::String(classed));
    let experiment = progress
        .experiment_id
        .as_ref()
        .is_some_and(|id| !id.is_empty());
    if (experiment || progress.requested) && progress.restoration != Some(true) {
        set(section, "fault_end_unconfirmed", Value::Bool(true));
    }
    if let Some(tag) = progress.lost_creation.clone().filter(|tag| !tag.is_empty())
        && !progress.template_gone
    {
        set(section, "fault_end_unconfirmed", Value::Bool(true));
        if !section.contains("template_unconfirmed") {
            set(section, "template_unconfirmed", Value::String(tag));
        }
    }
}

enum Halt {
    Rejected(Text),
    Bound(Error),
    Escaped(Failure),
    Interrupted(Signal),
    Fault(Fault),
}

impl From<Stopped> for Halt {
    fn from(stopped: Stopped) -> Self {
        match stopped {
            Stopped::Rejected(rejected) => Self::Rejected(rejected.sentence().clone()),
            Stopped::Bound(error) => Self::Bound(error),
            Stopped::Failed(failure) => failure.into(),
        }
    }
}

impl From<Failure> for Halt {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Interrupted(Interrupted(signal)) => Self::Interrupted(signal),
            overflow @ Failure::Overflow(_) => Self::Escaped(overflow),
            other => Self::Fault(Fault::Failed(other)),
        }
    }
}

/// `episode` runs one episode of the profile `name`: the run, then cleanup, then the marker's
/// step, the receipt and the verdict's lines. It returns the episode's exit code and its section.
///
/// The caller holds the host's reservation from before
/// [`held_custody`](crate::hardware_host::held_custody) returned an empty result until `episode`
/// returns, and assigns each episode under that reservation a distinct name. The
/// arming step writes `<custody>/fis-<episode>.json`, and `settle` attempts to replace or
/// remove the entry at that name.
///
/// `episode` reads signals from `delivered`, which the caller's handlers fill. A signal the store
/// still holds at the return is the caller's to act on. The exit code is 4 for a held host, then 5
/// for an interrupted episode, then the verdict's 0, 1 or 2.
///
/// # Errors
///
/// `episode` propagates construction errors. A bound's error or an overflow that escapes the run
/// or cleanup reaches the caller after `hold` runs. A cleanup error takes precedence. `episode`
/// records other failures from the run and cleanup in the returned section. `episode` propagates
/// `settle` errors and converts `receipt` and `lines` I/O errors to [`Stopped`]. An error from
/// `lines` can follow a written receipt. A failed removal after a failed rewrite can leave an
/// earlier receipt in place.
#[allow(clippy::too_many_arguments)]
pub fn episode<S: Seam>(
    seam: &mut S,
    files: &impl Files,
    delivered: &Delivered,
    invocation: Invocation<'_>,
    manifest: Manifest<'_>,
    name: &Text,
    operator: &Operator,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(u8, Section), Stopped> {
    let mut state: Episode<'_, S::Case> =
        Episode::new(files, invocation, manifest, name, operator)?;
    let mut record = Record::new(delivered);
    let mut closing = Closing {
        episode: &mut state,
        interrupted: false,
    };
    let ran = closing.run(seam, files, &mut record);
    let cleaned = closing.clean(seam, files, &mut record);
    if let Err(stopped) = cleaned.and(ran) {
        closing.hold(files, &mut record, err);
        return Err(stopped);
    }
    let quarantined = closing.settle(files, &mut record)?;
    let written = closing.receipt(files, &mut record, err).map_err(lined)?;
    closing.lines(name, written, out, err).map_err(lined)?;
    let code = closing.code(quarantined);
    Ok((code, state.section))
}

fn lined(error: io::Error) -> Stopped {
    Stopped::Failed(Failure::System(SystemError::of(&error, &[])))
}

#[cfg(test)]
#[path = "close_out_tests.rs"]
mod tests;
