//! On a host without an IOMMU a device can write the memory of a process that has ended, so the boot's mark
//! stays in place while a device may still write to that memory.
//!
//! Invariants:
//!
//! - MARK-BEFORE-DEVICE-WORK: with `listed` set, `lay_boot_mark` returns before [`guarded`] calls `up`.
//! - LIFTED-BEHIND-A-RELEASE: [`guarded`] calls `lift_boot_mark` for [`Custody::Released`] alone. The mark stays
//!   in place if `up` returns [`Custody::Kept`] or panics.

use std::borrow::Borrow;
use std::fmt;

use super::boot_mark::BootMarkRefusal;
use super::lock::OwnerLock;

/// `Released` carries the steps' result once every device has lost its access to the start's memory. `Kept`
/// carries the reason a device may still reach that memory.
pub enum Custody<T> {
    Released(T),
    Left(T),
    Kept(String),
}

#[derive(Debug)]
pub enum Unguarded {
    Marked(BootMarkRefusal),
    Unlaid(String),
}

impl fmt::Display for Unguarded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Marked(refused) => refused.fmt(f),
            Self::Unlaid(why) => f.write_str(why),
        }
    }
}

/// `listed` is `true` where the host's DMA policy admits a host without an IOMMU. The returned
/// [`BootMarkRefusal`] is the error of `lift_boot_mark`.
///
/// # Errors
///
/// `guarded` returns [`Unguarded::Marked`] if `admit_boot` fails. With `listed` set it returns
/// [`Unguarded::Unlaid`] if `boot` is `None` or `lay_boot_mark` fails. Both errors precede the call of `up`.
pub fn guarded<L: Borrow<OwnerLock>, T>(
    lock: &mut L,
    boot: Option<&str>,
    listed: bool,
    up: impl FnOnce(&mut L) -> Custody<T>,
) -> Result<(Custody<T>, Option<BootMarkRefusal>), Unguarded> {
    let held: &OwnerLock = (*lock).borrow();
    held.admit_boot(boot).map_err(Unguarded::Marked)?;
    let laid = match (listed, boot) {
        (false, _) => None,
        (true, Some(boot)) => {
            let laid = held.lay_boot_mark(boot);
            Some(laid.map_err(|refused| Unguarded::Unlaid(refused.to_string()))?)
        }
        (true, None) => {
            let unread = "the host's boot id cannot be read, so no mark of the boot is laid, and this host \
                          may run without an IOMMU";
            return Err(Unguarded::Unlaid(unread.to_owned()));
        }
    };
    let custody = up(lock);
    let unlifted = match (&custody, laid) {
        (Custody::Released(_), Some(laid)) => {
            let held: &OwnerLock = (*lock).borrow();
            held.lift_boot_mark(laid).err()
        }
        _ => None,
    };
    Ok((custody, unlifted))
}
