//! The host's table of owner budgets: one entry in the device lock directory for each running owner.
//!
//! - BUDGETS-SUMMED: [`OwnerBudgets::enter`] holds [`TABLE_LOCK`] from the directory listing through its
//!   entry write. It adds the caller's bytes to the bytes of each entry whose owner runs and makes the
//!   caller's entry only when the sum is at most the host's `MemTotal`. A later call counts an earlier
//!   caller's bytes while that caller holds its entry's lock.
//! - ENTRY-HELD: an owner holds an exclusive lock on its entry's open file while its [`OwnerBudgets`] lives.
//!   The kernel ends that lock when the owner's process ends. `enter` counts each locked entry.
//! - WHAT-STANDS-COUNTS: `enter` counts the bytes of an unlocked entry while the start's directory named in
//!   the file beside the entry contains an entry. `enter` treats the unlocked entry's
//!   processor as free. `enter` also counts the unlocked entry's bytes when the file beside it does not read or
//!   contains a malformed held-directory record. Where such a file or such a
//!   directory stands and the unlocked entry's own line does not read, or holds no line of an owner, the charge is not
//!   known: the entry and the file stay, and the start is refused with the error. `enter` removes every other unlocked
//!   entry with no read of its line.
//! - HELD-BESIDE: an entry is one line. [`names_held`] writes the start's held directory into a file of its
//!   own, named by the entry's name and [`HELD_SUFFIX`], and links that file into the table whole and locked.
//!   An entry names one start's directory, or its range's in a process of several owners, and `names_held` returns
//!   `InvalidInput` for a second.
//!   The owner holds the file's lock as long as its entry's. `enter` reads a locked file beside a locked
//!   entry as one line and removes a file whose lock it takes beside a locked entry, since that file's
//!   writer ended and the entry is a later owner's.
//! - PROCESSOR-TAKEN: while it holds [`TABLE_LOCK`], [`OwnerBudgets::enter`] chooses the caller's processor, binds
//!   the calling thread to it and writes it into the caller's entry. A free processor is a permitted processor
//!   that no locked entry names. The owner's processor lies below `spdk_sys::RTE_MAX_LCORE`, and `enter` gives
//!   `spread` the free processors below that limit. `enter` uses the processors returned by `spread` as candidates,
//!   restricting them to the controller's node when that node contains at least one of them. `enter` takes
//!   [`Seating::standing`] if it is a candidate and the highest candidate otherwise.
//!   [`OwnerBudgets::enter_standing`] gives `spread` [`Seating::standing`] alone where that processor is free and
//!   no running owner's check file names it, so no node's bytes and no node's pages lead such a start to another one.
//!   A later call reads the locked entry and takes another processor. When the bind returns
//!   `Ok(Some(refused))`, `enter` writes the entry and appends a line containing `refused` to `seat.said`.
//! - NODES-SPREAD: for each node represented by a processor it is given, `spread` sums the recorded bytes of
//!   entries not marked ended, assigning each to its named processor's node or to node 0 if it names no
//!   processor. An entry starts with the `bytes` passed to `enter`; [`OwnerBudgets::grow`] can increase it. If
//!   any candidate node's supplied count of free 2 MiB hugepages covers [`Seating::arena`], `spread` drops each
//!   node whose count reads below that. It returns the free processors of the remaining nodes with the smallest
//!   sum. A retained ended entry holds no processor and adds nothing to any node's sum. Its bytes count against
//!   the host's `MemTotal` in `admits`, in `grow` and in another owner's `enter`, but not in an `enter` under its own
//!   owner's name. Hugepages still allocated to files are not free on the nodes that supply them.
//! - RECOVERY-APART: a seat's recovery set contains the free processors remaining immediately after `enter`
//!   selects the owner's processor. Processors in that recovery set remain available to later owners. A start
//!   with at least two permitted processors and exactly one free takes the free processor; its recovery set
//!   contains the caller's other permitted processors, each of which a locked entry names.
//! - PROCESS-JUDGED: [`OwnerBudgets::admits`] performs a read-only admission check under [`TABLE_LOCK`] for a
//!   process of several owners. Each owner of such a process needs [`OWNER_PROCESSORS`] processors of its share that
//!   no running owner polls on and no check file names. [`OwnerBudgets::enter_of`] judges that need again under the
//!   [`TABLE_LOCK`] of the owner's own entry and takes the owner's processors among them. `admits` counts the bytes of
//!   each ended entry whose files stand, those of the process's own earlier start among them, and takes such an
//!   entry's processor as free. So the process asks it behind the lift that gives its earlier start's files back.
//! - KEPT-COUNTED: [`OwnerBudgets::grow`] adds bytes to the caller's entry under [`TABLE_LOCK`].

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::fmt::{self, Display};
use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use super::held_directory::HeldDirectory;
use super::host::Host;
use super::kind::DeviceKind;
use super::lock::{lock_directory_entry, open_directory};
use super::mappings::canonical_bdf;
use crate::native::DmaObserved;
use crate::storage::AttachShape;

/// BUDGETS-SUMMED: the name of the table's lock in the device lock directory.
pub(super) const TABLE_LOCK: &str = "budgets.lock";

/// An entry's name is this prefix followed by a canonical decimal `u32`.
const ENTRY_PREFIX: &str = "budgets.";

/// HELD-BESIDE: the name of the file beside an entry is the entry's name followed by this suffix.
const HELD_SUFFIX: &str = ".held";

const CHECKS_SUFFIX: &str = ".checks";

const CHECKS_BYTES: u64 = 4096;

/// The maximum length of an entry's line in bytes.
const ENTRY_BYTES: u64 = 4096;

/// HELD-BESIDE: the maximum length in bytes of the line of a file beside an entry. `escape_ascii` writes one
/// byte of a path as four bytes at most, and the native library takes a path shorter than 4,096 bytes.
const HELD_BYTES: u64 = 4 * 4096;

/// BUDGETS-SUMMED: the longest wait for [`TABLE_LOCK`].
const TABLE_WAIT: Duration = Duration::from_secs(10);

const TABLE_POLL: Duration = Duration::from_millis(5);

/// The length in bytes of one 2 MiB hugepage.
const HUGEPAGE: u64 = 2 << 20;

pub const OWNER_PROCESSORS: usize = 2 + CHECKERS;

const CHECKERS: usize = AttachShape::body_checkers(DeviceKind::Nvme, None, None);

/// The native environment's probe takes this many bytes of its heap of 2 MiB hugepages.
pub const PROBE_HEAP: u64 = 1_974_208;

/// Each owner's port uses this many bytes of the native environment's heap.
pub const PORT_HEAP: u64 = 622_016;

/// The thread that holds the drive of several owners maps this many 2 MiB hugepages for its own arena, on
/// [`HOLDER_NODE`].
const HOLDER_PAGES: u64 = 1;

const HOLDER_NODE: u32 = 0;

/// ENTRY-HELD: one owner's entry in the host's table. The entry's lock lasts as long as its open file.
#[derive(Debug)]
pub struct OwnerBudgets {
    file: File,
    /// After [`names_held`] links the file beside the entry, `_held` keeps the file locked for the lifetime of
    /// `OwnerBudgets`.
    _held: Arc<OnceLock<File>>,
    _checks: Option<File>,
    seat: Seat,
    name: String,
    bytes: u64,
}

struct Entered {
    table: HeldDirectory,
    name: String,
    inode: u64,
    held: Arc<OnceLock<File>>,
}

