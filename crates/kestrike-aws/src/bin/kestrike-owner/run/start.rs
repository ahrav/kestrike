//! The word `run`: its command line, the judgments that stand ahead of every access, and the dataplane's
//! start under the owner's stage and the rule of the boot's mark.
//!
//! Invariants this file keeps:
//!
//! - REFUSE-BEFORE-ACCESS: the command line, the configuration, the key file and every value with a
//!   constructor of its own (`Plan::of`) are judged, in that order, ahead of the owner lock and of the first
//!   device or port, and a refusal of any of them ends the run with the status of a refusal. The
//!   configuration is loaded through the admission the lab's other two words pass (`lab_provision`), which
//!   judges its places with it: the state directory by the walk that holds it private to its user, and the
//!   configuration and the key file under no name that a record write, the lock's sweep or the mark of the
//!   boot takes. So against other users the lock is taken in an admitted directory alone, and its sweep
//!   removes no file the run was given: the same user or root can exchange the directory between the
//!   admission and the lock, which is not seen. The key file is loaded for the configuration's own clients
//!   and PUT grant (`PrincipalKeys::of`). The dataplane's values come from the judged plan alone, by one
//!   call (`Plan::dataplane`).
//! - ONE-CPU: the owner's CPU is sampled once, beside the recovery CPUs that leave it out
//!   (`plan::recovery_cpus`), and the start binds its thread to it behind the plan and ahead of every step
//!   below. The dataplane's start pins the owner's thread to the CPU it reads the thread on, so it pins the
//!   thread to the sampled CPU and to no CPU of the recovery set.
//! - MARK-BEFORE-MEMORY: the start takes the state directory's owner lock first and reads the mark of the
//!   boot under it (`OwnerLock::admit_boot`), ahead of the bring-up, which takes the start's first hugepage
//!   and whose environment stage is the first step that sets a function's bus mastering. A mark the
//!   admission refuses ends the run with its own status, with no hugepage taken, no environment started and
//!   no claim of the device. Where the plan's DMA policy admits a host without an IOMMU, the start lays the
//!   mark behind the admission and ahead of the bring-up, and lifts it only behind an end that left no
//!   device in reach of memory (`hold::in_reach`). Nothing else lifts a mark: the run reads no option and no
//!   environment word for it. Behind the admission and ahead of the bring-up the start holds the mappings
//!   to the instance and the boot its reader gave (`Mappings::check_current`): a start whose pair does not
//!   read, or whose mappings are another instance's or another boot's, ends there, on a listed host and on
//!   an unlisted one.
//! - KEPT-IN-REACH: an end that left a device in reach keeps the process (`hold`) and returns no status, on
//!   a host with an IOMMU and on one without, and so does a bring-up that unwinds, which ran no release. A
//!   kept process keeps what its stage held: the stage is never dropped. An end whose release was held with
//!   no device left in reach returns its status, and the start never gives the owner lock back ahead of it:
//!   the lock ends with the process, as the bring-up asks of its caller behind a held release.
//!
//! Behind a dataplane that came up, the word ends in this build: its body hands the transport back at once,
//! the release runs, and one line names the incarnation and the label the command line gave.

use std::ffi::OsString;
use std::fmt::Display;
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;

use kestrike::bind::{BootMarkRefusal, Host, OwnerLock};
use kestrike::failover::report::Ended as Label;
use kestrike::host::config::Config;
use kestrike::host::keys::PrincipalKeys;
use kestrike::host::lab::{LabStop, lab_provision};
use kestrike::host::link::Incarnation;
use kestrike::host::plan::{self, Plan};
use kestrike::native::{Ended, Returned, bring_up};
use kestrike::storage::{CpuSet, EngineBudget, LinuxPlatform};

use super::exits::{End, LABELS, usage, word};
use super::hold::{Parked, hold, in_reach};
use super::stage::Stage;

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
/// boot, and the stream that takes its lines. The process's own invocation gives the reader the binder
/// stamps its record by (`Host::shown_instance_and_boot`) as that read. The start judges the mark against
/// the boot of that pair and holds the mappings to the pair itself, ahead of the bring-up, whose own check of
/// the inventory reads the host a second time by the same reader.
pub(crate) struct Start<'a> {
    pub(crate) host: &'a Host,
    pub(crate) identity: &'a dyn Fn() -> Option<(String, String)>,
    pub(crate) err: &'a mut dyn Write,
}

