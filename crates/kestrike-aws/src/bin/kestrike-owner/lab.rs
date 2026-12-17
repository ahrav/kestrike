//! The lab build's subcommands `init` and `reset`, which the lab cfg alone compiles. Each is a thin caller: its
//! file and store work is the lab door's (`kestrike::host::lab`), and it constructs no gate and opens no device
//! or port.
//!
//! - `init --config FILE`, once a host: it loads the configuration, admits the places of the configuration
//!   and of its key file, takes the state directory's owner lock, and writes, each only where absent, the
//!   principal key file, the host key and the assignment the host signs for its own instance and the volume of
//!   its mappings. A file that stands is kept only where a start accepts it: over a key file the key source
//!   refuses, or an assignment that does not verify, `init` ends short and writes nothing. It never writes the
//!   configuration.
//! - `reset --config FILE`, at the start of a cycle: it loads the configuration, admits the places of the
//!   configuration and of its key file as `init` does, takes the owner lock, which refuses while another
//!   process holds it, an owner among them, and empties the store's records, its watermark and the volume's
//!   local records. It keeps the
//!   host key, the assignment and the key file, and it seeds nothing. It runs at the start of a lab cycle
//!   alone: a restart and a takeover run none. It neither wipes nor reads the volume.
//!
//! Every other invocation is left to the binary's refusal, as a default build answers it: no serving word
//! stands in this module.
//!
//! The statuses, one table: [`DONE`] for a command that ran to its end, [`REFUSED`] for a command line that is
//! not one of the two forms above and for a configuration that the loader refuses or whose places are not
//! admitted, a host whose user or mount table the admission cannot read among them, and [`FAILED`] for every
//! other end, a held owner
//! lock among them. A refused configuration ends ahead of the owner lock: the loader's refusal and the
//! provision's refusal of the two files' places both stand before it, for `init` and for `reset` alike.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::process::ExitCode;

use kestrike::bind::{Host, OwnerLock};
use kestrike::host::config::Config;
use kestrike::host::lab::lab_provision;

/// The command ran to its end.
pub(crate) const DONE: u8 = 0;
/// The command ended short behind a configuration it accepted.
pub(crate) const FAILED: u8 = 1;
/// The configuration or the command line is refused; nothing was locked or written.
pub(crate) const REFUSED: u8 = 2;

/// The two command lines this module answers.
const USAGE: &str =
    "usage: kestrike-owner init --config FILE\n       kestrike-owner reset --config FILE";

/// What a subcommand reads and writes beside its files: the host, the source of the host's instance, and the
/// two streams it prints to.
pub(crate) struct Lab<'a> {
    pub(crate) host: &'a Host,
    pub(crate) instance: &'a dyn Fn() -> Option<String>,
    pub(crate) out: &'a mut dyn Write,
    pub(crate) err: &'a mut dyn Write,
}

/// The process's own invocation: the status of `init` or `reset`, or `None` for an invocation whose first word
/// is neither, which the binary refuses.
pub(crate) fn invoked() -> Option<ExitCode> {
    let host = Host::system();
    let instance = || host.instance_and_boot().map(|(instance, _)| instance);
    let (mut out, mut err) = (io::stdout().lock(), io::stderr().lock());
    let mut lab = Lab {
        host: &host,
        instance: &instance,
        out: &mut out,
        err: &mut err,
    };
    lab.invoked(std::env::args_os().skip(1)).map(ExitCode::from)
}

impl Lab<'_> {
    /// The status of the subcommand `words` name, or `None` where their first word is neither `init` nor
    /// `reset`.
    pub(crate) fn invoked(&mut self, words: impl Iterator<Item = OsString>) -> Option<u8> {
        let words: Vec<OsString> = words.collect();
        let (command, rest) = words.split_first()?;
        let run: fn(&mut Self, &Path) -> u8 = match command.to_str()? {
            "init" => Self::init,
            "reset" => Self::reset,
            _ => return None,
        };
        let status = match rest {
            [flag, file] if flag == "--config" => run(self, Path::new(file)),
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

    /// The configuration at `path`, or the status of its refusal.
    fn configured(&mut self, command: &str, path: &Path) -> Result<Config, u8> {
        Config::load(path).map_err(|refusal| {
            let line = format!("{command}: the configuration is refused: {refusal:?}");
            self.ended(REFUSED, line)
        })
    }

    /// The owner lock of `config`'s state directory, or the status of its refusal.
    fn locked(&mut self, command: &str, config: &Config) -> Result<OwnerLock, u8> {
        OwnerLock::acquire(&config.state).map_err(|error| {
            let line = match error.kind() {
                io::ErrorKind::WouldBlock => {
                    format!("{command}: refused: the state directory's lock is held")
                }
                _ => format!("{command}: the state directory's lock: {error}"),
            };
            self.ended(FAILED, line)
        })
    }

    fn init(&mut self, path: &Path) -> u8 {
        let config = match self.configured("init", path) {
            Ok(config) => config,
            Err(status) => return status,
        };
        let provision = match lab_provision(path, &config, self.host) {
            Ok(provision) => provision,
            Err(refusal) => {
                let line = format!("init: the configuration is refused: {refusal}");
                return self.ended(REFUSED, line);
            }
        };
        let Some(instance) = (self.instance)() else {
            return self.ended(FAILED, "init: the host's instance cannot be read");
        };
        let lock = match self.locked("init", &config) {
            Ok(lock) => lock,
            Err(status) => return status,
        };
        // The lock is released ahead of the line, so a stream that blocks holds no owner out.
        let ended = provision.write(&lock, &instance);
        drop(lock);
        match ended {
            Ok(files) => self.ended(DONE, format!("init: {files}")),
            Err(ended) => self.ended(FAILED, format!("init: {ended}")),
        }
    }

    fn reset(&mut self, path: &Path) -> u8 {
        let config = match self.configured("reset", path) {
            Ok(config) => config,
            Err(status) => return status,
        };
        // The places `init` admits: a reset removes every regular file of the store directory, and neither the
        // configuration nor its key file stands there. The admitted value is what resets.
        let provision = match lab_provision(path, &config, self.host) {
            Ok(provision) => provision,
            Err(refusal) => {
                let line = format!("reset: the configuration is refused: {refusal}");
                return self.ended(REFUSED, line);
            }
        };
        let mut lock = match self.locked("reset", &config) {
            Ok(lock) => lock,
            Err(status) => return status,
        };
        let ended = provision.reset(&mut lock);
        drop(lock);
        match ended {
            Ok(removed) => self.ended(DONE, format!("reset: {removed} entries removed")),
            Err(ended) => self.ended(FAILED, format!("reset: {ended}")),
        }
    }
}
