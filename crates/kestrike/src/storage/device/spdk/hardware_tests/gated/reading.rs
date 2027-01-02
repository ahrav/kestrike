//! The reading of the device behind an interruption: the replay of `cell-writes`, the read of each piece the
//! record states the device holds, and the report `cell-reading` that the gated `check` judges.
//!
//! Invariants:
//!
//! - READ-FIRST: A start that runs its bind step reads ahead of its driver bind, through the kernel's block
//!   node; a start that reuses a standing bind runs no bind step and reads nothing. Where the node gives no
//!   read, the start's owner reads through the driver it attached, ahead of handing that driver to the cache;
//!   on a cell that driver stands under the medium gate at this tree and refuses each such read, so the road
//!   reads over the simulated disk alone and a cell's report states the pieces unread.
//!   A later tenure of the cycle runs only behind a report of its own start ([`tied`]): the owner of a start
//!   that left none, as one that read nothing, is refused ahead of its first device command.
//! - ONE-ADMISSION: A gated start's reading opens the kernel's node, and its bind enters the binder, only
//!   under the state directory's admission ([`Admission`]): an exclusive lock of that directory, taken
//!   without waiting ahead of both, a bind with no reading among them, and refused where another holder has
//!   it. The reading's thread keeps a reference until it has let the node go, so no later start of the
//!   directory reads or binds beside a thread that outlived its own start's bind step.
//!   On either road the reading precedes every write of the start and passes through no serving owner. Its
//!   report is written and synced under a staging name, renamed over the report's name, and the directory is
//!   synced, each before the cache opens; a reading whose publish fails at any of those steps cuts the entry at
//!   the report's name to no byte, in place, and takes the name away, so only a report that was synced ahead
//!   of the cache's open stands. The entry it cuts is this reading's report, whose file was synced and whose
//!   rename may have happened with the directory's sync not returned, or an earlier reading's where the
//!   publish failed ahead of its rename. Cut, it is no report, whatever the removal gives and whether or not
//!   the removal's own sync returned. Where the cut and the removal both fail, an entry may stand that no
//!   publish proved: the reading tells the three failures and the start goes no further, by its bind step's
//!   refusal on the kernel's road and by the end of the owner's process on the attached one. A report
//!   whose line passes the bytes its readers take is not published where it holds no failed piece; one that
//!   holds a failed piece is published cut to those bytes, with its lists left out, and the check reads the
//!   piece's failure from it.
//! - ONE-READ: The kernel's node, the attached driver and the simulated medium are each a [`Medium`], and one
//!   function reads the record's pieces through it: [`observed`], which the kernel's road runs as [`watched`]
//!   so that the start's wait keeps what the reads had observed.
//! - NEVER-UNREAD: [`Report::fact`] passes only the report of the checked start, of its run and cycle, that
//!   states the start and the count of pieces the writes record states when the check replays it, and in
//!   which every one of those pieces was read, and read back as an image the record admits or, under a
//!   write the profile does not qualify, whole as neither image, which the report counts. Every piece that
//!   the record names under a write the device took or may have taken is read, also where the record holds
//!   no image of it: a piece under unresolved writes that no completed write stands under, outside a
//!   judged unit, a piece that an unqualified write failed over and opened, a piece ahead of the last of a
//!   write that ended `unsent`, and a piece under two or more
//!   unresolved writes of which one is not qualified and one states another image than the piece stood as.
//!   Such a piece is judged by nothing: read
//!   whole, its bytes fail no verdict, and the report counts it as read and not compared. One that the road
//!   gives no whole read of leaves the reading unmade, and the report passes nothing. Every piece is due at
//!   the most bytes a write of the record named there, also where a shorter completed write gives it an
//!   image, and the reads take the compared pieces ahead of those with no image.
//!   The gated check
//!   hands it a record only where that record is, by the digest of its bytes, the one the report states the
//!   reading replayed, of the instant the check's words name. The reading keeps, behind its report's line
//!   and in the report's own file, what each read gave: the count of bytes and their digest at each length
//!   the record admits ([`Seen`]). One comparison of the plan with those reads gives the verdict
//!   ([`compared_with`]): the reading steps it behind each read, and the check runs it again over the kept
//!   reads and its own replay's plan and holds the report's line to it ([`Report::judged`]), so the line's
//!   word is taken for no piece. The kept reads bind the line to the record inside one state directory, and
//!   add no defence against that directory's owner. A report of
//!   another start, one that states another record, a piece neither road read and a record that did not
//!   replay read `check:reading`, as the gated `check` reads a report that is missing or does not parse. A
//!   piece that read short or as no admitted image reads `check:completed-write`. A record replays for a
//!   reading only where no start between its own and the reading's entered a tenure, so the device holds no
//!   later tenure's writes.
//! - EITHER-WHOLE: A settled piece under no later write reads as its completed write's bytes. Under one
//!   unresolved write, one with no recorded terminal or a qualified one whose completion states a failure, it
//!   is still read: it reads as it stood or as that write's. Where the persistence profile of the attach that
//!   passed the write on qualifies its start and length, its pieces are one
//!   unit, which reads whole as it stood or whole as that write's; a third image and a mix of the two fail.
//!   The write's line states the profile's answer and names its attach, and the replay takes neither on
//!   the line's word: it derives each attach's profile again from the facts that attach's line states,
//!   through the cache's own constructors, asks it for each write with the cache's own rule, and refuses a
//!   record in which a write's line states another answer, in either direction, or names no attach that
//!   states facts ahead of it.
//!   Every other write with no recorded terminal is judged piece by piece, whatever its length: no length of a
//!   buffer makes a unit. Under such a write, which the profile does not qualify, the piece passes as it stood
//!   and as that write's, and bytes that are neither are no failure: the cache's landing rule lets such a
//!   write leave arbitrary bytes in its range until a successful completion, so the reading counts the piece
//!   as unjudged. No settled piece under one such write passes unread; a piece under unresolved writes that no
//!   completed write stands under has no image to be held to, is compared only as a piece of a qualified
//!   write's unit, and is read, judged by nothing and counted as unjudged otherwise.
//!   The principle of the plan ([`settled`] states it whole): the reading passes a medium only where some
//!   history that the record admits gives it, and a qualified write is judged by all of its pieces together
//!   or not at all. Identical unresolved qualified writes, a failed write and its retry, are one unit. A
//!   piece under unresolved writes that are not one unit is held to what every order of their landing can
//!   leave there: to the one image where each states the image the piece stood as, and each then keeps its
//!   unit over its other pieces; to the set of the image it stood as and theirs where each is qualified and
//!   a completed write stands under the piece; and to nothing, read and counted apart, where one of them is
//!   not qualified or no completed write stands under it. A record in which a qualified write of more than
//!   one piece over a settled piece shares a piece with another unresolved write, where that piece need not
//!   hold what it stood as, does not replay. Neither does a record in which a later write took a piece out
//!   from
//!   under an unresolved qualified write, its shorter last piece among them, with another piece of that
//!   write still unresolved at its end: the unit's landing is told by all of its pieces together. A record in which a shorter piece of
//!   a write of any fate but a refusal lies over a longer settled one at its end does not replay. The report
//!   lists the writes compared
//!   whole and those compared by piece apart, and counts each piece under a write of the record that the
//!   reading does not judge.
//! - NO-PASS-UNSENT: A record that states a write whose completion's status is `unsent` replays to its
//!   end and earns its cycle no pass. The status states neither how many parts of the write went out nor
//!   what came of each, so the record does not tell which images a piece ahead of that write's last may
//!   hold. The replay keeps the last piece, which no part reached, under the image it stood as, opens
//!   each piece ahead of it, and states that the record holds such a write ([`Replay::unsent`]). The
//!   check reads `check:unsent-write` where no other fact fails ([`Report::verdict`]), whatever a later
//!   write settled over that write's range. A line that states the status for a write that the driver
//!   of its attach sends as one command, by the facts that attach's line states ([`cuts_above`]), is
//!   none of the wrapper's, and its record does not replay.
//! - HELD-UNIT: The unit a hold left is read with the record's pieces, by the same road and the same
//!   function, each piece once: a piece of the unit that the record's plan names too is read at its place
//!   in the plan, and the plan's comparison and the unit's class are both taken from that one read
//!   ([`Asked`]). The report states what the read of each of the unit's pieces gave and the class the
//!   piece read
//!   as: as it stood at the hold, as the held write's, or as neither ([`classes`]). A kept unit must read
//!   whole as it stood and a landed one whole as its write's ([`Report::unit`]): a torn unit, a mix of the
//!   two images and the other image read `check:held-unit`, and so does a cycle that held no unit. A unit
//!   that the road read in part stays in the report with the pieces it read and leaves the reading
//!   unmade; a piece of it that read as other than its hold requires keeps the owner's road from a second
//!   reading ([`owed`]), whose report would stand in the place of that piece. The trip
//!   record is taken only as the hold of the tenure the writes record states, only beside that record's
//!   last line, which states the same hold ([`tripped`]), and only beside no mark of a pending publish
//!   ([`Trip::confirmed`]): a trip record whose publish is not confirmed is none a reading or a check
//!   takes, and reads `check:reading`, or `check:completed-write` where a completed write's piece
//!   failed its comparison, which the check states first; a record whose last line states a hold beside no
//!   trip record is no cycle that held none, and reads `check:reading` with the same exception. A
//!   landed hold is bound to the
//!   write whose completion it withheld: the last write the record states over a byte of the hold's
//!   range is of that range and has no
//!   terminal, and its digests are the trip record's new image. The trip record's old image is what the
//!   wrapper read at the hold, and is held to the writes the record states ahead of that write: a piece
//!   under which they state one completed write, no longer than the held piece, and under no unresolved
//!   write but a qualified one that states that write's image again, read as that write's at the hold,
//!   over that write's own length,
//!   or the write was lost and the reading and the check read
//!   `check:completed-write`, also where the unit reads whole as the held write's ([`Replay::lost`]). A
//!   completed write of the held piece's length is held to the trip record's old image of the piece, and
//!   a shorter one to the digest the trip record states of the piece's first bytes at that length
//!   ([`Trip::prefixes`]). A
//!   piece under which they state one completed write longer than the held piece, under no
//!   unresolved write, is held to nothing: the record's digest of that write and the trip record's old
//!   image are of two lengths. The check judges no such write and gives its cycle no pass: it reads
//!   `check:completed-length` where no other fact fails ([`Report::verdict`]). A
//!   piece the record states no one image of is held to none. The check derives the classes
//!   again, from the reads the report keeps of the unit and the trip record it finds, and takes the line's
//!   word for none.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::mem::ManuallyDrop;
use std::os::unix::fs::{FileExt, FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use serde_json::{Value, json};

use super::super::AbortOnUnwind;
use super::super::cell::binding::Host;
use super::super::cell::cap::Capped;
use super::super::cell::commands::told;
use super::super::cell::exercise::{last_start, record_name};
use super::super::cell::inputs::Base;
use super::super::cell::measure::{node_serial, read_label, shown_attribute, shown_identity};
use super::super::cell::owner::{CellRig, Refused};
use super::super::cell::rules::Composition;
use super::super::cell::said::Deferred;
use super::super::cell::state;
use super::super::cell::tools::sha256_of;
use super::super::cell::units::digest_formed;
use super::hold::{
    Header, LINE_LIMIT, PIECE, PUBLICATION, Submitted, TRIP, Trip, WRITES, attested, publications,
    refuted, summary,
};
use super::instant::Instant;
use super::owner::{Admitting, Attacher, Inside, Restarting, Stored};
use crate::bind::FreshRecords;
use crate::failover::evidence::Pair;
use crate::failover::records::{FIRST_SLOT_UNIT, ROOT_UNITS};
use crate::storage::owner_fixture::TestPlatform;
use crate::storage::{
    AttachFacts, AttachShape, BufferArena, Classification, CommandToken, CompletionSink,
    DeviceRange, DeviceStatus, Disk, PersistenceProfile, PoolKind, RefusalReason,
    ReservationLimits,
};

/// The name of the reading's report in the state directory.
pub(crate) const READING: &str = "cell-reading";
/// The code of a reading that does not stand as the checked start's, or that left a settled piece unread.
pub(crate) const UNREAD: &str = "check:reading";
/// The code of a piece that read short or as no image the record admits for it.
pub(crate) const UNSTORED: &str = "check:completed-write";
/// The code of a held unit that reads as other than its state requires, and of a cycle that held none.
pub(crate) const UNHELD: &str = "check:held-unit";
/// The code of a completed write under a landed hold that the check did not judge: the record states that
/// write at a greater length than the held piece.
pub(crate) const UNCOMPARED: &str = "check:completed-length";
/// The code of a record that states a write whose completion's status is `unsent`: the check did not
/// judge what that write left, and gives its cycle no pass.
pub(crate) const UNSENT: &str = "check:unsent-write";
/// The classes a piece of a held unit reads as: as it stood at the hold, as the held write's, or as neither.
pub(crate) const CLASSES: [&str; 3] = ["old", "new", "torn"];
const FORM: u64 = 2;
/// The most bytes of the report's file that a reader of the gated module takes: the report's line, which
/// keeps the bound of a record's text, and the reads kept behind it, about 90 bytes for each piece with one
/// image. A replay retains at most 1,048,576 digests of writes, so a reading keeps at most as many pieces'
/// reads and as many digests, some 110 MB of text: every file a reading writes is inside the bound, and an
/// entry past it is no report.
const READING_LIMIT: usize = 128 << 20;
/// The most bytes of the writes record a reading replays.
const RECORD_LIMIT: usize = 256 << 20;

/// One piece of a write as the record states it: `len` bytes at `start`, of the SHA-256 `sha256`, from the
/// write numbered `write`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settled {
    pub(crate) write: u64,
    pub(crate) start: u64,
    pub(crate) len: u32,
    pub(crate) sha256: String,
}

/// One piece a reading reads back, at `start`, with the images the record admits for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Judged {
    pub(crate) start: u64,
    /// What the last completed write over the piece left. `None` only for a piece of a later write's unit that
    /// no completed write stands under: any bytes pass there beside the unit's settled pieces as they stood.
    pub(crate) settled: Option<Settled>,
    /// The pieces of the unresolved writes that cover this piece behind `settled`: each a
    /// write with no recorded terminal, or a qualified one whose completion states a failure of another
    /// status than `unsent`.
    /// The device may hold any of them in the settled bytes' place. Several stand here only where they are
    /// identical writes of one unit, where each states the settled image, or where each is a qualified
    /// write of this one piece: the piece is then held to the set of the settled image and theirs.
    pub(crate) later: Vec<Settled>,
    /// Whether the piece is judged with the other pieces of its later write as one unit: all of them read
    /// as that write's, or all as they stood under it. Only a write that the profile of its attach qualifies
    /// is one unit, with the writes identical to it; a write of more than one piece that shares a piece
    /// with another unresolved write is none, and its record does not replay.
    pub(crate) whole: bool,
    /// Whether a write that the profile of its attach does not qualify lies over the piece with no recorded
    /// terminal. Such a write may leave arbitrary bytes in its range until a successful completion (the
    /// landing rule at the head of `storage/device/profile.rs`), so bytes that are neither what the piece
    /// stood as nor a later write's are no evidence of a lost completed write: the reading fails no such
    /// piece and counts it as unjudged.
    pub(crate) unqualified: bool,
    /// For a piece the record holds no image of, the most bytes a write of the record named there: a piece
    /// under unresolved writes that no completed write stands under, outside a judged unit, a piece that
    /// an unqualified write failed over and opened, a piece ahead of the last of a write that ended
    /// `unsent`, and a piece under two or more unresolved writes of which
    /// one is not qualified and one states another image than the piece stood as. The record names such a
    /// piece under a write the device took or may have taken, so
    /// the reading reads it, and judges it by nothing: its bytes fail no verdict, and a read that does not
    /// give it whole leaves the reading unmade. `None` for a piece the reading compares with an image.
    pub(crate) due: Option<u32>,
    /// The most bytes a write of the record named at the piece, whatever its fate but a refusal. A read
    /// that gives fewer is no read of the piece, also where the piece has an image that is shorter: a
    /// completed write of a part of a piece that an unqualified write failed over holds only its own bytes
    /// to a digest, and the device still owes the bytes behind them.
    pub(crate) named: u32,
    /// The length of the piece of a held unit that lies at this piece, where a reading asks its road for
    /// the two with one read ([`Asked`]): the read then keeps the digest of its bytes at that length
    /// beside those of the piece's own images. `None` in a replay's plan.
    pub(crate) held: Option<u32>,
}

impl Judged {
    /// The most bytes an image the record admits for the piece holds: the completed write's piece, or a later
    /// write's where that is longer. A read that gives fewer is short of the piece, whichever image its
    /// bytes begin as.
    fn extent(&self) -> u32 {
        let images = self.settled.iter().chain(&self.later);
        images.map(|image| image.len).max().unwrap_or(0)
    }

    /// The piece as the report states it failed, with `given` bytes read of its extent: by the completed
    /// write under it, or by the later write where none stands under it.
    fn failed(&self, given: usize) -> Option<Failed> {
        let stated = self.settled.as_ref().or(self.later.first())?;
        let len = self.extent();
        Some(Failed {
            write: stated.write,
            start: self.start,
            len,
            given: (given as u32).min(len),
        })
    }
}

/// What the record's lines behind a write's line state of it.
#[derive(Clone, Copy)]
pub(crate) enum Fate {
    /// Neither a `completed` nor a `refused` line. The write's line states that the wrapper was about to pass
    /// it on: the device may have taken the write or not, and the wrapper may not have submitted it.
    /// Ahead of the line of a hold's write, and of the line of a hold that keeps its write, it is of a
    /// write a driver took ([`refuted`]).
    Flying,
    Refused,
    /// A `completed` line, with its `ok`: a driver took the write, and the device completed it whole or
    /// failed it.
    Completed(bool),
    /// A `completed` line whose status is `unsent`: a driver took the write, sent its parts in order from
    /// its start and withheld one part or more behind the first refusal of one. Each rule that counts
    /// completed writes counts its write as one that failed. Each part but the last is a whole number of
    /// pieces, so no part reached the write's last piece, which stands as it stood. The line states
    /// neither how many parts went out nor what came of each, so the record tells of no piece ahead of
    /// the last which images the device may hold there: those pieces are opened ([`folded`]), and the
    /// record earns no pass ([`Replay::unsent`]).
    Unsent,
}

struct Stated {
    /// The number of the attach that passed the write on, as the write's line names it.
    attach: u64,
    start: u64,
    len: u64,
    digests: Vec<String>,
    /// Whether the persistence profile of the attach that passed the write on qualifies its start and length:
    /// the write then lands whole or not at all. The line states it, and the replay takes the line only
    /// where the profile it derives from that attach's facts gives the same ([`attributed`]).
    qualified: bool,
    fate: Fate,
    done: Option<(usize, usize)>,
}

fn digest(value: &Value) -> Option<String> {
    let digest = value.as_str()?;
    digest_formed(digest).then(|| digest.to_owned())
}

/// `fated` gives the write numbered `number` the fate its line states: `None` for a number no `write` line
/// states and for a write whose fate a line already stated.
fn fated(writes: &mut [Stated], number: &Value, fate: Fate) -> Option<()> {
    let write = writes.get_mut(usize::try_from(number.as_u64()?).ok()?)?;
    if !matches!(write.fate, Fate::Flying) {
        return None;
    }
    write.fate = fate;
    Some(())
}

/// `refusal` is the driver's refusal that the wrapper states by `name`, the reason's `Debug` form: `None` for
/// a name no refusal of the driver has.
pub(crate) fn refusal(name: &str) -> Option<RefusalReason> {
    let reason = match name {
        "QueueFull" => RefusalReason::QueueFull,
        "InvalidRange" => RefusalReason::InvalidRange,
        "DeviceGone" => RefusalReason::DeviceGone,
        "NotVerified" => RefusalReason::NotVerified,
        "Unsupported" => RefusalReason::Unsupported,
        _ => return None,
    };
    Some(reason)
}

/// `bounded` holds a boundary a profile's line states to its form: null, or an offset and a period above 0.
fn bounded(boundary: &Value) -> Option<()> {
    if boundary.is_null() {
        return Some(());
    }
    let stated = boundary.as_object()?;
    let (offset, period) = (stated.get("offset")?, stated.get("period")?);
    (stated.len() == 2 && offset.is_u64() && period.as_u64()? > 0).then_some(())
}

/// `profiled` holds what a report states of an attach's persistence profile to the form the wrapper's
/// summary has: null for an attach with no profile, or the sector's bytes, the unit and the granularity,
/// each above 0, the two boundaries and the stripe. It returns the stated value.
fn profiled(profile: &Value) -> Option<Value> {
    if profile.is_null() {
        return Some(Value::Null);
    }
    let stated = profile.as_object()?;
    let positive = |name: &str| stated.get(name)?.as_u64().filter(|count| *count > 0);
    u32::try_from(positive("sector")?).ok()?;
    positive("unit")?;
    positive("granularity")?;
    bounded(stated.get("boundary")?)?;
    bounded(stated.get("vendor_boundary")?)?;
    u32::try_from(stated.get("stripe")?.as_u64()?).ok()?;
    (stated.len() == 6).then(|| profile.clone())
}

/// What a replay retains of one attach's line.
pub(crate) struct Attach {
    /// The summary of the attach's profile as the line states it, which is the summary of `derived`: what a
    /// report repeats.
    stated: Value,
    /// The persistence profile that the cache's own constructor derives from the facts the line states,
    /// `Some(None)` where the facts support none, and `None` for an attach whose driver stated no facts.
    derived: Option<Option<PersistenceProfile>>,
    /// The count of bytes above which the attach's driver can have sent a write as more than one part, by
    /// the facts the line states ([`cuts_above`]), or `None` where that driver sends each write it takes
    /// as one command and for an attach whose driver stated no facts.
    cuts_above: Option<u32>,
}

/// `cuts_above` is the count of bytes above which the driver of an attach with `facts` can send a write
/// as more than one part, or `None` where it sends every write it takes as one command. The rule is the
/// driver's own, of `storage/device/spdk/disk.rs`, read from the three facts an attach's line states of
/// it: the kind, the largest command and the namespace's boundary. The driver cuts a write over its
/// kind's software part (`parts_of`, `parted` and `submit_write` there), which
/// [`AttachShape::write_part_bytes`] gives the kind `hdd` alone, and a write longer than its largest
/// command, which it admits for that kind alone (`long_bytes`), and each only where the namespace states
/// no boundary. Every other attach refuses a write above its largest command and sends a shorter one
/// whole. The facts state neither the queue's depth nor a shared lane, which decide whether the driver
/// does cut above that count: there the record does not show whether a cut happened.
fn cuts_above(facts: &AttachFacts) -> Option<u32> {
    let transfer = facts.identify.transfer();
    let part = AttachShape::write_part_bytes(facts.kind).filter(|_| transfer.boundary == 0)?;
    Some(part.min(transfer.command))
}

/// `attributed` holds a write's line to the attach it names, ahead of the line's own form: the attach's line
/// stands ahead of the write, it states the facts of its attach, and the line's `qualified` is what the
/// profile those facts derive gives for the write's range, by the cache's own rule
/// ([`PersistenceProfile::qualifies`]). The line's word is taken in neither direction: a write stated as
/// qualified that the profile does not qualify would be compared as a unit no profile states, and one stated
/// as not qualified that the profile does qualify would pass a torn unit piece by piece. A line whose range
/// or flag is of no form of the record's is left to [`lined`], which refuses it.
///
/// # Errors
///
/// [`Untaken::Unattached`] for a line that names no attach or one whose line does not stand ahead of it,
/// [`Untaken::Unevidenced`] for an attach whose line states no facts, and [`Untaken::Misqualified`] for a
/// flag that differs from the derived answer.
fn attributed(line: &Value, attaches: &[Attach]) -> Result<(), Untaken> {
    let named = line.get("attach").and_then(Value::as_u64);
    let named = named.and_then(|number| usize::try_from(number).ok());
    let attach = named.and_then(|number| attaches.get(number));
    let attach = attach.ok_or(Untaken::Unattached)?;
    let profile = attach.derived.as_ref().ok_or(Untaken::Unevidenced)?;
    let stated = line.get("qualified").and_then(Value::as_bool);
    let (Some(range), Some(stated)) = (line.as_object().and_then(ranged), stated) else {
        return Ok(());
    };
    let derived = (profile.as_ref()).is_some_and(|profile| profile.qualifies(range));
    match stated == derived {
        true => Ok(()),
        false => Err(Untaken::Misqualified),
    }
}

