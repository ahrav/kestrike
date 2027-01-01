//! `release` of a guarded ENI that another actor binds to a third driver between the restore's unbind of it
//! from `vfio-pci` and the restore's second read of its driver link. Release answers `Changed` when a device
//! sits at its restore on a driver release may not unbind it from, and then writes nothing for it. The last case
//! exchanges the function at the address around the restore's override writes.

use super::binder::{BindError, mappings_path};
use super::binder_tests::{CONTROLLER, ENA, bind_eni, exchanged, new_binder, observed};
use super::expected_identity_tests::recorded_on_vfio;
use super::fixture::{ENI_BDF, FakeKernel, FakeMetadata, Fixture};
use super::host::Kernel;
use super::identity::ControllerIdentity;
use super::replay_control;
use std::cell::Cell;
use std::fs;
use std::rc::Rc;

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
                let actor = FakeKernel::new(&host);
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

/// Another function takes the address of a device during its release. In the rows `temporary` and `recorded` it does so
/// ahead of an override write: the driver's name that a device on no driver gets ahead of its bind, and the recorded
/// override of a device that is back on its driver. The write goes through the directory that the release holds and
/// fails there, where a write by the address would land on the other function. In the row `written` it does so behind
/// the recorded override's write and ahead of the closing read, which reads the other function then and passes it. In
/// the row `closing` it does so behind that read, which the function that left still answered, and ahead of the
/// comparison of the address. Release answers `Changed` in both, where the closing read alone would end the record. Each
/// row ends with the record in place.
#[test]
fn a_function_that_takes_the_address_around_the_restored_override_gets_no_write_and_the_record_stays()
 {
    let controller = (CONTROLLER, "0000:00:1f.0/driver_override");
    let eni = (ENA, "0000:00:06.0/driver_override");
    for (device, at) in [controller, eni] {
        for row in ["temporary", "recorded", "written", "closing"] {
            let (bdf, _, driver) = device;
            let fixture = Fixture::new(4096);
            let (host, binder) = (fixture.host.clone(), new_binder(&fixture));
            if driver == "nvme" {
                recorded_on_vfio(&fixture, ControllerIdentity::EBS).unwrap();
            } else {
                bind_eni(&binder, None, &FakeMetadata::new()).unwrap();
            }
            let returned = [
                (host.unbind_file("vfio-pci"), bdf),
                (host.pci(bdf).join("driver_override"), driver),
                (host.bind_file(driver), bdf),
            ];
            let back = if row == "temporary" {
                1
            } else {
                returned.len()
            };
            for (path, value) in &returned[..back] {
                binder.kernel.write(path, value).unwrap();
            }
            let path = mappings_path(&fixture.state_dir());
            let (record, root) = (fs::read(&path).unwrap(), fixture.root.clone());
            let seen = matches!(row, "written" | "closing");
            let other = if seen { "(null)" } else { "pci-stub" };
            let acted = Rc::new(Cell::new(false));
            let act = {
                let acted = acted.clone();
                move || {
                    exchanged(&root, &host, device, (driver, other));
                    acted.set(true);
                }
            };
            let (kernel, mut ahead) = (&binder.kernel, None);
            match row {
                "closing" => ahead = Some(replay_control::ahead_of("expectedRead", act)),
                "written" => drop(kernel.after_write.replace(Some((at, Box::new(act))))),
                _ => drop(kernel.before_write.replace(Some((at, Box::new(act))))),
            }
            let before = binder.kernel.writes.borrow().len();
            let refused = binder.release(&[]).expect_err(at);
            drop(ahead);
            let writes = binder.kernel.writes.borrow()[before..].len();
            let absent = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
            assert!(acted.get(), "{at}, {row}: the exchange");
            let changed = match refused {
                BindError::Step {
                    step: "override",
                    error: Some(error),
                    ..
                } if absent(&error) => false,
                BindError::Changed => true,
                other => panic!("{at}, {row}: {other}"),
            };
            let stated = |function: std::path::PathBuf| {
                fs::read_to_string(function.join("driver_override")).unwrap()
            };
            let left = match row {
                "temporary" => "vfio-pci",
                "recorded" => driver,
                _ => "(null)",
            };
            assert_eq!(
                (changed, writes),
                (seen, 1),
                "{at}, {row}: the release's end and its driver writes"
            );
            assert_eq!(
                stated(fixture.host.pci(bdf)),
                format!("{other}\n"),
                "{at}, {row}"
            );
            assert_eq!(
                stated(fixture.root.join("left")),
                format!("{left}\n"),
                "{at}, {row}"
            );
            assert_eq!(
                fs::read(&path).ok(),
                Some(record),
                "{at}, {row}: the record"
            );
        }
    }
}
