//! The lab build's words `nominate` and `shard`: the nomination of the standby on the host the word runs
//! on, the second owner host of a lab pair, beside that host's supervised owner while it waits, and one
//! read of the shard's record on either owner host.
//!
//! The word is a thin caller. The order of the nomination's writes and its looks are the lab door's
//! (`kestrike::host::lab::lab_nominate`), the store is the configuration's table, and the standby's record
//! is read through the kernel crate's reader of the supervisor's record. The word starts no owner, opens no
//! device and takes no owner lock: the standby's owner holds that lock for its whole run.
//!
//! - `nominate --config FILE`: it loads the configuration through the admission the lab's other words
//!   pass, reads the host's verified assignment from the state directory under no lock
//!   (`lab_unlocked_assignment`), asks the host whether this build is its own (BUILT-HERE) and builds
//!   the standby gate from the assignment's qualification, opens the
//!   configuration's table, and runs the nomination of its own host for the volume the assignment names,
//!   with the configuration's lookup of an owner host's instance (`Config::instance`), by which the
//!   nomination names the pair's other host: the host the shard's record names owner. The nomination
//!   designates the standby, writes the witness and, once that
//!   witness expired, writes the takeover fence of that owner over the configured listing
//!   (`Config::listing`), with its two settle times of 300 s waited whole. It ends at 0
//!   once the supervisor's record of the state directory shows a child that serves, and prints that child
//!   with the versions of its two reads of the shard's record (`STORE-ORDERS` of `host::nominate`).
//!   With `--former-runs` the premise line holds [`RUNS`] and the limit line goes on with [`UNSHOWN`].
//! - `shard --config FILE`: the open of the configuration's table and one read of the shard's record
//!   through it (`lab_shard`), printed with the configuration's own host and the record's active
//!   volume. It takes no lock and writes nothing.
//!
//! What the word keeps:
//!
//! - NO-LOCK-READ: the gate's assignment is read under no owner lock, through the function the lock's own
//!   read calls: the state directory's check, the private reads of the host key and of the assignment, and
//!   the tag's verification. The read is sound with no lock since the tag holds the assignment's bytes to
//!   the host key read beside them, `init` alone writes the two files, under the owner lock and each only
//!   where absent, and `reset` keeps both; a read that meets an `init` between its two files is refused.
//! - BUILT-HERE: the gate's qualification takes the host's answer that this program was built on it
//!   (`BuiltHere::ask`), as the lab's words `run` and `abandon` give theirs. The word asks behind the
//!   assignment's read and ahead of the gate. A build that names another instance or none, and a host
//!   that shows no instance, end it at status 1 with the answer's line, with no table opened and nothing
//!   written.
//! - OWN-HOST-ALONE: the standby the word nominates is the configuration's own host under the assignment's
//!   instance, which must be the instance the configuration lists for its own host. The word is given
//!   no other host to name.
//! - THIS-HOST: ahead of the table's open the word holds the assignment to the host it runs on, as the
//!   standby gate leaves to its caller: the running host's instance, read as the binder stamps its record,
//!   is the assignment's; the state directory's mappings are that instance's from the running boot
//!   (`Mappings::check_current`); and the volume they map is the assignment's. It ends at status 1 by name
//!   otherwise, with no table opened. The check shows whose host the word runs on at that reading. It
//!   shows neither that a standby's owner waits there nor what the attachment is behind it.
//! - NOTHING-OF-THE-OWNER: the word reads no status, record or report of the shard's owner and no evidence
//!   that a host is gone. It reads the store's records and the standby's own record alone.
//! - PREMISE-AHEAD: the word writes the premise of a lab takeover, what it is no evidence for and the two
//!   limits of a lab pair's standby ([`PREMISE`]) to standard error on each run that reaches the
//!   nomination, ahead of the nomination's first write. A run that ends ahead of it writes none of the
//!   three lines: at status 2, on an assignment that cannot be read or is not this host's, on a build
//!   that is not this host's, and on a
//!   table that does not open. Its usage text holds the same
//!   words.
//! - LIMIT-AHEAD: the word writes the limit of a lab nomination's fence ([`LIMIT`]) and what starts the
//!   takeover ([`STARTED`]) beside the premise, and its usage text holds the same words. The three lines
//!   go to standard error in one write that the stream took whole and then flushed: where the stream
//!   refuses either, the word ends at status 1 with no nomination started and nothing written. That shows
//!   that the stream accepted the lines, and not that a record or a reader holds them.
//! - REFUSAL-WRITES-A-LOG: a nomination that started records its own watermark log empty in the state
//!   directory (`host::nominate::session`) and then reads the records. It ends by name, with that log as
//!   its one write, no record of the table written and no witness, where the shard's record holds another
//!   active volume than this host's, where its owner is not the other owner host the configuration lists,
//!   where the volume's record holds an entry of a third host that no fence closed, or where this host's
//!   attach entry enrolls under another incarnation than its assignment signs. Those checks stand ahead
//!   of its first write. Behind its attach record the nomination reads that incarnation again at each
//!   look of its wait for the pair, and the shard's owner and active volume at each later read of the
//!   target: a read that ends it there prints the same line behind what the nomination had written, the
//!   attach record at the least, behind a retry as much as the end of the owner's attach entry, and at
//!   the read once the child serves whatever this call and a try ahead of it wrote: a second try can
//!   reach that read with no mark of its own written. That read ends the word at status 1 on the path
//!   where it fails, a record that holds another active volume for one, behind a child that was seen
//!   serving, which is no receipt of the takeover's commit.
//!   The line does not say which read printed it.
//! - WAITS-HAVE-NO-BOUND: the word waits for the pair the standby's owner enrolls and for a child that
//!   serves with no bound of its own, at looks a quarter of a second apart. Beside a host on which no
//!   supervised owner waits, it waits until its caller's deadline ends it.
//! - REPORTS-OR-NO-ZERO: the word's report is one line on standard output, and a word whose report that
//!   stream refused does not end at 0. The process's own invocation writes both of its streams through
//!   duplicates of descriptors 1 and 2 as files ([`checked`]): the process's own handles answer a write
//!   with success where a descriptor is closed or open for reading alone, and behind them a word would
//!   take lines that no stream took for written.
//!
//! The statuses are the three of the words `supervise` and `status`: 0 for a nomination that ran to a
//! serving child and for a `shard` that printed its line, 1 for a word that ended short behind a
//! configuration it accepted, the nomination's refusal among its causes, and 2 for a command line or
//! a configuration that is refused, with no table opened and nothing written.

