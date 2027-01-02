use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::{fmt, io};

use kestrike::failover::records::Host;
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::directory::{Follows, SuccessionRefusal};
use kestrike_aws::sha256_hex;

use crate::base::{self, Named, Unbased};
use crate::change::{self, Keyed, Unkept};
use crate::config::{self, ConfigError, Target};
use crate::directory::{self, DirectoryError, SUCCESSION};
use crate::file::{self, Access, FileError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prior {
    pub path: PathBuf,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Words {
    pub prior: Option<Prior>,
    pub retire: Vec<Host>,
    pub lost: Vec<Host>,
    pub uncompared: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    Repeats(u64),
    Succeeds(Vec<String>),
    First(Vec<String>),
    Uncompared { fails: String, listing: Vec<String> },
}

#[derive(Debug, PartialEq, Eq)]
pub struct Checked {
    pub zone: Zone,
    pub compared: PathBuf,
    pub disks: usize,
    pub change: Change,
    /// `check` prints a line for each host an edit adds or activates outside the file's zone.
    pub outside: Vec<String>,
    pub digest: String,
}

const ALONE: &str =
    "the candidate is compared with no earlier directory and passes the directory file's checks: ";

impl fmt::Display for Checked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let compared = self.compared.display();
        write!(f, "zone {}; ", self.zone.0)?;
        if self.disks > 0 {
            write!(f, "disks listed: {}; ", self.disks)?;
        }
        let admits = format!("a loop that last admitted directory file {compared} admits it: ");
        match &self.change {
            Change::Repeats(version) => write!(
                f,
                "{admits}it repeats version {version}, with the same listing and keys"
            ),
            Change::Succeeds(phrases) => match phrases.as_slice() {
                // `phrases` opens with the version and ends with the host count.
                [version, hosts] => {
                    write!(f, "{admits}{version}; the version alone changed; {hosts}")
                }
                _ => write!(f, "{admits}{}", phrases.join("; ")),
            },
            Change::First(listing) => write!(
                f,
                "no directory file stands at {compared}, so {ALONE}{}",
                listing.join("; ")
            ),
            Change::Uncompared { fails, listing } => write!(
                f,
                "{}; under `--uncompared` {ALONE}{}",
                uncompared(&self.compared, fails),
                listing.join("; ")
            ),
        }
    }
}

fn uncompared(compared: &Path, fails: &dyn fmt::Display) -> String {
    format!(
        "uncompared: it passes the directory file's checks, and directory file {} fails one: {fails}",
        compared.display()
    )
}

#[derive(Debug)]
pub enum Unread {
    File(DirectoryError),
    Zone { config: Zone, file: Zone },
}

impl fmt::Display for Unread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(error) => write!(f, "{error}"),
            Self::Zone { config, file } => {
                write!(
                    f,
                    "zone {}, the configuration's zone is {}",
                    file.0, config.0
                )
            }
        }
    }
}

/// Each variant explains why the retirement rule refuses `--lost` for a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlost {
    /// `--lost` requires the candidate to set the host to `retired`.
    Unretired,
    /// The compared directory lists the host `draining`, which `--retire` alone retires.
    Drained,
    /// `--lost` requires comparison with an earlier directory.
    Uncompared,
}

