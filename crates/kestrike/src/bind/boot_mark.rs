//! The mark of the boot: the entry [`BOOT_MARK_NAME`] of an owner's state directory, which holds the id of a
//! boot in which a process may have taken the directory's device with no stop of it proven since. The
//! measurement cell's owner lays it ahead of its attach or behind a stop it could not prove, so a mark can
//! stand where no device was taken. A device with no IOMMU in front of it can go on writing the memory an
//! ended process held, so a start that finds a mark of the running boot takes no memory for a device and
//! touches none. The mark names a boot. The mark of the instance a bind bound
//! ([`InstanceMark`](super::InstanceMark)) is another record: it names a kernel device object. Each format 5
//! mappings entry records the bound function's instance mark. The boot id's form is the one the mappings record's boot field has.
//!
//! Invariants. Together they hold that a start is admitted only where no mark of the running boot stands, and
//! that a removal takes away no mark but its own; the list and the text behind it name the windows in which
//! that rests on the rules the writers of this tree keep.
//!
//! - ONE-RECORD: the mark is the record the measurement cell's commands lodge and read under the same name.
//!   [`MarkedBoot::of`] judges its bytes for an owner's admission. So an owner's start and the cell's start,
//!   measure and stop read one record to learn that a driver of an earlier process may still reach the
//!   device. Two other judgments of the same bytes stand, and a change of the rule reaches them too: the
//!   cell's own check of a stale mark, which the file of its measure command holds, and the one of the
//!   performance contract's check crate, which builds on the standard library alone. The cell's install
//!   compares a mark with the boot's id byte for byte. None of them looks for an entry that an earlier
//!   removal left at a process's name, and none holds the mark it reads to its directory's mount: an owner's
//!   admission judges such an entry and holds each entry it judges to the mount, and they do not.
//! - REFUSED-BY-BOOT: [`OwnerLock::admit_boot`] refuses a mark that holds the running boot's id, a mark that
//!   holds no boot's id, and any mark where the running boot's id is no boot's id or was not read. A mark that
//!   holds the well-formed id of another boot is stale, and the admission removes it: the rule takes the end
//!   of that boot, which a reboot of the host brings, as the end of every device's reach into the memory of
//!   its processes. The two ids show another boot and nothing of a device. The admission takes the boot's id
//!   and nothing else: no option, environment word or flag of its caller lifts a mark of the running boot.
//!   The mark holds a boot's id and no host's: a state directory is one host's own, and the admission judges
//!   a mark that another host laid in it by its boot alone. A mark can also stand at the name a removal
//!   renamed its entry to, a name of the removing process (REMOVES-ITS-FILE), where that removal neither
//!   unlinked nor returned it, and a start is admitted only where no mark of the running boot stands at
//!   either kind of name. So ahead of its look at the mark's name the admission lists the state directory for
//!   such names of every process, in any ASCII case, and judges each entry there as it judges the mark: it
//!   refuses the start
//!   unless the entry is stale, by a refusal that names the entry, and it leaves a stale one where it stands,
//!   since it writes at no name of another process. A stale entry gives no refusal of its own; one at this
//!   process's own name still refuses this process's removals (REMOVES-ITS-FILE). Each entry is judged only
//!   as the directory's own entry on the directory's mount: one that stands on another mount, as a file
//!   mounted over the name does, one whose mount ID the kernel does not give and one whose mount does not
//!   read refuse the start at the read, whatever the file there holds, and count neither as stale nor as
//!   absent. A state directory that
//!   does not list refuses the start, ahead of the look at the mark's name: a listing that was not made shows
//!   no such name free of a mark. The listing stands first, so an entry that a removal returns to the mark's
//!   name between the two reads is read at that name. The reads are no state of the whole directory. The
//!   admission opens each name the listing gave, behind the listing, and judges the entry that stands there
//!   at that open; where none of them refuses, it then judges the entry that stands at the mark's name at its
//!   look. So an entry that a removal sets aside behind the listing is judged where it reaches a listed name
//!   ahead of that name's open, as where the name is reused, and where it is back at the mark's name at the
//!   look. The admission misses it where neither holds, whether the removal returns it later, fails to
//!   return it or ends between its two renames, and it misses a mark that reaches the mark's name behind the
//!   look. Each takes a writer
//!   that holds no owner lock of the directory, and an owner's own acts hold it; an entry that stays aside is
//!   judged by the next admission.
//! - CREATE-ONLY: [`OwnerLock::lay_boot_mark`] writes and syncs a file that has no name and links it at the
//!   mark's name, so the lay replaces no entry and stages none: an entry that stands at the name stays as it
//!   stood, and the lay refuses. Behind the directory's sync the lay looks at the name once more and answers
//!   that the mark stands only where the directory's own entry at the name, on the directory's mount, is the
//!   file it laid. That look reads the file's link count as a removal's looks do (REMOVES-ITS-FILE): a laid
//!   file with a second name hides from it an unlink of the mark's name, and a rename of another file over
//!   that name, behind the look's pin, and the lay then answers that its mark stands where the name links
//!   nothing or another file.
//! - REMOVES-ITS-FILE: a removal names a file, the one [`OwnerLock::lift_boot_mark`]'s own lay wrote or the
//!   one an admission read as stale, and never unlinks the mark's name. It looks at the name and, where the
//!   name links another file, refuses with no rename. Else it renames the entry to a name of its own
//!   process, with no entry replaced, compares the entry there with its file and, where they are one,
//!   unlinks the process's name. It renames the entry back, with no entry replaced, and refuses for two
//!   reasons: the entry at the process's name is another file than its own, as an entry of another writer is
//!   that reached the mark's name between the look and the rename; or its first look at the process's name
//!   failed.
//!   Where that return fails, as it does where a third entry took the mark's name meanwhile, the entry stays
//!   at the process's name and the removal refuses with the return's error. Where that first look, or the
//!   unlink behind it, finds a name that links nothing, what the rename carried to the process's name is
//!   gone from it, and nothing stands there to bring back: the removal makes no return, unlinks nothing,
//!   looks at the mark's name once more, and tells what its steps read (LEFT-THE-NAME, behind this list).
//!   An admission's removal also
//!   reads its file a second time, at the process's name, and renames the entry back and refuses where that
//!   read fails or finds the bytes stale no longer. Each look of a removal holds the entry it reads to the
//!   directory's mount, as an admission's read does: for an entry on another mount,
//!   as a file mounted over the name is, also where that file is the removal's own, for one whose mount ID
//!   the kernel does not give and for one whose mount does not read, the look fails with an error of invalid
//!   data that names the entry. A look that fails at the mark's name ends the removal with no rename. An
//!   entry that the first look at the process's name finds on another mount is never unlinked. The removal
//!   renames what stands at the process's name to the mark's name, with no entry replaced. That return
//!   moves the entry that stands at the process's name at its own lookup: it shows neither that this entry
//!   nor that a mount found there came from the mark's name. Where the removal's own rename carried the
//!   entry and the mount from the mark's name, nothing changed at the process's name since and the removing
//!   thread stands outside the mount's namespace, the entry is then back at the mark's
//!   name under that mount, where it stood at the removal's rename. Where the kernel refuses the return, as
//!   it does for a mount of the thread's own namespace, the entry stays at the process's name, where an
//!   admission judges it, and the removal refuses with the return's error. So the removal unlinks no entry
//!   that a look found under a file mounted at either name, and it moves such an entry only from the
//!   process's name to the mark's name, with no entry replaced. It rests on
//!   no refusal of the kernel for that: the kernel refuses the rename and the unlink of a mount point only
//!   for a mount of the calling thread's mount namespace, while a lookup through the directory's descriptor
//!   crosses a mount of the mount namespace the descriptor was opened in.
//!   The look at the mark's name reads the file's link count as each look does, and acts on the identity
//!   alone there: a file whose entry was unlinked behind that look's pin
//!   is the removal's file still, and the rename takes what stands at the name then. The first look at the
//!   process's name acts on the count too: the count of the file's links over all its names, and no count
//!   of the name.
//!   Where the entry it pinned is the removal's file and that file has no link left, the removal unlinks
//!   nothing there and renames
//!   nothing back, and looks at the name again. It counts as removed, behind the directory's sync, a name
//!   that links nothing, and no other. A look that finds its file once more with no link left shows no end:
//!   an unlink of the name and a rename of another file over it each drop the file's link count ahead of
//!   the name's change, for the span of one call in the kernel. So the removal looks again, a bounded number
//!   of times. It refuses in the process's name where a look finds another file there, which the removal
//!   leaves as it is, and where the
//!   last of those looks still finds its own file with no link left. Where one of those looks fails, the
//!   removal refuses with the look's error, in the process's name as well. Each of these refusals leaves
//!   nothing renamed
//!   back, nothing unlinked and no directory sync, and the removal leaves what stands at that name as it
//!   is. A file with another
//!   link hides the loss of its name from the first look: the count stays above 0, the look answers for the
//!   file it pinned, and the unlink takes by name what stands at the process's name then. No writer of this
//!   tree links the mark's file a second time.
//!
//! Each of the three acts in the locked state directory, through the lock's held descriptor of it. The cell's
//! commands write the same record by the directory's path, and a removal does not rest on every writer of the
//! name holding the directory's lock at its write: it holds REMOVES-ITS-FILE. Its limits are the cell's: an
//! entry that reaches the mark's name between a removal's look and its rename is absent from that name between
//! the two renames; a process that ends between them, or a return that fails, leaves the entry at the
//! process's name, where an admission judges it; an entry that stands at the process's name refuses the
//! removal; the comparison at the process's name is one lookup, and the unlink and the return each take that
//! name by another. So the unlink rests on no other writer replacing the entry at its process's name between
//! the comparison and its call, or mounting a file over it there; a move of the entry away from that name
//! it tells, since it then finds nothing there (LEFT-THE-NAME). The return rests on no other writer moving
//! or replacing the entry at that name between the comparison and its call, or mounting a file over it
//! there. The look of this module's removal reads the file's
//! link count, which the cell's look does not: it sees the loss of the file's last link ahead of that read,
//! and neither a replacement behind it nor the loss of the name of a file that another link holds. The windows of a
//! removal that end in its unlink, and the one of the lay's look (CREATE-ONLY), are limits of the design: an
//! unlink takes what its name links at the call, and the kernel gives no unlink by a file's identity, so no
//! look closes them. Each program of this tree that writes the mark's names holds the directory's owner
//! lock at its write, renames to a name of its own process alone and replaces no entry, and none links the
//! mark's file a second time: none reaches these windows. A writer that keeps no such rule needs the right
//! to write the state directory, and with it can unlink the mark where it stands. A file that
//! is mounted over the mark's name between a removal's look and its rename, in the mount namespace of the
//! directory's descriptor and not in the removing thread's, goes to the process's name with the entry under
//! it, where the removal's second look finds it on another mount, and the return brings both back to the
//! mark's name: no look closes that window; and a stale
//! mark whose bytes a writer changes in place behind the admission's second read is removed as that read
//! found it. No writer of the mark changes its bytes in place: each lays a new file at a name that holds no
//! entry, and the soak refuses a receipt under the mark's name, or under a name that opens with it, in the
//! state directory whose lock it holds.
//!
//! LEFT-THE-NAME: what `removed` does with each answer of its first look at the process's name. Its own file
//! with a link: the unlink, and where the unlink finds nothing at that name, what a name that links nothing
//! asks, below. Its own file with no link left: the looks of the lost link, at that name. Another
//! file: the return, and the refusal of another file. A look that failed: the return, and the look's error.
//! A name that links nothing: what the rename carried to that name is gone from it, and the step shows
//! nothing of which file that was or of where it went. The
//! removal then looks at the mark's name and refuses by [`BootMarkRefusal::Left`], which holds the process's
//! name, the step that found nothing there and what that look read: its own file stood at the mark's name
//! again, so nothing was removed;
//! another file stood there, which stays; or the look failed. Where that look finds its own
//! file with no link left, the looks of the lost link go on at the mark's name. Where the mark's name links
//! nothing either, the removal reads the link count of its file. A count of 0 shows the file gone from every
//! name, and the kernel links no such file again, so the removal counts as made behind the directory's sync,
//! as the looks of the lost link count it. A count above 0 does not count as made: the removal unlinked
//! nothing, and its file has a link under some name, which the removal's steps do not show,
//! so the removal cannot tell the mark gone from the directory. It refuses in
//! words that say so, with no directory sync, and the next admission judges what stands at each name then.
//! The rule: behind its own rename a removal reports itself made only where its unlink of the process's
//! name was made, or where it read that its file has no link left.
//! The two ends ahead of the rename
//! look at the mark's name alone: a removal that finds the mark's name linking nothing at its first look, or
//! that finds nothing to rename, has put nothing at the process's name, so it has no file of its own to look
//! for there, and what another writer moved to that name is the next admission's to judge.
//!
//! When a start lays the mark and when it lifts it is its caller's rule: this module names no host and reads
//! no configuration.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{File, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};
use std::path::PathBuf;

