//! The host's table of owner budgets: one entry in the device lock directory for each running owner.
//!
//! - BUDGETS-SUMMED: [`OwnerBudgets::enter`] holds [`TABLE_LOCK`] from the directory listing through its
//!   entry write. It adds the caller's bytes to the bytes of each counted entry and makes the
//!   caller's entry only when the sum is at most the host's `MemTotal`.
//! - ENTRY-HELD: an owner holds an exclusive lock on its entry's open file while its [`OwnerBudgets`] lives.
//!   The kernel ends that lock when the owner's process ends. `enter` counts each locked entry.

use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::fmt::{self, Display};
use std::fs::{self, File, TryLockError};
use std::io::{self, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use super::held_directory::HeldDirectory;
use super::host::Host;
use super::lock::{lock_directory_entry, open_directory};

/// BUDGETS-SUMMED: the name of the table's lock in the device lock directory.
pub(super) const TABLE_LOCK: &str = "budgets.lock";

/// An entry's name is this prefix followed by a canonical decimal `u32`.
const ENTRY_PREFIX: &str = "budgets.";

/// The maximum length of an entry's line in bytes.
const ENTRY_BYTES: u64 = 4096;

/// BUDGETS-SUMMED: the longest wait for [`TABLE_LOCK`].
const TABLE_WAIT: Duration = Duration::from_secs(10);

const TABLE_POLL: Duration = Duration::from_millis(5);

/// ENTRY-HELD: one owner's entry in the host's table. The entry's lock lasts as long as its open file.
#[derive(Debug)]
pub struct OwnerBudgets {
    file: File,
}

struct Entered {
    table: HeldDirectory,
    name: String,
    inode: u64,
    named: bool,
}

thread_local! {
    static ENTERED: RefCell<Option<Entered>> = const { RefCell::new(None) };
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

pub(super) fn names_held(dir: &Path) -> io::Result<()> {
    ENTERED.with_borrow_mut(|entered| {
        let Some(entered) = entered.as_mut().filter(|entered| !entered.named) else {
            return Ok(());
        };
        let line = format!("{}\n", dir.as_os_str().as_bytes().escape_ascii());
        let flags = libc::O_WRONLY | libc::O_APPEND | libc::O_NOFOLLOW;
        let mut entry = entered.table.entry(OsStr::new(&entered.name), flags, 0)?;
        let found = entry.metadata()?;
        let whole = u64::try_from(line.len())
            .ok()
            .and_then(|line| found.len().checked_add(line));
        let whole = whole.is_some_and(|whole| whole <= ENTRY_BYTES) && dir.is_absolute();
        if found.ino() != entered.inode || !whole {
            let refused = format!(
                "the entry {} takes no held directory: it is another file than this owner's, the two exceed \
                 {ENTRY_BYTES} bytes, or the directory's path is relative",
                entered.name
            );
            return Err(io::Error::new(io::ErrorKind::InvalidInput, refused));
        }
        entry.write_all(line.as_bytes())?;
        entered.named = true;
        Ok(())
    })
}

/// [`OwnerBudgets::enter`] returns a `BudgetsRefusal` when it refuses a start.
#[derive(Debug)]
pub enum BudgetsRefusal {
    /// The read of the host's `MemTotal` failed.
    Memory(io::Error),
    /// An operation on [`TABLE_LOCK`], the device lock directory, or a budget entry failed.
    Table(io::Error),
    /// The byte counts in `standing` and `start` total more than `host` (`MemTotal` in bytes). `standing`
    /// holds the name and the bytes of each entry whose owner runs, and `start` holds the caller's.
    Over {
        host: u64,
        standing: Vec<(String, u64)>,
        start: (String, u64),
    },
}

impl Display for BudgetsRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Memory(failed) => write!(f, "the host's memory does not read: {failed}"),
            Self::Table(failed) => write!(f, "the host's table of owner budgets: {failed}"),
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
        }
    }
}

impl std::error::Error for BudgetsRefusal {}

/// A `u128` holds the sum of 2^64 `u64` values.
fn summed(standing: &[(String, u64)], bytes: u64) -> u128 {
    standing
        .iter()
        .fold(u128::from(bytes), |sum, (_, held)| sum + u128::from(*held))
}

impl OwnerBudgets {
    /// Records `bytes` for `owner` in the budget table under `locks`. Each entry contains decimal `bytes`,
    /// one space, the `escape_ascii` encoding of the `owner` path bytes, and a line feed.
    ///
    /// # Errors
    ///
    /// - [`BudgetsRefusal::Memory`] when the read of `MemTotal` fails, before any access to `locks`.
    /// - [`BudgetsRefusal::Over`] when `bytes` plus the standing byte counts exceeds `MemTotal`.
    pub fn enter(
        host: &Host,
        locks: &Path,
        owner: &Path,
        bytes: u64,
    ) -> Result<Self, BudgetsRefusal> {
        Self::enter_within(host, locks, owner, bytes, TABLE_WAIT)
    }

