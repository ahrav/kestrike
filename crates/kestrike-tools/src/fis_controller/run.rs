//! The run of one FIS episode, from its first target check to the start's acknowledgement.
//!
//! [`Episode::run`] takes these steps in order and ends at the first that records a failure or
//! returns an error; each step that records a failure records it in the section and returns `Ok`.
//!
//! 1. The target check.
//! 2. Five of the case's six variables: the profile's I/O timeout, the three marks' paths and the
//!    phase bound rounded up as the case's deadline in whole seconds. Step 5 adds the sixth.
//! 3. Each mark, in the order started, ended, abandoned: a link at its name is the controller's
//!    rejection, and a file at its name is removed.
//! 4. The case's words: `--lane` split by the shell's rules, then `run --profile <lane profile>
//!    --role <lane role> --episode <episode> --observer <dir> --artifacts <dir> --custody <dir>
//!    --manifest <hardware manifest>`, each directory as given.
//! 5. The launch identity: the lane's profile and role, the episode, the checkout's revision and the
//!    facts of the mappings file `KESTRIKE_MAPPINGS` names. The launch reads the file anew, behind
//!    the revision's `git`, through `mapped_facts`: one bounded read whose two passes agree gives
//!    the target check's verdict on the record and the facts of the same bytes. The run stores the
//!    identity where the read and the record pass and the facts' `volume` equals every volume of
//!    the contract. It records a refused read or record with the check's own sentence, and a
//!    volume of another ID with the check's `unexpected targets` refusal, each as `INVALID`, and
//!    ends ahead of step 6 with the identity unset. Behind that comparison the run adds the case's
//!    sixth variable, `KESTRIKE_FIS_EXPECTED_VOLUME`: the contract's first volume, which the
//!    comparison held equal to each other one. The run reads that value from the contract alone,
//!    whatever its own environment and the file's facts hold.
//! 6. The frontier: the observer log's highest ordinal, or 0, read before the case starts, so every
//!    event the new case appends lies past it and a `ready` event an earlier run left lies behind it.
//! 7. The case's start through [`start`]: both streams to `fis-<episode>.case.log` under the resolved
//!    artifacts directory, opened `O_WRONLY | O_CREAT | O_TRUNC | O_NOFOLLOW | O_NONBLOCK |
//!    O_NOCTTY` with mode 0644, as a regular file alone, and closed once the start returns; the
//!    reservation, where the invocation holds one. An entry at the log's name that is no regular
//!    file ends the run there with the open's error, ahead of the case's start: a link, a FIFO
//!    with no reader, and what the opened descriptor shows to be none, as a FIFO with a reader.
//! 8. The run's deadline: one monotonic reading behind the start plus [`run_bound`].
//! 9. The readiness window of the profile's `ready_seconds`: until a `ready` event of the lane's
//!    role and profile stands past the frontier, each turn ends the run as `INCONCLUSIVE` where the
//!    case has ended or the window has passed; under a `multi-attach-one` profile each turn makes
//!    the target check with the window's deadline until one is refused or cut, and none after it;
//!    then one poll's sleep. A check that was refused or cut there ends the run behind the wait.
//! 10. The target check.
//! 11. The arming: the creation's tag `template-` and the start's token `start-`, each with the 32
//!     hexadecimal digits of a random version 4 UUID, go into the section as `template_token` and
//!     `start_token`; the custody marker is written naming both, and only then is the tag held as a
//!     creation that may be lost.
//! 12. The creation, whose template goes into the section as `template_id`; with none, the run ends
//!     as `INCONCLUSIVE` with the status `FAILED_TO_INJECT`.
//! 13. The target check.
//! 14. One reading of the monotonic clock in nanoseconds, then the start; with no experiment and no
//!     failure recorded, the run ends as `INCONCLUSIVE` with `FAILED_TO_INJECT`.
//! 15. The experiment's ID goes into the section as `experiment_id`.
//!
//! The creation and the start each send their request in one effect window, from one reading plus
//! the contract's effect timeout cut at the run's deadline, until a reply acknowledges an ID; no
//! resend opens a window of its own. Before each request the start ends where the case has exited,
//! which before the first request clears the nanosecond reading; before each resend it ends where the
//! window has passed, and else makes the target check with the window's deadline and ends where a
//! failure stands, the case has exited or the window has passed.
//!
//! Each failure the run records goes through [`Episode::fail`], which reads the signal record first:
//! where a signal stands under a record that is armed and not held, the run returns the interruption
//! and records nothing, neither the failure nor the signal.
//!
//! The run stops nothing: each end leaves the case, the tag, the template and the reading in the
//! episode's state for the phases after it. The run closes its handle of the case's log through the
//! seam once the start has returned, with a started case stored first. Where that close fails
//! behind a start that succeeded, the run returns the close's error and the episode holds the
//! case. A start a signal interrupted returns the interruption, whatever the close gives. A token's 16 bytes come from `/dev/urandom`, with the bits of a version 4 UUID set.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use super::aws::words;
use super::bounds::{phase_bound, run_bound};
use super::deadline::{now, start};
use super::episode::{Episode, Invocation, Stopped, field, lane, linked};
use super::error::Error;
use super::failure::{Failure, SystemError, observer_failure};
use super::mappings::mapped_facts;
use super::marker::Moment;
use super::replies::{acknowledged, ask};
use super::seam::{Case, Launch, Seam};
use super::seconds::{Seconds, whole_float};
use super::section::{Status, Verdict};
use super::targets::{Target, Targets, check_targets, unexpected_targets};
use super::template::Template;
use super::whole::{episode_file, is_symlink, make_directory};
use crate::environ;
use crate::fixtures::close;
use crate::hardware_host::{
    Clocks, EventError, ObserverError, RevisionError, git_revision_until, past,
};
use crate::host_stop::{Files, Record};
use crate::json::{self, Integer, Object, Value};
use crate::paths;
use crate::process::refuse_ignored_sigchld;
use crate::python::{hex, str_of, truthy};
use crate::shell;
use crate::text::{Text, text};

