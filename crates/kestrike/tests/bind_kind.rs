//! `Host::resolve` holds a controller to the identity rows of its stated kind.
//! The integration tests exercise the library's `Host::resolve` against the
//! shipped identity table.
#![cfg(all(target_os = "linux", target_pointer_width = "64"))]

use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::fs::symlink;
use std::path::PathBuf;

use kestrike::bind::{DeviceKind, DeviceRequest, Host, IdentityError};

#[path = "../src/scratch.rs"]
mod scratch;

#[path = "../src/bind/local_fs.rs"]
mod local_fs;

const BDF: &str = "0000:00:1f.0";
const VOLUME: &str = "vol-0123456789abcdef0";
const VOLUME_SERIAL: &str = "vol0123456789abcdef0";
const STATED: &str = "AWS1F2E3D4C5B6A7980";
const EBS_MODEL: &str = "Amazon Elastic Block Store";
const INSTANCE_MODEL: &str = "Amazon EC2 NVMe Instance Storage";

fn host(model: &str, device: u16, serial: &str) -> (PathBuf, Host) {
    // SAFETY: `geteuid` has no caller-side safety preconditions.
    let owner = unsafe { libc::geteuid() };
    let root = scratch::own_dir(&scratch::temp_base(owner), "bind-kind", 0o700);
    let file = |relative: &str, text: &str| {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    // The cover rule shows an entry below `sys` only where the base stands on the mount the table selects there,
    // so the `sysfs` record carries the ID of the mount that holds the fixture's `sys` directory. The root's
    // record and the parent the table omits take the next two numbers.
    fs::create_dir_all(root.join("sys")).unwrap();
    let held = fs::File::open(root.join("sys")).unwrap();
    let info = fs::read_to_string(format!("/proc/self/fdinfo/{}", held.as_raw_fd())).unwrap();
    let on: u64 = (info.lines())
        .find_map(|line| line.strip_prefix("mnt_id:\t"))
        .expect("procfs reports the descriptor's mount ID")
        .parse()
        .unwrap();
    let (on_root, omitted) = (on + 1, on + 2);
    file(
        "proc/thread-self/mountinfo",
        &format!(
            "{on_root} {omitted} 0:20 / / rw - xfs /dev/nvme0n1p1 rw\n\
             {on} {omitted} 0:21 / /sys rw - sysfs sysfs rw\n"
        ),
    );
    file(&format!("sys/bus/pci/devices/{BDF}/vendor"), "0x1d0f\n");
    file(
        &format!("sys/bus/pci/devices/{BDF}/device"),
        &format!("0x{device:04x}\n"),
    );
    file("sys/class/nvme/nvme1/serial", &format!("{serial:<20}\n"));
    file("sys/class/nvme/nvme1/model", &format!("{model:<40}\n"));
    file("sys/class/nvme/nvme1/nvme1n1/nsid", "1\n");
    file("sys/class/nvme/nvme1/nvme1n1/size", "134217728\n");
    file(
        "sys/class/nvme/nvme1/nvme1n1/queue/logical_block_size",
        "4096\n",
    );
    symlink(
        root.join(format!("sys/bus/pci/devices/{BDF}")),
        root.join("sys/class/nvme/nvme1/device"),
    )
    .unwrap();
    let host = Host {
        sys: root.join("sys"),
        proc: root.join("proc"),
        dev: root.join("dev"),
        root: root.clone(),
    };
    (root, host)
}

fn request(kind: DeviceKind, serial: Option<&str>) -> DeviceRequest<'_> {
    DeviceRequest {
        kind,
        volume: VOLUME,
        serial,
    }
}

