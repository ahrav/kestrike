//! The zone word: a lab host's own statement of the zone it stands in, sealed for the zone's service, and the one
//! judgment over the words of a zone. A zone's service that carries out its own plan takes disks away from hosts.
//! A lab build may do that in a zone whose hosts are all the lab's own, and only a host itself can say that it is
//! one: it holds its key and its assignment, and the service holds neither. The module compiles for tests and
//! under the lab cfg alone, so no default build holds code that makes or reads a word.
//!
//! A word of version 1 is [`WORD_LEN`] bytes at fixed places, its integers big-endian as a report's:
//!
//! | Place | Length | Field |
//! | --- | --- | --- |
//! | 0 | 4 | the magic `ZWRD` |
//! | 4 | 2 | the version, 1 |
//! | 6 | 8 | the host's number in the zone's directory, nonzero |
//! | 14 | 64 | the instance of the host's verified assignment |
//! | 78 | 64 | the volume of that assignment, or zero bytes throughout for a host that holds no volume |
//! | 142 | 64 | the zone's name in that assignment |
//! | 206 | 32 | the seal |
//!
//! Each of the three texts stands as the assignment's codec holds a text: ASCII identifier bytes, at most 63,
//! with zero bytes to the field's end. A volume field of zero bytes throughout is the one field that may hold no
//! text: it says that the host holds no volume. A word holds no key, no assignment, no time, no sequence and no
//! boot, so its reader keeps no state and a service that starts again takes the word it took before.
//!
//! Invariants owned here:
//!
//! - WORD-SEALED: the seal is the tag `report::sha256` computes, HMAC-SHA256 under the host's [`ReportKey`] over
//!   the 16-byte label `ebs-zone-word-01` and the 206 bytes ahead of the seal. The label and the magic are the
//!   word's own, so no report verifies as a word and no word as a report, under one key.
//! - WORD-FORM: [`judge`] takes a word of version 1 and of [`WORD_LEN`] bytes alone. The magic, the version and
//!   the host's number stand at the same places in every version, so bytes of another version, of another length
//!   or with a text outside its rule still name their host, which then reads [`Unheld::Bytes`].
//! - ZONE-WHOLE: the zone's answer is yes only where the directory lists a host and every listed host has a word
//!   that holds: at least one word names it, and each word that names it verifies under the report key the
//!   directory lists for it and states the instance the directory lists for it and the zone's configured name. A
//!   host with several disks gives a word for each, and its first word that fails, in the order given, is its
//!   reason. A word that names a host the directory does not list gives no volume and changes no answer, and so
//!   do bytes that name no host: bytes under 14 bytes, with another magic or with the host number 0.
//! - YES-NAMES-VOLUMES: [`ZoneWords::names`] is true only for a volume that a word of a zone whose answer is yes
//!   states. The caller carries out no plan that holds a volume for which it is false. A word that states no
//!   volume holds for its host under every rule of a full word and names none, so a yes over such words alone
//!   names no volume. The judgment does not see whether such a host holds a volume after all: a volume of that
//!   host is then named by nobody, and no plan that holds it is carried out.
//! - NONE-WHERE-ASKED: the maker of this module makes the word that states no volume only where its caller
//!   passes no volume for the host, and it then states none whatever volume the assignment names, which may be
//!   the volume the host is to get. Where its caller passes the volume that the host's mappings bind, it makes
//!   the full word, and only of an assignment that names that volume. The owner program passes no volume only
//!   for a call that asks for that word by the word `none`, over a state directory whose record is absent or is
//!   this host's from this boot and binds no volume, and that is no owner's directory below a drive's record, so
//!   a host whose record binds a volume hands in no word of no volume by it.
//! - WORD-ENDS-WITH-ITS-ENTRY: a word carries no age, and no age would be right. What takes a word back is the
//!   directory: the host's entry goes out of the directory first, ahead of any change on the host, and from the
//!   next directory on the word names no listed host, so it gives no volume and opens nothing. A number that
//!   the directory gives to another instance turns the earlier instance's word into [`Unheld::Instance`].
//! - WORDS-OPEN-NO-DOOR: the module constructs no gate and no qualification. `StandbyGate::lab` stays the one door
//!   by which a lab build acts on a zone's plan, and a judgment is a condition its caller adds in front of it.
//!
//! The host's number is the one under which the zone's directory lists the host. The assignment states none, so
//! the maker takes it from its caller, and the judgment holds it: a word verifies under the key the directory
//! lists for the number it names, so a word under another host's number reads [`Unheld::Seal`] there.

use subtle::ConstantTimeEq;

