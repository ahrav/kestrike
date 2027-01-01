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
//! One case binds volumes, and its binds walk the processes of the host. In every other one a controller's
//! record is written through the record's own writer (`recorded_on_vfio`), and an ENI's by a bind of the ENI
//! alone, so no walk runs.

use std::cell::Cell;
use std::fmt::Debug;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use super::binder::{BindError, Binder, DeviceState, Left, Released, Unshown, mappings_path};
use super::binder_tests::{
    ALLOWLISTED, ENI_REPLAY, LATER_BOOT, aged, bind_eni, bind_volume, held_state, kernel_logs,
    new_binder, observed, rewritten, standing,
};
use super::expected_identity_tests::recorded_on_vfio;
use super::fixture::{
    BDF, BOOT, ENI_BDF, FakeKernel, FakeMetadata, Fixture, VOLUME, group_of, make_fifo, owner_dir,
    record_at,
};
use super::host::{INSTANCE_MARK, Kernel};
use super::identity::{ControllerIdentity, IdentityError, JUDGED};
use super::lock::OwnerLock;
use super::mappings::{Mappings, MappingsError, Marks};
use super::record_identity::RecordIdentity;
use super::replay_control::ahead_of;

const OTHER_VOLUME: &str = "vol-0fedcba9876543210";
const OTHER_SERIAL: &str = "vol0fedcba9876543210";
/// A PCI address at which the fixture shows no device until a case places one.
const OTHER_BDF: &str = "0000:00:1d.0";

const CONTROLLER: &str = "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0";
const INTERFACE: &str = "eni.id=eni-0123456789abcdef0";
pub(super) const BOTH: &str =
    "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0,eni.id=eni-0123456789abcdef0";

/// Leaves the record of `identity`'s devices, each on `vfio-pci`, and returns its path. The record states each
/// device's mark where `marked` is set, as one of format 5 does, and is one of format 4 where it is not.
pub(super) fn recorded(fixture: &Fixture, identity: &str, marked: bool) -> PathBuf {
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
    release_beside(binder, &[], identity)
}

