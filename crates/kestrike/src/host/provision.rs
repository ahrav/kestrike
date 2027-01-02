//! A lab host's provision: the principal key file, the host key and an assignment the host signs itself, which
//! the lab build's `init` writes once a host for the configuration it is given, and the admission of that
//! configuration's places, behind which the lab build's `reset` empties the volume's records. The module
//! compiles for tests
//! and under the lab cfg alone, and [`lab_provision`], under the lab cfg alone, is the one way a binary reaches
//! it. The provision reads the configuration and never writes it.
//!
//! Invariants:
//!
//! - PLACES-BEFORE-LOCK: [`Provision::admitted`] writes nothing and takes no lock. It refuses a configuration
//!   whose own path or whose `keys` path names a staging name or a displaced name of the record writer,
//!   a name that ends in its staging suffix or in its displaced suffix in any ASCII case, in whatever
//!   directory, an entry of the owner's
//!   state directory ([`entry`]) in any ASCII case, or any name of the state directory that is not plain
//!   ASCII or ends in a period or a space, whether an entry of the owner's spells so or not, and the same
//!   names in every other directory that holds the owner lock's file, an entry under the lock's name,
//!   which is another configuration's state
//!   directory, where that configuration's owner and its supervisor write those entries, and a path at or
//!   below such a directory's store directory, which that configuration's reset empties; the lock's own
//!   name, in any ASCII case, in every directory but the state directory, where it is an entry of the
//!   owner's, since a file under it would tell its own directory as a state directory; in the host's
//!   device lock directory, a name that the owners' budget table takes for an entry or for a file beside
//!   one (`OwnerBudgets::scans` of the bind module, the table's own rule of names), since a start's scan
//!   of the table unlinks such an entry once it reads its owner as ended; one that stands
//!   at or below the store directory, whose every regular file a
//!   reset removes, and one that reaches either file through a directory another user can write
//!   or through a path at or below a `proc` file system, where a link names a process's own view, or whose
//!   last component is a link, which the loader does not follow and whose target's directory no walk
//!   judged; and a key file's name that its directory cannot hold with the staging suffix behind it, looked
//!   up through a descriptor of that directory as the key file's write stages it: the two
//!   paths then name one file each for the writer and for every start, and a reset removes neither, while the
//!   paths stay as they were admitted. The places are judged once, here: the admission holds the state
//!   directory and, where one stands, the store directory by a descriptor each, and a reset compares the
//!   directory under the store's name with the held one ahead of its first removal: where a store directory
//!   stood at the admission, a reset that finds another one under the name removes nothing. While the
//!   descriptor stands, the admitted store directory's device and inode numbers are given to no other
//!   directory, so one made under the name behind the admitted one's removal is another one, whatever
//!   numbers a file system would hand out again. The comparison reads the
//!   name once, and the removals open it again; a store directory made where none stood at the admission
//!   passes it, and was judged against no place. A move of the configuration or
//!   of the store directory between the comparison and the removals,
//!   behind the admission, which the same user or root can make, is not seen. The key file's directory is
//!   held from its walk on, by the descriptor through which the walk judged it ([`judged`]): the admission
//!   looks the staging name up through it, the provision looks the key file up, loads, creates and syncs it
//!   through it, so a link on the `keys` path that names another
//!   directory behind the walk sends nothing of `init` into a directory no check judged. A start
//!   resolves the path again, by the loader's own rules, so a reset holds the key file twice, through that
//!   descriptor and by the `keys` path as it reads when the reset opens it, and refuses on a path it
//!   cannot open, other than one that names no file ([`Provision::kept`]). The state directory has no
//!   case folding: a lookup there matches a name byte for byte, which no code checks. Of an owner's entry the
//!   refusal of names tells the spellings by
//!   ASCII case and by such an ending and no more, a guard beyond that premise: a file system that gives a
//!   plain name a second spelling by
//!   another rule, a short alias among them, is outside what the refusal tells and can resolve an admitted
//!   name to an entry of the
//!   owner's. A reset does not rest on spelling for the two files it keeps: it compares each entry it is
//!   about to remove, in the store directory and among the local records, with the configuration and the key
//!   file by device and inode, and removes nothing where an entry is one of them under another name, in a
//!   store directory made behind the admission as in one that stood at it. What stays assumed, and checked
//!   by no code, is a state directory on a file system with no such rule for a file that does not stand at
//!   the reset: a key file `init` has yet to write has no numbers to compare. It reads
//!   each entry the resolution of the three paths runs through, a link's target among them, and refuses one
//!   that stands in the state directory under a name the commands remove, in the store directory, or under
//!   the key file's staging name beside the key file, or under such a name in another state directory
//!   ([`removed_entry`]), so neither command removes an entry its own paths run through. The walk holds a
//!   name to those places whether an entry stands under it or its writer has removed it, and takes a name
//!   that links nothing for a path's end only where no component follows it: a path through a missing
//!   name is refused as one that cannot be read. A displaced name
//!   is reserved there as a staging name is, in the own state directory and in another one, whether a
//!   record of that name stands or not: a path through a directory under one is refused, though no command
//!   removes that directory. Another
//!   configuration's state directory is told by the owner lock's file, which the admission reads at this
//!   configuration's own commands, each of which is one admission, and it reserves nothing: it takes no
//!   lock of that directory and leaves no mark there, and that configuration's owner reads nothing of what
//!   this one admitted. So a directory that becomes another owner's state directory during a command of
//!   this configuration or behind it is not seen, and neither is a state directory in which no lock file
//!   was made yet: a bind that makes the lock's file where none stands sweeps the staging names of its
//!   directory and looks at its mappings entry, and nothing it reads tells it of a path this configuration
//!   admitted. A key file admitted under a name that owner or its supervisor writes can then be replaced
//!   ahead of this configuration's next command, which is the first to refuse the place. Two places the
//!   admission does not see as they stand. Another configuration's store directory is told by its name
//!   beside that configuration's lock file, where the own one is told by identity: a mount that shows that
//!   store directory under another name shows neither the name nor the lock's file, a file under it is
//!   admitted, and that configuration's reset removes it. And the lock's own name is refused by its ASCII
//!   case variants, while the premise of no case folding is the state directory's alone: in a keys
//!   directory apart from it that folds names beyond ASCII, a name the directory reads as the lock's is
//!   admitted while no entry stands under the lock's name, `init` writes the key file there, and each later
//!   command
//!   finds that file under the lock's name and refuses the unchanged configuration as standing in another
//!   owner's state directory; nothing is lost, and the key file under another name, with the `keys` line
//!   changed to it, is admitted again. The lock's file
//!   is looked up through a descriptor of its
//!   directory, so a path's limit hides none whose directory's own path fits it, and a look that fails
//!   otherwise than by finding nothing refuses the place.
//! - REMOVES-RECORDS-ALONE: before its first write, [`Provision::prepared`] runs the owners' staging sweep
//!   ([`sweep`]) for the host key and the assignment, through the owner lock's descriptor of the state
//!   directory. The sweep pins the entry at a staging name once. It unlinks the entry only while the name
//!   still links the pinned file, and only when that file is a regular file of the calling thread's user with
//!   one hard link and either empty or whole contents. A whole host key is 32 bytes. A whole assignment
//!   verifies under the installed host key. The sweep syncs the directory after the unlink. The sweep keeps
//!   every other entry at those names, including another spelling of a staging name and a file owned by
//!   another user than the calling thread's, and the provision returns `Staged`. The owner lock covers the
//!   state directory. For an absent key file, the provision preserves any entry at its staging name and returns
//!   `Staged` when it finds one. The provision returns `Unremoved` if
//!   the sweep fails to list the directory, obtain the thread or overflow UID, open or read an entry, unlink
//!   it, or sync the directory. A reset requires every targeted local record to be a regular file before its
//!   first removal.
//! - ONLY-WHEN-ABSENT: [`Provision::published`] writes a file only where its name links nothing, the two files of
//!   the state directory under the owner lock, and replaces no file, so a second run changes no byte. The
//!   publication holds the rule itself: each file is published by the record writer's create-only form, a
//!   rename that leaves a standing entry, so a name that an entry took between the look and the publication,
//!   under the lock or outside it, ends the provision there (`Taken`): that entry stands byte for byte as it
//!   stood, the write unlinks its own staging file where the staging name still links it, nothing is written
//!   behind it, and the provision neither loads that
//!   entry nor goes on with it. On a file system that refuses that rename the write ends with the rename's
//!   error and no replacing rename follows. It
//!   creates no directory. The lock it writes under is the lock of the state directory whose places were
//!   admitted; under another directory's lock it writes nothing.
//! - KEPT-LOADS: a file that stands is kept only where a start accepts it. Ahead of the first write the key
//!   source loads a key file that stands, for the configuration's clients and its PUT grant, and the host key
//!   that stands verifies an assignment that stands, which the admission a start runs over it
//!   (`failover::admission::admit`) then takes for this host's instance, the volume and the reach of its
//!   mappings and the zone its caller read: its instance, its volume, its deletion observation and its
//!   zone; where either refuses, the provision ends there, names the
//!   file with the loader's own refusal and writes nothing, so a run that ends with every file written or kept
//!   left three files a start loads.
//! - ONE-WRITER: each file goes through the bind module's record writer. The writer opens an unnamed file
//!   in the destination directory, writes and syncs it, links it under its staging name, sets it to mode
//!   0600 through a descriptor of that entry, renames it into place only if the destination name is
//!   unoccupied, and syncs the directory after the rename. The writer writes the principal key file first.
//! - WHAT-STANDS: a write that failed is reported by what its name links behind it. A name that links nothing is
//!   a file not written. A name that links a file is a file that stands behind a failed write, and whose it is
//!   the provision does not know: the write may have failed behind its rename, at the directory's sync, with
//!   its own file under the name and that publication unproven, or ahead of its rename, with a file another
//!   writer placed under the name meanwhile and nothing of this run's published. The record writer's
//!   create-only forms return one error for both and no word on whether their rename completed, so the line
//!   says what holds for both: a file stands, this run's write failed and may have published nothing, and
//!   the file is compared before any removal. It is reported neither as absent nor as this run's
//!   publication. A name whose look fails otherwise than by finding nothing is reported as unread,
//!   and not as absent either. A run that keeps a file syncs that file's
//!   directory, which covers a sync that an earlier run did not reach. It proves no publication whose own sync
//!   reported a failure, since what that write-back lost may be gone from the cache: a file of a failed run's
//!   own is proven only by a new write behind its removal, with an assignment signed under such a host key,
//!   and a removal is for a file its operator has compared and knows to be that run's.
//!   A file that a run only kept, and whose directory's
//!   sync failed in that run, is reported apart (`Unsynced`): it stands as it stood, and that failure is no
//!   ground to remove it, since the provision writes no kept file again as it was: a kept key file may hold
//!   other keys than the lab's, and a new host key is another identity. Where an earlier run reported a
//!   failed write under the same file's name, that run's line stands beside it.
//! - PROVISION-LOADS: the key file's bytes are ones the key source's rules accepted for the configuration's
//!   clients and its PUT grant, ahead of the lock; the assignment's bytes are the signer's, which verifies what
//!   it signed.
//! - EACH-OWNER: where the configuration names several owners, one provision signs for the root and for each
//!   `owner.<k>` below it. It takes the root's lock and then each owner's, in the owners' order, holds them all to its
//!   end and makes every check of every directory ahead of its first write, so a refusal writes no file. The root's
//!   files are written first and then each owner's, and the first failed write ends the provision. Each assignment that
//!   stands is whole and names its own range by then, and a further run writes what is absent.
//! - RANGE-BY-NAME: the assignment of owner k names the volume of the entry that a start lends that owner's lock
//!   ([`range_entry`]) and shard k + 1. One that stands for another instance, drive, count of owners or owner is
//!   refused with what it names and what the run signs for.
//! - ONE-HOST-KEY: each owner's directory holds the root's host key, and another key that stands there is refused.
//! - KEY-AHEAD: `init` with `none` is the provision of a host that binds no volume, as a standby is ahead of
//!   its attach. [`Provision::keyed`] writes the principal key file and then the host key, each only where
//!   absent and each as the invariants above hold a write, and signs no assignment, so the volume of an
//!   assignment stays the mappings' word. Ahead of its first write and under the owner lock it holds the
//!   record of the state directory to be absent, by its read and by a look at its name, or to be this host's
//!   from this boot with no volume bound; the state directory to be no owner's below a drive's record; and
//!   the assignment's name to link nothing. A record that binds a volume, one that does not read or is of
//!   another instance or boot, and an assignment that stands, whatever it names, each end it with nothing
//!   written: a host with an assignment holds a volume or held one. A host key that stands is kept and never
//!   drawn again, here and in the provision that signs once the mappings name a volume, so that provision
//!   signs under the key this one laid. A configuration that names several owners is refused. A host key
//!   with no assignment starts no owner: each start reads the assignment beside it and ends there.
//!
//! The keys the provision writes are lab constants, [`lab_key`] of each principal: a key file the provision
//! wrote holds no secret, and a cell may carry it to a client. A key file that stood and was kept is its
//! writer's: the key source loaded it for the configuration's clients, it may hold other keys than the lab's,
//! and nothing here says that it may leave the host.
//!
//! The writer's rule for a later change, which the provision never makes: a change of the keys is a whole new
//! key file under a name no configuration has named, synced with its directory, and then one replacement of the
//! configuration whose `keys` line names the new file, a synced file renamed into place with its directory
//! synced (READ-ONCE of [`super::keys`]). The earlier key file stays until every process that started before
//! the replacement has ended and the directory sync behind the replacement has succeeded; until then both key
//! files stand. The configuration, each key file and the directories that lead to them stand on storage that
//! outlasts a boot and honours a sync.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::config::{Config, OWNERS, user};
use super::keys::{KeysError, PrincipalKeys};
use super::plan::range_entry;
use crate::bind::supervise::page::DIRECTORY_NAME as PAGE_NAME;
use crate::bind::supervise::{
    KILL_NAME, OPEN_NAME, RECORD_NAME, REPORT_NAME, emptied_in_place, reset_files,
};
use crate::bind::{
    ASSIGNMENT_NAME, AUTHORITY_NAME, BOOT_MARK_NAME, DEVICE_LOCKS, DISPLACED_SUFFIX, Family,
    HOST_KEY_NAME, HeldDirectory, Host, KeptStaging, LOCK_NAME, MAPPINGS_NAME, Mappings,
    MappingsError, NvmeBinding, OwnerBudgets, OwnerLock, REFUSAL_PREFIX, STAGING_SUFFIX, Taken,
    Trusted, UNCONFIRMED_PREFIX, Unlent, check_record_name, drive_above, identity_reach,
    private_canonical_outside_proc, sweep,
};
use crate::entropy::EntropyError;
use crate::failover::admission::{AdmissionError, admit};
use crate::failover::assignment::{ASSIGNMENT_BYTES, Assignment, AssignmentError, Content, verify};
use crate::failover::identity::{Generation, Incarnation, Split};
use crate::failover::records::Reach;
use crate::net::KEY_LEN;
use crate::soak::store::{STORE_DIR, emptied_with};

