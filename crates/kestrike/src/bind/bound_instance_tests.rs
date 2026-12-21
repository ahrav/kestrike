//! A bind of a controller records the mark of the kernel device object it moves, and holds the function at the
//! address to that mark behind its second check and behind its move.
//!
//! The expected number is the test's own `stat` of the fixture's function directory, read ahead of the bind. A
//! replacement is a new directory with the old one's files and links that takes the function's name while the
//! old one still stands: the same address, PCI pair, driver and serial, and another number.

use std::fs;
use std::os::unix::fs::MetadataExt;

use super::binder::{BindError, mappings_path};
use super::binder_tests::{ALLOWLISTED, bind_volume, new_binder, observed, untouched};
use super::fixture::{BDF, Fixture, VOLUME};
use super::mappings::Mappings;
use super::record_step::{RecordStep, SCRIPT, Script};
use crate::storage::device::{DeviceClaim, replace_function};

/// The round trip from a bind to a later start's claim. The bind's record is a format 5 record whose mark's
/// line holds the number of the function's directory, behind the PCI line, and the record the bind returns is
/// the one the file reads as. A claim over the entry a later start reads from the file is taken and holds the
/// function to the bound instance. Another volume then takes the address: the claim over the same entry refuses
/// `part=instance`. A bind that recorded no mark, or a number of its own, fails here.
#[test]
fn a_bind_records_the_mark_of_the_function_it_moved_and_a_later_claim_holds_the_function_to_it() {
    let fixture = Fixture::new(4096);
    let number = fs::metadata(fixture.host.pci(BDF)).unwrap().ino();
    let binder = new_binder(&fixture);
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED).map_err(|error| format!("{error:?}"));
    let path = mappings_path(&fixture.state_dir());
    let text = fs::read_to_string(&path).unwrap_or_default();
    let read = Mappings::read(&path).ok();
    let entry = read.as_ref().and_then(|record| record.nvme.clone());
    let claim = |entry: &super::NvmeBinding| {
        DeviceClaim::acquire(&fixture.host, entry)
            .map(|claim| claim.holds_instance())
            .map_err(|refused| refused.to_string())
    };
    let claimed = entry.as_ref().map(claim);
    replace_function(&fixture.host, BDF);
    let replaced = entry.as_ref().map(claim);
    drop(binder);
    drop(fixture);
    assert_eq!(
        bound.ok(),
        read,
        "the bind returns the record the file holds"
    );
    assert!(
        text.starts_with("format=5\n")
            && text.contains(&format!("nvme.pci=1d0f:8061\nnvme.instance={number}\n")),
        "{text}"
    );
    assert_eq!(claimed, Some(Ok(true)), "the bound instance is claimed");
    assert_eq!(
        replaced,
        Some(Err("SpdkAttachError::Identity part=instance".to_owned())),
        "another volume at the address"
    );
}

/// What one bind of the fixture's volume left: how it ended, in its debug form, whether its kernel saw a driver
/// write, whether a record stands, and the controller's driver and override.
type Left = (String, bool, bool, (Option<String>, Option<String>));

fn left(
    fixture: &Fixture,
    binder: &super::binder::Binder<super::fixture::FakeKernel>,
    bound: Result<Mappings, BindError>,
) -> Left {
    (
        format!("{:?}", bound.map(drop)),
        !untouched(binder),
        mappings_path(&fixture.state_dir()).exists(),
        observed(fixture, BDF),
    )
}

/// Another volume takes the address between the bind's two checks, while the record is published: the same
/// serial, pair, driver and override, so the second check reads the controller it read before. The bind holds
/// the function to the mark its record names and ends `Changed` with no driver write, and its record is removed.
/// A bind that read the mark once would have moved the volume that took the address under a record that names
/// the first.
#[test]
fn a_function_replaced_between_the_bind_s_two_checks_ends_the_bind_changed_with_no_driver_write() {
    let fixture = Fixture::new(4096);
    let host = fixture.host.clone();
    SCRIPT.set(Some(Script {
        outcomes: Vec::new(),
        reached: Vec::new(),
        observe: Box::new(move |step| {
            if step == RecordStep::Link {
                replace_function(&host, BDF);
            }
        }),
    }));
    let binder = new_binder(&fixture);
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED);
    let reached = SCRIPT.take().unwrap().reached;
    let links = reached.iter().filter(|(step, _)| *step == RecordStep::Link);
    let (links, seen) = (links.count(), left(&fixture, &binder, bound));
    drop(binder);
    drop(fixture);
    assert_eq!(links, 1, "premise: one replacement, at the record's link");
    assert_eq!(
        seen,
        (
            "Err(Changed)".to_owned(),
            false,
            false,
            (Some("nvme".to_owned()), None)
        )
    );
}

/// Another volume takes the address behind the bind's second check and ahead of its first driver write, so the
/// bind's three driver writes move the volume that took the address. The bind looks at the mark once more
/// behind its move and ends `Changed`: it restores the device it moved to the recorded driver and override and
/// removes its record. A bind that did not look behind its move would have ended bound, with a record that
/// names an instance that is gone.
#[test]
fn a_function_replaced_ahead_of_the_bind_s_move_ends_the_bind_changed_and_is_restored() {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    let host = fixture.host.clone();
    binder.kernel.before_write.replace(Some((
        "driver_override",
        Box::new(move || replace_function(&host, BDF)),
    )));
    let bound = bind_volume(&binder, VOLUME, ALLOWLISTED);
    let replaced = binder.kernel.before_write.borrow().is_none();
    let seen = left(&fixture, &binder, bound);
    drop(binder);
    drop(fixture);
    assert!(
        replaced,
        "premise: the replacement ran at the first driver write"
    );
    assert_eq!(
        seen,
        (
            "Err(Changed)".to_owned(),
            true,
            false,
            (Some("nvme".to_owned()), None)
        )
    );
}