thread_local! {
    static ENTERED: RefCell<Option<Entered>> = const { RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// A case fails the calling thread's next read of an ended owner's line with this errno.
    pub(super) static UNREAD_ENTRY: std::cell::Cell<Option<i32>> = const { std::cell::Cell::new(None) };
}

impl Drop for OwnerBudgets {
    fn drop(&mut self) {
        let inode = self.file.metadata().ok().map(|found| found.ino());
        ENTERED.with_borrow_mut(|entered| {
            if entered.as_ref().map(|entered| entered.inode) == inode {
                *entered = None;
            }
        });
    }
}

/// `named_under` returns the highest start number that the [`HELD_SUFFIX`] files of the thread's table record
/// directly under `owner`.
pub(super) fn named_under(owner: &Path) -> io::Result<Option<u64>> {
    ENTERED.with_borrow(|entered| {
        let Some(entered) = entered else {
            return Ok(None);
        };
        let beside = |name: &[u8]| name.ends_with(HELD_SUFFIX.as_bytes());
        let mut highest = None;
        for name in entered.table.names_where(beside)? {
            let text = match entered.table.regular(&name, false) {
                Ok(file) => match Host::fitting(&file, HELD_BYTES) {
                    // The scan counts an entry containing invalid UTF-8 as an entry without a held-directory reference.
                    Err(other) if other.kind() == io::ErrorKind::InvalidData => None,
                    read => read?,
                },
                Err(gone) if gone.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error),
            };
            let dir = text.and_then(|text| read_held(&text));
            let dir = dir.filter(|dir| dir.parent() == Some(owner));
            let number = dir.as_deref().and_then(Path::file_name);
            highest = highest.max(number.and_then(|name| super::canonical_number(name.as_bytes())));
        }
        Ok(highest)
    })
}

pub(super) fn names_held(dir: &Path) -> io::Result<()> {
    ENTERED.with_borrow_mut(|entered| {
        let Some(entered) = entered.as_mut() else {
            return Ok(());
        };
        let line = format!("{}\n", dir.as_os_str().as_bytes().escape_ascii());
        let fits = u64::try_from(line.len()).is_ok_and(|line| line <= HELD_BYTES);
        let found = entered.table.link_metadata(OsStr::new(&entered.name))?;
        let named = entered.held.get().is_some();
        if found.ino() != entered.inode || named || !fits || !dir.is_absolute() {
            let refused = format!(
                "the entry {} takes no held directory: it is another file than this owner's, it names a \
                 start's directory already, the directory's line exceeds {HELD_BYTES} bytes, or the \
                 directory's path is relative",
                entered.name
            );
            return Err(io::Error::new(io::ErrorKind::InvalidInput, refused));
        }
        let beside = format!("{}{HELD_SUFFIX}", entered.name);
        let beside = OsStr::new(&beside);
        let mut held = entered.table.unnamed()?;
        held.lock()?;
        held.write_all(line.as_bytes())?;
        match entered.table.link(&held, beside) {
            // A file that stands under the name while this owner holds the entry's lock is an ended owner's.
            Err(stands) if stands.kind() == io::ErrorKind::AlreadyExists => {
                entered.table.unlink(beside)?;
                entered.table.link(&held, beside)?;
            }
            linked => linked?,
        }
        let _ = entered.held.set(held);
        Ok(())
    })
}

/// What a start needs beyond one free processor of its permitted ones.
#[derive(Clone, Copy)]
pub(super) enum Need {
    /// The processors that one of several owners takes of its share: the count of owners and this owner's index.
    Share(u8, u8),
    /// [`Seating::standing`] for the start's own thread, which can take no other processor.
    Standing,
}

#[derive(Clone, Copy)]
pub struct Seating<'a> {
    pub permitted: &'a [u32],
    pub standing: u32,
    pub controller: Option<&'a str>,
    /// NODES-SPREAD: the length in bytes of the 2 MiB hugepages that the caller's arena maps.
    pub arena: u64,
    pub checks: usize,
    /// `Ok(Some(refused))` means the processor bind succeeded, but the kernel refused `MPOL_LOCAL`.
    pub bind: &'a dyn Fn(u32) -> io::Result<Option<io::Error>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seat {
    processor: u32,
    node: Option<u32>,
    recovery: Vec<u32>,
    checks: Vec<u32>,
    shares: Option<String>,
    said: Vec<String>,
}

impl Seat {
    pub fn processor(&self) -> u32 {
        self.processor
    }

    pub fn node(&self) -> Option<u32> {
        self.node
    }

    pub fn recovery(&self) -> &[u32] {
        &self.recovery
    }

    pub fn checks(&self) -> &[u32] {
        &self.checks
    }

    /// `Some` names the running owners whose check files claim the sole processor in [`Seat::checks`].
    pub fn shares(&self) -> Option<&str> {
        self.shares.as_deref()
    }

