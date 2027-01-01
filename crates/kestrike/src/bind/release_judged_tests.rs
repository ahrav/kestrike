//! A release acts on the record, the directory and the function that it judged.
//!
//! Each case puts another entry at a name between the release's judgment of what stood there and its act, and
//! reads what the other entry holds behind the release. No case binds a volume, so no process walk runs.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::binder::{BindError, Binder, Released, mappings_path};
use super::binder_tests::{CONTROLLER, LATER_BOOT, bind_eni, exchanged, new_binder, observed};
use super::fixture::{BDF, BOOT, ENI_BDF, FakeKernel, FakeMetadata, Fixture, record_at};
use super::held_directory::PINNED;
use super::host::SysfsKernel;
use super::mappings::Unconfirmed;
use super::release_identity_tests::on_nvme_as_another;
use super::replay_control::ahead_of;

/// The entries of `directory` by name, each with its inode and, for a file, its bytes.
fn entries(directory: &Path) -> Vec<(String, u64, Option<Vec<u8>>)> {
    let listed = fs::read_dir(directory).unwrap().map(|entry| {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        (
            name,
            entry.metadata().unwrap().ino(),
            fs::read(entry.path()).ok(),
        )
    });
    let mut listed: Vec<_> = listed.collect();
    listed.sort();
    listed
}

/// A bind of the fixture's ENI alone, with the path and the text of its record.
fn interface() -> (Fixture, Binder<FakeKernel>, PathBuf, String) {
    let fixture = Fixture::new(4096);
    let binder = new_binder(&fixture);
    bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind of the ENI alone");
    let record = mappings_path(&fixture.state_dir());
    let text = fs::read_to_string(&record).unwrap();
    (fixture, binder, record, text)
}

/// REMOVES-READ: another record takes the record's name behind the release's locked read. The release restores
/// its device and refuses at its `mappings` step. The other record stands at the name with its inode and its
/// bytes, and no entry stands at another name.
///
/// The other record arrives behind the read's pin in the first row, which a removal by the name takes with it.
/// In the second it arrives behind the removal's look at the name, ahead of its move, which a removal that looks
/// and then unlinks the name takes with it.
#[test]
fn a_record_put_in_place_behind_the_locked_read_stays_and_the_release_refuses() {
    for behind in ["the read's pin", "the removal's look"] {
        let (fixture, binder, record, text) = interface();
        let other = fixture.root.join("other-record");
        let bytes = text.replace(BOOT, LATER_BOOT);
        record_at(&other, &bytes).unwrap();
        let inode = fs::metadata(&other).unwrap().ino();
        let (from, to) = (other.clone(), record.clone());
        let put = move || fs::rename(&from, &to).unwrap();
        let ahead = match behind {
            "the read's pin" => ahead_of("readRecord", || PINNED.set(Some(Box::new(put)))),
            _ => ahead_of("recordMove", put),
        };
        let released = binder.release(&[]);
        drop(ahead);
        let cause = match released {
            Err(BindError::Step {
                step: "mappings",
                error: Some(error),
                ..
            }) => Unconfirmed::of(&error),
            other => panic!("{behind}: a release over another record than it read: {other:?}"),
        };
        assert_eq!(cause, Some(Unconfirmed::Displaced), "{behind}");
        assert!(!other.exists(), "premise: the other record moved, {behind}");
        let mut left = entries(&fixture.state_dir());
        left.retain(|(_, _, bytes)| bytes.as_ref().is_some_and(|bytes| !bytes.is_empty()));
        assert_eq!(
            left,
            [("mappings".to_owned(), inode, Some(bytes.into_bytes()))],
            "{behind}"
        );
        assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
    }
}

/// REMOVES-READ: a removal that ended between its move and its unlink leaves the record at the displaced name. The
/// next bind of the directory refuses as over a record that stands, and the next release restores the record's
/// device and removes it, so neither takes the directory for one that holds no record.
///
/// Where an entry stands at each of the two names, neither moves: the release restores its device, refuses at its
/// removal and leaves both, since it can show of neither that nothing needs it.
#[test]
fn a_record_that_an_ended_removal_set_aside_is_the_record_of_the_next_bind_and_release() {
    let (fixture, binder, record, text) = interface();
    let aside = record.with_file_name("mappings.displaced");
    let stands = || [&record, &aside].map(|path| fs::read_to_string(path).ok());
    fs::rename(&record, &aside).unwrap();
    let bound = bind_eni(&binder, None, &FakeMetadata::new());
    assert!(
        matches!(bound, Err(BindError::AlreadyBound { .. })),
        "a bind beside a record set aside: {bound:?}"
    );
    assert_eq!(stands(), [Some(text.clone()), None], "behind the bind");
    fs::write(&aside, "another entry").unwrap();
    let refused = binder.release(&[]);
    assert!(
        matches!(
            &refused,
            Err(BindError::Step { step: "mappings", error: Some(error), .. })
                if error.kind() == io::ErrorKind::AlreadyExists
        ),
        "a release beside an entry at the displaced name: {refused:?}"
    );
    let both = [Some(text), Some("another entry".to_owned())];
    assert_eq!(stands(), both, "behind the refused release");
    fs::rename(&record, &aside).unwrap();
    let released = binder.release_found(&[]).0;
    assert!(
        matches!(released, Ok(Some(Released::Restored))),
        "a release beside a record set aside: {released:?}"
    );
    assert_eq!(stands(), [None, None], "behind the release");
    assert_eq!(observed(&fixture, ENI_BDF).0.as_deref(), Some("ena"));
}

/// Another PCI function takes the recorded address between the release's last comparison of the address with the
/// function it holds and the open of `driver_override`. The other function's override keeps its bytes, the write
/// reaches the function that the release held, and the release refuses with its record kept.
///
/// The controller is back on `nvme`, so the override is the release's one write. In the first row the other
/// function has an override of its own, which the closing read refuses. In the second it shows all that the
/// closing read asks for, and the comparison behind that read refuses it. The kernel is the shipped one: it opens
/// the file through the function's directory, where a kernel that judges a write by its path goes by the address.
#[test]
fn a_function_exchanged_behind_the_last_comparison_keeps_its_override_and_the_release_refuses() {
    for (stated, expected) in [("pci-stub", "restore"), ("(null)", "changed")] {
        let fixture = Fixture::new(4096);
        let (record, bytes, _) = on_nvme_as_another(&fixture, true);
        let binder = Binder {
            host: fixture.host.clone(),
            kernel: SysfsKernel,
            state_dir: fixture.state_dir(),
        };
        let (root, host) = (fixture.root.clone(), fixture.host.clone());
        let ahead = ahead_of("controlOpen", move || {
            exchanged(&root, &host, CONTROLLER, ("nvme", stated));
        });
        let released = binder.release(&[]);
        drop(ahead);
        let stands = |function: PathBuf| fs::read_to_string(function.join("driver_override")).ok();
        let overrides = (
            stands(fixture.host.pci(BDF)),
            stands(fixture.root.join("left")),
        );
        assert_eq!(
            overrides,
            (Some(format!("{stated}\n")), Some("\n".to_owned())),
            "{stated}: the override of (the function at the address, the one the release held)"
        );
        let refused = match &released {
            Err(BindError::Step {
                step, error: None, ..
            }) => *step,
            Err(BindError::Changed) => "changed",
            other => panic!("{stated}: a release whose function left its address: {other:?}"),
        };
        assert_eq!(refused, expected, "{stated}");
        assert_eq!(fs::read(&record).unwrap(), bytes, "{stated}");
    }
}