fn release_beside(
    binder: &Binder<FakeKernel>,
    others: &[PathBuf],
    identity: &str,
) -> Result<Released, BindError> {
    let identity = RecordIdentity::parse(identity).expect("premise: an identity");
    binder
        .release_identified(&held_state(binder), others, &identity)
        .0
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

const BOTH_OF_ANOTHER_VOLUME: &str =
    "nvme.volume=vol-0fedcba9876543210,nvme.bdf=0000:00:1f.0,eni.id=eni-0123456789abcdef0";
const BOTH_AT_ANOTHER_ADDRESS: &str =
    "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1d.0,eni.id=eni-0123456789abcdef0";
const BOTH_OF_ANOTHER_ENI: &str =
    "nvme.volume=vol-0123456789abcdef0,nvme.bdf=0000:00:1f.0,eni.id=eni-0fedcba9876543210";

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
        (BOTH, replaced, BOTH, BOTH_OF_ANOTHER_VOLUME),
        (BOTH, moved, BOTH, BOTH_AT_ANOTHER_ADDRESS),
        (BOTH, renamed, BOTH, BOTH_OF_ANOTHER_ENI),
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

/// Binds leave the two records of this case. A release is licensed for the record of the first, that binding ends,
/// and the next bind in the directory records another volume. The release refuses the record of that bind: its
/// bytes stay, and its controller stays on `vfio-pci`.
#[test]
fn a_release_licensed_for_one_bind_refuses_the_record_that_the_next_bind_left() {
    let fixture = Fixture::new(4096);
    fixture.controller("nvme7", OTHER_BDF, OTHER_SERIAL, 4096);
    let binder = new_binder(&fixture);
    let record = mappings_path(&binder.state_dir);
    bind_volume(&binder, VOLUME, ALLOWLISTED).unwrap();
    binder.release(&[]).unwrap();
    bind_volume(&binder, OTHER_VOLUME, ALLOWLISTED).unwrap();
    aged(&record);
    let before = left(&fixture, &binder, &record);
    let stands = "nvme.volume=vol-0fedcba9876543210,nvme.bdf=0000:00:1d.0";
    let refused = ended(release(&binder, CONTROLLER));
    assert_eq!(refused, Err(other(CONTROLLER, stands)));
    assert_eq!(left(&fixture, &binder, &record), before);
    let driver = observed(&fixture, OTHER_BDF).0;
    assert_eq!(driver.as_deref(), Some("vfio-pci"), "the bound controller");
    let own = ended(release(&binder, stands));
    assert_eq!(own, Ok(Released::Restored), "control: its own identity");
}

/// The record that the identity names stands when the release starts, and another file takes its name ahead of the
/// read under the owner lock. The release compares the record that it acts on: it refuses the other one, leaves
/// its bytes and writes nothing. A release that compared an earlier read, or read a file that it opened earlier,
/// would act on the other record. At the read a second acquisition of the owner lock finds it held, so a read
/// ahead of the lock fails the case.
#[test]
fn a_record_swapped_ahead_of_the_locked_read_is_the_one_that_is_compared() {
    let fixture = Fixture::new(4096);
    let record = recorded(&fixture, INTERFACE, true);
    let own = fs::read_to_string(&record).unwrap();
    let swapped = own.replace("eni-0123456789abcdef0", "eni-0fedcba9876543210");
    assert_ne!(own, swapped, "premise: another record");
    let binder = new_binder(&fixture);
    let (at, beside) = (record.clone(), fixture.root.join("beside"));
    record_at(&beside, &swapped).unwrap();
    let state = binder.state_dir.clone();
    let lock = Rc::new(Cell::new(None));
    let second = lock.clone();
    let swap = ahead_of("readRecord", move || {
        second.set(OwnerLock::acquire(&state).err().map(|error| error.kind()));
        fs::rename(&beside, &at).unwrap();
    });
    let refused = ended(release(&binder, INTERFACE));
    drop(swap);
    let held = Some(io::ErrorKind::WouldBlock);
    assert_eq!(lock.get(), held, "the read stands under the owner lock");
    assert_eq!(
        refused,
        Err(other(INTERFACE, "eni.id=eni-0fedcba9876543210"))
    );
    assert_eq!(fs::read_to_string(&record).unwrap(), swapped);
    assert_eq!(kernel_logs(&binder), [0; 4], "nothing is written");
    record_at(&record, &own).unwrap();
    let same = ended(release(&binder, INTERFACE));
    assert_eq!(same, Ok(Released::Restored), "control: the record named");
}

/// A record of another instance, one of another manifest and one that names another original driver each refuse for
/// that, whatever identity the release names: the comparison of the identity stands behind these checks.
#[test]
fn a_record_that_an_earlier_check_refuses_is_refused_ahead_of_the_comparison_of_its_identity() {
    let instance: Swap = |record| record.instance = "i-0fedcba9876543210".into();
    let manifest: Swap = |record| record.wc.kernel = "6.1.0-another".into();
    let driver: Swap = |record| record.nvme.as_mut().unwrap().original_driver = "uio".into();
    for (change, answer) in [
        (instance, "Mappings(Instance)"),
        (manifest, "Wc(Kernel)"),
        (driver, "Mappings(Format(\"original_driver\"))"),
    ] {
        let fixture = Fixture::new(4096);
        let record = recorded(&fixture, CONTROLLER, true);
        let binder = new_binder(&fixture);
        rewritten(&binder, change);
        aged(&record);
        let before = left(&fixture, &binder, &record);
        for identity in [INTERFACE, CONTROLLER] {
            let refused = ended(release(&binder, identity));
            let refused = refused.expect_err(answer);
            assert!(refused.starts_with(answer), "{identity}: {refused}");
            let after = left(&fixture, &binder, &record);
            assert_eq!(after, before, "{answer}: {identity}");
        }
    }
}

/// A second directory holds another owner's record of the same address. The release hands that directory on: the
/// recorded identity meets `OtherOwner`, and another identity is refused ahead of that look. With no directory
/// named the same call restores the device, so a release that dropped the directories would do so here.
#[test]
fn a_release_with_an_identity_consults_the_other_owners_it_was_given() {
    let fixture = Fixture::new(4096);
    let record = recorded(&fixture, INTERFACE, true);
    let bytes = fs::read(&record).unwrap();
    let owner = fixture.root.join("owner-b");
    owner_dir(&owner).expect("premise: another owner's directory");
    record_at(mappings_path(&owner), &bytes).expect("premise: its record of the same address");
    aged(&record);
    let binder = new_binder(&fixture);
    let others = [owner.clone()];
    let before = left(&fixture, &binder, &record);
    let refused = ended(release_beside(&binder, &others, CONTROLLER));
    assert_eq!(
        refused,
        Err(other(CONTROLLER, INTERFACE)),
        "another identity"
    );
    let refused = ended(release_beside(&binder, &others, INTERFACE));
    let owned = format!("OtherOwner {{ bdf: {ENI_BDF:?}, state_dir: {owner:?} }}");
    assert_eq!(refused, Err(owned), "the recorded identity");
    assert_eq!(left(&fixture, &binder, &record), before);
    let alone = ended(release(&binder, INTERFACE));
    assert_eq!(alone, Ok(Released::Restored), "control: no other directory");
}

/// More bytes than an attribute's bound, so a bounded read of a pipe that holds them takes some and waits for none.
pub(super) const PIPE_BYTES: libc::c_int = 1 << 17;

/// Puts a pipe at `path` that holds [`PIPE_BYTES`] bytes. An open of it for reading returns at once while the
/// returned end lives, and [`unread`] tells whether anything read from it.
pub(super) fn full_pipe(path: &Path) -> File {
    make_fifo(path);
    let pipe = File::options().read(true).write(true).open(path).unwrap();
    // SAFETY: `F_SETPIPE_SZ` takes an integer and touches no memory of the caller.
    let size = unsafe { libc::fcntl(pipe.as_raw_fd(), libc::F_SETPIPE_SZ, PIPE_BYTES) };
    assert_eq!(size, PIPE_BYTES, "premise: the pipe's size");
    (&pipe).write_all(&vec![b'v'; 1 << 17]).unwrap();
    pipe
}

pub(super) fn unread(pipe: &File) -> libc::c_int {
    let mut bytes = 0;
    // SAFETY: `FIONREAD` stores the pipe's unread byte count in `bytes`.
    let asked = unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &mut bytes) };
    assert_eq!(asked, 0, "{}", io::Error::last_os_error());
    bytes
}

