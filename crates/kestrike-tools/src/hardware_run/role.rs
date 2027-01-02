//! [`Execution`] carries a prepared role from its registry check through its build and its cases to
//! its end: the `end` event, `receipt.json` in the run directory, the verdict line and one line for
//! each row the lane holds, a group's or, under group 0, a host's. The verdict line and each
//! custody line go out through [`answer`], so each is one line whatever its names, its failure's
//! text and its custody text hold.
//!
//! A run of a role that reaches its first case has one word of its own. The execution draws it
//! where it makes the role's lane, ahead of that case, writes it into the run directory as the
//! file `invocation`, and gives it to the role's observer and to the lane's, so each event the
//! run appends from then on holds it as `invocation`. A role that ends ahead of the making of
//! its lane writes no word, and the `end` event of a role that ends ahead of its first case
//! holds none; a write or a close of the word's file that fails ends the role there and
//! leaves what it made at the name. The word is drawn there and not at the open
//! of the run directory: such a role records no case, so the judge has no release of it to hold
//! to a word, and the tree it writes stays the one that two recorded rows of the lane's
//! commands hold whole (`tests/hardware_lane_command_recorded.json`): a `run` of an admitted
//! role on an unsupported platform row, and a `sweep` of one provisioned role on such a row,
//! each of which opens a run directory and ends ahead of any case. The
//! judge's reads of a run's files (`hardware_lane/judge/run_files.rs`) take the word from that
//! file and hold the events of a release, and of a recorded kill, to it, so the member's name
//! and the file's are the
//! judge's as well.
//!
//! The role's first failure stands in the execution until the lane of its cases exists, and in the
//! lane from then on. A case starts only while no failure stands.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::entry::{Prepared, RoleHost, cases, object};
use super::lane::{Host, Lane, Role, recorded};
use super::options::Options;
use crate::cpuinfo::cpu_model;
use crate::fixtures::close;
use crate::hardware_host::{System, host_facts};
use crate::hardware_lane as hl;
use crate::host_stop::{Delivered, Disk, Files, Links, Record, within};
use crate::json::{self, Integer, Object, Value};
use crate::kani::run::{Clock as _, HostClock};
use crate::process::Interrupt;
use crate::python::{repr, say};
use crate::test_run::{self, Stop, build};
use crate::text::{Text, text};

pub(super) const CREDITED: u8 = 0;
pub(super) const UNCREDITED: u8 = 1;
pub(super) const REJECTED: u8 = 2;

/// Recorded environment variables that affect build output; the roles of a profile share them.
const BUILD_ENVIRONMENT: [&str; 9] = [
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "CARGO_BUILD_TARGET",
    "CARGO_PROFILE_DEV_OPT_LEVEL",
    "CARGO_PROFILE_DEV_DEBUG",
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "SPDK_PKG_CONFIG_PATH",
];

/// One role between its preparation and its end. `rows` maps each hardware-privileged registry row's
/// `id` to the row the registry check returned. `directory` is the descriptor of the run directory
/// that the execution holds from the first call of [`Execution::run_directory`] whose open
/// succeeds.
pub(super) struct Execution<'a> {
    pub(super) args: &'a Options,
    pub(super) host: &'a RoleHost<'a>,
    pub(super) prepared: Prepared<'a>,
    pub(super) interrupt: &'a Interrupt,
    pub(super) lane: Option<Lane<'a, System>>,
    pub(super) rows: Object,
    first: Option<Text>,
    directory: Option<File>,
}

/// `Halt` carries exit code 2 or 5 when a step ends the role before its verdict.
pub(super) struct Halt(pub(super) u8);

impl<'a> Execution<'a> {
    pub(super) fn new(
        args: &'a Options,
        host: &'a RoleHost<'a>,
        prepared: Prepared<'a>,
        interrupt: &'a Interrupt,
    ) -> Self {
        Self {
            args,
            host,
            prepared,
            interrupt,
            lane: None,
            rows: Object::new(),
            first: None,
            directory: None,
        }
    }

    pub(super) fn section(&mut self) -> &mut Object {
        match self.prepared.receipt.get_mut("hardware") {
            Some(Value::Object(section)) => section,
            _ => unreachable!("the receipt holds its hardware section"),
        }
    }

