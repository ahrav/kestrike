//! The lab build's words `init`, `reset` and `format-set`, which the lab cfg alone compiles. Each is a thin
//! caller: the file and store work of `init` and `reset` is the lab door's (`kestrike::host::lab`), the set of
//! `format-set` is the kernel crate's (`kestrike::failover::rollout::print::word`), and none constructs a gate
//! or opens a device or port. The module `word` beside them holds the word `zone-word`, by which a lab host
//! states its zone to the zone's service.
//!
//! - `init --config FILE`, once a host: it loads the configuration, admits the places of the configuration
//!   and of its key file, reads the host's instance and boot and then its zone from its metadata, takes the
//!   state directory's owner lock, and
//!   writes, each only where absent, the
//!   principal key file, the host key and the assignment the host signs for its own instance, its zone and the
//!   volume of
//!   its mappings. The instance and the boot are read as the binder stamps its record and as a start compares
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
//! - `init --config FILE none`, on a host that binds no volume, as a standby is ahead of its attach: it loads
//!   and admits as `init` does, reads the host's instance and boot and no zone, takes the owner lock and
//!   writes, each only where absent, the principal key file and the host key. It signs no assignment, and its
//!   line says both. It writes only where the state directory's record is absent, by its read and by a look
//!   at its name, or is this host's from this boot and binds no volume, where the state directory is no
//!   owner's below a drive's record, and where nothing stands at the assignment's name: a host with an
//!   assignment holds a volume or held one, and a record that binds a volume is told its call, `init` without
//!   `none`. A host key that stands is kept and never drawn again, so the `init` that signs once the record
//!   names the volume signs under this key. A configuration that names several owners is turned down. Every
//!   other last word is another command line.
//! - `reset --config FILE`, at the start of a cycle: it loads the configuration, admits the places of the
//!   configuration and of its key file as `init` does, takes the owner lock, which refuses while another
//!   process holds it, an owner among them, and empties the store's records, its watermark and the volume's
//!   local records, and behind them, in place, the supervisor's record and the open file. It keeps the
//!   host key, the assignment and the key file, and it seeds nothing; the key file is kept while the paths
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
//! - `format-set`, with no word behind it: it prints the format set this build declares, under the SHA-256 of
//!   the regular file at `/proc/self/exe`, which on the kernel's own `/proc` is the file the kernel started,
//!   the program's executable where the program is started by that executable's path, and in the form
//!   `kestrike-inspect format-set` prints its own, on standard output.
//!   It loads no configuration, takes no lock and writes no file.
//!
//! The statuses, one table: [`DONE`] for a command that ran to its end, [`REFUSED`] for a command line of
//! `init` or `reset` that is none of the forms above and for a configuration that the loader refuses or
//! whose places are not
//! admitted, a host whose user or mount table the admission cannot read among them, and for a `format-set`
//! whose executable could not be read or whose set could not be written.
//! A refused configuration ends ahead of the owner lock: the loader's refusal and the
//! provision's refusal of the two files' places both stand before it, for `init` and for `reset` alike.
//!
//! Beside the three words the module holds [`pair`], the text of a patch set's two digests, which ends
//! the binary's lab line.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;

use kestrike::bind::{Host, Imds, KEPT_ACT, KeptStaging, Metadata, OwnerLock};
use kestrike::failover::identity::is_az;
use kestrike::host::config::Config;
use kestrike::host::lab::lab_provision;
use kestrike::host::{BuiltElsewhere, BuiltHere};

pub(crate) mod acts;
mod word;

/// The command ran to its end.
pub(crate) const DONE: u8 = 0;
/// The command ended short behind a configuration it accepted.
pub(crate) const FAILED: u8 = 1;
/// The configuration or the command line is refused; nothing was locked or written. Or a `format-set` could not
/// read its executable or write its set.
pub(crate) const REFUSED: u8 = 2;

/// The command lines of `init` and `reset`.
const USAGE: &str = "usage: kestrike-owner init --config FILE\n       kestrike-owner init --config FILE none\n       kestrike-owner reset --config FILE";

/// The last word of an `init` for a host that binds no volume.
const NONE: &str = "none";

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
/// its zone, and the two streams it prints to. The process's own invocation gives the reader the binder
/// stamps by (`Host::shown_instance_and_boot`) as that read, and `init` reads the pair nowhere else. That
/// reader takes a file for the kernel's text only where the host's `sys` stands on a `sysfs` mount and its
/// `proc` on a `proc` mount, so the module's cases, which mount nothing, give the pair they name.
pub(crate) struct Lab<'a> {
    pub(crate) host: &'a Host,
    /// The host's answer to whether this binary was built on it (`BuiltHere::ask`).
    pub(crate) built: &'a dyn Fn(&Host) -> Result<BuiltHere, BuiltElsewhere>,
    pub(crate) identity: &'a dyn Fn() -> Option<(String, String)>,
    pub(crate) metadata: &'a dyn Metadata,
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

impl Lab<'_> {
    pub(crate) fn invoked(&mut self, words: &[OsString]) -> Option<u8> {
        let (command, rest) = words.split_first()?;
        let command = command.to_str()?;
        let run: fn(&mut Self, &Path, bool) -> u8 = match command {
            "init" => Self::init,
            "reset" => |lab, path, _| lab.reset(path),
            _ => {
                return self.act(command, rest).or_else(|| self.word(command, rest));
            }
        };
        let status = match rest {
            [flag, file] if flag == "--config" => run(self, Path::new(file), false),
            [flag, file, last] if command == "init" && flag == "--config" && last == NONE => {
                run(self, Path::new(file), true)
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

    /// `init` over the configuration at `path`, and with `none` the form of a host that binds no volume, which
    /// reads no zone and signs no assignment.
    fn init(&mut self, path: &Path, none: bool) -> u8 {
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
        let az = match none {
            true => None,
            false => {
                let read = self.metadata.get(ZONE);
                let Some(az) = read.ok().filter(|az| is_az(az.trim())) else {
                    return self.ended(FAILED, "init: the host's zone cannot be read");
                };
                Some(az)
            }
        };
        let (lock, swept) = match self.locked("init", &config) {
            Ok(locked) => locked,
            Err(status) => return status,
        };
        let host = (instance.as_str(), boot.as_str());
        // The lock is released ahead of the line, so a stream that blocks holds no owner out.
        let (ended, removed) = match &az {
            Some(az) => provision.write(&lock, host, az.trim()),
            None => provision.write_unbound(&lock, host),
        };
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

    fn reset(&mut self, path: &Path) -> u8 {
        // The places `init` admits: a reset removes every regular file of the store directory, and neither the
        // configuration nor its key file stood there at the admission. The admitted value is what resets.
        let (provision, config) = match self.admitted("reset", lab_provision(path, self.host)) {
            Ok(admitted) => admitted,
            Err(status) => return status,
        };
        let (mut lock, swept) = match self.locked("reset", &config) {
            Ok(locked) => locked,
            Err(status) => return status,
        };
        let (ended, removed) = provision.reset(&mut lock);
        drop(lock);
        self.swept("reset", &swept, &config.state);
        for (state, report) in &removed {
            self.swept("reset", report, state);
        }
        match ended {
            Ok(removed) => self.ended(DONE, format!("reset: {removed} entries removed")),
            Err(ended) => self.ended(FAILED, format!("reset: {ended}")),
        }
    }
}
