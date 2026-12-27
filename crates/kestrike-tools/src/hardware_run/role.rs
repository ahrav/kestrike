//! [`Execution`] carries a prepared role from its registry check through its build and its cases to
//! its end: the `end` event, `receipt.json` in the run directory, the verdict line and one line for
//! each group the lane holds. The verdict line and each custody line go out through [`answer`],
//! so each is one line whatever its names, its failure's text and its custody text hold.
//!
//! The role's first failure stands in the execution until the lane of its cases exists, and in the
//! lane from then on. A case starts only while no failure stands.

use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::entry::{Prepared, RoleHost, cases, object};
use super::lane::{Host, Lane, Role};
use super::options::Options;
use crate::cpuinfo::cpu_model;
use crate::hardware_host::{System, host_facts};
use crate::hardware_lane as hl;
use crate::host_stop::{Delivered, Record};
use crate::json::{self, Integer, Object, Value};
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
/// `id` to the row the registry check returned.
pub(super) struct Execution<'a> {
    pub(super) args: &'a Options,
    pub(super) host: &'a RoleHost<'a>,
    pub(super) prepared: Prepared<'a>,
    pub(super) interrupt: &'a Interrupt,
    pub(super) lane: Option<Lane<'a, System>>,
    pub(super) rows: Object,
    first: Option<Text>,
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
    /// a case once a signal stands and behind the first case that fails the role.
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
        role.map_err(|error| self.faulted(Text::from(error.to_string())))
    }

    /// `save` sets the hardware section's `first_failure` and, where the run has a directory, writes
    /// the receipt in place as `<run directory>/receipt.json`.
    pub(super) fn save(&mut self) -> io::Result<()> {
        let first = self
            .first_failure()
            .cloned()
            .map_or(Value::Null, Value::String);
        self.section().insert("first_failure", first);
        let Some(dir) = self.prepared.run.dir() else {
            return Ok(());
        };
        let mut written =
            json::indented_by_nonfinite(&Value::Object(self.prepared.receipt.clone()), 2);
        written.push('\n');
        std::fs::write(dir.join("receipt.json"), written)
    }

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
        let mut status = Object::new();
        status.insert("status", Value::Integer(Integer::from(u64::from(code))));
        let delivered = Delivered::new();
        let appended =
            self.prepared
                .observer
                .append(&mut System, &mut Record::new(&delivered), "end", status);
        if let Err(error) = appended {
            self.fail(text!(
                "the role could not record its end: ",
                error.to_string()
            ));
            if code == CREDITED {
                code = REJECTED;
            }
        }
        if let Some(signal) = self.terminated()
            && code == CREDITED
        {
            self.fail(text!("interrupted by signal ", signal));
            code = hl::INTERRUPTED;
        }
        self.section()
            .insert("credited", Value::Bool(code == CREDITED));
        match self.save() {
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

/// `answer` writes `line` and a line feed through [`say`] and flushes `out`. `say` escapes each
/// code point of U+0000 to U+001F, U+007F to U+009F, U+2028 and U+2029 as Python's `repr` does
/// and writes each surrogate as `\udXXX`, the surrogate that stands for a byte that is no UTF-8
/// among them, so the answer is one line whatever a name, a path or a text in it holds.
pub(super) fn answer(mut out: &mut dyn Write, line: &Text) -> io::Result<()> {
    say(&mut out, line)?;
    out.flush()
}

pub(super) fn write_line(out: &mut dyn Write, line: &Text) -> io::Result<()> {
    let mut bytes = match line.to_os() {
        Some(os) => std::os::unix::ffi::OsStringExt::into_vec(os),
        None => line.repr().into_bytes(),
    };
    bytes.push(b'\n');
    out.write_all(&bytes)?;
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
