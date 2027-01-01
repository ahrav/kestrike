//! The word `run`: its command line, the judgments that stand ahead of every access, the order of its start
//! and the status of its end.
//!
//! Invariants this file keeps:
//!
//! - REFUSE-BEFORE-ACCESS: the command line, the status descriptor it names where a supervisor started the
//!   run (`frames::sink`), the configuration, the key file, the host that built the program (`BuiltHere::ask`) and
//!   every value with a
//!   constructor of its own (`Plan::of`) are judged, in that order, ahead of the owner lock and of the first
//!   device or port and of the store's first write, and a refusal of any of them ends the run with the status
//!   of a refusal. The plan's layout is the store's: ahead of the plan the start of one owner opens the store the
//!   configuration names and sends it one read of the volume's record (`lab_layout`), which writes nothing,
//!   takes no lock and makes no client and no watermark. That read is the store's read of one key
//!   (`Store::read`), which the table answers by a consistent read (`ConsistentRead` of its `GetItem`), so
//!   a read that answers with no record says that the table held none at one point inside the call: it
//!   misses no record whose create was acknowledged ahead of the call, and a seed that overlaps the call or
//!   follows it is not seen. The three ends are told apart by what the read returned: a store that does not open, or a read
//!   that does not answer, ends the run with one line and the status of a start that ended short; so does a
//!   value under the volume's key that does not decode as a volume's record or that names another volume,
//!   in the read's words; and a
//!   read that answers with no record of the volume ends it with one line and the status of a refusal. So is the
//!   endpoint's caps, which the plan gives over the storage it initialized (`Plan::owner`): the engine's
//!   memory is no device, store or port. The configuration is loaded through the admission the lab's other
//!   words pass (`lab_provision`), which judges its places with it: the state directory by the walk that
//!   holds it private to its user, and the configuration and the key file under no name that a record write,
//!   the lock's sweep or the mark of the boot takes. So against other users the lock is taken in an admitted
//!   directory alone, and its sweep removes no file the run was given: the same user or root can exchange
//!   the directory between the admission and the lock, which is not seen. The key file is loaded for the
//!   configuration's own clients and PUT grant (`PrincipalKeys::of`). The dataplane's values come from the
//!   judged plan alone, by one call (`Plan::dataplane`), and the endpoint's caps by no other road than
//!   `Plan::owner`.
//! - HELD-TO-ITS-SUPERVISOR: a run that a supervisor started serves under the values its supervisor
//!   holds, or it does not serve: it starts nothing, takes no lock and writes nothing. The supervisor
//!   loads the configuration once and holds five values of that load for its whole life: the state
//!   directory, which its record, its lock and its one read stand in; the volume that directory's
//!   mappings recorded, which every line of its record names; the host's number, under which its agent
//!   seals; the instance of the host's own attachment, to which its one read held the assignment; and
//!   the count of the drive's owners, whose ranges' statuses it takes. It hands the five to each child
//!   in the child's words, `--state DIR --volume ID --host N --attachment I --owners K` ([`Handed`]).
//!   The child loads the file at its path for itself, as every run does. Where its own load names
//!   another state directory, host, instance or count of owners than the handed one, it ends right
//!   behind the admission of the configuration's places, ahead of its key file, of the supervisor's
//!   record and of the owner lock, with the status of a refusal and one line that names the first of
//!   the four that differs, by both values. The state directory is compared first: nothing of another
//!   directory is read past that admission, which walks it and opens it as a directory, and nothing of
//!   it is written. Where the mappings of the state directory record another volume than the handed
//!   one, the run ends right behind their read (`mapped_as_handed`), ahead of the store's open and of
//!   the owner lock, with the same status and one line that names both volumes. So a configuration
//!   changed in one of those values under a running unit, and a volume bound anew under one, stop the
//!   unit at the next child's start, where an operator reads the line and the status: the supervisor's
//!   table reads the status of a refusal as its last end, and the unit does not restart on it. A file
//!   changed in any other value starts the child, which plans from the file as it stands; a serving
//!   owner's reread judges the table, the Region and the clock source ahead of a roll
//!   (`tenure::reread`), and the supervisor holds none of them. The rule compares the directory by its
//!   path as the two loads hold it: a directory exchanged under one path is not seen, as for the owner
//!   lock. A supervisor and its child are of one form: the five values stand behind the one form with
//!   the status descriptor, or neither stands. A run that names a descriptor and none of the values was
//!   started by a supervisor that holds its child to nothing, one of a build ahead of the values, and a
//!   run that names the values and no descriptor by no supervisor: each ends with the status of a
//!   refusal and one line that says so, right behind the admission of the configuration's places, ahead
//!   of its key file and its plan. A run that names neither was started by no supervisor and is held to
//!   none of the five: it holds its own start to a reset under the supervisor's lock (`unreset`).
//! - BUDGETS-HELD: the start checks the host's available memory after planning and before initializing the
//!   storage, its first budgeted allocation. A failed reading, or a reading below `Plan::budgets`, ends the
//!   run with `End::Failed` before storage initialization. For a low reading, the diagnostic reports the
//!   available and required byte counts. That check covers this owner alone. The start then enters
//!   `Plan::budgets` under its configuration's path in the host's table of owner budgets
//!   (`OwnerBudgets::enter`) and keeps the entry until the run returns. A refused entry ends the run with
//!   `End::Failed`.
//! - NAMESPACE-BEFORE-STORAGE: After accepting the plan, the run checks the host time namespace before calling
//!   `plan.storage`. On refusal, the run ends with `End::Failed` and the line
//!   `the time namespace is refused: {refused}`.
//! - MARK-BEFORE-MEMORY: the start takes the state directory's owner lock first and reads the mark of the
//!   boot under it (`OwnerLock::admit_boot`), ahead of the bring-up, which takes the first memory of the
//!   dataplane, its arena's hugepages, and whose environment stage is the first step that sets a
//!   function's bus mastering. A mark the admission refuses, or a state directory it cannot list for one,
//!   ends the run with its own status, with no memory of the dataplane taken, no environment started and no
//!   claim of the device. The plan's storage
//!   stands initialized, mapped and populated, ahead of the lock, since the endpoint's caps are judged
//!   over it ahead of the lock: it is the engine's memory, which no device is given, and a refused start
//!   has paid for its initialization. The start lifts the mark of the boot only behind an end that
//!   left no device in reach of memory (`hold::in_reach`). Nothing else lifts a mark: the run reads no
//!   option and no environment word for it. Behind the admission and ahead of every step below the start
//!   holds the mappings to the instance and the boot its reader gave (`Mappings::check_current`): a start
//!   whose pair does not read, or whose mappings are another instance's or another boot's, ends there, on a
//!   listed host and on an unlisted one.
//! - CLOCKS-AHEAD-OF-THE-MARK: under the owner lock, behind the check of the mark at its current name
//!   (`quiet_boot`), ahead of the full admission of the marks (`OwnerLock::admit_boot`) and ahead of the lay
//!   of this start's own mark, the start says which clock source it loaded, by one line on standard error
//!   that holds the word `segment` or `fixture`, and then builds the incarnation's two clock providers from
//!   the configuration's key `clock` (`clock::clocks`), over the default paths of the bounded-clock daemon's
//!   segment and of the hypervisor's marker device and under the plan's clock contract. A mark at a name
//!   that a removal set it aside to is refused behind this step, by that admission. Under the word
//!   `segment` the step can wait for a first trusted reading: it polls within that function's budget and
//!   while the stop guard's flag reads unset. The step holds the owner lock, the plan's storage and, where
//!   they opened, the descriptors of the segment and of the marker device that the reader it built first
//!   took, each for reading alone, while the second reader opens and polls both. It holds no dataplane
//!   device, no arena and no port, and it owns no mark of this start. A construction the reader refuses
//!   ends the run with `End::Failed` and the refusal in its line. An untrusted reading and a stop request
//!   that ended the wait end no start: the start goes on with the providers it has, and the fixture stands in
//!   for neither.
//! - ORDER: under the mark's rule the start reads the mappings and the verified assignment with the binding
//!   its admission checks admit, ends short where that assignment gives no permission to format
//!   (`permits_format`), builds the qualification and both lab gates from that assignment, opens the store
//!   session's client over the store the plan read (`lab_store`), and only then brings the dataplane up, whose owner stage takes its bound claim ahead of
//!   every acquisition and, behind a claim that held, attaches the volume's controller with the medium
//!   withheld. The incarnation is the bring-up's body.
//! - DRAINED: the run's end offers its last line to the handoff in front of standard error and ends both
//!   handoffs behind a bounded wait for their drain threads, standard output's first, so a line a handoff
//!   took is written before the process ends, the open's line among them. The stop guard stands from behind
//!   the bind of the run's thread to the owner's CPU until behind that drain, so a stop request inside the
//!   run's end sets its flag and ends no process ahead of its lines. The guard's drop tries to put back the
//!   action that its install replaced, which need not be the default one. Where the default action stands
//!   again behind the drop, a SIGTERM that lands while the run's values drop and the process returns ends
//!   the process by the signal, with its lines whole and its status lost. An end whose lines were not all
//!   written whole says so by one line on
//!   standard error that names standard output's last tally, which stands behind that handoff's end,
//!   where standard error still takes a line, and by its status, but for the three ends that keep their
//!   own (`lines::written`).