/// The label [`lab_key`] hashes ahead of the principal.
const KEY_LABEL: &[u8] = b"kestrike-lab-principal-key-v1";

/// The fields of a lab assignment beside its instance and its volume, each a constant.
const ISSUER: &str = "kestrike-lab";
const LAB: &str = "lab";
/// The end of the line of a provision of several owners.
const SEVERAL: &str = "no shipped build starts several owners";
const ID: [u8; 16] = *b"kestrike-lab-own";

/// The lab key of `principal`: SHA-256 over [`KEY_LABEL`] and the principal's four little-endian bytes. It is a
/// constant of the principal's number and no secret.
fn lab_key(principal: u32) -> [u8; KEY_LEN] {
    let mut digest = Sha256::new();
    digest.update(KEY_LABEL);
    digest.update(principal.to_le_bytes());
    digest.finalize().into()
}

/// Which of a configuration's two files a refusal names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Configuration,
    Keys,
}

impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Configuration => "the configuration",
            Self::Keys => "the principal key file",
        })
    }
}

/// Why the provision refused a configuration, ahead of the owner lock and of any write.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Unplaced {
    /// The caller's user or the mount table's `proc` mounts cannot be read.
    Host,
    /// The state directory fails the walk: the first path the walk refused.
    State(PathBuf),
    /// The path is not absolute, names no file, or continues past its file's name, as a path that ends in a
    /// separator does: the record writer writes no file under such a path.
    Path(Place),
    /// The file's name is a staging name of the record writer, which a record write removes, or a displaced
    /// name of the record writer, which a record write uses beside a record's name: both in any directory.
    Staging(Place),
    /// A directory above the file fails the walk: the first path that another user can write or retarget, that
    /// cannot be read, that is no directory, or that stands at or below a `proc` file system; or the file's
    /// own path, where a `proc` file system is mounted at the file's name itself, or where its resolution
    /// cannot be read, as one that runs through a name that links nothing with a component behind it.
    Above(Place, PathBuf),
    /// The path runs through an entry that `init` or `reset` removes, a link or not: an entry of the state
    /// directory under a name the owner uses there or under a staging name, or an entry of the store
    /// directory. In another configuration's state directory it is an entry under such a name. An entry under
    /// a displaced name of the record writer is refused with them in both directories: the name is reserved
    /// whether a record of that name stands or not, and no command removes the entry. A path through such a
    /// name is refused where nothing stands under the name as well.
    Through(Place, PathBuf),
    /// The path's last component is a link, which the loader does not follow: the path names no file a start
    /// reads, whatever the link names.
    Link(Place, PathBuf),
    /// The file's staging name, its name with the record writer's suffix, cannot be looked up in the file's
    /// directory, with the look's error: a name the directory's file system cannot hold with the suffix
    /// behind it is one no record write stages a file under.
    Unstaged(Place, String),
    /// The file stands in the state directory under a name the owner uses there.
    Entry(Place),
    /// The file stands in the state directory under a name that is not plain ASCII or that ends in a period
    /// or a space, which a directory that folds names by case or drops such an ending could resolve to an
    /// entry the owner uses there.
    Spelling(Place),
    /// The file stands in another configuration's state directory, a directory that holds an entry
    /// under the owner lock's name, under a name that [`Unplaced::Entry`] or [`Unplaced::Spelling`] refuses
    /// in the configuration's own: that directory's owner and its supervisor write the owner's entries
    /// there. Or it stands at or below that directory's store directory, whose files that configuration's
    /// reset removes.
    Elsewhere(Place),
    /// The file's name is the owner lock's name, in any ASCII case, outside the configuration's own state
    /// directory, whether an entry stands under it or not. An entry under that name tells a state
    /// directory, so a file admitted under it would make its own directory read as one, to this
    /// configuration's next admission and to every other configuration's. A key file that stands under
    /// the name is refused with one that does not, and is admitted under another name.
    LockName(Place),
    /// The file stands at or below the store directory, whose every regular file a reset removes.
    Store(Place),
    /// The file stands in the host's device lock directory under a name that the owners' budget table takes
    /// for an entry or for a file beside one (`OwnerBudgets::scans` of the bind module): a start's scan of
    /// the table unlinks such an entry once it reads its owner as ended, whatever wrote it.
    Budget(Place),
    /// The key source refused the keys of the configuration's clients under its PUT grant.
    Keys(KeysError),
}

impl fmt::Display for Unplaced {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Host => f.write_str("the caller's user or the mount table cannot be read"),
            Self::State(path) => write!(f, "the state directory is refused at {}", path.display()),
            Self::Path(place) => write!(
                f,
                "the path of {place} is not absolute, names no file or continues past its file's name"
            ),
            Self::Staging(place) => {
                write!(
                    f,
                    "the name of {place} ends in {STAGING_SUFFIX:?} or {DISPLACED_SUFFIX:?}, in some ASCII case, which the record writer reserves for its own entries"
                )
            }
            Self::Above(place, path) => {
                write!(f, "the path of {place} is refused at {}", path.display())
            }
            Self::Through(place, entry) => write!(
                f,
                "the path of {place} runs through {}, an entry under a name reserved for an owner's entries or a record write's, or an entry of the store directory, where a record write or a reset removes entries",
                entry.display()
            ),
            Self::Link(place, link) => write!(
                f,
                "the path of {place} ends in a link at {}, which no start follows",
                link.display()
            ),
            Self::Unstaged(place, error) => write!(
                f,
                "the staging name of {place}, its name with {STAGING_SUFFIX:?} behind it, cannot be looked up in its directory ({error}), so no record write stages a file under it"
            ),
            Self::Entry(place) => {
                write!(
                    f,
                    "the name of {place} is an entry of the owner's state directory"
                )
            }
            Self::Store(place) => {
                write!(
                    f,
                    "the path of {place} is at or below the store directory, whose files a reset removes"
                )
            }
            Self::Budget(place) => {
                write!(
                    f,
                    "the name of {place} in the device lock directory is one the owners' budget table takes for an entry or for a file beside one, and the table's scan removes such an entry once its owner has ended"
                )
            }
            Self::Spelling(place) => {
                write!(
                    f,
                    "the name of {place} in the state directory is not plain ASCII or ends in a period or a space, and a directory that folds names could read it as an entry of the owner's"
                )
            }
            Self::Elsewhere(place) => {
                write!(
                    f,
                    "the directory of {place} holds an entry under the owner lock's name, {LOCK_NAME:?}, which tells another owner's state directory, and the file's name is one that owner uses there or one that is not plain ASCII or ends in a period or a space; or the path of {place} stands at or below the store directory beside such an entry"
                )
            }
            Self::LockName(place) => {
                write!(
                    f,
                    "the name of {place} is the owner lock's name, {LOCK_NAME:?}, which tells a state directory wherever an entry stands under it, so no file of a configuration carries it"
                )
            }
            Self::Keys(refusal) => write!(f, "the clients' keys are refused: {refusal:?}"),
        }
    }
}

/// Whether `name` is an entry the owner uses in its state directory, in any ASCII case: the owner lock's file,
/// the host key, the assignment, the authority record, the mappings, the store directory, the supervisor's
/// record, the open file, the report file of a supervised host, the kill file, the directory of the page
/// exchange, or by its prefix a retained
/// record, the mark of the boot or an entry that a removal of the mark set aside. The two record files of the
/// supervisor and the report file stand under the names the supervisor's shell gives them
/// (`bind::supervise`): a reset empties the two record files in place and leaves the report file, which the
/// supervisor's agent replaces at each seal. The kill file stands under the name the lab exercise's kill
/// replaces it by, and a reset leaves it. The page exchange's directory stands under the name
/// its module gives it (`bind::supervise::page`): a reset leaves it, and a serving owner removes its requests
/// and answers at its start. A record's staging name is refused ahead of this, wherever its
/// file stands.
fn entry(name: &OsStr) -> bool {
    let name = name.as_bytes();
    let own = [
        LOCK_NAME,
        HOST_KEY_NAME,
        ASSIGNMENT_NAME,
        AUTHORITY_NAME,
        MAPPINGS_NAME,
        STORE_DIR,
        RECORD_NAME,
        OPEN_NAME,
        REPORT_NAME,
        KILL_NAME,
        PAGE_NAME,
    ];
    let opens = |prefix: &&str| {
        (name.get(..prefix.len())).is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
    };
    own.iter()
        .any(|entry| name.eq_ignore_ascii_case(entry.as_bytes()))
        || [REFUSAL_PREFIX, UNCONFIRMED_PREFIX, BOOT_MARK_NAME]
            .iter()
            .any(opens)
}

/// A directory's or a file's identity: its device and its inode, whatever spelling reached it.
type Identity = (u64, u64);

/// The identity of the directory or the file at `path`, links followed.
fn identity(path: &Path) -> io::Result<Identity> {
    std::fs::metadata(path).map(|meta| (meta.dev(), meta.ino()))
}

/// The directory at `dir`, held, with the identity of the held directory, so a look through the descriptor
/// reads the directory the identity names.
fn held(dir: &Path) -> io::Result<(HeldDirectory, Identity)> {
    let held = HeldDirectory::open(dir)?;
    let meta = held.metadata()?;
    Ok((held, (meta.dev(), meta.ino())))
}