use super::binder::formed_boot_id;
use super::canonical_number;
use super::held_directory::{HeldDirectory, Misplaced, PlacedLink};
use super::lock::OwnerLock;
use super::mappings::Mappings;
use super::record_step::{RecordStep, StepWriter, step};

/// The mark's name in the state directory. It is the name the measurement cell's commands lodge their stop
/// mark under, so the two are one record (ONE-RECORD).
pub const BOOT_MARK_NAME: &str = "cell-unstopped";

/// The most bytes of a mark an admission reads: one more than a boot's id holds. A longer entry holds no
/// boot's id, so a mark reads as stale only where the whole entry is one id.
const READ_BYTES: usize = 37;

/// The most looks a removal makes at one name, its process's or the mark's, behind a look there that found
/// its file with no link
/// left. A look that finds that file once more shows a call in the kernel that is under way, an unlink of
/// the name or a rename of another file over it, and that state lasts for the span of the one call: the
/// bound leaves it room to end and keeps the removal's work bounded where it does not.
const LOST_LINK_LOOKS: usize = 32;

/// The boot a mark holds, as the running boot's id reads it (REFUSED-BY-BOOT).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkedBoot {
    /// The mark holds the running boot's id, byte for byte.
    Current,
    /// The mark holds the well-formed id of another boot than the running one, whose id is well formed.
    Stale,
    /// The mark holds other bytes than the running boot's id, and they are no boot's id.
    Malformed,
    /// The mark holds another boot's id, and the running boot's id is no boot's id.
    Unbooted,
}

