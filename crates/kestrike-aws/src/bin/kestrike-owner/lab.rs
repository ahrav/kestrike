//! The lab build's words `init`, `reset` and `format-set`, which the lab cfg alone compiles. Each is a thin
//! caller: the file and store work of `init` and `reset` is the lab door's (`kestrike::host::lab`), the set of
//! `format-set` is the kernel crate's (`kestrike::failover::rollout::print::word`), and none constructs a gate
//! or opens a device or port. One form of `reset` opens the configuration's table, for its seed.
//!
//! - `init --config FILE`, once a host: it loads the configuration, admits the places of the configuration
//!   and of its key file, reads the host's instance and boot and then its zone from its metadata, takes the
//!   state directory's owner lock, and
//!   writes, each only where absent, the
//!   principal key file, the host key and the assignment the host signs for its own instance, its zone and the
//!   volume of
//!   its mappings, under the incarnation its `host.<n>` lines give the host: one above the count of owner hosts
//!   the configuration lists below the host's own number, so 1 on the lowest-numbered owner host, which a
//!   cycle's seed names owner, and 2 on the next, a pair's standby. Over an assignment that stands under another
//!   incarnation `init` ends short and writes nothing. The instance and the boot are read as the binder stamps its record and as a start compares
//!   it (`Host::shown_instance_and_boot`): each is the kernel's text only where no mount covers its file, so a
//!   host on which a mount shows another text there is refused as one whose identity cannot be read, ahead
//!   of the lock. A host whose zone cannot be read is refused ahead of the lock, and nothing is written. A
//!   file that stands is kept only where a start accepts it: over a key file the key source
//!   refuses, or an assignment that does not verify or that the admission of a start refuses, for its
//!   zone or its deletion observation among its reasons, `init` ends short and writes
//!   nothing. It never writes the
//!   configuration. Over the root of a drive that several owners share it takes each owner's lock behind the root's
//!   and writes the host key and an assignment for that owner's range in each `owner.<k>` as well, and its line ends
//!   with the word that no shipped build starts several owners.
//! - `reset --config FILE`, at the start of a cycle: it loads the configuration, admits the places of the
//!   configuration and of its key file as `init` does, takes the owner lock, which refuses while another
//!   process holds it, an owner among them, and removes the store session's watermark log and the volume's
//!   local records, empties the file store's directory of the state directory, which is the cycle's store
//!   under several owners of one drive and under one owner holds what an earlier build or
//!   the soak's bound run wrote, and behind them, in place, the supervisor's record, the open file and the
//!   registrant file. Last, where the configuration names one owner, it records the session's empty
//!   watermark, the log's first record, so a `run`
//!   opens its store session behind a reset on a host that seeds nothing, as a standby's host is. It sends
//!   the table nothing: the table's records of the volume are the cell's to empty. It keeps the
//!   host key, the assignment and the key file, and it seeds no record; the key file is kept while the paths
//!   stay as they were admitted, since the places are judged once, at the admission: a reset keeps the
//!   key file the `keys` path names when the reset holds its files and the one under the key file's name
//!   in the directory the admission's walk judged, which the provision holds from that walk on, and a
//!   `keys` path that names another directory behind the admission, which the same user or root can make
//!   it do, is judged no second time; where a store directory
//!   stood at the admission, another one under its name at the reset's first step is refused with nothing
//!   removed, and so is an entry the reset would remove that is the configuration or the key file under
//!   another name, by its device and inode.
//!   Over the root of a drive that several owners share it takes each owner's lock behind the root's and removes the
//!   local records of each `owner.<k>` as well.
//!   It runs at the start of a lab cycle
//!   alone: a restart and a takeover run none. It neither wipes nor reads the volume: the wipe of a volume
//!   ahead of a cycle is its operator's, and no code checks it.
//! - `reset --config FILE fresh`, the seed of a fresh volume's records, on the configuration's
//!   lowest-numbered owner host alone: on a host with an owner host numbered below it the word ends by
//!   name ahead of every read, since the seed names its host owner under the first attach entry's key and
//!   such a host's assignment carries another. Ahead of the owner lock it reads the
//!   host's instance and boot as `init` does, reads the mapped volume from mappings it holds to that pair,
//!   plans the configuration for it as a start does for a volume with no record, holds the instance of the
//!   configuration's own host to the host's, and opens
//!   the configuration's table, and asks whether the configuration's keys have coverage pages that the
//!   shard record's create admits (`lab_paged`), so a configuration the plan or that sizing refuses,
//!   mappings that do not read and a table that does not open each end it with nothing removed. Under the lock it first asks the seed's mapping
//!   refusals (`lab_mapped`: a mapping of single reach, one the driver does not attach, one the locked
//!   directory records otherwise than the plan read it, and a record of another instance or boot than the
//!   pair read ahead of the lock), each with nothing removed by the reset: the lock's acquisition sweeps the
//!   directory's staging entries, and what it removed is told on lines of its own. It then asks the
//!   assignment that stands: one that verifies and signs another incarnation than 1, as a host list that
//!   lost a lower-numbered owner host behind `init` leaves it, ends the word at status 1 by name with
//!   nothing removed by the reset and no record written, behind the report of what the lock's sweep
//!   removed, and so does one that stands and does not verify, which a
//!   start behind the seed would refuse; only an assignment's name that links nothing goes on. It then
//!   runs the reset above and, behind
//!   a reset that ran to its end, the seed (`lab_seed`), over the watermark log the reset recorded: the
//!   volume's record with the plan's layout, and the record of shard 1 at its first generation with the
//!   configuration's own host as the owner, that host's first attach bound to the instance its `host.<n>`
//!   line names. Its line states the entries removed and the seed's line. A table that already holds the
//!   shard's record under the same owner, volume and pages is left as it is and the seed's line states that
//!   record's version; one that holds it under another owner or volume refuses the seed, with the reset
//!   done and the log recorded, and so does one that holds the volume's record and no record of the shard,
//!   as a seed that ended between its two creates leaves it: the word then ends `VolumeRecorded` each time.
//!   That end shows a volume's record and no record of shard 1, and a volume's record that names another
//!   shard ends the word so as well: the cell empties the table's records of the volume ahead of the next
//!   seed only where that record, read first as step 8 of the activation runbook has it, names shard 1
//!   and the cell is stopped. A `run`
//!   over such a table passes its read of the layout and then reruns, since its role read finds no record
//!   of the shard. No other word seeds: `init` and `reset` write no record of the table.
//! - `format-set`, with no word behind it: it prints the format set this build declares, under the SHA-256 of
//!   the regular file at `/proc/self/exe`, which on the kernel's own `/proc` is the file the kernel started,
//!   the program's executable where the program is started by that executable's path, and in the form
//!   `kestrike-inspect format-set` prints its own, on standard output.
//!   It loads no configuration, takes no lock and writes no file.
//!
//! The statuses, one table: [`DONE`] for a command that ran to its end, [`REFUSED`] for a command line of
//! `init` or `reset` that is not one of the three forms above and for a configuration that the loader refuses,
//! whose places are not
//! admitted, a host whose user or mount table the admission cannot read among them, that a seed's host
//! number or its plan
//! refuses, whose own host names another instance than the seed word's host reads as, or whose keys have
//! no coverage pages that the shard record's create admits, and for a `format-set`
//! whose executable could not be read or whose set could not be written; [`FAILED`] for a command that
//! ended short behind a configuration it accepted, a seed that the table refused behind its reset among
//! them.
//! A refused configuration ends ahead of the owner lock: the loader's refusal and the
//! provision's refusal of the two files' places both stand before it, for `init` and for `reset` alike.
//!
//! Beside the three words the module holds [`pair`], the text of a patch set's two digests, which ends
//! the binary's lab line.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;