/// The walk of the state-directory rule over `dir`, outside the `proc` file systems, as
/// `private_canonical_outside_proc` makes it, with the directory it judged: the directory's canonical path
/// and a duplicate of the walk's own descriptor of it. What a caller looks up, creates and syncs through
/// that descriptor is in the directory the walk judged, whatever its path names behind the walk.
///
/// # Errors
///
/// The first path the walk refused, and the canonical path where the walk's last entry is no directory.
fn judged(dir: &Path, user: u32) -> Result<(PathBuf, HeldDirectory), PathBuf> {
    let trusted = Trusted::read(user).map_err(|_| dir.to_owned())?;
    let walked = trusted.judged_outside_proc(dir);
    let (path, walked) = walked.map_err(|refused| refused.path)?;
    match HeldDirectory::duplicate(walked.as_fd()) {
        Ok(held) => Ok((path, held)),
        Err(_) => Err(path),
    }
}

/// Whether `dir` holds the owner lock's file, which tells a configuration's state directory: an entry of any
/// kind under the lock's name, looked up through the held descriptor with no link followed. A directory, a
/// link and what a mount over the name shows tell one as a regular file does. The look names no path, so
/// a directory whose own path fits a path's limit is read whatever the lock's name adds to that path.
///
/// # Errors
///
/// The error of a look that failed otherwise than by finding nothing. Such a look says nothing of whether a
/// lock's file stands, so each caller refuses its place on it.
fn locked(dir: &HeldDirectory) -> io::Result<bool> {
    match dir.link_metadata(OsStr::new(LOCK_NAME)) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Whether `name` is one a file of the state directory may not stand under: a name that is not plain ASCII or
/// ends in a period or a space, which a directory that folds names could read as an entry of the owner's, an
/// entry of the owner's ([`entry`]), or a staging name or a displaced name of the record writer in any
/// ASCII case (`check_record_name`), whether a record of that name stands or not.
fn reserved(name: &OsStr) -> bool {
    let spelled = name.as_bytes();
    let plain = spelled.is_ascii() && !spelled.ends_with(b".") && !spelled.ends_with(b" ");
    !plain || entry(name) || check_record_name(name).is_err()
}

/// What the admission holds each entry of a path to: the identities of the state directory and of the store
/// directory, `None` where no store directory stands, the key file's staging name with the identity of
/// the key file's directory as the `keys` path spells it, `None` where that directory cannot be read, in
/// which case the admission's open of the directory by that spelling refuses the key file's path,
/// and the path of the host's device lock directory, in which the owners' budget table stands.
struct Places {
    state: Identity,
    store: Option<Identity>,
    staged: Option<(Identity, OsString)>,
    locks: PathBuf,
}

/// The first entry the resolution of `path` reads that `init` or `reset` removes, a link or not: an entry of
/// the state directory under a reserved name ([`reserved`]), the local records a reset unlinks and
/// the staging names a record write unlinks among them, an entry of the store directory, whose
/// every regular file a reset removes, or the entry under the key file's staging name beside the key file,
/// in any ASCII case. A path that runs through such an entry is
/// one the commands would
/// break themselves. The walk reads each entry in its own directory with no link followed and follows a
/// link by its own text, so the entries of a link's target are read as well, the file a last link names
/// among them. A name is held to the reserved names ahead of the look at its entry, so a path through a
/// reserved name is returned whether an entry stands under the name or its writer has removed it. A name
/// that links nothing ends the walk with no entry only where no component is left behind it: it is then
/// the file to write.
/// An entry under a reserved name in another directory that holds the owner lock's file is returned too.
/// An entry under a displaced name is returned as one under a staging name is, though no command removes it:
/// the name is reserved for the record writer.
///
/// # Errors
///
/// The error of a look, `NotFound` for a name that links nothing with a component left behind it among
/// them, of a link's read, of a directory's open or identity or of the look for the owner
/// lock's file ([`locked`]), and `InvalidInput` behind forty links.
fn removed_entry(path: &Path, places: &Places) -> io::Result<Option<PathBuf>> {
    let parts = |path: &Path| -> Vec<OsString> {
        let parts = path.components().rev();
        parts.map(|part| part.as_os_str().to_owned()).collect()
    };
    let (mut pending, mut at, mut links) = (parts(path), PathBuf::new(), 0);
    while let Some(part) = pending.pop() {
        if part == ".." {
            at.pop();
            continue;
        }
        // The directory's own name, which a link's text may hold, is no entry of it.
        if part == "." {
            continue;
        }
        let next = at.join(&part);
        // The root stands in no directory.
        if !at.as_os_str().is_empty() {
            let (above, within) = held(&at)?;
            let staged = |(above, name): &(Identity, OsString)| {
                within == *above && part.eq_ignore_ascii_case(name)
            };
            if (reserved(&part) && (within == places.state || locked(&above)?))
                || Some(within) == places.store
                || places.staged.as_ref().is_some_and(staged)
            {
                return Ok(Some(next));
            }
        }
        let looked = match std::fs::symlink_metadata(&next) {
            Ok(looked) => looked,
            Err(error) if error.kind() == io::ErrorKind::NotFound && pending.is_empty() => {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        if !looked.file_type().is_symlink() {
            at = next;
            continue;
        }
        links += 1;
        if links > 40 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let target = std::fs::read_link(&next)?;
        if target.is_absolute() {
            at = PathBuf::new();
        }
        pending.extend(parts(&target));
    }
    Ok(None)
}

/// PLACES-BEFORE-LOCK for one of the two paths, against the identities of the state directory and of the
/// store directory, `None` where no store directory stands. The file's directory is held to both by identity,
/// so another mount or another case of either is the same directory, and a directory whose identity cannot
/// be read is refused and never taken for another directory. In the state directory, and in every other
/// directory that holds the owner lock's file, which is another configuration's state directory, a name is
/// held to plain
/// ASCII with no period or space at its end, so the names [`entry`] refuses cover the ASCII case variants of
/// the owner's entries and their spellings with such an ending, and no more: a directory that gives a name a
/// second spelling by another rule, as one that keeps short aliases of long names or folds beyond ASCII does,
/// can resolve an admitted name to an entry of the owner's, and the rule does not see it. A reset tells such
/// a second name of a file that stands, by the file's device and inode numbers, ahead of its first removal
/// ([`emptied_with`]); for a file that does not stand yet the state
/// directory stands on a file system with no such rule, and no code checks that. The path is split as the record
/// writer splits it, the file's directory is held to a directory, and the file's own path to no mount of a
/// `proc` file system and, behind the read of its resolution, to no link: the loader follows no final link,
/// and the walk judged the directory the link stands in and not the one its target does. The store
/// directory's identity is the one the admission read ahead of this walk: a
/// store directory that an owner's open makes between that read and this walk is not compared here. A reset
/// holds each entry of the store directory it empties against both files by identity, whenever that
/// directory was made.
/// Another configuration's store directory is told by its name beside that configuration's lock file. The
/// lock's own name, in any ASCII case, is refused in every directory but the state directory, where it is an
/// entry of the owner's: an entry under it tells a state directory, so a file admitted under it would
/// tell its own directory as one. The look for another configuration's lock file is made only for a name
/// that its answer can refuse.
///
/// Returns the file's directory, held by the descriptor through which the walk judged it ([`judged`]).
fn placed(
    place: Place,
    path: &Path,
    places: &Places,
    user: u32,
    procs: &[PathBuf],
) -> Result<HeldDirectory, Unplaced> {
    let (state, store) = (places.state, places.store);
    // The path is split as the record writer splits it, so a path that continues past its file's name, which
    // the writer refuses, is refused here, for the command that writes and for the one that does not.
    let (above, name) = match HeldDirectory::split(path) {
        Ok((above, name)) if path.is_absolute() => (above, name),
        _ => return Err(Unplaced::Path(place)),
    };
    if check_record_name(name).is_err() {
        return Err(Unplaced::Staging(place));
    }
    // The walk takes a file of the user's as its last component. The record writer opens that component as
    // a directory, so a file there holds no file to write. The directory is held from the walk on, by the
    // walk's own descriptor: what is read of it below, and what the caller reads and writes through it, is
    // of the directory the walk judged.
    let (above, parent) = judged(above, user).map_err(|refused| Unplaced::Above(place, refused))?;
    // The walk held each directory above the file outside the `proc` file systems. The file's own name is
    // held to the same: a process's view mounted at the name itself is a mount point the walk never read.
    let leaf = above.join(name);
    if procs.iter().any(|mount| leaf.starts_with(mount)) {
        return Err(Unplaced::Above(place, leaf));
    }
    let unread = |dir: &Path| Unplaced::Above(place, dir.to_path_buf());
    let read = |dir: &Path| identity(dir).map_err(|_| unread(dir));
    // An entry under the lock's name tells a state directory, so a file of the configuration under
    // that name outside its own state directory would tell its own directory as one.
    let within = parent.metadata().map_err(|_| unread(&above))?;
    let within = (within.dev(), within.ino());
    let own = within == state;
    if !own && name.eq_ignore_ascii_case(LOCK_NAME) {
        return Err(Unplaced::LockName(place));
    }
    // A start's scan of the owners' budget table unlinks an entry of the device lock directory that it
    // reads as an ended owner's, under each name the table's rule takes, so a file of the configuration
    // under such a name there would go with the next start. The look at that directory is made for such
    // a name alone. A directory that does not stand holds no file, and one whose identity cannot be read
    // refuses the place.
    if OwnerBudgets::scans(name.as_bytes()) {
        match identity(&places.locks) {
            Ok(locks) if locks == within => return Err(Unplaced::Budget(place)),
            Ok(_) => {}
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(unread(&places.locks)),
        }
    }
    // An owner and its supervisor write the owner's entries in its state directory, this configuration's or
    // another one's, which the owner lock's file tells. The look for that file is made for a name its answer
    // can refuse and for no other, through the descriptor the directory's identity was read through, and a
    // look that cannot tell refuses the place.
    let spelled = name.as_bytes();
    let plain = spelled.is_ascii() && !spelled.ends_with(b".") && !spelled.ends_with(b" ");
    if !plain || entry(name) {
        if !own && locked(&parent).map_err(|_| unread(&above))? {
            return Err(Unplaced::Elsewhere(place));
        }
        if own {
            return Err(if plain {
                Unplaced::Entry(place)
            } else {
                Unplaced::Spelling(place)
            });
        }
    }
    if let Some(store) = store {
        for dir in above.ancestors() {
            if read(dir)? == store {
                return Err(Unplaced::Store(place));
            }
        }
    }
    // Another configuration's reset removes the files of its store directory, which stands under the store's
    // name, in any ASCII case, in a directory that holds the owner lock's file.
    for dir in above.ancestors() {
        let named = (dir.file_name()).is_some_and(|name| name.eq_ignore_ascii_case(STORE_DIR));
        let Some(holds) = dir.parent().filter(|_| named) else {
            continue;
        };
        let (holder, within) = held(holds).map_err(|_| unread(holds))?;
        if within != state && locked(&holder).map_err(|_| unread(holds))? {
            return Err(Unplaced::Elsewhere(place));
        }
    }
    // The path as it is written is held above. Its resolution is read last, so a path that names such a
    // place itself keeps the refusal that says which.
    match removed_entry(path, places) {
        Ok(None) => {}
        Ok(Some(entry)) => return Err(Unplaced::Through(place, entry)),
        Err(_) => return Err(Unplaced::Above(place, path.to_path_buf())),
    }
    // The loader opens the file with no final link followed, so a path whose last component is a link names
    // no file a start reads, and the walk above judged the link's own directory and not its target's: a link
    // that names nothing is refused with one that names a file. A name that links nothing is a file to write.
    // The look is made through the judged directory.
    match parent.link_metadata(name) {
        Ok(entry) if entry.file_type().is_symlink() => Err(Unplaced::Link(place, leaf)),
        Ok(_) => Ok(parent),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(parent),
        Err(_) => Err(Unplaced::Above(place, leaf)),
    }
}

/// One of the three files the provision writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum File {
    Keys,
    HostKey,
    Assignment,
}

/// The three files in the order the provision writes them, which is the order of each array of them.
const FILES: [File; 3] = [File::Keys, File::HostKey, File::Assignment];

impl fmt::Display for File {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Keys => "the principal key file",
            Self::HostKey => "the host key",
            Self::Assignment => "the assignment",
        })
    }
}