impl MarkedBoot {
    /// What a mark that holds `held` names in the boot whose id reads `boot`.
    pub fn of(held: &[u8], boot: &str) -> Self {
        let formed = |id: &[u8]| std::str::from_utf8(id).is_ok_and(formed_boot_id);
        match (
            held == boot.as_bytes(),
            formed(held),
            formed(boot.as_bytes()),
        ) {
            (true, ..) => Self::Current,
            (false, false, _) => Self::Malformed,
            (false, true, false) => Self::Unbooted,
            (false, true, true) => Self::Stale,
        }
    }
}

/// Why an admission, a lay or a lift of the mark refused.
#[derive(Debug)]
pub enum BootMarkRefusal {
    /// A mark of the running boot stands ([`MarkedBoot::Current`]).
    Current,
    /// A mark stands that holds no boot's id ([`MarkedBoot::Malformed`]).
    Malformed,
    /// A mark of another boot stands and the running boot's id is no boot's id ([`MarkedBoot::Unbooted`]).
    Unbooted,
    /// A mark stands and the running boot's id was not read.
    Unread,
    /// The boot's id a lay was given is no boot's id, so no later start could tell its mark stale.
    Unformed,
    /// The mark's name links an entry at a lay, which stands as it stood.
    Taken,
    /// The mark's name links another file than the one a removal names or a lay laid; what stands there
    /// stays. Inside [`Self::Aside`] the name is the removing process's own, the one the other file was
    /// looked up at, and the removal leaves that file as it is.
    Displaced,
    /// The file a lay laid has no link left at the lay's look behind the directory's sync: the entry that
    /// the look pinned at the mark's name is that file, and the file's link count reads 0. The count is the
    /// file's over all its names: a laid file with another link hides the loss of its name from the look,
    /// and no writer of this tree links the mark's file a second time.
    Unlinked,
    /// The named step on the mark's entry or on its directory failed.
    Step(&'static str, io::Error),
    /// The entry that was looked up at the name given, a name of the form a removal sets the mark aside to,
    /// is refused by the
    /// refusal beside the name. An admission gives it for a listed name, in its listed spelling, which
    /// shows nothing of who put the entry there, with the refusal that judging the entry at that name gave:
    /// `Unread`, `Current`, `Malformed`, `Unbooted` or `Step`; a `Step` can stand ahead of the entry's
    /// bytes and then says nothing of the boot the entry holds. A removal gives it with the name of its own
    /// process, the one it renamed the mark's entry to, where its look at that name finds its file with no
    /// link left: with `Displaced` where a look behind that one finds another file at that name, which the
    /// removal leaves as it is, and
    /// with a `Step` of the look where each of its bounded looks behind that one finds its file once more,
    /// and where one of them fails.
    /// It holds no other refusal.
    Aside(OsString, Box<BootMarkRefusal>),
    /// A step of a removal at the name of the removing process, behind the removal's rename, found that the
    /// name links nothing: its first look there, or its unlink of that name behind a look that found its
    /// file there. The name is held here with the step's words, `look at` or `unlink of`. The removal
    /// made no return, unlinked nothing and made no directory sync. Beside them stands what its look at the
    /// mark's name then gave: [`Self::Returned`], [`Self::Elsewhere`], `Displaced` for another file there,
    /// which stays, or a `Step` of a look or of the read of the file's link count. It holds no other
    /// refusal.
    Left(OsString, &'static str, Box<BootMarkRefusal>),
    /// Inside [`Self::Left`]: the removal's look at the mark's name found its file there again, so the mark
    /// stood at that look and nothing was removed.
    Returned,
    /// Inside [`Self::Left`]: the look at the mark's name found that it links nothing either, and the
    /// removal's file had a link still, under some name, which the removal's steps do not show. Nothing
    /// was unlinked, and the removal does not count as made (LEFT-THE-NAME).
    Elsewhere,
    /// The refusal of a mark in the directory given, which stands above the bound `owner.<k>`. Its line is the
    /// one of the refusal beside the directory.
    Above(PathBuf, Box<BootMarkRefusal>),
}

impl fmt::Display for BootMarkRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.told(&BOOT_MARK_NAME, f)
    }
}

