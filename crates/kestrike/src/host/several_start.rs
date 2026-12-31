//! [`readied`] runs the steps of a process of several owners that stand ahead of its first device, in one order.
//!
//! Invariants:
//!
//! - BUILD-FIRST: a build that keeps no rings and a closed serving gate refuse the start ahead of its first lock.
//! - LIFT-THEN-ADMISSION: the lift of an earlier start's mark stands behind the drive's lock and ahead of the
//!   admission. The admission counts the memory and the pages that an ended process's files hold, so an admission
//!   ahead of the lift would refuse each next start on a host sized for one process until the host boots. A mark
//!   that the lift passed over, as where the host's boot does not read, refuses the start ahead of the admission too:
//!   its line names the act, and a line of the host's room would name none. Behind that judgment and ahead of the
//!   admission the start tries again to give back the files that a lift left ([`OwnerLock::admit_over`]).
//! - MARK-THEN-RECORDS: where the plan admits a host without an IOMMU, the mark of the boot is laid ahead of the
//!   first owner's lock, and each owner's record is read behind that owner's lock. A binder meets the lock or
//!   reads the mark, so the record that the process reads names the function that it takes. [`Cards`] keeps each
//!   lock until the owner's first start takes it, on a host with an IOMMU as well, where no mark is laid.
//! - OWN-MARK: an owner's directory can hold a mark of its own, of a process that served from it by itself or as a
//!   client. Each lock of an owner admits the boot there ahead of the record, so no owner takes a function whose last
//!   stop was not shown.
//! - FILES-UNDER-THE-MARK: the ranges' directories are laid behind the records, while the mark stands.
//! - UNDONE-AHEAD-OF-A-DEVICE: a refusal behind the lay leaves no directory and no mark. No device is taken by then.
//! - SPENT-ONCE: one bring-up takes the parts of a [`Readied`]. Behind that nothing of this module gives a file back or
//!   lifts the mark.

use std::cell::Cell;
use std::fmt::Display;
use std::io;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use super::several::{Admitted, Ground, Several, Unfit};
use crate::bind::{
    BootMark, HeldDirectory, HeldRanges, Host, Mappings, NvmeBinding, OwnerLock, Seating,
};
use crate::native::DmaObserved;

/// What the steps read beside the plans.
pub struct Site<'a> {
    pub host: &'a Host,
    /// The state directory of the drive, which holds `owner.<k>` of each owner.
    pub root: &'a Path,
    /// The drive's entry that the owners were planned on.
    pub mapped: &'a NvmeBinding,
    /// The directory of the host's table of owner budgets.
    pub locks: &'a Path,
    pub seating: Seating<'a>,
    /// The hugepage pool.
    pub pool: &'a Path,
    /// The host's instance and boot, or `None` where they do not read.
    pub shown: Option<(&'a str, &'a str)>,
    pub observed: DmaObserved,
    /// Whether the linked driver keeps a card's rings ([`rings_kept`](crate::native::rings_kept)).
    pub rings: Result<(), String>,
    /// Whether the build serves the drive ([`gated`](super::several::gated)).
    pub gate: Result<(), String>,
}

/// A process that holds its drive's lock and has taken no device. [`readied`] alone makes one, so the lock, the mark, the
/// records and the directories are of one drive.
pub struct Readied {
    lock: OwnerLock,
    admitted: Admitted,
    drive: Mappings,
    cards: Cards,
    /// The mark that the process laid, on a host that may run without an IOMMU. The bring-up takes it.
    laid: Cell<Option<BootMark>>,
    /// A bring-up took the parts, so what stands of the mark and of the files is that one's end's to judge.
    spent: Cell<bool>,
    held: Option<HeldRanges>,
    observed: DmaObserved,
    earlier: Option<String>,
}

/// The parts of a [`Readied`] that the bring-up's stages take.
pub(crate) struct Given<'r> {
    pub(crate) lock: &'r OwnerLock,
    pub(crate) admitted: &'r Admitted,
    pub(crate) drive: &'r Mappings,
    pub(crate) cards: &'r Cards,
    pub(crate) held: Option<&'r HeldRanges>,
    pub(crate) observed: DmaObserved,
    pub(crate) laid: Option<BootMark>,
}

impl Readied {
    pub fn lock(&self) -> &OwnerLock {
        &self.lock
    }

    /// The drive's own record.
    pub fn drive(&self) -> &Mappings {
        &self.drive
    }

    pub fn cards(&self) -> &Cards {
        &self.cards
    }

    pub fn held(&self) -> Option<&HeldRanges> {
        self.held.as_ref()
    }

    pub fn admitted(&self) -> &Admitted {
        &self.admitted
    }

    /// The line on what the start gave back of the earlier starts' files and on what stays of them.
    pub fn earlier(&self) -> Option<&str> {
        self.earlier.as_deref()
    }