use std::cell::{Cell, OnceCell};
use std::ffi::OsString;
use std::fmt::{self, Display};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::RawFd;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use kestrike::bind::supervise::{Alone, Waited, alone, frames};
use kestrike::bind::{
    self, BootMarkRefusal, Custody, DEVICE_LOCKS, FreshRecords, HeldStart, Host, KEPT_ACT,
    Mappings, Metadata, NodePages, NvmeBinding, OwnerBudgets, OwnerLock, Seat, Seating, Unguarded,
    escaped_path, node_of,
};
use kestrike::failover::assignment::{AuthenticatedAssignment, Content};
use kestrike::failover::attachments::InstanceId;
use kestrike::failover::identity::Key;
use kestrike::failover::poll::Holder;
use kestrike::failover::reconcile::StandbyGate;
use kestrike::failover::records::{self, VolumeId};
use kestrike::failover::report::Ended as Label;
use kestrike::host::config::{ClockSource, Config};
use kestrike::host::keys::PrincipalKeys;
use kestrike::host::lab::{LabStop, lab_layout, lab_provision, lab_store};
use kestrike::host::link::Incarnation;
use kestrike::host::plan::{self, Plan};
use kestrike::host::several::{self, Road, Unplanned};
use kestrike::host::several_start::{Site, Unreadied, readied};
use kestrike::host::time_namespace::{self, Source};
use kestrike::host::{BuiltElsewhere, BuiltHere, HostGate, LabQualification};
use kestrike::native::{DmaObserved, Ended, LEFT, MarkKeeper, bring_up, leave, short_pool};
use kestrike::net::OwnerConfig;
use kestrike::storage::device::{MarkAhead, marked_ahead, quiet_boot};
use kestrike::storage::portable::{DEFAULT_MARKER, DEFAULT_SEGMENT};
use kestrike::storage::store::Store;
use kestrike::storage::{CpuSet, EngineBudget, LinuxPlatform, Storage};

use super::clock::clocks;
use super::exits::{End, LABELS, TAKEOVERS, exited, takeover_word, usage, word};
use super::hold::{Parked, Unproven, in_reach};
use super::lines::{Lines, kept_panic, kept_places, quiet_panics, written};
use super::ranges::{Composed, given_back, undone};
use super::stage::Stage;
use super::tenure::{Cycle, Outcome, Parts, incarnation};

const HOLDER_BYTES: u64 = 2 << 20;

/// What a supervisor was started over, the values it holds from its own load of the configuration and
/// of the state directory's mappings: the state directory, the volume the mappings recorded at its
/// start, the host's number, the instance of the host's own attachment and the count of the owners of
/// the drive. The supervisor hands the five to each child it starts, in the child's words, and the
/// child holds its own load to them (HELD-TO-ITS-SUPERVISOR).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Handed {
    pub(crate) state: PathBuf,
    pub(crate) volume: VolumeId,
    pub(crate) host: records::Host,
    pub(crate) attachment: InstanceId,
    pub(crate) owners: u8,
}

impl Handed {
    /// What a supervisor holds that loaded `config` and read `volume` from the mappings of its state
    /// directory.
    pub(crate) fn of(config: &Config, volume: VolumeId) -> Self {
        Self {
            state: config.state.clone(),
            volume,
            host: config.host,
            attachment: config.attachment,
            owners: config.owners,
        }
    }

    /// The refusal of `config`, a run's own load, where it names another value than a handed one: the
    /// first that differs of the state directory, the host's number, the instance and the count of
    /// owners, in that order, with both values named. The state directory stands first, so that nothing
    /// of another directory is read for a later comparison. The directories are named by the binder's
    /// spelling of a path and compared as the loader holds them, by their components, as a serving
    /// owner compares a reread file's (`tenure::reread`): two texts that differ by a separator at the
    /// end are one directory, and a link to the handed directory is another.
    fn refuses(&self, config: &Config) -> Option<String> {
        let (named, held) = if self.state != config.state {
            let (named, held) = (escaped_path(&config.state), escaped_path(&self.state));
            (
                format!("the state directory \"{named}\""),
                format!("\"{held}\""),
            )
        } else if self.host != config.host {
            let (named, held) = (config.host.get(), self.host.get());
            (format!("the host {named}"), format!("the host {held}"))
        } else if self.attachment != config.attachment {
            let (named, held) = (config.attachment.as_str(), self.attachment.as_str());
            (
                format!("the instance {named} for its own host"),
                format!("the instance {held}"),
            )
        } else if self.owners != config.owners {
            let (named, held) = (config.owners, self.owners);
            (
                format!("a drive of {named} owners"),
                format!("a drive of {held}"),
            )
        } else {
            return None;
        };
        Some(format!(
            "the configuration is refused: it names {named}, and the supervisor that started this run \
             was started over {held}: the file changed under a running unit, and a unit is stopped \
             before its configuration is changed"
        ))
    }

    /// The refusal of mappings that record `volume` where that is another volume than the handed one,
    /// with both named.
    fn refuses_volume(&self, volume: &str) -> Option<String> {
        (self.volume.as_str() != volume).then(|| {
            format!(
                "the mappings are refused: they record the volume {volume}, and the supervisor that \
                 started this run was started over the volume {}: the volume was bound anew under a \
                 running unit, and a unit is stopped before its volume is bound",
                self.volume.as_str()
            )
        })
    }

    /// The five values from the ten words a supervisor writes for them, in their one order: `--state`,
    /// `--volume`, `--host`, `--attachment` and `--owners`, each ahead of its value. `None` for words of
    /// another form, a value that its type does not take among them.
    fn read(words: &[OsString]) -> Option<Self> {
        let [s, state, v, volume, h, host, a, attachment, o, owners] = words else {
            return None;
        };
        let flags = [
            (s, "--state"),
            (v, "--volume"),
            (h, "--host"),
            (a, "--attachment"),
            (o, "--owners"),
        ];
        if flags.into_iter().any(|(word, flag)| word != flag) {
            return None;
        }
        Some(Self {
            state: PathBuf::from(state),
            volume: VolumeId::new(volume.to_str()?)?,
            host: records::Host::new(host.to_str()?.parse().ok()?)?,
            attachment: InstanceId::new(attachment.to_str()?)?,
            owners: owners.to_str()?.parse().ok()?,
        })
    }