impl BootMarkRefusal {
    /// Writes the refusal as one of the entry named `entry`: the mark's name, or for [`Self::Aside`] the
    /// name it holds, the one the entry was looked up at.
    fn told(&self, entry: &dyn fmt::Display, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reboot = "reboot the host before the next start";
        match self {
            Self::Aside(aside, refusal) => refusal.told(&aside.display(), f),
            Self::Left(aside, met, found) => {
                let aside = aside.display();
                write!(
                    f,
                    "{entry}: the removal's {met} {aside} behind its rename found nothing there; "
                )?;
                found.told(entry, f)
            }
            Self::Returned => write!(
                f,
                "{entry}: the look at this name found the file there again, so nothing was removed"
            ),
            Self::Elsewhere => write!(
                f,
                "{entry}: the look at this name found nothing either, and the file had a link still, so \
                 nothing was unlinked and the mark is not shown removed"
            ),
            Self::Above(_, refusal) => refusal.told(entry, f),
            Self::Current => write!(
                f,
                "{entry} holds this boot's id: a process may have taken this state directory's device in \
                 this boot, and no stop of it was proven; {reboot}"
            ),
            Self::Malformed => write!(
                f,
                "{entry} holds no boot's id; {reboot} and remove the file"
            ),
            Self::Unbooted => write!(
                f,
                "{entry} stands and the host's boot id is malformed; {reboot}"
            ),
            Self::Unread => write!(
                f,
                "{entry} stands and the host's boot id cannot be read; {reboot}"
            ),
            Self::Unformed => write!(f, "{entry} is not laid: the host's boot id is malformed"),
            Self::Taken => write!(f, "{entry} is not laid: an entry stands at its name"),
            Self::Displaced => write!(
                f,
                "{entry}: its name links another file than the one this process laid or read, which \
                 stays as it stands"
            ),
            Self::Unlinked => write!(
                f,
                "{entry}: the file this process laid has no link left at its name"
            ),
            Self::Step(step, error) => write!(f, "{entry}: {step}: {error}"),
        }
    }
}

impl std::error::Error for BootMarkRefusal {}

/// The mark a process laid, which holds the file the lay wrote open until its lift (REMOVES-ITS-FILE). A
/// laid mark that is dropped with no lift stands.
#[derive(Debug)]
#[must_use = "a mark that is dropped with no lift stands, and only this value lifts it"]
pub struct BootMark(File);

fn name() -> &'static OsStr {
    OsStr::new(BOOT_MARK_NAME)
}

/// The name of this process that a removal renames the mark's entry to: the cell's form of it.
fn aside() -> OsString {
    format!("{BOOT_MARK_NAME}.{}.aside", std::process::id()).into()
}

/// Whether `name` has the form of a name that a removal renames the mark's entry to: the form of [`aside`]
/// with a `u32` above 0 in the id's place, spelled as a process writes its own. The form is read in any
/// ASCII case: a name is an aside name where it reads `cell-unstopped.<pid>.aside` in any ASCII case, as a
/// directory that folds ASCII case resolves it, and a name that differs from that by more than ASCII case is
/// none. A directory that equates names by a further rule, a Unicode case fold among them, can resolve a
/// removal's name to an entry under another spelling: the matcher passes over that entry, and the admission
/// does not judge it.
/// The name alone is read: no process is asked for, since the process that left an entry may have ended.
fn set_aside(name: &[u8]) -> bool {
    let name = name.to_ascii_lowercase();
    let id = (name.strip_prefix(BOOT_MARK_NAME.as_bytes()))
        .and_then(|rest| rest.strip_prefix(b"."))
        .and_then(|rest| rest.strip_suffix(b".aside"));
    id.and_then(canonical_number::<u32>)
        .is_some_and(|id| id != 0)
}

fn at(step: &'static str) -> impl Fn(io::Error) -> BootMarkRefusal {
    move |error| BootMarkRefusal::Step(step, error)
}

/// What the entry of `directory` at `name` is beside `file`, and `None` where the name links nothing. The
/// look holds the entry to the directory's mount ([`HeldDirectory::link_placed`]) and answers for the entry
/// it pinned: [`PlacedLink::Unlinked`] where that entry is `file` and `file` has no link left. The link count
/// is the file's over all its names, so a file with another link reads [`PlacedLink::Linked`] also where the
/// pinned entry was unlinked behind the pin: the look does not see that loss. No writer of this tree links
/// the mark's file a second time.
///
/// # Errors
///
/// The errors of [`HeldDirectory::link_placed`] but a `NotFound` of the name's pin: an error of invalid data
/// that carries [`Misplaced`] and names the entry, for an entry on another mount than its directory, for
/// one whose mount ID the kernel does not give and for one whose mount does not read; the pin's own error;
/// and the error of either file's `fstat`, which names its descriptor.
fn links(directory: &HeldDirectory, name: &OsStr, file: &File) -> io::Result<Option<PlacedLink>> {
    match step(RecordStep::Probe, || directory.link_placed(name, file)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        looked => looked.map(Some),
    }
}

/// Whether `refusal` is a look that found the entry on another mount than its directory.
fn on_another_mount(refusal: &BootMarkRefusal) -> bool {
    let BootMarkRefusal::Step(_, error) = refusal else {
        return false;
    };
    matches!(Misplaced::of(error), Some(Misplaced::OtherMount { .. }))
}

/// The first [`READ_BYTES`] bytes of `file`, read from its start whatever its offset.
fn held(file: &File) -> io::Result<Vec<u8>> {
    let mut held = [0; READ_BYTES];
    let mut read = 0;
    while read < READ_BYTES {
        match file.read_at(&mut held[read..], read as u64) {
            Ok(0) => break,
            Ok(count) => read += count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(held[..read].to_vec())
}

/// The refusal of a mark by the boot it holds, and `None` for a stale mark (REFUSED-BY-BOOT).
fn refused(standing: MarkedBoot) -> Option<BootMarkRefusal> {
    match standing {
        MarkedBoot::Current => Some(BootMarkRefusal::Current),
        MarkedBoot::Malformed => Some(BootMarkRefusal::Malformed),
        MarkedBoot::Unbooted => Some(BootMarkRefusal::Unbooted),
        MarkedBoot::Stale => None,
    }
}

/// Judges the entry at `name` as a mark in the boot whose id reads `boot`, or `None` where the host's boot id
/// was not read (REFUSED-BY-BOOT): `None` for a name that links nothing, and for a stale entry the file read
/// with the running boot's id. Every other entry is refused, and stands as it stood: [`BootMarkRefusal::Step`]
/// for one that is no regular file or does not read, and for one that the directory's mount does not hold,
/// ahead of its bytes: an entry on another mount, one whose mount ID the kernel does not give and one whose
/// mount does not read; [`BootMarkRefusal::Unread`] for one beside no boot id; and the refusal of its
/// [`MarkedBoot`].
fn judged<'b>(
    directory: &HeldDirectory,
    name: &OsStr,
    boot: Option<&'b str>,
) -> Result<Option<(File, &'b str)>, BootMarkRefusal> {
    let file = match directory.regular_placed(name, false) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(BootMarkRefusal::Step("read", error)),
    };
    let held = held(&file).map_err(at("read"))?;
    let boot = boot.ok_or(BootMarkRefusal::Unread)?;
    match refused(MarkedBoot::of(&held, boot)) {
        Some(refusal) => Err(refusal),
        None => Ok(Some((file, boot))),
    }
}

