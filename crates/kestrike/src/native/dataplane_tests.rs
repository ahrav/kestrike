//! The dataplane's inventory-derived inputs and its startup report.

use std::io;
use std::net::Ipv4Addr;
use std::num::NonZeroU32;
use std::os::unix::fs::MetadataExt;

use super::PATCHES;
use super::burst::Unproven;
use super::dataplane::{
    DataplaneError, SOURCE_PORTS, StartupReport, allowed_devices, current_eni, stations,
    stop_allowed, stop_functions,
};
use super::dma::{DmaMode, DmaReport, IovaMode};
use super::ena::{Llq, PortReport};
use super::env::PciAddress;
use super::pci::{BUS_MASTER, Function};
use super::pci_tests::{BDF, Dir, Opener, Scratch, function_files};
use crate::bind::{
    DeviceKind, Eni, EniBinding, Host, Mappings, NetState, NvmeBinding, VFIO, WcManifest, WcModule,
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
                addresses: Vec::new(),
                routes: Vec::new(),
            },
            next_hops: vec![(Ipv4Addr::new(10, 0, 2, 7), [0x0a, 0, 0, 0, 1, 1])],
        }),
    }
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

/// The stop of a start that attached no port tries every function and is proven only where every clear reads back. Behind a function whose command register reads all zeroes, so that its clear is refused, and behind one that did not open, the last function's bus mastering is cleared, and the stop is unproven: a stop that ended at its first refusal would leave that function enabled. A refusal behind a clear leaves the stop unproven too, so no one function's outcome stands for the others'. Over two functions that both clear, the stop is proven and both read clear.
#[test]
fn the_stop_of_the_allowed_functions_tries_each_and_is_proven_only_where_every_clear_reads_back() {
    let live = 0x0406;
    let (dead, behind) = (Dir::new(0, None), Dir::new(live, None));
    let unopened = Err(io::ErrorKind::NotFound.into());
    let tried = [
        Function::file_backed(&dead.0),
        unopened,
        Function::file_backed(&behind.0),
    ];
    assert_eq!(stop_functions(tried), Err(Unproven));
    assert_eq!(
        behind.command(),
        live & !BUS_MASTER,
        "the function behind two refusals is stopped"
    );
    let (ahead, refusing) = (Dir::new(live, None), Dir::new(0, None));
    let tried = [&ahead, &refusing].map(|dir| Function::file_backed(&dir.0));
    assert_eq!(
        stop_functions(tried),
        Err(Unproven),
        "a refusal behind a clear"
    );
    let both = [Dir::new(live, None), Dir::new(live, None)];
    let opened = both.each_ref().map(|dir| Function::file_backed(&dir.0));
    assert_eq!(stop_functions(opened), Ok(()));
    let commands = both.each_ref().map(Dir::command);
    assert_eq!(commands, [live & !BUS_MASTER; 2]);
}

/// The cases' opener: the function over the two ordinary files at its address on a scratch host, which the judged open refuses since it admits a file of sysfs alone.
fn file_backed(host: &Host, bdf: &str) -> io::Result<Function> {
    Function::file_backed(&host.pci(bdf))
}

/// Puts the scratch host's function at `bdf` on `driver`, by a `driver` link as the bind's fixtures write one.
fn bound(host: &Host, bdf: &str, driver: &str) {
    let target = host.sys.join("bus/pci/drivers").join(driver);
    std::fs::create_dir_all(&target).unwrap();
    std::os::unix::fs::symlink(target, host.pci(bdf).join("driver")).unwrap();
}

/// The command register of the scratch host's function at `bdf`, read from its `config`; `None` where no function stands there.
fn command(host: &Host, bdf: &str) -> Option<u16> {
    let config = std::fs::read(host.pci(bdf).join("config")).ok()?;
    Some(u16::from_le_bytes([config[4], config[5]]))
}