/// `ranged` is the range that `stated`, a line's object or the object a line holds, states by its `start`
/// and its `len`: `None` where either is no whole number, the length does not fit the device's field, or
/// the two are no range the driver takes ([`DeviceRange::new`]): a start on a unit, a length of whole
/// sectors that is not nothing, an end that fits. The wrapper states each range from one it was handed, so
/// the driver's own rule holds every line that states one.
fn ranged(stated: &serde_json::Map<String, Value>) -> Option<DeviceRange> {
    let (start, len) = (stated.get("start")?.as_u64()?, stated.get("len")?.as_u64()?);
    DeviceRange::new(start, u32::try_from(len).ok()?).ok()
}

/// `lined` takes one whole line of the record behind its header into `writes`, and an attach's line into
/// `attaches`: `None` for a line that is no
/// object of the record's table, for a line of the record's arming of another form than
/// [`armed_by`] takes, for a write out of the tenure's numbering or of a range the device cannot
/// take, for a refusal by no name of the driver's, for a `completed` line whose status is none of the
/// device's, whose `ok` is not what that status
/// states for its write's length or whose status is `unsent` for a write that went out as one part and
/// has no part withheld: a write of one piece or less, and a write that the driver of its attach sends
/// as one command, by the facts that attach's line states ([`cuts_above`]); for a `completed` or
/// `refused` line [`fated`] refuses, for a hold's line
/// of another form than a hold's ([`parked`]), for an `unheld` line that names no instant, states no
/// reason or states a range the device cannot take, and for an attach's
/// line out of the record's numbering of its attaches, whose facts are not of the form
/// [`super::hold::evidence`] writes,
/// or whose summary of the profile is not the summary of what those facts derive.
fn lined(
    line: &Value,
    writes: &mut Vec<Stated>,
    attaches: &mut Vec<Attach>,
    completions: usize,
) -> Option<()> {
    let object = line.as_object()?;
    let keyed = |names: &[&str]| {
        object.len() == names.len() && names.iter().all(|name| object.contains_key(*name))
    };
    if keyed(&["attach", "facts", "profile"]) {
        // The wrapper states, behind each driver's attach, the attach's number in the record's order, the
        // facts the driver stated there and the summary of the profile the cache derives from them. The
        // replay derives that profile again from the facts, through the cache's own constructors, and
        // takes no summary on the line's word.
        if line["attach"].as_u64() != Some(attaches.len() as u64) {
            return None;
        }
        let facts = match &line["facts"] {
            Value::Null => None,
            stated => Some(attested(stated)?),
        };
        let derived = facts
            .as_ref()
            .map(|facts| PersistenceProfile::derive(facts).ok());
        let profile = derived.as_ref().and_then(Option::as_ref);
        if line["profile"] != summary(profile) {
            return None;
        }
        attaches.push(Attach {
            stated: line["profile"].clone(),
            derived,
            cuts_above: facts.as_ref().and_then(cuts_above),
        });
        return Some(());
    }
    if keyed(&["write", "attach", "start", "len", "sha256", "qualified"]) {
        let attach = line["attach"].as_u64()?;
        let range = ranged(object)?;
        let (start, len) = (range.start(), u64::from(range.byte_len()));
        let qualified = line["qualified"].as_bool()?;
        let digests: Option<Vec<String>> = line["sha256"].as_array()?.iter().map(digest).collect();
        let digests = digests?;
        let formed = line["write"].as_u64() == Some(writes.len() as u64)
            && digests.len() as u64 == len.div_ceil(PIECE as u64);
        if !formed {
            return None;
        }
        let fate = Fate::Flying;
        writes.push(Stated {
            attach,
            start,
            len,
            digests,
            qualified,
            fate,
            done: None,
        });
        return Some(());
    }
    if keyed(&["refused", "reason"]) {
        // The wrapper states a refusal by the driver's own name for it.
        refusal(line["reason"].as_str()?)?;
        return fated(writes, &line["refused"], Fate::Refused);
    }
    if keyed(&["completed", "status", "ok"]) {
        let device = status_stated(&line["status"])?;
        // The wrapper states `ok` from the status and the write's length, so a line that states another is none
        // of its lines: taken by its `ok` alone, it would open or settle pieces against the device's own word.
        let write = writes.get(usize::try_from(line["completed"].as_u64()?).ok()?)?;
        let whole = device.classify(u32::try_from(write.len).ok()?) == Classification::Success;
        if line["ok"].as_bool()? != whole {
            return None;
        }
        // The driver cuts a write at whole pieces from its start and states `unsent` behind a part it
        // sent and a part it withheld. A write of one piece or less is one part, and so is a write that
        // the driver of its attach sends as one command: a line that states the status for either is
        // none of the wrapper's, and taken, it would excuse what the range holds.
        let unsent = device == DeviceStatus::Unsent;
        if unsent {
            let attach = attaches.get(usize::try_from(write.attach).ok()?)?;
            let cut = (attach.cuts_above).is_some_and(|part| write.len > u64::from(part));
            if write.len <= PIECE as u64 || !cut {
                return None;
            }
        }
        let fate = match unsent {
            true => Fate::Unsent,
            false => Fate::Completed(whole),
        };
        let stated = writes.len();
        fated(writes, &line["completed"], fate)?;
        let number = usize::try_from(line["completed"].as_u64()?).ok()?;
        writes.get_mut(number)?.done = Some((stated, completions));
        return Some(());
    }
    if keyed(&["read"]) {
        // The wrapper states a read of the cache's that starts in the root area, from the range it was handed.
        let read = line["read"].as_object()?;
        let rooted = ranged(read)?.start() < ROOT_UNITS * PIECE as u64;
        return (read.len() == 2 && rooted).then_some(());
    }
    if keyed(&["held"]) {
        return parked(line).map(drop);
    }
    if keyed(&["armed"]) {
        return armed_by(line).map(drop);
    }
    if keyed(&["unheld"]) {
        // The wrapper states an arming that ended with no hold by its instant, the write's range and why.
        let ended = line["unheld"].as_object()?;
        Instant::parse(ended.get("instant")?.as_str()?)?;
        ranged(ended)?;
        return (ended.len() == 4 && ended.get("why")?.is_string()).then_some(());
    }
    None
}

/// `status_stated` is the device's status that a line states in one of its three forms, each an object with
/// one member: `nvme`, the raw status word; `kernel`, the result; and `unsent`, which is true, the status of
/// a transfer of which the device took only a prefix of the parts ([`DeviceStatus::Unsent`]). `None` for
/// another: an `unsent` that is not true among them, and an object with a second member.
pub(crate) fn status_stated(status: &Value) -> Option<DeviceStatus> {
    let status = status.as_object()?;
    match (status.get("nvme"), status.get("kernel"), status.len()) {
        (Some(raw), None, 1) => Some(DeviceStatus::Nvme(u16::try_from(raw.as_u64()?).ok()?)),
        (None, Some(result), 1) => {
            Some(DeviceStatus::Kernel(i32::try_from(result.as_i64()?).ok()?))
        }
        (None, None, 1) => (status.get("unsent")?.as_bool()?).then_some(DeviceStatus::Unsent),
        _ => None,
    }
}

/// A hold that stands, as the line the wrapper appends ahead of the trip record states it: the instant,
/// whether the write was kept, and the write's range. It is the record's last line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Parked {
    pub(crate) instant: Instant,
    pub(crate) kept: bool,
    pub(crate) start: u64,
    pub(crate) len: u32,
}

impl Parked {
    /// The hold that `trip` states.
    fn of(trip: &Trip) -> Self {
        Self {
            instant: trip.of.instant,
            kept: trip.kept,
            start: trip.start,
            len: trip.len,
        }
    }
}

/// `armed_by` is what `line`, the line of a record's arming, states: the instant of the hold the record
/// armed, and the regions the hold was armed by, the first byte of the delta region and the first byte
/// of the payload ([`super::hold::Writes::regioned`]). `None` for a line of another form, an instant of
/// no name, and an edge that is no byte a layout's regions begin at: each is a whole number of units,
/// the delta region begins at or past the first checkpoint slot's unit, and the payload begins at or
/// past the delta region's first byte.
pub(crate) fn armed_by(line: &Value) -> Option<(Instant, (u64, u64), bool)> {
    let armed = line.get("armed")?.as_object()?;
    let instant = Instant::parse(armed.get("instant")?.as_str()?)?;
    let edge = |name: &str| {
        armed
            .get(name)?
            .as_u64()
            .filter(|edge| edge % PIECE as u64 == 0)
    };
    let (delta, payload) = (edge("delta")?, edge("payload")?);
    let placed = delta >= FIRST_SLOT_UNIT * PIECE as u64 && payload >= delta;
    let behind = match armed.get("behind") {
        None => false,
        Some(word) => word.as_str()? == PUBLICATION,
    };
    let members = 3 + usize::from(armed.contains_key("behind"));
    (armed.len() == members && placed && behind == (members == 4)).then_some((
        instant,
        (delta, payload),
        behind,
    ))
}

/// `parked` is the hold that `line`, a hold's line of the record, states: `None` for a line of another form,
/// for a range the device cannot take, and for a status that is not a kept write's, which has none, or a
/// landed write's, which states a whole transfer of the write's length.
fn parked(line: &Value) -> Option<Parked> {
    let held = line.get("held")?.as_object()?;
    let range = ranged(held)?;
    let (start, len) = (range.start(), range.byte_len());
    let kept = held.get("kept")?.as_bool()?;
    let withheld = match held.get("status")? {
        Value::Null => None,
        status => Some(status_stated(status)?.classify(len)),
    };
    let stands = withheld == (!kept).then_some(Classification::Success);
    (held.len() == 5 && stands).then_some(Parked {
        instant: Instant::parse(held.get("instant")?.as_str()?)?,
        kept,
        start,
        len,
    })
}

/// What the replay holds of one piece: the last completed write's piece, and the pieces of the unresolved
/// writes behind it.
#[derive(Default)]
struct Stood {
    settled: Option<Settled>,
    later: Vec<Settled>,
    /// The most bytes a completed write settled at the piece since the piece was last open, or an unresolved
    /// write stated there that a completed write then replaced.
    extent: u32,
    /// Whether the shorter last piece of a write that the device took, may have taken or failed lies over a
    /// longer settled piece, whose remaining bytes no digest holds, or a completed write's shorter piece
    /// replaced the longer piece of an unresolved write, which the device may hold past that write's bytes.
    /// A write that completes whole over the
    /// piece at its full extent clears it, and so does a write that fails over the whole piece where the
    /// profile does not qualify it, which opens the piece.
    unheld: bool,
    /// The most bytes a write of the record named at the piece, whatever its fate but a refusal: what the
    /// device may hold there by the record's word, also where the record holds no image of it.
    named: u32,
}

impl Stood {
    /// The numbers of the unresolved writes over the piece.
    fn numbers(&self) -> impl Iterator<Item = u64> + '_ {
        self.later.iter().map(|piece| piece.write)
    }
}

/// Why [`settled`] replays no plan of a record: a part of a piece or of a qualified write's unit lies where
/// no digest or no comparison of the plan would hold it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unsettled {
    /// A shorter piece over a settled one, or a later write over part of an unresolved qualified write.
    Part,
    /// An unresolved qualified write of more than one piece that shares a piece with another unresolved
    /// write, where the piece need not hold what it stood as.
    Shared,
}

impl Unsettled {
    /// What the record states, as the refusal of its replay tells it.
    fn stated(self) -> &'static str {
        match self {
            Self::Part => {
                "a shorter piece over a settled one, or a write over part of a qualified write that is \
                 not resolved"
            }
            Self::Shared => {
                "a qualified write of more than one piece that is not resolved and shares a piece with \
                 another write that is not resolved, so that its unit cannot be judged whole"
            }
        }
    }
}

/// `folded` is the fold of `writes`, in their order, over pieces of [`PIECE`] bytes, by the rules
/// [`settled`] states for each fate of a write: what each piece the record names stands as, by its
/// start, and the numbers of the unresolved qualified writes a piece of which a later write replaced or
/// opened. It refuses nothing. [`settled`] builds the plan of a whole record from it and refuses the
/// record whose fold leaves a piece or a unit that no comparison of the plan would hold.
/// [`stood_under`] reads from it what the writes ahead of a landed hold's write left at the held
/// pieces, whatever they left elsewhere.
fn folded(writes: &[Stated]) -> (BTreeMap<u64, Stood>, BTreeSet<u64>) {
    let mut pieces: BTreeMap<u64, Stood> = BTreeMap::new();
    // The unresolved qualified writes a piece of which a later write replaced or opened.
    let mut cut: BTreeSet<u64> = BTreeSet::new();
    let units = |stood: &Stood| {
        let qualified = (stood.numbers()).filter(|write| writes[*write as usize].qualified);
        qualified.collect::<Vec<u64>>()
    };
    for (number, write) in writes.iter().enumerate() {
        let both = match write.fate {
            Fate::Refused => continue,
            Fate::Flying => true,
            Fate::Completed(false) => write.qualified,
            Fate::Completed(true) | Fate::Unsent => false,
        };
        for (index, sha256) in write.digests.iter().enumerate() {
            // `lined` admitted a start and a length whose sum fits, with one digest for each piece.
            let offset = (index * PIECE) as u64;
            let piece = Settled {
                write: number as u64,
                start: write.start + offset,
                len: (write.len - offset).min(PIECE as u64) as u32,
                sha256: sha256.clone(),
            };
            let stood = pieces.entry(piece.start).or_default();
            let shorter = piece.len < stood.extent;
            let named = stood.named.max(piece.len);
            stood.named = named;
            match write.fate {
                Fate::Completed(true) => {
                    // The unresolved writes this write replaces may have landed, a qualified one whole. Where
                    // one of their pieces is longer than this write's, its remaining bytes lie under no digest
                    // behind the replacement, as a longer settled piece's do.
                    let replaced = stood.later.iter().map(|later| later.len).max();
                    let extent = stood.extent.max(replaced.unwrap_or(0));
                    cut.extend(units(stood));
                    *stood = Stood {
                        extent: extent.max(piece.len),
                        unheld: piece.len < extent,
                        settled: Some(piece),
                        later: Vec::new(),
                        named,
                    }
                }
                // No part of a write that ended `unsent` reached its last piece, which keeps all that it
                // stood as: its settled image, the unresolved writes over it and its bytes under no
                // digest. The write's own image is none the piece may read as.
                Fate::Unsent if index + 1 == write.digests.len() => {}
                // An unresolved write's piece lies over the piece, its shorter last one too: a later write
                // over the piece takes it out from under the write as it takes any other. A shorter piece
                // over a longer settled one leaves the settled write's remaining bytes under no digest.
                _ if both => {
                    stood.unheld |= shorter;
                    stood.later.push(piece);
                }
                // The same holds for the shorter piece of a write the device failed.
                _ if shorter => stood.unheld = true,
                // A write the device failed opens the piece where the profile does not qualify it, and so
                // does a write that ended `unsent` at each piece ahead of its last, whatever the profile
                // gives for the whole write: it went out as more than one command.
                _ => {
                    cut.extend(units(stood));
                    *stood = Stood {
                        named,
                        ..Stood::default()
                    };
                }
            }
        }
    }
    (pieces, cut)
}

/// `settled` is the replay of `writes` in their order over pieces of [`PIECE`] bytes: the plan of the
/// pieces a reading reads, in the order it reads them. First come the pieces it compares, in the device's
/// order, each with the images the record admits for it; behind them the pieces it reads and judges by
/// nothing, in the device's order. With the plan it gives the count of the compared pieces and, among the
/// others, of the pieces under two or more unresolved writes.
///
/// The plan is built on one principle. A reading passes a medium only where some history that the record
/// admits gives it: every completed write landed; every unresolved qualified write landed whole or not at
/// all; an unresolved write that is not qualified may have left each of its pieces in any state. And a
/// qualified write is judged by all of its pieces together or not at all: where a piece of its unit lies
/// where the comparison cannot see what the write left there, a remaining piece that reads as the write's
/// no longer shows that the write landed, a completed write lost under it would pass as the write's image,
/// and the record does not replay.
///
/// Every piece the record names under a write the device took or may have taken is in the plan: only a
/// write the device refused names no piece. A piece of the second part has no image in the record, so its
/// bytes fail no verdict; the reading still asks the device for it. Every piece of the plan states the most
/// bytes a write named there, and a piece that the device does not give back at that count leaves the
/// reading unmade, also where a shorter completed write gives the piece an image.
///
/// A write the device refused changes no piece. A write whose completion states a whole transfer settles the
/// pieces it covers with its digests. A write with no recorded terminal leaves the pieces under it as they
/// stood and adds its own digests to what they may read as: its line states that the wrapper was about to
/// pass it on, and the device may have taken it or not. A qualified write whose completion states another
/// outcome than a whole transfer is judged the same way, against both images: the
/// profile of its attach gives it as one unit that lands whole or not at all. Both are unresolved. Any other
/// write with such a
/// completion opens the pieces it covers at their full extent: the record says nothing of which of those
/// bytes the device holds, and an open piece is read, judged by nothing and counted as unjudged.
///
/// A write whose completion states `unsent` went out as parts, in order from its start, and the driver
/// withheld one part or more behind the first part it or the device refused. Each part but the last is a
/// whole number of pieces, so no part of the write reached its last piece: that piece stands as it
/// stood, with its settled image, the unresolved writes over it and its bytes under no digest, and the
/// write's own image is none it may read as. Each piece ahead of the last is opened as a failed write's
/// is, whatever the profile gives for the whole write. The line states no count of the parts that went
/// out and not which of them the device failed, so the record does not tell which images such a piece
/// may hold: a part that went out as one qualified command left the old bytes or the new, and a part
/// that never went out left the old. An open piece passes any bytes, so a reading of that plan alone
/// would pass a medium that no history of the record gives. The replay states that the record holds
/// such a write ([`Replay::unsent`]), and no report of that record passes ([`Report::verdict`]).
///
/// An unresolved qualified write that covers a settled piece is judged as one unit with
/// all of its pieces, those no completed write stands under among them. Unresolved qualified writes that
/// are identical, by their start, their length and their digests, are one unit together, a failed write and
/// its retry: the unit landed where one of them did. An unresolved write
/// that is not qualified, whatever its length, is
/// judged at each settled piece alone, and a piece there that reads as neither image fails nothing. A piece
/// under unresolved writes that no completed write stands
/// under, outside such a unit, is read and judged by nothing, and counted as unjudged too: the record holds
/// no image of what it stood as. It is the ordinary shape of a fill's first write at a cut.
///
/// The record states the order in which the wrapper stated its writes and no order in which the device
/// took two unresolved ones. So a piece under unresolved writes that are not one unit is held to what
/// every order of their landing can leave there, where the record can say it:
///
/// - Where each of them states the image the completed write under the piece settled, by its length and
///   its digest, the piece holds that image under every order. It is compared with that one image, and each
///   of the writes keeps its unit over its other pieces.
///   If an unresolved write over the piece is unqualified, other bytes there pass and count in
///   [`Observed::neither`].
/// - Where each of them is qualified and a completed write stands under the piece, the piece holds the
///   image it stood as or one of theirs. It is compared with that set, and no other bytes pass. This is the
///   whole judgment only for writes of that one piece. A qualified write of more than one piece that
///   stands over a settled piece and shares a piece this way, or with a write that is not qualified, cannot
///   be judged whole: the shared piece may hold the other write's bytes whether or not the unit landed.
///   `Unsettled::Shared` refuses that record.
/// - Where one of them is not qualified, or no completed write stands under the piece, the piece has no
///   image: it is read, judged by nothing, and counted apart from the unjudged ones.
///
/// `Unsettled::Part` refuses a record in which, at its end, the shorter last piece of a write that the
/// device took, may have taken or failed lies over a longer settled piece, whose remaining bytes no digest
/// holds: opened, the piece would
/// pass those bytes of a completed write unread. The same holds where a completed write's shorter piece
/// replaced the longer piece of an unresolved write: read at the completed write's length, the piece would
/// pass the rest of a write the device may hold unread, a qualified one's among them, which lands whole or
/// not at all. A later write that completes whole over such a piece settles
/// it again, and one that fails over the whole piece opens it where the profile does not qualify it; a
/// qualified one is held to both images and leaves the piece as it is.
///
/// It refuses as well a record in which a later write took a piece out from under an unresolved qualified
/// write, by
/// completing over it or, unqualified, by failing over it, and another piece of that qualified write is
/// still unresolved at the record's end. The write's shorter last piece is under it as its other pieces
/// are, so a later whole write over that piece is such a write too. Later writes that
/// complete over every remaining piece of the write settle them again.
fn settled(writes: &[Stated]) -> Result<Pieces, Unsettled> {
    let (pieces, cut) = folded(writes);
    let broken = |stood: &Stood| stood.unheld || stood.numbers().any(|write| cut.contains(&write));
    if pieces.values().any(broken) {
        return Err(Unsettled::Part);
    }
    // Identical unresolved writes are one unit: each is named by the first of them.
    let unresolved: BTreeSet<u64> = pieces.values().flat_map(Stood::numbers).collect();
    let mut firsts = BTreeMap::new();
    let mut unit_of: BTreeMap<u64, u64> = BTreeMap::new();
    for number in unresolved {
        let write = &writes[number as usize];
        let stated = (write.start, write.len, write.qualified, &write.digests[..]);
        unit_of.insert(number, *firsts.entry(stated).or_insert(number));
    }
    let units_over =
        |stood: &Stood| -> BTreeSet<u64> { stood.numbers().map(|write| unit_of[&write]).collect() };
    // Every unresolved write over the piece states the image the piece stood as: whichever of them the
    // device took, and in whatever order, the piece holds that one image, so the record does say what it
    // must read as.
    let one = |stood: &Stood| {
        (stood.settled.as_ref()).is_some_and(|settled| {
            (stood.later.iter())
                .all(|later| (later.len, &later.sha256) == (settled.len, &settled.sha256))
        })
    };
    // The units that share a piece that need not hold what it stood as, and those over a settled piece.
    let (mut shared, mut over) = (BTreeSet::new(), BTreeSet::new());
    for stood in pieces.values() {
        let units = units_over(stood);
        if units.len() > 1 && !one(stood) {
            shared.extend(units.iter().copied());
        }
        if stood.settled.is_some() {
            over.extend(units);
        }
    }
    let qualified = |unit: &u64| writes[*unit as usize].qualified;
    let split = |unit: &u64| {
        qualified(unit) && writes[*unit as usize].digests.len() > 1 && over.contains(unit)
    };
    if shared.iter().any(split) {
        return Err(Unsettled::Shared);
    }
    let whole = |stood: &Stood| {
        let units = units_over(stood);
        let unit = units.first().filter(|_| units.len() == 1);
        unit.is_some_and(|unit| qualified(unit) && over.contains(unit))
    };
    let (mut judged, mut touched, mut overlapped) = (Vec::new(), Vec::new(), 0);
    for (start, stood) in pieces {
        let whole = whole(&stood);
        let unqualified = (stood.numbers()).any(|write| !writes[write as usize].qualified);
        let several = stood.later.len() > 1;
        // A piece a completed write stands under has an image unless unresolved writes over it, one of
        // them not qualified, may have left it in any state.
        let imaged = stood.settled.is_some() && (!several || !unqualified || one(&stood));
        let named = stood.named;
        if whole || imaged {
            judged.push(Judged {
                start,
                settled: stood.settled,
                later: stood.later,
                whole,
                unqualified,
                due: None,
                named,
                held: None,
            });
            continue;
        }
        // A piece the record holds no image of is read all the same, and judged by nothing: the record
        // names it under a write the device took or may have taken, and a piece there that the device
        // cannot give back is a reading left unmade.
        overlapped += u64::from(several);
        touched.push(Judged {
            start,
            settled: None,
            later: Vec::new(),
            whole: false,
            unqualified: false,
            due: Some(named),
            named,
            held: None,
        });
    }
    let compared = judged.len();
    judged.append(&mut touched);
    Ok(Pieces {
        plan: judged,
        compared,
        overlapped,
    })
}