    /// `fail` keeps only the role's first failure reason.
    pub(super) fn fail(&mut self, reason: Text) {
        match &mut self.lane {
            Some(lane) => lane.fail(reason),
            None => {
                self.first.get_or_insert(reason);
            }
        }
    }

    pub(super) fn first_failure(&self) -> Option<&Text> {
        self.first
            .as_ref()
            .or_else(|| self.lane.as_ref().and_then(Lane::first_failure))
    }

    pub(super) fn terminated(&self) -> Option<i32> {
        self.interrupt.recorded()
    }

    fn held(&self) -> &[(u32, Text)] {
        self.lane.as_ref().map_or(&[], |lane| lane.held())
    }

    /// `halted` records the stop's reason through [`Execution::fail`] and returns `Halt(5)` for a
    /// refusal with code [`test_run::INTERRUPTED`], else `Halt(2)`.
    pub(super) fn halted(&mut self, stop: Stop) -> Halt {
        match stop {
            Stop::Refused { code, reason } => {
                self.fail(reason);
                Halt(if code == test_run::INTERRUPTED {
                    hl::INTERRUPTED
                } else {
                    REJECTED
                })
            }
            Stop::Fault(reason) => {
                self.fail(reason);
                Halt(REJECTED)
            }
        }
    }

    pub(super) fn faulted(&mut self, reason: Text) -> Halt {
        self.fail(reason);
        Halt(REJECTED)
    }

    pub(super) fn profile(&self) -> &Object {
        let profiles = object(
            self.prepared
                .manifest
                .get("profiles")
                .expect("checked profiles"),
        );
        object(
            profiles
                .get_text(&self.args.profile)
                .expect("checked profile"),
        )
    }

    pub(super) fn role(&self) -> &Object {
        let roles = object(self.profile().get("roles").expect("checked roles"));
        object(roles.get_text(&self.args.role).expect("checked role"))
    }

    fn platform_row(&self) -> (&Text, &Object) {
        let platform = self.args.platform.as_ref().expect("checked platform");
        let platforms = object(
            self.prepared
                .manifest
                .get("platforms")
                .expect("checked platforms"),
        );
        (
            platform,
            object(platforms.get_text(platform).expect("checked platform row")),
        )
    }

