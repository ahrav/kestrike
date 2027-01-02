//! `release` of a guarded ENI that another actor binds to a third driver between the restore's unbind of it
//! from `vfio-pci` and the restore's second read of its driver link. Release answers `Changed` when a device
//! sits at its restore on a driver release may not unbind it from, and then writes nothing for it.

use super::binder::{BindError, mappings_path};
use super::binder_tests::{bind_eni, new_binder, observed};
use super::fake_routes4;
use super::fixture::{ENI_BDF, FakeKernel, FakeMetadata, Fixture};
use super::host::Kernel;
use std::fs;

/// What a release left behind: its answer, the ENI's driver and override, whether the record stayed,
/// and the driver writes that named the ENI after release's own unbind of it.
struct Released {
    answer: String,
    changed: bool,
    driver: Option<String>,
    driver_override: Option<String>,
    kept: bool,
    later_writes: Vec<(String, String)>,
}

/// Binds the ENI alone, then releases it. With `third` set, another actor binds the ENI to that
/// driver, through a kernel of its own, right after release's unbind of the ENI from `vfio-pci` took
/// effect: the device is unbound at that instant, so the actor writes its override and its bind. No
/// volume is bound, so the bind runs no process walk, which refuses where root's directories appear
/// owned by another user.
fn release_with_a_bind_after_the_unbind(third: Option<&'static str>) -> Released {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
    assert_eq!(
        observed(&fixture, ENI_BDF).0.as_deref(),
        Some("vfio-pci"),
        "premise: the ENI is bound"
    );
    if let Some(third) = third {
        let host = fixture.host.clone();
        binder.kernel.after_write.replace(Some((
            "/unbind=0000:00:06.0",
            Box::new(move || {
                assert_eq!(
                    host.driver(ENI_BDF),
                    None,
                    "premise: release's unbind took effect"
                );
                let actor = fake_routes4::kernel(&host);
                fs::create_dir_all(host.sys.join("bus/pci/drivers").join(third)).unwrap();
                actor
                    .write(&host.pci(ENI_BDF).join("driver_override"), third)
                    .unwrap();
                actor.write(&host.bind_file(third), ENI_BDF).unwrap();
            }),
        )));
    }
    let before = binder.kernel.writes.borrow().len();
    let released = binder.release(&[]);
    let writes = binder.kernel.writes.borrow()[before..].to_vec();
    let unbind = writes
        .iter()
        .position(|(path, value)| path.ends_with("/unbind") && value == ENI_BDF);
    let later_writes = unbind.map_or_else(Vec::new, |at| {
        writes[at + 1..]
            .iter()
            .filter(|(path, value)| path.contains(ENI_BDF) || value == ENI_BDF)
            .cloned()
            .collect()
    });
    let (driver, driver_override) = observed(&fixture, ENI_BDF);
    Released {
        answer: format!("{released:?}"),
        changed: matches!(released, Err(BindError::Changed)),
        driver,
        driver_override,
        kept: mappings_path(&fixture.state_dir()).exists(),
        later_writes,
    }
}

/// Release answers `Changed` "when a device sits at its restore on a driver release may not unbind it
/// from, `vfio-pci` without a guard or any third driver, which then writes nothing for it". Here the
/// guarded ENI reaches a third driver between restore's unbind and restore's second read of the driver
/// link, so that read finds it there: release must write nothing more for it and answer `Changed`.
#[test]
fn release_writes_nothing_for_an_eni_bound_to_a_third_driver_after_its_unbind() {
    let seen = release_with_a_bind_after_the_unbind(Some("pci-stub"));
    assert_eq!(
        (seen.driver.as_deref(), seen.kept),
        (Some("pci-stub"), true),
        "premise: the ENI stays on the third driver and the record stays: {}",
        seen.answer
    );
    assert_eq!(
        seen.later_writes,
        [] as [(String, String); 0],
        "release wrote for a device its restore read on a third driver; it answered {} and left override {:?}",
        seen.answer,
        seen.driver_override
    );
    assert!(
        seen.changed,
        "a device on a third driver at its restore answers Changed: {}",
        seen.answer
    );
    assert_eq!(
        seen.driver_override.as_deref(),
        Some("pci-stub"),
        "the other actor's override stays"
    );
}

/// The control: the same bind and release with no other actor restores the ENI and removes the record.
#[test]
fn release_with_no_other_actor_restores_the_eni() {
    let seen = release_with_a_bind_after_the_unbind(None);
    assert_eq!(seen.answer, "Ok(())");
    assert_eq!((seen.driver.as_deref(), seen.kept), (Some("ena"), false));
}
