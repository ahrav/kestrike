//! The stop of a range's incarnation for the custody of an unwind ([`Held::Unwound`]), read at [`stop`] over a
//! lender that records its calls. A connect that unwound ahead of its take of the leased driver left that
//! driver with the lender: the stop takes it, stops it ahead of the port and credits its proof, and reports no
//! place as unproven. Where the lender holds none, a release or a connect took the driver and dropped it in
//! the frame that unwound: the stop credits no proof and reports the unwind. A lent driver whose drain stays
//! unproven is reported at the driver's place with the drain's cause, and credits no proof.

use std::cell::{Cell, RefCell};

use super::{Devices, Held, Place, Stuck, stop};
use crate::native::{DeviceLease, DeviceStopped, Environment, RangeTenure, registration_tests};
use crate::storage::device::sim::SimDisk;
use crate::storage::test_platform::TestPlatform;
use crate::storage::volume_fixture::{BUFFER, device_with};

/// A range's devices: the leased driver until a connect takes it, the range's lease and the tenure it was
/// leased for, whose drain the driver's stop certifies, the cause that drain fails with where it is to fail,
/// and each call in its order.
struct Lender {
    leased: Cell<Option<SimDisk>>,
    lease: Cell<Option<DeviceLease>>,
    tenure: RangeTenure,
    undrained: Option<&'static str>,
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
        if let Some(cause) = self.undrained {
            return Err(cause.to_owned());
        }
        let lease = self.lease.take().ok_or("the lender's lease is out")?;
        Ok(lease.drained(self.tenure))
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

/// One row: its name, whether the lender holds the driver, the cause that driver's drain fails with where it
/// fails, the transport the custody carries, the lender's calls in their order and the places the stop reports.
type Row = (
    &'static str,
    bool,
    Option<&'static str>,
    Option<()>,
    &'static [&'static str],
    Vec<Stuck>,
);

/// The custody of an unwind says that a frame dropped what it held, and the lender says whether that was the
/// range's driver. Each row leases the range to its tenure ahead of the stop, as the drive's holder does ahead
/// of a connect, so one lease of the range is out in every row. The rows, by what the lender holds and
/// whether the custody carries the transport:
///
/// - The lender still holds the leased driver, as behind a connect that unwound ahead of its take. The stop
///   asks the lender, stops that driver ahead of the port and credits its proof, which the registration takes
///   as the drain of the range's tenure; no place is reported.
/// - The lender holds none, as behind a connect that took the driver and unwound, or a volume's release that
///   unwound. The stop makes no driver call, credits no proof, stops the port and reports the unwind.
/// - The lender holds none and the custody carries no transport, as behind an owner's shutdown that unwound.
///   The stop reports the unwind and has no port to stop.
/// - The lender still holds the leased driver and that driver's drain stays unproven. The stop reports the
///   driver's place with the drain's cause, credits no proof, stops the port and reports no unwind.
///
/// In each row without a proof the range's lease stays counted. The case then retires it by a proof of the
/// row's tenure that stands in for the proof of the drive's holder.
///
/// A stop that never asks its lender fails the first row at its calls: the untaken leased driver gets no
/// stop, no proof is credited and the unwind is reported in its place. A stop that asks and drops the error
/// of the lent driver's drain fails the last row: it reports no place for a driver that is not proven
/// stopped.
#[test]
fn the_stop_of_an_unwound_custody_stops_the_driver_its_lender_still_holds_and_credits_that_proof() {
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::ready(&env, &arena);
    let unwound = vec![Stuck {
        place: Place::Unwound,
        cause: None,
    }];
    let undrained = "the drain of the lent driver stayed unproven";
    let rows: [Row; 4] = [
        (
            "the lender holds the driver",
            true,
            None,
            Some(()),
            &["unconnected", "driver", "port"],
            Vec::new(),
        ),
        (
            "the lender holds none",
            false,
            None,
            Some(()),
            &["unconnected", "port"],
            unwound.clone(),
        ),
        (
            "the lender holds none, and the owner held the transport",
            false,
            None,
            None,
            &["unconnected"],
            unwound,
        ),
        (
            "the lender holds the driver, whose drain stays unproven",
            true,
            Some(undrained),
            Some(()),
            &["unconnected", "driver", "port"],
            vec![Stuck {
                place: Place::Driver,
                cause: Some(undrained.to_owned()),
            }],
        ),
    ];
    for (at, (row, lends, undrained, transport, calls, stuck)) in rows.into_iter().enumerate() {
        // The range is leased to the tenure's driver ahead of its connect, as the drive's holder leases it.
        let tenure = RangeTenure {
            range: 1,
            tenure: at as u64 + 1,
        };
        let lender = Lender {
            leased: Cell::new(lends.then(|| device_with(7, BUFFER).0)),
            lease: Cell::new(Some(registration.range_attached(tenure))),
            tenure,
            undrained,
            calls: RefCell::default(),
        };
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
        assert_eq!(
            left.proof.is_some(),
            lends && undrained.is_none(),
            "{row}: a proof where the lent driver drained, and nowhere else"
        );
        assert_eq!(
            (registration.devices(), registration.range_leased()),
            (1, true),
            "{row}: the range's lease is counted until a proof of its tenure retires it"
        );
        // The assertions above hold that the stop credited no proof here. The lease is still out: in a
        // running range the dropped or undrained driver's lease passes to the drive's holder, whose proof of
        // the tenure retires it. The proof below stands in for the holder's; it is no proof of a driver
        // that failed its drain.
        let proof = left.proof.or_else(|| {
            let lease = lender.lease.take();
            lease.map(|lease| lease.drained(tenure))
        });
        let proof = proof.expect("the stop's proof, or the lease it left out");
        assert_eq!(
            registration.device_stopped(proof).map_err(drop),
            Ok(()),
            "{row}: the proof names the range's tenure"
        );
        assert_eq!(
            (registration.devices(), registration.range_leased()),
            (0, false),
            "{row}"
        );
    }
}