    /// The ten words [`read`](Self::read) reads back.
    fn written(&self) -> [OsString; 10] {
        [
            "--state".into(),
            self.state.as_os_str().to_owned(),
            "--volume".into(),
            self.volume.as_str().into(),
            "--host".into(),
            self.host.get().to_string().into(),
            "--attachment".into(),
            self.attachment.as_str().into(),
            "--owners".into(),
            self.owners.to_string().into(),
        ]
    }
}

/// The words behind `run`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Words {
    pub(crate) config: PathBuf,
    pub(crate) incarnation: Incarnation,
    pub(crate) ended: Option<Label>,
    pub(crate) unsettled: bool,
    /// What the supervisor that started the run was started over, which it hands each child it starts
    /// (HELD-TO-ITS-SUPERVISOR); `None` for a run that no supervisor started.
    pub(crate) handed: Option<Handed>,
}

impl Words {
    pub(crate) fn read(words: &[OsString]) -> Option<Self> {
        // The five values a supervisor hands its child stand behind the one form, whole or not at all.
        let (words, handed) = match words.len().checked_sub(10) {
            Some(one) if words[one] == "--state" => {
                let (words, handed) = words.split_at(one);
                (words, Some(Handed::read(handed)?))
            }
            _ => (words, None),
        };
        let [
            config,
            file,
            incarnation,
            number,
            ended,
            label,
            takeover,
            state,
        ] = words
        else {
            return None;
        };
        let flags = [(config, "--config"), (incarnation, "--incarnation")];
        let flags = flags
            .into_iter()
            .chain([(ended, "--ended"), (takeover, "--takeover")]);
        if flags.into_iter().any(|(word, flag)| word != flag) {
            return None;
        }
        let number: u64 = number.to_str()?.parse().ok()?;
        let (label, state) = (label.to_str()?, state.to_str()?);
        let (_, ended) = LABELS.iter().find(|(word, _)| *word == label)?;
        let (_, unsettled) = TAKEOVERS.iter().find(|(word, _)| *word == state)?;
        Some(Self {
            config: PathBuf::from(file),
            incarnation: Incarnation::new(number)?,
            ended: *ended,
            unsettled: *unsettled,
            handed,
        })
    }

    /// The command line of these words behind the binary's name, `run` first: the words [`read`](Self::read)
    /// reads back, with the label by its word of [`LABELS`], and behind them, where a supervisor hands the
    /// run what it was started over, the ten words of those five values (`Handed::written`).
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
            "--takeover".into(),
            takeover_word(self.unsettled).into(),
        ];
        if let Some(handed) = &self.handed {
            words.extend(handed.written());
        }
        words
    }

    /// The words of a start with the status descriptor a supervisor named behind them: the one form that
    /// [`read`](Self::read) reads, alone or with `--status-fd D` as its last two words, where `D` is the
    /// number under which the supervisor left the write end of its status pipe open. `None` for every
    /// other command line, a `D` that is no number of a descriptor's type among them.
    pub(crate) fn relayed(words: &[OsString]) -> Option<(Self, Option<RawFd>)> {
        let (words, status) = match words {
            [words @ .., flag, number] if flag == "--status-fd" => {
                (words, Some(number.to_str()?.parse().ok()?))
            }
            words => (words, None),
        };
        Some((Self::read(words)?, status))
    }

    /// [`written`](Self::written) with the words that name the status descriptor `status` behind it: the
    /// command line [`relayed`](Self::relayed) reads back. The supervisor starts each incarnation with it.
    pub(crate) fn written_for(&self, status: RawFd) -> Vec<OsString> {
        let mut words = self.written();
        words.extend(["--status-fd".into(), status.to_string().into()]);
        words
    }
}

/// The question whether this binary was built on the host that runs it.
pub(crate) type Built = dyn Fn(&Host) -> Result<BuiltHere, BuiltElsewhere>;

pub(crate) type Entered<'a> =
    dyn Fn(&Config, &Path, (u64, u64, usize), (CpuSet, u32)) -> Result<Seated, String> + 'a;

/// What one run reads and writes beside its files and devices: the host, the read of the host's instance and
/// boot, its metadata, the one sample of its thread's CPUs, the open of the store the configuration names,
/// the stream that takes the lines of a run that ends ahead of its handoffs, and the maker of the two
/// handoffs. The process's own invocation gives the reader the binder stamps its record by
/// (`Host::shown_instance_and_boot`) as the read of the pair, the plan's own sample
/// (`plan::recovery_cpus`) as the sample, and the open of the configuration's table (`table::opened`) as
/// the open of the store ([`on`], [`invoked`]). The start judges the mark against the boot of
/// that pair and holds the mappings to the pair itself, ahead of the assignment's admission and of the
/// bring-up. Each of those two reads the host again for itself, by the same reader: the admission to hold
/// the assignment and the mappings to the running instance and boot, and the bring-up for its own check of
/// the inventory.
pub(crate) struct Start<'a, S> {
    pub(crate) host: &'a Host,
    /// The host's answer to whether this binary was built on it (`BuiltHere::ask`).
    pub(crate) built: &'a Built,
    pub(crate) identity: &'a dyn Fn() -> Option<(String, String)>,
    pub(crate) metadata: &'a dyn Metadata,
    pub(crate) cpus: &'a dyn Fn() -> Result<(CpuSet, u32), String>,
    /// `mapped` reads the NVMe binding from the mappings file under `config.state`.
    pub(crate) mapped: &'a dyn Fn(&Config) -> Result<NvmeBinding, String>,
    /// `store` opens the store `config` names, once a run, ahead of the plan.
    pub(crate) store: &'a dyn Fn(&Config) -> Result<S, String>,
    /// `memory` returns the host's available memory in bytes or an error message (BUDGETS-HELD).
    pub(crate) memory: &'a dyn Fn() -> Result<u64, String>,
    /// `entered` records the owner's byte budget under its configuration path in the host's table of owner
    /// budgets, or returns the refusal message.
    pub(crate) entered: &'a Entered<'a>,
    pub(crate) posture: &'a dyn Fn() -> DmaObserved,
    /// `locks` is the directory of the host's table of owner budgets.
    pub(crate) locks: &'a Path,
    pub(crate) err: &'a mut dyn Write,
    pub(crate) lines: &'a dyn Fn(usize) -> io::Result<Lines>,
    pub(crate) rings: &'a dyn Fn() -> Result<(), String>,
    /// `gate` answers whether this build serves the mapped drive for several owners.
    pub(crate) gate: &'a dyn Fn(&NvmeBinding) -> Result<(), String>,
}

/// The process's own invocation, whose words behind its name are `words`: the status of `run`, or `None`
/// where the first word is another. The binary's entry has set the write signals ignored ahead of it. The
/// run takes standard error unlocked, so each line locks the stream for its own write alone: a thread that
/// is asked to contain the process while the run's thread stands inside the bring-up can write its cause
/// (`hold`).
///
/// The run stands under the process's quiet panic hook (`lines::quiet_panics`). A panic that no boundary of
/// the run took comes back here as an unwind, behind the drop of what the run held: its text is written
/// then, and the unwind goes on.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let (word, words) = words.split_first()?;
    if word != "run" {
        return None;
    }
    quiet_panics();
    let host = Host::system();
    let run = || {
        let locks = Path::new(DEVICE_LOCKS);
        let asked = (&host, &BuiltHere::ask as &Built);
        let store = &crate::table::opened;
        on(
            asked,
            locks,
            words,
            &mut io::stderr(),
            &Lines::standard,
            store,
        )
    };
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok(status) => Some(status),
        Err(unwound) => {
            if let Some(panicked) = kept_panic() {
                let _ = writeln!(io::stderr(), "kestrike-owner: run: {panicked}");
            }
            resume_unwind(unwound)
        }
    }
}