    /// The parts, once. A device can write the files behind an end that showed no stop, so a second call gets none
    /// and has nothing that it could give back.
    pub(crate) fn given(&self) -> Option<Given<'_>> {
        (!self.spent.replace(true)).then(|| Given {
            lock: &self.lock,
            admitted: &self.admitted,
            drive: &self.drive,
            cards: &self.cards,
            held: self.held.as_ref(),
            observed: self.observed,
            laid: self.laid.take(),
        })
    }

    /// Gives the directories back and lifts the mark of a process that takes no device. Returns the refusals. A start
    /// that a bring-up took gives nothing back, and the one line says so.
    pub fn undone(self) -> Vec<String> {
        if self.spent.get() {
            let taken = "a bring-up took this start, so its files and its mark stay as that one's end left them";
            return vec![taken.to_owned()];
        }
        let files = self.held.map_or(Ok(None), |held| held.clear_behind(true));
        let files = files
            .err()
            .map(|error| format!("the start's directories in the pool stay: {error}"));
        let mark = self.laid.take().map(|laid| self.lock.lift_boot_mark(laid));
        let mark = mark.and_then(Result::err).map(|error| error.to_string());
        files.into_iter().chain(mark).collect()
    }
}

/// Why a start ended with no device taken.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unreadied {
    /// The build does not serve the drive.
    Refused(String),
    /// The mark of the boot refused the start, or a lift ended it.
    Marked(String),
    Failed(String),
}

impl Unreadied {
    fn and(mut self, more: &dyn Display) -> Self {
        let (Self::Refused(line) | Self::Marked(line) | Self::Failed(line)) = &mut self;
        line.push_str(&format!("; {more}"));
        self
    }
}

struct Card {
    lock: Mutex<Option<OwnerLock>>,
    record: Mappings,
}

/// The lock and the record of each owner, in the owners' order. The first start of an owner takes the lock that its
/// record was read behind. Each later start takes the lock again and reads the mark and the record again behind it.
pub struct Cards {
    root: HeldDirectory,
    boot: Option<String>,
    owners: Vec<Card>,
}

impl Cards {
    /// # Errors
    ///
    /// [`Unreadied::Marked`] with the directory of the first owner that holds a mark of its own, as
    /// [`OwnerLock::admit_boot`] refuses it. [`Unreadied::Failed`] with the line of the first owner whose lock is
    /// refused or whose record does not read, is of another instance or boot than `shown`, or names no network
    /// function.
    pub fn read(
        several: &Several,
        root: &OwnerLock,
        shown: Option<(&str, &str)>,
    ) -> Result<Self, Unreadied> {
        let root = root.directory().try_clone();
        let root = root
            .map_err(|error| Unreadied::Failed(format!("the drive's state directory: {error}")))?;
        let boot = shown.map(|(_, boot)| boot);
        let owners = several.owners().iter().enumerate().map(|(owner, planned)| {
            let state = planned.config.state.as_path();
            let line = |why: String| format!("owner {owner} in {}: {why}", state.display());
            let refused = |why: String| Unreadied::Failed(line(why));
            let lock = OwnerLock::acquire_below(&root, state, true);
            let lock = lock.map_err(|error| refused(format!("its lock: {error}")))?;
            lock.admit_boot(boot)
                .map_err(|marked| Unreadied::Marked(line(marked.to_string())))?;
            let record = recorded(&lock, shown).map_err(refused)?;
            if record.eni.is_none() {
                return Err(refused(
                    "the mappings record no network function".to_owned(),
                ));
            }
            let lock = Mutex::new(Some(lock));
            Ok(Card { lock, record })
        });
        let owners = owners.collect::<Result<_, Unreadied>>()?;
        let boot = boot.map(str::to_owned);
        Ok(Self { root, boot, owners })
    }

    pub fn record(&self, owner: usize) -> Option<&Mappings> {
        self.owners.get(owner).map(|card| &card.record)
    }

    /// The record of each owner, in the owners' order.
    pub fn records(&self) -> Vec<Mappings> {
        let records = self.owners.iter().map(|card| card.record.clone());
        records.collect()
    }

    #[cfg(test)]
    pub(crate) fn stated(root: &OwnerLock, records: &[Mappings]) -> Self {
        let owners = records.iter().map(|record| Card {
            lock: Mutex::default(),
            record: record.clone(),
        });
        Self {
            root: root.directory().try_clone().unwrap(),
            boot: None,
            owners: owners.collect(),
        }
    }

    /// The lock of `owner`, whose state directory is `state`.
    ///
    /// # Errors
    ///
    /// The refusal of the lock, of a mark in the owner's directory, and of a record that names another function than
    /// the one the process took.
    pub(super) fn lock(&self, owner: usize, state: &Path) -> Result<OwnerLock, String> {
        let card = self.owners.get(owner);
        let card = card.ok_or_else(|| format!("the process read no record of owner {owner}"))?;
        let mut first = card.lock.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(first) = first.take() {
            return Ok(first);
        }
        let refused = |why: String| format!("the lock of {}: {why}", state.display());
        let lock = OwnerLock::acquire_below(&self.root, state, true);
        let lock = lock.map_err(|error| refused(error.to_string()))?;
        lock.admit_boot(self.boot.as_deref())
            .map_err(|marked| refused(marked.to_string()))?;
        let record = lock.mappings();
        let record = record.map_err(|error| refused(format!("the mappings: {error:?}")))?;
        let function = |record: &Mappings| (record.eni.clone(), record.marks.eni);
        if function(&record) != function(&card.record) {
            return Err(refused(
                "the mappings name another network function than the process took: stop the process and \
                 start it again"
                    .to_owned(),
            ));
        }
        Ok(lock)
    }
}

