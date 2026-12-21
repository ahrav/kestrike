//! The word `run`: its command line, the order of its start and the status of its end.
//!
//! Invariants this file keeps:
//!
//! - REFUSE-BEFORE-ACCESS: the command line, the configuration, the key file and every value with a
//!   constructor of its own (`Plan::of`) are judged ahead of the owner lock, of the store and of the first
//!   device or port, and a refusal of any of them ends the run with the status of a refused configuration.
//! - ORDER: behind them the start takes the stop guard, the state directory's owner lock, the mappings,
//!   the verified assignment with the binding its admission checks admit, the qualification and both lab
//!   gates, the storage, the file store's client, and only then the dataplane, whose owner stage takes its
//!   bound claim ahead of every acquisition and, behind a claim that held, attaches
//!   the volume's controller with the medium withheld.
//! - HELD-NOT-ENDED: a release of the dataplane that ends held keeps the process (`hold`): its custody
//!   stays where it stands and the run returns no status.

use std::ffi::OsString;
use std::fmt::Display;
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::sync::Arc;

use kestrike::bind::supervise::frames;
use kestrike::bind::{FreshRecords, Host, Metadata, OwnerLock};
use kestrike::failover::attachments::InstanceId;
use kestrike::failover::identity::Key;
use kestrike::failover::poll::Holder;
use kestrike::failover::reconcile::StandbyGate;
use kestrike::failover::records::VolumeId;
use kestrike::failover::report::Ended as Label;
use kestrike::host::config::Config;
use kestrike::host::keys::PrincipalKeys;
use kestrike::host::lab::{LabStop, lab_client};
use kestrike::host::link::Incarnation;
use kestrike::host::plan::{self, Plan};
use kestrike::host::{HostGate, Inputs, LabQualification};
use kestrike::native::bring_up;
use kestrike::storage::{CpuSet, EngineBudget, LinuxPlatform};

use super::exits::{End, LABELS, usage, word};
use super::hold::{Parked, hold};
use super::lines::{Lines, written};
use super::stage::Stage;
use super::tenure::{Outcome, Parts, incarnation};

/// The words behind `run`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    pub(crate) config: PathBuf,
    pub(crate) incarnation: Incarnation,
    pub(crate) ended: Option<Label>,
    /// The number of the descriptor the run writes its statuses to, where a supervisor gave it one.
    pub(crate) status: Option<RawFd>,
}

impl Words {
    /// The words of the form `--config FILE --incarnation N --ended LABEL`, with `--status-fd N` behind
    /// them or without it, and `None` for every other command line: an incarnation of zero or beyond its
    /// type, a label outside [`LABELS`], and a descriptor number that is no number of its type.
    pub(crate) fn read(words: &[OsString]) -> Option<Self> {
        let (words, status) = match words {
            [words @ .., flag, number] if flag == "--status-fd" => {
                (words, Some(number.to_str()?.parse().ok()?))
            }
            words => (words, None),
        };
        let [config, file, incarnation, number, ended, label] = words else {
            return None;
        };
        if config != "--config" || incarnation != "--incarnation" || ended != "--ended" {
            return None;
        }
        let number: u64 = number.to_str()?.parse().ok()?;
        let label = label.to_str()?;
        let (_, ended) = LABELS.iter().find(|(word, _)| *word == label)?;
        Some(Self {
            config: PathBuf::from(file),
            incarnation: Incarnation::new(number)?,
            ended: *ended,
            status,
        })
    }

    /// The command line of these words behind the binary's name, `run` first: the words [`read`](Self::read)
    /// reads back, with the label by its word of [`LABELS`]. The supervisor starts each incarnation with it.
    pub(crate) fn written(&self) -> Vec<OsString> {
        let (config, incarnation) = (self.config.as_os_str(), self.incarnation.get());
        let mut words: Vec<OsString> = vec![
            "run".into(),
            "--config".into(),
            config.to_owned(),
            "--incarnation".into(),
            incarnation.to_string().into(),
            "--ended".into(),
            word(self.ended).into(),
        ];
        if let Some(status) = self.status {
            words.extend(["--status-fd".into(), status.to_string().into()]);
        }
        words
    }
}