    pub fn said(&self) -> &[String] {
        &self.said
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counted {
    pub name: String,
    pub bytes: u64,
    pub processor: Option<u32>,
    /// WHAT-STANDS-COUNTS: the owner's process ended and its start's directory holds an entry.
    pub ended: bool,
}

/// [`OwnerBudgets::enter`] returns a `BudgetsRefusal` when it refuses a start.
#[derive(Debug)]
pub enum BudgetsRefusal {
    /// The read of the host's `MemTotal` failed.
    Memory(io::Error),
    /// An operation on [`TABLE_LOCK`], the device lock directory, or a budget entry failed.
    Table {
        locks: PathBuf,
        entry: Option<String>,
        failed: io::Error,
    },
    /// The byte counts in `standing` and `start` total more than `host` (`MemTotal` in bytes). `standing`
    /// holds the name and the bytes of each entry whose owner runs, and `start` holds the caller's.
    Over {
        host: u64,
        standing: Vec<(String, u64)>,
        start: (String, u64),
    },
    Processors {
        permitted: usize,
        free: usize,
        /// The free processors below `spdk_sys::RTE_MAX_LCORE`.
        cores: usize,
        standing: Vec<(String, Option<u32>)>,
        start: String,
    },
    Bind {
        processor: u32,
        failed: io::Error,
    },
    /// [`OwnerBudgets::grow`] refuses the increase for entry `kept.0` when its additional `kept.1` bytes and
    /// the bytes in `standing` total more than `host`.
    Kept {
        host: u64,
        standing: Vec<(String, u64)>,
        kept: (String, u64),
    },
    /// [`OwnerBudgets::admits`] reports `short` when it refuses a process with `owners` owners.
    Owners {
        owners: u8,
        short: Short,
    },
}

/// PROCESS-JUDGED: the resource that a process of several owners lacks.
#[derive(Debug)]
pub enum Short {
    /// `standing` and `bytes` for each owner total more than `host` (`MemTotal` in bytes).
    Memory {
        host: u64,
        standing: Vec<(String, u64)>,
        bytes: u64,
    },
    Processors {
        owner: u8,
        permitted: usize,
        free: usize,
        cores: usize,
        /// The processors of the share that running owners' check files name. `free` and `cores` leave them out.
        checks: Vec<u32>,
        standing: Vec<(String, Option<u32>)>,
    },
    /// The arenas of the owners seated on `node`, with the `holder` pages of the thread that holds the drive,
    /// map `asked` 2 MiB hugepages. `free` is the node's free count, or `None` when the read fails.
    Pages {
        node: u32,
        asked: u64,
        holder: u64,
        free: Option<u64>,
    },
    /// The owners' arenas map `arenas` 2 MiB hugepages, the thread that holds the drive maps `holder`, the
    /// native environment's heap takes `heap` bytes, and the list of a start that keeps its memory in named
    /// files takes `list`.
    /// `free` sums the free 2 MiB hugepages reported by nodes, or holds `None` if every node count is
    /// unavailable.
    Pool {
        arenas: u64,
        holder: u64,
        heap: u64,
        list: u64,
        free: Option<u64>,
    },
}

impl Display for BudgetsRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Memory(failed) => write!(f, "the host's memory does not read: {failed}"),
            Self::Table {
                locks,
                entry,
                failed,
            } => {
                write!(
                    f,
                    "the host's table of owner budgets in {}",
                    locks.display()
                )?;
                if let Some(entry) = entry {
                    write!(f, ", entry {entry}")?;
                }
                write!(f, ": {failed}")
            }
            Self::Over {
                host,
                standing,
                start: (name, bytes),
            } => {
                let sum = summed(standing, *bytes);
                write!(
                    f,
                    "the host reports {host} bytes of memory, fewer than the {sum} bytes the budgets of its \
                     owners admit:"
                )?;
                for (name, bytes) in standing {
                    write!(f, " {name} {bytes} bytes,")?;
                }
                write!(f, " this start's {name} {bytes} bytes")
            }
            Self::Processors {
                permitted,
                free,
                cores,
                standing,
                start,
            } => {
                write!(
                    f,
                    "this start's permitted processors number {permitted} and the host's running owners leave \
                     {free} of them free, where a start takes one free processor for its owner and a second \
                     permitted one for its recovery:"
                )?;
                if *free > 0 && *cores == 0 {
                    let limit = spdk_sys::RTE_MAX_LCORE;
                    write!(
                        f,
                        " none of the free ones lies below {limit}, the native environment's limit on a \
                         core's number, and an owner's processor lies below it;"
                    )?;
                }
                for (name, processor) in standing {
                    match processor {
                        Some(processor) => write!(f, " {name} holds processor {processor},")?,
                        None => write!(f, " {name} holds a processor its entry does not name,")?,
                    }
                }
                write!(f, " this start's {start} holds none")
            }
            Self::Bind { processor, failed } => {
                write!(f, "the bind to processor {processor}: {failed}")
            }
            Self::Kept {
                host,
                standing,
                kept: (name, kept),
            } => {
                let sum = summed(standing, *kept);
                write!(
                    f,
                    "the host reports {host} bytes of memory, fewer than the {sum} bytes of its owners' \
                     budgets and of the {kept} bytes that {name} keeps mapped behind its end:"
                )?;
                let entries: Vec<String> = standing.iter().map(entry_words).collect();
                write!(f, " {}", entries.join(", "))
            }
            Self::Owners { owners, short } => match short {
                Short::Memory {
                    host,
                    standing,
                    bytes,
                } => {
                    let asked = u128::from(*bytes) * u128::from(*owners);
                    let sum = summed(standing, 0) + asked;
                    write!(
                        f,
                        "the host reports {host} bytes of memory, fewer than the {sum} bytes the budgets of \
                         its owners admit:"
                    )?;
                    for (name, bytes) in standing {
                        write!(f, " {name} {bytes} bytes,")?;
                    }
                    write!(f, " this start's {owners} owners {bytes} bytes each")
                }
                Short::Processors {
                    owner,
                    permitted,
                    free,
                    cores,
                    checks,
                    standing,
                } => {
                    let limit = spdk_sys::RTE_MAX_LCORE;
                    write!(
                        f,
                        "owner {owner} of this start's {owners} owners takes {OWNER_PROCESSORS} processors of its \
                         share, for its thread, its recovery helpers and its {CHECKERS} checking threads; \
                         the host's running owners leave {free} of the share's {permitted} permitted \
                         processors free, {cores} of them below {limit}, the native environment's limit on \
                         a core's number, below which the owner's thread takes its own;"
                    )?;
                    for (name, processor) in standing {
                        match processor {
                            Some(processor) => write!(f, " {name} holds processor {processor},")?,
                            None => {
                                write!(f, " {name} holds a processor its entry does not name,")?
                            }
                        }
                    }
                    if !checks.is_empty() {
                        write!(
                            f,
                            " the body checks of running owners hold processors {checks:?},"
                        )?;
                    }
                    write!(f, " this owner has not started")
                }
                Short::Pages {
                    node,
                    asked,
                    holder,
                    free,
                } => {
                    let alone = holder == asked;
                    let beside = match holder {
                        0 => "",
                        _ => " and the page of the thread that holds the drive",
                    };
                    match alone {
                        true => write!(
                            f,
                            "the page of the thread that holds the drive asks {asked} free 2 MiB hugepage of \
                             node {node}, "
                        )?,
                        false => write!(
                            f,
                            "the arenas of this start's {owners} owners{beside} ask {asked} free 2 MiB \
                             hugepages of node {node}, "
                        )?,
                    }
                    match free {
                        Some(free) if alone => write!(
                            f,
                            "which reports {free}: that page stands on this node wherever the owners' arenas \
                             stand"
                        ),
                        Some(free) => write!(
                            f,
                            "which reports {free}: each owner's arena stands whole on one node, and no \
                             node with a free processor holds the pages of one arena more"
                        ),
                        None => write!(f, "whose count of free 2 MiB hugepages does not read"),
                    }
                }
                Short::Pool {
                    arenas,
                    holder,
                    heap,
                    list,
                    free,
                } => {
                    let pages = heap.div_ceil(HUGEPAGE);
                    let asked = arenas.saturating_add(*holder).saturating_add(pages);
                    let asked = asked.saturating_add(*list);
                    let beside = match holder {
                        0 => String::new(),
                        held => format!("{held} for the thread that holds the drive, "),
                    };
                    let listed = match list {
                        0 => String::new(),
                        page => {
                            format!(
                                "{page} for the list of a start that keeps its memory in named files, "
                            )
                        }
                    };
                    write!(
                        f,
                        "this start's {owners} owners ask {asked} free 2 MiB hugepages of the host, {arenas} \
                         for their arenas, {beside}and {pages} for the {heap} bytes of the native \
                         environment's heap, {PROBE_HEAP} for its probe and {PORT_HEAP} for each owner's port, \
                         {listed}"
                    )?;
                    match free {
                        Some(free) => write!(f, "and the host's nodes report {free}"),
                        None => write!(f, "and no node's count of free 2 MiB hugepages reads"),
                    }
                }
            },
        }
    }
}

impl std::error::Error for BudgetsRefusal {}

fn entry_words((name, bytes): &(String, u64)) -> String {
    format!("{name} {bytes} bytes")
}

/// A `u128` holds the sum of 2^64 `u64` values.
fn summed(standing: &[(String, u64)], bytes: u64) -> u128 {
    standing
        .iter()
        .fold(u128::from(bytes), |sum, (_, held)| sum + u128::from(*held))
}

impl OwnerBudgets {
    /// Records `bytes` and the chosen processor for `owner` in the budget table under `locks`. An entry is one
    /// line: `bytes`, the processor and the `escape_ascii` encoding of the `owner` path bytes, each
    /// separated by one space.
    ///
    /// # Errors
    ///
    /// - [`BudgetsRefusal::Memory`] when the read of `MemTotal` fails, before any access to `locks`.
    /// - [`BudgetsRefusal::Over`] when `bytes` plus the standing byte counts exceeds `MemTotal`.
    /// - [`BudgetsRefusal::Processors`] when no permitted processor is free, or when `seating.permitted` holds
    ///   fewer than two processors.
    /// - [`BudgetsRefusal::Bind`] when `seating.bind` fails. A successful bind is a prerequisite for writing
    ///   the entry.
    pub fn enter(
        host: &Host,
        locks: &Path,
        owner: &Path,
        bytes: u64,
        seating: &Seating<'_>,
    ) -> Result<Self, BudgetsRefusal> {
        Self::enter_within(host, locks, owner, bytes, seating, None, TABLE_WAIT)
    }

    /// [`OwnerBudgets::enter`] for a start whose thread can take [`Seating::standing`] alone. The other permitted
    /// processors serve its recovery. Where `seating.standing` is free, lies below `spdk_sys::RTE_MAX_LCORE` and
    /// stands in no running owner's check file, it is the start's one candidate. Otherwise the start chooses as
    /// under `enter`, and `seating.bind` refuses a processor that the thread cannot take.
    ///
    /// # Errors
    ///
    /// Those of `enter`.
    pub fn enter_standing(
        host: &Host,
        locks: &Path,
        owner: &Path,
        bytes: u64,
        seating: &Seating<'_>,
    ) -> Result<Self, BudgetsRefusal> {
        let need = Some(Need::Standing);
        Self::enter_within(host, locks, owner, bytes, seating, need, TABLE_WAIT)
    }

    /// [`OwnerBudgets::enter`] for owner `index` of a process of `owners`, whose share is `seating.permitted`.
    ///
    /// # Errors
    ///
    /// Those of `enter`, and [`BudgetsRefusal::Owners`] with [`Short::Processors`] when the share of one of several
    /// owners fails the processor check of [`OwnerBudgets::admits`].
    pub fn enter_of(
        host: &Host,
        locks: &Path,
        owner: &Path,
        bytes: u64,
        seating: &Seating<'_>,
        (owners, index): (u8, u8),
    ) -> Result<Self, BudgetsRefusal> {
        let need = (owners > 1).then_some(Need::Share(owners, index));
        Self::enter_within(host, locks, owner, bytes, seating, need, TABLE_WAIT)
    }

    pub fn seat(&self) -> &Seat {
        &self.seat
    }

