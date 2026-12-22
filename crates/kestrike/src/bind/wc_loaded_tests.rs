//! The loaded-module check of the write-combining manifest.
//!
//! `Host::check_wc_loaded` passes only when every approved module is loaded and reports its approved
//! `srcversion`, and refuses `WcError::Loaded` naming the first module of the manifest that fails. A
//! `srcversion` a mount covers, or one read beside an unreadable mount table, counts as none reported.
//!
//! Every case builds its own fixture host, whose manifest approves `vfio_pci`, `vfio` and `vfio_pci_core`, all
//! three loaded and reporting the approved `srcversion` under a mount table that covers none of them. One edit
//! is applied, the check runs, and the fixture is dropped before the test asserts on the returned value.
//!
//! - `every_approved_module_loaded_under_its_srcversion_passes`: the control, no edit. It is also the premise
//!   of the other tests: a refusal there comes from the edit alone.
//! - `an_approved_module_that_reports_no_srcversion_is_refused_loaded`: the attribute is absent (the module is
//!   not loaded), a mount the table lists covers the module's directory, or the mount table cannot be read.
//! - `an_approved_module_that_reports_another_srcversion_is_refused_loaded`: another value, and the approved
//!   value followed by bytes beyond its one newline.
//! - `the_refusal_names_the_first_failing_module_of_the_manifest`: two approved modules fail, in each order of
//!   the two kinds of failure, and the refusal names the one the manifest lists first.

use std::fs;

use super::fixture::{Fixture, SRCVERSION};
use super::wc::WcError;

/// The approved modules, in manifest order.
const MODULES: [&str; 3] = ["vfio_pci", "vfio", "vfio_pci_core"];

#[unit_fixture]
/// A mount table that covers no module directory, followed by `tail`.
fn mounts(tail: &str) -> String {
    format!(
        "/dev/nvme0n1p1 / xfs rw 0 0\nsysfs /sys sysfs rw 0 0\ndebugfs /sys/kernel/debug debugfs rw 0 0\n{tail}"
    )
}

#[unit_fixture]
fn attribute(module: &str) -> String {
    format!("sys/module/{module}/srcversion")
}

#[unit_fixture]
/// Removes `module`'s `srcversion` attribute, as for a module that is not loaded.
fn unload(fixture: &Fixture, module: &str) {
    fs::remove_file(fixture.root.join(attribute(module))).unwrap();
}

#[unit_fixture]
/// The outcome of `check_wc_loaded` on a fixture host with the three modules approved, loaded and reporting the
/// approved `srcversion`, after `edit`. The fixture is dropped before the outcome returns.
fn loaded_after(edit: impl FnOnce(&Fixture)) -> Result<(), WcError> {
    let fixture = Fixture::new(512);
    let mut manifest = Fixture::manifest_of(&fixture.host);
    for name in &MODULES[1..] {
        let mut module = manifest.modules[0].clone();
        module.name = (*name).to_owned();
        fixture.file(&format!("sys/module/{name}/initstate"), "live\n");
        fixture.file(&attribute(name), &format!("{}\n", module.srcversion));
        manifest.modules.push(module);
    }
    fixture.mounts(&mounts(""));
    edit(&fixture);
    let outcome = fixture.host.check_wc_loaded(&manifest);
    drop(fixture);
    outcome
}

fn refused(module: &str) -> Result<(), WcError> {
    Err(WcError::Loaded(module.to_owned()))
}

#[test]
fn every_approved_module_loaded_under_its_srcversion_passes() {
    let outcome = loaded_after(|_| {});
    assert_eq!(outcome, Ok(()));
}

#[test]
fn an_approved_module_that_reports_no_srcversion_is_refused_loaded() {
    let mut wrong = Vec::new();
    for module in MODULES {
        let absent = loaded_after(|fixture| unload(fixture, module));
        if absent != refused(module) {
            wrong.push(format!("{module} not loaded: {absent:?}"));
        }
        let covered = loaded_after(|fixture| {
            let cover = format!("tmpfs /sys/module/{module} tmpfs rw 0 0\n");
            fixture.mounts(&mounts(&cover));
        });
        if covered != refused(module) {
            wrong.push(format!("{module} under a mount: {covered:?}"));
        }
    }
    // With no mount table every approved module's attribute is unverifiable, so the first of the manifest is named.
    let unreadable = loaded_after(|fixture| {
        fs::remove_file(fixture.root.join("proc/thread-self/mountinfo")).unwrap()
    });
    if unreadable != refused(MODULES[0]) {
        wrong.push(format!("beside an unreadable mount table: {unreadable:?}"));
    }
    assert!(
        wrong.is_empty(),
        "an approved module that reports no srcversion was not refused Loaded by name: {wrong:#?}"
    );
}

#[test]
fn an_approved_module_that_reports_another_srcversion_is_refused_loaded() {
    let mut wrong = Vec::new();
    for module in MODULES {
        for reported in [
            "0000\n".to_owned(),
            format!("{SRCVERSION}\n\n"),
            format!("{SRCVERSION} \n"),
            format!("{SRCVERSION}0\n"),
        ] {
            let outcome = loaded_after(|fixture| fixture.file(&attribute(module), &reported));
            if outcome != refused(module) {
                wrong.push(format!("{module} reporting {reported:?}: {outcome:?}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "an approved module that reports another srcversion was not refused Loaded by name: {wrong:#?}"
    );
}

#[test]
fn the_refusal_names_the_first_failing_module_of_the_manifest() {
    // The earlier module is not loaded and the later one reports another value.
    let absent_first = loaded_after(|fixture| {
        unload(fixture, MODULES[1]);
        fixture.file(&attribute(MODULES[2]), "0000\n");
    });
    // The earlier module reports another value and the later one is not loaded.
    let differing_first = loaded_after(|fixture| {
        fixture.file(&attribute(MODULES[0]), "0000\n");
        unload(fixture, MODULES[2]);
    });
    // Both are not loaded.
    let both_absent = loaded_after(|fixture| {
        unload(fixture, MODULES[1]);
        unload(fixture, MODULES[2]);
    });
    assert_eq!(
        (absent_first, differing_first, both_absent),
        (
            refused(MODULES[1]),
            refused(MODULES[0]),
            refused(MODULES[1])
        ),
        "the refusal names the first failing module in manifest order"
    );
}