/// The serial file of the controller that the fixture shows at [`BDF`].
fn serial_file(fixture: &Fixture) -> PathBuf {
    fixture.host.sys.join("class/nvme/nvme1/serial")
}

/// Lays the controller's record and puts the controller back on `nvme` under it, where the controller shows
/// the serial of another volume. Returns the record's path and bytes and the serial that it states.
pub(super) fn on_nvme_as_another(fixture: &Fixture, marked: bool) -> (PathBuf, Vec<u8>, String) {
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
/// volume, and then names the serial that it read. A release that names the volume alone restores under the other
/// serial. With the recorded serial at the address the release with the identity restores as well.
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
        let alone = new_binder(&fixture);
        let named = (alone.release_expecting(&held_state(&alone), &[], VOLUME, false)).0;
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
        let read = Unshown::Recorded(OTHER_SERIAL.to_owned());
        let refused = unshown(release(&binder, CONTROLLER));
        assert_eq!(
            refused,
            (BDF.to_owned(), read),
            "the record's serial: {row}"
        );
        assert_eq!(left(&fixture, &binder, &record), before, "{row}");
        fs::write(&record, &bytes).unwrap();
        let moved = fixture.host.pci(BDF).join("driver_override");
        fs::write(moved, "vfio-pci\n").unwrap();
        let restored = ended(release(&new_binder(&fixture), CONTROLLER));
        assert_eq!(restored, Ok(Released::Restored), "control: {row}");
        let stands = (Some("nvme".to_owned()), None);
        assert_eq!(observed(&fixture, BDF), stands, "control: {row}");
        assert!(!record.exists(), "control: {row}: the record is gone");
    }
}

