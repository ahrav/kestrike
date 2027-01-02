//! The request driver's build over the hardware transport: one case that only builds.
//!
//! Every other case of the parent module that turns a driver runs it over simulated links, and the library's own build holds the driver's functions to every [`Datagrams`] transport where the hosted runtime calls them; that runtime builds its driver over a borrowed transport alone. [`every_public_function`] is generic over the datagram transport, takes it by value and calls each public function of the driver once. Its body is checked under `Datagrams` alone, so a public function of the driver that asks more of its transport than `Datagrams` fails the build of this target, and a bound on the driver's build that a borrowed transport and the simulated links meet fails here and nowhere else. The case names the function with the burst over the ENA port, the transport the native bring-up builds, which adds that the burst is such a transport. The case only builds: it shows that each public function type-checks over the hardware transport's burst type.

use crate::native::{Burst, EnaPort};
use crate::net::auth::KeyEntry;
use crate::net::datagram::Datagrams;
use crate::net::driver::{Counters, Driver, DriverConfig, DriverError, DriverMemory, Submit};
use crate::storage::EngineBudget;

use super::fixed;

/// Builds a driver over `transport` and calls each of its public functions once, with arguments that only type-check: `new`, `session_generation`, `turn`, `submit`, `admitted_us`, `cancel`, `retired`, `take`, `peers_changed`, `peers` and `counters`.
fn every_public_function<'m, D: Datagrams<'m>>(
    config: DriverConfig<'_>,
    memory: DriverMemory<'m>,
    transport: D,
    keys: &[KeyEntry<'_>],
    budget: &mut EngineBudget,
    submit: Submit,
) -> Result<Counters, DriverError> {
    let mut driver = Driver::new(config, memory, transport, keys, 1, budget, fixed(0xC0))
        .map_err(|refused| refused.error)?;
    let _generation = driver.session_generation(0);
    let _next = driver.turn(0);
    if let Ok(id) = driver.submit(submit, 0) {
        let _admitted = driver.admitted_us(id);
        let _cancelled = driver.cancel(id);
        let _retired = driver.retired(id);
        let _taken = driver.take(id);
    }
    let _changed = driver.peers_changed();
    let _rows = driver.peers().count();
    Ok(driver.counters())
}

/// THE DRIVER BUILDS OVER THE HARDWARE TRANSPORT: [`every_public_function`] is named once with the burst over the ENA port. The case passes wherever it builds, and a bound on the driver's functions beyond [`Datagrams`] fails the build.
#[test]
fn every_public_function_of_the_driver_builds_over_the_hardware_transport_s_burst() {
    let _named = every_public_function::<Burst<'_, EnaPort<'_>>>;
}
