use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::bind::{
    ArenaReleased, BootMark, BootMarkRefusal, HeldEntry, HeldRecord, HeldStart, Host, NodePages,
    NvmeBinding, OwnerLock,
};
use crate::native::DmaPolicy;
use crate::storage::device::ARENA;

pub(super) const POOL: &str = "/dev/hugepages";

pub(super) const PAGE_BYTES: u64 = 2 << 20;

const NEXT_BOOT: &str = "the files stay until the host's next boot, and no run removes them";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldRefusal {
    Unread {
        error: String,
    },
    Unlisted {
        pool: PathBuf,
        start: u64,
        error: String,
    },
    Missing {
        pool: PathBuf,
        start: u64,
        file: String,
    },
    Short {
        pool: PathBuf,
        start: u64,
        file: String,
        recorded: u64,
        found: u64,
    },
    Unheld {
        stands: String,
    },
    Pool {
        free: u64,
        needed: u64,
        stands: String,
    },
}

impl fmt::Display for HeldRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let record = crate::bind::HELD_RECORD_NAME;
        let reboot = "reboot the host before the next run on this state directory";
        match self {
            Self::Unread { error } => write!(
                f,
                "held memory: the record {record} of the state directory does not read: {error}; it names \
                 the memory that an earlier start of this boot gave its device, and a run starts beside \
                 that memory only where the record shows it held; {reboot}, and where this line stands \
                 again behind the reboot, remove {record} from the state directory"
            ),
            Self::Unlisted { pool, start, error } => write!(
                f,
                "held memory: the files of start {start} under {} do not list: {error}; {record} names \
                 them as the memory an earlier start of this boot gave its device; {reboot}",
                pool.display()
            ),
            Self::Missing { pool, start, file } => write!(
                f,
                "held memory: the file {file} of start {start} is missing under {}; {record} names it as \
                 memory an earlier start of this boot gave its device, and its pages are back in the \
                 pool; {reboot}",
                pool.display()
            ),
            Self::Short {
                pool,
                start,
                file,
                recorded,
                found,
            } => write!(
                f,
                "held memory: the file {file} of start {start} under {} is {found} bytes long, and \
                 {record} names it at {recorded} bytes as memory an earlier start of this boot gave its \
                 device; the pages it lost are back in the pool; {reboot}",
                pool.display()
            ),
            Self::Unheld { stands } => write!(
                f,
                "held memory: the mark of the boot stands, and {record} names no start of this boot that \
                 holds memory behind it{stands}; a process may have taken this state directory's device in \
                 this boot, and nothing shows its memory held; {reboot}"
            ),
            Self::Pool {
                free,
                needed,
                stands,
            } => write!(
                f,
                "held memory: node 0 has {free} free 2 MiB hugepages, and this run's arena takes \
                 {needed} or more{stands}; {NEXT_BOOT}; give the pool more pages or reboot the host"
            ),
        }
    }
}

pub(super) enum Unadmitted {
    Refused(HeldRefusal),
    Error(String),
}

pub(super) struct Start<'l> {
    lock: &'l OwnerLock,
    pool: PathBuf,
    boot: Option<String>,
    marked: bool,
    standing: Vec<HeldEntry>,
    files: Option<HeldStart>,
    laid: Option<BootMark>,
    built: bool,
    recorded: Option<HeldEntry>,
    attached: bool,
    rebuild: Option<ArenaReleased>,
}

fn checked(lock: &OwnerLock, pool: &Path, entry: &HeldEntry) -> Result<(), HeldRefusal> {
    let (pool, start) = (pool.to_owned(), entry.number);
    let number = start.to_string();
    let found = match lock.held_files(&pool, OsStr::new(&number)) {
        Ok(found) => found.unwrap_or_default(),
        Err(error) => {
            let error = error.to_string();
            return Err(HeldRefusal::Unlisted { pool, start, error });
        }
    };
    for (file, recorded) in &entry.files {
        let stands = found.iter().find(|(name, _)| name.to_str() == Some(file));
        let (file, recorded) = (file.clone(), *recorded);
        match stands {
            None => return Err(HeldRefusal::Missing { pool, start, file }),
            Some((_, found)) if *found < recorded => {
                let found = *found;
                return Err(HeldRefusal::Short {
                    pool,
                    start,
                    file,
                    recorded,
                    found,
                });
            }
            Some(_) => {}
        }
    }
    Ok(())
}

