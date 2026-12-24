//! The dataplane's inventory-derived inputs and its startup report.

use std::net::Ipv4Addr;
use std::num::NonZeroU32;
use std::os::unix::fs::MetadataExt;

use super::PATCHES;
use super::dataplane::{
    DataplaneError, SOURCE_PORTS, StartupReport, allowed_devices, current_eni, stations,
};
use super::dma::{DmaMode, DmaReport, IovaMode};
use super::ena::{Llq, PortReport};
use super::env::PciAddress;
use crate::bind::{
    DeviceKind, Eni, EniBinding, Host, Mappings, NetState, NvmeBinding, WcManifest, WcModule,
};
use crate::net::envelope::{HostBudget, OwnerDemand, Supported, check};

pub(super) fn mappings(volume: bool) -> Mappings {
    Mappings {
        instance: "i-0123456789abcdef0".into(),
        boot: "boot".into(),
        wc: WcManifest {
            kernel: "6.1.0-wc".into(),
            config_sha256: "aa".into(),
            patch: "wc-1".into(),
            modules: vec![WcModule {
                name: "vfio_pci".into(),
                file: "/lib/modules/6.1.0-wc/extra/vfio-pci.ko".into(),
                sha256: "bb".into(),
                srcversion: "4C1D".into(),
            }],
        },
        nvme: volume.then(|| NvmeBinding {
            volume: "vol-0123".into(),
            bdf: "0000:00:1f.0".into(),
            nsid: 1,
            sector_size: 4096,
            capacity: 1 << 30,
            original_driver: "nvme".into(),
            original_override: None,
            kind: DeviceKind::Ebs,
            serial: "vol0123".into(),
            pci: (0x1d0f, 0x8061),
        }),
        eni: Some(EniBinding {
            eni: Eni {
                id: "eni-0123".into(),
                mac: [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55],
                ipv4: Ipv4Addr::new(10, 0, 1, 5),
                subnet: "subnet-0123".into(),
                cidr: (Ipv4Addr::new(10, 0, 1, 0), 24),
                device_number: 1,
                network_card: 0,
                netdev: "ens6".into(),
                bdf: "0000:00:06.0".into(),
            },
            original_driver: "ena".into(),
            original_override: None,
            net: NetState {
                mtu: NonZeroU32::new(9001).unwrap(),
                up: true,
                addresses: vec!["10.0.1.5/24".into()],
                routes: Vec::new(),
            },
            next_hops: vec![(Ipv4Addr::new(10, 0, 2, 7), [0x0a, 0, 0, 0, 1, 1])],
        }),
    }
}

/// One text of the client's inventory that [`mappings`] makes, replaced so that the mappings read refuses the
/// record for a well-formed value: (the text, its replacement, the field the read names). The rows are the
/// ENI's address at `198.51.100.5`, outside the inventory's `10.0.1.0/24`, the ENI's address at `10.0.1.6`,
/// inside that subnet and beside the one saved address `10.0.1.5`, the ENI's MAC as the group MAC
/// `01:00:5e:90:10:01`, and the next hop's MAC with its group bit set.
pub(super) const REFUSED_VALUES: [(&str, &str, &str); 4] = [
    ("eni.ipv4=10.0.1.5\n", "eni.ipv4=198.51.100.5\n", "eni.ipv4"),
    ("eni.ipv4=10.0.1.5\n", "eni.ipv4=10.0.1.6\n", "eni.ipv4"),
    (
        "eni.mac=0a:11:22:33:44:55\n",
        "eni.mac=01:00:5e:90:10:01\n",
        "eni.mac",
    ),
    ("@0a:00:00:00:01:01", "@0b:00:00:00:01:01", "eni.next_hops"),
];

/// Writes the client's inventory at `entry` with its one `from` replaced by `to`.
pub(super) fn written_with(entry: &std::path::Path, from: &str, to: &str) {
    mappings(false).write(entry).unwrap();
    let text = std::fs::read_to_string(entry).unwrap();
    assert_eq!(
        text.matches(from).count(),
        1,
        "premise: the inventory holds {from:?} once: {text}"
    );
    std::fs::write(entry, text.replace(from, to)).unwrap();
}

/// An owner's environment may attach its controller and its ENI, a client's its ENI alone.
#[test]
fn the_environment_allows_exactly_the_recorded_devices() {
    let eni = PciAddress {
        domain: 0,
        bus: 0,
        device: 6,
        function: 0,
    };
    let nvme = PciAddress {
        device: 0x1f,
        ..eni
    };
    assert_eq!(allowed_devices(&mappings(true)), [nvme, eni]);
    assert_eq!(allowed_devices(&mappings(false)), [eni]);
}