/// Judges each mark of `directory` as [`OwnerLock::admit_boot`] does, and changes no entry.
pub(super) fn judged_marks<'b>(
    directory: &HeldDirectory,
    boot: Option<&'b str>,
) -> Result<Option<(File, &'b str)>, BootMarkRefusal> {
    // The listing stands ahead of the look at the mark's name: an entry that a removal returns to the
    // mark's name behind the listing is read there. One that a removal sets aside behind the listing is
    // read only where it reaches a listed name ahead of that name's open or is back at the mark's name
    // at the look.
    let asides = directory.names_where(set_aside).map_err(at("listing"))?;
    for aside in asides {
        if let Err(refusal) = judged(directory, &aside, boot) {
            return Err(BootMarkRefusal::Aside(aside, Box::new(refusal)));
        }
    }
    judged(directory, name(), boot)
}

/// The looks of the lost link: looks at `entry` again, up to [`LOST_LINK_LOOKS`] times, behind a look there
/// that found `file` with no link left, and returns once a look finds that the name links nothing, which
/// its caller counts as removed behind the directory's sync. It unlinks nothing, renames nothing and syncs
/// nothing, and leaves what stands at the name as it is.
///
/// # Errors
///
/// [`BootMarkRefusal::Displaced`] where a look finds another file at the name; a [`BootMarkRefusal::Step`]
/// of the look where a look fails, and where the last look still finds `file` with no link left. Its
/// caller tells the refusal in the name it looked at.
fn settled(directory: &HeldDirectory, entry: &OsStr, file: &File) -> Result<(), BootMarkRefusal> {
    for _ in 0..LOST_LINK_LOOKS {
        match links(directory, entry, file).map_err(at("look"))? {
            None => return Ok(()),
            // The name still resolves to the file, which has no link left. That shows no end: an unlink
            // of the name and a rename of another file over it each drop the file's link count ahead of
            // the name's change. The state lasts for the span of that one call in the kernel, so the
            // removal yields the processor and looks again.
            Some(PlacedLink::Unlinked) => std::thread::yield_now(),
            // Another file stands at the name and stays. `Linked` is refused with it, and nothing is
            // unlinked: the kernel links no file again whose link count fell to 0, so it gives no such
            // answer here.
            Some(PlacedLink::Another | PlacedLink::Linked) => {
                return Err(BootMarkRefusal::Displaced);
            }
        }
    }
    // At the bound the name still resolves to the file and no look showed another: the removal refuses
    // by what its looks read.
    let unsettled = "the file this process laid or read has no link left, and its name still resolves \
                     to it";
    Err(BootMarkRefusal::Step("look", io::Error::other(unsettled)))
}

/// What a removal does behind a step at its process's name `aside` that found the name linking nothing:
/// `met` holds that step's words, its first look at the name or its unlink of it (LEFT-THE-NAME). The
/// removal makes no return and tells what its look at the mark's name reads. Where that name links
/// nothing either, it reads its file's link count, which is no look at a name. A count of 0 cannot rise
/// again, since the kernel links no file again whose link count fell to 0: the file is gone from every
/// name, and the removal counts as made behind the directory's sync. A link under any name is a link,
/// so a count above 0 says that the file stands under some name and nothing of which, and the removal does
/// not count as made.
///
/// # Errors
///
/// [`BootMarkRefusal::Left`] with `aside`, `met` and what the look at the mark's name gave, with nothing
/// renamed, nothing unlinked and no directory sync; and the error of the directory's sync behind a removal
/// that counts as made.
fn vacant(
    directory: &HeldDirectory,
    file: &File,
    aside: &OsStr,
    met: &'static str,
) -> Result<(), BootMarkRefusal> {
    let synced = || Mappings::sync_in(directory).map_err(at("directory sync"));
    let left = |found| BootMarkRefusal::Left(aside.to_owned(), met, Box::new(found));
    let looked = links(directory, name(), file).map_err(at("look"));
    match looked.map_err(left)? {
        Some(PlacedLink::Linked) => Err(left(BootMarkRefusal::Returned)),
        Some(PlacedLink::Another) => Err(left(BootMarkRefusal::Displaced)),
        Some(PlacedLink::Unlinked) => {
            settled(directory, name(), file).map_err(left)?;
            synced()
        }
        None => {
            let own = file.metadata().map_err(at("link count")).map_err(left)?;
            match own.nlink() {
                0 => synced(),
                _ => Err(left(BootMarkRefusal::Elsewhere)),
            }
        }
    }
}

