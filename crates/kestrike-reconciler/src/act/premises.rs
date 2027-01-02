//! The judgment of a start that holds the setting (ACT-PREMISES in `act`), and the answer of the judgment over a
//! zone's words, which a round is held to (ZONE-WORDS in `act`).

use std::fmt;

use kestrike::failover::records::{Host, VolumeId};

/// The four values a start that holds the setting is judged over (ACT-PREMISES).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Premises<'a> {
    /// Whether this build's loop writes the loss fence's mark.
    pub marks: bool,
    /// Whether the service has a source of host reports.
    pub reports: bool,
    /// Whether the service has a judgment over the words of the zone's hosts.
    pub words: bool,
    /// The zone that the assignment of the service's own host names, as the provider names it; `None` where
    /// no assignment verified.
    pub zone: Option<&'a str>,
}

/// A premise that a start lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Missing {
    FenceMark,
    ReportSource,
    Words,
    Zone,
}

impl Premises<'_> {
    /// The premises this start lacks for a service of the zone `name`, in the order of the fields; none for a
    /// start that acts.
    pub fn missing(&self, name: &str) -> Vec<Missing> {
        let lacks = [
            (!self.marks, Missing::FenceMark),
            (!self.reports, Missing::ReportSource),
            (!self.words, Missing::Words),
            (self.zone != Some(name), Missing::Zone),
        ];
        let missing = lacks.into_iter().filter(|(lacks, _)| *lacks);
        missing.map(|(_, premise)| premise).collect()
    }
}

impl fmt::Display for Missing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::FenceMark => {
                "this build writes no loss fence mark (`marks_written` of the kernel crate reads false)"
            }
            Self::ReportSource => "this service has no source of host reports",
            Self::Words => "this service has no judgment over the words of the zone's hosts: none given",
            Self::Zone => "the assignment of this service's own host does not name this service's zone",
        })
    }
}

/// The answer of the judgment over a zone's words for one directory: each listed host gave its own word for the
/// zone, its number, its instance, its volume and the zone's name, sealed on that host, and the judgment held
/// each to the directory. The answer holds no time and no age.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    /// One row for each host the directory lists: `Ok` where the host's word holds, or the cause.
    pub hosts: Vec<(Host, Result<(), String>)>,
    /// The volumes that the words which hold name.
    pub volumes: Vec<VolumeId>,
}

impl Words {
    /// The hosts whose word does not hold, each with its cause.
    pub fn failed(&self) -> impl Iterator<Item = (Host, &str)> {
        let rows = self.hosts.iter();
        rows.filter_map(|(host, word)| Some((*host, word.as_ref().err()?.as_str())))
    }

    /// Whether a word that holds names `volume`.
    pub fn names(&self, volume: VolumeId) -> bool {
        self.volumes.contains(&volume)
    }
}

#[cfg(test)]
#[path = "premises_tests.rs"]
mod tests;