    /// Whether the table's scan takes `name` for an entry of the table or for a file beside one, by the
    /// table's rule of names ([`scanned`]). The scan unlinks an entry of the device lock directory under
    /// such a name once it reads its owner as ended, whatever wrote the entry, so the lab provision's
    /// admission refuses a configuration's files under such a name there.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "the lab provision's admission alone calls it")
    )]
    pub(crate) fn scans(name: &[u8]) -> bool {
        scanned(name).is_some()
    }

    /// Binds the calling thread to the entry's processor through `bind`.
    pub fn rebind(
        &self,
        bind: &dyn Fn(u32) -> io::Result<Option<io::Error>>,
    ) -> Result<Option<String>, BudgetsRefusal> {
        bound(self.seat.processor, bind)
    }

    /// `grow` records `self.bytes + kept` in the entry's line and preserves its processor.
    ///
    /// # Errors
    ///
    /// - [`BudgetsRefusal::Memory`] when the read of `MemTotal` fails, before any access to `locks`.
    /// - [`BudgetsRefusal::Kept`] when `kept` plus the standing byte counts, this entry's among them,
    ///   exceeds `MemTotal`. The entry keeps its line.
    pub fn grow(&mut self, host: &Host, locks: &Path, kept: u64) -> Result<(), BudgetsRefusal> {
        let total = memory(host)?;
        let at = refused(locks);
        let (table, _lock) = table(locks, TABLE_WAIT).map_err(|failed| at((None, failed)))?;
        let Standing {
            owners: standing, ..
        } = standing(&table, "").map_err(&at)?;
        if summed(&standing, kept) > u128::from(total) {
            return Err(BudgetsRefusal::Kept {
                host: total,
                standing,
                kept: (self.name.clone(), kept),
            });
        }
        let grown = self.bytes.checked_add(kept);
        let line =
            grown.map(|bytes| format!("{bytes} \"{}\" {}\n", self.seat.processor, self.name));
        let fits = |line: &String| u64::try_from(line.len()).is_ok_and(|len| len <= ENTRY_BYTES);
        let (Some(bytes), Some(line)) = (grown, line.filter(fits)) else {
            let refused =
                format!("the entry's line with {kept} bytes more exceeds {ENTRY_BYTES} bytes");
            let refused = io::Error::new(io::ErrorKind::InvalidInput, refused);
            return Err(at((None, refused)));
        };
        let written = self.file.write_all_at(line.as_bytes(), 0);
        written.map_err(|failed| at((None, failed)))?;
        self.bytes = bytes;
        Ok(())
    }

    /// `admits` checks whether a process of `owners` owners can start when each owner passes `bytes` and
    /// `seating` to [`OwnerBudgets::enter`].
    ///
    /// # Errors
    ///
    /// - [`BudgetsRefusal::Memory`] when the read of `MemTotal` fails, before any access to `locks`.
    /// - [`BudgetsRefusal::Owners`] with [`Short::Memory`] when `bytes` for each owner plus the standing byte
    ///   counts exceeds `MemTotal`.
    /// - [`BudgetsRefusal::Owners`] with [`Short::Pages`] when a node has fewer free 2 MiB hugepages than its
    ///   owners' arenas and the page of the thread that holds the drive map. That page's node is judged where no
    ///   owner sits on it as well.
    /// - [`BudgetsRefusal::Owners`] with [`Short::Pool`] when the reported total of free 2 MiB hugepages is
    ///   unavailable or falls below `arenas + holder + heap.div_ceil(HUGEPAGE) + list` (saturating addition),
    ///   where `list` is one page on a host whose posture gives a device frames, for the list of a start that
    ///   keeps its memory in named files, and none elsewhere.
    pub fn admits(
        host: &Host,
        locks: &Path,
        owners: u8,
        bytes: u64,
        seating: &Seating<'_>,
    ) -> Result<(), BudgetsRefusal> {
        let total = memory(host)?;
        let at = refused(locks);
        let short = |short| BudgetsRefusal::Owners { owners, short };
        let (table, _lock) = table(locks, TABLE_WAIT).map_err(|failed| at((None, failed)))?;
        let mut standing = standing(&table, "").map_err(&at)?;
        let process = u128::from(bytes) * u128::from(owners);
        if summed(&standing.owners, 0) + process > u128::from(total) {
            return Err(short(Short::Memory {
                host: total,
                standing: standing.owners,
                bytes,
            }));
        }
        let shares = (0..owners).map(|index| share(seating.permitted, owners, index));
        let shares: Vec<BTreeSet<u32>> = shares.map(|own| own.into_iter().collect()).collect();
        let several = owners > 1;
        for (index, own) in (0..owners).zip(&shares) {
            if !standing.seats(own, several) {
                return Err(short(standing.unseated(index, own, several)));
            }
        }
        let arena = seating.arena.div_ceil(HUGEPAGE);
        let holder = if owners > 1 { HOLDER_PAGES } else { 0 };
        let mut asked: BTreeMap<u32, u64> = BTreeMap::from([(HOLDER_NODE, holder)]);
        for (index, own) in (0..owners).zip(&shares) {
            let (cores, free) = standing.clear(own, several);
            let left = |node: u32| {
                let taken = asked.get(&node).copied().unwrap_or(0);
                free_pages(host, node).map(|free| free.saturating_sub(taken))
            };
            let sets = (own, free.as_slice(), cores.as_slice());
            let named = (standing.processors.as_slice(), standing.checks.as_slice());
            let entries = (standing.owners.as_slice(), standing.ended.as_slice());
            let Some(seat) = seat(host, seating, sets, entries, named, &left) else {
                return Err(short(standing.unseated(index, own, several)));
            };
            let node = seat.node.unwrap_or(0);
            let sum = asked.get(&node).copied().unwrap_or(0).saturating_add(arena);
            let free = free_pages(host, node);
            if !free.is_some_and(|free| sum <= free) {
                return Err(short(Short::Pages {
                    node,
                    asked: sum,
                    holder: if node == HOLDER_NODE { holder } else { 0 },
                    free,
                }));
            }
            asked.insert(node, sum);
            let name = format!("owner {index} of this start");
            standing.owners.push((name, bytes));
            standing.processors.push(Some(seat.processor));
            standing.checks.push(Some(seat.checks));
            standing.ended.push(false);
        }
        let beside = asked.get(&HOLDER_NODE).copied().unwrap_or(0);
        let free = free_pages(host, HOLDER_NODE);
        if holder > 0 && !free.is_some_and(|free| beside <= free) {
            return Err(short(Short::Pages {
                node: HOLDER_NODE,
                asked: beside,
                holder,
                free,
            }));
        }
        let arenas = arena.saturating_mul(u64::from(owners));
        let heap = PROBE_HEAP + PORT_HEAP * u64::from(owners);
        // A start on a host with no IOMMU that contains its devices keeps its device memory in named files and lays its list of them in a page of its own, ahead of the library's heap.
        let list = u64::from(DmaObserved::read(host).frames() == Some(true));
        let beside = holder.saturating_add(heap.div_ceil(HUGEPAGE));
        let asked = arenas.saturating_add(beside).saturating_add(list);
        let free = NodePages::read(host).total();
        if !free.is_some_and(|free| asked <= free) {
            return Err(short(Short::Pool {
                arenas,
                holder,
                heap,
                list,
                free,
            }));
        }
        Ok(())
    }

    /// `nameable` returns the spelling of `owner` in an entry's line. A process of several owners asks it for each
    /// owner beside [`OwnerBudgets::admits`], which takes their count alone.
    ///
    /// # Errors
    ///
    /// [`BudgetsRefusal::Table`] with `InvalidInput` for an empty name and for one whose line with `bytes` and the
    /// longest processor exceeds [`ENTRY_BYTES`].
    pub fn nameable(locks: &Path, owner: &Path, bytes: u64) -> Result<String, BudgetsRefusal> {
        let name = owner.as_os_str().as_bytes().escape_ascii().to_string();
        let longest = format!("{bytes} \"{}\" {name}\n", u32::MAX);
        if name.is_empty() || !u64::try_from(longest.len()).is_ok_and(|len| len <= ENTRY_BYTES) {
            let long = format!("the owner's name is empty or its line exceeds {ENTRY_BYTES} bytes");
            let long = io::Error::new(io::ErrorKind::InvalidInput, long);
            return Err(refused(locks)((None, long)));
        }
        Ok(name)
    }

    pub fn counted(locks: &Path) -> Result<Vec<Counted>, BudgetsRefusal> {
        match open_directory(locks) {
            Err(absent) if absent.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            _ => {}
        }
        let at = refused(locks);
        let (table, _lock) = table(locks, TABLE_WAIT).map_err(|failed| at((None, failed)))?;
        let Standing {
            owners,
            processors,
            ended,
            ..
        } = standing(&table, "").map_err(at)?;
        let counted = owners.into_iter().zip(processors).zip(ended);
        Ok(counted
            .map(|(((name, bytes), processor), ended)| Counted {
                name,
                bytes,
                processor,
                ended,
            })
            .collect())
    }

    pub(super) fn enter_within(
        host: &Host,
        locks: &Path,
        owner: &Path,
        bytes: u64,
        seating: &Seating<'_>,
        need: Option<Need>,
        wait: Duration,
    ) -> Result<Self, BudgetsRefusal> {
        let total = host.total_memory().map_err(BudgetsRefusal::Memory)?;
        let name = Self::nameable(locks, owner, bytes)?;
        let at = refused(locks);
        if let Some(address) = seating.controller.filter(|address| !canonical_bdf(address)) {
            let refused =
                format!("the controller's address {address:?} is no canonical PCI address");
            let refused = io::Error::new(io::ErrorKind::InvalidInput, refused);
            return Err(at((None, refused)));
        }
        let (table, _lock) = table(locks, wait).map_err(|failed| at((None, failed)))?;
        let standing = standing(&table, &name).map_err(&at)?;
        // WHAT-STANDS-COUNTS: an ended entry under this start's own name counts against every other start.
        let counted = standing.owners.iter().zip(&standing.own);
        let counted = counted.filter(|(_, own)| !**own);
        let counted: Vec<(String, u64)> = counted.map(|(held, _)| held.clone()).collect();
        if summed(&counted, bytes) > u128::from(total) {
            return Err(BudgetsRefusal::Over {
                host: total,
                standing: counted,
                start: (name, bytes),
            });
        }
        let permitted: BTreeSet<u32> = seating.permitted.iter().copied().collect();
        if let Some(Need::Share(owners, index)) = need
            && !standing.seats(&permitted, true)
        {
            let short = standing.unseated(index, &permitted, true);
            return Err(BudgetsRefusal::Owners { owners, short });
        }
        let several = matches!(need, Some(Need::Share(..)));
        let (mut cores, free) = standing.clear(&permitted, several);
        let (clear, _) = standing.clear(&permitted, true);
        if matches!(need, Some(Need::Standing)) && clear.contains(&seating.standing) {
            cores = vec![seating.standing];
        }
        let sets = (&permitted, free.as_slice(), cores.as_slice());
        let named = (standing.processors.as_slice(), standing.checks.as_slice());
        let pages = |node: u32| free_pages(host, node);
        let entries = (standing.owners.as_slice(), standing.ended.as_slice());
        let Some(mut seat) = seat(host, seating, sets, entries, named, &pages) else {
            return Err(BudgetsRefusal::Processors {
                permitted: permitted.len(),
                free: free.len(),
                cores: cores.len(),
                standing: standing.running(),
                start: name,
            });
        };
        let processor = seat.processor;
        seat.said.extend(bound(processor, seating.bind)?);
        let line = format!("{bytes} \"{processor}\" {name}\n");
        let number = (0..=u32::MAX).find(|at| !standing.taken.contains(at));
        let number = number.ok_or_else(|| io::Error::other("every entry number is taken"));
        let number = number.map_err(|failed| at((None, failed)))?;
        let entry = format!("{ENTRY_PREFIX}{number}");
        let checks = checked(&table, &entry, &seat.checks).map_err(&at)?;
        #[cfg(test)]
        super::replay_control::act_ahead_of("budgetsSummed");
        let file = made(&table, &entry, &line).map_err(|failed| {
            if checks.is_some() {
                let _ = table.unlink(OsStr::new(&format!("{entry}{CHECKS_SUFFIX}")));
            }
            at(failed)
        })?;
        let inode = file
            .metadata()
            .map_err(|failed| at((Some(entry.clone()), failed)))?;
        let held = Arc::new(OnceLock::new());
        ENTERED.set(Some(Entered {
            table,
            name: entry,
            inode: inode.ino(),
            held: Arc::clone(&held),
        }));
        Ok(Self {
            file,
            _held: held,
            _checks: checks,
            seat,
            name,
            bytes,
        })
    }
}