use super::sha256::tag;
use super::{ReportKey, TAG_LEN};
use crate::failover::assignment::{self, AuthenticatedAssignment};
use crate::failover::attachments::InstanceId;
use crate::failover::records::{Host, VolumeId};

const MAGIC: &[u8; 4] = b"ZWRD";
const VERSION: u16 = 1;
const LABEL: &[u8; 16] = b"ebs-zone-word-01";
/// The magic, the version and the host's number.
const HEAD: usize = 4 + 2 + 8;
/// One text's field, the width of a text in the assignment's codec.
const TEXT: usize = 64;
/// The head and the three texts, which the seal covers.
const BODY: usize = HEAD + 3 * TEXT;
/// The bytes of a word of version 1.
pub const WORD_LEN: usize = BODY + TAG_LEN;

const _: () = assert!(BODY == 206 && WORD_LEN == 238);

/// What one host states of itself: its number in the zone's directory, the instance and the zone's name of its
/// verified assignment, and the volume of that assignment, or `None` for a host that binds no volume.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ZoneWord {
    host: Host,
    instance: String,
    volume: Option<String>,
    zone: String,
}

impl ZoneWord {
    /// The word of `host` for the instance, the volume and the zone that `assignment` names.
    fn of(assignment: &AuthenticatedAssignment, host: Host) -> Self {
        let fields = assignment.fields();
        Self {
            host,
            instance: fields.instance.clone(),
            volume: Some(fields.volume.clone()),
            zone: fields.az.clone(),
        }
    }

    /// The word's bytes, sealed under `key` (WORD-SEALED).
    fn sealed(&self, key: &ReportKey) -> [u8; WORD_LEN] {
        let mut body = Vec::with_capacity(BODY);
        body.extend_from_slice(MAGIC);
        body.extend_from_slice(&VERSION.to_be_bytes());
        body.extend_from_slice(&self.host.get().to_be_bytes());
        for text in [Some(&self.instance), self.volume.as_ref(), Some(&self.zone)] {
            match text {
                // Each text is a verified assignment's, which holds it inside the codec's rule.
                Some(text) => {
                    assignment::text(&mut body, text).expect("a text of a verified assignment");
                }
                // No volume: the field is zero throughout.
                None => body.resize(body.len() + TEXT, 0),
            }
        }
        let mut word = [0; WORD_LEN];
        word[..BODY].copy_from_slice(&body);
        word[BODY..].copy_from_slice(&tag(&key.0, LABEL, &body));
        word
    }
}

/// The word of the host that holds `lock`, for the number `host` under which its zone's directory lists it: the
/// instance and the zone of the state directory's assignment, which verifies under the host key of the lock's
/// one read, and that assignment's volume or none, sealed under the report key of that host key. The key and
/// the assignment stay in this call: the caller gets the word's bytes alone. The evidence `_here` is the host's
/// answer that it built the program (BUILT-HERE), and `shown` is the instance the running host shows, by the
/// reader a bind stamps its record by and a start holds its mappings to: the maker makes no word for an
/// assignment that names another instance, so a state directory carried to another machine gives none there.
/// `mapped` is the volume that the state directory's mappings bind on that host: the maker makes no word for an
/// assignment that names another volume, so a word never names a volume that its host does not hold at the
/// making. For a host that binds no volume `mapped` is `None`, and the word states none: the assignment may
/// name the volume the host is to get, and the word does not state it (NONE-WHERE-ASKED). The call writes
/// nothing and constructs no gate (WORDS-OPEN-NO-DOOR).
///
/// # Errors
///
/// The errors of `OwnerLock::verified_assignment`, then `Instance` for an assignment that names another
/// instance than `shown`, then `Volume` for one that names another volume than a `mapped` that names one.
#[cfg(kestrike_lab)]
pub fn lab_zone_word(
    lock: &crate::bind::OwnerLock,
    _here: crate::host::BuiltHere,
    host: Host,
    shown: &str,
    mapped: Option<&str>,
) -> Result<[u8; WORD_LEN], crate::failover::admission::AdmissionError> {
    use crate::failover::admission::AdmissionError;
    let (key, assignment) = lock.keyed_assignment()?;
    if assignment.fields().instance != shown {
        return Err(AdmissionError::Instance);
    }
    let word = ZoneWord::of(&assignment, host);
    let word = match mapped {
        Some(mapped) if assignment.fields().volume != mapped => {
            return Err(AdmissionError::Volume);
        }
        Some(_) => word,
        None => ZoneWord {
            volume: None,
            ..word
        },
    };
    Ok(word.sealed(&ReportKey::derive(&key)))
}

/// A host as the zone's directory lists it: its number, its instance and its report key.
#[derive(Clone, Copy)]
pub struct Listed {
    pub host: Host,
    pub instance: InstanceId,
    pub key: ReportKey,
}

