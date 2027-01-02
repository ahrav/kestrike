//! On a host without an IOMMU a device can write the memory of a process that has ended, so the boot's mark
//! stays in place while a device may still write to that memory.
//!
//! Invariants:
//!
//! - MARK-BEFORE-DEVICE-WORK: with `listed` set, `lay_boot_mark` returns before [`guarded`] calls `up`.
//! - LIFTED-BEHIND-A-RELEASE: [`guarded`] calls `lift_boot_mark` for [`Custody::Released`] alone. The mark stays
//!   in place if `up` returns [`Custody::Kept`] or panics.
//! - ADMITTED-AHEAD-OF-THE-LAY: [`admitted`] is the admission of the marks and, on a listed host, the refusal of
//!   a boot id that does not read, with no lay. A caller that stands steps with no device work between the
//!   admission and the lay calls it ahead of them, so a mark that the admission refuses ends the start ahead of
//!   those steps with the words [`guarded`] gives it, and a start that ends inside them lays no mark.
//!   [`guarded`] runs the same admission again ahead of its lay.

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

/// The admission of the marks under `lock` in the boot whose id reads `boot`, on a host that is `listed` as one
/// that may run without an IOMMU (ADMITTED-AHEAD-OF-THE-LAY). It lays no mark.
///
/// # Errors
///
/// [`Unguarded::Marked`] if `admit_boot` fails, and [`Unguarded::Unlaid`] on a listed host whose `boot` is
/// `None`, in the words [`guarded`] refuses the same start with.
pub fn admitted(lock: &OwnerLock, boot: Option<&str>, listed: bool) -> Result<(), Unguarded> {
    lock.admit_boot(boot).map_err(Unguarded::Marked)?;
    if listed && boot.is_none() {
        let unread = "the host's boot id cannot be read, so no mark of the boot is laid, and this host \
                      may run without an IOMMU";
        return Err(Unguarded::Unlaid(unread.to_owned()));
    }
    Ok(())
}

/// The returned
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
    admitted(held, boot, listed)?;
    let laid = match boot.filter(|_| listed) {
        Some(boot) => {
            let laid = held.lay_boot_mark(boot);
            Some(laid.map_err(|refused| Unguarded::Unlaid(refused.to_string()))?)
        }
        None => None,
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