use std::cell::Cell;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::time::Duration;

use kestrike::bind::supervise::{Run, recorded, running};
use kestrike::bind::{Host, Mappings, pause};
use kestrike::failover::attachments::InstanceId;
use kestrike::failover::detect::host::Revalidated;
use kestrike::failover::poll::Holder;
use kestrike::failover::reconcile::StandbyGate;
use kestrike::failover::records::VolumeId;
use kestrike::host::config::Config;
use kestrike::host::lab::{lab_nominate, lab_shard, lab_unlocked_assignment};
use kestrike::host::{BuiltElsewhere, BuiltHere, LabQualification};
use kestrike::storage::store::Store;

use crate::exercise::{checked, serving};
use crate::supervise::{FAILED, REFUSED, loaded, said};

/// The nomination ran to a child of the standby that serves.
pub(crate) const DONE: u8 = 0;

/// The premise of a lab takeover and what it is no evidence for, with the two limits of a lab pair's
/// standby, in the words that every record of such a takeover holds.
pub(crate) const PREMISE: &str = "both owner hosts held the volume's attachment from the start; the loss \
    was a loss of the owner's processes, not of an instance; the listing was configured; a lab command \
    nominated; each owner's clock was the one its configuration named, the fixture where it names none. \
    It is evidence for none of: a loss the control plane reports, a \
    detector's nomination, a trusted clock, expiry across a takeover. Two limits of the lab pair stand \
    beside it. The standby's attach record was written with no listing, for an attach that follows its \
    record, while this host's instance held the attachment from the start, so the record stands for an \
    absence that did not hold. And the standby that waits holds no disk handle: its controller stands at \
    its proven stop, attached under its device lock, with no reservation command and no read or write \
    sent, and through the wait it holds its port and, with no IOMMU, the mark of the boot. So a takeover's \
    write commits in its wait and the device half runs in its next start, in that start's lineage arm, \
    whose open line, opened warm or opened cold, stands at a tenure above the former owner's. Between \
    that write and that start's preempt the former owner's registration holds the device's reservation, \
    and the supervisor's backoff and one start lie in that time";