/// The class entry of the recorded volume's controller changes behind the look that found it by its serial. A
/// serial counts only where it is read below the entry that belongs to the function which the release holds, and
/// only if it is the recorded one then:
///
/// - The entry leads to a controller of another function, which shows the recorded serial too. It does not count.
/// - The controller on the held function shows another serial by then. The release names that serial.
/// - The entry's directory is another one by the time that its serial is read, with the recorded serial and the
///   held function below it. The two reads stand below the directory that the release opened, so they see the
///   other serial there.
/// - A pipe stands in the place of the serial's file. It supplies no serial, and nothing reads from it: the second
///   read takes a regular file alone, as the look does. A plain open reads the pipe.
#[test]
fn a_serial_that_changes_behind_the_look_is_read_on_the_function_that_the_release_holds() {
    let changes = [
        "another function",
        "another serial",
        "another directory",
        "a pipe",
    ];
    for change in changes {
        let fixture = Fixture::new(4096);
        let (record, _, serial) = on_nvme_as_another(&fixture, false);
        let file = serial_file(&fixture);
        fs::write(&file, &serial).unwrap();
        fixture.controller("nvme7", OTHER_BDF, OTHER_SERIAL, 4096);
        let binder = new_binder(&fixture);
        let before = left(&fixture, &binder, &record);
        let (entry, aside) = (
            file.parent().unwrap().to_owned(),
            fixture.root.join("aside"),
        );
        let (held, other) = (fixture.host.pci(BDF), fixture.host.pci(OTHER_BDF));
        let shown = format!("{OTHER_SERIAL:<20}\n");
        let pipe = Rc::new(Cell::new(None));
        let laid = pipe.clone();
        let taken = ahead_of("serialRead", move || match change {
            "another function" => {
                fs::remove_file(entry.join("device")).unwrap();
                symlink(other, entry.join("device")).unwrap();
            }
            "another serial" => fs::write(entry.join("serial"), shown).unwrap(),
            "a pipe" => {
                let serial = entry.join("serial");
                fs::remove_file(&serial).unwrap();
                laid.set(Some(full_pipe(&serial)));
            }
            _ => {
                let named = entry.clone();
                JUDGED.set(Some(Box::new(move |judged| {
                    if judged != named || aside.exists() {
                        return;
                    }
                    fs::write(named.join("serial"), &shown).unwrap();
                    fs::rename(&named, &aside).unwrap();
                    fs::create_dir(&named).unwrap();
                    fs::write(named.join("serial"), &serial).unwrap();
                    symlink(&held, named.join("device")).unwrap();
                })));
            }
        });
        let refused = unshown(release(&binder, CONTROLLER));
        drop(taken);
        JUDGED.set(None);
        let laid = fixture.root.join("aside").exists();
        assert_eq!(laid, change == "another directory", "premise: {change}");
        let read = match change {
            "another function" | "a pipe" => None,
            _ => Some(OTHER_SERIAL.to_owned()),
        };
        assert_eq!(refused, (BDF.to_owned(), Unshown::Serial(read)), "{change}");
        let pipe = pipe.take();
        assert_eq!(pipe.is_some(), change == "a pipe", "premise: {change}");
        assert!(
            pipe.is_none_or(|pipe| unread(&pipe) == PIPE_BYTES),
            "{change}"
        );
        assert_eq!(left(&fixture, &binder, &record), before, "{change}");
    }
}