/// This host and each peer get eight source ports at their base port, the peer through its recorded next hop; a peer without one is refused.
#[test]
fn stations_come_from_the_inventory() {
    let peer = Ipv4Addr::new(10, 0, 2, 7);
    let (local, peers) = stations(&mappings(false), 7000, &[(peer, 9000)]).unwrap();
    assert_eq!(
        (local.mac, local.ip, local.port, local.ports),
        (
            [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55],
            [10, 0, 1, 5],
            7000,
            SOURCE_PORTS
        )
    );
    assert_eq!(
        (peers[0].mac, peers[0].ip, peers[0].port, peers[0].ports),
        ([0x0a, 0, 0, 0, 1, 1], [10, 0, 2, 7], 9000, SOURCE_PORTS)
    );
    let stranger = Ipv4Addr::new(10, 0, 3, 3);
    assert_eq!(
        stations(&mappings(false), 7000, &[(stranger, 9000)]).err(),
        Some(DataplaneError::Peer(stranger))
    );
    let mut bare = mappings(true);
    bare.eni = None;
    assert_eq!(
        stations(&bare, 7000, &[]).err(),
        Some(DataplaneError::NoEni)
    );
}

/// The startup report names the DMA posture, the port's effective settings, the low-latency prefix, the checked module and the native build pins, and it states a port's allowance counters as the read gave them: the five counts, or `None` for a read that gave none.
#[test]
fn the_startup_report_records_every_setting() {
    let report = StartupReport {
        dma: DmaReport {
            iova_mode: IovaMode::Va,
            guest_iommu: true,
            vfio_no_iommu: Some(false),
            mode: DmaMode::Iommu,
            extent: 4 << 21,
            page_size: 2 << 20,
            mappings: 1,
            verified_pages: 4,
            physical_pages: 0,
            translated_bytes: 4 << 21,
        },
        port: PortReport {
            port: 0,
            mac: [0x0a, 0x11, 0x22, 0x33, 0x44, 0x55],
            mtu: 9001,
            max_mtu: 9216,
            rx_offloads: 6,
            tx_offloads: 0x8006,
            rx_ring: 1024,
            tx_ring: 256,
            segments: 3,
            data_room: 9344,
            headroom: 128,
            llq: Llq {
                entry: 128,
                push: 96,
            },
            flr: true,
        },
        wc: mappings(false).wc,
        instance: "i-0123456789abcdef0".into(),
        eni: "eni-0123".into(),
        bdf: "0000:00:06.0".into(),
        allowances: Some([0; 5]),
        configuration: None,
    };
    let text = report.to_string();
    assert!(
        !text.contains("configured:"),
        "no configuration was checked"
    );
    for needle in [
        "eni eni-0123 at 0000:00:06.0",
        "dma Iommu iova Va guest-iommu true",
        "verified 4 translated 8388608 bytes physical 0 mappings 1",
        "mtu 9001 (max 9216)",
        "rings rx 1024 tx 256 segments 3",
        "data-room 9344 headroom 128 llq entry 128 push 96 flr true",
        "wc kernel 6.1.0-wc config aa patch wc-1 vfio_pci /lib/modules/6.1.0-wc/extra/vfio-pci.ko 4C1D bb",
        "mac 0a:11:22:33:44:55",
        "mappings 1",
        "allowances Some([0, 0, 0, 0, 0])",
        &format!("native {}", spdk_sys::PINS),
    ] {
        assert!(text.contains(needle), "{needle} in {text}");
    }
    let unread = StartupReport {
        allowances: None,
        ..report.clone()
    }
    .to_string();
    assert!(
        unread.ends_with("\nallowances None"),
        "a read that gave no count states none: {unread}"
    );
    let budget = HostBudget {
        enis: 2,
        cores: 4,
        memory_bytes: 1 << 30,
        ebs_iops: 1_000,
        ebs_bytes_per_s: 1 << 20,
        network_pps: 1_000,
        network_bytes_per_s: 1 << 30,
    };
    let supported = Supported {
        owners: 2,
        shaping_floor_bytes_per_s: 1 << 29,
        per_owner: OwnerDemand {
            cores: 2,
            memory_bytes: 1 << 29,
            ebs_iops: 500,
            ebs_bytes_per_s: 1 << 19,
            network_pps: 500,
        },
    };
    let configured = StartupReport {
        configuration: Some(check(&supported, &budget).unwrap()),
        ..report
    }
    .to_string();
    let (measured, arithmetic) = configured.rsplit_once('\n').unwrap();
    assert_eq!(measured, text, "the measured lines stay as they were");
    assert!(
        arithmetic.starts_with("configured: 2 owners; Enis demand 2 of budget 2 ENIs"),
        "the arithmetic is its own last line: {arithmetic}"
    );
}