/// What [`settled`] gives of a record's pieces: the plan in the order a reading reads it, the count of the
/// pieces at its head that the reading compares, each of the two parts in the device's order, and of the
/// second part the count of the pieces under two or more unresolved writes.
struct Pieces {
    plan: Vec<Judged>,
    compared: usize,
    overlapped: u64,
}

/// `replayed` reads the bytes of a writes record by the rules of the gated guide and returns its header with the
/// pieces a reading reads back and compares, in the device's order, and the count of the pieces under a
/// write of the record that it leaves unjudged: three of what [`replay`] gives. The pieces a reading reads
/// and judges by nothing are the rest of the replay's plan.
///
/// # Errors
///
/// As [`replay`].
pub(crate) fn replayed(record: &[u8]) -> Result<(Header, Vec<Judged>, u64), String> {
    replay(record).map(|mut replay| {
        replay.plan.truncate(replay.compared);
        (replay.header, replay.plan, replay.unjudged)
    })
}

/// `replay` reads the bytes of a writes record by the rules of the gated guide: its header, the pieces a
/// reading reads back, in the device's order, the count of the pieces under a write of the record that it
/// leaves unjudged, the count of the pieces under two or more unresolved writes, the profile each attach's
/// line states, in the record's order, and the digest of the bytes. A last line without its line feed reads
/// as absent where it is no longer than a line the wrapper appends and stands behind no hold's line. It is
/// [`replay_within`] under the budget of
/// [`PIECES_LIMIT`], [`ATTACHES_LIMIT`] and [`WRITES_LIMIT`].
///
/// # Errors
///
/// As [`replay_within`].
pub(crate) fn replay(record: &[u8]) -> Result<Replay, String> {
    replay_within(record, (PIECES_LIMIT, ATTACHES_LIMIT, WRITES_LIMIT))
}

/// The most pieces of writes whose digests a replay retains: the pieces of four gibibytes of writes, far past
/// what one tenure of the exercise writes.
const PIECES_LIMIT: usize = 1 << 20;
/// The most attach lines whose profiles a replay retains and a report repeats.
const ATTACHES_LIMIT: usize = 1 << 16;
/// The most write lines a replay retains an entry of, whatever their fate: a write the driver refused gives
/// the charge of its digests back and keeps its entry, since a later line names a write by its number.
const WRITES_LIMIT: usize = 1 << 20;

/// What a replay retains of the lines it has taken: each write with its digests, and of each attach the
/// summary of its profile and the profile its facts derive, not the facts.
/// A write that a later line states the driver refused keeps no digest: it changes no piece. Its entry stays.
#[derive(Default)]
pub(crate) struct Retained {
    writes: Vec<Stated>,
    attaches: Vec<Attach>,
    /// The count of the digests the writes hold.
    pieces: usize,
    /// Whether the last line taken was a write's: the one place a refusal's line stands is behind it.
    fresh: bool,
    /// The hold the last line taken states. The wrapper states nothing behind a hold's line, so no line of
    /// the record follows one.
    parked: Option<Parked>,
    /// The place among the writes of the write whose completion that hold withheld, for a landed hold: the
    /// last write the record states that shares a byte with the hold's range, which is of that range.
    landed: Option<usize>,
    /// Whether an `unheld` line was taken: the tenure's one arming ended with no hold. The wrapper that
    /// stated it has no hold left to state, so neither a hold's line nor a second `unheld` line follows.
    ended: bool,
    /// `completions` counts `completed` lines, those of a whole transfer and those of a failed one, an
    /// `unsent` one among the failed.
    completions: usize,
}

/// Why a replay takes a line no further: it is no line of the record; it states a write that names no
/// attach's line ahead of it, or a read, a hold or the end of an arming with no attach's line ahead of it,
/// a write of an attach whose line
/// states no facts, or a write whose `qualified`
/// is not what its attach's facts derive; it states the refusal of a write whose line is not the line just
/// ahead of it; it states a landed hold of no write the record states as passed on with no terminal; or it
/// passes the replay's budget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Untaken {
    Formless,
    Unattached,
    Unevidenced,
    Misqualified,
    Late,
    Unpassed,
    Over,
}

impl Retained {
    /// The counts of what is retained: the writes, the attaches' profiles and the writes' digests.
    pub(crate) fn counts(&self) -> (usize, usize, usize) {
        (self.writes.len(), self.attaches.len(), self.pieces)
    }

    /// `take` takes one whole decoded line of the record under the budget of `pieces` digests, `attaches`
    /// profiles and `writes` write lines. The budget is tested from the line as it was parsed, ahead of any
    /// copy of it: by the count of the digests a write's line states, by its being a write's line, and by its
    /// being an attach's line. So the first line past the
    /// budget is refused with nothing grown: a record of many small lines, or of one line of many digests,
    /// ends in a refusal, and in no doubled vector that the process has no room for. The count of write
    /// lines is a budget of its own because a refused write gives its digests' charge back and keeps its
    /// entry: a record of many writes that the driver each refused stays inside any budget of digests.
    ///
    /// A write's line is taken only where it names an attach whose line stands ahead of it and states the
    /// facts of that attach, and only where its `qualified` is what the profile those facts derive gives for
    /// its range ([`attributed`]): the wrapper states each driver's attach ahead of every line of that
    /// driver's and states a write as qualified by the profile of its driver's attach alone, so a line that
    /// states another answer, in either direction, is none of its lines. An attach whose driver stated no
    /// facts is no fault by itself; a write under it is, since nothing derives its qualification. A read's
    /// line, a hold's line and the line of an arming's end are the wrapper's only behind an attach's line
    /// too: the wrapper states each of them at a command of one driver, and states that driver's attach
    /// ahead of every line of it. A hold's line with no attach ahead of it states a hold that no driver
    /// of the record made, and a trip record beside it would be read as the cycle's held unit.
    ///
    /// A refusal's line is taken only for the write whose line is the line just ahead of it: the wrapper
    /// states a refusal behind the driver's answer to the submit, with no line between. A refusal that
    /// names an earlier write is none of its lines: taken, it would take out of the plan the pieces of a
    /// write the device may hold.
    ///
    /// A tenure arms one hold, and an `unheld` line states that the arming ended with none. The tenure
    /// runs on behind it, so every other line is taken there as it is elsewhere. A hold's line and a
    /// second `unheld` line behind it are none of the wrapper's: taken, a hold's line there would have a
    /// trip record of that hold read as the cycle's held unit.
    ///
    /// A landed hold withheld the completion of a write the wrapper stated and passed on, and while it
    /// waits for that completion the wrapper passes on no later write over a byte of the range. So the
    /// last write the record states that shares a byte with a landed hold's range is that write, of
    /// exactly the hold's range and with no terminal: the wrapper states a hold behind no write over the
    /// range that completed, failed or was refused, behind no later write that meets the range at
    /// another start or length, whose bytes the range could hold in the held write's place, and behind
    /// no range it stated no write over. A write that begins where the range ends, or ends where it
    /// begins, shares no byte with it. The hold keeps that write's place: its digests are what the trip
    /// record's new image is held to ([`tripped`]), and the writes ahead of it state what its range held
    /// at the hold ([`stood_under`]). A kept write has no line, and a kept hold is bound to none.
    ///
    /// # Errors
    ///
    /// [`Untaken::Over`] for a line that passes the budget, with nothing retained of it,
    /// [`Untaken::Unattached`], [`Untaken::Unevidenced`] and [`Untaken::Misqualified`] for a write's line
    /// as [`attributed`] gives them, [`Untaken::Unattached`] for a read's line, a hold's line and an
    /// `unheld` line with no attach's line ahead
    /// of it, [`Untaken::Late`] for a refusal of another write than the one just stated,
    /// [`Untaken::Unpassed`] for a landed hold's line where the last write the record states that shares
    /// a byte with its range is of another start or length or has a terminal, or the record states none, and
    /// [`Untaken::Formless`] for a line inside the budget that
    /// [`lined`] refuses, for a whole line behind a hold's line, and for a hold's line or an `unheld`
    /// line behind an `unheld` line.
    pub(crate) fn take(
        &mut self,
        line: &Value,
        (pieces, attaches, writes): (usize, usize, usize),
    ) -> Result<(), Untaken> {
        let digests = line.get("sha256").and_then(Value::as_array);
        let digests = digests.map_or(0, Vec::len);
        let attach = usize::from(line.get("profile").is_some());
        let write = usize::from(line.get("write").is_some());
        let over = self.pieces.saturating_add(digests) > pieces
            || self.attaches.len().saturating_add(attach) > attaches
            || self.writes.len().saturating_add(write) > writes;
        if over {
            return Err(Untaken::Over);
        }
        if self.parked.is_some() {
            // A line behind a hold's line is none of the wrapper's, which passes nothing on behind a hold.
            return Err(Untaken::Formless);
        }
        let armed = line.get("held").is_some() || line.get("unheld").is_some();
        if self.ended && armed {
            // The tenure's one arming ended with no hold: the wrapper states no hold and no second end.
            return Err(Untaken::Formless);
        }
        if line.get("write").is_some() {
            attributed(line, &self.attaches)?;
        }
        if (line.get("read").is_some() || armed) && self.attaches.is_empty() {
            return Err(Untaken::Unattached);
        }
        let stated = self.fresh.then(|| self.writes.len() as u64 - 1);
        let refused = line.get("refused").and_then(Value::as_u64);
        if refused.is_some_and(|number| Some(number) != stated) {
            return Err(Untaken::Late);
        }
        let ahead = self.writes.len();
        lined(line, &mut self.writes, &mut self.attaches, self.completions)
            .ok_or(Untaken::Formless)?;
        self.completions += usize::from(line.get("completed").is_some());
        self.fresh = self.writes.len() > ahead;
        self.parked = parked(line);
        if let Some(hold) = self.parked.as_ref().filter(|hold| !hold.kept) {
            let ranged = (hold.start, u64::from(hold.len));
            // Each range a line states was admitted as a device range, whose end fits.
            let end = ranged.0 + ranged.1;
            let meets = |write: &Stated| write.start < end && ranged.0 < write.start + write.len;
            let held = |at: &usize| {
                let write = &self.writes[*at];
                (write.start, write.len) == ranged && matches!(write.fate, Fate::Flying)
            };
            let passed = self.writes.iter().rposition(meets).filter(held);
            self.landed = Some(passed.ok_or(Untaken::Unpassed)?);
        }
        self.ended |= line.get("unheld").is_some();
        // A line adds at most one write, with the digests the test above counted, or one attach's profile.
        let added = self.writes[ahead..].iter();
        self.pieces += added.map(|write| write.digests.len()).sum::<usize>();
        // A write the driver refused changes no piece, and the replay reads none of its digests: they are
        // let go, and the budget gets their charge back.
        let refused = line.get("refused").and_then(Value::as_u64);
        let refused = refused.and_then(|number| usize::try_from(number).ok());
        if let Some(write) = refused.and_then(|number| self.writes.get_mut(number)) {
            self.pieces -= std::mem::take(&mut write.digests).len();
        }
        Ok(())
    }
}

/// `replay_within` is [`replay`] under a budget of what the replay retains across the record's lines: a
/// digest for each piece of each write line, of which it takes `pieces`, each attach's profile, of which
/// it takes `attaches`, and an entry for each write line, of which it takes `writes`. The record's and a
/// line's bounds hold the bytes read; this holds what stays decoded.
///
/// # Errors
///
/// The reason, for a first line that is no header of the record, for a whole line that passes
/// [`LINE_LIMIT`] bytes, that is not the one text of its value, that [`lined`] refuses or that stands
/// behind a hold's line, the record's last, for a last line
/// with no line feed that passes [`LINE_LIMIT`] bytes, which is no torn line of the wrapper's, or that
/// begins behind a whole hold's line, where the wrapper begins no append, for a write's
/// line that names no attach's line ahead of it, that names an attach whose line states no facts, or whose
/// `qualified` is not what its attach's facts derive, for a read's line, a hold's line or an `unheld`
/// line with no attach's line ahead of it
/// ([`Retained::take`]), for a record
/// that
/// states more pieces of writes, more attaches or more write lines than the budget, and for a shorter piece over a settled one,
/// which [`settled`] refuses. The reason as well, for a line that states the regions of an arming at
/// another place than the record's first behind its header, under another instant than the header's,
/// or under a name that no instant has where the line states no `behind` and no point has where it
/// states one, for a hold's line that states another instant than the header's or a `kept` that is
/// not what that instant states,
/// for a record whose last line states a hold and that states no regions its hold was armed by, and
/// for a record whose last line states a hold behind a
/// write, stated ahead of the hold's write, that the hold's state names ahead of it
/// under those regions, whatever came of that write, or the hold of a write that its state does not
/// name behind the writes ahead that a driver took ([`preempted`], and [`publications`] for a record
/// that a point armed): the wrapper asks its hold at each write's submit, and the hold takes the
/// first write its state names. The reason as well, for a record whose last line states a hold over
/// a write, stated ahead of the hold's write, that shares a byte with the held range and was with a
/// driver at the hold: one whose completion's line stands behind the held write's line, whatever the
/// count of attaches, and one with no terminal that names the attach of the hold, which is the held
/// write's attach for a landed hold and the record's one attach for a kept hold. The wrapper ends
/// its arming where such a write is still with a driver. A kept hold in a record of more than one
/// attach is not asked of a write with no terminal: the record does not state which driver made it.
pub(crate) fn replay_within(
    record: &[u8],
    (pieces, attaches, writes): (usize, usize, usize),
) -> Result<Replay, String> {
    let header =
        Header::of(record).ok_or_else(|| format!("{WRITES} opens with no header of the record"))?;
    // The header's line is the record's first, which the header's reader held to the bound of a line.
    let lines = (record.split_inclusive(|byte| *byte == b'\n')).skip(1);
    let mut retained = Retained::default();
    let mut reach: Option<(u64, usize)> = None;
    // The regions the record's hold was armed by, where the record's first line behind its header
    // states them.
    let mut regions: Option<((u64, u64), bool)> = None;
    for (at, line) in lines.enumerate() {
        let Some(line) = line.strip_suffix(b"\n") else {
            // A last line with no line feed is an append the tenure's end cut. The wrapper appends no line
            // of more than the bound, so a longer tail is no torn line of its own.
            if line.len() > LINE_LIMIT {
                let line = at + 2;
                return Err(format!(
                    "line {line} of {WRITES} passes {LINE_LIMIT} bytes with no line feed"
                ));
            }
            // The wrapper latches the record with its hold's line and begins no append behind it, so
            // bytes behind a whole hold's line are no torn append of its own.
            if retained.parked.is_some() {
                let line = at + 2;
                return Err(format!(
                    "line {line} of {WRITES} begins behind the hold's line, which the wrapper appends \
                     nothing behind"
                ));
            }
            break;
        };
        if line.len() > LINE_LIMIT {
            let line = at + 2;
            return Err(format!("line {line} of {WRITES} passes {LINE_LIMIT} bytes"));
        }
        // The wrapper writes each line as the one text of its value, so a whole line that is not that text,
        // one that states a member twice among them, is none of its lines.
        let stated = (serde_json::from_slice::<Value>(line).ok())
            .filter(|stated| stated.to_string().as_bytes() == line);
        let ends = stated.as_ref().and_then(ended);
        // The wrapper states the regions its hold was armed by once, behind the header and ahead of its
        // first attach's line, under the instant of its record: a line of them at another place, or
        // of another instant, is none of its lines. A point arms a state of its own list, which the
        // line states with `behind`, and a tenure with no point arms an instant of the other list: a
        // line that names a state of neither list for its kind is none of the wrapper's either.
        if let Some((instant, armed, behind)) = stated.as_ref().and_then(armed_by) {
            let named = match behind {
                true => Instant::POINTS.contains(&instant),
                false => Instant::ALL.contains(&instant),
            };
            if at > 0 || instant != header.instant || !named {
                let line = at + 2;
                return Err(format!(
                    "line {line} of {WRITES} states the regions of an arming, and is not the \
                     record's first line behind its header, states another instant than the \
                     header, or names a state that no instant has, or with `behind` no point"
                ));
            }
            regions = Some((armed, behind));
        }
        // A hold's line states the hold of the record's own tenure: the header's instant, and whether
        // that instant keeps its write. A line that states another is none of the wrapper's, and is
        // refused ahead of every use of the hold: taken, a landed hold under a state that keeps its
        // write would take a write's line for the held write and be held to that state's rule.
        if let Some(hold) = stated.as_ref().and_then(parked) {
            let (of, keeps) = (header.instant, header.instant.keeps());
            if (hold.instant, hold.kept) != (of, keeps) {
                let line = at + 2;
                return Err(format!(
                    "line {line} of {WRITES} states a hold of another instant than the header, or \
                     one that keeps its write where the header's instant lands it, or the reverse"
                ));
            }
        }
        let taken = match &stated {
            Some(line) => retained.take(line, (pieces, attaches, writes)),
            None => Err(Untaken::Formless),
        };
        match taken {
            Ok(()) => {}
            Err(Untaken::Formless) => {
                let line = at + 2;
                return Err(format!("line {line} of {WRITES} is no line of the record"));
            }
            Err(Untaken::Unattached) => {
                let line = at + 2;
                return Err(format!(
                    "line {line} of {WRITES} states a write that names no attach's line ahead of it, \
                     or a read, a hold or the end of an arming with no attach's line ahead of it"
                ));
            }
            Err(Untaken::Late) => {
                let line = at + 2;
                return Err(format!(
                    "line {line} of {WRITES} states the refusal of a write whose line is not the \
                     line just ahead of it"
                ));
            }
            Err(Untaken::Unpassed) => {
                let line = at + 2;
                return Err(format!(
                    "line {line} of {WRITES} states the hold of a landed write, and the last write \
                     the record states over a byte of its range is none of that range with no terminal"
                ));
            }
            Err(Untaken::Unevidenced) => {
                let line = at + 2;
                return Err(format!(
                    "line {line} of {WRITES} states a write of an attach whose line states no facts \
                     to derive the write's qualification from"
                ));
            }
            Err(Untaken::Misqualified) => {
                let line = at + 2;
                return Err(format!(
                    "line {line} of {WRITES} states a write as qualified, or as not, against the \
                     profile that its attach's facts derive"
                ));
            }
            Err(Untaken::Over) => {
                return Err(format!(
                    "{WRITES} states more than {pieces} pieces of writes or {attaches} attaches, or \
                     more than {writes} writes"
                ));
            }
        }
        // The first line that states the furthest byte: a reading holds it to the bytes of its exercise.
        if let Some(end) = ends.filter(|end| reach.is_none_or(|(furthest, _)| *end > furthest)) {
            reach = Some((end, at + 2));
        }
    }
    let Retained {
        writes,
        attaches,
        parked,
        landed,
        ..
    } = retained;
    let profiles: Vec<Value> = attaches.into_iter().map(|attach| attach.stated).collect();
    let pieces =
        settled(&writes).map_err(|unsettled| format!("{WRITES} states {}", unsettled.stated()))?;
    let unjudged = (pieces.plan.len() - pieces.compared) as u64 - pieces.overlapped;
    // A hold's write is the first its state names, by the regions the record states its hold was armed
    // by. A record of a hold that states no regions gives the rule nothing to hold the hold to, and does
    // not replay. A held write that lies elsewhere than its state names its write under those regions
    // is none the wrapper's hold would have taken. The wrapper asks its hold at each write's submit,
    // ahead of the write's line and of the driver, so a write stated ahead of the held one that the
    // state names ahead of it is one the wrapper's hold would have taken, whatever its terminal: a
    // refused write among them, which a point's hold is asked of as any other hold is. A hold with
    // no point is also held to take its own write behind the writes ahead that a driver took: one
    // it would pass on is none it held.
    // Either way the record is no history of a tenure's hold, and no trip record beside it is read as
    // one.
    let ahead = &writes[..landed.unwrap_or(writes.len())];
    let mut counted = None;
    if let Some(hold) = &parked {
        let Some((regions, behind)) = regions else {
            return Err(format!(
                "{WRITES} states a hold and no line of the regions its hold was armed by"
            ));
        };
        if behind {
            let stated = submitted(&writes);
            let held = ((hold.start, hold.len), ahead.len());
            counted = publications(&header, regions, &stated, held);
            if counted.is_none() {
                return Err(format!(
                    "{WRITES} states the hold of a write that is not the first its state names \
                     behind a publication"
                ));
            }
        } else if let Some(why) = preempted(&header, regions, hold, ahead) {
            return Err(format!(
                "{WRITES} states the hold of a write that is not the first its state names: {why}"
            ));
        }
        // The wrapper ends its arming where an earlier write over the range of the write its hold takes
        // is still with a driver. A driver lets go of a write by its refusal, by its completion, whose
        // line the wrapper states ahead of handing it on, or by its proven stop, behind which it takes
        // no write and reports no completion. So the record shows such a write in two forms. A write
        // whose completion's line stands behind the held write's line was with its driver at the
        // hold, whatever the count of attaches: a stop that let go of it would have left no such
        // line. A write with no terminal that names the held write's attach was with that driver,
        // which took the held write and so had not stopped. A kept write has no line and names no
        // attach: in a record of one attach it is that attach's, and behind a second attach the
        // record does not say which driver made the hold, so the second form is not asked there.
        let (start, end) = (hold.start, hold.start + u64::from(hold.len));
        let holder = match landed {
            Some(held) => Some(writes[held].attach),
            None => (profiles.len() == 1).then_some(0),
        };
        let meets = |write: &&Stated| write.start < end && start < write.start + write.len;
        for write in ahead.iter().filter(meets) {
            if write.done.is_some_and(|(stated, _)| stated > ahead.len()) {
                return Err(format!(
                    "{WRITES} states a hold over a write that shares a byte with its range and \
                     whose completion's line stands behind the held write's line: the wrapper \
                     ends its arming where an earlier write over the range is still with a driver"
                ));
            }
            if matches!(write.fate, Fate::Flying) && Some(write.attach) == holder {
                return Err(format!(
                    "{WRITES} states a hold over a write with no terminal that shares a byte \
                     with its range and that the attach of the hold passed on: the wrapper ends \
                     its arming where an earlier write over the range is still with a driver"
                ));
            }
        }
    }
    // A landed hold's write is the last the record states at its range: the writes ahead of it state what
    // the range held when the wrapper read it at the hold.
    let stood = landed.map_or_else(Vec::new, |held| stood_under(&writes[..held], &writes[held]));
    let landed = landed.map(|held| writes[held].digests.clone());
    let unsent = (writes.iter()).any(|write| matches!(write.fate, Fate::Unsent));
    Ok(Replay {
        header,
        plan: pieces.plan,
        compared: pieces.compared,
        unjudged,
        overlapped: pieces.overlapped,
        unsent,
        profiles,
        parked,
        landed,
        stood,
        published: counted,
        pointed: regions.is_some_and(|(_, behind)| behind),
        reach,
        sha256: sha256_of(record),
    })
}

/// `submitted` is each write of `writes`, in the record's order, as the replay of a point's hold reads
/// it ([`publications`]): a write the driver refused among them, which that hold was asked of at its
/// submit and did not count.
fn submitted(writes: &[Stated]) -> Vec<Submitted> {
    let stated = |(number, write): (usize, &Stated)| Submitted {
        // `lined` admitted each write's length as a device range's, which fits.
        range: (write.start, write.len as u32),
        number,
        taken: !matches!(write.fate, Fate::Refused),
        done: write.done,
        whole: matches!(write.fate, Fate::Completed(true)),
    };
    writes.iter().enumerate().map(stated).collect()
}