/// The look over every controller takes a regular file alone for a serial, so it opens nothing that could hold the
/// release under its locks. A pipe stands at the serial's name from the start. The look ends there and reads
/// nothing from it. A plain open reads the pipe.
#[test]
fn a_pipe_at_a_serial_s_name_ends_the_look_and_is_not_read() {
    let fixture = Fixture::new(4096);
    let (record, _, serial) = on_nvme_as_another(&fixture, false);
    let file = serial_file(&fixture);
    fs::remove_file(&file).unwrap();
    let pipe = full_pipe(&file);
    let binder = new_binder(&fixture);
    let before = left(&fixture, &binder, &record);
    let refused = unshown(release(&binder, CONTROLLER));
    let end = Unshown::Look(IdentityError::Attribute("serial"));
    assert_eq!(refused, (BDF.to_owned(), end));
    assert_eq!(unread(&pipe), PIPE_BYTES, "the look read the pipe");
    assert_eq!(left(&fixture, &binder, &record), before);
    fs::remove_file(&file).unwrap();
    fs::write(&file, serial).unwrap();
    let same = ended(release(&binder, CONTROLLER));
    assert_eq!(same, Ok(Released::Restored), "control: the serial's file");
}

/// The controller at the recorded address shows the recorded serial, and a second controller shows the same one
/// or none that can be read. One of them alone has to answer for the volume, so the release refuses with the
/// end of that look and writes nothing. A release that took the match at the recorded address would restore.
#[test]
fn a_second_controller_with_the_same_or_no_readable_serial_refuses_the_release() {
    for (second, end) in [
        (Some("vol0123456789abcdef0"), IdentityError::Duplicate),
        (None, IdentityError::Attribute("serial")),
    ] {
        let fixture = Fixture::new(4096);
        let (record, _, serial) = on_nvme_as_another(&fixture, false);
        fs::write(serial_file(&fixture), &serial).unwrap();
        fixture.controller("nvme7", OTHER_BDF, second.unwrap_or(OTHER_SERIAL), 4096);
        let file = fixture.host.sys.join("class/nvme/nvme7/serial");
        if second.is_none() {
            fs::remove_file(&file).unwrap();
        }
        let binder = new_binder(&fixture);
        let before = left(&fixture, &binder, &record);
        let refused = unshown(release(&binder, CONTROLLER));
        let row = format!("{end:?}");
        assert_eq!(refused, (BDF.to_owned(), Unshown::Look(end)), "{row}");
        assert_eq!(left(&fixture, &binder, &record), before, "{row}");
        fs::write(&file, format!("{OTHER_SERIAL:<20}\n")).unwrap();
        let alone = ended(release(&binder, CONTROLLER));
        assert_eq!(alone, Ok(Released::Restored), "control: {row}");
    }
}

/// The record states the mark of the function at its address and the serial of another volume than its own. No
/// serial can be read of a controller on `vfio-pci` or on no driver, and its mark is the recorded one, so the
/// record alone tells that it names two volumes. The release with the identity refuses it and writes nothing,
/// and restores the controller where the record states the serial of its volume.
#[test]
fn a_record_whose_serial_is_not_its_volume_s_is_refused_on_every_driver() {
    for driver in [Some("vfio-pci"), None] {
        let fixture = Fixture::new(4096);
        let record = recorded(&fixture, CONTROLLER, true);
        let bytes = fs::read(&record).unwrap();
        if driver.is_none() {
            let unbind = fixture.host.unbind_file("vfio-pci");
            let unbound = FakeKernel::new(&fixture.host).write(&unbind, BDF);
            unbound.expect("premise: the unbind");
        }
        let binder = new_binder(&fixture);
        rewritten(&binder, |record| {
            record.nvme.as_mut().unwrap().serial = OTHER_SERIAL.into();
        });
        aged(&record);
        let before = left(&fixture, &binder, &record);
        let refused = unshown(release(&binder, CONTROLLER));
        let read = Unshown::Recorded(OTHER_SERIAL.to_owned());
        assert_eq!(refused, (BDF.to_owned(), read), "{driver:?}");
        assert_eq!(left(&fixture, &binder, &record), before, "{driver:?}");
        record_at(&record, &bytes).unwrap();
        let own = ended(release(&binder, CONTROLLER));
        assert_eq!(own, Ok(Released::Restored), "control: {driver:?}");
    }
}

