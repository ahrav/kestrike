//! A release that names the identity of the record it was licensed for.
//!
//! [`Binder::release_identified`] compares the volume and the address of the controller and the ID of the ENI
//! that its caller gives with the record's own, under the owner lock and ahead of every device lock, and
//! refuses a record that differs in any of them, one that holds a device more or a device less among them.
//! Ahead of its first driver write it holds each recorded device that it is to restore to the recorded
//! identity: a controller on `nvme` by its serial, and a device on `vfio-pci` or on no driver by the record's
//! mark. A record of format 4 states no mark, so the release refuses it there. An ENI on `ena` is held to its
//! MAC, as in every release, which `attachment_change_tests` holds.
//!
//! No case binds a volume, so no process walk runs: a controller's record is written through the record's own
//! writer (`recorded_on_vfio`), and an ENI's by a bind of the ENI alone.

use std::fmt::Debug;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::binder::{BindError, Binder, DeviceState, Left, Released, Unshown, mappings_path};
use super::binder_tests::{aged, bind_eni, kernel_logs, new_binder, observed, rewritten, standing};
use super::expected_identity_tests::recorded_on_vfio;
use super::fixture::{
    BDF, BOOT, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, group_of, record_at,
};
use super::host::{INSTANCE_MARK, Kernel};
use super::identity::{ControllerIdentity, IdentityError};
use super::mappings::{Mappings, Marks};
use super::record_identity::RecordIdentity;
use super::replay_control::ahead_of;

const OTHER_VOLUME: &str = "vol-0fedcba9876543210";
const OTHER_SERIAL: &str = "vol0fedcba9876543210";
/// A PCI address at which the fixture shows no device until a case places one.
const OTHER_BDF: &str = "0000:00:1d.0";
const LATER_BOOT: &str = "6f2a9a1c-0000-4000-8000-000000000002";

const CONTROLLER: &str = "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0";
const INTERFACE: &str = "eni.id=eni-0123456789abcdef0";
const BOTH: &str =
    "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0,eni.id=eni-0123456789abcdef0";

/// Leaves the record of `identity`'s devices, each on `vfio-pci`, and returns its path. The record states each
/// device's mark where `marked` is set, as one of format 5 does, and is one of format 4 where it is not.
fn recorded(fixture: &Fixture, identity: &str, marked: bool) -> PathBuf {
    let path = mappings_path(&fixture.state_dir());
    let binder = new_binder(fixture);
    let mut nvme = None;
    if identity != INTERFACE {
        recorded_on_vfio(fixture, ControllerIdentity::EBS)
            .expect("premise: the controller's record");
        nvme = Mappings::read(&path).unwrap().nvme;
    }
    if identity != CONTROLLER {
        let _ = fs::remove_file(&path);
        bind_eni(&binder, None, &FakeMetadata::new()).expect("premise: the bind of the ENI alone");
    }
    rewritten(&binder, |record| {
        let mark = |on: bool, bdf| (marked && on).then(|| fixture.host.instance_mark(bdf).unwrap());
        record.marks = Marks {
            nvme: mark(nvme.is_some(), BDF),
            eni: mark(record.eni.is_some(), ENI_BDF),
        };
        record.nvme = nvme;
    });
    let format = if marked { "format=5\n" } else { "format=4\n" };
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with(format), "premise: {format:?}: {text}");
    path
}

fn release(binder: &Binder<FakeKernel>, identity: &str) -> Result<Released, BindError> {
    let identity = RecordIdentity::parse(identity).expect("premise: an identity");
    binder.release_identified(&[], &identity).0
}

/// How a release ended: its outcome, or the first line of its refusal.
fn ended(result: Result<Released, BindError>) -> Result<Released, String> {
    result.map_err(|refused| refused.to_string())
}

/// The address of the device that a release refused as unidentified, and what it read there.
fn unshown(result: Result<Released, BindError>) -> (String, Unshown) {
    match result {
        Err(BindError::Unidentified { state, shown }) => (state.bdf, shown),
        other => panic!("no device is refused as unidentified: {other:?}"),
    }
}

/// What a refusal ahead of every write leaves as it stood: the record's entry, time and bytes, the count of
/// the fake kernel's writes, and the driver and override of each device.
fn left(
    fixture: &Fixture,
    binder: &Binder<FakeKernel>,
    record: &Path,
) -> impl PartialEq + Debug + use<> {
    let [writes, ..] = kernel_logs(binder);
    let devices = [BDF, OTHER_BDF, ENI_BDF].map(|bdf| observed(fixture, bdf));
    (standing(record), writes, devices)
}

