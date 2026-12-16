//! `kestrike-reconciler check`: reads a candidate directory file by the checks a tick applies to the directory
//! file, and compares it with the file at the configuration's `directory` path by the loop's own rule
//! (`Directory::repeats`, then `Directory::succeeds`). [`check`] returns [`Checked`] for a candidate that passes
//! both, with the phrases of [`change::phrases`], and [`Refused`] for every other outcome, so the command exits 0
//! only behind a whole comparison. The command reads the configuration file, the candidate and the configured
//! directory file; its effects are its two output streams and its exit status.
//!
//! A running loop compares each reread file with the directory it last admitted, which it holds in its process.
//! `check` compares with the file on disk, which is that directory while the latest `status.json` reads the
//! file's `version` as `directory_version` and comes from a tick later than the file's last change.

use std::fmt;
use std::path::{Path, PathBuf};

use kestrike::failover::standbys::Zone;
use kestrike::failover::zone_loop::directory::SuccessionRefusal;

use crate::change::{self, Keyed};
use crate::config::{self, ConfigError};
use crate::directory::{self, DirectoryError, SUCCESSION};

/// A candidate that a loop admits behind the configured directory file.
#[derive(Debug, PartialEq, Eq)]
pub enum Checked {
    /// The candidate holds the file's version, listing and keys.
    Repeats,
    /// The candidate succeeds the file; the phrases state what it changes, the version first.
    Succeeds(Vec<String>),
}

/// Why [`check`] returned no [`Checked`].
#[derive(Debug)]
pub enum Refused {
    /// The configuration file failed its read, its format or its shape.
    Config(ConfigError),
    /// The candidate failed a check of the directory file.
    Candidate(DirectoryError),
    /// The candidate lists another zone than the configuration.
    Zone { config: Zone, candidate: Zone },
    /// The candidate passed its own checks and the configured directory file failed one, so the two were not
    /// compared.
    Uncompared(PathBuf, String),
    /// `Directory::succeeds` refused the candidate behind the configured directory file.
    Succession(PathBuf, SuccessionRefusal),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(error) => write!(f, "{error}"),
            Self::Candidate(error) => write!(f, "{error}"),
            Self::Zone { config, candidate } => write!(
                f,
                "zone {}, the configuration's zone is {}",
                candidate.0, config.0
            ),
            Self::Uncompared(current, error) => write!(
                f,
                "it passes the directory file's checks and was compared with no directory: directory file {}: \
                 {error}",
                current.display()
            ),
            Self::Succession(current, refusal) => write!(
                f,
                "refused by succession ({refusal:?}) over directory file {}; {SUCCESSION}",
                current.display()
            ),
        }
    }
}

/// Reads `path` as a tick reads the directory file: [`directory::read_keyed`], then the configuration's zone.
fn read(path: &Path, zone: Zone) -> Result<Keyed, Refused> {
    let keyed = directory::read_keyed(path).map_err(Refused::Candidate)?;
    if keyed.0.zone() != zone {
        let candidate = keyed.0.zone();
        return Err(Refused::Zone {
            config: zone,
            candidate,
        });
    }
    Ok(keyed)
}

/// Whether a loop that last admitted the directory file `config` names admits the file at `candidate`.
///
/// # Errors
///
/// The first failed check, in order: the configuration file ([`Refused::Config`]), the candidate's own checks
/// ([`Refused::Candidate`], [`Refused::Zone`]), the configured directory file's ([`Refused::Uncompared`]), then
/// the succession ([`Refused::Succession`]).
pub fn check(config: &Path, candidate: &Path) -> Result<Checked, Refused> {
    let (zone, current) = config::target(config).map_err(Refused::Config)?;
    let next = read(candidate, zone)?;
    let prior = match read(&current, zone) {
        Ok(prior) => prior,
        Err(error) => return Err(Refused::Uncompared(current, error.to_string())),
    };
    if next.0.repeats(&prior.0) {
        return Ok(Checked::Repeats);
    }
    match next.0.succeeds(&prior.0) {
        Ok(()) => Ok(Checked::Succeeds(change::phrases(&next, &prior))),
        Err(refusal) => Err(Refused::Succession(current, refusal)),
    }
}

#[cfg(test)]
#[path = "check_tests.rs"]
mod tests;