/// The clause of [`PREMISE`] on the loss, which a run of `--former-runs` states as [`RUNS`].
const LOST: &str = "the loss was a loss of the owner's processes, not of an instance";
/// The premise's clause for a former owner whose processes were not ended and whose unit was not stopped.
pub(crate) const RUNS: &str = "the caller states that nothing was done on the former owner's host ahead \
    of this nomination: its processes were not ended and its unit was not stopped; whether that owner \
    served or was cut off from its store at the nomination is stated by the exercise that ran it and by \
    no line of this word";
/// What a run behind such an owner does not show, beside [`LIMIT`]: the first clause is the caller's
/// premise, which neither word shows and no rule of the client's check holds.
pub(crate) const UNSHOWN: &str = "; behind a former owner that ran at the nomination the caller's premise \
    is that no command of that owner came back refused by the device, and no line of this word shows it; \
    what ordered the two owners was a poll on the former host \
    and two clock waits on this host; the former owner's own stop of serving is no write of the store: a \
    run has of it the status line of its withdrawal and its end line in its supervisor's record, at \
    readings of that host's boot clock";

/// The limit of a lab nomination's fence, in the words that every statement of it holds.
pub(crate) const LIMIT: &str = "the fence's mark is a lab command's; no detach was asked of a control plane; \
    the former owner's instance kept its attachment; the listings behind the mark were stated and not read; \
    what stood between the former owner and the volume was its end and the device's reservation, which was \
    the former owner's own until the next start's preempt; no run under it is evidence for the fence, for a \
    control plane's detach, or for FENCE-EXCLUSION or FENCE-RETENTION of docs/storage-assumptions.md";

/// What starts a lab takeover and what a nomination did, in the words that every record of one holds.
pub(crate) const STARTED: &str = "in the standby's wait the mark that this command writes starts the \
    takeover, or a mark that it finds standing behind a nomination that stopped, whose cycle does not \
    count; a witness with no mark starts a takeover that is refused with no write and no device \
    command, so a run cannot tell from its records which of the two that wait took first; what this \
    nomination does is the designation, the witness and the fence";

/// The one command line this module answers and what the word does and prints, ahead of the premise, the
/// limit and the statuses.
const FORMS: &str = "\
usage: kestrike-owner nominate --config FILE
       kestrike-owner nominate --config FILE --former-runs
       kestrike-owner shard --config FILE