/// Why a provision under the owner lock ended short. The variants ahead of `Taken` stand ahead of the first
/// write. `Taken` is a publication that found its name taken, and each variant behind it carries the text of
/// the error its write or its sync returned, the last also the text of the look's error behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Unprovisioned {
    /// The lock is of another directory than the state directory whose places were admitted, by the identity
    /// the admission read, or the lock's directory cannot be read.
    Lock,
    /// The store directory under the lock is another than the one the places were admitted against, or it
    /// cannot be read: a reset removes nothing.
    Store,
    /// The owner lock's check of its state directory refused.
    Directory(AdmissionError),
    /// The mappings cannot be read, are a file that another user than the state directory's owner or root
    /// owns or that group or others can write, or record no NVMe volume.
    Mappings,
    /// The mappings were written on another instance than the one the provision signs for.
    Instance,
    /// The mappings were written in another boot than this one.
    Boot,
    /// The look at this file's name failed otherwise than by finding nothing.
    Look(File),
    /// [`Provision::prepared`] returns `Staged` for `File::Keys` when the key file is absent and any entry exists
    /// at its staging name, and for an absent `File::HostKey` or `File::Assignment` when [`sweep`] keeps an
    /// entry.
    Staged(File),
    /// Provisioning failed to remove the stale staging file for `File`. The `String` contains the error
    /// message.
    Unremoved(File, String),
    /// An assignment stands and no host key does: a new key would leave the assignment unverifiable.
    Orphaned,
    /// KEPT-LOADS: the key source refuses the principal key file that stands, so no start loads it.
    KeptKeys(KeysError),
    /// KEPT-LOADS: the assignment that stands does not verify under the host key that stands, or verifies and
    /// is one the admission of a start refuses: it names another instance or another volume than this host's
    /// and its mappings' (`Binding`), holds a deletion observation that admission refuses for the reach of
    /// the mappings' volume (`DeleteOnTermination`), or names another zone than the host's (`Az`).
    KeptAssignment(AdmissionError),
    /// RANGE-BY-NAME: the assignment that stands in an owner's directory verifies and names another instance or
    /// volume than the owner's.
    KeptRange { stands: Signee, own: Signee },
    /// The host key that stands is no private file of 32 bytes of the directory's owner.
    HostKey,
    /// ONE-HOST-KEY: the host key that stands in an owner's directory is another than the root's.
    OtherHostKey,
    /// The system's entropy refused a draw for the host key.
    Entropy(EntropyError),
    /// The signer refused the assignment's fields.
    Assignment(AssignmentError),
    /// `init` with `none`: the configuration names several owners, and the form lays the host key of a host
    /// whose one owner binds no volume.
    Ranges,
    /// `init` with `none`: the mappings do not read, with the read's error. A record that does not read, a
    /// link at its name among them, is not absent.
    Record(String),
    /// `init` with `none`: the mappings bind a volume.
    Bound,
    /// `init` with `none`: the state directory is an owner's below a drive's record, which binds a volume.
    Below,
    /// `init` with `none`: the state directory's own path or the record above it does not read, with the
    /// error.
    Above(String),
    /// `init` with `none`: an entry stands at the assignment's name, so the host holds a volume or held one.
    Assigned,
    /// ONLY-WHEN-ABSENT: an entry took this file's name between the look that found it absent and the
    /// publication. The entry stands as it stood, the write unlinked its staging file where the staging name
    /// still linked it, and nothing is
    /// written behind it.
    Taken(File),
    /// WHAT-STANDS: the write failed and the file's name links nothing.
    Unwritten(File, String),
    /// WHAT-STANDS: the write or the sync failed and the file's name links a file: this run's own, published
    /// and unproven, where the failure stood behind the write's rename, and another writer's where it stood
    /// ahead of it. The error does not say which.
    Unconfirmed(File, String),
    /// WHAT-STANDS: the run kept the file, which stands, and the sync of its directory failed in this run.
    Unsynced(File, String),
    /// WHAT-STANDS: the write or the sync failed, and so did the look at the file's name behind it.
    Unread(File, String, String),
}

impl fmt::Display for Unprovisioned {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Lock => f.write_str(
                "the owner lock is of another directory than the state directory whose places were admitted, or its directory cannot be read",
            ),
            Self::Store => f.write_str(
                "the store directory under the owner lock is another than the one the places were admitted against, or it cannot be read, and nothing is removed",
            ),
            Self::Directory(refusal) => write!(f, "the state directory is refused: {refusal:?}"),
            Self::Mappings => f.write_str(
                "the mappings cannot be read, are a file another user owns or can write, or record no volume",
            ),
            Self::Instance => f.write_str("the mappings are of another instance than this host"),
            Self::Boot => f.write_str("the mappings are of another boot than this one"),
            Self::Look(file) => write!(f, "the name of {file} cannot be read"),
            Self::Staged(file) => write!(
                f,
                "the staging name of {file} links an entry that is no regular file, a regular file with more than one link, another user's regular file, a regular file whose bytes are no whole {file}, or, for the principal key file, any entry, or another spelling of that name links an entry; it stands as it was and nothing is written"
            ),
            Self::Unremoved(file, why) => write!(
                f,
                "the staging sweep ahead of the write of {file} failed, and nothing is written: {why}"
            ),
            Self::Orphaned => f.write_str(
                "an assignment stands with no host key, and a new key would not verify it",
            ),
            Self::KeptKeys(refusal) => write!(
                f,
                "the principal key file that stands is one no start loads ({refusal:?}); it is kept as it stands and nothing is written"
            ),
            Self::KeptAssignment(refusal) => write!(
                f,
                "the assignment that stands is one no start of this host accepts ({refusal:?}); it is kept as it stands and nothing is written"
            ),
            Self::KeptRange { stands, own } => write!(
                f,
                "the assignment that stands is {}: it names {} on {}, and this run signs for {} on {}; it is kept as it stands and nothing is written",
                stands.whose(own),
                stands.volume,
                stands.instance,
                own.volume,
                own.instance
            ),
            Self::HostKey => f.write_str("the host key is no private file of 32 bytes"),
            Self::OtherHostKey => f.write_str(
                "the host key that stands is another than the one in the drive's state directory; it is kept as it stands and nothing is written",
            ),
            Self::Entropy(refusal) => write!(f, "the host key's entropy failed: {refusal:?}"),
            Self::Assignment(refusal) => write!(f, "the assignment is not signed: {refusal:?}"),
            Self::Ranges => f.write_str(
                "the configuration names several owners, and init with none lays the host key of a host whose one owner binds no volume",
            ),
            Self::Record(error) => write!(
                f,
                "the mappings do not read ({error}), and a record that does not read is not absent"
            ),
            Self::Bound => f.write_str(
                "the mappings bind a volume, and init with none is for a host that binds none: this host gets its assignment by init without none",
            ),
            Self::Below => f.write_str(
                "the state directory is an owner's below a drive's record, which binds a volume, and init with none is for a host that binds none",
            ),
            Self::Above(error) => write!(
                f,
                "the state directory or the record above it did not read: {error}"
            ),
            Self::Assigned => f.write_str(
                "an assignment stands, so this host holds a volume or held one, and init with none signs none and replaces none; it is kept as it stands and nothing is written",
            ),
            Self::Taken(file) => write!(
                f,
                "{file} is not written: a file took its name during the run and is kept as it stands; nothing replaced it and nothing is written behind it"
            ),
            Self::Unwritten(file, error) => write!(f, "{file} is not written: {error}"),
            Self::Unconfirmed(file, error) => write!(
                f,
                "{file} stands under its name behind a write of this run that failed: {error}; the write may have published nothing, so the file may be another writer's: it is reported neither as absent nor as this run's publication, a later run's sync of its directory does not prove it, and it is compared with what its writer holds before any removal"
            ),
            Self::Unsynced(file, error) => write!(
                f,
                "{file} stands and is kept as it stood, and this run's sync of its directory failed: {error}; this failure is no ground to remove it, since init writes no kept file again as it was, and where an earlier run reported a failed write under this file's name, that run's line stands; the next run syncs its directory again, and nothing is written behind it in this run"
            ),
            Self::Unread(file, error, look) => write!(
                f,
                "the write or the sync of {file} failed ({error}) and its name cannot be read behind it ({look}), so whether it stands is unknown; it is not reported as absent"
            ),
        }
    }
}

/// The instance and the volume that an assignment names.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Signee {
    instance: String,
    volume: String,
}

impl Signee {
    /// Whose an assignment for `self` is where `own`, a range of a drive, is the one to sign for.
    fn whose(&self, own: &Self) -> &'static str {
        if self.instance != own.instance {
            return "another host's";
        }
        let Some((drive, split)) = Split::of(&own.volume) else {
            return "another drive's";
        };
        match Split::of(&self.volume) {
            Some((other, held)) if other == drive && held.count() == split.count() => {
                "another owner's"
            }
            Some((other, _)) if other == drive => "of another count of owners",
            None if self.volume == drive => "the whole drive's",
            _ => "another drive's",
        }
    }
}

/// What a look at a name found: `Some(true)` an entry, `Some(false)` nothing, and `None` a look that failed
/// otherwise than by finding nothing, which says nothing of whether an entry stands.
fn linked(look: io::Result<std::fs::Metadata>) -> Option<bool> {
    match look {
        Ok(_) => Some(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(false),
        Err(_) => None,
    }
}

/// The lock of the owner's directory `state` below the one that `root` holds, with its sweep's report behind `swept`.
///
/// # Errors
///
/// The words on the lock's refusal.
fn own_lock(root: &OwnerLock, state: &Path, swept: &mut Swept) -> Result<OwnerLock, String> {
    let own = OwnerLock::acquire_below(root.directory(), state, true);
    let mut own = own.map_err(|error| match error.kind() {
        io::ErrorKind::WouldBlock => "the state directory's lock is held".to_owned(),
        _ => format!("the state directory's lock: {error}"),
    })?;
    swept.push((state.to_owned(), own.take_kept()));
    Ok(own)
}

/// ONE-WRITER and WHAT-STANDS for one file: `write` where the file is `absent`, and otherwise `sync`, the sync
/// of the kept file's directory. A write that found the file's name taken is reported as `Taken`
/// (ONLY-WHEN-ABSENT); every other error is reported by what `look`, the look at the file's name, finds
/// behind it, a kept file that stands apart from one the run tried to write: the write's error does not say
/// whether its rename completed, so a file under the name behind a failed write is reported as standing and
/// as no publication of this run's. Returns whether the file was written.
fn settled(
    file: File,
    absent: bool,
    write: impl FnOnce() -> io::Result<()>,
    sync: impl FnOnce() -> io::Result<()>,
    look: impl FnOnce() -> io::Result<std::fs::Metadata>,
) -> Result<bool, Unprovisioned> {
    let done = if absent { write() } else { sync() };
    let Err(error) = done else {
        return Ok(absent);
    };
    if Taken::of(&error) {
        return Err(Unprovisioned::Taken(file));
    }
    let error = error.to_string();
    let looked = look();
    let unread = looked.as_ref().err().map(io::Error::to_string);
    Err(match (linked(looked), absent) {
        (Some(true), true) => Unprovisioned::Unconfirmed(file, error),
        (Some(true), false) => Unprovisioned::Unsynced(file, error),
        (Some(false), _) => Unprovisioned::Unwritten(file, error),
        (None, _) => Unprovisioned::Unread(file, error, unread.unwrap_or_default()),
    })
}

/// A provision whose places [`Provision::admitted`] accepted: the state directory they were admitted for, held
/// by a descriptor from the admission on, with its identity as that descriptor read it; the store directory
/// the places were judged against, held by a descriptor from the admission on as well, `None` where none
/// stood; the configuration's path; the key file's directory, held by the descriptor through which the
/// admission's walk judged it, with the key file's name in it, by which the provision stages, looks up,
/// loads, creates and syncs the key file, and the key file's path, which its lines to an operator name
/// and which a reset alone resolves, once, in [`Provision::kept`];
/// the key file's bytes; and the configuration's
/// clients and PUT grant, under which a key file that stands is loaded.
#[derive(Debug)]
struct Provision {
    held: HeldDirectory,
    state: Identity,
    /// The state directory as the configuration names it.
    root: PathBuf,
    /// The state directory of each owner of a range, in the owners' order, and none for the owner of a whole drive.
    owners: Vec<PathBuf>,
    store: Option<HeldDirectory>,
    config: PathBuf,
    above: HeldDirectory,
    name: OsString,
    keys: PathBuf,
    text: Vec<u8>,
    principals: Vec<u32>,
    put: Vec<u32>,
}

/// What a lab host's assignment is signed for beside the volume of its mappings: the host's instance and
/// its boot, from one read of the host's identity, and its zone.
#[derive(Debug, Clone, Copy)]
struct Signs<'a> {
    instance: &'a str,
    boot: &'a str,
    az: &'a str,
}

