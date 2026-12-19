//! Each disk owner needs one non-primary interface to bind its controller.
//!
//! Each disk owner uses a separate state directory and requests interfaces in metadata order, naming the owners
//! bound before it as the host's other owners. One request binds a controller and an interface together. The
//! count is the lesser of the host's disks and its interfaces beside the primary one.

use std::fs;
use std::path::PathBuf;

use super::binder::{BindError, BindRequest, Binder, EniRequest};
use super::binder_tests::{ALLOWLISTED, PEERS, new_binder, observed};
use super::eni::EniError;
use super::fixture::{BDF, ENI, ENS6_LINK, FakeMetadata, Fixture, neighbor_entry};
use super::kind::{DeviceKind, DeviceRequest};

/// The model an instance-store controller reports.
const MODEL: &str = "Amazon EC2 NVMe Instance Storage";
/// The PCI device ID of an instance-store controller of kind `hdd`.
const HDD_DEVICE: u16 = 0xcd02;
/// The interface ID the fixture's metadata gives the primary interface.
const PRIMARY: &str = "eni-0aaaaaaaaaaaaaaaa";
/// The fixture's primary interface occupies PCI slot `FIRST_INTERFACE_SLOT`; interface `n` occupies
/// `FIRST_INTERFACE_SLOT + n`.
const FIRST_INTERFACE_SLOT: usize = 0x05;
/// The fixture's volume controller occupies PCI slot `FIRST_DISK_SLOT`; disk `n` occupies `FIRST_DISK_SLOT - n`.
const FIRST_DISK_SLOT: usize = 0x1f;

struct Disk {
    bdf: String,
    volume: String,
    serial: String,
}