/// Why a listed host has no word that holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unheld {
    /// No word names the host.
    None,
    /// A word that names the host does not verify under the report key the directory lists for it.
    Seal,
    /// A word of the host states another instance than the directory lists for it.
    Instance,
    /// A word of the host states another zone than the service's configuration names.
    Zone,
    /// Bytes that name the host are no word: another version, another length or a text outside its rule.
    Bytes,
}

/// The judgment of one zone's words: each listed host's answer, in the listing's order, and the volumes the
/// words of the hosts that hold state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZoneWords {
    hosts: Vec<(Host, Result<(), Unheld>)>,
    volumes: Vec<String>,
}

impl ZoneWords {
    /// Each listed host with `Ok` where its word holds, and with the reason where it does not.
    pub fn hosts(&self) -> &[(Host, Result<(), Unheld>)] {
        &self.hosts
    }

    /// The zone's answer (ZONE-WHOLE): whether the directory lists a host and every listed host's word holds.
    pub fn holds(&self) -> bool {
        !self.hosts.is_empty() && self.hosts.iter().all(|(_, held)| held.is_ok())
    }

    /// Whether the zone's answer is yes and a word of one of its hosts states `volume` (YES-NAMES-VOLUMES).
    pub fn names(&self, volume: &VolumeId) -> bool {
        self.holds() && self.volumes.iter().any(|named| named == volume.as_str())
    }
}

/// The host that `bytes` name at the head every version shares, or `None` for bytes that name none.
fn named(bytes: &[u8]) -> Option<Host> {
    let (magic, rest) = bytes.get(..HEAD)?.split_at(MAGIC.len());
    if magic != MAGIC {
        return None;
    }
    Host::new(u64::from_be_bytes(rest[2..].try_into().ok()?))
}

/// The volume that `bytes`, which name `listed`'s host, state for it in `zone`, or `None` where they state that
/// the host holds no volume.
///
/// # Errors
///
/// In order: [`Unheld::Bytes`] for another version or length, [`Unheld::Seal`], [`Unheld::Bytes`] for a text
/// outside its rule, a volume field that is neither a text nor zero throughout among them, [`Unheld::Instance`]
/// and [`Unheld::Zone`]. No text is read ahead of the seal.
fn held(bytes: &[u8], listed: &Listed, zone: &str) -> Result<Option<String>, Unheld> {
    if bytes.len() != WORD_LEN || bytes[4..6] != VERSION.to_be_bytes() {
        return Err(Unheld::Bytes);
    }
    let (body, seal) = bytes.split_at(BODY);
    if !bool::from(tag(&listed.key.0, LABEL, body).ct_eq(seal)) {
        return Err(Unheld::Seal);
    }
    let (instance, rest) = body[HEAD..].split_at(TEXT);
    let (volume, stated) = rest.split_at(TEXT);
    let text = |field| assignment::Reader(field).text().map_err(|_| Unheld::Bytes);
    let (instance, stated) = (text(instance)?, text(stated)?);
    let volume = match assignment::is_zero(volume) {
        true => None,
        false => Some(text(volume)?),
    };
    if instance != listed.instance.as_str() {
        return Err(Unheld::Instance);
    }
    if stated != zone {
        return Err(Unheld::Zone);
    }
    Ok(volume)
}

/// Judges `words`, the bytes of each word the service holds, against `listed`, the hosts of the zone's directory,
/// and `zone`, the zone's name in the service's configuration (ZONE-WHOLE). It reads no file and no clock and
/// keeps nothing. A word has no age: it holds while the directory lists its host under its instance, and it is
/// taken back by taking that entry out of the directory (WORD-ENDS-WITH-ITS-ENTRY).
pub fn judge(words: &[&[u8]], listed: &[Listed], zone: &str) -> ZoneWords {
    let mut volumes = Vec::new();
    let hosts = listed
        .iter()
        .map(|listed| {
            let own = words
                .iter()
                .filter(|bytes| named(bytes) == Some(listed.host));
            let stated: Result<Vec<Option<String>>, Unheld> =
                own.map(|bytes| held(bytes, listed, zone)).collect();
            let answer = match stated {
                Ok(stated) if stated.is_empty() => Err(Unheld::None),
                Ok(stated) => {
                    volumes.extend(stated.into_iter().flatten());
                    Ok(())
                }
                Err(unheld) => Err(unheld),
            };
            (listed.host, answer)
        })
        .collect();
    ZoneWords { hosts, volumes }
}

#[cfg(test)]
#[path = "zone_word_tests.rs"]
mod tests;