fn other(expected: &str, recorded: &str) -> String {
    format!("OtherIdentity {{ expected: \"{expected}\", recorded: \"{recorded}\" }}")
}

fn group_node(fixture: &Fixture, bdf: &str) -> PathBuf {
    let group = format!("noiommu-{}", group_of(bdf));
    fixture.host.dev.join("vfio").join(group)
}

/// The host as a later boot shows it, so that the standing record is one of an earlier boot.
fn restarted(fixture: &Fixture) {
    fixture.file("proc/sys/kernel/random/boot_id", &format!("{LATER_BOOT}\n"));
}

type Swap = fn(&mut Mappings);

/// Each row lays a record, swaps it for another behind the read that licensed the release, and calls the
/// release while another holder has the lock of each device: the refusal is the comparison's and not the
/// lock's. It names both identities and leaves the record, the drivers and the overrides as they stood, in
/// the boot of the record and in a later one. The record of the identity itself meets the held lock.
#[test]
fn a_release_with_an_identity_refuses_another_record_ahead_of_every_device_lock() {
    let same: Swap = |_| {};
    let replaced: Swap = |record| {
        let nvme = record.nvme.as_mut().unwrap();
        (nvme.volume, nvme.serial) = (OTHER_VOLUME.into(), OTHER_SERIAL.into());
    };
    let moved: Swap = |record| record.nvme.as_mut().unwrap().bdf = OTHER_BDF.into();
    let renamed: Swap = |record| {
        record.eni.as_mut().unwrap().eni.id = "eni-0fedcba9876543210".into();
    };
    let volume = "nvme.volume=vol-0fedcba9876543210,nvme.bdf=0000:00:1f.0";
    let address = "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1d.0";
    let rows = [
        (CONTROLLER, replaced, CONTROLLER, volume),
        (CONTROLLER, moved, CONTROLLER, address),
        (
            INTERFACE,
            renamed,
            INTERFACE,
            "eni.id=eni-0fedcba9876543210",
        ),
        (BOTH, same, INTERFACE, BOTH),
        (BOTH, same, CONTROLLER, BOTH),
        (CONTROLLER, same, BOTH, CONTROLLER),
        (INTERFACE, same, BOTH, INTERFACE),
        (INTERFACE, same, CONTROLLER, INTERFACE),
    ];
    for later in [false, true] {
        for (laid, swap, identity, stands) in rows {
            let row = format!("later boot {later}: {identity} over {stands}");
            let fixture = Fixture::new(4096);
            let record = recorded(&fixture, laid, true);
            let binder = new_binder(&fixture);
            let _held = [BDF, OTHER_BDF, ENI_BDF].map(|bdf| fixture.lock_device(bdf));
            rewritten(&binder, swap);
            aged(&record);
            if later {
                restarted(&fixture);
            }
            let before = left(&fixture, &binder, &record);
            let refused = ended(release(&binder, identity));
            assert_eq!(refused, Err(other(identity, stands)), "{row}");
            assert_eq!(left(&fixture, &binder, &record), before, "{row}");
            assert_eq!(kernel_logs(&binder), [0; 4], "{row}: a command ran");
        }
        for identity in [CONTROLLER, INTERFACE, BOTH] {
            let fixture = Fixture::new(4096);
            recorded(&fixture, identity, true);
            let _held = [BDF, ENI_BDF].map(|bdf| fixture.lock_device(bdf));
            if later {
                restarted(&fixture);
            }
            let met = release(&new_binder(&fixture), identity);
            assert!(
                matches!(met, Err(BindError::Lock(_))),
                "control, later boot {later}: {identity}: {met:?}"
            );
        }
    }
}