/// What a state directory is to the provision.
enum Role<'e> {
    /// The drive's own, whose host key is drawn where none stands. The principal key file goes with it.
    Root(&'e mut dyn FnMut(&mut [u8; 16]) -> Result<(), EntropyError>),
    /// The directory of owner `owner` of a range, whose host key is `key`, the root's.
    Owner { owner: u8, key: [u8; KEY_LEN] },
}

/// What the checks of one state directory leave for its writes.
struct Prepared {
    /// Whether each of [`FILES`] is to be written.
    absent: [bool; 3],
    /// The entry whose volume the assignment names, and none for a host that binds no volume, for which no
    /// assignment is signed.
    entry: Option<NvmeBinding>,
    key: [u8; KEY_LEN],
    /// The bytes of the assignment to write, and none for one that stands or that is not signed.
    signed: Vec<u8>,
}

/// The end of the line of an `init` with `none`, behind its two files.
const UNSIGNED: &str = "no assignment is signed: this host binds no volume, and init without none signs one once its mappings name the volume";

/// The report of the staging sweeps of each state directory, by its path.
type Swept = Vec<(PathBuf, Vec<KeptStaging>)>;

/// The lab assignment of the host `signs` names for `volume` and `shard`: the instance as its own owner, its zone, a
/// volume that outlasts its instance, as admission asks of a shared volume, and every other field a constant.
/// That the volume outlasts its instance is the lab's word and no observation: the provision reads no
/// attachment, and a lab volume that is deleted with its instance is its operator's to exclude.
fn lab_assignment(signs: Signs<'_>, volume: String, shard: u32) -> Assignment {
    Assignment {
        id: ID,
        generation: Generation(1),
        issuer: ISSUER.into(),
        instance: signs.instance.into(),
        volume,
        az: signs.az.into(),
        shard: format!("shard-{shard}"),
        owner: signs.instance.into(),
        partition: LAB.into(),
        color: LAB.into(),
        attachment: LAB.into(),
        incarnation: Incarnation::new(1).expect("incarnation 1"),
        content: Content::Format,
        delete_on_termination: Some(false),
        rollout: Generation(1),
    }
}

impl Provision {
    /// PLACES-BEFORE-LOCK and PROVISION-LOADS for `config`, read from `path`, on `host`.
    ///
    /// # Errors
    ///
    /// In order: `Host`; `State`, for a state directory that fails the walk, for one whose identity, or
    /// whose store directory's, cannot be read, and for one whose path runs through an entry the commands
    /// remove; for the configuration and then for the key file, `Path`,
    /// `Staging`, `Above`, `LockName`, `Budget`, `Elsewhere` for a name in another owner's state directory, `Spelling`,
    /// `Entry`,
    /// `Store`, `Elsewhere` for a path at or below another owner's store directory, `Through` and `Link`;
    /// for the key file, `Unstaged`; then `Keys`.
    fn admitted(path: &Path, config: &Config, host: &Host) -> Result<Self, Unplaced> {
        let user = user().map_err(|_| Unplaced::Host)?;
        let procs = host.proc_mounts().map_err(|_| Unplaced::Host)?;
        let canonical =
            private_canonical_outside_proc(&config.state, user).map_err(Unplaced::State)?;
        // Both directories are read once, here, and held from here on: while a descriptor stands, the device
        // and inode numbers of its directory are given to no other, so the pair the lock is compared with
        // names the admitted state directory alone, and the pair a reset compares the store's name with
        // names the admitted store directory alone, whatever is removed or made at either path. The store
        // directory is opened through the held state directory with no link followed. One that is absent
        // is no store yet; an entry there that is no directory, or that cannot be opened or read, refuses
        // the configuration.
        let unheld = |_| Unplaced::State(canonical.clone());
        let held = HeldDirectory::open(&canonical).map_err(unheld)?;
        let state = held.metadata().map_err(unheld)?;
        let state = (state.dev(), state.ino());
        let named = canonical.join(STORE_DIR);
        let stored = match held.subdirectory(OsStr::new(STORE_DIR)) {
            Ok(stored) => Some(stored),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(_) => return Err(Unplaced::State(named)),
        };
        let store = match stored.as_ref().map(HeldDirectory::metadata).transpose() {
            Ok(store) => store.map(|store| (store.dev(), store.ino())),
            Err(_) => return Err(Unplaced::State(named)),
        };
        // The staging-name check applies only in the key file's parent directory.
        let beside = config.keys.parent().zip(config.keys.file_name());
        let staged = beside.and_then(|(above, name)| {
            let mut staged = name.to_owned();
            staged.push(STAGING_SUFFIX);
            identity(above).ok().map(|above| (above, staged))
        });
        let places = Places {
            state,
            store,
            staged,
            locks: host.under_root(Path::new(DEVICE_LOCKS)),
        };
        match removed_entry(&config.state, &places) {
            Ok(None) => {}
            Ok(Some(entry)) => return Err(Unplaced::State(entry)),
            Err(_) => return Err(Unplaced::State(config.state.clone())),
        }
        placed(Place::Configuration, path, &places, user, &procs)?;
        let above = placed(Place::Keys, &config.keys, &places, user, &procs)?;
        // The key file's write stages its bytes under the file's name with the staging suffix, an entry it
        // creates through a descriptor of the file's directory. The admission looks that name up as the write
        // does, by the held directory and the name, so the look fails where the write's would and nowhere
        // else: a name that the directory's file system cannot hold with the suffix behind it is refused
        // here, for both commands, and a path that passes a path's limit only with the suffix written behind
        // it is admitted, since the write names no such path. The rule is the name's and not the file's: a
        // key file that stands under such a name is one no write of the provision could have staged. The
        // directory is the one the walk judged, held by the walk's descriptor. Ahead of that look the key
        // file's directory is opened once by the path as the configuration spells it, and the descriptor is
        // dropped: a start opens the key file by that spelling, so a spelling that no path call takes, as
        // one past the limit of a path by separators it repeats, whose components the walk still read, is
        // refused here with the open's error. Nothing of the provision is read or written through that open.
        let unstaged = |error: io::Error| Unplaced::Unstaged(Place::Keys, error.to_string());
        let (_, name) = HeldDirectory::containing(&config.keys).map_err(unstaged)?;
        let mut staging = name.to_owned();
        staging.push(STAGING_SUFFIX);
        match above.link_metadata(&staging) {
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(unstaged(error)),
        }
        let principals: Vec<u32> = (config.clients.iter())
            .map(|client| client.principal)
            .collect();
        let mut text = Vec::new();
        for principal in &principals {
            let digits: String = (lab_key(*principal).iter())
                .map(|byte| format!("{byte:02x}"))
                .collect();
            text.extend_from_slice(format!("{principal}={digits}\n").as_bytes());
        }
        PrincipalKeys::parsed(&text, &principals, &config.put).map_err(Unplaced::Keys)?;
        let owners = match config.owners {
            OWNERS => Vec::new(),
            owners => (0..owners)
                .filter_map(|owner| config.owner(owner))
                .map(|own| own.state)
                .collect(),
        };
        Ok(Self {
            held,
            state,
            root: config.state.clone(),
            owners,
            store: stored,
            config: path.to_path_buf(),
            above,
            name: name.to_owned(),
            keys: config.keys.clone(),
            text,
            principals,
            put: config.put.clone(),
        })
    }

    /// The look at `file`'s name: the key file's through the descriptor the admission holds of its directory,
    /// and the two files of the state directory through the descriptor `lock` holds of it.
    fn look(&self, lock: &OwnerLock, file: File) -> io::Result<std::fs::Metadata> {
        let in_state = |name: &str| lock.directory().link_metadata(OsStr::new(name));
        match file {
            File::Keys => self.above.link_metadata(&self.name),
            File::HostKey => in_state(HOST_KEY_NAME),
            File::Assignment => in_state(ASSIGNMENT_NAME),
        }
    }

    /// Whether `lock` is the owner lock of the state directory whose places were admitted, by the identity
    /// the admission read: a directory that took the admitted one's path since is another directory. The
    /// identity is the pair of the directory's device and inode numbers, read here through the descriptor
    /// the provision holds of the admitted directory: while that descriptor stands the pair is given to no
    /// other directory, so a directory made at the path behind the admitted one's removal is another one,
    /// whatever numbers a file system would hand out again.
    ///
    /// # Errors
    ///
    /// `Lock` for another directory's lock and for a lock, or a held directory, whose identity cannot be read.
    fn locked(&self, lock: &OwnerLock) -> Result<(), Unprovisioned> {
        let pair = |held: io::Result<std::fs::Metadata>| held.map(|held| (held.dev(), held.ino()));
        match (
            pair(lock.directory().metadata()),
            pair(self.held.metadata()),
        ) {
            (Ok(locked), Ok(admitted)) if locked == admitted && admitted == self.state => Ok(()),
            _ => Err(Unprovisioned::Lock),
        }
    }

    /// Whether the store directory a reset under `lock` empties is the one the places were admitted against:
    /// the entry under the store's name in the directory `lock` holds, read with no link followed, against
    /// the store directory the provision holds from its admission, by the device and inode numbers the held
    /// descriptor reads now. While that descriptor stands the pair is given to no other directory, so a
    /// store directory made under the name behind the admitted one's removal is another directory, whatever
    /// numbers a file system would hand out again, and so is one that took the name since and one that
    /// another view of the state directory shows under it: no place was judged against its entries.
    /// Where no store stood at the admission no place could stand in one then, and a store directory made
    /// since passes with no place judged against it; where none stands now a reset removes nothing of one.
    /// The look reads the name once: the removals open it again, so a store directory exchanged between
    /// the two, which the same user or root can do, is not seen.
    ///
    /// # Errors
    ///
    /// `Store` for another directory under the store's name, for an entry there that cannot be read and for
    /// a held store directory that cannot be read.
    fn stored(&self, lock: &OwnerLock) -> Result<(), Unprovisioned> {
        let Some(admitted) = &self.store else {
            return Ok(());
        };
        match lock.directory().link_metadata(OsStr::new(STORE_DIR)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Ok(named) if admitted.is(&named).is_ok_and(|same| same) => Ok(()),
            _ => Err(Unprovisioned::Store),
        }
    }