/// A record that gives the controller and the ENI one PCI address is refused as it is read, by a release with
/// the identity and by one that names none. The release tells the two devices apart by their addresses: without
/// that refusal it judges the ENI by the controller's mark, passes it over and removes the record that holds its
/// network state.
#[test]
fn a_record_with_one_address_for_both_devices_is_refused_and_kept() {
    let fixture = Fixture::new(4096);
    let record = recorded(&fixture, BOTH, true);
    let text = fs::read_to_string(&record).unwrap();
    let both = format!("\nnvme.bdf={BDF}\n");
    assert!(text.contains(&both), "premise: {text}");
    let one = text.replace(&both, &format!("\nnvme.bdf={ENI_BDF}\n"));
    record_at(&record, &one).unwrap();
    aged(&record);
    let binder = new_binder(&fixture);
    let before = left(&fixture, &binder, &record);
    let named = BOTH.replace(BDF, ENI_BDF);
    let refusals = [release(&binder, &named), binder.release_kept(&[]).0];
    for refused in refusals {
        assert!(
            matches!(
                refused,
                Err(BindError::Mappings(MappingsError::Format("eni.bdf")))
            ),
            "{refused:?}"
        );
    }
    assert_eq!(left(&fixture, &binder, &record), before);
}

/// The option compares the volume letter for letter with the record's own. A bind records the `vol-` form, and a
/// record can hold the bare form as well: each is named by the form that it holds, and the other form names another
/// record. A release that takes the two forms for one restores under both.
#[test]
fn a_record_is_named_by_the_form_of_the_volume_that_it_holds() {
    let bare = "nvme.volume=vol0123456789abcdef0,nvme.bdf=0000:00:1f.0";
    for (volume, holds, another) in [
        ("vol-0123456789abcdef0", CONTROLLER, bare),
        ("vol0123456789abcdef0", bare, CONTROLLER),
    ] {
        let fixture = Fixture::new(4096);
        let record = recorded(&fixture, CONTROLLER, true);
        let binder = new_binder(&fixture);
        rewritten(&binder, |record| {
            record.nvme.as_mut().unwrap().volume = volume.into();
        });
        aged(&record);
        let before = left(&fixture, &binder, &record);
        let refused = ended(release(&binder, another));
        assert_eq!(refused, Err(other(another, holds)));
        assert_eq!(left(&fixture, &binder, &record), before, "{holds}");
        let own = ended(release(&binder, holds));
        assert_eq!(own, Ok(Released::Restored), "{holds}");
    }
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
            (
                hides.to_owned(),
                Unshown::Nothing(Some("vfio-pci".to_owned()))
            ),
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
/// restores it. Over the record of format 5 the device's class entry is gone while it is off its kernel driver,
/// as on a host, so a release that asked for a serial or a MAC there would refuse. The restore puts the device
/// on its kernel driver with no override, and runs the ENI's replay. While a process holds the device's VFIO
/// group that refusal answers, since the refusal of a device stands behind the others of the release.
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
            let binder = new_binder(&fixture);
            let class = fixture.host.sys.join(match bdf {
                BDF => "class/nvme/nvme1",
                _ => "class/net/ens6",
            });
            let aside = fixture.root.join("unregistered");
            fs::rename(&class, &aside).unwrap();
            if bdf == ENI_BDF {
                let registers = Box::new(move || fs::rename(&aside, &class).unwrap());
                (binder.kernel.after_write).replace(Some(("ena/bind", registers)));
            }
            let marked = ended(release(&binder, identity));
            assert_eq!(marked, Ok(Released::Restored), "a marked record: {row}");
            assert!(!record.exists(), "a marked record: {row}");
            let (kernel, replay) = match bdf {
                BDF => ("nvme", &[][..]),
                _ => ("ena", &ENI_REPLAY[..]),
            };
            let stands = (Some(kernel.to_owned()), None);
            assert_eq!(observed(&fixture, bdf), stands, "a marked record: {row}");
            assert_eq!(*binder.kernel.runs.borrow(), replay, "the replay: {row}");
        }
    }
}

