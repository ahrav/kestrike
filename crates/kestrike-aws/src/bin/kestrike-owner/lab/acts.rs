//! `retire` and `abandon`: each opens the store of the state directory its configuration names, runs one act of
//! `kestrike::failover::acts` and reports each record's read and write outcomes, including known versions, on one
//! line.
//!
//! A command line that leaves a word's form is refused with the usage and, behind it, one closing line that
//! names the first place, from the left, at which it leaves the form: the words stand in the usage's order,
//! and a shard, a volume ID and a count each have one spelling.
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

use super::{DONE, FAILED, Lab, REFUSED, last, refused, valued};

pub(crate) const UNWRITTEN: u8 = 8;
/// `retire` and `abandon` return `UNKNOWN` when a write's outcome remains unresolved.
pub(crate) const UNKNOWN: u8 = 12;

const USAGE: &str = "usage: kestrike-owner retire --config FILE --shard ID --volume ID\n       kestrike-owner abandon --config FILE --shard ID --volume ID --others N";

/// How a shard and a count are spelled, for the line that refuses another text behind `--shard` or `--others`.
const SPELLED: &str = "written with no sign and no leading zero";
/// The form of a volume ID, for the line that refuses another text behind `--volume`.
const VOLUME: &str = "vol- and 1 to 17 lowercase hexadecimal digits";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    Retire,
    Abandon(usize),
}

struct Words<'a> {
    word: &'static str,
    config: &'a Path,
    shard: Shard,
    volume: VolumeId,
    asked: Asked,
}

fn number<N: std::str::FromStr + ToString>(word: &OsString) -> Option<N> {
    let text = word.to_str()?;
    let number: N = text.parse().ok()?;
    (number.to_string() == text).then_some(number)
}

impl<'a> Words<'a> {
    /// The command line of `word`, `retire` or `abandon`, whose words behind it are `rest`.
    ///
    /// # Errors
    ///
    /// The first place, from the left, at which `rest` leaves the word's form: what [`valued`] refuses, a
    /// text that is no shard, no volume ID or no count, with the form such a text has, or what [`last`]
    /// refuses behind the form. The caller prints it in its closing line, behind the usage.
    fn read(word: &'static str, rest: &'a [OsString]) -> Result<Self, String> {
        let mut rest = rest.iter();
        let file = valued(&mut rest, "--config", "FILE")?;
        let id = valued(&mut rest, "--shard", "ID")?;
        let shard = number(id).and_then(Shard::new).ok_or_else(|| {
            let most = u32::MAX;
            format!("--shard {id:?} is no shard, which is a whole number from 1 through {most}, {SPELLED}")
        })?;
        let name = valued(&mut rest, "--volume", "ID")?;
        let volume = (name.to_str().and_then(VolumeId::new))
            .ok_or_else(|| format!("--volume {name:?} is no volume ID, which is {VOLUME}"))?;
        let asked = match word {
            "abandon" => {
                let others = valued(&mut rest, "--others", "N")?;
                Asked::Abandon(number(others).ok_or_else(|| {
                    let most = usize::MAX;
                    format!("--others {others:?} is no count, which is a whole number from 0 through {most}, {SPELLED}")
                })?)
            }
            _ => Asked::Retire,
        };
        last(word, &mut rest)?;
        Ok(Self {
            word,
            config: Path::new(file),
            shard,
            volume,
            asked,
        })
    }
}

fn acted(lock: &mut OwnerLock, words: &Words<'_>) -> Result<Act, String> {
    let assignment =
        (lock.verified_assignment()).map_err(|error| format!("the assignment: {error:?}"))?;
    let mappings = lock
        .mappings()
        .map_err(|error| format!("the mappings: {error:?}"))?;
    let nvme = mappings.nvme.ok_or("the mappings record no volume")?;
    let (_, client, _) = lab_client(lock, &nvme)?;
    let mut reconciler = Reconciler::new(client);
    let (shard, volume) = (words.shard, words.volume);
    Ok(match words.asked {
        Asked::Retire => acts::retire(&mut reconciler, shard, volume),
        Asked::Abandon(others) => {
            let gate = StandbyGate::lab(&LabQualification::new(&assignment));
            acts::abandon(&mut reconciler, &gate, shard, volume, others)
        }
    })
}

fn told(record: &str, touched: Option<Touched>, unwritten: &str) -> String {
    let Some(Touched { read, written }) = touched else {
        return format!("{record} not read");
    };
    let written = match written {
        Written::No => unwritten.to_owned(),
        Written::At(version) => format!("written at {}", version.get()),
        Written::Unknown => "its write unknown".to_owned(),
    };
    format!("{record} read at {}, {written}", read.get())
}

fn line(act: &Act, asked: Asked) -> String {
    let (unwritten, retired) = ("not written", "already retired");
    let end = match act.end {
        Ok(()) if act.wrote() => "committed".to_owned(),
        Ok(()) => retired.to_owned(),
        Err(error) if act.unknown() => format!("unknown {error:?}, sent once"),
        Err(error @ ReconcileError::Store(_)) => format!("failed {error:?}"),
        Err(error) => format!("refused {error:?}"),
    };
    let noted = act.noted;
    let kept = if act.end.is_ok() { retired } else { unwritten };
    let mut records = vec![
        told("volume record", noted.volume, kept),
        told("shard record", noted.shard, unwritten),
    ];
    if let Asked::Abandon(_) = asked {
        if noted.page.is_some() {
            records.push(told("page 0", noted.page, unwritten));
        }
        records.push(told("receipt", noted.receipt, unwritten));
        if let Some(found) = &act.found {
            let volume = found.phase.volume();
            let volume = volume.as_ref().map_or("no volume", VolumeId::as_str);
            records.push(format!("attempt {} recorded {volume}", found.attempt));
        }
        if let Some(left) = &act.left {
            let held = if left.held { "held" } else { "with no hold" };
            records.push(format!("attempt {} opened {held}", left.attempt));
        }
    }
    format!("{end}: {}", records.join("; "))
}

impl Lab<'_> {
    pub(super) fn act(&mut self, word: &str, rest: &[OsString]) -> Option<u8> {
        let word = ["retire", "abandon"].into_iter().find(|own| *own == word)?;
        let words = match Words::read(word, rest) {
            Ok(words) => words,
            Err(left) => {
                let line = format!("{USAGE}\n{}", refused(word, &left));
                return Some(self.ended(REFUSED, line));
            }
        };
        Some(self.acts(&words).unwrap_or_else(|status| status))
    }

    fn acts(&mut self, words: &Words<'_>) -> Result<u8, u8> {
        let word = words.word;
        let (_, config) = self.admitted(word, lab_provision(words.config, self.host))?;
        let (mut lock, swept) = self.locked(word, &config)?;
        let act = acted(&mut lock, words);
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