#[derive(Debug)]
pub enum Refused {
    Config(ConfigError),
    State(PathBuf, io::Error),
    Candidate(Unread),
    Uncompared(PathBuf, Unread),
    Succession(PathBuf, SuccessionRefusal),
    Retire {
        unnamed: Vec<Host>,
        unretired: Vec<Host>,
        undrained: Vec<Host>,
        unlost: Vec<(Host, Unlost)>,
    },
    Compared(PathBuf),
    Pair,
    Base(Box<Unbased>),
    Unkept {
        compared: PathBuf,
        fails: String,
        unkept: Vec<Unkept>,
    },
    Version {
        configured: PathBuf,
        stood: u64,
        version: u64,
    },
    PriorDigest {
        prior: PathBuf,
        read: String,
        asked: String,
    },
    Start,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(error) => write!(f, "{error}"),
            Self::State(state, error) => write!(
                f,
                "refused: the state directory {} could not be read: {error}; the directory file's place was not \
                 compared with it",
                state.display()
            ),
            Self::Candidate(error) => {
                write!(f, "failed a check of the directory file: {error}")
            }
            Self::Uncompared(compared, error) => f.write_str(&uncompared(compared, error)),
            Self::Succession(compared, refusal) => write!(
                f,
                "refused by succession ({refusal:?}) over directory file {}; {SUCCESSION}",
                compared.display()
            ),
            Self::Retire {
                unnamed,
                unretired,
                undrained,
                unlost,
            } => {
                let unnamed = unnamed.iter().map(|host| {
                    let host = host.get();
                    format!(
                        "it sets host {host} to `retired` and no `--retire {host}` names that host"
                    )
                });
                let unretired = unretired.iter().map(|host| {
                    format!(
                        "`--retire {}` names a host that it does not set to `retired`",
                        host.get()
                    )
                });
                let undrained = undrained.iter().map(|host| {
                    let host = host.get();
                    format!(
                        "it sets host {host} to `retired`, which the compared directory does not list `draining`, \
                         and no `--lost {host}` names that host"
                    )
                });
                let unlost = unlost.iter().map(|(host, cause)| {
                    let host = host.get();
                    match cause {
                        Unlost::Unretired => {
                            format!("`--lost {host}` names a host that it does not set to `retired`")
                        }
                        Unlost::Drained => format!(
                            "`--lost {host}` names a host that the compared directory lists `draining`, which \
                             `--retire {host}` alone retires"
                        ),
                        Unlost::Uncompared => format!(
                            "`--lost {host}` names a host where the candidate is compared with no earlier \
                             directory, which lists no state for it"
                        ),
                    }
                });
                let parts: Vec<String> = unnamed
                    .chain(unretired)
                    .chain(undrained)
                    .chain(unlost)
                    .collect();
                write!(
                    f,
                    "refused by the retirement rule: {}; every later directory keeps a retired host retired",
                    parts.join("; ")
                )
            }
            Self::Compared(compared) => write!(
                f,
                "refused: `--uncompared` admits a candidate over a compared file that fails a check, and {} holds \
                 no such file",
                compared.display()
            ),
            Self::Pair => f.write_str(
                "refused: `--prior` compares the candidate with a kept copy and `--uncompared` with nothing, so \
                 the two exclude each other",
            ),
            Self::Base(unbased) => write!(f, "{unbased}"),
            Self::Unkept {
                compared,
                fails,
                unkept,
            } => {
                let parts: Vec<String> = unkept.iter().map(ToString::to_string).collect();
                write!(
                    f,
                    "refused: under `--uncompared` a candidate keeps every host and every shard that directory file \
                     {} lists, with its row and its keys, and the file's `zone_hold` and `host_roles_max`, and \
                     changes only what the file's error names; {}; the error reads: {fails}",
                    compared.display(),
                    parts.join("; ")
                )
            }
            Self::Version {
                configured,
                stood,
                version,
            } => write!(
                f,
                "refused: it has version {version}, and a repair takes a version above {stood}, the version of \
                 directory file {}, which it replaces",
                configured.display()
            ),
            Self::PriorDigest { prior, read, asked } => write!(
                f,
                "refused: the bytes of {} have SHA-256 {read}, and `--prior-sha256` names {asked}",
                prior.display()
            ),
            Self::Start => f.write_str(
                "refused: it lists no shard and the configuration gives no `population_cap`, so a start that \
                 reads it as its first directory refuses it (`Zero(PopulationCap)`)",
            ),
        }
    }
}

fn keyed(bytes: &[u8], zone: Zone) -> Result<Keyed, Unread> {
    let keyed = directory::checked(bytes).map_err(Unread::File)?;
    let file = keyed.0.zone();
    if file != zone {
        return Err(Unread::Zone { config: zone, file });
    }
    Ok(keyed)
}

pub(crate) fn unread(error: FileError) -> Unread {
    Unread::File(DirectoryError::File(error))
}

/// A successful file read yields `Some(sha256_hex(&bytes))` even when the directory's checks fail. A file read
/// error yields `None`.
pub fn read(path: &Path, zone: Zone) -> (Option<String>, Result<Keyed, Unread>) {
    match file::read(path, directory::LIMIT, Access::Private) {
        Ok(bytes) => (Some(sha256_hex(&bytes)), keyed(&bytes, zone)),
        Err(error) => (None, Err(unread(error))),
    }
}

pub(crate) enum Held {
    Absent,
    Bytes(Vec<u8>),
    Failed(FileError),
}

pub(crate) struct Place {
    pub(crate) directory: File,
    pub(crate) parent: PathBuf,
    pub(crate) name: OsString,
}

impl Place {
    pub(crate) fn at(&self, name: &std::ffi::OsStr) -> PathBuf {
        PathBuf::from(format!(
            "/proc/thread-self/fd/{}",
            self.directory.as_raw_fd()
        ))
        .join(name)
    }

    pub(crate) fn identity(&self) -> io::Result<file::Place> {
        let meta = self.directory.metadata()?;
        Ok((meta.dev(), meta.ino()))
    }

