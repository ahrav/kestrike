use std::path::{Path, PathBuf};
use std::{fmt, io};

use kestrike::failover::records::Host;
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::directory::{Follows, SuccessionRefusal};

use crate::change::{self, Keyed};
use crate::config::{self, ConfigError};
use crate::directory::{self, DirectoryError, SUCCESSION};
use crate::file::{self, Access, FileError};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Words {
    pub prior: Option<PathBuf>,
    pub retire: Vec<Host>,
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
    pub compared: PathBuf,
    pub change: Change,
    pub digest: String,
}

const FIRST: &str =
    "a run that starts on it admits it as its first directory, compared with no earlier directory";

impl fmt::Display for Checked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let compared = self.compared.display();
        let admits = format!("a loop that last admitted directory file {compared} admits it: ");
        match &self.change {
            Change::Repeats(version) => write!(
                f,
                "{admits}it repeats version {version}, with the same listing and keys"
            ),
            Change::Succeeds(phrases) => {
                let alone = match phrases.len() {
                    1 => "; the version alone changed",
                    _ => "",
                };
                write!(f, "{admits}{}{alone}", phrases.join("; "))
            }
            Change::First(listing) => write!(
                f,
                "no directory file stands at {compared}, so {FIRST}: {}",
                listing.join("; ")
            ),
            Change::Uncompared { fails, listing } => write!(
                f,
                "{}; under `--uncompared` {FIRST}: {}",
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

#[derive(Debug)]
pub enum Refused {
    Config(ConfigError),
    Candidate(Unread),
    Uncompared(PathBuf, Unread),
    Succession(PathBuf, SuccessionRefusal),
    Retire {
        unnamed: Vec<Host>,
        unretired: Vec<Host>,
    },
    Compared(PathBuf),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(error) => write!(f, "{error}"),
            Self::Candidate(error) => {
                write!(f, "failed a check of the directory file: {error}")
            }
            Self::Uncompared(compared, error) => f.write_str(&uncompared(compared, error)),
            Self::Succession(compared, refusal) => write!(
                f,
                "refused by succession ({refusal:?}) over directory file {}; {SUCCESSION}",
                compared.display()
            ),
            Self::Retire { unnamed, unretired } => {
                let unnamed = unnamed.iter().map(|host| {
                    let host = host.get();
                    format!(
                        "it sets host {host} to `retired` and no `--retire {host}` names that host"
                    )
                });
                let unretired = unretired.iter().map(|host| {
                    format!(
                        "`--retire {}` names a host that it leaves in another state",
                        host.get()
                    )
                });
                let parts: Vec<String> = unnamed.chain(unretired).collect();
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

pub fn read(path: &Path, zone: Zone) -> Result<Keyed, Unread> {
    let bytes = file::read(path, directory::LIMIT, Access::Private).map_err(unread)?;
    keyed(&bytes, zone)
}

pub enum Held {
    Absent,
    Bytes(Vec<u8>),
    Failed(FileError),
}

impl Held {
    pub fn of(path: &Path, configured: bool, read: Result<Vec<u8>, FileError>) -> Self {
        let missing = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
        match read {
            Ok(bytes) => Self::Bytes(bytes),
            Err(FileError::Io(error))
                if configured
                    && missing(&error)
                    && path.symlink_metadata().is_err_and(|error| missing(&error)) =>
            {
                Self::Absent
            }
            Err(error) => Self::Failed(error),
        }
    }
}

pub fn judge(
    zone: Zone,
    candidate: &[u8],
    compared: PathBuf,
    held: Held,
    words: &Words,
) -> Result<Checked, Refused> {
    let next = keyed(candidate, zone).map_err(Refused::Candidate)?;
    let held = match held {
        Held::Absent => None,
        Held::Bytes(bytes) => Some(keyed(&bytes, zone)),
        Held::Failed(error) => Some(Err(unread(error))),
    };
    let (change, held) = match held {
        Some(Ok(_)) | None if words.uncompared => return Err(Refused::Compared(compared)),
        None => (Change::First(change::listing(&next)), None),
        Some(Err(error)) if words.uncompared => {
            let (fails, listing) = (error.to_string(), change::listing(&next));
            (Change::Uncompared { fails, listing }, None)
        }
        Some(Err(error)) => return Err(Refused::Uncompared(compared, error)),
        Some(Ok(held)) => match next.0.follows(&held.0) {
            Ok(Follows::Repeats) => (Change::Repeats(next.0.version()), Some(held)),
            Ok(Follows::Succeeds) => (Change::Succeeds(change::phrases(&next, &held)), Some(held)),
            Err(refusal) => return Err(Refused::Succession(compared, refusal)),
        },
    };
    let retired = change::retired(&next, held.as_ref());
    let apart = |from: &[Host], other: &[Host]| -> Vec<Host> {
        let lacking = from.iter().filter(|host| !other.contains(host));
        lacking.copied().collect()
    };
    let (unnamed, unretired) = (
        apart(&retired, &words.retire),
        apart(&words.retire, &retired),
    );
    if !(unnamed.is_empty() && unretired.is_empty()) {
        return Err(Refused::Retire { unnamed, unretired });
    }
    let digest = file::sha256(candidate);
    Ok(Checked {
        compared,
        change,
        digest,
    })
}

pub fn check(config: &Path, candidate: &Path, words: &Words) -> Result<Checked, Refused> {
    let (zone, configured) = config::target(config).map_err(Refused::Config)?;
    let private = |path: &Path| file::read(path, directory::LIMIT, Access::Private);
    let bytes = private(candidate).map_err(|error| Refused::Candidate(unread(error)))?;
    let compared = words.prior.clone().unwrap_or(configured);
    let held = Held::of(&compared, words.prior.is_none(), private(&compared));
    judge(zone, &bytes, compared, held, words)
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