fn stands(lock: &OwnerLock, pool: &Path) -> String {
    match lock.held_standing(pool) {
        Ok(standing) if standing.held.is_empty() => String::new(),
        Ok(standing) => format!("; {standing}"),
        Err(error) => format!(
            "; what stands of this state directory's memory under {} did not read: {error}",
            pool.display()
        ),
    }
}

pub(super) fn admitted<'l>(
    host: &Host,
    lock: &'l OwnerLock,
    pool: &Path,
    files: Option<HeldStart>,
    pages: u64,
) -> Result<Start<'l>, Unadmitted> {
    let boot = host.shown_instance_and_boot().map(|(_, boot)| boot);
    let marked = match lock.admit_boot(boot.as_deref()) {
        Ok(()) => false,
        Err(BootMarkRefusal::Current) => true,
        Err(BootMarkRefusal::Aside(_, refusal)) if matches!(*refusal, BootMarkRefusal::Current) => {
            true
        }
        Err(refusal) => return Err(Unadmitted::Error(refusal.to_string())),
    };
    let unread = |error: String| Unadmitted::Refused(HeldRefusal::Unread { error });
    let record = lock
        .held_record()
        .map_err(|error| unread(error.to_string()))?;
    let standing = match (record, &boot) {
        (None, _) => Vec::new(),
        (Some(record), Some(boot)) if record.boot == *boot => record.entries,
        (Some(_), Some(_)) => {
            lock.remove_held_record().map_err(|error| {
                Unadmitted::Error(format!(
                    "held memory: the record of an earlier boot is not removed: {error}"
                ))
            })?;
            Vec::new()
        }
        (Some(_), None) => {
            let boot = "the host's boot id does not read, so the record is held to no boot";
            return Err(unread(boot.to_owned()));
        }
    };
    if marked && standing.is_empty() {
        let stands = stands(lock, pool);
        return Err(Unadmitted::Refused(HeldRefusal::Unheld { stands }));
    }
    for entry in &standing {
        checked(lock, pool, entry).map_err(Unadmitted::Refused)?;
    }
    let free = match standing.is_empty() {
        true => None,
        false => NodePages::read(host).free(0),
    };
    if let Some(free) = free
        && free < pages
    {
        let (needed, stands) = (pages, stands(lock, pool));
        return Err(Unadmitted::Refused(HeldRefusal::Pool {
            free,
            needed,
            stands,
        }));
    }
    if let Some(files) = &files
        && let Err(refused) = files.directory_of(PAGE_BYTES)
    {
        let _ = files.clear_behind(true);
        return Err(Unadmitted::Error(refused));
    }
    Ok(Start {
        lock,
        pool: pool.to_owned(),
        boot,
        marked,
        standing,
        files,
        laid: None,
        built: false,
        recorded: None,
        attached: false,
        rebuild: None,
    })
}