pub fn share(permitted: &[u32], owners: u8, index: u8) -> Vec<u32> {
    let permitted: BTreeSet<u32> = permitted.iter().copied().collect();
    let own = permitted.into_iter().skip(usize::from(index));
    let step = usize::from(owners.max(1));
    own.step_by(step).filter(|_| index < owners).collect()
}

fn memory(host: &Host) -> Result<u64, BudgetsRefusal> {
    host.total_memory().map_err(BudgetsRefusal::Memory)
}

fn bound(
    processor: u32,
    bind: &dyn Fn(u32) -> io::Result<Option<io::Error>>,
) -> Result<Option<String>, BudgetsRefusal> {
    let policy = bind(processor).map_err(|failed| BudgetsRefusal::Bind { processor, failed })?;
    Ok(policy.map(|refused| {
        format!(
            "the owner's thread keeps the memory policy it had: the kernel refused MPOL_LOCAL \
             ({refused}); the start goes on, and where kernel.numa_balancing is on the kernel walks \
             this owner's memory on its threads"
        )
    }))
}

type Failed = (Option<String>, io::Error);

fn refused(locks: &Path) -> impl Fn(Failed) -> BudgetsRefusal + '_ {
    move |(entry, failed)| BudgetsRefusal::Table {
        locks: locks.to_owned(),
        entry,
        failed,
    }
}

fn controller_node(host: &Host, address: &str) -> Option<u32> {
    let stated = Host::attribute(&host.pci(address).join("numa_node"))?;
    super::canonical_number(stated.as_bytes())
}

/// The memory node of `processor`: the one `nodeN` entry of the processor's sysfs directory. It returns `None`
/// where the host lists no such entry or several.
pub fn node_of(host: &Host, processor: u32) -> Option<u32> {
    let directory = format!("devices/system/cpu/cpu{processor}");
    let directory = HeldDirectory::open(&host.sys.join(directory)).ok()?;
    let mut nodes = Vec::new();
    let listed = directory.names_where(|name| {
        let node = name.strip_prefix(b"node");
        nodes.extend(node.and_then(super::canonical_number::<u32>));
        false
    });
    listed.ok()?;
    match nodes[..] {
        [node] => Some(node),
        _ => None,
    }
}

fn free_pages(host: &Host, node: u32) -> Option<u64> {
    let pool = format!("devices/system/node/node{node}/hugepages/hugepages-2048kB/free_hugepages");
    let stated = Host::attribute(&host.sys.join(pool))?;
    super::canonical_number(stated.as_bytes())
}

/// `NodePages` maps each node number to its free 2 MiB hugepage count when `read` can read and parse that
/// count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodePages(BTreeMap<u32, u64>);

impl NodePages {
    pub fn total(&self) -> Option<u64> {
        let sum = |counts: std::collections::btree_map::Values<u32, u64>| {
            counts.fold(0_u64, |sum, count| sum.saturating_add(*count))
        };
        (!self.0.is_empty()).then(|| sum(self.0.values()))
    }

    pub fn each(&self) -> Vec<(u32, u64)> {
        self.0.iter().map(|(node, count)| (*node, *count)).collect()
    }

    pub fn read(host: &Host) -> Self {
        let mut nodes = Vec::new();
        let directory = HeldDirectory::open(&host.sys.join("devices/system/node"));
        let listed = directory.and_then(|directory| {
            directory.names_where(|name| {
                let node = name.strip_prefix(b"node");
                nodes.extend(node.and_then(super::canonical_number::<u32>));
                false
            })
        });
        let nodes = listed.map_or(Vec::new(), |_| nodes);
        let read = nodes.into_iter();
        Self(
            read.filter_map(|node| Some((node, free_pages(host, node)?)))
                .collect(),
        )
    }