const RANDOM: &str = "/dev/urandom";

impl<C: Case> Episode<'_, C> {
    /// Runs the episode from its first target check to the start's acknowledgement, as the module
    /// states. An episode runs once: a second call is refused and changes nothing. The run starts
    /// children whose exits it reads, the calls', the revision's `git` and the case, so it is refused
    /// at its entry where SIGCHLD is ignored or set with `SA_NOCLDWAIT`.
    ///
    /// # Errors
    ///
    /// [`Failure::Refused`] for a second call, and for SIGCHLD ignored or set with `SA_NOCLDWAIT` or
    /// a disposition that cannot be read, each before any call or start and with nothing recorded;
    /// [`Stopped::Rejected`] for a link at a mark's name, before the case starts; [`Stopped::Bound`]
    /// for a bound past the largest float; [`Stopped::Failed`] for a step's failure, among them: a
    /// call's or a sleep's signal, a read of the clock, of the observer log or of `/dev/urandom`
    /// that fails, a profile whose `ready_seconds` or `duration_seconds` is absent or no number, the
    /// revision's `git`, the case's start or a look at its end, a `--lane` the shell cannot split,
    /// the case log's open or close, and the marker's write. A mappings file that cannot be read is
    /// a refusal recorded in the section with the read's own sentence, at the target check's read
    /// and at the launch's, which leaves the launch identity unset.
    ///
    /// `run` returns [`Failure::Unreadable`] for a lane `role` that is no string when it builds
    /// the case's words, after it removes the marks and splits `--lane`, and before it starts the
    /// revision's `git`. `run` returns [`Failure::Interrupted`] when the record raises a signal
    /// while that `git` runs.
    pub fn run<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
    ) -> Result<(), Stopped> {
        if self.ran {
            return Err(Failure::Refused(Text::from("the episode has run once")).into());
        }
        self.ran = true;
        refuse_ignored_sigchld().map_err(|reason| Failure::Refused(Text::from(reason)))?;
        if !self.checked(seam, record)? {
            return Ok(());
        }
        let Some(frontier) = self.launch(seam, files, record)? else {
            return Ok(());
        };
        let ready_seconds = Seconds::of(field(self.profile, "ready_seconds")?)
            .ok_or_else(|| {
                Failure::Unreadable(Text::from("the profile's ready_seconds is no number"))
            })?
            .float()?;
        let deadline = self.deadlines.window(seam.clocks(), ready_seconds)?;
        if !self.ready(seam, record, deadline, &frontier)? {
            return Ok(());
        }
        if !self.checked(seam, record)? {
            return Ok(());
        }
        let tag = text!("template-", uuid4()?);
        let token = text!("start-", uuid4()?);
        self.insert("start_token", Value::String(token));
        self.insert("template_token", Value::String(tag.clone()));
        let progress = self.progress();
        self.marker.write(
            files,
            record,
            &mut self.section,
            &progress,
            "armed before the template's creation",
            Some(&tag),
            Moment::During,
        )?;
        self.lost_creation = Some(tag.clone());
        self.template_id = self.create(seam, record, &tag)?;
        self.insert(
            "template_id",
            self.template_id.clone().map_or(Value::Null, Value::String),
        );
        let Some(template) = self.template_id.clone() else {
            self.fail(
                record,
                Verdict::Inconclusive,
                text!(
                    "the experiment template was not created; one tagged ",
                    tag,
                    " may remain"
                ),
                Some(Status::FailedToInject),
            )?;
            return Ok(());
        };
        if self.failed() || !self.checked(seam, record)? {
            return Ok(());
        }
        self.requested_ns = Some(
            seam.clocks()
                .monotonic_ns()
                .map_err(|error| Failure::System(SystemError::of(&error, &[])))?,
        );
        let Some(experiment) = self.start_experiment(seam, record, &template)? else {
            if self.failed() {
                return Ok(());
            }
            let reason = if self.case_exited()? {
                "the case ended before the experiment started"
            } else {
                "the experiment did not start"
            };
            self.fail(
                record,
                Verdict::Inconclusive,
                Text::from(reason),
                Some(Status::FailedToInject),
            )?;
            return Ok(());
        };
        self.insert("experiment_id", Value::String(experiment.clone()));
        self.experiment_id = Some(experiment);
        Ok(())
    }

    /// Steps 2 to 8: the case's variables, the marks, the words, the launch identity, the frontier,
    /// the case's start and the run's deadline; returns the frontier, or none where step 5 recorded
    /// its refusal.
    ///
    /// Step 5 reads the mappings file anew through [`mapped_facts`], so its verdict is of the file
    /// as it stands behind the first target check's describe and the revision's `git`. That check
    /// read the file earlier, and a release and a bind between the two reads, of another volume or
    /// of a local device under the contract's volume, would start the case on a device outside the
    /// contract. The one read gives the check's verdict on the record and the facts of the same
    /// bytes, so the launch refuses whatever the check's read or its record rule refuses, with the
    /// check's sentence, and takes facts only of bytes that rule passed. It then holds the `volume`
    /// of those facts to the contract's volumes, through [`unexpected_targets`], and stores that
    /// same object as the identity's `mappings`. Each refusal stands ahead of the identity's store,
    /// the frontier's read and the case's start. It goes through [`Episode::fail`], so a signal
    /// that stands returns the interruption in its place.
    ///
    /// The lane and the case read the file again behind this read, so the launch hands the case
    /// the contract's volume as `KESTRIKE_FIS_EXPECTED_VOLUME`, its sixth variable. A fault case
    /// takes no device step unless the mappings it holds under the binder's owner lock record that
    /// volume on a row whose serial is the volume ID (`under_fault` and `locked_as_read` in
    /// `crates/kestrike/src/storage/device/spdk/hardware_tests.rs`), and the binder refuses a bind
    /// and a release while that lock is held. The lane forwards the variable because the three
    /// fault cases of the hardware manifest declare it as an input.
    fn launch<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        files: &impl Files,
        record: &mut Record<'_>,
    ) -> Result<Option<Value>, Stopped> {
        let invocation = self.invocation;
        let profile = self.profile;
        let (lane_profile, lane_role) = (self.lane_profile.clone(), self.lane_role.clone());
        let patience = bound(phase_bound(profile, self.operator, invocation.aws_seconds))?;
        let mut environment = vec![
            variable(
                "KESTRIKE_FIS_TIMEOUT_US",
                os(&str_of(field(profile, "timeout_io_us")?))?,
            ),
            variable("KESTRIKE_FIS_STARTED", self.marks.started().into()),
            variable("KESTRIKE_FIS_ENDED", self.marks.ended().into()),
            variable("KESTRIKE_FIS_ABANDONED", self.marks.abandoned().into()),
            variable("KESTRIKE_FIS_DEADLINE_SECONDS", ceiling(patience)?),
        ];
        for mark in [
            self.marks.started(),
            self.marks.ended(),
            self.marks.abandoned(),
        ] {
            if is_symlink(files, mark)? {
                return Err(linked("the mark ", mark));
            }
            remove_mark(mark)?;
        }
        let argv = case_words(&invocation, &lane_profile, profile)?;
        let mappings =
            environ::get(invocation.environ, "KESTRIKE_MAPPINGS").map(OsString::as_os_str);
        let mut identity = Object::new();
        identity.insert("profile", Value::String(lane_profile));
        identity.insert("role", Value::String(lane_role));
        identity.insert("episode", Value::String(Text::from_os(invocation.episode)));
        let revision = git_revision_until(invocation.top, invocation.environ, || record.read())
            .map_err(Failure::Interrupted)?
            .map_err(revision_failure)?;
        identity.insert("revision", Value::String(Text::from(revision)));
        let facts = match mapped_facts(mappings) {
            Ok(facts) => facts,
            Err(rejected) => {
                self.fail(record, Verdict::Invalid, rejected.sentence().clone(), None)?;
                return Ok(None);
            }
        };
        let volume = match facts.get("volume") {
            Some(Value::String(volume)) => Some(volume),
            _ => None,
        };
        if let Some(reason) = unexpected_targets(self.operator.volumes(), volume) {
            self.fail(record, Verdict::Invalid, reason, None)?;
            return Ok(None);
        }
        // The first target check refused a contract with no volume, and the comparison above held
        // each volume of the contract equal to the mapped one, so the first stands for them all.
        let handed = self
            .operator
            .volumes()
            .first()
            .expect("the first target check refuses a contract with no volume");
        environment.push(variable("KESTRIKE_FIS_EXPECTED_VOLUME", os(handed)?));
        identity.insert("mappings", Value::Object(facts));
        self.launch_identity = Some(Value::Object(identity));
        let frontier = self.frontier(seam, record)?;
        let log = self.open_case_log(files)?;
        let launch = Launch {
            words: &argv,
            base: invocation.environ,
            environment: &environment,
            log: &log,
            reservation: invocation.reservation,
        };
        let started = start(seam, record, &launch);
        behind_close(&mut self.case, started, || seam.close_log(log))?;
        let reading = now(seam.clocks())?;
        let run = bound(run_bound(profile, self.operator, invocation.aws_seconds))?;
        self.deadlines.set_run(Some(reading + run));
        Ok(Some(frontier))
    }

    /// Records the case log's path, `fis-<episode>.case.log` under the resolved artifacts directory,
    /// makes that directory and opens the log for writing, truncated, made with mode 0644 when
    /// absent and refused where a link stands at its name. The open holds the rule of the crate's
    /// opener for an open that writes: with `O_NONBLOCK` a FIFO with no reader at the name fails
    /// it at once with `ENXIO`, where a plain open waits for a reader, with `O_NOCTTY` a terminal
    /// there does not become the controlling terminal, and the opened descriptor decides what
    /// stands at the name. `O_NONBLOCK` stays set on the description that the lane inherits as its
    /// two streams; the descriptor names a regular file then, which reads and writes the same with
    /// the flag.
    ///
    /// # Errors
    ///
    /// The system error of the open, and `[Errno 22] not a regular file` with the path for a
    /// descriptor that names no regular file, as a FIFO with a reader does.
    fn open_case_log(&mut self, files: &impl Files) -> Result<File, Stopped> {
        let resolved = paths::resolve(Path::new(self.invocation.artifacts))
            .map_err(|error| SystemError::of(&error, &[]))?;
        let path = episode_file(
            resolved.as_os_str().as_bytes(),
            self.invocation.episode,
            ".case.log",
        );
        self.case_log = Some(path.clone());
        make_directory(files, &resolved)?;
        let log = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o644)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(&path)
            .map_err(|error| SystemError::of(&error, &[&path]))?;
        let status = log
            .metadata()
            .map_err(|error| SystemError::of(&error, &[&path]))?;
        if !status.is_file() {
            let words = "not a regular file";
            return Err(SystemError::worded(Some(libc::EINVAL), words, &[&path]).into());
        }
        Ok(log)
    }

    /// The target check with no deadline, then whether the section records no failure. With no
    /// deadline no check is cut: a describe with no reply, one the run's deadline left no time for
    /// among them, is recorded as `INCONCLUSIVE`, and the run ends there.
    fn checked<S: Seam>(&mut self, seam: &mut S, record: &mut Record<'_>) -> Result<bool, Failure> {
        self.validate(seam, record, None)?;
        Ok(!self.failed())
    }

    /// One reading plus the contract's effect timeout, cut at the run's deadline.
    pub(super) fn effect_window<S: Seam>(&self, seam: &mut S) -> Result<f64, Failure> {
        let effect = whole_float(self.operator.effect_timeout_seconds()).map_err(|_| {
            Failure::Refused(Text::from("the effect timeout passes the largest float"))
        })?;
        self.deadlines.window(seam.clocks(), effect)
    }

    /// The highest `ordinal` of the observer log's events, or 0 for a log with no event. Each
    /// ordinal behind the first is compared with the highest so far by [`past`], which orders two
    /// strings and two numbers, a boolean as 0 or 1, and refuses every other pair; a log's one
    /// ordinal is its highest whatever its kind.
    fn frontier<S: Seam>(&self, seam: &mut S, record: &mut Record<'_>) -> Result<Value, Failure> {
        let observer = &self.observer;
        let refused = |error: EventError| observer_failure(ObserverError::Event(error), observer);
        let events = observer
            .events(seam.clocks(), record)
            .map_err(|error| observer_failure(error, observer))?;
        let mut highest: Option<Value> = None;
        for event in events {
            let Value::Object(event) = event else {
                return Err(refused(EventError::NotObject(event)));
            };
            let Some(ordinal) = event.get("ordinal") else {
                return Err(refused(EventError::Missing("ordinal")));
            };
            let higher = match &highest {
                None => true,
                Some(highest) => {
                    past(ordinal, highest).map_err(|error| observer_failure(error, observer))?
                }
            };
            if higher {
                highest = Some(ordinal.clone());
            }
        }
        Ok(highest.unwrap_or(Value::Integer(Integer::from(0u64))))
    }

    /// The readiness wait: whether the case readied with every check of the wait eligible.
    fn ready<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        deadline: f64,
        frontier: &Value,
    ) -> Result<bool, Failure> {
        let role = self.lane_role.clone();
        let multi = self.multi_attach;
        let mut unverified = false;
        loop {
            let found = self
                .observer
                .ready(seam.clocks(), record, &role, frontier)
                .map_err(|error| observer_failure(error, &self.observer))?;
            if found.is_some() {
                break;
            }
            if self.case_exited()? || now(seam.clocks())? > deadline {
                self.fail(
                    record,
                    Verdict::Inconclusive,
                    Text::from("the case ended or stalled before its readiness"),
                    None,
                )?;
                return Ok(false);
            }
            if multi && !unverified {
                unverified = !self.validate(seam, record, Some(deadline))?;
            }
            self.deadlines
                .nap(seam.clocks(), record, &[Some(deadline)])?;
        }
        if unverified {
            self.fail(
                record,
                Verdict::Inconclusive,
                Text::from("the volumes were not described before the readiness deadline"),
                None,
            )?;
            return Ok(false);
        }
        Ok(true)
    }

    /// The target check with `deadline`: whether the targets are eligible. A refusal is recorded in
    /// the section; a check the deadline cut records nothing.
    fn validate<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        deadline: Option<f64>,
    ) -> Result<bool, Failure> {
        let targets = Targets::new(self.operator, self.profiles, self.profile);
        let mappings =
            environ::get(self.invocation.environ, "KESTRIKE_MAPPINGS").map(OsString::as_os_str);
        let checked = check_targets(
            seam,
            &self.deadlines,
            record,
            &targets,
            mappings,
            deadline,
            &mut self.least,
        )?;
        Ok(match checked {
            Target::Eligible => true,
            Target::Refused(verdict, reason) => {
                self.fail(record, verdict, reason, None)?;
                false
            }
            Target::Cut => false,
        })
    }

    /// Behind a request no reply acknowledged: false where the window of `deadline` has passed, else
    /// one poll's sleep cut at the deadline, then true.
    fn napped<S: Seam>(
        &self,
        seam: &mut S,
        record: &mut Record<'_>,
        deadline: f64,
    ) -> Result<bool, Failure> {
        if now(seam.clocks())? > deadline {
            return Ok(false);
        }
        self.deadlines
            .nap(seam.clocks(), record, &[Some(deadline)])?;
        Ok(true)
    }

    /// Reads the signal record, then records a failure in the section as [`Section::fail`] does. A
    /// signal that stands under a record that is armed and not held returns with nothing recorded, as
    /// [`Record::read`] raises it, so a failure the interrupted step was about
    /// to record never stands beside the interruption, which the caller records once.
    ///
    /// [`Section::fail`]: super::section::Section::fail
    pub(super) fn fail(
        &mut self,
        record: &mut Record<'_>,
        verdict: Verdict,
        reason: Text,
        status: Option<Status>,
    ) -> Result<(), Failure> {
        record.read()?;
        self.section.fail(verdict, reason, status);
        Ok(())
    }

    /// Whether the section's `first_failure` is truthy.
    pub(super) fn failed(&self) -> bool {
        self.section.get("first_failure").is_some_and(truthy)
    }

    /// Whether a case was started and has ended.
    pub(super) fn case_exited(&mut self) -> Result<bool, Failure> {
        match self.case.as_mut() {
            None => Ok(false),
            Some(case) => Ok(case
                .ended()
                .map_err(|error| Failure::System(SystemError::of(&error, &[])))?
                .is_some()),
        }
    }

    pub(super) fn insert(&mut self, key: &str, value: Value) {
        self.section
            .insert(key, value)
            .expect("the run's keys are none the rules own");
    }

    /// Creates the experiment template under the client token `tag`: `fis create-experiment-template
    /// --cli-input-json <document> --client-token <tag>`, the document as [`json::line`] writes the
    /// template, sent in one effect window until a reply acknowledges a template, whose ID it returns;
    /// none once the window has passed. Each request goes through [`ask`], so words that no OS
    /// argument can carry read the record and are no reply. FIS answers a repeated token with the
    /// template it created.
    ///
    /// # Errors
    ///
    /// [`Failure::Unreadable`] for a profile the template cannot be built from; a clock's read, and
    /// a call's, a record read's or a sleep's signal.
    fn create<S: Seam>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        tag: &Text,
    ) -> Result<Option<Text>, Failure> {
        let episode = Text::from_os(self.invocation.episode);
        let template = Template::new(self.operator, self.profile, self.name, &episode);
        let document = Text::from(json::line(&template.document(tag, &self.least)?));
        let words = words(
            &[
                &Text::from("fis"),
                &Text::from("create-experiment-template"),
                &Text::from("--cli-input-json"),
                &document,
                &Text::from("--client-token"),
                tag,
            ],
            self.operator,
        );
        let deadline = self.effect_window(seam)?;
        loop {
            let created = ask(
                seam,
                &self.deadlines,
                record,
                words.as_deref(),
                Some(deadline),
            )?;
            if let Some(id) = created
                .as_ref()
                .and_then(|reply| acknowledged(reply, "experimentTemplate"))
            {
                return Ok(Some(id.clone()));
            }
            if !self.napped(seam, record, deadline)? {
                return Ok(None);
            }
        }
    }

    /// Starts the experiment of `template` under the section's `start_token`, the token the armed
    /// marker names: `fis start-experiment
    /// --experiment-template-id <template> --client-token <token> --tags request=<token>`, sent in
    /// one effect window until a reply acknowledges an experiment, whose ID it returns. It returns
    /// none where the case has exited before a request, clearing the start's reading before the
    /// first, which a look that fails there clears too; and, before a resend, where the window has passed, or where the target check with the
    /// window's deadline leaves a failure standing, the case exited or the window passed. Each
    /// request goes through [`ask`], so words that no OS argument can carry read the record and are
    /// no reply. FIS answers a repeated token with the experiment it started.
    ///
    /// # Errors
    ///
    /// [`Failure::Unreadable`] for a section with no `start_token`, before any request; a clock's
    /// read, a look at the case's end, the target check's errors, and a call's, a record read's or a
    /// sleep's signal.
    fn start_experiment<S: Seam<Case = C>>(
        &mut self,
        seam: &mut S,
        record: &mut Record<'_>,
        template: &Text,
    ) -> Result<Option<Text>, Failure> {
        let token = match self.section.get("start_token") {
            Some(Value::String(token)) => token.clone(),
            _ => {
                return Err(Failure::Unreadable(Text::from(
                    "the section records no start token for the start to carry",
                )));
            }
        };
        let tags = text!("request=", token);
        let words = words(
            &[
                &Text::from("fis"),
                &Text::from("start-experiment"),
                &Text::from("--experiment-template-id"),
                template,
                &Text::from("--client-token"),
                &token,
                &Text::from("--tags"),
                &tags,
            ],
            self.operator,
        );
        let deadline = self.effect_window(seam)?;
        let mut first = true;
        loop {
            let exited = self.case_exited();
            if first && !matches!(exited, Ok(false)) {
                self.requested_ns = None;
            }
            if exited? {
                return Ok(None);
            }
            if !first {
                if now(seam.clocks())? > deadline {
                    return Ok(None);
                }
                self.validate(seam, record, Some(deadline))?;
                if self.failed() || self.case_exited()? || now(seam.clocks())? > deadline {
                    return Ok(None);
                }
            }
            first = false;
            let started = ask(
                seam,
                &self.deadlines,
                record,
                words.as_deref(),
                Some(deadline),
            )?;
            if let Some(id) = started
                .as_ref()
                .and_then(|reply| acknowledged(reply, "experiment"))
            {
                return Ok(Some(id.clone()));
            }
            if !self.napped(seam, record, deadline)? {
                return Ok(None);
            }
        }
    }
}