/// What the writes ahead of a landed hold's write left at one piece of that write, as the record states
/// it ([`stood_under`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Beneath {
    /// One completed write stands there, no longer than the held piece and under no unresolved write but
    /// qualified ones that state its image again: its
    /// piece, whose bytes the range held at the hold.
    Image(Settled),
    /// One completed write stands there under no unresolved write, longer than the held piece.
    /// The record states that write's digest at the write's length and the trip record states the piece's
    /// old image at the held piece's, so the read at the hold is held to that write by nothing.
    OtherLength,
    /// The record states no one image of the piece: fresh space, a piece under an unresolved write that is
    /// not qualified, which may leave any bytes, or that states another image, and a piece whose remaining
    /// bytes lie under no digest ([`Stood::unheld`]).
    Unstated,
}

/// `stood_under` is what the writes `ahead` of a landed hold's write left at each piece of that write, `held`,
/// in the device's order, as the record states it. Where one completed write stands at a piece, no
/// longer than the held piece and under no unresolved write but qualified ones that state its image
/// again, the piece held that write's bytes at the hold: the
/// wrapper read the range then with no earlier write over it still with a driver, and the trip record's
/// old image is held to that write's piece ([`Replay::lost`]). Where the one completed write is
/// longer than the held piece, the record holds no digest of the bytes the wrapper read there:
/// the piece is stated apart, and the check passes no cycle whose landed hold has one
/// ([`Report::verdict`]). Every other piece is one the record states no one image of.
///
/// The profile gives a qualified write as whole or absent, so a failed or unanswered rewrite of the
/// settled image leaves that image either way. The piece held the completed write's bytes at the hold
/// over that write's length, and the trip record's digest of the read at the hold at that length is
/// held to it: the piece's old image for a write of the held piece's length, and for a shorter one the
/// digest of the piece's first bytes at that length ([`Trip::prefixes`]). No one image is stated of a
/// piece under an unresolved write that is not qualified, which may leave any bytes, or that states
/// another image, and of a piece whose remaining bytes lie under no digest ([`Stood::unheld`]).
///
/// Each piece is read from the fold of the writes ahead ([`folded`]), and from no plan of them: those
/// writes are a part of a record, which [`settled`] holds whole, and what they left at another piece
/// says nothing of the held one. A piece elsewhere that a write behind the held write's line settles
/// again, a shorter write there or a qualified write whose unit a later write cut, so takes no held
/// piece's image away.
fn stood_under(ahead: &[Stated], held: &Stated) -> Vec<Beneath> {
    let (pieces, _) = folded(ahead);
    let piece = |at: usize| {
        let offset = (at * PIECE) as u64;
        let len = (held.len - offset).min(PIECE as u64) as u32;
        let under = pieces.get(&(held.start + offset));
        let again = |later: &Settled, old: &Settled| {
            let qualified = ahead[later.write as usize].qualified;
            qualified && (later.len, &later.sha256) == (old.len, &old.sha256)
        };
        let one = under.and_then(|under| {
            (under.settled.as_ref())
                .filter(|old| !under.unheld && under.later.iter().all(|later| again(later, old)))
        });
        match one {
            Some(image) if image.len == len => Beneath::Image(image.clone()),
            Some(image) if image.len < len => Beneath::Image(image.clone()),
            Some(_) => Beneath::OtherLength,
            None => Beneath::Unstated,
        }
    };
    (0..held.digests.len()).map(piece).collect()
}

/// Why the hold of the write of `hold` is refuted under `regions`, the regions the record states
/// its hold was armed by ([`refuted`]), or `None`: the held write lies elsewhere than the state of the
/// record's
/// tenure, `of`, names its write under them, a write of `ahead`, the writes the record states ahead
/// of it, is one that the state names ahead of that write, or the held write is none the state names
/// behind them. It is the selection rule of the wrapper's
/// hold, run in the record's order as the wrapper ran it, for a hold that keeps its write and for one
/// that lands it. Each write of `ahead` goes to the rule with what the record states came of
/// it ([`Fate`]): the hold is asked of each, whatever its terminal, since the wrapper asks at the
/// write's submit, and counts each that a driver took, with a completion's line, whole or failed, an
/// `unsent` one among the failed, or with no terminal. A write the driver refused is asked and not
/// counted. For a kept hold, whose write has no line,
/// `ahead` is every write of the record; for a landed one, the writes ahead of the held write's line.
fn preempted(
    of: &Header,
    regions: (u64, u64),
    hold: &Parked,
    ahead: &[Stated],
) -> Option<&'static str> {
    // `lined` admitted each write's length as a device range's, which fits.
    let stated = |write: &Stated| ((write.start, write.len as u32), write.fate);
    refuted(
        of,
        regions,
        ahead.iter().map(stated),
        (hold.start, hold.len),
    )
}

/// `ended` is the byte behind the last one that a write's line, a read's line, a hold's line or the line of
/// an arming that ended with no hold states, the sum of its start and its length: `None` for a line of
/// another kind, and for one whose sum does not fit, which [`lined`] refuses.
fn ended(line: &Value) -> Option<u64> {
    let inner = ["read", "held", "unheld"];
    let ranged = (inner.into_iter().find_map(|kind| line.get(kind))).unwrap_or(line);
    let (start, len) = (ranged.get("start")?.as_u64()?, ranged.get("len")?.as_u64()?);
    start.checked_add(len)
}

/// One source of the device's bytes for a reading: the kernel's block node, the driver a start's owner
/// attached, or the simulated medium of a case.
pub(crate) trait Medium {
    /// `read` reads the unit of [`PIECE`] bytes at `start`, a multiple of [`PIECE`], and returns the count of
    /// bytes it read, which is below [`PIECE`] for a short read.
    ///
    /// # Errors
    ///
    /// The reason the source gave no read of the unit.
    fn read(&mut self, start: u64, into: &mut [u8; PIECE]) -> Result<usize, String>;
}

/// The first piece a reading found to hold no image the record admits: `write` is the completed write over the
/// piece, or the later write where none stands under it, `len` is the piece's extent, the most bytes an image
/// the record admits for it holds, and `given` is the count of those bytes the medium gave, below `len` for a
/// short read and `len` for a piece that read whole with other bytes. A completed write that the read at a
/// landed hold found lost ([`Replay::lost`]) is stated the same way: by that write, its piece and the piece's
/// length as `given`, since the wrapper's read gave the piece whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failed {
    pub(crate) write: u64,
    pub(crate) start: u64,
    pub(crate) len: u32,
    pub(crate) given: u32,
}

/// What one read of a piece of the plan gave: the count of bytes, and the SHA-256 of those bytes at each
/// length the record admits for the piece, the lengths of its images that the read reached. A reading keeps
/// one for each piece it read, in the plan's order, behind its report's line, and the comparison of the plan
/// with them is the verdict: the reading runs it on what it just read, and the check runs it again on the
/// kept ones against its own replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seen {
    pub(crate) start: u64,
    pub(crate) given: u32,
    /// Each admitted length the read reached, in ascending order, with the digest of the bytes up to it.
    pub(crate) images: Vec<(u32, String)>,
}

impl Seen {
    /// What a read of `piece` that gave the first `given` bytes of `unit` leaves: a digest at each length
    /// of an image the record admits for the piece, as far as the read went, and at the length of the
    /// held unit's piece that the read stands for too ([`Judged::held`]).
    fn of(piece: &Judged, unit: &[u8; PIECE], given: usize) -> Self {
        let admitted = piece.settled.iter().chain(&piece.later);
        let lengths = admitted.map(|image| image.len).chain(piece.held);
        let lengths: BTreeSet<u32> = lengths.collect();
        let reached = lengths.into_iter().filter(|len| *len as usize <= given);
        Self {
            start: piece.start,
            given: given as u32,
            images: reached
                .map(|len| (len, sha256_of(&unit[..len as usize])))
                .collect(),
        }
    }

    /// Whether the read gave the bytes `stated` states: it reached their length and holds their digest.
    fn holds(&self, stated: &Settled) -> bool {
        let held = self.images.iter().find(|(len, _)| *len == stated.len);
        stated.len <= self.given && held.is_some_and(|(_, sha256)| *sha256 == stated.sha256)
    }

    /// `narrow` leaves the read as a read of `piece` alone keeps it: with the digests at the lengths of
    /// the images that `piece` admits, and no other. One read that stands for a piece of the plan and for
    /// a piece of the held unit keeps a digest at each one's lengths, and each of the report's two lists
    /// keeps the read with its own.
    fn narrow(&mut self, piece: &Judged) {
        let images = || piece.settled.iter().chain(&piece.later);
        (self.images).retain(|(len, _)| images().any(|image| image.len == *len));
    }

    /// Whether this read and `other` can be one read of a piece: they state the same count of bytes, and
    /// the same digest at each length both keep.
    fn agrees(&self, other: &Self) -> bool {
        let same = |(len, sha256): &(u32, String)| {
            let kept = other.images.iter().find(|(length, _)| length == len);
            kept.is_none_or(|(_, digest)| digest == sha256)
        };
        self.given == other.given && self.images.iter().all(same)
    }

    /// The observation as one line behind a report's line: the start, the bytes given, and each digest by
    /// its length.
    fn line(&self) -> String {
        format!("{}\n", self.value())
    }

    fn value(&self) -> Value {
        let images: serde_json::Map<String, Value> = (self.images.iter())
            .map(|(len, sha256)| (len.to_string(), json!(sha256)))
            .collect();
        json!([self.start, self.given, images])
    }

    /// `parse` reads one line of [`Seen::line`], without its line feed: `None` for a line that is not, byte
    /// for byte, the line of the observation it states.
    fn parse(line: &str) -> Option<Self> {
        let seen = Self::stated(&serde_json::from_str(line).ok()?)?;
        (seen.line().trim_end_matches('\n') == line).then_some(seen)
    }

    /// `stated` is the observation that `value` states in the form of [`Seen::value`]: `None` for a form
    /// that is not that one, for a count past the bytes of one read ([`PIECE`]), and for a digest at no
    /// byte or at a length past the count, which no read leaves.
    fn stated(value: &Value) -> Option<Self> {
        let [start, given, images] = value.as_array()?.as_slice() else {
            return None;
        };
        let given = u32::try_from(given.as_u64()?).ok();
        let given = given.filter(|given| *given as usize <= PIECE)?;
        let image = |(len, sha256): (&String, &Value)| {
            let len = len.parse::<u32>().ok();
            Some((
                len.filter(|len| (1..=given).contains(len))?,
                digest(sha256)?,
            ))
        };
        let images: Option<Vec<(u32, String)>> = images.as_object()?.iter().map(image).collect();
        let mut images = images?;
        images.sort();
        Some(Self {
            start: start.as_u64()?,
            given,
            images,
        })
    }

    /// Whether the observation is what a read of `piece` leaves ([`Seen::of`]): a digest at each length
    /// of an image the record admits for `piece` that the read reached, and at no other length. One that
    /// lacks such a digest states no bytes for the image to be held to, and would read as a third image
    /// by saying nothing; one with a digest at another length states what no read of the piece gave.
    fn reads(&self, piece: &Judged) -> bool {
        let images = || piece.settled.iter().chain(&piece.later);
        let kept = |len: u32| self.images.iter().filter(|(kept, _)| *kept == len).count();
        let admitted = |len: u32| images().any(|image| image.len == len);
        let known =
            |(len, _): &(u32, String)| *len <= self.given && admitted(*len) && kept(*len) == 1;
        let reached = |image: &Settled| image.len > self.given || kept(image.len) == 1;
        self.images.iter().all(known) && images().all(reached)
    }
}

/// What a reading read of the unit a hold left: the trip record it read, by the SHA-256 of that record's
/// line, the hold that record states, what the read of each piece of the unit gave, in the device's order,
/// the class each of those pieces read as with the unit's own ([`CLASSES`]), and whether the record's two
/// images are one in every piece (`same`): such a unit, where its reads gave that one image, reads as its
/// hold requires and shows nothing, which
/// is a fault of the exercise's pattern and no torn unit. A unit that the road read in part keeps the
/// reads it gave, fewer than the unit's pieces, with their classes, and reads whole as neither image:
/// what a piece gave is not lost where a later read was refused or the start's wait ended. The check
/// derives the classes again from the reads and the trip record it finds, and holds the stated ones to
/// them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Unit {
    pub(crate) trip: String,
    pub(crate) hold: Parked,
    pub(crate) seen: Vec<Seen>,
    pub(crate) pieces: Vec<&'static str>,
    pub(crate) whole: &'static str,
    pub(crate) same: bool,
}

impl Unit {
    /// The unit `trip` states as `seen` read it: `None` where `seen` holds no read, or a read that is none
    /// of a piece of the unit in the device's order ([`classes`]).
    fn read(trip: &Trip, seen: Vec<Seen>) -> Option<Self> {
        let (pieces, whole) = classes(trip, &seen)?;
        Some(Self {
            trip: sha256_of(trip.line().as_bytes()),
            hold: Parked::of(trip),
            seen,
            pieces,
            whole,
            same: trip.old == trip.new,
        })
    }

    /// Whether the road read each piece of the unit: the reads kept are as many as the unit's pieces.
    fn entire(&self) -> bool {
        self.seen.len() == (self.hold.len as usize).div_ceil(PIECE)
    }

    /// Whether a piece the road read gave other than the unit's hold requires: a kept write's piece that
    /// did not read as it stood, or a landed one's that did not read as the write's. Further reads take
    /// nothing from it.
    fn contrary(&self) -> bool {
        let [old, new, _] = CLASSES;
        let required = if self.hold.kept { old } else { new };
        self.pieces.iter().any(|class| *class != required)
    }

    fn value(&self) -> Value {
        let read: Vec<Value> = self.seen.iter().map(Seen::value).collect();
        json!({
            "trip": self.trip,
            "instant": self.hold.instant.name(),
            "kept": self.hold.kept,
            "start": self.hold.start,
            "len": self.hold.len,
            "read": read,
            "pieces": self.pieces,
            "whole": self.whole,
            "same": self.same,
        })
    }

    /// `stated` is the unit that `value` states in the form of [`Unit::value`].
    fn stated(value: &Value) -> Option<Self> {
        let class = |stated: &Value| CLASSES.into_iter().find(|class| stated == class);
        let seen: Option<Vec<Seen>> = value["read"].as_array()?.iter().map(Seen::stated).collect();
        Some(Self {
            trip: digest(&value["trip"])?,
            hold: Parked {
                instant: Instant::parse(value["instant"].as_str()?)?,
                kept: value["kept"].as_bool()?,
                start: value["start"].as_u64()?,
                len: u32::try_from(value["len"].as_u64()?).ok()?,
            },
            seen: seen?,
            pieces: (value["pieces"].as_array()?.iter())
                .map(class)
                .collect::<Option<_>>()?,
            whole: class(&value["whole"])?,
            same: value["same"].as_bool()?,
        })
    }
}

/// `unit` is the pieces of the unit `trip` states as a reading reads them, behind the record's pieces and
/// through the same road: each with the digest of what it held at the hold and of the held write's bytes.
fn unit(trip: &Trip) -> Vec<Judged> {
    let images = trip.old.iter().zip(&trip.new).enumerate();
    let piece = |(at, (old, new)): (usize, (&String, &String))| {
        let start = trip.start + (at * PIECE) as u64;
        let len = (trip.len as usize - at * PIECE).min(PIECE) as u32;
        let image = |sha256: &String| Settled {
            write: u64::MAX,
            start,
            len,
            sha256: sha256.clone(),
        };
        Judged {
            start,
            settled: Some(image(old)),
            later: vec![image(new)],
            whole: false,
            unqualified: true,
            due: None,
            named: len,
            held: None,
        }
    };
    images.map(piece).collect()
}

/// `classes` is the class each piece of the unit `trip` states read as, by the reads `seen` of them, and the
/// unit's own: old or new where every piece of the unit was read and gave that image, and torn otherwise,
/// so a unit that `seen` holds in part reads whole as neither image. A piece reads as old where the
/// read gave it whole with the digest of what it held at the hold, as new where it gave the held write's,
/// and as torn where it gave neither, a short read among them. A piece whose read gave both images, as
/// the read of a piece whose two images are one can, reads as
/// the image its hold requires: old for a kept write and new for a landed one. A read that gave neither
/// image reads as torn whatever the two images are. The unit's class is taken
/// from the images its pieces' reads gave and not from those labels: a unit that reads whole as the
/// image its hold does not require reads as that image, also where a piece of it is one in both. A unit
/// whose every piece is such reads as its hold requires and shows neither, and [`Report::unit`] passes
/// none. `None` where `seen` holds no read, a read of no
/// piece of the unit, a read that does not hold the digests a read of its piece leaves
/// ([`Seen::reads`]), or reads out of the device's order, a second read of one piece among them.
fn classes(trip: &Trip, seen: &[Seen]) -> Option<(Vec<&'static str>, &'static str)> {
    let [old, new, torn] = CLASSES;
    let pieces = unit(trip);
    // What gave both images, a piece whose two images are one or a unit of such pieces, reads as the
    // image its hold requires.
    let class = |given: (bool, bool)| match given {
        (true, true) if trip.kept => old,
        (true, true) => new,
        (true, false) => old,
        (false, true) => new,
        (false, false) => torn,
    };
    // Whether the read of a piece gave what the piece held at the hold, and whether the write's bytes.
    let given = |(piece, seen): (&Judged, &Seen)| {
        let reads = |image: Option<&Settled>| image.is_some_and(|image| seen.holds(image));
        (reads(piece.settled.as_ref()), reads(piece.later.first()))
    };
    // Each read is of the next piece of the unit that lies at its start.
    let mut rest = pieces.iter();
    let mut read = Vec::with_capacity(seen.len());
    for seen in seen {
        let piece = rest.find(|piece| piece.start == seen.start)?;
        read.push(given((piece, seen.reads(piece).then_some(seen)?)));
    }
    let entire = read.len() == pieces.len();
    let stood = entire && read.iter().all(|(stood, _)| *stood);
    let landed = entire && read.iter().all(|(_, landed)| *landed);
    let whole = class((stood, landed));
    let read: Vec<&'static str> = read.into_iter().map(class).collect();
    (!read.is_empty()).then_some((read, whole))
}

/// `tripped` is the trip record of `dir` as a reading and a check take it beside `replay`, their replay of
/// the writes record, or `None` where no trip record stands and the writes record states no hold: the
/// cycle's first tenure held no unit.
///
/// # Errors
///
/// The reason, as [`Trip::standing`], a trip record beside the mark of a pending publish among it, for
/// a trip record of another tenure than the writes record's header
/// states, by its run, cycle, start, start record and instant, for one that states another hold than
/// the writes record's last line, which the wrapper appends ahead of the trip record, for a landed hold's
/// whose new image is not, digest for digest, the write whose completion the record lacks
/// ([`Replay::landed`]), and where no trip
/// record stands beside a writes record whose last line states a hold: that hold's trip record did not
/// publish or is gone, and the cycle is none that held no unit.
pub(crate) fn tripped(dir: &Path, replay: &Replay) -> Result<Option<Trip>, String> {
    held_to(Trip::standing(dir), replay)
}

/// `held_to` holds `standing`, the trip record one look at its name gave, to `replay` as [`tripped`]
/// states it. A reading takes the record from the one look it made ahead of its reads.
fn held_to(
    standing: Result<Option<Trip>, String>,
    replay: &Replay,
) -> Result<Option<Trip>, String> {
    let Some(trip) = standing? else {
        return match replay.parked {
            Some(_) => Err(format!(
                "no {TRIP} stands beside the hold that the last line of {WRITES} states"
            )),
            None => Ok(None),
        };
    };
    if trip.of != replay.header {
        return Err(format!("{TRIP} is of another tenure than {WRITES} states"));
    }
    if replay.parked.as_ref() != Some(&Parked::of(&trip)) {
        return Err(format!(
            "{TRIP} states another hold than the last line of {WRITES}"
        ));
    }
    if !trip.kept && replay.landed.as_ref() != Some(&trip.new) {
        return Err(format!(
            "{TRIP} states other bytes of the held write than that write's line of {WRITES}"
        ));
    }
    Ok(Some(trip))
}

/// What one road read of the pieces a record has the reading read: the count of the compared pieces the
/// medium gave a read of, the count of the pieces it read whole that the reading judges by nothing
/// (`touched`), the
/// count of the compared ones that read whole as neither what the piece stood as nor a later write's under a write the
/// profile does not qualify, which the reading does not judge, the first of them that read short or as no
/// image the record admits, the reason the reads ended ahead of the last piece, and what each read gave
/// (`seen`), in the plan's order. The counts and the failed piece are the comparison of the plan with
/// `seen` ([`compared_with`]); a report states them in its line and keeps `seen` behind it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Observed {
    pub(crate) read: u64,
    pub(crate) touched: u64,
    pub(crate) neither: u64,
    pub(crate) failed: Option<Failed>,
    pub(crate) unread: Option<String>,
    pub(crate) seen: Vec<Seen>,
}

impl Observed {
    fn unread(why: String) -> Self {
        Self {
            unread: Some(why),
            ..Self::default()
        }
    }

    /// `follow` brings this copy up to `other`, which holds every read this one holds and those made
    /// since: it takes the reads it lacks and the counts as they stand, at the cost of the new reads alone.
    fn follow(&mut self, other: &Self) {
        let known = self.seen.len().min(other.seen.len());
        self.seen.extend_from_slice(&other.seen[known..]);
        (self.read, self.touched, self.neither) = (other.read, other.touched, other.neither);
        self.failed.clone_from(&other.failed);
        self.unread.clone_from(&other.unread);
    }
}

/// `observed` reads each piece of `judged` through `medium`, one unit of [`PIECE`] bytes a read, and holds the
/// piece's bytes to the images the record admits for it: the completed write's digest, or a later write's
/// where an unresolved one covers the piece. A short read counts as a piece the device does not hold,
/// also for a piece of a unit that no completed write stands under. A read is short where it gives fewer
/// bytes than the longest image the record admits for the piece, so the shorter last piece of a completed
/// write under a later write's whole piece is read at the later write's length.
/// The pieces of a later write judged as one unit pass only where all of them read as that write's or all as
/// they stood under it; the first of them that reads as other than it stood fails once another reads as other
/// than the later write's. A piece under a write the profile does not qualify that reads whole as neither
/// image fails nothing and is counted ([`Observed::neither`]); read short, it fails as any piece does. The
/// reads end at the first unit the medium gives no read of. They take `judged` in its order, which for a
/// replay's plan is the compared pieces ahead of those with no image. A compared piece whose read holds its
/// images and gives fewer bytes than a write named there ([`Judged::named`]) is no read of the piece, and
/// ends the reads as a piece of no image read short does.
pub(crate) fn observed(medium: &mut dyn Medium, judged: &[Judged]) -> Observed {
    watched(medium, judged, &mut |_| true)
}

/// The comparison of a plan with what reads of its pieces gave, a piece a step. It is the one place a
/// read's bytes, as the digests the read left, meet the record's: a reading steps it behind each read, and
/// [`compared_with`] steps it over the reads a report kept.
#[derive(Default)]
struct Comparison {
    observed: Observed,
    /// For each later write judged as one unit: whether a piece read as other than that write's, and the
    /// first piece that read as other than it stood under that write.
    units: BTreeMap<u64, (bool, Option<Failed>)>,
}