/// [`PATCHES`], read by the path the `native` module exports it under, the one the owner program reads, is
/// the binding crate's two constants, the install's ahead of the commit's: an export of another value under
/// that name fails here, where the item of the dataplane's file passes. A build against an install whose
/// record states the checkout's own patch set holds one digest in both, where an item that stated the
/// commit's digest twice has the same value: the code of the item's file names the two constants on the
/// item's one line and on no other.
#[test]
fn the_patch_set_s_two_digests_are_the_binding_crate_s_constants_the_install_s_first() {
    assert_eq!(
        PATCHES,
        (spdk_sys::INSTALL_PATCHES, spdk_sys::COMMIT_PATCHES)
    );
    let named: Vec<&str> = include_str!("dataplane.rs")
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//") && line.contains("_PATCHES"))
        .collect();
    assert_eq!(
        named,
        [
            "pub const PATCHES: (Option<&str>, &str) = (spdk_sys::INSTALL_PATCHES, spdk_sys::COMMIT_PATCHES);"
        ]
    );
}

pub(super) const MOUNTS: &str =
    "20 20 0:20 / / rw - xfs /dev/nvme0n1p1 rw\n21 21 0:21 / /sys rw - sysfs sysfs rw\n";

pub(super) const COVERS: [(&str, &str); 2] = [
    (
        "sys/devices/virtual/dmi/id/board_asset_tag",
        "22 21 0:40 / /sys/devices/virtual/dmi/id/board_asset_tag rw - tmpfs tmpfs rw\n",
    ),
    (
        "proc/sys/kernel/random/boot_id",
        "22 20 0:40 / /proc/sys/kernel/random/boot_id rw - tmpfs tmpfs rw\n",
    ),
];

/// A scratch host whose instance and boot IDs are `i-0123456789abcdef0` and `boot`, in a directory of the test user's own under the crate's checked scratch base.
pub(super) fn host() -> (Host, std::path::PathBuf) {
    let base = crate::bind::fixture::temp_base();
    let root = crate::scratch::own_dir(&base, "dataplane-host", 0o700);
    for (file, text) in [
        (
            "sys/devices/virtual/dmi/id/board_asset_tag",
            "i-0123456789abcdef0\n",
        ),
        ("proc/sys/kernel/random/boot_id", "boot\n"),
        ("proc/thread-self/mountinfo", MOUNTS),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let host = Host {
        root: root.clone(),
        sys: root.join("sys"),
        proc: root.join("proc"),
        dev: root.join("dev"),
        ..Host::system()
    };
    (host, root)
}

/// The port attaches only from an inventory of this instance and boot that records an ENI, and the host's identity must be readable.
#[test]
fn only_a_current_inventory_with_an_eni_attaches() {
    let (host, root) = host();
    // The scratch host is the test user's own: its root grants group and others nothing, and it is an entry of the checked scratch base, so no other user can rename the root or a directory on the path to it. No other user can replace the identity files a start is checked against.
    let mode = std::fs::metadata(&root).unwrap().mode();
    assert_eq!(mode & 0o077, 0, "the fixture's root: {mode:o}");
    let base = crate::bind::fixture::temp_base();
    assert_eq!(root.parent(), Some(base.as_path()), "the fixture's base");
    let current = mappings(false);
    assert_eq!(
        current_eni(&host, &current).unwrap().eni.bdf,
        "0000:00:06.0"
    );
    let mut other = mappings(false);
    other.instance = "i-0fffffffffffffff0".into();
    assert_eq!(
        current_eni(&host, &other).err(),
        Some(DataplaneError::Inventory("instance"))
    );
    let mut stale = mappings(false);
    stale.boot = "earlier".into();
    assert_eq!(
        current_eni(&host, &stale).err(),
        Some(DataplaneError::Inventory("boot"))
    );
    let mut volume_only = mappings(true);
    volume_only.eni = None;
    assert_eq!(
        current_eni(&host, &volume_only).err(),
        Some(DataplaneError::NoEni)
    );
    let table = root.join("proc/thread-self/mountinfo");
    for (file, cover) in COVERS {
        std::fs::write(&table, format!("{MOUNTS}{cover}")).unwrap();
        assert_eq!(
            host.instance_and_boot(),
            Some(("i-0123456789abcdef0".to_owned(), "boot".to_owned())),
            "premise: {file} reads the recorded value under the mount"
        );
        assert_eq!(
            current_eni(&host, &current).err(),
            Some(DataplaneError::Inventory("host")),
            "a mount over {file}"
        );
    }
    std::fs::remove_file(&table).unwrap();
    assert_eq!(
        current_eni(&host, &current).err(),
        Some(DataplaneError::Inventory("host")),
        "no mount table"
    );
    std::fs::write(&table, MOUNTS).unwrap();
    assert!(current_eni(&host, &current).is_ok(), "the table restored");
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(
        current_eni(&host, &current).err(),
        Some(DataplaneError::Inventory("host"))
    );
}