nominate runs on the standby's host of a lab pair, beside that host's supervised owner while it waits. It \
reads the host's verified assignment from the state directory under no owner lock, by the checks and the \
reads of the lock's own read, which is sound because the assignment's tag verifies under the host key \
read beside it and init alone writes the two files, each only where absent. It holds that assignment to \
the host it runs on, or ends at status 1 by name with no table opened: the running host's instance, \
the state directory's mappings of that instance from the running boot and the volume they map are \
the assignment's. It then opens the configuration's table, writes the three lines below to standard \
error, records its own watermark log, the file `nominate-watermark` of the state directory, empty, and \
reads the shard's record and the volume's. It ends at status 1 by name, with that log recorded and with \
no record of the table and no witness written, \
where the shard's record holds another active volume than this host's, where its owner is not the other \
owner host the configuration lists, where the volume's record holds an entry of a third host that no \
fence closed, a live attach or an end with no mark, \
or where this host's attach entry enrolls under another incarnation than its assignment signs, \
each ahead of its first write. It then nominates its own host for the assignment's \
volume through the reconciler's own functions: \
the standby's attach record, the census slot, the designation, and the witness, which it writes as the \
file `witness` of the state directory. Once that witness expired, four seconds behind the reading of \
this host's boot clock taken ahead of its write, and whether or not this host's owner took the file \
in what that write left of them, it \
writes the takeover fence of the owner the shard's record names: the end of that owner's attach entry, \
over a listing that names both instances of the pair, and then the fence's mark, behind two listings of \
this host's configured instance, the first stated 300 s behind the end's return and the second 300 s \
behind the first's return, on this host's boot clock. A nomination that writes the mark so takes 600 s at the \
least, and no option, configuration member or environment value shortens it. One that finds the \
former owner's mark standing follows a nomination that stopped: it waits no settle time and writes no \
mark, and its cycle does not count. It takes no owner lock and reads nothing of the \
shard's owner. It prints \
`nominate volume=V incarnation=N serving_us=T witness=G.H.E ended=S1 owned=S2`, with `witness=none` \
where it wrote no \
witness, once the supervisor's record shows a child that serves, as start reads one: G, H and E are the \
generation, the owner's host number and the attempt counter of the target the last witness named. S1 \
and S2 are versions of the shard's record at the word's two reads of it: S1 right behind the end of the \
former owner's attach entry, of the round whose mark stood, which holds the record to that owner, and \
S2 once this host's child serves, kept where the record names this host owner and `none` otherwise, \
while a record that holds another active volume than this host's at that read ends the nomination by \
the volume's line, and \
a nomination that found the mark standing wrote no end and prints `ended=none`. Either reads `none` as \
well where that read gave no value, by no answer, a timeout or the class's own error, which ends no \
nomination; the \
client's check of the store's order turns a `none` down. The end writes the volume's record and \
then writes the shard's record back, and S1 is read behind both by the word's own order: a version \
is one record's own counter, so S1 stands at or above the write-back's and says nothing of the \
volume's record. The takeover's compare-and-swap is the one commit that changes the owner, and \
the record at S2 names this host: so the end's write-back is the lower and the takeover's lies above S1 and \
at or below S2, by the store's own counter and no clock. Both are versions of reads that stand at or \
behind a write and no commit's own version, and the exact version of the takeover's write is held by \
this host's owner process alone. It \
waits for the pair and for the service with no bound of its own, and its caller's \
deadline ends it. Behind its attach record it reads the incarnation again at each look of its wait \
for the pair, and the shard's owner and active volume at each later read of the target: a read that ends \
it there prints the line of the check ahead of the first write, or names the owner the record came to \
hold, behind what the nomination had written, the attach record at the least, behind a retry as \
much as the end of the owner's attach entry, and at the read once this host's child serves whatever \
this call and a try ahead of it wrote: a second try can reach that read with no mark of its own \
written. That read ends the word at status 1 on the path where it fails, a record that holds another \
active volume for one, behind a child that was seen serving, which is no receipt of the takeover's \
commit. The line does not say which read printed it: behind the \
volume's or the incarnation's line a cycle is untouched only where the volume's record holds no \
attach entry of this host, and is discarded otherwise as behind a nominate that stops.
A cycle counts only where the former owner's processes are ended and its unit is held stopped ahead of \
nominate and through the cycle's release, or, under --former-runs, where the client's case of that \
form ends at 0 with `ok` true on its RESULT line and its FORMER line standing and neither case of \
the owner's side, the owner's and the standby's, failed. One nominate runs at a time over a state directory: a \
second replaces the watermark log of the first, which then ends on that log behind whatever it had \
written. A nominate that stops behind the end of the owner's attach \
entry, or whose write ends unknown, ends the cycle. A mark that committed behind an unknown answer \
starts the takeover all the same, so behind such a nominate the standby's supervisor can have started \
its next child by itself, and nothing holds that start: the operator stops the standby's unit, \
discards the cycle and resets the store ahead of the next cycle's first start of either \
owner. The store's records are copied nowhere, no zone loop and no run that reads a control plane's \
listing opens a store that held such a mark, and the volume holds a lab's own data and is wiped ahead of \
any use outside the lab.
With --former-runs the premise line reads, in the place of its clause on the loss: ";