use kestrike::bind::{Host, Imds, KEPT_ACT, KeptStaging, Metadata, NvmeBinding, OwnerLock};
use kestrike::failover::attachments::InstanceId;
use kestrike::failover::identity::is_az;
use kestrike::failover::records::{Host as OwnerHost, Layout};
use kestrike::host::config::Config;
use kestrike::host::lab::{lab_mapped, lab_paged, lab_provision, lab_seed};
use kestrike::host::plan::Plan;
use kestrike::host::{BuiltElsewhere, BuiltHere};
use kestrike::storage::CpuSet;
use kestrike::storage::store::Store;

pub(crate) mod acts;

/// The command ran to its end.
pub(crate) const DONE: u8 = 0;
/// The command ended short behind a configuration it accepted.
pub(crate) const FAILED: u8 = 1;
/// The configuration or the command line is refused; nothing was locked or written. Or a `format-set` could not
/// read its executable or write its set.
pub(crate) const REFUSED: u8 = 2;

/// The command lines of `init` and `reset`.
const USAGE: &str = "usage: kestrike-owner init --config FILE\n       kestrike-owner reset --config FILE\n       \
                     kestrike-owner reset --config FILE fresh";

/// What `reset --config FILE fresh` gives its seed: the mapped volume, the host the shard's record names
/// owner with the instance its first attach binds, the volume record's layout, and the opened store.
type Seed<S> = (NvmeBinding, (OwnerHost, InstanceId), Layout, S);