    fn recorded(&self, name: &str) -> Value {
        self.prepared
            .run
            .record()
            .get(name)
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// `execute` opens the test run's directory, records the host and the tree in the receipt, refuses a
    /// platform defect, a modified tree and an untracked file outside the artifacts with code 1, builds the
    /// test executable and runs the role's cases in order until one fails. It returns 0 where no failure
    /// and no signal stands at the end, else 1.
    ///
    /// # Errors
    ///
    /// A test run's stop or a fault of a step becomes the first failure with its [`Halt`] code, and a
    /// host fact that is not [`FactsError::handled`](crate::hardware_host::FactsError::handled) ends the
    /// role with [`Ending::Fatal`].
    pub(super) fn execute(&mut self) -> Result<u8, Ending> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let fallback = Text::from(format!("local-{now}-{}", std::process::id()));
        let kernel = self.host.kernel;
        let cpu = match cpu_model(
            None,
            self.host.proc_root,
            kernel.machine(),
            kernel.processor(),
        ) {
            Ok(cpu) => cpu,
            Err(error) => {
                return Err(self
                    .faulted(text!("the CPU model is no UTF-8: ", error.to_string()))
                    .into());
            }
        };
        let host = test_run::Host {
            kernel: kernel.release().clone(),
            architecture: kernel.machine().clone(),
            processors: crate::cpuinfo::online().map(std::num::NonZeroUsize::get),
            cpu,
        };
        if let Err(stop) = self.prepared.run.open(&fallback, host) {
            return Err(self.halted(stop).into());
        }
        if let Err(error) = self.run_directory() {
            let reason = text!("the run directory cannot be held: ", error.to_string());
            return Err(self.faulted(reason).into());
        }
        let record = self.prepared.run.record_mut();
        if let Some(Value::Object(environment)) = record.get_mut("environment") {
            let mut kept = Object::new();
            for (name, value) in environment.iter() {
                if !name.as_bytes().starts_with(b"KESTRIKE_") {
                    kept.insert(name.clone(), value.clone());
                }
            }
            *environment = kept;
        }
        if let Err(stop) = self.prepared.run.save() {
            return Err(self.halted(stop).into());
        }
        let (name, row) = self.platform_row();
        let (name, row) = (name.clone(), row.clone());
        let mut built = Object::new();
        if let Value::Object(environment) = self.recorded("environment") {
            for (variable, value) in environment.iter() {
                if BUILD_ENVIRONMENT.iter().any(|named| *variable == *named) {
                    built.insert(variable.clone(), value.clone());
                }
            }
        }
        let facts = match host_facts(
            self.host.proc_root,
            self.host.sys_root,
            kernel,
            &Value::Object(row.clone()),
        ) {
            Ok(facts) => facts,
            Err(error) if error.handled() => {
                return Err(self.faulted(Text::from(error.to_string())).into());
            }
            Err(error) => return Err(Ending::Fatal(error.to_string())),
        };
        let revision = self.recorded("revision");
        let dirty = self.recorded("dirty");
        let section = self.section();
        section.insert("revision", revision);
        section.insert("build_environment", Value::Object(built));
        section.insert("host", Value::Object(facts.clone()));
        section.insert("dirty", dirty.clone());
        let mut platform = Object::new();
        platform.insert("row", Value::String(name.clone()));
        for (key, value) in row.iter() {
            platform.insert(key.clone(), value.clone());
        }
        section.insert("platform", Value::Object(platform));
        let profile = self.profile().clone();
        match hl::platform_defect(&name, &row, &profile, &facts) {
            Ok(None) => {}
            Ok(Some(defect)) => {
                self.fail(defect);
                return Ok(UNCREDITED);
            }
            Err(fault) => return Err(self.faulted(fault).into()),
        }
        if let Err(stop) = self.prepared.run.resolve() {
            return Err(self.halted(stop).into());
        }
        let (toolchain, dependencies) = (self.recorded("toolchain"), self.recorded("dependencies"));
        let section = self.section();
        section.insert("toolchain", toolchain);
        section.insert("dependencies", dependencies);
        if crate::python::truthy(&dirty) {
            self.fail(Text::from("the role ran from a modified tree"));
            return Ok(UNCREDITED);
        }
        let artifacts = match std::env::current_dir() {
            Ok(here) => relative(&self.prepared.run_artifacts, &here),
            Err(error) => {
                return Err(self
                    .faulted(text!(
                        "the working directory cannot be read: ",
                        error.to_string()
                    ))
                    .into());
            }
        };
        let untracked = self.recorded("untracked");
        let artifacts = Value::String(Text::from_os(artifacts.as_os_str()));
        let section = self.section();
        section.insert("untracked", untracked.clone());
        section.insert("artifacts", artifacts.clone());
        match hl::stray_untracked(&untracked, &artifacts) {
            Ok(stray) if stray.is_empty() => {}
            Ok(stray) => {
                self.fail(text!(
                    "the tree holds untracked files ",
                    repr(&Value::Array(stray)),
                    " outside the artifacts"
                ));
                return Ok(UNCREDITED);
            }
            Err(fault) => return Err(self.faulted(fault).into()),
        }
        let executable = match build(&mut self.prepared.run) {
            Ok(executable) => executable,
            Err(stop) => return Err(self.halted(stop).into()),
        };
        let mut recorded = self.recorded("executable");
        let spelled = self.prepared.run.executable().cloned();
        if let (Value::Object(named), Some(spelled)) = (&mut recorded, spelled) {
            named.insert("path", Value::String(spelled));
        }
        self.section().insert("executable", recorded);
        self.cases(&executable)?;
        let credited = self.first_failure().is_none() && self.terminated().is_none();
        self.section().insert("credited", Value::Bool(credited));
        Ok(if credited { CREDITED } else { UNCREDITED })
    }

    /// `cases` runs each case of the role in order and saves the receipt behind each. It stops ahead of
    /// a case once a signal stands and behind the first case that fails the role. Ahead of the
    /// first case it makes the role's lane and gives the run its word, by [`Execution::new_lane`].
    fn cases(&mut self, executable: &Path) -> Result<(), Ending> {
        let declared: Vec<Value> = cases(self.role()).to_vec();
        for case in &declared {
            let id = match object(case).get("id") {
                Some(Value::String(id)) => id.clone(),
                _ => unreachable!("checked case id"),
            };
            if let Some(signal) = self.terminated() {
                self.fail(text!("interrupted by signal ", signal, " before ", &id));
                break;
            }
            if self.lane.is_none() {
                self.lane = Some(self.new_lane().map_err(|halt| Ending::Halt(halt.0))?);
            }
            self.run_case(executable, object(case))?;
            if let Err(error) = self.save() {
                let reason = text!("receipt.json could not be written: ", error.to_string());
                return Err(self.faulted(reason).into());
            }
            if self.first_failure().is_some() {
                if !self.held().is_empty() {
                    self.fail(text!(
                        "custody held after ",
                        &id,
                        "; the role runs no further case"
                    ));
                }
                break;
            }
        }
        Ok(())
    }