    pub(crate) fn standing(&self) -> Held {
        let path = self.at(&self.name);
        let missing = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
        match file::read(&path, directory::LIMIT, Access::Private) {
            Ok(bytes) => Held::Bytes(bytes),
            Err(FileError::Io(error))
                if missing(&error)
                    && path.symlink_metadata().is_err_and(|error| missing(&error)) =>
            {
                Held::Absent
            }
            Err(error) => Held::Failed(error),
        }
    }
}

pub(crate) fn place(target: &Target) -> Result<Place, Refused> {
    let configured = &target.directory;
    let failed =
        |error: io::Error| Refused::Uncompared(configured.clone(), unread(FileError::Io(error)));
    let raw = configured.as_os_str().as_bytes();
    let last = raw.rsplit(|byte| *byte == b'/').next();
    let named = match configured.components().next_back() {
        Some(Component::Normal(name)) if last == Some(name.as_bytes()) => Some(name.to_owned()),
        _ => None,
    };
    let (Some(name), Some(parent)) = (named, configured.parent()) else {
        let cause = "the configured path does not end in a file's name";
        return Err(failed(io::Error::new(io::ErrorKind::InvalidInput, cause)));
    };
    if !configured.is_absolute() {
        return Err(Refused::Uncompared(
            configured.clone(),
            unread(FileError::Relative),
        ));
    }
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY)
        .open(parent)
        .map_err(failed)?;
    let place = Place {
        directory,
        parent: parent.to_owned(),
        name,
    };
    let state = match crate::state::place(&target.state) {
        Ok(state) => state,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(place),
        Err(error) => return Err(Refused::State(target.state.clone(), error)),
    };
    let walk = file::passed(parent).map_err(|error| match error {
        FileError::Io(error) => failed(error),
        other => Refused::Uncompared(configured.clone(), unread(other)),
    })?;
    let held = place.identity().map_err(failed)?;
    let passed = walk
        .passed
        .iter()
        .chain([&walk.file])
        .map(file::Held::place);
    if passed.chain([held]).any(|passed| passed == state) {
        let inside = ConfigError::InState(Some("directory"), target.state.clone());
        return Err(Refused::Config(inside));
    }
    Ok(place)
}

pub(crate) fn prior(
    target: &Target,
    words: &Words,
    standing: &Held,
    now_us: u64,
) -> Result<Option<(PathBuf, Held)>, Refused> {
    let Some(Prior { path, sha256 }) = &words.prior else {
        return Ok(None);
    };
    if words.uncompared {
        return Err(Refused::Pair);
    }
    let held = match file::read(path, directory::LIMIT, Access::Private) {
        Ok(bytes) => {
            let read = sha256_hex(&bytes);
            if read != *sha256 {
                return Err(Refused::PriorDigest {
                    prior: path.clone(),
                    read,
                    asked: sha256.clone(),
                });
            }
            let stands = match standing {
                Held::Bytes(bytes) => Some(sha256_hex(bytes)),
                Held::Absent | Held::Failed(_) => None,
            };
            let named = Named {
                prior: path,
                sha256: &read,
                stands: stands.as_deref(),
            };
            let unbased = |unbased| Refused::Base(Box::new(unbased));
            let document = base::read(target).map_err(unbased)?;
            document.takes(&named, target, now_us).map_err(unbased)?;
            Held::Bytes(bytes)
        }
        Err(error) => Held::Failed(error),
    };
    Ok(Some((path.clone(), held)))
}

fn followed(next: &Keyed, held: &Keyed, compared: &Path, lost: &[Host]) -> Result<Change, Refused> {
    match next.0.follows(&held.0) {
        Ok(Follows::Repeats) => Ok(Change::Repeats(next.0.version())),
        Ok(Follows::Succeeds) => {
            let mut phrases = change::phrases(next, held);
            let lost = lost.iter().filter_map(|host| next.0.host(*host));
            let at = phrases.len().saturating_sub(1);
            phrases.splice(at..at, lost.map(change::lost));
            Ok(Change::Succeeds(phrases))
        }
        Err(refusal) => Err(Refused::Succession(compared.to_owned(), refusal)),
    }
}