#[test]
fn the_shipped_table_admits_each_kind_on_each_controller_its_rows_hold() {
    let mut wrong = Vec::new();
    for (kind, model, device, serial, stated) in [
        (DeviceKind::Ebs, EBS_MODEL, 0x8061, VOLUME_SERIAL, None),
        (
            DeviceKind::Nvme,
            INSTANCE_MODEL,
            0xcd01,
            STATED,
            Some(STATED),
        ),
        (DeviceKind::Hdd, EBS_MODEL, 0x8061, VOLUME_SERIAL, None),
        (
            DeviceKind::Hdd,
            INSTANCE_MODEL,
            0xcd02,
            STATED,
            Some(STATED),
        ),
    ] {
        let (root, host) = host(model, device, serial);
        let resolved = host.resolve(&request(kind, stated));
        fs::remove_dir_all(root).unwrap();
        let found = resolved.map(|found| (found.bdf, found.kind, found.serial, found.pci));
        if found != Ok((BDF.to_owned(), kind, serial.to_owned(), (0x1d0f, device))) {
            wrong.push(format!("{kind} on {device:04x}: {found:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn the_shipped_table_refuses_one_contradicted_statement_of_each_code() {
    let cases = [
        (
            (INSTANCE_MODEL, 0xcd01, VOLUME_SERIAL),
            request(DeviceKind::Ebs, None),
            IdentityError::KindModel {
                kind: DeviceKind::Ebs,
                read: Some(INSTANCE_MODEL.to_owned()),
            },
        ),
        (
            (INSTANCE_MODEL, 0xcd02, STATED),
            request(DeviceKind::Nvme, Some(STATED)),
            IdentityError::KindPci {
                kind: DeviceKind::Nvme,
                read: Some((0x1d0f, 0xcd02)),
            },
        ),
        // The EBS model on a pair that no row of the table names: `ebs` admits that model on its row's pair alone.
        (
            (EBS_MODEL, 0x0065, VOLUME_SERIAL),
            request(DeviceKind::Ebs, None),
            IdentityError::KindPci {
                kind: DeviceKind::Ebs,
                read: Some((0x1d0f, 0x0065)),
            },
        ),
        (
            (EBS_MODEL, 0x8061, STATED),
            request(DeviceKind::Hdd, Some(STATED)),
            IdentityError::SerialStated {
                kind: DeviceKind::Hdd,
            },
        ),
        (
            (INSTANCE_MODEL, 0xcd01, VOLUME_SERIAL),
            request(DeviceKind::Nvme, None),
            IdentityError::SerialMissing {
                kind: DeviceKind::Nvme,
            },
        ),
    ];
    let mut wrong = Vec::new();
    for ((model, device, serial), device_request, expected) in cases {
        let (root, host) = host(model, device, serial);
        let refused = host.resolve(&device_request).map(|found| found.bdf);
        fs::remove_dir_all(root).unwrap();
        if refused != Err(expected.clone()) {
            wrong.push(format!(
                "{device_request:?}: {refused:?}, wanted {expected:?}"
            ));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_host_shows_the_inode_number_of_a_function_s_directory_as_its_mark() {
    use std::os::unix::fs::MetadataExt;
    let (root, host) = host(EBS_MODEL, 0x8061, VOLUME_SERIAL);
    let devices = root.join("sys/bus/pci/devices");
    let other = "0000:00:1e.0";
    fs::create_dir(devices.join(other)).unwrap();
    let shown = |bdf: &str| format!("{:?}", host.instance_mark(bdf));
    let inode = |bdf: &str| fs::metadata(devices.join(bdf)).unwrap().ino();
    assert_eq!(shown(BDF), format!("Some(InstanceMark({}))", inode(BDF)));
    assert_eq!(
        shown(other),
        format!("Some(InstanceMark({}))", inode(other))
    );
    assert_ne!(host.instance_mark(BDF), host.instance_mark(other));
    assert_eq!(host.instance_mark("0000:00:1d.0"), None, "no function");
    fs::write(devices.join("0000:00:1c.0"), "").unwrap();
    assert_eq!(host.instance_mark("0000:00:1c.0"), None, "a file");
    fs::remove_dir_all(root).unwrap();
}