/// Whether an assignment of `content` lets this build bring its volume up (ORDER). A bring-up formats a
/// medium that reads unformatted whatever the assignment says, and this build brings a volume up to no
/// expected content, so a start takes only an assignment that permits a format, as the lab's `init` writes
/// it.
///
/// # Errors
///
/// The refusal's words, for an assignment that expects the content of an incarnation.
pub(crate) fn permits_format(content: Content) -> Result<(), String> {
    match content {
        Content::Format => Ok(()),
        Content::Incarnation(root) => Err(format!(
            "it expects the content of incarnation {root} and gives no permission to format; this build \
             brings a volume up to no expected content"
        )),
    }
}

/// The run of `words` on `host`, with the lines of an end ahead of its handoffs on `err`, its handoffs
/// made by `lines` and its store opened by `store`, which the process's own invocation gives as the open
/// of the configuration's table. The host's instance and boot are read by the reader the binder stamps its record by
/// (`Host::shown_instance_and_boot`), which takes a text for the kernel's only where no mount covers it. A
/// reader that reads past a mount could show the running boot's mark as another boot's, and the admission
/// would then remove a mark it is to refuse over.
pub(crate) fn on<S: Store + Send>(
    (host, built): (&Host, &Built),
    locks: &Path,
    words: &[OsString],
    err: &mut dyn Write,
    lines: &dyn Fn(usize) -> io::Result<Lines>,
    store: &dyn Fn(&Config) -> Result<S, String>,
) -> u8 {
    let entry = OnceCell::new();
    let start = Start {
        host,
        locks,
        built,
        identity: &|| host.shown_instance_and_boot(),
        metadata: &crate::lab::Service,
        cpus: &plan::recovery_cpus,
        mapped: &|config| mapped(&config.state),
        store,
        memory: &|| host.available_memory().map_err(|error| error.to_string()),
        entered: &|config, owner, (budgets, arena, checks), (mut permitted, standing)| {
            permitted.insert(standing as usize);
            let permitted: Vec<u32> = permitted.cpus().map(|cpu| cpu as u32).collect();
            let mapped = Mappings::ruled_at(&config.state).ok();
            let controller = mapped.and_then(|mappings| mappings.nvme);
            let controller = controller.map(|nvme| nvme.bdf);
            let seating = Seating {
                permitted: &permitted,
                standing,
                controller: controller.as_deref(),
                arena,
                checks,
                bind: &bound,
            };
            let made = OwnerBudgets::enter(host, locks, owner, budgets, &seating);
            let made = made.map_err(|refused| refused.to_string())?;
            let seated = Seated::of(made.seat())?;
            let kept = entry.set(made);
            kept.map_err(|_| "the run holds an entry of the host's table".to_owned())?;
            Ok(seated)
        },
        posture: &DmaObserved::of_host,
        err,
        lines,
        rings: &kestrike::native::rings_kept,
        gate: &several::gated,
    };
    start.run(words)
}

/// Holds a start over `state` that no supervisor made to the rule a supervisor's start keeps (RESET-AHEAD
/// of the supervisor's shell), under the supervisor's lock of the state directory, which it takes without
/// waiting (`alone`): the hold of that lock, or the end and the line of a run that starts nothing. Where
/// a supervisor holds the lock, the run is refused at once, with nothing read: that supervisor's record
/// can gain an end behind any read. Where the record, read under the lock by the one read that admits
/// a start, shows a child's exit with the status of a cycle's end as its newest end, which a `reset`
/// empties, the run ends with that status. A state directory with no record, a record with no whole end
/// and one whose newest end is any other exit or a signal's hold no start. A record that does not read,
/// one that another user owns or can write among them, ends the start short: nothing then shows that
/// the cycle it would serve in is open. The caller keeps the hold until it has the owner lock, so no
/// supervisor's child ends between the read and that lock.
fn unreset(state: &Path) -> Result<Alone, (End, String)> {
    let (held, ended) = match alone(state) {
        Ok(Some(read)) => read,
        Ok(None) => {
            let line = "refused: a supervisor holds the state directory's lock, and a run that no \
                        supervisor started starts beside none";
            return Err((End::Failed, line.to_owned()));
        }
        Err(error) => {
            let line = format!("the supervisor's record: {error}");
            return Err((End::Failed, line));
        }
    };
    match ended.map(|ended| ended.waited) {
        Some(Waited::Exit(code)) if exited(code, None).reset => {
            let line = format!(
                "refused: the supervisor's record shows a child's exit with status {code} as its last \
                 end, the end of its store cycle, and no reset has emptied the record since: nothing is \
                 started, and the next start follows a reset of the state directory"
            );
            Err((End::Cycle, line))
        }
        _ => Ok(held),
    }
}

pub(crate) fn mapped(state: &Path) -> Result<NvmeBinding, String> {
    mapped_on(state, None)
}

/// The volume of the mappings of `state`, with the mappings held to the instance and the boot of `pair`
/// where it gives them (`Mappings::check_current`), under the words a start refuses such mappings by.
pub(crate) fn mapped_on(state: &Path, pair: Option<(&str, &str)>) -> Result<NvmeBinding, String> {
    let mappings = Mappings::ruled_at(state);
    let mappings = mappings.map_err(|error| format!("the mappings: {error:?}"))?;
    if let Some((instance, boot)) = pair {
        let current = mappings.check_current(instance, boot);
        current.map_err(|other| {
            format!("the mappings are not this host's from this boot: {other:?}")
        })?;
    }
    (mappings.nvme).ok_or_else(|| "the mappings record no volume".to_owned())
}

#[derive(Debug, Clone)]
pub(crate) struct Seated {
    pub(crate) processor: u32,
    pub(crate) node: Option<u32>,
    pub(crate) recovery: CpuSet,
    pub(crate) checks: Vec<usize>,
    pub(crate) shares: Option<String>,
    pub(crate) said: Vec<String>,
}

impl Seated {
    fn of(seat: &Seat) -> Result<Self, String> {
        let recovery: Vec<usize> = seat.recovery().iter().map(|cpu| *cpu as usize).collect();
        let recovery = CpuSet::from_cpus(&recovery);
        Ok(Self {
            processor: seat.processor(),
            node: seat.node(),
            recovery: recovery.ok_or("a recovery CPU is beyond the affinity mask")?,
            checks: seat.checks().iter().map(|cpu| *cpu as usize).collect(),
            shares: seat.shares().map(str::to_owned),
            said: seat.said().to_vec(),
        })
    }
}

pub(crate) fn bound(processor: u32) -> io::Result<Option<io::Error>> {
    let one = CpuSet::from_cpus(&[processor as usize]);
    let one = one.ok_or_else(|| io::Error::other("the CPU is beyond the affinity mask"))?;
    one.seat_current()
}

/// `Unheld` identifies why an owner fails the startup memory check (BUDGETS-HELD).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unheld {
    /// The reading failed; the field holds the error message.
    Unread(String),
    /// The host reports `available` bytes, fewer than the `budgets` bytes one owner needs.
    Short { available: u64, budgets: u64 },
}

impl Display for Unheld {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unread(failed) => {
                write!(f, "the host's available memory does not read: {failed}")
            }
            Self::Short { available, budgets } => write!(
                f,
                "the host reports {available} bytes of memory available, fewer than the {budgets} bytes the \
                 plan's budgets admit to one owner"
            ),
        }
    }
}

/// `held` checks the host's available memory against the budgets of a single owner (BUDGETS-HELD).
pub(crate) fn held(reading: Result<u64, String>, budgets: u64) -> Result<(), Unheld> {
    match reading {
        Err(failed) => Err(Unheld::Unread(failed)),
        Ok(available) if available < budgets => Err(Unheld::Short { available, budgets }),
        Ok(_) => Ok(()),
    }
}