/// The metadata path of the host's zone, which admission reads as well.
const ZONE: &str = "placement/availability-zone";

/// The seconds a session with the instance's metadata service lasts: one read.
const SESSION: u32 = 60;

/// The instance's metadata service, by a session opened at each read: `reset` and a refused command line
/// open none.
pub(crate) struct Service;

impl Metadata for Service {
    fn get(&self, path: &str) -> io::Result<String> {
        Imds::connect(SESSION)?.get(path)
    }
}

/// What a subcommand reads and writes beside its files: the host, whose mount table the admission of the
/// configuration's places reads, the read of the host's instance and boot, the host's metadata, which names
/// its zone, the open of the store a configuration names, and the two streams it prints to. The process's
/// own invocation gives the open of the configuration's table (`table::opened`) as the store's, and the
/// reader the binder stamps by (`Host::shown_instance_and_boot`) as the read of the pair, which `init`
/// reads nowhere else. That
/// reader takes a file for the kernel's text only where the host's `sys` stands on a `sysfs` mount and its
/// `proc` on a `proc` mount, so the module's cases, which mount nothing, give the pair they name.
pub(crate) struct Lab<'a, S> {
    pub(crate) host: &'a Host,
    /// The host's answer to whether this binary was built on it (`BuiltHere::ask`).
    pub(crate) built: &'a dyn Fn(&Host) -> Result<BuiltHere, BuiltElsewhere>,
    pub(crate) identity: &'a dyn Fn() -> Option<(String, String)>,
    pub(crate) metadata: &'a dyn Metadata,
    pub(crate) store: &'a dyn Fn(&Config) -> Result<S, String>,
    pub(crate) out: &'a mut dyn Write,
    pub(crate) err: &'a mut dyn Write,
}

/// The process's own invocation, whose words behind its name are `words`. The
/// binary answers `format-set` through [`format_set`], ahead of this call.
pub(crate) fn invoked(words: &[OsString]) -> Option<u8> {
    let host = Host::system();
    let (mut out, mut err) = (io::stdout().lock(), io::stderr().lock());
    let mut lab = Lab {
        host: &host,
        built: &BuiltHere::ask,
        identity: &|| host.shown_instance_and_boot(),
        metadata: &Service,
        store: &crate::table::opened,
        out: &mut out,
        err: &mut err,
    };
    lab.invoked(words)
}