/// A fixture host of instance-store controllers of kind `hdd` and network interfaces, the first the primary.
struct Planted {
    fixture: Fixture,
    metadata: FakeMetadata,
    disks: Vec<Disk>,
    interfaces: Vec<String>,
    /// Each pair supplies an `ip` command line and its stdout for an additional fake-kernel interface.
    listings: Vec<(String, String)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Count {
    /// The owners whose bind took a controller and an interface.
    bound: usize,
    /// The requests refused because they named the primary interface.
    primary: usize,
    /// Requests that fail either ENI eligibility check: the driver must be `ena` and the PCI ID must be one
    /// of the IDs in `ENA_PCI`.
    taken: usize,
    /// Disks whose controllers remain on `nvme` after their owners exhaust the interface list.
    unserved: usize,
    /// Every other refusal, as its debug text.
    other: Vec<String>,
}

/// The fixture supplies disk 0 and interfaces 0 and 1. Each additional device occupies a distinct PCI slot and
/// forms a single-device IOMMU group.
fn planted(disks: usize, interfaces: usize) -> Planted {
    assert!(disks >= 1 && interfaces >= 2);
    assert!(
        FIRST_INTERFACE_SLOT + interfaces <= FIRST_DISK_SLOT + 1 - disks,
        "the fixture's bus holds 32 slots"
    );
    let fixture = Fixture::new(4096);
    let metadata = FakeMetadata::new();
    let mut ids = vec![PRIMARY.to_owned(), ENI.to_owned()];
    let mut listings = Vec::new();
    let base = "network/interfaces/macs/";
    for device in 2..interfaces {
        let slot = FIRST_INTERFACE_SLOT + device;
        let name = format!("ens{slot}");
        let mac = format!("0a:77:77:77:77:{device:02x}");
        let id = format!("eni-0{device:016x}");
        // The fake kernel answers for `ens7` at 10.0.1.7.
        let address = if device == 2 {
            "10.0.1.7".to_owned()
        } else {
            let (address, index) = (format!("10.0.1.{}", 100 + device), device + 2);
            listings.push((
                format!("ip -4 -o addr show dev {name}"),
                format!(
                    "{index}: {name}    inet {address}/24 brd 10.0.1.255 scope global {name}\n"
                ),
            ));
            let link = ENS6_LINK.replace("3: ens6", &format!("{index}: {name}"));
            for family in [4, 6] {
                listings.push((
                    format!("ip -{family} -o link show dev {name}"),
                    link.clone(),
                ));
            }
            address
        };
        fixture.netdev(&name, &format!("0000:00:{slot:02x}.0"), &mac, 0x1003);
        for (hop, hop_mac) in [
            ("10.0.1.9", "0a:00:00:00:01:09"),
            ("10.0.1.1", "0a:00:00:00:01:01"),
        ] {
            fixture.neighbor(&name, &neighbor_entry(hop, Some(hop_mac), "REACHABLE"));
        }
        let mut paths = metadata.0.lock().unwrap();
        let listing = paths.get(base).unwrap().clone();
        paths.insert(base.into(), format!("{listing}{mac}/\n"));
        for (field, value) in [
            ("interface-id", id.clone()),
            ("device-number", device.to_string()),
            ("network-card", "0".to_owned()),
            ("local-ipv4s", address),
            ("subnet-id", "subnet-0123".to_owned()),
            ("subnet-ipv4-cidr-block", "10.0.1.0/24".to_owned()),
        ] {
            paths.insert(format!("{base}{mac}/{field}"), value);
        }
        drop(paths);
        ids.push(id);
    }
    let mut found = Vec::new();
    for disk in 0..disks {
        let slot = FIRST_DISK_SLOT - disk;
        let bdf = format!("0000:00:{slot:02x}.0");
        let name = format!("nvme{}", disk + 1);
        let serial = format!("AWS{disk:017X}");
        if disk == 0 {
            assert_eq!(bdf, BDF);
        } else {
            fixture.controller(&name, &bdf, &serial, 4096);
        }
        fixture.file(
            &format!("sys/class/nvme/{name}/model"),
            &format!("{MODEL:<40}\n"),
        );
        fixture.file(
            &format!("sys/bus/pci/devices/{bdf}/device"),
            &format!("0x{HDD_DEVICE:04x}\n"),
        );
        fixture.file(
            &format!("sys/class/nvme/{name}/serial"),
            &format!("{serial:<20}\n"),
        );
        found.push(Disk {
            bdf,
            volume: format!("vol-{:x}", 0xd00 + disk),
            serial,
        });
    }
    Planted {
        fixture,
        metadata,
        disks: found,
        interfaces: ids,
        listings,
    }
}

fn counted(host: &Planted) -> Count {
    let manifest = Fixture::manifest_of(&host.fixture.host);
    let peers = [PEERS[0]];
    let mut owners: Vec<PathBuf> = Vec::new();
    let mut count = Count::default();
    for (at, disk) in host.disks.iter().enumerate() {
        let state_dir = host.fixture.root.join(format!("owner-{at}"));
        fs::create_dir_all(&state_dir).unwrap();
        let binder = Binder {
            state_dir: state_dir.clone(),
            ..new_binder(&host.fixture)
        };
        for (line, listing) in &host.listings {
            let mut outputs = binder.kernel.outputs.borrow_mut();
            outputs.insert(line.clone(), Some(listing.clone()));
        }
        let mut served = false;
        for id in &host.interfaces {
            let request = BindRequest {
                device: Some(DeviceRequest {
                    kind: DeviceKind::Hdd,
                    volume: &disk.volume,
                    serial: Some(&disk.serial),
                }),
                eni: Some(EniRequest {
                    id,
                    peers: &peers,
                    metadata: &host.metadata,
                }),
                posture: ALLOWLISTED,
                wc: &manifest,
                others: &owners,
            };
            match binder.bind(&request) {
                Ok(mappings) => {
                    assert!(mappings.nvme.is_some() && mappings.eni.is_some());
                    served = true;
                    break;
                }
                Err(BindError::Eni(EniError::Primary)) => count.primary += 1,
                Err(BindError::Eni(EniError::NotEna)) => count.taken += 1,
                Err(other) => count.other.push(format!("disk {at} {id}: {other:?}")),
            }
        }
        let driver = observed(&host.fixture, &disk.bdf).0;
        if served {
            assert_eq!(driver.as_deref(), Some("vfio-pci"), "disk {at}");
            count.bound += 1;
            owners.push(state_dir);
        } else {
            assert_eq!(driver.as_deref(), Some("nvme"), "disk {at}");
            count.unserved += 1;
        }
    }
    count
}

const SHAPES: [(usize, usize); 12] = [
    (1, 4),
    (2, 4),
    (2, 8),
    (3, 4),
    (4, 4),
    (4, 8),
    (6, 4),
    (8, 4),
    (8, 8),
    (12, 4),
    (16, 4),
    (24, 3),
];

#[test]
fn outside_probe_a_host_binds_an_owner_for_each_interface_beside_the_primary() {
    for (disks, interfaces) in SHAPES {
        let host = planted(disks, interfaces);
        let count = counted(&host);
        println!(
            "HOSTCOUNT disks={disks} interfaces={interfaces} bound={} unserved={} primary={} taken={} other={}",
            count.bound,
            count.unserved,
            count.primary,
            count.taken,
            count.other.len()
        );
        let bound = disks.min(interfaces - 1);
        let unserved = disks - bound;
        assert_eq!(
            count,
            Count {
                bound,
                primary: disks,
                taken: bound * (bound - 1) / 2 + unserved * (interfaces - 1),
                unserved,
                other: Vec::new(),
            },
            "{disks} disks and {interfaces} interfaces"
        );
    }
}