pub(crate) fn left(ends: bool, up: impl FnOnce() -> Ended<Outcome, String>) -> Laid {
    let ended = match catch_unwind(AssertUnwindSafe(up)) {
        Ok(ended) => ended,
        Err(unwound) => {
            // The payload is neither read nor dropped: its drop is code of the frame that unwound.
            std::mem::forget(unwound);
            let why = "the dataplane's start, the incarnation behind it or its release unwound, and no whole \
                       release is proven; a device may be left in reach of memory";
            return match ends {
                true => Custody::Left(((End::Left, format!("{why}; {LEFT}")), true)),
                false => Custody::Kept(why.to_owned()),
            };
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
    let (end, mut line) = match ended.body {
        Err(refused) => (
            End::Failed,
            format!("the dataplane did not start: {refused:?}"),
        ),
        Ok(outcome) => closed(outcome),
    };
    line.push_str(&release);
    let reached = "a device is left in reach of memory";
    let reset = match end {
        End::Cycle => "no start follows until an operator has made the reset; ",
        _ => "",
    };
    match (reach, ends) {
        (true, true) => Custody::Left(((end, format!("{line}; {reached}; {reset}{LEFT}")), held)),
        (true, false) => Custody::Kept(format!("{line}; {reached}")),
        (false, _) => Custody::Released(((end, line), held)),
    }
}

/// Runs `up`, the start's steps under the mark and the bring-up with its release, under the rule of the
/// boot's mark (MARK-BEFORE-MEMORY), in the boot whose id reads `boot`, on a host that is `listed` by
/// `DmaObserved::listed`. Returns what `up` left, and beside a release the refusal of a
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
    bind::guarded(lock, boot, listed, up).map_err(|refused| {
        let end = match refused {
            Unguarded::Marked(_) => End::Marked,
            Unguarded::Unlaid(_) => End::Failed,
        };
        (end, refused.to_string())
    })
}

pub(crate) fn qualified(
    assignment: &AuthenticatedAssignment,
    here: BuiltHere,
) -> (LabQualification, HostGate, StandbyGate) {
    let qualification = LabQualification::new(assignment, here);
    let (gate, standby) = (
        HostGate::lab(&qualification),
        StandbyGate::lab(&qualification),
    );
    (qualification, gate, standby)
}

/// The custody that a start's steps left, with its end, its line and whether its release was held.
type Laid = Custody<((End, String), bool)>;

pub(crate) fn held_under(
    lock: &mut OwnerLock,
    boot: Option<&str>,
    listed: bool,
    pool: &Path,
    up: impl FnOnce(&mut OwnerLock, Option<Arc<HeldStart>>) -> Laid,
) -> Result<(Laid, Option<BootMarkRefusal>), (End, String)> {
    guarded(lock, boot, listed, |lock| {
        match listed.then(|| lock.held_start(pool)).transpose() {
            Ok(files) => up(lock, files.map(Arc::new)),
            Err(error) => {
                let line = format!(
                    "the state directory's name under the hugepage pool {}: {error}",
                    pool.display()
                );
                Custody::Released(((End::Failed, line), false))
            }
        }
    })
}

/// Ends a run behind its handoffs (DRAINED): offers the text of a panic the process kept, where one stands,
/// and then `line` as the run's last line, ends standard output's handoff and then standard error's behind
/// their bounded waits, with one more line on standard error where a line was not written whole
/// (`Lines::finish`), and returns the status of the end as the one rule for an unwritten line reads it from
/// the end and the tallies (`lines::written`).
pub(crate) fn finished(end: End, line: impl Display, lines: Lines) -> u8 {
    if let Some(panicked) = kept_panic() {
        lines.say(panicked);
    }
    lines.say(line);
    written(end, lines.finish()).status()
}

/// What a start came to: its end, its line, and whether a device of it was not shown stopped.
pub(crate) type Came = (End, String, bool);

/// Reads what [`guarded`] gave back. The owner lock ends with the process where a release was held or a device was left.
pub(crate) fn settled(
    ended: Result<(Laid, Option<BootMarkRefusal>), (End, String)>,
    lock: OwnerLock,
) -> Came {
    match ended {
        Ok((Custody::Released(((end, mut line), held)), unlifted)) => {
            if held {
                std::mem::forget(lock);
            }
            if let Some(unlifted) = unlifted {
                line.push_str(&format!("; {unlifted}"));
            }
            (end, line, false)
        }
        Ok((Custody::Left(((end, line), _)), _)) => {
            std::mem::forget(lock);
            (end, line, true)
        }
        Ok((Custody::Kept(why), _)) => Unproven::Parks.hold(&why),
        Err((end, line)) => (end, line, false),
    }
}

/// [`finished`], and behind it the end of the process where the start left a device: its files and its mark stand for
/// the next start's proofs, and no destructor runs over them.
pub(crate) fn over((end, line, left): Came, lines: Lines) -> u8 {
    let status = finished(end, line, lines);
    if left {
        leave(status);
    }
    status
}

/// What a start built ahead of its first lock, store, device or port.
#[derive(Clone, Copy)]
struct Planned<'p> {
    here: BuiltHere,
    words: &'p Words,
    config: &'p Config,
    keys: &'p PrincipalKeys,
    plan: &'p Plan,
    /// Startup proceeds only if the binding read under the owner lock matches the binding used to build `plan`.
    mapped: &'p NvmeBinding,
    storage: &'p Storage<LinuxPlatform>,
    /// The endpoint's caps, which the plan gave over `storage`.
    caps: OwnerConfig,
    /// The recovery CPUs and the owner's CPU they leave out.
    cpus: (CpuSet, u32),
    /// The stop guard, which stands until the run's last line is drained.
    stop: &'p LabStop,
    /// The write end of the supervisor's status pipe, where the command line named one.
    status: Option<&'p File>,
    /// The supervisor's lock of the state directory, which a run that no supervisor started holds from
    /// ahead of its read of the record to its owner lock (`unreset`); empty for a supervised run.
    alone: &'p Cell<Option<Alone>>,
    ahead: &'p MarkAhead,
}