impl Comparison {
    /// `take` holds what a read of `piece` gave to the images the record admits for the piece
    /// and returns whether it is a read of the piece: `false` ends the reads there, with the reason in
    /// `unread`.
    fn take(&mut self, piece: &Judged, seen: &Seen) -> bool {
        let (given, named) = (seen.given as usize, piece.named as usize);
        let scant = || {
            let at = piece.start;
            format!(
                "the piece at byte {at}: a read of {given} of the {named} bytes the record names there"
            )
        };
        let observed = &mut self.observed;
        if piece.due.is_some() {
            // The record holds no image of the piece: read whole it is judged by nothing, whatever it
            // holds, and a read that gives fewer bytes than the record names there is no read of it.
            if given < named {
                observed.unread = Some(scant());
                return false;
            }
            observed.touched += 1;
            return true;
        }
        // A piece no completed write stands under has no digest to read as it stood, and still must read whole.
        // A read is short where it gives fewer bytes than the longest image the record admits for the piece:
        // under a later write's whole piece, the bytes of a completed write's shorter one are no whole read.
        let short = given < piece.extent() as usize;
        let stood = !short && (piece.settled.as_ref()).is_none_or(|stated| seen.holds(stated));
        let landed = !short && piece.later.iter().any(|stated| seen.holds(stated));
        let mut neither = false;
        let failed = match piece.later.first() {
            // A piece of a unit that reads as neither image fails by itself; one that reads as the later
            // write's fails the unit once another piece reads as other than that write's.
            Some(_) if piece.whole && !stood && !landed => piece.failed(given),
            Some(later) if piece.whole => {
                let (unlanded, moved) = self.units.entry(later.write).or_default();
                *unlanded |= !landed;
                if !stood && moved.is_none() {
                    *moved = piece.failed(given);
                }
                moved.clone().filter(|_| *unlanded)
            }
            _ if stood || landed => None,
            // The landing rule lets a write that does not qualify leave arbitrary bytes in its range, so a
            // third image there is unjudged; a short read is no image at all.
            _ if piece.unqualified && !short => {
                neither = true;
                None
            }
            _ => piece.failed(given),
        };
        // The images hold the piece's bytes as far as the longest of them. Where a write named more bytes
        // there than any image holds, the record has no image of the rest, and a read that does not give
        // the rest is no read of the piece, as it is none of a piece with no image.
        if failed.is_none() && given < named {
            observed.unread = Some(scant());
            return false;
        }
        observed.read += 1;
        observed.neither += u64::from(neither);
        if observed.failed.is_none() {
            observed.failed = failed;
        }
        true
    }
}

/// `compared_with` is the comparison of `plan` with the reads `seen` holds of its pieces, in the plan's
/// order: the counts, the first failed piece and, where a read was no read of its piece, the reason, as
/// the reading that made those reads found them ([`watched`] steps the same comparison). A reading states
/// that verdict in its report's line and keeps the reads behind it; the check runs this over the kept reads
/// and its own replay's plan, so a report's line is held to what its reads show. Reads that are fewer
/// than the plan's pieces leave the rest unread. A read that is not of the plan's piece at its place, a
/// read that does not hold the digests a read of that piece leaves ([`Seen::reads`]), and a read past
/// the plan's last piece, are none of this plan's and end the comparison with the reason.
pub(crate) fn compared_with(plan: &[Judged], seen: &[Seen]) -> Observed {
    compared_as(plan, seen, |_, _| None)
}

/// `compared_as` is [`compared_with`] where `taken_as` may give, for a read of the plan's piece at its
/// place, another observation that the comparison takes in that read's place: what the verdict asks of a
/// piece of the held unit taken as its hold requires ([`Report::verdict`]). The kept read is still held
/// to its place and its form.
fn compared_as(
    plan: &[Judged],
    seen: &[Seen],
    taken_as: impl Fn(&Judged, &Seen) -> Option<Seen>,
) -> Observed {
    let mut comparison = Comparison::default();
    for (at, seen) in seen.iter().enumerate() {
        let foreign = match plan.get(at) {
            Some(piece) if piece.start != seen.start => Some(format!(
                "the read kept at byte {} is none of the piece at byte {}, the plan's next",
                seen.start, piece.start
            )),
            Some(piece) if !seen.reads(piece) => Some(format!(
                "the read kept at byte {} does not hold one digest at each length the record admits \
                 there that the read reached, and none at another",
                seen.start
            )),
            Some(_) => None,
            None => Some(format!(
                "a read is kept at byte {}, past the {} pieces of the plan",
                seen.start,
                plan.len()
            )),
        };
        if let Some(why) = foreign {
            comparison.observed.unread = Some(why);
            break;
        }
        let other = taken_as(&plan[at], seen);
        if !comparison.take(&plan[at], other.as_ref().unwrap_or(seen)) {
            break;
        }
    }
    comparison.observed
}

/// `watched` is [`observed`], and hands `noted` what the reads have observed behind each read that gave
/// bytes, ahead of the decision to stop and of the next read. The read that ends the comparison is noted
/// as every other is: a caller that keeps the note in the reads' place, as a start whose wait ended with
/// no answer does, then holds that read too, and what it gave is not asked of the device again. `noted`
/// returns whether the reads go on: a caller that stopped waiting for them keeps what they had observed
/// by then, and they end there with no further read. A read that the medium refused gave no bytes and is
/// not noted; its reason stands in what the function returns.
fn watched(
    medium: &mut dyn Medium,
    judged: &[Judged],
    noted: &mut dyn FnMut(&Observed) -> bool,
) -> Observed {
    let mut comparison = Comparison::default();
    let mut unit = Box::new([0_u8; PIECE]);
    for piece in judged {
        let given = match medium.read(piece.start, &mut unit) {
            Ok(given) => given.min(PIECE),
            Err(why) => {
                let why = format!("the piece at byte {}: {why}", piece.start);
                comparison.observed.unread = Some(why);
                break;
            }
        };
        let seen = Seen::of(piece, &unit, given);
        let read = comparison.take(piece, &seen);
        comparison.observed.seen.push(seen);
        let on = noted(&comparison.observed);
        if !read || !on {
            break;
        }
    }
    comparison.observed
}

/// The road a reading took to the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Road {
    /// The kernel's block node, ahead of the start's driver bind.
    Kernel,
    /// The driver the start's owner attached, ahead of the cache's first command.
    Attach,
}

impl Road {
    const ALL: [Self; 2] = [Self::Kernel, Self::Attach];

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Kernel => "kernel",
            Self::Attach => "attach",
        }
    }
}

/// The start that makes a reading, or the start a check judges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Start {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    pub(crate) ordinal: u64,
}

/// The reading's report: the first line of `cell-reading`, with the reads the reading kept behind it
/// ([`Report::filed`]). It states the start that read, with the SHA-256 of that start's
/// own start record (`started`), and its road, the start whose
/// tenure the replayed record states with the SHA-256 of that record's bytes as the reading read them, the
/// count of the pieces that record has the reading read (`due`: every piece it names under a write the
/// device took or may have taken), of those the count the reading compares with an image (`settled`: the
/// settled pieces, and those of a judged
/// unit that no completed write stands under), the count of the pieces that the reading does not judge
/// (`unjudged`: those under a write of the record that the record holds no image of, which the reading
/// reads and judges by nothing, and those the reads found to
/// hold neither image under a write the profile does not qualify, which `neither` counts by themselves), the
/// count of the pieces under two or more unresolved writes that the record holds no image of, which the
/// reading reads, judges by nothing and
/// counts apart
/// (`overlapped`), the
/// unresolved writes those pieces are compared with, by the rule that
/// judges each (`whole`: as one unit, by the profile of the attach that passed the write on; `by_piece`: at
/// each piece alone), of the writes compared whole those whose old and new image are equal (`same`: a
/// comparison that checks that the bytes stand and is no trial of the write unit), what the record's attach
/// lines state of each attach's profile (`profiles`, repeated as
/// they stand and judged by nothing), and what the road read: of the compared pieces (`read`), and of the
/// pieces it judges by nothing (`touched`). `writer` and `writes` are
/// `None` where the record did not replay; `observed.unread` then holds the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) by: Start,
    pub(crate) started: Option<String>,
    pub(crate) road: Road,
    pub(crate) writer: Option<u64>,
    pub(crate) writes: Option<String>,
    /// The count of the pieces the record has the reading read: those it compares with an image (`settled`)
    /// and those it judges by nothing, which the record names under a write the device took or may have taken
    /// and holds no image of.
    pub(crate) due: u64,
    pub(crate) settled: u64,
    pub(crate) unjudged: u64,
    pub(crate) overlapped: u64,
    pub(crate) whole: Vec<u64>,
    pub(crate) by_piece: Vec<u64>,
    pub(crate) same: Vec<u64>,
    pub(crate) profiles: Vec<Value>,
    /// What the reading found at the trip record's name ahead of its reads ([`Lodged`]). It stands whether
    /// or not the entry was a trip record the reading took and whatever the reading read of its unit.
    pub(crate) trip: Lodged,
    /// What the reading read of the unit the cycle's hold left. `None` where no trip record stood beside
    /// a writes record that states no hold: the cycle held no unit, which by itself puts no reason into
    /// `unread`. `None` as well where the reading took no trip record ([`tripped`]: a record it refuses,
    /// or none beside a hold's line), where the road gave no read of a piece of the unit, and where the
    /// writes record did not replay; `unread` then holds a reason, which is the reads' own where they
    /// ended ahead of the unit, and not the trip record's. So `None` alone does not show that the cycle
    /// held no unit. A unit whose pieces the road read in part is stated with the reads it gave, and a
    /// piece that read short is a read of its piece: it is stated, with the class torn.
    pub(crate) held: Option<Unit>,
    pub(crate) observed: Observed,
}

impl Report {
    pub(crate) fn line(&self) -> String {
        let (authority, coverage) = Composition::Cache { named: None }.words();
        let failed = self.observed.failed.as_ref().map(|failed| {
            json!({
                "write": failed.write,
                "start": failed.start,
                "len": failed.len,
                "given": failed.given,
            })
        });
        let value = json!({
            "record": READING,
            "form": FORM,
            "run": self.by.run,
            "cycle": self.by.cycle,
            "ordinal": self.by.ordinal,
            "started": self.started,
            "authority": authority,
            "coverage": coverage,
            "road": self.road.word(),
            "writer": self.writer,
            "writes": self.writes,
            "due": self.due,
            "settled": self.settled,
            "unjudged": self.unjudged,
            "overlapped": self.overlapped,
            "whole": self.whole,
            "by_piece": self.by_piece,
            "same": self.same,
            "profiles": self.profiles,
            "trip": self.trip.value(),
            "held": self.held.as_ref().map(Unit::value),
            "read": self.observed.read,
            "touched": self.observed.touched,
            "neither": self.observed.neither,
            "failed": failed,
            "unread": self.observed.unread,
        });
        format!("{value}\n")
    }

    /// `parse` reads a report's line, with its line feed: `None` for a line that is not, byte for byte, the line
    /// [`Report::line`] writes for the report it states, and for one that counts more pieces as read as
    /// neither image than it counts as unjudged.
    pub(crate) fn parse(line: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(line.strip_suffix('\n')?).ok()?;
        let whole = |member: &Value| member.as_u64();
        let numbers = |member: &Value| -> Option<Vec<u64>> {
            member.as_array()?.iter().map(Value::as_u64).collect()
        };
        let narrow = |member: &Value| u32::try_from(member.as_u64()?).ok();
        let failed = &value["failed"];
        let failed = match failed.is_null() {
            true => None,
            false => Some(Failed {
                write: whole(&failed["write"])?,
                start: whole(&failed["start"])?,
                len: narrow(&failed["len"])?,
                given: narrow(&failed["given"])?,
            }),
        };
        let (writer, unread, road) = (&value["writer"], &value["unread"], value["road"].as_str()?);
        let writes = &value["writes"];
        let started = &value["started"];
        let held = &value["held"];
        let report = Self {
            by: Start {
                run: value["run"].as_str()?.to_owned(),
                cycle: whole(&value["cycle"])?,
                ordinal: whole(&value["ordinal"])?,
            },
            started: match started.is_null() {
                true => None,
                false => Some(digest(started)?),
            },
            road: (Road::ALL.into_iter()).find(|known| known.word() == road)?,
            writer: match writer.is_null() {
                true => None,
                false => Some(whole(writer)?),
            },
            writes: match writes.is_null() {
                true => None,
                false => Some(digest(writes)?),
            },
            due: whole(&value["due"])?,
            settled: whole(&value["settled"])?,
            unjudged: whole(&value["unjudged"])?,
            overlapped: whole(&value["overlapped"])?,
            whole: numbers(&value["whole"])?,
            by_piece: numbers(&value["by_piece"])?,
            same: numbers(&value["same"])?,
            profiles: (value["profiles"].as_array()?.iter())
                .map(profiled)
                .collect::<Option<_>>()?,
            trip: Lodged::stated(&value["trip"])?,
            held: match held.is_null() {
                true => None,
                false => Some(Unit::stated(held)?),
            },
            observed: Observed {
                read: whole(&value["read"])?,
                touched: whole(&value["touched"])?,
                neither: whole(&value["neither"])?,
                failed,
                unread: match unread.is_null() {
                    true => None,
                    false => Some(unread.as_str()?.to_owned()),
                },
                seen: Vec::new(),
            },
        };
        // A unit is read by the bytes of the entry the reading found: one that states another trip
        // record is none of this report's.
        let found = |unit: &Unit| report.trip == Lodged::Bytes(unit.trip.clone());
        let bound = report.held.as_ref().is_none_or(found);
        let whole = report.line() == line && report.observed.neither <= report.unjudged;
        (whole && bound).then_some(report)
    }

    /// `filed` is the text of the report's file: the report's line and, behind it, the reads the reading
    /// kept. A line states their count and binds them to the start and to the writes record by the two
    /// digests the report's line states; then one line a read follows, in the plan's order
    /// ([`Seen::line`]). The report's line is the first line and keeps its own bound; the reads behind it
    /// are read by the gated module alone, under [`READING_LIMIT`].
    pub(crate) fn filed(&self) -> String {
        let kept = json!({
            "kept": self.observed.seen.len(),
            "started": self.started,
            "writes": self.writes,
        });
        let reads = self.observed.seen.iter().map(Seen::line);
        let behind: String = reads.collect();
        format!("{}{kept}\n{behind}", self.line())
    }

    /// `read` reads the text of a report's file: `None` for a text that is not, byte for byte, the text
    /// [`Report::filed`] writes for the report it states with the reads it keeps. So a first line that is no
    /// report's line, a file with no line of kept reads, a count that is not the count of the lines behind
    /// it, reads bound to another start record or another writes record than the report's line states, and
    /// a line that is no read's line are each no report.
    pub(crate) fn read(text: &str) -> Option<Self> {
        let mut lines = text.split_inclusive('\n');
        let mut report = Self::parse(lines.next()?)?;
        let kept: Value = serde_json::from_str(lines.next()?.strip_suffix('\n')?).ok()?;
        let count = usize::try_from(kept["kept"].as_u64()?).ok()?;
        // A count past the lines the text can hold is none of this text's, whatever it would reserve.
        let seen: Option<Vec<Seen>> = lines
            .map(|line| Seen::parse(line.strip_suffix('\n')?))
            .collect();
        report.observed.seen = seen.filter(|seen| seen.len() == count)?;
        (report.filed() == text).then_some(report)
    }

    /// Whether the reading left something unread: its record did not replay, its reads ended ahead of the last
    /// piece, or it read fewer pieces than the record has it read, of those it compares or of those it judges
    /// by nothing.
    fn unread(&self) -> bool {
        self.writer.is_none()
            || self.observed.unread.is_some()
            || self.observed.read != self.settled
            || self.settled.checked_add(self.observed.touched) != Some(self.due)
    }

    /// `cut` is this report cut to the bound its readers take, for a report whose own line of `len` bytes
    /// passes it: the four lists, which grow with the record, are left out, and `unread` states the cut,
    /// ahead of the reason the reads ended where they gave one. The counts, the record and the failed piece
    /// stay, so the check tells a piece that read with other bytes from a reading that could not be made.
    fn cut(&self, len: usize) -> Self {
        let limit = state::TEXT_LIMIT;
        let ended = (self.observed.unread.as_deref()).map_or_else(String::new, |why| {
            let why: String = why.chars().take(REASON_CHARS).collect();
            format!("; the reads ended: {why}")
        });
        let unread = format!(
            "{CUT}: the report's line of {len} bytes passes the {limit} its readers take{ended}"
        );
        Self {
            whole: Vec::new(),
            by_piece: Vec::new(),
            same: Vec::new(),
            profiles: Vec::new(),
            observed: Observed {
                unread: Some(unread),
                ..self.observed.clone()
            },
            ..self.clone()
        }
    }

    /// Whether the report's line states of the record what `replay`, the check's own replay of it, gives:
    /// the count of the pieces the record has the reading read, the count of the pieces under two
    /// unresolved writes, the writes compared whole, those of them over one image and
    /// those compared by piece, and each
    /// attach's profile. A report cut to its readers' bound ([`Report::cut`]) states no list and says so in
    /// its `unread`; its counts are held all the same. A report that states another of these
    /// is no report of a reading of that record.
    pub(crate) fn states(&self, replay: &Replay) -> bool {
        let (whole, by_piece) = compared(replay.judged());
        let lists = self.whole == whole
            && self.by_piece == by_piece
            && self.same == alike(replay.judged())
            && self.profiles == replay.profiles;
        let listless = self.whole.is_empty()
            && self.by_piece.is_empty()
            && self.same.is_empty()
            && self.profiles.is_empty();
        let cut = (self.observed.unread.as_deref()).is_some_and(|why| why.starts_with(CUT));
        self.overlapped == replay.overlapped
            && self.due == replay.plan.len() as u64
            && (lists || (listless && cut))
    }

    /// `judged` is the first fact of this report that fails the start `checked` over `replay`, the check's
    /// own replay of the writes record the report states, or `None` where the reading stands whole. The
    /// verdict is the comparison of the replay's plan with the reads the report keeps
    /// ([`compared_with`]), the one the reading ran on those reads, and the report's line is held to it:
    /// the line's word is taken for no piece. The facts, in their order: [`UNREAD`] for a report of another
    /// run, cycle or start; [`UNSTORED`] where the kept reads show a piece that read short or as no image
    /// the record admits, whatever the line states; [`UNREAD`] where the line's counts of the pieces read,
    /// of those read with no image and of those read as neither image, or its failed piece, are not the
    /// comparison's, where the kept reads end as no read of a piece, are not of the plan's pieces in their
    /// order, do not hold the digests a read of their piece leaves or go past its last, where the
    /// line does not state the record as the replay gives it ([`Report::states`]), and for a reading that
    /// left something unread ([`Report::fact`]): kept reads that are fewer than the plan's pieces among
    /// them, since the line's counts are then short of the record's. The comparison shows nothing of a
    /// completed write that the read at a landed hold found lost, which the trip record keeps and the
    /// medium no longer shows: [`Report::verdict`] states that piece ahead of these facts, and a line
    /// that states it as failed is, by this function alone, a line the comparison does not hold.
    pub(crate) fn judged(&self, checked: &Start, replay: &Replay) -> Option<&'static str> {
        let shown = compared_with(&replay.plan, &self.observed.seen);
        self.judged_by(checked, replay, &shown)
    }

    /// [`Report::judged`] by `shown`, the comparison of the replay's plan with the reads the report
    /// keeps, which the caller ran.
    fn judged_by(
        &self,
        checked: &Start,
        replay: &Replay,
        shown: &Observed,
    ) -> Option<&'static str> {
        if self.by != *checked {
            return Some(UNREAD);
        }
        if shown.failed.is_some() {
            return Some(UNSTORED);
        }
        let stated = &self.observed;
        let counts = (stated.read, stated.touched, stated.neither);
        let held = counts == (shown.read, shown.touched, shown.neither)
            && stated.failed.is_none()
            && shown.unread.is_none()
            && replay.unjudged.checked_add(shown.neither) == Some(self.unjudged)
            && self.states(replay);
        let declared = held.then_some((replay.header.ordinal, replay.compared as u64));
        self.fact(checked, declared)
    }

    /// `fact` is the first fact of this report that fails the start `checked`, or `None` where every piece the
    /// reading reads was read back as an image the record admits, or whole as neither image under a write the
    /// profile does not qualify. `declared` is the start and the count of pieces that the
    /// writes record states when the check replays it, or `None` where it does not replay. The facts, in their
    /// order: [`UNREAD`] for a report of another run, cycle or start and for one that states another start or
    /// count than `declared`; [`UNSTORED`] for a piece that read short or as no admitted image; [`UNREAD`] for
    /// a reading that left something unread.
    pub(crate) fn fact(
        &self,
        checked: &Start,
        declared: Option<(u64, u64)>,
    ) -> Option<&'static str> {
        let stated = self.writer.map(|writer| (writer, self.settled));
        if self.by != *checked || stated.is_none() || stated != declared {
            return Some(UNREAD);
        }
        if self.observed.failed.is_some() {
            return Some(UNSTORED);
        }
        self.unread().then_some(UNREAD)
    }

    /// `verdict` is the first fact that fails this report for the gated check of the start `checked`,
    /// over `replay`, the check's own replay of the writes record the report states, and the trip record
    /// of `dir`, or `None` where the reading stands whole, the held unit read as its hold requires,
    /// no completed write under a landed hold stayed unjudged and no write of the record ended `unsent`.
    /// It is the one composition of the check's codes for a report whose record replays: the check
    /// prints what it gives. It reads the trip record once and runs the comparison of the plan with the
    /// kept reads once.
    ///
    /// A report of another run, cycle or start reads [`UNREAD`]. Then the read at a landed hold is held
    /// to the record: [`UNSTORED`] where the trip record the check takes states, for a piece under which
    /// the record states one completed write ahead of the held write, another digest of the read at the
    /// hold than that write's, at that write's own length: the piece's old image for a write of the
    /// piece's length, and for a shorter one the digest of the piece's first bytes at that length
    /// ([`Replay::lost`]), whatever the report's line states and whatever the unit reads as,
    /// whole as the held write's among it. The check derives that from the trip record and its own
    /// replay, and takes the report's failed piece for it on no word.
    ///
    /// The reading's facts come next ([`Report::judged`]), and where they pass, the held unit's fact
    /// stands ([`Report::unit`]). One failure of the completed writes is the held unit's: where the
    /// reading's fact is [`UNSTORED`] and the unit's is [`UNHELD`], the verdict is [`UNHELD`] where the
    /// comparison fails by the unit alone ([`Report::fails_by`]). A unit over a settled piece that reads
    /// as neither image is such a failure. A completed write that was lost under the unit ahead of the
    /// hold, a failed piece that the unit covers in part, and a failure that a piece outside the unit
    /// has a part in each keep [`UNSTORED`].
    ///
    /// Where each of those facts passes, the verdict is [`UNCOMPARED`] for a record whose landed hold has
    /// a piece over one completed write longer than that piece, under no unresolved write
    /// ([`Beneath::OtherLength`]). The record's digest of that write and the trip record's old image of
    /// the piece are of two lengths, so nothing shows whether the write's bytes stood at the hold, and
    /// the held write then landed over them: the check did not judge that write, and passes no such
    /// cycle. A kept hold and a record that states no hold have no such piece.
    ///
    /// Last, where each fact above passes, the verdict is [`UNSENT`] for a record that states a write
    /// whose completion's status is `unsent` ([`Replay::unsent`]), anywhere in it and whatever a later
    /// write settled over that write's range. The record does not state which parts of that write went
    /// out or what came of them, so no reading shows that the medium is one that a history of the
    /// record gives: the check did not judge that write, and passes no such cycle. A fact above that
    /// fails keeps its own code.
    pub(crate) fn verdict(
        &self,
        checked: &Start,
        dir: &Path,
        replay: &Replay,
    ) -> Option<&'static str> {
        if self.by != *checked {
            return Some(UNREAD);
        }
        let trip = tripped(dir, replay);
        let taken = trip.as_ref().ok().and_then(Option::as_ref);
        if taken.is_some_and(|trip| replay.lost(trip).is_some()) {
            return Some(UNSTORED);
        }
        let shown = compared_with(&replay.plan, &self.observed.seen);
        let read = self.judged_by(checked, replay, &shown);
        if !matches!(read, None | Some(UNSTORED)) {
            return read;
        }
        let unit = self.unit(&trip);
        let fact = match (read, unit, trip) {
            (None, unit, _) => unit,
            (Some(_), Some(UNHELD), Ok(Some(trip))) if self.fails_by(&trip, replay, &shown) => unit,
            (read, ..) => read,
        };
        let uncompared = replay.stood.contains(&Beneath::OtherLength);
        fact.or(uncompared.then_some(UNCOMPARED))
            .or(replay.unsent.then_some(UNSENT))
    }

    /// Whether the comparison of the completed writes, which `shown` is over the reads the report
    /// keeps, fails by the held unit of `trip` alone: the same comparison fails no piece, and ends where
    /// `shown` ended, once each piece of the unit is taken as its hold requires in the place of what the
    /// read of it gave. The trip record holds the required image of each piece of the unit by one digest,
    /// at the piece's length. Under a landed hold a piece of the plan is so taken where no image the
    /// record admits for it is longer than that: the held write's image lies over each of them, and what
    /// a shorter completed write left under it was held to the read at the hold ([`Replay::lost`]).
    /// Under a kept hold it is so taken only where every image the record admits for it has that
    /// length: the required image is what the piece held at the hold, and the trip record states no
    /// digest of it at a shorter length. Any other piece keeps its own read. A settled piece that the unit
    /// covers in part, whose bytes behind the unit the trip record says nothing of, is such a piece, and
    /// a failure of it stands. So does a failure where the image the hold requires is itself none the
    /// record admits, as where a completed write was lost under the unit ahead of the hold, and a
    /// failure of a qualified write's unit that a piece outside the held unit has a part in: the
    /// comparison keeps its state across the whole plan.
    fn fails_by(&self, trip: &Trip, replay: &Replay, shown: &Observed) -> bool {
        let required = if trip.kept { &trip.old } else { &trip.new };
        let pieces = unit(trip);
        let as_required = |piece: &Judged, seen: &Seen| {
            let at = pieces.binary_search_by_key(&piece.start, |held| held.start);
            let (at, len) = at.ok().map(|at| (at, pieces[at].named))?;
            let mut images = piece.settled.iter().chain(&piece.later).peekable();
            let fits = |image: &Settled| image.len == len || !trip.kept && image.len < len;
            let imaged = images.peek().is_some() && images.all(fits);
            imaged.then(|| Seen {
                start: piece.start,
                given: seen.given.max(len),
                images: vec![(len, required[at].clone())],
            })
        };
        let taken = compared_as(&replay.plan, &self.observed.seen, as_required);
        let ended =
            |observed: &Observed| (observed.read, observed.touched, observed.unread.clone());
        taken.failed.is_none() && ended(&taken) == ended(shown)
    }

    /// `unit` is the fact of the held unit that fails this report, beside `trip`, the trip record as the
    /// check takes it beside its replay of the writes record ([`tripped`]), or `None` where the unit read
    /// as its hold requires. [`Report::verdict`] asks it of a report that [`Report::judged`] passes, and
    /// of one whose completed writes fail. [`UNHELD`] where no trip record stands, the writes
    /// record states no hold and the report states no unit: the cycle held none. [`UNREAD`] where the
    /// trip record is none the check takes, a hold's line beside no trip record among it,
    /// where the report states a unit and no trip record stands or the reverse, and where
    /// the report's unit is not of that trip record, by its line's digest and its hold, or states other
    /// classes than its kept reads give against the record's digests ([`Unit::read`]): the line's word is
    /// taken for no class. [`UNREAD`] as well where the report keeps, for a piece that the plan and the
    /// unit both name, another read for the unit than for the plan ([`Report::shares`]), and for a unit
    /// that the road read in part ([`Unit::entire`]). Then [`UNHELD`]
    /// for a kept unit that did not read whole as it stood, for a
    /// landed one that did not read whole as its write's, a torn unit being neither, and for a unit whose
    /// two images are one in every piece, which can show neither a kept write nor a landed one.
    fn unit(&self, trip: &Result<Option<Trip>, String>) -> Option<&'static str> {
        let (trip, unit) = match (trip, &self.held) {
            (Ok(None), None) => return Some(UNHELD),
            (Ok(Some(trip)), Some(unit)) => (trip, unit),
            _ => return Some(UNREAD),
        };
        let stated = Unit::read(trip, unit.seen.clone()).as_ref() == Some(unit);
        let stated = stated && self.shares(unit);
        let [old, new, _] = CLASSES;
        let read = unit.whole == if trip.kept { old } else { new };
        match stated && unit.entire() {
            true => (!read || trip.old == trip.new).then_some(UNHELD),
            false => Some(UNREAD),
        }
    }

    /// Whether the reads this report keeps of the plan's pieces and those it keeps of `unit` are one read
    /// wherever both keep a read of one piece ([`Seen::agrees`]). A reading asks its road for such a
    /// piece once ([`Asked`]), so two reads of it that differ are none of a reading's: each list would
    /// pass by a read of its own. The unit's reads are in the device's order, as [`Unit::read`] holds
    /// them.
    fn shares(&self, unit: &Unit) -> bool {
        let of = |start: u64| {
            let read = unit.seen.binary_search_by_key(&start, |seen| seen.start);
            Some(&unit.seen[read.ok()?])
        };
        let one = |seen: &Seen| of(seen.start).is_none_or(|held| seen.agrees(held));
        self.observed.seen.iter().all(one)
    }
}

