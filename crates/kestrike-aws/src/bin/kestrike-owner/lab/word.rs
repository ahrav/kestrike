//! `zone-word`: the word this lab host gives the service of its zone, that it is a lab host of that zone.
//!
//! `zone-word --config FILE --host N --out PATH` loads the configuration and admits its places as `init`
//! does, reads the host's instance and boot as `init` does, takes the state directory's owner lock without
//! waiting, asks the host whether it built this binary (`BuiltHere::ask`), holds the state directory's mappings
//! to that instance and boot as a start of `run` does (`Mappings::check_current`), takes the volume those
//! mappings bind, and has the kernel crate
//! make the word (`kestrike::host::lab::lab_zone_word`): the host's
//! number `N`, and the instance, the volume and the zone of the state directory's assignment, which verifies
//! under the host key beside it and names the instance this host shows and the volume its mappings bind,
//! sealed under that key's report key. A
//! state directory that another machine made gives no word here. `N` is the number under which the zone's
//! directory lists this host. A number of another host harms nothing: the service reads such a word as a seal
//! that does not hold for that host and finds no word for this one. The command gets the word's bytes alone:
//! the host key and the assignment stay in the kernel crate's call and leave the host in no form.
//!
//! Behind the lock's release it writes the bytes to `PATH` as one new file and syncs it. It puts nothing in
//! the place of an entry that stands there, a link among them, and the file's mode is the process's own for a
//! new file: the word holds no key. It starts nothing, opens no device, store or port and constructs no gate.
//! The operator carries the file to the place where the zone's service reads its words, under that service's
//! own rule of owner and mode.
//!
//! The statuses are the lab module's: `DONE` for a word that stands in its file, `REFUSED` for another
//! command line and for a configuration the loader refuses or whose places are not admitted, and `FAILED`
//! for a host whose instance or boot cannot be read, a lock that is held, a binary that another host built,
//! mappings of another instance or boot or with no volume, an assignment that does not verify or that names
//! another instance than the host shows or another volume than the mappings bind, and a file that was not
//! written, one that stands among them.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

use kestrike::failover::records::Host;
use kestrike::host::lab::{lab_provision, lab_zone_word};

use super::acts::number;
use super::{DONE, FAILED, Lab, REFUSED};

const WORD: &str = "zone-word";

/// The command line of `zone-word`, and below it what the word is: the help a refused command line prints.
const USAGE: &str = "usage: kestrike-owner zone-word --config FILE --host N --out PATH\n       a lab build's word for the service of its zone: N is this host's number in the zone's directory, and PATH takes the word as one new file";

struct Words<'a> {
    config: &'a Path,
    host: Host,
    out: &'a Path,
}

impl<'a> Words<'a> {
    fn read(rest: &'a [OsString]) -> Option<Self> {
        let [config, file, host, listed, out, path] = rest else {
            return None;
        };
        if config != "--config" || host != "--host" || out != "--out" {
            return None;
        }
        Some(Self {
            config: Path::new(file),
            host: Host::new(number(listed)?)?,
            out: Path::new(path),
        })
    }
}

/// Writes `bytes` to `path` as one new file and syncs it: the open fails where an entry stands at `path`, a
/// link that names nothing among them.
fn written(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

impl Lab<'_> {
    pub(super) fn word(&mut self, word: &str, rest: &[OsString]) -> Option<u8> {
        if word != WORD {
            return None;
        }
        let Some(words) = Words::read(rest) else {
            return Some(self.ended(REFUSED, USAGE));
        };
        Some(self.worded(&words).unwrap_or_else(|status| status))
    }

    fn worded(&mut self, words: &Words<'_>) -> Result<u8, u8> {
        let (_, config) = self.admitted(WORD, lab_provision(words.config, self.host))?;
        // One read of the host's identity ahead of the lock, by the reader a bind stamps its record by.
        let Some((instance, boot)) = (self.identity)() else {
            let unread = format!("{WORD}: the host's instance or its boot cannot be read");
            return Err(self.ended(FAILED, unread));
        };
        let (lock, swept) = self.locked(WORD, &config)?;
        let made = (self.built)(self.host)
            .map_err(|refused| refused.to_string())
            .and_then(|here| {
                let mappings = lock
                    .mappings()
                    .map_err(|error| format!("the mappings: {error:?}"))?;
                mappings.check_current(&instance, &boot).map_err(|other| {
                    format!("the mappings are not this host's from this boot: {other:?}")
                })?;
                let mapped = mappings.nvme.ok_or("the mappings record no volume")?;
                lab_zone_word(&lock, here, words.host, &instance, &mapped.volume)
                    .map_err(|error| format!("the assignment: {error:?}"))
            });
        drop(lock);
        self.swept(WORD, &swept, &config.state);
        let bytes = made.map_err(|short| self.ended(FAILED, format!("{WORD}: {short}")))?;
        let (host, out) = (words.host.get(), words.out.display());
        match written(words.out, &bytes) {
            Ok(()) => Ok(self.ended(
                DONE,
                format!("{WORD}: the word of host {host} is written to {out}"),
            )),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(self.ended(
                FAILED,
                format!("{WORD}: refused: {out} stands, and a word goes to a new file alone"),
            )),
            Err(error) => Err(self.ended(FAILED, format!("{WORD}: {out}: {error}"))),
        }
    }
}
