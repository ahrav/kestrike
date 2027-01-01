//! The stop of a range's incarnation for the custody of an unwind ([`Held::Unwound`]), read at [`stop`] over a
//! lender that records its calls. A connect that unwound ahead of its take of the leased driver left that
//! driver with the lender: the stop takes it, stops it ahead of the port and credits its proof, and reports no
//! place as unproven. Where the lender holds none, a release or a connect took the driver and dropped it in
//! the frame that unwound: the stop credits no proof and reports the unwind.

use std::cell::{Cell, RefCell};

use super::{Devices, Held, Place, Stuck, stop};
use crate::native::{DeviceLease, DeviceStopped, Environment, registration_tests};
use crate::storage::device::sim::SimDisk;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, device_with};

/// A range's devices: the leased driver until a connect takes it, the lease whose proof the driver's stop
/// returns, and each call in its order.
struct Lender {
    leased: Cell<Option<SimDisk>>,
    lease: Cell<Option<DeviceLease>>,
    calls: RefCell<Vec<&'static str>>,
}

impl Devices<SimDisk, ()> for Lender {
    type Port = ();
    type Serial<'g> = ();

    fn serial(&self) {}

    fn now_us(&self) -> u64 {
        0
    }

    fn pause(&self) {}

    fn driver(&self, disk: SimDisk) -> Result<DeviceStopped, String> {
        self.calls.borrow_mut().push("driver");
        drop(disk);
        let lease = self.lease.take().ok_or("the lender's lease is out")?;
        Ok(lease.stopped())
    }

    fn unconnected(&self) -> Option<SimDisk> {
        self.calls.borrow_mut().push("unconnected");
        self.leased.take()
    }

    fn port(&self, (): ()) -> (Option<()>, Result<(), String>) {
        self.calls.borrow_mut().push("port");
        (Some(()), Ok(()))
    }
}

type Unwound<'s, 'a, 'm> = Held<'s, 'a, 'm, TestPlatform, SimDisk, ()>;

/// One row: its name, whether the lender holds the driver, the transport the custody carries, the lender's
/// calls in their order and the places the stop reports.
type Row = (
    &'static str,
    bool,
    Option<()>,
    &'static [&'static str],
    Vec<Stuck>,
);

/// The custody of an unwind says that a frame dropped what it held, and the lender says whether that was the
/// range's driver. The rows, by what the lender holds and whether the custody carries the transport:
///
/// - The lender still holds the leased driver, as behind a connect that unwound ahead of its take. The stop
///   asks the lender, stops that driver ahead of the port and credits its proof, which the registration takes
///   as the stop of its one leased device; no place is reported.
/// - The lender holds none, as behind a connect that took the driver and unwound, or a volume's release that
///   unwound. The stop makes no driver call, credits no proof, stops the port and reports the unwind.
/// - The lender holds none and the custody carries no transport, as behind an owner's shutdown that unwound.
///   The stop reports the unwind and has no port to stop.
///
/// A stop that never asks its lender fails the first row at its calls: the leased driver gets no stop, no
/// proof is credited and the unwind is reported for a controller that nothing attached.
#[test]
fn the_stop_of_an_unwound_custody_stops_the_driver_its_lender_still_holds_and_credits_that_proof() {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let unwound = vec![Stuck {
        place: Place::Unwound,
        cause: None,
    }];
    let rows: [Row; 3] = [
        (
            "the lender holds the driver",
            true,
            Some(()),
            &["unconnected", "driver", "port"],
            Vec::new(),
        ),
        (
            "the lender holds none",
            false,
            Some(()),
            &["unconnected", "port"],
            unwound.clone(),
        ),
        (
            "the lender holds none, and the owner held the transport",
            false,
            None,
            &["unconnected"],
            unwound,
        ),
    ];
    for (row, lends, transport, calls, stuck) in rows {
        let lender = Lender {
            leased: Cell::new(lends.then(|| device_with(7, BUFFER).0)),
            lease: Cell::new(lends.then(|| registration.device_attached())),
            calls: RefCell::default(),
        };
        let leased = registration.devices();
        let held: Unwound<'_, '_, '_> = Held::Unwound(transport);
        let left = stop(held, &lender);
        assert_eq!(&lender.calls.borrow()[..], calls, "{row}");
        assert!(
            lender.leased.take().is_none(),
            "{row}: the lender is empty behind the stop"
        );
        assert_eq!(left.stuck, stuck, "{row}");
        assert_eq!(
            left.port, transport,
            "{row}: the port of the transport it was handed"
        );
        assert_eq!(left.proof.is_some(), lends, "{row}");
        assert_eq!(leased, u32::from(lends), "{row}: premise: the leases out");
        if let Some(proof) = left.proof {
            assert_eq!(
                registration.device_stopped(proof).map_err(drop),
                Ok(()),
                "{row}: the proof is the leased device's"
            );
            assert_eq!(registration.devices(), 0, "{row}");
        }
    }
}