/// `standing` returns the report in `dir` with the reads it keeps, or `None` where no entry stands at its
/// name. It reads the report's file through the cell's bounded reader under [`READING_LIMIT`], the reading's
/// own bound, and holds the report's line, the file's first, to the bound of a record's text
/// ([`state::TEXT_LIMIT`]), which every reader of that line keeps.
///
/// # Errors
///
/// The reason, for an entry that does not read inside the bound, whose first line passes the bound of a
/// record's text, or that is no report's file ([`Report::read`]): a report's line with no reads kept behind
/// it among them.
pub(crate) fn standing(dir: &Path) -> Result<Option<Report>, String> {
    standing_within(dir, READING_LIMIT)
}

/// `standing_within` is [`standing`] under a bound of `limit` bytes for the report's file. The reader takes
/// one byte more than the bound and no further, so an entry past the bound is told from one inside it and
/// is no report, whatever its head reads as.
///
/// # Errors
///
/// As [`standing`].
pub(crate) fn standing_within(dir: &Path, limit: usize) -> Result<Option<Report>, String> {
    let read = state::read_bounded(dir, READING, limit)
        .map_err(|error| format!("{READING} does not read: {:?}", error.kind()))?;
    let Some(bytes) = read else {
        return Ok(None);
    };
    let text = (bytes.len() <= limit).then(|| String::from_utf8(bytes).ok());
    let lined = |text: &String| text.find('\n').is_some_and(|end| end < state::TEXT_LIMIT);
    (text.flatten().filter(lined))
        .and_then(|text| Report::read(&text))
        .map(Some)
        .ok_or_else(|| format!("{READING} is no report of a reading"))
}

/// The most starts that may stand between a record's start and the start that reads it.
const STARTS_BEHIND: u64 = 64;
/// The words a report that was cut to its readers' bound opens its `unread` with.
const CUT: &str = "the report's lists of compared writes and of profiles are cut";
/// Why a reading is unmade where the road did not read each piece of the unit a hold left. The report
/// keeps the pieces it did read.
const UNSEEN: &str = "the pieces of the held unit were not all read";
/// The most characters of the reads' own reason that a cut report keeps behind those words.
const REASON_CHARS: usize = 256;

/// `compared` lists the unresolved writes that the pieces of `judged` are compared with, by the rule that
/// judges each, in the writes' order: first those compared whole, as one unit that the profile of the attach
/// qualifies, then those compared at each piece alone. A write of the second list is no trial of a unit.
pub(crate) fn compared(judged: &[Judged]) -> (Vec<u64>, Vec<u64>) {
    let (mut whole, mut by_piece) = (BTreeSet::new(), BTreeSet::new());
    for piece in judged {
        let rule = match piece.whole {
            true => &mut whole,
            false => &mut by_piece,
        };
        rule.extend(piece.later.iter().map(|later| later.write));
    }
    (whole.into_iter().collect(), by_piece.into_iter().collect())
}

/// `alike` lists, of the unresolved writes that the pieces of `judged` are compared whole with, those whose
/// image is the one their pieces stood as: under each piece of the write among `judged`, the pieces a
/// reading reads for it, a completed write's piece of the same length and digest stands. The capture of a
/// checkpoint writes a unit again with the bytes it holds
/// where a read-back gave others, so a record can end in such a write. The two images the comparison holds
/// the device to are then one: it checks that the unit's bytes stand, and tells a write that landed from
/// one that did not by nothing, so it is no trial of the write unit.
///
/// The list is computed from the record, over those pieces alone, and is no full list of the writes that
/// are no trial. A write with a piece that no completed write stands under is not listed, whatever its
/// other pieces state: where those state the bytes that stood, the reading passes any bytes at the piece
/// with none under it, and tells that write's old image from its new one by nothing either.
pub(crate) fn alike(judged: &[Judged]) -> Vec<u64> {
    let mut units: BTreeMap<u64, bool> = BTreeMap::new();
    for piece in judged.iter().filter(|piece| piece.whole) {
        for later in &piece.later {
            let stood = (piece.settled.as_ref()).map(|stood| (stood.len, &stood.sha256));
            *units.entry(later.write).or_insert(true) &= stood == Some((later.len, &later.sha256));
        }
    }
    let alike = units
        .into_iter()
        .filter_map(|(write, one)| one.then_some(write));
    alike.collect()
}

/// A writes record as a reading or a check replays it.
pub(crate) struct Replay {
    pub(crate) header: Header,
    /// Every piece a reading reads, in the order it reads them: first the pieces it reads back and
    /// compares with an image, in the device's order, then the pieces it reads and judges by nothing, in
    /// the device's order. The record names each piece of the second part under
    /// a write the device took or may have taken, and holds no image of it ([`Judged::due`]); their count is
    /// `unjudged` with `overlapped`. A piece that reads with other bytes than the record admits is so
    /// found ahead of any piece that has no image and cannot be read.
    pub(crate) plan: Vec<Judged>,
    /// The count of the pieces at the head of `plan` that a reading compares with an image.
    pub(crate) compared: usize,
    /// The count of the pieces under a write of the record that no reading judges, less those `overlapped`
    /// counts.
    pub(crate) unjudged: u64,
    /// The count of the pieces under two or more unresolved writes that no reading judges: they are no
    /// trial, and are counted apart from the unjudged ones. A piece under such writes that the record
    /// holds an image or a set of images of is compared, and is none of them.
    pub(crate) overlapped: u64,
    /// Whether a write of the record ended `unsent`: its completion's line states that the driver
    /// withheld a part of it. The line states neither how many parts went out nor what came of each, so
    /// the pieces ahead of that write's last stand in the plan under no image ([`settled`]), and a
    /// reading of them shows nothing of what the device holds there against what the record admits.
    /// [`Report::verdict`] passes no report of such a record, whatever the reading read.
    pub(crate) unsent: bool,
    /// The summary of the persistence profile of each attach, in the record's order, as the attach's line
    /// states it and as the replay derived it again from that line's facts; null for an attach with none. A
    /// reading repeats them.
    pub(crate) profiles: Vec<Value>,
    /// The hold the record's last line states, or `None` for a record that states none: a tenure that held
    /// nothing, or whose record was cut ahead of its hold's line.
    pub(crate) parked: Option<Parked>,
    /// For a landed hold, the digests of the write whose completion it withheld: the last write the record
    /// states over a byte of the hold's range, which is of that range and has no terminal. `None` for a
    /// kept hold, whose write has no line,
    /// and for a record that states no hold.
    pub(crate) landed: Option<Vec<String>>,
    /// For a landed hold, what the writes ahead of the held write left at each piece of its range, in the
    /// device's order, as the record states it ([`stood_under`]): one completed write's piece no longer
    /// than the held piece, one completed write longer than it, or no one image. Empty for a kept hold and
    /// for a record that states no hold.
    /// An image has at most the held piece's length, and [`Replay::lost`] compares it over its own length.
    pub(crate) stood: Vec<Beneath>,
    /// `published` counts the publications ahead of the held write ([`publications`]). It is `Some` only
    /// for a hold whose `armed` line states `behind`.
    pub(crate) published: Option<u64>,
    pub(crate) pointed: bool,
    /// The furthest byte a line of the record states, as the byte behind it, with the number of the first
    /// line that states it: a write's line, a read's line, a hold's line and the line of an arming that
    /// ended with no hold each state a range. `None` for a record with no such line. The wrapper
    /// stood under the cap of the exercise's bytes, which refuses a command past them ahead of its line, so
    /// a line that states a byte past them is none of the wrapper's.
    pub(crate) reach: Option<(u64, usize)>,
    /// The SHA-256 of the record's bytes as they were read.
    pub(crate) sha256: String,
}

impl Replay {
    /// The pieces a reading reads back and compares with an image, in the device's order: the head of the
    /// plan.
    pub(crate) fn judged(&self) -> &[Judged] {
        &self.plan[..self.compared]
    }

    /// The pieces a reading reads and judges by nothing, in the device's order: the rest of the plan.
    pub(crate) fn touched(&self) -> &[Judged] {
        &self.plan[self.compared..]
    }

    /// The place in the plan of the piece at `start`, or `None` where the plan names none there. Each of
    /// the plan's two parts is in the device's order and names a start once.
    fn place(&self, start: u64) -> Option<usize> {
        let at = |part: &[Judged]| part.binary_search_by_key(&start, |piece| piece.start).ok();
        let behind = || Some(at(self.touched())? + self.compared);
        at(self.judged()).or_else(behind)
    }

    /// `lost` is the first piece of the unit of `trip`, the trip record of the landed hold the record
    /// states ([`held_to`]), that the read at the hold found to hold other bytes than the one completed
    /// write the record states there ahead of the held write ([`Replay::stood`]): that write's bytes
    /// were lost ahead of the hold. The held write then landed over the piece, so a later read of the
    /// medium gives the held write's bytes and shows nothing of the loss; the trip record's old image
    /// is what keeps it. The piece is stated as one that read whole with other bytes. `None` for a kept
    /// hold, whose unit the medium still holds as it stood and the plan's comparison judges, and where
    /// each piece the record states one image of read as that image at the hold. A piece over a completed
    /// write longer than the piece ([`Beneath::OtherLength`]) is compared with nothing, so `None`
    /// says nothing of that write's bytes at the hold: [`Report::verdict`] passes no report of such a
    /// record.
    ///
    /// `lost` compares an image of the held piece's length with `trip.old` at the piece's place, and a
    /// shorter image with the entry of `trip.prefixes` at the piece's offset and the image's length.
    /// `lost` compares a shorter image only when `trip.prefixes` contains the matching entry. The failed
    /// piece carries the completed write's number, start and length.
    fn lost(&self, trip: &Trip) -> Option<Failed> {
        let differs = |(stood, old): (&Beneath, &String)| match stood {
            Beneath::Image(stood) if stood.sha256 != *old => Some(Failed {
                write: stood.write,
                start: stood.start,
                len: stood.len,
                given: stood.len,
            }),
            _ => None,
        };
        let pieces = self.stood.iter().zip(&trip.old).enumerate();
        // `lost` compares each image's digest with the digest of the same byte range read at the hold.
        let mut read = pieces.filter_map(|(at, (stood, old))| {
            let Beneath::Image(image) = stood else {
                return Some((stood, old));
            };
            let offset = at * PIECE;
            let held = (trip.len as usize - offset).min(PIECE);
            if image.len as usize == held {
                return Some((stood, old));
            }
            let place = (offset as u64, image.len);
            let mut prefixes = trip.prefixes.iter();
            let prefix = prefixes.find(|prefix| (prefix.offset, prefix.len) == place)?;
            Some((stood, &prefix.sha256))
        });
        read.find_map(differs)
    }
}

/// The pieces a reading asks its road for: the record's plan, with the unit a hold left. A piece of the
/// unit that the plan names too is asked once, at its place in the plan, and its one read is kept for
/// both: a second read of it could give other bytes, and the plan's comparison and the unit's class would
/// each pass by a read of its own. The unit's other pieces stand behind the plan's, in the device's order.
struct Asked {
    /// The count of the plan's pieces, which stand first among the asked ones.
    planned: usize,
    /// The pieces of the unit, in the device's order, each with its place among the asked pieces.
    unit: Vec<(usize, Judged)>,
}

impl Asked {
    /// `of` makes the plan of `replay` the pieces a reading of it and of `unit` asks for: a piece of the
    /// plan that a piece of the unit lies at states that piece's length ([`Judged::held`]), and the
    /// pieces of the unit that the plan does not name stand at its end.
    fn of(replay: &mut Replay, unit: Vec<Judged>) -> Self {
        let planned = replay.plan.len();
        let places: Vec<Option<usize>> = (unit.iter())
            .map(|piece| replay.place(piece.start))
            .collect();
        let placed = |(piece, place): (Judged, Option<usize>)| {
            let at = place.unwrap_or(replay.plan.len());
            match place {
                Some(shared) => replay.plan[shared].held = Some(piece.named),
                None => replay.plan.push(piece.clone()),
            }
            (at, piece)
        };
        let unit = unit.into_iter().zip(places).map(placed).collect();
        Self { planned, unit }
    }

    /// `parted` takes the plan of `replay` back to the record's and parts `seen`, the reads a road gave
    /// of the asked pieces from the first on: the reads of the plan's pieces, in the plan's order, and
    /// the reads of the unit's pieces, in the device's order, each with the digests of its own piece
    /// alone ([`Seen::narrow`]).
    fn parted(self, replay: &mut Replay, mut seen: Vec<Seen>) -> (Vec<Seen>, Vec<Seen>) {
        replay.plan.truncate(self.planned);
        let read = |(at, piece): &(usize, Judged)| {
            let mut read = seen.get(*at)?.clone();
            read.narrow(piece);
            Some(read)
        };
        let unit: Vec<Seen> = self.unit.iter().filter_map(read).collect();
        seen.truncate(self.planned);
        for (at, _) in self.unit.iter().filter(|(at, _)| *at < self.planned) {
            let shared = &mut replay.plan[*at];
            shared.held = None;
            if let Some(read) = seen.get_mut(*at) {
                read.narrow(shared);
            }
        }
        (seen, unit)
    }
}

/// `record` replays the writes record of `dir` for the start `by`, which reads or checks it, and holds each
/// line of it that states a range, a write's, a read's, a hold's and that of an arming that ended with no
/// hold, to `cap`, the bytes of the device that the exercise's commands may
/// touch. A reading passes the cap its road stands under; the check, which holds a report to the record a
/// reading replayed under that cap, passes `u64::MAX`.
///
/// # Errors
///
/// The reason, where no record stands, where it does not read inside [`RECORD_LIMIT`] bytes or does not
/// replay, where such a line of it states a byte past `cap`, where it is of another run or
/// cycle than `by`, where the start record that stands at its writer's ordinal is not the one its header
/// states ([`Header::created`]), and where the device may hold a later tenure's
/// writes: the record states no earlier start than `by` or one more than [`STARTS_BEHIND`] starts back, or a
/// start between the two entered its tenure or left a tenure record that is not the run's and cycle's. It
/// refuses as well a record whose writer is not the cycle's first tenure, by the cell's owner records
/// ([`Header::first`]): a start ahead of the writer entered a tenure, whose writes the device may hold and
/// the record does not state. A start entered a tenure where its tenure record stands, and where another
/// record that only its owner writes stands with no tenure record ([`super::hold::ran`]).
pub(crate) fn record(dir: &Path, by: &Start, cap: u64) -> Result<Replay, String> {
    let bytes = state::read_bounded(dir, WRITES, RECORD_LIMIT)
        .map_err(|error| format!("{WRITES} does not read: {:?}", error.kind()))?
        .ok_or_else(|| format!("no {WRITES} stands"))?;
    if bytes.len() > RECORD_LIMIT {
        return Err(format!("{WRITES} passes {RECORD_LIMIT} bytes"));
    }
    let replay = replay(&bytes)?;
    // A line past the exercise's bytes is none the wrapper stated. Taken, a write there with no terminal
    // would excuse a lost completed write under it inside the bytes, and one that completed would have the
    // reading read past them.
    if let Some((end, line)) = replay.reach.filter(|(end, _)| *end > cap) {
        return Err(format!(
            "line {line} of {WRITES} states the byte {end}, past the {cap} bytes of the exercise"
        ));
    }
    let header = &replay.header;
    if (header.run.as_str(), header.cycle) != (by.run.as_str(), by.cycle) {
        let (run, cycle) = (&header.run, header.cycle);
        return Err(format!("{WRITES} is of run {run} and cycle {cycle}"));
    }
    let writer = header.ordinal;
    if writer >= by.ordinal || by.ordinal - writer > STARTS_BEHIND {
        let reader = by.ordinal;
        return Err(format!(
            "{WRITES} states the start {writer}, which the start {reader} does not follow closely"
        ));
    }
    header.created(dir)?;
    let base = Base {
        run: by.run.clone(),
        cycle: by.cycle,
        ..super::authority::based(dir.to_path_buf())
    };
    for between in writer + 1..by.ordinal {
        if super::hold::ran(dir, between, &base)? {
            return Err(format!(
                "the start {between} entered a tenure behind the record: the device may hold its writes"
            ));
        }
    }
    header.first(dir, &base)?;
    Ok(replay)
}

/// `launched` is the SHA-256 of the start record of the start `ordinal` in `dir`. That record states the
/// start's boot and its clock readings, so its digest is one start's own, whatever ordinal another start of
/// the directory drew: a report states it for the start that read, and the check holds it to the record that
/// stands. `None` where the record does not read.
pub(crate) fn launched(dir: &Path, ordinal: u64) -> Option<String> {
    let record = state::read(dir, &record_name("start", ordinal)).ok()??;
    Some(sha256_of(record.as_bytes()))
}

/// A reading whose report does not stand as published: why its publish did not happen or failed, and what
/// the removal of the report's name behind it gave. The name is away, by a removal the directory's sync
/// confirmed, where `removed` is `Ok`; every error of the removal, a `NotFound` of the directory's open or
/// sync among them, is a removal that failed. Ahead of the removal the reading makes the entry that stands at
/// the name no report, by the cut the gated module's publishers share ([`super::hold::cut`]), so that an
/// entry the removal leaves, or one that comes back where the
/// removal's own sync did not return, is none; `voided` holds what that cut gave. The entry it cuts is
/// this reading's report, renamed with its directory's sync not returned, or an earlier reading's.
#[derive(Debug)]
pub(crate) struct Unpublished {
    pub(crate) publish: io::Error,
    pub(crate) removed: io::Result<()>,
    pub(crate) voided: io::Result<()>,
}

impl Unpublished {
    /// Whether an entry may stand at the report's name that the reading could neither make no report nor
    /// remove. The check would judge such an entry by its own facts, with no proof that a report was
    /// published, so the start that made the reading goes no further: its bind step refuses on the kernel's
    /// road, and the owner's process ends on the attached one.
    pub(crate) fn stands(&self) -> bool {
        self.voided.is_err() && self.removed.is_err()
    }
}

/// What a reading found at the trip record's name in the one look it makes ahead of its reads. A report
/// states it, whatever the reading then read, so the second road is held to the entry the first one
/// found: an entry put at the name between the two roads is none the second may judge by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Lodged {
    /// No entry stood: the cycle's first tenure held no unit.
    Absent,
    /// An entry stood and read: the SHA-256 of its bytes, whether or not they state a trip record.
    Bytes(String),
    /// An entry stood that did not read.
    Unread,
}

impl Lodged {
    /// What `found`, one look at the trip record's name ([`Trip::found`]), gave.
    pub(crate) fn of(found: &Result<Option<(String, Option<Trip>)>, String>) -> Self {
        match found {
            Ok(None) => Self::Absent,
            Ok(Some((sha256, _))) => Self::Bytes(sha256.clone()),
            Err(_) => Self::Unread,
        }
    }

    /// A report's member: null for no entry, the digest of an entry's bytes, and `false` for an entry
    /// that did not read.
    fn value(&self) -> Value {
        match self {
            Self::Absent => Value::Null,
            Self::Bytes(sha256) => json!(sha256),
            Self::Unread => json!(false),
        }
    }

    /// `stated` is what `value` states in the form of [`Lodged::value`].
    fn stated(value: &Value) -> Option<Self> {
        match value {
            Value::Null => Some(Self::Absent),
            Value::Bool(false) => Some(Self::Unread),
            value => digest(value).map(Self::Bytes),
        }
    }
}

