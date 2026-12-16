//! The driver compiled a second time with one planted break in the steady phase. `closed.rs` and
//! `driver.rs` are loaded by `#[path]` as they stand, beside the siblings they name. The sibling
//! `steady` is the planted one: it runs the steady requests through the driver's closed loop with
//! one slot, a send loop that sends only while no request is in flight and that sets a request's
//! intended send to the time of the turn that admits it.

use super::support_tests::Rig;
use super::{client, content, samples, tape};

mod steady {
    use std::io::Write;

    use super::client::Client;
    use super::driver::{Run, Stop};
    use super::samples::{Phase, Row};
    use super::tape::Request;

    impl<C: Client, W: Write> Run<'_, C, W> {
        /// The planted break: the next request starts when the one before it has ended.
        pub(super) fn steady<'t>(
            &mut self,
            requests: &'t [Request],
            _begin_us: u64,
            rows: &mut Vec<Option<Row>>,
        ) -> Result<Vec<&'t Request>, Stop> {
            self.closed(Phase::Steady, 1, |at, _| requests.get(at), rows)?;
            Ok(Vec::new())
        }
    }
}

#[allow(clippy::duplicate_mod)]
#[path = "closed.rs"]
mod closed;
#[allow(clippy::duplicate_mod)]
#[path = "driver.rs"]
mod driver;

/// The planted driver on `rig`, writing to `out`.
pub(super) fn drive(
    rig: &mut Rig,
    tape: &tape::Tape,
    out: &mut Vec<u8>,
) -> Result<(), driver::Stop> {
    driver::drive(rig, tape, out)
}