/// What one run reads and writes beside its files and devices: the host, its metadata, the stream that takes
/// the lines of a run that ends ahead of its handoffs, and the maker of the two handoffs.
pub(crate) struct Start<'a> {
    pub(crate) host: &'a Host,
    pub(crate) metadata: &'a dyn Metadata,
    pub(crate) err: &'a mut dyn Write,
    pub(crate) lines: &'a dyn Fn() -> io::Result<Lines>,
}

/// The process's own invocation, whose words behind its name are `words`: the status of `run`, or `None`
/// where the first word is another. The binary's entry has set the write signals ignored ahead of it.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let (word, words) = words.split_first()?;
    if word != "run" {
        return None;
    }
    let host = Host::system();
    let start = Start {
        host: &host,
        metadata: &crate::lab::Service,
        err: &mut io::stderr(),
        lines: &Lines::standard,
    };
    Some(start.run(words))
}

impl Start<'_> {
    /// Prints `line` for a run that ended ahead of its handoffs and returns the status of `end`. A stream that
    /// refuses the line changes no status.
    fn ended(&mut self, end: End, line: impl Display) -> u8 {
        let _ = writeln!(self.err, "kestrike-owner: run: {line}");
        end.status()
    }

    /// Runs the command line `words` to the run's status (REFUSE-BEFORE-ACCESS, ORDER).
    pub(crate) fn run(mut self, words: &[OsString]) -> u8 {
        let Some(words) = Words::read(words) else {
            let _ = writeln!(self.err, "{}", usage());
            return End::Refused.status();
        };
        // The status pipe's write end is the supervisor's word, as the command line is: a number that names
        // no such end refuses the run.
        let status = match words.status.map(frames::sink).transpose() {
            Ok(status) => status,
            Err(refused) => {
                let line = format!("the status descriptor is refused: {refused}");
                return self.ended(End::Refused, line);
            }
        };
        let config = match Config::load(&words.config) {
            Ok(config) => config,
            Err(refused) => {
                let line = format!("the configuration is refused: {refused:?}");
                return self.ended(End::Refused, line);
            }
        };
        let principals: Vec<u32> = (config.clients.iter())
            .map(|client| client.principal)
            .collect();
        let keys = match PrincipalKeys::load(&config.keys, &principals, &config.put) {
            Ok(keys) => keys,
            Err(refused) => {
                let line = format!("the key file is refused: {refused:?}");
                return self.ended(End::Refused, line);
            }
        };
        let cpus = match plan::recovery_cpus() {
            Ok(cpus) => cpus,
            Err(failed) => return self.ended(End::Failed, failed),
        };
        let plan = match Plan::of(&config, cpus) {
            Ok(plan) => plan,
            Err(refused) => {
                let line = format!("the configuration is refused: {refused}");
                return self.ended(End::Refused, line);
            }
        };
        let lines = match (self.lines)() {
            Ok(lines) => lines,
            Err(error) => return self.ended(End::Failed, format!("the output streams: {error}")),
        };
        let planned = Planned {
            words: &words,
            config: &config,
            keys: &keys,
            plan: &plan,
            cpus,
            status: status.as_ref(),
        };
        let (end, line) = started(self.host, self.metadata, &planned, &lines);
        lines.say(line);
        let (out, err) = (lines.out.tally(), lines.err.tally());
        if out.refused + out.failed + err.refused + err.failed > 0 {
            lines.say(format!(
                "a line was not written whole: standard output {out:?}, standard error {err:?}"
            ));
        }
        let tallies = lines.finish();
        match end {
            // A start that ended short opened nothing: its status is its own.
            End::Failed => end.status(),
            _ => written(end, tallies).status(),
        }
    }
}

/// What a start built ahead of its first lock, store, device or port.
#[derive(Clone, Copy)]
struct Planned<'p> {
    words: &'p Words,
    config: &'p Config,
    keys: &'p PrincipalKeys,
    plan: &'p Plan,
    cpus: CpuSet,
    /// The write end of the supervisor's status pipe, where the command line named one.
    status: Option<&'p File>,
}