/// Removes the mark's entry of `directory` while it is `file` and syncs the directory (REMOVES-ITS-FILE). A
/// name that links nothing counts as removed behind the directory's sync. `stale` is the running boot's id
/// beside which an admission read `file` as stale: the removal then reads `file` a second time, behind its
/// look at the process's name, and unlinks the entry only where those bytes are stale still. Each look holds
/// the entry it reads to the directory's mount ([`links`]): a look that fails at the mark's name ends the
/// removal with no rename, and an entry that the first look at the process's name finds on another mount is
/// never unlinked: what stands at that name goes to the mark's name, as behind every other failure of that
/// first look. Where that first look, or the unlink behind it, finds a name that links nothing, the removal
/// makes no return: it
/// looks at the mark's name once more and refuses as [`BootMarkRefusal::Left`] around what that look read,
/// or counts as made behind the directory's sync where neither name links an entry and `file` has no link
/// left ([`vacant`], LEFT-THE-NAME). Where the first look
/// at the process's name finds that the removal's
/// file has no link left, the removal unlinks nothing and renames nothing back: it looks at that name
/// again, up to [`LOST_LINK_LOOKS`] times ([`settled`]). A name that links nothing counts as removed behind the
/// directory's sync. A look that finds the removal's file once more with no link left shows neither a name
/// that is gone nor another file: an unlink of the name and a rename of another file over it each drop the
/// file's link count ahead of the name's change, so the removal looks again. Where a look finds another
/// file there, the removal leaves that file as it is and refuses as
/// [`BootMarkRefusal::Aside`] around [`BootMarkRefusal::Displaced`], in the process's name. Where the last
/// of those looks still finds its own file, the removal refuses in the process's name as `Aside` around a
/// [`BootMarkRefusal::Step`] of the look. Where one of those looks fails, the removal refuses with the
/// look's error as `Aside` around its [`BootMarkRefusal::Step`], in the process's name. Each of these
/// refusals leaves nothing
/// renamed back, nothing unlinked and no directory sync, and the removal leaves what stands at that name as
/// it is.
fn removed(
    directory: &HeldDirectory,
    file: &File,
    stale: Option<&str>,
) -> Result<(), BootMarkRefusal> {
    let synced = || Mappings::sync_in(directory).map_err(at("directory sync"));
    match links(directory, name(), file).map_err(at("look"))? {
        None => return synced(),
        Some(PlacedLink::Another) => return Err(BootMarkRefusal::Displaced),
        // A file whose entry was unlinked behind this look's pin is the removal's file still: the rename
        // takes what stands at the name then, and the look at the process's name judges it.
        Some(PlacedLink::Linked | PlacedLink::Unlinked) => {}
    }
    let aside = aside();
    match step(RecordStep::Rename, || {
        directory.rename_noreplace(name(), &aside)
    }) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => return synced(),
        Err(error) => return Err(BootMarkRefusal::Step("rename aside", error)),
    }
    // What keeps the entry the removal took aside: another file than the removal's, a look that failed, or
    // bytes that an admission's second read finds stale no longer.
    let kept = match links(directory, &aside, file) {
        Ok(Some(PlacedLink::Linked)) => stale.and_then(|boot| match held(file) {
            Ok(held) => refused(MarkedBoot::of(&held, boot)),
            Err(error) => Some(BootMarkRefusal::Step("read", error)),
        }),
        // The removal's file has no link left: the name is not unlinked and nothing goes back, and the
        // removal looks at the name again, up to the bound. Nothing goes back from here on and what stays
        // stands at the process's name, so each refusal of these looks is told in that name.
        Ok(Some(PlacedLink::Unlinked)) => {
            let in_name = |refusal| BootMarkRefusal::Aside(aside.clone(), Box::new(refusal));
            settled(directory, &aside, file).map_err(in_name)?;
            return synced();
        }
        // The name links nothing: what the rename carried there is gone from it, and nothing stands there
        // to bring back (LEFT-THE-NAME).
        Ok(None) => return vacant(directory, file, &aside, "look at"),
        Ok(Some(PlacedLink::Another)) => Some(BootMarkRefusal::Displaced),
        Err(error) => Some(BootMarkRefusal::Step("look", error)),
    };
    let Some(kept) = kept else {
        // The unlink of the process's name, which the directory's sync follows only where it was made.
        // Where it finds nothing, a writer took the entry from that name behind the look: the removal
        // unlinked nothing and goes on as behind a look that found nothing there (LEFT-THE-NAME).
        return match step(RecordStep::Unlink, || directory.unlink(&aside)) {
            Ok(()) => Mappings::sync_in(directory).map_err(at("removal")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                vacant(directory, file, &aside, "unlink of")
            }
            Err(error) => Err(BootMarkRefusal::Step("removal", error)),
        };
    };
    // What stands at the process's name goes to the mark's name, with no entry replaced, and the directory
    // is synced ahead of the refusal: a failed return or sync is reported in the place of what kept the
    // entry. The return moves the entry that stands there at its own lookup, and shows neither that this
    // entry nor that a mount the look found there came from the mark's name. It unlinks nothing and takes
    // no mount away, and it undoes this removal's own rename where that rename carried the entry and
    // nothing changed at the process's name since.
    step(RecordStep::Rename, || {
        directory.rename_noreplace(&aside, name())
    })
    .map_err(at("return"))?;
    synced()?;
    Err(kept)
}

impl OwnerLock {
    /// Admits a start in the boot whose id reads `boot`, or `None` where the host's boot id was not read
    /// (REFUSED-BY-BOOT). A state directory that lists and holds no mark, at the mark's name and at every
    /// process's name of a removal, admits the start. A stale mark is removed, with the directory synced, and
    /// the start is admitted where that removal succeeds: it needs this process's own name free, as every
    /// removal does. A stale entry at a process's name of a removal gives no refusal and stays as it stands.
    ///
    /// # Errors
    ///
    /// With every entry left as it stood and the mark's name not read: [`BootMarkRefusal::Step`] for a state
    /// directory that does not list, and [`BootMarkRefusal::Aside`] for an entry that is not stale at a listed
    /// name of the form a removal sets the mark aside to. It holds that name, in its listed spelling, and the
    /// refusal that judging the entry there gave: `Unread`,
    /// `Current`, `Malformed`, `Unbooted`, or `Step` for an entry that is no regular file, does not read or is
    /// not held by the directory's mount (it stands on another mount, the kernel gives no mount ID for it, or
    /// its mount does not read).
    /// With the mark left as it stood: [`BootMarkRefusal::Unread`] for a mark beside no boot id;
    /// [`BootMarkRefusal::Current`], [`BootMarkRefusal::Malformed`] or [`BootMarkRefusal::Unbooted`] by the
    /// mark's [`MarkedBoot`]; and [`BootMarkRefusal::Step`] for an entry that is no regular file, does not
    /// read or is not held by the directory's mount. For a stale mark, the refusals of its removal:
    /// [`BootMarkRefusal::Displaced`] where the name
    /// links another file than the one read, which stays; [`BootMarkRefusal::Aside`] with this process's
    /// name and `Displaced` where the file read has no link left at the
    /// removal's look at the process's name and a look behind it finds another file at that name, which the
    /// removal leaves as it is; `Aside` with this process's name and a `Step` of the look where each of the removal's bounded
    /// looks behind that one finds the file read once more with no link left; [`BootMarkRefusal::Left`]
    /// with this process's name where the removal's first look at that name, or its unlink of it, finds
    /// that the name links nothing,
    /// around what its look at the mark's name then read (LEFT-THE-NAME), with no return, nothing unlinked
    /// and no
    /// directory sync; `Current` or
    /// `Malformed` where the file, read a
    /// second time at the process's name, is stale no longer, with the entry back at the mark's name; and
    /// `Step` for a step that failed, behind which the stale mark stands at its name, stands at the
    /// process's name or is gone. A look of the removal is such a step: it fails, by an error of invalid data
    /// that names the entry, for an entry that the directory's mount does not hold, as a file mounted over
    /// the name behind the admission's read is. Behind such a look at the mark's name nothing is renamed, and
    /// an entry that the removal's first look at the process's name finds on another mount is never
    /// unlinked: what stands at that name is renamed to the mark's name. Where that first look found the
    /// file read with no link left and a look that follows it at that name fails, the removal ends there,
    /// by `Aside` with this process's name around the look's `Step`,
    /// with nothing renamed back, nothing unlinked and no directory sync, and the removal leaves what stands
    /// at the process's name as it is. Behind a return that
    /// failed the entry at the process's name can be another writer's mark, which
    /// the mark's name no longer links and which the next admission judges there.
    pub fn admit_boot(&self, boot: Option<&str>) -> Result<(), BootMarkRefusal> {
        match self.judged_marks(boot)? {
            Some((file, boot)) => removed(self.directory(), &file, Some(boot)),
            None => Ok(()),
        }
    }