pub(crate) fn judge(
    target: &Target,
    candidate: &[u8],
    standing: Held,
    prior: Option<(PathBuf, Held)>,
    words: &Words,
) -> Result<Checked, Refused> {
    if words.uncompared && (prior.is_some() || words.prior.is_some()) {
        return Err(Refused::Pair);
    }
    let zone = target.zone;
    let next = keyed(candidate, zone).map_err(Refused::Candidate)?;
    let configured = target.directory.clone();
    let (standing, stood, rows) = match standing {
        Held::Absent => (None, None, None),
        Held::Bytes(bytes) => match keyed(&bytes, zone) {
            Ok(held) => {
                let stood = held.0.version();
                (Some(Ok(held)), Some(stood), None)
            }
            Err(error) => {
                let rows = directory::rows(&bytes);
                let stood = rows.as_ref().map(|rows| rows.version);
                (Some(Err(error)), stood, rows)
            }
        },
        Held::Failed(error) => (Some(Err(unread(error))), None, None),
    };
    let repair = prior.is_some() || words.uncompared;
    let (compared, change, held) = match (prior, standing) {
        (Some((path, read)), _) => {
            let kept = match read {
                Held::Bytes(bytes) => keyed(&bytes, zone),
                Held::Failed(error) => Err(unread(error)),
                Held::Absent => Err(unread(FileError::Io(io::ErrorKind::NotFound.into()))),
            };
            let kept = match kept {
                Ok(kept) => kept,
                Err(error) => return Err(Refused::Uncompared(path, error)),
            };
            let change = followed(&next, &kept, &path, &words.lost)?;
            (path, change, Some(kept))
        }
        (None, Some(Ok(_)) | None) if words.uncompared => {
            return Err(Refused::Compared(configured));
        }
        (None, None) => (configured, Change::First(change::listing(&next)), None),
        (None, Some(Err(error))) if words.uncompared => {
            let fails = error.to_string();
            let named = match &error {
                Unread::File(error) => directory::named(error),
                Unread::Zone { .. } => None,
            };
            let kept = |rows| change::unkept(&next, rows, named);
            let mut unkept = rows.as_ref().map_or_else(Vec::new, kept);
            if matches!(error, Unread::File(_)) && rows.is_some_and(|rows| rows.zone != zone) {
                unkept.push(Unkept::Value("zone"));
            }
            // A loop of a build that reads the lower format alone refuses every file of a higher one.
            if let Unread::File(DirectoryError::Disks(format)) = &error
                && file::format(candidate).ok() != Some(*format)
            {
                unkept.push(Unkept::Value("format"));
            }
            if !unkept.is_empty() {
                return Err(Refused::Unkept {
                    compared: configured,
                    fails,
                    unkept,
                });
            }
            let listing = change::listing(&next);
            (configured, Change::Uncompared { fails, listing }, None)
        }
        (None, Some(Err(error))) => return Err(Refused::Uncompared(configured, error)),
        (None, Some(Ok(held))) => {
            let change = followed(&next, &held, &configured, &words.lost)?;
            (configured, change, Some(held))
        }
    };
    if let (true, Some(stood)) = (repair, stood)
        && next.0.version() <= stood
    {
        return Err(Refused::Version {
            configured: target.directory.clone(),
            stood,
            version: next.0.version(),
        });
    }
    let started = matches!(change, Change::First(_) | Change::Uncompared { .. });
    if started && !target.capped && next.0.shards().is_empty() {
        return Err(Refused::Start);
    }
    let outside = match (&change, &held) {
        (Change::Succeeds(_), Some(held)) => change::outside(&next, held),
        _ => Vec::new(),
    };
    let retired = change::retired(&next, held.as_ref());
    let undrained = held
        .as_ref()
        .map_or_else(Vec::new, |held| change::undrained(&retired, held));
    let apart = |from: &[Host], other: &[Host]| -> Vec<Host> {
        let lacking = from.iter().filter(|host| !other.contains(host));
        lacking.copied().collect()
    };
    let (unnamed, unretired) = (
        apart(&retired, &words.retire),
        apart(&words.retire, &retired),
    );
    let (undrained, unlost) = (
        apart(&undrained, &words.lost),
        apart(&words.lost, &undrained),
    );
    let cause = |host: &Host| match &held {
        _ if !retired.contains(host) => Unlost::Unretired,
        Some(_) => Unlost::Drained,
        None => Unlost::Uncompared,
    };
    let unlost: Vec<(Host, Unlost)> = unlost.iter().map(|host| (*host, cause(host))).collect();
    if !(unnamed.is_empty() && unretired.is_empty() && undrained.is_empty() && unlost.is_empty()) {
        return Err(Refused::Retire {
            unnamed,
            unretired,
            undrained,
            unlost,
        });
    }
    let digest = sha256_hex(candidate);
    Ok(Checked {
        zone,
        compared,
        disks: next.0.disks().len(),
        change,
        outside,
        digest,
    })
}

pub fn check(config: &Path, candidate: &Path, words: &Words) -> Result<Checked, Refused> {
    let target = config::target(config).map_err(Refused::Config)?;
    let read = file::read(candidate, directory::LIMIT, Access::Private);
    let bytes = read.map_err(|error| Refused::Candidate(unread(error)))?;
    let standing = place(&target)?.standing();
    let prior = prior(&target, words, &standing, crate::run::wall_us())?;
    judge(&target, &bytes, standing, prior, words)
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