/// The first try passes the comparison and is refused for a held VFIO group. The record of another volume at
/// another address takes the state directory ahead of the retry, which is the same call: the retry refuses it
/// and leaves that volume's controller on `nvme`.
#[test]
fn a_record_swapped_between_a_refused_release_and_its_retry_is_refused() {
    let fixture = Fixture::new(4096);
    let record = recorded(&fixture, CONTROLLER, true);
    fixture.controller("nvme7", OTHER_BDF, OTHER_SERIAL, 4096);
    let binder = new_binder(&fixture);
    let node = group_node(&fixture, BDF);
    fixture.hold(&node);
    let first = ended(release(&binder, CONTROLLER));
    assert_eq!(first, Err("VfioInUse".to_owned()), "the first try");
    fixture.unhold(&node);
    rewritten(&binder, |record| {
        let nvme = record.nvme.as_mut().unwrap();
        (nvme.volume, nvme.serial) = (OTHER_VOLUME.into(), OTHER_SERIAL.into());
        nvme.bdf = OTHER_BDF.into();
        record.marks.nvme = fixture.host.instance_mark(OTHER_BDF);
    });
    aged(&record);
    let before = left(&fixture, &binder, &record);
    let stands = "nvme.volume=vol-0fedcba9876543210,nvme.bdf=0000:00:1d.0";
    let retried = ended(release(&binder, CONTROLLER));
    assert_eq!(retried, Err(other(CONTROLLER, stands)));
    assert_eq!(left(&fixture, &binder, &record), before);
    let driver = observed(&fixture, OTHER_BDF).0;
    assert_eq!(driver.as_deref(), Some("nvme"), "the other controller");
    let own = ended(release(&binder, stands));
    assert_eq!(own, Ok(Released::Restored), "control: its own identity");
}

/// The serial file of the controller that the fixture shows at [`BDF`].
fn serial_file(fixture: &Fixture) -> PathBuf {
    let class = fs::read_dir(fixture.host.sys.join("class/nvme")).unwrap();
    let entries = class.map(|entry| entry.unwrap().path());
    let at = |entry: &PathBuf| {
        fs::read_link(entry.join("device")).is_ok_and(|device| device.ends_with(BDF))
    };
    let [controller] = <[PathBuf; 1]>::try_from(entries.filter(at).collect::<Vec<_>>()).unwrap();
    controller.join("serial")
}

/// Lays the controller's record and puts the controller back on `nvme` under it, where the controller shows
/// the serial of another volume. Returns the record's path and bytes and the serial that it states.
fn on_nvme_as_another(fixture: &Fixture, marked: bool) -> (PathBuf, Vec<u8>, String) {
    let record = recorded(fixture, CONTROLLER, marked);
    let bytes = fs::read(&record).unwrap();
    let restored = new_binder(fixture).release(&[]);
    restored.expect("premise: the controller back on nvme");
    record_at(&record, &bytes).expect("premise: the record stands again");
    let serial = serial_file(fixture);
    let shown = fs::read_to_string(&serial).unwrap();
    fs::write(&serial, format!("{OTHER_SERIAL:<20}\n")).unwrap();
    aged(&record);
    (record, bytes, shown)
}

/// The controller at the recorded address stands on `nvme` and shows the serial of another volume. A release
/// with the identity refuses ahead of its first driver write, over a record of either format, and tells where
/// the controller of the recorded volume stands. It refuses as well where the record's serial is not that of its
/// volume, and then names the serial that it read. A release that names the volume alone reads no serial and
/// restores. With the recorded serial at the address the release with the identity restores as well.
#[test]
fn a_release_with_an_identity_refuses_a_controller_on_nvme_that_does_not_show_the_recorded_serial()
{
    for (marked, elsewhere) in [(false, false), (true, false), (false, true)] {
        let row = format!("marked {marked}, the recorded serial elsewhere {elsewhere}");
        let fixture = Fixture::new(4096);
        let (record, bytes, shown) = on_nvme_as_another(&fixture, marked);
        if elsewhere {
            fixture.controller("nvme7", OTHER_BDF, shown.trim(), 4096);
        }
        let binder = new_binder(&fixture);
        let before = left(&fixture, &binder, &record);
        let stands = match elsewhere {
            true => Unshown::At(OTHER_BDF.to_owned()),
            false => Unshown::Look(IdentityError::NotFound),
        };
        let refused = unshown(release(&binder, CONTROLLER));
        assert_eq!(refused, (BDF.to_owned(), stands), "{row}");
        assert_eq!(left(&fixture, &binder, &record), before, "{row}");
        let named = new_binder(&fixture).release_expecting(&[], VOLUME, false).0;
        assert_eq!(
            ended(named),
            Ok(Released::Restored),
            "the volume alone: {row}"
        );

        record_at(&record, &bytes).unwrap();
        if elsewhere {
            fs::remove_dir_all(fixture.host.sys.join("class/nvme/nvme7")).unwrap();
        }
        fs::write(serial_file(&fixture), &shown).unwrap();
        rewritten(&binder, |record| {
            record.nvme.as_mut().unwrap().serial = OTHER_SERIAL.into();
        });
        let before = left(&fixture, &binder, &record);
        let read = Unshown::Serial(Some(shown.trim().to_owned()));
        let refused = unshown(release(&binder, CONTROLLER));
        assert_eq!(
            refused,
            (BDF.to_owned(), read),
            "the record's serial: {row}"
        );
        assert_eq!(left(&fixture, &binder, &record), before, "{row}");
        fs::write(&record, &bytes).unwrap();
        let restored = ended(release(&new_binder(&fixture), CONTROLLER));
        assert_eq!(restored, Ok(Released::Restored), "control: {row}");
        assert!(!record.exists(), "control: {row}: the record is gone");
    }
}