/// Stores a started case in `held`, then runs `close` once, whatever the start gave. An interrupted
/// start returns the interruption, whatever the close gave. A successful start returns the close's
/// result, with its case stored before the close runs, so a close that unwinds leaves the case
/// held. A failed start returns the close's error if the close failed, and its own error otherwise.
/// `held` changes only if the start succeeds.
fn behind_close<C>(
    held: &mut Option<C>,
    started: Result<C, Failure>,
    close: impl FnOnce() -> io::Result<()>,
) -> Result<(), Failure> {
    let failed = match started {
        Ok(case) => {
            *held = Some(case);
            None
        }
        Err(failed) => Some(failed),
    };
    let closed = close().map_err(|error| Failure::System(SystemError::of(&error, &[])));
    match failed {
        Some(interrupted @ Failure::Interrupted(_)) => Err(interrupted),
        Some(failed) => closed.and(Err(failed)),
        None => closed,
    }
}

/// Removes the mark at `mark` by its name. A mark that stands nowhere passes.
///
/// # Errors
///
/// Any other error of the removal, as a [`SystemError`] that names `mark`.
pub(super) fn remove_mark(mark: &Path) -> Result<(), SystemError> {
    match fs::remove_file(mark) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(SystemError::of(&error, &[mark]))
        }
        _ => Ok(()),
    }
}