/// The native stop clears a recorded function that stands on `vfio-pci` or on no driver and writes no other. Each row is the scratch host's one function, which the fixture's inventory records as its ENI, by its driver link, its command register ahead of the stop, whether the mount table reads, and its opener.
///
/// - On `vfio-pci`, and on no driver with its `config` standing: the stop opens it, and its bus mastering, enabled as a probe leaves it, reads clear.
/// - On the kernel's own driver: no write, and the stop is proven.
/// - On no driver with no function at the address: nothing to write, and the stop is proven.
/// - Under a mount table that cannot be read, on `vfio-pci` and on the kernel's driver alike: no write, and the stop is unproven.
/// - On `vfio-pci` and on no driver alike, through the judged open, which refuses the scratch host's ordinary files: no write, and the stop is unproven.
/// - On no driver with a command register that reads all zeroes, which the clear refuses ahead of its write: the stop is unproven.
///
/// Under a mount the table lists at the function's `driver` link, over a function on the kernel's driver, the link cannot be read; under one at its `config`, over a function that shows none, the function cannot be judged gone from the bus. The stop is unproven under each.
///
/// Over an owner's inventory, whose controller stands on the kernel's driver ahead of its ENI on `vfio-pci`, the controller takes no write and the ENI is cleared. A record whose address parses to the ENI's and names the controller's directory, and one whose address parses to the ENI's and names no directory, are no canonical addresses: the stop reads no link through either, writes nothing and is unproven. An inventory that records no device has nothing to stop and is proven.
///
/// The case rejects a stop that clears nothing and reports the opens alone; one that goes by the recorded address alone, which writes a function on the kernel's driver; one that leaves a function with no driver enabled; one that counts a function with no driver that did not open, or whose `config` it cannot judge, as gone from the bus; one that reads a link without the mount table's judgment or ahead of the judgment of its address, which passes over a function whose link reads as another's; and one whose walk ends at the first function it passes over.
#[test]
fn the_stop_of_the_allowed_functions_clears_one_on_vfio_pci_or_on_no_driver_and_writes_no_other() {
    const PROBED: u16 = 0x0406;
    const CLEARED: u16 = PROBED & !BUS_MASTER;
    /// The driver link; the command register ahead of the stop, `None` where no function stands; whether the mount table reads; the opener; then the stop's result and the command register behind it.
    type Row = (
        Option<&'static str>,
        Option<u16>,
        bool,
        Opener,
        Result<(), Unproven>,
        Option<u16>,
    );
    let live = Some(PROBED);
    let rows: [Row; 9] = [
        (Some(VFIO), live, true, file_backed, Ok(()), Some(CLEARED)),
        (None, live, true, file_backed, Ok(()), Some(CLEARED)),
        (Some("ena"), live, true, file_backed, Ok(()), live),
        (None, None, true, file_backed, Ok(()), None),
        (Some(VFIO), live, false, file_backed, Err(Unproven), live),
        (Some("ena"), live, false, file_backed, Err(Unproven), live),
        (Some(VFIO), live, true, Function::open, Err(Unproven), live),
        (None, live, true, Function::open, Err(Unproven), live),
        (None, Some(0), true, file_backed, Err(Unproven), Some(0)),
    ];
    let recorded = mappings(false);
    for (row, (driver, starts, readable, open, stopped, ends)) in rows.into_iter().enumerate() {
        let scratch = Scratch::new("");
        let host = &scratch.host;
        match starts {
            None => std::fs::remove_dir_all(host.pci(BDF)).unwrap(),
            Some(command) => function_files(&host.pci(BDF), command, Some(true)),
        }
        if let Some(driver) = driver {
            bound(host, BDF, driver);
        }
        if !readable {
            std::fs::remove_file(host.proc.join("thread-self/mountinfo")).unwrap();
        }
        let seen = (stop_allowed(host, &recorded, open), command(host, BDF));
        assert_eq!(seen, (stopped, ends), "row {row}: on {driver:?}");
    }

    for (attribute, driver) in [("driver", Some("ena")), ("config", None)] {
        let cover = format!("tmpfs /sys/bus/pci/devices/{BDF}/{attribute} tmpfs rw 0 0\n");
        let scratch = Scratch::new(&cover);
        let host = &scratch.host;
        match driver {
            Some(driver) => bound(host, BDF, driver),
            None => std::fs::remove_file(host.pci(BDF).join("config")).unwrap(),
        }
        let unjudged = stop_allowed(host, &recorded, file_backed);
        assert_eq!(unjudged, Err(Unproven), "under a cover of `{attribute}`");
    }

    let owner = mappings(true);
    let controller = owner
        .nvme
        .as_ref()
        .expect("an owner's inventory")
        .bdf
        .clone();
    let scratch = Scratch::new("");
    let host = &scratch.host;
    std::fs::create_dir_all(host.pci(&controller)).unwrap();
    function_files(&host.pci(&controller), PROBED, None);
    bound(host, &controller, "nvme");
    bound(host, BDF, VFIO);
    let detour = format!("{BDF}/../{controller}");
    for address in [detour, BDF.replace('.', ":")] {
        let mut misnamed = mappings(false);
        misnamed.eni.as_mut().expect("an ENI").eni.bdf = address.clone();
        let seen = (
            stop_allowed(host, &misnamed, file_backed),
            command(host, BDF),
        );
        assert_eq!(seen, (Err(Unproven), live), "the address {address:?}");
    }
    let seen = (
        stop_allowed(host, &owner, file_backed),
        command(host, &controller),
        command(host, BDF),
    );
    assert_eq!(seen, (Ok(()), live, Some(CLEARED)));

    let mut empty = mappings(false);
    empty.eni = None;
    assert_eq!(stop_allowed(host, &empty, file_backed), Ok(()));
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
    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(
        current_eni(&host, &current).err(),
        Some(DataplaneError::Inventory("host"))
    );
}
