//! [`Holder`] identifies who holds the driver's controller. [`Sole`]
//! identifies the driver as its controller's only user.

use super::super::disk::LossWord;
use super::super::status::ControllerEvent;
use crate::native::{DeviceLease, DeviceStopped};

/// `SeatPhase` is the state of one lent range, shared by its driver and the controller's holder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SeatPhase {
    /// The holder has the range's queue pairs and may lend them.
    Free,
    /// A driver serves the range and may call the native layer.
    Lent,
    /// The driver's stop began and its drain polls may still call the native layer.
    Stopping,
    /// The driver makes no further native call and its range is not drained.
    Quiet,
    /// The driver proved its range drained.
    Drained,
    /// The driver was dropped while it could still call the native layer.
    Ended,
    /// The holder's bound for the range passed while its driver could still call the native layer.
    Overdue,
}

pub trait Holder {
    /// Whether the driver itself holds its controller.
    const DRIVER: bool;

    /// The controller loss another driver on the same controller recorded.
    fn loss_seen(&self) -> Option<ControllerEvent>;

    /// The driver calls `lost` when it observes controller loss.
    fn lost(&self, event: ControllerEvent, code: Option<i32>);

    /// A lent driver calls `turned` when its range enters `phase`.
    #[inline(always)]
    fn turned(&self, _phase: SeatPhase) -> bool {
        false
    }

    /// Whether the holder proved the controller disabled.
    #[inline(always)]
    fn disabled(&self) -> bool {
        false
    }

    #[inline(always)]
    fn unwritten(&self) {}

    /// Whether the driver's native calls ended: the holder's bound for its range passed, or the driver
    /// reported [`SeatPhase::Quiet`].
    #[inline(always)]
    fn quiet(&self) -> bool {
        false
    }

    /// `proof` turns the lease of a driver that observed its stop into the stop proof.
    #[inline(always)]
    fn proof(&self, lease: DeviceLease) -> DeviceStopped {
        lease.stopped()
    }

    /// `word` returns the loss word other threads read for a driver whose own word is `own`.
    #[inline(always)]
    fn word(&self, own: LossWord) -> LossWord {
        own
    }

    #[inline(always)]
    fn left(&self, _lease: DeviceLease) {}
}

#[derive(Debug)]
pub struct Sole;

const _: () = assert!(size_of::<Sole>() == 0);

impl Holder for Sole {
    const DRIVER: bool = true;

    #[inline(always)]
    fn loss_seen(&self) -> Option<ControllerEvent> {
        None
    }

    #[inline(always)]
    fn lost(&self, _: ControllerEvent, _: Option<i32>) {}
}
