//! The word `run`: its command line, the judgments that stand ahead of every access, the order of its start
//! and the status of its end.
//!
//! Invariants this file keeps:
//!
//! - REFUSE-BEFORE-ACCESS: the command line, the configuration, the key file and every value with a
//!   constructor of its own (`Plan::of`) are judged, in that order, ahead of the owner lock and of the first
//!   device, store or port, and a refusal of any of them ends the run with the status of a refusal. So is the
//!   endpoint's caps, which the plan gives over the storage it initialized (`Plan::owner`): the engine's
//!   memory is no device, store or port. The key file is loaded for the configuration's own clients and PUT
//!   grant (`PrincipalKeys::of`). The dataplane's values come from the judged plan alone, by one call
//!   (`Plan::dataplane`), and the endpoint's caps by no other road than `Plan::owner`.
//! - ONE-CPU: the owner's CPU is sampled once, beside the recovery CPUs that leave it out
//!   (`plan::recovery_cpus`), and the start binds its thread to it behind the two handoffs and ahead of
//!   every step below. The dataplane's start pins the owner's thread to the CPU it reads the thread on, so it
//!   pins the thread to the sampled CPU and to no CPU of the recovery set. The handoffs' drain threads are
//!   started ahead of the bind, so they keep the thread's whole set, and the store lane sets the recovery
//!   set.
//! - MARK-BEFORE-MEMORY: the start takes the state directory's owner lock first and reads the mark of the
//!   boot under it (`OwnerLock::admit_boot`), ahead of the bring-up, which takes the start's first hugepage
//!   and whose environment stage is the first step that sets a function's bus mastering. A mark the
//!   admission refuses ends the run with its own status, with no hugepage taken, no environment started and
//!   no claim of the device. Where the plan's DMA policy admits a host without an IOMMU, the start lays the
//!   mark behind the admission and ahead of every step below, and lifts it only behind an end that left no
//!   device in reach of memory (`hold::in_reach`). Nothing else lifts a mark: the run reads no option and no
//!   environment word for it.
//! - ORDER: under the mark's rule the start reads the mappings and the verified assignment with the binding
//!   its admission checks admit, builds the qualification and both lab gates from that assignment, opens the
//!   file store's client, and only then brings the dataplane up, whose owner stage takes its bound claim
//!   ahead of every acquisition and, behind a claim that held, attaches the volume's controller with the
//!   medium withheld. The incarnation is the bring-up's body.
//! - KEPT-IN-REACH: an end that left a device in reach keeps the process (`hold`) and returns no status, on
//!   a host with an IOMMU and on one without.
//! - DRAINED: the run's end offers its last line to the handoff in front of standard error and ends both
//!   handoffs behind a bounded wait for their drain threads, so a line a handoff took is written before the
//!   process ends, the open's line among them. An end whose lines were not all written whole says so by its
//!   status.

use std::ffi::OsString;
use std::fmt::Display;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;

use kestrike::bind::{BootMarkRefusal, FreshRecords, Host, Metadata, OwnerLock};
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
use kestrike::net::OwnerConfig;
use kestrike::storage::{CpuSet, EngineBudget, LinuxPlatform, Storage};

use super::exits::{End, LABELS, usage, word};
use super::hold::{Parked, hold, in_reach};
use super::lines::{Lines, written};
use super::stage::Stage;
use super::tenure::{Outcome, Parts, incarnation};

/// The words behind `run`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    pub(crate) config: PathBuf,
    pub(crate) incarnation: Incarnation,
    pub(crate) ended: Option<Label>,
}

impl Words {
    /// The words of the one form `--config FILE --incarnation N --ended LABEL`, and `None` for every
    /// other command line: an incarnation of zero or beyond its type, and a label outside [`LABELS`].
    pub(crate) fn read(words: &[OsString]) -> Option<Self> {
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
        })
    }
}

