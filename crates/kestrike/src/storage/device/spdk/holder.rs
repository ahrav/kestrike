//! [`Holder`] identifies who holds the driver's controller. [`Sole`]
//! identifies the driver as its controller's only user.

use super::super::status::ControllerEvent;

pub trait Holder {
    /// Whether the driver itself holds its controller.
    const DRIVER: bool;

    /// The controller loss another driver on the same controller recorded.
    fn loss_seen(&self) -> Option<ControllerEvent>;

    /// The driver calls `lost` when it observes controller loss.
    fn lost(&self, event: ControllerEvent, code: Option<i32>);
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
