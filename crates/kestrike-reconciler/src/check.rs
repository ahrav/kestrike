use std::path::{Path, PathBuf};
use std::{fmt, io};

use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::directory::SuccessionRefusal;

use crate::change::{self, Keyed};
use crate::config::{self, ConfigError};
use crate::directory::{self, DirectoryError, SUCCESSION};
use crate::file::FileError;

#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    Repeats(u64),
    Succeeds(Vec<String>),
    First(Vec<String>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Checked {
    pub compared: PathBuf,
    pub change: Change,
}

impl fmt::Display for Checked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let compared = self.compared.display();
        let admits = format!("a loop that last admitted directory file {compared} admits it: ");
        match &self.change {
            Change::Repeats(version) => write!(
                f,
                "{admits}it repeats version {version}, with the same listing and keys"
            ),
            Change::Succeeds(phrases) => write!(f, "{admits}{}", phrases.join("; ")),
            Change::First(listing) => write!(
                f,
                "no directory file stands at {compared}, so a run that starts on it admits it as its first \
                 directory, compared with no earlier directory: {}",
                listing.join("; ")
            ),
        }
    }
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
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(error) => write!(f, "{error}"),
            Self::Candidate(error) => {
                write!(f, "failed a check of the directory file: {error}")
            }
            Self::Uncompared(compared, error) => write!(
                f,
                "uncompared: it passes the directory file's checks, and directory file {} fails one: {error}",
                compared.display()
            ),
            Self::Succession(compared, refusal) => write!(
                f,
                "refused by succession ({refusal:?}) over directory file {}; {SUCCESSION}",
                compared.display()
            ),
        }
    }
}

fn read(path: &Path, zone: Zone) -> Result<Keyed, Unread> {
    let keyed = directory::read_keyed(path).map_err(Unread::File)?;
    let file = keyed.0.zone();
    if file != zone {
        return Err(Unread::Zone { config: zone, file });
    }
    Ok(keyed)
}

fn absent(path: &Path, error: &io::Error) -> bool {
    let missing = |error: &io::Error| error.kind() == io::ErrorKind::NotFound;
    missing(error) && path.symlink_metadata().is_err_and(|error| missing(&error))
}

pub fn check(config: &Path, candidate: &Path, prior: Option<&Path>) -> Result<Checked, Refused> {
    let (zone, configured) = config::target(config).map_err(Refused::Config)?;
    let next = read(candidate, zone).map_err(Refused::Candidate)?;
    let compared = prior.map_or(configured, Path::to_owned);
    let held = match read(&compared, zone) {
        Ok(held) => held,
        Err(Unread::File(DirectoryError::File(FileError::Io(error))))
            if prior.is_none() && absent(&compared, &error) =>
        {
            let change = Change::First(change::listing(&next));
            return Ok(Checked { compared, change });
        }
        Err(error) => return Err(Refused::Uncompared(compared, error)),
    };
    let change = if next.0.repeats(&held.0) {
        Change::Repeats(next.0.version())
    } else {
        match next.0.succeeds(&held.0) {
            Ok(()) => Change::Succeeds(change::phrases(&next, &held)),
            Err(refusal) => return Err(Refused::Succession(compared, refusal)),
        }
    };
    Ok(Checked { compared, change })
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