/// What one run reads and writes beside its files and devices: the host, the read of the host's instance and
/// boot, its metadata, the stream that takes the lines of a run that ends ahead of its handoffs, and the
/// maker of the two handoffs. The process's own invocation gives the reader the binder stamps its record by
/// (`Host::shown_instance_and_boot`) as that read, so the boot a mark is judged against is the boot the
/// mappings are held to.
pub(crate) struct Start<'a> {
    pub(crate) host: &'a Host,
    pub(crate) identity: &'a dyn Fn() -> Option<(String, String)>,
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
        identity: &|| host.shown_instance_and_boot(),
        metadata: &crate::lab::Service,
        err: &mut io::stderr().lock(),
        lines: &Lines::standard,
    };
    Some(start.run(words))
}

/// What the dataplane's bring-up and its release left: `Released` with the end's value where no device is
/// in reach of memory, and `Kept` with the cause where one is.
pub(crate) enum Custody<T> {
    Released(T),
    Kept(String),
}

/// Runs `up`, the start's steps under the mark and the bring-up with its release, under the rule of the
/// boot's mark (MARK-BEFORE-MEMORY), in the boot whose id reads `boot`, on a host that is `listed` where its
/// DMA policy admits one without an IOMMU. Returns what `up` left, and beside a release the refusal of a
/// lift that failed. A kept custody keeps its mark: the laid mark is dropped with no lift.
///
/// # Errors
///
/// With `up` not called: [`End::Marked`] with the admission's refusal; [`End::Failed`] for a listed host
/// whose boot id does not read and for a lay that refused.
pub(crate) fn guarded<T>(
    lock: &mut OwnerLock,
    boot: Option<&str>,
    listed: bool,
    up: impl FnOnce(&mut OwnerLock) -> Custody<T>,
) -> Result<(Custody<T>, Option<BootMarkRefusal>), (End, String)> {
    let failed = |what: String| (End::Failed, what);
    lock.admit_boot(boot)
        .map_err(|refused| (End::Marked, refused.to_string()))?;
    let laid = match (listed, boot) {
        (false, _) => None,
        (true, Some(boot)) => {
            let laid = lock.lay_boot_mark(boot);
            Some(laid.map_err(|refused| failed(refused.to_string()))?)
        }
        (true, None) => {
            let unread = "the host's boot id cannot be read, so no mark of the boot is laid, and this host \
                          may run without an IOMMU";
            return Err(failed(unread.to_owned()));
        }
    };
    let custody = up(lock);
    let unlifted = match (&custody, laid) {
        (Custody::Released(_), Some(laid)) => lock.lift_boot_mark(laid).err(),
        _ => None,
    };
    Ok((custody, unlifted))
}

/// Ends a run behind its handoffs (DRAINED): offers `line` as the run's last line, says so where a line was
/// refused or failed, ends both handoffs behind their bounded waits, and returns the status. A start that
/// ended short, or on the mark, opened nothing, and its status is its own; every other end whose lines were
/// not all written whole ends with the status that says so.
pub(crate) fn finished(end: End, line: impl Display, lines: Lines) -> u8 {
    lines.say(line);
    let (out, err) = (lines.out.tally(), lines.err.tally());
    if out.refused + out.failed + err.refused + err.failed > 0 {
        lines.say(format!(
            "a line was not written whole: standard output {out:?}, standard error {err:?}"
        ));
    }
    let tallies = lines.finish();
    match end {
        End::Failed | End::Marked => end.status(),
        _ => written(end, tallies).status(),
    }
}

/// What a start built ahead of its first lock, store, device or port.
#[derive(Clone, Copy)]
struct Planned<'p> {
    words: &'p Words,
    config: &'p Config,
    keys: &'p PrincipalKeys,
    plan: &'p Plan,
    storage: &'p Storage<LinuxPlatform>,
    /// The endpoint's caps, which the plan gave over `storage`.
    caps: OwnerConfig,
    /// The recovery CPUs and the owner's CPU they leave out.
    cpus: (CpuSet, u32),
}