/// What one road's reading is made under: the start that reads and its road, with the bytes of the device
/// that the exercise's commands may touch on that road, which the record's lines are held to.
pub(crate) struct Under<'u> {
    pub(crate) by: &'u Start,
    pub(crate) road: Road,
    /// The cap the road stands under: the count the start's words admit on the kernel's road, and the
    /// capacity of the capped driver the owner attached on the other.
    pub(crate) cap: u64,
    /// The record the start's earlier reading stated, by its writer and the digest of its bytes, where this
    /// is the second road: the reading replays that record alone, and a
    /// record that stands in its place counts as one that did not replay. `None` on the kernel's road; the
    /// owner's adapter makes a reading through its driver only behind a report that states a record
    /// ([`owed`]).
    pub(crate) stated: Option<&'u (u64, String)>,
    /// What the start's earlier reading found at the trip record's name, where this is the second road:
    /// the reading takes that entry alone, and where another stands, or one stands where none did, the
    /// reading is unmade. `None` on the kernel's road.
    pub(crate) trip: Option<&'u Lodged>,
    /// The SHA-256 of the start record that was admitted for `by` ahead of the reads ([`launched`]), or
    /// `None` where it did not read. The report states this digest: the reading makes no second read of the
    /// start record at its publish, so a record put at the ordinal behind the admission is not the one the
    /// report names.
    pub(crate) launch: Option<String>,
}

/// `taken` makes one reading for the start and by the road of `under`: it replays the writes record of `dir`,
/// with each line that states a range held to the road's cap ([`record`]), has `read` read the
/// pieces the record has it read and, with them, the pieces of the unit a hold left ([`tripped`]), each
/// piece once ([`Asked`]), and
/// replaces the report in one synced act, the cell's publish, which syncs
/// the report's file ahead of its rename and the directory behind it. A record with no such piece asks `read`
/// for nothing, and one that does not replay leaves a report that states why. The report's counts and its
/// failed piece are the comparison of the record's plan with the reads the road kept ([`compared_with`]);
/// where that comparison fails no piece, the failed piece is the completed write that the read at a landed
/// hold found lost, by the trip record and the record alone ([`Replay::lost`]);
/// the road's own word is taken for the reason its reads ended, and for nothing else. The file holds the
/// report's line and those reads behind it ([`Report::filed`]).
///
/// # Errors
///
/// [`Unpublished`], with the publish's error, and for a report with no failed piece whose line passes the
/// bytes its readers take
/// ([`state::TEXT_LIMIT`]), which is not published: a report that no reader can read back is none. A report
/// past that bound that holds a failed piece is published cut to it ([`Report::cut`]), and returned as it
/// was published. Behind
/// either the reading cuts the entry at the report's name to no byte and removes the name, so neither the new
/// report, whose entry may be unsynced, nor the report of an earlier reading stands, and the check reads no
/// report. The error holds what the cut and the removal gave; where both failed an entry may stand that no
/// publish proved ([`Unpublished::stands`]), and the caller ends the start.
pub(crate) fn taken(
    dir: &Path,
    under: &Under<'_>,
    read: impl FnOnce(&[Judged]) -> Observed,
) -> Result<Report, Unpublished> {
    let (by, road) = (under.by, under.road);
    // The entry at the trip record's name is read once, ahead of the record's replay and of every read of
    // the device: the report states what stood there, and the unit is read by that entry's own bytes.
    let found = Trip::found(dir);
    let stood = Lodged::of(&found);
    let replayed = record(dir, by, under.cap).and_then(|replay| {
        let own = (replay.header.ordinal, replay.sha256.clone());
        let first = "the start's reading through the kernel's node";
        if under.stated.is_some_and(|stated| *stated != own) {
            return Err(format!("{WRITES} is not the record {first} replayed"));
        }
        if under.trip.is_some_and(|trip| *trip != stood) {
            return Err(format!("{TRIP} is not the entry {first} found"));
        }
        Ok(replay)
    });
    let (stated, counts, ((whole, by_piece), same), profiles, held, observed) = match replayed {
        Ok(mut replay) => {
            // The unit a hold left is read by the same road and the same function as the record's
            // pieces, and each piece once: for the reads the plan holds the unit's pieces too, and is
            // the record's again behind them ([`Asked`]). The trip record is the one the reading's one
            // look at its name gave, held to the mark of a pending publish, which is looked for behind
            // that look: a trip record beside the mark is none this reading takes.
            let trip = held_to(Trip::confirmed(dir, found), &replay);
            let pieces = trip.iter().flatten().flat_map(unit).collect();
            let asked = Asked::of(&mut replay, pieces);
            // Every piece the record names under a write the device took or may have taken is read: those
            // the reading compares, and those it judges by nothing.
            let observed = match replay.plan.is_empty() {
                true => Observed::default(),
                false => read(&replay.plan),
            };
            // The report's counts and its failed piece are the comparison of the plan with the reads the
            // road kept, the one the check runs again over the same reads; the road's own word is taken
            // only for why its reads ended where the comparison ends them for no reason of its own.
            let ended = observed.unread;
            let (kept, beyond) = asked.parted(&mut replay, observed.seen);
            let mut observed = compared_with(&replay.plan, &kept);
            observed.seen = kept;
            observed.unread = observed.unread.or(ended);
            // A trip record the reading does not take, and a unit whose pieces the road did not all
            // read, leave the reading unmade. The pieces it did read stay in the report.
            let held = match trip {
                Ok(Some(trip)) => {
                    // A completed write that the read at a landed hold found lost is a failed piece of
                    // this reading, whatever the unit reads as behind the held write's landing.
                    if observed.failed.is_none() {
                        observed.failed = replay.lost(&trip);
                    }
                    let read = Unit::read(&trip, beyond);
                    if !read.as_ref().is_some_and(Unit::entire) {
                        observed.unread.get_or_insert(UNSEEN.to_owned());
                    }
                    read
                }
                Ok(None) => None,
                Err(why) => {
                    observed.unread.get_or_insert(why);
                    None
                }
            };
            let count = replay.compared as u64;
            let ruled = (compared(replay.judged()), alike(replay.judged()));
            let unjudged = replay.unjudged + observed.neither;
            let counts = (count, replay.plan.len() as u64, unjudged, replay.overlapped);
            let stated = (replay.header.ordinal, replay.sha256);
            (Some(stated), counts, ruled, replay.profiles, held, observed)
        }
        Err(why) => (
            None,
            (0, 0, 0, 0),
            Default::default(),
            Vec::new(),
            None,
            Observed::unread(why),
        ),
    };
    let (writer, writes) = stated.unzip();
    let (settled, due, unjudged, overlapped) = counts;
    let report = Report {
        by: by.clone(),
        started: under.launch.clone(),
        road,
        writer,
        writes,
        due,
        settled,
        unjudged,
        overlapped,
        whole,
        by_piece,
        same,
        profiles,
        trip: stood,
        held,
        observed,
    };
    let line = report.line();
    // The start's owner and the check read the report's line under the bound of a record's text, which it
    // keeps: a longer line would publish and read back to neither. A report that holds
    // a failed piece is published cut to that limit, so that a piece read with other bytes is not told as a
    // reading that could not be made; one with no failed piece is not published. The reads kept behind the
    // line stand under the reading's own bound of the file.
    let over = line.len() > state::TEXT_LIMIT;
    let filed = |report: &Report| state::publish(dir, READING, report.filed().as_bytes());
    let (report, published) = match (over, report.observed.failed.is_some()) {
        (false, _) => {
            let published = filed(&report);
            (report, published)
        }
        (true, true) => {
            let cut = report.cut(line.len());
            let published = filed(&cut);
            (cut, published)
        }
        (true, false) => {
            let over = io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "the report's line of {} bytes passes the {} its readers take",
                    line.len(),
                    state::TEXT_LIMIT
                ),
            );
            (report, Err(over))
        }
    };
    if let Err(publish) = published {
        // A report passes the check only where it was synced ahead of the cache's open, so behind a publish that
        // failed none may stand: not the new one, and not an earlier one in its place. The entry at the name
        // is first cut to no byte, in place, so that it is no report whatever the removal then gives: an
        // entry the removal leaves, or one that comes back where the removal's sync did not return, would be
        // judged by the check with no proof of a published report. The removal can fail
        // as the publish did, and its outcome is the caller's to tell. The cell's removal counts an absent
        // entry as removed by itself, behind the directory's sync, so a `NotFound` it returns is that
        // directory's open or sync failing behind the unlink: a removal no sync confirmed, and no removal done.
        // Where the cut and the removal both fail, the caller ends the start.
        let voided = super::hold::cut(dir, READING);
        let removed = state::remove(dir, READING);
        return Err(Unpublished {
            publish,
            removed,
            voided,
        });
    }
    Ok(report)
}

/// `told_of` tells one line of a reading: what it read, or that its report did not publish and whether its
/// name came away.
fn told_of(taken: &Result<Report, Unpublished>) {
    match taken {
        Ok(report) => {
            let (read, settled, road) = (report.observed.read, report.settled, report.road);
            let failed = (report.observed.failed.as_ref()).map_or_else(String::new, |failed| {
                format!("; a piece failed: {failed:?}")
            });
            let unread = (report.observed.unread.as_ref())
                .map_or_else(String::new, |why| format!("; unread: {why}"));
            let road = road.word();
            let unjudged = report.unjudged;
            let neither = report.observed.neither;
            let overlapped = report.overlapped;
            let (due, touched) = (report.due, report.observed.touched);
            let (whole, by_piece) = (report.whole.len(), report.by_piece.len());
            let same = report.same.len();
            told(format_args!(
                "{READING}: {read} of {settled} pieces read and compared by the road {road}, and \
                 {touched} read that the record holds no image of and that are judged by nothing, \
                 of {due} pieces due; {unjudged} unjudged, \
                 {neither} of them read as neither image under a write the profile does not qualify; \
                 {overlapped} pieces under two unresolved writes, judged by nothing; \
                 {whole} writes compared whole by the profile, {same} of them over one image, \
                 {by_piece} by piece{failed}{unread}"
            ));
        }
        Err(Unpublished {
            publish,
            removed: Ok(()),
            ..
        }) => told(format_args!(
            "{READING} did not publish: {publish}; the reading removed the report's name, and check reads {UNREAD}"
        )),
        Err(Unpublished {
            publish,
            removed: Err(removal),
            voided: Err(cut),
        }) => told(format_args!(
            "{READING} did not publish: {publish}; the entry at its name could not be cut to no byte: \
             {:?}; and the removal of the name failed too: {:?}; an entry may stand there, this reading's, \
             whose file was synced and whose directory's sync did not return, or an earlier reading's, \
             with no proof of a published report: \
             the start goes no further. Remove {READING} from the state directory ahead of the next start",
            cut.kind(),
            removal.kind()
        )),
        Err(Unpublished {
            publish,
            removed: Err(removal),
            voided: Ok(()),
        }) => told(format_args!(
            "{READING} did not publish: {publish}; the removal of its name failed too: {:?}; the reading \
             had cut the entry at the name to no byte, so no report stands there or comes back, and check \
             reads {UNREAD}",
            removal.kind()
        )),
    }
}

/// A reader of an opened node: it reads into the unit it is given at a byte offset.
pub(crate) type Units = Box<dyn FnMut(&mut [u8], u64) -> io::Result<usize> + Send>;

/// A block node as its opener found it: the numbers and the kind of the opened file, and its reader.
pub(crate) struct Found {
    pub(crate) rdev: u64,
    pub(crate) block: bool,
    pub(crate) read: Units,
}

/// How a reading opens the kernel's node; [`direct`] on a cell.
pub(crate) type Open = Arc<dyn Fn(&Path) -> io::Result<Found> + Send + Sync>;

/// `direct` opens `path` as the cell's own read of the kernel's node opens it: for reading, with direct I/O,
/// following no link and waiting on nothing.
///
/// # Errors
///
/// The error of the open or of the opened file's metadata.
pub(crate) fn direct(path: &Path) -> io::Result<Found> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECT | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let meta = file.metadata()?;
    Ok(Found {
        rdev: meta.rdev(),
        block: meta.file_type().is_block_device(),
        read: Box::new(move |into, start| file.read_at(into, start)),
    })
}

/// The kernel's block node of one namespace, read through a unit aligned for direct I/O, inside the bytes the
/// exercise's commands may touch on the device.
pub(crate) struct Node {
    read: Units,
    bounce: Vec<u8>,
    at: usize,
    cap: u64,
}

/// `node` opens the block node `namespace` of `host` and admits it only where the opened file is a block
/// device whose numbers are the namespace's and whose serial is `serial`, as the cell's own read does. The
/// serial is the device's identity as the cell reads one: the field less its line feed and its trailing
/// blanks, and no other byte, so a field that differs from `serial` ahead of its last letter is another's.
/// `cap` is the count of the device's bytes that the exercise's commands may touch; the node gives no read
/// that ends past it.
pub(crate) fn node(
    host: &Host,
    namespace: &str,
    (serial, cap): (&str, u64),
    open: Open,
) -> Result<Node, String> {
    let opened = open(&host.dev().join(namespace))
        .map_err(|error| format!("the node {namespace} does not open: {:?}", error.kind()))?;
    let number = format!("{}:{}", libc::major(opened.rdev), libc::minor(opened.rdev));
    let sys = host.sys();
    let numbered = shown_attribute(sys, &sys.join("block").join(namespace).join("dev"));
    let own = shown_identity(sys, &node_serial(sys, opened.rdev));
    if !opened.block || numbered != Some(number) || own.as_deref() != Some(serial) {
        return Err(format!(
            "the node {namespace} is no block device of the namespace's numbers and the volume's serial"
        ));
    }
    let bounce = vec![0_u8; 2 * PIECE];
    let at = bounce.as_ptr().align_offset(PIECE);
    Ok(Node {
        read: opened.read,
        bounce,
        at,
        cap,
    })
}

impl Medium for Node {
    /// The owner's driver stands under the cell's cap, which refuses a command past the bytes the exercise's
    /// words admit; the node has no such cap of its own, and the device holds bytes past them. A record states
    /// the wrapper's writes, which stood under that cap, and a reading refuses a record with a line past it
    /// ([`record`]), so the pieces it reads lie inside the cap. The node holds each read to the cap by itself,
    /// ahead of the read: it gives no read of a piece that ends past it, and the reads end there.
    fn read(&mut self, start: u64, into: &mut [u8; PIECE]) -> Result<usize, String> {
        if start
            .checked_add(PIECE as u64)
            .is_none_or(|end| end > self.cap)
        {
            let cap = self.cap;
            return Err(format!("it lies past the {cap} bytes of the exercise"));
        }
        let aligned = (self.bounce)
            .get_mut(self.at..self.at.saturating_add(PIECE))
            .ok_or("no aligned unit")?;
        let read = (self.read)(aligned, start).map_err(|error| read_label(Err(error)))?;
        let read = read.min(PIECE);
        into[..read].copy_from_slice(&aligned[..read]);
        Ok(read)
    }
}

/// How a start waits for the answer of its reading's thread: `None` where the wait ended with no answer.
/// [`timed`] on a cell. A reading calls it once for the node's reads and, where that wait ended with no answer,
/// once more for the thread's answer behind the stop.
pub(crate) type Wait =
    Arc<dyn Fn(&mpsc::Receiver<Observed>, Duration) -> Option<Observed> + Send + Sync>;

/// `timed` waits `bound` of the clock for the answer.
pub(crate) fn timed(answer: &mpsc::Receiver<Observed>, bound: Duration) -> Option<Observed> {
    answer.recv_timeout(bound).ok()
}

/// The eighths of a reading's bound that the start waits for the node's reads. The rest, one eighth, is the
/// wait for the reading's thread to answer behind the stop, with the node let go.
const READS_EIGHTHS: u32 = 7;

/// A wait for the node's reads that ended with no answer: the reason, and the answer the reading's thread gave
/// behind the stop, or `None` where it gave none inside the rest of the bound.
struct Stopped {
    why: String,
    ended: Option<Box<Observed>>,
}

/// `within` runs `work` on a thread of its own and has `wait` wait for its answer, so a read the device holds
/// leaves the caller's thread free. The wait has two parts of `bound`. For [`READS_EIGHTHS`] eighths of it the
/// caller waits for the work's answer. Where that part ends with none, `stop` tells the work that the wait
/// has ended, and the caller waits the rest of `bound` for the answer the thread gives behind the stop: the
/// thread answers once its work has returned and dropped what it held, the node among it. A thread that has
/// not answered by then is left to end by itself.
///
/// # Errors
///
/// [`Stopped`], for a thread that gave no answer inside the first part: its work outlasted that part or
/// ended with none. A thread that did not start gives the same with its reason.
fn within(
    work: impl FnOnce() -> Observed + Send + 'static,
    bound: Duration,
    wait: &Wait,
    stop: impl FnOnce(),
) -> Result<Observed, Stopped> {
    let (answers, answer) = mpsc::sync_channel(1);
    let thread = std::thread::Builder::new().name("cell-reading".to_owned());
    if let Err(error) = thread.spawn(move || drop(answers.send(work()))) {
        let why = format!("the reading's thread: {:?}", error.kind());
        return Err(Stopped { why, ended: None });
    }
    let reads = bound / 8 * READS_EIGHTHS;
    if let Some(observed) = wait(&answer, reads) {
        return Ok(observed);
    }
    stop();
    let ended = wait(&answer, bound.saturating_sub(reads)).map(Box::new);
    let (reads, rest) = (reads.as_millis(), bound.saturating_sub(reads).as_millis());
    let why = match ended {
        Some(_) => format!("the node's reads gave no answer inside {reads} ms"),
        None => format!(
            "the node's reads gave no answer inside {reads} ms, and the reading's thread none inside \
             {rest} ms behind the stop: it may hold the node"
        ),
    };
    Err(Stopped { why, ended })
}

/// What a start that finds its cycle's writes record hands the reading it makes ahead of its bind.
pub(crate) struct Prebind {
    pub(crate) run: String,
    pub(crate) cycle: u64,
    /// The name of the kernel's block node under the host's device directory.
    pub(crate) namespace: String,
    /// The bytes of the device that the exercise's commands may touch, the cap the owner's driver stands
    /// under: the reading's reads through the node end inside them.
    pub(crate) bytes: u64,
    /// The longest the start waits for its reading: seven eighths of it for the node's reads, and the rest for
    /// the reading's thread to answer behind the stop.
    pub(crate) bound: Duration,
    pub(crate) open: Open,
    pub(crate) wait: Wait,
}

impl Prebind {
    /// `read` makes the start's reading through the kernel's block node of the volume `serial` and replaces the
    /// report in `dir`. The reader is the start whose record stands last in `dir`: a start publishes its own
    /// record ahead of its bind. A node that does not open, is another device's, refuses a read or gives no
    /// answer inside the bound leaves a report that states the reason; nothing here ends the start. The
    /// report of a wait that ended with no answer keeps what the reads had observed by then, a piece that
    /// read short or with other bytes among it: the bound ends the wait and erases no observation. Reads that
    /// had observed every piece by then are a whole reading. The end of the wait for the reads, at seven
    /// eighths of the bound, ends the reads: the reading's
    /// thread looks for it ahead of its open of the node, behind that open and behind each read, and begins
    /// nothing once it has seen it. The open or the one read that was under way when that wait ended runs to
    /// its return, which nothing here can take back from the kernel, and the thread lets the node go behind
    /// it and answers. The start waits the last eighth of the bound for that answer, so a reading that is slow
    /// but moving has let the node go ahead of the bind, and its report holds what the thread observed up to
    /// the stop. A thread that gave no answer inside that eighth may still hold the node open: the report says
    /// so.
    ///
    /// The thread opens and reads the node under an admission it shares with the start ([`Gate`]): it takes
    /// the admission ahead of its open and gives it back once it has let the node go, and the stop closes the
    /// gate. A thread that reaches the gate behind the stop opens nothing. One that was admitted and has not
    /// given its admission back by the end of the wait still holds it, whether it stands ahead of its open,
    /// inside it, inside a read or between two: the start then goes no further. One that gave the
    /// admission back and has not answered yet has let the node go: the start takes what the thread noted
    /// in the answer's place, and the missing answer alone refuses no bind. The start reads the
    /// admission once, at the end of its wait: ahead of its look at what the thread noted and ahead of the
    /// report's publish. A thread that gives the admission back behind that reading, as one whose last
    /// read returned inside the publish, still refuses the bind: the report may not hold what that read
    /// observed, a failed piece among it.
    ///
    /// It returns `None`, and the start goes on to its bind, in every case but three. Where the report did not
    /// publish and the entry at its name could be neither cut to no byte nor removed
    /// ([`Unpublished::stands`]), it returns the reason, and the bind step refuses with it: an entry may then
    /// stand that the check would judge with no proof of a published report, so no owner is launched over it.
    /// Where the reading's thread still holds its admission at the end of the wait, it returns that
    /// reason, and the bind step refuses with it: no bind starts beside a thread that may open or read the
    /// node. And where the state directory's admission is not taken ([`Admission::taken`]), it returns that
    /// reason with no reading made and no report written: another start's reading or bind holds it.
    ///
    /// `read` takes the state directory's admission for the reading alone and gives its own reference up at
    /// its return; a start's bind step, which holds the admission through its bind, hands it to
    /// [`Prebind::read_under`].
    pub(crate) fn read(&self, host: &Host, dir: &Path, serial: &str) -> Option<String> {
        match Admission::taken(dir) {
            Ok(admission) => self.read_under(host, dir, serial, &admission),
            Err(why) => {
                told(format_args!("{READING}: no reading is made: {why}"));
                Some(why)
            }
        }
    }

    /// `read_under` is [`Prebind::read`] under the state directory's admission its caller holds. The
    /// reading's thread takes a reference of its own to `admission` ahead of its open of the node and gives
    /// it up once it has let the node go, so a thread that outlives the start's wait keeps the admission
    /// held behind the caller's own reference, and behind the bind step that refuses beside it.
    pub(crate) fn read_under(
        &self,
        host: &Host,
        dir: &Path,
        serial: &str,
        admission: &Arc<Admission>,
    ) -> Option<String> {
        let Some(ordinal) = last_start(dir).ok().filter(|ordinal| *ordinal > 0) else {
            told(format_args!(
                "{READING}: the start's own record does not read; check reads {UNREAD}"
            ));
            return None;
        };
        let by = Start {
            run: self.run.clone(),
            cycle: self.cycle,
            ordinal,
        };
        // The start record the reader is admitted by, read once, ahead of the reads: the report states it.
        let launch = launched(dir, ordinal);
        let (host, namespace, serial) = (host.clone(), self.namespace.clone(), serial.to_owned());
        let (open, bound, wait) = (Arc::clone(&self.open), self.bound, Arc::clone(&self.wait));
        let cap = self.bytes;
        let gate = Arc::new(Gate::default());
        let (admitting, stopping) = (Arc::clone(&gate), Arc::clone(&gate));
        // Whether the reading's thread held its admission at the end of the start's wait.
        let mut held = false;
        let at_end = &mut held;
        let across = Arc::clone(admission);
        let read = move |settled: &[Judged]| {
            let (settled, count) = (settled.to_vec(), settled.len() as u64);
            // What the reads have observed so far.
            let seen = Arc::new(Mutex::new(Observed::default()));
            let noted = Arc::clone(&seen);
            let reading = move || {
                // The thread opens and reads the node only under its admission, which the start's close of
                // the gate refuses or finds out: a thread that was let through here and is yet to open is as
                // much the bind's to wait out as one inside a read.
                if !admitting.admit() {
                    return Observed::default();
                }
                let observed = match node(&host, &namespace, (&serial, cap), open) {
                    // A wait that ended while the node opened begins no read: the node is let go unread.
                    Ok(_) if !admitting.open() => Observed::default(),
                    Ok(mut node) => watched(&mut node, &settled, &mut |so_far| {
                        // The note takes the reads made since the last one, and no copy of the earlier ones.
                        (noted.lock().unwrap_or_else(PoisonError::into_inner)).follow(so_far);
                        admitting.open()
                    }),
                    Err(why) => Observed::unread(why),
                };
                // The note follows the thread's last observation ahead of the release: a start that
                // finds the admission given back and has no answer takes the note in the answer's place,
                // and finds in it each read the thread made and the reason its reads ended.
                (noted.lock().unwrap_or_else(PoisonError::into_inner)).follow(&observed);
                // The node is let go by here, and the thread opens and reads nothing further.
                admitting.release();
                // The thread's own reference to the state directory's admission goes behind the node: until
                // here it kept every other start of the directory from its reading and its bind.
                drop(across);
                observed
            };
            let stop = || stopping.close();
            within(reading, bound, &wait, stop).unwrap_or_else(|stopped| {
                // The admission is read once, here: at the end of the wait, ahead of the look at what the
                // thread noted and ahead of the report's publish. A thread that holds it by now refuses the
                // bind, whatever it does behind this reading: its last read may return behind the look,
                // with a failed piece the report then does not hold, and a reading of the admission behind
                // the publish would find it given back and let the bind go on beside that report. A thread
                // that has given it back by now noted each piece it observed ahead of that, so the look
                // below holds them all.
                *at_end = gate.out();
                // The thread's own answer holds each observation up to the stop; without one, what it noted.
                let noted = || seen.lock().unwrap_or_else(PoisonError::into_inner).clone();
                let by_then = stopped.ended.map_or_else(noted, |ended| *ended);
                match by_then.read + by_then.touched == count || by_then.unread.is_some() {
                    true => by_then,
                    false => Observed {
                        unread: Some(stopped.why),
                        ..by_then
                    },
                }
            })
        };
        let (road, cap) = (Road::Kernel, self.bytes);
        let under = Under {
            by: &by,
            road,
            cap,
            stated: None,
            trip: None,
            launch,
        };
        let taken = taken(dir, &under, read);
        told_of(&taken);
        let unproven = (taken.err())
            .filter(Unpublished::stands)
            .map(|_| format!("{READING}: {UNPROVEN}"));
        // The thread answers behind its release, so an admission that was out at the end of the wait is a
        // thread that gave no answer by then.
        let admitted = held.then(|| format!("{READING}: {ADMITTED}"));
        unproven.or(admitted)
    }
}

