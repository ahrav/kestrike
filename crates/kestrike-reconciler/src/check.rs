use std::fmt;
use std::path::{Path, PathBuf};

use kestrike::failover::records::Layout;
use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::directory::SuccessionRefusal;

use crate::change::{self, Keyed};
use crate::config::{self, ConfigError};
use crate::directory::{self, DirectoryError, Restated, SUCCESSION};

#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    Repeats(u64),
    Succeeds(Vec<String>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Checked {
    pub compared: PathBuf,
    pub change: Change,
}

impl fmt::Display for Checked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let compared = self.compared.display();
        write!(
            f,
            "a loop that last admitted directory file {compared} admits it: "
        )?;
        match &self.change {
            Change::Repeats(version) => write!(
                f,
                "it repeats version {version}, with the same listing and keys"
            ),
            Change::Succeeds(phrases) => f.write_str(&phrases.join("; ")),
        }
    }
}

#[derive(Debug)]
pub enum Unread {
    File(DirectoryError),
    Zone { config: Zone, file: Zone },
    Layout(Restated),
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
            Self::Layout(restated) => write!(f, "{restated}"),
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

fn read(path: &Path, (zone, layout): (Zone, Layout)) -> Result<Keyed, Unread> {
    let keyed = directory::read_keyed(path).map_err(Unread::File)?;
    let file = keyed.0.zone();
    if file != zone {
        return Err(Unread::Zone { config: zone, file });
    }
    if let Some(shard) = keyed.0.restated(layout) {
        return Err(Unread::Layout(Restated(shard)));
    }
    Ok(keyed)
}

pub fn check(config: &Path, candidate: &Path, prior: Option<&Path>) -> Result<Checked, Refused> {
    let (zone, layout, configured) = config::target(config).map_err(Refused::Config)?;
    let next = read(candidate, (zone, layout)).map_err(Refused::Candidate)?;
    let compared = prior.map_or(configured, Path::to_owned);
    let held = match read(&compared, (zone, layout)) {
        Ok(held) => held,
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