    /// `new_lane` makes the lane of the role's cases, ahead of the first of them, and gives the
    /// run its word, by [`Execution::invoke`]: the lane's observer holds the same word as the
    /// role's, so every event of the run from its first case on holds it. A lane that cannot be
    /// made, and a word that cannot be drawn or written, each halt the role with the code 2 and no
    /// case run.
    fn new_lane(&mut self) -> Result<Lane<'a, System>, Halt> {
        let role = Role::new(
            &self.args.episode,
            self.args.profile.clone(),
            self.args.role.clone(),
            self.role(),
        )
        .and_then(|role| {
            let host = Host {
                custody: &self.args.custody,
                boot: self.host.boot,
                observer: &self.args.observer,
            };
            Lane::new(&host, role, self.interrupt, System)
        });
        let mut lane = role.map_err(|error| self.faulted(Text::from(error.to_string())))?;
        let invocation = self.invoke().map_err(|error| {
            self.faulted(text!(
                "the word of the role's run cannot be drawn or written: ",
                error.to_string()
            ))
        })?;
        lane.observer = lane.observer.clone().invoked(invocation);
        Ok(lane)
    }

    /// The run directory as a save names it, and none where the run has no directory:
    /// `/proc/self/fd/<descriptor>/.` of the descriptor this execution holds of that directory,
    /// by [`within`]. The first call whose open succeeds holds the directory, with no link
    /// followed at its last name: a name under that path resolves in the
    /// directory that stood at the run's path at that open, whatever has been put at the
    /// path since, and under whatever name that directory stands then.
    fn run_directory(&mut self) -> io::Result<Option<PathBuf>> {
        let Some(dir) = self.prepared.run.dir() else {
            return Ok(None);
        };
        if self.directory.is_none() {
            self.directory = Some(Disk.open_directory(dir, Links::Refuse)?);
        }
        Ok(self.directory.as_ref().map(within))
    }

    /// `invoke` gives this run its word and returns it: the 32 hexadecimal digits of the
    /// crate's draw of a run's id, from the kernel's random source. It writes the word and a
    /// line feed into a new regular file `invocation` of the run directory this execution
    /// holds, by [`created`], and then gives the word to the role's observer, which writes it
    /// into each event it appends from then on, the role's `end` event among them. The file is
    /// written first, so no event holds a word that the directory lacks. The lane makes a run
    /// directory for one run alone, so an entry that stands at the file's name fails the write
    /// and is left as it is. The judge's reads of a run's files take the word from this file
    /// and hold each event of a release, and of a recorded kill where its run left a word,
    /// to it.
    ///
    /// # Errors
    ///
    /// `invoke` returns the error of the directory's open, of the draw and of [`created`], and
    /// an error of the kind `NotFound` for a run with no directory; the role's observer then
    /// holds no word.
    fn invoke(&mut self) -> io::Result<Text> {
        let run = self.run_directory()?;
        let run = run.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let invocation = HostClock.invocation()?;
        created(
            &run.join("invocation"),
            format!("{invocation}\n").as_bytes(),
        )?;
        let invocation = Text::from(invocation);
        let observer = self.prepared.observer.clone();
        self.prepared.observer = observer.invoked(invocation.clone());
        Ok(invocation)
    }

    /// `save` sets the hardware section's `first_failure` and, where the run has a directory,
    /// writes the receipt as `receipt.json` of the run directory this execution holds, by
    /// [`Execution::run_directory`]. It writes the text into a new regular file
    /// `receipt.json.new` there, which it creates behind the removal of an earlier one, and,
    /// where the write took the whole text, closes it with the close checked and renames it
    /// over `receipt.json`. It syncs nothing. No step
    /// opens what stands at `receipt.json`: a link there is replaced and the file it names is
    /// not written, a FIFO there is replaced and holds no save, and the save's own writes leave
    /// the receipt of an earlier save whole until the rename. That holds where the lane alone
    /// changes the entry `receipt.json.new` during a save: the rename moves whatever stands at
    /// that name then.
    ///
    /// # Errors
    ///
    /// `save` returns the error of the directory's open, and of the removal of an earlier
    /// `receipt.json.new` that stands and cannot be removed, each with no further step. It
    /// returns the error of the create, the write, the close or the rename, behind which it
    /// tries to remove what stands at `receipt.json.new` and passes over a removal that fails.
    pub(super) fn save(&mut self) -> io::Result<()> {
        let first = self
            .first_failure()
            .cloned()
            .map_or(Value::Null, Value::String);
        self.section().insert("first_failure", first);
        let Some(run) = self.run_directory()? else {
            return Ok(());
        };
        let mut written =
            json::indented_by_nonfinite(&Value::Object(self.prepared.receipt.clone()), 2);
        written.push('\n');
        let new = run.join("receipt.json.new");
        match fs::remove_file(&new) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
            _ => {}
        }
        let saved = created(&new, written.as_bytes());
        let saved = saved.and_then(|()| fs::rename(&new, run.join("receipt.json")));
        if saved.is_err() {
            let _ = fs::remove_file(&new);
        }
        saved
    }

    /// The `ordinal` of the exit event that the receipt's last case records under `end`, and
    /// none where the receipt records no case or its last case records no exit event.
    fn last_exit(&mut self) -> Option<Value> {
        let Value::Array(cases) = self.section().get("cases")? else {
            return None;
        };
        let Value::Object(exit) = object(cases.last()?).get("end")? else {
            return None;
        };
        exit.get("ordinal").cloned()
    }

    /// `finish` ends the role in three steps, whose order decides what a failure of each
    /// leaves; a fatal end returns ahead of the three, with the status 1 and no event. It
    /// decides the role's code at its one check of a recorded signal. It writes the
    /// receipt with `credited` as that code says, and a write that fails sets the code to 2. It
    /// then appends the role's `end` event with that code as `status` and, as `last_exit`, the
    /// `ordinal` of the exit event that the receipt's last case records, where it records one:
    /// the event names the run it ends. So no role for which `finish` decides another code
    /// than 0 leaves an `end` event of the status 0. A signal recorded behind the check changes
    /// neither the code nor the receipt; the save, the append, the custody and the output's
    /// write still decide how the role ends. An append whose unlock or close failed behind its
    /// whole line,
    /// [`ObserverError::Written`](crate::hardware_host::ObserverError::Written), leaves the
    /// role as that line says: [`recorded`] reads it as the event the role recorded. Where the
    /// append fails
    /// otherwise under the code 0, no whole line stands: the role's failure is that it could
    /// not record its end, its code is 2, and the receipt is written again as uncredited.
    /// Where that second write fails too, `finish` removes the receipt of the first write,
    /// which reads credited, from the run directory, and passes over a removal that fails.
    ///
    /// A receipt that the first write saved under the code 0 reads credited on disk until a
    /// second write succeeds or that removal does. So a credited
    /// receipt stands beside no `end` event where that second write and the removal both fail,
    /// where the lane
    /// is killed behind the first write and ahead of the event's line, or behind a failed
    /// append and ahead of the second write's end, and where the role runs with no
    /// observer log, whose append writes nothing and fails nothing. The judge's reads
    /// of a run's files refuse it, and a judgment that reads a receipt alone does not refuse
    /// it for the missing event.
    /// The custody status 4, and the status 1 of an output line that cannot be written, can
    /// follow a credited receipt and an `end` event of the status 0: the role's process then
    /// exits with another status than the code `finish` decided.
    pub(super) fn finish(
        mut self,
        ended: Result<u8, Ending>,
        out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> io::Result<u8> {
        let mut code = match ended {
            Ok(code) | Err(Ending::Halt(code)) => code,
            Err(Ending::Fatal(message)) => {
                err.write_all(format!("hardware-lane: {message}\n").as_bytes())?;
                return Ok(1);
            }
        };
        if let Some(signal) = self.terminated() {
            self.fail(text!("interrupted by signal ", signal));
            code = hl::INTERRUPTED;
        }
        self.section()
            .insert("credited", Value::Bool(code == CREDITED));
        let mut saved = self.save();
        if saved.is_err() {
            code = REJECTED;
        }
        let mut status = Object::new();
        status.insert("status", Value::Integer(Integer::from(u64::from(code))));
        if let Some(exit) = self.last_exit() {
            status.insert("last_exit", exit);
        }
        let delivered = Delivered::new();
        let appended =
            self.prepared
                .observer
                .append(&mut System, &mut Record::new(&delivered), "end", status);
        match recorded(appended) {
            Ok(_) => {}
            Err(error) if code == CREDITED => {
                self.fail(text!(
                    "the role could not record its end: ",
                    error.to_string()
                ));
                code = REJECTED;
                self.section().insert("credited", Value::Bool(false));
                saved = self.save();
                // The receipt that stands behind a failed second write is the first write's and
                // reads credited, so it is removed.
                if saved.is_err()
                    && let Ok(Some(run)) = self.run_directory()
                {
                    let _ = fs::remove_file(run.join("receipt.json"));
                }
            }
            Err(_) => {}
        }
        match saved {
            Err(error) => {
                let line = format!("rejected input: receipt.json could not be written ({error})\n");
                out.write_all(line.as_bytes())?;
                code = REJECTED;
            }
            Ok(()) => {
                let verdict = if code == CREDITED {
                    text!("credited on platform row ", self.platform_row().0)
                } else {
                    match self.first_failure() {
                        Some(failure) => text!("not credited: ", failure),
                        None => Text::from("not credited: None"),
                    }
                };
                let line = text!(&self.args.profile, "/", &self.args.role, ": ", verdict);
                answer(out, &line)?;
                if let Some(dir) = self.prepared.run.dir() {
                    let mut line = b"receipt: ".to_vec();
                    line.extend_from_slice(dir.join("receipt.json").as_os_str().as_bytes());
                    line.push(b'\n');
                    err.write_all(&line)?;
                }
            }
        }
        for (_, custody) in self.held() {
            answer(
                out,
                &text!(
                    "custody ",
                    custody,
                    "; contain it before releasing its memory"
                ),
            )?;
        }
        Ok(if self.held().is_empty() {
            code
        } else {
            hl::HELD
        })
    }
}

