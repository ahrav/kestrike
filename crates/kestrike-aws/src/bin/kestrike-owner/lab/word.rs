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
//! `zone-word --config FILE --host N --out PATH none` asks, by its last word, for the word of a host that
//! binds no volume, whose volume field is zero throughout. The command makes it on the same evidence but for
//! the volume: the mappings' record is absent, or it reads, is this host's from this boot and binds no volume.
//! A record is absent where its read and a look at its name under the lock both find nothing, as a release
//! reads it; a record that does not read, a link at its name among them, is not absent and gives no word.
//! Over an absent record nothing is held to the boot. The assignment may name the volume the host is to get:
//! the word does not state it, and the command's line says so. The word `none` is the one way to that word:
//! without it a host whose mappings record no volume gets none, and with it a host whose mappings bind a
//! volume gets none and is told its call, the one without `none`, so a host that binds a volume hands in no
//! word of no volume by this command. An owner's
//! directory below a drive's record binds no volume of its own while its host holds the drive, so under `none`
//! the command looks at the record above the state directory as well (`drive_above`) and gives no word for such
//! a directory, or where that record does not read. The
//! command reads the records and no device: a host that holds a volume and whose record was removed, its own
//! or the one above an owner's directory, gets the
//! word of no volume under `none`, and nobody then names its volume.
//!
//! A host that is listed ahead of its volume holds a host key and no assignment, as `init` with `none` leaves
//! it. For it the command with `none` makes that word on the host key, the instance the host shows and the
//! zone that the host's metadata names, which it reads as `init` reads it and ahead of the lock (KEY-AHEAD of
//! the word's module). The assignment is absent where its read and a look at its name under the lock both
//! find nothing; one that stands verifies and names the instance the host shows, or the command gives no
//! word, as before. A host with no assignment whose zone cannot be read gets no word, and the line says so:
//! no zone is taken from a file or a name. The word states the instance the running host shows, so a state
//! directory copied from another host gives no word that a zone takes: the zone holds a word to the instance
//! that its directory lists for the host's number.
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
//! mappings of another instance or boot, mappings with no volume in a call without `none` and with one in a
//! call with it, a record that does not read, an owner's directory below a drive's record in a call with
//! `none`, an assignment that does not verify or that names
//! another instance than the host shows or another volume than the mappings bind, a call with `none` over no
//! assignment on a host whose zone cannot be read, and a file that was not
//! written, one that stands among them.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Write};
use std::path::Path;

use kestrike::bind::{MappingsError, OwnerLock, drive_above, mappings_path};
use kestrike::failover::admission::AdmissionError;
use kestrike::failover::identity::is_az;
use kestrike::failover::records::Host;
use kestrike::host::lab::{lab_provision, lab_zone_word};

use super::acts::number;
use super::{DONE, FAILED, Lab, REFUSED, ZONE};

const WORD: &str = "zone-word";
/// The last word of a command line that asks for the word of a host that binds no volume.
const NONE: &str = "none";

/// The command line of `zone-word`, and below it what the word is: the help a refused command line prints.
const USAGE: &str = "usage: kestrike-owner zone-word --config FILE --host N --out PATH [none]\n       a lab build's word for the service of its zone: N is this host's number in the zone's directory, and PATH takes the word as one new file; the last word none asks for the word of a host that binds no volume, which states none";

struct Words<'a> {
    config: &'a Path,
    host: Host,
    out: &'a Path,
    /// Whether the command line ends with [`NONE`].
    none: bool,
}

impl<'a> Words<'a> {
    fn read(rest: &'a [OsString]) -> Option<Self> {
        let (line, none) = match rest {
            [line @ .., last] if rest.len() == 7 && last == NONE => (line, true),
            line => (line, false),
        };
        let [config, file, host, listed, out, path] = line else {
            return None;
        };
        if config != "--config" || host != "--host" || out != "--out" {
            return None;
        }
        Some(Self {
            config: Path::new(file),
            host: Host::new(number(listed)?)?,
            out: Path::new(path),
            none,
        })
    }
}