/// A bound of the run: a profile member the bound cannot read is a step's failure, and a whole
/// number past the largest float stays the bound's error.
fn bound(bound: Result<f64, Error>) -> Result<f64, Stopped> {
    bound.map_err(|error| match error {
        Error::Rejected(rejected) => {
            Stopped::Failed(Failure::Unreadable(rejected.sentence().clone()))
        }
        other => Stopped::Bound(other),
    })
}

/// The 32 lowercase hexadecimal digits of a version 4 UUID from 16 bytes of `/dev/urandom`.
fn uuid4() -> Result<String, Failure> {
    let path = Path::new(RANDOM);
    let mut bytes = [0u8; 16];
    let mut source = File::open(path).map_err(|error| SystemError::of(&error, &[path]))?;
    let read = source.read_exact(&mut bytes);
    close(source).map_err(|error| SystemError::of(&error, &[]))?;
    read.map_err(|error| SystemError::of(&error, &[path]))?;
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    Ok(hex(&bytes))
}

/// The case's words: `--lane` split, `run`, then the lane's profile and role, the episode, the three
/// directories as given and the hardware manifest, each behind its flag.
fn case_words(
    invocation: &Invocation<'_>,
    lane_profile: &Text,
    profile: &Value,
) -> Result<Vec<OsString>, Failure> {
    let mut argv = lane_words(invocation.lane)?;
    argv.push("run".into());
    for (flag, value) in [
        ("--profile", os(lane_profile)?.as_os_str()),
        ("--role", os(&lane(profile, "role")?)?.as_os_str()),
        ("--episode", invocation.episode),
        ("--observer", invocation.observer),
        ("--artifacts", invocation.artifacts),
        ("--custody", invocation.custody),
        ("--manifest", invocation.hardware_manifest.as_os_str()),
    ] {
        argv.push(flag.into());
        argv.push(value.to_os_string());
    }
    Ok(argv)
}