impl Start<'_> {
    /// Prints `line` for a run that ended ahead of its handoffs and returns the status of `end`. A stream that
    /// refuses the line changes no status.
    fn ended(&mut self, end: End, line: impl Display) -> u8 {
        let _ = writeln!(self.err, "kestrike-owner: run: {line}");
        end.status()
    }

    /// Runs the command line `words` to the run's status (REFUSE-BEFORE-ACCESS, DRAINED).
    pub(crate) fn run(mut self, words: &[OsString]) -> u8 {
        let Some(words) = Words::read(words) else {
            let _ = writeln!(self.err, "kestrike-owner: {}", usage());
            return End::Refused.status();
        };
        let config = match Config::load(&words.config) {
            Ok(config) => config,
            Err(refused) => {
                let line = format!("the configuration is refused: {refused:?}");
                return self.ended(End::Refused, line);
            }
        };
        let keys = match PrincipalKeys::of(&config) {
            Ok(keys) => keys,
            Err(refused) => {
                let line = format!("the key file is refused: {refused:?}");
                return self.ended(End::Refused, line);
            }
        };
        let cpus = match plan::recovery_cpus() {
            Ok(sampled) => sampled,
            Err(failed) => return self.ended(End::Failed, failed),
        };
        let plan = match Plan::of(&config, cpus.0) {
            Ok(plan) => plan,
            Err(refused) => {
                let line = format!("the configuration is refused: {refused}");
                return self.ended(End::Refused, line);
            }
        };
        let storage = match plan.storage(LinuxPlatform) {
            Ok(storage) => storage,
            Err(failed) => return self.ended(End::Failed, failed),
        };
        let caps = match plan.owner(&storage) {
            Ok(caps) => caps,
            Err(refused) => {
                let line = format!("the configuration is refused: {refused}");
                return self.ended(End::Refused, line);
            }
        };
        // Ahead of the bind of the owner's thread: a drain thread keeps the thread's whole CPU set.
        let lines = match (self.lines)() {
            Ok(lines) => lines,
            Err(error) => return self.ended(End::Failed, format!("the output streams: {error}")),
        };
        let planned = Planned {
            words: &words,
            config: &config,
            keys: &keys,
            plan: &plan,
            storage: &storage,
            caps,
            cpus,
        };
        let (end, line) = self.started(&planned, &lines);
        finished(end, line, lines)
    }

    /// The start behind the handoffs, in ORDER, to the run's end and its last line (ONE-CPU,
    /// MARK-BEFORE-MEMORY, KEPT-IN-REACH): the thread's bind to the owner's CPU, the dataplane's values, the
    /// stop guard, the owner lock, and under the mark's rule the mappings, the verified assignment and its
    /// admitted binding, the qualification and both lab gates, the file store's client, and the dataplane
    /// with the incarnation as its body. An end ahead of the dataplane is [`End::Failed`] with what failed, or
    /// [`End::Marked`].
    fn started(&self, planned: &Planned<'_>, lines: &Lines) -> (End, String) {
        let Planned {
            words,
            config,
            keys,
            plan,
            storage,
            caps,
            cpus: (cpus, owner),
        } = *planned;
        let failed = |what: String| (End::Failed, what);
        let bound = CpuSet::from_cpus(&[owner as usize]).map(|one| one.apply_current());
        match bound {
            Some(Ok(())) => {}
            Some(Err(error)) => {
                return failed(format!("the bind to the owner's CPU {owner}: {error}"));
            }
            None => {
                return failed(format!(
                    "the owner's CPU {owner} is beyond the affinity mask"
                ));
            }
        }
        // The one conversion of the plan's answer: no status and no line of the word is the refusal's own.
        let dataplane = match plan.dataplane() {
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
        let boot = (self.identity)().map(|(_, boot)| boot);
        let listed = dataplane.dma.allow_no_iommu;
        let (host, metadata) = (self.host, self.metadata);
        // The steps under the mark and the bring-up with its release, to the end and the line of an end that
        // left no device in reach.
        let up = |lock: &mut OwnerLock| {
            let short = |line: String| Custody::Released((End::Failed, line));
            let mappings = match lock.mappings() {
                Ok(mappings) => mappings,
                Err(error) => return short(format!("the mappings: {error:?}")),
            };
            let Some(nvme) = mappings.nvme.clone() else {
                return short("the mappings record no volume".to_owned());
            };
            // The assignment verifies under the host key of the locked state directory, and its admission
            // holds it to the running host's instance and to the mappings' volume: the qualification is of
            // that assignment.
            let (assignment, binding) = match lock.admitted_binding(host, metadata) {
                Ok(admitted) => admitted,
                Err(error) => return short(format!("the assignment: {error:?}")),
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
                let unnamed = "the assignment names a volume or an instance no record names";
                return short(unnamed.to_owned());
            };
            let (lock, client, (shard, serving, _)) = match lab_client(lock, &nvme) {
                Ok(opened) => opened,
                Err(refused) => return short(refused),
            };
            let holder = Holder {
                volume,
                host: serving,
                instance,
            };
            let (bounds, limits) = (config.bounds, config.limits);
            let Some(inputs) = Inputs::new(shard, holder, bounds, limits, plan::INTERVALS) else {
                return short("the reservation limits and the bounds disagree".to_owned());
            };
            let local = FreshRecords {
                lock,
                host,
                metadata,
                binding,
                key: Key::attachment(assignment.fields().incarnation),
            };
            let mut stage = Stage::new(host, lock, &mappings, limits);
            let mut budget = EngineBudget::new(plan::BUDGET);
            let ended = keys.with_view(|keys| {
                let parts = Parts {
                    gate: &gate,
                    standby,
                    config,
                    plan,
                    owner: caps,
                    keys,
                    run: (std::process::id(), words.incarnation),
                    ended: words.ended,
                    inputs,
                    client,
                    local,
                    metadata,
                    storage,
                    cpus,
                    stop: stop.flag(),
                    out: &lines.out,
                    err: &lines.err,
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
            let reach = in_reach(&ended);
            let release = match ended.release {
                Ok(_) => String::new(),
                Err(held) => {
                    let (stage, cause, ran) = (held.stage, held.cause, held.ran);
                    format!("; its release is held at {stage:?} behind {ran:?}: {cause:?}")
                }
            };
            let (end, mut line) = match ended.body {
                Err(refused) => (
                    End::Failed,
                    format!("the dataplane did not start: {refused:?}"),
                ),
                Ok(outcome) => closed(outcome),
            };
            line.push_str(&release);
            match reach {
                true => Custody::Kept(format!("{line}; a device is left in reach of memory")),
                false => Custody::Released((end, line)),
            }
        };
        match guarded(&mut lock, boot.as_deref(), listed, up) {
            Ok((Custody::Released((end, mut line)), unlifted)) => {
                if let Some(unlifted) = unlifted {
                    line.push_str(&format!("; {unlifted}"));
                }
                (end, line)
            }
            Ok((Custody::Kept(why), _)) => hold(&why),
            Err(ended) => ended,
        }
    }
}

/// The end and the last line of an incarnation that ended `outcome`. A host the records name standby, and a
/// host in no role the incarnation function runs, end with the status of a waiting role: this build runs no
/// standby's wait. The end of a store cycle takes the place of the exit's own status.
pub(crate) fn closed(outcome: Outcome) -> (End, String) {
    match outcome {
        Outcome::Waits(role) => {
            let line = format!("the records name this host in no role ({role:?}); no recovery ran");
            (End::Waits, line)
        }
        Outcome::Standby => {
            let line = "the records name this host standby; this build runs no standby's wait, and no \
                        recovery ran";
            (End::Waits, line.to_owned())
        }
        Outcome::Ended {
            exit,
            left,
            cycle,
            install,
        } => {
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