/// Another controller takes the class name of the recorded volume's controller behind the look that found it by
/// its serial. The entry then leads to a controller of another PCI function, which shows the recorded serial
/// too. A serial counts only where its controller belongs to the function that the release holds, so the release
/// refuses and writes nothing.
#[test]
fn a_serial_read_under_a_class_name_that_another_controller_took_does_not_count() {
    let fixture = Fixture::new(4096);
    let (record, _, serial) = on_nvme_as_another(&fixture, false);
    let file = serial_file(&fixture);
    fs::write(&file, &serial).unwrap();
    fixture.controller("nvme7", OTHER_BDF, OTHER_SERIAL, 4096);
    let device = file.with_file_name("device");
    let other = fixture.host.pci(OTHER_BDF);
    let binder = new_binder(&fixture);
    let before = left(&fixture, &binder, &record);
    let taken = ahead_of("serialRead", move || {
        fs::remove_file(&device).unwrap();
        symlink(other, &device).unwrap();
    });
    let refused = unshown(release(&binder, CONTROLLER));
    drop(taken);
    assert_eq!(refused, (BDF.to_owned(), Unshown::Serial(None)));
    assert_eq!(left(&fixture, &binder, &record), before);
}

/// A record of format 4 holds both devices. One shows its identity on its kernel driver, and the other stands on
/// `vfio-pci` and shows none. The release refuses the whole record for the second, whichever of the two it is: it
/// writes no driver file for either device, and the record keeps its bytes.
#[test]
fn one_device_that_shows_no_identity_refuses_the_whole_record_ahead_of_every_write() {
    for (shows, driver, hides) in [(BDF, "nvme", ENI_BDF), (ENI_BDF, "ena", BDF)] {
        let fixture = Fixture::new(4096);
        let record = recorded(&fixture, BOTH, false);
        let kernel = FakeKernel::new(&fixture.host);
        for (path, value) in [
            (fixture.host.unbind_file("vfio-pci"), shows),
            (fixture.host.pci(shows).join("driver_override"), driver),
            (fixture.host.bind_file(driver), shows),
        ] {
            kernel
                .write(&path, value)
                .expect("premise: the device's return");
        }
        let drivers = [shows, hides].map(|bdf| observed(&fixture, bdf).0);
        let stand = [driver, "vfio-pci"].map(|driver| Some(driver.to_owned()));
        assert_eq!(
            drivers, stand,
            "premise: {shows} alone is on its kernel driver"
        );
        aged(&record);
        let binder = new_binder(&fixture);
        let before = left(&fixture, &binder, &record);
        let refused = unshown(release(&binder, BOTH));
        assert_eq!(
            refused,
            (hides.to_owned(), Unshown::Nothing),
            "{shows} shows its own"
        );
        assert_eq!(
            left(&fixture, &binder, &record),
            before,
            "{shows} shows its own"
        );
    }
}