/// Why a start goes no further behind a reading whose thread gave no answer inside the start's wait.
const ADMITTED: &str = "the reading's thread still holds its admission to the kernel's node behind the \
                        start's wait: it may open, read or hold the node, and no bind starts beside it";

/// The name, in the state directory, of the file whose lock is the directory's admission of a gated
/// start's reading and bind ([`Admission`]).
pub(crate) const ADMISSION: &str = "cell-node.lock";

/// The admission of a state directory's gated starts to the kernel's node and to the driver bind: an
/// exclusive lock on the file [`ADMISSION`] of that directory, taken without waiting. A gated start takes
/// it at its bind step, ahead of its reading's open of the node and of the binder's own bind, a bind with
/// no reading among them, and holds it through that bind. The reading's thread holds a reference of its
/// own, which it gives up once it has let the node go; so a thread that outlives its start's wait, and its
/// start's bind step, which refuses beside it, keeps the admission for as long as it may open, read or
/// hold the node, and no later start of the directory reads or binds beside it.
///
/// The [`Gate`] is one start's memory, and a start gives the cell's lifecycle lock up once its bind step has
/// refused; this lock is the state directory's and stands across its starts. It is the kernel's `flock` on
/// the file's open description. Every take opens the file anew, so a second take conflicts with a held
/// one whatever process and whatever thread makes it, a second take of the holder's own process among
/// them. The kernel drops the lock with the last descriptor of the description and at the holder's death:
/// nothing that expires stands for a release. The last reference to this value is the last descriptor of
/// its own process. A child that the process forks while the description stands open holds a descriptor
/// of it until its exec or its end, and the kernel keeps the lock until then: a take inside that window
/// finds the lock held and refuses.
#[derive(Debug)]
pub(crate) struct Admission(std::fs::File);

impl Admission {
    /// `taken` takes the admission of the state directory `dir`, or refuses. `dir` is the directory as the
    /// start holds it: a gated start's binder spells its state directory through the descriptor the start
    /// opened, so the file is opened in that directory, whatever its configured path names by then. The
    /// open creates a file of mode 0600 where none stands, follows no link at the name and waits on
    /// nothing; the lock is taken without waiting.
    ///
    /// # Errors
    ///
    /// The reason, with nothing held: another holder has the lock; or the exclusion cannot be established,
    /// since the file does not open, the opened entry is no regular file, the lock's take fails for
    /// another cause, or the name does not hold the locked file behind the take, as where the entry was
    /// replaced under the open, so that another start would lock another file.
    pub(crate) fn taken(dir: &Path) -> Result<Arc<Self>, String> {
        let unheld = |why: String| format!("{ADMISSION}: {why}");
        let failed = |what: &str, error: io::Error| {
            unheld(format!(
                "the admission to the kernel's node and to the driver bind cannot be established: \
                 {what}: {:?}",
                error.kind()
            ))
        };
        let path = dir.join(ADMISSION);
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&path)
            .map_err(|error| failed("the open", error))?;
        let opened = (file.metadata()).map_err(|error| failed("the opened file", error))?;
        if !opened.is_file() {
            let kind = io::ErrorKind::InvalidInput.into();
            return Err(failed("the entry is no regular file", kind));
        }
        if let Err(error) = file.try_lock().map_err(io::Error::from) {
            return Err(match error.kind() {
                io::ErrorKind::WouldBlock => unheld(HELD_ELSEWHERE.to_owned()),
                _ => failed("the lock", error),
            });
        }
        // The lock excludes the holders of this file alone: a name that holds another file by now would
        // have the next start lock that one beside this.
        let held = Self(file);
        match held.named_by(&path) {
            Ok(true) => Ok(Arc::new(held)),
            Ok(false) => {
                let kind = io::ErrorKind::NotFound.into();
                Err(failed(
                    "the name holds another file than the locked one",
                    kind,
                ))
            }
            Err(error) => Err(failed("the name", error)),
        }
    }

    /// Whether `path` names the file this admission holds locked, by its device and inode, with no link
    /// followed at the name.
    fn named_by(&self, path: &Path) -> io::Result<bool> {
        let (held, named) = (self.0.metadata()?, std::fs::symlink_metadata(path)?);
        Ok((held.dev(), held.ino()) == (named.dev(), named.ino()))
    }
}

/// Why a start goes no further where another holder has the state directory's admission.
const HELD_ELSEWHERE: &str = "another start's reading or bind holds the state directory's admission to the \
                              kernel's node and to the driver bind: no reading opens the node and no bind \
                              starts beside it; a reading gives the admission up once it has let the node \
                              go, and the kernel drops it at its holder's end";

/// The admission to the kernel's node that a start and its reading's thread share. The thread takes it ahead
/// of its open of the node and gives it back once it has let the node go; the start closes the gate where its
/// wait for the reads ends, and reads at the end of its wait whether the admission is out. One lock holds
/// both, so the two decisions are one: a thread that was admitted is seen by the start, wherever it stands
/// between its admission and its release, and a thread that comes to the gate behind the close is refused and
/// opens nothing.
#[derive(Default)]
pub(crate) struct Gate(Mutex<(bool, bool)>);

impl Gate {
    /// The gate's two facts under its lock: whether it is closed, and whether the admission is out.
    fn held(&self) -> std::sync::MutexGuard<'_, (bool, bool)> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// `admit` takes the admission and returns `true`; behind the close it takes none and returns `false`.
    pub(crate) fn admit(&self) -> bool {
        let mut held = self.held();
        held.1 = !held.0;
        held.1
    }

    /// Whether the gate is open: the thread begins a read of the node only where it is.
    pub(crate) fn open(&self) -> bool {
        !self.held().0
    }

    /// `release` gives the admission back: the thread has let the node go and begins nothing more.
    pub(crate) fn release(&self) {
        self.held().1 = false;
    }

    /// `close` closes the gate: the start's wait for the reads has ended.
    pub(crate) fn close(&self) {
        self.held().0 = true;
    }

    /// Whether the admission is out: a thread took it and has not given it back.
    pub(crate) fn out(&self) -> bool {
        self.held().1
    }
}

/// Why a start goes no further behind its reading: the report did not publish, and an entry may stand at its
/// name that the reading could neither cut to no byte nor remove.
const UNPROVEN: &str = "the report did not publish, and the entry at its name could be neither cut to no \
                        byte nor removed: no start goes on over an entry that no publish proved";

/// A reading owed through the driver a start's owner attaches: that start's report stands, made through the
/// kernel's node by the start whose start record stands, with no piece failed, no piece of the held unit
/// read as other than its hold requires, and something unread, over
/// the writes record that it states it replayed and that still stands. `turn`
/// runs between two looks for a read's completion, with that read outstanding.
pub(crate) struct Owed {
    dir: PathBuf,
    by: Start,
    /// The record the report through the kernel's node states it replayed, by its writer and the digest of
    /// its bytes: the reading through the driver replays that record alone. A report that states none, its
    /// record not having replayed, owes no reading ([`owed`]), so a reading through the driver is never
    /// made with no record to be held to.
    stated: (u64, String),
    /// What the report through the kernel's node states it found at the trip record's name, which still
    /// stands there: the reading through the driver takes that entry alone.
    trip: Lodged,
    /// The digest of the start record that stood for `by` when the reading was found owed, which the
    /// report through the kernel's node states: the report through the driver states the same.
    launch: Option<String>,
    pub(crate) turn: Box<dyn Fn()>,
}

/// `recorded_as` is the writes record that stands in `dir` as a report states one: the start its header
/// states and the SHA-256 of its bytes. `None` where no record stands, where it does not read inside
/// [`RECORD_LIMIT`] bytes, and where its first line is no header. The record's bound is held first and the
/// header is read under the bound of a line ([`Header::of`]), as the replay reads it: a first line that
/// passes that bound is decoded by neither.
fn recorded_as(dir: &Path) -> Option<(u64, String)> {
    let bytes = state::read_bounded(dir, WRITES, RECORD_LIMIT).ok()??;
    if bytes.len() > RECORD_LIMIT {
        return None;
    }
    let header = Header::of(&bytes)?;
    Some((header.ordinal, sha256_of(&bytes)))
}

/// `tied` is the report in `dir` that is the start `by`'s own, with the digest of the start record that
/// stands for `by` ([`launched`]): a report's file that reads ([`standing`]), whose line states the run, the
/// cycle and the ordinal of `by` and that digest. A start that made its reading at its bind step left such
/// a report, whatever the reading read, and where its report did not publish it left none. So a later
/// tenure whose owner finds no such report stands behind a start that read nothing of the device: one that
/// read its words beside no writes record, one that ran no bind step, or one whose report does not stand.
///
/// # Errors
///
/// The reason: no entry stands at the report's name, the entry is no report's file, the report is of
/// another run, cycle or start, the start record of `by` does not read, or the report states another start
/// record's digest than the one that stands, as the report does that another start of the same ordinal left.
pub(crate) fn tied(dir: &Path, by: &Start) -> Result<(Report, String), String> {
    let report = standing(dir)?.ok_or_else(|| format!("no {READING} stands"))?;
    if report.by != *by {
        let (run, cycle, ordinal) = (&report.by.run, report.by.cycle, report.by.ordinal);
        return Err(format!(
            "{READING} is of run {run}, cycle {cycle} and the start {ordinal}"
        ));
    }
    let ordinal = by.ordinal;
    let launch = launched(dir, ordinal)
        .ok_or_else(|| format!("the start record of the start {ordinal} does not read"))?;
    match report.started.as_deref() == Some(launch.as_str()) {
        true => Ok((report, launch)),
        false => Err(format!(
            "{READING} does not state the start record that stands for the start {ordinal}"
        )),
    }
}

/// `owed` returns the reading the owner of the start `by` makes through its driver. It returns `None` where no
/// report of that start stands in `dir` ([`tied`]), where the report was not made through the kernel's node,
/// where a piece of it failed, where a piece of the held unit that it read gave other than the unit's hold
/// requires ([`Unit::contrary`]), and where it left nothing unread. A report through the driver would
/// stand in the place of the first road's, and what a piece gave there stands: a later read of that piece
/// takes nothing from it. A report that another start of the same
/// ordinal left states
/// another start record's digest: it owes this start nothing, as the check passes no such report, so a start
/// that ran no bind step gets no reading on the word of an earlier start's. The digest admitted here goes
/// with the owed reading to its publish, so the report through the driver names the start record this look
/// found and none put at the ordinal behind it.
///
/// It returns `None` as well where the report states no writes record, and where the record it states, by
/// its writer and the digest of its bytes, is not the record that stands. No command of the cell writes the
/// record between a start's bind step and its owner's adapter, so a record that changed between the two
/// roads is none the second road may read in the first one's place: the report of the first road stands,
/// with what it left unread, and no passing report replaces it. A report states no record where its own did
/// not replay, and that refusal stands. The second road is held to the record the first one states; a
/// reading owed with no such record would replay whatever record stands by then, and a record cut back
/// between the two roads to one that replays would put a second report in the place of the first road's
/// refusal. On a cell the same bytes replay no better through the driver: it stands under the cap of the
/// exercise's bytes that the node's reads stood under, and the replay reads the same start and tenure
/// records.
///
/// The entry at the trip record's name is held as the writes record is. It returns `None` where the entry
/// that stands is not the one the report states it found ([`Lodged`]), by the digest of its bytes, where
/// one stands and the report found none, and where the report's entry did not read: the unit the second
/// road reads is the one the first road's entry states, and a trip record put at the name between the
/// two roads is none the second may judge by.
///
/// `None` states that the driver has nothing to read for `by`, and not that a report of `by` stands: the
/// owner of a later tenure asks [`tied`] for that, and runs no tenure where none does.
pub(crate) fn owed(dir: &Path, by: &Start) -> Option<Owed> {
    let (report, launch) = tied(dir, by).ok()?;
    let stated = report.writer.zip(report.writes.clone())?;
    let kernel = report.road == Road::Kernel;
    let stands = recorded_as(dir).as_ref() == Some(&stated);
    // The entry at the trip record's name is held as the writes record is: the second road reads the
    // unit of the entry the first one found, and an entry that did not read then owes no second look.
    let trip = report.trip != Lodged::Unread && Lodged::of(&Trip::found(dir)) == report.trip;
    let contrary = report.held.as_ref().is_some_and(Unit::contrary);
    let unread = report.observed.failed.is_none() && !contrary && report.unread();
    (kernel && stands && trip && unread).then(|| Owed {
        dir: dir.to_path_buf(),
        by: by.clone(),
        stated,
        trip: report.trip.clone(),
        launch: Some(launch),
        turn: Box::new(std::hint::spin_loop),
    })
}

/// The driver a start's owner attached, read one unit a call into a maintenance buffer of the tenure's arena.
/// `turn` runs between two looks for a read's completion. `outstanding` is set while a read's command is with
/// the device: a read that unwound leaves it set, and every later read through the value is refused.
pub(crate) struct Driven<'d, D> {
    disk: &'d mut D,
    arena: &'d BufferArena<TestPlatform>,
    turn: &'d dyn Fn(),
    outstanding: bool,
}

impl<'d, D: Disk> Driven<'d, D> {
    /// `over` is the reading's medium over `disk`, which the value has alone while it lives.
    ///
    /// # Safety
    ///
    /// `disk` holds no outstanding command under token 0, the token of every read through the value; a command
    /// it holds under another token ends the read that picks its completion by a panic. Behind a read through
    /// the value that unwound, the caller submits nothing to `disk`, and keeps the arena's memory mapped until
    /// the process ends or a stop of the driver is proven: the device may still write that read's buffer.
    pub(crate) unsafe fn over(
        disk: &'d mut D,
        arena: &'d BufferArena<TestPlatform>,
        turn: &'d dyn Fn(),
    ) -> Self {
        Self {
            disk,
            arena,
            turn,
            outstanding: false,
        }
    }
}

impl<D: Disk> Medium for Driven<'_, D> {
    /// A read returns once the driver refused it or its completion is picked, so no command of the reading is
    /// outstanding when the driver passes on. A driver that never reports the completion holds the call, and
    /// nothing in the owner ends it: the start that launched the owner stops the owner's unit once its wait
    /// for the open record has ended, and that stop ends the call. A call that unwinds with the read
    /// outstanding leaves the
    /// read's buffer out of its pool.
    ///
    /// # Panics
    ///
    /// Where the driver reports a completion of another command than the read's: the driver came with a
    /// command outstanding under another token, which [`Driven::over`] leaves to this panic.
    fn read(&mut self, start: u64, into: &mut [u8; PIECE]) -> Result<usize, String> {
        if self.outstanding {
            return Err("an earlier read of the reading is outstanding".to_owned());
        }
        let len = PIECE as u32;
        let block = self.disk.geometry().block_size;
        if block == 0 || !len.is_multiple_of(block) {
            return Err(format!(
                "a device of {block}-byte blocks reads no whole piece"
            ));
        }
        let range = DeviceRange::new(start, len).map_err(|error| format!("{error:?}"))?;
        let buffer = (self.arena.acquire(PoolKind::Maintenance))
            .map_err(|_| "no maintenance buffer is free")?;
        let memory = buffer.range(len).map_err(|error| format!("{error:?}"))?;
        let token = CommandToken::from_raw(0);
        // The buffer returns to its pool only where the device no longer holds it: behind a refused submit and
        // behind the read's picked completion.
        let buffer = ManuallyDrop::new(buffer);
        self.outstanding = true;
        // SAFETY: `memory` is a prefix of `buffer`, an arena buffer that stays out of its pool until the submit
        // is refused or the read's completion is picked, so its bytes stay mapped, and this function forms no
        // reference to them before that pick. `range` and `memory` are both one piece, a multiple of the
        // device's block size by the check above. Token 0 is unique among the driver's outstanding tokens: the
        // caller of [`Driven::over`] hands over a driver that holds none under it, each read ends at its picked
        // completion, ahead of the next submit and of the driver's return to its caller, and a read that
        // unwound ahead of that pick leaves `outstanding` set, which refuses every later read through this
        // value, while that caller submits nothing to the driver behind it.
        let submitted = unsafe { self.disk.submit_read(token, range, memory) };
        if let Err(refusal) = submitted {
            self.outstanding = false;
            drop(ManuallyDrop::into_inner(buffer));
            return Err(format!("the driver refused the read: {:?}", refusal.reason));
        }
        let mut picked = Vec::with_capacity(1);
        let status = loop {
            let mut sink = CompletionSink::new(&mut picked, 1);
            self.disk.pick_completions(&mut sink);
            match picked.pop() {
                Some(completion) if completion.token == token => break completion.status,
                Some(_) => panic!("the driver reported a command the reading did not submit"),
                None => (self.turn)(),
            }
        };
        self.outstanding = false;
        let buffer = ManuallyDrop::into_inner(buffer);
        let given = match status.classify(len) {
            Classification::Success => PIECE,
            Classification::Short { transferred } => (transferred as usize).min(PIECE),
            Classification::Failed => {
                return Err(format!("the device failed the read: {status:?}"));
            }
        };
        into[..given].copy_from_slice(&buffer.bytes()[..given]);
        Ok(given)
    }
}

/// The gated owner's adapter for a tenure that owes a reading. It reads through the first driver its inner
/// adapter hands out, ahead of handing that driver to the cache, and gives every driver on and back unchanged.
/// The inner adapter hands out a driver with no command outstanding, as the rig's does: [`Driven`] reads on
/// that ground. A reading that unwinds ends the process: a read may then be with the device, so no caller
/// that contains the unwind may submit to that driver again or let the arena's memory go. So does a report
/// that did not publish and could be neither cut nor removed ([`Unpublished::stands`]). Either end comes
/// behind the cell's lines queued by then, written and flushed: the owner's command queues its lines for the
/// length of its tenure, and the end of the process would take the queue with it.
///
/// The hand-over stands ahead of the tenure's fence. The device adapter's driver starts under the medium
/// gate and refuses every read until its fence's gate pass, so on a cell each read here is refused, the
/// report states the pieces unread, and the check reads [`UNREAD`]: the road issues no medium command ahead of
/// the fence on hardware. The simulated rig's driver has no medium gate, and the road reads there.
pub(crate) struct Attached<'a, W> {
    inner: W,
    owed: Option<Owed>,
    arena: &'a BufferArena<TestPlatform>,
}

impl<'a, W> Attached<'a, W> {
    pub(crate) fn new(inner: W, owed: Owed, arena: &'a BufferArena<TestPlatform>) -> Self {
        Self {
            inner,
            owed: Some(owed),
            arena,
        }
    }
}

impl<'a, R: CellRig<'a>, W: Inside<'a, R>> Inside<'a, R> for Attached<'a, W> {
    type Inner = W::Inner;

    fn limits(&self) -> ReservationLimits {
        self.inner.limits()
    }

    fn issued(&self, rig: &R, caller: Pair) -> Pair {
        self.inner.issued(rig, caller)
    }

    fn gated(&mut self, rig: &mut R) -> Result<R::Disk, Refused> {
        self.inner.gated(rig)
    }

    fn fresh(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        admitted: Admitting,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        self.inner.fresh(rig, local, admitted, storage)
    }

    fn restart(
        &mut self,
        rig: &mut R,
        local: &FreshRecords<'_>,
        held: Restarting<'_>,
        storage: &Stored,
    ) -> Result<(R::Disk, Attacher), Refused> {
        self.inner.restart(rig, local, held, storage)
    }

    fn binds(&self, rig: &R, local: &FreshRecords<'_>) -> Result<(), String> {
        self.inner.binds(rig, local)
    }

    fn unproven(&self, rig: &R) -> bool {
        self.inner.unproven(rig)
    }

    fn wrap(&mut self, capped: R::Disk, pair: Pair) -> Capped<Self::Inner> {
        let mut capped = self.inner.wrap(capped, pair);
        if let Some(owed) = self.owed.take() {
            // The owner's driver stands under the cell's cap, which states the exercise's bytes as its
            // capacity: the record's lines are held to the same count on this road.
            let cap = capped.geometry().capacity;
            let read = |settled: &[Judged]| {
                // SAFETY: The inner adapter hands out a driver with no command outstanding, and this reading has
                // it alone until `wrap` returns. `guard` ends the process where the reading unwinds, so nothing
                // submits to the driver behind a read that unwound, and the arena stays mapped while the
                // process lives.
                let mut driven = unsafe { Driven::over(&mut capped, self.arena, &*owed.turn) };
                observed(&mut driven, settled)
            };
            let guard = AbortOnUnwind;
            // The owner's command runs its tenure under a scope that queues the cell's lines. A scope
            // declared behind the guard drops ahead of it: where the reading unwinds, and at the stop
            // below, the lines queued by then are written and flushed ahead of the guard's end of the
            // process, the reading's own line of the failed publication among them.
            let unwound = Deferred::begin();
            let under = Under {
                by: &owed.by,
                road: Road::Attach,
                cap,
                stated: Some(&owed.stated),
                trip: Some(&owed.trip),
                launch: owed.launch.clone(),
            };
            let taken = taken(&owed.dir, &under, read);
            told_of(&taken);
            // The guard ends the process here: the driver is not handed to the cache over an entry that the
            // check would judge with no proof of a published report. The line `told_of` told just above
            // names the three failures and the entry to remove; it waits in the queue, and the scope
            // behind the guard writes it ahead of the end.
            let stands = taken.as_ref().is_err_and(Unpublished::stands);
            assert!(!stands, "{READING}: {UNPROVEN}");
            drop(unwound);
            drop(guard);
        }
        capped
    }

    fn unwrap(&mut self, disk: Capped<Self::Inner>) -> R::Disk {
        self.inner.unwrap(disk)
    }

    fn single<'s>(
        &self,
        rig: &R,
        local: &FreshRecords<'s>,
    ) -> Result<Option<crate::host::incarnation::Single<'s>>, String> {
        self.inner.single(rig, local)
    }
}