    pub fn unmarked_boot(&self, boot: Option<&str>) -> Result<(), BootMarkRefusal> {
        self.judged_marks(boot).map(drop)
    }

    fn judged_marks<'b>(
        &self,
        boot: Option<&'b str>,
    ) -> Result<Option<(File, &'b str)>, BootMarkRefusal> {
        judged_marks(self.directory(), boot)
    }

    /// Lays a mark that holds `boot`, the running boot's id, and syncs the directory behind it (CREATE-ONLY).
    /// Its caller lays ahead of the first device it takes: a lay that fails removes its own mark where it
    /// can, and a caller that held a device by then would stand with no mark to refuse the boot's later
    /// starts. The file's mode is 0600, set on the file itself ahead of its first byte: the process's mask,
    /// and a default ACL of the directory in the mask's place, take nothing from it, so the mark's owner reads
    /// it in a later boot.
    ///
    /// # Errors
    ///
    /// With nothing linked: [`BootMarkRefusal::Unformed`] for a `boot` that is no boot's id, and
    /// [`BootMarkRefusal::Step`] for a file that could not be created, given its mode, written, synced or
    /// linked. [`BootMarkRefusal::Taken`] where the name links an entry, which stands as it stood. `Step` for
    /// a directory sync that failed behind the link: the lay then removes its own mark and drops that
    /// removal's answer. Where the removal fails too, the mark stands at its name, stands at the process's
    /// name or is gone with its removal not synced, and a mark at either name refuses the boot's later
    /// starts. Behind the directory's sync the lay looks at the name once more and answers with the mark only
    /// where the directory's own entry at the name, on the directory's mount, is the file it laid:
    /// [`BootMarkRefusal::Displaced`] where the name links another file on that mount, which stays;
    /// [`BootMarkRefusal::Unlinked`] where the entry the look pinned is the file the lay laid and that file
    /// has no link left, by an unlink of its last entry or a rename of another file over that entry, behind
    /// the pin or under way at it; and
    /// `Step` where the name links nothing or
    /// the look fails. The look fails, with an error of invalid data that names the entry, for an entry that
    /// the directory's mount does not hold: one on another mount, as a file mounted over the name is, also
    /// where that file is the one the lay laid; one whose mount ID the kernel does not give; and one whose
    /// mount does not read. Behind a look that found the entry on another mount the lay makes no removal, and
    /// the name stays as it stands, with the mounted file and the entry under it. Where the entry under the
    /// mount is the mark the lay laid, that mark refuses the boot's later starts once the mount is gone.
    /// Behind every other refusal of the look, as behind the failed directory sync, the lay removes its own
    /// mark where that still stands. That cleanup is a removal, and each of its looks holds the entry it
    /// reads to the directory's mount as the lay's look does. The comparison reads the directory's mount
    /// first and the entry's behind it: where the directory's read fails or gives no mount ID, the
    /// comparison leaves there and the entry's mount is not read. So where a read of the
    /// comparison fails, or gives no mount ID, at the lay's look and again at the cleanup's look at the
    /// mark's name, the cleanup's look fails as the lay's did and the cleanup ends there: it renamed nothing
    /// and unlinked nothing. The two failures show nothing of which file the name links by then: the mark
    /// the lay linked
    /// refuses the boot's later starts while it still stands at the name. A kernel that gives no mount ID
    /// does not reach that state: the
    /// lock's acquisition compares the lock file's mount with the directory's and fails in that comparison
    /// ([`OwnerLock::acquire`]), ahead of
    /// every lay, so the state takes reads that fail behind the acquisition. Behind a return of the cleanup
    /// that failed the entry at
    /// the process's name can be another writer's mark, which the mark's name no longer links.
    pub fn lay_boot_mark(&self, boot: &str) -> Result<BootMark, BootMarkRefusal> {
        if !formed_boot_id(boot) {
            return Err(BootMarkRefusal::Unformed);
        }
        let directory = self.directory();
        let file = step(RecordStep::Create, || directory.unnamed()).map_err(at("creation"))?;
        file.set_permissions(Permissions::from_mode(0o600))
            .map_err(at("mode"))?;
        StepWriter(&file)
            .write_all(boot.as_bytes())
            .map_err(at("write"))?;
        step(RecordStep::FileSync, || file.sync_all()).map_err(at("sync"))?;
        step(RecordStep::Link, || directory.link(&file, name())).map_err(|error| {
            match error.kind() {
                io::ErrorKind::AlreadyExists => BootMarkRefusal::Taken,
                _ => BootMarkRefusal::Step("link", error),
            }
        })?;
        // The mark stands where the directory is synced and, behind that sync, the directory's own entry at
        // the name, on the directory's mount, is the file laid.
        let stood = Mappings::sync_in(directory)
            .map_err(at("directory sync"))
            .and_then(|()| {
                match step(RecordStep::Probe, || directory.link_placed(name(), &file)) {
                    Ok(PlacedLink::Linked) => Ok(()),
                    Ok(PlacedLink::Unlinked) => Err(BootMarkRefusal::Unlinked),
                    Ok(PlacedLink::Another) => Err(BootMarkRefusal::Displaced),
                    Err(error) => Err(BootMarkRefusal::Step("look", error)),
                }
            });
        match stood {
            Ok(()) => Ok(BootMark(file)),
            Err(refusal) => {
                // Where the look saw the entry on another mount, the lay makes no removal and the name stays
                // as it stands: while that mount stands, a removal's look refuses the entry as this look did.
                if !on_another_mount(&refusal) {
                    let _ = removed(directory, &file, None);
                }
                Err(refusal)
            }
        }
    }

    /// Lifts the mark `laid`, which this lock's holder laid, and syncs the directory behind the removal
    /// (REMOVES-ITS-FILE). Its caller lifts behind a proven stop of every device the process took.
    ///
    /// # Errors
    ///
    /// [`BootMarkRefusal::Displaced`] where the name links another file, which stays;
    /// [`BootMarkRefusal::Aside`] with this process's name and `Displaced` where the laid
    /// file has no link left at the removal's look at the process's name and a look behind it finds another
    /// file at that name, which the removal leaves as it is; `Aside` with this process's name and a `Step` of the look
    /// where each of the removal's bounded looks behind that one finds the laid file once more with no link
    /// left; [`BootMarkRefusal::Left`] with this process's name where the removal's first look at that name,
    /// or its unlink of it,
    /// finds that the name links nothing, around what its look at the mark's name then read
    /// (LEFT-THE-NAME), with
    /// no return, nothing unlinked and no directory sync;
    /// [`BootMarkRefusal::Step`] for a step that failed, behind which the mark stands at its name, stands
    /// at the process's name or is gone. A look of the removal is such a step: it fails, by an error of
    /// invalid data that names the entry, for an entry that the directory's mount does not hold, as a file
    /// mounted over the name is. Behind such a look at the mark's name nothing is renamed, and an entry that
    /// the removal's first look at the process's name finds on another mount is never unlinked: what stands
    /// at that name is renamed to the mark's name. Where that first look found the laid file with no link
    /// left and a look that follows it at that name fails, the removal ends there, by `Aside` with this
    /// process's name around the look's `Step`, with nothing renamed
    /// back, nothing unlinked and no directory sync, and the removal leaves what stands at the process's
    /// name as it is. Behind a
    /// return that failed the entry at the process's name can be another writer's mark,
    /// which the mark's name no longer links.
    pub fn lift_boot_mark(&self, laid: BootMark) -> Result<(), BootMarkRefusal> {
        removed(self.directory(), &laid.0, None)
    }
}