/// The record that stands behind `lock`, held to the instance and the boot in `shown`.
fn recorded(lock: &OwnerLock, shown: Option<(&str, &str)>) -> Result<Mappings, String> {
    let record = lock.mappings();
    let record = record.map_err(|error| format!("the mappings: {error:?}"))?;
    let (instance, boot) = shown.ok_or(
        "the host's instance and boot cannot be read, so the mappings are held to no boot",
    )?;
    let current = record.check_current(instance, boot);
    current
        .map_err(|other| format!("the mappings are not this host's from this boot: {other:?}"))?;
    Ok(record)
}

fn driven(
    lock: &OwnerLock,
    mapped: &NvmeBinding,
    shown: Option<(&str, &str)>,
) -> Result<Mappings, String> {
    let record = recorded(lock, shown)?;
    match &record.nvme {
        None => Err("the mappings record no volume".to_owned()),
        Some(entry) if entry != mapped => Err(format!(
            "the mappings record another device entry under the owner lock than the owners were planned \
             on: {} of kind {} against {} of kind {}",
            entry.bdf, entry.kind, mapped.bdf, mapped.kind
        )),
        Some(_) => Ok(record),
    }
}

/// Runs the steps ahead of the process's first device. `lift` proves the devices of an earlier process quiet and
/// lifts its mark ([`quiet_boot`](crate::storage::device::quiet_boot)); it answers `Err` where it lifted and where
/// it refused, and the start ends there.
///
/// # Errors
///
/// [`Unreadied`] with the line of the first step that refused. Behind the removal of the files that a lift left, each
/// line says what went back and what stays. A lift of the start's own mark that failed stands at the line's end.
pub fn readied(
    several: &Several,
    site: Site<'_>,
    lift: impl FnOnce(&OwnerLock) -> Result<(), String>,
) -> Result<Readied, Unreadied> {
    let failed = |what: String| Unreadied::Failed(what);
    if let Err(lacks) = &site.rings {
        return Err(Unreadied::Refused(Unfit::Rings(lacks.clone()).to_string()));
    }
    site.gate.map_err(Unreadied::Refused)?;
    let lock = OwnerLock::acquire(site.root).map_err(|error| match error.kind() {
        io::ErrorKind::WouldBlock => failed("refused: the state directory's lock is held".into()),
        _ => failed(format!("the state directory's lock: {error}")),
    })?;
    lift(&lock).map_err(Unreadied::Marked)?;
    let boot = site.shown.map(|(_, boot)| boot);
    let earlier = lock
        .admit_over(boot, site.pool)
        .map_err(|refused| Unreadied::Marked(refused.to_string()))?;
    let behind = |ended: Unreadied| {
        let earlier = earlier.iter();
        earlier.fold(ended, |ended, earlier| ended.and(earlier))
    };
    let admitted = several.admitted(
        site.host,
        site.locks,
        &site.seating,
        site.rings,
        site.observed,
    );
    let admitted = admitted.map_err(|unfit| behind(failed(unfit.to_string())))?;
    let laid = match (admitted.ground(), boot) {
        (Ground::Iommu, _) => None,
        (Ground::Files, Some(boot)) => {
            let laid = lock.lay_boot_mark(boot);
            Some(laid.map_err(|refused| behind(failed(refused.to_string())))?)
        }
        (Ground::Files, None) => {
            return Err(behind(failed(
                "the host's boot id cannot be read, so no mark of the boot is laid, and this host may run \
                 without an IOMMU"
                    .to_owned(),
            )));
        }
    };
    let taken = || {
        let drive = driven(&lock, site.mapped, site.shown).map_err(failed)?;
        let cards = Cards::read(several, &lock, site.shown)?;
        let held = several.held(&lock, site.pool, laid.as_ref(), admitted.ground());
        Ok((drive, cards, held.map_err(failed)?))
    };
    match taken() {
        Ok((drive, cards, held)) => Ok(Readied {
            lock,
            admitted,
            drive,
            cards,
            laid: Cell::new(laid),
            spent: Cell::new(false),
            held,
            observed: site.observed,
            earlier,
        }),
        Err::<_, Unreadied>(ended) => {
            let ended = behind(ended);
            Err(match laid.map(|laid| lock.lift_boot_mark(laid)) {
                Some(Err(unlifted)) => ended.and(&unlifted),
                _ => ended,
            })
        }
    }
}

#[cfg(test)]
#[path = "several_start_tests.rs"]
pub(crate) mod tests;