/// `--lane` split by the shell's rules, each word as an argument.
fn lane_words(lane: &Text) -> Result<Vec<OsString>, Failure> {
    let split = shell::split(lane).map_err(|error| {
        Failure::Refused(Text::from(match error {
            shell::Error::UnclosedQuotation => "No closing quotation",
            shell::Error::TrailingBackslash => "No escaped character",
        }))
    })?;
    split.iter().map(os).collect()
}

fn os(text: &Text) -> Result<OsString, Failure> {
    text.to_os().ok_or_else(|| {
        Failure::Unreadable(text!(
            "the word ",
            text.repr(),
            " holds a surrogate no argument can carry"
        ))
    })
}

fn variable(name: &str, value: OsString) -> (OsString, OsString) {
    (OsString::from(name), value)
}

/// `ceiling` rounds `seconds` up to a whole number and writes its decimal digits.
///
/// # Errors
///
/// [`Stopped::Bound`] with [`Error::Overflow`] for either infinity, and [`Failure::Value`] for
/// `nan`.
fn ceiling(seconds: f64) -> Result<OsString, Stopped> {
    if seconds.is_infinite() {
        return Err(Stopped::Bound(Error::Overflow));
    }
    if seconds.is_nan() {
        return Err(Stopped::Failed(Failure::Value(Text::from(
            "cannot convert float NaN to integer",
        ))));
    }
    // Adding zero turns the `-0.0` a bound in (-1, 0] rounds up to into `0.0`, which prints `0`.
    Ok(OsString::from(format!("{:.0}", seconds.ceil() + 0.0)))
}

/// The revision's error as a step's failure: a `git` that cannot start is its system error, an exit
/// other than 0 a refusal, and output that is no UTF-8 unreadable.
fn revision_failure(error: RevisionError) -> Failure {
    match error {
        RevisionError::Start(error) => Failure::System(SystemError::of(&error, &[])),
        RevisionError::Exited { .. } => Failure::Refused(Text::from(error.to_string())),
        RevisionError::Undecodable => Failure::Unreadable(Text::from(error.to_string())),
    }
}

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;
