//! `retire` and `abandon`: each opens the store its configuration names, the store session's client over it
//! under the state directory's watermark log (`lab_store`), runs one act of `kestrike::failover::acts` and
//! reports each record's read and write outcomes, including known versions, on one line. The store is opened
//! under the owner lock, behind the verified assignment and the mappings, so a state directory whose
//! assignment does not verify opens none, and neither does one whose mappings another instance wrote, as a
//! directory copied from another host holds them: the locked record is held to the instance the word read.
//! It is held to no boot: the words open no device, so a host that started again retires and abandons by
//! the receipt it holds with no new bind. The assignment that the lock verified is held to this host and
//! to the mapped volume ahead of the table's open as well (`held`): it names the instance the word read
//! and the volume the mappings map, so a state directory that carries another host's assignment, or one
//! whose mappings a later bind wrote for another volume, builds no standby's gate and opens no session.
//! That check asks no boot and no answer of the metadata service, for the same reason: a word that an
//! operator runs over a volume in trouble does not wait for a bind. The table is opened for the mapping
//! that check returned, and its open ends at a mapping of a single reach ahead of every request
//! (SHARED-BEFORE-TABLE of `table`). The table's open runs under that
//! lock and can take two of the store's request deadlines (`table`), and the lines of the log's staging
//! entries that the session's sweep removed follow the lock's own. A configuration of several owners is refused by the key `owners`
//! with [`REFUSED`], ahead of the lock and of the open: the owners of one drive keep the file store, and
//! these words act on the table's records alone.
//!
//! Each command acquires the state directory's owner lock without waiting and holds it throughout the client's
//! lifetime. If another command or owner holds that directory's lock, the command exits with [`FAILED`].

use std::ffi::OsString;
use std::path::Path;

use kestrike::bind::{KeptStaging, NvmeBinding, OwnerLock};
use kestrike::failover::acts::{self, Act};
use kestrike::failover::assignment::AuthenticatedAssignment;
use kestrike::failover::reconcile::{ReconcileError, Reconciler, StandbyGate, Touched, Written};
use kestrike::failover::records::VolumeId;
use kestrike::host::lab::{lab_provision, lab_store};
use kestrike::host::{BuiltElsewhere, BuiltHere, LabQualification};
use kestrike::net::ownership::Shard;
use kestrike::storage::store::Store;

use super::{DONE, FAILED, Lab, REFUSED};

pub(crate) const UNWRITTEN: u8 = 8;
/// `retire` and `abandon` return `UNKNOWN` when a write's outcome remains unresolved.
pub(crate) const UNKNOWN: u8 = 12;

const USAGE: &str = "usage: kestrike-owner retire --config FILE --shard ID --volume ID\n       kestrike-owner abandon --config FILE --shard ID --volume ID --others N";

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
    fn read(word: &'static str, rest: &'a [OsString]) -> Option<Self> {
        let [config, file, shard, id, flag, volume, count @ ..] = rest else {
            return None;
        };
        if config != "--config" || shard != "--shard" || flag != "--volume" {
            return None;
        }
        let asked = match (word, count) {
            ("retire", []) => Asked::Retire,
            ("abandon", [flag, others]) if flag == "--others" => Asked::Abandon(number(others)?),
            _ => return None,
        };
        Some(Self {
            word,
            config: Path::new(file),
            shard: Shard::new(number(id)?)?,
            volume: VolumeId::new(volume.to_str()?)?,
            asked,
        })
    }
}

/// What the two words hold of the verified `assignment` ahead of the table's open: it names `host`, the
/// instance the word read, and it names the volume that `mapped`, the locked mappings' controller, maps.
/// Returns that controller. It compares the two fields and nothing else: no boot, and no answer of the
/// metadata service.
///
/// # Errors
///
/// Each as the text the word prints behind its own lead: an assignment of another instance, and mappings
/// that map another volume than the assignment's or no volume.
fn held(
    assignment: &AuthenticatedAssignment,
    host: &str,
    mapped: Option<NvmeBinding>,
) -> Result<NvmeBinding, String> {
    let named = assignment.fields();
    if named.instance != host {
        return Err("the assignment names another instance than this host".to_owned());
    }
    mapped
        .filter(|nvme| nvme.volume == named.volume)
        .ok_or_else(|| "the mappings map another volume than the assignment's, or none".to_owned())
}

fn acted<S: Store + Send>(
    lock: &mut OwnerLock,
    words: &Words<'_>,
    store: impl FnOnce(&NvmeBinding) -> Result<S, String>,
    call_us: u64,
    built: impl FnOnce() -> Result<BuiltHere, BuiltElsewhere>,
    host: &str,
    swept: &mut Vec<KeptStaging>,
) -> Result<Act, String> {
    let assignment =
        (lock.verified_assignment()).map_err(|error| format!("the assignment: {error:?}"))?;
    let mappings = lock
        .mappings()
        .map_err(|error| format!("the mappings: {error:?}"))?;
    if mappings.instance != host {
        return Err("the mappings were written on another instance than this host's".to_owned());
    }
    let nvme = held(&assignment, host, mappings.nvme)?;
    let (_, client, (_, kept)) = lab_store(lock, &nvme, store(&nvme)?, call_us)?;
    swept.extend(kept);
    let mut reconciler = Reconciler::new(client);
    let (shard, volume) = (words.shard, words.volume);
    Ok(match words.asked {
        Asked::Retire => acts::retire(&mut reconciler, shard, volume),
        Asked::Abandon(others) => {
            let here = built().map_err(|refused| refused.to_string())?;
            let gate = StandbyGate::lab(&LabQualification::new(&assignment, here));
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

impl<S: Store + Send> Lab<'_, S> {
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
        if config.owners != kestrike::host::config::OWNERS {
            let line = format!(
                "{word}: the configuration is refused: owners={}: the word acts on the table's records \
                 of one owner, and several owners keep the file store",
                config.owners
            );
            return Err(self.ended(REFUSED, line));
        }
        // The one reader of the host's identity reads the instance and the boot together; the words hold the
        // mappings to the instance alone.
        let Some((shown, _)) = (self.identity)() else {
            let unread = format!("{word}: the host's instance or its boot cannot be read");
            return Err(self.ended(FAILED, unread));
        };
        let (mut lock, mut swept) = self.locked(word, &config)?;
        let built = || (self.built)(self.host);
        let act = acted(
            &mut lock,
            words,
            |nvme: &NvmeBinding| (self.store)(&config, nvme),
            config.store_call_us,
            built,
            &shown,
            &mut swept,
        );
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
