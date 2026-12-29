//! `retire` and `abandon`: each opens the store of the state directory its configuration names, runs one act of
//! `kestrike::failover::acts` and reports each record's read and write outcomes, including known versions, on one
//! line.
//!
//! Each command acquires the state directory's owner lock without waiting and holds it throughout the client's
//! lifetime. If another command or owner holds that directory's lock, the command exits with [`FAILED`].

use std::ffi::OsString;
use std::path::Path;

use kestrike::bind::OwnerLock;
use kestrike::failover::acts::{self, Act};
use kestrike::failover::reconcile::{ReconcileError, Reconciler, StandbyGate, Touched, Written};
use kestrike::failover::records::VolumeId;
use kestrike::host::LabQualification;
use kestrike::host::lab::{lab_client, lab_provision};
use kestrike::net::ownership::Shard;

use super::{DONE, FAILED, Lab, REFUSED};

/// The act committed and standard output refused its line.
pub(crate) const UNWRITTEN: u8 = 8;
/// `retire` and `abandon` return `UNKNOWN` when a write's outcome remains unresolved.
pub(crate) const UNKNOWN: u8 = 12;

const USAGE: &str = "usage: kestrike-owner retire --config FILE --shard ID --volume ID\n       kestrike-owner abandon --config FILE --shard ID --others N";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Retire(VolumeId),
    Abandon(usize),
}

struct Words<'a> {
    word: &'static str,
    config: &'a Path,
    shard: Shard,
    asked: Asked,
}

fn number<N: std::str::FromStr + ToString>(word: &OsString) -> Option<N> {
    let text = word.to_str()?;
    let number: N = text.parse().ok()?;
    (number.to_string() == text).then_some(number)
}

impl<'a> Words<'a> {
    fn read(word: &'static str, rest: &'a [OsString]) -> Option<Self> {
        let [config, file, shard, id, flag, value] = rest else {
            return None;
        };
        if config != "--config" || shard != "--shard" {
            return None;
        }
        let asked = match (word, flag.to_str()?) {
            ("retire", "--volume") => Asked::Retire(VolumeId::new(value.to_str()?)?),
            ("abandon", "--others") => Asked::Abandon(number(value)?),
            _ => return None,
        };
        Some(Self {
            word,
            config: Path::new(file),
            shard: Shard::new(number(id)?)?,
            asked,
        })
    }
}

fn acted(lock: &mut OwnerLock, shard: Shard, asked: Asked) -> Result<Act, String> {
    let assignment =
        (lock.verified_assignment()).map_err(|error| format!("the assignment: {error:?}"))?;
    let mappings = lock
        .mappings()
        .map_err(|error| format!("the mappings: {error:?}"))?;
    let nvme = mappings.nvme.ok_or("the mappings record no volume")?;
    let (_, client, _) = lab_client(lock, &nvme)?;
    let mut reconciler = Reconciler::new(client);
    Ok(match asked {
        Asked::Retire(volume) => acts::retire(&mut reconciler, shard, volume),
        Asked::Abandon(others) => {
            let gate = StandbyGate::lab(&LabQualification::new(&assignment));
            acts::abandon(&mut reconciler, &gate, shard, others)
        }
    })
}

fn told(record: &str, touched: Option<Touched>) -> String {
    let Some(Touched { read, written }) = touched else {
        return format!("{record} not read");
    };
    let written = match written {
        Written::No => "not written".to_owned(),
        Written::At(version) => format!("written at {}", version.get()),
        Written::Unknown => "its write unknown".to_owned(),
    };
    format!("{record} read at {}, {written}", read.get())
}

fn line(act: &Act, asked: Asked) -> String {
    let end = match act.end {
        Ok(()) => "committed".to_owned(),
        Err(error) if act.unknown() => format!("unknown {error:?}, sent once"),
        Err(error @ ReconcileError::Store(_)) => format!("failed {error:?}"),
        Err(error) => format!("refused {error:?}"),
    };
    let mut records = vec![
        told("volume record", act.volume),
        told("shard record", act.shard),
    ];
    if let Asked::Abandon(_) = asked {
        records.push(told("receipt", act.receipt));
    }
    format!("{end}: {}", records.join("; "))
}

impl Lab<'_> {
    pub(super) fn act(&mut self, word: &str, rest: &[OsString]) -> Option<u8> {
        let word = ["retire", "abandon"].into_iter().find(|own| *own == word)?;
        let Some(words) = Words::read(word, rest) else {
            return Some(self.ended(REFUSED, USAGE));
        };
        Some(self.acts(&words).unwrap_or_else(|status| status))
    }

    fn acts(&mut self, words: &Words<'_>) -> Result<u8, u8> {
        let word = words.word;
        let (_, config) = self.admitted(word, lab_provision(words.config, self.host))?;
        let (mut lock, swept) = self.locked(word, &config)?;
        let act = acted(&mut lock, words.shard, words.asked);
        drop(lock);
        self.swept(word, &swept, &config.state);
        let act = act.map_err(|short| self.ended(FAILED, format!("{word}: {short}")))?;
        Ok(self.reported(word, words.asked, &act))
    }

    pub(crate) fn reported(&mut self, word: &str, asked: Asked, act: &Act) -> u8 {
        let line = format!("{word}: {}", line(act, asked));
        if act.end.is_err() {
            let status = if act.unknown() { UNKNOWN } else { FAILED };
            return self.ended(status, line);
        }
        match writeln!(self.out, "{line}").and_then(|()| self.out.flush()) {
            Ok(()) => DONE,
            Err(error) => {
                let line = format!("{word}: standard output refused the line: {error}: {line}");
                self.ended(UNWRITTEN, line)
            }
        }
    }
}