/// A release of a record of both devices puts each back on its kernel driver and replays the ENI's network state.
/// Where the function at the controller's address shows another mark, the release leaves that one as it stood and
/// restores the ENI beside it.
#[test]
fn a_release_with_an_identity_restores_both_devices_or_the_one_beside_an_address_it_passes_over() {
    for passed in [false, true] {
        let fixture = Fixture::new(4096);
        let record = recorded(&fixture, BOTH, true);
        if passed {
            fs::write(fixture.host.pci(BDF).join(INSTANCE_MARK), "1\n").unwrap();
        }
        let stood = observed(&fixture, BDF);
        assert_eq!(stood.0.as_deref(), Some("vfio-pci"), "premise");
        let binder = new_binder(&fixture);
        let (outcome, controller) = match passed {
            true => {
                let (bdf, eni, taken) = (BDF.to_owned(), false, true);
                let left = vec![Left { bdf, eni, taken }];
                (Released::Skipped { left }, stood)
            }
            false => (Released::Restored, (Some("nvme".to_owned()), None)),
        };
        let released = ended(release(&binder, BOTH));
        assert_eq!(released, Ok(outcome), "passed over {passed}");
        let devices = [BDF, ENI_BDF].map(|bdf| observed(&fixture, bdf));
        let stand = [controller, (Some("ena".to_owned()), None)];
        assert_eq!(devices, stand, "passed over {passed}");
        assert_eq!(*binder.kernel.runs.borrow(), ENI_REPLAY, "the replay");
        assert!(!record.exists(), "passed over {passed}: the record is gone");
    }
}

/// The function at the recorded address left the host. The release with the identity passes the address over
/// under a record of either format, as every release does: it writes nothing and removes the record.
#[test]
fn a_release_with_an_identity_passes_over_a_function_that_left_the_host() {
    for marked in [false, true] {
        let fixture = Fixture::new(4096);
        let record = recorded(&fixture, INTERFACE, marked);
        fs::rename(fixture.host.pci(ENI_BDF), fixture.root.join("gone")).unwrap();
        let binder = new_binder(&fixture);
        let skipped = Released::Skipped {
            left: vec![Left {
                bdf: ENI_BDF.to_owned(),
                eni: true,
                taken: false,
            }],
        };
        let passed = ended(release(&binder, INTERFACE));
        assert_eq!(passed, Ok(skipped), "marked {marked}");
        assert_eq!(kernel_logs(&binder)[0], 0, "marked {marked}: a write");
        assert!(!record.exists(), "marked {marked}: the record is gone");
    }
}

/// The ENI at the recorded address stands on `ena` under another MAC than the record's. The release with the
/// identity refuses with `Network` ahead of its first driver write, and restores the ENI under the recorded MAC.
#[test]
fn a_release_with_an_identity_refuses_an_eni_on_ena_under_another_mac() {
    let fixture = Fixture::new(4096);
    let record = recorded(&fixture, INTERFACE, false);
    let bytes = fs::read(&record).unwrap();
    let returned = new_binder(&fixture).release(&[]);
    returned.expect("premise: the ENI back on ena");
    record_at(&record, &bytes).unwrap();
    aged(&record);
    let address = fixture.host.sys.join("class/net/ens6/address");
    let own = fs::read_to_string(&address).unwrap();
    fs::write(&address, "02:00:00:00:00:fe\n").unwrap();
    let binder = new_binder(&fixture);
    let before = left(&fixture, &binder, &record);
    let refused = ended(release(&binder, INTERFACE)).expect_err("another MAC");
    assert!(refused.starts_with("Network"), "{refused}");
    assert_eq!(left(&fixture, &binder, &record), before);
    fs::write(&address, own).unwrap();
    let own = ended(release(&binder, INTERFACE));
    assert_eq!(own, Ok(Released::Restored), "control: the recorded MAC");
}

/// The function at the recorded address shows another mark than the record of format 5 states, on `vfio-pci`
/// and on `nvme` with the serial of another volume. The release with the identity passes the address over as
/// every release does: that serial does not refuse it, it writes nothing to the function and removes the record.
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

/// The clear of a record of an earlier boot writes no driver and holds no device to the recorded identity: it
/// clears the record while the controller at the address shows the serial of another volume.
#[test]
fn the_clear_of_an_earlier_boot_s_record_holds_no_device_to_its_identity() {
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
