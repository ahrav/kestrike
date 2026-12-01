use std::os::unix::fs::symlink;
use std::path::PathBuf;

use super::binding::{admitted_volume, held, moved, of_another_kind, resolved, standing, swapped};
use super::inputs::Inputs;
use super::measure::{Standing, bind, device as probed, release};
use super::measure_steps_tests::{freed, made_host};
use super::measure_tests::{clock, inputs};
use super::owner::Refused;
use super::owner_tests::Scratch;
use super::record::Binding;
use crate::bind::mappings_tests::sample;
use crate::bind::{Binder, Host, OwnerLock, SysfsKernel, mappings_path};

const SERIAL: &str = "vol0123456789abcdef0";
const OTHER_SERIAL: &str = "vol0123456789abcdef1";
const OTHER_BDF: &str = "0000:00:1e.0";
const EBS: (&str, &str) = ("Amazon Elastic Block Store", "0x8061");
const INSTANCE_STORAGE: (&str, &str) = ("Amazon EC2 NVMe Instance Storage", "0xcd01");

fn written(path: PathBuf, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn planted(host: &Host, name: &str, bdf: &str, serial: &str, (model, device): (&str, &str)) {
    written(host.proc.join("self/mounts"), "/dev/root / xfs rw 0 0\n");
    let pci = host.sys.join("bus/pci/devices").join(bdf);
    written(pci.join("vendor"), "0x1d0f\n");
    written(pci.join("device"), &format!("{device}\n"));
    let class = host.sys.join("class/nvme").join(name);
    written(class.join("serial"), &format!("{serial:<20}\n"));
    written(class.join("model"), &format!("{model:<40}\n"));
    symlink(&pci, class.join("device")).unwrap();
    let namespace = class.join(format!("{name}n1"));
    written(namespace.join("nsid"), "1\n");
    written(
        namespace.join("size"),
        &format!("{}\n", (64u64 << 30) / 512),
    );
    written(namespace.join("queue/logical_block_size"), "512\n");
    node(host, &format!("{name}n1"), serial);
}

fn node(host: &Host, namespace: &str, serial: &str) {
    let block = host.sys.join("block").join(namespace);
    written(block.join("device/serial"), &format!("{serial:<20}\n"));
}

fn named(inputs: &Inputs, namespace: &str) -> Inputs {
    Inputs {
        device: PathBuf::from("/dev").join(namespace),
        ..inputs.clone()
    }
}

#[test]
fn a_record_of_another_volume_address_or_kind_is_refused_at_the_attach_check_and_the_release() {
    let _quiet = crate::bind::fixture::spawn_quiet();
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let mappings = sample(None);
    let path = mappings_path(&state);
    mappings.write(&path).unwrap();
    let host = made_host(scratch.path(), &mappings.instance, &mappings.boot);
    let pair = (mappings.instance.as_str(), mappings.boot.as_str());
    let lock = OwnerLock::acquire(&state).unwrap();
    let (recorded, current) = held(&lock, pair).unwrap().unwrap();
    assert!(current && recorded.serial() == SERIAL);
    let admitted = admitted_volume(&lock, pair, SERIAL, Some(&recorded));
    assert_eq!(admitted.as_ref(), Ok(&recorded));
    let other = admitted_volume(&lock, pair, OTHER_SERIAL, None);
    assert_eq!(other, Err(Refused::new("mappings-volume")));
    let elsewhere = moved(&recorded, OTHER_BDF);
    let rehomed = admitted_volume(&lock, pair, SERIAL, Some(&elsewhere));
    assert_eq!(rehomed, Err(Refused::new("mappings-volume")));
    drop(lock);

    let binder = Binder {
        host,
        kernel: SysfsKernel,
        state_dir: state.clone(),
    };
    let before = std::fs::read(&path).unwrap();
    let refusal = Err("release: the mappings file: mappings-volume".to_owned());
    let other = freed(|| release(OTHER_SERIAL, None, &binder, u64::MAX));
    assert_eq!(other, refusal);
    let rehomed = freed(|| release(SERIAL, Some(&elsewhere), &binder, u64::MAX));
    assert_eq!(rehomed, refusal);
    assert_eq!(std::fs::read(&path).unwrap(), before);

    if let Some(local) = of_another_kind(&mappings) {
        assert!(standing(&local, Ok(())).is_err());
        local.write(&path).unwrap();
        let unkind = freed(|| release(SERIAL, None, &binder, u64::MAX));
        assert_eq!(
            unkind,
            Err("release: the mappings file: mappings".to_owned())
        );
    }
}

#[test]
fn a_mappings_file_swapped_behind_the_admission_is_refused_at_the_bind_and_the_attach_check() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let mappings = sample(None);
    let path = mappings_path(&state);
    mappings.write(&path).unwrap();
    let host = made_host(scratch.path(), &mappings.instance, &mappings.boot);
    let pair = (mappings.instance.as_str(), mappings.boot.as_str());
    let lock = OwnerLock::acquire(&state).unwrap();
    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(
        (device.step, device.serial.as_str()),
        (Binding::Reuse, SERIAL)
    );
    let recorded = device.bound.clone().unwrap();
    let admitted = admitted_volume(&lock, pair, &device.serial, Some(&recorded));
    assert_eq!(admitted.as_ref(), Ok(&recorded));

    let renamed = swapped(&mappings, OTHER_SERIAL, recorded.bdf());
    renamed.write(&path).unwrap();
    let refused = admitted_volume(&lock, pair, &device.serial, Some(&recorded));
    assert_eq!(refused, Err(Refused::new("mappings-volume")));
    assert_ne!(probed(&inputs.base(), &host, &lock).as_ref(), Ok(&device));

    let rehomed = swapped(&mappings, SERIAL, OTHER_BDF);
    rehomed.write(&path).unwrap();
    let refused = admitted_volume(&lock, pair, &device.serial, Some(&recorded));
    assert_eq!(refused, Err(Refused::new("mappings-volume")));
    let binder = Binder {
        host,
        kernel: SysfsKernel,
        state_dir: state.clone(),
    };
    let before = std::fs::read(&path).unwrap();
    let mut now = clock();
    let limit: (&mut dyn FnMut() -> Option<u64>, u64) = (&mut now, u64::MAX);
    let bound = bind(&device, &mappings.wc, &binder, lock, limit, &inputs.base());
    let changed = "the device changed behind its admission".to_owned();
    assert_eq!(bound, Err((changed, Standing::Unrestored)));
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_controller_of_another_kind_is_refused_and_an_ebs_controller_is_admitted_for_a_bind() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let host = made_host(scratch.path(), "i-0123456789abcdef0", "the boot");
    planted(&host, "nvme1", "0000:00:1f.0", SERIAL, EBS);
    planted(&host, "nvme2", OTHER_BDF, OTHER_SERIAL, INSTANCE_STORAGE);
    let lock = OwnerLock::acquire(&state).unwrap();

    let controller = resolved(&host, SERIAL).unwrap();
    assert_eq!(
        (
            controller.namespace(),
            controller.bdf(),
            controller.capacity()
        ),
        ("nvme1n1", "0000:00:1f.0", 64 << 30)
    );
    let device = probed(&inputs.base(), &host, &lock).unwrap();
    assert_eq!(
        (device.step, device.serial.as_str()),
        (Binding::Bind, SERIAL)
    );
    assert_eq!((device.size, device.bound.as_ref()), (64 << 30, None));
    assert_eq!(device.resolved, Some(controller));

    assert!(resolved(&host, OTHER_SERIAL).is_err());
    let local = probed(&named(&inputs, "nvme2n1").base(), &host, &lock).unwrap_err();
    assert!(local.starts_with("the controller: "), "{local}");
}