/// Two digests of a patch set as one text, the JSON object `{"install":H,"commit":H}` with no space and
/// `install` first. Each `H` is the digest as a JSON string, and `null` stands in the install's place where
/// the build handed no digest of the install on, so the text is one JSON value. The binary's lab line ends
/// with this text of `kestrike::native::PATCHES`: the digest the linked native install's build record
/// states and the digest of the patch set the build read in its checkout. A digest is written as it is
/// given: the binding crate's build is what holds each to 64 lowercase hexadecimal digits. The tool
/// `lane-probe` states the form a second time, in the pattern of its reader: a case of the built tool holds
/// this function, by its text, to that pattern, and the workspace lane's case of the lab line holds a
/// started program's pair to it. The header of a driven run's samples file states a program's pair in this
/// form as well: `Pair` of the samples module of the tool `measure-drive` writes it there. The tool
/// `measure-pair` reads a header's pair as a JSON object: it takes the two members in either order and with
/// white space between tokens, and refuses another member, a missing one and a digest outside its form. A
/// change of the spacing or of the members' order here alone is therefore not refused there, and no case
/// holds this function to those two.
pub(crate) fn pair((install, commit): (Option<&str>, &str)) -> String {
    let install = install.map_or_else(|| "null".to_owned(), |digest| format!("\"{digest}\""));
    format!("{{\"install\":{install},\"commit\":\"{commit}\"}}")
}

/// The word `format-set`: what `print` returns, the status of the kernel crate's word for this build ([`DONE`],
/// or [`REFUSED`] where the executable could not be read or the set could not be written). `None`, with `print`
/// not called, where a word stands behind `format-set`, an invocation the binary refuses.
pub(crate) fn format_set(
    mut rest: impl Iterator<Item = OsString>,
    print: impl FnOnce() -> u8,
) -> Option<u8> {
    rest.next().is_none().then(print)
}