#[derive(Debug)]
pub(super) enum Ending {
    Halt(u8),
    Fatal(String),
}

impl From<Halt> for Ending {
    fn from(Halt(code): Halt) -> Self {
        Self::Halt(code)
    }
}

/// `created` writes `bytes` into a new regular file at `path`, which it creates exclusively, so
/// an entry that stands at the name is not opened, and closes the file with the close checked.
/// It syncs nothing.
///
/// # Errors
///
/// `created` returns the error of the create, the write or the close, and leaves what it made
/// at the name.
fn created(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let file = OpenOptions::new().write(true).create_new(true).open(path);
    file.and_then(|mut file| file.write_all(bytes).and_then(|()| close(file)))
}

/// `answer` writes `line` and a line feed through [`say`] and flushes `out`. `say` escapes each
/// code point of U+0000 to U+001F, U+007F to U+009F, U+2028 and U+2029 as Python's `repr` does
/// and writes each surrogate as `\udXXX`, the surrogate that stands for a byte that is no UTF-8
/// among them, so the answer is one line whatever a name, a path or a text in it holds.
pub(super) fn answer(mut out: &mut dyn Write, line: &Text) -> io::Result<()> {
    say(&mut out, line)?;
    out.flush()
}

/// `relative` reads the `Component::Normal` names of both paths and writes `..` for each name of
/// `start` behind their common prefix, then the names of `path` behind it; equal names give `.`.
pub(super) fn relative(path: &Path, start: &Path) -> PathBuf {
    let parts = |path: &Path| -> Vec<std::ffi::OsString> {
        path.components()
            .filter_map(|part| match part {
                Component::Normal(name) => Some(name.to_owned()),
                _ => None,
            })
            .collect()
    };
    let (to, from) = (parts(path), parts(start));
    let common = to.iter().zip(&from).take_while(|(a, b)| a == b).count();
    let mut relative = PathBuf::new();
    for _ in common..from.len() {
        relative.push("..");
    }
    for name in &to[common..] {
        relative.push(name);
    }
    if relative.as_os_str().is_empty() {
        relative.push(".");
    }
    relative
}

#[cfg(test)]
#[path = "role_tests.rs"]
mod tests;