    pub(super) fn enter_within(
        host: &Host,
        locks: &Path,
        owner: &Path,
        bytes: u64,
        wait: Duration,
    ) -> Result<Self, BudgetsRefusal> {
        let total = host.total_memory().map_err(BudgetsRefusal::Memory)?;
        let name = owner.as_os_str().as_bytes().escape_ascii().to_string();
        let line = format!("{bytes} {name}\n");
        if name.is_empty() || !u64::try_from(line.len()).is_ok_and(|len| len <= ENTRY_BYTES) {
            let refused =
                format!("the owner's name is empty or its line exceeds {ENTRY_BYTES} bytes");
            let refused = io::Error::new(io::ErrorKind::InvalidInput, refused);
            return Err(BudgetsRefusal::Table(refused));
        }
        let (table, _lock) = table(locks, wait).map_err(BudgetsRefusal::Table)?;
        let Standing {
            owners: standing,
            taken,
        } = standing(&table).map_err(BudgetsRefusal::Table)?;
        if summed(&standing, bytes) > u128::from(total) {
            return Err(BudgetsRefusal::Over {
                host: total,
                standing,
                start: (name, bytes),
            });
        }
        #[cfg(test)]
        super::replay_control::act_ahead_of("budgetsSummed");
        let (file, name) = made(&table, &taken, &line).map_err(BudgetsRefusal::Table)?;
        let inode = file.metadata().map_err(BudgetsRefusal::Table)?.ino();
        ENTERED.set(Some(Entered {
            table,
            name,
            inode,
            named: false,
        }));
        Ok(Self { file })
    }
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

struct Entry {
    owner: String,
    bytes: u64,
    held: Option<PathBuf>,
}

fn read(text: &str) -> Option<Entry> {
    let printable =
        |text: &str| !text.is_empty() && text.bytes().all(|byte| (0x20..=0x7e).contains(&byte));
    let (first, rest) = text.split_once('\n')?;
    let (bytes, name) = first.split_once(' ')?;
    let bytes = super::canonical_number(bytes.as_bytes())?;
    let held = match rest {
        "" => None,
        rest => {
            let line = rest.strip_suffix('\n').filter(|line| printable(line))?;
            let held = unescaped(line).filter(|held| held.first() == Some(&b'/'))?;
            Some(PathBuf::from(OsString::from_vec(held)))
        }
    };
    printable(name).then(|| Entry {
        owner: name.to_owned(),
        bytes,
        held,
    })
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

/// `stands` treats `NotFound` when opening `dir` as empty and every other read error as evidence of an entry.
fn stands(dir: &Path) -> bool {
    let starts = match fs::read_dir(dir) {
        Ok(starts) => starts,
        Err(error) => return error.kind() != io::ErrorKind::NotFound,
    };
    for start in starts {
        let Ok(start) = start else {
            return true;
        };
        match fs::read_dir(start.path()) {
            Ok(mut files) => {
                if files.next().is_some() {
                    return true;
                }
            }
            Err(_) => return true,
        }
    }
    false
}

struct Standing {
    owners: Vec<(String, u64)>,
    taken: Vec<u32>,
}

fn standing(table: &HeldDirectory) -> io::Result<Standing> {
    let mut numbers = Vec::new();
    table.names_where(|name| {
        numbers.extend(number(name));
        false
    })?;
    numbers.sort_unstable();
    let (mut owners, mut taken) = (Vec::new(), Vec::new());
    for at in numbers {
        let name = format!("{ENTRY_PREFIX}{at}");
        let entry = table.regular(OsStr::new(&name), false)?;
        let ended = match entry.try_lock() {
            Ok(()) => true,
            Err(TryLockError::WouldBlock) => false,
            Err(TryLockError::Error(error)) => return Err(error),
        };
        // When `Host::fitting` fails for an ended owner, the next start removes the entry and counts zero bytes for it.
        let text = match Host::fitting(&entry, ENTRY_BYTES) {
            Ok(text) => text,
            Err(_) if ended => None,
            Err(error) => return Err(error),
        };
        let read = text.and_then(|text| read(&text));
        match (ended, read) {
            (false, Some(Entry { owner, bytes, .. })) => {
                owners.push((owner, bytes));
                taken.push(at);
            }
            (false, None) => {
                let malformed =
                    format!("the locked entry {name} holds another text than an entry's");
                return Err(io::Error::new(io::ErrorKind::InvalidData, malformed));
            }
            (
                true,
                Some(Entry {
                    owner,
                    bytes,
                    held: Some(dir),
                }),
            ) if stands(&dir) => {
                let ended = format!("{owner} (ended, its files stand under {})", dir.display());
                owners.push((ended, bytes));
                taken.push(at);
            }
            (true, _) => table.unlink(OsStr::new(&name))?,
        }
    }
    Ok(Standing { owners, taken })
}

fn made(table: &HeldDirectory, taken: &[u32], line: &str) -> io::Result<(File, String)> {
    let free = (0..=u32::MAX).find(|at| !taken.contains(at));
    let free = free.ok_or_else(|| io::Error::other("every entry number is taken"))?;
    let name = format!("{ENTRY_PREFIX}{free}");
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW;
    let mut entry = table.entry(OsStr::new(&name), flags, 0o600)?;
    entry.try_lock().map_err(|refused| match refused {
        TryLockError::WouldBlock => {
            let held = format!("another open file holds the new entry {name}");
            io::Error::new(io::ErrorKind::WouldBlock, held)
        }
        TryLockError::Error(error) => error,
    })?;
    entry.write_all(line.as_bytes())?;
    Ok((entry, name))
}
