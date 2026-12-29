use super::super::super::attach_tests::recorded_owner_attach;
use super::super::super::disk_tests::{Call, SCRIPT, Scripted, calls};
use super::super::super::withheld_tests::{MARK, record_mark, stamp_mark};
use super::*;
use crate::bind::authority_tests::Setup;
use crate::bind::{DEVICE_LOCKS, DeviceLock};
use crate::native::{Environment, registration_tests};
use crate::storage::test_platform::TestPlatform;

pub(crate) const DRIVE: &str = "vol-0123456789abcde";
pub(crate) const OWNERS: u8 = 2;
const EBS: usize = 0;
pub(crate) const NVME: usize = 1;
const HDD: usize = 3;

const CONFIG: SpdkConfig = SpdkConfig {
    queue_depth: 8,
    queue_pairs: 2,
    timeout_io_us: Some(5_000_000),
    timeout_admin_us: 5_000_000,
    slice: None,
};

pub(crate) fn unmarked(row: usize, bdf: &str, volume: &str) -> Setup {
    let setup = recorded_owner_attach(row, bdf);
    let mut mappings = setup.lock.mappings().unwrap();
    mappings.eni = None;
    mappings.nvme.as_mut().unwrap().volume = volume.to_owned();
    mappings.write(&setup.state.join("mappings")).unwrap();
    stamp_mark(setup.host(), bdf, MARK);
    SCRIPT.with_borrow_mut(|script| script.medium = true);
    setup
}

pub(crate) fn rig(row: usize, bdf: &str, volume: &str) -> Setup {
    let setup = unmarked(row, bdf, volume);
    record_mark(&setup.state, MARK);
    setup
}

pub(crate) fn stage<'l>(setup: &'l Setup, inventory: &'l Mappings) -> HeldDrive<'l, Scripted> {
    HeldDrive::new((setup.host(), &setup.lock, inventory), CONFIG, OWNERS, 96)
}

pub(crate) fn count(call: Call) -> usize {
    calls().iter().filter(|made| **made == call).count()
}

type Staged<'s, 'l> = &'s mut dyn DriveStage<'l, TestPlatform, Scripted, Error = HeldRefusal>;

#[test]
fn a_device_that_is_no_local_drive_or_shows_no_bound_instance_is_refused_ahead_of_its_lock_and_every_native_call()
 {
    let binding = SpdkAttachError::Authority(AdmissionError::Binding);
    let unbound = SpdkAttachError::Identity(IdentityPart::Unmarked);
    for (row, bdf, marked, refusal) in [
        (EBS, "0000:e7:01.0", true, binding.clone()),
        (HDD, "0000:e7:02.0", true, binding),
        (NVME, "0000:e7:03.0", false, unbound),
    ] {
        let setup = match marked {
            true => rig(row, bdf, DRIVE),
            false => unmarked(row, bdf, DRIVE),
        };
        let inventory = setup.lock.mappings().unwrap();
        let locks = setup.host().under_root(std::path::Path::new(DEVICE_LOCKS));
        let held = DeviceLock::acquire(&locks, bdf).unwrap();
        let mut stage = stage(&setup, &inventory);
        let stage: Staged<'_, '_> = &mut stage;
        assert_eq!(stage.claim(), Err(HeldRefusal::Attach(refusal)), "{bdf}");
        assert!(calls().is_empty(), "{bdf}: {:?}", calls());
        drop(held);
    }
}

#[test]
fn the_attach_asks_each_owner_s_pairs_with_no_identifier_and_withholds_the_medium_until_the_split()
{
    let setup = rig(NVME, "0000:e7:04.0", DRIVE);
    let inventory = setup.lock.mappings().unwrap();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::registered(&env, &arena);
    let mut stage = stage(&setup, &inventory);
    let staged: Staged<'_, '_> = &mut stage;
    staged.claim().unwrap();
    assert!(calls().is_empty(), "a claim makes no native call");
    staged.attach(&mut registration).unwrap();
    let identifiers = SCRIPT.with_borrow(|script| {
        let extended = script.connected.as_ref().map(|(extended, _)| *extended);
        (script.connected_host_id, extended)
    });
    assert_eq!(identifiers, (Some([0; 8]), Some([0; 16])));
    assert_eq!(
        (count(Call::Connect), count(Call::AllocQpair)),
        (1, 4),
        "two pairs for each of two owners"
    );
    assert_eq!(count(Call::Submit), 0, "the attach reads no medium");
    let Place::Attached(disk) = &stage.place else {
        panic!("the stage holds the attached driver");
    };
    assert!(disk.medium_withheld() && disk.own.is_none() && disk.authority.is_none());

    registration.map().unwrap();
    registration.verify().unwrap();
    let staged: Staged<'_, '_> = &mut stage;
    let drive = staged.split(&registration, &arena);
    let mut drive = drive.expect("the drive splits into two ranges");
    assert!(count(Call::Submit) > 0, "the split reads the root slots");
    let names = [0].map(|range| drive.lend(range).unwrap().entry().volume.clone());
    assert_eq!(names, [format!("{DRIVE}20")]);
}

#[test]
fn a_split_that_is_refused_leaves_the_controller_to_the_stage_s_stop_and_detach() {
    let bdf = "0000:e7:05.0";
    let setup = rig(NVME, bdf, "vol-0123456789abcdef0");
    let inventory = setup.lock.mappings().unwrap();
    let (env, arena) = (Environment::detached(), registration_tests::new_arena());
    let mut registration = registration_tests::registered(&env, &arena);
    let mut stage = stage(&setup, &inventory);
    let stage: Staged<'_, '_> = &mut stage;
    stage.claim().unwrap();
    stage.attach(&mut registration).unwrap();
    registration.map().unwrap();
    registration.verify().unwrap();
    let refused = stage.split(&registration, &arena).err();
    assert_eq!(refused, Some(HeldRefusal::Split(LendRefusal::Split)));
    let proof = stage.stop().expect("the controller's disable is proven");
    registration.device_stopped(proof).unwrap();
    assert_eq!(count(Call::Detach), 0, "the detach waits for the undo");
    let undone = registration_tests::undone(registration);
    stage.detach(&undone).unwrap();
    assert_eq!((count(Call::Free), count(Call::Detach)), (4, 1));
    let locks = setup.host().under_root(std::path::Path::new(DEVICE_LOCKS));
    assert!(
        DeviceLock::acquire(&locks, bdf).is_ok(),
        "the detach frees the device lock"
    );
}