#[test]
fn a_device_whose_serial_resolves_to_no_controller_or_to_another_node_is_refused() {
    let scratch = Scratch::new();
    let state = scratch.path().join("state");
    std::fs::create_dir(&state).unwrap();
    let inputs = inputs(&state);
    let host = made_host(scratch.path(), "i-0123456789abcdef0", "the boot");
    planted(&host, "nvme1", "0000:00:1f.0", SERIAL, EBS);
    node(&host, "nvme3n1", OTHER_SERIAL);
    node(&host, "nvme4n1", SERIAL);
    let lock = OwnerLock::acquire(&state).unwrap();

    assert!(resolved(&host, OTHER_SERIAL).is_err());
    let absent = probed(&named(&inputs, "nvme3n1").base(), &host, &lock).unwrap_err();
    assert!(absent.starts_with("the controller: "), "{absent}");
    let elsewhere = probed(&named(&inputs, "nvme4n1").base(), &host, &lock).unwrap_err();
    assert_eq!(elsewhere, "the serial resolves to nvme1n1");
    let unread = probed(&named(&inputs, "nvme5n1").base(), &host, &lock).unwrap_err();
    assert_eq!(unread, "the serial is unreadable");
    assert_eq!(held(&lock, ("i-0123456789abcdef0", "the boot")), Ok(None));
}