/// The words of the word `shard`, ahead of the premise.
const SHARD: &str = ".
shard loads FILE as kill does, opens its table, makes one read of the shard's record through the store \
and prints `shard version=S owner=H attempts=E host=H0 active=V`: the record's version at that read, the \
owner it names, its attempt counter, the configuration's own host and the record's active volume. It \
takes no owner lock, opens no file of \
the store session's log, writes nothing and sends the table two requests, each a read: the open's, of \
the table's description, and one read of the shard's record, each call under the configuration's \
deadline of one request, so it runs beside a unit's child. It ends at status 0 with that line and at status 1 by name, \
with no such line, over a record that is absent or does not decode, one that names another shard than \
its key's or another store than the table read, and over a store that does not \
answer. Run on the former owner's host right behind the line of that owner's withdrawal, it shows that \
at a version below the takeover's write the record still named that host. It does not show the version \
at which the former owner read the end of its entry, and the order of the withdrawal and this read \
rests on its caller's own sequence on one host.
The premise of every run that reaches the nomination, which the word writes to standard error ahead of \
the nomination's first write: ";

/// The words between the premise and the limit.
const FENCE: &str = ".
The limit of the fence of every such run, which the word writes beside the premise: ";

/// The words between the limit and what starts the takeover.
const START: &str = ".
What starts the takeover of every such run, which the word writes beside them: ";

/// The statuses, behind what starts the takeover.
const STATUSES: &str = ".
The word writes the premise, the limit and what starts the takeover to standard error in one write and \
flushes it, and ends at status 1 with no nomination started where that stream refuses either.
statuses:
  0  nominate: the nomination ran, and the supervisor's record shows a child that serves; shard: the record's line was printed
  1  the word ended short behind a configuration it accepted
  2  the command line or the configuration is refused: no table was opened and nothing was written";

/// The usage text: the forms, what the words do, the second premise's clause and what its run does not
/// show, the premise, the limit, what starts the takeover and the statuses.
pub(crate) fn usage() -> String {
    let limit = ". The limit line then goes on";
    format!("{FORMS}{RUNS}{limit}{UNSHOWN}{SHARD}{PREMISE}{FENCE}{LIMIT}{START}{STARTED}{STATUSES}")
}

/// The word's report, one line: the volume, the incarnation of the child that serves and the tick of
/// its service on the supervisor's record, the `(g, owner, E)` of the target that the last witness
/// named, `none` where the nomination wrote no witness, and the versions of the nomination's two reads
/// of the shard's record, behind the owner's end and at the service, each `none` where it has none.
pub(crate) fn reported(
    volume: VolumeId,
    (incarnation, serving_us): (u64, u64),
    witness: Option<&Revalidated>,
    versions: [Option<u64>; 2],
) -> String {
    let witness = witness.map_or_else(
        || "none".to_owned(),
        |witness| {
            let target = witness.target;
            let (g, owner, e) = (target.generation.get(), target.owner.get(), target.attempts);
            format!("{g}.{owner}.{e}")
        },
    );
    let volume = volume.as_str();
    let [ended, owned] =
        versions.map(|read| read.map_or("none".to_owned(), |read| read.to_string()));
    format!(
        "nominate volume={volume} incarnation={incarnation} serving_us={serving_us} witness={witness} \
         ended={ended} owned={owned}\n"
    )
}

/// The wait between two looks at the store's records or at the supervisor's record.
const LOOK: Duration = Duration::from_millis(250);

/// What the word reads and does beside its files: the open of the store a configuration names, the read of
/// the running host's instance and boot, the host's answer that this build is its own, whether a
/// child of the supervisor's record runs, the wait between two looks, and the two streams it prints to. The
/// process's own invocation gives the open of the configuration's table (`table::opened`), the reader the
/// binder stamps its record by (`Host::shown_instance_and_boot`), the answer of the same host
/// (`BuiltHere::ask`) and the kernel
/// crate's reading of a recorded child and its pause.
pub(crate) struct Nominate<'a, S> {
    pub(crate) store: &'a dyn Fn(&Config) -> Result<S, String>,
    pub(crate) identity: &'a dyn Fn() -> Option<(String, String)>,
    /// The host's answer to whether this binary was built on it (`BuiltHere::ask`).
    pub(crate) built: &'a dyn Fn() -> Result<BuiltHere, BuiltElsewhere>,
    pub(crate) running: &'a dyn Fn(&Run) -> bool,
    pub(crate) pause: &'a dyn Fn(Duration) -> io::Result<()>,
    pub(crate) out: &'a mut dyn Write,
    pub(crate) err: &'a mut dyn Write,
}