    /// `fall` summarizes both snapshots on one line: it reports the count change for nodes in both maps and
    /// `read once` for nodes in exactly one.
    pub fn fall(&self, later: &Self) -> String {
        let nodes: BTreeSet<u32> = self.0.keys().chain(later.0.keys()).copied().collect();
        let change = |node: &u32| match (self.0.get(node), later.0.get(node)) {
            (Some(ahead), Some(behind)) if behind <= ahead => {
                format!("node {node} fell by {} to {behind}", ahead - behind)
            }
            (Some(ahead), Some(behind)) => {
                format!("node {node} rose by {} to {behind}", behind - ahead)
            }
            _ => format!("node {node} read once"),
        };
        let changes: Vec<String> = nodes.iter().map(change).collect();
        let changes = match changes.is_empty() {
            true => "no node states a count".to_owned(),
            false => changes.join(", "),
        };
        format!("the free 2 MiB hugepages across the bring-up: {changes}")
    }
}

fn spread(
    host: &Host,
    arena: u64,
    free: &[u32],
    owners: &[(String, u64)],
    processors: &[Option<u32>],
    ended: &[bool],
    free_pages: &dyn Fn(u32) -> Option<u64>,
) -> Vec<(u32, Option<u32>)> {
    let placed = free
        .iter()
        .map(|processor| (*processor, node_of(host, *processor)));
    let placed: Vec<(u32, Option<u32>)> = placed.collect();
    let mut held: BTreeMap<Option<u32>, u128> = placed.iter().map(|(_, node)| (*node, 0)).collect();
    let running = owners.iter().zip(processors).zip(ended);
    let running = running.filter(|(_, ended)| !**ended);
    for (((_, bytes), processor), _) in running {
        let node = match processor {
            Some(processor) => node_of(host, *processor),
            None => Some(0),
        };
        if let Some(sum) = held.get_mut(&node) {
            *sum = sum.saturating_add(u128::from(*bytes));
        }
    }
    let asked = arena.div_ceil(HUGEPAGE);
    let pages = |node: &Option<u32>| node.and_then(free_pages);
    let pages: Vec<(Option<u32>, Option<u64>)> =
        held.keys().map(|node| (*node, pages(node))).collect();
    let covers = |free: &Option<u64>| free.is_some_and(|free| free >= asked);
    if pages.iter().any(|(_, free)| covers(free)) {
        let short = |free: &Option<u64>| free.is_some_and(|free| free < asked);
        for (node, _) in pages.iter().filter(|(_, free)| short(free)) {
            held.remove(node);
        }
    }
    let least = held.values().copied().min();
    let fewest = |node: &Option<u32>| least.is_some() && held.get(node).copied() == least;
    placed
        .into_iter()
        .filter(|(_, node)| fewest(node))
        .collect()
}

fn seat(
    host: &Host,
    seating: &Seating<'_>,
    (permitted, free, cores): (&BTreeSet<u32>, &[u32], &[u32]),
    (owners, ended): (&[(String, u64)], &[bool]),
    (processors, files): (&[Option<u32>], &[Option<Vec<u32>>]),
    free_pages: &dyn Fn(u32) -> Option<u64>,
) -> Option<Seat> {
    if cores.is_empty() || permitted.len() < 2 {
        return None;
    }
    let controller = seating.controller;
    let wanted = controller.and_then(|address| Some((address, controller_node(host, address)?)));
    let arena = seating.arena;
    let spread = spread(host, arena, cores, owners, processors, ended, free_pages);
    let near = wanted.map(|(_, node)| {
        let near = spread.iter().filter(|(_, at)| *at == Some(node));
        near.map(|(processor, _)| *processor).collect::<Vec<u32>>()
    });
    let near = near.filter(|near| !near.is_empty());
    let every: Vec<u32> = spread.iter().map(|(processor, _)| *processor).collect();
    let candidates = near.as_deref().unwrap_or(&every);
    let whose = |processor: u32| -> Vec<&str> {
        let named = owners.iter().zip(files);
        let named = named.filter(|(_, file)| {
            let named = file.as_deref().unwrap_or_default();
            named.contains(&processor)
        });
        named.map(|((name, _), _)| name.as_str()).collect()
    };
    let unnamed = |processors: &[u32]| -> Vec<u32> {
        let unnamed = processors.iter().copied();
        unnamed.filter(|other| whose(*other).is_empty()).collect()
    };
    let fewest = candidates.iter().map(|other| whose(*other).len()).min();
    let preferred = candidates.iter().copied();
    let preferred: Vec<u32> = preferred
        .filter(|other| Some(whose(*other).len()) == fewest)
        .collect();
    let processor = match preferred.contains(&seating.standing) {
        true => seating.standing,
        false => *preferred.last()?,
    };
    let node = node_of(host, processor);
    let apart = |processors: &mut dyn Iterator<Item = u32>| -> Vec<u32> {
        processors.filter(|other| *other != processor).collect()
    };
    let place = match node {
        Some(node) => format!("processor {processor} of node {node}"),
        None => format!("processor {processor}, for which the host states no node"),
    };
    let rest = match free {
        [_] => apart(&mut permitted.iter().copied()),
        _ => apart(&mut free.iter().copied()),
    };
    let kept = match unnamed(&rest) {
        kept if kept.is_empty() => rest.clone(),
        kept => kept,
    };
    let helpers = kept.first().copied();
    let open = |other: &u32| Some(*other) != helpers && free.contains(other);
    let order = |other: &u32| (node_of(host, *other) != node, std::cmp::Reverse(*other));
    let mut alone: Vec<u32> = unnamed(&kept).into_iter().filter(open).collect();
    alone.sort_by_key(order);
    alone.truncate(seating.checks);
    alone.sort_unstable();
    let shared = (alone.is_empty() && seating.checks > 1).then(|| {
        let shared = rest.iter().filter(|other| open(other));
        let shared = shared.filter(|other| !whose(**other).is_empty());
        shared.min_by_key(|other| (whose(**other).len(), order(other)))
    });
    let shared = shared.flatten().copied();
    let shares = shared.map(|shared| whose(shared).join(", "));
    let checks: Vec<u32> = alone.into_iter().chain(shared).collect();
    let recovery: Vec<u32> = (kept.into_iter())
        .filter(|other| !checks.contains(other))
        .collect();
    let taken = match free {
        [_] => format!(
            "the owner takes {place}, the last free one of its {} permitted processors; its recovery \
             runs on processors {recovery:?}, which running owners hold",
            permitted.len()
        ),
        _ => format!(
            "the owner takes {place}; its recovery runs on processors {recovery:?}, and an owner that \
             starts later can take one of them"
        ),
    };
    let mut said = vec![taken];
    if let Some((address, wanted)) = wanted.filter(|(_, wanted)| node != Some(*wanted)) {
        said.push(format!(
            "the owner's processor stands apart from node {wanted}, the node of the controller {address}: \
             the start takes the node whose running owners' entries hold the fewest bytes, and passes \
             over a node with no free processor or with fewer free 2 MiB hugepages than its arena maps"
        ));
    }
    for (((name, _), processor), ended) in owners.iter().zip(processors).zip(ended) {
        if processor.is_none() && !ended {
            said.push(format!(
                "the running owner {name} holds a processor its entry does not name: this start knows the \
                 named processors alone and can take that one"
            ));
        }
    }
    let theirs = whose(processor);
    if !theirs.is_empty() {
        said.push(format!(
            "the owner's processor {processor} is a body-check processor of {}: each free processor this \
             start can take is one that a running owner's check file names",
            theirs.join(", ")
        ));
    }
    said.extend(checks_said(seating.checks, &checks, shares.as_deref()));
    if !recovery.is_empty() && unnamed(&recovery).is_empty() {
        said.push(format!(
            "the owner's recovery processors {recovery:?} are body-check processors of running owners: \
             its free processors hold no other"
        ));
    }
    let fileless = owners.iter().zip(files).filter(|(_, file)| file.is_none());
    let fileless: Vec<&str> = fileless.map(|((name, _), _)| name.as_str()).collect();
    if seating.checks > 0 && !fileless.is_empty() {
        said.push(format!(
            "no check file stands beside the entry of {}: this start knows the named body-check \
             processors alone",
            fileless.join(", ")
        ));
    }
    Some(Seat {
        processor,
        node,
        recovery,
        checks,
        shares,
        said,
    })
}