impl<S: Store + Send> Lab<'_, S> {
    pub(crate) fn invoked(&mut self, words: &[OsString]) -> Option<u8> {
        let (command, rest) = words.split_first()?;
        let command = command.to_str()?;
        if !["init", "reset"].contains(&command) {
            return self.act(command, rest);
        }
        let status = match (command, rest) {
            ("init", [flag, file]) if flag == "--config" => self.init(Path::new(file)),
            ("reset", [flag, file]) if flag == "--config" => self.reset(Path::new(file), false),
            ("reset", [flag, file, fresh]) if flag == "--config" && fresh == "fresh" => {
                self.reset(Path::new(file), true)
            }
            _ => self.ended(REFUSED, USAGE),
        };
        Some(status)
    }

    /// Prints `line` as the command's last word to its operator, on the error stream unless the command is
    /// done, and returns `status`. A stream that refuses the line changes no status.
    fn ended(&mut self, status: u8, line: impl std::fmt::Display) -> u8 {
        let _ = match status {
            DONE => writeln!(self.out, "{line}"),
            _ => writeln!(self.err, "kestrike-owner: {line}"),
        };
        status
    }

    /// The value `admitted` holds, the lab door's answer for `command`, or the status of its refusal behind
    /// the line that says so. The lab door reads the configuration through one descriptor and admits its
    /// place by a second resolution of its path, so it guards the paths against other users alone: a process
    /// of the same user or of root that retargets a link on the path between the two can have a
    /// configuration read from one place admitted under another.
    fn admitted<P>(&mut self, command: &str, admitted: Result<P, String>) -> Result<P, u8> {
        admitted.map_err(|refusal| {
            let line = format!("{command}: the configuration is refused: {refusal}");
            self.ended(REFUSED, line)
        })
    }

    /// On success, `locked` returns the owner lock for `config`'s state directory and the directory sweep
    /// report. On refusal, `locked` returns the refusal status.
    fn locked(
        &mut self,
        command: &str,
        config: &Config,
    ) -> Result<(OwnerLock, Vec<KeptStaging>), u8> {
        let mut lock = OwnerLock::acquire(&config.state).map_err(|error| {
            let line = match error.kind() {
                io::ErrorKind::WouldBlock => {
                    format!("{command}: refused: the state directory's lock is held")
                }
                _ => format!("{command}: the state directory's lock: {error}"),
            };
            self.ended(FAILED, line)
        })?;
        let swept = lock.take_kept();
        Ok((lock, swept))
    }

    fn swept(&mut self, command: &str, report: &[KeptStaging], state: &Path) {
        for line in report {
            let line = line.located(state, KEPT_ACT);
            let _ = writeln!(self.err, "kestrike-owner: {command}: {line}");
        }
    }

    fn init(&mut self, path: &Path) -> u8 {
        let (provision, config) = match self.admitted("init", lab_provision(path, self.host)) {
            Ok(admitted) => admitted,
            Err(status) => return status,
        };
        // One read of the host's identity, which the process's own invocation takes from the reader the
        // binder stamps its record by and a start compares it by: a file a mount covers gives no identity,
        // so no assignment is signed for a text that a start, which reads past no cover either, would not
        // find.
        let Some((instance, boot)) = (self.identity)() else {
            return self.ended(
                FAILED,
                "init: the host's instance or its boot cannot be read",
            );
        };
        // The zone is read ahead of the lock, so a metadata request that waits holds no owner out. It is the
        // zone admission reads at a start, held to the same rule of a zone's name: a host whose zone cannot
        // be read gets no assignment, since one of another zone is one its start refuses.
        let read = self.metadata.get(ZONE);
        let Some(az) = read.ok().filter(|az| is_az(az.trim())) else {
            return self.ended(FAILED, "init: the host's zone cannot be read");
        };
        let (lock, swept) = match self.locked("init", &config) {
            Ok(locked) => locked,
            Err(status) => return status,
        };
        let host = (instance.as_str(), boot.as_str());
        // The lock is released ahead of the line, so a stream that blocks holds no owner out.
        let (ended, removed) = provision.write(&lock, host, az.trim());
        drop(lock);
        self.swept("init", &swept, &config.state);
        for (state, report) in &removed {
            self.swept("init", report, state);
        }
        match ended {
            Ok(files) => self.ended(DONE, format!("init: {files}")),
            Err(ended) => self.ended(FAILED, format!("init: {ended}")),
        }
    }

    /// What a seed is given, each read ahead of the owner lock, so a refusal removes nothing and a table that
    /// waits holds no owner out: the volume of the state directory's mappings, the layout a start plans from
    /// `config` for that volume, which is the layout the seed's record holds and a later `run` reads, the
    /// configuration's own host with its instance, and the opened store, whose limits hold pages for the
    /// configuration's keys.
    ///
    /// The host's instance and boot are read first, by the read `init` takes them from. The mappings are
    /// held to that pair, and the instance of the configuration's own host to that instance: the seed binds
    /// the shard's first attach to the configuration's instance, and a file that names another host's, a
    /// copy of that host's file among them, would seed a record that this host's start refuses and that a
    /// second seed leaves as it stands. The pair is returned beside the seed, for the check under the lock.
    fn seed(&mut self, config: &Config) -> Result<(Seed<S>, (String, String)), u8> {
        // The seed names its host the shard's owner under the first attach entry, whose key carries
        // incarnation 1: the incarnation `init` signs on the lowest-numbered owner host alone.
        let below = config.hosts_below();
        if below != 0 {
            let later = format!(
                "reset: the configuration is refused for a fresh seed: it lists {below} of its owner hosts \
                 under a number below its own host {}, and a seed is the lowest-numbered owner host's",
                config.host.get()
            );
            return Err(self.ended(REFUSED, later));
        }
        let Some((shown, boot)) = (self.identity)() else {
            let unread = "reset: the host's instance or its boot cannot be read";
            return Err(self.ended(FAILED, unread));
        };
        let nvme = crate::run::mapped_on(&config.state, Some((&shown, &boot)))
            .map_err(|failed| self.ended(FAILED, format!("reset: {failed}")))?;
        let plan = Plan::starting(config, CpuSet::empty(), Some(&nvme)).map_err(|refused| {
            let line = format!(
                "reset: the configuration is refused for the mapped {} device {}: {refused}",
                nvme.kind, nvme.bdf
            );
            self.ended(REFUSED, line)
        })?;
        let Some(instance) = config.instance(config.host) else {
            let unlisted = "reset: the configuration names no instance of its own host";
            return Err(self.ended(REFUSED, unlisted));
        };
        if instance.as_str() != shown {
            let line = format!(
                "reset: the configuration's own host is the instance {}, and this host reads as {shown}",
                instance.as_str()
            );
            return Err(self.ended(REFUSED, line));
        }
        let store = (self.store)(config)
            .map_err(|failed| self.ended(FAILED, format!("reset: {failed}")))?;
        lab_paged(&store, config.keys_max)
            .map_err(|refused| self.ended(REFUSED, format!("reset: {refused}")))?;
        let seed = (nvme, (config.host, instance), plan.layout(), store);
        Ok((seed, (shown, boot)))
    }

    /// `reset`, and behind a reset that ran to its end the seed of `reset --config FILE fresh`
    /// (`lab_seed`), under the same hold of the owner lock: the volume's
    /// record with the plan's layout and the shard's with the configuration's own host as its owner. A
    /// reset that ended short seeds nothing.
    fn reset(&mut self, path: &Path, fresh: bool) -> u8 {
        // The places `init` admits: a reset removes every regular file of the store directory, and neither the
        // configuration nor its key file stood there at the admission. The admitted value is what resets.
        let (provision, config) = match self.admitted("reset", lab_provision(path, self.host)) {
            Ok(admitted) => admitted,
            Err(status) => return status,
        };
        let seed = match fresh.then(|| self.seed(&config)).transpose() {
            Ok(seed) => seed,
            Err(status) => return status,
        };
        let (mut lock, swept) = match self.locked("reset", &config) {
            Ok(locked) => locked,
            Err(status) => return status,
        };
        // The seed's mapping refusals stand ahead of the reset's first removal, so a mapping that the seed
        // refuses loses no local record to a seed that cannot run. The locked record they read is held to
        // the pair the seed read ahead of the lock.
        if let Some(((nvme, ..), (instance, boot))) = &seed
            && let Err(refused) = lab_mapped(&lock, nvme, (instance, boot))
        {
            drop(lock);
            self.swept("reset", &swept, &config.state);
            return self.ended(FAILED, format!("reset: {refused}"));
        }
        // A seed binds the first attach entry, whose key carries incarnation 1, and the rank above is of
        // the list as it stands now: an assignment that `init` signed under another incarnation, ahead of
        // a change of that list, is one whose start refuses the seed's record.
        if seed.is_some()
            && let Ok(kept) = lock.verified_assignment()
            && kept.fields().incarnation.get() != 1
        {
            drop(lock);
            self.swept("reset", &swept, &config.state);
            let other = "reset: the assignment that stands signs another incarnation than the first \
                         attach entry's, which a seed binds";
            return self.ended(FAILED, other);
        }
        // An assignment that stands and does not verify is one that `init` and the start refuse by
        // name, behind a seed that removed the local records: it ends the word here. Only a name that
        // links nothing goes on, to the seed and to `init`.
        let named = config.state.join("assignment").symlink_metadata();
        let absent = named.is_err_and(|error| error.kind() == io::ErrorKind::NotFound);
        if seed.is_some() && !absent && lock.verified_assignment().is_err() {
            drop(lock);
            self.swept("reset", &swept, &config.state);
            let unverified = "reset: the assignment that stands does not verify, and a start \
                              behind a seed refuses it";
            return self.ended(FAILED, unverified);
        }
        let (ended, removed) = provision.reset(&mut lock);
        let seeded = seed
            .filter(|_| ended.is_ok())
            .map(|((nvme, owner, layout, store), _)| {
                lab_seed(&mut lock, &nvme, store, owner, (layout, config.keys_max))
            });
        drop(lock);
        self.swept("reset", &swept, &config.state);
        for (state, report) in &removed {
            self.swept("reset", report, state);
        }
        match (ended, seeded) {
            (Err(ended), _) => self.ended(FAILED, format!("reset: {ended}")),
            (Ok(removed), None) => self.ended(DONE, format!("reset: {removed} entries removed")),
            (Ok(removed), Some(Ok(seeded))) => {
                self.ended(DONE, format!("reset: {removed} entries removed; {seeded}"))
            }
            (Ok(removed), Some(Err(refused))) => {
                let line =
                    format!("reset: {removed} entries removed; the seed is refused: {refused}");
                self.ended(FAILED, line)
            }
        }
    }
}