/// The process's own invocation, whose words behind its name are `words`: the status of `run`, or `None`
/// where the first word is another. The binary's entry has set the write signals ignored ahead of it. The
/// run takes standard error unlocked, so each line locks the stream for its own write alone: a thread that
/// is asked to contain the process while the run's thread stands inside the bring-up can write its cause
/// (`hold`).
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let (word, words) = words.split_first()?;
    if word != "run" {
        return None;
    }
    Some(on(&Host::system(), words, &mut io::stderr()))
}

/// The run of `words` on `host`, with its lines on `err`. The host's instance and boot are read by the
/// reader the binder stamps its record by (`Host::shown_instance_and_boot`), which takes a text for the
/// kernel's only where no mount covers it. A reader that reads past a mount could show the running boot's
/// mark as another boot's, and the admission would then remove a mark it is to refuse over.
pub(crate) fn on(host: &Host, words: &[OsString], err: &mut dyn Write) -> u8 {
    let start = Start {
        host,
        identity: &|| host.shown_instance_and_boot(),
        err,
    };
    start.run(words)
}

/// What the dataplane's bring-up and its release left: `Released` with the end's value where no device is
/// in reach of memory, and `Kept` with the cause where one is.
pub(crate) enum Custody<T> {
    Released(T),
    Kept(String),
}

/// What `up`, the bring-up with its release, left behind it for a run of `words` (KEPT-IN-REACH): the custody
/// of its end, or of its unwind, which stops here. An unwind is kept, since it ran no release and where it
/// began cannot be told, and so is an end that left a device in reach of memory (`hold::in_reach`), each with
/// its cause. Every other end is released, with the run's last line and whether its release was held: behind
/// a held release the bring-up's caller keeps the owner lock for the life of the process.
pub(crate) fn left(
    words: &Words,
    up: impl FnOnce() -> Ended<(), String>,
) -> Custody<(String, bool)> {
    let ended = match catch_unwind(AssertUnwindSafe(up)) {
        Ok(ended) => ended,
        Err(unwound) => {
            // The payload is neither read nor dropped: its drop is code of the frame that unwound.
            std::mem::forget(unwound);
            let why = "the dataplane's start unwound and ran no release; a device may be left in reach of \
                       memory";
            return Custody::Kept(why.to_owned());
        }
    };
    let reach = in_reach(&ended);
    let held = ended.release.is_err();
    let release = match ended.release {
        Ok(_) => String::new(),
        Err(held) => {
            let (stage, cause, ran) = (held.stage, held.cause, held.ran);
            format!("; its release is held at {stage:?} behind {ran:?}: {cause:?}")
        }
    };
    let line = match ended.body {
        Err(refused) => format!("the dataplane did not start: {refused:?}{release}"),
        Ok(()) => format!(
            "incarnation {} behind the last end {}: the dataplane came up under the owner's stage and this \
             build's word ends there: it runs no incarnation{release}",
            words.incarnation.get(),
            word(words.ended)
        ),
    };
    match reach {
        true => Custody::Kept(format!("{line}; a device is left in reach of memory")),
        false => Custody::Released((line, held)),
    }
}

/// Runs `up`, the bring-up and its release, under the rule of the boot's mark (MARK-BEFORE-MEMORY), in the
/// boot whose id reads `boot`, on a host that is `listed` where its DMA policy admits one without an IOMMU.
/// Returns what `up` left, and beside a release the refusal of a lift that failed. A kept custody keeps its
/// mark: the laid mark is dropped with no lift.
///
/// # Errors
///
/// With `up` not called: [`End::Marked`] with the admission's refusal; [`End::Failed`] for a listed host
/// whose boot id does not read and for a lay that refused.
pub(crate) fn guarded<T>(
    lock: &OwnerLock,
    boot: Option<&str>,
    listed: bool,
    up: impl FnOnce() -> Custody<T>,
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
    let custody = up();
    let unlifted = match (&custody, laid) {
        (Custody::Released(_), Some(laid)) => lock.lift_boot_mark(laid).err(),
        _ => None,
    };
    Ok((custody, unlifted))
}