fn checks_said(asked: usize, checks: &[u32], shares: Option<&str>) -> Option<String> {
    let alone = checks.len() - usize::from(shares.is_some());
    let said = match (shares, checks) {
        _ if asked == 0 => return None,
        (Some(whose), [shared, ..]) => format!(
            "body checks: 0 of {asked} threads on processors of their own; one thread runs on processor \
             {shared}, which the check file of {whose} names as well"
        ),
        _ if alone == asked => {
            format!(
                "body checks: {alone} of {asked} threads on processors of their own, {checks:?}"
            )
        }
        (_, []) => format!(
            "body checks: 0 of {asked} threads: no processor is free for one beside the owner's and the \
             one of its recovery helpers"
        ),
        _ => format!(
            "body checks: {alone} of {asked} threads on processors of their own, {checks:?}: no further \
             processor is free beside the owner's and the one of its recovery helpers"
        ),
    };
    Some(said)
}

fn table(locks: &Path, wait: Duration) -> io::Result<(HeldDirectory, File)> {
    let user = fs::metadata("/proc/thread-self")?.uid();
    let lock = lock_directory_entry(locks, TABLE_LOCK, user)?;
    let begun = Instant::now();
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(TryLockError::WouldBlock) if begun.elapsed() < wait => thread::sleep(TABLE_POLL),
            Err(TryLockError::WouldBlock) => {
                let held =
                    format!("{TABLE_LOCK}: its holder kept it for the wait's bound of {wait:?}");
                return Err(io::Error::new(io::ErrorKind::TimedOut, held));
            }
            Err(TryLockError::Error(error)) => return Err(error),
        }
    }
    let table = HeldDirectory::duplicate(open_directory(locks)?.as_fd())?;
    if !table.links(OsStr::new(TABLE_LOCK), &lock)? {
        let moved = format!(
            "{TABLE_LOCK} of {} names another file than the locked one",
            locks.display()
        );
        return Err(io::Error::other(moved));
    }
    Ok((table, lock))
}

fn number(name: &[u8]) -> Option<u32> {
    super::canonical_number(name.strip_prefix(ENTRY_PREFIX.as_bytes())?)
}

/// The table's rule of names: the number of the entry that `name` spells, with `None` where `name` is the
/// entry's own, [`ENTRY_PREFIX`] and a canonical decimal `u32`, and with the suffix where `name` is that of
/// a file beside the entry, the entry's name with [`HELD_SUFFIX`] or [`CHECKS_SUFFIX`] behind it. `None` for
/// every other name, under which the scan lists and unlinks nothing.
fn scanned(name: &[u8]) -> Option<(u32, Option<&'static str>)> {
    if let Some(at) = number(name) {
        return Some((at, None));
    }
    [HELD_SUFFIX, CHECKS_SUFFIX].into_iter().find_map(|suffix| {
        let entry = name.strip_suffix(suffix.as_bytes())?;
        Some((number(entry)?, Some(suffix)))
    })
}

type Stated = ((String, u64), Option<u32>);

type Judged = (Stated, bool, Option<Vec<u32>>);

fn read(text: &str) -> Option<Stated> {
    let (bytes, rest) = text.strip_suffix('\n')?.split_once(' ')?;
    let bytes = super::canonical_number(bytes.as_bytes())?;
    let (processor, name) = match rest.strip_prefix('"') {
        Some(quoted) => {
            let (processor, name) = quoted.split_once("\" ")?;
            (Some(super::canonical_number(processor.as_bytes())?), name)
        }
        None => (None, rest),
    };
    let printable = name.bytes().all(|byte| (0x20..=0x7e).contains(&byte));
    (!name.is_empty() && printable).then(|| ((name.to_owned(), bytes), processor))
}

/// HELD-BESIDE: the one line of a file beside an entry is the `escape_ascii` spelling of an absolute path.
fn read_held(text: &str) -> Option<PathBuf> {
    let line = text.strip_suffix('\n')?;
    let printable = !line.is_empty() && line.bytes().all(|byte| (0x20..=0x7e).contains(&byte));
    let held = printable.then(|| unescaped(line)).flatten();
    let held = held.filter(|held| held.first() == Some(&b'/'))?;
    Some(PathBuf::from(OsString::from_vec(held)))
}

fn unescaped(line: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(line.len());
    let mut rest = line.as_bytes();
    while let [first, tail @ ..] = rest {
        let (byte, tail) = match (first, tail) {
            (b'\\', [b'x', high, low, tail @ ..]) => {
                let digits = std::str::from_utf8(&[*high, *low]).ok()?.to_owned();
                (u8::from_str_radix(&digits, 16).ok()?, tail)
            }
            (b'\\', [b't', tail @ ..]) => (b'\t', tail),
            (b'\\', [b'r', tail @ ..]) => (b'\r', tail),
            (b'\\', [b'n', tail @ ..]) => (b'\n', tail),
            (b'\\', [escaped @ (b'\'' | b'"' | b'\\'), tail @ ..]) => (*escaped, tail),
            (b'\\', _) => return None,
            (plain, tail) => (*plain, tail),
        };
        bytes.push(byte);
        rest = tail;
    }
    (bytes.escape_ascii().to_string() == line).then_some(bytes)
}

/// `stands` treats `NotFound` when opening a directory as empty and every other read error as evidence of an
/// entry. When `owner_named` matches the final component of `dir`, `stands` tests the immediate children and
/// returns `true` on the first entry error or child for which `holds` returns `true`.
fn stands(dir: &Path) -> bool {
    let holds = |dir: &Path| match fs::read_dir(dir) {
        Ok(mut files) => files.next().is_some(),
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    };
    if !dir.file_name().is_some_and(super::held_memory::owner_named) {
        return holds(dir);
    }
    match fs::read_dir(dir) {
        Ok(mut starts) => starts.any(|start| start.map_or(true, |start| holds(&start.path()))),
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    }
}

struct Standing {
    owners: Vec<(String, u64)>,
    processors: Vec<Option<u32>>,
    /// For a running owner, an absent or unlocked check file yields `None`.
    checks: Vec<Option<Vec<u32>>>,
    taken: Vec<u32>,
    ended: Vec<bool>,
    /// Whether the entry is an ended one under the name `standing` was given.
    own: Vec<bool>,
}

impl Standing {
    /// The names of the running owners and the processor each entry names.
    fn running(&self) -> Vec<(String, Option<u32>)> {
        let named = self.owners.iter().zip(&self.processors).zip(&self.ended);
        let named = named.filter(|(_, ended)| !**ended);
        named
            .map(|(((name, _), processor), _)| (name.clone(), *processor))
            .collect()
    }

    fn checking(&self) -> impl Iterator<Item = &u32> {
        self.checks.iter().flatten().flatten()
    }

    /// The processors of `own` that no running owner polls on, and for one of `several` owners no check file names. The
    /// first list holds those below `spdk_sys::RTE_MAX_LCORE` alone.
    fn clear(&self, own: &BTreeSet<u32>, several: bool) -> (Vec<u32>, Vec<u32>) {
        let polled = self.processors.iter().zip(&self.ended);
        let polled = polled.filter(|(_, ended)| !**ended);
        let mut held: BTreeSet<u32> = polled.filter_map(|(processor, _)| *processor).collect();
        if several {
            held.extend(self.checking());
        }
        let free: Vec<u32> = own.difference(&held).copied().collect();
        let cores = free.iter().copied();
        let cores = cores.filter(|processor| *processor < spdk_sys::RTE_MAX_LCORE);
        (cores.collect(), free)
    }

    fn seats(&self, own: &BTreeSet<u32>, several: bool) -> bool {
        let (cores, free) = self.clear(own, several);
        !cores.is_empty() && (!several || free.len() >= OWNER_PROCESSORS)
    }

    fn unseated(&self, owner: u8, own: &BTreeSet<u32>, several: bool) -> Short {
        let (cores, free) = self.clear(own, several);
        let checking: BTreeSet<u32> = self.checking().copied().collect();
        Short::Processors {
            owner,
            permitted: own.len(),
            free: free.len(),
            cores: cores.len(),
            checks: own.intersection(&checking).copied().collect(),
            standing: self.running(),
        }
    }
}