/// A recorded device on `vfio-pci` or on no driver shows no serial and no MAC. Over a record of format 4,
/// which states no mark, a release with the identity refuses there and writes nothing, and a release that names
/// no identity restores the device by the recorded facts. Over the same record with the device on its kernel
/// driver, and over a record of format 5, whose mark stands for the identity, the release with the identity
/// restores it. While a process holds the device's VFIO group that refusal answers, since the refusal of a
/// device stands behind the others of the release.
#[test]
fn a_release_with_an_identity_refuses_an_unmarked_device_that_shows_no_identity() {
    for (bdf, identity) in [(BDF, CONTROLLER), (ENI_BDF, INTERFACE)] {
        for driver in [Some("vfio-pci"), None] {
            let row = format!("{identity} on {driver:?}");
            let laid = |marked| {
                let fixture = Fixture::new(4096);
                let record = recorded(&fixture, identity, marked);
                if driver.is_none() {
                    let kernel = FakeKernel::new(&fixture.host);
                    let unbind = fixture.host.unbind_file("vfio-pci");
                    kernel.write(&unbind, bdf).expect("premise: the unbind");
                }
                let shown = observed(&fixture, bdf).0;
                assert_eq!(shown.as_deref(), driver, "premise: {row}");
                aged(&record);
                (fixture, record)
            };
            let (fixture, record) = laid(false);
            let bytes = fs::read(&record).unwrap();
            let binder = new_binder(&fixture);
            let before = left(&fixture, &binder, &record);
            if driver.is_some() {
                let node = group_node(&fixture, bdf);
                fixture.hold(&node);
                let held = ended(release(&binder, identity));
                assert_eq!(held, Err("VfioInUse".to_owned()), "a held group: {row}");
                fixture.unhold(&node);
            }
            let state = DeviceState {
                bdf: bdf.to_owned(),
                driver: driver.map(str::to_owned),
                driver_override: Some("vfio-pci".to_owned()),
            };
            let refusal = format!("Unidentified({state:?})");
            assert_eq!(ended(release(&binder, identity)), Err(refusal), "{row}");
            assert_eq!(left(&fixture, &binder, &record), before, "{row}");
            let unnamed = new_binder(&fixture).release_kept(&[]).0;
            assert_eq!(ended(unnamed), Ok(Released::Restored), "no identity: {row}");
            record_at(&record, &bytes).unwrap();
            let shown = ended(release(&new_binder(&fixture), identity));
            assert_eq!(shown, Ok(Released::Restored), "on its kernel driver: {row}");

            let (fixture, record) = laid(true);
            let marked = ended(release(&new_binder(&fixture), identity));
            assert_eq!(marked, Ok(Released::Restored), "a marked record: {row}");
            assert!(!record.exists(), "a marked record: {row}");
        }
    }
}

/// The function at the recorded address shows another mark than the record of format 5 states, on `vfio-pci`
/// and on `nvme` with the serial of another volume. The release with the identity passes the address over as
/// every release does: it asks that function for no serial, writes nothing to it and removes the record.
#[test]
fn a_release_with_an_identity_passes_over_a_function_of_another_mark() {
    for driver in ["vfio-pci", "nvme"] {
        let fixture = Fixture::new(4096);
        let record = match driver {
            "nvme" => on_nvme_as_another(&fixture, true).0,
            _ => recorded(&fixture, CONTROLLER, true),
        };
        fs::write(fixture.host.pci(BDF).join(INSTANCE_MARK), "1\n").unwrap();
        let stood = observed(&fixture, BDF);
        assert_eq!(stood.0.as_deref(), Some(driver), "premise");
        let binder = new_binder(&fixture);
        let skipped = Released::Skipped {
            left: vec![Left {
                bdf: BDF.to_owned(),
                eni: false,
                taken: true,
            }],
        };
        assert_eq!(ended(release(&binder, CONTROLLER)), Ok(skipped), "{driver}");
        assert_eq!(kernel_logs(&binder), [0; 4], "{driver}: nothing is written");
        assert_eq!(observed(&fixture, BDF), stood, "{driver}");
        assert!(!record.exists(), "{driver}: the record is gone");
    }
}

/// The clear of a record of an earlier boot writes no driver and asks no device for its identity: it clears
/// the record while the controller at the address shows the serial of another volume.
#[test]
fn the_clear_of_an_earlier_boot_s_record_asks_no_device_for_its_identity() {
    let fixture = Fixture::new(4096);
    let (record, ..) = on_nvme_as_another(&fixture, true);
    restarted(&fixture);
    let binder = new_binder(&fixture);
    let cleared = Released::Cleared {
        boot: BOOT.to_owned(),
    };
    assert_eq!(ended(release(&binder, CONTROLLER)), Ok(cleared));
    assert_eq!(kernel_logs(&binder), [0; 4], "nothing is written");
    assert!(!record.exists(), "the record is gone");
}