impl Start<'_> {
    /// Prints `line` as the run's last word and returns the status of `end`. A stream that refuses the line
    /// changes no status.
    fn ended(&mut self, end: End, line: impl Display) -> u8 {
        let _ = writeln!(self.err, "kestrike-owner: run: {line}");
        end.status()
    }

    /// Runs the command line `words` to the run's status (REFUSE-BEFORE-ACCESS).
    pub(crate) fn run(mut self, words: &[OsString]) -> u8 {
        let Some(words) = Words::read(words) else {
            let _ = writeln!(self.err, "kestrike-owner: {}", usage());
            return End::Refused.status();
        };
        let config = match lab_provision(&words.config, self.host) {
            Ok((_, config)) => config,
            Err(refused) => {
                let line = format!("the configuration is refused: {refused}");
                return self.ended(End::Refused, line);
            }
        };
        if let Err(refused) = PrincipalKeys::of(&config) {
            let line = format!("the key file is refused: {refused:?}");
            return self.ended(End::Refused, line);
        }
        let (cpus, owner) = match plan::recovery_cpus() {
            Ok(sampled) => sampled,
            Err(failed) => return self.ended(End::Failed, failed),
        };
        let plan = match Plan::of(&config, cpus) {
            Ok(plan) => plan,
            Err(refused) => {
                let line = format!("the configuration is refused: {refused}");
                return self.ended(End::Refused, line);
            }
        };
        let (end, line) = self.started(&words, &config, &plan, owner);
        self.ended(end, line)
    }

    /// The start behind the accepted values, to the run's end and its last line (ONE-CPU,
    /// MARK-BEFORE-MEMORY, KEPT-IN-REACH): the thread's bind to the owner's CPU, the dataplane's values, the
    /// stop guard, the owner lock, and under the mark's rule the mappings and the dataplane with the owner's
    /// stage. An end ahead of the bring-up is [`End::Failed`] with what failed, or [`End::Marked`]. `owner`
    /// is the CPU the plan's recovery set leaves out, and the one CPU the thread is bound to.
    pub(crate) fn started(
        &self,
        words: &Words,
        config: &Config,
        plan: &Plan,
        owner: u32,
    ) -> (End, String) {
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
        let dataplane = match plan.dataplane() {
            Ok(dataplane) => dataplane,
            Err(error) => return failed(error),
        };
        // The guard stands ahead of the first custody of a device and until the last release has ended.
        let _stop = match LabStop::install() {
            Ok(stop) => stop,
            Err(error) => return failed(format!("SIGTERM: {error}")),
        };
        let lock = match OwnerLock::acquire(&config.state) {
            Ok(lock) => lock,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                return failed("refused: the state directory's lock is held".to_owned());
            }
            Err(error) => return failed(format!("the state directory's lock: {error}")),
        };
        let identity = (self.identity)();
        let boot = identity.as_ref().map(|(_, boot)| boot.as_str());
        let listed = dataplane.dma.allow_no_iommu;
        // The bring-up and its release, to the custody they left.
        let up = || {
            let mappings = match lock.mappings() {
                Ok(mappings) => mappings,
                Err(error) => {
                    return Custody::Released((format!("the mappings: {error:?}"), false));
                }
            };
            // The mappings are held to the pair the mark was judged against, ahead of the bring-up.
            let unheld = match &identity {
                Some((instance, boot)) => (mappings.check_current(instance, boot).err())
                    .map(|other| format!("the mappings are not this host's from this boot: {other:?}")),
                None => Some(
                    "the host's instance and boot cannot be read, so the mappings are held to no boot"
                        .to_owned(),
                ),
            };
            if let Some(line) = unheld {
                return Custody::Released((line, false));
            }
            let mut stage = Stage::new(self.host, &lock, &mappings, config.limits);
            let mut budget = EngineBudget::new(plan::BUDGET);
            let custody = left(words, || {
                bring_up(
                    &dataplane,
                    &mappings,
                    &lock,
                    Arc::new(Parked),
                    LinuxPlatform,
                    &mut budget,
                    &mut stage,
                    |dataplane, _| (Returned::Transport(dataplane.transport), ()),
                )
            });
            if let Custody::Kept(_) = custody {
                // What the stage holds stays with the kept process: a bound claim's device lock, and a
                // controller no stop was proven for.
                std::mem::forget(stage);
            }
            custody
        };
        let (mut line, unlifted) = match guarded(&lock, boot, listed, up) {
            Ok((Custody::Released((line, held)), unlifted)) => {
                if held {
                    // Behind a held release the owner lock is never given back: it ends with the process.
                    std::mem::forget(lock);
                }
                (line, unlifted)
            }
            Ok((Custody::Kept(why), _)) => hold(&why),
            Err(ended) => return ended,
        };
        if let Some(unlifted) = unlifted {
            line.push_str(&format!("; {unlifted}"));
        }
        failed(line)
    }
}