fn standing(table: &HeldDirectory, start: &str) -> Result<Standing, Failed> {
    let named = std::cell::Cell::new(false);
    let mut numbers = Vec::new();
    let mut beside = Vec::new();
    let listed = table.names_where(|name| {
        match scanned(name) {
            Some((at, None)) => numbers.push(at),
            Some((at, Some(suffix))) => beside.push((at, suffix)),
            None => {}
        }
        false
    });
    listed.map_err(|failed| (None, failed))?;
    numbers.sort_unstable();
    // HELD-BESIDE: an orphaned `.held` file belongs to an ended owner.
    for (at, suffix) in beside.into_iter().filter(|(at, _)| !numbers.contains(at)) {
        let name = format!("{ENTRY_PREFIX}{at}{suffix}");
        if let Err(failed) = table.unlink(OsStr::new(&name)) {
            return Err((Some(name), failed));
        }
    }
    let (mut owners, mut processors, mut taken) = (Vec::new(), Vec::new(), Vec::new());
    let (mut ended, mut own, mut checks) = (Vec::new(), Vec::new(), Vec::new());
    for at in numbers {
        named.set(false);
        let name = format!("{ENTRY_PREFIX}{at}");
        let held = format!("{name}{HELD_SUFFIX}");
        let checked = format!("{name}{CHECKS_SUFFIX}");
        let judged = || -> io::Result<Option<Judged>> {
            let entry = table.regular(OsStr::new(&name), false)?;
            let opened = |name: &str| match table.regular(OsStr::new(name), false) {
                Ok(beside) => Ok(Some(beside)),
                Err(absent) if absent.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(error) => Err(error),
            };
            let beside = opened(&held)?;
            let checks = opened(&checked)?;
            // The bytes of an ended owner's entry are read where memory of it may stand, and nowhere else.
            let ended = |stated: &dyn Fn() -> io::Result<Stated>, beside: Option<&File>| {
                let dir = beside.map(|beside| {
                    let text = Host::fitting(beside, HELD_BYTES).ok().flatten();
                    text.and_then(|text| read_held(&text))
                });
                let words = match dir {
                    None => None,
                    Some(Some(dir)) if !stands(&dir) => None,
                    Some(Some(dir)) => Some(format!("its files stand under {}", dir.display())),
                    Some(None) => Some(format!(
                        "the file {held} beside its entry reads as no held directory"
                    )),
                };
                let stated = words.map(|words| Ok::<_, io::Error>((stated()?, words)));
                let stated = stated.transpose()?;
                if checks.is_some() {
                    table.unlink(OsStr::new(&checked))?;
                }
                let Some((((owner, bytes), processor), words)) = stated else {
                    if beside.is_some() {
                        table.unlink(OsStr::new(&held))?;
                    }
                    table.unlink(OsStr::new(&name))?;
                    return Ok(None);
                };
                named.set(owner == start);
                let owner = format!("{owner} (ended, {words})");
                Ok(Some((((owner, bytes), processor), true, Some(Vec::new()))))
            };
            match entry.try_lock() {
                Ok(()) => {
                    let line = || {
                        #[cfg(test)]
                        if let Some(errno) = UNREAD_ENTRY.take() {
                            return Err(io::Error::from_raw_os_error(errno));
                        }
                        let text = Host::fitting(&entry, ENTRY_BYTES)?;
                        let other = "the ended entry holds another text than one line";
                        let other = || io::Error::new(io::ErrorKind::InvalidData, other);
                        text.and_then(|text| read(&text)).ok_or_else(other)
                    };
                    ended(&line, beside.as_ref())
                }
                Err(TryLockError::WouldBlock) => {
                    let line = Host::fitting(&entry, ENTRY_BYTES)?.and_then(|text| read(&text));
                    let malformed = "the locked entry holds another text than one line";
                    let malformed = io::Error::new(io::ErrorKind::InvalidData, malformed);
                    let stated = line.ok_or(malformed)?;
                    if let Some(beside) = &beside {
                        #[cfg(test)]
                        super::replay_control::act_ahead_of("heldBeside");
                        match beside.try_lock() {
                            // Retrying `entry.try_lock()` detects a release between attempts so `ended` can inspect `beside` before cleanup.
                            Ok(()) => match entry.try_lock() {
                                Ok(()) => return ended(&|| Ok(stated.clone()), Some(beside)),
                                Err(TryLockError::WouldBlock) => table.unlink(OsStr::new(&held))?,
                                Err(TryLockError::Error(error)) => return Err(error),
                            },
                            Err(TryLockError::WouldBlock) => {
                                let what = "one held directory's line";
                                line_beside(beside, &held, HELD_BYTES, what, read_held)?;
                            }
                            Err(TryLockError::Error(error)) => return Err(error),
                        }
                    }
                    let named = match &checks {
                        Some(file) => match file.try_lock() {
                            Ok(()) => {
                                table.unlink(OsStr::new(&checked))?;
                                None
                            }
                            Err(TryLockError::WouldBlock) => {
                                let what = "one line of body-check processors";
                                Some(line_beside(
                                    file,
                                    &checked,
                                    CHECKS_BYTES,
                                    what,
                                    read_checks,
                                )?)
                            }
                            Err(TryLockError::Error(error)) => return Err(error),
                        },
                        None => None,
                    };
                    Ok(Some((stated, false, named)))
                }
                Err(TryLockError::Error(error)) => Err(error),
            }
        };
        match judged() {
            Ok(Some(((owner, processor), gone, named_checks))) => {
                owners.push(owner);
                processors.push(processor);
                ended.push(gone);
                own.push(gone && named.get());
                checks.push(named_checks);
                taken.push(at);
            }
            Ok(None) => {}
            Err(failed) => return Err((Some(name), failed)),
        }
    }
    Ok(Standing {
        owners,
        processors,
        checks,
        taken,
        ended,
        own,
    })
}

fn line_beside<T>(
    file: &File,
    name: &str,
    bound: u64,
    what: &str,
    read: impl Fn(&str) -> Option<T>,
) -> io::Result<T> {
    let at = |unread: io::Error| {
        let line = format!("the file {name} beside the locked entry: {unread}");
        io::Error::new(unread.kind(), line)
    };
    let text = Host::fitting(file, bound).map_err(at)?;
    text.and_then(|text| read(&text)).ok_or_else(|| {
        let short =
            format!("the file {name} beside the locked entry holds another text than {what}");
        io::Error::new(io::ErrorKind::InvalidData, short)
    })
}

fn read_checks(text: &str) -> Option<Vec<u32>> {
    let (line, later) = text.split_once('\n')?;
    let whole = later.is_empty() || later.ends_with('\n');
    let printable = later
        .bytes()
        .all(|byte| byte == b'\n' || (0x20..=0x7e).contains(&byte));
    let processors = line
        .split(' ')
        .map(|one| super::canonical_number(one.as_bytes()));
    let processors: Vec<u32> = processors.collect::<Option<_>>()?;
    (whole && printable && processors.is_sorted_by(|low, high| low < high)).then_some(processors)
}

fn made(table: &HeldDirectory, name: &str, line: &str) -> Result<File, Failed> {
    let written = || -> io::Result<File> {
        let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
        let mut entry = table.entry(OsStr::new(name), flags, 0o600)?;
        entry.try_lock().map_err(|refused| match refused {
            TryLockError::WouldBlock => {
                let held = "another open file holds the new entry";
                io::Error::new(io::ErrorKind::WouldBlock, held)
            }
            TryLockError::Error(error) => error,
        })?;
        entry.write_all(line.as_bytes())?;
        Ok(entry)
    };
    match written() {
        Ok(entry) => Ok(entry),
        Err(failed) => Err((Some(name.to_owned()), failed)),
    }
}

fn checked(table: &HeldDirectory, entry: &str, checks: &[u32]) -> Result<Option<File>, Failed> {
    if checks.is_empty() {
        return Ok(None);
    }
    let name = format!("{entry}{CHECKS_SUFFIX}");
    let line: Vec<String> = checks.iter().map(u32::to_string).collect();
    let line = format!("{}\n", line.join(" "));
    let linked = || -> io::Result<File> {
        let mut file = table.unnamed()?;
        file.write_all(line.as_bytes())?;
        file.lock()?;
        table.link(&file, OsStr::new(&name))?;
        Ok(file)
    };
    match linked() {
        Ok(file) => Ok(Some(file)),
        Err(failed) => Err((Some(name), failed)),
    }
}