/// The start behind the handoffs, in ORDER, to the run's end and its last line: the stop guard, the owner
/// lock, the mappings, the verified assignment and its admitted binding, the qualification and both lab
/// gates, the storage, the file store's client, and the dataplane with the incarnation as its body. An end
/// ahead of the dataplane is [`End::Failed`] with what failed.
fn started(
    host: &Host,
    metadata: &dyn Metadata,
    planned: &Planned<'_>,
    lines: &Lines,
) -> (End, String) {
    let Planned {
        words,
        config,
        keys,
        plan,
        cpus,
        status,
    } = *planned;
    let failed = |what: String| (End::Failed, what);
    let dataplane = match plan.dataplane(config) {
        Ok(dataplane) => dataplane,
        Err(error) => return failed(error),
    };
    // The guard stands ahead of the first custody of a device and until the last release has ended.
    let stop = match LabStop::install() {
        Ok(stop) => stop,
        Err(error) => return failed(format!("SIGTERM: {error}")),
    };
    let mut lock = match OwnerLock::acquire(&config.state) {
        Ok(lock) => lock,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
            return failed("refused: the state directory's lock is held".to_owned());
        }
        Err(error) => return failed(format!("the state directory's lock: {error}")),
    };
    let mappings = match lock.mappings() {
        Ok(mappings) => mappings,
        Err(error) => return failed(format!("the mappings: {error:?}")),
    };
    let Some(nvme) = mappings.nvme.clone() else {
        return failed("the mappings record no volume".to_owned());
    };
    // The assignment verifies under the host key of the locked state directory, and its admission holds it
    // to the running host's instance and to the mappings' volume: the qualification is of that assignment.
    let (assignment, binding) = match lock.admitted_binding(host, metadata) {
        Ok(admitted) => admitted,
        Err(error) => return failed(format!("the assignment: {error:?}")),
    };
    let qualification = LabQualification::new(&assignment);
    let (gate, standby) = (
        HostGate::lab(&qualification),
        StandbyGate::lab(&qualification),
    );
    let named = (
        VolumeId::new(qualification.volume()),
        InstanceId::new(qualification.instance()),
    );
    let (Some(volume), Some(instance)) = named else {
        return failed("the assignment names a volume or an instance no record names".to_owned());
    };
    let storage = match plan.storage(LinuxPlatform) {
        Ok(storage) => storage,
        Err(error) => return failed(error),
    };
    let (lock, client, (shard, owner, _)) = match lab_client(&mut lock, &nvme) {
        Ok(opened) => opened,
        Err(refused) => return failed(refused),
    };
    let holder = Holder {
        volume,
        host: owner,
        instance,
    };
    let Some(inputs) = Inputs::new(shard, holder, config.bounds, config.limits, plan::INTERVALS)
    else {
        return failed("the reservation limits and the bounds disagree".to_owned());
    };
    let local = FreshRecords {
        lock,
        host,
        metadata,
        binding,
        key: Key::attachment(assignment.fields().incarnation),
    };
    let mut stage = Stage::new(host, lock, &mappings, config.limits);
    let mut budget = EngineBudget::new(plan::BUDGET);
    let ended = keys.with_view(|keys| {
        let parts = Parts {
            gate: &gate,
            standby,
            config,
            plan,
            keys,
            run: (std::process::id(), words.incarnation),
            ended: words.ended,
            inputs,
            client,
            local,
            metadata,
            storage: &storage,
            cpus,
            stop: stop.flag(),
            out: &lines.out,
            err: &lines.err,
            status,
        };
        bring_up(
            &dataplane,
            &mappings,
            lock,
            Arc::new(Parked),
            LinuxPlatform,
            &mut budget,
            &mut stage,
            |dataplane, stage| incarnation(parts, dataplane, stage),
        )
    });
    if let Err(held) = &ended.release {
        let (stage, cause) = (held.stage, &held.cause);
        hold(&format!(
            "the dataplane's release is held at {stage:?}: {cause:?}"
        ));
    }
    match ended.body {
        Err(error) => failed(format!("the dataplane did not start: {error:?}")),
        Ok(Outcome::Waits(role)) => {
            let line = format!("the records name this host {role:?}; no recovery ran");
            (End::Waits, line)
        }
        Ok(Outcome::Ended {
            exit,
            left,
            cycle,
            install,
        }) => {
            let mut line = format!("ended {}: {exit:?}", word(Some(Label::from(&exit))));
            if let Some(left) = &left {
                line.push_str(&format!("; its park ended {left:?}"));
            }
            if let Some(install) = install {
                line.push_str(&format!("; the connect's install is refused: {install}"));
            }
            let Some(cycle) = cycle else {
                return (End::of(&exit, left.as_ref()), line);
            };
            line.push_str(&format!("; {cycle}: the next start follows a reset"));
            (End::Cycle, line)
        }
    }
}