impl Start<'_> {
    pub(super) fn files(&self) -> Option<&HeldStart> {
        self.files.as_ref()
    }

    pub(super) fn policy(&self) -> DmaPolicy {
        DmaPolicy {
            allow_no_iommu: self.files.is_some(),
        }
    }

    pub(super) fn build(&mut self) -> Result<(), String> {
        let built = std::mem::replace(&mut self.built, true);
        let made = self.files.as_ref().and_then(HeldStart::made);
        let (true, Some(made)) = (built, made) else {
            return Ok(());
        };
        let stays = |why: &dyn fmt::Display| {
            let at = made.path().display();
            format!("held memory: the first arena's file in {at} stays: {why}")
        };
        let Some(released) = self.rebuild.take() else {
            return Err(stays(&"no proven stop of its controller is told"));
        };
        if let Some(entry) = &mut self.recorded {
            entry.files.retain(|(name, _)| name != ARENA);
            self.written().map_err(|error| stays(&error))?;
        }
        made.unlink_arena(released).map_err(|error| stays(&error))
    }

    fn written(&self) -> std::io::Result<()> {
        let entries: Vec<HeldEntry> = (self.standing.iter().chain(&self.recorded))
            .cloned()
            .collect();
        match &self.boot {
            Some(boot) if !entries.is_empty() => self.lock.write_held_record(&HeldRecord {
                boot: boot.clone(),
                entries,
            }),
            _ => self.lock.remove_held_record(),
        }
    }

    pub(super) fn mark(&mut self) -> Result<(), String> {
        if self.files.is_none() || self.marked || self.laid.is_some() {
            return Ok(());
        }
        let Some(boot) = &self.boot else {
            let unread = "the host's boot id cannot be read, so no mark of the boot is laid, and this \
                          host may run without an IOMMU";
            return Err(unread.to_owned());
        };
        let laid = self.lock.lay_boot_mark(boot);
        self.laid = Some(laid.map_err(|refused| refused.to_string())?);
        Ok(())
    }

    fn record(&mut self, device: &NvmeBinding) -> Result<(), String> {
        let made = self.files.as_ref().and_then(HeldStart::made);
        let (Some(made), true) = (made, self.boot.is_some()) else {
            return Ok(());
        };
        let failed = |error: &dyn fmt::Display| format!("held memory: the record: {error}");
        let number = made.number().to_str().and_then(|name| name.parse().ok());
        let number: u64 = number.ok_or_else(|| failed(&"the start's directory has no number"))?;
        let listed = made.files().map_err(|error| failed(&error))?;
        let mut files = Vec::with_capacity(listed.len());
        for (name, bytes) in listed {
            let name = name.into_string();
            let name = name.map_err(|_| failed(&"a file's name is no UTF-8 text"))?;
            files.push((name, bytes));
        }
        files.sort();
        if files.iter().all(|(name, _)| name == ARENA) {
            let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
            return Err(format!(
                "held memory: the native library made no file in {}, whose files are [{}]: its hugepage \
                 memory stands outside the start's directory, and the run attaches nothing",
                made.path().display(),
                names.join(", ")
            ));
        }
        self.recorded = Some(HeldEntry {
            number,
            functions: vec![device.bdf.clone()],
            serial: device.serial.clone(),
            card: None,
            files,
        });
        self.written().map_err(|error| failed(&error))
    }

    pub(super) fn opening<T, E: From<String>>(
        &mut self,
        device: &NvmeBinding,
        open: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        self.idle()?;
        self.mark()?;
        self.record(device)?;
        self.rebuild = None;
        self.attached = true;
        open()
    }

    pub(super) fn attaching<T, E: From<String>>(
        &mut self,
        device: &NvmeBinding,
        open: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        self.idle()?;
        let opened = self.opening(device, open);
        if opened.is_err() {
            self.attached = false;
        }
        opened
    }

    fn idle(&self) -> Result<(), String> {
        match self.attached {
            true => Err(
                "held memory: an attach is asked while a controller of this start is attached"
                    .to_owned(),
            ),
            false => Ok(()),
        }
    }

    pub(super) fn stopped(&mut self, released: ArenaReleased) {
        self.attached = false;
        self.rebuild = Some(released);
    }

    pub(super) fn unattached(&mut self) {
        self.attached = false;
    }

    pub(super) fn ended(&mut self) -> Result<(), String> {
        if self.attached {
            return Ok(());
        }
        if let Some(files) = &self.files {
            files.clear_behind(true).map_err(|error| {
                format!(
                    "held memory: the start's files under {} stay: {error}",
                    self.pool.display()
                )
            })?;
        }
        if self.recorded.take().is_some() {
            self.written()
                .map_err(|error| format!("held memory: the record keeps this start: {error}"))?;
        }
        match (self.laid.take(), self.standing.is_empty()) {
            (Some(laid), true) => self
                .lock
                .lift_boot_mark(laid)
                .map_err(|refused| refused.to_string()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
#[path = "held_tests.rs"]
mod tests;