/// `CurrentMark` holds the mark's file, which held the caller's `boot` id when
/// [`OwnerLock::current_boot_mark`] read it.
#[cfg(any(test, kestrike_lab))]
#[derive(Debug)]
pub(crate) struct CurrentMark(File);

#[cfg(any(test, kestrike_lab))]
impl OwnerLock {
    /// Callers can check the mark before acquiring `OwnerLock`. `boot_mark_ahead` returns `true` when the mark
    /// entry at `state` marks the supplied, well-formed `boot` as current. A malformed `boot`, an absent
    /// entry, or a nonmatching mark yields `false` after successful I/O. The entry is opened as an admission
    /// opens it ([`HeldDirectory::regular_placed`]): one that the directory's mount does not hold is no mark
    /// the check reads, whatever the file there holds.
    ///
    /// # Errors
    ///
    /// The check propagates errors opening `state`, errors other than `NotFound` opening the mark entry, and
    /// the entry's read error. The open's error is `InvalidData` with the entry's name for an entry on
    /// another mount than its directory, as a file mounted over the mark's name is, for one whose mount ID
    /// the kernel does not give and for one whose mount does not read.
    pub(crate) fn boot_mark_ahead(state: &std::path::Path, boot: &str) -> io::Result<bool> {
        let file = match HeldDirectory::open(state)?.regular_placed(name(), false) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        };
        let held = held(&file)?;
        Ok(formed_boot_id(boot) && MarkedBoot::of(&held, boot) == MarkedBoot::Current)
    }

    /// `current_boot_mark` returns the mark's file where the entry at the mark's name, opened as an admission
    /// opens it ([`HeldDirectory::regular_placed`]), holds the well-formed `boot`. It returns `None` for
    /// every other entry and for a name that links nothing: an entry that the directory's mount does not
    /// hold is no mark of the boot, whatever the file there holds.
    pub(crate) fn current_boot_mark(&self, boot: &str) -> Option<CurrentMark> {
        let file = self.directory().regular_placed(name(), false).ok()?;
        let held = held(&file).ok()?;
        let current = formed_boot_id(boot) && MarkedBoot::of(&held, boot) == MarkedBoot::Current;
        current.then_some(CurrentMark(file))
    }

    /// `lift_proven_boot_mark` removes `mark` and syncs the directory (REMOVES-ITS-FILE). It consumes
    /// `proof`, the certificate of a quiet controller. It reads `mark` again first and removes the entry only
    /// if the file still holds `boot`.
    ///
    /// # Errors
    ///
    /// [`BootMarkRefusal::Step`] if the second read fails or finds other bytes than `boot`; the mark's entry
    /// is then unchanged. Otherwise the refusals of [`OwnerLock::lift_boot_mark`].
    pub(crate) fn lift_proven_boot_mark(
        &self,
        mark: CurrentMark,
        boot: &str,
        proof: crate::storage::device::QuietProven,
    ) -> Result<(), BootMarkRefusal> {
        let _ = proof;
        let held = held(&mark.0).map_err(at("second read"))?;
        if MarkedBoot::of(&held, boot) != MarkedBoot::Current {
            let other = "the mark holds the running boot's id no longer";
            return Err(BootMarkRefusal::Step(
                "second read",
                io::Error::other(other),
            ));
        }
        removed(self.directory(), &mark.0, None)
    }
}