    /// The files a reset keeps, each held by a descriptor with its device and inode numbers as that
    /// descriptor reads them and the words a refusal names it by: the configuration, opened by its path,
    /// and the key file, each with links followed. The key file is held twice, where both stand: the file
    /// that the `keys` path names when the reset opens it, which is the file a later start reads, and the
    /// file under the key file's name in the directory the admission judged, held from the admission's walk
    /// on, which is the file this provision's `init` wrote. While the path names the judged directory the
    /// two are one file. Where a hand behind the admission made the path name another directory, or made
    /// the name a link, each file so named is held, because a reset removes no entry that is the key file
    /// under another name; the hold compares numbers alone, so a path or a link that leads elsewhere can
    /// keep one file more and remove none more. A `keys` path that cannot be opened, other than as one
    /// that names nothing, ends the reset, as a start would end on it. The descriptor
    /// names the file and reads none of it. It is held, and not only read, because a file system may give an
    /// inode number for the life of the in-core inode alone: while a descriptor holds the file the number is
    /// the same at every read, so an entry that is this file reads these numbers for as long as the caller
    /// keeps the answer. A key file that does not stand has no numbers to compare an entry with, and `init`
    /// may not have written it yet, so the reset goes on without it. The configuration is no such file: the
    /// loader read it at its path ahead of the admission, so a path that links nothing by now is a
    /// configuration moved since, under a name the reset removes for all the numbers could tell, and the
    /// reset refuses. That refusal sees a path that links nothing and no more: a configuration moved away
    /// with another file placed at its path is held as that other file, since the admission keeps no
    /// descriptor of the file the loader read.
    ///
    /// # Errors
    ///
    /// As a line for the operator: a configuration that cannot be opened or read, an absent one among them,
    /// and a key file that cannot be opened or read other than as absent.
    fn kept(&self) -> Result<Vec<(std::fs::File, Identity, &'static str)>, String> {
        // Each file's descriptor, with the path a refusal names it by, its words and whether a reset goes
        // on where it does not stand. The key file is held twice: as the `keys` path names it now, and
        // under its name in the judged directory.
        let config = crate::bind::opened_path(&self.config, libc::O_PATH, 0);
        let named = crate::bind::opened_path(&self.keys, libc::O_PATH, 0);
        let judged = self.above.entry(&self.name, libc::O_PATH, 0);
        let key = "the principal key file";
        let files = [
            (config, &self.config, "the configuration", false),
            (named, &self.keys, key, true),
            (judged, &self.keys, key, true),
        ];
        let mut kept = Vec::new();
        for (named, path, what, optional) in files {
            let held = named.and_then(|file| {
                let opened = crate::bind::Opened::Named(path.as_os_str());
                let numbers = opened.read("fstat", || file.metadata())?;
                Ok((file, (numbers.dev(), numbers.ino()), what))
            });
            match held {
                Ok(held) => kept.push(held),
                Err(error) if optional && error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(format!(
                        "{what} cannot be read, and nothing is removed: {error}"
                    ));
                }
            }
        }
        Ok(kept)
    }

    /// A reset under `lock`: the two comparisons, of the lock's directory ([`locked`](Self::locked)) and of
    /// the store directory under it ([`stored`](Self::stored)), and behind them the removals of [`emptied_with`],
    /// which holds each entry it is about to remove against the configuration and the key file
    /// ([`kept`](Self::kept)) and removes nothing where an entry is one of them under another name. The two
    /// files' descriptors are held until the last removal has returned, so the numbers the entries are
    /// compared with are those files' for the whole reset. Behind the removals it empties, in place, the
    /// supervisor's record and the open file of the state directory where they stand
    /// ([`reset_files`], [`emptied_in_place`]): ahead of the first removal each of the two is held to a
    /// regular file with one link that is neither the configuration nor the key file under another name, so
    /// a refusal there removes and empties nothing. The reset takes no lock of a supervisor, which is the
    /// state directory's: it runs under the owner lock, so with no owner over the directory.
    /// Where the configuration names several owners it takes each owner's lock behind `lock`, in the owners' order,
    /// and removes the local records of each `owner.<k>` behind the root's: the one store holds every owner's shard,
    /// so a local record that stayed would name a tenure of the ended cycle.
    /// Returns the count of entries removed, which counts neither of the two record files.
    ///
    /// # Errors
    ///
    /// The line of `Lock` or of `Store`, with nothing removed; an owner's lock that is refused, with nothing removed; a
    /// configuration that does not stand at its
    /// path, or a kept file that cannot be read, with nothing removed; a record file of the supervisor that
    /// is no regular file, has more than one link or is a kept file under another name, with nothing
    /// removed; then the failures of [`emptied_with`], and behind them a record file that did not empty.
    fn reset_swept(&self, lock: &mut OwnerLock, swept: &mut Swept) -> Result<usize, String> {
        self.locked(lock).map_err(|other| other.to_string())?;
        self.stored(lock).map_err(|other| other.to_string())?;
        let mut owners = Vec::with_capacity(self.owners.len());
        for (owner, state) in self.owners.iter().enumerate() {
            let own = own_lock(lock, state, swept);
            owners.push(own.map_err(|why| {
                let state = state.display();
                format!("owner {owner} in {state}: {why}; nothing is removed")
            })?);
        }
        let owners: Vec<&OwnerLock> = owners.iter().collect();
        let held = self.kept()?;
        let kept: Vec<(Identity, &str)> = (held.iter())
            .map(|(_, numbers, what)| (*numbers, *what))
            .collect();
        let records = reset_files(lock.directory(), &kept)?;
        let ended = emptied_with(lock, &owners, &kept)
            .and_then(|removed| emptied_in_place(records).map(|()| removed));
        drop(held);
        ended
    }

    #[cfg(test)]
    fn reset(&self, lock: &mut OwnerLock) -> Result<usize, String> {
        self.reset_swept(lock, &mut Vec::new())
    }

    #[cfg(test)]
    fn written(
        &self,
        lock: &OwnerLock,
        signs: Signs<'_>,
        mut entropy: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> Result<[bool; 3], Unprovisioned> {
        let made = self.prepared(lock, signs, Role::Root(&mut entropy), &mut Vec::new())?;
        self.published(lock, &made)
    }

    /// The checks of one state directory ahead of its first write, under `lock`, that directory's owner lock, with
    /// every byte that the writes need. The assignment names the instance and the zone of `signs`, the host's own,
    /// and the volume of the entry that `lock` holds. `removed` takes the staging files that the sweeps unlinked.
    ///
    /// # Errors
    ///
    /// In order: `Lock`, for the root; `Directory`; `Mappings`; `Instance` and `Boot`, for
    /// mappings of another instance or boot than `signs` names; `Look` for the key
    /// file, the host key and the assignment; `Orphaned`; `Staged` for a file to write whose staging name
    /// holds an entry the provision keeps; `KeptKeys` for a key file that stands and
    /// `KeptAssignment` or `KeptRange` for an assignment that stands (KEPT-LOADS, RANGE-BY-NAME); `Entropy` for a
    /// host key to draw, or `HostKey` for one to read, and `OtherHostKey`; `Assignment`.
    /// `Unremoved` for a host key or an assignment to write whose staging sweep failed at its listing, a
    /// user's read, an entry's open, read or unlink, or the directory's sync. It is returned in `Staged`'s
    /// place in the order above. A staging file that the sweep unlinked ahead of the failure stays unlinked,
    /// a kept entry stands, and the provision writes nothing.
    fn prepared(
        &self,
        lock: &OwnerLock,
        signs: Signs<'_>,
        role: Role<'_>,
        removed: &mut Vec<KeptStaging>,
    ) -> Result<Prepared, Unprovisioned> {
        let instance = signs.instance;
        let root = matches!(role, Role::Root(_));
        if root {
            self.locked(lock)?;
        }
        let owner = lock
            .check_authority_directory()
            .map_err(Unprovisioned::Directory)?;
        // The volume the assignment is signed for is the mappings' word, so the mappings are read under the
        // rule the host key is read under: the file whose bytes are decoded is one the state directory's
        // owner or root owns and neither group nor others can write. A mappings file another user can write
        // names no volume to sign for.
        let mappings = lock.entered().map_err(|_| Unprovisioned::Mappings)?;
        let entry = (mappings.nvme.clone()).ok_or(Unprovisioned::Mappings)?;
        // The reach a start's admission judges the assignment under: the one the mapping's kind and PCI
        // identity state.
        let reach = identity_reach(entry.kind, entry.pci);
        // The mappings are this instance's and this boot's, as the owner's own check asks: a mapping of an
        // earlier boot records a binding this boot may not have, and nothing is signed from it.
        match mappings.check_current(instance, signs.boot) {
            Ok(()) => {}
            Err(MappingsError::Boot) => return Err(Unprovisioned::Boot),
            Err(_) => return Err(Unprovisioned::Instance),
        }
        self.readied(lock, signs, role, Some((entry, reach)), owner, removed)
    }

    /// The ground of `init` with `none` in the record of the directory that `lock` holds, for the host that
    /// shows the instance and the boot of `signs`: the record is absent, or it is this host's from this boot
    /// and binds no volume, and the state directory is no owner's below a drive's record, which binds the
    /// volume its host holds. Absent is what the word `zone-word` with `none` reads as absent: the read and a
    /// look at the record's name through the lock's directory both find nothing. The record is read under the
    /// rule [`prepared`](Self::prepared) reads it under.
    ///
    /// # Errors
    ///
    /// `Record` for a record that does not read, a link at its name among them; `Boot` and `Instance`;
    /// `Bound` for a record that binds a volume; `Above` for a state directory whose path does not resolve
    /// and for a record above it that does not read; `Below`.
    fn unbound(&self, lock: &OwnerLock, signs: Signs<'_>) -> Result<(), Unprovisioned> {
        match lock.mappings() {
            Ok(mappings) => {
                match mappings.check_current(signs.instance, signs.boot) {
                    Ok(()) => {}
                    Err(MappingsError::Boot) => return Err(Unprovisioned::Boot),
                    Err(_) => return Err(Unprovisioned::Instance),
                }
                if mappings.nvme.is_some() {
                    return Err(Unprovisioned::Bound);
                }
            }
            Err(MappingsError::Io(read))
                if read.kind() == io::ErrorKind::NotFound
                    && linked(lock.directory().link_metadata(OsStr::new(MAPPINGS_NAME)))
                        == Some(false) => {}
            Err(unread) => return Err(Unprovisioned::Record(format!("{unread:?}"))),
        }
        let own = std::fs::canonicalize(&self.root);
        let own = own.map_err(|error| Unprovisioned::Above(error.to_string()))?;
        match drive_above(&own) {
            Ok(None) => Ok(()),
            Ok(Some(_)) => Err(Unprovisioned::Below),
            Err(error) => Err(Unprovisioned::Above(format!("{error:?}"))),
        }
    }

    /// [`prepared`](Self::prepared) for `init` with `none`, the form of a host that binds no volume: the checks
    /// of the root's state directory ahead of its first write, with the host key that stands or a drawn one,
    /// and no assignment. The zone of `signs` is not read: nothing is signed.
    ///
    /// # Errors
    ///
    /// In order: `Lock`; `Ranges`; `Directory`; the errors of [`unbound`](Self::unbound); `Look`; `Assigned`;
    /// then those of [`prepared`](Self::prepared) for the key file and the host key.
    fn prepared_unbound(
        &self,
        lock: &OwnerLock,
        signs: Signs<'_>,
        entropy: &mut dyn FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
        removed: &mut Vec<KeptStaging>,
    ) -> Result<Prepared, Unprovisioned> {
        self.locked(lock)?;
        if !self.owners.is_empty() {
            return Err(Unprovisioned::Ranges);
        }
        let owner = lock
            .check_authority_directory()
            .map_err(Unprovisioned::Directory)?;
        self.unbound(lock, signs)?;
        self.readied(lock, signs, Role::Root(entropy), None, owner, removed)
    }

    /// The checks of [`prepared`](Self::prepared) behind the record's: the looks at the three files, the
    /// staging names, the files that stand and every byte that the writes need. `bound` is the entry whose
    /// volume the assignment names, with the reach a start's admission judges it under, and `None` for a host
    /// that binds no volume: an assignment that stands there is refused (`Assigned`), none is signed, and the
    /// assignment's staging name is left as it stands. `owner` is the state directory's owner.
    fn readied(
        &self,
        lock: &OwnerLock,
        signs: Signs<'_>,
        role: Role<'_>,
        bound: Option<(NvmeBinding, Reach)>,
        owner: u32,
        removed: &mut Vec<KeptStaging>,
    ) -> Result<Prepared, Unprovisioned> {
        let instance = signs.instance;
        let root = matches!(role, Role::Root(_));
        let directory = lock.directory();
        let host_key = OsStr::new(HOST_KEY_NAME);
        let absent = |file| {
            let links = linked(self.look(lock, file)).ok_or(Unprovisioned::Look(file))?;
            Ok(!links)
        };
        let [keys_absent, host_key_absent, unassigned] = [
            root && absent(FILES[0])?,
            absent(FILES[1])?,
            absent(FILES[2])?,
        ];
        if bound.is_none() && !unassigned {
            return Err(Unprovisioned::Assigned);
        }
        if host_key_absent && !unassigned {
            return Err(Unprovisioned::Orphaned);
        }
        if keys_absent {
            let mut staging = self.name.clone();
            staging.push(STAGING_SUFFIX);
            match self.above.link_metadata(&staging) {
                Ok(_) => return Err(Unprovisioned::Staged(File::Keys)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Err(Unprovisioned::Look(File::Keys)),
            }
        }
        let private =
            |meta: &std::fs::Metadata| meta.mode() & 0o777 == 0o600 && meta.uid() == owner;
        let keyed = |_: &[u8], staged: &std::fs::File| {
            let key = Mappings::read_opened(staged, KEY_LEN as u64, |_| true)?;
            Ok(key.len() == KEY_LEN)
        };
        let signed = |_: &[u8], staged: &std::fs::File| {
            let bytes = Mappings::read_opened(staged, ASSIGNMENT_BYTES as u64, |_| true)?;
            let key = match Mappings::read_bytes_in(directory, host_key, KEY_LEN as u64, private) {
                Ok(key) => <[u8; KEY_LEN]>::try_from(key).ok(),
                Err(error) if error.kind() == io::ErrorKind::NotFound => None,
                Err(error) => {
                    return Err(io::Error::new(
                        error.kind(),
                        format!("the host key beside it does not read: {error}"),
                    ));
                }
            };
            Ok(key.is_some_and(|key| verify(&bytes, &key).is_ok()))
        };
        let leftovers = [
            (
                host_key_absent,
                File::HostKey,
                Family {
                    names: &|name| name == HOST_KEY_NAME.as_bytes(),
                    bound: KEY_LEN as u64,
                    whole: &keyed,
                },
            ),
            (
                unassigned,
                File::Assignment,
                Family {
                    names: &|name| name == ASSIGNMENT_NAME.as_bytes(),
                    bound: ASSIGNMENT_BYTES as u64,
                    whole: &signed,
                },
            ),
        ];
        for (absent, file, family) in leftovers {
            if !absent || (file == File::Assignment && bound.is_none()) {
                continue;
            }
            let (swept, kept) = KeptStaging::parted(sweep(directory, &[family]));
            removed.extend(swept);
            if let Some(failed) = kept.iter().find(|kept| kept.failed()) {
                return Err(Unprovisioned::Unremoved(file, failed.to_string()));
            }
            if !kept.is_empty() {
                return Err(Unprovisioned::Staged(file));
            }
        }
        if root && !keys_absent {
            let loaded =
                PrincipalKeys::load_in(&self.above, &self.name, &self.principals, &self.put);
            loaded.map(drop).map_err(Unprovisioned::KeptKeys)?;
        }
        let mut key = [0; KEY_LEN];
        if let (false, Some((entry, reach))) = (unassigned, &bound) {
            let reach = *reach;
            let (standing, verified) = lock
                .keyed_assignment()
                .map_err(Unprovisioned::KeptAssignment)?;
            // The assignment is held to the admission a start runs over it, with the zone the caller read
            // and the volume and the reach of the mappings read above: its instance, its volume, its
            // deletion observation and its zone, in that order. One that names another instance or volume
            // keeps the one line of a binding that is not this host's.
            let zone = || Ok(signs.az.to_owned());
            admit(&verified, instance, zone, (entry.volume.as_str(), reach)).map_err(
                |refusal| match refusal {
                    AdmissionError::Instance | AdmissionError::Volume if root => {
                        Unprovisioned::KeptAssignment(AdmissionError::Binding)
                    }
                    AdmissionError::Instance | AdmissionError::Volume => {
                        let fields = verified.fields();
                        let signee = |instance: &str, volume: &str| Signee {
                            instance: instance.to_owned(),
                            volume: volume.to_owned(),
                        };
                        Unprovisioned::KeptRange {
                            stands: signee(&fields.instance, &fields.volume),
                            own: signee(instance, &entry.volume),
                        }
                    }
                    other => Unprovisioned::KeptAssignment(other),
                },
            )?;
            key = standing;
        } else if !host_key_absent {
            key = Mappings::read_bytes_in(directory, host_key, KEY_LEN as u64, private)
                .ok()
                .and_then(|bytes| bytes.try_into().ok())
                .ok_or(Unprovisioned::HostKey)?;
        }
        // Every byte the writes need is made ahead of the first write, so a refusal leaves no file written.
        let shard = match role {
            Role::Root(entropy) => {
                if host_key_absent {
                    for half in key.as_chunks_mut::<16>().0 {
                        entropy(half).map_err(Unprovisioned::Entropy)?;
                    }
                }
                1
            }
            Role::Owner { owner, key: host } => {
                if !host_key_absent && key != host {
                    return Err(Unprovisioned::OtherHostKey);
                }
                key = host;
                u32::from(owner) + 1
            }
        };
        let signed = match (&bound, unassigned) {
            (Some((entry, _)), true) => {
                lab_assignment(signs, entry.volume.clone(), shard).sign(&key)
            }
            _ => Ok(Vec::new()),
        }
        .map_err(Unprovisioned::Assignment)?;
        Ok(Prepared {
            absent: [keys_absent, host_key_absent, unassigned],
            entry: bound.map(|(entry, _)| entry),
            key,
            signed,
        })
    }

    /// ONLY-WHEN-ABSENT, ONE-WRITER and WHAT-STANDS for the root under `lock`: the principal key file and then the
    /// two files of the state directory. Returns whether it wrote each of [`FILES`], in their order.
    ///
    /// # Errors
    ///
    /// For each file in the order written, `Taken` for a name
    /// that an entry took behind the look, or `Unwritten`, `Unconfirmed`, `Unsynced` for a kept file, or
    /// `Unread`.
    fn published(&self, lock: &OwnerLock, made: &Prepared) -> Result<[bool; 3], Unprovisioned> {
        let keys = self.published_keys(lock, made)?;
        let [host_key, assignment] = self.published_in(lock, made)?;
        Ok([keys, host_key, assignment])
    }

    /// [`published`](Self::published) for the principal key file.
    fn published_keys(&self, lock: &OwnerLock, made: &Prepared) -> Result<bool, Unprovisioned> {
        settled(
            File::Keys,
            made.absent[0],
            || Mappings::create_bytes_in(&self.above, &self.name, &self.text),
            || Mappings::sync_in(&self.above),
            || self.look(lock, File::Keys),
        )
    }

    /// [`published`](Self::published) for `file` of the directory that `lock` holds, whose name there is
    /// `name`: `bytes` where the file is `absent`.
    fn published_file(
        &self,
        lock: &OwnerLock,
        (file, absent): (File, bool),
        name: &str,
        bytes: &[u8],
    ) -> Result<bool, Unprovisioned> {
        let directory = lock.directory();
        settled(
            file,
            absent,
            || Mappings::create_bytes_in(directory, OsStr::new(name), bytes),
            || Mappings::sync_in(directory),
            || self.look(lock, file),
        )
    }

    /// [`published`](Self::published) for the host key and the assignment of the directory that `lock` holds.
    fn published_in(&self, lock: &OwnerLock, made: &Prepared) -> Result<[bool; 2], Unprovisioned> {
        let [_, host_key_absent, unassigned] = made.absent;
        let host_key = (File::HostKey, host_key_absent);
        let assignment = (File::Assignment, unassigned);
        Ok([
            self.published_file(lock, host_key, HOST_KEY_NAME, &made.key)?,
            self.published_file(lock, assignment, ASSIGNMENT_NAME, &made.signed)?,
        ])
    }

    /// `init` with `none` under `lock`, the owner lock of the configuration's state directory, for a host that
    /// binds no volume: behind the checks of [`prepared_unbound`](Self::prepared_unbound) it writes, each only
    /// where absent, the principal key file and then the host key, from `entropy` as [`each`](Self::each)
    /// draws it, and signs no assignment (ONLY-WHEN-ABSENT, ONE-WRITER, KEPT-LOADS for the two files). A host
    /// key that stands is kept and never drawn again, so a later provision signs the assignment under the key
    /// this one laid. Returns the line for the caller's operator and the sweep's report.
    ///
    /// # Errors
    ///
    /// Why the provision ended short, with which files stand behind it.
    fn keyed(
        &self,
        lock: &OwnerLock,
        signs: Signs<'_>,
        mut entropy: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> (Result<String, String>, Swept) {
        let mut swept = vec![(self.root.clone(), Vec::new())];
        let made = self.prepared_unbound(lock, signs, &mut entropy, &mut swept[0].1);
        let wrote = made.and_then(|made| {
            let host_key = (File::HostKey, made.absent[1]);
            Ok([
                self.published_keys(lock, &made)?,
                self.published_file(lock, host_key, HOST_KEY_NAME, &made.key)?,
            ])
        });
        let ended = match wrote {
            Ok(wrote) => Ok(format!("{}; {UNSIGNED}", written(&FILES[..2], &wrote))),
            Err(ended) => line(Err(ended), || self.stand(lock)),
        };
        (ended, swept)
    }

    /// The provision under `lock`, the owner lock of the configuration's state directory, with `entropy` as the
    /// source of a new host key's 32 bytes, two draws of 16. Where the configuration names several owners it goes on
    /// over each `owner.<k>` (EACH-OWNER). Returns the line for the caller's operator and the sweeps' report.
    ///
    /// # Errors
    ///
    /// Why the provision ended short, with which files stand behind it. `KeptRange`, `OtherHostKey` and each other
    /// refusal of an owner's directory open with that owner and its directory.
    fn each(
        &self,
        lock: &OwnerLock,
        signs: Signs<'_>,
        mut entropy: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
    ) -> (Result<String, String>, Swept) {
        let mut swept = vec![(self.root.clone(), Vec::new())];
        let made = self.prepared(lock, signs, Role::Root(&mut entropy), &mut swept[0].1);
        let ended = match (made, self.owners.is_empty()) {
            (Ok(made), true) => line(self.published(lock, &made), || self.stand(lock)),
            (Ok(made), false) => self.over_ranges(lock, signs, &made, &mut swept),
            (Err(ended), alone) => {
                let line = line(Err(ended.clone()), || self.stand(lock));
                match alone || ended == Unprovisioned::Lock {
                    true => line,
                    false => line.map_err(|line| format!("{line}; {}", self.assigned(lock))),
                }
            }
        };
        (ended, swept)
    }

    /// EACH-OWNER: takes the lock of each `owner.<k>` in the owners' order, behind `lock`, the root's, and makes the
    /// checks of every directory ahead of the first write of any. Then it writes the root's files, `made`, and each
    /// owner's.
    fn over_ranges(
        &self,
        lock: &OwnerLock,
        signs: Signs<'_>,
        made: &Prepared,
        swept: &mut Swept,
    ) -> Result<String, String> {
        let short = |why: &dyn fmt::Display| {
            let (root, owners) = (standing(self.stand(lock)), self.assigned(lock));
            format!("{why}; {root}; {owners}")
        };
        let count = u8::try_from(self.owners.len()).unwrap_or(u8::MAX);
        let mut prepared = Vec::with_capacity(self.owners.len());
        for (owner, state) in (0..).zip(&self.owners) {
            let entry = range_entry(made.entry.as_ref(), count, owner);
            let entry = entry.map_err(|refused| short(&refused))?;
            let named = format!("owner {owner} of {} in {}", entry.volume, state.display());
            let refused = |why: &dyn fmt::Display| short(&format_args!("{named}: {why}"));
            let own = own_lock(lock, state, swept).map_err(|why| refused(&why))?;
            let mut report = Vec::new();
            let lent = own.lend_entry(entry).map_err(|unlent| match unlent {
                Unlent::Mapped => refused(
                    &"the mappings record a volume, and an owner of a range has the drive's",
                ),
                _ => refused(&Unprovisioned::Mappings),
            });
            let role = Role::Owner {
                owner,
                key: made.key,
            };
            let own_made = lent.and_then(|()| {
                let own_made = self.prepared(&own, signs, role, &mut report);
                own_made.map_err(|ended| refused(&ended))
            });
            swept.push((state.clone(), report));
            prepared.push((own_made?, own, named));
        }
        let root = self.published(lock, made);
        let mut words = root
            .map(|wrote| written(&FILES, &wrote))
            .map_err(|ended| short(&ended))?;
        for (own_made, own, named) in &prepared {
            let wrote = self.published_in(own, own_made);
            let wrote = wrote.map_err(|ended| short(&format_args!("{named}: {ended}")))?;
            words += &format!("; {named}: {}", written(&FILES[1..], &wrote));
        }
        Ok(format!("{words}; {SEVERAL}"))
    }

    /// The words on which owners' assignments stand, each looked up below the directory that `lock` holds.
    fn assigned(&self, lock: &OwnerLock) -> String {
        let look = |state: &PathBuf| {
            let (_, name) = HeldDirectory::split(state)?;
            let directory = lock.directory().subdirectory(name)?;
            directory.link_metadata(OsStr::new(ASSIGNMENT_NAME))
        };
        let looks: Vec<Option<bool>> = (self.owners.iter())
            .map(|state| linked(look(state)))
            .collect();
        let of = |found: Option<bool>| {
            let owners = looks.iter().enumerate().filter(|(_, look)| **look == found);
            let owners: Vec<String> = owners.map(|(owner, _)| owner.to_string()).collect();
            match owners.is_empty() {
                true => "none".to_owned(),
                false => owners.join(", "),
            }
        };
        let (stands, absent) = (of(Some(true)), of(Some(false)));
        let mut words =
            format!("owners whose assignment stands: {stands}; owners with none: {absent}");
        if looks.contains(&None) {
            words += &format!(
                "; owners whose assignment's name cannot be read: {}",
                of(None)
            );
        }
        words
    }

    /// What the look at each of [`FILES`] finds now, in their order, by [`linked`]: what a provision that
    /// ended short left standing.
    fn stand(&self, lock: &OwnerLock) -> [Option<bool>; 3] {
        FILES.map(|file| linked(self.look(lock, file)))
    }
}

/// The words on which of the three files stand, by [`Provision::stand`], for a provision that ended short. A
/// file whose look failed is named apart and is counted neither as standing nor as absent.
fn standing(stand: [Option<bool>; 3]) -> String {
    let found = |look: Option<bool>| -> Vec<String> {
        let files = FILES.iter().zip(stand);
        let found = files.filter(|(_, stands)| *stands == look);
        found.map(|(file, _)| file.to_string()).collect()
    };
    let (stands, unread) = (found(Some(true)), found(None));
    let mut words = match (stands.is_empty(), unread.is_empty()) {
        (true, true) => "none of the three files stands".to_owned(),
        (true, false) => "none of the three files is read as standing".to_owned(),
        (false, _) => format!("of the three files these stand: {}", stands.join(", ")),
    };
    if !unread.is_empty() {
        words += &format!("; the names of these cannot be read: {}", unread.join(", "));
    }
    words
}

/// Each of `files` with whether it was written or kept, by `wrote`.
fn written(files: &[File], wrote: &[bool]) -> String {
    let each = |(file, wrote): (&File, &bool)| match wrote {
        true => format!("{file} written"),
        false => format!("{file} kept"),
    };
    let files: Vec<String> = files.iter().zip(wrote).map(each).collect();
    files.join(", ")
}

/// The line of a provision's end for its operator. For one that ran to its end: each of [`FILES`], in their
/// order, with whether it was written or kept. For one that ended short: why, and behind it which of the three
/// files stand by `stand`, which is read only then (WHAT-STANDS). Under another directory's lock the line
/// says so and nothing of what stands: the two files of the state directory are read through the lock.
fn line(
    ended: Result<[bool; 3], Unprovisioned>,
    stand: impl FnOnce() -> [Option<bool>; 3],
) -> Result<String, String> {
    match ended {
        Ok(wrote) => Ok(written(&FILES, &wrote)),
        Err(Unprovisioned::Lock) => Err(Unprovisioned::Lock.to_string()),
        Err(ended) => Err(format!("{ended}; {}", standing(stand()))),
    }
}

/// A provision that [`lab_provision`] admitted, for a lab build's `init` to write under the owner lock and for
/// its `reset` to empty the volume's records under it.
#[cfg(kestrike_lab)]
#[derive(Debug)]
pub struct LabProvision(Provision);

/// The provision of a lab host for the configuration at `path`, on `host`, with the configuration the loader
/// read from that path. The loader reads the configuration through one descriptor and the admission resolves
/// `path` a second time for the walk of its place, so the place that is checked and the configuration that
/// is admitted are one file's only while no process of the same user or of root retargets a link on that
/// path between the two: the admission guards its paths against other users alone. It
/// writes nothing and takes no lock (PLACES-BEFORE-LOCK, PROVISION-LOADS).
///
/// # Errors
///
/// The loader's refusal of the configuration, then the refusal of its places or of its clients' keys, each
/// as the text its caller prints to its operator: a refused configuration, ahead of the owner lock.
#[cfg(kestrike_lab)]
pub fn lab_provision(path: &Path, host: &Host) -> Result<(LabProvision, Config), String> {
    let config = Config::load(path).map_err(|refusal| format!("{refusal:?}"))?;
    let provision =
        Provision::admitted(path, &config, host).map_err(|refused| refused.to_string())?;
    Ok((LabProvision(provision), config))
}

#[cfg(kestrike_lab)]
impl LabProvision {
    /// Writes, each only where absent, the principal key file, the host key from the system's entropy and the
    /// assignment signed under that key for the host's `instance` and its zone `az`, under `lock`, the owner
    /// lock of the configuration's state directory (ONLY-WHEN-ABSENT, ONE-WRITER). A file that stands is kept
    /// only where a start accepts it (KEPT-LOADS). Returns the line for the caller's
    /// operator: each of the three files, in the order written, with whether it was written or kept. Where the
    /// configuration names several owners it does so for the root and for each owner's directory (EACH-OWNER), and the
    /// line names each owner's files behind the root's. The second value holds what the staging sweeps of each
    /// directory report, by the directory's path.
    ///
    /// The caller reads `instance` and `boot` in one read of the host's identity, by the reader the binder
    /// stamps its record by and a start compares it by ([`Host::shown_instance_and_boot`]), ahead of the
    /// lock. The provision takes them as
    /// given and holds them to the instance and the boot the mappings under `lock` were written on, and to
    /// nothing else: a caller that passed the mappings' own pair would sign for a state directory carried
    /// from another host or left by another boot. The mappings name the volume the assignment is signed for,
    /// so they are read under the rule the host key is read under: a mappings file that another user than
    /// the state directory's owner or root owns, or that group or others can write, ends the provision with
    /// nothing written. The zone is the caller's word too, read from the host's
    /// metadata: admission takes the assignment only where it names the zone that metadata reports, so an
    /// assignment that stands for another zone is refused and never kept. An assignment that stands is held
    /// to the whole admission a start runs over it, so one whose deletion observation that admission refuses
    /// for the reach of the mappings' volume is refused as well.
    ///
    /// # Errors
    ///
    /// Why the provision ended short, as the text its caller prints to its operator, with what stands on disk
    /// for a write that failed (WHAT-STANDS) and, behind it, which of the three files stand.
    pub fn write(
        self,
        lock: &OwnerLock,
        (instance, boot): (&str, &str),
        az: &str,
    ) -> (Result<String, String>, Swept) {
        let signs = Signs { instance, boot, az };
        self.0.each(lock, signs, crate::entropy::os_entropy)
    }

    /// `init` with `none`, for a host that binds no volume: writes, each only where absent, the principal key
    /// file and the host key from the system's entropy, under `lock`, the owner lock of the configuration's
    /// state directory, and signs no assignment. A host key that stands is kept and never drawn again, so the
    /// assignment that a later [`write`](Self::write) signs, once the mappings name a volume, verifies under the
    /// key this call laid, and the report key the zone's directory lists for the host stays the host's own.
    /// Returns the line for the caller's operator, which names the two files, each as written or kept, and
    /// says that no assignment is signed, and what the staging sweep reports.
    ///
    /// It writes only where, under the lock, the record of the state directory is absent, by its read and by
    /// a look at its name, or is of `instance` and `boot`, read as [`write`](Self::write) has them, and binds
    /// no volume; where the state directory is no owner's below a drive's record; and where nothing stands at
    /// the assignment's name. A record that binds a volume, one that does not read, one of another instance or
    /// boot and an assignment that stands, whatever it names, end the call with nothing written: a host with
    /// an assignment holds a volume or held one. A configuration that names several owners ends it as well.
    /// A host key with no assignment starts no owner and serves nothing: a start reads the assignment beside it.
    ///
    /// # Errors
    ///
    /// Why the call ended short, as the text its caller prints to its operator, with which of the three files
    /// stand behind it.
    pub fn write_unbound(
        self,
        lock: &OwnerLock,
        (instance, boot): (&str, &str),
    ) -> (Result<String, String>, Swept) {
        // No zone: the form signs nothing, and the zone is read only for an assignment.
        let signs = Signs {
            instance,
            boot,
            az: "",
        };
        self.0.keyed(lock, signs, crate::entropy::os_entropy)
    }

    /// A lab cycle's reset under `lock`, the owner lock of the state directory whose places were admitted:
    /// the store's records, their watermark and the volume's local records go, the supervisor's record and
    /// the open file are emptied in place where they stand, the host's identity stays, and
    /// nothing is seeded, as [`emptied_with`] states it; over a store with no shard record whose next open is
    /// refused for an entry the reset would remove ahead of the local records, the reset refuses instead
    /// and removes nothing. The admitted places stood outside the store directory at
    /// the admission, so the reset removes neither the configuration nor its key file while the paths stay as
    /// they were admitted (PLACES-BEFORE-LOCK). The places are judged once, at the admission: the state
    /// directory is held to the lock, through the descriptor the provision holds of it, and the store
    /// directory, where one stood at the admission, to the descriptor the provision holds of it from then on:
    /// a reset that finds another directory under the store's name, one made there behind the admitted
    /// one's removal among them, removes nothing. The store directory is
    /// resolved by its name under the lock, once for that comparison and again by the removals, and the
    /// key file is held through the descriptor the admission's walk left of its directory and by its path
    /// as well; a store directory made where none stood at the admission was judged
    /// against no place. Whatever was judged, the reset compares each entry it is about to remove, of the
    /// store directory and of the local records, with the configuration and the key file by device and
    /// inode, and removes nothing where an entry is one of them under another name. A move of the configuration
    /// or of the store directory between the comparison and the removals, behind the
    /// admission, which the same user or root can make, is
    /// not seen, and it asks for a new admission. The caller holds
    /// the owner lock, so no owner process runs over the directory meanwhile, and holds it exclusively, so
    /// no client of the store that borrows this lock lives across the reset: the lab door's documentation
    /// holds that to a compile error. A reset ends the store cycle. The store ties a value read through a
    /// client, and every witness built on such a value, to no cycle, and a record made behind a reset starts
    /// again at its first version, so the caller discards every such value ahead of the reset and uses none
    /// behind it; no code holds a caller to that duty. Where the configuration names several owners the reset takes
    /// each owner's lock too and removes the local records of each `owner.<k>`. Returns the count of entries
    /// removed, and what the lock of each owner's directory swept there, by the directory's path.
    ///
    /// # Errors
    ///
    /// As the text its caller prints to its operator: another directory's lock, with nothing removed; another
    /// store directory than the admitted one under the lock, with nothing removed; a configuration that no
    /// longer stands at its path, with nothing removed; an owner's lock that is refused, with nothing removed; a
    /// record file of the supervisor that is no regular
    /// file with one link, or is a kept file under another name, with nothing removed; then
    /// the failures of [`emptied_with`], and behind them a record file that did not empty.
    pub fn reset(self, lock: &mut OwnerLock) -> (Result<usize, String>, Swept) {
        let mut swept = Vec::new();
        (self.0.reset_swept(lock, &mut swept), swept)
    }
}

#[cfg(test)]
#[path = "provision_tests.rs"]
pub(crate) mod tests;