impl<S: Store + Send> Start<'_, S> {
    /// Prints `line` for a run that ended ahead of its handoffs and returns the status of `end`. A stream that
    /// refuses the line changes no status.
    fn ended(&mut self, end: End, line: impl Display) -> u8 {
        let _ = writeln!(self.err, "kestrike-owner: run: {line}");
        end.status()
    }

    /// The NVMe binding that the mappings of the state directory of `config` record, held to the volume
    /// that the run's supervisor was started over where it handed one (HELD-TO-ITS-SUPERVISOR): mappings
    /// that record another volume end the run with one line that names both and the status of a refusal,
    /// ahead of the store's open and of the owner lock. Mappings that do not read, or that record no
    /// volume, end it with the status of a start that ended short, as for every run.
    fn mapped_as_handed(
        &mut self,
        config: &Config,
        handed: Option<&Handed>,
    ) -> Result<NvmeBinding, u8> {
        let mapped = match (self.mapped)(config) {
            Ok(entry) => entry,
            Err(failed) => return Err(self.ended(End::Failed, failed)),
        };
        match handed.and_then(|handed| handed.refuses_volume(&mapped.volume)) {
            Some(refused) => Err(self.ended(End::Refused, refused)),
            None => Ok(mapped),
        }
    }

    /// Returns the mapped NVMe binding, held to the volume the run was handed where a supervisor handed
    /// one (`mapped_as_handed`), the plan built for that binding and the store the plan's layout
    /// was read from: the store is opened here, once a run, and sent one read of the volume's record
    /// (`lab_layout`). A store that does not open or answer ends the run with one line and the status of a
    /// start that ended short, behind which a supervisor starts the next, and so does a value under the
    /// volume's key that does not decode as a volume's record or that names another volume. A store that holds no record of
    /// the volume ends it with one line and the status of a refusal: the layout is a value the start is
    /// planned from, no restart writes it, and a supervisor starts no child behind it.
    pub(crate) fn plan(
        &mut self,
        config: &Config,
        recovery: CpuSet,
        handed: Option<&Handed>,
    ) -> Result<(NvmeBinding, Plan, S), u8> {
        let mapped = self.mapped_as_handed(config, handed)?;
        let mut store = match (self.store)(config) {
            Ok(store) => store,
            Err(failed) => return Err(self.ended(End::Failed, failed)),
        };
        let planned = match lab_layout(&mut store, &mapped) {
            Ok(Some(layout)) => Plan::recorded(config, recovery, Some(&mapped), &layout),
            Ok(None) => {
                let unseeded = format!(
                    "the table {} holds no record of the volume {}: a cycle starts with `reset --config \
                     FILE fresh` on the host that is to own the shard",
                    config.table, mapped.volume
                );
                return Err(self.ended(End::Refused, unseeded));
            }
            Err(failed) => return Err(self.ended(End::Failed, failed)),
        };
        match planned {
            Ok(plan) => Ok((mapped, plan, store)),
            Err(refused) => {
                let line = format!(
                    "the configuration is refused for the mapped {} device {}: {refused}",
                    mapped.kind, mapped.bdf
                );
                Err(self.ended(End::Refused, line))
            }
        }
    }

    /// `of_ranges` reports the process cost on standard error before calling [`readied`].
    fn of_ranges(
        &mut self,
        (words, keys, status): (&Words, &PrincipalKeys, Option<&File>),
        config: &Config,
        (here, (others, standing)): (BuiltHere, (CpuSet, u32)),
        alone: &Cell<Option<Alone>>,
    ) -> u8 {
        let mapped = match self.mapped_as_handed(config, words.handed.as_ref()) {
            Ok(entry) => entry,
            Err(status) => return status,
        };
        let several = match several::road(config, others, &mapped) {
            Ok(Road::Ranges(several)) => several,
            Ok(Road::Whole) => {
                return self.ended(End::Failed, "the configuration names one owner");
            }
            Err(Unplanned { owner, refused }) => {
                let line = format!(
                    "the configuration is refused for owner {owner} of the mapped {} device {}: {refused}",
                    mapped.kind, mapped.bdf
                );
                return self.ended(End::Refused, line);
            }
        };
        let cost = match several.cost() {
            Ok(cost) => cost,
            Err(unfit) => return self.ended(End::Failed, unfit),
        };
        let _ = writeln!(
            self.err,
            "kestrike-owner: run: {} owners of the mapped {} device {} take {} bytes of arena on {} hugepages \
             of 2 MiB, {} bytes of budgets, {} blocks of delta region, {} units a capture pass and {} \
             processors",
            cost.owners,
            mapped.kind,
            mapped.bdf,
            cost.arenas(),
            cost.hugepages(),
            cost.memory(),
            cost.journals(),
            cost.passes(),
            cost.processors()
        );
        let permitted: Vec<u32> = others.cpus().map(|cpu| cpu as u32).collect();
        let seating = Seating {
            permitted: &permitted,
            standing,
            controller: Some(mapped.bdf.as_str()),
            arena: 0,
            checks: 0,
            bind: &bound,
        };
        let identity = (self.identity)();
        let shown = identity.as_ref();
        let shown = shown.map(|(instance, boot)| (instance.as_str(), boot.as_str()));
        let first = several.owners().first();
        let pool = first.map_or(Path::new(""), |owner| owner.plan.dataplane().hugepage_dir);
        let (host, state) = (self.host, config.state.as_path());
        let (rings, gate) = ((self.rings)(), (self.gate)(&mapped));
        if rings.is_ok()
            && gate.is_ok()
            && let Err(refused) = time_namespace::check(&Source::host())
        {
            let line = format!("the time namespace is refused: {refused}");
            return self.ended(End::Failed, line);
        }
        let stop = match LabStop::install() {
            Ok(stop) => stop,
            Err(error) => return self.ended(End::Failed, format!("the stop signals: {error}")),
        };
        let site = Site {
            host,
            root: state,
            mapped: &mapped,
            locks: self.locks,
            seating,
            pool,
            shown,
            observed: (self.posture)(),
            rings,
            gate,
        };
        let counted = Cell::new(false);
        let ready = readied(&several, site, |lock| {
            // The root's owner lock is held: a run that no supervisor started gives the supervisor's back.
            drop(alone.take());
            quiet_boot(host, lock, shown, &MarkAhead::Untaken, pool)?;
            counted.set(true);
            Ok(())
        });
        let ready = match ready {
            Ok(ready) => ready,
            Err(Unreadied::Refused(line)) => return self.ended(End::Refused, line),
            Err(Unreadied::Marked(line)) => return self.ended(End::Marked, line),
            Err(Unreadied::Failed(mut line)) => {
                if counted.get() && permitted.len() < cost.processors() {
                    line.push_str(&format!(
                        "; the thread that holds the drive takes processor {standing} for itself, so this start \
                         asks {} permitted processors",
                        cost.processors().saturating_add(1)
                    ));
                }
                return self.ended(End::Failed, line);
            }
        };
        if stop.flag().load(Ordering::Acquire) {
            let why = "a stop was asked ahead of the first device".to_owned();
            let (end, line) = undone(End::Stopped, why, &ready.undone());
            return self.ended(end, line);
        }
        let _seat = match self.drive_seat(&words.config, standing, &permitted) {
            Ok(seat) => seat,
            Err(why) => {
                let (end, line) = given_back(ready, why);
                return self.ended(end, line);
            }
        };
        let _ = writeln!(
            self.err,
            "kestrike-owner: run: the thread that holds the drive takes processor {standing}, and the threads of \
             this run's lines share it"
        );
        let lines = match (self.lines)(several.owners().len().saturating_add(1)) {
            Ok(lines) => lines,
            Err(error) => {
                let (end, line) = given_back(ready, format!("the output streams: {error}"));
                return self.ended(end, line);
            }
        };
        let composed = Composed {
            here,
            host,
            metadata: self.metadata,
            locks: self.locks,
            keys,
            several: &several,
            controller: mapped.bdf.as_str(),
            permitted: &permitted,
            standing,
            stop: stop.flag(),
            status,
            words,
            lines: &lines,
        };
        let (end, line) = composed.run(ready);
        let status = finished(end, line, lines);
        drop(stop);
        status
    }

    fn drive_seat(
        &self,
        name: &Path,
        standing: u32,
        permitted: &[u32],
    ) -> Result<OwnerBudgets, String> {
        let node = node_of(self.host, standing);
        let near = permitted
            .iter()
            .find(|other| node_of(self.host, **other) == node);
        let beside = near.or(permitted.first()).copied();
        let pair: Vec<u32> = [standing].into_iter().chain(beside).collect();
        let bind = |processor: u32| match processor == standing {
            true => bound(processor),
            false => Err(io::Error::other(format!(
                "a running owner of the host holds processor {standing}, on which this run stands"
            ))),
        };
        let seating = Seating {
            permitted: &pair,
            standing,
            controller: None,
            arena: 0,
            checks: 0,
            bind: &bind,
        };
        let entered = OwnerBudgets::enter(self.host, self.locks, name, HOLDER_BYTES, &seating);
        entered.map_err(|refused| {
            format!("the thread that holds the drive has no processor of its own: {refused}")
        })
    }

    /// Runs the command line `words` to the run's status (REFUSE-BEFORE-ACCESS, DRAINED).
    pub(crate) fn run(mut self, words: &[OsString]) -> u8 {
        let Some((words, status)) = Words::relayed(words) else {
            let _ = writeln!(self.err, "kestrike-owner: {}", usage());
            return End::Refused.status();
        };
        // The status descriptor is the supervisor's word, as the command line is: a number that names no
        // write end of a status pipe refuses the run.
        let status = match status.map(frames::sink).transpose() {
            Ok(status) => status,
            Err(refused) => {
                let line = format!("the status descriptor is refused: {refused}");
                return self.ended(End::Refused, line);
            }
        };
        let config = match lab_provision(&words.config, self.host) {
            Ok((_, config)) => config,
            Err(refused) => {
                let line = format!("the configuration is refused: {refused}");
                return self.ended(End::Refused, line);
            }
        };
        // A child and its supervisor are of one form: a status descriptor and the five handed values
        // stand together or not at all (HELD-TO-ITS-SUPERVISOR).
        if status.is_some() != words.handed.is_some() {
            let line = match status {
                Some(_) => {
                    "refused: this run names a status descriptor and none of the values a supervisor \
                     hands its child: a supervisor of another build started it, and a unit is restarted \
                     behind a replaced executable"
                }
                None => {
                    "refused: this run names the values a supervisor hands its child and no status \
                     descriptor: a supervisor hands both"
                }
            };
            return self.ended(End::Refused, line);
        }
        // HELD-TO-ITS-SUPERVISOR: this load names the values the supervisor holds, the state directory
        // first, or nothing of its directory is read past the admission of the configuration's places.
        let moved = words.handed.as_ref();
        if let Some(refused) = moved.and_then(|handed| handed.refuses(&config)) {
            return self.ended(End::Refused, refused);
        }
        // A run that names no status descriptor was started by no supervisor, so nothing read the record
        // for it: it holds its own start to a reset, under the supervisor's lock, which it keeps to its
        // owner lock.
        let alone = match status {
            Some(_) => None,
            None => match unreset(&config.state) {
                Ok(held) => Some(held),
                Err((end, line)) => return self.ended(end, line),
            },
        };
        let alone = Cell::new(alone);
        let keys = match PrincipalKeys::of(&config) {
            Ok(keys) => keys,
            Err(refused) => {
                let line = format!("the key file is refused: {refused:?}");
                return self.ended(End::Refused, line);
            }
        };
        // BUILT-HERE stands ahead of every lock and device. The status keeps a supervisor from a next child.
        let here = match (self.built)(self.host) {
            Ok(here) => here,
            Err(refused) => return self.ended(End::Refused, refused.to_string()),
        };
        let cpus = match (self.cpus)() {
            Ok(sampled) => sampled,
            Err(failed) => return self.ended(End::Failed, failed),
        };
        if config.owners != kestrike::host::config::OWNERS {
            return self.of_ranges(
                (&words, &keys, status.as_ref()),
                &config,
                (here, cpus),
                &alone,
            );
        }
        let (mapped, plan, store) = match self.plan(&config, cpus.0, words.handed.as_ref()) {
            Ok(planned) => planned,
            Err(status) => return status,
        };
        if let Err(refused) = time_namespace::check(&Source::host()) {
            let line = format!("the time namespace is refused: {refused}");
            return self.ended(End::Failed, line);
        }
        // BUDGETS-HELD: storage initialization makes the first budgeted allocation.
        if let Err(unheld) = held((self.memory)(), plan.budgets()) {
            return self.ended(End::Failed, unheld);
        }
        let arena = match plan.backing() {
            Ok(arena) => arena,
            Err(refused) => return self.ended(End::Failed, refused),
        };
        let sums = (plan.budgets(), arena, plan.body_checkers());
        let entered = (self.entered)(&config, words.config.as_path(), sums, cpus);
        let seated = match entered {
            Ok(seated) => seated,
            Err(refused) => return self.ended(End::Failed, refused),
        };
        for line in &seated.said {
            let _ = writeln!(self.err, "kestrike-owner: run: {line}");
        }
        if let Some(places) = plan.kept_tails() {
            let line = kept_places(places, plan.every_place());
            let _ = writeln!(self.err, "kestrike-owner: run: {line}");
        }
        if let Some(line) = plan.region_line() {
            let _ = writeln!(self.err, "kestrike-owner: run: {line}");
        }
        if let Some(places) = plan.write_places() {
            let _ = writeln!(self.err, "kestrike-owner: run: {places}");
        }
        let checks = (seated.checks.as_slice(), seated.shares.as_deref());
        let plan = match plan.seated(seated.recovery, checks, seated.node) {
            Ok(plan) => plan,
            Err(refused) => return self.ended(End::Failed, refused),
        };
        let apart = plan.body_checks_apart(seated.node, |cpu| node_of(self.host, cpu));
        if let Some(line) = apart {
            let _ = writeln!(self.err, "kestrike-owner: run: {line}");
        }
        let ahead = {
            let identity = (self.identity)();
            let shown = identity
                .as_ref()
                .map(|(instance, boot)| (instance.as_str(), boot.as_str()));
            marked_ahead(&config.state, shown)
        };
        let storage = match plan.storage(LinuxPlatform) {
            Ok(storage) => storage,
            Err(failed) => return self.ended(End::Failed, failed),
        };
        let shares: Vec<_> = (storage.huge_shares().iter())
            .map(ToString::to_string)
            .collect();
        let _ = writeln!(
            self.err,
            "kestrike-owner: run: bytes in 2 MiB pages: {}",
            shares.join(", ")
        );
        let caps = match plan.owner(&storage) {
            Ok(caps) => caps,
            Err(refused) => {
                let line = format!("the configuration is refused: {refused}");
                return self.ended(End::Refused, line);
            }
        };
        let lines = match seated
            .recovery
            .apply_current()
            .and_then(|()| (self.lines)(1))
        {
            Ok(lines) => lines,
            Err(error) => return self.ended(End::Failed, format!("the output streams: {error}")),
        };
        if let Err(error) = bound(seated.processor) {
            let line = format!("the bind to the owner's CPU {}: {error}", seated.processor);
            return finished(End::Failed, line, lines);
        }
        // The guard stands ahead of the first custody of a device and until the run's last line is drained.
        let stop = match LabStop::install() {
            Ok(stop) => stop,
            Err(error) => {
                return finished(End::Failed, format!("the stop signals: {error}"), lines);
            }
        };
        let planned = Planned {
            here,
            words: &words,
            config: &config,
            keys: &keys,
            plan: &plan,
            mapped: &mapped,
            storage: &storage,
            caps,
            cpus: (seated.recovery, seated.processor),
            stop: &stop,
            status: status.as_ref(),
            alone: &alone,
            ahead: &ahead,
        };
        let status = over(self.started(&planned, store, &lines), lines);
        drop(stop);
        status
    }

    fn started(&self, planned: &Planned<'_>, store: S, lines: &Lines) -> Came {
        let Planned {
            here,
            words,
            config,
            keys,
            plan,
            mapped,
            storage,
            caps,
            cpus: (cpus, _),
            stop,
            status,
            alone,
            ahead,
        } = *planned;
        let failed = |what: String| (End::Failed, what, false);
        let dataplane = plan.dataplane();
        let mut lock = match OwnerLock::acquire(&config.state) {
            Ok(lock) => lock,
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                return failed("refused: the state directory's lock is held".to_owned());
            }
            Err(error) => return failed(format!("the state directory's lock: {error}")),
        };
        // The owner lock is held: a run that no supervisor started gives the supervisor's lock back.
        drop(alone.take());
        let identity = (self.identity)();
        let boot = identity.as_ref().map(|(_, boot)| boot.as_str());
        let (host, metadata) = (self.host, self.metadata);
        let shown = identity
            .as_ref()
            .map(|(instance, boot)| (instance.as_str(), boot.as_str()));
        let pool = dataplane.hugepage_dir;
        if let Err(ended) = quiet_boot(host, &lock, shown, ahead, pool) {
            return (End::Marked, ended, false);
        }
        if let Some(stands) = lock.held_note(pool) {
            lines.say(stands);
        }
        // CLOCKS-AHEAD-OF-THE-MARK: the line names the source this process loaded, ahead of the call's wait.
        // A wait for the segment's first trusted reading owns no mark of this start and holds no dataplane
        // device, no arena and no port; the first reader's descriptors of the segment and of the marker device
        // stay open beside it.
        lines.say(format_args!(
            "store_call_us={}: each request of the store session takes at least that long",
            config.store_call_us
        ));
        lines.say(match config.clock {
            ClockSource::Segment => "the clock source this start loaded: segment",
            ClockSource::Fixture => "the clock source this start loaded: fixture",
        });
        let paths = (Path::new(DEFAULT_SEGMENT), Path::new(DEFAULT_MARKER));
        let clocks = match clocks(config.clock, paths, &plan::CLOCK, stop.flag()) {
            Ok(clocks) => clocks,
            Err(refused) => return failed(format!("the clock's reader is refused: {refused:?}")),
        };
        let observed = (self.posture)();
        // The steps under the mark and the bring-up with its release, to the custody they left.
        let up = |lock: &mut OwnerLock, files: Option<Arc<HeldStart>>| {
            let short = |line: String| Custody::Released(((End::Failed, line), false));
            let mappings = match lock.mappings() {
                Ok(mappings) => mappings,
                Err(error) => return short(format!("the mappings: {error:?}")),
            };
            // The mappings are held to the pair the mark was judged against, ahead of every step below.
            let unheld = match &identity {
                Some((instance, boot)) => (mappings.check_current(instance, boot).err())
                    .map(|other| format!("the mappings are not this host's from this boot: {other:?}")),
                None => Some(
                    "the host's instance and boot cannot be read, so the mappings are held to no boot"
                        .to_owned(),
                ),
            };
            if let Some(line) = unheld {
                return short(line);
            }
            let Some(nvme) = mappings.nvme.clone() else {
                return short("the mappings record no volume".to_owned());
            };
            if nvme != *mapped {
                return short(format!(
                    "the mappings record another device entry under the owner lock than the plan was made \
                     on: {} of kind {} against {} of kind {}",
                    nvme.bdf, nvme.kind, mapped.bdf, mapped.kind
                ));
            }
            // The assignment verifies under the host key of the locked state directory, and its admission
            // holds it to the running host's instance and to the mappings' volume: the qualification is of
            // that assignment.
            let (assignment, binding) = match lock.admitted_binding(host, metadata) {
                Ok(admitted) => admitted,
                Err(error) => return short(format!("the assignment: {error:?}")),
            };
            if let Err(refused) = permits_format(assignment.fields().content) {
                return short(format!("the assignment: {refused}"));
            }
            let (qualification, gate, standby) = qualified(&assignment, here);
            let named = (
                VolumeId::new(qualification.volume()),
                InstanceId::new(qualification.instance()),
            );
            let (Some(volume), Some(instance)) = named else {
                let unnamed = "the assignment names a volume or an instance no record names";
                return short(unnamed.to_owned());
            };
            let (lock, client, (shard, swept)) =
                match lab_store(lock, &nvme, store, config.store_call_us) {
                    Ok(opened) => opened,
                    Err(refused) => return short(refused),
                };
            for removed in &swept {
                lines.say(removed.located(&config.state, KEPT_ACT));
            }
            let holder = Holder {
                volume,
                host: config.host,
                instance,
            };
            let limits = config.limits;
            let Some(inputs) = plan.inputs(shard, holder, (storage, Some(mapped))) else {
                return short("the reservation limits and the bounds disagree".to_owned());
            };
            let local = FreshRecords {
                lock,
                host,
                metadata,
                binding,
                key: Key::attachment(assignment.fields().incarnation),
            };
            let mut stage = Stage::new(host, lock, &mappings, plan.spdk(), limits);
            let mut budget = EngineBudget::new(plan.allowance());
            let ahead = NodePages::read(host);
            let page = u64::try_from(dataplane.arena.hugepage.bytes()).unwrap_or(u64::MAX);
            if let Some(files) = files.as_deref()
                && let Err(refused) = files.directory_of(page)
            {
                let _ = files.clear_behind(true);
                return short(refused);
            }
            let starved = OnceCell::new();
            let ran = Cell::new(false);
            let unproven = Unproven::of(files.is_some(), &lines.err);
            let custody = left(files.is_some(), || {
                keys.with_view(|keys| {
                    let parts = Parts {
                        gate: &gate,
                        standby,
                        config,
                        path: words.config.as_path(),
                        plan,
                        mapped: mapped.clone(),
                        owner: caps,
                        keys,
                        run: (std::process::id(), words.incarnation),
                        ended: words.ended,
                        unsettled: words.unsettled,
                        inputs,
                        client,
                        local,
                        storage,
                        clocks,
                        cpus,
                        stop: stop.flag(),
                        out: &lines.out,
                        err: &lines.err,
                        status,
                        unproven: &unproven,
                    };
                    let ended = bring_up(
                        &dataplane,
                        observed,
                        &mappings,
                        MarkKeeper::Caller(lock),
                        files.clone(),
                        Arc::new(Parked(unproven.clone())),
                        &lines.err,
                        LinuxPlatform,
                        &mut budget,
                        &mut stage,
                        |dataplane, stage| {
                            ran.set(true);
                            lines.say(ahead.fall(&NodePages::read(host)));
                            if let Some(line) = dataplane.startup.short_ring() {
                                lines.say(line);
                            }
                            incarnation(parts, dataplane, stage)
                        },
                    );
                    let free = NodePages::read(host);
                    if let Some(words) = short_pool(&dataplane, &ended, files.as_deref(), &free) {
                        let _ = starved.set(words);
                    }
                    ended
                })
            });
            if !matches!(custody, Custody::Released(_)) {
                // What the stage holds stays with the kept process: a bound claim's device lock, and a
                // controller no stop was proven for.
                std::mem::forget(stage);
            }
            let released = matches!(custody, Custody::Released(_));
            let cleared = files.as_deref().map(|files| files.clear_behind(released));
            match custody {
                Custody::Released(((end, mut line), held)) => {
                    if let Some(words) = starved.get() {
                        line.push_str(&format!("; {words}"));
                    }
                    let end = match &cleared {
                        Some(cleared) => {
                            if let Err(error) = cleared {
                                line.push_str(&format!(
                                    "; the start's files under {} stay: {error}",
                                    pool.display()
                                ));
                            }
                            cleaned(end, ran.get(), cleared)
                        }
                        None => end,
                    };
                    Custody::Released(((end, line), held))
                }
                Custody::Left(((end, mut line), held)) => {
                    if let Some(words) = starved.get() {
                        line.push_str(&format!("; {words}"));
                    }
                    Custody::Left(((end, line), held))
                }
                kept => kept,
            }
        };
        let listed = observed.listed(dataplane.dma);
        let ended = held_under(&mut lock, boot, listed, pool, up);
        settled(ended, lock)
    }
}

/// A failed clean-up keeps the end of an incarnation that ran. Where none ran, it keeps `End::Cycle`, whose
/// status 9 requests a reset, and returns `End::Failed` for every other end.
pub(crate) fn cleaned<T>(end: End, ran: bool, cleared: &io::Result<T>) -> End {
    match cleared {
        Err(_) if !ran && end != End::Cycle => End::Failed,
        _ => end,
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
            late,
        } => {
            let mut line = format!("ended {}: {exit:?}", word(Some(Label::from(&exit))));
            if let Some(left) = &left {
                line.push_str(&format!("; its park ended {left:?}"));
            }
            if let Some(install) = install {
                line.push_str(&format!("; the connect's install is refused: {install}"));
            }
            if let Some(late) = late {
                line.push_str(&format!("; a device command passed its deadline: {late}"));
            }
            let ended = match cycle {
                Cycle::Whole => return (End::of(&exit, left.as_ref()), line),
                Cycle::Ended(ended) => ended.to_string(),
                Cycle::Unproven => "cycle: the cycle's end is not proven".to_owned(),
            };
            line.push_str(&format!("; {ended}: the next start follows a reset"));
            (End::Cycle, line)
        }
    }
}