/// The volume that the mappings of the state directory `state` bind on the host that shows `instance` and
/// `boot`, for a full word, or `None` for the word of no volume, which `none` asks for.
///
/// # Errors
///
/// The line of a record that does not read, of one of another instance or boot, of one that binds no volume
/// in a call without `none`, and of one that binds a volume in a call with it. An absent record is an error of
/// the read in a call without `none`. In a call with it the record is absent, and no error, where the read
/// and a look at the record's name through the lock's directory both find nothing, which is how a release
/// reads an absent record: a `NotFound` from elsewhere in the read leaves the name standing. A call with
/// `none` also ends with its line where `state` is an owner's directory below a drive's record, which binds
/// the volume that this host holds, and where the record above `state` does not read.
fn bound(
    lock: &OwnerLock,
    state: &Path,
    (instance, boot): (&str, &str),
    none: bool,
) -> Result<Option<String>, String> {
    let unrecorded = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    let unlisted = || {
        let record = mappings_path(state);
        let looked = (record.file_name()).map(|name| lock.directory().link_metadata(name));
        looked.is_some_and(|looked| looked.is_err_and(|look| unrecorded(&look)))
    };
    let mapped = match lock.mappings() {
        Ok(mappings) => {
            mappings.check_current(instance, boot).map_err(|other| {
                format!("the mappings are not this host's from this boot: {other:?}")
            })?;
            mappings.nvme.map(|nvme| nvme.volume)
        }
        Err(MappingsError::Io(read)) if none && unrecorded(&read) && unlisted() => None,
        Err(error) => return Err(format!("the mappings: {error:?}")),
    };
    let unasked = format!(
        "and the word {NONE} is for a host that binds none: this host gives its word by the call \
         without {NONE}"
    );
    match (mapped, none) {
        (Some(volume), false) => Ok(Some(volume)),
        (None, false) => Err("the mappings record no volume".to_owned()),
        (Some(_), true) => Err(format!("the mappings bind a volume, {unasked}")),
        (None, true) => {
            let own = std::fs::canonicalize(state);
            let own = own.map_err(|error| format!("the state directory: {error}"))?;
            match drive_above(&own) {
                Ok(None) => Ok(None),
                Ok(Some(_)) => Err(format!(
                    "the state directory is an owner's below a drive's record, which binds a volume, \
                     {unasked} over the drive's directory"
                )),
                Err(error) => Err(format!(
                    "the record above the state directory did not read: {error:?}"
                )),
            }
        }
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
        // Under `none` the zone, read as `init` reads it and ahead of the lock, so a metadata request that
        // waits holds no owner out. The maker states it only for a host with no assignment: where one
        // stands, its zone is stated, and a read that failed changes nothing.
        let read = (words.none).then(|| self.metadata.get(ZONE).ok());
        let read = read.flatten().map(|zone| zone.trim().to_owned());
        let read = read.filter(|zone| is_az(zone));
        let (lock, swept) = self.locked(WORD, &config)?;
        let made = (self.built)(self.host)
            .map_err(|refused| refused.to_string())
            .and_then(|here| {
                let mapped = bound(&lock, &config.state, (&instance, &boot), words.none)?;
                let (mapped, read) = (mapped.as_deref(), read.as_deref());
                let word = lab_zone_word(&lock, here, words.host, &instance, mapped, read);
                let word = word.map_err(|error| match error {
                    AdmissionError::Az => {
                        "no assignment stands, and the host's zone cannot be read".to_owned()
                    }
                    error => format!("the assignment: {error:?}"),
                })?;
                // Behind a word that was made, an assignment that does not read is the absent one.
                Ok((word, lock.verified_assignment().is_ok()))
            });
        drop(lock);
        self.swept(WORD, &swept, &config.state);
        let made = made.map_err(|short| self.ended(FAILED, format!("{WORD}: {short}")))?;
        let (bytes, assigned) = made;
        let (host, out) = (words.host.get(), words.out.display());
        let stated = match (words.none, assigned) {
            (true, true) => {
                ": it states that this host binds no volume, and not the volume that its assignment names"
            }
            (true, false) => {
                ": it states that this host binds no volume, on its host key, the instance it shows and the zone its metadata names: no assignment stands"
            }
            (false, _) => "",
        };
        match written(words.out, &bytes) {
            Ok(()) => Ok(self.ended(
                DONE,
                format!("{WORD}: the word of host {host} is written to {out}{stated}"),
            )),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Err(self.ended(
                FAILED,
                format!("{WORD}: refused: {out} stands, and a word goes to a new file alone"),
            )),
            Err(error) => Err(self.ended(FAILED, format!("{WORD}: {out}: {error}"))),
        }
    }
}
