use super::held::{Held, held};
use super::lane::{Case, Error, recorded};
use super::role::{Execution, Halt};
use super::supervise::{Ended, Start};
use crate::environ::Environ;
use crate::hardware_host::unmark_own_custody;
use crate::host_stop::{Delivered, Record};
use crate::json::{Object, Value};
use crate::test_run::Stop;
use crate::text::{Text, text};
use std::ffi::OsString;
use std::path::Path;

impl Execution<'_> {
    /// `supervised_case` returns `Ok(None)` if it reads a recorded signal after appending `start`
    /// and before calling `lane.supervise`. The entry's `start` is the start event that the log
    /// holds: the event of an append that returned, and the event of one whose unlock or close
    /// failed behind its whole line, as [`recorded`] reads it, and the case starts behind
    /// either. An append error other than `Written`, or a supervision refusal, returns `Err`.
    /// For a started case, `Ok(Some(status))` carries the exit code or negated signal of an exit,
    /// `None` for a close, and the leader's status behind a kill. Where the entry holds `stop`,
    /// `reaped` records the wait status of an ended leader, including one that a held group keeps
    /// unreaped. `supervised_case` removes the group's marker when every post-start step succeeds,
    /// the lane holds no row for the group and no read of the ending step found a member of
    /// it. The removal reads the file first and takes it away only where it names this
    /// process, this episode and this case. A case that exits with a member left in its
    /// group takes [`Lane::contain_or_hold`](super::Lane::contain_or_hold), and so does one
    /// that exits with another status than 0 where a controller is configured.
    #[expect(clippy::too_many_arguments)]
    pub(super) fn supervised_case(
        &mut self,
        case: &Case,
        entry: &mut Object,
        argv: &[OsString],
        environ: &Environ,
        cwd: Option<&Path>,
        stdout: &Path,
        stderr: &Path,
    ) -> Result<Option<Option<i32>>, Halt> {
        let lane = self.lane.as_mut().expect("the lane stands ahead of a case");
        let mut fields = Object::new();
        fields.insert("case", Value::String(case.id.clone()));
        let delivered = Delivered::new();
        let appended = lane.observer.append(
            &mut lane.clocks,
            &mut Record::new(&delivered),
            "start",
            fields,
        );
        match recorded(appended) {
            Ok(event) => entry.insert("start", event.map_or(Value::Null, Value::Object)),
            Err(error) => return Err(self.faulted(Text::from(error.to_string()))),
        }
        if let Some(signal) = self.terminated() {
            self.fail(text!(
                "interrupted by signal ",
                signal,
                " before ",
                &case.id,
                " started"
            ));
            return Ok(None);
        }
        let start = Start {
            argv,
            environ,
            cwd,
            stdout,
            stderr,
        };
        let lane = self.lane.as_mut().expect("the lane stands ahead of a case");
        let mut supervised = match lane.supervise(case, entry, &start) {
            Ok(supervised) => supervised,
            Err(Error::Refused { code, reason }) => {
                return Err(self.halted(Stop::Refused { code, reason }));
            }
            Err(Error::Start(stop)) => return Err(self.halted(stop)),
            Err(error) => return Err(self.faulted(Text::from(error.to_string()))),
        };
        let controller = self.args.controller.clone();
        let seconds = self.args.controller_seconds;
        let lane = self.lane.as_mut().expect("the lane stands ahead of a case");
        let (mut status, acted) = match supervised.ended() {
            Ok(Ended::Exited {
                status,
                descendants,
            }) => {
                let status = *status;
                // An exit other than 0 shows nothing of the case's device functions. Where a
                // controller is configured it is asked for the containment, as behind an
                // exit with a member left: its acknowledgement is what lifts the fence there.
                let configured = controller
                    .as_ref()
                    .is_some_and(|command| !command.is_empty());
                let acted = if *descendants || (status != 0 && configured) {
                    lane.contain_or_hold(case, entry, &supervised, controller.as_ref(), seconds)
                } else {
                    Ok(())
                };
                (Some(status), acted)
            }
            Ok(Ended::Stopped(_)) => (
                None,
                lane.close(case, entry, &supervised, controller.as_ref(), seconds),
            ),
            Ok(Ended::Kill) => {
                lane.kill(case, entry, &mut supervised, controller.as_ref(), seconds)
            }
            Ok(Ended::Dumped(_)) => (None, Ok(())),
            Err(error) => (None, Err(Error::refused(Text::from(error.to_string())))),
        };
        let ended = lane.end(&mut supervised, entry);
        let pid = supervised.pid();
        let reaped = supervised.reaped();
        if matches!(supervised.ended(), Ok(Ended::Kill)) && status.is_some() {
            status = reaped.or(status);
        }
        let read = reaped.or_else(|| match held(pid) {
            Ok(Held::Ended(status)) if ended.is_ok() => Some(status),
            _ => None,
        });
        if entry.get("stop").is_some()
            && let Some(read) = read
        {
            entry.insert("reaped", super::case::integer(i64::from(read)));
        }
        let passed = acted.is_ok() && ended.is_ok();
        let rowless = lane.held().iter().all(|(group, _)| *group != pid);
        if passed && rowless && !supervised.keeps_marker() {
            // The removal reads the file first: it takes away the marker that this process
            // wrote for this episode and case, and leaves every other file at that name.
            unmark_own_custody(&lane.directory, pid, &lane.marks.episode, &case.id);
        }
        if let Err(error) = acted.and(ended) {
            return Err(self.faulted(Text::from(error.to_string())));
        }
        Ok(Some(status))
    }
}

#[cfg(test)]
#[path = "ending_tests.rs"]
pub(super) mod tests;