/// The process's own invocation, whose words behind its name are `words`: the status of `nominate`, or
/// `None` where the first word is another.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let host = Host::system();
    let (mut out, mut err) = (checked(&io::stdout()), checked(&io::stderr()));
    let mut nominate = Nominate {
        store: &crate::table::opened,
        identity: &|| host.shown_instance_and_boot(),
        built: &|| BuiltHere::ask(&host),
        running: &running,
        pause: &pause,
        out: &mut out,
        err: &mut err,
    };
    nominate.invoked(words)
}

impl<S: Store> Nominate<'_, S> {
    /// The status of the word `words` name, or `None` where their first word is neither `nominate` nor
    /// `shard`.
    pub(crate) fn invoked(&mut self, words: &[OsString]) -> Option<u8> {
        let (word, rest) = words.split_first()?;
        let word = ["nominate", "shard"]
            .into_iter()
            .find(|named| word == named)?;
        let (file, runs) = match rest {
            [flag, file] if flag == "--config" => (Path::new(file), false),
            [flag, file, former]
                if flag == "--config" && former == "--former-runs" && word == "nominate" =>
            {
                (Path::new(file), true)
            }
            _ => {
                let _ = writeln!(self.err, "{}", usage());
                return Some(REFUSED);
            }
        };
        Some(match loaded(word, file, self.err) {
            Ok(config) if word == "shard" => self.shard(&config),
            Ok(config) => self.nominate(&config, runs),
            Err(status) => status,
        })
    }

    /// The word `shard`: one read of the shard's record through the configuration's store, and its line.
    fn shard(&mut self, config: &Config) -> u8 {
        let read = (self.store)(config).and_then(|mut store| lab_shard(&mut store));
        let (version, owner, attempts, active) = match read {
            Ok(read) => read,
            Err(failed) => {
                said(self.err, format_args!("shard: {failed}"));
                return FAILED;
            }
        };
        let (owner, host, active) = (owner.get(), config.host.get(), active.as_str());
        let line = format!(
            "shard version={version} owner={owner} attempts={attempts} host={host} active={active}\n"
        );
        self.told("shard", &line)
    }

    /// Writes `report`, the one line of `word`, to standard output and flushes it (REPORTS-OR-NO-ZERO).
    fn told(&mut self, word: &str, report: &str) -> u8 {
        let written = self.out.write_all(report.as_bytes());
        match written.and_then(|()| self.out.flush()) {
            Ok(()) => DONE,
            Err(error) => {
                said(
                    self.err,
                    format_args!("{word}: standard output refused the report: {error}"),
                );
                FAILED
            }
        }
    }

    /// Prints `line` on the error stream as the word's last word to its operator and returns `status`.
    fn ended(&mut self, status: u8, line: impl std::fmt::Display) -> u8 {
        said(self.err, format_args!("nominate: {line}"));
        status
    }

    /// The nomination of `config`'s own host (NO-LOCK-READ, OWN-HOST-ALONE), and its report. `runs` is
    /// the caller's word of `--former-runs`.
    fn nominate(&mut self, config: &Config, runs: bool) -> u8 {
        let assignment = match lab_unlocked_assignment(&config.state) {
            Ok(assignment) => assignment,
            Err(error) => return self.ended(FAILED, format_args!("the assignment: {error:?}")),
        };
        // BUILT-HERE: the gate's evidence is the host's own answer, ahead of the table and of every write.
        let here = match (self.built)() {
            Ok(here) => here,
            Err(elsewhere) => return self.ended(FAILED, elsewhere),
        };
        let qualification = LabQualification::new(&assignment, here);
        let gate = StandbyGate::lab(&qualification);
        let named = (
            VolumeId::new(qualification.volume()),
            InstanceId::new(qualification.instance()),
        );
        let (Some(volume), Some(instance)) = named else {
            let unnamed = "the assignment names a volume or an instance no record names";
            return self.ended(FAILED, unnamed);
        };
        if config.instance(config.host) != Some(instance) {
            let other = "the assignment names another instance than the configuration lists for its own host";
            return self.ended(FAILED, other);
        }
        // THIS-HOST: the assignment is held to the running host ahead of the table's open.
        let Some((own, boot)) = (self.identity)() else {
            return self.ended(FAILED, "the host's instance or its boot cannot be read");
        };
        if own != qualification.instance() {
            return self.ended(
                FAILED,
                "the assignment names another instance than this host",
            );
        }
        let mapped = match Mappings::ruled_at(&config.state) {
            Ok(mappings) => match mappings.check_current(&own, &boot) {
                Ok(()) => mappings.nvme.map(|nvme| nvme.volume),
                Err(other) => {
                    let stale =
                        format_args!("the mappings are not this host's from this boot: {other:?}");
                    return self.ended(FAILED, stale);
                }
            },
            Err(error) => return self.ended(FAILED, format_args!("the mappings: {error:?}")),
        };
        if mapped.as_deref() != Some(qualification.volume()) {
            return self.ended(
                FAILED,
                "the mappings map another volume than the assignment's, or none",
            );
        }
        let holder = Holder {
            volume,
            host: config.host,
            instance,
        };
        let listed = |host| config.instance(host);
        let store = match (self.store)(config) {
            Ok(store) => store,
            Err(failed) => return self.ended(FAILED, failed),
        };
        // The child that the last look took as one that serves, for the report.
        let served = Cell::new(None);
        let (pause, running) = (self.pause, self.running);
        let mut wait = || pause(LOOK);
        let mut serves = || {
            let runs = match recorded(&config.state) {
                Ok(runs) => runs,
                // No record stands ahead of a supervisor's first start.
                Err(absent) if absent.kind() == io::ErrorKind::NotFound => Vec::new(),
                Err(error) => return Err(error),
            };
            // A child that keeps its custody serves nothing: the nomination waits on over it.
            let child = serving(&runs, running).and_then(Result::ok);
            served.set(child.map(|(run, serving_us)| (run.start.incarnation.get(), serving_us)));
            Ok(served.get().is_some())
        };
        let state = &config.state;
        let looks: (&mut dyn FnMut() -> _, &mut dyn FnMut() -> _) = (&mut wait, &mut serves);
        // PREMISE-AHEAD, LIMIT-AHEAD: the three lines stand ahead of the nomination's first write, in one
        // write that the stream took whole and flushed.
        let (premise, unshown) = match runs {
            true => (PREMISE.replacen(LOST, RUNS, 1), UNSHOWN),
            false => (PREMISE.to_owned(), ""),
        };
        let stated = format!(
            "kestrike-owner: nominate: the premise of this run: {premise}\nkestrike-owner: nominate: \
             the limit of this run: {LIMIT}{unshown}\nkestrike-owner: nominate: what starts the takeover of \
             this run: {STARTED}\n"
        );
        let took = self.err.write_all(stated.as_bytes());
        if took.and_then(|()| self.err.flush()).is_err() {
            return FAILED;
        }
        let mut plane = config.listing(volume);
        let pair = (&listed as &dyn Fn(_) -> _, &mut plane);
        let signed = (&holder, assignment.fields().incarnation);
        let nominated = lab_nominate(&gate, state, store, signed, pair, &config.bounds, looks);
        let (witness, versions) = match nominated {
            Ok(nominated) => nominated,
            // The door's text names the word.
            Err(refused) => {
                said(self.err, refused);
                return FAILED;
            }
        };
        let Some((incarnation, serving_us)) = served.get() else {
            return self.ended(FAILED, "the nomination ended with no child that serves");
        };
        let report = reported(
            volume,
            (incarnation, serving_us),
            witness.as_ref(),
            versions,
        );
        self.told("nominate", &report)
    }
}
